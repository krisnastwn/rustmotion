//! Path utilities, the equivalent of `@remotion/paths`:
//! parse SVG paths, measure length, find points at a given length, trim (evolve/trim),
//! and morph between two paths.
//!
//! ```
//! use rustmotion::paths::*;
//! let p = parse_svg("M0 0 L100 0 L100 100").unwrap();
//! let m = PathMeasure::new(&p);
//! assert!((m.length() - 200.0).abs() < 0.5);
//! let pt = m.point_at(150.0);
//! assert!((pt.x - 100.0).abs() < 0.5 && (pt.y - 50.0).abs() < 0.5);
//! let half = m.segment(0.0, 100.0).unwrap();
//! assert!((PathMeasure::new(&half).length() - 100.0).abs() < 0.5);
//! ```

use tiny_skia::{Path, PathBuilder, PathSegment};

// ----------------------------------------------------------------------------
// SVG path parser
// ----------------------------------------------------------------------------

/// Parse an SVG `d` attribute (M L H V C S Q T A Z, absolute & relative) into a `Path`.
pub fn parse_svg(d: &str) -> Result<Path, String> {
    let mut lx = Lexer { s: d.as_bytes(), i: 0 };
    let mut pb = PathBuilder::new();
    let (mut cx, mut cy) = (0.0f32, 0.0f32); // current point
    let (mut sx, mut sy) = (0.0f32, 0.0f32); // start of the subpath
    let mut last_ctrl: Option<(f32, f32)> = None; // for S
    let mut last_q: Option<(f32, f32)> = None; // for T
    let mut cmd: Option<u8> = None;
    let mut open = false;

    loop {
        lx.skip_ws();
        if lx.i >= lx.s.len() {
            break;
        }
        let c = lx.s[lx.i];
        if c.is_ascii_alphabetic() {
            cmd = Some(c);
            lx.i += 1;
        } else if cmd.is_none() {
            return Err(format!("SVG path: command expected at position {}", lx.i));
        }
        let c = cmd.unwrap();
        let rel = c.is_ascii_lowercase();
        let (ox, oy) = if rel { (cx, cy) } else { (0.0, 0.0) };
        let mut prev_ctrl = None;
        let mut prev_q = None;
        match c.to_ascii_uppercase() {
            b'M' => {
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                pb.move_to(x, y);
                open = true;
                (cx, cy, sx, sy) = (x, y, x, y);
                // Subsequent pairs after M are an implicit L.
                cmd = Some(if rel { b'l' } else { b'L' });
            }
            b'L' => {
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.line_to(x, y);
                (cx, cy) = (x, y);
            }
            b'H' => {
                let x = lx.num()? + ox;
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.line_to(x, cy);
                cx = x;
            }
            b'V' => {
                let y = lx.num()? + oy;
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.line_to(cx, y);
                cy = y;
            }
            b'C' => {
                let (x1, y1) = (lx.num()? + ox, lx.num()? + oy);
                let (x2, y2) = (lx.num()? + ox, lx.num()? + oy);
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                prev_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'S' => {
                let (x1, y1) = match last_ctrl {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let (x2, y2) = (lx.num()? + ox, lx.num()? + oy);
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.cubic_to(x1, y1, x2, y2, x, y);
                prev_ctrl = Some((x2, y2));
                (cx, cy) = (x, y);
            }
            b'Q' => {
                let (x1, y1) = (lx.num()? + ox, lx.num()? + oy);
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.quad_to(x1, y1, x, y);
                prev_q = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'T' => {
                let (x1, y1) = match last_q {
                    Some((px, py)) => (2.0 * cx - px, 2.0 * cy - py),
                    None => (cx, cy),
                };
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                pb.quad_to(x1, y1, x, y);
                prev_q = Some((x1, y1));
                (cx, cy) = (x, y);
            }
            b'A' => {
                let rx = lx.num()?;
                let ry = lx.num()?;
                let rot = lx.num()?;
                let large = lx.flag()?;
                let sweep = lx.flag()?;
                let (x, y) = (lx.num()? + ox, lx.num()? + oy);
                ensure_open(&mut pb, &mut open, cx, cy);
                arc_to(&mut pb, cx, cy, rx, ry, rot, large, sweep, x, y);
                (cx, cy) = (x, y);
            }
            b'Z' => {
                if open {
                    pb.close();
                }
                open = false;
                (cx, cy) = (sx, sy);
                cmd = None;
            }
            other => return Err(format!("SVG path: unknown command '{}'", other as char)),
        }
        last_ctrl = prev_ctrl;
        last_q = prev_q;
    }
    pb.finish().ok_or_else(|| "SVG path is empty".to_string())
}

fn ensure_open(pb: &mut PathBuilder, open: &mut bool, x: f32, y: f32) {
    if !*open {
        pb.move_to(x, y);
        *open = true;
    }
}

struct Lexer<'a> {
    s: &'a [u8],
    i: usize,
}

impl Lexer<'_> {
    fn skip_ws(&mut self) {
        while self.i < self.s.len() && (self.s[self.i].is_ascii_whitespace() || self.s[self.i] == b',') {
            self.i += 1;
        }
    }
    fn flag(&mut self) -> Result<bool, String> {
        self.skip_ws();
        match self.s.get(self.i) {
            Some(b'0') => {
                self.i += 1;
                Ok(false)
            }
            Some(b'1') => {
                self.i += 1;
                Ok(true)
            }
            _ => Err(format!("SVG path: arc flag (0/1) expected at position {}", self.i)),
        }
    }
    fn num(&mut self) -> Result<f32, String> {
        self.skip_ws();
        let start = self.i;
        let s = self.s;
        if matches!(s.get(self.i), Some(b'+' | b'-')) {
            self.i += 1;
        }
        let mut dot = false;
        while let Some(&c) = s.get(self.i) {
            if c.is_ascii_digit() {
                self.i += 1;
            } else if c == b'.' && !dot {
                dot = true;
                self.i += 1;
            } else {
                break;
            }
        }
        if matches!(s.get(self.i), Some(b'e' | b'E')) {
            let save = self.i;
            self.i += 1;
            if matches!(s.get(self.i), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if s.get(self.i).is_some_and(|c| c.is_ascii_digit()) {
                while s.get(self.i).is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                }
            } else {
                self.i = save;
            }
        }
        std::str::from_utf8(&s[start..self.i])
            .ok()
            .and_then(|t| t.parse::<f32>().ok())
            .ok_or_else(|| format!("SVG path: number expected at position {start}"))
    }
}

/// SVG elliptical arc → cubic curves (at most 90° per segment).
#[allow(clippy::too_many_arguments)]
fn arc_to(pb: &mut PathBuilder, x1: f32, y1: f32, rx: f32, ry: f32, rot_deg: f32, large: bool, sweep: bool, x2: f32, y2: f32) {
    let (mut rx, mut ry) = (rx.abs() as f64, ry.abs() as f64);
    if rx < 1e-6 || ry < 1e-6 || ((x1 - x2).abs() < 1e-6 && (y1 - y2).abs() < 1e-6) {
        pb.line_to(x2, y2);
        return;
    }
    let (x1, y1, x2, y2) = (x1 as f64, y1 as f64, x2 as f64, y2 as f64);
    let phi = (rot_deg as f64).to_radians();
    let (sp, cp) = phi.sin_cos();
    let dx = (x1 - x2) / 2.0;
    let dy = (y1 - y2) / 2.0;
    let x1p = cp * dx + sp * dy;
    let y1p = -sp * dx + cp * dy;
    let lambda = x1p * x1p / (rx * rx) + y1p * y1p / (ry * ry);
    if lambda > 1.0 {
        let k = lambda.sqrt();
        rx *= k;
        ry *= k;
    }
    let num = rx * rx * ry * ry - rx * rx * y1p * y1p - ry * ry * x1p * x1p;
    let den = rx * rx * y1p * y1p + ry * ry * x1p * x1p;
    let mut co = (num / den).max(0.0).sqrt();
    if large == sweep {
        co = -co;
    }
    let cxp = co * rx * y1p / ry;
    let cyp = -co * ry * x1p / rx;
    let cx = cp * cxp - sp * cyp + (x1 + x2) / 2.0;
    let cy = sp * cxp + cp * cyp + (y1 + y2) / 2.0;
    let ang = |ux: f64, uy: f64, vx: f64, vy: f64| {
        let a = (ux * vy - uy * vx).atan2(ux * vx + uy * vy);
        a
    };
    let ux = (x1p - cxp) / rx;
    let uy = (y1p - cyp) / ry;
    let vx = (-x1p - cxp) / rx;
    let vy = (-y1p - cyp) / ry;
    let theta1 = ang(1.0, 0.0, ux, uy);
    let mut dtheta = ang(ux, uy, vx, vy);
    if !sweep && dtheta > 0.0 {
        dtheta -= std::f64::consts::TAU;
    } else if sweep && dtheta < 0.0 {
        dtheta += std::f64::consts::TAU;
    }
    let n = (dtheta.abs() / std::f64::consts::FRAC_PI_2).ceil().max(1.0) as usize;
    let step = dtheta / n as f64;
    let k = 4.0 / 3.0 * (step / 4.0).tan();
    let point = |t: f64| {
        let (s, c) = t.sin_cos();
        (cx + rx * c * cp - ry * s * sp, cy + rx * c * sp + ry * s * cp)
    };
    let deriv = |t: f64| {
        let (s, c) = t.sin_cos();
        (-rx * s * cp - ry * c * sp, -rx * s * sp + ry * c * cp)
    };
    for i in 0..n {
        let a = theta1 + step * i as f64;
        let b = a + step;
        let (p0x, p0y) = point(a);
        let (p3x, p3y) = point(b);
        let (d0x, d0y) = deriv(a);
        let (d3x, d3y) = deriv(b);
        let (end_x, end_y) = if i + 1 == n { (x2, y2) } else { (p3x, p3y) };
        pb.cubic_to(
            (p0x + k * d0x) as f32,
            (p0y + k * d0y) as f32,
            (p3x - k * d3x) as f32,
            (p3y - k * d3y) as f32,
            end_x as f32,
            end_y as f32,
        );
    }
}

// ----------------------------------------------------------------------------
// Measuring
// ----------------------------------------------------------------------------

/// One subpath that has been flattened into a polyline.
#[derive(Clone, Debug)]
pub struct Contour {
    pub points: Vec<(f32, f32)>,
    /// Cumulative length up to `points[i]`.
    pub cum: Vec<f32>,
    pub closed: bool,
}

impl Contour {
    pub fn length(&self) -> f32 {
        *self.cum.last().unwrap_or(&0.0)
    }

    fn at(&self, d: f32) -> (f32, f32, f32) {
        let n = self.points.len();
        if n == 1 {
            return (self.points[0].0, self.points[0].1, 0.0);
        }
        let d = d.clamp(0.0, self.length());
        let i = match self.cum.binary_search_by(|v| v.partial_cmp(&d).unwrap()) {
            Ok(i) => i.min(n - 2),
            Err(i) => i.saturating_sub(1).min(n - 2),
        };
        let (a, b) = (self.points[i], self.points[i + 1]);
        let seg = self.cum[i + 1] - self.cum[i];
        let t = if seg > 0.0 { (d - self.cum[i]) / seg } else { 0.0 };
        let angle = (b.1 - a.1).atan2(b.0 - a.0).to_degrees();
        (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, angle)
    }

    /// Polyline points in the length range `[a, b]`.
    fn slice(&self, a: f32, b: f32) -> Vec<(f32, f32)> {
        let mut out = vec![{
            let p = self.at(a);
            (p.0, p.1)
        }];
        for (i, &c) in self.cum.iter().enumerate() {
            if c > a && c < b {
                out.push(self.points[i]);
            }
        }
        let p = self.at(b);
        out.push((p.0, p.1));
        out
    }
}

/// A point on a path, plus the tangent direction (degrees, 0 = to the right, clockwise).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointAt {
    pub x: f32,
    pub y: f32,
    pub angle: f32,
}

