//! Ready-made shapes, the equivalent of `@remotion/shapes`.
//!
//! All of them return a [`Node`] holding a path (white fill) that can take
//! `.fill()`, `.stroke()`, `.trim()`, `.evolve()`, etc. The corners of polygons, stars, and
//! triangles can be rounded with `.radius(r)`.

use tiny_skia::{Path, PathBuilder};

use crate::node::{path, polygon, Node};

/// Star with `points` tips, outer and inner radius. The first tip points up.
pub fn star(cx: f32, cy: f32, points: usize, outer: f32, inner: f32) -> Node {
    let n = points.max(2) * 2;
    let pts: Vec<_> = (0..n)
        .map(|i| {
            let r = if i % 2 == 0 { outer } else { inner };
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::PI * i as f32 / points.max(2) as f32;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    polygon(&pts)
}

/// Regular polygon with `sides` sides, first vertex at the top.
pub fn regular_polygon(cx: f32, cy: f32, r: f32, sides: usize) -> Node {
    let n = sides.max(3);
    let pts: Vec<_> = (0..n)
        .map(|i| {
            let a = -std::f32::consts::FRAC_PI_2 + std::f32::consts::TAU * i as f32 / n as f32;
            (cx + r * a.cos(), cy + r * a.sin())
        })
        .collect();
    polygon(&pts)
}

/// Direction a triangle points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointing {
    Up,
    Down,
    Left,
    Right,
}

/// Equilateral triangle with side length `size`, centred at (cx, cy) (centre of the bounding box).
pub fn triangle(cx: f32, cy: f32, size: f32, dir: Pointing) -> Node {
    let h = size * 3f32.sqrt() / 2.0;
    let (a, b) = (size / 2.0, h / 2.0);
    let pts = match dir {
        Pointing::Up => [(cx, cy - b), (cx + a, cy + b), (cx - a, cy + b)],
        Pointing::Down => [(cx, cy + b), (cx - a, cy - b), (cx + a, cy - b)],
        Pointing::Left => [(cx - b, cy), (cx + b, cy - a), (cx + b, cy + a)],
        Pointing::Right => [(cx + b, cy), (cx - b, cy + a), (cx - b, cy - a)],
    };
    polygon(&pts)
}

/// Ellipse.
pub fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> Node {
    match tiny_skia::Rect::from_xywh(cx - rx, cy - ry, 2.0 * rx, 2.0 * ry).and_then(PathBuilder::from_oval) {
        Some(p) => path(p),
        None => Node::Empty,
    }
}

/// Pie slice / pie chart: `progress` 0..1, clockwise from 12 o'clock.
pub fn pie(cx: f32, cy: f32, r: f32, progress: f32) -> Node {
    let p = progress.clamp(0.0, 1.0);
    if p >= 0.9999 {
        return crate::node::circle(cx, cy, r);
    }
    if p <= 0.0 {
        return Node::Empty;
    }
    let mut pb = PathBuilder::new();
    pb.move_to(cx, cy);
    let start = -std::f32::consts::FRAC_PI_2;
    let sweep = std::f32::consts::TAU * p;
    pb.line_to(cx + r * start.cos(), cy + r * start.sin());
    let n = (sweep / std::f32::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = sweep / n as f32;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    for i in 0..n {
        let a = start + step * i as f32;
        let b = a + step;
        let (sa, ca) = a.sin_cos();
        let (sb, cb) = b.sin_cos();
        pb.cubic_to(
            cx + r * (ca - k * sa),
            cy + r * (sa + k * ca),
            cx + r * (cb + k * sb),
            cy + r * (sb - k * cb),
            cx + r * cb,
            cy + r * sb,
        );
    }
    pb.close();
    pb.finish().map(path).unwrap_or_default()
}

/// Heart `size` wide, centred at (cx, cy).
pub fn heart(cx: f32, cy: f32, size: f32) -> Node {
    let s = size / 100.0;
    // Designed in a 100×90 box, centre (50, 45).
    let d = "M50 88 C 22 66 0 50 0 28 C 0 12 12 0 27 0 C 37 0 45 5 50 13 C 55 5 63 0 73 0 C 88 0 100 12 100 28 C 100 50 78 66 50 88 Z";
    let p = crate::paths::parse_svg(d).expect("valid heart path");
    p.transform(tiny_skia::Transform::from_row(s, 0.0, 0.0, s, cx - 50.0 * s, cy - 45.0 * s))
        .map(path)
        .unwrap_or_default()
}

/// Polygon with rounded corners (radius is capped at half of the shortest adjacent side).
pub(crate) fn rounded_polygon(pts: &[(f32, f32)], r: f32) -> Option<Path> {
    let n = pts.len();
    if n < 3 || r <= 0.0 {
        return None;
    }
    let mut pb = PathBuilder::new();
    for i in 0..n {
        let prev = pts[(i + n - 1) % n];
        let cur = pts[i];
        let next = pts[(i + 1) % n];
        let (d1x, d1y) = (prev.0 - cur.0, prev.1 - cur.1);
        let (d2x, d2y) = (next.0 - cur.0, next.1 - cur.1);
        let (l1, l2) = ((d1x * d1x + d1y * d1y).sqrt(), (d2x * d2x + d2y * d2y).sqrt());
        if l1 < 1e-6 || l2 < 1e-6 {
            continue;
        }
        let cos = ((d1x * d2x + d1y * d2y) / (l1 * l2)).clamp(-1.0, 1.0);
        let half = cos.acos() / 2.0;
        // Distance from the corner to the tangent point.
        let t = (r / half.tan().max(1e-4)).min(l1 / 2.0).min(l2 / 2.0);
        let a = (cur.0 + d1x / l1 * t, cur.1 + d1y / l1 * t);
        let b = (cur.0 + d2x / l2 * t, cur.1 + d2y / l2 * t);
        if i == 0 {
            pb.move_to(a.0, a.1);
        } else {
            pb.line_to(a.0, a.1);
        }
        pb.quad_to(cur.0, cur.1, b.0, b.1);
    }
    pb.close();
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::Shape;

    fn shape_path(n: &Node) -> Path {
        match n {
            Node::Shape { shape: Shape::Path(p), .. } => p.clone(),
            Node::Shape { shape: Shape::Polygon(pts), .. } => {
                let mut pb = PathBuilder::new();
                pb.move_to(pts[0].0, pts[0].1);
                for p in &pts[1..] {
                    pb.line_to(p.0, p.1);
                }
                pb.close();
                pb.finish().unwrap()
            }
            _ => panic!("bukan path"),
        }
    }

    #[test]
    fn shapes_have_expected_bounds() {
        let s = shape_path(&star(100.0, 100.0, 5, 50.0, 20.0));
        assert!((s.bounds().top() - 50.0).abs() < 0.01, "star tip at the top");
        let h = shape_path(&regular_polygon(0.0, 0.0, 10.0, 6));
        assert_eq!(h.points().len(), 6);
        let t = shape_path(&triangle(50.0, 50.0, 40.0, Pointing::Right));
        assert!((t.bounds().width() - 40.0 * 3f32.sqrt() / 2.0).abs() < 0.01);
        let e = shape_path(&ellipse(0.0, 0.0, 30.0, 10.0));
        assert!((e.bounds().width() - 60.0).abs() < 0.01 && (e.bounds().height() - 20.0).abs() < 0.01);
        let hp = shape_path(&heart(50.0, 50.0, 100.0));
        assert!((hp.bounds().width() - 100.0).abs() < 0.5);
        let p = shape_path(&pie(0.0, 0.0, 10.0, 0.25));
        let b = p.bounds();
        assert!(b.left() > -0.01 && b.bottom() < 0.01, "top-right quarter: {b:?}");
        assert!(matches!(pie(0.0, 0.0, 1.0, 0.0), Node::Empty));
    }

    #[test]
    fn rounded_corners_shrink_bounds() {
        let sq = [(0.0, 0.0), (100.0, 0.0), (100.0, 100.0), (0.0, 100.0)];
        let p = rounded_polygon(&sq, 20.0).unwrap();
        // The top-left corner is no longer touched.
        let m = crate::paths::PathMeasure::new(&p);
        assert!(m.length() < 400.0 && m.length() > 360.0, "{}", m.length());
    }
}
