import { HeldButton } from '@gtp/ui';
import { useEffect, useRef, useState, type MutableRefObject } from 'react';
import { useTranslation } from 'react-i18next';
import {
  cameraPreviewFrame,
  cameraPreviewSetArea,
  cameraPreviewSetZoom,
  cameraPreviewStop,
  cameraPreviewZoomSteps,
  lightOff,
  lightSet,
  type Levels,
  type ZoomStep,
} from '../../../shared/ipc';
import { announce } from '../../../shared/announce/announce';
import { messageOf } from '../../library/library-store';
import styles from '../import.module.css';
import { canAnalyse, createAnalyser } from './analyse-frame';
import { useOptionalCaptureRig } from './CaptureRig';
import { areaBetween, areaPercents, DRAG_THRESHOLD_PX, type Area } from './area';
import { keyRect } from './guides';
import { GuideControls, GuideOverlay, useGuides } from './LiveViewGuides';
import {
  MAX_SENSITIVITY,
  MIN_SENSITIVITY,
  moved,
  nudgeStep,
  PEAK_COLOURS,
  type PeakColour,
} from './focus';

/** The frame rate is measured over this many milliseconds. */
const RATE_WINDOW_MS = 1000;

/**
 * With `resumeAfterBlock`, live view starts again only after `blocked` has stayed false this long,
 * so a flicker in the middle of one capture never restarts it.
 */
export const RESUME_SETTLE_MS = 400;

const COLOURS = ['off', 'red', 'green', 'blue', 'all'] as const;
type Colour = (typeof COLOURS)[number];

/** The levels that light one colour (or all three) at the working levels. */
function levelsFor(colour: Colour, [r, g, b]: Levels): Levels {
  switch (colour) {
    case 'red':
      return [r, 0, 0];
    case 'green':
      return [0, g, 0];
    case 'blue':
      return [0, 0, b];
    case 'all':
      return [r, g, b];
    default:
      return [0, 0, 0];
  }
}

const PEAK_CHOICES = Object.keys(PEAK_COLOURS) as PeakColour[];

/** The middle of the picture, where a zoomed spot starts and where a key press on it points. */
const MIDDLE = { x: 0.5, y: 0.5 };

/** The calibration area a keyboard user starts from, before moving and sizing it. */
const DEFAULT_AREA: Area = { x: 0.25, y: 0.25, w: 0.5, h: 0.5 };

const ARROWS = [
  { key: 'moveLeft', dx: -1, dy: 0 },
  { key: 'moveRight', dx: 1, dy: 0 },
  { key: 'moveUp', dx: 0, dy: -1 },
  { key: 'moveDown', dx: 0, dy: 1 },
] as const;

const oneDecimal = (value: number) =>
  value.toLocaleString(undefined, { minimumFractionDigits: 1, maximumFractionDigits: 1 });

interface LiveViewProps {
  /** The calibration area drawn on the whole frame (kept by the section); null when there is none. */
  calibrationArea: Area | null;
  onCalibrationAreaChange: (area: Area) => void;
  /** The working levels of the sliders; null until they are known. */
  levels: Levels | null;
  /** True when the light is not connected or has tripped: it is off then. */
  lightLost: boolean;
  /** True while a capture, test shot or calibration runs or starts: live view stops and cannot start. */
  blocked: boolean;
  /**
   * True while a camera setting (ISO, shutter speed, aperture) is being changed. The backend leaves
   * live view for that and the next frame starts it again at the whole frame, so the zoom here goes
   * back to the whole frame too.
   */
  settingsChanging?: boolean;
  /**
   * True to start live view again, with its light colour, once `blocked` has ended, when it was
   * running when `blocked` began. Not after a lost light, an error or a stop by the user.
   */
  resumeAfterBlock?: boolean;
  /**
   * Set to a function that stops the loop and takes the camera out of live view (nothing happens
   * when it is not running). The section calls it first when it closes, before the light goes off:
   * a ref of the panel itself would already be detached by then.
   */
  stopRef: MutableRefObject<(() => void) | null>;
}

