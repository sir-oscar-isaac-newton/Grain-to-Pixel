import { describe, expect, it } from 'vitest';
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
