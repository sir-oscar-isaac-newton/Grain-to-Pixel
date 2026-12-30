//! Scoring with one stock left out at a time: the curve, the matrix and every constant of a rule
//! come from the frames of the other stocks, never from test frames, and are judged on the
//! held-out stock's frames.

use gtp_core::{AppError, ErrorCode};
use serde::Serialize;

use crate::manifest::Set;
use crate::points::data::{spread, Cell, Frame};
use crate::points::fit::fit_points;
use crate::points::learn::{fit_training, learn, training_frames, with_own_points, Fold, Learned};
use crate::points::model::{Model, Points};
use crate::points::percentile::{RangeBalance, RollBalance, ROLL_FRAMES};
use crate::points::rows::*;
use crate::points::rules::{blend, frame_score};

/// Cells a frame's own points are fitted on.
pub const OWN_CELLS: usize = 600;
/// Cells the best exposure is searched on.
const EXPOSURE_CELLS: usize = 600;

/// The two matrices each row is scored with.
pub const MATRIX_NAMES: [&str; 2] = ["fitted matrix", "app's matrix"];

/// What one frame scored.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct FrameResult {
    pub name: String,
    pub roll: String,
    pub stock: String,
    pub set: Set,
    /// The roll has too few frames for a balance: R4 is R1 and R7 is R5.
    pub roll_fallback: bool,
    /// The median CIEDE2000 by matrix and row.
    pub median: [[f32; ROWS]; 2],
    /// The same with one common exposure fitted to the frame (secondary; `None` for the
    /// ceiling).
    pub exposed: [[Option<f32>; ROWS]; 2],
    /// The exposure of `exposed`, in stops.
    pub stops: [[Option<f32>; ROWS]; 2],
    pub points: [[Points; ROWS]; 2],
}

/// The overall exposure (stops) that gives the smallest median difference, and that difference.
fn best_exposure(model: &Model, cells: &[Cell], points: &Points) -> (f32, f32) {
    let few = spread(cells, EXPOSURE_CELLS);
    let score = |stops: f64| frame_score(model, &few, points, stops.exp2());
    let mut best = (0.0f64, score(0.0));
    for (step, reach) in [(0.2, 10), (0.04, 5)] {
        let centre = best.0;
        for i in -reach..=reach {
            let stops = centre + f64::from(i) * step;
            let value = score(stops);
            if value < best.1 {
                best = (stops, value);
            }
        }
    }
    (
        best.0 as f32,
        frame_score(model, cells, points, best.0.exp2()),
    )
}

/// The points of every row but the best, which is fitted, for `frame`. `roll` is every frame of
/// its roll.
fn row_points(learned: &Learned, frame: &Frame, roll: &[&Frame]) -> [Points; ROWS] {
    let of_roll = |points: &dyn Fn(&Frame) -> Points| -> Vec<Points> {
        roll.iter().map(|f| points(f)).collect()
    };
    let today = learned.today_scale.apply(&frame.today);
    let picture = frame.picture();
    let levels = learned.picture_scale.apply(&picture);
    let base = learned.film_base.points(frame);
    let steady = learned.proportions.apply(&levels);

    let mut points = [today; ROWS];
    points[R1] = base;
    points[R2] = learned
        .neutral
        .points(&learned.film_base, frame, &frame.seen);
    points[R3] = blend(learned.blend, &today, &base);
    points[R4] = RollBalance::of(&of_roll(&|f| learned.today_scale.apply(&f.today)))
        .map_or(base, |b| b.points(&today));
    points[R5] = levels;
    points[R6] = steady;
    points[R7] = RangeBalance::of(&of_roll(&|f| learned.picture_scale.apply(&f.picture())))
        .map_or(levels, |b| b.points(&levels));
    points[R1_TOLD] = learned
        .told_film_base
        .map_or(base, |rule| rule.points(frame));
    points[R6_TOLD] = learned
        .told_levels
        .map_or(steady, |(scale, rule)| rule.apply(&scale.apply(&picture)));
    points[R6_SEARCHED] = learned.searched_proportions.apply(&levels);
    points[TODAY_UNSCALED] = frame.today;
    points[R3_UNSCALED] = blend(learned.blend_unscaled, &frame.today, &base);
    points[R4_UNSCALED] =
        RollBalance::of(&of_roll(&|f| f.today)).map_or(base, |b| b.points(&frame.today));
    points[PICTURE_UNSCALED] = picture;
    points[R3_PICTURE_UNSCALED] = blend(learned.picture_blend_unscaled, &picture, &base);
    points[R4_PICTURE_UNSCALED] =
        RollBalance::of(&of_roll(&Frame::picture)).map_or(base, |b| b.points(&picture));
    points
}

