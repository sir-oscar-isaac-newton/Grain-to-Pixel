//! Where Nikon Scan's positive lies in a scan: the report's registration (position and scale),
//! then a small search that also allows a little rotation and a different scale across and down,
//! which the grid of cells needs since the two were scanned separately.

use serde::{Deserialize, Serialize};

use crate::register::{Orientation, Plane, Window};

/// Where the compared part of the positive lies in the scan.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Placement {
    /// How the positive is turned to lie as the scan does (see [`Orientation`]).
    pub quarter_turns: u8,
    pub mirrored: bool,
    /// The centre and size as fractions of the scan.
    pub cx: f64,
    pub cy: f64,
    pub w: f64,
    pub h: f64,
    /// Radians, in the scan's pixels.
    pub angle: f64,
}

impl Placement {
    pub fn new(window: Window, orientation: Orientation) -> Self {
        Self {
            quarter_turns: orientation.quarter_turns,
            mirrored: orientation.mirrored,
            cx: f64::from(window.x + window.w / 2.0),
            cy: f64::from(window.y + window.h / 2.0),
            w: f64::from(window.w),
            h: f64::from(window.h),
            angle: 0.0,
        }
    }

    pub fn orientation(&self) -> Orientation {
        Orientation {
            quarter_turns: self.quarter_turns,
            mirrored: self.mirrored,
        }
    }

    /// The pixel of a `sw` x `sh` copy of the scan at (`u`, `v`), fractions of the turned
    /// compared part.
    pub fn map(&self, u: f64, v: f64, sw: f64, sh: f64) -> (f64, f64) {
        let (sin, cos) = self.angle.sin_cos();
        let (x, y) = ((u - 0.5) * self.w * sw, (v - 0.5) * self.h * sh);
        (
            self.cx * sw + cos * x - sin * y,
            self.cy * sh + sin * x + cos * y,
        )
    }

    /// The inverse of [`Placement::map`].
    pub fn unmap(&self, x: f64, y: f64, sw: f64, sh: f64) -> (f64, f64) {
        let (sin, cos) = self.angle.sin_cos();
        let (dx, dy) = (x - self.cx * sw, y - self.cy * sh);
        (
            (cos * dx + sin * dy) / (self.w * sw) + 0.5,
            (cos * dy - sin * dx) / (self.h * sh) + 0.5,
        )
    }

    fn moved(&self, which: usize, by: f64) -> Self {
        let mut p = *self;
        *[&mut p.cx, &mut p.cy, &mut p.w, &mut p.h, &mut p.angle][which] += by;
        p
    }
}

/// Bilinear sample at a position in pixel units (pixel centres at +0.5), clamped at the edges.
pub fn bilinear(
    data: &[f32],
    w: usize,
    h: usize,
    channels: usize,
    c: usize,
    x: f64,
    y: f64,
) -> f32 {
    let (fx, fy) = (
        (x - 0.5).clamp(0.0, (w - 1) as f64),
        (y - 0.5).clamp(0.0, (h - 1) as f64),
    );
    let (x0, y0) = (fx as usize, fy as usize);
    let (x1, y1) = ((x0 + 1).min(w - 1), (y0 + 1).min(h - 1));
    let (tx, ty) = ((fx - x0 as f64) as f32, (fy - y0 as f64) as f32);
    let at = |x: usize, y: usize| data[(y * w + x) * channels + c];
    let top = at(x0, y0) * (1.0 - tx) + at(x1, y0) * tx;
    let bottom = at(x0, y1) * (1.0 - tx) + at(x1, y1) * tx;
    top * (1.0 - ty) + bottom * ty
}

