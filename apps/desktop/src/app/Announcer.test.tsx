// Q-04: what the app says to a screen reader about its jobs and its status messages.
import { act, render, screen } from '@testing-library/react';
import { beforeEach, describe, expect, it } from 'vitest';
import { resetLibraryStore, useLibraryStore } from '../features/library/library-store';
import { announce, useClaimJob } from '../shared/announce/announce';
import { Status } from '../shared/announce/Status';
import { Announcer } from './Announcer';

const region = (urgency: 'polite' | 'assertive') =>
  document.querySelector(`[aria-live="${urgency}"]`) as HTMLElement;
const said = (urgency: 'polite' | 'assertive' = 'polite') =>
  [...region(urgency).children].map((line) => line.textContent);

const job = {
  id: 'j1',
  kind: 'import',
  rollName: 'Summer',
  fraction: 0,
  state: 'running',
} as const;
const add = () => act(() => useLibraryStore.getState().addJob({ ...job }));
const patch = (change: Parameters<ReturnType<typeof useLibraryStore.getState>['patchJob']>[1]) =>
  act(() => useLibraryStore.getState().patchJob(job.id, change));

describe('the announcer', () => {
  beforeEach(() => resetLibraryStore());

  it('has both regions on the page before there is anything to say', () => {
    render(<Announcer />);
    expect(said('polite')).toEqual([]);
    expect(said('assertive')).toEqual([]);
  });

  it('says when a job starts and ends, never how far it got', () => {
    render(<Announcer />);
    add();
    expect(said()).toHaveLength(1);
    patch({ fraction: 0.5 });
    expect(said()).toHaveLength(1);
    patch({ state: 'done', fraction: 1 });
    expect(said()).toHaveLength(2);
    expect(said().join(' ')).toContain('Summer');
    expect(said().join(' ')).not.toContain('%');
  });

  it('interrupts for a failure, with its reason', () => {
    render(<Announcer />);
    add();
    patch({ state: 'error', message: 'The disk is full.' });
    expect(said('assertive')).toEqual([expect.stringContaining('The disk is full.')]);
  });

  it('says that a job was cancelled', () => {
    render(<Announcer />);
    add();
    patch({ state: 'cancelled' });
    expect(said()).toHaveLength(2);
    expect(said()[1]).toMatch(/cancelled/i);
  });

  it('leaves the end of a job to the view that shows it, while that view is there', () => {
    function View() {
      useClaimJob(job.id);
      return null;
    }
    const { rerender } = render(
      <>
        <Announcer />
        <View />
      </>,
    );
    add();
    patch({ state: 'done' });
    expect(said()).toHaveLength(1);

    rerender(<Announcer />);
    patch({ state: 'cancelled' });
    expect(said()).toHaveLength(2);
  });

  it('keeps only the last few lines', () => {
    render(<Announcer />);
    act(() => ['a', 'b', 'c', 'd'].forEach((text) => announce(text)));
    expect(said()).toEqual(['b', 'c', 'd']);
  });
});

describe('Status', () => {
  const tree = (text: string) => (
    <>
      <Announcer />
      <Status>{text}</Status>
    </>
  );

  it('reads out a message that arrives with its text, once, and each change', () => {
    const { rerender } = render(tree(''));
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    rerender(tree('Saved the preset.'));
    expect(screen.getByRole('status')).toHaveAttribute('aria-live', 'off');
    rerender(tree('Saved the preset.'));
    expect(said()).toEqual(['Saved the preset.']);
    rerender(tree('Deleted the preset.'));
    expect(said()).toEqual(['Saved the preset.', 'Deleted the preset.']);
  });
});
