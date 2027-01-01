/**
 * The numbers of render requests. The backend keeps the highest one it saw per frame while that
 * frame is cached and answers `Cancelled` to a lower one, so they must rise for as long as the
 * window lives, not start again each time the Develop view is opened. Starting from the clock keeps
 * them rising after the window is reloaded; counting on from the last one keeps them rising when
 * the clock is set back.
 */
let last = 0;

/** The next number: higher than every one given before. */
export function nextRenderSeq(): number {
  last = Math.max(last + 1, Date.now());
  return last;
}
