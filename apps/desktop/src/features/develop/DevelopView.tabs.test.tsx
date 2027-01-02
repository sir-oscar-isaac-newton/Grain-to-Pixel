// U-44: the editing controls in five tabs.
import { act, fireEvent, render, screen, waitFor, within } from '@testing-library/react';
import userEvent from '@testing-library/user-event';
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import { useUiStore } from '../../app/store';
import { expectNoA11yViolations, mockLayout } from '../../test-support';
import {
  ipc,
  libraryDetails,
  makeFrames,
  makeRecipe,
  makeRoll,
  resetFake,
  state,
} from '../library/fake-ipc';
import { resetLibraryStore, useLibraryStore } from '../library/library-store';
import { resetThumbnails } from '../library/thumbnails';
import { DevelopView } from './DevelopView';
import {
  MIXER_MODES,
  TONING_PRESETS,
  curvesOf,
  mixerOf,
  monoOf,
  splitToneOf,
  withColour,
  withDust,
  withMixerValue,
  withMono,
  withNoise,
  withSharpen,
  withSplitTone,
  withTone,
} from './recipe-parts';
import { SAVE_DELAY_MS } from './use-develop';

vi.mock('../../shared/ipc', async () => (await import('../library/fake-ipc')).ipc);

const F1 = 'summer-f00001';
const F2 = 'summer-f00002';

function openLibrary() {
  state.details = libraryDetails();
  state.rolls = [makeRoll({ id: 'summer', name: 'Summer' })];
  state.frames = makeFrames('summer', 5);
  useLibraryStore.setState({
    phase: 'ready',
    library: state.details,
    rolls: state.rolls,
    rollId: 'summer',
  });
  useUiStore.setState({ view: 'develop', developFrame: { id: F1, index: 0 } });
}

const tabs = () => screen.getAllByRole('tab');
const tab = (name: string | RegExp) =>
  screen.getByRole('tab', { name: typeof name === 'string' ? new RegExp(`^${name}`) : name });
const panel = () => screen.getByRole('tabpanel');
const button = (name: string) => screen.getByRole('button', { name });
const slider = (name: string) => screen.getByRole('slider', { name });
const frame = () => useUiStore.getState().developFrame?.id;

const canvas = () =>
  waitFor(() => {
    if (!document.querySelector('canvas[role="img"]')) throw new Error('no picture yet');
  });

async function openFrame() {
  const user = userEvent.setup();
  openLibrary();
  const view = render(<DevelopView />);
  await canvas();
  // The automatic recipe is in: resets and dots need it.
  await waitFor(() => expect(button('Reset all')).toBeEnabled());
  return { user, ...view };
}

/** The headings and controls of the open tab, in the order they are in the page. */
function contents(): string[] {
  const found = panel().querySelectorAll('h3, button, select, input, [role="slider"]');
  return [...found].map((element) => {
    if (element.tagName === 'H3') return `# ${element.textContent}`;
    const labelledBy = element.getAttribute('aria-labelledby');
    if (labelledBy) return document.getElementById(labelledBy)?.textContent ?? '';
    const label = element.closest('label');
    return element.getAttribute('aria-label') ?? (label ?? element).textContent ?? '';
  });
}

const reset = (section: string) => `Reset ${section} to automatic`;
const sectionNames = () =>
  within(panel())
    .getAllByRole('heading', { level: 3 })
    .map((h) => h.textContent);

const LEVELS = ['Black point', 'White point'].flatMap((point) =>
  ['red', 'green', 'blue'].map((channel) => `${point}, ${channel}`),
);
const CURVES = [
  '# Curves',
  reset('Curves'),
  'Master',
  'Red',
  'Green',
  'Blue',
  'Point 1 of 2',
  'Point 2 of 2',
  'Add point',
  'Remove point',
  'Reset curve',
  'Use the starting look’s curve',
];
const BANDS = ['Red', 'Orange', 'Yellow', 'Green', 'Aqua', 'Blue', 'Purple', 'Magenta'];
const TONING = ['Highlights hue', 'Highlights strength', 'Shadows hue', 'Shadows strength'];
const LIGHT = [
  '# Light',
  reset('Light'),
  'Exposure',
  'Contrast',
  'Highlights',
  'Shadows',
  'Whites',
  'Blacks',
];

const blackAndWhite = (tag = 'saved') =>
  makeRecipe(tag, { invert: { black: [0, 0, 0], white: [1, 1, 1], combine: [0.3, 0.5, 0.2] } });

