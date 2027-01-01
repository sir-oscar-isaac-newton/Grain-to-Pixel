import { act, renderHook, waitFor } from '@testing-library/react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { IpcError, type Preview, type Recipe } from '../../shared/ipc';
import { ipc, makePreview, makeRecipe, resetFake, state } from '../library/fake-ipc';
import type { ScreenNow } from './drag-size';
import { RELEASE_EDGE, REST_MS, forgetDragTimes, useDevelop } from './use-develop';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

const answerAtOnce = ipc.developRender.getMockImplementation() as typeof ipc.developRender;

/** One request as the slow backend saw it. */
interface Request {
  id: string;
  tag: string;
  edge: number;
  /** Unanswered requests of this kind (small or sharp) when it was made, itself included. */
  beside: number;
  outcome: 'flying' | 'drawn' | 'cancelled' | 'failed';
}

let requests: Request[] = [];

const tagOf = (recipe: Recipe) => (recipe as unknown as { tag: string }).tag;

/** A backend that takes `time(edge)` ms and, as the real one, refuses a superseded request. */
function slowBackend(time: (edge: number) => number) {
  ipc.developRender.mockImplementation(async (id, recipe, edge, seq) => {
    state.previewSeqs[id] = Math.max(state.previewSeqs[id] ?? seq, seq);
    const sharp = edge === RELEASE_EDGE;
    const beside = requests.filter(
      (r) => r.outcome === 'flying' && (r.edge === RELEASE_EDGE) === sharp,
    ).length;
    const request: Request = {
      id,
      tag: tagOf(recipe),
      edge,
      beside: beside + 1,
      outcome: 'flying',
    };
    requests.push(request);
    await new Promise((resolve) => setTimeout(resolve, time(edge)));
    try {
      const picture = await answerAtOnce(id, recipe, edge, seq);
      request.outcome = 'drawn';
      return picture;
    } catch (error) {
      const cancelled = error instanceof IpcError && error.error.code === 'Cancelled';
      request.outcome = cancelled ? 'cancelled' : 'failed';
      throw error;
    }
  });
}

const drags = () => requests.filter((r) => r.edge !== RELEASE_EDGE);
const advance = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms).then(() => undefined));

type Hook = ReturnType<typeof renderHook<ReturnType<typeof useDevelop>, { id: string }>>;

/** Opens a frame with both its pictures answered, then takes the clock and slows the backend. */
async function opened(
  time: (edge: number) => number,
  screen?: { current: ScreenNow | null },
): Promise<Hook> {
  const hook = renderHook(({ id }) => useDevelop(id, screen), { initialProps: { id: 'f1' } });
  await waitFor(() => expect(hook.result.current.preview?.width).toBe(128));
  await waitFor(() => expect(hook.result.current.busy).toBe(false));
  ipc.developRender.mockClear();
  vi.useFakeTimers();
  slowBackend(time);
  return hook;
}

const move = (hook: Hook, tag: string) =>
  act(() => hook.result.current.setRecipe(makeRecipe(tag), { dragging: true }));
const release = (hook: Hook, tag: string) =>
  act(() => hook.result.current.setRecipe(makeRecipe(tag), { dragging: false }));

