//! Efek berbasis layer: blur gaussian (aproksimasi 3x box blur) dan drop shadow.

use crate::node::Color;
use rayon::prelude::*;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// Efek yang diterapkan pada satu subtree.
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    /// Blur gaussian; `sigma` dalam piksel lokal (mirip CSS `blur()`).
    Blur(f32),
    /// Drop shadow seperti CSS `drop-shadow(dx dy blur color)`.
    Shadow { color: Color, blur: f32, dx: f32, dy: f32 },
    /// Matriks warna 4×5 (baris R,G,B,A; kolom ke-5 = offset), domain 0..1, alpha tidak premultiplied.
    /// Dibuat lewat [`ColorMatrix`]: brightness, contrast, saturate, grayscale, sepia, hue-rotate, invert.
    ColorMatrix(ColorMatrix),
    /// Komposit subtree ke latar dengan blend mode (multiply, screen, overlay, ...).
    Blend(tiny_skia::BlendMode),
}

/// Matriks warna 4×5 (definisi sama dengan CSS Filter Effects).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorMatrix(pub [f32; 20]);

impl ColorMatrix {
    pub const IDENTITY: ColorMatrix = ColorMatrix([
        1.0, 0.0, 0.0, 0.0, 0.0, //
        0.0, 1.0, 0.0, 0.0, 0.0, //
        0.0, 0.0, 1.0, 0.0, 0.0, //
        0.0, 0.0, 0.0, 1.0, 0.0,
    ]);

    fn rgb(m: [f32; 9], off: [f32; 3]) -> Self {
        ColorMatrix([
            m[0], m[1], m[2], 0.0, off[0], //
            m[3], m[4], m[5], 0.0, off[1], //
            m[6], m[7], m[8], 0.0, off[2], //
            0.0, 0.0, 0.0, 1.0, 0.0,
        ])
    }

    /// 1 = asli, 0 = hitam, >1 lebih terang.
    pub fn brightness(b: f32) -> Self {
        Self::rgb([b, 0.0, 0.0, 0.0, b, 0.0, 0.0, 0.0, b], [0.0; 3])
    }
    /// 1 = asli, 0 = abu-abu rata, >1 lebih kontras.
    pub fn contrast(c: f32) -> Self {
        let o = 0.5 - 0.5 * c;
        Self::rgb([c, 0.0, 0.0, 0.0, c, 0.0, 0.0, 0.0, c], [o; 3])
    }
    /// 1 = asli, 0 = hitam-putih, >1 lebih jenuh.
    pub fn saturate(s: f32) -> Self {
        Self::rgb(
            [
                0.2126 + 0.7874 * s, 0.7152 - 0.7152 * s, 0.0722 - 0.0722 * s,
                0.2126 - 0.2126 * s, 0.7152 + 0.2848 * s, 0.0722 - 0.0722 * s,
                0.2126 - 0.2126 * s, 0.7152 - 0.7152 * s, 0.0722 + 0.9278 * s,
            ],
            [0.0; 3],
        )
    }
    /// 0 = asli, 1 = hitam-putih penuh.
    pub fn grayscale(g: f32) -> Self {
        Self::saturate(1.0 - g.clamp(0.0, 1.0))
    }
    /// 0 = asli, 1 = sepia penuh.
    pub fn sepia(s: f32) -> Self {
        let s = s.clamp(0.0, 1.0);
        let i = 1.0 - s;
        Self::rgb(
            [
                0.393 + 0.607 * i, 0.769 - 0.769 * i, 0.189 - 0.189 * i,
                0.349 - 0.349 * i, 0.686 + 0.314 * i, 0.168 - 0.168 * i,
                0.272 - 0.272 * i, 0.534 - 0.534 * i, 0.131 + 0.869 * i,
            ],
            [0.0; 3],
        )
    }
    /// Putar rona warna (derajat).
    pub fn hue_rotate(deg: f32) -> Self {
        let (c, s) = (deg.to_radians().cos(), deg.to_radians().sin());
        Self::rgb(
            [
                0.213 + c * 0.787 - s * 0.213, 0.715 - c * 0.715 - s * 0.715, 0.072 - c * 0.072 + s * 0.928,
                0.213 - c * 0.213 + s * 0.143, 0.715 + c * 0.285 + s * 0.140, 0.072 - c * 0.072 - s * 0.283,
                0.213 - c * 0.213 - s * 0.787, 0.715 - c * 0.715 + s * 0.715, 0.072 + c * 0.928 + s * 0.072,
            ],
            [0.0; 3],
        )
    }
    /// 0 = asli, 1 = negatif penuh.
    pub fn invert(v: f32) -> Self {
        let k = 1.0 - 2.0 * v.clamp(0.0, 1.0);
        Self::rgb([k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, k], [v.clamp(0.0, 1.0); 3])
    }

