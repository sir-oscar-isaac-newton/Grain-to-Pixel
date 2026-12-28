//! The Nikon Coolscan through the driver library inside the app (H-27, ADR 0032): the scanner port
//! on top of the traits of `unit.rs`, which `library.rs` implements.
//!
//! Every preview, scan and eject opens the unit on a thread of its own and releases it at the end.
//! The caller's thread only listens: it runs `on_frame` and `progress`, and it gives up on a unit
//! that stops answering. A call that never returns cannot be stopped, only left behind, so the
//! source stays busy until that thread ends.

mod library;
#[cfg(test)]
mod sim;
#[cfg(test)]
mod tests;
mod unit;

use std::ops::ControlFlow;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use gtp_core::{AppError, ErrorCode};

use crate::scanner::{
    stale_positions, CancelToken, DeviceInfo, FoundFrame, RawScan, RollFraming, RollPreview,
    RollStrip, ScanMeta, ScanParams, ScanPosition, ScannerSource,
};
use unit::{Area, Arrived, Bus, Fault, PassKind, Roll, Settings, Unit};

/// How long the unit may be silent while the data of a scan pass is still to come.
const DATA_LIMIT: Duration = Duration::from_secs(60);
/// How long it may take over a step that moves the mechanism or measures: opening, loading,
/// staging, starting the thumbnail, focusing, metering, between metering and scanning, closing.
const STEP_LIMIT: Duration = Duration::from_secs(240);
/// How far past the asked-for top a moved frame is scanned, in scanner addresses. R-06 measured
/// landings 2 to 71 addresses early and never late; this is between the two and is not yet
/// confirmed on the scanner.
const LANDING_CORRECTION: u32 = 35;
/// How far before the first perforation reading a moved frame may be asked to start; it is then
/// scanned from that reading. The screen allows no start before the readings of the preview, but the
/// scan reads them again, and measurements of the same film differ by up to about 40 addresses.
const FIRST_READING_SLACK: u32 = 64;
/// The part of a frame's progress that metering takes, and the passes it is spread over.
const METERING_SHARE: f32 = 0.2;
const METER_PASSES: usize = 4;

/// The time limits, fields of the source so that tests can use short ones.
#[derive(Debug, Clone, Copy)]
struct Limits {
    data: Duration,
    step: Duration,
}

/// Whether the first frame's exposure serves the whole scan, or each frame is metered. The app
/// always locks it, as it did with the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExposureMode {
    Locked,
    #[cfg_attr(not(test), allow(dead_code))]
    PerFrame,
}

/// The measured frames of a film.
struct Kept {
    device: String,
    /// What [`Unit::resume`] takes.
    bytes: Vec<u8>,
    /// Which measurement they are. Positions are only used with the one they were made on.
    id: u32,
}

/// What outlives a job.
struct Shared {
    bus: Box<dyn Bus>,
    /// Set while a job has the unit, including one the caller has given up on.
    busy: Mutex<bool>,
    freed: Condvar,
    /// Held while the bus is listed and while a unit is opened: listing opens units for a moment.
    probe: Mutex<()>,
    /// The last list that had a scanner in it.
    known: Mutex<Vec<DeviceInfo>>,
    /// The measured frames, to use again while the film stays in.
    kept: Mutex<Option<Kept>>,
    /// The id of the last measurement; the first one is 1.
    measurements: AtomicU32,
    /// The top of every frame of the last roll measured.
    tops: Mutex<Vec<u32>>,
}

/// A lock is only poisoned by a panic, and what these guard is whole between any two statements.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Shared {
    fn forget(&self) {
        *lock(&self.kept) = None;
    }

    fn is_busy(&self) -> bool {
        *lock(&self.busy)
    }
}

/// A frame a scan is about to take.
struct Planned {
    number: u32,
    /// What is scanned.
    area: Area,
    /// The top the scanner found, and the one asked for.
    found: u32,
    asked: Option<u32>,
}

/// The unit is this job's until this is dropped.
struct Held(Arc<Shared>);

impl Held {
    fn take(shared: &Arc<Shared>) -> Option<Self> {
        let mut busy = lock(&shared.busy);
        if *busy {
            return None;
        }
        *busy = true;
        Some(Self(Arc::clone(shared)))
    }
}

