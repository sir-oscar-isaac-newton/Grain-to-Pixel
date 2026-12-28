import { describe, expect, it } from 'vitest';
import histogram from '../../../../../packages/ui/src/Histogram.module.css?raw';
import slider from '../../../../../packages/ui/src/Slider.module.css?raw';
import css from './tokens.css?raw';
import { STYLES } from './style';

type Tokens = Map<string, string>;

/** The rules of tokens.css: their selectors and their declarations. */
const rules = [...css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{([^}]*)\}/g)].map(
  ([, selectors = '', body = '']) => ({
    selectors: selectors.split(',').map((s) => s.trim()),
    tokens: new Map(
      body
        .split(';')
        .map((line) => line.trim())
        .filter(Boolean)
        .map((line) => {
          const at = line.indexOf(':');
          return [line.slice(0, at).trim(), line.slice(at + 1).trim()] as const;
        }),
    ),
  }),
);

const isShared = (rule: (typeof rules)[number]) => rule.selectors.join() === ':root';

/** What one style sets itself. */
function own(style: string): Tokens {
  const rule = rules.find((r) => r.selectors.includes(`:root[data-style='${style}']`));
  if (!rule) throw new Error(`no rule for ${style}`);
  return rule.tokens;
}

/** Everything in force in one style. */
function inForce(style: string): Tokens {
  return new Map([...rules.filter(isShared).flatMap((r) => [...r.tokens]), ...own(style)]);
}

function value(tokens: Tokens, name: string): string {
  const found = tokens.get(name);
  if (found === undefined) throw new Error(`no token ${name}`);
  return found;
}

