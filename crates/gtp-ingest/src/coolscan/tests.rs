//! The adapter above the traits, against the simulated scanner of `sim.rs`.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::Instant;

use super::sim::{
    found, Act, Point, Sim, COLUMNS, COLUMN_STEP, DEVICE, FIRST_COLUMN, FIRST_TOP, LENGTH, PITCH,
};
use super::unit::{Exposure, Listing};
use super::*;

fn source(sim: &Sim) -> CoolscanSource {
    CoolscanSource::with_bus(Box::new(sim.clone()))
}

fn params(frames: std::ops::RangeInclusive<u32>) -> ScanParams {
    ScanParams::new(DEVICE, frames)
}

/// What a scan gave.
struct Run {
    result: Result<(), AppError>,
    frames: Vec<(u32, RawScan)>,
    progress: Vec<f32>,
}

impl Run {
    fn numbers(&self) -> Vec<u32> {
        self.frames.iter().map(|(number, _)| *number).collect()
    }

    fn error(&self) -> &AppError {
        self.result.as_ref().unwrap_err()
    }

    fn code(&self) -> ErrorCode {
        self.error().code
    }
}

fn scan_with(source: &CoolscanSource, p: &ScanParams, cancel: &CancelToken) -> Run {
    let mut frames = Vec::new();
    let progress = RefCell::new(Vec::new());
    let result = source.scan(
        p,
        &mut |number, scan| {
            frames.push((number, scan));
            Ok(())
        },
        &|share| progress.borrow_mut().push(share),
        cancel,
    );
    Run {
        result,
        frames,
        progress: progress.into_inner(),
    }
}

fn scan(source: &CoolscanSource, p: &ScanParams) -> Run {
    scan_with(source, p, &CancelToken::default())
}

fn preview(source: &CoolscanSource) -> Result<RollPreview, AppError> {
    source.preview(DEVICE, &CancelToken::default())
}

/// Waits for the thread of a job that was given up on to release the unit.
fn wait_free(source: &CoolscanSource) {
    let mut busy = lock(&source.shared.busy);
    while *busy {
        busy = source
            .shared
            .freed
            .wait(busy)
            .unwrap_or_else(PoisonError::into_inner);
    }
}

fn unit(held: bool) -> Listing {
    Listing {
        id: DEVICE.into(),
        name: "Nikon LS-50 ED".into(),
        held,
    }
}

#[test]
fn listing_gives_the_attached_scanner_without_opening_it() {
    let sim = Sim::new();
    let devices = source(&sim).list_devices().unwrap();
    assert_eq!(
        devices,
        [DeviceInfo {
            id: DEVICE.into(),
            name: "Nikon LS-50 ED".into()
        }]
    );
    assert_eq!(sim.count("open"), 0);
}

#[test]
fn listing_says_when_there_is_no_scanner() {
    let sim = Sim::new();
    sim.state().units.clear();
    let err = source(&sim).list_devices().unwrap_err();
    assert_eq!(err.code, ErrorCode::ScannerUnavailable);
    assert!(
        err.message.starts_with("No scanner was found"),
        "{}",
        err.message
    );
}

#[test]
fn a_scanner_held_by_another_driver_is_left_out() {
    let sim = Sim::new();
    sim.state().units = vec![unit(true)];
    let err = source(&sim).list_devices().unwrap_err();
    assert_eq!(err.code, ErrorCode::ScannerUnavailable);
    assert!(err.message.contains("WinUSB"), "{}", err.message);

    sim.state().units.push(Listing {
        id: "usb:1-3".into(),
        ..unit(false)
    });
    let devices = source(&sim).list_devices().unwrap();
    assert_eq!(devices.len(), 1);
    assert_eq!(devices[0].id, "usb:1-3");
}

#[test]
fn listing_and_a_second_job_do_not_disturb_a_running_one() {
    let sim = Sim::new();
    let source = source(&sim);
    let during = |source: &CoolscanSource| {
        let mut seen = None;
        source
            .scan(
                &params(1..=1),
                &mut |_, _| {
                    seen = Some((source.list_devices(), preview(source)));
                    Ok(())
                },
                &|_| {},
                &CancelToken::default(),
            )
            .unwrap();
        seen.unwrap()
    };

    // Nothing was listed before, so there is nothing to give but that it is busy
    let (list, second) = during(&source);
    let list = list.unwrap_err();
    assert!(list.message.contains("still finishing"), "{}", list.message);
    let second = second.unwrap_err();
    assert_eq!(second.code, ErrorCode::ScannerUnavailable);
    assert!(second.message.contains("still finishing"));
    assert_eq!(sim.count("list"), 0);

    let known = source.list_devices().unwrap();
    let (list, _) = during(&source);
    assert_eq!(list.unwrap(), known);
    assert_eq!(sim.count("list"), 1, "the unit is not probed during a job");
    assert_eq!(sim.count("open"), 2);
}

