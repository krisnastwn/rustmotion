//! Font, text shaping (kerning, ligatur, RTL/bidi) dan rantai fallback font.
//!
//! Shaping memakai `rustybuzz` (port HarfBuzz), urutan bidi memakai `unicode-bidi`.
//! Teks dipecah per run arah (LTR/RTL), lalu per font yang punya glyph-nya.

use std::sync::Arc;

use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use rustybuzz::{Direction, UnicodeBuffer};
use tiny_skia::{Path, PathBuilder};
use unicode_bidi::BidiInfo;

use crate::node::Align;

/// Font TrueType/OpenType, opsional dengan font cadangan (fallback).
/// Murah untuk di-clone (isinya `Arc`).
#[derive(Clone)]
pub struct Font {
    faces: Arc<Vec<Arc<Vec<u8>>>>,
}

/// Satu glyph hasil shaping, sudah dalam piksel.
#[derive(Clone, Copy, Debug)]
pub struct PositionedGlyph {
    pub face: usize,
    pub glyph: u16,
    pub x: f32,
    pub y: f32,
    pub advance: f32,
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
/// Font dengan cakupan Unicode luas (Arab, Ibrani, Yunani, Sirilik, simbol).
const WIDE: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
    "/usr/share/fonts/TTF/DejaVuSans.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
    "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
    "C:\\Windows\\Fonts\\seguisym.ttf",
];
const WIDE_BOLD: &[&str] = &[
    "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
    "/usr/share/fonts/truetype/noto/NotoSans-Bold.ttf",
];

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, String> {
        rustybuzz::Face::from_slice(&data, 0).ok_or("font tidak valid")?;
        Ok(Self { faces: Arc::new(vec![Arc::new(data)]) })
    }

    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let data = std::fs::read(p).map_err(|e| format!("gagal membaca {}: {e}", p.display()))?;
        Self::from_bytes(data).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Coba beberapa path secara berurutan; pakai yang pertama berhasil.
    pub fn find(paths: &[&str]) -> Result<Self, String> {
        paths
            .iter()
            .find_map(|p| Self::load(p).ok())
            .ok_or_else(|| format!("tidak ada font yang ditemukan dari: {paths:?}"))
    }

    /// Tambahkan font cadangan untuk karakter yang tidak ada di font ini.
    pub fn fallback(&self, other: &Font) -> Font {
        let mut v = (*self.faces).clone();
        for f in other.faces.iter() {
            if !v.iter().any(|x| Arc::ptr_eq(x, f)) {
                v.push(f.clone());
            }
        }
        Font { faces: Arc::new(v) }
    }

    /// Font sans-serif bawaan sistem, otomatis diberi fallback berjangkauan luas
    /// (agar Arab/Ibrani/dll. tetap tampil). Bisa ditimpa env `RUSTMOTION_FONT`.
    pub fn system_sans(bold: bool) -> Result<Self, String> {
        let base = if let Ok(p) = std::env::var("RUSTMOTION_FONT") {
            Self::load(p)?
        } else if bold {
            Self::find(BOLD).or_else(|_| Self::find(REGULAR))?
        } else {
            Self::find(REGULAR)?
        };
        let wide = if bold { Self::find(WIDE_BOLD).or_else(|_| Self::find(WIDE)) } else { Self::find(WIDE) };
        Ok(match wide {
            Ok(w) => base.fallback(&w),
            Err(_) => base,
        })
    }

    fn face(&self, i: usize) -> rustybuzz::Face<'_> {
        rustybuzz::Face::from_slice(&self.faces[i], 0).expect("font sudah divalidasi saat load")
    }

    /// Shape satu baris: kembalikan glyph berurutan visual (kiri→kanan) + lebar total.
    pub fn shape_line(&self, line: &str, size: f32, letter_spacing: f32) -> (Vec<PositionedGlyph>, f32) {
        let mut out = Vec::new();
        if line.is_empty() {
            return (out, 0.0);
        }
        let faces: Vec<rustybuzz::Face> = (0..self.faces.len()).map(|i| self.face(i)).collect();
        let bidi = BidiInfo::new(line, None);
        let mut pen = 0.0f32;
        for para in &bidi.paragraphs {
            let (levels, runs) = bidi.visual_runs(para, para.range.clone());
            for run in runs {
                let rtl = levels[run.start].is_rtl();
                let text = &line[run.clone()];
                // Pecah run per font yang punya glyph-nya.
                let mut segs: Vec<(usize, String)> = Vec::new();
                for ch in text.chars() {
                    let has = |fi: usize| faces[fi].glyph_index(ch).is_some();
                    let cur = segs.last().map(|s| s.0);
                    let fi = match cur {
                        Some(c) if has(c) || ch.is_whitespace() => c,
                        _ => (0..faces.len()).find(|&i| has(i)).unwrap_or(cur.unwrap_or(0)),
                    };
                    match segs.last_mut() {
                        Some((f, s)) if *f == fi => s.push(ch),
                        _ => segs.push((fi, ch.to_string())),
                    }
                }
                // Dalam run RTL, segmen ditampilkan dari kanan ke kiri.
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

    /// Lebar satu baris teks dalam piksel (sudah memperhitungkan kerning).
    pub fn measure(&self, line: &str, size: f32, letter_spacing: f32) -> f32 {
        self.shape_line(line, size, letter_spacing).1
    }

    /// Ubah teks (boleh multi-baris dengan `\n`) jadi satu `Path`.
    /// `(x, y)` = titik atas kotak teks; horizontalnya kiri/tengah/kanan sesuai `align`.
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
    ) -> Option<Path> {
        let primary = self.face(0);
        let ascender = primary.ascender() as f32 * size / primary.units_per_em() as f32;
        let faces: Vec<rustybuzz::Face> = (0..self.faces.len()).map(|i| self.face(i)).collect();
        let mut pb = PathBuilder::new();
        for (i, line) in text.split('\n').enumerate() {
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

    fn dejavu() -> Option<Font> {
        Font::find(WIDE).ok()
    }

    #[test]
    fn kerning_reduces_width() {
        let Some(f) = dejavu() else { return };
        // "AV" memiliki pasangan kerning di DejaVu Sans.
        let pair = f.measure("AV", 100.0, 0.0);
        let sep = f.measure("A", 100.0, 0.0) + f.measure("V", 100.0, 0.0);
        assert!(pair < sep - 1.0, "AV={pair} A+V={sep}");
    }

    #[test]
    fn rtl_is_reordered() {
        let Some(f) = dejavu() else { return };
        // Ibrani "שלום": glyph pertama di layar harus huruf terakhir (ם).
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
