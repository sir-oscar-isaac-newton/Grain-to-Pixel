//! Rolls and frames of the open library (L-04). Reads use the reader connection, writes the writer.
//!
//! Deleting is database first, files second: the rows are deleted in one transaction, and only
//! after it commits are the frames' originals and thumbnails removed. If the transaction fails, no
//! file is touched. Originals are read-only on disk, so the flag is cleared before removal; a file
//! that still cannot be removed is reported in [`DeleteReport::files_left`] (and logged by the
//! caller), never silently kept.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gtp_core::recipe::BaseSource;
use gtp_core::{
    AppError, BaseChange, ErrorCode, FilmFormat, FilmType, Frame, FrameFlag, FrameId, FrameKind,
    FrameSize, ImageF32, ImportResult, Roll, RollId,
};
use gtp_negative::{auto_film_base_lit, BaseEstimate};
use serde::{Deserialize, Serialize};

use crate::library_fs::{originals_rel, thumb_rel, ORIGINALS_DIR};
use crate::paths::display_path;
use crate::pipeline::{build_proxy, PREVIEW_EDGE};
use crate::services::library::Library;

/// Most frames one page may hold.
pub const MAX_PAGE_SIZE: u32 = 500;

/// The editable fields of a roll, used both to create and to update one (an update replaces them
/// all; an empty text clears its field).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
#[serde(default)]
pub struct RollInput {
    pub name: String,
    pub format: FilmFormat,
    pub film_type: FilmType,
    pub film_stock: Option<String>,
    pub camera: Option<String>,
    pub iso_box: Option<u32>,
    pub iso_shot: Option<u32>,
    pub shot_from: Option<String>,
    pub shot_to: Option<String>,
    pub notes: String,
}

impl RollInput {
    fn into_roll(
        self,
        id: RollId,
        film_base: (Option<[f32; 3]>, Option<f32>),
        frame_size: Option<FrameSize>,
        created_at: String,
    ) -> Roll {
        Roll {
            id,
            name: self.name,
            film_stock: self.film_stock,
            format: self.format,
            film_type: self.film_type,
            camera: self.camera,
            iso_box: self.iso_box,
            iso_shot: self.iso_shot,
            shot_from: self.shot_from,
            shot_to: self.shot_to,
            notes: self.notes,
            film_base_rgb: film_base.0,
            film_base_confidence: film_base.1,
            frame_size,
            has_flat_field: false,
            flat_field_f_number: None,
            color_balance: None,
            created_at,
        }
    }
}

/// Which frames to list: one roll's or all, a page at a time (pages count from 0).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FrameQuery {
    pub roll_id: Option<RollId>,
    /// Only the frames with this pick or reject mark.
    #[serde(default)]
    pub flag: Option<FrameFlag>,
    /// Only the frames exported and edited since their newest export.
    #[serde(default)]
    pub needs_export: bool,
    pub page: u32,
    pub page_size: u32,
}

/// What the grid needs of a frame.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FrameSummary {
    pub id: FrameId,
    pub roll_id: RollId,
    pub index_in_roll: u32,
    pub kind: FrameKind,
    pub width: u32,
    pub height: u32,
    pub has_ir: bool,
    pub note: String,
    pub flag: FrameFlag,
    pub edited_at: Option<String>,
    /// When the frame was last exported (the newest `export_log` row); `None` when never. It is in
    /// the same format as `edited_at`, so `edited_at > exported_at` means edited since.
    pub exported_at: Option<String>,
    /// True when the frame's thumbnail file exists.
    pub has_thumb: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct FramePage {
    pub items: Vec<FrameSummary>,
    /// Frames matching the query, over all pages.
    pub total: u32,
    pub page: u32,
    pub page_size: u32,
}

/// The outcome of a delete: rows removed, and files that could not be removed afterwards.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
#[cfg_attr(feature = "specta", derive(specta::Type))]
pub struct DeleteReport {
    pub frames_deleted: u32,
    pub files_left: Vec<String>,
}

pub fn roll_create(library: &Library, input: RollInput) -> Result<Roll, AppError> {
    let roll = input.into_roll(RollId::new(), (None, None), None, String::new());
    library.write(|c| c.insert_roll(&roll))
}

/// A roll after an update, and whether its film type changed.
#[derive(Debug, Clone, PartialEq)]
pub struct RollUpdated {
    pub roll: Roll,
    /// True when the update gave the roll another film type, so its frames convert differently.
    pub film_type_changed: bool,
}

/// Replaces a roll's editable fields; its film base (with its confidence), frame size and creation
/// time are kept.
pub fn roll_update(library: &Library, id: RollId, input: RollInput) -> Result<Roll, AppError> {
    roll_update_reporting(library, id, input).map(|updated| updated.roll)
}

/// [`roll_update`], also saying whether the film type changed.
pub fn roll_update_reporting(
    library: &Library,
    id: RollId,
    input: RollInput,
) -> Result<RollUpdated, AppError> {
    library.write(|c| {
        let current = c.get_roll(id)?;
        let base = (current.film_base_rgb, current.film_base_confidence);
        let film_type_changed = current.film_type != input.film_type;
        let roll =
            c.update_roll(&input.into_roll(id, base, current.frame_size, current.created_at))?;
        Ok(RollUpdated {
            roll,
            film_type_changed,
        })
    })
}

/// Every frame of a roll.
pub fn frames_of_roll(library: &Library, roll: RollId) -> Result<Vec<FrameId>, AppError> {
    library.read(|c| Ok(c.list_frames(roll)?.into_iter().map(|f| f.id).collect()))
}

/// Sets the size of one frame on the roll's captures by hand (fractions of the image, each above 0
/// and at most 1), or with `None` clears it so it is measured again. A size set by hand is never
/// replaced by a measurement.
pub fn roll_set_frame_size(
    library: &Library,
    id: RollId,
    size: Option<[f32; 2]>,
) -> Result<Roll, AppError> {
    library.write(|c| {
        let mut roll = c.get_roll(id)?;
        roll.frame_size = size.map(|[w, h]| FrameSize { w, h, samples: 0 });
        c.update_roll(&roll)
    })
}

