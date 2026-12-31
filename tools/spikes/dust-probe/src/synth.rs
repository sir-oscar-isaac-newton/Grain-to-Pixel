//! Artificial dust with a known answer, shaped like the real dust of the tuning scans. Dust
//! multiplies the linear light let through: `rgb *= 1 - s * m`, `ir *= (1 - s * m_ir) ^ ratio`,
//! with `m` a soft-edged shape in 0..1, `s` the visible depth and `ratio` the infrared density over
//! the visible one. `m_ir` is the same shape a little narrower and moved along the film, with no
//! further blur (its edge is in fact the sharper one, as measured).
//!
//! The emulsion scratch makes the picture layers brighter (the dye is gone), towards the film base,
//! and darkens infrared a little. Nothing measured it: it is a guess, and is kept out of the totals.

use std::f32::consts::{FRAC_PI_2, TAU};

use crate::convert::Rect;
use crate::rng::Rng;
use crate::scan::Scan;

/// Coverage below this is no dust.
const FLOOR: f32 = 1.0 / 512.0;
/// Room kept between two pieces of artificial dust.
const APART: usize = 6;
/// Share of a piece that may fall on natural dust, the holder or outside the picture; that part is
/// cut off.
const BLOCKED_SHARE: f32 = 0.03;
/// The deepest visible depth: all but opaque.
const OPAQUE: f32 = 0.97;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Speck,
    Hair,
    Scratch,
    Emulsion,
}

/// Pieces of each kind on a scan.
const COUNTS: [(Kind, usize); 4] = [
    (Kind::Hair, 12),
    (Kind::Scratch, 4),
    (Kind::Emulsion, 4),
    (Kind::Speck, 600),
];

#[derive(Debug, Clone, Copy)]
pub struct Optics {
    /// Gaussian blur of the edge in the colour planes, pixels.
    pub visible_sigma: f32,
    /// And in infrared, which is no softer than the colour planes.
    pub ir_sigma: f32,
    /// How much the infrared shape is drawn in on every side, pixels.
    pub ir_shrink: f32,
    /// How far the infrared copy is moved along the film, pixels.
    pub ir_shift: f32,
}

/// Fitted on the tuning scans (`describe`, the table of real beside artificial dust).
pub const OPTICS: Optics = Optics {
    visible_sigma: 1.0,
    ir_sigma: 0.65,
    ir_shrink: 0.1,
    ir_shift: 0.6,
};

/// Radius of a speck: mostly 1.5 to 4 pixels, with a tail to 25.
pub fn radius(rng: &mut Rng) -> f32 {
    if rng.unit() < 0.85 {
        rng.log_range(1.5, 4.0)
    } else {
        rng.log_range(4.0, 25.0)
    }
}

/// Visible depth: mostly 0.1 to 0.5, with a tail to opaque.
pub fn depth(rng: &mut Rng) -> f32 {
    if rng.unit() < 0.85 {
        rng.range(0.1, 0.5)
    } else {
        rng.range(0.5, OPAQUE)
    }
}

