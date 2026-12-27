import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { resetAnnouncements, useAnnouncements } from '../../../../shared/announce/announce';
import type { ImportResult } from '../../../../shared/ipc';
import { expectNoA11yViolations } from '../../../../test-support';
import {
  ipc,
  libraryDetails,
  listeners,
  makeRoll,
  resetFake,
  rollPreview,
  state,
} from '../../../library/fake-ipc';
import { resetLibraryStore, useLibraryStore } from '../../../library/library-store';
import { resetEjectStore } from '../eject-store';
import { ScanSteps } from './test-rig';

vi.mock('../../../../shared/ipc', async () => (await import('../../../library/fake-ipc')).ipc);

/** Where the fake preview's frame `n` is found, and the address one column further on. */
const found = (n: number) => 1000 + 42 * (100 * (n - 1) + 4);
const COLUMN = 42;

function openLibrary(over = {}) {
  state.details = libraryDetails(over);
  const roll = makeRoll({ name: 'Harbour' });
  state.rolls = [roll];
  useLibraryStore.setState({
    phase: 'ready',
    library: state.details,
    rolls: [roll],
    rollId: roll.id,
  });
  return roll;
}

const list = () => screen.getByRole('textbox', { name: 'Frames to scan' });
const strip = () => screen.getByRole('listbox', { name: 'Frames on the strip' });
const boxes = () => within(strip()).getAllByRole('option');
const box = (n: number) =>
  within(strip()).getByRole('option', { name: new RegExp(`^Frame ${n}(?!\\d)`) });
const pictures = () => screen.getByRole('group', { name: 'Tick the frames to scan' });
const tick = (n: number) =>
  within(pictures()).getByRole('checkbox', { name: new RegExp(`^Frame ${n}(?!\\d)`) });
const ticked = () =>
  boxes().flatMap((option, i) => (option.getAttribute('aria-selected') === 'true' ? [i + 1] : []));
const moved = () => screen.getByRole('spinbutton', { name: /moved \(mm\)$/ });
const spacing = () => screen.getByRole('spinbutton', { name: /^Spacing/ });
const start = () => screen.getByRole('button', { name: /^Scan( \d+ frames?)?$/ });
const previewButton = () => screen.getByRole('button', { name: 'Preview the roll' });
const said = () => useAnnouncements.getState().messages.map((m) => m.text);
const heard = (text: string) => waitFor(() => expect(said()).toContain(text));
const request = () => ipc.scanStart.mock.calls.at(-1)?.[1];
const leftOf = (n: number) => Number.parseFloat(box(n).style.left);

async function ready() {
  await screen.findByText('Scanner: Nikon LS-50 ED.');
  await waitFor(() => expect(ipc.scanNumbers).toHaveBeenCalled());
}

/** The steps on a roll, with its preview on screen. */
async function previewed(user: ReturnType<typeof userEvent.setup>) {
  openLibrary();
  const view = render(<ScanSteps />);
  await ready();
  await user.click(previewButton());
  await screen.findByRole('listbox');
  return view;
}

/** Puts the keys on the strip. */
const onStrip = () => act(() => strip().focus());

/** The strip is drawn half its size, so a pointer pixel is two columns. */
function halfSize() {
  const track = strip().parentElement as HTMLElement;
  vi.spyOn(track, 'getBoundingClientRect').mockReturnValue({ width: 200 } as DOMRect);
}

const imported: ImportResult = {
  frames: ['a'],
  frame_ms: [1],
  skipped: [],
  warnings: [],
  base_is_guess: false,
  base_replaced: false,
  rebalanced: [],
};
const jobDone = () =>
  act(() =>
    listeners.done.forEach((cb) =>
      cb({ id: 'job-scan', result: { kind: 'Imported', ...imported } }),
    ),
  );
const jobFailed = (code: 'ScanFailed' | 'Cancelled') =>
  act(async () =>
    listeners.error.forEach((cb) => cb({ id: 'job-scan', error: { code, message: 'jammed' } })),
  );

async function scan(user: ReturnType<typeof userEvent.setup>) {
  await user.click(start());
  await screen.findByRole('list', { name: 'Background jobs' });
}

