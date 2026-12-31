//! The shape of one dust spot in the raw planes, so that artificial dust can be held beside real.

use crate::convert::Rect;
use crate::regions::dilate;
use crate::scan::Scan;
use crate::spots::Spot;

/// Room around a spot's infrared pixels that its visible footprint may take.
const REACH: usize = 4;
/// Below this visible core depth the film's grain decides where an edge is.
const MEASURABLE: f32 = 0.25;

#[derive(Debug, Clone, Copy, Default)]
pub struct Profile {
    pub pixels: usize,
    /// Core depths (share of light lost) in infrared and in the colour planes.
    pub ir: f32,
    pub visible: f32,
    /// Infrared density over visible density in the core.
    pub ratio: Option<f32>,
    /// Infrared over visible area above half the core depth.
    pub area: Option<f32>,
    /// Width of the edge (between a quarter and three quarters of the core depth), pixels.
    pub width_visible: Option<f32>,
    pub width_ir: Option<f32>,
    /// Centre of the infrared less that of the visible shape, along the film, pixels.
    pub offset: Option<f32>,
}

fn median(mut v: Vec<f32>) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    let mid = v.len() / 2;
    *v.select_nth_unstable_by(mid, f32::total_cmp).1
}

fn smooth(v: &[f32], w: usize) -> Vec<f32> {
    let h = v.len() / w;
    (0..v.len())
        .map(|i| {
            let (x, y) = (i % w, i / w);
            let (mut sum, mut n) = (0.0, 0.0);
            for ny in y.saturating_sub(1)..=(y + 1).min(h - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(w - 1) {
                    sum += v[ny * w + nx];
                    n += 1.0;
                }
            }
            sum / n
        })
        .collect()
}

/// The area above `share` of `core`, and how many of its pixels are on its boundary.
fn area(v: &[f32], w: usize, region: &[bool], core: f32, share: f32) -> (usize, usize) {
    let h = v.len() / w;
    let on = |i: usize| region[i] && v[i] > share * core;
    let (mut n, mut edge) = (0, 0);
    for i in (0..v.len()).filter(|&i| on(i)) {
        let (x, y) = (i % w, i / w);
        n += 1;
        edge += usize::from(
            x == 0
                || y == 0
                || x + 1 == w
                || y + 1 == h
                || !on(i - 1)
                || !on(i + 1)
                || !on(i - w)
                || !on(i + w),
        );
    }
    (n, edge)
}

/// `flat_ir` is the infrared plane with the red leak taken out; `rect` places the picture the spot
/// was found in.
pub fn describe(
    spot: &Spot,
    picture_width: usize,
    rect: Rect,
    scan: &Scan,
    flat_ir: &[f32],
) -> Profile {
    let (w, h) = (scan.width, scan.height);
    let at = |p: usize| (rect.left + p % picture_width, rect.top + p / picture_width);
    let index = |(x, y): (usize, usize)| y * w + x;
    let level_ir = median(spot.ring.iter().map(|&p| flat_ir[index(at(p))]).collect()).max(1.0);
    let level: [f32; 3] = std::array::from_fn(|c| {
        median(
            spot.ring
                .iter()
                .map(|&p| f32::from(scan.rgb[index(at(p)) * 3 + c]))
                .collect(),
        )
        .max(1.0)
    });
    let places: Vec<(usize, usize)> = spot.pixels.iter().map(|&p| at(p)).collect();
    let low = |f: fn(&(usize, usize)) -> usize| places.iter().map(f).min().unwrap_or(0);
    let high = |f: fn(&(usize, usize)) -> usize| places.iter().map(f).max().unwrap_or(0);
    let x0 = low(|p| p.0).saturating_sub(REACH + 1);
    let y0 = low(|p| p.1).saturating_sub(REACH + 1);
    let bw = (high(|p| p.0) + REACH + 2).min(w) - x0;
    let bh = (high(|p| p.1) + REACH + 2).min(h) - y0;
    let depth_at = |k: usize| {
        let i = (y0 + k / bw) * w + x0 + k % bw;
        let visible: f32 = (0..3)
            .map(|c| 1.0 - f32::from(scan.rgb[i * 3 + c]) / level[c])
            .sum::<f32>()
            / 3.0;
        (1.0 - flat_ir[i] / level_ir, visible)
    };
    let (ir, visible): (Vec<f32>, Vec<f32>) = (0..bw * bh).map(depth_at).unzip();
    let mut mask = vec![false; bw * bh];
    let mut core: Vec<usize> = places.iter().map(|p| (p.1 - y0) * bw + p.0 - x0).collect();
    for &k in &core {
        mask[k] = true;
    }
    let region = dilate(&mask, bw, REACH);
    // The core is the quarter of the spot that is deepest in infrared, in both planes.
    core.sort_by(|&a, &b| ir[b].total_cmp(&ir[a]));
    core.truncate((spot.pixels.len() / 4).max(3).min(spot.pixels.len()));
    let mean = |v: &[f32]| core.iter().map(|&k| v[k]).sum::<f32>() / core.len() as f32;
    let mut out = Profile {
        pixels: spot.pixels.len(),
        ir: mean(&ir),
        visible: mean(&visible),
        ..Profile::default()
    };
    if out.visible > 0.05 && out.visible < 0.98 && out.ir > 0.0 && out.ir < 0.98 {
        out.ratio = Some((1.0 - out.ir).ln() / (1.0 - out.visible).ln());
    }
    if out.visible < MEASURABLE {
        return out;
    }
    let (ir_s, visible_s) = (smooth(&ir, bw), smooth(&visible, bw));
    let measure = |v: &[f32]| {
        let core = mean(v);
        let (half, edge) = area(v, bw, &region, core, 0.5);
        let outer = area(v, bw, &region, core, 0.25).0;
        let inner = area(v, bw, &region, core, 0.75).0;
        (
            core,
            half,
            (edge > 0).then(|| outer.saturating_sub(inner) as f32 / edge as f32),
        )
    };
    let (core_ir, half_ir, width_ir) = measure(&ir_s);
    let (core_visible, half_visible, width_visible) = measure(&visible_s);
    out.width_ir = width_ir;
    out.width_visible = width_visible;
    if half_ir > 0 && half_visible > 0 {
        out.area = Some(half_ir as f32 / half_visible as f32);
        let centre = |v: &[f32], core: f32| {
            let along = |k: usize| if h > w { k / bw } else { k % bw } as f32;
            let on: Vec<f32> = (0..bw * bh)
                .filter(|&k| region[k] && v[k] > 0.5 * core)
                .map(along)
                .collect();
            on.iter().sum::<f32>() / on.len() as f32
        };
        out.offset = Some(centre(&ir_s, core_ir) - centre(&visible_s, core_visible));
    }
    out
}

pub const HEADER: &str =
    "scan,role,source,pixels,ir,visible,ratio,area,width_visible,width_ir,offset";

pub fn row(id: &str, role: &str, source: &str, p: &Profile) -> String {
    let or = |v: Option<f32>| v.map_or_else(String::new, |v| v.to_string());
    format!(
        "{id},{role},{source},{},{},{},{},{},{},{},{}",
        p.pixels,
        p.ir,
        p.visible,
        or(p.ratio),
        or(p.area),
        or(p.width_visible),
        or(p.width_ir),
        or(p.offset)
    )
}
