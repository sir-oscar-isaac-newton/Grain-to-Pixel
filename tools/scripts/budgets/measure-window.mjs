#!/usr/bin/env node
// Measures the budgets of specification section 11 that need the real window: start time, idle
// memory, scrolling the Library grid over 5,000 frames, the Develop view from the user's action to
// the picture, and the peak memory of an export. Windows only.
//
//   node tools/scripts/budgets/measure-window.mjs --build
//   node tools/scripts/budgets/measure-window.mjs [--cores 4] [--only start,memory,scroll,develop,export]
//
// `--build` makes a release build with the e2e config (WebView2's debugging port 9222) and with
// tauri.budget.conf.json, which gives it another identifier, so that its settings and WebView2 data
// are in folders of their own. The program is moved to target/budgets. The script refuses to start
// any other build, writes settings.json only into that build's config folder, checks that the
// user's own two folders did not change, and removes its folders afterwards. The window must be on
// screen and the machine otherwise idle.
//
// `develop` and `export` import one real scan with infrared, copied from the folder
// `GTP_BUDGET_SCANS` (`GTP_BUDGET_SCAN` names the file), into temporary libraries; without the
// folder they are skipped.
//
// `--cores 4` pins this process to the first 4 cores before anything is started, so the app and its
// WebView2 processes inherit it.
import { spawnSync } from 'node:child_process';
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  mkdtempSync,
  readFileSync,
  renameSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { tmpdir } from 'node:os';
import path from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import {
  DEBUG_PORT,
  IDENTIFIER,
  ISOLATED,
  SUFFIX,
  claimFolders,
  debugPortAnswers,
  folders,
  listing,
  powershell,
  removeFolders,
  say,
} from './window-app.mjs';
import { develop } from './window-develop.mjs';
import { exportMemory } from './window-export.mjs';
import { idleMemory, scrolling, startTime } from './window-library.mjs';
import { coreLimit, countIdentifier, listingChanges } from './window-stats.mjs';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '../../..');
const BUILT = path.join(root, 'target', 'release', 'grain-to-pixel-desktop.exe');
const MEASURED = path.join(root, 'target', 'budgets', 'grain-to-pixel-budget.exe');
const STEPS = ['start', 'memory', 'scroll', 'develop', 'export'];

/** Refuses any build but the isolated one: its identifier is compiled into the program. */
function proveIsolation(exe) {
  const bytes = readFileSync(exe);
  const count = countIdentifier(bytes, IDENTIFIER, SUFFIX);
  if (count.isolated === 0 || count.plain > 0) {
    throw new Error(
      `refused: ${exe} is not the isolated build (identifier found ${count.isolated} times with ` +
        `"${SUFFIX}", ${count.plain} times without); run with --build first`,
    );
  }
  if (!bytes.includes(`--remote-debugging-port=${DEBUG_PORT}`)) {
    throw new Error(`refused: ${exe} was built without the e2e config`);
  }
  say(`isolation: ${count.isolated} x the isolated identifier in the program, 0 x the plain one`);
}

function build() {
  const overlay = path.join(here, 'tauri.budget.conf.json');
  const result = spawnSync(
    'pnpm',
    [
      ...['--filter', '@gtp/desktop', 'exec', 'tauri', 'build', '--no-bundle'],
      ...['--config', 'src-tauri/tauri.e2e.conf.json', '--config', `"${overlay}"`],
    ],
    { cwd: root, shell: true, stdio: 'inherit', env: { ...process.env, CARGO_BUILD_JOBS: '5' } },
  );
  if (result.status !== 0) throw new Error('the build failed');
  mkdirSync(path.dirname(MEASURED), { recursive: true });
  // Moved, not copied: no build with the debugging port stays where a release build is expected.
  renameSync(BUILT, MEASURED);
  say(`the program was moved to ${MEASURED}; nothing is left at ${BUILT}`);
}

/** Runs one of the ignored tests of budgets.rs that writes a library into `dir`. */
function makeLibrary(test, dir, env = {}) {
  const result = spawnSync(
    'cargo',
    [
      ...['test', '-p', 'gtp-app', '--release', '--test', 'budgets', '-j', '5', '--'],
      ...['--ignored', '--nocapture', '--exact', test],
    ],
    { cwd: root, stdio: 'inherit', env: { ...process.env, ...env, GTP_BUDGET_LIBRARY: dir } },
  );
  if (result.status !== 0) throw new Error('making a library failed');
}

/** One library with the imported scan per recipe, or null without the folder of scans. */
function scanLibraries(work) {
  const scans = process.env.GTP_BUDGET_SCANS;
  if (!scans || !existsSync(scans)) {
    say('develop and export: skipped, set GTP_BUDGET_SCANS to a folder of scans with infrared');
    return null;
  }
  const libraries = {};
  for (const recipe of ['auto', 'every_tool']) {
    const dir = path.join(work, recipe);
    makeLibrary('prepare_the_export_memory_library', dir, { GTP_BUDGET_RECIPE: recipe });
    libraries[recipe] = path.join(dir, 'library');
  }
  return libraries;
}

