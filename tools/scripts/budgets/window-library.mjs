// The Library view's rows of the performance budgets: start time, idle memory and scrolling the
// grid over 5,000 frames. Part of measure-window.mjs.
/* global document, window, requestAnimationFrame */
import { powershell, processes, say, sleep, waitUntilUsable, withApp } from './window-app.mjs';
import {
  frameIntervals,
  median,
  passProblem,
  processTree,
  sumMemory,
  summary,
  withoutFigures,
} from './window-stats.mjs';

/** How long the app is left alone before its memory is read. */
const SETTLE_MS = 30_000;

const ms = (s) =>
  `median ${s.median.toFixed(0)} ms, worst ${s.max.toFixed(0)} ms, best ${s.min.toFixed(0)} ms, n=${s.n}`;
const mb = (s) => `median ${(s.median / 1e6).toFixed(0)} MB, worst ${(s.max / 1e6).toFixed(0)} MB`;

const treeIds = (app) => processTree(processes(), app.child.pid).map((p) => p.pid);

function affinities(pids) {
  const text = powershell(
    `Get-Process -Id ${pids.join(',')} -ErrorAction SilentlyContinue | ForEach-Object {
       try { '0x{0:X}' -f [int64]$_.ProcessorAffinity } catch { 'unreadable' } }; exit 0`,
  );
  const counts = {};
  for (const mask of text.split(/\r?\n/)) counts[mask] = (counts[mask] ?? 0) + 1;
  return Object.entries(counts)
    .map(([mask, n]) => `${mask} (${n} processes)`)
    .join(', ');
}

export async function startTime(context, library, runs) {
  const later = [];
  const navigation = [];
  let atFirstLook = 0;
  // The first launch also makes WebView2's profile folder.
  for (let run = 0; run <= runs; run += 1) {
    await withApp(context, library, async (app) => {
      const cdp = await app.page();
      const attached = Date.now() - app.startedAt;
      const usable = await cdp.run(waitUntilUsable);
      const total = usable.at - app.startedAt;
      const problem = passProblem(usable);
      if (problem) {
        say(`start, run ${run}: NOT MEASURED, ${problem}`);
        return;
      }
      if (usable.atFirstLook) atFirstLook += 1;
      if (run === 0) {
        say(`start, first launch with a new WebView2 profile: ${total.toFixed(0)} ms`);
        if (context.env.GTP_BUDGET_CORES) say(`affinity: ${affinities(treeIds(app))}`);
        return;
      }
      later.push(total);
      navigation.push(usable.sinceNavigation);
      if (run === 1) {
        say(`start: debugger attached at ${attached} ms, ${usable.cellsOnScreen} cells on screen`);
      }
    });
  }
  if (later.length === 0) {
    say('start: NOT MEASURED, no later launch drew the view');
    return null;
  }
  say(`start, later launches, process spawn to usable Library view: ${ms(summary(later))}`);
  say(`start, of which from the page's own start: ${ms(summary(navigation))}`);
  say(`start, runs already usable when the debugger first looked (upper bounds): ${atFirstLook}`);
  return { later, navigation };
}

async function readMemory(app) {
  let tree = processTree(processes(), app.child.pid);
  // A process that starts or ends while they are read has no figures; read again.
  for (let attempt = 0; withoutFigures(tree).length > 0; attempt += 1) {
    if (attempt === 5) throw new Error(`no memory figures for processes ${withoutFigures(tree)}`);
    await sleep(200);
    tree = processTree(processes(), app.child.pid);
  }
  const own = tree.filter((p) => p.pid === app.child.pid);
  // WebView2 names the kind of each of its processes; its browser process has none.
  const kinds = {};
  for (const p of tree) {
    const kind = p.pid === app.child.pid ? 'app' : p.kind || 'webview2-browser';
    kinds[kind] = (kinds[kind] ?? 0) + p.privateBytes;
  }
  return { count: tree.length, all: sumMemory(tree), own: sumMemory(own), kinds };
}

function reportMemory(label, readings) {
  if (readings.length === 0) {
    say(`${label}: NOT MEASURED`);
    return;
  }
  say(`${label}: ${readings.map((r) => r.count).join('/')} processes`);
  for (const [name, key] of [
    ['private working set', 'privateWorkingSet'],
    ['private bytes', 'privateBytes'],
    ['working set (shared pages counted once per process)', 'workingSet'],
  ]) {
    say(`${label}, all processes, ${name}: ${mb(summary(readings.map((r) => r.all[key])))}`);
    say(
      `${label}, the app's own process, ${name}: ${mb(summary(readings.map((r) => r.own[key])))}`,
    );
  }
  const byKind = Object.keys(readings[0].kinds).map(
    (kind) => `${kind} ${(median(readings.map((r) => r.kinds[kind] ?? 0)) / 1e6).toFixed(0)} MB`,
  );
  say(`${label}, private bytes by process (medians): ${byKind.join(', ')}`);
}

