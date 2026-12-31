//! Rolls. Changing a roll rewrites the search text of all its frames.

use rusqlite::{params, OptionalExtension, Row, TransactionBehavior};

use gtp_core::model::{check_iso, check_shot_range, FILM_BASE_MIN_CONFIDENCE};
use gtp_core::{
    AppError, BaseChange, ExposureInfo, FilmFormat, FilmType, FrameId, FrameSize, Roll, RollId,
};

use super::recipe::move_recipes_to_base;
use super::{check_len, clean_name, clean_optional, not_found, parse_col, MAX_NOTE_CHARS, NOW};
use crate::db::db_error;
use crate::{fts, Catalog};

const COLUMNS: &str = "id, name, film_stock, format, camera, iso_box, iso_shot, shot_from, shot_to,
    notes, film_base_r, film_base_g, film_base_b, created_at, film_base_confidence,
    frame_w, frame_h, frame_samples, film_type";

/// [`COLUMNS`] and whether the roll has a flat field, for reading a roll (not for writing one).
const SELECT_COLUMNS: &str =
    "id, name, film_stock, format, camera, iso_box, iso_shot, shot_from, shot_to,
    notes, film_base_r, film_base_g, film_base_b, created_at, film_base_confidence,
    frame_w, frame_h, frame_samples,
    EXISTS(SELECT 1 FROM flat_field WHERE flat_field.roll_id = roll.id),
    balance_red_cyan, balance_green_magenta, balance_blue_yellow,
    (SELECT exposure FROM flat_field WHERE flat_field.roll_id = roll.id),
    film_type";

fn read(row: &Row<'_>) -> rusqlite::Result<Roll> {
    let base: [Option<f32>; 3] = [row.get(10)?, row.get(11)?, row.get(12)?];
    Ok(Roll {
        id: parse_col(row, 0)?,
        name: row.get(1)?,
        film_stock: row.get(2)?,
        format: FilmFormat::parse(&row.get::<_, String>(3)?).unwrap_or_default(),
        film_type: FilmType::parse(&row.get::<_, String>(23)?).unwrap_or_default(),
        camera: row.get(4)?,
        iso_box: row.get(5)?,
        iso_shot: row.get(6)?,
        shot_from: row.get(7)?,
        shot_to: row.get(8)?,
        notes: row.get(9)?,
        film_base_rgb: match base {
            [Some(r), Some(g), Some(b)] => Some([r, g, b]),
            _ => None,
        },
        film_base_confidence: row.get(14)?,
        frame_size: match (row.get(15)?, row.get(16)?) {
            (Some(w), Some(h)) => Some(FrameSize {
                w,
                h,
                samples: row.get::<_, Option<u32>>(17)?.unwrap_or(0),
            }),
            _ => None,
        },
        has_flat_field: row.get::<_, i64>(18)? != 0,
        color_balance: match [row.get(19)?, row.get(20)?, row.get(21)?] {
            [Some(r), Some(g), Some(b)] => Some([r, g, b]),
            _ => None,
        },
        flat_field_f_number: row
            .get::<_, Option<String>>(22)?
            .and_then(|json| serde_json::from_str::<ExposureInfo>(&json).ok())
            .and_then(|exposure| exposure.f_number),
        created_at: row.get(13)?,
    })
}

/// A film base must be three finite values above 0, a confidence a number from 0 to 1, and a
/// confidence only makes sense with a base.
fn check_base(rgb: Option<[f32; 3]>, confidence: Option<f32>) -> Result<(), AppError> {
    let bad = |message: &str, details: String| {
        AppError::new(gtp_core::ErrorCode::InvalidInput, message.to_owned()).with_details(details)
    };
    if let Some(rgb) = rgb {
        if !rgb.iter().all(|v| v.is_finite() && *v > 0.0) {
            return Err(bad(
                "A film base needs three values above 0.",
                format!("{rgb:?}"),
            ));
        }
    }
    match confidence {
        Some(c) if !(0.0..=1.0).contains(&c) => Err(bad(
            "The film base confidence must be between 0 and 1.",
            format!("{c}"),
        )),
        Some(_) if rgb.is_none() => Err(bad(
            "A film base confidence needs a film base.",
            String::new(),
        )),
        _ => Ok(()),
    }
}