#[test]
fn two_listings_at_once_both_get_the_list() {
    let sim = Sim::new();
    let source = source(&sim);
    let (release, stalled) = mpsc::channel();
    sim.on(Point::List, 1, Act::Stall(stalled));
    std::thread::scope(|scope| {
        let first = scope.spawn(|| source.list_devices());
        let second = scope.spawn(|| source.list_devices());
        drop(release);
        assert_eq!(first.join().unwrap().unwrap().len(), 1);
        assert_eq!(second.join().unwrap().unwrap().len(), 1);
    });
}

#[test]
fn a_preview_gives_the_strip_and_the_count_and_leaves_the_film_in() {
    let sim = Sim::new();
    let source = source(&sim);
    let roll = preview(&source).unwrap();
    assert_eq!(roll.frame_count, 6);
    assert_eq!((roll.strip.width, roll.strip.height), (24, 1));
    assert_eq!(roll.strip.rgb16, (0..72).collect::<Vec<u16>>());
    assert_eq!((sim.count("eject"), sim.count("focus")), (0, 0));
    assert_eq!(sim.count("perforations"), 0, "a preview asks nothing more");
    assert_eq!(sim.count("close"), 1);
    assert_eq!(source.frame_tops()[..2], [FIRST_TOP, FIRST_TOP + PITCH]);
}

#[test]
fn a_preview_without_frames_fails() {
    let sim = Sim::new();
    sim.state().frames = 0;
    let err = preview(&source(&sim)).unwrap_err();
    assert_eq!(err.code, ErrorCode::ScanFailed);
    let empty = scan(&source(&sim), &params(1..=1));
    assert_eq!(empty.code(), ErrorCode::InvalidInput);
    assert!(empty.error().message.contains("only 0 frames"));
}

#[test]
fn the_frames_are_measured_once_while_the_film_stays() {
    let sim = Sim::new();
    let source = source(&sim);
    preview(&source).unwrap();
    scan(&source, &params(1..=2)).result.unwrap();
    assert_eq!(preview(&source).unwrap().strip.width, 24);
    assert_eq!((sim.count("discover"), sim.count("resume")), (1, 2));

    // Another roll: the kept frames do not resume
    sim.state().film = 2;
    preview(&source).unwrap();
    assert_eq!((sim.count("discover"), sim.count("resume")), (2, 3));
}

#[test]
fn an_eject_or_film_trouble_forgets_the_measured_frames() {
    let sim = Sim::new();
    let source = source(&sim);
    preview(&source).unwrap();
    source.eject(DEVICE).unwrap();
    assert!(source.frame_tops().is_empty());
    preview(&source).unwrap();
    assert_eq!((sim.count("discover"), sim.count("resume")), (2, 0));

    sim.on(
        Point::Focus,
        1,
        Act::Fail(Fault::Media("the adapter is pulled out".into())),
    );
    let failed = scan(&source, &params(1..=1));
    assert_eq!(failed.code(), ErrorCode::ScannerUnavailable);
    preview(&source).unwrap();
    assert_eq!((sim.count("discover"), sim.count("resume")), (3, 1));
}

#[test]
fn frames_are_not_reused_after_a_job_that_did_not_check_them() {
    // The job that is cancelled here may be the only one the unit told about a new film
    for point in [Point::Open, Point::Film, Point::Stage, Point::Resume] {
        let sim = Sim::new();
        let source = source(&sim);
        preview(&source).unwrap();
        let lost = Act::Fail(Fault::Lost("unplugged".into()));
        sim.on(point, sim.passed(point) + 1, lost);
        assert!(scan(&source, &params(1..=1)).result.is_err(), "{point:?}");
        let before = sim.count("resume");
        scan(&source, &params(1..=1)).result.unwrap();
        assert_eq!(sim.count("resume"), before, "{point:?}");
        assert_eq!(sim.count("discover"), 2, "{point:?}");
    }
}

#[test]
fn an_adapter_that_cannot_eject_says_so() {
    let says_so = |sim: &Sim| {
        let err = source(sim).eject(DEVICE).unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidInput);
        assert_eq!(
            err.message,
            "This film adapter cannot eject. Take the film out by hand."
        );
    };
    let sim = Sim::new();
    sim.state().ejects = false;
    says_so(&sim);

    let sim = Sim::new();
    let refused = Act::Fail(Fault::Refused("UNLOAD is not supported".into()));
    sim.on(Point::Eject, 1, refused);
    says_so(&sim);
}

#[test]
fn an_empty_scanner_ejects_without_an_error_and_nothing_is_loaded() {
    // The library takes an empty gate as success; a unit that reports it instead is one too
    for reports_it in [false, true] {
        let sim = Sim::new();
        sim.state().loaded = false;
        if reports_it {
            let empty = Act::Fail(Fault::NoFilm("medium not present".into()));
            sim.on(Point::Eject, 1, empty);
        }
        assert_eq!(source(&sim).eject(DEVICE), Ok(()), "{reports_it}");
        assert_eq!(
            (sim.count("load"), sim.count("stage"), sim.count("close")),
            (0, 0, 1),
            "{reports_it}"
        );
    }
}

