//! The hardware check of `CoolscanSource` (H-27), for the owner's checklist. Not run by the tests;
//! it needs the scanner.
//!
//! ```text
//! cargo run --release -p gtp-ingest --example coolscan_roll -- list
//! cargo run --release -p gtp-ingest --example coolscan_roll -- preview
//! cargo run --release -p gtp-ingest --example coolscan_roll -- scan <first> <last> [dpi]
//!     [--samples <1|2|4|8|16>] [--top <frame>=<address>] [--cancel-after <seconds>]
//! cargo run --release -p gtp-ingest --example coolscan_roll -- samples <frame> [dpi]
//! cargo run --release -p gtp-ingest --example coolscan_roll -- compare <frame> [dpi]
//! cargo run --release -p gtp-ingest --example coolscan_roll -- eject
//! ```
//!
//! Scans are at 4000 dpi with infrared unless a resolution is given, and read each pixel once
//! unless `--samples` says otherwise. With `--top`, `scan` previews the roll first, as the app
//! does, so that it scans from resumed frames. After a cancel it starts a short new scan by itself.
//! `samples` scans one frame at 1x and then at 2x and prints the means and the noise of each; the
//! noise (median difference between horizontal neighbours) should be lower at 2x. `compare` scans
//! one frame with the old nkscan program too (named by `GTP_NKSCAN`, or `nkscan` on `PATH`) and
//! says how the two pictures differ. No picture is written unless `--out <folder>` is given; the
//! files are 16-bit TIFF.

use std::collections::BTreeMap;
use std::error::Error;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use gtp_core::{AppError, ErrorCode};
use gtp_ingest::{CancelToken, CoolscanSource, NkscanSource, RawScan, ScanParams, ScannerSource};
use gtp_io::{write_tiff16, Compression, Tiff16};

const USAGE: &str = "usage: list | preview | scan <first> <last> [dpi] [--samples <1|2|4|8|16>] \
    [--top <frame>=<address>] [--cancel-after <seconds>] | samples <frame> [dpi] | \
    compare <frame> [dpi] | eject, each with [--out <folder>]";
/// The blocks per side of the coarse averages that two pictures are compared by.
const GRID: usize = 48;

type Res<T> = Result<T, Box<dyn Error>>;

fn say(text: impl AsRef<str>) {
    let _ = writeln!(std::io::stdout(), "{}", text.as_ref());
}

/// The words of the command line, and its options.
#[derive(Default)]
struct Args {
    words: Vec<String>,
    samples: Option<u8>,
    tops: BTreeMap<u32, u32>,
    cancel_after: Option<Duration>,
    out: Option<PathBuf>,
}

fn parse(mut input: impl Iterator<Item = String>) -> Res<Args> {
    let mut args = Args::default();
    while let Some(word) = input.next() {
        let mut value = || input.next().ok_or(USAGE);
        match word.as_str() {
            "--samples" => args.samples = Some(value()?.parse()?),
            "--top" => {
                let pair = value()?;
                let (frame, address) = pair.split_once('=').ok_or(USAGE)?;
                args.tops.insert(frame.parse()?, address.parse()?);
            }
            "--cancel-after" => {
                args.cancel_after = Some(Duration::from_secs(value()?.parse()?));
            }
            "--out" => args.out = Some(value()?.into()),
            _ => args.words.push(word),
        }
    }
    Ok(args)
}

impl Args {
    fn number(&self, at: usize) -> Res<u32> {
        Ok(self.words.get(at).ok_or(USAGE)?.parse()?)
    }

    fn dpi(&self, at: usize) -> Res<u32> {
        match self.words.get(at) {
            Some(word) => Ok(word.parse()?),
            None => Ok(4000),
        }
    }
}

fn main() {
    if let Err(err) = run() {
        say(format!("failed: {err}"));
        std::process::exit(1);
    }
}

fn explained(err: AppError) -> Box<dyn Error> {
    let details = err.details.unwrap_or_default();
    format!("{} ({:?}: {details})", err.message, err.code).into()
}

fn first_device(source: &dyn ScannerSource) -> Res<String> {
    let devices = source.list_devices().map_err(explained)?;
    for device in &devices {
        say(format!("scanner: {} ({})", device.name, device.id));
    }
    Ok(devices.first().ok_or("no scanner")?.id.clone())
}