/// The roll with its texts trimmed and every field checked.
fn validated(roll: &Roll) -> Result<Roll, AppError> {
    check_base(roll.film_base_rgb, roll.film_base_confidence)?;
    if roll.frame_size.is_some_and(|s| !s.is_valid()) {
        return Err(AppError::new(
            gtp_core::ErrorCode::InvalidInput,
            "A frame size needs two fractions above 0 and at most 1.",
        ));
    }
    check_iso(roll.iso_box)?;
    check_iso(roll.iso_shot)?;
    let shot_from = clean_optional(roll.shot_from.as_deref(), "start date")?;
    let shot_to = clean_optional(roll.shot_to.as_deref(), "end date")?;
    check_shot_range(shot_from.as_deref(), shot_to.as_deref())?;
    let notes = roll.notes.trim().to_owned();
    check_len(&notes, MAX_NOTE_CHARS, "note")?;
    Ok(Roll {
        name: clean_name(&roll.name, "roll")?,
        film_stock: clean_optional(roll.film_stock.as_deref(), "film name")?,
        camera: clean_optional(roll.camera.as_deref(), "camera name")?,
        shot_from,
        shot_to,
        notes,
        ..roll.clone()
    })
}

/// The roll after a base was offered, what happened to its base, and the frames whose recipe could
/// not be read with the reason.
type BaseReport = (Roll, BaseChange, Vec<(FrameId, AppError)>);

impl Catalog {
    /// Adds a roll; `created_at` is set by the catalog. Returns the stored roll.
    pub fn insert_roll(&mut self, roll: &Roll) -> Result<Roll, AppError> {
        let r = validated(roll)?;
        let base = r.film_base_rgb.map_or([None; 3], |b| b.map(Some));
        self.conn
            .execute(
                &format!(
                    "INSERT INTO roll({COLUMNS}) VALUES
                     (?1, ?2, ?3, ?14, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, {NOW}, ?13, ?15, ?16, ?17, ?18)"
                ),
                params![
                    r.id.to_string(),
                    r.name,
                    r.film_stock,
                    r.camera,
                    r.iso_box,
                    r.iso_shot,
                    r.shot_from,
                    r.shot_to,
                    r.notes,
                    base[0],
                    base[1],
                    base[2],
                    r.film_base_confidence,
                    r.format.as_str(),
                    r.frame_size.map(|s| s.w),
                    r.frame_size.map(|s| s.h),
                    r.frame_size.map(|s| s.samples),
                    r.film_type.as_str()
                ],
            )
            .map_err(db_error)?;
        self.get_roll(r.id)
    }

    /// Stores `rgb` as the roll's film base when the roll has none yet, or when its base is an
    /// automatic one of low confidence (below [`FILM_BASE_MIN_CONFIDENCE`]) and this one is more
    /// confident. A base set by hand (no confidence) or a confident one is never overwritten.
    /// Returns the roll as stored and what happened.
    ///
    /// When a base is replaced, every frame of the roll whose recipe takes the base from the roll
    /// gets its black and white points moved with it, so it looks as before (ADR 0024). Those
    /// frames are not marked edited. All of this is one transaction, so two imports racing each
    /// other cannot leave a frame behind.
    pub fn improve_roll_film_base(
        &mut self,
        id: RollId,
        rgb: [f32; 3],
        confidence: Option<f32>,
    ) -> Result<(Roll, BaseChange), AppError> {
        let (roll, change, _) = self.improve_roll_film_base_reporting(id, rgb, confidence)?;
        Ok((roll, change))
    }

    /// [`Catalog::improve_roll_film_base`], also giving the frames whose recipe could not be read
    /// (made by a newer version) and so was left as it is, with the reason.
    pub fn improve_roll_film_base_reporting(
        &mut self,
        id: RollId,
        rgb: [f32; 3],
        confidence: Option<f32>,
    ) -> Result<BaseReport, AppError> {
        check_base(Some(rgb), confidence)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let before = tx
            .query_row(
                &format!("SELECT {SELECT_COLUMNS} FROM roll WHERE id = ?1"),
                [id.to_string()],
                read,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| not_found("roll", id))?;
        let change = match (before.film_base_rgb, before.film_base_confidence) {
            (None, _) => BaseChange::Set,
            (Some(_), Some(stored))
                if stored < FILM_BASE_MIN_CONFIDENCE
                    && confidence.is_some_and(|new| new > stored) =>
            {
                BaseChange::Replaced
            }
            _ => BaseChange::Kept,
        };
        if change != BaseChange::Kept {
            tx.execute(
                "UPDATE roll SET film_base_r = ?2, film_base_g = ?3, film_base_b = ?4,
                 film_base_confidence = ?5 WHERE id = ?1",
                params![id.to_string(), rgb[0], rgb[1], rgb[2], confidence],
            )
            .map_err(db_error)?;
        }
        let replaced = before
            .film_base_rgb
            .filter(|_| change == BaseChange::Replaced);
        let skipped = match replaced {
            Some(old) => move_recipes_to_base(&tx, id, Some(old), rgb)?.skipped,
            None => Vec::new(),
        };
        tx.commit().map_err(db_error)?;
        match replaced {
            Some(old) => self.replaced_bases.record(id, old, rgb),
            None if change == BaseChange::Set => self.replaced_bases.in_use(id, rgb),
            None => {}
        }
        Ok((self.get_roll(id)?, change, skipped))
    }

