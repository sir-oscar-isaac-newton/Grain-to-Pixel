// How large the preview is while a slider is dragged and when a frame opens, as plain functions.
//
// A drag picture should be back within a target time, so its long edge is picked from a ladder by
// what recent round trips took, and is never larger than the screen needs.

import { PROXY_EDGE, fitZoom, type Size } from './viewport';

/** The long edges a drag or a first picture is asked for at. */
export const SIZE_LADDER = [640, 768, 1024, 1280, 1600] as const;
/** The size of a drag picture while nothing is known about this computer. */
export const DRAG_START_EDGE = 768;
/** A drag picture should be back (request to answer) within about this long. */
export const DRAG_TARGET_MS = 65;
/** The part of a round trip that does not grow with the picture. */
export const FIXED_MS = 12;
/** A size is taken up only when predicted within this share of the target... */
export const STEP_UP_SHARE = 0.9;
/** ...and given up only when predicted past this one, so the size does not flip. */
export const STEP_DOWN_SHARE = 1.1;
/** The first picture of a frame is at most this large. */
export const OPEN_MAX_EDGE = 1280;
/** The first picture of a frame when the size of the stage is not known yet. */
export const OPEN_UNKNOWN_EDGE = 1024;

/** One measurement counts for at most this many times what is held (a stall is not the rule). */
const OUTLIER_FACTOR = 3;

/** The stage the picture is drawn on and the zoom it is drawn at. */
export interface ScreenNow {
  stage: Size;
  zoom: number;
}

/** What is known about how long drag pictures take. */
export interface DragModel {
  /** Milliseconds per square pixel of the long edge, past {@link FIXED_MS}; null until measured. */
  rate: number | null;
  /** The size the times allowed last (before the screen's limit). */
  edge: number;
}

export const NOTHING_LEARNED: DragModel = { rate: null, edge: DRAG_START_EDGE };

/** The smallest size of the ladder that is at least `pixels`, or the largest one. */
export function ladderEdge(pixels: number): number {
  return SIZE_LADDER.find((edge) => edge >= pixels - 1e-6) ?? 1600;
}

/** The model after a picture of long edge `edge` took `ms` from request to answer. */
export function learn(model: DragModel, edge: number, ms: number): DragModel {
  if (!(ms > 0) || edge <= 0) return model;
  const sample = Math.max(ms - FIXED_MS, 1) / (edge * edge);
  const held = model.rate;
  const rate = held === null ? sample : held + (Math.min(sample, held * OUTLIER_FACTOR) - held) / 2;
  return { ...model, rate };
}

/** The largest size predicted to take at most `ms`, or the smallest of the ladder. */
function largestWithin(rate: number, ms: number): number {
  let found: number = SIZE_LADDER[0];
  for (const edge of SIZE_LADDER) {
    if (FIXED_MS + rate * edge * edge <= ms) found = edge;
  }
  return found;
}

/**
 * The long edge of the next drag picture: what the times allow, and no more than `needed`, the
 * long edge the screen needs (null when not known). The model keeps the choice of the times, so
 * that zooming out and in again does not have to learn it anew.
 */
export function chooseEdge(
  model: DragModel,
  needed: number | null,
): { edge: number; model: DragModel } {
  let timed = model.edge;
  const { rate } = model;
  if (rate !== null) {
    const held = FIXED_MS + rate * timed * timed;
    timed =
      held > DRAG_TARGET_MS * STEP_DOWN_SHARE
        ? largestWithin(rate, DRAG_TARGET_MS)
        : Math.max(timed, largestWithin(rate, DRAG_TARGET_MS * STEP_UP_SHARE));
  }
  const cap = needed === null ? 1600 : ladderEdge(needed);
  return { edge: Math.min(timed, cap), model: { ...model, edge: timed } };
}

/**
 * The share of the asked long edge that the cropped picture gets: the backend shrinks the whole
 * scan to the asked size and crops that.
 */
export function cropShare(crop: { w: number; h: number }, scan: Size): number {
  const long = Math.max(scan.width, scan.height);
  const cropped = Math.max(crop.w * scan.width, crop.h * scan.height);
  return long > 0 && cropped > 0 ? Math.min(1, cropped / long) : 1;
}

/**
 * The long edge to ask for so the picture has as many pixels as it covers on screen: its long edge
 * there is `zoom` times the zoom's unit, in device pixels.
 */
export function neededEdge(zoom: number, pixelRatio: number, share: number): number {
  return (PROXY_EDGE * zoom * (pixelRatio > 0 ? pixelRatio : 1)) / share;
}

/** The long edge of the first picture of a frame, which is shown fitted to the stage. */
export function openingEdge(
  stage: Size | null,
  scan: Size,
  geometry: { crop: { w: number; h: number }; rot90: number },
  pixelRatio: number,
): number {
  if (!stage || stage.width <= 0 || stage.height <= 0) return OPEN_UNKNOWN_EDGE;
  const width = geometry.crop.w * scan.width;
  const height = geometry.crop.h * scan.height;
  const picture = geometry.rot90 % 2 === 0 ? { width, height } : { width: height, height: width };
  const needed = neededEdge(fitZoom(stage, picture), pixelRatio, cropShare(geometry.crop, scan));
  return Math.min(OPEN_MAX_EDGE, ladderEdge(needed));
}
