//! P-52: a full-size render works on the scan itself, and an export and the 1:1 view take turns.
//! Synthetic pictures only; the threads are ordered by channels and by the turn's queue.

use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use gtp_core::recipe::{Crop, DustCleaner, OutputSpace};
use gtp_core::testing::synthetic::{self, Params};
use gtp_core::{
    AppError, ErrorCode, FrameId, FrameKind, ImageF32, JobId, JobResult, Recipe, SourceRole,
};
use gtp_edit::apply_sharpen;
use gtp_io::{encode_tiff16, read_tiff16, Limits};

use super::develop::{save_recipe, DevelopService};
use super::dust;
use super::export::{
    export_frames, read_full, render_full, ExportColour, ExportContent, ExportFormat, ExportOptions,
};
use super::testkit::{wait_until, Fixture};
use crate::jobs::{CancelFlag, JobCtx, JobSink};
use crate::pipeline::{
    render, render_up_to_noise, resize_to_long_edge, PipelineInput, RenderTarget, Stage,
};

const WHOLE: Crop = Crop {
    x: 0.0,
    y: 0.0,
    w: 1.0,
    h: 1.0,
};

/// A dusty scan with an infrared plane. At 2900 pixels long it is big enough for nkscan's cleaner.
fn params(width: u32, height: u32) -> Params {
    Params {
        width,
        height,
        rebate: [12; 4],
        dust_specks: 20,
        with_ir: true,
        noise: 0.02,
        ..Params::default()
    }
}

/// Every tool but the crop and the geometry, on top of `recipe`.
fn every_tool(recipe: &Recipe) -> Recipe {
    let mut recipe = recipe.clone();
    recipe.noise.luminance = 50.0;
    recipe.noise.color = 50.0;
    recipe.color.temperature = 12.0;
    recipe.color.saturation = 1.2;
    recipe.color.mixer.hue[0] = 10.0;
    recipe.color.mixer.saturation[2] = 20.0;
    recipe.color.mixer.lightness[5] = -10.0;
    recipe.color.split_tone.shadow_hue = 220.0;
    recipe.color.split_tone.shadow_strength = 20.0;
    recipe.color.split_tone.highlight_hue = 40.0;
    recipe.color.split_tone.highlight_strength = 15.0;
    recipe.tone.exposure_ev = 0.3;
    recipe.tone.contrast = 15.0;
    recipe.tone.dehaze = 10.0;
    recipe.tone.curve.master = vec![[0.0, 0.0], [0.4, 0.35], [1.0, 1.0]];
    recipe.tone.vignette.amount = -30.0;
    recipe.output.sharpen.amount = 60.0;
    recipe
}

fn cropped_and_turned(recipe: &Recipe) -> Recipe {
    let mut recipe = recipe.clone();
    recipe.geometry.crop = Crop {
        x: 0.05,
        y: 0.1,
        w: 0.8,
        h: 0.75,
    };
    recipe.geometry.angle_deg = 0.7;
    recipe.geometry.rot90 = 1;
    recipe.geometry.flip_h = true;
    recipe
}

/// An input that shares nothing with another.
fn input_of(params: &Params, with_ir: bool, cleaner: DustCleaner) -> PipelineInput {
    let scan = synthetic::negative(3, params).unwrap();
    let mut rgb = scan.image;
    let mut ir = scan.ir.filter(|_| with_ir);
    let mut recipe = Recipe::default();
    recipe.dust.cleaner = cleaner;
    dust::clean_full(
        &mut rgb,
        &mut ir,
        gtp_core::FilmType::ColorNegative,
        &recipe,
    );
    PipelineInput {
        rgb: Arc::new(rgb),
        ir: ir.map(Arc::new),
        film_base: None,
        film_base_trusted: false,
        light: None,
        full_long_edge: None,
        kind: FrameKind::ScanRgbIr,
    }
}

/// The export's picture as it was made while the render copied the scan: `render`, which still
/// borrows its input, then the size and the output sharpening.
fn rendered_from_a_copy(
    input: &PipelineInput,
    recipe: &Recipe,
    long_edge: Option<u32>,
) -> ImageF32 {
    let mut image = render(input, recipe, RenderTarget::Full).unwrap();
    if let Some(long_edge) = long_edge {
        image = resize_to_long_edge(image, long_edge).unwrap();
    }
    apply_sharpen(&mut image, &recipe.clone().clamped().output.sharpen).unwrap();
    image
}

