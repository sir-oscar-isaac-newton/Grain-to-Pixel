import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import {
  IpcError,
  developRenderDetail,
  type Detail,
  type Recipe,
  type DetailRegion,
} from '../../shared/ipc';
import { nextRenderSeq } from './render-seq';
import {
  PROBE_REGION,
  contains,
  coveredPart,
  requestRegion,
  shapeOf,
  visiblePart,
} from './detail-region';
import { oneToOneZoom, type Size, type View } from './viewport';

/** A view that has not moved for this long is asked for with a margin around the visible part. */
export const DETAIL_REST_MS = 150;

/** The size of the full-size picture, as the backend reported it for a frame. */
export interface FullSize {
  frameId: string;
  width: number;
  height: number;
}

export interface DetailInput {
  frameId: string;
  /** The recipe the canvas shows (the automatic one while "before" is on); null until open. */
  recipe: Recipe | null;
  /**
   * Anything but the recipe that the picture depends on (the frame's settings as opened, which
   * carry the roll's film base): a picture made for another one is not drawn.
   */
  version: object | null;
  /** False while a drag is under way: the picture is not asked for until the change settles. */
  settled: boolean;
  /** False while the crop is edited or something is picked: the preview is the picture then. */
  enabled: boolean;
  /** The view as drawn, the stage it is drawn on and the size of the preview drawn there. */
  view: View;
  stage: Size;
  picture: Size | null;
  /** The size of the full picture once known (kept by the caller, which needs it for the zoom). */
  full: FullSize | null;
  onFull: (size: FullSize) => void;
}

export interface DetailState {
  /** The zoom at which one full-size pixel is one screen pixel; 0 until the size is known. */
  oneToOne: number;
  /** Detail mode is on: the size is known and the view is at 1:1 or closer. */
  active: boolean;
  /** The region to draw over the preview, when it is the current recipe's and nothing is dragged. */
  layer: Detail | null;
  /**
   * The region shown before `layer`, of the same picture, to draw below it: what of it is still in
   * view stays sharp. Null when there is none or `layer` is.
   */
  under: Detail | null;
  /** Detail mode is on but the layer is not there yet (a drag, a change, or a render under way). */
  rendering: boolean;
  /** Why the last request failed (a replaced request is not a failure). */
  error: string | null;
  /** Asks for the size of the full picture now (a tiny request), as the 1:1 button needs it. */
  learnSize: () => void;
}

/** What a detail is the picture of. */
interface Picture {
  frameId: string;
  recipe: Recipe;
  version: object | null;
}

interface Held extends Picture {
  detail: Detail;
  under: Detail | null;
  /** It was asked for with a margin, or needs none. */
  wide: boolean;
}

interface Flight extends Picture {
  seq: number;
  region: DetailRegion;
  probe: boolean;
  /** The view it was made for: an object that is new with every move. */
  at: object;
}

const samePicture = (a: Picture, b: Picture) =>
  a.frameId === b.frameId && a.recipe === b.recipe && a.version === b.version;

const sameRegion = (a: DetailRegion, b: DetailRegion) =>
  a.x === b.x && a.y === b.y && a.w === b.w && a.h === b.h;

const messageOf = (error: unknown) => (error instanceof Error ? error.message : String(error));

/** Whether the view is at the 1:1 zoom or past it (to what the readout can tell apart). */
function atOrPast(zoom: number, oneToOne: number): boolean {
  return oneToOne > 0 && zoom >= oneToOne * (1 - 0.0005);
}

/**
 * The full-size detail of the open frame. While the view is at 1:1 or closer, and the recipe has
 * settled, it asks the backend for the visible part of the picture (rendered like a full-size
 * export) when what it holds does not cover it, and for that part plus a margin once the view has
 * rested for {@link DETAIL_REST_MS}. While the view moves one request is unanswered at a time, and
 * the newest part wanted is asked for after the answer; a change of frame, recipe or version is
 * asked for at once. An answer is shown when it is of the picture still wanted, even if the view has
 * moved on, so a long pan keeps being drawn. Before the size of the full picture is known, the
 * first zoom past 100% (or {@link DetailState.learnSize}) asks for a tiny region only to learn it.
 * Every request has a sequence number that rises across frames and across visits to the view (the
 * backend remembers the newest per frame).
 */
