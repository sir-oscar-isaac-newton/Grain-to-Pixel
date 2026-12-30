//! The rows summed up over the frames of a set, and held against the pass mark.

use serde::Serialize;

use crate::manifest::Set;
use crate::points::rows::{BEST, CANDIDATES, R5, ROWS, TODAY};
use crate::points::score::FrameResult;

/// The sets, in the order of the tables.
pub const SETS: [Set; 3] = [Set::First, Set::More, Set::Test];
/// The sets the pass mark is computed for.
pub const JUDGED_SETS: [Set; 2] = [Set::First, Set::Test];
/// The pass mark, fixed before measuring: the median of the frames' medians at most this.
pub const PASS_MEDIAN: f32 = 5.0;
/// ... and no frame worse than with today's points by more than this.
pub const PASS_LOSS: f32 = 2.0;

pub fn set_name(set: Set) -> &'static str {
    match set {
        Set::First => "first set",
        Set::More => "more",
        Set::Test => "test",
    }
}

/// The median of `values`: the middle one, or the mean of the two middle ones; 0 when empty.
pub fn middle(values: &[f32]) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_unstable_by(f32::total_cmp);
    let n = sorted.len();
    if n == 0 {
        0.0
    } else {
        (sorted[(n - 1) / 2] + sorted[n / 2]) / 2.0
    }
}

/// Frames' values summed up.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Group {
    pub frames: usize,
    pub median: f32,
    pub worst: f32,
}

pub fn group(values: &[f32]) -> Group {
    Group {
        frames: values.len(),
        median: middle(values),
        worst: values.iter().copied().fold(0.0, f32::max),
    }
}

/// One row summed up over the frames of one set.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Summary {
    pub all: Group,
    /// Every stock of the set, with its frames and median.
    pub stocks: Vec<(String, Group)>,
    /// The mean of the stocks' medians, each stock counting once.
    pub equal_weight: f32,
}

/// Sums up `value` of every frame of `set`.
pub fn summary(results: &[FrameResult], set: Set, value: impl Fn(&FrameResult) -> f32) -> Summary {
    let chosen: Vec<&FrameResult> = results.iter().filter(|r| r.set == set).collect();
    let of = |wanted: &dyn Fn(&FrameResult) -> bool| -> Vec<f32> {
        chosen
            .iter()
            .filter(|r| wanted(r))
            .map(|r| value(r))
            .collect()
    };
    let mut names: Vec<&str> = Vec::new();
    for r in &chosen {
        if !names.contains(&r.stock.as_str()) {
            names.push(&r.stock);
        }
    }
    let stocks: Vec<(String, Group)> = names
        .iter()
        .map(|name| (name.to_string(), group(&of(&|r| r.stock == *name))))
        .collect();
    let equal_weight =
        stocks.iter().map(|(_, g)| g.median).sum::<f32>() / stocks.len().max(1) as f32;
    Summary {
        all: group(&of(&|_| true)),
        stocks,
        equal_weight,
    }
}

/// How a rule stands against the pass mark, held against another row (today's).
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct PassMark {
    pub median: f32,
    pub median_ok: bool,
    pub worst: f32,
    /// The worst frame of the row held against.
    pub other_worst: f32,
    pub worst_ok: bool,
    /// The largest amount a frame is worse than in the row held against (negative: none is).
    pub largest_loss: f32,
    pub loss_ok: bool,
}

impl PassMark {
    pub fn passes(&self) -> bool {
        self.median_ok && self.worst_ok && self.loss_ok
    }
}

/// The pass mark of a rule's medians against another row's of the same frames; `None` without
/// frames.
pub fn pass_mark(rule: &[f32], other: &[f32]) -> Option<PassMark> {
    if rule.is_empty() || rule.len() != other.len() {
        return None;
    }
    let (r, o) = (group(rule), group(other));
    let largest_loss = rule
        .iter()
        .zip(other)
        .map(|(a, b)| a - b)
        .fold(f32::MIN, f32::max);
    Some(PassMark {
        median: r.median,
        median_ok: r.median <= PASS_MEDIAN,
        worst: r.worst,
        other_worst: o.worst,
        worst_ok: r.worst < o.worst,
        largest_loss,
        loss_ok: largest_loss <= PASS_LOSS,
    })
}

/// One candidate judged on one set with one matrix.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Mark {
    pub row: usize,
    /// The pass mark, against today's scaled points.
    pub today: Option<PassMark>,
    /// The stricter comparison, against R5; `None` for R5 itself. Its median is not a condition.
    pub picture: Option<PassMark>,
}

/// Every candidate over the frames of `set` with matrix `m`.
pub fn marks(results: &[FrameResult], set: Set, m: usize) -> Vec<Mark> {
    let values = |row: usize| -> Vec<f32> {
        results
            .iter()
            .filter(|r| r.set == set)
            .map(|r| r.median[m][row])
            .collect()
    };
    let (today, picture) = (values(TODAY), values(R5));
    CANDIDATES
        .iter()
        .map(|&row| Mark {
            row,
            today: pass_mark(&values(row), &today),
            picture: (row != R5)
                .then(|| pass_mark(&values(row), &picture))
                .flatten(),
        })
        .collect()
}

/// The rows of one set, summed up with each matrix.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SetTable {
    pub set: Set,
    pub frames: usize,
    /// Frames on a roll too small for a balance, so R4 and R7 fell back.
    pub fallbacks: usize,
    pub rows: [Vec<(usize, Summary)>; 2],
}