fn run() -> Res<()> {
    let args = parse(std::env::args().skip(1))?;
    let source = CoolscanSource::new();
    let command = args.words.first().ok_or(USAGE)?.as_str();
    if let Some(out) = &args.out {
        std::fs::create_dir_all(out)?;
    }
    match command {
        "list" => first_device(&source).map(drop),
        "preview" => preview(&source, &args),
        "scan" => scan(&source, &args),
        "samples" => samples(&source, &args),
        "compare" => compare(&source, &args),
        "eject" => {
            let device = first_device(&source)?;
            source.eject(&device).map_err(explained)?;
            say("ejected");
            Ok(())
        }
        _ => Err(USAGE.into()),
    }
}

fn say_tops(source: &CoolscanSource, when: &str) {
    for (i, top) in source.frame_tops().iter().enumerate() {
        say(format!("{when}: frame {} starts at address {top}", i + 1));
    }
}

fn preview(source: &CoolscanSource, args: &Args) -> Res<()> {
    let device = first_device(source)?;
    let start = Instant::now();
    let roll = source
        .preview(&device, &CancelToken::default())
        .map_err(explained)?;
    say(format!(
        "preview: {} frames, strip {} x {}, after {:.0} s",
        roll.frame_count,
        roll.strip.width,
        roll.strip.height,
        start.elapsed().as_secs_f32()
    ));
    say_tops(source, "preview");
    if let Some(out) = &args.out {
        let strip = roll.strip;
        write(
            &out.join("strip.tif"),
            strip.width,
            strip.height,
            3,
            strip.rgb16,
        )?;
    }
    Ok(())
}

fn range(plane: &[u16]) -> (u16, u16) {
    plane
        .iter()
        .fold((u16::MAX, 0), |(lo, hi), v| (lo.min(*v), hi.max(*v)))
}

fn describe(number: u32, scan: &RawScan, start: Instant) {
    let (lo, hi) = range(&scan.rgb16);
    let ir = scan.ir16.as_deref().map_or("no infrared".to_owned(), |ir| {
        let (lo, hi) = range(ir);
        format!("infrared {lo} to {hi}")
    });
    say(format!(
        "frame {number}: {} x {} at {} dpi, colour {lo} to {hi}, {ir}, after {:.0} s",
        scan.width,
        scan.height,
        scan.dpi,
        start.elapsed().as_secs_f32()
    ));
}

fn write(path: &Path, width: u32, height: u32, channels: u8, data: Vec<u16>) -> Res<()> {
    let image = Tiff16 {
        width,
        height,
        channels,
        data,
    };
    write_tiff16(path, &image, Compression::None).map_err(explained)?;
    say(format!("wrote {}", path.display()));
    Ok(())
}

fn write_frame(out: &Path, name: &str, scan: RawScan) -> Res<()> {
    let (width, height) = (scan.width, scan.height);
    write(
        &out.join(format!("{name}.tif")),
        width,
        height,
        3,
        scan.rgb16,
    )?;
    if let Some(ir) = scan.ir16 {
        write(&out.join(format!("{name}_IR.tif")), width, height, 1, ir)?;
    }
    Ok(())
}

/// Scans `params`, saying what came back, and writes the frames if a folder was given.
fn scan_frames(
    source: &dyn ScannerSource,
    params: &ScanParams,
    out: Option<&Path>,
    cancel: &CancelToken,
) -> Result<(), AppError> {
    let start = Instant::now();
    let mut shown = 0;
    let shown_at = std::cell::Cell::new(0);
    source.scan(
        params,
        &mut |number, scan| {
            describe(number, &scan, start);
            shown += 1;
            match out {
                Some(out) => write_frame(out, &format!("frame_{number}"), scan)
                    .map_err(|err| AppError::new(ErrorCode::Io, err.to_string())),
                None => Ok(()),
            }
        },
        &|share| {
            let percent = (share * 100.0) as u32;
            if percent >= shown_at.get() + 10 {
                shown_at.set(percent);
                say(format!("progress {percent} %"));
            }
        },
        cancel,
    )?;
    say(format!(
        "{shown} frames after {:.0} s",
        start.elapsed().as_secs_f32()
    ));
    Ok(())
}

