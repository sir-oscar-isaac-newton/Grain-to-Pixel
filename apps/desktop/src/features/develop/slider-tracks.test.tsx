// U-45: what the track of each Develop slider shows. The directions come from the fixture that the
// pipeline test of `gtp-app` reads too, so neither the tracks nor the pipeline can be wrong alone.
import { fireEvent, render, screen } from '@testing-library/react';
import type { ReactElement } from 'react';
import { describe, expect, it, vi } from 'vitest';
import colorSource from '../../../../../crates/gtp-edit/src/color.rs?raw';
import fixture from '../../../../../crates/gtp-app/tests/fixtures/slider-tracks.json';
import { makeRecipe } from '../library/fake-ipc';
import { FREE_RATIO } from './crop-ratio';
import { MID_GREY, MIXER_BAND_HUES, castCss, tintCss, tintGreyCss } from './hue-colour';
import { LevelsPanel } from './panels/BaseInvertPanel';
import { ToningPanel } from './panels/BlackWhitePanel';
import { ColourBalancePanel, MixerPanel, MonoPanel, SplitTonePanel } from './panels/ColourPanel';
import { EffectsPanel, NoisePanel, SharpenPanel } from './panels/DetailPanel';
import { DustPanel } from './panels/DustPanel';
import { CropPanel, TurnPanel } from './panels/GeometryPanel';
import { LightPanel } from './panels/TonePanel';
import type { Recipe } from '../../shared/ipc';
import { SPLIT_TONE_DEFAULT, type Channel, type LevelKind } from './recipe-parts';
import {
  CAST_STRENGTH,
  TEMPERATURE_STOPS,
  TINT_STOPS,
  sliderTrack,
  type TrackedSlider,
} from './slider-tracks';

const shared = { readOnly: false, working: false, onChange: vi.fn() };
const colourRecipe = makeRecipe('x');
const combined = makeRecipe('x', {
  invert: { black: [0.1, 0.2, 0.3], white: [0.9, 0.8, 0.7], combine: [0.3, 0.4, 0.3] },
});

const levels = (recipe: Recipe) => (
  <LevelsPanel
    {...shared}
    recipe={recipe}
    pick={null}
    pickReady={false}
    onPickChange={vi.fn()}
    onAutoLevels={vi.fn()}
  />
);

const balance = (recipe: Recipe) => (
  <ColourBalancePanel
    {...shared}
    recipe={recipe}
    picking={false}
    pickReady={false}
    onPickingChange={vi.fn()}
  />
);

const geometry = {
  ...shared,
  recipe: colourRecipe,
  ratio: FREE_RATIO,
  scan: { width: 6000, height: 4000 },
};

/** Every section of Develop that has sliders, by the name the fixture gives it. */
const SECTIONS: Record<string, { ui: ReactElement; mode?: string }> = {
  levels: { ui: levels(colourRecipe) },
  'levels bw': { ui: levels(combined) },
  light: { ui: <LightPanel {...shared} recipe={colourRecipe} /> },
  effects: { ui: <EffectsPanel {...shared} recipe={colourRecipe} /> },
  colour: { ui: balance(colourRecipe) },
  'mixer hue': { ui: <MixerPanel {...shared} recipe={colourRecipe} />, mode: 'Hue' },
  'mixer saturation': {
    ui: <MixerPanel {...shared} recipe={colourRecipe} />,
    mode: 'Saturation',
  },
  'mixer lightness': { ui: <MixerPanel {...shared} recipe={colourRecipe} />, mode: 'Lightness' },
  mono: {
    ui: (
      <MonoPanel
        {...shared}
        recipe={makeRecipe('x', { mono: { enabled: true, mix: [0.25, 0.5, 0.25] } })}
      />
    ),
  },
  split: { ui: <SplitTonePanel {...shared} recipe={colourRecipe} /> },
  crop: {
    ui: (
      <CropPanel
        {...geometry}
        cropping
        cropReady
        detected={null}
        onCroppingChange={vi.fn()}
        onUseAsRollFrameSize={vi.fn()}
        onRatioChange={vi.fn()}
      />
    ),
  },
  turn: { ui: <TurnPanel {...geometry} onGuideChange={vi.fn()} /> },
  dust: {
    ui: (
      <DustPanel
        {...shared}
        recipe={makeRecipe('x', {
          dust: { enabled: true, cleaner: 'fill', threshold: 0.3, grow_px: 4 },
        })}
        flagOn
      />
    ),
  },
  noise: { ui: <NoisePanel {...shared} recipe={colourRecipe} /> },
  sharpen: { ui: <SharpenPanel {...shared} recipe={colourRecipe} /> },
};

