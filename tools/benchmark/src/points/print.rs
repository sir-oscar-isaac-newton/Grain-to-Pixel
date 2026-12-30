//! The tables of `benchmark points`.

use std::io::{self, Write};

use crate::points::data::LEVEL_PERCENTILES;
use crate::points::learn::Fold;
use crate::points::nikon;
use crate::points::rows::*;
use crate::points::rules::FilmBaseRule;
use crate::points::score::{FrameResult, MATRIX_NAMES};
use crate::points::summary::{
    set_name, set_tables, Group, PassMark, Sensitivity, SetMarks, SetTable, PASS_LOSS, PASS_MEDIAN,
};
use crate::points::{FrameInfo, Report, MAX_SPREAD};

fn frames(out: &mut dyn Write, list: &[FrameInfo], excluded: &[String]) -> io::Result<()> {
    writeln!(out, "\nFrames (every pair of the manifest):")?;
    writeln!(
        out,
        "{:<34} {:<9} {:>6} {:>7}  {:<19} {:>7} {:>6} {:>8} {:>7} {:>7}  status",
        "frame",
        "set",
        "match",
        "refined",
        "roll film base",
        "red",
        "cells",
        "textured",
        "clipped",
        "outside"
    )?;
    let number = |v: Option<f32>| v.map_or("-".to_string(), |v| format!("{v:.3}"));
    for f in list {
        let [r, g, b] = f.base;
        writeln!(
            out,
            "{:<34} {:<9} {:>6} {:>7}  {r:.3} {g:.3} {b:.3}   {:>7} {:>6} {:>8} {:>7} {:>7}  {}",
            f.name,
            set_name(f.set),
            number(f.score),
            number(f.refined),
            if f.red_clipped { "clipped" } else { "" },
            f.cells,
            f.textured,
            f.clipped,
            f.outside,
            f.left_out.as_deref().unwrap_or("scored")
        )?;
    }
    if !excluded.is_empty() {
        writeln!(
            out,
            "Excluded by --exclude-stock ({}): {}",
            excluded.len(),
            excluded.join(", ")
        )?;
    }
    Ok(())
}

/// The heading of the group of rows that starts at `row`.
fn heading(row: usize) -> Option<&'static str> {
    match row {
        R1_TOLD => Some("informative, not candidates:"),
        TODAY_UNSCALED => Some("as built, without shift and scale:"),
        _ => None,
    }
}

/// One set's rows with matrix `m`: frames, median, worst, equal-weight mean, then per stock.
fn table(out: &mut dyn Write, t: &SetTable, m: usize, rows: &[usize]) -> io::Result<()> {
    writeln!(
        out,
        "{:<26} {:>4} {:>7} {:>6} {:>11}",
        "row", "n", "median", "worst", "stock mean"
    )?;
    for (row, s) in t.rows[m].iter().filter(|(row, _)| rows.contains(row)) {
        if let Some(text) = heading(*row) {
            writeln!(out, "{text}")?;
        }
        writeln!(
            out,
            "{:<26} {:>4} {:>7.1} {:>6.1} {:>11.1}",
            ROW_NAMES[*row], s.all.frames, s.all.median, s.all.worst, s.equal_weight
        )?;
    }
    Ok(())
}

fn per_stock(out: &mut dyn Write, t: &SetTable, m: usize) -> io::Result<()> {
    let Some((_, first)) = t.rows[m].first() else {
        return Ok(());
    };
    writeln!(out, "Per stock, median of the frames' medians (worst):")?;
    write!(out, "{:<26}", "row")?;
    for (name, g) in &first.stocks {
        write!(out, " {:>22}", format!("{name} ({})", g.frames))?;
    }
    writeln!(out)?;
    for (row, s) in &t.rows[m] {
        write!(out, "{:<26}", ROW_NAMES[*row])?;
        for (_, g) in &s.stocks {
            write!(out, " {:>22}", format!("{:.1} ({:.1})", g.median, g.worst))?;
        }
        writeln!(out)?;
    }
    Ok(())
}

