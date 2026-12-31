//! The unlit film carrier along the sides of a camera capture (docs/specification.md section 4.2,
//! "Auto levels"; ADR 0025).
//!
//! A carrier left in the crop is the densest thing in the picture, so it would set the white point.
//! A dense sky can be just as dense, so darkness alone does not tell them apart. A carrier is a
//! straight dark band along a side of the crop, with a like band along the opposite side:
//!
//! 1. The crop is cut into coarse cells. A cell's level is the density of the brightest channel of
//!    its median, above the crop's bright end, so the film base in use, right or wrong, does not
//!    change the answer.
//! 2. From each side, every line of cells is followed inwards while it stays dark and even.
//! 3. The runs make a band when their ends lie on a straight line.
//! 4. A band counts only when the opposite side has one of about the same level, in the crop or
//!    else in the whole picture.
//! 5. No lit film adjoins a carrier from outside. Where the crop cut the rebate off, a dense
//!    picture edge has it on the other side, and is not masked.
//! 6. The masked depth takes in the band's soft edge and a margin.
//!
//! The strips of a scanner's film holder are found in nearly the same way, in the whole scan and
//! with limits of their own ([`holder_edges`], ADR 0034).

use std::ops::Range;

use gtp_core::ImageF32;
use rayon::prelude::*;

use crate::auto_base::percentile;
use crate::film_base::median;
use crate::invert::density;

/// About this many cells lie along the shorter side of the whole picture: fine enough to follow an
/// edge, coarse enough that grain and dust do not break a run.
const CELLS_SHORT: f32 = 128.0;
/// The smallest side of a cell, in pixels: the median of 9 pixels still ignores a hot pixel.
const MIN_CELL: usize = 3;
/// The crop's bright end is this percentile of the cell densities, so that a few specks, holes or
/// bare light do not set it.
const REFERENCE_PERCENTILE: f32 = 1.0;
/// Levels are capped here: beyond it a capture holds only stray light and noise, and a carrier that
/// reads black must count as even.
const LEVEL_CAP: f32 = 2.5;
/// A cell this much denser than the bright end (a fifth of its light) can be carrier.
const DARK_LEVEL: f32 = 0.7;
/// At least this share of a side's lines must have a run.
const MIN_PRESENT: f32 = 0.4;
/// A run lies on the fitted line when its end is within this many cells of it.
const FIT_TOLERANCE: f32 = 1.5;
/// Lines that run deeper than a band are the other bands' corners and are not judged; the rest
/// must be at least this share of the side ...
const MIN_JUDGED: f32 = 0.3;
/// ... and at least this share of them must lie on the line: a picture's edge is rarely straight.
const MIN_STRAIGHT: f32 = 0.6;
/// The fewest lines a band is made of.
const MIN_LINES: usize = 3;
/// The median change of level from one line to the next: a carrier is smooth along its side.
const MAX_ROUGHNESS: f32 = 0.1;
/// Lit film is looked for this far beyond a side of the crop, as a share of the picture's size
/// across that side: a rebate is well within it.
const BEYOND_REACH: f32 = 0.1;
/// The picture beyond a side of the crop is read in strips this many pixels thick: thin enough
/// that a rebate of a few pixels fills one, wherever it falls on the grid of cells.
const STRIP: usize = 2;
/// Clear film is no brighter than this (a density above the film base in use, 1.4 times its light);
/// anything brighter is bare light. A wrong base only makes bare light count as film, or a rebate
/// that runs to the picture's edge as bare light.
pub(crate) const BARE_LIGHT: f32 = -0.15;
/// What sets a band apart from the picture.
#[derive(Clone, Copy)]
struct Limits {
    /// A run goes on while its cells stay this close to the one at the edge: a carrier is one
    /// surface.
    even: f32,
    /// A band takes at most this share of the way across the picture; a deeper dark area is
    /// picture.
    deep: f32,
    /// Two bands this close in level are one carrier.
    pair: f32,
}
/// The film carrier of a camera capture.
const CARRIER: Limits = Limits {
    even: 0.4,
    deep: 0.4,
    pair: 0.35,
};
/// The film holder of a scanner. Its strips are narrow and even, which tells them from a dense sky
/// that touches them: those of the LS-50 take about 3 % of the way across each.
const HOLDER: Limits = Limits {
    even: 0.2,
    deep: 0.1,
    pair: CARRIER.pair,
};
/// The two strips down the long sides of a scan may be this far apart in level: more stray light
/// can reach one than the other.
const HOLDER_LONG_PAIR: f32 = 0.6;
/// The soft edge of a band is followed at most this many cells ...
const EDGE_REACH: usize = 6;
/// ... while the level falls by more than this from cell to cell ...
const EDGE_FALL: f32 = 0.1;
/// ... and stays above this.
const EDGE_FLOOR: f32 = 0.5;
/// Every line of a band is deepened by this percentile of the soft edges found along it, so that
/// a detail of the picture beside one line does not count.
const EDGE_PERCENTILE: f32 = 75.0;
/// A curved edge is followed by the median of the runs this many lines to each side ...
const CURVE_HALF_WINDOW: usize = 2;
/// ... at most this many cells beyond the fitted line.
const CURVE_REACH: f32 = 1.0;
/// Cells masked beyond the edge found, for the pixels the edge passes through.
const MARGIN: usize = 1;
/// A mask that leaves less than this share of the crop is not trusted: too little is left to
/// measure.
const MIN_KEPT: f32 = 0.25;

/// The pixels along the sides of a crop that the automatic levels and balance leave out: unlit
/// carrier ([`unlit_edges`]), the film holder of a scanner ([`holder_edges`]) or scanner light with
/// no film in front of it ([`crate::clear_edges`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EdgeMask {
    width: usize,
    height: usize,
    /// The side of a cell, in pixels.
    cell: usize,
    columns: usize,
    cells: Vec<bool>,
}

