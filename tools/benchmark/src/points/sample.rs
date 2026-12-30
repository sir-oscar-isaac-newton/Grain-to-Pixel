//! What is taken from one pair of files: the scan and Nikon Scan's positive of it, both averaged
//! over a common coarse grid, with what the app's own analysis says about the scan.

use std::sync::Arc;

use gtp_app::{
    analyze_with, build_proxy, render, BaseEstimate, FrameHint, PipelineInput, RenderTarget,
    PREVIEW_EDGE,
};
use gtp_core::recipe::Crop;
use gtp_core::{AppError, ErrorCode, FrameKind, ImageF32};
use gtp_io::Tiff16;
use serde::{Deserialize, Serialize};

use crate::points::align::{refine, Placement};
use crate::points::data::LEVEL_PERCENTILES;
use crate::points::model::{lab_d50, srgb_decode};
use crate::register::{box_downscale, luma, register_oriented, Plane};
use crate::report::{downscale_tiff, srgb_floats};

/// The share of the positive left out at each side: its edge, and room for the two scans being
/// framed a little differently.
pub const MARGIN: f64 = 0.05;
/// Cells along the longer side of the grid.
pub const CELLS_LONG: usize = 60;
/// A raw value from this up is clipped (65500 of 65535).
pub const CLIP_LEVEL: f32 = 65500.0 / 65535.0;
/// A cell with a larger share of clipped pixels than this is left out.
pub const CLIP_SHARE: f64 = 0.02;
/// A cell that the scan covers less than this much of is left out.
const COVERED_SHARE: f64 = 0.9;
/// The share of today's crop left out at each side when its densities are measured.
const LEVEL_INSET: f32 = 0.05;
/// The long edge of the render the positive is registered in.
const RENDER_EDGE: u32 = 1024;
/// The width the positive is registered at, and the long edge it is averaged from.
const REGISTER_WIDTH: usize = 512;
const REFINE_WIDTH: usize = 200;
const REFERENCE_EDGE: usize = 1500;

/// One cell: its place in the grid, the mean raw transmittance and Nikon Scan's colour.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SampleCell {
    pub at: [u16; 2],
    pub t: [f32; 3],
    pub lab: [f32; 3],
    /// How uneven the cell is: the standard deviation of the positive's encoded brightness in it.
    pub spread: f32,
}

/// What the app's analysis says with the film base of the frame's roll.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Today {
    pub base: [f32; 3],
    pub trusted: bool,
    pub black: [f32; 3],
    pub white: [f32; 3],
    /// Today's crop: left, top, width and height as fractions of the scan.
    pub crop: [f32; 4],
    /// `-log10` of the raw values at [`LEVEL_PERCENTILES`] over today's crop, per channel.
    pub levels: [Vec<f32>; 3],
}

/// The cells of a pair and where they came from.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Cells {
    pub cells: Vec<SampleCell>,
    pub total: u32,
    /// Left out for clipped raw values.
    pub clipped: u32,
    /// Left out for lying outside the scan.
    pub outside: u32,
}

/// Everything taken from the pixels of a pair, without what depends on the roll.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Measured {
    pub own_base: [f32; 3],
    pub own_confidence: f32,
    /// The registration's correlation; `None` when the pair could not be registered.
    pub score: Option<f32>,
    /// The correlation after the finer search.
    pub refined: Option<f32>,
    pub placement: Option<Placement>,
    pub grid: Cells,
}

impl Measured {
    pub fn own(&self) -> BaseEstimate {
        BaseEstimate {
            rgb: self.own_base,
            confidence: self.own_confidence,
        }
    }
}

fn input(
    proxy: &ImageF32,
    base: Option<[f32; 3]>,
    trusted: bool,
    kind: FrameKind,
) -> PipelineInput {
    PipelineInput {
        rgb: Arc::new(proxy.clone()),
        ir: None,
        film_base: base,
        film_base_trusted: trusted,
        light: None,
        full_long_edge: None,
        kind,
    }
}

/// The proxy the app's analysis works on.
pub fn proxy_of(scan: &ImageF32) -> Result<ImageF32, AppError> {
    build_proxy(scan, PREVIEW_EDGE)
}

/// The middle of a plane, [`MARGIN`] left out at each side.
fn inner(plane: &Plane) -> Plane {
    let (mx, my) = (
        (plane.w as f64 * MARGIN).round() as usize,
        (plane.h as f64 * MARGIN).round() as usize,
    );
    let (w, h) = (plane.w - 2 * mx, plane.h - 2 * my);
    let data = (my..my + h)
        .flat_map(|y| {
            plane.data[y * plane.w + mx..y * plane.w + mx + w]
                .iter()
                .copied()
        })
        .collect();
    Plane { w, h, data }
}

