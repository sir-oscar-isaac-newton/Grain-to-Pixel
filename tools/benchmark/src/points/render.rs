//! For the eye: each scored frame as today's points render it (with their learned shift and
//! scale, the "today" of the pass mark), as the best rule's points render it (both through the curve and matrix learned without its stock), and Nikon Scan's positive,
//! side by side, over the same part of the picture and upright as Nikon Scan wrote it.

use std::path::Path;

use gtp_core::recipe::OutputSpace;
use gtp_core::{AppError, ImageF32};
use gtp_io::{encode_tiff16, read_tiff16_single_strip, Limits};

use crate::manifest::Pair;
use crate::points::align::{bilinear, Placement};
use crate::points::model::{density, srgb_encode, Model, Points};
use crate::points::sample::MARGIN;
use crate::report::{downscale_tiff, load_frame, srgb_to_linear_rec2020};

/// The long edge of each picture.
const EDGE: usize = 700;
/// The scan is shrunk by this before it is sampled.
const SHRINK: usize = 4;

/// The scan averaged down by [`SHRINK`].
fn shrink(scan: &ImageF32) -> Result<ImageF32, AppError> {
    let (w, h) = (scan.width as usize, scan.height as usize);
    let (out_w, out_h) = (w / SHRINK, h / SHRINK);
    let mut data = vec![0.0f32; out_w * out_h * 3];
    for y in 0..out_h * SHRINK {
        for x in 0..out_w * SHRINK {
            let from = (y * w + x) * 3;
            let to = ((y / SHRINK) * out_w + x / SHRINK) * 3;
            for c in 0..3 {
                data[to + c] += scan.data[from + c] / (SHRINK * SHRINK) as f32;
            }
        }
    }
    ImageF32::new(out_w as u32, out_h as u32, 3, data)
}

/// A file name from a pair's name.
pub fn file_name(name: &str) -> String {
    let safe: String = name
        .chars()
        .map(|c| if "/\\:*?\"<>|".contains(c) { '-' } else { c })
        .collect();
    format!("{safe}.tif")
}

/// The models' points one frame is rendered with.
pub struct Look<'a> {
    pub model: &'a Model,
    pub today: Points,
    pub rule: Points,
}

/// Where the upright point (`a`, `b`) of the positive (fractions) lies in the turned one that the
/// placement maps: mirrored first, then turned clockwise, as [`crate::register::Orientation`] does.
pub fn turned(placement: &Placement, a: f64, b: f64) -> (f64, f64) {
    let a = if placement.mirrored { 1.0 - a } else { a };
    match placement.quarter_turns % 4 {
        1 => (1.0 - b, a),
        2 => (1.0 - a, 1.0 - b),
        3 => (b, 1.0 - a),
        _ => (a, b),
    }
}

/// Writes the three pictures of one frame.
pub fn frame(
    path: &Path,
    pair: &Pair,
    placement: &Placement,
    base: [f32; 3],
    look: &Look,
) -> Result<(), AppError> {
    let scan = shrink(&load_frame(pair, None)?)?;
    let tiff = read_tiff16_single_strip(&pair.reference, &Limits::default())?;
    let nikon = downscale_tiff(&tiff, (tiff.width as usize).min(2 * EDGE))?;
    drop(tiff);
    let (nw, nh) = (nikon.width as usize, nikon.height as usize);
    let inner = 1.0 - 2.0 * MARGIN;
    let (full_w, full_h) = (nw as f64 * inner, nh as f64 * inner);
    let scale = EDGE as f64 / full_w.max(full_h);
    let (w, h) = (
        ((full_w * scale).round() as usize).max(1),
        ((full_h * scale).round() as usize).max(1),
    );
    let (sw, sh) = (scan.width as usize, scan.height as usize);
    let mut data = vec![0.0f32; w * 3 * h * 3];
    for y in 0..h {
        for x in 0..w {
            let (a, b) = ((x as f64 + 0.5) / w as f64, (y as f64 + 0.5) / h as f64);
            let (u, v) = turned(placement, MARGIN + a * inner, MARGIN + b * inner);
            // The placement maps fractions of the compared (inner) part.
            let (px, py) = placement.map(
                (u - MARGIN) / inner,
                (v - MARGIN) / inner,
                sw as f64,
                sh as f64,
            );
            let sample: [f32; 3] =
                std::array::from_fn(|c| bilinear(&scan.data, sw, sh, 3, c, px, py));
            let d: [f64; 3] = std::array::from_fn(|c| density(sample[c], base[c]));
            for (panel, points) in [look.today, look.rule].iter().enumerate() {
                let linear = look.model.linear(d, points, 1.0);
                let encoded: [f32; 3] = linear.map(|v| srgb_encode(v) as f32);
                let at = (y * w * 3 + panel * w + x) * 3;
                data[at..at + 3].copy_from_slice(&srgb_to_linear_rec2020(encoded));
            }
            let theirs: [f32; 3] = std::array::from_fn(|c| {
                let (nx, ny) = (
                    (MARGIN + a * inner) * nw as f64,
                    (MARGIN + b * inner) * nh as f64,
                );
                bilinear(&nikon.data, nw, nh, 3, c, nx, ny)
            });
            let at = (y * w * 3 + 2 * w + x) * 3;
            data[at..at + 3].copy_from_slice(&srgb_to_linear_rec2020(theirs));
        }
    }
    let image = ImageF32::new((w * 3) as u32, h as u32, 3, data)?;
    encode_tiff16(&image, OutputSpace::Srgb, path, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::register::{Orientation, Plane};

    #[test]
    fn upright_points_are_found_in_the_turned_picture() {
        // A 5 x 3 picture with a different number in every pixel.
        let upright = Plane {
            w: 5,
            h: 3,
            data: (0..15).map(|v| v as f32).collect(),
        };
        for orientation in Orientation::ALL {
            let lying = orientation.apply_plane(&upright);
            let placement = Placement {
                quarter_turns: orientation.quarter_turns,
                mirrored: orientation.mirrored,
                cx: 0.5,
                cy: 0.5,
                w: 1.0,
                h: 1.0,
                angle: 0.0,
            };
            for y in 0..3 {
                for x in 0..5 {
                    let (u, v) = turned(&placement, (x as f64 + 0.5) / 5.0, (y as f64 + 0.5) / 3.0);
                    let (i, j) = ((u * lying.w as f64) as usize, (v * lying.h as f64) as usize);
                    assert_eq!(
                        lying.data[j * lying.w + i],
                        upright.data[y * 5 + x],
                        "{orientation:?} at {x} {y}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_pair_name_with_slashes_is_a_file_name() {
        assert_eq!(file_name("250D / A 0001"), "250D - A 0001.tif");
    }
}
