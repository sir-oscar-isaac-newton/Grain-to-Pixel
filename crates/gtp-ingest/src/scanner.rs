//! The scanner port (specification section 6, "Scanner abstraction"): what the roll-scan job needs
//! from a film scanner, with validated parameters, so it runs the same against the Nikon Coolscan
//! LS-50 ([`crate::CoolscanSource`]) and against [`crate::FixtureSource`] in tests and development.
//!
//! Roll scans take a long time: every finished frame is handed to `on_frame` at once, so a cancel
//! or an error keeps the frames done so far and the scan can resume from the next frame number.

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use gtp_core::{AppError, ErrorCode};

/// The most frames a roll can hold.
pub const MAX_FRAMES: u32 = 40;
/// The resolutions a scan may ask for.
pub const SUPPORTED_DPI: [u32; 3] = [1000, 2000, 4000];
/// The resolution when none is chosen.
pub const DEFAULT_DPI: u32 = 4000;
/// How many reads of each pixel the scanner may average.
pub const SAMPLE_COUNTS: [u8; 5] = [1, 2, 4, 8, 16];

/// A scanner the app can use.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

/// What to scan. Build it with [`ScanParams::new`] and check it with [`ScanParams::validate`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanParams {
    pub device_id: String,
    /// The frames of the roll to scan, counted from 1, in ascending order and each once.
    pub frames: Vec<u32>,
    pub dpi: u32,
    /// Reads averaged per pixel (multi-sampling).
    pub samples: u8,
    /// Also scan the infrared plane.
    pub ir: bool,
    pub autofocus: bool,
    /// Frames to scan somewhere else than where the scanner finds them: frame number, counted from
    /// 1, to the address along the film where the frame is to start, 4000 per inch. A scanner that
    /// cannot move frames ignores it.
    pub positions: BTreeMap<u32, u32>,
    /// The preview the positions were made on ([`RollFraming::preview_id`]); needed with them, as a
    /// position means nothing on another measurement of the film.
    pub preview_id: Option<u32>,
}

impl ScanParams {
    /// Parameters for `frames` on `device_id` with the usual settings: 4000 dpi, one sample, with
    /// infrared, no autofocus.
    pub fn new(device_id: impl Into<String>, frames: impl IntoIterator<Item = u32>) -> Self {
        Self {
            device_id: device_id.into(),
            frames: frames.into_iter().collect(),
            dpi: DEFAULT_DPI,
            samples: 1,
            ir: true,
            autofocus: false,
            positions: BTreeMap::new(),
            preview_id: None,
        }
    }

    /// How many frames this scan covers.
    pub fn frame_count(&self) -> u32 {
        u32::try_from(self.frames.len()).unwrap_or(u32::MAX)
    }

    /// `InvalidInput` for an empty device id, no frames, frames outside 1..=40 or not in ascending
    /// order, a resolution that is not supported, a sample count that is not 1, 2, 4, 8 or 16, a
    /// position for a frame that is not scanned, or positions without the preview they belong to.
    pub fn validate(&self) -> Result<(), AppError> {
        let invalid = |message: &str, details: String| {
            Err(AppError::new(ErrorCode::InvalidInput, message).with_details(details))
        };
        if self.device_id.trim().is_empty() {
            return invalid("Choose a scanner.", "empty device id".into());
        }
        let ascending = self.frames.windows(2).all(|pair| pair[0] < pair[1]);
        let in_range = |frame: &u32| (1..=MAX_FRAMES).contains(frame);
        if self.frames.is_empty() || !ascending || !self.frames.iter().all(in_range) {
            return invalid(
                "Choose frames from 1 to 40, each one once and in order.",
                format!("frames {:?}", self.frames),
            );
        }
        if !SUPPORTED_DPI.contains(&self.dpi) {
            return invalid(
                "That resolution is not supported; choose 1000, 2000 or 4000 dpi.",
                format!("{} dpi", self.dpi),
            );
        }
        if !SAMPLE_COUNTS.contains(&self.samples) {
            return invalid(
                "Samples per pixel must be 1, 2, 4, 8 or 16.",
                format!("{} samples", self.samples),
            );
        }
        if let Some(frame) = self.positions.keys().find(|f| !self.frames.contains(f)) {
            return invalid(
                "A frame was moved that is not being scanned.",
                format!("position for frame {frame}, frames {:?}", self.frames),
            );
        }
        if !self.positions.is_empty() && self.preview_id.is_none() {
            return invalid(
                "Preview the roll again, then move the frames.",
                "positions without a preview".into(),
            );
        }
        Ok(())
    }
}

/// How a frame was scanned, kept with its originals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanMeta {
    pub device_id: String,
    pub samples: u8,
    pub autofocus: bool,
    /// Where the frame lay on the film, where the scanner says.
    pub position: Option<ScanPosition>,
}