/// The positive as linear sRGB, averaged down to a long edge of at most `edge`.
fn linear_reference(tiff: &Tiff16, edge: usize) -> Result<ImageF32, AppError> {
    let channels = usize::from(tiff.channels);
    if channels < 3 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "A reference render needs three colour channels.",
        ));
    }
    let decode: Vec<f32> = (0..=u16::MAX)
        .map(|v| srgb_decode(f64::from(v) / 65_535.0) as f32)
        .collect();
    let (w, h) = (tiff.width as usize, tiff.height as usize);
    let step = w.max(h).div_ceil(edge).max(1);
    let (out_w, out_h) = (w / step, h / step);
    let mut data = Vec::with_capacity(out_w * out_h * 3);
    for oy in 0..out_h {
        let mut sums = vec![[0.0f32; 3]; out_w];
        for y in oy * step..(oy + 1) * step {
            let row = &tiff.data[y * w * channels..(y + 1) * w * channels];
            for (sum, pixels) in sums.iter_mut().zip(row.chunks_exact(step * channels)) {
                for pixel in pixels.chunks_exact(channels) {
                    for (s, v) in sum.iter_mut().zip(pixel) {
                        *s += decode[usize::from(*v)];
                    }
                }
            }
        }
        let count = (step * step) as f32;
        data.extend(sums.iter().flat_map(|s| s.map(|v| v / count)));
    }
    ImageF32::new(out_w as u32, out_h as u32, 3, data)
}

/// The grid for a compared part of `w` x `h` pixels.
fn grid_size(w: f64, h: f64) -> (usize, usize) {
    let short = |a: f64, b: f64| ((CELLS_LONG as f64 * a / b).round() as usize).max(1);
    if w >= h {
        (CELLS_LONG, short(h, w))
    } else {
        (short(w, h), CELLS_LONG)
    }
}

/// The standard deviation of `n` values from their sum and the sum of their squares.
fn deviation((sum, squares): (f64, f64), n: u64) -> f64 {
    let n = n.max(1) as f64;
    (squares / n - (sum / n).powi(2)).max(0.0).sqrt()
}

/// Averages the scan and the positive (`reference`, linear sRGB, already turned) over the grid.
pub fn average_cells(
    scan: &ImageF32,
    reference: &ImageF32,
    placement: &Placement,
) -> Result<Cells, AppError> {
    if scan.channels != 3 || reference.channels != 3 {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Cells need two 3-channel images.",
        ));
    }
    let (rw, rh) = (reference.width as usize, reference.height as usize);
    let inner_share = 1.0 - 2.0 * MARGIN;
    let (cols, rows) = grid_size(rw as f64 * inner_share, rh as f64 * inner_share);
    let index = |u: f64, v: f64| {
        ((0.0..1.0).contains(&u) && (0.0..1.0).contains(&v))
            .then(|| (v * rows as f64) as usize * cols + (u * cols as f64) as usize)
    };

    let mut nikon = vec![([0.0f64; 3], 0u64); cols * rows];
    let mut moments = vec![(0.0f64, 0.0f64); cols * rows];
    for (i, pixel) in reference.data.as_chunks::<3>().0.iter().enumerate() {
        let u = (((i % rw) as f64 + 0.5) / rw as f64 - MARGIN) / inner_share;
        let v = (((i / rw) as f64 + 0.5) / rh as f64 - MARGIN) / inner_share;
        if let Some(cell) = index(u, v) {
            for (sum, value) in nikon[cell].0.iter_mut().zip(pixel) {
                *sum += f64::from(*value);
            }
            nikon[cell].1 += 1;
            let luma = f64::from((pixel[0] + pixel[1] + pixel[2]) / 3.0)
                .max(0.0)
                .powf(1.0 / 2.2);
            moments[cell].0 += luma;
            moments[cell].1 += luma * luma;
        }
    }

    let (sw, sh) = (scan.width as usize, scan.height as usize);
    let (swf, shf) = (sw as f64, sh as f64);
    let corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
        .map(|(u, v)| placement.map(u, v, swf, shf));
    let bound = |pick: fn((f64, f64)) -> f64, size: usize| {
        let low = corners.iter().map(|c| pick(*c)).fold(f64::MAX, f64::min);
        let high = corners.iter().map(|c| pick(*c)).fold(f64::MIN, f64::max);
        (low.floor().max(0.0) as usize)..(high.ceil().max(0.0) as usize).min(size)
    };
    let mut raw = vec![([0.0f64; 3], 0u64, 0u64); cols * rows];
    let pixels = scan.data.as_chunks::<3>().0;
    let columns = bound(|c| c.0, sw);
    for y in bound(|c| c.1, sh) {
        for x in columns.clone() {
            let (u, v) = placement.unmap(x as f64 + 0.5, y as f64 + 0.5, swf, shf);
            let Some(cell) = index(u, v) else {
                continue;
            };
            let pixel = pixels[y * sw + x];
            let cell = &mut raw[cell];
            for (sum, value) in cell.0.iter_mut().zip(pixel) {
                *sum += f64::from(value);
            }
            cell.1 += 1;
            cell.2 += u64::from(pixel.iter().any(|v| *v >= CLIP_LEVEL));
        }
    }

    // How many scan pixels a whole cell holds.
    let full = (placement.w * swf / cols as f64) * (placement.h * shf / rows as f64);
    let mut out = Cells {
        total: (cols * rows) as u32,
        ..Cells::default()
    };
    for (i, ((sum, count, clipped), (reference, n))) in raw.iter().zip(&nikon).enumerate() {
        if *n == 0 || (*count as f64) < COVERED_SHARE * full {
            out.outside += 1;
        } else if *clipped as f64 > CLIP_SHARE * *count as f64 {
            out.clipped += 1;
        } else {
            let lab = lab_d50(std::array::from_fn(|c| reference[c] / *n as f64));
            out.cells.push(SampleCell {
                at: [(i % cols) as u16, (i / cols) as u16],
                t: std::array::from_fn(|c| (sum[c] / *count as f64) as f32),
                lab: lab.map(|v| v as f32),
                spread: deviation(moments[i], *n) as f32,
            });
        }
    }
    Ok(out)
}

