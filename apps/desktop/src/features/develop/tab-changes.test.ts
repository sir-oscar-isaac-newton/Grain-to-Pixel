import { describe, expect, it } from 'vitest';
import type { Recipe } from '../../shared/ipc';
import { makeRecipe } from '../library/fake-ipc';
import {
  baseOf,
  geometryOf,
  levelsOf,
  withColour,
  withCurve,
  withDaylight,
  withDust,
  withGeometry,
  withLevel,
  withMixerValue,
  withMono,
  withNoise,
  withSharpen,
  withSplitTone,
  withTone,
} from './recipe-parts';
import {
  SAME_CROP_WITHIN,
  SAME_LEVEL_WITHIN,
  SAME_WITHIN,
  changedTabs,
  type TabFacts,
} from './tab-changes';
import type { DevelopTab } from './tab-store';

const auto = makeRecipe('auto');
const blackAndWhite = makeRecipe('auto', {
  invert: { black: [0, 0, 0], white: [1, 1, 1], combine: [0.3, 0.5, 0.2] },
});
const mono = withMono(auto, { enabled: true, mix: [0.3, 0.5, 0.2] });

/** The tabs that are marked, in the order they are in. */
function marked(recipe: Recipe, over: Partial<TabFacts> = {}): DevelopTab[] {
  const reference = over.auto === undefined ? auto : over.auto;
  const changed = changedTabs({
    recipe,
    auto: reference,
    levelAuto: reference,
    hasIr: false,
    dustFallback: null,
    ...over,
  });
  return (Object.keys(changed) as DevelopTab[]).filter((tab) => changed[tab]);
}

const levels = levelsOf(auto);
/** The recipe with the red black point moved. */
const blackRed = (recipe: Recipe, value: number) => withLevel(recipe, 'black', 0, value);

