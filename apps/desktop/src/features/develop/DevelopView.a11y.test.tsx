// Q-04: the Develop view from the keyboard, and what it says to a screen reader.
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { StrictMode } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useUiStore } from '../../app/store';
import { useAnnouncements } from '../../shared/announce/announce';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import { ipc, libraryDetails, makeFrames, makeRoll, resetFake, state } from '../library/fake-ipc';
import { resetLibraryStore, useLibraryStore } from '../library/library-store';
import { resetThumbnails } from '../library/thumbnails';
import { CROP_MARGIN, DevelopView, SAVED_QUIET_MS } from './DevelopView';
import { PICK_BIG_STEP, PICK_STEP } from './PickCursor';
import { CLICK_FRACTION } from './picker';
import { showTab } from './tab-test-support';
import { SAVE_DELAY_MS } from './use-develop';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

const F1 = 'summer-f00001';

function openLibrary() {
  state.details = libraryDetails();
  state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
  state.frames = makeFrames('summer', 5);
  useLibraryStore.setState({
    phase: 'ready',
    library: state.details,
    rolls: state.rolls,
    rollId: 'summer',
  });
  useUiStore.setState({ view: 'develop', developFrame: { id: F1, index: 0 } });
}

const picture = () => document.querySelector<HTMLCanvasElement>('canvas[role="img"]');
const stage = () => screen.getByLabelText(/^Picture\./);
const button = (name: string) => screen.getByRole('button', { name });
const said = () => useAnnouncements.getState().messages.map((m) => m.text);
const openFrameId = () => useUiStore.getState().developFrame?.id;

async function openFrame() {
  const user = userEvent.setup();
  openLibrary();
  render(<DevelopView />);
  await waitFor(() => expect(picture()).toHaveAccessibleName(/^Frame 1/));
  return user;
}

