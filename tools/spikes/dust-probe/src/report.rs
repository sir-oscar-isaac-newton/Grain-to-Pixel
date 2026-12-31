//! `report`: adds up the CSV files of the other commands into `summary.md`, and chooses our setting
//! from the tuning half.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

use crate::output::{number, read_csvs, text, Row};
use crate::spots::{tally, Tally};
use crate::Result;

/// The largest damage, % of untouched pixels, a setting may do to be chosen, and two looser limits
/// listed beside it.
pub const DAMAGE_LIMITS: [f64; 3] = [0.25, 0.5, 1.0];
/// A scan counts towards a mean over scans with at least this many spots.
const LEAST_SPOTS: usize = 20;

const CLEANERS: [&str; 7] = [
    "ours-default",
    "ours-chosen",
    "ours-0.4/1",
    "ours-0.3/1",
    "ours-0.2/1",
    "nkscan",
    "nkscan-unturned",
];
const HALVES: [&str; 4] = ["score", "tune", "extra", "all"];

fn in_half(row: &Row, half: &str) -> bool {
    half == "all" || text(row, "role") == half
}

fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        part / whole
    } else {
        0.0
    }
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let v: Vec<f64> = values.collect();
    share(v.iter().sum(), v.len() as f64)
}

/// The value at `q` (0 to 1) of `v`.
fn quantile(v: &mut [f64], q: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * q).round() as usize]
}

fn table(out: &mut String, header: &[&str], rows: &[Vec<String>]) {
    let _ = writeln!(out, "| {} |", header.join(" | "));
    let _ = writeln!(out, "|{}", "---|".repeat(header.len()));
    for row in rows {
        let _ = writeln!(out, "| {} |", row.join(" | "));
    }
    out.push('\n');
}

fn pct(v: f64) -> String {
    format!("{:.1}", 100.0 * v)
}

/// Spots pooled, and the mean of the figures of the scans that have enough of them.
#[derive(Debug, Clone, Copy, Default)]
struct Both {
    pooled: Tally,
    mean: Tally,
    scans: usize,
}

fn both<'a>(rows: impl Iterator<Item = &'a Row>, lighter: bool) -> Both {
    let mut by_scan: BTreeMap<&str, Vec<(f64, f64)>> = BTreeMap::new();
    for r in rows {
        by_scan
            .entry(text(r, "scan"))
            .or_default()
            .push((number(r, "before"), number(r, "after")));
    }
    let all: Vec<(f64, f64)> = by_scan.values().flatten().copied().collect();
    let counted: Vec<Tally> = by_scan
        .values()
        .map(|s| tally(s, lighter))
        .filter(|t| t.spots >= LEAST_SPOTS)
        .collect();
    Both {
        pooled: tally(&all, lighter),
        mean: Tally {
            spots: counted.iter().map(|t| t.spots).sum(),
            left: mean(counted.iter().map(|t| t.left)),
            over: mean(counted.iter().map(|t| t.over)),
            median: mean(counted.iter().map(|t| t.median)),
        },
        scans: counted.len(),
    }
}

/// Spot rows of one cleaner in one half.
fn of<'a>(rows: &'a [Row], half: &'a str, cleaner: &'a str) -> impl Iterator<Item = &'a Row> {
    rows.iter()
        .filter(move |r| in_half(r, half) && text(r, "cleaner") == cleaner)
}

fn present<'a>(rows: &[Row], names: &[&'a str]) -> Vec<&'a str> {
    let found: BTreeSet<&str> = rows.iter().map(|r| text(r, "cleaner")).collect();
    names
        .iter()
        .copied()
        .filter(|n| found.contains(n))
        .collect()
}

