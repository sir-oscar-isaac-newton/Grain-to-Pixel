//! Scanner light with no film in front of it, at the sides of a scan (docs/specification.md section
//! 4.2, "Auto levels"; ADR 0028).
//!
//! That light is brighter than the film base, so its density is below 0, and a strip of it a few
//! rows deep is enough to set the automatic black point. It is also white: it reads near the
//! scanner's full signal in every channel, which a colour film does not, since its orange mask holds
//! blue well down. Both are asked for, so that a base that is too dark does not turn such a film
//! into light. The crop is normalized by the film base, and each of its sides is cut into
//! short pieces that are read inwards row by row. A side has a strip when at least half of its
//! pieces start with clear light; each of those pieces is then masked as deep as its light goes,
//! plus the soft edge. Light anywhere else in the picture, such as a bright shadow, is left alone.

use std::ops::Range;

use gtp_core::ImageF32;

use crate::invert::density;
use crate::unlit::{area_medians, EdgeMask, Side, BARE_LIGHT};

/// The length of a piece of a side, in pixels (up to 15 on a side shorter than 128): its median
/// ignores grain, dust and hot pixels, and a strip tilted by 5 degrees moves less than a pixel
/// along 8 of them.
const PIECE: usize = 8;
/// The pixels masked beyond the clear light: its edge is soft, and brighter than film there too.
const SOFT_EDGE: usize = 2;
/// Light with no film in front reads at least this share of the scanner's full signal in every
/// channel. The light of the reference scan with a strip clips at 1, and the rebates of the
/// reference scans read at most 0.65 in blue.
const WHITE_LIGHT: f32 = 0.9;

