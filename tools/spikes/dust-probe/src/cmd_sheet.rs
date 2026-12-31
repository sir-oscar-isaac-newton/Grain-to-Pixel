//! `pick` and `sheet`: places for the owner's blind comparison, and their crops.
//!
//! `pick` lists places of one scan by rules on the original picture and its infrared plane only.
//! `sheet` takes a fixed number of each kind, the scoring scans first, and writes the crops. The
//! one exception to "the original only" is `differ`: the window where the cleaners are furthest
//! apart, by size of the difference, with no view on which of them is right.

use std::fs;
use std::path::Path;

use rayon::prelude::*;

use crate::cleaners::run;
use crate::convert::Rgb8;
use crate::lab::{delta_e, lab};
use crate::manifest::Entry;
use crate::output::{field, number, read_csvs, text, write_csv, write_png, Row};
use crate::prepare::Prepared;
use crate::regions::dilate;
use crate::spots::{Spot, CONTRAST, OFF_HOLDER};
use crate::Result;

/// Side of a crop in scan pixels, and how far it is enlarged.
const SIZE: usize = 300;
const ZOOM: usize = 2;

/// A window counts as free of dust with no more IR dust pixels than this (0.03 % of it): on the
/// dusty scans there is hardly a window with none.
const ALMOST_CLEAN: usize = 30;
/// Least energy at 4 px for a window to show fine detail, and most for it to be flat.
const DETAILED: f64 = 10.0;
const FLAT: f64 = 1.0;

const PICK_HEADER: &str = "scan,role,kind,rank,x,y,weight,note";

struct Place {
    kind: &'static str,
    x: usize,
    y: usize,
    /// Orders places of one kind across scans: larger first.
    weight: f64,
    note: String,
}

fn place(kind: &'static str, x: usize, y: usize, weight: f64, note: String) -> Place {
    Place {
        kind,
        x,
        y,
        weight,
        note,
    }
}

/// Windows of `SIZE` inside the crop, half overlapping, as their left top corners in scan pixels.
fn windows(p: &Prepared) -> Vec<(usize, usize)> {
    let r = p.conversion.rect;
    let mut out = Vec::new();
    for top in (r.top + SIZE / 2..(r.top + r.height).saturating_sub(SIZE * 3 / 2)).step_by(SIZE / 2)
    {
        for left in
            (r.left + SIZE / 2..(r.left + r.width).saturating_sub(SIZE * 3 / 2)).step_by(SIZE / 2)
        {
            out.push((left, top));
        }
    }
    out
}

fn specks(p: &Prepared, spots: &[Spot], out: &mut Vec<Place>) {
    let mut small: Vec<&Spot> = spots
        .iter()
        .filter(|s| s.flat() && s.contrast > CONTRAST && s.pixels.len() <= 300 && s.length <= 40)
        .collect();
    small.sort_by(|a, b| a.contrast.total_cmp(&b.contrast));
    // Clearly to be seen but not the showiest first: the median speck is too faint for an eye.
    for share in [0.9, 0.97, 0.75, 0.95, 0.85] {
        if let Some(s) = small.get((small.len() as f64 * share) as usize) {
            out.push(place(
                "speck",
                s.x,
                s.y,
                0.0,
                format!(
                    "{} px, L* {:+.1}, IR depth {:.2}, quantile {share} by contrast of {}",
                    s.pixels.len(),
                    s.contrast,
                    s.depth,
                    small.len()
                ),
            ));
        }
    }
    // The window that holds the most of them.
    let densest = windows(p)
        .into_iter()
        .map(|(left, top)| {
            let n = small
                .iter()
                .filter(|s| (left..left + SIZE).contains(&s.x) && (top..top + SIZE).contains(&s.y))
                .count();
            (n, left, top)
        })
        .max_by_key(|w| w.0);
    if let Some((n, left, top)) = densest.filter(|d| d.0 >= 3) {
        out.push(place(
            "group",
            left + SIZE / 2,
            top + SIZE / 2,
            n as f64,
            format!("{n} visible specks in the window"),
        ));
    }
}

fn hairs(spots: &[Spot], out: &mut Vec<Place>) {
    let mut long: Vec<&Spot> = spots
        .iter()
        .filter(|s| s.length >= 80 && s.fill < 0.25 && s.contrast > CONTRAST)
        .collect();
    long.sort_by_key(|s| std::cmp::Reverse(s.length));
    for s in long.iter().take(3) {
        out.push(place(
            "hair",
            s.x,
            s.y,
            s.length as f64,
            format!(
                "{} px long, {} px, L* {:+.1}",
                s.length,
                s.pixels.len(),
                s.contrast
            ),
        ));
    }
}