impl EdgeMask {
    /// A mask of single pixels, `masked` row by row, or `None` as in [`Self::usable`].
    pub(crate) fn of_pixels(width: usize, height: usize, masked: Vec<bool>) -> Option<Self> {
        let mask = Self {
            width,
            height,
            cell: 1,
            columns: width,
            cells: masked,
        };
        mask.usable()
    }

    /// The part of the mask over the `width` by `height` pixels whose top left one is at `at`, or
    /// `None` as in [`Self::usable`].
    fn cut(&self, at: [u32; 2], width: u32, height: u32) -> Option<Self> {
        let [left, top] = at.map(|v| v as usize);
        let (width, height) = (width as usize, height as usize);
        let inside = |x: usize, y: usize| x < self.width && y < self.height && self.covers(x, y);
        let masked = (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .map(|(x, y)| inside(left + x, top + y))
            .collect();
        Self::of_pixels(width, height, masked)
    }

    /// What `a` or `b` covers. Both are masks of the same crop. When the two together would leave
    /// too little of it (see [`Self::usable`]), `b` alone.
    pub fn joined(a: Option<Self>, b: Option<Self>) -> Option<Self> {
        let (a, b) = match (a, b) {
            (Some(a), Some(b)) => (a, b),
            (a, b) => return a.or(b),
        };
        let masked = (0..a.width * a.height)
            .map(|at| (at % a.width, at / a.width))
            .map(|(x, y)| a.covers(x, y) || b.covers(x, y))
            .collect();
        Self::of_pixels(a.width, a.height, masked).or(Some(b))
    }

    /// The mask, or `None` when it masks nothing or leaves less than [`MIN_KEPT`] of the crop.
    fn usable(self) -> Option<Self> {
        (self.cells.contains(&true) && self.kept_share() >= MIN_KEPT).then_some(self)
    }

    fn covers(&self, x: usize, y: usize) -> bool {
        let at = y / self.cell * self.columns + x / self.cell;
        self.cells.get(at).copied().unwrap_or(false)
    }

    /// Writes NaN over the masked pixels of `image`, which the automatic levels and balance leave
    /// out. `image` is the crop the mask was made of, or a picture made from it; an image of
    /// another size is left as it is.
    pub fn apply(&self, image: &mut ImageF32) {
        let size = (image.width as usize, image.height as usize);
        if image.channels != 3 || size != (self.width, self.height) || self.width == 0 {
            return;
        }
        let rows = image.data.par_chunks_mut(self.width * 3);
        rows.enumerate().for_each(|(y, row)| {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                if self.covers(x, y) {
                    *pixel = [f32::NAN; 3];
                }
            }
        });
    }

    /// The share of the crop's pixels that are not masked.
    fn kept_share(&self) -> f32 {
        let length = |at: usize, size: usize| self.cell.min(size - at * self.cell);
        let masked: usize = self
            .cells
            .iter()
            .enumerate()
            .filter(|(_, masked)| **masked)
            .map(|(at, _)| {
                length(at % self.columns, self.width) * length(at / self.columns, self.height)
            })
            .sum();
        1.0 - masked as f32 / (self.width * self.height) as f32
    }
}

/// A side of the crop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side {
    Left,
    Top,
    Right,
    Bottom,
}

impl Side {
    pub(crate) const ALL: [Side; 4] = [Side::Left, Side::Top, Side::Right, Side::Bottom];

    fn opposite(self) -> Side {
        match self {
            Side::Left => Side::Right,
            Side::Top => Side::Bottom,
            Side::Right => Side::Left,
            Side::Bottom => Side::Top,
        }
    }
}

/// The per-channel medians of the pixels `xs` by `ys` of a three-channel `image`, from its finite
/// samples; NaN for a channel that has none.
pub(crate) fn area_medians(
    image: &ImageF32,
    xs: Range<usize>,
    ys: Range<usize>,
    values: &mut Vec<f32>,
) -> [f32; 3] {
    let width = image.width as usize;
    let pixels = image.data.as_chunks::<3>().0;
    [0, 1, 2].map(|c| {
        values.clear();
        for y in ys.clone() {
            let across = &pixels[y * width + xs.start..y * width + xs.end];
            values.extend(across.iter().map(|p| p[c]).filter(|v| v.is_finite()));
        }
        median(values).unwrap_or(f32::NAN)
    })
}

/// The density of the brightest of the [`area_medians`]. An area with nothing finite counts as film
/// base, as it does in the inversion.
pub(crate) fn area_density(
    image: &ImageF32,
    xs: Range<usize>,
    ys: Range<usize>,
    values: &mut Vec<f32>,
) -> f32 {
    let medians = area_medians(image, xs, ys, values);
    density(medians.into_iter().fold(f32::NAN, f32::max))
}

