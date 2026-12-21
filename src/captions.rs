//! Subtitles & captions, the equivalent of `@remotion/captions`.
//!
//! - Parse SRT, WebVTT, and Remotion-style `Caption[]` JSON (Whisper output, etc.).
//! - Split sentences into words ([`split_words`]) when there is no per-word timing.
//! - Group words into TikTok-style pages ([`tiktok_pages`]).
//! - Render a page with the active word highlighted ([`caption_page`]).
//!
//! ```
//! use rustmotion::captions::*;
//! let srt = "1\n00:00:01,000 --> 00:00:02,500\nHello world\n";
//! let caps = parse_srt(srt).unwrap();
//! assert_eq!(caps[0].start_ms, 1000.0);
//! assert_eq!(active_caption(&caps, 1500.0).unwrap().text, "Hello world");
//! let words = split_words(&caps);
//! assert_eq!(words.len(), 2);
//! ```

use crate::font::Font;
use crate::node::{group, rect, text, Align, Color, Node};

/// A single caption (sentence or word), with times in milliseconds.
#[derive(Clone, Debug, PartialEq)]
pub struct Caption {
    pub text: String,
    pub start_ms: f64,
    pub end_ms: f64,
    /// The moment the word is spoken (optional; from Whisper).
    pub timestamp_ms: Option<f64>,
    pub confidence: Option<f64>,
}

impl Caption {
    pub fn new(text: impl Into<String>, start_ms: f64, end_ms: f64) -> Self {
        Self { text: text.into(), start_ms, end_ms, timestamp_ms: None, confidence: None }
    }
}

/// The caption that is active at `ms`.
pub fn active_caption(caps: &[Caption], ms: f64) -> Option<&Caption> {
    caps.iter().find(|c| ms >= c.start_ms && ms < c.end_ms)
}

// ----------------------------------------------------------------------------
// Parsers
// ----------------------------------------------------------------------------

/// Time `HH:MM:SS,mmm`, `HH:MM:SS.mmm`, or `MM:SS.mmm` → ms.
fn parse_time(s: &str) -> Result<f64, String> {
    let s = s.trim();
    let parts: Vec<&str> = s.split(':').collect();
    let (h, m, sec) = match parts.as_slice() {
        [h, m, s] => (*h, *m, *s),
        [m, s] => ("0", *m, *s),
        _ => return Err(format!("invalid time: {s:?}")),
    };
    let bad = || format!("invalid time: {s:?}");
    let h: f64 = h.trim().parse().map_err(|_| bad())?;
    let m: f64 = m.trim().parse().map_err(|_| bad())?;
    let sec: f64 = sec.trim().replace(',', ".").parse().map_err(|_| bad())?;
    Ok(((h * 60.0 + m) * 60.0 + sec) * 1000.0)
}

/// Text blocks are separated by blank lines; look for the "a --> b" line.
fn parse_blocks(src: &str) -> Result<Vec<Caption>, String> {
    let src = src.trim_start_matches('\u{FEFF}').replace("\r\n", "\n").replace('\r', "\n");
    let mut out = Vec::new();
    for block in src.split("\n\n") {
        let lines: Vec<&str> = block.lines().collect();
        let Some(ti) = lines.iter().position(|l| l.contains("-->")) else { continue };
        let (a, b) = lines[ti].split_once("-->").unwrap();
        // WebVTT may have settings after the end time: "00:01.000 --> 00:02.000 align:start".
        let b = b.split_whitespace().next().unwrap_or("");
        let text = lines[ti + 1..].join("\n");
        let text = strip_tags(text.trim());
        if text.is_empty() {
            continue;
        }
        out.push(Caption::new(text, parse_time(a)?, parse_time(b)?));
    }
    Ok(out)
}

/// Strip simple tags such as `<i>`, `<b>`, `<c.class>`, `<00:00:01.000>`.
fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut depth = false;
    for ch in s.chars() {
        match ch {
            '<' => depth = true,
            '>' if depth => depth = false,
            _ if !depth => out.push(ch),
            _ => {}
        }
    }
    out
}

/// Parse a SubRip file (`.srt`).
pub fn parse_srt(src: &str) -> Result<Vec<Caption>, String> {
    parse_blocks(src)
}