fn summaries(out: &mut dyn Write, tables: &[SetTable]) -> io::Result<()> {
    let every: Vec<usize> = (0..ROWS).collect();
    for (m, matrix) in MATRIX_NAMES.iter().enumerate() {
        for t in tables {
            writeln!(
                out,
                "\nScores with the stock left out, {matrix}, set \"{}\"",
                set_name(t.set)
            )?;
            table(out, t, m, &every)?;
            per_stock(out, t, m)?;
            writeln!(
                out,
                "R4 and R7 fell back (roll under 3 frames; to R1 and to R5) on {} of {} frames. {LATE_NOTE}",
                t.fallbacks, t.frames
            )?;
        }
    }
    Ok(())
}

fn word(ok: bool) -> &'static str {
    if ok {
        "ok"
    } else {
        "no"
    }
}

fn losses(p: &PassMark) -> String {
    format!(
        "worst {:.1} against {:.1} {}; largest loss {:+.1} {}",
        p.worst,
        p.other_worst,
        word(p.worst_ok),
        p.largest_loss,
        word(p.loss_ok)
    )
}

fn pass_marks(out: &mut dyn Write, sets: &[SetMarks]) -> io::Result<()> {
    for set in sets {
        for (m, matrix) in MATRIX_NAMES.iter().enumerate() {
            writeln!(
                out,
                "\nPass mark, set \"{}\", {matrix} ({} frames): median <= {PASS_MEDIAN}; worst better than today's (scaled) worst; no frame more than {PASS_LOSS} worse than today's.",
                set_name(set.set),
                set.frames
            )?;
            writeln!(
                out,
                "Second, stricter comparison: the same worst and loss conditions against R5. {LATE_NOTE}"
            )?;
            for mark in &set.marks[m] {
                let Some(p) = mark.today else {
                    continue;
                };
                writeln!(
                    out,
                    "  {:<22} {}   median {:.1} {}; {}",
                    ROW_NAMES[mark.row],
                    if p.passes() { "PASS" } else { "FAIL" },
                    p.median,
                    word(p.median_ok),
                    losses(&p)
                )?;
                if let Some(q) = mark.picture {
                    writeln!(
                        out,
                        "  {:<22} {}   against R5: {}",
                        "",
                        if q.worst_ok && q.loss_ok {
                            "ok  "
                        } else {
                            "no  "
                        },
                        losses(&q)
                    )?;
                }
            }
        }
    }
    Ok(())
}

fn sensitivities(out: &mut dyn Write, list: &[Sensitivity]) -> io::Result<()> {
    let title = |s: &Sensitivity| {
        s.limit.map_or("no filter".to_string(), |v| {
            let frozen = if v == MAX_SPREAD { " (frozen)" } else { "" };
            format!("limit {v}{frozen}")
        })
    };
    for (m, matrix) in MATRIX_NAMES.iter().enumerate() {
        writeln!(
            out,
            "\nSensitivity to the uneven-cell limit, first set, {matrix}: frames, median, worst."
        )?;
        write!(out, "{:<26}", "row")?;
        for s in list {
            write!(out, " {:>22}", title(s))?;
        }
        writeln!(out)?;
        let Some(first) = list.first() else {
            continue;
        };
        for (i, (row, _)) in first.rows[m].iter().enumerate() {
            write!(out, "{:<26}", ROW_NAMES[*row])?;
            for s in list {
                let Group {
                    frames,
                    median,
                    worst,
                } = s.rows[m][i].1;
                write!(out, " {frames:>8} {median:>6.1} {worst:>6.1}")?;
            }
            writeln!(out)?;
        }
    }
    Ok(())
}

fn exposure(out: &mut dyn Write, results: &[FrameResult]) -> io::Result<()> {
    let tables = set_tables(results, |r, m, row| {
        r.exposed[m][row].unwrap_or(r.median[m][row])
    });
    let rows: Vec<usize> = (0..ROWS).filter(|&row| row != BEST).collect();
    for (m, matrix) in MATRIX_NAMES.iter().enumerate() {
        for t in &tables {
            writeln!(
                out,
                "\nSECONDARY (never the pass mark): one common exposure fitted per frame, {matrix}, set \"{}\"",
                set_name(t.set)
            )?;
            table(out, t, m, &rows)?;
        }
    }
    Ok(())
}

fn scores(out: &mut dyn Write, results: &[FrameResult]) -> io::Result<()> {
    for (m, matrix) in MATRIX_NAMES.iter().enumerate() {
        writeln!(out, "\nPer frame, median CIEDE2000, {matrix}. {LATE_NOTE}")?;
        write!(out, "{:<34}", "frame")?;
        for name in SHORT_NAMES {
            write!(out, " {name:>7}")?;
        }
        writeln!(out)?;
        for r in results {
            write!(out, "{:<34}", r.name)?;
            for value in r.median[m] {
                write!(out, " {value:>7.1}")?;
            }
            writeln!(out)?;
        }
    }
    Ok(())
}

