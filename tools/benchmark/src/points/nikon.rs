//! What Nikon Scan keeps fixed: the points it would have used, fitted frame by frame under one
//! curve and matrix (learned from all stocks; this describes, it does not score), and how they
//! vary within a roll and between stocks. The proportions of the three ranges hold when the curve
//! is pinned elsewhere; the densities themselves do not, so the two are printed apart. Test
//! frames are left out.

use std::collections::BTreeMap;
use std::io::{self, Write};

use serde::Serialize;

use crate::manifest::Set;
use crate::points::data::{process_of, spread, Frame, Process};
use crate::points::fit::fit_points;
use crate::points::learn::{fit_training, training_frames};
use crate::points::model::{Model, Points, G_AT_BLACK, G_AT_WHITE};
use crate::points::rules::frame_score;
use crate::points::summary::middle;

/// Cells a frame's points are fitted on here.
const CELLS: usize = 900;

/// The quantities of a frame's points that might stay the same.
pub const QUANTITIES: [&str; 9] = [
    "range R:G",
    "range B:G",
    "black R over base",
    "black G over base",
    "black B over base",
    "black R-G",
    "black B-G",
    "range G",
    "white G over base",
];

/// The quantities before this one are proportions of the ranges.
const PROPORTIONS: usize = 2;

/// The [`QUANTITIES`] of a set of points.
pub fn quantities(points: &Points) -> [f64; 9] {
    let [r, g, b] = points.range();
    let black = points.black;
    [
        r / g,
        b / g,
        black[0],
        black[1],
        black[2],
        black[0] - black[1],
        black[2] - black[1],
        g,
        points.white[1],
    ]
}

/// One frame's points as Nikon Scan's picture says them, and today's.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NikonFrame {
    pub name: String,
    pub roll: String,
    pub stock: String,
    pub nikon: [f64; 9],
    pub today: [f64; 9],
    /// The median CIEDE2000 with those points.
    pub difference: f32,
}

/// The middle and the spread (90th minus 10th percentile, nearest rank) of each quantity.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Spread {
    pub name: String,
    pub frames: usize,
    pub middle: [f64; 9],
    pub spread: [f64; 9],
}

/// Green's range over red's and over blue's for one development process: the median of the
/// stocks' medians, and the lowest and highest of those.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ProcessLine {
    pub process: &'static str,
    pub stocks: usize,
    pub frames: usize,
    pub green_red: [f64; 3],
    pub green_blue: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Nikon {
    pub model: Model,
    pub frames: Vec<NikonFrame>,
    pub rolls: Vec<Spread>,
    pub today_rolls: Vec<Spread>,
    /// The spread of the stocks' middles.
    pub between_stocks: [f64; 9],
    pub today_between_stocks: [f64; 9],
    pub processes: Vec<ProcessLine>,
}

fn percentile(sorted: &[f64], share: f64) -> f64 {
    let at = ((sorted.len() - 1) as f64 * share).round() as usize;
    sorted.get(at).copied().unwrap_or(0.0)
}

fn spread_of(name: &str, rows: &[[f64; 9]]) -> Spread {
    let column = |q: usize| {
        let mut values: Vec<f64> = rows.iter().map(|r| r[q]).collect();
        values.sort_unstable_by(f64::total_cmp);
        values
    };
    Spread {
        name: name.to_string(),
        frames: rows.len(),
        middle: std::array::from_fn(|q| {
            let values: Vec<f32> = column(q).iter().map(|v| *v as f32).collect();
            f64::from(middle(&values))
        }),
        spread: std::array::from_fn(|q| {
            let values = column(q);
            percentile(&values, 0.9) - percentile(&values, 0.1)
        }),
    }
}

fn grouped(
    frames: &[NikonFrame],
    key: impl Fn(&NikonFrame) -> &str,
    value: impl Fn(&NikonFrame) -> [f64; 9],
) -> Vec<Spread> {
    let mut groups: BTreeMap<&str, Vec<[f64; 9]>> = BTreeMap::new();
    for frame in frames {
        groups.entry(key(frame)).or_default().push(value(frame));
    }
    groups.iter().map(|(k, rows)| spread_of(k, rows)).collect()
}

