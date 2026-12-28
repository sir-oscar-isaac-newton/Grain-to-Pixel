import { useId, useState } from 'react';
import { useTranslation } from 'react-i18next';
import styles from '../../import.module.css';
import { ADDRESSES_PER_MM } from '../frames';
import type { MoveMode } from '../ScanProvider';

interface FieldProps {
  label: string;
  /** The value, in addresses along the film. */
  addresses: number;
  disabled: boolean;
  describedBy: string;
  onChange: (addresses: number) => void;
}

/** A number of millimetres along the film. What is being typed stays as typed until it is left. */
function MmField({ label, addresses, disabled, describedBy, onChange }: FieldProps) {
  const [typed, setTyped] = useState<string | null>(null);
  return (
    <label className={styles.field}>
      {label}
      <input
        type="number"
        step={0.1}
        disabled={disabled}
        aria-describedby={describedBy}
        value={typed ?? String(Number((addresses / ADDRESSES_PER_MM).toFixed(2)))}
        onChange={(event) => {
          const text = event.target.value;
          setTyped(text);
          const mm = Number(text);
          if (text !== '' && Number.isFinite(mm)) onChange(Math.round(mm * ADDRESSES_PER_MM));
        }}
        onBlur={() => setTyped(null)}
      />
    </label>
  );
}

interface Props {
  active: number;
  mode: MoveMode;
  onMode: (mode: MoveMode) => void;
  /** How far the active frame, or all frames together, are moved, in addresses. */
  distance: number;
  spacing: number;
  locked: boolean;
  onDistance: (addresses: number) => void;
  onSpacing: (addresses: number) => void;
  onResetFrame: () => void;
  onResetAll: () => void;
}

/** What is moved, how far, the spacing, and the resets. */
export function FrameMoves(props: Props) {
  const { active, mode, distance, spacing, locked } = props;
  const { t } = useTranslation();
  const id = useId();
  return (
    <div className={styles.moveControls}>
      <fieldset className={styles.choices} disabled={locked}>
        <legend>{t('import.scanner.move.legend')}</legend>
        {(['one', 'all'] as const).map((choice) => (
          <label key={choice} className={styles.choice}>
            <input
              type="radio"
              name={`${id}-mode`}
              checked={mode === choice}
              onChange={() => props.onMode(choice)}
            />
            {choice === 'one'
              ? t('import.scanner.move.one', { n: active })
              : t('import.scanner.move.all')}
          </label>
        ))}
      </fieldset>
      <div className={styles.row}>
        <MmField
          // Another frame or choice starts with its own value, not what was typed.
          key={mode === 'one' ? active : 'all'}
          label={
            mode === 'one'
              ? t('import.scanner.move.distanceOne', { n: active })
              : t('import.scanner.move.distanceAll')
          }
          addresses={distance}
          disabled={locked}
          describedBy={`${id}-hint`}
          onChange={props.onDistance}
        />
        <MmField
          label={t('import.scanner.move.spacing')}
          addresses={spacing}
          disabled={locked}
          describedBy={`${id}-hint`}
          onChange={props.onSpacing}
        />
      </div>
      <p id={`${id}-hint`} className={styles.muted}>
        {t('import.scanner.move.hint')}
      </p>
      <div className={styles.buttons}>
        <button type="button" disabled={locked} onClick={props.onResetFrame}>
          {t('import.scanner.move.resetOne')}
        </button>
        <button type="button" disabled={locked} onClick={props.onResetAll}>
          {t('import.scanner.move.resetAll')}
        </button>
      </div>
    </div>
  );
}
