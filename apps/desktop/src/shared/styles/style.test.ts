import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { resetFake, state, ipc } from '../../features/library/fake-ipc';
import type { Style } from '../ipc';
import { adoptStyle, applySavedStyle, chooseStyle, resetStyle, STYLE_WAIT_MS } from './style';

vi.mock('../ipc', async () => (await import('../../features/library/fake-ipc')).ipc);

const shown = () => document.documentElement.dataset.style;

/** Holds back the next answer to settings_get; returns what sends it, holding `style`. */
function delayRead(style: Style): () => Promise<void> {
  type Read = Awaited<ReturnType<typeof ipc.settingsGet>>;
  let send = () => {};
  ipc.settingsGet.mockReturnValueOnce(
    new Promise<Read>((resolve) => {
      send = () => resolve({ style } as Read);
    }),
  );
  return async () => {
    send();
    await vi.advanceTimersByTimeAsync(0);
  };
}

describe('the style at start', () => {
  beforeEach(() => {
    resetFake();
    resetStyle();
  });
  afterEach(() => {
    vi.useRealTimers();
  });

  it('is the saved one', async () => {
    state.style = 'minilab';
    await applySavedStyle();
    expect(shown()).toBe('minilab');
  });

  it('is Classic dark when the settings cannot be read', async () => {
    state.style = 'minilab';
    state.settingsUnreadable = 'The settings file is damaged.';
    await expect(applySavedStyle()).resolves.toBeUndefined();
    expect(shown()).toBe('classic_dark');
  });

  it('is Classic dark after the limit, and the saved one when it arrives', async () => {
    vi.useFakeTimers();
    const answer = delayRead('classic_grey');
    let done = false;
    void applySavedStyle().then(() => {
      done = true;
    });
    await vi.advanceTimersByTimeAsync(STYLE_WAIT_MS - 1);
    expect(done).toBe(false);
    await vi.advanceTimersByTimeAsync(1);
    expect(done).toBe(true);
    expect(shown()).toBe('classic_dark');
    await answer();
    expect(shown()).toBe('classic_grey');
  });

  it('leaves a choice made meanwhile alone when the answer is late', async () => {
    vi.useFakeTimers();
    const answer = delayRead('classic_grey');
    void applySavedStyle();
    await vi.advanceTimersByTimeAsync(STYLE_WAIT_MS);
    await chooseStyle('minilab');
    await answer();
    expect(shown()).toBe('minilab');
  });
});

describe('choosing a style', () => {
  beforeEach(() => {
    resetFake();
    resetStyle();
  });

  it('applies it at once and saves it', async () => {
    const saving = chooseStyle('minilab');
    expect(shown()).toBe('minilab');
    await saving;
    expect(state.style).toBe('minilab');
  });

  it('ends on the last of several choices, in the order they were made', async () => {
    const all = [chooseStyle('classic_grey'), chooseStyle('minilab'), chooseStyle('classic_grey')];
    await Promise.all(all);
    expect(shown()).toBe('classic_grey');
    expect(state.style).toBe('classic_grey');
    expect(state.settingsPatches).toEqual([
      { style: 'classic_grey' },
      { style: 'minilab' },
      { style: 'classic_grey' },
    ]);
  });

  it('goes back to the saved style when saving fails', async () => {
    adoptStyle('minilab');
    state.settingsRefused = 'The disk is full.';
    await expect(chooseStyle('classic_grey')).rejects.toThrow('The disk is full.');
    expect(shown()).toBe('minilab');
  });

  it('drops the failure of a choice that another has replaced', async () => {
    ipc.settingsSet.mockRejectedValueOnce(new Error('busy'));
    const first = chooseStyle('classic_grey');
    const second = chooseStyle('minilab');
    await expect(Promise.all([first, second])).resolves.toBeDefined();
    expect(shown()).toBe('minilab');
    expect(state.style).toBe('minilab');
  });

  it('goes back to the last one that was saved when a later save fails', async () => {
    await chooseStyle('classic_grey');
    state.settingsRefused = 'The disk is full.';
    await expect(chooseStyle('minilab')).rejects.toThrow('The disk is full.');
    expect(shown()).toBe('classic_grey');
  });

  it('is not undone by settings read while it is being saved', async () => {
    const saving = chooseStyle('minilab');
    expect(adoptStyle('classic_dark')).toBe('minilab');
    await saving;
    expect(shown()).toBe('minilab');
  });
});
