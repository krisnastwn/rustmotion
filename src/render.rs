//! Rasterising the node tree into a `Pixmap` with tiny-skia.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, PathBuilder, Pixmap, PixmapPaint,
    Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, Transform,
};

#[derive(Clone, PartialEq, Eq, Hash)]
struct NodeCacheKey {
    key: Arc<str>,
    w: u32,
    h: u32,
    l: i32,
    t: i32,
    ts: [u32; 6],
    opacity: u32,
}

fn node_layer_cache() -> &'static Mutex<HashMap<NodeCacheKey, Arc<Pixmap>>> {
    static CACHE: OnceLock<Mutex<HashMap<NodeCacheKey, Arc<Pixmap>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

use crate::effects::{
    apply_color_matrix, blit_alpha_tinted_scaled, blit_bilinear_scaled, blur_exact, div255,
    gaussian_blur_alpha_small, gaussian_blur_to_small, warp_quad, Effect, Rotate3d,
};
use crate::node::{Color, Node, Paint, Shape};
use crate::Ctx;

fn sk_color(c: Color, opacity: f32) -> tiny_skia::Color {
    tiny_skia::Color::from_rgba8(c.r, c.g, c.b, (c.a as f32 * opacity).round().clamp(0.0, 255.0) as u8)
}

fn stops(s: &[(f32, Color)], opacity: f32) -> Vec<GradientStop> {
    s.iter().map(|(p, c)| GradientStop::new(*p, sk_color(*c, opacity))).collect()
}

fn sk_paint(p: &Paint, opacity: f32) -> Option<tiny_skia::Paint<'static>> {
    let shader = match p {
        Paint::Solid(c) => Shader::SolidColor(sk_color(*c, opacity)),
        Paint::Linear { start, end, stops: s } => LinearGradient::new(
            Point::from_xy(start.0, start.1),
            Point::from_xy(end.0, end.1),
            stops(s, opacity),
            SpreadMode::Pad,
            Transform::identity(),
        )?,
        Paint::Radial { center, radius, stops: s } => {
            let c = Point::from_xy(center.0, center.1);
            RadialGradient::new(c, c, *radius, stops(s, opacity), SpreadMode::Pad, Transform::identity())?
        }
    };
    Some(tiny_skia::Paint { shader, anti_alias: true, ..Default::default() })
}

fn rounded_rect(x: f32, y: f32, w: f32, h: f32, r: f32) -> Option<tiny_skia::Path> {
    let r = r.min(w / 2.0).min(h / 2.0).max(0.0);
    if r == 0.0 {
        return Some(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?));
    }
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(x + w, y + h - r + k, x + w - r + k, y + h, x + w - r, y + h);
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

fn arc_path(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32) -> Option<tiny_skia::Path> {
    if sweep_deg.abs() < 1e-3 || r <= 0.0 {
        return None;
    }
    let segs = (sweep_deg.abs() / 90.0).ceil().max(1.0) as usize;
    let step = sweep_deg.to_radians() / segs as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let mut a = start_deg.to_radians();
    let mut pb = PathBuilder::new();
    pb.move_to(cx + r * a.cos(), cy + r * a.sin());
    for _ in 0..segs {
        let b = a + step;
        let (ca, sa, cb, sb) = (a.cos(), a.sin(), b.cos(), b.sin());
        pb.cubic_to(
            cx + r * (ca - k * sa),
            cy + r * (sa + k * ca),
            cx + r * (cb + k * sb),
            cy + r * (sb - k * cb),
            cx + r * cb,
            cy + r * sb,
        );
        a = b;
    }
    pb.finish()
}

pub(crate) fn shape_path(s: &Shape) -> Option<tiny_skia::Path> {
    match s {
        Shape::Rect { x, y, w, h, radius } => rounded_rect(*x, *y, *w, *h, *radius),
        Shape::Circle { cx, cy, r } => PathBuilder::from_circle(*cx, *cy, *r),
        Shape::Line { x1, y1, x2, y2 } => {
            let mut pb = PathBuilder::new();
            pb.move_to(*x1, *y1);
            pb.line_to(*x2, *y2);
            pb.finish()
        }
        Shape::Polygon(pts) => {
            let mut pb = PathBuilder::new();
            let mut it = pts.iter();
            let (x, y) = it.next()?;
            pb.move_to(*x, *y);
            for (x, y) in it {
                pb.line_to(*x, *y);
            }
            pb.close();
            pb.finish()
        }
        Shape::Arc { cx, cy, r, start_deg, sweep_deg } => arc_path(*cx, *cy, *r, *start_deg, *sweep_deg),
        Shape::Path(p) => Some(p.clone()),
    }
}