describe('Frames step', () => {
  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetEjectStore();
    resetAnnouncements();
  });

  it('shows without a preview only the list and the preview, with a hint', async () => {
    openLibrary();
    const { container } = render(<ScanSteps />);
    await ready();
    expect(list()).toHaveValue('1-40');
    expect(list()).toHaveAccessibleDescription('For example 1-6, 9, 12.');
    expect(screen.getByText(/a frame that the film does not have stops/)).toBeInTheDocument();
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(screen.queryByRole('spinbutton')).not.toBeInTheDocument();
    await expectNoA11yViolations(container);
  });

  it('ticks at first the frames that are not in the roll, and marks the others', async () => {
    const user = userEvent.setup();
    state.scanned = [1, 2];
    const { container } = await previewed(user);
    expect(ticked()).toEqual([3, 4]);
    expect(list()).toHaveValue('3-4');
    expect(box(1)).toHaveAccessibleName('Frame 1, scanned');
    expect(box(3)).toHaveAccessibleName('Frame 3');
    expect(tick(1)).not.toBeChecked();
    expect(tick(3)).toBeChecked();
    expect(screen.getByRole('img', { name: 'Frame 1, enlarged' })).toBeInTheDocument();
    expect(start()).toHaveTextContent('Scan 2 frames');
    await expectNoA11yViolations(container);
  });

  it('keeps the ticks and the list box in step, both ways', async () => {
    const user = userEvent.setup();
    await previewed(user);
    await user.click(tick(2));
    expect(list()).toHaveValue('1, 3-4');
    expect(ticked()).toEqual([1, 3, 4]);
    await user.clear(list());
    await user.type(list(), '4, 2');
    expect(ticked()).toEqual([2, 4]);
    expect(tick(2)).toBeChecked();
    expect(tick(3)).not.toBeChecked();
    // What was typed stays as typed.
    expect(list()).toHaveValue('4, 2');
  });

  it('keeps the last ticks while the list does not read, and starts from them', async () => {
    const user = userEvent.setup();
    const { container } = await previewed(user);
    await user.clear(list());
    await user.type(list(), '2-3,');
    expect(ticked()).toEqual([2, 3]);
    expect(list()).toHaveAttribute('aria-invalid', 'true');
    expect(start()).toBeDisabled();
    await expectNoA11yViolations(container);

    await user.click(tick(1));
    expect(list()).toHaveValue('1-3');
    expect(list()).not.toHaveAttribute('aria-invalid');

    await user.clear(list());
    await user.type(list(), '5');
    expect(screen.getByText('The film has only 4 frames.')).toBeInTheDocument();
    expect(start()).toBeDisabled();
  });

  it('ticks all and none, and says so', async () => {
    const user = userEvent.setup();
    state.scanned = [1, 2, 3, 4];
    const { container } = await previewed(user);
    expect(screen.getAllByText(/Every frame has been scanned/).length).toBeGreaterThan(0);
    expect(ticked()).toEqual([]);
    expect(start()).toBeDisabled();
    await expectNoA11yViolations(container);

    await user.click(screen.getByRole('button', { name: 'Tick all' }));
    expect(ticked()).toEqual([1, 2, 3, 4]);
    expect(said()).toContain('4 frames are ticked.');
    expect(screen.queryByText(/Every frame has been scanned/)).not.toBeInTheDocument();
    expect(start()).toBeEnabled();

    await user.click(screen.getByRole('button', { name: 'Tick none' }));
    expect(ticked()).toEqual([]);
    expect(list()).toHaveValue('');
    expect(said()).toContain('No frame is ticked.');
    expect(start()).toBeDisabled();
  });

  it('chooses and ticks frames with the keys, from one tab stop', async () => {
    const user = userEvent.setup();
    await previewed(user);
    expect(strip()).toHaveAttribute('aria-multiselectable', 'true');
    expect(boxes().every((option) => option.tabIndex === -1)).toBe(true);
    onStrip();
    const active = () => strip().getAttribute('aria-activedescendant');
    expect(active()).toBe(box(1).id);
    await user.keyboard('{ArrowRight}{ArrowRight}');
    expect(active()).toBe(box(3).id);
    await user.keyboard(' ');
    expect(box(3)).toHaveAttribute('aria-selected', 'false');
    expect(list()).toHaveValue('1-2, 4');
    await user.keyboard('{End}{ArrowRight}');
    expect(active()).toBe(box(4).id);
    await user.keyboard('{Home}{ArrowLeft}');
    expect(active()).toBe(box(1).id);
    // Alt and an arrow belong to Back and Next.
    await user.keyboard('{Alt>}{ArrowRight}{/Alt}{Control>}{ArrowRight}{/Control}');
    expect(active()).toBe(box(1).id);
  });

  it('gives the small pictures one tab stop, moved through with the arrows', async () => {
    const user = userEvent.setup();
    await previewed(user);
    const stops = () =>
      within(pictures())
        .getAllByRole('checkbox')
        .filter((input) => input.tabIndex === 0);
    expect(stops()).toEqual([tick(1)]);
    act(() => tick(1).focus());
    await user.keyboard('{ArrowRight}{ArrowDown}');
    expect(tick(3)).toHaveFocus();
    expect(stops()).toEqual([tick(3)]);
    expect(screen.getByRole('img', { name: 'Frame 3, enlarged' })).toBeInTheDocument();
    await user.keyboard(' ');
    expect(list()).toHaveValue('1-2, 4');
    await user.keyboard('{End}');
    expect(tick(4)).toHaveFocus();
    await user.keyboard('{Home}');
    expect(tick(1)).toHaveFocus();
  });

  it('moves one frame with Shift and the arrows, and says where it is once the keys rest', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{ArrowRight}{/Shift}');
    expect(box(1)).toHaveAccessibleName('Frame 1, moved 0.5 mm towards the end');
    expect(leftOf(1)).toBe(6);
    expect(leftOf(2)).toBe(104);
    expect(said()).toEqual([]);
    await heard('Frame 1 moved 0.5 mm towards the end.');
    expect(said()).toHaveLength(1);
    await user.keyboard('{Shift>}{ArrowLeft}{ArrowLeft}{/Shift}');
    expect(box(1)).toHaveAccessibleName('Frame 1');
    await heard('Frame 1 is where it was found.');
  });

  it('holds a frame at the ends of the film, with no dead zone on the way back', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{End}{Shift>}{ArrowRight>6/}{/Shift}');
    // Three steps fit after the last frame.
    expect(leftOf(4)).toBe(307);
    await heard('Frame 4 is at the end of the film.');
    await user.keyboard('{Shift>}{ArrowLeft}{/Shift}');
    expect(leftOf(4)).toBe(306);

    await user.keyboard('{Home}{Shift>}{ArrowLeft>8/}{/Shift}');
    expect(leftOf(1)).toBe(0);
    await heard('Frame 1 is at the start of the film.');
  });

  it('moves a frame by dragging it, keeps it on release and drops a drag called off', async () => {
    const user = userEvent.setup();
    await previewed(user);
    halfSize();
    fireEvent.pointerDown(box(2), { clientX: 10, pointerId: 1 });
    expect(strip()).toHaveFocus();
    expect(strip()).toHaveAttribute('aria-activedescendant', box(2).id);
    fireEvent.pointerMove(box(2), { clientX: 20, pointerId: 1 });
    // The box follows at once; the pictures and the field with it.
    expect(leftOf(2)).toBe(124);
    expect(moved()).toHaveValue(5.33);
    fireEvent.pointerUp(box(2), { pointerId: 1 });
    expect(leftOf(2)).toBe(124);
    expect(box(2)).toHaveAccessibleName('Frame 2, moved 5.3 mm towards the end');
    await heard('Frame 2 moved 5.3 mm towards the end.');

    fireEvent.pointerDown(box(2), { clientX: 20, pointerId: 2 });
    fireEvent.pointerMove(box(2), { clientX: 10, pointerId: 2 });
    expect(leftOf(2)).toBe(104);
    fireEvent.pointerCancel(box(2), { pointerId: 2 });
    expect(leftOf(2)).toBe(124);
  });

  it('takes a press that hardly moves as a click', async () => {
    const user = userEvent.setup();
    await previewed(user);
    halfSize();
    fireEvent.pointerDown(box(3), { clientX: 10, pointerId: 1 });
    fireEvent.pointerMove(box(3), { clientX: 12, pointerId: 1 });
    fireEvent.pointerUp(box(3), { pointerId: 1 });
    expect(leftOf(3)).toBe(204);
    expect(strip()).toHaveAttribute('aria-activedescendant', box(3).id);
    expect(ticked()).toEqual([1, 2, 3, 4]);
  });

  it('moves all frames together and says how many are held at an end', async () => {
    const user = userEvent.setup();
    const { container } = await previewed(user);
    await user.click(screen.getByRole('radio', { name: 'All frames' }));
    await user.clear(moved());
    await user.type(moved(), '5');
    expect([1, 2, 3, 4].map(leftOf)).toEqual([
      expect.closeTo(23, 0),
      expect.closeTo(123, 0),
      expect.closeTo(223, 0),
      307,
    ]);
    await heard('All frames moved 5.0 mm towards the end. 1 frame is held at an end of the film.');
    await expectNoA11yViolations(container);

    // Back again, every frame is exactly where it was.
    await user.clear(moved());
    await user.type(moved(), '0');
    expect([1, 2, 3, 4].map(leftOf)).toEqual([4, 104, 204, 304]);

    // The drag moves them all too.
    halfSize();
    fireEvent.pointerDown(box(3), { clientX: 10, pointerId: 1 });
    fireEvent.pointerMove(box(3), { clientX: 15, pointerId: 1 });
    fireEvent.pointerUp(box(3), { pointerId: 1 });
    expect([1, 2, 3].map(leftOf)).toEqual([14, 114, 214]);
  });

  it('takes a position in mm from the field, and changes the spacing', async () => {
    const user = userEvent.setup();
    await previewed(user);
    await user.click(tick(2));
    expect(screen.getByRole('spinbutton', { name: 'Frame 2 moved (mm)' })).toHaveValue(0);
    await user.clear(moved());
    await user.type(moved(), '-1');
    expect(box(2)).toHaveAccessibleName('Frame 2, moved 1.0 mm towards the start');
    await user.tab();
    expect(moved()).toHaveValue(-1);

    await user.clear(spacing());
    await user.type(spacing(), '1');
    expect(box(1)).toHaveAccessibleName('Frame 1');
    // One mm on from the spacing, one mm back on its own.
    expect(box(2)).toHaveAccessibleName('Frame 2');
    expect(box(3)).toHaveAccessibleName('Frame 3, moved 2.0 mm towards the end');
    await heard('Spacing 1.0 mm wider per frame. 1 frame is held at an end of the film.');
  });

  it('puts one frame, or all, back where it was found', async () => {
    const user = userEvent.setup();
    await previewed(user);
    await user.clear(spacing());
    await user.type(spacing(), '0.5');
    await user.click(screen.getByRole('radio', { name: 'All frames' }));
    await user.clear(moved());
    await user.type(moved(), '1');
    onStrip();
    await user.keyboard('{ArrowRight}');
    await user.click(screen.getByRole('button', { name: 'Reset this frame' }));
    expect(box(2)).toHaveAccessibleName('Frame 2');
    expect(box(1)).toHaveAccessibleName('Frame 1, moved 1.0 mm towards the end');
    expect(said()).toContain('Frame 2 is back where it was found.');

    await user.click(screen.getByRole('button', { name: 'Reset all' }));
    expect([1, 2, 3, 4].map(leftOf)).toEqual([4, 104, 204, 304]);
    expect(moved()).toHaveValue(0);
    expect(spacing()).toHaveValue(0);
    expect(said()).toContain('All frames are back where they were found.');
  });

  it('lets frames be ticked but not moved where their places are not known', async () => {
    const user = userEvent.setup();
    state.previewImage = rollPreview(3, false);
    const { container } = await previewed(user);
    expect(screen.getByText(/does not say where the frames are/)).toBeInTheDocument();
    expect(screen.queryByRole('spinbutton')).not.toBeInTheDocument();
    expect(screen.queryByRole('button', { name: /Reset/ })).not.toBeInTheDocument();
    expect([1, 2, 3].map(leftOf)).toEqual([0, 100, 200]);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift}');
    expect(leftOf(1)).toBe(0);
    halfSize();
    fireEvent.pointerDown(box(2), { clientX: 10, pointerId: 1 });
    fireEvent.pointerMove(box(2), { clientX: 60, pointerId: 1 });
    fireEvent.pointerUp(box(2), { pointerId: 1 });
    expect(leftOf(2)).toBe(100);
    await user.keyboard(' ');
    expect(list()).toHaveValue('1, 3');
    await expectNoA11yViolations(container);

    await scan(user);
    expect(request()).toMatchObject({ frames: [1, 3], positions: [], preview_id: null });
  });

  it('sends the chosen frames, and of the moved ones only those chosen', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{ArrowRight}{Shift>}{ArrowRight}{/Shift}');
    await user.keyboard('{ArrowRight}{Shift>}{ArrowLeft}{/Shift}');
    await user.clear(list());
    await user.type(list(), '1, 3');
    await scan(user);
    expect(request()).toMatchObject({
      frames: [1, 3],
      positions: [{ frame: 3, top: found(3) - COLUMN }],
      preview_id: 7,
    });
  });

  it('locks the frames while a scan runs', async () => {
    const user = userEvent.setup();
    const { container } = await previewed(user);
    await scan(user);
    expect(list()).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Tick all' })).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Reset all' })).toBeDisabled();
    expect(moved()).toBeDisabled();
    expect(tick(1)).toBeDisabled();
    expect(strip()).toHaveAttribute('aria-readonly', 'true');
    onStrip();
    await user.keyboard(' {Shift>}{ArrowRight}{/Shift}');
    expect(ticked()).toEqual([1, 2, 3, 4]);
    expect(leftOf(1)).toBe(4);
    halfSize();
    fireEvent.pointerDown(box(2), { clientX: 10, pointerId: 1 });
    fireEvent.pointerMove(box(2), { clientX: 40, pointerId: 1 });
    expect(leftOf(2)).toBe(104);
    await expectNoA11yViolations(container);
  });

  it('locks the frames of a read-only library', async () => {
    openLibrary({ read_only: true });
    render(<ScanSteps />);
    await ready();
    expect(list()).toBeDisabled();
    expect(screen.getByRole('button', { name: 'Tick all' })).toBeDisabled();
  });

  it('returns to the frames not scanned after a scan, and keeps the corrections', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await user.clear(list());
    await user.type(list(), '1-2');
    await scan(user);
    state.scanned = [1, 2];
    jobDone();
    await waitFor(() => expect(list()).toHaveValue('3-4'));
    expect(leftOf(1)).toBe(5);
    expect(strip()).toBeInTheDocument();
  });

  it('leaves the frames a cancelled scan stored out of the choice', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await user.clear(list());
    await user.type(list(), '1-3');
    await scan(user);
    state.scanned = [1];
    await jobFailed('Cancelled');
    await waitFor(() => expect(list()).toHaveValue('2-3'));
    expect(leftOf(1)).toBe(5);

    // Nothing left of the choice: it is automatic again.
    await scan(user);
    state.scanned = [1, 2, 3];
    await jobFailed('Cancelled');
    await waitFor(() => expect(list()).toHaveValue('4'));
  });

  it('keeps a list of frames to scan again when that scan is cancelled', async () => {
    const user = userEvent.setup();
    state.scanned = [1, 2];
    await previewed(user);
    await user.clear(list());
    await user.type(list(), '1-3');
    await scan(user);
    state.scanned = [1, 2, 3];
    await jobFailed('Cancelled');
    await waitFor(() => expect(list()).toHaveValue('1-2'));
  });

  it('wants a new preview after a failed scan, once', async () => {
    const user = userEvent.setup();
    const { container } = await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift}');
    await user.clear(list());
    await user.type(list(), '1-2');
    await scan(user);
    await jobFailed('ScanFailed');
    await waitFor(() => expect(screen.queryByRole('listbox')).not.toBeInTheDocument());
    // On Frames and on Scan.
    expect(screen.getAllByText(/Preview the roll again before you move/)).toHaveLength(2);
    // Starting again scans no frame that was left out.
    expect(list()).toHaveValue('1-2');
    await expectNoA11yViolations(container);

    await scan(user);
    expect(request()).toMatchObject({ frames: [1, 2], positions: [], preview_id: null });
    jobDone();
    await user.click(previewButton());
    await screen.findByRole('listbox');
    expect(screen.queryByText(/Preview the roll again before you move/)).not.toBeInTheDocument();
    expect(leftOf(1)).toBe(4);
  });

  it('says nothing of a preview when a scan without one fails', async () => {
    const user = userEvent.setup();
    openLibrary();
    render(<ScanSteps />);
    await ready();
    await user.clear(list());
    await user.type(list(), '2');
    await scan(user);
    await jobFailed('ScanFailed');
    expect(list()).toHaveValue('2');
    expect(screen.queryByText(/Preview the roll again before you move/)).not.toBeInTheDocument();
  });

  it('chooses the frames found after a scan of all 40 was refused', async () => {
    const user = userEvent.setup();
    openLibrary();
    render(<ScanSteps />);
    await ready();
    await waitFor(() => expect(start()).toBeEnabled());
    await scan(user);
    await jobFailed('ScanFailed');
    await user.click(previewButton());
    await screen.findByRole('listbox');
    expect(list()).toHaveValue('1-4');
    expect(list()).not.toHaveAttribute('aria-invalid');
  });

  it('keeps a list typed before the first preview', async () => {
    const user = userEvent.setup();
    openLibrary();
    render(<ScanSteps />);
    await ready();
    await user.clear(list());
    await user.type(list(), '2-3');
    await user.click(previewButton());
    await screen.findByRole('listbox');
    expect(list()).toHaveValue('2-3');
    expect(ticked()).toEqual([2, 3]);
  });

  it('scans what the box says after a second preview failed', async () => {
    const user = userEvent.setup();
    await previewed(user);
    await user.clear(list());
    expect(ticked()).toEqual([]);
    await user.type(list(), '1-6');
    expect(start()).toBeDisabled();
    ipc.scanPreview.mockRejectedValueOnce(new Error('jammed'));
    await user.click(previewButton());
    await waitFor(() => expect(screen.queryByRole('listbox')).not.toBeInTheDocument());
    await waitFor(() => expect(start()).toBeEnabled());
    expect(list()).toHaveValue('1-6');
    expect(start()).toHaveTextContent('Scan 6 frames');
    await scan(user);
    expect(request()).toMatchObject({ frames: [1, 2, 3, 4, 5, 6], positions: [] });
  });

  it('leaves the strip where the user scrolled it while all frames move', async () => {
    const user = userEvent.setup();
    await previewed(user);
    const box = strip().parentElement?.parentElement as HTMLElement;
    Object.defineProperty(box, 'clientWidth', { value: 150 });
    await user.click(screen.getByRole('radio', { name: 'All frames' }));
    box.scrollLeft = 200;
    await user.clear(moved());
    await user.type(moved(), '1');
    expect(leftOf(1)).toBeGreaterThan(4);
    expect(box.scrollLeft).toBe(200);
    await user.click(tick(4));
    act(() => tick(3).focus());
    expect(box.scrollLeft).not.toBe(200);
  });

  it('forgets the preview, the moves and the choice on an eject', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift} ');
    expect(list()).toHaveValue('2-4');
    const eject = screen.getAllByRole('button', { name: 'Eject film' })[0] as HTMLElement;
    await user.click(eject);
    expect(screen.queryByRole('listbox')).not.toBeInTheDocument();
    expect(list()).toHaveValue('1-40');
    await user.click(previewButton());
    await screen.findByRole('listbox');
    expect(leftOf(1)).toBe(4);
    expect(ticked()).toEqual([1, 2, 3, 4]);
  });

  it('starts from the found places and the automatic choice on a new preview', async () => {
    const user = userEvent.setup();
    await previewed(user);
    onStrip();
    await user.keyboard('{Shift>}{ArrowRight}{/Shift} ');
    await user.click(previewButton());
    await screen.findByRole('listbox');
    expect(leftOf(1)).toBe(4);
    expect(list()).toHaveValue('1-4');
  });
});
