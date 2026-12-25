// Q-04: focus is not lost when a dialog closes or the focused control goes away.
import { HeldButton } from '@gtp/ui';
import * as Dialog from '@radix-ui/react-dialog';
import { act, fireEvent, render, screen, waitFor } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { describe, expect, it, vi } from 'vitest';
import { useKeepFocus, useReturnFocus } from './focus';

const button = (name: string) => screen.getByRole('button', { name });

/** The words on the harness controls (test-only, so not translated). */
const TEXT = {
  view: 'View',
  open: 'Open',
  fallback: 'Fallback',
  title: 'Title',
  done: 'Done',
  close: 'Close',
  run: 'Run',
  next: 'Next',
};

/** A dialog opened by a button that can be gone or disabled when the dialog closes. */
function WithDialog({ after }: { after: 'kept' | 'removed' | 'disabled' | 'all-removed' }) {
  const [open, setOpen] = useState(false);
  const [used, setUsed] = useState(false);
  const returnFocus = useReturnFocus(open, () => document.getElementById('fallback'));
  return (
    <main>
      <h2 tabIndex={-1} data-view-heading>
        {TEXT.view}
      </h2>
      {!(used && (after === 'removed' || after === 'all-removed')) && (
        <button type="button" disabled={used && after === 'disabled'} onClick={() => setOpen(true)}>
          {TEXT.open}
        </button>
      )}
      {!(used && after === 'all-removed') && (
        <button type="button" id="fallback">
          {TEXT.fallback}
        </button>
      )}
      <Dialog.Root open={open} onOpenChange={setOpen}>
        <Dialog.Content onCloseAutoFocus={returnFocus} aria-describedby={undefined}>
          <Dialog.Title>{TEXT.title}</Dialog.Title>
          <button
            type="button"
            onClick={() => {
              setUsed(true);
              setOpen(false);
            }}
          >
            {TEXT.done}
          </button>
        </Dialog.Content>
      </Dialog.Root>
    </main>
  );
}

describe('useReturnFocus', () => {
  it.each([
    ['kept', 'Open'],
    ['removed', 'Fallback'],
    ['disabled', 'Fallback'],
    ['all-removed', 'View'],
  ] as const)('with the opener %s, focuses %s', async (after, target) => {
    const user = userEvent.setup();
    render(<WithDialog after={after} />);
    await user.click(button('Open'));
    await user.click(button('Done'));
    await waitFor(() => expect(screen.getByText(target)).toHaveFocus());
  });
});

/** Rows that remove themselves, and a part that goes as a whole. */
function WithRows() {
  useKeepFocus();
  const [rows, setRows] = useState(['one', 'two', 'three']);
  const [form, setForm] = useState(true);
  return (
    <main>
      <h2 tabIndex={-1} data-view-heading>
        {TEXT.view}
      </h2>
      <ul>
        {rows.map((row) => (
          <li key={row}>
            <button type="button" onClick={() => setRows(rows.filter((r) => r !== row))}>
              {row}
            </button>
          </li>
        ))}
      </ul>
      {form && (
        <div>
          <button type="button" onClick={() => setForm(false)}>
            {TEXT.close}
          </button>
        </div>
      )}
    </main>
  );
}

describe('useKeepFocus', () => {
  it('goes to the control now in the place of the removed one', async () => {
    const user = userEvent.setup();
    render(<WithRows />);
    await user.click(button('two'));
    await waitFor(() => expect(button('three')).toHaveFocus());
    await user.keyboard('{Enter}');
    await waitFor(() => expect(button('one')).toHaveFocus());
  });

  it('goes to the heading of the view when nothing near is left', async () => {
    const user = userEvent.setup();
    render(<WithRows />);
    await user.click(button('Close'));
    await waitFor(() => expect(screen.getByRole('heading', { name: 'View' })).toHaveFocus());
  });
});

describe('HeldButton', () => {
  function Once({ onRun }: { onRun: () => void }) {
    const [busy, setBusy] = useState(false);
    return (
      <>
        <HeldButton
          disabled={busy}
          onClick={() => {
            onRun();
            setBusy(true);
          }}
        >
          {TEXT.run}
        </HeldButton>
        <button type="button">{TEXT.next}</button>
      </>
    );
  }

  it('keeps focus while unavailable and does nothing, then drops out of the Tab order', async () => {
    const user = userEvent.setup();
    const onRun = vi.fn();
    render(<Once onRun={onRun} />);
    await user.click(button('Run'));
    expect(button('Run')).toHaveFocus();
    expect(button('Run')).toHaveAttribute('aria-disabled', 'true');
    expect(button('Run')).toBeEnabled();
    await user.keyboard('{Enter}');
    await user.click(button('Run'));
    expect(onRun).toHaveBeenCalledTimes(1);
    await user.tab();
    expect(button('Run')).toBeDisabled();
  });

  it('stays focusable when only the window is left while it is busy', () => {
    const { rerender } = render(<HeldButton>{TEXT.run}</HeldButton>);
    act(() => button('Run').focus());
    rerender(<HeldButton disabled>{TEXT.run}</HeldButton>);
    // The window loses focus: the button is blurred, but it is still the page's focused element.
    fireEvent.blur(button('Run'));
    expect(button('Run')).toHaveFocus();
    expect(button('Run')).not.toHaveAttribute('disabled');
    expect(button('Run')).toHaveAttribute('aria-disabled', 'true');
  });
});