/// The table of every set that has frames; `value` says which number of a result is summed up.
pub fn set_tables(
    results: &[FrameResult],
    value: impl Fn(&FrameResult, usize, usize) -> f32,
) -> Vec<SetTable> {
    SETS.into_iter()
        .filter_map(|set| {
            let of_set = || results.iter().filter(|r| r.set == set);
            let frames = of_set().count();
            (frames > 0).then(|| SetTable {
                set,
                frames,
                fallbacks: of_set().filter(|r| r.roll_fallback).count(),
                rows: [0, 1].map(|m| {
                    (0..ROWS)
                        .map(|row| (row, summary(results, set, |r| value(r, m, row))))
                        .collect()
                }),
            })
        })
        .collect()
}

/// The pass mark of one set, with each matrix.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SetMarks {
    pub set: Set,
    pub frames: usize,
    pub marks: [Vec<Mark>; 2],
}

/// The pass mark of every judged set that has frames.
pub fn set_marks(results: &[FrameResult]) -> Vec<SetMarks> {
    JUDGED_SETS
        .into_iter()
        .filter_map(|set| {
            let frames = results.iter().filter(|r| r.set == set).count();
            (frames > 0).then(|| SetMarks {
                set,
                frames,
                marks: [0, 1].map(|m| marks(results, set, m)),
            })
        })
        .collect()
}

/// The first set's median and worst frame with cells left out at another limit of unevenness.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Sensitivity {
    /// `None`: no cell is left out for being uneven.
    pub limit: Option<f32>,
    pub rows: [Vec<(usize, Group)>; 2],
}

/// The ceiling, today's and every candidate over the first set of `results`.
pub fn sensitivity(limit: Option<f32>, results: &[FrameResult]) -> Sensitivity {
    Sensitivity {
        limit,
        rows: [0, 1].map(|m| {
            [BEST, TODAY]
                .into_iter()
                .chain(CANDIDATES)
                .map(|row| (row, summary(results, Set::First, |r| r.median[m][row]).all))
                .collect()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::points::model::Points;
    use crate::points::rows::ROWS;

    fn result(stock: &str, set: Set, value: f32) -> FrameResult {
        FrameResult {
            name: String::new(),
            roll: String::new(),
            stock: stock.into(),
            set,
            roll_fallback: false,
            median: [[value; ROWS]; 2],
            exposed: [[None; ROWS]; 2],
            stops: [[None; ROWS]; 2],
            points: [[Points {
                black: [0.0; 3],
                white: [1.0; 3],
            }; ROWS]; 2],
        }
    }

    #[test]
    fn summaries_keep_the_sets_apart_and_weigh_stocks_equally() {
        let results = [
            result("a", Set::First, 1.0),
            result("a", Set::First, 3.0),
            result("b", Set::First, 8.0),
            result("b", Set::More, 7.0),
            result("b", Set::More, 9.0),
            result("b", Set::More, 20.0),
            result("a", Set::Test, 4.0),
        ];
        let first = summary(&results, Set::First, |r| r.median[0][0]);
        assert_eq!(
            (first.all.frames, first.all.median, first.all.worst),
            (3, 3.0, 8.0)
        );
        assert_eq!(first.equal_weight, (2.0 + 8.0) / 2.0);
        assert_eq!(first.stocks.len(), 2);
        let more = summary(&results, Set::More, |r| r.median[0][0]);
        assert_eq!((more.all.frames, more.all.median), (3, 9.0));
        assert_eq!((more.stocks.len(), more.equal_weight), (1, 9.0));
        let test = summary(&results, Set::Test, |r| r.median[0][0]);
        assert_eq!((test.all.frames, test.all.worst), (1, 4.0));
    }

    #[test]
    fn the_pass_mark_needs_all_three() {
        let today = [6.0, 8.0, 12.0];
        let ok = pass_mark(&[3.0, 5.0, 11.0], &today).map(|p| (p.passes(), p.median));
        assert_eq!(ok, Some((true, 5.0)));
        let of = |rule: &[f32]| pass_mark(rule, &today);
        assert_eq!(of(&[3.0, 5.1, 11.0]).map(|p| p.median_ok), Some(false));
        assert_eq!(of(&[3.0, 5.0, 12.0]).map(|p| p.worst_ok), Some(false));
        assert_eq!(of(&[3.0, 10.5, 1.0]).map(|p| p.loss_ok), Some(false));
        assert_eq!(of(&[8.0, 1.0, 1.0]).map(|p| p.loss_ok), Some(true));
        assert!(pass_mark(&[], &[]).is_none());
        assert!(pass_mark(&[1.0], &today).is_none());
    }

    #[test]
    fn candidates_are_judged_on_one_set_against_today_and_against_the_picture() {
        let mut first = result("a", Set::First, 4.0);
        first.median[0][TODAY] = 9.0;
        first.median[0][R5] = 1.0;
        let other = result("a", Set::Test, 30.0);
        let marks = marks(&[first, other], Set::First, 0);
        assert_eq!(marks.iter().map(|m| m.row).collect::<Vec<_>>(), CANDIDATES);
        let r1 = &marks[0];
        assert_eq!(
            r1.today.map(|p| (p.passes(), p.largest_loss)),
            Some((true, -5.0))
        );
        assert_eq!(
            r1.picture.map(|p| (p.loss_ok, p.largest_loss)),
            Some((false, 3.0))
        );
        assert!(marks.iter().any(|m| m.row == R5 && m.picture.is_none()));
    }
}