/** The track of every slider now on screen, by its name; undefined for a plain one. */
function tracksOnScreen(): Map<string, string | undefined> {
  return new Map(
    screen.getAllByRole('slider').map((thumb) => {
      const label = document.getElementById(thumb.getAttribute('aria-labelledby') ?? '');
      const track = thumb
        .closest('div')
        ?.querySelector<HTMLElement>('[data-gradient]:not([role="slider"])');
      expect(thumb.hasAttribute('data-gradient')).toBe(Boolean(track));
      return [label?.textContent ?? '', track?.style.getPropertyValue('--track-gradient')];
    }),
  );
}

/** The sliders of all sections, named "section: slider", with their tracks. */
function allTracks(): Map<string, string | undefined> {
  const tracks = new Map<string, string | undefined>();
  for (const [section, { ui, mode }] of Object.entries(SECTIONS)) {
    const view = render(ui);
    if (mode) fireEvent.click(screen.getByRole('button', { name: mode }));
    for (const [name, track] of tracksOnScreen()) tracks.set(`${section}: ${name}`, track);
    view.unmount();
  }
  return tracks;
}

const CHANNELS = [
  ['red', 0],
  ['green', 1],
  ['blue', 2],
] as const satisfies ReadonlyArray<readonly [string, Channel]>;
const BANDS = ['Red', 'Orange', 'Yellow', 'Green', 'Aqua', 'Blue', 'Purple', 'Magenta'];

/** Which track each slider must have. Every slider not named here must be plain. */
function expectedTracks(): Map<string, string | undefined> {
  const tracks: Array<[string, TrackedSlider]> = [
    ['levels: Daylight correction', { kind: 'daylight' }],
    ['light: Exposure', { kind: 'tone', key: 'exposure_ev' }],
    ['light: Highlights', { kind: 'tone', key: 'highlights' }],
    ['light: Shadows', { kind: 'tone', key: 'shadows' }],
    ['light: Whites', { kind: 'tone', key: 'whites' }],
    ['light: Blacks', { kind: 'tone', key: 'blacks' }],
    ['effects: Vignette', { kind: 'tone', key: 'vignette' }],
    ['colour: Temperature', { kind: 'colour', key: 'temperature' }],
    ['colour: Tint', { kind: 'colour', key: 'tint' }],
    ['colour: Cyan / red', { kind: 'colour', key: 'red_cyan' }],
    ['colour: Magenta / green', { kind: 'colour', key: 'green_magenta' }],
    ['colour: Yellow / blue', { kind: 'colour', key: 'blue_yellow' }],
    ['colour: Saturation', { kind: 'colour', key: 'saturation' }],
    ['colour: Vibrance', { kind: 'colour', key: 'vibrance' }],
  ];
  for (const end of ['black', 'white'] as const satisfies readonly LevelKind[]) {
    for (const [name, channel] of CHANNELS) {
      const slider = `${end === 'black' ? 'Black' : 'White'} point, ${name}`;
      tracks.push(
        [`levels: ${slider}`, { kind: 'point', end, channel, blackAndWhite: false }],
        [`levels bw: ${slider}`, { kind: 'point', end, channel, blackAndWhite: true }],
      );
    }
  }
  for (const mode of ['hue', 'saturation', 'lightness'] as const) {
    BANDS.forEach((name, band) =>
      tracks.push([`mixer ${mode}: ${name}`, { kind: 'mixer', mode, band }]),
    );
  }
  for (const [name, channel] of CHANNELS) {
    tracks.push([`mono: Mix, ${name}`, { kind: 'mix', channel }]);
  }
  for (const [name, key] of [
    ['Highlights hue', 'highlight_hue'],
    ['Highlights strength', 'highlight_strength'],
    ['Shadows hue', 'shadow_hue'],
    ['Shadows strength', 'shadow_strength'],
    ['Balance', 'balance'],
  ] as const) {
    tracks.push([`split: ${name}`, { kind: 'split', key, split: SPLIT_TONE_DEFAULT }]);
  }
  return new Map(tracks.map(([name, slider]) => [name, sliderTrack(slider)]));
}

