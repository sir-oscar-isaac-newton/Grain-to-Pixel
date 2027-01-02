//! Measures the rows of the performance budgets (specification section 11) on real files, through
//! the public services as the app calls them. It prints figures and asserts no time: it is not a
//! gate. Every test is ignored; run them in release, one at a time:
//!
//! ```text
//! cargo test -p gtp-app --release --test budgets -- --ignored --nocapture --test-threads=1
//! ```
//!
//! Inputs, read only and copied into a temporary folder before use:
//!
//! - `GTP_BUDGET_SCANS`: a folder of 16-bit scan TIFFs with an infrared plane. `GTP_BUDGET_SCAN`
//!   names one of them; without it the first by name is used.
//! - `GTP_BUDGET_TRIPLETS`: a folder of camera NEFs, three to a frame in name order.
//! - `GTP_BUDGET_RUNS`: how many times each figure is taken (default 5).
//!
//! `make_the_window_libraries` writes the libraries that
//! `tools/scripts/budgets/measure-window.mjs` starts the real app with.
//!
//! `prepare_the_export_memory_library` and `export_for_peak_memory` are the two halves of the
//! memory measurement of `tools/scripts/budgets/run-budgets.ps1 -ExportMemory`, which watches the
//! second one's process from outside. `measure-window.mjs` also uses the first to make the
//! libraries with an imported scan that it opens in the app.
//!
//! For a run limited to fewer cores, start the process with that affinity and set
//! `RAYON_NUM_THREADS` too: rayon does not look at the affinity on Windows.

// Test code (convention: tests may unwrap and print); clippy.toml only exempts `#[test]`
// functions, not the helpers of an integration-test file.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::print_stderr)]

use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use gtp_app::library_fs::{originals_rel, thumb_rel};
use gtp_app::services::develop::{save_recipe, DevelopInfo, DevelopService};
use gtp_app::services::export::{
    export_frames, ExportColour, ExportContent, ExportFormat, ExportOptions, DEFAULT_TEMPLATE,
};
use gtp_app::services::import::import_tiffs_with_look;
use gtp_app::services::import_triplets::import_triplets_with_look;
use gtp_app::services::library::Library;
use gtp_app::services::roll_frame::{frames_of_roll, roll_create, roll_list, RollInput};
use gtp_app::{JobKind, JobManager, JobSink, LibraryEvents, RawlerDecoder};
use gtp_core::recipe::{Crop, DustCleaner, OutputSpace};
use gtp_core::testing::TempDir;
use gtp_core::{
    AppError, Frame, FrameFlag, FrameId, FrameKind, ImageF32, JobId, JobResult, Look, Recipe,
    RollId, SourceFile, SourceRole,
};
use gtp_io::{encode_jpeg, read_tiff16, sha256_file, write_tiff16, Compression, Limits};

const SCANS_VAR: &str = "GTP_BUDGET_SCANS";
const SCAN_VAR: &str = "GTP_BUDGET_SCAN";
const TRIPLETS_VAR: &str = "GTP_BUDGET_TRIPLETS";
const RUNS_VAR: &str = "GTP_BUDGET_RUNS";
/// The library folder shared by the two halves of the memory measurement.
const MEMORY_LIBRARY_VAR: &str = "GTP_BUDGET_LIBRARY";
/// `tiff16` (default) or `jpeg`, for `export_for_peak_memory`.
const FORMAT_VAR: &str = "GTP_BUDGET_FORMAT";
/// `auto` (default) or `every_tool`, for `prepare_the_export_memory_library`.
const RECIPE_VAR: &str = "GTP_BUDGET_RECIPE";

/// The long edges the Develop view asks for while a slider moves and after it is let go.
const DRAG_EDGE: u32 = 1600;
const RELEASE_EDGE: u32 = 2048;
/// Slider positions rendered per recipe.
const SLIDER_STEPS: u32 = 30;
/// The size of the region asked for at 1:1, in pixels of the picture.
const REGION: (f32, f32) = (2400.0, 1600.0);

fn print(line: &str) {
    eprintln!("budget | {line}");
}