type Class = (&'static str, f64, f64);

const SIZES: [Class; 5] = [
    ("4-9 px", 0.0, 10.0),
    ("10-29", 10.0, 30.0),
    ("30-99", 30.0, 100.0),
    ("100-999", 100.0, 1000.0),
    ("1000+", 1000.0, f64::MAX),
];
const DEPTHS: [Class; 4] = [
    ("0.15-0.3", 0.0, 0.3),
    ("0.3-0.5", 0.3, 0.5),
    ("0.5-0.7", 0.5, 0.7),
    ("0.7+", 0.7, f64::MAX),
];

fn real_dust(dir: &Path, out: &mut String) -> Result<()> {
    let rows = read_csvs(dir, "real_spots_")?;
    if rows.is_empty() {
        return Ok(());
    }
    let cleaners = present(&rows, &CLEANERS);
    out.push_str("## Real dust left\n\n");
    let counts = read_csvs(dir, "counts_")?;
    let body: Vec<Vec<String>> = counts
        .iter()
        .map(|r| {
            [
                "scan", "role", "stock", "spots", "flat", "lighter", "darker",
            ]
            .map(|k| text(r, k).to_string())
            .to_vec()
        })
        .collect();
    out.push_str("Spots per scan (all with a ring; in flat surroundings; of those, visibly lighter and darker than the ring).\n\n");
    table(
        out,
        &[
            "scan", "half", "stock", "spots", "flat", "lighter", "darker",
        ],
        &body,
    );
    for half in HALVES {
        if !rows.iter().any(|r| in_half(r, half)) {
            continue;
        }
        for (which, least) in [("All spots", 0.0), ("Spots of 10 px and up", 10.0)] {
            let _ = writeln!(
                out,
                "### {which} ({half}): % still over 3 L* off the ring, median L* left, % overshooting\n"
            );
            let body: Vec<Vec<String>> = cleaners
                .iter()
                .map(|&c| {
                    let pick = || of(&rows, half, c).filter(move |r| number(r, "pixels") >= least);
                    let light = both(pick(), true);
                    let dark = both(pick(), false);
                    vec![
                        c.to_string(),
                        light.pooled.spots.to_string(),
                        pct(light.pooled.left),
                        format!("{:.2}", light.pooled.median),
                        pct(light.pooled.over),
                        light.scans.to_string(),
                        pct(light.mean.left),
                        format!("{:.2}", light.mean.median),
                        pct(light.mean.over),
                        dark.pooled.spots.to_string(),
                        pct(dark.pooled.left),
                        pct(dark.pooled.over),
                    ]
                })
                .collect();
            table(
                out,
                &[
                    "cleaner",
                    "spots",
                    "pooled left %",
                    "median",
                    "over %",
                    "scans",
                    "mean left %",
                    "median",
                    "over %",
                    "darker spots",
                    "left %",
                    "over %",
                ],
                &body,
            );
        }
        for (title, key, classes) in [
            ("size", "pixels", &SIZES[..]),
            ("infrared depth", "depth", &DEPTHS[..]),
        ] {
            let _ = writeln!(
                out,
                "### By {title} ({half}): pooled left % / mean-of-scans left % (scans) / median L* / overshoot %\n"
            );
            let mut header = vec![title, "spots"];
            header.extend(&cleaners);
            let body: Vec<Vec<String>> = classes
                .iter()
                .map(|&(name, low, high)| {
                    let pick = |c| {
                        of(&rows, half, c)
                            .filter(move |r| number(r, key) >= low && number(r, key) < high)
                    };
                    let mut line = vec![
                        name.to_string(),
                        both(pick(cleaners[0]), true).pooled.spots.to_string(),
                    ];
                    line.extend(cleaners.iter().map(|&c| {
                        let b = both(pick(c), true);
                        let m = if b.scans > 0 {
                            format!("{} ({})", pct(b.mean.left), b.scans)
                        } else {
                            "-".into()
                        };
                        format!(
                            "{} / {m} / {:.1} / {}",
                            pct(b.pooled.left),
                            b.pooled.median,
                            pct(b.pooled.over)
                        )
                    }));
                    line
                })
                .collect();
            table(out, &header, &body);
        }
    }
    let scans: BTreeSet<(&str, &str)> = rows
        .iter()
        .map(|r| (text(r, "role"), text(r, "scan")))
        .collect();
    for (title, figure) in [
        ("% left", 0usize),
        ("median L* left", 1),
        ("% overshooting", 2),
    ] {
        let _ = writeln!(out, "### By scan: {title}\n");
        let mut header = vec!["half", "scan", "spots"];
        header.extend(&cleaners);
        let body: Vec<Vec<String>> = scans
            .iter()
            .map(|&(role, scan)| {
                let pick = |c| {
                    both(
                        of(&rows, "all", c).filter(move |r| text(r, "scan") == scan),
                        true,
                    )
                };
                let mut line = vec![
                    role.to_string(),
                    scan.to_string(),
                    pick(cleaners[0]).pooled.spots.to_string(),
                ];
                line.extend(cleaners.iter().map(|&c| {
                    let t = pick(c).pooled;
                    match figure {
                        0 => pct(t.left),
                        1 => format!("{:.2}", t.median),
                        _ => pct(t.over),
                    }
                }));
                line
            })
            .collect();
        table(out, &header, &body);
    }
    Ok(())
}

/// % of untouched pixels changed by over 2, the mean over the scans of `rows`.
fn damage_of<'a>(rows: impl Iterator<Item = &'a Row>) -> f64 {
    100.0 * mean(rows.map(|r| share(number(r, "over2"), number(r, "pixels"))))
}

