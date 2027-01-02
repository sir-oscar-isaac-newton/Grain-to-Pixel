// Q-04: the rules that give focus rings, marks over film, contrast themes and larger text what they
// need. jsdom draws nothing, so what can be checked is that the rules are there.
import { describe, expect, it } from 'vitest';
import develop from '../../features/develop/develop.module.css?raw';
import imports from '../../features/import/import.module.css?raw';
import library from '../../features/library/library.module.css?raw';
import capabilities from '../../../src-tauri/capabilities/default.json?raw';
import e2eConfig from '../../../src-tauri/tauri.e2e.conf.json?raw';
import config from '../../../src-tauri/tauri.conf.json?raw';
import base from './base.css?raw';
import forced from './forced-colors.css?raw';

/** The declarations of every rule with exactly this selector list, as one text on one line. */
function rule(css: string, selector: string): string {
  const flat = (text: string) => text.replace(/\s+/g, ' ').trim();
  const found = [...css.replace(/\/\*[\s\S]*?\*\//g, '').matchAll(/([^{}]+)\{([^{}]*)\}/g)]
    .filter(([, selectors = '']) => flat(selectors) === selector)
    .map(([, , body = '']) => flat(body));
  if (found.length === 0) throw new Error(`no rule ${selector}`);
  return found.join(' ');
}

describe('marks and focus rings over film have a dark edge', () => {
  it.each([
    ['the picture', develop, '.stage:focus-visible::after', '--mark-guide-edge'],
    ['the pick cursor', develop, '.pickCursor:focus-visible', '--mark-guide-edge'],
    ['the pick box', develop, '.pickBox', '--mark-guide-edge'],
    ['the thirds grid', develop, '.guide', '--mark-guide-edge'],
    ['the frame boxes on the strip', imports, '.frameBox', '--mark-guide-edge'],
    [
      'the active frame on the strip',
      imports,
      '.stripBoxes:focus-visible .frameBox[data-active]',
      '--mark-guide-edge',
    ],
    ['the outline of the enlarged frame', imports, '.cropFrame', '--mark-guide-edge'],
    ['live-view picking', imports, '.captureLivePick:focus-visible', '--mark-guide-edge'],
    ['the calibration area', imports, '.captureLiveAreaKeys:focus-visible', '--mark-guide-edge'],
    ['the zoom target', imports, '.captureLiveMarker', '--mark-area-edge'],
    [
      'the frame lines',
      imports,
      '.captureLiveFrameLinesAdjust:focus-visible',
      '--mark-frame-handle-edge',
    ],
  ])('%s', (_name, css, selector, edge) => {
    expect(rule(css, selector)).toContain(`var(${edge})`);
  });

  it('a message over a picture has its own ground, no larger than its text', () => {
    const message = rule(develop, '.stage > canvas ~ .message');
    expect(message).toContain('background: var(--mark-badge);');
    expect(message).toContain('color: var(--mark-badge-text);');
    expect(message).toContain('width: fit-content; height: fit-content;');
  });
});

describe('a focus ring at the edge of a scroller is not cut off', () => {
  it.each([
    ['the roll list', library, '.sidebar'],
    ['the Develop side panel', develop, '.side'],
    ['the controls of the open Develop tab', develop, '.sideScroll'],
    ['the Import steps', imports, '.view'],
    ['the chips of the selected frames', library, '.selectionTags ul'],
  ])('%s leaves room', (_name, css, selector) => {
    expect(rule(css, selector)).toContain('padding: 4px;');
  });

  it('the frame grid leaves room for the ring of its outer cells', () => {
    expect(rule(library, '.grid')).toContain('width: calc(100% - 6px); margin: 3px;');
  });
});

describe('the Develop tabs', () => {
  it('a closed panel is not drawn, whatever its class says', () => {
    expect(rule(develop, '.tabPanel[hidden]')).toBe('display: none;');
  });

  it('the dot of a changed tab is a border, which contrast themes keep', () => {
    expect(rule(develop, '.tabDot')).toContain('border: 3px solid;');
  });
});

describe('controls and text', () => {
  it('controls follow a larger text size', () => {
    expect(rule(base, ':where(button, input, select, textarea)')).toContain('font-size: 0.833rem;');
  });

  it('a switch that is on has a strong edge', () => {
    expect(rule(base, ":where(button[aria-pressed='true'])")).toContain(
      'border-color: var(--text);',
    );
  });

  it('placeholders have the muted text colour, not a fainter one', () => {
    expect(rule(base, '::placeholder')).toBe('color: var(--text-muted); opacity: 1;');
  });
});

describe('the app zoom (Ctrl or Cmd with +, - and 0)', () => {
  it.each([
    ['the app', config],
    ['the end-to-end build, whose window replaces it', e2eConfig],
  ])('is on in %s', (_name, json) => {
    expect(json).toContain('"zoomHotkeysEnabled": true');
  });

  it('may set the zoom, which the keys do on macOS', () => {
    expect(capabilities).toContain('"core:webview:allow-set-webview-zoom"');
  });
});

describe('contrast themes (forced colours)', () => {
  it('are handled in one media query', () => {
    expect(forced).toContain('@media (forced-colors: active)');
  });

  it.each([
    "[role='grid'] [role='gridcell'][aria-selected='true']",
    "[role='listbox'] [role='option'][aria-selected='true']",
  ])('mark a selected frame with a thick edge: %s', (selector) => {
    expect(rule(forced, selector)).toContain('border: 3px solid Highlight;');
  });

  it('fill the chosen roll and a switch that is on', () => {
    const on = rule(forced, ":root button[aria-current='true'], :root button[aria-pressed='true']");
    expect(on).toContain('background: Highlight;');
    expect(on).toContain('color: HighlightText;');
    expect(on).toContain('forced-color-adjust: none;');
  });

  it('fill the open tab of Develop', () => {
    const open = rule(forced, ":root [role='tab'][aria-selected='true']");
    expect(open).toContain('background: Highlight;');
    expect(open).toContain('color: HighlightText;');
    expect(open).toContain('forced-color-adjust: none;');
  });

  it('give a select its own arrow back and keep the colours of the drawn marks', () => {
    expect(rule(forced, 'select:not([multiple])')).toContain('appearance: auto;');
    expect(rule(forced, '[data-keep-colours], [data-gradient]')).toBe('forced-color-adjust: none;');
  });

  it('give the edge of a gradient track the text colour, and leave the thumb its look', () => {
    expect(rule(forced, ":root [data-gradient]:not([role='slider'])")).toBe(
      'border-color: CanvasText;',
    );
  });
});