/// The roll of `frame` and what frame detection may assume about it.
pub(crate) fn hint_for_frame(
    library: &Library,
    frame: FrameId,
) -> Result<(Roll, Option<gtp_negative::FrameHint>), AppError> {
    library.read(|c| {
        let roll = c.get_roll(c.get_frame(frame)?.roll_id)?;
        let hint = crate::pipeline::frame_hint(&roll);
        Ok((roll, hint))
    })
}

/// Teaches the roll's frame size a frame that detection measured by its rebate on all four sides;
/// see [`gtp_catalog::Catalog::record_frame_measurement`].
pub fn record_frame_measurement(
    library: &Library,
    id: RollId,
    measured: [f32; 2],
) -> Result<Roll, AppError> {
    library.write(|c| c.record_frame_measurement(id, measured))
}

pub fn roll_list(library: &Library) -> Result<Vec<Roll>, AppError> {
    library.read(|c| c.list_rolls())
}

/// Sets (or with `None` clears) the roll's film base by hand; every channel must be finite and above
/// 0. A base set by hand has no confidence, so it is never flagged as uncertain. The frames that
/// follow the roll's base are moved with it, so they look as before (ADR 0026).
pub fn roll_set_film_base(
    library: &Library,
    id: RollId,
    base: Option<[f32; 3]>,
) -> Result<Roll, AppError> {
    let (roll, skipped) = library.write(|c| c.set_roll_film_base_by_hand(id, base))?;
    log_unmoved(skipped);
    Ok(roll)
}

/// Says which recipes a new roll base could not move.
fn log_unmoved(skipped: Vec<(FrameId, AppError)>) {
    for (frame, err) in skipped {
        tracing::warn!(%frame, details = ?err.details,
            "a recipe that cannot be read was not moved to the roll's new film base");
    }
}

/// The frames of a roll that follow the roll's film base: those whose recipe takes the base from the
/// roll, or that were never edited. A frame with a base picked by hand does not change when the
/// roll's base does, and one whose recipe cannot be read (made by a newer version) is left out.
pub fn frames_following_roll_base(
    library: &Library,
    roll: RollId,
) -> Result<Vec<FrameId>, AppError> {
    library.read(|c| {
        let mut following = Vec::new();
        for frame in c.list_frames(roll)? {
            let takes_roll_base = match c.load_recipe(frame.id) {
                Ok(recipe) => recipe.is_none_or(|r| r.base.source == BaseSource::Roll),
                Err(err) if err.code == ErrorCode::UnsupportedFormat => {
                    tracing::warn!(frame = %frame.id, details = ?err.details,
                        "a recipe that cannot be read is left out of the roll base refresh");
                    false
                }
                Err(err) => return Err(err),
            };
            if takes_roll_base {
                following.push(frame.id);
            }
        }
        Ok(following)
    })
}

/// The frames of `roll` whose thumbnails an import or a scan left out of date. A better film base
/// changes how the frames that follow it look, and a new frame with an infrared plane was stored
/// with a thumbnail of the uncleaned scan: the dust cleaner needs about a second a frame, which
/// the import does not wait for (ADR 0036).
///
/// The frames are stored by now, so a failure here (such as a new frame that was deleted
/// meanwhile) must not make the import one: it is logged, and the thumbnails stay as they are.
pub fn thumbnails_to_refresh(
    library: &Library,
    roll: RollId,
    result: &ImportResult,
) -> Vec<FrameId> {
    let mut stale = Vec::new();
    if result.base_replaced {
        match frames_following_roll_base(library, roll) {
            Ok(following) => stale = following,
            Err(err) => tracing::warn!(%roll, %err, "thumbnails of the roll not refreshed"),
        }
    }
    let mut listed: HashSet<FrameId> = stale.iter().copied().collect();
    for &id in &result.frames {
        match library.read(|c| c.get_frame(id)) {
            Ok(frame) if frame.has_ir && listed.insert(id) => stale.push(id),
            Ok(_) => {}
            Err(err) => tracing::warn!(frame = %id, %err, "thumbnail of a new frame not refreshed"),
        }
    }
    stale
}

/// The roll's film base after [`ensure_roll_base`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EnsuredBase {
    /// The base to use for every frame of the roll.
    pub rgb: [f32; 3],
    /// Confidence of the automatic measurement; `None` for a base set by hand.
    pub confidence: Option<f32>,
    /// True when this call stored the base (the roll had none, or only a guess).
    pub stored_now: bool,
    /// True when this call replaced a low-confidence automatic base with a better one; the frames
    /// that follow the roll's base look different now.
    pub replaced: bool,
}

/// Makes sure the roll has a film base. When it has none, `estimate` (measured on a frame of this
/// roll) is stored with its confidence, so later frames share it; when it already has one, set by
/// hand or by an earlier frame, that one is returned and never overwritten, except that a
/// low-confidence automatic base (a guess) is replaced by a more confident `estimate`. The frames
/// that follow the roll's base are then moved with it, so they look as before (ADR 0024). A
/// low-confidence estimate is stored too when there is none, and flagged by
/// [`Roll::film_base_uncertain`] for the UI.
///
/// This is the one function import, scan and capture call after analyzing a roll's frame.
pub fn ensure_roll_base(
    library: &Library,
    roll: RollId,
    estimate: BaseEstimate,
) -> Result<EnsuredBase, AppError> {
    let (stored, change, skipped) = library.write(|c| {
        c.improve_roll_film_base_reporting(roll, estimate.rgb, Some(estimate.confidence))
    })?;
    log_unmoved(skipped);
    let rgb = stored
        .film_base_rgb
        .ok_or_else(|| AppError::internal("the roll has no film base right after it was stored"))?;
    Ok(EnsuredBase {
        rgb,
        confidence: stored.film_base_confidence,
        stored_now: change != BaseChange::Kept,
        replaced: change == BaseChange::Replaced,
    })
}

/// The film base of `image` (a full-frame scan, rebate included), measured on a preview-size copy.
/// `light` is the flat field `image` was divided by, if it was (see `auto_film_base_lit`).
pub(crate) fn measure_film_base(
    image: &ImageF32,
    light: Option<&ImageF32>,
) -> Result<BaseEstimate, AppError> {
    auto_film_base_lit(&build_proxy(image, PREVIEW_EDGE)?, light)
}