/// Infrared density over visible density: 0.9 to 1.6, median 1.2.
pub fn ratio(rng: &mut Rng) -> f32 {
    if rng.unit() < 0.5 {
        rng.range(0.9, 1.2)
    } else {
        rng.range(1.2, 1.6)
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Item {
    pub kind: Kind,
    pub depth: f32,
    /// For the emulsion scratch: its infrared depth as a share of `depth`.
    pub ratio: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pixel {
    pub index: u32,
    /// Index into `items`.
    pub item: u16,
    pub rgb: f32,
    pub ir: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Artificial {
    pub items: Vec<Item>,
    pub pixels: Vec<Pixel>,
    /// Pieces for which no clear place was found.
    pub unplaced: usize,
}

enum Shape {
    Speck {
        radius: f32,
        waves: Vec<(f32, f32, f32)>,
    },
    Line {
        points: Vec<(f32, f32)>,
        width: f32,
    },
}

/// The signed distance (negative inside) to the shape, turned into coverage of each pixel of a
/// `w` by `h` patch whose centre is the shape's origin moved by `shift`.
fn cover(shape: &Shape, w: usize, h: usize, shift: (f32, f32)) -> Vec<f32> {
    let (cx, cy) = (w as f32 / 2.0 + shift.0, h as f32 / 2.0 + shift.1);
    let soft = |d: f32| (0.5 - d).clamp(0.0, 1.0);
    match shape {
        Shape::Speck { radius, waves } => (0..w * h)
            .map(|i| {
                let (dx, dy) = ((i % w) as f32 - cx, (i / w) as f32 - cy);
                let angle = dy.atan2(dx);
                let wave: f32 = waves
                    .iter()
                    .map(|&(k, a, phase)| a * (k * angle + phase).cos())
                    .sum();
                soft(dx.hypot(dy) - radius * (1.0 + wave).max(0.3))
            })
            .collect(),
        Shape::Line { points, width } => {
            let mut distance = vec![f32::MAX; w * h];
            let reach = width / 2.0 + 2.0;
            for pair in points.windows(2) {
                let (ax, ay) = (pair[0].0 + cx, pair[0].1 + cy);
                let (bx, by) = (pair[1].0 + cx, pair[1].1 + cy);
                let (vx, vy) = (bx - ax, by - ay);
                let length = (vx * vx + vy * vy).max(1e-6);
                let span = |a: f32, b: f32, n: usize| {
                    let low = (a.min(b) - reach).max(0.0) as usize;
                    let high = ((a.max(b) + reach).max(0.0) as usize + 1).min(n);
                    low..high
                };
                for y in span(ay, by, h) {
                    for x in span(ax, bx, w) {
                        let (px, py) = (x as f32 - ax, y as f32 - ay);
                        let t = ((px * vx + py * vy) / length).clamp(0.0, 1.0);
                        let d = (px - t * vx).hypot(py - t * vy);
                        let slot = &mut distance[y * w + x];
                        *slot = slot.min(d);
                    }
                }
            }
            distance.iter().map(|&d| soft(d - width / 2.0)).collect()
        }
    }
}

fn blur(patch: &[f32], w: usize, h: usize, sigma: f32) -> Vec<f32> {
    if sigma <= 0.0 {
        return patch.to_vec();
    }
    let radius = (3.0 * sigma).ceil() as isize;
    let mut kernel: Vec<f32> = (-radius..=radius)
        .map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp())
        .collect();
    let total: f32 = kernel.iter().sum();
    for k in &mut kernel {
        *k /= total;
    }
    let pass = |src: &[f32], along_x: bool| -> Vec<f32> {
        let mut out = vec![0.0f32; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut sum = 0.0;
                for (j, &k) in kernel.iter().enumerate() {
                    let d = j as isize - radius;
                    let (nx, ny) = if along_x {
                        (x as isize + d, y as isize)
                    } else {
                        (x as isize, y as isize + d)
                    };
                    if nx >= 0 && ny >= 0 && (nx as usize) < w && (ny as usize) < h {
                        sum += k * src[ny as usize * w + nx as usize];
                    }
                }
                out[y * w + x] = sum;
            }
        }
        out
    };
    pass(&pass(patch, true), false)
}

/// A shape of `kind`, the same drawn in by `shrink`, and the half sides of the box they need.
/// `vertical` is the film's long axis.
fn shape_of(kind: Kind, rng: &mut Rng, vertical: bool, shrink: f32) -> (Shape, Shape, f32, f32) {
    match kind {
        Kind::Speck => {
            let radius = radius(rng);
            // Half the specks are round, half irregular.
            let waves: Vec<(f32, f32, f32)> = if rng.unit() < 0.5 {
                (2..=5)
                    .map(|k| (k as f32, rng.range(0.0, 0.18), rng.range(0.0, TAU)))
                    .collect()
            } else {
                Vec::new()
            };
            let reach = radius * (1.0 + waves.iter().map(|w| w.1).sum::<f32>());
            let narrow = Shape::Speck {
                radius: (radius - shrink).max(0.5),
                waves: waves.clone(),
            };
            (Shape::Speck { radius, waves }, narrow, reach, reach)
        }
        Kind::Hair | Kind::Scratch | Kind::Emulsion => {
            let hair = kind == Kind::Hair;
            let (length, width) = if hair {
                (rng.log_range(100.0, 1500.0), rng.range(2.0, 6.0))
            } else {
                (rng.range(300.0, 2000.0), rng.range(1.0, 3.0))
            };
            let along = if vertical { FRAC_PI_2 } else { 0.0 };
            let mut heading = if hair {
                rng.range(0.0, TAU)
            } else {
                along + rng.range(-0.05, 0.05)
            };
            let mut curve = 0.0f32;
            let step = 4.0;
            let mut points = vec![(0.0f32, 0.0f32)];
            for _ in 0..(length / step).ceil() as usize {
                if hair {
                    curve = (0.95 * curve + 0.006 * rng.normal()).clamp(-0.04, 0.04);
                    heading += curve * step;
                } else {
                    curve = 0.9 * curve + 0.0002 * rng.normal();
                    heading += curve;
                }
                let (x, y) = points[points.len() - 1];
                points.push((x + step * heading.cos(), y + step * heading.sin()));
            }
            let (mut low, mut high) = ((0.0f32, 0.0f32), (0.0f32, 0.0f32));
            for &(x, y) in &points {
                low = (low.0.min(x), low.1.min(y));
                high = (high.0.max(x), high.1.max(y));
            }
            let middle = ((low.0 + high.0) / 2.0, (low.1 + high.1) / 2.0);
            for p in &mut points {
                *p = (p.0 - middle.0, p.1 - middle.1);
            }
            let narrow = Shape::Line {
                points: points.clone(),
                width: (width - 2.0 * shrink).max(0.5),
            };
            (
                Shape::Line { points, width },
                narrow,
                (high.0 - low.0) / 2.0 + width,
                (high.1 - low.1) / 2.0 + width,
            )
        }
    }
}

/// Where dust may go: inside `rect` and off `blocked` (natural dust and holder, with margin).
pub struct Ground<'a> {
    pub width: usize,
    pub height: usize,
    pub rect: Rect,
    pub blocked: &'a [bool],
    /// Flat (false) or detailed (true) at a scan pixel.
    pub detailed: &'a dyn Fn(usize, usize) -> bool,
}

/// Makes the dust for one scan. Long pieces go down first. Specks are aimed at flat and detailed
/// places in turn.
pub fn generate(ground: &Ground, optics: Optics, rng: &mut Rng) -> Artificial {
    let (w, rect) = (ground.width, ground.rect);
    let vertical = ground.height > ground.width;
    // The real infrared copy sits the same way along the film on every tuning scan.
    let shift = if vertical {
        (0.0, optics.ir_shift)
    } else {
        (optics.ir_shift, 0.0)
    };
    let mut taken = vec![false; ground.width * ground.height];
    let mut out = Artificial {
        items: Vec::new(),
        pixels: Vec::new(),
        unplaced: 0,
    };
    for (kind, count) in COUNTS {
        for n in 0..count {
            let item = Item {
                kind,
                depth: depth(rng),
                ratio: if kind == Kind::Emulsion {
                    rng.range(0.05, 0.25)
                } else {
                    ratio(rng)
                },
            };
            let want_detailed = n % 2 == 1;
            let mut placed = false;
            for attempt in 0..400 {
                let (shape, narrow, half_w, half_h) =
                    shape_of(kind, rng, vertical, optics.ir_shrink);
                let (pw, ph) = ((2.0 * half_w) as usize + 12, (2.0 * half_h) as usize + 12);
                if pw >= rect.width || ph >= rect.height {
                    continue;
                }
                let x0 = rect.left + rng.below(rect.width - pw);
                let y0 = rect.top + rng.below(rect.height - ph);
                if kind == Kind::Speck
                    && attempt < 200
                    && (ground.detailed)(x0 + pw / 2, y0 + ph / 2) != want_detailed
                {
                    continue;
                }
                let rgb = blur(
                    &cover(&shape, pw, ph, (0.0, 0.0)),
                    pw,
                    ph,
                    optics.visible_sigma,
                );
                let ir = blur(&cover(&narrow, pw, ph, shift), pw, ph, optics.ir_sigma);
                let mut pixels = Vec::new();
                let (mut blocked, mut crowded) = (0usize, false);
                for i in 0..pw * ph {
                    if rgb[i] <= FLOOR && ir[i] <= FLOOR {
                        continue;
                    }
                    let at = (y0 + i / pw) * w + x0 + i % pw;
                    if taken[at] {
                        crowded = true;
                        break;
                    }
                    if ground.blocked[at] {
                        blocked += 1;
                        continue;
                    }
                    pixels.push(Pixel {
                        index: at as u32,
                        item: out.items.len() as u16,
                        rgb: rgb[i],
                        ir: ir[i],
                    });
                }
                let total = pixels.len() + blocked;
                if crowded || total == 0 || blocked as f32 > BLOCKED_SHARE * total as f32 {
                    continue;
                }
                for p in &pixels {
                    let (x, y) = (p.index as usize % w, p.index as usize / w);
                    for ny in y.saturating_sub(APART)..=(y + APART).min(ground.height - 1) {
                        let row = ny * w;
                        taken[row + x.saturating_sub(APART)..=row + (x + APART).min(w - 1)]
                            .fill(true);
                    }
                }
                out.pixels.extend(pixels);
                out.items.push(item);
                placed = true;
                break;
            }
            if !placed {
                out.unplaced += 1;
            }
        }
    }
    out
}

impl Artificial {
    /// The scan with this dust on it. `base` is the film base (0 to 1), where a scratch that takes
    /// the dye away leads. `fixed` gives every piece the same infrared to visible density ratio.
    pub fn apply(&self, scan: &Scan, base: [f32; 3], fixed: Option<f32>) -> Scan {
        let mut out = scan.clone();
        for p in &self.pixels {
            let item = self.items[usize::from(p.item)];
            let at = p.index as usize;
            let (s, m) = (item.depth, p.rgb);
            let emulsion = item.kind == Kind::Emulsion;
            for (v, base) in out.rgb[at * 3..at * 3 + 3].iter_mut().zip(base) {
                let old = f32::from(*v);
                let new = if emulsion {
                    old + s * m * (base * 65535.0 - old).max(0.0)
                } else {
                    old * (1.0 - s * m)
                };
                *v = new.round().clamp(0.0, 65535.0) as u16;
            }
            let through = if emulsion {
                1.0 - s * item.ratio * p.ir
            } else {
                (1.0 - s * p.ir).powf(fixed.unwrap_or(item.ratio))
            };
            out.ir[at] = (f32::from(out.ir[at]) * through)
                .round()
                .clamp(0.0, 65535.0) as u16;
        }
        out
    }

    /// The scan pixels under emulsion scratches (`emulsion`) or under the rest of the dust.
    pub fn under(&self, pixels: usize, emulsion: bool) -> Vec<bool> {
        let mut out = vec![false; pixels];
        for p in &self.pixels {
            if (self.items[usize::from(p.item)].kind == Kind::Emulsion) == emulsion {
                out[p.index as usize] = true;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat_scan(w: usize, h: usize) -> Scan {
        Scan {
            width: w,
            height: h,
            rgb: vec![40000; w * h * 3],
            ir: vec![58000; w * h],
        }
    }

    fn make(scan: &Scan, seed: u64) -> Artificial {
        let blocked = vec![false; scan.pixels()];
        let detailed = |x: usize, _: usize| x > 1000;
        let ground = Ground {
            width: scan.width,
            height: scan.height,
            rect: Rect::full(scan.width, scan.height),
            blocked: &blocked,
            detailed: &detailed,
        };
        generate(&ground, OPTICS, &mut Rng::new(seed, "t"))
    }

    #[test]
    fn the_dust_is_where_the_mask_says_and_the_same_for_the_same_seed() {
        let scan = flat_scan(2400, 2600);
        let dust = make(&scan, 1);
        assert_eq!(dust.unplaced, 0);
        assert_eq!(dust, make(&scan, 1));
        assert_ne!(dust.pixels, make(&scan, 2).pixels);
        let dusty = dust.apply(&scan, [0.8, 0.7, 0.65], None);
        let (under, emulsion) = (
            dust.under(scan.pixels(), false),
            dust.under(scan.pixels(), true),
        );
        for i in 0..scan.pixels() {
            if !under[i] && !emulsion[i] {
                assert_eq!(dusty.rgb[i * 3..i * 3 + 3], scan.rgb[i * 3..i * 3 + 3]);
                assert_eq!(dusty.ir[i], scan.ir[i]);
            }
        }
    }

    /// Infrared density over visible density where both shapes cover fully.
    fn measured(scan: &Scan, dust: &Artificial, fixed: Option<f32>) -> Vec<(f32, f32)> {
        let dusty = dust.apply(scan, [0.8, 0.7, 0.65], fixed);
        dust.pixels
            .iter()
            .filter(|p| p.rgb > 0.999 && p.ir > 0.999)
            .filter_map(|p| {
                let item = dust.items[usize::from(p.item)];
                let i = p.index as usize;
                let visible = (f32::from(dusty.rgb[i * 3]) / 40000.0).ln();
                let ir = (f32::from(dusty.ir[i]) / 58000.0).ln();
                (item.kind != Kind::Emulsion).then(|| (ir / visible, fixed.unwrap_or(item.ratio)))
            })
            .collect()
    }

    #[test]
    fn the_infrared_density_is_the_ratio_times_the_visible_one() {
        let scan = flat_scan(2400, 2600);
        let dust = make(&scan, 1);
        for fixed in [None, Some(0.9), Some(1.6)] {
            let got = measured(&scan, &dust, fixed);
            assert!(got.len() > 1000);
            assert!(got.iter().all(|&(got, want)| (got - want).abs() < 0.02));
        }
        let mut rng = Rng::new(3, "r");
        let mut ratios: Vec<f32> = (0..4000).map(|_| ratio(&mut rng)).collect();
        ratios.sort_by(f32::total_cmp);
        assert!(ratios[0] >= 0.9 && ratios[3999] <= 1.6);
        assert!((ratios[2000] - 1.2).abs() < 0.03, "median {}", ratios[2000]);
    }
}
