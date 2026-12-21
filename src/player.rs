//! Play compositions in a web page (like `@remotion/player`): compile your composition to
//! WebAssembly and draw frames into a `<canvas>` — no server-side rendering.
//!
//! ```ignore
//! // src/lib.rs of a `crate-type = ["cdylib"]` crate, built with
//! // `cargo build --release --target wasm32-unknown-unknown`
//! use rustmotion::prelude::*;
//!
//! fn composition() -> Composition {
//!     Composition::new("Hello", 1280, 720, 30.0, 90, |ctx| fill_frame(ctx, Color::hex("#0f172a")))
//! }
//! rustmotion::export_player!(composition);
//! ```
//!
//! Then load it with `player/rustmotion-player.js` (see `examples/web-player`).
//! In the browser there are no system fonts: pass font files to the player
//! (`fonts: [...]`); they become what [`Font::system_sans`](crate::font::Font::system_sans) returns.

use std::collections::HashMap;
use std::sync::Arc;

use crate::project::Composition;

/// A composition plus its current props and frame buffer.
pub struct Player {
    base: Composition,
    comp: Composition,
    props: HashMap<String, String>,
    resolved: Arc<HashMap<String, String>>,
    error: Option<String>,
    buf: Vec<u8>,
    size: (u32, u32),
    json: String,
}

impl Player {
    pub fn new(comp: Composition) -> Self {
        let mut p = Self { base: comp.clone(), comp, props: HashMap::new(), resolved: Arc::default(), error: None, buf: Vec::new(), size: (0, 0), json: String::new() };
        p.resolve();
        p
    }

