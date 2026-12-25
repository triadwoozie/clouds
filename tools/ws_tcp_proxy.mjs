#!/usr/bin/env node
/**
 * Zero-dependency WebSocket-to-TCP bridge for Clouds offline/cracked multiplayer.
 *
 * Bridges browser WebSocket binary frames (`ws://localhost:8080`) to any standard
 * Minecraft TCP server (`online-mode=false`), e.g. local Paper/Vanilla/Aternos.
 *
 * Usage:
 *   node tools/ws_tcp_proxy.mjs [--listen 8080] [--target 127.0.0.1:25565]
 */
import http from 'node:http';
import net from 'node:net';
import crypto from 'node:crypto';

const WS_MAGIC = '258EAFA5-E914-47DA-95CA-C5AB0DC85B11';

function parseArgs(argv) {
  let listenPort = 8080;
  let targetHost = '127.0.0.1';
  let targetPort = 25565;

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if ((arg === '--listen' || arg === '-l') && argv[i + 1]) {
      listenPort = Number(argv[++i]);
    } else if ((arg === '--target' || arg === '-t') && argv[i + 1]) {
      const val = argv[++i];
      const idx = val.lastIndexOf(':');
      if (idx > 0) {
        targetHost = val.slice(0, idx);
        targetPort = Number(val.slice(idx + 1));
      } else {
        targetHost = val;
      }
    }
  }
  return { listenPort, targetHost, targetPort };
}

function encodeWsFrame(opcode, payload) {
  const len = payload.length;
  let header;
  if (len < 126) {
    header = Buffer.allocUnsafe(2);
    header[0] = 0x80 | opcode;
    header[1] = len;
  } else if (len < 65536) {
    header = Buffer.allocUnsafe(4);
    header[0] = 0x80 | opcode;
    header[1] = 126;
    header.writeUInt16BE(len, 2);
  } else {
    header = Buffer.allocUnsafe(10);
    header[0] = 0x80 | opcode;
    header[1] = 127;
    header.writeBigUInt64BE(BigInt(len), 2);
  }
  return Buffer.concat([header, payload]);
}

function decodeWsFrames(buf) {
  const frames = [];
  let offset = 0;
  while (offset + 2 <= buf.length) {
    const b0 = buf[offset];
    const b1 = buf[offset + 1];
    const opcode = b0 & 0x0f;
    const masked = (b1 & 0x80) !== 0;
    let len = b1 & 0x7f;
    let pos = offset + 2;

    if (len === 126) {
      if (pos + 2 > buf.length) break;
      len = buf.readUInt16BE(pos);
      pos += 2;
    } else if (len === 127) {
      if (pos + 8 > buf.length) break;
      len = Number(buf.readBigUInt64BE(pos));
      pos += 8;
    }

    const maskLen = masked ? 4 : 0;
    if (pos + maskLen + len > buf.length) break;

    let payload = buf.subarray(pos + maskLen, pos + maskLen + len);
    if (masked) {
      const mask = buf.subarray(pos, pos + 4);
      const unmasked = Buffer.allocUnsafe(len);
      for (let i = 0; i < len; i += 1) {
        unmasked[i] = payload[i] ^ mask[i & 3];
      }
      payload = unmasked;
    }

    frames.push({ opcode, payload });
    offset = pos + maskLen + len;
  }
  return { frames, rest: buf.subarray(offset) };
}

const { listenPort, targetHost, targetPort } = parseArgs(process.argv.slice(2));

const server = http.createServer((_req, res) => {
  res.writeHead(200, { 'Content-Type': 'text/plain' });
  res.end(`Clouds WebSocket-to-TCP proxy -> ${targetHost}:${targetPort}\n`);
});

server.on('upgrade', (req, socket) => {
  const key = req.headers['sec-websocket-key'];
  if (!key) {
    socket.destroy();
    return;
  }
  const accept = crypto
    .createHash('sha1')
    .update(String(key) + WS_MAGIC)
    .digest('base64');

  socket.write(
    [
      'HTTP/1.1 101 Switching Protocols',
      'Upgrade: websocket',
      'Connection: Upgrade',
      `Sec-WebSocket-Accept: ${accept}`,
      '',
      '',
    ].join('\r\n'),
  );

  const tcp = net.createConnection({ host: targetHost, port: targetPort });
  let wsBuf = Buffer.alloc(0);
  let closed = false;

  const closeBoth = () => {
    if (closed) return;
    closed = true;
    socket.destroy();
    tcp.destroy();
  };

  tcp.on('data', (chunk) => {
    if (!closed && socket.writable) {
      socket.write(encodeWsFrame(0x02, chunk));
    }
  });
  tcp.on('error', (err) => {
    console.error(`[proxy] TCP error (${targetHost}:${targetPort}):`, err.message);
    closeBoth();
  });
  tcp.on('close', closeBoth);

  socket.on('data', (chunk) => {
    wsBuf = Buffer.concat([wsBuf, chunk]);
    const { frames, rest } = decodeWsFrames(wsBuf);
    wsBuf = rest;
    for (const frame of frames) {
      if (frame.opcode === 0x08) {
        if (socket.writable) socket.write(encodeWsFrame(0x08, Buffer.alloc(0)));
        closeBoth();
        return;
      }
      if (frame.opcode === 0x09) {
        if (socket.writable) socket.write(encodeWsFrame(0x0a, frame.payload));
        continue;
      }
      if (frame.opcode === 0x01 || frame.opcode === 0x02 || frame.opcode === 0x00) {
        if (tcp.writable) tcp.write(frame.payload);
      }
    }
  });
  socket.on('error', closeBoth);
  socket.on('close', closeBoth);
});

server.listen(listenPort, '0.0.0.0', () => {
  console.log(`[ws_tcp_proxy] Listening on ws://localhost:${listenPort} -> ${targetHost}:${targetPort}`);
});
