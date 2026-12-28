import { useId, useRef, type KeyboardEvent } from 'react';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import type { FrameBox } from '../frames';
import { FrameCrop } from './FrameCrop';

interface Props {
  url: string;
  stripWidth: number;
  stripHeight: number;
  boxes: FrameBox[];
  active: number;
  ticked: readonly number[];
  scanned: readonly number[];
  locked: boolean;
  onActive: (n: number) => void;
  onToggle: (n: number) => void;
}

/** The height of a small picture. */
const PICTURE_HEIGHT = 64;

/**
 * A small picture and a tick for every frame. They are one tab stop, so that Tab does not walk
 * through 40 of them: the arrows move between the ticks, Space ticks.
 */
export function FramePictures(props: Props) {
  const { boxes, active, ticked, scanned, locked } = props;
  const { t } = useTranslation();
  const hint = useId();
  const inputs = useRef(new Map<number, HTMLInputElement>());

  const onKeyDown = (n: number) => (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.altKey || event.ctrlKey || event.metaKey) return;
    const { key } = event;
    const to =
      key === 'ArrowLeft' || key === 'ArrowUp'
        ? n - 1
        : key === 'ArrowRight' || key === 'ArrowDown'
          ? n + 1
          : key === 'Home'
            ? 1
            : key === 'End'
              ? boxes.length
              : null;
    if (to === null) return;
    event.preventDefault();
    inputs.current.get(Math.min(boxes.length, Math.max(1, to)))?.focus();
  };

  return (
    <>
      <p id={hint} className={styles.muted}>
        {t('import.scanner.picturesHint')}
      </p>
      <div
        className={styles.pictures}
        role="group"
        aria-label={t('import.scanner.pictures')}
        aria-describedby={hint}
      >
        {boxes.map((box) => (
          <label key={box.n} className={styles.picture} data-active={box.n === active || undefined}>
            <FrameCrop
              url={props.url}
              stripWidth={props.stripWidth}
              stripHeight={props.stripHeight}
              box={box}
              height={PICTURE_HEIGHT}
            />
            <span>
              <input
                ref={(input) => {
                  if (input) inputs.current.set(box.n, input);
                  else inputs.current.delete(box.n);
                }}
                type="checkbox"
                tabIndex={box.n === active ? 0 : -1}
                checked={ticked.includes(box.n)}
                disabled={locked}
                onFocus={() => props.onActive(box.n)}
                onChange={() => props.onToggle(box.n)}
                onKeyDown={onKeyDown(box.n)}
              />{' '}
              {t('import.scanner.strip.frame', { n: box.n })}
            </span>
            {scanned.includes(box.n) && (
              <span className={styles.muted}>{t('import.scanner.strip.scanned')}</span>
            )}
          </label>
        ))}
      </div>
    </>
  );
}
