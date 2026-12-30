//! What one fold learns: from which frames, the curve and matrix, and every rule's constants.
//! Test frames are never among them.

use std::collections::BTreeMap;

use serde::Serialize;

use crate::manifest::Set;
use crate::points::data::{process_of, spread, Frame};
use crate::points::fit::{fit_model, fit_points, Block};
use crate::points::model::{default_off_diagonals, matrix_from, Model};
use crate::points::percentile::{
    learn_proportions, learn_scaling, learn_searched_proportions, Proportions, Scaling,
};
use crate::points::rules::{
    learn_blend, learn_film_base, learn_neutral, FilmBaseRule, NeutralRule, Training,
};

/// At most this many frames of a stock are fitted and learned from; they are spread over the
/// stock's frames, so over its rolls.
pub const FIT_FRAMES_PER_STOCK: usize = 8;
/// Cells of a training frame in the fit of curve and matrix.
pub const FIT_CELLS: usize = 300;
/// Cells of a training frame in the search for a rule's constants.
pub const CONSTANT_CELLS: usize = 200;
/// The frames a fit learns from, each with its weight: the usable frames that are not test
/// frames, of every stock but `held_out`, at most [`FIT_FRAMES_PER_STOCK`] of each, every stock
/// weighing the same.
pub fn training_frames(frames: &[Frame], held_out: Option<&str>) -> Vec<(usize, f64)> {
    let mut stocks: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, frame) in frames.iter().enumerate() {
        if frame.usable() && frame.set != Set::Test && Some(frame.stock()) != held_out {
            stocks.entry(frame.stock()).or_default().push(i);
        }
    }
    let count = stocks.len() as f64;
    stocks
        .values()
        .flat_map(|list| {
            let chosen = spread(list, FIT_FRAMES_PER_STOCK);
            let weight = 1.0 / (count * chosen.len() as f64);
            chosen.into_iter().map(move |i| (i, weight))
        })
        .collect()
}

/// The fit of curve and matrix (or of the curve alone with the app's matrix) on `training`.
pub fn fit_training(frames: &[Frame], training: &[(usize, f64)], fitted: bool) -> Model {
    let blocks: Vec<Block> = training
        .iter()
        .map(|&(i, weight)| Block {
            cells: spread(&frames[i].cells, FIT_CELLS),
            start: frames[i].picture(),
            weight,
        })
        .collect();
    let fixed = (!fitted).then(|| matrix_from(&default_off_diagonals()));
    fit_model(&blocks, fixed).0
}

/// The constants of the rules with one matrix.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Learned {
    /// The shift and scale of today's points, and of the picture's percentiles (R5).
    pub today_scale: Scaling,
    pub picture_scale: Scaling,
    pub film_base: FilmBaseRule,
    pub neutral: NeutralRule,
    /// R3's weight of today's scaled points.
    pub blend: f64,
    /// The weights of the unscaled blends, of today's points and of the picture's percentiles.
    pub blend_unscaled: f64,
    pub picture_blend_unscaled: f64,
    /// R6, and R6 with searched constants (informative).
    pub proportions: Proportions,
    pub searched_proportions: Proportions,
    /// R1 and R6 told the process; `None` when no training frame is of that process (the rule
    /// itself is used).
    pub told_film_base: Option<FilmBaseRule>,
    pub told_levels: Option<(Scaling, Proportions)>,
}

/// What was learned with one stock left out.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Fold {
    pub stock: String,
    /// The frames learned from.
    pub training: Vec<String>,
    pub models: [Model; 2],
    /// By matrix.
    pub learned: [Learned; 2],
}

/// The training frames as the search for constants sees them.
pub fn with_own_points<'a>(
    model: &Model,
    frames: &'a [Frame],
    training: &[(usize, f64)],
) -> Vec<Training<'a>> {
    training
        .iter()
        .map(|&(i, weight)| {
            let frame = &frames[i];
            Training {
                frame,
                cells: spread(&frame.cells, CONSTANT_CELLS),
                weight,
                own: fit_points(model, &spread(&frame.cells, FIT_CELLS), frame.picture()),
            }
        })
        .collect()
}

