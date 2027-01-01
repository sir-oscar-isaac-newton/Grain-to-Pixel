import assert from 'node:assert/strict';
import { describe, it } from 'node:test';
import {
  coreLimit,
  countIdentifier,
  documentReplaced,
  dragFigures,
  frameIntervals,
  listingChanges,
  median,
  memoryPeaks,
  passProblem,
  percentile,
  pictureTimes,
  processTree,
  sumMemory,
  summary,
  withoutFigures,
} from './window-stats.mjs';

describe('percentile', () => {
  it('interpolates between neighbours and leaves the input as it was', () => {
    const values = [40, 10, 30, 20];
    assert.equal(percentile(values, 0), 10);
    assert.equal(percentile(values, 100), 40);
    assert.equal(median(values), 25);
    assert.ok(Math.abs(percentile(values, 95) - 38.5) < 1e-9);
    assert.deepEqual(values, [40, 10, 30, 20]);
  });

  it('is NaN of nothing', () => {
    assert.ok(Number.isNaN(percentile([], 50)));
  });

  it('summarizes runs', () => {
    assert.deepEqual(summary([3, 1, 2]), { n: 3, median: 2, min: 1, max: 3 });
  });
});

describe('frameIntervals', () => {
  it('counts late and missed frames', () => {
    const intervals = [16.6, 16.7, 16.8, 18, 33.4];
    const got = frameIntervals(intervals, { periodMs: 16.7, toleranceMs: 1 });
    assert.equal(got.frames, 5);
    assert.equal(got.medianMs, 16.8);
    assert.equal(got.longestMs, 33.4);
    assert.equal(got.lateShare, 0.4);
    assert.equal(got.missedShare, 0.2);
  });
});

describe('processTree', () => {
  const process = (pid, parent, created, memory = 1) => ({
    pid,
    parent,
    created,
    privateWorkingSet: memory,
    privateBytes: 2 * memory,
    workingSet: 3 * memory,
  });

  it('takes the root and its descendants, and not an older process with a reused parent id', () => {
    const all = [
      process(1, 0, 5),
      process(10, 1, 10, 100),
      process(11, 10, 11, 10),
      process(12, 11, 12, 1),
      process(13, 10, 2, 1000),
      process(20, 1, 10),
    ];
    const tree = processTree(all, 10);
    assert.deepEqual(
      tree.map((p) => p.pid),
      [10, 11, 12],
    );
    assert.deepEqual(sumMemory(tree), {
      privateWorkingSet: 111,
      privateBytes: 222,
      workingSet: 333,
    });
  });

  it('is empty when the root has gone', () => {
    assert.deepEqual(processTree([process(1, 0, 0)], 2), []);
  });
});

describe('withoutFigures', () => {
  it('names the processes without memory figures, and not one that uses none', () => {
    const figures = [5, 0, null].map((privateWorkingSet, pid) => ({ pid, privateWorkingSet }));
    assert.deepEqual(withoutFigures(figures), [2]);
  });
});

describe('coreLimit', () => {
  it('counts the threads of each core, one or two', () => {
    assert.deepEqual(coreLimit(4, { physical: 6, logical: 12 }), { mask: 0xffn, threads: 8 });
    assert.deepEqual(coreLimit(4, { physical: 8, logical: 8 }), { mask: 0xfn, threads: 4 });
  });

  it('has an exact mask for many threads', () => {
    const mask = (cores) => coreLimit(cores, { physical: 64, logical: 64 }).mask;
    assert.equal(mask(60), 0xfffffffffffffffn);
    assert.equal(mask(63), 0x7fffffffffffffffn);
  });

  it('refuses what it cannot pin', () => {
    assert.throws(() => coreLimit(32, { physical: 64, logical: 128 }), /63 threads/);
    assert.throws(() => coreLimit(7, { physical: 6, logical: 12 }), /1 to 6/);
    assert.throws(() => coreLimit(NaN, { physical: 6, logical: 12 }), /1 to 6/);
    assert.throws(() => coreLimit(4, { physical: 14, logical: 20 }), /different/);
  });
});

describe('documentReplaced', () => {
  it('knows the debugger errors of a replaced document, and no error of the page', () => {
    assert.ok(documentReplaced('Execution context was destroyed.'));
    assert.ok(documentReplaced('Cannot find context with specified id'));
    assert.ok(documentReplaced('Cannot find default execution context'));
    assert.ok(documentReplaced('Inspected target navigated or closed'));
    assert.ok(!documentReplaced('TypeError: canvas.getContext is not a function'));
  });
});