/// The scanner light along the sides of `crop`, which is normalized by the film base `base`, or
/// `None` when no side has a strip of it, or when leaving it out would leave less than a quarter of
/// the crop.
///
/// Light is clear when both hold: it is more than 1.4 times as bright as the film base in at least
/// one channel (a density below -0.15; a nearly clear base is hardly darker than the light in the
/// others), and its raw value, the normalized one times `base`, is at least [`WHITE_LIGHT`] in every
/// channel. The caller asks only with a base that can be relied on. Samples that are not finite are
/// ignored.
pub fn clear_edges(crop: &ImageF32, base: [f32; 3]) -> Option<EdgeMask> {
    let (width, height) = (crop.width as usize, crop.height as usize);
    if crop.channels != 3 || width == 0 || height == 0 {
        return None;
    }
    let mut masked = vec![false; width * height];
    let mut values = Vec::new();
    for side in Side::ALL {
        let (along, across) = match side {
            Side::Left | Side::Right => (height, width),
            Side::Top | Side::Bottom => (width, height),
        };
        // The columns and rows of the part `piece` of the side, `deep` inwards from it.
        let part = |piece: Range<usize>, deep: Range<usize>| match side {
            Side::Left => (deep, piece),
            Side::Right => (width - deep.end..width - deep.start, piece),
            Side::Top => (piece, deep),
            Side::Bottom => (piece, height - deep.end..height - deep.start),
        };
        let count = (along / PIECE).max(1);
        let pieces: Vec<(Range<usize>, usize)> = (0..count)
            .map(|i| {
                let piece = i * along / count..(i + 1) * along / count;
                let clear = |deep: &usize| {
                    let (xs, ys) = part(piece.clone(), *deep..deep + 1);
                    let medians = area_medians(crop, xs, ys, &mut values);
                    let white = medians.iter().zip(base).all(|(m, b)| m * b >= WHITE_LIGHT);
                    white && medians.iter().any(|&m| density(m) < BARE_LIGHT)
                };
                let depth = (0..across).take_while(clear).count();
                (piece, depth)
            })
            .collect();
        // Half: a strip has to run along most of its side, and the film holder of a scan darkens
        // the ends of a short side, while a tilted strip may run out before the far corner.
        let lit = pieces.iter().filter(|(_, depth)| *depth > 0).count();
        if 2 * lit < count {
            continue;
        }
        for (piece, depth) in pieces.into_iter().filter(|(_, depth)| *depth > 0) {
            let (xs, ys) = part(piece, 0..(depth + SOFT_EDGE).min(across));
            for y in ys {
                masked[y * width + xs.start..y * width + xs.end].fill(true);
            }
        }
    }
    EdgeMask::of_pixels(width, height, masked)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The film base of the made-up pictures: a raw value is the normalized one times this.
    const BASE: [f32; 3] = [0.5; 3];
    /// Film normalized by its base.
    const FILM: f32 = 0.4;
    /// Scanner light past the film: density -0.3, and 1.0 raw.
    const LIGHT: f32 = 2.0;
    /// The film holder.
    const HOLDER: f32 = 0.004;

    fn image(width: usize, height: usize, value: impl Fn(usize, usize) -> [f32; 3]) -> ImageF32 {
        let mut data = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                data.extend(value(x, y));
            }
        }
        ImageF32::new(width as u32, height as u32, 3, data).unwrap()
    }

    /// The search with [`BASE`].
    fn search(image: &ImageF32) -> Option<EdgeMask> {
        clear_edges(image, BASE)
    }

    /// The pixels the mask of `base` leaves out, found by writing it into a blank picture of that
    /// size.
    fn masked(image: &ImageF32, base: [f32; 3]) -> Vec<bool> {
        let mut copy = ImageF32::zeros(image.width, image.height, 3).unwrap();
        if let Some(mask) = clear_edges(image, base) {
            mask.apply(&mut copy);
        }
        let pixels = copy.data.as_chunks::<3>().0;
        pixels.iter().map(|p| p[0].is_nan()).collect()
    }

    /// How many pixels `(x, y)` lies from `side` of a 300 by 200 picture.
    fn from_side(side: Side, x: usize, y: usize) -> usize {
        match side {
            Side::Left => x,
            Side::Top => y,
            Side::Right => 299 - x,
            Side::Bottom => 199 - y,
        }
    }

    /// The mask is exactly the pixels for which `want` is true.
    fn assert_masked(picture: &ImageF32, want: impl Fn(usize, usize) -> bool) {
        assert_masked_with(picture, BASE, want);
    }

    fn assert_masked_with(picture: &ImageF32, base: [f32; 3], want: impl Fn(usize, usize) -> bool) {
        let width = picture.width as usize;
        for (at, masked) in masked(picture, base).into_iter().enumerate() {
            let (x, y) = (at % width, at / width);
            assert_eq!(masked, want(x, y), "pixel {x} {y}");
        }
    }

    #[test]
    fn a_strip_at_any_side_is_masked_with_its_soft_edge() {
        for side in Side::ALL {
            for deep in [1, 7, 40] {
                let picture = image(300, 200, |x, y| {
                    [if from_side(side, x, y) < deep {
                        LIGHT
                    } else {
                        FILM
                    }; 3]
                });
                assert_masked(&picture, |x, y| from_side(side, x, y) < deep + SOFT_EDGE);
            }
        }
    }

    /// A strip of five rows that reads `raw` with the film base `base`, over film.
    fn raw_strip(base: [f32; 3], raw: [f32; 3]) -> ImageF32 {
        image(300, 200, |_, y| {
            if y < 5 {
                [0, 1, 2].map(|c| raw[c] / base[c])
            } else {
                [FILM; 3]
            }
        })
    }

    #[test]
    fn light_clear_in_one_channel_only_is_found() {
        // Nearly clear bases, as of Vision3 500T: the white light is more than 1.4 times the base
        // in one channel only, whichever that is.
        for base in [[0.64, 0.92, 0.86], [0.92, 0.64, 0.86], [0.92, 0.86, 0.64]] {
            let picture = raw_strip(base, [1.0; 3]);
            assert_masked_with(&picture, base, |_, y| y < 5 + SOFT_EDGE);
        }
        // Less than 1.4 times the film base in every channel is not told from film.
        assert_eq!(
            clear_edges(&raw_strip([0.75; 3], [1.0; 3]), [0.75; 3]),
            None
        );
    }

    #[test]
    fn only_light_that_is_near_white_in_every_channel_is_clear() {
        let white = raw_strip(BASE, [0.91; 3]);
        assert_masked(&white, |_, y| y < 5 + SOFT_EDGE);
        assert_eq!(search(&raw_strip(BASE, [0.89; 3])), None);
        for channel in 0..3 {
            let mut raw = [1.0; 3];
            raw[channel] = 0.89;
            assert_eq!(search(&raw_strip(BASE, raw)), None, "{channel}");
        }
        // The rebate of an orange mask, far brighter than a base that is too dark.
        let base = [0.99, 0.389, 0.235];
        assert_eq!(
            clear_edges(&raw_strip(base, [1.0, 0.724, 0.439]), base),
            None
        );
    }

    #[test]
    fn a_tilted_strip_is_masked_along_its_edge() {
        // From 30 rows at the left to 1 row at the right.
        let depth = |x: usize| 30 - x * 29 / 299;
        let picture = image(300, 200, |x, y| {
            [if y < depth(x) { LIGHT } else { FILM }; 3]
        });
        for (at, masked) in masked(&picture, BASE).into_iter().enumerate() {
            let (x, y) = (at % 300, at / 300);
            if y < depth(x) {
                assert!(masked, "light at {x} {y}");
            }
            assert!(!masked || y < depth(x) + SOFT_EDGE + 2, "film at {x} {y}");
        }
    }

    #[test]
    fn a_strip_between_the_holder_strips_counts_and_the_holder_stays() {
        let holder = |x: usize| !(8..292).contains(&x);
        let picture = image(300, 200, |x, y| {
            let value = if holder(x) {
                HOLDER
            } else if y >= 190 {
                LIGHT
            } else {
                FILM
            };
            [value; 3]
        });
        // A piece that is mostly holder keeps its few lit pixels: far too few to count.
        for (at, masked) in masked(&picture, BASE).into_iter().enumerate() {
            let (x, y) = (at % 300, at / 300);
            let strip = y >= 190 - SOFT_EDGE;
            if (8 + PIECE..292 - PIECE).contains(&x) {
                assert_eq!(masked, strip, "pixel {x} {y}");
            }
            assert!(!masked || strip, "pixel {x} {y}");
            assert!(!masked || (8 - PIECE / 2..292 + PIECE / 2).contains(&x));
        }
    }

    #[test]
    fn light_along_part_of_a_side_or_inside_the_picture_is_left() {
        // Less than half of the bottom side.
        let patch = image(300, 200, |x, y| {
            [if y >= 180 && x < 130 { LIGHT } else { FILM }; 3]
        });
        assert_eq!(search(&patch), None);
        // A little more than half of it is a strip.
        let strip = image(300, 200, |x, y| {
            [if y >= 180 && x < 170 { LIGHT } else { FILM }; 3]
        });
        assert!(search(&strip).is_some());
        // Bright shadows that do not reach a side, a whole band of them included.
        let inside = image(300, 200, |_, y| {
            [if (1..40).contains(&y) { LIGHT } else { FILM }; 3]
        });
        assert_eq!(search(&inside), None);
        // A side speckled with hot pixels.
        let hot = image(300, 200, |x, y| {
            [if (x + y) % 4 == 0 { LIGHT } else { FILM }; 3]
        });
        assert_eq!(search(&hot), None);
    }

    #[test]
    fn a_mask_that_would_leave_under_a_quarter_is_refused() {
        let mostly = image(300, 200, |_, y| [if y < 160 { LIGHT } else { FILM }; 3]);
        assert_eq!(search(&mostly), None);
        let less = image(300, 200, |_, y| [if y < 140 { LIGHT } else { FILM }; 3]);
        assert!(search(&less).is_some());
        let all = image(300, 200, |_, _| [LIGHT; 3]);
        assert_eq!(search(&all), None);
    }

    #[test]
    fn samples_that_are_not_finite_are_ignored() {
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let picture = image(300, 200, |x, y| {
                let lit = if y < 3 { LIGHT } else { FILM };
                [if x % 3 == 0 { bad } else { lit }; 3]
            });
            assert_masked(&picture, |_, y| y < 3 + SOFT_EDGE);
            assert_eq!(search(&image(40, 30, |_, _| [bad; 3])), None);
        }
    }

    #[test]
    fn awkward_images_are_left_alone() {
        for (width, height) in [(1, 1), (1, 40), (40, 1), (3, 2), (7, 9)] {
            assert_eq!(search(&image(width, height, |_, _| [LIGHT; 3])), None);
            assert_eq!(search(&image(width, height, |_, _| [FILM; 3])), None);
        }
        for channels in [1, 4] {
            let other = ImageF32::new(40, 30, channels, vec![LIGHT; 1200 * channels as usize]);
            assert_eq!(search(&other.unwrap()), None);
        }
        // A side shorter than a piece has one.
        let narrow = image(5, 40, |_, y| [if y < 4 { LIGHT } else { FILM }; 3]);
        assert_masked(&narrow, |_, y| y < 4 + SOFT_EDGE);
    }
}
