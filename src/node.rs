//! Pohon scene: node yang dikembalikan oleh komponen setiap frame.

use std::sync::Arc;
use tiny_skia::{Pixmap, Transform};

use crate::effects::{ColorMatrix, Effect, Rotate3d};
use crate::font::Font;
use crate::video::Video;
use crate::Ctx;

/// Warna RGBA 8-bit (tidak premultiplied).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const WHITE: Color = Color::rgb(255, 255, 255);
    pub const BLACK: Color = Color::rgb(0, 0, 0);
    pub const TRANSPARENT: Color = Color::rgba(0, 0, 0, 0);

    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }
    pub const fn rgba(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }

    /// Parse `#rgb`, `#rrggbb`, atau `#rrggbbaa`. Panik jika formatnya salah.
    /// Parse `#rgb`, `#rrggbb`, atau `#rrggbbaa` (tanpa panic).
    pub fn parse(s: &str) -> Option<Self> {
        let h = s.trim().strip_prefix('#').unwrap_or(s.trim());
        if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let d = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).ok();
        Some(match h.len() {
            3 => Self::rgb(d(0, 1)? * 17, d(1, 1)? * 17, d(2, 1)? * 17),
            6 => Self::rgb(d(0, 2)?, d(2, 2)?, d(4, 2)?),
            8 => Self::rgba(d(0, 2)?, d(2, 2)?, d(4, 2)?, d(6, 2)?),
            _ => return None,
        })
    }

    pub fn hex(s: &str) -> Self {
        let h = s.trim_start_matches('#');
        let d = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).unwrap_or_else(|_| panic!("warna hex tidak valid: {s}"));
        match h.len() {
            3 => Self::rgb(d(0, 1) * 17, d(1, 1) * 17, d(2, 1) * 17),
            6 => Self::rgb(d(0, 2), d(2, 2), d(4, 2)),
            8 => Self::rgba(d(0, 2), d(2, 2), d(4, 2), d(6, 2)),
            _ => panic!("warna hex tidak valid: {s}"),
        }
    }

    /// Kalikan alpha dengan `f` (0..=1).
    pub fn with_alpha(self, f: f32) -> Self {
        Self { a: (self.a as f32 * f.clamp(0.0, 1.0)).round() as u8, ..self }
    }

    /// Campur dua warna.
    pub fn mix(self, other: Color, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self::rgba(l(self.r, other.r), l(self.g, other.g), l(self.b, other.b), l(self.a, other.a))
    }
}

/// Cara mewarnai bentuk/teks.
#[derive(Clone, Debug)]
pub enum Paint {
    Solid(Color),
    Linear { start: (f32, f32), end: (f32, f32), stops: Vec<(f32, Color)> },
    Radial { center: (f32, f32), radius: f32, stops: Vec<(f32, Color)> },
}

impl From<Color> for Paint {
    fn from(c: Color) -> Self {
        Paint::Solid(c)
    }
}