struct Setting {
    threshold: f64,
    grow: u32,
    damage: f64,
    dust: Both,
}

impl Setting {
    fn line(&self) -> String {
        format!(
            "threshold {} grow {}: {} % left (mean of scans), {} % pooled, damage {:.3} %",
            self.threshold,
            self.grow,
            pct(self.dust.mean.left),
            pct(self.dust.pooled.left),
            self.damage
        )
    }
}

/// The least dust left among the settings within `limit` of damage; ties go to less damage.
fn best(grid: &[Setting], limit: f64) -> Option<&Setting> {
    grid.iter().filter(|s| s.damage <= limit).min_by(|a, b| {
        a.dust
            .mean
            .left
            .total_cmp(&b.dust.mean.left)
            .then(a.damage.total_cmp(&b.damage))
    })
}

fn tune(dir: &Path, out: &mut String) -> Result<()> {
    let spots = read_csvs(dir, "tune_spots_")?;
    let damage = read_csvs(dir, "tune_damage_")?;
    let names: BTreeSet<&str> = damage.iter().map(|r| text(r, "cleaner")).collect();
    let mut grid: Vec<Setting> = names
        .iter()
        .filter_map(|&name| {
            let (t, g) = name.split_once('/')?;
            Some(Setting {
                threshold: t.parse().ok()?,
                grow: g.parse().ok()?,
                damage: damage_of(of(&damage, "tune", name)),
                dust: both(of(&spots, "tune", name), true),
            })
        })
        .collect();
    if grid.is_empty() {
        return Ok(());
    }
    grid.sort_by(|a, b| {
        a.threshold
            .total_cmp(&b.threshold)
            .then(a.grow.cmp(&b.grow))
    });
    out.push_str("## Tuning our cleaner (tuning half, real dust)\n\n");
    let _ = writeln!(
        out,
        "Rule, fixed before the scoring scans are looked at: among the settings whose damage (% of \
         untouched pixels changed by over Delta E 2 on the undusted original, mean over the tuning \
         scans) is at most {} %, the one that leaves the smallest share of the visible dust (mean \
         over the tuning scans with {LEAST_SPOTS} or more spots); ties go to less damage.\n",
        DAMAGE_LIMITS[0]
    );
    type Figure = fn(&Setting) -> String;
    let figures: [(&str, Figure); 5] = [
        ("% of real dust left, mean of scans", |s| {
            pct(s.dust.mean.left)
        }),
        ("% of real dust left, pooled", |s| pct(s.dust.pooled.left)),
        ("median L* left, mean of scans", |s| {
            format!("{:.2}", s.dust.mean.median)
        }),
        ("% overshooting, mean of scans", |s| pct(s.dust.mean.over)),
        ("damage: % of untouched pixels over Delta E 2", |s| {
            format!("{:.3}", s.damage)
        }),
    ];
    let grows: BTreeSet<u32> = grid.iter().map(|s| s.grow).collect();
    for (name, figure) in figures {
        let _ = writeln!(out, "### {name} (rows threshold, columns grow)\n");
        let mut header = vec!["threshold".to_string()];
        header.extend(grows.iter().map(u32::to_string));
        let header: Vec<&str> = header.iter().map(String::as_str).collect();
        let body: Vec<Vec<String>> = grid
            .chunks(grows.len())
            .map(|line| {
                let mut row = vec![line[0].threshold.to_string()];
                row.extend(line.iter().map(figure));
                row
            })
            .collect();
        table(out, &header, &body);
    }
    for limit in DAMAGE_LIMITS {
        let found = best(&grid, limit).map_or_else(|| "none".into(), Setting::line);
        let _ = writeln!(out, "- damage at most {limit} %: {found}");
    }
    out.push('\n');
    if let Some(s) = best(&grid, DAMAGE_LIMITS[0]) {
        fs::write(
            dir.join("chosen.json"),
            format!("{{\"threshold\":{},\"grow\":{}}}\n", s.threshold, s.grow),
        )?;
    }
    Ok(())
}

