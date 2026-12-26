//! R-06: can nkscan scan a frame at a position of our own choosing, and how do the thumbnail's columns
//! map to scanner addresses? Needs the LS-50 with the film loaded.
//!
//! ```text
//! cargo run --release -- table                      what nkscan finds, and how thumbnail columns map to addresses
//! cargo run --release -- all [frame]                the table, then every shift the research note asks for
//! cargo run --release -- shift <frame> <addresses>  scans <frame> as found and again moved by <addresses>
//!                                                   (negative moves it towards the start of the roll)
//! cargo run --release -- precision [frame]          small moves, each next to the move the perforation
//!                                                   readings predict
//! ```
//!
//! Everything it learns is printed and written to `probe-out/report.txt`. The scans are also written
//! there as 16-bit PGM files of the green plane (rows: along the sensor, columns: along the film). The
//! folder is git-ignored: the pictures are private.

use std::error::Error;
use std::fs::File;
use std::io::Write;
use std::path::Path;

use nkscan::{
    device,
    protocol::{
        data::{PerforationInformation, Rect},
        decode::Samples,
    },
    scan::{
        autoexpose::Exposures,
        focus::Focus,
        frame::{self, Options},
        framing::{self, Discovery, Framing},
        meter::Metering,
        pass::Pass,
        profile::Film,
        window::Recipe,
    },
    session::Session,
};

type Res<T> = Result<T, Box<dyn Error>>;

/// The resolution of the scans: coarse, because only where the picture sits matters.
const SCAN_DPI: u16 = 1000;
/// The small move, in scanner addresses (4000 per inch): 2.5 mm.
const SMALL: i64 = 400;
/// The moves of the precision run.
const FINE: [i64; 6] = [-200, -100, -50, 50, 100, 200];
/// Where the results go.
const OUT: &str = "probe-out";
/// The sensor rows are averaged into this many bands before two scans are compared.
const BANDS: usize = 24;

/// Prints a line and keeps it in the report, so that a run that stops halfway still leaves its results.
struct Report(File);

impl Report {
    fn say(&mut self, line: impl AsRef<str>) -> Res<()> {
        println!("{}", line.as_ref());
        writeln!(self.0, "{}", line.as_ref())?;
        self.0.flush()?;
        Ok(())
    }
}

enum Command {
    Table,
    All(Option<usize>),
    Shift(usize, i64),
    Precision(Option<usize>),
}

fn parse(args: &[String]) -> Res<Command> {
    const USAGE: &str = "usage: table | all [frame, from 1] | shift <frame, from 1> <addresses> | precision [frame, from 1]";
    let frame = |a: &String| a.parse::<usize>().ok().filter(|f| *f >= 1).ok_or(USAGE);
    match args {
        [c] if c == "table" => Ok(Command::Table),
        [c] if c == "all" => Ok(Command::All(None)),
        [c, f] if c == "all" => Ok(Command::All(Some(frame(f)?))),
        [c] if c == "precision" => Ok(Command::Precision(None)),
        [c, f] if c == "precision" => Ok(Command::Precision(Some(frame(f)?))),
        [c, f, by] if c == "shift" => Ok(Command::Shift(frame(f)?, by.parse().map_err(|_| USAGE)?)),
        _ => Err(USAGE.into()),
    }
}

fn main() -> Res<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let command = parse(&args)?;
    std::fs::create_dir_all(OUT)?;
    let mut report = Report(File::create(Path::new(OUT).join("report.txt"))?);
    let result = pollster::block_on(run(&command, &mut report));
    if let Err(e) = &result {
        report.say(format!("stopped: {e}"))?;
    }
    result
}

