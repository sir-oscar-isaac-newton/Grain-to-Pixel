//! Automatic analysis of a frame: the values `render` will not guess by itself.

use std::sync::Arc;

use gtp_core::model::FILM_BASE_MIN_CONFIDENCE;
use gtp_core::recipe::{Crop, Geometry, Invert};
use gtp_core::{AppError, FilmFormat, FilmType, FrameKind, ImageF32, Look, Recipe, Roll};
use gtp_negative::{
    auto_film_base_lit, auto_levels, auto_levels_combined, clear_edges, detect_camera_frame,
    detect_frame_with, holder_edges, normalize, unlit_edges, BaseEstimate, EdgeMask,
    FrameDetection, FrameHint, DEFAULT_HIGH_PERCENTILE, DEFAULT_LOW_PERCENTILE, MIN_CONFIDENCE,
    REBATE_TOLERANCE,
};

use gtp_edit::BalanceMethod;

use super::{build_proxy, histogram, render, to_rgba8_srgb, Histogram, PipelineInput};
use super::{RenderTarget, PREVIEW_EDGE};

/// What [`analyze`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    /// The detected frame and its confidence (the full frame when not confident).
    pub frame: FrameDetection,
    /// The film base used: the roll's (confidence 1) or measured on this scan (confidence 0 when
    /// the scan has no rebate and the base is a guess).
    pub base: BaseEstimate,
    /// True when the base came from the roll.
    pub base_from_roll: bool,
    /// Histogram of the auto recipe's render, in display values.
    pub histogram: Histogram,
    /// A recipe with the automatic crop, base and levels, everything else at its default. For a
    /// black-and-white roll (see [`analyze_for_film`]) the levels are the combined inversion
    /// (`invert.combine`) and `mono` is on.
    pub auto_recipe: Recipe,
    /// The colour axes `[red_cyan, green_magenta, blue_yellow]` the balance method found, which
    /// `auto_recipe` carries; `None` when the method is off or the frame could not be judged.
    pub balance: Option<[f32; 3]>,
}

/// Writes the colour axes `[red_cyan, green_magenta, blue_yellow]` of a roll's balance into
/// `recipe`, leaving its other colour settings as they are.
pub fn apply_balance_axes(recipe: &mut Recipe, axes: [f32; 3]) {
    [
        recipe.color.red_cyan,
        recipe.color.green_magenta,
        recipe.color.blue_yellow,
    ] = axes;
}

/// Analyzes a scan on a [`PREVIEW_EDGE`] proxy: film base (the roll's, or measured), frame
/// detection (see `find_frame`), auto levels on the cropped frame normalized by the base used, then
/// a render of the resulting recipe for the histogram.
pub fn analyze(input: &PipelineInput) -> Result<Analysis, AppError> {
    analyze_with(input, None)
}

/// What frame detection may assume about a roll's frames: its format's aspect ratio and, once known,
/// the size of its frames. `None` for a 35 mm roll without a frame size, which is detected by its
/// rebate alone, as scans are.
pub fn frame_hint(roll: &Roll) -> Option<FrameHint> {
    (roll.format != FilmFormat::Mm35 || roll.frame_size.is_some()).then(|| FrameHint {
        aspect: roll.format.aspect(),
        size: roll.frame_size.map(|s| [s.w, s.h]),
    })
}

/// [`analyze`] with what the roll says about its frames (see [`frame_hint`]).
pub fn analyze_with(input: &PipelineInput, hint: Option<FrameHint>) -> Result<Analysis, AppError> {
    analyze_with_look(input, hint, Look::Neutral)
}

/// [`analyze_with`] that also writes the values of a [`Look`] into the automatic recipe (the master
/// tone curve, computed from the automatic levels, and the saturation), so the histogram and the
/// recipe both show it. [`Look::Neutral`] adds nothing.
pub fn analyze_with_look(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
) -> Result<Analysis, AppError> {
    analyze_with_levels(input, hint, look, LevelsPercentiles::DEFAULT)
}

/// The density percentiles the automatic black and white points are taken at.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LevelsPercentiles {
    /// The percentile for the black point.
    pub low: f32,
    /// The percentile for the white point.
    pub high: f32,
}

impl LevelsPercentiles {
    /// What the app uses: 0.5 and 99.5.
    pub const DEFAULT: LevelsPercentiles = LevelsPercentiles {
        low: DEFAULT_LOW_PERCENTILE,
        high: DEFAULT_HIGH_PERCENTILE,
    };
}

/// [`analyze_with_look`] with the percentiles of the automatic levels chosen; the benchmark tool
/// compares settings with it. The app itself uses [`LevelsPercentiles::DEFAULT`].
pub fn analyze_with_levels(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
    percentiles: LevelsPercentiles,
) -> Result<Analysis, AppError> {
    analyze_with_balance(input, hint, look, percentiles, BalanceMethod::Off)
}

/// [`analyze_with_levels`] that also estimates the colour axes (automatic colour balance, P-22)
/// from the inverted frame with `balance`. A frame the method cannot judge keeps the axes at 0.
pub fn analyze_with_balance(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
    percentiles: LevelsPercentiles,
    balance: BalanceMethod,
) -> Result<Analysis, AppError> {
    analyze_inner(
        input,
        hint,
        look,
        percentiles,
        balance,
        None,
        FilmType::ColorNegative,
    )
}

/// [`analyze_with_look`] whose automatic recipe carries the colour axes `axes` (a roll's stored
/// balance, P-22) when given, so the histogram shows them; the axes are not estimated again.
pub fn analyze_with_axes(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
    axes: Option<[f32; 3]>,
) -> Result<Analysis, AppError> {
    let percentiles = LevelsPercentiles::DEFAULT;
    let film_type = FilmType::ColorNegative;
    analyze_inner(
        input,
        hint,
        look,
        percentiles,
        BalanceMethod::Off,
        axes,
        film_type,
    )
}

/// [`analyze_with_balance`] and [`analyze_with_axes`] for a frame of a roll of `film_type` (ADR
/// 0017): `balance` estimates the colour axes and `axes` gives a roll's stored ones, as there.
///
/// A colour roll is analyzed exactly as by those. For a black-and-white roll ([`FilmType::BwSilver`]
/// or [`FilmType::BwChromogenic`]) the automatic recipe carries the combined inversion (the weights
/// and one pair of points from the combined density, see `gtp_negative::auto_levels_combined`) and
/// `mono` on; the colour axes and the saturation stay at their defaults, `balance` and `axes` are
/// not used, and the returned balance is `None`.
pub fn analyze_for_film(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
    balance: BalanceMethod,
    axes: Option<[f32; 3]>,
    film_type: FilmType,
) -> Result<Analysis, AppError> {
    let percentiles = LevelsPercentiles::DEFAULT;
    analyze_inner(input, hint, look, percentiles, balance, axes, film_type)
}

/// The film base the scan is normalized by for frame detection. Detection compares with fixed
/// levels (rebate about 1, carrier about 0), so it takes the frame's `own` measurement: a wrong
/// base of the roll cannot move the crop. A frame without a rebate only has a guess (confidence
/// 0), the bright end of its film, which says nothing against a base that is at least as bright:
/// then the `used` base is kept. Film brighter than the `used` base by more than the rebate
/// tolerance shows that base is too dark for this frame, and the guess is taken.
fn detection_base(own: BaseEstimate, used: [f32; 3]) -> [f32; 3] {
    let too_dark = own
        .rgb
        .iter()
        .zip(used)
        .any(|(film, base)| *film > base * (1.0 + REBATE_TOLERANCE));
    if own.confidence > 0.0 || too_dark {
        own.rgb
    } else {
        used
    }
}

/// Finds the frame on `proxy`, which `normalized` is normalized by the `used` base of. `own`
/// measures the frame's own base; it is asked for only when it can change the answer.
///
/// Without a supplied base the used base is the frame's own. A trusted one is detected with first:
/// bare light or sprocket holes in view would be read as the frame's own base. Only when it finds
/// no frame is the own base tried, and taken when it does better. A supplied guess gives way to the
/// frame's measurement (see `detection_base`).
///
/// A camera capture is detected by [`detect_camera_frame`], which does not keep a rebate crop that
/// has the unlit carrier in it (ADR 0029); a scan by [`detect_frame_with`].
fn find_frame(
    input: &PipelineInput,
    proxy: &ImageF32,
    normalized: &ImageF32,
    used: [f32; 3],
    hint: Option<FrameHint>,
    own: impl Fn() -> Result<BaseEstimate, AppError>,
) -> Result<FrameDetection, AppError> {
    let detect = match input.kind {
        FrameKind::RgbTriplet => detect_camera_frame,
        FrameKind::ScanRgbIr => detect_frame_with,
    };
    let with = |base: [f32; 3]| -> Result<FrameDetection, AppError> {
        let mut scan = proxy.clone();
        normalize(&mut scan, base)?;
        detect(&scan, hint)
    };
    if input.film_base.is_none() {
        return detect(normalized, hint);
    }
    if input.film_base_trusted {
        let found = detect(normalized, hint)?;
        if found.confidence >= MIN_CONFIDENCE {
            return Ok(found);
        }
        let other = with(own()?.rgb)?;
        return Ok(if other.confidence > found.confidence {
            other
        } else {
            found
        });
    }
    let base = detection_base(own()?, used);
    if base == used {
        detect(normalized, hint)
    } else {
        with(base)
    }
}

/// What the automatic levels and balance of a frame leave out, if anything: the unlit carrier of a
/// camera capture (ADR 0025), or the film holder's strips down the long sides of a scan (ADR 0034)
/// and the scanner light past the film at its sides (ADR 0028). That light is searched for only with
/// a film base that can be relied on (`trusted_base`, the base in use when it was set by hand or
/// measured with a confidence of at least [`FILM_BASE_MIN_CONFIDENCE`], else `None`), since it is
/// told from film by being brighter than the base and near white.
/// `cropped` is what `crop` cuts out of `whole`, both normalized by the film base in use.
pub(crate) fn levels_mask(
    kind: FrameKind,
    cropped: &ImageF32,
    whole: &ImageF32,
    crop: &Crop,
    trusted_base: Option<[f32; 3]>,
) -> Option<EdgeMask> {
    let [left, top, ..] = gtp_edit::crop_edges(whole.width, whole.height, crop);
    let at = [left as u32, top as u32];
    match kind {
        FrameKind::RgbTriplet => unlit_edges(cropped, whole, at),
        FrameKind::ScanRgbIr => EdgeMask::joined(
            holder_edges(whole, at, [cropped.width, cropped.height]),
            trusted_base.and_then(|base| clear_edges(cropped, base)),
        ),
    }
}

/// How far above the measured white point, in density, the automatic white point of a scan is put
/// (ADR 0034). Without the film holder's strips the brightest parts of the picture end up at white,
/// and the roll's colour balance pushes many of them past it; this leaves them room.
const SCAN_WHITE_MARGIN: f32 = 0.10;