    /// Gabungkan: hasilnya = terapkan `self` dulu, lalu `next`.
    pub fn then(self, next: ColorMatrix) -> ColorMatrix {
        let (a, b) = (next.0, self.0);
        let mut o = [0.0f32; 20];
        for r in 0..4 {
            for c in 0..5 {
                let mut v = if c == 4 { a[r * 5 + 4] } else { 0.0 };
                for k in 0..4 {
                    v += a[r * 5 + k] * b[k * 5 + c];
                }
                o[r * 5 + c] = v;
            }
        }
        ColorMatrix(o)
    }

    /// Terapkan ke satu warna RGBA (0..1, tidak premultiplied).
    pub fn apply(&self, px: [f32; 4]) -> [f32; 4] {
        let m = &self.0;
        std::array::from_fn(|r| {
            (m[r * 5] * px[0] + m[r * 5 + 1] * px[1] + m[r * 5 + 2] * px[2] + m[r * 5 + 3] * px[3] + m[r * 5 + 4]).clamp(0.0, 1.0)
        })
    }
}

/// Terapkan matriks warna ke pixmap premultiplied (paralel).
pub fn apply_color_matrix(pm: &mut Pixmap, m: &ColorMatrix) {
    pm.data_mut().par_chunks_mut(4 * 256).for_each(|chunk| {
        for p in chunk.chunks_exact_mut(4) {
            if p[3] == 0 {
                continue;
            }
            let a = p[3] as f32 / 255.0;
            let px = [p[0] as f32 / 255.0 / a, p[1] as f32 / 255.0 / a, p[2] as f32 / 255.0 / a, a];
            let [r, g, b, na] = m.apply(px.map(|v| v.min(1.0)));
            p[0] = (r * na * 255.0).round() as u8;
            p[1] = (g * na * 255.0).round() as u8;
            p[2] = (b * na * 255.0).round() as u8;
            p[3] = (na * 255.0).round() as u8;
        }
    });
}

/// Blur gaussian in-place pada pixmap premultiplied.
///
/// Sigma besar dihitung pada salinan yang diperkecil lalu diperbesar kembali
/// (hasil visual hampir sama, jauh lebih cepat). Baris diproses paralel.
pub fn gaussian_blur(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let d = if sigma <= 6.0 { 1 } else { ((sigma / 3.0).floor() as u32).clamp(2, 8) };
    if d == 1 || pm.width() < 4 * d || pm.height() < 4 * d {
        blur_exact(pm, sigma);
        return;
    }
    let (w, h) = (pm.width(), pm.height());
    let (sw, sh) = (w.div_ceil(d), h.div_ceil(d));
    let Some(mut small) = Pixmap::new(sw, sh) else { return blur_exact(pm, sigma) };
    let (fx, fy) = (sw as f32 / w as f32, sh as f32 / h as f32);
    let down = PixmapPaint { quality: FilterQuality::Bicubic, ..Default::default() };
    small.draw_pixmap(0, 0, pm.as_ref(), &down, Transform::from_scale(fx, fy), None);
    blur_exact(&mut small, sigma / d as f32);
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let up = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
    pm.draw_pixmap(0, 0, small.as_ref(), &up, Transform::from_scale(1.0 / fx, 1.0 / fy), None);
}

