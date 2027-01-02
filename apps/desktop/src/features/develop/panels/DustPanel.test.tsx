import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { expectNoA11yViolations } from '../../../test-support';
import { makeRecipe } from '../../library/fake-ipc';
import { dustOf } from '../recipe-parts';
import { DustPanel } from './DustPanel';

type Props = Parameters<typeof DustPanel>[0];

// The sliders are the simple fill's, so most tests start from a recipe that uses it.
const dusty = makeRecipe('x', {
  dust: { enabled: true, cleaner: 'fill', threshold: 0.3, grow_px: 4 },
});
const withNkscan = makeRecipe('x', {
  dust: { enabled: true, cleaner: 'nkscan', threshold: 0.3, grow_px: 4 },
});

function setup(over: Partial<Props> = {}) {
  const mocks = { onChange: vi.fn() };
  const props: Props = {
    recipe: dusty,
    readOnly: false,
    working: false,
    flagOn: true,
    ...mocks,
    ...over,
  };
  return { props, mocks, ...render(<DustPanel {...props} />) };
}

const slider = (name: string) => screen.getByRole('slider', { name });
const toggle = () => screen.getByRole('checkbox', { name: 'Remove dust' });
const radio = (name: 'nkscan' | 'Simple fill') => screen.getByRole('radio', { name });
const lastDust = (mocks: { onChange: ReturnType<typeof vi.fn> }) =>
  dustOf(mocks.onChange.mock.calls[mocks.onChange.mock.calls.length - 1]?.[0]);

