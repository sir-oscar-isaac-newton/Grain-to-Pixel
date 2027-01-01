import { useCallback, useEffect, useRef, useState, type RefObject } from 'react';
import { clampCrop } from './crop';
import {
  NOTHING_LEARNED,
  chooseEdge,
  cropShare,
  learn,
  neededEdge,
  openingEdge,
  type DragModel,
  type ScreenNow,
} from './drag-size';
import { geometryOf } from './recipe-parts';
import { nextRenderSeq } from './render-seq';
import { useHistory } from './use-history';
import type { Size } from './viewport';
import {
  IpcError,
  developAnalyze,
  developOpen,
  developRender,
  logClientEvent,
  recipeSave,
  type DevelopAnalysis,
  type DevelopInfo,
  type Preview,
  type Recipe,
} from '../../shared/ipc';

/** Long edge of the sharp preview: once a frame is open, and once a drag is released or rests. */
export const RELEASE_EDGE = 2048;
/** A held slider that has not moved for this long is given the sharp preview. */
export const REST_MS = 200;
/** A changed recipe is saved once it has been left alone for this long. */
export const SAVE_DELAY_MS = 500;

/** The geometry that shows the whole scan: no crop, no turn, no straightening (for picking). */
export const WHOLE_SCAN_GEOMETRY = {
  crop: { x: 0, y: 0, w: 1, h: 1 },
  angle_deg: 0,
  rot90: 0,
  flip_h: false,
  flip_v: false,
};

/** What {@link Develop.setRecipe} takes besides the recipe. */
export interface SetRecipeOptions {
  dragging?: boolean;
  preview?: boolean;
  merge?: boolean;
}

export type DevelopStatus = 'idle' | 'opening' | 'ready' | 'error';
export type SaveStatus = 'idle' | 'saving' | 'saved' | 'error';

/** What the picture shows while something is being picked on it. */
export type PickView = 'scan' | 'base' | 'frame';

/** The frame the analysis found, as fractions of the scan, and how sure it is (0 to 1). */
export interface DetectedFrame {
  rect: { x: number; y: number; w: number; h: number };
  confidence: number;
}

type Slot = 'after' | 'before' | 'pick';

interface State {
  status: DevelopStatus;
  /** Why the frame could not be opened. */
  error: string | null;
  /** The frame `info` and the recipe belong to. */
  openedFrame: string | null;
  info: DevelopInfo | null;
  /** The recipe being edited (starts as the saved one). */
  recipe: Recipe | null;
  /** The automatic recipe (the reference for "before"); null until the analysis is done. */
  auto: Recipe | null;
  /** The analysis failed, so "before" cannot be shown. */
  autoFailed: boolean;
  /** The frame the analysis found, and how sure it is (0 to 1); null until the analysis is done. */
  detected: DetectedFrame | null;
  after: Preview | null;
  before: Preview | null;
  /** The picture picking is done on: the whole scan (turned or not), or the frame as edited. */
  pick: Preview | null;
  /** The backend's message when a render failed; the last picture stays. */
  renderError: string | null;
  showBefore: boolean;
  pickView: PickView | null;
  saveStatus: SaveStatus;
  saveError: string | null;
  /** Renders asked for and not answered yet. */
  pending: number;
  /** The last change was part of a drag (or a held key) that has not been let go yet. */
  dragging: boolean;
}

const EMPTY: State = {
  status: 'idle',
  error: null,
  openedFrame: null,
  info: null,
  recipe: null,
  auto: null,
  autoFailed: false,
  detected: null,
  after: null,
  before: null,
  pick: null,
  renderError: null,
  showBefore: false,
  pickView: null,
  saveStatus: 'idle',
  saveError: null,
  pending: 0,
  dragging: false,
};

