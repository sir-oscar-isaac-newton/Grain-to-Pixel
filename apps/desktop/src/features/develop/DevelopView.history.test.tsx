import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useUiStore } from '../../app/store';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import {
  ipc,
  libraryDetails,
  makeFrames,
  makeRecipe,
  makeRoll,
  resetFake,
  state,
} from '../library/fake-ipc';
import { resetLibraryStore, useLibraryStore } from '../library/library-store';
import { resetThumbnails } from '../library/thumbnails';
import { DevelopView } from './DevelopView';
import { colourOf, daylightOf, levelsOf } from './recipe-parts';
import { MERGE_WINDOW_MS } from './history';
import { showTab } from './tab-test-support';
import type { DevelopTab } from './tab-store';
import { SAVE_DELAY_MS } from './use-develop';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

function openLibrary() {
  state.details = libraryDetails({});
  state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
  state.frames = makeFrames('summer', 5);
  useLibraryStore.setState({
    phase: 'ready',
    library: state.details,
    rolls: state.rolls,
    rollId: 'summer',
  });
}

const canvas = () =>
  waitFor(() => {
    if (!document.querySelector('canvas[role="img"]')) throw new Error('no picture yet');
  });

const lastRender = () => ipc.developRender.mock.calls.at(-1)?.[1] as never;
const savedRecipe = () => state.saved[state.saved.length - 1]?.recipe as never;
/** The tab each control used here is on. Other buttons are outside the tabs. */
const TAB_OF: Record<string, DevelopTab> = {
  'Black point, red': 'film',
  'Daylight correction': 'film',
  'Re-run auto levels': 'film',
  'Use as the roll’s default': 'film',
  'Reset Film base to automatic': 'film',
  'Reset Levels to automatic': 'film',
  'Rotate right': 'crop',
  'Flip horizontally': 'crop',
  Straighten: 'crop',
  'Reset Turn and straighten to automatic': 'crop',
  Contrast: 'basic',
  'Cyan / red': 'basic',
  'Reset Light to automatic': 'basic',
  'Reset Colour balance to automatic': 'basic',
  Amount: 'detail',
  'Reset Output sharpening to automatic': 'detail',
};
/** Opens the tab of a control, if it is on one, so that it can be reached. */
const reach = (name: string) => {
  const tab = TAB_OF[name];
  if (tab) showTab(tab);
};
const slider = (name: string) => {
  reach(name);
  return screen.getByRole('slider', { name });
};
const value = (name: string) => Number(slider(name).getAttribute('aria-valuenow'));
const button = (name: string) => {
  reach(name);
  return screen.getByRole('button', { name });
};

/** The black point of red: the saved recipe has 0.1, the automatic one 0.05. */
const BLACK_RED = 'Black point, red';

