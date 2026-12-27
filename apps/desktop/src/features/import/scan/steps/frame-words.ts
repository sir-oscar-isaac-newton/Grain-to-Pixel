import type { TFunction } from 'i18next';
import { ADDRESSES_PER_MM } from '../frames';

/** A distance along the film in millimetres, in the user's number format. */
export function formatMm(language: string, addresses: number): string {
  const mm = Math.abs(addresses) / ADDRESSES_PER_MM;
  // A move of a few addresses must not read as none.
  const digits = mm < 0.1 ? 2 : 1;
  return new Intl.NumberFormat(language, {
    minimumFractionDigits: digits,
    maximumFractionDigits: digits,
  }).format(mm);
}

/** "moved 0.3 mm towards the end", or null for no move. */
export function movedWords(t: TFunction, language: string, addresses: number): string | null {
  if (addresses === 0) return null;
  const mm = formatMm(language, addresses);
  return addresses > 0
    ? t('import.scanner.strip.movedEnd', { mm })
    : t('import.scanner.strip.movedStart', { mm });
}
