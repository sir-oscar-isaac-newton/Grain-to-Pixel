import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { beforeEach, describe, expect, it, vi } from 'vitest';
import { expectNoA11yViolations } from './test-support';
import { App } from './App';
import { useUiStore } from './app/store';

const crashNotesTake = vi.fn();
const updateCheck = vi.fn();
vi.mock('./features/library/LibraryView', async () => {
  const { createElement } = await import('react');
  return {
    LibraryView: () => createElement('h2', { tabIndex: -1, 'data-view-heading': true }, 'Library'),
  };
});

vi.mock('./features/import/ImportView', async () => {
  const { createElement } = await import('react');
  return { ImportView: () => createElement('h2', null, 'Import') };
});

vi.mock('./features/settings/SettingsView', async () => {
  const { createElement } = await import('react');
  return { SettingsView: () => createElement('h2', null, 'Settings') };
});

vi.mock('./shared/ipc', () => ({
  libraryInfo: () => Promise.resolve({ app_version: '1.2.3', library: null }),
  crashNotesTake: () => crashNotesTake(),
  updateCheck: () => updateCheck(),
  updateInstall: () => Promise.resolve(),
  updateRestart: () => Promise.resolve(),
  onLibraryChanged: () => Promise.resolve(() => {}),
  onJobProgress: () => Promise.resolve(() => {}),
  onJobDone: () => Promise.resolve(() => {}),
  onJobError: () => Promise.resolve(() => {}),
}));

describe('App shell', () => {
  beforeEach(() => {
    useUiStore.setState({ view: 'library', developFrame: null });
    crashNotesTake.mockReset();
    crashNotesTake.mockResolvedValue([]);
    updateCheck.mockReset();
    updateCheck.mockResolvedValue({ status: 'up_to_date' });
  });

  it('tells the user when the previous run crashed, and the notice can be dismissed', async () => {
    crashNotesTake.mockResolvedValue([{ file: 'crash-1-2.txt' }]);
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole('status')).toHaveTextContent('closed unexpectedly');
    await expectNoA11yViolations(document.body);
    await user.click(screen.getByRole('button', { name: 'Dismiss' }));
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('keeps focus on the page when the crash notice is dismissed', async () => {
    crashNotesTake.mockResolvedValue([{ file: 'crash-1-2.txt' }]);
    const user = userEvent.setup();
    render(<App />);
    await user.click(await screen.findByRole('button', { name: 'Dismiss' }));
    await waitFor(() =>
      expect(screen.getByRole('heading', { level: 2, name: 'Library' })).toHaveFocus(),
    );
  });

  it('shows no crash notice when the previous run was clean', async () => {
    render(<App />);
    await screen.findByText('Version 1.2.3');
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('offers an update that was found at launch, and Later puts it away', async () => {
    updateCheck.mockResolvedValue({
      status: 'available',
      version: '0.2.0',
      current_version: '0.1.0',
      notes: null,
    });
    const user = userEvent.setup();
    render(<App />);
    expect(await screen.findByRole('status')).toHaveTextContent('Version 0.2.0 is available');
    await user.click(screen.getByRole('button', { name: 'Later' }));
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('starts without a word when the update check fails', async () => {
    updateCheck.mockRejectedValue(new Error('offline'));
    render(<App />);
    await screen.findByText('Version 1.2.3');
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    expect(screen.queryByRole('alert')).not.toBeInTheDocument();
  });

  it('starts on the Library view and shows the backend version', async () => {
    render(<App />);
    expect(screen.getByRole('heading', { level: 2, name: 'Library' })).toBeInTheDocument();
    expect(await screen.findByText('Version 1.2.3')).toBeInTheDocument();
  });

  it('switches between Library, Develop, Import and Settings', async () => {
    const user = userEvent.setup();
    render(<App />);

    await user.click(screen.getByRole('button', { name: 'Develop' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Develop' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Develop' })).toHaveAttribute('aria-current', 'page');
    // No frame was chosen: the view says how to open one.
    expect(screen.getByText(/double-click it, or select it and press Enter/)).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Import' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Import' })).toBeInTheDocument();

    await user.click(screen.getByRole('button', { name: 'Settings' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Settings' })).toBeInTheDocument();
    expect(screen.getByRole('button', { name: 'Settings' })).toHaveAttribute(
      'aria-current',
      'page',
    );

    await user.click(screen.getByRole('button', { name: 'Library' }));
    expect(screen.getByRole('heading', { level: 2, name: 'Library' })).toBeInTheDocument();
  });
});