fn runs() -> usize {
    std::env::var(RUNS_VAR)
        .ok()
        .and_then(|n| n.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(5)
}

fn machine() {
    print(&format!(
        "threads: available_parallelism {}, rayon {}, RAYON_NUM_THREADS {}",
        std::thread::available_parallelism().map_or(0, std::num::NonZero::get),
        rayon::current_num_threads(),
        std::env::var("RAYON_NUM_THREADS").unwrap_or_else(|_| "unset".into()),
    ));
    if cfg!(debug_assertions) {
        print("WARNING: this is a debug build; the figures mean nothing");
    }
}

/// Prints the median and the worst of `times`.
fn report(label: &str, times: &[Duration]) {
    let mut sorted: Vec<f64> = times.iter().map(|t| t.as_secs_f64() * 1000.0).collect();
    sorted.sort_by(f64::total_cmp);
    let n = sorted.len();
    let median = (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0;
    print(&format!(
        "{label}: median {median:.0} ms, worst {:.0} ms, best {:.0} ms, n={n}",
        sorted[n - 1],
        sorted[0],
    ));
}

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let value = work();
    (value, start.elapsed())
}

/// The folder named by `var`, or `None` with a line saying what is missing.
fn folder(var: &str) -> Option<PathBuf> {
    let dir = std::env::var_os(var).map(PathBuf::from);
    match dir {
        Some(dir) if dir.is_dir() => Some(dir),
        Some(_) => {
            print(&format!("skipped: {var} is not a folder"));
            None
        }
        None => {
            print(&format!("skipped: set {var} to the folder of the files"));
            None
        }
    }
}

/// The files of `dir` with one of `extensions`, by name.
fn files(dir: &Path, extensions: &[&str]) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| {
            path.extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| extensions.iter().any(|x| e.eq_ignore_ascii_case(x)))
        })
        .collect();
    found.sort();
    found
}

/// The scan to measure with, copied into `into`.
fn copy_scan(into: &Path) -> Option<PathBuf> {
    let dir = folder(SCANS_VAR)?;
    let source = match std::env::var_os(SCAN_VAR) {
        Some(name) => dir.join(name),
        None => files(&dir, &["tif", "tiff"]).into_iter().next()?,
    };
    let name = source.file_name().unwrap();
    let copy = into.join(name);
    std::fs::copy(&source, &copy).unwrap();
    print(&format!(
        "scan file {} ({:.0} MB)",
        name.to_string_lossy(),
        std::fs::metadata(&copy).unwrap().len() as f64 / 1e6
    ));
    Some(copy)
}

/// `count` triplets copied into `into`.
fn copy_triplets(into: &Path, count: usize) -> Option<Vec<PathBuf>> {
    let dir = folder(TRIPLETS_VAR)?;
    let all = files(&dir, &["nef"]);
    let take = (all.len() / 3).min(count) * 3;
    if take == 0 {
        print("skipped: no triplet in the folder");
        return None;
    }
    Some(
        all[..take]
            .iter()
            .map(|source| {
                let copy = into.join(source.file_name().unwrap());
                std::fs::copy(source, &copy).unwrap();
                copy
            })
            .collect(),
    )
}

struct Quiet;

impl LibraryEvents for Quiet {
    fn library_changed(&self, _: Option<RollId>) {}
}

struct Collect(Mutex<mpsc::Sender<Result<JobResult, AppError>>>);

impl JobSink for Collect {
    fn progress(&self, _: JobId, _: &str, _: f32) {}
    fn done(&self, _: JobId, result: JobResult) {
        let _ = self.0.lock().unwrap().send(Ok(result));
    }
    fn error(&self, _: JobId, error: AppError) {
        let _ = self.0.lock().unwrap().send(Err(error));
    }
}

/// Runs `work` as a job of the app's job manager and waits for its result.
fn job(
    kind: JobKind,
    work: impl FnOnce(&gtp_app::JobCtx) -> Result<JobResult, AppError> + Send + 'static,
) -> JobResult {
    let (sender, receiver) = mpsc::channel();
    let jobs = JobManager::new(Arc::new(Collect(Mutex::new(sender))));
    jobs.spawn(kind, work).unwrap();
    receiver
        .recv_timeout(Duration::from_secs(600))
        .unwrap()
        .unwrap()
}

