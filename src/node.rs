//! Scene tree: the nodes returned by components every frame.

use std::sync::Arc;
use tiny_skia::{Pixmap, Transform};

use crate::effects::{ColorMatrix, Effect, Rotate3d};
use crate::font::Font;
use crate::video::Video;
use crate::Ctx;

/// 8-bit RGBA colour (non-premultiplied).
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

    /// Parse `#rgb`, `#rrggbb`, or `#rrggbbaa`. Panics on a malformed value.
    /// Parse `#rgb`, `#rrggbb`, or `#rrggbbaa` (without panicking).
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
        let d = |i: usize, n: usize| u8::from_str_radix(&h[i..i + n], 16).unwrap_or_else(|_| panic!("invalid hex colour: {s}"));
        match h.len() {
            3 => Self::rgb(d(0, 1) * 17, d(1, 1) * 17, d(2, 1) * 17),
            6 => Self::rgb(d(0, 2), d(2, 2), d(4, 2)),
            8 => Self::rgba(d(0, 2), d(2, 2), d(4, 2), d(6, 2)),
            _ => panic!("invalid hex colour: {s}"),
        }
    }

    /// Multiply alpha by `f` (0..=1).
    pub fn with_alpha(self, f: f32) -> Self {
        Self { a: (self.a as f32 * f.clamp(0.0, 1.0)).round() as u8, ..self }
    }

    /// Mix two colours.
    pub fn mix(self, other: Color, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let l = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t).round() as u8;
        Self::rgba(l(self.r, other.r), l(self.g, other.g), l(self.b, other.b), l(self.a, other.a))
    }
}

/// How to colour shapes/text.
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

/// A component = a pure function from frame context to a node tree.
pub type Component = Arc<dyn Fn(&Ctx) -> Node + Send + Sync>;

/// Time mapping: outer context → context for the child (`None` = not rendered).
pub type TimeRemap = Arc<dyn Fn(&Ctx) -> Option<Ctx> + Send + Sync>;

#[derive(Clone, Debug)]
pub enum Shape {
    Rect { x: f32, y: f32, w: f32, h: f32, radius: f32 },
    Circle { cx: f32, cy: f32, r: f32 },
    Line { x1: f32, y1: f32, x2: f32, y2: f32 },
    Polygon(Vec<(f32, f32)>),
    /// Circular arc, angles in degrees (0 = 3 o'clock, clockwise).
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
    /// Show only the first N characters (typewriter effect).
    pub max_chars: Option<usize>,
    /// Maximum width; text wraps automatically (word wrap).
    pub max_width: Option<f32>,
    /// Outline drawn behind the fill (paint, width) — like `-webkit-text-stroke` with
    /// `paint-order: stroke`, so the full fill stays visible.
    pub stroke: Option<(Paint, f32)>,
}

/// A piece of [`rich_text`] with its own style; unset fields use the node's defaults.
#[derive(Clone, Default)]
pub struct Span {
    pub text: String,
    pub font: Option<Font>,
    pub size: Option<f32>,
    pub paint: Option<Paint>,
    pub stroke: Option<(Paint, f32)>,
}

/// A styled piece of text for [`rich_text`].
pub fn span(text: impl Into<String>) -> Span {
    Span { text: text.into(), ..Default::default() }
}

impl Span {
    pub fn font(mut self, f: &Font) -> Span {
        self.font = Some(f.clone());
        self
    }
    pub fn size(mut self, s: f32) -> Span {
        self.size = Some(s);
        self
    }
    pub fn fill(mut self, p: impl Into<Paint>) -> Span {
        self.paint = Some(p.into());
        self
    }
    pub fn stroke(mut self, p: impl Into<Paint>, width: f32) -> Span {
        self.stroke = Some((p.into(), width));
        self
    }
}

/// Text made of differently styled spans, laid out (and wrapped) as one paragraph.
#[derive(Clone)]
pub struct RichTextNode {
    pub spans: Vec<Span>,
    /// Defaults for spans that don't set their own.
    pub base: TextNode,
}

