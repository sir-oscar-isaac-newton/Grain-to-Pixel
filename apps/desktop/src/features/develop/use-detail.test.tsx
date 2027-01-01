import { act, renderHook } from '@testing-library/react';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { IpcError, type Recipe } from '../../shared/ipc';
import { ipc, makeRecipe, resetFake, state } from '../library/fake-ipc';
import { contains, coveredPart, visiblePart } from './detail-region';
import { DETAIL_REST_MS, useDetail, type FullSize } from './use-detail';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

const answerAtOnce = ipc.developRenderDetail.getMockImplementation() as NonNullable<
  ReturnType<typeof ipc.developRenderDetail.getMockImplementation>
>;

// The fake's full picture is 4096 x 2731: on a 2048 px preview, 1:1 is a zoom of 2.
const stage = { width: 900, height: 600 };
const picture = { width: 2048, height: 1366 };
const saved = makeRecipe('saved');
const edited = makeRecipe('auto');
const version = {};

interface Props {
  recipe: Recipe;
  x: number;
  /** The size of the full picture is not known yet. */
  unknown?: boolean;
}

let outcomes: string[] = [];
let flying = 0;
let mostFlying = 0;

/** A backend that takes `ms` and refuses a superseded request. */
function slowBackend(ms: number) {
  ipc.developRenderDetail.mockImplementation(async (id, recipe, region, seq) => {
    state.detailSeqs[id] = Math.max(state.detailSeqs[id] ?? seq, seq);
    flying += 1;
    mostFlying = Math.max(mostFlying, flying);
    await new Promise((resolve) => setTimeout(resolve, ms));
    flying -= 1;
    try {
      const detail = await answerAtOnce(id, recipe, region, seq);
      outcomes.push('drawn');
      return detail;
    } catch (error) {
      outcomes.push(error instanceof IpcError ? error.error.code : 'failed');
      throw error;
    }
  });
}

function useHarness({ recipe, x, unknown }: Props) {
  const [full, setFull] = useState<FullSize | null>(
    unknown ? null : { frameId: 'f1', width: 4096, height: 2731 },
  );
  const [offsets] = useState(() => new Map<number, { x: number; y: number }>());
  const offset = offsets.get(x) ?? { x, y: 0 };
  offsets.set(x, offset);
  return useDetail({
    frameId: 'f1',
    recipe,
    version,
    settled: true,
    enabled: true,
    view: { fit: false, zoom: 2, offset },
    stage,
    picture,
    full,
    onFull: setFull,
  });
}

const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms).then(() => undefined));
const calls = () => ipc.developRenderDetail.mock.calls;
const widths = () => calls().map((c) => Math.round(c[2].w * 4096));
const visibleAt = (x: number) =>
  visiblePart({ fit: false, zoom: 2, offset: { x, y: 0 } }, stage, { width: 4096, height: 2731 });

const open = () => renderHook(useHarness, { initialProps: { recipe: saved, x: 0 } });

describe('useDetail', () => {
  beforeEach(() => {
    resetFake();
    outcomes = [];
    flying = 0;
    mostFlying = 0;
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    ipc.developRenderDetail.mockImplementation(answerAtOnce);
  });

  it('asks for what shows at once, and for a margin around it once the view rests', async () => {
    const { result } = open();
    await advance(10);
    expect(widths()).toEqual([900]);
    expect(result.current.layer?.width).toBeLessThanOrEqual(902);
    await advance(DETAIL_REST_MS);
    expect(widths()).toEqual([900, 1800]);
    expect(result.current.layer?.width).toBeGreaterThanOrEqual(1800);
    await advance(2000);
    expect(calls()).toHaveLength(2);
  });

  it('keeps drawing through a long pan, one request at a time', async () => {
    slowBackend(100);
    const { result, rerender } = open();
    await advance(500);
    const drawn = new Set<number>();
    let x = 0;
    for (let i = 0; i < 150; i += 1) {
      x -= 10;
      rerender({ recipe: saved, x });
      await advance(16);
      if (result.current.layer) drawn.add(result.current.layer.seq);
    }
    // 2.4 s of panning at 100 ms a part.
    expect(drawn.size).toBeGreaterThan(10);
    expect(mostFlying).toBe(1);
    expect(outcomes.every((o) => o === 'drawn')).toBe(true);

    await advance(600);
    const layer = result.current.layer;
    const visible = visibleAt(x);
    expect(layer && visible && contains(coveredPart(layer), visible)).toBe(true);
    expect(widths().at(-1)).toBeGreaterThanOrEqual(1350);
  });

  it('keeps the part shown before below the new one', async () => {
    const { result, rerender } = open();
    await advance(DETAIL_REST_MS + 10);
    const first = result.current.layer;
    expect(result.current.under).toBeNull();
    // Past the margin.
    rerender({ recipe: saved, x: -600 });
    await advance(10);
    expect(result.current.layer?.seq).not.toBe(first?.seq);
    expect(result.current.under).toBe(first);
    // Back inside what lies below: nothing is asked for.
    const count = calls().length;
    rerender({ recipe: saved, x: -50 });
    await advance(10);
    expect(calls()).toHaveLength(count);
  });

  it('asks for another recipe at once, and never shows the old one for it', async () => {
    slowBackend(100);
    const { result, rerender } = open();
    await advance(20);
    rerender({ recipe: edited, x: 0 });
    expect(calls()).toHaveLength(2);
    expect(calls()[1]?.[1]).toBe(edited);
    // The first answer comes while the second is on its way.
    await advance(90);
    expect(result.current.layer).toBeNull();
    expect(result.current.under).toBeNull();
    await advance(20);
    expect([...(result.current.layer?.rgba.slice(0, 3) ?? [])]).toEqual([200, 100, 50]);
    expect(result.current.under).toBeNull();
  });

  it('does not ask again by itself for a part that failed', async () => {
    state.detailFail = 'The scan could not be read.';
    const { result, rerender } = open();
    await advance(1000);
    expect(calls()).toHaveLength(1);
    expect(result.current.error).toBe('The scan could not be read.');
    state.detailFail = null;
    rerender({ recipe: saved, x: -40 });
    await advance(10);
    expect(calls()).toHaveLength(2);
    expect(result.current.error).toBeNull();
  });

  it('does not ask again by itself for a size that failed', async () => {
    state.detailFail = 'The scan could not be read.';
    const { result, rerender } = renderHook(useHarness, {
      initialProps: { recipe: saved, x: 0, unknown: true } as Props,
    });
    act(() => result.current.learnSize());
    await advance(1000);
    expect(calls()).toHaveLength(1);
    expect(result.current.error).toBe('The scan could not be read.');
    state.detailFail = null;
    rerender({ recipe: saved, x: -40, unknown: true });
    await advance(10);
    expect(result.current.oneToOne).toBe(2);
    expect(result.current.error).toBeNull();
  });
});
