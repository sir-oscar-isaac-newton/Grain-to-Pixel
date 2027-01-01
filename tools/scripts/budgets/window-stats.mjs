// The arithmetic of measure-window.mjs, kept apart so that it can be tested.

/** The value at share `p` (0 to 100) of `values`, interpolated between neighbours; NaN of none. */
export function percentile(values, p) {
  if (values.length === 0) return Number.NaN;
  const sorted = [...values].sort((a, b) => a - b);
  const at = ((sorted.length - 1) * p) / 100;
  const low = Math.floor(at);
  const high = Math.ceil(at);
  return sorted[low] + (sorted[high] - sorted[low]) * (at - low);
}

export const median = (values) => percentile(values, 50);

/** Median, best and worst of several runs. */
export function summary(values) {
  return {
    n: values.length,
    median: median(values),
    min: Math.min(...values),
    max: Math.max(...values),
  };
}

/**
 * What the intervals between animation frames say about a scroll. An interval is `late` when it is
 * over the frame period plus the tolerance, and a frame was `missed` when it is over one and a half
 * periods.
 */
export function frameIntervals(intervals, { periodMs = 1000 / 60, toleranceMs = 1 } = {}) {
  const share = (limit) =>
    intervals.length === 0 ? Number.NaN : intervals.filter((i) => i > limit).length;
  return {
    frames: intervals.length,
    medianMs: median(intervals),
    p95Ms: percentile(intervals, 95),
    p99Ms: percentile(intervals, 99),
    longestMs: intervals.length === 0 ? Number.NaN : Math.max(...intervals),
    lateShare: share(periodMs + toleranceMs) / intervals.length,
    missedShare: share(periodMs * 1.5) / intervals.length,
  };
}

/**
 * The process `rootPid` and all its descendants among `processes` (`{pid, parent, created}`). A
 * process older than its supposed parent is not a child: Windows reuses process ids.
 */
export function processTree(processes, rootPid) {
  const root = processes.find((p) => p.pid === rootPid);
  if (!root) return [];
  const tree = [root];
  const seen = new Set([rootPid]);
  for (let next = 0; next < tree.length; next += 1) {
    const parent = tree[next];
    for (const child of processes) {
      if (child.parent !== parent.pid || seen.has(child.pid)) continue;
      if (child.created < parent.created) continue;
      seen.add(child.pid);
      tree.push(child);
    }
  }
  return tree;
}

/** The ids of the processes the system gave no memory figures for. */
export function withoutFigures(processes) {
  return processes.filter((p) => p.privateWorkingSet === null).map((p) => p.pid);
}

/**
 * The affinity mask and the number of threads of the first `cores` cores, on a machine with
 * `physical` cores and `logical` processors. Windows numbers the threads of a core one after
 * the other. Cores with different numbers of threads cannot be told apart here.
 */
export function coreLimit(cores, { physical, logical }) {
  const perCore = logical / physical;
  if (!Number.isInteger(perCore)) throw new Error('the cores have different numbers of threads');
  if (!Number.isInteger(cores) || cores < 1 || cores > physical) {
    throw new Error(`--cores must be 1 to ${physical}`);
  }
  const threads = cores * perCore;
  // The mask is a signed 64 bit number where it is set, and larger than a Number holds exactly.
  if (threads > 63) throw new Error('more than 63 threads cannot be pinned');
  return { mask: (1n << BigInt(threads)) - 1n, threads };
}

/** Whether a debugger error means that the page's document was replaced under the call. */
export function documentReplaced(message) {
  return /^(Execution context was destroyed|Cannot find (default execution )?context|Inspected target navigated)/.test(
    message,
  );
}

/** The sum of each memory figure over `processes`, in bytes. */
export function sumMemory(processes) {
  const total = { privateWorkingSet: 0, privateBytes: 0, workingSet: 0 };
  for (const p of processes) {
    total.privateWorkingSet += p.privateWorkingSet;
    total.privateBytes += p.privateBytes;
    total.workingSet += p.workingSet;
  }
  return total;
}

/**
 * How often `bytes` holds `identifier` followed by `suffix`, and how often without it. An isolated
 * build has the first and none of the second.
 */
