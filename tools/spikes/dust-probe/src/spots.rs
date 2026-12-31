//! Real dust: the spots the infrared plane alone shows, where the converted picture around them is
//! flat, and what a cleaner leaves of each.
//!
//! Spots and rings are found once, on the original scan. The level a cleaned spot is compared with
//! is the ring's in the ORIGINAL picture, so a cleaner that smooths the ring gains nothing by it.

use crate::convert::{Rect, Rgb8};
use crate::lab::lab;
use crate::regions::{dilate, Regions};

/// Pixels left free between a spot and its ring.
pub const GAP: usize = 3;
/// Width of the ring.
pub const RING: usize = 8;
/// Spots keep this far from the holder, whose soft edge reads as dust.
pub const OFF_HOLDER: usize = 60;
/// A spot this far (L*) from its ring can be seen.
pub const CONTRAST: f32 = 3.0;
/// The surroundings are flat when the mean L* of the ring's eighths differ by no more than this.
pub const FLAT_SPREAD: f32 = 4.0;
/// Fewer ring pixels than this say nothing.
const MIN_RING: usize = 50;
const SECTORS: usize = 8;

#[derive(Debug, Clone)]
pub struct Spot {
    /// Pixel indices in the converted picture.
    pub pixels: Vec<usize>,
    pub ring: Vec<usize>,
    /// The deepest infrared depth in the spot.
    pub depth: f32,
    /// Its pixel nearest its middle, in scan pixels: on a curved hair the middle itself is not
    /// on the hair.
    pub x: usize,
    pub y: usize,
    /// The longer side of its box, and the share of the box it fills.
    pub length: usize,
    pub fill: f32,
    pub spread: f32,
    /// Mean L* of the ring in the original.
    pub ring_l: f32,
    /// Spot less ring in the original, L*: positive is lighter than around it.
    pub contrast: f32,
}

impl Spot {
    pub fn flat(&self) -> bool {
        self.spread <= FLAT_SPREAD
    }

    /// Spot less the ORIGINAL ring, L*, in `picture`.
    pub fn against_ring(&self, picture: &Rgb8) -> f32 {
        mean_l(picture, &self.pixels) - self.ring_l
    }
}

fn l_at(picture: &Rgb8, p: usize) -> f32 {
    lab(&picture.data[p * 3..])[0]
}

fn mean_l(picture: &Rgb8, pixels: &[usize]) -> f32 {
    pixels.iter().map(|&p| l_at(picture, p)).sum::<f32>() / pixels.len() as f32
}

/// The 8-connected runs of `mask`.
pub fn runs(mask: &[bool], width: usize) -> Vec<Vec<usize>> {
    let height = mask.len() / width;
    let mut seen = vec![false; mask.len()];
    let mut out = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        let mut run = vec![start];
        let mut next = 0;
        while next < run.len() {
            let i = run[next];
            next += 1;
            let (x, y) = (i % width, i / width);
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let n = ny * width + nx;
                    if mask[n] && !seen[n] {
                        seen[n] = true;
                        run.push(n);
                    }
                }
            }
        }
        out.push(run);
    }
    out
}

