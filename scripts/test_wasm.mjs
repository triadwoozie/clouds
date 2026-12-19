#!/usr/bin/env node
/**
 * Reusable headless WebGPU + WASM smoke test for Clouds.
 *
 * Usage:
 *   node scripts/test_wasm.mjs
 *
 * Starts `python3 serve.py 8080`, launches headless Brave Origin with Vulkan WebGPU,
 * ingests `~/Downloads/resources.zip`, boots into a newly created world, triggers a
 * save + VFS sync, and asserts:
 *   - Zero `Clouds Engine Panic`, `exiting on error`, or `operation not supported on this platform` logs
 *   - Canvas renders frames
 *   - World save produces > 0 saved files (including `level.dat`)
 *   - AudioContext initializes without errors
 */
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { spawn } from 'node:child_process';
import { fileURLToPath } from 'node:url';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const REPO_ROOT = path.resolve(__dirname, '..');
const PORT = process.env.CLOUDS_TEST_PORT || '8080';
const CDP_PORT = process.env.CDP_PORT || '9222';
const URL = `http://127.0.0.1:${PORT}/`;
const RESOURCE_VERSION = process.env.CLOUDS_RESOURCE_VERSION || 'no-audio';
const BRAVE_BIN = process.env.BRAVE_BIN || '/usr/bin/brave-origin';

const FORBIDDEN_LOG_PATTERNS = [
  /Clouds Engine Panic/i,
  /exiting on error/i,
  /operation not supported on this platform/i,
  /Browser WebGPU requestAdapter failed/i,
  /Browser WebGPU requestDevice failed/i,
];

function sleep(ms) {
  return new Promise((r) => setTimeout(r, ms));
}

async function waitForServer(url, timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(url);
      if (res.ok) return;
    } catch {}
    await sleep(200);
  }
  throw new Error(`Timed out waiting for HTTP server at ${url}`);
}