/// The normalized cross-correlation of `reference` with `source` sampled at `placement`.
pub fn correlation(source: &Plane, reference: &Plane, placement: &Placement) -> f64 {
    let n = (reference.w * reference.h) as f64;
    let (mut a_sum, mut aa, mut b_sum, mut bb, mut ab) = (0.0, 0.0, 0.0, 0.0, 0.0);
    for j in 0..reference.h {
        for i in 0..reference.w {
            let (x, y) = placement.map(
                (i as f64 + 0.5) / reference.w as f64,
                (j as f64 + 0.5) / reference.h as f64,
                source.w as f64,
                source.h as f64,
            );
            let a = f64::from(bilinear(&source.data, source.w, source.h, 1, 0, x, y));
            let b = f64::from(reference.data[j * reference.w + i]);
            a_sum += a;
            aa += a * a;
            b_sum += b;
            bb += b * b;
            ab += a * b;
        }
    }
    let spread = ((aa - a_sum * a_sum / n) * (bb - b_sum * b_sum / n)).sqrt();
    if spread > 1e-12 {
        (ab - a_sum * b_sum / n) / spread
    } else {
        0.0
    }
}

/// The first steps of the search: centre, size (fractions) and angle (radians).
const STEPS: [f64; 5] = [0.004, 0.004, 0.008, 0.008, 0.006];
/// The search stops when its steps have shrunk to this share of the first ones.
const SMALLEST: f64 = 1.0 / 16.0;

/// Moves `start` to the nearest best correlation; returns it with that correlation.
pub fn refine(source: &Plane, reference: &Plane, start: Placement) -> (Placement, f64) {
    let mut best = (start, correlation(source, reference, &start));
    let mut scale = 1.0;
    let mut rounds = 0;
    while scale >= SMALLEST && rounds < 80 {
        rounds += 1;
        let mut improved = false;
        for (which, step) in STEPS.iter().enumerate() {
            for sign in [1.0, -1.0] {
                let next = best.0.moved(which, sign * step * scale);
                let score = correlation(source, reference, &next);
                if score > best.1 {
                    best = (next, score);
                    improved = true;
                    break;
                }
            }
        }
        if !improved {
            scale /= 2.0;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_and_unmapping_are_inverse() {
        let p = Placement {
            quarter_turns: 1,
            mirrored: false,
            cx: 0.48,
            cy: 0.52,
            w: 0.9,
            h: 0.85,
            angle: 0.03,
        };
        let (x, y) = p.map(0.2, 0.7, 300.0, 200.0);
        let (u, v) = p.unmap(x, y, 300.0, 200.0);
        assert!((u - 0.2).abs() < 1e-12 && (v - 0.7).abs() < 1e-12);
    }

    #[test]
    fn a_turned_and_shifted_crop_is_found_again() {
        let (w, h) = (160usize, 200usize);
        let picture = |x: f64, y: f64| {
            (0.5 + 0.3 * (x / 9.0).sin() * (y / 13.0).cos() + 0.2 * ((x + 2.0 * y) / 17.0).sin())
                as f32
        };
        let source = Plane {
            w,
            h,
            data: (0..w * h)
                .map(|i| picture((i % w) as f64 + 0.5, (i / w) as f64 + 0.5))
                .collect(),
        };
        let want = Placement {
            quarter_turns: 0,
            mirrored: false,
            cx: 0.51,
            cy: 0.49,
            w: 0.8,
            h: 0.82,
            angle: 0.012,
        };
        let (rw, rh) = (64usize, 80usize);
        let reference = Plane {
            w: rw,
            h: rh,
            data: (0..rw * rh)
                .map(|i| {
                    let (x, y) = want.map(
                        ((i % rw) as f64 + 0.5) / rw as f64,
                        ((i / rw) as f64 + 0.5) / rh as f64,
                        w as f64,
                        h as f64,
                    );
                    picture(x, y)
                })
                .collect(),
        };
        let start = Placement {
            cx: 0.5,
            cy: 0.5,
            w: 0.81,
            h: 0.81,
            angle: 0.0,
            ..want
        };
        let (got, score) = refine(&source, &reference, start);
        assert!(score > 0.999, "{score}");
        assert!((got.cx - want.cx).abs() < 0.003 && (got.cy - want.cy).abs() < 0.003);
        assert!((got.angle - want.angle).abs() < 0.004, "{got:?}");
    }
}
