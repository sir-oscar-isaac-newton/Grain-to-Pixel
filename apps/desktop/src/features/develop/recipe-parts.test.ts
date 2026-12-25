import { describe, expect, it } from 'vitest';
import type { Recipe } from '../../shared/ipc';
import { makeRecipe } from '../library/fake-ipc';
import {
  baseOf,
  levelsOf,
  triple,
  daylightOf,
  withAutoLevels,
  withBase,
  withDaylight,
  withLevel,
  withLevels,
} from './recipe-parts';

const recipe = (parts: Record<string, unknown>) => parts as unknown as Recipe;

describe('recipe parts', () => {
  it('reads plain numbers from lists that are missing, short or hold null', () => {
    expect(triple([1, 2, 3], 0)).toEqual([1, 2, 3]);
    expect(triple(undefined, 1)).toEqual([1, 1, 1]);
    expect(triple(null, 0.5)).toEqual([0.5, 0.5, 0.5]);
    expect(triple([null, 2, Number.NaN], 9)).toEqual([9, 2, 9]);
    expect(triple([1], 0)).toEqual([1, 0, 0]);
  });

  it('reads the base: where it comes from and its value, with defaults for a bare recipe', () => {
    expect(baseOf(makeRecipe('x'))).toEqual({ source: 'roll', rgb: [1, 1, 1] });
    expect(baseOf(makeRecipe('x', { base: { source: 'manual', rgb: [0.8, 0.5, 0.3] } }))).toEqual({
      source: 'manual',
      rgb: [0.8, 0.5, 0.3],
    });
    expect(baseOf(recipe({}))).toEqual({ source: 'roll', rgb: [1, 1, 1] });
    expect(baseOf(recipe({ base: { source: 'nonsense', rgb: [null, 2, 3] } }))).toEqual({
      source: 'roll',
      rgb: [1, 2, 3],
    });
  });

  it('reads the levels, with the defaults of a bare recipe', () => {
    expect(levelsOf(makeRecipe('x'))).toEqual({ black: [0.1, 0.2, 0.3], white: [0.9, 0.8, 0.7] });
    expect(levelsOf(recipe({}))).toEqual({ black: [0, 0, 0], white: [1, 1, 1] });
  });

  it('replaces the base without touching anything else, or the recipe it came from', () => {
    const before = makeRecipe('x');
    const after = withBase(before, { source: 'manual', rgb: [0.7, 0.6, 0.5] });
    expect(baseOf(after)).toEqual({ source: 'manual', rgb: [0.7, 0.6, 0.5] });
    expect(after).toMatchObject({
      tag: 'x',
      geometry: (before as unknown as { geometry: unknown }).geometry,
    });
    expect(levelsOf(after)).toEqual(levelsOf(before));
    expect(baseOf(before).source).toBe('roll');
  });

  it('replaces the levels, or one channel of one of them', () => {
    const before = makeRecipe('x');
    const all = withLevels(before, { black: [0.01, 0.02, 0.03], white: [1.1, 1.2, 1.3] });
    expect(levelsOf(all)).toEqual({ black: [0.01, 0.02, 0.03], white: [1.1, 1.2, 1.3] });
    expect(baseOf(all)).toEqual(baseOf(before));

    const one = withLevel(before, 'white', 1, 0.55);
    expect(levelsOf(one)).toEqual({ black: [0.1, 0.2, 0.3], white: [0.9, 0.55, 0.7] });
    const other = withLevel(one, 'black', 2, 0);
    expect(levelsOf(other)).toEqual({ black: [0.1, 0.2, 0], white: [0.9, 0.55, 0.7] });
    expect(levelsOf(before).white[1]).toBe(0.8);
  });

  it('keeps the channel weights of a combined inversion when a point moves', () => {
    const before = makeRecipe('x');
    const combined = {
      ...before,
      invert: { ...before.invert, combine: [0.2, 0.5, 0.3] },
    } as Recipe;
    expect(
      withLevels(combined, { black: [0.4, 0.4, 0.4], white: [1, 1, 1] }).invert?.combine,
    ).toEqual([0.2, 0.5, 0.3]);
    expect(withLevel(combined, 'white', 0, 0.95).invert?.combine).toEqual([0.2, 0.5, 0.3]);
    expect(
      withLevels(before, { black: [0, 0, 0], white: [1, 1, 1] }).invert?.combine,
    ).toBeUndefined();
  });

  it('takes the weights of the automatic inversion, and none for a colour frame', () => {
    const colour = makeRecipe('colour');
    const mono = {
      ...colour,
      invert: { black: [0.3, 0.3, 0.3], white: [1.7, 1.7, 1.7], combine: [0.1, 0.6, 0.3] },
    } as Recipe;
    const toMono = withAutoLevels(colour, mono);
    expect(toMono.invert?.combine).toEqual([0.1, 0.6, 0.3]);
    expect(levelsOf(toMono)).toEqual({ black: [0.3, 0.3, 0.3], white: [1.7, 1.7, 1.7] });
    const back = withAutoLevels(mono, colour);
    expect(back.invert?.combine).toBeUndefined();
    expect(levelsOf(back)).toEqual(levelsOf(colour));
  });

  it('reads the daylight correction as 0 when missing, and keeps it inside its range', () => {
    expect(daylightOf(makeRecipe('x'))).toBe(0);
    expect(daylightOf(recipe({}))).toBe(0);
    expect(daylightOf(recipe({ invert: { daylight: null } }))).toBe(0);
    expect(daylightOf(recipe({ invert: { daylight: 37 } }))).toBe(37);
    expect(daylightOf(recipe({ invert: { daylight: 400 } }))).toBe(200);
    expect(daylightOf(recipe({ invert: { daylight: -1 } }))).toBe(0);
  });

  it('sets the daylight correction, and leaves it out again at 0', () => {
    const before = makeRecipe('x');
    const on = withDaylight(before, 100);
    expect(daylightOf(on)).toBe(100);
    expect(levelsOf(on)).toEqual(levelsOf(before));
    expect(before.invert).not.toHaveProperty('daylight');
    // The same text as before, which is how the undo history tells recipes apart.
    expect(JSON.stringify(withDaylight(on, 0))).toBe(JSON.stringify(before));
  });

  it('keeps the daylight correction when a level is set, and drops it with automatic levels', () => {
    const on = withDaylight(makeRecipe('x'), 100);
    expect(daylightOf(withLevels(on, { black: [0, 0, 0], white: [1, 1, 1] }))).toBe(100);
    expect(daylightOf(withLevel(on, 'white', 0, 0.5))).toBe(100);
    expect(withAutoLevels(on, makeRecipe('auto')).invert).not.toHaveProperty('daylight');
  });
});