impl Drop for Held {
    fn drop(&mut self) {
        *lock(&self.0.busy) = false;
        self.0.freed.notify_all();
    }
}

/// What the thread of a job tells the caller.
enum News<T> {
    /// A step that may take long has started, or is still going on.
    Step(&'static str),
    /// Picture data arrived; `more` says that more of a scan pass is still to come.
    Data {
        doing: &'static str,
        more: bool,
        share: f32,
    },
    /// How much of the whole scan is done.
    Share(f32),
    /// A finished frame. The thread waits for the answer before it goes on.
    Frame(u32, Box<RawScan>),
    Done(Result<T, AppError>),
}

/// The thread's end of a job.
struct Worker<T> {
    shared: Arc<Shared>,
    cancel: CancelToken,
    news: Sender<News<T>>,
    answers: Receiver<bool>,
    /// The caller no longer listens, so the job stops at the next safe point.
    abandoned: bool,
    /// The frames kept before this job. The unit reports a change of film only once, to whoever asks
    /// next, so they go back only when this job has seen them fit; a job that ends sooner drops them.
    earlier: Option<Kept>,
}

fn cancelled() -> AppError {
    AppError::new(ErrorCode::Cancelled, "The scan was cancelled.")
}

fn scan_failed(message: impl Into<String>, details: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::ScanFailed, message).with_details(details)
}

fn unavailable(message: &str, details: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::ScannerUnavailable, message).with_details(details)
}

fn invalid(message: impl Into<String>, details: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::InvalidInput, message).with_details(details)
}

fn no_scanner(details: impl Into<String>) -> AppError {
    unavailable(
        "No scanner was found. Check that it is on and connected.",
        details,
    )
}

fn held_elsewhere(details: impl Into<String>) -> AppError {
    unavailable(
        "The scanner is held by another driver or program. On Windows it needs the WinUSB driver (see the scanner setup notes).",
        details,
    )
}

fn still_busy() -> AppError {
    unavailable(
        "The scanner is still finishing the last job. Try again in a moment.",
        "a job of this app has not released the scanner",
    )
}

fn silent(details: impl Into<String>) -> AppError {
    scan_failed(
        "The scanner stopped answering. Switch it off and on if it does not recover.",
        details,
    )
}

/// The error a person sees for a fault of the unit.
fn explain(fault: Fault, cancel: &CancelToken) -> AppError {
    match fault {
        Fault::Cancelled if cancel.is_cancelled() => cancelled(),
        Fault::Cancelled => scan_failed("The scanner stopped the scan.", "cancelled by the unit"),
        Fault::NotFound(said) => no_scanner(said),
        Fault::Held(said) => held_elsewhere(said),
        Fault::Busy(said) => unavailable(
            "The scanner is busy. Close any other program that uses it, then try again.",
            said,
        ),
        Fault::NoFilm(said) => unavailable(
            "No film is in the scanner. Load the film and try again.",
            said,
        ),
        Fault::Media(said) => unavailable(
            "The scanner needs attention. Check the film and the film adapter, then try again.",
            said,
        ),
        Fault::Lost(said) => unavailable(
            "The connection to the scanner was lost. Check that it is on and connected, and not in use by another program.",
            said,
        ),
        Fault::Silent(said) => silent(said),
        Fault::Refused(said) => invalid(
            "The scanner cannot do what was asked. Try other scan settings.",
            said,
        ),
        Fault::Device(said) => scan_failed("The scanner stopped with an error.", said),
    }
}

/// Where to scan a frame that was found at `found` and moved to start at `asked`: the same size,
/// [`LANDING_CORRECTION`] further along, without leaving what the unit reaches.
fn moved(
    number: u32,
    found: Area,
    asked: u32,
    first_reading: u32,
    end: u32,
) -> Result<Area, AppError> {
    if asked.saturating_add(FIRST_READING_SLACK) < first_reading {
        return Err(invalid(
            format!("Frame {number} cannot start before the first perforation the scanner read. Move it further along the film."),
            format!("asked {asked}, first reading {first_reading}"),
        ));
    }
    // The scanner places nothing before its first reading
    let asked = asked.max(first_reading);
    let length = found.bottom.saturating_sub(found.top);
    let Some(last_top) = end.checked_sub(length).filter(|last| asked <= *last) else {
        return Err(invalid(
            format!("Frame {number} would end past what the scanner reaches. Move it back towards the start of the roll."),
            format!("asked {asked}, length {length}, last address {end}"),
        ));
    };
    let top = asked.saturating_add(LANDING_CORRECTION).min(last_top);
    Ok(Area {
        top,
        bottom: top + length,
        ..found
    })
}