fn film_base(r: &FilmBaseRule) -> String {
    format!(
        "offset {:.3} {:.3} {:.3}, R:G {:.3}, B:G {:.3}, percentile {}, gain {:.3}",
        r.offset[0],
        r.offset[1],
        r.offset[2],
        r.ratio[0],
        r.ratio[1],
        LEVEL_PERCENTILES[r.percentile],
        r.gain
    )
}

fn constants(out: &mut dyn Write, folds: &[Fold]) -> io::Result<()> {
    writeln!(
        out,
        "\nConstants learned with each stock left out (shift and scale are shares of a channel's range; offsets are densities above the base)."
    )?;
    writeln!(
        out,
        "R6's R:G and B:G are the training stocks' fitted Nikon proportions (median with every stock weighing the same); only its weight is searched, and at 0.0 R6 is R5. The informative \"R6 searched constants\" searches the two constants too. R7 uses R5's shift and scale."
    )?;
    for fold in folds {
        writeln!(
            out,
            "Held out {} (learned from {} frames):",
            fold.stock,
            fold.training.len()
        )?;
        for (m, l) in fold.learned.iter().enumerate() {
            writeln!(out, "  {}:", MATRIX_NAMES[m])?;
            let (t, p, q) = (l.today_scale, l.picture_scale, l.proportions);
            writeln!(
                out,
                "    today's shift {:+.3} scale {:.3}; R5 shift {:+.3} scale {:.3}; R6 weight {:.1} towards R:G {:.3}, B:G {:.3}",
                t.shift, t.scale, p.shift, p.scale, q.weight, q.ratio[0], q.ratio[1]
            )?;
            let s = l.searched_proportions;
            writeln!(
                out,
                "    R6 searched constants: weight {:.1} towards R:G {:.3}, B:G {:.3}",
                s.weight, s.ratio[0], s.ratio[1]
            )?;
            writeln!(
                out,
                "    R6 told the process {}",
                l.told_levels.map_or(
                    "no training frame of the process (R6 used)".to_string(),
                    |(s, q)| format!(
                        "shift {:+.3} scale {:.3}, weight {:.1} towards R:G {:.3}, B:G {:.3}",
                        s.shift, s.scale, q.weight, q.ratio[0], q.ratio[1]
                    )
                )
            )?;
            writeln!(out, "    R1 {}", film_base(&l.film_base))?;
            writeln!(
                out,
                "    R1 told the process {}",
                l.told_film_base.as_ref().map_or(
                    "no training frame of the process (R1 used)".to_string(),
                    film_base
                )
            )?;
            writeln!(
                out,
                "    R2 strength {}, bound {}; R3 weight of today {:.2}; unscaled R3 weight of today {:.2}, of the picture {:.2}",
                l.neutral.strength,
                l.neutral.bound,
                l.blend,
                l.blend_unscaled,
                l.picture_blend_unscaled
            )?;
            let knots: Vec<String> = fold.models[m]
                .knots
                .iter()
                .map(|g| format!("{g:.3}"))
                .collect();
            writeln!(out, "    curve (encoded) {}", knots.join(" "))?;
            let rows: Vec<String> = fold.models[m]
                .matrix
                .iter()
                .map(|r| format!("[{:.3} {:.3} {:.3}]", r[0], r[1], r[2]))
                .collect();
            writeln!(out, "    matrix {}", rows.join(" "))?;
        }
    }
    Ok(())
}

/// Writes the whole report.
pub fn report(out: &mut dyn Write, r: &Report) -> io::Result<()> {
    writeln!(
        out,
        "Colour difference is CIEDE2000 (CIELAB D50) over grid cells; a frame's number is its median cell."
    )?;
    frames(out, &r.frames, &r.excluded)?;
    summaries(out, &r.tables)?;
    pass_marks(out, &r.pass_marks)?;
    sensitivities(out, &r.sensitivity)?;
    exposure(out, &r.results)?;
    scores(out, &r.results)?;
    constants(out, &r.folds)?;
    nikon::print(out, &r.nikon)
}