export async function idleMemory(context, label, library, runs) {
  const readings = [];
  for (let run = 0; run < runs; run += 1) {
    await withApp(context, library.path, async (app) => {
      // No debugger is attached while the memory is read.
      await sleep(SETTLE_MS);
      const reading = await readMemory(app);
      const cdp = await app.page();
      const state = await cdp.run(gridState);
      if (!state.text.includes(`Library: ${library.name}`)) {
        throw new Error(`the ${label} library was not on screen`);
      }
      const problem = passProblem(state);
      if (problem) say(`idle memory, ${label}, run ${run + 1}: NOT MEASURED, ${problem}`);
      else readings.push(reading);
    });
  }
  reportMemory(`idle memory, ${label}, ${SETTLE_MS / 1000} s after start`, readings);
  return readings;
}

// Runs in the page: what is in the document and what was asked for so far.
function gridState() {
  const grid = document.querySelector('[role="grid"]');
  const scroller = grid?.parentElement;
  return {
    text: document.body.innerText,
    rows: Number(grid?.getAttribute('aria-rowcount') ?? 0),
    columns: Number(grid?.getAttribute('aria-colcount') ?? 0),
    cells: grid?.querySelectorAll('[role="gridcell"]').length ?? 0,
    images: document.querySelectorAll('img').length,
    thumbnailRequests: performance
      .getEntriesByType('resource')
      .filter((e) => e.name.includes('frame_thumbnail')).length,
    scrollHeight: scroller?.scrollHeight ?? 0,
    clientHeight: scroller?.clientHeight ?? 0,
    width: window.innerWidth,
    height: window.innerHeight,
    pixelRatio: window.devicePixelRatio,
    visibility: document.visibilityState,
  };
}

// Runs in the page: whether frames are being drawn at all.
function framesInOneSecond() {
  return new Promise((resolve) => {
    let frames = 0;
    const count = () => {
      frames += 1;
      requestAnimationFrame(count);
    };
    requestAnimationFrame(count);
    setTimeout(() => resolve({ frames, visibility: document.visibilityState }), 1000);
  });
}

// Runs in the page: records the time between animation frames while the grid is scrolled from the
// top, by setting its position each frame (`speed` in pixels a second), or, with a speed of 0,
// while something else scrolls it, until `window.budgetStop` is set.
function record(speed, seconds) {
  const scroller = document.querySelector('[role="grid"]').parentElement;
  window.budgetStop = false;
  return new Promise((resolve) => {
    const intervals = [];
    let start;
    let previous;
    let cells = 0;
    let pictured = 0;
    let mostImages = 0;
    let hidden = document.visibilityState !== 'visible';
    const onVisibility = () => {
      hidden ||= document.visibilityState !== 'visible';
    };
    document.addEventListener('visibilitychange', onVisibility);
    const finish = (visibility, took) => {
      document.removeEventListener('visibilitychange', onVisibility);
      resolve({
        intervals,
        scrolled: scroller.scrollTop,
        picturedShare: pictured / cells,
        mostImages,
        seconds: took,
        visibility: hidden ? 'hidden' : visibility,
      });
    };
    // A window that stops drawing must not leave the script waiting.
    const guard = setTimeout(() => finish('stopped drawing', seconds), (seconds + 5) * 1000);
    const step = (now) => {
      if (start === undefined) start = now;
      else intervals.push(now - previous);
      previous = now;
      if (speed > 0) scroller.scrollTop = (speed * (now - start)) / 1000;
      if (intervals.length % 10 === 0) {
        const rendered = document.querySelectorAll('[role="gridcell"]');
        cells += rendered.length;
        for (const cell of rendered) {
          const img = cell.querySelector('img');
          if (img && img.complete && img.naturalWidth > 0) pictured += 1;
        }
        mostImages = Math.max(mostImages, document.querySelectorAll('img').length);
      }
      const end = scroller.scrollHeight - scroller.clientHeight - 1;
      const done =
        window.budgetStop ||
        now - start >= seconds * 1000 ||
        (speed > 0 && scroller.scrollTop >= end);
      if (!done) {
        requestAnimationFrame(step);
        return;
      }
      clearTimeout(guard);
      finish(document.visibilityState, (now - start) / 1000);
    };
    requestAnimationFrame(step);
  });
}

// Runs in the page.
function toTop() {
  document.querySelector('[role="grid"]').parentElement.scrollTop = 0;
  return new Promise((resolve) => setTimeout(resolve, 1500));
}

// Runs in the page.
function centreOfGrid() {
  const box = document.querySelector('[role="grid"]').parentElement.getBoundingClientRect();
  return { x: Math.round(box.left + box.width / 2), y: Math.round(box.top + box.height / 2) };
}

