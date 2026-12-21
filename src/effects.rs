//! Layer-based effects: gaussian blur (approximated by 3× box blur) and drop shadow.

use crate::node::Color;
use rayon::prelude::*;
use tiny_skia::{FilterQuality, Pixmap, PixmapPaint, Transform};

/// Effect applied to a single subtree.
#[derive(Clone, Copy, Debug)]
pub enum Effect {
    /// Gaussian blur; `sigma` in local pixels (like CSS `blur()`).
    Blur(f32),
    /// Drop shadow like CSS `drop-shadow(dx dy blur color)`.
    Shadow { color: Color, blur: f32, dx: f32, dy: f32 },
    /// 4×5 colour matrix (rows R,G,B,A; 5th column = offset), 0..1 domain, non-premultiplied alpha.
    /// Build one with [`ColorMatrix`]: brightness, contrast, saturate, grayscale, sepia, hue-rotate, invert.
    ColorMatrix(ColorMatrix),
    /// Composite the subtree onto the backdrop with a blend mode (multiply, screen, overlay, ...).
    Blend(tiny_skia::BlendMode),
    /// 3D rotation with perspective (CSS `rotateX/rotateY` + `perspective`).
    Rotate3d(Rotate3d),
}

/// 4×5 colour matrix (same definition as CSS Filter Effects).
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

    /// 1 = original, 0 = black, >1 brighter.
    pub fn brightness(b: f32) -> Self {
        Self::rgb([b, 0.0, 0.0, 0.0, b, 0.0, 0.0, 0.0, b], [0.0; 3])
    }
    /// 1 = original, 0 = flat grey, >1 more contrast.
    pub fn contrast(c: f32) -> Self {
        let o = 0.5 - 0.5 * c;
        Self::rgb([c, 0.0, 0.0, 0.0, c, 0.0, 0.0, 0.0, c], [o; 3])
    }
    /// 1 = original, 0 = black & white, >1 more saturated.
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
    /// 0 = original, 1 = fully grayscale.
    pub fn grayscale(g: f32) -> Self {
        Self::saturate(1.0 - g.clamp(0.0, 1.0))
    }
    /// 0 = original, 1 = full sepia.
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
    /// Rotate the hue (degrees).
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
    /// 0 = original, 1 = full negative.
    pub fn invert(v: f32) -> Self {
        let k = 1.0 - 2.0 * v.clamp(0.0, 1.0);
        Self::rgb([k, 0.0, 0.0, 0.0, k, 0.0, 0.0, 0.0, k], [v.clamp(0.0, 1.0); 3])
    }

    /// Combine: the result applies `self` first, then `next`.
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

    /// Apply to a single RGBA colour (0..1, non-premultiplied).
    pub fn apply(&self, px: [f32; 4]) -> [f32; 4] {
        let m = &self.0;
        std::array::from_fn(|r| {
            (m[r * 5] * px[0] + m[r * 5 + 1] * px[1] + m[r * 5 + 2] * px[2] + m[r * 5 + 3] * px[3] + m[r * 5 + 4]).clamp(0.0, 1.0)
        })
    }
}

/// Apply a colour matrix to a premultiplied pixmap (parallel).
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

/// In-place gaussian blur on a premultiplied pixmap.
///
/// Large sigmas are computed on a downscaled copy and scaled back up
/// (nearly the same visually, much faster). Rows are processed in parallel.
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

/// Full-resolution gaussian blur: 3 horizontal box-blur passes, transpose, 3 more passes.
pub fn blur_exact(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    // Box radii for the 3 passes so the variance ≈ sigma².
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

/// 3 box-blur passes per row (parallel). The final result ends up in `buf`.
fn blur_rows(buf: &mut [u8], tmp: &mut [u8], w: usize, _h: usize, r: usize) {
    let row = w * 4;
    for pass in 0..3 {
        let (src, dst): (&[u8], &mut [u8]) = if pass % 2 == 0 { (&*buf, &mut *tmp) } else { (&*tmp, &mut *buf) };
        dst.par_chunks_mut(row).zip(src.par_chunks(row)).for_each(|(d, s)| blur_line(s, d, 0, 4, w, r));
    }
    // An odd number of passes → the result is in tmp; copy it back.
    buf.copy_from_slice(tmp);
}

/// Transpose an RGBA w×h image into h×w.
fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    dst.par_chunks_mut(h * 4).enumerate().for_each(|(x, out)| {
        for y in 0..h {
            let s = (y * w + x) * 4;
            out[y * 4..y * 4 + 4].copy_from_slice(&src[s..s + 4]);
        }
    });
}

