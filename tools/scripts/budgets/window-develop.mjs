// The Develop view's rows of the performance budgets, measured in the window from the user's action
// to the changed picture on screen: opening a frame, a slider change and a drag, and the 1:1 view.
// Part of measure-window.mjs; see window-probe.mjs for where the clock stops.
import { say, sleep, waitUntilUsable, withApp } from './window-app.mjs';
import {
  awaitIdle,
  awaitPicture,
  frameFacts,
  installProbe,
  locate,
  mark,
  since,
} from './window-probe.mjs';
import { dragFigures, median, pictureTimes, summary } from './window-stats.mjs';

const OPEN_RUNS = 5;
const SLIDER_RUNS = 7;
const DRAG_RUNS = 3;
const DETAIL_RUNS = 5;
/** Time between pointer moves of a continuing drag, and how long it lasts. */
const CADENCES_MS = [15, 100, 400];
const DRAG_MS = 3000;
/** The long edge of the sharp preview; while dragging the view asks for less (use-develop.ts). */
const RELEASE_EDGE = 2048;

const SLIDER = 'Exposure';
/** A noise change cannot start from the picture kept after noise reduction (ADR 0016). */
const NOISE_SLIDER = 'Luminance';
const RECIPES = { auto: 'automatic recipe', every_tool: 'every tool on' };

// No two drags in a row end on the same pixel, so that each one has a new picture to wait for.
let ends = 0;
const nextEnd = (dx) => dx + 2 * (ends++ % 2);

const figure = (values) => {
  const s = summary(values);
  return `median ${s.median.toFixed(0)} ms, worst ${s.max.toFixed(0)} ms, n=${s.n}`;
};

/** One line for the totals and one for where the time went (medians). */
function report(label, runs, limit) {
  const measured = runs.filter((r) => !r.problem);
  for (const run of runs) if (run.problem) say(`${label}: NOT MEASURED, ${run.problem}`);
  if (measured.length === 0) return;
  const total = summary(measured.map((r) => r.total));
  const verdict = limit ? `; limit ${limit} ms: ${total.max <= limit ? 'met' : 'MISSED'}` : '';
  say(`${label}: ${figure(measured.map((r) => r.total))}${verdict}`);
  const parts = Object.keys(measured[0])
    .filter((key) => !['total', 'sharp', 'edge'].includes(key))
    .map((key) => `${key} ${median(measured.map((r) => r[key])).toFixed(0)} ms`);
  say(`${label}, medians: ${parts.join(', ')}`);
}

/** Does `action`, waits for the picture it leads to, and returns the times on the way. */
async function timed(cdp, action, want, timeoutMs = 20_000) {
  const from = await cdp.run(mark);
  await action();
  const seen = await cdp.run(awaitPicture, from, want, timeoutMs);
  return seen.problem ? seen : pictureTimes(seen);
}

export const STALLED = 'the view did not come to rest';
class Stalled extends Error {}

async function idle(cdp) {
  if (!(await cdp.run(awaitIdle, 1200, 60_000))) throw new Stalled(STALLED);
}

/** Runs `body`. A view that stalls ends it and is reported; what was measured before it counts. */
async function untilStalled(label, body) {
  try {
    await body();
  } catch (error) {
    if (!(error instanceof Stalled)) throw error;
    say(`${label}: the rest of this run NOT MEASURED, ${error.message}`);
  }
}

/** The app on its Library view with the probe in place. */
export async function onLibrary(app) {
  const cdp = await app.page();
  await cdp.run(waitUntilUsable);
  await sleep(3000);
  await cdp.run(installProbe);
  return cdp;
}

/**
 * Double-clicks the frame in the grid; times to the first picture of the Develop view, which may be
 * smaller than the sharp one that follows, and `sharp`, the time to that one. The frame is not
 * selected before, as when a user opens it.
 */
export async function openFrame(cdp) {
  const cell = await cdp.run(locate, {});
  const from = await cdp.run(mark);
  await cdp.click(cell, 2);
  const want = { input: 'dblclick', kind: 'preview' };
  const first = await cdp.run(awaitPicture, from, want, 20_000);
  if (first.problem) return first;
  const sharp = await cdp.run(awaitPicture, from, { ...want, maxEdge: RELEASE_EDGE }, 20_000);
  if (sharp.problem) return sharp;
  return {
    ...pictureTimes(first),
    sharp: sharp.picture.frame - sharp.input.at,
    edge: first.request.maxEdge,
  };
}

async function undo(cdp) {
  await cdp.key('z', 'KeyZ', 90, 2);
  await idle(cdp);
}

const arrowRight = (cdp) => cdp.key('ArrowRight', 'ArrowRight', 39);

/** Opens a tab of the Develop view: a slider of a closed tab cannot take the focus. */
async function openTab(cdp, name) {
  await cdp.click(await cdp.run(locate, { tab: name }));
}

