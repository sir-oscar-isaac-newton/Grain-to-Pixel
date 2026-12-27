//! The roll preview (H-12): the scanner's framing thumbnail of the whole roll, turned into a
//! positive for the contact sheet. The scanner shows the negative as it lies; the film base, the
//! inversion and the levels are the ones the pipeline uses for any frame, found automatically on the
//! strip. The frames are not cut apart here: the strip comes back whole with where the scanner
//! found each frame and column ([`RollFraming`]), so the view can lay boxes over it and move them.
//!
//! Also who has the scanner ([`ScannerService`]): a preview, an eject (H-28) and the start of a scan
//! job each take it under one lock, so no two of them can start at the same instant.

use std::sync::{Mutex, MutexGuard, PoisonError};

use gtp_core::recipe::{Crop, OutputSpace};
use gtp_core::{AppError, ErrorCode, FrameKind};
use gtp_ingest::{CancelToken, RollFraming, RollPreview, ScannerSource};
use gtp_io::{encode_jpeg_bytes, to_f32_linear, Tiff16};
use serde::Serialize;

use crate::pipeline::{analyze_with, render, PipelineInput, RenderTarget};

/// The JPEG quality of the strip.
pub const STRIP_JPEG_QUALITY: u8 = 85;

/// The roll as the contact sheet shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RollPreviewImage {
    /// How many frames the scanner found.
    pub frame_count: u32,
    /// The distance between the starts of two frames on the strip if they are evenly spaced: the
    /// strip's width divided by the frame count, in strip pixels.
    pub pitch: f32,
    pub strip_width: u32,
    pub strip_height: u32,
    /// The strip as a positive, sRGB, JPEG.
    pub strip_jpeg: Vec<u8>,
    /// Where the frames lie, to move them; `None` where the scanner cannot.
    pub framing: Option<RollFraming>,
}

/// Turns the scanner's strip into a positive JPEG with its pitch. `InvalidInput` for a strip with
/// no pixels or a frame count of 0.
pub fn make_preview(preview: &RollPreview) -> Result<RollPreviewImage, AppError> {
    let strip = &preview.strip;
    let samples = (strip.width as usize) * (strip.height as usize) * 3;
    if strip.width == 0 || strip.height == 0 || strip.rgb16.len() != samples {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The roll thumbnail is empty or damaged.",
        )
        .with_details(format!("{} x {}", strip.width, strip.height)));
    }
    if preview.frame_count == 0 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The scanner found no frames on the roll.",
        ));
    }
    let linear = to_f32_linear(&Tiff16 {
        width: strip.width,
        height: strip.height,
        channels: 3,
        data: strip.rgb16.clone(),
    })?;
    let input = PipelineInput {
        rgb: std::sync::Arc::new(linear),
        ir: None,
        film_base: None,
        film_base_trusted: false,
        light: None,
        full_long_edge: None,
        kind: FrameKind::ScanRgbIr,
    };
    // The automatic recipe over the whole strip: its base and levels, but no crop (the strip is the
    // whole roll, rebate and all).
    let mut recipe = analyze_with(&input, None)?.auto_recipe;
    recipe.geometry.crop = Crop::default();
    let image = render(
        &input,
        &recipe,
        RenderTarget::Preview {
            max_edge: strip.width.max(strip.height),
        },
    )?;
    let strip_jpeg = encode_jpeg_bytes(&image, OutputSpace::Srgb, STRIP_JPEG_QUALITY, None)?;
    Ok(RollPreviewImage {
        frame_count: preview.frame_count,
        pitch: strip.width as f32 / preview.frame_count as f32,
        strip_width: image.width,
        strip_height: image.height,
        strip_jpeg,
        framing: preview.framing.clone(),
    })
}

/// What the scanner is doing outside a scan job. A scan job is the job manager's to tell.
#[derive(Default)]
enum Activity {
    #[default]
    Idle,
    Previewing(CancelToken),
    Ejecting,
}

/// The scanner is taken until this is dropped, also when the scanner code panics.
struct Claim<'a>(&'a ScannerService);

