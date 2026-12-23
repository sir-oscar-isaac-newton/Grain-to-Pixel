//! Automatic film-base measurement: the film area is found first, then the rebate along its
//! border (docs/specification.md section 4.2, "Film base"; ADR 0024).
//!
//! 1. The image is cut into coarse cells. A cell is film when it is lit: not clipped, and brighter
//!    than a small share of the image's bright end. The film area is the largest connected group
//!    of such cells, so a carrier, the stray light through it, hot pixels and clipped bare light
//!    past the film edge are not film.
//! 2. From each of the four sides of that area, thin segments running along the side are
//!    measured. The brightest even segment of every block along the side counts, and the
//!    brightest level that enough blocks reach is that side's rebate.
//! 3. The base is the median of the brightest sides' segments. It must be about as bright as the
//!    brightest of the film, or it is not the rebate.
//!
//! Without a rebate the base is the bright end of the film area itself, with confidence 0. Every
//! measurement uses medians and percentiles, so a few specks of dust or hot pixels cannot move it.
//!
//! Clipping is judged on what the sensor recorded: a picture divided by a flat field comes with
//! that flat field's light ([`auto_film_base_lit`]).

use std::ops::Range;

use gtp_core::{AppError, ErrorCode, ImageF32};
use rayon::prelude::*;

use crate::film_base::{median, BaseEstimate};

/// An image whose shorter side is below this has no border to search; its base is a guess.
const MIN_SIDE: usize = 48;
/// About this many coarse cells lie along the shorter side.
const CELLS_SHORT: f32 = 128.0;
/// The smallest side of a coarse cell, in pixels.
const MIN_CELL: usize = 3;
/// A cell or segment whose three channels all reach this on the sensor is clipped bare light or hot
/// pixels.
const CLIP: f32 = 0.98;
/// The bright reference is this percentile of the brightest channel of the cells that can be film.
const REFERENCE_PERCENTILE: f32 = 99.0;
/// A cell is lit when its brightest channel is above this share of the bright reference.
const LIT_SHARE: f32 = 0.08;
/// A film area with a smaller share of all cells than this is too small to have its border searched.
const MIN_FILM_SHARE: f32 = 0.10;
/// A segment is the shorter side divided by this thick (across the side of the film) ...
const THICKNESS_DIVISOR: f32 = 500.0;
/// ... and at least this many pixels.
const MIN_THICKNESS: usize = 2;
/// A segment, and so a block, is the shorter side divided by this long (along the side) ...
const LENGTH_DIVISOR: f32 = 40.0;
/// ... and at least this many pixels.
const MIN_LENGTH: usize = 8;
/// The rebate is searched this far inwards from the film edge, as a share of the shorter side of
/// the film area's bounding box ...
const DEPTH_SHARE: f32 = 0.12;
/// ... and at least this many pixels.
const MIN_DEPTH: usize = 4;
/// A segment is even when the median absolute deviation of no channel exceeds this share of the
/// channel's median.
const EVEN_SPREAD: f32 = 0.08;
/// A block's brightest segment is pooled with even neighbours at most this many positions away ...
const POOL_REACH: usize = 3;
/// ... that reach this share of its brightness.
const POOL_SHARE: f32 = 0.98;
/// Blocks within this share below a level belong to it, and sides within it of the brightest side
/// are pooled.
const LEVEL_TOLERANCE: f32 = 0.06;
/// A side has a rebate level when at least this percentage of its blocks reach it ...
const SIDE_COVER_PERCENT: usize = 40;
/// ... and at least this many of them.
const MIN_SIDE_BLOCKS: usize = 3;
/// The film's bright end is this percentile of the brightness of its cells.
const FILM_PERCENTILE: f32 = 99.0;
/// A rebate may be at most this share darker than the film's bright end.
const BRIGHT_END_TOLERANCE: f32 = 0.05;
/// And in no channel more than this share darker than the film's bright end of that channel: a dark
/// even area can be bright in one channel only, which the mean does not show.
const CHANNEL_BRIGHT_END_TOLERANCE: f32 = 0.10;
/// A rebate whose segments spread this much counts as not even at all.
const SPREAD_LIMIT: f32 = 0.25;
/// A rebate this much brighter than the interior counts as fully separated from the picture.
const FULL_SEPARATION: f32 = 0.5;
/// A rebate along this share of a side counts fully.
const FULL_COVER: f32 = 0.8;
/// Without a rebate the base is this percentile of each channel over the film area.
const GUESS_PERCENTILE: f32 = 99.0;
/// The guess for a channel with nothing above 0: the image holds no light there to measure.
const NO_LIGHT_BASE: f32 = 1.0;

/// Measures the film base of a scan or camera capture.
///
/// Every RGB image gets an estimate, finite and above 0 in every channel: an image that is black,
/// not finite, tiny or flat too. The confidence is 0 when no rebate was found and the base is only
/// the bright end of the film; otherwise it combines how even the rebate is, how much brighter it
/// is than the interior of the film and how much of a side it runs along. The only error is an
/// image that does not have three channels.
pub fn auto_film_base(image: &ImageF32) -> Result<BaseEstimate, AppError> {
    auto_film_base_lit(image, None)
}

/// [`auto_film_base`] of a picture that was divided by a flat field. `light` is that flat field's
/// grid (3 channels, stretched over the picture): the share of the centre's light that reached each
/// place. A sample is clipped when its value times that share reaches the clip level in all three
/// channels, so clear film that the division lifted above 1 counts, and clipped bare light where the
/// light was not that of the centre does not. With `None` the values are judged as they are.
pub fn auto_film_base_lit(
    image: &ImageF32,
    light: Option<&ImageF32>,
) -> Result<BaseEstimate, AppError> {
    if image.channels != 3 || light.is_some_and(|l| l.channels != 3) {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Film-base measurement needs a 3-channel image.",
        )
        .with_details(format!(
            "{} channels, light {:?}",
            image.channels,
            light.map(|l| l.channels)
        )));
    }
    Ok(measure(&Picture::new(image, light)))
}

