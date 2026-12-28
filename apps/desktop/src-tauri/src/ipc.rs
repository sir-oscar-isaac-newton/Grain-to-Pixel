//! The typed IPC surface: every command and event registered here ends up in the generated
//! `packages/ipc-types/src/bindings.ts`. Run `pnpm gen:ipc` after changing it.

use std::path::Path;

use specta_typescript::Typescript;
use tauri_specta::{collect_commands, collect_events, Builder};

use crate::commands;
use crate::events::{CaptureStep, JobDone, JobError, JobProgress, LibraryChanged, LightStatus};

/// Collects all commands and events (one place, shared by the app, the generator and tests on
/// the mock runtime).
pub fn builder<R: tauri::Runtime>() -> Builder<R> {
    Builder::<R>::new()
        .commands(collect_commands![
            commands::library::library_info,
            commands::library::library_create,
            commands::library::library_open,
            commands::library::library_verify,
            commands::library::folder_check,
            commands::roll::roll_create,
            commands::roll::roll_update,
            commands::roll::roll_list,
            commands::roll::roll_set_film_base,
            commands::roll::roll_set_frame_size,
            commands::roll::flat_field_import,
            commands::roll::flat_field_clear,
            commands::roll::flat_field_copy,
            commands::roll::flat_field_rebuild,
            commands::roll::flat_field_list,
            commands::roll::roll_delete,
            commands::frame::frame_list,
            commands::frame::frame_get,
            commands::frame::frame_set_note,
            commands::frame::frame_set_flag,
            commands::frame::frame_delete,
            commands::ingest::import_files,
            commands::ingest::triplet_group,
            commands::ingest::scanner_list,
            commands::ingest::scan_resume_point,
            commands::ingest::scan_numbers,
            commands::ingest::scan_start,
            commands::ingest::scan_preview,
            commands::ingest::scan_preview_cancel,
            commands::ingest::scanner_eject,
            commands::capture::light_list,
            commands::capture::light_connect,
            commands::capture::light_set,
            commands::capture::light_off,
            commands::capture::camera_list,
            commands::capture::camera_settings_get,
            commands::capture::camera_settings_set,
            commands::capture::camera_preview_stop,
            commands::capture::camera_preview_zoom_steps,
            commands::capture::camera_preview_set_zoom,
            commands::capture::camera_preview_set_area,
            commands::capture::capture_profile_get,
            commands::capture::capture_profile_set,
            commands::capture::capture_levels_get,
            commands::capture::capture_levels_save,
            commands::capture::capture_test,
            commands::capture::capture_focus_check,
            commands::capture::capture_triplet,
            commands::capture::capture_calibrate,
            commands::capture::capture_flat_field,
            commands::export::export_start,
            commands::develop::develop_open,
            commands::develop::develop_release_detail,
            commands::develop::develop_analyze,
            commands::develop::develop_sample_base,
            commands::develop::develop_sample_levels,
            commands::develop::develop_sample_neutral,
            commands::develop::recipe_save,
            commands::develop::recipe_apply_to,
            commands::develop::recipe_apply_values_to,
            commands::develop::recipe_merge_fields,
            commands::develop::recipe_change_base,
            commands::tags::tag_list,
            commands::tags::roll_tags,
            commands::tags::frames_own_tags,
            commands::tags::tag_apply,
            commands::tags::tag_apply_roll,
            commands::tags::tag_rename,
            commands::tags::tag_delete,
            commands::search::search,
            commands::system::settings_get,
            commands::system::settings_defaults,
            commands::system::settings_set,
            commands::system::log_client_event,
            commands::system::crash_notes_take,
            commands::system::job_cancel,
            commands::system::counters_get,
            commands::system::diagnostics_export,
            commands::update::update_check,
            commands::update::update_install,
            commands::update::update_restart
        ])
        .events(collect_events![
            JobProgress,
            JobDone,
            JobError,
            LibraryChanged,
            CaptureStep,
            LightStatus
        ])
}