export interface Develop {
  status: DevelopStatus;
  error: string | null;
  info: DevelopInfo | null;
  /** The frame `info` belongs to; while another one is being opened it is not yet that one. */
  openedFrame: string | null;
  recipe: Recipe | null;
  /** The automatic recipe (what the resets go back to); null until the analysis is done. */
  auto: Recipe | null;
  /**
   * The picture to show now: the picking view while picking (once it has arrived), else the "before"
   * one when it is on and has arrived, else the edit.
   */
  preview: Preview | null;
  showBefore: boolean;
  /** "Before" is on and its picture is on screen. */
  showingBefore: boolean;
  /** "Before" cannot be shown: the automatic recipe is not known (the analysis failed). */
  beforeUnavailable: boolean;
  /** The frame the analysis found and how sure it is; null until the analysis is done. */
  detected: DetectedFrame | null;
  /** The picture on screen is the whole uncropped scan as scanned, for editing the crop. */
  showingScan: boolean;
  /** The picture on screen is the whole scan turned and flipped like the frame, to pick the film base. */
  showingBase: boolean;
  /** The picture on screen is the frame as edited, for the neutral and levels pickers. */
  showingFrame: boolean;
  busy: boolean;
  /** A slider is being dragged (or a colour key held): the recipe is not settled yet. */
  dragging: boolean;
  renderError: string | null;
  /** Whether the recipe is being saved, was saved, or could not be. */
  saveStatus: SaveStatus;
  saveError: string | null;
  toggleBefore: () => void;
  /**
   * Shows the whole scan as scanned (`scan`), the whole scan turned and flipped (`base`) or the frame
   * as edited (`frame`) instead of the picture, or goes back to the picture with `null`.
   */
  setPickView: (view: PickView | null) => void;
  /**
   * Changes the recipe, asks for a new preview, and saves the recipe after {@link SAVE_DELAY_MS}
   * without further changes. While `dragging` the preview is a smaller one, asked for at once, or
   * as soon as the one on its way is answered, and a sharp one follows when the pointer rests for
   * {@link REST_MS}; otherwise it is at {@link RELEASE_EDGE} at once. With `preview: false` no
   * preview is asked for (the picture on screen is not the edit, as while the crop is edited on
   * the whole scan); {@link Develop.rerender} draws it afterwards.
   *
   * Every call goes through the undo history: a change with `dragging` false is one step, and a run
   * of `dragging` changes closed by the release is one step (whether or not a preview is asked for).
   * With `merge` (a slider reset) the change replaces the newest step if that is recent and changed
   * only the same fields (a double click on a slider's track is one step).
   */
  setRecipe: (recipe: Recipe, options?: SetRecipeOptions) => void;
  /** Asks for a preview of the recipe as it is now. */
  rerender: () => void;
  /** The last change is undone (the recipe goes back to what it was; it is previewed and saved). */
  undo: () => void;
  /** The last undone change is made again. */
  redo: () => void;
  canUndo: boolean;
  canRedo: boolean;
  /**
   * Puts `move(step)` in the place of every undo and redo step, for a change that leaves the edit
   * itself alone but moves what the steps were fitted to (the roll's film base set by hand). Given
   * up if another frame is opened meanwhile.
   */
  moveHistory: (move: (step: Recipe) => Promise<Recipe>) => Promise<void>;
  /**
   * Reads the frame's settings again (the roll's film base may have changed) and renders it
   * afresh. The recipe being edited is kept.
   */
  refresh: () => Promise<void>;
  /**
   * Reads the frame again after an import gave the roll a better film base: the saved black and
   * white points moved with it, so the recipe being edited and its undo steps are behind. The edit
   * waiting to be saved is saved first (the backend moves it too), then the saved recipe is taken
   * over and the history starts again.
   */
  reload: () => Promise<void>;
  /**
   * Saves the edit that is waiting to be saved, now. Resolves true when nothing is left waiting
   * (it was saved, or there was nothing), false when the save failed.
   */
  flush: () => Promise<boolean>;
}

