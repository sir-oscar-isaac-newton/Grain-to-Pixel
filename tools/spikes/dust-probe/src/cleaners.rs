//! The two cleaners, each on the raw linear negative and its infrared plane.
//!
//! - ours: `gtp_edit::remove_dust`, as the app runs it (first stage, on the whole scan).
//! - nkscan 0.22.0: `nkscan::dust::{calibrate, clean}`, set up as `scan/clean.rs::clean_frame` of
//!   that crate does it.

use gtp_core::recipe::Dust;
use gtp_core::ImageF32;
use gtp_edit::remove_dust;
use nkscan::dust::{self, Calibration, Model, Options, Prescan, Quality};
use nkscan::scan::profile::Film;
use rayon::prelude::*;

use crate::scan::{image, Scan};
use crate::Result;

/// `PRESCAN_PIXELS` of nkscan's `scan/clean.rs`: about how many pixels calibration measures.
const PRESCAN_PIXELS: usize = 2_500_000;
pub const DPI: u32 = 4000;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Cleaner {
    /// Leaves the scan as it is.
    Nothing,
    Ours {
        threshold: f32,
        grow: u32,
    },
    /// `transpose`: hand nkscan the planes with the film's long axis along its columns, as its own
    /// scan pass has them.
    Nkscan {
        transpose: bool,
    },
}

impl Cleaner {
    pub fn ours_default() -> Cleaner {
        let dust = Dust::default();
        Cleaner::Ours {
            threshold: dust.threshold,
            grow: dust.grow_px,
        }
    }

    /// nkscan as a stored scan needs it: stored scans taller than wide run along the film
    /// downwards, so they are turned.
    pub fn nkscan_for(scan: &Scan) -> Cleaner {
        Cleaner::Nkscan {
            transpose: scan.height > scan.width,
        }
    }
}

/// What a cleaner gave back.
pub struct Outcome {
    pub rgb: ImageF32,
    /// "done", "ignored: ..." or "refused: ...".
    pub status: String,
    /// Pixels the cleaner says it filled or rebuilt.
    pub reported: usize,
    /// nkscan's `(c, ir_ref)`.
    pub calibration: Option<(f32, f32)>,
}

pub fn run(cleaner: Cleaner, scan: &Scan) -> Result<Outcome> {
    match cleaner {
        Cleaner::Nothing => Ok(Outcome {
            rgb: scan.rgb_f32()?,
            status: "done".into(),
            reported: 0,
            calibration: None,
        }),
        Cleaner::Ours { threshold, grow } => {
            let ir = scan.ir_f32()?;
            ours(scan.rgb_f32()?, &ir, threshold, grow)
        }
        Cleaner::Nkscan { transpose } => {
            let mut planes = Planes::of(scan, transpose);
            let (status, reported, calibration) = match planes.clean() {
                Ok(done) => (
                    done.status(),
                    done.rebuilt,
                    Some((done.cal.c, done.cal.ir_ref)),
                ),
                Err(refusal) => (format!("refused: {refusal}"), 0, None),
            };
            let rgb = planes.interleaved();
            Ok(Outcome {
                rgb: image(scan.width, scan.height, 3, &rgb)?,
                status,
                reported,
                calibration,
            })
        }
    }
}

/// Ours on an image already in floats (the tune command reuses the infrared plane).
pub fn ours(mut rgb: ImageF32, ir: &ImageF32, threshold: f32, grow: u32) -> Result<Outcome> {
    let dust = Dust {
        enabled: true,
        threshold,
        grow_px: grow,
        ..Dust::default()
    };
    let report = remove_dust(&mut rgb, ir, &dust)?;
    let status = if report.applied {
        "done".into()
    } else {
        format!(
            "ignored: plane dark or masks too much ({} pixels)",
            report.masked
        )
    };
    Ok(Outcome {
        rgb,
        status,
        reported: if report.applied { report.masked } else { 0 },
        calibration: None,
    })
}

/// The planes as nkscan takes them: one per channel, `rows` by `cols`.
pub struct Planes {
    pub red: Vec<u16>,
    pub green: Vec<u16>,
    pub blue: Vec<u16>,
    pub ir: Vec<u16>,
    pub rows: usize,
    pub cols: usize,
    pub transposed: bool,
}

/// What nkscan did.
pub struct Cleaned {
    pub rebuilt: usize,
    pub cal: Calibration,
    /// The decimated prescan held no clear film, so the whole frame was measured.
    pub whole_frame: bool,
}

impl Cleaned {
    fn status(&self) -> String {
        if self.whole_frame {
            "done (calibrated on the whole frame)".into()
        } else {
            "done".into()
        }
    }
}

/// One channel of `count`, turned when `transpose`.
fn plane(
    data: &[u16],
    count: usize,
    channel: usize,
    w: usize,
    h: usize,
    transpose: bool,
) -> Vec<u16> {
    let mut out = vec![0u16; w * h];
    if transpose {
        out.par_chunks_mut(h).enumerate().for_each(|(x, row)| {
            for (y, v) in row.iter_mut().enumerate() {
                *v = data[(y * w + x) * count + channel];
            }
        });
    } else {
        out.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                *v = data[(y * w + x) * count + channel];
            }
        });
    }
    out
}

/// Every `step`th pixel of a plane (`decimate` of nkscan's `scan/clean.rs`).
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

