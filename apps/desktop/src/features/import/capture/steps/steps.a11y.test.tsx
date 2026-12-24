// Q-04: the camera steps from the keyboard, and what they say to a screen reader.
import { act, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { Announcer } from '../../../../app/Announcer';
import { useAnnouncements } from '../../../../shared/announce/announce';
import type { LightStatus } from '../../../../shared/ipc';
import {
  ipc,
  libraryDetails,
  listeners,
  makeRoll,
  resetFake,
  state,
} from '../../../library/fake-ipc';
import { resetLibraryStore, useLibraryStore } from '../../../library/library-store';
import { DEFAULT_STEPS, RigSteps, type CameraStep } from './test-rig';

vi.mock('../../../../shared/ipc', async () => (await import('../../../library/fake-ipc')).ipc);

/** The text on screen, not the copy the announcer holds. */
const SHOWN = { ignore: '[aria-live] *, script, style' };

async function ready(steps: CameraStep[] = DEFAULT_STEPS) {
  const user = userEvent.setup();
  state.details = libraryDetails();
  const roll = makeRoll({ name: 'Harbour' });
  state.rolls = [roll];
  useLibraryStore.setState({
    phase: 'ready',
    library: state.details,
    rolls: [roll],
    rollId: roll.id,
  });
  render(
    <>
      <Announcer />
      <RigSteps steps={steps} />
    </>,
  );
  await screen.findByText('Camera: Nikon D600', SHOWN);
  await user.click(screen.getByRole('button', { name: 'Connect light' }));
  await screen.findByRole('button', { name: 'Reconnect light' });
  return { user, roll };
}

const said = (urgent = false) =>
  useAnnouncements
    .getState()
    .messages.filter((m) => m.urgent === urgent)
    .map((m) => m.text);

const emitLight = (status: LightStatus) => act(() => listeners.light.forEach((cb) => cb(status)));

const done = (id: string, result: object) =>
  act(() => listeners.done.forEach((cb) => cb({ id, result: result as never })));

describe('Camera steps accessibility (Q-04)', () => {
  beforeEach(() => {
    resetFake();
    resetLibraryStore();
  });

  it('says that the light connected, and interrupts once when it trips', async () => {
    await ready(['status']);
    await waitFor(() => expect(said()).toContain('Light connected'));
    emitLight({ temp_c: 70, vbus_mv: 5000, tripped: true });
    emitLight({ temp_c: 71, vbus_mv: 5000, tripped: true });
    await waitFor(() => expect(said(true)).toHaveLength(1));
    expect(said(true)[0]).toMatch(/too hot/);
  });

  it('says what a calibration found, once', async () => {
    const { user } = await ready();
    await user.click(screen.getByRole('button', { name: 'Calibrate' }));
    await waitFor(() => expect(useLibraryStore.getState().jobs).toHaveLength(1));
    expect(said().join(' ')).toContain('Harbour');
    done(state.calibrationJob, {
      kind: 'Calibrated',
      levels: [212, 140, 5],
      reached: [0.93, 0.94, 0.987],
      shots: [3, 2, 2],
      warnings: [],
      exposure: { exposure_time: { num: 1, den: 50 }, iso: 100, f_number: { num: 8, den: 1 } },
    });
    await screen.findByText('Red 212: 93 % of full scale in 3 shots', SHOWN);
    const after = said();
    expect(after.filter((text) => text.includes('Red 212'))).toHaveLength(1);
    expect(said().filter((text) => /Harbour.*done/i.test(text))).toEqual([]);
  });

  it('says that a frame was captured and stored', async () => {
    const { user } = await ready(['status', 'next']);
    await user.click(screen.getByRole('button', { name: /^Next frame/ }));
    await screen.findByRole('list', { name: 'Steps of this capture' });
    done(state.captureJob, {
      kind: 'Imported',
      frames: ['f1'],
      skipped: [],
      frame_ms: [9000],
      warnings: [],
      base_is_guess: false,
      base_replaced: false,
    });
    await waitFor(() => expect(said().join(' ')).toMatch(/stored/i));
  });

  describe('the calibration area', () => {
    async function live() {
      const view = await ready(['status', 'levels']);
      await view.user.click(screen.getByRole('button', { name: 'Start live view' }));
      await screen.findByRole('img', { name: 'Live view of the camera' });
      return view;
    }
    const keys = () => screen.getByRole('application', { name: /^Calibration area/ });
    const area = () => screen.queryByRole('img', { name: /^Calibration area/ });

    it('is moved and resized with the arrow keys, said, and used by Calibrate', async () => {
      const { user } = await live();
      await screen.findByRole('radio', { name: 'Whole frame' });
      keys().focus();
      await user.keyboard('{ArrowRight}');
      const moved = area()?.getAttribute('aria-label') ?? '';
      expect(moved).toMatch(/across/);
      expect(said()).toContain(moved);
      await user.keyboard('{Shift>}{ArrowUp}{/Shift}');
      expect(area()?.getAttribute('aria-label')).not.toBe(moved);
      await user.click(screen.getByRole('button', { name: 'Calibrate' }));
      await waitFor(() => expect(ipc.captureCalibrate).toHaveBeenCalled());
      expect(ipc.captureCalibrate.mock.calls[0]?.[2]).toMatchObject({ w: expect.any(Number) });
    });

    it('is started by a key press on "Draw the calibration area" without zoom steps', async () => {
      state.zoomSteps = [];
      const { user } = await live();
      const draw = await screen.findByRole('button', {
        name: 'Draw the calibration area on the picture',
      });
      draw.focus();
      await user.keyboard('{Enter}');
      expect(keys()).toHaveFocus();
      expect(area()).toBeInTheDocument();
    });
  });
});
