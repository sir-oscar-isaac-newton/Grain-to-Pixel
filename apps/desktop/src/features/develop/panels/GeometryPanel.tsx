import { useId, useLayoutEffect, useRef, type ReactNode, type RefObject } from 'react';
import { useTranslation } from 'react-i18next';
import { HeldButton, Slider } from '@gtp/ui';
import type { Recipe } from '../../../shared/ipc';
import {
  FULL_CROP,
  MIN_CROP,
  edgesOf,
  moveEdge,
  sameCrop,
  type CropRect,
  type Edge,
} from '../crop';
import {
  PRESET_MODES,
  customRatio,
  finishedRatio,
  fitInside,
  fitLargest,
  fractionRatio,
  moveEdgeLocked,
  ratioInScan,
  type RatioMode,
  type RatioState,
  type ScanSize,
} from '../crop-ratio';
import { Status } from '../../../shared/announce/Status';
import styles from '../develop.module.css';
import { geometryOf, withGeometry } from '../recipe-parts';
import { resetCrop, resetTurn } from '../recipe-reset';
import type { DetectedFrame } from '../use-develop';
import { fixed } from './format';
import { PanelSection } from './PanelSection';

/** Below this the frame the analysis found is not trusted (the backend's own limit). */
export const LOW_CONFIDENCE = 0.5;
/** Straighten runs from minus this to plus this, in degrees (the recipe's limit). */
const ANGLE_MAX = 45;
const EDGES: readonly Edge[] = ['left', 'top', 'right', 'bottom'];

/** The crop's width over height, as fractions of the scan, for a ratio setting and a turn. */
function cropFraction(state: RatioState, scan: ScanSize | null, rot90: number): number | null {
  if (!scan) return null;
  const finished = finishedRatio(state, scan, rot90);
  return finished === null ? null : fractionRatio(ratioInScan(finished, rot90), scan);
}

interface GeometrySectionProps {
  recipe: Recipe;
  /** The library cannot be changed: everything is shown but nothing can be edited. */
  readOnly: boolean;
  /** Something is being done elsewhere in the view. */
  working: boolean;
  /** The aspect ratio the crop is locked to, if any (an editing aid: it is not stored). */
  ratio: RatioState;
  /** The size of the scan, which the ratio of the crop depends on; null until it is known. */
  scan: ScanSize | null;
  /**
   * The automatic recipe: what the sliders and "Reset" go back to. Null or missing until it is
   * known; the resets are then off.
   */
  auto?: Recipe | null;
  /** The recipe changed; `dragging` while a slider's thumb is being moved. */
  onChange: (recipe: Recipe, options: { dragging: boolean; merge?: boolean }) => void;
}

interface CropPanelProps extends GeometrySectionProps {
  /** The key that stops picking, as the user knows it ("back to library" can be remapped). */
  escapeKey?: string;
  /** The crop is being edited on the whole scan. */
  cropping: boolean;
  /** The picture on screen is the whole scan, so the crop can be edited on it. */
  cropReady: boolean;
  onCroppingChange: (on: boolean) => void;
  /** Makes the size of the crop the frame size of the roll (frame detection places that size). */
  onUseAsRollFrameSize: () => void;
  /** The frame the analysis found; null until it is done. */
  detected: DetectedFrame | null;
  onRatioChange: (ratio: RatioState) => void;
}

/**
 * The sliders' box. When it goes (cropping ended with Escape) while one of them has the focus, the
 * focus goes back to `opener`, the button that shows them.
 */
function CropSides({
  opener,
  children,
}: {
  opener: RefObject<HTMLButtonElement>;
  children: ReactNode;
}) {
  const element = useRef<HTMLDivElement>(null);
  // A layout effect: its cleanup runs while the element is still in the page, with its focus.
  useLayoutEffect(() => {
    const own = element.current;
    return () => {
      if (!own?.contains(document.activeElement)) return;
      queueMicrotask(() => {
        // Still in the page: React's strict mode only ran the effect twice.
        if (!own.isConnected) opener.current?.focus({ preventScroll: true });
      });
    };
  }, [opener]);
  return (
    <div ref={element} className={styles.sliders}>
      {children}
    </div>
  );
}