const PLAIN = [
  'light: Contrast',
  'effects: Dehaze',
  'effects: Vignette midpoint',
  'turn: Straighten',
  'crop: Left side',
  'crop: Top side',
  'crop: Right side',
  'crop: Bottom side',
  'dust: Sensitivity',
  'dust: Widen spots by',
  'noise: Luminance',
  'noise: Colour',
  'sharpen: Amount',
  'sharpen: Radius',
];

describe('the sliders of Develop', () => {
  it('have the tracks of what they change, and the others are plain', () => {
    const tracks = allTracks();
    const expected = expectedTracks();
    for (const [name, track] of expected) {
      expect(track, name).toMatch(/^linear-gradient\(to right, /);
      expect(tracks.get(name), name).toBe(track);
    }
    const plain = [...tracks].filter(([, track]) => track === undefined).map(([name]) => name);
    expect(plain.sort()).toEqual([...PLAIN].sort());
    expect(tracks.size).toBe(expected.size + PLAIN.length);
  });

  it('show the strength and balance tracks in the chosen hues', () => {
    const split = (hue: number) =>
      makeRecipe('x', { color: { split_tone: { highlight_hue: hue, shadow_hue: hue + 100 } } });
    const view = render(<SplitTonePanel {...shared} recipe={split(0)} />);
    const ends = (a: string, b: string) => `linear-gradient(to right, ${a}, ${b})`;
    for (const hue of [0, 200]) {
      view.rerender(<SplitTonePanel {...shared} recipe={split(hue)} />);
      const tracks = tracksOnScreen();
      expect(tracks.get('Highlights strength')).toBe(ends(tintGreyCss(hue), tintCss(hue)));
      expect(tracks.get('Shadows strength')).toBe(ends(tintGreyCss(hue + 100), tintCss(hue + 100)));
      // -100 is the shadows' tint everywhere, +100 the highlights'.
      expect(tracks.get('Balance')).toBe(ends(tintCss(hue + 100), tintCss(hue)));
    }
  });

  it('are the same in the Toning section of a black-and-white frame', () => {
    render(<ToningPanel {...shared} recipe={combined} />);
    for (const [name, track] of tracksOnScreen()) {
      expect(track, name).toBe(expectedTracks().get(`split: ${name}`));
    }
  });

  it('change with the mode of the colour mixer, and back', () => {
    render(<MixerPanel {...shared} recipe={colourRecipe} />);
    const red = () => tracksOnScreen().get('Red');
    const hue = red();
    for (const mode of ['Saturation', 'Lightness', 'Hue']) {
      const before = red();
      fireEvent.click(screen.getByRole('button', { name: mode }));
      expect(red()).not.toBe(before);
    }
    expect(red()).toBe(hue);
  });
});

/** A colour of a track, as Oklab and, for an `rgb()` one, as linear Rec.2020. */
interface Sample {
  lab: [number, number, number];
  rgb2020?: number[];
}

/** Linear sRGB to linear Rec.2020 (Recommendation ITU-R BT.2087). */
const SRGB_TO_REC2020 = [
  [0.627404, 0.329283, 0.043313],
  [0.069097, 0.91954, 0.011362],
  [0.016391, 0.088013, 0.895595],
];

const dot = (row: readonly number[], v: readonly number[]) =>
  row.reduce((sum, c, i) => sum + c * (v[i] ?? 0), 0);

/** Linear sRGB to Oklab (Ottosson). */
function oklab(linear: readonly number[]): [number, number, number] {
  const lms = [
    [0.4122214708, 0.5363325363, 0.0514459929],
    [0.2119034982, 0.6806995451, 0.1073969566],
    [0.0883024619, 0.2817188376, 0.6299787005],
  ].map((row) => Math.cbrt(dot(row, linear)));
  return [
    dot([0.2104542553, 0.793617785, -0.0040720468], lms),
    dot([1.9779984951, -2.428592205, 0.4505937099], lms),
    dot([0.0259040371, 0.7827717662, -0.808675766], lms),
  ];
}

function sample(colour: string): Sample {
  const oklch = /^oklch\(([\d.]+) ([\d.]+) ([\d.]+)deg\)$/.exec(colour);
  if (oklch) {
    const [l = 0, c = 0, h = 0] = oklch.slice(1).map(Number);
    const angle = (h * Math.PI) / 180;
    return { lab: [l, c * Math.cos(angle), c * Math.sin(angle)] };
  }
  const rgb = /^rgb\((\d+) (\d+) (\d+)\)$/.exec(colour);
  if (!rgb) throw new Error(`not a colour of a track: ${colour}`);
  const linear = rgb.slice(1).map((n) => {
    const c = Number(n) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return { lab: oklab(linear), rgb2020: SRGB_TO_REC2020.map((row) => dot(row, linear)) };
}

/** The same thresholds as in `slider_tracks.rs`. */
const BRIGHTNESS_STEP = 0.02;
const SAME_BRIGHTNESS = 0.05;
const COLOUR_STEP = 0.02;
const SAME_COLOUR = 0.01;
const SHARE_STEP = 0.01;

interface Case {
  track: string;
  at?: number[];
  brightness?: string;
  rises?: string[];
  falls?: string[];
  colourfulness?: string;
  hue?: string;
}

const cases: readonly Case[] = fixture.cases;

function holds(change: string, delta: number, step: number, same: number): boolean {
  if (change === 'up') return delta > step;
  if (change === 'down') return delta < -step;
  return Math.abs(delta) < same;
}

function share(colour: Sample, channel: string): number {
  const rgb = colour.rgb2020;
  if (!rgb) throw new Error('channels are only compared on rgb() colours');
  return (
    (rgb['rgb'.indexOf(channel)] ?? 0) /
    Math.max(
      rgb.reduce((a, b) => a + b),
      1e-9,
    )
  );
}

/** What of the case's claims the two ends of its track do not show. */
function faults(found: Case, track: string): string[] {
  const stops = track.match(/(?:rgb|oklch)\([^)]*\)/g) ?? [];
  const [from = 0, to = 1] = found.at ?? [];
  const stop = (at: number) => sample(stops[Math.round(at * (stops.length - 1))] ?? '');
  const low = stop(from);
  const high = stop(to);
  const [l0, a0, b0] = low.lab;
  const [l1, a1, b1] = high.lab;
  const wrong: string[] = [];
  const check = (ok: boolean, what: string) => {
    if (!ok) wrong.push(`${found.track}: ${what} (${track})`);
  };
  if (found.brightness) {
    const ok = holds(found.brightness, l1 - l0, BRIGHTNESS_STEP, SAME_BRIGHTNESS);
    check(ok, `brightness is not ${found.brightness}`);
  }
  if (found.colourfulness) {
    const delta = Math.hypot(a1, b1) - Math.hypot(a0, b0);
    const ok = holds(found.colourfulness, delta, COLOUR_STEP, SAME_COLOUR);
    check(ok, `colourfulness is not ${found.colourfulness}`);
  }
  if (found.hue) {
    const turn = (((Math.atan2(b1, a1) - Math.atan2(b0, a0)) * 180) / Math.PI + 360) % 360;
    check(found.hue === 'up' && turn > 5 && turn < 180, `the hue turns by ${turn}`);
  }
  for (const channel of found.rises ?? []) {
    check(share(high, channel) - share(low, channel) > SHARE_STEP, `${channel} does not rise`);
  }
  for (const channel of found.falls ?? []) {
    check(share(low, channel) - share(high, channel) > SHARE_STEP, `${channel} does not fall`);
  }
  return wrong;
}

describe('the directions of the tracks', () => {
  it('are stated in the fixture for every slider with a track, and for no other', () => {
    const coloured = [...allTracks()].filter(([, track]) => track !== undefined);
    expect(cases.map((c) => c.track).sort()).toEqual(coloured.map(([name]) => name).sort());
  });

  it('are what the pipeline does, as the fixture says', () => {
    const tracks = allTracks();
    expect(cases.flatMap((c) => faults(c, tracks.get(c.track) ?? ''))).toEqual([]);
  });
});

describe('the colours of the tracks', () => {
  const stopsOf = (slider: TrackedSlider) =>
    (sliderTrack(slider)?.match(/(?:rgb|oklch)\([^)]*\)/g) ?? []).map(sample);
  const hueOf = ({ lab: [, a, b] }: Sample) => ((Math.atan2(b, a) * 180) / Math.PI + 360) % 360;
  const expectHue = (stop: Sample | undefined, hue: number) => {
    if (!stop) throw new Error('the track has no such stop');
    expect(Math.hypot(stop.lab[1], stop.lab[2])).toBeGreaterThan(0.1);
    expect(hueOf(stop)).toBeCloseTo(hue, 3);
  };

  it('are the band’s own for the saturation and lightness of the mixer', () => {
    MIXER_BAND_HUES.forEach((hue, band) => {
      expectHue(stopsOf({ kind: 'mixer', mode: 'saturation', band }).at(-1), hue);
      expectHue(stopsOf({ kind: 'mixer', mode: 'lightness', band })[1], hue);
    });
  });

  it('are red, green and blue for the channel mix', () => {
    const hues = [20, 143, 264];
    for (const [, channel] of CHANNELS) {
      expectHue(stopsOf({ kind: 'mix', channel })[1], hues[channel] ?? 0);
    }
  });

  it('are dark for the black points and light for the white ones', () => {
    for (const [, channel] of CHANNELS) {
      const of = (end: LevelKind) =>
        stopsOf({ kind: 'point', end, channel, blackAndWhite: false }).map(({ lab }) => lab[0]);
      expect(Math.max(...of('black'))).toBeLessThan(0.55);
      expect(Math.min(...of('white'))).toBeGreaterThan(0.7);
    }
  });
});

describe('temperature and tint', () => {
  it('have the stops of the Rust pipeline', () => {
    const rust = (name: string) =>
      Number(new RegExp(`pub const ${name}: f32 = ([\\d.]+);`).exec(colorSource)?.[1]);
    expect(rust('TEMPERATURE_STOPS')).toBe(TEMPERATURE_STOPS);
    expect(rust('TINT_STOPS')).toBe(TINT_STOPS);
  });

  it('show the pipeline’s gains on mid grey, 1.5 times as strong', () => {
    expect(CAST_STRENGTH).toBe(1.5);
    const grey = castCss(MID_GREY, [0, 0, 0]);
    expect(sliderTrack({ kind: 'colour', key: 'temperature' })).toBe(
      `linear-gradient(to right, ${castCss(MID_GREY, [-0.75, 0, 0.75])}, ${grey}, ${castCss(
        MID_GREY,
        [0.75, 0, -0.75],
      )})`,
    );
    expect(sliderTrack({ kind: 'colour', key: 'tint' })).toBe(
      `linear-gradient(to right, ${castCss(MID_GREY, [-0.5, 1, -0.5])}, ${grey}, ${castCss(
        MID_GREY,
        [0.5, -1, 0.5],
      )})`,
    );
  });
});

describe('the grey tracks', () => {
  const colours = (track: string | undefined) =>
    (track?.match(/rgb\((\d+) (\d+) (\d+)\)/g) ?? []).map((c) => c.match(/\d+/g)?.map(Number));

  it('have no hue for the points of a black-and-white frame, dark for black, light for white', () => {
    const of = (end: LevelKind) =>
      colours(sliderTrack({ kind: 'point', end, channel: 0, blackAndWhite: true })).map((rgb) => {
        const [r = 0, g, b] = rgb ?? [];
        expect(g).toBe(r);
        expect(b).toBe(r);
        return r;
      });
    const [blackFrom = 0, blackTo = 0] = of('black');
    const [whiteFrom = 0, whiteTo = 0] = of('white');
    expect(blackFrom).toBeGreaterThan(blackTo);
    expect(whiteFrom).toBeGreaterThan(whiteTo);
    expect(whiteTo).toBeGreaterThan(blackFrom);
  });

  it('lie in the part of the tonal range their slider works on', () => {
    const middle = (key: 'blacks' | 'shadows' | 'highlights' | 'whites') =>
      colours(sliderTrack({ kind: 'tone', key }))[1]?.[0] ?? 0;
    expect(middle('blacks')).toBeLessThan(middle('shadows'));
    expect(middle('shadows')).toBeLessThan(middle('highlights'));
    expect(middle('highlights')).toBeLessThan(middle('whites'));
  });
});
