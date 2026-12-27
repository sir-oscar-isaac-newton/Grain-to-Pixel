// The export dialog when the negative is asked for instead of the converted picture (P-46).
import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import type { ExportPreset } from '../../shared/ipc';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import {
  DEFAULT_EXPORT_PRESETS,
  libraryDetails,
  listeners,
  makeFrames,
  makeRoll,
  resetFake,
  state,
} from './fake-ipc';
import { resetLibraryStore, useLibraryStore } from './library-store';
import { LibraryView } from './LibraryView';
import { resetThumbnails } from './thumbnails';

vi.mock('../../shared/ipc', async () => (await import('./fake-ipc')).ipc);

const [ARCHIVE, SHARE] = DEFAULT_EXPORT_PRESETS as [ExportPreset, ExportPreset];
const INFRARED = 'Also save the infrared as a second file';

/** Options as a settings file from before the negative existed holds them. */
function withoutNewKeys(options: ExportPreset['options']): ExportPreset['options'] {
  const old: Record<string, unknown> = { ...options };
  delete old.content;
  delete old.negative_ir;
  return old as ExportPreset['options'];
}

const dialog = () => screen.getByRole('dialog', { name: 'Export' });
const d = () => within(dialog());
const button = (name: string) => d().getByRole('button', { name });
const converted = () => d().getByRole('radio', { name: /^Converted picture/ });
const negative = () => d().getByRole('radio', { name: /^Negative, not converted/ });
const infrared = () => d().getByRole('checkbox', { name: INFRARED });
const presetSelect = () => d().getByRole('combobox', { name: 'Preset' });
const colourSpace = () => d().getByRole('combobox', { name: /Colour space/ });
const size = () => d().getByRole('combobox', { name: /^Size/ });
const customField = () => d().queryByRole('spinbutton', { name: 'Long edge in pixels' });
const presetOption = (name: string) => within(presetSelect()).queryByRole('option', { name });

/** The settings that only a converted picture has. */
function convertedOnly() {
  return [
    d().queryByRole('group', { name: 'File format' }),
    d().queryByRole('combobox', { name: /Colour space/ }),
    d().queryByRole('group', { name: 'Black-and-white frames' }),
    d().queryByRole('combobox', { name: /^Size/ }),
  ];
}

async function openDialog() {
  const user = userEvent.setup();
  state.details = libraryDetails();
  state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
  state.frames = makeFrames('summer', 3);
  render(<LibraryView />);
  await screen.findAllByRole('gridcell');
  act(() => useLibraryStore.getState().setSelected(['summer-f00001', 'summer-f00002']));
  await user.click(screen.getByRole('button', { name: 'Export…' }));
  await screen.findByRole('dialog', { name: 'Export' });
  // The presets are there, so the settings have been read.
  if (state.exportPresets.length > 0) {
    await waitFor(() =>
      expect(within(presetSelect()).getAllByRole('option').length).toBeGreaterThan(1),
    );
  }
  return user;
}

type User = ReturnType<typeof userEvent.setup>;

async function chooseFolder(user: User) {
  await user.click(button('Choose folder…'));
  await d().findByText('/films/Library');
}

async function startExport(user: User) {
  await user.click(button('Export'));
  await d().findByRole('progressbar', { name: 'Export 2 frames' });
}