impl Paint {
    pub fn linear(start: (f32, f32), end: (f32, f32), stops: &[(f32, Color)]) -> Self {
        Paint::Linear { start, end, stops: stops.to_vec() }
    }
    pub fn radial(center: (f32, f32), radius: f32, stops: &[(f32, Color)]) -> Self {
        Paint::Radial { center, radius, stops: stops.to_vec() }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Align {
    #[default]
    Left,
    Center,
    Right,
}

/// Komponen = fungsi murni dari konteks frame ke pohon node.
pub type Component = Arc<dyn Fn(&Ctx) -> Node + Send + Sync>;

/// Pemetaan waktu: konteks luar → konteks untuk anak (`None` = tidak dirender).
pub type TimeRemap = Arc<dyn Fn(&Ctx) -> Option<Ctx> + Send + Sync>;

#[derive(Clone, Debug)]
pub enum Shape {
    Rect { x: f32, y: f32, w: f32, h: f32, radius: f32 },
    Circle { cx: f32, cy: f32, r: f32 },
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
    Polygon(Vec<(f32, f32)>),
    /// Busur lingkaran, sudut dalam derajat (0 = arah jam 3, searah jarum jam).
    Arc { cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32 },
    Path(tiny_skia::Path),
}

#[derive(Clone)]
pub struct TextNode {
    pub text: String,
    pub font: Font,
    pub x: f32,
    pub y: f32,
    pub size: f32,
    pub paint: Paint,
    pub align: Align,
    pub line_height: f32,
    pub letter_spacing: f32,
    /// Tampilkan hanya N karakter pertama (efek mesin ketik).
    pub max_chars: Option<usize>,
    /// Lebar maksimum; teks otomatis turun baris (word wrap).
    pub max_width: Option<f32>,
}

#[derive(Clone)]
pub struct VideoNode {
    pub video: Video,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Lewati N frame pertama video.
    pub start_from: i64,
    pub playback_rate: f32,
    /// Ulangi video saat habis.
    pub looped: bool,
}

#[derive(Clone, Default)]
pub enum Node {
    #[default]
    Empty,
    Group { children: Vec<Node>, transform: Transform, opacity: f32 },
    Shape { shape: Shape, fill: Option<Paint>, stroke: Option<(Paint, f32)> },
    Text(TextNode),
    Image { pixmap: Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32 },
    /// Frame video yang mengikuti `ctx.frame` (seperti `<OffthreadVideo>`).
    Video(VideoNode),
    /// Subtree yang dirender ke layer terpisah lalu diberi efek (blur, shadow).
    Effect { child: Box<Node>, effect: Effect },
    /// Tampilkan `child` hanya di area alpha `mask` (atau di luarnya jika `invert`).
    Mask { child: Box<Node>, mask: Box<Node>, invert: bool },
    /// Petakan ulang waktu untuk `component` (dipakai `loop_sequence` & `freeze`).
    Time { component: Component, remap: TimeRemap },
    /// Render `component` hanya di rentang `[from, from + duration)`;
    /// frame di dalamnya dimulai dari 0 (seperti `<Sequence>` di Remotion).
    Sequence { from: i64, duration: Option<i64>, component: Component, name: Option<Arc<str>> },
}

// ----------------------------------------------------------------------------
// Konstruktor
// ----------------------------------------------------------------------------

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Shape { shape: Shape::Rect { x, y, w, h, radius: 0.0 }, fill: Some(Color::WHITE.into()), stroke: None }
}

pub fn circle(cx: f32, cy: f32, r: f32) -> Node {
    Node::Shape { shape: Shape::Circle { cx, cy, r }, fill: Some(Color::WHITE.into()), stroke: None }
}

/// Garis; default stroke putih 2px.
pub fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Node {
    Node::Shape { shape: Shape::Line { x1, y1, x2, y2 }, fill: None, stroke: Some((Color::WHITE.into(), 2.0)) }
}

pub fn polygon(points: &[(f32, f32)]) -> Node {
    Node::Shape { shape: Shape::Polygon(points.to_vec()), fill: Some(Color::WHITE.into()), stroke: None }
}

/// Busur (cocok untuk progress ring); default stroke putih 4px.
pub fn arc(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32) -> Node {
    Node::Shape { shape: Shape::Arc { cx, cy, r, start_deg, sweep_deg }, fill: None, stroke: Some((Color::WHITE.into(), 4.0)) }
}

pub fn path(p: tiny_skia::Path) -> Node {
    Node::Shape { shape: Shape::Path(p), fill: Some(Color::WHITE.into()), stroke: None }
}

/// Path dari atribut `d` SVG, mis. `svg_path("M0 0 L100 0 L50 80 Z")`.
///
/// Panic jika `d` tidak valid (pakai [`crate::paths::parse_svg`] untuk menangani error).
pub fn svg_path(d: &str) -> Node {
    match crate::paths::parse_svg(d) {
        Ok(p) => path(p),
        Err(e) => panic!("{e}"),
    }
}

/// Teks; posisi default (0,0), ukuran 48, putih.
pub fn text(s: impl Into<String>, font: &Font) -> Node {
    Node::Text(TextNode {
        text: s.into(),
        font: font.clone(),
        x: 0.0,
        y: 0.0,
        size: 48.0,
        paint: Color::WHITE.into(),
        align: Align::Left,
        line_height: 1.2,
        letter_spacing: 0.0,
        max_chars: None,
        max_width: None,
    })
}

pub fn image(pixmap: &Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Image { pixmap: pixmap.clone(), x, y, w, h }
}

/// Layer video di posisi (x, y) dengan ukuran (w, h). Frame mengikuti `ctx.frame`
/// dari `Sequence` terdekat, jadi taruh di dalam `sequence(...)` untuk menunda mulainya.
pub fn video(v: &Video, x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Video(VideoNode { video: v.clone(), x, y, w, h, start_from: 0, playback_rate: 1.0, looped: false })
}

/// Muat PNG dari disk untuk dipakai dengan [`image`].
pub fn load_png(path: impl AsRef<std::path::Path>) -> Result<Arc<Pixmap>, String> {
    let p = path.as_ref();
    Pixmap::load_png(p).map(Arc::new).map_err(|e| format!("gagal memuat {}: {e}", p.display()))
}

pub fn group(children: impl IntoIterator<Item = Node>) -> Node {
    Node::Group { children: children.into_iter().collect(), transform: Transform::identity(), opacity: 1.0 }
}

/// Persegi panjang seukuran kanvas (seperti `<AbsoluteFill>`).
pub fn fill_frame(ctx: &Ctx, paint: impl Into<Paint>) -> Node {
    rect(0.0, 0.0, ctx.width as f32, ctx.height as f32).fill(paint)
}

/// `<Sequence from={from} durationInFrames={duration}>`
pub fn sequence(from: i64, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Sequence { from, duration: Some(duration), component: Arc::new(f), name: None }
}

/// Sequence tanpa batas akhir.
pub fn sequence_from(from: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Sequence { from, duration: None, component: Arc::new(f), name: None }
}

/// `<Loop durationInFrames times>`: ulangi `f` setiap `duration` frame
/// (`times = None` = tanpa henti). Frame di dalamnya selalu 0..duration.
pub fn loop_sequence(duration: i64, times: Option<usize>, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    let duration = duration.max(1);
    Node::Time {
        component: Arc::new(f),
        remap: Arc::new(move |ctx: &Ctx| {
            if ctx.frame < 0 || times.is_some_and(|t| ctx.frame >= duration * t as i64) {
                return None;
            }
            Some(Ctx { frame: ctx.frame.rem_euclid(duration), duration, ..ctx.clone() })
        }),
    }
}

/// `<Freeze frame>`: tampilkan `f` selalu pada frame tertentu.
pub fn freeze(frame: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Time { component: Arc::new(f), remap: Arc::new(move |ctx: &Ctx| Some(Ctx { frame, ..ctx.clone() })) }
}

/// Interpolasi warna lewat beberapa titik (seperti `interpolateColors()`), di-clamp.
///
/// ```
/// use rustmotion::prelude::*;
/// let c = interpolate_colors(5.0, &[0.0, 10.0], &[Color::BLACK, Color::WHITE]);
/// assert_eq!(c, Color::rgb(128, 128, 128));
/// ```
pub fn interpolate_colors(input: f32, input_range: &[f32], colors: &[Color]) -> Color {
    assert!(input_range.len() >= 2 && input_range.len() == colors.len(), "input_range dan colors harus sama panjang (≥2)");
    if input <= input_range[0] {
        return colors[0];
    }
    for i in 0..input_range.len() - 1 {
        if input <= input_range[i + 1] {
            let t = (input - input_range[i]) / (input_range[i + 1] - input_range[i]);
            return colors[i].mix(colors[i + 1], t);
        }
    }
    *colors.last().unwrap()
}

/// Builder untuk `<Series>`: sequence yang diputar berurutan.
#[derive(Default)]
pub struct Series {
    cursor: i64,
    items: Vec<Node>,
}

impl Series {
    pub fn new() -> Self {
        Self::default()
    }
    /// Tambah segmen berdurasi `duration` frame.
    pub fn then(mut self, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        self.items.push(sequence(self.cursor, duration, f));
        self.cursor += duration;
        self
    }
    /// Seperti [`Series::then`], dengan nama yang tampil di timeline Studio.
    pub fn then_named(self, name: &str, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        let mut s = self.then(duration, f);
        if let Some(last) = s.items.pop() {
            s.items.push(last.named(name));
        }
        s
    }
    /// Geser segmen berikutnya (negatif = overlap untuk transisi).
    pub fn offset(mut self, frames: i64) -> Self {
        self.cursor += frames;
        self
    }
    pub fn total(&self) -> i64 {
        self.cursor
    }
    pub fn build(self) -> Node {
        group(self.items)
    }
}

// ----------------------------------------------------------------------------
// Modifier (builder chaining)
// ----------------------------------------------------------------------------

impl Node {
    fn wrap_group(self, transform: Transform, opacity: f32) -> Node {
        Node::Group { children: vec![self], transform, opacity }
    }

