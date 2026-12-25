import { useTranslation } from 'react-i18next';
import { HeldButton, Slider } from '@gtp/ui';
import { baseStatus, baseStatusText } from '../../../shared/film-base-status';
import type { LevelsPoint, Recipe } from '../../../shared/ipc';
import { Status } from '../../../shared/announce/Status';
import styles from '../develop.module.css';
import {
  baseOf,
  DAYLIGHT_FILTER,
  DAYLIGHT_MAX,
  daylightOf,
  isBlackAndWhite,
  levelsOf,
  withDaylight,
  withFittedBase,
  withLevel,
  type Channel,
  type LevelKind,
  type Triple,
} from '../recipe-parts';
import { resetBaseInvert } from '../recipe-reset';
import { ResetPanelButton } from './ResetPanelButton';

/** The range of the black and white points, as the recipe's: densities below 0 included. */
const LEVEL_MIN = -10;
const LEVEL_MAX = 10;
const LEVEL_STEP = 0.005;
const DAYLIGHT_STEP = 5;
const KINDS: readonly LevelKind[] = ['black', 'white'];
const POINTS: readonly LevelsPoint[] = ['white', 'black'];
const CHANNELS: ReadonlyArray<{ channel: Channel; name: 'red' | 'green' | 'blue' }> = [
  { channel: 0, name: 'red' },
  { channel: 1, name: 'green' },
  { channel: 2, name: 'blue' },
];

interface BaseInvertPanelProps {
  /** The key that stops picking, as the user knows it ("back to library" can be remapped). */
  escapeKey?: string;
  recipe: Recipe;
  /** The roll's film base, if it has one. */
  rollBase: Triple | null;
  /** How sure the automatic measurement of the roll's base was; null when picked by hand. */
  rollBaseConfidence: number | null;
  /** The library cannot be changed: everything is shown but nothing can be edited. */
  readOnly: boolean;
  /** What is being picked on the picture, if anything. */
  pick: 'base' | LevelsPoint | null;
  /** The picture on screen is the one the pick is made on. */
  pickReady: boolean;
  onPickChange: (pick: 'base' | LevelsPoint | null) => void;
  /**
   * The automatic recipe: what the sliders and "Reset" go back to. Null or missing until it is
   * known; the resets are then off.
   */
  auto?: Recipe | null;
  /**
   * The automatic recipe on the film base of this frame, which the reset of a single level goes
   * back to; `auto` when not given. Null until it is known: that reset is then off.
   */
  levelAuto?: Recipe | null;
  /** The recipe changed; `dragging` while a slider's thumb is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
  onAutoLevels: () => void;
  /** The frame is to follow the roll's base again. */
  onUseRollBase: () => void;
  onUseAsRollDefault: () => void;
  /** Something is being done (finding auto levels, setting the roll's base). */
  working: boolean;
}

/**
 * The Base and Invert panel: where the film base comes from, a picker to sample it on the rebate,
 * a button to make it the roll's default, and the black and white points of the inversion, which
 * the automatic levels fill in and the sliders override. A colour frame also has the daylight
 * correction for tungsten film.
 */
