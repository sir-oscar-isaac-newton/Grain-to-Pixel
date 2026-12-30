//! The rules that start from the film base (R1, R2) and the blend with another row's points (R3).
//! Like every rule they look only at the picture (its densities above the film base), its roll and
//! the film base; their constants are chosen on training frames by the training score
//! ([`training_score`]).

use crate::points::data::{median, Cell, Frame, FIRST_CANDIDATE, LEVEL_PERCENTILES};
use crate::points::model::{Model, Points, Triple, MIN_RANGE};
use crate::points::search::nelder_mead;

/// The share of the cells R2 takes as the ones closest to neutral.
pub const NEUTRAL_SHARE: f64 = 0.2;
/// R2 looks for neutral cells with a green P inside this.
pub const NEUTRAL_WINDOW: (f64, f64) = (0.15, 0.85);
const NEUTRAL_ROUNDS: usize = 3;
/// The strengths and bounds (in P) R2 chooses from.
const STRENGTHS: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
const BOUNDS: [f64; 5] = [0.03, 0.06, 0.1, 0.15, 0.25];

/// A training frame: the cells used for the score, and its weight in it.
#[derive(Debug, Clone)]
pub struct Training<'a> {
    pub frame: &'a Frame,
    pub cells: Vec<Cell>,
    pub weight: f64,
    /// The frame's fitted points, where the search for constants starts.
    pub own: Points,
}

/// The median CIEDE2000 of `cells` rendered with `points`.
pub fn frame_score(model: &Model, cells: &[Cell], points: &Points, gain: f64) -> f32 {
    let mut differences: Vec<f32> = cells
        .iter()
        .map(|c| model.delta_e(c.density, points, gain, c.lab))
        .collect();
    median(&mut differences)
}

/// The weighted mean over the training frames of their median differences; the weights give every
/// stock the same say.
pub fn training_score(
    model: &Model,
    training: &[Training],
    rule: impl Fn(&Frame) -> Points,
) -> f64 {
    let total: f64 = training.iter().map(|t| t.weight).sum();
    training
        .iter()
        .map(|t| t.weight * f64::from(frame_score(model, &t.cells, &rule(t.frame), 1.0)))
        .sum::<f64>()
        / total.max(1e-12)
}

/// R1: the black points sit a fixed density above the film base, the three ranges keep fixed
/// proportions, and one number, the green range, follows the picture.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct FilmBaseRule {
    /// The black points above the film base.
    pub offset: Triple,
    /// The red and blue ranges over the green one.
    pub ratio: [f64; 2],
    /// Which of [`LEVEL_PERCENTILES`] says how dense the picture gets.
    pub percentile: usize,
    /// The green range is this times the picture's high density.
    pub gain: f64,
}

impl FilmBaseRule {
    fn ratios(&self) -> Triple {
        [self.ratio[0], 1.0, self.ratio[1]]
    }

    /// The picture's high density above the black points, in units of the green range.
    fn high(&self, frame: &Frame) -> f64 {
        let ratios = self.ratios();
        let sum: f64 = (0..3)
            .map(|c| (frame.levels[c][self.percentile] - self.offset[c]) / ratios[c])
            .sum();
        (sum / 3.0).max(MIN_RANGE)
    }

    pub fn points(&self, frame: &Frame) -> Points {
        let range = self.gain * self.high(frame);
        let ratios = self.ratios();
        Points {
            black: self.offset,
            white: std::array::from_fn(|c| self.offset[c] + (ratios[c] * range).max(MIN_RANGE)),
        }
    }

    fn numbers(&self) -> Vec<f64> {
        let o = self.offset;
        vec![o[0], o[1], o[2], self.ratio[0], self.ratio[1], self.gain]
    }

    fn with(percentile: usize, v: &[f64]) -> Self {
        Self {
            offset: [v[0], v[1], v[2]],
            ratio: [v[3].clamp(0.3, 3.0), v[4].clamp(0.3, 3.0)],
            percentile,
            gain: v[5].clamp(0.05, 5.0),
        }
    }
}

