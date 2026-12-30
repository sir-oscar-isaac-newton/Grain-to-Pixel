//! What the fit, the rules and the scores know of a frame: its grid of cells, today's points, the
//! densities the rules may look at and the names that say which roll and stock it is from.

use crate::manifest::Set;
use crate::points::model::{Points, Triple, MIN_RANGE};

/// The percentiles of the frame's densities that are kept: 0.5 and 99.5 give the picture's own
/// points ([`Frame::picture`]); those from [`FIRST_CANDIDATE`] on are candidates for the rules'
/// "high percentile".
pub const LEVEL_PERCENTILES: [f32; 8] = [0.5, 50.0, 90.0, 95.0, 98.0, 99.0, 99.5, 99.9];
pub const FIRST_CANDIDATE: usize = 2;
/// The place of 99.5 in [`LEVEL_PERCENTILES`].
const WHITE_PERCENTILE: usize = 6;

/// One cell of the common grid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cell {
    /// Densities above the film base.
    pub density: Triple,
    /// Nikon Scan's colour of the cell, CIELAB D50.
    pub lab: [f32; 3],
    pub col: u16,
    pub row: u16,
}

/// One frame of the manifest, ready to be scored.
#[derive(Debug, Clone, PartialEq)]
pub struct Frame {
    pub name: String,
    pub roll: String,
    /// Which part of the measurement the manifest puts it in.
    pub set: Set,
    /// The film base of the roll the densities are above.
    pub base: [f32; 3],
    /// The cells; empty when the frame is left out (see `left_out`).
    pub cells: Vec<Cell>,
    /// Every cell of the picture, also the uneven ones that `cells` leaves out: what a rule may
    /// look at, since which cells are uneven is read off Nikon Scan's picture.
    pub seen: Vec<Cell>,
    /// Today's automatic black and white points.
    pub today: Points,
    /// The densities above the base at [`LEVEL_PERCENTILES`], per channel, over today's crop.
    pub levels: [Vec<f64>; 3],
    /// Why the frame is not scored; `None` when it is.
    pub left_out: Option<String>,
}

impl Frame {
    /// The stock: the roll's name before " / ", so that all rolls of a film are held out
    /// together.
    pub fn stock(&self) -> &str {
        stock_of(&self.roll)
    }

    /// The app's percentiles (0.5 and 99.5) over the picture only: today's crop without its
    /// edges, so without the holder strips that today's crop keeps. The fits start here.
    pub fn picture(&self) -> Points {
        let at = |i: usize| -> Triple {
            std::array::from_fn(|c| self.levels[c].get(i).copied().unwrap_or(0.0))
        };
        let (black, high) = (at(0), at(WHITE_PERCENTILE));
        Points {
            black,
            white: std::array::from_fn(|c| high[c].max(black[c] + MIN_RANGE)),
        }
    }

    pub fn usable(&self) -> bool {
        self.left_out.is_none() && !self.cells.is_empty()
    }
}

/// The stock of a roll name.
pub fn stock_of(roll: &str) -> &str {
    roll.split(" / ").next().unwrap_or(roll).trim()
}

/// The development process a roll's name says: only for the informative row that is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Process {
    C41,
    Ecn2,
}

/// `C41` or `ECN2` (or Kodak's Vision3 films, which are ECN-2) in the roll's name.
pub fn process_of(roll: &str) -> Option<Process> {
    let name = roll.to_ascii_uppercase().replace('-', "");
    if name.contains("ECN2") || name.contains("VISION3") {
        Some(Process::Ecn2)
    } else if name.contains("C41") {
        Some(Process::C41)
    } else {
        None
    }
}

/// Every `n`-th element so that at most `count` remain, spread evenly.
pub fn spread<T: Clone>(items: &[T], count: usize) -> Vec<T> {
    if items.len() <= count {
        return items.to_vec();
    }
    (0..count)
        .map(|i| items[i * items.len() / count].clone())
        .collect()
}

/// The median of `(value, weight)` pairs: the value at which half the weight lies on each side;
/// when the half falls between two values, their mean. 0 without any weight.
pub fn weighted_median(values: &[(f64, f64)]) -> f64 {
    let mut sorted: Vec<(f64, f64)> = values.iter().copied().filter(|v| v.1 > 0.0).collect();
    sorted.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = sorted.iter().map(|v| v.1).sum::<f64>() / 2.0;
    let mut below = 0.0;
    for (i, (value, weight)) in sorted.iter().enumerate() {
        below += weight;
        if (below - half).abs() <= 1e-9 * half {
            return sorted
                .get(i + 1)
                .map_or(*value, |next| (value + next.0) / 2.0);
        }
        if below > half {
            return *value;
        }
    }
    0.0
}

/// The median of `values` (the lower of the two middle ones); reorders them. 0 when empty.
pub fn median<T: Copy + PartialOrd + Default>(values: &mut [T]) -> T {
    if values.is_empty() {
        return T::default();
    }
    let at = (values.len() - 1) / 2;
    let (_, middle, _) = values.select_nth_unstable_by(at, |a, b| {
        a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal)
    });
    *middle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rolls_of_one_film_are_one_stock_and_the_process_is_read_from_the_name() {
        assert_eq!(stock_of("Vision3 250D ECN2 / B"), "Vision3 250D ECN2");
        assert_eq!(stock_of("Vision3 250D ECN2"), "Vision3 250D ECN2");
        assert_eq!(process_of("Vision3 500T"), Some(Process::Ecn2));
        assert_eq!(process_of("Ektar100 C41"), Some(Process::C41));
        assert_eq!(process_of("Portra C-41"), Some(Process::C41));
        assert_eq!(process_of("unknown"), None);
        assert_eq!(spread(&[1, 2, 3, 4, 5, 6], 3), [1, 3, 5]);
        assert_eq!(spread(&[1, 2], 3), [1, 2]);
        assert_eq!(median(&mut [3.0, 1.0, 2.0]), 2.0);
    }

    #[test]
    fn the_weighted_median_follows_the_weight() {
        // One value holds more than half the weight.
        assert_eq!(weighted_median(&[(1.0, 0.1), (2.0, 0.1), (9.0, 0.8)]), 9.0);
        // A stock of one frame and one of three weigh the same: the middle lies between them.
        let third = 0.5 / 3.0;
        let two = [(1.0, 0.5), (3.0, third), (3.0, third), (3.0, third)];
        assert_eq!(weighted_median(&two), 2.0);
        assert_eq!(weighted_median(&[(5.0, 1.0), (1.0, 1.0), (2.0, 1.0)]), 2.0);
        assert_eq!(weighted_median(&[]), 0.0);
    }
}
