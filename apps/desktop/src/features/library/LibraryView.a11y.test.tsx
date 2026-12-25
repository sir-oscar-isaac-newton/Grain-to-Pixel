// Q-04: focus, names and announced messages in the Library.
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useAnnouncements } from '../../shared/announce/announce';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import { libraryDetails, makeFrames, makeRoll, resetFake, state } from './fake-ipc';
import { resetLibraryStore, useLibraryStore } from './library-store';
import { LibraryView } from './LibraryView';
import { resetThumbnails } from './thumbnails';

vi.mock('../../shared/ipc', async () => (await import('./fake-ipc')).ipc);

function openLibrary(frames = 3, over = {}) {
  state.details = libraryDetails(over);
  state.rolls = [
    makeRoll({ id: 'summer', name: 'Summer' }),
    makeRoll({ id: 'winter', name: 'Winter' }),
  ];
  state.frames = makeFrames('summer', frames);
}

async function show(frames = 3, over = {}) {
  const user = userEvent.setup();
  openLibrary(frames, over);
  render(<LibraryView />);
  await screen.findAllByRole('gridcell');
  return user;
}

const button = (name: string | RegExp) => screen.getByRole('button', { name });
const grid = () => screen.getByRole('grid');
const select = (...ids: string[]) => act(() => useLibraryStore.getState().setSelected(ids));
const said = () => useAnnouncements.getState().messages.map((m) => m.text);
const closed = () =>
  waitFor(() => {
    expect(screen.queryByRole('dialog')).not.toBeInTheDocument();
    expect(screen.queryByRole('alertdialog')).not.toBeInTheDocument();
  });