/** One step of a slider by key: the view takes it as released and asks for the sharp preview. */
async function keyStep(cdp) {
  await cdp.run(locate, { slider: SLIDER, focus: true });
  const times = await timed(cdp, () => arrowRight(cdp), {
    input: 'keydown',
    kind: 'preview',
    maxEdge: RELEASE_EDGE,
  });
  await idle(cdp);
  await undo(cdp);
  return times;
}

/** One step of a drag (the thumb held and moved a few pixels), and then its release. */
async function dragStep(cdp) {
  const thumb = await cdp.run(locate, { slider: SLIDER });
  await cdp.mouse('mouseMoved', thumb);
  await cdp.mouse('mousePressed', thumb, { buttons: 1, clickCount: 1 });
  await sleep(300);
  const to = { x: thumb.x + nextEnd(3), y: thumb.y };
  const moved = await timed(cdp, () => cdp.mouse('mouseMoved', to, { buttons: 1 }), {
    input: 'pointermove',
    kind: 'preview',
    below: RELEASE_EDGE,
  });
  await idle(cdp);
  const released = await timed(cdp, () => cdp.mouse('mouseReleased', to, { clickCount: 1 }), {
    input: 'pointerup',
    kind: 'preview',
    maxEdge: RELEASE_EDGE,
  });
  await idle(cdp);
  await undo(cdp);
  return { moved, released };
}

/** A drag that goes on: the thumb moves to and fro for some seconds, then rests, still held. */
async function continuingDrag(cdp, cadenceMs) {
  const thumb = await cdp.run(locate, { slider: SLIDER });
  await cdp.mouse('mouseMoved', thumb);
  await cdp.mouse('mousePressed', thumb, { buttons: 1, clickCount: 1 });
  await sleep(300);
  const from = await cdp.run(mark);
  const sent = [];
  const end = Date.now() + DRAG_MS;
  // To and fro by 2 px a step, 30 px either way, so that every move changes the value. The moves
  // are not awaited: a mouse does not wait for the page.
  for (let step = 1; Date.now() < end; step += 1) {
    const x = thumb.x + 30 - Math.abs(((2 * step + 90) % 120) - 60);
    sent.push(cdp.mouse('mouseMoved', { x, y: thumb.y }, { buttons: 1 }));
    await sleep(cadenceMs);
  }
  const rest = { x: thumb.x + nextEnd(7), y: thumb.y };
  sent.push(cdp.mouse('mouseMoved', rest, { buttons: 1 }));
  await Promise.all(sent);
  await idle(cdp);
  const log = await cdp.run(since, from);
  await cdp.mouse('mouseReleased', rest, { clickCount: 1 });
  await idle(cdp);
  await undo(cdp);
  return log.hidden ? { problem: 'the window was hidden' } : dragFigures(log, RELEASE_EDGE);
}

function reportDrags(label, runs) {
  const measured = runs.filter((r) => !r.problem);
  for (const run of runs) if (run.problem) say(`${label}: NOT MEASURED, ${run.problem}`);
  if (measured.length === 0) return;
  const of = (key) => measured.map((r) => (Number.isFinite(r[key]) ? r[key].toFixed(0) : 'none'));
  say(
    `${label}: ${of('moves').join('/')} moves ${of('moveMs').join('/')} ms apart; renders asked for while moving ${of('asked').join('/')}, answered as superseded ${of('superseded').join('/')}; pictures shown while moving ${of('shown').join('/')}, long edge ${of('edgeMin').join('/')} to ${of('edgeMax').join('/')} px (one figure per run)`,
  );
  say(
    `${label}: between updated pictures, median ${of('betweenMs').join('/')} ms; longest without an update ${of('longestMs').join('/')} ms; lag of a shown picture behind its input, median ${of('lagMs').join('/')} ms, worst ${of('worstLagMs').join('/')} ms`,
  );
  say(`${label}: after the last move, its picture on screen after ${of('settleMs').join('/')} ms`);
}

async function opening(context, name, path) {
  const runs = [];
  for (let run = 0; run < OPEN_RUNS; run += 1) {
    // A new process each time, so that the frame is not in the backend's cache.
    await withApp(context, path, async (app) => {
      runs.push(await openFrame(await onLibrary(app)));
    });
  }
  report(`a) open in Develop to first picture, ${name}`, runs, 1500);
  const shown = runs.filter((r) => !r.problem);
  if (shown.length > 0) {
    say(
      `a) open in Develop to the sharp picture, ${name}: ${figure(shown.map((r) => r.sharp))}; the first picture's long edge ${shown.map((r) => r.edge).join('/')} px`,
    );
  }
  return runs;
}