/** WCAG relative luminance of an opaque hex colour. */
function luminance(colour: string): number {
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(colour)?.[1];
  if (!hex) throw new Error(`not an opaque hex colour: ${colour}`);
  const full = hex.length === 3 ? [...hex].map((c) => c + c).join('') : hex;
  const [r = 0, g = 0, b = 0] = [0, 2, 4].map((i) => {
    const c = parseInt(full.slice(i, i + 2), 16) / 255;
    return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4;
  });
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

function contrast(a: string, b: string): number {
  const [dark = 0, light = 0] = [luminance(a), luminance(b)].sort((x, y) => x - y);
  return (light + 0.05) / (dark + 0.05);
}

/** The faces text is written on. */
const FACES = ['--surface', '--surface-raised', '--control', '--pressed'];

/** Foreground, background, and the least contrast between them (WCAG AA). */
const PAIRS: ReadonlyArray<readonly [string, string, number]> = [
  ...['--text', '--text-muted', '--ok', '--warn', '--error'].flatMap((text) =>
    [...FACES, '--field'].map((face) => [text, face, 4.5] as const),
  ),
  ['--field-text', '--field', 4.5],
  ['--accent-text', '--accent', 4.5],
  ['--canvas-text', '--canvas', 4.5],
  ...['--surface', '--surface-raised', '--field'].flatMap((next) => [
    ['--control-edge', next, 3] as const,
    ['--selection', next, 3] as const,
    ['--focus', next, 3] as const,
  ]),
  ['--focus', '--control', 3],
  ['--plot-line', '--plot', 4.5],
  ...['r', 'g', 'b'].flatMap((channel) => [
    [`--channel-${channel}`, '--plot', 3] as const,
    [`--curve-${channel}`, '--plot', 3] as const,
  ]),
];

type Rgb = readonly [number, number, number];
/** A colour with how opaque it is, 0 to 1. */
type Paint = readonly [...Rgb, number];

/** `#abc`, `#aabbcc` or `rgb(r g b / a%)`. */
function paint(colour: string): Paint {
  const rgb = /^rgb\((\d+) (\d+) (\d+) \/ (\d+)%\)$/.exec(colour);
  if (rgb) {
    const [, r, g, b, a] = rgb;
    return [Number(r), Number(g), Number(b), Number(a) / 100];
  }
  const hex = /^#([0-9a-f]{3}|[0-9a-f]{6})$/i.exec(colour)?.[1];
  if (!hex) throw new Error(`not a colour this test reads: ${colour}`);
  const full = hex.length === 3 ? [...hex].map((c) => c + c).join('') : hex;
  const [r = 0, g = 0, b = 0] = [0, 2, 4].map((i) => parseInt(full.slice(i, i + 2), 16));
  return [r, g, b, 1];
}

/** `front` painted over `back`, as an opaque hex colour. */
function over(front: Paint, back: string): string {
  const under = paint(back);
  const [r, g, b] = [0, 1, 2].map((i) =>
    Math.round((front[i] ?? 0) * front[3] + (under[i] ?? 0) * (1 - front[3]))
      .toString(16)
      .padStart(2, '0'),
  );
  return `#${r}${g}${b}`;
}

/** A histogram channel as it is painted: screened on the plot, at the opacity of its class. */
function channelOnPlot(colour: string, plot: string): string {
  const opacity = Number(/\.blue \{[^}]*opacity: ([\d.]+);/.exec(histogram)?.[1]);
  const top = paint(colour);
  const under = paint(plot);
  const screen = (i: number) => 255 - ((255 - (top[i] ?? 0)) * (255 - (under[i] ?? 0))) / 255;
  return over([screen(0), screen(1), screen(2), opacity], plot);
}

/** Film at its two ends: a mark over a picture has to show on both. */
const FILM = ['#ffffff', '#000000'];

/**
 * Marks and focus rings drawn over pictures, each a light tone with a dark one beside it: whatever
 * the film, one of the two has to stand out.
 */
const OVER_FILM: ReadonlyArray<readonly [string, string, string]> = [
  ['ring of the picture and of live view', '--canvas-text', '--mark-guide-edge'],
  ['ring of the pick cursor, pick box', '--mark-light', '--mark-guide-edge'],
  ['pick marker', '--mark-light', '--mark-handle-edge'],
  ['thirds grid', '--mark-thirds', '--mark-guide-edge'],
  ['frame boxes of the strip', '--mark-frame-line', '--mark-guide-edge'],
  ['active frame of the strip', '--mark-focus', '--mark-guide-edge'],
  ['live-view guide lines', '--mark-guide-line', '--mark-guide-edge'],
  ['zoom target', '--mark-focus', '--mark-area-edge'],
  ['ring of the frame lines', '--mark-focus', '--mark-frame-handle-edge'],
];

describe('contrast as painted', () => {
  const low = (checks: ReadonlyArray<readonly [string, string, string, number]>) =>
    checks.flatMap(([name, front, back, least]) => {
      const ratio = contrast(front, back);
      return ratio >= least ? [] : [`${name}: ${ratio.toFixed(2)} < ${least}`];
    });

  it.each(STYLES)('shows the histogram on its plot in %s', (style) => {
    const tokens = inForce(style);
    const plot = value(tokens, '--plot');
    expect(
      low([
        ['luma', over(paint(value(tokens, '--channel-luma')), plot), plot, 3],
        ...['r', 'g', 'b'].map(
          (channel) =>
            [channel, channelOnPlot(value(tokens, `--channel-${channel}`), plot), plot, 3] as const,
        ),
      ]),
    ).toEqual([]);
  });

  it.each(STYLES)('shows the slider track by its edge in %s', (style) => {
    expect(/\.track \{[^}]*border: 1px solid var\(--control-edge\);/.test(slider)).toBe(true);
    const tokens = inForce(style);
    const edge = value(tokens, '--control-edge');
    expect(
      low(
        ['--surface', '--surface-raised'].map(
          (face) => [face, edge, value(tokens, face), 3] as const,
        ),
      ),
    ).toEqual([]);
  });

  it.each(STYLES)('shows marks and focus rings over white and black film in %s', (style) => {
    const tokens = inForce(style);
    const lost = OVER_FILM.flatMap(([name, light, dark]) =>
      FILM.flatMap((film) => {
        const best = Math.max(
          ...[light, dark].map((tone) => contrast(over(paint(value(tokens, tone)), film), film)),
        );
        return best >= 3 ? [] : [`${name} on ${film}: ${best.toFixed(2)}`];
      }),
    );
    expect(lost).toEqual([]);
  });

  it.each(STYLES)('reads a message over white and black film in %s', (style) => {
    const tokens = inForce(style);
    expect(
      low(
        FILM.map(
          (film) =>
            [
              film,
              value(tokens, '--mark-badge-text'),
              over(paint(value(tokens, '--mark-badge')), film),
              4.5,
            ] as const,
        ),
      ),
    ).toEqual([]);
  });
});

describe('the style tokens', () => {
  it('give Classic dark to a page without the attribute', () => {
    const fallback = rules.find((r) => r.selectors.includes(":root[data-style='classic_dark']"));
    expect(fallback?.selectors).toContain(':root');
  });

  it('are the same names in every style', () => {
    const names = (style: string) => [...own(style).keys()].sort();
    for (const style of STYLES) expect(names(style)).toEqual(names('classic_dark'));
  });

  it('keep the surround of the picture and the marks on it out of the styles', () => {
    const shared = rules.filter(isShared).flatMap((r) => [...r.tokens.keys()]);
    for (const style of STYLES) {
      expect([...own(style).keys()].filter((name) => shared.includes(name))).toEqual([]);
      expect(value(inForce(style), '--canvas')).toBe('#575757');
    }
    expect(shared).toEqual(
      expect.arrayContaining(['--canvas-text', '--mark-shade', '--mark-thirds', '--channel-r']),
    );
  });

  it.each(STYLES)('use a light or dark colour scheme to match in %s', (style) => {
    expect(value(own(style), 'color-scheme')).toBe(style === 'classic_grey' ? 'light' : 'dark');
  });

  it.each(STYLES)('have enough contrast in %s', (style) => {
    const tokens = inForce(style);
    const low = PAIRS.flatMap(([front, back, least]) => {
      const ratio = contrast(value(tokens, front), value(tokens, back));
      return ratio >= least ? [] : [`${front} on ${back}: ${ratio.toFixed(2)} < ${least}`];
    });
    expect(low).toEqual([]);
  });
});