/// Windows with next to no dust and no holder, ranked by their detail at 4 pixels (coarser than grain).
fn clean_windows(p: &Prepared, out: &mut Vec<Place>) {
    let (w, r) = (p.scan.width, p.conversion.rect);
    let near_holder = dilate(&p.regions.holder, w, OFF_HOLDER);
    let figures: Vec<(f64, f64, usize, usize)> = windows(p)
        .into_par_iter()
        .filter_map(|(left, top)| {
            let (mut dust, mut holder) = (0, false);
            for y in top..top + SIZE {
                for x in left..left + SIZE {
                    dust += usize::from(p.regions.dust[y * w + x]);
                    holder |= near_holder[y * w + x];
                }
            }
            if holder || dust > ALMOST_CLEAN {
                return None;
            }
            let n = SIZE / 4;
            let cells: Vec<f64> = (0..n * n)
                .map(|c| {
                    let mut sum = 0.0;
                    for y in 0..4 {
                        for x in 0..4 {
                            let q = (top - r.top + c / n * 4 + y) * r.width + left - r.left
                                + c % n * 4
                                + x;
                            sum += f64::from(lab(&p.picture.data[q * 3..])[0]);
                        }
                    }
                    sum / 16.0
                })
                .collect();
            let level = cells.iter().sum::<f64>() / cells.len() as f64;
            let mut energy = 0.0;
            for y in 1..n - 1 {
                for x in 1..n - 1 {
                    let mean: f64 = (0..9)
                        .map(|k| cells[(y + k / 3 - 1) * n + x + k % 3 - 1])
                        .sum::<f64>()
                        / 9.0;
                    energy += (cells[y * n + x] - mean).powi(2);
                }
            }
            Some((
                energy / ((n - 2) * (n - 2)) as f64,
                level,
                left + SIZE / 2,
                top + SIZE / 2,
            ))
        })
        .collect();
    let detail = figures
        .iter()
        .filter(|f| f.0 >= DETAILED)
        .max_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(&(e, l, x, y)) = detail {
        out.push(place(
            "detail",
            x,
            y,
            e,
            format!("at most {ALMOST_CLEAN} IR dust px; detail energy {e:.1}, mean L* {l:.0}"),
        ));
    }
    let flat = figures
        .iter()
        .filter(|f| f.1 >= 60.0 && f.0 <= FLAT)
        .min_by(|a, b| a.0.total_cmp(&b.0));
    if let Some(&(e, l, x, y)) = flat {
        out.push(place(
            "flat",
            x,
            y,
            -e,
            format!("at most {ALMOST_CLEAN} IR dust px; detail energy {e:.2}, mean L* {l:.0}"),
        ));
    }
}

/// The holder's inner edge from each side, a third and two thirds of the way along.
fn holder_edges(p: &Prepared, out: &mut Vec<Place>) {
    let (w, h) = (p.scan.width, p.scan.height);
    let holder = &p.regions.holder;
    // The side strips of the holder run along the film.
    let tall = h > w;
    let (across, along) = if tall { (w, h) } else { (h, w) };
    for (side, third) in [("first", 1), ("second", 2)] {
        let line = along * third / 3;
        let index = |i: usize| {
            let j = if side == "first" { i } else { across - 1 - i };
            if tall {
                line * w + j
            } else {
                j * w + line
            }
        };
        let run = (0..across / 2).take_while(|&i| holder[index(i)]).count();
        if run > 0 {
            let at = index(run);
            out.push(place(
                "holder",
                at % w,
                at / w,
                0.0,
                format!("inner holder edge, {side} side, {third}/3 along"),
            ));
        }
    }
}

