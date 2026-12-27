import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import { announce } from '../../../../shared/announce/announce';
import styles from '../../import.module.css';
import { MAX_FRAMES } from '../frames';
import { useScan } from '../ScanProvider';

/** The Frames box, which says the same as the ticks, with Tick all and Tick none. */
export function FrameChoice() {
  const { t } = useTranslation();
  const id = useId();
  const scan = useScan();
  const { listProblem: problem, framesLocked: locked } = scan;
  return (
    <>
      <div className={styles.row}>
        <label className={styles.field}>
          {t('import.scanner.frames')}
          <input
            type="text"
            autoComplete="off"
            spellCheck={false}
            value={scan.listText}
            disabled={locked}
            aria-invalid={problem ? true : undefined}
            aria-describedby={problem ? `${id}-hint ${id}-problem` : `${id}-hint`}
            onChange={(e) => scan.setList(e.target.value)}
          />
        </label>
        <button
          type="button"
          disabled={locked}
          onClick={() => {
            scan.tickAll();
            announce(t('import.scanner.say.ticked', { count: scan.total }));
          }}
        >
          {t('import.scanner.tickAll')}
        </button>
        <button
          type="button"
          disabled={locked}
          onClick={() => {
            scan.tickNone();
            announce(t('import.scanner.say.noneTicked'));
          }}
        >
          {t('import.scanner.tickNone')}
        </button>
      </div>
      <p id={`${id}-hint`} className={styles.muted}>
        {t('import.scanner.framesHint')}
      </p>
      {problem && (
        <p id={`${id}-problem`} className={styles.problem}>
          {t(problem.key, { count: problem.count, max: MAX_FRAMES })}
        </p>
      )}
    </>
  );
}
