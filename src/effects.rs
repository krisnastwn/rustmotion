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

/// Whether we should spawn inner Rayon parallel loops.
/// When rendering video frames in parallel (`pipe_frames`), each worker thread is already
/// busy with its own frame, so nested `par_chunks` only adds work-stealing & cache overhead.
#[inline]
fn allow_inner_parallel() -> bool {
    rayon::current_thread_index().is_none()
}

/// Fast exact `(a * b + 127) / 255` for `a, b in 0..=255`.
#[inline(always)]
pub(crate) fn div255(v: u32) -> u32 {
    ((v + 128) * 257) >> 16
}

/// Apply a colour matrix to a premultiplied pixmap.
pub fn apply_color_matrix(pm: &mut Pixmap, m: &ColorMatrix) {
    let apply_chunk = |chunk: &mut [u8]| {
        for p in chunk.chunks_exact_mut(4) {
            if p[3] == 0 {
                continue;
            }
            let a = p[3] as f32 / 255.0;
            let inv_a = 1.0 / (255.0 * a);
            let px = [(p[0] as f32 * inv_a).min(1.0), (p[1] as f32 * inv_a).min(1.0), (p[2] as f32 * inv_a).min(1.0), a];
            let [r, g, b, na] = m.apply(px);
            let scale = na * 255.0;
            p[0] = (r * scale).round() as u8;
            p[1] = (g * scale).round() as u8;
            p[2] = (b * scale).round() as u8;
            p[3] = scale.round() as u8;
        }
    };
    if allow_inner_parallel() {
        pm.data_mut().par_chunks_mut(4 * 256).for_each(apply_chunk);
    } else {
        apply_chunk(pm.data_mut());
    }
}

/// Fast box/area downscale of an RGBA pixmap by integer factor `d >= 2`.
pub(crate) fn downscale_box_rgba(src: &[u8], w: usize, h: usize, d: usize) -> Option<Pixmap> {
    let sw = w.div_ceil(d);
    let sh = h.div_ceil(d);
    let mut out = Pixmap::new(sw as u32, sh as u32)?;
    let dst = out.data_mut();
    let full_cnt = (d * d) as u32;
    let full_recip = (((1u64 << 24) + full_cnt as u64 - 1) / full_cnt as u64) as u32;
    let sstride = w * 4;
    for sy in 0..sh {
        let y0 = sy * d;
        let y1 = (y0 + d).min(h);
        let dy = y1 - y0;
        let drow = &mut dst[sy * sw * 4..(sy + 1) * sw * 4];
        let full_y = dy == d;
        for sx in 0..sw {
            let x0 = sx * d;
            let x1 = (x0 + d).min(w);
            let dx = x1 - x0;
            let (mut r, mut g, mut b, mut a) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = &src[y * sstride + x0 * 4..y * sstride + x1 * 4];
                for p in row.chunks_exact(4) {
                    r += p[0] as u32;
                    g += p[1] as u32;
                    b += p[2] as u32;
                    a += p[3] as u32;
                }
            }
            let o = sx * 4;
            if full_y && dx == d {
                drow[o] = ((r as u64 * full_recip as u64) >> 24) as u8;
                drow[o + 1] = ((g as u64 * full_recip as u64) >> 24) as u8;
                drow[o + 2] = ((b as u64 * full_recip as u64) >> 24) as u8;
                drow[o + 3] = ((a as u64 * full_recip as u64) >> 24) as u8;
            } else {
                let cnt = (dx * dy) as u32;
                let half = cnt >> 1;
                drow[o] = ((r + half) / cnt) as u8;
                drow[o + 1] = ((g + half) / cnt) as u8;
                drow[o + 2] = ((b + half) / cnt) as u8;
                drow[o + 3] = ((a + half) / cnt) as u8;
            }
        }
    }
    Some(out)
}

