import { useId, type ReactNode } from 'react';
import styles from '../develop.module.css';
import { ResetPanelButton } from './ResetPanelButton';

interface PanelSectionProps {
  /** The section's heading, which also names its reset button. */
  title: string;
  /** "Reset" cannot be used now. */
  resetDisabled: boolean;
  /** Puts this section's settings, and no others, back to the automatic ones. */
  onReset: () => void;
  /** A button of the section that sits in the heading row, before "Reset". */
  action?: ReactNode;
  children: ReactNode;
}

/** A group box of the side column: its heading and reset on the top edge, then its controls. */
export function PanelSection({
  title,
  resetDisabled,
  onReset,
  action,
  children,
}: PanelSectionProps) {
  const id = useId();
  return (
    <section aria-labelledby={id} className={styles.panelSection}>
      <div className={styles.panelHead}>
        <h3 id={id} className={styles.panelTitle}>
          {title}
        </h3>
        <span className={styles.panelActions}>
          {action}
          <ResetPanelButton panel={title} disabled={resetDisabled} onClick={onReset} />
        </span>
      </div>
      {children}
    </section>
  );
}