fn new_library(dir: &Path) -> (Arc<Library>, RollId) {
    let library = Library::create(dir, "Budgets").unwrap();
    let roll = roll_create(
        &library,
        RollInput {
            name: "Budgets".into(),
            ..RollInput::default()
        },
    )
    .unwrap();
    (Arc::new(library), roll.id)
}

/// Imports scans as the app does; returns the frames and the time the job gave each.
fn import_scans(
    library: &Arc<Library>,
    roll: RollId,
    paths: Vec<PathBuf>,
) -> (Vec<FrameId>, Vec<u32>) {
    let library = Arc::clone(library);
    let result = job(JobKind::Import, move |ctx| {
        import_tiffs_with_look(&library, roll, &paths, ctx, &Quiet, Look::Neutral)
            .map(JobResult::Imported)
    });
    let JobResult::Imported(result) = result else {
        panic!("not an import");
    };
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    (result.frames, result.frame_ms)
}

/// A library holding the one scan, with its frame.
fn library_with_scan(temp: &Path) -> Option<(Arc<Library>, FrameId)> {
    let scan = copy_scan(temp)?;
    let (library, roll) = new_library(&temp.join("library"));
    let (frames, _) = import_scans(&library, roll, vec![scan]);
    Some((library, frames[0]))
}

/// Says the size of the frame, and checks that it has infrared and that nkscan's cleaner runs on
/// it: a figure "with dust removal" means nothing when it fell back.
fn check_cleaning(info: &DevelopInfo) {
    print(&format!(
        "frame {} x {} ({:.1} MP), infrared {}, dust {:?} enabled {}, fallback {:?}",
        info.width,
        info.height,
        f64::from(info.width) * f64::from(info.height) / 1e6,
        info.has_ir,
        info.recipe.dust.cleaner,
        info.recipe.dust.enabled,
        info.dust_fallback,
    ));
    assert!(info.has_ir, "the scan needs an infrared plane");
    assert!(info.recipe.dust.enabled && info.recipe.dust.cleaner == DustCleaner::Nkscan);
    assert_eq!(info.dust_fallback, None, "nkscan's cleaner did not run");
}

/// `recipe` with the tools that cost the most switched on.
fn every_tool(recipe: &Recipe) -> Recipe {
    let mut recipe = recipe.clone();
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
    recipe
}

/// Opening, the automatic analysis, a moving slider and the 1:1 view, for one frame.
fn develop_rows(library: &Library, frame: FrameId, label: &str, cleaning: bool) {
    let mut open = Vec::new();
    let mut first_picture = Vec::new();
    let mut analysis = Vec::new();
    for _ in 0..runs() {
        // A new service has nothing cached, as for a frame not looked at before.
        let service = DevelopService::default();
        let (info, opened) = timed(|| service.open(library, frame).unwrap());
        let (_, rendered) = timed(|| {
            service
                .render(library, frame, &info.recipe, RELEASE_EDGE, 1)
                .unwrap()
        });
        let (_, analysed) = timed(|| service.analyze(library, frame, None).unwrap());
        open.push(opened);
        first_picture.push(opened + rendered);
        analysis.push(analysed);
    }
    report(
        &format!("{label}: open (decode, proxy, dust cleaning if any)"),
        &open,
    );
    report(
        &format!("{label}: open plus the first {RELEASE_EDGE} px picture"),
        &first_picture,
    );
    report(
        &format!("{label}: automatic analysis on the cached proxy"),
        &analysis,
    );

    if cleaning {
        let without: Vec<Duration> = (0..runs())
            .map(|_| {
                let service = DevelopService::default();
                service.set_dust_removal(false);
                timed(|| service.open(library, frame).unwrap()).1
            })
            .collect();
        report(&format!("{label}: open with dust removal off"), &without);
    }

    let service = DevelopService::default();
    let info = service.open(library, frame).unwrap();
    let mut seq = 0;
    for (name, base) in [
        ("automatic recipe", info.recipe.clone()),
        ("every tool on", every_tool(&info.recipe)),
    ] {
        seq += 1;
        service
            .render(library, frame, &base, DRAG_EDGE, seq)
            .unwrap();
        let times: Vec<Duration> = (0..SLIDER_STEPS)
            .map(|step| {
                let mut recipe = base.clone();
                recipe.tone.exposure_ev += 0.02 * (step + 1) as f32;
                seq += 1;
                timed(|| {
                    service
                        .render(library, frame, &recipe, DRAG_EDGE, seq)
                        .unwrap()
                })
                .1
            })
            .collect();
        report(
            &format!("{label}: slider change, {DRAG_EDGE} px preview, {name}"),
            &times,
        );
    }

    detail_rows(library, frame, &info, label);
}

