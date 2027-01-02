//! Which cleaner the preview, the detail view, the thumbnails and the export use (P-49), on
//! synthetic scans with an infrared plane. No scanner and no sample scan is involved.

use std::sync::Arc;
use std::time::Duration;

use gtp_core::recipe::{Crop, DustCleaner};
use gtp_core::testing::synthetic::Params;
use gtp_core::{FilmType, FrameId, FrameKind, ImageF32, ImportResult, Recipe, SourceRole};
use gtp_io::{encode_tiff16, read_tiff16, write_tiff16, Compression, Limits, Tiff16};

use super::develop::{
    read_ir, read_scan, save_recipe, DevelopService, DETAIL_HEADER_BYTES, HEADER_BYTES,
};
use super::dust::{self, DustFallback};
use super::export::{
    export_frames, render_full, ExportColour, ExportContent, ExportFormat, ExportOptions,
};
use super::roll_frame::{roll_update, thumbnails_to_refresh, RollInput};
use super::testkit::Fixture;
use super::thumbnails::ThumbnailService;
use crate::jobs::JobCtx;
use crate::pipeline::{
    build_proxy, render, resize_to_long_edge, to_rgba8_srgb, PipelineInput, RenderTarget,
    PROXY_EDGE,
};

/// A strip of a 35 mm frame at nearly 2000 dpi: enough pixels along the long edge for nkscan's
/// cleaner, few enough in all to be quick.
const WIDTH: u32 = 2900;
const HEIGHT: u32 = 160;

fn params(width: u32) -> Params {
    Params {
        width,
        height: HEIGHT,
        rebate: [12; 4],
        dust_specks: 60,
        with_ir: true,
        noise: 0.02,
        ..Params::default()
    }
}

/// A dusty colour negative frame, long enough for nkscan's cleaner.
fn dusty(label: &str) -> (Fixture, FrameId) {
    let t = Fixture::new(label);
    let id = t.frame_params(1, &params(WIDTH));
    (t, id)
}

fn with_cleaner(recipe: &Recipe, cleaner: DustCleaner) -> Recipe {
    let mut recipe = recipe.clone();
    recipe.dust.cleaner = cleaner;
    recipe
}

fn set_film_type(t: &Fixture, film_type: FilmType) {
    let roll = RollInput {
        name: "Roll".into(),
        film_type,
        ..RollInput::default()
    };
    roll_update(&t.library, t.roll, roll).unwrap();
}

/// The frame's scan and infrared plane as stored, at full size.
fn planes(t: &Fixture, id: FrameId) -> (ImageF32, ImageF32) {
    let sources = t.library.read(|c| c.sources_of(id)).unwrap();
    let scan = read_scan(&t.library, &sources, None).unwrap();
    let ir = read_ir(&t.library, &sources, (scan.width, scan.height)).unwrap();
    (scan, ir)
}

/// The scan as nkscan's cleaner makes it.
fn cleaned(t: &Fixture, id: FrameId) -> ImageF32 {
    let (mut scan, ir) = planes(t, id);
    let stored = scan.clone();
    dust::clean(&mut scan, &ir, FilmType::ColorNegative).unwrap();
    assert!(scan != stored, "the fixture has dust to clean");
    scan
}

fn input(rgb: ImageF32, ir: Option<ImageF32>, full_long_edge: Option<u32>) -> PipelineInput {
    PipelineInput {
        rgb: Arc::new(rgb),
        ir: ir.map(Arc::new),
        film_base: None,
        film_base_trusted: false,
        light: None,
        full_long_edge,
        kind: FrameKind::ScanRgbIr,
    }
}

/// What a preview of `scan` (already cleaned or as stored), with no dust stage, looks like.
fn preview_of(scan: &ImageF32, recipe: &Recipe) -> Vec<u8> {
    let long = scan.width.max(scan.height);
    let proxy = build_proxy(scan, PROXY_EDGE).unwrap();
    let target = RenderTarget::Preview {
        max_edge: PROXY_EDGE,
    };
    let image = render(&input(proxy, None, Some(long)), recipe, target).unwrap();
    to_rgba8_srgb(&image).unwrap()
}