async function slider(cdp, name) {
  const steps = [];
  const releases = [];
  const keys = [];
  const drags = Object.fromEntries(CADENCES_MS.map((cadence) => [cadence, []]));
  await untilStalled(`b) slider, ${name}`, async () => {
    for (let run = 0; run < SLIDER_RUNS; run += 1) {
      const { moved, released } = await dragStep(cdp);
      steps.push(moved);
      releases.push(released);
      keys.push(await keyStep(cdp));
    }
    for (const cadence of CADENCES_MS) {
      for (let run = 0; run < DRAG_RUNS; run += 1) {
        drags[cadence].push(await continuingDrag(cdp, cadence));
      }
    }
  });
  report(`b) slider, one drag step to its preview, ${name}`, steps, 100);
  report(`b) slider, release to the ${RELEASE_EDGE} px preview, ${name}`, releases);
  report(`b) slider, one key step to the ${RELEASE_EDGE} px preview, ${name}`, keys);
  for (const cadence of CADENCES_MS) {
    reportDrags(`b) continuing drag, a move every ${cadence} ms, ${name}`, drags[cadence]);
  }
  return { steps, releases, keys, drags };
}

const detail = (input) => ({ input, kind: 'detail', covers: true });

/** Clicks 1:1; times to the first region that fills the view. */
export async function enterOneToOne(cdp) {
  const button = await cdp.run(locate, { button: '1:1' });
  return timed(cdp, () => cdp.click(button), detail('click'));
}

/** One step of the Exposure slider at 1:1; times to the changed region on screen. */
export async function stepAtOneToOne(cdp) {
  await cdp.run(locate, { slider: SLIDER, focus: true });
  return timed(cdp, () => arrowRight(cdp), detail('keydown'), 60_000);
}

/**
 * From the Library: into the frame, into 1:1, two changes there and some pans. Each visit needs a
 * new app process, so that the full-size picture is not there yet.
 */
async function detailVisit(cdp, results) {
  const opened = await openFrame(cdp);
  if (opened.problem) {
    results.entering.push(opened);
    return;
  }
  await idle(cdp);
  results.entering.push(await enterOneToOne(cdp));
  await idle(cdp);

  // The two sliders are on different tabs.
  for (const [list, label, tab] of [
    [results.tone, SLIDER, 'Basic'],
    [results.noise, NOISE_SLIDER, 'Detail'],
  ]) {
    await openTab(cdp, tab);
    await cdp.run(locate, { slider: label, focus: true });
    list.push(await timed(cdp, () => arrowRight(cdp), detail('keydown')));
    await idle(cdp);
    await undo(cdp);
  }

  // Each drag jumps over the margin the view asked for, so a new region is needed, and together
  // they stay within one jump of the middle, inside the picture.
  const stage = await cdp.run(locate, { stage: true });
  const left = { x: Math.round(stage.left + stage.width * 0.08), y: stage.y };
  const right = { x: Math.round(stage.left + stage.width * 0.92), y: stage.y };
  const leftward = [right, left];
  const rightward = [left, right];
  for (const [start, to] of [leftward, rightward, rightward, leftward, leftward, rightward]) {
    await cdp.mouse('mouseMoved', start);
    await cdp.mouse('mousePressed', start, { buttons: 1, clickCount: 1 });
    results.pans.push(
      await timed(cdp, () => cdp.mouse('mouseMoved', to, { buttons: 1 }), detail('mousemove')),
    );
    await cdp.mouse('mouseReleased', to, { clickCount: 1 });
    await idle(cdp);
  }
}

async function detailRows(context, name, path) {
  const results = { entering: [], tone: [], noise: [], pans: [] };
  for (let run = 0; run < DETAIL_RUNS; run += 1) {
    await withApp(context, path, async (app) => {
      const cdp = await onLibrary(app);
      await untilStalled(`c) 1:1, ${name}`, () => detailVisit(cdp, results));
    });
  }
  report(`c) enter 1:1 to the first region, ${name}`, results.entering, 3000);
  report(`c) at 1:1, exposure step to the first region, ${name}`, results.tone, 3000);
  report(`c) at 1:1, noise luminance step to the first region, ${name}`, results.noise, 3000);
  report(`c) at 1:1, pan to another region, ${name}`, results.pans, 50);
  return results;
}

export async function develop(context, libraries) {
  const results = {};
  for (const [recipe, name] of Object.entries(RECIPES)) {
    const path = libraries[recipe];
    const result = { open: await opening(context, name, path) };
    await withApp(context, path, async (app) => {
      const cdp = await onLibrary(app);
      const opened = await openFrame(cdp);
      if (opened.problem) {
        // Only the slider: the 1:1 rows open the frame again in runs of their own.
        say(`b) slider, ${name}: NOT MEASURED, ${opened.problem}`);
        return;
      }
      await untilStalled(`b) ${name}`, async () => {
        await idle(cdp);
        const facts = await cdp.run(frameFacts);
        say(
          `frame in the window: ${facts.width} x ${facts.height} (${((facts.width * facts.height) / 1e6).toFixed(1)} MP), infrared ${facts.infrared}, dust ${facts.dust.cleaner} enabled ${facts.dust.enabled}, fallback ${facts.fallback}, dust_removal flag ${facts.dustFlag}; picture stage ${facts.stage} px at ${facts.pixelRatio}x`,
        );
        result.slider = await slider(cdp, name);
      });
    });
    result.detail = await detailRows(context, name, path);
    results[recipe] = result;
  }
  return results;
}