#[test]
fn a_full_render_that_owns_its_input_gives_the_picture_a_copying_render_gives() {
    // The cleaner takes the plane away from the long scan; the fill uses it.
    for (size, with_ir, cleaner) in [
        ((360, 240), true, DustCleaner::Fill),
        ((360, 240), false, DustCleaner::Fill),
        ((2900, 160), true, DustCleaner::Nkscan),
        ((2900, 160), true, DustCleaner::Fill),
    ] {
        let params = params(size.0, size.1);
        let mut recipe = every_tool(&Recipe::default());
        recipe.dust.cleaner = cleaner;
        for recipe in [recipe.clone(), cropped_and_turned(&recipe)] {
            let label = format!("{size:?}, ir {with_ir}, {cleaner:?}");
            let held = input_of(&params, with_ir, cleaner);
            assert_eq!(
                held.ir.is_some(),
                with_ir && cleaner == DustCleaner::Fill,
                "{label}"
            );
            let stored = (*held.rgb).clone();
            let long_edge = recipe.geometry.rot90.eq(&1).then_some(100);
            let want = rendered_from_a_copy(&held, &recipe, long_edge);
            let shared = render_full(held.clone(), &recipe, long_edge).unwrap();
            assert!(shared == want, "shared: {label}");
            assert!(*held.rgb == stored, "the shared scan is untouched: {label}");
            let own = input_of(&params, with_ir, cleaner);
            let owned = render_full(own, &recipe, long_edge).unwrap();
            assert!(owned == want, "owned: {label}");
        }
    }
}

#[test]
fn a_scan_nothing_else_holds_is_rendered_in_place() {
    let input = input_of(&params(360, 240), true, DustCleaner::Fill);
    let buffer = input.rgb.data.as_ptr();
    let recipe = every_tool(&Recipe::default());
    let out = render_full(input, &recipe, None).unwrap();
    assert_eq!(out.data.as_ptr(), buffer, "no second copy of the scan");

    // A scan that is still held elsewhere is not written over.
    let held = input_of(&params(360, 240), true, DustCleaner::Fill);
    let out = render_full(held.clone(), &recipe, None).unwrap();
    assert_ne!(out.data.as_ptr(), held.rgb.data.as_ptr());
}

#[test]
fn the_infrared_plane_is_freed_after_the_dust_stage() {
    let input = input_of(&params(360, 240), true, DustCleaner::Fill);
    let plane: Weak<ImageF32> = Arc::downgrade(input.ir.as_ref().unwrap());
    let mut seen = Vec::new();
    render_up_to_noise(
        input,
        &every_tool(&Recipe::default()),
        RenderTarget::Full,
        &mut |stage| seen.push((stage, plane.upgrade().is_some())),
    )
    .unwrap();
    assert_eq!(
        seen[..2],
        [(Stage::Dust, true), (Stage::Crop, false)],
        "held for Dust, gone when Crop starts"
    );
}

fn options(t: &Fixture, name: &str) -> ExportOptions {
    ExportOptions {
        format: ExportFormat::Tiff16,
        space: OutputSpace::Srgb,
        jpeg_quality: 90,
        dest_dir: t.dir.join(name).display().to_string(),
        template: "{frame}".into(),
        write_metadata: false,
        long_edge: None,
        colour: ExportColour::Auto,
        content: ExportContent::Converted,
        negative_ir: false,
    }
}

