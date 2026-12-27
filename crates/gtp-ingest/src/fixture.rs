//! A scanner that replays TIFF files, so scan jobs can be tested and the app run without the
//! LS-50 (`GTP_FAKE_HW=1`). Frame `n` of a scan is the `n`-th TIFF of the folder in file-name
//! order, so a scan that resumes at frame 5 gets the fifth file, as a real roll would.
//!
//! A scan with a separate `<name>_IR.tif` file or a 4-channel RGBI file also gets its infrared
//! plane; without either the frame has none.
//!
//! The preview also says where the frames lie on a made-up film, with addresses as uneven as the
//! LS-50's, so that moving frames works without the scanner. A moved frame is checked and recorded,
//! but its pixels are those of its file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use gtp_core::{AppError, ErrorCode};
use gtp_io::{read_tiff16, split_rgbi, Limits, Tiff16};

use crate::files::{scan_tiff_candidates, TiffCandidate};
use crate::scanner::{
    stale_positions, CancelToken, DeviceInfo, FoundFrame, RawScan, RollFraming, RollPreview,
    RollStrip, ScanMeta, ScanParams, ScanPosition, ScannerSource,
};

/// The height of the strip a [`FixtureSource`] previews, as nkscan's framing thumbnail has.
pub const FIXTURE_STRIP_HEIGHT: u32 = 96;

/// The id of the one device a [`FixtureSource`] lists.
pub const FIXTURE_DEVICE_ID: &str = "fixture";

/// The made-up film, in addresses along it, 4000 per inch: where the strip starts, how far apart
/// the frames lie and how long one is.
const FILM_ORIGIN: u32 = 322;
const FILM_PITCH: u32 = 6100;
const FRAME_LENGTH: u32 = 5959;

/// Where frame `index`, counted from 0, is found. Never evenly spaced, as on film.
fn found_top(index: usize) -> u32 {
    let uneven = [60, 83, 65, 101, 72];
    FILM_ORIGIN + FILM_PITCH * index as u32 + uneven[index % uneven.len()]
}

/// The address of column `x` of the `width` columns of frame `index`. The steps are uneven, some
/// are zero and none is backwards.
fn column_address(index: usize, x: usize, width: usize) -> u32 {
    // In half steps: the steps are 3, 1, 0, 4, 1 and 3, two on average
    let wobble: [i64; 6] = [0, 1, 0, -2, 0, -1];
    let halves = (2 * x as i64 + wobble[x % 6]).unsigned_abs();
    let along = halves * u64::from(FILM_PITCH) / (2 * width.max(1) as u64);
    FILM_ORIGIN + FILM_PITCH * index as u32 + along as u32
}

/// The framing of a strip whose frames are `widths` columns wide.
fn made_up_framing(preview_id: u32, widths: &[usize]) -> RollFraming {
    let column_addresses: Vec<u32> = widths
        .iter()
        .enumerate()
        .flat_map(|(index, &width)| (0..width).map(move |x| column_address(index, x, width)))
        .collect();
    let frames: Vec<FoundFrame> = (0..widths.len())
        .map(|index| FoundFrame {
            top: found_top(index),
            length: FRAME_LENGTH,
        })
        .collect();
    let last_bottom = frames.last().map_or(0, |f| f.top + f.length);
    let end = column_addresses
        .last()
        .map_or(last_bottom, |&last| last.max(last_bottom));
    RollFraming {
        preview_id,
        frames,
        column_addresses,
        first: FILM_ORIGIN,
        end,
    }
}

/// The previews of one folder: how many there were, and the last one while its film is in.
#[derive(Debug, Default)]
struct Previews {
    given: u32,
    current: Option<RollFraming>,
}

/// Replays the TIFF files of a folder as frames of a roll.
#[derive(Debug, Clone)]
pub struct FixtureSource {
    dir: PathBuf,
    /// Shared by the clones, as they are one scanner.
    previews: Arc<Mutex<Previews>>,
}

fn unavailable(message: &str, details: impl Into<String>) -> AppError {
    AppError::new(ErrorCode::ScannerUnavailable, message).with_details(details)
}