/// The tops of a scanned frame: addresses along the film, 4000 per inch.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct ScanPosition {
    /// Where the scanner found the frame.
    pub found: u32,
    /// Where it was asked to start, if it was moved.
    pub asked: Option<u32>,
    /// Where the scanned rectangle started.
    pub scanned: u32,
}

/// One scanned frame: 16-bit samples, row-major and interleaved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawScan {
    pub width: u32,
    pub height: u32,
    /// `width * height * 3` samples.
    pub rgb16: Vec<u16>,
    /// `width * height` samples, when the scan has an infrared plane.
    pub ir16: Option<Vec<u16>>,
    pub dpi: u32,
    pub meta: ScanMeta,
}

/// The scanner's framing thumbnail of the whole roll: every frame side by side, as the negative
/// lies (not inverted), 16-bit, row-major and interleaved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollStrip {
    pub width: u32,
    pub height: u32,
    /// `width * height * 3` samples.
    pub rgb16: Vec<u16>,
}

/// What the scanner shows of a roll before it is scanned.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RollPreview {
    /// How many frames the scanner found on the roll.
    pub frame_count: u32,
    pub strip: RollStrip,
    /// What is needed to move frames; `None` where the scanner cannot move them.
    pub framing: Option<RollFraming>,
}

/// Where the frames of a previewed roll lie, so that they can be moved. All addresses are along
/// the film, 4000 per inch.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct RollFraming {
    /// Goes back in [`ScanParams::preview_id`] with the positions made on this preview.
    pub preview_id: u32,
    /// The frames as found, in the order of the roll.
    pub frames: Vec<FoundFrame>,
    /// The address of each column of the strip, never decreasing.
    pub column_addresses: Vec<u32>,
    /// The earliest top a moved frame may have.
    pub first: u32,
    /// The last address a frame may reach.
    pub end: u32,
}

/// A frame as the scanner found it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FoundFrame {
    pub top: u32,
    /// How far it runs along the film.
    pub length: u32,
}

/// The refusal of positions that were made on a preview that no longer describes the film.
pub(crate) fn stale_positions(details: impl Into<String>) -> AppError {
    AppError::new(
        ErrorCode::InvalidInput,
        "The film may have moved since the frames were moved. Preview the roll again, then move them.",
    )
    .with_details(details)
}

/// Asks a running scan to stop. Cheap to clone; every clone sees the same flag.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }

    /// `Err(Cancelled)` once cancelled, for use with `?` between steps.
    pub fn check(&self) -> Result<(), AppError> {
        if self.is_cancelled() {
            Err(AppError::new(
                ErrorCode::Cancelled,
                "The scan was cancelled.",
            ))
        } else {
            Ok(())
        }
    }
}

/// A film scanner.
pub trait ScannerSource: Send + Sync {
    /// The scanners that can be used right now; `ScannerUnavailable` when none can be reached.
    fn list_devices(&self) -> Result<Vec<DeviceInfo>, AppError>;

    /// Scans `p.frames` in order, calling `on_frame(frame_number, scan)` as each one completes so
    /// it can be stored at once. `progress` gets 0 to 1 over the whole scan, each frame an equal
    /// share of it, while the frame is being scanned; the caller adds its own part for storing
    /// one, so the share of a frame may be reported full before or after `on_frame`. Stops with
    /// `Cancelled` once `cancel` is set, and with the error of `on_frame` if that fails; frames
    /// already handed over stay handed over.
    fn scan(
        &self,
        p: &ScanParams,
        on_frame: &mut dyn FnMut(u32, RawScan) -> Result<(), AppError>,
        progress: &dyn Fn(f32),
        cancel: &CancelToken,
    ) -> Result<(), AppError>;

    /// The whole roll as the scanner's framing thumbnail, with the number of frames it found,
    /// without scanning any frame. The film stays in. Stops with `Cancelled` once `cancel` is set.
    fn preview(&self, device_id: &str, cancel: &CancelToken) -> Result<RollPreview, AppError>;

    /// Gives the film back. A scan and a preview never do, so this is only for when a person asks.
    /// Success when there is no film to give. What was measured on the film is forgotten, also when
    /// the eject fails, so that it is never used for the next one.
    fn eject(&self, device_id: &str) -> Result<(), AppError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> ScanParams {
        ScanParams::new("ls50", 1..=36)
    }

    fn code(p: &ScanParams) -> Option<ErrorCode> {
        p.validate().err().map(|e| e.code)
    }

