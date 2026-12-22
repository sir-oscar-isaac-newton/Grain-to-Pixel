// The interface style (U-40): data-style on <html> picks one of the token sets in tokens.css.
import { settingsGet, settingsSet, type Style } from '../ipc';

/** The styles, in the order they are offered. */
export const STYLES: readonly Style[] = ['classic_dark', 'classic_grey', 'minilab'];
export const DEFAULT_STYLE: Style = 'classic_dark';
/** How long the first render waits for the saved style. */
export const STYLE_WAIT_MS = 500;

/** The style on screen. */
let shown: Style = DEFAULT_STYLE;
/** The last style known to be in the settings file. */
let saved: Style = DEFAULT_STYLE;
/** The number of choices made, and of those still being saved. */
let choices = 0;
let pending = 0;
/** Saves run one after another, so the file ends on the last choice. */
let queue: Promise<unknown> = Promise.resolve();

export function applyStyle(style: Style): void {
  shown = style;
  document.documentElement.dataset.style = style;
}

/**
 * Takes the style read from the settings, unless a choice is still being saved. Returns the style
 * on screen.
 */
export function adoptStyle(read: Style | undefined): Style {
  if (pending === 0) {
    saved = STYLES.find((s) => s === read) ?? DEFAULT_STYLE;
    applyStyle(saved);
  }
  return shown;
}

/**
 * Applies the saved style at start. Resolves when it is applied, or after `waitMs` with the default
 * style on screen; a later answer is applied unless a style was chosen meanwhile. Never rejects.
 */
export function applySavedStyle(waitMs = STYLE_WAIT_MS): Promise<void> {
  applyStyle(DEFAULT_STYLE);
  const before = choices;
  const read = Promise.resolve()
    .then(settingsGet)
    .then((settings) => {
      if (choices === before) adoptStyle(settings.style);
    })
    .catch(() => {
      // No answer: the default style stays.
    });
  const limit = new Promise<void>((resolve) => setTimeout(resolve, waitMs));
  return Promise.race([read, limit]);
}

/**
 * Applies `style` at once and saves it. If the last choice cannot be saved, the saved style comes
 * back and the promise rejects; the failure of an earlier choice is dropped.
 */
export function chooseStyle(style: Style): Promise<void> {
  const turn = (choices += 1);
  pending += 1;
  applyStyle(style);
  const result = queue
    .then(() => settingsSet({ style }))
    .then(
      () => {
        pending -= 1;
        saved = style;
      },
      (error: unknown) => {
        pending -= 1;
        if (turn !== choices) return;
        applyStyle(saved);
        throw error;
      },
    );
  queue = result.catch(() => undefined);
  return result;
}

/** The style on screen. */
export function shownStyle(): Style {
  return shown;
}

/** Forgets everything, for tests. */
export function resetStyle(): void {
  shown = DEFAULT_STYLE;
  saved = DEFAULT_STYLE;
  choices = 0;
  pending = 0;
  queue = Promise.resolve();
  delete document.documentElement.dataset.style;
}