fn damage(dir: &Path, out: &mut String) -> Result<()> {
    let rows = read_csvs(dir, "real_damage_")?;
    if rows.is_empty() {
        return Ok(());
    }
    out.push_str("## Damage: untouched pixels of the undusted original (mean over scans)\n\n");
    for half in HALVES {
        let cleaners = present(&rows, &CLEANERS);
        if !rows.iter().any(|r| in_half(r, half)) {
            continue;
        }
        let _ = writeln!(out, "### {half}\n");
        let body: Vec<Vec<String>> = cleaners
            .iter()
            .map(|&c| {
                let part = |key: &str| {
                    100.0
                        * mean(
                            of(&rows, half, c).map(|r| share(number(r, key), number(r, "pixels"))),
                        )
                };
                vec![
                    c.to_string(),
                    format!("{:.3}", part("changed")),
                    format!("{:.3}", part("over2")),
                    format!("{:.3}", part("over5")),
                    format!("{:.4}", part("sum") / 100.0),
                ]
            })
            .collect();
        table(
            out,
            &["cleaner", "% changed", "% over 2", "% over 5", "mean dE"],
            &body,
        );
    }
    let status = read_csvs(dir, "status_")?;
    let body: Vec<Vec<String>> = status
        .iter()
        .filter(|r| text(r, "status") != "done")
        .map(|r| {
            ["scan", "cleaner", "status"]
                .map(|k| text(r, k).to_string())
                .to_vec()
        })
        .collect();
    out.push_str("### Statuses other than done\n\n");
    table(out, &["scan", "cleaner", "status"], &body);
    Ok(())
}

