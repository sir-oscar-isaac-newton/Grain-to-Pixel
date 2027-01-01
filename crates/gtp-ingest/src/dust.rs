//! The dust cleaner of the nkscan library on a stored scan (P-49, ADR 0036): the scan's linear
//! red, green and blue are cleaned in place with its infrared plane.
//!
//! nkscan works on 16-bit planes whose columns run along the film from left to right. A scan taller
//! than wide runs along the film downwards, so its planes are turned first (and turned back). A
//! pixel the cleaner does not rewrite keeps its value bit for bit: stored scans are 16-bit, so the
//! way to 16 bits and back is exact, and only changed samples are written.

use std::thread;

use gtp_core::ImageF32;
use nkscan::dust::{self, Calibration, Model, Options, Prescan, Quality};
use nkscan::scan::profile::Film;

/// The most of a picture the cleaner may rewrite; above it the result is thrown away. It rewrites
/// 27 to 43 % of a colour negative, mostly grain, and 64 % and more of film it damages, such as
/// silver black and white (R-09).
pub const MAX_REWRITTEN: f32 = 0.5;

/// About how many pixels calibration measures (`PRESCAN_PIXELS` of nkscan's `scan/clean.rs`).
const PRESCAN_PIXELS: usize = 2_500_000;
/// Planes are turned in tiles of this side, which keeps both passes in the cache.
const TILE: usize = 64;
/// The largest 16-bit sample.
const WHITE: f32 = 65535.0;

/// Why a scan was left as it was.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CleanRefusal {
    /// The planes are not one scan: three channels and one, of the same size.
    Sizes,
    /// There is no clear film to measure the infrared against (nkscan's own refusal).
    NoClearFilm,
    /// The cleaner would rewrite more than [`MAX_REWRITTEN`] of the picture.
    TooMuch {
        /// The share of the pixels it would have rewritten.
        rewritten: f32,
    },
}

/// Cleans `rgb` (linear, 3 channels) in place with the infrared plane `ir` (1 channel) of the same
/// scan, at `dpi`, as an LS-50 colour negative at normal quality. Returns the share of the pixels
/// it rewrote. On a refusal `rgb` is untouched.
pub fn clean_dust(rgb: &mut ImageF32, ir: &ImageF32, dpi: u32) -> Result<f32, CleanRefusal> {
    let (width, height) = (rgb.width as usize, rgb.height as usize);
    let fits = rgb.channels == 3
        && ir.channels == 1
        && (ir.width, ir.height) == (rgb.width, rgb.height)
        && width > 0
        && height > 0;
    if !fits {
        return Err(CleanRefusal::Sizes);
    }
    let turned = height > width;
    let (rows, cols) = if turned {
        (width, height)
    } else {
        (height, width)
    };
    let shape = Shape {
        width,
        height,
        turned,
    };
    let (mut red, mut green, mut blue, infrared) = thread::scope(|scope| {
        let green = scope.spawn(|| plane(&rgb.data, 3, 1, shape));
        let blue = scope.spawn(|| plane(&rgb.data, 3, 2, shape));
        let infrared = scope.spawn(|| plane(&ir.data, 1, 0, shape));
        let red = plane(&rgb.data, 3, 0, shape);
        (red, join(green), join(blue), join(infrared))
    });
    let cal = calibrate(&red, &infrared, rows, cols).ok_or(CleanRefusal::NoClearFilm)?;
    let options = Options {
        model: Model::Ls50,
        quality: Quality::Normal,
        dpi,
    };
    let rebuilt = dust::clean(
        [&mut red, &mut green, &mut blue],
        &infrared,
        &cal,
        rows,
        cols,
        &options,
    );
    drop(infrared);
    let rewritten = rebuilt as f32 / (width * height) as f32;
    if rewritten > MAX_REWRITTEN {
        return Err(CleanRefusal::TooMuch { rewritten });
    }
    write_back(&mut rgb.data, [&red, &green, &blue], shape);
    Ok(rewritten)
}

/// The size of the stored picture, and whether nkscan gets it turned.
#[derive(Clone, Copy)]
struct Shape {
    width: usize,
    height: usize,
    turned: bool,
}

/// What a scoped thread made; a panic in it goes on in this one.
fn join<T>(handle: thread::ScopedJoinHandle<'_, T>) -> T {
    handle
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
}

/// A linear value as a 16-bit sample: exact for a value that came from one.
fn sample(value: f32) -> u16 {
    // The cast saturates, and makes NaN 0.
    (value * WHITE).round() as u16
}