/// Whether lit film adjoins `side` of the pixel rectangle `[left, top, right, bottom]` of `whole`
/// from outside, so that no carrier lies there. The side is taken in pieces `cell` pixels long, so
/// that a leaning edge is followed, and each piece is read outwards in thin strips. A piece finds
/// lit film when the first strip that is not dark (below [`DARK_LEVEL`] above `reference`) lies
/// within [`BEYOND_REACH`] and either within a cell of the side (a soft edge, or a crop that ends
/// a little inside a dense picture edge), or has dark strips again farther out (a rebate with the
/// carrier behind it), or is followed up to the picture's edge by nothing brighter than film
/// ([`BARE_LIGHT`]: a rebate the capture cuts off). Bare light past a carrier's outer edge does none
/// of these. True when most pieces find it.
fn lit_beyond(whole: &ImageF32, side: Side, rect: [usize; 4], cell: usize, reference: f32) -> bool {
    let (width, height) = (whole.width as usize, whole.height as usize);
    let [left, top, right, bottom] = rect;
    let (right, bottom) = (right.min(width), bottom.min(height));
    // The pixels from the side to the picture's edge, the picture's size that way, and the
    // pixels along the side.
    let (outwards, size, along) = match side {
        Side::Left => (left, width, top..bottom),
        Side::Right => (width - right, width, top..bottom),
        Side::Top => (top, height, left..right),
        Side::Bottom => (height - bottom, height, left..right),
    };
    let strips = outwards.div_ceil(STRIP);
    let within = ((BEYOND_REACH * size as f32) as usize)
        .div_ceil(STRIP)
        .min(strips);
    let mut values = Vec::new();
    let (mut pieces, mut found) = (0, 0);
    for start in along.clone().step_by(cell) {
        let piece = start..(start + cell).min(along.end);
        let mut strip_density = |strip: usize| {
            let (near, far) = (strip * STRIP, ((strip + 1) * STRIP).min(outwards));
            let (xs, ys) = match side {
                Side::Left => (left - far..left - near, piece.clone()),
                Side::Right => (right + near..right + far, piece.clone()),
                Side::Top => (piece.clone(), top - far..top - near),
                Side::Bottom => (piece.clone(), bottom + near..bottom + far),
            };
            area_density(whole, xs, ys, &mut values)
        };
        let dark = |density: f32| density - reference >= DARK_LEVEL;
        let first = (0..within).find(|&strip| !dark(strip_density(strip)));
        let adjoins = first.is_some_and(|first| {
            if first * STRIP <= cell {
                return true;
            }
            let outer: Vec<f32> = (first..strips).map(&mut strip_density).collect();
            outer.iter().any(|&d| dark(d)) || outer.iter().all(|&d| d > BARE_LIGHT)
        });
        pieces += 1;
        found += usize::from(adjoins);
    }
    2 * found > pieces
}

/// The levels of the cells of a picture. A side is read as lines of cells that run from it into
/// the picture: `line` counts along the side, `deep` from the side inwards.
struct Grid {
    columns: usize,
    rows: usize,
    levels: Vec<f32>,
}

impl Grid {
    /// The [`area_density`] of every cell. The cells at the right and bottom edge may be partial:
    /// they are where a carrier is.
    fn new(image: &ImageF32, cell: usize) -> Self {
        let (width, height) = (image.width as usize, image.height as usize);
        let (columns, rows) = (width.div_ceil(cell), height.div_ceil(cell));
        let levels = (0..columns * rows)
            .into_par_iter()
            .map_init(Vec::new, |values: &mut Vec<f32>, at| {
                let (left, top) = (at % columns * cell, at / columns * cell);
                let across = left..(left + cell).min(width);
                area_density(image, across, top..(top + cell).min(height), values)
            })
            .collect();
        Self {
            columns,
            rows,
            levels,
        }
    }

    /// Makes the levels relative to `reference`, capped at [`LEVEL_CAP`].
    fn relative_to(mut self, reference: f32) -> Self {
        for level in &mut self.levels {
            *level = (*level - reference).min(LEVEL_CAP);
        }
        self
    }

    fn depth(&self, side: Side) -> usize {
        match side {
            Side::Left | Side::Right => self.columns,
            Side::Top | Side::Bottom => self.rows,
        }
    }

    fn lines(&self, side: Side) -> usize {
        match side {
            Side::Left | Side::Right => self.rows,
            Side::Top | Side::Bottom => self.columns,
        }
    }

    fn index(&self, side: Side, line: usize, deep: usize) -> usize {
        match side {
            Side::Left => line * self.columns + deep,
            Side::Right => line * self.columns + self.columns - 1 - deep,
            Side::Top => deep * self.columns + line,
            Side::Bottom => (self.rows - 1 - deep) * self.columns + line,
        }
    }

    fn level(&self, side: Side, line: usize, deep: usize) -> f32 {
        self.levels[self.index(side, line, deep)]
    }

    /// How many cells from the side a line stays dark and even, and the densest level among them.
    fn run(&self, side: Side, line: usize, even: f32) -> (usize, f32) {
        let first = self.level(side, line, 0);
        let mut densest = first;
        let mut length = 0;
        while length < self.depth(side) {
            let level = self.level(side, line, length);
            if level < DARK_LEVEL || (level - first).abs() > even {
                break;
            }
            densest = densest.max(level);
            length += 1;
        }
        (length, densest)
    }
}

/// A straight dark band along a side.
struct Band {
    /// The length of the run of every line.
    runs: Vec<usize>,
    /// The straight line through the ends of the runs, at every line.
    fit: Vec<f32>,
    level: f32,
}