/// The 1:1 view: the first region after a change, and a region of the picture already rendered.
fn detail_rows(library: &Library, frame: FrameId, info: &DevelopInfo, label: &str) {
    for (name, base) in [
        ("automatic recipe", info.recipe.clone()),
        ("every tool on", every_tool(&info.recipe)),
    ] {
        let crop = base.geometry.crop;
        let w = (REGION.0 / (info.width as f32 * crop.w)).min(1.0);
        let h = (REGION.1 / (info.height as f32 * crop.h)).min(1.0);
        let region = |x: f32, y: f32| Crop { x, y, w, h };
        let service = DevelopService::default();
        service.open(library, frame).unwrap();
        let mut first = Vec::new();
        let mut after_edit = Vec::new();
        let mut later = Vec::new();
        let mut seq = 0;
        let mut size = (0, 0);
        for _ in 0..runs() {
            // Nothing rendered and nothing kept: the whole scan is decoded and rendered.
            service.release_detail();
            seq += 1;
            let (bytes, time) = timed(|| {
                service
                    .render_detail(library, frame, &base, region(0.2, 0.2), seq)
                    .unwrap()
            });
            size = (
                u32::from_le_bytes(bytes[8..12].try_into().unwrap()),
                u32::from_le_bytes(bytes[12..16].try_into().unwrap()),
            );
            first.push(time);
            let mut edited = base.clone();
            edited.tone.exposure_ev += 0.1;
            seq += 1;
            after_edit.push(
                timed(|| {
                    service
                        .render_detail(library, frame, &edited, region(0.2, 0.2), seq)
                        .unwrap()
                })
                .1,
            );
            for (x, y) in [(0.0, 0.0), (0.3, 0.4), (1.0 - w, 1.0 - h)] {
                seq += 1;
                later.push(
                    timed(|| {
                        service
                            .render_detail(library, frame, &edited, region(x, y), seq)
                            .unwrap()
                    })
                    .1,
                );
            }
        }
        print(&format!("{label}: 1:1 region {} x {} px", size.0, size.1));
        report(
            &format!("{label}: 1:1 first region, nothing kept, {name}"),
            &first,
        );
        report(
            &format!("{label}: 1:1 first region after a tone edit (kept picture), {name}"),
            &after_edit,
        );
        report(
            &format!("{label}: 1:1 region from the rendered picture, {name}"),
            &later,
        );
    }
}

fn export_options(dir: &Path, format: ExportFormat) -> ExportOptions {
    ExportOptions {
        format,
        // The spaces of the two export presets the app starts with.
        space: match format {
            ExportFormat::Tiff16 => OutputSpace::Prophoto,
            ExportFormat::Jpeg => OutputSpace::Srgb,
        },
        jpeg_quality: 90,
        dest_dir: dir.to_string_lossy().into_owned(),
        template: DEFAULT_TEMPLATE.into(),
        write_metadata: true,
        long_edge: None,
        colour: ExportColour::Auto,
        content: ExportContent::Converted,
        negative_ir: false,
    }
}

