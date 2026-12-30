//! The model of Nikon Scan's conversion (R-08): the app's inversion, one tone curve shared by all
//! channels and frames, a 3x3 matrix whose rows add to 1, then sRGB and CIELAB D50.
//!
//! ```text
//! D_c = -log10(T_c / base_c)
//! P_c = max(0, (D_c - black_c) / (white_c - black_c))      as gtp-negative inverts
//! v_c = curve(P_c)
//! L   = clip(M v, 0, 1)                                    linear sRGB
//! ```
//!
//! The curve is piecewise linear on [`KNOTS`] in the encoded value `g` (linear light is `g^2.2`).
//! It is monotone, it rises everywhere below P = 1 and its values at P = 0 and P = 1 are fixed
//! ([`G_AT_BLACK`], [`G_AT_WHITE`]):
//! that pins the scale freedom between the curve and the points, so a black point is the density
//! rendered at `G_AT_BLACK` and a white point the density rendered at `G_AT_WHITE`.

use std::sync::OnceLock;

use crate::delta_e::delta_e2000;

/// The knots of the tone curve, in P.
pub const KNOTS: [f64; 11] = [0.0, 0.07, 0.15, 0.25, 0.4, 0.55, 0.7, 0.85, 1.0, 1.15, 1.35];
/// The knot at P = 1.
const WHITE_KNOT: usize = 8;
/// The encoded output of the curve at P = 0, fixed (linear 0.0005).
pub const G_AT_BLACK: f64 = 0.03;
/// The encoded output of the curve at P = 1, fixed (linear 0.79).
pub const G_AT_WHITE: f64 = 0.9;
/// Below white the curve never rises more slowly than this share of its mean slope from P = 0 to
/// one. Without it the curve can reach its white value early and stay flat up to P = 1, and then
/// the fixed values no longer pin the points: any white point beyond the picture fits as well.
const MIN_SLOPE_SHARE: f64 = 0.15;
/// Linear light is the encoded curve value to this power.
const GAMMA: f64 = 2.2;
/// The free numbers of the curve: eight increments from P = 0 to 1 and two above.
pub const CURVE_PARAMS: usize = 10;
/// The free numbers of the matrix: the off-diagonals, row by row.
pub const MATRIX_PARAMS: usize = 6;

/// A density, a linear colour or a Lab colour.
pub type Triple = [f64; 3];

/// The black and white points of one frame, as densities above the film base.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Points {
    /// The density that maps to P = 0, per channel.
    pub black: Triple,
    /// The density that maps to P = 1, per channel.
    pub white: Triple,
}

/// The smallest distance between a black and a white point the model accepts.
pub const MIN_RANGE: f64 = 0.02;

impl Points {
    /// P of a density, exactly as the app's inversion: linear between the points, not below 0.
    pub fn positive(&self, density: Triple) -> Triple {
        std::array::from_fn(|c| {
            let range = (self.white[c] - self.black[c]).max(MIN_RANGE);
            ((density[c] - self.black[c]) / range).max(0.0)
        })
    }

    /// White minus black, per channel.
    pub fn range(&self) -> Triple {
        std::array::from_fn(|c| (self.white[c] - self.black[c]).max(MIN_RANGE))
    }
}

/// The density of a transmittance relative to the film base `base`, floored as the app floors it.
pub fn density(transmittance: f32, base: f32) -> f64 {
    -f64::from((transmittance / base.max(1e-6)).max(1e-6)).log10()
}

/// The curve's knot values from its free numbers.
pub fn curve_knots(theta: &[f64]) -> [f64; 11] {
    let mut knots = [G_AT_BLACK; 11];
    let top = theta[..WHITE_KNOT].iter().fold(f64::MIN, |a, &b| a.max(b));
    let weights: [f64; WHITE_KNOT] = std::array::from_fn(|i| (theta[i] - top).exp());
    let total: f64 = weights.iter().sum();
    let mut sum = 0.0;
    for (i, weight) in weights.iter().enumerate() {
        sum += weight;
        let free = (1.0 - MIN_SLOPE_SHARE) * sum / total;
        let floor = MIN_SLOPE_SHARE * KNOTS[i + 1] / KNOTS[WHITE_KNOT];
        knots[i + 1] = G_AT_BLACK + (G_AT_WHITE - G_AT_BLACK) * (free + floor);
    }
    knots[WHITE_KNOT] = G_AT_WHITE;
    // Above white each knot takes a share of what is left up to 1.
    let share = |t: f64| 1.0 / (1.0 + (-t).exp());
    for i in WHITE_KNOT + 1..KNOTS.len() {
        let below = knots[i - 1];
        knots[i] = below + (1.0 - below) * share(theta[i - 1]);
    }
    knots
}