/// [`ensure_roll_base`] for a frame that has not been analyzed, and that no flat field was applied
/// to.
pub fn ensure_roll_base_from_image(
    library: &Library,
    roll: RollId,
    image: &ImageF32,
) -> Result<EnsuredBase, AppError> {
    ensure_roll_base(library, roll, measure_film_base(image, None)?)
}

/// Deletes a roll with all its frames, then their files.
pub fn roll_delete(library: &Library, id: RollId) -> Result<DeleteReport, AppError> {
    let frames = library.write(|c| {
        let frames = c.list_frames(id)?;
        c.delete_roll(id)?;
        Ok(frames)
    })?;
    let mut report = DeleteReport {
        frames_deleted: u32::try_from(frames.len()).unwrap_or(u32::MAX),
        files_left: Vec::new(),
    };
    for frame in &frames {
        remove_in_library(library, &thumb_rel(frame.id), &mut report.files_left);
    }
    remove_in_library(
        library,
        &Path::new(ORIGINALS_DIR).join(id.to_string()),
        &mut report.files_left,
    );
    Ok(report)
}

/// The row offset of page number page (counting from 0), after checking the page size.
pub(crate) fn page_offset(page: u32, page_size: u32) -> Result<u32, AppError> {
    if !(1..=MAX_PAGE_SIZE).contains(&page_size) {
        return Err(
            AppError::new(ErrorCode::InvalidInput, "The page size is out of range.")
                .with_details(format!("{page_size} (1 to {MAX_PAGE_SIZE})")),
        );
    }
    page.checked_mul(page_size)
        .ok_or_else(|| AppError::new(ErrorCode::InvalidInput, "That page is out of range."))
}

pub fn frame_list(library: &Library, query: FrameQuery) -> Result<FramePage, AppError> {
    let offset = page_offset(query.page, query.page_size)?;
    let (frames, total) = library.read(|c| {
        Ok((
            c.list_frames_page(
                query.roll_id,
                query.flag,
                query.needs_export,
                offset,
                query.page_size,
            )?,
            c.count_frames(query.roll_id, query.flag, query.needs_export)?,
        ))
    })?;
    let items = summaries(library, frames)?;
    Ok(FramePage {
        items,
        total,
        page: query.page,
        page_size: query.page_size,
    })
}

/// Largest thumbnail file read (thumbnails are about 512 px; this is a guard against a wrong file).
const MAX_THUMB_BYTES: u64 = 4 * 1024 * 1024;

/// The frame's thumbnail (the JPEG file) as bytes, for the grid. `NotFound` when it has none yet.
pub fn frame_thumbnail(library: &Library, id: FrameId) -> Result<Vec<u8>, AppError> {
    let path = library.resolve(&thumb_rel(id))?;
    let size = std::fs::metadata(&path)
        .map_err(|err| AppError::from_io(&err))?
        .len();
    if size > MAX_THUMB_BYTES {
        return Err(
            AppError::new(ErrorCode::InvalidInput, "That thumbnail file is too large.")
                .with_details(format!("{size} bytes")),
        );
    }
    std::fs::read(&path).map_err(|err| AppError::from_io(&err))
}

pub fn frame_get(library: &Library, id: FrameId) -> Result<Frame, AppError> {
    library.read(|c| c.get_frame(id))
}

pub fn frame_set_note(library: &Library, id: FrameId, note: &str) -> Result<Frame, AppError> {
    library.write(|c| c.set_frame_note(id, note))
}

/// Sets the pick or reject mark of frames (unknown ids are skipped) and returns the changed
/// frames. A read-only library is refused. The flag does not count as an edit (`edited_at` stays).
pub fn frame_set_flag(
    library: &Library,
    ids: &[FrameId],
    flag: FrameFlag,
) -> Result<Vec<FrameSummary>, AppError> {
    let frames = library.write(|c| c.set_frames_flag(ids, flag))?;
    summaries(library, frames)
}

/// Deletes frames (unknown ids are skipped), then their originals and thumbnails.
pub fn frame_delete(library: &Library, ids: &[FrameId]) -> Result<DeleteReport, AppError> {
    let (frames, deleted) = library.write(|c| {
        let frames: Vec<Frame> = ids.iter().filter_map(|id| c.get_frame(*id).ok()).collect();
        let deleted = c.delete_frames(ids)?;
        Ok((frames, deleted))
    })?;
    let mut report = DeleteReport {
        frames_deleted: u32::try_from(deleted).unwrap_or(u32::MAX),
        files_left: Vec::new(),
    };
    for frame in &frames {
        remove_in_library(
            library,
            &originals_rel(frame.roll_id, frame.id),
            &mut report.files_left,
        );
        remove_in_library(library, &thumb_rel(frame.id), &mut report.files_left);
    }
    Ok(report)
}

/// The summaries of `frames`, with their last export times read in one query.
pub(crate) fn summaries(
    library: &Library,
    frames: Vec<Frame>,
) -> Result<Vec<FrameSummary>, AppError> {
    let ids: Vec<FrameId> = frames.iter().map(|f| f.id).collect();
    let mut exports = library.read(|c| c.last_exports(&ids))?;
    Ok(frames
        .into_iter()
        .map(|f| {
            let exported_at = exports.remove(&f.id);
            summary(library, f, exported_at)
        })
        .collect())
}

fn summary(library: &Library, f: Frame, exported_at: Option<String>) -> FrameSummary {
    let has_thumb = library.resolve(&thumb_rel(f.id)).is_ok_and(|p| p.is_file());
    FrameSummary {
        id: f.id,
        roll_id: f.roll_id,
        index_in_roll: f.index_in_roll,
        kind: f.kind,
        width: f.width,
        height: f.height,
        has_ir: f.has_ir,
        note: f.note,
        flag: f.flag,
        edited_at: f.edited_at,
        exported_at,
        has_thumb,
    }
}

/// Removes a file or folder inside the library, adding what could not be removed to `left`.
pub(crate) fn remove_in_library(library: &Library, rel: &Path, left: &mut Vec<String>) {
    match library.resolve(rel) {
        Ok(path) => remove_tree(&path, left),
        Err(_) => left.push(rel.display().to_string()),
    }
}