/** One run of the frame loop; `stopped` ends it, also for a request that is still on its way. */
interface Run {
  stopped: boolean;
}

/**
 * The camera's live view: one frame at a time, the next requested as soon as the last arrived.
 * Live view never lights the Scanlight; the light controls do that.
 */
export function LiveView({
  calibrationArea,
  onCalibrationAreaChange,
  levels,
  lightLost,
  blocked,
  settingsChanging = false,
  resumeAfterBlock = false,
  stopRef,
}: LiveViewProps) {
  const { t } = useTranslation();
  const [running, setRunning] = useState(false);
  const [url, setUrl] = useState<string | null>(null);
  const [rate, setRate] = useState<number | null>(null);
  const [error, setError] = useState<string | null>(null);
  const run = useRef<Run | null>(null);
  // A press on the picture: where it started, and whether it has moved far enough to be a drag.
  const press = useRef<{ x: number; y: number; dragging: boolean } | null>(null);
  const dragged = useRef(false);
  const [draft, setDraft] = useState<Area | null>(null);
  const shownArea = draft ?? calibrationArea;
  const areaKeys = useRef<HTMLDivElement>(null);
  /** An area set from the keyboard: there is no pointer to show it, so it is also said. */
  const setAreaByKey = (next: Area) => {
    onCalibrationAreaChange(next);
    announce(t('import.capture.liveView.areaLabel', areaPercents(next)));
  };

  // Focus aids: peaking and the sharpness number come from each frame, the zoom from the camera.
  const [peaking, setPeaking] = useState(false);
  const [sensitivity, setSensitivity] = useState(50);
  const [peakColour, setPeakColour] = useState<PeakColour>('green');
  const [sharpness, setSharpness] = useState<number | null>(null);
  const [best, setBest] = useState<number | null>(null);
  const [steps, setSteps] = useState<ZoomStep[]>([]);
  // The chosen step (0 is the whole frame) and the spot of the frame it is aimed at.
  const [zoomIndex, setZoomIndex] = useState(0);
  const [area, setArea] = useState<{ x: number; y: number } | null>(null);
  const overlay = useRef<HTMLCanvasElement>(null);
  // Frame lines and grid: the roll (when the live view is inside the capture rig) gives the format.
  const rig = useOptionalCaptureRig();
  const [natural, setNatural] = useState<{ w: number; h: number } | null>(null);
  const guides = useGuides(
    { format: rig?.roll?.format ?? '35mm', frameSize: rig?.roll?.frame_size ?? null },
    natural,
  );
  const guidesWanted = guides.choices.frame_lines || guides.choices.grid !== 'off';
  const analyser = useRef(createAnalyser());
  const analysing = useRef(false);
  const bestRef = useRef<number | null>(null);
  const aids = useRef({ peaking, sensitivity, colour: peakColour, zoomed: zoomIndex > 0 });
  aids.current = { peaking, sensitivity, colour: peakColour, zoomed: zoomIndex > 0 };

  const resetBest = () => {
    bestRef.current = null;
    setBest(null);
    setSharpness(null);
  };

  // Peaking switched off or on again: the overlay is cleared, or drawn by the next frame.
  const drawn = useRef(false);
  useEffect(() => {
    const canvas = overlay.current;
    if (peaking) drawn.current = true;
    else if (drawn.current && canvas) {
      canvas.getContext('2d')?.clearRect(0, 0, canvas.width, canvas.height);
    }
  }, [peaking]);
  const [colour, setColour] = useState<Colour>('off');
  const [lightError, setLightError] = useState<string | null>(null);
  const colourRef = useRef(colour);
  colourRef.current = colour;
  // What a blocked live view comes back with (see `resumeAfterBlock`); null when it does not.
  const resume = useRef<{ colour: Colour } | null>(null);
  const failed = useRef(false);
  failed.current = error !== null || lightError !== null;
  // Light commands go one after another; a newer one makes the older ones that wait skip.
  const generation = useRef(0);
  const queue = useRef<Promise<void>>(Promise.resolve());

  const send = (levelsToSet: Levels) => {
    const mine = ++generation.current;
    queue.current = queue.current.then(async () => {
      if (mine !== generation.current) return;
      try {
        await lightSet(levelsToSet);
      } catch (e) {
        if (mine !== generation.current) return;
        setColour('off');
        setLightError(messageOf(e));
      }
    });
  };

  const switchOff = () => {
    generation.current += 1;
    setColour('off');
    queue.current = queue.current.then(() =>
      lightOff().catch(() => {
        // Switching off is always allowed; nothing more can be done here.
      }),
    );
  };

  // Changing a slider while a colour is on sends the new levels.
  useEffect(() => {
    if (colour !== 'off' && levels) send(levelsFor(colour, levels));
    // Only a new colour or new levels send.
  }, [colour, levels]);

  // An object URL lives as long as its frame is on screen, then it is released.
  useEffect(
    () => () => {
      if (url) URL.revokeObjectURL(url);
    },
    [url],
  );

  const halt = (releaseLight = true) => {
    const current = run.current;
    if (!current) return;
    if (releaseLight && colourRef.current !== 'off') switchOff();
    current.stopped = true;
    run.current = null;
    setRunning(false);
    setUrl(null);
    setRate(null);
    // The camera goes back to the whole frame when live view is left.
    setZoomIndex(0);
    setArea(null);
    setSteps([]);
    resetBest();
    cameraPreviewStop().catch(() => {
      // Leaving live view is best effort: the backend also leaves it when a capture starts.
    });
  };
  const haltRef = useRef(halt);
  haltRef.current = halt;

  // A camera setting being changed takes the camera out of live view (and its zoom) for a moment.
  useEffect(() => {
    if (!settingsChanging) return;
    setZoomIndex(0);
    setArea(null);
    resetBest();
  }, [settingsChanging]);

  // The section switches the light off itself when it closes, after this.
  stopRef.current = () => haltRef.current(false);

  const loop = async (current: Run) => {
    const arrivals: number[] = [];
    while (!current.stopped) {
      let bytes: ArrayBuffer;
      try {
        bytes = await cameraPreviewFrame();
      } catch (e) {
        if (!current.stopped) {
          haltRef.current();
          setError(messageOf(e));
        }
        return;
      }
      if (current.stopped) return;
      const now = performance.now();
      arrivals.push(now);
      while (arrivals.length > 0 && now - (arrivals[0] ?? now) > RATE_WINDOW_MS) arrivals.shift();
      const frame = new Blob([bytes], { type: 'image/jpeg' });
      setUrl(URL.createObjectURL(frame));
      setRate(arrivals.length);
      // A frame that arrives while the last one is still measured is shown but not measured.
      if (!analysing.current && canAnalyse()) {
        analysing.current = true;
        analyser.current
          .analyse(frame, aids.current, overlay.current)
          .then((value) => {
            if (current.stopped || value === null) return;
            setSharpness(value);
            if (bestRef.current === null || value > bestRef.current) {
              bestRef.current = value;
              setBest(value);
            }
          })
          .catch(() => {
            // A frame that cannot be decoded is skipped.
          })
          .finally(() => {
            analysing.current = false;
          });
      }
    }
  };

  const start = () => {
    if (run.current) return;
    // A start (by the user or by the resume) settles a waiting resume: a later stop is the user's.
    resume.current = null;
    const current: Run = { stopped: false };
    run.current = current;
    setError(null);
    setLightError(null);
    setRunning(true);
    cameraPreviewZoomSteps().then(
      (found) => {
        if (!current.stopped) setSteps(found);
      },
      () => {
        // No zoom controls without the steps; the frames themselves report a real problem.
      },
    );
    void loop(current);
  };

  const chooseZoom = (index: number) => {
    const step = steps[index];
    if (!step) return;
    cameraPreviewSetZoom(step.value).then(
      () => {
        setZoomIndex(index);
        resetBest();
      },
      (e: unknown) => setError(messageOf(e)),
    );
  };

  const aim = (point: { x: number; y: number }) => {
    cameraPreviewSetArea(point.x, point.y).then(
      () => {
        setArea(point);
        resetBest();
      },
      (e: unknown) => setError(messageOf(e)),
    );
  };

  const nudge = (dx: number, dy: number) => {
    const step = nudgeStep(steps[zoomIndex]?.label ?? '');
    aim(moved(area ?? MIDDLE, dx * step, dy * step));
  };

  // A capture, test shot or calibration takes over the camera.
  // The sequence owns the light then, and lights and switches it off itself: the control only
  // goes back to Off here, without a switch-off that could cut a colour of the running shot. A
  // trip or lost connection has switched the light off already.
  useEffect(() => {
    if (blocked) {
      // Only a view that is running is remembered; a flicker (blocked back to false and true
      // again before the view restarted) keeps what was remembered.
      if (resumeAfterBlock && run.current && !lightLost && !resume.current) {
        resume.current = { colour: colourRef.current };
      }
      haltRef.current(false);
    }
    if (lightLost) resume.current = null;
    if ((blocked || lightLost) && colourRef.current !== 'off') {
      generation.current += 1;
      setColour('off');
    }
  }, [blocked, lightLost]);

  // Live view comes back once nothing has blocked it for a moment. Each change of `blocked`
  // starts the wait again, and a view that was started or has failed meanwhile is left alone.
  const startRef = useRef(start);
  startRef.current = start;
  useEffect(() => {
    if (blocked || !resume.current) return;
    const timer = setTimeout(() => {
      const back = resume.current;
      resume.current = null;
      if (!back || run.current || failed.current) return;
      startRef.current();
      if (back.colour !== 'off' && colourRef.current === 'off') setColour(back.colour);
    }, RESUME_SETTLE_MS);
    return () => clearTimeout(timer);
  }, [blocked]);

  // Leaving the view stops the loop (the capture section also does it first, before the light).
  useEffect(
    () => () => {
      resume.current = null;
      haltRef.current(false);
    },
    [],
  );

  return (
    <div className={styles.captureLive}>
      <div className={styles.buttons}>
        {running ? (
          <button type="button" onClick={() => halt()}>
            {t('import.capture.liveView.stop')}
          </button>
        ) : (
          <HeldButton disabled={blocked} aria-describedby="import-live-view-help" onClick={start}>
            {t('import.capture.liveView.start')}
          </HeldButton>
        )}
        {running && rate !== null && (
          <p role="status" aria-live="off">
            {t('import.capture.liveView.rate', { count: rate })}
          </p>
        )}
      </div>
      <p id="import-live-view-help" className={styles.muted}>
        {t('import.capture.liveView.help')}
      </p>
      <fieldset className={styles.captureLiveLight} disabled={blocked || levels === null}>
        <legend>{t('import.capture.liveView.light.legend')}</legend>
        {COLOURS.map((choice) => (
          <label key={choice}>
            <input
              type="radio"
              name="live-view-light"
              checked={colour === choice}
              onChange={() => {
                setLightError(null);
                if (choice === 'off') switchOff();
                else setColour(choice);
              }}
            />
            {t(`import.capture.liveView.light.${choice}`)}
          </label>
        ))}
      </fieldset>
      {lightError && <p role="alert">{lightError}</p>}
      <div className={styles.captureLiveAids}>
        <label>
          <input type="checkbox" checked={peaking} onChange={(e) => setPeaking(e.target.checked)} />
          {t('import.capture.liveView.focusPeaking')}
        </label>
        {peaking && (
          <>
            <label>
              {t('import.capture.liveView.sensitivity')}
              <input
                type="range"
                min={MIN_SENSITIVITY}
                max={MAX_SENSITIVITY}
                value={sensitivity}
                onChange={(e) => setSensitivity(Number(e.target.value))}
              />
            </label>
            <label>
              {t('import.capture.liveView.peakColour')}
              <select
                value={peakColour}
                onChange={(e) => setPeakColour(e.target.value as PeakColour)}
              >
                {PEAK_CHOICES.map((choice) => (
                  <option key={choice} value={choice}>
                    {t(`import.capture.liveView.peak.${choice}`)}
                  </option>
                ))}
              </select>
            </label>
          </>
        )}
        <GuideControls guides={guides} />
      </div>
      {running && (
        <div className={styles.captureLiveSharpness}>
          <span>
            {sharpness === null
              ? t('import.capture.liveView.sharpnessNone')
              : t('import.capture.liveView.sharpness', { value: oneDecimal(sharpness) })}
          </span>
          {best !== null && sharpness !== null && (
            <>
              <meter
                min={0}
                max={best}
                value={Math.min(sharpness, best)}
                aria-label={t('import.capture.liveView.sharpnessMeter')}
              />
              <span>{t('import.capture.liveView.best', { value: oneDecimal(best) })}</span>
            </>
          )}
          <button type="button" onClick={resetBest}>
            {t('import.capture.liveView.resetBest')}
          </button>
        </div>
      )}
      {running && steps.length > 0 && (
        <>
          <fieldset className={styles.captureLiveLight} disabled={blocked}>
            <legend>{t('import.capture.liveView.zoom')}</legend>
            {steps.map((step, index) => (
              <label key={step.value}>
                <input
                  type="radio"
                  name="live-view-zoom"
                  checked={zoomIndex === index}
                  onChange={() => chooseZoom(index)}
                />
                {index === 0 ? t('import.capture.liveView.wholeFrame') : step.label}
              </label>
            ))}
          </fieldset>
          <div
            role="group"
            aria-label={t('import.capture.liveView.move')}
            className={styles.captureLiveMove}
          >
            {ARROWS.map(({ key, dx, dy }) => (
              <HeldButton key={key} type="button" disabled={blocked} onClick={() => nudge(dx, dy)}>
                {t(`import.capture.liveView.${key}`)}
              </HeldButton>
            ))}
          </div>
          <p className={styles.muted}>{t('import.capture.liveView.areaHint')}</p>
        </>
      )}
      <div className={styles.captureLiveFrame}>
        {url ? (
          <img
            src={url}
            alt={t('import.capture.liveView.imageAlt')}
            draggable={false}
            onLoad={(e) => {
              const { naturalWidth: w, naturalHeight: h } = e.currentTarget;
              if (w > 0 && h > 0)
                setNatural((old) => (old?.w === w && old.h === h ? old : { w, h }));
            }}
          />
        ) : (
          <span className={styles.muted}>
            {running ? t('import.capture.liveView.waiting') : t('import.capture.liveView.idle')}
          </span>
        )}
        <canvas ref={overlay} className={styles.captureLiveOverlay} aria-hidden="true" />
        {url && zoomIndex === 0 && (
          <button
            type="button"
            className={styles.captureLivePick}
            aria-label={t(
              steps.length > 0
                ? 'import.capture.liveView.pickArea'
                : 'import.capture.liveView.drawArea',
            )}
            disabled={blocked}
            onPointerDown={(e) => {
              press.current = { x: e.clientX, y: e.clientY, dragging: false };
              dragged.current = false;
              e.currentTarget.setPointerCapture?.(e.pointerId);
            }}
            onPointerMove={(e) => {
              const start = press.current;
              if (!start) return;
              const box = e.currentTarget.getBoundingClientRect();
              if (!start.dragging) {
                // Less than a few pixels of movement stays a click.
                if (Math.hypot(e.clientX - start.x, e.clientY - start.y) < DRAG_THRESHOLD_PX)
                  return;
                start.dragging = true;
              }
              if (box.width === 0 || box.height === 0) return;
              setDraft(
                areaBetween(
                  { x: (start.x - box.left) / box.width, y: (start.y - box.top) / box.height },
                  { x: (e.clientX - box.left) / box.width, y: (e.clientY - box.top) / box.height },
                ),
              );
            }}
            onPointerUp={() => {
              const start = press.current;
              press.current = null;
              if (!start?.dragging) return;
              // The click that follows a drag must not aim the zoom.
              dragged.current = true;
              if (draft) onCalibrationAreaChange(draft);
              setDraft(null);
            }}
            onPointerCancel={() => {
              press.current = null;
              setDraft(null);
            }}
            onClick={(e) => {
              if (dragged.current) {
                dragged.current = false;
                return;
              }
              if (steps.length === 0) {
                // A key press cannot drag: it goes to the area, which the arrow keys set.
                if (e.detail === 0) {
                  if (!calibrationArea) setAreaByKey(DEFAULT_AREA);
                  areaKeys.current?.focus();
                }
                return;
              }
              const box = e.currentTarget.getBoundingClientRect();
              // A key press has no position: it points at the middle.
              if (e.detail === 0 || box.width === 0 || box.height === 0) return aim(MIDDLE);
              aim({
                x: Math.min(1, Math.max(0, (e.clientX - box.left) / box.width)),
                y: Math.min(1, Math.max(0, (e.clientY - box.top) / box.height)),
              });
            }}
          />
        )}
        {url && zoomIndex === 0 && (
          // A rectangle set with the arrow keys has no standard widget role; the application role
          // says that the element handles those keys itself. The mouse goes through it.
          // eslint-disable-next-line jsx-a11y/no-noninteractive-element-interactions -- see above
          <div
            ref={areaKeys}
            className={styles.captureLiveAreaKeys}
            role="application"
            tabIndex={blocked ? -1 : 0}
            aria-label={t('import.capture.liveView.areaKeys')}
            style={
              shownArea
                ? {
                    left: `${shownArea.x * 100}%`,
                    top: `${shownArea.y * 100}%`,
                    width: `${shownArea.w * 100}%`,
                    height: `${shownArea.h * 100}%`,
                  }
                : undefined
            }
            onKeyDown={(e) => {
              if (blocked || e.ctrlKey || e.metaKey || e.altKey) return;
              const next = keyRect(calibrationArea ?? DEFAULT_AREA, e.key, e.shiftKey);
              if (!next) return;
              e.preventDefault();
              e.stopPropagation();
              setAreaByKey(next);
            }}
          />
        )}
        {url && zoomIndex === 0 && shownArea && (
          <span
            className={styles.captureLiveArea}
            role={draft ? undefined : 'img'}
            aria-hidden={draft ? true : undefined}
            aria-label={
              !draft && calibrationArea
                ? t('import.capture.liveView.areaLabel', areaPercents(calibrationArea))
                : undefined
            }
            style={{
              left: `${shownArea.x * 100}%`,
              top: `${shownArea.y * 100}%`,
              width: `${shownArea.w * 100}%`,
              height: `${shownArea.h * 100}%`,
            }}
          />
        )}
        {url && zoomIndex === 0 && guidesWanted && <GuideOverlay guides={guides} />}
        {area && zoomIndex === 0 && (
          <span
            className={styles.captureLiveMarker}
            aria-hidden="true"
            style={{ left: `${area.x * 100}%`, top: `${area.y * 100}%` }}
          />
        )}
      </div>
      {url && zoomIndex > 0 && guidesWanted && (
        <p className={styles.muted}>{t('import.capture.liveView.guides.zoomedNote')}</p>
      )}
      {error && <p role="alert">{error}</p>}
    </div>
  );
}