impl FixtureSource {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            dir: dir.into(),
            previews: Arc::default(),
        }
    }

    /// A lock is only poisoned by a panic, and what it guards is whole between any two statements.
    fn previews(&self) -> MutexGuard<'_, Previews> {
        self.previews.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where every frame asked for is found, asked to be and scanned. All refusals of positions
    /// come from here, before any scan.
    fn plan(&self, p: &ScanParams) -> Result<Vec<ScanPosition>, AppError> {
        let framing = match &self.previews().current {
            _ if p.positions.is_empty() => None,
            Some(framing) if p.preview_id == Some(framing.preview_id) => Some(framing.clone()),
            _ => return Err(stale_positions(format!("preview {:?}", p.preview_id))),
        };
        p.frames
            .iter()
            .map(|&number| {
                let found = found_top(number as usize - 1);
                let asked = p.positions.get(&number).copied();
                if let (Some(asked), Some(framing)) = (asked, &framing) {
                    let last = framing.end.saturating_sub(FRAME_LENGTH);
                    if !(framing.first..=last).contains(&asked) {
                        return Err(AppError::new(
                            ErrorCode::InvalidInput,
                            format!(
                                "Frame {number} would leave the film. Move it back onto the film."
                            ),
                        )
                        .with_details(format!("asked {asked}, from {} to {last}", framing.first)));
                    }
                }
                Ok(ScanPosition {
                    found,
                    asked,
                    scanned: asked.unwrap_or(found),
                })
            })
            .collect()
    }

    /// The folder the frames come from.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The frames of the folder in file-name order.
    fn frames(&self) -> Result<Vec<TiffCandidate>, AppError> {
        let entries = fs::read_dir(&self.dir).map_err(|err| {
            unavailable(
                "The fixture scanner has no folder of scans to replay.",
                format!("{}: {err}", self.dir.display()),
            )
        })?;
        let paths: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_file())
            .collect();
        Ok(scan_tiff_candidates(&paths).candidates)
    }

    /// Reads one frame; the infrared plane only when `params.ir` asks for it.
    fn load(
        &self,
        candidate: &TiffCandidate,
        p: &ScanParams,
        position: ScanPosition,
    ) -> Result<RawScan, AppError> {
        let failed = |message: &str, details: String| {
            AppError::new(ErrorCode::ScanFailed, message).with_details(details)
        };
        let limits = Limits::default();
        let image = read_tiff16(&candidate.scan, &limits)?;
        let (rgb, mut ir): (Tiff16, Option<Tiff16>) = match image.channels {
            3 => (image, None),
            4 => {
                let (rgb, ir) = split_rgbi(&image)?;
                (rgb, Some(ir))
            }
            channels => {
                return Err(failed(
                    "A fixture scan must be a colour TIFF.",
                    format!("{}: {channels} channels", candidate.scan.display()),
                ))
            }
        };
        if ir.is_none() {
            if let Some(path) = &candidate.ir {
                let plane = read_tiff16(path, &limits)?;
                if plane.channels != 1 || (plane.width, plane.height) != (rgb.width, rgb.height) {
                    return Err(failed(
                        "The infrared file does not match its scan.",
                        path.display().to_string(),
                    ));
                }
                ir = Some(plane);
            }
        }
        let ir16 = if p.ir {
            ir.map(|plane| plane.data)
        } else {
            None
        };
        Ok(RawScan {
            width: rgb.width,
            height: rgb.height,
            rgb16: rgb.data,
            ir16,
            dpi: p.dpi,
            meta: ScanMeta {
                device_id: p.device_id.clone(),
                samples: p.samples,
                autofocus: p.autofocus,
                position: Some(position),
            },
        })
    }
}

impl ScannerSource for FixtureSource {
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, AppError> {
        let frames = self.frames()?.len();
        Ok(vec![DeviceInfo {
            id: FIXTURE_DEVICE_ID.to_owned(),
            name: format!("Fixture scanner ({frames} frames)"),
        }])
    }

