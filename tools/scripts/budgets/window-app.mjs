// Drives the isolated build of the app for measure-window.mjs: its processes, its settings, and its
// window over WebView2's debugging port. Windows only.
/* global document, requestAnimationFrame */
import { spawn, spawnSync } from 'node:child_process';
import { existsSync, lstatSync, mkdirSync, readdirSync, rmSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { documentReplaced } from './window-stats.mjs';

export const IDENTIFIER = 'io.github.sir-oscar-isaac-newton.graintopixel';
export const SUFFIX = '.budget';
export const ISOLATED = IDENTIFIER + SUFFIX;
export const DEBUG_PORT = 9222;
export const MARKER = 'made-by-measure-window.txt';

export const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
export const say = (line) => console.log(`budget | ${line}`);

export function powershell(command) {
  const result = spawnSync(
    'powershell.exe',
    ['-NoProfile', '-NonInteractive', '-Command', command],
    { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 },
  );
  if (result.status !== 0) throw new Error(`powershell failed: ${result.stderr}`);
  return result.stdout.trim();
}

export function folders(identifier) {
  for (const name of ['APPDATA', 'LOCALAPPDATA']) {
    if (!process.env[name]) throw new Error(`${name} is not set`);
  }
  return [
    path.join(process.env.APPDATA, identifier),
    path.join(process.env.LOCALAPPDATA, identifier),
  ];
}

/** Every entry of a folder as `path|size|mtime`, sorted; nothing is opened. Empty if absent. */
export function listing(dir) {
  const rows = [];
  const walk = (next) => {
    const stat = lstatSync(next);
    const folder = stat.isDirectory();
    rows.push(`${path.relative(dir, next)}|${folder ? 0 : stat.size}|${stat.mtimeMs}`);
    if (folder) for (const name of readdirSync(next)) walk(path.join(next, name));
  };
  if (existsSync(dir)) walk(dir);
  return rows.sort();
}

/** Makes the folders, or takes those this script made before. Any other is refused. */
export function claimFolders(dirs) {
  for (const dir of dirs) {
    if (existsSync(dir) && !existsSync(path.join(dir, MARKER))) {
      throw new Error(`refused: ${dir} exists and was not made by this script`);
    }
  }
  for (const dir of dirs) {
    mkdirSync(dir, { recursive: true });
    writeFileSync(path.join(dir, MARKER), '');
  }
}

/** Removes the folders that carry this script's marker, and leaves any other. */
export function removeFolders(dirs) {
  for (const dir of dirs) {
    if (!existsSync(path.join(dir, MARKER))) continue;
    rmSync(dir, { recursive: true, force: true, maxRetries: 20, retryDelay: 500 });
  }
}

function writeSettings(library) {
  const [config] = folders(ISOLATED);
  const settings = { last_library: library, flags: { update_check: false } };
  writeFileSync(path.join(config, 'settings.json'), JSON.stringify(settings));
}

/** Every process with its parent and memory in bytes, null where the system gave no figures. */
export function processes() {
  const json = powershell(
    `$m = @{}; Get-CimInstance Win32_PerfRawData_PerfProc_Process | ForEach-Object { $m[[int]$_.IDProcess] = $_ };
     Get-CimInstance Win32_Process | ForEach-Object {
       $p = $m[[int]$_.ProcessId]
       [pscustomobject]@{ pid = [int]$_.ProcessId; parent = [int]$_.ParentProcessId; name = $_.Name
         kind = if ($_.CommandLine -match '--type=([a-z-]+)') { $Matches[1] } else { '' }
         created = if ($_.CreationDate) { ([DateTimeOffset]$_.CreationDate).ToUnixTimeMilliseconds() } else { 0 }
         privateWorkingSet = if ($p) { [int64]$p.WorkingSetPrivate } else { $null }
         privateBytes = if ($p) { [int64]$p.PrivateBytes } else { $null }
         workingSet = if ($p) { [int64]$p.WorkingSet } else { $null } }
     } | ConvertTo-Json -Compress`,
  );
  return JSON.parse(json);
}

/** The ids of WebView2 processes that belong to the isolated build. */
function isolatedWebViews() {
  const text = powershell(
    `Get-CimInstance Win32_Process -Filter "Name='msedgewebview2.exe'" |
       Where-Object { $_.CommandLine -like '*${ISOLATED}*' } | ForEach-Object { $_.ProcessId }; exit 0`,
  );
  return text ? text.split(/\r?\n/).map(Number) : [];
}

export async function debugPortAnswers() {
  try {
    const response = await fetch(`http://127.0.0.1:${DEBUG_PORT}/json/list`, {
      signal: AbortSignal.timeout(500),
    });
    return await response.json();
  } catch {
    return null;
  }
}

class App {
  constructor(exe, env) {
    this.startedAt = Date.now();
    this.child = spawn(exe, [], { stdio: 'ignore', env });
    this.exited = new Promise((resolve) => this.child.once('exit', resolve));
  }

  /** The debugger's page of the app's window, polled until it is there. */
  async page(timeoutMs = 60_000) {
    const deadline = Date.now() + timeoutMs;
    while (Date.now() < deadline) {
      if (this.child.exitCode !== null) throw new Error('the app exited early');
      const targets = await debugPortAnswers();
      const page = targets?.find((t) => t.type === 'page' && t.url.includes('tauri.localhost'));
      if (page) {
        this.cdp = await Cdp.connect(page.webSocketDebuggerUrl);
        return this.cdp;
      }
      await sleep(10);
    }
    throw new Error('the window did not open its debugging port');
  }

  /** Asks the window to close, and waits until the app and its WebView2 processes have gone. */
  async close() {
    this.cdp?.close();
    spawnSync('taskkill', ['/PID', String(this.child.pid)], { stdio: 'ignore' });
    const closed = await Promise.race([this.exited.then(() => true), sleep(10_000)]);
    if (!closed) {
      spawnSync('taskkill', ['/PID', String(this.child.pid), '/T', '/F'], { stdio: 'ignore' });
      await this.exited;
      say('note: the app did not close when asked and was ended');
    }
    const deadline = Date.now() + 60_000;
    for (let wait = 0; ; wait += 1) {
      const left = isolatedWebViews();
      if (left.length === 0) return;
      if (Date.now() > deadline) throw new Error(`WebView2 processes did not end: ${left}`);
      if (wait > 10) {
        for (const pid of left) spawnSync('taskkill', ['/PID', String(pid), '/F']);
      }
      await sleep(500);
    }
  }
}

/** Starts the app on `library`, runs `body(app)` and closes it whatever happens. */
export async function withApp({ exe, env }, library, body) {
  writeSettings(library);
  const app = new App(exe, env);
  try {
    return await body(app);
  } finally {
    await app.close();
  }
}

class Cdp {
  static async connect(url) {
    const socket = new WebSocket(url);
    await new Promise((resolve, reject) => {
      socket.addEventListener('open', resolve, { once: true });
      socket.addEventListener('error', () => reject(new Error('no debugger connection')), {
        once: true,
      });
    });
    return new Cdp(socket);
  }

  constructor(socket) {
    this.socket = socket;
    this.waiting = new Map();
    this.next = 0;
    socket.addEventListener('message', (event) => {
      const message = JSON.parse(event.data);
      const waiting = this.waiting.get(message.id);
      if (!waiting) return;
      this.waiting.delete(message.id);
      if (message.error) waiting.reject(new Error(message.error.message));
      else waiting.resolve(message.result);
    });
    // An app that goes away must not leave a call waiting.
    socket.addEventListener('close', () => {
      for (const { reject } of this.waiting.values()) reject(new Error('the window has gone'));
      this.waiting.clear();
    });
  }

  send(method, params = {}) {
    this.next += 1;
    const id = this.next;
    return new Promise((resolve, reject) => {
      this.waiting.set(id, { resolve, reject });
      this.socket.send(JSON.stringify({ id, method, params }));
    });
  }

  /**
   * Runs `body(...args)` in the page and returns what it resolves to. The first document of a
   * starting window can be replaced under the call, which is then made again.
   */
  async run(body, ...args) {
    const expression = `(${body})(...${JSON.stringify(args)})`;
    let result;
    for (let attempt = 0; !result; attempt += 1) {
      try {
        result = await this.send('Runtime.evaluate', {
          expression,
          awaitPromise: true,
          returnByValue: true,
        });
      } catch (error) {
        if (attempt >= 100 || !documentReplaced(error.message)) throw error;
        await sleep(10);
      }
    }
    // An error of the page itself is never tried again: that would repeat a measured step.
    if (result.exceptionDetails) {
      throw new Error(result.exceptionDetails.exception?.description ?? 'page error');
    }
    return result.result.value;
  }

  /** Real mouse input through the browser; `buttons` is 1 while the left button is held. */
  mouse(type, { x, y }, { buttons = 0, clickCount = 0 } = {}) {
    const button = type === 'mouseMoved' && buttons === 0 ? 'none' : 'left';
    return this.send('Input.dispatchMouseEvent', { type, x, y, button, buttons, clickCount });
  }

  async click(at, times = 1) {
    await this.mouse('mouseMoved', at);
    for (let clickCount = 1; clickCount <= times; clickCount += 1) {
      await this.mouse('mousePressed', at, { buttons: 1, clickCount });
      await this.mouse('mouseReleased', at, { clickCount });
    }
  }

  /** One key press. `modifiers` 2 is Ctrl. */
  async key(key, code, windowsVirtualKeyCode, modifiers = 0) {
    const event = { key, code, windowsVirtualKeyCode, modifiers };
    await this.send('Input.dispatchKeyEvent', { type: 'rawKeyDown', ...event });
    await this.send('Input.dispatchKeyEvent', { type: 'keyUp', ...event });
  }

  close() {
    this.socket.close();
  }
}

// Runs in the page. The Library view is usable when the grid has its frames, every cell on screen
// holds a decoded picture and the search field takes input.
export function waitUntilUsable(timeoutMs = 60_000) {
  const deadline = performance.now() + timeoutMs;
  performance.setResourceTimingBufferSize(100_000);
  const look = () => {
    const grid = document.querySelector('[role="grid"]');
    if (!grid || grid.getAttribute('aria-busy') !== 'false') return null;
    const box = grid.parentElement.getBoundingClientRect();
    const onScreen = [...grid.querySelectorAll('[role="gridcell"]')].filter((cell) => {
      const r = cell.getBoundingClientRect();
      return r.bottom > box.top && r.top < box.bottom;
    });
    const pictured = onScreen.every((cell) => {
      const img = cell.querySelector('img');
      return img && img.complete && img.naturalWidth > 0;
    });
    const search = document.querySelector('input[type="search"]');
    if (onScreen.length === 0 || !pictured || !search || search.disabled) return null;
    return { cellsOnScreen: onScreen.length };
  };
  return new Promise((resolve, reject) => {
    let atFirstLook = true;
    const poll = () => {
      let seen;
      try {
        seen = look();
      } catch (error) {
        reject(error);
        return;
      }
      if (!seen) {
        if (performance.now() > deadline) {
          reject(new Error('the Library view did not become usable'));
          return;
        }
        atFirstLook = false;
        setTimeout(poll, 4);
        return;
      }
      const ready = performance.now();
      const done = (drawn) => {
        const moment = drawn ? performance.now() : ready;
        resolve({
          ...seen,
          atFirstLook,
          drawn,
          at: performance.timeOrigin + moment,
          sinceNavigation: moment,
          visibility: document.visibilityState,
        });
      };
      // The frame after the pictures are there; a hidden window draws none.
      requestAnimationFrame(() => done(true));
      setTimeout(() => done(false), 1000);
    };
    poll();
  });
}