describe('countIdentifier', () => {
  it('tells the isolated identifier from the plain one', () => {
    const bytes = Buffer.from('x a.b.app.budget y a.b.app z a.b.app.budget');
    assert.deepEqual(countIdentifier(bytes, 'a.b.app', '.budget'), { isolated: 2, plain: 1 });
  });
});

describe('passProblem', () => {
  it('counts only a pass that stayed visible and drew', () => {
    assert.equal(passProblem({ visibility: 'visible' }), null);
    assert.equal(passProblem({ visibility: 'hidden' }), 'the window was hidden');
    assert.equal(passProblem({ visibility: 'stopped drawing' }), 'the window stopped drawing');
    assert.equal(passProblem({ visibility: 'visible', drawn: false }), 'the window drew no frame');
  });
});

describe('listingChanges', () => {
  it('sees a file that changed, appeared or went, whatever the counts', () => {
    const before = ['a|1|5', 'b|2|5'];
    assert.deepEqual(listingChanges(before, [...before]), { gone: [], added: [] });
    assert.deepEqual(listingChanges(before, ['a|1|5', 'b|2|6']), {
      gone: ['b|2|5'],
      added: ['b|2|6'],
    });
  });
});

describe('pictureTimes', () => {
  const picture = { drawn: 170, frame: 180 };
  const request = { cmd: 'develop_render', at: 50, answered: 150 };

  it('splits the time from the input to the frame', () => {
    assert.deepEqual(pictureTimes({ input: { at: 10 }, request, picture, all: [request] }), {
      total: 170,
      'UI before the request': 40,
      'backend and IPC': 100,
      'UI after the answer': 20,
      'wait for the frame': 10,
    });
  });

  it('shows an earlier request apart', () => {
    const open = { cmd: 'develop_open', at: 12, answered: 42 };
    const got = pictureTimes({ input: { at: 10 }, open, request, picture });
    assert.equal(got['UI before the first request'], 2);
    assert.equal(got.open, 30);
    assert.equal(got['UI between'], 8);
    const probe = { cmd: 'develop_render', at: 12, answered: 42 };
    const sized = pictureTimes({ input: { at: 10 }, request, picture, all: [probe, request] });
    assert.equal(sized['size request'], 30);
  });
});

describe('dragFigures', () => {
  const move = (at) => ({ type: 'pointermove', at });
  const render = (seq, at, ok = true, maxEdge = 768) => {
    return { cmd: 'develop_render', maxEdge, seq, at, ok };
  };
  const drawn = (seq, frame) => ({ kind: 'preview', seq, frame });

  it('counts the pictures shown while moving, their gaps and their lag', () => {
    const got = dragFigures(
      {
        inputs: [move(0), move(100), move(200), move(300)],
        requests: [
          render(1, 40),
          render(2, 140, true, 1024),
          render(3, 240, false),
          render(4, 340),
          render(5, 500, true, 2048),
        ],
        pictures: [drawn(1, 90), drawn(2, 190), drawn(4, 390), drawn(5, 600)],
      },
      2048,
    );
    assert.deepEqual(got, {
      moves: 4,
      moveMs: 100,
      asked: 3,
      superseded: 1,
      shown: 2,
      betweenMs: 100,
      longestMs: 110,
      lagMs: 90,
      worstLagMs: 90,
      settleMs: 90,
      edgeMin: 768,
      edgeMax: 1024,
    });
  });

  it('says that nothing was shown while a debounced drag went on', () => {
    const got = dragFigures(
      {
        inputs: [move(0), move(15), move(30)],
        requests: [render(1, 70)],
        pictures: [drawn(1, 130)],
      },
      2048,
    );
    assert.equal(got.asked, 0);
    assert.equal(got.shown, 0);
    assert.equal(got.longestMs, 30);
    assert.ok(Number.isNaN(got.lagMs));
    assert.equal(got.settleMs, 100);
  });
});

describe('memoryPeaks', () => {
  it('keeps the first reading and the highest, of the app and of all processes', () => {
    const got = memoryPeaks([
      [
        [10, 20],
        [1, 2],
      ],
      [
        [50, 60],
        [1, 2],
      ],
      [
        [40, 70],
        [30, 3],
      ],
    ]);
    assert.deepEqual(got.base, {
      app: { privateBytes: 10, workingSet: 20 },
      all: { privateBytes: 11, workingSet: 22 },
    });
    assert.deepEqual(got.peak, {
      app: { privateBytes: 50, workingSet: 70 },
      all: { privateBytes: 70, workingSet: 73 },
    });
  });
});