fn outside(dir: &Path, out: &mut String) -> Result<()> {
    let rows = read_csvs(dir, "outside_")?;
    if rows.is_empty() {
        return Ok(());
    }
    out.push_str("## What changes outside dust\n\n");
    out.push_str(
        "Untouched pixels only. Texture: energy of lightness less its 3 by 3 mean, after / before, \
         at 1 px (grain and the finest detail) and on 4 px cells (detail coarser than grain). \
         Change RMS: the L* change averaged over blocks of 1, 5 and 16 px (and at 16 less the scan's mean shift); change that is only grain falls about as 1 / side. Edges: the mean profile \
         over sharp picture edges, its steepest step after / before and its 10-90 % width.\n\n",
    );
    for half in HALVES {
        if !rows.iter().any(|r| in_half(r, half)) {
            continue;
        }
        let _ = writeln!(out, "### {half}\n");
        let body: Vec<Vec<String>> = ["ours-default", "ours-chosen", "nkscan"]
            .iter()
            .map(|&c| {
                let pick = || of(&rows, half, c);
                let sum = |key: &str| pick().map(|r| number(r, key)).sum::<f64>();
                let ratio = |key: &str| {
                    format!(
                        "{:.3}",
                        mean(pick().map(|r| share(
                            number(r, &format!("{key}1")),
                            number(r, &format!("{key}0"))
                        )))
                    )
                };
                let shift = |key: &str| format!("{:+.3}", share(sum(key), sum("pixels")));
                let rms = |side: &str| {
                    format!(
                        "{:.3}",
                        share(sum(&format!("change{side}")), sum(&format!("n{side}"))).sqrt()
                    )
                };
                vec![
                    c.to_string(),
                    pct(share(sum("raw_moved"), sum("pixels"))),
                    ratio("fine_flat"),
                    ratio("fine_detail"),
                    ratio("coarse_flat"),
                    ratio("coarse_detail"),
                    shift("shift_l"),
                    shift("shift_a"),
                    shift("shift_b"),
                    rms("1"),
                    rms("5"),
                    rms("16"),
                    format!(
                        "{:.3}",
                        mean(pick().map(|r| {
                            let square = share(number(r, "change16"), number(r, "n16"));
                            let shift = share(number(r, "shift_l"), number(r, "pixels"));
                            (square - shift * shift).max(0.0).sqrt()
                        }))
                    ),
                    format!("{:.0}", sum("edges")),
                    ratio("slope"),
                    format!(
                        "{:.2} -> {:.2}",
                        mean(pick().map(|r| number(r, "width0"))),
                        mean(pick().map(|r| number(r, "width1")))
                    ),
                    pct(share(sum("holder_changed"), sum("holder"))),
                ]
            })
            .collect();
        table(
            out,
            &[
                "cleaner",
                "% raw moved >2%",
                "1px flat",
                "1px detail",
                "4px flat",
                "4px detail",
                "shift L*",
                "a*",
                "b*",
                "RMS 1",
                "RMS 5",
                "RMS 16",
                "RMS 16 less shift",
                "edges",
                "edge slope",
                "edge width px",
                "% holder rewritten",
            ],
            &body,
        );
    }
    Ok(())
}

fn shapes(dir: &Path, out: &mut String) -> Result<()> {
    let rows = read_csvs(dir, "describe_")?;
    if rows.is_empty() {
        return Ok(());
    }
    out.push_str("## Real and artificial dust in the raw planes\n\n");
    out.push_str(
        "Median (quartiles) over the spots in flat surroundings found by the same infrared rule; \
         the artificial ones at the spread of ratios. Area and edge width only where the visible \
         core depth is 0.25 or more.\n\n",
    );
    for half in ["tune", "score"] {
        if !rows.iter().any(|r| in_half(r, half)) {
            continue;
        }
        let _ = writeln!(out, "### {half}\n");
        let values = |source: &str, key: &str| -> Vec<f64> {
            rows.iter()
                .filter(|r| in_half(r, half) && text(r, "source") == source)
                .filter_map(|r| text(r, key).parse().ok())
                .collect()
        };
        let cell = |mut v: Vec<f64>| {
            format!(
                "{:.2} ({:.2} to {:.2}), n {}",
                quantile(&mut v, 0.5),
                quantile(&mut v, 0.25),
                quantile(&mut v, 0.75),
                v.len()
            )
        };
        let body: Vec<Vec<String>> = [
            ("spot pixels", "pixels"),
            ("infrared core depth", "ir"),
            ("visible core depth", "visible"),
            ("infrared / visible density", "ratio"),
            ("area ratio infrared / visible", "area"),
            ("edge width visible, px", "width_visible"),
            ("edge width infrared, px", "width_ir"),
            ("infrared - visible centre along film, px", "offset"),
        ]
        .iter()
        .map(|&(name, key)| {
            vec![
                name.to_string(),
                cell(values("real", key)),
                cell(values("artificial", key)),
            ]
        })
        .collect();
        table(out, &["quantity", "real", "artificial"], &body);
        let size = |source: &str| {
            let mut v: Vec<f64> = values(source, "offset").iter().map(|v| v.abs()).collect();
            quantile(&mut v, 0.5)
        };
        let _ = writeln!(
            out,
            "Median |centre difference|: real {:.2} px, artificial {:.2} px.\n",
            size("real"),
            size("artificial")
        );
    }
    Ok(())
}

