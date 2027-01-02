import { useTranslation } from 'react-i18next';
import { FrameNote } from './FrameNote';
import styles from './library.module.css';
import { useLibraryStore } from './library-store';
import { SelectionTags } from './SelectionTags';

/**
 * What belongs to the selection: its count, its tags and the note of a single frame. It sits under
 * the grid, always there at one height, so that selecting a frame never moves the frames.
 */
export function SelectionBar() {
  const { t } = useTranslation();
  const selected = useLibraryStore((s) => s.selected);
  const count = selected.size;
  const onlySelected = count === 1 ? [...selected][0] : undefined;

  return (
    <div className={styles.selectionBar}>
      <div className={styles.selectionSummary}>
        {/* Always there: a live region that appears with its text is not read out. */}
        <span className={styles.selectionCount} aria-live="polite">
          {count > 0 && t('library.grid.selected', { count })}
        </span>
        {count === 0 && <p className={styles.hint}>{t('library.selectionBar.hint')}</p>}
      </div>
      {count > 0 && <SelectionTags />}
      {onlySelected && <FrameNote key={onlySelected} frameId={onlySelected} />}
    </div>
  );
}
