import { HeldButton } from '@gtp/ui';
import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import { StepSection } from '../../capture/steps/StepSection';
import { useScan } from '../ScanProvider';
import { FrameChoice } from './FrameChoice';
import { FrameEditor } from './FrameEditor';
import { FrameNotes } from './FrameNotes';

/** Step "Frames": which frames to scan and, after a roll preview, where they lie. */
export function FramesStep() {
  const { t } = useTranslation();
  const scan = useScan();
  const { ensureDevices, preview } = scan;
  useEffect(() => {
    ensureDevices();
  }, [ensureDevices]);

  return (
    <StepSection id="import-frames" heading={t('import.steps.frames.heading')}>
      <p className={styles.muted}>{t('import.steps.frames.intro')}</p>
      <FrameNotes />
      <FrameChoice />

      <div className={styles.buttons}>
        <HeldButton
          disabled={scan.locked || scan.previewing || scan.ejecting || !scan.device}
          onClick={() => void scan.previewRoll()}
        >
          {scan.previewing ? t('import.scanner.previewing') : t('import.scanner.preview')}
        </HeldButton>
        {scan.previewing && (
          <button type="button" onClick={scan.cancelPreview}>
            {t('import.scanner.previewCancel')}
          </button>
        )}
      </div>

      {scan.previewError && <p role="alert">{scan.previewError}</p>}

      {preview ? (
        <FrameEditor preview={preview} />
      ) : (
        <p className={styles.muted}>{t('import.scanner.previewHint')}</p>
      )}
    </StepSection>
  );
}