describe('useDevelop while a slider is dragged', () => {
  beforeEach(() => {
    resetFake();
    forgetDragTimes();
    requests = [];
  });
  afterEach(() => {
    vi.useRealTimers();
    ipc.developRender.mockImplementation(answerAtOnce);
  });

  it('keeps drawing, one request at a time, and ends on the last position', async () => {
    const hook = await opened(() => 45);
    const shown = new Set<number>();
    for (let i = 0; i < 200; i += 1) {
      move(hook, `m${i}`);
      await advance(16);
      shown.add(hook.result.current.preview?.seq ?? 0);
    }
    // 3.2 s of moves with 45 ms a picture.
    expect(shown.size).toBeGreaterThan(50);
    expect(drags().every((r) => r.beside === 1)).toBe(true);
    expect(requests.every((r) => r.edge !== RELEASE_EDGE && r.outcome !== 'cancelled')).toBe(true);

    await advance(100);
    expect(drags().at(-1)).toMatchObject({ tag: 'm199', outcome: 'drawn' });
    expect(hook.result.current.renderError).toBeNull();

    release(hook, 'done');
    expect(requests.at(-1)).toMatchObject({ tag: 'done', edge: RELEASE_EDGE });
    const count = requests.length;
    await advance(1000);
    expect(requests).toHaveLength(count);
    expect(hook.result.current.busy).toBe(false);
  });

  it('asks for smaller pictures on a slow computer than on a fast one', async () => {
    const slow = await opened((edge) => 12 + 3e-4 * edge * edge);
    for (let i = 0; i < 60; i += 1) {
      move(slow, `s${i}`);
      await advance(16);
    }
    expect(drags()[0]?.edge).toBe(768);
    expect(drags().at(-1)?.edge).toBe(640);
    slow.unmount();

    vi.useRealTimers();
    ipc.developRender.mockImplementation(answerAtOnce);
    forgetDragTimes();
    requests = [];
    const fast = await opened((edge) => 12 + 3e-6 * edge * edge);
    for (let i = 0; i < 20; i += 1) {
      move(fast, `f${i}`);
      await advance(16);
    }
    expect(drags().at(-1)?.edge).toBe(1600);
  });

  it('keeps what it learned for the next drag and the next frame', async () => {
    const hook = await opened((edge) => 12 + 3e-6 * edge * edge);
    move(hook, 'a');
    await advance(100);
    release(hook, 'b');
    await advance(100);
    hook.rerender({ id: 'f2' });
    await advance(200);
    requests = [];
    move(hook, 'c');
    expect(drags()).toMatchObject([{ id: 'f2', edge: 1600 }]);
  });

  it('is no larger than the screen needs at its zoom', async () => {
    // 2048 * 0.3 = 614 CSS pixels, of a picture cropped to 0.8 of the scan: 768.
    const screen = { current: { stage: { width: 900, height: 600 }, zoom: 0.3 } };
    const hook = await opened(() => 5, screen);
    for (let i = 0; i < 5; i += 1) {
      move(hook, `m${i}`);
      await advance(20);
    }
    expect(drags().map((r) => r.edge)).toEqual([768, 768, 768, 768, 768]);
    screen.current = { stage: { width: 900, height: 600 }, zoom: 2 };
    move(hook, 'zoomed');
    expect(drags().at(-1)?.edge).toBe(1600);
  });

  it('draws the sharp picture while the slider is held still, and goes small at the next move', async () => {
    const hook = await opened((edge) => (edge === RELEASE_EDGE ? 160 : 40));
    move(hook, 'a');
    await advance(REST_MS - 1);
    expect(requests.map((r) => r.edge)).toEqual([768]);
    await advance(1);
    expect(requests.at(-1)).toMatchObject({ tag: 'a', edge: RELEASE_EDGE });
    // The next move does not wait for the sharp one, which is superseded.
    await advance(20);
    move(hook, 'b');
    expect(requests.at(-1)).toMatchObject({ tag: 'b', outcome: 'flying' });
    expect(requests.at(-1)?.edge).toBeLessThan(RELEASE_EDGE);
    await advance(160);
    expect(requests.map((r) => r.outcome)).toEqual(['drawn', 'cancelled', 'drawn']);
    expect(hook.result.current.renderError).toBeNull();
    expect(hook.result.current.dragging).toBe(true);
    // Resting again gives the sharp picture again.
    await advance(REST_MS);
    expect(requests.at(-1)).toMatchObject({ tag: 'b', edge: RELEASE_EDGE });
  });

  it('asks for the sharp picture only after the drag request on its way is answered', async () => {
    const hook = await opened((edge) => (edge === RELEASE_EDGE ? 100 : 500));
    move(hook, 'a');
    await advance(100);
    move(hook, 'b');
    await advance(REST_MS + 100);
    expect(requests.map((r) => r.tag)).toEqual(['a']);
    await advance(100);
    // 'a' is answered: 'b' goes, and the sharp one waits for its answer too.
    expect(requests.map((r) => r.tag)).toEqual(['a', 'b']);
    await advance(500);
    expect(requests.map((r) => [r.tag, r.edge === RELEASE_EDGE])).toEqual([
      ['a', false],
      ['b', false],
      ['b', true],
    ]);
  });

  it('goes on after a request that failed or was cancelled', async () => {
    const hook = await opened(() => 30);
    ipc.developRender.mockRejectedValueOnce(new Error('The recipe could not be rendered.'));
    move(hook, 'a');
    await advance(16);
    expect(hook.result.current.renderError).toBe('The recipe could not be rendered.');
    ipc.developRender.mockRejectedValueOnce(
      new IpcError({ code: 'Cancelled', message: 'A newer preview was requested.' }),
    );
    move(hook, 'b');
    await advance(16);
    move(hook, 'c');
    await advance(40);
    expect(drags().at(-1)).toMatchObject({ tag: 'c', outcome: 'drawn' });
    expect(hook.result.current.renderError).toBeNull();
    expect(hook.result.current.busy).toBe(false);
  });

  it('sends nothing more once another frame is opened, or the view is closed', async () => {
    const hook = await opened(() => 50);
    move(hook, 'a');
    move(hook, 'b');
    hook.rerender({ id: 'f2' });
    await advance(1000);
    expect(requests.filter((r) => r.id === 'f1').map((r) => r.tag)).toEqual(['a']);
    expect(requests.filter((r) => r.id === 'f2').map((r) => r.tag)).toEqual(['saved', 'saved']);

    requests = [];
    move(hook, 'c');
    // Nothing of the old frame's request holds the new one back.
    move(hook, 'd');
    hook.unmount();
    await advance(1000);
    expect(requests.map((r) => r.tag)).toEqual(['c']);
  });

  it('drops the waiting move when a held key is let go', async () => {
    const hook = await opened(() => 50);
    move(hook, 'a');
    move(hook, 'b');
    act(() => hook.result.current.rerender());
    await advance(1000);
    expect(requests.map((r) => [r.tag, r.edge === RELEASE_EDGE])).toEqual([
      ['a', false],
      ['b', true],
    ]);
  });
});