    /// Stores `axes` (red-cyan, green-magenta, blue-yellow) as the roll's colour balance when it has
    /// none; a stored one is never overwritten. Returns the roll as stored and whether this call
    /// stored it. The check and the write are one statement. `update_roll` leaves the balance alone,
    /// so editing a roll's details never loses it.
    ///
    /// Nothing in the app calls this since P-48 (ADR 0035): balances stored before stay in the
    /// library, unused. It remains for the tests, which put such a balance on a roll.
    pub fn store_roll_color_balance(
        &mut self,
        id: RollId,
        axes: [f32; 3],
    ) -> Result<(Roll, bool), AppError> {
        let limit = gtp_core::recipe::SLIDER_MAX;
        if !axes.iter().all(|v| v.is_finite() && v.abs() <= limit) {
            return Err(AppError::new(
                gtp_core::ErrorCode::InvalidInput,
                "A colour balance needs three values within the colour sliders' range.",
            )
            .with_details(format!("{axes:?}")));
        }
        self.get_roll(id)?;
        let changed = self
            .conn
            .execute(
                "UPDATE roll SET balance_red_cyan = ?2, balance_green_magenta = ?3,
                 balance_blue_yellow = ?4
                 WHERE id = ?1 AND (balance_red_cyan IS NULL OR balance_green_magenta IS NULL
                                    OR balance_blue_yellow IS NULL)",
                params![id.to_string(), axes[0], axes[1], axes[2]],
            )
            .map_err(db_error)?;
        Ok((self.get_roll(id)?, changed > 0))
    }

    /// Teaches the roll's frame size one more measured frame (width and height as fractions of the
    /// image): the first measurement sets the size, later ones average into it, and a size set by
    /// hand is left alone. Returns the roll as stored.
    pub fn record_frame_measurement(
        &mut self,
        id: RollId,
        measured: [f32; 2],
    ) -> Result<Roll, AppError> {
        let first = FrameSize {
            w: measured[0],
            h: measured[1],
            samples: 1,
        };
        if !first.is_valid() {
            return Err(AppError::new(
                gtp_core::ErrorCode::InvalidInput,
                "A frame size needs two fractions above 0 and at most 1.",
            ));
        }
        let tx = self.conn.transaction().map_err(db_error)?;
        let current = tx
            .query_row(
                &format!("SELECT {SELECT_COLUMNS} FROM roll WHERE id = ?1"),
                [id.to_string()],
                read,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| not_found("roll", id))?;
        let size = current
            .frame_size
            .map_or(first, |s| s.with_measurement(measured));
        if current.frame_size != Some(size) {
            tx.execute(
                "UPDATE roll SET frame_w = ?2, frame_h = ?3, frame_samples = ?4 WHERE id = ?1",
                params![id.to_string(), size.w, size.h, size.samples],
            )
            .map_err(db_error)?;
        }
        tx.commit().map_err(db_error)?;
        self.get_roll(id)
    }

