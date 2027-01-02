import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent as ReactKeyboardEvent,
} from 'react';
import { useTranslation } from 'react-i18next';
import { HeldButton, Histogram } from '@gtp/ui';
import { useUiStore, type DevelopFrame } from '../../app/store';
import {
  developAnalyze,
  developReleaseDetail,
  developSampleBase,
  developSampleLevels,
  developSampleNeutral,
  frameGet,
  recipeChangeBase,
  recipeMergeFields,
  recipeSave,
  rollSetFilmBase,
  rollSetFrameSize,
  settingsGet,
  type DevelopPreset,
  type FrameSummary,
  type LevelsPoint,
  type Recipe,
} from '../../shared/ipc';
import {
  COLOUR_ACTIONS,
  COLOUR_FINE_STEP,
  COLOUR_STEP,
  actionForKey,
  keyLabel,
  type ColourAxis,
} from '../../shared/keymap';
import { announce } from '../../shared/announce/announce';
import { Status } from '../../shared/announce/Status';
import a11y from '../../shared/styles/a11y.module.css';
import { useLibraryStore } from '../library/library-store';
import { useFrames } from '../library/use-frames';
import { ApplySettingsDialog } from '../library/ApplySettingsDialog';
import { DevelopPresetsDialog } from '../library/DevelopPresetsDialog';
import { ExportDialog } from '../library/ExportDialog';
import { useLibraryEvents } from '../library/use-library-events';
import { useLibraryQuery } from '../library/use-library-query';
import { Canvas, pictureStyle } from './Canvas';
import { ClipLayer } from './ClipLayer';
import { CLIP_COLOURS } from './clip';
import { DetailLayer } from './DetailLayer';
import { ComparePane, type LinkedTo } from './ComparePane';
import { CropOverlay } from './CropOverlay';
import {
  FREE_RATIO,
  finishedRatio,
  fractionRatio,
  ratioInScan,
  type RatioState,
} from './crop-ratio';
import styles from './develop.module.css';
import { TabList, TabPanel } from './DevelopTabs';
import { Filmstrip } from './Filmstrip';
import { clipping as clippingShare, computeHistogram } from './histogram';
import { FilmBasePanel, LevelsPanel } from './panels/BaseInvertPanel';
import { PaperGradePanel, ToningPanel } from './panels/BlackWhitePanel';
import { ColourBalancePanel, MixerPanel, MonoPanel, SplitTonePanel } from './panels/ColourPanel';
import { EffectsPanel, NoisePanel, SharpenPanel } from './panels/DetailPanel';
import { DustPanel } from './panels/DustPanel';
import { CropPanel, TurnPanel } from './panels/GeometryPanel';
import { CurvesPanel, LightPanel } from './panels/TonePanel';
import { PickCursor } from './PickCursor';
import type { ScreenNow } from './drag-size';
import type { Fractions } from './picker';
import { regionToFrame, regionToScan } from './pick-geometry';
import {
  baseOf,
  curvesOf,
  colourOf,
  levelsIn,
  triple,
  withFittedBase,
  geometryOf,
  withColour,
  withGeometry,
  withCurve,
  withAutoLevels,
  withoutRollBalance,
  withLevels,
  isBlackAndWhite,
  type BaseSetting,
} from './recipe-parts';
import { changedTabs } from './tab-changes';
import { useTabStore, type DevelopTab } from './tab-store';
import { useCompare } from './use-compare';
import { useDetail, type FullSize } from './use-detail';
import { useDevelop, type PickView } from './use-develop';
import { useFrameTags } from './use-frame-tags';
import { useKeyMap } from './use-keymap';
import { usePicker } from './use-picker';
import { useViewport } from './use-viewport';
import { MAX_ZOOM, ceilingFor, isOneToOne, oneToOneZoom, panDelta } from './viewport';

/** Room kept around the picture while cropping, for the handles and the focus ring at its edges. */
export const CROP_MARGIN = 8;

/** "Saved" is said once the edit has rested this long, not after every change. */
export const SAVED_QUIET_MS = 1500;

/** What is being picked on the picture: the film base, the white or black point, or a neutral grey. */
type PickTarget = 'base' | 'neutral' | 'crop' | LevelsPoint;

interface Notice {
  tone: 'info' | 'error';
  text: string;
}

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/**
 * The Develop view: the open frame on a canvas with pan and zoom, a histogram of what is shown, a
 * before/after switch, and the filmstrip of the frames the Library was showing. The recipe panels
 * come with the issues that follow.
 */
export function DevelopView() {
  const { t } = useTranslation();
  const frame = useUiStore((s) => s.developFrame);
  const setView = useUiStore((s) => s.setView);
  // Jobs started elsewhere are followed here too (an open frame listens by itself).
  useLibraryEvents(!frame);
  return (
    <section aria-labelledby="develop-title" className={styles.view}>
      <h2 id="develop-title" className={styles.title} tabIndex={-1} data-view-heading>
        {t('develop.title')}
      </h2>
      {frame ? (
        <OpenFrame frame={frame} />
      ) : (
        <div className={styles.empty}>
          <p>{t('develop.noFrame')}</p>
          <button type="button" onClick={() => setView('library')}>
            {t('develop.toLibrary')}
          </button>
        </div>
      )}
    </section>
  );
}

const percent = (language: string, share: number) =>
  new Intl.NumberFormat(language, { style: 'percent', maximumFractionDigits: 1 }).format(share);

/**
 * The base picked on the frame, for an analysis; null for one that takes the roll's. The backend
 * reads that itself: the one on screen may be a guess that an import has just replaced, and would
 * then pass for a base the user picked (ADR 0024).
 */
function pickedBase(recipe: Recipe): [number, number, number] | null {
  const base = baseOf(recipe);
  return base.source === 'manual' ? base.rgb : null;
}