/// Read access to the pixels of an RGB image, in which a sample that is not finite counts as 0.
struct Picture<'a> {
    width: usize,
    height: usize,
    pixels: &'a [[f32; 3]],
    /// The flat field's grid the picture was divided by, if it was.
    light: Option<&'a ImageF32>,
}

impl<'a> Picture<'a> {
    fn new(image: &'a ImageF32, light: Option<&'a ImageF32>) -> Self {
        Self {
            width: image.width as usize,
            height: image.height as usize,
            pixels: image.data.as_chunks::<3>().0,
            light,
        }
    }

    /// Whether `rgb`, found at (`x`, `y`), is clipped: all three channels as the sensor recorded
    /// them reach [`CLIP`].
    fn is_clipped(&self, rgb: [f32; 3], x: usize, y: usize) -> bool {
        let share = self.light_at(x, y);
        darkest([0, 1, 2].map(|c| rgb[c] * share[c])) >= CLIP
    }

    /// The light the flat field holds for the pixel at (`x`, `y`), interpolated between the cells
    /// of its grid as the division was; 1 without one.
    fn light_at(&self, x: usize, y: usize) -> [f32; 3] {
        let Some(light) = self.light else {
            return [1.0; 3];
        };
        let (columns, rows) = (light.width as usize, light.height as usize);
        // The two cells a pixel lies between along one axis, and how far it is from the first.
        let between = |at: usize, length: usize, cells: usize| {
            let f = (at as f32 + 0.5) * cells as f32 / length as f32 - 0.5;
            let f = f.clamp(0.0, cells.saturating_sub(1) as f32);
            let low = f as usize;
            (low, (low + 1).min(cells.saturating_sub(1)), f.fract())
        };
        let (x0, x1, tx) = between(x, self.width, columns);
        let (y0, y1, ty) = between(y, self.height, rows);
        [0, 1, 2].map(|c| {
            let cell = |column: usize, row: usize| {
                let value = light.data.get((row * columns + column) * 3 + c);
                value.copied().filter(|v| v.is_finite()).unwrap_or(1.0)
            };
            let top = cell(x0, y0) * (1.0 - tx) + cell(x1, y0) * tx;
            let bottom = cell(x0, y1) * (1.0 - tx) + cell(x1, y1) * tx;
            top * (1.0 - ty) + bottom * ty
        })
    }

    /// The pixel at (`x`, `y`); black outside the image.
    fn pixel(&self, x: usize, y: usize) -> [f32; 3] {
        let at = y * self.width + x;
        let pixel = self.pixels.get(at).copied().unwrap_or_default();
        pixel.map(|v| if v.is_finite() { v } else { 0.0 })
    }
}

fn brightest(rgb: [f32; 3]) -> f32 {
    rgb[0].max(rgb[1]).max(rgb[2])
}

fn darkest(rgb: [f32; 3]) -> f32 {
    rgb[0].min(rgb[1]).min(rgb[2])
}

fn mean(rgb: [f32; 3]) -> f32 {
    (rgb[0] + rgb[1] + rgb[2]) / 3.0
}

/// The value at `percent` of `values`, interpolated between the two nearest ranks; reorders them.
/// 0 for an empty slice.
pub(crate) fn percentile(values: &mut [f32], percent: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let rank = f64::from(percent) / 100.0 * (values.len() - 1) as f64;
    let index = (rank.floor() as usize).min(values.len() - 1);
    let (_, &mut low, above) = values.select_nth_unstable_by(index, f32::total_cmp);
    let high = above.iter().copied().min_by(f32::total_cmp).unwrap_or(low);
    let part = (rank - index as f64) as f32;
    if part > 0.0 && high != low {
        low + (high - low) * part
    } else {
        low
    }
}

/// Per-channel median of `pixels`; 0 for none.
fn median_rgb(pixels: impl Iterator<Item = [f32; 3]> + Clone) -> [f32; 3] {
    [0, 1, 2].map(|c| {
        let mut values: Vec<f32> = pixels.clone().map(|p| p[c]).collect();
        median(&mut values).unwrap_or(0.0)
    })
}

/// The coarse cells of an image, each `side` x `side` pixels, by their per-channel median. Pixels
/// right of or below the last whole cell belong to none.
struct Cells {
    side: usize,
    columns: usize,
    medians: Vec<[f32; 3]>,
}

impl Cells {
    fn measure(picture: &Picture) -> Self {
        let short = picture.width.min(picture.height);
        let side = ((short as f32 / CELLS_SHORT).round() as usize).max(MIN_CELL);
        let (columns, rows) = (picture.width / side, picture.height / side);
        let medians = (0..columns * rows)
            .into_par_iter()
            .map_init(
                || Vec::with_capacity(side * side),
                |scratch, cell| {
                    let (x, y) = (cell % columns * side, cell / columns * side);
                    [0, 1, 2].map(|c| {
                        scratch.clear();
                        for row in y..y + side {
                            scratch.extend((x..x + side).map(|col| picture.pixel(col, row)[c]));
                        }
                        median(scratch).unwrap_or(0.0)
                    })
                },
            )
            .collect();
        Self {
            side,
            columns,
            medians,
        }
    }

    /// The pixel in the middle of `cell`.
    fn centre(&self, cell: usize) -> (usize, usize) {
        let half = self.side / 2;
        (
            cell % self.columns * self.side + half,
            cell / self.columns * self.side + half,
        )
    }

