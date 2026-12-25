import { useLayoutEffect, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { announce } from '../../shared/announce/announce';
import styles from './develop.module.css';
import { clickRegion, type Fractions } from './picker';
import type { Size } from './viewport';

/** How far an arrow key moves the point, as a fraction of the picture; Shift moves further. */
export const PICK_STEP = 0.01;
export const PICK_BIG_STEP = 0.1;

const MOVES: Record<string, readonly [number, number]> = {
  ArrowLeft: [-1, 0],
  ArrowRight: [1, 0],
  ArrowUp: [0, -1],
  ArrowDown: [0, 1],
};

const clamp01 = (value: number) => Math.min(1, Math.max(0, value));

interface PickCursorProps {
  /** The picture's size, for the shape of the square a pick covers. */
  picture: Size;
  /** Where the picture is on the stage (see `pictureStyle`). */
  style: CSSProperties;
  /** Called with the region picked, as a click there would give it. */
  onPick: (region: Fractions) => void;
  onCancel: () => void;
}

/**
 * Picking from the keyboard: while a picker is on, this lies over the picture and has focus. The
 * arrows move a marker, Enter or Space picks what is under it, Escape cancels. Focus then goes back
 * to what turned the picker on. Presses of the mouse pass through it to the picture.
 */
export function PickCursor({ picture, style, onPick, onCancel }: PickCursorProps) {
  const { t } = useTranslation();
  const element = useRef<HTMLDivElement>(null);
  const [at, setAt] = useState({ x: 0.5, y: 0.5 });
  const [opener] = useState(() => document.activeElement);

  // A layout effect: its cleanup runs while the element is still in the page, with its focus.
  useLayoutEffect(() => {
    const own = element.current;
    own?.focus({ preventScroll: true });
    return () => {
      if (document.activeElement !== own) return;
      // After this update of the page: the opener may be disabled until it is through (a film base
      // being picked holds its panel).
      queueMicrotask(() => {
        // Still in the page: React's strict mode only ran the effect twice.
        if (own?.isConnected) return;
        if (opener instanceof HTMLElement && opener.isConnected) {
          opener.focus({ preventScroll: true });
        }
      });
    };
  }, [opener]);

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const move = MOVES[event.key];
    if (move) {
      const step = event.shiftKey ? PICK_BIG_STEP : PICK_STEP;
      const next = { x: clamp01(at.x + move[0] * step), y: clamp01(at.y + move[1] * step) };
      setAt(next);
      announce(t('develop.pickerAt', { x: Math.round(next.x * 100), y: Math.round(next.y * 100) }));
    } else if (event.key === 'Enter' || event.key === ' ') {
      const region = clickRegion(
        { x: at.x * picture.width, y: at.y * picture.height },
        { left: 0, top: 0, ...picture },
      );
      if (region) onPick(region);
    } else if (event.key === 'Escape') {
      onCancel();
    } else {
      return;
    }
    event.preventDefault();
    event.stopPropagation();
  };

  return (
    // A point moved with the arrow keys has no standard widget role; the application role is the
    // one that says the element handles those keys itself.
    // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- see above
    <div
      ref={element}
      className={styles.pickCursor}
      style={style}
      role="application"
      // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- as above
      tabIndex={0}
      aria-label={t('develop.picker')}
      onKeyDown={onKeyDown}
    >
      <span
        className={styles.pickMarker}
        style={{ left: `${at.x * 100}%`, top: `${at.y * 100}%` }}
        data-testid="pick-marker"
        aria-hidden="true"
      />
    </div>
  );
}