/**
 * Crop: edited on the whole scan, with sliders for its four sides while it is edited, and the
 * aspect-ratio lock. A hint says when the frame could not be found reliably and the whole scan is
 * used.
 */
export function CropPanel({
  recipe,
  readOnly,
  working,
  cropping,
  cropReady,
  onCroppingChange,
  onUseAsRollFrameSize,
  detected,
  ratio,
  onRatioChange,
  scan,
  onChange,
  auto = null,
  escapeKey = 'Escape',
}: CropPanelProps) {
  const { t, i18n } = useTranslation();
  const ratioErrorId = useId();
  const geometry = geometryOf(recipe);
  const locked = readOnly || working;
  const edges = edgesOf(geometry.crop);
  const autoGeometry = auto ? geometryOf(auto) : undefined;
  const autoEdges = autoGeometry ? edgesOf(autoGeometry.crop) : undefined;
  const percent = (value: number) =>
    new Intl.NumberFormat(i18n.language, {
      style: 'percent',
      minimumFractionDigits: 1,
      maximumFractionDigits: 1,
    }).format(value);
  const change = (values: Parameters<typeof withGeometry>[1], dragging = false, merge = false) =>
    onChange(withGeometry(recipe, values), merge ? { dragging, merge } : { dragging });

  const k = cropFraction(ratio, scan, geometry.rot90);
  /** The crop for a ratio setting: the largest of the ratio around the crop's centre. */
  const refit = (state: RatioState): CropRect => {
    const wanted = cropFraction(state, scan, geometry.rot90);
    return wanted === null ? geometry.crop : fitLargest(geometry.crop, wanted);
  };
  const chooseRatio = (next: RatioState) => {
    onRatioChange(next);
    const crop = refit(next);
    if (!sameCrop(crop, geometry.crop)) change({ crop });
  };
  /** With a lock, the exact crops below become the largest of the ratio inside them. */
  const detectedCrop = detected ? (k ? fitInside(detected.rect, k) : detected.rect) : FULL_CROP;
  const wholeCrop = k ? fitInside(FULL_CROP, k) : FULL_CROP;
  const ratioText = (() => {
    if (k === null || !scan) return '';
    const finished = finishedRatio(ratio, scan, geometry.rot90) ?? 1;
    return PRESET_MODES.includes(ratio.mode as (typeof PRESET_MODES)[number]) &&
      ratio.mode !== 'scan'
      ? ratio.portrait
        ? ratio.mode.split(':').reverse().join(':')
        : ratio.mode
      : t('develop.crop.ratio.decimal', {
          value: new Intl.NumberFormat(i18n.language, {
            minimumFractionDigits: 2,
            maximumFractionDigits: 2,
          }).format(finished),
        });
  })();
  /** The crop with one side moved, keeping the locked ratio if there is one. */
  const moveTo = (edge: Edge, value: number): CropRect =>
    k ? moveEdgeLocked(geometry.crop, edge, value, k) : moveEdge(geometry.crop, edge, value);
  const customInvalid = ratio.mode === 'custom' && customRatio(ratio.custom) === null;

  const confident = detected !== null && detected.confidence >= LOW_CONFIDENCE;

  /** The range one side may be set to: it stays {@link MIN_CROP} from the opposite side. */
  const range = (edge: Edge): [number, number] => {
    switch (edge) {
      case 'left':
        return [0, edges.right - MIN_CROP];
      case 'right':
        return [edges.left + MIN_CROP, 1];
      case 'top':
        return [0, edges.bottom - MIN_CROP];
      case 'bottom':
        return [edges.top + MIN_CROP, 1];
    }
  };

  const editButton = useRef<HTMLButtonElement>(null);

  return (
    <PanelSection
      title={t('develop.crop.heading')}
      resetDisabled={locked || !auto}
      onReset={() => auto && onChange(resetCrop(recipe, auto), { dragging: false })}
    >
      {detected !== null && !confident && (
        <p className={styles.panelText} role="note">
          {t('develop.crop.lowConfidence')}
        </p>
      )}
      <div className={styles.panelButtons}>
        <HeldButton
          ref={editButton}
          aria-pressed={cropping}
          disabled={locked}
          onClick={() => onCroppingChange(!cropping)}
        >
          {t('develop.crop.edit')}
        </HeldButton>
        <HeldButton
          disabled={locked || !confident || sameCrop(geometry.crop, detectedCrop)}
          onClick={() => change({ crop: detectedCrop })}
        >
          {t('develop.crop.useDetected')}
        </HeldButton>
        <HeldButton
          disabled={locked || sameCrop(geometry.crop, wholeCrop)}
          onClick={() => change({ crop: wholeCrop })}
        >
          {t('develop.crop.useWhole')}
        </HeldButton>
        <HeldButton disabled={locked} onClick={onUseAsRollFrameSize}>
          {t('develop.crop.useAsRollFrame')}
        </HeldButton>
      </div>
      {cropping && (
        <Status className={styles.panelText}>
          {cropReady ? t('develop.crop.editing', { key: escapeKey }) : t('develop.crop.preparing')}
        </Status>
      )}
      <div className={styles.ratio}>
        <label className={styles.ratioField}>
          {t('develop.crop.ratio.label')}
          <select
            value={ratio.mode}
            disabled={locked || !scan}
            onChange={(event) =>
              chooseRatio({ ...ratio, mode: event.target.value as RatioMode, portrait: false })
            }
          >
            <option value="free">{t('develop.crop.ratio.free')}</option>
            <option value="scan">{t('develop.crop.ratio.scan')}</option>
            {PRESET_MODES.filter((mode) => mode !== 'scan').map((mode) => (
              <option key={mode} value={mode}>
                {mode}
              </option>
            ))}
            <option value="custom">{t('develop.crop.ratio.custom')}</option>
          </select>
        </label>
        {ratio.mode === 'custom' && (
          <fieldset className={styles.ratioPair}>
            <legend>{t('develop.crop.ratio.customLegend')}</legend>
            {(['w', 'h'] as const).map((side) => (
              <label key={side} className={styles.ratioField}>
                {t(`develop.crop.ratio.${side === 'w' ? 'width' : 'height'}`)}
                <input
                  type="text"
                  inputMode="decimal"
                  value={ratio.custom[side]}
                  disabled={locked}
                  aria-invalid={customInvalid}
                  aria-describedby={customInvalid ? ratioErrorId : undefined}
                  onChange={(event) =>
                    chooseRatio({
                      ...ratio,
                      custom: { ...ratio.custom, [side]: event.target.value },
                    })
                  }
                />
              </label>
            ))}
          </fieldset>
        )}
        {customInvalid && (
          <p id={ratioErrorId} className={styles.panelText} role="alert">
            {t('develop.crop.ratio.invalid')}
          </p>
        )}
        {ratio.mode !== 'free' && (
          <div className={styles.panelButtons}>
            <HeldButton
              disabled={locked || k === null}
              onClick={() => chooseRatio({ ...ratio, portrait: !ratio.portrait })}
            >
              {t('develop.crop.ratio.swap')}
            </HeldButton>
            <HeldButton
              disabled={locked || k === null || sameCrop(geometry.crop, refit(ratio))}
              onClick={() => change({ crop: refit(ratio) })}
            >
              {t('develop.crop.ratio.fit')}
            </HeldButton>
          </div>
        )}
        {k !== null && (
          <p className={styles.panelText}>{t('develop.crop.ratio.locked', { ratio: ratioText })}</p>
        )}
      </div>
      {cropping && (
        <CropSides opener={editButton}>
          {EDGES.map((edge) => {
            const [min, max] = range(edge);
            return (
              <Slider
                key={edge}
                label={t(`develop.crop.${edge}`)}
                value={edges[edge]}
                min={min}
                max={max}
                step={0.001}
                format={percent}
                disabled={locked}
                onReset={
                  autoEdges && (() => change({ crop: moveTo(edge, autoEdges[edge]) }, false, true))
                }
                onChange={(next, dragging) => change({ crop: moveTo(edge, next) }, dragging)}
              />
            );
          })}
        </CropSides>
      )}
    </PanelSection>
  );
}

