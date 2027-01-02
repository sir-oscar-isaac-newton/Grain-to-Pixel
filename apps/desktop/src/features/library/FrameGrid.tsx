import { useVirtualizer } from '@tanstack/react-virtual';
import { StatusBadge } from '@gtp/ui';
import {
  memo,
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MouseEvent as ReactMouseEvent,
  type RefObject,
} from 'react';
import { useTranslation } from 'react-i18next';
import type { FrameFlag, FrameSummary } from '../../shared/ipc';
import styles from './library.module.css';
import { exportState } from './export-state';
import { keepRendered } from './keep-rendered';
import {
  CELL_GAP,
  GRID_MARGIN,
  columnsFor,
  rangeBetween,
  rootFontSize,
  rowHeightFor,
  targetIndex,
} from './grid-navigation';
import { useLibraryStore } from './library-store';
import { useFrames, type PageFetcher } from './use-frames';
import { useThumbnail } from './use-thumbnail';

/** Rows drawn beyond each end of what is in view. */
const OVERSCAN = 3;

/** The width of an element, kept up to date as it is resized. */
function useElementWidth(ref: RefObject<HTMLElement | null>): number {
  const [width, setWidth] = useState(0);
  useLayoutEffect(() => {
    const element = ref.current;
    if (!element) return;
    const read = () => setWidth(element.clientWidth);
    read();
    if (typeof ResizeObserver === 'undefined') return;
    const observer = new ResizeObserver(read);
    observer.observe(element);
    return () => observer.disconnect();
  }, [ref]);
  return width;
}

export const cellId = (frameId: string) => `frame-cell-${frameId}`;

interface CellProps {
  frame: FrameSummary;
  index: number;
  selected: boolean;
  focused: boolean;
  rollName: string | null;
}

const FrameCell = memo(function FrameCell({
  frame,
  index,
  selected,
  focused,
  rollName,
}: CellProps) {
  const { t } = useTranslation();
  const thumbnail = useThumbnail(frame.id, frame.has_thumb);
  const exported = exportState(frame);
  return (
    <div
      id={cellId(frame.id)}
      role="gridcell"
      aria-selected={selected}
      data-index={index}
      data-focused={focused ? 'true' : undefined}
      data-flag={frame.flag}
      className={styles.cell}
    >
      <div className={styles.thumb}>
        {frame.flag !== 'none' && (
          <span
            className={styles.flagMark}
            data-flag={frame.flag}
            role="img"
            aria-label={t(`library.flag.${frame.flag}`)}
          >
            {frame.flag === 'pick' ? '✓' : '✕'}
          </span>
        )}
        {exported !== 'never' && (
          <span
            className={styles.exportMark}
            data-state={exported}
            role="img"
            aria-label={t(`library.exportState.${exported}`)}
          >
            {exported === 'stale' ? '↻' : '↑'}
          </span>
        )}
        {thumbnail.status === 'ready' ? (
          <img src={thumbnail.url} alt="" draggable={false} className={styles.image} />
        ) : thumbnail.status === 'loading' ? (
          <span className={styles.loading} aria-hidden="true" />
        ) : (
          <StatusBadge tone="warn">{t('library.noPreview')}</StatusBadge>
        )}
      </div>
      <div className={styles.caption}>
        <span>{t('library.frameLabel', { n: frame.index_in_roll })}</span>
        {frame.edited_at && <StatusBadge tone="ok">{t('library.grid.edited')}</StatusBadge>}
      </div>
      {rollName && <div className={styles.captionRoll}>{rollName}</div>}
    </div>
  );
});

interface FrameGridProps {
  /** Loads one page of the frames to show. */
  fetchPage: PageFetcher;
  /** Names the query: a new key starts the grid over. */
  queryKey: string;
  /** Shown when there are no frames. */
  emptyText: string;
  /** Show each frame's roll under it (when frames of several rolls are listed). */
  showRoll: boolean;
  /** Told how many frames match, once known (null while a new query loads). */
  onTotal?: (total: number | null) => void;
  /** Called when a frame is opened (double-click, or Enter on the focused frame). */
  onOpen?: (frame: FrameSummary, index: number) => void;
  /** Called when Delete is pressed with frames selected. */
  onDelete?: () => void;
  /** Called with the flag when P (pick), X (reject) or U (clear) is pressed with frames selected. */
  onFlag?: (flag: FrameFlag) => void;
}

/** The flag a key sets, without modifier keys; undefined for any other key. */
function flagForKey(event: KeyboardEvent<HTMLElement>): FrameFlag | undefined {
  if (event.ctrlKey || event.metaKey || event.altKey || event.shiftKey) return undefined;
  switch (event.key.toLowerCase()) {
    case 'p':
      return 'pick';
    case 'x':
      return 'reject';
    case 'u':
      return 'none';
    default:
      return undefined;
  }
}