/// The window where any two of the three cleaners differ most on average.
fn differ(p: &Prepared, chosen: (f32, u32), out: &mut Vec<Place>) -> Result<()> {
    let cleaned = p
        .cleaners(chosen)
        .iter()
        .map(|&(name, c)| Ok((name, p.conversion.picture(run(c, &p.scan)?.rgb)?)))
        .collect::<Result<Vec<(&str, Rgb8)>>>()?;
    let (w, r) = (p.scan.width, p.conversion.rect);
    let near_holder = dilate(&p.regions.holder, w, OFF_HOLDER);
    let windows = windows(p);
    let mut best: Option<(f64, usize, usize, &str, &str)> = None;
    for (a, b) in [(0, 1), (0, 2), (1, 2)] {
        let top_one = windows
            .par_iter()
            .filter(|&&(left, top)| {
                (top..top + SIZE).step_by(4).all(|y| {
                    (left..left + SIZE)
                        .step_by(4)
                        .all(|x| !near_holder[y * w + x])
                })
            })
            .map(|&(left, top)| {
                let mut sum = 0.0;
                for y in (top..top + SIZE).step_by(2) {
                    for x in (left..left + SIZE).step_by(2) {
                        let q = ((y - r.top) * r.width + x - r.left) * 3;
                        sum += f64::from(delta_e(&cleaned[a].1.data[q..], &cleaned[b].1.data[q..]));
                    }
                }
                (
                    sum / ((SIZE / 2) * (SIZE / 2)) as f64,
                    left + SIZE / 2,
                    top + SIZE / 2,
                )
            })
            .max_by(|x, y| x.0.total_cmp(&y.0));
        if let Some((apart, x, y)) = top_one {
            if best.is_none_or(|b| apart > b.0) {
                best = Some((apart, x, y, cleaned[a].0, cleaned[b].0));
            }
        }
    }
    if let Some((apart, x, y, a, b)) = best {
        out.push(place(
            "differ",
            x,
            y,
            apart,
            format!("mean Delta E {apart:.2} between {a} and {b}"),
        ));
    }
    Ok(())
}

pub fn pick(entry: &Entry, out: &Path, chosen: (f32, u32)) -> Result<()> {
    let p = Prepared::load(entry)?;
    let spots = p.spots();
    let mut places = Vec::new();
    specks(&p, &spots, &mut places);
    hairs(&spots, &mut places);
    clean_windows(&p, &mut places);
    holder_edges(&p, &mut places);
    differ(&p, chosen, &mut places)?;
    let mut ranks = std::collections::HashMap::new();
    let rows: Vec<String> = places
        .iter()
        .map(|s| {
            let rank = ranks.entry(s.kind).or_insert(0);
            let row = format!(
                "{},{},{},{rank},{},{},{},{}",
                field(&entry.id),
                field(&entry.role),
                s.kind,
                s.x,
                s.y,
                s.weight,
                field(&s.note)
            );
            *rank += 1;
            row
        })
        .collect();
    write_csv(
        &out.join(format!("pick_{}.csv", entry.id)),
        PICK_HEADER,
        &rows,
    )
}

/// How many places of each kind, and in what order a kind's candidates are taken.
const QUOTA: [(&str, usize); 7] = [
    ("speck", 8),
    ("group", 2),
    ("hair", 4),
    ("detail", 5),
    ("flat", 2),
    ("holder", 2),
    ("differ", 1),
];

/// The candidates of one kind, best claim first: the scoring scans before the others.
fn ordered<'a>(rows: &'a [Row], kind: &str, scans: &[&str]) -> Vec<&'a Row> {
    let mut all: Vec<&Row> = rows.iter().filter(|r| text(r, "kind") == kind).collect();
    let scoring = |r: &Row| usize::from(text(r, "role") != "score");
    let position = |r: &Row| scans.iter().position(|s| *s == text(r, "scan"));
    match kind {
        // In turn from each scan.
        "speck" | "detail" => {
            all.sort_by_key(|r| (scoring(r), number(r, "rank") as usize, position(r)));
        }
        // One edge from each scan, the two sides in turn.
        "holder" => {
            all.sort_by_key(|r| {
                let n = position(r).unwrap_or(0);
                let other = (number(r, "rank") as usize + n) % 2;
                (scoring(r), other, n)
            });
        }
        // By weight: the densest, the longest, the flattest, the furthest apart.
        _ => all.sort_by(|a, b| {
            scoring(a)
                .cmp(&scoring(b))
                .then(number(b, "weight").total_cmp(&number(a, "weight")))
        }),
    }
    all
}

fn choose<'a>(rows: &'a [Row], scans: &[&str]) -> Vec<&'a Row> {
    let near = |a: &Row, b: &Row| {
        text(a, "scan") == text(b, "scan")
            && (number(a, "x") - number(b, "x")).abs() < SIZE as f64 / 2.0
            && (number(a, "y") - number(b, "y")).abs() < SIZE as f64 / 2.0
    };
    let mut chosen: Vec<&Row> = Vec::new();
    for (kind, quota) in QUOTA {
        let mut taken = 0;
        for row in ordered(rows, kind, scans) {
            if taken == quota {
                break;
            }
            if !chosen.iter().any(|c| near(c, row)) {
                chosen.push(row);
                taken += 1;
            }
        }
    }
    chosen
}

