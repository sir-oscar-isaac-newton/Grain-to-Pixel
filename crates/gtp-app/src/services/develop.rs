//! The Develop service (P-11): the backend of interactive editing.
//!
//! Opening a frame decodes its original once and keeps a [`PROXY_EDGE`] proxy (linear f32) in an
//! in-memory LRU of [`CACHE_FRAMES`] frames; renders, analysis and the Develop view's previews all
//! work on that proxy. A frame nkscan's dust cleaner applies to keeps a second proxy, made of the
//! scan cleaned at full size (see [`crate::services::dust`]), which the renders take when the
//! recipe asks for that cleaner; analysis always measures the first. The original is never
//! touched. A preview travels as one buffer: a
//! [`HEADER_BYTES`]-byte header followed by RGBA8 sRGB pixels (no JSON, no base64).
//!
//! Dragging a slider sends many renders. Each carries a sequence number, and per frame only the
//! newest counts: a render that is superseded before it starts, or while it runs, comes back as
//! `Cancelled` and its pixels are thrown away. A running preview render stops before its next
//! stage (a stage already running finishes); a detail render runs to its end. The recipe is
//! clamped by the pipeline, so values from the UI can never reach the stages out of range.
//!
//! The detail view (U-29) shows the picture at full size. The service keeps one such picture (the
//! frame being looked at, rendered as an export renders it, as RGBA8 sRGB) and cuts the regions the
//! view asks for out of it; see [`DevelopService::render_detail`]. Beside it the service keeps the
//! same frame's picture as it is after noise reduction (see [`KeptPicture`], ADR 0016), so an edit
//! to a stage after noise reduction does not decode or denoise the scan again.
//!
//! An export and a full-size render of the detail view take turns (P-52, `full_size_turn`), and an
//! exported frame releases both pictures first, so memory holds one full-size render at a time.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use serde::{Deserialize, Serialize};

use gtp_core::recipe::{Base, BaseSource, Color, Crop, Dust, Invert, Noise, BASE_MAX, BASE_MIN};
use gtp_core::{
    AppError, ErrorCode, FilmType, FlatField, Frame, FrameId, FrameKind, ImageF32, Look, Recipe,
    RecipeField, RollId, SourceFile, SourceRole,
};
use gtp_edit::{neutral_balance, Area};
use gtp_io::{read_tiff16, to_f32_linear, Limits};
use gtp_negative::{levels_from_sample, sample_film_base, LevelPoint, Rect};

use crate::pipeline::{
    analyze_for_film, build_plane_proxy, build_proxy, inverted_frame, normalized_frame,
    render_unless, render_up_to_noise, to_rgba8_srgb, Histogram, PipelineInput, RenderTarget,
    Stage, PROXY_EDGE,
};
use crate::services::counters;
use crate::services::dust::{self, DustFallback};
use crate::services::export::{read_full_with, render_full_from_noise};
use crate::services::film_recipe;
use crate::services::flat_field::{apply_flat_field, flat_field_light};
use crate::services::full_size_turn::{FullSizeTurn, Turn};
use crate::services::library::Library;
use crate::services::roll_frame::{hint_for_frame, record_frame_measurement};

/// Frames whose proxy is kept in memory (about 34 MB each, twice that with a cleaned one).
pub const CACHE_FRAMES: usize = 4;
/// The smallest and largest long edge a preview may ask for.
pub const MIN_EDGE: u32 = 256;
pub const MAX_EDGE: u32 = 4096;
/// Bytes before the pixels of a rendered preview: `seq` (u64), `width` (u32), `height` (u32), all
/// little-endian.
pub const HEADER_BYTES: usize = 16;
/// Bytes before the pixels of a detail region (U-29), all little-endian: `seq` (u64), the region's
/// `width` and `height` (u32 each), the region's origin `x` and `y` in the full picture (u32 each),
/// and the full picture's `width` and `height` (u32 each).
pub const DETAIL_HEADER_BYTES: usize = 32;
/// The most pixels a detail region may have on a side.
pub const MAX_DETAIL_EDGE: u32 = 4096;
/// A detail picture nobody asked for in this many seconds is released.
pub const DETAIL_IDLE_SECS: u64 = 300;

/// Which end of the levels a picked area sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(rename_all = "lowercase")]
pub enum LevelsPoint {
    White,
    Black,
}

impl From<LevelsPoint> for LevelPoint {
    fn from(point: LevelsPoint) -> Self {
        match point {
            LevelsPoint::White => LevelPoint::White,
            LevelsPoint::Black => LevelPoint::Black,
        }
    }
}

/// What the Develop view needs to open a frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DevelopInfo {
    /// Size of the original, not of the proxy.
    pub width: u32,
    pub height: u32,
    pub has_ir: bool,
    /// The frame's saved recipe, or the default one when it was never edited.
    pub recipe: Recipe,
    /// The roll's measured film base, if it has one.
    pub roll_base: Option<[f32; 3]>,
    /// How sure the automatic measurement of `roll_base` was (0 to 1); `None` when it was picked by
    /// hand, or there is none. Below 0.5 the base is a guess.
    pub roll_base_confidence: Option<f32>,
    /// Why the app's dust fill runs on this frame in place of nkscan's cleaner, whatever the
    /// recipe says; `None` when the cleaner applies, and when nothing is cleaned (no infrared
    /// plane, or dust removal is off in Settings).
    pub dust_fallback: Option<DustFallback>,
}

/// 256-bin histograms of the display values, one list of 256 counts per channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct HistogramData {
    pub red: Vec<u32>,
    pub green: Vec<u32>,
    pub blue: Vec<u32>,
    pub luma: Vec<u32>,
}

impl From<Histogram> for HistogramData {
    fn from(h: Histogram) -> Self {
        Self {
            red: h.red.to_vec(),
            green: h.green.to_vec(),
            blue: h.blue.to_vec(),
            luma: h.luma.to_vec(),
        }
    }
}

/// What the automatic analysis of a frame found.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DevelopAnalysis {
    /// The detected frame as fractions of the scan; the whole scan when not confident.
    pub frame_rect: Crop,
    /// 0 to 1.
    pub frame_confidence: f32,
    pub base_rgb: [f32; 3],
    /// 0 to 1; low means the base should be sampled by hand.
    pub base_confidence: f32,
    /// True when the base was given (the roll's, or one picked on the frame) rather than measured
    /// on this scan.
    pub base_given: bool,
    pub histogram: HistogramData,
    /// A recipe with the automatic crop, base and levels, everything else at its default.
    pub auto_recipe: Recipe,
}

/// Saves a frame's recipe, clamped into range, and stamps the frame as edited. Returns the recipe
/// as stored. An edit that takes its base from the roll is stored with the roll's base, moved first
/// when it was fitted to one the roll has since replaced (ADR 0024). A recipe the pipeline could not
/// render is refused instead: a tone curve
/// with a single point (no curve at all means "no change").
pub fn save_recipe(library: &Library, frame: FrameId, recipe: Recipe) -> Result<Recipe, AppError> {
    let recipe = recipe.clamped();
    for curve in [
        &recipe.tone.curve.master,
        &recipe.tone.curve.r,
        &recipe.tone.curve.g,
        &recipe.tone.curve.b,
    ] {
        gtp_edit::Curve::new(curve)?;
    }
    let recipe = library.write(|c| {
        let mut recipe = recipe;
        c.follow_roll_base(c.get_frame(frame)?.roll_id, &mut recipe)?;
        c.save_recipe(frame, &recipe)?;
        Ok(recipe)
    })?;
    counters::count_convert(library);
    Ok(recipe)
}

/// Runs `read` so that no import can change the catalog in between its queries: on the writer, or on
/// the reader for a read-only library, where nothing changes.
pub(crate) fn together<T>(
    library: &Library,
    read: impl FnOnce(&gtp_catalog::Catalog) -> Result<T, AppError>,
) -> Result<T, AppError> {
    if library.is_read_only() {
        library.read(read)
    } else {
        library.write(|c| read(c))
    }
}

/// An edit held by the screen, made ready to work with.
struct CurrentEdit {
    /// The recipe as it would be saved (see [`gtp_catalog::Catalog::follow_roll_base`]).
    recipe: Recipe,
    /// True when it was moved.
    moved: bool,
    /// The roll's film base now.
    film_base: Option<[f32; 3]>,
    /// The roll's film type now: the user can change it under the open view.
    film_type: FilmType,
}

/// The roll's film base as it is now, and `recipe` as it would be saved: an import may have
/// replaced the base under the open view (ADR 0024).
fn current(library: &Library, frame: FrameId, recipe: &Recipe) -> Result<CurrentEdit, AppError> {
    together(library, |c| {
        let roll = c.get_roll(c.get_frame(frame)?.roll_id)?;
        let mut recipe = recipe.clone();
        let moved = c.follow_roll_base(roll.id, &mut recipe)?;
        Ok(CurrentEdit {
            recipe,
            moved,
            film_base: roll.film_base_rgb,
            film_type: roll.film_type,
        })
    })
}

/// `recipe` on the film base `base`, with its black and white points moved there from the base the
/// frame is shown on, so that the picture stays the same (ADR 0026): for "Pick film base" and "Use
/// the roll's base" on the open edit, and to bring its undo steps and automatic levels up to date.
/// A base from the roll is the roll's of now (`base.rgb` is not read), and where the roll has none
/// the one the recipe carries. Reads only: nothing is saved.
pub fn change_base(
    library: &Library,
    frame: FrameId,
    recipe: &Recipe,
    base: Base,
) -> Result<Recipe, AppError> {
    if base.source == BaseSource::Manual {
        check_base(base.rgb)?;
    }
    together(library, |c| {
        let roll = c.get_roll(c.get_frame(frame)?.roll_id)?;
        let mut recipe = recipe.clone().clamped();
        // An edit or a step held over a replaced roll base is moved with the roll first.
        c.follow_roll_base(roll.id, &mut recipe)?;
        // The label of a recipe that follows the roll may not be what it is shown on.
        let on_roll = roll.film_base_rgb.unwrap_or(recipe.base.rgb);
        let from = match recipe.base.source {
            BaseSource::Manual => recipe.base.rgb,
            BaseSource::Roll => on_roll,
        };
        let to = match base.source {
            BaseSource::Manual => base.rgb,
            BaseSource::Roll => on_roll,
        };
        recipe.move_to_base(from, to);
        recipe.base.source = base.source;
        Ok(recipe)
    })
}

/// Refuses an empty list of frames or of groups of settings.
fn check_apply_request(frames: &[FrameId], fields: &[RecipeField]) -> Result<(), AppError> {
    if frames.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Select at least one frame to apply the settings to.",
        ));
    }
    if fields.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Choose at least one group of settings to copy.",
        ));
    }
    Ok(())
}

/// Copies the chosen groups of `from` onto `target`. The `base.rgb` of a recipe that takes its base
/// from the roll is not a setting: it is the base its black and white points were fitted to (ADR
/// 0024), so it goes with the levels and not with the film base group. `shown` is given only when
/// both are frames of one roll, whose bases belong to the same light: it is the base the target is
/// shown on, and levels copied without the film base, from or onto a frame with a base of its own,
/// are moved from `from`'s base to it, so they look the same there (ADR 0026).
fn copy_settings(
    target: &mut Recipe,
    from: &Recipe,
    fields: &[RecipeField],
    shown: Option<[f32; 3]>,
) {
    let fitted = target.base.rgb;
    let own = |r: &Recipe| r.base.source == BaseSource::Manual;
    let levels_alone = fields.contains(&RecipeField::Invert)
        && !fields.contains(&RecipeField::Base)
        && !from.never_fitted();
    let onto = shown.filter(|_| levels_alone && (own(from) || own(target)));
    target.copy_fields_from(from, fields);
    if let Some(shown) = onto {
        target.move_to_base(from.base.rgb, shown);
    } else if target.base.source == BaseSource::Roll {
        target.base.rgb = if fields.contains(&RecipeField::Invert) {
            from.base.rgb
        } else {
            fitted
        };
    }
}

/// Copies the chosen groups of `from` onto each of `frames` (except `skip`, and repeated ones)
/// and saves them in one go; a frame without a saved recipe starts from the default. `of_roll` is
/// the roll of the frame `from` is the recipe of; a preset belongs to none.
fn copy_fields_onto(
    c: &mut gtp_catalog::Catalog,
    frames: &[FrameId],
    skip: Option<FrameId>,
    from: &Recipe,
    of_roll: Option<RollId>,
    fields: &[RecipeField],
) -> Result<(), AppError> {
    let mut seen = std::collections::HashSet::new();
    let mut updated = Vec::new();
    for frame in frames {
        if Some(*frame) == skip || !seen.insert(*frame) {
            continue;
        }
        // The values of a preset may be older than the roll's film base.
        let roll = c.get_frame(*frame)?.roll_id;
        let mut from = from.clone();
        c.follow_roll_base(roll, &mut from)?;
        let mut recipe = c.load_recipe(*frame)?.unwrap_or_default();
        // The base the target is shown on, not a label that is behind.
        c.follow_roll_base(roll, &mut recipe)?;
        let shown = if of_roll != Some(roll) {
            None
        } else if recipe.never_fitted() {
            c.get_roll(roll)?.film_base_rgb
        } else {
            Some(recipe.base.rgb)
        };
        let had_own = recipe.base.source == BaseSource::Manual;
        let from_own = from.base.source == BaseSource::Manual;
        copy_settings(&mut recipe, &from, fields, shown);
        // Points that stay as they are: those of a frame that gives up its own base, and those
        // copied from a picked base of another roll or a preset. That base may be one the roll
        // replaced, so it must not stay as the label, or the points would be moved.
        let keeps_points = if fields.contains(&RecipeField::Invert) {
            from_own && of_roll != Some(roll)
        } else {
            had_own
        };
        if keeps_points && recipe.base.source == BaseSource::Roll {
            if let Some(rgb) = c.get_roll(roll)?.film_base_rgb {
                recipe.base.rgb = rgb.map(|v| v.clamp(BASE_MIN, BASE_MAX));
            }
        }
        // The points copied may come from another roll's base.
        c.follow_roll_base(roll, &mut recipe)?;
        updated.push((*frame, recipe));
    }
    c.save_recipes(&updated)
}

/// Copies the chosen groups of settings from `source`'s recipe onto each of `frames`, all or
/// nothing; whatever else a target frame has is kept. A frame that was never edited counts as
/// having the default recipe, both as a source and as a target. The source itself, if listed, is
/// skipped.
pub fn apply_recipe_to(
    library: &Library,
    frames: &[FrameId],
    source: FrameId,
    fields: &[RecipeField],
) -> Result<(), AppError> {
    check_apply_request(frames, fields)?;
    library.write(|c| {
        let roll = c.get_frame(source)?.roll_id;
        let from = c.load_recipe(source)?.unwrap_or_default();
        copy_fields_onto(c, frames, Some(source), &from, Some(roll), fields)
    })
}

/// Like [`apply_recipe_to`], but the settings come from `recipe` (a saved Develop preset) and not
/// from a frame, so every listed frame is a target. A frame never edited starts from the default
/// recipe. The given `recipe` is clamped into range before its groups are copied.
pub fn apply_recipe_values_to(
    library: &Library,
    frames: &[FrameId],
    recipe: &Recipe,
    fields: &[RecipeField],
) -> Result<(), AppError> {
    check_apply_request(frames, fields)?;
    // The values come over IPC, so they are clamped here, as `save_recipe` does for an edit.
    let recipe = recipe.clone().clamped();
    library.write(|c| copy_fields_onto(c, frames, None, &recipe, None, fields))
}

/// `target` with the chosen groups of settings copied from `source`, clamped into range. Pure:
/// nothing is read or saved (the Develop view applies a preset to the open edit with it).
pub fn merge_recipe_fields(target: Recipe, source: &Recipe, fields: &[RecipeField]) -> Recipe {
    let mut merged = target;
    copy_settings(&mut merged, source, fields, None);
    merged.clamped()
}

/// A film base must be finite and within the range a recipe holds.
fn check_base(base: [f32; 3]) -> Result<(), AppError> {
    if base
        .iter()
        .all(|v| v.is_finite() && (BASE_MIN..=BASE_MAX).contains(v))
    {
        return Ok(());
    }
    Err(
        AppError::new(ErrorCode::InvalidInput, "That film base is not usable.")
            .with_details(format!("{base:?}")),
    )
}

/// The pixels of `image` that a region given in fractions of it covers: from the pixel the region
/// starts in to the one it ends in, so a small region is never empty.
fn pixel_area(region: Crop, image: &ImageF32) -> Result<Rect, AppError> {
    let inside = |v: f32| v.is_finite() && (0.0..=1.0).contains(&v);
    if !(inside(region.x)
        && inside(region.y)
        && inside(region.x + region.w)
        && inside(region.y + region.h))
        || region.w <= 0.0
        || region.h <= 0.0
    {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Choose an area inside the picture.",
        )
        .with_details(format!("{region:?}")));
    }
    let span = |start: f32, length: f32, size: u32| {
        let first = ((start * size as f32).floor() as u32).min(size.saturating_sub(1));
        let last = (((start + length) * size as f32).ceil() as u32).clamp(first + 1, size);
        (first, last - first)
    };
    let (x, w) = span(region.x, region.w, image.width);
    let (y, h) = span(region.y, region.h, image.height);
    Ok(Rect { x, y, w, h })
}

/// What nkscan's cleaner made of a frame: the proxy of the cleaned scan, or why ours runs.
type Cleaned = Result<Arc<ImageF32>, DustFallback>;

/// One frame's proxy and the state of its renders.
struct Entry {
    rgb: Arc<ImageF32>,
    /// The infrared plane at the size of `rgb`, when the frame has one that could be read.
    ir: Option<Arc<ImageF32>>,
    has_ir: bool,
    /// The cleaned scan at the size of `rgb`, once the cleaner has been tried (see
    /// [`DevelopService::cleaned`]); `None` until then.
    cleaned: Mutex<Option<Cleaned>>,
    /// The flat field the proxy was divided by (see [`applied_light`]).
    light: Option<Arc<ImageF32>>,
    /// The long edge of the full scan the proxy was made from, so a render knows its scale.
    full_long_edge: u32,
    /// How the frame was captured (see [`PipelineInput::kind`]).
    kind: FrameKind,
    /// The highest sequence number seen for this frame.
    latest: AtomicU64,
    /// One render at a time per frame, so a queue of superseded renders costs nothing.
    render_lock: Mutex<()>,
}

impl Entry {
    /// What a render starts from, without a film base of the roll; the infrared plane only when
    /// `dust` (the `dust_removal` flag).
    fn input(&self, dust: bool) -> PipelineInput {
        PipelineInput {
            rgb: Arc::clone(&self.rgb),
            ir: self.ir.clone().filter(|_| dust),
            film_base: None,
            film_base_trusted: false,
            light: self.light.clone(),
            full_long_edge: Some(self.full_long_edge),
            kind: self.kind,
        }
    }

    /// [`Self::input`] with `film_base`, the roll's base as read for this request: the roll can get
    /// one, or a better one, after the proxy was built.
    fn input_on(&self, dust: bool, film_base: Option<[f32; 3]>) -> PipelineInput {
        PipelineInput {
            film_base,
            ..self.input(dust)
        }
    }

    fn cleaned_slot(&self) -> std::sync::MutexGuard<'_, Option<Cleaned>> {
        self.cleaned.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn bytes(&self) -> usize {
        let cleaned = match self.cleaned_slot().as_ref() {
            Some(Ok(image)) => image.data.len(),
            _ => 0,
        };
        (self.rgb.data.len() + cleaned) * std::mem::size_of::<f32>()
    }
}

/// The frames open for editing. One per app (it lives in the `AppContext`).
#[derive(Default)]
pub struct DevelopService {
    /// Most recently used first.
    cache: Mutex<Vec<(FrameId, Arc<Entry>)>>,
    /// The `dust_removal` feature flag is off (see [`Self::set_dust_removal`]).
    dust_off: AtomicBool,
    /// The one full-size picture of the detail view, and the state of its requests.
    detail: DetailState,
    /// Held by whoever renders at full size: an exported frame, or a render of the detail view.
    full_size: FullSizeTurn,
    /// Run once when a thumbnail's proxy is at hand, so a test can let an import in there.
    #[cfg(test)]
    pub(crate) after_decode: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// Run once when a detail render begins, so a test can do something while it is under way.
    #[cfg(test)]
    pub(crate) during_detail_render: Mutex<Option<Box<dyn FnOnce() + Send>>>,
}

/// A frame at full size as the detail view shows it.
struct DetailPicture {
    frame_id: FrameId,
    /// The clamped recipe it was rendered with.
    recipe: Recipe,
    /// What else the picture depends on: the roll's film base and the dust removal flag.
    context: DetailContext,
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    /// When a request last used it.
    used: Instant,
}

/// What a detail picture depends on besides the frame and the recipe.
#[derive(Clone, Copy, PartialEq)]
struct DetailContext {
    film_base: Option<[f32; 3]>,
    /// Decides whether nkscan's dust cleaner may run.
    film_type: FilmType,
    dust_removal: bool,
}

/// A frame's picture at full size after noise reduction (the stages Dust, Crop, Normalize, Invert,
/// Noise), kept so that an edit to a later stage starts from it (ADR 0016). Linear f32, 3 channels:
/// 12 bytes a pixel, 288 MB for 24 megapixels. At most one is held, and an export releases it
/// before each of its frames (P-52).
struct KeptPicture {
    /// Everything those stages depended on when it was made.
    key: KeptKey,
    image: ImageF32,
    /// When a request last used it (a request that cut a region from the detail picture counts).
    used: Instant,
}

/// Everything the stages up to and including noise reduction read, and so everything the kept
/// picture depends on. Two renders with equal keys have the same picture after noise reduction.
///
/// - `frame`, `has_ir` and `sources`: which scan was decoded, and whether the infrared plane was
///   asked for. `sources` is the catalog's record of each original (role, path, hash, size).
/// - `files`: the length and modification time of each original as the file system reports them
///   now. Originals are immutable, but a file replaced in place under the same record would still
///   decode to another picture; it changes at least one of the two. Not equal, or not readable,
///   is a miss, never a wrong picture.
/// - `flat_field`: the roll's flat field itself (it is small: one grid of light values), the very
///   value the scan is decoded with.
/// - `film_base`, `film_type`, `dust_removal`: the context of the detail picture, read at the
///   request.
/// - `dust` (the cleaner among it), `crop`, `base`, `invert`, `noise`: the parts of the clamped
///   recipe those stages read.
///   Straighten, turns, flips, colour, black and white, mixer, tone, split toning, the vignette and
///   the output sharpening come after noise reduction and are not in it.
#[derive(Clone, PartialEq)]
struct KeptKey {
    frame: FrameId,
    has_ir: bool,
    sources: Vec<SourceFile>,
    files: Vec<Option<(u64, Option<SystemTime>)>>,
    flat_field: Option<FlatField>,
    film_base: Option<[f32; 3]>,
    film_type: FilmType,
    dust_removal: bool,
    dust: Dust,
    crop: Crop,
    base: Base,
    invert: Invert,
    noise: Noise,
}

impl KeptKey {
    fn new(
        library: &Library,
        frame: &Frame,
        sources: &[SourceFile],
        flat_field: Option<FlatField>,
        recipe: &Recipe,
        context: DetailContext,
    ) -> Self {
        let stamp = |source: &SourceFile| {
            let path = library.resolve(Path::new(&source.rel_path)).ok()?;
            let meta = std::fs::metadata(path).ok()?;
            Some((meta.len(), meta.modified().ok()))
        };
        Self {
            frame: frame.id,
            has_ir: frame.has_ir,
            sources: sources.to_vec(),
            files: sources.iter().map(stamp).collect(),
            flat_field,
            film_base: context.film_base,
            film_type: context.film_type,
            dust_removal: context.dust_removal,
            dust: recipe.dust,
            crop: recipe.geometry.crop,
            base: recipe.base,
            invert: recipe.invert,
            noise: recipe.noise,
        }
    }
}

/// A copy of `image` made with a fallible allocation: `None` when the memory cannot be had, so the
/// caller carries on without it instead of aborting.
fn try_copy(image: &ImageF32) -> Option<ImageF32> {
    let mut data = Vec::new();
    data.try_reserve_exact(image.data.len()).ok()?;
    data.extend_from_slice(&image.data);
    ImageF32::new(image.width, image.height, image.channels, data).ok()
}

/// The detail picture and the sequence numbers of the requests for it. These are separate from the
/// previews', so a detail request never cancels a preview and the reverse.
#[derive(Default)]
struct DetailState {
    picture: Mutex<Option<DetailPicture>>,
    /// The newest request per frame: its sequence number and its clamped recipe.
    latest: Mutex<HashMap<FrameId, (u64, Recipe)>>,
    /// Bumped by every release: a render that began before one does not keep its picture.
    generation: AtomicU64,
    /// How many full-size renders were made (for tests).
    renders: AtomicUsize,
    /// The picture after noise reduction of the frame being looked at. Locked after `picture` by
    /// everything that takes both.
    kept: Mutex<Option<KeptPicture>>,
    /// How many times the scan was decoded for a detail render (for tests).
    file_reads: AtomicUsize,
    /// Makes every copy of a picture fail, as an allocation that is refused would.
    #[cfg(test)]
    fail_copies: AtomicBool,
}

