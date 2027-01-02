import { useTranslation } from 'react-i18next';
import { CurveEditor, HeldButton, Slider, type CurveChannel, type CurvePoint } from '@gtp/ui';
import type { Recipe } from '../../../shared/ipc';
import styles from '../develop.module.css';
import { curvesOf, toneOf, withCurve, withTone, type ToneKey } from '../recipe-parts';
import { resetCurves, resetLight } from '../recipe-reset';
import { sliderTrack } from '../slider-tracks';
import { fixed } from './format';
import { PanelSection } from './PanelSection';

/** The light sliders that run from -100 to 100, in the order the tone stage applies them. */
const SLIDERS: readonly ToneKey[] = ['contrast', 'highlights', 'shadows', 'whites', 'blacks'];
const EXPOSURE_MAX = 5;

interface LightPanelProps {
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
  /** The recipe changed; `dragging` while a slider's thumb or a curve point is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
}

/** Light: exposure in stops, contrast, highlights, shadows, whites and blacks. */
export function LightPanel({ recipe, readOnly, working, onChange, auto = null }: LightPanelProps) {
  const { t, i18n } = useTranslation();
  const tone = toneOf(recipe);
  const locked = readOnly || working;
  const whole = fixed(i18n.language, 0);
  const hundredths = fixed(i18n.language, 2);
  const stops = (value: number) => t('develop.tone.stops', { value: hundredths(value) });
  const autoTone = auto ? toneOf(auto) : undefined;
  const resetSlider = (next: Recipe) => onChange(next, { dragging: false, merge: true });

  return (
    <PanelSection
      title={t('develop.tone.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetLight(recipe, auto), { dragging: false })}
    >
      <div className={styles.sliders}>
        <Slider
          label={t('develop.tone.exposure_ev')}
          value={tone.exposure_ev}
          min={-EXPOSURE_MAX}
          max={EXPOSURE_MAX}
          step={0.01}
          format={stops}
          disabled={locked}
          trackGradient={sliderTrack({ kind: 'tone', key: 'exposure_ev' })}
          onReset={
            autoTone && (() => resetSlider(withTone(recipe, { exposure_ev: autoTone.exposure_ev })))
          }
          onChange={(next, dragging) =>
            onChange(withTone(recipe, { exposure_ev: next }), { dragging })
          }
        />
        {SLIDERS.map((key) => (
          <Slider
            key={key}
            label={t(`develop.tone.${key}`)}
            value={tone[key]}
            min={-100}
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

interface CurvesPanelProps extends LightPanelProps {
  /** Sets the master curve to the one of the Starting look (a flat start, or the plain line). */
  onApplyStartingLook: () => void;
}

/** Curves: the master tone curve and one per colour channel. */
export function CurvesPanel({
  recipe,
  readOnly,
  working,
  onChange,
  onApplyStartingLook,
  auto = null,
}: CurvesPanelProps) {
  const { t, i18n } = useTranslation();
  const locked = readOnly || working;
  const hundredths = fixed(i18n.language, 2);

  return (
    <PanelSection
      title={t('develop.curve.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetCurves(recipe, auto), { dragging: false })}
    >
      <CurveEditor
        curves={curvesOf(recipe)}
        disabled={locked}
        onChange={(channel: CurveChannel, points: CurvePoint[], options) =>
          onChange(withCurve(recipe, channel, points), options)
        }
        text={{
          channels: t('develop.curve.channels'),
          master: t('develop.curve.master'),
          red: t('develop.curve.red'),
          green: t('develop.curve.green'),
          blue: t('develop.curve.blue'),
          plot: (channel) => t('develop.curve.plot', { channel }),
          unchanged: t('develop.curve.unchanged'),
          add: t('develop.curve.add'),
          remove: t('develop.curve.remove'),
          reset: t('develop.curve.reset'),
          point: (n, total) => t('develop.curve.point', { n, total }),
          value: (input, output) => t('develop.curve.value', { input, output }),
          number: hundredths,
        }}
      />
      <div className={styles.panelButtons}>
        <HeldButton disabled={locked} onClick={onApplyStartingLook}>
          {t('develop.curve.startingLook')}
        </HeldButton>
      </div>
    </PanelSection>
  );
}
