//! Where a scan has natural dust or the film holder, and which parts of its picture are flat or
//! detailed.

use rayon::prelude::*;

use crate::convert::{Rect, Rgb8};
use crate::lab::lab;
use crate::scan::{percentile, Scan};

/// Natural dust is this much darker in infrared than its surroundings.
pub const DUST_DEPTH: f32 = 0.15;
/// The margin kept around natural dust and the holder.
pub const MARGIN: usize = 12;
/// Fewer dark pixels than this in one run are the infrared plane's grain and noise, not dust.
pub const MIN_BLOB: usize = 4;
/// The holder is infrared below this share of the clear level, reaching the edge of the scan.
const HOLDER_LEVEL: f32 = 0.6;
/// Smallest border-connected dark area, as a share of the scan, that is the holder and not a speck.
const HOLDER_SHARE: f32 = 0.002;
/// Side of the blocks the local infrared level is taken over.
const BLOCK: usize = 48;
/// Side of the blocks a picture is called flat or detailed by.
pub const CLASS_BLOCK: usize = 32;

pub struct Regions {
    /// Natural dust, in scan pixels.
    pub dust: Vec<bool>,
    pub holder: Vec<bool>,
    /// Dust or holder, widened by `MARGIN`.
    pub excluded: Vec<bool>,
    /// How far each pixel's infrared, the leak taken out, is under the local level: 0 to 1, and
    /// negative above it.
    pub depth: Vec<f32>,
    /// Infrared with the red leak taken out.
    pub flat: Vec<f32>,
}

/// `mask` widened by `radius` in every direction (a square).
pub fn dilate(mask: &[bool], width: usize, radius: usize) -> Vec<bool> {
    let height = mask.len() / width;
    let mut wide = vec![false; mask.len()];
    wide.par_chunks_mut(width)
        .zip(mask.par_chunks(width))
        .for_each(|(dst, src)| {
            let mut last = None;
            for (x, &m) in src.iter().enumerate().take(radius) {
                if m {
                    last = Some(x);
                }
            }
            for (x, d) in dst.iter_mut().enumerate() {
                if x + radius < width && src[x + radius] {
                    last = Some(x + radius);
                }
                *d = last.is_some_and(|l| l + radius >= x);
            }
        });
    let mut out = vec![false; mask.len()];
    out.par_chunks_mut(width).enumerate().for_each(|(y, dst)| {
        for row in y.saturating_sub(radius)..=(y + radius).min(height - 1) {
            for (d, &s) in dst.iter_mut().zip(&wide[row * width..(row + 1) * width]) {
                *d |= s;
            }
        }
    });
    out
}

fn holder_of(scan: &Scan, clear: f32) -> Vec<bool> {
    let (w, h) = (scan.width, scan.height);
    let dark: Vec<bool> = scan
        .ir
        .par_iter()
        .map(|&v| f32::from(v) < HOLDER_LEVEL * clear)
        .collect();
    let mut out = vec![false; w * h];
    let mut seen = vec![false; w * h];
    let border = (0..w)
        .flat_map(|x| [x, (h - 1) * w + x])
        .chain((0..h).flat_map(|y| [y * w, y * w + w - 1]));
    let mut stack = Vec::new();
    let mut area = Vec::new();
    for start in border {
        if !dark[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        area.clear();
        while let Some(i) = stack.pop() {
            area.push(i);
            let (x, y) = (i % w, i / w);
            let next = [
                (x > 0).then(|| i - 1),
                (x + 1 < w).then(|| i + 1),
                (y > 0).then(|| i - w),
                (y + 1 < h).then(|| i + w),
            ];
            for n in next.into_iter().flatten() {
                if dark[n] && !seen[n] {
                    seen[n] = true;
                    stack.push(n);
                }
            }
        }
        if area.len() as f32 > HOLDER_SHARE * (w * h) as f32 {
            for &i in &area {
                out[i] = true;
            }
        }
    }
    out
}

/// Clears the runs (8-connected) of `mask` that have fewer than `least` pixels.
fn drop_small(mask: &mut [bool], width: usize, least: usize) {
    let height = mask.len() / width;
    let mut seen = vec![false; mask.len()];
    let mut run = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        run.clear();
        run.push(start);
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
        if run.len() < least {
            for &i in &run {
                mask[i] = false;
            }
        }
    }
}