    /// Whether the pixel at (`x`, `y`) lies in a cell that `mask` selects.
    fn selects(&self, mask: &[bool], x: usize, y: usize) -> bool {
        let (column, row) = (x / self.side, y / self.side);
        column < self.columns && mask.get(row * self.columns + column) == Some(&true)
    }
}

/// The cells of the largest group of `mask` cells that are connected by their sides.
fn largest_component(mask: &[bool], columns: usize) -> Vec<bool> {
    let mut seen = vec![false; mask.len()];
    let mut largest: Vec<usize> = Vec::new();
    let mut component = Vec::new();
    let mut stack = Vec::new();
    for start in 0..mask.len() {
        if !mask[start] || seen[start] {
            continue;
        }
        seen[start] = true;
        stack.push(start);
        component.clear();
        while let Some(cell) = stack.pop() {
            component.push(cell);
            let column = cell % columns;
            let neighbours = [
                (column > 0).then(|| cell - 1),
                (column + 1 < columns).then(|| cell + 1),
                cell.checked_sub(columns),
                Some(cell + columns),
            ];
            for next in neighbours.into_iter().flatten() {
                if mask.get(next) == Some(&true) && !seen[next] {
                    seen[next] = true;
                    stack.push(next);
                }
            }
        }
        if component.len() > largest.len() {
            largest.clone_from(&component);
        }
    }
    let mut out = vec![false; mask.len()];
    for cell in largest {
        out[cell] = true;
    }
    out
}

/// The cells of `mask` that have no cell outside it within `reach` cells in any direction. The
/// edge of the grid is not outside.
fn erode(mask: &[bool], columns: usize, reach: usize) -> Vec<bool> {
    let rows = mask.len() / columns.max(1);
    // Summed-area table of the cells outside the mask.
    let stride = columns + 1;
    let mut outside = vec![0u32; stride * (rows + 1)];
    for row in 0..rows {
        let mut in_row = 0;
        for column in 0..columns {
            in_row += u32::from(!mask[row * columns + column]);
            outside[(row + 1) * stride + column + 1] = outside[row * stride + column + 1] + in_row;
        }
    }
    (0..mask.len())
        .map(|cell| {
            let (column, row) = (cell % columns, cell / columns);
            let (left, right) = (
                column.saturating_sub(reach),
                (column + reach + 1).min(columns),
            );
            let (top, bottom) = (row.saturating_sub(reach), (row + reach + 1).min(rows));
            let count = outside[bottom * stride + right] + outside[top * stride + left]
                - outside[top * stride + right]
                - outside[bottom * stride + left];
            mask[cell] && count == 0
        })
        .collect()
}

/// A side of the film area.
#[derive(Debug, Clone, Copy)]
enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

/// The image seen from one side: `u` runs inwards from that side and `v` along it.
#[derive(Clone, Copy)]
struct View<'a> {
    picture: &'a Picture<'a>,
    side: Side,
}

impl View<'_> {
    /// The pixels on this side that lie past the last whole cell: right of it or below it.
    fn past_last_cell(&self, cells: &Cells) -> usize {
        match self.side {
            Side::Right => self.picture.width % cells.side,
            Side::Bottom => self.picture.height % cells.side,
            Side::Left | Side::Top => 0,
        }
    }

    /// Size along `u`.
    fn depth(&self) -> usize {
        match self.side {
            Side::Left | Side::Right => self.picture.width,
            Side::Top | Side::Bottom => self.picture.height,
        }
    }

    /// Size along `v`.
    fn length(&self) -> usize {
        match self.side {
            Side::Left | Side::Right => self.picture.height,
            Side::Top | Side::Bottom => self.picture.width,
        }
    }

    /// The image coordinates of (`u`, `v`).
    fn at(&self, u: usize, v: usize) -> (usize, usize) {
        let (width, height) = (self.picture.width, self.picture.height);
        match self.side {
            Side::Left => (u, v),
            Side::Right => (width - 1 - u, v),
            Side::Top => (v, u),
            Side::Bottom => (v, height - 1 - u),
        }
    }
}

/// The sizes of the segments searched, in pixels.
#[derive(Clone, Copy)]
struct Search {
    thickness: usize,
    length: usize,
    depth: usize,
}

/// A thin strip of pixels along a side of the film.
struct Segment {
    rgb: [f32; 3],
    /// The largest median absolute deviation of a channel, as a share of its median.
    spread: f32,
    /// Clipped bare light or hot pixels, not film.
    clipped: bool,
}

impl Segment {
    fn is_even(&self) -> bool {
        self.spread <= EVEN_SPREAD && !self.clipped
    }
}

/// What one block of a side offers as rebate.
#[derive(Debug, Clone, Copy)]
struct Candidate {
    level: f32,
    rgb: [f32; 3],
    spread: f32,
}

/// The segments of one block, at every position from `across.start` to the last that still fits.
fn segments(
    view: View,
    along: Range<usize>,
    across: Range<usize>,
    thickness: usize,
) -> Vec<Segment> {
    let mut samples: [Vec<f32>; 3] = Default::default();
    (across.start..=across.end - thickness)
        .map(|start| {
            samples.iter_mut().for_each(Vec::clear);
            for v in along.clone() {
                for u in start..start + thickness {
                    let (x, y) = view.at(u, v);
                    for (channel, value) in samples.iter_mut().zip(view.picture.pixel(x, y)) {
                        channel.push(value);
                    }
                }
            }
            let mut rgb = [0.0; 3];
            let mut spread = 0.0f32;
            for (channel, out) in samples.iter_mut().zip(&mut rgb) {
                let middle = median(channel).unwrap_or(0.0);
                channel.iter_mut().for_each(|v| *v = (*v - middle).abs());
                let deviation = median(channel).unwrap_or(0.0);
                *out = middle;
                spread = spread.max(deviation / middle.max(1e-9));
            }
            let (x, y) = view.at(start + thickness / 2, (along.start + along.end) / 2);
            let clipped = view.picture.is_clipped(rgb, x, y);
            Segment {
                rgb,
                spread,
                clipped,
            }
        })
        .collect()
}

