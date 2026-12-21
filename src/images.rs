//! Images in any common format: PNG, JPEG, WebP, GIF (animated), and SVG (vector, stays sharp
//! at any scale) — like `<Img>`, `<Gif>` and SVG imports in Remotion.

use std::path::Path;
use std::sync::{Arc, OnceLock};

use tiny_skia::{IntSize, Pixmap};

use crate::node::Node;
use crate::Ctx;

pub use resvg::usvg;

/// Convert straight RGBA8 to a premultiplied `Pixmap`.
fn pixmap_from_rgba(w: u32, h: u32, mut data: Vec<u8>) -> Result<Pixmap, String> {
    for p in data.chunks_exact_mut(4) {
        let a = p[3] as u16;
        if a < 255 {
            for c in &mut p[..3] {
                *c = ((*c as u16 * a + 127) / 255) as u8;
            }
        }
    }
    Pixmap::from_vec(data, IntSize::from_wh(w, h).ok_or("empty image")?).ok_or_else(|| "invalid image size".to_string())
}

/// Decode PNG/JPEG/WebP/GIF bytes (first frame for an animated GIF).
pub fn decode_image(bytes: &[u8]) -> Result<Arc<Pixmap>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| e.to_string())?.into_rgba8();
    let (w, h) = img.dimensions();
    pixmap_from_rgba(w, h, img.into_raw()).map(Arc::new)
}

/// Load a raster image (PNG, JPEG, WebP, GIF) — or an SVG rasterised at its own size.
/// Use [`Svg`] for SVGs that should stay sharp when scaled.
pub fn load_image(path: impl AsRef<Path>) -> Result<Arc<Pixmap>, String> {
    let p = path.as_ref();
    let err = |e: String| format!("failed to load {}: {e}", p.display());
    if is_svg(p) {
        let svg = Svg::load(p)?;
        let (w, h) = svg.size();
        return svg.rasterize(w.ceil() as u32, h.ceil() as u32).map(Arc::new).map_err(err);
    }
    let bytes = std::fs::read(p).map_err(|e| err(e.to_string()))?;
    decode_image(&bytes).map_err(err)
}

fn is_svg(p: &Path) -> bool {
    matches!(p.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(), Some("svg" | "svgz"))
}

// ----------------------------------------------------------------------------
// SVG
// ----------------------------------------------------------------------------

/// Fonts for `<text>` in SVGs: the system fonts, loaded once.
fn fontdb() -> Arc<usvg::fontdb::Database> {
    static DB: OnceLock<Arc<usvg::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = usvg::fontdb::Database::new();
        db.load_system_fonts();
        Arc::new(db)
    })
    .clone()
}

/// A parsed SVG document, drawn as vectors (sharp at any scale). Cheap to clone.
#[derive(Clone)]
pub struct Svg {
    pub(crate) tree: Arc<usvg::Tree>,
}

impl Svg {
    /// Parse SVG markup. Relative `<image href>` paths are resolved from `resources_dir`.
    pub fn from_data(data: &[u8], resources_dir: Option<&Path>) -> Result<Self, String> {
        let opt = usvg::Options { resources_dir: resources_dir.map(Path::to_path_buf), fontdb: fontdb(), ..Default::default() };
        let tree = usvg::Tree::from_data(data, &opt).map_err(|e| format!("invalid SVG: {e}"))?;
        Ok(Self { tree: Arc::new(tree) })
    }

    pub fn from_str(svg: &str) -> Result<Self, String> {
        Self::from_data(svg.as_bytes(), None)
    }

    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let data = std::fs::read(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
        Self::from_data(&data, p.parent()).map_err(|e| format!("{}: {e}", p.display()))
    }

    /// Intrinsic size (from `width`/`height` or the `viewBox`).
    pub fn size(&self) -> (f32, f32) {
        let s = self.tree.size();
        (s.width(), s.height())
    }

    /// Rasterise to a bitmap of `w`×`h` pixels.
    pub fn rasterize(&self, w: u32, h: u32) -> Result<Pixmap, String> {
        let mut pm = Pixmap::new(w.max(1), h.max(1)).ok_or("invalid size")?;
        let (sw, sh) = self.size();
        resvg::render(&self.tree, tiny_skia::Transform::from_scale(w as f32 / sw, h as f32 / sh), &mut pm.as_mut());
        Ok(pm)
    }
}

/// An SVG drawn as vectors into the box (x, y, w, h).
pub fn svg(s: &Svg, x: f32, y: f32, w: f32, h: f32) -> Node {
    Node::Svg { svg: s.clone(), x, y, w, h }
}

// ----------------------------------------------------------------------------
// Animated GIF
// ----------------------------------------------------------------------------

/// How an animated image behaves after its last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopBehavior {
    /// Start again (default, like a browser).
    #[default]
    Loop,
    /// Stay on the last frame.
    PauseAfterFinish,
    /// Disappear after the last frame.
    UnmountAfterFinish,
}

/// An animated GIF, decoded once (like `<Gif>` from `@remotion/gif`). Cheap to clone.
#[derive(Clone)]
pub struct Gif {
    frames: Arc<Vec<Arc<Pixmap>>>,
    /// Start time of each frame (seconds) and the total length.
    starts: Arc<Vec<f32>>,
    duration: f32,
    width: u32,
    height: u32,
}

