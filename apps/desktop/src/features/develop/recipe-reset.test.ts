import { describe, expect, it } from 'vitest';
import type { Recipe } from '../../shared/ipc';
import { makeRecipe } from '../library/fake-ipc';
import {
  resetColourBalance,
  resetCrop,
  resetCurves,
  resetDust,
  resetEffects,
  resetLevels,
  resetLight,
  resetMixer,
  resetMono,
  resetNoise,
  resetPaperGrade,
  resetSharpen,
  resetSplitTone,
  resetTurn,
} from './recipe-reset';
import { withDaylight } from './recipe-parts';

const auto = makeRecipe('auto', {
  geometry: {
    crop: { x: 0, y: 0, w: 0.5, h: 0.5 },
    angle_deg: 0,
    rot90: 0,
    flip_h: false,
    flip_v: false,
  },
  base: { source: 'roll', rgb: [0.9, 0.8, 0.7] },
  invert: { black: [0.01, 0.02, 0.03], white: [0.5, 0.6, 0.7] },
  color: {
    saturation: 1.1,
    split_tone: {
      highlight_hue: 40,
      highlight_strength: 0,
      shadow_hue: 220,
      shadow_strength: 0,
      balance: 0,
    },
    mixer: {
      hue: [0, 0, 0, 0, 0, 0, 0, 0],
      saturation: [0, 0, 0, 0, 0, 0, 0, 0],
      lightness: [0, 0, 0, 0, 0, 0, 0, 0],
    },
  },
  tone: {
    vignette: { amount: 0, midpoint: 50 },
    curve: {
      master: [
        [0, 0.1],
        [1, 1],
      ],
    },
  },
  noise: { luminance: 8, color: 15 },
  output: { srgb: true, sharpen: { amount: 20, radius_px: 0.5 } },
  dust: { enabled: false, cleaner: 'nkscan', threshold: 0.3, grow_px: 1 },
});
const edited = makeRecipe('saved', {
  color: {
    red_cyan: 40,
    saturation: 1.5,
    split_tone: {
      highlight_hue: 10,
      highlight_strength: 60,
      shadow_hue: 200,
      shadow_strength: 30,
      balance: 40,
    },
    mixer: {
      hue: [10, 0, 0, 0, 0, 0, 0, 0],
      saturation: [0, 0, 0, 0, -50, 0, 0, 0],
      lightness: [0, 0, 0, 0, 0, 0, 0, 25],
    },
  },
  mono: { enabled: true, mix: [1, 0, 0] },
  tone: {
    contrast: 30,
    exposure_ev: 1,
    vignette: { amount: -40, midpoint: 20 },
    curve: {
      r: [
        [0, 0.2],
        [1, 1],
      ],
    },
  },
  noise: { luminance: 60, color: 90 },
  output: { space: 'adobe', sharpen: { amount: 100, radius_px: 2 } },
});

/** The edited recipe with only these parts changed: what a reset of one section should give. */
function editedWith(part: Record<string, Record<string, unknown>>) {
  const next = structuredClone(edited) as unknown as Record<string, Record<string, unknown>>;
  for (const [block, values] of Object.entries(part)) next[block] = { ...next[block], ...values };
  return next;
}