/// Parse WebVTT (`.vtt`). `NOTE`, `STYLE`, and `REGION` blocks are skipped.
pub fn parse_vtt(src: &str) -> Result<Vec<Caption>, String> {
    let src = src.trim_start_matches('\u{FEFF}');
    if !src.trim_start().starts_with("WEBVTT") {
        return Err("not a WebVTT file (must start with 'WEBVTT')".into());
    }
    parse_blocks(src)
}

/// Parse Remotion-style `Caption[]` JSON:
/// `[{"text":" Hello","startMs":0,"endMs":400,"timestampMs":200,"confidence":0.9}]`.
pub fn parse_json(src: &str) -> Result<Vec<Caption>, String> {
    let v: serde_json::Value = serde_json::from_str(src).map_err(|e| format!("JSON caption: {e}"))?;
    let arr = v.as_array().ok_or("caption JSON must be an array")?;
    arr.iter()
        .enumerate()
        .map(|(i, c)| {
            let num = |k: &str| c.get(k).and_then(|x| x.as_f64());
            Ok(Caption {
                text: c.get("text").and_then(|x| x.as_str()).ok_or(format!("caption #{i}: missing 'text'"))?.to_string(),
                start_ms: num("startMs").ok_or(format!("caption #{i}: missing 'startMs'"))?,
                end_ms: num("endMs").ok_or(format!("caption #{i}: missing 'endMs'"))?,
                timestamp_ms: num("timestampMs"),
                confidence: num("confidence"),
            })
        })
        .collect()
}

/// Load captions from a file; the format is chosen by extension (`.srt`, `.vtt`, `.json`).
pub fn load(path: impl AsRef<std::path::Path>) -> Result<Vec<Caption>, String> {
    let p = path.as_ref();
    let src = std::fs::read_to_string(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
    match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
        Some("srt") => parse_srt(&src),
        Some("vtt") => parse_vtt(&src),
        Some("json") => parse_json(&src),
        _ => Err(format!("unknown caption format: {}", p.display())),
    }
}

fn fmt_time(ms: f64, sep: char) -> String {
    let ms = ms.max(0.0).round() as u64;
    format!("{:02}:{:02}:{:02}{sep}{:03}", ms / 3_600_000, ms / 60_000 % 60, ms / 1000 % 60, ms % 1000)
}

