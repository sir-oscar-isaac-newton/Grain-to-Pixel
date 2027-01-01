//! Which dust cleaner a scan gets (P-49, ADR 0036).
//!
//! nkscan's cleaner works on the scan at full size, before anything is made smaller, so a preview
//! shows what an export gives. The app's own fill is the pipeline's Dust stage. So nkscan's is
//! applied here: a render gets the cleaned picture in place of the scan and no infrared plane, and
//! the Dust stage then does nothing. Wherever nkscan's cleaner is not used (the recipe asks for the
//! fill, or it does not apply to the frame) the render keeps the scan and its plane, and the stage
//! runs the fill.
//!
//! Automatic levels, the film base and the analysis are always measured on the scan as stored, so
//! the choice of cleaner changes no automatic value.

use std::sync::Arc;

use serde::Serialize;

use gtp_core::recipe::DustCleaner;
use gtp_core::{FilmType, ImageF32, Recipe};
use gtp_ingest::{clean_dust, CleanRefusal};

use crate::pipeline::PipelineInput;

/// The long edge of a 35 mm frame scanned at 4000 dpi, in pixels (the LS-50's).
const FRAME_EDGE_AT_4000_DPI_PX: u32 = 5959;
/// Below this resolution the fill runs. 2000 dpi is the lowest at which nkscan's cleaner was shown
/// to work; the margin lets a 2000 dpi scan that was cropped by a few percent count as one.
const MIN_CLEAN_DPI: u32 = 1900;

/// Why the app's fill runs on a frame in place of nkscan's cleaner: the roll is black-and-white
/// film, whose silver the cleaner damages; the scan has fewer pixels than the lowest resolution
/// the cleaner is used at; the cleaner found no clear film to measure the infrared against; or it
/// would have rewritten far more than a colour negative needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "snake_case")]
pub enum DustFallback {
    BlackAndWhite,
    LowResolution,
    NoClearFilm,
    TooMuchRewritten,
}

/// The resolution of a scan of `long_edge` pixels, taken as a scan of a whole 35 mm frame: what
/// the scanner's own frames are. The app's TIFFs carry no resolution, and imports may carry a
/// wrong one.
fn scan_dpi(long_edge: u32) -> u32 {
    let dpi = u64::from(long_edge) * 4000 / u64::from(FRAME_EDGE_AT_4000_DPI_PX);
    // One more so that a scan of exactly a frame's pixels gives its own resolution.
    u32::try_from(dpi).map_or(u32::MAX, |dpi| dpi.saturating_add(1))
}

/// True when `recipe` asks for nkscan's cleaner.
pub(crate) fn wants_nkscan(recipe: &Recipe) -> bool {
    recipe.dust.enabled && recipe.dust.cleaner == DustCleaner::Nkscan
}

/// Why nkscan's cleaner is not even tried on a scan of this film whose long edge is `long_edge`.
pub(crate) fn ruled_out(film_type: FilmType, long_edge: u32) -> Option<DustFallback> {
    if film_type.is_black_and_white() {
        Some(DustFallback::BlackAndWhite)
    } else if scan_dpi(long_edge) < MIN_CLEAN_DPI {
        Some(DustFallback::LowResolution)
    } else {
        None
    }
}

/// Cleans the full-size `scan` in place with nkscan's cleaner and its infrared plane. On an error,
/// which says why the fill has to run instead, the scan is as it was.
pub(crate) fn clean(
    scan: &mut ImageF32,
    ir: &ImageF32,
    film_type: FilmType,
) -> Result<(), DustFallback> {
    let long_edge = scan.width.max(scan.height);
    if let Some(reason) = ruled_out(film_type, long_edge) {
        return Err(reason);
    }
    match clean_dust(scan, ir, scan_dpi(long_edge)) {
        Ok(rewritten) => {
            tracing::debug!(rewritten, "nkscan dust cleaner");
            Ok(())
        }
        Err(refusal) => {
            tracing::info!(
                ?refusal,
                "nkscan's dust cleaner not used; the fill runs instead"
            );
            Err(match refusal {
                CleanRefusal::TooMuch { .. } => DustFallback::TooMuchRewritten,
                // The plane was checked against the scan when it was read, so its size fits.
                CleanRefusal::NoClearFilm | CleanRefusal::Sizes => DustFallback::NoClearFilm,
            })
        }
    }
}

/// For a render at full size: cleans `scan` when `recipe` asks for nkscan's cleaner and it applies.
/// The plane is then taken away, so the Dust stage does not run; otherwise both stay as they are.
pub(crate) fn clean_full(
    scan: &mut ImageF32,
    ir: &mut Option<ImageF32>,
    film_type: FilmType,
    recipe: &Recipe,
) {
    if !wants_nkscan(recipe) {
        return;
    }
    if let Some(plane) = ir {
        if clean(scan, plane, film_type).is_ok() {
            *ir = None;
        }
    }
}

/// `input` on the scan as nkscan's cleaner made it (at the size of `input`'s), without the plane:
/// no dust stage runs on it.
pub(crate) fn on_cleaned(input: &mut PipelineInput, cleaned: Arc<ImageF32>) {
    input.rgb = cleaned;
    input.ir = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_resolution_is_read_from_the_long_edge_of_a_35_mm_frame() {
        for (long_edge, dpi) in [(5959, 4001), (2979, 2000), (1489, 1000), (5952, 3996)] {
            assert_eq!(scan_dpi(long_edge), dpi, "{long_edge} px");
        }
        assert_eq!(scan_dpi(0), 1);
    }

    #[test]
    fn black_and_white_film_and_small_scans_are_ruled_out() {
        for film in [FilmType::BwSilver, FilmType::BwChromogenic] {
            assert_eq!(ruled_out(film, 5959), Some(DustFallback::BlackAndWhite));
            // The film is named first: it is the reason that stays at any resolution.
            assert_eq!(ruled_out(film, 1489), Some(DustFallback::BlackAndWhite));
        }
        let colour = FilmType::ColorNegative;
        assert_eq!(ruled_out(colour, 5959), None);
        assert_eq!(ruled_out(colour, 2979), None);
        // A 2000 dpi scan that was cropped a little still counts.
        assert_eq!(ruled_out(colour, 2850), None);
        assert_eq!(ruled_out(colour, 2800), Some(DustFallback::LowResolution));
        assert_eq!(ruled_out(colour, 1489), Some(DustFallback::LowResolution));
    }

    #[test]
    fn only_dust_removal_with_the_nkscan_cleaner_asks_for_it() {
        let mut recipe = Recipe::default();
        assert!(wants_nkscan(&recipe));
        recipe.dust.cleaner = DustCleaner::Fill;
        assert!(!wants_nkscan(&recipe));
        recipe.dust.cleaner = DustCleaner::Nkscan;
        recipe.dust.enabled = false;
        assert!(!wants_nkscan(&recipe));
    }

    #[test]
    fn a_fallback_is_written_in_snake_case() {
        for (reason, text) in [
            (DustFallback::BlackAndWhite, "black_and_white"),
            (DustFallback::LowResolution, "low_resolution"),
            (DustFallback::NoClearFilm, "no_clear_film"),
            (DustFallback::TooMuchRewritten, "too_much_rewritten"),
        ] {
            assert_eq!(
                serde_json::to_string(&reason).unwrap(),
                format!("\"{text}\"")
            );
        }
    }
}
