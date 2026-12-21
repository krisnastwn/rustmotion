//! Transisi antar-scene (mirip `@remotion/transitions` / `<TransitionSeries>`).
//!
//! Transisi *tumpang-tindih* dengan dua scene di kiri-kanannya, jadi durasi total =
//! jumlah durasi scene − jumlah durasi transisi (sama seperti Remotion).
//!
//! ```no_run
//! use rustmotion::prelude::*;
//! let s = TransitionSeries::new()
//!     .then(60, |ctx| text("Satu", &Font::system_sans(true).unwrap()))
//!     .transition(Presentation::slide_from_right(), 20)
//!     .then(60, |ctx| text("Dua", &Font::system_sans(true).unwrap()));
//! assert_eq!(s.total(), 100);
//! let node = s.build();
//! ```

use std::sync::Arc;

use crate::anim::Easing;
use crate::effects::Rotate3d;
use crate::node::{polygon, rect, sequence, Color, Component, Node};
use crate::Ctx;

/// Arah gerak transisi.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    FromLeft,
    FromRight,
    FromTop,
    FromBottom,
}

/// Fungsi presentasi kustom: `(node, progress 0..1, entering, ctx) -> node`.
pub type PresentFn = Arc<dyn Fn(Node, f32, bool, &Ctx) -> Node + Send + Sync>;

/// Cara dua scene berganti.
#[derive(Clone)]
pub enum Presentation {
    /// Silang-pudar.
    Fade,
    /// Scene baru mendorong scene lama keluar.
    Slide(Direction),
    /// Scene baru tersingkap oleh tepi yang bergerak.
    Wipe(Direction),
    /// Scene baru tersingkap searah jarum jam dari arah jam 12.
    ClockWipe,
    /// Scene baru tersingkap dari lingkaran yang membesar di tengah.
    Iris,
    /// Scene lama mengecil & memudar, scene baru membesar dari sedikit lebih besar.
    Zoom,
    /// Kartu berbalik 3D mengelilingi sumbu Y, dengan perspektif.
    Flip,
    /// Scene berada di sisi-sisi kubus 3D yang berputar.
    Cube(Direction),
    Custom(PresentFn),
}

impl Presentation {
    pub fn fade() -> Self {
        Self::Fade
    }
    pub fn slide_from_right() -> Self {
        Self::Slide(Direction::FromRight)
    }
    pub fn slide(d: Direction) -> Self {
        Self::Slide(d)
    }
    pub fn wipe(d: Direction) -> Self {
        Self::Wipe(d)
    }
    pub fn clock_wipe() -> Self {
        Self::ClockWipe
    }
    pub fn iris() -> Self {
        Self::Iris
    }
    pub fn zoom() -> Self {
        Self::Zoom
    }
    pub fn flip() -> Self {
        Self::Flip
    }
    pub fn cube(d: Direction) -> Self {
        Self::Cube(d)
    }
    pub fn custom(f: impl Fn(Node, f32, bool, &Ctx) -> Node + Send + Sync + 'static) -> Self {
        Self::Custom(Arc::new(f))
    }