/// Box-blur one row/column: `n` pixels starting at `start`, spaced `stride` bytes apart.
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

/// Replace the colour of every pixel with `color`, keeping alpha (for shadows).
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
        assert!(d[(20 * 41 + 10) * 4 + 3] > 0, "blur must spread outside the box");
        assert!(d[(20 * 41 + 20) * 4 + 3] < 255, "the centre must weaken");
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
        // Composition = apply in sequence.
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
        assert!(avg < 3.0, "average difference {avg}");
    }
}

// ----------------------------------------------------------------------------
// 3D transforms with perspective (like CSS `perspective()` + `rotateX/Y()`)
// ----------------------------------------------------------------------------

/// 3D rotation of a layer around its origin, seen with perspective.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotate3d {
    /// X-axis rotation (degrees): the top moves away for positive values.
    pub rx: f32,
    /// Y-axis rotation (degrees): the right side moves away for positive values.
    pub ry: f32,
    /// Origin (rotation centre) in local coordinates.
    pub cx: f32,
    pub cy: f32,
    /// Viewing distance (px), like CSS `perspective`. Smaller = more dramatic.
    pub perspective: f32,
    /// Shift along the Z axis after rotation (negative = away).
    pub tz: f32,
}

impl Rotate3d {
    /// Project the point (x, y, z=0) — coordinates are already relative to the canvas.
    pub fn project(&self, x: f32, y: f32, cx: f32, cy: f32, persp: f32) -> Option<(f32, f32)> {
        let (sy, cyr) = self.ry.to_radians().sin_cos();
        let (sx, cxr) = self.rx.to_radians().sin_cos();
        let (px, py) = (x - cx, y - cy);
        // rotateY then rotateX (positive z = toward the viewer).
        let x1 = px * cyr;
        let z1 = -px * sy;
        let y2 = py * cxr - z1 * sx;
        let z2 = py * sx + z1 * cxr + self.tz;
        let d = persp - z2;
        if d <= 1.0 {
            return None; // behind the camera
        }
        let s = persp / d;
        Some((cx + x1 * s, cy + y2 * s))
    }
}