/// Channel `channel` of `count` as a 16-bit plane, with rows and columns changed over when the
/// shape is turned.
fn plane(data: &[f32], count: usize, channel: usize, shape: Shape) -> Vec<u16> {
    let Shape {
        width,
        height,
        turned,
    } = shape;
    let mut out = vec![0u16; width * height];
    for top in (0..height).step_by(TILE) {
        for left in (0..width).step_by(TILE) {
            for y in top..(top + TILE).min(height) {
                for x in left..(left + TILE).min(width) {
                    let at = if turned {
                        x * height + y
                    } else {
                        y * width + x
                    };
                    out[at] = sample(data[(y * width + x) * count + channel]);
                }
            }
        }
    }
    out
}

/// Writes the samples of `planes` that differ from the picture's into the interleaved `data`.
fn write_back(data: &mut [f32], planes: [&[u16]; 3], shape: Shape) {
    let Shape {
        width,
        height,
        turned,
    } = shape;
    let threads = thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let band = height.div_ceil(threads).max(1);
    thread::scope(|scope| {
        for (index, rows) in data.chunks_mut(band * width * 3).enumerate() {
            scope.spawn(move || {
                for (row, pixels) in rows.chunks_mut(width * 3).enumerate() {
                    let y = index * band + row;
                    for (x, pixel) in pixels.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                        let at = if turned {
                            x * height + y
                        } else {
                            y * width + x
                        };
                        for (value, plane) in pixel.iter_mut().zip(planes) {
                            if plane[at] != sample(*value) {
                                *value = f32::from(plane[at]) / WHITE;
                            }
                        }
                    }
                }
            });
        }
    });
}

/// Every `step`th pixel of a plane of `cols` columns (`decimate` of nkscan's `scan/clean.rs`).
fn decimate(plane: &[u16], cols: usize, step: usize) -> Vec<u16> {
    let rows = plane.len() / cols;
    let mut out = Vec::with_capacity((rows / step) * (cols / step));
    for y in (0..rows - rows % step).step_by(step) {
        for x in (0..cols - cols % step).step_by(step) {
            out.push(plane[y * cols + x]);
        }
    }
    out
}

