import { fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { describe, expect, it, vi } from 'vitest';
import { expectNoA11yViolations } from '../../../test-support';
import { makeRecipe } from '../../library/fake-ipc';
import { daylightOf, levelsOf } from '../recipe-parts';
import { FilmBasePanel, LevelsPanel } from './BaseInvertPanel';

type Props = Parameters<typeof FilmBasePanel>[0] & Parameters<typeof LevelsPanel>[0];

/** The Film base and Levels sections, as the Film tab shows them. */
function BaseSections(props: Props) {
  return (
    <>
      <FilmBasePanel {...props} />
      <LevelsPanel {...props} />
    </>
  );
}

function setup(over: Partial<Props> = {}) {
  const mocks = {
    onPickChange: vi.fn(),
    onChange: vi.fn(),
    onAutoLevels: vi.fn(),
    onUseRollBase: vi.fn(),
    onUseAsRollDefault: vi.fn(),
  };
  const props: Props = {
    recipe: makeRecipe('x'),
    rollBase: null,
    rollBaseConfidence: null,
    readOnly: false,
    pick: null,
    pickReady: false,
    working: false,
    ...mocks,
    ...over,
  };
  return { props, mocks, ...render(<BaseSections {...props} />) };
}

const manual = makeRecipe('x', { base: { source: 'manual', rgb: [0.8, 0.5, 0.3] } });

describe('the Film base and Levels sections', () => {
  describe('the film base', () => {
    it('says it follows the roll, with the roll’s values', () => {
      setup({ rollBase: [0.9, 0.6, 0.4] });
      expect(screen.getByText('Following the roll’s film base.')).toBeInTheDocument();
      expect(screen.getByText('Red 0.900, green 0.600, blue 0.400')).toBeInTheDocument();
    });

    it('says when the roll has none yet, and shows the frame’s own', () => {
      setup({ rollBase: null });
      expect(screen.getByText(/The roll has no film base yet/)).toBeInTheDocument();
      expect(screen.getByText('Red 1.000, green 1.000, blue 1.000')).toBeInTheDocument();
    });

    it('says how the roll’s base was set: none, by hand, measured, or a guess to pick again', () => {
      const { rerender, props } = setup({ rollBase: null });
      expect(screen.getByText('The roll’s film base: not set yet.')).toBeInTheDocument();
      rerender(<BaseSections {...props} rollBase={[0.9, 0.6, 0.4]} />);
      expect(screen.getByText('The roll’s film base: picked by hand.')).toBeInTheDocument();
      rerender(<BaseSections {...props} rollBase={[0.9, 0.6, 0.4]} rollBaseConfidence={0.64} />);
      expect(
        screen.getByText('The roll’s film base: measured automatically (64 % sure).'),
      ).toBeInTheDocument();
      rerender(<BaseSections {...props} rollBase={[0.9, 0.6, 0.4]} rollBaseConfidence={0.12} />);
      expect(
        screen.getByText('The roll’s film base: a guess (12 % sure). Pick it in Develop.'),
      ).toBeInTheDocument();
    });

    it('says when it was picked on this frame, with the picked values', () => {
      setup({ recipe: manual, rollBase: [0.9, 0.6, 0.4] });
      expect(screen.getByText('Picked on this frame.')).toBeInTheDocument();
      expect(screen.getByText('Red 0.800, green 0.500, blue 0.300')).toBeInTheDocument();
    });

    it('turns picking on and off with its button, which shows whether it is on', async () => {
      const user = userEvent.setup();
      const { props, mocks, rerender } = setup();
      const pick = screen.getByRole('button', { name: 'Pick film base' });
      expect(pick).toHaveAttribute('aria-pressed', 'false');
      await user.click(pick);
      expect(mocks.onPickChange).toHaveBeenLastCalledWith('base');

      rerender(<BaseSections {...props} pick="base" pickReady />);
      expect(screen.getByRole('button', { name: 'Pick film base' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
      await user.click(screen.getByRole('button', { name: 'Pick film base' }));
      expect(mocks.onPickChange).toHaveBeenLastCalledWith(null);
    });

    it('tells what to do while picking, once the whole scan is shown', () => {
      const { props, rerender } = setup({ pick: 'base', pickReady: false });
      expect(screen.getByText('Preparing the whole scan…')).toBeInTheDocument();
      rerender(<BaseSections {...props} pick="base" pickReady />);
      expect(screen.getByText(/Click the clear film edge/)).toBeInTheDocument();
      expect(screen.queryByText('Preparing the whole scan…')).not.toBeInTheDocument();
    });

    it('asks for the roll’s base, only when one was picked on the frame', async () => {
      const user = userEvent.setup();
      const { props, mocks, rerender } = setup();
      expect(screen.getByRole('button', { name: 'Use the roll’s base' })).toBeDisabled();
      expect(screen.getByRole('button', { name: 'Use as the roll’s default' })).toBeDisabled();

      rerender(<BaseSections {...props} recipe={manual} />);
      await user.click(screen.getByRole('button', { name: 'Use the roll’s base' }));
      expect(mocks.onUseRollBase).toHaveBeenCalledTimes(1);
      // The points move with the base, which the view does: nothing is changed here.
      expect(mocks.onChange).not.toHaveBeenCalled();
    });

    it('makes the picked base the roll’s default', async () => {
      const user = userEvent.setup();
      const { mocks } = setup({ recipe: manual });
      await user.click(screen.getByRole('button', { name: 'Use as the roll’s default' }));
      expect(mocks.onUseAsRollDefault).toHaveBeenCalledTimes(1);
    });
  });

  describe('the levels', () => {
    it('has a slider for each channel of the black and the white point, at their values', () => {
      setup();
      const value = (name: string) =>
        screen.getByRole('slider', { name }).getAttribute('aria-valuenow');
      expect(value('Black point, red')).toBe('0.1');
      expect(value('Black point, green')).toBe('0.2');
      expect(value('Black point, blue')).toBe('0.3');
      expect(value('White point, red')).toBe('0.9');
      expect(value('White point, green')).toBe('0.8');
      expect(value('White point, blue')).toBe('0.7');
      // The six points and the daylight correction.
      expect(screen.getAllByRole('slider')).toHaveLength(7);
      expect(screen.getByRole('group', { name: 'Black point' })).toBeInTheDocument();
      expect(screen.getByRole('group', { name: 'White point' })).toBeInTheDocument();
    });

    it('changes one channel of one point and leaves the rest, as a release', async () => {
      const user = userEvent.setup();
      const { props, mocks } = setup();
      screen.getByRole('slider', { name: 'White point, green' }).focus();
      await user.keyboard('{ArrowRight}');
      expect(mocks.onChange).toHaveBeenCalledTimes(1);
      const [recipe, options] = mocks.onChange.mock.calls[0] ?? [];
      expect(levelsOf(recipe)).toEqual({ black: [0.1, 0.2, 0.3], white: [0.9, 0.805, 0.7] });
      expect(options).toEqual({ dragging: false });
      // The recipe that was passed in is not changed.
      expect(levelsOf(props.recipe).white[1]).toBe(0.8);
    });

    it('runs every level slider from -10 to 10 and shows a point below 0', () => {
      setup({ recipe: makeRecipe('x', { invert: { black: [-3.5, 0, 0], white: [-1.2, 1, 1] } }) });
      for (const slider of screen.getAllByRole('slider', { name: /point/ })) {
        expect(slider).toHaveAttribute('aria-valuemin', '-10');
        expect(slider).toHaveAttribute('aria-valuemax', '10');
      }
      const black = screen.getByRole('slider', { name: 'Black point, red' });
      expect(black).toHaveAttribute('aria-valuenow', '-3.5');
      expect(black).toHaveAttribute('aria-valuetext', '-3.500');
    });

    it('steps a point by 0.005, also below 0', async () => {
      const user = userEvent.setup();
      const { mocks } = setup({
        recipe: makeRecipe('x', { invert: { black: [-3.5, 0, 0], white: [1, 1, 1] } }),
      });
      screen.getByRole('slider', { name: 'Black point, red' }).focus();
      await user.keyboard('{ArrowLeft}');
      const [recipe] = mocks.onChange.mock.calls[0] ?? [];
      expect(levelsOf(recipe).black[0]).toBeCloseTo(-3.505, 6);
    });

    it.each([
      ['white', 'Pick white point'],
      ['black', 'Pick black point'],
    ])('starts and stops picking the %s point with its button', async (point, name) => {
      const user = userEvent.setup();
      const { props, mocks, rerender } = setup();
      expect(screen.getByRole('button', { name })).toHaveAttribute('aria-pressed', 'false');
      await user.click(screen.getByRole('button', { name }));
      expect(mocks.onPickChange).toHaveBeenLastCalledWith(point);

      rerender(<BaseSections {...props} pick={point as 'white' | 'black'} pickReady />);
      expect(screen.getByRole('button', { name })).toHaveAttribute('aria-pressed', 'true');
      await user.click(screen.getByRole('button', { name }));
      expect(mocks.onPickChange).toHaveBeenLastCalledWith(null);
    });

    it('tells what to pick while picking a level, once the picture is ready', () => {
      const { props, rerender } = setup({ pick: 'white', pickReady: false });
      expect(screen.getByText('Preparing the picture…')).toBeInTheDocument();
      rerender(<BaseSections {...props} pick="white" pickReady />);
      expect(screen.getByText(/brightest part of the picture/)).toBeInTheDocument();
      rerender(<BaseSections {...props} pick="black" pickReady />);
      expect(screen.getByText(/darkest part of the picture/)).toBeInTheDocument();
      expect(screen.queryByText(/clear film edge/)).not.toBeInTheDocument();
    });

    it('re-runs the automatic levels', async () => {
      const user = userEvent.setup();
      const { mocks } = setup();
      await user.click(screen.getByRole('button', { name: 'Re-run auto levels' }));
      expect(mocks.onAutoLevels).toHaveBeenCalledTimes(1);
    });
  });

  describe('the daylight correction', () => {
    const daylight = () => screen.getByRole('slider', { name: 'Daylight correction' });
    const corrected = (value: number) =>
      makeRecipe('x', { invert: { black: [0, 0, 0], white: [1, 1, 1], daylight: value } });

    it('runs from 0, as shot, to 200, and says what it is for', () => {
      setup();
      expect(daylight()).toHaveAttribute('aria-valuemin', '0');
      expect(daylight()).toHaveAttribute('aria-valuemax', '200');
      expect(daylight()).toHaveAttribute('aria-valuenow', '0');
      expect(daylight()).toHaveAttribute('aria-valuetext', '0');
      expect(daylight()).toHaveAccessibleDescription('For tungsten film shot in daylight.');
    });

    it.each([
      [100, '100, 85C filter'],
      [105, '105'],
      [37, '37'],
    ])('shows a value of %s as "%s"', (value, text) => {
      setup({ recipe: corrected(value) });
      expect(daylight()).toHaveAttribute('aria-valuenow', String(value));
      expect(daylight()).toHaveAttribute('aria-valuetext', text);
    });

    it('changes by 5 and leaves the points as they are', async () => {
      const user = userEvent.setup();
      const { mocks } = setup({ recipe: corrected(95) });
      daylight().focus();
      await user.keyboard('{ArrowRight}');
      const [recipe, options] = mocks.onChange.mock.calls[0] ?? [];
      expect(daylightOf(recipe)).toBe(100);
      expect(levelsOf(recipe)).toEqual({ black: [0, 0, 0], white: [1, 1, 1] });
      expect(options).toEqual({ dragging: false });
    });

    it.each(['{Delete}', '{Backspace}'])('goes back to 0 on %s', async (key) => {
      const user = userEvent.setup();
      const { mocks } = setup({ recipe: corrected(100) });
      daylight().focus();
      await user.keyboard(key);
      const [recipe, options] = mocks.onChange.mock.calls[0] ?? [];
      expect(recipe.invert).toEqual({ black: [0, 0, 0], white: [1, 1, 1] });
      expect(options).toEqual({ dragging: false, merge: true });
    });

    it('goes back to 0 on a double click', () => {
      const { mocks } = setup({ recipe: corrected(100) });
      fireEvent.doubleClick(daylight());
      const [recipe] = mocks.onChange.mock.calls[0] ?? [];
      expect(daylightOf(recipe)).toBe(0);
    });

    it('is not shown for a black-and-white frame', () => {
      setup({
        recipe: makeRecipe('x', {
          invert: { black: [0, 0, 0], white: [1, 1, 1], combine: [0.2, 0.5, 0.3], daylight: 100 },
        }),
      });
      expect(screen.queryByRole('slider', { name: 'Daylight correction' })).not.toBeInTheDocument();
      expect(screen.getAllByRole('slider')).toHaveLength(6);
    });

    it('has no accessibility violations with a value set', async () => {
      const { container } = setup({ recipe: corrected(100) });
      await expectNoA11yViolations(container);
    });
  });

  describe('resetting one level', () => {
    const auto = makeRecipe('auto', { invert: { black: [0.05, 0, 0], white: [1, 1, 1] } });
    const onBase = makeRecipe('auto', { invert: { black: [-0.25, 0, 0], white: [1, 1, 1] } });

    it('takes the automatic value on the frame’s own base', async () => {
      const user = userEvent.setup();
      const { mocks } = setup({ recipe: manual, auto, levelAuto: onBase });
      screen.getByRole('slider', { name: 'Black point, red' }).focus();
      await user.keyboard('{Delete}');
      const [recipe] = mocks.onChange.mock.calls[0] ?? [];
      expect(levelsOf(recipe).black[0]).toBe(-0.25);
    });

    it('is off until that value is known', async () => {
      const user = userEvent.setup();
      const { mocks } = setup({ recipe: manual, auto, levelAuto: null });
      screen.getByRole('slider', { name: 'Black point, red' }).focus();
      await user.keyboard('{Delete}');
      expect(mocks.onChange).not.toHaveBeenCalled();
    });
  });

  describe('the resets', () => {
    const auto = makeRecipe('auto', {
      base: { source: 'roll', rgb: [1, 1, 1] },
      invert: { black: [0.05, 0, 0], white: [0.9, 1, 1] },
    });

    it('asks for the roll’s base from the Film base section, and changes nothing itself', async () => {
      const user = userEvent.setup();
      const { props, mocks, rerender } = setup({ auto });
      const reset = () => screen.getByRole('button', { name: 'Reset Film base to automatic' });
      // The frame follows the roll already.
      expect(reset()).toBeDisabled();
      rerender(<BaseSections {...props} recipe={manual} />);
      await user.click(reset());
      expect(mocks.onUseRollBase).toHaveBeenCalledTimes(1);
      expect(mocks.onChange).not.toHaveBeenCalled();
    });

    it('puts the points and the daylight back from the Levels section, and keeps the base', async () => {
      const user = userEvent.setup();
      const recipe = makeRecipe('x', {
        base: { source: 'manual', rgb: [0.8, 0.5, 0.3] },
        invert: { black: [0.4, 0.4, 0.4], white: [0.6, 0.6, 0.6], daylight: 100 },
      });
      const { mocks } = setup({ recipe, auto });
      await user.click(screen.getByRole('button', { name: 'Reset Levels to automatic' }));
      const [next, options] = mocks.onChange.mock.calls[0] ?? [];
      expect(levelsOf(next)).toEqual({ black: [0.05, 0, 0], white: [0.9, 1, 1] });
      expect(daylightOf(next)).toBe(0);
      expect(next.base).toEqual(recipe.base);
      expect(options).toEqual({ dragging: false });
    });

    it('has the Levels reset off until the automatic levels of this base are known', () => {
      setup({ recipe: manual, auto, levelAuto: null });
      expect(screen.getByRole('button', { name: 'Reset Levels to automatic' })).toBeDisabled();
    });
  });

  describe('when nothing can be changed', () => {
    it.each([
      ['a read-only library', { readOnly: true }],
      ['something being done', { working: true }],
    ])('disables every control for %s', (_name, over) => {
      setup({ recipe: manual, ...over });
      for (const button of screen.getAllByRole('button')) expect(button).toBeDisabled();
      for (const slider of screen.getAllByRole('slider')) {
        expect(slider).toHaveAttribute('data-disabled');
      }
    });
  });

  it('has no accessibility violations, also while picking', async () => {
    const { container, props, rerender } = setup({ recipe: manual, rollBase: [0.9, 0.6, 0.4] });
    await expectNoA11yViolations(container);
    rerender(<BaseSections {...props} pick="base" pickReady />);
    await expectNoA11yViolations(container);
    rerender(<BaseSections {...props} pick="white" pickReady />);
    await expectNoA11yViolations(container);
  });
});
