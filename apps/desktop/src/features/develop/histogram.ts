/** 256-bin histograms of 8-bit display values, as the Develop view shows them. */
export interface Bins {
  red: Uint32Array;
  green: Uint32Array;
  blue: Uint32Array;
  /** Rec.709 luma of the display values. */
  luma: Uint32Array;
  /** The pixels counted. */
  pixels: number;
  /** Pixels clipped to white and to black by the rule of `clip.ts`. */
  whiteClipped: number;
  blackClipped: number;
}

/** Each channel's share of the Rec.709 luma, by value, so that no pixel needs a multiplication. */
const LUMA_RED = Float64Array.from({ length: 256 }, (_, value) => 0.2126 * value);
const LUMA_GREEN = Float64Array.from({ length: 256 }, (_, value) => 0.7152 * value);
const LUMA_BLUE = Float64Array.from({ length: 256 }, (_, value) => 0.0722 * value);

/**
 * Histograms of an RGBA8 buffer (alpha is ignored). It runs on every preview before it is shown,
 * so it is one loop without a call per pixel.
 */
export function computeHistogram(rgba: ArrayLike<number>): Bins {
  const red = new Uint32Array(256);
  const green = new Uint32Array(256);
  const blue = new Uint32Array(256);
  const luma = new Uint32Array(256);
  const pixels = Math.floor(rgba.length / 4);
  const end = pixels * 4;
  let whiteClipped = 0;
  let blackClipped = 0;
  for (let i = 0; i < end; i += 4) {
    // Inside the buffer, whose values are whole numbers from 0 to 255.
    const r = rgba[i] as number;
    const g = rgba[i + 1] as number;
    const b = rgba[i + 2] as number;
    (red[r] as number) += 1;
    (green[g] as number) += 1;
    (blue[b] as number) += 1;
    // Rounded to the nearest whole number, halves up, as `Math.round` does.
    const y =
      ((LUMA_RED[r] as number) + (LUMA_GREEN[g] as number) + (LUMA_BLUE[b] as number) + 0.5) | 0;
    (luma[y] as number) += 1;
    // The rule of `clipClass` in `clip.ts`.
    if (r === 255 || g === 255 || b === 255) whiteClipped += 1;
    else if ((r | g | b) === 0) blackClipped += 1;
  }
  return { red, green, blue, luma, pixels, whiteClipped, blackClipped };
}

/** The share of pixels (0 to 1) clipped to black and to white, by the rule of `clip.ts`. */
export function clipping(bins: Bins): { black: number; white: number } {
  if (bins.pixels === 0) return { black: 0, white: 0 };
  return { black: bins.blackClipped / bins.pixels, white: bins.whiteClipped / bins.pixels };
}