/// Every constant, from the training frames; those told the process from the ones among them of
/// the process of `roll`.
pub fn learn(model: &Model, training: &[Training], roll: &str) -> Learned {
    let process = process_of(roll);
    let alike: Vec<Training> = training
        .iter()
        .filter(|t| process.is_some() && process_of(&t.frame.roll) == process)
        .cloned()
        .collect();
    let today_scale = learn_scaling(model, training, |f| f.today);
    let picture_scale = learn_scaling(model, training, Frame::picture);
    let film_base = learn_film_base(model, training);
    Learned {
        today_scale,
        picture_scale,
        film_base,
        neutral: learn_neutral(model, training, &film_base),
        blend: learn_blend(model, training, &film_base, |f| today_scale.apply(&f.today)),
        blend_unscaled: learn_blend(model, training, &film_base, |f| f.today),
        picture_blend_unscaled: learn_blend(model, training, &film_base, Frame::picture),
        proportions: learn_proportions(model, training, picture_scale),
        searched_proportions: learn_searched_proportions(model, training, picture_scale),
        told_film_base: (!alike.is_empty()).then(|| learn_film_base(model, &alike)),
        told_levels: (!alike.is_empty()).then(|| {
            let scale = learn_scaling(model, &alike, Frame::picture);
            (scale, learn_proportions(model, &alike, scale))
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{frame, truth};

    fn frames_of(rolls: &[&str]) -> Vec<Frame> {
        let model = truth();
        rolls
            .iter()
            .enumerate()
            .map(|(i, roll)| frame(&format!("f{i}"), roll, i, &model))
            .collect()
    }

    /// `frame` with Nikon Scan's colours made something else.
    fn recoloured(frame: &Frame) -> Frame {
        let mut other = frame.clone();
        for cell in &mut other.cells {
            cell.lab = [100.0 - cell.lab[0], cell.lab[2], cell.lab[1] + 20.0];
        }
        other
    }

    #[test]
    fn holding_a_stock_out_leaves_out_all_its_rolls_and_every_test_frame() {
        let mut frames = frames_of(&[
            "Alpha C41",
            "Alpha C41",
            "Beta ECN2",
            "Beta ECN2 / A",
            "Beta ECN2 / A",
            "Gamma C41",
        ]);
        let training = training_frames(&frames, Some("Beta ECN2"));
        let chosen: Vec<usize> = training.iter().map(|t| t.0).collect();
        assert_eq!(chosen, [0, 1, 5]);
        // Every stock weighs the same, whatever its number of frames.
        assert!((training[0].1 - 0.25).abs() < 1e-12 && (training[2].1 - 0.5).abs() < 1e-12);
        // A frame left out of the report is not learned from, and a test frame never.
        frames[0].left_out = Some("no".into());
        frames[1].set = Set::Test;
        frames[2].set = Set::More;
        let chosen: Vec<usize> = training_frames(&frames, None).iter().map(|t| t.0).collect();
        assert_eq!(chosen, [2, 3, 4, 5]);
        // A large stock is capped.
        let many = frames_of(&["Many / A"; 30]);
        assert_eq!(training_frames(&many, None).len(), FIT_FRAMES_PER_STOCK);
    }

    #[test]
    fn the_constants_told_the_process_are_those_of_that_process_frames_only() {
        let frames = frames_of(&["Alpha C41", "Delta ECN2", "Gamma C41"]);
        let model = truth();
        let training: Vec<(usize, f64)> = vec![(0, 0.3), (1, 0.3), (2, 0.3)];
        let seen = with_own_points(&model, &frames, &training);
        let learned = learn(&model, &seen, "Beta ECN2");
        let mut changed = frames.clone();
        changed[0] = recoloured(&frames[0]);
        changed[2] = recoloured(&frames[2]);
        let seen = with_own_points(&model, &changed, &training);
        let other = learn(&model, &seen, "Beta ECN2");
        assert_ne!(learned.film_base, other.film_base);
        assert_eq!(learned.told_film_base, other.told_film_base);
        assert_eq!(learned.told_levels, other.told_levels);
    }
}