describe('what a section reset puts back', () => {
  it('Light: its six sliders, and no effect, curve or colour', () => {
    const next = resetLight(edited, auto) as never;
    expect(next).toMatchObject(editedWith({ tone: { contrast: 0, exposure_ev: 0 } }));
    const tone = (next as Record<string, Record<string, unknown>>).tone;
    expect(tone?.vignette).toEqual({ amount: -40, midpoint: 20 });
    expect((tone?.curve as Record<string, unknown>).r).toEqual([
      [0, 0.2],
      [1, 1],
    ]);
  });

  it('Colour balance: the seven colour values, and no mixer, toning or conversion', () => {
    const next = resetColourBalance(edited, auto) as never as Record<
      string,
      Record<string, unknown>
    >;
    expect(next.color).toMatchObject({ red_cyan: 0, saturation: 1.1 });
    expect(next.color?.split_tone).toEqual(edited.color?.split_tone);
    expect(next.color?.mixer).toEqual(edited.color?.mixer);
    expect(next.mono).toEqual(edited.mono);
    expect(next.tone).toEqual(edited.tone);
  });

  it('Curves: all four curves, and no slider', () => {
    const next = resetCurves(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect((next.tone?.curve as Record<string, unknown>).master).toEqual([
      [0, 0.1],
      [1, 1],
    ]);
    expect((next.tone?.curve as Record<string, unknown>).r).toEqual([]);
    expect(next.tone?.contrast).toBe(30);
    expect(next.tone?.vignette).toEqual({ amount: -40, midpoint: 20 });
  });

  it('Colour mixer: its three lists only', () => {
    const next = resetMixer(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.color?.mixer).toEqual(auto.color?.mixer);
    expect(next.color?.red_cyan).toBe(40);
    expect(next.color?.split_tone).toEqual(edited.color?.split_tone);
    expect(next.mono).toEqual(edited.mono);
  });

  it('Split toning (Toning): its five values only', () => {
    const next = resetSplitTone(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.color?.split_tone).toEqual(auto.color?.split_tone);
    expect(next.color?.mixer).toEqual(edited.color?.mixer);
    expect(next.color?.red_cyan).toBe(40);
    expect(next.tone).toEqual(edited.tone);
  });

  it('Black and white: the switch and the mix only', () => {
    const next = resetMono(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.mono).toMatchObject({ enabled: false });
    expect(next.color).toEqual(edited.color);
  });

  it('Paper grade: the contrast only', () => {
    const next = resetPaperGrade(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.tone).toMatchObject({ contrast: 0, exposure_ev: 1 });
    expect(next.color).toEqual(edited.color);
  });

  it('Noise reduction: luminance and colour only', () => {
    const next = resetNoise(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.noise).toEqual({ luminance: 8, color: 15 });
    expect(next.output).toEqual(edited.output);
  });

  it('Output sharpening: amount and radius, and the output space stays', () => {
    const next = resetSharpen(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.output).toMatchObject({ space: 'adobe', sharpen: { amount: 20, radius_px: 0.5 } });
    expect(next.noise).toEqual(edited.noise);
  });

  it('Noise reduction: an automatic recipe without a noise block gives zeros', () => {
    const next = resetNoise(edited, makeRecipe('bare')) as never as Record<
      string,
      Record<string, unknown>
    >;
    expect(next.noise).toEqual({ luminance: 0, color: 0 });
  });

  it('Effects: dehaze and the vignette only', () => {
    const next = resetEffects(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.tone).toMatchObject({ contrast: 30, exposure_ev: 1, dehaze: 0 });
    expect(next.tone?.vignette).toEqual({ amount: 0, midpoint: 50 });
  });

  it('Crop: the crop only', () => {
    const next = resetCrop(edited, auto) as never as Record<string, unknown>;
    expect(next.geometry).toEqual({ ...edited.geometry, crop: { x: 0, y: 0, w: 0.5, h: 0.5 } });
  });

  it('Turn and straighten: angle, turns and flips, and not the crop', () => {
    const next = resetTurn(edited, auto) as never as Record<string, unknown>;
    expect(next.geometry).toEqual({
      crop: edited.geometry?.crop,
      angle_deg: 0,
      rot90: 0,
      flip_h: false,
      flip_v: false,
    });
  });

  it('Levels: the points and the daylight, with the base the points were fitted to', () => {
    const corrected = withDaylight(edited, 100);
    const next = resetLevels(corrected, auto, auto) as never as Record<string, unknown>;
    expect(next.invert).toEqual({ black: [0.01, 0.02, 0.03], white: [0.5, 0.6, 0.7] });
    // The frame follows the roll: its points and base go together (ADR 0024).
    expect(next.base).toEqual({ source: 'roll', rgb: [0.9, 0.8, 0.7] });
    expect(next.tone).toEqual(corrected.tone);
  });

  it('Levels: a base picked on the frame stays', () => {
    const picked = { ...edited, base: { source: 'manual', rgb: [0.6, 0.4, 0.2] } } as Recipe;
    const onBase = {
      ...auto,
      invert: { black: [0.2, 0.2, 0.2], white: [0.8, 0.8, 0.8] },
    } as Recipe;
    const next = resetLevels(picked, onBase, auto) as never as Record<string, unknown>;
    expect(next.base).toEqual({ source: 'manual', rgb: [0.6, 0.4, 0.2] });
    expect(next.invert).toEqual({ black: [0.2, 0.2, 0.2], white: [0.8, 0.8, 0.8] });
  });

  it('Dust removal: on or off, the cleaner, the threshold and the growth', () => {
    const next = resetDust(edited, auto) as never as Record<string, unknown>;
    expect(next.dust).toEqual({ enabled: false, cleaner: 'nkscan', threshold: 0.3, grow_px: 1 });
  });
});
