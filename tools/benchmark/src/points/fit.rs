//! The fits: the tone curve and the matrix together with the points of every training frame, and
//! the points of one frame for a given curve and matrix.
//!
//! The residuals are the CIELAB differences of the cells, weighted so that a difference beyond
//! [`HUBER_DELTA`] counts linearly (Huber). Each block (frame) has a weight that is divided over
//! its cells. A frame's points are six numbers relative to the points the search starts from: the
//! black points moved by a share of that range, and the logarithm of the range's factor.

use crate::points::data::Cell;
use crate::points::lm::{minimize, Problem};
use crate::points::model::{
    curve_knots, default_off_diagonals, initial_curve, lab_d50, matrix_from, Matrix, Model, Points,
    CURVE_PARAMS, KNOTS, MATRIX_PARAMS,
};

/// A Lab difference beyond this counts linearly, not squared.
pub const HUBER_DELTA: f64 = 6.0;
/// The penalty on the bends of the curve.
pub const SMOOTHNESS: f64 = 3.0;
/// The weak pull of a frame's points towards where they start, so that a channel the picture says
/// little about stays put.
pub const POINTS_PRIOR: f64 = 0.02;
/// The weak pull of the matrix towards the app's own.
const MATRIX_PRIOR: f64 = 1e-3;
/// Removes the free offset of the curve's increments.
const CURVE_PRIOR: f64 = 1e-5;
const MODEL_ITERATIONS: usize = 40;
const POINT_ITERATIONS: usize = 40;

/// One training frame.
#[derive(Debug, Clone)]
pub struct Block {
    pub cells: Vec<Cell>,
    /// Where the search for the frame's points starts (the picture's own percentiles).
    pub start: Points,
    pub weight: f64,
}

/// The points that the six numbers `local` describe, relative to `start`.
fn points_of(start: &Points, local: &[f64]) -> Points {
    let range = start.range();
    let black = std::array::from_fn(|c| start.black[c] + local[c] * range[c]);
    let white = std::array::from_fn(|c| {
        start.black[c] + local[c] * range[c] + range[c] * local[3 + c].clamp(-3.0, 3.0).exp()
    });
    Points { black, white }
}

fn cell_residuals(model: &Model, points: &Points, block: &Block, out: &mut Vec<f64>) {
    let weight = (block.weight / block.cells.len().max(1) as f64).sqrt();
    for cell in &block.cells {
        let lab = lab_d50(model.linear(cell.density, points, 1.0));
        let e: [f64; 3] = std::array::from_fn(|i| lab[i] - f64::from(cell.lab[i]));
        let length = (e[0] * e[0] + e[1] * e[1] + e[2] * e[2]).sqrt();
        let w = weight * (HUBER_DELTA / length.max(HUBER_DELTA)).sqrt();
        out.extend(e.map(|v| v * w));
    }
    let prior = (POINTS_PRIOR * block.weight).sqrt();
    let range = block.start.range();
    for c in 0..3 {
        out.push(prior * (points.black[c] - block.start.black[c]) / range[c]);
        out.push(prior * ((points.white[c] - points.black[c]) / range[c]).ln());
    }
}

struct Joint<'a> {
    blocks: &'a [Block],
    /// The matrix when it is not fitted.
    fixed: Option<Matrix>,
}

impl Joint<'_> {
    fn model(&self, global: &[f64]) -> Model {
        Model {
            knots: curve_knots(&global[..CURVE_PARAMS]),
            matrix: self
                .fixed
                .unwrap_or_else(|| matrix_from(&global[CURVE_PARAMS..])),
        }
    }
}

impl Problem for Joint<'_> {
    fn globals(&self) -> usize {
        CURVE_PARAMS
            + if self.fixed.is_some() {
                0
            } else {
                MATRIX_PARAMS
            }
    }

    fn locals(&self) -> usize {
        6
    }

    fn blocks(&self) -> usize {
        self.blocks.len()
    }

    fn block(&self, block: usize, global: &[f64], local: &[f64], out: &mut Vec<f64>) {
        let block = &self.blocks[block];
        cell_residuals(
            &self.model(global),
            &points_of(&block.start, local),
            block,
            out,
        );
    }

    fn shared(&self, global: &[f64], out: &mut Vec<f64>) {
        let knots = self.model(global).knots;
        let slope = |i: usize| (knots[i + 1] - knots[i]) / (KNOTS[i + 1] - KNOTS[i]);
        for i in 0..KNOTS.len() - 2 {
            let bend = (slope(i + 1) - slope(i)) * (KNOTS[i + 2] - KNOTS[i]) / 2.0;
            out.push(SMOOTHNESS.sqrt() * bend);
        }
        out.extend(
            global[..CURVE_PARAMS]
                .iter()
                .map(|t| CURVE_PRIOR.sqrt() * t),
        );
        if self.fixed.is_none() {
            let start = default_off_diagonals();
            out.extend(
                global[CURVE_PARAMS..]
                    .iter()
                    .zip(start)
                    .map(|(m, d)| MATRIX_PRIOR.sqrt() * (m - d)),
            );
        }
    }
}

