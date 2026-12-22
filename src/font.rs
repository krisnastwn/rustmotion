//! Fonts, text shaping (kerning, ligatures, RTL/bidi), and font fallback chains.
//!
//! Shaping uses `rustybuzz` (a HarfBuzz port); bidi ordering uses `unicode-bidi`.
//! Text is split into direction runs (LTR/RTL), then per font that has the glyphs.

use std::sync::Arc;

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use rustybuzz::ttf_parser::{self, colr, GlyphId, OutlineBuilder, RasterImageFormat, RgbaColor};
use tiny_skia::Pixmap;
use rustybuzz::{Direction, UnicodeBuffer};
use tiny_skia::{Path, PathBuilder};
use unicode_bidi::BidiInfo;

use crate::node::{Align, Color};

/// A positioned coloured glyph image (bitmap emoji).
#[derive(Clone)]
pub struct GlyphImage {
    pub pixmap: Arc<Pixmap>,
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

/// Result of text layout: plain outlines + coloured glyphs.
#[derive(Clone, Default)]
pub struct TextLayout {
    /// Plain outline glyphs (coloured with the text paint).
    pub path: Option<Path>,
    /// Coloured bitmap glyphs (CBDT/sbix — Noto Color Emoji, Apple Color Emoji).
    pub images: Vec<GlyphImage>,
    /// Coloured vector glyph layers (COLR — e.g. Segoe UI Emoji).
    pub layers: Vec<(Path, Color)>,
}

impl TextLayout {
    /// Bounding box (local coordinates).
    pub fn bounds(&self) -> Option<tiny_skia::Rect> {
        let mut r: Option<(f32, f32, f32, f32)> = None;
        let mut add = |l: f32, t: f32, rr: f32, b: f32| {
            r = Some(match r {
                None => (l, t, rr, b),
                Some((a, bb, c, d)) => (a.min(l), bb.min(t), c.max(rr), d.max(b)),
            })
        };
        if let Some(p) = &self.path {
            let b = p.bounds();
            add(b.left(), b.top(), b.right(), b.bottom());
        }
        for i in &self.images {
            add(i.x, i.y, i.x + i.w, i.y + i.h);
        }
        for (p, _) in &self.layers {
            let b = p.bounds();
            add(b.left(), b.top(), b.right(), b.bottom());
        }
        let (l, t, rr, b) = r?;
        tiny_skia::Rect::from_ltrb(l, t, rr.max(l + 1.0), b.max(t + 1.0))
    }
}

/// Decode a glyph PNG only once (global cache).
fn raster_glyph(face: &ttf_parser::Face, key: usize, gid: GlyphId, ppem: u16) -> Option<(Arc<Pixmap>, f32, f32, f32, f32, u16)> {
    type Entry = Option<(Arc<Pixmap>, f32, f32, f32, f32, u16)>;
    static CACHE: OnceLock<Mutex<HashMap<(usize, u16, u16), Entry>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok()?.get(&(key, gid.0, ppem)) {
        return v.clone();
    }
    let v = face.glyph_raster_image(gid, ppem).and_then(|img| {
        if img.format != RasterImageFormat::PNG {
            return None;
        }
        let pm = Pixmap::decode_png(img.data).ok()?;
        Some((Arc::new(pm), img.x as f32, img.y as f32, img.width as f32, img.height as f32, img.pixels_per_em))
    });
    cache.lock().ok()?.insert((key, gid.0, ppem), v.clone());
    v
}

/// Simple COLR painter: every layer = (clipped outline, colour).
/// COLRv0 (solid colour layers) is exact; COLRv1 gradients are approximated by the average of their stops.
struct ColrPainter<'f, 'a> {
    face: &'f ttf_parser::Face<'a>,
    base: tiny_skia::Transform,
    stack: Vec<tiny_skia::Transform>,
    current: Option<Path>,
    clips: Vec<Option<Path>>,
    out: Vec<(Path, Color)>,
}

impl ColrPainter<'_, '_> {
    fn ts(&self) -> tiny_skia::Transform {
        self.stack.last().copied().unwrap_or(self.base)
    }
    fn avg(stops: impl Iterator<Item = colr::ColorStop>) -> Color {
        let (mut r, mut g, mut b, mut a, mut n) = (0u32, 0u32, 0u32, 0u32, 0u32);
        for s in stops {
            r += s.color.red as u32;
            g += s.color.green as u32;
            b += s.color.blue as u32;
            a += s.color.alpha as u32;
            n += 1;
        }
        let n = n.max(1);
        Color::rgba((r / n) as u8, (g / n) as u8, (b / n) as u8, (a / n) as u8)
    }
}

impl<'a> colr::Painter<'a> for ColrPainter<'_, 'a> {
    fn outline_glyph(&mut self, glyph_id: GlyphId) {
        let mut pb = PathBuilder::new();
        let mut b = Builder { pb: &mut pb, ox: 0.0, oy: 0.0, s: 1.0 };
        self.face.outline_glyph(glyph_id, &mut b);
        // Font coordinates (y up) → active transform.
        self.current = pb.finish().and_then(|p| p.transform(self.ts().pre_scale(1.0, -1.0)));
    }
    fn paint(&mut self, paint: colr::Paint<'a>) {
        let color = match paint {
            colr::Paint::Solid(c) => Color::rgba(c.red, c.green, c.blue, c.alpha),
            colr::Paint::LinearGradient(g) => Self::avg(g.stops(0, &[])),
            colr::Paint::RadialGradient(g) => Self::avg(g.stops(0, &[])),
            colr::Paint::SweepGradient(g) => Self::avg(g.stops(0, &[])),
        };
        let shape = self.clips.iter().rev().find_map(|c| c.clone()).or_else(|| self.current.clone());
        if let Some(p) = shape {
            self.out.push((p, color));
        }
    }
    fn push_clip(&mut self) {
        self.clips.push(self.current.clone());
    }
    fn push_clip_box(&mut self, _clipbox: colr::ClipBox) {
        self.clips.push(None);
    }
    fn pop_clip(&mut self) {
        self.clips.pop();
    }
    fn push_layer(&mut self, _mode: colr::CompositeMode) {}
    fn pop_layer(&mut self) {}
    fn push_transform(&mut self, t: ttf_parser::Transform) {
        let m = tiny_skia::Transform::from_row(t.a, t.b, t.c, t.d, t.e, t.f);
        // COLR transforms live in font space (y up): flip → apply → flip back.
        let flip = tiny_skia::Transform::from_scale(1.0, -1.0);
        let local = flip.pre_concat(m).pre_concat(flip);
        let next = self.ts().pre_concat(local);
        self.stack.push(next);
    }
    fn pop_transform(&mut self) {
        self.stack.pop();
    }
}

/// TrueType/OpenType font, optionally with backup fonts (fallback).
/// Cheap to clone (it holds `Arc`s).
#[derive(Clone)]
pub struct Font {
    faces: Arc<Vec<Arc<Vec<u8>>>>,
    /// Variable-font axis settings, e.g. `wght` = 650.
    variations: Arc<Vec<rustybuzz::Variation>>,
    /// Load the system colour emoji font lazily on first emoji encounter (avoids
    /// reading 180+ MB emoji font collections at startup for text-only videos).
    lazy_emoji: bool,
}

/// One axis of a variable font.
#[derive(Clone, Debug, PartialEq)]
pub struct FontAxis {
    /// 4-letter tag, e.g. `wght`, `wdth`, `slnt`, `opsz`.
    pub tag: String,
    pub min: f32,
    pub default: f32,
    pub max: f32,
}

/// A single shaped glyph, already in pixels.
#[derive(Clone, Copy, Debug)]
pub struct PositionedGlyph {
    pub face: usize,
    pub glyph: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
}

fn registered() -> &'static Mutex<Vec<Arc<Vec<u8>>>> {
    static R: OnceLock<Mutex<Vec<Arc<Vec<u8>>>>> = OnceLock::new();
    R.get_or_init(Default::default)
}