function reportScroll(label, all, periodMs) {
  const passes = all.filter((p) => !passProblem(p));
  all.forEach((pass, i) => {
    const problem = passProblem(pass);
    if (problem) say(`scroll ${label}, run ${i + 1}: NOT MEASURED, ${problem}`);
  });
  if (passes.length === 0) return;
  const stats = passes.map((p) => frameIntervals(p.intervals, { periodMs }));
  const of = (key, digits, scale = 1) =>
    stats.map((s) => (s[key] * scale).toFixed(digits)).join(' / ');
  say(
    `scroll ${label}: median ${of('medianMs', 1)} ms, p95 ${of('p95Ms', 1)} ms, p99 ${of('p99Ms', 1)} ms, longest ${of('longestMs', 1)} ms (one figure per run)`,
  );
  say(
    `scroll ${label}: over ${(periodMs + 1).toFixed(1)} ms ${of('lateShare', 2, 100)} %, over ${(periodMs * 1.5).toFixed(1)} ms ${of('missedShare', 2, 100)} %, frames ${stats.map((s) => s.frames).join(' / ')}`,
  );
  const first = passes[0];
  say(
    `scroll ${label}: ${(first.scrolled / first.seconds).toFixed(0)} px/s over ${first.seconds.toFixed(1)} s to ${first.scrolled.toFixed(0)} px; rendered cells with a decoded picture ${passes.map((p) => (p.picturedShare * 100).toFixed(1)).join(' / ')} %, most img elements ${Math.max(...passes.map((p) => p.mostImages))}`,
  );
}

export async function scrolling(context, library, runs) {
  const refresh = Number(
    powershell(
      '(Get-CimInstance Win32_VideoController | Select-Object -First 1).CurrentRefreshRate',
    ),
  );
  // Windows rounds 59.94 Hz down to 59.
  const periodMs = refresh === 59 ? 1001 / 60 : 1000 / refresh;
  say(
    `display refresh rate ${refresh} Hz as Windows reports it; frame period ${periodMs.toFixed(2)} ms`,
  );
  const passes = { steady: [], fast: [], wheel: [] };
  const after = [];
  const later = [];
  for (let run = 0; run < runs; run += 1) {
    await withApp(context, library, async (app) => {
      const cdp = await app.page();
      await cdp.run(waitUntilUsable);
      await sleep(3000);
      const drawing = await cdp.run(framesInOneSecond);
      if (drawing.visibility !== 'visible' || drawing.frames < 30) {
        say(
          `scroll, run ${run + 1}: NOT MEASURED, the window draws ${drawing.frames} frames a second (${drawing.visibility}); is it hidden or the screen locked?`,
        );
        return;
      }
      const start = await cdp.run(gridState);
      if (run === 0) {
        say(
          `grid: window ${start.width} x ${start.height} at ${start.pixelRatio}x, ${start.columns} columns, ${start.rows} rows, ${start.scrollHeight} px high, ${drawing.frames} frames in one second at rest`,
        );
        say(
          `lazy loading at start: ${start.cells} cells in the document, ${start.images} img elements, ${start.thumbnailRequests} thumbnail requests of 5000 frames`,
        );
      }
      await cdp.run(toTop);
      const steady = await cdp.run(record, 1500, 20);
      await cdp.run(toTop);
      const span = start.scrollHeight - start.clientHeight;
      const fast = await cdp.run(record, span / 30, 40);
      await cdp.run(toTop);
      // Mouse wheel input through the browser, as a fast wheel or touchpad gives.
      const recording = cdp.run(record, 0, 60);
      const at = await cdp.run(centreOfGrid);
      await cdp.send('Input.synthesizeScrollGesture', {
        ...at,
        yDistance: -45_000,
        speed: 3000,
        gestureSourceType: 'mouse',
        preventFling: true,
      });
      await cdp.run(() => {
        window.budgetStop = true;
      });
      const wheel = await recording;
      passes.steady.push(steady);
      passes.fast.push(fast);
      passes.wheel.push(wheel);
      const end = await cdp.run(gridState);
      say(
        `scroll run ${run + 1}: ${end.thumbnailRequests} thumbnail requests in all, ${end.images} img elements at the end`,
      );
      cdp.close();
      // Memory after a pass that was not drawn says nothing about scrolling.
      const drawn = [steady, fast, wheel].every((p) => !passProblem(p));
      await sleep(10_000);
      if (drawn) after.push(await readMemory(app));
      await sleep(50_000);
      if (drawn) later.push(await readMemory(app));
    });
  }
  for (const [name, list] of Object.entries(passes)) reportScroll(name, list, periodMs);
  reportMemory('memory 10 s after scrolling through 5,000 frames', after);
  reportMemory('memory 60 s after scrolling through 5,000 frames', later);
  return { periodMs, passes, after, later };
}