#[derive(Clone)]
pub struct VideoNode {
    pub video: Video,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    /// Skip the first N frames of the video.
    pub start_from: i64,
    pub playback_rate: f32,
    /// Loop the video when it ends.
    pub looped: bool,
    /// Volume of the video's own soundtrack (added to the render automatically).
    pub volume: f32,
    /// Leave the video's soundtrack out.
    pub muted: bool,
}

#[derive(Clone, Default)]
pub enum Node {
    #[default]
    Empty,
    Group { children: Vec<Node>, transform: Transform, opacity: f32 },
    Shape { shape: Shape, fill: Option<Paint>, stroke: Option<(Paint, f32)> },
    Text(TextNode),
    /// Several styled spans in one paragraph (see [`rich_text`]).
    RichText(RichTextNode),
    Image { pixmap: Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32 },
    /// SVG drawn as vectors into a box (see [`crate::images::svg`]).
    Svg { svg: crate::images::Svg, x: f32, y: f32, w: f32, h: f32 },
    /// Video frame that follows `ctx.frame` (like `<OffthreadVideo>`).
    Video(VideoNode),
    /// A subtree rendered to a separate layer and then given an effect (blur, shadow).
    Effect { child: Box<Node>, effect: Effect },
    /// Show `child` only inside the alpha area of `mask` (or outside it if `invert`).
    Mask { child: Box<Node>, mask: Box<Node>, invert: bool },
    /// Remap time for `component` (used by `loop_sequence` & `freeze`).
    Time { component: Component, remap: TimeRemap },
    /// Render `component` only in the range `[from, from + duration)`;
    /// frames inside start at 0 (like `<Sequence>` in Remotion).
    Sequence { from: i64, duration: Option<i64>, component: Component, name: Option<Arc<str>> },
    /// Render `component` several times across the shutter interval and average the
    /// result (like `<CameraMotionBlur>`).
    MotionBlur { component: Component, samples: u32, shutter: f32 },
    /// Rasterise `child` once into an offscreen `Pixmap` keyed by `key` and reuse it
    /// on subsequent frames with matching transform & opacity (great for static overlays/vignettes).
    Cached { key: Arc<str>, child: Box<Node> },
}

// ----------------------------------------------------------------------------
// Constructors
// ----------------------------------------------------------------------------

pub fn rect(x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Shape { shape: Shape::Rect { x, y, w, h, radius: 0.0 }, fill: Some(Color::WHITE.into()), stroke: None }
}

pub fn circle(cx: f32, cy: f32, r: f32) -> Node {
    Node::Shape { shape: Shape::Circle { cx, cy, r }, fill: Some(Color::WHITE.into()), stroke: None }
}

/// Line; default stroke is white, 2px.
pub fn line(x1: f32, y1: f32, x2: f32, y2: f32) -> Node {
    Node::Shape { shape: Shape::Line { x1, y1, x2, y2 }, fill: None, stroke: Some((Color::WHITE.into(), 2.0)) }
}

pub fn polygon(points: &[(f32, f32)]) -> Node {
    Node::Shape { shape: Shape::Polygon(points.to_vec()), fill: Some(Color::WHITE.into()), stroke: None }
}

/// Arc (good for progress rings); default stroke is white, 4px.
pub fn arc(cx: f32, cy: f32, r: f32, start_deg: f32, sweep_deg: f32) -> Node {
    Node::Shape { shape: Shape::Arc { cx, cy, r, start_deg, sweep_deg }, fill: None, stroke: Some((Color::WHITE.into(), 4.0)) }
}

pub fn path(p: tiny_skia::Path) -> Node {
    Node::Shape { shape: Shape::Path(p), fill: Some(Color::WHITE.into()), stroke: None }
}

