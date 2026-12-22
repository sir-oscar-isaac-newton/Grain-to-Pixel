import { useId } from 'react';
import { useTranslation } from 'react-i18next';
import type { Style } from '../../shared/ipc';
import { STYLES } from '../../shared/styles/style';
import styles from './settings.module.css';

interface AppearanceSectionProps {
  value: Style;
  onChange: (style: Style) => void;
}

/** The interface style. It stays enabled while saving, so the arrow keys can step through it. */
export function AppearanceSection({ value, onChange }: AppearanceSectionProps) {
  const { t } = useTranslation();
  const id = useId();
  return (
    <section aria-labelledby={`${id}-heading`} className={styles.section}>
      <h3 id={`${id}-heading`} className={styles.heading}>
        {t('settings.appearance.heading')}
      </h3>
      <p className={styles.muted}>{t('settings.appearance.intro')}</p>
      <label htmlFor={`${id}-select`}>{t('settings.appearance.label')}</label>{' '}
      <select id={`${id}-select`} value={value} onChange={(e) => onChange(e.target.value as Style)}>
        {STYLES.map((style) => (
          <option key={style} value={style}>
            {t(`settings.appearance.${style}`)}
          </option>
        ))}
      </select>
    </section>
  );
}
