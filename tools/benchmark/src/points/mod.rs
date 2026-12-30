//! `benchmark points` (R-08): how Nikon Scan sets the black and white points of a colour
//! negative, and which rule using only the picture, its roll and the film base comes closest.
//!
//! Each pair of the manifest (a raw LS-50 scan and Nikon Scan's positive of the same frame) is
//! averaged over a common coarse grid ([`sample`], [`collect`]). A model of Nikon Scan's
//! conversion ([`model`]: the app's inversion, one tone curve and one matrix) is fitted with one
//! stock left out at a time, and the points of the held-out frames are scored: the best points,
//! today's, and the candidate rules R1 to R7 ([`rows`], [`rules`], [`percentile`], [`learn`], [`score`]).
//!
//! A pair's `set` in the manifest says what it is for: `first` (the default, on which the pass
//! mark is judged), `more`, or `test`. Nothing is learned from a test pair.

pub mod align;
pub mod cache;
pub mod collect;
pub mod data;
pub mod fit;
pub mod learn;
pub mod lm;
pub mod model;
pub mod nikon;
pub mod percentile;
pub mod print;
pub mod render;
pub mod rows;
pub mod rules;
pub mod sample;
pub mod score;
pub mod search;
pub mod summary;
#[cfg(test)]
pub mod testing;

use std::io::Write;
use std::path::PathBuf;

use gtp_core::{AppError, ErrorCode};
use serde::Serialize;

use crate::manifest::{self, Pair, Set};
use cache::{Cache, Entry};
use collect::{collect, frame_of, named};
use data::{stock_of, Frame};
use learn::Fold;
use nikon::Nikon;
use score::FrameResult;
use summary::{Sensitivity, SetMarks, SetTable};

/// A cell whose positive is more uneven than this (see [`sample::SampleCell::spread`]) is left
/// out: the average of a textured area is not a colour that one density can be asked to give.
/// Frozen: the report shows what the first set says at [`OTHER_SPREADS`] too.
pub const MAX_SPREAD: f32 = 0.05;
/// The other limits of the sensitivity table: a tighter one, and none.
const OTHER_SPREADS: [Option<f32>; 2] = [Some(0.03), None];
/// A base this bright in red is taken as clipped. The estimate is a middle value of the rebate,
/// so with much of the rebate at full scale it still reads a little under it.
const RED_CLIPPED_BASE: f32 = 0.98;
/// Stocks held out at the same time.
const THREADS: usize = 4;

/// What `benchmark points` was asked for.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub manifest: PathBuf,
    pub cache: Option<PathBuf>,
    pub renders: Option<PathBuf>,
    /// Render only the pairs whose name contains one of these; all when empty.
    pub renders_only: Vec<String>,
    pub exclude_stock: Vec<String>,
    pub json: Option<PathBuf>,
}

/// What was taken from one pair.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FrameInfo {
    pub name: String,
    pub roll: String,
    pub set: Set,
    /// The registration's correlation, and after the finer search.
    pub score: Option<f32>,
    pub refined: Option<f32>,
    /// The film base of the frame's roll, and the frame's own.
    pub base: [f32; 3],
    pub own_base: [f32; 3],
    pub own_confidence: f32,
    /// The roll's base reads full scale in red ([`RED_CLIPPED_BASE`]): the true one is not known.
    pub red_clipped: bool,
    pub cells: usize,
    /// Left out for an uneven picture.
    pub textured: usize,
    pub clipped: u32,
    pub outside: u32,
    pub today_black: [f32; 3],
    pub today_white: [f32; 3],
    pub crop: [f32; 4],
    /// Why the frame is not scored; `None` when it is.
    pub left_out: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub frames: Vec<FrameInfo>,
    /// The pairs `--exclude-stock` took out.
    pub excluded: Vec<String>,
    pub results: Vec<FrameResult>,
    pub folds: Vec<Fold>,
    /// Every row summed up, set by set.
    pub tables: Vec<SetTable>,
    /// The candidates against the pass mark, on the first set and on the test set.
    pub pass_marks: Vec<SetMarks>,
    /// The first set at each limit of unevenness.
    pub sensitivity: Vec<Sensitivity>,
    pub nikon: Nikon,
}

fn info(frame: &Frame, entry: &Entry) -> FrameInfo {
    let measured = &entry.measured;
    FrameInfo {
        name: frame.name.clone(),
        roll: frame.roll.clone(),
        set: frame.set,
        score: measured.score,
        refined: measured.refined,
        base: frame.base,
        own_base: measured.own_base,
        own_confidence: measured.own_confidence,
        red_clipped: frame.base[0] >= RED_CLIPPED_BASE,
        cells: frame.cells.len(),
        textured: measured.grid.cells.len() - frame.cells.len(),
        clipped: measured.grid.clipped,
        outside: measured.grid.outside,
        today_black: entry.today.black,
        today_white: entry.today.white,
        crop: entry.today.crop,
        left_out: frame.left_out.clone(),
    }
}