/// Takes from a scan and its positive what does not depend on the roll: the frame's own film
/// base, where the positive lies and the cells.
pub fn measure(
    scan: &ImageF32,
    proxy: &ImageF32,
    reference: &Tiff16,
    kind: FrameKind,
    hint: Option<FrameHint>,
) -> Result<Measured, AppError> {
    // The app's analysis with the frame's own base; its render over the whole scan is what the
    // positive is registered in, as the report does.
    let analysis = analyze_with(&input(proxy, None, false, kind), hint)?;
    let mut recipe = analysis.auto_recipe.clone();
    recipe.geometry.crop = Crop::default();
    let full = luma(&srgb_floats(&render(
        &input(proxy, Some(analysis.base.rgb), false, kind),
        &recipe,
        RenderTarget::Preview {
            max_edge: RENDER_EDGE,
        },
    )?)?);
    let small = inner(&luma(&downscale_tiff(reference, REGISTER_WIDTH)?));
    let found = register_oriented(&full, &small);
    let mut measured = Measured {
        own_base: analysis.base.rgb,
        own_confidence: analysis.base.confidence,
        score: found.map(|(f, _)| f.score),
        refined: None,
        placement: None,
        grid: Cells::default(),
    };
    let Some((registration, orientation)) = found else {
        return Ok(measured);
    };
    let turned = box_downscale(&orientation.apply_plane(&small), REFINE_WIDTH);
    let (placement, score) = refine(
        &full,
        &turned,
        Placement::new(registration.window, orientation),
    );
    let linear = orientation.apply_image(&linear_reference(reference, REFERENCE_EDGE)?)?;
    measured.refined = Some(score as f32);
    measured.grid = average_cells(scan, &linear, &placement)?;
    measured.placement = Some(placement);
    Ok(measured)
}

