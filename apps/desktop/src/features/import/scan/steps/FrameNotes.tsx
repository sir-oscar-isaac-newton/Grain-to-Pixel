import { useTranslation } from 'react-i18next';
import { useScan } from '../ScanProvider';

/** What the Frames and Scan steps say about the choice: nothing left, or a preview that was lost. */
export function FrameNotes() {
  const { t } = useTranslation();
  const scan = useScan();
  return (
    <>
      {scan.nothingLeft && scan.frames.length === 0 && <p>{t('import.scanner.allScanned')}</p>}
      {scan.previewNeeded && !scan.previewing && <p>{t('import.scanner.previewNeeded')}</p>}
    </>
  );
}