/// The R1 constants with the best training score. Every candidate percentile is searched from the
/// medians of the frames' own fitted points; the best one is then searched further.
pub fn learn_film_base(model: &Model, training: &[Training]) -> FilmBaseRule {
    let middle = |value: &dyn Fn(&Training) -> f64| {
        let mut values: Vec<f64> = training.iter().map(value).collect();
        median(&mut values)
    };
    let offset: Triple = std::array::from_fn(|c| middle(&|t| t.own.black[c]));
    let ratio = [0, 2].map(|c| middle(&|t| t.own.range()[c] / t.own.range()[1]));
    let steps = [0.06, 0.06, 0.06, 0.08, 0.08, 0.12];
    let search = |percentile: usize, from: &[f64], scale: f64, evaluations: usize| {
        let steps = steps.map(|s| s * scale);
        nelder_mead(
            |v| {
                let rule = FilmBaseRule::with(percentile, v);
                training_score(model, training, |f| rule.points(f))
            },
            from,
            &steps,
            evaluations,
        )
    };
    let mut best: Option<(usize, Vec<f64>, f64)> = None;
    for percentile in FIRST_CANDIDATE..LEVEL_PERCENTILES.len() {
        let mut start = FilmBaseRule {
            offset,
            ratio,
            percentile,
            gain: 1.0,
        };
        start.gain = middle(&|t| t.own.range()[1] / start.high(t.frame));
        let (v, score) = search(percentile, &start.numbers(), 1.0, 250);
        if best.as_ref().is_none_or(|(_, _, s)| score < *s) {
            best = Some((percentile, v, score));
        }
    }
    let (percentile, v, score) =
        best.unwrap_or((FIRST_CANDIDATE, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], 0.0));
    let (again, better) = search(percentile, &v, 0.5, 350);
    FilmBaseRule::with(percentile, if better < score { &again } else { &v })
}

/// R2: R1, then the red and blue points moved so that the cells closest to neutral come out
/// neutral. With the points of R1, P is computed for every cell; of those with a green P inside
/// [`NEUTRAL_WINDOW`], the [`NEUTRAL_SHARE`] with the least `hypot(P_r - P_g, P_b - P_g)` are
/// the neutral ones, and the medians of `P_r - P_g` and `P_b - P_g` over them say how far the red
/// and blue points are off. Three rounds, each total held within `bound` (in P); `strength` of
/// the total is applied. Equal P in the three channels is grey under any matrix of the model.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct NeutralRule {
    pub strength: f64,
    pub bound: f64,
}

/// The points of `points` with the red and blue ones moved by `shift` (in P).
fn shifted(points: &Points, shift: [f64; 2]) -> Points {
    let range = points.range();
    let mut moved = *points;
    for (c, by) in [(0, shift[0]), (2, shift[1])] {
        moved.black[c] += by * range[c];
        moved.white[c] += by * range[c];
    }
    moved
}

impl NeutralRule {
    pub fn points(&self, base: &FilmBaseRule, frame: &Frame, cells: &[Cell]) -> Points {
        let start = base.points(frame);
        let mut shift = [0.0f64; 2];
        for _ in 0..NEUTRAL_ROUNDS {
            let points = shifted(&start, shift);
            let mut near: Vec<(f64, f64, f64)> = cells
                .iter()
                .filter_map(|cell| {
                    let [r, g, b] = points.positive(cell.density);
                    (g > NEUTRAL_WINDOW.0 && g < NEUTRAL_WINDOW.1)
                        .then(|| ((r - g).hypot(b - g), r - g, b - g))
                })
                .collect();
            if near.is_empty() {
                break;
            }
            near.sort_by(|a, b| a.0.total_cmp(&b.0));
            near.truncate(((near.len() as f64 * NEUTRAL_SHARE) as usize).max(1));
            let mut red: Vec<f64> = near.iter().map(|n| n.1).collect();
            let mut blue: Vec<f64> = near.iter().map(|n| n.2).collect();
            shift[0] = (shift[0] + median(&mut red)).clamp(-self.bound, self.bound);
            shift[1] = (shift[1] + median(&mut blue)).clamp(-self.bound, self.bound);
        }
        shifted(&start, shift.map(|s| s * self.strength))
    }
}

