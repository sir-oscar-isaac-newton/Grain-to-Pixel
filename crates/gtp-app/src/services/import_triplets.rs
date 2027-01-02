//! Importing RGB triplets from a camera (H-06). Per frame, three NEF files in channel order (red-,
//! green-, blue-lit):
//!
//! 1. merge them (`gtp_ingest::merge_triplet`: decoded side by side, only the lit channel of each
//!    taken), which also gives the warnings;
//! 2. write `originals/<roll>/<frame>/{r,g,b}.tif`, each the lit channel as a single-channel 16-bit
//!    TIFF (Deflate with predictor), read back and compared, hashed and marked read-only, the
//!    three side by side so that they fit the 10 s budget;
//! 3. analyze the merged picture for the starting recipe (the first frame of a roll with no film
//!    base measures it for the whole roll), render the thumbnail;
//! 4. record the frame (`RgbTriplet`), its three sources, the recipe and the search text in one
//!    catalog transaction, then announce the change.
//!
//! Steps 2 to 4 are [`store_merged`], which the capture job (`capture.rs`) shares: pictures it took
//! itself are merged and stored the same way, with the same warnings and the same flat field.
//!
//! The NEF files themselves are not copied: the library keeps the converted planes (specification
//! section 5.1). A triplet that cannot be imported is skipped, its three files listed with the
//! reason, and the rest go on. A frame that fails or is cancelled part-way has its files removed;
//! finished frames stay.

use std::path::{Path, PathBuf};
use std::time::Instant;

use gtp_core::{
    AppError, ErrorCode, FlatField, Frame, FrameId, FrameKind, ImageF32, ImportResult,
    ImportWarning, ImportWarningKind, Look, RollId, SkipReason, SkippedFile, SourceFile,
    SourceRole,
};
use gtp_ingest::{merge_triplet, TripletMerge, TripletWarning};
use gtp_io::{from_f32_linear, Limits, RawDecoder, Tiff16};

use super::import::{
    analyse_for_import, clean_up, report_roll_base, skipped, store_original, write_thumbnail,
    FrameError, STAGE, STEPS,
};
use crate::jobs::{JobCtx, LibraryEvents};
use crate::library_fs::originals_rel;
use crate::services::counters;
use crate::services::flat_field::{apply_flat_field, exposure_of_files, flat_field_light};
use crate::services::library::Library;

/// A triplet that was not imported, or a failure that stops the whole job.
pub(super) enum TripletError {
    Skip(Vec<SkippedFile>),
    Stop(AppError),
}

impl From<AppError> for TripletError {
    fn from(err: AppError) -> Self {
        TripletError::Stop(err)
    }
}

impl From<FrameError> for TripletError {
    fn from(err: FrameError) -> Self {
        match err {
            FrameError::Skip(file) => TripletError::Skip(vec![file]),
            FrameError::Stop(err) => TripletError::Stop(err),
        }
    }
}

/// What a failure to decode or merge the three files means: skip the triplet, or stop.
fn merge_failure(files: &[PathBuf], err: &AppError) -> TripletError {
    let reason = match err.code {
        ErrorCode::NotFound | ErrorCode::Io => SkipReason::Unreadable,
        ErrorCode::UnsupportedFormat => SkipReason::Unsupported,
        ErrorCode::InvalidInput if err.message.contains("larger than") => SkipReason::TooLarge,
        ErrorCode::InvalidInput => SkipReason::Unsupported,
        _ => return TripletError::Stop(err.clone()),
    };
    TripletError::Skip(
        files
            .iter()
            .map(|file| skipped(file, reason, Some(err.to_string())))
            .collect(),
    )
}

/// The warning as the job result carries it.
fn warning_kind(warning: &TripletWarning) -> ImportWarningKind {
    match warning {
        TripletWarning::ExposureTimeMismatch => ImportWarningKind::ExposureTimeMismatch,
        TripletWarning::IsoMismatch => ImportWarningKind::IsoMismatch,
        TripletWarning::ApertureMismatch => ImportWarningKind::ApertureMismatch,
        TripletWarning::Clipped { channel, fraction } => ImportWarningKind::Clipped {
            channel: *channel,
            per_mille: (fraction * 1000.0).round() as u32,
        },
    }
}

/// The warning that a frame was shot at another aperture than the roll's flat field: given only
/// when both are known (H-24). The frame's aperture is the first its three files say.
fn aperture_warning(flat: &FlatField, picked: [&Path; 3]) -> Option<ImportWarningKind> {
    let flat_f = flat.exposure.f_number?;
    let frame_f = exposure_of_files(picked).f_number?;
    (!flat_f.same_as(frame_f)).then_some(ImportWarningKind::FlatFieldApertureDiffers {
        flat: flat_f,
        frame: frame_f,
    })
}

/// One channel of a 3-channel picture as a single-channel 16-bit plane.
fn plane(image: &ImageF32, channel: usize) -> Result<Tiff16, AppError> {
    let data = image
        .data
        .iter()
        .skip(channel)
        .step_by(3)
        .copied()
        .collect();
    Ok(from_f32_linear(&ImageF32::new(
        image.width,
        image.height,
        1,
        data,
    )?))
}

/// Where an import puts its frames and what their automatic recipes start from.
#[derive(Clone, Copy)]
pub(super) struct Target {
    pub(super) roll: RollId,
    pub(super) look: Look,
}

/// Imports one triplet; on any failure the frame's files are removed by the caller.
fn import_one(
    library: &Library,
    target: Target,
    files: &[PathBuf],
    frame_id: FrameId,
    decoder: &dyn RawDecoder,
    ctx: &JobCtx,
    progress: &dyn Fn(f32),
) -> Result<(Frame, Vec<ImportWarningKind>), TripletError> {
    let merged = merge_triplet(decoder, &files[0], &files[1], &files[2], &Limits::default())
        .map_err(|err| merge_failure(files, &err))?;
    store_merged(
        library,
        target,
        merged,
        [&files[0], &files[1], &files[2]],
        frame_id,
        ctx,
        progress,
        None,
    )
}

