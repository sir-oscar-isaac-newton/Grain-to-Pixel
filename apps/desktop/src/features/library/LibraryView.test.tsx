import { act, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useUiStore } from '../../app/store';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import { ipc, libraryDetails, listeners, makeFrames, makeRoll, resetFake, state } from './fake-ipc';
import { resetLibraryStore, useLibraryStore } from './library-store';
import { LibraryView } from './LibraryView';
import { RELOAD_DELAY_MS } from './use-library-events';
import { resetThumbnails } from './thumbnails';

vi.mock('../../shared/ipc', async () => (await import('./fake-ipc')).ipc);

/** A library with rolls "Summer" (3 frames) and "Winter" (2 frames), already open. */
function openLibrary(over = {}) {
  const summer = makeRoll({
    id: 'summer',
    name: 'Summer',
    film_stock: 'Portra 400',
    camera: 'Nikon F3',
  });
  const winter = makeRoll({ id: 'winter', name: 'Winter', film_stock: 'HP5', camera: 'Leica M6' });
  state.details = libraryDetails(over);
  state.rolls = [summer, winter];
  state.frames = [...makeFrames('summer', 3), ...makeFrames('winter', 2)];
  return { summer, winter };
}

describe('LibraryView', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    restoreLayout = mockLayout(900, 600);
  });
  afterEach(() => {
    restoreLayout();
    vi.useRealTimers();
  });

  describe('opening a library', () => {
    it('shows the rolls and frames of the library that is already open', async () => {
      openLibrary();
      render(<LibraryView />);
      expect(await screen.findByRole('navigation', { name: 'Rolls' })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Summer/ })).toBeInTheDocument();
      expect(screen.getByRole('button', { name: /Winter/ })).toBeInTheDocument();
      expect(screen.getByText('Library: Film')).toBeInTheDocument();
      expect(screen.getByText('54.9 GB free')).toBeInTheDocument();
      expect(await screen.findAllByRole('gridcell')).toHaveLength(5);
      expect(ipc.libraryOpen).not.toHaveBeenCalled();
    });

    it('reopens the last library at start', async () => {
      openLibrary();
      const open = state.details;
      state.details = null;
      state.lastLibrary = '/films/Library';
      ipc.libraryOpen.mockImplementationOnce(async () => {
        state.details = open;
        return { app_version: '1', library: open };
      });
      render(<LibraryView />);
      expect(await screen.findByRole('navigation', { name: 'Rolls' })).toBeInTheDocument();
      expect(ipc.libraryOpen).toHaveBeenCalledWith('/films/Library');
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    });

    it('asks which library to use when there is none, and says why the last one failed', async () => {
      state.lastLibrary = '/films/Gone';
      ipc.libraryOpen.mockRejectedValueOnce(new Error('That folder is not a library.'));
      render(<LibraryView />);
      const dialog = await screen.findByRole('dialog', { name: 'Set up your library' });
      expect(within(dialog).getByRole('alert')).toHaveTextContent(
        'Your last library could not be opened: That folder is not a library.',
      );
    });

    it('creates a library: shows the location and free space, then opens it', async () => {
      const user = userEvent.setup();
      render(<LibraryView />);
      const dialog = await screen.findByRole('dialog', { name: 'Set up your library' });
      const create = within(dialog).getByRole('button', { name: 'Create library' });
      expect(create).toBeDisabled();

      await user.click(within(dialog).getByRole('button', { name: 'Choose folder…' }));
      expect(await within(dialog).findByText('54.9 GB')).toBeInTheDocument();
      expect(within(dialog).getAllByText('/films/Library').length).toBeGreaterThan(0);
      expect(within(dialog).getByRole('textbox', { name: 'Library name' })).toHaveValue('Library');

      await user.clear(within(dialog).getByRole('textbox', { name: 'Library name' }));
      await expectNoA11yViolations(document.body);
      await user.type(within(dialog).getByRole('textbox', { name: 'Library name' }), 'Negatives');
      await user.click(create);

      await waitFor(() =>
        expect(ipc.libraryCreate).toHaveBeenCalledWith('/films/Library', 'Negatives'),
      );
      expect(await screen.findByRole('navigation', { name: 'Rolls' })).toBeInTheDocument();
      expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
      expect(screen.getByText('Library: Negatives')).toBeInTheDocument();
    });

    it('refuses a folder that is not empty and points to the right choice for a library', async () => {
      const user = userEvent.setup();
      state.folder = { exists: true, is_empty: false, has_library: false };
      render(<LibraryView />);
      const dialog = await screen.findByRole('dialog');
      await user.click(within(dialog).getByRole('button', { name: 'Choose folder…' }));
      expect(await within(dialog).findByRole('alert')).toHaveTextContent('not empty');
      await expectNoA11yViolations(document.body);
      expect(within(dialog).getByRole('button', { name: 'Create library' })).toBeDisabled();

      state.folder = { exists: true, is_empty: false, has_library: true };
      await user.click(within(dialog).getByRole('button', { name: 'Choose folder…' }));
      expect(await within(dialog).findByText(/already holds a library/)).toBeInTheDocument();

      await user.click(within(dialog).getByRole('radio', { name: 'Open an existing library' }));
      const open = within(dialog).getByRole('button', { name: 'Open library' });
      await waitFor(() => expect(open).toBeEnabled());
    });

    it('warns when there is little free space, and shows the backend error if creating fails', async () => {
      const user = userEvent.setup();
      ipc.folderCheck.mockResolvedValueOnce({
        path: '/films/Library',
        exists: true,
        is_empty: true,
        has_library: false,
        free_bytes: 5_000_000_000,
      });
      ipc.libraryCreate.mockRejectedValueOnce(new Error('Disk is write-protected.'));
      render(<LibraryView />);
      const dialog = await screen.findByRole('dialog');
      await user.click(within(dialog).getByRole('button', { name: 'Choose folder…' }));
      expect(await within(dialog).findByRole('note')).toHaveTextContent('60 to 100 MB');
      await user.click(within(dialog).getByRole('button', { name: 'Create library' }));
      expect(await within(dialog).findByRole('alert')).toHaveTextContent(
        'Disk is write-protected.',
      );
      expect(within(dialog).getByRole('button', { name: 'Create library' })).toBeEnabled();
      await expectNoA11yViolations(document.body);
    });

    it('cannot be dismissed with Escape', async () => {
      const user = userEvent.setup();
      render(<LibraryView />);
      await screen.findByRole('dialog');
      await user.keyboard('{Escape}');
      expect(screen.getByRole('dialog')).toBeInTheDocument();
    });
  });

  describe('rolls', () => {
    it('shows the frames of the chosen roll, or all of them', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      expect(screen.getByRole('button', { name: 'All frames' })).toHaveAttribute(
        'aria-current',
        'true',
      );

      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(2));
      expect(screen.getByRole('button', { name: /Winter/ })).toHaveAttribute(
        'aria-current',
        'true',
      );
      expect(ipc.frameList).toHaveBeenLastCalledWith({
        roll_id: 'winter',
        flag: null,
        page: 0,
        page_size: 200,
      });

      await user.click(screen.getByRole('button', { name: 'All frames' }));
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(5));
    });

    it('creates a roll with its film, camera, ISO and dates, and selects it', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: 'New roll' }));
      const dialog = await screen.findByRole('dialog', { name: 'New roll' });

      await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), '  Autumn walk ');
      await user.type(within(dialog).getByRole('combobox', { name: 'Film' }), 'Ektar 100');
      await user.type(within(dialog).getByRole('combobox', { name: 'Camera' }), 'Nikon F3');
      // 35 mm until another format is chosen.
      expect(within(dialog).getByRole('combobox', { name: 'Film format' })).toHaveValue('35mm');
      await user.selectOptions(
        within(dialog).getByRole('combobox', { name: 'Film format' }),
        '645 (6 × 4.5 cm)',
      );
      // Colour negative until another film type is chosen.
      expect(within(dialog).getByRole('combobox', { name: 'Film type' })).toHaveValue(
        'color_negative',
      );
      await user.selectOptions(
        within(dialog).getByRole('combobox', { name: 'Film type' }),
        'Black and white (chromogenic, C-41)',
      );
      await user.type(within(dialog).getByRole('textbox', { name: 'Box ISO' }), '100');
      await user.type(within(dialog).getByRole('textbox', { name: 'Shot at ISO' }), '200');
      await user.type(within(dialog).getByRole('textbox', { name: 'Shot from' }), '2026-09');
      await user.type(within(dialog).getByRole('textbox', { name: 'Shot to' }), '2026-09-14');
      await user.type(within(dialog).getByRole('textbox', { name: 'Notes' }), 'pushed one stop');
      await user.click(within(dialog).getByRole('button', { name: 'Save' }));

      await waitFor(() => expect(ipc.rollCreate).toHaveBeenCalledTimes(1));
      expect(ipc.rollCreate).toHaveBeenCalledWith({
        name: 'Autumn walk',
        film_stock: 'Ektar 100',
        camera: 'Nikon F3',
        format: '645',
        film_type: 'bw_chromogenic',
        iso_box: 100,
        iso_shot: 200,
        shot_from: '2026-09',
        shot_to: '2026-09-14',
        notes: 'pushed one stop',
      });
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
      expect(screen.getByRole('button', { name: /Autumn walk/ })).toHaveAttribute(
        'aria-current',
        'true',
      );
    });

    it('needs a name, accepts only whole-number ISO, and shows what the backend refuses', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: 'New roll' }));
      const dialog = await screen.findByRole('dialog');

      await user.type(within(dialog).getByRole('textbox', { name: 'Box ISO' }), '4OO');
      await user.click(within(dialog).getByRole('button', { name: 'Save' }));
      expect(within(dialog).getByRole('textbox', { name: 'Name' })).toHaveAccessibleDescription(
        'Give the roll a name.',
      );
      expect(within(dialog).getByRole('textbox', { name: 'Box ISO' })).toHaveAccessibleDescription(
        'ISO must be a whole number above 0.',
      );
      expect(ipc.rollCreate).not.toHaveBeenCalled();
      await expectNoA11yViolations(document.body);

      await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), 'X');
      await user.clear(within(dialog).getByRole('textbox', { name: 'Box ISO' }));
      await user.type(within(dialog).getByRole('textbox', { name: 'Shot from' }), '2026-13');
      ipc.rollCreate.mockRejectedValueOnce(
        new Error('Dates are written as 2026, 2026-07 or 2026-07-14.'),
      );
      await user.click(within(dialog).getByRole('button', { name: 'Save' }));
      expect(await within(dialog).findByRole('alert')).toHaveTextContent('Dates are written as');
      expect(screen.getByRole('dialog')).toBeInTheDocument();
      await expectNoA11yViolations(document.body);
    });

    it('suggests the film and camera of earlier rolls', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: 'New roll' }));
      const dialog = await screen.findByRole('dialog');
      const options = (name: string) => {
        const input = within(dialog).getByRole('combobox', { name });
        const list = document.getElementById(input.getAttribute('list') ?? '');
        return [...(list?.querySelectorAll('option') ?? [])].map((o) => o.getAttribute('value'));
      };
      expect(options('Film')).toEqual(['HP5', 'Portra 400']);
      expect(options('Camera')).toEqual(['Leica M6', 'Nikon F3']);
    });

    it('edits the selected roll, starting from its values', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await user.click(screen.getByRole('button', { name: 'Edit roll' }));
      const dialog = await screen.findByRole('dialog', { name: 'Edit roll' });
      expect(within(dialog).getByRole('textbox', { name: 'Name' })).toHaveValue('Summer');
      expect(within(dialog).getByRole('combobox', { name: 'Film' })).toHaveValue('Portra 400');

      await user.clear(within(dialog).getByRole('textbox', { name: 'Name' }));
      await user.type(within(dialog).getByRole('textbox', { name: 'Name' }), 'Summer 2026');
      await user.click(within(dialog).getByRole('button', { name: 'Save' }));
      await waitFor(() => expect(ipc.rollUpdate).toHaveBeenCalledTimes(1));
      expect(ipc.rollUpdate.mock.calls[0]?.[0]).toBe('summer');
      expect(ipc.rollUpdate.mock.calls[0]?.[1]).toMatchObject({
        name: 'Summer 2026',
        film_stock: 'Portra 400',
        camera: 'Nikon F3',
      });
      expect(await screen.findByRole('button', { name: /Summer 2026/ })).toBeInTheDocument();
    });

    it('shows the film type of the selected roll and sends the changed one on update', async () => {
      const user = userEvent.setup();
      const { summer } = openLibrary();
      state.rolls = [{ ...summer, film_type: 'bw_silver' }, ...state.rolls.slice(1)];
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      expect(screen.queryByText(/^Film type:/)).not.toBeInTheDocument();
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      expect(screen.getByText('Film type: Black and white (silver)')).toBeInTheDocument();

      await user.click(screen.getByRole('button', { name: 'Edit roll' }));
      const dialog = await screen.findByRole('dialog', { name: 'Edit roll' });
      const select = within(dialog).getByRole('combobox', { name: 'Film type' });
      expect(select).toHaveValue('bw_silver');
      await user.selectOptions(select, 'Colour negative');
      await user.click(within(dialog).getByRole('button', { name: 'Save' }));
      await waitFor(() => expect(ipc.rollUpdate).toHaveBeenCalledTimes(1));
      expect(ipc.rollUpdate.mock.calls[0]?.[1]).toMatchObject({ film_type: 'color_negative' });
      expect(await screen.findByText('Film type: Colour negative')).toBeInTheDocument();
    });

    it('asks before deleting a roll and says how many frames go with it', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await user.click(screen.getByRole('button', { name: 'Delete roll' }));

      const dialog = await screen.findByRole('alertdialog', { name: 'Delete this roll?' });
      expect(await within(dialog).findByText(/“Summer” and its 3 frames/)).toBeInTheDocument();
      // Cancelling changes nothing.
      await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
      expect(ipc.rollDelete).not.toHaveBeenCalled();

      await user.click(screen.getByRole('button', { name: 'Delete roll' }));
      const again = await screen.findByRole('alertdialog');
      await user.click(await within(again).findByRole('button', { name: 'Delete roll' }));
      await waitFor(() => expect(ipc.rollDelete).toHaveBeenCalledWith('summer'));
      expect(await screen.findByText('Roll deleted.')).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: /Summer/ })).not.toBeInTheDocument();
      expect(screen.getByRole('button', { name: 'All frames' })).toHaveAttribute(
        'aria-current',
        'true',
      );
    });

    it('names the files that could not be removed after a delete', async () => {
      const user = userEvent.setup();
      openLibrary();
      ipc.rollDelete.mockResolvedValueOnce({ frames_deleted: 3, files_left: ['a/scan.tif'] });
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await user.click(screen.getByRole('button', { name: 'Delete roll' }));
      const dialog = await screen.findByRole('alertdialog');
      await user.click(await within(dialog).findByRole('button', { name: 'Delete roll' }));
      expect(
        await screen.findByText(/1 file could not be removed: a\/scan\.tif/),
      ).toBeInTheDocument();
      await expectNoA11yViolations(document.body);
    });
  });

  describe('the flat field', () => {
    it('is set from three picked files, shown, and removed again', async () => {
      const user = userEvent.setup();
      openLibrary();
      state.pickedCamera = ['/f/r.NEF', '/f/g.NEF', '/f/b.NEF'];
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(screen.getByText('No flat field.')).toBeInTheDocument();
      expect(screen.queryByRole('button', { name: 'Remove flat field' })).not.toBeInTheDocument();

      await user.click(screen.getByRole('button', { name: 'Set flat field…' }));
      await waitFor(() =>
        expect(ipc.flatFieldImport).toHaveBeenCalledWith('winter', [
          '/f/r.NEF',
          '/f/g.NEF',
          '/f/b.NEF',
        ]),
      );
      expect(await screen.findByText(/^Flat field set/)).toBeInTheDocument();

      await user.click(screen.getByRole('button', { name: 'Remove flat field' }));
      expect(await screen.findByText('No flat field.')).toBeInTheDocument();
      expect(ipc.flatFieldClear).toHaveBeenCalledWith('winter');
    });

    it('shows the aperture the flat field was shot at when it is known, and plain "set" when not', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary();
      state.rolls = state.rolls.map((r) =>
        r.id === winter.id
          ? { ...r, has_flat_field: true, flat_field_f_number: { num: 8, den: 1 } }
          : r,
      );
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(await screen.findByText(/^Flat field set, shot at f\/8:/)).toBeInTheDocument();

      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, flat_field_f_number: null } : r,
      );
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await act(async () => {
        await useLibraryStore.getState().reloadRolls();
      });
      expect(await screen.findByText(/^Flat field set: /)).toBeInTheDocument();
    });

    it('does nothing when the picker is cancelled, and says why when it fails', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      state.pickedCamera = [];
      await user.click(screen.getByRole('button', { name: 'Set flat field…' }));
      expect(ipc.flatFieldImport).not.toHaveBeenCalled();

      state.pickedCamera = ['/f/a.NEF'];
      ipc.flatFieldImport.mockRejectedValueOnce(new Error('Three files are needed.'));
      await user.click(screen.getByRole('button', { name: 'Set flat field…' }));
      expect(
        await screen.findByText('The flat field could not be changed: Three files are needed.'),
      ).toBeInTheDocument();
    });
  });

  describe('the flat field rebuild', () => {
    it('is offered only for a roll with a flat field and builds it again from its kept files', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(screen.queryByRole('button', { name: 'Rebuild flat field' })).not.toBeInTheDocument();

      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, has_flat_field: true, flat_field_f_number: null } : r,
      );
      await act(async () => {
        await useLibraryStore.getState().reloadRolls();
      });
      const button = await screen.findByRole('button', { name: 'Rebuild flat field' });
      expect(button).toHaveAttribute('title', expect.stringMatching(/again from the three files/));
      await user.click(button);
      await waitFor(() => expect(ipc.flatFieldRebuild).toHaveBeenCalledWith('winter'));
      expect(await screen.findByText(/^Flat field set/)).toBeInTheDocument();
      expect(screen.queryByText(/The flat field could not be changed/)).not.toBeInTheDocument();
    });

    it('says why when the flat field cannot be built again', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary();
      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, has_flat_field: true, flat_field_f_number: null } : r,
      );
      state.flatFieldRebuildFail =
        'This flat field was made from files that were not kept, so it cannot be built again.';
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(await screen.findByRole('button', { name: 'Rebuild flat field' }));
      expect(
        await screen.findByText(
          'The flat field could not be changed: This flat field was made from files that were not kept, so it cannot be built again.',
        ),
      ).toBeInTheDocument();
    });

    it('is disabled in a read-only library', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary({ read_only: true });
      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, has_flat_field: true, flat_field_f_number: null } : r,
      );
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(await screen.findByRole('button', { name: 'Rebuild flat field' })).toBeDisabled();
    });
  });

  describe("using another roll's flat field", () => {
    const summary = (id: string, name: string, created_at: string, f: number | null) => ({
      roll_id: id,
      roll_name: name,
      created_at,
      exposure: {
        exposure_time: null,
        iso: null,
        f_number: f === null ? null : { num: f, den: 1 },
      },
    });

    async function openDialog(user: ReturnType<typeof userEvent.setup>) {
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(screen.getByRole('button', { name: "Use another roll's flat field…" }));
      return screen.findByRole('dialog', { name: "Use another roll's flat field" });
    }

    it('lists the other rolls newest first with their aperture, and copies the chosen one', async () => {
      const user = userEvent.setup();
      openLibrary();
      state.rolls = [...state.rolls, makeRoll({ id: 'autumn', name: 'Autumn' })];
      state.flatFields = [
        summary('autumn', 'Autumn', '2025-01-15T10:00:00Z', 8),
        summary('winter', 'Winter', '2024-06-01T10:00:00Z', 4),
        summary('summer', 'Summer', '2024-03-02T10:00:00Z', null),
      ];
      const dialog = await openDialog(user);
      const radios = await within(dialog).findAllByRole('radio');
      expect(radios.map((r) => r.closest('label')?.textContent)).toEqual([
        expect.stringMatching(/^Autumn, .*2025.*, f\/8$/),
        expect.stringMatching(/^Summer, .*2024.*, aperture unknown$/),
      ]);
      expect(within(dialog).queryByRole('note')).not.toBeInTheDocument();
      const copy = within(dialog).getByRole('button', { name: 'Copy' });
      expect(copy).toBeDisabled();
      await expectNoA11yViolations(dialog);

      await user.click(radios[0] as HTMLElement);
      expect(copy).toBeEnabled();
      await user.click(copy);
      await waitFor(() => expect(ipc.flatFieldCopy).toHaveBeenCalledWith('autumn', 'winter'));
      expect(await screen.findByText(/^Flat field set, shot at f\/8:/)).toBeInTheDocument();
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
    });

    it('says that copying replaces the flat field the roll has', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary();
      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, has_flat_field: true } : r,
      );
      state.flatFields = [summary('summer', 'Summer', '2024-03-02T10:00:00Z', 8)];
      const dialog = await openDialog(user);
      expect(await within(dialog).findByRole('note')).toHaveTextContent(
        'Winter already has a flat field. Copying replaces it.',
      );
    });

    it('says so when no other roll has a flat field, and can be cancelled', async () => {
      const user = userEvent.setup();
      openLibrary();
      state.flatFields = [summary('winter', 'Winter', '2024-06-01T10:00:00Z', 4)];
      const dialog = await openDialog(user);
      expect(
        await within(dialog).findByText('No other roll has a flat field.'),
      ).toBeInTheDocument();
      expect(within(dialog).queryByRole('radio')).not.toBeInTheDocument();
      expect(within(dialog).getByRole('button', { name: 'Copy' })).toBeDisabled();
      await expectNoA11yViolations(dialog);
      await user.click(within(dialog).getByRole('button', { name: 'Cancel' }));
      await waitFor(() => expect(screen.queryByRole('dialog')).not.toBeInTheDocument());
      expect(ipc.flatFieldCopy).not.toHaveBeenCalled();
    });

    it('shows the failure of a copy as the flat field notice', async () => {
      const user = userEvent.setup();
      openLibrary();
      state.flatFields = [summary('summer', 'Summer', '2024-03-02T10:00:00Z', 8)];
      state.flatFieldCopyFail = "This flat field is not the size of the roll's frames.";
      const dialog = await openDialog(user);
      await user.click(await within(dialog).findByRole('radio'));
      await user.click(within(dialog).getByRole('button', { name: 'Copy' }));
      expect(
        await screen.findByText(
          "The flat field could not be changed: This flat field is not the size of the roll's frames.",
        ),
      ).toBeInTheDocument();
    });

    it('says why the list could not be had', async () => {
      const user = userEvent.setup();
      openLibrary();
      ipc.flatFieldList.mockRejectedValueOnce(new Error('The catalog is busy.'));
      const dialog = await openDialog(user);
      expect(await within(dialog).findByRole('alert')).toHaveTextContent(
        'The flat fields could not be listed: The catalog is busy.',
      );
    });

    it('is disabled for a read-only library', async () => {
      const user = userEvent.setup();
      openLibrary({ read_only: true });
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(screen.getByRole('button', { name: "Use another roll's flat field…" })).toBeDisabled();
    });
  });

  describe('importing', () => {
    it('imports the picked scans into the roll and follows the job to its result', async () => {
      const user = userEvent.setup();
      openLibrary();
      ipc.pickTiffFiles.mockResolvedValueOnce(['/scans/a.tif', '/scans/b.tif', '/scans/notes.txt']);
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(screen.getByRole('button', { name: 'Import TIFF files…' }));

      await waitFor(() =>
        expect(ipc.importFiles).toHaveBeenCalledWith(
          ['/scans/a.tif', '/scans/b.tif', '/scans/notes.txt'],
          'winter',
          'TiffScan',
        ),
      );
      const jobs = await screen.findByRole('list', { name: 'Background jobs' });
      expect(within(jobs).getByText('Import into Winter')).toBeInTheDocument();

      act(() =>
        listeners.progress.forEach((cb) => cb({ id: 'job-1', stage: 'importing', fraction: 0.5 })),
      );
      expect(within(jobs).getByRole('progressbar', { name: 'Import into Winter' })).toHaveAttribute(
        'value',
        '50',
      );

      act(() =>
        listeners.done.forEach((cb) =>
          cb({
            id: 'job-1',
            result: {
              kind: 'Imported',
              frames: ['x', 'y'],
              frame_ms: [900, 950],
              warnings: [],
              skipped: [{ path: '/scans/notes.txt', reason: 'NotTiff', details: null }],
              base_is_guess: true,
              base_replaced: false,
              rebalanced: [],
            },
          }),
        ),
      );
      expect(within(jobs).getByText('Done')).toBeInTheDocument();
      expect(within(jobs).getByText('2 frames imported, 1 file skipped')).toBeInTheDocument();
      await user.click(within(jobs).getByText('Skipped files'));
      await expectNoA11yViolations(document.body);
      expect(within(jobs).getByText('/scans/notes.txt: not a TIFF file')).toBeInTheDocument();
      // The roll's base is a guess, and the result says where to pick it.
      expect(within(jobs).getByText(/film base of this roll is a guess/)).toBeInTheDocument();

      await user.click(within(jobs).getByRole('button', { name: 'Dismiss' }));
      expect(screen.queryByRole('list', { name: 'Background jobs' })).not.toBeInTheDocument();
    });

    it('shows how the selected roll’s film base was set', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      expect(screen.queryByText(/The roll’s film base/)).not.toBeInTheDocument();
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      expect(screen.getByText('The roll’s film base: not set yet.')).toBeInTheDocument();
      await act(async () => {
        await ipc.rollSetFilmBase(
          state.rolls.find((r) => r.name === 'Winter')?.id ?? '',
          [0.8, 0.5, 0.3],
        );
        await useLibraryStore.getState().reloadRolls();
      });
      expect(screen.getByText('The roll’s film base: picked by hand.')).toBeInTheDocument();
    });

    it('does nothing when the file picker is cancelled', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(screen.getByRole('button', { name: 'Import TIFF files…' }));
      expect(ipc.pickTiffFiles).toHaveBeenCalled();
      expect(ipc.importFiles).not.toHaveBeenCalled();
    });

    it('keeps a job that reported before it was registered, and can cancel a running one', async () => {
      const user = userEvent.setup();
      openLibrary();
      ipc.pickTiffFiles.mockResolvedValueOnce(['/scans/a.tif']);
      ipc.importFiles.mockImplementationOnce(async () => {
        // The job finishes before the command has even returned its id.
        listeners.done.forEach((cb) =>
          cb({
            id: 'fast',
            result: {
              kind: 'Imported',
              frames: ['x'],
              frame_ms: [10],
              skipped: [],
              warnings: [],
              base_is_guess: false,
              base_replaced: true,
              rebalanced: [],
            },
          }),
        );
        return 'fast';
      });
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(screen.getByRole('button', { name: 'Import TIFF files…' }));
      const jobs = await screen.findByRole('list', { name: 'Background jobs' });
      expect(within(jobs).getByText('1 frame imported')).toBeInTheDocument();
      expect(within(jobs).getByText(/replaces the guess/)).toBeInTheDocument();
      expect(within(jobs).queryByText(/is a guess/)).not.toBeInTheDocument();

      act(() => useLibraryStore.getState().dismissJob('fast'));
      act(() =>
        useLibraryStore.getState().addJob({
          id: 'slow',
          kind: 'import',
          rollName: 'Winter',
          fraction: 0.2,
          state: 'running',
        }),
      );
      await user.click(await screen.findByRole('button', { name: 'Cancel' }));
      expect(ipc.jobCancel).toHaveBeenCalledWith('slow');
      act(() =>
        listeners.error.forEach((cb) =>
          cb({ id: 'slow', error: { code: 'Cancelled', message: 'The job was cancelled.' } }),
        ),
      );
      expect(await screen.findByText('Cancelled')).toBeInTheDocument();
    });

    it('shows a failed job with the backend message, and a start failure as a notice', async () => {
      const user = userEvent.setup();
      openLibrary();
      ipc.pickTiffFiles.mockResolvedValue(['/scans/a.tif']);
      ipc.importFiles.mockRejectedValueOnce(new Error('The roll does not exist.'));
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await user.click(screen.getByRole('button', { name: 'Import TIFF files…' }));
      expect(
        await screen.findByText('The import could not start: The roll does not exist.'),
      ).toBeInTheDocument();
      await expectNoA11yViolations(document.body);
      await user.click(screen.getByRole('button', { name: 'Dismiss' }));
      expect(screen.queryByText(/could not start/)).not.toBeInTheDocument();

      act(() =>
        useLibraryStore.getState().addJob({
          id: 'bad',
          kind: 'import',
          rollName: 'Winter',
          fraction: 0.3,
          state: 'running',
        }),
      );
      act(() =>
        listeners.error.forEach((cb) =>
          cb({ id: 'bad', error: { code: 'Io', message: 'The disk is full.' } }),
        ),
      );
      expect(await screen.findByText('Failed')).toBeInTheDocument();
      expect(screen.getByText('The disk is full.')).toBeInTheDocument();
      await expectNoA11yViolations(document.body);
    });
  });

  describe('opening a frame in Develop', () => {
    beforeEach(() => useUiStore.setState({ view: 'library', developFrame: null }));

    it('opens the frame that is double-clicked, with its place in the list', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      const cells = await screen.findAllByRole('gridcell');
      await user.dblClick(cells[2] as HTMLElement);
      expect(useUiStore.getState().view).toBe('develop');
      expect(useUiStore.getState().developFrame).toEqual({ id: 'summer-f00003', index: 2 });
    });

    it('opens the focused frame with Enter', async () => {
      const user = userEvent.setup();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      screen.getByRole('grid').focus();
      await user.keyboard('{ArrowRight}{Enter}');
      expect(useUiStore.getState().developFrame).toEqual({ id: 'summer-f00002', index: 1 });
      expect(useUiStore.getState().view).toBe('develop');
    });

    it('keeps the library, the roll and the search when you come back from Develop', async () => {
      const user = userEvent.setup();
      openLibrary();
      const { unmount } = render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(2));
      unmount();
      ipc.libraryInfo.mockClear();

      // Coming back: the same library, still open, with the roll that was chosen.
      render(<LibraryView />);
      expect(await screen.findAllByRole('gridcell')).toHaveLength(2);
      expect(ipc.libraryInfo).not.toHaveBeenCalled();
      expect(screen.getByRole('button', { name: /Winter/ })).toHaveAttribute(
        'aria-current',
        'true',
      );
    });
  });

  describe('live updates', () => {
    it('reloads the frames and rolls once after a burst of library changes', async () => {
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      ipc.frameList.mockClear();
      ipc.rollList.mockClear();
      vi.useFakeTimers({ shouldAdvanceTime: true });

      state.frames = [...state.frames, ...makeFrames('winter', 3, 'late')].map((f, i) => ({
        ...f,
        index_in_roll: f.index_in_roll,
        id: f.id + (i > 4 ? '-new' : ''),
      }));
      act(() => {
        for (let i = 0; i < 5; i += 1) listeners.changed.forEach((cb) => cb('winter', []));
      });
      expect(ipc.frameList).not.toHaveBeenCalled();
      await act(async () => {
        await vi.advanceTimersByTimeAsync(RELOAD_DELAY_MS + 10);
      });
      await waitFor(() => expect(ipc.frameList).toHaveBeenCalledTimes(1));
      expect(ipc.rollList).toHaveBeenCalledTimes(1);
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(8));
    });

    it('loads the pictures again for frames whose thumbnails were regenerated, and only those', async () => {
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      const picture = (n: number) => {
        const cell = [...document.querySelectorAll('[role="gridcell"]')][n];
        return cell?.querySelector('img')?.getAttribute('src');
      };
      await waitFor(() => expect(picture(0)).toMatch(/^blob:/));
      await waitFor(() => expect(picture(1)).toMatch(/^blob:/));
      const first = picture(0);
      const second = picture(1);
      ipc.frameThumbnail.mockClear();

      act(() => {
        listeners.changed.forEach((cb) => cb(null, ['summer-f00001']));
      });
      await waitFor(() => expect(ipc.frameThumbnail).toHaveBeenCalledWith('summer-f00001'));
      await waitFor(() => expect(picture(0)).not.toBe(first));
      expect(picture(0)).toMatch(/^blob:/);
      expect(picture(1)).toBe(second);
      // The quiet-period reload of the grid follows, and asks for no other picture.
      await new Promise((resolve) => setTimeout(resolve, RELOAD_DELAY_MS + 100));
      expect(ipc.frameThumbnail).toHaveBeenCalledTimes(1);
    });

    it('stops listening when it is closed', async () => {
      openLibrary();
      const { unmount } = render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      expect(listeners.changed).toHaveLength(1);
      unmount();
      await waitFor(() => expect(listeners.changed).toHaveLength(0));
      expect(listeners.progress).toHaveLength(0);
    });
  });

  describe('a library from a newer version', () => {
    it('can be browsed, says so, and cannot be changed', async () => {
      openLibrary({ read_only: true });
      render(<LibraryView />);
      expect(await screen.findByText(/made by a newer version/)).toBeInTheDocument();
      expect(await screen.findAllByRole('gridcell')).toHaveLength(5);
      expect(screen.getByRole('button', { name: 'New roll' })).toBeDisabled();
      const user = userEvent.setup();
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      for (const name of ['Edit roll', 'Delete roll', 'Import TIFF files…']) {
        expect(screen.getByRole('button', { name })).toBeDisabled();
      }
      await expectNoA11yViolations(document.body);
    });
  });

  describe('accessibility', () => {
    it('has no violations with a library open and a roll chosen', async () => {
      const user = userEvent.setup();
      openLibrary();
      const { container } = render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(3));
      await expectNoA11yViolations(container);
    });

    it('has no violations with a flat field set, its rebuild button included', async () => {
      const user = userEvent.setup();
      const { winter } = openLibrary();
      state.rolls = state.rolls.map((r) =>
        r.id === winter.id ? { ...r, has_flat_field: true, flat_field_f_number: null } : r,
      );
      const { container } = render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: /Winter/ }));
      await screen.findByRole('button', { name: 'Rebuild flat field' });
      await expectNoA11yViolations(container);
    });

    it('has no violations in the first-run dialog, the roll editor or the delete confirmation', async () => {
      const user = userEvent.setup();
      const first = render(<LibraryView />);
      const firstRun = await screen.findByRole('dialog');
      await expectNoA11yViolations(firstRun);
      first.unmount();

      resetLibraryStore();
      openLibrary();
      render(<LibraryView />);
      await screen.findAllByRole('gridcell');
      await user.click(screen.getByRole('button', { name: 'New roll' }));
      await expectNoA11yViolations(await screen.findByRole('dialog'));
      await user.click(screen.getByRole('button', { name: 'Cancel' }));
      await user.click(screen.getByRole('button', { name: /Summer/ }));
      await user.click(screen.getByRole('button', { name: 'Delete roll' }));
      await expectNoA11yViolations(await screen.findByRole('alertdialog'));
    });
  });
});