fn invalid(message: &str, details: &str) -> AppError {
    AppError::new(ErrorCode::InvalidInput, message).with_details(details.to_string())
}

/// The pairs left after `--exclude-stock`, and the names taken out. A stock that no pair has is
/// an error, so that a typing mistake does not pass unnoticed.
pub fn choose<'a>(
    pairs: &'a [Pair],
    exclude: &[String],
) -> Result<(Vec<&'a Pair>, Vec<String>), AppError> {
    for stock in exclude {
        if !pairs.iter().any(|p| stock_of(&p.roll) == stock) {
            return Err(invalid("No pair is of the stock to exclude.", stock));
        }
    }
    let (out, kept): (Vec<&Pair>, Vec<&Pair>) = pairs
        .iter()
        .partition(|p| exclude.iter().any(|s| stock_of(&p.roll) == s));
    Ok((kept, out.iter().map(|p| p.name.clone()).collect()))
}

/// Test pairs need rolls of their own: a roll shares its film base and its balance, which would
/// carry something of a test frame into the other sets.
fn check_sets(pairs: &[&Pair]) -> Result<(), AppError> {
    let mixed = pairs.iter().find(|a| {
        pairs
            .iter()
            .any(|b| a.roll == b.roll && a.set == Set::Test && b.set != Set::Test)
    });
    mixed.map_or(Ok(()), |pair| {
        Err(invalid(
            "A roll with test pairs may hold no other pairs; name it \"Stock / X\".",
            &pair.roll,
        ))
    })
}

/// Whether `--renders-only` asks for the pair.
fn wanted_render(name: &str, only: &[String]) -> bool {
    only.is_empty() || only.iter().any(|part| name.contains(part))
}

/// The candidate with the lowest median over the first set (the further frames without one, never
/// the test frames), with the fitted matrix; ties go to the lower equal-weight mean.
pub fn best_rule(tables: &[SetTable]) -> usize {
    tables
        .iter()
        .find(|t| t.set != Set::Test)
        .and_then(|t| {
            t.rows[0]
                .iter()
                .filter(|(row, _)| rows::CANDIDATES.contains(row))
                .min_by(|a, b| {
                    let median = a.1.all.median.total_cmp(&b.1.all.median);
                    median.then(a.1.equal_weight.total_cmp(&b.1.equal_weight))
                })
        })
        .map_or(rows::CANDIDATES[0], |(row, _)| *row)
}

/// Runs the whole measurement and writes its tables to `out`; `note` hears of the progress.
pub fn run(
    options: &Options,
    out: &mut dyn Write,
    note: &mut dyn FnMut(&str),
) -> Result<(), AppError> {
    let manifest = manifest::read(&options.manifest)?;
    let (pairs, excluded) = choose(&manifest.pairs, &options.exclude_stock)?;
    check_sets(&pairs)?;
    for part in &options.renders_only {
        if !pairs.iter().any(|p| p.name.contains(part)) {
            return Err(invalid("No pair's name contains the text to render.", part));
        }
    }
    let cache = options.cache.as_deref().map(Cache::open).transpose()?;
    if let Some(folder) = &options.renders {
        cache::check_private_folder(folder)?;
    }
    let entries = collect(&manifest, &pairs, cache.as_ref(), note)?;
    let frames_at = |limit: f32| -> Vec<Frame> {
        pairs
            .iter()
            .zip(&entries)
            .map(|(p, e)| frame_of(p, e, limit))
            .collect()
    };
    let frames = frames_at(MAX_SPREAD);
    let mut stocks: Vec<&str> = frames
        .iter()
        .filter(|f| f.usable() && f.set != Set::Test)
        .map(Frame::stock)
        .collect();
    stocks.sort_unstable();
    stocks.dedup();
    if stocks.len() < 2 {
        return Err(invalid(
            "Leaving one stock out needs usable frames of at least two stocks that are not test frames.",
            &stocks.join(", "),
        ));
    }
    let (folds, results) = score::score(&frames, THREADS, &|_| true, note)?;
    let mut sensitivity = vec![summary::sensitivity(Some(MAX_SPREAD), &results)];
    for limit in OTHER_SPREADS {
        note(&format!("sensitivity: uneven-cell limit {limit:?}"));
        let other = frames_at(limit.unwrap_or(f32::INFINITY));
        let first = |f: &Frame| f.set == Set::First;
        let (_, scored) = score::score(&other, THREADS, &first, note)?;
        sensitivity.push(summary::sensitivity(limit, &scored));
    }
    // Tightest first, no filter last.
    sensitivity.sort_by(|a, b| {
        let of = |s: &Sensitivity| s.limit.unwrap_or(f32::INFINITY);
        of(a).total_cmp(&of(b))
    });
    note("fitting what Nikon Scan keeps");
    let report = Report {
        frames: frames
            .iter()
            .zip(&entries)
            .map(|(f, e)| info(f, e))
            .collect(),
        excluded,
        nikon: nikon::describe(&frames),
        tables: summary::set_tables(&results, |r, m, row| r.median[m][row]),
        pass_marks: summary::set_marks(&results),
        sensitivity,
        results,
        folds,
    };
    let io = |err: std::io::Error| {
        AppError::new(ErrorCode::Io, "The report could not be written.")
            .with_details(err.to_string())
    };
    print::report(out, &report).map_err(io)?;
    if let Some(path) = &options.json {
        let text = serde_json::to_string_pretty(&report).map_err(AppError::internal)?;
        std::fs::write(path, text).map_err(io)?;
    }
    if let Some(folder) = &options.renders {
        renders(folder, options, &report, &pairs, &frames, &entries, note)?;
        writeln!(
            out,
            "\nRenders in {}: today's (scaled) | {} | Nikon Scan.",
            folder.display(),
            rows::ROW_NAMES[best_rule(&report.tables)]
        )
        .map_err(io)?;
    }
    Ok(())
}