export function countIdentifier(bytes, identifier, suffix) {
  const full = Buffer.from(identifier + suffix);
  const bare = Buffer.from(identifier);
  const end = Buffer.from(suffix);
  let isolated = 0;
  let plain = 0;
  for (let at = bytes.indexOf(bare); at !== -1; at = bytes.indexOf(bare, at + 1)) {
    const after = bytes.subarray(at + bare.length, at + full.length);
    if (after.equals(end)) isolated += 1;
    else plain += 1;
  }
  return { isolated, plain };
}

/** Why a pass over the window does not count, or null: it must stay visible and drawn. */
export function passProblem({ visibility, drawn = true }) {
  if (visibility === 'stopped drawing') return 'the window stopped drawing';
  if (visibility !== 'visible') return `the window was ${visibility}`;
  return drawn ? null : 'the window drew no frame';
}

/** The entries of two folder listings that are only in one of them. */
export function listingChanges(before, after) {
  const was = new Set(before);
  const is = new Set(after);
  return { gone: before.filter((e) => !is.has(e)), added: after.filter((e) => !was.has(e)) };
}

/**
 * The times, in ms, from the user's input to the frame after the picture it led to (`total`), and
 * on the way. A request made before the one that brought the picture (opening the frame, or the
 * small region that learns the full size) is shown apart.
 */
export function pictureTimes({ input, open, request, picture, all = [] }) {
  const earlier = open ?? all.find((r) => r.cmd === request.cmd && r.at < request.at);
  const before = earlier
    ? {
        'UI before the first request': earlier.at - input.at,
        [open ? 'open' : 'size request']: earlier.answered - earlier.at,
        'UI between': request.at - earlier.answered,
      }
    : { 'UI before the request': request.at - input.at };
  return {
    total: picture.frame - input.at,
    ...before,
    'backend and IPC': request.answered - request.at,
    'UI after the answer': picture.drawn - request.answered,
    'wait for the frame': picture.frame - picture.drawn,
  };
}

const steps = (times) => times.slice(1).map((time, i) => time - times[i]);
const most = (values) => (values.length === 0 ? Number.NaN : Math.max(...values));

/**
 * What a drag's log says. The drag is the pointer moves, the last of which the pointer rests on;
 * a picture is `shown` while moving when its frame came before that. Its `lag` is from the move
 * whose value it shows (the last before its request). Sharp previews (`sharpEdge`) are left out.
 * NaN where there is nothing to say.
 */
export function dragFigures({ inputs, requests, pictures }, sharpEdge) {
  const moves = inputs.filter((i) => i.type === 'pointermove').map((i) => i.at);
  const first = moves[0];
  const last = moves.at(-1);
  const renders = requests.filter((r) => r.cmd === 'develop_render' && r.maxEdge < sharpEdge);
  const answered = pictures
    .filter((p) => p.kind === 'preview' && p.frame !== null)
    .map((p) => ({ frame: p.frame, request: renders.find((r) => r.seq === p.seq) }))
    .filter((p) => p.request);
  const shown = answered.filter((p) => p.frame <= last);
  const lags = shown.map((p) => p.frame - moves.findLast((move) => move <= p.request.at));
  const frames = shown.map((p) => p.frame);
  const asked = renders.filter((r) => r.at < last);
  const final = answered.find((p) => p.request.at >= last);
  return {
    moves: moves.length,
    moveMs: median(steps(moves)),
    asked: asked.length,
    superseded: asked.filter((r) => r.ok === false).length,
    shown: shown.length,
    betweenMs: median(steps(frames)),
    longestMs: most(steps([first, ...frames, last])),
    lagMs: median(lags),
    worstLagMs: most(lags),
    settleMs: final ? final.frame - last : Number.NaN,
    edgeMin: -most(asked.map((r) => -r.maxEdge)),
    edgeMax: most(asked.map((r) => r.maxEdge)),
  };
}

/**
 * The first and the highest reading of memory samples, each `[private bytes, working set]` per
 * process with the app's own first: for the app alone and for all processes together.
 */
export function memoryPeaks(samples) {
  const read = (sample) => {
    const total = (list) => ({
      privateBytes: list.reduce((sum, [bytes]) => sum + bytes, 0),
      workingSet: list.reduce((sum, [, set]) => sum + set, 0),
    });
    return { app: total(sample.slice(0, 1)), all: total(sample) };
  };
  const readings = samples.map(read);
  const peak = { app: {}, all: {} };
  for (const who of ['app', 'all']) {
    for (const figure of ['privateBytes', 'workingSet']) {
      peak[who][figure] = most(readings.map((r) => r[who][figure]));
    }
  }
  return { base: readings[0], peak };
}
