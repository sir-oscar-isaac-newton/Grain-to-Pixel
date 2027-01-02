import { HeldButton } from '@gtp/ui';
import { useTranslation } from 'react-i18next';
import type { Recipe } from '../../../shared/ipc';
import styles from '../develop.module.css';
import {
  PAPER_GRADES,
  TONING_PRESETS,
  splitToneOf,
  toneOf,
  withSplitTone,
  withTone,
  type SplitToneSetting,
  type ToningName,
} from '../recipe-parts';
import { resetPaperGrade, resetSplitTone } from '../recipe-reset';
import { PanelSection } from './PanelSection';
import { SplitToneSliders } from './SplitToneSliders';

const GRADES = [0, 1, 2, 3, 4, 5] as const;
const TONINGS = Object.keys(TONING_PRESETS) as ToningName[];

const sameTone = (a: SplitToneSetting, b: SplitToneSetting) =>
  (Object.keys(b) as Array<keyof SplitToneSetting>).every((key) => a[key] === b[key]);

interface BlackWhiteSectionProps {
  recipe: Recipe;
  /** The library cannot be changed: everything is shown but nothing can be edited. */
  readOnly: boolean;
  /** Something is being done elsewhere in the view. */
  working: boolean;
  /** The automatic recipe: what the toning sliders and "Reset" go back to. */
  auto?: Recipe | null;
  /** The recipe changed; `dragging` while a slider's thumb is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
}

/**
 * Paper grade, shown in place of Colour balance for a black-and-white frame: a set of contrast
 * steps, which are the Light section's contrast.
 */
export function PaperGradePanel({
  recipe,
  readOnly,
  working,
  auto = null,
  onChange,
}: BlackWhiteSectionProps) {
  const { t } = useTranslation();
  const locked = readOnly || working;
  const contrast = toneOf(recipe).contrast;

  return (
    <PanelSection
      title={t('develop.blackWhite.gradeHeading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetPaperGrade(recipe, auto), { dragging: false })}
    >
      <div
        role="group"
        aria-label={t('develop.blackWhite.gradeHeading')}
        aria-describedby="bw-grade-hint"
        className={styles.panelButtons}
      >
        {GRADES.map((grade) => (
          <HeldButton
            key={grade}
            type="button"
            aria-pressed={contrast === PAPER_GRADES[grade]}
            disabled={locked}
            onClick={() =>
              onChange(withTone(recipe, { contrast: PAPER_GRADES[grade] }), { dragging: false })
            }
          >
            {t('develop.blackWhite.grade', { n: grade })}
          </HeldButton>
        ))}
      </div>
      <p id="bw-grade-hint" className={styles.panelText}>
        {t('develop.blackWhite.gradeHint')}
      </p>
    </PanelSection>
  );
}

/**
 * Toning of a black-and-white frame: presets that set the five split toning values, which stay
 * editable below.
 */
export function ToningPanel({
  recipe,
  readOnly,
  working,
  auto = null,
  onChange,
}: BlackWhiteSectionProps) {
  const { t } = useTranslation();
  const locked = readOnly || working;
  const split = splitToneOf(recipe);

  return (
    <PanelSection
      title={t('develop.blackWhite.toningHeading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetSplitTone(recipe, auto), { dragging: false })}
    >
      <div
        role="group"
        aria-label={t('develop.blackWhite.toningHeading')}
        className={styles.panelButtons}
      >
        {TONINGS.map((name) => (
          <HeldButton
            key={name}
            type="button"
            aria-pressed={sameTone(split, TONING_PRESETS[name])}
            disabled={locked}
            onClick={() =>
              onChange(withSplitTone(recipe, TONING_PRESETS[name]), { dragging: false })
            }
          >
            {t(`develop.blackWhite.toning.${name}`)}
          </HeldButton>
        ))}
      </div>
      <SplitToneSliders recipe={recipe} auto={auto} locked={locked} onChange={onChange} />
    </PanelSection>
  );
}
