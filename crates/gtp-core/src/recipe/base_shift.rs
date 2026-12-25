//! Moving the black and white points from one film base to another, so that a frame keeps its
//! picture when its film base changes: a better base for its roll (ADR 0024) or one set by hand
//! (ADR 0026).

use super::{Invert, Recipe, BASE_MAX, BASE_MIN, INVERT_MAX, INVERT_MIN};

impl Recipe {
    /// Whether this recipe has the default base and points, so they were never fitted to a scan
    /// and say nothing about the base it is shown on. The daylight correction is a setting of the
    /// user's, not a fit, so it does not count.
    pub fn never_fitted(&self) -> bool {
        let default = Recipe::default();
        let fit = Invert {
            daylight: default.invert.daylight,
            ..self.invert
        };
        self.base == default.base && fit == default.invert
    }

    /// Moves the black and white points from the film base `from`, which they were fitted to, to
    /// the film base `to`, so that the picture stays the same, and records `to` as the recipe's
    /// base. Whether the recipe should follow (its base comes from the roll) is for the caller.
    ///
    /// A density is `-log10(T / base)`, so the points of a channel move by `log10(to / from)`. A
    /// combined (black-and-white) inversion has one density, the weighted mean of the three, so all
    /// six values move by the weighted mean of the three moves. Points that would leave their range
    /// stop at its end and stay as far apart. Bases outside [`BASE_MIN`] to [`BASE_MAX`] count as
    /// the end of that range, which is what normalization divided by; a channel whose base is not
    /// finite and above 0 does not move.
    pub fn move_to_base(&mut self, from: [f32; 3], to: [f32; 3]) {
        let usable =
            |base: f32| (base.is_finite() && base > 0.0).then(|| base.clamp(BASE_MIN, BASE_MAX));
        let shifts = [0, 1, 2].map(|c| match (usable(from[c]), usable(to[c])) {
            (Some(from), Some(to)) => (to / from).log10(),
            _ => 0.0,
        });
        let invert = &mut self.invert;
        // The largest move towards `shift` that keeps both points in range.
        let held = |shift: f32, black: f32, white: f32| {
            shift.min(INVERT_MAX - white).max(INVERT_MIN - black)
        };
        match invert.combine {
            Some(weights) => {
                let total: f32 = weights.iter().sum();
                let weighted: f32 = weights.iter().zip(shifts).map(|(w, s)| w * s).sum();
                let shift = if total > 0.0 && total.is_finite() {
                    weighted / total
                } else {
                    shifts.iter().sum::<f32>() / 3.0
                };
                // One move for all six values: only then do their means move by exactly it.
                let lowest = invert.black.iter().copied().fold(f32::INFINITY, f32::min);
                let highest = invert
                    .white
                    .iter()
                    .copied()
                    .fold(f32::NEG_INFINITY, f32::max);
                let shift = held(shift, lowest, highest);
                invert.black = invert.black.map(|v| v + shift);
                invert.white = invert.white.map(|v| v + shift);
            }
            None => {
                for (c, shift) in shifts.into_iter().enumerate() {
                    let shift = held(shift, invert.black[c], invert.white[c]);
                    invert.black[c] += shift;
                    invert.white[c] += shift;
                }
            }
        }
        self.base.rgb = to.map(|v| v.clamp(BASE_MIN, BASE_MAX));
    }
}

#[cfg(test)]
// Tests start from the default recipe and set only the field under test, which reads best.
#[allow(clippy::field_reassign_with_default)]
mod tests {
    use proptest::prelude::*;

    use super::*;
    use crate::recipe::Invert;

    fn levels(black: [f32; 3], white: [f32; 3], combine: Option<[f32; 3]>) -> Recipe {
        let mut r = Recipe::default();
        r.invert = Invert {
            black,
            white,
            combine,
            daylight: 0.0,
        };
        r.base.rgb = [0.8, 0.5, 0.3];
        r
    }

