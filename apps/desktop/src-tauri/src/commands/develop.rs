//! Develop commands over the open library (thin: parse, call the service).

use std::sync::Arc;

use gtp_app::services::develop::{self, DevelopAnalysis, DevelopInfo, LevelsPoint};
use gtp_app::AppContext;
use gtp_core::recipe::{Base, Color, Crop, Invert};
use gtp_core::{FrameId, Look, Recipe, RecipeField};
use tauri::State;

use crate::error::CmdResult;
use crate::sink::EventsState;

/// Opens a frame for editing: decodes its original into the proxy cache and returns its size, saved
/// recipe and the roll's film base.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_open(ctx: State<'_, AppContext>, frame_id: FrameId) -> CmdResult<DevelopInfo> {
    ctx.develop().open(&*ctx.library()?, frame_id)
}

/// Drops the full-size picture the detail view keeps (the proxy cache stays). The Develop view
/// calls it when it is left. Harmless with nothing cached.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_release_detail(ctx: State<'_, AppContext>) -> CmdResult<()> {
    ctx.develop().release_detail();
    Ok(())
}

/// Finds the frame, film base and levels of a frame, and the recipe they make. With `base` (three
/// linear scan values above 0, such as one picked on the rebate) the levels are fitted to that base
/// instead of the roll's or a measured one. The automatic recipe carries the tone curve of `look`,
/// or of the Starting look setting when none is given.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_analyze(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    base: Option<[f32; 3]>,
    look: Option<Look>,
) -> CmdResult<DevelopAnalysis> {
    let look = look.unwrap_or(ctx.settings().get().starting_look);
    ctx.develop()
        .analyze_with_look(&*ctx.library()?, frame_id, base, look)
}

/// The film base from an area of the scan: the per-channel median, in linear scan values.
/// `region` is in fractions of the whole scan (x, y, width, height, each 0 to 1), as a click on the
/// rebate, or a box dragged over it, gives when the picture shows the whole scan.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_sample_base(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    region: Crop,
) -> CmdResult<[f32; 3]> {
    ctx.develop()
        .sample_base(&*ctx.library()?, frame_id, region)
}

/// The recipe's levels with the white or black point set from an area of the frame, for the
/// pickers: the density of the area's median, per channel. `region` is in fractions of the cropped
/// frame as shown without straighten, turns or flips; the base and crop are the recipe's.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_sample_levels(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    recipe: Recipe,
    region: Crop,
    point: LevelsPoint,
) -> CmdResult<Invert> {
    ctx.develop()
        .sample_levels(&*ctx.library()?, frame_id, &recipe, region, point)
}

/// The recipe's colour settings with the three colour axes set so that an area of the frame becomes
/// neutral, for the neutral picker. `region` is in fractions of the cropped frame as shown without
/// straighten, turns or flips; the area is measured after the Invert stage with the recipe's base,
/// crop and levels. The other colour settings are kept.
#[tauri::command(async)]
#[specta::specta]
pub fn develop_sample_neutral(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    recipe: Recipe,
    region: Crop,
) -> CmdResult<Color> {
    ctx.develop()
        .sample_neutral(&*ctx.library()?, frame_id, &recipe, region)
}