#[test]
fn a_failed_eject_forgets_the_measured_frames_and_frees_the_unit() {
    for (point, fault, message) in [
        (
            Point::Open,
            Fault::NotFound("gone".into()),
            "No scanner was found",
        ),
        (
            Point::Open,
            Fault::Held("claimed".into()),
            "The scanner is held",
        ),
        (
            Point::Eject,
            Fault::Busy("busy".into()),
            "The scanner is busy",
        ),
        (
            Point::Eject,
            Fault::Device("jammed".into()),
            "The scanner stopped with an error",
        ),
    ] {
        let sim = Sim::new();
        let source = source(&sim);
        preview(&source).unwrap();
        assert!(!source.frame_tops().is_empty());
        sim.on(point, sim.passed(point) + 1, Act::Fail(fault));
        let err = source.eject(DEVICE).unwrap_err();
        assert!(err.message.starts_with(message), "{}", err.message);
        assert!(source.frame_tops().is_empty(), "{message}");
        preview(&source).unwrap();
        assert_eq!(
            (sim.count("discover"), sim.count("resume")),
            (2, 0),
            "{message}"
        );
    }
}

#[test]
fn frames_come_in_order_with_their_numbers_and_infrared() {
    let sim = Sim::new();
    let source = source(&sim);
    let run = scan(&source, &params(2..=4));
    run.result.as_ref().unwrap();
    assert_eq!(run.numbers(), [2, 3, 4]);
    let (_, first) = &run.frames[0];
    assert_eq!((first.width, first.height, first.dpi), (2, 1, 4000));
    let tone = (found(1).top / 100) as u16;
    assert_eq!(first.rgb16, vec![tone; 6]);
    assert_eq!(first.ir16, Some(vec![tone + 1; 2]));
    assert_eq!(first.meta.device_id, DEVICE);
    assert_eq!(
        sim.state().scans.iter().map(|s| s.0).collect::<Vec<_>>(),
        [found(1), found(2), found(3)]
    );
    assert_eq!((run.progress[0], run.progress.last()), (0.0, Some(&1.0)));
    assert!(
        run.progress.windows(2).all(|w| w[0] < w[1]),
        "{:?}",
        run.progress
    );

    let without = ScanParams {
        ir: false,
        ..params(1..=2)
    };
    let run = scan(&source, &without);
    run.result.as_ref().unwrap();
    assert!(run.frames.iter().all(|(_, scan)| scan.ir16.is_none()));
}

#[test]
fn the_chosen_settings_reach_the_unit_and_a_scan_leaves_the_film_in() {
    let sim = Sim::new();
    let chosen = ScanParams {
        dpi: 2000,
        samples: 4,
        autofocus: true,
        ..params(1..=1)
    };
    let run = scan(&source(&sim), &chosen);
    run.result.as_ref().unwrap();
    assert_eq!(
        sim.state().settings,
        [Settings {
            dpi: 2000,
            samples: 4,
            ir: true
        }]
    );
    let (_, frame) = &run.frames[0];
    assert_eq!(
        (frame.dpi, frame.meta.samples, frame.meta.autofocus),
        (2000, 4, true)
    );
    assert_eq!(sim.count("eject"), 0);
}

#[test]
fn a_preview_without_a_thumbnail_fails() {
    let sim = Sim::new();
    sim.state().thumbnail = false;
    let err = preview(&source(&sim)).unwrap_err();
    assert_eq!(err.code, ErrorCode::ScanFailed);
    assert!(err.message.contains("thumbnail"), "{}", err.message);
}

#[test]
fn the_next_frame_waits_until_the_last_one_is_stored() {
    let sim = Sim::new();
    let source = source(&sim);
    source
        .scan(
            &params(1..=3),
            &mut |number, _| {
                assert_eq!(sim.count("focus"), number as usize);
                sim.state().log.push(format!("stored {number}"));
                Ok(())
            },
            &|_| {},
            &CancelToken::default(),
        )
        .unwrap();
    let order: Vec<String> = sim
        .state()
        .log
        .iter()
        .filter(|line| line.starts_with("focus") || line.starts_with("stored"))
        .map(|line| line.split(' ').next().unwrap().to_owned())
        .collect();
    assert_eq!(
        order,
        ["focus", "stored", "focus", "stored", "focus", "stored"]
    );
}

#[test]
fn the_exposure_of_the_first_frame_serves_the_whole_scan() {
    let sim = Sim::new();
    let mut source = source(&sim);
    scan(&source, &params(1..=3)).result.unwrap();
    let locked = Some(Exposure(vec![(1, 1)]));
    let given: Vec<_> = sim.state().scans.iter().map(|s| s.1.clone()).collect();
    assert_eq!(given, [None, locked.clone(), locked]);
    assert_eq!(sim.count("meter"), 1);

    // Each scan meters again
    scan(&source, &params(4..=4)).result.unwrap();
    assert_eq!(sim.count("meter"), 2);

    source.exposure = ExposureMode::PerFrame;
    scan(&source, &params(1..=3)).result.unwrap();
    assert_eq!(sim.count("meter"), 5);
}