    /// Replaces the editable fields of a roll (everything but `id` and `created_at`).
    pub fn update_roll(&mut self, roll: &Roll) -> Result<Roll, AppError> {
        let r = validated(roll)?;
        let base = r.film_base_rgb.map_or([None; 3], |b| b.map(Some));
        let tx = self.conn.transaction().map_err(db_error)?;
        let changed = tx
            .execute(
                "UPDATE roll SET name = ?2, film_stock = ?3, camera = ?4, iso_box = ?5,
                 iso_shot = ?6, shot_from = ?7, shot_to = ?8, notes = ?9,
                 film_base_r = ?10, film_base_g = ?11, film_base_b = ?12,
                 film_base_confidence = ?13, format = ?14, frame_w = ?15, frame_h = ?16,
                 frame_samples = ?17, film_type = ?18 WHERE id = ?1",
                params![
                    r.id.to_string(),
                    r.name,
                    r.film_stock,
                    r.camera,
                    r.iso_box,
                    r.iso_shot,
                    r.shot_from,
                    r.shot_to,
                    r.notes,
                    base[0],
                    base[1],
                    base[2],
                    r.film_base_confidence,
                    r.format.as_str(),
                    r.frame_size.map(|s| s.w),
                    r.frame_size.map(|s| s.h),
                    r.frame_size.map(|s| s.samples),
                    r.film_type.as_str()
                ],
            )
            .map_err(db_error)?;
        if changed == 0 {
            return Err(not_found("roll", r.id));
        }
        fts::refresh_roll(&tx, r.id)?;
        tx.commit().map_err(db_error)?;
        if let Some(rgb) = r.film_base_rgb {
            self.replaced_bases.in_use(r.id, rgb);
        }
        self.get_roll(r.id)
    }

    /// Sets the roll's film base by hand, or clears it with `None`; a base set by hand has no
    /// confidence. Every frame of the roll whose recipe takes the base from the roll gets its black
    /// and white points moved to the new one, in the same transaction, so it looks as before (ADR
    /// 0026); those frames are not marked edited. They are moved from the base the roll had, or,
    /// when it had none, each from the base its recipe carries. What was replaced is remembered,
    /// so that held edits, undo steps and presets are moved too. Clearing moves nothing. Returns
    /// the roll as stored and the frames whose recipe could not be read (made by a newer version),
    /// with the reason.
    pub fn set_roll_film_base_by_hand(
        &mut self,
        id: RollId,
        rgb: Option<[f32; 3]>,
    ) -> Result<(Roll, Vec<(FrameId, AppError)>), AppError> {
        check_base(rgb, None)?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(db_error)?;
        let before = tx
            .query_row(
                &format!("SELECT {SELECT_COLUMNS} FROM roll WHERE id = ?1"),
                [id.to_string()],
                read,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| not_found("roll", id))?;
        let channels = rgb.map_or([None; 3], |b| b.map(Some));
        tx.execute(
            "UPDATE roll SET film_base_r = ?2, film_base_g = ?3, film_base_b = ?4,
             film_base_confidence = NULL WHERE id = ?1",
            params![id.to_string(), channels[0], channels[1], channels[2]],
        )
        .map_err(db_error)?;
        let moved = match rgb {
            Some(new) => move_recipes_to_base(&tx, id, before.film_base_rgb, new)?,
            None => Default::default(),
        };
        tx.commit().map_err(db_error)?;
        if let Some(new) = rgb {
            match before.film_base_rgb {
                Some(old) => self.replaced_bases.record(id, old, new),
                None => {
                    for old in moved.from {
                        self.replaced_bases.record(id, old, new);
                    }
                    self.replaced_bases.in_use(id, new);
                }
            }
        }
        Ok((self.get_roll(id)?, moved.skipped))
    }

    pub fn get_roll(&self, id: RollId) -> Result<Roll, AppError> {
        self.conn
            .query_row(
                &format!("SELECT {SELECT_COLUMNS} FROM roll WHERE id = ?1"),
                [id.to_string()],
                read,
            )
            .optional()
            .map_err(db_error)?
            .ok_or_else(|| not_found("roll", id))
    }

    /// All rolls, newest first.
    pub fn list_rolls(&self) -> Result<Vec<Roll>, AppError> {
        let mut stmt = self
            .conn
            .prepare(&format!(
                "SELECT {SELECT_COLUMNS} FROM roll ORDER BY created_at DESC, rowid DESC"
            ))
            .map_err(db_error)?;
        let rolls = stmt
            .query_map([], read)
            .map_err(db_error)?
            .collect::<Result<_, _>>()
            .map_err(db_error);
        rolls
    }

    /// Deletes a roll with its frames, sources, recipes and tag links.
    pub fn delete_roll(&mut self, id: RollId) -> Result<(), AppError> {
        let tx = self.conn.transaction().map_err(db_error)?;
        fts::forget_roll(&tx, id)?;
        let deleted = tx
            .execute("DELETE FROM roll WHERE id = ?1", [id.to_string()])
            .map_err(db_error)?;
        if deleted == 0 {
            return Err(not_found("roll", id));
        }
        tx.commit().map_err(db_error)
    }
}
