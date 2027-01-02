//! The negative as an export writes it (P-46): the values as stored, never converted. A scan is its
//! file's own 16-bit values; a camera capture is its three planes joined, divided by the roll's
//! flat field when that fits. The infrared plane, when asked for, goes into a second file.

use std::path::{Path, PathBuf};

use gtp_core::{AppError, ErrorCode, Frame, SourceFile, SourceRole};
use gtp_io::{from_f32_linear, read_tiff16, write_negative_tiff16, ExportMetadata, Limits, Tiff16};

use crate::services::develop::read_scan;
use crate::services::export::{free_path, MAX_SUFFIX};
use crate::services::library::Library;

fn read_source(library: &Library, source: &SourceFile) -> Result<Tiff16, AppError> {
    let path = library.resolve(Path::new(&source.rel_path))?;
    read_tiff16(&path, &Limits::default())
}

/// The picture of the negative of `frame`, full size and in the stored orientation.
pub(crate) fn read_negative(
    library: &Library,
    frame: &Frame,
    sources: &[SourceFile],
) -> Result<Tiff16, AppError> {
    if let Some(scan) = sources.iter().find(|s| s.role == SourceRole::Rgb) {
        // The stored values themselves, with no trip through floating point.
        return read_source(library, scan);
    }
    // A camera capture is read as everywhere else, so the flat field is the same one. A value the
    // division lifts above the maximum is cut off there: nothing is rescaled.
    let flat = library.read(|c| c.get_flat_field(frame.roll_id))?;
    Ok(from_f32_linear(&read_scan(
        library,
        sources,
        flat.as_ref(),
    )?))
}

/// The infrared plane of a frame, as stored. Every error names the infrared, so that it is not
/// taken for a fault of the scan.
pub(crate) fn read_negative_ir(
    library: &Library,
    sources: &[SourceFile],
) -> Result<Tiff16, AppError> {
    let source = sources
        .iter()
        .find(|s| s.role == SourceRole::Ir)
        .ok_or_else(|| AppError::new(ErrorCode::NotFound, "This frame has no infrared file."))?;
    let plane = read_source(library, source).map_err(|err| {
        AppError::new(err.code, "The infrared file of this frame cannot be read.").with_details(
            format!("{} {}", err.message, err.details.unwrap_or_default()),
        )
    })?;
    if plane.channels != 1 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "The infrared file of this frame is not a single channel.",
        )
        .with_details(format!("{} channels", plane.channels)));
    }
    Ok(plane)
}

/// The first of `stem.ext` with `stem_IR.ext`, `stem (2).ext` with `stem (2)_IR.ext`, ... of which
/// neither exists, so that the two files of a frame keep the same number.
fn free_pair(dir: &Path, name: &str) -> Result<(PathBuf, PathBuf), AppError> {
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, ""));
    for n in 1..=MAX_SUFFIX {
        let numbered = match n {
            1 => stem.to_owned(),
            _ => format!("{stem} ({n})"),
        };
        let picture = dir.join(format!("{numbered}.{ext}"));
        let infrared = dir.join(format!("{numbered}_IR.{ext}"));
        if !picture.exists() && !infrared.exists() {
            return Ok((picture, infrared));
        }
    }
    Err(AppError::new(ErrorCode::Io, "No free file name was found.")
        .with_details(dir.join(name).display().to_string()))
}