/// Free numbers that start the curve near a square root in the encoded value (near the app's
/// straight line in linear light).
pub fn initial_curve() -> [f64; CURVE_PARAMS] {
    let mut theta = [0.0; CURVE_PARAMS];
    for (i, t) in theta.iter_mut().take(WHITE_KNOT).enumerate() {
        *t = (KNOTS[i + 1].sqrt() - KNOTS[i].sqrt()).ln();
    }
    theta[WHITE_KNOT] = (0.4f64 / 0.6).ln();
    theta[WHITE_KNOT + 1] = (0.4f64 / 0.6).ln();
    theta
}

/// A 3x3 matrix, row by row.
pub type Matrix = [[f64; 3]; 3];

/// The matrix with these off-diagonals; each diagonal makes its row add to 1.
pub fn matrix_from(off: &[f64]) -> Matrix {
    [
        [1.0 - off[0] - off[1], off[0], off[1]],
        [off[2], 1.0 - off[2] - off[3], off[3]],
        [off[4], off[5], 1.0 - off[4] - off[5]],
    ]
}

/// What the app does today: P is linear Rec.2020, converted to sRGB primaries.
pub fn default_off_diagonals() -> [f64; MATRIX_PARAMS] {
    [-0.5876, -0.0728, -0.1246, -0.0083, -0.0182, -0.1006]
}

/// A tone curve and a matrix.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
pub struct Model {
    /// The curve's encoded values at [`KNOTS`].
    pub knots: [f64; 11],
    pub matrix: Matrix,
}

impl Model {
    /// The linear light the curve gives for P.
    pub fn tone(&self, p: f64) -> f64 {
        let p = p.clamp(KNOTS[0], KNOTS[KNOTS.len() - 1]);
        let upper = KNOTS[1..]
            .iter()
            .position(|k| p <= *k)
            .map_or(KNOTS.len() - 1, |i| i + 1);
        let (a, b) = (KNOTS[upper - 1], KNOTS[upper]);
        let t = (p - a) / (b - a);
        (self.knots[upper - 1] + t * (self.knots[upper] - self.knots[upper - 1])).powf(GAMMA)
    }

    /// The linear sRGB of a density with these points, clipped to 0..1, times `gain`.
    pub fn linear(&self, density: Triple, points: &Points, gain: f64) -> Triple {
        let v = points.positive(density).map(|p| self.tone(p));
        std::array::from_fn(|r| {
            let row = self.matrix[r];
            (gain * (row[0] * v[0] + row[1] * v[1] + row[2] * v[2])).clamp(0.0, 1.0)
        })
    }

    /// The Lab colour of a density with these points.
    pub fn lab(&self, density: Triple, points: &Points) -> Triple {
        lab_d50(self.linear(density, points, 1.0))
    }

    /// CIEDE2000 between the model's colour of a density and `reference`.
    pub fn delta_e(&self, density: Triple, points: &Points, gain: f64, reference: [f32; 3]) -> f32 {
        let lab = lab_d50(self.linear(density, points, gain));
        delta_e2000(lab.map(|v| v as f32), reference)
    }
}

/// D50 white.
const D50: Triple = [0.9642, 1.0, 0.8249];
const SRGB_TO_XYZ: Matrix = [
    [0.412_456_4, 0.357_576_1, 0.180_437_5],
    [0.212_672_9, 0.715_152_2, 0.072_175_0],
    [0.019_333_9, 0.119_192_0, 0.950_304_1],
];
/// The Bradford cone response.
const BRADFORD: Matrix = [
    [0.895_1, 0.266_4, -0.161_4],
    [-0.750_2, 1.713_5, 0.036_7],
    [0.038_9, -0.068_5, 1.029_6],
];

