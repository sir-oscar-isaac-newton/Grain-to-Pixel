import { useHeld } from '@gtp/ui';

/** A setting's switch: it keeps focus while its own change is being saved. */
export function HeldSwitch({
  checked,
  saving,
  onChange,
}: {
  checked: boolean;
  saving: boolean;
  onChange: (on: boolean) => void;
}) {
  const held = useHeld(saving);
  return (
    <input
      type="checkbox"
      role="switch"
      checked={checked}
      disabled={held.disabled}
      aria-disabled={held.ariaDisabled}
      onFocus={held.onFocus}
      onBlur={held.onBlur}
      onChange={(e) => {
        if (!held.blocked) onChange(e.target.checked);
      }}
    />
  );
}