fn renders(
    folder: &std::path::Path,
    options: &Options,
    report: &Report,
    pairs: &[&Pair],
    frames: &[Frame],
    entries: &[Entry],
    note: &mut dyn FnMut(&str),
) -> Result<(), AppError> {
    std::fs::create_dir_all(folder).map_err(|err| {
        AppError::new(ErrorCode::Io, "The render folder could not be made.")
            .with_details(err.to_string())
    })?;
    let best = best_rule(&report.tables);
    for ((pair, frame), entry) in pairs.iter().zip(frames).zip(entries) {
        if !wanted_render(&frame.name, &options.renders_only) {
            continue;
        }
        let found = report.results.iter().find(|r| r.name == frame.name);
        let fold = report.folds.iter().find(|f| f.stock == frame.stock());
        let (Some(result), Some(fold), Some(placement)) =
            (found, fold, entry.measured.placement.as_ref())
        else {
            continue;
        };
        note(&format!("rendering {}", frame.name));
        render::frame(
            &folder.join(render::file_name(&frame.name)),
            pair,
            placement,
            frame.base,
            &render::Look {
                model: &fold.models[0],
                today: result.points[0][rows::TODAY],
                rule: result.points[0][best],
            },
        )
        .map_err(|e| named(pair, e))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Source;

    fn pair(name: &str, roll: &str, set: Set) -> Pair {
        Pair {
            name: name.into(),
            roll: roll.into(),
            source: Source::Scan(PathBuf::from(name)),
            reference: PathBuf::from(name),
            set,
        }
    }

    #[test]
    fn test_pairs_need_rolls_of_their_own() {
        let ok = [
            pair("a", "S", Set::First),
            pair("b", "S", Set::More),
            pair("c", "S / T", Set::Test),
        ];
        assert!(check_sets(&ok.iter().collect::<Vec<_>>()).is_ok());
        let mixed = [pair("a", "S", Set::First), pair("b", "S", Set::Test)];
        let err = check_sets(&mixed.iter().collect::<Vec<_>>()).unwrap_err();
        assert_eq!(err.details.as_deref(), Some("S"));
    }

    #[test]
    fn a_stock_is_excluded_with_all_its_rolls_and_renders_are_picked_by_name() {
        let pairs = [
            pair("a", "S", Set::First),
            pair("b", "S / B", Set::More),
            pair("c", "T", Set::First),
        ];
        let (kept, out) = choose(&pairs, &["S".to_string()]).unwrap();
        assert_eq!((kept.len(), kept[0].name.as_str()), (1, "c"));
        assert_eq!(out, ["a", "b"]);
        assert!(choose(&pairs, &["s".to_string()]).is_err());
        let only = ["/ A".to_string(), "0002".to_string()];
        assert!(wanted_render("x / A 0001", &only) && wanted_render("y 0002", &only));
        assert!(!wanted_render("x / B 0001", &only));
        assert!(wanted_render("anything", &[]));
    }
}