#[test]
fn exported_files_hold_the_pixels_a_copying_render_gives() {
    let t = Fixture::new("turn-pixels");
    let id = t.frame_params(1, &params(2900, 160));
    let auto = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    let roll = t.library.read(|c| c.get_roll(t.roll)).unwrap();
    for cleaner in [DustCleaner::Nkscan, DustCleaner::Fill] {
        let mut recipe = cropped_and_turned(&every_tool(&auto));
        recipe.dust.cleaner = cleaner;
        save_recipe(&t.library, id, recipe.clone()).unwrap();
        let (ctx, _) = JobCtx::standalone();
        let name = format!("{cleaner:?}");
        let options = options(&t, &name);
        let result = export_frames(&t.library, &t.service, &[id], &options, true, &ctx).unwrap();
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        let written = read_tiff16(
            std::path::Path::new(&result.files[0].path),
            &Limits::default(),
        )
        .unwrap();

        let (frame, sources) = t
            .library
            .read(|c| Ok((c.get_frame(id)?, c.sources_of(id)?)))
            .unwrap();
        let (mut full, mut ir) = read_full(&t.library, &frame, &sources, true).unwrap();
        let saved = t.stored(id).unwrap();
        dust::clean_full(&mut full, &mut ir, roll.film_type, &saved);
        let input = PipelineInput {
            rgb: Arc::new(full),
            ir: ir.map(Arc::new),
            film_base: roll.film_base_rgb,
            film_base_trusted: roll.film_base_trusted(),
            light: None,
            full_long_edge: None,
            kind: frame.kind,
        };
        let expected = t.dir.join(format!("{name}.tif"));
        let image = rendered_from_a_copy(&input, &saved, None);
        encode_tiff16(&image, OutputSpace::Srgb, &expected, None).unwrap();
        let expected = read_tiff16(&expected, &Limits::default()).unwrap();
        assert_eq!(
            (written.width, written.height),
            (expected.width, expected.height)
        );
        assert!(written.data == expected.data, "{cleaner:?}");
    }
}

/// A job's progress reports, each handed to `on`.
struct Watch<F: Fn(f32) + Send + Sync>(F);

impl<F: Fn(f32) + Send + Sync> JobSink for Watch<F> {
    fn progress(&self, _: JobId, _: &str, fraction: f32) {
        (self.0)(fraction);
    }
    fn done(&self, _: JobId, _: JobResult) {}
    fn error(&self, _: JobId, _: AppError) {}
}

fn watched(on: impl Fn(f32) + Send + Sync + 'static) -> (JobCtx, CancelFlag) {
    JobCtx::standalone_with(Arc::new(Watch(on)))
}

fn detail(t: &Fixture, id: FrameId, seq: u64) -> Result<Vec<u8>, AppError> {
    t.service
        .render_detail(&t.library, id, &Recipe::default(), WHOLE, seq)
}

#[test]
fn an_export_releases_the_detail_pictures_before_it_reads_the_scan() {
    let t = Fixture::new("turn-release");
    let id = t.frame(1, 300, 200);
    let before = detail(&t, id, 1).unwrap();
    assert!(t.service.detail_bytes() > 0 && t.service.kept_bytes() > 0);

    // The first report of a frame comes just before its scan is read.
    let held = Arc::new(Mutex::new(Vec::new()));
    let (service, seen) = (Arc::clone(&t.service), Arc::clone(&held));
    let (ctx, _) = watched(move |_| {
        let bytes = (service.detail_bytes(), service.kept_bytes());
        seen.lock().unwrap().push(bytes);
    });
    export_frames(
        &t.library,
        &t.service,
        &[id],
        &options(&t, "out"),
        true,
        &ctx,
    )
    .unwrap();
    assert_eq!(held.lock().unwrap().first(), Some(&(0, 0)));

    // The bytes after the sequence number.
    let after = detail(&t, id, 2).unwrap();
    assert!(after[8..] == before[8..], "the same answer as before");
}

#[test]
fn a_detail_request_made_during_an_export_is_answered_between_two_frames() {
    let t = Fixture::new("turn-between");
    let ids: Vec<FrameId> = (1..=3).map(|i| t.frame(i, 200, 140)).collect();
    // For each report: the fraction, and what the 1:1 view has read, rendered and holds.
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (started, start) = mpsc::channel::<()>();
    let started: Mutex<Option<Sender<()>>> = Mutex::new(Some(started));
    let (service, record) = (Arc::clone(&t.service), Arc::clone(&seen));
    let (ctx, _) = watched(move |fraction| {
        // The first frame's scan has been decoded: the export is in the middle of a frame.
        if fraction > 0.0 {
            if let Some(started) = started.lock().unwrap().take() {
                started.send(()).unwrap();
                wait_until(|| {
                    service.full_size_queue().asked() == 2 || service.detail_renders() > 0
                });
            }
        }
        record.lock().unwrap().push((
            fraction,
            service.detail_file_reads(),
            service.detail_renders(),
            service.detail_bytes(),
        ));
    });
    let answer = std::thread::scope(|scope| {
        let export = scope.spawn(|| {
            export_frames(
                &t.library,
                &t.service,
                &ids,
                &options(&t, "out"),
                true,
                &ctx,
            )
        });
        start.recv_timeout(Duration::from_secs(60)).unwrap();
        let answer = detail(&t, ids[0], 1);
        assert_eq!(export.join().unwrap().unwrap().files.len(), 3);
        answer
    });
    assert!(answer.is_ok(), "{answer:?}");
    let seen = seen.lock().unwrap();
    // The first frame ends at a third. While it was worked on the request read nothing.
    let first: Vec<_> = seen.iter().filter(|r| r.0 < 0.34).collect();
    assert_eq!(first.len(), 4, "{seen:?}");
    assert!(first.iter().all(|r| (r.1, r.2) == (0, 0)), "{seen:?}");
    // By the second frame's first step it is answered, and its picture released again.
    let next = seen.iter().find(|r| r.0 > 0.34).unwrap();
    assert_eq!((next.2, next.3), (1, 0), "{seen:?}");
}