/// nkscan's calibration as its own scan pass does it: on the decimated planes, and on the whole
/// frame when those hold no clear film.
fn calibrate(red: &[u16], ir: &[u16], rows: usize, cols: usize) -> Option<Calibration> {
    let step = ((rows * cols) / PRESCAN_PIXELS).isqrt().max(1);
    let small = if step > 1 {
        let (small_red, small_ir) = (decimate(red, cols, step), decimate(ir, cols, step));
        dust::calibrate(
            &Prescan {
                red: &small_red,
                ir: &small_ir,
                rows: rows / step,
                cols: cols / step,
            },
            Film::Negative,
        )
    } else {
        None
    };
    small.or_else(|| {
        dust::calibrate(
            &Prescan {
                red,
                ir,
                rows,
                cols,
            },
            Film::Negative,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The levels of a flat colour negative and of its clear infrared, as 16-bit samples.
    const LEVELS: [u16; 3] = [39000, 20000, 6500];
    const CLEAR_IR: u16 = 58000;

    fn value(sample: u16) -> f32 {
        f32::from(sample) / WHITE
    }

    /// A flat negative with some grain and a little texture in the infrared, both 16-bit exact.
    fn flat(width: u32, height: u32) -> (ImageF32, ImageF32) {
        let pixels = (width * height) as usize;
        let mut rgb = Vec::with_capacity(pixels * 3);
        let mut ir = Vec::with_capacity(pixels);
        for i in 0..pixels {
            let grain = ((i * 7919) % 101) as u16;
            rgb.extend(LEVELS.map(|level| value(level + grain * 3)));
            ir.push(value(CLEAR_IR + grain));
        }
        (
            ImageF32::new(width, height, 3, rgb).unwrap(),
            ImageF32::new(width, height, 1, ir).unwrap(),
        )
    }

    /// Halves every plane in a disc: a speck of dust.
    fn speck(rgb: &mut ImageF32, ir: &mut ImageF32, at: (i64, i64), radius: i64) {
        let width = rgb.width as usize;
        for y in 0..rgb.height as i64 {
            for x in 0..i64::from(rgb.width) {
                if (x - at.0).pow(2) + (y - at.1).pow(2) <= radius * radius {
                    let i = y as usize * width + x as usize;
                    for c in 0..3 {
                        rgb.data[i * 3 + c] = value(sample(rgb.data[i * 3 + c]) / 2);
                    }
                    ir.data[i] = value(sample(ir.data[i]) / 2);
                }
            }
        }
    }

    /// Rows and columns changed over.
    fn turn(image: &ImageF32) -> ImageF32 {
        let (w, h, n) = (
            image.width as usize,
            image.height as usize,
            usize::from(image.channels),
        );
        let mut data = vec![0.0; image.data.len()];
        for y in 0..h {
            for x in 0..w {
                for c in 0..n {
                    data[(x * h + y) * n + c] = image.data[(y * w + x) * n + c];
                }
            }
        }
        ImageF32::new(image.height, image.width, image.channels, data).unwrap()
    }

    fn bits(image: &ImageF32) -> Vec<u32> {
        image.data.iter().map(|v| v.to_bits()).collect()
    }

    #[test]
    fn every_sample_survives_the_way_to_floats_and_back() {
        assert!((0..=u16::MAX).all(|v| sample(value(v)) == v));
        assert_eq!([sample(-1.0), sample(2.0), sample(f32::NAN)], [0, 65535, 0]);
    }

    #[test]
    fn a_speck_is_removed_and_the_rest_comes_back_bit_for_bit() {
        let (mut rgb, mut ir) = flat(300, 220);
        let clean = rgb.clone();
        speck(&mut rgb, &mut ir, (80, 150), 4);
        let dusty = rgb.clone();
        let rewritten = clean_dust(&mut rgb, &ir, 4000).unwrap();
        assert!(rewritten > 0.0 && rewritten < MAX_REWRITTEN, "{rewritten}");

        let at = |image: &ImageF32, x: usize, y: usize, c: usize| image.data[(y * 300 + x) * 3 + c];
        for c in 0..3 {
            let (before, after, level) = (
                at(&dusty, 80, 150, c),
                at(&rgb, 80, 150, c),
                at(&clean, 80, 150, c),
            );
            assert!(
                (after - level).abs() < 0.3 * (before - level).abs(),
                "channel {c}: {before} became {after}, clean {level}"
            );
        }
        // Away from the speck nothing moved at all.
        for y in 0..220 {
            for x in 150..300 {
                for c in 0..3 {
                    assert_eq!(at(&rgb, x, y, c).to_bits(), at(&dusty, x, y, c).to_bits());
                }
            }
        }
    }

    #[test]
    fn a_portrait_scan_is_cleaned_as_the_same_film_lying_down() {
        let (mut rgb, mut ir) = flat(320, 200);
        speck(&mut rgb, &mut ir, (60, 140), 4);
        speck(&mut rgb, &mut ir, (250, 40), 3);
        let (mut upright, upright_ir) = (turn(&rgb), turn(&ir));
        let lying = clean_dust(&mut rgb, &ir, 4000).unwrap();
        let standing = clean_dust(&mut upright, &upright_ir, 4000).unwrap();
        assert_eq!(standing, lying);
        assert_eq!(bits(&turn(&upright)), bits(&rgb));
    }

    #[test]
    fn a_plane_without_clear_film_is_refused_and_the_scan_left_alone() {
        let (mut rgb, mut ir) = flat(200, 120);
        ir.data.fill(value(CLEAR_IR / 10));
        let before = bits(&rgb);
        assert_eq!(
            clean_dust(&mut rgb, &ir, 4000),
            Err(CleanRefusal::NoClearFilm)
        );
        assert_eq!(bits(&rgb), before);
    }

    #[test]
    fn a_cleaner_that_would_rewrite_most_of_the_picture_is_refused() {
        let (mut rgb, mut ir) = flat(400, 250);
        // Clear film on the last fifth of the lines only; the rest lets half the infrared through,
        // as dense silver does.
        for v in &mut ir.data[..400 * 200] {
            *v = value(CLEAR_IR / 2);
        }
        let before = bits(&rgb);
        match clean_dust(&mut rgb, &ir, 4000) {
            Err(CleanRefusal::TooMuch { rewritten }) => {
                assert!(rewritten > MAX_REWRITTEN, "{rewritten}");
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(bits(&rgb), before);
    }

    #[test]
    fn planes_that_are_not_one_scan_are_refused() {
        let (mut rgb, ir) = flat(40, 30);
        let (other, _) = flat(30, 40);
        assert_eq!(
            clean_dust(&mut rgb, &flat(30, 40).1, 4000),
            Err(CleanRefusal::Sizes)
        );
        assert_eq!(clean_dust(&mut rgb, &other, 4000), Err(CleanRefusal::Sizes));
        let mut grey = ir.clone();
        assert_eq!(clean_dust(&mut grey, &ir, 4000), Err(CleanRefusal::Sizes));
    }

    #[test]
    fn a_picture_of_a_few_pixels_does_not_fail() {
        for (w, h) in [(1, 1), (2, 2), (8, 8), (3, 200), (200, 3)] {
            let (mut rgb, ir) = flat(w, h);
            assert!(clean_dust(&mut rgb, &ir, 4000).is_ok(), "{w}x{h}");
        }
    }

    #[test]
    fn a_large_scan_is_calibrated_on_every_other_pixel() {
        // Over twice the calibration's size, so it measures a decimated copy.
        let (mut rgb, mut ir) = flat(3600, 2900);
        speck(&mut rgb, &mut ir, (1800, 1500), 5);
        assert!(clean_dust(&mut rgb, &ir, 4000).unwrap() > 0.0);
    }
}