const REGULAR: &[&str] = &[
    "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/System/Library/Fonts/Supplemental/Arial.ttf",
    "/Library/Fonts/Arial.ttf",
    "C:\\Windows\\Fonts\\arial.ttf",
];
const BOLD: &[&str] = &[
    "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
    "/Library/Fonts/Arial Bold.ttf",
    "C:\\Windows\\Fonts\\arialbd.ttf",
];
/// Font with wide Unicode coverage (Arabic, Hebrew, Greek, Cyrillic, symbols).
const WIDE: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "C:\\Windows\\Fonts\\seguisym.ttf",
];
/// Colour emoji font.
const EMOJI: &[&str] = &[
    "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
    "/usr/share/fonts/noto/NotoColorEmoji.ttf",
    "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
    "/System/Library/Fonts/Apple Color Emoji.ttc",
    "C:\\Windows\\Fonts\\seguiemj.ttf",
];
const WIDE_BOLD: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
];

/// Global bounded cache for origin-relative `(0, 0)` text layouts so repeated frames
/// (and moving/translating text!) skip rustybuzz shaping & glyph outline reconstruction.
#[derive(Clone, PartialEq, Eq, Hash)]
struct TextCacheKey {
    primary_ptr: usize,
    face_count: usize,
    var_bits: Vec<(u32, u32)>,
    text: String,
    size: u32,
    align: u8,
    line_height: u32,
    letter_spacing: u32,
    max_width: Option<u32>,
}

