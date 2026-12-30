//! The rows built on percentiles. A black and white point read off a percentile is not yet on the
//! scale of the model, which pins its curve at P = 0 and 1 by convention, so every such row gets
//! one shift and one scale ([`Scaling`]) before it is scored or blended. Here are also R6, which
//! pulls the proportions of the ranges towards constants ([`Proportions`]), and the two balances
//! taken over a roll ([`RollBalance`] for R4, [`RangeBalance`] for R7).

use serde::Serialize;

use crate::points::data::{median, weighted_median, Frame};
use crate::points::model::{Model, Points, Triple, MIN_RANGE};
use crate::points::rules::{training_score, Training};
use crate::points::search::nelder_mead;

/// A roll needs this many frames for a balance of its own; below it R4 is R1 and R7 is R5.
pub const ROLL_FRAMES: usize = 3;

/// One shift and one scale, the same for every channel and frame: each black point moves by
/// `shift` of its channel's range, and each range is multiplied by `scale`. P becomes
/// `(P - shift) / scale`, so what was grey stays grey.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Scaling {
    pub shift: f64,
    pub scale: f64,
}

impl Scaling {
    fn with(v: &[f64]) -> Self {
        Self {
            shift: v[0].clamp(-1.0, 1.0),
            scale: v[1].clamp(0.1, 3.0),
        }
    }

    pub fn apply(&self, points: &Points) -> Points {
        let range = points.range();
        let black: Triple = std::array::from_fn(|c| points.black[c] + self.shift * range[c]);
        Points {
            black,
            white: std::array::from_fn(|c| black[c] + (self.scale * range[c]).max(MIN_RANGE)),
        }
    }
}

/// The shift and scale of the points `own` gives with the best training score: a coarse grid,
/// then a search from its best place.
pub fn learn_scaling(
    model: &Model,
    training: &[Training],
    own: impl Fn(&Frame) -> Points,
) -> Scaling {
    let score = |v: &[f64]| {
        let scaling = Scaling::with(v);
        training_score(model, training, |f| scaling.apply(&own(f)))
    };
    let mut best = ([0.0, 1.0], score(&[0.0, 1.0]));
    for shift in -3..=3 {
        for scale in 3..=14 {
            let at = [f64::from(shift) * 0.1, f64::from(scale) * 0.1];
            let value = score(&at);
            if value < best.1 {
                best = (at, value);
            }
        }
    }
    let (v, _) = nelder_mead(score, &best.0, &[0.05, 0.05], 150);
    Scaling::with(&v)
}

/// R6: the red and blue ranges over the green one, pulled towards `ratio` by `weight` in the
/// logarithm. The green range and every black point stay.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Proportions {
    pub weight: f64,
    /// The constants the red and blue ranges over the green one are pulled towards.
    pub ratio: [f64; 2],
}

impl Proportions {
    pub fn apply(&self, points: &Points) -> Points {
        let range = points.range();
        let mut moved = *points;
        for (c, constant) in [(0, self.ratio[0]), (2, self.ratio[1])] {
            let log =
                (1.0 - self.weight) * (range[c] / range[1]).ln() + self.weight * constant.ln();
            moved.white[c] = points.black[c] + (range[1] * log.exp()).max(MIN_RANGE);
        }
        moved
    }
}

/// The proportions Nikon Scan's picture asks for on the training frames (of their own fitted
/// points): the median of each ratio with the frames' weights, so every stock has the same say.
pub fn nikon_proportions(training: &[Training]) -> [f64; 2] {
    [0, 2].map(|c| {
        let values: Vec<(f64, f64)> = training
            .iter()
            .map(|t| (t.own.range()[c] / t.own.range()[1], t.weight))
            .collect();
        weighted_median(&values)
    })
}