    fn resolve(&mut self) {
        match self.base.resolve(&self.props) {
            Ok((c, p)) => {
                self.comp = c;
                self.resolved = p;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
    }

    /// Set a prop (re-runs `calculate_metadata`, so size and duration may change).
    pub fn set_prop(&mut self, key: &str, value: &str) {
        self.props.insert(key.to_string(), value.to_string());
        self.resolve();
    }

    pub fn composition(&self) -> &Composition {
        &self.comp
    }

    /// The last props error, if any (the previous valid props stay in use).
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Render a frame as straight (non-premultiplied) RGBA, ready for `ImageData`.
    pub fn render(&mut self, frame: i64, scale: f32) -> &[u8] {
        let f = frame.clamp(0, self.comp.duration.max(1) - 1);
        let mut pm = self.comp.render_scaled(f, &self.resolved, scale.clamp(0.05, 4.0));
        crate::project::demultiply_pixmap(&mut pm);
        self.size = (pm.width(), pm.height());
        self.buf = pm.take();
        &self.buf
    }

    /// Size of the last rendered frame.
    pub fn frame_size(&self) -> (u32, u32) {
        self.size
    }

    /// Metadata as JSON: size, fps, duration, prop schema, audio tracks, error.
    pub fn info_json(&mut self) -> &str {
        let c = &self.comp;
        let esc = |s: &str| serde_json::Value::String(s.to_string()).to_string();
        let schema: Vec<String> = self
            .base
            .schema
            .iter()
            .map(|s| {
                let kind = match &s.kind {
                    crate::project::PropKind::Text => "\"text\"".to_string(),
                    crate::project::PropKind::Number { min, max, step } => format!("\"number\",\"min\":{},\"max\":{},\"step\":{step}", min.map_or("null".into(), |v| v.to_string()), max.map_or("null".into(), |v| v.to_string())),
                    crate::project::PropKind::Color => "\"color\"".into(),
                    crate::project::PropKind::Select(o) => format!("\"select\",\"options\":[{}]", o.iter().map(|x| esc(x)).collect::<Vec<_>>().join(",")),
                    crate::project::PropKind::Bool => "\"bool\"".into(),
                };
                let value = self.resolved.get(&s.key).cloned().unwrap_or_else(|| s.default.clone());
                format!("{{\"key\":{},\"value\":{},\"kind\":{kind}}}", esc(&s.key), esc(&value))
            })
            .collect();
        let audio: Vec<String> = c
            .audio
            .iter()
            .map(|a| format!("{{\"path\":{},\"from\":{},\"end\":{},\"trimStart\":{},\"volume\":{},\"rate\":{},\"loop\":{}}}", esc(&a.path), a.from, a.end(c.duration), a.trim_start, a.volume, a.playback_rate, a.looped))
            .collect();
        self.json = format!(
            "{{\"id\":{},\"width\":{},\"height\":{},\"fps\":{},\"duration\":{},\"schema\":[{}],\"audio\":[{}],\"error\":{}}}",
            esc(&c.id),
            c.width,
            c.height,
            c.fps,
            c.duration,
            schema.join(","),
            audio.join(","),
            self.error.as_deref().map(esc).unwrap_or_else(|| "null".into())
        );
        &self.json
    }
}

/// Export a composition to JavaScript as a WebAssembly module (C ABI, no wasm-bindgen needed).
/// `$make` is a `fn() -> Composition`. Use one per cdylib crate.
#[macro_export]
macro_rules! export_player {
    ($make:expr) => {
        #[doc(hidden)]
        fn __rustmotion_make() -> $crate::project::Composition {
            ($make)()
        }
        mod __rustmotion_player {
            use std::cell::RefCell;
            thread_local! {
                static PLAYER: RefCell<Option<$crate::player::Player>> = const { RefCell::new(None) };
                static FONTS: RefCell<Vec<Vec<u8>>> = const { RefCell::new(Vec::new()) };
            }
            fn with<R>(f: impl FnOnce(&mut $crate::player::Player) -> R) -> R {
                PLAYER.with(|p| {
                    let mut p = p.borrow_mut();
                    let p = p.get_or_insert_with(|| $crate::player::Player::new(super::__rustmotion_make()));
                    f(p)
                })
            }
            fn text(ptr: *const u8, len: usize) -> String {
                if ptr.is_null() {
                    return String::new();
                }
                String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(ptr, len) }).into_owned()
            }
            /// Memory for JS to write strings/fonts into (freed by `rm_free`).
            #[no_mangle]
            pub extern "C" fn rm_alloc(len: usize) -> *mut u8 {
                let mut v = Vec::<u8>::with_capacity(len.max(1));
                let p = v.as_mut_ptr();
                std::mem::forget(v);
                p
            }
            #[no_mangle]
            pub extern "C" fn rm_free(ptr: *mut u8, len: usize) {
                if !ptr.is_null() {
                    unsafe { drop(Vec::from_raw_parts(ptr, 0, len.max(1))) };
                }
            }
            /// Register a font (call before the first frame); the first becomes the default font.
            #[no_mangle]
            pub extern "C" fn rm_add_font(ptr: *const u8, len: usize) -> i32 {
                let bytes = unsafe { std::slice::from_raw_parts(ptr, len) }.to_vec();
                $crate::font::Font::register(bytes).is_ok() as i32
            }
            #[no_mangle]
            pub extern "C" fn rm_set_prop(kp: *const u8, kl: usize, vp: *const u8, vl: usize) {
                let (k, v) = (text(kp, kl), text(vp, vl));
                with(|p| p.set_prop(&k, &v));
            }
            /// Render a frame; returns a pointer to RGBA bytes (`rm_frame_width` × `rm_frame_height` × 4).
            #[no_mangle]
            pub extern "C" fn rm_render(frame: i32, scale: f32) -> *const u8 {
                with(|p| p.render(frame as i64, scale).as_ptr())
            }
            #[no_mangle]
            pub extern "C" fn rm_frame_width() -> u32 {
                with(|p| p.frame_size().0)
            }
            #[no_mangle]
            pub extern "C" fn rm_frame_height() -> u32 {
                with(|p| p.frame_size().1)
            }
            /// Metadata JSON; its length is returned by `rm_info_len`.
            #[no_mangle]
            pub extern "C" fn rm_info() -> *const u8 {
                with(|p| p.info_json().as_ptr())
            }
            #[no_mangle]
            pub extern "C" fn rm_info_len() -> usize {
                with(|p| p.info_json().len())
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::node::{fill_frame, Color};

    #[test]
    fn renders_straight_rgba_and_reports_info() {
        let c = Composition::new("P", 40, 20, 30.0, 10, |ctx| fill_frame(ctx, Color::rgba(255, 0, 0, 128))).background(Color::TRANSPARENT).prop_number("n", 1.0, Some(0.0), Some(5.0));
        let mut p = Player::new(c);
        let px = p.render(3, 0.5).to_vec();
        assert_eq!(p.frame_size(), (20, 10));
        assert_eq!(&px[..4], &[255, 0, 0, 128], "not premultiplied");
        assert!(p.info_json().contains("\"duration\":10"));
        p.set_prop("n", "9");
        assert!(p.error().is_some());
        assert!(p.info_json().contains("\"error\":\""));
    }
}