/// Draw `node` onto `pm`.
pub fn draw(node: &Node, pm: &mut Pixmap, ts: Transform, opacity: f32, ctx: &Ctx) {
    if opacity <= 0.0 {
        return;
    }
    match node {
        Node::Empty => {}
        Node::Group { children, transform, opacity: o } => {
            let ts = ts.pre_concat(*transform);
            let total = opacity * o;
            // Correct group opacity: overlapping elements are first merged in a layer,
            // and only then is the layer made transparent. For a single element, just multiply the alpha.
            if total < 1.0 && leaf_count(children, 2) > 1 {
                let b = children.iter().filter_map(|c| bounds(c, ts, ctx)).reduce(union);
                if let Some(b) = b {
                    with_layer(pm, b, 0.0, total, |layer, off| {
                        for c in children {
                            draw(c, layer, off.pre_concat(ts), 1.0, ctx);
                        }
                    });
                }
                return;
            }
            for c in children {
                draw(c, pm, ts, total, ctx);
            }
        }
        Node::Shape { shape, fill, stroke } => {
            // Fast path: axis-aligned unrounded rectangle filled with a radial gradient (e.g. vignette).
            if stroke.is_none() {
                if let (Shape::Rect { x, y, w, h, radius }, Some(Paint::Radial { center, radius: grad_r, stops })) = (shape, fill) {
                    if *radius <= 0.0 && fill_radial_rect(pm, *x, *y, *w, *h, *center, *grad_r, stops, ts, opacity) {
                        return;
                    }
                }
            }
            let Some(path) = shape_path(shape) else { return };
            if let Some(p) = fill.as_ref().and_then(|f| sk_paint(f, opacity)) {
                pm.fill_path(&path, &p, FillRule::Winding, ts, None);
            }
            if let Some((paint, width)) = stroke {
                if let Some(p) = sk_paint(paint, opacity) {
                    let st = Stroke { width: *width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(&path, &p, &st, ts, None);
                }
            }
        }
        Node::RichText(r) => {
            for n in rich_layout(r) {
                draw(&n, pm, ts, opacity, ctx);
            }
        }
        Node::Text(t) => {
            let layout = t.font.layout_text_cached(&visible_text(t), t.size, t.align, t.line_height, t.letter_spacing, t.max_width);
            let tts = ts.pre_translate(t.x, t.y);
            if let (Some(path), Some((paint, width))) = (&layout.path, &t.stroke) {
                if let Some(p) = sk_paint(paint, opacity) {
                    let st = Stroke { width: *width, line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default() };
                    pm.stroke_path(path, &p, &st, tts, None);
                }
            }
            if let Some(path) = &layout.path {
                if let Some(p) = sk_paint(&t.paint, opacity) {
                    pm.fill_path(path, &p, FillRule::Winding, tts, None);
                }
            }
            for (path, c) in &layout.layers {
                if let Some(p) = sk_paint(&Paint::Solid(*c), opacity) {
                    pm.fill_path(path, &p, FillRule::Winding, tts, None);
                }
            }
            for img in &layout.images {
                let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
                let (sx, sy) = (img.w / img.pixmap.width() as f32, img.h / img.pixmap.height() as f32);
                pm.draw_pixmap(0, 0, img.pixmap.as_ref().as_ref(), &paint, tts.pre_translate(img.x, img.y).pre_scale(sx, sy), None);
            }
        }
        Node::Image { pixmap, x, y, w, h } => {
            let sx = w / pixmap.width() as f32;
            let sy = h / pixmap.height() as f32;
            let combined = ts.pre_translate(*x, *y).pre_scale(sx, sy);
            #[cfg(feature = "gpu")]
            if crate::gpu::blit_image_gpu(pm, pixmap, combined, opacity) {
                return;
            }
            if !blit_bilinear_scaled(pm, pixmap, combined, opacity) {
                let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                pm.draw_pixmap(0, 0, pixmap.as_ref().as_ref(), &paint, combined, None);
            }
        }
        Node::Svg { svg, x, y, w, h } => {
            let (sw, sh) = svg.size();
            let t = ts.pre_translate(*x, *y).pre_scale(w / sw.max(1e-3), h / sh.max(1e-3));
            if opacity >= 1.0 {
                resvg::render(&svg.tree, t, &mut pm.as_mut());
            } else if let Some(b) = rect_bounds(*x, *y, *w, *h, ts) {
                with_layer(pm, b, 0.0, opacity, |layer, off| resvg::render(&svg.tree, off.pre_concat(t), &mut layer.as_mut()));
            }
        }
        Node::Video(v) => {
            let fps = ctx.fps;
            let mut idx = v.start_from + (ctx.frame as f32 * v.playback_rate).floor() as i64;
            if v.looped {
                let total = v.video.duration_in_frames(fps);
                if total > 0 {
                    idx = idx.rem_euclid(total);
                }
            }
            if let Some(pixmap) = v.video.frame(idx, fps) {
                let sx = v.w / pixmap.width() as f32;
                let sy = v.h / pixmap.height() as f32;
                let combined = ts.pre_translate(v.x, v.y).pre_scale(sx, sy);
                if !blit_bilinear_scaled(pm, &pixmap, combined, opacity) {
                    let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                    pm.draw_pixmap(0, 0, pixmap.as_ref().as_ref(), &paint, combined, None);
                }
            }
        }
        Node::Effect { child, effect } => {
            let Some(b) = bounds(child, ts, ctx) else { return };
            // The effect scale follows the transform (so blur grows when scaled).
            let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt();
            match *effect {
                Effect::Blur(sigma) => {
                    let sigma = sigma * k;
                    let margin = (sigma * 3.0).ceil();
                    let area = outset(b, margin);
                    let l = area.left().floor().max(-margin);
                    let t = area.top().floor().max(-margin);
                    let r = area.right().ceil().min(pm.width() as f32 + margin);
                    let bt = area.bottom().ceil().min(pm.height() as f32 + margin);
                    if r <= l || bt <= t || r <= 0.0 || bt <= 0.0 || l >= pm.width() as f32 || t >= pm.height() as f32 {
                        return;
                    }
                    let Some(mut layer) = Pixmap::new((r - l) as u32, (bt - t) as u32) else { return };
                    draw(child, &mut layer, Transform::from_translate(-l, -t).pre_concat(ts), opacity, ctx);
                    if let Some((small, sx, sy)) = gaussian_blur_to_small(&layer, sigma) {
                        // Composite the downscaled blurred buffer directly onto `pm` in one pass.
                        blit_bilinear_scaled(pm, &small, Transform::from_row(sx, 0.0, 0.0, sy, l, t), 1.0);
                    } else {
                        blur_exact(&mut layer, sigma);
                        pm.draw_pixmap(l as i32, t as i32, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    }
                }
                Effect::Shadow { color, blur, dx, dy } => {
                    let sigma = blur * k;
                    let margin = (sigma * 3.0).ceil();
                    let (ox, oy) = (ts.sx * dx + ts.kx * dy, ts.ky * dx + ts.sy * dy);
                    // Tight content bounds (clipped to canvas expanded by blur + shadow offset).
                    let min_l = -margin - ox.max(0.0);
                    let min_t = -margin - oy.max(0.0);
                    let max_r = pm.width() as f32 + margin + (-ox).max(0.0);
                    let max_b = pm.height() as f32 + margin + (-oy).max(0.0);
                    let cl = b.left().floor().max(min_l);
                    let ct = b.top().floor().max(min_t);
                    let cr = b.right().ceil().min(max_r);
                    let cb = b.bottom().ceil().min(max_b);
                    if cr <= cl || cb <= ct {
                        return;
                    }
                    let (cw, ch) = ((cr - cl) as usize, (cb - ct) as usize);
                    let Some(mut content) = Pixmap::new(cw as u32, ch as u32) else { return };
                    draw(child, &mut content, Transform::from_translate(-cl, -ct).pre_concat(ts), opacity, ctx);
                    // Extract 1-channel alpha with zero-padded margin for blur spread.
                    let m = margin as usize;
                    let (aw, ah) = (cw + 2 * m, ch + 2 * m);
                    let mut alpha = vec![0u8; aw * ah];
                    let cdata = content.data();
                    for y in 0..ch {
                        let srow = &cdata[y * cw * 4..(y + 1) * cw * 4];
                        let drow = &mut alpha[(y + m) * aw + m..(y + m) * aw + m + cw];
                        for (dst_a, px) in drow.iter_mut().zip(srow.chunks_exact(4)) {
                            *dst_a = px[3];
                        }
                    }
                    let (sh_alpha, sw, sh, sx, sy) = gaussian_blur_alpha_small(&alpha, aw, ah, sigma);
                    blit_alpha_tinted_scaled(
                        pm,
                        &sh_alpha,
                        sw,
                        sh,
                        Transform::from_row(sx, 0.0, 0.0, sy, cl - m as f32 + ox, ct - m as f32 + oy),
                        color,
                    );
                    pm.draw_pixmap(cl as i32, ct as i32, content.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                }
                Effect::ColorMatrix(m) => {
                    with_layer(pm, b, 0.0, 1.0, |layer, off| {
                        draw(child, layer, off.pre_concat(ts), opacity, ctx);
                        apply_color_matrix(layer, &m);
                    });
                }
                Effect::Blend(mode) => {
                    with_layer_blend(pm, b, 0.0, 1.0, mode, |layer, off| {
                        draw(child, layer, off.pre_concat(ts), opacity, ctx);
                    });
                }
                Effect::Rotate3d(r) => {
                    // Render flat into a layer, then "paste" it onto the projected 3D quad.
                    let (l, t) = (b.left().floor(), b.top().floor());
                    let (w, h) = ((b.right().ceil() - l).max(1.0), (b.bottom().ceil() - t).max(1.0));
                    let Some(layer_rect) = Rect::from_xywh(l, t, w, h) else { return };
                    let Some(quad) = project_rect(&r, layer_rect, ts) else { return };
                    let Some(mut layer) = Pixmap::new(w as u32, h as u32) else { return };
                    draw(child, &mut layer, Transform::from_translate(-l, -t).pre_concat(ts), opacity, ctx);
                    warp_quad(pm, &layer, (0.0, 0.0, w, h), quad);
                }
            }
        }
        Node::Mask { child, mask, invert } => {
            let Some(cb) = bounds(child, ts, ctx) else { return };
            let area = if *invert {
                cb
            } else {
                match bounds(mask, ts, ctx).and_then(|mb| intersect(cb, mb)) {
                    Some(a) => a,
                    None => return,
                }
            };
            with_layer(pm, area, 0.0, 1.0, |layer, off| {
                draw(child, layer, off.pre_concat(ts), opacity, ctx);
                let Some(mut mpm) = Pixmap::new(layer.width(), layer.height()) else { return };
                draw(mask, &mut mpm, off.pre_concat(ts), 1.0, ctx);
                let mut m = tiny_skia::Mask::from_pixmap(mpm.as_ref(), tiny_skia::MaskType::Alpha);
                if *invert {
                    m.data_mut().iter_mut().for_each(|v| *v = 255 - *v);
                }
                layer.apply_mask(&m);
            });
        }
        Node::Time { component, remap } => {
            if let Some(c) = remap(ctx) {
                draw(&component(&c), pm, ts, opacity, &c);
            }
        }
        Node::Sequence { from, duration, component, .. } => {
            let Some(child) = sequence_ctx(ctx, *from, *duration) else { return };
            let n = component(&child);
            draw(&n, pm, ts, opacity, &child);
        }
        Node::MotionBlur { component, samples, shutter } => {
            let n = (*samples).max(1);
            if n == 1 || *shutter <= 0.0 {
                draw(&component(ctx), pm, ts, opacity, ctx);
                return;
            }
            let Some(mut layer) = Pixmap::new(pm.width(), pm.height()) else { return };
            let mut acc = vec![0u32; layer.data().len()];
            for i in 0..n {
                let c = ctx.shifted(-shutter * i as f32 / n as f32);
                layer.fill(tiny_skia::Color::TRANSPARENT);
                draw(&component(&c), &mut layer, ts, 1.0, &c);
                for (a, v) in acc.iter_mut().zip(layer.data()) {
                    *a += *v as u32;
                }
            }
            for (v, a) in layer.data_mut().iter_mut().zip(&acc) {
                *v = ((*a + n / 2) / n) as u8;
            }
            let paint = PixmapPaint { opacity, ..Default::default() };
            pm.draw_pixmap(0, 0, layer.as_ref(), &paint, Transform::identity(), None);
        }
        Node::Cached { key, child } => {
            let Some(b) = bounds(child, ts, ctx) else { return };
            let l = b.left().floor().max(0.0);
            let t = b.top().floor().max(0.0);
            let r = b.right().ceil().min(pm.width() as f32);
            let bt = b.bottom().ceil().min(pm.height() as f32);
            if r <= l || bt <= t {
                return;
            }
            let (w, h) = ((r - l) as u32, (bt - t) as u32);
            let ckey = NodeCacheKey {
                key: key.clone(),
                w,
                h,
                l: l as i32,
                t: t as i32,
                ts: [ts.sx.to_bits(), ts.kx.to_bits(), ts.ky.to_bits(), ts.sy.to_bits(), ts.tx.to_bits(), ts.ty.to_bits()],
                opacity: opacity.to_bits(),
            };
            if let Ok(c) = node_layer_cache().lock() {
                if let Some(hit) = c.get(&ckey) {
                    pm.draw_pixmap(l as i32, t as i32, hit.as_ref().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
                    return;
                }
            }
            let Some(mut layer) = Pixmap::new(w, h) else { return };
            draw(child, &mut layer, Transform::from_translate(-l, -t).pre_concat(ts), opacity, ctx);
            let arc = Arc::new(layer);
            if let Ok(mut c) = node_layer_cache().lock() {
                if c.len() >= 128 {
                    c.clear();
                }
                c.insert(ckey, arc.clone());
            }
            pm.draw_pixmap(l as i32, t as i32, arc.as_ref().as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
    }
}

/// Fast LUT-based radial gradient fill for axis-aligned unrounded rectangles (e.g. vignettes).
/// Returns `false` if `ts` has rotation/skew or invalid parameters (caller falls back to tiny-skia).
fn fill_radial_rect(
    pm: &mut Pixmap,
    rx: f32,
    ry: f32,
    rw: f32,
    rh: f32,
    center: (f32, f32),
    radius: f32,
    stops: &[(f32, Color)],
    ts: Transform,
    opacity: f32,
) -> bool {
    if ts.kx != 0.0 || ts.ky != 0.0 || ts.sx <= 0.0 || ts.sy <= 0.0 || radius <= 0.0 || stops.is_empty() {
        return false;
    }
    let (dw, dh) = (pm.width() as i32, pm.height() as i32);
    let x0 = ((rx * ts.sx + ts.tx).floor() as i32).max(0);
    let y0 = ((ry * ts.sy + ts.ty).floor() as i32).max(0);
    let x1 = (((rx + rw) * ts.sx + ts.tx).ceil() as i32).min(dw);
    let y1 = (((ry + rh) * ts.sy + ts.ty).ceil() as i32).min(dh);
    if x0 >= x1 || y0 >= y1 || opacity <= 0.0 {
        return true;
    }

    // Build 1024-entry premultiplied RGBA LUT for t in [0.0, 1.0].
    const N: usize = 1024;
    let mut lut = [[0u8; 4]; N];
    let mut all_black = true;
    for (i, entry) in lut.iter_mut().enumerate() {
        let t = i as f32 / (N - 1) as f32;
        let c = if t <= stops[0].0 || stops.len() == 1 {
            stops[0].1
        } else if t >= stops[stops.len() - 1].0 {
            stops[stops.len() - 1].1
        } else {
            let mut col = stops[stops.len() - 1].1;
            for w in stops.windows(2) {
                if t <= w[1].0 {
                    let span = (w[1].0 - w[0].0).max(1e-6);
                    col = w[0].1.mix(w[1].1, (t - w[0].0) / span);
                    break;
                }
            }
            col
        };
        let a = (c.a as f32 * opacity).round().clamp(0.0, 255.0) as u32;
        let r = div255(c.r as u32 * a) as u8;
        let g = div255(c.g as u32 * a) as u8;
        let b = div255(c.b as u32 * a) as u8;
        if r != 0 || g != 0 || b != 0 {
            all_black = false;
        }
        *entry = [r, g, b, a as u8];
    }

    let inv_sx = 1.0 / ts.sx;
    let inv_sy = 1.0 / ts.sy;
    let inv_r_n = (N - 1) as f32 / radius;
    let (cx, cy) = center;
    let dstride = (dw as usize) * 4;
    let ddata = pm.data_mut();

    // Precompute dx^2 for each x in x0..x1.
    let dx_sq: Vec<f32> = (x0..x1)
        .map(|dx| {
            let lx = (dx as f32 + 0.5 - ts.tx) * inv_sx - cx;
            lx * lx
        })
        .collect();

    for dy in y0..y1 {
        let ly = (dy as f32 + 0.5 - ts.ty) * inv_sy - cy;
        let ly_sq = ly * ly;
        let drow = &mut ddata[(dy as usize) * dstride + (x0 as usize) * 4..(dy as usize) * dstride + (x1 as usize) * 4];
        if all_black {
            for (dpx, &lx_sq) in drow.chunks_exact_mut(4).zip(&dx_sq) {
                let idx = (((lx_sq + ly_sq).sqrt() * inv_r_n) as usize).min(N - 1);
                let a = lut[idx][3] as u32;
                if a == 0 {
                    continue;
                }
                let inv_a = 255 - a;
                dpx[0] = div255(dpx[0] as u32 * inv_a) as u8;
                dpx[1] = div255(dpx[1] as u32 * inv_a) as u8;
                dpx[2] = div255(dpx[2] as u32 * inv_a) as u8;
                dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
            }
        } else {
            for (dpx, &lx_sq) in drow.chunks_exact_mut(4).zip(&dx_sq) {
                let idx = (((lx_sq + ly_sq).sqrt() * inv_r_n) as usize).min(N - 1);
                let s = lut[idx];
                let a = s[3] as u32;
                if a == 0 {
                    continue;
                }
                if a >= 255 {
                    dpx.copy_from_slice(&s);
                } else {
                    let inv_a = 255 - a;
                    dpx[0] = (s[0] as u32 + div255(dpx[0] as u32 * inv_a)).min(255) as u8;
                    dpx[1] = (s[1] as u32 + div255(dpx[1] as u32 * inv_a)).min(255) as u8;
                    dpx[2] = (s[2] as u32 + div255(dpx[2] as u32 * inv_a)).min(255) as u8;
                    dpx[3] = (a + div255(dpx[3] as u32 * inv_a)).min(255) as u8;
                }
            }
        }
    }
    true
}

// ----------------------------------------------------------------------------
// Bounding boxes & layers
// ----------------------------------------------------------------------------

fn union(a: Rect, b: Rect) -> Rect {
    Rect::from_ltrb(a.left().min(b.left()), a.top().min(b.top()), a.right().max(b.right()), a.bottom().max(b.bottom())).unwrap_or(a)
}

/// Project a device point (x, y) with a 3D rotation whose origin is in local coordinates.
fn project_point(r: &Rotate3d, x: f32, y: f32, ts: Transform) -> Option<(f32, f32)> {
    let ox = ts.sx * r.cx + ts.kx * r.cy + ts.tx;
    let oy = ts.ky * r.cx + ts.sy * r.cy + ts.ty;
    let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt().max(1e-3);
    let scaled = Rotate3d { tz: r.tz * k, ..*r };
    scaled.project(x, y, ox, oy, r.perspective * k)
}

/// The corners of `b` after projection (top-left, top-right, bottom-right, bottom-left).
fn project_rect(r: &Rotate3d, b: Rect, ts: Transform) -> Option<[(f32, f32); 4]> {
    Some([
        project_point(r, b.left(), b.top(), ts)?,
        project_point(r, b.right(), b.top(), ts)?,
        project_point(r, b.right(), b.bottom(), ts)?,
        project_point(r, b.left(), b.bottom(), ts)?,
    ])
}

fn intersect(a: Rect, b: Rect) -> Option<Rect> {
    Rect::from_ltrb(a.left().max(b.left()), a.top().max(b.top()), a.right().min(b.right()), a.bottom().min(b.bottom()))
}

fn outset(r: Rect, m: f32) -> Rect {
    Rect::from_ltrb(r.left() - m, r.top() - m, r.right() + m, r.bottom() + m).unwrap_or(r)
}

fn translate_rect(r: Rect, dx: f32, dy: f32) -> Rect {
    Rect::from_xywh(r.x() + dx, r.y() + dy, r.width(), r.height()).unwrap_or(r)
}

fn path_bounds(p: tiny_skia::Path, ts: Transform) -> Option<Rect> {
    let b = p.transform(ts)?.bounds();
    // A zero-thickness rect (e.g. a straight line) still gets a minimum area.
    Rect::from_ltrb(b.left(), b.top(), b.right().max(b.left() + 1.0), b.bottom().max(b.top() + 1.0))
}

fn rect_bounds(x: f32, y: f32, w: f32, h: f32, ts: Transform) -> Option<Rect> {
    path_bounds(PathBuilder::from_rect(Rect::from_xywh(x, y, w, h)?), ts)
}

/// Bounding box of a node in device coordinates (canvas pixels).
pub fn bounds(node: &Node, ts: Transform, ctx: &Ctx) -> Option<Rect> {
    match node {
        Node::Empty => None,
        Node::Group { children, transform, opacity } => {
            if *opacity <= 0.0 {
                return None;
            }
            let ts = ts.pre_concat(*transform);
            children.iter().filter_map(|c| bounds(c, ts, ctx)).reduce(union)
        }
        Node::Shape { shape, stroke, .. } => {
            let b = path_bounds(shape_path(shape)?, ts)?;
            let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt();
            Some(outset(b, stroke.as_ref().map_or(0.0, |s| s.1 / 2.0 * k) + 1.0))
        }
        Node::Text(t) => {
            let layout = t.font.layout_text_cached(&visible_text(t), t.size, t.align, t.line_height, t.letter_spacing, t.max_width);
            let b = layout.bounds()?;
            let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt();
            let sw = t.stroke.as_ref().map_or(0.0, |s| s.1 / 2.0 * k);
            rect_bounds(b.x() + t.x, b.y() + t.y, b.width(), b.height(), ts).map(|b| outset(b, 1.0 + sw))
        }
        Node::RichText(r) => rich_layout(r).iter().filter_map(|n| bounds(n, ts, ctx)).reduce(union),
        Node::Image { x, y, w, h, .. } | Node::Svg { x, y, w, h, .. } => rect_bounds(*x, *y, *w, *h, ts),
        Node::Video(v) => rect_bounds(v.x, v.y, v.w, v.h, ts),
        Node::Effect { child, effect } => {
            let b = bounds(child, ts, ctx)?;
            let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt();
            Some(match *effect {
                Effect::Blur(s) => outset(b, s * k * 3.0),
                Effect::ColorMatrix(_) | Effect::Blend(_) => b,
                Effect::Rotate3d(r) => {
                    let q = project_rect(&r, b, ts)?;
                    let xs = q.map(|p| p.0);
                    let ys = q.map(|p| p.1);
                    Rect::from_ltrb(
                        xs.iter().cloned().fold(f32::MAX, f32::min),
                        ys.iter().cloned().fold(f32::MAX, f32::min),
                        xs.iter().cloned().fold(f32::MIN, f32::max),
                        ys.iter().cloned().fold(f32::MIN, f32::max),
                    )?
                }
                Effect::Shadow { blur, dx, dy, .. } => {
                    let (ox, oy) = (ts.sx * dx + ts.kx * dy, ts.ky * dx + ts.sy * dy);
                    union(b, outset(translate_rect(b, ox, oy), blur * k * 3.0))
                }
            })
        }
        Node::Sequence { from, duration, component, .. } => {
            let child = sequence_ctx(ctx, *from, *duration)?;
            bounds(&component(&child), ts, &child)
        }
        Node::Mask { child, mask, invert } => {
            let cb = bounds(child, ts, ctx)?;
            if *invert { Some(cb) } else { intersect(cb, bounds(mask, ts, ctx)?) }
        }
        Node::Time { component, remap } => {
            let c = remap(ctx)?;
            bounds(&component(&c), ts, &c)
        }
        Node::MotionBlur { component, shutter, .. } => {
            let now = bounds(&component(ctx), ts, ctx);
            let c = ctx.shifted(-shutter);
            let before = bounds(&component(&c), ts, &c);
            match (now, before) {
                (Some(a), Some(b)) => Some(union(a, b)),
                (a, b) => a.or(b),
            }
        }
        Node::Cached { child, .. } => bounds(child, ts, ctx),
    }
}

/// Count drawn elements (stops at `cap`).
fn leaf_count(children: &[Node], cap: usize) -> usize {
    let mut n = 0;
    for c in children {
        n += match c {
            Node::Empty => 0,
            Node::Group { children, .. } => leaf_count(children, cap),
            Node::Shape { fill: Some(_), stroke: Some(_), .. } => 2,
            Node::Effect { .. } | Node::Sequence { .. } | Node::Mask { .. } | Node::Time { .. } | Node::MotionBlur { .. } | Node::Cached { .. } => 2,
            _ => 1,
        };
        if n >= cap {
            return n;
        }
    }
    n
}

/// Render into a layer covering `area` (clipped to the canvas + `margin`), then composite with `opacity`.
/// The closure receives the layer and an offset transform (device → layer).
fn with_layer(pm: &mut Pixmap, area: Rect, margin: f32, opacity: f32, f: impl FnOnce(&mut Pixmap, Transform)) {
    with_layer_blend(pm, area, margin, opacity, tiny_skia::BlendMode::SourceOver, f)
}

fn with_layer_blend(pm: &mut Pixmap, area: Rect, margin: f32, opacity: f32, blend_mode: tiny_skia::BlendMode, f: impl FnOnce(&mut Pixmap, Transform)) {
    let l = area.left().floor().max(-margin);
    let t = area.top().floor().max(-margin);
    let r = area.right().ceil().min(pm.width() as f32 + margin);
    let b = area.bottom().ceil().min(pm.height() as f32 + margin);
    if r <= l || b <= t || r <= 0.0 || b <= 0.0 || l >= pm.width() as f32 || t >= pm.height() as f32 {
        return;
    }
    let Some(mut layer) = Pixmap::new((r - l) as u32, (b - t) as u32) else { return };
    f(&mut layer, Transform::from_translate(-l, -t));
    let paint = PixmapPaint { opacity, blend_mode, ..Default::default() };
    pm.draw_pixmap(l as i32, t as i32, layer.as_ref(), &paint, Transform::identity(), None);
}

/// Lay out rich text as plain text nodes, one per styled word run.
pub(crate) fn rich_layout(r: &crate::node::RichTextNode) -> Vec<Node> {
    use crate::node::{Align, TextNode};
    let base = &r.base;
    struct Tok {
        span: usize,
        text: String,
        width: f32,
        brk: bool,
    }
    let style = |i: usize| {
        let sp = &r.spans[i];
        (sp.font.clone().unwrap_or_else(|| base.font.clone()), sp.size.unwrap_or(base.size))
    };
    // Tokens: one word + its trailing whitespace; `\n` forces a break.
    let mut toks: Vec<Tok> = Vec::new();
    for (i, sp) in r.spans.iter().enumerate() {
        let (font, size) = style(i);
        for (pi, para) in sp.text.split('\n').enumerate() {
            if pi > 0 {
                toks.push(Tok { span: i, text: String::new(), width: 0.0, brk: true });
            }
            let mut cur = String::new();
            let mut after_space = false;
            let flush = |cur: &mut String, toks: &mut Vec<Tok>| {
                if !cur.is_empty() {
                    let width = font.measure(cur, size, base.letter_spacing);
                    toks.push(Tok { span: i, text: std::mem::take(cur), width, brk: false });
                }
            };
            for ch in para.chars() {
                if !ch.is_whitespace() && after_space {
                    flush(&mut cur, &mut toks);
                }
                after_space = ch.is_whitespace() && !cur.trim().is_empty();
                cur.push(ch);
            }
            flush(&mut cur, &mut toks);
        }
    }
    // Greedy line filling.
    let mut lines: Vec<Vec<Tok>> = vec![Vec::new()];
    let mut line_w = 0.0;
    for t in toks {
        if t.brk {
            lines.push(Vec::new());
            line_w = 0.0;
            continue;
        }
        let (font, size) = style(t.span);
        if let Some(mw) = base.max_width {
            let trimmed_w = font.measure(t.text.trim_end(), size, base.letter_spacing);
            if !lines.last().unwrap().is_empty() && line_w + trimmed_w > mw {
                lines.push(Vec::new());
                line_w = 0.0;
            }
        }
        line_w += t.width;
        lines.last_mut().unwrap().push(t);
    }
    let mut out = Vec::new();
    let mut top = base.y;
    for line in &lines {
        let max_size = line.iter().map(|t| style(t.span).1).fold(if line.is_empty() { base.size } else { 0.0 }, f32::max);
        let asc = line.iter().map(|t| {
            let (f, s) = style(t.span);
            f.ascender(s)
        }).fold(0.0, f32::max);
        let width: f32 = line.iter().enumerate().map(|(k, t)| {
            if k + 1 == line.len() {
                let (f, s) = style(t.span);
                f.measure(t.text.trim_end(), s, base.letter_spacing)
            } else {
                t.width
            }
        }).sum();
        let mut x = match base.align {
            Align::Left => base.x,
            Align::Center => base.x - width / 2.0,
            Align::Right => base.x - width,
        };
        for t in line {
            let sp = &r.spans[t.span];
            let (font, size) = style(t.span);
            out.push(Node::Text(TextNode {
                text: t.text.clone(),
                font: font.clone(),
                x,
                y: top + asc - font.ascender(size),
                size,
                paint: sp.paint.clone().unwrap_or_else(|| base.paint.clone()),
                align: Align::Left,
                line_height: base.line_height,
                letter_spacing: base.letter_spacing,
                max_chars: None,
                max_width: None,
                stroke: sp.stroke.clone().or_else(|| base.stroke.clone()),
            }));
            x += t.width;
        }
        top += max_size * base.line_height;
    }
    out
}

fn visible_text(t: &crate::node::TextNode) -> String {
    match t.max_chars {
        Some(n) => t.text.chars().take(n).collect(),
        None => t.text.clone(),
    }
}

pub(crate) fn sequence_ctx(ctx: &Ctx, from: i64, duration: Option<i64>) -> Option<Ctx> {
    let rel = ctx.frame - from;
    if rel < 0 || duration.is_some_and(|d| rel >= d) {
        return None;
    }
    Some(Ctx { frame: rel, duration: duration.unwrap_or(ctx.duration - from), ..ctx.clone() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{group, rect};
    use std::collections::HashMap;
    use std::sync::Arc;

    fn ctx() -> Ctx {
        Ctx { frame: 0, global_frame: 0, sub: 0.0, fps: 30.0, width: 100, height: 100, duration: 10, props: Arc::new(HashMap::new()) }
    }

    fn px(pm: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let c = pm.pixel(x, y).unwrap().demultiply();
        [c.red(), c.green(), c.blue(), c.alpha()]
    }

    #[test]
    fn rich_text_wraps_and_styles_spans() {
        use crate::node::{rich_text, span};
        let Ok(font) = crate::font::Font::system_sans(false) else { return };
        let n = rich_text([span("aaa "), span("bbb ").fill(Color::rgb(255, 0, 0)).size(96.0), span("ccc")], &font).size(48.0).wrap(1e6);
        let Node::RichText(r) = &n else { panic!() };
        let parts = rich_layout(r);
        assert_eq!(parts.len(), 3);
        let (Node::Text(a), Node::Text(b)) = (&parts[0], &parts[1]) else { panic!() };
        assert!(b.x > a.x && b.size == 96.0);
        // Baselines line up: the smaller span sits lower in its box.
        assert!(a.y > b.y);
        // Narrow width → each word on its own line.
        let Node::RichText(r) = rich_text([span("aaa bbb ccc")], &font).size(48.0).wrap(10.0) else { panic!() };
        let ys: Vec<f32> = rich_layout(&r).iter().map(|n| if let Node::Text(t) = n { t.y } else { 0.0 }).collect();
        assert_eq!(ys.len(), 3);
        assert!(ys[0] < ys[1] && ys[1] < ys[2]);
    }

    #[test]
    fn text_stroke_widens_the_glyphs() {
        let Ok(font) = crate::font::Font::system_sans(true) else { return };
        let plain = crate::node::text("I", &font).size(80.0).at(10.0, 0.0).fill(Color::WHITE);
        let outlined = plain.clone().stroke(Color::BLACK, 10.0);
        let b0 = bounds(&plain, Transform::identity(), &ctx()).unwrap();
        let b1 = bounds(&outlined, Transform::identity(), &ctx()).unwrap();
        assert!(b1.width() >= b0.width() + 9.0);
    }

    #[test]
    fn motion_blur_smears_moving_objects() {
        // A box moving 20 px/frame, 4 samples over a 360° shutter: the trail is semi-transparent.
        let n = crate::node::motion_blur(4, 360.0, |c| rect(c.f() * 20.0, 0.0, 30.0, 10.0).fill(Color::rgb(255, 0, 0)));
        let mut pm = Pixmap::new(100, 10).unwrap();
        let mut c = ctx();
        c.frame = 2;
        draw(&n, &mut pm, Transform::identity(), 1.0, &c);
        // Samples at x = 40, 35, 30, 25 (each 30 wide).
        assert_eq!(px(&pm, 50, 5)[3], 255, "covered by every sample");
        assert_eq!(px(&pm, 27, 5)[3], 64, "one sample of four");
        assert_eq!(px(&pm, 37, 5)[3], 191, "three samples of four");
        assert_eq!(px(&pm, 80, 5)[3], 0);
    }

    #[test]
    fn group_opacity_does_not_double_overlaps() {
        // Two overlapping red boxes in a 50% group: the overlap must equal the single area.
        let n = group([rect(10.0, 10.0, 50.0, 50.0).fill(Color::rgb(255, 0, 0)), rect(30.0, 30.0, 50.0, 50.0).fill(Color::rgb(255, 0, 0))]).opacity(0.5);
        let mut pm = Pixmap::new(100, 100).unwrap();
        draw(&n, &mut pm, Transform::identity(), 1.0, &ctx());
        let single = px(&pm, 15, 15);
        let overlap = px(&pm, 40, 40);
        assert_eq!(single[3], overlap[3], "single={single:?} overlap={overlap:?}");
        assert!((126..=129).contains(&single[3]));
    }

    #[test]
    fn mask_clips_to_rounded_rect() {
        let n = rect(0.0, 0.0, 100.0, 100.0).fill(Color::rgb(0, 200, 0)).clip_rect(20.0, 20.0, 60.0, 60.0, 20.0);
        let mut pm = Pixmap::new(100, 100).unwrap();
        draw(&n, &mut pm, Transform::identity(), 1.0, &ctx());
        assert_eq!(px(&pm, 50, 50)[3], 255);
        assert_eq!(px(&pm, 10, 10)[3], 0, "outside the clip");
        assert_eq!(px(&pm, 21, 21)[3], 0, "rounded corner is clipped");
        let inv = rect(0.0, 0.0, 100.0, 100.0).fill(Color::rgb(0, 200, 0)).mask_inverted(crate::node::circle(50.0, 50.0, 20.0));
        let mut pm = Pixmap::new(100, 100).unwrap();
        draw(&inv, &mut pm, Transform::identity(), 1.0, &ctx());
        assert_eq!(px(&pm, 50, 50)[3], 0);
        assert_eq!(px(&pm, 5, 5)[3], 255);
    }

    #[test]
    fn filters_and_blend() {
        let n = rect(0.0, 0.0, 10.0, 10.0).fill(Color::rgb(255, 0, 0)).grayscale(1.0);
        assert!(matches!(n, Node::Effect { .. }));
        let mut pm = Pixmap::new(10, 10).unwrap();
        draw(&n, &mut pm, Transform::identity(), 1.0, &ctx());
        let p = px(&pm, 5, 5);
        assert!(p[0] == p[1] && p[1] == p[2] && (50..=56).contains(&p[0]), "{p:?}");
        // multiply: white × red = red; blue × red = black
        let mut pm = Pixmap::new(10, 10).unwrap();
        pm.fill(tiny_skia::Color::from_rgba8(0, 0, 255, 255));
        draw(&rect(0.0, 0.0, 10.0, 10.0).fill(Color::rgb(255, 0, 0)).blend(tiny_skia::BlendMode::Multiply), &mut pm, Transform::identity(), 1.0, &ctx());
        assert_eq!(px(&pm, 5, 5), [0, 0, 0, 255]);
    }

    #[test]
    fn loop_and_freeze_remap_time() {
        use crate::node::{freeze, loop_sequence};
        use std::sync::atomic::{AtomicI64, Ordering};
        let seen = Arc::new(AtomicI64::new(-1));
        let s2 = seen.clone();
        let n = loop_sequence(4, Some(2), move |c| {
            s2.store(c.frame, Ordering::SeqCst);
            Node::Empty
        });
        let mut pm = Pixmap::new(4, 4).unwrap();
        let mut c = ctx();
        c.frame = 6;
        draw(&n, &mut pm, Transform::identity(), 1.0, &c);
        assert_eq!(seen.load(Ordering::SeqCst), 2);
        seen.store(-1, Ordering::SeqCst);
        c.frame = 9; // past 2 repeats
        draw(&n, &mut pm, Transform::identity(), 1.0, &c);
        assert_eq!(seen.load(Ordering::SeqCst), -1);
        let s3 = seen.clone();
        let f = freeze(3, move |c| {
            s3.store(c.frame, Ordering::SeqCst);
            Node::Empty
        });
        draw(&f, &mut pm, Transform::identity(), 1.0, &c);
        assert_eq!(seen.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn effect_layer_is_bounded_and_correct() {
        let n = rect(40.0, 40.0, 20.0, 20.0).fill(Color::rgb(0, 0, 255)).shadow(Color::BLACK, 2.0, 10.0, 10.0);
        let mut pm = Pixmap::new(100, 100).unwrap();
        draw(&n, &mut pm, Transform::identity(), 1.0, &ctx());
        assert_eq!(px(&pm, 50, 50), [0, 0, 255, 255], "content above the shadow");
        assert!(px(&pm, 65, 65)[3] > 100, "the offset shadow shows up");
        assert_eq!(px(&pm, 5, 5)[3], 0, "outside the area stays empty");
        let b = bounds(&n, Transform::identity(), &ctx()).unwrap();
        assert!(b.left() >= 30.0 && b.right() <= 85.0, "{b:?}");
    }
}