async function getWsUrl(timeoutMs = 15000) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${CDP_PORT}/json/list`);
      const list = await res.json();
      const page = list.find((t) => t.type === 'page');
      if (page?.webSocketDebuggerUrl) return page.webSocketDebuggerUrl;
    } catch {}
    await sleep(200);
  }
  throw new Error('Timed out waiting for Brave CDP');
}

class CDP {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    this.listeners = new Map();
    ws.addEventListener('message', (ev) => {
      const msg = JSON.parse(ev.data);
      if (msg.id) {
        const p = this.pending.get(msg.id);
        if (p) {
          this.pending.delete(msg.id);
          if (msg.error) p.reject(new Error(JSON.stringify(msg.error)));
          else p.resolve(msg.result);
        }
      } else if (msg.method) {
        for (const fn of this.listeners.get(msg.method) || []) fn(msg.params);
      }
    });
  }
  send(method, params = {}) {
    const id = ++this.id;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify({ id, method, params }));
    });
  }
  on(method, fn) {
    if (!this.listeners.has(method)) this.listeners.set(method, []);
    this.listeners.get(method).push(fn);
  }
  async eval(expression) {
    const res = await this.send('Runtime.evaluate', {
      expression,
      awaitPromise: true,
      returnByValue: true,
    });
    if (res.exceptionDetails) {
      throw new Error(`Eval error: ${JSON.stringify(res.exceptionDetails)}`);
    }
    return res.result?.value;
  }
  async clickAt(x, y) {
    await this.send('Input.dispatchMouseEvent', { type: 'mouseMoved', x, y, button: 'none' });
    await this.send('Input.dispatchMouseEvent', { type: 'mousePressed', x, y, button: 'left', clickCount: 1 });
    await sleep(40);
    await this.send('Input.dispatchMouseEvent', { type: 'mouseReleased', x, y, button: 'left', clickCount: 1 });
  }
}

async function waitUntil(fn, description, timeoutMs = 45000, intervalMs = 250) {
  const start = Date.now();
  while (Date.now() - start < timeoutMs) {
    const val = await fn();
    if (val) return val;
    await sleep(intervalMs);
  }
  throw new Error(`Timed out waiting for: ${description}`);
}

async function main() {
  if (!fs.existsSync(BRAVE_BIN)) {
    throw new Error(`Missing browser binary at ${BRAVE_BIN}`);
  }

  const profileDir = fs.mkdtempSync(path.join(os.tmpdir(), 'clouds-test-'));
  let serverProc = null;
  let browserProc = null;
  let ws = null;

  const cleanup = () => {
    if (ws) {
      try { ws.close(); } catch {}
    }
    if (browserProc && !browserProc.killed) {
      try { browserProc.kill('SIGKILL'); } catch {}
    }
    if (serverProc && !serverProc.killed) {
      try { serverProc.kill('SIGTERM'); } catch {}
    }
    try { fs.rmSync(profileDir, { recursive: true, force: true }); } catch {}
  };

  process.on('SIGINT', () => { cleanup(); process.exit(1); });
  process.on('SIGTERM', () => { cleanup(); process.exit(1); });

  try {
    console.log(`[test_wasm] Starting serve.py on port ${PORT}...`);
    serverProc = spawn('python3', ['serve.py', PORT], {
      cwd: REPO_ROOT,
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    serverProc.stderr.on('data', (d) => {
      const s = d.toString();
      if (s.includes('__clouds_assets') || s.includes('404') || s.includes('502') || s.includes('Error')) {
        console.log(`[serve.py] ${s.trim()}`);
      }
    });
    await waitForServer(URL);

    console.log(`[test_wasm] Launching headless Brave Origin...`);
    browserProc = spawn(
      BRAVE_BIN,
      [
        '--headless=new',
        '--no-sandbox',
        `--remote-debugging-port=${CDP_PORT}`,
        '--enable-unsafe-webgpu',
        '--use-gl=angle',
        '--use-angle=vulkan',
        `--user-data-dir=${profileDir}`,
        URL,
      ],
      { stdio: ['ignore', 'pipe', 'pipe'] },
    );

    const wsUrl = await getWsUrl();
    ws = new WebSocket(wsUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener('open', resolve);
      ws.addEventListener('error', reject);
    });

    const cdp = new CDP(ws);
    await cdp.send('Page.enable');
    await cdp.send('Runtime.enable');
    await cdp.send('DOM.enable');
    await cdp.send('Emulation.setDeviceMetricsOverride', {
      width: 1280,
      height: 720,
      deviceScaleFactor: 1,
      mobile: false,
    });

    const logs = [];
    const forbiddenHits = [];
    const exceptions = [];

    cdp.on('Runtime.consoleAPICalled', (p) => {
      const text = (p.args || []).map((a) => a.value ?? a.description ?? '').join(' ');
      logs.push(`[${p.type}] ${text}`);
      for (const re of FORBIDDEN_LOG_PATTERNS) {
        if (re.test(text)) {
          forbiddenHits.push(text);
        }
      }
      if (p.type === 'error' || p.type === 'warning') {
        console.log(`[browser.${p.type}] ${text}`);
      }
    });

    cdp.on('Runtime.exceptionThrown', (p) => {
      const text = p.exceptionDetails?.exception?.description || p.exceptionDetails?.text || 'Exception';
      exceptions.push(text);
      console.error(`[browser.exception] ${text}`);
    });

    await cdp.send('Page.navigate', { url: URL });

    // Wait for COI reload + Play UI ready, then auto-pull via dropdown
    await sleep(1000);
    await waitUntil(
      () => cdp.eval(`window.crossOriginIsolated === true && document.readyState === 'complete' && Boolean(document.getElementById('select-resource-version')) && Boolean(window.CloudsWeb)`),
      'COI-isolated Play section dropdown ready',
      30000,
    );
    await cdp.eval(`(() => {
      const sel = document.getElementById('select-resource-version');
      sel.value = ${JSON.stringify(RESOURCE_VERSION)};
      sel.dispatchEvent(new Event('change'));
    })()`);
    console.log(`[test_wasm] Selected resource version: ${RESOURCE_VERSION}`);

    // Verify AudioContext can initialize cleanly on user gesture
    const audioState = await cdp.eval(`(() => {
      const Ctx = window.AudioContext || window.webkitAudioContext;
      if (!Ctx) return 'missing';
      const ctx = new Ctx();
      const s = ctx.state;
      ctx.close().catch(() => {});
      return s;
    })()`);
    console.log(`[test_wasm] AudioContext probe state: ${audioState}`);
    if (audioState === 'missing') {
      throw new Error('AudioContext is unavailable in browser');
    }

    // Boot directly into world ("New World", with spaces) so world creation, rendering, and saving are exercised end-to-end
    await cdp.eval(`(() => {
      const raw = localStorage.getItem('clouds_settings_v1');
      const cfg = raw ? JSON.parse(raw) : {};
      cfg.bootToTitle = false;
      cfg.worldName = 'New World';
      localStorage.setItem('clouds_settings_v1', JSON.stringify(cfg));
      window.CloudsWeb.config.bootToTitle = false;
      window.CloudsWeb.config.worldName = 'New World';
    })()`);

    console.log('[test_wasm] Clicking Play to auto-pull resources & launch "New World"...');
    await cdp.eval(`document.getElementById('btn-play-clouds').click()`);

    await waitUntil(
      () => cdp.eval(`(() => {
        const cfg = JSON.parse(localStorage.getItem('clouds_settings_v1') || '{}');
        const errHidden = document.getElementById('error-modal')?.hidden;
        if (!errHidden) {
          throw new Error('Error modal: ' + (document.getElementById('error-message')?.textContent || ''));
        }
        return cfg.resourceRelease === '1.0' && cfg.resourceVersion === ${JSON.stringify(RESOURCE_VERSION)};
      })()`),
      `resources (${RESOURCE_VERSION}) pulled & stored`,
      90000,
    );
    console.log(`[test_wasm] Resources (${RESOURCE_VERSION}) pulled & stored.`);

    await waitUntil(
      () => logs.some((l) => l.includes('Game engine ready.')),
      'Game engine ready',
      60000,
    );
    await waitUntil(
      () => logs.some((l) => l.includes('world loaded on WASM') || l.includes('Starting integrated minecraft server')),
      'World loaded on WASM',
      60000,
    );

    // Wait for frames to render on the canvas
    await sleep(2500);
    const canvasInfo = await cdp.eval(`(() => {
      const c = document.getElementById('clouds-canvas');
      return { width: c?.width || 0, height: c?.height || 0 };
    })()`);
    console.log(`[test_wasm] Canvas dimensions: ${canvasInfo.width}x${canvasInfo.height}`);
    if (canvasInfo.width <= 0 || canvasInfo.height <= 0) {
      throw new Error(`Invalid canvas dimensions: ${JSON.stringify(canvasInfo)}`);
    }

    const rAFCount = await cdp.eval(`new Promise((resolve) => {
      let n = 0;
      function step() {
        n++;
        if (n >= 5) resolve(n);
        else requestAnimationFrame(step);
      }
      requestAnimationFrame(step);
    })`);
    console.log(`[test_wasm] Rendered ${rAFCount} animation frames cleanly.`);

    // Verify guiScale:3 default is seeded into options.txt
    const optsTxt = await cdp.eval(`window.CloudsWeb.getMergedOptionsTxt()`);
    if (!optsTxt.includes('guiScale:3')) {
      throw new Error(`Expected guiScale:3 in initial options.txt, got:\n${optsTxt}`);
    }
    console.log('[test_wasm] Verified default guiScale:3 in options.txt.');

    // Click canvas to focus, then move player forward with W so position changes before saving
    await cdp.clickAt(640, 360);
    await sleep(200);
    await cdp.send('Input.dispatchKeyEvent', { type: 'keyDown', key: 'w', code: 'KeyW', windowsVirtualKeyCode: 87 });
    await sleep(800);
    await cdp.send('Input.dispatchKeyEvent', { type: 'keyUp', key: 'w', code: 'KeyW', windowsVirtualKeyCode: 87 });

    // Trigger explicit save + VFS sync and verify > 0 saved files exist (including players/data/*.dat)
    await cdp.eval(`window.CloudsWeb.requestSave()`);
    await sleep(500);
    const flushedCount = await cdp.eval(`window.CloudsWeb.syncVfs()`);
    console.log('[test_wasm] syncVfs() flushed:', flushedCount);
    const savedFiles = await cdp.eval(`window.CloudsWeb.listFiles('saves/New World')`);
    const realFiles = (savedFiles || []).filter((p) => !p.endsWith('/.clouds_world'));
    console.log(`[test_wasm] Saved files in saves/New World (${realFiles.length}):`, realFiles.slice(0, 10));
    if (realFiles.length === 0) {
      throw new Error('Expected > 0 saved files in saves/New World after save + syncVfs, got 0');
    }
    const playerDataFiles = realFiles.filter((p) => p.includes('/players/data/') && p.endsWith('.dat'));
    if (playerDataFiles.length === 0) {
      throw new Error('Expected players/data/<uuid>.dat in saves/New World');
    }
    console.log(`[test_wasm] Verified playerdata file saved: ${playerDataFiles[0]}`);
    const { gunzipSync } = await import('node:zlib');
    const preReloadHex = await cdp.eval(`(async () => {
      const bytes = await window.CloudsWeb.readFile(${JSON.stringify(playerDataFiles[0])});
      return bytes ? Array.from(bytes) : null;
    })()`);
    const preRaw = gunzipSync(Buffer.from(preReloadHex));
    const vfsKeys = await cdp.eval(`window.CloudsWeb.vfsList('saves/New World')`);
    const vfsBytes = await cdp.eval(`Array.from(window.CloudsWeb.vfsRead(${JSON.stringify(playerDataFiles[0])}) || [])`);
    const vfsRaw = vfsBytes.length ? gunzipSync(Buffer.from(vfsBytes)) : Buffer.alloc(0);
    console.log('[test_wasm] Pre-reload IDB Pos:', preRaw.includes(Buffer.from('Pos')), 'len:', preRaw.length, '| Rust VFS Pos:', vfsRaw.includes(Buffer.from('Pos')), 'len:', vfsRaw.length, '| Rust VFS keys:', vfsKeys);
    console.log('[test_wasm] Rust VFS playerdat ascii:', vfsRaw.toString('latin1').replace(/[^\x20-\x7e]/g, '.'));

    // Verify #btn-reload-game exists in top bar
    const hasReloadBtn = await cdp.eval(`Boolean(document.getElementById('btn-reload-game'))`);
    if (!hasReloadBtn) {
      throw new Error('Expected #btn-reload-game in top bar');
    }

    // Trigger Pause -> click "Save and Quit to Title" and assert #quit-modal does NOT appear
    console.log('[test_wasm] Opening pause menu and clicking Save and Quit to Title...');
    await cdp.eval(`window.CloudsWeb.requestPause()`);
    await sleep(400);
    await cdp.clickAt(640, 522);
    await sleep(2500);
    const quitVisible = await cdp.eval(`!document.getElementById('quit-modal')?.hidden`);
    if (quitVisible) {
      throw new Error('#quit-modal appeared after Save and Quit to Title');
    }
    console.log('[test_wasm] Save and Quit to Title returned cleanly without triggering #quit-modal.');

    const savedPlayerLog = [...logs].reverse().find((l) => l.includes('[Clouds PlayerSave]'));
    if (!savedPlayerLog) {
      throw new Error('Expected [Clouds PlayerSave] log before reload');
    }
    console.log('[test_wasm] Captured saved player log:', savedPlayerLog);
    const afterQuitFlush = await cdp.eval(`window.CloudsWeb.syncVfs()`);
    console.log('[test_wasm] syncVfs() after Save&Quit flushed:', afterQuitFlush);
    const afterQuitVfsBytes = await cdp.eval(`Array.from(window.CloudsWeb.vfsRead(${JSON.stringify(playerDataFiles[0])}) || [])`);
    const afterQuitVfsRaw = afterQuitVfsBytes.length ? gunzipSync(Buffer.from(afterQuitVfsBytes)) : Buffer.alloc(0);
    const afterQuitIdbBytes = await cdp.eval(`(async () => { const b = await window.CloudsWeb.readFile(${JSON.stringify(playerDataFiles[0])}); return b ? Array.from(b) : []; })()`);
    const afterQuitIdbRaw = afterQuitIdbBytes.length ? gunzipSync(Buffer.from(afterQuitIdbBytes)) : Buffer.alloc(0);
    console.log('[test_wasm] After Save&Quit Rust VFS Pos:', afterQuitVfsRaw.includes(Buffer.from('Pos')), 'len:', afterQuitVfsRaw.length, '| IDB Pos:', afterQuitIdbRaw.includes(Buffer.from('Pos')), 'len:', afterQuitIdbRaw.length);

    // Reload page, open Options -> World Saves, and verify TestWorld still shows > 0 files
    console.log('[test_wasm] Reloading page to verify world persistence in Options & Worlds...');
    await cdp.send('Page.reload', { ignoreCache: false });
    await sleep(1000);
    await waitUntil(
      () => cdp.eval(`document.readyState === 'complete' && Boolean(window.CloudsWeb) && Boolean(document.getElementById('btn-open-options'))`),
      'Page ready after reload',
    );
    await cdp.eval(`document.getElementById('btn-open-options').click(); document.getElementById('tab-worlds').click();`);
    await sleep(800);
    const worldListText = await cdp.eval(`document.getElementById('world-list')?.innerText || ''`);
    console.log('[test_wasm] World list after reload:', worldListText.replace(/\n/g, ' | '));
    if (!worldListText.includes('New World') || /\b0 files\b/.test(worldListText)) {
      throw new Error(`Expected New World with > 0 files after reload, got: ${worldListText}`);
    }

    // Verify exporting "New World" builds a non-empty zip containing level.dat
    const exportedZipLen = await cdp.eval(`(async () => {
      const files = (await window.CloudsWeb.listFiles('saves/New World')).filter((p) => !p.endsWith('/.clouds_world'));
      const zipObj = {};
      for (const p of files) {
        zipObj[p.slice('saves/New World/'.length)] = await window.CloudsWeb.readFile(p);
      }
      if (!zipObj['level.dat']) return 0;
      const zipped = window.fflate.zipSync(zipObj, { level: 6 });
      return zipped.byteLength;
    })()`);
    console.log(`[test_wasm] Exported "New World" zip size: ${exportedZipLen} bytes`);
    if (!exportedZipLen || exportedZipLen <= 0) {
      throw new Error('Expected non-empty exported .zip containing level.dat');
    }

    // Verify players/data/<uuid>.dat is non-empty AFTER reload
    const postReloadPlayerData = await cdp.eval(`(async () => {
      const files = await window.CloudsWeb.listFiles('saves/New World/players/data');
      if (!files || files.length === 0) return { count: 0, size: 0 };
      const bytes = await window.CloudsWeb.readFile(files[0]);
      return { count: files.length, path: files[0], size: bytes?.byteLength || 0 };
    })()`);
    console.log('[test_wasm] Post-reload playerdata check:', postReloadPlayerData);
    if (!postReloadPlayerData.count || postReloadPlayerData.size <= 0) {
      throw new Error(`Expected non-empty players/data/*.dat after reload, got ${JSON.stringify(postReloadPlayerData)}`);
    }
    const playerDatHex = await cdp.eval(`(async () => {
      const files = await window.CloudsWeb.listFiles('saves/New World/players/data');
      const bytes = await window.CloudsWeb.readFile(files[0]);
      return Array.from(bytes);
    })()`);
    const rawNbt = gunzipSync(Buffer.from(playerDatHex));
    console.log('[test_wasm] Post-reload playerdat contains "Pos":', rawNbt.includes(Buffer.from('Pos')), 'len:', rawNbt.length);

    // Re-enter "New World" and assert [Clouds PlayerLoad] matches [Clouds PlayerSave]
    const loadLogStartIdx = logs.length;
    // Verify Offline Account Switcher + clouds_settings_v1 persistence before re-entering world
    await cdp.eval(`(() => {
      document.getElementById('tab-accounts').click();
      const inp = document.getElementById('input-add-account');
      inp.value = 'TestPlayer2';
      document.getElementById('btn-add-account').click();
    })()`);
    const persisted = await cdp.eval(`JSON.parse(localStorage.getItem('clouds_settings_v1') || '{}')`);
    if (persisted.username !== 'TestPlayer2' || !Array.isArray(persisted.accounts) || !persisted.accounts.includes('TestPlayer2')) {
      throw new Error(`Account switcher did not persist TestPlayer2 in clouds_settings_v1: ${JSON.stringify(persisted)}`);
    }
    console.log('[test_wasm] Offline account switcher persisted TestPlayer2 cleanly.');

    // Verify hotbar 1-9 and drop keybinds are rendered in Settings -> Keybinds
    const keybindCount = await cdp.eval(`(() => {
      document.getElementById('tab-general').click();
      return document.getElementById('keybind-list')?.children.length || 0;
    })()`);
    console.log(`[test_wasm] Settings -> Keybinds entries: ${keybindCount}`);
    if (keybindCount < 21) {
      throw new Error(`Expected >= 21 keybinds (including hotbar 1-9, drop, zoom), got ${keybindCount}`);
    }

    // Switch back to CloudWalker so New World loads the same player UUID
    await cdp.eval(`(() => {
      const cfg = JSON.parse(localStorage.getItem('clouds_settings_v1') || '{}');
      cfg.username = 'CloudWalker';
      localStorage.setItem('clouds_settings_v1', JSON.stringify(cfg));
      window.CloudsWeb.config.username = 'CloudWalker';
      document.getElementById('btn-close-options').click();
      window.CloudsWeb.config.bootToTitle = false;
      window.CloudsWeb.config.worldName = 'New World';
      document.getElementById('btn-play-clouds').click();
    })()`);
    await waitUntil(
      () => logs.slice(loadLogStartIdx).some((l) => l.includes('[Clouds PlayerLoad]')),
      'PlayerLoad log after re-entering New World',
      60000,
    );
    const loadedPlayerLog = [...logs.slice(loadLogStartIdx)].reverse().find((l) => l.includes('[Clouds PlayerLoad]'));
    console.log('[test_wasm] Captured loaded player log:', loadedPlayerLog);
    const parsePlayerLog = (line) => {
      const m = line.match(/uuid=(\S+)\s+pos=\(([^)]+)\)\s+health=(\S+)\s+inv_slots=(\d+)/);
      return m ? { uuid: m[1], pos: m[2], health: m[3], inv_slots: m[4] } : null;
    };
    const savedParsed = parsePlayerLog(savedPlayerLog);
    const loadedParsed = parsePlayerLog(loadedPlayerLog);
    if (!savedParsed || !loadedParsed) {
      throw new Error(`Failed to parse player logs: saved=${savedPlayerLog} loaded=${loadedPlayerLog}`);
    }
    if (
      savedParsed.uuid !== loadedParsed.uuid ||
      savedParsed.pos !== loadedParsed.pos ||
      savedParsed.health !== loadedParsed.health ||
      savedParsed.inv_slots !== loadedParsed.inv_slots
    ) {
      throw new Error(`Player save/load mismatch! saved=${JSON.stringify(savedParsed)} loaded=${JSON.stringify(loadedParsed)}`);
    }
    console.log('[test_wasm] Verified saved player state == loaded player state:', loadedParsed);

    if (exceptions.length > 0) {
      throw new Error(`Uncaught browser exceptions: ${exceptions.join(' | ')}`);
    }
    if (forbiddenHits.length > 0) {
      throw new Error(`Forbidden log patterns detected:\n${forbiddenHits.join('\n')}`);
    }

    console.log('[test_wasm] ALL CHECKS PASSED!');
  } finally {
    cleanup();
  }
}

main()
  .then(() => {
    process.exit(0);
  })
  .catch((err) => {
    console.error('[test_wasm] FAILED:', err);
    process.exit(1);
  });
