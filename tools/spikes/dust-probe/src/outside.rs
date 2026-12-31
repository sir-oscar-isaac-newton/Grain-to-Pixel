//! What a cleaner changes away from dust: grain, fine detail, edges, and mean colour.

use rayon::prelude::*;

use crate::convert::{Rect, Rgb8};
use crate::lab::lab;
use crate::regions::Classes;

/// Edges looked at in a scan, at most.
const EDGES: usize = 600;
/// A profile runs this far to each side of an edge, and is averaged over this far along it.
const ACROSS: i32 = 12;
const ALONG: i32 = 8;
/// Block sides the change in lightness is averaged over: grain falls away, a shift does not.
pub const SIDES: [usize; 3] = [1, 5, 16];

fn lightness(picture: &Rgb8) -> Vec<f32> {
    picture.data.par_chunks(3).map(|p| lab(p)[0]).collect()
}

struct Edge {
    at: (f32, f32),
    /// Unit vector from the dark to the light side.
    normal: (f32, f32),
    low: f32,
    high: f32,
}

pub struct Original {
    width: usize,
    height: usize,
    lightness: Vec<f32>,
    /// Off natural dust and holder.
    select: Vec<bool>,
    detailed: Vec<bool>,
    edges: Vec<Edge>,
}

fn sample(l: &[f32], w: usize, x: f32, y: f32) -> f32 {
    let h = l.len() / w;
    let x = x.clamp(0.0, (w - 1) as f32);
    let y = y.clamp(0.0, (h - 1) as f32);
    let (x0, y0) = (x as usize, y as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let top = l[y0 * w + x0] * (1.0 - fx) + l[y0 * w + x1] * fx;
    let bottom = l[y1 * w + x0] * (1.0 - fx) + l[y1 * w + x1] * fx;
    top * (1.0 - fy) + bottom * fy
}

fn profile(l: &[f32], w: usize, at: (f32, f32), normal: (f32, f32)) -> Vec<f32> {
    (-ACROSS..=ACROSS)
        .map(|t| {
            let sum: f32 = (-ALONG..=ALONG)
                .map(|s| {
                    let x = at.0 + t as f32 * normal.0 - s as f32 * normal.1;
                    let y = at.1 + t as f32 * normal.1 + s as f32 * normal.0;
                    sample(l, w, x, y)
                })
                .sum();
            sum / (2 * ALONG + 1) as f32
        })
        .collect()
}

/// Where the profile first rises through `level`, from the dark side, in samples from its start.
fn crossing(p: &[f32], level: f32) -> Option<f32> {
    p.windows(2)
        .position(|w| w[0] < level && w[1] >= level)
        .map(|i| i as f32 + (level - p[i]) / (p[i + 1] - p[i]))
}

fn ends(p: &[f32]) -> (f32, f32) {
    let n = p.len();
    (
        p[..5].iter().sum::<f32>() / 5.0,
        p[n - 5..].iter().sum::<f32>() / 5.0,
    )
}

/// The steepest step (per pixel) and the 10 to 90 % width of a profile that rises from 0 to 1.
pub fn steepness(p: &[f32]) -> (f32, f32) {
    let slope = p
        .windows(3)
        .map(|w| (w[2] - w[0]) / 2.0)
        .fold(0.0, f32::max);
    let (low, high) = ends(p);
    let at = |share: f32| crossing(p, low + share * (high - low)).unwrap_or(0.0);
    (slope, at(0.9) - at(0.1))
}

/// Sharp picture edges, the strongest of each 64 pixel square.
fn edges(l: &[f32], w: usize, select: &[bool]) -> Vec<Edge> {
    let h = l.len() / w;
    let (cw, ch) = (w / 4, h / 4);
    let cells: Vec<(f32, bool)> = (0..cw * ch)
        .into_par_iter()
        .map(|c| {
            let (cx, cy) = (c % cw, c / cw);
            let (mut sum, mut clean) = (0.0, true);
            for y in cy * 4..cy * 4 + 4 {
                for x in cx * 4..cx * 4 + 4 {
                    sum += l[y * w + x];
                    clean &= select[y * w + x];
                }
            }
            (sum / 16.0, clean)
        })
        .collect();
    let mut best: Vec<(f32, Edge)> = Vec::new();
    for by in (6..ch.saturating_sub(22)).step_by(16) {
        for bx in (6..cw.saturating_sub(22)).step_by(16) {
            let mut found: Option<(f32, Edge)> = None;
            for cy in by..by + 16 {
                for cx in bx..bx + 16 {
                    let c = |x: usize, y: usize| cells[y * cw + x].0;
                    let gx = (0..3)
                        .map(|k| c(cx + 2, cy + k - 1) - c(cx - 2, cy + k - 1))
                        .sum::<f32>()
                        / 3.0;
                    let gy = (0..3)
                        .map(|k| c(cx + k - 1, cy + 2) - c(cx + k - 1, cy - 2))
                        .sum::<f32>()
                        / 3.0;
                    let size = gx.hypot(gy);
                    if size < 12.0 || found.as_ref().is_some_and(|f| f.0 >= size) {
                        continue;
                    }
                    let clean =
                        (cy - 5..=cy + 5).all(|y| (cx - 5..=cx + 5).all(|x| cells[y * cw + x].1));
                    if clean {
                        let at = (cx as f32 * 4.0 + 1.5, cy as f32 * 4.0 + 1.5);
                        let normal = (gx / size, gy / size);
                        found = Some((
                            size,
                            Edge {
                                at,
                                normal,
                                low: 0.0,
                                high: 0.0,
                            },
                        ));
                    }
                }
            }
            best.extend(found);
        }
    }
    best.sort_by(|a, b| b.0.total_cmp(&a.0));
    best.into_iter()
        .filter_map(|(_, mut e)| {
            let p = profile(l, w, e.at, e.normal);
            let (low, high) = ends(&p);
            // Centre the profile on the half-way point.
            let off = crossing(&p, (low + high) / 2.0)? - ACROSS as f32;
            e.at = (e.at.0 + off * e.normal.0, e.at.1 + off * e.normal.1);
            let p = profile(l, w, e.at, e.normal);
            (e.low, e.high) = ends(&p);
            let width = steepness(&p).1;
            (off.abs() < 6.0 && e.high - e.low > 15.0 && width > 0.0 && width < 8.0).then_some(e)
        })
        .take(EDGES)
        .collect()
}

/// Raw sums, so that scans can be added up.
#[derive(Debug, Clone, Default)]
pub struct Outside {
    pub pixels: u64,
    /// Untouched pixels with a channel of the raw negative moved by over 2 %.
    pub raw_moved: u64,
    /// Holder pixels of the picture rewritten, and how many there are.
    pub holder: u64,
    pub holder_changed: u64,
    /// Energy of lightness less its 3 by 3 mean, before and after; [flat, detailed].
    pub fine: [[f64; 2]; 2],
    /// The same on 4 by 4 cell means: detail coarser than the grain.
    pub coarse: [[f64; 2]; 2],
    /// Summed change of L*, a*, b*.
    pub shift: [f64; 3],
    /// Summed square and count of the block mean change of L*, by `SIDES`.
    pub change: [(f64, u64); 3],
    pub edges: usize,
    /// The mean edge profile's steepest step and width, before and after.
    pub slope: [f32; 2],
    pub width: [f32; 2],
}

pub const HEADER: &str = "scan,role,cleaner,pixels,raw_moved,holder,holder_changed,\
fine_flat0,fine_flat1,fine_detail0,fine_detail1,coarse_flat0,coarse_flat1,coarse_detail0,\
coarse_detail1,shift_l,shift_a,shift_b,change1,n1,change5,n5,change16,n16,edges,slope0,slope1,\
width0,width1";

impl Outside {
    pub fn row(&self, id: &str, role: &str, cleaner: &str) -> String {
        let mut out = format!(
            "{id},{role},{cleaner},{},{},{},{}",
            self.pixels, self.raw_moved, self.holder, self.holder_changed
        );
        let sums = self
            .fine
            .iter()
            .chain(&self.coarse)
            .flatten()
            .chain(&self.shift);
        for v in sums {
            out.push_str(&format!(",{v}"));
        }
        for (sum, n) in self.change {
            out.push_str(&format!(",{sum},{n}"));
        }
        out.push_str(&format!(
            ",{},{},{},{},{}",
            self.edges, self.slope[0], self.slope[1], self.width[0], self.width[1]
        ));
        out
    }
}

/// Energy of each value less the mean of its 3 by 3, where all nine are `valid`, split by `class`.
fn energy(
    before: &[f32],
    after: &[f32],
    w: usize,
    valid: &[bool],
    class: impl Fn(usize) -> bool + Sync,
) -> [[f64; 2]; 2] {
    let h = before.len() / w;
    (1..h.saturating_sub(1))
        .into_par_iter()
        .map(|y| {
            let mut out = [[0.0f64; 2]; 2];
            'pixels: for x in 1..w - 1 {
                let (mut a, mut b) = (0.0f32, 0.0f32);
                for ny in y - 1..=y + 1 {
                    for nx in x - 1..=x + 1 {
                        let q = ny * w + nx;
                        if !valid[q] {
                            continue 'pixels;
                        }
                        a += before[q];
                        b += after[q];
                    }
                }
                let p = y * w + x;
                let c = usize::from(class(p));
                out[c][0] += f64::from(before[p] - a / 9.0).powi(2);
                out[c][1] += f64::from(after[p] - b / 9.0).powi(2);
            }
            out
        })
        .reduce(
            || [[0.0; 2]; 2],
            |a, b| std::array::from_fn(|i| std::array::from_fn(|j| a[i][j] + b[i][j])),
        )
}

