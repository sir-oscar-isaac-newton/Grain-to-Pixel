import { HeldButton, ProgressList } from '@gtp/ui';
import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { jobCancel } from '../../../../shared/ipc';
import { describeJob } from '../../../library/JobsPanel';
import { useLibraryStore } from '../../../library/library-store';
import styles from '../../import.module.css';
import { StepSection } from '../../capture/steps/StepSection';
import { formatFrameList } from '../frames';
import { useScan } from '../ScanProvider';
import { EjectFilm } from './EjectFilm';
import { FrameNotes } from './FrameNotes';

/**
 * Step "Scan": start the scan, follow its progress, cancel it, give the film back. Finish opens the
 * roll in the Library.
 */
export function ScanStep() {
  const { t, i18n } = useTranslation();
  const scan = useScan();
  const { ensureDevices, frames } = scan;
  const allJobs = useLibraryStore((s) => s.jobs);
  const dismissJob = useLibraryStore((s) => s.dismissJob);
  const jobs = allJobs.filter((j) => j.kind === 'scan');
  useEffect(() => {
    ensureDevices();
  }, [ensureDevices]);

  return (
    <StepSection id="import-scan" heading={t('import.steps.scan.heading')}>
      <p className={styles.muted}>{t('import.steps.scan.intro')}</p>
      <FrameNotes />
      <div className={styles.buttons}>
        <HeldButton
          disabled={
            scan.locked ||
            scan.starting ||
            scan.previewing ||
            scan.ejecting ||
            !scan.valid ||
            !scan.roll ||
            !scan.device
          }
          onClick={() => void scan.start()}
        >
          {scan.valid
            ? t('import.scanner.start', { count: frames.length })
            : t('import.scanner.startPlain')}
        </HeldButton>
        {scan.previewing && (
          <button type="button" onClick={scan.cancelPreview}>
            {t('import.scanner.previewCancel')}
          </button>
        )}
      </div>
      {scan.valid && (
        <p className={styles.muted}>
          {t('import.scanner.startList', { list: formatFrameList(frames) })}
        </p>
      )}
      {scan.previewing && <p className={styles.muted}>{t('import.scanner.previewing')}</p>}
      {scan.startError && <p role="alert">{scan.startError}</p>}
      <ProgressList
        items={jobs.map((job) => describeJob(job, t, i18n.language))}
        label={t('jobs.label')}
        cancelLabel={t('jobs.cancel')}
        dismissLabel={t('jobs.dismiss')}
        onCancel={(jobId) => void jobCancel(jobId)}
        onDismiss={dismissJob}
      />
      <EjectFilm />
    </StepSection>
  );
}
