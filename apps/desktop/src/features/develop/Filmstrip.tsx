import { useVirtualizer } from '@tanstack/react-virtual';
import { memo, useEffect, useRef, useState, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import { StatusBadge } from '@gtp/ui';
import type { FrameSummary } from '../../shared/ipc';
import { keepRendered } from '../library/keep-rendered';
import type { Frames } from '../library/use-frames';
import { useThumbnail } from '../library/use-thumbnail';
import styles from './develop.module.css';

/** Width of one frame in the strip, with its gap. */
export const ITEM_WIDTH = 104;
/** Frames drawn beyond each end of what is in view. */
const OVERSCAN = 4;

export const optionId = (frameId: string) => `filmstrip-${frameId}`;

interface ItemProps {
  frame: FrameSummary;
  index: number;
  current: boolean;
  /** The frame compared with (marked by its border and its name). */
  reference: boolean;
  /** The frame the arrow keys are on while one is being chosen. */
  active: boolean;
  onOpen: (frame: FrameSummary, index: number) => void;
}

const Item = memo(function Item({ frame, index, current, reference, active, onOpen }: ItemProps) {
  const { t } = useTranslation();
  const thumbnail = useThumbnail(frame.id, frame.has_thumb);
  return (
    <div
      id={optionId(frame.id)}
      role="option"
      aria-selected={current}
      aria-label={
        reference
          ? t('develop.filmstrip.referenceLabel', { n: frame.index_in_roll })
          : t('library.frameLabel', { n: frame.index_in_roll })
      }
      tabIndex={-1}
      data-active={active || undefined}
      className={`${styles.item} ${reference ? styles.itemReference : ''}`}
      onClick={() => onOpen(frame, index)}
      onKeyDown={(event) => {
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          onOpen(frame, index);
        }
      }}
    >
      <div className={styles.itemThumb}>
        {thumbnail.status === 'ready' ? (
          <img src={thumbnail.url} alt="" draggable={false} className={styles.itemImage} />
        ) : thumbnail.status === 'loading' ? (
          <span className={styles.itemLoading} aria-hidden="true" />
        ) : (
          <StatusBadge tone="warn">{t('library.noPreview')}</StatusBadge>
        )}
      </div>
      <span className={styles.itemNumber} aria-hidden="true">
        {frame.index_in_roll}
      </span>
    </div>
  );
});

interface FilmstripProps {
  /** The frames of the Library's current view. */
  frames: Frames;
  /** The open frame. */
  currentId: string | null;
  currentIndex: number;
  /** The frame compared with, if any. */
  referenceId?: string | null;
  /**
   * A frame is being chosen (compare mode waits for its reference): the arrow keys then only move
   * over the frames, and Enter or Space chooses the one they are on.
   */
  choosing?: boolean;
  onOpen: (frame: FrameSummary, index: number) => void;
  /** Moves by this many frames (negative: back). */
  onStep: (delta: number) => void;
}

/**
 * The frames of the Library's current view in a row, the open one marked. Only the frames in view
 * exist in the page; the rest load as the strip scrolls. `[` and `]` (handled by the view) and the
 * arrow keys, Home and End on the strip move through it.
 */
export function Filmstrip({
  frames,
  currentId,
  currentIndex,
  referenceId = null,
  choosing = false,
  onOpen,
  onStep,
}: FilmstripProps) {
  const { t } = useTranslation();
  const scrollRef = useRef<HTMLDivElement>(null);
  const { total, ensure, frameAt } = frames;
  // Where the arrow keys are while a frame is being chosen; they start on the open one.
  const [moved, setMoved] = useState<number | null>(null);
  useEffect(() => setMoved(null), [choosing, currentIndex]);
  const activeIndex = choosing && moved !== null ? moved : currentIndex;

  // The frame the strip's focus is on stays in the page, however far the strip is scrolled.
  const virtualizer = useVirtualizer({
    count: total,
    horizontal: true,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ITEM_WIDTH,
    overscan: OVERSCAN,
    rangeExtractor: keepRendered(activeIndex),
  });
  const visible = virtualizer.getVirtualItems();
  const first = Math.max(0, (virtualizer.range?.startIndex ?? 0) - OVERSCAN);
  const last = Math.min(total - 1, (virtualizer.range?.endIndex ?? 0) + OVERSCAN);

  useEffect(() => {
    if (total > 0) ensure(first, last);
  }, [ensure, total, first, last]);
  useEffect(() => {
    if (activeIndex >= 0 && activeIndex < total) ensure(activeIndex, activeIndex);
  }, [ensure, total, activeIndex]);

  // Keep the open frame in view when it changes (also when it is far from the strip's position),
  // and the frame the arrow keys are on.
  useEffect(() => {
    if (activeIndex >= 0 && activeIndex < total) {
      virtualizer.scrollToIndex(activeIndex, { align: 'auto' });
    }
  }, [activeIndex, total, virtualizer]);
  const activeId = choosing && moved !== null ? (frameAt(activeIndex)?.id ?? null) : currentId;

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
    if (choosing && (event.key === 'Enter' || event.key === ' ')) {
      event.preventDefault();
      const frame = frameAt(activeIndex);
      if (frame) onOpen(frame, activeIndex);
      return;
    }
    const to =
      event.key === 'ArrowLeft'
        ? activeIndex - 1
        : event.key === 'ArrowRight'
          ? activeIndex + 1
          : event.key === 'Home'
            ? 0
            : event.key === 'End'
              ? total - 1
              : null;
    if (to === null) return;
    event.preventDefault();
    if (to < 0 || to >= total || to === activeIndex) return;
    if (choosing) setMoved(to);
    else onStep(to - activeIndex);
  };

  return (
    <div
      ref={scrollRef}
      role="listbox"
      tabIndex={0}
      aria-label={t('develop.filmstrip.label')}
      aria-orientation="horizontal"
      aria-activedescendant={activeId ? optionId(activeId) : undefined}
      className={styles.strip}
      onKeyDown={onKeyDown}
    >
      <div className={styles.stripTrack} style={{ width: virtualizer.getTotalSize() }}>
        {visible.map((item) => {
          const frame = frameAt(item.index);
          return frame ? (
            <div
              key={frame.id}
              className={styles.stripSlot}
              style={{ transform: `translateX(${item.start}px)`, width: ITEM_WIDTH }}
            >
              <Item
                frame={frame}
                index={item.index}
                current={frame.id === currentId}
                reference={frame.id === referenceId}
                active={choosing && frame.id === activeId}
                onOpen={onOpen}
              />
            </div>
          ) : null;
        })}
      </div>
    </div>
  );
}