/// Every spot inside `rect` and off the holder that has a ring, whether flat or visible or not.
/// `picture` is the converted original.
pub fn find(regions: &Regions, picture: &Rgb8, rect: Rect, scan_width: usize) -> Vec<Spot> {
    let near_holder = dilate(&regions.holder, scan_width, OFF_HOLDER);
    let near_dust = dilate(&regions.dust, scan_width, GAP);
    let inside = |x: usize, y: usize| {
        x >= rect.left && x < rect.left + rect.width && y >= rect.top && y < rect.top + rect.height
    };
    let in_picture =
        |i: usize| (i / scan_width - rect.top) * picture.width + i % scan_width - rect.left;
    let reach = GAP + RING;
    let scan_height = regions.dust.len() / scan_width;
    let mut out = Vec::new();
    for run in runs(&regions.dust, scan_width) {
        if run
            .iter()
            .any(|&i| near_holder[i] || !inside(i % scan_width, i / scan_width))
        {
            continue;
        }
        let (mut x0, mut x1, mut y0, mut y1) = (usize::MAX, 0, usize::MAX, 0);
        let (mut sx, mut sy) = (0usize, 0usize);
        for &i in &run {
            let (x, y) = (i % scan_width, i / scan_width);
            (x0, x1, y0, y1) = (x0.min(x), x1.max(x), y0.min(y), y1.max(y));
            (sx, sy) = (sx + x, sy + y);
        }
        let (bx, by) = (x0.saturating_sub(reach), y0.saturating_sub(reach));
        let bw = (x1 + reach + 1).min(scan_width) - bx;
        let bh = (y1 + reach + 1).min(scan_height) - by;
        let mut mask = vec![false; bw * bh];
        for &i in &run {
            mask[(i / scan_width - by) * bw + i % scan_width - bx] = true;
        }
        let inner = dilate(&mask, bw, GAP);
        let outer = dilate(&mask, bw, reach);
        let (cx, cy) = (sx as f32 / run.len() as f32, sy as f32 / run.len() as f32);
        let mut ring = Vec::new();
        let mut sectors = [(0.0f32, 0usize); SECTORS];
        for k in 0..bw * bh {
            let (x, y) = (bx + k % bw, by + k / bw);
            let i = y * scan_width + x;
            if !outer[k] || inner[k] || !inside(x, y) || near_dust[i] || regions.holder[i] {
                continue;
            }
            let p = in_picture(i);
            let turn = (y as f32 - cy).atan2(x as f32 - cx) / std::f32::consts::TAU + 0.5;
            let s = ((turn * SECTORS as f32) as usize).min(SECTORS - 1);
            sectors[s].0 += l_at(picture, p);
            sectors[s].1 += 1;
            ring.push(p);
        }
        if ring.len() < MIN_RING {
            continue;
        }
        let means = sectors
            .iter()
            .filter(|s| s.1 >= 6)
            .map(|s| s.0 / s.1 as f32);
        let low = means.clone().fold(f32::MAX, f32::min);
        let high = means.fold(f32::MIN, f32::max);
        let pixels: Vec<usize> = run.iter().map(|&i| in_picture(i)).collect();
        let ring_l = sectors.iter().map(|s| s.0).sum::<f32>() / ring.len() as f32;
        let (w, h) = (x1 - x0 + 1, y1 - y0 + 1);
        let from_middle = |&i: &usize| {
            let (dx, dy) = ((i % scan_width) as f32 - cx, (i / scan_width) as f32 - cy);
            dx.hypot(dy)
        };
        let middle = run
            .iter()
            .copied()
            .min_by(|a, b| from_middle(a).total_cmp(&from_middle(b)))
            .unwrap_or(run[0]);
        out.push(Spot {
            contrast: mean_l(picture, &pixels) - ring_l,
            depth: run.iter().map(|&i| regions.depth[i]).fold(0.0, f32::max),
            x: middle % scan_width,
            y: middle / scan_width,
            length: w.max(h),
            fill: run.len() as f32 / (w * h) as f32,
            spread: (high - low).max(0.0),
            ring_l,
            pixels,
            ring,
        });
    }
    out
}

pub const SPOT_HEADER: &str = "scan,role,cleaner,spot,pixels,depth,before,after";

/// A row for each visible spot in flat surroundings: its contrast in the original and in `out`,
/// both against the original ring.
pub fn rows(id: &str, role: &str, cleaner: &str, spots: &[Spot], out: &Rgb8) -> Vec<String> {
    spots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.flat() && s.contrast.abs() > CONTRAST)
        .map(|(n, s)| {
            format!(
                "{id},{role},{cleaner},{n},{},{},{},{}",
                s.pixels.len(),
                s.depth,
                s.contrast,
                s.against_ring(out)
            )
        })
        .collect()
}

/// What is left of a set of spots of one sign.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Tally {
    pub spots: usize,
    /// Shares still more than `CONTRAST` off the ring, and that far off on the other side.
    pub left: f64,
    pub over: f64,
    /// Median |spot - ring| afterwards, L*.
    pub median: f64,
}