/// R6's constants are [`nikon_proportions`]; its weight, in steps of 0.1, is the one with the
/// best training score on the points of R5 (`levels`, the scaled picture). Ties keep the lower
/// weight, so 0 means that no pull helps. The constants go with Nikon Scan's black points while
/// R6 keeps the picture's; [`learn_searched_proportions`] shows what other constants give.
pub fn learn_proportions(model: &Model, training: &[Training], levels: Scaling) -> Proportions {
    let ratio = nikon_proportions(training);
    let mut best = (Proportions { weight: 0.0, ratio }, f64::MAX);
    for step in 0..=10 {
        let rule = Proportions {
            weight: f64::from(step) / 10.0,
            ratio,
        };
        let score = training_score(model, training, |f| rule.apply(&levels.apply(&f.picture())));
        if score < best.1 {
            best = (rule, score);
        }
    }
    best.0
}

/// For the informative row, not a candidate: R6 with its constants searched by the training
/// score, too. For each weight the two are searched from the median of the training frames' own R5
/// ratios, every stock having the same say. A weak weight with a far constant does what a strong
/// one with a near constant does, so the constants themselves say little.
pub fn learn_searched_proportions(
    model: &Model,
    training: &[Training],
    levels: Scaling,
) -> Proportions {
    let r5 = |f: &Frame| levels.apply(&f.picture());
    let start = [0, 2].map(|c| {
        let ratios: Vec<(f64, f64)> = training
            .iter()
            .map(|t| {
                let range = r5(t.frame).range();
                (range[c] / range[1], t.weight)
            })
            .collect();
        weighted_median(&ratios).max(MIN_RANGE).ln()
    });
    let with = |weight: f64, v: &[f64]| Proportions {
        weight,
        ratio: [v[0], v[1]].map(|log| log.clamp(-1.2, 1.2).exp()),
    };
    let score = |rule: Proportions| training_score(model, training, |f| rule.apply(&r5(f)));
    let none = with(0.0, &start);
    let mut best = (none, score(none));
    for step in 1..=10 {
        let weight = f64::from(step) / 10.0;
        let (v, value) = nelder_mead(|v| score(with(weight, v)), &start, &[0.1, 0.1], 100);
        if value < best.1 {
            best = (with(weight, &v), value);
        }
    }
    best.0
}

/// The median over the frames of a roll of how `value` of their points stands, red and blue,
/// against green.
fn against_green(roll: &[Points], value: impl Fn(&Points) -> Triple) -> [f64; 2] {
    [0, 2].map(|c| {
        let mut values: Vec<f64> = roll.iter().map(|p| value(p)[c] - value(p)[1]).collect();
        median(&mut values)
    })
}

/// R4's balance of a roll: the black and the white points' differences from green.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RollBalance {
    black: [f64; 2],
    white: [f64; 2],
}

impl RollBalance {
    /// The balance of a roll from the points of all its frames; `None` below [`ROLL_FRAMES`].
    pub fn of(roll: &[Points]) -> Option<Self> {
        (roll.len() >= ROLL_FRAMES).then(|| Self {
            black: against_green(roll, |p| p.black),
            white: against_green(roll, |p| p.white),
        })
    }

    /// The roll's balance around the frame's own green points.
    pub fn points(&self, own: &Points) -> Points {
        let (b, w) = (own.black[1], own.white[1]);
        let black = [b + self.black[0], b, b + self.black[1]];
        let white = [w + self.white[0], w, w + self.white[1]];
        Points {
            black,
            white: std::array::from_fn(|c| white[c].max(black[c] + MIN_RANGE)),
        }
    }
}

/// R7's balance of a roll: the black points' and the ranges' differences from green.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeBalance {
    black: [f64; 2],
    range: [f64; 2],
}

impl RangeBalance {
    /// The balance of a roll from the points of all its frames; `None` below [`ROLL_FRAMES`].
    pub fn of(roll: &[Points]) -> Option<Self> {
        (roll.len() >= ROLL_FRAMES).then(|| Self {
            black: against_green(roll, |p| p.black),
            range: against_green(roll, Points::range),
        })
    }