#[test]
fn an_error_of_on_frame_stops_the_scan_and_is_returned() {
    let sim = Sim::new();
    let source = source(&sim);
    let full = AppError::new(ErrorCode::Io, "The disk is full.");
    let result = source.scan(
        &params(1..=3),
        &mut |_, _| Err(full.clone()),
        &|_| {},
        &CancelToken::default(),
    );
    assert_eq!(result, Err(full.clone()));
    assert_eq!((sim.count("focus"), sim.count("close")), (1, 1));
    wait_free(&source);
    scan(&source, &params(1..=1)).result.unwrap();
}

#[test]
fn a_cancel_stops_at_a_safe_point_and_the_next_scan_works() {
    // Where the cancel arrives while a pass runs, the progress callback has to end that pass: the
    // checks after it would give the same error, only much later on the unit
    for (point, cut_short) in [
        (Point::Open, None),
        (Point::Stage, None),
        (Point::Discover, Some("ran discovery")),
        (Point::Focus, None),
        (Point::Metering, Some("ran metering")),
        (Point::Scanning, Some("ran scanning")),
        (Point::Scanned, None),
    ] {
        let sim = Sim::new();
        let source = source(&sim);
        let token = CancelToken::default();
        sim.on(point, 1, Act::Cancel(token.clone()));
        let run = scan_with(&source, &params(1..=3), &token);
        assert_eq!(run.code(), ErrorCode::Cancelled, "{point:?}");
        assert!(run.frames.is_empty(), "{point:?}");
        if let Some(pass) = cut_short {
            assert_eq!(sim.count(pass), 0, "{point:?}");
        }
        assert_eq!(
            sim.count("close"),
            1,
            "{point:?}: released before returning"
        );

        let again = scan(&source, &params(1..=2));
        again.result.as_ref().unwrap();
        assert_eq!(again.numbers(), [1, 2], "{point:?}");
        if point == Point::Discover {
            assert_eq!((sim.count("discover"), sim.count("resume")), (2, 0));
        }
    }
}

#[test]
fn a_cancel_between_frames_keeps_the_frames_done() {
    let sim = Sim::new();
    let source = source(&sim);
    let token = CancelToken::default();
    let mut stored = Vec::new();
    let result = source.scan(
        &params(1..=3),
        &mut |number, _| {
            stored.push(number);
            token.cancel();
            Ok(())
        },
        &|_| {},
        &token,
    );
    assert_eq!(result.unwrap_err().code, ErrorCode::Cancelled);
    assert_eq!(stored, [1]);
    assert_eq!((sim.count("focus"), sim.count("close")), (1, 1));
}

#[test]
fn a_cancelled_preview_says_so() {
    let sim = Sim::new();
    let source = source(&sim);
    let token = CancelToken::default();
    sim.on(Point::Discover, 1, Act::Cancel(token.clone()));
    let err = source.preview(DEVICE, &token).unwrap_err();
    assert_eq!(err.code, ErrorCode::Cancelled);
    assert_eq!(err.message, "The preview was cancelled.");
    assert_eq!(sim.count("ran discovery"), 0);
    assert_eq!(
        source.preview(DEVICE, &token).unwrap_err().message,
        "The preview was cancelled."
    );
    assert_eq!(preview(&source).unwrap().frame_count, 6);
    // Nothing was kept of the cancelled one
    assert_eq!((sim.count("discover"), sim.count("resume")), (2, 0));
}

#[test]
fn a_device_error_keeps_the_frames_before_it() {
    let sim = Sim::new();
    sim.on(
        Point::Scanning,
        3,
        Act::Fail(Fault::Device("hardware error".into())),
    );
    let run = scan(&source(&sim), &params(1..=4));
    assert_eq!(run.code(), ErrorCode::ScanFailed);
    assert_eq!(run.error().details.as_deref(), Some("hardware error"));
    assert_eq!(run.numbers(), [1, 2]);
    assert_eq!(sim.count("close"), 1);
}

#[test]
fn each_fault_has_its_own_message() {
    let faults = [
        Fault::NotFound("x".into()),
        Fault::Held("x".into()),
        Fault::Busy("x".into()),
        Fault::NoFilm("x".into()),
        Fault::Media("x".into()),
        Fault::Lost("x".into()),
        Fault::Silent("x".into()),
        Fault::Refused("x".into()),
        Fault::Device("x".into()),
    ];
    let mut messages = Vec::new();
    for fault in faults {
        let sim = Sim::new();
        sim.on(Point::Open, 1, Act::Fail(fault.clone()));
        let err = preview(&source(&sim)).unwrap_err();
        assert_eq!(err.details.as_deref(), Some("x"), "{fault:?}");
        assert!(!err.message.contains("nkscan"), "{fault:?}");
        assert!(!messages.contains(&err.message), "{fault:?}");
        messages.push(err.message);
    }
}

