import { HeldButton } from '@gtp/ui';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import { useScan } from '../ScanProvider';

/** The Eject film button of the Scanner and Scan steps, and how the last eject ended. */
export function EjectFilm() {
  const { t } = useTranslation();
  const scan = useScan();
  return (
    <>
      <div className={styles.buttons}>
        <HeldButton
          disabled={
            !scan.device || scan.scanning || scan.starting || scan.previewing || scan.ejecting
          }
          onClick={() => void scan.eject()}
        >
          {scan.ejecting ? t('import.scanner.ejecting') : t('import.scanner.eject')}
        </HeldButton>
      </div>
      {/* The provider has it announced, so no live region here: it would be heard twice */}
      {scan.ejected && <p>{t('import.scanner.ejected')}</p>}
      {scan.ejectError && <p>{scan.ejectError}</p>}
    </>
  );
}
