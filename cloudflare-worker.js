/**
 * Cloudflare Worker CORS proxy for Clouds release assets.
 *
 * Deploy to a free Cloudflare Worker, then paste its URL into
 * `RESOURCE_PROXY_URL` in `index.html`.
 */
const RELEASE_BASE =
  'https://github.com/woozieyahoo/cloudsresources/releases/download/1.0/';
const ALLOWED_FILES = new Set([
  'resources.zip',
  'resources_with_audio.zip',
]);

function corsHeaders(extra = {}) {
  return {
    'Access-Control-Allow-Origin': '*',
    'Access-Control-Allow-Methods': 'GET, HEAD, OPTIONS',
    'Access-Control-Allow-Headers': 'Range, If-None-Match',
    'Access-Control-Expose-Headers': 'Content-Length, Content-Range, Accept-Ranges',
    'Cross-Origin-Resource-Policy': 'cross-origin',
    ...extra,
  };
}

export default {
  async fetch(request) {
    if (request.method === 'OPTIONS') {
      return new Response(null, { status: 204, headers: corsHeaders() });
    }
    if (request.method !== 'GET' && request.method !== 'HEAD') {
      return new Response('Method not allowed', { status: 405, headers: corsHeaders() });
    }

    const url = new URL(request.url);
    const name = url.pathname.replace(/^\/+/, '');
    if (!ALLOWED_FILES.has(name)) {
      return new Response('Not found', { status: 404, headers: corsHeaders() });
    }

    const upstreamHeaders = new Headers({
      'User-Agent': 'clouds-cf-proxy/1.0',
    });
    const range = request.headers.get('Range');
    if (range) upstreamHeaders.set('Range', range);
    const ifNoneMatch = request.headers.get('If-None-Match');
    if (ifNoneMatch) upstreamHeaders.set('If-None-Match', ifNoneMatch);

    const upstream = await fetch(RELEASE_BASE + name, {
      method: request.method,
      headers: upstreamHeaders,
      redirect: 'follow',
    });

    const headers = new Headers(corsHeaders({ 'Cache-Control': 'no-store' }));
    for (const h of ['Content-Type', 'Content-Length', 'Content-Range', 'Accept-Ranges', 'ETag']) {
      const v = upstream.headers.get(h);
      if (v) headers.set(h, v);
    }

    return new Response(request.method === 'HEAD' ? null : upstream.body, {
      status: upstream.status,
      statusText: upstream.statusText,
      headers,
    });
  },
};