impl Drop for Claim<'_> {
    fn drop(&mut self) {
        *self.0.lock() = Activity::Idle;
    }
}

fn busy(message: &str) -> AppError {
    AppError::new(ErrorCode::ScannerUnavailable, message)
}

/// Gives the scanner to one thing at a time: a roll preview (which it can stop), an eject, or the
/// start of a scan job. `scan_runs` says whether a scan job runs; it is asked with the lock held.
/// The lock is not held while the scanner previews or ejects.
#[derive(Default)]
pub struct ScannerService {
    activity: Mutex<Activity>,
}

impl ScannerService {
    fn lock(&self) -> MutexGuard<'_, Activity> {
        self.activity.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The lock, if the scanner is free; `ScannerUnavailable` with what it is busy with if not.
    fn free(&self, scan_runs: impl FnOnce() -> bool) -> Result<MutexGuard<'_, Activity>, AppError> {
        let activity = self.lock();
        match *activity {
            Activity::Previewing(_) => Err(busy("The scanner is busy with a roll preview.")),
            Activity::Ejecting => Err(busy(
                "The scanner is ejecting the film. Try again in a moment.",
            )),
            Activity::Idle if scan_runs() => Err(busy("The scanner is busy with a scan.")),
            Activity::Idle => Ok(activity),
        }
    }

    fn claim(
        &self,
        activity: Activity,
        scan_runs: impl FnOnce() -> bool,
    ) -> Result<Claim<'_>, AppError> {
        *self.free(scan_runs)? = activity;
        Ok(Claim(self))
    }

    /// Runs `start`, which starts a scan job, while nothing else can take the scanner.
    pub fn start_scan<T>(
        &self,
        scan_runs: impl FnOnce() -> bool,
        start: impl FnOnce() -> Result<T, AppError>,
    ) -> Result<T, AppError> {
        let _free = self.free(scan_runs)?;
        start()
    }

    /// Previews the roll in `device_id`. `ScannerUnavailable` when the scanner is busy.
    pub fn preview(
        &self,
        scanner: &dyn ScannerSource,
        device_id: &str,
        scan_runs: impl FnOnce() -> bool,
    ) -> Result<RollPreviewImage, AppError> {
        let cancel = CancelToken::default();
        let _claim = self.claim(Activity::Previewing(cancel.clone()), scan_runs)?;
        scanner
            .preview(device_id, &cancel)
            .and_then(|preview| make_preview(&preview))
    }

    /// Ejects the film from `device_id`. `ScannerUnavailable` when the scanner is busy.
    pub fn eject(
        &self,
        scanner: &dyn ScannerSource,
        device_id: &str,
        scan_runs: impl FnOnce() -> bool,
    ) -> Result<(), AppError> {
        let _claim = self.claim(Activity::Ejecting, scan_runs)?;
        scanner.eject(device_id)
    }

    /// Stops the running preview; false when none is running. An eject cannot be stopped.
    pub fn cancel_preview(&self) -> bool {
        match &*self.lock() {
            Activity::Previewing(cancel) => {
                cancel.cancel();
                true
            }
            Activity::Idle | Activity::Ejecting => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::{self, Receiver, Sender};
    use std::sync::Arc;
    use std::time::Duration;

    use gtp_ingest::{RollStrip, ScanParams, FIXTURE_STRIP_HEIGHT};

    use super::*;

    /// A strip of `frames` negative-looking frames with orange rebate between them: bright rebate
    /// and darker, varied frames, as the scanner shows a roll.
    fn strip(frames: u32) -> RollPreview {
        let (fw, h) = (40u32, 24u32);
        let (w, mut data) = (frames * fw, Vec::new());
        for y in 0..h {
            for x in 0..w {
                let in_gap = x % fw < 4 || y < 2 || y >= h - 2;
                let base = [52_000u16, 36_000, 20_000];
                let pixel = if in_gap {
                    base
                } else {
                    let v = 0.35 + 0.4 * (((x * 7 + y * 3 + (x / fw) * 11) % 17) as f32 / 17.0);
                    base.map(|b| (f32::from(b) * v) as u16)
                };
                data.extend(pixel);
            }
        }
        RollPreview {
            frame_count: frames,
            framing: None,
            strip: RollStrip {
                width: w,
                height: h,
                rgb16: data,
            },
        }
    }

    fn decode(jpeg: &[u8]) -> (u32, u32, Vec<u8>) {
        let mut decoder = jpeg_decoder::Decoder::new(jpeg);
        let pixels = decoder.decode().unwrap();
        let info = decoder.info().unwrap();
        (u32::from(info.width), u32::from(info.height), pixels)
    }

    #[test]
    fn the_preview_is_the_whole_strip_as_a_positive_with_its_pitch() {
        let made = make_preview(&strip(6)).unwrap();
        assert_eq!(made.frame_count, 6);
        assert_eq!((made.strip_width, made.strip_height), (240, 24));
        assert_eq!(made.pitch, 40.0);
        assert_eq!(made.framing, None);
        let (w, h, pixels) = decode(&made.strip_jpeg);
        assert_eq!((w, h), (240, 24));
        // A negative's bright rebate is dark in the positive; its frames are lighter than it.
        let at = |x: usize, y: usize| {
            let i = (y * w as usize + x) * 3;
            f32::from(pixels[i]) + f32::from(pixels[i + 1]) + f32::from(pixels[i + 2])
        };
        assert!(
            at(1, 12) < at(20, 12),
            "{} against {}",
            at(1, 12),
            at(20, 12)
        );
    }

    #[test]
    fn a_pitch_that_does_not_divide_the_width_is_fractional() {
        let mut odd = strip(5);
        odd.frame_count = 7;
        let made = make_preview(&odd).unwrap();
        assert!((made.pitch - 200.0 / 7.0).abs() < 1e-4, "{}", made.pitch);
    }

    #[test]
    fn a_damaged_strip_or_no_frames_is_invalid_input() {
        let mut bad = strip(3);
        bad.strip.rgb16.pop();
        assert_eq!(
            make_preview(&bad).unwrap_err().code,
            ErrorCode::InvalidInput
        );
        let mut empty = strip(3);
        empty.frame_count = 0;
        assert_eq!(
            make_preview(&empty).unwrap_err().code,
            ErrorCode::InvalidInput
        );
        let mut flat = strip(3);
        flat.strip.height = 0;
        assert_eq!(
            make_preview(&flat).unwrap_err().code,
            ErrorCode::InvalidInput
        );
    }

    /// A scanner whose preview waits for a cancel.
    struct Waiting;

    impl ScannerSource for Waiting {
        fn list_devices(&self) -> Result<Vec<gtp_ingest::DeviceInfo>, AppError> {
            Ok(Vec::new())
        }
        fn scan(
            &self,
            _: &ScanParams,
            _: &mut dyn FnMut(u32, gtp_ingest::RawScan) -> Result<(), AppError>,
            _: &dyn Fn(f32),
            _: &CancelToken,
        ) -> Result<(), AppError> {
            Ok(())
        }
        fn preview(&self, _: &str, cancel: &CancelToken) -> Result<RollPreview, AppError> {
            while !cancel.is_cancelled() {
                std::thread::sleep(Duration::from_millis(10));
            }
            cancel.check().map(|()| strip(1))
        }
        fn eject(&self, _: &str) -> Result<(), AppError> {
            Ok(())
        }
    }

    /// What a [`Gated`] eject does once it is let go.
    #[derive(Clone, Copy)]
    enum Ends {
        Well,
        Failing,
        Panicking,
    }

    /// A scanner whose eject says that it has started and then waits to be let go.
    struct Gated {
        ends: Ends,
        started: Sender<()>,
        release: Mutex<Receiver<()>>,
    }

    /// A [`Gated`] scanner, where its eject says it has started, and what lets it go.
    fn gated(ends: Ends) -> (Gated, Receiver<()>, Sender<()>) {
        let (started, entered) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let scanner = Gated {
            ends,
            started,
            release: Mutex::new(released),
        };
        (scanner, entered, release)
    }

    impl ScannerSource for Gated {
        fn list_devices(&self) -> Result<Vec<gtp_ingest::DeviceInfo>, AppError> {
            Ok(Vec::new())
        }
        fn scan(
            &self,
            _: &ScanParams,
            _: &mut dyn FnMut(u32, gtp_ingest::RawScan) -> Result<(), AppError>,
            _: &dyn Fn(f32),
            _: &CancelToken,
        ) -> Result<(), AppError> {
            Ok(())
        }
        fn preview(&self, _: &str, _: &CancelToken) -> Result<RollPreview, AppError> {
            Ok(strip(1))
        }
        fn eject(&self, _: &str) -> Result<(), AppError> {
            self.started.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
            match self.ends {
                Ends::Well => Ok(()),
                Ends::Failing => Err(AppError::new(ErrorCode::ScanFailed, "jammed")),
                Ends::Panicking => panic!("the scanner code fails"),
            }
        }
    }

    /// The message with which a preview, an eject and a scan are each refused.
    fn refusals(service: &ScannerService, scan_runs: bool) -> [String; 3] {
        let runs = move || scan_runs;
        let preview = service.preview(&Waiting, "d", runs).unwrap_err();
        let eject = service.eject(&Waiting, "d", runs).unwrap_err();
        let scan = service
            .start_scan(runs, || -> Result<(), AppError> {
                panic!("a refused scan is not started")
            })
            .unwrap_err();
        [preview, eject, scan].map(|err| {
            assert_eq!(err.code, ErrorCode::ScannerUnavailable);
            err.message
        })
    }

    /// Starts a preview that runs until cancelled, and returns once the scanner is taken.
    fn previewing(
        service: &Arc<ScannerService>,
    ) -> std::thread::JoinHandle<Result<RollPreviewImage, AppError>> {
        let background = Arc::clone(service);
        let running = std::thread::spawn(move || background.preview(&Waiting, "d", || false));
        while matches!(*service.lock(), Activity::Idle) {
            std::thread::sleep(Duration::from_millis(5));
        }
        running
    }

    #[test]
    fn a_preview_takes_the_scanner_until_it_ends_or_is_cancelled() {
        let service = Arc::new(ScannerService::default());
        assert!(!service.cancel_preview(), "nothing to cancel");
        let running = previewing(&service);
        let busy = "The scanner is busy with a roll preview.";
        assert_eq!(refusals(&service, false), [busy; 3]);
        assert!(service.cancel_preview());
        assert_eq!(
            running.join().unwrap().unwrap_err().code,
            ErrorCode::Cancelled
        );
        // It is free again afterwards.
        assert!(!service.cancel_preview());
        assert_eq!(service.eject(&Waiting, "d", || false), Ok(()));
    }

    #[test]
    fn a_running_scan_keeps_the_scanner() {
        let service = ScannerService::default();
        let busy = "The scanner is busy with a scan.";
        assert_eq!(refusals(&service, true), [busy; 3]);
        assert_eq!(service.start_scan(|| false, || Ok(7)), Ok(7));
    }

    #[test]
    fn an_eject_takes_the_scanner_and_cannot_be_cancelled() {
        let service = ScannerService::default();
        let (scanner, entered, release) = gated(Ends::Well);
        std::thread::scope(|scope| {
            let ejecting = scope.spawn(|| service.eject(&scanner, "d", || false));
            entered.recv().unwrap();
            let busy = "The scanner is ejecting the film. Try again in a moment.";
            assert_eq!(refusals(&service, false), [busy; 3]);
            assert!(!service.cancel_preview(), "an eject is not a preview");
            release.send(()).unwrap();
            assert_eq!(ejecting.join().unwrap(), Ok(()));
        });
        assert!(service.preview(&scanner, "d", || false).is_ok());
    }

    #[test]
    fn an_eject_that_fails_or_panics_frees_the_scanner() {
        for ends in [Ends::Failing, Ends::Panicking] {
            let service = ScannerService::default();
            let (scanner, _entered, release) = gated(ends);
            release.send(()).unwrap();
            let failed = std::thread::scope(|scope| {
                scope
                    .spawn(|| service.eject(&scanner, "d", || false))
                    .join()
            });
            match ends {
                Ends::Panicking => assert!(failed.is_err()),
                _ => assert_eq!(failed.unwrap().unwrap_err().code, ErrorCode::ScanFailed),
            }
            assert!(service.preview(&scanner, "d", || false).is_ok());
        }
    }

    #[test]
    fn nothing_takes_the_scanner_while_a_scan_is_being_started() {
        let service = ScannerService::default();
        let scan_runs = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let other = service
                .start_scan(
                    || false,
                    || {
                        let other = scope.spawn(|| {
                            service.eject(&Waiting, "d", || scan_runs.load(Ordering::SeqCst))
                        });
                        // Long enough for an eject that did not wait to get through.
                        std::thread::sleep(Duration::from_millis(100));
                        scan_runs.store(true, Ordering::SeqCst);
                        Ok(other)
                    },
                )
                .unwrap();
            assert_eq!(
                other.join().unwrap().unwrap_err().message,
                "The scanner is busy with a scan."
            );
        });
    }

    #[test]
    fn a_fixture_roll_previews_through_the_service() {
        let temp = crate::services::testkit::TempDir::new("preview-fixture");
        let dir = temp.path();
        for n in 1..=3u32 {
            let tiff = Tiff16 {
                width: 60,
                height: 40,
                channels: 3,
                data: (0..60 * 40 * 3)
                    .map(|i| 10_000 + ((i * 37 + n * 1000) % 30_000) as u16)
                    .collect(),
            };
            gtp_io::write_tiff16(
                &dir.join(format!("{n:04}.tif")),
                &tiff,
                gtp_io::Compression::None,
            )
            .unwrap();
        }
        let source = gtp_ingest::FixtureSource::new(dir);
        let made = ScannerService::default()
            .preview(&source, gtp_ingest::FIXTURE_DEVICE_ID, || false)
            .unwrap();
        assert_eq!(made.frame_count, 3);
        assert_eq!(made.strip_height, FIXTURE_STRIP_HEIGHT);
        assert_eq!(made.pitch, 144.0);
        let framing = made.framing.expect("the fixture can move frames");
        assert_eq!(framing.frames.len(), 3);
        assert_eq!(framing.column_addresses.len(), made.strip_width as usize);
    }

    /// Previews a real thumbnail: `GTP_PREVIEW_STRIP=<tiff> GTP_PREVIEW_FRAMES=36`; writes the
    /// result to `roll-preview.jpg` in the temporary folder and prints where.
    #[test]
    #[ignore = "needs a real roll thumbnail (coolscan_roll preview --out writes strip.tif)"]
    fn a_real_thumbnail_becomes_a_positive_strip() {
        let (Some(path), Some(frames)) = (
            std::env::var_os("GTP_PREVIEW_STRIP"),
            std::env::var("GTP_PREVIEW_FRAMES")
                .ok()
                .and_then(|f| f.parse::<u32>().ok()),
        ) else {
            eprintln!("set GTP_PREVIEW_STRIP and GTP_PREVIEW_FRAMES; skipped");
            return;
        };
        let tiff =
            gtp_io::read_tiff16(std::path::Path::new(&path), &gtp_io::Limits::default()).unwrap();
        let made = make_preview(&RollPreview {
            frame_count: frames,
            framing: None,
            strip: RollStrip {
                width: tiff.width,
                height: tiff.height,
                rgb16: tiff.data,
            },
        })
        .unwrap();
        let out = std::env::temp_dir().join("roll-preview.jpg");
        std::fs::write(&out, &made.strip_jpeg).unwrap();
        eprintln!("{} (pitch {:.1})", out.display(), made.pitch);
    }
}