describe('useDevelop opening a frame', () => {
  beforeEach(() => {
    resetFake();
    forgetDragTimes();
  });
  afterEach(() => {
    ipc.developRender.mockImplementation(answerAtOnce);
  });

  const screen = { current: { stage: { width: 900, height: 600 }, zoom: 1 } };
  const asked = () => ipc.developRender.mock.calls.map((c) => [c[0], tagOf(c[1]), c[2]]);

  /** Holds back the answer of the next request until `answer` is called. */
  function holdNext() {
    let answer: () => Promise<void> = async () => undefined;
    ipc.developRender.mockImplementationOnce(
      (_id, recipe, edge, seq) =>
        new Promise<Preview>((resolve) => {
          answer = async () => {
            await act(async () => resolve(makePreview(recipe, edge, seq)));
          };
        }),
    );
    return () => answer();
  }

  it('draws the size on screen first, then the sharp picture', async () => {
    const answer = holdNext();
    const { result } = renderHook(() => useDevelop('f1', screen));
    // Cropped and turned, the fitted picture is 600 CSS pixels long, 750 of the scan's proxy.
    await waitFor(() => expect(asked()).toEqual([['f1', 'saved', 768]]));
    await answer();
    await waitFor(() => expect(result.current.preview?.width).toBe(128));
    expect(asked()).toEqual([
      ['f1', 'saved', 768],
      ['f1', 'saved', RELEASE_EDGE],
    ]);
  });

  it('asks once for a scan that is small anyway', async () => {
    const info = await ipc.developOpen('f1');
    ipc.developOpen.mockResolvedValueOnce({ ...info, width: 600, height: 400 });
    const { result } = renderHook(() => useDevelop('f1'));
    await waitFor(() => expect(result.current.preview).not.toBeNull());
    await act(async () => {});
    expect(asked()).toEqual([['f1', 'saved', RELEASE_EDGE]]);
  });

  it.each([
    ['an edit', undefined],
    ['an edit that draws nothing', { preview: false }],
  ])('does not send the old recipe after %s made in between', async (_name, options) => {
    const answer = holdNext();
    const { result } = renderHook(() => useDevelop('f1', screen));
    await waitFor(() => expect(asked()).toHaveLength(1));
    act(() => result.current.setRecipe(makeRecipe('edited'), options));
    await answer();
    await act(async () => {});
    expect(asked().filter((c) => c[1] === 'saved')).toHaveLength(1);
    expect(asked()).toHaveLength(options ? 1 : 2);
  });

  it('sends nothing for a frame left in between', async () => {
    const answer = holdNext();
    const { result, rerender } = renderHook(({ id }) => useDevelop(id, screen), {
      initialProps: { id: 'f1' },
    });
    await waitFor(() => expect(asked()).toHaveLength(1));
    rerender({ id: 'f2' });
    await waitFor(() => expect(result.current.preview).not.toBeNull());
    await answer();
    await act(async () => {});
    expect(asked().filter((c) => c[0] === 'f1')).toHaveLength(1);
    expect(asked().filter((c) => c[0] === 'f2')).toHaveLength(2);
  });

  it('waits for "before" asked in between, so that the sharp picture does not supersede it', async () => {
    const answerFirst = holdNext();
    const { result } = renderHook(() => useDevelop('f1', screen));
    await waitFor(() => expect(asked()).toHaveLength(1));
    await waitFor(() => expect(result.current.auto).not.toBeNull());
    const answerBefore = holdNext();
    act(() => result.current.toggleBefore());
    await waitFor(() => expect(asked()).toHaveLength(2));
    await answerFirst();
    expect(asked()).toHaveLength(2);
    await answerBefore();
    await waitFor(() => expect(asked()).toHaveLength(3));
    expect(asked()[2]).toEqual(['f1', 'saved', RELEASE_EDGE]);
    expect(result.current.showingBefore).toBe(true);
  });
});