/// The brightest even segment of a block, pooled with its like neighbours; `None` when no segment
/// is even.
fn candidate(segments: &[Segment]) -> Option<Candidate> {
    let mut best: Option<(usize, f32)> = None;
    for (at, segment) in segments.iter().enumerate() {
        let level = mean(segment.rgb);
        if segment.is_even() && best.is_none_or(|(_, top)| level > top) {
            best = Some((at, level));
        }
    }
    let (at, top) = best?;
    let first = at.saturating_sub(POOL_REACH);
    let last = (at + POOL_REACH).min(segments.len() - 1);
    let near = segments[first..=last]
        .iter()
        .filter(|s| s.is_even() && mean(s.rgb) >= top * POOL_SHARE);
    let mut levels: Vec<f32> = near.clone().map(|s| mean(s.rgb)).collect();
    Some(Candidate {
        level: median(&mut levels)?,
        rgb: median_rgb(near.map(|s| s.rgb)),
        spread: segments[at].spread,
    })
}

/// The rebate seen along one side.
struct SideRebate {
    level: f32,
    candidates: Vec<Candidate>,
    /// The share of the side's blocks that reach the level.
    cover: f32,
}

/// The brightest level that enough of a side's blocks reach. `blocks` has one entry for every
/// block of the side that holds film, `None` for one without an even segment.
fn side_level(blocks: Vec<Option<Candidate>>) -> Option<SideRebate> {
    let count = blocks.len();
    let need = (count * SIDE_COVER_PERCENT)
        .div_ceil(100)
        .max(MIN_SIDE_BLOCKS);
    let mut candidates: Vec<Candidate> = blocks.into_iter().flatten().collect();
    candidates.sort_by(|a, b| b.level.total_cmp(&a.level));
    let reaches = |top: &Candidate, c: &Candidate| c.level >= top.level * (1.0 - LEVEL_TOLERANCE);
    let first = candidates
        .windows(need)
        .position(|w| reaches(&w[0], &w[need - 1]))?;
    let top = candidates[first];
    let reached: Vec<Candidate> = candidates[first..]
        .iter()
        .take_while(|c| reaches(&top, c))
        .copied()
        .collect();
    let mut levels: Vec<f32> = reached.iter().map(|c| c.level).collect();
    Some(SideRebate {
        level: median(&mut levels)?,
        cover: reached.len() as f32 / count as f32,
        candidates: reached,
    })
}

/// Searches one side of the film area: block by block, from a little outside the film edge to
/// `search.depth` inside it.
fn side_rebate(view: View, cells: &Cells, film: &[bool], search: Search) -> Option<SideRebate> {
    let Search {
        thickness,
        length,
        depth,
    } = search;
    let blocks: Vec<Option<Candidate>> = (0..view.length() / length)
        .into_par_iter()
        .filter_map(|block| {
            let along = block * length..(block + 1) * length;
            // The film edge of the block: the first position at least half of it is film.
            let edge = (0..view.depth()).find(|&u| {
                let on_film = along.clone().filter(|&v| {
                    let (x, y) = view.at(u, v);
                    cells.selects(film, x, y)
                });
                on_film.count() * 2 >= length
            })?;
            // The pixels past the last whole cell belong to none: where the film reaches that cell,
            // it may reach the image's edge too, and a thin rebate can lie entirely there.
            let from = if edge <= view.past_last_cell(cells) {
                0
            } else {
                edge.saturating_sub(2 * thickness)
            };
            let to = view.depth().min(edge + depth);
            (to >= from + thickness).then(|| candidate(&segments(view, along, from..to, thickness)))
        })
        .collect();
    side_level(blocks)
}

/// The rebate found around the film area.
struct Rebate {
    rgb: [f32; 3],
    spread: f32,
    cover: f32,
}

/// Pools the sides whose level is close to the brightest side's.
fn find_rebate(picture: &Picture, cells: &Cells, film: &[bool], search: Search) -> Option<Rebate> {
    let sides: Vec<SideRebate> = [Side::Left, Side::Right, Side::Top, Side::Bottom]
        .into_iter()
        .filter_map(|side| side_rebate(View { picture, side }, cells, film, search))
        .collect();
    let top = sides.iter().map(|s| s.level).max_by(f32::total_cmp)?;
    let bright = sides
        .iter()
        .filter(|s| s.level >= top * (1.0 - LEVEL_TOLERANCE));
    let candidates = bright.clone().flat_map(|s| &s.candidates);
    let mut spreads: Vec<f32> = candidates.clone().map(|c| c.spread).collect();
    Some(Rebate {
        rgb: median_rgb(candidates.map(|c| c.rgb)),
        spread: median(&mut spreads)?,
        cover: bright.map(|s| s.cover).fold(0.0, f32::max),
    })
}

/// The segment sizes for an image and its film area.
fn search_sizes(picture: &Picture, cells: &Cells, film: &[bool]) -> Search {
    let short = picture.width.min(picture.height) as f32;
    // The bounding box of the film area, in cells.
    let (mut left, mut right, mut top, mut bottom) = (usize::MAX, 0, usize::MAX, 0);
    for (cell, _) in film.iter().enumerate().filter(|(_, on)| **on) {
        let (column, row) = (cell % cells.columns, cell / cells.columns);
        (left, right) = (left.min(column), right.max(column + 1));
        (top, bottom) = (top.min(row), bottom.max(row + 1));
    }
    let film_short = right.saturating_sub(left).min(bottom.saturating_sub(top)) * cells.side;
    Search {
        thickness: ((short / THICKNESS_DIVISOR).round() as usize).max(MIN_THICKNESS),
        length: ((short / LENGTH_DIVISOR).round() as usize).max(MIN_LENGTH),
        depth: ((film_short as f32 * DEPTH_SHARE).round() as usize).max(MIN_DEPTH),
    }
}

