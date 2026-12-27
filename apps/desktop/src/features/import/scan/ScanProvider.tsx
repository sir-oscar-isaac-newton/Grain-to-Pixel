import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useRef,
  useState,
  type ReactNode,
} from 'react';
import { useTranslation } from 'react-i18next';
import { announce } from '../../../shared/announce/announce';
import {
  scannerEject,
  scanPreview,
  scanNumbers,
  scanPreviewCancel,
  scanStart,
  scannerList,
  type DeviceInfo,
  type Roll,
  type RollPreviewImage,
} from '../../../shared/ipc';
import { messageOf, useLibraryStore } from '../../library/library-store';
import { dropEjectOutcome, noteRoll, noteScanner, useEjectStore } from './eject-store';
import {
  formatFrameList,
  framesFound,
  framesUpTo,
  MAX_FRAMES,
  NO_CORRECTIONS,
  parseFrameList,
  positionsToSend,
  type Corrections,
  type FrameListProblem,
} from './frames';

/** Whether the keys, the drag and the position field move one frame or all of them. */
export type MoveMode = 'one' | 'all';

/** A choice of frames the user made: the list as typed and the frames it last read as. */
interface Choice {
  text: string;
  frames: number[];
}

/** A scan started here: the frames it was asked for, and those in the roll before it. */
interface StartedScan {
  id: string;
  asked: number[];
  before: readonly number[];
  /** Nobody chose them or saw them on a preview: they are all that may be on the film. */
  guessed: boolean;
}

const choiceOf = (frames: number[]): Choice => ({ text: formatFrameList(frames), frames });

/**
 * What the scanner steps share: the scanner, the frames to scan and where they lie, the settings,
 * the roll preview and the eject, so that moving between steps keeps them.
 */
export interface Scan {
  rollId: string;
  roll: Roll | null;
  /** True while a scan job runs. */
  scanning: boolean;
  /** The inputs are off: a scan runs, or the library is read-only. */
  locked: boolean;
  /** The frames cannot be changed: locked, or the scanner is previewing or ejecting. */
  framesLocked: boolean;
  /** The scanners found; null until they were looked for. */
  devices: DeviceInfo[] | null;
  deviceError: string | null;
  /** The scanner the scan uses. */
  device: DeviceInfo | null;
  /** Looks for the scanner, unless that was done already in this guide. */
  ensureDevices: () => void;
  refreshDevices: () => void;
  /** The ticked frames: the last list that read well. */
  frames: number[];
  /** The Frames box. */
  listText: string;
  listProblem: FrameListProblem | null;
  /** Sets the Frames box as typed; the ticks follow it while it reads as a list. */
  setList: (text: string) => void;
  toggleFrame: (n: number) => void;
  tickAll: () => void;
  tickNone: () => void;
  /** The frames scanned into the roll already; null until that is known. */
  scanned: readonly number[] | null;
  /** How many frames Tick all ticks: those found, else all a roll holds. */
  total: number;
  /** Every one of them has been scanned. */
  nothingLeft: boolean;
  /** The ticked frames are a list the scanner can be asked for. */
  valid: boolean;
  corrections: Corrections;
  setCorrections: (corrections: Corrections) => void;
  moveMode: MoveMode;
  setMoveMode: (mode: MoveMode) => void;
  /** The frame the keys, the enlarged view and the move controls are on, counted from 1. */
  activeFrame: number;
  setActiveFrame: (n: number) => void;
  dpi: number;
  setDpi: (dpi: number) => void;
  samples: number;
  setSamples: (samples: number) => void;
  /** Whether the infrared is scanned too. */
  ir: boolean;
  setIr: (ir: boolean) => void;
  previewing: boolean;
  preview: RollPreviewImage | null;
  /** A failed scan dropped the preview: a new one is needed before frames can be moved. */
  previewNeeded: boolean;
  previewError: string | null;
  previewRoll: () => Promise<void>;
  cancelPreview: () => void;
  startError: string | null;
  /** True from the moment Start is pressed until the scan's job is known or the start failed. */
  starting: boolean;
  start: () => Promise<void>;
  /** True while the scanner gives the film back; it takes nothing else then. */
  ejecting: boolean;
  /** The film is out, and the scanner was not used since. */
  ejected: boolean;
  ejectError: string | null;
  /** Gives the film back. Only ever called by the Eject film button. */
  eject: () => Promise<void>;
}