fn times(m: &Matrix, v: Triple) -> Triple {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn inverse(m: &Matrix) -> Matrix {
    let cofactor = |r: usize, c: usize| {
        let (r0, r1) = ((r + 1) % 3, (r + 2) % 3);
        let (c0, c1) = ((c + 1) % 3, (c + 2) % 3);
        m[r0][c0] * m[r1][c1] - m[r0][c1] * m[r1][c0]
    };
    let determinant: f64 = (0..3).map(|c| m[0][c] * cofactor(0, c)).sum();
    std::array::from_fn(|r| std::array::from_fn(|c| cofactor(c, r) / determinant))
}

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

/// Linear sRGB to XYZ adapted to D50 (Bradford), each row divided by the D50 white. The source
/// white is that of the sRGB matrix itself, so that a grey has a* and b* of exactly 0.
fn srgb_to_relative_d50() -> &'static Matrix {
    static MATRIX: OnceLock<Matrix> = OnceLock::new();
    MATRIX.get_or_init(|| {
        let source = times(&BRADFORD, times(&SRGB_TO_XYZ, [1.0; 3]));
        let target = times(&BRADFORD, D50);
        let scale: Matrix = std::array::from_fn(|r| {
            std::array::from_fn(|c| if r == c { target[r] / source[r] } else { 0.0 })
        });
        let adapt = product(&inverse(&BRADFORD), &product(&scale, &BRADFORD));
        let all = product(&adapt, &SRGB_TO_XYZ);
        std::array::from_fn(|r| std::array::from_fn(|c| all[r][c] / D50[r]))
    })
}

/// CIELAB D50 of a linear sRGB colour.
pub fn lab_d50(linear: Triple) -> Triple {
    let [fx, fy, fz] = times(srgb_to_relative_d50(), linear).map(|t| {
        if t > 216.0 / 24389.0 {
            t.cbrt()
        } else {
            (24389.0 / 27.0 * t + 16.0) / 116.0
        }
    });
    [116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz)]
}