/// How far into its frame a scan is, from the data of one pass.
fn frame_share(arrived: Arrived) -> f32 {
    let part = match arrived.total {
        0 => 0.0,
        total => (arrived.done as f32 / total as f32).min(1.0),
    };
    match arrived.pass {
        PassKind::Metering(pass) => {
            let before = pass.saturating_sub(1).min(METER_PASSES - 1) as f32;
            METERING_SHARE * (before + part) / METER_PASSES as f32
        }
        PassKind::Scan => METERING_SHARE + (1.0 - METERING_SHARE) * part,
    }
}

impl<T> Worker<T> {
    fn tell(&mut self, news: News<T>) {
        if self.news.send(news).is_err() {
            self.abandoned = true;
        }
    }

    fn stopping(&self) -> bool {
        self.abandoned || self.cancel.is_cancelled()
    }

    fn check(&self) -> Result<(), AppError> {
        if self.stopping() {
            Err(cancelled())
        } else {
            Ok(())
        }
    }

    fn flow(&self) -> ControlFlow<()> {
        if self.stopping() {
            ControlFlow::Break(())
        } else {
            ControlFlow::Continue(())
        }
    }

    /// Says what comes next, unless the job is to stop before it.
    fn step(&mut self, doing: &'static str) -> Result<(), AppError> {
        self.check()?;
        self.tell(News::Step(doing));
        self.check()
    }

    /// The result of a call on the unit, as the app's error. Film trouble means the kept frames may
    /// no longer be where they were.
    fn lift<R>(&mut self, result: Result<R, Fault>) -> Result<R, AppError> {
        result.map_err(|fault| {
            if matches!(fault, Fault::NoFilm(_) | Fault::Media(_)) {
                self.shared.forget();
            }
            explain(fault, &self.cancel)
        })
    }

    /// Opens the unit, runs `work` on it and releases it on every way out.
    fn with_unit<R>(
        &mut self,
        device: &str,
        work: impl FnOnce(&mut Self, &mut dyn Unit) -> Result<R, AppError>,
    ) -> Result<R, AppError> {
        self.step("opening the scanner")?;
        self.earlier = lock(&self.shared.kept).take();
        let opened = {
            let _probing = lock(&self.shared.probe);
            self.shared.bus.open(device)
        };
        let mut unit = self.lift(opened)?;
        let result = work(self, unit.as_mut());
        self.tell(News::Step("closing the scanner"));
        // The work is done or has failed for a better reason, and dropping the unit releases it
        let _ = unit.close();
        result
    }

    /// Reads the unit's pages again; an empty or open gate is for the film check to report.
    fn refresh(&mut self, unit: &mut dyn Unit) -> Result<(), AppError> {
        match unit.refresh() {
            Err(Fault::NoFilm(_) | Fault::Media(_)) => Ok(()),
            other => self.lift(other),
        }
    }

    /// Film in the gate and the unit ready for it. Never waits for film to be loaded.
    fn ready_film(&mut self, unit: &mut dyn Unit) -> Result<(), AppError> {
        self.step("looking for the film")?;
        self.refresh(unit)?;
        let loaded = unit.media_loaded();
        let mut loaded = self.lift(loaded)?;
        if !loaded {
            self.step("loading the film")?;
            let taken = unit.load();
            if self.lift(taken)? {
                self.refresh(unit)?;
                let now = unit.media_loaded();
                loaded = self.lift(now)?;
            }
        }
        if !loaded {
            return self.lift(Err(Fault::NoFilm("no film is loaded".into())));
        }
        self.step("preparing the film")?;
        let staged = unit.stage();
        self.lift(staged)
    }