/// Exports one frame as the export job does; returns the job's time for it, the wall time of the
/// job and the size of the file, and removes the file.
fn export_once(
    library: &Arc<Library>,
    frame: FrameId,
    options: &ExportOptions,
    dust_removal: bool,
) -> (Duration, Duration, u64) {
    let library = Arc::clone(library);
    let options = options.clone();
    let (result, wall) = timed(|| {
        job(JobKind::Export, move |ctx| {
            let develop = DevelopService::default();
            export_frames(&library, &develop, &[frame], &options, dust_removal, ctx)
                .map(JobResult::Exported)
        })
    });
    let JobResult::Exported(result) = result else {
        panic!("not an export");
    };
    assert!(result.failed.is_empty(), "{:?}", result.failed);
    let file = PathBuf::from(&result.files[0].path);
    let bytes = std::fs::metadata(&file).unwrap().len();
    std::fs::remove_file(&file).unwrap();
    (
        Duration::from_millis(u64::from(result.frame_ms[0])),
        wall,
        bytes,
    )
}

fn export_rows(
    library: &Arc<Library>,
    frame: FrameId,
    out: &Path,
    label: &str,
    dust_removal: bool,
) {
    for (name, format) in [
        ("TIFF 16 ProPhoto", ExportFormat::Tiff16),
        ("JPEG sRGB q90", ExportFormat::Jpeg),
    ] {
        let options = export_options(out, format);
        let mut times = Vec::new();
        let mut walls = Vec::new();
        let mut size = 0;
        for _ in 0..runs() {
            let (time, wall, bytes) = export_once(library, frame, &options, dust_removal);
            times.push(time);
            walls.push(wall);
            size = bytes;
        }
        print(&format!("{label}: {name} file {:.0} MB", size as f64 / 1e6));
        report(&format!("{label}: export {name}"), &times);
        report(
            &format!("{label}: export {name}, job started to job done"),
            &walls,
        );
    }
}

#[test]
#[ignore = "measures the budgets on private files"]
fn develop_a_scan() {
    machine();
    let temp = TempDir::new("budget-develop");
    let Some((library, frame)) = library_with_scan(&temp) else {
        return;
    };
    check_cleaning(&DevelopService::default().open(&library, frame).unwrap());
    develop_rows(&library, frame, "scan", true);
}

#[test]
#[ignore = "measures the budgets on private files"]
fn export_a_scan() {
    machine();
    let temp = TempDir::new("budget-export");
    let Some((library, frame)) = library_with_scan(&temp) else {
        return;
    };
    let info = DevelopService::default().open(&library, frame).unwrap();
    check_cleaning(&info);
    let out = temp.join("out");
    export_rows(
        &library,
        frame,
        &out,
        "scan, automatic recipe, cleaned",
        true,
    );
    export_rows(
        &library,
        frame,
        &out,
        "scan, automatic recipe, dust removal off",
        false,
    );
    save_recipe(&library, frame, every_tool(&info.recipe)).unwrap();
    export_rows(&library, frame, &out, "scan, every tool on, cleaned", true);
}

#[test]
#[ignore = "measures the budgets on private files"]
fn import_a_scan() {
    machine();
    let temp = TempDir::new("budget-import");
    let Some(scan) = copy_scan(&temp) else {
        return;
    };
    let mut times = Vec::new();
    let mut parts = OriginalParts::default();
    for run in 0..runs() {
        // A new library each time, so each run measures the roll's film base too.
        let dir = temp.join(format!("library-{run}"));
        let (library, roll) = new_library(&dir);
        let (frames, frame_ms) = import_scans(&library, roll, vec![scan.clone()]);
        assert!(library.read(|c| c.get_frame(frames[0])).unwrap().has_ir);
        times.push(Duration::from_millis(u64::from(frame_ms[0])));
        if run == 0 {
            print_stored_sizes(&library, frames[0]);
        }
        for source in library.read(|c| c.sources_of(frames[0])).unwrap() {
            let stored = library.resolve(Path::new(&source.rel_path)).unwrap();
            parts.time(&stored, &temp.join("again.tif"));
        }
        drop(library);
        remove_library(&dir);
    }
    report("import per frame, scan TIFF with infrared", &times);
    parts.report(runs());
}

/// The size of each original the library stored for `frame`.
fn print_stored_sizes(library: &Library, frame: FrameId) {
    let sources = library.read(|c| c.sources_of(frame)).unwrap();
    for source in &sources {
        print(&format!(
            "stored original {:?}: {:.1} MB",
            source.role,
            source.bytes as f64 / 1e6
        ));
    }
}

