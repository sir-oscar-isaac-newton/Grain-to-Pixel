// The peak memory of the app while it exports one frame as a full-size 16-bit TIFF, from the
// Library view and from Develop with the 1:1 picture held, and while it exports that frame three
// times with edits made at 1:1 meanwhile. Part of measure-window.mjs.
//
// The export is started with the command the export dialog calls, since the dialog's folder picker
// is the system's. The memory is read from outside (memory-sampler.ps1).
/* global window, document */
import { spawn } from 'node:child_process';
import { mkdirSync, readdirSync, rmSync, statSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { processes, say, sleep, waitUntilUsable, withApp } from './window-app.mjs';
import { STALLED, enterOneToOne, onLibrary, openFrame, stepAtOneToOne } from './window-develop.mjs';
import { awaitIdle } from './window-probe.mjs';
import { memoryPeaks, passProblem, processTree, summary } from './window-stats.mjs';

const RUNS = 3;
const LIMIT = 1.5e9;
const SAMPLER = path.join(path.dirname(fileURLToPath(import.meta.url)), 'memory-sampler.ps1');
const STATES = {
  library: 'from the Library view',
  develop: 'from Develop, 1:1 picture held',
  // Last: its edits are saved with the frame.
  editing: 'from Develop, edited at 1:1 meanwhile',
};
/** How many times the frame is exported in one job while it is edited. */
const EDITED_COPIES = 3;
const RECIPES = { auto: 'automatic recipe', every_tool: 'every tool on' };

// Runs in the page: exports the library's frame, `copies` times in one job, and waits for its end.
async function exportFrame(folder, copies) {
  const tauri = window.__TAURI_INTERNALS__;
  const { items } = await tauri.invoke('frame_list', { query: { page: 0, page_size: 1 } });
  if (items.length === 0) throw new Error('the library has no frame');
  let end;
  const ended = new Promise((resolve) => {
    end = resolve;
  });
  for (const event of ['job://done', 'job://error']) {
    await tauri.invoke('plugin:event|listen', {
      event,
      target: { kind: 'Any' },
      handler: tauri.transformCallback((message) => end(message)),
    });
  }
  const started = performance.now();
  await tauri.invoke('export_start', {
    frameIds: Array(copies).fill(items[0].id),
    // The dialog's 16-bit preset.
    options: {
      format: 'tiff16',
      space: 'prophoto',
      jpeg_quality: 90,
      dest_dir: folder,
      template: '{roll}_{index:03}',
      write_metadata: true,
      long_edge: null,
      colour: 'auto',
      content: 'converted',
      negative_ir: false,
    },
  });
  const message = await ended;
  const ms = performance.now() - started;
  return { event: message.event, ms, visibility: document.visibilityState };
}

/** Samples the processes' memory while `body` runs. */
async function sampled(ids, stopFile, body) {
  rmSync(stopFile, { force: true });
  const child = spawn(
    'powershell.exe',
    [
      ...['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'Bypass', '-File', SAMPLER],
      ...['-Ids', ids.join(','), '-StopFile', stopFile],
    ],
    { stdio: ['ignore', 'pipe', 'inherit'] },
  );
  const lines = createInterface({ input: child.stdout })[Symbol.asyncIterator]();
  try {
    if ((await lines.next()).value !== 'ready') throw new Error('the memory sampler did not start');
    const result = await body();
    await sleep(500);
    writeFileSync(stopFile, '');
    const samples = JSON.parse((await lines.next()).value);
    return { result, samples };
  } finally {
    // It ends by itself once the file is there.
    writeFileSync(stopFile, '');
  }
}

/** Exports while one step of a slider after another is made at 1:1, and makes one more at the end. */
async function exportWhileEditing(cdp, folder) {
  let running = true;
  const exported = cdp.run(exportFrame, folder, EDITED_COPIES).finally(() => {
    running = false;
  });
  const steps = [];
  while (running) steps.push(await stepAtOneToOne(cdp));
  const result = await exported;
  const after = await stepAtOneToOne(cdp);
  const problem = [...steps, after].find((step) => step.problem)?.problem;
  if (problem) throw new Error(`a step at 1:1 during the export: ${problem}`);
  return { ...result, steps: steps.map((step) => step.total), after: after.total };
}

async function oneExport(context, library, state, work) {
  return withApp(context, library, async (app) => {
    let cdp;
    if (state !== 'library') {
      cdp = await onLibrary(app);
      const opened = await openFrame(cdp);
      if (opened.problem) return opened;
      if (!(await cdp.run(awaitIdle, 2000, 60_000))) return { problem: STALLED };
      const entered = await enterOneToOne(cdp);
      if (entered.problem) return entered;
      if (!(await cdp.run(awaitIdle, 2000, 60_000))) return { problem: STALLED };
    } else {
      cdp = await app.page();
      await cdp.run(waitUntilUsable);
    }
    await sleep(3000);
    const tree = processTree(processes(), app.child.pid);
    const folder = path.join(work, 'export');
    mkdirSync(folder, { recursive: true });
    const { result, samples } = await sampled(
      tree.map((p) => p.pid),
      path.join(work, 'stop-sampling'),
      () =>
        state === 'editing' ? exportWhileEditing(cdp, folder) : cdp.run(exportFrame, folder, 1),
    );
    if (result.event !== 'job://done') throw new Error('the export failed');
    const files = readdirSync(folder);
    const copies = state === 'editing' ? EDITED_COPIES : 1;
    if (files.length !== copies) throw new Error(`the export wrote ${files.length} files`);
    const bytes = statSync(path.join(folder, files[0])).size;
    rmSync(folder, { recursive: true, force: true });
    const problem = passProblem(result);
    if (problem) return { problem };
    return {
      ...memoryPeaks(samples),
      processes: tree.length,
      samples: samples.length,
      exportMs: result.ms,
      fileBytes: bytes,
      steps: result.steps,
      after: result.after,
    };
  });
}

const mb = (values) => {
  const s = summary(values);
  return `median ${(s.median / 1e6).toFixed(0)} MB, worst ${(s.max / 1e6).toFixed(0)} MB`;
};

function report(label, all) {
  const runs = all.filter((r) => !r.problem);
  for (const run of all) if (run.problem) say(`${label}: NOT MEASURED, ${run.problem}`);
  if (runs.length === 0) return;
  const first = runs[0];
  say(
    `${label}: ${first.processes} processes, n=${runs.length}, export ${(summary(runs.map((r) => r.exportMs)).median / 1000).toFixed(1)} s, file ${(first.fileBytes / 1e6).toFixed(0)} MB, ${runs.map((r) => r.samples).join('/')} samples`,
  );
  if (first.steps) {
    const steps = summary(runs.flatMap((r) => r.steps));
    say(
      `${label}: a step at 1:1 to its picture, during the export median ${steps.median.toFixed(0)} ms, worst ${steps.max.toFixed(0)} ms, n=${steps.n}; after it ${runs.map((r) => r.after.toFixed(0)).join('/')} ms`,
    );
  }
  for (const [who, key] of [
    ['app process', 'app'],
    ['with WebView2', 'all'],
  ]) {
    for (const [what, figure] of [
      ['private bytes', 'privateBytes'],
      ['working set', 'workingSet'],
    ]) {
      const peaks = runs.map((r) => r.peak[key][figure]);
      const verdict = Math.max(...peaks) <= LIMIT ? 'within' : 'OVER';
      say(
        `${label}, ${who}, ${what}: before ${mb(runs.map((r) => r.base[key][figure]))}; peak ${mb(peaks)} (${verdict} ${LIMIT / 1e6} MB)`,
      );
    }
  }
}

export async function exportMemory(context, libraries, work) {
  const results = {};
  for (const [recipe, name] of Object.entries(RECIPES)) {
    for (const [state, where] of Object.entries(STATES)) {
      const runs = [];
      for (let run = 0; run < RUNS; run += 1) {
        runs.push(await oneExport(context, libraries[recipe], state, work));
      }
      report(`d) export memory, TIFF 16, ${name}, ${where}`, runs);
      results[`${recipe} ${state}`] = runs;
    }
  }
  return results;
}