    #[test]
    fn the_usual_parameters_are_valid() {
        let p = params();
        assert_eq!(p.validate(), Ok(()));
        assert_eq!(
            (p.dpi, p.samples, p.ir, p.autofocus),
            (4000, 1, true, false)
        );
        assert_eq!(p.frame_count(), 36);
        assert_eq!(ScanParams::new("x", 1..=40).validate(), Ok(()));
        assert_eq!(ScanParams::new("x", 7..=7).frame_count(), 1);
        let gapped = ScanParams::new("x", [2, 7, 9]);
        assert_eq!(gapped.validate(), Ok(()));
        assert_eq!(gapped.frame_count(), 3);
    }

    // Reversed ranges are the point of this test.
    #[allow(clippy::reversed_empty_ranges)]
    #[test]
    fn frames_outside_1_to_40_or_in_the_wrong_order_are_rejected() {
        for frames in [0..=5, 1..=41, 41..=41, 0..=0, 5..=4, 40..=1] {
            let p = ScanParams::new("ls50", frames.clone());
            assert_eq!(code(&p), Some(ErrorCode::InvalidInput), "{frames:?}");
        }
        assert_eq!(ScanParams::new("ls50", 40..=40).validate(), Ok(()));
        assert_eq!(ScanParams::new("ls50", 1..=1).validate(), Ok(()));
    }

    #[test]
    fn a_list_of_frames_is_not_empty_ascending_and_without_duplicates() {
        for frames in [
            vec![],
            vec![2, 1],
            vec![1, 3, 2],
            vec![4, 4],
            vec![1, 2, 2],
            vec![0, 1],
            vec![39, 41],
        ] {
            let p = ScanParams::new("ls50", frames.clone());
            assert_eq!(code(&p), Some(ErrorCode::InvalidInput), "{frames:?}");
        }
        assert_eq!(ScanParams::new("ls50", [1, 6, 9, 40]).validate(), Ok(()));
    }

    #[test]
    fn only_1000_2000_and_4000_dpi_are_supported() {
        for dpi in [0, 500, 999, 3999, 4001, 8000] {
            let p = ScanParams { dpi, ..params() };
            assert_eq!(code(&p), Some(ErrorCode::InvalidInput), "{dpi}");
        }
        assert_eq!(
            ScanParams {
                dpi: 4000,
                ..params()
            }
            .validate(),
            Ok(())
        );
    }

    #[test]
    fn sample_counts_are_1_2_4_8_or_16() {
        for samples in [1, 2, 4, 8, 16] {
            assert_eq!(
                ScanParams {
                    samples,
                    ..params()
                }
                .validate(),
                Ok(()),
                "{samples}"
            );
        }
        for samples in [0, 3, 5, 6, 7, 9, 15, 17, 32, 255] {
            let p = ScanParams {
                samples,
                ..params()
            };
            assert_eq!(code(&p), Some(ErrorCode::InvalidInput), "{samples}");
        }
    }

    #[test]
    fn a_scan_needs_a_device() {
        assert_eq!(
            code(&ScanParams::new("", 1..=3)),
            Some(ErrorCode::InvalidInput)
        );
        assert_eq!(
            code(&ScanParams::new("  ", 1..=3)),
            Some(ErrorCode::InvalidInput)
        );
    }

    #[test]
    fn a_position_is_only_for_a_frame_that_is_scanned() {
        assert_eq!(params().positions.len(), 0);
        let moved = |frame| ScanParams {
            positions: BTreeMap::from([(frame, 12_000)]),
            preview_id: Some(1),
            ..ScanParams::new("ls50", [3, 5, 8])
        };
        for frame in [3, 5, 8] {
            assert_eq!(moved(frame).validate(), Ok(()), "{frame}");
        }
        for frame in [0, 2, 4, 6, 41] {
            assert_eq!(
                code(&moved(frame)),
                Some(ErrorCode::InvalidInput),
                "{frame}"
            );
        }
    }

    #[test]
    fn positions_need_the_preview_they_were_made_on() {
        let moved = ScanParams {
            positions: BTreeMap::from([(1, 12_000)]),
            ..params()
        };
        assert_eq!(code(&moved), Some(ErrorCode::InvalidInput));
        let previewed = ScanParams {
            preview_id: Some(1),
            ..moved
        };
        assert_eq!(previewed.validate(), Ok(()));
    }

    #[test]
    fn a_rejected_value_is_named_in_the_details() {
        let err = ScanParams {
            dpi: 300,
            ..params()
        }
        .validate()
        .unwrap_err();
        assert_eq!(err.details.as_deref(), Some("300 dpi"));
    }

    #[test]
    fn cancelling_one_clone_cancels_them_all() {
        let token = CancelToken::default();
        let clone = token.clone();
        assert!(!clone.is_cancelled());
        assert_eq!(clone.check(), Ok(()));
        token.cancel();
        assert!(clone.is_cancelled());
        assert_eq!(clone.check().unwrap_err().code, ErrorCode::Cancelled);
    }
}