describe('ExportDialog, the negative', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    restoreLayout = mockLayout(900, 600);
  });
  afterEach(() => restoreLayout());

  it('starts on the converted picture, with its settings and no infrared box', async () => {
    await openDialog();
    expect(d().getByRole('group', { name: 'What to export' })).toBeInTheDocument();
    expect(converted()).toBeChecked();
    expect(negative()).not.toBeChecked();
    for (const control of convertedOnly()) expect(control).toBeInTheDocument();
    expect(d().queryByRole('checkbox', { name: INFRARED })).toBeNull();
    expect(d().queryByText(/16-bit TIFF at full size/)).toBeNull();
    expect(d().getByText('Write 2 frames, with the colour profile embedded.')).toBeInTheDocument();
  });

  it('hides what does not apply to a negative, and offers the infrared', async () => {
    const user = await openDialog();
    await user.click(d().getByRole('radio', { name: /JPEG/ }));
    expect(d().getByRole('slider', { name: 'JPEG quality' })).toBeInTheDocument();

    await user.click(negative());
    expect(negative()).toBeChecked();
    for (const control of convertedOnly()) expect(control).toBeNull();
    expect(d().queryByRole('slider')).toBeNull();
    expect(infrared()).not.toBeChecked();
    expect(infrared()).toHaveAccessibleDescription(/ends in _IR.*Only frames that have infrared/);
    expect(d().getByText(/Written as a 16-bit TIFF at full size/)).toBeInTheDocument();
    expect(
      d().getByText('Write the negatives of 2 frames, without a colour profile.'),
    ).toBeInTheDocument();
    // What applies to both stays.
    expect(d().getByRole('textbox', { name: /File name/ })).toBeInTheDocument();
    expect(d().getByRole('checkbox', { name: 'Write metadata' })).toBeInTheDocument();
    expect(button('Choose folder…')).toBeInTheDocument();
  });

  it('brings the hidden settings back as they were', async () => {
    const user = await openDialog();
    await user.click(d().getByRole('radio', { name: /JPEG/ }));
    d().getByRole('slider', { name: 'JPEG quality' }).focus();
    await user.keyboard('{ArrowLeft}');
    await user.selectOptions(colourSpace(), 'adobe_rgb');
    await user.click(d().getByRole('radio', { name: 'Always RGB' }));
    await user.selectOptions(size(), 'custom');
    await user.type(customField() as HTMLElement, '2500');

    await user.click(negative());
    await user.click(infrared());
    await user.click(converted());

    expect(d().getByRole('radio', { name: /JPEG/ })).toBeChecked();
    expect(d().getByRole('slider', { name: 'JPEG quality' })).toHaveAttribute(
      'aria-valuenow',
      '91',
    );
    expect(colourSpace()).toHaveValue('adobe_rgb');
    expect(d().getByRole('radio', { name: 'Always RGB' })).toBeChecked();
    expect(size()).toHaveValue('custom');
    expect(customField()).toHaveValue(2500);
    // The infrared choice is kept too.
    await user.click(negative());
    expect(infrared()).toBeChecked();
  });

  it.each([
    ['empty', ''],
    ['100', '100'],
  ])('drops a custom size that is wrong (%s), so Export is not disabled', async (_, text) => {
    const user = await openDialog();
    await chooseFolder(user);
    await user.selectOptions(size(), 'custom');
    if (text !== '') await user.type(customField() as HTMLElement, text);
    expect(button('Export')).toBeDisabled();

    await user.click(negative());
    expect(button('Export')).toBeEnabled();
    expect(button('Save as preset…')).toBeEnabled();

    await user.click(converted());
    expect(size()).toHaveValue('full');
    expect(customField()).toBeNull();
    expect(d().queryByRole('alert')).toBeNull();

    await user.click(negative());
    await startExport(user);
    expect(state.exports[0]?.options.long_edge).toBeNull();
  });

  it('asks the app for the negative, with the infrared when ticked', async () => {
    const user = await openDialog();
    await chooseFolder(user);
    await user.click(negative());
    await user.click(infrared());
    await startExport(user);

    expect(state.exports[0]?.options).toEqual({
      format: 'tiff16',
      space: 'srgb',
      jpeg_quality: 92,
      dest_dir: '/films/Library',
      template: '{roll}_{index:03}',
      write_metadata: true,
      long_edge: null,
      colour: 'auto',
      content: 'negative',
      negative_ir: true,
    });
    expect(state.lastExport?.options.content).toBe('negative');
    expect(state.lastExport?.options.negative_ir).toBe(true);
  });

  it('shows an example name ending in .tif, whatever the format was', async () => {
    const user = await openDialog();
    await user.click(d().getByRole('radio', { name: /JPEG/ }));
    expect(d().getByText('Example: Roll_001.jpg')).toBeInTheDocument();
    await user.click(negative());
    expect(d().getByText('Example: Roll_001.tif')).toBeInTheDocument();

    const name = d().getByRole('textbox', { name: /File name/ });
    await user.clear(name);
    await user.type(name, 'neg.{{ext}');
    expect(d().getByText('Example: neg.tif')).toBeInTheDocument();
  });

  it('counts both files of a pair in the summary', async () => {
    const user = await openDialog();
    await chooseFolder(user);
    await user.click(negative());
    await user.click(infrared());
    await startExport(user);
    act(() =>
      listeners.done.forEach((cb) =>
        cb({
          id: 'job-export-1',
          result: {
            kind: 'Exported',
            frame_ms: [],
            failed: [],
            files: [
              { frame_id: 'summer-f00001', path: '/films/Library/Summer_001.tif' },
              { frame_id: 'summer-f00001', path: '/films/Library/Summer_001_IR.tif' },
              { frame_id: 'summer-f00002', path: '/films/Library/Summer_002.tif' },
              { frame_id: 'summer-f00002', path: '/films/Library/Summer_002_IR.tif' },
            ],
          } as never,
        }),
      ),
    );
    expect(await d().findByText('4 files written to /films/Library.')).toBeInTheDocument();
    expect(d().getByText('4 files written')).toBeInTheDocument();
  });

  describe('with presets', () => {
    async function saveAs(user: User, name: string) {
      await user.click(button('Save as preset…'));
      await user.type(d().getByRole('textbox', { name: 'Preset name' }), name);
      await user.click(button('Save preset'));
      await waitFor(() => expect(presetSelect()).toHaveValue(name));
    }

    it('saves, chooses and updates a preset for the negative', async () => {
      const user = await openDialog();
      await user.click(negative());
      await user.click(infrared());
      await saveAs(user, 'Raw');
      expect(state.exportPresets[2]?.options).toMatchObject({
        content: 'negative',
        negative_ir: true,
      });
      expect(button('Update')).toBeDisabled();

      await user.selectOptions(presetSelect(), 'Share (JPEG sRGB)');
      expect(converted()).toBeChecked();
      await user.selectOptions(presetSelect(), 'Raw');
      expect(negative()).toBeChecked();
      expect(infrared()).toBeChecked();

      await user.click(infrared());
      expect(presetOption('Raw (modified)')).toBeInTheDocument();
      await user.click(button('Update'));
      await waitFor(() => expect(button('Update')).toHaveAttribute('aria-disabled', 'true'));
      expect(state.exportPresets[2]?.options.negative_ir).toBe(false);
      expect(presetOption('Raw')).toBeInTheDocument();
    });

    it('marks a preset modified when the content changes, both ways', async () => {
      state.exportPresets = [
        ARCHIVE,
        { name: 'Raw', options: { ...ARCHIVE.options, content: 'negative' } },
      ];
      const user = await openDialog();
      await user.selectOptions(presetSelect(), 'Archive (TIFF 16-bit)');
      await user.click(negative());
      expect(presetOption('Archive (TIFF 16-bit) (modified)')).toBeInTheDocument();
      expect(button('Update')).toBeEnabled();
      await user.click(converted());
      expect(button('Update')).toBeDisabled();

      await user.selectOptions(presetSelect(), 'Raw');
      await user.click(converted());
      expect(presetOption('Raw (modified)')).toBeInTheDocument();
      await user.click(negative());
      expect(presetOption('Raw')).toBeInTheDocument();
    });

    it('does not count the hidden infrared choice against a converted preset', async () => {
      const user = await openDialog();
      await user.selectOptions(presetSelect(), 'Archive (TIFF 16-bit)');
      await user.click(negative());
      await user.click(infrared());
      await user.click(converted());
      expect(presetOption('Archive (TIFF 16-bit)')).toBeInTheDocument();
      expect(button('Update')).toBeDisabled();
    });

    it('keeps a preset from before this option on the converted picture', async () => {
      state.exportPresets = [{ name: 'Old', options: withoutNewKeys(SHARE.options) }];
      const user = await openDialog();
      await user.click(negative());
      await user.click(infrared());
      await user.selectOptions(presetSelect(), 'Old');
      expect(converted()).toBeChecked();
      expect(button('Update')).toBeDisabled();
      await chooseFolder(user);
      await startExport(user);
      expect(state.exports[0]?.options).toMatchObject({
        content: 'converted',
        negative_ir: false,
      });
    });

    it('keeps last options from before this option on the converted picture', async () => {
      state.lastExport = {
        options: withoutNewKeys({ ...SHARE.options, dest_dir: '/out' }),
        preset: null,
      };
      const user = await openDialog();
      await d().findByText('/out');
      expect(converted()).toBeChecked();
      await startExport(user);
      expect(state.exports[0]?.options).toMatchObject({
        content: 'converted',
        negative_ir: false,
      });
    });

    it('opens on the negative when that was exported last', async () => {
      state.lastExport = {
        options: { ...SHARE.options, dest_dir: '/out', content: 'negative', negative_ir: true },
        preset: null,
      };
      await openDialog();
      await waitFor(() => expect(negative()).toBeChecked());
      expect(infrared()).toBeChecked();
    });
  });

  it('has no accessibility violations for a negative', async () => {
    const user = await openDialog();
    await user.click(negative());
    await expectNoA11yViolations(document.body);
    await user.click(infrared());
    await expectNoA11yViolations(document.body);
  });
});