/// Fast box/area downscale of a 1-channel alpha buffer by integer factor `d >= 2`.
pub(crate) fn downscale_box_alpha(src: &[u8], w: usize, h: usize, d: usize) -> (Vec<u8>, usize, usize) {
    let sw = w.div_ceil(d);
    let sh = h.div_ceil(d);
    let mut dst = vec![0u8; sw * sh];
    let full_cnt = (d * d) as u32;
    let full_recip = (((1u64 << 24) + full_cnt as u64 - 1) / full_cnt as u64) as u32;
    for sy in 0..sh {
        let y0 = sy * d;
        let y1 = (y0 + d).min(h);
        let dy = y1 - y0;
        let full_y = dy == d;
        let drow = &mut dst[sy * sw..(sy + 1) * sw];
        for sx in 0..sw {
            let x0 = sx * d;
            let x1 = (x0 + d).min(w);
            let dx = x1 - x0;
            let mut sum = 0u32;
            for y in y0..y1 {
                for &v in &src[y * w + x0..y * w + x1] {
                    sum += v as u32;
                }
            }
            drow[sx] = if full_y && dx == d {
                ((sum as u64 * full_recip as u64) >> 24) as u8
            } else {
                let cnt = (dx * dy) as u32;
                ((sum + (cnt >> 1)) / cnt) as u8
            };
        }
    }
    (dst, sw, sh)
}

/// Downscale factor for a given blur sigma.
#[inline]
pub(crate) fn blur_downscale_factor(sigma: f32, w: u32, h: u32) -> u32 {
    let d = if sigma <= 6.0 { 1 } else { ((sigma / 3.0).floor() as u32).clamp(2, 8) };
    if d == 1 || w < 4 * d || h < 4 * d { 1 } else { d }
}

/// Blur `pm` and return the (possibly downscaled) blurred pixmap + `(scale_x, scale_y)` to map it back.
pub(crate) fn gaussian_blur_to_small(pm: &Pixmap, sigma: f32) -> Option<(Pixmap, f32, f32)> {
    let d = blur_downscale_factor(sigma, pm.width(), pm.height());
    if d <= 1 {
        return None;
    }
    let (w, h) = (pm.width() as usize, pm.height() as usize);
    let mut small = downscale_box_rgba(pm.data(), w, h, d as usize)?;
    blur_exact(&mut small, sigma / d as f32);
    let sx = w as f32 / small.width() as f32;
    let sy = h as f32 / small.height() as f32;
    Some((small, sx, sy))
}

