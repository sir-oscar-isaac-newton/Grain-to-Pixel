//! The roll-scan job (H-03): scans frames of a roll into the library, one at a time. Every frame the
//! scanner finishes is stored at once, the way an imported TIFF is (originals, hash, starting
//! recipe, thumbnail, catalog row), so a cancel or an error on frame k keeps frames 1 to k-1. The
//! scanner's own frame number is kept with each frame, so a scan can resume at the next one
//! ([`scan_resume_point`]) and the screen knows which frames are already there ([`scan_numbers`]).
//! The first scanned frame of a roll sets its film base, as any first frame does (L-10).
//!
//! The job's progress moves while a frame is being scanned: each frame has an equal slice of it,
//! the scanner's own progress fills the first [`SCAN_SHARE`] of that slice and storing the frame
//! the rest. The value never goes back.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use gtp_core::{AppError, ErrorCode, FrameId, ImportResult, Look, RollId, SkipReason, SkippedFile};
use gtp_ingest::{CancelToken, RawScan, ScanParams, ScannerSource};
use gtp_io::Tiff16;

use crate::jobs::{JobCtx, LibraryEvents};
use crate::services::counters;
use crate::services::import::{clean_up, report_roll_base, store_frame, FrameError, Planes, STEPS};
use crate::services::library::Library;
use crate::services::roll_balance::JobBalance;

/// The stage name reported while scanning.
pub const STAGE: &str = "scanning";
/// The part of a frame's slice of the progress that scanning it takes; storing it is the rest.
const SCAN_SHARE: f32 = 0.95;

/// The frame number a scan of `roll` should resume at: one after the highest scanner number among
/// its scanned frames, or 1 for a roll with none. Above 40 (the most a roll holds) the roll is done.
pub fn scan_resume_point(library: &Library, roll: RollId) -> Result<u32, AppError> {
    library.read(|c| c.get_roll(roll))?;
    let last = library.read(|c| c.last_scan_number(roll))?;
    Ok(last.map_or(1, |n| n + 1))
}

/// The scanner frame numbers already scanned into `roll`, each once and ascending.
pub fn scan_numbers(library: &Library, roll: RollId) -> Result<Vec<u32>, AppError> {
    library.read(|c| c.get_roll(roll))?;
    library.read(|c| c.scan_numbers(roll))
}

/// A frame the user moved: its number and the address along the film where it is to start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FramePosition {
    pub frame: u32,
    pub top: u32,
}

/// What the UI asks a scan to do: these frames of the roll (counted from 1, ascending) on
/// `device_id`. [`ScanRequest::params`] checks it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct ScanRequest {
    pub device_id: String,
    pub frames: Vec<u32>,
    pub dpi: u32,
    pub samples: u8,
    pub ir: bool,
    pub autofocus: bool,
    /// The frames that were moved; empty to scan them as the scanner finds them.
    pub positions: Vec<FramePosition>,
    /// The preview the positions were made on.
    pub preview_id: Option<u32>,
}

impl ScanRequest {
    /// The checked scan parameters; `InvalidInput` for a frame that is moved twice and for anything
    /// [`ScanParams::validate`] refuses.
    pub fn params(&self) -> Result<ScanParams, AppError> {
        let mut positions = BTreeMap::new();
        for moved in &self.positions {
            if positions.insert(moved.frame, moved.top).is_some() {
                return Err(AppError::new(
                    ErrorCode::InvalidInput,
                    "A frame can only be moved to one place.",
                )
                .with_details(format!("two positions for frame {}", moved.frame)));
            }
        }
        let params = ScanParams {
            device_id: self.device_id.clone(),
            frames: self.frames.clone(),
            dpi: self.dpi,
            samples: self.samples,
            ir: self.ir,
            autofocus: self.autofocus,
            positions,
            preview_id: self.preview_id,
        };
        params.validate()?;
        Ok(params)
    }
}

