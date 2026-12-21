//! Efek berbasis layer: blur gaussian (aproksimasi 3x box blur) dan drop shadow.

use crate::node::Color;
use tiny_skia::Pixmap;

/// Efek yang diterapkan pada satu subtree.
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    /// Blur gaussian; `sigma` dalam piksel lokal (mirip CSS `blur()`).
    Blur(f32),
    /// Drop shadow seperti CSS `drop-shadow(dx dy blur color)`.
    Shadow { color: Color, blur: f32, dx: f32, dy: f32 },
}

/// Blur gaussian in-place pada pixmap premultiplied.
pub fn gaussian_blur(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    // Radius box untuk 3 pass agar variansnya ≈ sigma².
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() / 2.0) - 0.5).round().max(1.0) as usize;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut tmp = vec![0u8; data.len()];
    for _ in 0..3 {
        for y in 0..h {
            blur_line(data, &mut tmp, y * w * 4, 4, w, r);
        }
        for x in 0..w {
            blur_line(&tmp, data, x * 4, w * 4, h, r);
        }
    }
}

/// Box blur satu baris/kolom: `n` piksel mulai `start` dengan jarak `stride` byte.
fn blur_line(src: &[u8], dst: &mut [u8], start: usize, stride: usize, n: usize, r: usize) {
    let div = (2 * r + 1) as u32;
    let mut sum = [0u32; 4];
    let px = |i: usize| start + i * stride;
    for i in 0..=r.min(n - 1) {
        for c in 0..4 {
            sum[c] += src[px(i) + c] as u32;
        }
    }
    for i in 0..n {
        let o = px(i);
        for c in 0..4 {
            dst[o + c] = (sum[c] / div) as u8;
        }
        if i + r + 1 < n {
            let a = px(i + r + 1);
            for c in 0..4 {
                sum[c] += src[a + c] as u32;
            }
        }
        if i >= r {
            let d = px(i - r);
            for c in 0..4 {
                sum[c] -= src[d + c] as u32;
            }
        }
    }
}

/// Ganti warna semua piksel dengan `color`, mempertahankan alpha (untuk bayangan).
pub fn tint(pm: &mut Pixmap, color: Color) {
    let ca = color.a as u32;
    for p in pm.data_mut().chunks_exact_mut(4) {
        let a = p[3] as u32 * ca / 255;
        p[0] = (color.r as u32 * a / 255) as u8;
        p[1] = (color.g as u32 * a / 255) as u8;
        p[2] = (color.b as u32 * a / 255) as u8;
        p[3] = a as u8;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_spreads_and_preserves_premultiplied() {
        let mut pm = Pixmap::new(41, 41).unwrap();
        let i = (20 * 41 + 20) * 4;
        pm.data_mut()[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
        let mut pm2 = Pixmap::new(41, 41).unwrap();
        for y in 15..26 { for x in 15..26 { let i = (y * 41 + x) * 4; pm2.data_mut()[i..i + 4].copy_from_slice(&[200, 100, 50, 255]); } }
        gaussian_blur(&mut pm2, 4.0);
        let d = pm2.data();
        assert!(d[(20 * 41 + 10) * 4 + 3] > 0, "blur harus menyebar ke luar kotak");
        assert!(d[(20 * 41 + 20) * 4 + 3] < 255, "pusat harus melemah");
        for p in d.chunks_exact(4) {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
        }
    }
}