/// Path from an SVG `d` attribute, e.g. `svg_path("M0 0 L100 0 L50 80 Z")`.
///
/// Panics if `d` is invalid (use [`crate::paths::parse_svg`] to handle errors).
pub fn svg_path(d: &str) -> Node {
    match crate::paths::parse_svg(d) {
        Ok(p) => path(p),
        Err(e) => panic!("{e}"),
    }
}

/// Text; default position (0,0), size 48, white.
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
        stroke: None,
    })
}

/// Mixed styles in one paragraph (bold words, colours, sizes, fonts), like nested `<span>`s.
/// Modifiers such as `.at()`, `.size()`, `.fill()`, `.align()`, `.wrap()` set the defaults.
///
/// ```
/// use rustmotion::prelude::*;
/// # let regular = Font::system_sans(false).unwrap();
/// # let bold = Font::system_sans(true).unwrap();
/// let n = rich_text([span("Made with "), span("Rust").font(&bold).fill(Color::hex("#f74c00"))], &regular)
///     .size(64.0).at(640.0, 300.0).align(Align::Center);
/// ```
pub fn rich_text(spans: impl IntoIterator<Item = Span>, font: &Font) -> Node {
    let Node::Text(base) = text("", font) else { unreachable!() };
    Node::RichText(RichTextNode { spans: spans.into_iter().collect(), base })
}

pub fn image(pixmap: &Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Image { pixmap: pixmap.clone(), x, y, w, h }
}

/// Draw `pixmap` filling the box `(x, y, w, h)` while preserving aspect ratio (like CSS `object-fit: cover`),
/// cropping any overflow cleanly to the box.
pub fn image_cover(pixmap: &Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32) -> Node {
    let (iw, ih) = (pixmap.width().max(1) as f32, pixmap.height().max(1) as f32);
    let scale = (w / iw).max(h / ih);
    let (dw, dh) = (iw * scale, ih * scale);
    let dx = x + (w - dw) * 0.5;
    let dy = y + (h - dh) * 0.5;
    let node = image(pixmap, dx, dy, dw, dh);
    if (dw - w).abs() < 0.5 && (dh - h).abs() < 0.5 {
        node
    } else {
        node.clip_rect(x, y, w, h, 0.0)
    }
}

/// Draw `pixmap` inside `(x, y, w, h)` while preserving aspect ratio (like CSS `object-fit: contain`),
/// centered with letterboxing/pillarboxing if aspect ratios differ.
pub fn image_contain(pixmap: &Arc<Pixmap>, x: f32, y: f32, w: f32, h: f32) -> Node {
    let (iw, ih) = (pixmap.width().max(1) as f32, pixmap.height().max(1) as f32);
    let scale = (w / iw).min(h / ih);
    let (dw, dh) = (iw * scale, ih * scale);
    image(pixmap, x + (w - dw) * 0.5, y + (h - dh) * 0.5, dw, dh)
}

/// Stack children vertically starting at `(x, y)` with `gap` pixels between each item's bounding box.
pub fn vstack(x: f32, y: f32, gap: f32, ctx: &Ctx, children: impl IntoIterator<Item = Node>) -> Node {
    let mut out = Vec::new();
    let mut cursor_y = y;
    for child in children {
        if let Some(b) = crate::render::bounds(&child, Transform::identity(), ctx) {
            out.push(child.translate(x - b.left(), cursor_y - b.top()));
            cursor_y += b.height() + gap;
        } else {
            out.push(child);
        }
    }
    group(out)
}

/// Stack children horizontally starting at `(x, y)` with `gap` pixels between each item's bounding box.
pub fn hstack(x: f32, y: f32, gap: f32, ctx: &Ctx, children: impl IntoIterator<Item = Node>) -> Node {
    let mut out = Vec::new();
    let mut cursor_x = x;
    for child in children {
        if let Some(b) = crate::render::bounds(&child, Transform::identity(), ctx) {
            out.push(child.translate(cursor_x - b.left(), y - b.top()));
            cursor_x += b.width() + gap;
        } else {
            out.push(child);
        }
    }
    group(out)
}