fn preview(t: &Fixture, id: FrameId, recipe: &Recipe, seq: u64) -> Vec<u8> {
    let bytes = t
        .service
        .render(&t.library, id, recipe, PROXY_EDGE, seq)
        .unwrap();
    bytes[HEADER_BYTES..].to_vec()
}

/// Bytes of one proxy of the fixture frame.
fn proxy_bytes(t: &Fixture, id: FrameId) -> usize {
    let proxy = build_proxy(&planes(t, id).0, PROXY_EDGE).unwrap();
    proxy.data.len() * std::mem::size_of::<f32>()
}

/// Puts another infrared plane in the frame's file.
fn write_ir(t: &Fixture, id: FrameId, value: impl Fn(u32, u32) -> u16) {
    let sources = t.library.read(|c| c.sources_of(id)).unwrap();
    let ir = sources.iter().find(|s| s.role == SourceRole::Ir).unwrap();
    let path = t
        .library
        .resolve(std::path::Path::new(&ir.rel_path))
        .unwrap();
    let data = (0..HEIGHT)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .map(|(x, y)| value(x, y))
        .collect();
    let plane = Tiff16 {
        width: WIDTH,
        height: HEIGHT,
        channels: 1,
        data,
    };
    write_tiff16(&path, &plane, Compression::None).unwrap();
}

/// Every preview, whatever the cleaner of the recipe, is the one our fill gives; returns why.
fn falls_back(t: &Fixture, id: FrameId) -> Option<DustFallback> {
    let info = t.service.open(&t.library, id).unwrap();
    assert_eq!(info.recipe.dust.cleaner, DustCleaner::Nkscan);
    let nkscan = preview(t, id, &info.recipe, 1);
    let fill = preview(t, id, &with_cleaner(&info.recipe, DustCleaner::Fill), 2);
    assert!(nkscan == fill, "ours runs for both");
    assert_eq!(
        t.service.cached_bytes(),
        proxy_bytes(t, id),
        "no cleaned proxy"
    );
    info.dust_fallback
}

#[test]
fn a_colour_scan_is_cleaned_at_full_size_by_default_and_the_fill_stays_a_choice() {
    let (t, id) = dusty("dust-default");
    let info = t.service.open(&t.library, id).unwrap();
    assert_eq!(info.dust_fallback, None);
    assert_eq!(info.recipe.dust.cleaner, DustCleaner::Nkscan);
    // Opening kept both proxies, so the panel's choice only takes the other one.
    assert_eq!(t.service.cached_bytes(), 2 * proxy_bytes(&t, id));

    let recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    let nkscan = preview(&t, id, &recipe, 1);
    assert!(
        nkscan == preview_of(&cleaned(&t, id), &recipe),
        "the cleaned scan, made smaller"
    );

    // The fill is the dust stage on the scan as stored, at the preview's size, as it was.
    let fill = with_cleaner(&recipe, DustCleaner::Fill);
    let filled = preview(&t, id, &fill, 2);
    assert!(filled != nkscan);
    let (scan, ir) = planes(&t, id);
    let proxy = build_proxy(&scan, PROXY_EDGE).unwrap();
    let plane = crate::pipeline::build_plane_proxy(&ir, PROXY_EDGE).unwrap();
    let target = RenderTarget::Preview {
        max_edge: PROXY_EDGE,
    };
    let ours = render(&input(proxy, Some(plane), Some(WIDTH)), &fill, target).unwrap();
    assert!(filled == to_rgba8_srgb(&ours).unwrap());
    // And back again.
    assert!(preview(&t, id, &recipe, 3) == nkscan);
}

#[test]
fn black_and_white_rolls_never_use_nkscans_cleaner() {
    for film_type in [FilmType::BwSilver, FilmType::BwChromogenic] {
        let (t, id) = dusty("dust-bw");
        set_film_type(&t, film_type);
        assert_eq!(
            falls_back(&t, id),
            Some(DustFallback::BlackAndWhite),
            "{film_type:?}"
        );
    }
}