/// Converts fractions of the picture into whole pixels `(x, y, w, h)`: the origin is rounded down
/// and the far edge up, both clamped to the picture. NaN, negative values, an empty region or one
/// beyond the picture are `InvalidInput`, and so is one over [`MAX_DETAIL_EDGE`] on a side.
fn detail_pixels(region: Crop, width: u32, height: u32) -> Result<(u32, u32, u32, u32), AppError> {
    // A little slack, so fractions that were summed in f32 are not refused for rounding.
    const SLACK: f64 = 1e-4;
    let [x, y, w, h] = [region.x, region.y, region.w, region.h].map(f64::from);
    let valid = [x, y, w, h].iter().all(|v| v.is_finite())
        && x >= 0.0
        && y >= 0.0
        && w > 0.0
        && h > 0.0
        && x + w <= 1.0 + SLACK
        && y + h <= 1.0 + SLACK;
    if !valid {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The detail region must lie inside the picture.",
        )
        .with_details(format!("x {x} y {y} w {w} h {h}")));
    }
    let span = |origin: f64, size: f64, full: u32| {
        let full_f = f64::from(full);
        let first = (origin * full_f).floor().min(full_f - 1.0);
        let last = ((origin + size) * full_f).ceil().min(full_f);
        (first as u32, (last - first).max(1.0) as u32)
    };
    let (px, pw) = span(x, w, width);
    let (py, ph) = span(y, h, height);
    if pw > MAX_DETAIL_EDGE || ph > MAX_DETAIL_EDGE {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "A detail region may be at most 4096 pixels on a side.",
        )
        .with_details(format!("{pw}x{ph}")));
    }
    Ok((px, py, pw, ph))
}

impl DetailPicture {
    /// The header and pixels of the region `(x, y, w, h)`.
    fn cut(&self, seq: u64, (x, y, w, h): (u32, u32, u32, u32)) -> Vec<u8> {
        let mut out = Vec::with_capacity(DETAIL_HEADER_BYTES + (w * h * 4) as usize);
        out.extend_from_slice(&seq.to_le_bytes());
        for value in [w, h, x, y, self.width, self.height] {
            out.extend_from_slice(&value.to_le_bytes());
        }
        let stride = self.width as usize * 4;
        for row in y..y + h {
            let start = row as usize * stride + x as usize * 4;
            out.extend_from_slice(&self.rgba[start..start + w as usize * 4]);
        }
        out
    }
}

fn superseded() -> AppError {
    AppError::new(
        ErrorCode::Cancelled,
        "A newer preview was requested, so this one was dropped.",
    )
}

/// Decodes a frame's picture at full size (linear f32, 3 channels): its RGB scan, or for a camera
/// triplet the red, green and blue originals, each a single-channel plane, put together and divided
/// by the roll's flat field when it has one.
pub(crate) fn read_scan(
    library: &Library,
    sources: &[SourceFile],
    flat: Option<&FlatField>,
) -> Result<ImageF32, AppError> {
    let Some(scan) = sources.iter().find(|s| s.role == SourceRole::Rgb) else {
        // Only camera triplets are corrected: the light they were made in is uneven. A flat field
        // of another size than the frame is skipped; the import says so (see `flat_field`).
        let mut image = read_triplet(library, sources)?;
        if let Some(flat) = flat {
            apply_flat_field(&mut image, flat)?;
        }
        return Ok(image);
    };
    let path = library.resolve(Path::new(&scan.rel_path))?;
    let tiff = read_tiff16(&path, &Limits::default())?;
    to_f32_linear(&tiff)
}

/// The red, green and blue originals of a camera triplet as one 3-channel picture.
fn read_triplet(library: &Library, sources: &[SourceFile]) -> Result<ImageF32, AppError> {
    let plane = |role: SourceRole| -> Result<ImageF32, AppError> {
        let source = sources
            .iter()
            .find(|s| s.role == role)
            .ok_or_else(|| AppError::new(ErrorCode::NotFound, "This frame has no scan file."))?;
        let path = library.resolve(Path::new(&source.rel_path))?;
        let plane = to_f32_linear(&read_tiff16(&path, &Limits::default())?)?;
        if plane.channels != 1 {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "A triplet original must be a single channel.",
            )
            .with_details(format!("{} channels", plane.channels)));
        }
        Ok(plane)
    };
    let (r, g, b) = (
        plane(SourceRole::R)?,
        plane(SourceRole::G)?,
        plane(SourceRole::B)?,
    );
    let same = |p: &ImageF32| (p.width, p.height) == (r.width, r.height);
    if !same(&g) || !same(&b) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The three originals of this frame are not the same size.",
        )
        .with_details(format!(
            "{}x{}, {}x{}, {}x{}",
            r.width, r.height, g.width, g.height, b.width, b.height
        )));
    }
    let data = (0..r.data.len())
        .flat_map(|i| [r.data[i], g.data[i], b.data[i]])
        .collect();
    ImageF32::new(r.width, r.height, 3, data)
}

/// The light [`read_scan`] divided `image` by, for the film base finder: the roll's flat field when
/// it was applied (to a camera triplet of its size), `None` otherwise.
pub(crate) fn applied_light(
    sources: &[SourceFile],
    flat: Option<&FlatField>,
    image: &ImageF32,
) -> Option<Arc<ImageF32>> {
    if sources.iter().any(|s| s.role == SourceRole::Rgb) {
        return None;
    }
    flat.filter(|flat| (image.width, image.height) == (flat.frame_w, flat.frame_h))
        .and_then(flat_field_light)
        .map(Arc::new)
}

/// Decodes a frame's infrared plane at full size (linear f32, 1 channel), which must be as big as
/// the scan `like`.
pub(crate) fn read_ir(
    library: &Library,
    sources: &[SourceFile],
    like: (u32, u32),
) -> Result<ImageF32, AppError> {
    check_ir(read_ir_plane(library, sources)?, like)
}

/// The decoded infrared file of a frame, whatever its size.
pub(crate) fn read_ir_plane(
    library: &Library,
    sources: &[SourceFile],
) -> Result<ImageF32, AppError> {
    let source = sources
        .iter()
        .find(|s| s.role == SourceRole::Ir)
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, "This frame has no infrared file."))?;
    let path = library.resolve(Path::new(&source.rel_path))?;
    to_f32_linear(&read_tiff16(&path, &Limits::default())?)
}

/// `plane` if it is one channel and as big as the scan `like`.
pub(crate) fn check_ir(plane: ImageF32, like: (u32, u32)) -> Result<ImageF32, AppError> {
    if plane.channels != 1 || (plane.width, plane.height) != like {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The infrared file does not fit the scan.",
        )
        .with_details(format!(
            "{}x{}x{} against {}x{}",
            plane.width, plane.height, plane.channels, like.0, like.1
        )));
    }
    Ok(plane)
}

/// The infrared plane of a frame, or `None` when it has none or it cannot be used: dust removal is
/// then skipped, and editing goes on (the problem is logged).
pub(crate) fn read_ir_or_skip(
    library: &Library,
    sources: &[SourceFile],
    frame: &Frame,
    like: (u32, u32),
) -> Option<ImageF32> {
    if !frame.has_ir {
        return None;
    }
    skip_unusable_ir(frame, read_ir(library, sources, like))
}

/// `Some` plane, or `None` with the problem logged: dust removal is then skipped.
pub(crate) fn skip_unusable_ir(
    frame: &Frame,
    result: Result<ImageF32, AppError>,
) -> Option<ImageF32> {
    match result {
        Ok(plane) => Some(plane),
        Err(err) => {
            tracing::warn!(frame = %frame.id, error = %err.message, "infrared plane not used");
            None
        }
    }
}

/// Runs nkscan's cleaner on the full-size scan, in place, and makes the proxy of the result.
fn cleaned_proxy(
    full: &mut ImageF32,
    plane: &ImageF32,
    film_type: FilmType,
) -> Result<Cleaned, AppError> {
    Ok(match dust::clean(full, plane, film_type) {
        Ok(()) => Ok(Arc::new(build_proxy(full, PROXY_EDGE)?)),
        Err(reason) => Err(reason),
    })
}

/// Decodes a frame's original and builds its proxy (and that of its infrared plane). With
/// `clean_for`, the roll's film type, nkscan's cleaner is tried on the decoded scan at once when
/// it is not ruled out, so the scan is not decoded a second time for it.
fn load(
    library: &Library,
    sources: &[SourceFile],
    frame: &Frame,
    clean_for: Option<FilmType>,
) -> Result<Entry, AppError> {
    let flat = library.read(|c| c.get_flat_field(frame.roll_id))?;
    let mut full = read_scan(library, sources, flat.as_ref())?;
    let light = applied_light(sources, flat.as_ref(), &full);
    let proxy = build_proxy(&full, PROXY_EDGE)?;
    let full_long_edge = full.width.max(full.height);
    let plane = read_ir_or_skip(library, sources, frame, (full.width, full.height));
    let ir = plane
        .as_ref()
        .map(|plane| build_plane_proxy(plane, PROXY_EDGE))
        .transpose()?
        .map(Arc::new);
    // After the proxy of the scan as stored, which the cleaner then writes over.
    let cleaned = match (clean_for, &plane) {
        (Some(film_type), Some(plane)) if dust::ruled_out(film_type, full_long_edge).is_none() => {
            Some(cleaned_proxy(&mut full, plane, film_type)?)
        }
        _ => None,
    };
    Ok(Entry {
        rgb: Arc::new(proxy),
        ir,
        has_ir: frame.has_ir,
        cleaned: Mutex::new(cleaned),
        light,
        full_long_edge,
        kind: frame.kind,
        latest: AtomicU64::new(0),
        render_lock: Mutex::new(()),
    })
}

impl DevelopService {
    /// Turns dust removal on or off for the renders that follow (the `dust_removal` feature flag).
    pub fn set_dust_removal(&self, on: bool) {
        self.dust_off.store(!on, Ordering::Relaxed);
    }

    fn dust_removal(&self) -> bool {
        !self.dust_off.load(Ordering::Relaxed)
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Vec<(FrameId, Arc<Entry>)>> {
        self.cache.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The cached entry, moved to the front.
    fn get(&self, id: FrameId) -> Option<Arc<Entry>> {
        let mut cache = self.cache();
        let at = cache.iter().position(|(f, _)| *f == id)?;
        let hit = cache.remove(at);
        let entry = Arc::clone(&hit.1);
        cache.insert(0, hit);
        Some(entry)
    }

    /// Adds an entry at the front, evicting the oldest beyond [`CACHE_FRAMES`]. When another
    /// thread cached the same frame meanwhile, that entry wins and is returned.
    fn put(&self, id: FrameId, entry: Entry) -> Arc<Entry> {
        let mut cache = self.cache();
        if let Some(at) = cache.iter().position(|(f, _)| *f == id) {
            let hit = cache.remove(at);
            let existing = Arc::clone(&hit.1);
            cache.insert(0, hit);
            return existing;
        }
        let entry = Arc::new(entry);
        cache.insert(0, (id, Arc::clone(&entry)));
        cache.truncate(CACHE_FRAMES);
        entry
    }

    /// The frame's entry, decoding its original when it is not cached.
    fn ensure(&self, library: &Library, id: FrameId) -> Result<Arc<Entry>, AppError> {
        if let Some(entry) = self.get(id) {
            return Ok(entry);
        }
        let (frame, sources, roll) = library.read(|c| {
            let frame = c.get_frame(id)?;
            let sources = c.sources_of(id)?;
            let roll = c.get_roll(frame.roll_id)?;
            Ok((frame, sources, roll))
        })?;
        // Cleaned here whatever the recipe says, so that changing the cleaner in the panel only
        // takes another proxy.
        let clean_for = self.dust_removal().then_some(roll.film_type);
        let entry = load(library, &sources, &frame, clean_for)?;
        Ok(self.put(id, entry))
    }

    /// What stands in for the frame's scan under nkscan's cleaner: the proxy of the cleaned scan,
    /// or why ours runs instead. `None` when there is nothing to clean: dust removal is off in
    /// Settings, or the frame has no usable infrared plane. The cleaner runs once per cached
    /// frame; a frame that was opened while the cleaner was ruled out (the film type, the flag)
    /// is decoded again here when it is first wanted.
    fn cleaned(
        &self,
        library: &Library,
        id: FrameId,
        entry: &Entry,
        film_type: FilmType,
    ) -> Result<Option<Cleaned>, AppError> {
        if !self.dust_removal() || entry.ir.is_none() {
            return Ok(None);
        }
        if let Some(reason) = dust::ruled_out(film_type, entry.full_long_edge) {
            return Ok(Some(Err(reason)));
        }
        let mut slot = entry.cleaned_slot();
        if slot.is_none() {
            let (frame, sources) = library.read(|c| Ok((c.get_frame(id)?, c.sources_of(id)?)))?;
            // Only a scan has an infrared plane, and a scan has no flat field.
            let mut full = read_scan(library, &sources, None)?;
            let size = (full.width, full.height);
            let Some(plane) = read_ir_or_skip(library, &sources, &frame, size) else {
                return Ok(None);
            };
            *slot = Some(cleaned_proxy(&mut full, &plane, film_type)?);
        }
        Ok(slot.clone())
    }

    /// Puts the cleaned scan in place of `input`'s when `recipe` asks for nkscan's cleaner and it
    /// applies; otherwise `input` keeps the scan and its plane, and the Dust stage runs ours.
    fn use_cleaner(
        &self,
        library: &Library,
        id: FrameId,
        entry: &Entry,
        film_type: FilmType,
        recipe: &Recipe,
        input: &mut PipelineInput,
    ) -> Result<(), AppError> {
        if !dust::wants_nkscan(recipe) {
            return Ok(());
        }
        if let Some(Ok(image)) = self.cleaned(library, id, entry, film_type)? {
            dust::on_cleaned(input, image);
        }
        Ok(())
    }

    /// What a thumbnail is rendered from: the cached proxy when the frame is open, otherwise the
    /// original decoded just for this and not cached, so a batch of thumbnails cannot push the
    /// frame being edited out of the cache. The roll's film base is read fresh. The second value
    /// is the cleaned scan, when the saved recipe (or the default, without one) asks for nkscan's
    /// cleaner and it applies; the input itself stays on the scan as stored, for the analysis.
    pub(crate) fn thumbnail_input(
        &self,
        library: &Library,
        id: FrameId,
    ) -> Result<(PipelineInput, Option<Arc<ImageF32>>), AppError> {
        let (frame, sources, roll, saved) = library.read(|c| {
            let frame = c.get_frame(id)?;
            let sources = c.sources_of(id)?;
            let roll = c.get_roll(frame.roll_id)?;
            Ok((frame, sources, roll, c.load_recipe(id)?))
        })?;
        let wanted = dust::wants_nkscan(&saved.unwrap_or_default());
        let cached = self
            .cache()
            .iter()
            .find(|(f, _)| *f == id)
            .map(|(_, entry)| Arc::clone(entry));
        let entry = match cached {
            Some(entry) => entry,
            None => {
                let clean_for = (wanted && self.dust_removal()).then_some(roll.film_type);
                Arc::new(load(library, &sources, &frame, clean_for)?)
            }
        };
        let cleaned = if wanted {
            self.cleaned(library, id, &entry, roll.film_type)?
                .and_then(Result::ok)
        } else {
            None
        };
        #[cfg(test)]
        if let Some(hook) = self.after_decode.lock().unwrap().take() {
            hook();
        }
        let input = PipelineInput {
            film_base_trusted: roll.film_base_trusted(),
            ..entry.input_on(self.dust_removal(), roll.film_base_rgb)
        };
        Ok((input, cleaned))
    }

    /// Opens a frame for editing: decodes the original into the cache (when it is not there) and
    /// returns what the view needs. The roll's film base and the saved recipe are read fresh, and
    /// together, so that no import replaces the base between the two.
    pub fn open(&self, library: &Library, id: FrameId) -> Result<DevelopInfo, AppError> {
        self.release_idle_detail();
        let entry = self.ensure(library, id)?;
        let (frame, recipe, roll) = together(library, |c| {
            let frame = c.get_frame(id)?;
            let recipe = c.load_recipe(id)?;
            let roll = c.get_roll(frame.roll_id)?;
            Ok((frame, recipe, roll))
        })?;
        let base = roll.film_base_rgb;
        // A saved recipe that disagrees with the roll's film type is fitted to it (ADR 0017).
        let recipe = recipe
            .map(|saved| {
                film_recipe::fit(library, id, saved, roll.film_type, || {
                    Ok(PipelineInput {
                        film_base_trusted: roll.film_base_trusted(),
                        ..entry.input_on(false, base)
                    })
                })
            })
            .transpose()?;
        let dust_fallback = self
            .cleaned(library, id, &entry, roll.film_type)?
            .and_then(Result::err);
        // The screen's copy carries the base it is shown on, read with it (ADR 0024).
        let (recipe, roll) = together(library, |c| {
            let mut recipe = recipe.unwrap_or_default();
            c.follow_roll_base(frame.roll_id, &mut recipe)?;
            Ok((recipe, c.get_roll(frame.roll_id)?))
        })?;
        Ok(DevelopInfo {
            width: frame.width,
            height: frame.height,
            has_ir: entry.has_ir,
            recipe,
            roll_base: roll.film_base_rgb,
            roll_base_confidence: roll.film_base_confidence,
            dust_fallback,
        })
    }

    /// Finds the frame, film base and levels on the cached proxy (loading it when needed). With
    /// `base` (linear scan values above 0, such as a base picked on the rebate) that base is used
    /// instead of the roll's or a measured one, so the automatic levels fit it.
    pub fn analyze(
        &self,
        library: &Library,
        id: FrameId,
        base: Option<[f32; 3]>,
    ) -> Result<DevelopAnalysis, AppError> {
        self.analyze_with_look(library, id, base, Look::Neutral)
    }

    /// [`DevelopService::analyze`] whose automatic recipe also carries the values of `look`.
    pub fn analyze_with_look(
        &self,
        library: &Library,
        id: FrameId,
        base: Option<[f32; 3]>,
        look: Look,
    ) -> Result<DevelopAnalysis, AppError> {
        let entry = self.ensure(library, id)?;
        let (roll, hint) = hint_for_frame(library, id)?;
        let mut input = entry.input_on(self.dust_removal(), roll.film_base_rgb);
        input.film_base_trusted = roll.film_base_trusted();
        if let Some(base) = base {
            check_base(base)?;
            input.film_base = Some(base);
            // The view sends a base only when the user picked it. One equal to the roll's is still
            // only as good as the roll's.
            input.film_base_trusted |= roll.film_base_rgb != Some(base);
        }
        // A frame of a black-and-white roll gets the combined inversion (ADR 0017). The colour axes
        // stay at 0, also on a roll with a stored colour balance (ADR 0035).
        let analysis = analyze_for_film(&input, hint, look, roll.film_type)?;
        if let Some(size) = analysis.frame.measured_size.filter(|_| hint.is_some()) {
            record_frame_measurement(library, roll.id, size)?;
        }
        Ok(DevelopAnalysis {
            frame_rect: analysis.frame.rect,
            frame_confidence: analysis.frame.confidence,
            base_rgb: analysis.base.rgb,
            base_confidence: analysis.base.confidence,
            base_given: analysis.base_from_roll,
            histogram: analysis.histogram.into(),
            auto_recipe: analysis.auto_recipe,
        })
    }

    /// The film base from an area of the scan, for picking it on the rebate: the per-channel median
    /// of the area, in linear scan values. `region` is in fractions of the whole scan (x, y, width,
    /// height, each from 0 to 1) and is taken from the cached proxy. An area that is too dark to be
    /// film base is refused.
    pub fn sample_base(
        &self,
        library: &Library,
        id: FrameId,
        region: Crop,
    ) -> Result<[f32; 3], AppError> {
        let entry = self.ensure(library, id)?;
        let area = pixel_area(region, &entry.rgb)?;
        sample_film_base(&entry.rgb, area)
    }

    /// The levels of `recipe` with their white or black point set from an area of the frame: the
    /// density of the area's median, per channel. `region` is in fractions of the cropped frame
    /// (before straighten, turns and flips, which come after the Invert stage), and the base and
    /// crop are the recipe's. Taken from the cached proxy. A black area is refused.
    pub fn sample_levels(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        region: Crop,
        point: LevelsPoint,
    ) -> Result<Invert, AppError> {
        let entry = self.ensure(library, id)?;
        let now = current(library, id, recipe)?;
        // For an edit that is behind, the point is read against the base the edit was fitted to,
        // so it goes with its other points; saving moves them all together.
        let base = if now.moved {
            Some(recipe.base.rgb)
        } else {
            now.film_base
        };
        let mut input = entry.input_on(self.dust_removal(), base);
        self.use_cleaner(library, id, &entry, now.film_type, recipe, &mut input)?;
        let frame = normalized_frame(&input, recipe)?;
        let area = pixel_area(region, &frame)?;
        levels_from_sample(&frame, area, point.into(), &recipe.clone().clamped().invert)
    }

    /// The recipe's colour settings with the three colour axes set so that the area becomes
    /// neutral: the area is taken after the Invert stage and before the colour stage, so the
    /// recipe's film base, crop and levels count, and its temperature, tint and the rest are kept.
    /// `region` is in fractions of the cropped frame, as for [`Self::sample_levels`]. An area that
    /// is black, or too far from neutral for the axes to correct, is refused.
    pub fn sample_neutral(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        region: Crop,
    ) -> Result<Color, AppError> {
        let entry = self.ensure(library, id)?;
        let now = current(library, id, recipe)?;
        let mut input = entry.input_on(self.dust_removal(), now.film_base);
        self.use_cleaner(library, id, &entry, now.film_type, &now.recipe, &mut input)?;
        let frame = inverted_frame(&input, &now.recipe)?;
        let Rect { x, y, w, h } = pixel_area(region, &frame)?;
        neutral_balance(&frame, Area { x, y, w, h }, &recipe.clone().clamped().color)
    }

    /// Renders a preview whose long edge is at most `max_edge` (never above the proxy's) and
    /// returns it as the header and RGBA8 bytes described at [`HEADER_BYTES`]. Returns `Cancelled`
    /// when a newer sequence number arrived for this frame before the render started or while it
    /// ran; a running render then stops before its next stage or the conversion to RGBA.
    pub fn render(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        max_edge: u32,
        seq: u64,
    ) -> Result<Vec<u8>, AppError> {
        self.render_preview(library, id, recipe, max_edge, seq, &mut |_| {})
    }

    /// [`Self::render`], reporting each stage as it starts, so a test can act during a render.
    fn render_preview(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        max_edge: u32,
        seq: u64,
        trace: &mut dyn FnMut(Stage),
    ) -> Result<Vec<u8>, AppError> {
        if !(MIN_EDGE..=MAX_EDGE).contains(&max_edge) {
            return Err(AppError::new(
                ErrorCode::InvalidInput,
                "A preview must be between 256 and 4096 pixels on its long edge.",
            )
            .with_details(max_edge.to_string()));
        }
        let entry = self.ensure(library, id)?;
        entry.latest.fetch_max(seq, Ordering::SeqCst);
        let _turn = entry
            .render_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let wanted = || {
            if entry.latest.load(Ordering::SeqCst) > seq {
                return Err(superseded());
            }
            Ok(())
        };
        wanted()?;
        let now = current(library, id, recipe)?;
        let mut input = entry.input_on(self.dust_removal(), now.film_base);
        self.use_cleaner(library, id, &entry, now.film_type, &now.recipe, &mut input)?;
        let target = RenderTarget::Preview { max_edge };
        let image = render_unless(&input, &now.recipe, target, trace, &wanted)?;
        wanted()?;
        let rgba = to_rgba8_srgb(&image)?;
        wanted()?;
        let mut out = Vec::with_capacity(HEADER_BYTES + rgba.len());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&image.width.to_le_bytes());
        out.extend_from_slice(&image.height.to_le_bytes());
        out.extend_from_slice(&rgba);
        Ok(out)
    }

    /// Renders the frame at full size, as an export would (see `export::render_full`), and returns
    /// the part of it in `region` as the header and RGBA8 bytes described at
    /// [`DETAIL_HEADER_BYTES`]. `region` is in fractions of the whole rendered picture (each from
    /// 0 to 1), rounded outwards to whole pixels, and at most [`MAX_DETAIL_EDGE`] pixels a side.
    ///
    /// One picture is kept: while the frame and the (clamped) recipe stay the same, regions are cut
    /// from it; any other frame or recipe renders afresh and replaces it. A picture nobody asked for
    /// in [`DETAIL_IDLE_SECS`] is released. `seq` supersedes older requests for the same frame, which
    /// come back as `Cancelled`; a render that was already running finishes, and its picture is kept
    /// unless a newer request brought another recipe.
    ///
    /// A render waits for its turn behind an export's frame (P-52); a region of the held picture
    /// does not. A request that is superseded, or whose view is left, while it waits is not
    /// rendered.
    ///
    /// Beside that picture one more is kept: the frame's picture after noise reduction, at 12 bytes
    /// a pixel (ADR 0016). A request for another recipe whose key (see [`KeptKey`]: the scan, the
    /// roll's flat field and film base, the dust flag and the recipe's dust, crop, base, invert and
    /// noise) is unchanged starts from a copy of it and does not decode the scan or run the first
    /// five stages; any other request makes it afresh. It is released with the detail picture, by
    /// the same rules, and the export never uses it: it releases both before each frame.
    pub fn render_detail(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        region: Crop,
        seq: u64,
    ) -> Result<Vec<u8>, AppError> {
        self.render_detail_at(library, id, recipe, region, seq, Instant::now())
    }

    /// [`Self::render_detail`] with the time given, so a test does not have to wait.
    fn render_detail_at(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        region: Crop,
        seq: u64,
        now: Instant,
    ) -> Result<Vec<u8>, AppError> {
        // Refused before anything is rendered; the size in pixels is checked once it is known.
        detail_pixels(region, 1, 1)?;
        // The base that goes with these points: an import may replace it while this waits its turn.
        let CurrentEdit {
            recipe,
            film_base,
            film_type,
            ..
        } = current(library, id, &recipe.clone().clamped())?;
        let detail = &self.detail;
        let generation = detail.generation.load(Ordering::SeqCst);
        {
            let mut latest = detail.latest.lock().unwrap_or_else(PoisonError::into_inner);
            let entry = latest.entry(id).or_insert_with(|| (seq, recipe.clone()));
            if seq >= entry.0 {
                *entry = (seq, recipe.clone());
            }
        }
        let newest = || {
            detail
                .latest
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&id)
                .cloned()
        };
        let overtaken = || newest().is_some_and(|(n, _)| n > seq);
        let context = || DetailContext {
            film_base,
            film_type,
            dust_removal: self.dust_removal(),
        };
        if overtaken() {
            return Err(superseded());
        }
        if let Some(answer) = self.cut_held(id, &recipe, context(), region, seq, now) {
            return answer;
        }
        // A render needs the full-size turn, which an export holds for a whole frame. It is waited
        // for with neither picture locked: `release_idle_detail`, which opening a frame calls,
        // would block behind this request. A newer request takes over its place and ends it.
        let Some(_turn) = self.full_size.take_for_view(seq) else {
            return Err(superseded());
        };
        if overtaken() {
            return Err(superseded());
        }
        // Another request may have made this very picture while this one waited.
        if let Some(answer) = self.cut_held(id, &recipe, context(), region, seq, now) {
            return answer;
        }
        let mut slot = detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut kept = detail.kept.lock().unwrap_or_else(PoisonError::into_inner);
        // The view was left while this waited: nothing is rendered. The pictures are emptied here
        // too, in case `release_detail` found them locked and could not.
        if detail.generation.load(Ordering::SeqCst) != generation {
            *slot = None;
            *kept = None;
            return Err(superseded());
        }
        Self::release_kept_if_idle(&mut kept, now);
        // The old picture goes before the new one is made, so two never coexist.
        *slot = None;
        // A request for another frame releases the kept picture; one for this frame keeps it for
        // the edits that leave it valid (`render_detail_picture` decides).
        if kept.as_ref().is_some_and(|k| k.key.frame != id) {
            *kept = None;
        }
        let rendered = self.render_detail_picture(library, id, &recipe, context(), now, &mut kept);
        // The view was left meanwhile: nothing of this render is kept, the picture after noise
        // reduction included (`release_detail` could not take it from a render in flight).
        if detail.generation.load(Ordering::SeqCst) != generation {
            *kept = None;
        }
        let picture = rendered?;
        detail.renders.fetch_add(1, Ordering::SeqCst);
        let (newest_seq, newest_recipe) = newest().unwrap_or((seq, recipe.clone()));
        // Kept unless another recipe was asked for meanwhile, or the view released it.
        if detail.generation.load(Ordering::SeqCst) != generation {
            return Err(superseded());
        }
        if newest_recipe == recipe {
            *slot = Some(picture);
        }
        if newest_seq > seq || newest_recipe != recipe {
            return Err(superseded());
        }
        let Some(picture) = slot.as_mut() else {
            return Err(superseded());
        };
        Self::cut_from(picture, &mut kept, region, seq, now)
    }