export function useDetail(input: DetailInput): DetailState {
  const { frameId, recipe, version, settled, enabled, view, stage, picture, full, onFull } = input;
  const [held, setHeld] = useState<Held | null>(null);
  const [error, setError] = useState<string | null>(null);
  // The frame the size was asked for, and the frame the state above belongs to: after a change of
  // frame the view still holds the old frame's recipe for one render, which must not be asked for.
  const [sizeFor, setSizeFor] = useState<string | null>(null);
  const [armed, setArmed] = useState<string | null>(null);
  const sizeWanted = sizeFor === frameId;
  const generation = useRef(0);
  const flight = useRef<Flight | null>(null);
  /** The last request made, so that the same one is not made again right after. */
  const asked = useRef<Flight | null>(null);
  /** Counts the answers, to look again at what is wanted after each. */
  const [answers, setAnswers] = useState(0);
  const heldRef = useRef<Held | null>(null);
  heldRef.current = held;
  const wanted = useRef<{ frameId: string; recipe: Recipe | null; version: object | null }>({
    frameId,
    recipe,
    version,
  });
  wanted.current = { frameId, recipe, version };

  // A new frame (or the view closing) forgets what was asked for the old one.
  useEffect(() => {
    generation.current += 1;
    flight.current = null;
    asked.current = null;
    setHeld(null);
    setError(null);
    setSizeFor(null);
    setArmed(frameId);
    return () => {
      generation.current += 1;
    };
  }, [frameId]);

  const known = full && full.frameId === frameId ? full : null;
  const oneToOne = known ? oneToOneZoom(Math.max(known.width, known.height)) : 0;
  const active = enabled && !view.fit && atOrPast(view.zoom, oneToOne);

  const pictureWidth = picture?.width ?? 0;
  const pictureHeight = picture?.height ?? 0;
  const { zoom, offset } = view;
  const knownWidth = known?.width ?? 0;
  const knownHeight = known?.height ?? 0;

  // The view has rested once this object, new with every move, is the one the timer saw.
  const moved = useMemo(
    () => ({ frameId, recipe, version, zoom, x: offset.x, y: offset.y, stage }),
    [frameId, recipe, version, zoom, offset.x, offset.y, stage],
  );
  const [restedAt, setRestedAt] = useState<object | null>(null);
  useEffect(() => {
    if (!active || !settled) return;
    const timer = setTimeout(() => setRestedAt(moved), DETAIL_REST_MS);
    return () => clearTimeout(timer);
  }, [moved, active, settled]);
  const rested = restedAt === moved;

  useEffect(() => {
    if (armed !== frameId || !enabled || !recipe || !settled || pictureWidth <= 0) {
      // Asked for again when it is wanted again, even if it failed last time.
      asked.current = null;
      return;
    }
    const picture = { frameId, recipe, version };
    let region: DetailRegion;
    let probe = false;
    let wide = false;
    if (knownWidth <= 0) {
      // The size is not known: only a tiny request can find it out.
      if (!sizeWanted && (view.fit || zoom <= 1)) return;
      if (flight.current?.probe && flight.current.frameId === frameId) return;
      // It failed for this view: asked for again only when the view or the picture changes.
      if (asked.current?.probe && asked.current.at === moved) return;
      region = PROBE_REGION;
      probe = true;
    } else {
      if (view.fit || !atOrPast(zoom, oneToOneZoom(Math.max(knownWidth, knownHeight)))) {
        asked.current = null;
        return;
      }
      const full = { width: knownWidth, height: knownHeight };
      const shape = shapeOf({ width: pictureWidth, height: pictureHeight }, full);
      const visible = visiblePart({ fit: false, zoom, offset }, stage, shape);
      if (!visible) return;
      // One request at a time while the view moves; a changed picture does not wait.
      const flying = flight.current;
      if (flying && !flying.probe && samePicture(flying, picture)) return;
      if (asked.current && !samePicture(asked.current, picture)) asked.current = null;
      const on = heldRef.current;
      const held = on && samePicture(on, picture) ? on : null;
      const covered =
        held !== null &&
        [held.detail, held.under].some((d) => d !== null && contains(coveredPart(d), visible));
      if (!covered) {
        region = requestRegion(visible, full, 0);
      } else {
        if (!rested || held.wide) return;
        region = requestRegion(visible, full);
        if (contains(coveredPart(held.detail), region)) return;
        wide = true;
      }
      const last = asked.current;
      if (last && !last.probe && sameRegion(last.region, region)) return;
    }

    const gen = generation.current;
    const seq = nextRenderSeq();
    const sent: Flight = { ...picture, seq, region, probe, at: moved };
    flight.current = sent;
    asked.current = sent;
    setError(null);
    void (async () => {
      let detail: Detail | null = null;
      let failure: string | null = null;
      try {
        detail = await developRenderDetail(frameId, recipe, region, seq);
      } catch (cause) {
        if (!(cause instanceof IpcError && cause.error.code === 'Cancelled')) {
          failure = messageOf(cause);
        }
      }
      if (gen !== generation.current) return;
      const newest = flight.current?.seq === seq;
      if (newest) flight.current = null;
      // A picture that is no longer wanted (another recipe or version since) is not shown.
      const now = wanted.current;
      const current = now.recipe !== null && samePicture(sent, { ...now, recipe: now.recipe });
      if (detail && (current || newest)) {
        onFull({ frameId, width: detail.fullWidth, height: detail.fullHeight });
      }
      if (current) {
        if (failure) setError(failure);
        if (detail) {
          const next = detail;
          setHeld((was) => {
            const below = was && samePicture(was, picture) ? was.detail : null;
            const hidden = below !== null && contains(coveredPart(next), coveredPart(below));
            return { ...picture, detail: next, under: hidden ? null : below, wide };
          });
        }
      }
      setAnswers((n) => n + 1);
    })();
  }, [
    enabled,
    recipe,
    version,
    settled,
    view.fit,
    zoom,
    offset,
    stage,
    pictureWidth,
    pictureHeight,
    knownWidth,
    knownHeight,
    frameId,
    sizeWanted,
    armed,
    onFull,
    moved,
    rested,
    answers,
  ]);

  const learnSize = useCallback(() => setSizeFor(frameId), [frameId]);

  const current =
    active && settled && held && recipe && samePicture(held, { frameId, recipe, version })
      ? held
      : null;
  const layer = current?.detail ?? null;
  return {
    oneToOne,
    active,
    layer,
    under: current?.under ?? null,
    rendering: active && layer === null && error === null,
    error: enabled ? error : null,
    learnSize,
  };
}