#[test]
fn a_detail_render_in_flight_when_an_export_starts_is_finished_and_answered() {
    let t = Fixture::new("turn-in-flight");
    let id = t.frame(1, 300, 200);
    let (rendering, in_render) = mpsc::channel::<()>();
    let service = Arc::clone(&t.service);
    *t.service.during_detail_render.lock().unwrap() = Some(Box::new(move || {
        rendering.send(()).unwrap();
        // Goes on once the export is waiting for its turn.
        wait_until(|| service.full_size_queue().asked() == 2);
    }));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let (service, record) = (Arc::clone(&t.service), Arc::clone(&seen));
    let (ctx, _) = watched(move |_| {
        record
            .lock()
            .unwrap()
            .push((service.detail_renders(), service.detail_bytes()));
    });
    let (answer, exported) = std::thread::scope(|scope| {
        let request = scope.spawn(|| detail(&t, id, 1));
        in_render.recv_timeout(Duration::from_secs(60)).unwrap();
        let export = export_frames(
            &t.library,
            &t.service,
            &[id],
            &options(&t, "out"),
            true,
            &ctx,
        );
        (request.join().unwrap(), export)
    });
    assert!(answer.is_ok(), "{answer:?}");
    assert_eq!(exported.unwrap().files.len(), 1);
    // The export's first report: the render was done, and its picture released.
    assert_eq!(seen.lock().unwrap().first(), Some(&(1, 0)));
}

#[test]
fn an_export_cancelled_while_it_waits_reads_nothing_and_writes_nothing() {
    let t = Fixture::new("turn-cancel-waiting");
    let id = t.frame(1, 300, 200);
    detail(&t, id, 1).unwrap();
    let reports = Arc::new(Mutex::new(Vec::new()));
    let record = Arc::clone(&reports);
    let (ctx, cancel) = watched(move |fraction| record.lock().unwrap().push(fraction));
    let turn = t.service.full_size_turn();
    let asked = t.service.full_size_queue().asked();
    let result = std::thread::scope(|scope| {
        let export = scope.spawn(|| {
            export_frames(
                &t.library,
                &t.service,
                &[id],
                &options(&t, "out"),
                true,
                &ctx,
            )
        });
        wait_until(|| t.service.full_size_queue().asked() > asked);
        cancel.cancel();
        drop(turn);
        export.join().unwrap()
    });
    assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    assert!(reports.lock().unwrap().is_empty(), "no frame was started");
    assert!(t.service.detail_bytes() > 0, "nor the view disturbed");
    assert_eq!(
        std::fs::read_dir(t.dir.join("out")).unwrap().count(),
        0,
        "no file"
    );
    assert!(t.service.full_size_queue().is_free());
}