/// Center `node` inside the box `(x, y, w, h)` using its measured bounding box.
pub fn center_in(node: Node, x: f32, y: f32, w: f32, h: f32, ctx: &Ctx) -> Node {
    if let Some(b) = crate::render::bounds(&node, Transform::identity(), ctx) {
        let dx = x + (w - b.width()) * 0.5 - b.left();
        let dy = y + (h - b.height()) * 0.5 - b.top();
        node.translate(dx, dy)
    } else {
        node
    }
}

/// Translucent platform safe-zone overlay for visual QC (`--safe-zones`).
/// Shows Shorts/Reels/TikTok UI danger zones for vertical frames, or 5% title-safe
/// + YouTube end-screen card zones for landscape frames.
pub fn safe_zone_overlay(ctx: &Ctx) -> Node {
    let (w, h) = (ctx.width as f32, ctx.height as f32);
    let danger = Color::rgba(239, 68, 68, 70);
    let guide = Color::rgba(34, 197, 94, 170);
    if h > w {
        // Vertical 9:16 (Shorts / Reels / TikTok)
        let top_h = h * 0.12;
        let bot_h = h * 0.18;
        let right_w = w * 0.15;
        let right_y = h * 0.44;
        let right_h = h - bot_h - right_y;
        group([
            rect(0.0, 0.0, w, top_h).fill(danger),
            rect(0.0, h - bot_h, w, bot_h).fill(danger),
            rect(w - right_w, right_y, right_w, right_h).fill(danger),
            rect(w * 0.05, top_h, w * 0.80, h - top_h - bot_h).no_fill().stroke(guide, 2.0),
        ])
    } else {
        // Landscape 16:9 (YouTube title-safe + end-screen zones)
        let mx = w * 0.05;
        let my = h * 0.05;
        let card_w = w * 0.28;
        let card_h = h * 0.28;
        group([
            rect(mx, my, w - 2.0 * mx, h - 2.0 * my).no_fill().stroke(guide, 2.0),
            rect(mx, h - my - card_h, card_w, card_h).fill(danger),
            rect(w - mx - card_w, h - my - card_h, card_w, card_h).fill(danger),
        ])
    }
}

/// Video layer at (x, y) with size (w, h). The frame follows `ctx.frame`
/// of the nearest `Sequence`, so place it inside `sequence(...)` to delay its start.
pub fn video(v: &Video, x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Video(VideoNode { video: v.clone(), x, y, w, h, start_from: 0, playback_rate: 1.0, looped: false, volume: 1.0, muted: false })
}

/// Load a PNG from disk for use with [`image`].
pub fn load_png(path: impl AsRef<std::path::Path>) -> Result<Arc<Pixmap>, String> {
    let p = path.as_ref();
    Pixmap::load_png(p).map(Arc::new).map_err(|e| format!("failed to load {}: {e}", p.display()))
}

pub fn group(children: impl IntoIterator<Item = Node>) -> Node {
    Node::Group { children: children.into_iter().collect(), transform: Transform::identity(), opacity: 1.0 }
}

/// A rectangle the size of the canvas (like `<AbsoluteFill>`).
pub fn fill_frame(ctx: &Ctx, paint: impl Into<Paint>) -> Node {
    rect(0.0, 0.0, ctx.width as f32, ctx.height as f32).fill(paint)
}

/// Built-in smooth Ken Burns camera motion presets (matching Remotion `ShotCard` motion curves).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KenBurnsMotion {
    ZoomIn,
    ZoomOut,
    PanLeft,
    PanRight,
    PunchIn,
}

impl KenBurnsMotion {
    /// Parse from a case-insensitive string (`"zoomIn"`, `"zoom_out"`, `"pan-left"`, `"punchIn"`, ...).
    pub fn parse(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().replace(['-', '_'], "").as_str() {
            "zoomin" => Some(Self::ZoomIn),
            "zoomout" => Some(Self::ZoomOut),
            "panleft" => Some(Self::PanLeft),
            "panright" => Some(Self::PanRight),
            "punchin" => Some(Self::PunchIn),
            _ => None,
        }
    }
}