#[test]
fn a_lost_connection_is_told_and_the_next_job_works() {
    let sim = Sim::new();
    sim.on(Point::Scanning, 2, Act::Fail(Fault::Lost("gone".into())));
    let source = source(&sim);
    let run = scan(&source, &params(1..=3));
    assert_eq!(run.code(), ErrorCode::ScannerUnavailable);
    assert!(run.error().message.contains("connection"));
    assert_eq!(run.numbers(), [1]);
    scan(&source, &params(1..=1)).result.unwrap();
}

#[test]
fn missing_film_is_told_at_once() {
    let sim = Sim::new();
    sim.state().loaded = false;
    let run = scan(&source(&sim), &params(1..=1));
    assert_eq!(run.code(), ErrorCode::ScannerUnavailable);
    assert!(
        run.error().message.contains("No film"),
        "{}",
        run.error().message
    );
    assert_eq!(
        (sim.count("load"), sim.count("stage"), sim.count("close")),
        (1, 0, 1)
    );
}

#[test]
fn film_behind_the_gate_is_loaded_first() {
    let sim = Sim::new();
    sim.state().loaded = false;
    sim.state().loadable = true;
    preview(&source(&sim)).unwrap();
    assert_eq!((sim.count("load"), sim.count("stage")), (1, 1));
}

#[test]
fn settings_the_unit_does_not_offer_are_refused_before_it_moves() {
    let sim = Sim::new();
    sim.state().supported = false;
    let run = scan(&source(&sim), &params(1..=1));
    assert_eq!(run.code(), ErrorCode::InvalidInput);
    assert_eq!((sim.count("stage"), sim.count("discover")), (0, 0));
}

#[test]
fn an_empty_pass_or_a_missing_infrared_plane_fails_the_frame() {
    let sim = Sim::new();
    sim.state().blocks = 0;
    let run = scan(&source(&sim), &params(1..=1));
    assert_eq!(run.code(), ErrorCode::ScanFailed);
    assert!(run.frames.is_empty());

    let sim = Sim::new();
    sim.state().gives_ir = false;
    let run = scan(&source(&sim), &params(1..=1));
    assert_eq!(run.code(), ErrorCode::ScanFailed);
    assert!(run.error().message.contains("infrared"));
}

#[test]
fn bad_parameters_never_reach_the_scanner() {
    let sim = Sim::new();
    let source = source(&sim);
    let bad = ScanParams::new("", 1..=1);
    assert_eq!(scan(&source, &bad).code(), ErrorCode::InvalidInput);
    let token = CancelToken::default();
    assert_eq!(
        source.preview(" ", &token).unwrap_err().code,
        ErrorCode::InvalidInput
    );
    assert_eq!(source.eject("").unwrap_err().code, ErrorCode::InvalidInput);
    token.cancel();
    let run = scan_with(&source, &params(1..=1), &token);
    assert_eq!(run.code(), ErrorCode::Cancelled);
    assert!(sim.state().log.is_empty());
}

/// Long enough that a busy machine does not pass it by accident.
const SHORT: Duration = Duration::from_millis(300);
const LONG: Duration = Duration::from_secs(60);

fn with_limits(sim: &Sim, data: Duration, step: Duration) -> CoolscanSource {
    let mut source = source(sim);
    source.limits = Limits { data, step };
    source
}

fn stall(sim: &Sim, point: Point) -> Sender<()> {
    let (release, stalled) = mpsc::channel();
    sim.on(point, 1, Act::Stall(stalled));
    release
}

/// The error names the step and the limit that passed, and the unit is free again once it answers.
fn gives_up(data: Duration, step: Duration, point: Point, doing: &str) {
    // The shorter of the two limits is the one a case expects to pass
    gives_up_after(data, step, data.min(step), point, doing);
}

fn gives_up_after(data: Duration, step: Duration, passed: Duration, point: Point, doing: &str) {
    let sim = Sim::new();
    if point == Point::Load {
        sim.state().loaded = false;
    }
    let source = with_limits(&sim, data, step);
    let mut p = params(1..=1);
    if point == Point::Perforations {
        p = moved_to(1..=1, &[(1, 2_000)]);
    }
    // Frames are moved on a preview, and only kept frames are resumed
    if matches!(point, Point::Resume | Point::Perforations) {
        preview(&source).unwrap();
    }
    let release = stall(&sim, point);
    let started = Instant::now();
    let err = match point {
        Point::Eject => source.eject(DEVICE).unwrap_err(),
        _ => scan(&source, &p).result.unwrap_err(),
    };
    assert_eq!(err.code, ErrorCode::ScanFailed, "{point:?}");
    assert!(
        err.message.starts_with("The scanner stopped answering"),
        "{point:?}: {}",
        err.message
    );
    assert_eq!(
        err.details,
        Some(format!(
            "no news for {:.1} s while {doing}",
            passed.as_secs_f32()
        )),
        "{point:?}"
    );
    assert!(started.elapsed() < LONG / 2, "{point:?}");
    drop(release);
    wait_free(&source);
}