/// How a frame was scanned, kept with it as JSON.
fn scan_info(scan: &RawScan, ir: bool) -> String {
    let mut info = serde_json::json!({
        "device": scan.meta.device_id,
        "dpi": scan.dpi,
        "samples": scan.meta.samples,
        "autofocus": scan.meta.autofocus,
        "ir": ir,
    });
    if let Some(position) = scan.meta.position {
        info["position"] = serde_json::json!(position);
    }
    info.to_string()
}

/// Scans `params.frames` of `roll` with `scanner`, storing each frame as it completes. `look` is the
/// Starting look setting. The result lists the frames stored, like an import's. A cancel ends with
/// `Cancelled` and a scanner or storing error with that error; frames already stored stay.
pub fn scan_roll(
    library: &Library,
    roll: RollId,
    scanner: &dyn ScannerSource,
    params: &ScanParams,
    ctx: &JobCtx,
    events: &dyn LibraryEvents,
    look: Look,
) -> Result<ImportResult, AppError> {
    params.validate()?;
    let before = library.read(|c| c.get_roll(roll))?;
    let total = params.frame_count().max(1) as f32;
    // Rounding at a frame border, or a source that reports a frame as scanned only after it was
    // stored, must not pull the bar back: only a value above the highest so far is passed on. NaN
    // is above nothing.
    let highest = Cell::new(-1.0_f32);
    let report = |fraction: f32| {
        if fraction > highest.get() {
            highest.set(fraction);
            ctx.progress(STAGE, fraction);
        }
    };
    let stored = Cell::new(0_u32);
    let mut result = ImportResult::default();
    let mut balance = JobBalance::default();

    // The scanner polls its own token: forward the job's cancel to it while the scan runs.
    let token = CancelToken::default();
    let finished = AtomicBool::new(false);
    let scanned = std::thread::scope(|scope| {
        scope.spawn(|| {
            while !finished.load(Ordering::SeqCst) {
                if ctx.is_cancelled() {
                    token.cancel();
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(25));
            }
        });
        let outcome = scanner.scan(
            params,
            &mut |number, scan| {
                ctx.check_cancelled()?;
                let started = Instant::now();
                let done = stored.get() as f32;
                let progress = |step: f32| {
                    report((done + SCAN_SHARE + (1.0 - SCAN_SHARE) * step / STEPS) / total);
                };
                progress(0.0);
                let frame_id = FrameId::new();
                match store_scan(library, roll, frame_id, number, &scan, ctx, look, &progress) {
                    Ok(estimate) => {
                        stored.set(stored.get() + 1);
                        result.frames.push(frame_id);
                        balance.record(frame_id, estimate);
                        counters::count_import(library);
                        result
                            .frame_ms
                            .push(u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX));
                        events.library_changed(Some(roll));
                        Ok(())
                    }
                    Err(err) => {
                        clean_up(library, roll, frame_id);
                        Err(err)
                    }
                }
            },
            // The scanner counts from 0 to 1 over all the frames. What is left of that after the
            // stored frames is its way through the frame it is on.
            &|share| {
                let done = stored.get() as f32;
                let frame = (share * total - done).clamp(0.0, 1.0);
                report((done + SCAN_SHARE * frame) / total);
            },
            &token,
        );
        finished.store(true, Ordering::SeqCst);
        outcome
    });
    // The roll's colour balance is settled after a cancelled or failed scan too, so the frames it
    // stored agree with the roll.
    let settled = balance.finish(library, roll);
    if let Err(err) = scanned {
        if err.code != ErrorCode::Cancelled {
            counters::count_scan_failed(library);
        }
        if let Ok(settled) = settled {
            settled.drop_thumbnails(library);
            if !settled.rebalanced.is_empty() {
                events.library_changed(Some(roll));
            }
        }
        return Err(err);
    }
    settled?.report(&mut result);
    ctx.progress(STAGE, 1.0);
    report_roll_base(library, &before, &mut result)?;
    Ok(result)
}