/// Path measurer: total length, point at a given length, path segments.
#[derive(Clone, Debug)]
pub struct PathMeasure {
    pub contours: Vec<Contour>,
}

/// Curve flattening tolerance (pixels).
const FLATTEN_STEP: f32 = 1.5;

impl PathMeasure {
    pub fn new(path: &Path) -> Self {
        let mut contours = Vec::new();
        let mut cur: Vec<(f32, f32)> = Vec::new();
        let mut start = (0.0, 0.0);
        let flush = |cur: &mut Vec<(f32, f32)>, closed: bool, contours: &mut Vec<Contour>| {
            if cur.len() >= 2 {
                let pts = std::mem::take(cur);
                contours.push(make_contour(pts, closed));
            } else {
                cur.clear();
            }
        };
        for seg in path.segments() {
            match seg {
                PathSegment::MoveTo(p) => {
                    flush(&mut cur, false, &mut contours);
                    start = (p.x, p.y);
                    cur.push(start);
                }
                PathSegment::LineTo(p) => cur.push((p.x, p.y)),
                PathSegment::QuadTo(c, p) => {
                    let p0 = *cur.last().unwrap_or(&start);
                    let len = dist(p0, (c.x, c.y)) + dist((c.x, c.y), (p.x, p.y));
                    let n = (len / FLATTEN_STEP).ceil().clamp(2.0, 400.0) as usize;
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let mt = 1.0 - t;
                        cur.push((
                            mt * mt * p0.0 + 2.0 * mt * t * c.x + t * t * p.x,
                            mt * mt * p0.1 + 2.0 * mt * t * c.y + t * t * p.y,
                        ));
                    }
                }
                PathSegment::CubicTo(c1, c2, p) => {
                    let p0 = *cur.last().unwrap_or(&start);
                    let len = dist(p0, (c1.x, c1.y)) + dist((c1.x, c1.y), (c2.x, c2.y)) + dist((c2.x, c2.y), (p.x, p.y));
                    let n = (len / FLATTEN_STEP).ceil().clamp(2.0, 400.0) as usize;
                    for i in 1..=n {
                        let t = i as f32 / n as f32;
                        let mt = 1.0 - t;
                        let (a, b, c, d) = (mt * mt * mt, 3.0 * mt * mt * t, 3.0 * mt * t * t, t * t * t);
                        cur.push((a * p0.0 + b * c1.x + c * c2.x + d * p.x, a * p0.1 + b * c1.y + c * c2.y + d * p.y));
                    }
                }
                PathSegment::Close => {
                    if let Some(&last) = cur.last() {
                        if dist(last, start) > 1e-4 {
                            cur.push(start);
                        }
                    }
                    flush(&mut cur, true, &mut contours);
                }
            }
        }
        flush(&mut cur, false, &mut contours);
        Self { contours }
    }

    /// Total length of all subpaths.
    pub fn length(&self) -> f32 {
        self.contours.iter().map(|c| c.length()).sum()
    }

    /// Point at length `d` (clamped to `[0, length]`).
    pub fn point_at(&self, d: f32) -> PointAt {
        let mut d = d.max(0.0);
        for (i, c) in self.contours.iter().enumerate() {
            if d <= c.length() || i + 1 == self.contours.len() {
                let (x, y, angle) = c.at(d);
                return PointAt { x, y, angle };
            }
            d -= c.length();
        }
        PointAt { x: 0.0, y: 0.0, angle: 0.0 }
    }

    /// Point at progress `t` ∈ [0, 1].
    pub fn point_at_progress(&self, t: f32) -> PointAt {
        self.point_at(t.clamp(0.0, 1.0) * self.length())
    }

    /// Path segment from length `start` to `end` (like trim path in After Effects).
    pub fn segment(&self, start: f32, end: f32) -> Option<Path> {
        let (start, end) = (start.max(0.0), end.min(self.length()));
        if end - start <= 1e-4 {
            return None;
        }
        let mut pb = PathBuilder::new();
        let mut base = 0.0;
        for c in &self.contours {
            let len = c.length();
            let (a, b) = ((start - base).max(0.0), (end - base).min(len));
            if b > a {
                if c.closed && a <= 1e-4 && b >= len - 1e-4 {
                    // Whole → stays closed.
                    pb.move_to(c.points[0].0, c.points[0].1);
                    for p in &c.points[1..] {
                        pb.line_to(p.0, p.1);
                    }
                    pb.close();
                } else {
                    let pts = c.slice(a, b);
                    pb.move_to(pts[0].0, pts[0].1);
                    for p in &pts[1..] {
                        pb.line_to(p.0, p.1);
                    }
                }
            }
            base += len;
        }
        pb.finish()
    }

    /// Take `n` evenly spaced points along one contour.
    fn resample(c: &Contour, n: usize) -> Vec<(f32, f32)> {
        let len = c.length();
        let div = if c.closed { n as f32 } else { (n - 1).max(1) as f32 };
        (0..n)
            .map(|i| {
                let p = c.at(len * i as f32 / div);
                (p.0, p.1)
            })
            .collect()
    }
}