describe('which tabs are marked as changed', () => {
  it('marks none for the automatic recipe', () => {
    expect(marked(auto)).toEqual([]);
    expect(marked(blackAndWhite, { auto: blackAndWhite })).toEqual([]);
  });

  it('marks none while there is no recipe or no automatic one', () => {
    const edited = withTone(auto, { contrast: 10 });
    expect(marked(edited, { auto: null })).toEqual([]);
    expect(
      changedTabs({
        recipe: null,
        auto,
        levelAuto: auto,
        hasIr: true,
        dustFallback: null,
      }),
    ).toEqual({ film: false, crop: false, basic: false, colour: false, detail: false });
  });

  it.each<[string, DevelopTab, Recipe]>([
    ['a level', 'film', blackRed(auto, levels.black[0] + 0.02)],
    ['the daylight correction', 'film', withDaylight(auto, 50)],
    ['the crop', 'crop', withGeometry(auto, { crop: { x: 0, y: 0, w: 1, h: 1 } })],
    ['the angle', 'crop', withGeometry(auto, { angle_deg: 3 })],
    ['a quarter turn', 'crop', withGeometry(auto, { rot90: 2 })],
    ['a flip', 'crop', withGeometry(auto, { flip_v: true })],
    ['a Light slider', 'basic', withTone(auto, { whites: 1 })],
    ['a colour balance value', 'basic', withColour(auto, { tint: 2 })],
    ['saturation', 'basic', withColour(auto, { saturation: 1.5 })],
    [
      'a curve',
      'basic',
      withCurve(auto, 'r', [
        [0, 0.1],
        [1, 1],
      ]),
    ],
    ['the mixer', 'colour', withMixerValue(auto, 'hue', 2, 5)],
    ['the split toning', 'colour', withSplitTone(auto, { balance: 5 })],
    ['the black-and-white switch', 'colour', mono],
    ['the noise reduction', 'detail', withNoise(auto, { luminance: 3 })],
    ['the colour noise', 'detail', withNoise(auto, { color: 3 })],
    ['the sharpening', 'detail', withSharpen(auto, { amount: 30 })],
    ['dehaze', 'detail', withTone(auto, { dehaze: 5 })],
    ['the vignette', 'detail', withTone(auto, { vignette: -5 })],
    ['the vignette midpoint', 'detail', withTone(auto, { vignette_midpoint: 20 })],
  ])('marks %s on the %s tab alone', (_name, tab, recipe) => {
    expect(marked(recipe)).toEqual([tab]);
  });

  it('counts numbers that differ by less than the tolerance as equal', () => {
    expect(marked(withTone(auto, { exposure_ev: SAME_WITHIN / 2 }))).toEqual([]);
    expect(marked(withTone(auto, { exposure_ev: SAME_WITHIN * 2 }))).toEqual(['basic']);
  });

  it('does not mark what an import of an unedited scan leaves: levels and crop a little off', () => {
    const narrower = (by: number) => {
      const { crop } = geometryOf(auto);
      return withGeometry(auto, { crop: { ...crop, h: crop.h - by } });
    };
    // The largest differences measured on real scans.
    expect(marked(blackRed(auto, levels.black[0] + 0.0056))).toEqual([]);
    expect(marked(narrower(0.0038))).toEqual([]);
    expect(marked(blackRed(auto, levels.black[0] + SAME_LEVEL_WITHIN * 1.5))).toEqual(['film']);
    expect(marked(narrower(SAME_CROP_WITHIN * 1.5))).toEqual(['crop']);
    // Only these two: an angle of a tenth of a degree is an edit.
    expect(marked(withGeometry(auto, { angle_deg: geometryOf(auto).angle_deg + 0.1 }))).toEqual([
      'crop',
    ]);
    expect(
      marked(withGeometry(auto, { angle_deg: geometryOf(auto).angle_deg + SAME_WITHIN * 2 })),
    ).toEqual(['crop']);
  });

  it('marks Film for a base picked on the frame', () => {
    const picked = { ...auto, base: { source: 'manual', rgb: baseOf(auto).rgb } } as Recipe;
    expect(marked(picked)).toEqual(['film']);
  });

  it('compares the levels with the automatic ones of the base of the frame', () => {
    const onBase = blackRed(auto, -0.2);
    expect(marked(onBase, { levelAuto: onBase })).toEqual([]);
    expect(marked(auto, { levelAuto: onBase })).toEqual(['film']);
    // Not known yet: the levels do not count.
    expect(marked(auto, { levelAuto: null })).toEqual([]);
  });

  it('counts dust removal only for a frame with an infrared plane', () => {
    const off = withDust(auto, { enabled: false });
    expect(marked(off)).toEqual([]);
    expect(marked(off, { hasIr: true })).toEqual(['film']);
  });

  it('counts the fill’s own settings only while the fill is what runs', () => {
    const coarse = withDust(auto, { threshold: 0.9, grow_px: 7 });
    expect(marked(coarse, { hasIr: true })).toEqual([]);
    expect(marked(coarse, { hasIr: true, dustFallback: 'low_resolution' })).toEqual(['film']);
    const fill = withDust(auto, { cleaner: 'fill' });
    expect(marked(fill, { hasIr: true })).toEqual(['film']);
    // A black-and-white roll has no choice of cleaner to show.
    expect(marked(fill, { hasIr: true, dustFallback: 'black_and_white' })).toEqual([]);
  });

  it('leaves out what a black-and-white frame does not show', () => {
    const over = { auto: blackAndWhite };
    expect(marked(withColour(blackAndWhite, { tint: 9, saturation: 2 }), over)).toEqual([]);
    expect(marked(withMixerValue(blackAndWhite, 'hue', 0, 9), over)).toEqual([]);
    expect(marked(withNoise(blackAndWhite, { color: 9 }), over)).toEqual([]);
    expect(marked(withDaylight(blackAndWhite, 100), over)).toEqual([]);
    // Paper grade is on Basic and Toning on the Colour tab.
    expect(marked(withTone(blackAndWhite, { contrast: 50 }), over)).toEqual(['basic']);
    expect(marked(withSplitTone(blackAndWhite, { shadow_strength: 9 }), over)).toEqual(['colour']);
  });

  it('leaves out what the conversion of a colour frame hides', () => {
    const over = { auto: mono };
    expect(marked(withColour(mono, { saturation: 2, vibrance: 9 }), over)).toEqual([]);
    expect(marked(withMixerValue(mono, 'hue', 0, 9), over)).toEqual([]);
    expect(marked(withColour(mono, { tint: 9 }), over)).toEqual(['basic']);
    expect(marked(withMono(mono, { enabled: true, mix: [1, 0, 0] }), over)).toEqual(['colour']);
    // The mix is not shown while the conversion is off.
    expect(marked(withMono(auto, { enabled: false, mix: [1, 0, 0] }))).toEqual([]);
  });
});
