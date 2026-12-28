import { useEffect, useId, useMemo, useRef, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { announce } from '../../../../shared/announce/announce';
import type { RollFraming, RollPreviewImage } from '../../../../shared/ipc';
import styles from '../../import.module.css';
import {
  addressStep,
  frameBoxes,
  heldCount,
  jpegUrl,
  KEY_STEP,
  movedBy,
  moveFrame,
  NO_CORRECTIONS,
  resetFrame,
  setSpacing,
  shiftAll,
  shownTop,
  type Corrections,
} from '../frames';
import { useScan } from '../ScanProvider';
import { FrameCrop } from './FrameCrop';
import { FrameMoves } from './FrameMoves';
import { FramePictures } from './FramePictures';
import { FrameStrip } from './FrameStrip';
import { formatMm, movedWords } from './frame-words';

/** How long the keys rest before the new place is read out. */
export const ANNOUNCE_AFTER_MS = 500;
/** How much film is shown beside the enlarged frame, as a share of its width. */
const AROUND = 0.15;

/** Corrections to make, and what is said once they are made. */
interface Move {
  next: Corrections;
  words: string;
}

/** Reads a line out: at once, or once nothing newer has come for a moment. */
function useSpoken() {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  return {
    now: (text: string) => {
      clearTimeout(timer.current);
      announce(text);
    },
    later: (text: string) => {
      clearTimeout(timer.current);
      timer.current = setTimeout(() => announce(text), ANNOUNCE_AFTER_MS);
    },
  };
}

/** The previewed roll: the strip with its frames, the move controls and the pictures. */
export function FrameEditor({ preview }: { preview: RollPreviewImage }) {
  const { t, i18n } = useTranslation();
  const caption = useId();
  const scan = useScan();
  const { corrections, moveMode, activeFrame: active, framesLocked: locked, frames } = scan;
  const framing = preview.framing ?? null;
  const url = useMemo(() => jpegUrl(preview.strip_jpeg), [preview.strip_jpeg]);
  // A drag stays here until the pointer is released, so the scan state is not changed on the way.
  // The ref holds it for the release, which can come before the last move is drawn.
  const [draft, setDraftState] = useState<Move | null>(null);
  const dragged = useRef<Move | null>(null);
  const setDraft = (move: Move | null) => {
    dragged.current = move;
    setDraftState(move);
  };
  const spoken = useSpoken();
  const shown = draft?.next ?? corrections;
  const boxes = frameBoxes(preview, shown);
  const box = boxes[active - 1];
  const scanned = scan.scanned ?? [];
  const size = { url, stripWidth: preview.strip_width, stripHeight: preview.strip_height };

  const nameOf = (n: number) =>
    [
      t('import.scanner.strip.frame', { n }),
      scanned.includes(n) ? t('import.scanner.strip.scanned') : null,
      framing ? movedWords(t, i18n.language, movedBy(framing, shown, n)) : null,
    ]
      .filter(Boolean)
      .join(t('import.scanner.strip.separator'));

  const withHeld = (film: RollFraming, text: string, next: Corrections) => {
    const count = heldCount(film, next);
    return count > 0 ? `${text} ${t('import.scanner.say.held', { count })}` : text;
  };

  const frameMove = (film: RollFraming, n: number, top: number): Move => {
    const next = moveFrame(film, corrections, n, top);
    const now = shownTop(film, next, n);
    const moved = movedWords(t, i18n.language, movedBy(film, next, n));
    const words =
      now < top
        ? t('import.scanner.say.atEnd', { n })
        : now > top
          ? t('import.scanner.say.atStart', { n })
          : moved
            ? t('import.scanner.say.frameMoved', { n, moved })
            : t('import.scanner.say.frameFound', { n });
    return { next, words };
  };

  const allMove = (film: RollFraming, shift: number): Move => {
    const next = shiftAll(corrections, shift);
    const moved = movedWords(t, i18n.language, next.shift);
    const words = moved
      ? t('import.scanner.say.allMoved', { moved })
      : t('import.scanner.say.allUnmoved');
    return { next, words: withHeld(film, words, next) };
  };

  const spacingMove = (film: RollFraming, value: number): Move => {
    const next = setSpacing(corrections, value);
    const mm = formatMm(i18n.language, next.spacing);
    const words =
      next.spacing > 0
        ? t('import.scanner.say.wider', { mm })
        : next.spacing < 0
          ? t('import.scanner.say.closer', { mm })
          : t('import.scanner.say.spacingAsFound');
    return { next, words: withHeld(film, words, next) };
  };

  /** A move of the active frame or of all of them by `delta` addresses from where they are. */
  const moveBy = (film: RollFraming, n: number, delta: number) =>
    moveMode === 'all'
      ? allMove(film, corrections.shift + delta)
      : frameMove(film, n, shownTop(film, corrections, n) + delta);

  const apply = (move: Move) => {
    scan.setCorrections(move.next);
    spoken.later(move.words);
  };

  return (
    <div className={styles.editor}>
      <FrameStrip
        {...size}
        boxes={boxes}
        active={active}
        ticked={frames}
        scanned={scanned}
        movable={framing !== null}
        locked={locked}
        nameOf={nameOf}
        describedBy={caption}
        onActive={scan.setActiveFrame}
        onToggle={scan.toggleFrame}
        onStep={(direction) => {
          if (framing) apply(moveBy(framing, active, direction * KEY_STEP));
        }}
        onDrag={(n, columns) => {
          if (!framing) return;
          const delta = Math.round(columns * addressStep(framing.column_addresses));
          setDraft(moveBy(framing, n, delta));
        }}
        onDrop={(n, keep) => {
          const move = dragged.current;
          setDraft(null);
          if (!keep || !move) return;
          // Dragged back to where it was, or held at an end all along: nothing changed.
          const { next } = move;
          if (next.shift !== corrections.shift || next.nudges[n] !== corrections.nudges[n]) {
            apply(move);
          }
        }}
      />
      <p id={caption} className={styles.muted}>
        {framing
          ? t('import.scanner.strip.caption', { count: boxes.length })
          : t('import.scanner.strip.captionFixed', { count: boxes.length })}
      </p>

      {framing ? (
        <FrameMoves
          active={active}
          mode={moveMode}
          onMode={scan.setMoveMode}
          distance={moveMode === 'all' ? shown.shift : movedBy(framing, shown, active)}
          spacing={shown.spacing}
          locked={locked}
          onDistance={(addresses) =>
            apply(
              moveMode === 'all'
                ? allMove(framing, addresses)
                : frameMove(framing, active, (framing.frames[active - 1]?.top ?? 0) + addresses),
            )
          }
          onSpacing={(addresses) => apply(spacingMove(framing, addresses))}
          onResetFrame={() => {
            scan.setCorrections(resetFrame(corrections, active));
            spoken.now(t('import.scanner.say.resetOne', { n: active }));
          }}
          onResetAll={() => {
            scan.setCorrections(NO_CORRECTIONS);
            spoken.now(t('import.scanner.say.resetAll'));
          }}
        />
      ) : (
        <p>{t('import.scanner.fixed')}</p>
      )}

      {box && (
        <figure className={styles.enlarged}>
          <FrameCrop
            {...size}
            box={box}
            margin={box.width * AROUND}
            height={Math.min(360, preview.strip_height * 3)}
            label={t('import.scanner.enlarged', { n: active })}
          />
          <figcaption className={styles.muted}>
            {t('import.scanner.strip.frame', { n: active })}
          </figcaption>
        </figure>
      )}

      <FramePictures
        {...size}
        boxes={boxes}
        active={active}
        ticked={frames}
        scanned={scanned}
        locked={locked}
        onActive={scan.setActiveFrame}
        onToggle={scan.toggleFrame}
      />
    </div>
  );
}
