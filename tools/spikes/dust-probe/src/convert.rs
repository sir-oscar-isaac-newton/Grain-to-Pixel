//! The conversion: the automatic recipe is found once per scan on the uncleaned original, with
//! dust removal off, and that recipe converts every version at full size.

use std::sync::Arc;

use gtp_app::{analyze_for_film, render, to_rgba8_srgb, PipelineInput, RenderTarget};
use gtp_core::recipe::Crop;
use gtp_core::{FilmType, FrameKind, ImageF32, Look, Recipe};
use gtp_edit::crop_edges;

use crate::Result;

/// An 8-bit sRGB picture, three bytes a pixel.
#[derive(Debug, Clone)]
pub struct Rgb8 {
    pub width: usize,
    pub height: usize,
    pub data: Vec<u8>,
}

/// Where the converted picture sits in the scan.
#[derive(Debug, Clone, Copy)]
pub struct Rect {
    pub left: usize,
    pub top: usize,
    pub width: usize,
    pub height: usize,
}

impl Rect {
    #[cfg(test)]
    pub fn full(width: usize, height: usize) -> Rect {
        Rect {
            left: 0,
            top: 0,
            width,
            height,
        }
    }

    /// The scan index of the pixel at (`x`, `y`) of the converted picture.
    pub fn index(&self, x: usize, y: usize, scan_width: usize) -> usize {
        (self.top + y) * scan_width + self.left + x
    }
}

pub struct Conversion {
    pub recipe: Recipe,
    pub rect: Rect,
    pub base: [f32; 3],
}

fn input(rgb: Arc<ImageF32>) -> PipelineInput {
    PipelineInput {
        rgb,
        ir: None,
        film_base: None,
        film_base_trusted: false,
        light: None,
        full_long_edge: None,
        kind: FrameKind::ScanRgbIr,
    }
}

impl Conversion {
    pub fn find(rgb: ImageF32, film: FilmType) -> Result<Conversion> {
        let (width, height) = (rgb.width, rgb.height);
        let analysis = analyze_for_film(&input(Arc::new(rgb)), None, Look::Neutral, film)?;
        let mut recipe = analysis.auto_recipe;
        recipe.dust.enabled = false;
        let [left, top, right, bottom] = crop_edges(width, height, &recipe.geometry.crop);
        Ok(Conversion {
            recipe,
            rect: Rect {
                left,
                top,
                width: right - left,
                height: bottom - top,
            },
            base: analysis.base.rgb,
        })
    }

    /// The cropped picture.
    pub fn picture(&self, rgb: ImageF32) -> Result<Rgb8> {
        develop(rgb, &self.recipe)
    }

    /// The whole scan with the same levels, for viewing places outside the crop.
    pub fn whole(&self, rgb: ImageF32) -> Result<Rgb8> {
        let mut recipe = self.recipe.clone();
        recipe.geometry.crop = Crop::default();
        develop(rgb, &recipe)
    }
}

fn develop(rgb: ImageF32, recipe: &Recipe) -> Result<Rgb8> {
    let out = render(&input(Arc::new(rgb)), recipe, RenderTarget::Full)?;
    let rgba = to_rgba8_srgb(&out)?;
    let mut data = Vec::with_capacity(rgba.len() / 4 * 3);
    for pixel in rgba.as_chunks::<4>().0 {
        data.extend_from_slice(&pixel[..3]);
    }
    Ok(Rgb8 {
        width: out.width as usize,
        height: out.height as usize,
        data,
    })
}
