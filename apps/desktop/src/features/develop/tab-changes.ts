// Which tabs of the Develop view hold a setting that differs from the automatic recipe. Only what a
// tab shows for the frame counts.
import type { DustFallback, Recipe } from '../../shared/ipc';
import {
  baseOf,
  colourOf,
  curvesOf,
  daylightOf,
  dustOf,
  geometryOf,
  isBlackAndWhite,
  levelsOf,
  mixerOf,
  monoOf,
  noiseOf,
  sharpenOf,
  splitToneOf,
  toneOf,
} from './recipe-parts';
import type { DevelopTab } from './tab-store';

/** Numbers closer than this count as equal. */
export const SAME_WITHIN = 1e-4;
/**
 * The same for a black or white point and for a side of the crop. An import measures a scan before
 * nkscan cleans the dust off it, and the automatic recipe is found on the cleaned scan, so the two
 * differ a little on a frame nobody has edited: by at most 0.0056 and 0.0038 on 24 scans of six
 * films.
 */
export const SAME_LEVEL_WITHIN = 0.01;
export const SAME_CROP_WITHIN = 0.005;

export interface TabFacts {
  recipe: Recipe | null;
  /** The automatic recipe; null until it is known, and no tab is then marked. */
  auto: Recipe | null;
  /** The automatic recipe on the film base of the frame (for the levels); null until it is known. */
  levelAuto: Recipe | null;
  /** The frame has an infrared plane, so Dust removal is shown. */
  hasIr: boolean;
  /** Why the simple fill runs on this frame instead of nkscan; null when it does not. */
  dustFallback: DustFallback | null;
}

const NONE: Record<DevelopTab, boolean> = {
  film: false,
  crop: false,
  basic: false,
  colour: false,
  detail: false,
};

/** Whether two values of settings are the same: numbers, switches, names and lists of them. */
function same(a: unknown, b: unknown, within = SAME_WITHIN): boolean {
  if (typeof a === 'number' && typeof b === 'number') return Math.abs(a - b) < within;
  if (Array.isArray(a) && Array.isArray(b)) {
    return a.length === b.length && a.every((value, i) => same(value, b[i], within));
  }
  if (typeof a === 'object' && a !== null && typeof b === 'object' && b !== null) {
    const other = b as Record<string, unknown>;
    return Object.entries(a).every(([key, value]) => same(value, other[key], within));
  }
  return a === b;
}

const picks = <T, K extends keyof T>(value: T, keys: readonly K[]) => keys.map((key) => value[key]);

const LIGHT = ['exposure_ev', 'contrast', 'highlights', 'shadows', 'whites', 'blacks'] as const;
const EFFECTS = ['dehaze', 'vignette', 'vignette_midpoint'] as const;
const BALANCE = ['temperature', 'tint', 'red_cyan', 'green_magenta', 'blue_yellow'] as const;

/** The dust settings the section shows: the fill's own only while the fill is what runs. */
function shownDust(recipe: Recipe, fallback: DustFallback | null) {
  const { enabled, cleaner, threshold, grow_px } = dustOf(recipe);
  const runs = fallback ? 'fill' : cleaner;
  return [
    enabled,
    // On a black-and-white roll there is no choice to show.
    fallback === 'black_and_white' ? 'fill' : cleaner,
    ...(runs === 'fill' ? [threshold, grow_px] : []),
  ];
}

/** The tabs that are marked as changed. */
export function changedTabs({
  recipe,
  auto,
  levelAuto,
  hasIr,
  dustFallback,
}: TabFacts): Record<DevelopTab, boolean> {
  if (!recipe || !auto) return NONE;
  const blackAndWhite = isBlackAndWhite(recipe);
  const tone = toneOf(recipe);
  const autoTone = toneOf(auto);
  const colour = colourOf(recipe);
  const autoColour = colourOf(auto);
  const mono = monoOf(recipe);

  const levelsChanged = () => {
    if (!levelAuto) return false;
    const daylight = blackAndWhite ? 0 : daylightOf(recipe) - daylightOf(levelAuto);
    return !same(levelsOf(recipe), levelsOf(levelAuto), SAME_LEVEL_WITHIN) || !same(daylight, 0);
  };
  const film =
    baseOf(recipe).source === 'manual' ||
    levelsChanged() ||
    (hasIr && !same(shownDust(recipe, dustFallback), shownDust(auto, dustFallback)));

  const { crop: area, ...turn } = geometryOf(recipe);
  const { crop: autoArea, ...autoTurn } = geometryOf(auto);
  const crop = !same(area, autoArea, SAME_CROP_WITHIN) || !same(turn, autoTurn);

  const balanceChanged =
    !blackAndWhite &&
    (!same(picks(colour, BALANCE), picks(autoColour, BALANCE)) ||
      (!mono.enabled &&
        !same([colour.saturation, colour.vibrance], [autoColour.saturation, autoColour.vibrance])));
  const basic =
    !same(picks(tone, LIGHT), picks(autoTone, LIGHT)) ||
    balanceChanged ||
    !same(curvesOf(recipe), curvesOf(auto));

  const toned = !same(splitToneOf(recipe), splitToneOf(auto));
  const autoMono = monoOf(auto);
  const colourTab = blackAndWhite
    ? toned
    : toned ||
      mono.enabled !== autoMono.enabled ||
      (mono.enabled ? !same(mono.mix, autoMono.mix) : !same(mixerOf(recipe), mixerOf(auto)));

  const noise = noiseOf(recipe);
  const autoNoise = noiseOf(auto);
  const detail =
    !same(noise.luminance, autoNoise.luminance) ||
    (!blackAndWhite && !same(noise.color, autoNoise.color)) ||
    !same(sharpenOf(recipe), sharpenOf(auto)) ||
    !same(picks(tone, EFFECTS), picks(autoTone, EFFECTS));

  return { film, crop, basic, colour: colourTab, detail };
}