    /// The frames of the roll: the kept ones while the film is the same, else measured anew. The
    /// number is that of the measurement they come from.
    fn roll(&mut self, unit: &mut dyn Unit, device: &str) -> Result<(Roll, u32), AppError> {
        self.step("measuring the frames")?;
        if let Some(kept) = self.earlier.take().filter(|kept| kept.device == device) {
            let resumed = unit.resume(&kept.bytes);
            if let Some(roll) = self.lift(resumed)? {
                let id = kept.id;
                *lock(&self.shared.kept) = Some(kept);
                return Ok((self.found(roll), id));
            }
            self.step("measuring the frames")?;
        }
        let measured = unit.discover(&mut || {
            self.tell(News::Step("measuring the frames"));
            self.flow()
        });
        let roll = self.lift(measured)?;
        let id = self.shared.measurements.fetch_add(1, Ordering::SeqCst) + 1;
        if let Some(bytes) = roll.kept.as_ref().filter(|_| !roll.frames.is_empty()) {
            *lock(&self.shared.kept) = Some(Kept {
                device: device.to_owned(),
                bytes: bytes.clone(),
                id,
            });
        }
        Ok((self.found(roll), id))
    }

    fn found(&self, roll: Roll) -> Roll {
        *lock(&self.shared.tops) = roll.frames.iter().map(|frame| frame.top).collect();
        roll
    }

    /// The rectangle of every frame asked for, with where it was found. All refusals come from
    /// here, before any scan.
    fn plan(
        &mut self,
        unit: &mut dyn Unit,
        p: &ScanParams,
        found: &[Area],
        measurement: u32,
    ) -> Result<Vec<Planned>, AppError> {
        // The frames were moved on the picture of one measurement, which says nothing of another.
        // This also refuses a second start: the refused one has measured anew under a new number
        if !p.positions.is_empty() && p.preview_id != Some(measurement) {
            return Err(stale_positions(format!(
                "preview {:?}, the frames are from measurement {measurement}",
                p.preview_id
            )));
        }
        let mut plan = Vec::new();
        for &number in &p.frames {
            let Some(area) = found.get(number as usize - 1) else {
                return Err(invalid(
                    format!(
                        "The scanner found only {} frames on this roll.",
                        found.len()
                    ),
                    format!("frame {number} was asked for"),
                ));
            };
            plan.push(Planned {
                number,
                area: *area,
                found: area.top,
                asked: p.positions.get(&number).copied(),
            });
        }
        let shifted: Vec<(usize, u32)> = plan
            .iter()
            .enumerate()
            .filter_map(|(i, frame)| {
                let asked = frame.asked?;
                (asked != frame.found).then_some((i, asked))
            })
            .collect();
        if shifted.is_empty() {
            return Ok(plan);
        }
        self.step("reading the perforations")?;
        let readings = unit.perforations();
        let Some(first) = self.lift(readings)?.into_iter().min() else {
            return Err(scan_failed(
                "The scanner gave no perforation readings, so frames cannot be moved.",
                "no perforation readings",
            ));
        };
        let end = unit.film_end();
        for (i, asked) in shifted {
            let frame = &mut plan[i];
            frame.area = moved(frame.number, frame.area, asked, first, end)?;
        }
        Ok(plan)
    }

    /// Gives a frame to the caller and waits until it is stored.
    fn hand_over(&mut self, number: u32, scan: RawScan) -> Result<(), AppError> {
        self.tell(News::Frame(number, Box::new(scan)));
        match self.answers.recv() {
            Ok(true) => Ok(()),
            // The caller has its own error
            Ok(false) | Err(_) => Err(cancelled()),
        }
    }
}