/// A preview of the frame with `recipe`, as raw bytes, not JSON: a 16-byte little-endian header
/// (`seq` u64, `width` u32, `height` u32) then RGBA8 sRGB pixels. A request superseded by a newer
/// `seq` for the same frame is `Cancelled`. Not in the typed bindings (see `ipc::RAW_COMMANDS`).
#[tauri::command(async)]
pub fn develop_render(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    recipe: Recipe,
    max_edge: u32,
    seq: u64,
) -> CmdResult<tauri::ipc::Response> {
    let bytes = ctx
        .develop()
        .render(&*ctx.library()?, frame_id, &recipe, max_edge, seq)?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// A region of the frame at full size, as raw bytes: the picture rendered as a full-size export
/// renders it (output sharpening included), cut to `region` (fractions of the whole picture, at
/// most 4096 pixels a side). A 32-byte little-endian header (`seq` u64, region `width` and
/// `height` u32, region origin `x` and `y` u32, full picture `width` and `height` u32) is followed
/// by RGBA8 sRGB pixels. A request superseded by a newer `seq` for the same frame is `Cancelled`.
/// Not in the typed bindings (see `ipc::RAW_COMMANDS`).
#[tauri::command(async)]
pub fn develop_render_detail(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    recipe: Recipe,
    region: Crop,
    seq: u64,
) -> CmdResult<tauri::ipc::Response> {
    let bytes = ctx
        .develop()
        .render_detail(&*ctx.library()?, frame_id, &recipe, region, seq)?;
    Ok(tauri::ipc::Response::new(bytes))
}

/// Saves a frame's recipe, clamped into range, and marks the frame edited. Returns the recipe as
/// stored. A recipe that could not be rendered (a tone curve with a single point) is refused.
#[tauri::command(async)]
#[specta::specta]
pub fn recipe_save(
    ctx: State<'_, AppContext>,
    events: State<'_, EventsState>,
    frame_id: FrameId,
    recipe: Recipe,
) -> CmdResult<Recipe> {
    let stored = develop::save_recipe(&*ctx.library()?, frame_id, recipe)?;
    events.0.library_changed(None);
    // The thumbnail follows in the background; this does not wait for it.
    ctx.regenerate_thumbnails(Arc::clone(&events.0), vec![frame_id])?;
    Ok(stored)
}

/// Copies the chosen groups of settings from the source frame's recipe onto the frames, all or
/// nothing. Whatever else a target has is kept.
#[tauri::command(async)]
#[specta::specta]
pub fn recipe_apply_to(
    ctx: State<'_, AppContext>,
    events: State<'_, EventsState>,
    frame_ids: Vec<FrameId>,
    source: FrameId,
    fields: Vec<RecipeField>,
) -> CmdResult<()> {
    develop::apply_recipe_to(&*ctx.library()?, &frame_ids, source, &fields)?;
    events.0.library_changed(None);
    let targets = frame_ids.into_iter().filter(|id| *id != source).collect();
    ctx.regenerate_thumbnails(Arc::clone(&events.0), targets)?;
    Ok(())
}

/// Copies the chosen groups of settings from a saved preset's recipe onto the frames, all or
/// nothing, like `recipe_apply_to` but with no source frame: every listed frame is a target.
#[tauri::command(async)]
#[specta::specta]
pub fn recipe_apply_values_to(
    ctx: State<'_, AppContext>,
    events: State<'_, EventsState>,
    frame_ids: Vec<FrameId>,
    recipe: Recipe,
    fields: Vec<RecipeField>,
) -> CmdResult<()> {
    develop::apply_recipe_values_to(&*ctx.library()?, &frame_ids, &recipe, &fields)?;
    events.0.library_changed(None);
    ctx.regenerate_thumbnails(Arc::clone(&events.0), frame_ids)?;
    Ok(())
}

/// `target` with the chosen groups of settings copied from `source`, clamped. Reads and saves
/// nothing: the Develop view applies a preset to the open edit with it.
#[tauri::command]
#[specta::specta]
pub fn recipe_merge_fields(
    target: Recipe,
    source: Recipe,
    fields: Vec<RecipeField>,
) -> CmdResult<Recipe> {
    Ok(develop::merge_recipe_fields(target, &source, &fields))
}

/// `recipe` on the film base `base`, with its black and white points moved from the base the frame
/// is shown on, so it looks the same. A base from the roll is the roll's of now. Saves nothing: the
/// Develop view makes the change one step of the open edit with it.
#[tauri::command(async)]
#[specta::specta]
pub fn recipe_change_base(
    ctx: State<'_, AppContext>,
    frame_id: FrameId,
    recipe: Recipe,
    base: Base,
) -> CmdResult<Recipe> {
    develop::change_base(&*ctx.library()?, frame_id, &recipe, base)
}

#[cfg(test)]
mod tests {
    use gtp_app::services::roll_frame::{roll_create, RollInput};
    use gtp_core::recipe::BaseSource;
    use gtp_core::{ErrorCode, Frame, FrameKind};
    use tauri::Manager;

    use super::*;
    use crate::sink::TauriJobSink;

    #[test]
    fn analysing_and_sampling_need_an_open_library_and_a_known_frame() {
        let dir = gtp_core::testing::TempDir::new("cmd-sample");
        let app = tauri::test::mock_app();
        let (ctx, _) = AppContext::new(&dir.join("settings.json"));
        app.manage(ctx);
        let _release = crate::testkit::ReleaseContext(&app);
        let region = Crop {
            x: 0.1,
            y: 0.1,
            w: 0.2,
            h: 0.2,
        };

        // No library open: a typed NotFound.
        let err = develop_analyze(app.state(), FrameId::new(), None, None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let err = develop_sample_base(app.state(), FrameId::new(), region).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);

        // A library, but no such frame.
        app.state::<AppContext>()
            .create_library(&dir.join("lib"), "Cmd")
            .unwrap();
        let err =
            develop_analyze(app.state(), FrameId::new(), Some([0.8, 0.5, 0.3]), None).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let err = develop_sample_base(app.state(), FrameId::new(), region).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let err = develop_sample_levels(
            app.state(),
            FrameId::new(),
            Recipe::default(),
            region,
            LevelsPoint::White,
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
        let err = develop_sample_neutral(app.state(), FrameId::new(), Recipe::default(), region)
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }
    #[test]
    fn recipe_commands_map_errors_and_run_against_the_open_library() {
        let dir = gtp_core::testing::TempDir::new("cmd-recipe");
        let app = tauri::test::mock_app();
        crate::ipc::builder::<tauri::test::MockRuntime>().mount_events(&app);
        app.manage(EventsState(std::sync::Arc::new(TauriJobSink::new(
            app.handle().clone(),
        ))));
        let (ctx, _) = AppContext::new(&dir.join("settings.json"));
        app.manage(ctx);
        let _release = crate::testkit::ReleaseContext(&app);

        // No library open: a typed NotFound.
        let err =
            recipe_save(app.state(), app.state(), FrameId::new(), Recipe::default()).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);

        let ctx = app.state::<AppContext>();
        ctx.create_library(&dir.join("lib"), "Cmd").unwrap();
        let library = ctx.library().unwrap();
        let roll = roll_create(
            &library,
            RollInput {
                name: "Roll".into(),
                ..RollInput::default()
            },
        )
        .unwrap();
        let frames: Vec<FrameId> = (1..=2)
            .map(|index| {
                library
                    .write(|c| {
                        c.insert_frame(&Frame {
                            id: FrameId::new(),
                            roll_id: roll.id,
                            index_in_roll: index,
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
                    .unwrap()
                    .id
            })
            .collect();

        let mut recipe = Recipe::default();
        recipe.tone.exposure_ev = 5000.0;
        let stored = recipe_save(app.state(), app.state(), frames[0], recipe).unwrap();
        assert_ne!(stored.tone.exposure_ev, 5000.0, "clamped");

        recipe_apply_to(
            app.state(),
            app.state(),
            vec![frames[1]],
            frames[0],
            vec![RecipeField::Tone],
        )
        .unwrap();
        let copied = library.read(|c| c.load_recipe(frames[1])).unwrap().unwrap();
        assert_eq!(copied.tone, stored.tone);

        let err = recipe_apply_to(app.state(), app.state(), vec![frames[1]], frames[0], vec![])
            .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        let json = serde_json::to_value(&err).unwrap();
        assert_eq!(json["code"], "InvalidInput");

        // A preset's values go onto frames with no source frame.
        let mut preset = Recipe::default();
        preset.tone.exposure_ev = 0.9;
        recipe_apply_values_to(
            app.state(),
            app.state(),
            vec![frames[0], frames[1]],
            preset.clone(),
            vec![RecipeField::Tone],
        )
        .unwrap();
        for frame in &frames {
            let got = library.read(|c| c.load_recipe(*frame)).unwrap().unwrap();
            assert_eq!(got.tone, preset.tone);
        }
        let err = recipe_apply_values_to(
            app.state(),
            app.state(),
            vec![frames[1]],
            preset.clone(),
            vec![],
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);

        // A change of base moves the points and saves nothing.
        let mut held = Recipe::default();
        held.invert.white = [2.0; 3];
        let base = Base {
            source: BaseSource::Manual,
            rgb: [0.1; 3],
        };
        let on_base = recipe_change_base(app.state(), frames[0], held, base).unwrap();
        assert_eq!(on_base.base, base);
        // From the default base 1 to a tenth of it: every point moves down by 1.
        assert!((on_base.invert.white[0] - 1.0).abs() < 1e-5);
        assert!((on_base.invert.black[0] + 1.0).abs() < 1e-5);
        let kept = library.read(|c| c.load_recipe(frames[0])).unwrap().unwrap();
        assert_eq!(kept.base, stored.base);
        let err =
            recipe_change_base(app.state(), FrameId::new(), Recipe::default(), base).unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);

        // Merging is pure.
        let merged =
            recipe_merge_fields(Recipe::default(), preset.clone(), vec![RecipeField::Tone])
                .unwrap();
        assert_eq!(merged.tone, preset.tone);
        assert_eq!(merged.color, Recipe::default().color);

        drop(library);
    }
}
