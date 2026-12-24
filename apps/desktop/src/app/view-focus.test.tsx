// Q-04: changing view leaves focus on the new view, not on the page.
import { render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { App } from '../App';
import {
  libraryDetails,
  makeFrames,
  makeRoll,
  resetFake,
  state,
} from '../features/library/fake-ipc';
import { resetLibraryStore } from '../features/library/library-store';
import { resetThumbnails } from '../features/library/thumbnails';
import { mockLayout } from '../test-support';
import { useUiStore } from './store';

vi.mock('../shared/ipc', async () => ({
  ...(await import('../features/library/fake-ipc')).ipc,
  crashNotesTake: () => Promise.resolve([]),
}));

const heading = (name: string) => screen.getByRole('heading', { level: 2, name });

describe('focus when the view changes (Q-04)', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    useUiStore.setState({ view: 'library', developFrame: null });
    restoreLayout = mockLayout(900, 600);
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => null);
  });
  afterEach(() => {
    restoreLayout();
    vi.restoreAllMocks();
  });

  it('goes to the view opened from the grid, and back with Escape', async () => {
    const user = userEvent.setup();
    state.details = libraryDetails();
    state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
    state.frames = makeFrames('summer', 3);
    render(<App />);
    await screen.findAllByRole('gridcell');
    screen.getByRole('grid').focus();
    await user.keyboard('{Enter}');
    await waitFor(() => expect(heading('Develop')).toHaveFocus());
    await user.keyboard('{Escape}');
    await waitFor(() => expect(heading('Library')).toHaveFocus());
  });
});
