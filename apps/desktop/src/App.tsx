import { useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import styles from './App.module.css';
import { Announcer } from './app/Announcer';
import { useUiStore, type View } from './app/store';
import { DevelopView } from './features/develop/DevelopView';
import { ImportView } from './features/import/ImportView';
import { LibraryView } from './features/library/LibraryView';
import { SettingsView } from './features/settings/SettingsView';
import { UpdateNotice } from './features/update/UpdateNotice';
import { Status } from './shared/announce/Status';
import { useKeepFocus } from './shared/focus/focus';
import { crashNotesTake, libraryInfo } from './shared/ipc';

const VIEWS: readonly View[] = ['library', 'develop', 'import', 'settings'];

export function App() {
  const { t } = useTranslation();
  const view = useUiStore((s) => s.view);
  const setView = useUiStore((s) => s.setView);
  const [version, setVersion] = useState<string | null>(null);
  const [crashed, setCrashed] = useState(false);
  useKeepFocus();

  useEffect(() => {
    let alive = true;
    crashNotesTake()
      .then((notes) => {
        if (alive) setCrashed(notes.length > 0);
      })
      .catch(() => {
        // No backend (tests, plain browser): nothing to report.
      });
    return () => {
      alive = false;
    };
  }, []);

  useEffect(() => {
    let alive = true;
    libraryInfo()
      .then((info) => {
        if (alive) setVersion(info.app_version);
      })
      .catch(() => {
        // Outside the Tauri shell (tests, plain browser) there is no backend.
        if (alive) setVersion(null);
      });
    return () => {
      alive = false;
    };
  }, []);

  return (
    <div className={styles.shell}>
      <header className={styles.header}>
        <h1 className={styles.title}>{t('app.title')}</h1>
        <nav aria-label={t('nav.label')} className={styles.nav}>
          {VIEWS.map((v) => (
            <button
              key={v}
              type="button"
              className={styles.tab}
              aria-current={view === v ? 'page' : undefined}
              onClick={() => setView(v)}
            >
              {t(`nav.${v}`)}
            </button>
          ))}
        </nav>
      </header>
      <main className={styles.main}>
        {crashed && (
          <div className={styles.notice}>
            <Status as="span">{t('crash.notice')}</Status>
            <button type="button" onClick={() => setCrashed(false)}>
              {t('crash.dismiss')}
            </button>
          </div>
        )}
        <UpdateNotice />
        {view === 'library' && <LibraryView />}
        {view === 'develop' && <DevelopView />}
        {view === 'import' && <ImportView />}
        {view === 'settings' && <SettingsView />}
      </main>
      <Announcer />
      <footer className={styles.footer}>
        {t('footer.version', { version: version ?? t('footer.unknown') })}
      </footer>
    </div>
  );
}