    fn scan(
        &self,
        p: &ScanParams,
        on_frame: &mut dyn FnMut(u32, RawScan) -> Result<(), AppError>,
        progress: &dyn Fn(f32),
        cancel: &CancelToken,
    ) -> Result<(), AppError> {
        p.validate()?;
        if p.device_id != FIXTURE_DEVICE_ID {
            return Err(unavailable(
                "That scanner is not connected.",
                p.device_id.clone(),
            ));
        }
        let available = self.frames()?;
        if let Some(frame) = p.frames.iter().find(|&&f| f as usize > available.len()) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                format!(
                    "The scanner found only {} frames on this roll.",
                    available.len()
                ),
            )
            .with_details(format!(
                "frame {frame} was asked for, {}",
                self.dir.display()
            )));
        }
        let plan = self.plan(p)?;
        let total = p.frame_count() as f32;
        progress(0.0);
        for (done, (&frame, position)) in p.frames.iter().zip(plan).enumerate() {
            cancel.check()?;
            let candidate = &available[frame as usize - 1];
            on_frame(frame, self.load(candidate, p, position)?)?;
            progress((done + 1) as f32 / total);
        }
        Ok(())
    }

    /// The frames of the folder shrunk to [`FIXTURE_STRIP_HEIGHT`] and laid side by side, as the
    /// scanner's thumbnail shows a roll.
    fn preview(&self, device_id: &str, cancel: &CancelToken) -> Result<RollPreview, AppError> {
        if device_id != FIXTURE_DEVICE_ID {
            return Err(unavailable("That scanner is not connected.", device_id));
        }
        let frames = self.frames()?;
        if frames.is_empty() {
            return Err(unavailable(
                "The fixture folder has no scans to preview.",
                self.dir.display().to_string(),
            ));
        }
        let limits = Limits::default();
        let mut pictures = Vec::new();
        for candidate in &frames {
            cancel.check()?;
            let image = read_tiff16(&candidate.scan, &limits)?;
            let rgb = if image.channels == 4 {
                split_rgbi(&image)?.0
            } else {
                image
            };
            pictures.push(shrink_to_height(&rgb, FIXTURE_STRIP_HEIGHT));
        }
        let height = FIXTURE_STRIP_HEIGHT as usize;
        let width: usize = pictures.iter().map(|p| p.0).sum();
        let mut rgb16 = vec![0u16; width * height * 3];
        let mut x0 = 0;
        for (w, data) in &pictures {
            for y in 0..height {
                let from = y * w * 3;
                let to = (y * width + x0) * 3;
                rgb16[to..to + w * 3].copy_from_slice(&data[from..from + w * 3]);
            }
            x0 += w;
        }
        let widths: Vec<usize> = pictures.iter().map(|p| p.0).collect();
        let mut previews = self.previews();
        previews.given += 1;
        let framing = made_up_framing(previews.given, &widths);
        previews.current = Some(framing.clone());
        Ok(RollPreview {
            frame_count: u32::try_from(frames.len()).unwrap_or(u32::MAX),
            framing: Some(framing),
            strip: RollStrip {
                width: u32::try_from(width).unwrap_or(u32::MAX),
                height: FIXTURE_STRIP_HEIGHT,
                rgb16,
            },
        })
    }

    /// There is no film to give back; the last preview is forgotten, as the scanner's would be.
    fn eject(&self, device_id: &str) -> Result<(), AppError> {
        if device_id != FIXTURE_DEVICE_ID {
            return Err(unavailable("That scanner is not connected.", device_id));
        }
        self.previews().current = None;
        Ok(())
    }
}