/// The median, lowest and highest of the stocks' medians of `value`.
fn over_stocks(frames: &[&NikonFrame], value: impl Fn(&NikonFrame) -> f64) -> (usize, [f64; 3]) {
    let mut stocks: BTreeMap<&str, Vec<f32>> = BTreeMap::new();
    for frame in frames {
        stocks
            .entry(&frame.stock)
            .or_default()
            .push(value(frame) as f32);
    }
    let middles: Vec<f32> = stocks.values().map(|v| middle(v)).collect();
    let low = middles.iter().copied().fold(f32::MAX, f32::min);
    let high = middles.iter().copied().fold(f32::MIN, f32::max);
    (middles.len(), [middle(&middles), low, high].map(f64::from))
}

fn processes(frames: &[NikonFrame]) -> Vec<ProcessLine> {
    [(Process::C41, "C-41"), (Process::Ecn2, "ECN-2")]
        .into_iter()
        .filter_map(|(process, name)| {
            let chosen: Vec<&NikonFrame> = frames
                .iter()
                .filter(|f| process_of(&f.roll) == Some(process))
                .collect();
            let (stocks, green_red) = over_stocks(&chosen, |f| 1.0 / f.nikon[0]);
            let (_, green_blue) = over_stocks(&chosen, |f| 1.0 / f.nikon[1]);
            (!chosen.is_empty()).then_some(ProcessLine {
                process: name,
                stocks,
                frames: chosen.len(),
                green_red,
                green_blue,
            })
        })
        .collect()
}

/// Fits one model on all stocks and the points under it of every usable frame that is not a test
/// frame.
pub fn describe(frames: &[Frame]) -> Nikon {
    let model = fit_training(frames, &training_frames(frames, None), true);
    let list: Vec<NikonFrame> = frames
        .iter()
        .filter(|f| f.usable() && f.set != Set::Test)
        .map(|frame| {
            let points = fit_points(&model, &spread(&frame.cells, CELLS), frame.picture());
            NikonFrame {
                name: frame.name.clone(),
                roll: frame.roll.clone(),
                stock: frame.stock().to_string(),
                nikon: quantities(&points),
                today: quantities(&frame.today),
                difference: frame_score(&model, &frame.cells, &points, 1.0),
            }
        })
        .collect();
    let between = |value: fn(&NikonFrame) -> [f64; 9]| {
        let middles: Vec<[f64; 9]> = grouped(&list, |f| &f.stock, value)
            .iter()
            .map(|s| s.middle)
            .collect();
        std::array::from_fn(|q| {
            let low = middles.iter().map(|m| m[q]).fold(f64::MAX, f64::min);
            let high = middles.iter().map(|m| m[q]).fold(f64::MIN, f64::max);
            high - low
        })
    };
    Nikon {
        rolls: grouped(&list, |f| &f.roll, |f| f.nikon),
        today_rolls: grouped(&list, |f| &f.roll, |f| f.today),
        between_stocks: between(|f| f.nikon),
        today_between_stocks: between(|f| f.today),
        processes: processes(&list),
        frames: list,
        model,
    }
}

fn spreads(out: &mut dyn Write, rows: &[Spread], from: usize, to: usize) -> io::Result<()> {
    for s in rows {
        write!(out, "  {:<34} n={:<3}", s.name, s.frames)?;
        for q in from..to {
            write!(out, " {:>6.3}/{:<5.3}", s.middle[q], s.spread[q])?;
        }
        writeln!(out)?;
    }
    Ok(())
}