fn artificial(dir: &Path, out: &mut String) -> Result<()> {
    let left = read_csvs(dir, "synth_left_")?;
    let spots = read_csvs(dir, "synth_spots_")?;
    if left.is_empty() {
        return Ok(());
    }
    out.push_str("## Artificial dust: sensitivity to the infrared / visible density ratio\n\n");
    for half in HALVES {
        if !left.iter().any(|r| in_half(r, half)) {
            continue;
        }
        for group in ["dust", "emulsion"] {
            let title = if group == "dust" {
                "dust (specks, hairs, base scratches)"
            } else {
                "emulsion scratch, apart: a guess, nothing measured it"
            };
            let _ = writeln!(out, "### {half}, {title}\n");
            let mut body = Vec::new();
            for ratio in ["spread", "0.9", "1.0", "1.3", "1.6"] {
                if group == "emulsion" && ratio != "spread" {
                    continue;
                }
                for cleaner in ["none", "ours-default", "ours-chosen", "nkscan"] {
                    let pick = || {
                        left.iter().filter(move |r| {
                            in_half(r, half)
                                && text(r, "ratio") == ratio
                                && text(r, "cleaner") == cleaner
                                && text(r, "group") == group
                        })
                    };
                    let sum = |key: &str| pick().map(|r| number(r, key)).sum::<f64>();
                    let n = sum("pixels");
                    let mut line = vec![
                        ratio.to_string(),
                        cleaner.to_string(),
                        format!("{n:.0}"),
                        format!(
                            "{:.2} -> {:.2}",
                            share(sum("before"), n),
                            share(sum("after"), n)
                        ),
                        pct(share(sum("over2_after"), n)),
                        pct(share(sum("over5_after"), n)),
                        format!("{:.2}", share(sum("after_own"), n)),
                        pct(share(sum("over5_own"), n)),
                    ];
                    if group == "dust" && cleaner != "none" {
                        let b = both(
                            of(&spots, half, cleaner).filter(|r| text(r, "ratio") == ratio),
                            true,
                        );
                        line.extend([
                            b.pooled.spots.to_string(),
                            pct(b.pooled.left),
                            pct(b.mean.left),
                            format!("{:.2}", b.pooled.median),
                            pct(b.pooled.over),
                        ]);
                    } else {
                        line.extend(std::iter::repeat_n("-".to_string(), 5));
                    }
                    body.push(line);
                }
            }
            table(
                out,
                &[
                    "ratio",
                    "cleaner",
                    "dusty px",
                    "dE",
                    "% over 2",
                    "% over 5",
                    "dE vs own clean",
                    "% over 5 own",
                    "spots",
                    "spots left %",
                    "mean of scans %",
                    "median L*",
                    "over %",
                ],
                &body,
            );
        }
    }
    Ok(())
}

/// A column: its title and how to read it from a row.
type Column<'a> = (&'a str, &'a dyn Fn(&Row) -> String);

/// A table of the rows of `prefix`.
fn listing(
    dir: &Path,
    out: &mut String,
    title: &str,
    prefix: &str,
    columns: &[Column],
) -> Result<()> {
    let rows = read_csvs(dir, prefix)?;
    if rows.is_empty() {
        return Ok(());
    }
    let _ = writeln!(out, "## {title}\n");
    let header: Vec<&str> = columns.iter().map(|c| c.0).collect();
    let body: Vec<Vec<String>> = rows
        .iter()
        .map(|r| columns.iter().map(|c| (c.1)(r)).collect())
        .collect();
    table(out, &header, &body);
    Ok(())
}

