//! A stored scan: 16-bit linear red, green, blue and infrared, read with the app's own TIFF reader.

use std::path::Path;
use std::sync::Arc;

use gtp_core::ImageF32;
use gtp_io::{read_tiff16, split_rgbi, Limits};
use rayon::prelude::*;

use crate::Result;

#[derive(Debug, Clone)]
pub struct Scan {
    pub width: usize,
    pub height: usize,
    /// Interleaved red, green, blue.
    pub rgb: Vec<u16>,
    pub ir: Vec<u16>,
}

impl Scan {
    /// A 4-channel TIFF, or a 3-channel one with its infrared plane in `ir_path`.
    pub fn load(path: &Path, ir_path: Option<&Path>) -> Result<Scan> {
        let tiff = read_tiff16(path, &Limits::default())?;
        let (rgb, ir) = match ir_path {
            None => split_rgbi(&tiff)?,
            Some(ir_path) => {
                let ir = read_tiff16(ir_path, &Limits::default())?;
                let fits = (tiff.channels, ir.channels) == (3, 1)
                    && (tiff.width, tiff.height) == (ir.width, ir.height);
                if !fits {
                    return Err("the infrared file does not fit the scan".into());
                }
                (tiff.clone(), ir)
            }
        };
        Ok(Scan {
            width: tiff.width as usize,
            height: tiff.height as usize,
            rgb: rgb.data,
            ir: ir.data,
        })
    }

    pub fn pixels(&self) -> usize {
        self.width * self.height
    }

    pub fn rgb_f32(&self) -> Result<ImageF32> {
        image(self.width, self.height, 3, &self.rgb)
    }

    pub fn ir_f32(&self) -> Result<Arc<ImageF32>> {
        Ok(Arc::new(image(self.width, self.height, 1, &self.ir)?))
    }
}

/// 16-bit samples as the app's linear float image (`v / 65535`).
pub fn image(width: usize, height: usize, channels: u8, data: &[u16]) -> Result<ImageF32> {
    let data = data.par_iter().map(|&v| f32::from(v) / 65535.0).collect();
    Ok(ImageF32::new(
        u32::try_from(width)?,
        u32::try_from(height)?,
        channels,
        data,
    )?)
}

/// The value at `share` (0 to 1) from the dark end of a plane.
pub fn percentile(plane: &[u16], share: f64) -> u16 {
    let mut histogram = vec![0usize; 1 << 16];
    for &v in plane {
        histogram[usize::from(v)] += 1;
    }
    let target = (plane.len() as f64 * share) as usize;
    let mut seen = 0;
    for (value, count) in histogram.iter().enumerate() {
        seen += count;
        if seen > target {
            return value as u16;
        }
    }
    u16::MAX
}
