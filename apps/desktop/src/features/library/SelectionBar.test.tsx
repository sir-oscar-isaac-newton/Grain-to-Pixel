// U-43: what a selection brings up sits under the grid, so that a click never moves the frames.
import { render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import { libraryDetails, makeFrames, makeRoll, resetFake, state } from './fake-ipc';
import css from './library.module.css?raw';
import { resetLibraryStore } from './library-store';
import { LibraryView } from './LibraryView';
import { resetThumbnails } from './thumbnails';

vi.mock('../../shared/ipc', async () => (await import('./fake-ipc')).ipc);

const HINT = 'Select a frame to see its tags and note.';
const tagGroup = () => screen.queryByRole('group', { name: 'Tags on the selected frames' });
const noteBox = () => screen.queryByRole('textbox', { name: 'Note for the selected frame' });

async function show() {
  const user = userEvent.setup();
  const view = render(<LibraryView />);
  const cells = await screen.findAllByRole('gridcell');
  const scroller = screen.getByRole('grid').parentElement as HTMLElement;
  const content = scroller.parentElement as HTMLElement;
  const above = () => {
    const children = [...content.children];
    return children.slice(0, children.indexOf(scroller));
  };
  const bar = () => scroller.nextElementSibling as HTMLElement;
  return { ...view, user, cells: cells as HTMLElement[], content, above, bar };
}

describe('the selection bar under the grid', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    state.details = libraryDetails();
    state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
    state.frames = makeFrames('summer', 3);
    restoreLayout = mockLayout(900, 600);
  });
  afterEach(() => restoreLayout());

  it('adds nothing above the grid when a frame is selected', async () => {
    const { user, cells, content, above, bar } = await show();
    const toolbar = () => content.firstElementChild?.textContent;
    const before = { elements: above(), toolbar: toolbar(), bar: bar() };
    expect(before.bar).toBeInstanceOf(HTMLElement);

    await user.click(cells[0] as HTMLElement);
    await screen.findByRole('group', { name: 'Tags on the selected frames' });
    await screen.findByRole('textbox', { name: 'Note for the selected frame' });

    const after = above();
    expect(after).toHaveLength(before.elements.length);
    after.forEach((element, i) => expect(element).toBe(before.elements[i]));
    expect(toolbar()).toBe(before.toolbar);
    expect(bar()).toBe(before.bar);
    expect(bar()).toContainElement(tagGroup());
    expect(bar()).toContainElement(noteBox());
  });

  it('announces the count from the bar, and shows a hint while nothing is selected', async () => {
    const { user, cells, bar } = await show();
    const count = bar().querySelector('[aria-live="polite"]') as HTMLElement;
    expect(count).toBeEmptyDOMElement();
    expect(screen.getByText(HINT)).not.toHaveAttribute('role');
    expect(count).not.toContainElement(screen.getByText(HINT));

    await user.click(cells[0] as HTMLElement);
    expect(count).toHaveTextContent('1 selected');
    expect(screen.queryByText(HINT)).not.toBeInTheDocument();

    await user.keyboard('{Shift>}');
    await user.click(cells[2] as HTMLElement);
    await user.keyboard('{/Shift}');
    expect(await screen.findByText('3 selected')).toBe(count);
    expect(tagGroup()).toBeInTheDocument();
    expect(noteBox()).not.toBeInTheDocument();

    screen.getByRole('grid').focus();
    await user.keyboard('{Escape}');
    expect(count).toBeEmptyDOMElement();
    expect(screen.getByText(HINT)).toBeInTheDocument();
    expect(tagGroup()).not.toBeInTheDocument();
  });

  it('keeps one height, whatever is in it', () => {
    const rule = /\.selectionBar\s*\{([^}]*)\}/.exec(css)?.[1] ?? '';
    expect(rule).toContain('flex: none;');
    expect(rule).toContain('height: 4.75rem;');
  });

  it('has no accessibility violations with none, one and several selected', async () => {
    const { user, cells, container } = await show();
    expect(screen.getByText(HINT)).toBeInTheDocument();
    await expectNoA11yViolations(container);

    await user.click(cells[0] as HTMLElement);
    await screen.findByRole('group', { name: 'Tags on the selected frames' });
    await screen.findByRole('textbox', { name: 'Note for the selected frame' });
    await expectNoA11yViolations(container);

    await user.keyboard('{Control>}');
    await user.click(cells[1] as HTMLElement);
    await user.keyboard('{/Control}');
    await screen.findByText('Tags for 2 selected frames');
    await expectNoA11yViolations(container);
  });
});
