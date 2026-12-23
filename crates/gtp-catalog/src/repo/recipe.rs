//! The edit recipe of a frame, stored as versioned JSON and migrated when read.

use rusqlite::{params, OptionalExtension, Transaction};

use gtp_core::recipe::{BaseSource, BASE_MAX, BASE_MIN};
use gtp_core::{migrate, AppError, ErrorCode, FrameId, Recipe, RollId};

use super::{not_found, parse_col, NOW};
use crate::db::db_error;
use crate::Catalog;

/// Writes one recipe and stamps the frame's `edited_at`, inside the caller's transaction.
fn save_in(tx: &Transaction<'_>, frame: FrameId, recipe: &Recipe) -> Result<(), AppError> {
    let json = serde_json::to_string(recipe).map_err(|err| {
        AppError::new(ErrorCode::Internal, "The edit could not be saved.")
            .with_details(err.to_string())
    })?;
    let changed = tx
        .execute(
            &format!("UPDATE frame SET edited_at = {NOW} WHERE id = ?1"),
            [frame.to_string()],
        )
        .map_err(db_error)?;
    if changed == 0 {
        return Err(not_found("frame", frame));
    }
    tx.execute(
        &format!(
            "INSERT INTO recipe(frame_id, schema_v, json, updated_at) VALUES (?1, ?2, ?3, {NOW})
             ON CONFLICT(frame_id) DO UPDATE SET schema_v = excluded.schema_v,
             json = excluded.json, updated_at = excluded.updated_at"
        ),
        params![frame.to_string(), recipe.v, json],
    )
    .map_err(db_error)?;
    Ok(())
}

/// Replaces the stored recipe of a frame that has one, leaving `edited_at` alone.
fn update_in(tx: &Transaction<'_>, frame: FrameId, recipe: &Recipe) -> Result<(), AppError> {
    let json = serde_json::to_string(recipe).map_err(|err| {
        AppError::new(ErrorCode::Internal, "The recipe could not be saved.")
            .with_details(err.to_string())
    })?;
    tx.execute(
        &format!(
            "UPDATE recipe SET schema_v = ?2, json = ?3, updated_at = {NOW} WHERE frame_id = ?1"
        ),
        params![frame.to_string(), recipe.v, json],
    )
    .map_err(db_error)?;
    Ok(())
}

/// What [`move_recipes_to_base`] did besides moving points.
#[derive(Default)]
pub(super) struct Moved {
    /// The frames whose recipe could not be read (made by a newer version), with the reason.
    pub(super) skipped: Vec<(FrameId, AppError)>,
    /// With no `from`: the bases recipes were moved from, each once.
    pub(super) from: Vec<[f32; 3]>,
}

/// Moves the black and white points of every frame of `roll` that takes its base from the roll, as
/// the roll's base goes from `from` to `to` (ADR 0024), inside the caller's transaction. With no
/// `from` (the roll had no base) each recipe is moved from the base it carries, which it was shown
/// on, unless nothing was ever fitted to it (ADR 0026).
pub(super) fn move_recipes_to_base(
    tx: &Transaction<'_>,
    roll: RollId,
    from: Option<[f32; 3]>,
    to: [f32; 3],
) -> Result<Moved, AppError> {
    let stored: Vec<(FrameId, String)> = tx
        .prepare(
            "SELECT recipe.frame_id, recipe.json FROM recipe
             JOIN frame ON frame.id = recipe.frame_id WHERE frame.roll_id = ?1",
        )
        .map_err(db_error)?
        .query_map([roll.to_string()], |row| {
            Ok((parse_col(row, 0)?, row.get(1)?))
        })
        .map_err(db_error)?
        .collect::<Result<_, _>>()
        .map_err(db_error)?;
    let mut moved = Moved::default();
    for (frame, json) in stored {
        match migrate(&json) {
            Ok(mut recipe) if recipe.base.source == BaseSource::Roll => {
                match from {
                    Some(from) => recipe.move_to_base(from, to),
                    None if recipe.never_fitted() || recipe.base.rgb == to => continue,
                    None => {
                        let own = recipe.base.rgb;
                        if !moved.from.contains(&own) {
                            moved.from.push(own);
                        }
                        recipe.move_to_base(own, to);
                    }
                }
                update_in(tx, frame, &recipe)?;
            }
            // A base sampled for the frame itself does not change with the roll's.
            Ok(_) => {}
            Err(err) => moved.skipped.push((frame, err)),
        }
    }
    Ok(moved)
}

impl Catalog {
    /// Moves a recipe that is still fitted to a film base the roll has since replaced (by a surer
    /// measurement or by hand), as the stored recipes of the roll were moved; true when it did. For
    /// a recipe that comes from outside the catalog: an open edit, an undo step or a preset. A
    /// recipe with a base of its own, or fitted to any other base, is left alone, and so is one
    /// with the default base and points, which were never fitted (an all-black frame can give the
    /// roll that same base as a guess). Only the writer knows what was replaced.
    pub fn follow_replaced_base(&self, roll: RollId, recipe: &mut Recipe) -> bool {
        if recipe.base.source != BaseSource::Roll || recipe.never_fitted() {
            return false;
        }
        let Some((from, to)) = self.replaced_bases.replacement(roll, recipe.base.rgb) else {
            return false;
        };
        recipe.move_to_base(from, to);
        true
    }