#[test]
fn a_step_that_never_ends_passes_the_step_limit() {
    for (point, doing) in [
        (Point::Open, "opening the scanner"),
        (Point::Film, "looking for the film"),
        (Point::Load, "loading the film"),
        (Point::Stage, "preparing the film"),
        (Point::Discover, "measuring the frames"),
        (Point::Resume, "measuring the frames"),
        (Point::Perforations, "reading the perforations"),
        (Point::Focus, "focusing"),
        (Point::Metering, "metering"),
        (Point::Metered, "metering"),
        (Point::Scanned, "scanning"),
        (Point::Close, "closing the scanner"),
        (Point::Eject, "ejecting"),
    ] {
        gives_up(LONG, SHORT, point, doing);
    }
}

#[test]
fn silence_while_scan_data_arrives_passes_the_data_limit() {
    gives_up(SHORT, LONG, Point::Scanning, "scanning");
}

#[test]
fn a_metering_pass_has_the_step_limit_even_while_its_data_arrives() {
    let step = SHORT * 2;
    gives_up_after(SHORT, step, step, Point::Metering, "metering");
}

#[test]
fn after_a_stall_the_source_is_busy_until_the_thread_ends() {
    let sim = Sim::new();
    let source = with_limits(&sim, LONG, SHORT);
    let known = source.list_devices().unwrap();
    let release = stall(&sim, Point::Stage);
    assert_eq!(preview(&source).unwrap_err().code, ErrorCode::ScanFailed);

    let busy = preview(&source).unwrap_err();
    assert_eq!(busy.code, ErrorCode::ScannerUnavailable);
    assert!(busy.message.contains("still finishing"));
    let ejecting = source.eject(DEVICE).unwrap_err();
    assert_eq!(ejecting.message, busy.message);
    assert_eq!(sim.count("eject"), 0);
    assert_eq!(source.list_devices().unwrap(), known);
    assert_eq!(sim.count("open"), 1);

    drop(release);
    wait_free(&source);
    // The thread that was given up on stopped at its next step and released the unit
    assert_eq!((sim.count("discover"), sim.count("close")), (0, 1));
    assert_eq!(preview(&source).unwrap().frame_count, 6);
}

#[test]
fn a_listing_that_hangs_is_given_up() {
    let sim = Sim::new();
    let source = with_limits(&sim, LONG, SHORT);
    let release = stall(&sim, Point::List);
    assert_eq!(
        source.list_devices().unwrap_err().code,
        ErrorCode::ScanFailed
    );
    drop(release);
}

#[test]
fn a_panic_in_the_scanner_code_is_an_error_and_frees_the_unit() {
    let sim = Sim::new();
    sim.on(Point::Scanning, 2, Act::Panic);
    let source = source(&sim);
    let run = scan(&source, &params(1..=3));
    assert_eq!(run.code(), ErrorCode::ScanFailed);
    assert_eq!(run.numbers(), [1]);
    scan(&source, &params(1..=1)).result.unwrap();
}

/// Positions made on the first preview of a source.
fn moved_to(frames: std::ops::RangeInclusive<u32>, positions: &[(u32, u32)]) -> ScanParams {
    ScanParams {
        positions: positions.iter().copied().collect(),
        preview_id: Some(1),
        ..params(frames)
    }
}

/// A source that has previewed the roll, as frames are only moved on a preview.
fn previewed(sim: &Sim) -> CoolscanSource {
    let source = source(sim);
    preview(&source).unwrap();
    source
}

fn areas(sim: &Sim) -> Vec<Area> {
    sim.state().scans.iter().map(|s| s.0).collect()
}

fn preview_id(source: &CoolscanSource) -> u32 {
    preview(source).unwrap().framing.unwrap().preview_id
}

/// The positions of the run are refused as made on another preview, and no frame was touched.
#[track_caller]
fn assert_stale(sim: &Sim, run: &Run) {
    assert_eq!(run.code(), ErrorCode::InvalidInput);
    assert!(
        run.error().message.contains("Preview the roll again"),
        "{}",
        run.error().message
    );
    assert_eq!((sim.count("focus"), sim.count("perforations")), (0, 0));
}

#[test]
fn a_position_where_the_frame_was_found_needs_no_correction() {
    let sim = Sim::new();
    let p = moved_to(2..=2, &[(2, found(1).top)]);
    scan(&previewed(&sim), &p).result.unwrap();
    assert_eq!(areas(&sim), [found(1)]);
    assert_eq!(sim.count("perforations"), 0);
}