/// The estimate from the rebate around the film area, or `None` when there is no rebate as bright
/// as the film's bright end.
fn from_rebate(picture: &Picture, cells: &Cells, film: &[bool]) -> Option<BaseEstimate> {
    let search = search_sizes(picture, cells, film);
    let rebate = find_rebate(picture, cells, film, search)?;
    let levels: Vec<f32> = cells.medians.iter().map(|m| mean(*m)).collect();
    let of = |mask: &[bool]| -> Vec<f32> {
        let selected = levels.iter().zip(mask).filter(|(_, on)| **on);
        selected.map(|(level, _)| *level).collect()
    };
    let bright_end = percentile(&mut of(film), FILM_PERCENTILE);
    let usable = rebate.rgb.iter().all(|v| v.is_finite() && *v > 0.0);
    if !usable || mean(rebate.rgb) < bright_end * (1.0 - BRIGHT_END_TOLERANCE) {
        return None;
    }
    let short_in_a_channel = (0..3).any(|c| {
        let selected = cells.medians.iter().zip(film).filter(|(_, on)| **on);
        let mut channel: Vec<f32> = selected.map(|(m, _)| m[c]).collect();
        let bright_end = percentile(&mut channel, FILM_PERCENTILE);
        rebate.rgb[c] < bright_end * (1.0 - CHANNEL_BRIGHT_END_TOLERANCE)
    });
    if short_in_a_channel {
        return None;
    }

    // The interior: the film without the depth the rebate was searched in.
    let interior = erode(film, cells.columns, (search.depth / cells.side).max(2));
    let mut inside = of(&interior);
    if inside.is_empty() {
        inside = of(film);
    }
    let inside = median(&mut inside)?;
    let separation = if inside > 0.0 {
        ((mean(rebate.rgb) / inside - 1.0) / FULL_SEPARATION).clamp(0.0, 1.0)
    } else {
        1.0
    };
    let evenness = 1.0 - (rebate.spread / SPREAD_LIMIT).clamp(0.0, 1.0);
    let cover = (rebate.cover / FULL_COVER).min(1.0);
    Some(BaseEstimate {
        rgb: rebate.rgb,
        confidence: (evenness * separation * cover).clamp(0.0, 1.0),
    })
}

/// The estimate without a rebate, with confidence 0: the bright end of each channel.
fn guess(mut channels: [Vec<f32>; 3]) -> BaseEstimate {
    let rgb = [0, 1, 2].map(|c| {
        let value = percentile(&mut channels[c], GUESS_PERCENTILE);
        if value.is_finite() && value > 0.0 {
            value
        } else {
            NO_LIGHT_BASE
        }
    });
    BaseEstimate {
        rgb,
        confidence: 0.0,
    }
}

/// Adds the channels of `pixel` to `channels`.
fn push(channels: &mut [Vec<f32>; 3], pixel: [f32; 3]) {
    for (channel, value) in channels.iter_mut().zip(pixel) {
        channel.push(value);
    }
}

/// [`guess`] over the pixels of the cells `mask` selects that are not clipped; over every pixel
/// when there is none.
fn guess_in(picture: &Picture, cells: &Cells, mask: &[bool]) -> BaseEstimate {
    let mut channels: [Vec<f32>; 3] = Default::default();
    for y in 0..picture.height {
        for x in 0..picture.width {
            if cells.selects(mask, x, y) {
                let pixel = picture.pixel(x, y);
                if !picture.is_clipped(pixel, x, y) {
                    push(&mut channels, pixel);
                }
            }
        }
    }
    if channels[0].is_empty() {
        return guess_all(picture);
    }
    guess(channels)
}

/// [`guess`] over every pixel of the image.
fn guess_all(picture: &Picture) -> BaseEstimate {
    let mut channels: [Vec<f32>; 3] = Default::default();
    for y in 0..picture.height {
        for x in 0..picture.width {
            push(&mut channels, picture.pixel(x, y));
        }
    }
    guess(channels)
}