    /// Makes a recipe of a frame of `roll` that takes its base from the roll carry the base its
    /// points are meant for: it is moved when it is behind a replacement
    /// ([`Catalog::follow_replaced_base`]) and only then given the roll's base of now. The order
    /// matters, since the old base on a recipe is the only sign that it is behind. Points fitted to
    /// any other base (picked, set by hand, of another roll) stay as they are. For every recipe
    /// that comes from outside the catalog or goes to the screen; true when it was moved.
    pub fn follow_roll_base(&self, roll: RollId, recipe: &mut Recipe) -> Result<bool, AppError> {
        let moved = self.follow_replaced_base(roll, recipe);
        if recipe.base.source == BaseSource::Roll && !recipe.never_fitted() {
            if let Some(rgb) = self.get_roll(roll)?.film_base_rgb {
                recipe.base.rgb = rgb.map(|v| v.clamp(BASE_MIN, BASE_MAX));
            }
        }
        Ok(moved)
    }

    /// Saves a frame's recipe and stamps the frame's `edited_at`.
    pub fn save_recipe(&mut self, frame: FrameId, recipe: &Recipe) -> Result<(), AppError> {
        let tx = self.conn.transaction().map_err(db_error)?;
        save_in(&tx, frame, recipe)?;
        tx.commit().map_err(db_error)
    }

    /// Replaces the recipe a frame already has with `recipe`, but only while the stored one is still
    /// `expected`, and without stamping `edited_at`: for a recipe the app changed by itself (it was
    /// fitted to the roll's film type), which is not an edit by the user. Returns `false`, changing
    /// nothing, when the stored recipe is no longer `expected` (the user saved an edit since it was
    /// read), so that edit is never overwritten. A frame without a recipe is `NotFound`.
    pub fn replace_recipe_if_unchanged(
        &mut self,
        frame: FrameId,
        expected: &Recipe,
        recipe: &Recipe,
    ) -> Result<bool, AppError> {
        let json = serde_json::to_string(recipe).map_err(|err| {
            AppError::new(ErrorCode::Internal, "The recipe could not be saved.")
                .with_details(err.to_string())
        })?;
        let tx = self.conn.transaction().map_err(db_error)?;
        let stored: Option<String> = tx
            .query_row(
                "SELECT json FROM recipe WHERE frame_id = ?1",
                [frame.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        let Some(stored) = stored else {
            return Err(not_found("recipe", frame));
        };
        if migrate(&stored)? != *expected {
            return Ok(false);
        }
        tx.execute(
            &format!(
                "UPDATE recipe SET schema_v = ?2, json = ?3, updated_at = {NOW}
                 WHERE frame_id = ?1"
            ),
            params![frame.to_string(), recipe.v, json],
        )
        .map_err(db_error)?;
        tx.commit().map_err(db_error)?;
        Ok(true)
    }

    /// Saves several frames' recipes in one transaction: an unknown frame saves none of them.
    pub fn save_recipes(&mut self, items: &[(FrameId, Recipe)]) -> Result<(), AppError> {
        let tx = self.conn.transaction().map_err(db_error)?;
        for (frame, recipe) in items {
            save_in(&tx, *frame, recipe)?;
        }
        tx.commit().map_err(db_error)
    }

    /// Writes the colour axes `[red_cyan, green_magenta, blue_yellow]` into the recipes of those of
    /// `frames` that were never edited by the user (`edited_at` empty), leaving the rest of each
    /// recipe and `edited_at` as they are: the automatic recipe changes, the frame does not count
    /// as edited. Returns the frames whose recipe changed. One transaction.
    pub fn set_unedited_color_axes(
        &mut self,
        frames: &[FrameId],
        axes: [f32; 3],
    ) -> Result<Vec<FrameId>, AppError> {
        let tx = self.conn.transaction().map_err(db_error)?;
        let mut changed = Vec::new();
        for frame in frames {
            let found: Option<String> = tx
                .query_row(
                    "SELECT recipe.json FROM recipe JOIN frame ON frame.id = recipe.frame_id
                     WHERE recipe.frame_id = ?1 AND frame.edited_at IS NULL",
                    [frame.to_string()],
                    |row| row.get(0),
                )
                .optional()
                .map_err(db_error)?;
            let Some(json) = found else { continue };
            let mut recipe = migrate(&json)?;
            let current = [
                recipe.color.red_cyan,
                recipe.color.green_magenta,
                recipe.color.blue_yellow,
            ];
            if current == axes {
                continue;
            }
            [
                recipe.color.red_cyan,
                recipe.color.green_magenta,
                recipe.color.blue_yellow,
            ] = axes;
            let json = serde_json::to_string(&recipe).map_err(|err| {
                AppError::new(
                    ErrorCode::Internal,
                    "The colour balance could not be saved.",
                )
                .with_details(err.to_string())
            })?;
            tx.execute(
                &format!(
                    "UPDATE recipe SET schema_v = ?2, json = ?3, updated_at = {NOW}
                     WHERE frame_id = ?1"
                ),
                params![frame.to_string(), recipe.v, json],
            )
            .map_err(db_error)?;
            changed.push(*frame);
        }
        tx.commit().map_err(db_error)?;
        Ok(changed)
    }

    /// The frame's recipe, migrated to the current version; `None` when it was never edited.
    pub fn load_recipe(&self, frame: FrameId) -> Result<Option<Recipe>, AppError> {
        let json: Option<String> = self
            .conn
            .query_row(
                "SELECT json FROM recipe WHERE frame_id = ?1",
                [frame.to_string()],
                |row| row.get(0),
            )
            .optional()
            .map_err(db_error)?;
        json.as_deref().map(migrate).transpose()
    }
}
