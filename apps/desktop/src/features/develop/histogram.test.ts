import { describe, expect, it } from 'vitest';
import { CLIP_BLACK, CLIP_WHITE, clipClass } from './clip';
import { clipping, computeHistogram, type Bins } from './histogram';

/** RGBA pixels from [r, g, b] triples, alpha 255. */
const pixels = (...rgb: Array<[number, number, number]>) =>
  Uint8ClampedArray.from(rgb.flatMap(([r, g, b]) => [r, g, b, 255]));

/** The loop as it was before it was made faster: a `Math.round` and `clipClass` per pixel. */
function plainHistogram(rgba: Uint8ClampedArray): Bins {
  const bins: Bins = {
    red: new Uint32Array(256),
    green: new Uint32Array(256),
    blue: new Uint32Array(256),
    luma: new Uint32Array(256),
    pixels: Math.floor(rgba.length / 4),
    whiteClipped: 0,
    blackClipped: 0,
  };
  const count = (of: Uint32Array, value: number) => {
    of[value] = (of[value] ?? 0) + 1;
  };
  for (let i = 0; i < bins.pixels; i += 1) {
    const [r = 0, g = 0, b = 0] = rgba.subarray(i * 4, i * 4 + 3);
    count(bins.red, r);
    count(bins.green, g);
    count(bins.blue, b);
    count(bins.luma, Math.round(0.2126 * r + 0.7152 * g + 0.0722 * b));
    const kind = clipClass(r, g, b);
    if (kind === CLIP_WHITE) bins.whiteClipped += 1;
    else if (kind === CLIP_BLACK) bins.blackClipped += 1;
  }
  return bins;
}

describe('histogram', () => {
  it('counts exactly as the plain loop does, on random and on edge values', () => {
    let seed = 1;
    const random = Uint8ClampedArray.from({ length: 200_000 }, () => {
      seed = (seed * 48271) % 2147483647;
      return seed >> 8;
    });
    const values = [0, 1, 2, 127, 128, 253, 254, 255];
    const edges = pixels(
      ...values.flatMap((r) =>
        values.flatMap((g) => values.map((b): [number, number, number] => [r, g, b])),
      ),
    );
    // Colours whose luma is a half, where the rounding matters: 2126r + 7152g + 722b ends in 5000.
    const halves: Array<[number, number, number]> = [];
    for (let r = 0; r < 256; r += 1) {
      for (let g = 0; g < 256; g += 1) {
        for (let b = 0; b < 256; b += 5) {
          if ((2126 * r + 7152 * g + 722 * b) % 10000 === 5000) halves.push([r, g, b]);
        }
      }
    }
    expect(halves.length).toBeGreaterThan(0);
    for (const rgba of [random, edges, pixels(...halves), random.subarray(0, 4007)]) {
      expect(computeHistogram(rgba)).toEqual(plainHistogram(rgba));
    }
  });

  it('counts each channel and the Rec.709 luma, ignoring alpha', () => {
    const bins = computeHistogram(
      Uint8ClampedArray.from([10, 20, 30, 0, 10, 20, 30, 255, 255, 255, 255, 255]),
    );
    expect(bins.pixels).toBe(3);
    expect([bins.red[10], bins.red[255]]).toEqual([2, 1]);
    expect([bins.green[20], bins.green[255]]).toEqual([2, 1]);
    expect([bins.blue[30], bins.blue[255]]).toEqual([2, 1]);
    // 0.2126 * 10 + 0.7152 * 20 + 0.0722 * 30 = 18.6, which rounds to 19.
    expect(bins.luma[19]).toBe(2);
    expect(bins.luma[255]).toBe(1);
    for (const channel of [bins.red, bins.green, bins.blue, bins.luma]) {
      expect(channel).toHaveLength(256);
      expect([...channel].reduce((a, b) => a + b, 0)).toBe(3);
    }
  });

  it('reports the share of pixels clipped: white when any channel is 255, black when all are 0', () => {
    const bins = computeHistogram(pixels([0, 0, 0], [0, 0, 0], [255, 255, 255], [90, 90, 90]));
    expect(clipping(bins)).toEqual({ black: 0.5, white: 0.25 });
    // A pixel that is black in one channel only is not lost.
    expect(clipping(computeHistogram(pixels([0, 120, 120])))).toEqual({ black: 0, white: 0 });
    // One channel at 255 is a clipped highlight, though the luma is far from white.
    expect(clipping(computeHistogram(pixels([255, 0, 0], [0, 0, 255], [254, 254, 254])))).toEqual({
      black: 0,
      white: 2 / 3,
    });
    // One channel above 0 keeps a dark pixel out of the black.
    expect(clipping(computeHistogram(pixels([0, 0, 1])))).toEqual({ black: 0, white: 0 });
  });

  it('copes with an empty picture', () => {
    const bins = computeHistogram(new Uint8ClampedArray(0));
    expect(bins.pixels).toBe(0);
    expect(clipping(bins)).toEqual({ black: 0, white: 0 });
  });
});