/// The automatic black and white points of `cropped`, a frame of the kind `kind`, without what
/// `mask` covers: per channel, or from the combined density for a black-and-white film. The white
/// points of a scan get [`SCAN_WHITE_MARGIN`] on top, whether or not anything was left out.
pub(crate) fn frame_levels(
    kind: FrameKind,
    cropped: &ImageF32,
    mask: Option<&EdgeMask>,
    film_type: FilmType,
    percentiles: LevelsPercentiles,
) -> Result<Invert, AppError> {
    let kept = mask.map(|mask| {
        let mut kept = cropped.clone();
        mask.apply(&mut kept);
        kept
    });
    let frame = kept.as_ref().unwrap_or(cropped);
    let measure = if film_type.is_black_and_white() {
        auto_levels_combined
    } else {
        auto_levels
    };
    let mut levels = measure(frame, percentiles.low, percentiles.high)?;
    if kind == FrameKind::ScanRgbIr {
        levels.white = levels.white.map(|white| white + SCAN_WHITE_MARGIN);
    }
    Ok(levels)
}

fn analyze_inner(
    input: &PipelineInput,
    hint: Option<FrameHint>,
    look: Look,
    percentiles: LevelsPercentiles,
    balance: BalanceMethod,
    axes: Option<[f32; 3]>,
    film_type: FilmType,
) -> Result<Analysis, AppError> {
    let black_and_white = film_type.is_black_and_white();
    let proxy = build_proxy(&input.rgb, PREVIEW_EDGE)?;
    let own = || auto_film_base_lit(&proxy, input.light.as_deref());
    let (base, base_from_roll) = match input.film_base {
        Some(rgb) => (
            BaseEstimate {
                rgb,
                confidence: 1.0,
            },
            true,
        ),
        None => (own()?, false),
    };

    let mut normalized = proxy.clone();
    normalize(&mut normalized, base.rgb)?;
    let frame = find_frame(input, &proxy, &normalized, base.rgb, hint, own)?;
    let crop_only = Geometry {
        crop: frame.rect,
        ..Geometry::default()
    };
    let cropped = gtp_edit::apply_geometry(&normalized, &crop_only)?;
    // A supplied base says itself whether it can be relied on; a measured one by its confidence.
    let base_trusted = match input.film_base {
        Some(_) => input.film_base_trusted,
        None => base.confidence >= FILM_BASE_MIN_CONFIDENCE,
    };
    let trusted_base = base_trusted.then_some(base.rgb);
    let mask = levels_mask(input.kind, &cropped, &normalized, &frame.rect, trusted_base);
    let levels = frame_levels(input.kind, &cropped, mask.as_ref(), film_type, percentiles)?;

    let mut auto_recipe = Recipe::default();
    auto_recipe.geometry.crop = frame.rect;
    auto_recipe.base.rgb = base.rgb;
    auto_recipe.invert = levels;
    // A black-and-white frame has no colour balance: the axes stay neutral and nothing estimates
    // them.
    let mut found = axes.filter(|_| !black_and_white);
    auto_recipe.mono.enabled = black_and_white;
    if let Some(axes) = found {
        apply_balance_axes(&mut auto_recipe, axes);
    }
    if balance != BalanceMethod::Off && !black_and_white {
        let mut inverted = cropped.clone();
        gtp_negative::invert(&mut inverted, &auto_recipe.invert)?;
        // The inversion makes a number of every sample, so the masked ones are left out again.
        if let Some(mask) = &mask {
            mask.apply(&mut inverted);
        }
        if let Some(color) = gtp_edit::balance_color(&inverted, balance, &auto_recipe.color) {
            found = Some([color.red_cyan, color.green_magenta, color.blue_yellow]);
            auto_recipe.color = color;
        }
    }
    let values = gtp_edit::look_values(look, &auto_recipe.invert);
    if let Some(curve) = values.master {
        auto_recipe.tone.curve.master = curve;
    }
    if let Some(saturation) = values.saturation.filter(|_| !black_and_white) {
        auto_recipe.color.saturation = saturation;
    }
    let auto_recipe = auto_recipe.clamped();

    let proxy_input = PipelineInput {
        rgb: Arc::new(proxy),
        ir: None,
        film_base: input.film_base,
        film_base_trusted: input.film_base_trusted,
        light: None,
        full_long_edge: None,
        kind: input.kind,
    };
    let preview = render(&proxy_input, &auto_recipe, RenderTarget::Full)?;
    let histogram = histogram(&to_rgba8_srgb(&preview)?);

    Ok(Analysis {
        frame,
        base,
        base_from_roll,
        histogram,
        auto_recipe,
        balance: found,
    })
}

#[cfg(test)]
mod tests {
    use gtp_core::recipe::{Invert, Mixer, Noise, SplitTone, Vignette};
    use gtp_core::testing::synthetic::{self, Params, Pattern, Synthetic};
    use gtp_core::ErrorCode;

    use super::*;
    use crate::services::testkit::{
        sprocket_scan, with_scan_margin, SCAN_MARGIN, SPROCKET_PICTURE,
    };

    fn scan(width: u32, height: u32, rebate: u32) -> Synthetic {
        synthetic::negative(
            8,
            &Params {
                width,
                height,
                rebate: [rebate; 4],
                pattern: Pattern::Wedge,
                ..Params::default()
            },
        )
        .unwrap()
    }

    fn input_of(s: &Synthetic, film_base: Option<[f32; 3]>) -> PipelineInput {
        PipelineInput {
            rgb: Arc::new(s.image.clone()),
            ir: None,
            film_base,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        }
    }

