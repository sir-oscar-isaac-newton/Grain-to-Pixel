import { useState } from 'react';
import { useTranslation } from 'react-i18next';
import { HeldButton, Slider } from '@gtp/ui';
import type { Recipe } from '../../../shared/ipc';
import { Status } from '../../../shared/announce/Status';
import styles from '../develop.module.css';
import { bandCss } from '../hue-colour';
import {
  colourOf,
  mixerOf,
  monoOf,
  withColour,
  withMixerValue,
  withMono,
  MIXER_BANDS,
  MIXER_MODES,
  type MixerMode,
  type Channel,
  type ColourKey,
} from '../recipe-parts';
import { resetColourBalance, resetMixer, resetMono, resetSplitTone } from '../recipe-reset';
import { sliderTrack } from '../slider-tracks';
import { fixed } from './format';
import { PanelSection } from './PanelSection';
import { SplitToneSliders } from './SplitToneSliders';

/** The colour sliders that run from -100 to 100, in the order they are shown. */
const BALANCE: readonly ColourKey[] = [
  'temperature',
  'tint',
  'red_cyan',
  'green_magenta',
  'blue_yellow',
];
const SATURATION_MAX = 2;
const MIX_MAX = 2;
const MIX_STEP = 0.01;
const CHANNELS: ReadonlyArray<{ channel: Channel; name: 'red' | 'green' | 'blue' }> = [
  { channel: 0, name: 'red' },
  { channel: 1, name: 'green' },
  { channel: 2, name: 'blue' },
];

interface ColourSectionProps {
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
  /** The recipe changed; `dragging` while a slider's thumb is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
}

interface ColourBalancePanelProps extends ColourSectionProps {
  /** The key that stops picking, as the user knows it ("back to library" can be remapped). */
  escapeKey?: string;
  /** The neutral picker is on. */
  picking: boolean;
  /** The picture on screen is the one the pick is made on. */
  pickReady: boolean;
  onPickingChange: (on: boolean) => void;
}

/**
 * Colour balance: temperature and tint, the three colour axes, saturation and vibrance, and a
 * picker that makes a clicked grey neutral. The black-and-white conversion of a colour frame skips
 * saturation and vibrance, so they are not shown while it is on.
 */