/// Where an import's time goes: what it does with each original it stores, done again here on the
/// stored files (the scan and the infrared plane), outside the import.
#[derive(Default)]
struct OriginalParts {
    write: Vec<Duration>,
    /// The same write without compression: the disk's share of `write`.
    plain: Vec<Duration>,
    read: Vec<Duration>,
    hash: Vec<Duration>,
}

impl OriginalParts {
    fn time(&mut self, stored: &Path, again: &Path) {
        let (image, read) = timed(|| read_tiff16(stored, &Limits::default()).unwrap());
        let (_, write) =
            timed(|| write_tiff16(again, &image, Compression::DeflatePredictorFast).unwrap());
        let (_, hash) = timed(|| sha256_file(again).unwrap());
        std::fs::remove_file(again).unwrap();
        let (_, plain) = timed(|| write_tiff16(again, &image, Compression::None).unwrap());
        self.plain.push(plain);
        self.write.push(write);
        self.read.push(read);
        self.hash.push(hash);
        std::fs::remove_file(again).unwrap();
    }

    /// Sums the originals of each of `runs` runs.
    fn report(&self, runs: usize) {
        for (name, times) in [
            ("write deflated and flush to disk", &self.write),
            (
                "(for comparison: write uncompressed and flush)",
                &self.plain,
            ),
            ("read back", &self.read),
            ("SHA-256", &self.hash),
        ] {
            let per_run: Vec<Duration> = times
                .chunks(times.len() / runs)
                .map(|run| run.iter().sum())
                .collect();
            report(&format!("  of which, originals: {name}"), &per_run);
        }
    }
}

/// Removes a library, whose originals are read-only.
fn remove_library(dir: &Path) {
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let mut permissions = std::fs::metadata(&path).unwrap().permissions();
                // The folder is a temporary one of this test.
                #[allow(clippy::permissions_set_readonly_false)]
                permissions.set_readonly(false);
                std::fs::set_permissions(&path, permissions).unwrap();
            }
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
#[ignore = "measures the budgets on private files"]
fn import_and_develop_triplets() {
    machine();
    let temp = TempDir::new("budget-triplets");
    let Some(files) = copy_triplets(&temp, runs()) else {
        return;
    };
    let (library, roll) = new_library(&temp.join("library"));
    let for_job = Arc::clone(&library);
    let (result, wall) = timed(|| {
        job(JobKind::Import, move |ctx| {
            import_triplets_with_look(
                &for_job,
                roll,
                &files,
                &RawlerDecoder,
                ctx,
                &Quiet,
                Look::Neutral,
            )
            .map(JobResult::Imported)
        })
    });
    let JobResult::Imported(result) = result else {
        panic!("not an import");
    };
    assert!(result.skipped.is_empty(), "{:?}", result.skipped);
    print(&format!("triplet import warnings: {:?}", result.warnings));
    print_stored_sizes(&library, result.frames[0]);
    let frame = library.read(|c| c.get_frame(result.frames[0])).unwrap();
    print(&format!(
        "triplet frame {} x {} ({:.1} MP); {} frames in {:.1} s",
        frame.width,
        frame.height,
        f64::from(frame.width) * f64::from(frame.height) / 1e6,
        result.frames.len(),
        wall.as_secs_f64()
    ));
    let times: Vec<Duration> = result
        .frame_ms
        .iter()
        .map(|ms| Duration::from_millis(u64::from(*ms)))
        .collect();
    report(
        "import per frame, D600 triplet (decode, merge, store)",
        &times,
    );

    develop_rows(&library, result.frames[0], "triplet", false);
    export_rows(
        &library,
        result.frames[0],
        &temp.join("out"),
        "triplet, automatic recipe (no infrared)",
        true,
    );
}