describe('Library accessibility (Q-04)', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    restoreLayout = mockLayout(900, 600);
  });
  afterEach(() => restoreLayout());

  describe('focus goes back where a dialog was opened from', () => {
    async function openAndEscape(user: ReturnType<typeof userEvent.setup>, opener: string) {
      await user.click(button(opener));
      await waitFor(() =>
        expect(document.querySelector('[role$="dialog"]')).toContainElement(
          document.activeElement as HTMLElement,
        ),
      );
      await user.keyboard('{Escape}');
      await closed();
      await waitFor(() => expect(button(opener)).toHaveFocus());
    }

    it.each(['New roll'])('%s', async (opener) => {
      await openAndEscape(await show(), opener);
    });

    it.each(['Export…', 'Apply settings…', 'Apply preset…', 'Delete'])('%s', async (opener) => {
      const user = await show();
      select('summer-f00001');
      await openAndEscape(user, opener);
    });

    it.each(['Edit roll', 'Delete roll', "Use another roll's flat field…"])(
      '%s',
      async (opener) => {
        const user = await show();
        await user.click(button(/^Summer/));
        await openAndEscape(user, opener);
      },
    );

    it('goes to the grid when deleting the frames took the button away', async () => {
      const user = await show();
      select('summer-f00001');
      await user.click(button('Delete'));
      await user.click(screen.getByRole('button', { name: 'Delete frames' }));
      await closed();
      await waitFor(() => expect(grid()).toHaveFocus());
    });

    it('goes to the chosen roll when the roll is deleted', async () => {
      const user = await show();
      await user.click(button(/^Summer/));
      await user.click(button('Delete roll'));
      const dialog = await screen.findByRole('alertdialog');
      await user.click(within(dialog).getByRole('button', { name: 'Delete roll' }));
      await closed();
      await waitFor(() => expect(document.activeElement).toHaveAttribute('aria-current', 'true'));
    });

    it('goes to the view after the first run', async () => {
      const user = userEvent.setup();
      render(<LibraryView />);
      const dialog = await screen.findByRole('dialog', { name: 'Set up your library' });
      await user.click(within(dialog).getByRole('button', { name: 'Choose folder…' }));
      await within(dialog).findByText('54.9 GB');
      await user.type(within(dialog).getByRole('textbox', { name: 'Library name' }), 'Film');
      await user.click(within(dialog).getByRole('button', { name: 'Create library' }));
      await closed();
      await waitFor(() =>
        expect(screen.getByRole('heading', { level: 2, name: 'Library' })).toHaveFocus(),
      );
    });
  });

  describe('the roll form', () => {
    async function newRoll() {
      const user = await show();
      await user.click(button('New roll'));
      const dialog = within(await screen.findByRole('dialog'));
      return { user, dialog, name: dialog.getByRole('textbox', { name: 'Name' }) };
    }

    it('marks the name required', async () => {
      const { name } = await newRoll();
      expect(name).toHaveAttribute('aria-required', 'true');
    });

    it('goes to the first field that is wrong', async () => {
      const { user, dialog, name } = await newRoll();
      dialog.getByRole('textbox', { name: 'Notes' }).focus();
      await user.click(dialog.getByRole('button', { name: 'Save' }));
      expect(name).toHaveFocus();
    });
  });

  describe('search', () => {
    it('keeps focus in the search box after Clear, which turns unavailable', async () => {
      const user = await show();
      const search = screen.getByRole('searchbox', { name: 'Search frames' });
      await user.type(search, 'x');
      await user.click(button('Clear search'));
      expect(search).toHaveFocus();
    });

    it('ties the date hint to both date fields', async () => {
      const user = await show();
      await user.click(button(/^Filters/));
      for (const name of ['Shot from', 'Shot to']) {
        expect(screen.getByRole('textbox', { name })).toHaveAccessibleDescription(
          /a year, a month or a day/,
        );
      }
    });
  });

  describe('tags', () => {
    it('goes back to the tag field after Add, which turns unavailable', async () => {
      const user = await show();
      select('summer-f00001');
      const field = await screen.findByRole('combobox', { name: 'Tag the selected frames' });
      await user.type(field, 'harbour');
      await user.click(button('Add tag'));
      await waitFor(() => expect(field).toHaveFocus());
    });
  });

  it('ties a wrong export name template to its field', async () => {
    const user = await show();
    select('summer-f00001');
    await user.click(button('Export…'));
    const dialog = within(await screen.findByRole('dialog', { name: 'Export' }));
    const template = dialog.getByRole('textbox', { name: /^File name/ });
    await user.click(dialog.getByRole('button', { name: 'Choose folder…' }));
    await dialog.findByText('/films/Library');
    await user.clear(template);
    await user.type(template, 'a/b');
    await waitFor(() => expect(template).toHaveAttribute('aria-invalid', 'true'));
    expect(template).toHaveAccessibleDescription(/folder/i);
  });

  describe('messages', () => {
    it('reads out the read-only banner and each notice', async () => {
      await show(3, { read_only: true });
      expect(said()).toEqual([expect.stringMatching(/newer version/)]);
      act(() =>
        useLibraryStore
          .getState()
          .setNotice({ key: 'library.notice.framesDeleted', values: { count: 2 } }),
      );
      expect(said()).toContain('2 frames deleted.');
    });
  });

  describe('states without violations (axe)', () => {
    it('while the library is being opened', async () => {
      useLibraryStore.setState({ phase: 'loading' });
      render(<LibraryView />);
      expect(screen.getByRole('status')).toBeInTheDocument();
      await expectNoA11yViolations(document.body);
    });

    it('with a job list of imports and captures: running, finished with warnings, failed', async () => {
      await show();
      act(() => {
        const { addJob } = useLibraryStore.getState();
        addJob({ id: 'one', kind: 'capture', rollName: 'Summer', fraction: 0.4, state: 'running' });
        addJob({
          id: 'two',
          kind: 'capture',
          rollName: 'Winter',
          fraction: 1,
          state: 'error',
          message: 'The camera timed out.',
        });
        addJob({
          id: 'three',
          kind: 'import',
          rollName: 'Winter',
          fraction: 1,
          state: 'done',
          imported: 1,
          skipped: [{ path: '/scans/notes.txt', reason: 'NotTiff', details: null }],
          warnings: [{ frame_id: 'x', kind: { kind: 'high_temperature', temp_c: 71 } }],
          importedFrames: ['x'],
          baseIsGuess: true,
        });
      });
      await screen.findByRole('list', { name: 'Background jobs' });
      for (const summary of document.querySelectorAll('summary')) fireEvent.click(summary);
      await expectNoA11yViolations(document.body);
    });
  });

  describe('the grid', () => {
    const active = () =>
      document.getElementById(grid().getAttribute('aria-activedescendant') ?? 'none');
    it('keeps the focused frame in the page when it is scrolled far away', async () => {
      await show(400);
      const id = grid().getAttribute('aria-activedescendant');
      expect(active()).toBeInTheDocument();
      const scroller = grid().parentElement as HTMLElement;
      scroller.scrollTop = 300 * 172;
      fireEvent.scroll(scroller);
      await waitFor(() =>
        expect(screen.queryByRole('gridcell', { name: /Frame 12\b/ })).not.toBeInTheDocument(),
      );
      expect(grid().getAttribute('aria-activedescendant')).toBe(id);
      expect(active()).toBeInTheDocument();
    });

    it('keeps an active frame when the last one is deleted', async () => {
      const user = await show(3);
      grid().focus();
      await user.keyboard('{End}{Delete}');
      await user.click(await screen.findByRole('button', { name: 'Delete frames' }));
      await closed();
      await waitFor(() => expect(screen.getAllByRole('gridcell')).toHaveLength(2));
      await waitFor(() => expect(active()).toHaveAttribute('data-focused'));
    });
  });
});
