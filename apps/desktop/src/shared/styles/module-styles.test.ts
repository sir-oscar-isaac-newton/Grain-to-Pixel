import { describe, expect, it } from 'vitest';
import slider from '../../../../../packages/ui/src/Slider.module.css?raw';
import tokens from './tokens.css?raw';

/** Every CSS module of the app and of packages/ui. */
const modules = import.meta.glob<string>(
  ['../../**/*.module.css', '../../../../../packages/ui/src/**/*.module.css'],
  { query: '?raw', import: 'default', eager: true },
);

/**
 * Custom properties that code sets on an element at runtime, or a stylesheet on an ancestor (with a
 * fallback where they are read).
 */
const RUNTIME = ['--swatch', '--track-gradient', '--picture-ratio', '--histogram-height'];

const NAMED_COLOURS = `aliceblue antiquewhite aqua aquamarine azure beige bisque black
  blanchedalmond blue blueviolet brown burlywood cadetblue chartreuse chocolate coral
  cornflowerblue cornsilk crimson cyan darkblue darkcyan darkgoldenrod darkgray darkgreen darkgrey
  darkkhaki darkmagenta darkolivegreen darkorange darkorchid darkred darksalmon darkseagreen
  darkslateblue darkslategray darkslategrey darkturquoise darkviolet deeppink deepskyblue dimgray
  dimgrey dodgerblue firebrick floralwhite forestgreen fuchsia gainsboro ghostwhite gold goldenrod
  gray green greenyellow grey honeydew hotpink indianred indigo ivory khaki lavender lavenderblush
  lawngreen lemonchiffon lightblue lightcoral lightcyan lightgoldenrodyellow lightgray lightgreen
  lightgrey lightpink lightsalmon lightseagreen lightskyblue lightslategray lightslategrey
  lightsteelblue lightyellow lime limegreen linen magenta maroon mediumaquamarine mediumblue
  mediumorchid mediumpurple mediumseagreen mediumslateblue mediumspringgreen mediumturquoise
  mediumvioletred midnightblue mintcream mistyrose moccasin navajowhite navy oldlace olive
  olivedrab orange orangered orchid palegoldenrod palegreen paleturquoise palevioletred papayawhip
  peachpuff peru pink plum powderblue purple rebeccapurple red rosybrown royalblue saddlebrown
  salmon sandybrown seagreen seashell sienna silver skyblue slateblue slategray slategrey snow
  springgreen steelblue tan teal thistle tomato turquoise violet wheat white whitesmoke yellow
  yellowgreen`.split(/\s+/);

const LITERAL = new RegExp(
  [
    '#[0-9a-f]{3,8}(?![-\\w])',
    '(?<![-\\w])(?:rgba?|hsla?|hwb|lab|lch|oklab|oklch|color)\\(',
    `(?<![-\\w.])(?:${NAMED_COLOURS.join('|')})(?![-\\w(])`,
  ].join('|'),
  'i',
);

const withoutComments = (css: string) => css.replace(/\/\*[\s\S]*?\*\//g, '');

/** The names a stylesheet declares. */
const declared = (css: string) =>
  [...withoutComments(css).matchAll(/(?<=[{;]\s*)(--[-\w]+)\s*:/g)].map(([, name = '']) => name);

/** What is wrong in one CSS module: literal colours and tokens that nothing defines. */
function faults(css: string): string[] {
  const known = new Set([...declared(tokens), ...declared(css), ...RUNTIME]);
  const code = withoutComments(css);
  const literals = [...code.matchAll(/(?<=[{;]\s*)([-\w]+)\s*:([^;{}]+)(?=[;}])/g)]
    .filter(([, , value = '']) => LITERAL.test(value.replace(/var\(\s*--[-\w]+|(["']).*?\1/g, '')))
    .map(([declaration]) => `literal colour: ${declaration.replace(/\s+/g, ' ')}`);
  const unknown = [...code.matchAll(/var\(\s*(--[-\w]+)/g)]
    .map(([, name = '']) => name)
    .filter((name) => !known.has(name))
    .map((name) => `undefined token: ${name}`);
  return [...literals, ...unknown];
}

describe('a slider track with a gradient', () => {
  it('has a thin edge inside the height of 8px, so the rows do not grow', () => {
    const track = /\.track\[data-gradient\] \{([^}]*)\}/.exec(slider)?.[1] ?? '';
    expect(track).toContain('box-sizing: border-box;');
    expect(track).toContain('height: 8px;');
    expect(track).toContain('border: 1px solid var(--control-edge);');
  });
});

describe('the CSS modules', () => {
  it('are all found', () => {
    expect(Object.keys(modules).length).toBeGreaterThanOrEqual(12);
    expect(Object.values(modules).every((css) => css.trim() !== '')).toBe(true);
  });

  it.each(Object.entries(modules))('%s takes its colours from the tokens', (_path, css) => {
    expect(faults(css)).toEqual([]);
  });

  it.each([
    'a { color: #fff; }',
    'a { background: rgb(0 0 0 / 60%) }',
    'a { fill: hsl(120 45% 50%); }',
    'a { border: 1px solid White; }',
    'a { border-color: var(--border, #8884); }',
    'a { color: var(--text, red); }',
    'a { border-radius: var(--radius); }',
    '@media (width < 1px) { a { color: black; } }',
  ])('would be refused: %s', (css) => {
    expect(faults(css)).not.toEqual([]);
  });

  it('may use tokens, their own properties and words that only look like colours', () => {
    const css = `/* #123 red */
      .red { --arrow: var(--text); color: var(--channel-r); white-space: nowrap; }
      .a:focus { background: transparent; width: var(--swatch); border-color: currentColor; }`;
    expect(faults(css)).toEqual([]);
  });
});
