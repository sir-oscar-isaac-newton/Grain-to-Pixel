/**
 * The coloured tracks of the Develop sliders (U-45): what each one changes, from its lowest value
 * on the left to its highest on the right. `sliderTrack` is the one place that says which slider has
 * which track. Like the rest of `hue-colour.ts` they are a guide for the screen in sRGB, not a proof
 * of what the pipeline makes of a picture. `crates/gtp-app/tests/fixtures/slider-tracks.json` states
 * the direction of each; a test of the tracks and one of the pipeline both check it.
 */
import {
  BAND_CHROMA,
  BAND_LIGHTNESS,
  MID_GREY,
  MIXER_BAND_HUES,
  axisGradientCss,
  bandHueGradientCss,
  castCss,
  channelCastCss,
  gradientCss,
  hueGradientCss,
  linearRec2020Css,
  oklchCss,
  tintCss,
  tintGreyCss,
} from './hue-colour';
import type {
  Channel,
  ColourKey,
  LevelKind,
  MixerMode,
  SplitToneKey,
  SplitToneSetting,
  ToneKey,
} from './recipe-parts';

/** Stops between red and blue at a temperature of +-100, as in `color.rs`; a test compares them. */
export const TEMPERATURE_STOPS = 1;
/** Stops between green and red/blue at a tint of +-100, as in `color.rs`. */
export const TINT_STOPS = 1;
/**
 * Temperature and tint are drawn this much stronger than they act. At their true strength the
 * channels are 1 stop apart at the ends, which is hard to see on a thin track; at 1.5 stops they
 * are as strong as the three colour axes.
 */
export const CAST_STRENGTH = 1.5;

/** Which slider a track is for, with what its colours depend on. */
export type TrackedSlider =
  | { kind: 'daylight' }
  | { kind: 'point'; end: LevelKind; channel: Channel; blackAndWhite: boolean }
  | { kind: 'tone'; key: ToneKey }
  | { kind: 'colour'; key: ColourKey }
  | { kind: 'mixer'; mode: MixerMode; band: number }
  | { kind: 'mix'; channel: Channel }
  | { kind: 'split'; key: SplitToneKey; split: SplitToneSetting };

/** A gradient through greys given as linear values. */
const greys = (...values: number[]) => gradientCss(values.map((v) => linearRec2020Css([v, v, v])));

/** Dark to light, for a slider that moves the brightness of everything. */
const BRIGHTNESS = greys(0.004, MID_GREY, 1);

/** The tone sliders with a track; each grey runs within its own part of the tonal range. */
const TONE_TRACKS: Partial<Record<ToneKey, string>> = {
  exposure_ev: BRIGHTNESS,
  highlights: greys(0.25, 0.5, 1),
  shadows: greys(0, 0.03, 0.2),
  whites: greys(0.35, 0.6, 1),
  blacks: greys(0, 0.01, 0.09),
  vignette: BRIGHTNESS,
};

/** Blue to amber: the pipeline's temperature gains (red up, blue down) on a mid grey. */
const TEMPERATURE = gradientCss(
  [-1, 0, 1].map((t) => {
    const stops = (t * TEMPERATURE_STOPS * CAST_STRENGTH) / 2;
    return castCss(MID_GREY, [stops, 0, -stops]);
  }),
);

/** Green to magenta: the pipeline's tint gains (green down, red and blue up) on a mid grey. */
const TINT = gradientCss(
  [-1, 0, 1].map((t) => {
    const stops = (t * TINT_STOPS * CAST_STRENGTH) / 3;
    return castCss(MID_GREY, [stops, -2 * stops, stops]);
  }),
);

/** Saturation and vibrance go round the hues (from red to red) while the chroma rises. */
const SWEEP_HUES = [20, 80, 140, 200, 260, 320, 380];
const SWEEP_LIGHTNESS = 0.7;

function sweep(fromChroma: number, toChroma: number): string {
  const last = SWEEP_HUES.length - 1;
  return gradientCss(
    SWEEP_HUES.map((hue, i) => {
      const chroma = fromChroma + ((toChroma - fromChroma) * i) / last;
      return oklchCss(SWEEP_LIGHTNESS, Number(chroma.toFixed(3)), hue);
    }),
  );
}