export function BaseInvertPanel({
  recipe,
  rollBase,
  rollBaseConfidence,
  readOnly,
  pick,
  pickReady,
  onPickChange,
  onChange,
  onAutoLevels,
  onUseRollBase,
  onUseAsRollDefault,
  working,
  auto = null,
  levelAuto = auto,
  escapeKey = 'Escape',
}: BaseInvertPanelProps) {
  const { t, i18n } = useTranslation();
  const base = baseOf(recipe);
  const levels = levelsOf(recipe);
  const number = (value: number) =>
    new Intl.NumberFormat(i18n.language, {
      minimumFractionDigits: 3,
      maximumFractionDigits: 3,
    }).format(value);
  const daylightText = (value: number) => {
    const text = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 1 }).format(value);
    return value === DAYLIGHT_FILTER ? t('develop.levels.daylightFilter', { value: text }) : text;
  };
  const shown = base.source === 'manual' ? base.rgb : (rollBase ?? base.rgb);
  const locked = readOnly || working;
  const picking = pick === 'base';
  const autoLevels = levelAuto ? levelsOf(levelAuto) : undefined;
  const resetTo = (next: Recipe) => onChange(next, { dragging: false });
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });

  return (
    <div className={styles.panel}>
      <section aria-labelledby="base-heading" className={styles.panelSection}>
        <div className={styles.panelHead}>
          <h3 id="base-heading" className={styles.panelTitle}>
            {t('develop.base.heading')}
          </h3>
          <ResetPanelButton
            panel={t('develop.base.heading')}
            disabled={locked || !auto}
            onClick={() => auto && resetTo(resetBaseInvert(recipe, auto))}
          />
        </div>
        <p className={styles.panelText}>
          {base.source === 'manual'
            ? t('develop.base.manual')
            : rollBase
              ? t('develop.base.fromRoll')
              : t('develop.base.fromRollNone')}
        </p>
        <p className={styles.panelText}>
          {baseStatusText(baseStatus(rollBase !== null, rollBaseConfidence), t)}
        </p>
        <p className={styles.panelValues}>
          {t('develop.base.values', {
            r: number(shown[0]),
            g: number(shown[1]),
            b: number(shown[2]),
          })}
        </p>
        <div className={styles.panelButtons}>
          <HeldButton
            aria-pressed={picking}
            disabled={locked}
            onClick={() => onPickChange(picking ? null : 'base')}
          >
            {t('develop.base.pick')}
          </HeldButton>
          <HeldButton disabled={locked || base.source === 'roll'} onClick={onUseRollBase}>
            {t('develop.base.useRoll')}
          </HeldButton>
          <HeldButton disabled={locked || base.source !== 'manual'} onClick={onUseAsRollDefault}>
            {t('develop.base.makeRollDefault')}
          </HeldButton>
        </div>
        {picking && (
          <Status className={styles.panelText}>
            {pickReady
              ? t('develop.base.picking', { key: escapeKey })
              : t('develop.base.preparingScan')}
          </Status>
        )}
      </section>

      <section aria-labelledby="levels-heading" className={styles.panelSection}>
        <h3 id="levels-heading" className={styles.panelTitle}>
          {t('develop.levels.heading')}
        </h3>
        <div className={styles.panelButtons}>
          <HeldButton disabled={locked} onClick={onAutoLevels}>
            {t('develop.levels.auto')}
          </HeldButton>
          {POINTS.map((point) => (
            <HeldButton
              key={point}
              type="button"
              aria-pressed={pick === point}
              disabled={locked}
              onClick={() => onPickChange(pick === point ? null : point)}
            >
              {t(point === 'white' ? 'develop.levels.pickWhite' : 'develop.levels.pickBlack')}
            </HeldButton>
          ))}
        </div>
        {(pick === 'white' || pick === 'black') && (
          <Status className={styles.panelText}>
            {pickReady
              ? t(
                  pick === 'white' ? 'develop.levels.pickingWhite' : 'develop.levels.pickingBlack',
                  {
                    key: escapeKey,
                  },
                )
              : t('develop.levels.preparingFrame')}
          </Status>
        )}
        {!isBlackAndWhite(recipe) && (
          <div className={styles.sliders}>
            <Slider
              label={t('develop.levels.daylight')}
              value={daylightOf(recipe)}
              min={0}
              max={DAYLIGHT_MAX}
              step={DAYLIGHT_STEP}
              format={daylightText}
              description={t('develop.levels.daylightHint')}
              disabled={locked}
              onReset={() => resetSlider(withDaylight(recipe, 0))}
              onChange={(next, dragging) => onChange(withDaylight(recipe, next), { dragging })}
            />
          </div>
        )}
        {KINDS.map((kind) => (
          <div
            key={kind}
            role="group"
            aria-label={t(`develop.levels.${kind}`)}
            className={styles.sliders}
          >
            {CHANNELS.map(({ channel, name }) => {
              const value = levels[kind][channel];
              return (
                <Slider
                  key={name}
                  label={t('develop.levels.slider', {
                    kind: t(`develop.levels.${kind}`),
                    channel: t(`develop.levels.${name}`),
                  })}
                  value={value}
                  min={LEVEL_MIN}
                  max={LEVEL_MAX}
                  step={LEVEL_STEP}
                  format={number}
                  disabled={locked}
                  onReset={
                    auto && autoLevels
                      ? () => {
                          const level = autoLevels[kind][channel];
                          resetSlider(
                            withFittedBase(withLevel(recipe, kind, channel, level), auto),
                          );
                        }
                      : undefined
                  }
                  onChange={(next, dragging) =>
                    onChange(withLevel(recipe, kind, channel, next), { dragging })
                  }
                />
              );
            })}
          </div>
        ))}
      </section>
    </div>
  );
}