/// Removes `path` (file or folder, read-only files included); missing is fine.
pub(crate) fn remove_tree(path: &Path, left: &mut Vec<String>) {
    let Ok(meta) = std::fs::symlink_metadata(path) else {
        return;
    };
    if meta.is_dir() {
        let entries: Vec<PathBuf> = match std::fs::read_dir(path) {
            Ok(entries) => entries.filter_map(|e| e.ok().map(|e| e.path())).collect(),
            Err(_) => {
                left.push(display_path(path));
                return;
            }
        };
        for entry in entries {
            remove_tree(&entry, left);
        }
        if std::fs::remove_dir(path).is_err() {
            left.push(display_path(path));
        }
        return;
    }
    let mut permissions = meta.permissions();
    if permissions.readonly() {
        // Originals are marked read-only on import; Windows refuses to delete them otherwise.
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        let _ = std::fs::set_permissions(path, permissions);
    }
    if std::fs::remove_file(path).is_err() {
        left.push(display_path(path));
    }
}

#[cfg(test)]
mod tests {
    use gtp_catalog::SCHEMA_VERSION;
    use gtp_core::Recipe;

    use super::*;
    use crate::library_fs::DB_FILE;

    struct TempLib {
        dir: PathBuf,
        lib: Option<Library>,
    }

