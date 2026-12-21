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
