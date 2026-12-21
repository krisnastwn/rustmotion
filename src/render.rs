//! Rasterisasi pohon node ke `Pixmap` dengan tiny-skia.

use tiny_skia::{
    FillRule, GradientStop, LineCap, LineJoin, LinearGradient, PathBuilder, Pixmap, PixmapPaint,
    Point, RadialGradient, Rect, Shader, SpreadMode, Stroke, Transform,
};

use crate::effects::{gaussian_blur, tint, Effect};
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

fn shape_path(s: &Shape) -> Option<tiny_skia::Path> {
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

/// Gambar `node` ke `pm`.
pub fn draw(node: &Node, pm: &mut Pixmap, ts: Transform, opacity: f32, ctx: &Ctx) {
    if opacity <= 0.0 {
        return;
    }
    match node {
        Node::Empty => {}
        Node::Group { children, transform, opacity: o } => {
            let ts = ts.pre_concat(*transform);
            for c in children {
                draw(c, pm, ts, opacity * o, ctx);
            }
        }
        Node::Shape { shape, fill, stroke } => {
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
        Node::Text(t) => {
            let shown: String;
            let s = match t.max_chars {
                Some(n) => {
                    shown = t.text.chars().take(n).collect();
                    shown.as_str()
                }
                None => t.text.as_str(),
            };
            if let Some(path) = t.font.text_path(s, t.x, t.y, t.size, t.align, t.line_height, t.letter_spacing) {
                if let Some(p) = sk_paint(&t.paint, opacity) {
                    pm.fill_path(&path, &p, FillRule::Winding, ts, None);
                }
            }
        }
        Node::Image { pixmap, x, y, w, h } => {
            let sx = w / pixmap.width() as f32;
            let sy = h / pixmap.height() as f32;
            let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
            pm.draw_pixmap(0, 0, pixmap.as_ref().as_ref(), &paint, ts.pre_translate(*x, *y).pre_scale(sx, sy), None);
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
                let paint = PixmapPaint { opacity, quality: tiny_skia::FilterQuality::Bilinear, ..Default::default() };
                pm.draw_pixmap(0, 0, pixmap.as_ref().as_ref(), &paint, ts.pre_translate(v.x, v.y).pre_scale(sx, sy), None);
            }
        }
        Node::Effect { child, effect } => {
            let Some(mut layer) = Pixmap::new(pm.width(), pm.height()) else { return };
            draw(child, &mut layer, ts, opacity, ctx);
            // Skala efek mengikuti transform (agar blur ikut membesar saat di-scale).
            let k = (ts.sx * ts.sy - ts.kx * ts.ky).abs().sqrt();
            match *effect {
                Effect::Blur(sigma) => {
                    gaussian_blur(&mut layer, sigma * k);
                }
                Effect::Shadow { color, blur, dx, dy } => {
                    let mut sh = layer.clone();
                    tint(&mut sh, color);
                    gaussian_blur(&mut sh, blur * k);
                    let (ox, oy) = (ts.sx * dx + ts.kx * dy, ts.ky * dx + ts.sy * dy);
                    pm.draw_pixmap(0, 0, sh.as_ref(), &PixmapPaint::default(), Transform::from_translate(ox, oy), None);
                }
            }
            pm.draw_pixmap(0, 0, layer.as_ref(), &PixmapPaint::default(), Transform::identity(), None);
        }
        Node::Sequence { from, duration, component } => {
            let rel = ctx.frame - from;
            if rel < 0 || duration.is_some_and(|d| rel >= d) {
                return;
            }
            let child = Ctx {
                frame: rel,
                duration: duration.unwrap_or(ctx.duration - from),
                ..ctx.clone()
            };
            let n = component(&child);
            draw(&n, pm, ts, opacity, &child);
        }
    }
}