/// The least-squares slope of ln(ir) on ln(red) over clear film off the holder: the red leak.
fn leak_of(scan: &Scan, holder: &[bool], clear: f32) -> f32 {
    let samples: Vec<(f64, f64)> = (0..scan.pixels())
        .step_by(97)
        .filter(|&i| !holder[i])
        .filter_map(|i| {
            let (r, ir) = (scan.rgb[i * 3], f32::from(scan.ir[i]));
            (r > 600 && ir > 0.75 * clear).then(|| (f64::from(r).ln(), f64::from(ir).ln()))
        })
        .collect();
    let n = samples.len() as f64;
    if n < 100.0 {
        return 0.0;
    }
    let (mx, my) = samples
        .iter()
        .fold((0.0, 0.0), |a, s| (a.0 + s.0 / n, a.1 + s.1 / n));
    let (sxy, sxx) = samples.iter().fold((0.0, 0.0), |a, s| {
        (a.0 + (s.0 - mx) * (s.1 - my), a.1 + (s.0 - mx) * (s.0 - mx))
    });
    if sxx <= 0.0 {
        0.0
    } else {
        (sxy / sxx).clamp(0.0, 0.5) as f32
    }
}

impl Regions {
    pub fn of(scan: &Scan) -> Regions {
        let (w, h) = (scan.width, scan.height);
        let clear = f32::from(percentile(&scan.ir, 0.9)).max(1.0);
        let holder = holder_of(scan, clear);
        let leak = leak_of(scan, &holder, clear);
        // Infrared with the red leak taken out.
        let flat: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let red = f32::from(scan.rgb[i * 3].max(600)) / 16384.0;
                f32::from(scan.ir[i]) * red.powf(-leak)
            })
            .collect();
        let columns = w.div_ceil(BLOCK);
        let rows = h.div_ceil(BLOCK);
        let mut level: Vec<f32> = (0..columns * rows)
            .into_par_iter()
            .map(|b| {
                let (bx, by) = (b % columns, b / columns);
                let mut values = Vec::with_capacity(BLOCK * BLOCK / 4);
                for y in (by * BLOCK..((by + 1) * BLOCK).min(h)).step_by(2) {
                    for x in (bx * BLOCK..((bx + 1) * BLOCK).min(w)).step_by(2) {
                        if !holder[y * w + x] {
                            values.push(flat[y * w + x]);
                        }
                    }
                }
                if values.len() < 32 {
                    return f32::NAN;
                }
                let mid = values.len() / 2;
                *values.select_nth_unstable_by(mid, f32::total_cmp).1
            })
            .collect();
        let mut known: Vec<f32> = level.iter().copied().filter(|v| v.is_finite()).collect();
        let typical = if known.is_empty() {
            0.0
        } else {
            let mid = known.len() / 2;
            *known.select_nth_unstable_by(mid, f32::total_cmp).1
        };
        for v in &mut level {
            if !v.is_finite() {
                *v = typical;
            }
        }
        let depth: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let at = |p: usize, n: usize| {
                    let t = ((p as f32 + 0.5) / BLOCK as f32 - 0.5).clamp(0.0, (n - 1) as f32);
                    let low = t as usize;
                    (low, (low + 1).min(n - 1), t - low as f32)
                };
                let (x0, x1, fx) = at(i % w, columns);
                let (y0, y1, fy) = at(i / w, rows);
                let top = level[y0 * columns + x0] * (1.0 - fx) + level[y0 * columns + x1] * fx;
                let bottom = level[y1 * columns + x0] * (1.0 - fx) + level[y1 * columns + x1] * fx;
                1.0 - flat[i] / (top * (1.0 - fy) + bottom * fy).max(1.0)
            })
            .collect();
        let mut dust: Vec<bool> = depth
            .par_iter()
            .zip(&holder)
            .map(|(&d, &h)| !h && d > DUST_DEPTH)
            .collect();
        drop_small(&mut dust, w, MIN_BLOB);
        let either: Vec<bool> = dust.iter().zip(&holder).map(|(&a, &b)| a || b).collect();
        let excluded = dilate(&either, w, MARGIN);
        Regions {
            dust,
            holder,
            excluded,
            depth,
            flat,
        }
    }
}