impl Planes {
    pub fn of(scan: &Scan, transpose: bool) -> Planes {
        let (w, h) = (scan.width, scan.height);
        let (rows, cols) = if transpose { (w, h) } else { (h, w) };
        Planes {
            red: plane(&scan.rgb, 3, 0, w, h, transpose),
            green: plane(&scan.rgb, 3, 1, w, h, transpose),
            blue: plane(&scan.rgb, 3, 2, w, h, transpose),
            ir: plane(&scan.ir, 1, 0, w, h, transpose),
            rows,
            cols,
            transposed: transpose,
        }
    }

    /// Red, green and blue interleaved, turned back.
    pub fn interleaved(&self) -> Vec<u16> {
        let (rows, cols) = (self.rows, self.cols);
        let (w, h) = if self.transposed {
            (rows, cols)
        } else {
            (cols, rows)
        };
        let mut out = vec![0u16; w * h * 3];
        out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            for (x, pixel) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
                let at = if self.transposed {
                    x * cols + y
                } else {
                    y * cols + x
                };
                *pixel = [self.red[at], self.green[at], self.blue[at]];
            }
        });
        out
    }

    /// `clean_frame` of nkscan's `scan/clean.rs` for an LS-50 colour negative at normal quality.
    /// `Err` is its refusal; the planes are then untouched.
    pub fn clean(&mut self) -> std::result::Result<Cleaned, String> {
        let (rows, cols) = (self.rows, self.cols);
        let step = ((rows * cols) / PRESCAN_PIXELS).isqrt().max(1);
        let small_red = decimate(&self.red, cols, step);
        let small_ir = decimate(&self.ir, cols, step);
        let mut whole_frame = false;
        let cal = dust::calibrate(
            &Prescan {
                red: &small_red,
                ir: &small_ir,
                rows: rows / step,
                cols: cols / step,
            },
            Film::Negative,
        )
        .or_else(|| {
            whole_frame = true;
            dust::calibrate(
                &Prescan {
                    red: &self.red,
                    ir: &self.ir,
                    rows,
                    cols,
                },
                Film::Negative,
            )
        })
        .ok_or_else(|| "no clear film in this frame to calibrate against".to_string())?;
        let options = Options {
            model: Model::Ls50,
            quality: Quality::Normal,
            dpi: DPI,
        };
        let rebuilt = dust::clean(
            [&mut self.red, &mut self.green, &mut self.blue],
            &self.ir,
            &cal,
            rows,
            cols,
            &options,
        );
        Ok(Cleaned {
            rebuilt,
            cal,
            whole_frame,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEVELS: [u16; 3] = [39000, 20000, 6500];
    const IR: u16 = 58000;

    fn flat(w: usize, h: usize) -> Scan {
        let mut rgb = Vec::new();
        let mut ir = Vec::new();
        for i in 0..w * h {
            // A little texture in the infrared, so the planes are not perfectly flat.
            let noise = ((i * 7919) % 101) as u16;
            rgb.extend_from_slice(&LEVELS);
            ir.push(IR + noise);
        }
        Scan {
            width: w,
            height: h,
            rgb,
            ir,
        }
    }

    #[test]
    fn turning_the_planes_and_back_is_the_identity() {
        let mut scan = flat(20, 30);
        for (i, v) in scan.rgb.iter_mut().enumerate() {
            *v = (i % 60000) as u16;
        }
        for transpose in [false, true] {
            assert_eq!(Planes::of(&scan, transpose).interleaved(), scan.rgb);
        }
    }

    /// A red-only change stays red, and a dust spot comes back with each channel at its own level:
    /// both show that the planes reach nkscan and come back in the right order.
    #[test]
    fn the_planes_reach_nkscan_in_the_right_order() {
        let (w, h) = (200usize, 260usize);
        let mut scan = flat(w, h);
        // Red only, well away from the dust.
        for y in 30..40 {
            for x in 150..160 {
                scan.rgb[(y * w + x) * 3] = 30000;
            }
        }
        // Dust: all planes halved, off the diagonal so a turned picture would miss it.
        let spot = |x: usize, y: usize| (x as i64 - 60).pow(2) + (y as i64 - 180).pow(2) <= 16;
        for y in 0..h {
            for x in 0..w {
                if spot(x, y) {
                    let i = y * w + x;
                    for c in 0..3 {
                        scan.rgb[i * 3 + c] /= 2;
                    }
                    scan.ir[i] /= 2;
                }
            }
        }
        for transpose in [false, true] {
            let out = run(Cleaner::Nkscan { transpose }, &scan).unwrap();
            assert_eq!(out.status, "done");
            assert!(out.reported > 0);
            let at = |x: usize, y: usize, c: usize| out.rgb.data[(y * w + x) * 3 + c] * 65535.0;
            assert!((at(155, 35, 0) - 30000.0).abs() < 2.0);
            assert!((at(155, 35, 1) - f32::from(LEVELS[1])).abs() < 2.0);
            assert!((at(155, 35, 2) - f32::from(LEVELS[2])).abs() < 2.0);
            for (c, &level) in LEVELS.iter().enumerate() {
                let got = at(60, 180, c);
                let level = f32::from(level);
                assert!(
                    (got - level).abs() < 0.15 * level,
                    "channel {c}: {got} against {level}"
                );
            }
        }
    }
}