    /// The roll's balance around the frame's own green black point and range.
    pub fn points(&self, own: &Points) -> Points {
        let (b, r) = (own.black[1], own.range()[1]);
        let black = [b + self.black[0], b, b + self.black[1]];
        let range = [r + self.range[0], r, r + self.range[1]];
        Points {
            black,
            white: std::array::from_fn(|c| black[c] + range[c].max(MIN_RANGE)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{cells, frame, truth, truth_points};

    /// Frames whose picture percentiles are the true points put off by `off`, undone.
    fn off_scale(off: Scaling, frames: usize) -> Vec<Frame> {
        let model = truth();
        (0..frames)
            .map(|i| {
                let mut f = frame("a", "x", i, &model);
                let want = truth_points(i);
                // The inverse of `off`: black - shift / scale of the range, range / scale.
                let back = Scaling {
                    shift: -off.shift / off.scale,
                    scale: 1.0 / off.scale,
                };
                let seen = back.apply(&want);
                f.levels = std::array::from_fn(|c| {
                    let mut levels = vec![seen.white[c]; 8];
                    levels[0] = seen.black[c];
                    levels
                });
                f.cells = cells(&model, &want, i, 160);
                f
            })
            .collect()
    }

    fn training(frames: &[Frame]) -> Vec<Training<'_>> {
        frames
            .iter()
            .enumerate()
            .map(|(i, frame)| Training {
                frame,
                cells: frame.cells.clone(),
                weight: 1.0,
                own: truth_points(i),
            })
            .collect()
    }

    #[test]
    fn a_shared_shift_and_scale_are_found() {
        let off = Scaling {
            shift: -0.06,
            scale: 0.8,
        };
        let frames = off_scale(off, 3);
        let found = learn_scaling(&truth(), &training(&frames), Frame::picture);
        assert!((found.shift - off.shift).abs() < 0.01, "{found:?}");
        assert!((found.scale - off.scale).abs() < 0.01, "{found:?}");
        // The same shift and scale in every channel: a grey stays grey.
        let points = found.apply(&frames[0].picture());
        let before = frames[0].picture();
        for c in 0..3 {
            let shift = (points.black[c] - before.black[c]) / before.range()[c];
            assert!((shift - found.shift).abs() < 1e-12);
            assert!((points.range()[c] / before.range()[c] - found.scale).abs() < 1e-12);
        }
    }

    #[test]
    fn proportions_pull_red_and_blue_and_keep_green_and_black() {
        let points = Points {
            black: [0.1, 0.2, 0.3],
            white: [1.1, 2.2, 2.8],
        };
        let ratio = [0.8, 1.0];
        let none = Proportions { weight: 0.0, ratio }.apply(&points);
        assert!((none.white[0] - 1.1).abs() < 1e-12 && (none.white[2] - 2.8).abs() < 1e-12);
        let full = Proportions { weight: 1.0, ratio }.apply(&points);
        assert_eq!(full.black, points.black);
        assert_eq!(full.white[1], points.white[1]);
        assert!((full.range()[0] - 1.6).abs() < 1e-12 && (full.range()[2] - 2.0).abs() < 1e-12);
        // Half way is the geometric mean of 0.5 and 0.8.
        let half = Proportions { weight: 0.5, ratio }.apply(&points);
        assert!((half.range()[0] / half.range()[1] - 0.4f64.sqrt()).abs() < 1e-12);
    }

    #[test]
    fn the_constants_are_the_training_frames_proportions_and_the_weight_follows() {
        let model = truth();
        let exact = Scaling {
            shift: 0.0,
            scale: 1.0,
        };
        // The truth keeps red at 0.9 and blue at 1.25 of a green range of 1.1; the pictures
        // say red is as wide as green, so the whole weight goes to the constants.
        let mut frames = off_scale(exact, 3);
        for f in &mut frames {
            let green = f.levels[1][6] - f.levels[1][0];
            f.levels[0][6] = f.levels[0][0] + green;
        }
        let found = learn_proportions(&model, &training(&frames), exact);
        assert!((found.ratio[0] - 0.9 / 1.1).abs() < 1e-9, "{found:?}");
        assert!((found.ratio[1] - 1.25 / 1.1).abs() < 1e-9, "{found:?}");
        assert_eq!(found.weight, 1.0, "{found:?}");
        // With pictures that are already right, no pull is taken.
        let found = learn_proportions(&model, &training(&off_scale(exact, 3)), exact);
        let kept = found.apply(&off_scale(exact, 3)[0].picture());
        let was = off_scale(exact, 3)[0].picture();
        for (kept, was) in kept.white.iter().zip(was.white) {
            assert!((kept - was).abs() < 1e-9, "{found:?}");
        }
    }

    #[test]
    fn searched_constants_and_the_weight_that_help_are_found() {
        let model = truth();
        let exact = Scaling {
            shift: 0.0,
            scale: 1.0,
        };
        // The truth keeps red at 0.9 and blue at 1.25 of a green range of 1.1. Each picture has
        // its own wrong red and blue ranges, so only the constants themselves are right.
        let mut frames = off_scale(exact, 3);
        for (f, factor) in frames.iter_mut().zip([0.75, 1.1, 1.3]) {
            for c in [0, 2] {
                let black = f.levels[c][0];
                f.levels[c][6] = black + factor * (f.levels[c][6] - black);
            }
        }
        let found = learn_searched_proportions(&model, &training(&frames), exact);
        assert_eq!(found.weight, 1.0, "{found:?}");
        assert!((found.ratio[0] - 0.9 / 1.1).abs() < 0.03, "{found:?}");
        assert!((found.ratio[1] - 1.25 / 1.1).abs() < 0.04, "{found:?}");
        // Pictures that are already right are left alone.
        let right = off_scale(exact, 3);
        let found = learn_searched_proportions(&model, &training(&right), exact);
        let kept = found.apply(&right[0].picture());
        for (kept, was) in kept.white.iter().zip(right[0].picture().white) {
            assert!((kept - was).abs() < 0.01, "{found:?}");
        }
    }

    fn at(green: f64, red: f64, wider: f64) -> Points {
        Points {
            black: [green + red, green, green + 0.1],
            white: [green + red + 1.0 + wider, green + 1.0, green + 0.1 + 1.2],
        }
    }

    #[test]
    fn a_roll_takes_the_median_balance_and_each_frame_its_own_exposure() {
        let two = [at(0.1, 0.0, 0.0), at(0.2, 0.0, 0.0)];
        assert!(RollBalance::of(&two).is_none() && RangeBalance::of(&two).is_none());
        let roll = [at(0.1, -0.05, 0.1), at(0.2, -0.04, 0.2), at(0.3, 0.5, 0.9)];
        let own = Points {
            black: [0.0, 0.7, 0.0],
            white: [1.0, 2.7, 1.0],
        };
        let r4 = RollBalance::of(&roll).map(|b| b.points(&own));
        let r4 = r4.unwrap_or(own);
        // Black differences -0.05, -0.04, 0.5: median -0.04. White differences 0.05, 0.16, 1.4.
        assert!((r4.black[0] - 0.66).abs() < 1e-12, "{r4:?}");
        assert!((r4.white[0] - 2.86).abs() < 1e-12, "{r4:?}");
        assert!((r4.black[2] - 0.8).abs() < 1e-12 && (r4.white[2] - 3.0).abs() < 1e-12);
        let r7 = RangeBalance::of(&roll).map(|b| b.points(&own));
        let r7 = r7.unwrap_or(own);
        // Range differences: red 0.1, 0.2, 0.9 (median 0.2), blue 0.2 throughout; green is 2.
        assert_eq!((r7.black[1], r7.white[1]), (0.7, 2.7));
        assert!((r7.black[0] - 0.66).abs() < 1e-12, "{r7:?}");
        assert!((r7.range()[0] - 2.2).abs() < 1e-12, "{r7:?}");
        assert!((r7.range()[2] - 2.2).abs() < 1e-12, "{r7:?}");
    }
}