#[test]
fn a_moved_frame_is_scanned_a_little_further_with_the_found_size() {
    let sim = Sim::new();
    let p = moved_to(1..=2, &[(2, 8_000)]);
    let run = scan(&previewed(&sim), &p);
    run.result.as_ref().unwrap();
    assert_eq!(
        areas(&sim),
        [
            found(0),
            Area {
                top: 8_000 + LANDING_CORRECTION,
                bottom: 8_000 + LANDING_CORRECTION + LENGTH,
                ..found(1)
            }
        ]
    );
    let positions: Vec<_> = run.frames.iter().map(|(_, s)| s.meta.position).collect();
    assert_eq!(
        positions,
        [
            Some(ScanPosition {
                found: found(0).top,
                asked: None,
                scanned: found(0).top,
            }),
            Some(ScanPosition {
                found: found(1).top,
                asked: Some(8_000),
                scanned: 8_000 + LANDING_CORRECTION,
            }),
        ]
    );
}

#[test]
fn moved_frames_may_overlap() {
    let sim = Sim::new();
    let p = moved_to(1..=2, &[(1, 5_000), (2, 5_000)]);
    scan(&previewed(&sim), &p).result.unwrap();
    assert_eq!(areas(&sim)[0].top, areas(&sim)[1].top);
}

#[test]
fn the_correction_does_not_push_a_frame_past_the_end() {
    let sim = Sim::new();
    let end = sim.state().end;
    let p = moved_to(1..=1, &[(1, end - LENGTH - 3)]);
    scan(&previewed(&sim), &p).result.unwrap();
    assert_eq!(
        (areas(&sim)[0].top, areas(&sim)[0].bottom),
        (end - LENGTH, end)
    );
}

#[test]
fn a_position_out_of_reach_is_refused_before_any_frame_is_scanned() {
    // The first reading is 500
    for asked in [500 - FIRST_READING_SLACK - 1, 60_000 - LENGTH + 1, u32::MAX] {
        let sim = Sim::new();
        let run = scan(&previewed(&sim), &moved_to(1..=3, &[(3, asked)]));
        assert_eq!(run.code(), ErrorCode::InvalidInput, "{asked}");
        assert!(run.error().message.starts_with("Frame 3"), "{asked}");
        assert_eq!(sim.count("focus"), 0, "{asked}");
    }

    let sim = Sim::new();
    sim.state().readings.clear();
    let run = scan(&previewed(&sim), &moved_to(1..=1, &[(1, 2_000)]));
    assert_eq!(run.code(), ErrorCode::ScanFailed);
    assert_eq!(sim.count("focus"), 0);
}

#[test]
fn a_frame_asked_for_just_before_the_first_reading_starts_at_it() {
    for asked in [500 - FIRST_READING_SLACK, 499, 500] {
        let sim = Sim::new();
        let run = scan(&previewed(&sim), &moved_to(1..=1, &[(1, asked)]));
        run.result.as_ref().unwrap();
        assert_eq!(areas(&sim)[0].top, 500 + LANDING_CORRECTION, "{asked}");
        assert_eq!(run.frames[0].1.meta.position.unwrap().asked, Some(asked));
    }
}

#[test]
fn moved_frames_are_refused_when_the_film_has_changed_also_on_the_second_start() {
    // A position where the frame was found is refused too: it was found on the other film
    for asked in [8_000, found(1).top] {
        let sim = Sim::new();
        let source = previewed(&sim);
        sim.state().film = 2;
        let p = moved_to(1..=3, &[(2, asked)]);
        assert_stale(&sim, &scan(&source, &p));
        // The new film's frames were kept, and resume: the positions are still of the old one
        assert_stale(&sim, &scan(&source, &p));
        assert_eq!((sim.count("discover"), sim.count("resume")), (2, 2));

        // The preview asked for does not measure again, and its positions are used
        let id = preview_id(&source);
        assert_eq!(id, 2);
        assert_eq!(sim.count("discover"), 2);
        let again = ScanParams {
            preview_id: Some(id),
            ..p
        };
        scan(&source, &again).result.unwrap();

        // A scan that moves nothing takes another film as it comes
        sim.state().film = 3;
        scan(&source, &params(1..=1)).result.unwrap();
    }
}

#[test]
fn a_preview_keeps_its_number_while_the_film_stays_and_gets_a_new_one_after() {
    let sim = Sim::new();
    let source = source(&sim);
    assert_eq!(preview_id(&source), 1);
    scan(&source, &params(1..=1)).result.unwrap();
    assert_eq!(preview_id(&source), 1);
    sim.state().film = 2;
    assert_eq!(preview_id(&source), 2);
    source.eject(DEVICE).unwrap();
    assert_eq!(preview_id(&source), 3);
}

#[test]
fn moved_frames_are_refused_after_an_eject() {
    let sim = Sim::new();
    let source = previewed(&sim);
    source.eject(DEVICE).unwrap();
    assert_stale(&sim, &scan(&source, &moved_to(1..=1, &[(1, 2_000)])));
}