impl Gif {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let p = path.as_ref();
        let bytes = std::fs::read(p).map_err(|e| format!("failed to read {}: {e}", p.display()))?;
        Self::from_bytes(&bytes).map_err(|e| format!("{}: {e}", p.display()))
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        use image::AnimationDecoder;
        let dec = image::codecs::gif::GifDecoder::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
        let mut frames = Vec::new();
        let mut starts = Vec::new();
        let mut t = 0.0f32;
        for f in dec.into_frames() {
            let f = f.map_err(|e| e.to_string())?;
            let (num, den) = f.delay().numer_denom_ms();
            // Browsers treat delays under 20 ms as 100 ms.
            let mut d = num as f32 / den.max(1) as f32 / 1000.0;
            if d < 0.02 {
                d = 0.1;
            }
            let buf = f.into_buffer();
            let (w, h) = buf.dimensions();
            frames.push(Arc::new(pixmap_from_rgba(w, h, buf.into_raw())?));
            starts.push(t);
            t += d;
        }
        let first = frames.first().ok_or("GIF has no frames")?;
        let (width, height) = (first.width(), first.height());
        Ok(Self { frames: Arc::new(frames), starts: Arc::new(starts), duration: t, width, height })
    }

    pub fn width(&self) -> u32 {
        self.width
    }
    pub fn height(&self) -> u32 {
        self.height
    }
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
    /// Length of one loop in seconds.
    pub fn duration(&self) -> f32 {
        self.duration
    }
    /// Length of one loop in frames at `fps` (like `getGifDurationInSeconds()` × fps).
    pub fn duration_in_frames(&self, fps: f32) -> i64 {
        (self.duration * fps).ceil() as i64
    }

    /// The frame shown at `seconds`.
    pub fn frame_at(&self, seconds: f32, behavior: LoopBehavior) -> Option<&Arc<Pixmap>> {
        let mut t = seconds.max(0.0);
        if t >= self.duration {
            match behavior {
                LoopBehavior::Loop => t = t.rem_euclid(self.duration.max(1e-6)),
                LoopBehavior::PauseAfterFinish => return self.frames.last(),
                LoopBehavior::UnmountAfterFinish => return None,
            }
        }
        let i = self.starts.partition_point(|s| *s <= t).saturating_sub(1);
        self.frames.get(i)
    }
}

/// The GIF frame for `ctx` (time relative to the nearest `Sequence`), looping, in the box (x, y, w, h).
pub fn gif(g: &Gif, ctx: &Ctx, x: f32, y: f32, w: f32, h: f32) -> Node {
    gif_with(g, ctx, x, y, w, h, LoopBehavior::Loop)
}

/// Like [`gif`] with an explicit [`LoopBehavior`].
pub fn gif_with(g: &Gif, ctx: &Ctx, x: f32, y: f32, w: f32, h: f32, behavior: LoopBehavior) -> Node {
    match g.frame_at(ctx.time(), behavior) {
        Some(pm) => crate::node::image(pm, x, y, w, h),
        None => Node::Empty,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode_gif() -> Vec<u8> {
        use image::codecs::gif::GifEncoder;
        use image::{Delay, Frame, Rgba, RgbaImage};
        let mut out = Vec::new();
        {
            let mut enc = GifEncoder::new(&mut out);
            for (i, c) in [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]].iter().enumerate() {
                let img = RgbaImage::from_pixel(4, 4, Rgba(*c));
                let ms = if i == 1 { 200 } else { 100 };
                enc.encode_frame(Frame::from_parts(img, 0, 0, Delay::from_numer_denom_ms(ms, 1))).unwrap();
            }
        }
        out
    }

    #[test]
    fn gif_frames_follow_time() {
        let g = Gif::from_bytes(&encode_gif()).unwrap();
        assert_eq!(g.frame_count(), 3);
        assert!((g.duration() - 0.4).abs() < 1e-4);
        let red = |pm: &Pixmap| pm.pixel(0, 0).unwrap().red();
        let green = |pm: &Pixmap| pm.pixel(0, 0).unwrap().green();
        assert_eq!(red(g.frame_at(0.05, LoopBehavior::Loop).unwrap()), 255);
        assert_eq!(green(g.frame_at(0.25, LoopBehavior::Loop).unwrap()), 255);
        assert_eq!(red(g.frame_at(0.45, LoopBehavior::Loop).unwrap()), 255, "looped back to frame 0");
        assert_eq!(g.frame_at(0.45, LoopBehavior::PauseAfterFinish).unwrap().pixel(0, 0).unwrap().blue(), 255);
        assert!(g.frame_at(0.45, LoopBehavior::UnmountAfterFinish).is_none());
    }

    #[test]
    fn svg_renders_sharp_vectors() {
        let s = Svg::from_str(r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 10 10" width="10" height="10"><rect x="0" y="0" width="5" height="10" fill="#ff0000"/></svg>"##).unwrap();
        assert_eq!(s.size(), (10.0, 10.0));
        let pm = s.rasterize(100, 100).unwrap();
        assert_eq!(pm.pixel(25, 50).unwrap().red(), 255);
        assert_eq!(pm.pixel(75, 50).unwrap().alpha(), 0);
    }

    #[test]
    fn decodes_jpeg_and_webp() {
        let img = image::RgbaImage::from_pixel(8, 8, image::Rgba([10, 200, 30, 255]));
        let mut jpg = Vec::new();
        image::DynamicImage::ImageRgba8(img.clone()).into_rgb8().write_to(&mut std::io::Cursor::new(&mut jpg), image::ImageFormat::Jpeg).unwrap();
        let pm = decode_image(&jpg).unwrap();
        let g = pm.pixel(4, 4).unwrap().green();
        assert!((190..=210).contains(&g), "{g}");
        let mut webp = Vec::new();
        image::DynamicImage::ImageRgba8(img).write_to(&mut std::io::Cursor::new(&mut webp), image::ImageFormat::WebP).unwrap();
        assert_eq!(decode_image(&webp).unwrap().pixel(4, 4).unwrap().green(), 200);
    }
}
