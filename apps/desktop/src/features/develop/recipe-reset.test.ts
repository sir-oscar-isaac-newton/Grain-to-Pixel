import { describe, expect, it } from 'vitest';
import { makeRecipe } from '../library/fake-ipc';
import {
  resetBaseInvert,
  resetColour,
  resetDetail,
  resetDust,
  resetGeometry,
  resetTone,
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

describe('what a panel reset puts back', () => {
  it('Colour: the sliders, the black-and-white setting, the colour mixer and the split toning, nothing else', () => {
    const next = resetColour(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.color).toMatchObject({ red_cyan: 0, saturation: 1.1 });
    expect(next.mono).toMatchObject({ enabled: false });
    expect(next.color?.split_tone).toEqual({
      highlight_hue: 40,
      highlight_strength: 0,
      shadow_hue: 220,
      shadow_strength: 0,
      balance: 0,
    });
    expect(next.color?.mixer).toEqual(auto.color?.mixer);
    expect(next.tone).toEqual(edited.tone);
    expect(next.geometry).toEqual(edited.geometry);
  });

  it('Tone: the sliders and all the curves, nothing else', () => {
    const next = resetTone(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.tone).toMatchObject({ contrast: 0, exposure_ev: 0 });
    expect(next.tone?.vignette).toEqual({ amount: 0, midpoint: 50 });
    expect((next.tone?.curve as Record<string, unknown>).master).toEqual([
      [0, 0.1],
      [1, 1],
    ]);
    expect((next.tone?.curve as Record<string, unknown>).r).toEqual([]);
    expect(next.color).toEqual(edited.color);
  });

  it('Geometry: crop, angle, turns and flips', () => {
    const next = resetGeometry(edited, auto) as never as Record<string, unknown>;
    expect(next.geometry).toEqual({
      crop: { x: 0, y: 0, w: 0.5, h: 0.5 },
      angle_deg: 0,
      rot90: 0,
      flip_h: false,
      flip_v: false,
    });
  });

  it('Film base: the base and the levels', () => {
    const corrected = withDaylight(edited, 100);
    const next = resetBaseInvert(corrected, auto) as never as Record<string, unknown>;
    expect(next.base).toEqual({ source: 'roll', rgb: [0.9, 0.8, 0.7] });
    expect(next.invert).toEqual({ black: [0.01, 0.02, 0.03], white: [0.5, 0.6, 0.7] });
  });

  it('Dust: on or off, the cleaner, the threshold and the growth', () => {
    const next = resetDust(edited, auto) as never as Record<string, unknown>;
    expect(next.dust).toEqual({ enabled: false, cleaner: 'nkscan', threshold: 0.3, grow_px: 1 });
  });

  it('Detail: the noise reduction, the amount and radius of the sharpening, and the output space stays', () => {
    const next = resetDetail(edited, auto) as never as Record<string, Record<string, unknown>>;
    expect(next.noise).toEqual({ luminance: 8, color: 15 });
    expect(next.output).toMatchObject({ space: 'adobe', sharpen: { amount: 20, radius_px: 0.5 } });
    expect(next.tone).toEqual(edited.tone);
    expect(next.color).toEqual(edited.color);
  });

  it('Detail: an automatic recipe without a noise block gives zeros', () => {
    const next = resetDetail(edited, makeRecipe('bare')) as never as Record<
      string,
      Record<string, unknown>
    >;
    expect(next.noise).toEqual({ luminance: 0, color: 0 });
  });
});