    /// The region cut from the held picture when that one is what the request is for; `None` when
    /// it has to be rendered. The locks it takes are free again when it returns.
    fn cut_held(
        &self,
        id: FrameId,
        recipe: &Recipe,
        context: DetailContext,
        region: Crop,
        seq: u64,
        now: Instant,
    ) -> Option<Result<Vec<u8>, AppError>> {
        let mut slot = self
            .detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let mut kept = self
            .detail
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Self::release_if_idle(&mut slot, now);
        Self::release_kept_if_idle(&mut kept, now);
        let picture = slot
            .as_mut()
            .filter(|p| p.frame_id == id && p.recipe == *recipe && p.context == context)?;
        Some(Self::cut_from(picture, &mut kept, region, seq, now))
    }

    /// The answer to a request from `picture`, which marks both pictures as used.
    fn cut_from(
        picture: &mut DetailPicture,
        kept: &mut Option<KeptPicture>,
        region: Crop,
        seq: u64,
        now: Instant,
    ) -> Result<Vec<u8>, AppError> {
        picture.used = now;
        if let Some(kept) = kept.as_mut() {
            kept.used = now;
        }
        let pixels = detail_pixels(region, picture.width, picture.height)?;
        Ok(picture.cut(seq, pixels))
    }

    /// Renders the frame at full size with `recipe`, the way an export does: the scan decoded and
    /// taken through the stages up to noise reduction, a copy of that picture put into `kept`,
    /// then the stages after it, the output sharpening and the conversion. When `kept` already
    /// holds the picture for this very key (see [`KeptKey`]) the decode and those stages are
    /// skipped and the render starts from a copy of it. Whenever `kept` cannot be used it is
    /// emptied before the new picture is made, so two are never held; when a copy cannot be
    /// allocated nothing is kept and the render goes on as it did before the picture was kept.
    fn render_detail_picture(
        &self,
        library: &Library,
        id: FrameId,
        recipe: &Recipe,
        context: DetailContext,
        now: Instant,
        kept: &mut Option<KeptPicture>,
    ) -> Result<DetailPicture, AppError> {
        #[cfg(test)]
        if let Some(hook) = self.during_detail_render.lock().unwrap().take() {
            hook();
        }
        let (frame, sources, flat) = library.read(|c| {
            let frame = c.get_frame(id)?;
            let flat = c.get_flat_field(frame.roll_id)?;
            Ok((frame, c.sources_of(id)?, flat))
        })?;
        let key = KeptKey::new(library, &frame, &sources, flat, recipe, context);
        let start = if kept.as_ref().is_some_and(|k| k.key == key) {
            let copy = kept.as_ref().and_then(|k| self.copy(&k.image));
            if copy.is_none() {
                *kept = None;
            }
            copy
        } else {
            *kept = None;
            None
        };
        let image = match start {
            Some(after_noise) => render_full_from_noise(after_noise, recipe, None)?,
            None => {
                self.detail.file_reads.fetch_add(1, Ordering::SeqCst);
                let (mut full, mut ir) = read_full_with(
                    library,
                    &frame,
                    &sources,
                    context.dust_removal,
                    key.flat_field.as_ref(),
                )?;
                dust::clean_full(&mut full, &mut ir, context.film_type, recipe);
                let input = PipelineInput {
                    rgb: Arc::new(full),
                    ir: ir.map(Arc::new),
                    film_base: context.film_base,
                    film_base_trusted: false,
                    light: None,
                    full_long_edge: None,
                    kind: frame.kind,
                };
                // `input` is handed over, so the scan is not held twice (P-52).
                let after_noise =
                    render_up_to_noise(input, recipe, RenderTarget::Full, &mut |_| {})?;
                if let Some(image) = self.copy(&after_noise) {
                    *kept = Some(KeptPicture {
                        key,
                        image,
                        used: now,
                    });
                }
                render_full_from_noise(after_noise, recipe, None)?
            }
        };
        let rgba = to_rgba8_srgb(&image)?;
        Ok(DetailPicture {
            frame_id: id,
            recipe: recipe.clone(),
            context,
            width: image.width,
            height: image.height,
            rgba,
            used: now,
        })
    }

    /// [`try_copy`], which a test can make fail.
    fn copy(&self, image: &ImageF32) -> Option<ImageF32> {
        #[cfg(test)]
        if self.detail.fail_copies.load(Ordering::SeqCst) {
            return None;
        }
        try_copy(image)
    }

    fn release_if_idle(slot: &mut Option<DetailPicture>, now: Instant) {
        let idle = Duration::from_secs(DETAIL_IDLE_SECS);
        if slot
            .as_ref()
            .is_some_and(|p| now.saturating_duration_since(p.used) >= idle)
        {
            *slot = None;
        }
    }

    fn release_kept_if_idle(slot: &mut Option<KeptPicture>, now: Instant) {
        let idle = Duration::from_secs(DETAIL_IDLE_SECS);
        if slot
            .as_ref()
            .is_some_and(|k| now.saturating_duration_since(k.used) >= idle)
        {
            *slot = None;
        }
    }

    /// Releases the detail picture, and the picture kept after noise reduction, when nobody has
    /// used them for [`DETAIL_IDLE_SECS`]. Called when a
    /// frame is opened (`develop_open`) and before every detail request; there is no timer thread.
    pub fn release_idle_detail(&self) {
        self.release_idle_detail_at(Instant::now());
    }

    fn release_idle_detail_at(&self, now: Instant) {
        let mut slot = self
            .detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Self::release_if_idle(&mut slot, now);
        let mut kept = self
            .detail
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        Self::release_kept_if_idle(&mut kept, now);
    }

