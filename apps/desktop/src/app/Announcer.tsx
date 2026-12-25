import { useEffect } from 'react';
import { useTranslation } from 'react-i18next';
import { describeJob } from '../features/library/JobsPanel';
import { useLibraryStore, type JobState } from '../features/library/library-store';
import { announce, isClaimed, useAnnouncements } from '../shared/announce/announce';
import styles from '../shared/styles/a11y.module.css';

/**
 * Tells when a job starts, ends, fails or is cancelled, whichever view is open. Never how far it
 * got: that is what its progress bar is for.
 */
function useJobAnnouncements() {
  const { t, i18n } = useTranslation();

  useEffect(() => {
    const seen = new Map<string, JobState>(
      useLibraryStore.getState().jobs.map((job) => [job.id, job.state]),
    );
    return useLibraryStore.subscribe(({ jobs }) => {
      for (const job of jobs) {
        if (seen.get(job.id) === job.state) continue;
        seen.set(job.id, job.state);
        if (job.state !== 'running' && isClaimed(job.id)) continue;
        const { label, stateLabel: state, detail } = describeJob(job, t, i18n.language);
        announce(
          detail
            ? t('announce.jobDetail', { label, state, detail })
            : t('announce.job', { label, state }),
          job.state === 'error',
        );
      }
    });
  }, [t, i18n.language]);
}

/**
 * The app's two live regions, always there so that what is added to them is read: one that waits
 * its turn and one that interrupts. (They carry `aria-live` and no role, which also keeps them
 * heard while a dialog is open.)
 */
export function Announcer() {
  const messages = useAnnouncements((s) => s.messages);
  useJobAnnouncements();

  return (
    <>
      {([false, true] as const).map((urgent) => (
        <div
          key={String(urgent)}
          aria-live={urgent ? 'assertive' : 'polite'}
          className={styles.visuallyHidden}
        >
          {messages
            .filter((message) => message.urgent === urgent)
            .map((message) => (
              <p key={message.id}>{message.text}</p>
            ))}
        </div>
      ))}
    </>
  );
}
