import type { FoundFrame, FramePosition, RollFraming, RollPreviewImage } from '../../../shared/ipc';

/** The most frames a roll holds. */
export const MAX_FRAMES = 40;
/** The resolutions and sample counts the scanner is asked for. */
export const DPIS = [1000, 2000, 4000] as const;
export const SAMPLES = [1, 2, 4, 8, 16] as const;

/** Addresses along the film in a millimetre: the scanner counts 4000 to the inch. */
export const ADDRESSES_PER_MM = 4000 / 25.4;
/** One press of a moving key: about one column of the preview strip (0.27 mm). */
export const KEY_STEP = 42;
/** The most all frames can be moved together (about one frame), in addresses. */
export const MAX_SHIFT = 6000;
/** The most the spacing can be changed per frame (about 5 mm), in addresses. */
export const MAX_SPACING = 800;

/** What is wrong with a frame list, as a translation key, with the frames found where it names them. */
export interface FrameListProblem {
  key: string;
  count?: number;
}

export type FrameList =
  { frames: number[]; problem: null } | { frames: null; problem: FrameListProblem };

const PART = /^\s*(\d+)\s*(?:[-\u2013]\s*(\d+)\s*)?$/;

const bad = (key: string, count?: number): FrameList => ({
  frames: null,
  problem: { key: `import.scanner.list.${key}`, count },
});

/**
 * A list such as `1-6, 9, 12` as ascending frame numbers, each once. `found` is the number of frames
 * the preview found on the film, or null without a preview.
 */
export function parseFrameList(text: string, found: number | null): FrameList {
  if (text.trim() === '') return bad('empty');
  const ranges: Array<[number, number]> = [];
  for (const part of text.split(',')) {
    const match = PART.exec(part);
    if (!match) return bad('notList');
    const from = Number(match[1]);
    ranges.push([from, match[2] === undefined ? from : Number(match[2])]);
  }
  if (ranges.some(([from, to]) => to < from)) return bad('reversed');
  // Checked before the ranges are spelled out, so a huge number costs nothing.
  if (ranges.some(([from, to]) => from < 1 || to > MAX_FRAMES)) return bad('outside');
  const frames = new Set<number>();
  for (const [from, to] of ranges) {
    for (let n = from; n <= to; n += 1) frames.add(n);
  }
  const sorted = [...frames].sort((a, b) => a - b);
  if (found !== null && (sorted.at(-1) ?? 0) > found) return bad('beyond', found);
  return { frames: sorted, problem: null };
}

/** Ascending frame numbers as a list: `1-6, 9, 12`; empty for none. */
export function formatFrameList(frames: readonly number[]): string {
  const parts: string[] = [];
  for (let i = 0; i < frames.length; i += 1) {
    const from = frames[i] as number;
    while (frames[i + 1] === (frames[i] as number) + 1) i += 1;
    const to = frames[i] as number;
    parts.push(from === to ? String(from) : `${from}-${to}`);
  }
  return parts.join(', ');
}

/** The frames 1 to `count`. */
export const framesUpTo = (count: number) => Array.from({ length: count }, (_, i) => i + 1);

/**
 * How the found frames are corrected, in addresses: all of them moved by `shift`, each frame a
 * further `spacing` after the one before it, and single frames nudged (by frame number, from 1).
 * The frames are kept as these wishes and clamped to the film only when shown, so that moving them
 * all, or changing the spacing, comes back exactly from an end of the film.
 */
export interface Corrections {
  shift: number;
  spacing: number;
  nudges: Readonly<Record<number, number>>;
}

export const NO_CORRECTIONS: Corrections = { shift: 0, spacing: 0, nudges: {} };

const foundFrame = (framing: RollFraming, n: number): FoundFrame =>
  framing.frames[n - 1] ?? { top: framing.first, length: 0 };

/** What frame `n` is moved by together with the others. */
const together = (c: Corrections, n: number) => c.shift + c.spacing * (n - 1);

/** The tops frame `n` can have. Where it was found is always one of them. */
function limits(framing: RollFraming, n: number): { low: number; high: number } {
  const { top, length } = foundFrame(framing, n);
  return { low: Math.min(framing.first, top), high: Math.max(framing.end - length, top) };
}

const within = (value: number, low: number, high: number) => Math.min(high, Math.max(low, value));

/** Where frame `n` would start if the film had no ends. */
const wantedTop = (framing: RollFraming, c: Corrections, n: number) =>
  foundFrame(framing, n).top + together(c, n) + (c.nudges[n] ?? 0);