    /// Beri nama `Sequence` (tampil di timeline Studio).
    pub fn named(mut self, n: &str) -> Node {
        if let Node::Sequence { name, .. } = &mut self {
            *name = Some(Arc::from(n));
        }
        self
    }

    /// Isi bentuk atau warna teks.
    pub fn fill(mut self, paint: impl Into<Paint>) -> Node {
        match &mut self {
            Node::Shape { fill, .. } => *fill = Some(paint.into()),
            Node::Text(t) => t.paint = paint.into(),
            _ => {}
        }
        self
    }

    pub fn no_fill(mut self) -> Node {
        if let Node::Shape { fill, .. } = &mut self {
            *fill = None;
        }
        self
    }

    pub fn stroke(mut self, paint: impl Into<Paint>, width: f32) -> Node {
        if let Node::Shape { stroke, .. } = &mut self {
            *stroke = Some((paint.into(), width));
        }
        self
    }

    /// Sudut membulat untuk `rect`.
    /// Bulatkan sudut: persegi panjang, polygon, bintang, segitiga.
    pub fn radius(mut self, r: f32) -> Node {
        if let Node::Shape { shape, .. } = &mut self {
            match shape {
                Shape::Rect { radius, .. } => *radius = r,
                Shape::Polygon(pts) => {
                    if let Some(p) = crate::shapes::rounded_polygon(pts, r) {
                        *shape = Shape::Path(p);
                    }
                }
                _ => {}
            }
        }
        self
    }