const COLOUR_TRACKS: Record<ColourKey, string> = {
  red_cyan: axisGradientCss('red_cyan'),
  green_magenta: axisGradientCss('green_magenta'),
  blue_yellow: axisGradientCss('blue_yellow'),
  temperature: TEMPERATURE,
  tint: TINT,
  saturation: sweep(0, 0.19),
  // Vibrance starts with a little colour and ends less vivid: it spares what is vivid already.
  vibrance: sweep(0.03, 0.14),
};

/** As shot (mid grey) to amber: the correction warms tungsten film. */
const DAYLIGHT = gradientCss([
  linearRec2020Css([MID_GREY, MID_GREY, MID_GREY]),
  linearRec2020Css([0.45, 0.2, 0.05]),
]);

/** Dark to light in one hue. */
const lightness = (hue: number) =>
  gradientCss([
    oklchCss(0.3, 0.08, hue),
    oklchCss(BAND_LIGHTNESS, BAND_CHROMA, hue),
    oklchCss(0.95, 0.05, hue),
  ]);

/** The chroma at the top of a band's Saturation track. */
const FULL_CHROMA = 0.17;

const MIXER_TRACKS: Record<MixerMode, readonly string[]> = {
  hue: MIXER_BAND_HUES.map((_, band) => bandHueGradientCss(band)),
  saturation: MIXER_BAND_HUES.map((hue) =>
    gradientCss([oklchCss(BAND_LIGHTNESS, 0, hue), oklchCss(BAND_LIGHTNESS, FULL_CHROMA, hue)]),
  ),
  lightness: MIXER_BAND_HUES.map(lightness),
};

/** The red, green and blue weights of the channel mix, in the hues of those mixer bands. */
const MIX_TRACKS = [0, 3, 5].map((band) => lightness(MIXER_BAND_HUES[band] ?? 0));

/** The grey a point's colours are made from (linear), and how far they go from it, in stops. */
const POINT_CASTS: Record<LevelKind, { grey: number; stops: number }> = {
  black: { grey: 0.05, stops: 1.6 },
  white: { grey: 0.6, stops: 0.9 },
};

/**
 * A higher black or white point takes its channel away, so the track runs from the channel's
 * colour to its opposite; dark for the shadows' end, light for the highlights'.
 */
const POINT_TRACKS: Record<LevelKind, readonly string[]> = {
  black: pointTracks('black'),
  white: pointTracks('white'),
};

function pointTracks(end: LevelKind): string[] {
  const { grey, stops } = POINT_CASTS[end];
  return [0, 1, 2].map((channel) =>
    gradientCss([1, 0, -1].map((side) => channelCastCss(grey, channel, side * stops))),
  );
}

/** On a black-and-white frame a point only changes the brightness: lighter to darker grey. */
const MONO_POINT_TRACKS: Record<LevelKind, string> = {
  black: greys(0.12, 0.008),
  white: greys(0.85, 0.3),
};

const HUES = hueGradientCss();

function splitTrack(key: SplitToneKey, split: SplitToneSetting): string {
  switch (key) {
    case 'highlight_hue':
    case 'shadow_hue':
      return HUES;
    case 'highlight_strength':
      return gradientCss([tintGreyCss(split.highlight_hue), tintCss(split.highlight_hue)]);
    case 'shadow_strength':
      return gradientCss([tintGreyCss(split.shadow_hue), tintCss(split.shadow_hue)]);
    case 'balance':
      // -100 gives the shadows' tint to every tone, +100 the highlights' (`split_tone.rs`).
      return gradientCss([tintCss(split.shadow_hue), tintCss(split.highlight_hue)]);
  }
}

/** The track of a slider, as a CSS background; undefined for a plain one. */
export function sliderTrack(slider: TrackedSlider): string | undefined {
  switch (slider.kind) {
    case 'daylight':
      return DAYLIGHT;
    case 'point':
      return slider.blackAndWhite
        ? MONO_POINT_TRACKS[slider.end]
        : POINT_TRACKS[slider.end][slider.channel];
    case 'tone':
      return TONE_TRACKS[slider.key];
    case 'colour':
      return COLOUR_TRACKS[slider.key];
    case 'mixer':
      return MIXER_TRACKS[slider.mode][slider.band];
    case 'mix':
      return MIX_TRACKS[slider.channel];
    case 'split':
      return splitTrack(slider.key, slider.split);
  }
}
