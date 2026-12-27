import { HeldButton } from '@gtp/ui';
import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import { StepSection } from '../../capture/steps/StepSection';
import { useScan } from '../ScanProvider';
import { EjectFilm } from './EjectFilm';

/** Step "Scanner": find the scanner, or say why there is none, and give the film back. */
export function ScannerStep() {
  const { t } = useTranslation();
  const scan = useScan();
  const { ensureDevices, devices, device, deviceError } = scan;
  useEffect(() => {
    ensureDevices();
  }, [ensureDevices]);

  return (
    <StepSection id="import-scanner" heading={t('import.steps.scanner.heading')}>
      <p className={styles.muted}>{t('import.steps.scanner.intro')}</p>
      {devices === null ? (
        <p role="status">{t('import.scanner.looking')}</p>
      ) : device ? (
        <p>
          {t('import.scanner.device', { name: device.name })}{' '}
          <HeldButton disabled={scan.scanning || scan.ejecting} onClick={scan.refreshDevices}>
            {t('import.scanner.refresh')}
          </HeldButton>
        </p>
      ) : (
        <div>
          <p role="alert">{deviceError ?? t('import.scanner.none')}</p>
          <p className={styles.muted}>{t('import.scanner.driverHint')}</p>
          <HeldButton disabled={scan.ejecting} onClick={scan.refreshDevices}>
            {t('import.scanner.refresh')}
          </HeldButton>
        </div>
      )}
      <EjectFilm />
    </StepSection>
  );
}