    /// Terapkan ke `node`. `p` = progres transisi 0..1; `entering` = scene yang masuk.
    pub fn apply(&self, node: Node, p: f32, entering: bool, ctx: &Ctx) -> Node {
        let (w, h) = (ctx.width as f32, ctx.height as f32);
        let (cx, cy) = (w / 2.0, h / 2.0);
        match self {
            Presentation::Fade => node.opacity(if entering { p } else { 1.0 - p }),
            Presentation::Slide(d) => {
                let (ux, uy) = unit(*d);
                // Scene masuk datang dari sisi `d`; scene keluar terdorong ke sisi seberang.
                let k = if entering { 1.0 - p } else { -p };
                node.translate(ux * w * k, uy * h * k)
            }
            Presentation::Wipe(d) => {
                if !entering {
                    return node;
                }
                let m = match d {
                    Direction::FromLeft => rect(0.0, 0.0, w * p, h),
                    Direction::FromRight => rect(w * (1.0 - p), 0.0, w * p, h),
                    Direction::FromTop => rect(0.0, 0.0, w, h * p),
                    Direction::FromBottom => rect(0.0, h * (1.0 - p), w, h * p),
                };
                node.mask(m.fill(Color::BLACK))
            }
            Presentation::ClockWipe => {
                if !entering {
                    return node;
                }
                if p >= 1.0 {
                    return node;
                }
                let r = (w * w + h * h).sqrt();
                let steps = (64.0 * p).ceil().max(1.0) as usize;
                let mut pts = vec![(cx, cy)];
                for i in 0..=steps {
                    let a = (-90.0 + 360.0 * p * i as f32 / steps as f32).to_radians();
                    pts.push((cx + r * a.cos(), cy + r * a.sin()));
                }
                node.mask(polygon(&pts).fill(Color::BLACK))
            }
            Presentation::Iris => {
                if !entering {
                    return node;
                }
                let r = (w * w + h * h).sqrt() / 2.0 * p;
                node.mask(crate::node::circle(cx, cy, r.max(0.01)).fill(Color::BLACK))
            }
            Presentation::Zoom => {
                if entering {
                    node.scale_at(1.15 - 0.15 * p, cx, cy).opacity(p)
                } else {
                    node.scale_at(1.0 - 0.15 * p, cx, cy).opacity(1.0 - p)
                }
            }
            Presentation::Flip => {
                // Paruh pertama: scene lama berputar 0→90°; paruh kedua: scene baru −90→0°.
                // Kartu sedikit menjauh di tengah putaran agar terasa bervolume.
                let tz = -0.25 * w * (std::f32::consts::PI * p).sin();
                let ry = if entering {
                    if p < 0.5 {
                        return Node::Empty;
                    }
                    -90.0 + 180.0 * (p - 0.5)
                } else {
                    if p >= 0.5 {
                        return Node::Empty;
                    }
                    180.0 * p
                };
                node.transform_3d(Rotate3d { rx: 0.0, ry, cx, cy, perspective: 1.4 * w, tz })
            }
            Presentation::Cube(d) => {
                let persp = 1.6 * w.max(h);
                let tz = -0.2 * w.max(h) * (std::f32::consts::PI * p).sin();
                // (rx, ry, pivot, geser): sisi yang keluar berengsel di tepi yang
                // bersentuhan dengan sisi yang masuk.
                let q = 1.0 - p;
                let (rx, ry, px, py, dx, dy) = match (d, entering) {
                    (Direction::FromRight, false) => (0.0, -90.0 * p, w, cy, -w * p, 0.0),
                    (Direction::FromRight, true) => (0.0, 90.0 * q, 0.0, cy, w * q, 0.0),
                    (Direction::FromLeft, false) => (0.0, 90.0 * p, 0.0, cy, w * p, 0.0),
                    (Direction::FromLeft, true) => (0.0, -90.0 * q, w, cy, -w * q, 0.0),
                    (Direction::FromBottom, false) => (90.0 * p, 0.0, cx, h, 0.0, -h * p),
                    (Direction::FromBottom, true) => (-90.0 * q, 0.0, cx, 0.0, 0.0, h * q),
                    (Direction::FromTop, false) => (-90.0 * p, 0.0, cx, 0.0, 0.0, h * p),
                    (Direction::FromTop, true) => (90.0 * q, 0.0, cx, h, 0.0, -h * q),
                };
                node.transform_3d(Rotate3d { rx, ry, cx: px, cy: py, perspective: persp, tz }).translate(dx, dy)
            }
            Presentation::Custom(f) => f(node, p, entering, ctx),
        }
    }
}

fn unit(d: Direction) -> (f32, f32) {
    match d {
        Direction::FromLeft => (-1.0, 0.0),
        Direction::FromRight => (1.0, 0.0),
        Direction::FromTop => (0.0, -1.0),
        Direction::FromBottom => (0.0, 1.0),
    }
}

#[derive(Clone)]
struct Trans {
    presentation: Presentation,
    duration: i64,
    easing: Easing,
}

#[derive(Clone)]
enum Item {
    Scene(i64, Component, Option<String>),
    Transition(Trans),
}

/// Rangkaian scene dengan transisi (seperti `<TransitionSeries>`).
#[derive(Clone, Default)]
pub struct TransitionSeries {
    items: Vec<Item>,
}

impl TransitionSeries {
    pub fn new() -> Self {
        Self::default()
    }

    /// Tambah scene berdurasi `duration` frame.
    pub fn then(mut self, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        self.items.push(Item::Scene(duration.max(1), Arc::new(f), None));
        self
    }

    /// Seperti [`TransitionSeries::then`], dengan nama yang tampil di timeline Studio.
    pub fn then_named(mut self, name: &str, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        self.items.push(Item::Scene(duration.max(1), Arc::new(f), Some(name.to_string())));
        self
    }

    /// Transisi antara scene sebelumnya dan berikutnya (easing default: EaseInOut).
    pub fn transition(self, presentation: Presentation, duration: i64) -> Self {
        self.transition_with(presentation, duration, Easing::EaseInOut)
    }

    pub fn transition_with(mut self, presentation: Presentation, duration: i64, easing: Easing) -> Self {
        self.items.push(Item::Transition(Trans { presentation, duration: duration.max(1), easing }));
        self
    }

    /// Durasi total (frame).
    pub fn total(&self) -> i64 {
        self.items
            .iter()
            .map(|i| match i {
                Item::Scene(d, ..) => *d,
                Item::Transition(t) => -t.duration,
            })
            .sum()
    }