/** True when the event comes from a field the user may be typing in. */
function isTyping(target: EventTarget): boolean {
  return (
    target instanceof HTMLElement &&
    (target.isContentEditable || ['INPUT', 'TEXTAREA', 'SELECT'].includes(target.tagName))
  );
}

/**
 * Frames as a grid of thumbnails. Only the rows on screen exist in the page, and frames load a page
 * at a time as the grid scrolls. Click, Shift-click and Ctrl/Cmd-click select; the arrow keys,
 * `[` and `]`, Home, End and the page keys move, with Shift extending the selection.
 */
export function FrameGrid({
  fetchPage,
  queryKey,
  emptyText,
  showRoll,
  onTotal,
  onOpen,
  onDelete,
  onFlag,
}: FrameGridProps) {
  const { t } = useTranslation();
  const revision = useLibraryStore((s) => s.revision);
  const selected = useLibraryStore((s) => s.selected);
  const setSelected = useLibraryStore((s) => s.setSelected);
  const rolls = useLibraryStore((s) => s.rolls);
  const frames = useFrames(fetchPage, queryKey, revision);
  const { total, ensure, load, frameAt } = frames;
  const reportTotal = frames.loading || frames.error ? null : total;
  useEffect(() => onTotal?.(reportTotal), [onTotal, reportTotal]);

  const scrollRef = useRef<HTMLDivElement>(null);
  const width = useElementWidth(scrollRef);
  const columns = columnsFor(width - 2 * GRID_MARGIN);
  const rowCount = Math.ceil(total / columns);
  const [focus, setFocus] = useState(0);
  const anchor = useRef(0);
  /** What the first click of a series hit. */
  const firstClick = useRef<{ frame: FrameSummary; index: number } | null>(null);
  // A series that starts outside the grid (on a banner that then goes) hit no frame, and after a
  // key, a scroll or a change of window the user means what is under the pointer now.
  useEffect(() => {
    const forget = (event: Event) => {
      if (event instanceof MouseEvent && event.type === 'click' && event.detail > 1) return;
      firstClick.current = null;
    };
    const types = ['click', 'keydown', 'wheel'];
    for (const type of types)
      window.addEventListener(type, forget, { capture: true, passive: true });
    // Without `capture`, so that only the window's own blur counts.
    window.addEventListener('blur', forget);
    return () => {
      for (const type of types) window.removeEventListener(type, forget, { capture: true });
      window.removeEventListener('blur', forget);
    };
  }, []);
  const focusRow = Math.floor(focus / columns);
  // The row of the focused frame stays in the page, however far the grid is scrolled.
  const rowHeight = rowHeightFor(rootFontSize());
  const virtualizer = useVirtualizer({
    count: rowCount,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => rowHeight,
    overscan: OVERSCAN,
    rangeExtractor: keepRendered(focusRow),
  });
  // The virtualizer remembers the sizes: measure again when the text size changed.
  useLayoutEffect(() => virtualizer.measure(), [virtualizer, rowHeight]);
  const visible = virtualizer.getVirtualItems();
  // What is in view (the focused row may be far from it, so it is not counted here).
  const firstRow = Math.max(0, (virtualizer.range?.startIndex ?? 0) - OVERSCAN);
  const lastRow = Math.max(
    0,
    Math.min(rowCount - 1, (virtualizer.range?.endIndex ?? 0) + OVERSCAN),
  );
  const pageRows = Math.max(
    1,
    Math.floor((scrollRef.current?.clientHeight ?? rowHeight) / rowHeight),
  );

  // Load what is on screen.
  useEffect(() => {
    if (total > 0) ensure(firstRow * columns, (lastRow + 1) * columns - 1);
  }, [ensure, total, firstRow, lastRow, columns]);
  useEffect(() => {
    if (focus < total) ensure(focus, focus);
  }, [ensure, total, focus]);

  useEffect(() => {
    setFocus(0);
    anchor.current = 0;
  }, [queryKey]);
  // Frames that were deleted: the focus stays on the last one left.
  useEffect(() => {
    if (total > 0 && focus >= total) setFocus(total - 1);
    if (total > 0 && anchor.current >= total) anchor.current = total - 1;
  }, [total, focus]);

  const rollNames = useMemo(() => new Map(rolls.map((r) => [r.id, r.name])), [rolls]);

  /** Selects positions `a` to `b`, loading their pages first; `keep` stays selected too. */
  const selectBetween = useCallback(
    async (a: number, b: number, keep?: ReadonlySet<string>) => {
      const [lo, hi] = rangeBetween(a, b);
      const list = await load(lo, hi);
      setSelected([...(keep ?? []), ...list.map((f) => f.id)]);
    },
    [load, setSelected],
  );

  const toggle = useCallback(
    (id: string) => {
      const next = new Set(selected);
      if (!next.delete(id)) next.add(id);
      setSelected(next);
    },
    [selected, setSelected],
  );

  const onClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const cell = (event.target as HTMLElement).closest<HTMLElement>('[data-index]');
    const index = Number(cell?.dataset.index);
    const frame = cell ? frameAt(index) : undefined;
    // `detail` counts the clicks of a series: 2 is the second half of a double-click.
    if (event.detail <= 1) firstClick.current = frame ? { frame, index } : null;
    // Another frame in the same series means the grid moved under the pointer: not meant.
    else if (firstClick.current && frame?.id !== firstClick.current.frame.id) return;
    if (!frame) return;
    setFocus(index);
    if (event.shiftKey) {
      void selectBetween(anchor.current, index);
    } else if (event.ctrlKey || event.metaKey) {
      toggle(frame.id);
      anchor.current = index;
    } else {
      setSelected([frame.id]);
      anchor.current = index;
    }
  };

  const onDoubleClick = (event: ReactMouseEvent<HTMLDivElement>) => {
    const cell = (event.target as HTMLElement).closest<HTMLElement>('[data-index]');
    const index = Number(cell?.dataset.index);
    const frame = cell ? frameAt(index) : undefined;
    const meant = firstClick.current ?? (frame ? { frame, index } : null);
    if (meant) onOpen?.(meant.frame, meant.index);
  };

  const onKeyDown = (event: KeyboardEvent<HTMLDivElement>) => {
    if (isTyping(event.target)) return;
    const ctrl = event.ctrlKey || event.metaKey;
    if (event.key === 'Enter' && onOpen) {
      const frame = frameAt(focus);
      if (frame) {
        event.preventDefault();
        onOpen(frame, focus);
      }
      return;
    }
    if (event.key === 'Delete' && onDelete) {
      if (selected.size > 0) {
        event.preventDefault();
        onDelete();
      }
      return;
    }
    const flag = onFlag ? flagForKey(event) : undefined;
    if (flag) {
      if (selected.size > 0) {
        event.preventDefault();
        onFlag?.(flag);
      }
      return;
    }
    if (ctrl && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      if (total > 0) void selectBetween(0, total - 1);
      return;
    }
    if (event.key === 'Escape') {
      setSelected([]);
      return;
    }
    if (event.key === ' ') {
      event.preventDefault();
      const frame = frameAt(focus);
      if (frame) {
        toggle(frame.id);
        anchor.current = focus;
      }
      return;
    }
    const target = targetIndex(event.key, focus, { columns, total, ctrl, pageRows });
    if (target === null) return;
    event.preventDefault();
    setFocus(target);
    virtualizer.scrollToIndex(Math.floor(target / columns));
    if (event.shiftKey) {
      void selectBetween(anchor.current, target);
    } else if (!ctrl) {
      // Moving selects the frame it lands on; with Ctrl the selection is left alone.
      anchor.current = target;
      void load(target, target).then(([frame]) => {
        if (frame) setSelected([frame.id]);
      });
    }
  };

  const focused = frameAt(focus);
  const message = frames.error ? (
    <p role="alert">{t('library.grid.loadError', { message: frames.error })}</p>
  ) : !frames.loading && total === 0 ? (
    <p className={styles.empty}>{emptyText}</p>
  ) : null;
  // The scroller always exists, so its width is measured from the start, also for a roll that is
  // empty now and gets frames later.
  return (
    <div ref={scrollRef} className={styles.scroller}>
      {message}
      {!message && (
        <div
          role="grid"
          tabIndex={0}
          aria-label={t('library.grid.label')}
          aria-rowcount={rowCount}
          aria-colcount={columns}
          aria-multiselectable="true"
          aria-activedescendant={focused ? cellId(focused.id) : undefined}
          aria-busy={frames.loading}
          className={styles.grid}
          style={{ height: virtualizer.getTotalSize() }}
          onClick={onClick}
          onDoubleClick={onDoubleClick}
          onKeyDown={onKeyDown}
        >
          {visible.map((row) => {
            const start = row.index * columns;
            const count = Math.min(columns, total - start);
            return (
              <div
                key={row.key}
                role="row"
                aria-rowindex={row.index + 1}
                className={styles.row}
                style={{
                  transform: `translateY(${row.start}px)`,
                  height: rowHeight - CELL_GAP,
                  gridTemplateColumns: `repeat(${columns}, minmax(0, 1fr))`,
                }}
              >
                {Array.from({ length: count }, (_, n) => {
                  const index = start + n;
                  const frame = frameAt(index);
                  return frame ? (
                    <FrameCell
                      key={frame.id}
                      frame={frame}
                      index={index}
                      selected={selected.has(frame.id)}
                      focused={index === focus}
                      rollName={showRoll ? (rollNames.get(frame.roll_id) ?? null) : null}
                    />
                  ) : (
                    <div
                      key={`pending-${index}`}
                      role="gridcell"
                      aria-busy="true"
                      data-focused={index === focus}
                      className={styles.cell}
                    />
                  );
                })}
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
