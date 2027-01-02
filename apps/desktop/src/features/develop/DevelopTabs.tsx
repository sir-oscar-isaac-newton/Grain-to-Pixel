import { useRef, type KeyboardEvent, type ReactNode } from 'react';
import { useTranslation } from 'react-i18next';
import a11y from '../../shared/styles/a11y.module.css';
import styles from './develop.module.css';
import { TABS, type DevelopTab } from './tab-store';

const tabId = (tab: DevelopTab) => `develop-tab-${tab}`;
const panelId = (tab: DevelopTab) => `develop-panel-${tab}`;

interface TabListProps {
  selected: DevelopTab;
  labels: Record<DevelopTab, string>;
  /** The tabs with a setting that differs from the automatic recipe; they carry a dot. */
  changed: Record<DevelopTab, boolean>;
  onSelect: (tab: DevelopTab) => void;
}

/**
 * The row of tabs (WAI-ARIA tabs). One tab is in the Tab order; Left and Right move between them,
 * round the ends, Home and End go to the first and last, and moving to a tab opens it.
 */
export function TabList({ selected, labels, changed, onSelect }: TabListProps) {
  const { t } = useTranslation();
  const tabs = useRef<Partial<Record<DevelopTab, HTMLButtonElement | null>>>({});

  const open = (tab: DevelopTab) => {
    // Also for a click: not every web view gives a clicked button the focus, and it must not stay
    // on a control that the change hides.
    tabs.current[tab]?.focus();
    onSelect(tab);
  };

  const onKeyDown = (event: KeyboardEvent, at: number) => {
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const moves: Record<string, number> = {
      ArrowLeft: at - 1,
      ArrowRight: at + 1,
      Home: 0,
      End: TABS.length - 1,
    };
    const to = moves[event.key];
    if (to === undefined) return;
    // The view's own shortcuts leave a cancelled key alone.
    event.preventDefault();
    const tab = TABS[(to + TABS.length) % TABS.length];
    if (tab) open(tab);
  };

  return (
    <div role="tablist" aria-label={t('develop.tabs.list')} className={styles.tabs}>
      {TABS.map((tab, index) => (
        <button
          key={tab}
          ref={(element) => {
            tabs.current[tab] = element;
          }}
          type="button"
          role="tab"
          id={tabId(tab)}
          aria-selected={tab === selected}
          aria-controls={panelId(tab)}
          tabIndex={tab === selected ? 0 : -1}
          className={styles.tab}
          onClick={() => open(tab)}
          onKeyDown={(event) => onKeyDown(event, index)}
        >
          {labels[tab]}
          {changed[tab] && (
            <>
              <span className={styles.tabDot} aria-hidden="true" data-changed="" />
              <span className={a11y.visuallyHidden}>{t('develop.tabs.changed')}</span>
            </>
          )}
        </button>
      ))}
    </div>
  );
}

/** One tab's controls. They stay in the page while the tab is closed, so they keep their state. */
export function TabPanel({
  tab,
  selected,
  children,
}: {
  tab: DevelopTab;
  selected: DevelopTab;
  children: ReactNode;
}) {
  return (
    <div
      role="tabpanel"
      id={panelId(tab)}
      aria-labelledby={tabId(tab)}
      hidden={tab !== selected}
      className={styles.tabPanel}
    >
      {children}
    </div>
  );
}