async fn run(command: &Command, report: &mut Report) -> Res<()> {
    let (_, transport) = device::Selector::Only.open().await?;
    let mut session = Session::open(transport).await?;
    report.say("connected")?;

    match session.refresh().await {
        Ok(()) | Err(nkscan::error::Error::Media(_)) => {}
        Err(e) => return Err(e.into()),
    }
    if !session.media_loaded().await? {
        return Err("no film is loaded: load the film and run again".into());
    }
    session.stage().await?;

    let film = Film::Negative;
    let mut samples = Samples::default();
    let discovery = framing::discover(&mut session, None, film, &mut samples).await?;
    describe_discovery(&session, &discovery, report)?;
    if let Some(t) = &discovery.thumbnail {
        write_pgm("thumbnail", &green(&samples, t), t.rows, t.cols)?;
    }

    // The readings nkscan places a moved frame by, in the order of the pass.
    let readings: Vec<u32> = session
        .read_perforations()
        .await?
        .perfs
        .iter()
        .map(address)
        .collect();
    report.say(format!("perforation readings: {readings:?}"))?;

    let recipe = Recipe::new(session.capabilities(), Some(SCAN_DPI), 1, false, false);
    let mut probe = Probe {
        step: f64::from(session.capabilities().address.y_axis.optical_dpi) / f64::from(SCAN_DPI),
        metering: Metering {
            lock_white_balance: Metering::locks_white_balance(film),
            base_density: discovery.base_density,
            ..Metering::new(film)
        },
        session,
        recipe,
        samples,
        exposures: None,
        failed: 0,
        readings,
    };
    let rect = |n: usize| -> Res<Rect> {
        discovery.frames.get(n - 1).copied().ok_or_else(|| {
            format!(
                "frame {n} was not found (there are {})",
                discovery.frames.len()
            )
            .into()
        })
    };

    let middle = discovery.frames.len().div_ceil(2).max(1);
    match *command {
        Command::Table => return Ok(()),
        Command::Shift(n, by) => {
            let base = rect(n)?;
            let found = probe
                .scan(report, &format!("frame-{n}-as-found"), base)
                .await?;
            probe.moved(report, n, base, &found, by).await?;
        }
        Command::Precision(n) => {
            let n = n.unwrap_or(middle);
            let base = rect(n)?;
            let found = probe
                .scan(report, &format!("frame-{n}-as-found"), base)
                .await?;
            for by in FINE {
                probe.moved(report, n, base, &found, by).await?;
            }
            // Frame 1 as far towards the start as there are addresses.
            let first = rect(1)?;
            let found = probe.scan(report, "frame-1-as-found", first).await?;
            let by = -i64::from(first.top.min(300));
            probe.moved(report, 1, first, &found, by).await?;
        }
        Command::All(n) => {
            let n = n.unwrap_or(middle);
            let base = rect(n)?;
            let half = i64::from(base.bottom - base.top) / 2;
            let found = probe
                .scan(report, &format!("frame-{n}-as-found"), base)
                .await?;
            for by in [SMALL, -SMALL, half] {
                probe.moved(report, n, base, &found, by).await?;
            }
            // Does the frame come back to its own place after the moves?
            probe.moved(report, n, base, &found, 0).await?;
            // Frame 1 towards the start of the roll, where no perforation may have been read.
            if n != 1 {
                let first = rect(1)?;
                let found = probe.scan(report, "frame-1-as-found", first).await?;
                probe.moved(report, 1, first, &found, -SMALL).await?;
            }
        }
    }
    report.say(format!(
        "done, {} moved scan(s) refused. The film is still in the scanner.",
        probe.failed
    ))
}

/// The green plane of one scan: `rows` sensor pixels by `cols` lines along the film.
struct Picture {
    plane: Vec<u16>,
    rows: usize,
    cols: usize,
}

struct Probe {
    session: Session,
    recipe: Recipe,
    metering: Metering,
    samples: Samples,
    /// The first scan's exposure, used again by all the others so that they can be compared.
    exposures: Option<Exposures>,
    /// Scanner addresses per scanned line.
    step: f64,
    failed: usize,
    /// The addresses of the perforation readings.
    readings: Vec<u32>,
}

impl Probe {
    async fn scan(&mut self, report: &mut Report, name: &str, frame: Rect) -> Res<Picture> {
        report.say(format!(
            "scanning {name}: top {} bottom {}",
            frame.top, frame.bottom
        ))?;
        let scanned = frame::scan_frame(
            &mut self.session,
            &self.recipe,
            frame,
            Options {
                exposures: self.exposures.as_ref(),
                metering: self.metering,
                clean: false,
                focus: Focus::default(),
            },
            &mut self.samples,
        )
        .await?;
        let pass = &scanned.pass;
        let picture = Picture {
            plane: green(&self.samples, pass),
            rows: pass.rows,
            cols: pass.cols,
        };
        report.say(format!(
            "  {} sensor rows x {} lines, complete {}, focus {:?}, black lines at the end {}",
            pass.rows,
            pass.cols,
            pass.complete,
            scanned.focus_position,
            black_tail(&picture)
        ))?;
        write_pgm(name, &picture.plane, picture.rows, picture.cols)?;
        self.exposures.get_or_insert(scanned.exposures);
        Ok(picture)
    }