fn find_band(grid: &Grid, side: Side, limits: Limits) -> Option<Band> {
    let (depth, lines) = (grid.depth(side), grid.lines(side));
    let found: Vec<(usize, f32)> = (0..lines)
        .map(|line| grid.run(side, line, limits.even))
        .collect();
    let runs: Vec<usize> = found.iter().map(|(length, _)| *length).collect();
    let deepest = limits.deep * depth as f32;
    let shallow = |line: usize| runs[line] as f32 <= deepest;
    let present = |line: usize| runs[line] > 0 && runs[line] < depth && shallow(line);

    let seen: Vec<usize> = (0..lines).filter(|&line| present(line)).collect();
    if (seen.len() as f32) < MIN_PRESENT * lines as f32 {
        return None;
    }
    // A robust line: the slope from pairs half a side apart, the offset the median of what is left.
    let half = seen.len() / 2;
    let mut slopes: Vec<f32> = seen[..half]
        .iter()
        .zip(&seen[half..])
        .map(|(&a, &b)| (runs[b] as f32 - runs[a] as f32) / (b - a) as f32)
        .collect();
    let slope = median(&mut slopes).unwrap_or(0.0);
    let mut offsets: Vec<f32> = seen
        .iter()
        .map(|&line| runs[line] as f32 - slope * line as f32)
        .collect();
    let offset = median(&mut offsets)?;
    let fit: Vec<f32> = (0..lines)
        .map(|line| offset + slope * line as f32)
        .collect();

    // A line without a run fits where the band has all but left the crop.
    let straight = |line: usize| {
        if present(line) {
            (runs[line] as f32 - fit[line]).abs() <= FIT_TOLERANCE
        } else {
            runs[line] == 0 && fit[line] <= FIT_TOLERANCE
        }
    };
    let judged = (0..lines).filter(|&line| shallow(line)).count();
    let fitting = (0..lines)
        .filter(|&line| shallow(line) && straight(line))
        .count();
    if (judged as f32) < MIN_JUDGED * lines as f32
        || (fitting as f32) < MIN_STRAIGHT * judged as f32
    {
        return None;
    }
    let good: Vec<usize> = (0..lines)
        .filter(|&line| present(line) && straight(line))
        .collect();
    let mut depths: Vec<f32> = good.iter().map(|&line| fit[line]).collect();
    if good.len() < MIN_LINES || median(&mut depths)? <= 0.0 {
        return None;
    }
    let mut changes: Vec<f32> = good
        .windows(2)
        .map(|pair| (found[pair[1]].1 - found[pair[0]].1).abs())
        .collect();
    if median(&mut changes)? > MAX_ROUGHNESS {
        return None;
    }
    let mut levels: Vec<f32> = good.iter().map(|&line| found[line].1).collect();
    let level = median(&mut levels)?;
    Some(Band { runs, fit, level })
}

/// How many cells of every line of `side` the band masks.
fn masked_depths(grid: &Grid, side: Side, band: &Band, limits: Limits) -> Vec<usize> {
    let depth = grid.depth(side);
    let fitted: Vec<usize> = band
        .fit
        .iter()
        .map(|end| (end.round().max(0.0) as usize).min(depth))
        .collect();
    let mut edges: Vec<f32> = fitted
        .iter()
        .enumerate()
        .filter(|(_, &end)| end > 0)
        .map(|(line, &end)| {
            let level = |deep| grid.level(side, line, deep);
            let mut to = end;
            while to < depth.min(end + EDGE_REACH)
                && level(to - 1) - level(to) > EDGE_FALL
                && level(to) > EDGE_FLOOR
            {
                to += 1;
            }
            (to - end) as f32
        })
        .collect();
    let soft = percentile(&mut edges, EDGE_PERCENTILE).round() as usize;
    let deepest = limits.deep * depth as f32;
    fitted
        .iter()
        .enumerate()
        .map(|(line, &end)| {
            let near = line.saturating_sub(CURVE_HALF_WINDOW)
                ..(line + CURVE_HALF_WINDOW + 1).min(band.runs.len());
            let mut runs: Vec<f32> = band.runs[near].iter().map(|&run| run as f32).collect();
            let smooth = median(&mut runs).filter(|run| *run <= deepest);
            let curve = (smooth.unwrap_or(0.0) - band.fit[line]).clamp(0.0, CURVE_REACH);
            let soft = if end > 0 { soft } else { 0 };
            match end + soft + curve.round() as usize {
                0 => 0,
                to => (to + MARGIN).min(depth),
            }
        })
        .collect()
}

/// The unlit carrier along the sides of `crop`, or `None` when there is no carrier to leave out, or
/// when leaving it out would leave less than a quarter of the crop. `whole` is the picture `crop`
/// was cut from, its top left pixel at `at`: the opposite side of a band can be found there when
/// the crop has cut it off, and lit film beyond a side of the crop shows that it has no carrier.
/// Both pictures are normalized by the film base. Samples that are not finite are ignored.
pub fn unlit_edges(crop: &ImageF32, whole: &ImageF32, at: [u32; 2]) -> Option<EdgeMask> {
    search(crop, whole, at, |_| CARRIER)
}

/// The strips of the scanner's film holder that lie in the crop of `size` pixels, its top left one
/// at `at`, of the scan `whole`, or `None` as for [`unlit_edges`]. The holder reaches the edges of
/// the scan, so it is looked for in the whole scan and only the part of it inside the crop is
/// masked: a crop well inside the strips is left as it is, however dense its edges are. A strip is
/// narrower and more even than a camera's carrier may be, and on the long sides the two may differ
/// more in level.
pub fn holder_edges(whole: &ImageF32, at: [u32; 2], size: [u32; 2]) -> Option<EdgeMask> {
    let mask = search(whole, whole, [0, 0], |side| {
        let long = match side {
            Side::Left | Side::Right => whole.height > whole.width,
            Side::Top | Side::Bottom => whole.width > whole.height,
        };
        Limits {
            pair: if long { HOLDER_LONG_PAIR } else { HOLDER.pair },
            ..HOLDER
        }
    })?;
    mask.cut(at, size[0], size[1])
}