/// Scores one held-out frame. The best points are fitted on the even cells of the checkerboard
/// and scored on the odd ones.
fn score_frame(
    models: &[Model; 2],
    learned: &[Learned; 2],
    frame: &Frame,
    roll: &[&Frame],
) -> FrameResult {
    let half = |parity: u16| -> Vec<Cell> {
        frame
            .cells
            .iter()
            .filter(|c| (c.col + c.row) % 2 == parity)
            .copied()
            .collect()
    };
    let (fitted_half, scored_half) = (half(0), half(1));
    let mut result = FrameResult {
        name: frame.name.clone(),
        roll: frame.roll.clone(),
        stock: frame.stock().to_string(),
        set: frame.set,
        roll_fallback: roll.len() < ROLL_FRAMES,
        median: [[0.0; ROWS]; 2],
        exposed: [[None; ROWS]; 2],
        stops: [[None; ROWS]; 2],
        points: [[frame.today; ROWS]; 2],
    };
    for m in 0..2 {
        let model = &models[m];
        let mut points = row_points(&learned[m], frame, roll);
        points[BEST] = fit_points(model, &spread(&fitted_half, OWN_CELLS), frame.picture());
        result.points[m] = points;
        for (row, p) in points.iter().enumerate() {
            let cells = if row == BEST {
                &scored_half
            } else {
                &frame.cells
            };
            result.median[m][row] = frame_score(model, cells, p, 1.0);
            if row != BEST {
                let (stops, value) = best_exposure(model, cells, p);
                result.stops[m][row] = Some(stops);
                result.exposed[m][row] = Some(value);
            }
        }
    }
    result
}

/// Which frames are to be scored.
pub type Wanted = dyn Fn(&Frame) -> bool + Sync;

/// Learns everything without `stock` and scores the usable frames of `stock` that are `wanted`.
pub fn hold_out(
    frames: &[Frame],
    stock: &str,
    wanted: &Wanted,
) -> Result<(Fold, Vec<(usize, FrameResult)>), AppError> {
    let training = training_frames(frames, Some(stock));
    if training.is_empty() {
        return Err(AppError::new(
            ErrorCode::InvalidInput,
            "Leaving a stock out needs frames of another stock to learn from.",
        )
        .with_details(stock.to_string()));
    }
    let held: Vec<usize> = (0..frames.len())
        .filter(|&i| frames[i].usable() && frames[i].stock() == stock && wanted(&frames[i]))
        .collect();
    // Only the roll's name is read, for its process.
    let roll_name = held.first().map_or(stock, |&i| frames[i].roll.as_str());

    let models = [true, false].map(|fitted| fit_training(frames, &training, fitted));
    let learned = models.map(|model| {
        let seen = with_own_points(&model, frames, &training);
        learn(&model, &seen, roll_name)
    });
    let results = held
        .iter()
        .map(|&i| {
            let frame = &frames[i];
            let roll: Vec<&Frame> = frames.iter().filter(|f| f.roll == frame.roll).collect();
            (i, score_frame(&models, &learned, frame, &roll))
        })
        .collect();
    let fold = Fold {
        stock: stock.to_string(),
        training: training
            .iter()
            .map(|&(i, _)| frames[i].name.clone())
            .collect(),
        models,
        learned,
    };
    Ok((fold, results))
}