/// 3×3 homography mapping `from[i]` → `to[i]` (4 points).
pub fn homography(from: [(f32, f32); 4], to: [(f32, f32); 4]) -> Option<[f64; 9]> {
    let mut a = [[0f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = (from[i].0 as f64, from[i].1 as f64);
        let (u, v) = (to[i].0 as f64, to[i].1 as f64);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    // Gaussian elimination with partial pivoting.
    for c in 0..8 {
        let p = (c..8).max_by(|&i, &j| a[i][c].abs().partial_cmp(&a[j][c].abs()).unwrap())?;
        if a[p][c].abs() < 1e-12 {
            return None;
        }
        a.swap(c, p);
        for r in 0..8 {
            if r != c {
                let f = a[r][c] / a[c][c];
                let pivot = a[c];
                for (k, v) in a[r].iter_mut().enumerate().skip(c) {
                    *v -= f * pivot[k];
                }
            }
        }
    }
    let h: Vec<f64> = (0..8).map(|i| a[i][8] / a[i][i]).collect();
    Some([h[0], h[1], h[2], h[3], h[4], h[5], h[6], h[7], 1.0])
}

fn apply_h(h: &[f64; 9], x: f64, y: f64) -> Option<(f64, f64)> {
    let w = h[6] * x + h[7] * y + h[8];
    if w.abs() < 1e-9 {
        return None;
    }
    Some(((h[0] * x + h[1] * y + h[2]) / w, (h[3] * x + h[4] * y + h[5]) / w))
}

/// Draw `src` (area `rect` = (x, y, w, h) inside src) onto `dst` so that its corners
/// land on `quad` (order: top-left, top-right, bottom-right, bottom-left).
/// Bilinear sampling, src-over, rows processed in parallel.
pub fn warp_quad(dst: &mut Pixmap, src: &Pixmap, rect: (f32, f32, f32, f32), quad: [(f32, f32); 4]) {
    let (rx, ry, rw, rh) = rect;
    let corners = [(rx, ry), (rx + rw, ry), (rx + rw, ry + rh), (rx, ry + rh)];
    let Some(inv) = homography(quad, corners) else { return };
    let (dw, dh) = (dst.width() as i64, dst.height() as i64);
    let minx = quad.iter().map(|p| p.0).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
    let maxx = (quad.iter().map(|p| p.0).fold(f32::MIN, f32::max).ceil() as i64).min(dw);
    let miny = quad.iter().map(|p| p.1).fold(f32::MAX, f32::min).floor().max(0.0) as i64;
    let maxy = (quad.iter().map(|p| p.1).fold(f32::MIN, f32::max).ceil() as i64).min(dh);
    if minx >= maxx || miny >= maxy {
        return;
    }
    let (sw, sh) = (src.width() as i64, src.height() as i64);
    let sdata = src.data();
    let sample = |x: i64, y: i64| -> [f32; 4] {
        if x < 0 || y < 0 || x >= sw || y >= sh || (x as f32) < rx.floor() || (y as f32) < ry.floor() || (x as f32) >= (rx + rw).ceil() || (y as f32) >= (ry + rh).ceil() {
            return [0.0; 4];
        }
        let i = ((y * sw + x) * 4) as usize;
        [sdata[i] as f32, sdata[i + 1] as f32, sdata[i + 2] as f32, sdata[i + 3] as f32]
    };
    let row = (dw * 4) as usize;
    dst.data_mut()
        .par_chunks_mut(row)
        .enumerate()
        .skip(miny as usize)
        .take((maxy - miny) as usize)
        .for_each(|(y, line)| {
            for x in minx..maxx {
                let Some((u, v)) = apply_h(&inv, x as f64 + 0.5, y as f64 + 0.5) else { continue };
                let (u, v) = (u as f32 - 0.5, v as f32 - 0.5);
                if u < rx - 1.0 || v < ry - 1.0 || u > rx + rw || v > ry + rh {
                    continue;
                }
                let (x0, y0) = (u.floor() as i64, v.floor() as i64);
                let (fx, fy) = (u - x0 as f32, v - y0 as f32);
                let (a, b, c, d) = (sample(x0, y0), sample(x0 + 1, y0), sample(x0, y0 + 1), sample(x0 + 1, y0 + 1));
                let mut px = [0f32; 4];
                for k in 0..4 {
                    px[k] = (a[k] * (1.0 - fx) + b[k] * fx) * (1.0 - fy) + (c[k] * (1.0 - fx) + d[k] * fx) * fy;
                }
                if px[3] <= 0.0 {
                    continue;
                }
                let o = (x * 4) as usize;
                let inv_a = 1.0 - px[3] / 255.0;
                for k in 0..4 {
                    line[o + k] = (px[k] + line[o + k] as f32 * inv_a).round().min(255.0) as u8;
                }
            }
        });
}

#[cfg(test)]
mod persp_tests {
    use super::*;

    #[test]
    fn homography_maps_corners() {
        let from = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (0.0, 10.0)];
        let to = [(2.0, 1.0), (12.0, 3.0), (11.0, 14.0), (1.0, 9.0)];
        let h = homography(from, to).unwrap();
        for i in 0..4 {
            let (x, y) = apply_h(&h, from[i].0 as f64, from[i].1 as f64).unwrap();
            assert!((x as f32 - to[i].0).abs() < 1e-3 && (y as f32 - to[i].1).abs() < 1e-3);
        }
    }

    #[test]
    fn rotate_y_foreshortens_with_perspective() {
        let r = Rotate3d { rx: 0.0, ry: 60.0, cx: 0.0, cy: 0.0, perspective: 800.0, tz: 0.0 };
        // The right edge recedes (smaller), the left edge approaches (larger).
        let (_, ytr) = r.project(150.0, -100.0, 100.0, 100.0, 800.0).unwrap();
        let (_, ytl) = r.project(50.0, -100.0, 100.0, 100.0, 800.0).unwrap();
        assert!(ytr > ytl, "the right edge must be shorter: {ytr} vs {ytl}");
        let (x, _) = r.project(150.0, 100.0, 100.0, 100.0, 800.0).unwrap();
        assert!(x < 150.0 && x > 100.0);
        // 0° = identity.
        let id = Rotate3d { ry: 0.0, ..r };
        assert_eq!(id.project(37.0, 12.0, 100.0, 100.0, 800.0), Some((37.0, 12.0)));
    }
}