#[test]
fn moved_frames_are_refused_once_the_kept_frames_were_dropped() {
    let lost = || Act::Fail(Fault::Lost("unplugged".into()));
    let no_film = || Act::Fail(Fault::NoFilm("gone".into()));
    let p = moved_to(1..=1, &[(1, 2_000)]);
    for (point, fault) in [
        (Point::Open, Some(lost())),
        (Point::Film, Some(no_film())),
        (Point::Stage, None),
    ] {
        let sim = Sim::new();
        let source = previewed(&sim);
        let token = CancelToken::default();
        let cancels = fault.is_none();
        let act = fault.unwrap_or_else(|| Act::Cancel(token.clone()));
        sim.on(point, sim.passed(point) + 1, act);
        let failed = scan_with(&source, &p, &token);
        assert!(failed.result.is_err(), "{point:?}");
        assert_eq!(failed.code() == ErrorCode::Cancelled, cancels, "{point:?}");
        assert_stale(&sim, &scan(&source, &p));
    }
}

#[test]
fn moved_frames_need_the_number_of_the_preview_in_use_on_the_same_scanner() {
    let sim = Sim::new();
    let source = previewed(&sim);
    let p = moved_to(1..=1, &[(1, 2_000)]);
    let wrong = ScanParams {
        preview_id: Some(2),
        ..p.clone()
    };
    assert_stale(&sim, &scan(&source, &wrong));

    let other = ScanParams {
        device_id: "usb:9".into(),
        ..p.clone()
    };
    assert_stale(&sim, &scan(&source, &other));

    let opened = sim.count("open");
    let without = ScanParams {
        preview_id: None,
        ..p
    };
    assert_eq!(scan(&source, &without).code(), ErrorCode::InvalidInput);
    assert_eq!(sim.count("open"), opened);
}

#[test]
fn a_preview_says_where_the_frames_and_the_columns_lie() {
    for more in [0, 3] {
        let sim = Sim::new();
        sim.state().addresses = Some(more);
        let framing = preview(&source(&sim)).unwrap().framing.unwrap();
        assert_eq!(framing.preview_id, 1);
        assert_eq!(framing.frames.len(), 6);
        assert_eq!(
            framing.frames[1],
            FoundFrame {
                top: FIRST_TOP + PITCH,
                length: LENGTH
            }
        );
        // One address for each of the strip's columns, the rest cut off
        let columns: Vec<u32> = (0..6 * COLUMNS as u32)
            .map(|x| FIRST_COLUMN + COLUMN_STEP * x)
            .collect();
        assert_eq!(framing.column_addresses, columns, "{more}");
        // The last frame ends after the last column
        assert_eq!(
            (framing.first, framing.end),
            (FIRST_COLUMN, found(5).bottom)
        );
    }
}

#[test]
fn the_film_runs_from_the_earlier_to_the_later_of_columns_and_frames() {
    let limits = |change: &dyn Fn(&Sim)| {
        let sim = Sim::new();
        change(&sim);
        let framing = preview(&source(&sim)).unwrap().framing.unwrap();
        (framing.first, framing.end)
    };
    // Columns that start after the first frame and run past the last one
    let long = |sim: &Sim| {
        let mut state = sim.state();
        state.first_column = 1_200;
        state.column_step = 1_700;
    };
    let last_column = 1_200 + 1_700 * 23;
    assert_eq!(limits(&long), (FIRST_TOP, last_column));
    // What the scanner reaches cuts the columns, but never a frame as found
    let reach = |end| {
        move |sim: &Sim| {
            long(sim);
            sim.state().end = end;
        }
    };
    assert_eq!(limits(&reach(39_000)).1, 39_000);
    assert_eq!(limits(&reach(100)).1, found(5).bottom);
}

#[test]
fn a_preview_without_usable_columns_or_a_kept_measurement_cannot_move_frames() {
    for (addresses, keeps) in [(None, true), (Some(-1), true), (Some(0), false)] {
        let sim = Sim::new();
        sim.state().addresses = addresses;
        sim.state().keeps = keeps;
        let roll = preview(&source(&sim)).unwrap();
        assert_eq!(roll.framing, None, "{addresses:?} {keeps}");
        assert_eq!(roll.frame_count, 6);
    }
}

#[test]
fn a_list_with_gaps_is_scanned_in_order() {
    let sim = Sim::new();
    let run = scan(&source(&sim), &ScanParams::new(DEVICE, [2, 4, 5]));
    run.result.as_ref().unwrap();
    assert_eq!(run.numbers(), [2, 4, 5]);
    assert_eq!(areas(&sim), [found(1), found(3), found(4)]);
    assert_eq!(run.progress.last(), Some(&1.0));
    assert!(
        run.progress.windows(2).all(|w| w[0] < w[1]),
        "{:?}",
        run.progress
    );
}

#[test]
fn a_frame_the_scanner_did_not_find_is_refused_with_the_count() {
    for frames in [vec![5, 6, 7], vec![2, 9]] {
        let sim = Sim::new();
        let run = scan(&source(&sim), &ScanParams::new(DEVICE, frames));
        assert_eq!(run.code(), ErrorCode::InvalidInput);
        assert_eq!(
            run.error().message,
            "The scanner found only 6 frames on this roll."
        );
        assert_eq!(sim.count("focus"), 0);
    }
}