describe('DustPanel', () => {
  it('shows the sensitivity as the threshold turned around, and the growth in pixels', () => {
    setup();
    expect(toggle()).toBeChecked();
    expect(slider('Sensitivity')).toHaveAttribute('aria-valuenow', '70');
    expect(slider('Sensitivity')).toHaveAttribute('aria-valuetext', '70 %');
    expect(slider('Widen spots by')).toHaveAttribute('aria-valuenow', '4');
    expect(slider('Widen spots by')).toHaveAttribute('aria-valuemax', '10');
    expect(slider('Widen spots by')).toHaveAttribute('aria-valuetext', '4 px');
  });

  it('shows the defaults for a recipe with no dust block: nkscan, with no sliders', () => {
    setup({ recipe: { ...makeRecipe('x'), dust: undefined } as never });
    expect(toggle()).toBeChecked();
    expect(screen.getByRole('group', { name: 'Cleaner' })).toBeInTheDocument();
    expect(radio('nkscan')).toBeChecked();
    expect(radio('Simple fill')).not.toBeChecked();
    expect(screen.queryByRole('slider')).not.toBeInTheDocument();
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('offers both cleaners, and brings the saved values back with the simple fill', async () => {
    const user = userEvent.setup();
    const { mocks, props, rerender } = setup({ recipe: withNkscan });
    expect(screen.queryByRole('slider')).not.toBeInTheDocument();
    await user.click(radio('Simple fill'));
    expect(lastDust(mocks)).toEqual({
      enabled: true,
      cleaner: 'fill',
      threshold: 0.3,
      grow_px: 4,
    });
    expect(mocks.onChange.mock.calls[0]?.[1]).toEqual({ dragging: false });
    rerender(<DustPanel {...props} recipe={mocks.onChange.mock.calls[0]?.[0]} />);
    expect(slider('Sensitivity')).toHaveAttribute('aria-valuenow', '70');
    expect(slider('Widen spots by')).toHaveAttribute('aria-valuenow', '4');
    await user.click(radio('nkscan'));
    expect(lastDust(mocks).cleaner).toBe('nkscan');
  });

  it('can be chosen with the keyboard', async () => {
    const user = userEvent.setup();
    const { mocks } = setup({ recipe: withNkscan });
    radio('nkscan').focus();
    await user.keyboard('{ArrowDown}');
    expect(lastDust(mocks).cleaner).toBe('fill');
  });

  it('has only the simple fill on a black-and-white roll, and says why', () => {
    const { mocks } = setup({ recipe: withNkscan, fallback: 'black_and_white' });
    expect(radio('nkscan')).toBeDisabled();
    expect(radio('Simple fill')).toBeChecked();
    expect(screen.getByRole('status')).toHaveTextContent('only Simple fill is available');
    // The fill's own settings apply, and the recipe is not rewritten by showing this.
    expect(slider('Sensitivity')).toHaveAttribute('aria-valuenow', '70');
    expect(mocks.onChange).not.toHaveBeenCalled();
  });

  it.each([
    ['low_resolution', 'only been tested on scans of 2000 dpi'],
    ['no_clear_film', 'no clear film'],
    ['too_much_rewritten', 'rewritten too much'],
  ] as const)('says that the simple fill ran instead of nkscan: %s', (fallback, words) => {
    setup({ recipe: withNkscan, fallback });
    expect(screen.getByRole('status')).toHaveTextContent('Simple fill is used for this frame');
    expect(screen.getByRole('status')).toHaveTextContent(words);
    // The choice stays the recipe's; the sliders are what is running.
    expect(radio('nkscan')).toBeChecked();
    expect(radio('nkscan')).toBeEnabled();
    expect(slider('Sensitivity')).toBeInTheDocument();
    expect(screen.getByText(/preview may miss very fine specks/)).toBeInTheDocument();
  });

  it('says nothing about nkscan when the simple fill was chosen, or nothing is removed', () => {
    const chosen = setup({ fallback: 'no_clear_film' });
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
    chosen.unmount();
    const off = makeRecipe('x', { dust: { enabled: false, cleaner: 'nkscan' } });
    setup({ recipe: off, fallback: 'no_clear_film' });
    expect(screen.queryByRole('status')).not.toBeInTheDocument();
  });

  it('says that the preview shows what the export gives with nkscan', () => {
    setup({ recipe: withNkscan });
    const note = screen.getByText(/preview shows what the export gives/);
    expect(screen.getByRole('group', { name: 'Cleaner' })).toHaveAccessibleDescription(
      note.textContent ?? '',
    );
  });

  it('turns the sensitivity into a threshold without rounding noise', async () => {
    const user = userEvent.setup();
    const { mocks } = setup();
    slider('Sensitivity').focus();
    await user.keyboard('{ArrowRight}');
    expect(lastDust(mocks)).toEqual({
      enabled: true,
      cleaner: 'fill',
      threshold: 0.29,
      grow_px: 4,
    });
    expect(mocks.onChange.mock.calls[0]?.[1]).toEqual({ dragging: false });
    await user.keyboard('{Home}');
    expect(lastDust(mocks).threshold).toBe(1);
    await user.keyboard('{End}');
    expect(lastDust(mocks).threshold).toBe(0);
  });

  it('moves the growth by whole pixels', async () => {
    const user = userEvent.setup();
    const { mocks } = setup();
    slider('Widen spots by').focus();
    await user.keyboard('{ArrowRight}');
    expect(lastDust(mocks).grow_px).toBe(5);
    await user.keyboard('{End}');
    expect(lastDust(mocks).grow_px).toBe(10);
    await user.keyboard('{Home}');
    expect(lastDust(mocks).grow_px).toBe(0);
  });

  it('switches off, which keeps the other values and turns the sliders off', async () => {
    const user = userEvent.setup();
    const { mocks, props, rerender } = setup();
    await user.click(toggle());
    expect(lastDust(mocks)).toEqual({
      enabled: false,
      cleaner: 'fill',
      threshold: 0.3,
      grow_px: 4,
    });
    rerender(<DustPanel {...props} recipe={mocks.onChange.mock.calls[0]?.[0]} />);
    expect(toggle()).not.toBeChecked();
    for (const r of screen.getAllByRole('radio')) expect(r).toBeDisabled();
    for (const s of screen.getAllByRole('slider')) expect(s).toHaveAttribute('data-disabled');
  });

  it('keeps the rest of the recipe when it changes', async () => {
    const user = userEvent.setup();
    const { mocks } = setup();
    slider('Widen spots by').focus();
    await user.keyboard('{ArrowRight}');
    const next = mocks.onChange.mock.calls[0]?.[0] as Record<string, unknown>;
    const others = Object.keys(dusty).filter((key) => key !== 'dust');
    expect(others.length).toBeGreaterThan(2);
    for (const key of others) expect(next[key]).toEqual((dusty as Record<string, unknown>)[key]);
  });

  it('says so when dust removal is switched off in Settings, and only then', () => {
    const off = setup({ flagOn: false });
    expect(screen.getByRole('status')).toHaveTextContent('switched off in Settings');
    off.unmount();
    for (const flagOn of [true, null]) {
      const view = setup({ flagOn });
      expect(screen.queryByRole('status')).not.toBeInTheDocument();
      view.unmount();
    }
  });

  it('says that the preview may miss the finest specks with the simple fill', () => {
    setup();
    const note = screen.getByText(/preview may miss very fine specks/);
    expect(screen.getByRole('group', { name: 'Cleaner' })).toHaveAccessibleDescription(
      note.textContent ?? '',
    );
  });

  it('has one reset, the header one, which puts everything to the automatic values', async () => {
    const user = userEvent.setup();
    const auto = makeRecipe('auto', {
      dust: { enabled: false, cleaner: 'nkscan', threshold: 0.6, grow_px: 3 },
    });
    const { mocks } = setup({ auto });
    expect(screen.getAllByRole('button', { name: /^Reset/ })).toHaveLength(1);
    await user.click(screen.getByRole('button', { name: 'Reset Dust removal to automatic' }));
    expect(lastDust(mocks)).toEqual({
      enabled: false,
      cleaner: 'nkscan',
      threshold: 0.6,
      grow_px: 3,
    });
  });

  it('marks a slider reset as one to merge with a change just made', () => {
    const { mocks } = setup({ auto: makeRecipe('auto') });
    fireEvent.doubleClick(slider('Widen spots by'));
    expect(mocks.onChange.mock.calls[0]?.[1]).toEqual({ dragging: false, merge: true });
  });

  describe('when nothing can be changed', () => {
    it.each([
      ['a read-only library', { readOnly: true }],
      ['something being done', { working: true }],
    ])('disables every control for %s', (_name, over) => {
      setup(over);
      expect(toggle()).toBeDisabled();
      expect(
        screen.getByRole('button', { name: 'Reset Dust removal to automatic' }),
      ).toBeDisabled();
      for (const s of screen.getAllByRole('slider')) expect(s).toHaveAttribute('data-disabled');
      for (const r of screen.getAllByRole('radio')) expect(r).toBeDisabled();
    });
  });

  it('has no accessibility violations', async () => {
    const { container } = setup({ flagOn: false });
    await expectNoA11yViolations(container);
  });

  it('has no accessibility violations with a fallback', async () => {
    const { container } = setup({ recipe: withNkscan, fallback: 'black_and_white' });
    await expectNoA11yViolations(container);
  });
});