#[test]
fn a_film_type_changed_under_an_open_frame_changes_the_cleaner() {
    let (t, id) = dusty("dust-film-type");
    set_film_type(&t, FilmType::BwSilver);
    let bw = t.service.open(&t.library, id).unwrap();
    assert_eq!(bw.dust_fallback, Some(DustFallback::BlackAndWhite));

    // The same cached frame on a colour roll: it is cleaned now, once it is wanted.
    set_film_type(&t, FilmType::ColorNegative);
    let recipe = Recipe::default();
    let colour = preview(&t, id, &recipe, 1);
    assert!(colour == preview_of(&cleaned(&t, id), &recipe));
    assert_eq!(t.service.cached_bytes(), 2 * proxy_bytes(&t, id));

    // And back: the cleaned proxy is not used on silver.
    set_film_type(&t, FilmType::BwSilver);
    let silver = preview(&t, id, &recipe, 2);
    assert!(silver == preview(&t, id, &with_cleaner(&recipe, DustCleaner::Fill), 3));
}

#[test]
fn a_scan_below_the_tried_resolution_gets_our_fill() {
    let t = Fixture::new("dust-small");
    let id = t.frame_params(1, &params(1400));
    assert_eq!(falls_back(&t, id), Some(DustFallback::LowResolution));
}

#[test]
fn a_plane_nkscan_refuses_gets_our_fill_and_says_so() {
    let (t, id) = dusty("dust-refused");
    write_ir(&t, id, |_, _| 3000);
    assert_eq!(falls_back(&t, id), Some(DustFallback::NoClearFilm));
}

#[test]
fn a_cleaner_that_would_rewrite_too_much_is_thrown_away_and_says_so() {
    let (t, id) = dusty("dust-too-much");
    // Clear film on the last fifth of the lines only, and half the infrared everywhere else.
    write_ir(
        &t,
        id,
        |_, y| {
            if y < HEIGHT * 4 / 5 {
                30000
            } else {
                60000
            }
        },
    );
    assert_eq!(falls_back(&t, id), Some(DustFallback::TooMuchRewritten));
}

#[test]
fn with_dust_removal_off_the_picture_is_untouched_and_nothing_is_cleaned() {
    let (t, id) = dusty("dust-off");
    let untouched = preview_of(&planes(&t, id).0, &Recipe::default());

    t.service.set_dust_removal(false);
    let info = t.service.open(&t.library, id).unwrap();
    assert_eq!(info.dust_fallback, None);
    assert_eq!(t.service.cached_bytes(), proxy_bytes(&t, id), "not cleaned");
    let flag_off = preview(&t, id, &info.recipe, 1);
    assert!(flag_off == untouched);

    // Switched on again: the frame that is open is cleaned when it is wanted.
    t.service.set_dust_removal(true);
    let on = preview(&t, id, &info.recipe, 2);
    assert!(on == preview_of(&cleaned(&t, id), &info.recipe));

    let mut disabled = info.recipe.clone();
    disabled.dust.enabled = false;
    for (seq, cleaner) in [(3, DustCleaner::Nkscan), (4, DustCleaner::Fill)] {
        let off = preview(&t, id, &with_cleaner(&disabled, cleaner), seq);
        assert!(off == untouched, "{cleaner:?}");
    }
}

#[test]
fn the_choice_of_cleaner_changes_no_automatic_value() {
    let (t, id) = dusty("dust-auto");
    // Without the flag nothing is ever cleaned: these are the values of the scan as stored.
    let other = DevelopService::default();
    other.set_dust_removal(false);
    let stored = other.analyze(&t.library, id, None).unwrap();

    t.service.open(&t.library, id).unwrap();
    assert_eq!(t.service.cached_bytes(), 2 * proxy_bytes(&t, id));
    assert_eq!(t.service.analyze(&t.library, id, None).unwrap(), stored);
}

