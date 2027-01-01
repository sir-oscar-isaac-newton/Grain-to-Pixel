import { describe, expect, it } from 'vitest';
import {
  DRAG_START_EDGE,
  NOTHING_LEARNED,
  OPEN_MAX_EDGE,
  OPEN_UNKNOWN_EDGE,
  SIZE_LADDER,
  chooseEdge,
  cropShare,
  ladderEdge,
  learn,
  neededEdge,
  openingEdge,
  type DragModel,
} from './drag-size';

/** Drags for `steps` pictures on a computer where one of long edge `e` takes `time(e, i)` ms. */
function drag(
  time: (edge: number, step: number) => number,
  steps: number,
  needed: number | null = null,
  start: DragModel = NOTHING_LEARNED,
) {
  let model = start;
  const edges: number[] = [];
  for (let i = 0; i < steps; i += 1) {
    const choice = chooseEdge(model, needed);
    edges.push(choice.edge);
    model = learn(choice.model, choice.edge, time(choice.edge, i));
  }
  return { edges, model };
}

/** Round trips as measured: a fixed part and a part that grows with the pixels. */
const machine = (rate: number) => (edge: number) => 12 + rate * edge * edge;
/** Round trips measured on four cores, with the automatic recipe and with every tool on. */
const measured = (times: number[]) => (edge: number) =>
  times[SIZE_LADDER.indexOf(edge as 640)] ?? 0;
const FOUR_CORES = measured([31, 37, 59, 85, 130]);
const FOUR_CORES_EVERY_TOOL = measured([47, 56, 90, 141, 220]);

describe('the size of a drag picture', () => {
  it('starts at 768 when nothing is known', () => {
    expect(chooseEdge(NOTHING_LEARNED, null).edge).toBe(DRAG_START_EDGE);
  });

  it('goes up at once on a fast computer and down to the floor on a slow one', () => {
    expect(drag(machine(3e-6), 3).edges).toEqual([768, 1600, 1600]);
    expect(drag(machine(3e-4), 4).edges).toEqual([768, 640, 640, 640]);
  });

  it('takes the largest size that stays near the target', () => {
    expect(drag(FOUR_CORES, 6).edges.slice(-3)).toEqual([1024, 1024, 1024]);
    expect(drag(FOUR_CORES_EVERY_TOOL, 6).edges.slice(-3)).toEqual([768, 768, 768]);
  });

  it('is never larger than the screen needs, rounded up to the ladder, nor below 640', () => {
    const fast = machine(3e-6);
    expect(drag(fast, 3, 900).edges).toEqual([768, 1024, 1024]);
    expect(drag(fast, 2, 100).edges).toEqual([640, 640]);
    expect(drag(fast, 3, 5000).edges.at(-1)).toBe(1600);
    // Zoomed out and in again, what the times allow is still known.
    const { model } = drag(fast, 3, 700);
    expect(chooseEdge(model, 1600).edge).toBe(1600);
  });

  it('counts the zoom, the device pixels and what a crop takes away', () => {
    // 2048 preview pixels at zoom 0.4 are 819 CSS pixels.
    expect(ladderEdge(neededEdge(0.4, 1, 1))).toBe(1024);
    expect(ladderEdge(neededEdge(0.4, 1.5, 1))).toBe(1280);
    expect(ladderEdge(neededEdge(0.25, 1, 1))).toBe(640);
    // Half the scan is cropped away, so twice the size is asked for.
    expect(ladderEdge(neededEdge(0.25, 1, 0.5))).toBe(1024);
    expect(cropShare({ w: 0.5, h: 0.5 }, { width: 6000, height: 4000 })).toBe(0.5);
    // The long side of the cropped picture counts, whichever it is.
    expect(cropShare({ w: 0.25, h: 0.9 }, { width: 6000, height: 4000 })).toBeCloseTo(0.6, 9);
    expect(ladderEdge(9999)).toBe(1600);
    expect(ladderEdge(1280)).toBe(1280);
  });

  it('does not flip between two sizes when the times are noisy', () => {
    // 1024 takes just about the target, and every time is up to 8% off.
    let seed = 7;
    const noise = () => {
      seed = (seed * 48271) % 2147483647;
      return 0.92 + (seed / 2147483647) * 0.16;
    };
    for (const rate of [3.6e-5, 4.4e-5, 5.0e-5, 5.5e-5, 6.5e-5]) {
      const { edges } = drag((edge) => machine(rate)(edge) * noise(), 200);
      const changes = edges.filter((edge, i) => i > 4 && edge !== edges[i - 1]).length;
      expect(changes, `rate ${rate}`).toBeLessThanOrEqual(2);
    }
  });

  it('follows a change of the recipe within a few pictures, and shrugs off one stall', () => {
    const settled = drag(FOUR_CORES, 10).model;
    const heavier = drag(machine(2e-4), 5, null, settled);
    expect(heavier.edges.at(-1)).toBe(640);
    const lighter = drag(FOUR_CORES, 8, null, heavier.model);
    expect(lighter.edges.at(-1)).toBeGreaterThanOrEqual(768);

    const stalled = drag((edge, i) => (i === 0 ? 5000 : FOUR_CORES(edge)), 8, null, settled);
    expect(stalled.edges.at(-1)).toBeGreaterThanOrEqual(768);
    expect(stalled.edges.every((edge) => SIZE_LADDER.some((size) => size === edge))).toBe(true);
  });

  it('learns nothing from a time that is none', () => {
    expect(learn(NOTHING_LEARNED, 768, 0)).toBe(NOTHING_LEARNED);
    expect(learn(NOTHING_LEARNED, 768, Number.NaN)).toBe(NOTHING_LEARNED);
  });
});

describe('the size of the first picture of a frame', () => {
  const scan = { width: 6000, height: 4000 };
  const whole = { crop: { w: 1, h: 1 }, rot90: 0 };

  it('is what the fitted picture needs, at most 1280', () => {
    // A 3:2 picture fitted on 900 x 600 is 900 CSS pixels long.
    const stage = { width: 900, height: 600 };
    expect(openingEdge(stage, scan, whole, 1)).toBe(1024);
    expect(openingEdge(stage, scan, whole, 2)).toBe(OPEN_MAX_EDGE);
    // Turned, it is 600 long.
    expect(openingEdge(stage, scan, { ...whole, rot90: 1 }, 1)).toBe(640);
    expect(openingEdge({ width: 300, height: 200 }, scan, whole, 1)).toBe(640);
  });

  it('is 1024 while the stage has no size', () => {
    expect(openingEdge(null, scan, whole, 1)).toBe(OPEN_UNKNOWN_EDGE);
    expect(openingEdge({ width: 0, height: 0 }, scan, whole, 2)).toBe(OPEN_UNKNOWN_EDGE);
  });
});