fn scan_frames(
    worker: &mut Worker<()>,
    p: &ScanParams,
    mode: ExposureMode,
) -> Result<(), AppError> {
    worker.with_unit(&p.device_id, |worker, unit| {
        let settings = Settings {
            dpi: p.dpi,
            samples: p.samples,
            ir: p.ir,
        };
        let supported = unit.check_settings(&settings);
        worker.lift(supported)?;
        worker.ready_film(unit)?;
        let (roll, measurement) = worker.roll(unit, &p.device_id)?;
        let plan = worker.plan(unit, p, &roll.frames, measurement)?;
        let count = plan.len() as f32;
        let mut locked = None;
        for (done, frame) in plan.into_iter().enumerate() {
            let Planned {
                number,
                area,
                found,
                asked,
            } = frame;
            worker.step("focusing")?;
            let exposure = match mode {
                ExposureMode::Locked => locked.as_ref(),
                ExposureMode::PerFrame => None,
            };
            let scanned = unit.scan(area, &settings, exposure, &mut |arrived| {
                worker.tell(News::Data {
                    doing: match arrived.pass {
                        PassKind::Metering(_) => "metering",
                        PassKind::Scan => "scanning",
                    },
                    // A metering pass may end short of its total, so only a scan pass is
                    // held to its data
                    more: arrived.pass == PassKind::Scan && arrived.done < arrived.total,
                    share: (done as f32 + frame_share(arrived)) / count,
                });
                worker.flow()
            });
            let scanned = worker.lift(scanned)?;
            worker.check()?;
            let picture = scanned.picture;
            if scanned.blocks == 0 || picture.width == 0 {
                return Err(scan_failed(
                    format!("The scanner gave no picture for frame {number}."),
                    format!("{} blocks, {} columns", scanned.blocks, picture.width),
                ));
            }
            if p.ir && picture.ir16.is_none() {
                return Err(scan_failed(
                    "The scan has no infrared plane.",
                    format!("frame {number}"),
                ));
            }
            locked.get_or_insert(scanned.exposure);
            worker.hand_over(
                number,
                RawScan {
                    width: picture.width,
                    height: picture.height,
                    rgb16: picture.rgb16,
                    ir16: picture.ir16.filter(|_| p.ir),
                    dpi: p.dpi,
                    meta: ScanMeta {
                        device_id: p.device_id.clone(),
                        samples: p.samples,
                        autofocus: p.autofocus,
                        position: Some(ScanPosition {
                            found,
                            asked,
                            scanned: area.top,
                        }),
                    },
                },
            )?;
            worker.tell(News::Share((done + 1) as f32 / count));
        }
        Ok(())
    })
}

fn preview_roll(worker: &mut Worker<RollPreview>, device: &str) -> Result<RollPreview, AppError> {
    worker.with_unit(device, |worker, unit| {
        worker.ready_film(unit)?;
        let (roll, measurement) = worker.roll(unit, device)?;
        let frame_count = u32::try_from(roll.frames.len()).unwrap_or(u32::MAX);
        if frame_count == 0 {
            return Err(scan_failed(
                "The scanner found no frames on this film.",
                "no frames",
            ));
        }
        let Some(strip) = roll.strip.filter(|strip| strip.width > 0) else {
            return Err(scan_failed(
                "The scanner did not give a thumbnail of the roll.",
                "no thumbnail",
            ));
        };
        // Frames that were not kept are measured anew by the scan, so they cannot be moved
        let kept = lock(&worker.shared.kept)
            .as_ref()
            .is_some_and(|kept| kept.id == measurement);
        let framing = kept
            .then(|| {
                framing(
                    measurement,
                    &roll.frames,
                    roll.column_addresses,
                    strip.width,
                    unit.film_end(),
                )
            })
            .flatten();
        Ok(RollPreview {
            frame_count,
            framing,
            strip: RollStrip {
                width: strip.width,
                height: strip.height,
                rgb16: strip.rgb16,
            },
        })
    })
}

/// What the screen needs to move frames on a strip `width` columns wide; `None` without an address
/// for every column.
fn framing(
    preview_id: u32,
    frames: &[Area],
    addresses: Option<Vec<u32>>,
    width: u32,
    film_end: u32,
) -> Option<RollFraming> {
    let mut column_addresses = addresses?;
    let width = usize::try_from(width).ok()?;
    if column_addresses.len() < width {
        return None;
    }
    // The empty columns at the end of the pass were cut off the strip
    column_addresses.truncate(width);
    let first_column = *column_addresses.first()?;
    let last_column = *column_addresses.last()?;
    let first_top = frames.iter().map(|frame| frame.top).min()?;
    let last_bottom = frames.iter().map(|frame| frame.bottom).max()?;
    Some(RollFraming {
        preview_id,
        frames: frames
            .iter()
            .map(|frame| FoundFrame {
                top: frame.top,
                length: frame.bottom.saturating_sub(frame.top),
            })
            .collect(),
        column_addresses,
        first: first_column.min(first_top),
        // A frame as found must always fit
        end: film_end.min(last_column.max(last_bottom)).max(last_bottom),
    })
}