describe('useDevelop when "before" or a picker supersedes the edit', () => {
  // The stage is small, so a frame opens with a picture smaller than the sharp one.
  const screen = { current: { stage: { width: 600, height: 400 }, zoom: 0.3 } };

  beforeEach(() => {
    resetFake();
    forgetDragTimes();
    requests = [];
    vi.useFakeTimers();
  });
  afterEach(() => {
    vi.useRealTimers();
    ipc.developRender.mockImplementation(answerAtOnce);
  });

  const all = () => requests.map((r) => [r.tag, r.edge === RELEASE_EDGE, r.outcome]);

  it('asks for the sharp picture of an opened frame again', async () => {
    slowBackend(() => 50);
    const { result } = renderHook(() => useDevelop('f1', screen));
    await advance(75);
    expect(requests).toHaveLength(2);
    act(() => result.current.setPickView('base'));
    act(() => result.current.setPickView(null));
    await advance(1000);
    expect(all()).toEqual([
      ['saved', false, 'drawn'],
      ['saved', true, 'cancelled'],
      ['saved', true, 'drawn'],
      ['saved', true, 'drawn'],
    ]);
    expect(result.current.preview?.seq).toBe(ipc.developRender.mock.calls[3]?.[3]);
  });

  it('asks for the released picture again', async () => {
    slowBackend(() => 50);
    const hook = renderHook(({ id }) => useDevelop(id, screen), { initialProps: { id: 'f1' } });
    await advance(500);
    requests = [];
    move(hook, 'moved');
    await advance(60);
    release(hook, 'released');
    await advance(10);
    act(() => hook.result.current.toggleBefore());
    await advance(1000);
    expect(all()).toEqual([
      ['moved', false, 'drawn'],
      ['released', true, 'cancelled'],
      ['auto', true, 'drawn'],
      ['released', true, 'drawn'],
    ]);
  });

  it('lets every picker that follows another finish first', async () => {
    slowBackend(() => 50);
    const { result } = renderHook(() => useDevelop('f1', screen));
    await advance(10);
    expect(requests).toHaveLength(1);
    act(() => result.current.setPickView('scan'));
    // The first picture is answered by now, the picker's is not.
    await advance(45);
    act(() => result.current.setPickView('base'));
    await advance(1000);
    expect(result.current.showingBase).toBe(true);
    expect(result.current.preview?.seq).toBe(ipc.developRender.mock.calls[2]?.[3]);
    expect(all()).toEqual([
      ['saved', false, 'cancelled'],
      ['saved', true, 'cancelled'],
      ['saved', true, 'drawn'],
      ['saved', true, 'drawn'],
    ]);
  });

  it('does not ask again for a picture an edit has replaced, or one refused for no such reason', async () => {
    slowBackend(() => 50);
    const hook = renderHook(({ id }) => useDevelop(id, screen), { initialProps: { id: 'f1' } });
    await advance(500);
    requests = [];
    release(hook, 'a');
    await advance(10);
    act(() => hook.result.current.toggleBefore());
    await advance(10);
    release(hook, 'b');
    await advance(1000);
    expect(requests.filter((r) => r.tag === 'a')).toHaveLength(1);

    requests = [];
    state.previewSeqs.f1 = Number.MAX_SAFE_INTEGER;
    release(hook, 'c');
    await advance(1000);
    expect(all()).toEqual([['c', true, 'cancelled']]);
  });
});