/// The square of `SIZE` around (`x`, `y`), kept inside the picture, enlarged by pixel repetition.
fn crop(picture: &Rgb8, x: usize, y: usize) -> Rgb8 {
    let (w, h) = (SIZE.min(picture.width), SIZE.min(picture.height));
    let left = x.saturating_sub(w / 2).min(picture.width - w);
    let top = y.saturating_sub(h / 2).min(picture.height - h);
    let mut data = Vec::with_capacity(w * h * 3 * ZOOM * ZOOM);
    for row in 0..h * ZOOM {
        for column in 0..w * ZOOM {
            let p = ((top + row / ZOOM) * picture.width + left + column / ZOOM) * 3;
            data.extend_from_slice(&picture.data[p..p + 3]);
        }
    }
    Rgb8 {
        width: w * ZOOM,
        height: h * ZOOM,
        data,
    }
}

/// Writes `<name>_<cleaner>.png` for every place of one scan.
fn crops(
    entry: &Entry,
    dir: &Path,
    chosen: (f32, u32),
    places: &[(String, usize, usize)],
) -> Result<()> {
    let p = Prepared::load(entry)?;
    let write = |name: &str, rgb| -> Result<()> {
        let picture = p.conversion.whole(rgb)?;
        for (base, x, y) in places {
            write_png(
                &dir.join(format!("{base}_{name}.png")),
                &crop(&picture, *x, *y),
            )?;
        }
        Ok(())
    };
    write("original", p.scan.rgb_f32()?)?;
    for (name, cleaner) in p.cleaners(chosen) {
        write(name, run(cleaner, &p.scan)?.rgb)?;
    }
    Ok(())
}

/// With places given, their crops for each of `entries`. Without, the list of candidates is made
/// from `pick`'s files, written to `sheet-spots.csv`, and all of it cropped.
pub fn sheet(
    entries: &[Entry],
    out: &Path,
    chosen: (f32, u32),
    at: &[(usize, usize)],
) -> Result<()> {
    let dir = out.join("sheet");
    fs::create_dir_all(&dir)?;
    if !at.is_empty() {
        for entry in entries {
            let places: Vec<(String, usize, usize)> = at
                .iter()
                .map(|&(x, y)| (format!("at_{}_{x}_{y}", entry.id), x, y))
                .collect();
            crops(entry, &dir, chosen, &places)?;
        }
        return Ok(());
    }
    let rows = read_csvs(out, "pick_")?;
    let scans: Vec<&str> = entries.iter().map(|e| e.id.as_str()).collect();
    let listed = choose(&rows, &scans);
    let name = |n: usize, r: &Row| format!("{:02}_{}_{}", n + 1, text(r, "kind"), text(r, "scan"));
    let lines: Vec<String> = listed
        .iter()
        .enumerate()
        .map(|(n, r)| {
            format!(
                "{},{},{},{},{},{},{}",
                name(n, r),
                text(r, "kind"),
                text(r, "scan"),
                text(r, "role"),
                text(r, "x"),
                text(r, "y"),
                text(r, "note")
            )
        })
        .collect();
    write_csv(
        &out.join("sheet-spots.csv"),
        "name,kind,scan,role,x,y,note",
        &lines,
    )?;
    for entry in entries {
        let places: Vec<(String, usize, usize)> = listed
            .iter()
            .enumerate()
            .filter(|(_, r)| text(r, "scan") == entry.id)
            .map(|(n, r)| (name(n, r), number(r, "x") as usize, number(r, "y") as usize))
            .collect();
        if !places.is_empty() {
            crops(entry, &dir, chosen, &places)?;
            eprintln!("{}: {} places cropped", entry.id, places.len());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crop_is_enlarged_by_repeating_pixels() {
        let picture = Rgb8 {
            width: 400,
            height: 400,
            data: (0..400 * 400 * 3).map(|i| (i % 251) as u8).collect(),
        };
        let c = crop(&picture, 200, 200);
        assert_eq!((c.width, c.height), (600, 600));
        assert_eq!(c.data[..3], c.data[3..6]);
        assert_eq!(c.data[..1800], c.data[1800..3600]);
        assert_eq!(c.data[..3], picture.data[(50 * 400 + 50) * 3..][..3]);
    }
}