const ScanContext = createContext<Scan | null>(null);

/** The scan state of the scanner steps, or null outside a provider or while it is idle. */
export function useOptionalScan(): Scan | null {
  return useContext(ScanContext);
}

/** The scan state of the scanner steps; the steps are always shown inside a provider. */
export function useScan(): Scan {
  const scan = useContext(ScanContext);
  if (!scan) throw new Error('useScan needs a ScanProvider with a roll');
  return scan;
}

/** Whether the roll's film is scanned with the infrared to start with: not black-and-white silver film. */
const infraredFor = (roll: Roll | null) => roll?.film_type !== 'bw_silver';

/**
 * Holds the scan state while `rollId` is set. With null it is idle: nothing is asked of the
 * scanner. Another roll starts afresh, and when the guide leaves the scanner (another source, another
 * view) the state is dropped and a running roll preview is stopped. A running eject is not: see
 * `useEjectStore`.
 */
export function ScanProvider({ rollId, children }: { rollId: string | null; children: ReactNode }) {
  const { t } = useTranslation();
  const active = rollId !== null;
  const roll = useLibraryStore((s) => s.rolls.find((r) => r.id === rollId) ?? null);
  const readOnly = useLibraryStore((s) => s.library?.read_only ?? false);
  const scanning = useLibraryStore((s) =>
    s.jobs.some((j) => j.kind === 'scan' && j.state === 'running'),
  );
  const addJob = useLibraryStore((s) => s.addJob);
  const ejecting = useEjectStore((s) => s.ejecting);
  const ejected = useEjectStore((s) => s.ejected);
  const ejectError = useEjectStore((s) => s.error);

  const [devices, setDevices] = useState<DeviceInfo[] | null>(null);
  const [deviceError, setDeviceError] = useState<string | null>(null);
  // Null: the choice is automatic, the frames not scanned yet.
  const [choice, setChoice] = useState<Choice | null>(null);
  const [scanned, setScanned] = useState<number[] | null>(null);
  const [corrections, setCorrections] = useState<Corrections>(NO_CORRECTIONS);
  const [moveMode, setMoveMode] = useState<MoveMode>('one');
  const [activeFrame, setActiveFrame] = useState(1);
  // The scan started here whose end is still to be dealt with.
  const [scanJob, setScanJob] = useState<StartedScan | null>(null);
  const scanJobState = useLibraryStore((s) => s.jobs.find((j) => j.id === scanJob?.id)?.state);
  const [dpi, setDpi] = useState<number>(4000);
  const [samples, setSamples] = useState<number>(1);
  // Null until the user chooses: the roll's film type decides until then.
  const [irChoice, setIrChoice] = useState<boolean | null>(null);
  const [startError, setStartError] = useState<string | null>(null);
  const [starting, setStarting] = useState(false);
  // Set at once (state is only seen on the next render), so a second click is ignored.
  const startingRef = useRef(false);
  const [previewing, setPreviewing] = useState(false);
  const [preview, setPreview] = useState<RollPreviewImage | null>(null);
  const [previewNeeded, setPreviewNeeded] = useState(false);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const looked = useRef(false);
  // These count how often the scanner state, and the roll's state, were dropped, so that an
  // answer which comes late is ignored.
  const lookups = useRef(0);
  const rolls = useRef(0);
  const previewingRef = useRef(false);

  const device = devices?.[0] ?? null;
  const found = preview ? framesFound(preview) : null;
  const total = found ?? MAX_FRAMES;
  const automatic = framesUpTo(total).filter((n) => !scanned?.includes(n));
  const listText = choice?.text ?? formatFrameList(automatic);
  // Read again each time: whether a list fits depends on the preview, which can come and go.
  const read = choice ? parseFrameList(choice.text, found) : null;
  const frames = !choice
    ? automatic
    : choice.text.trim() === ''
      ? []
      : (read?.frames ?? choice.frames.filter((n) => n <= total));
  const listProblem = read?.problem ?? null;
  const nothingLeft = scanned !== null && automatic.length === 0;
  // The automatic choice is only sure once the frames already scanned are known.
  const valid = !listProblem && frames.length > 0 && (choice !== null || scanned !== null);
  const ir = irChoice ?? infraredFor(roll);

  const setPreviewingNow = (on: boolean) => {
    previewingRef.current = on;
    setPreviewing(on);
  };

  // The corrections belong to the preview they were made on, so they go with it.
  const dropPreview = useCallback(() => {
    setPreview(null);
    setCorrections(NO_CORRECTIONS);
    setActiveFrame(1);
  }, []);

  // Another roll, or none, starts afresh. This runs before the effect below that asks for the
  // frames scanned into the roll.
  useEffect(() => {
    rolls.current += 1;
    setChoice(null);
    setScanned(null);
    setMoveMode('one');
    setScanJob(null);
    setPreviewNeeded(false);
    dropPreview();
    setDpi(4000);
    setSamples(1);
    setIrChoice(null);
    setStartError(null);
    setPreviewError(null);
    previewingRef.current = false;
    setPreviewing(false);
  }, [rollId, dropPreview]);

  useEffect(() => {
    if (rollId !== null) noteRoll(rollId);
  }, [rollId]);

  useEffect(() => {
    if (devices !== null) noteScanner(devices[0]?.id ?? null);
  }, [devices]);

  // The scanner is looked for again after the guide has been away from it.
  useEffect(() => {
    if (active) return;
    lookups.current += 1;
    looked.current = false;
    setDevices(null);
    setDeviceError(null);
  }, [active]);

  const refreshDevices = useCallback(() => {
    looked.current = true;
    const mine = lookups.current;
    setDeviceError(null);
    scannerList().then(
      (list) => {
        if (lookups.current === mine) setDevices(list);
      },
      (e: unknown) => {
        if (lookups.current !== mine) return;
        setDevices([]);
        setDeviceError(messageOf(e));
      },
    );
  }, []);

  const ensureDevices = useCallback(() => {
    if (!looked.current) refreshDevices();
  }, [refreshDevices]);

  // Asks which frames are in the roll already, now and whenever a scan ends.
  useEffect(() => {
    if (rollId === null || scanning) return;
    let alive = true;
    scanNumbers(rollId).then(
      (numbers) => {
        if (alive) setScanned(numbers);
      },
      () => {
        // The roll was just removed; the guide follows the store.
      },
    );
    return () => {
      alive = false;
    };
  }, [rollId, scanning]);

  // Deals with the end of the scan started here, once.
  useEffect(() => {
    if (scanJob === null || scanJobState === undefined || scanJobState === 'running') return;
    setScanJob(null);
    const { asked, before, guessed } = scanJob;
    const stopped = scanJobState !== 'done';
    // The frames asked for stay the choice, so that starting again does not scan others.
    const keeps = stopped && !guessed;
    setChoice(keeps ? choiceOf(asked) : null);
    if (stopped && scanJobState !== 'cancelled') {
      // After a failed scan the film may lie differently: what was made on the preview goes.
      if (preview) setPreviewNeeded(true);
      dropPreview();
    }
    if (rollId === null) return;
    const mine = rolls.current;
    // Asked here too: a very short scan is never seen running by the effect above.
    scanNumbers(rollId).then(
      (numbers) => {
        if (rolls.current !== mine) return;
        setScanned(numbers);
        if (!keeps) return;
        // What this scan stored before it stopped is left out of the choice.
        const left = asked.filter((n) => before.includes(n) || !numbers.includes(n));
        setChoice(left.length > 0 ? choiceOf(left) : null);
      },
      () => {
        // The roll was just removed.
      },
    );
  }, [scanJob, scanJobState, rollId, preview, dropPreview]);

  // A running roll preview is stopped when the guide leaves the scanner or the roll.
  useEffect(() => {
    if (!active) return;
    return () => {
      if (!previewingRef.current) return;
      scanPreviewCancel().catch(() => {
        // The preview may have just ended.
      });
    };
  }, [active, rollId]);

  const setList = (text: string) =>
    setChoice({ text, frames: parseFrameList(text, found).frames ?? frames });
  const choose = (list: number[]) => setChoice(choiceOf(list));
  const toggleFrame = (n: number) =>
    choose(
      frames.includes(n) ? frames.filter((f) => f !== n) : [...frames, n].sort((a, b) => a - b),
    );

  const start = async () => {
    if (!roll || !device || !valid || startingRef.current || previewingRef.current) return;
    if (useEjectStore.getState().ejecting) return;
    dropEjectOutcome();
    const mine = rolls.current;
    startingRef.current = true;
    setStarting(true);
    setStartError(null);
    const framing = preview?.framing ?? null;
    const positions = framing ? positionsToSend(framing, corrections, frames) : [];
    try {
      const job = await scanStart(roll.id, {
        device_id: device.id,
        frames,
        dpi,
        samples,
        ir,
        autofocus: false,
        positions,
        preview_id: framing && positions.length > 0 ? framing.preview_id : null,
      });
      addJob({ id: job, kind: 'scan', rollName: roll.name, fraction: 0, state: 'running' });
      if (rolls.current === mine) {
        const guessed = choice === null && preview === null;
        setScanJob({ id: job, asked: frames, before: scanned ?? [], guessed });
      }
    } catch (e) {
      if (rolls.current === mine) {
        setStartError(t('import.scanner.startFailed', { message: messageOf(e) }));
      }
    } finally {
      startingRef.current = false;
      setStarting(false);
    }
  };

  const previewRoll = async () => {
    if (!device || useEjectStore.getState().ejecting) return;
    dropEjectOutcome();
    const mine = rolls.current;
    const replaces = preview !== null;
    setPreviewingNow(true);
    dropPreview();
    setPreviewError(null);
    try {
      const image = await scanPreview(device.id);
      if (rolls.current === mine) {
        setPreview(image);
        setPreviewNeeded(false);
        // A choice made on another preview is not one for this film; a list typed without one is.
        if (replaces) setChoice(null);
      }
    } catch (e) {
      // A cancel is the user's own doing, not a failure.
      const cancelled = (e as { error?: { code?: string } }).error?.code === 'Cancelled';
      if (!cancelled && rolls.current === mine) {
        setPreviewError(t('import.scanner.previewFailed', { message: messageOf(e) }));
      }
    } finally {
      if (rolls.current === mine) setPreviewingNow(false);
    }
  };

  const cancelPreview = () => {
    scanPreviewCancel().catch(() => {
      // The preview may have just ended.
    });
  };

  const eject = async () => {
    if (!device || scanning || startingRef.current || previewingRef.current) return;
    if (useEjectStore.getState().ejecting) return;
    dropEjectOutcome();
    const { round } = useEjectStore.getState();
    useEjectStore.setState({ ejecting: true });
    // The preview is of film that is on its way out, and stays dropped if the eject fails.
    dropPreview();
    setChoice(null);
    setPreviewNeeded(false);
    setPreviewError(null);
    const current = () => useEjectStore.getState().round === round;
    try {
      await scannerEject(device.id);
      if (current()) {
        useEjectStore.setState({ ejected: true });
        // Said here, once: the step with the button may not be the one on screen.
        announce(t('import.scanner.ejected'));
      }
    } catch (e) {
      if (current()) {
        const error = t('import.scanner.ejectFailed', { message: messageOf(e) });
        useEjectStore.setState({ error });
        announce(error, true);
      }
    } finally {
      useEjectStore.setState({ ejecting: false });
    }
  };

  const scan: Scan | null =
    rollId === null
      ? null
      : {
          rollId,
          roll,
          scanning,
          locked: scanning || readOnly,
          devices,
          deviceError,
          device,
          ensureDevices,
          refreshDevices,
          framesLocked: scanning || readOnly || previewing || ejecting,
          frames,
          listText,
          listProblem,
          setList,
          toggleFrame,
          tickAll: () => choose(framesUpTo(total)),
          tickNone: () => choose([]),
          scanned,
          total,
          nothingLeft,
          valid,
          corrections,
          setCorrections,
          moveMode,
          setMoveMode,
          activeFrame: Math.min(activeFrame, total),
          setActiveFrame,
          dpi,
          setDpi,
          samples,
          setSamples,
          ir,
          setIr: setIrChoice,
          previewing,
          preview,
          previewNeeded,
          previewError,
          previewRoll,
          cancelPreview,
          startError,
          starting,
          start,
          ejecting,
          ejected,
          ejectError,
          eject,
        };

  return <ScanContext.Provider value={scan}>{children}</ScanContext.Provider>;
}