/// Scans with a Nikon Coolscan.
#[derive(Clone)]
pub struct CoolscanSource {
    shared: Arc<Shared>,
    limits: Limits,
    exposure: ExposureMode,
}

impl Default for CoolscanSource {
    fn default() -> Self {
        Self::new()
    }
}

impl CoolscanSource {
    /// The scanners attached to this computer. Nothing is touched until one is asked for.
    pub fn new() -> Self {
        Self::with_bus(Box::new(library::LibraryBus))
    }

    fn with_bus(bus: Box<dyn Bus>) -> Self {
        Self {
            shared: Arc::new(Shared {
                bus,
                busy: Mutex::default(),
                freed: Condvar::new(),
                probe: Mutex::default(),
                known: Mutex::default(),
                kept: Mutex::default(),
                measurements: AtomicU32::new(0),
                tops: Mutex::default(),
            }),
            limits: Limits {
                data: DATA_LIMIT,
                step: STEP_LIMIT,
            },
            exposure: ExposureMode::Locked,
        }
    }

    /// Where every frame of the last measured roll starts, in scanner addresses (4000 per inch):
    /// what a [`ScanParams::positions`] entry moves. Empty before the first preview or scan.
    pub fn frame_tops(&self) -> Vec<u32> {
        lock(&self.shared.tops).clone()
    }

    /// The list from before, for when the unit must not be probed.
    fn last_known(&self) -> Result<Vec<DeviceInfo>, AppError> {
        let known = lock(&self.shared.known).clone();
        if known.is_empty() {
            Err(still_busy())
        } else {
            Ok(known)
        }
    }

    /// Runs `job` on a thread of its own and follows it to its end, or until the unit has been
    /// silent for too long.
    fn run<T: Send + 'static>(
        &self,
        cancel: &CancelToken,
        job: impl FnOnce(&mut Worker<T>) -> Result<T, AppError> + Send + 'static,
        on_frame: &mut dyn FnMut(u32, RawScan) -> Result<(), AppError>,
        progress: &dyn Fn(f32),
    ) -> Result<T, AppError> {
        let held = Held::take(&self.shared).ok_or_else(still_busy)?;
        let (news_tx, news) = mpsc::channel();
        let (answer, answers) = mpsc::channel();
        let worker = Worker {
            shared: Arc::clone(&self.shared),
            cancel: cancel.clone(),
            news: news_tx,
            answers,
            abandoned: false,
            earlier: None,
        };
        std::thread::Builder::new()
            .name("scanner".into())
            .spawn(move || {
                // In this order, so that a panic frees the unit before the caller hears of it
                let mut worker = worker;
                let held = held;
                let result = job(&mut worker);
                drop(held);
                worker.tell(News::Done(result));
            })
            .map_err(|err| {
                AppError::new(ErrorCode::Internal, "The scan could not be started.")
                    .with_details(err.to_string())
            })?;

        let mut wait = self.limits.step;
        let mut doing = "opening the scanner";
        let mut done = 0.0_f32;
        let mut refused = None;
        let mut report = |share: f32| {
            if share > done {
                done = share;
                progress(share);
            }
        };
        loop {
            match news.recv_timeout(wait) {
                Ok(News::Step(next)) => (doing, wait) = (next, self.limits.step),
                Ok(News::Data {
                    doing: next,
                    more,
                    share,
                }) => {
                    doing = next;
                    wait = if more {
                        self.limits.data
                    } else {
                        self.limits.step
                    };
                    report(share);
                }
                Ok(News::Share(share)) => report(share),
                Ok(News::Frame(number, scan)) => {
                    let stored = on_frame(number, *scan);
                    let go_on = stored.is_ok();
                    refused = stored.err();
                    wait = self.limits.step;
                    // A thread that is gone says so on the other channel
                    let _ = answer.send(go_on);
                }
                Ok(News::Done(result)) => {
                    if let Some(err) = refused {
                        return Err(err);
                    }
                    let value = result?;
                    if cancel.is_cancelled() {
                        return Err(cancelled());
                    }
                    report(1.0);
                    return Ok(value);
                }
                Err(RecvTimeoutError::Timeout) => {
                    return Err(refused.unwrap_or_else(|| {
                        silent(format!(
                            "no news for {:.1} s while {doing}",
                            wait.as_secs_f32()
                        ))
                    }));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    return Err(refused.unwrap_or_else(|| {
                        scan_failed(
                            "The scanner code failed. Try again.",
                            format!("the scanner thread ended while {doing}"),
                        )
                    }));
                }
            }
        }
    }
}