/// Stores one scanned frame; a frame that could not be stored stops the scan (a scan has no file
/// to skip), with the reason in the error.
#[allow(clippy::too_many_arguments)]
fn store_scan(
    library: &Library,
    roll: RollId,
    frame_id: FrameId,
    number: u32,
    scan: &RawScan,
    ctx: &JobCtx,
    look: Look,
    progress: &dyn Fn(f32),
) -> Result<Option<[f32; 3]>, AppError> {
    let rgb = Tiff16 {
        width: scan.width,
        height: scan.height,
        channels: 3,
        data: scan.rgb16.clone(),
    };
    let ir = scan.ir16.as_ref().map(|plane| Tiff16 {
        width: scan.width,
        height: scan.height,
        channels: 1,
        data: plane.clone(),
    });
    let name = format!("scanner frame {number}");
    let info = scan_info(scan, ir.is_some());
    let stored = store_frame(
        library,
        roll,
        frame_id,
        &Planes {
            rgb: &rgb,
            ir: ir.as_ref(),
            picked_scan: Path::new(&name),
            picked_ir: None,
        },
        ctx,
        look,
        progress,
        Some((number, &info)),
    );
    match stored {
        Ok((_, estimate)) => Ok(estimate),
        Err(FrameError::Stop(err)) => Err(err),
        Err(FrameError::Skip(SkippedFile {
            reason, details, ..
        })) => Err(AppError::new(
            ErrorCode::ScanFailed,
            format!(
                "Frame {number} could not be stored ({}).",
                skip_text(reason)
            ),
        )
        .with_details(details.unwrap_or_default())),
    }
}