fn make_contour(points: Vec<(f32, f32)>, closed: bool) -> Contour {
    let mut cum = Vec::with_capacity(points.len());
    let mut acc = 0.0;
    cum.push(0.0);
    for w in points.windows(2) {
        acc += dist(w[0], w[1]);
        cum.push(acc);
    }
    Contour { points, cum, closed }
}

fn dist(a: (f32, f32), b: (f32, f32)) -> f32 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// Path length.
pub fn path_length(p: &Path) -> f32 {
    PathMeasure::new(p).length()
}

/// Point (and direction) at a given length.
pub fn point_at_length(p: &Path, d: f32) -> PointAt {
    PathMeasure::new(p).point_at(d)
}

/// Trim a path: `start`/`end` as progress 0..1.
pub fn trim_path(p: &Path, start: f32, end: f32) -> Option<Path> {
    let m = PathMeasure::new(p);
    let len = m.length();
    m.segment(start.clamp(0.0, 1.0) * len, end.clamp(0.0, 1.0) * len)
}

/// The part of the path that has been "drawn" up to progress `t` (like `evolvePath`).
pub fn evolve_path(p: &Path, t: f32) -> Option<Path> {
    trim_path(p, 0.0, t)
}

// ----------------------------------------------------------------------------
// Morph
// ----------------------------------------------------------------------------