/// Stores a merged triplet as a frame: the three planes as originals (`picked` names the files they
/// came from, for a skip report), the flat field, the starting recipe, the thumbnail and the catalog
/// rows. The warnings are those of the merge, plus the flat field's. `capture_info` is the JSON that
/// records how a captured frame was lit (none for an import). On any failure the frame's files are
/// left for the caller to remove.
#[allow(clippy::too_many_arguments)]
pub(super) fn store_merged(
    library: &Library,
    target: Target,
    merged: TripletMerge,
    picked: [&Path; 3],
    frame_id: FrameId,
    ctx: &JobCtx,
    progress: &dyn Fn(f32),
    capture_info: Option<&str>,
) -> Result<(Frame, Vec<ImportWarningKind>), TripletError> {
    let Target { roll, look } = target;
    progress(1.0);
    ctx.check_cancelled()?;

    let (width, height) = (merged.image.width, merged.image.height);
    let planes = [
        plane(&merged.image, 0)?,
        plane(&merged.image, 1)?,
        plane(&merged.image, 2)?,
    ];
    let dir_rel = originals_rel(roll, frame_id);
    std::fs::create_dir_all(library.resolve(&dir_rel)?).map_err(|err| AppError::from_io(&err))?;
    let names = ["r.tif", "g.tif", "b.tif"];
    let roles = [SourceRole::R, SourceRole::G, SourceRole::B];
    // The three planes side by side: each is written, read back, hashed and marked read-only.
    let stored: Vec<Result<SourceFile, FrameError>> = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..3)
            .map(|i| {
                let (planes, dir_rel) = (&planes, &dir_rel);
                scope.spawn(move || {
                    store_original(
                        library,
                        &dir_rel.join(names[i]),
                        &planes[i],
                        picked[i],
                        roles[i],
                        frame_id,
                    )
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| {
                handle.join().unwrap_or_else(|_| {
                    Err(FrameError::Stop(AppError::internal(
                        "a triplet store thread panicked",
                    )))
                })
            })
            .collect()
    });
    let mut sources = Vec::with_capacity(3);
    for result in stored {
        sources.push(result?);
    }
    progress(3.0);
    ctx.check_cancelled()?;

    let mut warnings: Vec<ImportWarningKind> = merged.warnings.iter().map(warning_kind).collect();
    // The roll's flat field takes the unevenness of the light out of the picture the analysis and the
    // thumbnail are made from; the originals stored above are the raw planes.
    let mut image = merged.image;
    let mut light = None;
    if let Some(flat) = library.read(|c| c.get_flat_field(roll))? {
        if apply_flat_field(&mut image, &flat)? {
            light = flat_field_light(&flat);
        } else {
            warnings.push(ImportWarningKind::FlatFieldSkipped);
        }
        warnings.extend(aperture_warning(&flat, picked));
    }
    let (recipe, input) =
        analyse_for_import(library, roll, image, light, look, FrameKind::RgbTriplet)?;
    progress(4.0);
    ctx.check_cancelled()?;

    write_thumbnail(library, frame_id, &input, &recipe)?;
    progress(5.0);
    ctx.check_cancelled()?;

    let frame = Frame {
        id: frame_id,
        roll_id: roll,
        index_in_roll: 0,
        kind: FrameKind::RgbTriplet,
        width,
        height,
        has_ir: false,
        note: String::new(),
        flag: gtp_core::FrameFlag::None,
        created_at: String::new(),
        edited_at: None,
    };
    library.write(|c| match capture_info {
        Some(info) => c.insert_captured_frame(&frame, &sources, &recipe, info),
        None => c.insert_imported_frame(&frame, &sources, &recipe),
    })?;
    Ok((frame, warnings))
}

/// Imports the NEF files in `paths` into `roll`: three to a frame, in channel order (red-, green-,
/// blue-lit), as described in the module docs. `decoder` reads the camera files. Ends with
/// `Cancelled` when cancelled (finished frames stay), or with the error that stopped it (a catalog
/// or disk failure).
pub fn import_triplets(
    library: &Library,
    roll: RollId,
    paths: &[PathBuf],
    decoder: &dyn RawDecoder,
    ctx: &JobCtx,
    events: &dyn LibraryEvents,
) -> Result<ImportResult, AppError> {
    import_triplets_with_look(library, roll, paths, decoder, ctx, events, Look::Neutral)
}