interface TurnPanelProps extends GeometrySectionProps {
  /** The straighten slider is in use, so a grid helps to judge a horizon. */
  onGuideChange: (on: boolean) => void;
}

/** Turn and straighten: a quarter turn either way, flips and a straighten angle. */
export function TurnPanel({
  recipe,
  readOnly,
  working,
  ratio,
  scan,
  onGuideChange,
  onChange,
  auto = null,
}: TurnPanelProps) {
  const { t, i18n } = useTranslation();
  const geometry = geometryOf(recipe);
  const locked = readOnly || working;
  const autoGeometry = auto ? geometryOf(auto) : undefined;
  const degrees = (value: number) =>
    t('develop.geometry.degrees', { value: fixed(i18n.language, 1)(value) });
  const change = (values: Parameters<typeof withGeometry>[1], dragging = false, merge = false) =>
    onChange(withGeometry(recipe, values), merge ? { dragging, merge } : { dragging });

  /** The crop for a quarter turn: a locked one is refitted, so the picture keeps its ratio. */
  const cropAt = (rot90: number) => {
    const wanted = cropFraction(ratio, scan, rot90);
    return wanted === null ? geometry.crop : fitLargest(geometry.crop, wanted);
  };
  const turnTo = (rot90: number) => change({ rot90, crop: cropAt(rot90) });
  const reset = () => {
    if (!auto || !autoGeometry) return;
    const next = resetTurn(recipe, auto);
    // A half turn keeps the crop's shape.
    const turned = (autoGeometry.rot90 - geometry.rot90) % 2 !== 0;
    onChange(turned ? withGeometry(next, { crop: cropAt(autoGeometry.rot90) }) : next, {
      dragging: false,
    });
  };

  return (
    <PanelSection
      title={t('develop.geometry.heading')}
      resetDisabled={locked || !auto}
      onReset={reset}
    >
      <div className={styles.panelButtons}>
        <HeldButton disabled={locked} onClick={() => turnTo((geometry.rot90 + 3) % 4)}>
          {t('develop.geometry.rotateLeft')}
        </HeldButton>
        <HeldButton disabled={locked} onClick={() => turnTo((geometry.rot90 + 1) % 4)}>
          {t('develop.geometry.rotateRight')}
        </HeldButton>
        <HeldButton
          aria-pressed={geometry.flip_h}
          disabled={locked}
          onClick={() => change({ flip_h: !geometry.flip_h })}
        >
          {t('develop.geometry.flipH')}
        </HeldButton>
        <HeldButton
          aria-pressed={geometry.flip_v}
          disabled={locked}
          onClick={() => change({ flip_v: !geometry.flip_v })}
        >
          {t('develop.geometry.flipV')}
        </HeldButton>
      </div>
      <div onFocus={() => onGuideChange(true)} onBlur={() => onGuideChange(false)}>
        <Slider
          label={t('develop.geometry.straighten')}
          value={geometry.angle_deg}
          min={-ANGLE_MAX}
          max={ANGLE_MAX}
          step={0.1}
          format={degrees}
          disabled={locked}
          onReset={
            autoGeometry && (() => change({ angle_deg: autoGeometry.angle_deg }, false, true))
          }
          onChange={(next, dragging) => change({ angle_deg: next }, dragging)}
        />
      </div>
    </PanelSection>
  );
}