/// In-place gaussian blur on a premultiplied pixmap.
///
/// Large sigmas are computed on a downscaled copy and scaled back up
/// (nearly the same visually, much faster).
pub fn gaussian_blur(pm: &mut Pixmap, sigma: f32) {
    if sigma < 0.3 {
        return;
    }
    let Some((small, sx, sy)) = gaussian_blur_to_small(pm, sigma) else {
        blur_exact(pm, sigma);
        return;
    };
    pm.fill(tiny_skia::Color::TRANSPARENT);
    if !blit_bilinear_scaled(pm, &small, Transform::from_scale(sx, sy), 1.0) {
        let up = PixmapPaint { quality: FilterQuality::Bilinear, ..Default::default() };
        pm.draw_pixmap(0, 0, small.as_ref(), &up, Transform::from_scale(sx, sy), None);
    }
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

/// 1-channel alpha gaussian blur, returning `(blurred_alpha, buf_w, buf_h, scale_x, scale_y)`.
/// When `sigma > 6.0`, returns the downscaled blurred alpha directly so the caller can
/// upscale-composite onto the destination in one pass without allocating a full-size buffer.
pub(crate) fn gaussian_blur_alpha_small(src: &[u8], w: usize, h: usize, sigma: f32) -> (Vec<u8>, usize, usize, f32, f32) {
    if sigma < 0.3 {
        return (src.to_vec(), w, h, 1.0, 1.0);
    }
    let d = blur_downscale_factor(sigma, w as u32, h as u32) as usize;
    if d > 1 {
        let (mut small, sw, sh) = downscale_box_alpha(src, w, h, d);
        blur_exact_alpha(&mut small, sw, sh, sigma / d as f32);
        return (small, sw, sh, w as f32 / sw as f32, h as f32 / sh as f32);
    }
    let mut buf = src.to_vec();
    blur_exact_alpha(&mut buf, w, h, sigma);
    (buf, w, h, 1.0, 1.0)
}

/// Full-resolution 1-channel alpha gaussian blur (3 horizontal passes, transpose, 3 vertical passes).
fn blur_exact_alpha(data: &mut [u8], w: usize, h: usize, sigma: f32) {
    if sigma < 0.3 || w == 0 || h == 0 {
        return;
    }
    let r = (((4.0 * sigma * sigma + 1.0).sqrt() / 2.0) - 0.5).round().max(1.0) as usize;
    let mut a = data.to_vec();
    let mut b = vec![0u8; a.len()];
    blur_rows_alpha(&mut a, &mut b, w, r);
    transpose_alpha(&a, &mut b, w, h);
    blur_rows_alpha(&mut b, &mut a, h, r);
    transpose_alpha(&b, data, h, w);
}

/// 3 box-blur passes per row (RGBA). The final result ends up in `buf`.
fn blur_rows(buf: &mut [u8], tmp: &mut [u8], w: usize, _h: usize, r: usize) {
    let row = w * 4;
    let parallel = allow_inner_parallel();
    for pass in 0..3 {
        let (src, dst): (&[u8], &mut [u8]) = if pass % 2 == 0 { (&*buf, &mut *tmp) } else { (&*tmp, &mut *buf) };
        if parallel {
            dst.par_chunks_mut(row).zip(src.par_chunks(row)).for_each(|(d, s)| blur_line_rgba(s, d, w, r));
        } else {
            dst.chunks_exact_mut(row).zip(src.chunks_exact(row)).for_each(|(d, s)| blur_line_rgba(s, d, w, r));
        }
    }
    // An odd number of passes → the result is in tmp; copy it back.
    buf.copy_from_slice(tmp);
}

/// 3 box-blur passes per row (1-channel alpha). The final result ends up in `buf`.
fn blur_rows_alpha(buf: &mut [u8], tmp: &mut [u8], w: usize, r: usize) {
    let parallel = allow_inner_parallel();
    for pass in 0..3 {
        let (src, dst): (&[u8], &mut [u8]) = if pass % 2 == 0 { (&*buf, &mut *tmp) } else { (&*tmp, &mut *buf) };
        if parallel {
            dst.par_chunks_mut(w).zip(src.par_chunks(w)).for_each(|(d, s)| blur_line_alpha(s, d, w, r));
        } else {
            dst.chunks_exact_mut(w).zip(src.chunks_exact(w)).for_each(|(d, s)| blur_line_alpha(s, d, w, r));
        }
    }
    buf.copy_from_slice(tmp);
}

/// Cache-friendly blocked transpose of an RGBA w×h image into h×w.
fn transpose(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    const B: usize = 16;
    if allow_inner_parallel() {
        dst.par_chunks_mut(h * 4).enumerate().for_each(|(x, out)| {
            for y in 0..h {
                let s = (y * w + x) * 4;
                out[y * 4..y * 4 + 4].copy_from_slice(&src[s..s + 4]);
            }
        });
    } else {
        let mut y0 = 0;
        while y0 < h {
            let y1 = (y0 + B).min(h);
            let mut x0 = 0;
            while x0 < w {
                let x1 = (x0 + B).min(w);
                for y in y0..y1 {
                    let srow = y * w;
                    for x in x0..x1 {
                        let s = (srow + x) * 4;
                        let d = (x * h + y) * 4;
                        dst[d..d + 4].copy_from_slice(&src[s..s + 4]);
                    }
                }
                x0 += B;
            }
            y0 += B;
        }
    }
}

/// Cache-friendly blocked transpose of a 1-channel w×h buffer into h×w.
fn transpose_alpha(src: &[u8], dst: &mut [u8], w: usize, h: usize) {
    const B: usize = 16;
    if allow_inner_parallel() {
        dst.par_chunks_mut(h).enumerate().for_each(|(x, out)| {
            for y in 0..h {
                out[y] = src[y * w + x];
            }
        });
    } else {
        let mut y0 = 0;
        while y0 < h {
            let y1 = (y0 + B).min(h);
            let mut x0 = 0;
            while x0 < w {
                let x1 = (x0 + B).min(w);
                for y in y0..y1 {
                    let srow = y * w;
                    for x in x0..x1 {
                        dst[x * h + y] = src[srow + x];
                    }
                }
                x0 += B;
            }
            y0 += B;
        }
    }
}

/// Fast box-blur of one contiguous RGBA row (`n` pixels, 4 bytes/pixel) using fixed-point reciprocal.
fn blur_line_rgba(src: &[u8], dst: &mut [u8], n: usize, r: usize) {
    if n == 0 {
        return;
    }
    let div = (2 * r + 1) as u64;
    let recip = ((1u64 << 24) + div - 1) / div;
    let mut s0 = 0u32;
    let mut s1 = 0u32;
    let mut s2 = 0u32;
    let mut s3 = 0u32;
    let init_end = r.min(n - 1);
    for i in 0..=init_end {
        let o = i * 4;
        s0 += src[o] as u32;
        s1 += src[o + 1] as u32;
        s2 += src[o + 2] as u32;
        s3 += src[o + 3] as u32;
    }
    if n > 2 * r + 1 {
        // Left edge: i in 0..r (only add right)
        for i in 0..r {
            let o = i * 4;
            dst[o] = ((s0 as u64 * recip) >> 24) as u8;
            dst[o + 1] = ((s1 as u64 * recip) >> 24) as u8;
            dst[o + 2] = ((s2 as u64 * recip) >> 24) as u8;
            dst[o + 3] = ((s3 as u64 * recip) >> 24) as u8;
            let a = (i + r + 1) * 4;
            s0 += src[a] as u32;
            s1 += src[a + 1] as u32;
            s2 += src[a + 2] as u32;
            s3 += src[a + 3] as u32;
        }
        // Interior: i in r .. n - r - 1 (branchless sliding window)
        let mid_end = n - r - 1;
        for i in r..mid_end {
            let o = i * 4;
            dst[o] = ((s0 as u64 * recip) >> 24) as u8;
            dst[o + 1] = ((s1 as u64 * recip) >> 24) as u8;
            dst[o + 2] = ((s2 as u64 * recip) >> 24) as u8;
            dst[o + 3] = ((s3 as u64 * recip) >> 24) as u8;
            let a = (i + r + 1) * 4;
            let d = (i - r) * 4;
            s0 = s0 + src[a] as u32 - src[d] as u32;
            s1 = s1 + src[a + 1] as u32 - src[d + 1] as u32;
            s2 = s2 + src[a + 2] as u32 - src[d + 2] as u32;
            s3 = s3 + src[a + 3] as u32 - src[d + 3] as u32;
        }
        // Right edge: i in mid_end..n (only subtract left)
        for i in mid_end..n {
            let o = i * 4;
            dst[o] = ((s0 as u64 * recip) >> 24) as u8;
            dst[o + 1] = ((s1 as u64 * recip) >> 24) as u8;
            dst[o + 2] = ((s2 as u64 * recip) >> 24) as u8;
            dst[o + 3] = ((s3 as u64 * recip) >> 24) as u8;
            let d = (i - r) * 4;
            s0 -= src[d] as u32;
            s1 -= src[d + 1] as u32;
            s2 -= src[d + 2] as u32;
            s3 -= src[d + 3] as u32;
        }
    } else {
        for i in 0..n {
            let o = i * 4;
            dst[o] = ((s0 as u64 * recip) >> 24) as u8;
            dst[o + 1] = ((s1 as u64 * recip) >> 24) as u8;
            dst[o + 2] = ((s2 as u64 * recip) >> 24) as u8;
            dst[o + 3] = ((s3 as u64 * recip) >> 24) as u8;
            if i + r + 1 < n {
                let a = (i + r + 1) * 4;
                s0 += src[a] as u32;
                s1 += src[a + 1] as u32;
                s2 += src[a + 2] as u32;
                s3 += src[a + 3] as u32;
            }
            if i >= r {
                let d = (i - r) * 4;
                s0 -= src[d] as u32;
                s1 -= src[d + 1] as u32;
                s2 -= src[d + 2] as u32;
                s3 -= src[d + 3] as u32;
            }
        }
    }
}

/// Fast box-blur of one contiguous 1-channel alpha row (`n` pixels).
fn blur_line_alpha(src: &[u8], dst: &mut [u8], n: usize, r: usize) {
    if n == 0 {
        return;
    }
    let div = (2 * r + 1) as u64;
    let recip = ((1u64 << 24) + div - 1) / div;
    let mut sum = 0u32;
    let init_end = r.min(n - 1);
    for &v in &src[..=init_end] {
        sum += v as u32;
    }
    if n > 2 * r + 1 {
        for i in 0..r {
            dst[i] = ((sum as u64 * recip) >> 24) as u8;
            sum += src[i + r + 1] as u32;
        }
        let mid_end = n - r - 1;
        for i in r..mid_end {
            dst[i] = ((sum as u64 * recip) >> 24) as u8;
            sum = sum + src[i + r + 1] as u32 - src[i - r] as u32;
        }
        for i in mid_end..n {
            dst[i] = ((sum as u64 * recip) >> 24) as u8;
            sum -= src[i - r] as u32;
        }
    } else {
        for i in 0..n {
            dst[i] = ((sum as u64 * recip) >> 24) as u8;
            if i + r + 1 < n {
                sum += src[i + r + 1] as u32;
            }
            if i >= r {
                sum -= src[i - r] as u32;
            }
        }
    }
}

/// Fast integer bilinear blitter for axis-aligned scale + translate transforms.
/// Returns `false` if `ts` has rotation/skew/negative scale (caller falls back to tiny-skia).
pub(crate) fn blit_bilinear_scaled(dst: &mut Pixmap, src: &Pixmap, ts: Transform, opacity: f32) -> bool {
    if ts.kx != 0.0 || ts.ky != 0.0 || ts.sx <= 0.0 || ts.sy <= 0.0 {
        return false;
    }
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    let (sw, sh) = (src.width() as i32, src.height() as i32);
    if dw == 0 || dh == 0 || sw == 0 || sh == 0 || opacity <= 0.0 {
        return true;
    }
    let x0 = (ts.tx.floor() as i32).max(0);
    let y0 = (ts.ty.floor() as i32).max(0);
    let x1 = ((ts.tx + sw as f32 * ts.sx).ceil() as i32).min(dw);
    let y1 = ((ts.ty + sh as f32 * ts.sy).ceil() as i32).min(dh);
    if x0 >= x1 || y0 >= y1 {
        return true;
    }

    let inv_sx = 1.0 / ts.sx;
    let inv_sy = 1.0 / ts.sy;
    let span_w = (x1 - x0) as usize;
    let mut x_lut: Vec<(usize, usize, u32)> = Vec::with_capacity(span_w);
    let max_sx = sw - 1;
    let max_sy = sh - 1;
    for dx in x0..x1 {
        let fx = (dx as f32 + 0.5 - ts.tx) * inv_sx - 0.5;
        let ix = fx.floor() as i32;
        let wx = ((fx - ix as f32) * 256.0 + 0.5) as i32;
        let (ix0, ix1, w) = if ix < 0 {
            (0usize, 0usize, 0u32)
        } else if ix >= max_sx {
            (max_sx as usize, max_sx as usize, 0u32)
        } else {
            (ix as usize, (ix + 1) as usize, wx.clamp(0, 256) as u32)
        };
        x_lut.push((ix0 * 4, ix1 * 4, w));
    }

    let sdata = src.data();
    let sstride = (sw as usize) * 4;
    let dstride = (dw as usize) * 4;
    let ddata = dst.data_mut();
    let full_opacity = opacity >= 0.999;
    let op_u = (opacity.clamp(0.0, 1.0) * 256.0 + 0.5) as u32;

    for dy in y0..y1 {
        let fy = (dy as f32 + 0.5 - ts.ty) * inv_sy - 0.5;
        let iy = fy.floor() as i32;
        let wy_raw = ((fy - iy as f32) * 256.0 + 0.5) as i32;
        let (iy0, iy1, wy) = if iy < 0 {
            (0usize, 0usize, 0u32)
        } else if iy >= max_sy {
            (max_sy as usize, max_sy as usize, 0u32)
        } else {
            (iy as usize, (iy + 1) as usize, wy_raw.clamp(0, 256) as u32)
        };
        let iwy = 256 - wy;
        let row0 = &sdata[iy0 * sstride..iy0 * sstride + sstride];
        let row1 = &sdata[iy1 * sstride..iy1 * sstride + sstride];
        let drow = &mut ddata[(dy as usize) * dstride + (x0 as usize) * 4..(dy as usize) * dstride + (x1 as usize) * 4];

        if full_opacity {
            for (dpx, &(o0, o1, wx)) in drow.chunks_exact_mut(4).zip(&x_lut) {
                let iwx = 256 - wx;
                let a0 = row0[o0 + 3] as u32 * iwx + row0[o1 + 3] as u32 * wx;
                let a1 = row1[o0 + 3] as u32 * iwx + row1[o1 + 3] as u32 * wx;
                let a = (a0 * iwy + a1 * wy + 32768) >> 16;
                if a == 0 {
                    continue;
                }
                let r0 = row0[o0] as u32 * iwx + row0[o1] as u32 * wx;
                let r1 = row1[o0] as u32 * iwx + row1[o1] as u32 * wx;
                let r = (r0 * iwy + r1 * wy + 32768) >> 16;

                let g0 = row0[o0 + 1] as u32 * iwx + row0[o1 + 1] as u32 * wx;
                let g1 = row1[o0 + 1] as u32 * iwx + row1[o1 + 1] as u32 * wx;
                let g = (g0 * iwy + g1 * wy + 32768) >> 16;

                let b0 = row0[o0 + 2] as u32 * iwx + row0[o1 + 2] as u32 * wx;
                let b1 = row1[o0 + 2] as u32 * iwx + row1[o1 + 2] as u32 * wx;
                let b = (b0 * iwy + b1 * wy + 32768) >> 16;

                if a >= 255 {
                    dpx[0] = r as u8;
                    dpx[1] = g as u8;
                    dpx[2] = b as u8;
                    dpx[3] = 255;
                } else {
                    let inv_a = 255 - a;
                    dpx[0] = (r + div255(dpx[0] as u32 * inv_a)).min(255) as u8;
                    dpx[1] = (g + div255(dpx[1] as u32 * inv_a)).min(255) as u8;
                    dpx[2] = (b + div255(dpx[2] as u32 * inv_a)).min(255) as u8;
                    dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
                }
            }
        } else {
            for (dpx, &(o0, o1, wx)) in drow.chunks_exact_mut(4).zip(&x_lut) {
                let iwx = 256 - wx;
                let a0 = row0[o0 + 3] as u32 * iwx + row0[o1 + 3] as u32 * wx;
                let a1 = row1[o0 + 3] as u32 * iwx + row1[o1 + 3] as u32 * wx;
                let a = (((a0 * iwy + a1 * wy + 32768) >> 16) * op_u + 128) >> 8;
                if a == 0 {
                    continue;
                }
                let r0 = row0[o0] as u32 * iwx + row0[o1] as u32 * wx;
                let r1 = row1[o0] as u32 * iwx + row1[o1] as u32 * wx;
                let r = (((r0 * iwy + r1 * wy + 32768) >> 16) * op_u + 128) >> 8;

                let g0 = row0[o0 + 1] as u32 * iwx + row0[o1 + 1] as u32 * wx;
                let g1 = row1[o0 + 1] as u32 * iwx + row1[o1 + 1] as u32 * wx;
                let g = (((g0 * iwy + g1 * wy + 32768) >> 16) * op_u + 128) >> 8;

                let b0 = row0[o0 + 2] as u32 * iwx + row0[o1 + 2] as u32 * wx;
                let b1 = row1[o0 + 2] as u32 * iwx + row1[o1 + 2] as u32 * wx;
                let b = (((b0 * iwy + b1 * wy + 32768) >> 16) * op_u + 128) >> 8;

                let inv_a = 255 - a;
                dpx[0] = (r + div255(dpx[0] as u32 * inv_a)).min(255) as u8;
                dpx[1] = (g + div255(dpx[1] as u32 * inv_a)).min(255) as u8;
                dpx[2] = (b + div255(dpx[2] as u32 * inv_a)).min(255) as u8;
                dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
            }
        }
    }
    true
}

/// Composite a 1-channel blurred alpha mask tinted with `color` directly onto `dst`
/// with axis-aligned scale + translate (`ts`). Used by `Effect::Shadow` to avoid
/// allocating intermediate RGBA shadow pixmaps.
pub(crate) fn blit_alpha_tinted_scaled(dst: &mut Pixmap, alpha: &[u8], aw: usize, ah: usize, ts: Transform, color: Color) {
    let (dw, dh) = (dst.width() as i32, dst.height() as i32);
    if dw == 0 || dh == 0 || aw == 0 || ah == 0 || color.a == 0 {
        return;
    }
    let x0 = (ts.tx.floor() as i32).max(0);
    let y0 = (ts.ty.floor() as i32).max(0);
    let x1 = ((ts.tx + aw as f32 * ts.sx).ceil() as i32).min(dw);
    let y1 = ((ts.ty + ah as f32 * ts.sy).ceil() as i32).min(dh);
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let inv_sx = 1.0 / ts.sx;
    let inv_sy = 1.0 / ts.sy;
    let max_sx = aw as i32 - 1;
    let max_sy = ah as i32 - 1;
    let mut x_lut: Vec<(usize, usize, u32)> = Vec::with_capacity((x1 - x0) as usize);
    for dx in x0..x1 {
        let fx = (dx as f32 + 0.5 - ts.tx) * inv_sx - 0.5;
        let ix = fx.floor() as i32;
        let wx = ((fx - ix as f32) * 256.0 + 0.5) as i32;
        let (ix0, ix1, w) = if ix < 0 {
            (0usize, 0usize, 0u32)
        } else if ix >= max_sx {
            (max_sx as usize, max_sx as usize, 0u32)
        } else {
            (ix as usize, (ix + 1) as usize, wx.clamp(0, 256) as u32)
        };
        x_lut.push((ix0, ix1, w));
    }

    let dstride = (dw as usize) * 4;
    let ddata = dst.data_mut();
    let (cr, cg, cb, ca) = (color.r as u32, color.g as u32, color.b as u32, color.a as u32);
    let is_black = cr == 0 && cg == 0 && cb == 0;

    for dy in y0..y1 {
        let fy = (dy as f32 + 0.5 - ts.ty) * inv_sy - 0.5;
        let iy = fy.floor() as i32;
        let wy_raw = ((fy - iy as f32) * 256.0 + 0.5) as i32;
        let (iy0, iy1, wy) = if iy < 0 {
            (0usize, 0usize, 0u32)
        } else if iy >= max_sy {
            (max_sy as usize, max_sy as usize, 0u32)
        } else {
            (iy as usize, (iy + 1) as usize, wy_raw.clamp(0, 256) as u32)
        };
        let iwy = 256 - wy;
        let row0 = &alpha[iy0 * aw..iy0 * aw + aw];
        let row1 = &alpha[iy1 * aw..iy1 * aw + aw];
        let drow = &mut ddata[(dy as usize) * dstride + (x0 as usize) * 4..(dy as usize) * dstride + (x1 as usize) * 4];

        if is_black {
            for (dpx, &(i0, i1, wx)) in drow.chunks_exact_mut(4).zip(&x_lut) {
                let iwx = 256 - wx;
                let m0 = row0[i0] as u32 * iwx + row0[i1] as u32 * wx;
                let m1 = row1[i0] as u32 * iwx + row1[i1] as u32 * wx;
                let m = (m0 * iwy + m1 * wy + 32768) >> 16;
                if m == 0 {
                    continue;
                }
                let a = div255(m * ca);
                let inv_a = 255 - a;
                dpx[0] = div255(dpx[0] as u32 * inv_a) as u8;
                dpx[1] = div255(dpx[1] as u32 * inv_a) as u8;
                dpx[2] = div255(dpx[2] as u32 * inv_a) as u8;
                dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
            }
        } else {
            for (dpx, &(i0, i1, wx)) in drow.chunks_exact_mut(4).zip(&x_lut) {
                let iwx = 256 - wx;
                let m0 = row0[i0] as u32 * iwx + row0[i1] as u32 * wx;
                let m1 = row1[i0] as u32 * iwx + row1[i1] as u32 * wx;
                let m = (m0 * iwy + m1 * wy + 32768) >> 16;
                if m == 0 {
                    continue;
                }
                let a = div255(m * ca);
                let inv_a = 255 - a;
                let sr = div255(cr * a);
                let sg = div255(cg * a);
                let sb = div255(cb * a);
                dpx[0] = (sr + div255(dpx[0] as u32 * inv_a)).min(255) as u8;
                dpx[1] = (sg + div255(dpx[1] as u32 * inv_a)).min(255) as u8;
                dpx[2] = (sb + div255(dpx[2] as u32 * inv_a)).min(255) as u8;
                dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
            }
        }
    }
}

/// Replace the colour of every pixel with `color`, keeping alpha (for shadows).
pub fn tint(pm: &mut Pixmap, color: Color) {
    let ca = color.a as u32;
    for p in pm.data_mut().chunks_exact_mut(4) {
        let a = div255(p[3] as u32 * ca);
        p[0] = div255(color.r as u32 * a) as u8;
        p[1] = div255(color.g as u32 * a) as u8;
        p[2] = div255(color.b as u32 * a) as u8;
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
    let warp_row = |(y, line): (usize, &mut [u8])| {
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
    };
    if allow_inner_parallel() {
        dst.data_mut()
            .par_chunks_mut(row)
            .enumerate()
            .skip(miny as usize)
            .take((maxy - miny) as usize)
            .for_each(warp_row);
    } else {
        dst.data_mut()
            .chunks_exact_mut(row)
            .enumerate()
            .skip(miny as usize)
            .take((maxy - miny) as usize)
            .for_each(warp_row);
    }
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