describe('Develop undo, redo and reset', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    restoreLayout = mockLayout(900, 600);
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => null);
  });
  afterEach(() => {
    restoreLayout();
    vi.restoreAllMocks();
  });

  async function openFrame(options: { analysis?: boolean } = {}) {
    if (options.analysis === false) state.noAnalysis.add('summer-f00001');
    const user = userEvent.setup();
    openLibrary();
    useUiStore.setState({ view: 'develop', developFrame: { id: 'summer-f00001', index: 0 } });
    const view = render(<DevelopView />);
    await canvas();
    await waitFor(() => expect(ipc.developAnalyze).toHaveBeenCalled());
    if (options.analysis !== false) await waitFor(() => expect(button('Reset all')).toBeEnabled());
    return { user, ...view };
  }

  /** Moves the contrast slider one page up (10) with the keyboard: one step. */
  async function nudgeContrast(user: ReturnType<typeof userEvent.setup>) {
    slider('Contrast').focus();
    await user.keyboard('{PageUp}');
    await waitFor(() => expect(value('Contrast')).toBe(10));
  }

  describe('the keys', () => {
    it('undoes with Ctrl+Z and redoes with Ctrl+Shift+Z, saving each state', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      await user.keyboard('{Control>}z{/Control}');
      await waitFor(() => expect(value('Contrast')).toBe(0));
      await waitFor(() => expect(savedRecipe()).toMatchObject({ tag: 'saved' }), {
        timeout: SAVE_DELAY_MS * 4,
      });
      await user.keyboard('{Control>}{Shift>}z{/Shift}{/Control}');
      await waitFor(() => expect(value('Contrast')).toBe(10));
      expect(lastRender()).toMatchObject({ tone: { contrast: 10 } });
      await waitFor(() => expect(savedRecipe()).toMatchObject({ tone: { contrast: 10 } }), {
        timeout: SAVE_DELAY_MS * 4,
      });
    });

    it('also takes Cmd+Z, Cmd+Shift+Z and Ctrl+Y', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      await user.keyboard('{Meta>}z{/Meta}');
      await waitFor(() => expect(value('Contrast')).toBe(0));
      await user.keyboard('{Meta>}{Shift>}z{/Shift}{/Meta}');
      await waitFor(() => expect(value('Contrast')).toBe(10));
      await user.keyboard('{Control>}z{/Control}');
      await waitFor(() => expect(value('Contrast')).toBe(0));
      await user.keyboard('{Control>}y{/Control}');
      await waitFor(() => expect(value('Contrast')).toBe(10));
    });

    it.each([
      ['an input', () => document.createElement('input')],
      ['a textarea', () => document.createElement('textarea')],
      [
        'a select',
        () => {
          const select = document.createElement('select');
          select.appendChild(document.createElement('option'));
          return select;
        },
      ],
      [
        'an editable element',
        () => {
          const div = document.createElement('div');
          div.setAttribute('contenteditable', 'true');
          div.tabIndex = 0;
          return div;
        },
      ],
    ])('leaves the keys alone while the focus is in %s', async (_name, make) => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      const field = make();
      document.body.appendChild(field);
      field.focus();
      fireEvent.keyDown(field, { key: 'z', ctrlKey: true });
      fireEvent.keyDown(field, { key: 'z', ctrlKey: true, shiftKey: true });
      expect(value('Contrast')).toBe(10);
      expect(button('Undo')).toBeEnabled();
      expect(button('Redo')).toBeDisabled();
      field.remove();
    });

    it('still undoes while a checkbox has the focus', async () => {
      const { user } = await openFrame();
      showTab('colour');
      await user.click(screen.getByRole('checkbox', { name: 'Black and white' }));
      await user.keyboard('{Control>}z{/Control}');
      await waitFor(() =>
        expect(screen.getByRole('checkbox', { name: 'Black and white' })).not.toBeChecked(),
      );
    });
  });

  describe('the buttons', () => {
    it('are disabled until there is something to undo or redo', async () => {
      const { user } = await openFrame();
      expect(button('Undo')).toBeDisabled();
      expect(button('Redo')).toBeDisabled();
      await nudgeContrast(user);
      expect(button('Undo')).toBeEnabled();
      expect(button('Redo')).toBeDisabled();
      await user.click(button('Undo'));
      await waitFor(() => expect(value('Contrast')).toBe(0));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
      expect(button('Redo')).toBeEnabled();
      await user.click(button('Redo'));
      await waitFor(() => expect(value('Contrast')).toBe(10));
      expect(button('Redo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('drop the redo step when a new change follows an undo', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      await user.click(button('Undo'));
      expect(button('Redo')).toBeEnabled();
      slider('Contrast').focus();
      await user.keyboard('{ArrowRight}');
      await waitFor(() => expect(value('Contrast')).toBe(1));
      expect(button('Redo')).toBeDisabled();
    });

    it('make a change from the Colour keys one step too', async () => {
      const { user } = await openFrame();
      await user.keyboard('q');
      await waitFor(() => expect(button('Undo')).toBeEnabled());
      await user.click(button('Undo'));
      await waitFor(() => expect(value('Cyan / red')).toBe(0));
    });
  });

  describe('resetting a slider', () => {
    it('goes back to the automatic value on a double click, as one undo step', async () => {
      const { user } = await openFrame();
      expect(value(BLACK_RED)).toBe(0.1);
      fireEvent.doubleClick(slider(BLACK_RED));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
      expect(levelsOf(lastRender()).black[0]).toBe(0.05);
      await waitFor(() => expect(levelsOf(savedRecipe()).black[0]).toBe(0.05), {
        timeout: SAVE_DELAY_MS * 4,
      });
      await user.click(button('Undo'));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('goes back on a double click anywhere on the slider, the label and value included', async () => {
      await openFrame();
      showTab('film');
      fireEvent.doubleClick(screen.getByText(BLACK_RED));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
    });

    it('makes no step of its own when the value is already the automatic one', async () => {
      await openFrame();
      fireEvent.doubleClick(slider(BLACK_RED));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
      fireEvent.doubleClick(slider(BLACK_RED));
      fireEvent.doubleClick(slider(BLACK_RED));
      expect(button('Undo')).toBeEnabled();
      await userEvent.click(button('Undo'));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it.each(['{Delete}', '{Backspace}'])(
      'goes back on %s while the thumb has the focus',
      async (key) => {
        const { user } = await openFrame();
        slider(BLACK_RED).focus();
        await user.keyboard(key);
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
        await user.click(button('Undo'));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
      },
    );

    it('resets a tone slider to the automatic recipe, which has none', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      fireEvent.doubleClick(slider('Contrast'));
      await waitFor(() => expect(value('Contrast')).toBe(0));
    });

    describe('with a double click on the track', () => {
      /** A change of the slider (the first click of the double click), then the reset. */
      async function moveThenReset(user: ReturnType<typeof userEvent.setup>, name: string) {
        slider(name).focus();
        await user.keyboard('{PageUp}');
        await waitFor(() => expect(button('Undo')).toBeEnabled());
        fireEvent.doubleClick(slider(name));
      }

      it('is one undo step: undo goes back to before the double click, redo to the reset', async () => {
        const { user } = await openFrame();
        expect(value(BLACK_RED)).toBe(0.1);
        await moveThenReset(user, BLACK_RED);
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
        await user.click(button('Undo'));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
        expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
        await user.click(button('Redo'));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
        expect(button('Redo')).toHaveAttribute('aria-disabled', 'true');
      });

      it('leaves no step when the reset puts the value back to where it was', async () => {
        // A recipe that has the whole tone block, as the backend sends it.
        state.recipes['summer-f00001'] = makeRecipe('saved', {
          tone: {
            exposure_ev: 0,
            contrast: 0,
            highlights: 0,
            shadows: 0,
            whites: 0,
            blacks: 0,
            dehaze: 0,
            vignette: { amount: 0, midpoint: 50 },
          },
        });
        const { user } = await openFrame();
        await moveThenReset(user, 'Contrast');
        await waitFor(() => expect(value('Contrast')).toBe(0));
        expect(button('Undo')).toBeDisabled();
        expect(button('Redo')).toBeDisabled();
      });

      it('is a separate step when the reset comes more than half a second later', async () => {
        const { user } = await openFrame();
        const start = Date.now();
        let later = 0;
        vi.spyOn(Date, 'now').mockImplementation(() => start + later);
        slider(BLACK_RED).focus();
        await user.keyboard('{PageUp}');
        await waitFor(() => expect(button('Undo')).toBeEnabled());
        later = MERGE_WINDOW_MS + 1;
        fireEvent.doubleClick(slider(BLACK_RED));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
        await user.click(button('Undo'));
        await waitFor(() => expect(value(BLACK_RED)).toBeGreaterThan(0.1));
        await user.click(button('Undo'));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
        expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
      });

      it('is a separate step after a change to another slider', async () => {
        const { user } = await openFrame();
        await nudgeContrast(user);
        fireEvent.doubleClick(slider(BLACK_RED));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
        await user.click(button('Undo'));
        await waitFor(() => expect(value(BLACK_RED)).toBe(0.1));
        expect(value('Contrast')).toBe(10);
        await user.click(button('Undo'));
        await waitFor(() => expect(value('Contrast')).toBe(0));
      });
    });

    it('does nothing while the automatic recipe is not known', async () => {
      const { user } = await openFrame({ analysis: false });
      fireEvent.doubleClick(slider(BLACK_RED));
      slider(BLACK_RED).focus();
      await user.keyboard('{Delete}');
      expect(value(BLACK_RED)).toBe(0.1);
      expect(button('Undo')).toBeDisabled();
    });
  });

  describe('the section resets', () => {
    /** Every section of a colour frame without infrared, by the tab it is on. */
    const SECTIONS: Array<[DevelopTab, string[]]> = [
      ['film', ['Film base', 'Levels']],
      ['crop', ['Crop', 'Turn and straighten']],
      ['basic', ['Light', 'Colour balance', 'Curves']],
      ['colour', ['Colour mixer', 'Split toning', 'Black and white']],
      ['detail', ['Noise reduction', 'Output sharpening', 'Effects']],
    ];
    const reset = (panel: string) =>
      screen.getByRole('button', { name: `Reset ${panel} to automatic` });

    it('puts the Levels section back to the automatic levels, as one step', async () => {
      const { user } = await openFrame();
      slider(BLACK_RED).focus();
      await user.keyboard('{ArrowRight}');
      await waitFor(() => expect(value(BLACK_RED)).toBeCloseTo(0.105));
      await user.click(button('Reset Levels to automatic'));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
      expect(levelsOf(lastRender())).toEqual({
        black: [0.05, 0.06, 0.07],
        white: [0.95, 0.85, 0.75],
      });
      await user.click(button('Undo'));
      await waitFor(() => expect(value(BLACK_RED)).toBeCloseTo(0.105));
    });

    it('puts the Film base section back to the roll’s base and keeps the levels, as one step', async () => {
      const picked = { source: 'manual', rgb: [0.5, 0.5, 0.5] };
      state.recipes['summer-f00001'] = makeRecipe('saved', { base: picked });
      const { user } = await openFrame();
      await user.click(button('Reset Film base to automatic'));
      await waitFor(() =>
        expect((lastRender() as { base: { source: string } }).base.source).toBe('roll'),
      );
      // It kept the focus, so it says it is off without leaving the Tab order.
      await waitFor(() =>
        expect(button('Reset Film base to automatic')).toHaveAttribute('aria-disabled', 'true'),
      );
      await user.click(button('Undo'));
      await waitFor(() => expect((lastRender() as { base: unknown }).base).toEqual(picked));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('puts the Light sliders back and leaves the other sections alone', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      slider(BLACK_RED).focus();
      await user.keyboard('{ArrowRight}');
      await waitFor(() => expect(value(BLACK_RED)).toBeCloseTo(0.105));
      await user.click(button('Reset Light to automatic'));
      await waitFor(() => expect(value('Contrast')).toBe(0));
      expect(value(BLACK_RED)).toBeCloseTo(0.105);
      await user.click(button('Undo'));
      await waitFor(() => expect(value('Contrast')).toBe(10));
    });

    it('has a button in the header of every section, on every tab', async () => {
      await openFrame();
      for (const [tab, panels] of SECTIONS) {
        showTab(tab);
        const found = screen.getAllByRole('button', { name: /^Reset .* to automatic$/ });
        expect(found.map((b) => b.getAttribute('aria-label'))).toEqual(
          panels.map((panel) => `Reset ${panel} to automatic`),
        );
        for (const panel of panels) {
          // The frame follows the roll's base already.
          if (panel === 'Film base') expect(reset(panel)).toBeDisabled();
          else expect(reset(panel)).toBeEnabled();
        }
      }
    });

    it('puts Colour balance and Output sharpening back too', async () => {
      const { user } = await openFrame();
      await user.keyboard('q');
      await waitFor(() => expect(value('Cyan / red')).toBe(10));
      await user.click(button('Reset Colour balance to automatic'));
      await waitFor(() => expect(value('Cyan / red')).toBe(0));
      slider('Amount').focus();
      await user.keyboard('{PageUp}');
      await waitFor(() => expect(value('Amount')).toBeGreaterThan(0));
      await user.click(button('Reset Output sharpening to automatic'));
      await waitFor(() => expect(value('Amount')).toBe(0));
    });

    it('puts the turns, flips and angle back to the automatic ones', async () => {
      const { user } = await openFrame();
      // The saved and the automatic recipe are turned once, flipped, and at 1.5 degrees.
      await user.click(button('Rotate right'));
      await user.click(button('Flip horizontally'));
      slider('Straighten').focus();
      await user.keyboard('{PageUp}');
      await waitFor(() =>
        expect(lastRender()).toMatchObject({ geometry: { rot90: 2, flip_h: false } }),
      );
      expect(value('Straighten')).not.toBe(1.5);
      await user.click(button('Reset Turn and straighten to automatic'));
      await waitFor(() =>
        expect(lastRender()).toMatchObject({
          geometry: { rot90: 1, flip_h: true, angle_deg: 1.5 },
        }),
      );
      expect(value('Straighten')).toBe(1.5);
    });

    it('has one reset per section and no other', async () => {
      await openFrame();
      for (const old of [
        'Reset tone',
        'Reset sharpening',
        'Reset dust removal',
        'Reset turns and straighten',
      ]) {
        expect(screen.queryByRole('button', { name: old, hidden: true })).toBeNull();
      }
      expect(
        screen.getAllByRole('button', { name: /^Reset .* to automatic$/, hidden: true }),
      ).toHaveLength(SECTIONS.flatMap(([, panels]) => panels).length);
    });

    it('is off while the automatic recipe is not known', async () => {
      await openFrame({ analysis: false });
      for (const [tab, panels] of SECTIONS) {
        showTab(tab);
        for (const panel of panels) expect(reset(panel)).toBeDisabled();
      }
    });
  });

  describe('Reset all', () => {
    it('puts the whole recipe back to the automatic one, as one step', async () => {
      const { user } = await openFrame();
      await nudgeContrast(user);
      await user.click(button('Reset all'));
      await waitFor(() => expect(value('Contrast')).toBe(0));
      expect(lastRender()).toMatchObject({ tag: 'auto' });
      await waitFor(() => expect(savedRecipe()).toMatchObject({ tag: 'auto' }), {
        timeout: SAVE_DELAY_MS * 4,
      });
      await user.click(button('Undo'));
      await waitFor(() => expect(value('Contrast')).toBe(10));
      expect(lastRender()).toMatchObject({ tag: 'saved' });
      await user.click(button('Undo'));
      await waitFor(() => expect(value('Contrast')).toBe(0));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('is off while the automatic recipe is not known', async () => {
      await openFrame({ analysis: false });
      expect(button('Reset all')).toBeDisabled();
    });
  });

  it('has no accessibility violations with the new buttons', async () => {
    const { container } = await openFrame();
    await expectNoA11yViolations(container);
  });

  describe('a film base that an import replaces', () => {
    /** What the backend and the library store hold after the roll got `base`. */
    function rollGets(base: [number, number, number], confidence: number | null) {
      state.rollBase = base;
      state.rollBaseConfidence = confidence;
      state.rolls = state.rolls.map((r) => ({
        ...r,
        film_base_rgb: base,
        film_base_confidence: confidence,
      }));
      act(() => useLibraryStore.setState({ rolls: state.rolls }));
    }

    async function openOnGuess() {
      state.rollBase = [0.1, 0.1, 0.1];
      state.rollBaseConfidence = 0.2;
      const opened = await openFrame();
      expect(ipc.developOpen).toHaveBeenCalledTimes(1);
      return opened;
    }

    it('saves the waiting edit, takes over the moved recipe and starts the history again', async () => {
      const { user } = await openOnGuess();
      await nudgeContrast(user);
      expect(button('Undo')).toBeEnabled();
      const moved = makeRecipe('saved', {
        base: { source: 'roll', rgb: [0.5, 0.5, 0.5] },
        invert: { black: [0.8, 0.9, 1], white: [1.6, 1.5, 1.4] },
      });
      state.recipes['summer-f00001'] = moved;
      rollGets([0.5, 0.5, 0.5], 0.9);

      await waitFor(() => expect(ipc.developOpen).toHaveBeenCalledTimes(2));
      await waitFor(() => expect(lastRender()).toEqual(moved));
      expect(savedRecipe()).toMatchObject({ tone: { contrast: 10 } });
      const [saveOrder] = ipc.recipeSave.mock.invocationCallOrder.slice(-1);
      expect(saveOrder).toBeLessThan(ipc.developOpen.mock.invocationCallOrder[1] as number);
      expect(button('Undo')).toBeDisabled();
      // Nothing of the old points is saved afterwards.
      const saves = state.saved.length;
      await new Promise((resolve) => setTimeout(resolve, SAVE_DELAY_MS * 2));
      expect(state.saved).toHaveLength(saves);
    });

    it('leaves the edit and its history alone when the base is set by hand', async () => {
      const { user } = await openOnGuess();
      await nudgeContrast(user);
      rollGets([0.5, 0.5, 0.5], null);
      await new Promise((resolve) => setTimeout(resolve, SAVE_DELAY_MS * 2));
      expect(ipc.developOpen).toHaveBeenCalledTimes(1);
      expect(button('Undo')).toBeEnabled();
    });

    it('keeps the history when the frame’s base is made the roll’s default', async () => {
      state.recipes['summer-f00001'] = makeRecipe('saved', {
        base: { source: 'manual', rgb: [0.3, 0.3, 0.3] },
      });
      state.rollBase = [0.1, 0.1, 0.1];
      state.rollBaseConfidence = 0.9;
      const { user } = await openFrame();
      // The library's rolls hold the measured base, and hear of the new one only later.
      rollGets([0.1, 0.1, 0.1], 0.9);
      await nudgeContrast(user);
      await user.click(button('Use as the roll’s default'));
      await screen.findByText(/is now the roll’s default/);
      await new Promise((resolve) => setTimeout(resolve, SAVE_DELAY_MS));
      // Opened, and read again for the new base: not a third time for a replacement.
      expect(ipc.developOpen).toHaveBeenCalledTimes(2);
      expect(button('Undo')).toBeEnabled();
      rollGets([0.3, 0.3, 0.3], null);
      await new Promise((resolve) => setTimeout(resolve, SAVE_DELAY_MS));
      expect(ipc.developOpen).toHaveBeenCalledTimes(2);
      expect(button('Undo')).toBeEnabled();
    });

    it('does not lose an edit made while the frame is being read again', async () => {
      const { user } = await openOnGuess();
      const moved = makeRecipe('saved', { base: { source: 'roll', rgb: [0.5, 0.5, 0.5] } });
      state.recipes['summer-f00001'] = moved;
      let answer = () => {};
      // As the backend answers: with what was stored when it was asked.
      ipc.developOpen.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = () =>
              resolve({
                width: 5616,
                height: 3744,
                has_ir: false,
                recipe: moved,
                roll_base: [0.5, 0.5, 0.5],
                roll_base_confidence: 0.9,
                dust_fallback: null,
              });
          }),
      );
      rollGets([0.5, 0.5, 0.5], 0.9);
      await waitFor(() => expect(ipc.developOpen).toHaveBeenCalledTimes(2));
      await nudgeContrast(user);
      await waitFor(() => expect(savedRecipe()).toMatchObject({ tone: { contrast: 10 } }), {
        timeout: SAVE_DELAY_MS * 4,
      });
      state.recipes['summer-f00001'] = savedRecipe();
      await act(async () => answer());
      await waitFor(() => expect(ipc.developOpen).toHaveBeenCalledTimes(3));
      expect(value('Contrast')).toBe(10);
      expect(lastRender()).toMatchObject({ tone: { contrast: 10 } });
    });
  });

  describe('the daylight correction', () => {
    const DAYLIGHT = 'Daylight correction';
    const sent = () => daylightOf(lastRender());

    /** Moves the slider one page up (50) with the keyboard: one step. */
    async function correct(user: ReturnType<typeof userEvent.setup>) {
      slider(DAYLIGHT).focus();
      await user.keyboard('{PageUp}');
      await waitFor(() => expect(value(DAYLIGHT)).toBe(50));
    }

    it('is rendered, saved, undone and redone like the other settings', async () => {
      const { user } = await openFrame();
      expect(value(DAYLIGHT)).toBe(0);
      await correct(user);
      expect(sent()).toBe(50);
      await waitFor(() => expect(daylightOf(savedRecipe())).toBe(50), {
        timeout: SAVE_DELAY_MS * 4,
      });
      await user.click(button('Undo'));
      await waitFor(() => expect(value(DAYLIGHT)).toBe(0));
      await waitFor(() => expect(daylightOf(savedRecipe())).toBe(0), {
        timeout: SAVE_DELAY_MS * 4,
      });
      await user.click(button('Redo'));
      await waitFor(() => expect(value(DAYLIGHT)).toBe(50));
    });

    it.each(['Re-run auto levels', 'Reset Levels to automatic'])(
      'goes back to 0 with "%s", and undo brings it back',
      async (name) => {
        const { user } = await openFrame();
        await correct(user);
        await user.click(button(name));
        await waitFor(() => expect(value(DAYLIGHT)).toBe(0));
        expect(sent()).toBe(0);
        await user.click(button('Undo'));
        await waitFor(() => expect(value(DAYLIGHT)).toBe(50));
      },
    );

    it('stays when one level is put back to automatic', async () => {
      const { user } = await openFrame();
      await correct(user);
      fireEvent.doubleClick(slider(BLACK_RED));
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
      expect(value(DAYLIGHT)).toBe(50);
      expect(sent()).toBe(50);
    });
  });

  describe('new points', () => {
    const baseOfLast = () => (lastRender() as { base: unknown }).base;

    it('take the base the analysis fitted them to (auto levels)', async () => {
      state.recipes['summer-f00001'] = makeRecipe('saved', {
        base: { source: 'roll', rgb: [0.2, 0.2, 0.2] },
      });
      state.rollBase = [0.5, 0.5, 0.5];
      const { user } = await openFrame();
      await user.click(button('Re-run auto levels'));
      await waitFor(() => expect(levelsOf(lastRender()).black).toEqual([0.05, 0.06, 0.07]));
      expect(baseOfLast()).toEqual({ source: 'roll', rgb: [0.5, 0.5, 0.5] });
    });

    it('leave a base picked on the frame as it is (auto levels)', async () => {
      const picked = { source: 'manual', rgb: [0.3, 0.3, 0.3] };
      state.recipes['summer-f00001'] = makeRecipe('saved', { base: picked });
      const { user } = await openFrame();
      await user.click(button('Re-run auto levels'));
      await waitFor(() => expect(levelsOf(lastRender()).black).toEqual([0.01, 0.02, 0.03]));
      expect(baseOfLast()).toEqual(picked);
    });

    describe('and a colour balance an older version stored on the roll', () => {
      const STORED: [number, number, number] = [7.25, -3.5, 5.125];
      const axes = (red_cyan: number, green_magenta: number, blue_yellow: number) => ({
        red_cyan,
        green_magenta,
        blue_yellow,
      });
      const openWith = async (color: object, stored: typeof STORED | null) => {
        state.recipes['summer-f00001'] = makeRecipe('saved', { color });
        const opened = await openFrame();
        state.rolls = state.rolls.map((r) => ({ ...r, color_balance: stored }));
        act(() => useLibraryStore.setState({ rolls: state.rolls }));
        await opened.user.click(button('Re-run auto levels'));
        await waitFor(() => expect(levelsOf(lastRender()).black).toEqual([0.05, 0.06, 0.07]));
        return opened;
      };

      it('is cleared by auto levels, other colour settings stay, and undo brings it back', async () => {
        const { user } = await openWith({ ...axes(...STORED), tint: 12, vibrance: 9 }, STORED);
        expect(colourOf(lastRender())).toMatchObject({ ...axes(0, 0, 0), tint: 12, vibrance: 9 });
        await waitFor(() => expect(colourOf(savedRecipe())).toMatchObject(axes(0, 0, 0)), {
          timeout: SAVE_DELAY_MS * 4,
        });
        await user.click(button('Undo'));
        await waitFor(() => expect(colourOf(lastRender())).toMatchObject(axes(...STORED)));
      });

      it.each([
        ['one axis was moved', axes(7.25, -3.5, 6), STORED],
        ['the roll has none', axes(...STORED), null],
      ])('leaves the colour alone when %s', async (_, color, stored) => {
        await openWith(color, stored);
        expect(colourOf(lastRender())).toMatchObject(color);
      });
    });

    it('reset one level of a picked frame to the automatic one on that base', async () => {
      const picked = { source: 'manual', rgb: [0.5, 0.5, 0.5] };
      state.recipes['summer-f00001'] = makeRecipe('saved', { base: picked });
      await openFrame();
      // The automatic recipe (on a base of 1) asked for on the picked one.
      await waitFor(() => expect(ipc.recipeChangeBase).toHaveBeenCalledTimes(1));
      await act(async () => {});
      fireEvent.doubleClick(slider(BLACK_RED));
      await waitFor(() => expect(value(BLACK_RED)).toBeCloseTo(0.05 + Math.log10(0.5), 6));
      expect(baseOfLast()).toEqual(picked);
    });

    it('take the base of the analysis when one level is reset', async () => {
      state.recipes['summer-f00001'] = makeRecipe('saved', {
        base: { source: 'roll', rgb: [0.2, 0.2, 0.2] },
      });
      const { user } = await openFrame();
      slider(BLACK_RED).focus();
      await user.keyboard('{Delete}');
      await waitFor(() => expect(value(BLACK_RED)).toBe(0.05));
      // The automatic recipe's own.
      expect(baseOfLast()).toEqual({ source: 'roll', rgb: [1, 1, 1] });
    });
  });
});
