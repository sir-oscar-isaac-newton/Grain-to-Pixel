//! CIE Lab (D65) of 8-bit sRGB, and Delta E76.

use std::sync::LazyLock;

/// 8-bit sRGB to linear light.
static LINEAR: LazyLock<[f32; 256]> = LazyLock::new(|| {
    std::array::from_fn(|i| {
        let v = i as f32 / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    })
});

fn f(t: f32) -> f32 {
    if t > 216.0 / 24389.0 {
        t.cbrt()
    } else {
        (24389.0 / 27.0 * t + 16.0) / 116.0
    }
}

pub fn lab(rgb: &[u8]) -> [f32; 3] {
    let l = &*LINEAR;
    let (r, g, b) = (
        l[usize::from(rgb[0])],
        l[usize::from(rgb[1])],
        l[usize::from(rgb[2])],
    );
    let x = f((0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / 0.950_47);
    let y = f(0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b);
    let z = f((0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b) / 1.088_83);
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// Delta E76 between two 8-bit sRGB pixels; 0 at once when the bytes are the same.
pub fn delta_e(a: &[u8], b: &[u8]) -> f32 {
    if a[..3] == b[..3] {
        return 0.0;
    }
    let (p, q) = (lab(a), lab(b));
    p.iter()
        .zip(q)
        .map(|(x, y)| (x - y) * (x - y))
        .sum::<f32>()
        .sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_black_and_red_are_where_they_belong() {
        assert!((lab(&[255, 255, 255])[0] - 100.0).abs() < 0.01);
        assert!(lab(&[0, 0, 0])[0].abs() < 0.01);
        let red = lab(&[255, 0, 0]);
        assert!((red[0] - 53.24).abs() < 0.1 && (red[1] - 80.09).abs() < 0.2);
        assert_eq!(delta_e(&[10, 20, 30], &[10, 20, 30]), 0.0);
        assert!((delta_e(&[255, 255, 255], &[0, 0, 0]) - 100.0).abs() < 0.01);
    }
}
