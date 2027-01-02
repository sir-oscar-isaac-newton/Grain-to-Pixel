import { HeldButton } from '@gtp/ui';
import { useTranslation } from 'react-i18next';

interface ResetPanelButtonProps {
  /** The section's name, for the accessible name ("Reset Light to automatic"). */
  panel: string;
  disabled: boolean;
  onClick: () => void;
}

/** The button in a section's header that puts the section's settings back to the automatic ones. */
export function ResetPanelButton({ panel, disabled, onClick }: ResetPanelButtonProps) {
  const { t } = useTranslation();
  return (
    <HeldButton
      disabled={disabled}
      aria-label={t('develop.resetPanel.label', { panel })}
      onClick={onClick}
    >
      {t('develop.resetPanel.text')}
    </HeldButton>
  );
}