/// The densities of the raw values at [`LEVEL_PERCENTILES`] over `crop` (a little inset), leaving
/// out clear scanner light when the base can be relied on (as the app's levels do, ADR 0028).
fn levels(proxy: &ImageF32, crop: &Crop, base: [f32; 3], trusted: bool) -> [Vec<f32>; 3] {
    let (w, h) = (proxy.width as usize, proxy.height as usize);
    let span = |start: f32, size: f32, length: usize| {
        let from = ((start + size * LEVEL_INSET) * length as f32).max(0.0) as usize;
        let to = ((start + size * (1.0 - LEVEL_INSET)) * length as f32) as usize;
        from.min(length.saturating_sub(1))..to.clamp(from + 1, length)
    };
    let mut values: [Vec<f32>; 3] = Default::default();
    let pixels = proxy.data.as_chunks::<3>().0;
    let columns = span(crop.x, crop.w, w);
    for y in span(crop.y, crop.h, h) {
        for pixel in &pixels[y * w + columns.start..y * w + columns.end] {
            let clear = trusted
                && pixel.iter().all(|v| *v >= 0.9)
                && pixel.iter().zip(base).any(|(v, b)| *v > 1.4 * b);
            if !clear {
                for (list, v) in values.iter_mut().zip(pixel) {
                    list.push(-v.max(1e-6).log10());
                }
            }
        }
    }
    values.map(|mut list| {
        list.sort_unstable_by(f32::total_cmp);
        LEVEL_PERCENTILES
            .iter()
            .map(|p| {
                let rank = (list.len() as f64 * f64::from(*p) / 100.0).ceil() as usize;
                list.get(rank.saturating_sub(1).min(list.len().saturating_sub(1)))
                    .copied()
                    .unwrap_or(0.0)
            })
            .collect()
    })
}

/// Today's points and crop for a frame whose roll has `base`.
pub fn today(
    proxy: &ImageF32,
    base: BaseEstimate,
    trusted: bool,
    kind: FrameKind,
    hint: Option<FrameHint>,
) -> Result<Today, AppError> {
    let analysis = analyze_with(&input(proxy, Some(base.rgb), trusted, kind), hint)?;
    let recipe = analysis.auto_recipe;
    let crop = recipe.geometry.crop;
    Ok(Today {
        base: base.rgb,
        trusted,
        black: recipe.invert.black,
        white: recipe.invert.white,
        crop: [crop.x, crop.y, crop.w, crop.h],
        levels: levels(proxy, &crop, base.rgb, trusted),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [f32; 3]) -> ImageF32 {
        let data = (0..w * h).flat_map(|i| pixel(i % w, i / w)).collect();
        ImageF32::new(w, h, 3, data).unwrap()
    }

    fn whole() -> Placement {
        Placement {
            quarter_turns: 0,
            mirrored: false,
            cx: 0.5,
            cy: 0.5,
            w: 0.9,
            h: 0.9,
            angle: 0.0,
        }
    }

    #[test]
    fn cells_average_both_pictures_and_leave_out_clipped_ones() {
        // Red is clipped in the left quarter of the scan.
        let scan = flat(600, 400, |x, _| {
            if x < 150 {
                [1.0, 0.4, 0.2]
            } else {
                [0.5, 0.4, 0.2]
            }
        });
        let reference = flat(600, 400, |_, _| [0.18, 0.18, 0.18]);
        let cells = average_cells(&scan, &reference, &whole()).unwrap();
        assert_eq!(cells.total, 60 * 40);
        assert_eq!(cells.outside, 0);
        // The compared part starts at 5 % of the scan and is 90 % wide: (150 - 30) / 540 of
        // the 60 columns are clipped, the one across the edge included.
        assert_eq!(cells.clipped, 14 * 40);
        assert_eq!(cells.cells.len(), (60 - 14) * 40);
        let cell = cells.cells[5];
        assert_eq!(cell.t, [0.5, 0.4, 0.2]);
        assert!((cell.lab[0] - 49.5).abs() < 0.1 && cell.lab[1].abs() < 0.01);
        assert!(cell.spread < 1e-3, "a flat picture: {}", cell.spread);
    }

    #[test]
    fn cells_outside_the_scan_are_counted_not_used() {
        let scan = flat(300, 200, |_, _| [0.5, 0.4, 0.2]);
        let reference = flat(300, 200, |_, _| [0.2; 3]);
        let shifted = Placement { cx: 0.8, ..whole() };
        let cells = average_cells(&scan, &reference, &shifted).unwrap();
        assert!(cells.outside > 0);
        assert_eq!(cells.cells.len() as u32 + cells.outside, cells.total);
    }

    #[test]
    fn levels_are_the_percentiles_of_the_crop_without_clear_light() {
        let proxy = flat(200, 100, |x, _| {
            if x < 100 {
                [0.1, 0.01, 0.001]
            } else {
                [1.0, 1.0, 1.0]
            }
        });
        let crop = Crop::default();
        let with = levels(&proxy, &crop, [0.5, 0.5, 0.5], false);
        let without = levels(&proxy, &crop, [0.5, 0.5, 0.5], true);
        assert_eq!(with[0].len(), LEVEL_PERCENTILES.len());
        assert!(with[0][1] < 0.01, "half of it is bare light");
        assert!((without[0][1] - 1.0).abs() < 1e-5);
        assert!((without[2][7] - 3.0).abs() < 1e-5);
    }
}
