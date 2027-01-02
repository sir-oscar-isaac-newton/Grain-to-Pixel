import { useTranslation } from 'react-i18next';
import { Slider } from '@gtp/ui';
import type { Recipe } from '../../../shared/ipc';
import styles from '../develop.module.css';
import {
  NOISE_MAX,
  SHARPEN_AMOUNT_MAX,
  SHARPEN_RADIUS_MAX,
  SHARPEN_RADIUS_MIN,
  noiseOf,
  sharpenOf,
  toneOf,
  withNoise,
  withSharpen,
  withTone,
} from '../recipe-parts';
import { resetEffects, resetNoise, resetSharpen } from '../recipe-reset';
import { sliderTrack } from '../slider-tracks';
import { fixed } from './format';
import { PanelSection } from './PanelSection';

interface DetailSectionProps {
  recipe: Recipe;
  /** The library cannot be changed: everything is shown but nothing can be edited. */
  readOnly: boolean;
  /** Something is being done elsewhere in the view. */
  working: boolean;
  /**
   * The automatic recipe: what the sliders and "Reset" go back to. Null or missing until it is
   * known; the resets are then off.
   */
  auto?: Recipe | null;
  /**
   * The recipe changed; `dragging` while a slider's thumb is being moved. `preview: false` when the
   * picture on screen would not change (output sharpening is applied at export).
   */
  onChange: (
    recipe: Recipe,
    options: { dragging: boolean; merge?: boolean; preview?: boolean },
  ) => void;
}

interface NoisePanelProps extends DetailSectionProps {
  /** The frame is black and white: there is no colour to reduce noise in, so that slider is hidden. */
  blackAndWhite?: boolean;
}

/**
 * Noise reduction, luminance and colour. It is drawn in the preview, which can only approximate it:
 * fine grain shows only in the exported file, as the note says.
 */
export function NoisePanel({
  recipe,
  readOnly,
  working,
  blackAndWhite = false,
  onChange,
  auto = null,
}: NoisePanelProps) {
  const { t, i18n } = useTranslation();
  const noise = noiseOf(recipe);
  const locked = readOnly || working;
  const autoNoise = auto ? noiseOf(auto) : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const whole = fixed(i18n.language, 0);
  const title = t('develop.noise.heading');

  return (
    <PanelSection
      title={title}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetNoise(recipe, auto), { dragging: false })}
    >
      <p id="noise-note" className={styles.panelText}>
        {t('develop.noise.note')}
      </p>
      <div role="group" aria-label={title} aria-describedby="noise-note" className={styles.sliders}>
        <Slider
          label={t('develop.noise.luminance')}
          value={noise.luminance}
          min={0}
          max={NOISE_MAX}
          step={1}
          format={whole}
          disabled={locked}
          onReset={
            autoNoise && (() => resetSlider(withNoise(recipe, { luminance: autoNoise.luminance })))
          }
          onChange={(next, dragging) =>
            onChange(withNoise(recipe, { luminance: next }), { dragging })
          }
        />
        {!blackAndWhite && (
          <Slider
            label={t('develop.noise.color')}
            value={noise.color}
            min={0}
            max={NOISE_MAX}
            step={1}
            format={whole}
            disabled={locked}
            onReset={
              autoNoise && (() => resetSlider(withNoise(recipe, { color: autoNoise.color })))
            }
            onChange={(next, dragging) =>
              onChange(withNoise(recipe, { color: next }), { dragging })
            }
          />
        )}
      </div>
    </PanelSection>
  );
}

/**
 * Output sharpening, which is applied when the frame is exported, to the image at its final size,
 * and not to the preview: nothing on screen changes when its sliders move, as the note says.
 */
export function SharpenPanel({
  recipe,
  readOnly,
  working,
  onChange,
  auto = null,
}: DetailSectionProps) {
  const { t, i18n } = useTranslation();
  const sharpen = sharpenOf(recipe);
  const locked = readOnly || working;
  const autoSharpen = auto ? sharpenOf(auto) : undefined;
  // Sharpening is applied at export: the picture on screen would not change.
  const resetSlider = (next: Recipe) =>
    onChange(next, { dragging: false, merge: true, preview: false });
  const percent = (value: number) =>
    t('develop.sharpen.percent', { value: fixed(i18n.language, 0)(value) });
  const pixels = (value: number) =>
    t('develop.sharpen.pixels', { value: fixed(i18n.language, 1)(value) });
  const title = t('develop.sharpen.heading');

  return (
    <PanelSection
      title={title}
      resetDisabled={locked || !auto}
      onReset={() =>
        auto && onChange(resetSharpen(recipe, auto), { dragging: false, preview: false })
      }
    >
      <p id="sharpen-note" className={styles.panelText}>
        {t('develop.sharpen.note')}
      </p>
      <div
        role="group"
        aria-label={title}
        aria-describedby="sharpen-note"
        className={styles.sliders}
      >
        <Slider
          label={t('develop.sharpen.amount')}
          value={sharpen.amount}
          min={0}
          max={SHARPEN_AMOUNT_MAX}
          step={1}
          format={percent}
          disabled={locked}
          onReset={
            autoSharpen && (() => resetSlider(withSharpen(recipe, { amount: autoSharpen.amount })))
          }
          onChange={(next, dragging) =>
            onChange(withSharpen(recipe, { amount: next }), { dragging, preview: false })
          }
        />
        <Slider
          label={t('develop.sharpen.radius')}
          value={sharpen.radius_px}
          min={SHARPEN_RADIUS_MIN}
          max={SHARPEN_RADIUS_MAX}
          step={0.1}
          format={pixels}
          disabled={locked}
          onReset={
            autoSharpen &&
            (() => resetSlider(withSharpen(recipe, { radius_px: autoSharpen.radius_px })))
          }
          onChange={(next, dragging) =>
            onChange(withSharpen(recipe, { radius_px: Math.round(next * 10) / 10 }), {
              dragging,
              preview: false,
            })
          }
        />
      </div>
    </PanelSection>
  );
}

/** Effects: dehaze, the vignette and its midpoint. */
export function EffectsPanel({
  recipe,
  readOnly,
  working,
  onChange,
  auto = null,
}: DetailSectionProps) {
  const { t, i18n } = useTranslation();
  const tone = toneOf(recipe);
  const locked = readOnly || working;
  const autoTone = auto ? toneOf(auto) : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const whole = fixed(i18n.language, 0);
  const sliders = [
    { key: 'dehaze', min: -100 },
    { key: 'vignette', min: -100 },
    { key: 'vignette_midpoint', min: 0 },
  ] as const;

  return (
    <PanelSection
      title={t('develop.effects.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetEffects(recipe, auto), { dragging: false })}
    >
      <div className={styles.sliders}>
        {sliders.map(({ key, min }) => (
          <Slider
            key={key}
            label={t(`develop.tone.${key}`)}
            value={tone[key]}
            min={min}
            max={100}
            step={1}
            format={whole}
            disabled={locked}
            trackGradient={sliderTrack({ kind: 'tone', key })}
            onReset={autoTone && (() => resetSlider(withTone(recipe, { [key]: autoTone[key] })))}
            onChange={(next, dragging) => onChange(withTone(recipe, { [key]: next }), { dragging })}
          />
        ))}
      </div>
    </PanelSection>
  );
}