/// The columns `from..to` of the quantities, frame by frame, roll by roll and between stocks.
fn part(out: &mut dyn Write, found: &Nikon, from: usize, to: usize) -> io::Result<()> {
    writeln!(
        out,
        "Columns: {}; median dE",
        QUANTITIES[from..to].join(" | ")
    )?;
    for f in &found.frames {
        write!(out, "  {:<34}", f.name)?;
        for v in &f.nikon[from..to] {
            write!(out, " {v:>6.3}")?;
        }
        writeln!(out, "  {:>5.1}", f.difference)?;
    }
    writeln!(
        out,
        "Per roll, Nikon: median / spread (90th - 10th percentile), same columns:"
    )?;
    spreads(out, &found.rolls, from, to)?;
    writeln!(out, "Per roll, today's points: median / spread:")?;
    spreads(out, &found.today_rolls, from, to)?;
    for (label, values) in [
        ("Nikon", found.between_stocks),
        ("today", found.today_between_stocks),
    ] {
        write!(
            out,
            "Between stocks (range of the stocks' medians), {label}:"
        )?;
        for v in &values[from..to] {
            write!(out, " {v:.3}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}

/// Writes what was found.
pub fn print(out: &mut dyn Write, found: &Nikon) -> io::Result<()> {
    writeln!(
        out,
        "\nWhat Nikon Scan keeps: points fitted per frame under one curve and matrix learned from all stocks (descriptive; no test frames)."
    )?;
    writeln!(
        out,
        "\nRange proportions (these hold when the curve is pinned elsewhere)."
    )?;
    part(out, found, 0, PROPORTIONS)?;
    writeln!(
        out,
        "Per process, green's range over red's and blue's (median of the stocks' medians, lowest to highest stock):"
    )?;
    for p in &found.processes {
        let [gr, gr_low, gr_high] = p.green_red;
        let [gb, gb_low, gb_high] = p.green_blue;
        writeln!(
            out,
            "  {:<6} G:R {gr:.3} ({gr_low:.3} to {gr_high:.3}), G:B {gb:.3} ({gb_low:.3} to {gb_high:.3}); {} stocks, {} frames",
            p.process, p.stocks, p.frames
        )?;
    }
    writeln!(
        out,
        "\nAbsolute densities (these depend on the pins g(0) = {G_AT_BLACK} and g(1) = {G_AT_WHITE}: other pins move them)."
    )?;
    part(out, found, PROPORTIONS, QUANTITIES.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{frame, truth};

    #[test]
    fn proportions_and_spreads_are_reported_per_roll() {
        let model = truth();
        let frames: Vec<Frame> = (0..4)
            .map(|i| {
                let roll = if i < 2 { "a" } else { "b" };
                frame(&format!("f{i}"), roll, i, &model)
            })
            .collect();
        let found = describe(&frames);
        assert_eq!(found.frames.len(), 4);
        assert_eq!(found.rolls.len(), 2);
        // The truth keeps red at 0.9 and blue at 1.25 of a green range of 1.1.
        for f in &found.frames {
            assert!((f.nikon[0] - 0.9 / 1.1).abs() < 0.08, "{:?}", f.nikon);
            assert!((f.nikon[1] - 1.25 / 1.1).abs() < 0.08, "{:?}", f.nikon);
        }
        assert!(found.rolls[0].spread[0] < 0.08);
    }

    #[test]
    fn processes_give_each_stock_one_say_and_test_frames_none() {
        let model = truth();
        let mut frames: Vec<Frame> = ["A C41", "A C41", "A C41", "B C41", "V ECN2", "T C41"]
            .iter()
            .enumerate()
            .map(|(i, roll)| frame(&format!("f{i}"), roll, i, &model))
            .collect();
        frames[5].set = Set::Test;
        let found = describe(&frames);
        assert_eq!(found.frames.len(), 5);
        let of: Vec<(&str, usize, usize)> = found
            .processes
            .iter()
            .map(|p| (p.process, p.stocks, p.frames))
            .collect();
        assert_eq!(of, [("C-41", 2, 4), ("ECN-2", 1, 1)]);
        // The truth keeps green at 1.1, red at 0.9 and blue at 1.25.
        let c41 = &found.processes[0];
        assert!((c41.green_red[0] - 1.1 / 0.9).abs() < 0.1, "{c41:?}");
        assert!((c41.green_blue[0] - 1.1 / 1.25).abs() < 0.1, "{c41:?}");
        let mut text = Vec::new();
        print(&mut text, &found).unwrap();
        let text = String::from_utf8(text).unwrap();
        let split = text.find("Absolute densities").unwrap();
        assert!(text[..split].contains("range R:G | range B:G"));
        assert!(!text[..split].contains("black R over base"));
        assert!(text[split..].contains("black R over base"));
    }
}
