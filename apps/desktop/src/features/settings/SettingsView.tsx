import { HeldButton } from '@gtp/ui';
import { useCallback, useEffect, useState } from 'react';
import { useTranslation } from 'react-i18next';
import { useUiStore } from '../../app/store';
import { formatBytes } from '../../shared/format';
import {
  libraryInfo,
  settingsDefaults,
  settingsGet,
  settingsSet,
  type LibraryDetails,
  type Look,
  type Style,
} from '../../shared/ipc';
import { adoptStyle, chooseStyle, shownStyle } from '../../shared/styles/style';
import { messageOf, useLibraryStore } from '../library/library-store';
import { useLibraryEvents } from '../library/use-library-events';
import { AboutSection } from './AboutSection';
import { AppearanceSection } from './AppearanceSection';
import { DiagnosticsSection } from './DiagnosticsSection';
import { FLAG_NAMES, flagsOf, type FlagName, type FlagValues } from './flags';
import { HeldSwitch } from './HeldSwitch';
import { KeyboardSettings } from './KeyboardSettings';
import { StartingLookSection } from './StartingLookSection';
import { UpdatesSection } from './UpdatesSection';
import { VerifySection } from './VerifySection';
import styles from './settings.module.css';

/**
 * Settings: where the library is and how much room is left, and the runtime feature flags with
 * their defaults. A flag is saved the moment it is switched; if saving fails it switches back.
 */