/// Full-frame cover-fitted image with smooth Ken Burns zoom and pan over `ctx.progress()`.
/// Pans from `(-pan_x/2, -pan_y/2)` to `(+pan_x/2, +pan_y/2)` while scaling from
/// `start_scale` to `end_scale` around the frame center.
pub fn ken_burns(pixmap: &Arc<Pixmap>, ctx: &Ctx, start_scale: f32, end_scale: f32, pan_x: f32, pan_y: f32) -> Node {
    let p = ctx.progress().clamp(0.0, 1.0);
    let (cx, cy) = ctx.center();
    let scale = start_scale + (end_scale - start_scale) * p;
    let tx = (p - 0.5) * pan_x;
    let ty = (p - 0.5) * pan_y;
    image_cover(pixmap, 0.0, 0.0, ctx.width as f32, ctx.height as f32)
        .translate(tx, ty)
        .scale_at(scale, cx, cy)
}

/// Full-frame cover-fitted image driven by a named [`KenBurnsMotion`] preset.
pub fn ken_burns_motion(pixmap: &Arc<Pixmap>, ctx: &Ctx, motion: KenBurnsMotion) -> Node {
    let p = ctx.progress().clamp(0.0, 1.0);
    let (cx, cy) = ctx.center();
    let (scale, tx, ty) = match motion {
        KenBurnsMotion::ZoomIn => (1.04 + 0.045 * p, 0.0, 0.0),
        KenBurnsMotion::ZoomOut => (1.085 - 0.045 * p, 0.0, 0.0),
        KenBurnsMotion::PanLeft => (1.075, 22.0 - 44.0 * p, 0.0),
        KenBurnsMotion::PanRight => (1.075, -22.0 + 44.0 * p, 0.0),
        KenBurnsMotion::PunchIn => {
            let lf = ctx.f().max(0.0);
            let punch = 1.0 - (1.0 / (1.0 + lf * 0.45));
            (1.035 + 0.04 * punch + 0.015 * p, 0.0, -5.0 * p)
        }
    };
    image_cover(pixmap, 0.0, 0.0, ctx.width as f32, ctx.height as f32)
        .translate(tx, ty)
        .scale_at(scale, cx, cy)
}

/// Full-frame crimson impact pulse (`#FF3B30`) over the first `frames` of a scene.
/// Returns an empty node once `ctx.f() >= frames`.
pub fn danger_flash(ctx: &Ctx, frames: f32, max_alpha: f32) -> Node {
    danger_flash_colored(ctx, Color::hex("#FF3B30"), frames, max_alpha)
}

/// Full-frame tinted impact flash over the first `frames` of a scene.
pub fn danger_flash_colored(ctx: &Ctx, color: Color, frames: f32, max_alpha: f32) -> Node {
    let lf = ctx.f();
    if frames <= 0.0 || lf < 0.0 || lf >= frames {
        return Node::Empty;
    }
    let alpha = (max_alpha * (1.0 - lf / frames)).clamp(0.0, 1.0);
    fill_frame(ctx, color.with_alpha(alpha))
}

/// Full-frame cinematic radial vignette (black, using the fast radial LUT path).
pub fn vignette(ctx: &Ctx, inner_alpha: f32, outer_alpha: f32) -> Node {
    let (cx, cy) = ctx.center();
    let radius = (cx * cx + cy * cy).sqrt() * 1.05;
    fill_frame(
        ctx,
        Paint::radial(
            (cx, cy),
            radius,
            &[
                (0.35, Color::BLACK.with_alpha(inner_alpha)),
                (1.0, Color::BLACK.with_alpha(outer_alpha)),
            ],
        ),
    )
}

/// `<Sequence from={from} durationInFrames={duration}>`
pub fn sequence(from: i64, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Sequence { from, duration: Some(duration), component: Arc::new(f), name: None }
}