/** Where frame `n` starts: as wished, but never off the film. */
export function shownTop(framing: RollFraming, c: Corrections, n: number): number {
  const { low, high } = limits(framing, n);
  return within(wantedTop(framing, c, n), low, high);
}

/** How far frame `n` is from where it was found. */
export const movedBy = (framing: RollFraming, c: Corrections, n: number) =>
  shownTop(framing, c, n) - foundFrame(framing, n).top;

/** How many frames are held at an end of the film, short of where they are wished. */
export function heldCount(framing: RollFraming, c: Corrections): number {
  return framesUpTo(framing.frames.length).filter(
    (n) => shownTop(framing, c, n) !== wantedTop(framing, c, n),
  ).length;
}

/** The corrections with frame `n` nudged by `nudge`; a nudge of nothing is not kept. */
function withNudge(c: Corrections, n: number, nudge: number): Corrections {
  const others = Object.entries(c.nudges).filter(([frame]) => Number(frame) !== n);
  if (nudge !== 0) others.push([String(n), nudge]);
  return { ...c, nudges: Object.fromEntries(others) };
}

/**
 * Moves frame `n` alone to `top`, or as near as the film allows. The nudge is taken from what is
 * shown, so the next move back takes effect at once, also at an end of the film.
 */
export function moveFrame(
  framing: RollFraming,
  c: Corrections,
  n: number,
  top: number,
): Corrections {
  const { low, high } = limits(framing, n);
  const shown = within(Math.round(top), low, high);
  return withNudge(c, n, shown - foundFrame(framing, n).top - together(c, n));
}

/** Puts frame `n` back where it was found, whatever moves the others. */
export const resetFrame = (c: Corrections, n: number) => withNudge(c, n, 0 - together(c, n));

export const shiftAll = (c: Corrections, shift: number): Corrections => ({
  ...c,
  shift: within(Math.round(shift), -MAX_SHIFT, MAX_SHIFT),
});

export const setSpacing = (c: Corrections, spacing: number): Corrections => ({
  ...c,
  spacing: within(Math.round(spacing), -MAX_SPACING, MAX_SPACING),
});

/** The positions a scan is told: the chosen frames that are not where they were found. */
export function positionsToSend(
  framing: RollFraming,
  c: Corrections,
  frames: readonly number[],
): FramePosition[] {
  return frames
    .filter((n) => n <= framing.frames.length && movedBy(framing, c, n) !== 0)
    .map((n) => ({ frame: n, top: shownTop(framing, c, n) }));
}

/** The column of the strip an address lies in; past the last column it is reckoned on. */
export function columnAt(addresses: readonly number[], address: number): number {
  const last = addresses.at(-1);
  if (last === undefined) return 0;
  if (address > last) return addresses.length - 1 + (address - last) / KEY_STEP;
  let low = 0;
  let high = addresses.length - 1;
  while (low < high) {
    const middle = (low + high) >> 1;
    if ((addresses[middle] as number) < address) low = middle + 1;
    else high = middle;
  }
  return low;
}

/** The addresses one column of the strip stands for, on average: what a drag moves by. */
export function addressStep(addresses: readonly number[]): number {
  const span = (addresses.at(-1) ?? 0) - (addresses[0] ?? 0);
  return addresses.length > 1 && span > 0 ? span / (addresses.length - 1) : KEY_STEP;
}

/** A frame's box on the strip, in strip pixels. */
export interface FrameBox {
  n: number;
  left: number;
  width: number;
}

/** How many frames the preview shows. */
export const framesFound = (preview: RollPreviewImage) =>
  Math.min(preview.framing?.frames.length ?? preview.frame_count, MAX_FRAMES);

/** The boxes on the strip: where the frames are shown, or evenly spaced without a framing. */
export function frameBoxes(preview: RollPreviewImage, c: Corrections): FrameBox[] {
  const count = framesFound(preview);
  const framing = preview.framing ?? null;
  if (!framing) {
    const pitch = preview.pitch ?? preview.strip_width / count;
    return framesUpTo(count).map((n) => ({ n, left: (n - 1) * pitch, width: pitch }));
  }
  return framesUpTo(count).map((n) => {
    const top = shownTop(framing, c, n);
    const left = columnAt(framing.column_addresses, top);
    const right = columnAt(framing.column_addresses, top + foundFrame(framing, n).length);
    return { n, left, width: Math.max(1, right - left) };
  });
}

/** A data URL for the JPEG bytes of the strip. */
export function jpegUrl(bytes: number[]): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 8192) {
    binary += String.fromCharCode(...bytes.slice(i, i + 8192));
  }
  return `data:image/jpeg;base64,${btoa(binary)}`;
}