export function SettingsView() {
  const { t, i18n } = useTranslation();
  const setView = useUiStore((s) => s.setView);
  const opened = useLibraryStore((s) => s.library);
  // The check started here reports through the job events.
  useLibraryEvents(true);

  const [library, setLibrary] = useState<LibraryDetails | null>(opened);
  const [flags, setFlags] = useState<FlagValues | null>(null);
  const [defaults, setDefaults] = useState<FlagValues | null>(null);
  const [keys, setKeys] = useState<Record<string, string>>({});
  const [singleKeys, setSingleKeys] = useState(true);
  const [savingSingleKeys, setSavingSingleKeys] = useState(false);
  const [style, setStyle] = useState<Style>(shownStyle);
  const [styleError, setStyleError] = useState<string | null>(null);
  const [look, setLook] = useState<Look>('neutral');
  const [savingLook, setSavingLook] = useState(false);
  const [savingKeys, setSavingKeys] = useState(false);
  const [saving, setSaving] = useState<ReadonlySet<FlagName>>(new Set());
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    let alive = true;
    Promise.all([settingsGet(), settingsDefaults()]).then(
      ([current, initial]) => {
        if (!alive) return;
        setFlags(flagsOf(current));
        setDefaults(flagsOf(initial));
        setKeys(current.keys ?? {});
        setSingleKeys(current.single_key_shortcuts ?? true);
        setStyle(adoptStyle(current.style));
        setLook(current.starting_look ?? 'neutral');
      },
      (e: unknown) => {
        if (alive) setError(t('settings.loadFailed', { message: messageOf(e) }));
      },
    );
    // The free space changes while the app is open: ask again rather than show the figure from
    // when the library was opened.
    libraryInfo().then(
      (info) => {
        if (alive && info.library) setLibrary(info.library);
      },
      () => {
        // The figure from when the library was opened stays.
      },
    );
    return () => {
      alive = false;
    };
  }, [t]);

  /** Reads the library again (a check just finished, so "last verified" changed). */
  const refreshLibrary = useCallback(() => {
    libraryInfo().then(
      (info) => {
        if (info.library) setLibrary(info.library);
      },
      () => {
        // The figures stay as they were.
      },
    );
  }, []);

  const save = async (patch: Partial<FlagValues>) => {
    const names = Object.keys(patch) as FlagName[];
    const before = flags;
    setError(null);
    setSaving((s) => new Set([...s, ...names]));
    setFlags((s) => (s ? { ...s, ...patch } : s));
    try {
      setFlags(flagsOf(await settingsSet({ flags: patch })));
    } catch (e) {
      setFlags(before);
      setError(t('settings.saveFailed', { message: messageOf(e) }));
    } finally {
      setSaving((s) => new Set([...s].filter((n) => !names.includes(n))));
    }
  };

  /** Stores the keys the user changed (all of them: the app replaces the whole map). */
  const saveKeys = async (next: Record<string, string>) => {
    setError(null);
    setSavingKeys(true);
    try {
      const saved = await settingsSet({ keys: next });
      setKeys(saved.keys ?? {});
    } catch (e) {
      setError(t('settings.saveFailed', { message: messageOf(e) }));
    } finally {
      setSavingKeys(false);
    }
  };

  /** Saves the single-key switch the moment it is used; if saving fails it switches back. */
  const saveSingleKeys = async (on: boolean) => {
    setError(null);
    setSavingSingleKeys(true);
    setSingleKeys(on);
    try {
      setSingleKeys((await settingsSet({ single_key_shortcuts: on })).single_key_shortcuts ?? on);
    } catch (e) {
      setSingleKeys(!on);
      setError(t('settings.saveFailed', { message: messageOf(e) }));
    } finally {
      setSavingSingleKeys(false);
    }
  };

  /** Shows the style at once and saves it; if saving fails the saved one comes back. */
  const saveStyle = async (next: Style) => {
    setStyleError(null);
    setStyle(next);
    try {
      await chooseStyle(next);
    } catch (e) {
      setStyle(shownStyle());
      setStyleError(t('settings.appearance.saveFailed', { message: messageOf(e) }));
    }
  };

  /** Saves the Starting look the moment it is chosen; if saving fails it switches back. */
  const saveLook = async (next: Look) => {
    const before = look;
    setError(null);
    setSavingLook(true);
    setLook(next);
    try {
      setLook((await settingsSet({ starting_look: next })).starting_look ?? next);
    } catch (e) {
      setLook(before);
      setError(t('settings.look.saveFailed', { message: messageOf(e) }));
    } finally {
      setSavingLook(false);
    }
  };

  const differing: FlagName[] =
    flags && defaults ? FLAG_NAMES.filter((name) => flags[name] !== defaults[name]) : [];

  return (
    <section aria-labelledby="settings-title" className={styles.view}>
      <h2 id="settings-title" className={styles.title} tabIndex={-1} data-view-heading>
        {t('settings.title')}
      </h2>

      <section aria-labelledby="settings-library" className={styles.section}>
        <h3 id="settings-library" className={styles.heading}>
          {t('settings.library.heading')}
        </h3>
        {library ? (
          <>
            <dl className={styles.facts}>
              <dt>{t('settings.library.name')}</dt>
              <dd>{library.name}</dd>
              <dt>{t('settings.library.folder')}</dt>
              <dd>{library.path}</dd>
              <dt>{t('settings.library.free')}</dt>
              <dd>
                {typeof library.free_bytes === 'number'
                  ? formatBytes(library.free_bytes, i18n.language)
                  : t('settings.library.freeUnknown')}
              </dd>
              <dt>{t('settings.library.verified')}</dt>
              <dd>
                {library.last_verify_at
                  ? t('settings.library.verifiedAt', {
                      when: new Intl.DateTimeFormat(i18n.language, {
                        dateStyle: 'medium',
                        timeStyle: 'short',
                      }).format(new Date(library.last_verify_at)),
                      problems:
                        (library.last_verify_problems ?? 0) === 0
                          ? t('settings.library.noProblems')
                          : t('settings.library.problems', {
                              count: library.last_verify_problems ?? 0,
                            }),
                    })
                  : t('settings.library.neverVerified')}
              </dd>
            </dl>
            {library.read_only && (
              <p role="status" className={styles.muted}>
                {t('settings.library.readOnly')}
              </p>
            )}
          </>
        ) : (
          <>
            <p className={styles.muted}>{t('settings.library.none')}</p>
            <div className={styles.buttons}>
              <button type="button" onClick={() => setView('library')}>
                {t('settings.library.toLibrary')}
              </button>
            </div>
          </>
        )}
      </section>

      {library && <VerifySection onFinished={refreshLibrary} />}

      {flags && <UpdatesSection enabled={flags.update_check} />}

      {flags && <AppearanceSection value={style} onChange={(s) => void saveStyle(s)} />}
      {styleError && <p role="alert">{styleError}</p>}

      {flags && (
        <StartingLookSection value={look} busy={savingLook} onChange={(l) => void saveLook(l)} />
      )}

      <DiagnosticsSection />

      <section aria-labelledby="settings-flags" className={styles.section}>
        <h3 id="settings-flags" className={styles.heading}>
          {t('settings.flags.heading')}
        </h3>
        <p className={styles.muted}>{t('settings.flags.intro')}</p>
        {flags && defaults ? (
          <fieldset className={styles.flags}>
            <legend>{t('settings.flags.legend')}</legend>
            {FLAG_NAMES.map((name) => (
              <label key={name} className={styles.flag}>
                <HeldSwitch
                  checked={flags[name]}
                  saving={saving.has(name)}
                  onChange={(on) => void save({ [name]: on })}
                />
                <span className={styles.flagName}>
                  {t(`settings.flags.${name}.name`)}
                  {flags[name] !== defaults[name] && (
                    <span className={styles.changed}>{t('settings.flags.changed')}</span>
                  )}
                </span>
                <span className={`${styles.muted} ${styles.flagInfo}`}>
                  {t(`settings.flags.${name}.purpose`)}{' '}
                  {defaults[name] ? t('settings.flags.defaultOn') : t('settings.flags.defaultOff')}
                </span>
              </label>
            ))}
          </fieldset>
        ) : (
          !error && <p role="status">{t('settings.loading')}</p>
        )}
        <div className={styles.buttons}>
          <HeldButton
            disabled={differing.length === 0 || saving.size > 0}
            onClick={() =>
              defaults &&
              void save(Object.fromEntries(differing.map((name) => [name, defaults[name]])))
            }
          >
            {t('settings.flags.reset')}
          </HeldButton>
        </div>
        {error && <p role="alert">{error}</p>}
      </section>

      {flags && (
        <KeyboardSettings
          overrides={keys}
          onSave={saveKeys}
          busy={savingKeys}
          singleKeys={singleKeys}
          savingSingleKeys={savingSingleKeys}
          onSingleKeys={(on) => void saveSingleKeys(on)}
        />
      )}

      <AboutSection />
    </section>
  );
}
