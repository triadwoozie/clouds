#!/usr/bin/env python3
from concurrent.futures import ThreadPoolExecutor
from http.server import ThreadingHTTPServer, SimpleHTTPRequestHandler
import os
import sys
import time
import urllib.error
import urllib.request

RESOURCE_RELEASE_BASE = (
    'https://github.com/woozieyahoo/cloudsresources/releases/download/1.0/'
)
ALLOWED_RESOURCE_FILES = frozenset({
    'resources.zip',
    'resources_with_audio.zip',
})
PROXY_PREFIX = '/__clouds_assets/'
STREAM_CHUNK_SIZE = 512 * 1024
RANGE_PART_SIZE = 4 * 1024 * 1024
RANGE_WORKERS = 12
RANGE_RETRIES = 3
USER_AGENT = 'clouds-serve-proxy/1.0'


def _fetch_range_part(url, start, end):
    last_err = None
    for attempt in range(RANGE_RETRIES):
        req = urllib.request.Request(
            url,
            method='GET',
            headers={
                'User-Agent': USER_AGENT,
                'Range': f'bytes={start}-{end}',
            },
        )
        try:
            with urllib.request.urlopen(req, timeout=120) as resp:
                data = resp.read()
                expected = end - start + 1
                if len(data) != expected:
                    raise IOError(f'short read for bytes {start}-{end}: {len(data)} != {expected}')
                return data
        except Exception as err:
            last_err = err
            if attempt + 1 < RANGE_RETRIES:
                time.sleep(0.5 * (attempt + 1))
    raise last_err


class COOPHandler(SimpleHTTPRequestHandler):
    def end_headers(self):
        self.send_header('Cross-Origin-Opener-Policy', 'same-origin')
        self.send_header('Cross-Origin-Embedder-Policy', 'require-corp')
        self.send_header('Cross-Origin-Resource-Policy', 'cross-origin')
        self.send_header('Access-Control-Allow-Origin', '*')
        super().end_headers()

    def _resource_name_from_path(self):
        clean_path = self.path.split('?', 1)[0]
        if not clean_path.startswith(PROXY_PREFIX):
            return None
        name = clean_path[len(PROXY_PREFIX):]
        if name in ALLOWED_RESOURCE_FILES:
            return name
        return ''

    def _probe_upstream(self, upstream_url):
        req = urllib.request.Request(
            upstream_url,
            method='HEAD',
            headers={'User-Agent': USER_AGENT},
        )
        with urllib.request.urlopen(req, timeout=60) as upstream:
            resolved_url = upstream.geturl()
            content_length = upstream.headers.get('Content-Length')
            accept_ranges = (upstream.headers.get('Accept-Ranges') or '').lower()
            total_size = int(content_length) if content_length and content_length.isdigit() else 0
            return resolved_url, total_size, accept_ranges == 'bytes'

    def _proxy_resource(self, send_body=True):
        name = self._resource_name_from_path()
        if name is None:
            return False
        if not name:
            self.send_error(404, 'Resource not found')
            return True

        upstream_url = RESOURCE_RELEASE_BASE + name
        headers_sent = False
        try:
            if not send_body:
                _, total_size, _ = self._probe_upstream(upstream_url)
                self.send_response(200)
                self.send_header('Content-Type', 'application/zip')
                if total_size > 0:
                    self.send_header('Content-Length', str(total_size))
                self.send_header('Cache-Control', 'no-store')
                self.end_headers()
                return True

            # Probe once to resolve redirects and check range-request support.
            try:
                resolved_url, total_size, supports_ranges = self._probe_upstream(upstream_url)
            except Exception:
                resolved_url, total_size, supports_ranges = upstream_url, 0, False

            if supports_ranges and total_size >= RANGE_PART_SIZE:
                self.send_response(200)
                self.send_header('Content-Type', 'application/zip')
                self.send_header('Content-Length', str(total_size))
                self.send_header('Cache-Control', 'no-store')
                self.end_headers()
                headers_sent = True

                parts = [
                    (start, min(start + RANGE_PART_SIZE - 1, total_size - 1))
                    for start in range(0, total_size, RANGE_PART_SIZE)
                ]
                with ThreadPoolExecutor(max_workers=RANGE_WORKERS) as pool:
                    # Keep at most RANGE_WORKERS chunks in flight to bound memory.
                    in_flight = []
                    next_idx = 0
                    while next_idx < len(parts) and len(in_flight) < RANGE_WORKERS:
                        s, e = parts[next_idx]
                        in_flight.append(pool.submit(_fetch_range_part, resolved_url, s, e))
                        next_idx += 1
                    while in_flight:
                        fut = in_flight.pop(0)
                        if next_idx < len(parts):
                            s, e = parts[next_idx]
                            in_flight.append(pool.submit(_fetch_range_part, resolved_url, s, e))
                            next_idx += 1
                        self.wfile.write(fut.result())
                return True

            # Single-stream fallback with no read timeout so slow CDNs don't drop mid-body.
            req = urllib.request.Request(
                resolved_url,
                method='GET',
                headers={'User-Agent': USER_AGENT},
            )
            with urllib.request.urlopen(req, timeout=None) as upstream:
                content_length = upstream.headers.get('Content-Length')
                self.send_response(200)
                self.send_header('Content-Type', 'application/zip')
                if content_length:
                    self.send_header('Content-Length', content_length)
                # Stream straight into OPFS/IDB without leaving a duplicate copy in HTTP cache.
                self.send_header('Cache-Control', 'no-store')
                self.end_headers()
                headers_sent = True
                while True:
                    chunk = upstream.read(STREAM_CHUNK_SIZE)
                    if not chunk:
                        break
                    self.wfile.write(chunk)
        except (BrokenPipeError, ConnectionResetError):
            pass
        except urllib.error.HTTPError as err:
            if not headers_sent:
                self.send_error(err.code, f'Upstream error fetching {name}')
            else:
                self.log_error('Upstream HTTP error mid-stream for %s: %s', name, err)
        except Exception as err:
            if not headers_sent:
                self.send_error(502, f'Failed to fetch {name}: {err}')
            else:
                self.log_error('Stream failed mid-body for %s: %s', name, err)
        return True

    def do_HEAD(self):
        if self._proxy_resource(send_body=False):
            return
        super().do_HEAD()

    def do_GET(self):
        if self._proxy_resource(send_body=True):
            return
        super().do_GET()


if __name__ == '__main__':
    web_dir = os.path.dirname(os.path.abspath(__file__))
    os.chdir(web_dir)
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8080
    httpd = ThreadingHTTPServer(('127.0.0.1', port), COOPHandler)
    print(f"Serving {web_dir} at http://127.0.0.1:{port}", flush=True)
    httpd.serve_forever()