fn check_device(device_id: &str) -> Result<(), AppError> {
    if device_id.trim().is_empty() {
        return Err(invalid("Choose a scanner.", "empty device id"));
    }
    Ok(())
}

impl ScannerSource for CoolscanSource {
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, AppError> {
        if self.shared.is_busy() {
            return self.last_known();
        }
        let shared = Arc::clone(&self.shared);
        let (found, listed) = mpsc::channel();
        std::thread::Builder::new()
            .name("scanner-list".into())
            .spawn(move || {
                // Another listing, or a unit being opened, is waited out rather than disturbed
                let units = {
                    let _probing = lock(&shared.probe);
                    (!shared.is_busy()).then(|| shared.bus.list())
                };
                // Nobody listens after the time limit
                let _ = found.send(units);
            })
            .map_err(|err| {
                AppError::new(ErrorCode::Internal, "The scanners could not be listed.")
                    .with_details(err.to_string())
            })?;
        let units = match listed.recv_timeout(self.limits.step) {
            Ok(Some(units)) => units,
            Ok(None) => return self.last_known(),
            Err(err) => return Err(silent(format!("listing the scanners: {err}"))),
        };
        let seen = units
            .iter()
            .map(|unit| format!("{} at {}", unit.name, unit.id))
            .collect::<Vec<_>>()
            .join(", ");
        let any = !units.is_empty();
        let devices: Vec<DeviceInfo> = units
            .into_iter()
            .filter(|unit| !unit.held)
            .map(|unit| DeviceInfo {
                id: unit.id,
                name: unit.name,
            })
            .collect();
        lock(&self.shared.known).clone_from(&devices);
        match devices.is_empty() {
            false => Ok(devices),
            true if any => Err(held_elsewhere(seen)),
            true => Err(no_scanner("no scanner on the bus")),
        }
    }

    fn scan(
        &self,
        p: &ScanParams,
        on_frame: &mut dyn FnMut(u32, RawScan) -> Result<(), AppError>,
        progress: &dyn Fn(f32),
        cancel: &CancelToken,
    ) -> Result<(), AppError> {
        p.validate()?;
        cancel.check()?;
        progress(0.0);
        let (params, mode) = (p.clone(), self.exposure);
        self.run(
            cancel,
            move |worker| scan_frames(worker, &params, mode),
            on_frame,
            progress,
        )
    }

    fn preview(&self, device_id: &str, cancel: &CancelToken) -> Result<RollPreview, AppError> {
        check_device(device_id)?;
        let stopped = |err: AppError| match err.code {
            ErrorCode::Cancelled => {
                AppError::new(ErrorCode::Cancelled, "The preview was cancelled.")
            }
            _ => err,
        };
        cancel.check().map_err(stopped)?;
        let device = device_id.to_owned();
        self.run(
            cancel,
            move |worker| preview_roll(worker, &device),
            &mut |_, _| Ok(()),
            &|_| {},
        )
        .map_err(stopped)
    }

    fn eject(&self, device_id: &str) -> Result<(), AppError> {
        check_device(device_id)?;
        let device = device_id.to_owned();
        let result = self.run(
            &CancelToken::default(),
            move |worker| {
                worker.with_unit(&device, |worker, unit| {
                    worker.step("ejecting")?;
                    let no_eject = |said: String| {
                        Err(invalid(
                            "This film adapter cannot eject. Take the film out by hand.",
                            said,
                        ))
                    };
                    match unit.eject() {
                        // An empty scanner has nothing to give back
                        Ok(true) | Err(Fault::NoFilm(_)) => Ok(()),
                        Ok(false) => no_eject("the unit has no eject".into()),
                        Err(Fault::Refused(said)) => no_eject(said),
                        Err(fault) => worker.lift(Err(fault)),
                    }
                })
            },
            &mut |_, _| Ok(()),
            &|_| {},
        );
        // The film may have moved even when the eject failed
        self.shared.forget();
        lock(&self.shared.tops).clear();
        result
    }
}