/// The model (curve, and matrix unless `fixed` gives it) that fits the frames best, each with its
/// own points, and those points in the frames' order.
pub fn fit_model(blocks: &[Block], fixed: Option<Matrix>) -> (Model, Vec<Points>) {
    let joint = Joint { blocks, fixed };
    let mut x = initial_curve().to_vec();
    if fixed.is_none() {
        x.extend(default_off_diagonals());
    }
    let globals = x.len();
    x.resize(globals + 6 * blocks.len(), 0.0);
    minimize(&joint, &mut x, MODEL_ITERATIONS);
    let points = blocks
        .iter()
        .zip(x[globals..].as_chunks::<6>().0)
        .map(|(block, local)| points_of(&block.start, local))
        .collect();
    (joint.model(&x[..globals]), points)
}

struct Single<'a> {
    model: &'a Model,
    block: Block,
}

impl Problem for Single<'_> {
    fn globals(&self) -> usize {
        0
    }
    fn locals(&self) -> usize {
        6
    }
    fn blocks(&self) -> usize {
        1
    }
    fn block(&self, _: usize, _: &[f64], local: &[f64], out: &mut Vec<f64>) {
        let points = points_of(&self.block.start, local);
        cell_residuals(self.model, &points, &self.block, out);
    }
}

/// The points that render `cells` closest to the reference with `model`, searched from `start`.
pub fn fit_points(model: &Model, cells: &[Cell], start: Points) -> Points {
    let single = Single {
        model,
        block: Block {
            cells: cells.to_vec(),
            start,
            weight: 1.0,
        },
    };
    let mut local = [0.0; 6];
    minimize(&single, &mut local, POINT_ITERATIONS);
    points_of(&start, &local)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{cells, truth, truth_points};

    #[test]
    fn the_points_of_a_frame_are_recovered_for_a_known_model() {
        let model = truth();
        let want = truth_points(1);
        let cells = cells(&model, &want, 1, 240);
        let start = Points {
            black: want.black.map(|b| b - 0.08),
            white: want.white.map(|w| w + 0.15),
        };
        let got = fit_points(&model, &cells, start);
        for c in 0..3 {
            assert!((got.black[c] - want.black[c]).abs() < 0.02, "{got:?}");
            assert!((got.white[c] - want.white[c]).abs() < 0.02, "{got:?}");
        }
    }

    #[test]
    fn a_known_curve_matrix_and_points_are_recovered_together() {
        let model = truth();
        let blocks: Vec<Block> = (0..4)
            .map(|frame| {
                let want = truth_points(frame);
                Block {
                    cells: cells(&model, &want, frame, 200),
                    start: Points {
                        black: want.black.map(|b| b - 0.05),
                        white: want.white.map(|w| w + 0.1),
                    },
                    weight: 0.25,
                }
            })
            .collect();
        let (got, points) = fit_model(&blocks, None);
        for p in [0.1, 0.3, 0.5, 0.7, 0.9] {
            let (a, b) = (got.tone(p).powf(1.0 / 2.2), model.tone(p).powf(1.0 / 2.2));
            assert!((a - b).abs() < 0.03, "curve at {p}: {a} vs {b}");
        }
        for r in 0..3 {
            for c in 0..3 {
                let (a, b) = (got.matrix[r][c], model.matrix[r][c]);
                assert!((a - b).abs() < 0.08, "{:?}", got.matrix);
            }
        }
        for (frame, got) in points.iter().enumerate() {
            let want = truth_points(frame);
            for c in 0..3 {
                assert!((got.black[c] - want.black[c]).abs() < 0.05, "{got:?}");
                assert!((got.white[c] - want.white[c]).abs() < 0.08, "{got:?}");
            }
        }
    }
}