#[test]
#[ignore = "first half of the export memory measurement"]
fn prepare_the_export_memory_library() {
    let Some(dir) = std::env::var_os(MEMORY_LIBRARY_VAR).map(PathBuf::from) else {
        print(&format!("skipped: {MEMORY_LIBRARY_VAR} is not set"));
        return;
    };
    let temp = TempDir::new("budget-memory");
    let Some(scan) = copy_scan(&temp) else {
        return;
    };
    let (library, roll) = new_library(&dir.join("library"));
    let (frames, _) = import_scans(&library, roll, vec![scan]);
    let info = DevelopService::default().open(&library, frames[0]).unwrap();
    check_cleaning(&info);
    if std::env::var(RECIPE_VAR).is_ok_and(|r| r == "every_tool") {
        save_recipe(&library, frames[0], every_tool(&info.recipe)).unwrap();
        print("saved recipe: every tool on");
    }
}

/// Opens the prepared library and exports its frame, and does nothing else, so the process's peak
/// memory is the export's. Then it waits, so that the watcher reads the peak before the exit.
#[test]
#[ignore = "second half of the export memory measurement"]
fn export_for_peak_memory() {
    let Some(dir) = std::env::var_os(MEMORY_LIBRARY_VAR).map(PathBuf::from) else {
        print(&format!("skipped: {MEMORY_LIBRARY_VAR} is not set"));
        return;
    };
    let format = match std::env::var(FORMAT_VAR).as_deref() {
        Ok("jpeg") => ExportFormat::Jpeg,
        _ => ExportFormat::Tiff16,
    };
    let library = Arc::new(Library::open(&dir.join("library")).unwrap());
    let roll = roll_list(&library).unwrap()[0].id;
    let frame = frames_of_roll(&library, roll).unwrap()[0];
    let options = export_options(&dir.join("out"), format);
    let (time, _, _) = export_once(&library, frame, &options, true);
    print(&format!("memory run export {} ms", time.as_millis()));
    std::thread::sleep(Duration::from_secs(2));
}

/// Frames in the large library of the window measurements, on rolls of [`ROLL_FRAMES`].
const GRID_FRAMES: usize = 5000;
const ROLL_FRAMES: usize = 40;
/// Different pictures among the thumbnails.
const PICTURES: usize = 200;

/// A small pseudo-random generator (xorshift), so the pictures are the same each time.
struct Noise(u64);

impl Noise {
    /// From 0 to 1.
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / 16_777_216.0
    }
}

/// An artificial picture of thumbnail size: a sky-to-ground gradient, soft shapes and film grain,
/// in the proportions of 35 mm, 645 and square frames, some upright.
fn picture(variant: usize) -> ImageF32 {
    let (width, height) = [
        (512u32, 341u32),
        (512, 341),
        (341, 512),
        (512, 384),
        (512, 512),
    ][variant % 5];
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15 ^ (variant as u64 + 1).wrapping_mul(0x2545_F491));
    let colour = |n: &mut Noise| [n.next() * 0.6, n.next() * 0.6, n.next() * 0.6];
    let (top, bottom) = (colour(&mut noise), colour(&mut noise));
    let shapes: Vec<([f32; 2], f32, [f32; 3])> = (0..40)
        .map(|_| {
            let at = [noise.next() * width as f32, noise.next() * height as f32];
            let radius = 6.0 + noise.next() * noise.next() * 120.0;
            (at, radius, colour(&mut noise))
        })
        .collect();
    let mut data = Vec::with_capacity((width * height * 3) as usize);
    for y in 0..height {
        let down = y as f32 / height as f32;
        for x in 0..width {
            let mut pixel = [0.0f32; 3];
            for c in 0..3 {
                pixel[c] = top[c] + (bottom[c] - top[c]) * down;
            }
            for (at, radius, shape) in &shapes {
                let (dx, dy) = (x as f32 - at[0], y as f32 - at[1]);
                if dx * dx + dy * dy < radius * radius {
                    for c in 0..3 {
                        pixel[c] += (shape[c] - pixel[c]) * 0.7;
                    }
                }
            }
            let grain = (noise.next() - 0.5) * 0.33;
            for value in pixel {
                data.push((value * (1.0 + grain)).clamp(0.0, 1.0));
            }
        }
    }
    ImageF32::new(width, height, 3, data).unwrap()
}