/** A saved recipe that is the automatic one, so that no tab is marked. */
const asAutomatic = (over: Record<string, unknown> = {}) =>
  makeRecipe('saved', {
    invert: { black: [0.05, 0.06, 0.07], white: [0.95, 0.85, 0.75] },
    ...over,
  });

describe('Develop tabs', () => {
  let restoreLayout: () => void;

  beforeEach(() => {
    resetFake();
    resetLibraryStore();
    resetThumbnails();
    restoreLayout = mockLayout(900, 600);
    vi.spyOn(HTMLCanvasElement.prototype, 'getContext').mockImplementation(() => null);
  });
  afterEach(() => {
    restoreLayout();
    vi.restoreAllMocks();
  });

  describe('what is where', () => {
    it('has five tabs, opens on Basic, and ties each tab to its panel', async () => {
      await openFrame();
      expect(screen.getByRole('tablist')).toHaveAccessibleName('Editing controls');
      expect(tabs().map((t) => t.firstChild?.textContent)).toEqual([
        'Film',
        'Crop',
        'Basic',
        'Colour',
        'Detail',
      ]);
      expect(tab('Basic')).toHaveAttribute('aria-selected', 'true');
      expect(tabs().filter((t) => t.tabIndex === 0)).toEqual([tab('Basic')]);
      for (const one of tabs()) {
        const controlled = document.getElementById(one.getAttribute('aria-controls') ?? '');
        expect(controlled).toHaveAttribute('role', 'tabpanel');
        expect(controlled).toHaveAttribute('aria-labelledby', one.id);
        expect(controlled?.hidden).toBe(one !== tab('Basic'));
      }
      expect(panel()).toHaveAccessibleName(/^Basic/);
    });

    it('has Film base, Levels and Dust removal on Film', async () => {
      state.hasIr = true;
      const { user } = await openFrame();
      await user.click(tab('Film'));
      expect(contents()).toEqual([
        '# Film base',
        reset('Film base'),
        'Pick film base',
        'Use the roll’s base',
        'Use as the roll’s default',
        '# Levels',
        reset('Levels'),
        'Re-run auto levels',
        'Pick white point',
        'Pick black point',
        'Daylight correction',
        ...LEVELS,
        '# Dust removal',
        reset('Dust removal'),
        'Remove dust',
        'nkscan',
        'Simple fill',
      ]);
    });

    it('has no Dust removal for a frame without an infrared plane', async () => {
      const { user } = await openFrame();
      await user.click(tab('Film'));
      expect(sectionNames()).toEqual(['Film base', 'Levels']);
    });

    it('has Crop and Turn and straighten on Crop, with the sides only while cropping', async () => {
      const { user } = await openFrame();
      await user.click(tab('Crop'));
      const crop = [
        '# Crop',
        reset('Crop'),
        'Edit crop',
        'Use the detected frame',
        'Use the whole scan',
        'Use this crop as the roll’s frame size',
        expect.stringContaining('Aspect ratio'),
      ];
      const turn = [
        '# Turn and straighten',
        reset('Turn and straighten'),
        'Rotate left',
        'Rotate right',
        'Flip horizontally',
        'Flip vertically',
        'Straighten',
      ];
      expect(contents()).toEqual([...crop, ...turn]);
      await user.click(button('Edit crop'));
      expect(contents()).toEqual([
        ...crop,
        'Left side',
        'Top side',
        'Right side',
        'Bottom side',
        ...turn,
      ]);
    });

    it('has Light, Colour balance and Curves on Basic', async () => {
      await openFrame();
      expect(contents()).toEqual([
        ...LIGHT,
        '# Colour balance',
        'Pick grey',
        reset('Colour balance'),
        'Temperature',
        'Tint',
        'Cyan / red',
        'Magenta / green',
        'Yellow / blue',
        'Saturation',
        'Vibrance',
        ...CURVES,
      ]);
    });

    it('has the mixer, Split toning and Black and white on Colour', async () => {
      const { user } = await openFrame();
      await user.click(tab('Colour'));
      expect(contents()).toEqual([
        '# Colour mixer',
        reset('Colour mixer'),
        'Hue',
        'Saturation',
        'Lightness',
        ...BANDS,
        '# Split toning',
        reset('Split toning'),
        ...TONING,
        'Balance',
        '# Black and white',
        reset('Black and white'),
        'Black and white',
      ]);
    });

    it('has Noise reduction, Output sharpening and Effects on Detail', async () => {
      const { user } = await openFrame();
      await user.click(tab('Detail'));
      expect(contents()).toEqual([
        '# Noise reduction',
        reset('Noise reduction'),
        'Luminance',
        'Colour',
        '# Output sharpening',
        reset('Output sharpening'),
        'Amount',
        'Radius',
        '# Effects',
        reset('Effects'),
        'Dehaze',
        'Vignette',
        'Vignette midpoint',
      ]);
    });

    it('hides the mixer, saturation and vibrance while the conversion of a colour frame is on', async () => {
      const { user } = await openFrame();
      await user.click(tab('Colour'));
      await user.click(screen.getByRole('checkbox', { name: 'Black and white' }));
      expect(sectionNames()).toEqual(['Split toning', 'Black and white']);
      await user.click(tab('Basic'));
      expect(screen.queryByRole('slider', { name: 'Saturation' })).not.toBeInTheDocument();
      expect(screen.queryByRole('slider', { name: 'Vibrance' })).not.toBeInTheDocument();
    });

    it('shows Paper grade and a Toning tab for a black-and-white frame', async () => {
      state.recipes[F1] = blackAndWhite();
      const { user } = await openFrame();
      expect(contents()).toEqual([
        ...LIGHT,
        '# Paper grade',
        reset('Paper grade'),
        ...[0, 1, 2, 3, 4, 5].map((n) => `Grade ${n}`),
        ...CURVES,
      ]);
      expect(tab('Toning')).toBe(tabs()[3]);
      await user.click(tab('Toning'));
      expect(contents()).toEqual([
        '# Toning',
        reset('Toning'),
        'None',
        'Sepia',
        'Selenium',
        'Platinum',
        'Cyanotype',
        ...TONING,
        'Balance',
      ]);
      await user.click(tab('Detail'));
      expect(screen.queryByRole('slider', { name: 'Colour' })).not.toBeInTheDocument();
    });

    it('keeps the histogram, the status and the tabs out of the part that scrolls', async () => {
      await openFrame();
      const scroller = panel().parentElement as HTMLElement;
      expect(scroller.className).toContain('sideScroll');
      expect(scroller).not.toContainElement(screen.getByRole('tablist'));
      expect(scroller).not.toContainElement(
        screen.getByRole('img', { name: 'Histogram of the picture shown' }),
      );
    });

    it('goes to the top when the tab changes and stays put when another frame opens', async () => {
      const { user } = await openFrame();
      const scroller = panel().parentElement as HTMLElement;
      scroller.scrollTop = 120;
      fireEvent.scroll(scroller);
      let answer = () => {};
      ipc.developOpen.mockImplementationOnce(
        () =>
          new Promise((resolve) => {
            answer = () =>
              resolve({
                width: 5616,
                height: 3744,
                has_ir: false,
                recipe: makeRecipe('saved'),
                roll_base: null,
                roll_base_confidence: null,
                dust_fallback: null,
              });
          }),
      );
      await user.keyboard(']');
      expect(screen.queryByRole('slider', { name: 'Exposure' })).not.toBeInTheDocument();
      // The browser pulls an emptied scroller to its top, and reports it.
      scroller.scrollTop = 0;
      fireEvent.scroll(scroller);
      await act(async () => answer());
      expect(await screen.findByRole('slider', { name: 'Exposure' })).toBeInTheDocument();
      expect(scroller.scrollTop).toBe(120);
      await user.click(tab('Detail'));
      expect(scroller.scrollTop).toBe(0);
    });
  });

  describe('the open tab', () => {
    it('stays when another frame opens, and after a visit to the Library', async () => {
      const { user, unmount } = await openFrame();
      await user.click(tab('Detail'));
      await user.keyboard(']');
      await waitFor(() => expect(frame()).toBe(F2));
      expect(await screen.findByRole('slider', { name: 'Luminance' })).toBeInTheDocument();
      expect(tab('Detail')).toHaveAttribute('aria-selected', 'true');

      await user.click(button('Library'));
      unmount();
      useUiStore.setState({ view: 'develop', developFrame: { id: F1, index: 0 } });
      render(<DevelopView />);
      await canvas();
      expect(tab('Detail')).toHaveAttribute('aria-selected', 'true');
    });

    it('keeps the tabs, and the focus on one, while a frame is loading', async () => {
      const { user } = await openFrame();
      tab('Basic').focus();
      ipc.developOpen.mockImplementationOnce(() => new Promise(() => {}));
      await user.keyboard(']');
      expect(screen.queryByRole('slider', { name: 'Exposure' })).not.toBeInTheDocument();
      expect(tabs()).toHaveLength(5);
      expect(tab('Basic')).toHaveFocus();
    });

    it('keeps the mixer’s list and the curve’s channel over a change of tab', async () => {
      const { user } = await openFrame();
      await user.click(within(panel()).getByRole('button', { name: 'Green' }));
      await user.click(tab('Colour'));
      await user.click(button('Lightness'));
      await user.click(tab('Film'));
      await user.click(tab('Colour'));
      expect(button('Lightness')).toHaveAttribute('aria-pressed', 'true');
      await user.click(tab('Basic'));
      expect(within(panel()).getByRole('button', { name: 'Green' })).toHaveAttribute(
        'aria-pressed',
        'true',
      );
    });
  });

  describe('from the keyboard', () => {
    const selected = () => tabs().find((t) => t.getAttribute('aria-selected') === 'true');

    it('moves with Left and Right, round the ends, and with Home and End', async () => {
      const { user } = await openFrame();
      tab('Basic').focus();
      for (const [key, name] of [
        ['{ArrowRight}', 'Colour'],
        ['{ArrowRight}', 'Detail'],
        ['{ArrowRight}', 'Film'],
        ['{ArrowLeft}', 'Detail'],
        ['{Home}', 'Film'],
        ['{End}', 'Detail'],
        ['{ArrowLeft}', 'Colour'],
      ] as const) {
        await user.keyboard(key);
        expect(selected()).toBe(tab(name));
        expect(tab(name)).toHaveFocus();
        expect(panel()).toHaveAccessibleName(new RegExp(`^${name}`));
      }
    });

    it('is one stop in the Tab order, before the controls', async () => {
      const { user } = await openFrame();
      tab('Basic').focus();
      await user.tab();
      expect(button(reset('Light')).closest('[role="tabpanel"]')).toBe(panel());
      expect(panel()).toContainElement(document.activeElement as HTMLElement);
      await user.tab({ shift: true });
      expect(tab('Basic')).toHaveFocus();
    });

    it('does not let an arrow that moves the tabs act on the view as well', async () => {
      state.keys = { 'develop.nextFrame': 'ArrowRight', 'develop.previousFrame': 'Home' };
      const { user } = await openFrame();
      await waitFor(() => expect(ipc.settingsGet).toHaveBeenCalled());
      await act(async () => {});
      tab('Basic').focus();
      await user.keyboard('{ArrowRight}{Home}');
      expect(selected()).toBe(tab('Film'));
      expect(frame()).toBe(F1);
    });

    it.each(['Film', 'Crop', 'Basic', 'Colour', 'Detail'])(
      'leaves the shortcuts working with the focus on the %s tab',
      async (name) => {
        const { user } = await openFrame();
        await user.click(tab(name));
        expect(tab(name)).toHaveFocus();
        await user.keyboard('q');
        await waitFor(() => expect(button('Undo')).toBeEnabled());
        await user.keyboard('{Control>}z{/Control}');
        await waitFor(() => expect(button('Redo')).toBeEnabled());
        await user.keyboard('\\');
        expect(button('Before')).toHaveAttribute('aria-pressed', 'true');
        await user.keyboard(']');
        await waitFor(() => expect(frame()).toBe(F2));
        await user.keyboard('{Escape}');
        expect(useUiStore.getState().view).toBe('library');
      },
    );
  });

  describe('a change of tab', () => {
    it('ends the editing of the crop', async () => {
      const { user } = await openFrame();
      await user.click(tab('Crop'));
      await user.click(button('Edit crop'));
      await screen.findByRole('application', { name: /Crop area/ });
      // Opening the same tab again does nothing.
      await user.click(tab('Crop'));
      expect(button('Edit crop')).toHaveAttribute('aria-pressed', 'true');

      await user.click(tab('Basic'));
      expect(screen.queryByRole('application', { name: /Crop area/ })).not.toBeInTheDocument();
      await user.click(tab('Crop'));
      expect(button('Edit crop')).toHaveAttribute('aria-pressed', 'false');
    });

    it.each([
      ['Film', 'Pick film base'],
      ['Film', 'Pick white point'],
      ['Film', 'Pick black point'],
      ['Basic', 'Pick grey'],
    ])('ends the picking started on %s with %s', async (on, name) => {
      const { user } = await openFrame();
      await user.click(tab(on));
      await user.click(button(name));
      await screen.findByRole('application', { name: /^Point to pick/ });
      await user.click(tab('Detail'));
      expect(screen.queryByRole('application')).not.toBeInTheDocument();
      // The focus is not pulled back to a button that is out of sight.
      await act(async () => {});
      expect(tab('Detail')).toHaveFocus();
      await user.click(tab(on));
      expect(button(name)).toHaveAttribute('aria-pressed', 'false');
    });
  });

  describe('the dot', () => {
    const marked = () =>
      tabs()
        .filter((t) => t.querySelector('[data-changed]'))
        .map((t) => t.firstChild?.textContent);

    it('is on no tab of a frame at its automatic settings', async () => {
      state.recipes[F1] = asAutomatic({ geometry: makeRecipe('auto').geometry });
      await openFrame();
      expect(marked()).toEqual([]);
    });

    it('comes with a change, is part of the tab’s name, and goes with the reset', async () => {
      state.recipes[F1] = asAutomatic();
      const { user } = await openFrame();
      expect(tab('Basic')).toHaveAccessibleName('Basic');
      slider('Contrast').focus();
      await user.keyboard('{ArrowRight}');
      expect(marked()).toEqual(['Basic']);
      // The hidden words are a box of their own, so a space may come before the comma.
      expect(tab('Basic')).toHaveAccessibleName(/^Basic ?, changed$/);
      expect(tab('Basic').querySelector('[data-changed]')).toHaveAttribute('aria-hidden', 'true');
      await user.click(button(reset('Light')));
      expect(marked()).toEqual([]);
    });

    it.each([
      ['Film', 'Daylight correction'],
      ['Crop', 'Straighten'],
      ['Colour', 'Balance'],
      ['Detail', 'Dehaze'],
    ])('marks %s when %s is moved', async (name, control) => {
      state.recipes[F1] = asAutomatic();
      const { user } = await openFrame();
      await user.click(tab(name));
      slider(control).focus();
      await user.keyboard('{ArrowRight}');
      expect(marked()).toEqual([name]);
    });

    it('is on no tab while the automatic recipe is not known', async () => {
      state.noAnalysis.add(F1);
      openLibrary();
      render(<DevelopView />);
      await canvas();
      await waitFor(() => expect(ipc.developAnalyze).toHaveBeenCalled());
      expect(marked()).toEqual([]);
    });
  });

  describe('the section resets', () => {
    /** A saved recipe with every field of every block, as the backend sends it. */
    const complete = (over: Record<string, unknown>) => {
      let recipe = makeRecipe('saved', over);
      recipe = withTone(recipe, {});
      recipe = withColour(recipe, {});
      recipe = withSplitTone(recipe, splitToneOf(recipe));
      recipe = withMono(recipe, monoOf(recipe));
      recipe = withNoise(recipe, {});
      recipe = withSharpen(recipe, {});
      recipe = withDust(recipe, {});
      for (const mode of MIXER_MODES) {
        recipe = withMixerValue(recipe, mode, 7, mixerOf(recipe)[mode][7] ?? 0);
      }
      return { ...recipe, tone: { ...recipe.tone, curve: curvesOf(recipe) } } as typeof recipe;
    };
    /** A recipe with something changed in every section. */
    const edited = () =>
      complete({
        base: { source: 'roll', rgb: [1, 1, 1] },
        geometry: {
          crop: { x: 0.2, y: 0.2, w: 0.5, h: 0.5 },
          angle_deg: 3,
          rot90: 2,
          flip_h: false,
          flip_v: true,
        },
        tone: {
          exposure_ev: 1,
          contrast: 20,
          dehaze: 30,
          curve: {
            master: [
              [0, 0.1],
              [1, 1],
            ],
          },
        },
        color: {
          temperature: 40,
          mixer: { hue: [10, 0, 0, 0, 0, 0, 0, 0] },
          split_tone: TONING_PRESETS.sepia,
        },
        mono: { enabled: false, mix: [1, 0, 0] },
        noise: { luminance: 30, color: 40 },
        output: { space: 'srgb', sharpen: { amount: 80, radius_px: 2 } },
        dust: { enabled: true, cleaner: 'fill', threshold: 0.2, grow_px: 4 },
      });

    const last = () => ipc.developRender.mock.calls.at(-1)?.[1] as unknown as Parts;
    type Parts = Record<string, unknown>;
    /** The values at these paths, and everything else of the recipe. */
    const without = (recipe: Parts, paths: string[]) => {
      const copy = structuredClone(recipe);
      for (const path of paths) {
        const keys = path.split('.');
        const name = keys.pop() as string;
        let at: Parts = copy;
        for (const key of keys) at = (at[key] ?? {}) as Parts;
        Reflect.deleteProperty(at, name);
      }
      return copy;
    };

    it.each([
      [
        'basic',
        'Light',
        [
          'tone.exposure_ev',
          'tone.contrast',
          'tone.highlights',
          'tone.shadows',
          'tone.whites',
          'tone.blacks',
        ],
      ],
      [
        'basic',
        'Colour balance',
        [
          'color.temperature',
          'color.tint',
          'color.red_cyan',
          'color.green_magenta',
          'color.blue_yellow',
          'color.saturation',
          'color.vibrance',
        ],
      ],
      ['basic', 'Curves', ['tone.curve']],
      ['colour', 'Colour mixer', ['color.mixer']],
      ['colour', 'Split toning', ['color.split_tone']],
      ['colour', 'Black and white', ['mono']],
      ['detail', 'Noise reduction', ['noise']],
      ['detail', 'Effects', ['tone.dehaze', 'tone.vignette', 'tone.vignette_midpoint']],
      ['film', 'Dust removal', ['dust']],
      ['film', 'Levels', ['invert', 'base']],
      ['crop', 'Crop', ['geometry.crop']],
      [
        'crop',
        'Turn and straighten',
        ['geometry.angle_deg', 'geometry.rot90', 'geometry.flip_h', 'geometry.flip_v'],
      ],
    ])('on %s, %s changes only its own settings, as one undo step', async (on, section, paths) => {
      state.hasIr = true;
      state.recipes[F1] = edited();
      const { user } = await openFrame();
      await user.click(tab(new RegExp(`^${on}`, 'i')));
      const before = edited() as unknown as Parts;
      ipc.developRender.mockClear();
      await user.click(button(reset(section)));
      await waitFor(() => expect(ipc.developRender).toHaveBeenCalled());
      expect(without(last(), paths)).toEqual(without(before, paths));
      expect(last()).not.toEqual(before);
      await user.click(button('Undo'));
      await waitFor(() => expect(last()).toEqual(before));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('resets Output sharpening as one step, without asking for a picture', async () => {
      state.recipes[F1] = edited();
      const { user } = await openFrame();
      await user.click(tab('Detail'));
      ipc.developRender.mockClear();
      await user.click(button(reset('Output sharpening')));
      await waitFor(() => expect(ipc.recipeSave).toHaveBeenCalled(), {
        timeout: SAVE_DELAY_MS * 4,
      });
      expect(ipc.developRender).not.toHaveBeenCalled();
      expect(state.saved.at(-1)?.recipe).toMatchObject({
        noise: { luminance: 30 },
        tone: { dehaze: 30 },
      });
      await user.click(button('Undo'));
      expect(button('Undo')).toHaveAttribute('aria-disabled', 'true');
    });

    it('resets the Paper grade and the Toning of a black-and-white frame apart', async () => {
      state.recipes[F1] = withSplitTone(
        makeRecipe('saved', {
          invert: { black: [0, 0, 0], white: [1, 1, 1], combine: [0.3, 0.5, 0.2] },
          tone: { contrast: 50 },
        }),
        TONING_PRESETS.sepia,
      );
      const { user } = await openFrame();
      await user.click(button(reset('Paper grade')));
      expect(button('Grade 4')).toHaveAttribute('aria-pressed', 'false');
      await user.click(tab('Toning'));
      expect(button('Sepia')).toHaveAttribute('aria-pressed', 'true');
      await user.click(button(reset('Toning')));
      expect(button('None')).toHaveAttribute('aria-pressed', 'true');
    });
  });

  describe('the status line', () => {
    it('shows what is happening and "Saved" on one line that is always there', async () => {
      const { user } = await openFrame();
      const saved = () => screen.getByText('Saved');
      slider('Contrast').focus();
      await user.keyboard('{ArrowRight}');
      await screen.findByText('Saved', undefined, { timeout: SAVE_DELAY_MS * 4 });
      const line = saved().parentElement as HTMLElement;
      expect(line.className).toContain('statusLine');
      await user.click(button('Before'));
      expect(line).toContainElement(screen.getByText(/Showing the automatic conversion/));
    });
  });

  it.each(['Film', 'Crop', 'Basic', 'Colour', 'Detail'])(
    'has no accessibility violations on the %s tab',
    async (name) => {
      state.hasIr = true;
      const { user } = await openFrame();
      await user.click(tab(name));
      await expectNoA11yViolations(document.body);
    },
  );
});
