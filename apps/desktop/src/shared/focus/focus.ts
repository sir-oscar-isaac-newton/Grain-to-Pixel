import { useCallback, useEffect, useRef } from 'react';

const FOCUSABLE = 'a[href], button, input, select, textarea, summary, [tabindex]';
const DIALOG = '[role="dialog"], [role="alertdialog"]';

/** True when focus can be put on this element now. */
function usable(element: Element | null | undefined): element is HTMLElement {
  return (
    element instanceof HTMLElement &&
    element.isConnected &&
    element !== document.body &&
    !element.matches(':disabled')
  );
}

/** What Tab reaches inside `root`, in order. */
function tabbables(root: Element): HTMLElement[] {
  return [...root.querySelectorAll(FOCUSABLE)]
    .filter(usable)
    .filter((element) => element.getAttribute('tabindex') !== '-1');
}

/** The heading of the view on screen: where focus goes when there is nowhere better. */
function viewHeading(): HTMLElement | null {
  return document.querySelector<HTMLElement>('[data-view-heading]');
}

/**
 * For a dialog without a Radix trigger: gives its `onCloseAutoFocus`, which puts focus back on
 * what had it when the dialog opened. When that is gone or disabled by then, `fallback` is used,
 * and the view's heading after it.
 */
export function useReturnFocus(open: boolean, fallback?: () => HTMLElement | null) {
  const opener = useRef<Element | null>(null);
  const wasOpen = useRef(false);
  if (open && !wasOpen.current) opener.current = document.activeElement;
  wasOpen.current = open;
  const fallbackRef = useRef(fallback);
  fallbackRef.current = fallback;

  return useCallback((event: Event) => {
    event.preventDefault();
    const target = [opener.current, fallbackRef.current?.()].find(usable) ?? viewHeading();
    target?.focus();
  }, []);
}

/**
 * Keeps focus from being lost when the focused control removes itself (a dismissed line, a closed
 * inline form, another view): it goes to the control now in its place, in the nearest part of the
 * page that is still there, or else to the view's heading. A closing dialog is left alone (see
 * `useReturnFocus`).
 */
export function useKeepFocus() {
  useEffect(() => {
    let last: Element | null = null;
    // The focused element's surroundings, inner first, and its place among their controls.
    let trail: { node: Element; index: number }[] = [];

    const remember = (target: Element) => {
      last = target;
      trail = [];
      for (let node = target.parentElement; node && node !== document.body;) {
        trail.push({ node, index: tabbables(node).indexOf(target as HTMLElement) });
        if (node.matches(`main, ${DIALOG}`)) break;
        node = node.parentElement;
      }
    };

    const onFocusIn = (event: FocusEvent) => {
      if (event.target instanceof Element) remember(event.target);
    };
    // Focus that leaves an element which stays was moved on purpose: there is nothing to keep.
    const onFocusOut = (event: FocusEvent) => {
      const target = event.target;
      queueMicrotask(() => {
        if (target === last && last?.isConnected && document.activeElement !== target) last = null;
      });
    };

    const rescue = () => {
      if (!last || last.isConnected) return;
      const active = document.activeElement;
      // (A dialog's own focus trap may have taken focus to the dialog itself.)
      if (active && active !== document.body && !active.matches(DIALOG)) return;
      last = null;
      if (trail.some(({ node }) => node.matches(DIALOG) && !node.isConnected)) return;
      for (const { node, index } of trail) {
        if (!node.isConnected) continue;
        if (node.matches('main')) break;
        const controls = tabbables(node);
        const next = controls[Math.min(Math.max(index, 0), controls.length - 1)];
        if (next) {
          next.focus({ preventScroll: true });
          return;
        }
      }
      viewHeading()?.focus({ preventScroll: true });
    };

    const observer = new MutationObserver(rescue);
    observer.observe(document.body, { childList: true, subtree: true });
    document.addEventListener('focusin', onFocusIn);
    document.addEventListener('focusout', onFocusOut);
    return () => {
      observer.disconnect();
      document.removeEventListener('focusin', onFocusIn);
      document.removeEventListener('focusout', onFocusOut);
    };
  }, []);
}