    /// Scans frame `n` moved by `by` addresses and measures how far the picture moved. A refusal by
    /// nkscan is a result, not a reason to stop.
    async fn moved(
        &mut self,
        report: &mut Report,
        n: usize,
        base: Rect,
        found: &Picture,
        by: i64,
    ) -> Res<()> {
        let Some(frame) = shifted(base, by) else {
            self.failed += 1;
            return report.say(format!("frame {n} moved by {by}: that is before address 0"));
        };
        let picture = match self
            .scan(report, &format!("frame-{n}-moved-{by}"), frame)
            .await
        {
            Ok(picture) => picture,
            Err(e) => {
                self.failed += 1;
                return report.say(format!("frame {n} moved by {by}: refused: {e}"));
            }
        };
        if (found.rows, found.cols) != (picture.rows, picture.cols) {
            return report.say(format!(
                "frame {n} moved by {by}: the sizes differ, not compared"
            ));
        }
        report.say(format!(
            "frame {n} moved by {by}: the readings predict {:?} addresses",
            predicted(&self.readings, base.top, frame.top)
        ))?;
        let (lag, score) = best_lag(found, &picture);
        report.say(format!(
            "frame {n} moved by {by}: the picture moved by {lag} lines = {:.0} addresses \
             (correlation {score:.3}; one line is {:.2} addresses)",
            lag as f64 * self.step,
            self.step
        ))
    }
}

/// The address of a perforation reading at 4000 dpi, as nkscan 0.22 computes it (`Spec::address`, not
/// public): 756 addresses a perforation, 154 a fifth of it, 7 an encoder pulse.
fn address(r: &PerforationInformation) -> u32 {
    let decimal = u32::from(r.perf_decimal);
    let length = if decimal < 4 { 154 } else { 756 - 4 * 154 };
    u32::from(r.perf_number) * 756 + decimal * 154 + u32::from(r.pulse_number).min(length - 1) * 7
}

/// How far a frame moves if the unit goes by the last reading at or before its top and not by the top
/// itself.
fn predicted(readings: &[u32], from: u32, to: u32) -> Option<i64> {
    let at = |top: u32| readings.iter().rev().find(|a| **a <= top).copied();
    Some(i64::from(at(to)?) - i64::from(at(from)?))
}

fn shifted(base: Rect, by: i64) -> Option<Rect> {
    let to = |v: u32| u32::try_from(i64::from(v) + by).ok();
    Some(Rect {
        top: to(base.top)?,
        bottom: to(base.bottom)?,
        ..base
    })
}

fn describe_discovery(session: &Session, discovery: &Discovery, report: &mut Report) -> Res<()> {
    let caps = session.capabilities();
    let y = &caps.address.y_axis;
    report.say(format!("framing mechanism: {:?}", Framing::choose(caps)))?;
    report.say(format!(
        "y axis: optical {} dpi, boundary {}, addresses {}..={}",
        y.optical_dpi, y.boundary, y.address_range.start, y.address_range.last
    ))?;
    report.say(format!("frames found: {}", discovery.frames.len()))?;
    let columns = discovery.column_addresses.as_deref().unwrap_or_default();
    for (i, f) in discovery.frames.iter().enumerate() {
        let gap = discovery
            .frames
            .get(i + 1)
            .map(|next| i64::from(next.top) - i64::from(f.bottom));
        report.say(format!(
            "  frame {:>2}: top {:>7} bottom {:>7} (length {}), gap after it {gap:?}, thumbnail column {:?}",
            i + 1,
            f.top,
            f.bottom,
            f.bottom - f.top,
            columns.iter().position(|a| *a >= f.top)
        ))?;
    }
    match &discovery.thumbnail {
        Some(t) => report.say(format!(
            "thumbnail: {} sensor rows x {} columns",
            t.rows, t.cols
        ))?,
        None => report.say("thumbnail: none")?,
    }
    report.say(format!("line pitch: {:?}", discovery.line_pitch))?;
    let steps = columns
        .windows(2)
        .map(|w| i64::from(w[1]) - i64::from(w[0]));
    match (columns.first(), columns.last()) {
        (Some(first), Some(last)) => report.say(format!(
            "column addresses: {} columns, first {first}, last {last}, step min {:?} max {:?}",
            columns.len(),
            steps.clone().min(),
            steps.max()
        )),
        _ => report.say("column addresses: none"),
    }
}

/// The green plane of the last pass.
fn green(samples: &Samples, pass: &Pass) -> Vec<u16> {
    let plane = samples.colors.get(1).or_else(|| samples.colors.first());
    plane
        .map(|p| p[..(pass.rows * pass.cols).min(p.len())].to_vec())
        .unwrap_or_default()
}

