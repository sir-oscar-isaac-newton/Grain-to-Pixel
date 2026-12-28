import { useEffect, useId, useRef, type KeyboardEvent, type PointerEvent } from 'react';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import type { FrameBox } from '../frames';

/** A press that moves less than this is a click, not a drag, in screen pixels. */
const DRAG_FROM_PX = 3;

interface Props {
  url: string;
  stripWidth: number;
  stripHeight: number;
  boxes: FrameBox[];
  active: number;
  ticked: readonly number[];
  scanned: readonly number[];
  /** The scanner says where the frames are, so they can be moved. */
  movable: boolean;
  locked: boolean;
  /** The name of frame `n` for a screen reader. */
  nameOf: (n: number) => string;
  describedBy: string;
  onActive: (n: number) => void;
  onToggle: (n: number) => void;
  /** Moves by one step of the keys: -1 towards the start, 1 towards the end. */
  onStep: (direction: -1 | 1) => void;
  /** A drag of frame `n` is `columns` strip pixels from where it started. */
  onDrag: (n: number, columns: number) => void;
  /** The drag of frame `n` ended; `keep` is false when it was called off. */
  onDrop: (n: number, keep: boolean) => void;
}

/**
 * The strip with a box at each frame. The boxes are one list box, and one tab stop: the arrows
 * choose a frame, Space ticks it, Shift with an arrow moves it. A click chooses a frame and a drag
 * moves it. The picture lies under the list box, as a list box may hold only options.
 */
export function FrameStrip(props: Props) {
  const { url, stripWidth, stripHeight, boxes, active, ticked, scanned, movable, locked } = props;
  const { t } = useTranslation();
  const id = useId();
  const scroll = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const track = useRef<HTMLDivElement>(null);
  const drag = useRef<{ n: number; x: number; moving: boolean } | null>(null);
  const optionId = (n: number) => `${id}-${n}`;
  const box = boxes[active - 1];
  const left = box?.left ?? 0;
  const width = box?.width ?? 0;

  // The active box is kept in view. When it moves while out of sight the user is looking at other
  // frames, so the strip stays there.
  const before = useRef({ active: 0, left: 0, width: 0 });
  useEffect(() => {
    const element = scroll.current;
    const was = before.current;
    before.current = { active, left, width };
    if (!element || drag.current) return;
    const inSight =
      was.left + was.width > element.scrollLeft &&
      was.left < element.scrollLeft + element.clientWidth;
    if (was.active === active && !inSight && document.activeElement !== list.current) return;
    if (document.activeElement === list.current) {
      // jsdom has no scrollIntoView.
      document
        .getElementById(`${id}-${active}`)
        ?.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
      // With the focus elsewhere only the strip scrolls, so the page does not jump.
    } else if (left < element.scrollLeft) {
      element.scrollLeft = left;
    } else if (left + width > element.scrollLeft + element.clientWidth) {
      element.scrollLeft = left + width - element.clientWidth;
    }
  }, [id, active, left, width]);

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    // Alt and an arrow are the guide's Back and Next.
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const { key } = event;
    if (key === ' ') {
      event.preventDefault();
      if (!locked) props.onToggle(active);
      return;
    }
    const to =
      key === 'ArrowLeft'
        ? active - 1
        : key === 'ArrowRight'
          ? active + 1
          : key === 'Home'
            ? 1
            : key === 'End'
              ? boxes.length
              : null;
    if (to === null) return;
    event.preventDefault();
    if (event.shiftKey && (key === 'ArrowLeft' || key === 'ArrowRight')) {
      if (movable && !locked) props.onStep(key === 'ArrowLeft' ? -1 : 1);
      return;
    }
    props.onActive(Math.min(boxes.length, Math.max(1, to)));
  };

  const down = (n: number) => (event: PointerEvent<HTMLElement>) => {
    if (event.button !== 0) return;
    // The list keeps the focus, and the picture is not dragged away as a file.
    event.preventDefault();
    list.current?.focus({ preventScroll: true });
    props.onActive(n);
    if (!movable || locked) return;
    event.currentTarget.setPointerCapture?.(event.pointerId);
    drag.current = { n, x: event.clientX, moving: false };
  };
  const move = (event: PointerEvent<HTMLElement>) => {
    const started = drag.current;
    if (!started) return;
    const dx = event.clientX - started.x;
    if (!started.moving && Math.abs(dx) < DRAG_FROM_PX) return;
    started.moving = true;
    const drawn = track.current?.getBoundingClientRect().width;
    props.onDrag(started.n, drawn ? (dx * stripWidth) / drawn : dx);
  };
  const end = (keep: boolean) => () => {
    const started = drag.current;
    drag.current = null;
    if (started?.moving) props.onDrop(started.n, keep);
  };

  return (
    <div ref={scroll} className={styles.stripScroll}>
      <div ref={track} className={styles.stripTrack} data-keep-colours>
        <img
          src={url}
          width={stripWidth}
          height={stripHeight}
          draggable={false}
          alt={t('import.scanner.previewAlt', { count: boxes.length })}
        />
        <div
          ref={list}
          className={styles.stripBoxes}
          role="listbox"
          tabIndex={0}
          aria-label={t('import.scanner.strip.label')}
          aria-describedby={props.describedBy}
          aria-multiselectable="true"
          aria-orientation="horizontal"
          aria-readonly={locked || undefined}
          aria-activedescendant={box ? optionId(active) : undefined}
          onKeyDown={onKeyDown}
        >
          {boxes.map(({ n, left: x, width: w }) => (
            // The keys are the list box's: it has the focus and says which option is active.
            // eslint-disable-next-line jsx-a11y/click-events-have-key-events -- see above
            <div
              key={n}
              id={optionId(n)}
              className={
                movable && !locked ? `${styles.frameBox} ${styles.movable}` : styles.frameBox
              }
              role="option"
              tabIndex={-1}
              aria-selected={ticked.includes(n)}
              aria-label={props.nameOf(n)}
              data-active={n === active || undefined}
              style={{ left: x, width: w }}
              onClick={() => props.onActive(n)}
              onPointerDown={down(n)}
              onPointerMove={move}
              onPointerUp={end(true)}
              onPointerCancel={end(false)}
            >
              <span className={styles.frameNumber} aria-hidden="true">
                {n}
                {scanned.includes(n) && ` ${t('import.scanner.strip.scanned')}`}
              </span>
            </div>
          ))}
        </div>
      </div>
    </div>
  );
}