/// An sRGB-encoded value (0 to 1) as linear light.
pub fn srgb_decode(v: f64) -> f64 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear light (0 to 1) as an sRGB-encoded value.
pub fn srgb_encode(v: f64) -> f64 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grey_stays_grey_through_any_fitted_matrix() {
        let knots = curve_knots(&initial_curve());
        for off in [
            [0.0; 6],
            default_off_diagonals(),
            [0.4, -0.9, 0.3, 0.2, -0.5, 0.7],
        ] {
            let model = Model {
                knots,
                matrix: matrix_from(&off),
            };
            for row in model.matrix {
                assert!((row.iter().sum::<f64>() - 1.0).abs() < 1e-12);
            }
            let points = Points {
                black: [0.1, 0.2, 0.3],
                white: [1.1, 1.4, 1.7],
            };
            for p in [0.0, 0.2, 0.55, 0.9] {
                let density = std::array::from_fn(|c| points.black[c] + p * points.range()[c]);
                let lab = model.lab(density, &points);
                assert!(lab[1].abs() < 1e-6 && lab[2].abs() < 1e-6, "{lab:?}");
            }
        }
    }

    #[test]
    fn the_curve_is_monotone_with_fixed_values_at_black_and_white() {
        for seed in 0..20u32 {
            let theta: Vec<f64> = (0..CURVE_PARAMS as u32)
                .map(|i| (f64::from(seed * 31 + i * 17 % 11) * 0.7).sin() * 3.0)
                .collect();
            let knots = curve_knots(&theta);
            assert_eq!(knots[0], G_AT_BLACK);
            assert_eq!(knots[WHITE_KNOT], G_AT_WHITE);
            assert!(knots.windows(2).all(|w| w[1] >= w[0]), "{knots:?}");
            assert!(knots.iter().all(|g| (0.0..=1.0).contains(g)));
        }
        let model = Model {
            knots: curve_knots(&initial_curve()),
            matrix: matrix_from(&[0.0; 6]),
        };
        assert!((model.tone(0.0) - G_AT_BLACK.powf(2.2)).abs() < 1e-12);
        assert!((model.tone(1.0) - G_AT_WHITE.powf(2.2)).abs() < 1e-12);
        assert_eq!(model.tone(9.0), model.tone(1.35));
    }

    /// The app's own render of a recipe with only black and white points is its inversion of the
    /// film base's densities: `positive` must give the same numbers.
    #[test]
    fn positive_values_are_what_the_apps_render_gives() {
        use std::sync::Arc;

        use gtp_app::{render, PipelineInput, RenderTarget};
        use gtp_core::recipe::Recipe;
        use gtp_core::{FrameKind, ImageF32};

        let base = [0.8f32, 0.5, 0.3];
        // Transmittances relative to the base: below black, inside and above white.
        let relative = [
            [0.9f32, 0.8, 0.7],
            [0.3, 0.2, 0.1],
            [0.12, 0.09, 0.02],
            [0.05, 0.03, 0.004],
        ];
        let data = relative
            .iter()
            .flat_map(|t| [t[0] * base[0], t[1] * base[1], t[2] * base[2]])
            .collect();
        let input = PipelineInput {
            rgb: Arc::new(ImageF32::new(4, 1, 3, data).unwrap()),
            ir: None,
            film_base: Some(base),
            film_base_trusted: true,
            light: None,
            full_long_edge: None,
            kind: FrameKind::ScanRgbIr,
        };
        let mut recipe = Recipe::default();
        recipe.invert.black = [0.1, 0.2, 0.3];
        recipe.invert.white = [1.1, 1.2, 1.9];
        let out = render(&input, &recipe, RenderTarget::Full).unwrap();
        let points = Points {
            black: recipe.invert.black.map(f64::from),
            white: recipe.invert.white.map(f64::from),
        };
        let mut inside = 0;
        for (pixel, relative) in out.data.as_chunks::<3>().0.iter().zip(relative) {
            let want = points.positive(std::array::from_fn(|c| {
                density(relative[c] * base[c], base[c])
            }));
            for (got, want) in pixel.iter().zip(want) {
                // The render may clip at 1, which the model leaves to its curve.
                if want <= 1.0 {
                    assert!((f64::from(*got) - want).abs() < 1e-4, "{got} {want}");
                    inside += 1;
                }
            }
        }
        assert!(inside >= 8, "{inside}");
    }

    #[test]
    fn positive_values_start_at_the_black_point_and_densities_are_floored() {
        let points = Points {
            black: [0.1, 0.2, 0.3],
            white: [1.1, 1.2, 2.3],
        };
        let p = points.positive([0.05, 0.7, 2.3]);
        assert_eq!(p[0], 0.0);
        assert!((p[1] - 0.5).abs() < 1e-12 && (p[2] - 1.0).abs() < 1e-12);
        let base = 0.5;
        assert!((density(0.05, base) - 1.0).abs() < 1e-6);
        assert!((density(0.0, base) - 6.0).abs() < 1e-6);
    }

    #[test]
    fn lab_of_white_grey_and_red() {
        let white = lab_d50([1.0; 3]);
        assert!((white[0] - 100.0).abs() < 1e-9 && white[1].abs() < 1e-9 && white[2].abs() < 1e-9);
        // The published D50 Lab of sRGB red is about 54.3, 80.8, 69.9.
        let red = lab_d50([1.0, 0.0, 0.0]);
        assert!(
            (red[0] - 54.29).abs() < 0.1
                && (red[1] - 80.8).abs() < 0.2
                && (red[2] - 69.9).abs() < 0.2,
            "{red:?}"
        );
        for v in [0.001, 0.2, 0.9] {
            assert!((srgb_decode(srgb_encode(v)) - v).abs() < 1e-9);
        }
    }

    #[test]
    fn srgb_has_its_published_values() {
        assert!((srgb_decode(0.5) - 0.214_041).abs() < 1e-6);
        assert!((srgb_decode(0.02) - 0.02 / 12.92).abs() < 1e-12);
        assert!((srgb_encode(0.214_041) - 0.5).abs() < 1e-6);
    }
}