/// [`import_triplets`] whose automatic recipes start from `look` (the Starting look setting).
pub fn import_triplets_with_look(
    library: &Library,
    roll: RollId,
    paths: &[PathBuf],
    decoder: &dyn RawDecoder,
    ctx: &JobCtx,
    events: &dyn LibraryEvents,
    look: Look,
) -> Result<ImportResult, AppError> {
    let before = library.read(|c| c.get_roll(roll))?;
    if paths.is_empty() || !paths.len().is_multiple_of(3) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "A triplet is three files: the red-, green- and blue-lit exposure.",
        )
        .with_details(format!("{} files", paths.len())));
    }
    let mut result = ImportResult::default();
    let total = (paths.len() / 3) as f32;
    for (i, files) in paths.chunks(3).enumerate() {
        ctx.check_cancelled()?;
        let started = Instant::now();
        let frame_id = FrameId::new();
        let progress = |step: f32| ctx.progress(STAGE, (i as f32 + step / STEPS) / total);
        progress(0.0);
        let target = Target { roll, look };
        match import_one(library, target, files, frame_id, decoder, ctx, &progress) {
            Ok((frame, warnings)) => {
                result.frames.push(frame.id);
                result
                    .warnings
                    .extend(warnings.into_iter().map(|kind| ImportWarning {
                        frame_id: frame.id,
                        kind,
                    }));
                counters::count_import(library);
                result
                    .frame_ms
                    .push(u32::try_from(started.elapsed().as_millis()).unwrap_or(u32::MAX));
                events.library_changed(Some(roll));
            }
            Err(TripletError::Skip(files)) => {
                clean_up(library, roll, frame_id);
                result.skipped.extend(files);
            }
            Err(TripletError::Stop(err)) => {
                clean_up(library, roll, frame_id);
                return Err(err);
            }
        }
    }
    ctx.progress(STAGE, 1.0);
    report_roll_base(library, &before, &mut result)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;
    use std::sync::Mutex;

    use gtp_core::recipe::{Geometry, Invert, OutputSpace};
    use gtp_core::testing::synthetic::{self, Params, Pattern};
    use gtp_core::{FilmType, Recipe, SourceRole};
    use gtp_io::{demosaic_channel, read_tiff16, write_tiff16, Cfa, Compression, RawLinear};

    use super::*;
    use crate::jobs::CancelFlag;
    use crate::library_fs::thumb_rel;
    use crate::services::develop::{read_scan, save_recipe, DevelopService};
    use crate::services::export::{
        export_frames, ExportColour, ExportContent, ExportFormat, ExportOptions,
    };
    use crate::services::import::import_tiffs;
    use crate::services::roll_frame::{roll_create, roll_update, RollInput};
    use crate::services::testkit::with_scan_margin;
    use crate::services::thumbnails::ThumbnailService;

    const W: u32 = 200;
    const H: u32 = 140;

    /// Hands out constructed mosaics by file name, or the error stored for it.
    struct Fake(HashMap<PathBuf, Result<RawLinear, AppError>>);

    impl RawDecoder for Fake {
        fn decode(&self, path: &Path, _: &Limits) -> Result<RawLinear, AppError> {
            self.0
                .get(path)
                .cloned()
                .unwrap_or_else(|| Err(AppError::new(ErrorCode::NotFound, "no such file")))
        }
    }

    /// The mosaic of an exposure lit in `lit` (0 red, 1 green, 2 blue): the lit colour's photosites
    /// carry that channel of `negative`, the others a little light that leaked through.
    fn exposure(negative: &ImageF32, lit: usize) -> RawLinear {
        let (w, h) = (negative.width as usize, negative.height as usize);
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                let colour = Cfa::RGGB.color_at(x, y);
                let value = if colour == lit {
                    negative.data[(y * w + x) * 3 + lit] * 9_000.0
                } else {
                    120.0
                };
                data.push(value.round().clamp(0.0, 10_000.0) as u16);
            }
        }
        RawLinear {
            width: negative.width,
            height: negative.height,
            cfa: Cfa::RGGB,
            black: [0.0; 4],
            white: 10_000.0,
            data,
        }
    }

    struct Setup {
        dir: PathBuf,
        lib: Option<Library>,
        roll: RollId,
        fake: Fake,
        files: Vec<PathBuf>,
        negatives: Vec<ImageF32>,
    }

    impl Setup {
        /// A library with a roll and `frames` triplets known to the fake decoder.
        fn new(label: &str, frames: u64) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "gtp-import-triplets-{label}-{}-{}",
                std::process::id(),
                FrameId::new()
            ));
            let lib = Library::create(&dir.join("lib"), "Triplets").unwrap();
            let roll = roll_create(
                &lib,
                RollInput {
                    name: "Camera".into(),
                    ..Default::default()
                },
            )
            .unwrap()
            .id;
            let mut fake = Fake(HashMap::new());
            let mut files = Vec::new();
            let mut negatives = Vec::new();
            for frame in 0..frames {
                let negative = synthetic::negative(
                    frame + 1,
                    &Params {
                        width: W,
                        height: H,
                        rebate: [10; 4],
                        pattern: Pattern::Blobs,
                        ..Params::default()
                    },
                )
                .unwrap()
                .image;
                for (lit, name) in ["r", "g", "b"].iter().enumerate() {
                    let path = dir.join(format!("incoming/f{frame}{name}.NEF"));
                    fake.0.insert(path.clone(), Ok(exposure(&negative, lit)));
                    files.push(path);
                }
                negatives.push(negative);
            }
            Self {
                dir,
                lib: Some(lib),
                roll,
                fake,
                files,
                negatives,
            }
        }

        fn lib(&self) -> &Library {
            self.lib.as_ref().unwrap()
        }
    }

    impl Drop for Setup {
        fn drop(&mut self) {
            self.lib = None;
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[derive(Default)]
    struct Events {
        changed: Mutex<u32>,
        cancel_after: Option<(u32, CancelFlag)>,
    }

    impl LibraryEvents for Events {
        fn library_changed(&self, _: Option<RollId>) {
            let mut n = self.changed.lock().unwrap();
            *n += 1;
            if let Some((after, flag)) = &self.cancel_after {
                if *n >= *after {
                    flag.cancel();
                }
            }
        }
    }

    fn run(s: &Setup, paths: &[PathBuf]) -> Result<ImportResult, AppError> {
        let (ctx, _) = JobCtx::standalone();
        import_triplets(s.lib(), s.roll, paths, &s.fake, &ctx, &Events::default())
    }

    /// A bare-light picture of `w` x `h`: the light falls off towards the left and right edges, red
    /// most, green less, blue not at all.
    fn bare_light(w: u32, h: u32) -> ImageF32 {
        let mut data = Vec::new();
        for _y in 0..h {
            for x in 0..w {
                let u = (x as f32 + 0.5) / w as f32 * 2.0 - 1.0;
                let edge = u * u;
                data.extend([1.0 - 0.6 * edge, 1.0 - 0.3 * edge, 1.0]);
            }
        }
        ImageF32::new(w, h, 3, data).unwrap()
    }

    /// Puts the three exposures of a bare-light capture into the fake decoder under `name`.
    fn add_bare_light(s: &mut Setup, name: &str, light: &ImageF32) -> [PathBuf; 3] {
        let paths = ["r", "g", "b"].map(|c| s.dir.join(format!("flat/{name}{c}.NEF")));
        for (lit, path) in paths.iter().enumerate() {
            s.fake.0.insert(path.clone(), Ok(exposure(light, lit)));
        }
        paths
    }

    fn attach(
        s: &Setup,
        paths: &[PathBuf; 3],
    ) -> Result<crate::services::flat_field::FlatFieldInfo, AppError> {
        crate::services::flat_field::flat_field_attach(
            s.lib(),
            s.roll,
            [&paths[0], &paths[1], &paths[2]],
            &s.fake,
        )
    }

    /// The width of the carrier down both sides of [`in_a_carrier`]: narrow enough to pass for a
    /// scanner's holder too.
    const CARRIER: u32 = 14;

    /// One triplet of a negative with an opaque film carrier down both sides, which lets a little
    /// light through. The top and bottom of the rebate stay in view.
    fn in_a_carrier(label: &str) -> Setup {
        let mut s = Setup::new(label, 1);
        let mut seen = s.negatives[0].clone();
        for (i, pixel) in seen.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if !(CARRIER..W - CARRIER).contains(&(i as u32 % W)) {
                pixel.fill(0.002);
            }
        }
        for (lit, path) in s.files.clone().into_iter().enumerate() {
            s.fake.0.insert(path, Ok(exposure(&seen, lit)));
        }
        s
    }

    /// The automatic points of the frame's film alone, on the base and crop of `recipe`.
    fn film_only(s: &Setup, id: FrameId, recipe: &Recipe) -> Invert {
        let sources = s.lib().read(|c| c.sources_of(id)).unwrap();
        let mut image = read_scan(s.lib(), &sources, None).unwrap();
        gtp_negative::normalize(&mut image, recipe.base.rgb).unwrap();
        for (i, pixel) in image.data.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            if !(CARRIER..W - CARRIER).contains(&(i as u32 % W)) {
                pixel.fill(f32::NAN);
            }
        }
        let geometry = Geometry {
            crop: recipe.geometry.crop,
            ..Geometry::default()
        };
        let film = gtp_edit::apply_geometry(&image, &geometry).unwrap();
        let measure = if recipe.invert.combine.is_some() {
            gtp_negative::auto_levels_combined
        } else {
            gtp_negative::auto_levels
        };
        measure(
            &film,
            gtp_negative::DEFAULT_LOW_PERCENTILE,
            gtp_negative::DEFAULT_HIGH_PERCENTILE,
        )
        .unwrap()
    }

    /// The white points are those of the film, not of the carrier.
    fn assert_of_the_film(s: &Setup, id: FrameId, got: &Recipe, context: &str) {
        let want = film_only(s, id, got);
        for c in 0..3 {
            let off = (got.invert.white[c] - want.white[c]).abs();
            assert!(off <= 0.05, "{context}: {:?}, film {want:?}", got.invert);
        }
    }

    /// The same files and roll as frame `id`, without a saved recipe.
    fn without_recipe(s: &Setup, id: FrameId) -> FrameId {
        s.lib()
            .write(|c| {
                let mut frame = c.get_frame(id)?;
                let sources = c.sources_of(id)?;
                frame.id = FrameId::new();
                frame.index_in_roll += 100;
                c.insert_frame(&frame)?;
                for mut source in sources {
                    source.frame_id = frame.id;
                    c.insert_source(&source)?;
                }
                Ok(frame.id)
            })
            .unwrap()
    }

    fn thumbnail_pixels(s: &Setup, develop: &DevelopService, id: FrameId) -> Vec<u8> {
        let path = s.lib().resolve(&thumb_rel(id)).unwrap();
        if path.exists() {
            std::fs::remove_file(&path).unwrap();
        }
        let jpeg = ThumbnailService::default()
            .thumbnail(develop, s.lib(), id)
            .unwrap();
        jpeg_decoder::Decoder::new(jpeg.as_slice())
            .decode()
            .unwrap()
    }

    fn exported_pixels(s: &Setup, id: FrameId, name: &str) -> Vec<u16> {
        let options = ExportOptions {
            format: ExportFormat::Tiff16,
            space: OutputSpace::Srgb,
            jpeg_quality: 90,
            dest_dir: s.dir.join("out").display().to_string(),
            template: name.into(),
            write_metadata: false,
            long_edge: None,
            colour: ExportColour::Auto,
            content: ExportContent::Converted,
            negative_ir: false,
        };
        let (ctx, _) = JobCtx::standalone();
        let result = export_frames(
            s.lib(),
            &DevelopService::default(),
            &[id],
            &options,
            true,
            &ctx,
        )
        .unwrap();
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        read_tiff16(Path::new(&result.files[0].path), &Limits::default())
            .unwrap()
            .data
    }

    fn set_film_type(s: &Setup, film_type: FilmType) {
        let input = RollInput {
            name: "Camera".into(),
            film_type,
            ..Default::default()
        };
        roll_update(s.lib(), s.roll, input).unwrap();
    }

    #[test]
    fn every_service_leaves_the_carrier_out_of_a_triplet_and_of_a_scan() {
        let s = in_a_carrier("carrier");
        let id = run(&s, &s.files).unwrap().frames[0];
        let stored = |id| s.lib().read(|c| c.load_recipe(id)).unwrap();
        let imported = stored(id).unwrap();
        assert_of_the_film(&s, id, &imported, "import");

        let develop = DevelopService::default();
        let found = develop.analyze(s.lib(), id, None).unwrap().auto_recipe;
        assert_of_the_film(&s, id, &found, "develop analyze");

        // A frame never edited is rendered with the automatic recipe: the same pictures as with
        // that recipe saved.
        let bare = without_recipe(&s, id);
        let saved = without_recipe(&s, id);
        save_recipe(s.lib(), saved, found).unwrap();
        assert_eq!(
            thumbnail_pixels(&s, &develop, bare),
            thumbnail_pixels(&s, &develop, saved),
            "thumbnail"
        );
        assert!(
            exported_pixels(&s, bare, "bare") == exported_pixels(&s, saved, "saved"),
            "export"
        );

        // A colour recipe on a black-and-white roll is fitted again, by each of the three that
        // load it.
        set_film_type(&s, FilmType::BwSilver);
        type Load<'a> = &'a dyn Fn();
        let by_open: Load = &|| drop(develop.open(s.lib(), id).unwrap());
        let by_thumbnail: Load = &|| drop(thumbnail_pixels(&s, &DevelopService::default(), id));
        let by_export: Load = &|| drop(exported_pixels(&s, id, "fitted"));
        for (context, load) in [
            ("open", by_open),
            ("thumbnail", by_thumbnail),
            ("export", by_export),
        ] {
            s.lib().write(|c| c.save_recipe(id, &imported)).unwrap();
            load();
            let fitted = stored(id).unwrap();
            assert!(fitted.invert.combine.is_some(), "{context}");
            assert_of_the_film(&s, id, &fitted, context);
        }

        // The very same picture from a scanner loses the carrier as its holder's strips, and its
        // white points get the margin.
        set_film_type(&s, FilmType::ColorNegative);
        let sources = s.lib().read(|c| c.sources_of(id)).unwrap();
        let merged = read_scan(s.lib(), &sources, None).unwrap();
        let path = s.dir.join("incoming/scan.tif");
        std::fs::create_dir_all(s.dir.join("incoming")).unwrap();
        write_tiff16(&path, &from_f32_linear(&merged), Compression::None).unwrap();
        let (ctx, _) = JobCtx::standalone();
        let scanned = import_tiffs(s.lib(), s.roll, &[path], &ctx, &Events::default()).unwrap();
        let scan = scanned.frames[0];
        let develop = DevelopService::default();
        for (context, recipe) in [
            ("import", stored(scan).unwrap()),
            (
                "develop analyze",
                develop.analyze(s.lib(), scan, None).unwrap().auto_recipe,
            ),
        ] {
            let film = film_only(&s, scan, &recipe);
            let want = with_scan_margin(film);
            for c in 0..3 {
                assert!(
                    (recipe.invert.white[c] - want.white[c]).abs() <= 0.02,
                    "{context}: {:?}, film {film:?}",
                    recipe.invert
                );
            }
            // With the whole crop, the carrier would set the white points.
            let mut whole = read_scan(
                s.lib(),
                &s.lib().read(|c| c.sources_of(scan)).unwrap(),
                None,
            )
            .unwrap();
            gtp_negative::normalize(&mut whole, recipe.base.rgb).unwrap();
            let geometry = Geometry {
                crop: recipe.geometry.crop,
                ..Geometry::default()
            };
            let counted = gtp_negative::auto_levels(
                &gtp_edit::apply_geometry(&whole, &geometry).unwrap(),
                gtp_negative::DEFAULT_LOW_PERCENTILE,
                gtp_negative::DEFAULT_HIGH_PERCENTILE,
            )
            .unwrap();
            assert!(
                counted.white[0] > film.white[0] + 0.5,
                "{context}: {counted:?}, film {film:?}"
            );
        }
    }

    #[test]
    fn a_roll_with_a_flat_field_loads_its_triplet_frames_corrected_and_keeps_the_originals() {
        let mut s = Setup::new("flat-load", 1);
        let flat_paths = add_bare_light(&mut s, "a", &bare_light(W, H));
        let info = attach(&s, &flat_paths).unwrap();
        assert_eq!((info.frame_width, info.frame_height), (W, H));
        assert_eq!(
            info.sources,
            ["flat/ar.NEF", "flat/ag.NEF", "flat/ab.NEF"].map(|n| n
                .rsplit('/')
                .next()
                .unwrap()
                .to_owned())
        );
        assert!(s.lib().read(|c| c.get_roll(s.roll)).unwrap().has_flat_field);

        let result = run(&s, &s.files).unwrap();
        assert!(result.warnings.is_empty(), "{:?}", result.warnings);
        let id = result.frames[0];
        let sources = s.lib().read(|c| c.sources_of(id)).unwrap();
        let flat = s.lib().read(|c| c.get_flat_field(s.roll)).unwrap().unwrap();

        // The stored originals are the raw planes; loading with the flat field divides them.
        let raw = read_scan(s.lib(), &sources, None).unwrap();
        let corrected = read_scan(s.lib(), &sources, Some(&flat)).unwrap();
        let at = |image: &ImageF32, x: usize, y: usize, ch: usize| {
            image.data[(y * W as usize + x) * 3 + ch]
        };
        let (y, edge, centre) = (H as usize / 2, 3usize, W as usize / 2);
        // At the centre nothing changes; at the left edge red is lifted most, blue not at all.
        for ch in 0..3 {
            let ratio = at(&corrected, centre, y, ch) / at(&raw, centre, y, ch);
            assert!((ratio - 1.0).abs() < 0.03, "centre, channel {ch}: {ratio}");
        }
        let lift = |ch: usize| at(&corrected, edge, y, ch) / at(&raw, edge, y, ch);
        assert!(
            lift(0) > lift(1) && lift(1) > lift(2),
            "{} {} {}",
            lift(0),
            lift(1),
            lift(2)
        );
        assert!(
            (lift(2) - 1.0).abs() < 0.05 && lift(0) > 1.5,
            "{} {}",
            lift(0),
            lift(2)
        );

        // Develop opens the frame corrected too (its proxy is built from the corrected picture).
        let develop = DevelopService::default();
        let info = develop.open(s.lib(), id).unwrap();
        assert_eq!((info.width, info.height), (W, H));

        // Without the flat field the same frame loads as the raw picture.
        s.lib().write(|c| c.clear_flat_field(s.roll)).unwrap();
        let plain = read_scan(s.lib(), &sources, None).unwrap();
        assert_eq!(plain, raw);
    }

    #[test]
    fn a_flat_field_of_another_size_is_refused_when_frames_exist_and_skipped_for_a_later_frame() {
        let mut s = Setup::new("flat-size", 1);
        run(&s, &s.files).unwrap();
        let small = add_bare_light(&mut s, "small", &bare_light(100, 70));
        let err = attach(&s, &small).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert!(!s.lib().read(|c| c.get_roll(s.roll)).unwrap().has_flat_field);

        // On a roll with no frames it is accepted; a frame of another size then imports without it.
        let mut empty = Setup::new("flat-skip", 1);
        let small = add_bare_light(&mut empty, "small", &bare_light(100, 70));
        attach(&empty, &small).unwrap();
        let result = run(&empty, &empty.files).unwrap();
        assert_eq!(result.frames.len(), 1, "the frame is still imported");
        assert_eq!(
            result.warnings.iter().map(|w| w.kind).collect::<Vec<_>>(),
            [ImportWarningKind::FlatFieldSkipped]
        );
    }

    #[test]
    fn attaching_a_flat_field_measures_an_automatic_base_again_and_leaves_one_picked_by_hand() {
        let mut s = Setup::new("flat-base", 2);
        run(&s, &s.files).unwrap();
        let before = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert!(before.film_base_confidence.is_some(), "an automatic base");
        let flat_paths = add_bare_light(&mut s, "a", &bare_light(W, H));
        attach(&s, &flat_paths).unwrap();
        assert!(crate::services::flat_field::remeasure_roll_base(s.lib(), s.roll).unwrap());
        let after = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert!(after.film_base_rgb.is_some() && after.film_base_confidence.is_some());
        assert_ne!(
            after.film_base_rgb, before.film_base_rgb,
            "measured on the corrected frame"
        );

        // A base picked by hand is not touched.
        crate::services::roll_frame::roll_set_film_base(s.lib(), s.roll, Some([0.7, 0.5, 0.3]))
            .unwrap();
        assert!(!crate::services::flat_field::remeasure_roll_base(s.lib(), s.roll).unwrap());
        let kept = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert_eq!(kept.film_base_rgb, Some([0.7, 0.5, 0.3]));
        assert_eq!(kept.film_base_confidence, None);
    }
    /// The share of the centre's light that reaches (`x`, `y`): all of it in the middle, 85 % at
    /// the border, the same for every colour.
    fn dim_border(x: u32, y: u32) -> f32 {
        let u = ((x as f32 + 0.5) / W as f32 * 2.0 - 1.0).abs();
        let v = ((y as f32 + 0.5) / H as f32 * 2.0 - 1.0).abs();
        1.0 - 0.15 * ((u.max(v) - 0.4) / 0.35).clamp(0.0, 1.0)
    }

    /// A roll with a flat field and one triplet of calibrated film with a rebate all round, which
    /// reads about 0.93 on the sensor where the light is dim and `clear` once divided by the flat
    /// field, in every channel.
    fn calibrated(label: &str, clear: f32) -> Setup {
        let mut s = Setup::new(label, 1);
        let data: Vec<f32> = (0..H)
            .flat_map(|y| (0..W).flat_map(move |x| [dim_border(x, y); 3]))
            .collect();
        let paths = add_bare_light(&mut s, "a", &ImageF32::new(W, H, 3, data).unwrap());
        attach(&s, &paths).unwrap();
        let film = synthetic::negative(
            1,
            &Params {
                width: W,
                height: H,
                base: [0.8; 3],
                rebate: [10; 4],
                pattern: Pattern::Blobs,
                ..Params::default()
            },
        )
        .unwrap()
        .image;
        // The fake camera records 0.9 of what it is given.
        let data = film.data.iter().enumerate().map(|(i, value)| {
            let pixel = (i / 3) as u32;
            value / 0.8 * clear * dim_border(pixel % W, pixel / W) / 0.9
        });
        let seen = ImageF32::new(W, H, 3, data.collect()).unwrap();
        for (lit, path) in s.files.clone().into_iter().enumerate() {
            s.fake.0.insert(path, Ok(exposure(&seen, lit)));
        }
        s
    }

    fn assert_base_is(s: &Setup, clear: f32, context: &str) {
        let roll = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        let base = roll.film_base_rgb.unwrap();
        for value in base {
            assert!(
                (value / clear - 1.0).abs() <= 0.01,
                "{context} {clear}: {base:?}"
            );
        }
        assert!(!roll.film_base_uncertain(), "{context} {clear}: {base:?}");
    }

    #[test]
    fn calibrated_clear_film_behind_a_flat_field_is_the_base_of_an_imported_triplet() {
        for clear in [1.03, 1.09] {
            let s = calibrated("flat-clear", clear);

            let id = run(&s, &s.files).unwrap().frames[0];
            assert_base_is(&s, clear, "imported");

            // Develop measures the same base on its own copy of the frame.
            crate::services::roll_frame::roll_set_film_base(s.lib(), s.roll, None).unwrap();
            let develop = DevelopService::default();
            let found = develop.analyze(s.lib(), id, None).unwrap();
            for value in found.base_rgb {
                assert!((value / clear - 1.0).abs() <= 0.01, "{:?}", found.base_rgb);
            }

            // And so does measuring again after a flat field.
            s.lib()
                .write(|c| {
                    let mut roll = c.get_roll(s.roll)?;
                    roll.film_base_rgb = Some([0.5; 3]);
                    roll.film_base_confidence = Some(0.9);
                    c.update_roll(&roll)
                })
                .unwrap();
            assert!(crate::services::flat_field::remeasure_roll_base(s.lib(), s.roll).unwrap());
            assert_base_is(&s, clear, "measured again");
        }
    }

    #[test]
    fn three_triplets_become_three_frames_with_three_single_channel_originals_each() {
        let s = Setup::new("three", 3);
        let result = run(&s, &s.files).unwrap();
        assert_eq!(result.frames.len(), 3);
        assert!(result.skipped.is_empty());
        assert!(result.warnings.is_empty());
        assert_eq!(result.frame_ms.len(), 3);

        for (i, id) in result.frames.iter().enumerate() {
            let frame = s.lib().read(|c| c.get_frame(*id)).unwrap();
            assert_eq!(frame.kind, FrameKind::RgbTriplet);
            assert_eq!((frame.width, frame.height, frame.has_ir), (W, H, false));
            assert_eq!(frame.index_in_roll, i as u32 + 1);

            let sources = s.lib().read(|c| c.sources_of(*id)).unwrap();
            // The catalog may list them in any order: each role appears once, with its own file.
            for (role, name) in [
                (SourceRole::R, "r.tif"),
                (SourceRole::G, "g.tif"),
                (SourceRole::B, "b.tif"),
            ] {
                let of_role: Vec<_> = sources.iter().filter(|s| s.role == role).collect();
                assert_eq!(of_role.len(), 1, "{role:?}");
                assert!(
                    of_role[0].rel_path.ends_with(name),
                    "{}",
                    of_role[0].rel_path
                );
            }
            assert_eq!(sources.len(), 3);
            for source in &sources {
                let path = s.lib().resolve(Path::new(&source.rel_path)).unwrap();
                assert!(path.is_file());
                assert!(std::fs::metadata(&path).unwrap().permissions().readonly());
                let plane = read_tiff16(&path, &Limits::default()).unwrap();
                assert_eq!((plane.width, plane.height, plane.channels), (W, H, 1));
                assert_eq!(source.sha256.len(), 64);
            }
            let thumb = s.lib().resolve(&crate::library_fs::thumb_rel(*id)).unwrap();
            assert!(thumb.is_file());
        }
    }

    #[test]
    fn a_stored_frame_loads_as_the_merged_picture_with_each_channel_from_its_exposure() {
        let s = Setup::new("merged", 1);
        let result = run(&s, &s.files).unwrap();
        let id = result.frames[0];
        let sources = s.lib().read(|c| c.sources_of(id)).unwrap();
        let image = read_scan(s.lib(), &sources, None).unwrap();
        assert_eq!((image.width, image.height, image.channels), (W, H, 3));
        for channel in 0..3 {
            let exposure = s.fake.0[&s.files[channel]].as_ref().unwrap();
            let want = demosaic_channel(exposure, channel).unwrap();
            for (i, w) in want.data.iter().enumerate() {
                let got = image.data[i * 3 + channel];
                assert!(
                    (got - w).abs() < 2.0 / 65_535.0,
                    "channel {channel} sample {i}"
                );
            }
        }
        // The Develop view opens it: the proxy is built from the merged picture.
        let develop = DevelopService::default();
        let info = develop.open(s.lib(), id).unwrap();
        assert_eq!((info.width, info.height), (W, H));
        // The negatives the fake was built from are different frames, so channels differ.
        assert_ne!(s.negatives[0].data[0], 0.0);
    }

    #[test]
    fn the_first_frame_sets_the_rolls_film_base() {
        let s = Setup::new("base", 2);
        assert_eq!(
            s.lib().read(|c| c.get_roll(s.roll)).unwrap().film_base_rgb,
            None
        );
        run(&s, &s.files).unwrap();
        let roll = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert!(roll.film_base_rgb.is_some());
        assert!(roll.film_base_confidence.is_some());
    }

    #[test]
    fn camera_triplets_are_never_colour_balanced_and_store_no_roll_balance() {
        let axes = |s: &Setup, id| {
            let r = s.lib().read(|c| c.load_recipe(id)).unwrap().unwrap();
            [r.color.red_cyan, r.color.green_magenta, r.color.blue_yellow]
        };
        // A roll without a balance gets none from triplets, and no warning about it.
        let s = Setup::new("no-balance", 2);
        let result = run(&s, &s.files).unwrap();
        assert_eq!(result.frames.len(), 2);
        assert!(s
            .lib()
            .read(|c| c.get_roll(s.roll))
            .unwrap()
            .color_balance
            .is_none());
        assert!(result.warnings.is_empty());
        for id in &result.frames {
            assert_eq!(axes(&s, *id), [0.0; 3]);
        }

        // A roll that has one (from scanner frames) does not give it to a triplet.
        let s = Setup::new("has-balance", 1);
        s.lib()
            .write(|c| c.store_roll_color_balance(s.roll, [7.0, -3.0, 5.0]))
            .unwrap();
        let result = run(&s, &s.files).unwrap();
        assert_eq!(axes(&s, result.frames[0]), [0.0; 3]);
        let roll = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert_eq!(roll.color_balance, Some([7.0, -3.0, 5.0]));
    }

    #[test]
    fn a_bad_triplet_is_skipped_with_all_three_files_and_the_rest_go_on() {
        let mut s = Setup::new("skip", 3);
        s.fake.0.insert(
            s.files[4].clone(),
            Err(AppError::new(
                ErrorCode::UnsupportedFormat,
                "not a camera file",
            )),
        );
        let result = run(&s, &s.files).unwrap();
        assert_eq!(result.frames.len(), 2);
        assert_eq!(result.skipped.len(), 3);
        assert!(result
            .skipped
            .iter()
            .all(|f| f.reason == SkipReason::Unsupported));
        let skipped: Vec<_> = result.skipped.iter().map(|f| f.path.as_str()).collect();
        assert!(skipped.iter().all(|p| p.contains("f1")), "{skipped:?}");
        // No folder or thumbnail is left for the skipped triplet.
        assert_eq!(
            s.lib()
                .read(|c| c.count_frames(Some(s.roll), None, false))
                .unwrap(),
            2
        );
        let originals = s.lib().root().join("originals").join(s.roll.to_string());
        assert_eq!(std::fs::read_dir(&originals).unwrap().count(), 2);
    }

    #[test]
    fn exposures_of_different_sizes_missing_files_and_oversized_files_are_skipped_by_their_reason()
    {
        let mut s = Setup::new("reasons", 3);
        // Frame 0: a green exposure of another size.
        let mut small = s.fake.0[&s.files[1]].clone().unwrap();
        small.width = 100;
        small.data.truncate(100 * H as usize);
        s.fake.0.insert(s.files[1].clone(), Ok(small));
        // Frame 1: a file that is not there.
        s.fake.0.remove(&s.files[3]);
        // Frame 2: a file above the size limit.
        s.fake.0.insert(
            s.files[6].clone(),
            Err(AppError::new(
                ErrorCode::InvalidInput,
                "This camera file is larger than the app accepts.",
            )),
        );
        let result = run(&s, &s.files).unwrap();
        assert!(result.frames.is_empty());
        let reasons: Vec<SkipReason> = result.skipped.iter().map(|f| f.reason).collect();
        assert_eq!(reasons[..3], [SkipReason::Unsupported; 3]);
        assert_eq!(reasons[3..6], [SkipReason::Unreadable; 3]);
        assert_eq!(reasons[6..], [SkipReason::TooLarge; 3]);
    }

    #[test]
    fn a_cancel_keeps_the_finished_frames_and_leaves_nothing_of_the_unfinished_one() {
        let s = Setup::new("cancel", 4);
        let (ctx, flag) = JobCtx::standalone();
        let events = Events {
            cancel_after: Some((2, flag)),
            ..Events::default()
        };
        let err = import_triplets(s.lib(), s.roll, &s.files, &s.fake, &ctx, &events).unwrap_err();
        assert_eq!(err.code, ErrorCode::Cancelled);
        assert_eq!(
            s.lib()
                .read(|c| c.count_frames(Some(s.roll), None, false))
                .unwrap(),
            2
        );
        let originals = s.lib().root().join("originals").join(s.roll.to_string());
        assert_eq!(std::fs::read_dir(&originals).unwrap().count(), 2);
    }

    #[test]
    fn a_count_that_is_not_a_multiple_of_three_is_refused_before_anything_is_read() {
        let s = Setup::new("count", 1);
        for n in [0usize, 1, 2, 4] {
            let paths: Vec<PathBuf> = s.files.iter().cycle().take(n).cloned().collect();
            let err = run(&s, &paths).unwrap_err();
            assert_eq!(err.code, ErrorCode::InvalidInput, "{n}");
        }
        assert_eq!(
            s.lib()
                .read(|c| c.count_frames(Some(s.roll), None, false))
                .unwrap(),
            0
        );
    }

    #[test]
    fn a_roll_that_is_not_there_stops_the_job() {
        let s = Setup::new("noroll", 1);
        let (ctx, _) = JobCtx::standalone();
        let err = import_triplets(
            s.lib(),
            RollId::new(),
            &s.files,
            &s.fake,
            &ctx,
            &Events::default(),
        )
        .unwrap_err();
        assert_eq!(err.code, ErrorCode::NotFound);
    }

    #[test]
    fn warnings_of_the_merge_are_reported_for_their_frame() {
        let mut s = Setup::new("warn", 1);
        // Clip the red-lit exposure: every red photosite at the white level.
        let mut red = s.fake.0[&s.files[0]].clone().unwrap();
        for y in 0..H as usize {
            for x in 0..W as usize {
                if Cfa::RGGB.color_at(x, y) == 0 {
                    red.data[y * W as usize + x] = 10_000;
                }
            }
        }
        s.fake.0.insert(s.files[0].clone(), Ok(red));
        let result = run(&s, &s.files).unwrap();
        assert_eq!(result.frames.len(), 1);
        assert_eq!(result.warnings.len(), 1);
        assert_eq!(result.warnings[0].frame_id, result.frames[0]);
        let ImportWarningKind::Clipped { channel, per_mille } = result.warnings[0].kind else {
            unreachable!("{:?}", result.warnings[0]);
        };
        assert_eq!(channel, gtp_core::TripletChannel::Red);
        assert!(per_mille > 900, "{per_mille}");
    }

    #[test]
    fn the_warning_kinds_map_one_to_one() {
        use gtp_core::TripletChannel;

        let pairs = [
            (
                TripletWarning::ExposureTimeMismatch,
                ImportWarningKind::ExposureTimeMismatch,
            ),
            (TripletWarning::IsoMismatch, ImportWarningKind::IsoMismatch),
            (
                TripletWarning::ApertureMismatch,
                ImportWarningKind::ApertureMismatch,
            ),
            (
                TripletWarning::Clipped {
                    channel: TripletChannel::Blue,
                    fraction: 0.0125,
                },
                ImportWarningKind::Clipped {
                    channel: TripletChannel::Blue,
                    per_mille: 13,
                },
            ),
        ];
        for (warning, kind) in pairs {
            assert_eq!(warning_kind(&warning), kind);
        }
    }

    #[test]
    fn verify_accepts_a_triplet_frame() {
        let s = Setup::new("verify", 1);
        run(&s, &s.files).unwrap();
        let (ctx, _) = JobCtx::standalone();
        let verified = crate::services::verify::verify_library(s.lib(), &ctx).unwrap();
        assert!(verified.problems.is_empty(), "{:?}", verified.problems);
        assert_eq!(verified.files_checked, 3);
    }

    /// Imports the first three real triplets of the private D600 session into a temporary library
    /// and records the time of each frame against the 10 s budget (specification section 11). Run by
    /// hand with `cargo test -p gtp-app --release -- --ignored --nocapture import_triplets`.
    #[test]
    #[ignore = "reads the private D600 samples"]
    fn the_real_d600_roll_imports_within_the_budget() {
        let samples = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../samples/private/Mamiya 645 Kodak Gold 200 120 Trichrome RGB");
        let files: Vec<PathBuf> = (4652..4661)
            .map(|n| samples.join(format!("DSC_{n}.NEF")))
            .collect();
        if !files[0].is_file() {
            eprintln!("no private samples; skipped");
            return;
        }
        let s = Setup::new("real", 0);
        let (ctx, _) = JobCtx::standalone();
        let result = import_triplets(
            s.lib(),
            s.roll,
            &files,
            &gtp_io::RawlerDecoder,
            &ctx,
            &Events::default(),
        )
        .unwrap();
        eprintln!(
            "frame_ms {:?}, warnings {:?}",
            result.frame_ms, result.warnings
        );
        assert_eq!(result.frames.len(), 3);
        assert!(result.skipped.is_empty());
        assert!(
            result.frame_ms.iter().all(|ms| *ms <= 10_000),
            "{:?}",
            result.frame_ms
        );
        for id in &result.frames {
            let sources = s.lib().read(|c| c.sources_of(*id)).unwrap();
            let image = read_scan(s.lib(), &sources, None).unwrap();
            assert_eq!((image.width, image.height, image.channels), (6016, 4016, 3));
        }
    }
    /// Writes the files with an EXIF that says f/`f_number` (the fake decoder does not read them).
    fn write_exif(paths: &[PathBuf], f_number: (u32, u32)) {
        for path in paths {
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(
                path,
                gtp_ingest::testing::tiff_with_exposure((1, 60), 200, f_number),
            )
            .unwrap();
        }
    }

    #[test]
    fn a_flat_field_made_from_files_remembers_their_exposure_and_keeps_no_files() {
        let mut s = Setup::new("flat-exposure", 0);
        let with = add_bare_light(&mut s, "a", &bare_light(W, H));
        write_exif(&with, (56, 10));
        let info = attach(&s, &with).unwrap();
        assert_eq!(
            info.exposure,
            gtp_core::ExposureInfo {
                exposure_time: Some(gtp_core::ExposureRatio { num: 1, den: 60 }),
                iso: Some(200),
                f_number: Some(gtp_core::ExposureRatio { num: 56, den: 10 }),
            }
        );
        let flat = s.lib().read(|c| c.get_flat_field(s.roll)).unwrap().unwrap();
        assert_eq!(flat.exposure, info.exposure);
        assert!(flat.files.is_empty(), "the files are only read");
        assert_eq!(
            s.lib()
                .read(|c| c.get_roll(s.roll))
                .unwrap()
                .flat_field_f_number,
            Some(gtp_core::ExposureRatio { num: 56, den: 10 })
        );

        // Files without EXIF give an unknown exposure, and the roll shows no aperture.
        let without = add_bare_light(&mut s, "b", &bare_light(W, H));
        let info = attach(&s, &without).unwrap();
        assert!(info.exposure.is_empty());
        assert_eq!(
            s.lib()
                .read(|c| c.get_roll(s.roll))
                .unwrap()
                .flat_field_f_number,
            None
        );
    }

    #[test]
    fn a_frame_at_another_aperture_than_the_flat_field_warns_and_an_unknown_one_does_not() {
        let mut s = Setup::new("flat-aperture", 3);
        let flat_paths = add_bare_light(&mut s, "a", &bare_light(W, H));
        write_exif(&flat_paths, (56, 10));
        attach(&s, &flat_paths).unwrap();
        write_exif(&s.files[0..3], (8, 1));
        write_exif(&s.files[3..6], (112, 20)); // f/5.6 as another fraction
                                               // The third frame's files do not exist: no EXIF.

        let unknown = add_bare_light(&mut s, "b", &bare_light(W, H));
        let apertures = |paths: &[PathBuf]| -> Vec<ImportWarningKind> {
            run(&s, paths)
                .unwrap()
                .warnings
                .into_iter()
                .map(|w| w.kind)
                .collect()
        };
        assert_eq!(
            apertures(&s.files[0..3]),
            [ImportWarningKind::FlatFieldApertureDiffers {
                flat: gtp_core::ExposureRatio { num: 56, den: 10 },
                frame: gtp_core::ExposureRatio { num: 8, den: 1 },
            }]
        );
        assert!(apertures(&s.files[3..6]).is_empty(), "the same aperture");
        assert!(apertures(&s.files[6..9]).is_empty(), "an unknown aperture");

        // A flat field of unknown aperture warns of nothing either.
        attach(&s, &unknown).unwrap();
        assert!(apertures(&s.files[0..3]).is_empty());
    }
    #[test]
    fn importing_a_flat_field_over_one_with_kept_files_removes_those_files() {
        let mut s = Setup::new("flat-replace-kept", 0);
        let paths = add_bare_light(&mut s, "a", &bare_light(W, H));
        attach(&s, &paths).unwrap();
        // The roll's flat field now keeps a file, as a captured one does.
        let rel = crate::library_fs::flat_field_rel(s.roll).join("r-old.NEF");
        let kept = s.lib().resolve(&rel).unwrap();
        std::fs::create_dir_all(kept.parent().unwrap()).unwrap();
        std::fs::write(&kept, b"kept").unwrap();
        let mut flat = s.lib().read(|c| c.get_flat_field(s.roll)).unwrap().unwrap();
        flat.files = vec![rel.to_string_lossy().replace('\\', "/")];
        s.lib().write(|c| c.set_flat_field(s.roll, &flat)).unwrap();

        let again = add_bare_light(&mut s, "b", &bare_light(W, H));
        attach(&s, &again).unwrap();
        assert!(!kept.exists(), "the replaced flat field's file is removed");
        assert!(!kept.parent().unwrap().exists(), "and its empty folder");
        assert!(s
            .lib()
            .read(|c| c.get_flat_field(s.roll))
            .unwrap()
            .unwrap()
            .files
            .is_empty());
    }

    #[test]
    fn a_black_triplet_and_one_of_carrier_only_are_imported_all_the_same() {
        let mut s = Setup::new("no-base", 2);
        for (frame, value) in [0.0, 0.012].into_iter().enumerate() {
            let negative = ImageF32::new(W, H, 3, vec![value; (W * H * 3) as usize]).unwrap();
            for lit in 0..3 {
                let path = s.files[frame * 3 + lit].clone();
                s.fake.0.insert(path, Ok(exposure(&negative, lit)));
            }
        }
        let result = run(&s, &s.files).unwrap();
        assert_eq!(result.frames.len(), 2);
        assert!(result.skipped.is_empty());
        assert!(result.base_is_guess);
        for id in result.frames {
            assert!(s.lib().read(|c| c.load_recipe(id)).unwrap().is_some());
        }
    }

    #[test]
    fn a_base_that_cannot_be_measured_again_is_kept() {
        let s = Setup::new("flat-fail", 1);
        let result = run(&s, &s.files).unwrap();
        let before = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert!(before.film_base_confidence.is_some());
        // The first frame's red original goes missing.
        let sources = s.lib().read(|c| c.sources_of(result.frames[0])).unwrap();
        let red = sources.iter().find(|f| f.role == SourceRole::R).unwrap();
        let red = s.lib().resolve(Path::new(&red.rel_path)).unwrap();
        std::fs::rename(&red, red.with_extension("gone")).unwrap();

        assert!(crate::services::flat_field::remeasure_roll_base(s.lib(), s.roll).is_err());
        let after = s.lib().read(|c| c.get_roll(s.roll)).unwrap();
        assert_eq!(
            (after.film_base_rgb, after.film_base_confidence),
            (before.film_base_rgb, before.film_base_confidence)
        );
    }
}