/// Write captions as SRT.
pub fn to_srt(caps: &[Caption]) -> String {
    caps.iter()
        .enumerate()
        .map(|(i, c)| format!("{}\n{} --> {}\n{}\n", i + 1, fmt_time(c.start_ms, ','), fmt_time(c.end_ms, ','), c.text.trim()))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Write captions as WebVTT.
pub fn to_vtt(caps: &[Caption]) -> String {
    let mut s = String::from("WEBVTT\n\n");
    for c in caps {
        s += &format!("{} --> {}\n{}\n\n", fmt_time(c.start_ms, '.'), fmt_time(c.end_ms, '.'), c.text.trim());
    }
    s
}

// ----------------------------------------------------------------------------
// Words & pages
// ----------------------------------------------------------------------------

/// Split sentence captions into per-word captions. Time is divided in proportion
/// to each word's character count. Every word except the first starts with a space
/// (Remotion convention: a space marks a word boundary).
pub fn split_words(caps: &[Caption]) -> Vec<Caption> {
    let mut out = Vec::new();
    for c in caps {
        let words: Vec<&str> = c.text.split_whitespace().collect();
        let total: usize = words.iter().map(|w| w.chars().count()).sum::<usize>().max(1);
        let span = c.end_ms - c.start_ms;
        let mut acc = 0usize;
        for (i, w) in words.iter().enumerate() {
            let n = w.chars().count();
            let s = c.start_ms + span * acc as f64 / total as f64;
            acc += n;
            let e = c.start_ms + span * acc as f64 / total as f64;
            let text = if i == 0 && out.is_empty() { w.to_string() } else { format!(" {w}") };
            out.push(Caption { text, start_ms: s, end_ms: e, timestamp_ms: Some((s + e) / 2.0), confidence: c.confidence });
        }
    }
    out
}

/// A single token (word) on a page.
#[derive(Clone, Debug, PartialEq)]
pub struct Token {
    pub text: String,
    pub from_ms: f64,
    pub to_ms: f64,
}

/// A caption page (several words shown together).
#[derive(Clone, Debug, PartialEq)]
pub struct CaptionPage {
    pub text: String,
    pub start_ms: f64,
    pub duration_ms: f64,
    pub tokens: Vec<Token>,
}

impl CaptionPage {
    pub fn end_ms(&self) -> f64 {
        self.start_ms + self.duration_ms
    }
    /// Index of the token being spoken at `ms`.
    pub fn active_token(&self, ms: f64) -> Option<usize> {
        self.tokens.iter().position(|t| ms >= t.from_ms && ms < t.to_ms)
    }
}

/// Group words into TikTok-style pages (`createTikTokStyleCaptions`).
///
/// Words are added to the same page as long as they fall within
/// `combine_within_ms` of the page start. A page ends when the next
/// page begins (or when its last word finishes).
pub fn tiktok_pages(words: &[Caption], combine_within_ms: f64) -> Vec<CaptionPage> {
    let mut pages: Vec<CaptionPage> = Vec::new();
    for w in words {
        let new_word = w.text.starts_with(' ') || pages.is_empty();
        let start_new = match pages.last() {
            None => true,
            Some(p) => new_word && w.start_ms >= p.start_ms + combine_within_ms,
        };
        if start_new {
            pages.push(CaptionPage { text: String::new(), start_ms: w.start_ms, duration_ms: 0.0, tokens: Vec::new() });
        }
        let p = pages.last_mut().unwrap();
        let mut t = w.text.clone();
        if p.tokens.is_empty() {
            t = t.trim_start().to_string();
        }
        p.text += &t;
        p.tokens.push(Token { text: t, from_ms: w.start_ms, to_ms: w.end_ms });
        p.duration_ms = w.end_ms - p.start_ms;
    }
    // A page stays visible until the next page begins.
    for i in 0..pages.len().saturating_sub(1) {
        let next = pages[i + 1].start_ms;
        pages[i].duration_ms = next - pages[i].start_ms;
    }
    pages
}

/// Pages from per-sentence captions (SRT/VTT): each sentence is split into
/// pages of at most `max_words` words, never crossing into another sentence.
/// Word timing is divided in proportion to character count (see [`split_words`]).
pub fn caption_pages(caps: &[Caption], max_words: usize) -> Vec<CaptionPage> {
    let mut pages = Vec::new();
    for c in caps {
        let words = split_words(std::slice::from_ref(c));
        let chunks: Vec<&[Caption]> = words.chunks(max_words.max(1)).collect();
        for (i, chunk) in chunks.iter().enumerate() {
            let start = chunk[0].start_ms;
            // The last page of a sentence stays visible until the sentence ends.
            let end = if i + 1 == chunks.len() { c.end_ms } else { chunks[i + 1][0].start_ms };
            let tokens: Vec<Token> = chunk.iter().enumerate().map(|(k, w)| {
                let text = if k == 0 { w.text.trim_start().to_string() } else { format!(" {}", w.text.trim_start()) };
                Token { text, from_ms: w.start_ms, to_ms: w.end_ms }
            }).collect();
            pages.push(CaptionPage { text: tokens.iter().map(|t| t.text.as_str()).collect(), start_ms: start, duration_ms: end - start, tokens });
        }
    }
    pages
}

/// The page that is visible at `ms`.
pub fn active_page(pages: &[CaptionPage], ms: f64) -> Option<&CaptionPage> {
    pages.iter().find(|p| ms >= p.start_ms && ms < p.end_ms())
}

// ----------------------------------------------------------------------------
// Render
// ----------------------------------------------------------------------------

/// Caption style.
#[derive(Clone, Debug)]
pub struct CaptionStyle {
    pub size: f32,
    pub color: Color,
    /// Colour of the word currently being spoken.
    pub highlight: Color,
    /// "Pill" background behind the active word.
    pub highlight_bg: Option<Color>,
    /// Background box behind the whole page.
    pub background: Option<Color>,
    /// Text shadow (keeps it legible over video).
    pub shadow: Option<Color>,
    pub max_width: f32,
    pub line_height: f32,
    /// Words that have not been spoken yet are made slightly transparent.
    pub upcoming_opacity: f32,
    /// Outline around each word (colour, width) — the classic TikTok look.
    pub outline: Option<(Color, f32)>,
    /// "Pop" scale of the active word when it starts being spoken.
    pub pop: f32,
    pub uppercase: bool,
}

impl Default for CaptionStyle {
    fn default() -> Self {
        Self {
            size: 64.0,
            color: Color::WHITE,
            highlight: Color::hex("#FFD43B"),
            highlight_bg: None,
            background: None,
            shadow: Some(Color::rgba(0, 0, 0, 200)),
            max_width: 900.0,
            line_height: 1.25,
            upcoming_opacity: 1.0,
            outline: None,
            pop: 1.12,
            uppercase: false,
        }
    }
}

/// Render one caption page, centred at (cx, cy), at time `ms`.
pub fn caption_page(page: &CaptionPage, ms: f64, font: &Font, style: &CaptionStyle, cx: f32, cy: f32) -> Node {
    let s = style.size;
    let space = font.measure(" ", s, 0.0);
    let active = page.active_token(ms);
    // Lay words out into lines (greedy).
    let words: Vec<(usize, String, f32)> = page
        .tokens
        .iter()
        .enumerate()
        .filter_map(|(i, t)| {
            let w = t.text.trim();
            if w.is_empty() {
                return None;
            }
            let w = if style.uppercase { w.to_uppercase() } else { w.to_string() };
            let width = font.measure(&w, s, 0.0);
            Some((i, w, width))
        })
        .collect();
    let mut lines: Vec<Vec<(usize, String, f32)>> = vec![Vec::new()];
    let mut lw = 0.0;
    for w in words {
        let cur = lines.last_mut().unwrap();
        let add = if cur.is_empty() { w.2 } else { space + w.2 };
        if !cur.is_empty() && lw + add > style.max_width {
            lines.push(vec![w.clone()]);
            lw = w.2;
        } else {
            lw += add;
            cur.push(w);
        }
    }
    let lh = s * style.line_height;
    let top = cy - lh * lines.len() as f32 / 2.0;
    let mut bg = Vec::new();
    let mut fg = Vec::new();
    let pad = s * 0.18;
    let mut min_x = f32::MAX;
    let mut max_x = f32::MIN;
    for (li, line) in lines.iter().enumerate() {
        let width: f32 = line.iter().map(|w| w.2).sum::<f32>() + space * line.len().saturating_sub(1) as f32;
        let mut x = cx - width / 2.0;
        min_x = min_x.min(x);
        max_x = max_x.max(x + width);
        let y = top + li as f32 * lh + (lh - s) / 2.0;
        for (i, w, ww) in line {
            let t = &page.tokens[*i];
            let is_active = active == Some(*i);
            let spoken = ms >= t.from_ms;
            let color = if is_active { style.highlight } else { style.color };
            let mut node = text(w.clone(), font).at(x, y).size(s).fill(color);
            if let Some((c, width)) = style.outline {
                node = node.stroke(c, width);
            }
            if !spoken && !is_active {
                node = node.opacity(style.upcoming_opacity);
            }
            if is_active {
                if let Some(c) = style.highlight_bg {
                    bg.push(rect(x - pad, y - pad * 0.5, ww + pad * 2.0, s + pad).radius(pad).fill(c));
                }
                // Short pop at the start of the word (120 ms).
                let k = ((ms - t.from_ms) / 120.0).clamp(0.0, 1.0) as f32;
                let scale = style.pop + (1.0 - style.pop) * k;
                node = node.scale_at(scale, x + ww / 2.0, y + s / 2.0);
            }
            fg.push(node);
            x += ww + space;
        }
    }
    let mut layers = Vec::new();
    if let (Some(c), true) = (style.background, min_x < max_x) {
        let h = lh * lines.len() as f32;
        layers.push(rect(min_x - pad * 2.0, top - pad, max_x - min_x + pad * 4.0, h + pad * 2.0).radius(pad * 1.5).fill(c));
    }
    layers.extend(bg);
    let words = group(fg);
    layers.push(match style.shadow {
        Some(c) => words.shadow(c, s * 0.08, 0.0, s * 0.04),
        None => words,
    });
    group(layers)
}

/// Ready-made caption component: shows the active page at `ms`.
pub fn captions_at(pages: &[CaptionPage], ms: f64, font: &Font, style: &CaptionStyle, cx: f32, cy: f32) -> Node {
    match active_page(pages, ms) {
        Some(p) => caption_page(p, ms, font, style, cx, cy),
        None => Node::Empty,
    }
}

/// Classic subtitle (one whole sentence, centred, wrapping automatically).
pub fn subtitle_at(caps: &[Caption], ms: f64, font: &Font, style: &CaptionStyle, cx: f32, cy: f32) -> Node {
    let Some(c) = active_caption(caps, ms) else { return Node::Empty };
    let t = if style.uppercase { c.text.to_uppercase() } else { c.text.clone() };
    let (w, h) = font.measure_text(&t, style.size, style.line_height, 0.0, Some(style.max_width));
    let mut layers = Vec::new();
    let pad = style.size * 0.3;
    if let Some(bg) = style.background {
        layers.push(rect(cx - w / 2.0 - pad, cy - h / 2.0 - pad * 0.6, w + pad * 2.0, h + pad * 1.2).radius(pad * 0.6).fill(bg));
    }
    let node = text(t, font)
        .at(cx, cy - h / 2.0)
        .size(style.size)
        .align(Align::Center)
        .line_height(style.line_height)
        .wrap(style.max_width)
        .fill(style.color);
    layers.push(match style.shadow {
        Some(c) => node.shadow(c, style.size * 0.08, 0.0, style.size * 0.04),
        None => node,
    });
    group(layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SRT: &str = "\u{FEFF}1\r\n00:00:00,500 --> 00:00:02,000\r\nHello <i>everyone</i>\r\n\r\n2\r\n00:00:02,000 --> 00:00:04,000\r\nHow are you\r\ntoday?\r\n";

    #[test]
    fn srt_roundtrip() {
        let c = parse_srt(SRT).unwrap();
        assert_eq!(c.len(), 2);
        assert_eq!(c[0], Caption::new("Hello everyone", 500.0, 2000.0));
        assert_eq!(c[1].text, "How are you\ntoday?");
        let again = parse_srt(&to_srt(&c)).unwrap();
        assert_eq!(again, c);
        let vtt = parse_vtt(&to_vtt(&c)).unwrap();
        assert_eq!(vtt, c);
    }

    #[test]
    fn vtt_with_settings_and_notes() {
        let v = "WEBVTT\n\nNOTE this is a note\n\n00:01.000 --> 00:02.500 align:start line:90%\nOne\n\nid-2\n01:00:00.000 --> 01:00:01.000\nTwo\n";
        let c = parse_vtt(v).unwrap();
        assert_eq!(c, vec![Caption::new("One", 1000.0, 2500.0), Caption::new("Two", 3_600_000.0, 3_601_000.0)]);
        assert!(parse_vtt("1\n00:00:01,000 --> 00:00:02,000\nx").is_err());
    }

    #[test]
    fn json_remotion_format() {
        let j = r#"[{"text":"Hello","startMs":0,"endMs":300,"timestampMs":150,"confidence":0.9},{"text":" world","startMs":300,"endMs":800,"timestampMs":null,"confidence":null}]"#;
        let c = parse_json(j).unwrap();
        assert_eq!(c[1].text, " world");
        assert_eq!(c[0].timestamp_ms, Some(150.0));
        assert_eq!(c[1].confidence, None);
        assert!(parse_json(r#"[{"text":"x"}]"#).is_err());
    }

    #[test]
    fn words_and_pages() {
        let caps = vec![Caption::new("aa bb", 0.0, 1000.0), Caption::new("cccc", 1500.0, 2000.0)];
        let w = split_words(&caps);
        assert_eq!(w.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["aa", " bb", " cccc"]);
        assert_eq!((w[0].start_ms, w[0].end_ms, w[1].end_ms), (0.0, 500.0, 1000.0));
        let pages = tiktok_pages(&w, 1200.0);
        assert_eq!(pages.len(), 2);
        assert_eq!(pages[0].text, "aa bb");
        assert_eq!(pages[0].duration_ms, 1500.0, "visible until the next page");
        assert_eq!(pages[1].text, "cccc");
        assert_eq!(pages[0].active_token(600.0), Some(1));
        assert_eq!(active_page(&pages, 1600.0).unwrap().text, "cccc");
        assert!(active_page(&pages, 2500.0).is_none());
    }

    #[test]
    fn pages_per_sentence() {
        let caps = vec![Caption::new("four five nine", 0.0, 900.0), Caption::new("zero", 1000.0, 1300.0)];
        let p = caption_pages(&caps, 2);
        assert_eq!(p.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(), ["four five", "nine", "zero"]);
        assert_eq!((p[0].start_ms, p[0].end_ms()), (0.0, 600.0));
        assert_eq!((p[1].start_ms, p[1].end_ms()), (600.0, 900.0));
        assert!(active_page(&p, 950.0).is_none(), "gap between sentences is empty");
    }
}