async function measure(context, only, work, starts) {
  const results = {};
  if (only.some((step) => ['start', 'memory', 'scroll'].includes(step))) {
    makeLibrary('make_the_window_libraries', work);
    const big = { name: 'Budgets', path: path.join(work, 'big') };
    const empty = { name: 'Empty', path: path.join(work, 'empty') };
    if (only.includes('start')) results.start = await startTime(context, big.path, starts);
    if (only.includes('memory')) {
      results.emptyMemory = await idleMemory(context, 'empty library', empty, 3);
      results.bigMemory = await idleMemory(context, '5,000 frames', big, 3);
    }
    if (only.includes('scroll')) results.scroll = await scrolling(context, big.path, 3);
  }
  if (only.includes('develop') || only.includes('export')) {
    const libraries = scanLibraries(work);
    if (libraries && only.includes('develop')) results.develop = await develop(context, libraries);
    if (libraries && only.includes('export')) {
      results.export = await exportMemory(context, libraries, work);
    }
  }
  return results;
}

/** Pins this process, and so all it starts from now on, to the first `cores` cores. */
function pin(cores, machine, env) {
  const { mask, threads } = coreLimit(cores, machine);
  powershell(`(Get-Process -Id ${process.pid}).ProcessorAffinity = ${mask}`);
  // rayon does not look at the affinity on Windows.
  process.env.RAYON_NUM_THREADS = String(threads);
  env.RAYON_NUM_THREADS = String(threads);
  env.GTP_BUDGET_CORES = String(cores);
  say(`pinned to ${cores} cores (mask ${mask}), RAYON_NUM_THREADS ${threads}`);
}

async function main(argv) {
  if (process.platform !== 'win32') throw new Error('Windows only');
  const value = (flag, otherwise) => {
    const at = argv.indexOf(flag);
    return at >= 0 ? argv[at + 1] : otherwise;
  };
  if (argv.includes('--build')) {
    build();
    return;
  }
  // Node 20 has WebSocket behind a flag.
  if (typeof WebSocket === 'undefined') {
    const again = spawnSync(
      process.execPath,
      ['--experimental-websocket', '--no-warnings', fileURLToPath(import.meta.url), ...argv],
      { stdio: 'inherit' },
    );
    process.exitCode = again.status ?? 1;
    return;
  }

  const machine = JSON.parse(
    powershell(
      `$p = @(Get-CimInstance Win32_Processor)
       @{ physical = ($p | Measure-Object NumberOfCores -Sum).Sum
          logical = ($p | Measure-Object NumberOfLogicalProcessors -Sum).Sum } | ConvertTo-Json`,
    ),
  );
  const cores = Number(value('--cores', machine.physical));
  const only = value('--only', STEPS.join(',')).split(',');
  const unknown = only.filter((step) => !STEPS.includes(step));
  if (unknown.length > 0) throw new Error(`unknown step ${unknown}; steps: ${STEPS}`);
  const env = { ...process.env };
  delete env.GTP_READY_FILE;
  delete env.GTP_BUDGET_CORES;
  if (cores !== machine.physical) pin(cores, machine, env);

  if (!existsSync(MEASURED)) throw new Error(`no measured build; run with --build first`);
  proveIsolation(MEASURED);
  if (await debugPortAnswers()) throw new Error(`port ${DEBUG_PORT} is already in use`);
  const isolated = folders(ISOLATED);
  claimFolders(isolated);
  const own = folders(IDENTIFIER);
  const before = own.map(listing);

  const work = mkdtempSync(path.join(tmpdir(), 'gtp-budget-window-'));
  try {
    // Run from the drive an installed app is on, not from the build folder.
    const exe = path.join(work, 'grain-to-pixel-desktop.exe');
    copyFileSync(MEASURED, exe);
    proveIsolation(exe);
    const results = await measure({ exe, env }, only, work, Number(value('--starts', 15)));
    writeFileSync(
      path.join(root, 'target', 'budgets', `window-${cores}-cores-${only.join('-')}.json`),
      JSON.stringify({ cores, ...results }),
    );
  } finally {
    removeFolders(isolated);
    rmSync(work, { recursive: true, force: true, maxRetries: 20, retryDelay: 500 });
    own.forEach((dir, i) => {
      const { gone, added } = listingChanges(before[i], listing(dir));
      const same = gone.length + added.length === 0;
      say(
        `user folder ${i === 0 ? 'config (APPDATA)' : 'data (LOCALAPPDATA)'}: ${
          same
            ? `unchanged, ${before[i].length} entries (path, size and time of each)`
            : `CHANGED, ${gone.length} entries gone or altered, ${added.length} new or altered`
        }`,
      );
    });
  }
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? '').href) {
  await main(process.argv.slice(2));
}