fn measure(picture: &Picture) -> BaseEstimate {
    if picture.width.min(picture.height) < MIN_SIDE {
        return guess_all(picture);
    }
    let cells = Cells::measure(picture);
    let usable: Vec<bool> = cells
        .medians
        .iter()
        .enumerate()
        .map(|(cell, m)| {
            let (x, y) = cells.centre(cell);
            !picture.is_clipped(*m, x, y) && brightest(*m) > 0.0
        })
        .collect();
    let mut brights: Vec<f32> = cells
        .medians
        .iter()
        .zip(&usable)
        .filter(|(_, on)| **on)
        .map(|(m, _)| brightest(*m))
        .collect();
    if brights.is_empty() {
        return guess_in(picture, &cells, &vec![true; usable.len()]);
    }
    let lit_above = LIT_SHARE * percentile(&mut brights, REFERENCE_PERCENTILE);
    let lit: Vec<bool> = cells
        .medians
        .iter()
        .zip(&usable)
        .map(|(m, usable)| *usable && brightest(*m) > lit_above)
        .collect();
    let film = largest_component(&lit, cells.columns);
    let film_cells = film.iter().filter(|on| **on).count();
    if (film_cells as f32) < MIN_FILM_SHARE * film.len() as f32 {
        let mask = if lit.contains(&true) { &lit } else { &usable };
        return guess_in(picture, &cells, mask);
    }
    from_rebate(picture, &cells, &film).unwrap_or_else(|| guess_in(picture, &cells, &film))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::{auto_levels, invert, normalize};

    const COLOUR: [f32; 3] = [0.76, 0.475, 0.304];
    const BLACK_AND_WHITE: [f32; 3] = [0.59, 0.59, 0.59];

    /// A camera capture or a scan: an opaque carrier that lets some stray light through, the film
    /// inside its opening, and unexposed rebate round the picture.
    #[derive(Debug, Clone, Copy)]
    struct Shot {
        width: usize,
        height: usize,
        base: [f32; 3],
        /// Width of the carrier on every side, in pixels; 0 for a scanner frame.
        carrier: usize,
        /// The share of the film base the carrier lets through.
        stray: f32,
        /// Bare light, clipped, between the carrier and the film, in pixels.
        bare: usize,
        /// Unexposed film round the picture, in pixels; 0 for none.
        rebate: usize,
        /// One half-way pixel on each side of the rebate, as scaling an edge down leaves it.
        soft: bool,
        hot: bool,
        /// The upper part of the picture is a large area that lets much blue through.
        blue_area: bool,
    }

    impl Default for Shot {
        fn default() -> Self {
            Self {
                width: 600,
                height: 400,
                base: COLOUR,
                carrier: 48,
                stray: 0.03,
                bare: 0,
                rebate: 16,
                soft: false,
                hot: false,
                blue_area: false,
            }
        }
    }

    /// A fixed value in [0, 1) for a pair of numbers.
    fn hash(a: usize, b: usize) -> f32 {
        let mixed = (a as u64)
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .wrapping_add(b as u64)
            .wrapping_mul(0xBF58_476D_1CE4_E5B9);
        (mixed >> 40) as f32 / (1u64 << 24) as f32
    }

    impl Shot {
        /// Distance from the film edge to the picture, on every side.
        fn inset(&self) -> usize {
            match (self.rebate, self.soft) {
                (0, _) => 0,
                (rebate, true) => rebate + 2,
                (rebate, false) => rebate,
            }
        }

        /// The area of the picture.
        fn picture(&self) -> (Range<usize>, Range<usize>) {
            let margin = self.carrier + self.bare + self.inset();
            (margin..self.width - margin, margin..self.height - margin)
        }

        /// The transmittance of the picture at (`x`, `y`): patches of 12 pixels, each of its own
        /// density from 0.1 to 1.6, so no level runs along a side.
        fn scene(&self, x: usize, y: usize) -> [f32; 3] {
            let (_, rows) = self.picture();
            if self.blue_area && y < rows.start + rows.len() * 3 / 5 {
                return [0.9f32, 0.5, 0.12].map(|d| 10f32.powf(-d));
            }
            let density = 0.1 + 1.5 * hash(x / 12, y / 12);
            [density, density * 1.05, density * 1.1].map(|d| 10f32.powf(-d))
        }

        fn value(&self, x: usize, y: usize) -> [f32; 3] {
            // How far inside each edge of the image the pixel is.
            let inside = x.min(y).min(self.width - 1 - x).min(self.height - 1 - y);
            let film = self.carrier + self.bare;
            if inside < self.carrier {
                return self.base.map(|b| b * self.stray);
            }
            if inside < film {
                return [1.0; 3];
            }
            let depth = inside - film;
            let picture = || {
                let scene = self.scene(x, y);
                [0, 1, 2].map(|c| self.base[c] * scene[c])
            };
            if depth >= self.inset() {
                picture()
            } else if self.soft && depth == 0 {
                self.base.map(|b| b * (1.0 + self.stray) / 2.0)
            } else if self.soft && depth == self.inset() - 1 {
                let picture = picture();
                [0, 1, 2].map(|c| (self.base[c] + picture[c]) / 2.0)
            } else {
                self.base
            }
        }

        /// The shot, with 1% of noise.
        fn image(&self) -> ImageF32 {
            let mut data = Vec::with_capacity(self.width * self.height * 3);
            for y in 0..self.height {
                for x in 0..self.width {
                    let noise = 1.0 + 0.02 * (hash(y + 7919, x) - 0.5);
                    let hot = self.hot
                        && (hash(x, y + 104_729) < 0.001
                            || (hash(x / 3, y / 3 + 1_299_709) < 0.0005));
                    let value = self.value(x, y);
                    data.extend(value.map(|v| if hot { 1.0 } else { v * noise }));
                }
            }
            ImageF32::new(self.width as u32, self.height as u32, 3, data).unwrap()
        }

        fn measure(&self) -> (ImageF32, BaseEstimate) {
            let image = self.image();
            let estimate = auto_film_base(&image).unwrap();
            (image, estimate)
        }
    }

    fn assert_is_the_base(estimate: BaseEstimate, base: [f32; 3], context: &str) {
        for (got, want) in estimate.rgb.iter().zip(base) {
            assert!(
                (got / want - 1.0).abs() <= 0.01,
                "{context}: {:?} vs {base:?}",
                estimate.rgb
            );
        }
    }

    /// The base is a guess no brighter than the true one, and the picture converted with it and
    /// with levels fitted to it is not black.
    fn assert_is_a_safe_guess(shot: Shot, image: &ImageF32, estimate: BaseEstimate, context: &str) {
        assert_eq!(estimate.confidence, 0.0, "{context}: {estimate:?}");
        for (got, want) in estimate.rgb.iter().zip(shot.base) {
            assert!(
                *got > 0.2 * want && *got <= 1.01 * want,
                "{context}: {:?}",
                estimate.rgb
            );
        }
        let (columns, rows) = shot.picture();
        let mut data = Vec::new();
        for y in rows {
            let row = image.row(y as u32).unwrap();
            data.extend_from_slice(&row[columns.start * 3..columns.end * 3]);
        }
        let height = (data.len() / 3 / columns.len()) as u32;
        let mut picture = ImageF32::new(columns.len() as u32, height, 3, data).unwrap();
        normalize(&mut picture, estimate.rgb).unwrap();
        let levels = auto_levels(&picture, 0.5, 99.5).unwrap();
        invert(&mut picture, &levels).unwrap();
        let mut green: Vec<f32> = picture
            .data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p[1])
            .collect();
        let black = green.iter().filter(|v| **v == 0.0).count();
        assert!(black * 50 < green.len(), "{context}: {black} black pixels");
        let middle = percentile(&mut green, 50.0);
        assert!((0.1..0.9).contains(&middle), "{context}: median {middle}");
    }

    #[test]
    fn a_carrier_on_all_four_sides_is_not_film() {
        for stray in [0.0, 0.01, 0.03, 0.05] {
            for hot in [false, true] {
                for rebate in [16, 0] {
                    let shot = Shot {
                        stray,
                        hot,
                        rebate,
                        ..Shot::default()
                    };
                    let context = format!("stray {stray}, hot {hot}, rebate {rebate}");
                    let (image, estimate) = shot.measure();
                    if rebate > 0 {
                        assert_is_the_base(estimate, shot.base, &context);
                        assert!(estimate.confidence > 0.8, "{context}: {estimate:?}");
                    } else {
                        assert_is_a_safe_guess(shot, &image, estimate, &context);
                    }
                }
            }
        }
    }

    #[test]
    fn a_thin_soft_edged_rebate_is_found_on_a_preview_sized_capture() {
        for rebate in [2, 3] {
            // The carrier edge falls at different places in the coarse cells.
            for carrier in [128, 131, 133] {
                let shot = Shot {
                    width: 1600,
                    height: 1068,
                    carrier,
                    rebate,
                    soft: true,
                    ..Shot::default()
                };
                let context = format!("rebate {rebate}, carrier {carrier}");
                let (_, estimate) = shot.measure();
                assert_is_the_base(estimate, shot.base, &context);
                assert!(estimate.confidence > 0.5, "{context}: {estimate:?}");
            }
        }
    }

    #[test]
    fn clipped_bare_light_past_the_film_edge_is_not_film() {
        for bare in [10, 32] {
            for rebate in [16, 0] {
                let shot = Shot {
                    bare,
                    rebate,
                    ..Shot::default()
                };
                let context = format!("bare {bare}, rebate {rebate}");
                let (image, estimate) = shot.measure();
                if rebate > 0 {
                    assert_is_the_base(estimate, shot.base, &context);
                } else {
                    assert_is_a_safe_guess(shot, &image, estimate, &context);
                }
            }
        }
    }

    #[test]
    fn a_rebate_beside_a_large_blue_area_is_still_the_base() {
        let shot = Shot {
            blue_area: true,
            ..Shot::default()
        };
        let (_, estimate) = shot.measure();
        assert_is_the_base(estimate, shot.base, "blue area");
    }

    #[test]
    fn black_and_white_film_is_measured_like_colour_film() {
        for rebate in [16, 0] {
            let shot = Shot {
                base: BLACK_AND_WHITE,
                stray: 0.05,
                hot: true,
                rebate,
                ..Shot::default()
            };
            let (image, estimate) = shot.measure();
            if rebate > 0 {
                assert_is_the_base(estimate, shot.base, "black and white");
            } else {
                assert_is_a_safe_guess(shot, &image, estimate, "black and white");
            }
        }
    }

    #[test]
    fn a_scanner_frame_without_a_carrier_works_with_and_without_rebate() {
        for base in [COLOUR, BLACK_AND_WHITE] {
            for rebate in [16, 0] {
                let shot = Shot {
                    base,
                    carrier: 0,
                    rebate,
                    ..Shot::default()
                };
                let context = format!("base {base:?}, rebate {rebate}");
                let (image, estimate) = shot.measure();
                if rebate > 0 {
                    assert_is_the_base(estimate, shot.base, &context);
                    assert!(estimate.confidence > 0.8, "{context}: {estimate:?}");
                } else {
                    assert_is_a_safe_guess(shot, &image, estimate, &context);
                }
            }
        }
    }

    /// A flat field's grid with the same light everywhere.
    fn light(share: f32) -> ImageF32 {
        ImageF32::new(4, 3, 3, vec![share; 4 * 3 * 3]).unwrap()
    }

    #[test]
    fn clear_film_lifted_above_one_by_the_flat_field_is_the_base() {
        // Calibrated clear film reads 0.93 on the sensor; dividing by the light lifts it above 1.
        for value in [1.03, 1.09] {
            let shot = Shot {
                base: [value; 3],
                ..Shot::default()
            };
            let grid = light(0.93 / value);
            let estimate = auto_film_base_lit(&shot.image(), Some(&grid)).unwrap();
            assert_is_the_base(estimate, shot.base, &format!("clear film {value}"));
            assert!(estimate.confidence > 0.8, "{value}: {estimate:?}");
        }
    }

    #[test]
    fn clipped_bare_light_behind_a_flat_field_is_still_not_film() {
        // Above 1 the light is brighter than at the centre, and clipped light reads below 1.
        for share in [0.8, 1.1] {
            for rebate in [16, 0] {
                let shot = Shot {
                    bare: 32,
                    rebate,
                    ..Shot::default()
                };
                let mut image = shot.image();
                image.data.iter_mut().for_each(|v| *v /= share);
                let estimate = auto_film_base_lit(&image, Some(&light(share))).unwrap();
                let base = shot.base.map(|b| b / share);
                let context = format!("light {share}, rebate {rebate}");
                if rebate > 0 {
                    assert_is_the_base(estimate, base, &context);
                } else {
                    assert_eq!(estimate.confidence, 0.0, "{context}: {estimate:?}");
                    for (got, want) in estimate.rgb.iter().zip(base) {
                        assert!(*got <= 1.01 * want, "{context}: {estimate:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_light_that_is_not_three_channels_is_rejected() {
        let grid = ImageF32::zeros(4, 3, 1).unwrap();
        let error = auto_film_base_lit(&Shot::default().image(), Some(&grid)).unwrap_err();
        assert_eq!(error.code, ErrorCode::InvalidInput);
    }

    /// A scan without rebate whose picture brightens to the right in red and downwards in green,
    /// under a dense sky over its upper part. Red is even along the left side, which reads there
    /// as a rebate although green is many times too dark.
    #[test]
    fn a_dark_even_side_is_no_rebate_when_one_channel_is_far_below_the_film() {
        for sky in [0.4, 0.6] {
            let (width, height, carrier) = (600usize, 400usize, 48usize);
            let mut data = Vec::with_capacity(width * height * 3);
            for y in 0..height {
                for x in 0..width {
                    let inside = x.min(y).min(width - 1 - x).min(height - 1 - y);
                    let noise = 1.0 + 0.02 * (hash(y + 7919, x) - 0.5);
                    if inside < carrier {
                        data.extend(COLOUR.map(|b| b * 0.05 * noise));
                        continue;
                    }
                    let u = (x - carrier) as f32 / (width - 2 * carrier - 1) as f32;
                    let v = (y - carrier) as f32 / (height - 2 * carrier - 1) as f32;
                    let density = if v < sky {
                        [1.9, 2.1, 2.4]
                    } else {
                        [0.1 + 1.3 * u, 0.12 + 1.48 * v, 0.15 + 1.65 * (u + v) / 2.0]
                    };
                    data.extend([0, 1, 2].map(|c| COLOUR[c] * 10f32.powf(-density[c]) * noise));
                }
            }
            let image = ImageF32::new(width as u32, height as u32, 3, data).unwrap();
            let estimate = auto_film_base(&image).unwrap();
            assert_eq!(estimate.confidence, 0.0, "sky {sky}: {estimate:?}");
        }
    }

    #[test]
    fn a_thin_rebate_on_the_right_or_bottom_edge_is_found_past_the_last_whole_cell() {
        // Cells of 9 pixels leave 7 pixels over along the longer side of these sizes.
        for (width, height, right) in [(1600, 1200, true), (1600, 1190, true), (1200, 1600, false)]
        {
            for rebate in [2, 3, 4] {
                // Patches that are all lit, so the film area is one piece without a rebate.
                let mut data = Vec::with_capacity(width * height * 3);
                for y in 0..height {
                    for x in 0..width {
                        let from_edge = if right { width - 1 - x } else { height - 1 - y };
                        let density = if from_edge < rebate {
                            0.0
                        } else {
                            0.15 + 0.7 * hash(x / 12, y / 12)
                        };
                        let noise = 1.0 + 0.02 * (hash(y + 7919, x) - 0.5);
                        data.extend(COLOUR.map(|b| b * 10f32.powf(-density) * noise));
                    }
                }
                let image = ImageF32::new(width as u32, height as u32, 3, data).unwrap();
                let estimate = auto_film_base(&image).unwrap();
                let context = format!("{width}x{height}, rebate {rebate}");
                assert_is_the_base(estimate, COLOUR, &context);
                assert!(estimate.confidence > 0.5, "{context}: {estimate:?}");
            }
        }
    }

    #[test]
    fn a_film_area_too_small_to_have_a_border_gives_a_guess() {
        let mut data = vec![0.0; 200 * 150 * 3];
        for y in 0..20usize {
            let start = y * 200 * 3;
            data[start..start + 20 * 3].fill(0.4);
        }
        let image = ImageF32::new(200, 150, 3, data).unwrap();
        let estimate = auto_film_base(&image).unwrap();
        assert_eq!(estimate.confidence, 0.0);
        assert_eq!(estimate.rgb, [0.4; 3]);
    }

    #[test]
    fn percentiles_are_interpolated_between_ranks() {
        let mut values = [4.0, 1.0, 3.0, 2.0];
        assert_eq!(percentile(&mut values, 0.0), 1.0);
        assert_eq!(percentile(&mut values, 50.0), 2.5);
        assert_eq!(percentile(&mut values, 100.0), 4.0);
        assert_eq!(percentile(&mut [], 50.0), 0.0);
    }

    #[test]
    fn erosion_takes_off_the_cells_near_the_outside_but_not_at_the_grid_edge() {
        // 4 x 3 cells, the last column outside.
        let mask = [true, true, true, false].repeat(3);
        let inner = erode(&mask, 4, 1);
        assert_eq!(inner, [true, true, false, false].repeat(3));
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(96))]

        #[test]
        fn every_rgb_image_gets_a_usable_base(
            width in prop_oneof![1usize..8, 46usize..80],
            height in prop_oneof![1usize..8, 46usize..80],
            values in proptest::collection::vec(
                prop_oneof![0.0f32..1.2, Just(0.0f32), Just(1.0f32), proptest::num::f32::ANY],
                1..24,
            ),
            run in 1usize..900,
        ) {
            let data = (0..width * height * 3)
                .map(|i| values[(i / run + i % 3) % values.len()])
                .collect();
            let image = ImageF32::new(width as u32, height as u32, 3, data).unwrap();
            let estimate = auto_film_base(&image).unwrap();
            prop_assert!(estimate.rgb.iter().all(|v| v.is_finite() && *v > 0.0), "{estimate:?}");
            prop_assert!((0.0..=1.0).contains(&estimate.confidence), "{estimate:?}");
        }
    }
}
