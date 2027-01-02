import { act, fireEvent, render, screen } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { useState } from 'react';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { Slider } from '@gtp/ui';
import { expectNoA11yViolations } from '../../test-support';

describe('Slider', () => {
  const setup = (over: Partial<Parameters<typeof Slider>[0]> = {}) => {
    const onChange = vi.fn();
    const view = render(
      <Slider
        label="Black point, red"
        value={0.5}
        min={0}
        max={4}
        step={0.1}
        onChange={onChange}
        {...over}
      />,
    );
    return { onChange, ...view };
  };

  it('is a slider named by its label, with its value written beside it', () => {
    setup({ format: (v) => `${v.toFixed(2)} stops` });
    const slider = screen.getByRole('slider', { name: 'Black point, red' });
    expect(slider).toHaveAttribute('aria-valuenow', '0.5');
    expect(slider).toHaveAttribute('aria-valuemin', '0');
    expect(slider).toHaveAttribute('aria-valuemax', '4');
    expect(slider).toHaveAttribute('aria-valuetext', '0.50 stops');
    expect(screen.getByText('0.50 stops')).toBeInTheDocument();
  });

  it('reports a key press as a release at once, so a screen shows the sharp result straight away', async () => {
    const user = userEvent.setup();
    const { onChange } = setup();
    screen.getByRole('slider').focus();
    await user.keyboard('{ArrowRight}');
    // Radix reports the release before the move; the move after it is not "still dragging".
    expect(onChange.mock.calls).toEqual([[0.6, false]]);

    onChange.mockClear();
    await user.keyboard('{End}');
    expect(onChange.mock.calls).toEqual([[4, false]]);
  });
  it('stays within its range', async () => {
    const user = userEvent.setup();
    const { onChange } = setup({ value: 0 });
    screen.getByRole('slider').focus();
    await user.keyboard('{ArrowLeft}');
    expect(onChange).not.toHaveBeenCalledWith(-0.1, expect.anything());
  });

  it('cannot be changed while disabled', async () => {
    const user = userEvent.setup();
    const { onChange } = setup({ disabled: true });
    const slider = screen.getByRole('slider');
    expect(slider).toHaveAttribute('data-disabled');
    slider.focus();
    await user.keyboard('{ArrowRight}');
    expect(onChange).not.toHaveBeenCalled();
  });

  describe('pointer drag', () => {
    // jsdom has no pointer capture and no layout: the track is 400 px for 0 to 4.
    const CAPTURE = ['setPointerCapture', 'hasPointerCapture', 'releasePointerCapture'] as const;
    const original = CAPTURE.map((name) =>
      Object.getOwnPropertyDescriptor(Element.prototype, name),
    );

    beforeEach(() => {
      for (const name of CAPTURE) {
        Object.defineProperty(Element.prototype, name, {
          configurable: true,
          value: () => true,
        });
      }
      vi.spyOn(Element.prototype, 'getBoundingClientRect').mockReturnValue({
        left: 0,
        width: 400,
      } as DOMRect);
    });

    afterEach(() => {
      vi.restoreAllMocks();
      CAPTURE.forEach((name, i) => {
        const descriptor = original[i];
        if (descriptor) Object.defineProperty(Element.prototype, name, descriptor);
        else Reflect.deleteProperty(Element.prototype, name);
      });
    });

    const press = () => fireEvent.pointerDown(screen.getByRole('slider'), { pointerId: 1 });
    const moveTo = (value: number) =>
      fireEvent.pointerMove(screen.getByRole('slider'), { pointerId: 1, clientX: value * 100 });
    // A browser takes the capture away after the release, and after a cancel.
    const loseCapture = () =>
      fireEvent.lostPointerCapture(screen.getByRole('slider'), { pointerId: 1 });
    const letGo = () => {
      fireEvent.pointerUp(screen.getByRole('slider'), { pointerId: 1 });
      loseCapture();
    };

    function Held({ onChange }: { onChange: (value: number, dragging: boolean) => void }) {
      const [value, setValue] = useState(0.5);
      return (
        <Slider
          label="Black point, red"
          value={value}
          min={0}
          max={4}
          step={0.1}
          onChange={(next, dragging) => {
            setValue(next);
            onChange(next, dragging);
          }}
          onReset={() => setValue(0.5)}
        />
      );
    }

    const held = () => {
      const onChange = vi.fn();
      render(<Held onChange={onChange} />);
      return onChange;
    };

    it('ends with one release, as the last call', () => {
      const onChange = held();
      press();
      moveTo(1);
      moveTo(2);
      letGo();
      expect(onChange.mock.calls).toEqual([
        [1, true],
        [2, true],
        [2, false],
      ]);
    });

    it('reports a move to the value that was last released', () => {
      const onChange = held();
      press();
      moveTo(2);
      letGo();
      fireEvent.doubleClick(screen.getByRole('slider'));
      onChange.mockClear();

      press();
      moveTo(2);
      letGo();
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [2, false],
      ]);
    });

    it('is released when it ends where it began', () => {
      const onChange = held();
      press();
      moveTo(2);
      moveTo(0.5);
      letGo();
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [0.5, true],
        [0.5, false],
      ]);
    });

    it('is released when it is cancelled', () => {
      const onChange = held();
      press();
      moveTo(2);
      fireEvent.pointerCancel(screen.getByRole('slider'), { pointerId: 1 });
      loseCapture();
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [2, false],
      ]);
    });

    it('keeps a last move that is not drawn before the release', () => {
      const onChange = held();
      press();
      act(() => {
        moveTo(2);
        letGo();
      });
      expect(onChange.mock.calls.at(-1)).toEqual([2, false]);
      expect(screen.getByRole('slider')).toHaveAttribute('aria-valuenow', '2');
    });

    it('reports nothing for a press without a move', () => {
      const onChange = held();
      press();
      letGo();
      expect(onChange).not.toHaveBeenCalled();
    });

    it('is not ended by another pointer', () => {
      const onChange = held();
      press();
      moveTo(2);
      fireEvent.lostPointerCapture(screen.getByRole('slider'), { pointerId: 2 });
      expect(onChange.mock.calls).toEqual([[2, true]]);
    });

    it.each([
      ['a new value', 1],
      ['the value it began at', 0.5],
    ])('keeps %s that the owner sets during it', (_, set) => {
      const onChange = vi.fn();
      const slider = (value: number) => (
        <Slider
          label="Black point, red"
          value={value}
          min={0}
          max={4}
          step={0.1}
          {...{ onChange }}
        />
      );
      const { rerender } = render(slider(0.5));
      press();
      moveTo(2);
      rerender(slider(2));
      rerender(slider(set));
      fireEvent.pointerCancel(screen.getByRole('slider'), { pointerId: 1 });
      loseCapture();
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [set, false],
      ]);
    });

    it('is released when the slider is disabled during it', () => {
      const onChange = vi.fn();
      const slider = (value: number, disabled: boolean) => (
        <Slider
          label="Black point, red"
          value={value}
          min={0}
          max={4}
          step={0.1}
          {...{ onChange, disabled }}
        />
      );
      const { rerender } = render(slider(0.5, false));
      press();
      moveTo(2);
      rerender(slider(2, true));
      letGo();
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [2, false],
      ]);
    });

    it('is not released again after a reset during it', () => {
      const onChange = held();
      press();
      moveTo(2);
      fireEvent.keyDown(screen.getByRole('slider'), { key: 'Delete' });
      letGo();
      expect(onChange.mock.calls).toEqual([[2, true]]);
    });

    it('is not left open by a key pressed during it', () => {
      const onChange = held();
      press();
      moveTo(2);
      fireEvent.keyDown(screen.getByRole('slider'), { key: 'ArrowRight' });
      expect(onChange.mock.calls).toEqual([
        [2, true],
        [2.1, false],
      ]);

      onChange.mockClear();
      moveTo(0.5);
      letGo();
      expect(onChange.mock.calls).toEqual([
        [0.5, true],
        [0.5, false],
      ]);
    });
  });

  describe('onReset', () => {
    it('is called by a double click on the thumb, the label or the value, and changes nothing itself', () => {
      const onReset = vi.fn();
      const { onChange } = setup({ onReset });
      fireEvent.doubleClick(screen.getByRole('slider'));
      fireEvent.doubleClick(screen.getByText('Black point, red'));
      fireEvent.doubleClick(screen.getByText('0.5'));
      expect(onReset).toHaveBeenCalledTimes(3);
      expect(onChange).not.toHaveBeenCalled();
    });

    it.each(['{Delete}', '{Backspace}'])('is called by %s on the focused thumb', async (key) => {
      const user = userEvent.setup();
      const onReset = vi.fn();
      const { onChange } = setup({ onReset });
      screen.getByRole('slider').focus();
      await user.keyboard(key);
      expect(onReset).toHaveBeenCalledTimes(1);
      expect(onChange).not.toHaveBeenCalled();
    });

    it('is not called by other keys', async () => {
      const user = userEvent.setup();
      const onReset = vi.fn();
      setup({ onReset });
      screen.getByRole('slider').focus();
      await user.keyboard('{ArrowRight}{Home}{Escape}');
      expect(onReset).not.toHaveBeenCalled();
    });

    it('is not called while disabled, and without it nothing happens', async () => {
      const user = userEvent.setup();
      const onReset = vi.fn();
      setup({ onReset, disabled: true });
      fireEvent.doubleClick(screen.getByRole('slider'));
      screen.getByRole('slider').focus();
      await user.keyboard('{Delete}');
      expect(onReset).not.toHaveBeenCalled();
    });

    it('does nothing without a handler', async () => {
      const user = userEvent.setup();
      const { onChange } = setup();
      fireEvent.doubleClick(screen.getByRole('slider'));
      screen.getByRole('slider').focus();
      await user.keyboard('{Delete}');
      expect(onChange).not.toHaveBeenCalled();
    });
  });

  describe('description', () => {
    it('is shown and is the accessible description of the slider', async () => {
      const { container } = setup({ description: 'Little headroom left.' });
      expect(screen.getByText('Little headroom left.')).toBeInTheDocument();
      expect(screen.getByRole('slider')).toHaveAccessibleDescription('Little headroom left.');
      await expectNoA11yViolations(container);
    });

    it.each([undefined, null, false, ''])('adds nothing for %j', async (description) => {
      const { container } = setup({ description });
      expect(screen.getByRole('slider')).not.toHaveAttribute('aria-describedby');
      expect(container.querySelector('p')).toBeNull();
      await expectNoA11yViolations(container);
    });
  });

  describe('swatch and trackGradient', () => {
    const GRADIENT = 'linear-gradient(to right, rgb(255 0 0), rgb(0 0 255))';

    it('shows a decorative swatch beside the label without changing the name', async () => {
      const { container } = setup({ swatch: 'rgb(255 0 0)' });
      const swatch = container.querySelector('[data-swatch]');
      expect(swatch).not.toBeNull();
      expect(swatch).toHaveAttribute('aria-hidden', 'true');
      expect(swatch?.getAttribute('style')).toContain('rgb(255 0 0)');
      expect(swatch).toHaveTextContent('');
      expect(screen.getByRole('slider', { name: 'Black point, red' })).toBeInTheDocument();
      expect(screen.getByText('Black point, red')).not.toContainElement(swatch as HTMLElement);
      await expectNoA11yViolations(container);
    });

    it('puts a gradient on the track, clears the range and marks the thumb', async () => {
      const { container } = setup({ trackGradient: GRADIENT });
      const marked = container.querySelectorAll('[data-gradient]');
      // The track, the filled range and the thumb.
      expect(marked).toHaveLength(3);
      expect(marked[0]?.getAttribute('style')).toContain(GRADIENT);
      expect(screen.getByRole('slider')).toHaveAttribute('data-gradient');
      expect(container.querySelector('[data-swatch]')).toBeNull();
      expect(screen.getByRole('slider', { name: 'Black point, red' })).toBeInTheDocument();
      await expectNoA11yViolations(container);
    });

    it('adds nothing without either', async () => {
      const { container } = setup();
      expect(container.querySelector('[data-swatch]')).toBeNull();
      expect(container.querySelector('[data-gradient]')).toBeNull();
      // Radix sets its own styles on the root and the thumb; the track has none of ours.
      // The thumb sits in a wrapper inside the root, after the track.
      const track = screen.getByRole('slider').parentElement?.parentElement?.firstElementChild;
      expect(track).toBeDefined();
      expect(track).not.toHaveAttribute('style');
      expect(container.innerHTML).not.toContain('--track-gradient');
      expect(container.innerHTML).not.toContain('--swatch');
      await expectNoA11yViolations(container);
    });
  });

  it('has no accessibility violations', async () => {
    const { container } = setup();
    await expectNoA11yViolations(container);
  });
});
