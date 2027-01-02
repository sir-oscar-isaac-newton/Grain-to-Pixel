// What each section's "Reset" puts back: the settings of that section only, taken from the automatic
// recipe. The generated recipe type allows missing fields, so everything goes through the helpers
// of recipe-parts and gives plain values. The Film base section's reset is not here: it goes back
// to the roll's base, which the backend does (`recipe_change_base`).
import type { Recipe } from '../../shared/ipc';
import {
  colourOf,
  curvesOf,
  dustOf,
  geometryOf,
  mixerOf,
  monoOf,
  noiseOf,
  sharpenOf,
  splitToneOf,
  toneOf,
  withAutoLevels,
  withColour,
  withDust,
  withFittedBase,
  withGeometry,
  withMixer,
  withMono,
  withNoise,
  withSharpen,
  withSplitTone,
  withTone,
} from './recipe-parts';

/**
 * Levels: the black and white points and the daylight correction go back to the automatic levels
 * for the base in use (`levelAuto`, which is `auto` on the frame's base), fitted as the reset of a
 * single level is (ADR 0024 and 0026).
 */
export function resetLevels(recipe: Recipe, levelAuto: Recipe, auto: Recipe): Recipe {
  return withFittedBase(withAutoLevels(recipe, levelAuto), auto);
}

/** Dust removal: on or off, the cleaner, the threshold and the growth. */
export function resetDust(recipe: Recipe, auto: Recipe): Recipe {
  return withDust(recipe, dustOf(auto));
}

/** Crop: the crop only. The aspect-ratio lock is not part of the recipe and stays. */
export function resetCrop(recipe: Recipe, auto: Recipe): Recipe {
  return withGeometry(recipe, { crop: geometryOf(auto).crop });
}

/** Turn and straighten: the straighten angle, the quarter turns and the flips. */
export function resetTurn(recipe: Recipe, auto: Recipe): Recipe {
  const { angle_deg, rot90, flip_h, flip_v } = geometryOf(auto);
  return withGeometry(recipe, { angle_deg, rot90, flip_h, flip_v });
}

/** Light: exposure, contrast, highlights, shadows, whites and blacks. */
export function resetLight(recipe: Recipe, auto: Recipe): Recipe {
  const { exposure_ev, contrast, highlights, shadows, whites, blacks } = toneOf(auto);
  return withTone(recipe, { exposure_ev, contrast, highlights, shadows, whites, blacks });
}

/** Colour balance: the three axes, temperature, tint, saturation and vibrance. */
export function resetColourBalance(recipe: Recipe, auto: Recipe): Recipe {
  return withColour(recipe, colourOf(auto));
}

/** Paper grade: the contrast, which is what a grade sets. */
export function resetPaperGrade(recipe: Recipe, auto: Recipe): Recipe {
  return withTone(recipe, { contrast: toneOf(auto).contrast });
}

/** Curves: all four. */
export function resetCurves(recipe: Recipe, auto: Recipe): Recipe {
  const next = withTone(recipe, {});
  return { ...next, tone: { ...next.tone, curve: curvesOf(auto) } } as Recipe;
}

/** Colour mixer: hue, saturation and lightness of the eight bands. */
export function resetMixer(recipe: Recipe, auto: Recipe): Recipe {
  return withMixer(recipe, mixerOf(auto));
}

/** Split toning (called Toning on a black-and-white frame): its five values. */
export function resetSplitTone(recipe: Recipe, auto: Recipe): Recipe {
  return withSplitTone(recipe, splitToneOf(auto));
}

/** Black and white: the switch and the channel mix. */
export function resetMono(recipe: Recipe, auto: Recipe): Recipe {
  return withMono(recipe, monoOf(auto));
}

/** Noise reduction: luminance and colour. */
export function resetNoise(recipe: Recipe, auto: Recipe): Recipe {
  return withNoise(recipe, noiseOf(auto));
}

/** Output sharpening: amount and radius. The output colour space stays. */
export function resetSharpen(recipe: Recipe, auto: Recipe): Recipe {
  return withSharpen(recipe, sharpenOf(auto));
}

/** Effects: dehaze, the vignette and its midpoint. */
export function resetEffects(recipe: Recipe, auto: Recipe): Recipe {
  const { dehaze, vignette, vignette_midpoint } = toneOf(auto);
  return withTone(recipe, { dehaze, vignette, vignette_midpoint });
}