    fn assert_frame_matches(s: &Synthetic, a: &Analysis) {
        let (w, h) = (s.image.width as f32, s.image.height as f32);
        let f = s.truth.frame;
        let want = [
            f.x as f32 / w,
            f.y as f32 / h,
            (f.x + f.w) as f32 / w,
            (f.y + f.h) as f32 / h,
        ];
        let r = a.frame.rect;
        let got = [r.x, r.y, r.x + r.w, r.y + r.h];
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() <= 0.005, "frame edge {g} vs {w}");
        }
    }

    /// A 300 x 200 capture of a 645 frame between opaque black margins: unexposed film from
    /// column 40 to 111, the picture from 111 to 260, black beyond.
    fn camera_capture(base: [f32; 3]) -> ImageF32 {
        let mut data = Vec::new();
        for y in 0..200usize {
            for x in 0..300usize {
                let v = if !(40..260).contains(&x) {
                    0.003
                } else if x >= 111 {
                    0.3 + 0.4 * ((x * 7 + y * 3) % 10) as f32 / 10.0
                } else {
                    1.0
                };
                data.extend(base.map(|b| v * b));
            }
        }
        ImageF32::new(300, 200, 3, data).unwrap()
    }

    /// A 300 x 200 frame: black down both sides outside columns 40 to 260, and between them
    /// unexposed film 30 rows deep above and below a picture. On a camera capture the black is the
    /// carrier, on a scan the holder's strips.
    fn framed_between_black(kind: FrameKind, base: [f32; 3]) -> PipelineInput {
        let mut data = Vec::new();
        for y in 0..200usize {
            for x in 0..300usize {
                let v = if !(40..260).contains(&x) {
                    0.003
                } else if (30..170).contains(&y) {
                    0.3 + 0.4 * ((x * 7 + y * 3) % 10) as f32 / 10.0
                } else {
                    1.0
                };
                data.extend(base.map(|b| v * b));
            }
        }
        PipelineInput {
            rgb: Arc::new(ImageF32::new(300, 200, 3, data).unwrap()),
            ir: None,
            film_base: None,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind,
        }
    }

    const SIZE_HINT: FrameHint = FrameHint {
        aspect: 1.34,
        size: Some([220.0 / 300.0, 140.0 / 200.0]),
    };

    #[test]
    fn a_camera_captures_crop_leaves_the_carrier_out_whatever_base_it_is_given() {
        let base = [0.76, 0.475, 0.304];
        let input = framed_between_black(FrameKind::RgbTriplet, base);
        let dimmer = base.map(|b| b * 0.98);
        for (name, film_base, trusted) in [
            ("measured", None, false),
            ("trusted", Some(base), true),
            ("guess", Some(base), false),
            ("guess the frame's own replaces", Some(dimmer), false),
        ] {
            let input = PipelineInput {
                film_base,
                film_base_trusted: trusted,
                ..input.clone()
            };
            let a = analyze_with(&input, Some(SIZE_HINT)).unwrap();
            assert_crop(&a, [40.0 / 300.0, 0.15, 260.0 / 300.0, 0.85], name);
            // Without the frame's size nothing changes: the rebate's full width.
            let plain = analyze(&input).unwrap();
            assert_crop(&plain, [0.0, 0.15, 1.0, 0.85], name);
        }
    }

    #[test]
    fn a_scan_keeps_its_holder_strips_in_the_crop_with_a_frame_size() {
        let base = [0.76, 0.475, 0.304];
        let scanned = framed_between_black(FrameKind::ScanRgbIr, base);
        for (film_base, trusted) in [(None, false), (Some(base), true), (Some(base), false)] {
            let input = PipelineInput {
                film_base,
                film_base_trusted: trusted,
                ..scanned.clone()
            };
            let a = analyze_with(&input, Some(SIZE_HINT)).unwrap();
            assert_crop(&a, [0.0, 0.15, 1.0, 0.85], "scan");
            assert_eq!(a.frame, analyze(&input).unwrap().frame);
        }
    }

    #[test]
    fn a_roll_gives_a_hint_unless_it_is_35mm_without_a_frame_size() {
        use gtp_core::FrameSize;
        let mut roll = Roll {
            id: gtp_core::RollId::new(),
            name: "R".into(),
            film_stock: None,
            format: FilmFormat::Mm35,
            film_type: gtp_core::FilmType::ColorNegative,
            camera: None,
            iso_box: None,
            iso_shot: None,
            shot_from: None,
            shot_to: None,
            notes: String::new(),
            film_base_rgb: None,
            film_base_confidence: None,
            frame_size: None,
            has_flat_field: false,
            flat_field_f_number: None,
            color_balance: None,
            created_at: String::new(),
        };
        assert_eq!(frame_hint(&roll), None);
        roll.format = FilmFormat::Mf645;
        let hint = frame_hint(&roll).unwrap();
        assert!((hint.aspect - 1.35).abs() < 0.02 && hint.size.is_none());
        roll.frame_size = Some(FrameSize {
            w: 0.5,
            h: 1.0,
            samples: 3,
        });
        assert_eq!(frame_hint(&roll).unwrap().size, Some([0.5, 1.0]));
        roll.format = FilmFormat::Mm35;
        assert!(frame_hint(&roll).is_some());
    }

    #[test]
    fn a_medium_format_hint_crops_a_camera_capture_that_has_no_usable_rebate() {
        let base = [0.8, 0.5, 0.3];
        let input = PipelineInput {
            rgb: Arc::new(camera_capture(base)),
            ir: None,
            film_base: Some(base),
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::RgbTriplet,
        };
        let plain = analyze(&input).unwrap();
        assert!(plain.frame.confidence < gtp_negative::MIN_CONFIDENCE);

        let hint = FrameHint {
            aspect: FilmFormat::Mf645.aspect(),
            size: None,
        };
        let a = analyze_with(&input, Some(hint)).unwrap();
        assert!(a.frame.confidence >= gtp_negative::MIN_CONFIDENCE);
        let r = a.frame.rect;
        assert!((r.x - 111.0 / 300.0).abs() < 0.02, "{r:?}");
        assert!(a.frame.measured_size.is_none());
        // The levels now come from the picture, so its darkest and brightest values are used.
        assert!(a.auto_recipe.geometry.crop == a.frame.rect);
    }

    #[test]
    fn the_automatic_recipe_leaves_the_vignette_at_its_defaults() {
        let s = scan(400, 300, 20);
        let a = analyze(&input_of(&s, None)).unwrap();
        assert_eq!(a.auto_recipe.tone.vignette, Vignette::default());
    }

    #[test]
    fn the_automatic_recipe_leaves_split_toning_at_its_defaults() {
        let s = scan(400, 300, 20);
        let a = analyze(&input_of(&s, None)).unwrap();
        assert_eq!(a.auto_recipe.color.split_tone, SplitTone::default());
    }

    #[test]
    fn the_automatic_recipe_leaves_the_colour_mixer_at_zeros() {
        let s = scan(400, 300, 20);
        let a = analyze(&input_of(&s, None)).unwrap();
        assert_eq!(a.auto_recipe.color.mixer, Mixer::default());
    }

    #[test]
    fn the_automatic_recipe_leaves_noise_reduction_at_zeros() {
        let s = scan(400, 300, 20);
        let a = analyze(&input_of(&s, None)).unwrap();
        assert_eq!(a.auto_recipe.noise, Noise::default());
    }

    #[test]
    fn the_film_log_look_adds_a_tone_curve_and_neutral_adds_nothing() {
        let s = scan(400, 300, 20);
        let input = input_of(&s, None);
        let neutral = analyze_with_look(&input, None, Look::Neutral).unwrap();
        let plain = analyze(&input).unwrap();
        assert_eq!(
            neutral.auto_recipe, plain.auto_recipe,
            "Neutral changes nothing"
        );
        let default_master = Recipe::default().tone.curve.master;
        assert_eq!(neutral.auto_recipe.tone.curve.master, default_master);

        let looked = analyze_with_look(&input, None, Look::FilmLog).unwrap();
        let curve = &looked.auto_recipe.tone.curve.master;
        assert_eq!(curve.len(), gtp_core::recipe::CURVE_POINTS_MAX);
        // Everything else the analysis found is the same: the crop, base and levels.
        let mut without = looked.auto_recipe.clone();
        without.tone.curve.master = default_master;
        assert_eq!(without, plain.auto_recipe);
        // The curve is the one `gtp-edit` gives for these levels, and survives the recipe's clamping.
        assert_eq!(
            gtp_edit::look_values(Look::FilmLog, &looked.auto_recipe.invert).master,
            Some(curve.clone())
        );
        assert_eq!(
            looked.auto_recipe.color.saturation, 1.0,
            "Film log leaves the saturation"
        );
        // A flat start: the blacks are lifted and the whites held down, so the display levels in use
        // are a narrower band inside the full range.
        let band = |h: &crate::pipeline::Histogram| {
            let first = h.luma.iter().position(|n| *n > 0).unwrap_or(0);
            let last = h.luma.iter().rposition(|n| *n > 0).unwrap_or(0);
            (first, last)
        };
        let (log_first, log_last) = band(&looked.histogram);
        let (plain_first, plain_last) = band(&plain.histogram);
        assert!(
            log_first > plain_first + 20,
            "black {log_first} vs {plain_first}"
        );
        assert!(log_last < plain_last, "white {log_last} vs {plain_last}");
    }

    #[test]
    fn the_frontier_look_writes_a_curve_and_a_saturation_and_nothing_else() {
        let s = scan(400, 300, 20);
        let input = input_of(&s, None);
        let plain = analyze(&input).unwrap();
        let looked = analyze_with_look(&input, None, Look::Frontier).unwrap();
        let values = gtp_edit::look_values(Look::Frontier, &looked.auto_recipe.invert);
        assert_eq!(
            Some(looked.auto_recipe.tone.curve.master.clone()),
            values.master
        );
        assert_eq!(Some(looked.auto_recipe.color.saturation), values.saturation);
        assert_ne!(looked.auto_recipe.color.saturation, 1.0);
        // Everything else is what the neutral analysis found.
        let mut without = looked.auto_recipe.clone();
        without.tone.curve.master = plain.auto_recipe.tone.curve.master.clone();
        without.color.saturation = plain.auto_recipe.color.saturation;
        assert_eq!(without, plain.auto_recipe);
        assert_eq!(looked.frame.rect, plain.frame.rect);
    }

    #[test]
    fn the_levels_percentiles_move_the_black_and_white_points() {
        // A picture with a spread of densities, not a wedge whose ends are all one value.
        let s = synthetic::negative(
            8,
            &Params {
                width: 400,
                height: 300,
                rebate: [20; 4],
                pattern: Pattern::Blobs,
                noise: 0.02,
                ..Params::default()
            },
        )
        .unwrap();
        let input = input_of(&s, None);
        let default =
            analyze_with_levels(&input, None, Look::Neutral, LevelsPercentiles::DEFAULT).unwrap();
        assert_eq!(default.auto_recipe, analyze(&input).unwrap().auto_recipe);
        // Cutting more of each end brings the points inwards: a higher black, a lower white.
        let tighter = analyze_with_levels(
            &input,
            None,
            Look::Neutral,
            LevelsPercentiles {
                low: 5.0,
                high: 95.0,
            },
        )
        .unwrap();
        for c in 0..3 {
            assert!(tighter.auto_recipe.invert.black[c] >= default.auto_recipe.invert.black[c]);
            assert!(tighter.auto_recipe.invert.white[c] <= default.auto_recipe.invert.white[c]);
        }
        assert_ne!(tighter.auto_recipe.invert, default.auto_recipe.invert);
    }

    #[test]
    fn analysis_finds_the_frame_base_and_levels_and_its_recipe_renders() {
        // Larger than the analysis proxy, so the proxy path is exercised too.
        let s = scan(2400, 1600, 100);
        let a = analyze(&input_of(&s, None)).unwrap();
        assert!(!a.base_from_roll);
        for c in 0..3 {
            assert!(
                (a.base.rgb[c] - s.truth.base[c]).abs() / s.truth.base[c] < 0.01,
                "base {c}"
            );
            // On a wedge the percentiles are the true end points.
            assert!(
                (a.auto_recipe.invert.black[c] - s.truth.black[c]).abs() < 0.02,
                "black {c}"
            );
            assert!(
                (a.auto_recipe.invert.white[c] - (s.truth.white[c] + SCAN_MARGIN)).abs() < 0.02,
                "white {c}"
            );
        }
        assert!(a.frame.confidence > 0.8);
        assert_frame_matches(&s, &a);
        assert_eq!(a.auto_recipe.geometry.crop, a.frame.rect);

        let pixels: u32 = a.histogram.luma.iter().sum();
        assert!(pixels > 0);
        assert_eq!(pixels, a.histogram.red.iter().sum::<u32>());
        render(&input_of(&s, None), &a.auto_recipe, RenderTarget::Full).unwrap();
    }

    #[test]
    fn a_roll_base_is_used_as_given() {
        let s = scan(600, 400, 40);
        let roll = s.truth.base;
        let a = analyze(&input_of(&s, Some(roll))).unwrap();
        assert!(a.base_from_roll);
        assert_eq!(a.base.rgb, roll);
        assert_eq!(a.base.confidence, 1.0);
        assert_frame_matches(&s, &a);
    }

    /// A black-and-white negative with some noise: the wedge is the same in every channel.
    fn bw_scan() -> Synthetic {
        synthetic::negative(
            8,
            &Params {
                width: 600,
                height: 400,
                rebate: [40; 4],
                pattern: Pattern::Wedge,
                noise: 0.04,
                ..Params::default()
            },
        )
        .unwrap()
    }

    fn analyze_as(
        s: &Synthetic,
        film_type: FilmType,
        balance: BalanceMethod,
        axes: Option<[f32; 3]>,
    ) -> Analysis {
        analyze_for_film(
            &input_of(s, None),
            None,
            Look::Neutral,
            balance,
            axes,
            film_type,
        )
        .unwrap()
    }

    #[test]
    fn a_black_and_white_roll_gets_the_combined_inversion_mono_and_neutral_colour() {
        let s = bw_scan();
        for film_type in [FilmType::BwSilver, FilmType::BwChromogenic] {
            // The roll's colour balance and a method that would estimate one are both ignored.
            let a = analyze_as(
                &s,
                film_type,
                BalanceMethod::GreyWorld,
                Some([20.0, -10.0, 5.0]),
            );
            let invert = a.auto_recipe.invert;
            let weights = invert.combine.expect("the combined inversion");
            assert!(
                (weights.iter().sum::<f32>() - 1.0).abs() < 1e-5,
                "{weights:?}"
            );
            assert!(invert.black[0] == invert.black[1] && invert.black[1] == invert.black[2]);
            assert!(invert.white[0] == invert.white[1] && invert.white[1] == invert.white[2]);
            assert!(invert.white[0] > invert.black[0]);
            assert!(a.auto_recipe.mono.enabled);
            let color = a.auto_recipe.color;
            assert_eq!(
                [color.red_cyan, color.green_magenta, color.blue_yellow],
                [0.0; 3]
            );
            assert_eq!(color.saturation, 1.0);
            assert_eq!(a.balance, None);
            assert_frame_matches(&s, &a);
            // And it renders: one grey plane.
            let image = render(&input_of(&s, None), &a.auto_recipe, RenderTarget::Full).unwrap();
            assert!(image
                .data
                .as_chunks::<3>()
                .0
                .iter()
                .all(|p| p[0] == p[1] && p[1] == p[2]));
        }
    }

    #[test]
    fn a_colour_roll_is_analyzed_exactly_as_before() {
        let s = scan(600, 400, 40);
        let before = analyze_with_axes(
            &input_of(&s, None),
            None,
            Look::Neutral,
            Some([5.0, 0.0, -5.0]),
        )
        .unwrap();
        let now = analyze_as(
            &s,
            FilmType::ColorNegative,
            BalanceMethod::Off,
            Some([5.0, 0.0, -5.0]),
        );
        assert_eq!(now, before);
        assert_eq!(now.auto_recipe.invert.combine, None);
        assert!(!now.auto_recipe.mono.enabled);
        let estimated = analyze_with_balance(
            &input_of(&s, None),
            None,
            Look::Neutral,
            LevelsPercentiles::DEFAULT,
            BalanceMethod::GreyWorld,
        )
        .unwrap();
        assert_eq!(
            analyze_as(&s, FilmType::ColorNegative, BalanceMethod::GreyWorld, None),
            estimated
        );
    }

    /// The width of a test carrier, in pixels.
    const MARGIN: usize = 60;

    /// A camera capture of a negative: `s` inside an opaque carrier 60 pixels wide on all four
    /// sides that lets the share `stray` of the film base through, with a few hot pixels.
    fn in_carrier(s: &Synthetic, stray: f32) -> PipelineInput {
        carried(s, ALL_SIDES, stray, Edge::default()).input
    }

    fn blobs(rebate: u32) -> Synthetic {
        synthetic::negative(
            8,
            &Params {
                width: 480,
                height: 360,
                rebate: [rebate; 4],
                pattern: Pattern::Blobs,
                noise: 0.01,
                ..Params::default()
            },
        )
        .unwrap()
    }

    fn with_base(input: &PipelineInput, base: [f32; 3]) -> PipelineInput {
        PipelineInput {
            film_base: Some(base),
            ..input.clone()
        }
    }

    fn rendered(input: &PipelineInput, a: &Analysis) -> ImageF32 {
        render(input, &a.auto_recipe, RenderTarget::Full).unwrap()
    }

    /// The spread of the green channel: its 90th minus its 10th percentile.
    fn spread(image: &ImageF32) -> f32 {
        let mut green: Vec<f32> = image.data.as_chunks::<3>().0.iter().map(|p| p[1]).collect();
        green.sort_unstable_by(f32::total_cmp);
        green[green.len() * 9 / 10] - green[green.len() / 10]
    }

    #[test]
    fn a_capture_with_carrier_and_stray_light_never_comes_out_flat() {
        for stray in [0.0, 0.01, 0.03, 0.05] {
            for rebate in [16, 0] {
                let s = blobs(rebate);
                let input = in_carrier(&s, stray);
                let a = analyze(&input).unwrap();
                let context = format!("stray {stray}, rebate {rebate}: {:?}", a.base);
                // Without a rebate the dim background of the picture can be read as one, which the
                // points make up for: only the picture is checked then.
                if rebate > 0 {
                    for c in 0..3 {
                        let error = (a.base.rgb[c] / s.truth.base[c] - 1.0).abs();
                        assert!(error <= 0.01, "{context}");
                    }
                }
                let image = rendered(&input, &a);
                assert!(spread(&image) > 0.2, "{context}: {}", spread(&image));
            }
        }
    }

    #[test]
    fn a_wrong_roll_base_moves_neither_the_crop_nor_the_picture() {
        let hint = FrameHint {
            aspect: 4.0 / 3.0,
            size: None,
        };
        for rebate in [16, 0] {
            let s = blobs(rebate);
            let input = in_carrier(&s, 0.03);
            let good = with_base(&input, s.truth.base);
            let want = analyze_with(&good, Some(hint)).unwrap();
            let picture = rendered(&good, &want);
            assert!(spread(&picture) > 0.2);
            for factor in [0.5, 0.1, 0.01, 0.0001] {
                let bad = with_base(&input, s.truth.base.map(|b| b * factor));
                let a = analyze_with(&bad, Some(hint)).unwrap();
                assert_eq!(
                    a.base.rgb,
                    s.truth.base.map(|b| b * factor),
                    "used as given"
                );
                assert_eq!(a.frame, want.frame, "rebate {rebate}, base x{factor}");
                let worst = rendered(&bad, &a)
                    .data
                    .iter()
                    .zip(&picture.data)
                    .map(|(a, b)| (a - b).abs())
                    .fold(0.0, f32::max);
                // Hot pixels are far above white; the difference is relative there.
                assert!(worst < 2e-3, "rebate {rebate}, base x{factor}: {worst}");
            }
        }
    }

    const CAMERA_BASE: [f32; 3] = [0.76, 0.475, 0.304];
    /// Unclipped bare light: what a carrier's opening or a sprocket hole reads.
    const BARE: f32 = 0.95;

    /// A 600 x 400 frame without a carrier: a picture of patches inside `picture` (x, y, width,
    /// height in pixels), and `outside` everywhere else.
    fn frame_in(picture: [usize; 4], outside: impl Fn(usize, usize) -> [f32; 3]) -> PipelineInput {
        let [left, top, width, height] = picture;
        let mut data = Vec::with_capacity(600 * 400 * 3);
        for y in 0..400usize {
            for x in 0..600usize {
                if (left..left + width).contains(&x) && (top..top + height).contains(&y) {
                    let density = 0.2 + 0.1 * ((x / 12 * 7 + y / 12 * 3) % 14) as f32;
                    data.extend(CAMERA_BASE.map(|b| b * 10f32.powf(-density)));
                } else {
                    data.extend(outside(x, y));
                }
            }
        }
        PipelineInput {
            rgb: Arc::new(ImageF32::new(600, 400, 3, data).unwrap()),
            ir: None,
            film_base: None,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::RgbTriplet,
        }
    }

    fn with_sprocket_holes() -> (PipelineInput, [f32; 4]) {
        let input = PipelineInput {
            rgb: Arc::new(sprocket_scan()),
            ..frame_in([0; 4], |_, _| [0.0; 3])
        };
        (input, SPROCKET_PICTURE)
    }

    /// A scan whose film is narrower than the opening, with bare light beside it.
    fn with_bare_light() -> (PipelineInput, [f32; 4]) {
        let input = frame_in([28, 28, 544, 344], |x, y| {
            if (12..588).contains(&x) && (12..388).contains(&y) {
                CAMERA_BASE
            } else {
                [BARE; 3]
            }
        });
        let edges = [28.0 / 600.0, 28.0 / 400.0, 572.0 / 600.0, 372.0 / 400.0];
        (input, edges)
    }

    fn assert_crop(a: &Analysis, edges: [f32; 4], context: &str) {
        let r = a.frame.rect;
        let got = [r.x, r.y, r.x + r.w, r.y + r.h];
        for (got, want) in got.iter().zip(edges) {
            assert!((got - want).abs() <= 0.01, "{context}: {r:?} vs {edges:?}");
        }
    }

    fn trusting(input: &PipelineInput, base: [f32; 3]) -> PipelineInput {
        PipelineInput {
            film_base: Some(base),
            film_base_trusted: true,
            ..input.clone()
        }
    }

    #[test]
    fn a_trusted_base_finds_the_frame_with_sprocket_holes_or_bare_light_in_view() {
        for (name, (input, edges)) in [
            ("sprocket holes", with_sprocket_holes()),
            ("bare light", with_bare_light()),
        ] {
            let a = analyze(&trusting(&input, CAMERA_BASE)).unwrap();
            assert_crop(&a, edges, name);
        }
    }

    #[test]
    fn a_trusted_base_that_finds_no_frame_gives_way_to_the_frames_own() {
        let s = scan(600, 400, 40);
        let wrong = s.truth.base.map(|b| b * 0.05);
        let a = analyze(&trusting(&input_of(&s, None), wrong)).unwrap();
        assert_eq!(a.base.rgb, wrong, "used as given");
        assert_frame_matches(&s, &a);
    }

    #[test]
    fn a_guess_twenty_times_too_dark_cannot_move_the_crop() {
        let s = blobs(16);
        let input = in_carrier(&s, 0.03);
        let want = analyze(&input).unwrap().frame;
        let a = analyze(&with_base(&input, s.truth.base.map(|b| b * 0.05))).unwrap();
        assert_eq!(a.frame, want);
    }

    #[test]
    fn detection_takes_the_frames_own_base_unless_it_is_a_guess_the_given_one_covers() {
        let used = [0.8, 0.5, 0.3];
        let own = |rgb: [f32; 3], confidence: f32| BaseEstimate { rgb, confidence };
        // A measured rebate counts, whether the given base is darker or brighter.
        assert_eq!(
            detection_base(own([0.4, 0.3, 0.2], 0.1), used),
            [0.4, 0.3, 0.2]
        );
        assert_eq!(
            detection_base(own([0.9, 0.6, 0.4], 0.9), used),
            [0.9, 0.6, 0.4]
        );
        // A guess no brighter than the given base does not speak against it.
        assert_eq!(detection_base(own([0.4, 0.3, 0.2], 0.0), used), used);
        assert_eq!(detection_base(own([0.82, 0.5, 0.3], 0.0), used), used);
        // Film brighter than the given base: that base is too dark.
        assert_eq!(
            detection_base(own([0.4, 0.6, 0.2], 0.0), used),
            [0.4, 0.6, 0.2]
        );
    }

    #[test]
    fn an_image_without_a_measurable_base_is_analyzed_all_the_same() {
        for value in [0.0, 1.0, f32::NAN, f32::INFINITY] {
            let image = ImageF32::new(200, 150, 3, vec![value; 200 * 150 * 3]).unwrap();
            let input = PipelineInput {
                rgb: Arc::new(image),
                ir: None,
                film_base: None,
                film_base_trusted: false,
                light: None,
                full_long_edge: None,
                kind: FrameKind::ScanRgbIr,
            };
            for film_type in [FilmType::ColorNegative, FilmType::BwSilver] {
                let a = analyze_for_film(
                    &input,
                    None,
                    Look::Neutral,
                    BalanceMethod::Off,
                    None,
                    film_type,
                )
                .unwrap();
                assert_eq!(a.base.confidence, 0.0, "{value}");
                assert!(a.base.rgb.iter().all(|v| v.is_finite() && *v > 0.0));
            }
        }
    }

    #[test]
    fn a_non_rgb_scan_is_rejected() {
        let gray = PipelineInput {
            rgb: Arc::new(ImageF32::zeros(8, 8, 1).unwrap()),
            ir: None,
            film_base: None,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        };
        assert_eq!(analyze(&gray).unwrap_err().code, ErrorCode::InvalidInput);
    }

    /// Analysis of a 21 MP scan (proxy, base, frame, levels, render, histogram); run with
    /// `cargo test -p gtp-app --release -- --ignored --nocapture` to see the time.
    #[test]
    #[ignore = "timing run, not a check"]
    fn time_analysis_of_a_21_megapixel_scan() {
        // The generator stops at 4096 px a side, so each pixel of a 2808 x 1872 negative is
        // doubled in both directions to reach 5616 x 3744 (21 MP) with the same layout.
        let s = scan(2808, 1872, 100);
        let (w, h) = (s.image.width as usize, s.image.height as usize);
        let mut data = Vec::with_capacity(w * h * 12);
        for y in 0..h * 2 {
            for x in 0..w * 2 {
                let at = ((y / 2) * w + x / 2) * 3;
                data.extend_from_slice(&s.image.data[at..at + 3]);
            }
        }
        let big = ImageF32::new(w as u32 * 2, h as u32 * 2, 3, data).unwrap();
        let input = PipelineInput {
            rgb: Arc::new(big),
            ir: None,
            film_base: None,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        };
        let start = std::time::Instant::now();
        let a = analyze(&input).unwrap();
        eprintln!(
            "analysis of 21 MP: {:?} (confidence {:.2})",
            start.elapsed(),
            a.frame.confidence
        );
    }

    /// Which sides of a capture a carrier covers: left, top, right, bottom.
    type Sides = [bool; 4];
    const LEFT_RIGHT: Sides = [true, false, true, false];
    const TOP_BOTTOM: Sides = [false, true, false, true];
    const ALL_SIDES: Sides = [true; 4];

    /// A capture with a carrier and what is known about where the film is.
    struct Carried {
        input: PipelineInput,
        /// 1 where the film is, 0 where the carrier is.
        film: ImageF32,
    }

    /// How a carrier's edge looks: tilted against the film, and fading over some pixels.
    #[derive(Debug, Clone, Copy, Default)]
    struct Edge {
        tilt_deg: f32,
        fade_px: f32,
    }

    /// `s` inside an opaque carrier [`MARGIN`] pixels wide on `sides`, that lets the share `stray`
    /// of the film base through, with a few hot pixels. A tilted or soft edge eats into the film.
    fn carried(s: &Synthetic, sides: Sides, stray: f32, edge: Edge) -> Carried {
        let (w, h) = (s.image.width as usize, s.image.height as usize);
        let [left, top, right, bottom] = sides.map(|on| if on { MARGIN } else { 0 });
        let (width, height) = (w + left + right, h + top + bottom);
        let (sin, cos) = edge.tilt_deg.to_radians().sin_cos();
        let mut data = Vec::with_capacity(width * height * 3);
        let mut film = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                // How far inside the carrier's opening the pixel is, negative on the carrier.
                let dx = x as f32 + 0.5 - (left as f32 + w as f32 / 2.0);
                let dy = y as f32 + 0.5 - (top as f32 + h as f32 / 2.0);
                let (u, v) = (dx * cos + dy * sin, dy * cos - dx * sin);
                let eat = (sin.abs() * w.max(h) as f32 / 2.0).ceil();
                let (half_w, half_h) = (w as f32 / 2.0 - eat, h as f32 / 2.0 - eat);
                let mut inside = f32::MAX;
                for (on, distance) in
                    sides
                        .iter()
                        .zip([u + half_w, v + half_h, half_w - u, half_h - v])
                {
                    if *on {
                        inside = inside.min(distance);
                    }
                }
                let share = if edge.fade_px > 0.0 {
                    (inside / edge.fade_px + 0.5).clamp(0.0, 1.0)
                } else if inside > 0.0 {
                    1.0
                } else {
                    0.0
                };
                film.extend([if share >= 1.0 { 1.0 } else { 0.0 }; 3]);
                if (y * width + x) % 997 == 0 {
                    data.extend([1.0; 3]);
                    continue;
                }
                let on_film = (left..left + w).contains(&x) && (top..top + h).contains(&y);
                let at = if on_film {
                    Some(((y - top) * w + x - left) * 3)
                } else {
                    None
                };
                for c in 0..3 {
                    let dark = s.truth.base[c] * stray;
                    let lit = at.map_or(dark, |at| s.image.data[at + c]);
                    data.push(lit * share + dark * (1.0 - share));
                }
            }
        }
        let image = |data| ImageF32::new(width as u32, height as u32, 3, data).unwrap();
        Carried {
            input: PipelineInput {
                rgb: Arc::new(image(data)),
                ir: None,
                film_base: None,
                film_base_trusted: false,
                light: None,
                full_long_edge: None,
                kind: FrameKind::RgbTriplet,
            },
            film: image(film),
        }
    }

    fn as_scan(input: &PipelineInput) -> PipelineInput {
        PipelineInput {
            kind: FrameKind::ScanRgbIr,
            ..input.clone()
        }
    }

    /// The normalized crop of an analysis, as the levels see it without a mask. The test captures
    /// are smaller than the proxy, so it is the capture itself.
    fn levels_crop(input: &PipelineInput, a: &Analysis) -> ImageF32 {
        assert!(input.rgb.width.max(input.rgb.height) <= PREVIEW_EDGE);
        let mut normalized = (*input.rgb).clone();
        normalize(&mut normalized, a.base.rgb).unwrap();
        crop_of(&normalized, a)
    }

    fn crop_of(image: &ImageF32, a: &Analysis) -> ImageF32 {
        let crop_only = Geometry {
            crop: a.frame.rect,
            ..Geometry::default()
        };
        gtp_edit::apply_geometry(image, &crop_only).unwrap()
    }

    /// [`levels_crop`] with everything that is not film left out: the perfect mask.
    fn film_crop(c: &Carried, a: &Analysis) -> ImageF32 {
        let mut frame = levels_crop(&c.input, a);
        for (sample, film) in frame.data.iter_mut().zip(&crop_of(&c.film, a).data) {
            if *film < 0.5 {
                *sample = f32::NAN;
            }
        }
        frame
    }

    fn film_levels(c: &Carried, a: &Analysis) -> Invert {
        auto_levels(
            &film_crop(c, a),
            DEFAULT_LOW_PERCENTILE,
            DEFAULT_HIGH_PERCENTILE,
        )
        .unwrap()
    }

    /// The largest difference between two pairs of points, in density.
    fn apart(a: &Invert, b: &Invert) -> f32 {
        (0..3)
            .map(|c| {
                let black = (a.black[c] - b.black[c]).abs();
                black.max((a.white[c] - b.white[c]).abs())
            })
            .fold(0.0, f32::max)
    }

    fn picture(pattern: Pattern, rebate: u32) -> Synthetic {
        synthetic::negative(
            8,
            &Params {
                width: 480,
                height: 360,
                rebate: [rebate; 4],
                pattern,
                noise: 0.01,
                ..Params::default()
            },
        )
        .unwrap()
    }

    /// The levels of a carried capture are those of its film alone, for every side, stray light and
    /// with and without a hint.
    fn assert_levels_of_the_film(pattern: Pattern, rebate: u32) {
        let s = picture(pattern, rebate);
        let hint = FrameHint {
            aspect: 4.0 / 3.0,
            size: None,
        };
        let mut wrong = Vec::new();
        for sides in [LEFT_RIGHT, TOP_BOTTOM, ALL_SIDES] {
            for stray in [0.0, 0.01, 0.02, 0.05] {
                let c = carried(&s, sides, stray, Edge::default());
                for hint in [None, Some(hint)] {
                    let a = analyze_with(&c.input, hint).unwrap();
                    let off = apart(&a.auto_recipe.invert, &film_levels(&c, &a));
                    if off > 0.05 {
                        wrong.push((sides, stray, hint.is_some(), off));
                    }
                }
            }
        }
        assert!(wrong.is_empty(), "{pattern:?}, rebate {rebate}: {wrong:?}");
    }

    #[test]
    fn a_wedge_in_a_carrier_gets_the_levels_of_its_film() {
        assert_levels_of_the_film(Pattern::Wedge, 16);
    }

    #[test]
    fn a_gradient_in_a_carrier_gets_the_levels_of_its_film() {
        assert_levels_of_the_film(Pattern::Gradient, 16);
    }

    #[test]
    fn a_picture_in_a_carrier_gets_the_levels_of_its_film() {
        assert_levels_of_the_film(Pattern::Blobs, 16);
    }

    #[test]
    fn a_picture_without_a_rebate_in_a_carrier_gets_the_levels_of_its_film() {
        assert_levels_of_the_film(Pattern::Blobs, 0);
    }

    #[test]
    fn a_slightly_tilted_or_soft_carrier_edge_is_left_out_too() {
        let s = picture(Pattern::Blobs, 16);
        for edge in [
            Edge {
                tilt_deg: 0.5,
                fade_px: 0.0,
            },
            Edge {
                tilt_deg: 0.0,
                fade_px: 6.0,
            },
        ] {
            let c = carried(&s, ALL_SIDES, 0.0, edge);
            let a = analyze(&c.input).unwrap();
            let off = apart(&a.auto_recipe.invert, &film_levels(&c, &a));
            assert!(off <= 0.05, "{edge:?}: {off}");
            let whole = levels_of(&levels_crop(&c.input, &a));
            assert!(
                apart(&whole, &film_levels(&c, &a)) > 0.3,
                "{edge:?}: the carrier would set the levels"
            );
        }
    }

    #[test]
    fn the_preview_and_histogram_show_the_carrier_and_no_masked_value() {
        let c = carried(
            &picture(Pattern::Blobs, 16),
            ALL_SIDES,
            0.01,
            Edge::default(),
        );
        let a = analyze(&c.input).unwrap();
        let image = rendered(&c.input, &a);
        assert!(image.data.iter().all(|v| v.is_finite()));
        assert_eq!(
            a.histogram,
            histogram(&to_rgba8_srgb(&image).unwrap()),
            "the histogram of the plain render"
        );
    }

    /// A picture whose top `share` is a sky of one dense tone, reaching the sides of the film.
    fn with_sky(mut s: Synthetic, density: f32, share: f32) -> Synthetic {
        let f = s.truth.frame;
        let width = s.image.width as usize;
        let sky = (f.h as f32 * share) as u32;
        for y in f.y..f.y + sky {
            for x in f.x..f.x + f.w {
                let at = (y as usize * width + x as usize) * 3;
                let grain = 1.0 + 0.01 * (((x * 7 + y * 13) % 11) as f32 / 5.0 - 1.0);
                let tone = [density, density + 0.12, density + 0.25];
                let samples = &mut s.image.data[at..at + 3];
                for ((sample, base), tone) in samples.iter_mut().zip(s.truth.base).zip(tone) {
                    *sample = base * 10f32.powf(-tone) * grain;
                }
            }
        }
        s
    }

    #[test]
    fn a_dense_sky_up_to_the_film_edge_is_kept_beside_a_carrier() {
        for density in [1.2, 1.7, 2.3] {
            let s = with_sky(picture(Pattern::Blobs, 16), density, 0.3);
            for sides in [LEFT_RIGHT, TOP_BOTTOM, ALL_SIDES] {
                for stray in [0.0, 0.01, 0.05] {
                    let c = carried(&s, sides, stray, Edge::default());
                    let a = analyze(&c.input).unwrap();
                    let off = apart(&a.auto_recipe.invert, &film_levels(&c, &a));
                    assert!(
                        off <= 0.05,
                        "sky {density}, {sides:?}, stray {stray}: {off}"
                    );
                }
            }
        }
    }

    /// What [`analyze`] of `input` read as a scan should find when it leaves out what the capture's
    /// `camera` analysis leaves out: the same but for the margin, which the histogram follows.
    fn as_scanned(input: &PipelineInput, camera: &Analysis) -> Analysis {
        let mut want = camera.clone();
        want.auto_recipe.invert = with_scan_margin(want.auto_recipe.invert);
        let preview = rendered(&as_scan(input), &want);
        want.histogram = histogram(&to_rgba8_srgb(&preview).unwrap());
        want
    }

    #[test]
    fn a_capture_without_a_carrier_is_analyzed_as_a_scan_but_for_the_margin() {
        let hint = FrameHint {
            aspect: 4.0 / 3.0,
            size: None,
        };
        let mut pictures = Vec::new();
        for rebate in [16, 0] {
            for pattern in [Pattern::Wedge, Pattern::Gradient, Pattern::Blobs] {
                pictures.push(picture(pattern, rebate));
            }
            for density in [1.2, 1.7, 2.3] {
                pictures.push(with_sky(picture(Pattern::Blobs, rebate), density, 0.3));
            }
        }
        for (n, s) in pictures.iter().enumerate() {
            let input = PipelineInput {
                kind: FrameKind::RgbTriplet,
                ..input_of(s, None)
            };
            for hint in [None, Some(hint)] {
                let camera = analyze_with(&input, hint).unwrap();
                let scanned = analyze_with(&as_scan(&input), hint).unwrap();
                let want = as_scanned(&input, &camera);
                assert_eq!(scanned, want, "picture {n}, hint {}", hint.is_some());
            }
        }
    }

    #[test]
    fn a_scan_with_dark_holder_strips_gets_the_levels_of_its_picture() {
        // The LS-50 holder: an unlit strip down both long sides of the scan.
        let s = picture(Pattern::Blobs, 0);
        let mut image = s.image.clone();
        let (w, h) = (image.width as usize, image.height as usize);
        for y in (0..12).chain(h - 12..h) {
            image.data[y * w * 3..(y + 1) * w * 3].fill(0.003);
        }
        let input = PipelineInput {
            rgb: Arc::new(image),
            film_base: Some(s.truth.base),
            ..input_of(&s, None)
        };
        let a = analyze(&input).unwrap();
        let r = a.frame.rect;
        assert!(r.y == 0.0 && r.h == 1.0, "the crop keeps the strips: {r:?}");
        // The strips with the margin the mask takes in.
        let film = without(&input, |_, y| !(15..h - 15).contains(&y));
        let picture = levels_of(&crop_of(&film, &a));
        assert_close(&a.auto_recipe.invert, &with_scan_margin(picture), "strips");
        // The whole crop would give other points, so the test can tell.
        assert!(apart(&levels_of(&levels_crop(&input, &a)), &picture) > 0.2);
        // Bit for bit what a camera capture, which leaves the same strips out, gets.
        let camera = analyze(&PipelineInput {
            kind: FrameKind::RgbTriplet,
            ..input.clone()
        })
        .unwrap();
        assert_eq!(a.frame.rect, camera.frame.rect);
        assert_eq!(
            a.auto_recipe.invert,
            with_scan_margin(camera.auto_recipe.invert)
        );
    }

    #[test]
    fn a_dense_side_of_a_picture_cut_out_of_its_rebate_is_not_taken_for_carrier() {
        // The wedge ends in its densest step along the right, about as dense as the carrier at this
        // stray light, and detection crops to the frame: the carrier is outside the crop, with lit
        // rebate between.
        let c = carried(&bw_scan(), LEFT_RIGHT, 0.01, Edge::default());
        let camera = analyze(&c.input).unwrap();
        let scanned = analyze(&as_scan(&c.input)).unwrap();
        assert_eq!(scanned, as_scanned(&c.input, &camera));
    }

    #[test]
    fn a_black_and_white_capture_gets_its_weights_and_levels_from_the_film() {
        let s = picture(Pattern::Blobs, 16);
        for sides in [LEFT_RIGHT, ALL_SIDES] {
            let c = carried(&s, sides, 0.0, Edge::default());
            let analyse = |input: &PipelineInput| {
                analyze_for_film(
                    input,
                    None,
                    Look::Neutral,
                    BalanceMethod::Off,
                    None,
                    FilmType::BwSilver,
                )
                .unwrap()
            };
            let a = analyse(&c.input);
            let want = auto_levels_combined(
                &film_crop(&c, &a),
                DEFAULT_LOW_PERCENTILE,
                DEFAULT_HIGH_PERCENTILE,
            )
            .unwrap();
            let got = a.auto_recipe.invert;
            assert!(apart(&got, &want) <= 0.05, "{sides:?}: {got:?} vs {want:?}");
            let (weights, wanted) = (got.combine.unwrap(), want.combine.unwrap());
            for channel in 0..3 {
                assert!(
                    (weights[channel] - wanted[channel]).abs() <= 0.03,
                    "{sides:?}: {weights:?} vs {wanted:?}"
                );
            }
            // With the whole crop, the carrier would set the white point.
            let whole = auto_levels_combined(
                &levels_crop(&c.input, &a),
                DEFAULT_LOW_PERCENTILE,
                DEFAULT_HIGH_PERCENTILE,
            )
            .unwrap();
            assert!(apart(&whole, &want) > 0.3);
        }
    }

    #[test]
    fn the_grey_world_balance_of_a_capture_is_that_of_its_film() {
        let s = picture(Pattern::Blobs, 16);
        // With no stray light the carrier stays in the crop and sets the levels; with a lot of it
        // the carrier inverts to a mid-tone, which the balance would count.
        for stray in [0.0, 0.1] {
            let c = carried(&s, ALL_SIDES, stray, Edge::default());
            let a = analyze_with_balance(
                &c.input,
                None,
                Look::Neutral,
                LevelsPercentiles::DEFAULT,
                BalanceMethod::GreyWorld,
            )
            .unwrap();
            let mut inverted = film_crop(&c, &a);
            let film: Vec<bool> = inverted.data.iter().map(|v| v.is_finite()).collect();
            gtp_negative::invert(&mut inverted, &film_levels(&c, &a)).unwrap();
            for (sample, film) in inverted.data.iter_mut().zip(film) {
                if !film {
                    *sample = f32::NAN;
                }
            }
            let want = gtp_edit::balance_color(
                &inverted,
                BalanceMethod::GreyWorld,
                &Recipe::default().color,
            )
            .unwrap();
            let got = a.balance.expect("a balance");
            let want = [want.red_cyan, want.green_magenta, want.blue_yellow];
            for axis in 0..3 {
                assert!(
                    (got[axis] - want[axis]).abs() <= 1.0,
                    "stray {stray}: {got:?} vs {want:?}"
                );
            }
        }
    }

    const SCAN_BASE: [f32; 3] = [0.6, 0.35, 0.2];
    /// The raw value of the scanner light past the film, in every channel.
    const WHITE: f32 = 0.98;
    /// That light as a multiple of [`SCAN_BASE`]: densities -0.21, -0.45 and -0.69.
    const CLEAR: [f32; 3] = [WHITE / 0.6, WHITE / 0.35, WHITE / 0.2];
    /// The film holder, as a multiple of the film base: density 2.4.
    const HOLDER: [f32; 3] = [0.004; 3];

    /// [`scan_on`] with [`SCAN_BASE`].
    fn scan_with(
        width: usize,
        height: usize,
        over: impl Fn(usize, usize) -> Option<[f32; 3]>,
    ) -> PipelineInput {
        scan_on(SCAN_BASE, width, height, over)
    }

    /// A scan of `width` x `height` of a film with the base `base`, with no rebate: 12-pixel patches
    /// of densities 0.2 to 1.5, green and blue curved against red so there is a balance to find.
    /// `over` puts something else at some pixels, as a multiple of the film base. The base is given
    /// and trusted.
    fn scan_on(
        base: [f32; 3],
        width: usize,
        height: usize,
        over: impl Fn(usize, usize) -> Option<[f32; 3]>,
    ) -> PipelineInput {
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                let d = 0.2 + 0.1 * ((x / 12 * 7 + y / 12 * 3) % 14) as f32;
                let film = [d, d * d / 1.5 + 0.1, d.sqrt()].map(|d| 10f32.powf(-d));
                let relative = over(x, y).unwrap_or(film);
                data.extend([0, 1, 2].map(|c| relative[c] * base[c]));
            }
        }
        PipelineInput {
            rgb: Arc::new(ImageF32::new(width as u32, height as u32, 3, data).unwrap()),
            ir: None,
            film_base: Some(base),
            film_base_trusted: true,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        }
    }

    /// The same scan with a base that is only a guess: no clear light is searched for.
    fn guessed(input: &PipelineInput) -> PipelineInput {
        PipelineInput {
            film_base_trusted: false,
            ..input.clone()
        }
    }

    /// The normalized scan of `input` with the pixels `drop` names left out.
    fn without(input: &PipelineInput, drop: impl Fn(usize, usize) -> bool) -> ImageF32 {
        let mut frame = (*input.rgb).clone();
        normalize(&mut frame, input.film_base.unwrap()).unwrap();
        let width = frame.width as usize;
        for (at, pixel) in frame.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if drop(at % width, at / width) {
                *pixel = [f32::NAN; 3];
            }
        }
        frame
    }

    fn levels_of(frame: &ImageF32) -> Invert {
        auto_levels(frame, DEFAULT_LOW_PERCENTILE, DEFAULT_HIGH_PERCENTILE).unwrap()
    }

    fn assert_close(got: &Invert, want: &Invert, context: &str) {
        for c in 0..3 {
            assert!(
                (got.black[c] - want.black[c]).abs() <= 0.01
                    && (got.white[c] - want.white[c]).abs() <= 0.01,
                "{context}: {got:?} vs {want:?}"
            );
        }
    }

    /// The levels of the scan `input` are those without the pixels `drop` names, plus the margin,
    /// and would not be with a guessed base.
    fn assert_left_out(
        input: &PipelineInput,
        drop: impl Fn(usize, usize) -> bool,
        context: &str,
    ) -> Analysis {
        let a = analyze(input).unwrap();
        assert_eq!(a.frame.rect, Crop::default(), "{context}");
        assert_close(
            &a.auto_recipe.invert,
            &with_scan_margin(levels_of(&without(input, drop))),
            context,
        );
        let before = analyze(&guessed(input)).unwrap().auto_recipe.invert;
        assert!(
            before.black[1] < a.auto_recipe.invert.black[1] - 0.1,
            "{context}: {before:?}"
        );
        a
    }

    /// The levels of `input` are those of the whole frame, bit for bit, a scan's with the margin.
    fn assert_counted(input: &PipelineInput, context: &str) {
        let a = analyze(input).unwrap();
        assert_eq!(a.frame.rect, Crop::default(), "{context}");
        let whole = levels_of(&without(input, |_, _| false));
        let want = match input.kind {
            FrameKind::ScanRgbIr => with_scan_margin(whole),
            FrameKind::RgbTriplet => whole,
        };
        assert_eq!(a.auto_recipe.invert, want, "{context}");
    }

    #[test]
    fn a_clear_strip_at_any_edge_of_a_scan_does_not_set_its_levels() {
        // Six pixels from the left, the top, the right and the bottom.
        for side in 0..4 {
            let strip = move |x: usize, y: usize| [x, y, 299 - x, 199 - y][side] < 6;
            let input = scan_with(300, 200, |x, y| strip(x, y).then_some(CLEAR));
            assert_left_out(&input, strip, &format!("side {side}"));
        }
    }

    #[test]
    fn a_tilted_strip_and_one_of_a_single_row_are_left_out() {
        // From 12 rows deep at the left to 1 at the right.
        let tilted = |x: usize, y: usize| y >= 188 + x * 11 / 299;
        let input = scan_with(300, 200, |x, y| tilted(x, y).then_some(CLEAR));
        assert_left_out(&input, tilted, "tilted");
        let row = |_: usize, y: usize| y == 0;
        let input = scan_with(300, 100, |x, y| row(x, y).then_some(CLEAR));
        assert_left_out(&input, row, "one row");
    }

    #[test]
    fn light_clear_in_one_colour_only_is_left_out() {
        // A nearly clear base, as of Vision3 500T: the white light is hardly brighter than it in
        // red and green. It clips, as on the reference scans, so the film base finder takes it for
        // bare light and the frame detection keeps it in the crop.
        let base = [0.92, 0.86, 0.64];
        let strip = |_: usize, y: usize| y >= 192;
        let light = base.map(|b| 1.0 / b);
        let input = scan_on(base, 300, 200, |x, y| strip(x, y).then_some(light));
        let a = analyze(&input).unwrap();
        assert_eq!(a.frame.rect, Crop::default());
        let a = a.auto_recipe.invert;
        let film = with_scan_margin(levels_of(&without(&input, strip)));
        assert_close(&a, &film, "blue only");
        let whole = levels_of(&without(&input, |_, _| false));
        assert!(whole.black[2] < a.black[2] - 0.1, "{whole:?}");
    }

    #[test]
    fn the_dark_holder_strips_are_left_out_together_with_a_clear_strip() {
        let holder = |x: usize| !(8..292).contains(&x);
        let strip = move |x: usize, y: usize| !holder(x) && y >= 192;
        let input = scan_with(300, 200, |x, y| {
            if holder(x) {
                Some(HOLDER)
            } else {
                strip(x, y).then_some(CLEAR)
            }
        });
        let both = |x: usize, y: usize| holder(x) || strip(x, y);
        let a = assert_left_out(&input, both, "holder");
        // With the holder's strips counted the white point would be theirs, near 2.4.
        assert!(
            a.auto_recipe.invert.white[0] < 1.7,
            "{:?}",
            a.auto_recipe.invert
        );
    }

    #[test]
    fn a_scan_without_a_strip_is_measured_bit_for_bit_from_all_of_it() {
        let input = scan_with(300, 200, |_, _| None);
        let with = |input: &PipelineInput| {
            let grey_world = BalanceMethod::GreyWorld;
            analyze_with_balance(
                input,
                None,
                Look::Neutral,
                LevelsPercentiles::DEFAULT,
                grey_world,
            )
            .unwrap()
        };
        let (now, before) = (with(&input), with(&guessed(&input)));
        assert_eq!(now.auto_recipe, before.auto_recipe);
        assert_eq!(now.histogram, before.histogram);
        assert_counted(&input, "no strip");
    }

    #[test]
    fn bright_shadows_inside_the_picture_and_light_along_part_of_a_side_still_count() {
        let shadow = scan_with(300, 200, |x, y| {
            ((40..200).contains(&x) && (50..90).contains(&y)).then_some(CLEAR)
        });
        assert_counted(&shadow, "inside");
        let part = scan_with(300, 200, |x, y| (y >= 180 && x < 130).then_some(CLEAR));
        assert_counted(&part, "part of a side");
    }

    #[test]
    fn a_trusted_base_that_is_too_dark_does_not_take_film_for_light() {
        // The orange rebate of a frame brighter than its roll, under the roll's base, which is
        // 1.01, 1.86 and 1.87 times too dark for it (Vision3 250D 0004).
        let rebate = [1.0, 0.724, 0.439];
        let base = [0.99, 0.389, 0.235];
        for share in [10, 30, 50] {
            // Densities above the rebate: 0 is the rebate itself, the rest is the thin part of
            // the negative.
            for thin in [0.0, 0.02, 0.05] {
                let area = [0, 1, 2].map(|c| rebate[c] / base[c] * 10f32.powf(-thin));
                let area_at = |_: usize, y: usize| y >= 200 - 2 * share;
                let input = scan_on(base, 300, 200, |x, y| area_at(x, y).then_some(area));
                let context = format!("{share} % at density {thin}");
                // Without the frame detection, which would cut a band this even off the crop.
                let frame = without(&input, |_, _| false);
                let whole = levels_of(&frame);
                assert_ne!(levels_of(&without(&input, area_at)), whole, "{context}");
                let kind = FrameKind::ScanRgbIr;
                let mask = levels_mask(kind, &frame, &frame, &Crop::default(), Some(base));
                let film = FilmType::ColorNegative;
                let percentiles = LevelsPercentiles::DEFAULT;
                let got = frame_levels(kind, &frame, mask.as_ref(), film, percentiles).unwrap();
                assert_eq!(got, with_scan_margin(whole), "{context}");
            }
        }
        // The same through the analysis, with 30 % at the top, which the detection keeps.
        for thin in [0.0, 0.02, 0.05] {
            let area = [0, 1, 2].map(|c| rebate[c] / base[c] * 10f32.powf(-thin));
            let input = scan_on(base, 300, 200, |_, y| (y < 60).then_some(area));
            assert_counted(&input, &format!("analyzed at density {thin}"));
        }
    }

    #[test]
    fn a_guessed_base_and_a_camera_capture_keep_the_strip() {
        // A nearly clear base and film of little range, so that nothing is an unlit carrier and
        // only a search for light could change the levels.
        let base = [0.92, 0.86, 0.64];
        let light = base.map(|b| 1.0 / b);
        let input = scan_on(base, 300, 200, |x, y| {
            let film = 10f32.powf(-0.05 * ((x / 12 + y / 12) % 5) as f32);
            Some(if y >= 192 { light } else { [film; 3] })
        });
        let frame = without(&input, |_, _| false);
        assert_eq!(unlit_edges(&frame, &frame, [0, 0]), None);
        assert!(clear_edges(&frame, base).is_some());
        assert_counted(&guessed(&input), "guessed");
        let camera = PipelineInput {
            kind: FrameKind::RgbTriplet,
            ..input.clone()
        };
        assert_counted(&camera, "camera");
    }

    #[test]
    fn a_measured_base_decides_by_its_own_confidence() {
        // No base given, and a picture with no rebate: the base is a guess, here the bright end
        // of the film, and the clipped light along the bottom counts.
        let guess = PipelineInput {
            film_base: None,
            film_base_trusted: false,
            ..scan_with(300, 200, |_, y| (y >= 192).then_some(CLEAR))
        };
        let a = analyze(&guess).unwrap();
        assert!(a.base.confidence < FILM_BASE_MIN_CONFIDENCE, "{:?}", a.base);
        let mut frame = (*guess.rgb).clone();
        normalize(&mut frame, a.base.rgb).unwrap();
        let whole = levels_of(&crop_of(&frame, &a));
        assert_eq!(a.auto_recipe.invert, with_scan_margin(whole));
        assert!(whole.black[2] < -0.15, "{whole:?}");

        // Rebate on three sides, the light right after the picture: the measured base is good.
        let rebate = |x: usize, y: usize| !(16..284).contains(&x) || y < 16;
        let measured = PipelineInput {
            film_base: None,
            film_base_trusted: false,
            ..scan_with(300, 200, |x, y| {
                if y >= 192 {
                    Some(CLEAR)
                } else {
                    rebate(x, y).then_some([1.0; 3])
                }
            })
        };
        let a = analyze(&measured).unwrap();
        assert!(
            a.base.confidence >= FILM_BASE_MIN_CONFIDENCE,
            "{:?}",
            a.base
        );
        let r = a.frame.rect;
        assert!(r.y + r.h > 0.999, "the light is in the crop: {r:?}");
        assert!(a.auto_recipe.invert.black[1] >= 0.0, "{:?}", a.auto_recipe);
    }

    #[test]
    fn the_colour_balance_of_a_scan_follows_levels_that_leave_the_light_out() {
        let balanced = |input: &PipelineInput| {
            let grey_world = BalanceMethod::GreyWorld;
            analyze_with_balance(
                input,
                None,
                Look::Neutral,
                LevelsPercentiles::DEFAULT,
                grey_world,
            )
            .unwrap()
            .balance
            .unwrap()
        };
        // Small enough that the balance reads every pixel.
        let input = scan_with(200, 150, |_, y| (y >= 130).then_some(CLEAR));
        // The scan with the strip and its soft edge cut off.
        let film = scan_with(200, 128, |_, _| None);
        let (got, want) = (balanced(&input), balanced(&film));
        let before = balanced(&guessed(&input));
        let off = |a: [f32; 3]| (0..3).map(|c| (a[c] - want[c]).abs()).fold(0.0, f32::max);
        assert!(off(got) < 0.5, "{got:?} vs {want:?}");
        assert!(off(before) > 2.0, "{before:?} vs {want:?}");
    }

    #[test]
    fn a_black_and_white_scan_leaves_the_clear_strip_out() {
        let strip = |_: usize, y: usize| y >= 192;
        let input = scan_with(300, 200, |x, y| strip(x, y).then_some(CLEAR));
        let combined = |input: &PipelineInput| {
            let method = BalanceMethod::Off;
            analyze_for_film(input, None, Look::Neutral, method, None, FilmType::BwSilver)
                .unwrap()
                .auto_recipe
                .invert
        };
        let got = combined(&input);
        assert!(got.combine.is_some());
        let film = without(&input, strip);
        let want =
            auto_levels_combined(&film, DEFAULT_LOW_PERCENTILE, DEFAULT_HIGH_PERCENTILE).unwrap();
        assert_close(&got, &with_scan_margin(want), "black and white");
        assert!(combined(&guessed(&input)).black[0] < got.black[0] - 0.1);
    }

    #[test]
    fn the_preview_and_the_histogram_still_show_the_clear_strip() {
        let input = scan_with(300, 200, |_, y| (y >= 192).then_some(CLEAR));
        let a = analyze(&input).unwrap();
        let preview = render(&input, &a.auto_recipe, RenderTarget::Full).unwrap();
        assert_eq!((preview.width, preview.height), (300, 200));
        assert!(preview.data.iter().all(|v| v.is_finite()));
        // The light is darker than the black point, so it is black.
        assert!(preview.data[199 * 300 * 3..].iter().all(|v| *v == 0.0));
        assert_eq!(a.histogram.red.iter().sum::<u32>(), 300 * 200);
        assert!(a.histogram.red[0] >= 300 * 8, "{}", a.histogram.red[0]);
    }

    /// A 300 x 200 scan, or 200 x 300 when `portrait`, with a strip of the holder 8 pixels deep
    /// down both long sides, at the densities `strips`. Between them 12-pixel patches of densities
    /// 0.2 to 0.92, and clear light in the last 8 pixels before one short side when `light`.
    fn in_holder(portrait: bool, strips: [f32; 2], light: bool) -> PipelineInput {
        let (width, height) = if portrait { (200, 300) } else { (300, 200) };
        scan_with(width, height, |x, y| {
            let (along, across) = if portrait { (y, x) } else { (x, y) };
            let density = if across < 8 {
                strips[0]
            } else if across >= 192 {
                strips[1]
            } else if light && along >= 292 {
                return Some(CLEAR);
            } else {
                0.2 + 0.08 * ((x / 12 * 7 + y / 12 * 3) % 10) as f32
            };
            Some([10f32.powf(-density); 3])
        })
    }

    /// Whether a pixel of an [`in_holder`] scan is on a strip of the holder.
    fn on_holder(portrait: bool) -> impl Fn(usize, usize) -> bool {
        move |x, y| !(8..192).contains(&if portrait { x } else { y })
    }

    #[test]
    fn the_holder_strips_down_the_long_sides_are_left_out_and_the_margin_added() {
        for portrait in [false, true] {
            let input = in_holder(portrait, [2.4, 2.4], false);
            let holder = on_holder(portrait);
            let picture = levels_of(&without(&input, &holder));
            let whole = levels_of(&without(&input, |_, _| false));
            assert!(whole.white[0] > picture.white[0] + 1.0, "{whole:?}");
            // The holder is found whether or not the base can be relied on.
            for input in [input.clone(), guessed(&input)] {
                let a = analyze(&input).unwrap();
                assert_eq!(a.frame.rect, Crop::default(), "portrait {portrait}");
                assert_close(
                    &a.auto_recipe.invert,
                    &with_scan_margin(picture),
                    &format!("portrait {portrait}"),
                );
            }
        }
    }

    #[test]
    fn a_guessed_base_leaves_the_holder_out_but_not_the_clear_light() {
        for portrait in [false, true] {
            let input = in_holder(portrait, [2.4, 2.4], true);
            let holder = on_holder(portrait);
            let light = |x: usize, y: usize| !holder(x, y) && (if portrait { y } else { x }) >= 292;
            let both = |x: usize, y: usize| holder(x, y) || light(x, y);
            for (input, want) in [
                (input.clone(), levels_of(&without(&input, both))),
                (guessed(&input), levels_of(&without(&input, &holder))),
            ] {
                let a = analyze(&input).unwrap();
                assert_eq!(a.frame.rect, Crop::default(), "portrait {portrait}");
                assert_close(
                    &a.auto_recipe.invert,
                    &with_scan_margin(want),
                    &format!("portrait {portrait}, trusted {}", input.film_base_trusted),
                );
            }
            // The two differ, so the light is what the trusted base takes out.
            let trusted = levels_of(&without(&input, both));
            let counted = levels_of(&without(&input, &holder));
            assert!(counted.black[1] < trusted.black[1] - 0.1, "{counted:?}");
        }
    }

    #[test]
    fn holder_strips_about_half_a_density_apart_are_found_and_further_apart_not() {
        for portrait in [false, true] {
            let near = in_holder(portrait, [2.4, 1.9], false);
            let picture = levels_of(&without(&near, on_holder(portrait)));
            let got = analyze(&near).unwrap().auto_recipe.invert;
            assert_close(
                &got,
                &with_scan_margin(picture),
                &format!("portrait {portrait}"),
            );
            // Not one holder: both strips count.
            let far = in_holder(portrait, [2.4, 1.6], false);
            assert_counted(&far, &format!("portrait {portrait}"));
        }
    }

    /// The points of a scan for `crop` of `input`, and its mask, as the fitting of a saved recipe
    /// finds them; the second image is the crop.
    fn cropped_points(input: &PipelineInput, crop: Crop) -> (Option<EdgeMask>, ImageF32, Invert) {
        let whole = without(input, |_, _| false);
        let geometry = Geometry {
            crop,
            ..Geometry::default()
        };
        let cropped = gtp_edit::apply_geometry(&whole, &geometry).unwrap();
        let kind = input.kind;
        let mask = levels_mask(kind, &cropped, &whole, &crop, input.film_base);
        let film = FilmType::ColorNegative;
        let percentiles = LevelsPercentiles::DEFAULT;
        let points = frame_levels(kind, &cropped, mask.as_ref(), film, percentiles).unwrap();
        (mask, cropped, points)
    }

    #[test]
    fn a_dense_sky_beside_the_holder_is_picture_with_and_without_the_strips_in_the_crop() {
        for sky in [1.2, 1.7, 1.85, 2.0, 2.1] {
            // The sky runs along one long side of the picture, right up to the holder.
            let input = scan_with(300, 200, |x, y| {
                if !(8..192).contains(&y) {
                    Some(HOLDER)
                } else {
                    let density = if y < 60 {
                        sky
                    } else {
                        0.2 + 0.08 * ((x / 12 * 7 + y / 12 * 3) % 10) as f32
                    };
                    Some([10f32.powf(-density); 3])
                }
            });
            let (mask, _, got) = cropped_points(&input, Crop::default());
            assert!(mask.is_some(), "sky {sky}");
            let picture = levels_of(&without(&input, |_, y| !(8..192).contains(&y)));
            assert!((picture.white[0] - sky).abs() < 0.01, "{picture:?}");
            assert_close(&got, &with_scan_margin(picture), &format!("sky {sky}"));

            // A crop from row 20 to row 180 holds no strip: nothing of it is left out.
            let inside = Crop {
                y: 0.1,
                h: 0.8,
                ..Crop::default()
            };
            let (mask, cropped, got) = cropped_points(&input, inside);
            assert_eq!(mask, None, "sky {sky}");
            assert_eq!(got, with_scan_margin(levels_of(&cropped)), "sky {sky}");
        }
    }

    #[test]
    fn a_black_and_white_scan_gets_one_pair_of_points_from_its_picture_between_the_strips() {
        for portrait in [false, true] {
            let input = in_holder(portrait, [2.4, 2.4], false);
            let got = analyze_for_film(
                &input,
                None,
                Look::Neutral,
                BalanceMethod::Off,
                None,
                FilmType::BwSilver,
            )
            .unwrap()
            .auto_recipe
            .invert;
            let want = auto_levels_combined(
                &without(&input, on_holder(portrait)),
                DEFAULT_LOW_PERCENTILE,
                DEFAULT_HIGH_PERCENTILE,
            )
            .unwrap();
            assert_close(
                &got,
                &with_scan_margin(want),
                &format!("portrait {portrait}"),
            );
            assert!(got.black[0] == got.black[1] && got.black[1] == got.black[2]);
            assert!(got.white[0] == got.white[1] && got.white[1] == got.white[2]);
            let (weights, wanted) = (got.combine.unwrap(), want.combine.unwrap());
            for channel in 0..3 {
                assert!(
                    (weights[channel] - wanted[channel]).abs() <= 0.01,
                    "{weights:?} vs {wanted:?}"
                );
            }
        }
    }

    #[test]
    fn the_grey_world_balance_of_a_scan_between_holder_strips_is_that_of_its_picture() {
        // Small enough that the balance reads every pixel.
        let input = scan_with(200, 150, |_, y| (!(8..142).contains(&y)).then_some(HOLDER));
        let got = analyze_with_balance(
            &input,
            None,
            Look::Neutral,
            LevelsPercentiles::DEFAULT,
            BalanceMethod::GreyWorld,
        )
        .unwrap()
        .balance
        .expect("a balance");
        // The strips with the soft edge and margin the mask takes in.
        let holder = |_: usize, y: usize| !(15..135).contains(&y);
        // The balance of the picture alone, inverted with `levels`.
        let balance_at = |levels: &Invert| {
            let mut inverted = without(&input, holder);
            let picture: Vec<bool> = inverted.data.iter().map(|v| v.is_finite()).collect();
            gtp_negative::invert(&mut inverted, levels).unwrap();
            for (sample, picture) in inverted.data.iter_mut().zip(picture) {
                if !picture {
                    *sample = f32::NAN;
                }
            }
            let start = Recipe::default().color;
            let color =
                gtp_edit::balance_color(&inverted, BalanceMethod::GreyWorld, &start).unwrap();
            [color.red_cyan, color.green_magenta, color.blue_yellow]
        };
        let off =
            |a: [f32; 3], b: [f32; 3]| (0..3).map(|c| (a[c] - b[c]).abs()).fold(0.0, f32::max);
        let want = balance_at(&with_scan_margin(levels_of(&without(&input, holder))));
        assert!(off(got, want) < 0.5, "{got:?} vs {want:?}");
        // The points of the whole scan would give another balance, so the test can tell.
        let whole = balance_at(&levels_of(&without(&input, |_, _| false)));
        assert!(off(whole, want) > 2.0, "{whole:?} vs {want:?}");
    }

    #[test]
    fn the_preview_and_the_histogram_still_show_the_holder_strips() {
        let input = in_holder(false, [2.4, 2.4], false);
        let a = analyze(&input).unwrap();
        assert_eq!(a.frame.rect, Crop::default());
        let preview = rendered(&input, &a);
        assert_eq!((preview.width, preview.height), (300, 200));
        assert!(preview.data.iter().all(|v| v.is_finite()));
        // The holder is denser than the white point, so it is white.
        let strip = 300 * 8 * 3;
        let strips = preview.data[..strip]
            .iter()
            .chain(&preview.data[preview.data.len() - strip..]);
        assert!(strips.into_iter().all(|v| *v >= 0.999));
        assert_eq!(a.histogram, histogram(&to_rgba8_srgb(&preview).unwrap()));
        assert_eq!(a.histogram.red.iter().sum::<u32>(), 300 * 200);
        assert!(a.histogram.red[255] >= 300 * 16, "{}", a.histogram.red[255]);
    }

    #[test]
    fn a_camera_capture_gets_no_margin() {
        for strips in [[2.4, 2.4], [0.5, 0.5]] {
            let input = PipelineInput {
                kind: FrameKind::RgbTriplet,
                ..in_holder(false, strips, false)
            };
            let a = analyze(&input).unwrap();
            let whole = without(&input, |_, _| false);
            let mut cropped = crop_of(&whole, &a);
            let kind = FrameKind::RgbTriplet;
            let mask = levels_mask(kind, &cropped, &whole, &a.frame.rect, input.film_base);
            assert_eq!(mask.is_some(), strips[0] > 1.0, "{strips:?}");
            if let Some(mask) = mask {
                mask.apply(&mut cropped);
            }
            assert_eq!(a.auto_recipe.invert, levels_of(&cropped), "{strips:?}");
        }
    }

    #[test]
    fn awkward_scans_with_a_trusted_base_are_analyzed_all_the_same() {
        for (width, height) in [(1, 1), (3, 2), (1, 40), (40, 1)] {
            for over in [None, Some(CLEAR), Some([f32::NAN; 3])] {
                let input = scan_with(width, height, |_, _| over);
                let levels = analyze(&input).unwrap().auto_recipe.invert;
                assert!(levels
                    .black
                    .iter()
                    .chain(&levels.white)
                    .all(|v| v.is_finite()));
            }
        }
    }
}