fn text_layout_cache() -> &'static Mutex<HashMap<TextCacheKey, Arc<TextLayout>>> {
    static CACHE: OnceLock<Mutex<HashMap<TextCacheKey, Arc<TextLayout>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn font_file_cache() -> &'static Mutex<HashMap<std::path::PathBuf, Arc<Vec<u8>>>> {
    static CACHE: OnceLock<Mutex<HashMap<std::path::PathBuf, Arc<Vec<u8>>>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

fn cached_system_emoji() -> Option<Arc<Vec<u8>>> {
    static EMOJI_DATA: OnceLock<Option<Arc<Vec<u8>>>> = OnceLock::new();
    EMOJI_DATA
        .get_or_init(|| Font::emoji().ok().and_then(|f| f.faces.first().cloned()))
        .clone()
}

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, String> {
        rustybuzz::Face::from_slice(&data, 0).ok_or("invalid font")?;
        Ok(Self { faces: Arc::new(vec![Arc::new(data)]), variations: Arc::new(Vec::new()), lazy_emoji: false })
    }

    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let p = path.as_ref();
        if let Some(cached) = font_file_cache().lock().ok().and_then(|c| c.get(p).cloned()) {
            return Ok(Self { faces: Arc::new(vec![cached]), variations: Arc::new(Vec::new()), lazy_emoji: false });
        }
        let data = std::fs::read(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
        rustybuzz::Face::from_slice(&data, 0).ok_or_else(|| format!("{}: invalid font", p.display()))?;
        let arc = Arc::new(data);
        if let Ok(mut c) = font_file_cache().lock() {
            c.insert(p.to_path_buf(), arc.clone());
        }
        Ok(Self { faces: Arc::new(vec![arc]), variations: Arc::new(Vec::new()), lazy_emoji: false })
    }

    /// Register font data to use when no system font is found — e.g. in the browser
    /// (WebAssembly player), where there are no font files. The first registered font is
    /// the default; the others are its fallbacks.
    pub fn register(data: Vec<u8>) -> Result<(), String> {
        rustybuzz::Face::from_slice(&data, 0).ok_or("invalid font")?;
        registered().lock().map_err(|e| e.to_string())?.push(Arc::new(data));
        Ok(())
    }

    /// All registered fonts as one font with fallbacks (see [`Font::register`]).
    pub fn registered() -> Result<Self, String> {
        let faces = registered().lock().map_err(|e| e.to_string())?.clone();
        if faces.is_empty() {
            return Err("no system font found and none registered (Font::register)".into());
        }
        Ok(Self { faces: Arc::new(faces), variations: Arc::new(Vec::new()), lazy_emoji: false })
    }

    /// Try several paths in order; use the first that succeeds.
    pub fn find(paths: &[&str]) -> Result<Self, String> {
        paths
            .iter()
            .find_map(|p| Self::load(p).ok())
            .ok_or_else(|| format!("no font found among: {paths:?}"))
    }

    /// Add a backup font for characters missing from this font.
    pub fn fallback(&self, other: &Font) -> Font {
        let mut v = (*self.faces).clone();
        for f in other.faces.iter() {
            if !v.iter().any(|x| Arc::ptr_eq(x, f)) {
                v.push(f.clone());
            }
        }
        Font { faces: Arc::new(v), variations: self.variations.clone(), lazy_emoji: self.lazy_emoji || other.lazy_emoji }
    }

    /// Set a variable-font axis (e.g. `"wght"`, `"wdth"`, `"slnt"`), like CSS `font-variation-settings`.
    /// Values are clamped to the axis range by the font; unknown axes are ignored.
    ///
    /// ```no_run
    /// # use rustmotion::prelude::*;
    /// let inter = Font::load("InterVariable.ttf").unwrap();
    /// let semi_bold = inter.variation("wght", 600.0);
    /// ```
    pub fn variation(&self, axis: &str, value: f32) -> Font {
        let tag = rustybuzz::ttf_parser::Tag::from_bytes_lossy(axis.as_bytes());
        let mut v: Vec<rustybuzz::Variation> = self.variations.iter().filter(|x| x.tag != tag).copied().collect();
        v.push(rustybuzz::Variation { tag, value });
        Font { faces: self.faces.clone(), variations: Arc::new(v), lazy_emoji: self.lazy_emoji }
    }

    /// Shortcut for `variation("wght", w)` — CSS `font-weight` on a variable font.
    pub fn weight(&self, w: f32) -> Font {
        self.variation("wght", w)
    }

    /// The variation axes of the primary font (empty for a static font).
    pub fn axes(&self) -> Vec<FontAxis> {
        let f = rustybuzz::ttf_parser::Face::parse(&self.faces[0], 0).expect("font was validated at load time");
        f.variation_axes()
            .into_iter()
            .map(|a| FontAxis { tag: String::from_utf8_lossy(&a.tag.to_bytes()).into_owned(), min: a.min_value, default: a.def_value, max: a.max_value })
            .collect()
    }

    /// Distance from the top of a line box to the baseline at `size`.
    pub fn ascender(&self, size: f32) -> f32 {
        let f = self.face(0);
        f.ascender() as f32 * size / f.units_per_em() as f32
    }

    /// The system's default sans-serif font, automatically given a wide-coverage fallback
    /// (so Arabic/Hebrew/etc. still render). Can be overridden with the env var `RUSTMOTION_FONT`.
    pub fn system_sans(bold: bool) -> Result<Self, String> {
        let base = if let Ok(p) = std::env::var("RUSTMOTION_FONT") {
            Self::load(p)?
        } else if bold {
            Self::find(BOLD).or_else(|_| Self::find(REGULAR)).or_else(|_| Self::registered())?
        } else {
            Self::find(REGULAR).or_else(|_| Self::registered())?
        };
        let wide = if bold { Self::find(WIDE_BOLD).or_else(|_| Self::find(WIDE)) } else { Self::find(WIDE) };
        let mut base = match wide {
            Ok(w) => base.fallback(&w),
            Err(_) => base,
        };
        base.lazy_emoji = true;
        Ok(base)
    }

    /// The system's colour emoji font (Noto Color Emoji, Apple Color Emoji, Segoe UI Emoji).
    pub fn emoji() -> Result<Self, String> {
        Self::find(EMOJI)
    }

    /// Resolve the active face list, attaching the system colour emoji font lazily
    /// only when `text` actually contains an emoji or variation selector.
    fn resolve_faces(&self, text: &str) -> Vec<Arc<Vec<u8>>> {
        let mut list = (*self.faces).clone();
        if self.lazy_emoji && text.chars().any(|c| is_emoji(c) || matches!(c, '\u{FE0F}' | '\u{20E3}')) {
            if let Some(em) = cached_system_emoji() {
                if !list.iter().any(|x| Arc::ptr_eq(x, &em)) {
                    list.push(em);
                }
            }
        }
        list
    }

    fn face_from<'a>(&self, data: &'a [u8]) -> rustybuzz::Face<'a> {
        let mut f = rustybuzz::Face::from_slice(data, 0).expect("font was validated at load time");
        if !self.variations.is_empty() {
            f.set_variations(&self.variations);
        }
        f
    }

    fn face(&self, i: usize) -> rustybuzz::Face<'_> {
        self.face_from(&self.faces[i])
    }

    /// Shape one line: returns glyphs in visual order (left→right) + the total width.
    pub fn shape_line(&self, line: &str, size: f32, letter_spacing: f32) -> (Vec<PositionedGlyph>, f32) {
        let mut out = Vec::new();
        if line.is_empty() {
            return (out, 0.0);
        }
        let face_data = self.resolve_faces(line);
        let faces: Vec<rustybuzz::Face> = face_data.iter().map(|d| self.face_from(d)).collect();
        let bidi = BidiInfo::new(line, None);
        let mut pen = 0.0f32;
        for para in &bidi.paragraphs {
            let (levels, runs) = bidi.visual_runs(para, para.range.clone());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let text = &line[run.clone()];
                // Split the run per font that has the glyphs.
                let mut segs: Vec<(usize, String)> = Vec::new();
                let mut it = text.chars().peekable();
                while let Some(ch) = it.next() {
                    let has = |fi: usize| faces[fi].glyph_index(ch).is_some();
                    let next_vs = matches!(it.peek(), Some('\u{FE0F}' | '\u{20E3}'));
                    let cur = segs.last().map(|s| s.0);
                    // Emoji: prefer the colour font even if the text font also has a monochrome glyph.
                    let color_fi = if (is_emoji(ch) || next_vs) && !matches!(ch, '\u{FE0F}' | '\u{20E3}' | '\u{200D}') { (0..faces.len()).find(|&i| has(i) && is_color_face(&faces[i])) } else { None };
                    let joiner = matches!(ch, '\u{200D}' | '\u{FE0F}' | '\u{20E3}') || ('\u{1F3FB}'..='\u{1F3FF}').contains(&ch);
                    let fi = match (color_fi, cur) {
                        (Some(e), _) => e,
                        (None, Some(c)) if joiner => c,
                        (None, Some(c)) if (has(c) || ch.is_whitespace()) && !is_color_face(&faces[c]) => c,
                        _ => (0..faces.len()).find(|&i| has(i) && !is_color_face(&faces[i])).or_else(|| (0..faces.len()).find(|&i| has(i))).unwrap_or(cur.unwrap_or(0)),
                    };
                    match segs.last_mut() {
                        Some((f, s)) if *f == fi => s.push(ch),
                        _ => segs.push((fi, ch.to_string())),
                    }
                }
                // In an RTL run, segments are shown right to left.
                if rtl {
                    segs.reverse();
                }
                for (fi, s) in segs {
                    let face = &faces[fi];
                    let scale = size / face.units_per_em() as f32;
                    let mut buf = UnicodeBuffer::new();
                    buf.push_str(&s);
                    buf.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
                    buf.guess_segment_properties();
                    let gb = rustybuzz::shape(face, &[], buf);
                    for (info, pos) in gb.glyph_infos().iter().zip(gb.glyph_positions()) {
                        let adv = pos.x_advance as f32 * scale + letter_spacing;
                        out.push(PositionedGlyph {
                            face: fi,
                            glyph: info.glyph_id as u16,
                            x: pen + pos.x_offset as f32 * scale,
                            y: -(pos.y_offset as f32) * scale,
                            advance: adv,
                        });
                        pen += adv;
                    }
                }
            }
        }
        let width = if out.is_empty() { 0.0 } else { pen - letter_spacing };
        (out, width)
    }

    /// Width of one line of text in pixels (kerning included).
    pub fn measure(&self, line: &str, size: f32, letter_spacing: f32) -> f32 {
        self.shape_line(line, size, letter_spacing).1
    }

    /// Break text into lines no wider than `max_width` (word wrap).
    /// `\n` still forces a new line; words that are too long are broken per character.
    pub fn wrap(&self, text: &str, size: f32, max_width: f32, letter_spacing: f32) -> Vec<String> {
        let mut lines = Vec::new();
        for para in text.split('\n') {
            let mut line = String::new();
            // Token = leading space + one word, so the original spaces are preserved.
            let mut tokens: Vec<String> = Vec::new();
            let mut cur = String::new();
            let mut in_word = false;
            for ch in para.chars() {
                if ch.is_whitespace() && in_word {
                    tokens.push(std::mem::take(&mut cur));
                    in_word = false;
                }
                in_word |= !ch.is_whitespace();
                cur.push(ch);
            }
            if !cur.is_empty() {
                tokens.push(cur);
            }
            for tok in tokens {
                let candidate = format!("{line}{tok}");
                if line.is_empty() || self.measure(candidate.trim_end(), size, letter_spacing) <= max_width {
                    line = candidate;
                } else {
                    lines.push(line.trim_end().to_string());
                    line = tok.trim_start().to_string();
                }
                // A single word wider than max_width: break per character.
                while self.measure(line.trim_end(), size, letter_spacing) > max_width && line.chars().count() > 1 {
                    let mut head = String::new();
                    for ch in line.chars() {
                        let next = format!("{head}{ch}");
                        if !head.is_empty() && self.measure(&next, size, letter_spacing) > max_width {
                            break;
                        }
                        head = next;
                    }
                    let rest: String = line.chars().skip(head.chars().count()).collect();
                    lines.push(head);
                    line = rest;
                    if line.is_empty() {
                        break;
                    }
                }
            }
            lines.push(line.trim_end().to_string());
        }
        lines
    }

    /// Size of the text box (width, height) — like `measureText()` in `@remotion/layout-utils`.
    pub fn measure_text(&self, text: &str, size: f32, line_height: f32, letter_spacing: f32, max_width: Option<f32>) -> (f32, f32) {
        let lines = self.lines(text, size, letter_spacing, max_width);
        let w = lines.iter().map(|l| self.measure(l, size, letter_spacing)).fold(0.0, f32::max);
        let h = if lines.is_empty() { 0.0 } else { size + (lines.len() - 1) as f32 * size * line_height };
        (w, h)
    }

    /// Largest font size at which the widest line fits within `max_width` (like `fitText()`).
    pub fn fit_size(&self, text: &str, max_width: f32) -> f32 {
        let probe = 100.0;
        let w = text.split('\n').map(|l| self.measure(l, probe, 0.0)).fold(0.0, f32::max);
        if w <= 0.0 { probe } else { probe * max_width / w }
    }

    fn lines(&self, text: &str, size: f32, letter_spacing: f32, max_width: Option<f32>) -> Vec<String> {
        match max_width {
            Some(mw) => self.wrap(text, size, mw, letter_spacing),
            None => text.split('\n').map(String::from).collect(),
        }
    }

    /// Cached full text layout at origin `(0, 0)` — callers translate by `(x, y)` at draw time.
    /// Eliminates redundant rustybuzz shaping & outline building across frames.
    pub fn layout_text_cached(
        &self,
        text: &str,
        size: f32,
        align: Align,
        line_height: f32,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> Arc<TextLayout> {
        let key = TextCacheKey {
            primary_ptr: self.faces.first().map_or(0, |f| Arc::as_ptr(f) as usize),
            face_count: self.faces.len(),
            var_bits: self.variations.iter().map(|v| (v.tag.0, v.value.to_bits())).collect(),
            text: text.to_string(),
            size: size.to_bits(),
            align: align as u8,
            line_height: line_height.to_bits(),
            letter_spacing: letter_spacing.to_bits(),
            max_width: max_width.map(f32::to_bits),
        };
        if let Ok(c) = text_layout_cache().lock() {
            if let Some(hit) = c.get(&key) {
                return hit.clone();
            }
        }
        let built = Arc::new(self.layout_text(text, 0.0, 0.0, size, align, line_height, letter_spacing, max_width));
        if let Ok(mut c) = text_layout_cache().lock() {
            if c.len() >= 2048 {
                c.clear();
            }
            c.insert(key, built.clone());
        }
        built
    }

    /// Full text layout: outlines + colour emoji.
    #[allow(clippy::too_many_arguments)]
    pub fn layout_text(
        &self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        align: Align,
        line_height: f32,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> TextLayout {
        let face_data = self.resolve_faces(text);
        let primary = self.face_from(&face_data[0]);
        let ascender = primary.ascender() as f32 * size / primary.units_per_em() as f32;
        let faces: Vec<rustybuzz::Face> = face_data.iter().map(|d| self.face_from(d)).collect();
        let mut pb = PathBuilder::new();
        let mut out = TextLayout::default();
        for (i, line) in self.lines(text, size, letter_spacing, max_width).iter().enumerate() {
            let (glyphs, width) = self.shape_line(line, size, letter_spacing);
            let start = match align {
                Align::Left => x,
                Align::Center => x - width / 2.0,
                Align::Right => x - width,
            };
            let baseline = y + ascender + i as f32 * size * line_height;
            for g in glyphs {
                let face = &faces[g.face];
                let upem = face.units_per_em() as f32;
                let s = size / upem;
                let (gx, gy) = (start + g.x, baseline + g.y);
                let gid = GlyphId(g.glyph);
                // 1) Colour bitmap.
                let key = Arc::as_ptr(&face_data[g.face]) as usize;
                if let Some((pm, ix, iy, iw, ih, ppem)) = raster_glyph(face, key, gid, size.round().clamp(1.0, 512.0) as u16) {
                    let k = size / ppem as f32;
                    // Width/height come from the original bitmap; y offset = bottom edge relative to the baseline.
                    let (w, h) = (pm.width() as f32 * k, pm.height() as f32 * k);
                    let _ = (iw, ih);
                    out.images.push(GlyphImage { pixmap: pm, x: gx + ix * k, y: gy - iy * k - h, w, h });
                    continue;
                }
                // 2) Coloured vector glyph (COLR).
                if face.is_color_glyph(gid) {
                    let base = tiny_skia::Transform::from_row(s, 0.0, 0.0, s, gx, gy);
                    let mut p = ColrPainter { face, base, stack: Vec::new(), current: None, clips: Vec::new(), out: Vec::new() };
                    if face.paint_color_glyph(gid, 0, RgbaColor::new(0, 0, 0, 255), &mut p).is_some() && !p.out.is_empty() {
                        out.layers.extend(p.out);
                        continue;
                    }
                }
                // 3) Plain outline.
                let mut b = Builder { pb: &mut pb, ox: gx, oy: gy, s };
                face.outline_glyph(gid, &mut b);
            }
        }
        out.path = pb.finish();
        out
    }

    /// Turn text (may be multi-line with `\n`) into a single `Path`.
    /// `(x, y)` = top of the text box; horizontally left/centre/right according to `align`.
    #[allow(clippy::too_many_arguments)]
    pub fn text_path(
        &self,
        text: &str,
        x: f32,
        y: f32,
        size: f32,
        align: Align,
        line_height: f32,
        letter_spacing: f32,
        max_width: Option<f32>,
    ) -> Option<Path> {
        let face_data = self.resolve_faces(text);
        let primary = self.face_from(&face_data[0]);
        let ascender = primary.ascender() as f32 * size / primary.units_per_em() as f32;
        let faces: Vec<rustybuzz::Face> = face_data.iter().map(|d| self.face_from(d)).collect();
        let mut pb = PathBuilder::new();
        for (i, line) in self.lines(text, size, letter_spacing, max_width).iter().enumerate() {
            let (glyphs, width) = self.shape_line(line, size, letter_spacing);
            let start = match align {
                Align::Left => x,
                Align::Center => x - width / 2.0,
                Align::Right => x - width,
            };
            let baseline = y + ascender + i as f32 * size * line_height;
            for g in glyphs {
                let face = &faces[g.face];
                let s = size / face.units_per_em() as f32;
                let mut b = Builder { pb: &mut pb, ox: start + g.x, oy: baseline + g.y, s };
                face.outline_glyph(GlyphId(g.glyph), &mut b);
            }
        }
        pb.finish()
    }
}

/// Characters that are normally shown as emoji.
fn is_emoji(c: char) -> bool {
    matches!(c as u32,
        0x1F000..=0x1FAFF | 0x2600..=0x27BF | 0x2B00..=0x2BFF | 0x2300..=0x23FF | 0x2190..=0x21FF | 0x3030 | 0x303D | 0x3297 | 0x3299 | 0x00A9 | 0x00AE | 0x2122)
}

fn is_color_face(f: &rustybuzz::Face) -> bool {
    let t = f.tables();
    t.colr.is_some() || t.sbix.is_some() || t.cbdt.is_some()
}

struct Builder<'a> {
    pb: &'a mut PathBuilder,
    ox: f32,
    oy: f32,
    s: f32,
}