    /// Waits for the one full-size turn (P-52). The holder renders at full size; nobody who holds
    /// one of the detail pictures' locks may ask for it.
    pub(crate) fn full_size_turn(&self) -> Turn<'_> {
        self.full_size.take()
    }

    /// The queue for the full-size turn, which tests watch.
    #[cfg(test)]
    pub(crate) fn full_size_queue(&self) -> &FullSizeTurn {
        &self.full_size
    }

    /// Drops the detail picture and the picture kept after noise reduction, so an exported frame
    /// does not hold them beside its own. Called with the full-size turn, so no detail render is
    /// working on them. Unlike [`Self::release_detail`] it leaves the requests alone: one that
    /// waits behind the export is still wanted, and is rendered after the frame.
    pub(crate) fn release_for_export(&self) {
        *self
            .detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .detail
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
    }

    /// Memory held by the detail picture (0 when there is none).
    pub fn detail_bytes(&self) -> usize {
        self.detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |p| p.rgba.len())
    }

    /// Memory held by the picture kept after noise reduction (0 when there is none).
    pub fn kept_bytes(&self) -> usize {
        self.detail
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .as_ref()
            .map_or(0, |k| k.image.data.len() * std::mem::size_of::<f32>())
    }

    /// How many times a detail render decoded the scan (for tests); a render from the kept
    /// picture does not.
    pub fn detail_file_reads(&self) -> usize {
        self.detail.file_reads.load(Ordering::SeqCst)
    }

    /// How many full-size detail renders have been made (for tests).
    pub fn detail_renders(&self) -> usize {
        self.detail.renders.load(Ordering::SeqCst)
    }

    /// The cached frames, most recently used first.
    pub fn cached(&self) -> Vec<FrameId> {
        self.cache().iter().map(|(id, _)| *id).collect()
    }

    /// Memory held by the cached proxies.
    pub fn cached_bytes(&self) -> usize {
        self.cache().iter().map(|(_, e)| e.bytes()).sum()
    }

    /// Drops the detail picture and the picture kept after noise reduction and forgets the detail
    /// requests' sequence numbers (the Develop view was left); the proxy cache stays. Safe with nothing cached. It does not wait for a render in
    /// flight: it bumps the release generation first, so a render that began before it discards its
    /// picture when it ends (and answers `Cancelled`), and then drops the picture if no render is
    /// holding it. A request still waiting for its turn behind an export is not rendered at all.
    pub fn release_detail(&self) {
        self.detail.generation.fetch_add(1, Ordering::SeqCst);
        self.detail
            .latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if let Ok(mut slot) = self.detail.picture.try_lock() {
            *slot = None;
        }
        // A render in flight holds both and discards the kept picture itself when it ends.
        if let Ok(mut kept) = self.detail.kept.try_lock() {
            *kept = None;
        }
    }

    /// Forgets every proxy and the detail picture (another library was opened).
    pub fn clear(&self) {
        self.cache().clear();
        *self
            .detail
            .picture
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        *self
            .detail
            .kept
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.detail
            .latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::Ordering;

    use gtp_core::testing::synthetic::{Params, Pattern};
    use gtp_core::FrameKind;

    use super::*;
    use crate::services::export::render_full;
    use crate::services::roll_frame::{ensure_roll_base, roll_set_film_base};
    use crate::services::testkit::{
        axes_of, balance_of, sprocket_scan, store_balance, wait_until, Fixture, SPROCKET_BASE,
        SPROCKET_PICTURE, STORED_BALANCE,
    };
    use gtp_io::{from_f32_linear, write_tiff16, Compression};
    use gtp_negative::BaseEstimate;

    fn header(bytes: &[u8]) -> (u64, u32, u32) {
        (
            u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
            u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
            u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
        )
    }

    #[test]
    fn opening_a_frame_reports_the_original_and_caches_a_proxy() {
        let t = Fixture::new("open");
        let id = t.frame(1, 2400, 1600);
        assert!(t.service.cached().is_empty());

        let info = t.service.open(&t.library, id).unwrap();
        assert_eq!((info.width, info.height), (2400, 1600));
        assert!(!info.has_ir);
        assert_eq!(info.recipe, Recipe::default(), "never edited");
        assert_eq!(info.roll_base, None);
        assert_eq!(t.service.cached(), [id]);
        // 2048 x 1365 pixels of three f32.
        assert_eq!(t.service.cached_bytes(), 2048 * 1365 * 3 * 4);
    }

    #[test]
    fn open_returns_the_saved_recipe_and_the_rolls_current_base() {
        let t = Fixture::new("fresh");
        let id = t.frame(1, 700, 500);
        t.service.open(&t.library, id).unwrap();

        let mut saved = Recipe::default();
        saved.tone.exposure_ev = 0.5;
        t.library.write(|c| c.save_recipe(id, &saved)).unwrap();
        roll_set_film_base(&t.library, t.roll, Some([0.8, 0.5, 0.3])).unwrap();

        // Cached already, yet the recipe and base are read again.
        let info = t.service.open(&t.library, id).unwrap();
        assert_eq!(info.recipe, saved);
        assert_eq!(info.roll_base, Some([0.8, 0.5, 0.3]));
        assert_eq!(t.service.cached().len(), 1, "no second copy");
    }

    #[test]
    fn a_missing_frame_or_scan_is_not_found() {
        let t = Fixture::new("missing");
        let err = t.service.open(&t.library, FrameId::new()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);

        let bare = FrameId::new();
        t.library
            .write(|c| {
                c.insert_frame(&Frame {
                    id: bare,
                    roll_id: t.roll,
                    index_in_roll: 9,
                    kind: FrameKind::ScanRgbIr,
                    width: 10,
                    height: 10,
                    has_ir: false,
                    note: String::new(),
                    flag: gtp_core::FrameFlag::None,
                    created_at: String::new(),
                    edited_at: None,
                })
            })
            .unwrap();
        let err = t.service.open(&t.library, bare).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert!(t.service.cached().is_empty());
    }

    #[test]
    fn a_frame_with_an_infrared_plane_is_dusted_in_the_preview_unless_the_flag_is_off() {
        use gtp_core::testing::synthetic::Params;
        let t = Fixture::new("dust-preview");
        let dusty = Params {
            width: 400,
            height: 300,
            rebate: [28; 4],
            dust_specks: 8,
            with_ir: true,
            ..Params::default()
        };
        let id = t.frame_params(1, &dusty);
        let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        recipe.dust.cleaner = gtp_core::recipe::DustCleaner::Fill;
        let render = |seq: u64| {
            t.service.render(&t.library, id, &recipe, 400, seq).unwrap()[HEADER_BYTES..].to_vec()
        };
        let on = render(1);
        t.service.set_dust_removal(false);
        let off = render(2);
        assert_ne!(on, off, "the flag switches the stage");
        t.service.set_dust_removal(true);
        assert_eq!(render(3), on, "and back");

        // Dust removal off in the recipe has the same effect as the flag.
        let mut no_dust = recipe.clone();
        no_dust.dust.enabled = false;
        let bytes = t.service.render(&t.library, id, &no_dust, 400, 4).unwrap();
        assert_eq!(bytes[HEADER_BYTES..], off[..]);
    }

    #[test]
    fn an_infrared_file_that_does_not_fit_is_skipped_and_the_frame_still_opens() {
        use gtp_core::testing::synthetic::Params;
        let t = Fixture::new("dust-bad-plane");
        let params = Params {
            width: 200,
            height: 150,
            rebate: [14; 4],
            dust_specks: 4,
            with_ir: true,
            ..Params::default()
        };
        let id = t.frame_params(1, &params);
        let sources = t.library.read(|c| c.sources_of(id)).unwrap();
        let ir = sources.iter().find(|s| s.role == SourceRole::Ir).unwrap();
        let path = t.library.resolve(Path::new(&ir.rel_path)).unwrap();
        let small = gtp_io::Tiff16 {
            width: 10,
            height: 10,
            channels: 1,
            data: vec![0; 100],
        };
        gtp_io::write_tiff16(&path, &small, gtp_io::Compression::None).unwrap();
        let info = t.service.open(&t.library, id).unwrap();
        assert!(info.has_ir);
        t.service
            .render(&t.library, id, &Recipe::default(), 300, 1)
            .unwrap();
        assert!(t.service.get(id).unwrap().ir.is_none());
    }
    #[test]
    fn a_preview_is_a_header_then_rgba8_pixels() {
        let t = Fixture::new("render");
        let id = t.frame(1, 1200, 800);
        t.service.open(&t.library, id).unwrap();

        let bytes = t
            .service
            .render(&t.library, id, &Recipe::default(), 600, 42)
            .unwrap();
        let (seq, w, h) = header(&bytes);
        assert_eq!(seq, 42);
        assert!(w.max(h) <= 600 && w > 0 && h > 0);
        assert_eq!(bytes.len(), HEADER_BYTES + (w * h * 4) as usize);
        assert!(
            bytes[HEADER_BYTES..].chunks(4).all(|px| px[3] == 255),
            "opaque"
        );

        // The recipe changes the picture.
        let mut brighter = Recipe::default();
        brighter.tone.exposure_ev = 1.0;
        let other = t
            .service
            .render(&t.library, id, &brighter, 600, 43)
            .unwrap();
        assert_ne!(bytes[HEADER_BYTES..], other[HEADER_BYTES..]);
    }

    #[test]
    fn a_preview_is_never_larger_than_the_proxy() {
        let t = Fixture::new("cap");
        let id = t.frame(1, 2400, 1600);
        let bytes = t
            .service
            .render(&t.library, id, &Recipe::default(), MAX_EDGE, 1)
            .unwrap();
        let (_, w, h) = header(&bytes);
        assert!(w.max(h) <= PROXY_EDGE, "{w}x{h}");
    }

    #[test]
    fn the_cached_proxy_knows_the_long_edge_of_the_scan_it_came_from() {
        let t = Fixture::new("scale");
        let id = t.frame(1, 2400, 1600);
        let entry = t.service.ensure(&t.library, id).unwrap();
        let input = entry.input(false);
        assert_eq!(input.rgb.width.max(input.rgb.height), PROXY_EDGE);
        assert_eq!(input.full_long_edge, Some(2400));
        // So a preview of that proxy is rendered at a scale below 1, and thumbnails likewise.
        let scale = crate::pipeline::render_scale(PROXY_EDGE, &input);
        assert!((scale - PROXY_EDGE as f32 / 2400.0).abs() < 1e-6, "{scale}");
        let (thumb, _) = t.service.thumbnail_input(&t.library, id).unwrap();
        assert_eq!(thumb.full_long_edge, Some(2400));
    }

    #[test]
    fn the_preview_size_is_validated() {
        let t = Fixture::new("edge");
        let id = t.frame(1, 700, 500);
        for edge in [0, MIN_EDGE - 1, MAX_EDGE + 1] {
            let err = t
                .service
                .render(&t.library, id, &Recipe::default(), edge, 1)
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{edge}");
        }
        for edge in [MIN_EDGE, MAX_EDGE] {
            t.service
                .render(&t.library, id, &Recipe::default(), edge, 1)
                .unwrap();
        }
    }

    #[test]
    fn the_recipe_is_clamped_on_the_way_in_and_a_bad_one_is_refused() {
        let t = Fixture::new("clamp");
        let id = t.frame(1, 700, 500);
        let mut wild = Recipe::default();
        wild.tone.exposure_ev = 1000.0;
        wild.tone.contrast = -5000.0;
        let from_wild = t.service.render(&t.library, id, &wild, 400, 1).unwrap();
        let from_clamped = t
            .service
            .render(&t.library, id, &wild.clone().clamped(), 400, 2)
            .unwrap();
        assert_eq!(from_wild[HEADER_BYTES..], from_clamped[HEADER_BYTES..]);

        let mut broken = Recipe::default();
        broken.tone.curve.master = vec![[0.5, 0.5]];
        let err = t
            .service
            .render(&t.library, id, &broken, 400, 3)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn only_the_newest_request_for_a_frame_gets_a_picture() {
        let t = Fixture::new("stale");
        let id = t.frame(1, 700, 500);
        let recipe = Recipe::default();

        t.service.render(&t.library, id, &recipe, 400, 10).unwrap();
        // An older request arriving late is dropped; the same number is not "older".
        let late = t
            .service
            .render(&t.library, id, &recipe, 400, 9)
            .unwrap_err();
        assert_eq!(late.code, ErrorCode::Cancelled);
        t.service.render(&t.library, id, &recipe, 400, 10).unwrap();
        t.service.render(&t.library, id, &recipe, 400, 11).unwrap();
    }

    #[test]
    fn a_render_that_waits_its_turn_is_dropped_when_a_newer_one_arrives() {
        let t = Fixture::new("queue");
        let id = t.frame(1, 700, 500);
        t.service.open(&t.library, id).unwrap();
        let entry = t.service.get(id).unwrap();

        // The frame is busy: hold its render turn, queue a request, then a newer one is seen.
        let busy = entry.render_lock.lock().unwrap();
        let result = std::thread::scope(|scope| {
            let queued =
                scope.spawn(|| t.service.render(&t.library, id, &Recipe::default(), 400, 1));
            entry.latest.store(2, Ordering::SeqCst);
            drop(busy);
            queued.join().unwrap()
        });
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    }

    #[test]
    fn a_render_superseded_while_it_runs_stops_before_the_next_stage() {
        let t = Fixture::new("midway");
        let id = t.frame(1, 700, 500);
        t.service.open(&t.library, id).unwrap();
        let entry = t.service.get(id).unwrap();

        // A newer request is seen during the inversion, and then during the last stage.
        for (during, stages_run) in [(Stage::Invert, 4), (Stage::Vignette, 11)] {
            let seq = entry.latest.load(Ordering::SeqCst) + 1;
            let mut ran = Vec::new();
            let result = t.service.render_preview(
                &t.library,
                id,
                &Recipe::default(),
                400,
                seq,
                &mut |stage| {
                    ran.push(stage);
                    if stage == during {
                        entry.latest.store(seq + 1, Ordering::SeqCst);
                    }
                },
            );
            assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
            assert_eq!(
                ran,
                crate::pipeline::STAGE_ORDER[..stages_run],
                "{during:?}"
            );
            assert!(
                entry.render_lock.try_lock().is_ok(),
                "the next render can start"
            );
        }
    }

    #[test]
    fn a_preview_nothing_supersedes_has_the_bytes_of_the_whole_pipeline() {
        let t = Fixture::new("same-bytes");
        let id = t.frame(1, 700, 500);
        let mut recipe = Recipe::default();
        recipe.tone.exposure_ev = 0.5;
        recipe.geometry.rot90 = 1;

        let bytes = t.service.render(&t.library, id, &recipe, 400, 1).unwrap();
        let input = t.service.get(id).unwrap().input(true);
        let target = RenderTarget::Preview { max_edge: 400 };
        let image = crate::pipeline::render(&input, &recipe, target).unwrap();
        assert_eq!(header(&bytes), (1, image.width, image.height));
        assert_eq!(bytes[HEADER_BYTES..], to_rgba8_srgb(&image).unwrap()[..]);
    }

    #[test]
    fn requests_for_different_frames_do_not_supersede_each_other() {
        let t = Fixture::new("two");
        let (a, b) = (t.frame(1, 700, 500), t.frame(2, 700, 500));
        let recipe = Recipe::default();
        t.service.render(&t.library, a, &recipe, 400, 50).unwrap();
        t.service.render(&t.library, b, &recipe, 400, 1).unwrap();
    }

    #[test]
    fn the_cache_keeps_four_frames_and_drops_the_least_recently_used() {
        let t = Fixture::new("lru");
        let ids: Vec<FrameId> = (1..=5).map(|n| t.frame(n, 640, 480)).collect();
        for id in &ids[..4] {
            t.service.open(&t.library, *id).unwrap();
        }
        assert_eq!(t.service.cached(), [ids[3], ids[2], ids[1], ids[0]]);

        // Using the oldest makes it the newest, so the next one to go is the second oldest.
        t.service.open(&t.library, ids[0]).unwrap();
        t.service.open(&t.library, ids[4]).unwrap();
        assert_eq!(t.service.cached(), [ids[4], ids[0], ids[3], ids[2]]);
        assert!(t.service.cached_bytes() <= CACHE_FRAMES * 640 * 480 * 3 * 4);

        // An evicted frame renders again, by decoding its original once more.
        t.service
            .render(&t.library, ids[1], &Recipe::default(), 400, 1)
            .unwrap();
        assert_eq!(t.service.cached()[0], ids[1]);
        assert_eq!(t.service.cached().len(), CACHE_FRAMES);

        t.service.clear();
        assert!(t.service.cached().is_empty());
    }

    #[test]
    fn analysis_finds_the_frame_and_base_and_makes_an_auto_recipe() {
        let t = Fixture::new("analyze");
        let id = t.frame(1, 1000, 700);
        let found = t.service.analyze(&t.library, id, None).unwrap();
        assert!(found.frame_confidence > 0.5, "{}", found.frame_confidence);
        assert!(found.base_confidence > 0.5, "{}", found.base_confidence);
        assert!(!found.base_given);
        assert_eq!(found.auto_recipe.geometry.crop, found.frame_rect);
        assert_eq!(found.histogram.red.len(), 256);
        assert!(found.histogram.luma.iter().sum::<u32>() > 0);

        roll_set_film_base(&t.library, t.roll, Some(found.base_rgb)).unwrap();
        t.service.open(&t.library, id).unwrap();
        assert!(t.service.analyze(&t.library, id, None).unwrap().base_given);
    }

    #[test]
    fn analysis_with_a_look_carries_its_curve_and_the_rest_is_the_same() {
        let t = Fixture::new("analyze-look");
        let id = t.frame(1, 1000, 700);
        let neutral = t.service.analyze(&t.library, id, None).unwrap();
        let looked = t
            .service
            .analyze_with_look(&t.library, id, None, Look::FilmLog)
            .unwrap();
        let default_master = Recipe::default().tone.curve.master;
        assert_eq!(neutral.auto_recipe.tone.curve.master, default_master);
        assert_eq!(looked.auto_recipe.tone.curve.master.len(), 16);
        let mut without = looked.auto_recipe.clone();
        without.tone.curve.master = default_master;
        assert_eq!(without, neutral.auto_recipe);
        assert_eq!(looked.frame_rect, neutral.frame_rect);
        assert_eq!(looked.base_rgb, neutral.base_rgb);
        let none = t
            .service
            .analyze_with_look(&t.library, id, None, Look::Neutral)
            .unwrap();
        assert_eq!(none.auto_recipe, neutral.auto_recipe);
    }

    #[test]
    fn running_auto_again_leaves_the_colour_axes_at_0_also_with_a_stored_balance() {
        let t = Fixture::new("analyze-balance");
        let id = t.frame(1, 1000, 700);
        let plain = t.service.analyze(&t.library, id, None).unwrap();
        assert_eq!(axes_of(&plain.auto_recipe), [0.0; 3]);
        assert_eq!(balance_of(&t.library, t.roll), None, "nothing is stored");

        store_balance(&t.library, t.roll);
        let again = t.service.analyze(&t.library, id, None).unwrap();
        assert_eq!(axes_of(&again.auto_recipe), [0.0; 3]);
        assert_eq!(again.auto_recipe, plain.auto_recipe);
        assert_eq!(again.histogram.red, plain.histogram.red);
        assert_eq!(again.histogram.green, plain.histogram.green);
        assert_eq!(again.histogram.blue, plain.histogram.blue);
        assert_eq!(balance_of(&t.library, t.roll), Some(STORED_BALANCE));

        // Colour axes the user saved are kept.
        let mut saved = again.auto_recipe;
        saved.color.red_cyan = 12.0;
        saved.color.blue_yellow = -8.0;
        save_recipe(&t.library, id, saved.clone()).unwrap();
        t.service.analyze(&t.library, id, None).unwrap();
        assert_eq!(t.service.open(&t.library, id).unwrap().recipe, saved);
        assert_eq!(t.stored(id), Some(saved));
    }

    #[test]
    fn analysis_with_a_given_base_uses_it_and_the_levels_fit_it() {
        let t = Fixture::new("analyze-base");
        let id = t.frame(1, 1000, 700);
        let measured = t.service.analyze(&t.library, id, None).unwrap();
        assert!(!measured.base_given);

        // The base the scan really has gives the same picture as measuring it.
        let same = t
            .service
            .analyze(&t.library, id, Some(measured.base_rgb))
            .unwrap();
        assert!(same.base_given);
        assert_eq!(same.base_rgb, measured.base_rgb);
        assert_eq!(same.auto_recipe.base.rgb, measured.base_rgb);
        assert_eq!(same.auto_recipe.invert, measured.auto_recipe.invert);

        // Another base is used as given, and the levels follow it.
        let darker = measured.base_rgb.map(|v| v * 0.8);
        let other = t.service.analyze(&t.library, id, Some(darker)).unwrap();
        assert_eq!(other.base_rgb, darker);
        assert_eq!(other.auto_recipe.base.rgb, darker);
        assert_ne!(other.auto_recipe.invert, measured.auto_recipe.invert);
    }

    #[test]
    fn analysis_finds_the_frame_with_a_base_that_can_be_trusted() {
        let t = Fixture::new("analyze-trust");
        let id = t.frame(1, 600, 400);
        let sources = t.library.read(|c| c.sources_of(id)).unwrap();
        let path = t.library.resolve(Path::new(&sources[0].rel_path)).unwrap();
        write_tiff16(&path, &from_f32_linear(&sprocket_scan()), Compression::None).unwrap();
        let found = |base| {
            let r = t.service.analyze(&t.library, id, base).unwrap().frame_rect;
            let got = [r.x, r.y, r.x + r.w, r.y + r.h];
            got.iter()
                .zip(SPROCKET_PICTURE)
                .all(|(got, want)| (got - want).abs() <= 0.01)
        };

        // A guess does not decide, whether it is taken from the roll or sent by the view.
        let guess = BaseEstimate {
            rgb: SPROCKET_BASE,
            confidence: 0.1,
        };
        ensure_roll_base(&t.library, t.roll, guess).unwrap();
        assert!(!found(None));
        assert!(!found(Some(SPROCKET_BASE)));
        // A base the user picked does.
        assert!(found(Some(SPROCKET_BASE.map(|v| v * 1.01))));
        // And so does the roll's base once it is set by hand.
        roll_set_film_base(&t.library, t.roll, Some(SPROCKET_BASE)).unwrap();
        assert!(found(None));
        assert!(found(Some(SPROCKET_BASE)));
    }

    #[test]
    fn a_base_that_is_not_usable_is_refused() {
        let t = Fixture::new("analyze-bad-base");
        let id = t.frame(1, 400, 300);
        for bad in [
            [f32::NAN, 0.5, 0.5],
            [0.5, f32::INFINITY, 0.5],
            [0.5, 0.5, 0.0],
            [-0.1, 0.5, 0.5],
            [0.5, 0.5, 1.0e9],
        ] {
            let err = t.service.analyze(&t.library, id, Some(bad)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{bad:?}");
        }
    }

    #[test]
    fn the_base_is_sampled_from_an_area_of_the_scan_given_in_fractions() {
        let t = Fixture::new("sample");
        let id = t.frame(1, 1000, 700);
        let measured = t.service.analyze(&t.library, id, None).unwrap().base_rgb;

        // The rebate is a band of 1/14 of the width down the left side: a click and a box on it.
        let click = Crop {
            x: 0.02,
            y: 0.45,
            w: 0.02,
            h: 0.03,
        };
        let drag = Crop {
            x: 0.005,
            y: 0.1,
            w: 0.05,
            h: 0.8,
        };
        for region in [click, drag] {
            let picked = t.service.sample_base(&t.library, id, region).unwrap();
            for (got, want) in picked.iter().zip(measured) {
                assert!(
                    (got - want).abs() / want < 0.02,
                    "{picked:?} vs {measured:?}"
                );
            }
        }
        assert_eq!(
            t.service.cached(),
            [id],
            "the proxy is kept for the next pick"
        );
    }

    #[test]
    fn an_area_outside_the_picture_or_without_size_is_refused() {
        let t = Fixture::new("sample-bad");
        let id = t.frame(1, 400, 300);
        let area = |x, y, w, h| Crop { x, y, w, h };
        for region in [
            area(0.5, 0.5, 0.6, 0.1),
            area(-0.1, 0.0, 0.2, 0.2),
            area(0.1, 0.1, 0.0, 0.2),
            area(0.1, 0.1, 0.2, -0.2),
            area(f32::NAN, 0.1, 0.2, 0.2),
            area(0.1, 0.1, f32::INFINITY, 0.2),
        ] {
            let err = t.service.sample_base(&t.library, id, region).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{region:?}");
        }
        let err = t
            .service
            .sample_base(&t.library, FrameId::new(), area(0.1, 0.1, 0.2, 0.2))
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_picked_white_or_black_sets_its_end_from_the_density_under_the_area() {
        let t = Fixture::new("levels");
        let id = t.frame(1, 1000, 700);
        let auto = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        let corner = |x: f32, y: f32| Crop {
            x,
            y,
            w: 0.05,
            h: 0.05,
        };

        // The synthetic picture runs from black at its top left to white at its bottom right.
        let white = t
            .service
            .sample_levels(
                &t.library,
                id,
                &auto,
                corner(0.95, 0.95),
                LevelsPoint::White,
            )
            .unwrap();
        let black = t
            .service
            .sample_levels(&t.library, id, &auto, corner(0.0, 0.0), LevelsPoint::Black)
            .unwrap();
        for c in 0..3 {
            let span = auto.invert.white[c] - auto.invert.black[c];
            assert!(
                (white.white[c] - auto.invert.white[c]).abs() < 0.1 * span,
                "{white:?} vs {:?}",
                auto.invert
            );
            assert!(
                (black.black[c] - auto.invert.black[c]).abs() < 0.1 * span,
                "{black:?} vs {:?}",
                auto.invert
            );
        }
        assert_eq!(white.black, auto.invert.black, "the other end is kept");
        assert_eq!(black.white, auto.invert.white, "the other end is kept");
    }

    fn set_film_type(t: &Fixture, film_type: gtp_core::FilmType) {
        crate::services::roll_frame::roll_update(
            &t.library,
            t.roll,
            crate::services::roll_frame::RollInput {
                name: "Roll".into(),
                film_type,
                ..Default::default()
            },
        )
        .unwrap();
    }

    #[test]
    fn analysis_of_a_black_and_white_roll_gives_the_combined_inversion_and_a_colour_roll_does_not()
    {
        let t = Fixture::new("analyze-bw");
        let id = t.frame_with(1, 800, 560, Pattern::Wedge);
        let colour = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        assert_eq!(colour.invert.combine, None);
        assert!(!colour.mono.enabled);

        set_film_type(&t, gtp_core::FilmType::BwSilver);
        let bw = t.service.analyze(&t.library, id, None).unwrap();
        let recipe = bw.auto_recipe;
        assert!(recipe.invert.combine.is_some());
        assert!(recipe.mono.enabled);
        assert_eq!(
            [
                recipe.color.red_cyan,
                recipe.color.green_magenta,
                recipe.color.blue_yellow
            ],
            [0.0; 3]
        );
        // The crop and the base are what the colour analysis found.
        assert_eq!(recipe.geometry.crop, colour.geometry.crop);
        assert_eq!(recipe.base, colour.base);
    }

    #[test]
    fn a_picked_level_on_a_combined_frame_sets_one_point_in_all_three_channels() {
        let t = Fixture::new("levels-combined");
        let id = t.frame_with(1, 1000, 700, Pattern::Wedge);
        set_film_type(&t, gtp_core::FilmType::BwChromogenic);
        let auto = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        assert!(auto.invert.combine.is_some());
        // The wedge steps go from black on the left to white on the right.
        let strip = |x: f32| Crop {
            x,
            y: 0.2,
            w: 0.05,
            h: 0.6,
        };
        let white = t
            .service
            .sample_levels(&t.library, id, &auto, strip(0.93), LevelsPoint::White)
            .unwrap();
        let black = t
            .service
            .sample_levels(&t.library, id, &auto, strip(0.01), LevelsPoint::Black)
            .unwrap();
        let span = auto.invert.white[0] - auto.invert.black[0];
        for set in [white, black] {
            assert_eq!(set.combine, auto.invert.combine);
            assert!(set.white[0] == set.white[1] && set.white[1] == set.white[2]);
            assert!(set.black[0] == set.black[1] && set.black[1] == set.black[2]);
        }
        assert!((white.white[0] - auto.invert.white[0]).abs() < 0.1 * span);
        assert!((black.black[0] - auto.invert.black[0]).abs() < 0.1 * span);
        assert_eq!(white.black, auto.invert.black, "the other end is kept");
        assert_eq!(black.white, auto.invert.white, "the other end is kept");
        // The new points render: the result is still one grey.
        let mut recipe = auto.clone();
        recipe.invert = white;
        let bytes = t.service.render(&t.library, id, &recipe, 512, 1).unwrap();
        assert!(bytes[HEADER_BYTES..]
            .chunks(4)
            .all(|p| p[0] == p[1] && p[1] == p[2]));
    }

    #[test]
    fn a_picked_level_follows_the_recipes_film_base() {
        let t = Fixture::new("levels-base");
        let id = t.frame(1, 1000, 700);
        let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        recipe.base.source = gtp_core::recipe::BaseSource::Manual;
        let area = Crop {
            x: 0.4,
            y: 0.4,
            w: 0.1,
            h: 0.1,
        };
        let before = t
            .service
            .sample_levels(&t.library, id, &recipe, area, LevelsPoint::White)
            .unwrap();
        // A base twice as bright halves every transmittance: 0.30103 more density.
        recipe.base.rgb = recipe.base.rgb.map(|v| v * 2.0);
        let after = t
            .service
            .sample_levels(&t.library, id, &recipe, area, LevelsPoint::White)
            .unwrap();
        for c in 0..3 {
            assert!(
                (after.white[c] - before.white[c] - std::f32::consts::LOG10_2).abs() < 1e-3,
                "{before:?} {after:?}"
            );
        }
    }

    #[test]
    fn a_picked_neutral_makes_the_area_grey_and_keeps_the_other_colour_settings() {
        let t = Fixture::new("neutral");
        let id = t.frame(1, 1000, 700);
        let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        recipe.color.temperature = 12.0;
        recipe.color.saturation = 1.2;
        // Off the diagonal of the synthetic gradient, so the area is clearly tinted.
        let region = Crop {
            x: 0.7,
            y: 0.2,
            w: 0.05,
            h: 0.05,
        };
        let color = t
            .service
            .sample_neutral(&t.library, id, &recipe, region)
            .unwrap();
        assert_eq!((color.temperature, color.saturation), (12.0, 1.2));
        assert!(color.red_cyan != 0.0 || color.green_magenta != 0.0 || color.blue_yellow != 0.0);

        // What the Color stage receives, balanced by those colours: channels equal within 2%.
        let entry = t.service.ensure(&t.library, id).unwrap();
        let frame = inverted_frame(&entry.input(true), &recipe).unwrap();
        let area = pixel_area(region, &frame).unwrap();
        let gains = gtp_edit::channel_gains(&color);
        let mut sums = [0.0f64; 3];
        for y in area.y..area.y + area.h {
            for x in area.x..area.x + area.w {
                let at = (y as usize * frame.width as usize + x as usize) * 3;
                for c in 0..3 {
                    sums[c] += f64::from(frame.data[at + c] * gains[c]);
                }
            }
        }
        let top = sums.iter().cloned().fold(f64::MIN, f64::max);
        let bottom = sums.iter().cloned().fold(f64::MAX, f64::min);
        assert!(top / bottom < 1.02, "{sums:?}");
    }

    #[test]
    fn picking_a_neutral_refuses_a_black_area_bad_areas_and_unknown_frames() {
        let t = Fixture::new("neutral-bad");
        let id = t.frame(1, 400, 300);
        let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        let area = Crop {
            x: 0.4,
            y: 0.4,
            w: 0.1,
            h: 0.1,
        };
        // Levels above every density turn the whole frame black.
        recipe.invert.black = [5.0; 3];
        recipe.invert.white = [6.0; 3];
        let err = t
            .service
            .sample_neutral(&t.library, id, &recipe, area)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        let ok = Recipe::default();
        for region in [
            Crop { w: 0.0, ..area },
            Crop { x: 0.95, ..area },
            Crop {
                x: f32::NAN,
                ..area
            },
        ] {
            let err = t
                .service
                .sample_neutral(&t.library, id, &ok, region)
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{region:?}");
        }
        let err = t
            .service
            .sample_neutral(&t.library, FrameId::new(), &ok, area)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn picking_levels_refuses_bad_areas_and_unknown_frames() {
        let t = Fixture::new("levels-bad");
        let id = t.frame(1, 400, 300);
        let recipe = Recipe::default();
        let area = |x, y, w, h| Crop { x, y, w, h };
        for region in [
            area(0.5, 0.5, 0.6, 0.1),
            area(0.1, 0.1, 0.0, 0.2),
            area(f32::NAN, 0.1, 0.2, 0.2),
        ] {
            let err = t
                .service
                .sample_levels(&t.library, id, &recipe, region, LevelsPoint::Black)
                .unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{region:?}");
        }
        let err = t
            .service
            .sample_levels(
                &t.library,
                FrameId::new(),
                &recipe,
                area(0.1, 0.1, 0.2, 0.2),
                LevelsPoint::White,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn fractions_map_to_the_pixels_they_cover() {
        let image = ImageF32::zeros(100, 80, 3).unwrap();
        let area = |x, y, w, h| pixel_area(Crop { x, y, w, h }, &image).unwrap();
        assert_eq!(
            area(0.0, 0.0, 1.0, 1.0),
            Rect {
                x: 0,
                y: 0,
                w: 100,
                h: 80
            }
        );
        assert_eq!(
            area(0.5, 0.5, 0.25, 0.25),
            Rect {
                x: 50,
                y: 40,
                w: 25,
                h: 20
            }
        );
        // A region smaller than a pixel still covers one, and one at the far edge stays inside.
        assert_eq!(
            area(0.2, 0.2, 1e-6, 1e-6),
            Rect {
                x: 20,
                y: 16,
                w: 1,
                h: 1
            }
        );
        let edge = area(0.99, 0.99, 0.005, 0.005);
        assert_eq!(
            edge,
            Rect {
                x: 99,
                y: 79,
                w: 1,
                h: 1
            }
        );
        assert!(edge.x + edge.w <= 100 && edge.y + edge.h <= 80);
    }

    #[test]
    fn a_saved_recipe_reloads_the_same_and_marks_the_frame_edited() {
        let t = Fixture::new("save");
        let id = t.bare(1);
        assert!(!t.edited(id));
        assert_eq!(counters::read(&t.library).unwrap().first_convert_at, None);
        let mut recipe = Recipe::default();
        recipe.tone.exposure_ev = 0.7;
        recipe.geometry.rot90 = 1;

        let stored = save_recipe(&t.library, id, recipe.clone()).unwrap();
        assert_eq!(stored, recipe, "in range already, so unchanged");
        assert_eq!(t.stored(id), Some(recipe.clone()));
        assert!(t.edited(id));
        assert!(counters::read(&t.library)
            .unwrap()
            .first_convert_at
            .is_some());
        // The Develop view gets it back when it opens the frame again.
        let scan = t.frame(2, 400, 300);
        save_recipe(&t.library, scan, recipe.clone()).unwrap();
        assert_eq!(t.service.open(&t.library, scan).unwrap().recipe, recipe);
    }

    // --- The detail view (U-29) ---

    const WHOLE: Crop = Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };

    fn crop(x: f32, y: f32, w: f32, h: f32) -> Crop {
        Crop { x, y, w, h }
    }

    /// The header of a detail buffer: seq, then region size, region origin, full picture size.
    fn detail_header(bytes: &[u8]) -> (u64, [u32; 6]) {
        let word = |i: usize| u32::from_le_bytes(bytes[8 + i * 4..12 + i * 4].try_into().unwrap());
        (
            u64::from_le_bytes(bytes[0..8].try_into().unwrap()),
            [word(0), word(1), word(2), word(3), word(4), word(5)],
        )
    }

    fn detail_pixels_of(bytes: &[u8]) -> &[u8] {
        &bytes[DETAIL_HEADER_BYTES..]
    }

    /// The rectangle `(x, y, w, h)` of an RGBA picture `width` wide.
    fn rectangle(rgba: &[u8], width: u32, (x, y, w, h): (u32, u32, u32, u32)) -> Vec<u8> {
        (y..y + h)
            .flat_map(|row| {
                let start = (row * width + x) as usize * 4;
                rgba[start..start + w as usize * 4].iter().copied()
            })
            .collect()
    }

    #[test]
    fn a_detail_region_is_a_header_then_the_pixels_of_that_part_of_the_picture() {
        let t = Fixture::new("detail-region");
        let id = t.frame(1, 600, 400);
        let recipe = Recipe::default();
        let whole = t
            .service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        let (seq, [w, h, x, y, full_w, full_h]) = detail_header(&whole);
        assert_eq!((seq, x, y), (1, 0, 0));
        assert_eq!((w, h), (full_w, full_h));
        assert_eq!(whole.len(), DETAIL_HEADER_BYTES + (w * h * 4) as usize);
        assert!(detail_pixels_of(&whole).chunks(4).all(|px| px[3] == 255));

        // A region inside, one touching the far corner, one touching the near corner.
        for (n, (region, pixels)) in [
            (
                crop(0.25, 0.5, 0.5, 0.25),
                (full_w / 4, full_h / 2, full_w / 2, full_h / 4),
            ),
            (
                crop(0.75, 0.75, 0.25, 0.25),
                (full_w * 3 / 4, full_h * 3 / 4, full_w / 4, full_h / 4),
            ),
            (crop(0.0, 0.0, 0.5, 0.5), (0, 0, full_w / 2, full_h / 2)),
        ]
        .into_iter()
        .enumerate()
        {
            let seq = 2 + n as u64;
            let cut = t
                .service
                .render_detail(&t.library, id, &recipe, region, seq)
                .unwrap();
            let (got, header) = detail_header(&cut);
            assert_eq!(got, seq);
            assert_eq!(
                header,
                [pixels.2, pixels.3, pixels.0, pixels.1, full_w, full_h]
            );
            assert_eq!(
                detail_pixels_of(&cut),
                rectangle(detail_pixels_of(&whole), full_w, pixels)
            );
        }
        // All of them came from the one picture.
        assert_eq!(t.service.detail_renders(), 1);
    }

    #[test]
    fn a_fractional_region_is_rounded_outwards_to_whole_pixels() {
        // 0.3125 and 0.625 of 16 are 5 and 10: pixels 5 to 9.
        assert_eq!(
            detail_pixels(crop(0.3125, 0.0, 0.3125, 1.0), 16, 4).unwrap(),
            (5, 0, 5, 4)
        );
        // 2.6 rounds down to 2, 7.6 up to 8.
        assert_eq!(
            detail_pixels(crop(0.26, 0.5, 0.5, 0.26), 10, 10).unwrap(),
            (2, 5, 6, 3)
        );
        // The far edge is clamped to the picture; a hair beyond 1 (f32 sums) is accepted.
        assert_eq!(
            detail_pixels(crop(0.875, 0.875, 0.125_01, 0.125), 8, 8).unwrap(),
            (7, 7, 1, 1)
        );
        // A region thinner than a pixel still covers one.
        assert_eq!(
            detail_pixels(crop(0.51, 0.51, 0.001, 0.001), 10, 10).unwrap(),
            (5, 5, 1, 1)
        );
    }

    #[test]
    fn a_region_outside_the_picture_or_empty_or_too_big_is_refused() {
        let invalid = |region: Crop, w: u32, h: u32| {
            let err = detail_pixels(region, w, h).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{region:?}");
        };
        invalid(crop(f32::NAN, 0.0, 0.5, 0.5), 100, 100);
        invalid(crop(0.0, 0.0, f32::INFINITY, 0.5), 100, 100);
        invalid(crop(-0.1, 0.0, 0.5, 0.5), 100, 100);
        invalid(crop(0.0, 0.0, 0.0, 0.5), 100, 100);
        invalid(crop(0.0, 0.0, 0.5, -0.5), 100, 100);
        invalid(crop(0.6, 0.0, 0.5, 0.5), 100, 100);
        invalid(crop(0.0, 0.5, 0.5, 0.6), 100, 100);
        // The cap: 4096 is allowed, one more is not, on either side.
        assert!(detail_pixels(WHOLE, MAX_DETAIL_EDGE, 100).is_ok());
        invalid(WHOLE, MAX_DETAIL_EDGE + 1, 100);
        invalid(WHOLE, 100, MAX_DETAIL_EDGE + 1);
        assert!(detail_pixels(crop(0.0, 0.0, 0.5, 1.0), 2 * MAX_DETAIL_EDGE, 100).is_ok());

        // Through the service, before anything is rendered.
        let t = Fixture::new("detail-refused");
        let id = t.frame(1, 300, 200);
        let err = t
            .service
            .render_detail(
                &t.library,
                id,
                &Recipe::default(),
                crop(0.5, 0.5, 0.6, 0.2),
                1,
            )
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(t.service.detail_renders(), 0);
    }

    #[test]
    fn a_frame_without_a_scan_is_not_found_for_a_detail() {
        let t = Fixture::new("detail-missing");
        let id = t.bare(1);
        let err = t
            .service
            .render_detail(&t.library, id, &Recipe::default(), WHOLE, 1)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert_eq!(t.service.detail_bytes(), 0);
    }

    #[test]
    fn the_same_frame_and_recipe_render_once_and_a_new_recipe_or_frame_replaces_the_picture() {
        let t = Fixture::new("detail-cache");
        let one = t.frame(1, 300, 200);
        let two = t.frame(2, 300, 200);
        let recipe = Recipe::default();
        let ask = |id, recipe: &Recipe, seq| {
            t.service
                .render_detail(&t.library, id, recipe, crop(0.0, 0.0, 0.5, 0.5), seq)
                .unwrap()
        };
        assert_eq!(t.service.detail_bytes(), 0);
        ask(one, &recipe, 1);
        let bytes = t.service.detail_bytes();
        assert!(bytes >= 300 * 200 * 4, "{bytes}");
        ask(one, &recipe, 2);
        // A recipe that clamps to the same values is the same recipe.
        let mut wild = recipe.clone();
        wild.tone.exposure_ev = 1000.0;
        let mut clamped = recipe.clone();
        clamped.tone.exposure_ev = wild.clone().clamped().tone.exposure_ev;
        ask(one, &wild, 3);
        ask(one, &clamped, 4);
        assert_eq!(
            t.service.detail_renders(),
            2,
            "the wild recipe is another one"
        );

        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        let after = ask(one, &brighter, 5);
        assert_eq!(t.service.detail_renders(), 3);
        assert_eq!(t.service.detail_bytes(), bytes);
        let before = ask(one, &recipe, 6);
        assert_eq!(t.service.detail_renders(), 4);
        assert_ne!(detail_pixels_of(&after), detail_pixels_of(&before));

        ask(two, &recipe, 1);
        assert_eq!(t.service.detail_renders(), 5);
        ask(one, &recipe, 7);
        assert_eq!(t.service.detail_renders(), 6);
        assert_eq!(t.service.detail_bytes(), bytes);
    }

    #[test]
    fn a_new_film_base_or_the_dust_flag_renders_the_detail_again() {
        let t = Fixture::new("detail-context");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let ask = |seq| {
            t.service
                .render_detail(&t.library, id, &recipe, WHOLE, seq)
                .unwrap()
        };
        ask(1);
        ask(2);
        assert_eq!(t.service.detail_renders(), 1);
        roll_set_film_base(&t.library, t.roll, Some([0.8, 0.5, 0.3])).unwrap();
        ask(3);
        assert_eq!(t.service.detail_renders(), 2);
        t.service.set_dust_removal(false);
        ask(4);
        assert_eq!(t.service.detail_renders(), 3);
    }

    #[test]
    fn releasing_drops_the_detail_picture_and_is_safe_with_nothing_cached() {
        let t = Fixture::new("detail-release");
        let id = t.frame(1, 300, 200);
        t.service.release_detail();
        assert_eq!(t.service.detail_bytes(), 0);
        t.service
            .render_detail(&t.library, id, &Recipe::default(), WHOLE, 1)
            .unwrap();
        t.service.open(&t.library, id).unwrap();
        assert!(t.service.detail_bytes() > 0);
        t.service.release_detail();
        assert_eq!(t.service.detail_bytes(), 0);
        // The proxy stays, and a later request renders again (its number may be lower: the
        // sequence numbers were forgotten).
        assert_eq!(t.service.cached(), vec![id]);
        t.service
            .render_detail(&t.library, id, &Recipe::default(), WHOLE, 1)
            .unwrap();
        assert!(t.service.detail_bytes() > 0);
        assert_eq!(t.service.detail_renders(), 2);
    }

    /// Lets the view be left while the next detail render is under way.
    fn release_during_the_next_render(t: &Fixture) {
        let service = Arc::clone(&t.service);
        *t.service.during_detail_render.lock().unwrap() =
            Some(Box::new(move || service.release_detail()));
    }

    #[test]
    fn a_detail_render_that_began_before_a_release_does_not_keep_its_picture() {
        let t = Fixture::new("detail-release-flight");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        release_during_the_next_render(&t);
        let result = t.service.render_detail(&t.library, id, &recipe, WHOLE, 1);
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
        assert_eq!(t.service.detail_renders(), 1, "it was under way");
        assert_eq!(t.service.detail_bytes(), 0);
        // A request made after the release is a new one and keeps its picture.
        t.service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        assert!(t.service.detail_bytes() > 0);
    }

    #[test]
    fn the_detail_picture_is_released_after_the_idle_time_and_by_clear() {
        let t = Fixture::new("detail-idle");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let start = Instant::now();
        let ask = |at: Instant, seq| {
            t.service
                .render_detail_at(&t.library, id, &recipe, WHOLE, seq, at)
                .unwrap()
        };
        ask(start, 1);
        assert!(t.service.detail_bytes() > 0);

        // Used again just before the limit: kept, and the clock starts over.
        let almost = start + Duration::from_secs(DETAIL_IDLE_SECS - 1);
        ask(almost, 2);
        t.service
            .release_idle_detail_at(almost + Duration::from_secs(DETAIL_IDLE_SECS - 1));
        assert!(t.service.detail_bytes() > 0);
        assert_eq!(t.service.detail_renders(), 1);

        // Idle for the limit: released, and a request after that renders again.
        let later = almost + Duration::from_secs(DETAIL_IDLE_SECS);
        t.service.release_idle_detail_at(later);
        assert_eq!(t.service.detail_bytes(), 0);
        ask(later, 3);
        assert_eq!(t.service.detail_renders(), 2);
        // Released by the request itself when nothing else did.
        ask(later + Duration::from_secs(DETAIL_IDLE_SECS), 4);
        assert_eq!(t.service.detail_renders(), 3);

        t.service.clear();
        assert_eq!(t.service.detail_bytes(), 0);
    }

    #[test]
    fn an_older_detail_request_is_cancelled_and_previews_are_not_touched() {
        let t = Fixture::new("detail-seq");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let half = crop(0.0, 0.0, 0.5, 0.5);
        t.service
            .render_detail(&t.library, id, &recipe, half, 10)
            .unwrap();
        let err = t
            .service
            .render_detail(&t.library, id, &recipe, half, 9)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);

        // A preview numbered below the detail requests is rendered, and a detail request numbered
        // below a newer preview is too: the two counters are separate.
        t.service.render(&t.library, id, &recipe, 400, 3).unwrap();
        t.service
            .render_detail(&t.library, id, &recipe, half, 11)
            .unwrap();
        t.service.render(&t.library, id, &recipe, 400, 40).unwrap();
        t.service
            .render_detail(&t.library, id, &recipe, half, 12)
            .unwrap();
        // Another frame has its own numbers.
        let other = t.frame(2, 300, 200);
        t.service
            .render_detail(&t.library, other, &recipe, half, 1)
            .unwrap();
    }

    /// Runs two detail requests that queue behind a held turn, the older first, and releases the
    /// turn once both are waiting. Returns their results.
    fn queued_details(
        t: &Fixture,
        id: FrameId,
        older: &Recipe,
        newer: &Recipe,
    ) -> (Result<Vec<u8>, AppError>, Result<Vec<u8>, AppError>) {
        let half = crop(0.0, 0.0, 0.5, 0.5);
        let newest = |at: u64| {
            while t
                .service
                .detail
                .latest
                .lock()
                .unwrap()
                .get(&id)
                .is_none_or(|(n, _)| *n < at)
            {
                std::thread::yield_now();
            }
        };
        // Holding the turn stands in for a render that is running.
        let turn = t.service.full_size_turn();
        std::thread::scope(|scope| {
            let a = scope.spawn(|| t.service.render_detail(&t.library, id, older, half, 1));
            newest(1);
            let b = scope.spawn(|| t.service.render_detail(&t.library, id, newer, half, 2));
            newest(2);
            drop(turn);
            (a.join().unwrap(), b.join().unwrap())
        })
    }

    #[test]
    fn a_detail_request_that_waits_its_turn_is_dropped_when_a_newer_one_arrives() {
        let t = Fixture::new("detail-queue");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let (older, newer) = queued_details(&t, id, &recipe, &recipe);
        assert_eq!(older.unwrap_err().code, ErrorCode::Cancelled);
        assert!(newer.is_ok());
        // Two requests, one render.
        assert_eq!(t.service.detail_renders(), 1);

        let t = Fixture::new("detail-queue-recipe");
        let id = t.frame(1, 300, 200);
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        let (older, newer) = queued_details(&t, id, &recipe, &brighter);
        assert_eq!(older.unwrap_err().code, ErrorCode::Cancelled);
        assert!(newer.is_ok());
        assert_eq!(
            t.service.detail_renders(),
            1,
            "the dropped one never rendered"
        );
    }

    /// Starts a detail request while the test holds the full-size turn, as an export's frame
    /// does, calls `meanwhile` once the request is in the queue, then gives the turn up.
    fn while_an_export_works(
        t: &Fixture,
        id: FrameId,
        recipe: &Recipe,
        meanwhile: impl FnOnce(),
    ) -> Result<Vec<u8>, AppError> {
        let turn = t.service.full_size_turn();
        let asked = t.service.full_size_queue().asked();
        std::thread::scope(|scope| {
            let request = scope.spawn(|| t.service.render_detail(&t.library, id, recipe, WHOLE, 1));
            wait_until(|| t.service.full_size_queue().asked() > asked);
            meanwhile();
            drop(turn);
            request.join().unwrap()
        })
    }

    #[test]
    fn a_region_of_the_held_picture_does_not_wait_for_an_export() {
        let t = Fixture::new("turn-held");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let first = t
            .service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        let turn = t.service.full_size_turn();
        let (tx, rx) = std::sync::mpsc::channel();
        let again = std::thread::scope(|scope| {
            scope.spawn(|| {
                let cut = t
                    .service
                    .render_detail(&t.library, id, &recipe, WHOLE, 2)
                    .unwrap();
                tx.send(cut).unwrap();
            });
            // Given up after a while so that a request that waits fails the test, not hangs it.
            let cut = rx.recv_timeout(Duration::from_secs(60));
            drop(turn);
            cut
        });
        assert_eq!(
            detail_pixels_of(&again.unwrap()),
            detail_pixels_of(&first),
            "answered while the turn was held"
        );
    }

    #[test]
    fn opening_a_frame_does_not_wait_behind_a_detail_request_that_waits_for_an_export() {
        let t = Fixture::new("turn-open");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        t.service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        let turn = t.service.full_size_turn();
        let (tx, rx) = std::sync::mpsc::channel();
        let (opened, answer) = std::thread::scope(|scope| {
            let request =
                scope.spawn(|| t.service.render_detail(&t.library, id, &brighter, WHOLE, 2));
            wait_until(|| t.service.full_size_queue().asked() == 3);
            // What `develop_open` does first; it blocks on both pictures' locks.
            scope.spawn(|| {
                t.service.release_idle_detail();
                tx.send(()).unwrap();
            });
            let opened = rx.recv_timeout(Duration::from_secs(60));
            drop(turn);
            (opened, request.join().unwrap())
        });
        assert!(opened.is_ok(), "it waited for the export");
        assert!(answer.is_ok());
    }

    #[test]
    fn a_request_superseded_while_it_waits_for_an_export_is_not_rendered() {
        let t = Fixture::new("turn-superseded");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        std::thread::scope(|scope| {
            let mut newer = None;
            let older = while_an_export_works(&t, id, &recipe, || {
                newer = Some(
                    scope.spawn(|| t.service.render_detail(&t.library, id, &brighter, WHOLE, 2)),
                );
                wait_until(|| {
                    let latest = t.service.detail.latest.lock().unwrap();
                    latest.get(&id).is_some_and(|(n, _)| *n == 2)
                });
            });
            assert_eq!(older.unwrap_err().code, ErrorCode::Cancelled);
            assert!(newer.unwrap().join().unwrap().is_ok());
        });
        assert_eq!(t.service.detail_renders(), 1, "the newer one only");
        assert_eq!(t.service.detail_file_reads(), 1);
    }

    #[test]
    fn a_view_left_while_a_request_waits_for_an_export_renders_nothing() {
        let t = Fixture::new("turn-left");
        let id = t.frame(1, 300, 200);
        let recipe = Recipe::default();
        let left = while_an_export_works(&t, id, &recipe, || t.service.release_detail());
        assert_eq!(left.unwrap_err().code, ErrorCode::Cancelled);
        assert_eq!(t.service.detail_renders(), 0);
        assert_eq!(t.service.detail_file_reads(), 0);

        // With a picture held whose lock the release finds taken: it is emptied all the same.
        t.service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        let left = while_an_export_works(&t, id, &brighter, || {
            let picture = t.service.detail.picture.lock().unwrap();
            let kept = t.service.detail.kept.lock().unwrap();
            t.service.release_detail();
            drop((kept, picture));
        });
        assert_eq!(left.unwrap_err().code, ErrorCode::Cancelled);
        assert_eq!(t.service.detail_renders(), 1);
        assert_eq!(t.service.detail_bytes(), 0);
        assert_eq!(t.service.kept_bytes(), 0);
    }

    #[test]
    fn output_sharpening_and_noise_reduction_are_part_of_the_detail() {
        let t = Fixture::new("detail-stages");
        let id = t.frame_with(1, 300, 200, Pattern::Wedge);
        let plain = Recipe::default();
        let mut sharp = plain.clone();
        sharp.output.sharpen.amount = 100.0;
        let mut quiet = plain.clone();
        quiet.noise.luminance = 60.0;
        quiet.noise.color = 60.0;
        let get = |recipe: &Recipe, seq| {
            t.service
                .render_detail(&t.library, id, recipe, WHOLE, seq)
                .unwrap()
        };
        let base = get(&plain, 1);
        assert_ne!(
            detail_pixels_of(&get(&sharp, 2)),
            detail_pixels_of(&base),
            "output sharpening applies"
        );
        assert_ne!(
            detail_pixels_of(&get(&quiet, 3)),
            detail_pixels_of(&base),
            "noise reduction applies"
        );
    }

    // --- The picture kept after noise reduction (P-33, ADR 0016) ---

    /// A frame with grain, dust and an infrared plane, so each of the first five stages has
    /// something to do.
    fn kept_frame(t: &Fixture, index: u32) -> FrameId {
        t.frame_params(
            index,
            &Params {
                width: 200,
                height: 150,
                rebate: [14; 4],
                pattern: Pattern::Blobs,
                noise: 0.05,
                dust_specks: 5,
                with_ir: true,
                ..Params::default()
            },
        )
    }

    /// A recipe whose crop, noise reduction and dust removal all do something.
    fn kept_recipe() -> Recipe {
        let mut recipe = Recipe::default();
        recipe.geometry.crop = crop(0.04, 0.05, 0.9, 0.88);
        recipe.noise.luminance = 50.0;
        recipe.noise.color = 40.0;
        recipe
    }

    /// The detail view of `recipe` as a service that has kept nothing renders it: from the file.
    fn from_the_file(t: &Fixture, id: FrameId, recipe: &Recipe) -> Vec<u8> {
        let fresh = DevelopService::default();
        fresh.set_dust_removal(t.service.dust_removal());
        let bytes = fresh
            .render_detail(&t.library, id, recipe, WHOLE, 1)
            .unwrap();
        assert_eq!(fresh.detail_file_reads(), 1);
        bytes
    }

    /// Two detail answers have the same size and the same pixels (the sequence numbers may differ).
    fn assert_same_detail(got: &[u8], want: &[u8], label: &str) {
        assert_eq!(detail_header(got).1, detail_header(want).1, "{label}: size");
        // Not `assert_eq!` on the slices: a failure would print megabytes.
        assert!(
            detail_pixels_of(got) == detail_pixels_of(want),
            "{label}: pixels"
        );
    }

    #[test]
    fn an_edit_after_noise_reduction_renders_from_the_kept_picture_with_the_same_pixels() {
        let t = Fixture::new("kept-later");
        let id = kept_frame(&t, 1);
        let base = kept_recipe();
        let first = t
            .service
            .render_detail(&t.library, id, &base, WHOLE, 1)
            .unwrap();
        let (_, [_, _, _, _, width, height]) = detail_header(&first);
        assert_eq!(t.service.kept_bytes(), (width * height) as usize * 12);
        assert_eq!(t.service.detail_file_reads(), 1);

        type Edit = fn(&mut Recipe);
        let edits: [(&str, Edit); 10] = [
            ("colour", |r| {
                r.color.red_cyan = 25.0;
                r.color.green_magenta = -10.0;
                r.color.temperature = 12.0;
                r.color.tint = 6.0;
                r.color.saturation = 1.3;
                r.color.vibrance = 30.0;
            }),
            ("black and white", |r| {
                r.mono.enabled = true;
                r.mono.mix = [0.5, 0.4, 0.1];
            }),
            ("colour mixer", |r| {
                r.color.mixer.hue = [40.0; 8];
                r.color.mixer.saturation = [-50.0; 8];
                r.color.mixer.lightness = [30.0; 8];
            }),
            ("tone and curves", |r| {
                r.tone.exposure_ev = 0.4;
                r.tone.contrast = 30.0;
                r.tone.highlights = -20.0;
                r.tone.shadows = 25.0;
                r.tone.whites = 10.0;
                r.tone.blacks = -10.0;
                r.tone.dehaze = 10.0;
                r.tone.curve.master = vec![[0.0, 0.0], [0.3, 0.2], [1.0, 1.0]];
                r.tone.curve.b = vec![[0.0, 0.0], [0.5, 0.6], [1.0, 1.0]];
            }),
            ("vignette", |r| {
                r.tone.vignette.amount = -60.0;
                r.tone.vignette.midpoint = 30.0;
            }),
            ("split toning", |r| {
                r.color.split_tone.highlight_strength = 50.0;
                r.color.split_tone.shadow_strength = 60.0;
                r.color.split_tone.balance = 20.0;
            }),
            ("straighten", |r| r.geometry.angle_deg = 2.0),
            ("quarter turn", |r| r.geometry.rot90 = 1),
            ("flips", |r| {
                r.geometry.flip_h = true;
                r.geometry.flip_v = true;
            }),
            ("output sharpening", |r| {
                r.output.sharpen.amount = 80.0;
                r.output.sharpen.radius_px = 1.5;
            }),
        ];
        for (n, (label, edit)) in edits.iter().enumerate() {
            let mut recipe = base.clone();
            edit(&mut recipe);
            let got = t
                .service
                .render_detail(&t.library, id, &recipe, WHOLE, 2 + n as u64)
                .unwrap();
            assert_eq!(
                t.service.detail_file_reads(),
                1,
                "{label}: the scan was read"
            );
            assert_same_detail(&got, &from_the_file(&t, id, &recipe), label);
            assert!(
                detail_pixels_of(&got) != detail_pixels_of(&first),
                "{label} changes the picture"
            );
            // The kept picture is the same one as before, not a new one.
            assert_eq!(t.service.kept_bytes(), (width * height) as usize * 12);
        }
        // Back to the first recipe: still from the kept picture, and the same as the first answer.
        let again = t
            .service
            .render_detail(&t.library, id, &base, WHOLE, 100)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), 1);
        assert_same_detail(&again, &first, "the first recipe again");
        assert_eq!(t.service.detail_renders(), 2 + edits.len());
    }

    #[test]
    fn changing_only_the_daylight_correction_renders_afresh() {
        let t = Fixture::new("kept-daylight");
        let id = kept_frame(&t, 1);
        let base = kept_recipe();
        let first = t
            .service
            .render_detail(&t.library, id, &base, WHOLE, 1)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), 1);

        let mut corrected = base.clone();
        corrected.invert.daylight = 100.0;
        let got = t
            .service
            .render_detail(&t.library, id, &corrected, WHOLE, 2)
            .unwrap();
        assert_eq!(
            t.service.detail_file_reads(),
            2,
            "the kept picture was used"
        );
        assert!(detail_pixels_of(&got) != detail_pixels_of(&first));
        assert_same_detail(&got, &from_the_file(&t, id, &corrected), "corrected");
    }

    #[test]
    fn a_combined_frame_renders_from_the_kept_picture_and_ignores_colour_edits() {
        let t = Fixture::new("kept-combined");
        let id = kept_frame(&t, 1);
        let mut base = kept_recipe();
        base.invert = Invert {
            black: [0.3; 3],
            white: [2.0; 3],
            combine: Some([0.2, 0.5, 0.3]),
            daylight: 0.0,
        };
        let first = t
            .service
            .render_detail(&t.library, id, &base, WHOLE, 1)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), 1);

        // The colour stage and the mixer are skipped, so a colour edit gives the same picture,
        // from the kept one, and the same as a render from the file.
        let mut colour = base.clone();
        colour.color.temperature = 40.0;
        colour.color.saturation = 1.8;
        colour.color.red_cyan = 30.0;
        colour.color.mixer.hue = [40.0; 8];
        colour.mono.enabled = false;
        let got = t
            .service
            .render_detail(&t.library, id, &colour, WHOLE, 2)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), 1, "the scan was read again");
        assert_same_detail(&got, &first, "colour edit");
        assert_same_detail(
            &got,
            &from_the_file(&t, id, &colour),
            "colour edit, from file",
        );

        // A tone edit changes it, still from the kept picture.
        let mut tone = base.clone();
        tone.tone.exposure_ev = 0.6;
        let got = t
            .service
            .render_detail(&t.library, id, &tone, WHOLE, 3)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), 1, "the scan was read again");
        assert!(detail_pixels_of(&got) != detail_pixels_of(&first));
        assert_same_detail(&got, &from_the_file(&t, id, &tone), "tone edit");

        // The inversion is part of the key: the per-channel one makes the picture afresh.
        let mut per_channel = base.clone();
        per_channel.invert.combine = None;
        let reads = t.service.detail_file_reads();
        let got = t
            .service
            .render_detail(&t.library, id, &per_channel, WHOLE, 4)
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), reads + 1);
        assert!(detail_pixels_of(&got) != detail_pixels_of(&first));
        assert_same_detail(&got, &from_the_file(&t, id, &per_channel), "per channel");
    }

    #[test]
    fn a_wild_recipe_is_clamped_before_its_key_is_made() {
        let t = Fixture::new("kept-clamp");
        let id = kept_frame(&t, 1);
        let mut wild = kept_recipe();
        wild.noise.luminance = 5000.0;
        let mut clamped = kept_recipe();
        clamped.noise.luminance = wild.clone().clamped().noise.luminance;
        let get = |recipe: &Recipe, seq| {
            t.service
                .render_detail(&t.library, id, recipe, WHOLE, seq)
                .unwrap()
        };
        get(&wild, 1);
        let mut brighter = clamped.clone();
        brighter.tone.exposure_ev = 0.3;
        get(&brighter, 2);
        assert_eq!(t.service.detail_file_reads(), 1);
    }

    #[test]
    fn each_part_of_the_key_changed_on_its_own_renders_the_scan_afresh() {
        use std::cell::Cell;

        use gtp_core::testing::synthetic;
        use gtp_io::{from_f32_linear, write_tiff16, Compression};

        use crate::library_fs::originals_rel;

        let t = Fixture::new("kept-key");
        let id = kept_frame(&t, 1);
        let other = kept_frame(&t, 2);
        let seq = Cell::new(0u64);
        // Asks for `recipe` and says whether the scan was decoded for it.
        let read = |id: FrameId, recipe: &Recipe| {
            let before = t.service.detail_file_reads();
            seq.set(seq.get() + 1);
            t.service
                .render_detail(&t.library, id, recipe, WHOLE, seq.get())
                .unwrap();
            t.service.detail_file_reads() > before
        };
        // After a change: the next request decodes, and one for a later stage then does not.
        let changes = |label: &str, id: FrameId, recipe: &Recipe| {
            assert!(read(id, recipe), "{label}: the scan is read afresh");
            let mut later = recipe.clone();
            later.tone.exposure_ev += 0.25;
            assert!(!read(id, &later), "{label}: and then kept again");
        };

        let mut recipe = kept_recipe();
        changes("first request", id, &recipe);

        recipe.dust.threshold = 0.3;
        changes("dust: threshold", id, &recipe);
        recipe.dust.grow_px = 5;
        changes("dust: growth", id, &recipe);
        recipe.dust.enabled = false;
        changes("dust: switched off", id, &recipe);
        recipe.geometry.crop = crop(0.1, 0.1, 0.7, 0.7);
        changes("crop", id, &recipe);
        recipe.base.rgb = [0.9, 0.7, 0.5];
        changes("base: colour", id, &recipe);
        recipe.base.source = gtp_core::recipe::BaseSource::Manual;
        changes("base: source", id, &recipe);
        recipe.invert.white = [1.8, 1.9, 2.0];
        changes("invert: white", id, &recipe);
        recipe.invert.black = [0.2, 0.2, 0.2];
        changes("invert: black", id, &recipe);
        recipe.noise.luminance = 80.0;
        changes("noise: luminance", id, &recipe);
        recipe.noise.color = 10.0;
        changes("noise: colour", id, &recipe);

        // The frame: another one, and then the first again (the kept picture is the other's).
        changes("another frame", other, &recipe);
        changes("the first frame again", id, &recipe);

        // The roll's film base and the dust removal flag.
        roll_set_film_base(&t.library, t.roll, Some([0.8, 0.5, 0.3])).unwrap();
        changes("film base", id, &recipe);
        t.service.set_dust_removal(false);
        changes("dust removal flag off", id, &recipe);
        t.service.set_dust_removal(true);
        changes("dust removal flag on", id, &recipe);

        // The roll's flat field: set, changed, cleared.
        let flat = |light: f32| FlatField {
            grid_w: 2,
            grid_h: 2,
            frame_w: 200,
            frame_h: 150,
            light: vec![light; 12],
            sources: Vec::new(),
            exposure: gtp_core::ExposureInfo::default(),
            files: Vec::new(),
            created_at: None,
        };
        t.library
            .write(|c| c.set_flat_field(t.roll, &flat(1.0)))
            .unwrap();
        changes("flat field set", id, &recipe);
        t.library
            .write(|c| c.set_flat_field(t.roll, &flat(0.9)))
            .unwrap();
        changes("flat field changed", id, &recipe);
        crate::services::flat_field::flat_field_clear(&t.library, t.roll).unwrap();
        changes("flat field cleared", id, &recipe);

        // The scan file replaced in place under the same record: with the same length (only the
        // time of its last change differs), and with another length.
        let path = t
            .library
            .resolve(&originals_rel(t.roll, id).join("scan.tif"))
            .unwrap();
        let replace = |width: u32, stamp: u64| {
            let params = Params {
                width,
                height: 150,
                rebate: [14; 4],
                pattern: Pattern::Blobs,
                noise: 0.05,
                ..Params::default()
            };
            let scan = synthetic::negative(99, &params).unwrap();
            write_tiff16(&path, &from_f32_linear(&scan.image), Compression::None).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + stamp))
                .unwrap();
        };
        replace(200, 1);
        changes("scan file: same length, new content", id, &recipe);
        replace(200, 2);
        changes("scan file: only its time changed", id, &recipe);
        replace(210, 2);
        changes("scan file: another length", id, &recipe);
    }

    #[test]
    fn the_kept_picture_is_released_when_idle_by_release_detail_and_for_another_frame() {
        let t = Fixture::new("kept-release");
        let id = kept_frame(&t, 1);
        let other = kept_frame(&t, 2);
        let recipe = kept_recipe();
        let start = Instant::now();
        let ask = |id: FrameId, at: Instant, seq| {
            t.service
                .render_detail_at(&t.library, id, &recipe, WHOLE, seq, at)
                .unwrap()
        };
        let one_picture = {
            let bytes = ask(id, start, 1);
            let (_, [_, _, _, _, w, h]) = detail_header(&bytes);
            (w * h) as usize * 12
        };
        assert_eq!(t.service.kept_bytes(), one_picture);

        // Idle: used again just before the limit it stays, and the clock starts over.
        let almost = start + Duration::from_secs(DETAIL_IDLE_SECS - 1);
        ask(id, almost, 2);
        t.service
            .release_idle_detail_at(almost + Duration::from_secs(DETAIL_IDLE_SECS - 1));
        assert_eq!(t.service.kept_bytes(), one_picture);
        assert!(t.service.detail_bytes() > 0);
        let later = almost + Duration::from_secs(DETAIL_IDLE_SECS);
        t.service.release_idle_detail_at(later);
        assert_eq!(t.service.kept_bytes(), 0, "idle for the limit");
        assert_eq!(t.service.detail_bytes(), 0);
        // A request that finds both idle releases them itself, and makes them again.
        ask(id, later, 3);
        assert_eq!(t.service.kept_bytes(), one_picture);
        let reads = t.service.detail_file_reads();
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        t.service
            .render_detail_at(
                &t.library,
                id,
                &brighter,
                WHOLE,
                4,
                later + Duration::from_secs(DETAIL_IDLE_SECS),
            )
            .unwrap();
        assert_eq!(t.service.detail_file_reads(), reads + 1);

        // Another frame replaces it, and there are never two.
        ask(other, later, 1);
        assert_eq!(t.service.kept_bytes(), one_picture);
        let reads = t.service.detail_file_reads();
        ask(id, later, 5);
        assert_eq!(t.service.detail_file_reads(), reads + 1);
        assert_eq!(t.service.kept_bytes(), one_picture);

        // A request for a frame that cannot be rendered still releases the kept picture.
        let bare = t.bare(3);
        let err = t
            .service
            .render_detail(&t.library, bare, &recipe, WHOLE, 1)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        assert_eq!(t.service.kept_bytes(), 0);

        // The view is left.
        ask(id, later, 6);
        assert_eq!(t.service.kept_bytes(), one_picture);
        t.service.release_detail();
        assert_eq!(t.service.kept_bytes(), 0);
        assert_eq!(t.service.detail_bytes(), 0);
        // And another library is opened.
        ask(id, later, 1);
        assert_eq!(t.service.kept_bytes(), one_picture);
        t.service.clear();
        assert_eq!(t.service.kept_bytes(), 0);
    }

    #[test]
    fn a_render_that_began_before_a_release_does_not_keep_its_picture_after_noise_reduction() {
        let t = Fixture::new("kept-release-flight");
        let id = kept_frame(&t, 1);
        let recipe = kept_recipe();
        let in_flight = |recipe: &Recipe| {
            let renders = t.service.detail_renders();
            release_during_the_next_render(&t);
            let result = t.service.render_detail(&t.library, id, recipe, WHOLE, 1);
            assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
            assert_eq!(t.service.detail_renders(), renders + 1, "it was under way");
            assert_eq!(t.service.kept_bytes(), 0);
            assert_eq!(t.service.detail_bytes(), 0);
        };
        // Nothing kept before: the render makes it and discards it.
        in_flight(&recipe);
        // Something kept before, and the render would have used it.
        t.service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        assert!(t.service.kept_bytes() > 0);
        let mut brighter = recipe.clone();
        brighter.tone.exposure_ev = 0.5;
        in_flight(&brighter);
        // A request made after the release is a new one and keeps both.
        t.service
            .render_detail(&t.library, id, &recipe, WHOLE, 1)
            .unwrap();
        assert!(t.service.kept_bytes() > 0 && t.service.detail_bytes() > 0);
    }

    #[test]
    fn when_a_copy_cannot_be_allocated_nothing_is_kept_and_the_render_is_as_before() {
        let t = Fixture::new("kept-no-memory");
        let id = kept_frame(&t, 1);
        let base = kept_recipe();
        let mut brighter = base.clone();
        brighter.tone.exposure_ev = 0.5;
        let mut sharper = base.clone();
        sharper.output.sharpen.amount = 70.0;
        let get = |recipe: &Recipe, seq| {
            t.service
                .render_detail(&t.library, id, recipe, WHOLE, seq)
                .unwrap()
        };

        // No copy at the first render: it succeeds, keeps nothing, and every edit reads the file.
        t.service.detail.fail_copies.store(true, Ordering::SeqCst);
        let first = get(&base, 1);
        assert_eq!(t.service.kept_bytes(), 0);
        let second = get(&brighter, 2);
        assert_eq!(t.service.detail_file_reads(), 2);
        assert_eq!(t.service.kept_bytes(), 0);
        t.service.detail.fail_copies.store(false, Ordering::SeqCst);
        assert_same_detail(&first, &from_the_file(&t, id, &base), "no copy: first");
        assert_same_detail(&second, &from_the_file(&t, id, &brighter), "no copy: edit");

        // Something is kept, and then the copy that a later edit starts from fails: the render
        // goes on from the file, the kept picture is dropped, and the pixels are the same.
        get(&base, 3);
        assert!(t.service.kept_bytes() > 0);
        t.service.detail.fail_copies.store(true, Ordering::SeqCst);
        let reads = t.service.detail_file_reads();
        let edited = get(&sharper, 4);
        assert_eq!(t.service.detail_file_reads(), reads + 1);
        assert_eq!(t.service.kept_bytes(), 0);
        t.service.detail.fail_copies.store(false, Ordering::SeqCst);
        assert_same_detail(&edited, &from_the_file(&t, id, &sharper), "no copy: reuse");
        // With memory again, it is kept again.
        get(&brighter, 5);
        assert!(t.service.kept_bytes() > 0);
    }

    #[test]
    fn a_copy_of_nothing_much_is_a_copy() {
        let image = ImageF32::new(2, 1, 3, vec![0.5, 0.25, 1.0, 2.0, 0.0, 4.0]).unwrap();
        assert_eq!(try_copy(&image), Some(image));
    }

    /// Times the detail view of a 6000 x 4000 frame with every tool on when the picture after noise
    /// reduction is kept: the first render of the frame (decode, every stage), then a render after
    /// an edit to the colour and one after an edit to the tone (and the vignette), on rayon pools
    /// of 6 and 12 threads (median of 5 runs, after one that is not counted), each from the
    /// service's own `render_detail` with a small region. Run with
    /// `cargo test --release -p gtp-app time_a_detail_render_from_the_kept_picture -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing run, not a check"]
    fn time_a_detail_render_from_the_kept_picture() {
        use gtp_core::{FrameFlag, SourceRole};
        use gtp_io::{from_f32_linear, write_tiff16, Compression};

        use crate::library_fs::originals_rel;

        const RUNS: usize = 5;
        let (width, height) = (6000u32, 4000u32);
        let mut data = Vec::with_capacity((width * height * 3) as usize);
        for y in 0..height {
            for x in 0..width {
                let (fx, fy) = (x as f32 / width as f32, y as f32 / height as f32);
                let px = y * width + x;
                let n = |k: u32| {
                    ((px.wrapping_add(k).wrapping_mul(2_654_435_761) >> 16) & 0xff) as f32 / 3000.0
                };
                data.extend_from_slice(&[
                    0.08 + 0.55 * fx + n(0),
                    0.1 + 0.5 * fy * (1.0 - 0.5 * fx) + n(1),
                    0.06 + 0.45 * (1.0 - fx) * (0.4 + 0.6 * fy) + n(2),
                ]);
            }
        }
        let scan = ImageF32::new(width, height, 3, data).unwrap();
        let mut plane: Vec<f32> = (0..width * height)
            .map(|i| 0.9 + (i.wrapping_mul(2_246_822_519) >> 28) as f32 / 1000.0)
            .collect();
        for k in 0..300u32 {
            let cx = k.wrapping_mul(2_654_435_761) % (width - 8);
            let cy = k.wrapping_mul(40_503).wrapping_add(7919) % (height - 8);
            for dy in 0..5 {
                for dx in 0..5 {
                    plane[((cy + dy) * width + cx + dx) as usize] = 0.3;
                }
            }
        }
        let ir = ImageF32::new(width, height, 1, plane).unwrap();

        // One frame of a library, the files compressed as the import writes them.
        let t = Fixture::new("p33-timing");
        let id = FrameId::new();
        let rel = originals_rel(t.roll, id).join("scan.tif");
        let ir_rel = originals_rel(t.roll, id).join("ir.tif");
        let path = t.library.resolve(&rel).unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let compression = Compression::DeflatePredictor;
        write_tiff16(&path, &from_f32_linear(&scan), compression).unwrap();
        write_tiff16(
            &t.library.resolve(&ir_rel).unwrap(),
            &from_f32_linear(&ir),
            compression,
        )
        .unwrap();
        drop((scan, ir));
        t.library
            .write(|c| {
                c.insert_frame(&Frame {
                    id,
                    roll_id: t.roll,
                    index_in_roll: 1,
                    kind: FrameKind::ScanRgbIr,
                    width,
                    height,
                    has_ir: true,
                    note: String::new(),
                    flag: FrameFlag::None,
                    created_at: String::new(),
                    edited_at: None,
                })?;
                for (role, rel) in [(SourceRole::Rgb, &rel), (SourceRole::Ir, &ir_rel)] {
                    c.insert_source(&SourceFile {
                        frame_id: id,
                        role,
                        rel_path: rel.to_string_lossy().replace('\\', "/"),
                        sha256: String::new(),
                        bytes: 0,
                    })?;
                }
                Ok(())
            })
            .unwrap();

        // Every tool on.
        let mut base = Recipe::default();
        base.noise.luminance = 50.0;
        base.noise.color = 50.0;
        base.color.red_cyan = 10.0;
        base.color.green_magenta = -8.0;
        base.color.blue_yellow = 12.0;
        base.color.temperature = 15.0;
        base.color.tint = -10.0;
        base.color.saturation = 1.2;
        base.color.vibrance = 25.0;
        for band in 0..8 {
            base.color.mixer.hue[band] = 5.0 + band as f32;
            base.color.mixer.saturation[band] = 10.0 - band as f32;
            base.color.mixer.lightness[band] = -4.0 + band as f32;
        }
        base.tone.exposure_ev = 0.3;
        base.tone.contrast = 20.0;
        base.tone.highlights = -15.0;
        base.tone.shadows = 20.0;
        base.tone.whites = 5.0;
        base.tone.blacks = -5.0;
        base.tone.dehaze = 10.0;
        base.tone.curve.master = vec![[0.0, 0.0], [0.25, 0.2], [0.75, 0.8], [1.0, 1.0]];
        base.tone.curve.r = vec![[0.0, 0.0], [0.5, 0.55], [1.0, 1.0]];
        base.color.split_tone.shadow_hue = 220.0;
        base.color.split_tone.shadow_strength = 20.0;
        base.color.split_tone.highlight_hue = 40.0;
        base.color.split_tone.highlight_strength = 15.0;
        base.geometry.angle_deg = 0.5;
        base.tone.vignette.amount = -30.0;
        base.output.sharpen.amount = 60.0;
        let mut colour = base.clone();
        colour.color.temperature = 25.0;
        colour.color.vibrance = 40.0;
        let mut tone = base.clone();
        tone.tone.exposure_ev = 0.5;
        tone.tone.contrast = 30.0;
        tone.tone.vignette.amount = -45.0;

        let median = |mut v: Vec<f64>| {
            v.sort_by(f64::total_cmp);
            v[v.len() / 2]
        };
        let region = crop(0.45, 0.45, 0.1, 0.1);
        eprintln!("--- {width}x{height}, every tool on, median of {RUNS} runs, ms ---");
        eprintln!(
            "{:<8} {:>13} {:>13} {:>13} {:>10} {:>16} {:>16}",
            "threads",
            "first",
            "colour edit",
            "tone edit",
            "kept (MB)",
            "first, no copy",
            "edit, no copy"
        );
        for threads in [6usize, 12] {
            let pool = rayon::ThreadPoolBuilder::new()
                .num_threads(threads)
                .build()
                .unwrap();
            let (mut firsts, mut colours, mut tones) = (Vec::new(), Vec::new(), Vec::new());
            let (mut plain_firsts, mut plain_edits) = (Vec::new(), Vec::new());
            let mut kept_mb = 0;
            pool.install(|| {
                for run in 0..=RUNS {
                    t.service.release_detail();
                    let time = |recipe: &Recipe, seq: u64| {
                        let started = Instant::now();
                        t.service
                            .render_detail(&t.library, id, recipe, region, seq)
                            .unwrap();
                        started.elapsed().as_secs_f64() * 1000.0
                    };
                    let first = time(&base, 1);
                    kept_mb = t.service.kept_bytes() / 1_000_000;
                    let after_colour = time(&colour, 2);
                    let after_tone = time(&tone, 3);
                    // The same without a kept picture (a copy that fails keeps nothing): the render
                    // as it was before the picture was kept.
                    t.service.release_detail();
                    t.service.detail.fail_copies.store(true, Ordering::SeqCst);
                    let plain_first = time(&base, 1);
                    let plain_edit = time(&colour, 2);
                    t.service.detail.fail_copies.store(false, Ordering::SeqCst);
                    if run > 0 {
                        firsts.push(first);
                        colours.push(after_colour);
                        tones.push(after_tone);
                        plain_firsts.push(plain_first);
                        plain_edits.push(plain_edit);
                    }
                }
            });
            eprintln!(
                "{threads:<8} {:>13.0} {:>13.0} {:>13.0} {kept_mb:>10} {:>16.0} {:>16.0}",
                median(firsts),
                median(colours),
                median(tones),
                median(plain_firsts),
                median(plain_edits)
            );
        }
        eprintln!(
            "file reads in all: {} for {} renders",
            t.service.detail_file_reads(),
            t.service.detail_renders()
        );
    }

    /// Times the detail render of a 24 megapixel frame with every tool on, and a region cut from
    /// the picture afterwards; run with
    /// `cargo test -p gtp-app --release -- --ignored --nocapture time_a_detail_render`.
    /// The synthetic generator stops at 4096 px a side, so the picture is built in memory and goes
    /// through the shared full-size render (`export::render_full`), then the same conversion and cut
    /// the service makes; only the decode of the scan is left out. The budget is 3 s
    /// (docs/specification.md section 11).
    #[test]
    #[ignore = "timing run, not a check"]
    fn time_a_detail_render() {
        let (width, height) = (6000u32, 4000u32);
        let data: Vec<f32> = (0..width * height * 3)
            .map(|i| {
                let px = i / 3;
                let (x, y) = (px % width, px / width);
                let noise = ((px.wrapping_mul(2_654_435_761) >> 16) & 0xff) as f32 / 4000.0;
                0.05 + 0.6 * (x as f32 / width as f32) * (0.5 + 0.5 * (y as f32 / height as f32))
                    + noise
            })
            .collect();
        let scan = ImageF32::new(width, height, 3, data).unwrap();
        let mut recipe = Recipe::default();
        recipe.noise.luminance = 50.0;
        recipe.noise.color = 50.0;
        recipe.color.mixer.hue[0] = 10.0;
        recipe.color.mixer.saturation[2] = 20.0;
        recipe.color.mixer.lightness[5] = -10.0;
        recipe.color.split_tone.shadow_hue = 220.0;
        recipe.color.split_tone.shadow_strength = 20.0;
        recipe.color.split_tone.highlight_hue = 40.0;
        recipe.color.split_tone.highlight_strength = 15.0;
        recipe.tone.vignette.amount = -30.0;
        recipe.geometry.angle_deg = 0.5;
        recipe.output.sharpen.amount = 60.0;
        let input = PipelineInput {
            rgb: Arc::new(scan),
            ir: None,
            film_base: None,
            film_base_trusted: false,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        };
        let start = Instant::now();
        let image = render_full(input, &recipe, None).unwrap();
        let rendered = start.elapsed();
        let rgba = to_rgba8_srgb(&image).unwrap();
        let converted = start.elapsed();
        eprintln!(
            "detail {}x{}: render and sharpen {rendered:?}, with conversion to RGBA8 {converted:?}, {} MB held",
            image.width,
            image.height,
            rgba.len() / 1_000_000
        );
        let picture = DetailPicture {
            frame_id: FrameId::new(),
            recipe: recipe.clone(),
            context: DetailContext {
                film_base: None,
                film_type: FilmType::ColorNegative,
                dust_removal: true,
            },
            width: image.width,
            height: image.height,
            rgba,
            used: Instant::now(),
        };
        let start = Instant::now();
        let runs = 20;
        for _ in 0..runs {
            let cut = picture.cut(1, (1000, 1000, 2400, 1600));
            assert!(!cut.is_empty());
        }
        eprintln!(
            "a 2400x1600 region cut from the picture: {:?}",
            start.elapsed() / runs
        );
        eprintln!(
            "cores: {}",
            std::thread::available_parallelism().map_or(0, std::num::NonZero::get)
        );
    }

    #[test]
    fn a_recipe_is_clamped_before_it_is_stored() {
        let t = Fixture::new("save-clamp");
        let id = t.bare(1);
        let mut wild = Recipe::default();
        wild.tone.exposure_ev = 1000.0;
        wild.color.saturation = -4.0;
        wild.geometry.crop.w = 7.0;

        let stored = save_recipe(&t.library, id, wild.clone()).unwrap();
        assert_eq!(stored, wild.clamped());
        assert_ne!(stored.tone.exposure_ev, 1000.0);
        assert_eq!(t.stored(id), Some(stored));
    }

    #[test]
    fn a_recipe_that_could_not_be_rendered_is_refused_and_nothing_is_stored() {
        let t = Fixture::new("save-bad");
        let id = t.bare(1);
        let mut one_point = Recipe::default();
        one_point.tone.curve.r = vec![[0.5, 0.5]];
        let err = save_recipe(&t.library, id, one_point).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(t.stored(id), None);
        assert!(!t.edited(id));

        // No curve at all means "no change", and is fine.
        let mut none = Recipe::default();
        none.tone.curve.master = Vec::new();
        save_recipe(&t.library, id, none).unwrap();

        let err = save_recipe(&t.library, FrameId::new(), Recipe::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    /// The source for the copy tests: tone and geometry edited, colour left alone.
    fn source_recipe() -> Recipe {
        let mut r = Recipe::default();
        r.tone.exposure_ev = 0.8;
        r.geometry.angle_deg = 2.0;
        r.output.space = gtp_core::recipe::OutputSpace::Prophoto;
        r
    }

    #[test]
    fn applying_copies_only_the_chosen_groups_and_keeps_the_rest_of_each_target() {
        let t = Fixture::new("apply");
        let (source, edited, fresh) = (t.bare(1), t.bare(2), t.bare(3));
        save_recipe(&t.library, source, source_recipe()).unwrap();
        let mut own = Recipe::default();
        own.color.temperature = 15.0;
        own.geometry.angle_deg = -1.0;
        save_recipe(&t.library, edited, own.clone()).unwrap();
        assert!(!t.edited(fresh));

        apply_recipe_to(
            &t.library,
            &[edited, fresh],
            source,
            &[RecipeField::Tone, RecipeField::Output],
        )
        .unwrap();

        let want = |base: &Recipe| {
            let mut r = base.clone();
            r.tone = source_recipe().tone;
            r.output = source_recipe().output;
            r
        };
        // The target's own colour and geometry stay; a never-edited target starts from the default.
        assert_eq!(t.stored(edited), Some(want(&own)));
        assert_eq!(t.stored(fresh), Some(want(&Recipe::default())));
        assert_eq!(t.stored(edited).unwrap().geometry.angle_deg, -1.0);
        assert!(t.edited(edited) && t.edited(fresh), "targets are stamped");
        assert_eq!(
            t.stored(source),
            Some(source_recipe()),
            "the source is untouched"
        );
    }

    #[test]
    fn colour_and_split_toning_are_applied_independently() {
        let t = Fixture::new("apply-split-tone");
        let (source, target) = (t.bare(1), t.bare(2));
        let mut src = Recipe::default();
        src.color.temperature = 20.0;
        src.color.split_tone.highlight_strength = 60.0;
        src.color.split_tone.shadow_hue = 200.0;
        save_recipe(&t.library, source, src.clone()).unwrap();
        let mut own = Recipe::default();
        own.color.tint = -7.0;
        own.color.split_tone.balance = 25.0;
        save_recipe(&t.library, target, own.clone()).unwrap();

        // Split toning alone leaves the colour as it was.
        apply_recipe_to(&t.library, &[target], source, &[RecipeField::SplitTone]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.color.split_tone, src.color.split_tone);
        assert_eq!(after.color.tint, -7.0);
        assert_eq!(after.color.temperature, 0.0);

        // Colour alone leaves the split toning as it was.
        save_recipe(&t.library, target, own.clone()).unwrap();
        apply_recipe_to(&t.library, &[target], source, &[RecipeField::Color]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.color.temperature, 20.0);
        assert_eq!(after.color.tint, 0.0);
        assert_eq!(after.color.split_tone, own.color.split_tone);
    }

    #[test]
    fn colour_and_the_colour_mixer_are_applied_independently() {
        let t = Fixture::new("apply-mixer");
        let (source, target) = (t.bare(1), t.bare(2));
        let mut src = Recipe::default();
        src.color.temperature = 20.0;
        src.color.mixer.hue[3] = 40.0;
        src.color.mixer.saturation[0] = -25.0;
        save_recipe(&t.library, source, src.clone()).unwrap();
        let mut own = Recipe::default();
        own.color.tint = -7.0;
        own.color.mixer.lightness[6] = 12.0;
        save_recipe(&t.library, target, own.clone()).unwrap();

        // The mixer alone leaves the colour as it was.
        apply_recipe_to(&t.library, &[target], source, &[RecipeField::Mixer]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.color.mixer, src.color.mixer);
        assert_eq!(after.color.tint, -7.0);
        assert_eq!(after.color.temperature, 0.0);

        // Colour alone leaves the mixer as it was.
        save_recipe(&t.library, target, own.clone()).unwrap();
        apply_recipe_to(&t.library, &[target], source, &[RecipeField::Color]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.color.temperature, 20.0);
        assert_eq!(after.color.tint, 0.0);
        assert_eq!(after.color.mixer, own.color.mixer);
    }

    #[test]
    fn the_daylight_correction_is_copied_with_the_levels_from_a_frame_or_a_preset() {
        let t = Fixture::new("apply-daylight");
        let source = t.bare(1);
        let copy = t.bare(2);
        let preset = t.bare(3);
        let mut on = Recipe::default();
        on.invert.daylight = 100.0;
        t.library.write(|c| c.save_recipe(source, &on)).unwrap();
        let daylight = |frame| t.stored(frame).unwrap().invert.daylight;

        apply_recipe_to(&t.library, &[copy], source, &[RecipeField::Invert]).unwrap();
        apply_recipe_values_to(&t.library, &[preset], &on, &[RecipeField::Invert]).unwrap();
        assert_eq!((daylight(copy), daylight(preset)), (100.0, 100.0));

        // Another group leaves it alone.
        let off = Recipe::default();
        apply_recipe_values_to(&t.library, &[preset], &off, &[RecipeField::Tone]).unwrap();
        assert_eq!(daylight(preset), 100.0);

        // A source without it turns it off.
        t.library.write(|c| c.save_recipe(source, &off)).unwrap();
        apply_recipe_to(&t.library, &[copy], source, &[RecipeField::Invert]).unwrap();
        apply_recipe_values_to(&t.library, &[preset], &off, &[RecipeField::Invert]).unwrap();
        assert_eq!((daylight(copy), daylight(preset)), (0.0, 0.0));
    }

    #[test]
    fn noise_reduction_is_applied_on_its_own() {
        let t = Fixture::new("apply-noise");
        let (source, target) = (t.bare(1), t.bare(2));
        let mut src = Recipe::default();
        src.noise.luminance = 40.0;
        src.noise.color = 70.0;
        src.tone.exposure_ev = 0.5;
        save_recipe(&t.library, source, src.clone()).unwrap();
        let mut own = Recipe::default();
        own.output.sharpen.amount = 30.0;
        save_recipe(&t.library, target, own.clone()).unwrap();

        // The noise part alone leaves the rest as it was.
        apply_recipe_to(&t.library, &[target], source, &[RecipeField::Noise]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.noise, src.noise);
        assert_eq!(after.tone, own.tone);
        assert_eq!(after.output, own.output);

        // Other parts alone leave the target's noise reduction as it was.
        save_recipe(&t.library, target, own.clone()).unwrap();
        apply_recipe_to(
            &t.library,
            &[target],
            source,
            &[RecipeField::Tone, RecipeField::Output],
        )
        .unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.tone, src.tone);
        assert_eq!(after.noise, own.noise);
    }

    #[test]
    fn a_never_edited_source_counts_as_the_default_recipe() {
        let t = Fixture::new("apply-default");
        let (source, target) = (t.bare(1), t.bare(2));
        save_recipe(&t.library, target, source_recipe()).unwrap();

        apply_recipe_to(&t.library, &[target], source, &[RecipeField::Tone]).unwrap();
        let after = t.stored(target).unwrap();
        assert_eq!(after.tone, Recipe::default().tone, "reset to the default");
        assert_eq!(after.geometry.angle_deg, 2.0);
        assert_eq!(t.stored(source), None, "a source never edited stays so");
        assert!(!t.edited(source));
    }

    #[test]
    fn the_source_and_repeated_frames_in_the_list_are_harmless() {
        let t = Fixture::new("apply-dupes");
        let (source, target) = (t.bare(1), t.bare(2));
        save_recipe(&t.library, source, source_recipe()).unwrap();
        apply_recipe_to(
            &t.library,
            &[source, target, target],
            source,
            &[RecipeField::Geometry],
        )
        .unwrap();
        assert_eq!(t.stored(target).unwrap().geometry.angle_deg, 2.0);

        // Only the source: nothing to do, and no error.
        apply_recipe_to(&t.library, &[source], source, &[RecipeField::Tone]).unwrap();
    }

    #[test]
    fn applying_needs_frames_and_fields_and_known_ones() {
        let t = Fixture::new("apply-bad");
        let (source, a, b) = (t.bare(1), t.bare(2), t.bare(3));
        save_recipe(&t.library, source, source_recipe()).unwrap();
        let code = |r: Result<(), AppError>| r.unwrap_err().code;

        assert_eq!(
            code(apply_recipe_to(
                &t.library,
                &[],
                source,
                &[RecipeField::Tone]
            )),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            code(apply_recipe_to(&t.library, &[a], source, &[])),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            code(apply_recipe_to(
                &t.library,
                &[a],
                FrameId::new(),
                &[RecipeField::Tone]
            )),
            ErrorCode::NotFound
        );

        // An unknown target changes none of the others.
        assert_eq!(
            code(apply_recipe_to(
                &t.library,
                &[a, FrameId::new(), b],
                source,
                &[RecipeField::Tone]
            )),
            ErrorCode::NotFound
        );
        assert_eq!((t.stored(a), t.stored(b)), (None, None));
        assert!(!t.edited(a) && !t.edited(b));
    }

    #[test]
    fn values_are_applied_to_every_listed_frame_and_a_frame_without_a_recipe_starts_from_default() {
        let t = Fixture::new("apply-values");
        let (edited, fresh) = (t.bare(1), t.bare(2));
        let mut own = Recipe::default();
        own.color.temperature = 15.0;
        own.geometry.angle_deg = -1.0;
        save_recipe(&t.library, edited, own.clone()).unwrap();
        assert!(!t.edited(fresh));

        apply_recipe_values_to(
            &t.library,
            &[edited, fresh, fresh],
            &source_recipe(),
            &[RecipeField::Tone, RecipeField::Output],
        )
        .unwrap();

        let want = |base: &Recipe| {
            let mut r = base.clone();
            r.tone = source_recipe().tone;
            r.output = source_recipe().output;
            r
        };
        assert_eq!(t.stored(edited), Some(want(&own)));
        assert_eq!(t.stored(fresh), Some(want(&Recipe::default())));
        assert!(t.edited(edited) && t.edited(fresh), "targets are stamped");
    }

    #[test]
    fn applying_values_needs_frames_and_fields_and_known_frames() {
        let t = Fixture::new("apply-values-bad");
        let (a, b) = (t.bare(1), t.bare(2));
        let recipe = source_recipe();
        let code = |r: Result<(), AppError>| r.unwrap_err().code;
        assert_eq!(
            code(apply_recipe_values_to(
                &t.library,
                &[],
                &recipe,
                &[RecipeField::Tone]
            )),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            code(apply_recipe_values_to(&t.library, &[a], &recipe, &[])),
            ErrorCode::InvalidInput
        );
        assert_eq!(
            code(apply_recipe_values_to(
                &t.library,
                &[a, FrameId::new(), b],
                &recipe,
                &[RecipeField::Tone]
            )),
            ErrorCode::NotFound
        );
        assert_eq!((t.stored(a), t.stored(b)), (None, None));
    }

    #[test]
    fn applying_values_is_refused_in_a_read_only_library() {
        let temp = crate::services::testkit::TempDir::new("develop-values-read-only");
        let dir = temp.path();
        let library = Library::create(dir, "Develop").unwrap();
        let roll = crate::services::roll_frame::roll_create(
            &library,
            crate::services::roll_frame::RollInput {
                name: "Roll".into(),
                ..Default::default()
            },
        )
        .unwrap()
        .id;
        let frame = crate::services::testkit::add_frame(&library, roll, 1, 64, 48);
        drop(library);
        {
            use std::io::{Seek, SeekFrom, Write};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .open(dir.join(crate::library_fs::DB_FILE))
                .unwrap();
            file.seek(SeekFrom::Start(60)).unwrap();
            file.write_all(&(gtp_catalog::SCHEMA_VERSION + 1).to_be_bytes())
                .unwrap();
        }
        let library = Library::open(dir).unwrap();
        assert!(library.is_read_only());
        let err =
            apply_recipe_values_to(&library, &[frame], &source_recipe(), &[RecipeField::Tone])
                .unwrap_err();
        assert_eq!(err.code, ErrorCode::LibraryTooNew);
    }

    #[test]
    fn merging_copies_only_the_chosen_parts_and_clamps() {
        let mut source = source_recipe();
        source.color.temperature = 20.0;
        source.color.split_tone.highlight_strength = 60.0;
        let mut target = Recipe::default();
        target.color.split_tone.shadow_hue = 100.0;

        // Colour alone leaves the split toning, tone and geometry of the target.
        let merged = merge_recipe_fields(target.clone(), &source, &[RecipeField::Color]);
        assert_eq!(merged.color.temperature, 20.0);
        assert_eq!(merged.color.split_tone, target.color.split_tone);
        assert_eq!(merged.tone, target.tone);
        assert_eq!(merged.geometry, target.geometry);

        // Split toning alone leaves the rest of the colour.
        let merged = merge_recipe_fields(target.clone(), &source, &[RecipeField::SplitTone]);
        assert_eq!(merged.color.split_tone, source.color.split_tone);
        assert_eq!(merged.color.temperature, target.color.temperature);

        let merged = merge_recipe_fields(target.clone(), &source, &[RecipeField::Tone]);
        assert_eq!(merged.tone, source.tone);
        assert_eq!(merged.color, target.color);
        assert_eq!(merged.output, target.output);

        let merged = merge_recipe_fields(target.clone(), &source, &[RecipeField::Geometry]);
        assert_eq!(merged.geometry.angle_deg, 2.0);
        assert_eq!(merged.tone, target.tone);

        // No parts: the target comes back as it was.
        assert_eq!(merge_recipe_fields(target.clone(), &source, &[]), target);

        // An out-of-range value is clamped.
        let mut wild = Recipe::default();
        wild.tone.exposure_ev = 5000.0;
        let merged = merge_recipe_fields(Recipe::default(), &wild, &[RecipeField::Tone]);
        assert_ne!(merged.tone.exposure_ev, 5000.0);
    }

    /// A 1600 px preview of a 2048 px proxy, as the Develop view asks for while a slider moves, for
    /// a 3:2 frame (35 mm) and a square one (6x6); run with
    /// `cargo test -p gtp-app --release -- --ignored --nocapture time_a_develop_render`.
    /// The budget is 100 ms (docs/specification.md section 11).
    #[test]
    #[ignore = "timing run, not a check"]
    fn time_a_develop_render() {
        let mut recipe = Recipe::default();
        recipe.tone.exposure_ev = 0.3;
        recipe.tone.contrast = 20.0;
        recipe.tone.shadows = 20.0;
        recipe.color.vibrance = 15.0;
        recipe.geometry.angle_deg = 1.0;

        // The synthetic generator stops at 4096 px a side, so these originals are smaller than a
        // real 21 MP scan; the proxy, and so the render, is the same size.
        for (label, width, height) in [("3:2", 4096, 2731), ("square", 4096, 4096)] {
            let t = Fixture::new("time");
            let id = t.frame(1, width, height);
            let start = std::time::Instant::now();
            t.service.open(&t.library, id).unwrap();
            eprintln!(
                "{label} {width}x{height}: open (decode, build the proxy) {:?}",
                start.elapsed()
            );
            t.service.render(&t.library, id, &recipe, 1600, 0).unwrap();
            let runs = 10;
            let start = std::time::Instant::now();
            for seq in 1..=runs {
                t.service
                    .render(&t.library, id, &recipe, 1600, u64::from(seq))
                    .unwrap();
            }
            eprintln!(
                "{label}: develop_render at 1600 px {:?} per render",
                start.elapsed() / runs
            );
        }
    }

    /// A frame fitted to a guessed roll base ten times too dark, with what the Develop view holds of
    /// it, and the base that is about to replace the guess.
    struct Behind {
        t: Fixture,
        frame: FrameId,
        held: Recipe,
        better: [f32; 3],
    }

    fn behind(label: &str) -> Behind {
        let t = Fixture::new(label);
        let frame = t.frame(1, 600, 420);
        let better = t.service.analyze(&t.library, frame, None).unwrap().base_rgb;
        ensure_guess(&t, better.map(|v| v * 0.1), 0.1);
        let auto = t.service.analyze(&t.library, frame, None).unwrap();
        save_recipe(&t.library, frame, auto.auto_recipe).unwrap();
        let held = t.service.open(&t.library, frame).unwrap().recipe;
        Behind {
            t,
            frame,
            held,
            better,
        }
    }

    fn ensure_guess(t: &Fixture, rgb: [f32; 3], confidence: f32) {
        let estimate = gtp_negative::BaseEstimate { rgb, confidence };
        crate::services::roll_frame::ensure_roll_base(&t.library, t.roll, estimate).unwrap();
    }

    impl Behind {
        fn replace(&self) {
            ensure_guess(&self.t, self.better, 0.9);
        }

        fn picture(&self, recipe: &Recipe) -> Vec<u8> {
            let bytes = self
                .t
                .service
                .render(&self.t.library, self.frame, recipe, 512, 1)
                .unwrap();
            bytes[HEADER_BYTES..].to_vec()
        }
    }

    fn assert_same_picture(got: &[u8], want: &[u8], label: &str) {
        assert_eq!(got.len(), want.len(), "{label}");
        let worst = got.iter().zip(want).map(|(a, b)| a.abs_diff(*b)).max();
        assert!(worst <= Some(1), "{label}: {worst:?}");
    }

    /// `got`'s black and white points are those of `held` moved up by 1 (a base ten times as large).
    fn assert_moved(got: &Invert, held: &Invert) {
        for c in 0..3 {
            assert!((got.black[c] - held.black[c] - 1.0).abs() < 1e-3, "{got:?}");
            assert!((got.white[c] - held.white[c] - 1.0).abs() < 1e-3, "{got:?}");
        }
    }

    #[test]
    fn an_edit_held_over_a_base_replacement_shows_and_saves_the_same_picture() {
        let b = behind("behind");
        let picture = b.picture(&b.held);
        let region = crop(0.2, 0.2, 0.6, 0.6);
        let detail =
            b.t.service
                .render_detail(&b.t.library, b.frame, &b.held, region, 1)
                .unwrap();
        b.replace();

        let stored = b.t.stored(b.frame).unwrap();
        assert_moved(&stored.invert, &b.held.invert);
        assert_eq!(stored.base.rgb, b.better);
        assert_same_picture(&b.picture(&stored), &picture, "the stored recipe");
        assert_same_picture(&b.picture(&b.held), &picture, "the held edit");
        let held_detail =
            b.t.service
                .render_detail(&b.t.library, b.frame, &b.held, region, 2)
                .unwrap();
        assert_same_picture(
            detail_pixels_of(&held_detail),
            detail_pixels_of(&detail),
            "the detail view",
        );

        // An autosave or an undo step of the held edit is moved as it is saved, and so is the
        // change the user made in it.
        let mut edit = b.held.clone();
        edit.invert.white[0] += 0.25;
        let saved = save_recipe(&b.t.library, b.frame, edit.clone()).unwrap();
        assert_moved(&saved.invert, &edit.invert);
        assert_eq!(b.t.stored(b.frame), Some(saved.clone()));
        assert_same_picture(&b.picture(&saved), &b.picture(&edit), "the saved edit");
        // Saving what was saved moves nothing more.
        assert_eq!(
            save_recipe(&b.t.library, b.frame, saved.clone()).unwrap(),
            saved
        );
        let undone = save_recipe(&b.t.library, b.frame, b.held.clone()).unwrap();
        assert_eq!(undone.base.rgb, b.better);
        assert_same_picture(&b.picture(&undone), &picture, "the undone edit");

        // Running auto again uses the roll's new base.
        let auto = b.t.service.analyze(&b.t.library, b.frame, None).unwrap();
        assert_eq!(auto.base_rgb, b.better);
        assert_eq!(auto.auto_recipe.base.rgb, b.better);
        assert_eq!(
            b.t.service.open(&b.t.library, b.frame).unwrap().roll_base,
            Some(b.better)
        );
    }

    #[test]
    fn picking_on_an_edit_that_is_behind_gives_what_it_gives_on_the_current_one() {
        let b = behind("behind-pick");
        b.replace();
        let stored = b.t.stored(b.frame).unwrap();
        let area = crop(0.3, 0.3, 0.1, 0.1);
        let pick = |recipe: &Recipe, point| {
            b.t.service
                .sample_levels(&b.t.library, b.frame, recipe, area, point)
                .unwrap()
        };
        for point in [LevelsPoint::White, LevelsPoint::Black] {
            // In the held edit's own numbers, so it goes with the edit's other points.
            assert_moved(&pick(&stored, point), &pick(&b.held, point));
        }
        let grey = |recipe: &Recipe| {
            b.t.service
                .sample_neutral(&b.t.library, b.frame, recipe, area)
                .unwrap()
        };
        let (held, current) = (grey(&b.held), grey(&stored));
        for (a, c) in [
            (held.red_cyan, current.red_cyan),
            (held.green_magenta, current.green_magenta),
            (held.blue_yellow, current.blue_yellow),
        ] {
            assert!((a - c).abs() < 0.5, "{held:?} {current:?}");
        }
    }

    #[test]
    fn a_base_set_by_hand_moves_the_followers_and_the_edit_held_over_it() {
        let b = behind("behind-hand");
        let picture = b.picture(&b.held);
        // The new base is ten times as large, as `better` is of the guess.
        roll_set_film_base(&b.t.library, b.t.roll, Some(b.better)).unwrap();
        let stored = b.t.stored(b.frame).unwrap();
        assert_moved(&stored.invert, &b.held.invert);
        assert_eq!(stored.base.rgb, b.better);
        assert_same_picture(&b.picture(&stored), &picture, "the stored recipe");
        assert_same_picture(&b.picture(&b.held), &picture, "the held edit");
        assert_eq!(
            save_recipe(&b.t.library, b.frame, b.held.clone()).unwrap(),
            stored
        );
        assert_eq!(
            save_recipe(&b.t.library, b.frame, stored.clone()).unwrap(),
            stored
        );
        assert_eq!(
            b.t.service.open(&b.t.library, b.frame).unwrap().recipe,
            stored
        );
    }

    #[test]
    fn a_frame_without_a_recipe_saves_its_first_one_as_it_is() {
        let b = behind("behind-first");
        b.replace();
        let bare = b.t.bare(2);
        let first = save_recipe(&b.t.library, bare, Recipe::default()).unwrap();
        assert_eq!(first, Recipe::default());
    }

    #[test]
    fn a_preset_saved_before_a_replacement_is_applied_as_it_looked() {
        let b = behind("behind-preset");
        b.replace();
        let current = b.t.stored(b.frame).unwrap();
        let apply = |fields: &[RecipeField]| {
            let target = b.t.bare(3);
            save_recipe(&b.t.library, target, current.clone()).unwrap();
            apply_recipe_values_to(&b.t.library, &[target], &b.held, fields).unwrap();
            b.t.stored(target).unwrap()
        };
        for fields in [
            &[RecipeField::Invert][..],
            &[RecipeField::Invert, RecipeField::Base],
            &[RecipeField::Base],
        ] {
            let got = apply(fields);
            assert_eq!(got.base.rgb, b.better, "{fields:?}");
            assert_same_picture(&b.picture(&got), &b.picture(&current), "applied");
        }

        // Applied to the open edit: the screen merges, then saves.
        for fields in [
            &[RecipeField::Invert][..],
            &[RecipeField::Invert, RecipeField::Base],
            &[RecipeField::Base],
        ] {
            let merged = merge_recipe_fields(current.clone(), &b.held, fields);
            assert_same_picture(&b.picture(&merged), &b.picture(&current), "merged");
            let saved = save_recipe(&b.t.library, b.frame, merged).unwrap();
            assert_eq!(saved.base.rgb, b.better, "{fields:?}");
            assert_same_picture(&b.picture(&saved), &b.picture(&current), "saved");
        }
    }

    /// `recipe` with the label of a base that is not the roll's, as a preset of another frame,
    /// "Use the roll base" after a pick and recipes from before ADR 0024 carry it.
    fn mislabelled(recipe: &Recipe) -> Recipe {
        let mut r = recipe.clone();
        r.base.rgb = [1.0; 3];
        r
    }

    #[test]
    fn a_recipe_that_follows_the_roll_is_opened_with_the_rolls_base_and_then_follows_it() {
        let b = behind("behind-label-open");
        let picture = b.picture(&b.held);
        let odd = mislabelled(&b.held);
        b.t.library.write(|c| c.save_recipe(b.frame, &odd)).unwrap();

        // The points stay; only the label changes.
        let opened = b.t.service.open(&b.t.library, b.frame).unwrap().recipe;
        assert_eq!(opened, b.held);
        b.replace();
        assert_same_picture(&b.picture(&opened), &picture, "rendered");
        let saved = save_recipe(&b.t.library, b.frame, opened).unwrap();
        assert_moved(&saved.invert, &b.held.invert);
        assert_same_picture(&b.picture(&saved), &picture, "saved");
    }

    #[test]
    fn a_saved_or_applied_recipe_that_follows_the_roll_carries_the_rolls_base() {
        let b = behind("behind-label-save");
        let odd = mislabelled(&b.held);
        assert_eq!(
            save_recipe(&b.t.library, b.frame, odd.clone()).unwrap(),
            b.held
        );

        // Settings copied from a preset or a frame with another base.
        let preset = b.t.bare(2);
        apply_recipe_values_to(&b.t.library, &[preset], &odd, &[RecipeField::Invert]).unwrap();
        let source = b.t.bare(3);
        b.t.library.write(|c| c.save_recipe(source, &odd)).unwrap();
        let copy = b.t.bare(4);
        apply_recipe_to(&b.t.library, &[copy], source, &[RecipeField::Invert]).unwrap();
        for target in [preset, copy] {
            let got = b.t.stored(target).unwrap();
            assert_eq!(got.base.rgb, b.held.base.rgb);
            assert_eq!(got.invert, b.held.invert);
        }
    }

    #[test]
    fn an_edit_held_over_several_replacements_is_moved_once_to_the_newest_base() {
        for steps in 1..=3 {
            let b = behind(&format!("behind-chain-{steps}"));
            let picture = b.picture(&b.held);
            // Each guess is a little surer than the one before; the last base is `better`.
            for step in 1..steps {
                let factor = [0.2, 0.5][step - 1];
                ensure_guess(&b.t, b.better.map(|v| v * factor), 0.1 + 0.1 * step as f32);
            }
            ensure_guess(&b.t, b.better, 0.45);

            assert_same_picture(&b.picture(&b.held), &picture, "rendered");
            let saved = save_recipe(&b.t.library, b.frame, b.held.clone()).unwrap();
            assert_eq!(saved.base.rgb, b.better, "{steps}");
            assert_moved(&saved.invert, &b.held.invert);
            assert_eq!(
                b.t.service.open(&b.t.library, b.frame).unwrap().recipe,
                saved
            );
            assert_eq!(
                save_recipe(&b.t.library, b.frame, saved.clone()).unwrap(),
                saved
            );
        }
    }

    #[test]
    fn an_edit_held_over_a_replacement_and_then_a_hand_set_base_is_moved_once_to_the_newest() {
        // The second hand-set value is the very guess that was replaced.
        for by_hand in [5.0, 1.0] {
            let b = behind(&format!("behind-then-hand-{by_hand}"));
            let guess = b.held.base.rgb;
            let picture = b.picture(&b.held);
            b.replace();
            let hand = guess.map(|v| v * by_hand);
            roll_set_film_base(&b.t.library, b.t.roll, Some(hand)).unwrap();

            let opened = b.t.service.open(&b.t.library, b.frame).unwrap().recipe;
            assert_eq!(opened.base.rgb, hand, "{by_hand}");
            assert_same_picture(&b.picture(&opened), &picture, "opened");
            assert_eq!(
                save_recipe(&b.t.library, b.frame, opened.clone()).unwrap(),
                opened
            );
            // The edit from before both changes ends up where the stored one is.
            let saved = save_recipe(&b.t.library, b.frame, b.held.clone()).unwrap();
            assert_same_picture(&b.picture(&saved), &picture, "held");
            for c in 0..3 {
                assert!((saved.invert.black[c] - opened.invert.black[c]).abs() < 1e-4);
                assert!((saved.invert.white[c] - opened.invert.white[c]).abs() < 1e-4);
            }
        }
    }

    #[test]
    fn a_detail_render_that_waits_over_a_base_replacement_keeps_base_and_points_together() {
        let b = behind("behind-detail-wait");
        let region = crop(0.2, 0.2, 0.6, 0.6);
        let detail = |seq| {
            b.t.service
                .render_detail(&b.t.library, b.frame, &b.held, region, seq)
                .unwrap()
        };
        let before = detail(1);
        b.t.service.release_detail();
        // Holding the turn stands in for a render that is running.
        let turn = b.t.service.full_size_turn();
        let waited = std::thread::scope(|scope| {
            let request = scope.spawn(|| detail(2));
            while !b
                .t
                .service
                .detail
                .latest
                .lock()
                .unwrap()
                .contains_key(&b.frame)
            {
                std::thread::yield_now();
            }
            b.replace();
            drop(turn);
            request.join().unwrap()
        });
        assert_same_picture(
            detail_pixels_of(&waited),
            detail_pixels_of(&before),
            "the detail that waited",
        );
    }

    /// Two frames of one scan that follow their roll's film base, stored with edits that act after
    /// the inversion and one level set by hand; and another base, as a pick on the film gives it.
    struct Rebased {
        t: Fixture,
        /// Edited.
        first: FrameId,
        /// As an import left it.
        second: FrameId,
        held: Recipe,
        hand: [f32; 3],
    }

    fn rebased(label: &str, film_type: gtp_core::FilmType) -> Rebased {
        let t = Fixture::new(label);
        t.library
            .write(|c| {
                let mut roll = c.get_roll(t.roll)?;
                roll.film_type = film_type;
                c.update_roll(&roll)
            })
            .unwrap();
        let first = t.imported(&scan_params(), &Recipe::default());
        let auto = t.service.analyze(&t.library, first, None).unwrap();
        ensure_guess(&t, auto.base_rgb, 0.9);
        let mut recipe = t
            .service
            .analyze(&t.library, first, None)
            .unwrap()
            .auto_recipe;
        assert_eq!(
            recipe.invert.combine.is_some(),
            film_type.is_black_and_white()
        );
        recipe.tone.contrast = 25.0;
        recipe.noise.luminance = 40.0;
        recipe.color.split_tone.shadow_hue = 220.0;
        recipe.color.split_tone.shadow_strength = 30.0;
        recipe.invert.white[0] += 0.2;
        let second = t.imported(&scan_params(), &recipe);
        let held = save_recipe(&t.library, first, recipe).unwrap();
        let hand = [
            auto.base_rgb[0] * 0.6,
            auto.base_rgb[1] * 0.7,
            auto.base_rgb[2] * 0.8,
        ];
        Rebased {
            t,
            first,
            second,
            held,
            hand,
        }
    }

    fn scan_params() -> Params {
        Params {
            width: 600,
            height: 420,
            rebate: [42; 4],
            ..Params::default()
        }
    }

    const FILM_TYPES: [gtp_core::FilmType; 2] = [
        gtp_core::FilmType::ColorNegative,
        gtp_core::FilmType::BwSilver,
    ];

    fn picture_of(t: &Fixture, frame: FrameId, recipe: &Recipe) -> Vec<u8> {
        let bytes = t.service.render(&t.library, frame, recipe, 512, 1).unwrap();
        bytes[HEADER_BYTES..].to_vec()
    }

    impl Rebased {
        fn picture(&self, recipe: &Recipe) -> Vec<u8> {
            picture_of(&self.t, self.first, recipe)
        }

        /// What "Pick film base" and "Use the roll's base" do with the open edit.
        fn on(&self, recipe: &Recipe, source: BaseSource, rgb: [f32; 3]) -> Recipe {
            change_base(&self.t.library, self.first, recipe, Base { source, rgb }).unwrap()
        }

        fn picked(&self) -> Recipe {
            self.on(&self.held, BaseSource::Manual, self.hand)
        }

        /// Undo or redo: the step is shown and saved as the screen holds it.
        fn shows_and_saves(&self, step: &Recipe, want: &[u8], label: &str) {
            assert_same_picture(&self.picture(step), want, label);
            let saved = save_recipe(&self.t.library, self.first, step.clone()).unwrap();
            assert_same_picture(&self.picture(&saved), want, label);
        }
    }

    #[test]
    fn a_base_picked_on_a_frame_moves_its_points_and_leaves_the_picture() {
        for film_type in FILM_TYPES {
            let r = rebased("pick-moves", film_type);
            let picture = r.picture(&r.held);
            let picked = r.picked();
            assert_eq!(picked.base.source, BaseSource::Manual);
            assert_eq!(picked.base.rgb, r.hand);
            assert_ne!(picked.invert, r.held.invert);
            // Nothing but the base and the points changes.
            let mut rest = r.held.clone();
            rest.base = picked.base;
            rest.invert = picked.invert;
            assert_eq!(picked, rest);
            // It only reads.
            assert_eq!(r.t.stored(r.first), Some(r.held.clone()));
            r.shows_and_saves(&picked, &picture, "picked");
            r.shows_and_saves(&r.held, &picture, "undone");
            r.shows_and_saves(&picked, &picture, "redone");
        }
    }

    #[test]
    fn use_the_rolls_base_moves_the_points_back() {
        for film_type in FILM_TYPES {
            let r = rebased("use-roll", film_type);
            let picture = r.picture(&r.held);
            let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();
            let back = r.on(&picked, BaseSource::Roll, picked.base.rgb);
            assert_eq!(back.base, r.held.base);
            for c in 0..3 {
                assert!((back.invert.black[c] - r.held.invert.black[c]).abs() < 1e-4);
                assert!((back.invert.white[c] - r.held.invert.white[c]).abs() < 1e-4);
            }
            r.shows_and_saves(&back, &picture, "back on the roll's base");
            r.shows_and_saves(&picked, &picture, "undone");
            r.shows_and_saves(&back, &picture, "redone");
        }
    }

    #[test]
    fn a_picked_base_made_the_rolls_default_keeps_every_picture() {
        for film_type in FILM_TYPES {
            let r = rebased("default-moves", film_type);
            let picture = r.picture(&r.held);
            let second = picture_of(&r.t, r.second, &r.held);
            let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();

            roll_set_film_base(&r.t.library, r.t.roll, Some(picked.base.rgb)).unwrap();

            let follower = r.t.stored(r.second).unwrap();
            assert_eq!(follower.base.source, BaseSource::Roll);
            assert_eq!(follower.base.rgb, r.hand);
            assert!(!r.t.edited(r.second), "a follower is not marked edited");
            assert_same_picture(&picture_of(&r.t, r.second, &follower), &second, "follower");
            // The frame the base was picked on has its own: nothing about it changes.
            assert_eq!(r.t.stored(r.first), Some(picked.clone()));

            // Undo of the pick: the screen moves its step with the roll's base.
            let undone = r.on(&r.held, r.held.base.source, r.held.base.rgb);
            assert_eq!(undone.base.rgb, r.hand);
            for c in 0..3 {
                assert!((undone.invert.black[c] - picked.invert.black[c]).abs() < 1e-4);
                assert!((undone.invert.white[c] - picked.invert.white[c]).abs() < 1e-4);
            }
            r.shows_and_saves(&undone, &picture, "undone, moved");
            r.shows_and_saves(&picked, &picture, "redone");
            // A step the screen did not move is moved as it is shown and saved.
            r.shows_and_saves(&r.held, &picture, "undone, not moved");
        }
    }

    #[test]
    fn a_frame_open_in_develop_keeps_its_picture_when_the_rolls_base_is_set() {
        for film_type in FILM_TYPES {
            let r = rebased("open-moves", film_type);
            let open = r.t.service.open(&r.t.library, r.second).unwrap().recipe;
            let picture = picture_of(&r.t, r.second, &open);
            roll_set_film_base(&r.t.library, r.t.roll, Some(r.hand)).unwrap();
            assert_same_picture(&picture_of(&r.t, r.second, &open), &picture, "held");
            let mut edit = open.clone();
            edit.tone.exposure_ev = 0.5;
            let saved = save_recipe(&r.t.library, r.second, edit.clone()).unwrap();
            assert_eq!(saved.base.rgb, r.hand);
            assert_same_picture(
                &picture_of(&r.t, r.second, &saved),
                &picture_of(&r.t, r.second, &edit),
                "saved",
            );
        }
    }

    #[test]
    fn a_frame_imported_while_the_rolls_base_is_set_looks_as_it_was_analyzed() {
        for film_type in FILM_TYPES {
            let r = rebased("import-moves", film_type);
            // Analyzed on the old base, inserted after the new one.
            let analyzed = r.t.stored(r.second).unwrap();
            let mut pinned = analyzed.clone();
            pinned.base.source = BaseSource::Manual;
            roll_set_film_base(&r.t.library, r.t.roll, Some(r.hand)).unwrap();
            let late = r.t.imported(&scan_params(), &analyzed);
            let stored = r.t.stored(late).unwrap();
            assert_eq!(stored.base.rgb, r.hand);
            assert!(!r.t.edited(late));
            assert_same_picture(
                &picture_of(&r.t, late, &stored),
                &picture_of(&r.t, late, &pinned),
                "imported late",
            );
        }
    }

    #[test]
    fn a_roll_base_set_and_set_back_keeps_every_picture() {
        let r = rebased("a-b-a", gtp_core::FilmType::ColorNegative);
        let (a, picture) = (r.held.base.rgb, r.picture(&r.held));
        roll_set_film_base(&r.t.library, r.t.roll, Some(r.hand)).unwrap();
        let on_b = r.t.stored(r.first).unwrap();
        r.shows_and_saves(&on_b, &picture, "on B");
        roll_set_film_base(&r.t.library, r.t.roll, Some(a)).unwrap();
        let on_a = r.t.stored(r.first).unwrap();
        assert_eq!(on_a.base.rgb, a);
        for c in 0..3 {
            assert!((on_a.invert.black[c] - r.held.invert.black[c]).abs() < 1e-4);
            assert!((on_a.invert.white[c] - r.held.invert.white[c]).abs() < 1e-4);
        }
        // Held from before, and held from while the roll had the other base.
        r.shows_and_saves(&r.held, &picture, "held on A");
        r.shows_and_saves(&on_b, &picture, "held on B");
    }

    #[test]
    fn the_points_move_from_the_base_shown_and_not_from_the_label() {
        let r = rebased("shown-base", gtp_core::FilmType::ColorNegative);
        let roll_base = r.held.base.rgb;

        // Never fitted: shown on the roll's base, labelled with the default one.
        let never = Recipe::default();
        let moved = r.on(&never, BaseSource::Manual, r.hand);
        assert_same_picture(&r.picture(&moved), &r.picture(&never), "never fitted");

        // A stale label.
        let stale = mislabelled(&r.held);
        let moved = r.on(&stale, BaseSource::Manual, r.hand);
        assert_eq!(moved, r.picked());

        // From one base picked by hand to another: the old one is the recipe's own.
        let other = r.hand.map(|v| v * 1.2);
        let again = r.on(&r.picked(), BaseSource::Manual, other);
        assert_eq!(again.base.rgb, other);
        assert_same_picture(&r.picture(&again), &r.picture(&r.held), "manual to manual");

        // Back to a roll with no base: the frame stays on the base it was on.
        roll_set_film_base(&r.t.library, r.t.roll, None).unwrap();
        let picked = r.picked();
        let back = r.on(&picked, BaseSource::Roll, roll_base);
        assert_eq!(back.base.source, BaseSource::Roll);
        assert_eq!(back.base.rgb, picked.base.rgb);
        assert_eq!(back.invert, picked.invert);

        let err = change_base(
            &r.t.library,
            r.first,
            &r.held,
            Base {
                source: BaseSource::Manual,
                rgb: [0.8, f32::NAN, 0.3],
            },
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        let err = change_base(&r.t.library, FrameId::new(), &r.held, r.held.base).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn one_level_reset_on_a_picked_base_is_the_automatic_level_of_that_base() {
        for film_type in FILM_TYPES {
            let r = rebased("reset-level", film_type);
            let auto =
                r.t.service
                    .analyze(&r.t.library, r.first, None)
                    .unwrap()
                    .auto_recipe;
            let on_hand = r.on(&auto, BaseSource::Manual, r.hand);
            let at_hand =
                r.t.service
                    .analyze(&r.t.library, r.first, Some(r.hand))
                    .unwrap()
                    .auto_recipe;
            for c in 0..3 {
                let black = on_hand.invert.black[c] - at_hand.invert.black[c];
                let white = on_hand.invert.white[c] - at_hand.invert.white[c];
                assert!(black.abs() < 1e-3 && white.abs() < 1e-3, "{black} {white}");
            }
        }
    }

    #[test]
    fn levels_copied_without_the_film_base_to_or_from_a_picked_frame_look_the_same() {
        let levels = [RecipeField::Invert, RecipeField::Tone];
        for film_type in FILM_TYPES {
            let r = rebased("copy-levels", film_type);
            let picture = r.picture(&r.held);
            let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();

            // From the picked frame onto one that follows the roll, and back.
            apply_recipe_to(&r.t.library, &[r.second], r.first, &levels).unwrap();
            let got = r.t.stored(r.second).unwrap();
            assert_eq!(got.base, r.held.base);
            assert_same_picture(&picture_of(&r.t, r.second, &got), &picture, "from picked");
            apply_recipe_to(&r.t.library, &[r.first], r.second, &levels).unwrap();
            let got = r.t.stored(r.first).unwrap();
            assert_eq!(got.base, picked.base);
            assert_same_picture(&r.picture(&got), &picture, "onto picked");

            // A target with another picked base keeps it.
            let other = r.hand.map(|v| v * 1.3);
            let mine = r.on(&picked, BaseSource::Manual, other);
            save_recipe(&r.t.library, r.second, mine.clone()).unwrap();
            apply_recipe_to(&r.t.library, &[r.second], r.first, &levels).unwrap();
            let got = r.t.stored(r.second).unwrap();
            assert_eq!(got.base, mine.base);
            assert_same_picture(
                &picture_of(&r.t, r.second, &got),
                &picture,
                "picked to picked",
            );
        }
    }

    /// A second roll of `r`'s library with its own base, and on it a frame that follows that
    /// base and one with a base of its own.
    fn other_roll(r: &Rebased) -> ([f32; 3], FrameId, FrameId) {
        use crate::services::roll_frame::{roll_create, RollInput};
        let input = RollInput {
            name: "Other".into(),
            ..RollInput::default()
        };
        let roll = roll_create(&r.t.library, input).unwrap().id;
        // Captured with half the light.
        let base = r.held.base.rgb.map(|v| v * 0.5);
        roll_set_film_base(&r.t.library, roll, Some(base)).unwrap();
        let add = |recipe: &Recipe| {
            crate::services::testkit::add_imported_frame(&r.t.library, roll, &scan_params(), recipe)
        };
        let mut recipe = r.held.clone();
        recipe.base.rgb = base;
        let follower = add(&recipe);
        recipe.base.source = BaseSource::Manual;
        recipe.base.rgb = base.map(|v| v * 1.2);
        let own = add(&recipe);
        (base, follower, own)
    }

    /// Only between frames of one roll do both bases belong to the same light.
    #[test]
    fn levels_copied_to_another_roll_are_copied_as_they_are() {
        let r = rebased("copy-across", gtp_core::FilmType::ColorNegative);
        save_recipe(&r.t.library, r.first, r.picked()).unwrap();
        let (base, follower, own) = other_roll(&r);
        let mine = r.t.stored(own).unwrap().base;
        let levels = [RecipeField::Invert, RecipeField::Tone];

        for (source, context) in [(r.first, "picked"), (r.second, "follows")] {
            let want = r.t.stored(source).unwrap().invert;
            apply_recipe_to(&r.t.library, &[follower, own], source, &levels).unwrap();
            let got = r.t.stored(follower).unwrap();
            assert_eq!(got.invert, want, "{context}");
            assert_eq!((got.base.source, got.base.rgb), (BaseSource::Roll, base));
            let got = r.t.stored(own).unwrap();
            assert_eq!(got.invert, want, "{context}");
            assert_eq!(got.base, mine, "{context}");
        }
    }

    /// A preset carries no roll, so it cannot be known which light its base belongs to.
    #[test]
    fn levels_of_a_preset_are_applied_as_they_are() {
        let r = rebased("copy-preset", gtp_core::FilmType::ColorNegative);
        let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();
        let levels = [RecipeField::Invert, RecipeField::Tone];

        apply_recipe_values_to(&r.t.library, &[r.second], &picked, &levels).unwrap();
        let got = r.t.stored(r.second).unwrap();
        assert_eq!((got.invert, got.base), (picked.invert, r.held.base));
        apply_recipe_values_to(&r.t.library, &[r.first], &r.held, &levels).unwrap();
        let got = r.t.stored(r.first).unwrap();
        assert_eq!((got.invert, got.base), (r.held.invert, picked.base));

        // Onto the open edit: the label goes with the levels onto a frame that follows the
        // roll, and is given the roll's base when the edit is saved.
        let merged = merge_recipe_fields(r.held.clone(), &picked, &levels);
        assert_eq!(merged.invert, picked.invert);
        assert_eq!(
            (merged.base.source, merged.base.rgb),
            (BaseSource::Roll, picked.base.rgb)
        );
        let merged = merge_recipe_fields(picked.clone(), &r.held, &levels);
        assert_eq!((merged.invert, merged.base), (r.held.invert, picked.base));
    }

    /// The picked base of the preset here is one the roll had and gave up since: the levels must
    /// not be moved along with that replacement, which is only remembered until a restart.
    #[test]
    fn levels_of_a_preset_picked_on_a_replaced_base_are_applied_as_they_are() {
        let r = rebased("copy-preset-replaced", gtp_core::FilmType::ColorNegative);
        let preset = save_recipe(&r.t.library, r.first, r.picked()).unwrap();
        roll_set_film_base(&r.t.library, r.t.roll, Some(preset.base.rgb)).unwrap();
        let next = r.hand.map(|v| v * 1.5);
        roll_set_film_base(&r.t.library, r.t.roll, Some(next)).unwrap();

        let levels = [RecipeField::Invert];
        apply_recipe_values_to(&r.t.library, &[r.second], &preset, &levels).unwrap();
        let got = r.t.stored(r.second).unwrap();
        assert_eq!(got.invert, preset.invert);
        assert_eq!((got.base.source, got.base.rgb), (BaseSource::Roll, next));
        assert_eq!(
            save_recipe(&r.t.library, r.second, got.clone()).unwrap(),
            got
        );
    }

    /// The picked base of the frame here is one the roll had and gave up since: its points must
    /// not be moved along with that replacement, which is only remembered until a restart.
    #[test]
    fn the_film_base_alone_copied_onto_a_picked_frame_never_moves_its_points() {
        let r = rebased("copy-base-only", gtp_core::FilmType::ColorNegative);
        let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();
        roll_set_film_base(&r.t.library, r.t.roll, Some(picked.base.rgb)).unwrap();
        let next = r.hand.map(|v| v * 1.5);
        roll_set_film_base(&r.t.library, r.t.roll, Some(next)).unwrap();
        assert_eq!(r.t.stored(r.first), Some(picked.clone()));

        let follower = r.t.stored(r.second).unwrap();
        for preset in [false, true] {
            r.t.library
                .write(|c| c.save_recipe(r.first, &picked))
                .unwrap();
            let base = [RecipeField::Base];
            if preset {
                apply_recipe_values_to(&r.t.library, &[r.first], &follower, &base).unwrap();
            } else {
                apply_recipe_to(&r.t.library, &[r.first], r.second, &base).unwrap();
            }
            let got = r.t.stored(r.first).unwrap();
            assert_eq!(got.invert, picked.invert, "preset {preset}");
            assert_eq!((got.base.source, got.base.rgb), (BaseSource::Roll, next));
            assert_eq!(
                save_recipe(&r.t.library, r.first, got.clone()).unwrap(),
                got
            );
        }
    }

    #[test]
    fn a_base_set_after_clearing_the_rolls_keeps_every_picture() {
        for film_type in FILM_TYPES {
            let r = rebased("after-clear", film_type);
            let picture = r.picture(&r.held);
            let analyzed = r.t.stored(r.second).unwrap();
            let second = picture_of(&r.t, r.second, &analyzed);
            roll_set_film_base(&r.t.library, r.t.roll, None).unwrap();
            assert_same_picture(&r.picture(&r.held), &picture, "cleared");

            roll_set_film_base(&r.t.library, r.t.roll, Some(r.hand)).unwrap();

            let stored = r.t.stored(r.first).unwrap();
            assert_eq!(stored.base.rgb, r.hand);
            r.shows_and_saves(&stored, &picture, "stored");
            r.shows_and_saves(&r.held, &picture, "held over both");
            let follower = r.t.stored(r.second).unwrap();
            assert_same_picture(&picture_of(&r.t, r.second, &follower), &second, "follower");
            // Analyzed before the clearing, inserted after the new base.
            let late = r.t.imported(&scan_params(), &analyzed);
            let got = r.t.stored(late).unwrap();
            assert_eq!((got.base, got.invert), (follower.base, follower.invert));
        }
    }

    #[test]
    fn a_stale_label_and_a_never_edited_frame_do_not_mislead_the_copy() {
        let r = rebased("copy-label", gtp_core::FilmType::ColorNegative);
        let picture = r.picture(&r.held);
        let picked = save_recipe(&r.t.library, r.first, r.picked()).unwrap();
        let levels = [RecipeField::Invert, RecipeField::Tone];

        // A stored label that is not the base the frame is shown on, as source and as target.
        let stale = mislabelled(&r.held);
        r.t.library
            .write(|c| c.save_recipe(r.second, &stale))
            .unwrap();
        apply_recipe_to(&r.t.library, &[r.first], r.second, &levels).unwrap();
        let got = r.t.stored(r.first).unwrap();
        assert_same_picture(&r.picture(&got), &picture, "stale source");

        // A frame with no recipe follows the roll.
        let bare = r.t.bare(9);
        apply_recipe_to(&r.t.library, &[bare], r.first, &levels).unwrap();
        let got = r.t.stored(bare).unwrap();
        assert_eq!(got.base, r.held.base);
        for c in 0..3 {
            assert!((got.invert.black[c] - r.held.invert.black[c]).abs() < 1e-4);
            assert!((got.invert.white[c] - r.held.invert.white[c]).abs() < 1e-4);
        }

        // A source that was never fitted has no points to move: copied as they are.
        let empty = r.t.bare(10);
        apply_recipe_to(&r.t.library, &[r.first], empty, &[RecipeField::Invert]).unwrap();
        let got = r.t.stored(r.first).unwrap();
        assert_eq!(got.invert, Recipe::default().invert);
        assert_eq!(got.base, picked.base);
    }

    #[test]
    fn the_film_base_group_and_copies_between_followers_are_as_before() {
        let r = rebased("copy-rest", gtp_core::FilmType::ColorNegative);
        let picked = r.picked();

        // The film base without the levels: the target keeps its points.
        let merged = merge_recipe_fields(r.held.clone(), &picked, &[RecipeField::Base]);
        assert_eq!(merged.base, picked.base);
        assert_eq!(merged.invert, r.held.invert);
        // Both together: an exact copy.
        let both = [RecipeField::Base, RecipeField::Invert];
        let merged = merge_recipe_fields(r.held.clone(), &picked, &both);
        assert_eq!(merged.base, picked.base);
        assert_eq!(merged.invert, picked.invert);
        // Between frames that follow a roll the points are copied as they are.
        let mut elsewhere = r.held.clone();
        elsewhere.base.rgb = [0.5, 0.4, 0.3];
        elsewhere.invert.white[1] += 0.3;
        let merged = merge_recipe_fields(r.held.clone(), &elsewhere, &[RecipeField::Invert]);
        assert_eq!(merged.invert, elsewhere.invert);
        assert_eq!(
            merged.base, elsewhere.base,
            "the label goes with the levels"
        );
    }
}
