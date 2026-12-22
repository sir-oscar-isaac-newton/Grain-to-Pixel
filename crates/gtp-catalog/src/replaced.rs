//! The film bases of rolls that were replaced since the catalog was opened, by a surer measurement
//! or by hand, so that a recipe still fitted to one of them can be moved as the stored ones were
//! (ADR 0024, ADR 0026).
//!
//! Kept in memory only: what can still hold such a recipe (the open edit, its undo steps) does not
//! outlive the open library either.

use std::collections::HashMap;

use gtp_core::RollId;

/// A base that travelled to the screen and back may differ by this much (relative) and still be
/// the same one.
const SAME_BASE: f32 = 1e-5;

fn same(a: [f32; 3], b: [f32; 3]) -> bool {
    a.iter()
        .zip(b)
        .all(|(a, b)| (a - b).abs() <= SAME_BASE * b.abs())
}

/// A replaced base and the one that stands for it now.
type Replacement = ([f32; 3], [f32; 3]);

/// The replacements of each roll.
#[derive(Debug, Default)]
pub(crate) struct ReplacedBases(HashMap<RollId, Vec<Replacement>>);

impl ReplacedBases {
    /// The roll's base went from `old` to `new`; what `old` had replaced goes to `new` too.
    pub(crate) fn record(&mut self, roll: RollId, old: [f32; 3], new: [f32; 3]) {
        let replaced = self.0.entry(roll).or_default();
        for (_, to) in replaced.iter_mut() {
            if same(*to, old) {
                *to = new;
            }
        }
        replaced.push((old, new));
        replaced.retain(|(from, _)| !same(*from, new));
    }

    /// `base` is the roll's base (again): a recipe fitted to it is up to date.
    pub(crate) fn in_use(&mut self, roll: RollId, base: [f32; 3]) {
        if let Some(replaced) = self.0.get_mut(&roll) {
            replaced.retain(|(from, _)| !same(*from, base));
        }
    }

    /// When a recipe fitted to `base` is behind a replacement: the replaced base and the one that
    /// stands for it now.
    pub(crate) fn replacement(&self, roll: RollId, base: [f32; 3]) -> Option<Replacement> {
        self.0
            .get(&roll)?
            .iter()
            .find(|(from, _)| same(base, *from))
            .copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chain_of_replacements_ends_at_the_newest_base() {
        let (roll, other) = (RollId::new(), RollId::new());
        let (a, b, c) = ([0.1, 0.2, 0.3], [0.4, 0.5, 0.6], [0.7, 0.8, 0.9]);
        let mut replaced = ReplacedBases::default();
        assert_eq!(replaced.replacement(roll, a), None);
        replaced.record(roll, a, b);
        replaced.record(roll, b, c);
        assert_eq!(replaced.replacement(roll, a), Some((a, c)));
        assert_eq!(replaced.replacement(roll, b), Some((b, c)));
        assert_eq!(replaced.replacement(roll, c), None);
        assert_eq!(replaced.replacement(other, a), None);
        // A base that is the roll's again is not behind anything.
        replaced.in_use(roll, a);
        assert_eq!(replaced.replacement(roll, a), None);
        assert_eq!(replaced.replacement(roll, b), Some((b, c)));
        replaced.record(roll, c, b);
        assert_eq!(replaced.replacement(roll, b), None);
        assert_eq!(replaced.replacement(roll, c), Some((c, b)));
    }
}