function OpenFrame({ frame }: { frame: DevelopFrame }) {
  const { t, i18n } = useTranslation();
  const setView = useUiStore((s) => s.setView);
  const openInDevelop = useUiStore((s) => s.openInDevelop);
  const revision = useLibraryStore((s) => s.revision);
  const query = useLibraryQuery();
  const frames = useFrames(query.fetchPage, query.queryKey, revision);
  // The stage and zoom the picture is drawn with, for the size of the quick pictures. It is set
  // below, once the viewport is known.
  const screen = useRef<ScreenNow | null>(null);
  const develop = useDevelop(frame.id, screen);
  const compare = useCompare(frame.id);
  const { preview, recipe, info } = develop;
  const readOnly = useLibraryStore((s) => s.library?.read_only ?? false);
  // Frames edited here change on disk, so the filmstrip's thumbnails follow the events.
  useLibraryEvents(true);

  // The `dust_removal` flag of the settings, read once when the view opens (null: not known).
  const [dustFlag, setDustFlag] = useState<boolean | null>(null);
  useEffect(() => {
    let alive = true;
    settingsGet().then(
      (settings) => {
        if (alive) setDustFlag(settings.flags?.dust_removal ?? null);
      },
      () => {
        // The panel then does not say anything about the flag.
      },
    );
    return () => {
      alive = false;
    };
  }, []);

  const [pick, setPick] = useState<PickTarget | null>(null);
  const blackAndWhite = recipe ? isBlackAndWhite(recipe) : false;
  const tab = useTabStore((s) => s.tab);
  const setTab = useTabStore((s) => s.setTab);
  // The tab's controls scroll. While a frame is loading there are none and the browser pulls the
  // scroller to its top, so the place is kept here and put back with the recipe.
  const loaded = recipe !== null;
  const scroller = useRef<HTMLDivElement>(null);
  const scrolled = useRef(0);
  useLayoutEffect(() => {
    if (loaded && scroller.current) scroller.current.scrollTop = scrolled.current;
  }, [loaded]);
  /** Opens another tab, at its top. Cropping and picking end: their controls are out of sight. */
  const openTab = (next: DevelopTab) => {
    if (next === tab) return;
    setPick(null);
    scrolled.current = 0;
    if (scroller.current) scroller.current.scrollTop = 0;
    setTab(next);
  };
  // The Colour tab's name is kept while the next frame is loading, so that it does not flicker.
  const toning = useRef(false);
  if (recipe) toning.current = blackAndWhite;
  // A black-and-white frame has no neutral to pick (the panel with the picker is not shown), so a
  // pick that was on when the frame became black and white is turned off.
  useEffect(() => {
    if (blackAndWhite) setPick((current) => (current === 'neutral' ? null : current));
  }, [blackAndWhite]);
  const [exporting, setExporting] = useState(false);
  const [applying, setApplying] = useState(false);
  const [presetsOpen, setPresetsOpen] = useState(false);
  const selection = useLibraryStore((s) => s.selected);
  const [guide, setGuide] = useState(false);
  // The aspect ratio the crop is locked to: an editing aid for this frame, not part of the recipe.
  const [ratio, setRatio] = useState<RatioState>(FREE_RATIO);
  const [working, setWorking] = useState(false);
  const [notice, setNotice] = useState<Notice | null>(null);
  // The size of the full-size picture, as the detail view reported it (the preview does not know it).
  // It sets the 1:1 zoom and, with it, how far the view may zoom in.
  const [fullSize, setFullSize] = useState<FullSize | null>(null);
  const known = fullSize?.frameId === frame.id ? fullSize : null;
  const oneToOne = known ? oneToOneZoom(Math.max(known.width, known.height)) : 0;
  const viewport = useViewport(
    preview ? { width: preview.width, height: preview.height } : null,
    pick === null,
    oneToOne > 0 ? ceilingFor(oneToOne) : MAX_ZOOM,
    pick === 'crop' ? CROP_MARGIN : 0,
  );
  screen.current = { stage: viewport.stage, zoom: viewport.view.zoom };
  // The clipping overlay is for one frame: another frame opens with it off. Not saved anywhere.
  const [clippingFrame, setClippingFrame] = useState<string | null>(null);
  const clipping = clippingFrame === frame.id;
  const toggleClipping = useCallback(
    () => setClippingFrame((current) => (current === frame.id ? null : frame.id)),
    [frame.id],
  );
  const { toggleBefore, setPickView, setRecipe, rerender, undo, redo, auto } = develop;
  const { fit, actual, zoomIn, zoomOut, zoomToValue } = viewport;
  const onFullSize = useCallback(
    (size: FullSize) =>
      setFullSize((was) =>
        was &&
        was.frameId === size.frameId &&
        was.width === size.width &&
        was.height === size.height
          ? was
          : size,
      ),
    [],
  );
  // Leaving the view (not a mere change of frame, whose first detail request replaces the picture)
  // gives the backend's full-size picture back. A failure is not worth telling the user.
  useEffect(
    () => () => {
      developReleaseDetail().catch(() => {});
    },
    [],
  );
  // At 1:1 or closer the picture is asked for at full size. It is the recipe the canvas shows, so
  // "before" shows the automatic one. Cropping and the pickers work on the preview.
  const detail = useDetail({
    frameId: frame.id,
    recipe: develop.showingBefore && auto ? auto : recipe,
    version: info,
    settled: !develop.dragging,
    enabled: develop.status === 'ready' && pick === null,
    view: viewport.view,
    stage: viewport.stage,
    picture: viewport.image,
    full: known,
    onFull: onFullSize,
  });
  // "1:1" before the size is known asks for it, and zooms once it arrives.
  const [wantOneToOne, setWantOneToOne] = useState(false);
  const { learnSize } = detail;
  const goOneToOne = () => {
    if (oneToOne > 0) zoomToValue(oneToOne);
    else {
      setWantOneToOne(true);
      learnSize();
    }
  };
  useEffect(() => {
    if (!wantOneToOne || oneToOne <= 0) return;
    setWantOneToOne(false);
    zoomToValue(oneToOne);
  }, [wantOneToOne, oneToOne, zoomToValue]);
  useEffect(() => setWantOneToOne(false), [frame.id]);
  // Compare mode: the reference follows the zoom and pan of this frame (kept across frames and
  // references), and its saved recipe is read again when `referenceRevision` changes.
  const [linkZoom, setLinkZoom] = useState(true);
  const [referenceRevision, setReferenceRevision] = useState(0);
  const refreshReference = useCallback(() => setReferenceRevision((n) => n + 1), []);
  const { view: currentView, image: currentImage } = viewport;
  const link = useMemo<LinkedTo | null>(
    () => (linkZoom ? { view: currentView, image: currentImage } : null),
    [linkZoom, currentView, currentImage],
  );

  // A new frame starts fitted to the stage, with nothing being picked.
  useEffect(() => {
    fit();
    setPick(null);
    setNotice(null);
    setRatio(FREE_RATIO);
  }, [frame.id, fit]);

  // Picking the base shows the whole scan (the rebate is outside the crop), turned and flipped like
  // the frame; the crop is edited on the whole scan as scanned; the other pickers show the frame as
  // edited. The picture goes back afterwards.
  const view: PickView | null =
    pick === null ? null : pick === 'crop' ? 'scan' : pick === 'base' ? 'base' : 'frame';
  useEffect(() => {
    setPickView(view);
    fit();
  }, [view, setPickView, fit]);

  // The crop is edited without drawing the edit (the picture on screen is the whole scan); when
  // that ends, the edit is drawn once.
  const wasCropping = useRef(false);
  useEffect(() => {
    if (wasCropping.current && pick !== 'crop') rerender();
    wasCropping.current = pick === 'crop';
  }, [pick, rerender]);

  const scan = info ? { width: info.width, height: info.height } : null;
  const turns = recipe ? geometryOf(recipe).rot90 : 0;
  const lockedTo = scan ? finishedRatio(ratio, scan, turns) : null;
  /** The locked ratio as width over height of the crop in fractions of the scan, or null. */
  const lock = scan && lockedTo !== null ? fractionRatio(ratioInScan(lockedTo, turns), scan) : null;

  const summary = frames.frameAt(frame.index);
  // An import may give the roll a better film base while this frame is open. Its saved points are
  // then moved with the base (ADR 0024), so the frame is read again. The store's rolls follow the
  // library's changes; a base set by hand is set from this view, which moves what it holds itself.
  const rollId = summary?.id === frame.id ? summary.roll_id : null;
  const roll = useLibraryStore((s) => s.rolls.find((r) => r.id === rollId));
  const measuredBase =
    roll?.film_base_rgb && roll.film_base_confidence !== null ? String(roll.film_base_rgb) : null;
  const heldBase = info?.roll_base ? String(info.roll_base) : null;
  // Looked at once for each automatic base the store shows: `info` also changes when the frame's
  // base is made the roll's default, before the store hears of it, and reading the frame again then
  // would drop the undo history.
  const { reload, openedFrame } = develop;
  const seenBase = useRef('');
  useEffect(() => {
    if (!measuredBase || !heldBase || openedFrame !== frame.id) return;
    const seen = `${frame.id} ${measuredBase}`;
    if (seenBase.current === seen) return;
    seenBase.current = seen;
    if (heldBase !== measuredBase) void reload();
  }, [frame.id, openedFrame, measuredBase, heldBase, reload]);
  const label = t('library.frameLabel', {
    n: summary?.id === frame.id ? summary.index_in_roll : frame.index + 1,
  });
  const { reference } = compare;
  const referenceSummary = reference ? frames.frameAt(reference.index) : undefined;
  const referenceLabel = reference
    ? t('library.frameLabel', {
        n:
          referenceSummary?.id === reference.id
            ? referenceSummary.index_in_roll
            : reference.index + 1,
      })
    : '';

  // The answer to something asked about a frame may come after another one was opened, and an edit
  // always goes to the frame on screen: a late answer must not overwrite that one.
  const onScreen = useRef(frame.id);
  onScreen.current = frame.id;
  const setAnswer = (next: Recipe) => {
    if (onScreen.current === frame.id) setRecipe(next);
  };
  // The recipe as it is now, for what is applied to it once an answer has come.
  const newest = useRef(recipe);
  newest.current = recipe;

  /**
   * Puts the open edit on another film base, its black and white points moved with it so that the
   * picture stays the same, as one undo step. An edit that changed while the answer was on its way
   * is asked for again, so nothing is lost. False when the frame is no longer open.
   */
  const changeBase = async (base: BaseSetting): Promise<boolean> => {
    for (;;) {
      const held = newest.current;
      if (!held || onScreen.current !== frame.id) return false;
      const moved = await recipeChangeBase(frame.id, held, base);
      if (newest.current !== held) continue;
      setAnswer(moved);
      return onScreen.current === frame.id;
    }
  };

  // The automatic recipe is fitted to the roll's base. A single level of a frame with a picked base
  // is reset to it on that base, asked for ahead so that the reset is immediate.
  const [onPicked, setOnPicked] = useState<{ auto: Recipe; base: string; recipe: Recipe } | null>(
    null,
  );
  const pickedKey = recipe ? (pickedBase(recipe)?.join(' ') ?? null) : null;
  useEffect(() => {
    const held = newest.current;
    if (!auto || !held || pickedKey === null) return;
    let alive = true;
    recipeChangeBase(frame.id, auto, baseOf(held)).then(
      (moved) => {
        if (alive) setOnPicked({ auto, base: pickedKey, recipe: moved });
      },
      () => {
        // The reset of a single level then stays off.
      },
    );
    return () => {
      alive = false;
    };
  }, [frame.id, auto, pickedKey]);
  const levelAuto =
    pickedKey === null
      ? auto
      : onPicked?.auto === auto && onPicked.base === pickedKey
        ? onPicked.recipe
        : null;

  /** A region of the shown picture as the sample commands take it (see pick-geometry.ts). */
  const toFrame = (region: Fractions, recipe: Recipe): Fractions | null =>
    scan ? regionToFrame(region, geometryOf(recipe), scan) : null;

  /** A click or box on the whole scan: the film base of this frame becomes what is under it. */
  const picked = async (region: Fractions) => {
    // One pick at a time: the picture stays up while the answer is on its way.
    if (!recipe || !scan || working) return;
    setWorking(true);
    try {
      const rgb = await developSampleBase(frame.id, regionToScan(region, geometryOf(recipe), scan));
      if (!(await changeBase({ source: 'manual', rgb: triple(rgb, 1) }))) return;
      setPick(null);
      setNotice({ tone: 'info', text: t('develop.base.picked') });
    } catch (error) {
      if (onScreen.current !== frame.id) return;
      setNotice({
        tone: 'error',
        text: t('develop.base.pickFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };
  /** A click or box on the frame: the colour axes are set so that what is under it is grey. */
  const pickedNeutral = async (region: Fractions) => {
    const area = recipe && toFrame(region, recipe);
    if (!recipe || !area) return;
    try {
      const color = await developSampleNeutral(frame.id, recipe, area);
      setAnswer(
        withColour(recipe, {
          red_cyan: color.red_cyan ?? 0,
          green_magenta: color.green_magenta ?? 0,
          blue_yellow: color.blue_yellow ?? 0,
        }),
      );
      setPick(null);
      setNotice({ tone: 'info', text: t('develop.colour.picked') });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.colour.pickFailed', { message: messageOf(error) }),
      });
    }
  };

  /** A click or box on the frame: the white or black point becomes what is under it. */
  const pickedLevel = async (region: Fractions, point: LevelsPoint) => {
    const area = recipe && toFrame(region, recipe);
    if (!recipe || !area) return;
    try {
      const levels = await developSampleLevels(frame.id, recipe, area, point);
      setAnswer(withLevels(recipe, levelsIn(levels)));
      setPick(null);
      setNotice({
        tone: 'info',
        text: t('develop.levels.picked', { kind: t(`develop.levels.${point}`).toLowerCase() }),
      });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.levels.pickFailed', { message: messageOf(error) }),
      });
    }
  };
  const picking =
    pick === 'base'
      ? develop.showingBase
      : pick !== null && pick !== 'crop' && develop.showingFrame;
  /** A region chosen with the mouse or the keyboard, for whatever is being picked. */
  const onRegion = (region: Fractions) => {
    if (pick === 'base') void picked(region);
    else if (pick === 'neutral') void pickedNeutral(region);
    else if (pick === 'white' || pick === 'black') void pickedLevel(region, pick);
  };
  const pickBox = usePicker({ stageRef: viewport.stageRef, active: picking, onPick: onRegion });
  /** The arrow keys on the picture itself move it, as a drag does. */
  const panKey = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (event.target !== event.currentTarget || viewport.fitting || pick !== null) return;
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const delta = panDelta(event.key, event.shiftKey);
    if (!delta) return;
    event.preventDefault();
    viewport.pan(delta);
  };

  /**
   * Finds the levels again, for the film base in use, and replaces the black and white points. A
   * balance an older version gave the roll goes with the old points it was made for (ADR 0035).
   */
  const autoLevels = async () => {
    if (!recipe) return;
    setWorking(true);
    try {
      const analysis = await developAnalyze(frame.id, pickedBase(recipe), null);
      const auto = analysis.auto_recipe;
      const fitted = withFittedBase(withAutoLevels(recipe, auto), auto);
      setAnswer(withoutRollBalance(fitted, roll?.color_balance));
      setNotice({ tone: 'info', text: t('develop.levels.autoDone') });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.levels.autoFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };

  /** Sets the master curve to the one of the Starting look, found for this frame's levels. */
  const applyStartingLook = async () => {
    if (!recipe) return;
    setWorking(true);
    try {
      const analysis = await developAnalyze(frame.id, pickedBase(recipe), null);
      setAnswer(withCurve(recipe, 'master', curvesOf(analysis.auto_recipe).master));
      setNotice({ tone: 'info', text: t('develop.curve.startingLookDone') });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.curve.startingLookFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };

  /** Puts a frame with a picked base back on the roll's, with the picture as it was. */
  const followRollBase = async () => {
    if (!recipe) return;
    setWorking(true);
    try {
      if (!(await changeBase({ source: 'roll', rgb: baseOf(recipe).rgb }))) return;
      setNotice({ tone: 'info', text: t('develop.base.rollBaseUsed') });
    } catch (error) {
      if (onScreen.current !== frame.id) return;
      setNotice({
        tone: 'error',
        text: t('develop.base.useRollFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };

  /** Makes this frame's picked base the roll's, which the frames that follow the roll then use. */
  const makeRollDefault = async () => {
    if (!recipe) return;
    setWorking(true);
    try {
      const rollId =
        summary?.id === frame.id ? summary.roll_id : (await frameGet(frame.id)).roll_id;
      await rollSetFilmBase(rollId, baseOf(recipe).rgb);
      // The frames that follow the roll were moved with its base; so are this frame's undo and redo
      // steps that follow it. One that cannot be moved here is moved when it is shown or saved.
      if (onScreen.current === frame.id) {
        await develop.moveHistory((step) =>
          baseOf(step).source === 'roll'
            ? recipeChangeBase(frame.id, step, baseOf(step)).catch(() => step)
            : Promise.resolve(step),
        );
      }
      await develop.refresh();
      refreshReference();
      setNotice({ tone: 'info', text: t('develop.base.rollDefaultSet') });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.base.rollDefaultFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };

  /** Makes the size of this frame's crop the roll's frame size, which detection uses for its frames. */
  const makeRollFrameSize = async () => {
    if (!recipe) return;
    setWorking(true);
    try {
      const rollId =
        summary?.id === frame.id ? summary.roll_id : (await frameGet(frame.id)).roll_id;
      const { crop } = geometryOf(recipe);
      await rollSetFrameSize(rollId, [crop.w, crop.h]);
      setNotice({ tone: 'info', text: t('develop.crop.rollFrameSet') });
    } catch (error) {
      setNotice({
        tone: 'error',
        text: t('develop.crop.rollFrameFailed', { message: messageOf(error) }),
      });
    } finally {
      setWorking(false);
    }
  };

  const open = useCallback(
    (next: FrameSummary, index: number) => openInDevelop(next.id, index),
    [openInDevelop],
  );
  const { armed, choose, leave: leaveCompare } = compare;
  /** A filmstrip click: chooses the reference while compare mode waits for one, else opens the frame. */
  const pickFromStrip = useCallback(
    (next: FrameSummary, index: number) => {
      if (armed && !reference && next.id !== frame.id) choose({ id: next.id, index });
      else open(next, index);
    },
    [armed, reference, frame.id, choose, open],
  );
  const { flush } = develop;
  /**
   * The reference becomes the open frame and the open frame the reference. The edit waiting to be
   * saved is saved first, so the old frame is shown with it as its reference.
   */
  const swap = async () => {
    if (!reference) return;
    const saved = await flush();
    if (!saved) {
      setNotice({ tone: 'error', text: t('develop.compare.swapSaveFailed') });
      return;
    }
    // The old frame, saved just now, is read again as the reference.
    refreshReference();
    choose({ id: frame.id, index: frame.index });
    openInDevelop(reference.id, reference.index);
  };
  const { total, load } = frames;
  const step = useCallback(
    async (delta: number) => {
      const index = frame.index + delta;
      if (index < 0 || index >= total) return;
      const [next] = await load(index, index);
      if (next) open(next, index);
    },
    [frame.index, total, load, open],
  );

  // The keys of the view (the user's own, from the settings). Typing in a field is left alone, and
  // so is anything while a dialog is open: its keys are the dialog's.
  const keyMap = useKeyMap();
  const repeating = useRef(false);
  useEffect(() => {
    /** A colour key moves its slider; holding it repeats with a lighter preview. */
    const nudgeColour = (move: { axis: ColourAxis; sign: 1 | -1 }, event: KeyboardEvent) => {
      const current = newest.current;
      if (!current || readOnly || working || pick !== null) return;
      const value = colourOf(current)[move.axis];
      const step = event.shiftKey ? COLOUR_FINE_STEP : COLOUR_STEP;
      const next = Math.min(100, Math.max(-100, value + step * move.sign));
      if (next === value) return;
      if (event.repeat) repeating.current = true;
      const changed = withColour(current, { [move.axis]: next });
      newest.current = changed;
      setRecipe(changed, { dragging: event.repeat });
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey || event.defaultPrevented) return;
      const target = event.target;
      if (
        target instanceof Element &&
        target.closest('input, textarea, select, [contenteditable="true"]')
      )
        return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      const action = actionForKey(keyMap, event.key);
      if (!action) return;
      event.preventDefault();
      const colour = COLOUR_ACTIONS[action];
      if (colour) {
        nudgeColour(colour, event);
        return;
      }
      switch (action) {
        case 'develop.toggleBefore':
          toggleBefore();
          break;
        case 'develop.toggleClipping':
          toggleClipping();
          break;
        case 'develop.previousFrame':
          void step(-1);
          break;
        case 'develop.nextFrame':
          void step(1);
          break;
        case 'develop.backToLibrary':
          // Escape first cancels picking, then leaves compare mode; only then does it leave the view.
          if (pick) setPick(null);
          else if (armed) leaveCompare();
          else setView('library');
          break;
        case 'develop.fit':
          fit();
          break;
        case 'develop.actualSize':
          actual();
          break;
        case 'develop.zoomIn':
          zoomIn();
          break;
        case 'develop.zoomOut':
          zoomOut();
          break;
      }
    };
    // A held colour key drew rough previews; the sharp one is drawn when it is let go.
    const onKeyUp = () => {
      if (!repeating.current) return;
      repeating.current = false;
      rerender();
    };
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', onKeyUp);
    return () => {
      window.removeEventListener('keydown', onKeyDown);
      window.removeEventListener('keyup', onKeyUp);
    };
  }, [
    keyMap,
    toggleBefore,
    toggleClipping,
    step,
    setView,
    fit,
    actual,
    zoomIn,
    zoomOut,
    pick,
    armed,
    leaveCompare,
    readOnly,
    working,
    setRecipe,
    rerender,
  ]);
  /** Undo, redo and the resets need a recipe that may be changed and nothing else under way. */
  const editable = recipe !== null && !readOnly && !working;

  /** Applies a preset to the open edit as one undo step; it previews and saves like any edit. */
  const applyPreset = async (preset: DevelopPreset): Promise<string> => {
    if (!recipe) return '';
    // An edit still waiting to be saved must not land after the preset.
    await develop.flush();
    const merged = await recipeMergeFields(recipe, preset.recipe, preset.fields);
    // Saved at once for the answer: a preset's points may be fitted to a base the roll has replaced,
    // and saving moves them (ADR 0024). The screen must hold the moved ones, or a later auto levels
    // or reset would leave a base and points that do not belong together. A save that fails is tried
    // again, and reported, by the autosave.
    const kept = await recipeSave(frame.id, merged).catch(() => merged);
    setAnswer(kept);
    return t('develop.presets.applied', { name: preset.name });
  };
  /** Puts the whole recipe back to the automatic one, as one step. */
  const resetAll = () => {
    if (!auto || !editable) return;
    // While the crop is edited on the whole scan the edit is not drawn, as for any other change.
    setRecipe(auto, pick === 'crop' ? { dragging: false, preview: false } : { dragging: false });
  };

  // Undo and redo: Ctrl or Cmd with Z, with Shift to redo (and Ctrl+Y). Fixed keys, not in the
  // keymap. A text field keeps them for its own undo; so does an open dialog.
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.defaultPrevented || event.altKey || !(event.ctrlKey || event.metaKey)) return;
      const key = event.key.toLowerCase();
      const redoing = (key === 'z' && event.shiftKey) || (key === 'y' && event.ctrlKey);
      const undoing = key === 'z' && !event.shiftKey;
      if (!redoing && !undoing) return;
      const target = event.target;
      if (target instanceof Element) {
        const field = target.closest('input, textarea, select, [contenteditable="true"]');
        const pressable =
          field instanceof HTMLInputElement &&
          ['checkbox', 'radio', 'range', 'button'].includes(field.type);
        if (field && !pressable) return;
      }
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      event.preventDefault();
      if (!editable) return;
      if (redoing) redo();
      else undo();
    };
    window.addEventListener('keydown', onKeyDown);
    return () => window.removeEventListener('keydown', onKeyDown);
  }, [editable, undo, redo]);
  const tags = useFrameTags(frame.id, rollId, revision);
  const frameName =
    tags.length > 0
      ? t('develop.canvasTagged', {
          frame: label,
          tags: new Intl.ListFormat(i18n.language, { style: 'short' }).format(tags),
        })
      : label;

  // What is read out. "Updating" and "Saving" come with every edit, so they are only shown.
  const stateText = develop.beforeUnavailable
    ? t('develop.beforeUnavailable')
    : develop.showBefore && !develop.showingBefore
      ? t('develop.beforeLoading')
      : develop.showingBefore
        ? t('develop.showingBefore')
        : '';
  useEffect(() => {
    if (stateText) announce(stateText);
  }, [stateText]);
  useEffect(() => {
    if (notice?.tone === 'info') announce(notice.text);
  }, [notice]);
  const detailShown = detail.layer !== null && detail.layer !== undefined;
  const detailSaid = useRef<string | null>(null);
  useEffect(() => {
    if (!detailShown || detailSaid.current === frame.id) return;
    detailSaid.current = frame.id;
    announce(t('develop.detailNotice'));
  }, [detailShown, frame.id, t]);
  useEffect(() => {
    if (develop.saveStatus !== 'saved') return;
    const timer = setTimeout(() => announce(t('develop.save.saved')), SAVED_QUIET_MS);
    return () => clearTimeout(timer);
  }, [develop.saveStatus, t]);
  const escapeKey = keyLabel(keyMap['develop.backToLibrary']);

  const bins = useMemo(() => (preview ? computeHistogram(preview.rgba) : null), [preview]);
  const lost = bins ? clippingShare(bins) : null;
  const zoomText = isOneToOne(viewport.view.zoom, oneToOne)
    ? t('develop.oneToOneText')
    : percent(i18n.language, viewport.view.zoom);
  // One line is kept for what the view is doing, with "Saved" after it, so that the controls do not
  // move at each step of a slider. At full size "Rendering detail" stands for "Updating".
  const stateLine =
    stateText || (develop.busy && preview && !detail.rendering ? t('develop.updating') : '');

  const tabLabels: Record<DevelopTab, string> = {
    film: t('develop.tabs.film'),
    crop: t('develop.tabs.crop'),
    basic: t('develop.tabs.basic'),
    colour: t(toning.current ? 'develop.tabs.toning' : 'develop.tabs.colour'),
    detail: t('develop.tabs.detail'),
  };
  const changed = changedTabs({
    recipe,
    auto,
    levelAuto,
    hasIr: info?.has_ir ?? false,
    dustFallback: info?.dust_fallback ?? null,
  });
  /** While the crop is edited on the whole scan the edit is not drawn. */
  const cropChange = (next: Recipe, options: { dragging: boolean; merge?: boolean }) =>
    setRecipe(next, pick === 'crop' ? { ...options, preview: false } : options);
  const panelProps = recipe && {
    recipe,
    auto,
    readOnly,
    working,
    onChange: setRecipe,
  };

  return (
    <div className={styles.frameView}>
      <div className={styles.toolbar} role="group" aria-label={t('develop.toolbar')}>
        <button type="button" onClick={() => setView('library')}>
          {t('develop.toLibrary')}
        </button>
        <span className={styles.frameName}>{label}</span>
        <HeldButton
          aria-pressed={develop.showBefore}
          disabled={develop.status !== 'ready'}
          onClick={toggleBefore}
        >
          {t('develop.before')}
        </HeldButton>
        <HeldButton
          aria-pressed={clipping}
          disabled={develop.status !== 'ready'}
          onClick={toggleClipping}
        >
          {t('develop.clipping.toggle')}
        </HeldButton>
        {clipping && (
          <span className={styles.clipLegend}>
            <span>
              <span
                className={styles.clipMark}
                data-keep-colours
                style={{ background: `rgb(${CLIP_COLOURS.white.join(' ')})` }}
                aria-hidden="true"
              />
              {t('develop.clipping.highlights')}
            </span>
            <span>
              <span
                className={styles.clipMark}
                data-keep-colours
                style={{ background: `rgb(${CLIP_COLOURS.black.join(' ')})` }}
                aria-hidden="true"
              />
              {t('develop.clipping.shadows')}
            </span>
          </span>
        )}
        <button type="button" aria-pressed={armed} onClick={compare.toggle}>
          {t('develop.compare.toggle')}
        </button>
        {armed && (
          <>
            <button type="button" disabled={!reference} onClick={() => void swap()}>
              {t('develop.compare.swap')}
            </button>
            <button type="button" aria-pressed={linkZoom} onClick={() => setLinkZoom((on) => !on)}>
              {t('develop.compare.link')}
            </button>
            <button type="button" onClick={leaveCompare}>
              {t('develop.compare.leave')}
            </button>
          </>
        )}
        <button type="button" onClick={() => setExporting(true)}>
          {t('export.open')}
        </button>
        <button type="button" disabled={readOnly} onClick={() => setApplying(true)}>
          {t('apply.open')}
        </button>
        <button type="button" onClick={() => setPresetsOpen(true)}>
          {t('develop.presets.open')}
        </button>
        <HeldButton disabled={!editable || !develop.canUndo} onClick={undo}>
          {t('develop.undo')}
        </HeldButton>
        <HeldButton disabled={!editable || !develop.canRedo} onClick={redo}>
          {t('develop.redo')}
        </HeldButton>
        <HeldButton disabled={!editable || !auto} onClick={resetAll}>
          {t('develop.resetAll')}
        </HeldButton>
        <span className={styles.spacer} />
        <button type="button" onClick={zoomOut} aria-label={t('develop.zoomOut')}>
          {t('develop.zoomOutText')}
        </button>
        <span className={styles.zoom}>
          <span className={a11y.visuallyHidden}>{t('develop.zoomLevel')} </span>
          <span>{zoomText}</span>
        </span>
        <button type="button" onClick={zoomIn} aria-label={t('develop.zoomIn')}>
          {t('develop.zoomInText')}
        </button>
        <HeldButton onClick={fit} disabled={viewport.fitting}>
          {t('develop.fit')}
        </HeldButton>
        <button type="button" onClick={actual}>
          {t('develop.actual')}
        </button>
        <HeldButton disabled={develop.status !== 'ready' || pick !== null} onClick={goOneToOne}>
          {t('develop.oneToOne')}
        </HeldButton>
      </div>

      {armed && !reference && (
        <Status className={styles.compareHint}>{t('develop.compare.hint')}</Status>
      )}
      <div className={styles.body}>
        <div className={styles.panes}>
          <div className={styles.pane}>
            {reference && (
              <p className={styles.paneCaption}>{t('develop.compare.current', { frame: label })}</p>
            )}
            {/* The picture takes focus so that the arrow keys can move it when it is zoomed. No
                standard widget role does that; while there is something to move, the application
                role says that it handles those keys. */}
            <div
              ref={viewport.stageRef}
              role={viewport.fitting || pick !== null ? 'group' : 'application'}
              tabIndex={0}
              aria-label={t('develop.picture')}
              onKeyDown={panKey}
              className={`${styles.stage} ${viewport.fitting || pick !== null ? '' : styles.pannable} ${
                pick !== null && pick !== 'crop' && (develop.showingBase || develop.showingFrame)
                  ? styles.picking
                  : ''
              }`}
              aria-busy={develop.busy}
            >
              {preview && (
                <Canvas
                  preview={preview}
                  label={
                    develop.showingScan
                      ? t('develop.cropLabel', { frame: frameName })
                      : develop.showingBase
                        ? t('develop.base.scanLabel', { frame: frameName })
                        : develop.showingFrame
                          ? t('develop.pickFrameLabel', { frame: frameName })
                          : frameName
                  }
                  view={viewport.view}
                />
              )}
              {/* Keyed by request, so the one shown before keeps its canvas when it goes below. */}
              {[detail.under, detail.layer].map(
                (region) =>
                  region && (
                    <DetailLayer
                      key={region.seq}
                      detail={region}
                      label={
                        region === detail.layer
                          ? t('develop.detailLabel', { frame: label })
                          : undefined
                      }
                      view={viewport.view}
                    />
                  ),
              )}
              {preview && clipping && pick === null && (
                <ClipLayer preview={preview} view={viewport.view} />
              )}
              {preview && recipe && pick === 'crop' && develop.showingScan && (
                <CropOverlay
                  crop={geometryOf(recipe).crop}
                  style={pictureStyle(preview, viewport.view)}
                  disabled={readOnly || working}
                  lock={lock}
                  label={t('develop.crop.area')}
                  onChange={(crop, options) =>
                    setRecipe(withGeometry(recipe, { crop }), { ...options, preview: false })
                  }
                />
              )}
              {preview && guide && pick === null && (
                <div
                  className={styles.guide}
                  data-keep-colours
                  style={pictureStyle(preview, viewport.view)}
                  aria-hidden="true"
                />
              )}
              {preview && picking && (
                <PickCursor
                  // Another picker is another cursor: it takes focus and knows what opened it.
                  key={pick}
                  picture={preview}
                  style={pictureStyle(preview, viewport.view)}
                  onPick={onRegion}
                  onCancel={() => setPick(null)}
                />
              )}
              {pickBox && <div className={styles.pickBox} style={pickBox} />}
              {develop.showingBefore && (
                <span className={styles.badge}>{t('develop.beforeBadge')}</span>
              )}
              {develop.status === 'opening' && (
                <Status className={styles.message}>{t('develop.opening')}</Status>
              )}
              {develop.status === 'error' && (
                <p role="alert" className={styles.message}>
                  {t('develop.openFailed', { message: develop.error })}
                </p>
              )}
              {develop.status === 'ready' && !preview && (
                <Status className={styles.message}>{t('develop.rendering')}</Status>
              )}
            </div>
          </div>
          {reference && (
            <ComparePane
              key={reference.id}
              id={reference.id}
              frameLabel={referenceLabel}
              link={link}
              revision={referenceRevision}
            />
          )}
        </div>
        <aside className={styles.side} aria-label={t('develop.side')}>
          <div className={styles.sideHead}>
            <Histogram
              data={bins}
              channels={blackAndWhite ? 'luma' : 'rgb'}
              label={t('develop.histogram.label')}
              caption={
                lost
                  ? t('develop.histogram.clipping', {
                      black: percent(i18n.language, lost.black),
                      white: percent(i18n.language, lost.white),
                    })
                  : undefined
              }
            />
            <div className={styles.statusArea}>
              {/* Shown here, and read out by the effects above (`aria-live="off"`). */}
              <div className={styles.statusLine}>
                <p role="status" aria-live="off" className={styles.state}>
                  {stateLine}
                </p>
                {detail.rendering && (
                  <p role="status" aria-live="off" className={styles.state}>
                    {t('develop.detailRendering')}
                  </p>
                )}
                {detail.layer && !detail.rendering && !stateLine && (
                  <p className={styles.state}>{t('develop.detailNotice')}</p>
                )}
                {develop.saveStatus !== 'error' && (
                  <p key="state" role="status" aria-live="off" className={styles.state}>
                    {develop.saveStatus === 'saving'
                      ? t('develop.save.saving')
                      : develop.saveStatus === 'saved'
                        ? t('develop.save.saved')
                        : ''}
                  </p>
                )}
              </div>
              {detail.error && (
                <p role="alert" className={styles.state}>
                  {t('develop.detailFailed', { message: detail.error })}
                </p>
              )}
              {develop.renderError && (
                <p role="alert" className={styles.state}>
                  {t('develop.renderFailed', { message: develop.renderError })}
                </p>
              )}
              {notice?.tone === 'info' && (
                <p role="status" aria-live="off" className={styles.state}>
                  {notice.text}
                </p>
              )}
              {notice?.tone === 'error' && (
                <p role="alert" className={styles.state}>
                  {notice.text}
                </p>
              )}
              {readOnly && <p className={styles.state}>{t('develop.readOnly')}</p>}
              {develop.saveStatus === 'error' && (
                <p key="failed" role="alert" className={styles.state}>
                  {t('develop.save.failed', { message: develop.saveError })}
                </p>
              )}
            </div>
            <TabList selected={tab} labels={tabLabels} changed={changed} onSelect={openTab} />
          </div>
          <div
            ref={scroller}
            className={styles.sideScroll}
            onScroll={(event) => {
              if (loaded) scrolled.current = event.currentTarget.scrollTop;
            }}
          >
            <TabPanel tab="film" selected={tab}>
              {panelProps && (
                <>
                  <FilmBasePanel
                    escapeKey={escapeKey}
                    recipe={panelProps.recipe}
                    rollBase={info?.roll_base ? triple(info.roll_base, 1) : null}
                    rollBaseConfidence={info?.roll_base_confidence ?? null}
                    readOnly={readOnly}
                    pick={pick === 'neutral' || pick === 'crop' ? null : pick}
                    pickReady={pick === 'base' ? develop.showingBase : develop.showingFrame}
                    working={working}
                    onPickChange={setPick}
                    onUseRollBase={() => void followRollBase()}
                    onUseAsRollDefault={() => void makeRollDefault()}
                  />
                  <LevelsPanel
                    {...panelProps}
                    escapeKey={escapeKey}
                    levelAuto={levelAuto}
                    pick={pick === 'neutral' || pick === 'crop' ? null : pick}
                    pickReady={pick === 'base' ? develop.showingBase : develop.showingFrame}
                    onPickChange={setPick}
                    onAutoLevels={() => void autoLevels()}
                  />
                  {info?.has_ir && (
                    <DustPanel {...panelProps} flagOn={dustFlag} fallback={info.dust_fallback} />
                  )}
                </>
              )}
            </TabPanel>
            <TabPanel tab="crop" selected={tab}>
              {panelProps && (
                <>
                  <CropPanel
                    {...panelProps}
                    cropping={pick === 'crop'}
                    cropReady={develop.showingScan}
                    onCroppingChange={(on) => setPick(on ? 'crop' : null)}
                    escapeKey={escapeKey}
                    onUseAsRollFrameSize={() => void makeRollFrameSize()}
                    detected={develop.detected}
                    ratio={ratio}
                    onRatioChange={setRatio}
                    scan={scan}
                    onChange={cropChange}
                  />
                  <TurnPanel
                    {...panelProps}
                    onGuideChange={setGuide}
                    ratio={ratio}
                    scan={scan}
                    onChange={cropChange}
                  />
                </>
              )}
            </TabPanel>
            <TabPanel tab="basic" selected={tab}>
              {panelProps && (
                <>
                  <LightPanel {...panelProps} />
                  {blackAndWhite ? (
                    <PaperGradePanel {...panelProps} />
                  ) : (
                    <ColourBalancePanel
                      {...panelProps}
                      escapeKey={escapeKey}
                      picking={pick === 'neutral'}
                      pickReady={develop.showingFrame}
                      onPickingChange={(on) => setPick(on ? 'neutral' : null)}
                    />
                  )}
                  <CurvesPanel
                    {...panelProps}
                    onApplyStartingLook={() => void applyStartingLook()}
                  />
                </>
              )}
            </TabPanel>
            <TabPanel tab="colour" selected={tab}>
              {panelProps &&
                (blackAndWhite ? (
                  <ToningPanel {...panelProps} />
                ) : (
                  <>
                    <MixerPanel {...panelProps} />
                    <SplitTonePanel {...panelProps} />
                    <MonoPanel {...panelProps} />
                  </>
                ))}
            </TabPanel>
            <TabPanel tab="detail" selected={tab}>
              {panelProps && (
                <>
                  <NoisePanel {...panelProps} blackAndWhite={blackAndWhite} />
                  <SharpenPanel {...panelProps} />
                  <EffectsPanel {...panelProps} />
                </>
              )}
            </TabPanel>
          </div>
        </aside>
      </div>

      {exporting && <ExportDialog frameIds={[frame.id]} open onClose={() => setExporting(false)} />}
      {applying && (
        <ApplySettingsDialog
          open
          onClose={() => setApplying(false)}
          onApplied={refreshReference}
          sources={[frame.id]}
          selected={[...selection]}
        />
      )}

      {presetsOpen && (
        <DevelopPresetsDialog
          mode="manage"
          onClose={() => setPresetsOpen(false)}
          onApply={applyPreset}
          canApply={editable}
          current={recipe}
        />
      )}

      <Filmstrip
        frames={frames}
        currentId={frame.id}
        currentIndex={frame.index}
        referenceId={reference?.id ?? null}
        onOpen={pickFromStrip}
        choosing={armed && !reference}
        onStep={(delta) => void step(delta)}
      />
    </div>
  );
}