    impl TempLib {
        fn new(label: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "gtp-rollframe-{label}-{}-{}",
                std::process::id(),
                FrameId::new()
            ));
            let lib = Library::create(&dir, "Test").unwrap();
            Self {
                dir,
                lib: Some(lib),
            }
        }

        fn lib(&self) -> &Library {
            self.lib.as_ref().unwrap()
        }

        fn reopen(&mut self) {
            self.lib = None;
            self.lib = Some(Library::open(&self.dir).unwrap());
        }
    }

    impl Drop for TempLib {
        fn drop(&mut self) {
            self.lib = None;
            let _ = remove_all_for_test(&self.dir);
        }
    }

    fn remove_all_for_test(dir: &Path) -> std::io::Result<()> {
        let mut left = Vec::new();
        remove_tree(dir, &mut left);
        Ok(())
    }

    fn input(name: &str) -> RollInput {
        RollInput {
            name: name.into(),
            film_stock: Some("Ilford HP5".into()),
            camera: Some("Leica M6".into()),
            iso_box: Some(400),
            iso_shot: Some(1600),
            shot_from: Some("2026-09".into()),
            notes: "pushed two stops".into(),
            ..RollInput::default()
        }
    }

    /// Adds a frame with a read-only original and a thumbnail on disk.
    fn frame_with_files(lib: &Library, roll: RollId, index: u32) -> Frame {
        let frame = Frame {
            id: FrameId::new(),
            roll_id: roll,
            index_in_roll: index,
            kind: FrameKind::ScanRgbIr,
            width: 100,
            height: 66,
            has_ir: true,
            note: String::new(),
            flag: FrameFlag::None,
            created_at: String::new(),
            edited_at: None,
        };
        let stored = lib.write(|c| c.insert_frame(&frame)).unwrap();
        let dir = lib.resolve(&originals_rel(roll, frame.id)).unwrap();
        std::fs::create_dir_all(&dir).unwrap();
        let original = dir.join("scan.tif");
        std::fs::write(&original, b"tiff").unwrap();
        let mut perms = std::fs::metadata(&original).unwrap().permissions();
        perms.set_readonly(true);
        std::fs::set_permissions(&original, perms).unwrap();
        std::fs::write(lib.resolve(&thumb_rel(frame.id)).unwrap(), b"jpg").unwrap();
        stored
    }

    fn estimate(rgb: [f32; 3], confidence: f32) -> BaseEstimate {
        BaseEstimate { rgb, confidence }
    }

    #[test]
    fn a_rolls_format_and_frame_size_are_kept_by_updates_and_set_by_hand() {
        let t = TempLib::new("frame-size");
        let created = roll_create(
            t.lib(),
            RollInput {
                format: FilmFormat::Mf645,
                ..input("Mamiya")
            },
        )
        .unwrap();
        assert_eq!(created.format, FilmFormat::Mf645);
        assert_eq!(created.frame_size, None);

        // A measurement teaches the size; a rename keeps it and can change the format.
        record_frame_measurement(t.lib(), created.id, [0.6, 0.9]).unwrap();
        let renamed = roll_update(
            t.lib(),
            created.id,
            RollInput {
                format: FilmFormat::Mf6x6,
                ..input("Renamed")
            },
        )
        .unwrap();
        assert_eq!(renamed.format, FilmFormat::Mf6x6);
        assert_eq!(renamed.frame_size.map(|s| s.samples), Some(1));

        // By hand it replaces the measured one and stays against later measurements.
        let by_hand = roll_set_frame_size(t.lib(), created.id, Some([0.5, 1.0])).unwrap();
        assert_eq!(
            by_hand.frame_size.map(|s| (s.w, s.h, s.samples)),
            Some((0.5, 1.0, 0))
        );
        let after = record_frame_measurement(t.lib(), created.id, [0.1, 0.1]).unwrap();
        assert_eq!(after.frame_size, by_hand.frame_size);

        for bad in [[0.0, 1.0], [0.5, 1.5], [f32::NAN, 1.0]] {
            let err = roll_set_frame_size(t.lib(), created.id, Some(bad)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{bad:?}");
        }
        let cleared = roll_set_frame_size(t.lib(), created.id, None).unwrap();
        assert_eq!(cleared.frame_size, None);
        let err = roll_set_frame_size(t.lib(), RollId::new(), None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn a_roll_is_colour_negative_until_given_a_film_type_and_updates_say_when_it_changed() {
        let t = TempLib::new("film-type");
        let created = roll_create(t.lib(), input("R")).unwrap();
        assert_eq!(created.film_type, FilmType::ColorNegative);
        record_frame_measurement(t.lib(), created.id, [0.6, 0.9]).unwrap();
        roll_set_film_base(t.lib(), created.id, Some([0.8, 0.5, 0.3])).unwrap();
        let frame = frame_with_files(t.lib(), created.id, 1);

        let same = roll_update_reporting(t.lib(), created.id, input("Renamed")).unwrap();
        assert!(!same.film_type_changed);

        let bw = RollInput {
            film_type: FilmType::BwSilver,
            ..input("Renamed")
        };
        let changed = roll_update_reporting(t.lib(), created.id, bw.clone()).unwrap();
        assert!(changed.film_type_changed);
        assert_eq!(changed.roll.film_type, FilmType::BwSilver);
        assert_eq!(changed.roll.film_base_rgb, Some([0.8, 0.5, 0.3]));
        assert_eq!(changed.roll.frame_size.map(|s| s.samples), Some(1));
        assert_eq!(changed.roll.created_at, created.created_at);

        let again = roll_update_reporting(t.lib(), created.id, bw).unwrap();
        assert!(!again.film_type_changed);
        let plain = roll_update(t.lib(), created.id, input("Back")).unwrap();
        assert_eq!(plain.film_type, FilmType::ColorNegative);

        assert_eq!(frames_of_roll(t.lib(), created.id).unwrap(), vec![frame.id]);
        assert!(frames_of_roll(t.lib(), RollId::new()).unwrap().is_empty());
    }

    #[test]
    fn only_frames_that_follow_the_rolls_base_are_listed() {
        let t = TempLib::new("following");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let other = roll_create(t.lib(), input("Other")).unwrap();
        let never_edited = frame_with_files(t.lib(), roll.id, 1);
        let from_roll = frame_with_files(t.lib(), roll.id, 2);
        let by_hand = frame_with_files(t.lib(), roll.id, 3);
        let elsewhere = frame_with_files(t.lib(), other.id, 1);

        let mut recipe = Recipe::default();
        t.lib()
            .write(|c| c.save_recipe(from_roll.id, &recipe))
            .unwrap();
        recipe.base.source = BaseSource::Manual;
        recipe.base.rgb = [0.7, 0.5, 0.3];
        t.lib()
            .write(|c| {
                c.save_recipe(by_hand.id, &recipe)?;
                c.save_recipe(elsewhere.id, &Recipe::default())
            })
            .unwrap();

        let mut following = frames_following_roll_base(t.lib(), roll.id).unwrap();
        following.sort();
        let mut want = vec![never_edited.id, from_roll.id];
        want.sort();
        assert_eq!(
            following, want,
            "not the one with a base picked by hand, nor another roll's"
        );
        assert!(frames_following_roll_base(t.lib(), RollId::new())
            .unwrap()
            .is_empty());
    }

    #[test]
    fn the_first_estimate_sets_the_roll_base_and_a_later_one_never_overwrites_it() {
        let t = TempLib::new("ensure");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        assert!(roll.film_base_rgb.is_none() && roll.film_base_confidence.is_none());

        let first = ensure_roll_base(t.lib(), roll.id, estimate([0.8, 0.5, 0.3], 0.9)).unwrap();
        assert_eq!(
            first,
            EnsuredBase {
                rgb: [0.8, 0.5, 0.3],
                confidence: Some(0.9),
                stored_now: true,
                replaced: false
            }
        );
        let second = ensure_roll_base(t.lib(), roll.id, estimate([0.1, 0.1, 0.1], 0.99)).unwrap();
        assert_eq!(second.rgb, [0.8, 0.5, 0.3], "the first frame's base stays");
        assert!(!second.stored_now);
        let stored = t.lib().read(|c| c.get_roll(roll.id)).unwrap();
        assert_eq!(stored.film_base_rgb, Some([0.8, 0.5, 0.3]));
        assert_eq!(stored.film_base_confidence, Some(0.9));
        assert!(!stored.film_base_uncertain());
        // Editing the roll keeps the base and its confidence.
        let edited = roll_update(t.lib(), roll.id, input("Renamed")).unwrap();
        assert_eq!(edited.film_base_confidence, Some(0.9));
    }

    #[test]
    fn a_base_set_by_hand_is_left_untouched_and_has_no_confidence() {
        let t = TempLib::new("ensure-manual");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        roll_set_film_base(t.lib(), roll.id, Some([0.7, 0.4, 0.2])).unwrap();
        let ensured = ensure_roll_base(t.lib(), roll.id, estimate([0.9, 0.9, 0.9], 0.95)).unwrap();
        assert_eq!(ensured.rgb, [0.7, 0.4, 0.2]);
        assert_eq!(ensured.confidence, None);
        assert!(!ensured.stored_now);

        // Picking by hand replaces an automatic base and drops its confidence.
        let auto = roll_create(t.lib(), input("Auto")).unwrap();
        ensure_roll_base(t.lib(), auto.id, estimate([0.8, 0.5, 0.3], 0.2)).unwrap();
        assert!(t
            .lib()
            .read(|c| c.get_roll(auto.id))
            .unwrap()
            .film_base_uncertain());
        let by_hand = roll_set_film_base(t.lib(), auto.id, Some([0.75, 0.5, 0.3])).unwrap();
        assert_eq!(by_hand.film_base_confidence, None);
        assert!(!by_hand.film_base_uncertain());
        // Clearing the base lets the next frame measure it again.
        roll_set_film_base(t.lib(), auto.id, None).unwrap();
        let again = ensure_roll_base(t.lib(), auto.id, estimate([0.6, 0.6, 0.6], 0.8)).unwrap();
        assert!(again.stored_now);
    }

    #[test]
    fn a_low_confidence_estimate_is_stored_and_flagged() {
        let t = TempLib::new("ensure-low");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let ensured = ensure_roll_base(t.lib(), roll.id, estimate([0.8, 0.5, 0.3], 0.2)).unwrap();
        assert!(ensured.stored_now);
        let stored = t.lib().read(|c| c.get_roll(roll.id)).unwrap();
        assert_eq!(stored.film_base_confidence, Some(0.2));
        assert!(stored.film_base_uncertain());
    }

    #[test]
    fn a_guess_gives_way_to_a_more_confident_estimate_and_a_confident_base_to_none() {
        let t = TempLib::new("ensure-replace");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        ensure_roll_base(t.lib(), roll.id, estimate([0.5, 0.4, 0.3], 0.4)).unwrap();

        let still = ensure_roll_base(t.lib(), roll.id, estimate([0.6, 0.4, 0.3], 0.3)).unwrap();
        assert_eq!(still.rgb, [0.5, 0.4, 0.3]);
        assert!(!still.stored_now && !still.replaced);

        let better = ensure_roll_base(t.lib(), roll.id, estimate([0.8, 0.5, 0.3], 0.7)).unwrap();
        assert_eq!(better.rgb, [0.8, 0.5, 0.3]);
        assert!(better.stored_now && better.replaced);
        let stored = t.lib().read(|c| c.get_roll(roll.id)).unwrap();
        assert!(!stored.film_base_uncertain());

        let after = ensure_roll_base(t.lib(), roll.id, estimate([0.1, 0.1, 0.1], 0.99)).unwrap();
        assert_eq!(
            after.rgb,
            [0.8, 0.5, 0.3],
            "a confident base is never replaced"
        );
        assert!(!after.replaced);
    }

    #[test]
    fn a_guess_is_improved_step_by_step_until_the_base_is_confident() {
        let t = TempLib::new("ensure-steps");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let confidences: Vec<_> = [0.0, 0.4, 0.3, 0.9]
            .into_iter()
            .map(|confidence| {
                ensure_roll_base(t.lib(), roll.id, estimate([0.5, 0.4, 0.3], confidence))
                    .unwrap()
                    .confidence
            })
            .collect();
        assert_eq!(confidences, [Some(0.0), Some(0.4), Some(0.4), Some(0.9)]);
    }

    #[test]
    fn a_recipe_made_by_a_newer_version_does_not_stop_the_base_being_replaced() {
        let t = TempLib::new("ensure-newer");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        ensure_roll_base(t.lib(), roll.id, estimate([0.05, 0.04, 0.03], 0.1)).unwrap();
        let readable = frame_with_files(t.lib(), roll.id, 1);
        let newer = frame_with_files(t.lib(), roll.id, 2);
        let mut recipe = Recipe::default();
        recipe.base.rgb = [0.05, 0.04, 0.03];
        t.lib()
            .write(|c| {
                c.save_recipe(readable.id, &recipe)?;
                let future = Recipe {
                    v: 99,
                    ..recipe.clone()
                };
                c.save_recipe(newer.id, &future)
            })
            .unwrap();

        let better = ensure_roll_base(t.lib(), roll.id, estimate([0.5, 0.4, 0.3], 0.9)).unwrap();
        assert!(better.replaced);
        assert_eq!(
            frames_following_roll_base(t.lib(), roll.id).unwrap(),
            [readable.id]
        );
        let moved = t.lib().read(|c| c.load_recipe(readable.id)).unwrap();
        assert_eq!(moved.unwrap().base.rgb, [0.5, 0.4, 0.3]);
    }

    #[test]
    fn bad_estimates_and_unknown_rolls_are_rejected() {
        let t = TempLib::new("ensure-bad");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        for bad in [
            estimate([0.0, 0.5, 0.3], 0.9),
            estimate([f32::NAN, 0.5, 0.3], 0.9),
            estimate([0.8, 0.5, 0.3], 1.5),
            estimate([0.8, 0.5, 0.3], f32::NAN),
        ] {
            let err = ensure_roll_base(t.lib(), roll.id, bad).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{bad:?}");
        }
        assert!(t
            .lib()
            .read(|c| c.get_roll(roll.id))
            .unwrap()
            .film_base_rgb
            .is_none());
        let err = ensure_roll_base(t.lib(), RollId::new(), estimate([0.8, 0.5, 0.3], 0.9));
        assert_eq!(err.unwrap_err().code, ErrorCode::NotFound);
    }

    #[test]
    fn the_base_can_be_measured_from_an_image() {
        use gtp_core::testing::synthetic::{self, Params};
        let t = TempLib::new("ensure-image");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let s = synthetic::negative(
            3,
            &Params {
                width: 300,
                height: 200,
                rebate: [20; 4],
                ..Params::default()
            },
        )
        .unwrap();
        let ensured = ensure_roll_base_from_image(t.lib(), roll.id, &s.image).unwrap();
        assert!(ensured.stored_now);
        for c in 0..3 {
            let truth = s.truth.base[c];
            assert!((ensured.rgb[c] - truth).abs() / truth < 0.02, "channel {c}");
        }
        assert!(ensured.confidence.is_some_and(|c| c > 0.5));
    }

    #[test]
    fn rolls_are_created_updated_and_listed() {
        let t = TempLib::new("rolls");
        let roll = roll_create(t.lib(), input("Autumn")).unwrap();
        assert_eq!(roll.iso_shot, Some(1600));
        let based = roll_set_film_base(t.lib(), roll.id, Some([0.8, 0.5, 0.3])).unwrap();

        let mut edit = input("Autumn walk");
        edit.camera = None;
        let updated = roll_update(t.lib(), roll.id, edit).unwrap();
        assert_eq!(updated.name, "Autumn walk");
        assert_eq!(updated.camera, None, "an update replaces every field");
        assert_eq!(
            updated.film_base_rgb, based.film_base_rgb,
            "the film base is kept"
        );
        assert_eq!(updated.created_at, roll.created_at);
        assert_eq!(roll_list(t.lib()).unwrap(), vec![updated]);

        let cleared = roll_set_film_base(t.lib(), roll.id, None).unwrap();
        assert!(cleared.film_base_rgb.is_none());
        for bad in [[0.0, 0.5, 0.3], [f32::NAN, 0.5, 0.3], [-1.0, 0.5, 0.3]] {
            let err = roll_set_film_base(t.lib(), roll.id, Some(bad)).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput);
        }
        let err = roll_update(t.lib(), RollId::new(), input("x")).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let err = roll_create(t.lib(), RollInput::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput, "a roll needs a name");
    }

    #[test]
    fn a_thumbnail_comes_back_as_its_bytes_or_not_found() {
        let t = TempLib::new("thumb-bytes");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let with = frame_with_files(t.lib(), roll.id, 1);
        assert_eq!(frame_thumbnail(t.lib(), with.id).unwrap(), b"jpg");
        let none = frame_thumbnail(t.lib(), FrameId::new()).unwrap_err();
        assert_eq!(none.code, ErrorCode::NotFound);
        // A file that is not a plausible thumbnail is refused rather than sent whole.
        let big = t.lib().resolve(&thumb_rel(with.id)).unwrap();
        std::fs::write(&big, vec![0u8; (MAX_THUMB_BYTES + 1) as usize]).unwrap();
        let err = frame_thumbnail(t.lib(), with.id).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
    }

    #[test]
    fn frames_page_with_totals_and_thumbnail_flags() {
        let t = TempLib::new("pages");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let with_files = frame_with_files(t.lib(), roll.id, 1);
        for i in 2..=5 {
            t.lib()
                .write(|c| {
                    c.insert_frame(&Frame {
                        id: FrameId::new(),
                        index_in_roll: i,
                        ..with_files.clone()
                    })
                })
                .unwrap();
        }
        let query = |page, page_size| FrameQuery {
            roll_id: Some(roll.id),
            flag: None,
            needs_export: false,
            page,
            page_size,
        };
        let first = frame_list(t.lib(), query(0, 2)).unwrap();
        assert_eq!(first.total, 5);
        assert_eq!(first.items.len(), 2);
        assert_eq!(first.items[0].id, with_files.id);
        assert!(first.items[0].has_thumb && !first.items[1].has_thumb);
        let last = frame_list(t.lib(), query(2, 2)).unwrap();
        assert_eq!(last.items.len(), 1);
        assert_eq!(last.items[0].index_in_roll, 5);
        for bad in [query(0, 0), query(0, MAX_PAGE_SIZE + 1), query(u32::MAX, 2)] {
            assert_eq!(
                frame_list(t.lib(), bad).unwrap_err().code,
                ErrorCode::InvalidInput
            );
        }
        let noted = frame_set_note(t.lib(), with_files.id, "  lighthouse ").unwrap();
        assert_eq!(noted.note, "lighthouse");
        assert_eq!(
            frame_get(t.lib(), with_files.id).unwrap().note,
            "lighthouse"
        );
    }

    #[test]
    fn frames_are_flagged_and_listed_by_flag() {
        let t = TempLib::new("flags");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let f1 = frame_with_files(t.lib(), roll.id, 1);
        let f2 = frame_with_files(t.lib(), roll.id, 2);
        let f3 = frame_with_files(t.lib(), roll.id, 3);
        let query = |flag| FrameQuery {
            roll_id: Some(roll.id),
            flag,
            needs_export: false,
            page: 0,
            page_size: 50,
        };

        let changed =
            frame_set_flag(t.lib(), &[f1.id, FrameId::new(), f3.id], FrameFlag::Pick).unwrap();
        let ids: Vec<FrameId> = changed.iter().map(|f| f.id).collect();
        assert_eq!(ids, vec![f1.id, f3.id], "unknown ids are skipped");
        assert!(changed.iter().all(|f| f.flag == FrameFlag::Pick));
        assert!(changed[0].has_thumb, "the summary is complete");
        frame_set_flag(t.lib(), &[f3.id], FrameFlag::Reject).unwrap();

        let ids_of = |flag| -> Vec<FrameId> {
            frame_list(t.lib(), query(flag))
                .unwrap()
                .items
                .iter()
                .map(|f| f.id)
                .collect()
        };
        assert_eq!(ids_of(None).len(), 3);
        assert_eq!(ids_of(Some(FrameFlag::Pick)), vec![f1.id]);
        assert_eq!(ids_of(Some(FrameFlag::Reject)), vec![f3.id]);
        assert_eq!(ids_of(Some(FrameFlag::None)), vec![f2.id]);
        let page = frame_list(t.lib(), query(Some(FrameFlag::Reject))).unwrap();
        assert_eq!(page.total, 1, "the total follows the filter");
        assert_eq!(page.items[0].flag, FrameFlag::Reject);

        assert_eq!(frame_get(t.lib(), f1.id).unwrap().flag, FrameFlag::Pick);
        frame_set_flag(t.lib(), &[f1.id, f3.id], FrameFlag::None).unwrap();
        assert_eq!(ids_of(Some(FrameFlag::None)).len(), 3);
    }

    #[test]
    fn a_frame_query_without_a_flag_still_parses() {
        let query: FrameQuery =
            serde_json::from_str(r#"{"roll_id":null,"page":0,"page_size":10}"#).unwrap();
        assert_eq!(query.flag, None);
        let query: FrameQuery =
            serde_json::from_str(r#"{"roll_id":null,"flag":"reject","page":0,"page_size":10}"#)
                .unwrap();
        assert_eq!(query.flag, Some(FrameFlag::Reject));
    }

    #[test]
    fn a_frame_query_without_needs_export_still_parses() {
        let query: FrameQuery =
            serde_json::from_str(r#"{"roll_id":null,"page":0,"page_size":10}"#).unwrap();
        assert!(!query.needs_export);
        let query: FrameQuery =
            serde_json::from_str(r#"{"roll_id":null,"needs_export":true,"page":0,"page_size":10}"#)
                .unwrap();
        assert!(query.needs_export);
    }

    #[test]
    fn an_export_then_a_recipe_save_makes_the_frame_need_an_export() {
        let t = TempLib::new("needs-export");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let exported = frame_with_files(t.lib(), roll.id, 1);
        let never = frame_with_files(t.lib(), roll.id, 2);
        let query = |needs_export| FrameQuery {
            roll_id: Some(roll.id),
            flag: None,
            needs_export,
            page: 0,
            page_size: 50,
        };
        let list = |needs_export| frame_list(t.lib(), query(needs_export)).unwrap();

        assert!(list(false).items.iter().all(|f| f.exported_at.is_none()));
        t.lib()
            .write(|c| c.log_export(exported.id, "tiff", "a.tif"))
            .unwrap();
        let page = list(false);
        assert!(page.items[0].exported_at.is_some(), "exported");
        assert!(page.items[1].exported_at.is_none(), "never exported");
        assert_eq!(list(true).total, 0, "exported and unchanged");

        // Flags and notes are not edits.
        frame_set_flag(t.lib(), &[exported.id], FrameFlag::Pick).unwrap();
        frame_set_note(t.lib(), exported.id, "note").unwrap();
        assert_eq!(list(true).total, 0);

        // The catalog stamps whole seconds, so let the next second begin before the edit.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        t.lib()
            .write(|c| c.save_recipe(exported.id, &Recipe::default()))
            .unwrap();
        t.lib()
            .write(|c| c.save_recipe(never.id, &Recipe::default()))
            .unwrap();
        let needing = list(true);
        assert_eq!(
            needing.total, 1,
            "an edited frame never exported is not listed"
        );
        assert_eq!(needing.items[0].id, exported.id);
        assert!(needing.items[0].edited_at > needing.items[0].exported_at);
        let flagged = frame_set_flag(t.lib(), &[exported.id], FrameFlag::None).unwrap();
        assert!(
            flagged[0].exported_at.is_some(),
            "the flag result carries it"
        );
    }

    #[test]
    fn flagging_is_refused_in_a_read_only_library() {
        let mut t = TempLib::new("flag-read-only");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let frame = frame_with_files(t.lib(), roll.id, 1);
        t.lib = None;
        set_schema_version(&t.dir.join(DB_FILE), SCHEMA_VERSION + 1);
        t.reopen();
        let err = frame_set_flag(t.lib(), &[frame.id], FrameFlag::Pick).unwrap_err();
        assert_eq!(err.code, ErrorCode::LibraryTooNew);
        assert_eq!(frame_get(t.lib(), frame.id).unwrap().flag, FrameFlag::None);
    }

    #[test]
    fn deleting_frames_removes_their_read_only_files_after_the_commit() {
        let t = TempLib::new("delete-frames");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let gone = frame_with_files(t.lib(), roll.id, 1);
        let kept = frame_with_files(t.lib(), roll.id, 2);
        let report = frame_delete(t.lib(), &[gone.id, FrameId::new()]).unwrap();
        assert_eq!(
            report,
            DeleteReport {
                frames_deleted: 1,
                files_left: vec![]
            }
        );
        assert!(!t
            .lib()
            .resolve(&originals_rel(roll.id, gone.id))
            .unwrap()
            .exists());
        assert!(!t.lib().resolve(&thumb_rel(gone.id)).unwrap().exists());
        assert!(t
            .lib()
            .resolve(&originals_rel(roll.id, kept.id))
            .unwrap()
            .exists());
        assert_eq!(
            frame_get(t.lib(), gone.id).unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn deleting_a_roll_removes_its_folder_and_thumbnails() {
        let t = TempLib::new("delete-roll");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let f1 = frame_with_files(t.lib(), roll.id, 1);
        let f2 = frame_with_files(t.lib(), roll.id, 2);
        let report = roll_delete(t.lib(), roll.id).unwrap();
        assert_eq!(report.frames_deleted, 2);
        assert!(report.files_left.is_empty(), "{:?}", report.files_left);
        let roll_dir = t
            .lib()
            .resolve(&Path::new(ORIGINALS_DIR).join(roll.id.to_string()));
        assert!(!roll_dir.unwrap().exists());
        for f in [f1, f2] {
            assert!(!t.lib().resolve(&thumb_rel(f.id)).unwrap().exists());
        }
        assert!(roll_list(t.lib()).unwrap().is_empty());
        assert_eq!(
            roll_delete(t.lib(), roll.id).unwrap_err().code,
            ErrorCode::NotFound
        );
    }

    #[test]
    fn a_failed_delete_leaves_every_file_in_place() {
        let mut t = TempLib::new("delete-fails");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let frame = frame_with_files(t.lib(), roll.id, 1);
        // A newer app version wrote the library: it reopens read-only and every write fails.
        t.lib = None;
        set_schema_version(&t.dir.join(DB_FILE), SCHEMA_VERSION + 1);
        t.reopen();
        let err = frame_delete(t.lib(), &[frame.id]).unwrap_err();
        assert_eq!(err.code, ErrorCode::LibraryTooNew);
        let err = roll_delete(t.lib(), roll.id).unwrap_err();
        assert_eq!(err.code, ErrorCode::LibraryTooNew);
        assert!(t
            .lib()
            .resolve(&originals_rel(roll.id, frame.id))
            .unwrap()
            .join("scan.tif")
            .exists());
        assert!(t.lib().resolve(&thumb_rel(frame.id)).unwrap().exists());
        assert_eq!(
            frame_get(t.lib(), frame.id).unwrap().id,
            frame.id,
            "reads still work"
        );
    }

    #[test]
    fn a_file_that_cannot_be_removed_is_reported() {
        let t = TempLib::new("files-left");
        let roll = roll_create(t.lib(), input("R")).unwrap();
        let frame = frame_with_files(t.lib(), roll.id, 1);
        let original = t
            .lib()
            .resolve(&originals_rel(roll.id, frame.id))
            .unwrap()
            .join("scan.tif");
        let _blocker = block_removal(&original);
        let report = frame_delete(t.lib(), &[frame.id]).unwrap();
        assert_eq!(report.frames_deleted, 1, "the rows are gone either way");
        assert!(
            report.files_left.iter().any(|f| f.ends_with("scan.tif")),
            "{:?}",
            report.files_left
        );
        drop(_blocker);
    }

    /// Keeps `file` from being deleted until the returned value is dropped.
    #[cfg(windows)]
    fn block_removal(file: &Path) -> std::fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        // Opened without FILE_SHARE_DELETE: nobody may delete it while it is open.
        std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1)
            .open(file)
            .unwrap()
    }

    /// Keeps `file` from being deleted until the returned value is dropped.
    #[cfg(unix)]
    fn block_removal(file: &Path) -> impl Drop {
        use std::os::unix::fs::PermissionsExt;
        struct Restore(PathBuf);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = std::fs::set_permissions(&self.0, std::fs::Permissions::from_mode(0o755));
            }
        }
        // Removing a file needs write permission on its folder.
        let dir = file.parent().unwrap().to_path_buf();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        Restore(dir)
    }

    /// Writes the schema version into the SQLite header (byte 60), as a newer app would.
    fn set_schema_version(db: &Path, version: u32) {
        use std::io::{Seek, SeekFrom, Write};
        let mut file = std::fs::OpenOptions::new().write(true).open(db).unwrap();
        file.seek(SeekFrom::Start(60)).unwrap();
        file.write_all(&version.to_be_bytes()).unwrap();
    }
}