/// The R2 strength and bound with the best training score.
pub fn learn_neutral(model: &Model, training: &[Training], base: &FilmBaseRule) -> NeutralRule {
    let mut best = (
        NeutralRule {
            strength: 0.0,
            bound: BOUNDS[0],
        },
        f64::MAX,
    );
    for strength in STRENGTHS {
        for bound in BOUNDS {
            let rule = NeutralRule { strength, bound };
            let score = training_score(model, training, |f| rule.points(base, f, &f.seen));
            if score < best.1 {
                best = (rule, score);
            }
        }
    }
    best.0
}

/// R3: `weight` of the first points and the rest of R1's.
pub fn blend(weight: f64, own: &Points, rule: &Points) -> Points {
    let mix = |a: Triple, b: Triple| std::array::from_fn(|c| weight * a[c] + (1.0 - weight) * b[c]);
    Points {
        black: mix(own.black, rule.black),
        white: mix(own.white, rule.white),
    }
}

/// The R3 weight (in steps of 0.05) with the best training score; `own` says which points are
/// blended with R1's.
pub fn learn_blend(
    model: &Model,
    training: &[Training],
    base: &FilmBaseRule,
    own: impl Fn(&Frame) -> Points,
) -> f64 {
    let mut best = (0.0, f64::MAX);
    for step in 0..=20 {
        let weight = f64::from(step) / 20.0;
        let score = training_score(model, training, |f| blend(weight, &own(f), &base.points(f)));
        if score < best.1 {
            best = (weight, score);
        }
    }
    best.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{cells, frame, truth, truth_points};

    fn training<'a>(frames: &'a [Frame]) -> Vec<Training<'a>> {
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
    fn the_film_base_rule_keeps_offsets_and_proportions_and_follows_the_picture() {
        let model = truth();
        let mut picture = frame("a", "x", 0, &model);
        picture.levels = std::array::from_fn(|c| vec![[0.5, 0.6, 0.7][c]; 8]);
        let rule = FilmBaseRule {
            offset: [0.1, 0.1, 0.1],
            ratio: [0.8, 1.2],
            percentile: 3,
            gain: 2.0,
        };
        let points = rule.points(&picture);
        assert_eq!(points.black, [0.1; 3]);
        let high = (0.4 / 0.8 + 0.5 + 0.6 / 1.2) / 3.0;
        let range = points.range();
        assert!((range[1] - 2.0 * high).abs() < 1e-12, "{range:?}");
        assert!((range[0] / range[1] - 0.8).abs() < 1e-12);
        assert!((range[2] / range[1] - 1.2).abs() < 1e-12);
    }

    #[test]
    fn the_film_base_constants_are_found_on_frames_that_follow_the_rule() {
        let model = truth();
        // Frames whose true points are exactly the rule's with fixed constants.
        let frames: Vec<Frame> = (0..4)
            .map(|i| {
                let mut f = frame("a", "x", i, &model);
                let high = 0.8 + 0.15 * i as f64;
                let points = Points {
                    black: [0.12, 0.15, 0.2],
                    white: [0.12 + 0.9 * high, 0.15 + high, 0.2 + 1.15 * high],
                };
                f.cells = cells(&model, &points, i, 160);
                f.seen = f.cells.clone();
                f.levels = std::array::from_fn(|c| {
                    let ratio = [0.9, 1.0, 1.15][c];
                    vec![points.black[c] + ratio * high; 8]
                });
                f
            })
            .collect();
        let rule = learn_film_base(&model, &training(&frames));
        let score = training_score(&model, &training(&frames), |f| rule.points(f));
        assert!(score < 1.0, "{score} {rule:?}");
    }

    #[test]
    fn neutral_cells_pull_a_cast_back_but_no_further_than_the_bound() {
        let model = truth();
        let mut picture = frame("a", "x", 0, &model);
        let want = truth_points(0);
        // Greys only: the right red and blue points make every P equal.
        picture.cells = (0..100)
            .map(|i| {
                let p = 0.2 + 0.6 * f64::from(i) / 100.0;
                let density = std::array::from_fn(|c| want.black[c] + p * want.range()[c]);
                Cell {
                    density,
                    lab: model.lab(density, &want).map(|v| v as f32),
                    col: 0,
                    row: 0,
                }
            })
            .collect();
        picture.levels = std::array::from_fn(|c| vec![want.black[c] + 0.8 * want.range()[c]; 8]);
        // R1 with the right offsets and ratios but red moved by 0.05 density.
        let base = FilmBaseRule {
            offset: [want.black[0] + 0.05, want.black[1], want.black[2]],
            ratio: [
                want.range()[0] / want.range()[1],
                want.range()[2] / want.range()[1],
            ],
            percentile: 1,
            gain: 1.25,
        };
        let cast = |points: &Points| {
            let [r, g, _] = points.positive(picture.cells[50].density);
            (r - g).abs()
        };
        let full = NeutralRule {
            strength: 1.0,
            bound: 0.25,
        };
        let fixed = full.points(&base, &picture, &picture.cells);
        assert!(cast(&base.points(&picture)) > 0.04);
        assert!(cast(&fixed) < 0.005, "{}", cast(&fixed));
        let bounded = NeutralRule {
            strength: 1.0,
            bound: 0.02,
        };
        let held = bounded.points(&base, &picture, &picture.cells);
        let moved = (held.black[0] - base.offset[0]).abs() / base.points(&picture).range()[0];
        assert!((moved - 0.02).abs() < 1e-9, "{moved}");
        let none = NeutralRule {
            strength: 0.0,
            bound: 0.25,
        };
        assert_eq!(
            none.points(&base, &picture, &picture.cells),
            base.points(&picture)
        );
    }

    #[test]
    fn the_blend_mixes_and_its_weight_is_found() {
        let a = Points {
            black: [0.0; 3],
            white: [1.0; 3],
        };
        let b = Points {
            black: [0.2; 3],
            white: [2.0; 3],
        };
        let mixed = blend(0.25, &a, &b);
        assert!((mixed.black[0] - 0.15).abs() < 1e-12 && (mixed.white[2] - 1.75).abs() < 1e-12);

        // Today's points are the right ones, R1's are far off: all the weight goes to today.
        let model = truth();
        let mut frames = vec![frame("a", "x", 0, &model)];
        frames[0].today = truth_points(0);
        let off = FilmBaseRule {
            offset: [0.6; 3],
            ratio: [1.0, 1.0],
            percentile: 1,
            gain: 2.0,
        };
        assert_eq!(
            learn_blend(&model, &training(&frames), &off, |f| f.today),
            1.0
        );
    }

    /// A frame of 100 cells whose P is `tint` away from grey in red, with the true points.
    fn greys(tint: f64) -> (Frame, Points) {
        let model = truth();
        let want = truth_points(0);
        let mut picture = frame("a", "x", 0, &model);
        picture.cells = (0..100)
            .map(|i| {
                let p = 0.2 + 0.6 * f64::from(i) / 100.0;
                let at = [p + tint, p, p];
                let density = std::array::from_fn(|c| want.black[c] + at[c] * want.range()[c]);
                Cell {
                    density,
                    lab: model.lab(density, &want).map(|v| v as f32),
                    col: 0,
                    row: 0,
                }
            })
            .collect();
        picture.seen = picture.cells.clone();
        picture.levels = std::array::from_fn(|c| vec![want.black[c] + 0.8 * want.range()[c]; 8]);
        (picture, want)
    }

    #[test]
    fn neutral_constants_are_learned_from_what_helps() {
        let model = truth();
        let exact = |want: &Points, red: f64| FilmBaseRule {
            offset: [want.black[0] + red, want.black[1], want.black[2]],
            ratio: [
                want.range()[0] / want.range()[1],
                want.range()[2] / want.range()[1],
            ],
            percentile: 1,
            gain: 1.25,
        };
        // Grey cells and a red point off by 0.05 density: taking the neutral cells helps, in full.
        let (picture, want) = greys(0.0);
        let found = learn_neutral(
            &model,
            &training(std::slice::from_ref(&picture)),
            &exact(&want, 0.05),
        );
        assert_eq!(found.strength, 1.0, "{found:?}");
        assert!(found.bound >= 0.06, "{found:?}");
        // A picture with no grey in it and the right points: every correction does harm.
        let (picture, want) = greys(0.1);
        let found = learn_neutral(
            &model,
            &training(std::slice::from_ref(&picture)),
            &exact(&want, 0.0),
        );
        assert_eq!(found.strength, 0.0, "{found:?}");
    }
}