impl Builder<'_> {
    fn p(&self, x: f32, y: f32) -> (f32, f32) {
        (self.ox + x * self.s, self.oy - y * self.s)
    }
}

impl OutlineBuilder for Builder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.pb.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.p(x, y);
        self.pb.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let (x1, y1) = self.p(x1, y1);
        let (x, y) = self.p(x, y);
        self.pb.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (x1, y1) = self.p(x1, y1);
        let (x2, y2) = self.p(x2, y2);
        let (x, y) = self.p(x, y);
        self.pb.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DejaVu Sans specifically (the tests rely on its Hebrew/Arabic coverage; other
    /// "wide" system fonts, e.g. Segoe UI Symbol on Windows, lack those scripts).
    fn dejavu() -> Option<Font> {
        Font::find(&["/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf", "/usr/share/fonts/TTF/DejaVuSans.ttf", "/System/Library/Fonts/Supplemental/Arial Unicode.ttf"]).ok()
    }

    /// A bitmap (CBDT/sbix) emoji font: Noto Color Emoji or Apple Color Emoji.
    fn bitmap_emoji() -> Option<Font> {
        Font::find(&["/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf", "/usr/share/fonts/noto/NotoColorEmoji.ttf", "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf", "/System/Library/Fonts/Apple Color Emoji.ttc"]).ok()
    }

    #[test]
    fn emoji_uses_color_bitmap() {
        let (Some(dv), Some(em)) = (dejavu(), bitmap_emoji()) else { return };
        let f = dv.fallback(&em);
        let l = f.layout_text("Hey 🎬🚀👨‍👩‍👧", 0.0, 0.0, 64.0, Align::Left, 1.2, 0.0, None);
        assert!(l.path.is_some(), "plain text stays an outline");
        // 3 emoji → 3 images (the ZWJ family is merged into one glyph by shaping).
        assert_eq!(l.images.len(), 3, "number of emoji images");
        // Keycap 1️⃣ = one coloured glyph.
        let k = f.layout_text("1\u{FE0F}\u{20E3}", 0.0, 0.0, 64.0, Align::Left, 1.2, 0.0, None);
        assert_eq!((k.images.len(), k.path.is_none()), (1, true));
        for i in &l.images {
            assert!((i.h - 64.0).abs() < 16.0, "emoji height ≈ font size: {}", i.h);
        }
        // The emoji come after the text "Hey " and run left to right.
        assert!(l.images[0].x > 60.0 && l.images[1].x > l.images[0].x);
    }

    #[test]
    fn wrap_respects_width() {
        let Some(f) = dejavu() else { return };
        let text = "Rustmotion makes videos with fast and safe Rust code";
        let lines = f.wrap(text, 40.0, 400.0, 0.0);
        assert!(lines.len() >= 3, "{lines:?}");
        for l in &lines {
            assert!(f.measure(l, 40.0, 0.0) <= 400.0, "{l}");
            assert_eq!(l, l.trim());
        }
        assert_eq!(lines.join(" "), text);
        // A very long word is broken per character.
        let long = f.wrap("Supercalifragilisticexpialidocious", 40.0, 200.0, 0.0);
        assert!(long.len() > 1 && long.iter().all(|l| f.measure(l, 40.0, 0.0) <= 200.0));
        // \n is still respected.
        assert_eq!(f.wrap("a\nb", 40.0, 1000.0, 0.0), vec!["a", "b"]);
    }

    #[test]
    fn fit_size_fills_width() {
        let Some(f) = dejavu() else { return };
        let s = f.fit_size("Big Title", 800.0);
        assert!((f.measure("Big Title", s, 0.0) - 800.0).abs() < 1.0);
        let (w, h) = f.measure_text("one two three four", 40.0, 1.5, 0.0, Some(150.0));
        assert!(w <= 150.0 && h > 40.0 * 2.0);
    }

    #[test]
    fn kerning_reduces_width() {
        // Test against a font that has an "AV" kerning pair (DejaVu Sans / Inter / Arial).
        let Some(f) = Font::find(&[
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial.ttf",
        ])
        .ok() else {
            return;
        };
        let pair = f.measure("AV", 100.0, 0.0);
        let sep = f.measure("A", 100.0, 0.0) + f.measure("V", 100.0, 0.0);
        assert!(pair < sep - 1.0, "AV={pair} A+V={sep}");
    }

    #[test]
    fn rtl_is_reordered() {
        let Some(f) = dejavu() else { return };
        // Hebrew "שלום": the first glyph on screen must be the last letter (ם).
        let (g, _) = f.shape_line("שלום", 50.0, 0.0);
        let face = f.face(0);
        let last = face.glyph_index('ם').unwrap().0;
        assert_eq!(g.first().unwrap().glyph, last);
    }

    #[test]
    fn fallback_used_for_missing_glyphs() {
        let (Ok(inter), Some(dv)) = (Font::find(&["/usr/share/fonts/opentype/inter/Inter-Regular.otf"]), dejavu()) else { return };
        let f = inter.fallback(&dv);
        let (g, _) = f.shape_line("Hi مرحبا", 40.0, 0.0);
        assert!(g.iter().any(|g| g.face == 0));
        assert!(g.iter().any(|g| g.face == 1));
    }
}