/// Sequence with no end.
pub fn sequence_from(from: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Sequence { from, duration: None, component: Arc::new(f), name: None }
}

/// Camera motion blur (like `<CameraMotionBlur>`): `f` is rendered `samples` times between
/// `shutter_angle / 360` frames ago and now, and the results are averaged.
/// 180° is the film standard. Animate with `ctx.f()` / `ctx.time()` (they include the sub-frame).
///
/// ```
/// use rustmotion::prelude::*;
/// let n = motion_blur(10, 180.0, |ctx| circle(ctx.f() * 40.0, 360.0, 50.0));
/// ```
pub fn motion_blur(samples: u32, shutter_angle: f32, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::MotionBlur { component: Arc::new(f), samples: samples.clamp(1, 64), shutter: (shutter_angle / 360.0).clamp(0.0, 2.0) }
}

/// `<Loop durationInFrames times>`: repeat `f` every `duration` frames
/// (`times = None` = forever). Frames inside are always 0..duration.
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

/// `<Freeze frame>`: always show `f` at a fixed frame.
pub fn freeze(frame: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Node {
    Node::Time { component: Arc::new(f), remap: Arc::new(move |ctx: &Ctx| Some(Ctx { frame, ..ctx.clone() })) }
}

/// Interpolate colours through several points (like `interpolateColors()`), clamped.
///
/// ```
/// use rustmotion::prelude::*;
/// let c = interpolate_colors(5.0, &[0.0, 10.0], &[Color::BLACK, Color::WHITE]);
/// assert_eq!(c, Color::rgb(128, 128, 128));
/// ```
pub fn interpolate_colors(input: f32, input_range: &[f32], colors: &[Color]) -> Color {
    assert!(input_range.len() >= 2 && input_range.len() == colors.len(), "input_range and colors must have the same length (≥2)");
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

/// Builder for `<Series>`: sequences played one after another.
#[derive(Default)]
pub struct Series {
    cursor: i64,
    items: Vec<Node>,
}

impl Series {
    pub fn new() -> Self {
        Self::default()
    }
    /// Add a segment lasting `duration` frames.
    pub fn then(mut self, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        self.items.push(sequence(self.cursor, duration, f));
        self.cursor += duration;
        self
    }
    /// Like [`Series::then`], with a name shown in the Studio timeline.
    pub fn then_named(self, name: &str, duration: i64, f: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        let mut s = self.then(duration, f);
        if let Some(last) = s.items.pop() {
            s.items.push(last.named(name));
        }
        s
    }
    /// Shift the next segment (negative = overlap for transitions).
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
// Modifiers (builder chaining)
// ----------------------------------------------------------------------------

impl Node {
    fn wrap_group(self, transform: Transform, opacity: f32) -> Node {
        Node::Group { children: vec![self], transform, opacity }
    }

    /// Name a `Sequence` (shown in the Studio timeline).
    pub fn named(mut self, n: &str) -> Node {
        if let Node::Sequence { name, .. } = &mut self {
            *name = Some(Arc::from(n));
        }
        self
    }

    /// Fill of a shape or colour of text.
    pub fn fill(mut self, paint: impl Into<Paint>) -> Node {
        match &mut self {
            Node::Shape { fill, .. } => *fill = Some(paint.into()),
            Node::Text(t) => t.paint = paint.into(),
            Node::RichText(r) => r.base.paint = paint.into(),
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

    /// Outline of a shape — or of text (drawn behind the fill, like TikTok-style captions).
    pub fn stroke(mut self, paint: impl Into<Paint>, width: f32) -> Node {
        match &mut self {
            Node::Shape { stroke, .. } => *stroke = Some((paint.into(), width)),
            Node::Text(t) => t.stroke = Some((paint.into(), width)),
            Node::RichText(r) => r.base.stroke = Some((paint.into(), width)),
            _ => {}
        }
        self
    }

    /// Rounded corners for `rect`.
    /// Round the corners: rectangle, polygon, star, triangle.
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

    /// Trim a shape's outline to the progress range `[start, end]` (0..1), like trim path.
    pub fn trim(mut self, start: f32, end: f32) -> Node {
        if let Node::Shape { shape, .. } = &mut self {
            match crate::render::shape_path(shape).and_then(|p| crate::paths::trim_path(&p, start, end)) {
                Some(p) => *shape = Shape::Path(p),
                None => return Node::Empty,
            }
        }
        self
    }

    /// Draw the outline gradually up to progress `t` (like `evolvePath`).
    /// Works best with `.stroke(...)` and `.no_fill()`.
    pub fn evolve(self, t: f32) -> Node {
        self.trim(0.0, t)
    }

    // --- text ---
    pub fn at(mut self, x: f32, y: f32) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.x = x;
            t.y = y;
        }
        self
    }
    pub fn size(mut self, s: f32) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.size = s;
        }
        self
    }
    pub fn align(mut self, a: Align) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.align = a;
        }
        self
    }
    pub fn line_height(mut self, lh: f32) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.line_height = lh;
        }
        self
    }
    pub fn letter_spacing(mut self, ls: f32) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.letter_spacing = ls;
        }
        self
    }
    /// Wrap text automatically at `width`.
    pub fn wrap(mut self, width: f32) -> Node {
        let t = match &mut self {
            Node::Text(t) => Some(t),
            Node::RichText(r) => Some(&mut r.base),
            _ => None,
        };
        if let Some(t) = t {
            t.max_width = Some(width);
        }
        self
    }
    /// Set the font size so the widest line is exactly `width` wide (like `fitText()`).
    pub fn fit(mut self, width: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.size = t.font.fit_size(&t.text, width);
        }
        self
    }
    /// Like [`Node::fit`] but never exceeds `max_size`.
    pub fn fit_max(mut self, width: f32, max_size: f32) -> Node {
        if let Node::Text(t) = &mut self {
            t.size = t.font.fit_size(&t.text, width).min(max_size);
        }
        self
    }
    /// Typewriter effect: show only the first `n` characters.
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
    /// Volume of a video layer's soundtrack (1 = original).
    pub fn volume(mut self, v: f32) -> Node {
        if let Node::Video(n) = &mut self {
            n.volume = v.max(0.0);
        }
        self
    }
    /// Leave a video layer's soundtrack out of the render.
    pub fn muted(mut self) -> Node {
        if let Node::Video(n) = &mut self {
            n.muted = true;
        }
        self
    }

    // --- effects ---
    /// Gaussian blur (sigma in pixels, like CSS `blur()`).
    pub fn blur(self, sigma: f32) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Blur(sigma) }
    }
    /// Drop shadow that follows the node's alpha shape.
    pub fn shadow(self, color: Color, blur: f32, dx: f32, dy: f32) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Shadow { color, blur, dx, dy } }
    }
    // --- mask & clip ---
    /// Show the node only inside the area covered (alpha) by `mask`.
    pub fn mask(self, mask: Node) -> Node {
        Node::Mask { child: Box::new(self), mask: Box::new(mask), invert: false }
    }
    /// The opposite of [`Node::mask`]: hide the area covered by `mask`.
    pub fn mask_inverted(self, mask: Node) -> Node {
        Node::Mask { child: Box::new(self), mask: Box::new(mask), invert: true }
    }
    /// Clip to a rectangle (optionally rounded) — like `overflow: hidden` + `border-radius`.
    pub fn clip_rect(self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Node {
        self.mask(rect(x, y, w, h).radius(radius).fill(Color::BLACK))
    }
    pub fn clip_circle(self, cx: f32, cy: f32, r: f32) -> Node {
        self.mask(circle(cx, cy, r).fill(Color::BLACK))
    }
    pub fn clip_path(self, p: tiny_skia::Path) -> Node {
        self.mask(path(p).fill(Color::BLACK))
    }

    // --- colour filters & blend ---
    /// Apply a colour matrix; consecutive filters are fused into a single pass.
    pub fn color_matrix(self, m: ColorMatrix) -> Node {
        match self {
            Node::Effect { child, effect: Effect::ColorMatrix(prev) } => Node::Effect { child, effect: Effect::ColorMatrix(prev.then(m)) },
            other => Node::Effect { child: Box::new(other), effect: Effect::ColorMatrix(m) },
        }
    }
    /// CSS `brightness()`: 1 = original.
    pub fn brightness(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::brightness(v))
    }
    /// CSS `contrast()`: 1 = original.
    pub fn contrast(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::contrast(v))
    }
    /// CSS `saturate()`: 1 = original.
    pub fn saturate(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::saturate(v))
    }
    /// CSS `grayscale()`: 0 = original, 1 = black & white.
    pub fn grayscale(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::grayscale(v))
    }
    /// CSS `sepia()`: 0 = original.
    pub fn sepia(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::sepia(v))
    }
    /// CSS `hue-rotate()` in degrees.
    pub fn hue_rotate(self, deg: f32) -> Node {
        self.color_matrix(ColorMatrix::hue_rotate(deg))
    }
    /// CSS `invert()`: 0 = original.
    pub fn invert(self, v: f32) -> Node {
        self.color_matrix(ColorMatrix::invert(v))
    }
    /// CSS `mix-blend-mode` (multiply, screen, overlay, difference, ...).
    pub fn blend(self, mode: tiny_skia::BlendMode) -> Node {
        Node::Effect { child: Box::new(self), effect: Effect::Blend(mode) }
    }

    // --- 3D ---
    /// 3D rotation with a 1000px perspective around (cx, cy), like
    /// CSS `perspective(1000px) rotateX(rx) rotateY(ry)`.
    pub fn rotate_3d(self, rx: f32, ry: f32, cx: f32, cy: f32) -> Node {
        self.transform_3d(Rotate3d { rx, ry, cx, cy, perspective: 1000.0, tz: 0.0 })
    }
    /// Rotate around the Y axis (like a card flipped sideways).
    pub fn rotate_y_3d(self, deg: f32, cx: f32, cy: f32) -> Node {
        self.rotate_3d(0.0, deg, cx, cy)
    }
    /// Rotate around the X axis (like a board dropped backwards).
    pub fn rotate_x_3d(self, deg: f32, cx: f32, cy: f32) -> Node {
        self.rotate_3d(deg, 0.0, cx, cy)
    }
    /// Full 3D transform (perspective & Z shift are configurable).
    pub fn transform_3d(self, r: Rotate3d) -> Node {
        if r.rx == 0.0 && r.ry == 0.0 && r.tz == 0.0 {
            return self;
        }
        Node::Effect { child: Box::new(self), effect: Effect::Rotate3d(r) }
    }

    /// Glow (a shadow with no offset).
    pub fn glow(self, color: Color, blur: f32) -> Node {
        self.shadow(color, blur, 0.0, 0.0)
    }

    /// Cache this subtree's rasterised pixels under `key` so static elements (vignettes,
    /// watermarks, static cards) are rendered once and blitted on subsequent frames.
    pub fn cached(self, key: impl Into<Arc<str>>) -> Node {
        Node::Cached { key: key.into(), child: Box::new(self) }
    }

    // --- transform & opacity (applied in call order) ---
    pub fn translate(self, dx: f32, dy: f32) -> Node {
        self.wrap_group(Transform::from_translate(dx, dy), 1.0)
    }
    /// Scale relative to the point (cx, cy).
    pub fn scale_at(self, s: f32, cx: f32, cy: f32) -> Node {
        self.scale_xy_at(s, s, cx, cy)
    }
    pub fn scale_xy_at(self, sx: f32, sy: f32, cx: f32, cy: f32) -> Node {
        let t = Transform::from_translate(cx, cy).pre_scale(sx, sy).pre_translate(-cx, -cy);
        self.wrap_group(t, 1.0)
    }
    /// Rotation (degrees, clockwise) around the point (cx, cy).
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
