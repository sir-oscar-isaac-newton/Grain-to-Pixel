import { create } from 'zustand';

/**
 * The eject (H-28). It belongs to the scanner, not to a roll or a view: while the film comes out the
 * scanner takes nothing else, also after another roll was chosen or Import was left. So it is kept
 * here and not in the scanner steps.
 */
interface EjectState {
  ejecting: boolean;
  /** The film is out, and the scanner was not used since. */
  ejected: boolean;
  /** Why the last eject failed. */
  error: string | null;
  /** The roll and the scanner last shown: how an eject ended says nothing about another. */
  rollId: string | null;
  deviceId: string | null;
  /** Grows when the outcome is dropped, so that an answer which comes late is ignored. */
  round: number;
}

const IDLE: EjectState = {
  ejecting: false,
  ejected: false,
  error: null,
  rollId: null,
  deviceId: null,
  round: 0,
};

export const useEjectStore = create<EjectState>(() => IDLE);

const dropped = ({ round }: EjectState) => ({ ejected: false, error: null, round: round + 1 });

/** Forgets how the last eject ended, when the scanner is used again. */
export function dropEjectOutcome() {
  useEjectStore.setState(dropped);
}

/** Notes the roll on screen. */
export function noteRoll(rollId: string) {
  if (useEjectStore.getState().rollId === rollId) return;
  useEjectStore.setState((state) => ({ ...dropped(state), rollId }));
}

/** Notes the scanner found, or that there is none. */
export function noteScanner(deviceId: string | null) {
  if (useEjectStore.getState().deviceId === deviceId) return;
  useEjectStore.setState((state) => ({ ...dropped(state), deviceId }));
}

/** Back to nothing ejected (tests). */
export function resetEjectStore() {
  useEjectStore.setState(IDLE);
}