/// `fold` of every stock, at most `threads` at once. A fold that fails or panics is an error: a
/// stock must not go missing from the report unnoticed.
fn run_folds<T: Send>(
    stocks: &[&str],
    threads: usize,
    fold: impl Fn(&str) -> Result<T, AppError> + Sync,
    note: &mut dyn FnMut(&str),
) -> Result<Vec<T>, AppError> {
    let mut done = Vec::new();
    for group in stocks.chunks(threads.max(1)) {
        note(&format!("holding out {}", group.join(", ")));
        let finished: Vec<Result<T, AppError>> = std::thread::scope(|scope| {
            let running: Vec<_> = group
                .iter()
                .map(|&stock| {
                    let fold = &fold;
                    (stock, scope.spawn(move || fold(stock)))
                })
                .collect();
            running
                .into_iter()
                .map(|(stock, thread)| {
                    thread.join().unwrap_or_else(|_| {
                        Err(AppError::internal(format!("the fold of {stock} failed")))
                    })
                })
                .collect()
        });
        for result in finished {
            done.push(result?);
        }
    }
    Ok(done)
}

/// The results must be those of exactly the usable frames that were wanted.
fn check_complete(
    frames: &[Frame],
    wanted: &Wanted,
    results: &[(usize, FrameResult)],
) -> Result<(), AppError> {
    let expected = frames.iter().filter(|f| f.usable() && wanted(f)).count();
    if results.len() == expected {
        Ok(())
    } else {
        Err(AppError::internal(format!(
            "{} results for {expected} usable frames",
            results.len()
        )))
    }
}