export function ColourBalancePanel({
  recipe,
  readOnly,
  working,
  picking,
  pickReady,
  onPickingChange,
  onChange,
  auto = null,
  escapeKey = 'Escape',
}: ColourBalancePanelProps) {
  const { t, i18n } = useTranslation();
  const colour = colourOf(recipe);
  const mono = monoOf(recipe);
  const locked = readOnly || working;
  const autoColour = auto ? colourOf(auto) : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const whole = fixed(i18n.language, 0);
  const hundredths = fixed(i18n.language, 2);

  return (
    <PanelSection
      title={t('develop.colour.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetColourBalance(recipe, auto), { dragging: false })}
      action={
        <HeldButton
          aria-pressed={picking}
          disabled={locked}
          onClick={() => onPickingChange(!picking)}
        >
          {t('develop.colour.pickNeutral')}
        </HeldButton>
      }
    >
      {picking && (
        <Status className={styles.panelText}>
          {pickReady
            ? t('develop.colour.picking', { key: escapeKey })
            : t('develop.colour.preparingFrame')}
        </Status>
      )}
      <div className={styles.sliders}>
        {BALANCE.map((key) => (
          <Slider
            key={key}
            label={t(`develop.colour.${key}`)}
            value={colour[key]}
            min={-100}
            max={100}
            step={1}
            format={whole}
            disabled={locked}
            trackGradient={sliderTrack({ kind: 'colour', key })}
            onReset={
              autoColour && (() => resetSlider(withColour(recipe, { [key]: autoColour[key] })))
            }
            onChange={(next, dragging) =>
              onChange(withColour(recipe, { [key]: next }), { dragging })
            }
          />
        ))}
        {!mono.enabled && (
          <>
            <Slider
              label={t('develop.colour.saturation')}
              value={colour.saturation}
              min={0}
              max={SATURATION_MAX}
              step={MIX_STEP}
              format={hundredths}
              disabled={locked}
              trackGradient={sliderTrack({ kind: 'colour', key: 'saturation' })}
              onReset={
                autoColour &&
                (() => resetSlider(withColour(recipe, { saturation: autoColour.saturation })))
              }
              onChange={(next, dragging) =>
                onChange(withColour(recipe, { saturation: next }), { dragging })
              }
            />
            <Slider
              label={t('develop.colour.vibrance')}
              value={colour.vibrance}
              min={-100}
              max={100}
              step={1}
              format={whole}
              disabled={locked}
              trackGradient={sliderTrack({ kind: 'colour', key: 'vibrance' })}
              onReset={
                autoColour &&
                (() => resetSlider(withColour(recipe, { vibrance: autoColour.vibrance })))
              }
              onChange={(next, dragging) =>
                onChange(withColour(recipe, { vibrance: next }), { dragging })
              }
            />
          </>
        )}
      </div>
    </PanelSection>
  );
}

/** The black-and-white conversion of a colour frame: its switch and the channel mix. */
export function MonoPanel({
  recipe,
  readOnly,
  working,
  onChange,
  auto = null,
}: ColourSectionProps) {
  const { t, i18n } = useTranslation();
  const mono = monoOf(recipe);
  const locked = readOnly || working;
  const autoMix = auto ? monoOf(auto).mix : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const hundredths = fixed(i18n.language, 2);

  return (
    <PanelSection
      title={t('develop.mono.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetMono(recipe, auto), { dragging: false })}
    >
      <label className={styles.check}>
        <input
          type="checkbox"
          checked={mono.enabled}
          disabled={locked}
          onChange={(event) =>
            onChange(withMono(recipe, { ...mono, enabled: event.target.checked }), {
              dragging: false,
            })
          }
        />
        {t('develop.mono.enabled')}
      </label>
      {mono.enabled && (
        <div role="group" aria-label={t('develop.mono.mix')} className={styles.sliders}>
          {CHANNELS.map(({ channel, name }) => (
            <Slider
              key={name}
              label={t('develop.mono.weight', { channel: t(`develop.levels.${name}`) })}
              value={mono.mix[channel]}
              min={-MIX_MAX}
              max={MIX_MAX}
              step={MIX_STEP}
              format={hundredths}
              disabled={locked}
              trackGradient={sliderTrack({ kind: 'mix', channel })}
              onReset={
                autoMix &&
                (() => {
                  const mix: [number, number, number] = [...mono.mix];
                  mix[channel] = autoMix[channel];
                  resetSlider(withMono(recipe, { ...mono, mix }));
                })
              }
              onChange={(next, dragging) => {
                const mix: [number, number, number] = [...mono.mix];
                mix[channel] = next;
                onChange(withMono(recipe, { ...mono, mix }), { dragging });
              }}
            />
          ))}
        </div>
      )}
    </PanelSection>
  );
}

/**
 * The colour mixer: hue, saturation or lightness for each of eight bands of colours. The
 * black-and-white conversion skips it, so nothing is shown while that is on; the chosen list is kept.
 */
export function MixerPanel({
  recipe,
  readOnly,
  working,
  onChange,
  auto = null,
}: ColourSectionProps) {
  const { t, i18n } = useTranslation();
  const locked = readOnly || working;
  const [mixerMode, setMixerMode] = useState<MixerMode>('hue');
  const mixer = mixerOf(recipe);
  const autoMixer = auto ? mixerOf(auto) : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });
  const whole = fixed(i18n.language, 0);
  if (monoOf(recipe).enabled) return null;

  return (
    <PanelSection
      title={t('develop.mixer.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetMixer(recipe, auto), { dragging: false })}
    >
      <div role="group" aria-label={t('develop.mixer.mode')} className={styles.panelButtons}>
        {MIXER_MODES.map((mode) => (
          <button
            key={mode}
            type="button"
            aria-pressed={mixerMode === mode}
            onClick={() => setMixerMode(mode)}
          >
            {t(`develop.mixer.${mode}`)}
          </button>
        ))}
      </div>
      <div className={styles.sliders}>
        {MIXER_BANDS.map((band, index) => (
          <Slider
            key={`${mixerMode}-${band}`}
            label={t(`develop.mixer.band.${band}`)}
            swatch={bandCss(index)}
            trackGradient={sliderTrack({ kind: 'mixer', mode: mixerMode, band: index })}
            value={mixer[mixerMode][index] ?? 0}
            min={-100}
            max={100}
            step={1}
            format={whole}
            disabled={locked}
            onReset={
              autoMixer &&
              (() =>
                resetSlider(
                  withMixerValue(recipe, mixerMode, index, autoMixer[mixerMode][index] ?? 0),
                ))
            }
            onChange={(next, dragging) =>
              onChange(withMixerValue(recipe, mixerMode, index, next), { dragging })
            }
          />
        ))}
      </div>
    </PanelSection>
  );
}

/** Split toning of a colour frame (a black-and-white frame has it in Toning). */
export function SplitTonePanel({
  recipe,
  readOnly,
  working,
  onChange,
  auto = null,
}: ColourSectionProps) {
  const { t } = useTranslation();
  const locked = readOnly || working;

  return (
    <PanelSection
      title={t('develop.splitTone.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetSplitTone(recipe, auto), { dragging: false })}
    >
      <SplitToneSliders recipe={recipe} auto={auto} locked={locked} onChange={onChange} />
    </PanelSection>
  );
}