#[test]
fn a_cancelled_and_a_failed_export_give_the_turn_back() {
    let t = Fixture::new("turn-given-back");
    let id = t.frame(1, 300, 200);
    let no_scan = t.bare(2);
    let after = |service: &DevelopService, seq| {
        // Checked first: a turn that was kept would make the request wait for ever.
        assert!(service.full_size_queue().is_free());
        detail(&t, id, seq).unwrap();
    };

    // Cancelled in the middle of the frame, after its decode.
    let flag = Arc::new(Mutex::new(None::<CancelFlag>));
    let set = Arc::clone(&flag);
    let (ctx, cancel) = watched(move |fraction| {
        if fraction > 0.0 {
            if let Some(flag) = set.lock().unwrap().as_ref() {
                flag.cancel();
            }
        }
    });
    *flag.lock().unwrap() = Some(cancel);
    let err = export_frames(
        &t.library,
        &t.service,
        &[id],
        &options(&t, "cancelled"),
        true,
        &ctx,
    )
    .unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    after(&t.service, 1);

    let (ctx, _) = JobCtx::standalone();
    let result = export_frames(
        &t.library,
        &t.service,
        &[no_scan, FrameId::new()],
        &options(&t, "failed"),
        true,
        &ctx,
    )
    .unwrap();
    assert_eq!(result.failed.len(), 2);
    assert!(result.files.is_empty());
    t.service.release_detail();
    after(&t.service, 2);

    // A scan that is there but cannot be decoded.
    let sources = t.library.read(|c| c.sources_of(id)).unwrap();
    let scan = sources.iter().find(|s| s.role == SourceRole::Rgb).unwrap();
    let path = t
        .library
        .resolve(std::path::Path::new(&scan.rel_path))
        .unwrap();
    let good = std::fs::read(&path).unwrap();
    std::fs::write(&path, b"not a picture").unwrap();
    let result = export_frames(
        &t.library,
        &t.service,
        &[id],
        &options(&t, "broken"),
        true,
        &ctx,
    )
    .unwrap();
    assert_eq!(result.failed.len(), 1);
    std::fs::write(&path, good).unwrap();
    after(&t.service, 3);
}

#[test]
fn a_request_that_waits_behind_an_export_is_rendered_after_its_frame() {
    let t = Fixture::new("turn-behind");
    let id = t.frame(1, 300, 200);
    // The test holds the turn, as another job's frame would: the export waits, then the request.
    let turn = t.service.full_size_turn();
    let (ctx, _) = JobCtx::standalone();
    let (answer, exported) = std::thread::scope(|scope| {
        let export = scope.spawn(|| {
            export_frames(
                &t.library,
                &t.service,
                &[id],
                &options(&t, "out"),
                true,
                &ctx,
            )
        });
        wait_until(|| t.service.full_size_queue().asked() == 2);
        let request = scope.spawn(|| detail(&t, id, 1));
        wait_until(|| t.service.full_size_queue().asked() == 3);
        drop(turn);
        (request.join().unwrap(), export.join().unwrap())
    });
    assert!(answer.is_ok(), "{answer:?}");
    assert_eq!(exported.unwrap().files.len(), 1);
    assert!(
        t.service.detail_bytes() > 0,
        "made after the export's frame"
    );
}

#[test]
fn changes_made_one_after_the_other_during_a_frame_wait_for_that_frame_only() {
    let t = Fixture::new("turn-changes");
    let ids: Vec<FrameId> = (1..=2).map(|i| t.frame(i, 200, 140)).collect();
    // The test holds the turn as the export's first frame would; the export's next frame queues
    // behind the first request.
    let turn = t.service.full_size_turn();
    let renders = Arc::new(Mutex::new(Vec::new()));
    let (service, record) = (Arc::clone(&t.service), Arc::clone(&renders));
    let (ctx, _) = watched(move |_| record.lock().unwrap().push(service.detail_renders()));
    let queue = t.service.full_size_queue();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| detail(&t, ids[0], 1));
        wait_until(|| queue.asked() == 2);
        let export = scope.spawn(|| {
            let options = options(&t, "out");
            export_frames(&t.library, &t.service, &ids[1..], &options, true, &ctx)
        });
        wait_until(|| queue.asked() == 3);
        // Another picture is wanted, then another frame's: each ends the one before at once.
        let mut recipe = Recipe::default();
        recipe.tone.exposure_ev = 0.5;
        let (service, library, id) = (&t.service, &t.library, ids[0]);
        let second = scope.spawn(move || service.render_detail(library, id, &recipe, WHOLE, 2));
        assert_eq!(
            first.join().unwrap().unwrap_err().code,
            ErrorCode::Cancelled
        );
        let third = scope.spawn(|| detail(&t, ids[1], 3));
        assert_eq!(
            second.join().unwrap().unwrap_err().code,
            ErrorCode::Cancelled
        );
        drop(turn);
        assert!(third.join().unwrap().is_ok());
        assert_eq!(export.join().unwrap().unwrap().files.len(), 1);
    });
    assert_eq!(t.service.detail_renders(), 1);
    assert_eq!(
        renders.lock().unwrap().first(),
        Some(&1),
        "the newest picture was made before the export's next frame"
    );
}