/// Blur gaussian penuh-resolusi: 3 pass box blur horizontal, transpose, 3 pass lagi.
pub fn blur_exact(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    // Radius box untuk 3 pass agar variansnya ≈ sigma².
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() / 2.0) - 0.5).round().max(1.0) as usize;
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let data = pm.data_mut();
    let mut a = data.to_vec();
    let mut b = vec![0u8; a.len()];
    blur_rows(&mut a, &mut b, w, h, r);
    transpose(&a, &mut b, w, h);
    blur_rows(&mut b, &mut a, h, w, r);
    transpose(&b, data, h, w);
}

/// 3 pass box blur per baris (paralel). Hasil akhir ada di `buf`.
fn blur_rows(buf: &mut [u8], tmp: &mut [u8], w: usize, _h: usize, r: usize) {
    let row = w * 4;
    for pass in 0..3 {
        let (src, dst): (&[u8], &mut [u8]) = if pass % 2 == 0 { (&*buf, &mut *tmp) } else { (&*tmp, &mut *buf) };
        dst.par_chunks_mut(row).zip(src.par_chunks(row)).for_each(|(d, s)| blur_line(s, d, 0, 4, w, r));
    }
    // 3 pass ganjil → hasil di tmp; salin balik.
    buf.copy_from_slice(tmp);
}

/// Transpose gambar RGBA w×h menjadi h×w.
fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    dst.par_chunks_mut(h * 4).enumerate().for_each(|(x, out)| {
        for y in 0..h {
            let s = (y * w + x) * 4;
            out[y * 4..y * 4 + 4].copy_from_slice(&src[s..s + 4]);
        }
    });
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
        blur_exact(&mut pm2, 4.0);
        let d = pm2.data();
        assert!(d[(20 * 41 + 10) * 4 + 3] > 0, "blur harus menyebar ke luar kotak");
        assert!(d[(20 * 41 + 20) * 4 + 3] < 255, "pusat harus melemah");
        for p in d.chunks_exact(4) {
            assert!(p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3]);
        }
    }
}

#[cfg(test)]
mod more_tests {
    use super::*;

    #[test]
    fn color_matrices_match_css() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let g = ColorMatrix::grayscale(1.0).apply(red);
        assert!((g[0] - 0.2126).abs() < 1e-3 && (g[1] - 0.2126).abs() < 1e-3);
        assert_eq!(ColorMatrix::invert(1.0).apply([0.2, 0.4, 0.6, 1.0]).map(|v| (v * 10.0).round()), [8.0, 6.0, 4.0, 10.0]);
        let h = ColorMatrix::hue_rotate(360.0).apply([0.3, 0.6, 0.9, 1.0]);
        assert!((h[0] - 0.3).abs() < 1e-3 && (h[2] - 0.9).abs() < 1e-3);
        // Komposisi = terapkan berurutan.
        let px = [0.3, 0.5, 0.7, 1.0];
        let a = ColorMatrix::contrast(1.5).then(ColorMatrix::brightness(0.8));
        let seq = ColorMatrix::brightness(0.8).apply(ColorMatrix::contrast(1.5).apply(px));
        let fused = a.apply(px);
        for i in 0..4 { assert!((seq[i] - fused[i]).abs() < 1e-5); }
    }

    #[test]
    fn fast_blur_close_to_exact() {
        let mut a = Pixmap::new(200, 120).unwrap();
        let mut paint = tiny_skia::Paint::default();
        paint.set_color_rgba8(255, 120, 0, 255);
        a.fill_rect(tiny_skia::Rect::from_xywh(60.0, 30.0, 80.0, 60.0).unwrap(), &paint, Transform::identity(), None);
        let mut b = a.clone();
        blur_exact(&mut a, 16.0);
        gaussian_blur(&mut b, 16.0);
        let diff: u64 = a.data().iter().zip(b.data()).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64).sum();
        let avg = diff as f64 / a.data().len() as f64;
        assert!(avg < 3.0, "selisih rata-rata {avg}");
    }
}