/// The search of [`unlit_edges`]; `limits` tells what a band of a side is.
fn search(
    crop: &ImageF32,
    whole: &ImageF32,
    at: [u32; 2],
    limits: impl Fn(Side) -> Limits,
) -> Option<EdgeMask> {
    let usable = |image: &ImageF32| image.channels == 3 && image.width > 0 && image.height > 0;
    if !usable(crop) || !usable(whole) {
        return None;
    }
    let short = whole.width.min(whole.height) as f32;
    let cell = ((short / CELLS_SHORT).round() as usize).max(MIN_CELL);
    let grid = Grid::new(crop, cell);
    let reference = percentile(&mut grid.levels.clone(), REFERENCE_PERCENTILE);
    let grid = grid.relative_to(reference);

    let bands = Side::ALL.map(|side| find_band(&grid, side, limits(side)));
    if bands.iter().all(Option::is_none) {
        return None;
    }
    let around = Grid::new(whole, cell).relative_to(reference);
    let (width, height) = (crop.width as usize, crop.height as usize);
    let (left, top) = (at[0] as usize, at[1] as usize);
    let rect = [left, top, left + width, top + height];
    let mut mask = EdgeMask {
        width,
        height,
        cell,
        columns: grid.columns,
        cells: vec![false; grid.levels.len()],
    };
    for (side, band) in Side::ALL.into_iter().zip(&bands) {
        let Some(band) = band else { continue };
        let alike = |other: &Band| (band.level - other.level).abs() <= limits(side).pair;
        let across = Side::ALL
            .into_iter()
            .zip(&bands)
            .find_map(|(s, b)| b.as_ref().filter(|_| s == side.opposite()));
        let vouched = across.is_some_and(alike)
            || find_band(&around, side.opposite(), limits(side)).is_some_and(|other| alike(&other));
        if !vouched || lit_beyond(whole, side, rect, cell, reference) {
            continue;
        }
        for (line, to) in masked_depths(&grid, side, band, limits(side))
            .into_iter()
            .enumerate()
        {
            for deep in 0..to {
                mask.cells[grid.index(side, line, deep)] = true;
            }
        }
    }
    mask.usable()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Carrier normalized by the film base: density 2.7.
    const CARRIER: f32 = 0.002;

    /// A normalized picture of 12-pixel patches of densities 0.1 to 1.4, inside a carrier that is
    /// `margins` (left, top, right, bottom) pixels wide.
    fn framed(width: usize, height: usize, margins: [usize; 4]) -> ImageF32 {
        let [left, top, right, bottom] = margins;
        image(width, height, |x, y| {
            let film = x >= left && x + right < width && y >= top && y + bottom < height;
            if film {
                10f32.powf(-0.1 * (1 + (x / 12 * 7 + y / 12 * 3) % 14) as f32)
            } else {
                CARRIER
            }
        })
    }

    fn image(width: usize, height: usize, value: impl Fn(usize, usize) -> f32) -> ImageF32 {
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                data.extend([value(x, y); 3]);
            }
        }
        ImageF32::new(width as u32, height as u32, 3, data).unwrap()
    }

    /// The pixels the mask leaves out, found by writing it into a copy.
    fn unlit(mask: &EdgeMask, image: &ImageF32) -> Vec<bool> {
        let mut copy = image.clone();
        mask.apply(&mut copy);
        copy.data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|p| p.iter().all(|v| v.is_nan()))
            .collect()
    }

    /// Every carrier pixel is left out, and at most `slack` pixels of film at each carried side.
    fn assert_masks_the_carrier(image: &ImageF32, margins: [usize; 4], slack: usize) {
        let mask = unlit_edges(image, image, [0, 0]).expect("a carrier");
        let (w, h) = (image.width as usize, image.height as usize);
        let [left, top, right, bottom] = margins;
        for (at, masked) in unlit(&mask, image).into_iter().enumerate() {
            let (x, y) = (at % w, at / w);
            let carrier = x < left || x + right >= w || y < top || y + bottom >= h;
            let deep = |margin: usize| if margin == 0 { 0 } else { margin + slack };
            let near =
                x < deep(left) || x + deep(right) >= w || y < deep(top) || y + deep(bottom) >= h;
            assert!(masked || !carrier, "carrier left at {x},{y} {margins:?}");
            assert!(near || !masked, "film masked at {x},{y} {margins:?}");
        }
    }

    #[test]
    fn a_carrier_on_two_opposite_sides_or_all_four_is_masked() {
        for margins in [
            [60, 0, 60, 0],
            [0, 50, 0, 50],
            [60, 50, 60, 50],
            [40, 0, 70, 0],
        ] {
            assert_masks_the_carrier(&framed(600, 480, margins), margins, 12);
        }
    }

    #[test]
    fn partial_cells_at_the_right_and_bottom_edge_are_searched_too() {
        // 601 x 483 is no multiple of the cell size.
        let margins = [61, 47, 59, 53];
        assert_masks_the_carrier(&framed(601, 483, margins), margins, 12);
    }

    #[test]
    fn a_soft_and_slightly_tilted_carrier_edge_is_masked_to_where_it_ends() {
        let sharp = framed(600, 480, [0; 4]);
        // The edges lean by 4 pixels over the height, and fade over 12 pixels.
        let soft = image(600, 480, |x, y| {
            let lean = y as f32 / 120.0;
            let inside = (x as f32 - 60.0 - lean).min(540.0 + lean - x as f32);
            let share = (inside / 12.0 + 0.5).clamp(0.0, 1.0);
            let film = sharp.data[(y * 600 + x) * 3];
            film * share + CARRIER * (1.0 - share)
        });
        let mask = unlit_edges(&soft, &soft, [0, 0]).expect("a carrier");
        for (at, masked) in unlit(&mask, &soft).into_iter().enumerate() {
            let (x, y) = (at % 600, at / 600);
            let lean = y / 120;
            assert!(
                masked || (x > 56 + lean && x < 540 + lean),
                "left at {x},{y}"
            );
            assert!(!masked || !(90..510).contains(&x), "film masked at {x},{y}");
        }
    }

    #[test]
    fn a_picture_without_a_carrier_has_no_mask() {
        let picture = framed(600, 480, [0; 4]);
        assert!(unlit_edges(&picture, &picture, [0, 0]).is_none());
    }

    #[test]
    fn a_dark_band_on_one_side_or_on_two_adjacent_sides_is_not_a_carrier() {
        for margins in [[60, 0, 0, 0], [0, 0, 0, 50], [60, 50, 0, 0], [0, 0, 60, 50]] {
            let picture = framed(600, 480, margins);
            assert!(
                unlit_edges(&picture, &picture, [0, 0]).is_none(),
                "{margins:?}"
            );
        }
    }

    #[test]
    fn opposite_sides_of_different_density_do_not_vouch_for_each_other() {
        // Density 2.7 on the left, 1.8 on the right: not one carrier.
        let picture = framed(600, 480, [0; 4]);
        let two = image(600, 480, |x, y| match x {
            0..60 => CARRIER,
            540.. => 0.016,
            _ => picture.data[(y * 600 + x) * 3],
        });
        assert!(unlit_edges(&two, &two, [0, 0]).is_none());
    }

    #[test]
    fn a_side_whose_opposite_the_crop_cut_off_is_vouched_for_by_the_whole_picture() {
        let whole = framed(600, 480, [60, 0, 60, 0]);
        // The crop ends before the right carrier begins.
        let crop = framed(500, 480, [60, 0, 0, 0]);
        assert!(unlit_edges(&crop, &crop, [0, 0]).is_none());
        let mask = unlit_edges(&crop, &whole, [0, 0]).expect("vouched for");
        let masked = unlit(&mask, &crop);
        assert!(masked[240 * 500 + 30] && !masked[240 * 500 + 250] && !masked[240 * 500 + 499]);
    }

    #[test]
    fn a_dense_picture_edge_with_lit_film_beyond_it_is_not_a_carrier() {
        // A carrier on both sides of the whole picture; inside it lit film, and a dense strip
        // along the right of the crop, which ends where the lit film begins again.
        let film = framed(600, 480, [0; 4]);
        let whole = image(600, 480, |x, y| match x {
            0..40 | 560.. => CARRIER,
            40..80 | 500..560 => 1.0,
            440..500 => 0.004,
            _ => film.data[(y * 600 + x) * 3],
        });
        let crop = image(420, 480, |x, y| whole.data[(y * 600 + x + 80) * 3]);
        assert!(unlit_edges(&crop, &whole, [80, 0]).is_none());
        // The same crop when the dense strip runs on to the edge of the picture.
        let carried = image(600, 480, |x, y| match x {
            440.. => CARRIER,
            0..40 => CARRIER,
            _ => whole.data[(y * 600 + x) * 3],
        });
        let crop = image(420, 480, |x, y| carried.data[(y * 600 + x + 80) * 3]);
        assert!(unlit_edges(&crop, &carried, [80, 0]).is_some());
    }

    /// A 1280 x 960 capture (cells of 8 pixels): a carrier `margin` wide on all sides, inside it
    /// `rebate` pixels of clear film, and a picture whose top quarter is a sky about as dense as
    /// the carrier. The whole capture leans by `lean` pixels from its left to its right side. The
    /// second value is where the picture starts, from the left and the top.
    fn sky_in_a_rebate(margin: usize, rebate: usize, lean: usize) -> (ImageF32, usize) {
        let inner = margin + rebate;
        let picture = image(1280, 960, |x, y| {
            let y = y as isize - (x * lean / 1280) as isize;
            let within = |edge: usize| {
                let (edge, x) = (edge as isize, x as isize);
                x >= edge && x < 1280 - edge && y >= edge && y < 960 - edge
            };
            if !within(margin) {
                CARRIER
            } else if !within(inner) {
                1.0
            } else if (y as usize) < inner + (960 - 2 * inner) / 4 {
                0.003
            } else {
                10f32.powf(-0.1 * (1 + (x / 12 * 7 + y as usize / 12 * 3) % 14) as f32)
            }
        });
        (picture, inner)
    }

    fn cut(whole: &ImageF32, [left, top]: [usize; 2], [width, height]: [usize; 2]) -> ImageF32 {
        image(width, height, |x, y| {
            whole.data[((y + top) * whole.width as usize + x + left) * 3]
        })
    }

    #[test]
    fn a_thin_rebate_beyond_a_dense_sky_is_seen_wherever_it_falls_on_the_grid() {
        let mut masked = Vec::new();
        // Every position on the grid, a crop on the picture and some way inside it, and a rebate
        // that leans across the cells.
        for margin in 100..108 {
            for lean in [0, 6] {
                let (whole, inner) = sky_in_a_rebate(margin, 4, lean);
                for inset in [0, 5, 30] {
                    // The crop ends within the picture, so it holds no carrier of its own.
                    let at = [inner, inner + inset + lean / 2];
                    let size = [1280 - 2 * inner, 960 - 2 * inner - inset - lean / 2];
                    let crop = cut(&whole, at, size);
                    if unlit_edges(&crop, &whole, at.map(|v| v as u32)).is_some() {
                        masked.push((margin, lean, inset));
                    }
                }
            }
        }
        assert!(masked.is_empty(), "margin, lean, inset: {masked:?}");
    }

    #[test]
    fn a_sky_without_a_rebate_beyond_it_is_still_taken_for_the_carrier() {
        // The known limit, so the test above can tell: with no rebate the sky runs into the
        // carrier.
        let (whole, inner) = sky_in_a_rebate(104, 0, 0);
        let at = [inner, inner];
        let crop = cut(&whole, at, [1280 - 2 * inner, 960 - 2 * inner]);
        assert!(unlit_edges(&crop, &whole, at.map(|v| v as u32)).is_some());
    }

    #[test]
    fn bare_light_beyond_a_carrier_does_not_keep_the_carrier_in() {
        for light in [15, 25, 40] {
            let film = framed(1280, 960, [0; 4]);
            let whole = image(1280, 960, |x, y| {
                let within =
                    |edge: usize| x >= edge && x + edge < 1280 && y >= edge && y + edge < 960;
                if !within(light) {
                    1.5
                } else if !within(90) {
                    CARRIER
                } else {
                    film.data[(y * 1280 + x) * 3]
                }
            });
            // The crop ends inside the carrier, three cells and more short of the light.
            let at = [64, 64];
            let crop = cut(&whole, at, [1152, 832]);
            let mask = unlit_edges(&crop, &whole, [64, 64]);
            let mask = mask.unwrap_or_else(|| panic!("light {light}: no mask"));
            let left = unlit(&mask, &crop);
            assert!(left[416 * 1152 + 2] && left[416 * 1152 + 1149], "{light}");
            assert!(left[2 * 1152 + 576] && left[829 * 1152 + 576], "{light}");
            assert!(!left[416 * 1152 + 576], "{light}");
        }
    }

    #[test]
    fn a_rebate_that_runs_to_the_edge_of_the_capture_is_lit_film_however_deep_the_crop_starts() {
        // A dense strip along the top and one along the bottom of the picture, each as dense as a
        // carrier. Outside the picture is only clear film; below it, in the second case, a carrier.
        let film = framed(1280, 960, [0; 4]);
        for carrier in [0, 40] {
            let whole = image(1280, 960, |x, y| match (x, y) {
                (_, y) if y >= 960 - carrier => CARRIER,
                (0..30 | 1250.., _) | (_, 0..30 | 890..) => 1.0,
                (_, 30..230 | 690..) => 0.003,
                _ => film.data[(y * 1280 + x) * 3],
            });
            for inset in [0, 5, 10, 20, 50] {
                let at = [30 + inset; 2];
                let crop = cut(&whole, at, [1220 - 2 * inset, 860 - 2 * inset]);
                assert!(
                    unlit_edges(&crop, &whole, at.map(|v| v as u32)).is_none(),
                    "carrier {carrier}, crop {inset} px inside"
                );
            }
        }
    }

    #[test]
    fn a_dense_sky_that_fades_towards_the_horizon_is_not_followed_down_to_it() {
        // Carrier above and below. The sky starts about as dense as the carrier and thins to
        // density 1.4 at a sharp horizon, with clear film below it: a run that followed any slow
        // fall of the level would take the whole sky for carrier.
        let picture = image(640, 480, |x, y| match y {
            0..60 | 420.. => CARRIER,
            60..180 => 10f32.powf(-(2.4 - (y - 60) as f32 / 120.0)),
            _ => 10f32.powf(-0.05 * (1 + (x / 12 + y / 12) % 14) as f32),
        });
        let mask = unlit_edges(&picture, &picture, [0, 0]).expect("a carrier");
        let masked = unlit(&mask, &picture);
        // The densest of the sky goes with the carrier (the known limit), the rest stays.
        assert!(masked[30 * 640 + 320]);
        assert!(!masked[130 * 640 + 320] && !masked[170 * 640 + 320]);
    }

    #[test]
    fn the_mask_does_not_depend_on_the_brightness_the_base_gave_the_picture() {
        let picture = framed(600, 480, [60, 50, 60, 50]);
        let want = unlit(&unlit_edges(&picture, &picture, [0, 0]).unwrap(), &picture);
        for factor in [0.3, 3.0] {
            let mut scaled = picture.clone();
            scaled.data.iter_mut().for_each(|v| *v *= factor);
            let mask = unlit_edges(&scaled, &scaled, [0, 0]).expect("a carrier");
            assert_eq!(unlit(&mask, &scaled), want, "x{factor}");
        }
    }

    #[test]
    fn a_mask_that_would_leave_under_a_quarter_of_the_crop_is_refused() {
        // Margins of 30 % leave 16 % of the picture, margins of 20 % leave 36 %.
        let most = framed(600, 600, [180; 4]);
        assert!(unlit_edges(&most, &most, [0, 0]).is_none());
        let less = framed(600, 600, [120; 4]);
        assert!(unlit_edges(&less, &less, [0, 0]).is_some());
    }

    #[test]
    fn awkward_images_are_searched_without_a_panic_and_the_same_way_twice() {
        let mut images = Vec::new();
        for (w, h) in [(1, 1), (2, 7), (5, 3), (31, 17), (1, 400), (400, 1)] {
            images.push(framed(w, h, [0; 4]));
            images.push(framed(w, h, [w / 5, h / 5, w / 5, h / 5]));
        }
        for value in [
            0.0,
            -1.0,
            1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MAX,
        ] {
            images.push(image(97, 75, |_, _| value));
            images.push(image(
                97,
                75,
                |x, y| if (x + y) % 3 == 0 { value } else { 0.4 },
            ));
            images.push(image(97, 75, |x, _| {
                if (12..85).contains(&x) {
                    0.4
                } else {
                    value
                }
            }));
        }
        for picture in images {
            let first = unlit_edges(&picture, &picture, [0, 0]).map(|m| unlit(&m, &picture).len());
            let again = unlit_edges(&picture, &picture, [0, 0]).map(|m| unlit(&m, &picture).len());
            assert_eq!(first, again);
        }
        // Not three channels: nothing to search, and applying a mask elsewhere changes nothing.
        let grey = ImageF32::zeros(64, 64, 1).unwrap();
        assert!(unlit_edges(&grey, &grey, [0, 0]).is_none());
        let picture = framed(600, 480, [60, 0, 60, 0]);
        let mask = unlit_edges(&picture, &picture, [0, 0]).unwrap();
        let mut other = framed(100, 100, [0; 4]);
        let before = other.clone();
        mask.apply(&mut other);
        assert_eq!(other, before);
    }

    /// A mask of `width` by `height` single pixels, `masked` where the closure says so.
    fn mask_of(
        width: usize,
        height: usize,
        masked: impl Fn(usize, usize) -> bool,
    ) -> Option<EdgeMask> {
        let pixels = (0..width * height).map(|at| masked(at % width, at / width));
        EdgeMask::of_pixels(width, height, pixels.collect())
    }

    #[test]
    fn two_masks_are_joined_to_what_either_covers() {
        let left = mask_of(10, 8, |x, _| x < 3).expect("a mask");
        let top = mask_of(10, 8, |_, y| y < 2).expect("a mask");
        assert_eq!(EdgeMask::joined(None, None), None);
        for (a, b) in [(Some(left.clone()), None), (None, Some(left.clone()))] {
            assert_eq!(EdgeMask::joined(a, b), Some(left.clone()));
        }
        let both = EdgeMask::joined(Some(left), Some(top));
        assert_eq!(both, mask_of(10, 8, |x, y| x < 3 || y < 2));
    }

    #[test]
    fn when_two_masks_leave_under_a_quarter_of_the_crop_the_second_counts_alone() {
        // Columns of 10 that each mask covers, and whether their union leaves enough.
        for (left, right, kept) in [(6, 6, false), (4, 4, false), (4, 3, true)] {
            let a = mask_of(10, 8, |x, _| x < left);
            let b = mask_of(10, 8, |x, _| x >= 10 - right);
            assert!(a.is_some() && b.is_some());
            let both = mask_of(10, 8, |x, _| x < left || x >= 10 - right);
            assert_eq!(both.is_some(), kept, "{left} and {right}");
            let joined = EdgeMask::joined(a, b.clone());
            assert_eq!(joined, both.or(b), "{left} and {right}");
        }
    }

    #[test]
    fn the_holder_mask_of_a_crop_is_that_part_of_the_scans() {
        // Strips along the top and the bottom, the long sides.
        let whole = framed(600, 480, [0, 20, 0, 20]);
        let all = holder_edges(&whole, [0, 0], [600, 480]).expect("the holder");
        let carrier = unlit_edges(&whole, &whole, [0, 0]).expect("a carrier");
        assert_eq!(unlit(&all, &whole), unlit(&carrier, &whole));
        let (at, size) = ([20, 10], [101, 460]);
        let part = holder_edges(&whole, at, size).expect("the holder");
        let crop = cut(&whole, [20, 10], [101, 460]);
        let (of_crop, of_all) = (unlit(&part, &crop), unlit(&all, &whole));
        for (i, masked) in of_crop.into_iter().enumerate() {
            let (x, y) = (i % 101, i / 101);
            assert_eq!(masked, of_all[(y + 10) * 600 + x + 20], "{x},{y}");
        }
        // Both strips are in this crop, and it is masked only near them.
        let of_crop = unlit(&part, &crop);
        assert!(of_crop[0] && !of_crop[220 * 101] && of_crop[459 * 101]);
    }

    #[test]
    fn a_crop_without_the_holder_has_no_mask() {
        let whole = framed(600, 480, [0, 20, 0, 20]);
        assert!(holder_edges(&whole, [0, 40], [600, 400]).is_none());
        // And a scan without a holder has none anywhere.
        let bare = framed(600, 480, [0; 4]);
        assert!(holder_edges(&bare, [0, 0], [600, 480]).is_none());
    }

    #[test]
    fn a_bright_sky_and_ground_of_a_scan_without_a_holder_are_picture() {
        // Dense along both long sides, evenly and to a straight edge, but far deeper than a strip.
        for (sky, ground) in [(1.1, 1.1), (1.4, 0.95), (1.6, 1.1)] {
            let scan = image(512, 341, |x, y| {
                let density = match y {
                    0..100 => sky,
                    281.. => ground,
                    _ => 0.1 + 0.06 * ((x / 12 * 7 + y / 12 * 3) % 8) as f32,
                };
                10f32.powf(-density)
            });
            let alike: f32 = sky - ground;
            let carrier = unlit_edges(&scan, &scan, [0, 0]);
            assert_eq!(carrier.is_some(), alike < 0.35, "{sky} and {ground}");
            assert_eq!(holder_edges(&scan, [0, 0], [512, 341]), None);
        }
    }

    /// A scan of patches of densities 0.1 to 0.8 with a strip 20 pixels deep down two opposite
    /// sides, at the densities `strips`: the left and right ones when `upright`, else the top and
    /// the bottom ones.
    fn strips_of(width: usize, height: usize, upright: bool, strips: [f32; 2]) -> ImageF32 {
        image(width, height, |x, y| {
            let (across, size) = if upright { (x, width) } else { (y, height) };
            let density = if across < 20 {
                strips[0]
            } else if across >= size - 20 {
                strips[1]
            } else {
                0.1 * (1 + (x / 12 * 7 + y / 12 * 3) % 8) as f32
            };
            10f32.powf(-density)
        })
    }

    #[test]
    fn only_the_long_sides_let_the_holder_strips_differ_more_than_a_carrier() {
        for (width, height) in [(600, 480), (480, 600)] {
            for upright in [false, true] {
                // The sides across the longer way of the picture are its long ones.
                let long = upright == (height > width);
                for (strips, found) in [
                    ([2.4, 2.4], true),
                    ([2.4, 2.1], true),
                    ([2.4, 1.9], long),
                    ([1.9, 2.4], long),
                    ([2.4, 1.6], false),
                ] {
                    let scan = strips_of(width, height, upright, strips);
                    let size = [width as u32, height as u32];
                    let context = format!("{width} x {height}, upright {upright}, {strips:?}");
                    let holder = holder_edges(&scan, [0, 0], size);
                    assert_eq!(holder.is_some(), found, "{context}");
                    // A camera's carrier takes no such difference on any side.
                    let carrier = unlit_edges(&scan, &scan, [0, 0]);
                    let alike = (strips[0] - strips[1]).abs() < 0.35;
                    assert_eq!(carrier.is_some(), alike, "{context}");
                }
            }
        }
    }
}