/// Writes the negative into `dir` under `name`, and the infrared plane beside it when there is one;
/// returns the files, the picture first. Nothing existing is overwritten, and a pair is written
/// whole or not at all.
pub(crate) fn write_negative(
    dir: &Path,
    name: &str,
    picture: &Tiff16,
    infrared: Option<&Tiff16>,
    metadata: Option<&ExportMetadata>,
) -> Result<Vec<PathBuf>, AppError> {
    let Some(infrared) = infrared else {
        let path = free_path(dir, name)?;
        write_negative_tiff16(&path, picture, metadata)?;
        return Ok(vec![path]);
    };
    let (path, ir_path) = free_pair(dir, name)?;
    write_negative_tiff16(&path, picture, metadata)?;
    if let Err(err) = write_negative_tiff16(&ir_path, infrared, metadata) {
        // The picture was written by this export a moment ago: half a pair is not kept.
        if let Err(remove) = std::fs::remove_file(&path) {
            tracing::warn!(path = %path.display(), error = %remove, "half a pair left behind");
        }
        return Err(err);
    }
    Ok(vec![path, ir_path])
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Mutex};

    use gtp_core::recipe::{Crop, OutputSpace};
    use gtp_core::testing::synthetic::Params;
    use gtp_core::{
        AppError, ErrorCode, ExportResult, ExposureInfo, FlatField, Frame, FrameFlag, FrameId,
        FrameKind, JobId, JobResult, SourceFile, SourceRole,
    };
    use gtp_io::{read_tiff16, write_tiff16, Compression, Limits, Tiff16};

    use crate::jobs::{CancelFlag, JobCtx, JobSink};
    use crate::library_fs::originals_rel;
    use crate::services::counters;
    use crate::services::export::{
        export_frames, ExportColour, ExportContent, ExportFormat, ExportOptions, DEFAULT_TEMPLATE,
    };
    use crate::services::testkit::Fixture;

    const WIDTH: u32 = 331;
    const HEIGHT: u32 = 211;

    fn negative(dir: &Path) -> ExportOptions {
        ExportOptions {
            format: ExportFormat::Tiff16,
            space: OutputSpace::Srgb,
            jpeg_quality: 90,
            dest_dir: dir.display().to_string(),
            template: DEFAULT_TEMPLATE.into(),
            write_metadata: true,
            long_edge: None,
            colour: ExportColour::Auto,
            content: ExportContent::Negative,
            negative_ir: false,
        }
    }

    fn with_ir(dir: &Path) -> ExportOptions {
        ExportOptions {
            negative_ir: true,
            ..negative(dir)
        }
    }

    fn run(t: &Fixture, ids: &[FrameId], options: &ExportOptions) -> ExportResult {
        let (ctx, _) = JobCtx::standalone();
        export_frames(&t.library, &t.service, ids, options, true, &ctx).unwrap()
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        found.sort();
        found
    }

    fn tiff(path: &Path) -> Tiff16 {
        read_tiff16(path, &Limits::default()).unwrap()
    }

    /// Samples from 0 to the maximum (every 16-bit value once there are enough of them), shifted
    /// by `shift` so that two images differ.
    fn ramp(channels: u8, shift: u16) -> Tiff16 {
        let len = (WIDTH * HEIGHT) as usize * usize::from(channels);
        let data = (0..len)
            .map(|i| ((i * 65535 / (len - 1)) as u16).wrapping_add(shift))
            .collect();
        Tiff16 {
            width: WIDTH,
            height: HEIGHT,
            channels,
            data,
        }
    }

    fn source(t: &Fixture, id: FrameId, role: SourceRole) -> PathBuf {
        let sources = t.library.read(|c| c.sources_of(id)).unwrap();
        let found = sources.iter().find(|s| s.role == role).unwrap();
        t.library.resolve(Path::new(&found.rel_path)).unwrap()
    }

    fn replace(t: &Fixture, id: FrameId, role: SourceRole, image: &Tiff16) {
        write_tiff16(&source(t, id, role), image, Compression::None).unwrap();
    }

    /// A scanned frame whose originals are exactly `ramp`s, with an infrared plane when asked.
    fn scan(t: &Fixture, index: u32, infrared: bool) -> FrameId {
        let id = t.frame_params(
            index,
            &Params {
                width: WIDTH,
                height: HEIGHT,
                with_ir: infrared,
                ..Params::default()
            },
        );
        replace(t, id, SourceRole::Rgb, &ramp(3, 0));
        if infrared {
            replace(t, id, SourceRole::Ir, &ramp(1, 7));
        }
        id
    }

    const PLANES: [(SourceRole, u16); 3] = [
        (SourceRole::R, 0),
        (SourceRole::G, 11_000),
        (SourceRole::B, 23_000),
    ];

    /// A camera capture: three one-channel originals.
    fn capture(t: &Fixture, index: u32) -> FrameId {
        let id = FrameId::new();
        let frame = Frame {
            id,
            roll_id: t.roll,
            index_in_roll: index,
            kind: FrameKind::RgbTriplet,
            width: WIDTH,
            height: HEIGHT,
            has_ir: false,
            note: String::new(),
            flag: FrameFlag::None,
            created_at: String::new(),
            edited_at: None,
        };
        let sources: Vec<SourceFile> = PLANES
            .iter()
            .enumerate()
            .map(|(n, (role, shift))| {
                let rel = originals_rel(t.roll, id).join(format!("{n}.tif"));
                let path = t.library.resolve(&rel).unwrap();
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                write_tiff16(&path, &ramp(1, *shift), Compression::None).unwrap();
                SourceFile {
                    frame_id: id,
                    role: *role,
                    rel_path: rel.to_string_lossy().replace('\\', "/"),
                    sha256: String::new(),
                    bytes: 0,
                }
            })
            .collect();
        t.library
            .write(|c| {
                c.insert_frame(&frame)?;
                for source in &sources {
                    c.insert_source(source)?;
                }
                Ok(())
            })
            .unwrap();
        id
    }

    /// The three planes of [`capture`] joined, as stored.
    fn joined() -> Tiff16 {
        let [r, g, b] = PLANES.map(|(_, shift)| ramp(1, shift).data);
        Tiff16 {
            width: WIDTH,
            height: HEIGHT,
            channels: 3,
            data: (0..r.len()).flat_map(|i| [r[i], g[i], b[i]]).collect(),
        }
    }

    /// A flat field of even light, `light` per channel, for frames of `width` x [`HEIGHT`].
    fn set_flat_field(t: &Fixture, width: u32, light: [f32; 3]) {
        let flat = FlatField {
            grid_w: 2,
            grid_h: 2,
            frame_w: width,
            frame_h: HEIGHT,
            light: light.repeat(4),
            sources: Vec::new(),
            exposure: ExposureInfo::default(),
            files: Vec::new(),
            created_at: None,
        };
        t.library
            .write(|c| c.set_flat_field(t.roll, &flat))
            .unwrap();
    }

    #[test]
    fn a_negative_of_a_scan_is_the_stored_values_whatever_the_recipe_says() {
        let t = Fixture::new("negative-scan");
        let id = scan(&t, 1, false);
        let mut recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        recipe.geometry.crop = Crop {
            x: 0.1,
            y: 0.2,
            w: 0.5,
            h: 0.4,
        };
        recipe.geometry.angle_deg = 3.0;
        recipe.geometry.rot90 = 1;
        recipe.geometry.flip_h = true;
        recipe.output.sharpen.amount = 1.0;
        t.library.write(|c| c.save_recipe(id, &recipe)).unwrap();
        let before = std::fs::read(source(&t, id, SourceRole::Rgb)).unwrap();
        let out = t.dir.join("out");
        // Everything that applies to a converted picture only, set to something else.
        let options = ExportOptions {
            format: ExportFormat::Jpeg,
            space: OutputSpace::Prophoto,
            jpeg_quality: 1,
            long_edge: Some(256),
            template: "{index:03}_{ext}.{ext}".into(),
            ..negative(&out)
        };
        let result = run(&t, &[id], &options);
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert_eq!(names(&out), ["001_tif.tif"]);
        assert_eq!(result.files.len(), 1);
        assert!(result.files[0].path.ends_with("001_tif.tif"));
        assert_eq!(tiff(&out.join("001_tif.tif")), ramp(3, 0));
        assert_eq!(
            std::fs::read(source(&t, id, SourceRole::Rgb)).unwrap(),
            before,
            "the original is not touched"
        );
    }

    #[test]
    fn the_infrared_goes_into_a_second_file_with_the_same_values() {
        let t = Fixture::new("negative-ir");
        let id = scan(&t, 1, true);
        let originals = |t: &Fixture| {
            [SourceRole::Rgb, SourceRole::Ir].map(|r| std::fs::read(source(t, id, r)).unwrap())
        };
        let before = originals(&t);
        let out = t.dir.join("out");
        let result = run(&t, &[id], &with_ir(&out));
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert_eq!(names(&out), ["Roll_001.tif", "Roll_001_IR.tif"]);
        assert_eq!(tiff(&out.join("Roll_001.tif")), ramp(3, 0));
        assert_eq!(tiff(&out.join("Roll_001_IR.tif")), ramp(1, 7));
        let written: Vec<(FrameId, bool)> = result
            .files
            .iter()
            .map(|f| (f.frame_id, f.path.ends_with("_IR.tif")))
            .collect();
        assert_eq!(written, [(id, false), (id, true)]);
        assert_eq!(result.frame_ms.len(), 1, "one time per frame");
        assert!(originals(&t) == before, "the originals are not touched");

        let off = t.dir.join("off");
        assert_eq!(run(&t, &[id], &negative(&off)).files.len(), 1);
        assert_eq!(names(&off), ["Roll_001.tif"]);
    }

    #[test]
    fn a_capture_is_written_as_stored_without_a_flat_field() {
        let t = Fixture::new("negative-capture");
        let id = capture(&t, 1);
        let out = t.dir.join("out");
        // The box for the infrared changes nothing for a frame without one.
        let result = run(&t, &[id], &with_ir(&out));
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        assert_eq!(names(&out), ["Roll_001.tif"]);
        assert_eq!(tiff(&out.join("Roll_001.tif")), joined());
    }

    #[test]
    fn a_capture_is_divided_by_the_flat_field_and_cut_off_at_the_maximum() {
        let t = Fixture::new("negative-flat");
        let id = capture(&t, 1);
        // Light whose quotients are whole numbers, so no rounding decides the values.
        set_flat_field(&t, WIDTH, [0.5, 1.0, 0.25]);
        let out = t.dir.join("out");
        run(&t, &[id], &negative(&out));
        let mut expected = joined();
        for (i, v) in expected.data.iter_mut().enumerate() {
            let factor = [2, 1, 4][i % 3];
            *v = u16::try_from(u32::from(*v) * factor).unwrap_or(u16::MAX);
        }
        assert_eq!(tiff(&out.join("Roll_001.tif")), expected);
    }

    #[test]
    fn a_flat_field_of_another_size_leaves_a_capture_as_stored() {
        let t = Fixture::new("negative-flat-size");
        let id = capture(&t, 1);
        set_flat_field(&t, WIDTH + 1, [0.5, 0.5, 0.5]);
        let out = t.dir.join("out");
        run(&t, &[id], &negative(&out));
        assert_eq!(tiff(&out.join("Roll_001.tif")), joined());
    }

    #[test]
    fn a_negative_has_the_metadata_when_asked_and_never_a_profile() {
        /// The TIFF tag of an embedded ICC profile.
        const ICC: exif::Tag = exif::Tag(exif::Context::Tiff, 34675);
        let t = Fixture::new("negative-tags");
        let id = scan(&t, 1, true);
        let tags = |path: PathBuf| {
            let mut reader = std::io::BufReader::new(std::fs::File::open(path).unwrap());
            let exif = exif::Reader::new()
                .read_from_container(&mut reader)
                .unwrap();
            let has = |tag| exif.get_field(tag, exif::In::PRIMARY).is_some();
            (has(ICC), has(exif::Tag::Software))
        };
        for on in [true, false] {
            let out = t.dir.join(format!("out-{on}"));
            let options = ExportOptions {
                write_metadata: on,
                ..with_ir(&out)
            };
            run(&t, &[id], &options);
            for name in ["Roll_001.tif", "Roll_001_IR.tif"] {
                assert_eq!(tags(out.join(name)), (false, on), "{name}, metadata {on}");
            }
        }
        // The converted picture does carry a profile: the check above can see one.
        let out = t.dir.join("converted");
        let converted = ExportOptions {
            content: ExportContent::Converted,
            ..negative(&out)
        };
        run(&t, &[id], &converted);
        assert_eq!(tags(out.join("Roll_001.tif")), (true, true));
    }

    #[test]
    fn a_pair_takes_the_first_number_at_which_both_names_are_free() {
        let t = Fixture::new("negative-names");
        let id = scan(&t, 1, true);
        let out = t.dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        // The infrared name alone is taken, then the picture name of the next number, then the
        // infrared name of the one after.
        let taken = ["Roll_001_IR.tif", "Roll_001 (2).tif", "Roll_001 (3)_IR.tif"];
        for name in taken {
            std::fs::write(out.join(name), name).unwrap();
        }
        let result = run(&t, &[id, id], &with_ir(&out));
        assert!(result.failed.is_empty(), "{:?}", result.failed);
        let written: Vec<&str> = result
            .files
            .iter()
            .map(|f| Path::new(&f.path).file_name().unwrap().to_str().unwrap())
            .collect();
        assert_eq!(
            written,
            [
                "Roll_001 (4).tif",
                "Roll_001 (4)_IR.tif",
                "Roll_001 (5).tif",
                "Roll_001 (5)_IR.tif"
            ]
        );
        assert_eq!(names(&out).len(), 7, "nothing else was made");
        for name in taken {
            assert_eq!(std::fs::read(out.join(name)).unwrap(), name.as_bytes());
        }
    }

    #[test]
    fn without_an_infrared_file_to_write_only_the_picture_name_counts() {
        let t = Fixture::new("negative-names-single");
        let with = scan(&t, 1, true);
        let without = scan(&t, 2, false);
        let out = t.dir.join("out");
        std::fs::create_dir_all(&out).unwrap();
        for name in ["Roll_001_IR.tif", "Roll_002_IR.tif"] {
            std::fs::write(out.join(name), name).unwrap();
        }
        run(&t, &[with], &negative(&out));
        run(&t, &[without], &with_ir(&out));
        assert_eq!(
            names(&out),
            [
                "Roll_001.tif",
                "Roll_001_IR.tif",
                "Roll_002.tif",
                "Roll_002_IR.tif"
            ]
        );
        // A second time round, the picture's own name is taken.
        run(&t, &[without], &with_ir(&out));
        assert!(out.join("Roll_002 (2).tif").exists());
    }

    #[test]
    fn a_frame_whose_infrared_cannot_be_read_writes_nothing_and_the_others_carry_on() {
        let t = Fixture::new("negative-ir-bad");
        let missing = scan(&t, 1, true);
        std::fs::remove_file(source(&t, missing, SourceRole::Ir)).unwrap();
        let damaged = scan(&t, 2, true);
        std::fs::write(source(&t, damaged, SourceRole::Ir), b"not a TIFF").unwrap();
        let colour = scan(&t, 3, true);
        replace(&t, colour, SourceRole::Ir, &ramp(3, 0));
        let good = scan(&t, 4, true);
        let bad = [missing, damaged, colour];
        let out = t.dir.join("out");
        let result = run(&t, &[missing, damaged, colour, good], &with_ir(&out));
        assert_eq!(names(&out), ["Roll_004.tif", "Roll_004_IR.tif"]);
        assert!(result.files.iter().all(|f| f.frame_id == good));
        assert_eq!(
            result.failed.iter().map(|f| f.frame_id).collect::<Vec<_>>(),
            bad
        );
        for failed in &result.failed {
            assert!(failed.message.contains("infrared"), "{}", failed.message);
        }
        // Without the box the infrared is not read, so the picture is written.
        let off = t.dir.join("off");
        assert_eq!(run(&t, &bad, &negative(&off)).files.len(), 3);
    }

    #[test]
    fn a_frame_without_its_scan_fails_and_writes_nothing() {
        let t = Fixture::new("negative-no-scan");
        let id = scan(&t, 1, true);
        std::fs::remove_file(source(&t, id, SourceRole::Rgb)).unwrap();
        let bare = t.bare(2);
        let out = t.dir.join("out");
        let result = run(&t, &[id, bare], &with_ir(&out));
        assert_eq!(result.failed.len(), 2);
        assert!(names(&out).is_empty());
    }

    #[test]
    fn a_failed_second_write_takes_the_first_file_away() {
        let t = Fixture::new("negative-second-write");
        let first = scan(&t, 1, true);
        let second = scan(&t, 2, true);
        let out = t.dir.join("out");
        // A folder where the infrared file's temporary file would go: its write fails.
        std::fs::create_dir_all(out.join("Roll_001_IR.tif.gtp-tmp")).unwrap();
        let result = run(&t, &[first, second], &with_ir(&out));
        assert_eq!(
            result.failed.iter().map(|f| f.frame_id).collect::<Vec<_>>(),
            [first]
        );
        assert!(result.files.iter().all(|f| f.frame_id == second));
        assert_eq!(
            names(&out),
            ["Roll_001_IR.tif.gtp-tmp", "Roll_002.tif", "Roll_002_IR.tif"]
        );
    }

    /// Records the progress and cancels the job once it reaches `at`.
    struct CancelAt {
        at: f32,
        flag: Mutex<Option<CancelFlag>>,
        seen: Mutex<Vec<f32>>,
    }

    impl JobSink for CancelAt {
        fn progress(&self, _: JobId, _: &str, fraction: f32) {
            self.seen.lock().unwrap().push(fraction);
            if fraction >= self.at {
                if let Some(flag) = self.flag.lock().unwrap().as_ref() {
                    flag.cancel();
                }
            }
        }
        fn done(&self, _: JobId, _: JobResult) {}
        fn error(&self, _: JobId, _: AppError) {}
    }

    /// The progress of an export of three frames with infrared, cancelled at `at`.
    fn cancelled_at(label: &str, at: f32) -> (Result<ExportResult, AppError>, Vec<f32>, Fixture) {
        let t = Fixture::new(label);
        let ids: Vec<FrameId> = (1..=3).map(|i| scan(&t, i, true)).collect();
        let sink = Arc::new(CancelAt {
            at,
            flag: Mutex::new(None),
            seen: Mutex::new(Vec::new()),
        });
        let (ctx, flag) = JobCtx::standalone_with(sink.clone());
        *sink.flag.lock().unwrap() = Some(flag);
        let result = export_frames(
            &t.library,
            &t.service,
            &ids,
            &with_ir(&t.dir.join("out")),
            true,
            &ctx,
        );
        let seen = sink.seen.lock().unwrap().clone();
        (result, seen, t)
    }

    #[test]
    fn a_cancel_is_heeded_before_a_pair_is_written() {
        // The second frame has been read at 5/9 and is about to be written.
        let (result, _, t) = cancelled_at("negative-cancel", 0.55);
        assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
        assert_eq!(
            names(&t.dir.join("out")),
            ["Roll_001.tif", "Roll_001_IR.tif"]
        );

        let (result, seen, _t) = cancelled_at("negative-progress", 2.0);
        assert_eq!(result.unwrap().files.len(), 6);
        assert_eq!(seen.first(), Some(&0.0));
        assert_eq!(seen.last(), Some(&1.0));
        assert!(seen.windows(2).all(|w| w[0] <= w[1]), "{seen:?}");
    }

    #[test]
    fn a_negative_is_not_logged_or_counted_and_a_frame_still_needs_export() {
        let t = Fixture::new("negative-log");
        let id = scan(&t, 1, true);
        let needs = |t: &Fixture| {
            t.library
                .read(|c| c.count_frames(Some(t.roll), None, true))
                .unwrap()
        };
        let exported_at = |t: &Fixture| t.library.read(|c| c.last_exports(&[id])).unwrap();

        run(&t, &[id], &with_ir(&t.dir.join("first")));
        assert!(exported_at(&t).is_empty());
        assert!(t.library.read(|c| c.exports_of(id)).unwrap().is_empty());
        let counted = counters::read(&t.library).unwrap();
        assert_eq!(counted.frames_exported, 0);
        assert!(counted.first_export_at.is_none());

        // Exported, then edited: the catalog's times are whole seconds.
        let converted = ExportOptions {
            content: ExportContent::Converted,
            ..negative(&t.dir.join("converted"))
        };
        run(&t, &[id], &converted);
        let at = exported_at(&t);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        let recipe = t.service.analyze(&t.library, id, None).unwrap().auto_recipe;
        t.library.write(|c| c.save_recipe(id, &recipe)).unwrap();
        assert_eq!(needs(&t), 1);

        run(&t, &[id], &with_ir(&t.dir.join("second")));
        assert_eq!(needs(&t), 1, "a negative is not an export of the picture");
        assert_eq!(exported_at(&t), at);
        assert_eq!(counters::read(&t.library).unwrap().frames_exported, 1);
    }

    #[test]
    fn options_saved_without_a_content_mean_the_converted_picture() {
        let json = r#"{"format":"jpeg","space":"srgb","jpeg_quality":90,"dest_dir":"D:/Out","template":"x"}"#;
        let options: ExportOptions = serde_json::from_str(json).unwrap();
        assert_eq!(options.content, ExportContent::Converted);
        assert!(!options.negative_ir);
        let new = json.replace('}', r#","content":"negative","negative_ir":true}"#);
        let options: ExportOptions = serde_json::from_str(&new).unwrap();
        assert_eq!(options.content, ExportContent::Negative);
        assert!(options.negative_ir);
    }
}