/// `spots` are (contrast before, contrast after). `lighter` takes the spots lighter than their
/// ring (the usual dust), else the darker ones.
pub fn tally(spots: &[(f64, f64)], lighter: bool) -> Tally {
    let sign = if lighter { 1.0 } else { -1.0 };
    let after: Vec<f64> = spots
        .iter()
        .filter(|s| s.0 * sign > 0.0)
        .map(|s| s.1 * sign)
        .collect();
    let n = after.len();
    if n == 0 {
        return Tally::default();
    }
    let limit = f64::from(CONTRAST);
    let share = |f: &dyn Fn(f64) -> bool| after.iter().filter(|&&a| f(a)).count() as f64 / n as f64;
    let mut size: Vec<f64> = after.iter().map(|a| a.abs()).collect();
    size.sort_by(f64::total_cmp);
    Tally {
        spots: n,
        left: share(&|a| a.abs() > limit),
        over: share(&|a| a < -limit),
        median: (size[(n - 1) / 2] + size[n / 2]) / 2.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scan::Scan;

    const W: usize = 400;
    const H: usize = 300;

    /// Grey film with four light spots where the infrared is dark, and the same without them.
    fn pictures() -> (Regions, Rgb8, Rgb8) {
        let mut scan = Scan {
            width: W,
            height: H,
            rgb: vec![20000; W * H * 3],
            ir: vec![58000; W * H],
        };
        let clean = Rgb8 {
            width: W,
            height: H,
            data: vec![100; W * H * 3],
        };
        let mut dusty = clean.clone();
        for (cx, cy) in [(80, 80), (200, 90), (300, 200), (120, 220)] {
            for y in cy - 2..cy + 3 {
                for x in cx - 2..cx + 3 {
                    scan.ir[y * W + x] = 30000;
                    dusty.data[(y * W + x) * 3..(y * W + x) * 3 + 3].fill(170);
                }
            }
        }
        (Regions::of(&scan), dusty, clean)
    }

    fn measured(spots: &[Spot], out: &Rgb8) -> Tally {
        let pairs: Vec<(f64, f64)> = spots
            .iter()
            .map(|s| (f64::from(s.contrast), f64::from(s.against_ring(out))))
            .collect();
        tally(&pairs, true)
    }

    #[test]
    fn doing_nothing_leaves_every_spot_and_a_perfect_cleaner_none() {
        let (regions, dusty, clean) = pictures();
        let spots = find(&regions, &dusty, Rect::full(W, H), W);
        assert_eq!(spots.len(), 4);
        assert!(spots
            .iter()
            .all(|s| s.flat() && s.pixels.len() == 25 && s.contrast > 20.0 && s.depth > 0.4));
        let nothing = measured(&spots, &dusty);
        assert_eq!((nothing.spots, nothing.left, nothing.over), (4, 1.0, 0.0));
        let perfect = measured(&spots, &clean);
        assert_eq!((perfect.left, perfect.over), (0.0, 0.0));
        assert!(perfect.median < 0.01);
        assert_eq!(rows("s", "tune", "none", &spots, &dusty).len(), 4);
    }

    #[test]
    fn the_ring_is_the_originals_so_smoothing_it_gains_nothing() {
        let (regions, dusty, _) = pictures();
        let spots = find(&regions, &dusty, Rect::full(W, H), W);
        // Everything, ring included, raised to the spot's own level.
        let flattened = Rgb8 {
            width: W,
            height: H,
            data: vec![170; W * H * 3],
        };
        assert_eq!(measured(&spots, &flattened).left, 1.0);
        // Filled with something darker than the ring: left, and on the other side.
        let dark = Rgb8 {
            width: W,
            height: H,
            data: vec![40; W * H * 3],
        };
        assert_eq!(measured(&spots, &dark).over, 1.0);
    }

    #[test]
    fn spots_by_the_holder_and_on_an_edge_are_told_apart() {
        let (regions, mut dusty, _) = pictures();
        // A step in the picture through the first spot: its surroundings are not flat.
        for y in 0..H {
            for x in 0..80 {
                dusty.data[(y * W + x) * 3..(y * W + x) * 3 + 3].fill(30);
            }
        }
        let spots = find(&regions, &dusty, Rect::full(W, H), W);
        assert_eq!(spots.iter().filter(|s| s.flat()).count(), 3);
    }
}