fn kilobytes(bytes: &[u64]) -> String {
    let total: u64 = bytes.iter().sum();
    format!(
        "mean {:.0} KB, smallest {:.0} KB, largest {:.0} KB",
        total as f64 / bytes.len() as f64 / 1e3,
        *bytes.iter().min().unwrap() as f64 / 1e3,
        *bytes.iter().max().unwrap() as f64 / 1e3,
    )
}

/// The size of the thumbnails an import of the real scans makes, to compare the artificial ones
/// with. Skipped without the scans.
fn real_thumbnails(temp: &Path) {
    let Some(dir) = std::env::var_os(SCANS_VAR).map(PathBuf::from) else {
        return;
    };
    let scans: Vec<PathBuf> = files(&dir, &["tif", "tiff"])
        .into_iter()
        .step_by(7)
        .take(4)
        .collect();
    let (library, roll) = new_library(&temp.join("real"));
    let (frames, _) = import_scans(&library, roll, scans);
    let sizes: Vec<u64> = frames
        .iter()
        .map(|id| {
            let path = library.resolve(&thumb_rel(*id)).unwrap();
            std::fs::metadata(path).unwrap().len()
        })
        .collect();
    print(&format!("real thumbnails: {}", kilobytes(&sizes)));
}

/// Writes `empty/` (a library without frames) and `big/` (5,000 frames over 125 rolls with
/// thumbnail files) into `GTP_BUDGET_LIBRARY`. The catalog rows come from the catalog's own import
/// call; there are no originals behind them, which the Library view never opens.
#[test]
#[ignore = "makes the libraries the window measurements start with"]
fn make_the_window_libraries() {
    let Some(dir) = std::env::var_os(MEMORY_LIBRARY_VAR).map(PathBuf::from) else {
        print(&format!("skipped: {MEMORY_LIBRARY_VAR} is not set"));
        return;
    };
    let temp = TempDir::new("budget-grid");
    real_thumbnails(&temp);
    drop(Library::create(&dir.join("empty"), "Empty").unwrap());

    let pictures: Vec<Vec<u8>> = (0..PICTURES)
        .map(|variant| {
            let path = temp.join("thumb.jpg");
            encode_jpeg(&picture(variant), OutputSpace::Srgb, 85, &path, None).unwrap();
            std::fs::read(&path).unwrap()
        })
        .collect();
    let sizes: Vec<u64> = pictures.iter().map(|p| p.len() as u64).collect();
    print(&format!("artificial thumbnails: {}", kilobytes(&sizes)));

    let library = Library::create(&dir.join("big"), "Budgets").unwrap();
    let mut roll = None;
    for n in 0..GRID_FRAMES {
        if n % ROLL_FRAMES == 0 {
            let input = RollInput {
                name: format!("Budget roll {:03}", n / ROLL_FRAMES + 1),
                film_stock: Some("Artificial 400".into()),
                ..RollInput::default()
            };
            roll = Some(roll_create(&library, input).unwrap().id);
        }
        let roll_id = roll.unwrap();
        let id = FrameId::new();
        let bytes = &pictures[(n * 7 + n / ROLL_FRAMES) % PICTURES];
        std::fs::write(library.resolve(&thumb_rel(id)).unwrap(), bytes).unwrap();
        let frame = Frame {
            id,
            roll_id,
            index_in_roll: 0,
            kind: FrameKind::ScanRgbIr,
            width: 5952,
            height: 3944,
            has_ir: true,
            note: String::new(),
            flag: FrameFlag::None,
            created_at: String::new(),
            edited_at: None,
        };
        let source = SourceFile {
            frame_id: id,
            role: SourceRole::Rgb,
            rel_path: originals_rel(roll_id, id)
                .join("scan.tif")
                .to_string_lossy()
                .replace('\\', "/"),
            sha256: "0".repeat(64),
            bytes: 1,
        };
        library
            .write(|c| c.insert_imported_frame(&frame, &[source], &Recipe::default()))
            .unwrap();
    }
    print(&format!(
        "window library: {GRID_FRAMES} frames on {} rolls",
        GRID_FRAMES.div_ceil(ROLL_FRAMES)
    ));
}
