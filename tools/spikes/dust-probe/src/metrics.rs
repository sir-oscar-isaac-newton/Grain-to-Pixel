//! Figures over pixels: the damage to clean areas, and what is left of artificial dust.

use rayon::prelude::*;

use crate::convert::{Rect, Rgb8};
use crate::lab::delta_e;

/// A pixel the dust changed by more than this (Delta E76) counts as visibly dusty.
pub const VISIBLE: f32 = 2.0;

/// Pixels of the picture off natural dust and holder.
pub fn untouched(rect: Rect, scan_width: usize, excluded: &[bool]) -> Vec<bool> {
    (0..rect.width * rect.height)
        .into_par_iter()
        .map(|p| !excluded[rect.index(p % rect.width, p / rect.width, scan_width)])
        .collect()
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Damage {
    pub pixels: u64,
    pub changed: u64,
    pub over2: u64,
    pub over5: u64,
    pub sum: f64,
}

pub const DAMAGE_HEADER: &str = "scan,role,cleaner,pixels,changed,over2,over5,sum";

impl Damage {
    /// `out` against the original `picture`, over `select`.
    pub fn of(picture: &Rgb8, out: &Rgb8, select: &[bool]) -> Damage {
        select
            .par_iter()
            .enumerate()
            .filter(|(_, &s)| s)
            .fold(Damage::default, |mut d, (p, _)| {
                let de = delta_e(&out.data[p * 3..], &picture.data[p * 3..]);
                d.pixels += 1;
                d.changed += u64::from(de > 0.0);
                d.over2 += u64::from(de > 2.0);
                d.over5 += u64::from(de > 5.0);
                d.sum += f64::from(de);
                d
            })
            .reduce(Damage::default, |a, b| Damage {
                pixels: a.pixels + b.pixels,
                changed: a.changed + b.changed,
                over2: a.over2 + b.over2,
                over5: a.over5 + b.over5,
                sum: a.sum + b.sum,
            })
    }

    pub fn row(&self, id: &str, role: &str, cleaner: &str) -> String {
        format!(
            "{id},{role},{cleaner},{},{},{},{},{}",
            self.pixels, self.changed, self.over2, self.over5, self.sum
        )
    }
}

/// Sums over visibly dusty pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Left {
    pub pixels: u64,
    pub before: f64,
    pub after: f64,
    pub over2_after: u64,
    pub over5_after: u64,
    /// "After" against the cleaner's own result on the undusted original, which leaves out what
    /// the cleaner changes whether or not the dust is there.
    pub after_own: f64,
    pub over5_own: u64,
}

pub const LEFT_FIELDS: &str = "pixels,before,after,over2_after,over5_after,after_own,over5_own";

impl Left {
    /// `select` are the pixels the artificial dust is on.
    pub fn of(picture: &Rgb8, dusty: &Rgb8, out: &Rgb8, own: &Rgb8, select: &[bool]) -> Left {
        select
            .par_iter()
            .enumerate()
            .filter(|(_, &s)| s)
            .fold(Left::default, |mut l, (p, _)| {
                let truth = &picture.data[p * 3..];
                let before = delta_e(&dusty.data[p * 3..], truth);
                if before > VISIBLE {
                    let after = delta_e(&out.data[p * 3..], truth);
                    let apart = delta_e(&out.data[p * 3..], &own.data[p * 3..]);
                    l.pixels += 1;
                    l.before += f64::from(before);
                    l.after += f64::from(after);
                    l.over2_after += u64::from(after > 2.0);
                    l.over5_after += u64::from(after > 5.0);
                    l.after_own += f64::from(apart);
                    l.over5_own += u64::from(apart > 5.0);
                }
                l
            })
            .reduce(Left::default, |a, b| Left {
                pixels: a.pixels + b.pixels,
                before: a.before + b.before,
                after: a.after + b.after,
                over2_after: a.over2_after + b.over2_after,
                over5_after: a.over5_after + b.over5_after,
                after_own: a.after_own + b.after_own,
                over5_own: a.over5_own + b.over5_own,
            })
    }

    pub fn fields(&self) -> String {
        format!(
            "{},{},{},{},{},{},{}",
            self.pixels,
            self.before,
            self.after,
            self.over2_after,
            self.over5_after,
            self.after_own,
            self.over5_own
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grey(v: u8) -> Rgb8 {
        Rgb8 {
            width: 10,
            height: 10,
            data: vec![v; 300],
        }
    }

    #[test]
    fn restoring_leaves_nothing_and_doing_nothing_leaves_all() {
        let (truth, dusty) = (grey(100), grey(10));
        let all = vec![true; 100];
        let back = Left::of(&truth, &dusty, &truth, &truth, &all);
        assert_eq!((back.pixels, back.after, back.over5_after), (100, 0.0, 0));
        let none = Left::of(&truth, &dusty, &dusty, &truth, &all);
        assert_eq!((none.after, none.over5_after), (none.before, 100));
        assert_eq!(Damage::of(&truth, &truth, &all).changed, 0);
        assert_eq!(Damage::of(&truth, &dusty, &all).over5, 100);
    }
}
