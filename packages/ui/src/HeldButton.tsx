import {
  forwardRef,
  useState,
  type ButtonHTMLAttributes,
  type FocusEvent,
  type MouseEvent,
} from 'react';

/**
 * A control that turns unavailable while it has focus would drop focus to the page. So it is only
 * marked `aria-disabled` then (the caller must ignore its events while `blocked`), and is natively
 * disabled, and skipped by Tab, when it does not have focus.
 */
export function useHeld(unavailable: boolean) {
  const [focused, setFocused] = useState(false);
  return {
    blocked: unavailable,
    disabled: unavailable && !focused,
    ariaDisabled: unavailable && focused ? true : undefined,
    onFocus: () => setFocused(true),
    onBlur: (event: FocusEvent) => {
      // Leaving the window blurs the control too, but it still has the page's focus.
      if (document.activeElement !== event.currentTarget) setFocused(false);
    },
  };
}

/** A button that keeps focus when it turns unavailable (see `useHeld`). */
export const HeldButton = forwardRef<HTMLButtonElement, ButtonHTMLAttributes<HTMLButtonElement>>(
  function HeldButton({ disabled = false, onClick, onFocus, onBlur, ...props }, ref) {
    const held = useHeld(disabled);
    return (
      <button
        type="button"
        {...props}
        ref={ref}
        disabled={held.disabled}
        aria-disabled={held.ariaDisabled}
        onClick={held.blocked ? (event: MouseEvent) => event.preventDefault() : onClick}
        onFocus={(event) => {
          held.onFocus();
          onFocus?.(event);
        }}
        onBlur={(event) => {
          held.onBlur(event);
          onBlur?.(event);
        }}
      />
    );
  },
);