/// Means of `side` by `side` cells, and which cells are all `select`.
fn cells(v: &[f32], w: usize, select: &[bool], side: usize) -> (Vec<f32>, Vec<bool>) {
    let (cw, ch) = (w / side, v.len() / w / side);
    (0..cw * ch)
        .into_par_iter()
        .map(|c| {
            let (cx, cy) = (c % cw, c / cw);
            let (mut sum, mut all) = (0.0, true);
            for y in cy * side..(cy + 1) * side {
                for x in cx * side..(cx + 1) * side {
                    sum += v[y * w + x];
                    all &= select[y * w + x];
                }
            }
            (sum / (side * side) as f32, all)
        })
        .unzip()
}

impl Original {
    pub fn of(picture: &Rgb8, rect: Rect, select: Vec<bool>, classes: &Classes) -> Original {
        let (width, height) = (picture.width, picture.height);
        let lightness = lightness(picture);
        let detailed = (0..width * height)
            .into_par_iter()
            .map(|p| classes.detailed(rect.left + p % width, rect.top + p / width))
            .collect();
        let edges = edges(&lightness, width, &select);
        Original {
            width,
            height,
            lightness,
            select,
            detailed,
            edges,
        }
    }

    pub fn measure(&self, picture: &Rgb8, out: &Rgb8) -> Outside {
        let w = self.width;
        let after = lightness(out);
        let mut o = Outside {
            pixels: self.select.iter().filter(|&&s| s).count() as u64,
            edges: self.edges.len(),
            ..Outside::default()
        };
        o.fine = energy(&self.lightness, &after, w, &self.select, |p| {
            self.detailed[p]
        });
        let (before4, valid4) = cells(&self.lightness, w, &self.select, 4);
        let after4 = cells(&after, w, &self.select, 4).0;
        o.coarse = energy(&before4, &after4, w / 4, &valid4, |c| {
            self.detailed[(c / (w / 4)) * 4 * w + (c % (w / 4)) * 4]
        });
        for p in 0..w * self.height {
            if self.select[p] && picture.data[p * 3..p * 3 + 3] != out.data[p * 3..p * 3 + 3] {
                let (a, b) = (lab(&picture.data[p * 3..]), lab(&out.data[p * 3..]));
                for c in 0..3 {
                    o.shift[c] += f64::from(b[c] - a[c]);
                }
            }
        }
        let change: Vec<f32> = after
            .iter()
            .zip(&self.lightness)
            .map(|(a, b)| a - b)
            .collect();
        for (k, side) in SIDES.into_iter().enumerate() {
            let (means, valid) = cells(&change, w, &self.select, side);
            o.change[k] = means
                .iter()
                .zip(&valid)
                .filter(|(_, &v)| v)
                .fold((0.0, 0), |a, (&m, _)| (a.0 + f64::from(m).powi(2), a.1 + 1));
        }
        let mean_profile = |l: &[f32]| {
            let mut sum = vec![0.0f32; 2 * ACROSS as usize + 1];
            for e in &self.edges {
                let p = profile(l, w, e.at, e.normal);
                for (s, v) in sum.iter_mut().zip(p) {
                    *s += (v - e.low) / (e.high - e.low) / self.edges.len() as f32;
                }
            }
            sum
        };
        for (k, l) in [&self.lightness, &after].into_iter().enumerate() {
            (o.slope[k], o.width[k]) = steepness(&mean_profile(l));
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A step edge down the middle with a chequer of grain on it.
    fn picture(grain: u8, soft: usize) -> Rgb8 {
        let (w, h) = (256usize, 256usize);
        let data = (0..w * h)
            .flat_map(|i| {
                let (x, y) = (i % w, i / w);
                let t = ((x as f32 - 128.0 + soft as f32) / (2 * soft + 1) as f32).clamp(0.0, 1.0);
                let v = (60.0 + 120.0 * t) as u8 + ((x + y) % 2) as u8 * grain;
                [v, v, v]
            })
            .collect();
        Rgb8 {
            width: w,
            height: h,
            data,
        }
    }

    #[test]
    fn smoothing_grain_and_softening_an_edge_are_told_apart() {
        let original = picture(10, 1);
        let select = vec![true; 256 * 256];
        let classes = Classes::of(&original, Rect::full(256, 256));
        let o = Original::of(&original, Rect::full(256, 256), select, &classes);
        assert!(!o.edges.is_empty());
        let fine = |m: &Outside| (m.fine[0][1] + m.fine[1][1]) / (m.fine[0][0] + m.fine[1][0]);
        let same = o.measure(&original, &original);
        assert!((fine(&same) - 1.0).abs() < 1e-9 && same.slope[0] == same.slope[1]);
        let no_grain = o.measure(&original, &picture(0, 1));
        assert!(fine(&no_grain) < 0.5);
        let soft = o.measure(&original, &picture(10, 5));
        assert!(soft.slope[1] < 0.6 * soft.slope[0] && soft.width[1] > soft.width[0] + 2.0);
    }
}
