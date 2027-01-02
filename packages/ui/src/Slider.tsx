import * as RadixSlider from '@radix-ui/react-slider';
import { useId, useLayoutEffect, useRef, type CSSProperties, type ReactNode } from 'react';
import styles from './Slider.module.css';

interface SliderProps {
  /** Names the slider, for example "Black point, red". */
  label: string;
  value: number;
  min: number;
  max: number;
  step: number;
  /**
   * Called with the new value. `dragging` is true while the thumb is being moved and false when it
   * is let go (a key press is a release at once, with no move before it), so a screen can show a
   * rough result while dragging and the sharp one on release. A drag that moved is always let go,
   * with the current `value`, also when it ends where it began or is cancelled.
   */
  onChange: (value: number, dragging: boolean) => void;
  /** How a value is written, for the number beside the slider and for assistive technology. */
  format?: (value: number) => string;
  disabled?: boolean;
  /**
   * Called to put the slider back to its starting value: on a double click anywhere on the slider
   * (label, value, track or thumb), and on Delete or Backspace while the thumb has focus. The
   * slider does not change its value itself: the owner answers with `onChange`-like state. A
   * double click on the track still moves the thumb to the first click, as a single click does.
   * Without it, neither gesture does anything. Not called while `disabled`.
   */
  onReset?: () => void;
  /**
   * Text shown under the track, for example a warning about the current value. It is linked to the
   * thumb (`aria-describedby`), so assistive technology reads it as the slider's description, and
   * it is not a live region. Nothing is rendered for undefined, null, false or an empty string.
   */
  description?: ReactNode;
  /**
   * A CSS colour shown as a small square beside the label. Decoration only: it is hidden from
   * assistive technology and is not part of the slider's name.
   */
  swatch?: string;
  /**
   * A CSS background value (for example a `linear-gradient(...)`) for the track. The filled range
   * is then transparent so the gradient stays visible, and the thumb gets a light fill with a dark
   * outline that stands out on any colour. Decoration only: nothing is announced for it.
   */
  trackGradient?: string;
}

/** A custom property set at runtime (the colour comes from the owner; the look is in the CSS). */
type CustomStyle = CSSProperties & Record<`--${string}`, string>;

/** A labelled slider with its value beside it (Radix: keyboard, pointer and touch). */
export function Slider({
  label,
  value,
  min,
  max,
  step,
  onChange,
  format = String,
  disabled = false,
  onReset,
  description,
  swatch,
  trackGradient,
}: SliderProps) {
  const id = useId();
  const descriptionId = useId();
  const hasDescription =
    description !== undefined &&
    description !== null &&
    description !== false &&
    description !== '';
  const gradient = trackGradient !== undefined;
  const gradientAttribute = gradient ? { 'data-gradient': '' } : {};
  const text = format(value);
  const labelElement = (
    <label id={id} className={styles.label}>
      {label}
    </label>
  );
  // For a key press Radix reports the release before the move, with the same value. Taking that
  // move as "still dragging" would leave a rough result on screen, so it is ignored.
  const committed = useRef<number | null>(null);
  // Radix reports no release for a drag that ends where it began or is cancelled, so we track it.
  const pointer = useRef<number | null>(null);
  const unreleased = useRef(false);
  // What the release reports: the owner's value, or a last move that is not drawn yet.
  const latest = useRef(value);
  useLayoutEffect(() => {
    latest.current = value;
  });
  const reset =
    onReset && !disabled
      ? () => {
          unreleased.current = false;
          onReset();
        }
      : undefined;
  return (
    <div className={styles.slider} onDoubleClick={reset}>
      {swatch === undefined ? (
        labelElement
      ) : (
        <span className={styles.labelGroup}>
          <span
            className={styles.swatch}
            aria-hidden="true"
            data-swatch=""
            style={{ '--swatch': swatch } as CustomStyle}
          />
          {labelElement}
        </span>
      )}
      <span className={styles.value} aria-hidden="true">
        {text}
      </span>
      <RadixSlider.Root
        className={styles.root}
        min={min}
        max={max}
        step={step}
        value={[value]}
        disabled={disabled}
        onKeyDown={(event) => {
          if (!reset || (event.key !== 'Delete' && event.key !== 'Backspace')) return;
          event.preventDefault();
          reset();
        }}
        onPointerDown={(event) => {
          committed.current = null;
          if (!disabled) pointer.current = event.pointerId;
        }}
        onLostPointerCapture={(event) => {
          if (event.pointerId !== pointer.current) return;
          pointer.current = null;
          if (!unreleased.current) return;
          unreleased.current = false;
          onChange(latest.current, false);
        }}
        onValueChange={([next]) => {
          const fromKey = next === committed.current;
          committed.current = null;
          if (next === undefined || fromKey) return;
          unreleased.current = true;
          latest.current = next;
          onChange(next, true);
        }}
        onValueCommit={([next]) => {
          if (next === undefined) return;
          committed.current = next;
          unreleased.current = false;
          onChange(next, false);
        }}
      >
        <RadixSlider.Track
          className={styles.track}
          style={gradient ? ({ '--track-gradient': trackGradient } as CustomStyle) : undefined}
          {...gradientAttribute}
        >
          <RadixSlider.Range className={styles.range} {...gradientAttribute} />
        </RadixSlider.Track>
        <RadixSlider.Thumb
          className={styles.thumb}
          {...gradientAttribute}
          aria-labelledby={id}
          aria-describedby={hasDescription ? descriptionId : undefined}
          aria-valuetext={text}
        />
      </RadixSlider.Root>
      {hasDescription && (
        <p id={descriptionId} className={styles.description}>
          {description}
        </p>
      )}
    </div>
  );
}