describe('Develop view accessibility (Q-04)', () => {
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

  describe('choosing the compare reference from the keyboard', () => {
    const strip = () => screen.getByRole('listbox', { name: 'Frames of the current Library view' });
    const active = () => strip().getAttribute('aria-activedescendant');

    it('moves over the frames without opening them, and Enter chooses one', async () => {
      const user = await openFrame();
      await user.click(button('Compare with'));
      strip().focus();
      await user.keyboard('{ArrowRight}{ArrowRight}');
      await waitFor(() => expect(active()).toBe('filmstrip-summer-f00003'));
      expect(openFrameId()).toBe(F1);

      await user.keyboard('{Enter}');
      expect(await screen.findByText(/^Reference: Frame 3/)).toBeInTheDocument();
      expect(openFrameId()).toBe(F1);
    });

    it('goes to the first and last frame with Home and End', async () => {
      const user = await openFrame();
      strip().focus();
      await user.keyboard('{End}');
      await waitFor(() => expect(openFrameId()).toBe('summer-f00005'));
      await user.keyboard('{Home}');
      await waitFor(() => expect(openFrameId()).toBe(F1));
    });
  });

  describe('picking from the keyboard', () => {
    const cursor = () => screen.getByRole('application', { name: /^Point to pick/ });
    const marker = () => screen.getByTestId('pick-marker');

    async function pick(name: string) {
      const user = await openFrame();
      // The neutral picker is on the Basic tab, the others on Film.
      showTab(name === 'Pick grey' ? 'basic' : 'film');
      button(name).focus();
      await user.keyboard('{Enter}');
      await waitFor(() => expect(cursor()).toHaveFocus());
      return user;
    }

    it('moves a marker with the arrows, in larger steps with Shift', async () => {
      const user = await pick('Pick grey');
      expect(marker()).toHaveStyle({ left: '50%', top: '50%' });
      await user.keyboard('{ArrowRight}{Shift>}{ArrowDown}{/Shift}');
      expect(marker()).toHaveStyle({
        left: `${(0.5 + PICK_STEP) * 100}%`,
        top: `${(0.5 + PICK_BIG_STEP) * 100}%`,
      });
      expect(said()).toContain('51 % across, 60 % down');
    });

    it.each([
      ['Pick film base', () => ipc.developSampleBase, 1],
      ['Pick grey', () => ipc.developSampleNeutral, 2],
      ['Pick white point', () => ipc.developSampleLevels, 2],
      ['Pick black point', () => ipc.developSampleLevels, 2],
    ] as const)('%s: Enter samples at the marker, then focus returns', async (name, call, at) => {
      const user = await pick(name);
      await user.keyboard('{Enter}');
      await waitFor(() => expect(call()).toHaveBeenCalledTimes(1));
      const region = (call().mock.calls[0] as unknown[])[at] as { x: number; w: number };
      expect(region.w).toBeCloseTo(CLICK_FRACTION, 1);
      expect(region.x + region.w / 2).toBeCloseTo(0.5, 1);
      await waitFor(() => expect(button(name)).toHaveFocus());
      expect(button(name)).toHaveAttribute('aria-pressed', 'false');
    });

    it('is cancelled with Escape, without leaving the view', async () => {
      const user = await pick('Pick grey');
      await user.keyboard('{Escape}');
      expect(button('Pick grey')).toHaveAttribute('aria-pressed', 'false');
      await waitFor(() => expect(button('Pick grey')).toHaveFocus());
      expect(useUiStore.getState().view).toBe('develop');
      expect(ipc.developSampleNeutral).not.toHaveBeenCalled();
    });

    it('moves to the new marker when another picker is turned on, and back to that one', async () => {
      const user = await openFrame();
      showTab('film');
      button('Pick white point').focus();
      await user.keyboard('{Enter}');
      button('Pick black point').focus();
      await user.keyboard('{Enter}');
      expect(screen.getByRole('application')).toHaveFocus();
      await user.keyboard('{Escape}');
      await waitFor(() => expect(button('Pick black point')).toHaveFocus());
    });

    it('keeps focus on the marker in strict mode, which runs effects twice', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(
        <StrictMode>
          <DevelopView />
        </StrictMode>,
      );
      await waitFor(() => expect(picture()).toHaveAccessibleName(/^Frame 1/));
      showTab('film');
      button('Pick white point').focus();
      await user.keyboard('{Enter}');
      await act(async () => {});
      expect(cursor()).toHaveFocus();
    });

    it('names the key that cancels as it is bound', async () => {
      state.keys = { 'develop.backToLibrary': 'k' };
      await pick('Pick grey');
      expect(
        await screen.findByText(/grey, or drag a box over it\. K cancels/),
      ).toBeInTheDocument();
    });
  });

  describe('the picture', () => {
    it('takes focus, and the arrows move it when it is zoomed', async () => {
      const user = await openFrame();
      expect(stage()).toHaveAttribute('tabindex', '0');
      expect(stage()).toHaveAttribute('role', 'group');
      for (let i = 0; i < 6; i += 1) await user.click(button('Zoom in'));
      expect(stage()).toHaveAttribute('role', 'application');
      const place = () => picture()?.getAttribute('style');
      const before = place();
      stage().focus();
      await user.keyboard('{ArrowLeft}');
      expect(place()).not.toBe(before);
      await user.keyboard('{ArrowRight}');
      expect(place()).toBe(before);
    });

    it('is named with its tags, and keeps the frame number while picking', async () => {
      state.tags = [{ id: 't1', name: 'harbour' }];
      state.frameTags[F1] = ['harbour'];
      const user = await openFrame();
      await waitFor(() => expect(picture()).toHaveAccessibleName('Frame 1, tags: harbour'));
      await user.click(button('Pick grey'));
      await waitFor(() =>
        expect(picture()).toHaveAccessibleName(
          'Frame 1, tags: harbour: the picture, for picking on it',
        ),
      );
    });
  });

  describe('with single-key shortcuts turned off', () => {
    const zoomText = () => screen.getByText('Zoom level').nextElementSibling?.textContent;

    it('leaves character keys alone, while buttons and Escape still work', async () => {
      state.singleKeyShortcuts = false;
      const user = await openFrame();
      const fitted = zoomText();
      // Each would be taken (and the event cancelled) with the shortcuts on.
      for (const key of ['\\', 'j', '1', '+', '=', '-', '0', 'q', 'a', '[', ']']) {
        expect(fireEvent.keyDown(document.body, { key })).toBe(true);
      }
      expect(button('Before')).toHaveAttribute('aria-pressed', 'false');
      expect(zoomText()).toBe(fitted);
      expect(openFrameId()).toBe(F1);

      await user.click(button('Before'));
      expect(button('Before')).toHaveAttribute('aria-pressed', 'true');
      await user.keyboard('{Escape}');
      expect(useUiStore.getState().view).toBe('library');
    });

    it('leaves with Escape even if that action had been given a letter', async () => {
      state.singleKeyShortcuts = false;
      state.keys = { 'develop.backToLibrary': 'b' };
      const user = await openFrame();
      await user.keyboard('b');
      expect(useUiStore.getState().view).toBe('develop');
      await user.keyboard('{Escape}');
      expect(useUiStore.getState().view).toBe('library');
    });
  });

  it('leaves Ctrl or Cmd with plus, minus and 0 to the app zoom', async () => {
    const user = await openFrame();
    const zoomText = () => screen.getByText('Zoom level').nextElementSibling?.textContent;
    await user.keyboard('1');
    await waitFor(() => expect(button('Fit')).toBeEnabled());
    const actual = zoomText();
    for (const modifier of [{ ctrlKey: true }, { metaKey: true }]) {
      for (const key of ['+', '=', '-', '0']) {
        // Not cancelled, and the picture's zoom does not move.
        expect(fireEvent.keyDown(document.body, { key, ...modifier })).toBe(true);
        expect(zoomText()).toBe(actual);
      }
    }
  });

  it('keeps Ctrl with the wheel over the picture from also zooming the app', async () => {
    await openFrame();
    const heard = vi.fn();
    window.addEventListener('wheel', heard);
    try {
      fireEvent.wheel(stage(), { deltaY: -100, ctrlKey: true });
      expect(heard).not.toHaveBeenCalled();
      fireEvent.wheel(stage(), { deltaY: -100 });
      expect(heard).toHaveBeenCalledTimes(1);
    } finally {
      window.removeEventListener('wheel', heard);
    }
  });

  it('keeps room around the picture while cropping, for the handles and ring at its edges', async () => {
    const user = await openFrame();
    showTab('crop');
    const size = () => ({
      width: Number.parseFloat(picture()?.style.width ?? ''),
      height: Number.parseFloat(picture()?.style.height ?? ''),
    });
    await user.click(button('Edit crop'));
    await screen.findByRole('application', { name: /Crop area/ });
    await waitFor(() => expect(picture()).toHaveAccessibleName(/^The whole frame|Frame 1/));
    // mockLayout's stage is 900 by 600: a fitted picture reaches one pair of its edges.
    await waitFor(() => {
      const { width, height } = size();
      expect(width).toBeLessThanOrEqual(900 - 2 * CROP_MARGIN + 0.01);
      expect(height).toBeLessThanOrEqual(600 - 2 * CROP_MARGIN + 0.01);
      expect(
        Math.max(width / (900 - 2 * CROP_MARGIN), height / (600 - 2 * CROP_MARGIN)),
      ).toBeCloseTo(1);
    });
  });

  it('keeps the colours of the clipping legend and of the straighten grid in contrast themes', async () => {
    const user = await openFrame();
    await user.click(button('Clipping'));
    const squares = document.querySelectorAll('[class*="clipMark"]');
    expect(squares).toHaveLength(2);
    for (const square of squares) expect(square).toHaveAttribute('data-keep-colours');
    await user.click(button('Clipping'));
    showTab('crop');
    screen.getByRole('slider', { name: 'Straighten' }).focus();
    await waitFor(() =>
      expect(document.querySelector('[class*="guide"]')).toHaveAttribute('data-keep-colours'),
    );
  });

  it('has no violations while the frame is being opened', async () => {
    ipc.developOpen.mockImplementationOnce(() => new Promise(() => {}));
    openLibrary();
    render(<DevelopView />);
    expect(await screen.findByText(/Opening/)).toBeInTheDocument();
    await expectNoA11yViolations(document.body);
  });

  it('groups its top buttons without the toolbar pattern', async () => {
    await openFrame();
    expect(screen.queryByRole('toolbar')).not.toBeInTheDocument();
    expect(button('Undo').closest('[role="group"]')).toHaveAccessibleName();
  });

  it('names the zoom in text, not with a label on a plain element', async () => {
    await openFrame();
    const zoom = screen.getByText('Zoom level').parentElement;
    expect(zoom).toHaveTextContent(/Zoom level [\d.]+%/);
    expect(zoom).not.toHaveAttribute('aria-label');
  });

  it('keeps focus on Undo when there is nothing left to undo', async () => {
    const user = await openFrame();
    screen.getByRole('slider', { name: 'Temperature' }).focus();
    await user.keyboard('{ArrowRight}');
    button('Undo').focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(button('Undo')).toHaveAttribute('aria-disabled', 'true'));
    expect(button('Undo')).toHaveFocus();
  });

  it('says nothing for each edit, and "Saved" once the edits rest', async () => {
    const user = await openFrame();
    screen.getByRole('slider', { name: 'Temperature' }).focus();
    await user.keyboard('{ArrowRight}');
    await waitFor(() => expect(screen.getByText('Saved')).toBeInTheDocument(), {
      timeout: SAVE_DELAY_MS * 4,
    });
    expect(screen.getByText('Saved')).toHaveAttribute('aria-live', 'off');
    expect(said()).not.toContain('Saved');
    expect(said()).not.toContain('Updating the picture…');
    await waitFor(() => expect(said()).toContain('Saved'), { timeout: SAVED_QUIET_MS * 2 });
    expect(said().filter((text) => text === 'Saved')).toHaveLength(1);
  });
});