fn options(t: &Fixture, name: &str) -> ExportOptions {
    ExportOptions {
        format: ExportFormat::Tiff16,
        space: gtp_core::recipe::OutputSpace::Srgb,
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

/// The samples an export of the frame writes, with its saved recipe.
fn export(t: &Fixture, id: FrameId, name: &str, dust_removal: bool) -> Vec<u16> {
    let (ctx, _) = JobCtx::standalone();
    let result = export_frames(
        &t.library,
        &t.service,
        &[id],
        &options(t, name),
        dust_removal,
        &ctx,
    )
    .unwrap();
    assert!(result.failed.is_empty(), "{:?}", result.failed);
    read_tiff16(
        std::path::Path::new(&result.files[0].path),
        &Limits::default(),
    )
    .unwrap()
    .data
}

/// What an export of `input` writes, as samples.
fn exported(t: &Fixture, input: PipelineInput, recipe: &Recipe) -> Vec<u16> {
    let image = render_full(input, recipe, None).unwrap();
    let path = t.dir.join("expected.tif");
    let _ = std::fs::remove_file(&path);
    encode_tiff16(&image, gtp_core::recipe::OutputSpace::Srgb, &path, None).unwrap();
    read_tiff16(&path, &Limits::default()).unwrap().data
}

#[test]
fn an_export_cleans_the_full_scan_with_the_cleaner_of_the_recipe() {
    let (t, id) = dusty("dust-export");
    let recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    let (scan, ir) = planes(&t, id);

    save_recipe(&t.library, id, recipe.clone()).unwrap();
    let nkscan = export(&t, id, "nkscan", true);
    assert!(nkscan == exported(&t, input(cleaned(&t, id), None, None), &recipe));

    let fill = with_cleaner(&recipe, DustCleaner::Fill);
    save_recipe(&t.library, id, fill.clone()).unwrap();
    let filled = export(&t, id, "fill", true);
    assert!(filled == exported(&t, input(scan.clone(), Some(ir), None), &fill));
    assert!(filled != nkscan);

    // Off in the recipe, or off in Settings: the scan as stored.
    let untouched = exported(&t, input(scan, None, None), &recipe);
    let mut disabled = recipe.clone();
    disabled.dust.enabled = false;
    save_recipe(&t.library, id, disabled).unwrap();
    assert!(export(&t, id, "disabled", true) == untouched);
    save_recipe(&t.library, id, recipe).unwrap();
    assert!(export(&t, id, "flag-off", false) == untouched);
    assert!(untouched != nkscan);
}

#[test]
fn an_export_of_a_black_and_white_roll_uses_our_fill() {
    let (t, id) = dusty("dust-export-bw");
    set_film_type(&t, FilmType::BwSilver);
    // The default recipe is fitted to the roll on the way out, and asks for nkscan.
    save_recipe(&t.library, id, Recipe::default()).unwrap();
    let nkscan = export(&t, id, "nkscan", true);
    let fitted = t.stored(id).unwrap();
    assert_eq!(fitted.dust.cleaner, DustCleaner::Nkscan);
    save_recipe(&t.library, id, with_cleaner(&fitted, DustCleaner::Fill)).unwrap();
    assert!(export(&t, id, "fill", true) == nkscan);
}

#[test]
fn the_preview_shows_what_the_export_gives() {
    let (t, id) = dusty("dust-preview-export");
    let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    // Uncropped, so both come out at the same size.
    recipe.geometry.crop = Crop::default();
    let shown = preview(&t, id, &recipe, 1);

    // The export's render (the two tests above show both are what the app uses), made smaller.
    let full = render_full(input(cleaned(&t, id), None, None), &recipe, None).unwrap();
    let smaller = resize_to_long_edge(full, PROXY_EDGE).unwrap();
    let (w, h) = (smaller.width as usize, smaller.height as usize);
    let small = to_rgba8_srgb(&smaller).unwrap();
    assert_eq!(small.len(), shown.len());
    // Where the dust is: where the export of the uncleaned scan, made as small, looks different.
    let stored = render_full(input(planes(&t, id).0, None, None), &recipe, None).unwrap();
    let stored = to_rgba8_srgb(&resize_to_long_edge(stored, PROXY_EDGE).unwrap()).unwrap();
    let edge = 16;
    let inside: Vec<usize> = (edge..h - edge)
        .flat_map(|y| (edge..w - edge).map(move |x| (y * w + x) * 4 + 1))
        .collect();
    let dust: Vec<usize> = inside
        .iter()
        .copied()
        .filter(|&i| stored[i].abs_diff(small[i]) > 24)
        .collect();
    let off = |a: &[u8], at: &[usize]| {
        let sum: u64 = at.iter().map(|&i| u64::from(a[i].abs_diff(small[i]))).sum();
        sum as f64 / at.len() as f64
    };
    // The preview of the uncleaned scan, for scale: it still has the dust.
    let dusty = preview_of(&planes(&t, id).0, &recipe);
    assert!(dust.len() > 50, "{} dusty places", dust.len());
    assert!(off(&shown, &inside) < 0.5, "{}", off(&shown, &inside));
    assert!(off(&shown, &dust) < 2.0, "{}", off(&shown, &dust));
    assert!(off(&dusty, &dust) > 20.0, "{}", off(&dusty, &dust));
}

#[test]
fn the_detail_picture_follows_the_cleaner_and_the_film_type() {
    let (t, id) = dusty("dust-detail");
    let whole = Crop {
        x: 0.0,
        y: 0.0,
        w: 1.0,
        h: 1.0,
    };
    let detail = |recipe: &Recipe, seq: u64| {
        // The whole picture is wider than a region may be, so its left half.
        let region = Crop { w: 0.5, ..whole };
        let bytes = t
            .service
            .render_detail(&t.library, id, recipe, region, seq)
            .unwrap();
        bytes[DETAIL_HEADER_BYTES..].to_vec()
    };
    let half = |image: ImageF32| {
        let rgba = to_rgba8_srgb(&image).unwrap();
        rgba.as_chunks::<{ WIDTH as usize * 4 }>()
            .0
            .iter()
            .flat_map(|row| row[..WIDTH as usize * 2].to_vec())
            .collect::<Vec<u8>>()
    };
    let recipe = Recipe::default();
    let fill = with_cleaner(&recipe, DustCleaner::Fill);
    let want_nkscan = half(render_full(input(cleaned(&t, id), None, None), &recipe, None).unwrap());
    let (scan, ir) = planes(&t, id);
    let want_fill = half(render_full(input(scan, Some(ir), None), &fill, None).unwrap());
    assert!(want_nkscan != want_fill);

    assert!(detail(&recipe, 1) == want_nkscan);
    assert!(detail(&fill, 2) == want_fill, "another cleaner");
    assert!(detail(&recipe, 3) == want_nkscan, "and back");
    assert_eq!(t.service.detail_renders(), 3);
    assert!(detail(&recipe, 4) == want_nkscan);
    assert_eq!(t.service.detail_renders(), 3, "the same picture");

    // The same recipe on what is now a black-and-white roll: ours.
    set_film_type(&t, FilmType::BwSilver);
    let silver = detail(&recipe, 5);
    assert_eq!(t.service.detail_renders(), 4);
    assert!(silver == detail(&fill, 6));
}

/// The pixels of a JPEG.
fn jpeg(bytes: &[u8]) -> Vec<u8> {
    jpeg_decoder::Decoder::new(bytes).decode().unwrap()
}

#[test]
fn thumbnails_use_the_same_cleaner_whether_the_frame_is_open_or_not() {
    let (t, id) = dusty("dust-thumbnail");
    let recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    let thumbnails = ThumbnailService::new(Duration::from_millis(10));
    let thumbnail = |develop: &DevelopService, recipe: &Recipe| {
        save_recipe(&t.library, id, recipe.clone()).unwrap();
        let path = t
            .library
            .resolve(&crate::library_fs::thumb_rel(id))
            .unwrap();
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let _ = std::fs::remove_file(&path);
        jpeg(&thumbnails.thumbnail(develop, &t.library, id).unwrap())
    };
    let fill = with_cleaner(&recipe, DustCleaner::Fill);

    // Open in Develop, so rendered from the cached proxies.
    let open = thumbnail(&t.service, &recipe);
    let open_fill = thumbnail(&t.service, &fill);
    assert!(open != open_fill);
    // Not open: decoded for the thumbnail alone, and not cached.
    let closed = DevelopService::default();
    assert!(thumbnail(&closed, &recipe) == open);
    assert!(thumbnail(&closed, &fill) == open_fill);
    assert!(closed.cached().is_empty());
}

/// The frame's thumbnail made anew on a service of its own, so the frame is not open.
fn fresh_thumbnail(t: &Fixture, develop: &DevelopService, id: FrameId) -> Vec<u8> {
    let path = t
        .library
        .resolve(&crate::library_fs::thumb_rel(id))
        .unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    let thumbnails = ThumbnailService::new(Duration::from_millis(10));
    jpeg(&thumbnails.thumbnail(develop, &t.library, id).unwrap())
}

#[test]
fn a_roll_made_black_and_white_while_a_thumbnail_is_decoded_gets_our_fill() {
    let (t, id) = dusty("dust-thumbnail-race");
    let recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
    let silver_during = |recipe: &Recipe| {
        set_film_type(&t, FilmType::ColorNegative);
        save_recipe(&t.library, id, recipe.clone()).unwrap();
        let develop = DevelopService::default();
        let (library, roll) = (Arc::clone(&t.library), t.roll);
        *develop.after_decode.lock().unwrap() = Some(Box::new(move || {
            let input = RollInput {
                name: "Roll".into(),
                film_type: FilmType::BwSilver,
                ..RollInput::default()
            };
            roll_update(&library, roll, input).unwrap();
        }));
        fresh_thumbnail(&t, &develop, id)
    };
    let nkscan = silver_during(&recipe);
    assert!(nkscan == silver_during(&with_cleaner(&recipe, DustCleaner::Fill)));
}

#[test]
fn the_thumbnail_of_a_frame_never_edited_is_measured_on_the_scan_as_stored() {
    let (t, id) = dusty("dust-thumbnail-auto");
    assert!(t.stored(id).is_none());
    let never_edited = fresh_thumbnail(&t, &DevelopService::default(), id);
    // The automatic recipe of the stored scan, saved, gives the same picture.
    let (input, _) = t.service.thumbnail_input(&t.library, id).unwrap();
    let recipe = crate::pipeline::analyze_for_film(
        &input,
        None,
        gtp_core::Look::Neutral,
        FilmType::ColorNegative,
    )
    .unwrap()
    .auto_recipe;
    save_recipe(&t.library, id, recipe).unwrap();
    assert!(fresh_thumbnail(&t, &DevelopService::default(), id) == never_edited);
}

#[test]
fn an_import_asks_for_new_thumbnails_of_its_frames_with_infrared() {
    let (t, scan) = dusty("dust-thumbnail-import");
    let plain = t.frame(2, 300, 200);
    let older = t.frame(3, 300, 200);
    let refreshed = |frames: &[FrameId], base_replaced: bool| {
        let result = ImportResult {
            frames: frames.to_vec(),
            base_replaced,
            ..ImportResult::default()
        };
        thumbnails_to_refresh(&t.library, t.roll, &result)
    };
    assert_eq!(refreshed(&[scan, plain], false), [scan]);
    assert!(refreshed(&[plain], false).is_empty());
    // A replaced film base refreshes every frame that follows it, each once.
    assert_eq!(refreshed(&[scan, plain], true), [scan, plain, older]);
    // A frame deleted while the import still ran does not keep the others from theirs.
    let gone = FrameId::new();
    assert_eq!(refreshed(&[gone, scan], false), [scan]);
}