fn scan(source: &CoolscanSource, args: &Args) -> Res<()> {
    let (first, last) = (args.number(1)?, args.number(2)?);
    let device = first_device(source)?;
    let mut params = ScanParams::new(device.clone(), first..=last);
    params.dpi = args.dpi(3)?;
    params.samples = args.samples.unwrap_or(params.samples);
    params.positions = args.tops.clone();

    if !params.positions.is_empty() {
        // Refused settings are told before the preview takes its time
        params.validate().map_err(explained)?;
        say("previewing the roll first, as the app does, so that the scan uses resumed frames");
        source
            .preview(&device, &CancelToken::default())
            .map_err(explained)?;
        say_tops(source, "preview");
    }

    let cancel = CancelToken::default();
    let (finished, waiting) = mpsc::channel::<()>();
    if let Some(after) = args.cancel_after {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            if waiting.recv_timeout(after) == Err(mpsc::RecvTimeoutError::Timeout) {
                say("cancelling");
                cancel.cancel();
            }
        });
    }
    let asked = Instant::now();
    let result = scan_frames(source, &params, args.out.as_deref(), &cancel);
    drop(finished);
    say_tops(source, "after the scan");
    match result {
        Ok(()) => {
            say("done; the film is still in the scanner");
            Ok(())
        }
        Err(err) if err.code == ErrorCode::Cancelled => {
            say(format!(
                "cancelled, {:.0} s after the start",
                asked.elapsed().as_secs_f32()
            ));
            say(format!(
                "starting a short new scan: frame {first} at 1000 dpi"
            ));
            let mut short = ScanParams::new(device, first..=first);
            short.dpi = 1000;
            match scan_frames(source, &short, None, &CancelToken::default()) {
                Ok(()) => {
                    say("the scan after the cancel worked");
                    Ok(())
                }
                Err(err) => {
                    say("the scan after the cancel did NOT work");
                    Err(explained(err))
                }
            }
        }
        Err(err) => Err(explained(err)),
    }
}

/// One frame from `source`, on the first scanner it lists, with infrared.
fn one_frame(source: &dyn ScannerSource, frame: u32, dpi: u32, samples: u8) -> Res<RawScan> {
    let device = first_device(source)?;
    let mut params = ScanParams::new(device, frame..=frame);
    params.dpi = dpi;
    params.samples = samples;
    let start = Instant::now();
    let mut scanned = None;
    source
        .scan(
            &params,
            &mut |number, scan| {
                describe(number, &scan, start);
                scanned = Some(scan);
                Ok(())
            },
            &|_| {},
            &CancelToken::default(),
        )
        .map_err(explained)?;
    Ok(scanned.ok_or("no frame came back")?)
}

fn mean(samples: impl Iterator<Item = u16>) -> f64 {
    let (sum, count) = samples.fold((0.0, 0_u64), |(sum, count), v| {
        (sum + f64::from(v), count + 1)
    });
    sum / count.max(1) as f64
}

/// The median absolute difference between horizontal neighbours in one channel of a picture `width`
/// pixels wide with `channels` interleaved: its noise, with little of the picture in it.
fn noise(data: &[u16], width: u32, channels: usize, channel: usize) -> u16 {
    let row = (width as usize * channels).max(1);
    let mut steps: Vec<u16> = data
        .chunks_exact(row)
        .flat_map(|row| {
            let line = row.iter().skip(channel).step_by(channels);
            line.clone().zip(line.skip(1)).map(|(a, b)| a.abs_diff(*b))
        })
        .collect();
    if steps.is_empty() {
        return 0;
    }
    let middle = steps.len() / 2;
    *steps.select_nth_unstable(middle).1
}

/// The name, mean and noise of each channel, and of the infrared plane if there is one.
fn levels(scan: &RawScan) -> Vec<(&'static str, f64, u16)> {
    let mut levels: Vec<_> = ["red", "green", "blue"]
        .into_iter()
        .enumerate()
        .map(|(channel, name)| {
            let values = scan.rgb16.iter().skip(channel).step_by(3).copied();
            (
                name,
                mean(values),
                noise(&scan.rgb16, scan.width, 3, channel),
            )
        })
        .collect();
    if let Some(ir) = &scan.ir16 {
        let average = mean(ir.iter().copied());
        levels.push(("infrared", average, noise(ir, scan.width, 1, 0)));
    }
    levels
}

/// Scans one frame with one read of each pixel and then with two, to see that averaging works.
fn samples(source: &CoolscanSource, args: &Args) -> Res<()> {
    let (frame, dpi) = (args.number(1)?, args.dpi(2)?);
    say("the first time includes measuring the frames, the second resumes them");
    for count in [1, 2] {
        say(format!("scanning frame {frame} at {count}x"));
        let start = Instant::now();
        let scan = one_frame(source, frame, dpi, count)?;
        say(format!(
            "{count}x: {} x {}, after {:.0} s",
            scan.width,
            scan.height,
            start.elapsed().as_secs_f32()
        ));
        for (name, mean, noise) in levels(&scan) {
            say(format!("{count}x {name}: mean {mean:.0}, noise {noise}"));
        }
        if let Some(out) = &args.out {
            write_frame(out, &format!("samples_{frame}_{count}x"), scan)?;
        }
    }
    Ok(())
}