/// `image` shrunk to `height` rows by averaging, as (width, samples); the width keeps the aspect.
fn shrink_to_height(image: &Tiff16, height: u32) -> (usize, Vec<u16>) {
    let (sw, sh) = (image.width as usize, image.height as usize);
    let h = height as usize;
    let w = (sw * h / sh.max(1)).max(1);
    let mut out = vec![0u16; w * h * 3];
    for y in 0..h {
        let (y0, y1) = (y * sh / h, ((y + 1) * sh / h).max(y * sh / h + 1).min(sh));
        for x in 0..w {
            let (x0, x1) = (x * sw / w, ((x + 1) * sw / w).max(x * sw / w + 1).min(sw));
            for c in 0..3 {
                let mut sum = 0u64;
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        sum += u64::from(image.data[(yy * sw + xx) * 3 + c]);
                    }
                }
                let n = ((y1 - y0) * (x1 - x0)).max(1) as u64;
                out[(y * w + x) * 3 + c] = (sum / n) as u16;
            }
        }
    }
    (w, out)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use gtp_core::testing::synthetic::{self, Params, Pattern};
    use gtp_core::FrameId;
    use gtp_io::{from_f32_linear, merge_rgbi, write_tiff16, Compression};

    use super::*;

    const W: u32 = 60;
    const H: u32 = 40;

    /// A folder of synthetic scans: `0001.tif` plain RGB, `0002.tif` RGBI (4 channels), `0003.tif`
    /// RGB with a separate `0003_IR.tif`.
    struct Roll {
        dir: PathBuf,
    }

    impl Roll {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "gtp-fixture-{label}-{}-{}",
                std::process::id(),
                FrameId::new()
            ));
            fs::create_dir_all(&dir).unwrap();
            let roll = Self { dir };
            roll.scan("0001.tif", 1, false);
            roll.scan("0002.tif", 2, true);
            roll.scan("0003.tif", 3, false);
            let ir = Tiff16 {
                width: W,
                height: H,
                channels: 1,
                data: vec![40_000; (W * H) as usize],
            };
            write_tiff16(&roll.dir.join("0003_IR.tif"), &ir, Compression::None).unwrap();
            roll
        }

        fn scan(&self, name: &str, seed: u64, rgbi: bool) {
            let s = synthetic::negative(
                seed,
                &Params {
                    width: W,
                    height: H,
                    rebate: [4; 4],
                    pattern: Pattern::Blobs,
                    with_ir: rgbi,
                    ..Params::default()
                },
            )
            .unwrap();
            let rgb = from_f32_linear(&s.image);
            let tiff = match &s.ir {
                Some(ir) => merge_rgbi(&rgb, &from_f32_linear(ir)).unwrap(),
                None => rgb,
            };
            write_tiff16(&self.dir.join(name), &tiff, Compression::None).unwrap();
        }

        fn source(&self) -> FixtureSource {
            FixtureSource::new(&self.dir)
        }
    }

    impl Drop for Roll {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn params(frames: std::ops::RangeInclusive<u32>) -> ScanParams {
        ScanParams::new(FIXTURE_DEVICE_ID, frames)
    }

    /// Runs a scan and returns what arrived: the frame numbers, the scans, the progress values and
    /// the result.
    struct Run {
        frames: Vec<(u32, RawScan)>,
        progress: Vec<f32>,
        result: Result<(), AppError>,
    }

    fn run(source: &FixtureSource, p: &ScanParams, cancel: &CancelToken) -> Run {
        let frames = RefCell::new(Vec::new());
        let progress = RefCell::new(Vec::new());
        let result = source.scan(
            p,
            &mut |n, scan| {
                frames.borrow_mut().push((n, scan));
                Ok(())
            },
            &|f| progress.borrow_mut().push(f),
            cancel,
        );
        Run {
            frames: frames.into_inner(),
            progress: progress.into_inner(),
            result,
        }
    }

    fn numbers(run: &Run) -> Vec<u32> {
        run.frames.iter().map(|(n, _)| *n).collect()
    }

    #[test]
    fn frames_arrive_in_order_as_the_files_of_the_folder() {
        let roll = Roll::new("order");
        let out = run(&roll.source(), &params(1..=3), &CancelToken::default());
        assert!(out.result.is_ok());
        assert_eq!(numbers(&out), [1, 2, 3]);
        for (_, scan) in &out.frames {
            assert_eq!((scan.width, scan.height), (W, H));
            assert_eq!(scan.rgb16.len(), (W * H * 3) as usize);
            assert_eq!(scan.dpi, 4000);
            assert_eq!(scan.meta.device_id, FIXTURE_DEVICE_ID);
        }
        // Frame 1 is exactly the first file.
        let first = read_tiff16(&roll.dir.join("0001.tif"), &Limits::default()).unwrap();
        assert_eq!(out.frames[0].1.rgb16, first.data);
        assert_ne!(out.frames[0].1.rgb16, out.frames[1].1.rgb16);
    }

    #[test]
    fn the_infrared_plane_comes_from_a_fourth_channel_or_a_separate_file() {
        let roll = Roll::new("ir");
        let out = run(&roll.source(), &params(1..=3), &CancelToken::default());
        let ir: Vec<Option<usize>> = out
            .frames
            .iter()
            .map(|(_, s)| s.ir16.as_ref().map(Vec::len))
            .collect();
        let plane = Some((W * H) as usize);
        assert_eq!(ir, [None, plane, plane], "plain, RGBI, separate file");
        assert!(out.frames[2]
            .1
            .ir16
            .as_ref()
            .unwrap()
            .iter()
            .all(|v| *v == 40_000));

        let without = ScanParams {
            ir: false,
            ..params(1..=3)
        };
        let out = run(&roll.source(), &without, &CancelToken::default());
        assert!(
            out.frames.iter().all(|(_, s)| s.ir16.is_none()),
            "ir off drops the plane"
        );
    }

    #[test]
    fn a_scan_can_resume_at_a_later_frame() {
        let roll = Roll::new("resume");
        let out = run(&roll.source(), &params(2..=3), &CancelToken::default());
        assert_eq!(numbers(&out), [2, 3]);
        let second = read_tiff16(&roll.dir.join("0002.tif"), &Limits::default()).unwrap();
        let (rgb, _) = split_rgbi(&second).unwrap();
        assert_eq!(out.frames[0].1.rgb16, rgb.data);
    }

    #[test]
    fn progress_only_moves_forward_and_ends_at_one() {
        let roll = Roll::new("progress");
        let out = run(&roll.source(), &params(1..=3), &CancelToken::default());
        assert_eq!(out.progress.first(), Some(&0.0));
        assert_eq!(out.progress.last(), Some(&1.0));
        assert!(out.progress.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn a_frame_the_folder_does_not_have_stops_the_scan_before_the_first_frame() {
        let roll = Roll::new("short");
        let out = run(&roll.source(), &params(1..=5), &CancelToken::default());
        assert!(out.frames.is_empty() && out.progress.is_empty());
        let err = out.result.unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(err.message, "The scanner found only 3 frames on this roll.");
    }

    #[test]
    fn frames_of_a_list_with_gaps_come_in_order_with_their_files() {
        let roll = Roll::new("gaps");
        let p = ScanParams::new(FIXTURE_DEVICE_ID, [1, 3]);
        let out = run(&roll.source(), &p, &CancelToken::default());
        assert!(out.result.is_ok());
        assert_eq!(numbers(&out), [1, 3]);
        assert_eq!(out.progress, [0.0, 0.5, 1.0]);
        let third = read_tiff16(&roll.dir.join("0003.tif"), &Limits::default()).unwrap();
        assert_eq!(out.frames[1].1.rgb16, third.data);
    }

    fn framing_of(source: &FixtureSource) -> RollFraming {
        source
            .preview(FIXTURE_DEVICE_ID, &CancelToken::default())
            .unwrap()
            .framing
            .unwrap()
    }

    fn moved(framing: &RollFraming, frame: u32, top: u32) -> ScanParams {
        ScanParams {
            positions: [(frame, top)].into(),
            preview_id: Some(framing.preview_id),
            ..params(1..=3)
        }
    }

    fn positions(out: &Run) -> Vec<ScanPosition> {
        out.frames
            .iter()
            .filter_map(|(_, scan)| scan.meta.position)
            .collect()
    }

    #[test]
    fn the_preview_gives_uneven_addresses_for_every_column_and_uneven_tops() {
        let roll = Roll::new("framing");
        let preview = roll
            .source()
            .preview(FIXTURE_DEVICE_ID, &CancelToken::default())
            .unwrap();
        let framing = preview.framing.unwrap();
        let columns = &framing.column_addresses;
        assert_eq!(columns.len(), preview.strip.width as usize);
        let steps: Vec<u32> = columns.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(steps.contains(&0), "a plateau");
        assert!(steps.iter().any(|&s| s > 60), "a long step");
        let mean = (columns[columns.len() - 1] - columns[0]) / steps.len() as u32;
        assert!((40..=44).contains(&mean), "{mean}");

        let tops: Vec<u32> = framing.frames.iter().map(|f| f.top).collect();
        assert_eq!(tops.len(), 3);
        assert_ne!(tops[1] - tops[0], tops[2] - tops[1]);
        assert!(framing.first <= tops[0]);
        let bottom = |f: &FoundFrame| f.top + f.length;
        assert!(framing.frames.iter().all(|f| bottom(f) <= framing.end));
        assert!(framing.frames.windows(2).all(|w| bottom(&w[0]) <= w[1].top));
    }

    #[test]
    fn a_scan_records_where_each_frame_was_found_asked_and_scanned() {
        let roll = Roll::new("positions");
        let source = roll.source();
        let framing = framing_of(&source);
        // A clone is the same scanner
        let p = moved(&framing, 2, framing.frames[1].top + 50);
        let out = run(&source.clone(), &p, &CancelToken::default());
        assert!(out.result.is_ok(), "{:?}", out.result);
        let tops: Vec<u32> = framing.frames.iter().map(|f| f.top).collect();
        let as_found = |found| ScanPosition {
            found,
            asked: None,
            scanned: found,
        };
        assert_eq!(
            positions(&out),
            [
                as_found(tops[0]),
                ScanPosition {
                    found: tops[1],
                    asked: Some(tops[1] + 50),
                    scanned: tops[1] + 50,
                },
                as_found(tops[2]),
            ]
        );
    }

    #[test]
    fn positions_of_another_preview_or_of_an_ejected_film_are_refused() {
        let roll = Roll::new("stale");
        let source = roll.source();
        let first = framing_of(&source);
        let second = framing_of(&source);
        assert_ne!(first.preview_id, second.preview_id);
        let refused = |p: &ScanParams| {
            let out = run(&source, p, &CancelToken::default());
            assert!(out.frames.is_empty());
            let err = out.result.unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
            assert!(err.message.contains("Preview the roll again"));
        };
        refused(&moved(&first, 1, first.frames[0].top));
        let current = moved(&second, 1, second.frames[0].top);
        assert!(run(&source, &current, &CancelToken::default())
            .result
            .is_ok());
        source.eject(FIXTURE_DEVICE_ID).unwrap();
        refused(&current);
        // Nothing is moved, so nothing depends on a preview
        assert!(run(&source, &params(1..=1), &CancelToken::default())
            .result
            .is_ok());
    }

    #[test]
    fn a_frame_moved_off_the_film_is_refused_before_the_first_frame() {
        let roll = Roll::new("off");
        let source = roll.source();
        let framing = framing_of(&source);
        let last = framing.end - framing.frames[0].length;
        for top in [framing.first - 1, last + 1] {
            let out = run(&source, &moved(&framing, 3, top), &CancelToken::default());
            assert!(out.frames.is_empty(), "{top}");
            assert_eq!(out.result.unwrap_err().code, ErrorCode::InvalidInput);
        }
        for top in [framing.first, last] {
            let out = run(&source, &moved(&framing, 3, top), &CancelToken::default());
            assert!(out.result.is_ok(), "{top}");
        }
    }

    #[test]
    fn an_error_from_on_frame_stops_the_scan() {
        let roll = Roll::new("onframe");
        let mut seen = Vec::new();
        let result = roll.source().scan(
            &params(1..=3),
            &mut |n, _| {
                seen.push(n);
                if n == 2 {
                    Err(AppError::new(ErrorCode::Io, "disk full"))
                } else {
                    Ok(())
                }
            },
            &|_| {},
            &CancelToken::default(),
        );
        assert_eq!(seen, [1, 2], "nothing after the failing frame");
        assert_eq!(result.unwrap_err().code, ErrorCode::Io);
    }

    #[test]
    fn a_cancel_before_a_frame_stops_with_cancelled_and_keeps_the_frames_done() {
        let roll = Roll::new("cancel");
        let before = CancelToken::default();
        before.cancel();
        let out = run(&roll.source(), &params(1..=3), &before);
        assert!(out.frames.is_empty());
        assert_eq!(out.result.unwrap_err().code, ErrorCode::Cancelled);

        let token = CancelToken::default();
        let mid = token.clone();
        let mut seen = Vec::new();
        let result = roll.source().scan(
            &params(1..=3),
            &mut |n, _| {
                seen.push(n);
                mid.cancel();
                Ok(())
            },
            &|_| {},
            &token,
        );
        assert_eq!(
            seen,
            [1],
            "frame 1 was handed over, then the cancel was seen"
        );
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    }

    #[test]
    fn bad_parameters_and_other_devices_are_refused_before_anything_is_read() {
        let roll = Roll::new("refuse");
        let source = roll.source();
        let invalid = ScanParams {
            dpi: 3000,
            ..params(1..=3)
        };
        let out = run(&source, &invalid, &CancelToken::default());
        assert_eq!(out.result.unwrap_err().code, ErrorCode::InvalidInput);
        let other = ScanParams::new("ls50", 1..=3);
        let out = run(&source, &other, &CancelToken::default());
        assert_eq!(out.result.unwrap_err().code, ErrorCode::ScannerUnavailable);
        assert!(out.frames.is_empty() && out.progress.is_empty());
    }

    #[test]
    fn a_missing_folder_means_no_scanner_and_a_listing_names_the_frames() {
        let roll = Roll::new("list");
        let devices = roll.source().list_devices().unwrap();
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, FIXTURE_DEVICE_ID);
        assert!(devices[0].name.contains("3 frames"), "{}", devices[0].name);

        let missing = FixtureSource::new(roll.dir.join("nothing"));
        assert_eq!(
            missing.list_devices().unwrap_err().code,
            ErrorCode::ScannerUnavailable
        );
        let out = run(&missing, &params(1..=1), &CancelToken::default());
        assert_eq!(out.result.unwrap_err().code, ErrorCode::ScannerUnavailable);
    }

    #[test]
    fn a_file_that_is_not_a_colour_scan_fails_that_frame() {
        let roll = Roll::new("gray");
        let gray = Tiff16 {
            width: 4,
            height: 4,
            channels: 1,
            data: vec![1; 16],
        };
        write_tiff16(&roll.dir.join("0004.tif"), &gray, Compression::None).unwrap();
        let out = run(&roll.source(), &params(1..=4), &CancelToken::default());
        assert_eq!(numbers(&out), [1, 2, 3]);
        assert_eq!(out.result.unwrap_err().code, ErrorCode::ScanFailed);
    }

    #[test]
    fn the_preview_is_the_frames_side_by_side_at_the_height_of_the_scanners_thumbnail() {
        let roll = Roll::new("preview");
        let preview = roll
            .source()
            .preview(FIXTURE_DEVICE_ID, &CancelToken::default())
            .unwrap();
        assert_eq!(preview.frame_count, 3);
        let strip = &preview.strip;
        assert_eq!(strip.height, FIXTURE_STRIP_HEIGHT);
        // Each 60 x 40 frame becomes 144 x 96.
        assert_eq!(strip.width, 3 * 144);
        assert_eq!(strip.rgb16.len(), (strip.width * strip.height * 3) as usize);
        // The strip is not blank, and its frames differ.
        let first = &strip.rgb16[..3];
        assert!(strip.rgb16.iter().any(|v| *v != 0));
        let mid = (48 * strip.width as usize + 144 + 72) * 3;
        assert_ne!(first, &strip.rgb16[mid..mid + 3]);
    }

    #[test]
    fn an_eject_succeeds_for_the_fixture_device_only() {
        let roll = Roll::new("eject");
        let source = roll.source();
        assert_eq!(source.eject(FIXTURE_DEVICE_ID), Ok(()));
        assert_eq!(
            source.eject("other").unwrap_err().code,
            ErrorCode::ScannerUnavailable
        );
        // The roll is still there to scan: the folder is the film, and it does not run out.
        let out = run(&source, &params(1..=1), &CancelToken::default());
        assert!(out.result.is_ok());
    }

    #[test]
    fn a_preview_needs_the_device_a_folder_with_scans_and_stops_when_cancelled() {
        let roll = Roll::new("preview-bad");
        let source = roll.source();
        let go = CancelToken::default();
        assert_eq!(
            source.preview("other", &go).unwrap_err().code,
            ErrorCode::ScannerUnavailable
        );
        let cancelled = CancelToken::default();
        cancelled.cancel();
        assert_eq!(
            source
                .preview(FIXTURE_DEVICE_ID, &cancelled)
                .unwrap_err()
                .code,
            ErrorCode::Cancelled
        );
        let empty = gtp_core::testing::TempDir::new("fixture-empty");
        assert_eq!(
            FixtureSource::new(empty.path())
                .preview(FIXTURE_DEVICE_ID, &go)
                .unwrap_err()
                .code,
            ErrorCode::ScannerUnavailable
        );
    }

    /// Replays the first scans of the private samples folder. Run by hand with
    /// `cargo test -p gtp-ingest -- --ignored`; skips when the samples are missing.
    #[test]
    #[ignore = "reads the private samples"]
    fn the_private_scans_replay() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/private");
        if !dir.is_dir() {
            eprintln!("no private samples; skipped");
            return;
        }
        let source = FixtureSource::new(&dir);
        let devices = source.list_devices().unwrap();
        eprintln!("{}", devices[0].name);
        let out = run(&source, &params(1..=2), &CancelToken::default());
        assert!(out.result.is_ok(), "{:?}", out.result);
        assert_eq!(numbers(&out), [1, 2]);
        assert!(out
            .frames
            .iter()
            .all(|(_, s)| s.width > 1000 && s.height > 1000));
    }
}