/// Flat or detailed by block, from the gradient of the converted picture's lightness.
pub struct Classes {
    detailed: Vec<bool>,
    columns: usize,
    rect: Rect,
}

impl Classes {
    pub fn of(picture: &Rgb8, rect: Rect) -> Classes {
        let (w, h) = (picture.width, picture.height);
        // Lightness of 4 by 4 cells, so the grain does not count as detail.
        let (cw, ch) = (w / 4, h / 4);
        let cells: Vec<f32> = (0..cw * ch)
            .into_par_iter()
            .map(|c| {
                let (cx, cy) = (c % cw, c / cw);
                let mut sum = 0.0;
                for y in cy * 4..cy * 4 + 4 {
                    for x in cx * 4..cx * 4 + 4 {
                        sum += lab(&picture.data[(y * w + x) * 3..])[0];
                    }
                }
                sum / 16.0
            })
            .collect();
        let columns = w.div_ceil(CLASS_BLOCK);
        let rows = h.div_ceil(CLASS_BLOCK);
        let per = CLASS_BLOCK / 4;
        let gradient: Vec<f32> = (0..columns * rows)
            .into_par_iter()
            .map(|b| {
                let (bx, by) = (b % columns, b / columns);
                let (mut sum, mut n) = (0.0, 0);
                for y in by * per..((by + 1) * per).min(ch.saturating_sub(1)) {
                    for x in bx * per..((bx + 1) * per).min(cw.saturating_sub(1)) {
                        let v = cells[y * cw + x];
                        sum += (cells[y * cw + x + 1] - v).hypot(cells[(y + 1) * cw + x] - v);
                        n += 1;
                    }
                }
                if n == 0 {
                    0.0
                } else {
                    sum / n as f32
                }
            })
            .collect();
        let mut sorted = gradient.clone();
        let mid = sorted.len() / 2;
        let median = *sorted.select_nth_unstable_by(mid, f32::total_cmp).1;
        Classes {
            detailed: gradient.iter().map(|&g| g > median).collect(),
            columns,
            rect,
        }
    }

    /// True for a scan pixel in a detailed block of the picture.
    pub fn detailed(&self, x: usize, y: usize) -> bool {
        let x = x
            .saturating_sub(self.rect.left)
            .min(self.rect.width.saturating_sub(1));
        let y = y
            .saturating_sub(self.rect.top)
            .min(self.rect.height.saturating_sub(1));
        self.detailed[y / CLASS_BLOCK * self.columns + x / CLASS_BLOCK]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dilation_widens_by_the_radius_on_every_side() {
        let (w, h) = (11, 9);
        let mut mask = vec![false; w * h];
        mask[4 * w + 5] = true;
        mask[0] = true;
        let out = dilate(&mask, w, 2);
        for y in 0..h {
            for x in 0..w {
                let near = (x.abs_diff(5) <= 2 && y.abs_diff(4) <= 2) || (x <= 2 && y <= 2);
                assert_eq!(out[y * w + x], near, "({x}, {y})");
            }
        }
    }

    #[test]
    fn a_dark_side_strip_is_the_holder_and_a_spot_is_dust() {
        let (w, h) = (200, 200);
        let mut scan = Scan {
            width: w,
            height: h,
            rgb: vec![20000; w * h * 3],
            ir: vec![58000; w * h],
        };
        for y in 0..h {
            for x in 0..10 {
                scan.ir[y * w + x] = 600;
            }
        }
        for y in 100..104 {
            for x in 100..104 {
                scan.ir[y * w + x] = 20000;
            }
        }
        let regions = Regions::of(&scan);
        assert!(regions.holder[50 * w + 3] && !regions.dust[50 * w + 3]);
        assert!(regions.dust[101 * w + 101] && !regions.holder[101 * w + 101]);
        assert!(!regions.dust[50 * w + 100]);
        assert!(regions.excluded[101 * w + 114] && !regions.excluded[101 * w + 130]);
    }
}