/// Every stock with a wanted frame held out in turn, at most `threads` at once. The results are
/// in the frames' order.
pub fn score(
    frames: &[Frame],
    threads: usize,
    wanted: &Wanted,
    note: &mut dyn FnMut(&str),
) -> Result<(Vec<Fold>, Vec<FrameResult>), AppError> {
    let mut stocks: Vec<&str> = Vec::new();
    for frame in frames.iter().filter(|f| f.usable() && wanted(f)) {
        if !stocks.contains(&frame.stock()) {
            stocks.push(frame.stock());
        }
    }
    let done = run_folds(
        &stocks,
        threads,
        |stock| hold_out(frames, stock, wanted),
        note,
    )?;
    let mut folds = Vec::new();
    let mut results = Vec::new();
    for (fold, scored) in done {
        folds.push(fold);
        results.extend(scored);
    }
    check_complete(frames, wanted, &results)?;
    results.sort_by_key(|(i, _)| *i);
    Ok((folds, results.into_iter().map(|(_, r)| r).collect()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::testing::{cells, frame, truth, truth_points};

    fn frames_of(rolls: &[&str]) -> Vec<Frame> {
        let model = truth();
        rolls
            .iter()
            .enumerate()
            .map(|(i, roll)| frame(&format!("f{i}"), roll, i, &model))
            .collect()
    }

    fn frames() -> Vec<Frame> {
        frames_of(&[
            "Alpha C41",
            "Alpha C41",
            "Beta ECN2",
            "Beta ECN2 / A",
            "Beta ECN2 / A",
            "Gamma C41",
        ])
    }

    /// `frame` with Nikon Scan's colours made something else.
    fn recoloured(frame: &Frame) -> Frame {
        let mut other = frame.clone();
        for cell in other.cells.iter_mut().chain(&mut other.seen) {
            cell.lab = [100.0 - cell.lab[0], cell.lab[2], cell.lab[1] + 20.0];
        }
        other
    }

    fn all(_: &Frame) -> bool {
        true
    }

    fn held(frames: &[Frame], stock: &str) -> (Fold, Vec<(usize, FrameResult)>) {
        hold_out(frames, stock, &all).unwrap()
    }

    #[test]
    fn nikons_colours_of_the_held_out_stock_change_nothing_that_is_learned() {
        let frames = frames();
        let changed: Vec<Frame> = frames
            .iter()
            .map(|f| {
                if f.stock() == "Beta ECN2" {
                    recoloured(f)
                } else {
                    f.clone()
                }
            })
            .collect();
        let (fold, results) = held(&frames, "Beta ECN2");
        let (other_fold, other_results) = held(&changed, "Beta ECN2");
        assert_eq!(fold.training, ["f0", "f1", "f5"]);
        assert_eq!(results.iter().map(|r| r.0).collect::<Vec<_>>(), [2, 3, 4]);
        assert_eq!(fold, other_fold);
        for ((_, a), (_, b)) in results.iter().zip(&other_results) {
            for m in 0..2 {
                // Every row's points but the best, which is fitted to the colours.
                assert_eq!(a.points[m][1..], b.points[m][1..]);
                assert_ne!(a.median[m][TODAY], b.median[m][TODAY]);
            }
            assert!(a.median[0][BEST] < 1.5, "{:?}", a.median);
            assert!(a.median[0][BEST] <= a.median[0][TODAY]);
            assert!(a.exposed[0][TODAY] <= Some(a.median[0][TODAY]));
            assert!(a.exposed[0][BEST].is_none());
        }
    }

    #[test]
    fn test_frames_never_influence_a_fold_and_are_scored_with_their_stock_held_out() {
        let without = frames();
        let model = truth();
        // Test frames of a stock that is learned from, and of the one held out.
        let mut with = without.clone();
        for (i, roll) in ["Alpha C41 / T", "Beta ECN2 / T"].iter().enumerate() {
            let mut test = recoloured(&frame(&format!("t{i}"), roll, 7 + i, &model));
            test.set = Set::Test;
            with.push(test);
        }
        for stock in ["Beta ECN2", "Gamma C41"] {
            assert_eq!(held(&without, stock).0, held(&with, stock).0, "{stock}");
        }
        let (fold, results) = held(&with, "Beta ECN2");
        assert!(fold.training.iter().all(|n| !n.starts_with('t')));
        let test = results.iter().find(|(_, r)| r.name == "t1").unwrap();
        assert_eq!(test.1.set, Set::Test);
        // A stock with test frames only is scored too, from the others.
        let mut only = without.clone();
        only[5].set = Set::Test;
        let (fold, results) = held(&only, "Gamma C41");
        assert_eq!((fold.training.len(), results.len()), (5, 1));
    }

    #[test]
    fn a_rule_told_the_process_learns_from_that_process_alone() {
        let mut frames = frames_of(&["Alpha C41", "Beta ECN2", "Gamma C41", "Delta ECN2"]);
        // The other ECN-2 stock has its own proportions, which the told rules must take.
        let model = truth();
        let mut wide = truth_points(3);
        wide.white[0] += 0.3;
        frames[3].cells = cells(&model, &wide, 3, 160);
        frames[3].seen = frames[3].cells.clone();
        let (fold, _) = held(&frames, "Beta ECN2");
        for learned in &fold.learned {
            assert!(learned.told_film_base.is_some());
            let (_, told) = learned.told_levels.unwrap();
            assert!(
                told.ratio[0] > learned.proportions.ratio[0] + 0.1,
                "{told:?}"
            );
        }

        // No ECN-2 stock to learn from: the told rows are the rules themselves.
        let (fold, results) = held(&frames[..3], "Beta ECN2");
        for m in 0..2 {
            assert!(fold.learned[m].told_film_base.is_none());
            assert!(fold.learned[m].told_levels.is_none());
            for (_, r) in &results {
                assert_eq!(r.points[m][R1_TOLD], r.points[m][R1]);
                assert_eq!(r.points[m][R6_TOLD], r.points[m][R6]);
            }
        }
    }

    #[test]
    fn the_best_points_are_fitted_on_one_half_and_scored_on_the_other() {
        let model = truth();
        let mut frames = frames();
        // The odd cells of one frame follow other points than the even ones.
        let want = truth_points(5);
        let mut other = want;
        other.black = other.black.map(|b| b + 0.25);
        other.white = other.white.map(|w| w + 0.25);
        for cell in &mut frames[5].cells {
            if (cell.col + cell.row) % 2 == 1 {
                cell.lab = model.lab(cell.density, &other).map(|v| v as f32);
            }
        }
        let (_, results) = held(&frames, "Gamma C41");
        let result = &results[0].1;
        let best = result.points[0][BEST];
        for c in 0..3 {
            assert!((best.black[c] - want.black[c]).abs() < 0.08, "{best:?}");
        }
        assert!(result.median[0][BEST] > 5.0, "{}", result.median[0][BEST]);
    }

    #[test]
    fn a_roll_under_three_frames_falls_back_to_the_rule_without_it() {
        // Alpha's roll has two frames; Beta's roll A has two and its plain roll one.
        let (_, results) = held(&frames(), "Alpha C41");
        for (_, r) in &results {
            assert!(r.roll_fallback);
            for points in r.points {
                assert_eq!(points[R4], points[R1]);
                assert_eq!(points[R7], points[R5]);
                assert_eq!(points[R4_UNSCALED], points[R1]);
            }
        }
        let three = frames_of(&["Alpha C41", "Alpha C41", "Alpha C41", "Gamma C41"]);
        let (fold, results) = held(&three, "Alpha C41");
        for (i, r) in &results {
            assert!(!r.roll_fallback);
            for m in 0..2 {
                assert_ne!(r.points[m][R4], r.points[m][R1]);
                // R7 keeps the frame's own green and takes red against green from the roll.
                let (own, got) = (r.points[m][R5], r.points[m][R7]);
                assert_eq!(own.black[1], got.black[1]);
                assert!((own.range()[1] - got.range()[1]).abs() < 1e-12);
                let scale = fold.learned[m].picture_scale;
                let mut roll: Vec<f64> = three[..3]
                    .iter()
                    .map(|f| {
                        let p = scale.apply(&f.picture());
                        p.black[0] - p.black[1]
                    })
                    .collect();
                roll.sort_by(f64::total_cmp);
                let balance = got.black[0] - got.black[1];
                assert!((balance - roll[1]).abs() < 1e-12, "frame {i}");
            }
        }
    }

    #[test]
    fn a_fold_that_fails_or_goes_missing_is_an_error() {
        let stocks = ["a", "b", "c"];
        let ok = run_folds(&stocks, 2, |s| Ok(s.to_string()), &mut |_| {});
        assert_eq!(ok.unwrap(), stocks);
        let panicked = run_folds(
            &stocks,
            2,
            |s| {
                if s == "b" {
                    unreachable!("a fold that panics");
                }
                Ok(())
            },
            &mut |_| {},
        );
        assert!(panicked.is_err());
        let failed: Result<Vec<()>, _> =
            run_folds(&stocks, 1, |s| Err(AppError::internal(s)), &mut |_| {});
        assert!(failed.is_err());
        // Results short of the usable frames are refused.
        let frames = frames();
        let (_, mut results) = held(&frames, "Gamma C41");
        let gamma = |f: &Frame| f.stock() == "Gamma C41";
        assert!(check_complete(&frames, &gamma, &results).is_ok());
        results.pop();
        assert!(check_complete(&frames, &gamma, &results).is_err());
        // One stock alone leaves nothing to learn from.
        assert!(score(&frames_of(&["Alpha C41"]), 2, &all, &mut |_| {}).is_err());
    }
}