fn skip_text(reason: SkipReason) -> &'static str {
    match reason {
        SkipReason::VerifyFailed => "it read back different",
        SkipReason::Unreadable => "it could not be read back",
        _ => "it was refused",
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gtp_core::testing::synthetic::{self, Params, Pattern};
    use gtp_core::{JobId, JobResult};
    use gtp_ingest::{
        DeviceInfo, FixtureSource, RollPreview, ScanMeta, ScanPosition, FIXTURE_DEVICE_ID,
    };
    use gtp_io::{from_f32_linear, merge_rgbi, write_tiff16, Compression};

    use super::*;
    use crate::jobs::JobSink;
    use crate::services::roll_frame::{roll_create, RollInput};
    use crate::services::testkit::TempDir;

    #[derive(Default)]
    struct Events {
        changed: Mutex<u32>,
    }

    impl LibraryEvents for Events {
        fn library_changed(&self, _: Option<RollId>) {
            *self.changed.lock().unwrap() += 1;
        }
    }

    struct Setup {
        library: Library,
        roll: RollId,
        source: FixtureSource,
        /// Last, so the folder goes after the library has closed its database.
        _temp: TempDir,
    }

    impl Setup {
        /// A library with one roll, and a fixture folder of `frames` synthetic negatives with
        /// infrared (as 4-channel files).
        fn new(label: &str, frames: u32) -> Self {
            let temp = TempDir::new(&format!("scan-{label}"));
            let dir = temp.path().to_owned();
            let library = Library::create(&dir.join("lib"), "Scans").unwrap();
            let roll = roll_create(
                &library,
                RollInput {
                    name: "Roll".into(),
                    ..RollInput::default()
                },
            )
            .unwrap()
            .id;
            let fixtures = dir.join("fixtures");
            std::fs::create_dir_all(&fixtures).unwrap();
            for n in 1..=frames {
                let s = synthetic::negative(
                    u64::from(n),
                    &Params {
                        width: 200,
                        height: 140,
                        rebate: [10; 4],
                        pattern: Pattern::Blobs,
                        with_ir: true,
                        dust_specks: 2,
                        ..Params::default()
                    },
                )
                .unwrap();
                let tiff = merge_rgbi(
                    &from_f32_linear(&s.image),
                    &from_f32_linear(s.ir.as_ref().unwrap()),
                )
                .unwrap();
                write_tiff16(
                    &fixtures.join(format!("{n:04}.tif")),
                    &tiff,
                    Compression::None,
                )
                .unwrap();
            }
            Self {
                source: FixtureSource::new(&fixtures),
                library,
                roll,
                _temp: temp,
            }
        }

        fn scan(
            &self,
            frames: impl IntoIterator<Item = u32>,
            ctx: &JobCtx,
        ) -> Result<ImportResult, AppError> {
            scan_roll(
                &self.library,
                self.roll,
                &self.source,
                &ScanParams::new(FIXTURE_DEVICE_ID, frames),
                ctx,
                &Events::default(),
                Look::Neutral,
            )
        }

        fn frames(&self) -> Vec<gtp_core::Frame> {
            self.library.read(|c| c.list_frames(self.roll)).unwrap()
        }
    }

    /// One thing a scripted scanner does.
    enum Act {
        /// Reports this share of the whole scan.
        Says(f32),
        /// Hands over the next frame.
        Frame,
        /// Ends the scan with this error.
        Fails(ErrorCode),
    }

    /// A scanner that follows a script, to report progress from inside a frame.
    struct Scripted {
        scan: RawScan,
        script: Vec<Act>,
    }

    impl ScannerSource for Scripted {
        fn list_devices(&self) -> Result<Vec<DeviceInfo>, AppError> {
            Ok(Vec::new())
        }

        fn scan(
            &self,
            p: &ScanParams,
            on_frame: &mut dyn FnMut(u32, RawScan) -> Result<(), AppError>,
            progress: &dyn Fn(f32),
            _: &CancelToken,
        ) -> Result<(), AppError> {
            let mut frames = p.frames.iter().copied();
            for act in &self.script {
                match act {
                    Act::Says(share) => progress(*share),
                    Act::Frame => {
                        on_frame(frames.next().unwrap(), self.scan.clone())?;
                    }
                    Act::Fails(code) => return Err(AppError::new(*code, "scripted")),
                }
            }
            Ok(())
        }

        fn preview(&self, _: &str, _: &CancelToken) -> Result<RollPreview, AppError> {
            Err(AppError::new(ErrorCode::ScannerUnavailable, "scripted"))
        }

        fn eject(&self, _: &str) -> Result<(), AppError> {
            Ok(())
        }
    }

    /// Keeps the fractions a job reports.
    #[derive(Default)]
    struct Fractions(Mutex<Vec<f32>>);

    impl JobSink for Fractions {
        fn progress(&self, _: JobId, stage: &str, fraction: f32) {
            assert_eq!(stage, STAGE);
            self.0.lock().unwrap().push(fraction);
        }
        fn done(&self, _: JobId, _: JobResult) {}
        fn error(&self, _: JobId, _: AppError) {}
    }

    /// The progress of a scan of `frames` with a scanner that follows `script`.
    fn progress_of(
        label: &str,
        frames: impl IntoIterator<Item = u32>,
        script: Vec<Act>,
    ) -> Vec<f32> {
        let s = Setup::new(label, 1);
        let mut picture = None;
        s.source
            .scan(
                &ScanParams::new(FIXTURE_DEVICE_ID, 1..=1),
                &mut |_, scan| {
                    picture = Some(scan);
                    Ok(())
                },
                &|_| {},
                &CancelToken::default(),
            )
            .unwrap();
        let scanner = Scripted {
            scan: picture.unwrap(),
            script,
        };
        let seen = Arc::new(Fractions::default());
        let (ctx, _) = JobCtx::standalone_with(seen.clone());
        // A scripted failure is part of some tests: only the progress is looked at here.
        let _ = scan_roll(
            &s.library,
            s.roll,
            &scanner,
            &ScanParams::new(FIXTURE_DEVICE_ID, frames),
            &ctx,
            &Events::default(),
            Look::Neutral,
        );
        let fractions = seen.0.lock().unwrap().clone();
        fractions
    }

    #[track_caller]
    fn assert_close(got: &[f32], expected: &[f32]) {
        assert!(
            got.len() == expected.len()
                && got.iter().zip(expected).all(|(a, b)| (a - b).abs() < 1e-4),
            "{got:?} is not {expected:?}"
        );
    }

    #[test]
    fn progress_moves_inside_a_frame_never_goes_back_and_ends_at_1() {
        use Act::{Frame, Says};
        let got = progress_of(
            "progress",
            1..=2,
            vec![
                Says(0.0),
                Says(0.25),
                // All of frame 1 is reported before it is handed over
                Says(0.5),
                Says(f32::NAN),
                Says(0.1),
                Frame,
                // and again once it is stored
                Says(0.5),
                Says(0.75),
                Frame,
                Says(1.0),
            ],
        );
        // Each frame: 0.475 for the scan, then 0.025 for storing it
        assert_close(
            &got,
            &[0.0, 0.2375, 0.475, 0.4875, 0.5, 0.7375, 0.975, 0.9875, 1.0],
        );
    }

    #[test]
    fn progress_of_a_resumed_scan_starts_at_0() {
        use Act::{Frame, Says};
        let got = progress_of(
            "progress-resumed",
            3..=5,
            vec![Says(0.0), Says(1.0 / 6.0), Frame, Frame, Frame],
        );
        assert_close(&got[..2], &[0.0, 0.95 / 6.0]);
        assert_eq!(got.last(), Some(&1.0));
        assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
    }

    #[test]
    fn progress_of_a_list_with_gaps_counts_places_not_frame_numbers() {
        use Act::{Frame, Says};
        let got = progress_of(
            "progress-gaps",
            [2, 7, 9],
            vec![
                Says(0.0),
                Says(1.0 / 6.0),
                Frame,
                Says(0.5),
                Frame,
                Says(5.0 / 6.0),
                Frame,
                Says(1.0),
            ],
        );
        assert_close(&got[..2], &[0.0, 0.95 / 6.0]);
        assert_eq!(got.last(), Some(&1.0));
        assert!(got.iter().all(|f| *f <= 1.0), "{got:?}");
        assert!(got.windows(2).all(|w| w[0] < w[1]), "{got:?}");
    }

    #[test]
    fn progress_of_a_failed_or_cancelled_scan_does_not_jump_to_1() {
        use Act::{Fails, Frame, Says};
        // Everything was reported scanned, but the frame never came
        let failed = progress_of(
            "progress-failed",
            1..=1,
            vec![Says(0.25), Says(1.0), Fails(ErrorCode::ScanFailed)],
        );
        assert_close(&failed, &[0.2375, 0.95]);

        let cancelled = progress_of(
            "progress-cancelled",
            1..=2,
            vec![Frame, Says(0.75), Fails(ErrorCode::Cancelled)],
        );
        assert_eq!(cancelled.last(), Some(&0.7375), "{cancelled:?}");
    }

    #[test]
    fn every_frame_is_stored_with_originals_hash_thumbnail_and_row() {
        let s = Setup::new("all", 3);
        let (ctx, _) = JobCtx::standalone();
        let events = Events::default();
        let result = scan_roll(
            &s.library,
            s.roll,
            &s.source,
            &ScanParams::new(FIXTURE_DEVICE_ID, 1..=3),
            &ctx,
            &events,
            Look::Neutral,
        )
        .unwrap();
        assert_eq!(result.frames.len(), 3);
        assert_eq!(result.frame_ms.len(), 3);
        assert_eq!(*events.changed.lock().unwrap(), 3);
        for id in &result.frames {
            let frame = s.library.read(|c| c.get_frame(*id)).unwrap();
            assert_eq!((frame.width, frame.height), (200, 140));
            assert!(frame.has_ir);
            let sources = s.library.read(|c| c.sources_of(*id)).unwrap();
            assert_eq!(sources.len(), 2, "scan and infrared");
            for source in sources {
                assert_eq!(source.sha256.len(), 64);
                assert!(s
                    .library
                    .resolve(Path::new(&source.rel_path))
                    .unwrap()
                    .is_file());
            }
            assert!(s.library.read(|c| c.load_recipe(*id)).unwrap().is_some());
            assert!(crate::services::roll_frame::frame_thumbnail(&s.library, *id).is_ok());
        }
        let counted = counters::read(&s.library).unwrap();
        assert_eq!(counted.frames_imported, 3);
        assert_eq!(counters::read(&s.library).unwrap().scans_failed, 0);
    }

    #[test]
    fn the_roll_film_base_comes_from_the_first_scanned_frame() {
        let s = Setup::new("base", 2);
        assert!(s
            .library
            .read(|c| c.get_roll(s.roll))
            .unwrap()
            .film_base_rgb
            .is_none());
        let (ctx, _) = JobCtx::standalone();
        s.scan(1..=1, &ctx).unwrap();
        let roll = s.library.read(|c| c.get_roll(s.roll)).unwrap();
        assert!(roll.film_base_rgb.is_some());
    }

    #[test]
    fn a_scanner_job_gives_the_roll_one_balance_and_a_cancelled_one_leaves_it_consistent() {
        let axes = |s: &Setup, id: FrameId| {
            let r = s.library.read(|c| c.load_recipe(id)).unwrap().unwrap();
            [r.color.red_cyan, r.color.green_magenta, r.color.blue_yellow]
        };
        let s = Setup::new("balance", 3);
        let (ctx, _) = JobCtx::standalone();
        let result = s.scan(1..=3, &ctx).unwrap();
        let balance = s
            .library
            .read(|c| c.get_roll(s.roll))
            .unwrap()
            .color_balance
            .expect("the scanned frames were judged");
        for id in &result.frames {
            assert_eq!(axes(&s, *id), balance);
        }
        assert!(result.warnings.is_empty());

        // Cancelled after the second of four frames: the two stored frames and the roll agree.
        let s = Setup::new("balance-cancel", 4);
        let (ctx, flag) = JobCtx::standalone();
        struct CancelOnSecond(crate::jobs::CancelFlag, Mutex<u32>);
        impl LibraryEvents for CancelOnSecond {
            fn library_changed(&self, _: Option<RollId>) {
                let mut n = self.1.lock().unwrap();
                *n += 1;
                if *n == 2 {
                    self.0.cancel();
                }
            }
        }
        let err = scan_roll(
            &s.library,
            s.roll,
            &s.source,
            &ScanParams::new(FIXTURE_DEVICE_ID, 1..=4),
            &ctx,
            &CancelOnSecond(flag, Mutex::new(0)),
            Look::Neutral,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);
        let balance = s
            .library
            .read(|c| c.get_roll(s.roll))
            .unwrap()
            .color_balance
            .expect("the two frames were judged");
        let frames = s.frames();
        assert_eq!(frames.len(), 2);
        for f in &frames {
            assert_eq!(axes(&s, f.id), balance);
            assert!(f.edited_at.is_none());
        }

        // Frames scanned later follow the roll's balance at once.
        let (ctx, _) = JobCtx::standalone();
        let rest = s.scan(3..=4, &ctx).unwrap();
        assert!(rest.rebalanced.is_empty());
        for id in &rest.frames {
            assert_eq!(axes(&s, *id), balance);
        }
    }

    #[test]
    fn a_cancel_after_frame_k_keeps_the_frames_up_to_k_and_resume_continues() {
        let s = Setup::new("cancel", 4);
        let (ctx, flag) = JobCtx::standalone();
        // Cancel as the second frame is announced to the library.
        struct CancelOnSecond(crate::jobs::CancelFlag, Mutex<u32>);
        impl LibraryEvents for CancelOnSecond {
            fn library_changed(&self, _: Option<RollId>) {
                let mut n = self.1.lock().unwrap();
                *n += 1;
                if *n == 2 {
                    self.0.cancel();
                }
            }
        }
        let events = CancelOnSecond(flag, Mutex::new(0));
        let err = scan_roll(
            &s.library,
            s.roll,
            &s.source,
            &ScanParams::new(FIXTURE_DEVICE_ID, 1..=4),
            &ctx,
            &events,
            Look::Neutral,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);
        assert_eq!(s.frames().len(), 2, "frames 1 and 2 stay");
        assert_eq!(scan_resume_point(&s.library, s.roll).unwrap(), 3);
        // Nothing of a half-stored frame is left on disk.
        let originals = s.library.resolve(Path::new("originals")).unwrap();
        let on_disk = std::fs::read_dir(originals.join(s.roll.to_string()))
            .map(|d| d.count())
            .unwrap_or(0);
        assert_eq!(on_disk, 2);
        assert_eq!(
            counters::read(&s.library).unwrap().scans_failed,
            0,
            "a cancel is not a failure"
        );

        // Resume at frame 3 with a fresh job: frames 3 and 4 arrive under their own numbers.
        let (ctx, _) = JobCtx::standalone();
        let rest = s.scan(3..=4, &ctx).unwrap();
        assert_eq!(rest.frames.len(), 2);
        assert_eq!(s.frames().len(), 4);
        assert_eq!(scan_resume_point(&s.library, s.roll).unwrap(), 5);
    }

    #[test]
    fn a_scanner_error_on_frame_k_keeps_the_frames_before_it_and_is_counted() {
        // The fourth file of the folder is no picture, so frame 4 fails when it is reached.
        let s = Setup::new("error", 3);
        std::fs::write(s.source.dir().join("0004.tif"), b"not a picture").unwrap();
        let (ctx, _) = JobCtx::standalone();
        s.scan(1..=4, &ctx).unwrap_err();
        assert_eq!(s.frames().len(), 3);
        assert_eq!(scan_resume_point(&s.library, s.roll).unwrap(), 4);
        assert_eq!(counters::read(&s.library).unwrap().scans_failed, 1);
    }

    #[test]
    fn a_storing_error_stops_the_scan_and_leaves_no_files_for_that_frame() {
        let s = Setup::new("store", 3);
        let (ctx, _) = JobCtx::standalone();
        // A read-only library cannot store: the first frame fails to be recorded.
        let originals = s.library.resolve(Path::new("originals")).unwrap();
        std::fs::create_dir_all(&originals).unwrap();
        // A file where the roll's folder should be makes writing the frame's originals fail.
        std::fs::write(originals.join(s.roll.to_string()), b"in the way").unwrap();
        let err = s.scan(1..=3, &ctx).unwrap_err();
        assert!(
            matches!(err.code, ErrorCode::Io | ErrorCode::ScanFailed),
            "{err:?}"
        );
        assert!(s.frames().is_empty());
        assert_eq!(scan_resume_point(&s.library, s.roll).unwrap(), 1);
    }

    #[test]
    fn the_resume_point_starts_at_1_needs_the_roll_and_follows_the_last_scanned_number() {
        let s = Setup::new("resume", 2);
        assert_eq!(scan_resume_point(&s.library, s.roll).unwrap(), 1);
        let err = scan_resume_point(&s.library, RollId::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let (ctx, _) = JobCtx::standalone();
        s.scan(2..=2, &ctx).unwrap();
        assert_eq!(
            scan_resume_point(&s.library, s.roll).unwrap(),
            3,
            "frame 2 was scanned alone: the next is 3"
        );
    }

    #[test]
    fn the_scanned_numbers_are_those_of_the_roll_and_a_gapped_list_keeps_its_own() {
        let s = Setup::new("numbers", 4);
        assert!(scan_numbers(&s.library, s.roll).unwrap().is_empty());
        let (ctx, _) = JobCtx::standalone();
        assert_eq!(s.scan([2, 4], &ctx).unwrap().frames.len(), 2);
        let (ctx, _) = JobCtx::standalone();
        s.scan([1, 4], &ctx).unwrap();
        assert_eq!(scan_numbers(&s.library, s.roll).unwrap(), [1, 2, 4]);
        let err = scan_numbers(&s.library, RollId::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn where_a_frame_lay_is_kept_with_it_only_when_the_scanner_says() {
        let mut scan = RawScan {
            width: 1,
            height: 1,
            rgb16: vec![0; 3],
            ir16: None,
            dpi: 4000,
            meta: ScanMeta {
                device_id: "d".into(),
                samples: 1,
                autofocus: false,
                position: None,
            },
        };
        let info = |scan: &RawScan| -> serde_json::Value {
            serde_json::from_str(&scan_info(scan, false)).unwrap()
        };
        assert!(info(&scan).get("position").is_none());
        scan.meta.position = Some(ScanPosition {
            found: 1_000,
            asked: Some(1_200),
            scanned: 1_235,
        });
        assert_eq!(
            info(&scan)["position"],
            serde_json::json!({"found": 1000, "asked": 1200, "scanned": 1235})
        );
    }

    #[test]
    fn a_request_becomes_checked_parameters() {
        let ok = ScanRequest {
            device_id: "usb:1".into(),
            frames: vec![2, 3, 5],
            dpi: 2000,
            samples: 4,
            ir: false,
            autofocus: true,
            positions: vec![FramePosition {
                frame: 3,
                top: 9_000,
            }],
            preview_id: Some(7),
        };
        let p = ok.params().unwrap();
        assert_eq!(
            (p.frames, p.dpi, p.samples, p.ir, p.autofocus),
            (vec![2, 3, 5], 2000, 4, false, true)
        );
        assert_eq!(p.positions, BTreeMap::from([(3, 9_000)]));
        assert_eq!(p.preview_id, Some(7));
        let moved = |frames: &[u32]| {
            frames
                .iter()
                .map(|&frame| FramePosition { frame, top: 9_000 })
                .collect()
        };
        for bad in [
            ScanRequest {
                frames: vec![],
                ..ok.clone()
            },
            ScanRequest {
                frames: vec![0, 3],
                ..ok.clone()
            },
            ScanRequest {
                frames: vec![3, 41],
                ..ok.clone()
            },
            ScanRequest {
                frames: vec![5, 3],
                ..ok.clone()
            },
            ScanRequest {
                positions: moved(&[3, 3]),
                ..ok.clone()
            },
            ScanRequest {
                positions: moved(&[4]),
                ..ok.clone()
            },
            ScanRequest {
                preview_id: None,
                ..ok.clone()
            },
            ScanRequest {
                dpi: 300,
                ..ok.clone()
            },
            ScanRequest {
                samples: 3,
                ..ok.clone()
            },
            ScanRequest {
                device_id: String::new(),
                ..ok.clone()
            },
        ] {
            assert_eq!(
                bad.params().unwrap_err().code,
                ErrorCode::InvalidInput,
                "{bad:?}"
            );
        }
    }

    #[test]
    fn bad_parameters_and_a_missing_roll_are_refused_before_any_scan() {
        let s = Setup::new("bad", 1);
        let (ctx, _) = JobCtx::standalone();
        let bad = ScanParams::new("", 1..=1);
        let err = scan_roll(
            &s.library,
            s.roll,
            &s.source,
            &bad,
            &ctx,
            &Events::default(),
            Look::Neutral,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        let err = scan_roll(
            &s.library,
            RollId::new(),
            &s.source,
            &ScanParams::new(FIXTURE_DEVICE_ID, 1..=1),
            &ctx,
            &Events::default(),
            Look::Neutral,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }
}