/** The detected frame as plain numbers (a NaN travels as null, and counts as no confidence). */
function detectedOf(analysis: DevelopAnalysis): DetectedFrame {
  const rect = analysis.frame_rect;
  const confidence = analysis.frame_confidence;
  return {
    rect: clampCrop({ x: rect.x ?? 0, y: rect.y ?? 0, w: rect.w ?? 1, h: rect.h ?? 1 }),
    confidence: typeof confidence === 'number' && Number.isFinite(confidence) ? confidence : 0,
  };
}

function messageOf(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

/** What was learned about the time drag pictures take, kept for as long as the window lives. */
let learned: DragModel = NOTHING_LEARNED;

/** Forgets the learned times (for tests). */
export function forgetDragTimes(): void {
  learned = NOTHING_LEARNED;
}

/** The drag requests of the open frame: one at most is unanswered. */
interface Drag {
  flying: boolean;
  /** The newest recipe that came meanwhile; it is all that is sent after the answer. */
  waiting: Recipe | null;
  /** The recipe the held pointer rests on, whose sharp picture is still to be asked for. */
  rested: Recipe | null;
}

/** What came of a request: a picture, none, or the frame was left before the answer. */
type Outcome = 'drawn' | 'superseded' | 'failed' | 'left';

const noDrag = (): Drag => ({ flying: false, waiting: null, rested: null });

/**
 * Opens a frame for editing and keeps its preview up to date. A frame opens with a picture of the
 * size on screen and then the sharp one. While a slider is dragged, one request at a time is made,
 * at a size this computer can keep up with (see `drag-size.ts`). Every render request carries a
 * sequence number; a picture older than the newest one shown is dropped, and so is one that
 * belongs to a frame that is no longer open. A request the backend superseded (`Cancelled`) is not
 * a failure. Edits are saved without being asked, and a pending save is made when another frame
 * is opened or the view closes. `screen` is the stage and zoom the picture is drawn with.
 */
export function useDevelop(frameId: string | null, screen?: RefObject<ScreenNow | null>): Develop {
  const [state, setState] = useState<State>(EMPTY);
  const frame = useRef<string | null>(null);
  const generation = useRef(0);
  const accepted = useRef<Record<Slot, number>>({ after: -1, before: -1, pick: -1 });
  const restTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const drag = useRef<Drag>(noDrag());
  /** The size of the open frame's scan. */
  const scan = useRef<Size | null>(null);
  /** Requests not answered yet, and the number of those made for the edit so far. */
  const unanswered = useRef(0);
  const afterAsks = useRef(0);
  /** The last request for "before" or the picking view, which a later one would supersede... */
  const others = useRef<Promise<unknown>>(Promise.resolve());
  /** ...and how many were made, since each supersedes the edit's own request. */
  const otherAsks = useRef(0);
  const saveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const pendingSave = useRef<{ id: string; recipe: Recipe } | null>(null);
  /** The frame whose answer to `developOpen` is on screen, if any. */
  const opened = useRef<string | null>(null);
  /** Settles when every save that was sent has been answered. */
  const saving = useRef<Promise<unknown>>(Promise.resolve());
  const latestRecipe = useRef<Recipe | null>(null);
  latestRecipe.current = state.recipe;
  const {
    canUndo,
    canRedo,
    record,
    undo: undoStep,
    redo: redoStep,
    steps,
    replaceSteps,
    clear,
  } = useHistory<Recipe>();

  /** Asks for a picture, takes the answer and resolves to what came of it. */
  const send = useCallback(
    async (id: string, recipe: Recipe, edge: number, slot: Slot, gen: number): Promise<Outcome> => {
      const seq = nextRenderSeq();
      unanswered.current += 1;
      if (slot === 'after') afterAsks.current += 1;
      else otherAsks.current += 1;
      setState((s) => ({ ...s, pending: s.pending + 1 }));
      let picture: Preview | null = null;
      let failure: string | null = null;
      try {
        picture = await developRender(id, recipe, edge, seq);
      } catch (error) {
        if (!(error instanceof IpcError && error.error.code === 'Cancelled')) {
          failure = messageOf(error);
        }
      }
      unanswered.current -= 1;
      if (gen !== generation.current) return 'left';
      // Decided here, once, and not inside the updater below: React may run an updater more than
      // once, and the second run would find the sequence number already taken.
      let fresh: Preview | null = null;
      if (picture && picture.seq > accepted.current[slot]) {
        accepted.current[slot] = picture.seq;
        fresh = picture;
      }
      setState((s) => {
        const next = { ...s, pending: s.pending - 1 };
        if (failure) next.renderError = failure;
        if (fresh) {
          next[slot] = fresh;
          next.renderError = null;
        }
        return next;
      });
      if (picture) return 'drawn';
      return failure === null ? 'superseded' : 'failed';
    },
    [],
  );

  /**
   * Waits until no "before" or picking picture is on its way, which a request made now would
   * supersede; resolves true when the picture of `recipe` is then still wanted: no request for the
   * edit was made since number `asked`, and the recipe has not changed.
   */
  const stillWanted = useCallback(async (recipe: Recipe, asked: number, gen: number) => {
    let last;
    do {
      last = others.current;
      await last;
    } while (last !== others.current);
    return (
      gen === generation.current && afterAsks.current === asked && latestRecipe.current === recipe
    );
  }, []);

  /**
   * Asks for the sharp picture of the edit. The backend keeps one newest request for a frame, so
   * "before" or a picking view asked for meanwhile supersedes this one; it is then made again,
   * or the smaller or older picture on screen would stay.
   */
  const sendSharp = useCallback(
    async (id: string, recipe: Recipe, gen: number) => {
      for (;;) {
        const sent = send(id, recipe, RELEASE_EDGE, 'after', gen);
        const asked = afterAsks.current;
        const beside = otherAsks.current;
        if ((await sent) !== 'superseded' || otherAsks.current === beside) return;
        if (!(await stillWanted(recipe, asked, gen))) return;
      }
    },
    [send, stillWanted],
  );

  /** Forgets the drag work not sent yet; a request on its way is left to be answered. */
  const dropDrag = useCallback(() => {
    clearTimeout(restTimer.current);
    drag.current.waiting = null;
    drag.current.rested = null;
  }, []);

  /**
   * Sends what the drag wants next, unless a drag request is unanswered: the newest waiting recipe,
   * small, or else the sharp picture of the one the pointer rests on. So the picture keeps moving at
   * any speed of the pointer, and no drag request supersedes another.
   */
  const pumpDrag = useCallback(
    function pump(gen: number) {
      const mine = drag.current;
      const id = frame.current;
      if (gen !== generation.current || !id || mine.flying) return;
      const recipe = mine.waiting;
      if (!recipe) {
        const rested = mine.rested;
        mine.rested = null;
        if (rested) void sendSharp(id, rested, gen);
        return;
      }
      mine.waiting = null;
      mine.flying = true;
      const now = screen?.current;
      const needed =
        now && scan.current && now.stage.width > 0 && now.stage.height > 0
          ? neededEdge(
              now.zoom,
              window.devicePixelRatio,
              cropShare(geometryOf(recipe).crop, scan.current),
            )
          : null;
      const choice = chooseEdge(learned, needed);
      learned = choice.model;
      // A request made beside another one takes longer than a drag's does; it is not learned from.
      const alone = unanswered.current === 0;
      const started = performance.now();
      void send(id, recipe, choice.edge, 'after', gen).then((outcome) => {
        if (outcome === 'drawn' && alone)
          learned = learn(learned, choice.edge, performance.now() - started);
        if (drag.current !== mine) return;
        mine.flying = false;
        pump(gen);
      });
    },
    [send, sendSharp, screen],
  );

  /** Saves the recipe waiting to be saved, if there is one. `report` says whether to show it. */
  const flushSave = useCallback(async (report: boolean, gen: number) => {
    clearTimeout(saveTimer.current);
    const job = pendingSave.current;
    if (!job) return;
    pendingSave.current = null;
    if (report && gen === generation.current) {
      setState((s) => ({ ...s, saveStatus: 'saving', saveError: null }));
    }
    try {
      const sent = recipeSave(job.id, job.recipe);
      saving.current = Promise.allSettled([saving.current, sent]);
      await sent;
      if (report && gen === generation.current && !pendingSave.current) {
        setState((s) => ({ ...s, saveStatus: 'saved' }));
      }
    } catch (error) {
      if (report && gen === generation.current) {
        // Kept, so the next change (or the next flush) tries again with the newest recipe.
        pendingSave.current ??= job;
        setState((s) => ({ ...s, saveStatus: 'error', saveError: messageOf(error) }));
      } else if (!report) {
        // Leaving the frame: there is no screen to tell, so the log keeps the record.
        void logClientEvent(
          'Warn',
          `An edit could not be saved when its frame was closed: ${messageOf(error)}`,
        );
      }
    }
  }, []);

  // Opens the frame, shows it, and finds the automatic recipe in the background.
  useEffect(() => {
    generation.current += 1;
    const gen = generation.current;
    clearTimeout(restTimer.current);
    drag.current = noDrag();
    others.current = Promise.resolve();
    scan.current = null;
    accepted.current = { after: -1, before: -1, pick: -1 };
    frame.current = frameId;
    opened.current = null;
    // The history belongs to the frame that was open.
    clear();
    if (!frameId) {
      setState(EMPTY);
      return;
    }
    setState({ ...EMPTY, status: 'opening' });
    void (async () => {
      try {
        const info = await developOpen(frameId);
        if (gen !== generation.current) return;
        latestRecipe.current = info.recipe;
        opened.current = frameId;
        scan.current = { width: info.width, height: info.height };
        setState((s) => ({
          ...s,
          status: 'ready',
          openedFrame: frameId,
          info,
          recipe: info.recipe,
        }));
        // First a picture of the size on screen, which is quick, then the sharp one.
        const first = openingEdge(
          screen?.current?.stage ?? null,
          scan.current,
          geometryOf(info.recipe),
          window.devicePixelRatio,
        );
        if (Math.max(info.width, info.height) <= first) {
          void sendSharp(frameId, info.recipe, gen);
        } else {
          const answered = send(frameId, info.recipe, first, 'after', gen);
          const asked = afterAsks.current;
          void answered.then(async () => {
            // An edit or a newer request since has its own picture; this recipe is then old.
            if (await stillWanted(info.recipe, asked, gen)) {
              void sendSharp(frameId, info.recipe, gen);
            }
          });
        }
        developAnalyze(frameId, null, null).then(
          (analysis) => {
            if (gen === generation.current) {
              setState((s) => ({
                ...s,
                auto: analysis.auto_recipe,
                detected: detectedOf(analysis),
              }));
            }
          },
          () => {
            // The edit itself is not affected; only "before" cannot be shown.
            if (gen === generation.current) setState((s) => ({ ...s, autoFailed: true }));
          },
        );
      } catch (error) {
        if (gen === generation.current) {
          setState((s) => ({ ...s, status: 'error', error: messageOf(error) }));
        }
      }
    })();
    return () => {
      // A new frame, or the view closing: nothing from this frame is wanted any more, except the
      // edit that was waiting to be saved.
      void flushSave(false, gen);
      generation.current += 1;
      clearTimeout(restTimer.current);
      drag.current = noDrag();
    };
  }, [frameId, send, sendSharp, stillWanted, flushSave, clear, screen]);

  // "Before" is rendered the first time it is wanted, from the automatic recipe.
  const { showBefore, auto, before, status, pickView, pick } = state;
  useEffect(() => {
    if (!showBefore || !auto || before || status !== 'ready' || !frame.current) return;
    others.current = send(frame.current, auto, RELEASE_EDGE, 'before', generation.current);
  }, [showBefore, auto, before, status, send]);

  // The picking view is rendered when picking starts, from the recipe as it is then.
  useEffect(() => {
    const recipe = latestRecipe.current;
    if (!pickView || pick || status !== 'ready' || !frame.current || !recipe) return;
    // The whole scan as scanned (to edit the crop), the whole scan turned and flipped like the frame
    // (for the film base), or the frame as edited. A picked region is mapped back by pick-geometry.ts.
    const { rot90, flip_h, flip_v } = geometryOf(recipe);
    const geometry =
      pickView === 'scan'
        ? WHOLE_SCAN_GEOMETRY
        : pickView === 'base'
          ? { ...WHOLE_SCAN_GEOMETRY, rot90, flip_h, flip_v }
          : recipe.geometry;
    const shown = { ...recipe, geometry } as Recipe;
    others.current = send(frame.current, shown, RELEASE_EDGE, 'pick', generation.current);
  }, [pickView, pick, status, send]);

  /** Shows, previews and saves a recipe, without telling the history. */
  const apply = useCallback(
    (recipe: Recipe, options?: { dragging?: boolean; preview?: boolean }) => {
      const id = frame.current;
      if (!id) return;
      const gen = generation.current;
      latestRecipe.current = recipe;
      setState((s) => ({
        ...s,
        recipe,
        dragging: options?.dragging === true,
        saveStatus: s.saveStatus === 'error' ? 'idle' : s.saveStatus,
      }));
      if (options?.preview === false) {
        // Nothing to draw: the picture on screen is not the edit.
        dropDrag();
      } else if (options?.dragging) {
        clearTimeout(restTimer.current);
        drag.current.waiting = recipe;
        drag.current.rested = null;
        pumpDrag(gen);
        restTimer.current = setTimeout(() => {
          drag.current.rested = recipe;
          pumpDrag(gen);
        }, REST_MS);
      } else {
        dropDrag();
        void sendSharp(id, recipe, gen);
      }
      pendingSave.current = { id, recipe };
      clearTimeout(saveTimer.current);
      saveTimer.current = setTimeout(() => {
        void flushSave(true, gen);
      }, SAVE_DELAY_MS);
    },
    [sendSharp, flushSave, pumpDrag, dropDrag],
  );

  const setRecipe = useCallback(
    (recipe: Recipe, options?: SetRecipeOptions) => {
      const before = latestRecipe.current;
      if (!frame.current || !before) return;
      record(before, recipe, options?.dragging === true, options?.merge === true);
      apply(recipe, options);
    },
    [record, apply],
  );

  const undo = useCallback(() => {
    const current = latestRecipe.current;
    const previous = current && undoStep(current);
    if (previous) apply(previous);
  }, [undoStep, apply]);

  const redo = useCallback(() => {
    const current = latestRecipe.current;
    const next = current && redoStep(current);
    if (next) apply(next);
  }, [redoStep, apply]);

  const moveHistory = useCallback(
    async (move: (step: Recipe) => Promise<Recipe>) => {
      const gen = generation.current;
      const held = steps();
      const moved = await Promise.all(held.map(move));
      if (gen !== generation.current) return;
      const next = new Map(held.map((step, i) => [step, moved[i] as Recipe]));
      replaceSteps((step) => next.get(step) ?? step);
    },
    [steps, replaceSteps],
  );

  const rerender = useCallback(() => {
    const id = frame.current;
    const recipe = latestRecipe.current;
    if (id && recipe) {
      setState((s) => (s.dragging ? { ...s, dragging: false } : s));
      dropDrag();
      void sendSharp(id, recipe, generation.current);
    }
  }, [sendSharp, dropDrag]);

  const toggleBefore = useCallback(() => {
    setState((s) => ({ ...s, showBefore: !s.showBefore }));
  }, []);

  const setPickView = useCallback((view: PickView | null) => {
    // The picking picture is dropped when it goes, so the next time it shows the recipe as it is then.
    accepted.current.pick = -1;
    setState((s) => ({ ...s, pickView: view, pick: null }));
  }, []);

  /** Draws the frame as `info` now describes it, and finds its automatic recipe again. */
  const show = useCallback(
    (id: string, info: DevelopInfo, recipe: Recipe, gen: number) => {
      // "Before" depends on the roll's base too: forget it, and ask the analysis again.
      accepted.current.before = -1;
      scan.current = { width: info.width, height: info.height };
      dropDrag();
      setState((s) => ({
        ...s,
        info,
        recipe,
        before: null,
        auto: null,
        autoFailed: false,
        detected: null,
      }));
      void sendSharp(id, recipe, gen);
      developAnalyze(id, null, null).then(
        (analysis) => {
          if (gen === generation.current) {
            setState((s) => ({
              ...s,
              auto: analysis.auto_recipe,
              detected: detectedOf(analysis),
            }));
          }
        },
        () => {
          if (gen === generation.current) setState((s) => ({ ...s, autoFailed: true }));
        },
      );
    },
    [sendSharp, dropDrag],
  );

  const refresh = useCallback(async () => {
    const id = frame.current;
    if (!id) return;
    const gen = generation.current;
    try {
      const info = await developOpen(id);
      if (gen !== generation.current) return;
      show(id, info, latestRecipe.current ?? info.recipe, gen);
    } catch (error) {
      if (gen === generation.current) {
        setState((s) => ({ ...s, renderError: messageOf(error) }));
      }
    }
  }, [show]);

  const reload = useCallback(async () => {
    const id = frame.current;
    // While another frame is still being opened, its own answer is the news.
    if (!id || opened.current !== id) return;
    const gen = generation.current;
    try {
      // Again when the recipe changed while it was read. Given up after a few times (a save that
      // keeps failing): the backend still moves whatever is saved or drawn later.
      for (let attempt = 0; attempt < 3; attempt += 1) {
        const before = latestRecipe.current;
        await flushSave(true, gen);
        await saving.current;
        const info = await developOpen(id);
        if (gen !== generation.current) return;
        // An edit made meanwhile may be newer than the answer, whether or not it is saved by now.
        if (pendingSave.current || latestRecipe.current !== before) continue;
        clear();
        latestRecipe.current = info.recipe;
        // The picking picture is drawn again from the new recipe.
        accepted.current.pick = -1;
        setState((s) => ({ ...s, pick: null, dragging: false }));
        show(id, info, info.recipe, gen);
        return;
      }
    } catch (error) {
      if (gen === generation.current) {
        setState((s) => ({ ...s, renderError: messageOf(error) }));
      }
    }
  }, [flushSave, clear, show]);

  const flush = useCallback(async () => {
    await flushSave(true, generation.current);
    return pendingSave.current === null;
  }, [flushSave]);

  const showingPick = state.pickView !== null && state.pick !== null;
  const showingScan = showingPick && state.pickView === 'scan';
  const showingBase = showingPick && state.pickView === 'base';
  const showingFrame = showingPick && state.pickView === 'frame';
  const showingBefore = !showingPick && state.showBefore && state.before !== null;
  const preview = showingPick ? state.pick : showingBefore ? state.before : state.after;
  return {
    status: state.status,
    error: state.error,
    openedFrame: state.openedFrame,
    info: state.info,
    recipe: state.recipe,
    auto: state.auto,
    preview,
    showBefore: state.showBefore,
    showingBefore,
    beforeUnavailable: state.showBefore && state.autoFailed,
    detected: state.detected,
    showingScan,
    showingBase,
    showingFrame,
    busy: state.pending > 0,
    dragging: state.dragging,
    renderError: state.renderError,
    saveStatus: state.saveStatus,
    saveError: state.saveError,
    toggleBefore,
    setPickView,
    setRecipe,
    rerender,
    undo,
    redo,
    canUndo,
    canRedo,
    moveHistory,
    refresh,
    reload,
    flush,
  };
}
