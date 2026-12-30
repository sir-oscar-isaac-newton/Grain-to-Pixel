//! Artificial frames with a known model and points, for the tests.

use crate::manifest::Set;
use crate::points::data::{Cell, Frame};
use crate::points::model::{curve_knots, initial_curve, lab_d50, matrix_from, Model, Points};

/// A model that is neither the start of the search nor the app's.
pub fn truth() -> Model {
    let mut theta = initial_curve();
    theta[0] -= 0.5;
    theta[2] += 0.3;
    theta[6] -= 0.3;
    Model {
        knots: curve_knots(&theta),
        matrix: matrix_from(&[-0.45, -0.05, -0.1, -0.05, 0.0, -0.2]),
    }
}

/// The points of artificial frame `frame`: a film-like balance that moves a little per frame.
pub fn truth_points(frame: usize) -> Points {
    let shift = (frame % 3) as f64 * 0.04;
    let black = [0.10 + shift, 0.14 + shift, 0.18 + shift];
    Points {
        black,
        white: [black[0] + 0.9, black[1] + 1.1, black[2] + 1.25],
    }
}

/// A fixed sequence of numbers from 0 to 1.
pub fn noise(i: usize) -> f64 {
    let mut v = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x1234_5678;
    v ^= v >> 31;
    v = v.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    v ^= v >> 29;
    (v % 1_000_000) as f64 / 1e6
}

/// `count` cells of frame `frame`: a shared brightness with colour around it, rendered by `model`
/// with `points`.
pub fn cells(model: &Model, points: &Points, frame: usize, count: usize) -> Vec<Cell> {
    (0..count)
        .map(|i| {
            let at = frame * 100_003 + i * 4;
            let level = noise(at) * 1.05;
            let range = points.range();
            let density = std::array::from_fn(|c| {
                let colour = (noise(at + 1 + c) - 0.5) * 0.35;
                points.black[c] + (level + colour).clamp(0.0, 1.2) * range[c]
            });
            let lab = lab_d50(model.linear(density, points, 1.0)).map(|v| v as f32);
            Cell {
                density,
                lab,
                col: (i % 16) as u16,
                row: (i / 16) as u16,
            }
        })
        .collect()
}

/// An artificial frame whose "today" points are off by a little.
pub fn frame(name: &str, roll: &str, index: usize, model: &Model) -> Frame {
    let want = truth_points(index);
    let cells = cells(model, &want, index, 160);
    let today = Points {
        black: want.black.map(|b| b - 0.03),
        white: want.white.map(|w| w + 0.08),
    };
    let levels = std::array::from_fn(|c| {
        let mut values: Vec<f64> = cells.iter().map(|cell| cell.density[c]).collect();
        values.sort_by(f64::total_cmp);
        crate::points::data::LEVEL_PERCENTILES
            .iter()
            .map(|p| values[((values.len() - 1) as f32 * p / 100.0).round() as usize])
            .collect()
    });
    Frame {
        name: name.to_string(),
        roll: roll.to_string(),
        set: Set::First,
        base: [0.8, 0.45, 0.3],
        seen: cells.clone(),
        cells,
        today,
        levels,
        left_out: None,
    }
}
