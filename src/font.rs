//! Pemuatan font dan konversi teks menjadi path vektor.

use std::sync::Arc;
use tiny_skia::{Path, PathBuilder};
use ttf_parser::{Face, GlyphId, OutlineBuilder};

use crate::node::Align;

/// Font TrueType/OpenType. Murah untuk di-clone (isinya `Arc`).
#[derive(Clone)]
pub struct Font {
    data: Arc<Vec<u8>>,
}

impl Font {
    pub fn from_bytes(data: Vec<u8>) -> Result<Self, String> {
        Face::parse(&data, 0).map_err(|e| format!("font tidak valid: {e}"))?;
        Ok(Self { data: Arc::new(data) })
    }

    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let data = std::fs::read(p).map_err(|e| format!("gagal membaca {}: {e}", p.display()))?;
        Self::from_bytes(data)
    }

    /// Coba beberapa path secara berurutan; pakai yang pertama berhasil.
    pub fn find(paths: &[&str]) -> Result<Self, String> {
        paths
            .iter()
            .find_map(|p| Self::load(p).ok())
            .ok_or_else(|| format!("tidak ada font yang ditemukan dari: {paths:?}"))
    }

    /// Font sans-serif bawaan sistem. Bisa ditimpa dengan env `RUSTMOTION_FONT`.
    pub fn system_sans(bold: bool) -> Result<Self, String> {
        if let Ok(p) = std::env::var("RUSTMOTION_FONT") {
            return Self::load(p);
        }
        let regular = [
            "/usr/share/fonts/opentype/inter/Inter-Regular.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/System/Library/Fonts/Supplemental/Arial.ttf",
            "/Library/Fonts/Arial.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
        ];
        let bold_paths = [
            "/usr/share/fonts/opentype/inter/Inter-Bold.otf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
            "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
            "/System/Library/Fonts/Supplemental/Arial Bold.ttf",
            "/Library/Fonts/Arial Bold.ttf",
            "C:\\Windows\\Fonts\\arialbd.ttf",
        ];
        if bold {
            Self::find(&bold_paths).or_else(|_| Self::find(&regular))
        } else {
            Self::find(&regular)
        }
    }

    fn face(&self) -> Face<'_> {
        Face::parse(&self.data, 0).expect("font sudah divalidasi saat load")
    }

    /// Lebar satu baris teks dalam piksel.
    pub fn measure(&self, line: &str, size: f32, letter_spacing: f32) -> f32 {
        let face = self.face();
        let scale = size / face.units_per_em() as f32;
        let mut w = 0.0;
        let mut n = 0;
        for ch in line.chars() {
            let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
            w += face.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale + letter_spacing;
            n += 1;
        }
        if n > 0 { w - letter_spacing } else { 0.0 }
    }

    /// Ubah teks (boleh multi-baris dengan `\n`) jadi satu `Path`.
    /// `(x, y)` adalah titik kiri-atas kotak teks (atau tengah/kanan-atas sesuai `align`).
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
        let face = self.face();
        let scale = size / face.units_per_em() as f32;
        let ascender = face.ascender() as f32 * scale;
        let mut pb = PathBuilder::new();
        for (i, line) in text.split('\n').enumerate() {
            let width = self.measure(line, size, letter_spacing);
            let mut pen_x = match align {
                Align::Left => x,
                Align::Center => x - width / 2.0,
                Align::Right => x - width,
            };
            let baseline = y + ascender + i as f32 * size * line_height;
            for ch in line.chars() {
                let gid = face.glyph_index(ch).unwrap_or(GlyphId(0));
                let mut b = Builder { pb: &mut pb, ox: pen_x, oy: baseline, s: scale };
                face.outline_glyph(gid, &mut b);
                pen_x += face.glyph_hor_advance(gid).unwrap_or(0) as f32 * scale + letter_spacing;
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