    fn close(a: [f32; 3], b: [f32; 3]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5)
    }

    #[test]
    fn each_channel_moves_by_the_logarithm_of_its_own_ratio() {
        let mut r = levels([0.1, 0.2, 0.3], [1.0, 1.2, 1.4], None);
        let mut want_rest = r.clone();
        r.move_to_base([0.8, 0.5, 0.3], [8.0, 0.05, 0.3]);
        assert!(close(r.invert.black, [1.1, -0.8, 0.3]), "{:?}", r.invert);
        assert!(close(r.invert.white, [2.0, 0.2, 1.4]), "{:?}", r.invert);
        assert_eq!(r.base.rgb, [8.0, 0.05, 0.3]);
        // Nothing else changes.
        want_rest.invert = r.invert;
        want_rest.base = r.base;
        assert_eq!(r, want_rest);
    }

    #[test]
    fn a_combined_inversion_moves_all_six_values_by_the_weighted_mean() {
        let weights = [0.5, 0.3, 0.2];
        let mut r = levels([0.1, 0.2, 0.3], [1.0, 1.2, 1.4], Some(weights));
        // Ratios 10, 100 and 1: moves 1, 2 and 0, with a weighted mean of 1.1.
        r.move_to_base([0.1, 0.01, 0.3], [1.0, 1.0, 0.3]);
        assert!(close(r.invert.black, [1.2, 1.3, 1.4]), "{:?}", r.invert);
        assert!(close(r.invert.white, [2.1, 2.3, 2.5]), "{:?}", r.invert);
        assert_eq!(r.invert.combine, Some(weights));
    }

    #[test]
    fn points_stop_at_the_end_of_their_range_and_stay_as_far_apart() {
        for combine in [None, Some([1.0 / 3.0; 3])] {
            let mut up = levels([8.0; 3], [9.5; 3], combine);
            up.move_to_base([0.001; 3], [1.0; 3]);
            assert!(close(up.invert.white, [10.0; 3]), "{:?}", up.invert);
            assert!(close(up.invert.black, [8.5; 3]), "{:?}", up.invert);
            let mut down = levels([-9.0; 3], [-7.0; 3], combine);
            down.move_to_base([1.0; 3], [0.001; 3]);
            assert!(close(down.invert.black, [-10.0; 3]), "{:?}", down.invert);
            assert!(close(down.invert.white, [-8.0; 3]), "{:?}", down.invert);
        }
    }

    #[test]
    fn a_base_outside_the_range_counts_as_its_end_as_normalization_reads_it() {
        // Normalization floors the base at BASE_MIN, so the points were fitted to that.
        let mut r = levels([-5.6; 3], [-4.0; 3], None);
        r.move_to_base([1e-8; 3], [0.5; 3]);
        let shift = (0.5f32 / BASE_MIN).log10();
        assert!(close(r.invert.black, [shift - 5.6; 3]), "{:?}", r.invert);
        assert!(close(r.invert.white, [shift - 4.0; 3]), "{:?}", r.invert);
        let mut r = levels([0.1; 3], [1.0; 3], None);
        r.move_to_base([BASE_MAX; 3], [1e9; 3]);
        assert_eq!((r.invert.black, r.invert.white), ([0.1; 3], [1.0; 3]));
    }

    #[test]
    fn only_the_default_base_and_points_were_never_fitted() {
        let mut r = Recipe::default();
        r.tone.contrast = 10.0;
        assert!(r.never_fitted());
        r.base.source = crate::recipe::BaseSource::Manual;
        assert!(!r.never_fitted());
        let mut r = Recipe::default();
        r.invert.white[2] = 1.5;
        assert!(!r.never_fitted());
        let mut r = Recipe::default();
        r.invert.black[0] = 0.1;
        assert!(!r.never_fitted());
        let mut r = Recipe::default();
        r.invert.combine = Some([0.2, 0.5, 0.3]);
        assert!(!r.never_fitted());
        let mut r = Recipe::default();
        r.invert.daylight = 100.0;
        assert!(
            r.never_fitted(),
            "the daylight correction alone is not a fit"
        );
    }

    #[test]
    fn moving_to_another_base_keeps_the_daylight_correction() {
        for combine in [None, Some([0.2, 0.5, 0.3])] {
            let mut r = levels([0.1; 3], [1.0; 3], combine);
            r.invert.daylight = 75.0;
            r.move_to_base([0.8, 0.5, 0.3], [0.4, 0.5, 0.6]);
            assert_eq!(r.invert.daylight, 75.0);
        }
    }

    #[test]
    fn a_base_that_has_no_ratio_moves_nothing() {
        for from in [[0.0; 3], [-1.0; 3], [f32::NAN; 3]] {
            let mut r = levels([0.1; 3], [1.0; 3], None);
            r.move_to_base(from, [0.5; 3]);
            assert_eq!((r.invert.black, r.invert.white), ([0.1; 3], [1.0; 3]));
            assert_eq!(r.base.rgb, [0.5; 3]);
        }
    }

    proptest! {
        #[test]
        fn moving_there_and_back_gives_the_same_recipe(
            from in proptest::array::uniform3(0.01f32..2.0),
            to in proptest::array::uniform3(0.01f32..2.0),
            black in proptest::array::uniform3(-1.0f32..1.0),
            span in proptest::array::uniform3(0.01f32..3.0),
            combine in any::<bool>(),
        ) {
            let white = [0, 1, 2].map(|c| black[c] + span[c]);
            let start = levels(black, white, combine.then_some([0.2, 0.5, 0.3]));
            let mut r = start.clone();
            r.move_to_base(from, to);
            prop_assert_eq!(r.clone().clamped(), r.clone(), "still a valid recipe");
            r.move_to_base(to, from);
            prop_assert!(close(r.invert.black, black), "{:?}", r.invert);
            prop_assert!(close(r.invert.white, white), "{:?}", r.invert);
        }
    }
}
