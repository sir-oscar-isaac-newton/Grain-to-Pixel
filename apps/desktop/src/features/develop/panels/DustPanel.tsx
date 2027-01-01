import { useTranslation } from 'react-i18next';
import { Slider } from '@gtp/ui';
import type { DustCleaner, DustFallback, Recipe } from '../../../shared/ipc';
import styles from '../develop.module.css';
import {
  DUST_CLEANERS,
  DUST_GROW_MAX,
  dustOf,
  sensitivityOf,
  thresholdOf,
  withDust,
} from '../recipe-parts';
import { resetDust } from '../recipe-reset';
import { ResetPanelButton } from './ResetPanelButton';

interface DustPanelProps {
  recipe: Recipe;
  /** The library cannot be changed: everything is shown but nothing can be edited. */
  readOnly: boolean;
  /** Something is being done elsewhere in the view. */
  working: boolean;
  /** The `dust_removal` feature flag of the settings, or null when it could not be read. */
  flagOn: boolean | null;
  /** Why the simple fill runs on this frame instead of nkscan's cleaner; null when it does not. */
  fallback?: DustFallback | null;
  /**
   * The automatic recipe: what the sliders and "Reset" go back to. Null or missing until it is
   * known; the resets are then off.
   */
  auto?: Recipe | null;
  /** The recipe changed; `dragging` while a slider's thumb is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
}

/**
 * Dust removal with the infrared plane: on or off, and which cleaner. For the simple fill also how
 * sensitive the search for dust is and how far the spots are widened before they are filled in;
 * these show whenever the fill is what runs, chosen or not. The view shows this panel only for
 * frames that have an infrared plane. The sensitivity is the recipe's threshold turned around, so
 * more is more dust found.
 */
export function DustPanel({
  recipe,
  readOnly,
  working,
  flagOn,
  onChange,
  auto = null,
  fallback = null,
}: DustPanelProps) {
  const { t, i18n } = useTranslation();
  const dust = dustOf(recipe);
  const locked = readOnly || working;
  // A black-and-white roll has no choice; other reasons are the frame's, and the choice stays.
  const onlyFill = fallback === 'black_and_white';
  const runs: DustCleaner = fallback ? 'fill' : dust.cleaner;
  const chosen: DustCleaner = onlyFill ? 'fill' : dust.cleaner;
  const insteadShown =
    fallback !== null &&
    flagOn !== false &&
    (onlyFill || (dust.enabled && dust.cleaner === 'nkscan'));
  const autoDust = auto ? dustOf(auto) : undefined;
  const resetTo = (next: Recipe) => onChange(next, { dragging: false });
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const sensitivity = sensitivityOf(dust.threshold);
  const number = (value: number) => new Intl.NumberFormat(i18n.language).format(value);

  return (
    <div className={styles.panel}>
      <section aria-labelledby="dust-heading" className={styles.panelSection}>
        <div className={styles.panelHead}>
          <h3 id="dust-heading" className={styles.panelTitle}>
            {t('develop.dust.heading')}
          </h3>
          <ResetPanelButton
            panel={t('develop.dust.heading')}
            disabled={locked || !auto}
            onClick={() => auto && resetTo(resetDust(recipe, auto))}
          />
        </div>
        <p id="dust-note" className={styles.panelText}>
          {t(`develop.dust.note.${runs}`)}
        </p>
        {flagOn === false && (
          <p role="status" className={styles.panelText}>
            {t('develop.dust.flagOff')}
          </p>
        )}
        <label className={styles.check}>
          <input
            type="checkbox"
            checked={dust.enabled}
            disabled={locked}
            onChange={(event) =>
              onChange(withDust(recipe, { enabled: event.target.checked }), { dragging: false })
            }
          />
          {t('develop.dust.enabled')}
        </label>
        <fieldset
          className={styles.choice}
          aria-describedby={insteadShown ? 'dust-note dust-instead' : 'dust-note'}
        >
          <legend>{t('develop.dust.cleaner')}</legend>
          {DUST_CLEANERS.map((cleaner) => (
            <label key={cleaner} className={styles.check}>
              <input
                type="radio"
                name="dust-cleaner"
                value={cleaner}
                checked={chosen === cleaner}
                disabled={locked || !dust.enabled || (onlyFill && cleaner === 'nkscan')}
                onChange={() => onChange(withDust(recipe, { cleaner }), { dragging: false })}
              />
              {t(`develop.dust.cleanerChoice.${cleaner}`)}
            </label>
          ))}
        </fieldset>
        {insteadShown && (
          <p id="dust-instead" role="status" className={styles.panelText}>
            {t(`develop.dust.instead.${fallback}`)}
          </p>
        )}
        {runs === 'fill' && (
          <div role="group" aria-labelledby="dust-heading" className={styles.sliders}>
            <Slider
              label={t('develop.dust.sensitivity')}
              value={sensitivity}
              min={0}
              max={100}
              step={1}
              format={(value) => t('develop.dust.percent', { value: number(value) })}
              disabled={locked || !dust.enabled}
              onReset={
                autoDust && (() => resetSlider(withDust(recipe, { threshold: autoDust.threshold })))
              }
              onChange={(next, dragging) =>
                onChange(withDust(recipe, { threshold: thresholdOf(next) }), { dragging })
              }
            />
            <Slider
              label={t('develop.dust.grow')}
              value={dust.grow_px}
              min={0}
              max={DUST_GROW_MAX}
              step={1}
              format={(value) => t('develop.dust.pixels', { value: number(value) })}
              disabled={locked || !dust.enabled}
              onReset={
                autoDust && (() => resetSlider(withDust(recipe, { grow_px: autoDust.grow_px })))
              }
              onChange={(next, dragging) =>
                onChange(withDust(recipe, { grow_px: Math.round(next) }), { dragging })
              }
            />
          </div>
        )}
      </section>
    </div>
  );
}