/// How many whole lines at the end are zero: nkscan's source says a unit sends black data past the end
/// of a frame that is not in its table.
fn black_tail(p: &Picture) -> usize {
    (0..p.cols)
        .rev()
        .take_while(|x| (0..p.rows).all(|y| p.plane.get(y * p.cols + x).is_none_or(|v| *v == 0)))
        .count()
}

/// Mean brightness per band of sensor rows and line along the film.
fn bands(p: &Picture) -> Vec<Vec<f64>> {
    let height = (p.rows / BANDS).max(1);
    (0..p.rows / height)
        .map(|band| {
            (0..p.cols)
                .map(|x| {
                    let rows = band * height..(band + 1) * height;
                    let sum: f64 = rows.map(|y| f64::from(p.plane[y * p.cols + x])).sum();
                    sum / height as f64
                })
                .collect()
        })
        .collect()
}

/// How many lines further along the film `b` starts than `a`, and the correlation there. Every lag that
/// leaves at least a third of the picture in common is tried. Each band is compared about its own
/// mean, so that the rebate along the edges does not make every lag look good.
fn best_lag(a: &Picture, b: &Picture) -> (i64, f64) {
    let (cols, a, b) = (a.cols as i64, bands(a), bands(b));
    let most = cols - (cols / 3).max(1);
    let mut best = (0, f64::MIN);
    for lag in -most..=most {
        let (from, to) = (lag.max(0), cols + lag.min(0));
        let (mut cov, mut va, mut vb) = (0.0, 0.0, 0.0);
        for (a, b) in a.iter().zip(&b) {
            let a = &a[from as usize..to as usize];
            let b = &b[(from - lag) as usize..(to - lag) as usize];
            let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
            let (ma, mb) = (mean(a), mean(b));
            for (x, y) in a.iter().zip(b) {
                cov += (x - ma) * (y - mb);
                va += (x - ma).powi(2);
                vb += (y - mb).powi(2);
            }
        }
        let score = if va > 0.0 && vb > 0.0 {
            cov / (va * vb).sqrt()
        } else {
            0.0
        };
        if score > best.1 {
            best = (lag, score);
        }
    }
    best
}

fn write_pgm(name: &str, plane: &[u16], rows: usize, cols: usize) -> Res<()> {
    let mut file = File::create(Path::new(OUT).join(format!("{name}.pgm")))?;
    write!(file, "P5\n{cols} {rows}\n65535\n")?;
    let bytes: Vec<u8> = plane.iter().flat_map(|v| v.to_be_bytes()).collect();
    file.write_all(&bytes)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROWS: usize = 96;
    const COLS: usize = 300;

    /// A window on an endless uneven strip, starting `top` lines along it.
    fn window(top: usize) -> Picture {
        let value = |y: usize, x: usize| {
            let mut h = ((y / 8) * 7919 + (x / 5) * 104_729) as u32;
            h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
            ((h ^ (h >> 15)) & 0x7fff) as u16 + 1
        };
        Picture {
            plane: (0..ROWS)
                .flat_map(|y| (0..COLS).map(move |x| value(y, top + x)))
                .collect(),
            rows: ROWS,
            cols: COLS,
        }
    }

    #[test]
    fn the_measured_move_has_the_size_and_sign_of_the_real_one() {
        let base = window(500);
        for by in [0_i64, 40, -40, 150] {
            let (lag, score) = best_lag(&base, &window((500 + by) as usize));
            assert_eq!(lag, by);
            assert!(score > 0.99, "{score}");
        }
    }

    #[test]
    fn black_lines_are_counted_only_at_the_end() {
        let mut p = window(0);
        for y in 0..ROWS {
            p.plane[y * COLS + 10] = 0;
            for x in COLS - 7..COLS {
                p.plane[y * COLS + x] = 0;
            }
        }
        assert_eq!(black_tail(&p), 7);
    }

    #[test]
    fn a_move_is_predicted_from_the_readings_before_both_tops() {
        let readings = [0, 42, 84, 126, 168];
        assert_eq!(predicted(&readings, 50, 130), Some(84));
        assert_eq!(predicted(&readings, 42, 83), Some(0));
        assert_eq!(predicted(&readings[1..], 50, 10), None);
    }

    #[test]
    fn a_frame_cannot_move_before_the_start() {
        let base = Rect {
            top: 300,
            left: 0,
            bottom: 6259,
            right: 3945,
        };
        assert!(shifted(base, -400).is_none());
        assert_eq!(
            shifted(base, 400).map(|r| (r.top, r.bottom)),
            Some((700, 6659))
        );
    }
}