/// The picture as `GRID` by `GRID` block averages of all its colours.
fn coarse(scan: &RawScan) -> Vec<f64> {
    let (width, height) = (scan.width as usize, scan.height as usize);
    let mut blocks = vec![(0.0, 0_u64); GRID * GRID];
    for (i, pixel) in scan.rgb16.as_chunks::<3>().0.iter().enumerate() {
        let (x, y) = (i % width.max(1), i / width.max(1));
        let block = (y * GRID / height.max(1)) * GRID + x * GRID / width.max(1);
        if let Some(block) = blocks.get_mut(block) {
            block.0 += pixel.iter().map(|&v| f64::from(v)).sum::<f64>();
            block.1 += 1;
        }
    }
    blocks
        .iter()
        .map(|&(sum, count)| sum / count.max(1) as f64)
        .collect()
}

/// The blocks turned over left to right, top to bottom, or both.
fn turned(blocks: &[f64], mirror: bool, flip: bool) -> Vec<f64> {
    let over = |i: usize, turn: bool| if turn { GRID - 1 - i } else { i };
    (0..GRID * GRID)
        .map(|i| blocks[over(i / GRID, flip) * GRID + over(i % GRID, mirror)])
        .collect()
}

fn correlation(a: &[f64], b: &[f64]) -> f64 {
    let average = |v: &[f64]| v.iter().sum::<f64>() / v.len().max(1) as f64;
    let (ma, mb) = (average(a), average(b));
    let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
    for (x, y) in a.iter().zip(b) {
        cov += (x - ma) * (y - mb);
        va += (x - ma).powi(2);
        vb += (y - mb).powi(2);
    }
    if va > 0.0 && vb > 0.0 {
        cov / (va * vb).sqrt()
    } else {
        0.0
    }
}

fn compare(source: &CoolscanSource, args: &Args) -> Res<()> {
    let (frame, dpi) = (args.number(1)?, args.dpi(2)?);
    say("scanning with the old nkscan program");
    let old = one_frame(&NkscanSource::from_env(), frame, dpi, 1)?;
    say("scanning with the app's own scanner code");
    let new = one_frame(source, frame, dpi, 1)?;

    say(format!(
        "size: old {} x {}, new {} x {}",
        old.width, old.height, new.width, new.height
    ));
    for (channel, name) in ["red", "green", "blue"].iter().enumerate() {
        let of = |scan: &RawScan| mean(scan.rgb16.iter().skip(channel).step_by(3).copied());
        say(format!(
            "mean {name}: new / old = {:.3}",
            of(&new) / of(&old)
        ));
    }
    match (&old.ir16, &new.ir16) {
        (Some(a), Some(b)) => say(format!(
            "mean infrared: new / old = {:.3}",
            mean(b.iter().copied()) / mean(a.iter().copied())
        )),
        _ => say("infrared is missing from one of the two"),
    }
    let (a, b) = (coarse(&old), coarse(&new));
    for (name, mirror, flip) in [
        ("as it is", false, false),
        ("mirrored", true, false),
        ("flipped", false, true),
        ("turned by 180 degrees", true, true),
    ] {
        say(format!(
            "correlation, new {name}: {:.3}",
            correlation(&a, &turned(&b, mirror, flip))
        ));
    }
    if let Some(out) = &args.out {
        write_frame(out, &format!("old_{frame}"), old)?;
        write_frame(out, &format!("new_{frame}"), new)?;
    }
    Ok(())
}

/// The pure parts. `cargo test -p gtp-ingest --example coolscan_roll` runs them, without a scanner.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_the_middle_step_between_neighbours_of_one_channel() {
        // Two rows of four pixels and two channels. The second channel steps by 1, 9 and 2; the
        // step from the end of a row to the start of the next does not count
        let data = [
            0, 10, 0, 11, 0, 20, 0, 22, //
            0, 500, 0, 499, 0, 490, 0, 492,
        ];
        assert_eq!(noise(&data, 4, 2, 1), 2);
        assert_eq!(noise(&data, 4, 2, 0), 0);
        assert_eq!(noise(&data, 1, 2, 1), 0, "no neighbours");
        assert_eq!(noise(&[], 0, 1, 0), 0);
    }

    #[test]
    fn the_samples_option_is_read_with_the_words_around_it() {
        let words = ["scan", "1", "--samples", "4", "2"].map(str::to_owned);
        let args = parse(words.into_iter()).unwrap();
        assert_eq!((args.samples, args.words.len()), (Some(4), 3));
        assert!(parse(["--samples".to_owned()].into_iter()).is_err());
    }
}