fn limits(dir: &Path, out: &mut String) -> Result<()> {
    let s = |key: &'static str| move |r: &Row| text(r, key).to_string();
    let of = |part: &'static str, whole: &'static str| {
        move |r: &Row| pct(share(number(r, part), number(r, whole)))
    };
    let per = |part: &'static str| {
        move |r: &Row| format!("{:.2}", share(number(r, part), number(r, "visible")))
    };
    let ms = |key: &'static str| move |r: &Row| format!("{:.0}", number(r, key));
    let mib =
        |key: &'static str| move |r: &Row| format!("{:.0}", number(r, key) / (1024.0 * 1024.0));
    listing(
        dir,
        out,
        "Time and memory, one full frame",
        "bench_",
        &[
            ("scan", &s("scan")),
            ("cleaner", &s("cleaner")),
            ("threads", &s("threads")),
            ("size", &|r: &Row| {
                format!("{}x{}", text(r, "width"), text(r, "height"))
            }),
            ("median ms", &ms("median_ms")),
            ("min", &ms("min_ms")),
            ("max", &ms("max_ms")),
            ("planes it takes, MiB", &mib("input_bytes")),
            ("peak extra, MiB", &mib("extra_peak_bytes")),
            (
                "turning the planes, ms (not in the time)",
                &ms("prepare_ms"),
            ),
            ("status", &s("status")),
        ],
    )?;
    listing(
        dir,
        out,
        "Limits (black and white, odd infrared planes)",
        "limits_",
        &[
            ("case", &s("case")),
            ("cleaner", &s("cleaner")),
            ("status", &s("status")),
            (
                "% of scan rewritten, no added dust",
                &of("changed", "scan_pixels"),
            ),
            ("% of untouched over 2", &of("over2", "untouched")),
            ("over 5", &of("over5", "untouched")),
            ("artificial dust: dE before", &per("before")),
            ("after", &per("after")),
            ("% still over 5", &of("over5_after", "visible")),
            ("after, vs own clean", &per("after_own")),
            ("% over 5", &of("over5_own", "visible")),
        ],
    )?;
    listing(
        dir,
        out,
        "Tiny images (one dark infrared pixel)",
        "tiny",
        &[
            ("width", &s("width")),
            ("height", &s("height")),
            ("cleaner", &s("cleaner")),
            ("status", &s("status")),
            ("reported", &s("reported")),
            ("pixels changed", &s("changed")),
        ],
    )
}

pub fn report(dir: &Path) -> Result<()> {
    let mut out = String::from("# dust-probe summary (R-09)\n\n");
    tune(dir, &mut out)?;
    real_dust(dir, &mut out)?;
    damage(dir, &mut out)?;
    outside(dir, &mut out)?;
    shapes(dir, &mut out)?;
    artificial(dir, &mut out)?;
    limits(dir, &mut out)?;
    fs::write(dir.join("summary.md"), out)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(scan: &str, before: f64, after: f64) -> Row {
        [
            ("scan", scan.to_string()),
            ("before", before.to_string()),
            ("after", after.to_string()),
        ]
        .map(|(k, v)| (k.to_string(), v))
        .into()
    }

    #[test]
    fn a_scan_with_few_spots_is_pooled_but_not_in_the_mean() {
        // 30 spots all removed, 5 all left.
        let rows: Vec<Row> = (0..30)
            .map(|_| row("a", 10.0, 0.0))
            .chain((0..5).map(|_| row("b", 10.0, 10.0)))
            .collect();
        let b = both(rows.iter(), true);
        assert_eq!((b.pooled.spots, b.scans, b.mean.spots), (35, 1, 30));
        assert!((b.pooled.left - 5.0 / 35.0).abs() < 1e-12 && b.mean.left == 0.0);
    }

    #[test]
    fn the_setting_chosen_is_the_one_that_leaves_least_within_the_damage_limit() {
        let setting = |threshold, damage, left| Setting {
            threshold,
            grow: 1,
            damage,
            dust: Both {
                mean: Tally {
                    left,
                    ..Tally::default()
                },
                ..Both::default()
            },
        };
        let grid = [
            setting(0.5, 0.01, 0.4),
            setting(0.3, 0.2, 0.1),
            setting(0.2, 0.9, 0.05),
        ];
        assert_eq!(best(&grid, 0.25).map(|s| s.threshold), Some(0.3));
        assert_eq!(best(&grid, 1.0).map(|s| s.threshold), Some(0.2));
        assert!(best(&grid, 0.001).is_none());
    }
}