    /// Potong outline shape ke rentang progres `[start, end]` (0..1), seperti trim path.
    pub fn trim(mut self, start: f32, end: f32) -> Node {
        if let Node::Shape { shape, .. } = &mut self {
            match crate::render::shape_path(shape).and_then(|p| crate::paths::trim_path(&p, start, end)) {
                Some(p) => *shape = Shape::Path(p),
                None => return Node::Empty,
            }
        }
        self
    }

    /// Gambar outline secara bertahap sampai progres `t` (seperti `evolvePath`).
    /// Paling cocok dengan `.stroke(...)` dan `.no_fill()`.
    pub fn evolve(self, t: f32) -> Node {
        self.trim(0.0, t)
    }

    // --- teks ---
    pub fn at(mut self, x: f32, y: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.x = x;
            t.y = y;
        }
        self
    }
    pub fn size(mut self, s: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.size = s;
        }
        self
    }
    pub fn align(mut self, a: Align) -> Node {
        if let Node::Text(t) = &mut self {
            t.align = a;
        }
        self
    }
    pub fn line_height(mut self, lh: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.line_height = lh;
        }
        self
    }
    pub fn letter_spacing(mut self, ls: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.letter_spacing = ls;
        }
        self
    }
    /// Teks otomatis turun baris pada lebar `width`.
    pub fn wrap(mut self, width: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.max_width = Some(width);
        }
        self
    }
    /// Atur ukuran font agar baris terlebar pas selebar `width` (seperti `fitText()`).
    pub fn fit(mut self, width: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.size = t.font.fit_size(&t.text, width);
        }
        self
    }
    /// Seperti [`Node::fit`] tapi tidak melebihi `max_size`.
    pub fn fit_max(mut self, width: f32, max_size: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.size = t.font.fit_size(&t.text, width).min(max_size);
        }
        self
    }
    /// Efek mesin ketik: tampilkan hanya `n` karakter pertama.
    pub fn max_chars(mut self, n: usize) -> Node {
        if let Node::Text(t) = &mut self {
            t.max_chars = Some(n);
        }
        self
    }

    // --- video ---
    pub fn start_from(mut self, frames: i64) -> Node {
        if let Node::Video(v) = &mut self {
            v.start_from = frames;
        }
        self
    }
    pub fn playback_rate(mut self, r: f32) -> Node {
        if let Node::Video(v) = &mut self {
            v.playback_rate = r;
        }
        self
    }
    pub fn looped(mut self) -> Node {
        if let Node::Video(v) = &mut self {
            v.looped = true;
        }
        self
    }

    // --- efek ---
    /// Blur gaussian (sigma dalam piksel, seperti CSS `blur()`).
    pub fn blur(self, sigma: f32) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Blur(sigma) }
    }
    /// Drop shadow mengikuti bentuk alpha node.
    pub fn shadow(self, color: Color, blur: f32, dx: f32, dy: f32) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Shadow { color, blur, dx, dy } }
    }
    // --- mask & clip ---
    /// Tampilkan node hanya di area yang tertutup (alpha) `mask`.
    pub fn mask(self, mask: Node) -> Node {
        Node::Mask { child: Box::new(self), mask: Box::new(mask), invert: false }
    }
    /// Kebalikan [`Node::mask`]: sembunyikan area yang tertutup `mask`.
    pub fn mask_inverted(self, mask: Node) -> Node {
        Node::Mask { child: Box::new(self), mask: Box::new(mask), invert: true }
    }
    /// Potong ke persegi (bisa membulat) — seperti `overflow: hidden` + `border-radius`.
    pub fn clip_rect(self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Node {
        self.mask(rect(x, y, w, h).radius(radius).fill(Color::BLACK))
    }
    pub fn clip_circle(self, cx: f32, cy: f32, r: f32) -> Node {
        self.mask(circle(cx, cy, r).fill(Color::BLACK))
    }
    pub fn clip_path(self, p: tiny_skia::Path) -> Node {
        self.mask(path(p).fill(Color::BLACK))
    }

    // --- filter warna & blend ---
    /// Terapkan matriks warna; filter berurutan digabung jadi satu pass.
    pub fn color_matrix(self, m: ColorMatrix) -> Node {
        match self {
            Node::Effect { child, effect: Effect::ColorMatrix(prev) } => Node::Effect { child, effect: Effect::ColorMatrix(prev.then(m)) },
            other => Node::Effect { child: Box::new(other), effect: Effect::ColorMatrix(m) },
        }
    }
    /// CSS `brightness()`: 1 = asli.
    pub fn brightness(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::brightness(v))
    }
    /// CSS `contrast()`: 1 = asli.
    pub fn contrast(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::contrast(v))
    }
    /// CSS `saturate()`: 1 = asli.
    pub fn saturate(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::saturate(v))
    }
    /// CSS `grayscale()`: 0 = asli, 1 = hitam-putih.
    pub fn grayscale(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::grayscale(v))
    }
    /// CSS `sepia()`: 0 = asli.
    pub fn sepia(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::sepia(v))
    }
    /// CSS `hue-rotate()` dalam derajat.
    pub fn hue_rotate(self, deg: f32) -> Node {
        self.color_matrix(ColorMatrix::hue_rotate(deg))
    }
    /// CSS `invert()`: 0 = asli.
    pub fn invert(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::invert(v))
    }
    /// CSS `mix-blend-mode` (multiply, screen, overlay, difference, ...).
    pub fn blend(self, mode: tiny_skia::BlendMode) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Blend(mode) }
    }

    // --- 3D ---
    /// Rotasi 3D dengan perspektif 1000px di sekitar (cx, cy), seperti
    /// CSS `perspective(1000px) rotateX(rx) rotateY(ry)`.
    pub fn rotate_3d(self, rx: f32, ry: f32, cx: f32, cy: f32) -> Node {
        self.transform_3d(Rotate3d { rx, ry, cx, cy, perspective: 1000.0, tz: 0.0 })
    }
    /// Putar mengelilingi sumbu Y (seperti kartu yang dibalik ke samping).
    pub fn rotate_y_3d(self, deg: f32, cx: f32, cy: f32) -> Node {
        self.rotate_3d(0.0, deg, cx, cy)
    }
    /// Putar mengelilingi sumbu X (seperti papan yang dijatuhkan ke belakang).
    pub fn rotate_x_3d(self, deg: f32, cx: f32, cy: f32) -> Node {
        self.rotate_3d(deg, 0.0, cx, cy)
    }
    /// Transformasi 3D lengkap (perspektif & geser Z bisa diatur).
    pub fn transform_3d(self, r: Rotate3d) -> Node {
        if r.rx == 0.0 && r.ry == 0.0 && r.tz == 0.0 {
            return self;
        }
        Node::Effect { child: Box::new(self), effect: Effect::Rotate3d(r) }
    }

    /// Pendaran (shadow tanpa offset).
    pub fn glow(self, color: Color, blur: f32) -> Node {
        self.shadow(color, blur, 0.0, 0.0)
    }

    // --- transform & opacity (diterapkan sesuai urutan pemanggilan) ---
    pub fn translate(self, dx: f32, dy: f32) -> Node {
        self.wrap_group(Transform::from_translate(dx, dy), 1.0)
    }
    /// Skala relatif terhadap titik (cx, cy).
    pub fn scale_at(self, s: f32, cx: f32, cy: f32) -> Node {
        self.scale_xy_at(s, s, cx, cy)
    }
    pub fn scale_xy_at(self, sx: f32, sy: f32, cx: f32, cy: f32) -> Node {
        let t = Transform::from_translate(cx, cy).pre_scale(sx, sy).pre_translate(-cx, -cy);
        self.wrap_group(t, 1.0)
    }
    /// Rotasi (derajat, searah jarum jam) terhadap titik (cx, cy).
    pub fn rotate_at(self, deg: f32, cx: f32, cy: f32) -> Node {
        self.wrap_group(Transform::from_rotate_at(deg, cx, cy), 1.0)
    }
    pub fn transform(self, t: Transform) -> Node {
        self.wrap_group(t, 1.0)
    }
    pub fn opacity(self, o: f32) -> Node {
        self.wrap_group(Transform::identity(), o.clamp(0.0, 1.0))
    }
}

impl<const N: usize> From<[Node; N]> for Node {
    fn from(v: [Node; N]) -> Self {
        group(v)
    }
}

impl From<Vec<Node>> for Node {
    fn from(v: Vec<Node>) -> Self {
        group(v)
    }
}
