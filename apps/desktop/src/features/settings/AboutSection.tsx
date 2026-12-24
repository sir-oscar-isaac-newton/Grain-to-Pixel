import { useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
// The texts ship with the app: the licence of the app itself, the credits that need words of their own,
// and (loaded only when asked for, it is large) the licence text of every component.
import licence from '../../../../../LICENSE?raw';
import notices from '../../../../../docs/third-party-notices.md?raw';
import { messageOf } from '../library/library-store';
import styles from './settings.module.css';

/** The licence texts of all components, as a separate chunk loaded on demand. */
const loadComponentLicences = () =>
  import('../../../../../docs/third-party-licenses.txt?raw').then((m) => m.default);

interface AboutSectionProps {
  /** Loads the component licences; the real texts unless a test gives its own. */
  load?: () => Promise<string>;
}

/** A long text in its own scrolling box, which the keyboard can reach to scroll it. */
function ScrollText({ name, text }: { name: string; text: string }) {
  return (
    // A box that scrolls must take focus, or it cannot be scrolled from the keyboard.
    // eslint-disable-next-line jsx-a11y/no-noninteractive-tabindex -- see above
    <pre className={styles.licenceText} tabIndex={0} role="region" aria-label={name}>
      {text}
    </pre>
  );
}

/** About and licences: the app's licence, the third-party credits and every component's licence. */
export function AboutSection({ load = loadComponentLicences }: AboutSectionProps) {
  const { t } = useTranslation();
  const id = useId();
  const [components, setComponents] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const toggled = (open: boolean) => {
    if (!open || components !== null) return;
    setError(null);
    setLoading(true);
    load()
      .then(setComponents, (e: unknown) =>
        setError(t('settings.about.componentsFailed', { message: messageOf(e) })),
      )
      .finally(() => setLoading(false));
  };

  return (
    <section aria-labelledby={`${id}-heading`} className={styles.section}>
      <h3 id={`${id}-heading`} className={styles.heading}>
        {t('settings.about.heading')}
      </h3>
      <p className={styles.muted}>{t('settings.about.rawler')}</p>

      <details>
        <summary>{t('settings.about.licence')}</summary>
        <ScrollText name={t('settings.about.licence')} text={licence} />
      </details>
      <details>
        <summary>{t('settings.about.notices')}</summary>
        <ScrollText name={t('settings.about.notices')} text={notices} />
      </details>
      <details onToggle={(e) => toggled(e.currentTarget.open)}>
        <summary>{t('settings.about.components')}</summary>
        {loading && (
          <p role="status" className={styles.muted}>
            {t('settings.loading')}
          </p>
        )}
        {error && <p role="alert">{error}</p>}
        {components !== null && (
          <ScrollText name={t('settings.about.components')} text={components} />
        )}
      </details>
    </section>
  );
}