    pub fn build(self) -> Node {
        let mut nodes = Vec::new();
        let mut cursor = 0i64;
        let mut pending: Option<Trans> = None;
        let n = self.items.len();
        for (idx, item) in self.items.iter().enumerate() {
            let Item::Scene(dur, comp, name) = item else { continue };
            let incoming = pending.take();
            if let Some(t) = &incoming {
                cursor -= t.duration;
            }
            let outgoing = match self.items.get(idx + 1) {
                Some(Item::Transition(t)) if idx + 2 < n => Some(t.clone()),
                _ => None,
            };
            if let Some(t) = &incoming {
                assert!(t.duration <= *dur, "durasi transisi ({}) melebihi durasi scene ({dur})", t.duration);
            }
            let (dur, comp) = (*dur, comp.clone());
            let (inc, out) = (incoming.clone(), outgoing.clone());
            let seq = sequence(cursor, dur, move |ctx| {
                let mut node = comp(ctx);
                if let Some(t) = &inc {
                    if ctx.frame < t.duration {
                        let p = t.easing.apply(ctx.frame as f32 / t.duration as f32);
                        node = t.presentation.apply(node, p, true, ctx);
                    }
                }
                if let Some(t) = &out {
                    let start = dur - t.duration;
                    if ctx.frame >= start {
                        let p = t.easing.apply((ctx.frame - start) as f32 / t.duration as f32);
                        node = t.presentation.apply(node, p, false, ctx);
                    }
                }
                node
            });
            nodes.push(match name {
                Some(n) => seq.named(n),
                None => seq,
            });
            cursor += dur;
            if let Some(t) = outgoing {
                pending = Some(t);
            }
        }
        crate::node::group(nodes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::draw;
    use std::collections::HashMap;
    use tiny_skia::{Pixmap, Transform};

    fn ctx(frame: i64) -> Ctx {
        Ctx { frame, global_frame: frame, fps: 30.0, width: 100, height: 50, duration: 100, props: Arc::new(HashMap::new()) }
    }

    fn render(n: &Node, f: i64) -> Pixmap {
        let mut pm = Pixmap::new(100, 50).unwrap();
        draw(n, &mut pm, Transform::identity(), 1.0, &ctx(f));
        pm
    }

    fn red(c: &Ctx) -> Node {
        crate::node::fill_frame(c, Color::rgb(255, 0, 0))
    }
    fn blue(c: &Ctx) -> Node {
        crate::node::fill_frame(c, Color::rgb(0, 0, 255))
    }

    #[test]
    fn total_subtracts_overlap() {
        let s = TransitionSeries::new().then(40, red).transition(Presentation::fade(), 10).then(30, blue);
        assert_eq!(s.total(), 60);
    }

    #[test]
    fn wipe_reveals_from_left() {
        let n = TransitionSeries::new().then(40, red).transition_with(Presentation::wipe(Direction::FromLeft), 10, Easing::Linear).then(30, blue).build();
        // Sebelum transisi: merah penuh. Pertengahan: kiri biru, kanan merah. Setelah: biru penuh.
        let p = render(&n, 10);
        assert_eq!(p.pixel(90, 25).unwrap().red(), 255);
        let p = render(&n, 35);
        assert_eq!(p.pixel(10, 25).unwrap().blue(), 255, "kiri sudah biru");
        assert_eq!(p.pixel(90, 25).unwrap().red(), 255, "kanan masih merah");
        let p = render(&n, 45);
        assert_eq!(p.pixel(90, 25).unwrap().blue(), 255);
    }

    #[test]
    fn flip_is_perspective_not_flat() {
        let n = TransitionSeries::new().then(40, red).transition_with(Presentation::flip(), 10, Easing::Linear).then(30, blue).build();
        // p = 0,3 → scene lama berputar ~54°: tepi kanan menjauh → lebih pendek dari tepi kiri.
        let p = render(&n, 33);
        let col_h = |x: u32| (0..50).filter(|&y| p.pixel(x, y).unwrap().alpha() > 128).count();
        let (left, right) = (col_h(36), col_h(62));
        assert!(left > right, "perspektif: kiri {left} harus lebih tinggi dari kanan {right}");
        assert!(right > 0);
        // p = 0,8 → scene baru (biru) terlihat.
        let p = render(&n, 38);
        assert_eq!(p.pixel(50, 25).unwrap().blue(), 255);
    }

    #[test]
    fn cube_shows_both_faces() {
        let n = TransitionSeries::new().then(40, red).transition_with(Presentation::cube(Direction::FromRight), 10, Easing::Linear).then(30, blue).build();
        let p = render(&n, 35);
        assert!(p.pixel(15, 25).unwrap().red() > 200, "sisi lama di kiri");
        assert!(p.pixel(85, 25).unwrap().blue() > 200, "sisi baru di kanan");
    }

    #[test]
    fn slide_moves_both_scenes() {
        let n = TransitionSeries::new().then(40, red).transition_with(Presentation::slide_from_right(), 10, Easing::Linear).then(30, blue).build();
        let p = render(&n, 35); // progres 0,5
        assert_eq!(p.pixel(20, 25).unwrap().red(), 255);
        assert_eq!(p.pixel(80, 25).unwrap().blue(), 255);
    }
}