/// Commands whose result is raw bytes (`tauri::ipc::Response`), which specta cannot describe. They
/// are left out of the typed bindings and called by name from `shared/ipc.ts`.
const RAW_COMMANDS: [&str; 4] = [
    "frame_thumbnail",
    "develop_render",
    "develop_render_detail",
    "camera_preview_frame",
];

/// The handler of the raw-byte commands (a function of its own, so the closure's type is known).
fn raw_handler<R: tauri::Runtime>() -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static
{
    tauri::generate_handler![
        commands::frame::frame_thumbnail,
        commands::develop::develop_render,
        commands::develop::develop_render_detail,
        commands::capture::camera_preview_frame
    ]
}

/// The handler of the whole app: the typed commands of [`builder`] plus the raw-byte ones.
pub fn invoke_handler<R: tauri::Runtime>(
    builder: &Builder<R>,
) -> impl Fn(tauri::ipc::Invoke<R>) -> bool + Send + Sync + 'static + use<'_, R> {
    let typed = builder.invoke_handler();
    let raw = raw_handler::<R>();
    move |invoke| {
        if RAW_COMMANDS.contains(&invoke.message.command()) {
            raw(invoke)
        } else {
            typed(invoke)
        }
    }
}

/// Writes the TypeScript bindings to `path` without starting the app.
pub fn export_bindings(path: &Path) -> Result<(), Box<dyn std::error::Error>> {
    builder::<tauri::Wry>().export(Typescript::default(), path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bindings_describe_commands_and_the_error_type() {
        let dir = gtp_core::testing::TempDir::new("bindings");
        let path = dir.join("bindings.ts");
        export_bindings(&path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();

        assert!(
            text.contains("libraryInfo"),
            "command missing from bindings"
        );
        for command in [
            "logClientEvent",
            "crashNotesTake",
            "jobCancel",
            "countersGet",
            "diagnosticsExport",
            "libraryCreate",
            "libraryOpen",
            "libraryVerify",
            "folderCheck",
            "developOpen",
            "developAnalyze",
            "developSampleBase",
            "developSampleLevels",
            "developSampleNeutral",
            "recipeSave",
            "recipeApplyTo",
            "settingsGet",
            "settingsDefaults",
            "settingsSet",
            "rollCreate",
            "rollUpdate",
            "rollList",
            "rollSetFilmBase",
            "rollDelete",
            "frameList",
            "frameGet",
            "frameSetNote",
            "frameSetFlag",
            "frameDelete",
            "importFiles",
            "tripletGroup",
            "exportStart",
            "tagList",
            "rollTags",
            "framesOwnTags",
            "tagApply",
            "tagApplyRoll",
            "tagRename",
            "tagDelete",
            "search",
            "updateCheck",
            "updateInstall",
            "updateRestart",
            "lightList",
            "lightConnect",
            "lightSet",
            "lightOff",
            "cameraList",
            "cameraPreviewStop",
            "cameraPreviewZoomSteps",
            "cameraPreviewSetZoom",
            "cameraPreviewSetArea",
            "captureProfileGet",
            "captureProfileSet",
            "captureLevelsGet",
            "captureLevelsSave",
            "captureTest",
            "captureFocusCheck",
            "captureTriplet",
            "captureCalibrate",
            "captureFlatField",
        ] {
            assert!(text.contains(command), "{command} missing from bindings");
        }
        for event in [
            "job://progress",
            "job://done",
            "job://error",
            "library://changed",
            "capture://step",
            "light://status",
        ] {
            assert!(text.contains(event), "event {event} missing from bindings");
        }
        for ty in [
            "JobProgress",
            "JobDone",
            "JobError",
            "JobResult",
            "RollInput",
            "FramePage",
            "FrameSummary",
            "FrameFlag",
            "DeleteReport",
            "ImportResult",
            "SkipReason",
            "ZoomStep",
            "ImportKind",
            "SearchQuery",
            "Tag",
            "VerifyResult",
            "VerifyProblem",
            "VerifyReason",
            "FolderCheck",
            "DevelopInfo",
            "DevelopAnalysis",
            "RecipeField",
            "Counters",
            "TripletCandidate",
            "TripletProblem",
            "TripletChannel",
            "PortInfo",
            "LightInfo",
            "CameraInfo",
            "CaptureProfile",
            "CaptureProfilePatch",
            "TestShot",
            "CaptureLevels",
            "LevelsScope",
            "ExposureInfo",
            "CaptureStep",
            "LightStatus",
            "StepState",
            "CalibrationResult",
            "CalibrationWarning",
            "FlatFieldInfo",
            "FlatFieldSummary",
            "Region",
        ] {
            assert!(text.contains(ty), "type {ty} missing from bindings");
        }
        assert!(text.contains("AppError"), "AppError missing from bindings");
        for code in gtp_core::ErrorCode::ALL {
            assert!(
                text.contains(&format!("{code:?}")),
                "ErrorCode::{code:?} missing"
            );
        }
    }

    #[test]
    fn export_is_deterministic() {
        let dir = gtp_core::testing::TempDir::new("bindings-twice");
        let a = dir.join("a.ts");
        let b = dir.join("b.ts");
        export_bindings(&a).unwrap();
        export_bindings(&b).unwrap();
        assert_eq!(std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
    }

    /// Sends one command through the app's real handler on the mock runtime.
    fn call(
        webview: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        cmd: &str,
        body: serde_json::Value,
    ) -> Result<tauri::ipc::InvokeResponseBody, serde_json::Value> {
        tauri::test::get_ipc_response(
            webview,
            tauri::webview::InvokeRequest {
                cmd: cmd.into(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                // The app's own origin differs by platform; any other counts as remote.
                url: if cfg!(windows) {
                    "http://tauri.localhost"
                } else {
                    "tauri://localhost"
                }
                .parse()
                .unwrap(),
                body: tauri::ipc::InvokeBody::Json(body),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_string(),
            },
        )
    }

    #[test]
    fn a_live_view_frame_travels_as_raw_bytes_and_its_stop_answers_in_json() {
        use tauri::ipc::InvokeResponseBody;

        let typed = builder::<tauri::test::MockRuntime>();
        let app = tauri::test::mock_builder()
            .invoke_handler(invoke_handler(&typed))
            .setup(move |app| {
                typed.mount_events(app);
                Ok(())
            })
            .manage(gtp_app::Hardware::from_vars(Some("1"), None))
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();
        let frame = |webview| call(webview, "camera_preview_frame", serde_json::json!({}));
        let first = match frame(&webview).unwrap() {
            InvokeResponseBody::Raw(bytes) => bytes,
            other => unreachable!("expected raw bytes, got {other:?}"),
        };
        let second = match frame(&webview).unwrap() {
            InvokeResponseBody::Raw(bytes) => bytes,
            other => unreachable!("expected raw bytes, got {other:?}"),
        };
        assert_eq!(first[..2], [0xFF, 0xD8]);
        assert_ne!(first, second, "the fake's frames change");
        match call(&webview, "camera_preview_stop", serde_json::json!({})).unwrap() {
            InvokeResponseBody::Json(json) => assert_eq!(json, "null"),
            other => unreachable!("expected JSON, got {other:?}"),
        }
    }

    #[test]
    fn a_thumbnail_travels_as_raw_bytes_and_typed_commands_still_route() {
        use gtp_app::services::roll_frame::{roll_create, RollInput};
        use gtp_app::AppContext;
        use gtp_core::{Frame, FrameId, FrameKind};
        use tauri::ipc::InvokeResponseBody;

        let dir = gtp_core::testing::TempDir::new("ipc-raw");
        let (ctx, _) = AppContext::new(&dir.join("settings.json"));
        let details = ctx.create_library(&dir.join("lib"), "Raw").unwrap();
        let library = ctx.library().unwrap();
        let roll = roll_create(
            &library,
            RollInput {
                name: "R".into(),
                ..RollInput::default()
            },
        )
        .unwrap();
        let frame = library
            .write(|c| {
                c.insert_frame(&Frame {
                    id: FrameId::new(),
                    roll_id: roll.id,
                    index_in_roll: 1,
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
        let thumb = gtp_app::library_fs::thumb_rel(frame.id);
        std::fs::write(library.resolve(&thumb).unwrap(), [0xFF, 0xD8, 1, 2, 3]).unwrap();

        let typed = builder::<tauri::test::MockRuntime>();
        let app = tauri::test::mock_builder()
            .invoke_handler(invoke_handler(&typed))
            .setup(move |app| {
                typed.mount_events(app);
                Ok(())
            })
            .manage(ctx)
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .unwrap();
        let _release = crate::testkit::ReleaseContext(&app);
        let webview = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .unwrap();

        // The thumbnail is the file's bytes, not JSON.
        match call(
            &webview,
            "frame_thumbnail",
            serde_json::json!({ "id": frame.id }),
        )
        .unwrap()
        {
            InvokeResponseBody::Raw(bytes) => assert_eq!(bytes, [0xFF, 0xD8, 1, 2, 3]),
            other => unreachable!("expected raw bytes, got {other:?}"),
        }
        // A frame without a thumbnail is a typed error, as for every command.
        let err = call(
            &webview,
            "frame_thumbnail",
            serde_json::json!({ "id": FrameId::new() }),
        )
        .unwrap_err();
        assert_eq!(err["code"], "NotFound");
        // A typed command takes the other route and answers in JSON.
        match call(
            &webview,
            "folder_check",
            serde_json::json!({ "path": details.path }),
        )
        .unwrap()
        {
            InvokeResponseBody::Json(json) => assert!(json.contains("\"has_library\":true")),
            other => unreachable!("expected JSON, got {other:?}"),
        }

        // The develop preview is a raw-byte command too: it is routed to the service (a frame
        // without a scan file is `NotFound`, a bad size `InvalidInput`, both typed errors), while
        // `develop_open` answers in JSON. The pixels themselves are tested in `gtp-app`.
        let recipe = serde_json::to_value(gtp_core::Recipe::default()).unwrap();
        let render = |edge: u32, frame: FrameId| {
            call(
                &webview,
                "develop_render",
                serde_json::json!({ "frameId": frame, "recipe": recipe, "maxEdge": edge, "seq": 1 }),
            )
        };
        assert_eq!(render(1600, frame.id).unwrap_err()["code"], "NotFound");
        assert_eq!(render(10, frame.id).unwrap_err()["code"], "InvalidInput");
        // So is the detail view's full-size region: a frame without a scan is `NotFound`, a region
        // outside the picture `InvalidInput`.
        let detail = |region: serde_json::Value| {
            call(
                &webview,
                "develop_render_detail",
                serde_json::json!({ "frameId": frame.id, "recipe": recipe, "region": region, "seq": 1 }),
            )
        };
        assert_eq!(
            detail(serde_json::json!({ "x": 0.0, "y": 0.0, "w": 0.5, "h": 0.5 })).unwrap_err()
                ["code"],
            "NotFound"
        );
        assert_eq!(
            detail(serde_json::json!({ "x": 0.5, "y": 0.0, "w": 0.9, "h": 0.5 })).unwrap_err()
                ["code"],
            "InvalidInput"
        );
        let opened = call(
            &webview,
            "develop_open",
            serde_json::json!({ "frameId": frame.id }),
        )
        .unwrap_err();
        assert_eq!(opened["code"], "NotFound");
        // Releasing the detail picture takes no arguments and is fine with nothing cached.
        match call(&webview, "develop_release_detail", serde_json::json!({})).unwrap() {
            InvokeResponseBody::Json(json) => assert_eq!(json, "null"),
            other => unreachable!("expected JSON, got {other:?}"),
        }
    }
}