fn signed_area(pts: &[(f32, f32)]) -> f32 {
    let n = pts.len();
    (0..n).map(|i| {
        let (a, b) = (pts[i], pts[(i + 1) % n]);
        a.0 * b.1 - b.0 * a.1
    }).sum::<f32>() / 2.0
}

/// Morph from path `a` to `b` (t = 0 → a, t = 1 → b).
///
/// Subpaths are paired in order; points are resampled to the same count,
/// winding direction is unified, and the start point is aligned so the morph doesn't "spin".
pub fn interpolate_path(a: &Path, b: &Path, t: f32) -> Option<Path> {
    let (ma, mb) = (PathMeasure::new(a), PathMeasure::new(b));
    let count = ma.contours.len().max(mb.contours.len());
    if count == 0 {
        return None;
    }
    let centroid = |m: &PathMeasure| {
        let all: Vec<_> = m.contours.iter().flat_map(|c| c.points.iter().copied()).collect();
        let n = all.len().max(1) as f32;
        (all.iter().map(|p| p.0).sum::<f32>() / n, all.iter().map(|p| p.1).sum::<f32>() / n)
    };
    let (ca, cb) = (centroid(&ma), centroid(&mb));
    let mut pb = PathBuilder::new();
    for i in 0..count {
        let (c1, c2) = (ma.contours.get(i), mb.contours.get(i));
        let closed = c1.map_or(true, |c| c.closed) && c2.map_or(true, |c| c.closed);
        let n = c1.into_iter().chain(c2).map(|c| (c.length() / 3.0) as usize).max().unwrap_or(0).clamp(24, 600);
        let pa = c1.map(|c| PathMeasure::resample(c, n)).unwrap_or_else(|| vec![cb; n]);
        let mut pb_pts = c2.map(|c| PathMeasure::resample(c, n)).unwrap_or_else(|| vec![ca; n]);
        if closed && c1.is_some() && c2.is_some() {
            if signed_area(&pa).signum() != signed_area(&pb_pts).signum() {
                pb_pts.reverse();
            }
            // Pick the start-point rotation with the smallest total distance.
            let step = (n / 120).max(1);
            let best = (0..n)
                .step_by(step)
                .min_by(|&r1, &r2| {
                    let cost = |r: usize| (0..n).step_by(step).map(|k| { let (p, q) = (pa[k], pb_pts[(k + r) % n]); (p.0 - q.0).powi(2) + (p.1 - q.1).powi(2) }).sum::<f32>();
                    cost(r1).partial_cmp(&cost(r2)).unwrap()
                })
                .unwrap_or(0);
            pb_pts.rotate_left(best);
        }
        for k in 0..n {
            let (p, q) = (pa[k], pb_pts[k]);
            let (x, y) = (p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t);
            if k == 0 {
                pb.move_to(x, y);
            } else {
                pb.line_to(x, y);
            }
        }
        if closed {
            pb.close();
        }
    }
    pb.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_all_commands() {
        let p = parse_svg("M10,10 h80 v80 H10 Z m 20 20 l10 0 c 5 0 5 10 0 10 s -5 -10 0 -10 q5 5 10 0 t 10 0 a5 5 0 1 0 10 0 A 5 5 0 0 1 80 30 z").unwrap();
        let b = p.bounds();
        assert!((b.left() - 10.0).abs() < 0.01 && (b.right() - 90.0).abs() < 0.01);
        // Compact format: "1.5.5" = 1.5 and .5, exponent, arc flags without spaces.
        let q = parse_svg("M0 0L1.5.5L1e1-2a1 1 0 001 1").unwrap();
        assert_eq!(q.points()[1], tiny_skia::Point::from_xy(1.5, 0.5));
        assert_eq!(q.points()[2], tiny_skia::Point::from_xy(10.0, -2.0));
        assert!(parse_svg("X 1 2").is_err());
        assert!(parse_svg("M 1").is_err());
    }

    #[test]
    fn arc_is_circle() {
        // Two half circles with r=50 → circumference ≈ 2π·50.
        let p = parse_svg("M0 50 A50 50 0 0 1 100 50 A50 50 0 0 1 0 50 Z").unwrap();
        let l = path_length(&p);
        assert!((l - 314.159).abs() < 1.0, "{l}");
        let top = point_at_length(&p, l / 4.0);
        assert!((top.x - 50.0).abs() < 1.0 && top.y.abs() < 1.0, "{top:?}");
        assert!(top.angle.abs() < 3.0, "tangent at the top is horizontal: {}", top.angle);
    }

    #[test]
    fn trim_and_evolve() {
        let p = parse_svg("M0 0 H100 V100 H0 Z").unwrap();
        assert!((path_length(&p) - 400.0).abs() < 0.1);
        let e = evolve_path(&p, 0.375).unwrap();
        assert!((path_length(&e) - 150.0).abs() < 0.1);
        let last = *e.points().last().unwrap();
        assert!((last.x - 100.0).abs() < 0.1 && (last.y - 50.0).abs() < 0.1);
        let mid = trim_path(&p, 0.25, 0.5).unwrap();
        assert_eq!(mid.points()[0], tiny_skia::Point::from_xy(100.0, 0.0));
        assert!(evolve_path(&p, 0.0).is_none());
    }

    #[test]
    fn morph_square_to_circle() {
        let sq = parse_svg("M0 0 H100 V100 H0 Z").unwrap();
        let ci = tiny_skia::PathBuilder::from_circle(50.0, 50.0, 50.0).unwrap();
        let a = interpolate_path(&sq, &ci, 0.0).unwrap();
        let b = interpolate_path(&sq, &ci, 1.0).unwrap();
        let m = interpolate_path(&sq, &ci, 0.5).unwrap();
        assert!((path_length(&a) - 400.0).abs() < 4.0);
        assert!((path_length(&b) - 314.16).abs() < 4.0);
        let l = path_length(&m);
        assert!(l > 314.0 && l < 400.0, "{l}");
    }
}
