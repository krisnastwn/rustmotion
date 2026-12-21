//! # rustmotion
//!
//! Bikin video secara programatik dengan Rust, terinspirasi [Remotion](https://remotion.dev).
//! Setiap frame adalah fungsi murni `Fn(&Ctx) -> Node`: baca `ctx.frame`, kembalikan scene.
//!
//! ```no_run
//! use rustmotion::prelude::*;
//!
//! fn main() {
//!     let font = Font::system_sans(true).unwrap();
//!     Project::new()
//!         .add(Composition::new("Hello", 1280, 720, 30.0, 90, move |ctx| {
//!             let s = spring(ctx.frame as f32, ctx.fps, SpringConfig::default());
//!             text("Halo!", &font).size(120.0).align(Align::Center).at(640.0, 300.0)
//!                 .scale_at(s, 640.0, 360.0)
//!         }))
//!         .run();
//! }
//! ```

use std::collections::HashMap;
use std::sync::Arc;

pub mod anim;
pub mod audio;
pub mod audio_viz;
pub mod captions;
pub mod effects;
pub mod font;
pub mod node;
pub mod paths;
pub mod project;
pub mod random;
pub mod render;
pub mod shapes;
pub mod studio;
pub mod timeline;
pub mod transitions;
pub mod video;

pub use tiny_skia;

/// Konteks frame yang diterima setiap komponen
/// (gabungan `useCurrentFrame()` + `useVideoConfig()` di Remotion).
#[derive(Clone, Debug)]
pub struct Ctx {
    /// Frame saat ini, relatif terhadap `Sequence` terdekat.
    pub frame: i64,
    /// Frame absolut di komposisi (tidak terpengaruh `Sequence`) — mis. untuk
    /// menyinkronkan visualisasi audio dengan musik komposisi.
    pub global_frame: i64,
    pub fps: f32,
    pub width: u32,
    pub height: u32,
    /// Durasi (frame) dari komposisi atau `Sequence` terdekat.
    pub duration: i64,
    pub props: Arc<HashMap<String, String>>,
}

impl Ctx {
    /// Frame sebagai `f32` (praktis untuk `interpolate`).
    pub fn f(&self) -> f32 {
        self.frame as f32
    }
    /// Waktu dalam detik.
    pub fn time(&self) -> f32 {
        self.frame as f32 / self.fps
    }
    /// Progres 0..=1 di dalam durasi saat ini.
    pub fn progress(&self) -> f32 {
        if self.duration <= 1 { 1.0 } else { self.frame as f32 / (self.duration - 1) as f32 }
    }
    pub fn center(&self) -> (f32, f32) {
        (self.width as f32 / 2.0, self.height as f32 / 2.0)
    }
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.get(key).map(String::as_str)
    }
    pub fn prop_or<'a>(&'a self, key: &str, default: &'a str) -> &'a str {
        self.prop(key).unwrap_or(default)
    }
    /// Prop angka (0 jika tidak ada / bukan angka).
    pub fn prop_f32(&self, key: &str) -> f32 {
        self.prop(key).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    }
    /// Prop angka bulat (dibulatkan; 0 jika tidak ada).
    pub fn prop_i64(&self, key: &str) -> i64 {
        self.prop_f32(key).round() as i64
    }
    /// Prop boolean (`true`/`1`/`yes`).
    pub fn prop_bool(&self, key: &str) -> bool {
        matches!(self.prop(key), Some("true" | "1" | "yes"))
    }
    /// Prop warna hex (putih jika tidak valid).
    pub fn prop_color(&self, key: &str) -> node::Color {
        self.prop(key).and_then(node::Color::parse).unwrap_or(node::Color::WHITE)
    }
    /// Konversi detik ke frame.
    pub fn seconds(&self, s: f32) -> i64 {
        (s * self.fps).round() as i64
    }
}

pub use random::{noise2d, noise3d, random, random_range};

pub use anim::{
    interpolate, interpolate_clamped, interpolate_with, spring, spring_from_to, Easing, Extrapolate,
    InterpolateOptions, SpringConfig,
};

pub mod prelude {
    pub use crate::anim::*;
    pub use crate::audio::Audio;
    pub use crate::audio_viz::{AudioData, SpectrumOptions};
    pub use crate::effects::{ColorMatrix, Effect, Rotate3d};
    pub use crate::captions::{Caption, CaptionPage, CaptionStyle};
    pub use crate::font::Font;
    pub use crate::paths::{evolve_path, interpolate_path, parse_svg, path_length, point_at_length, trim_path, PathMeasure, PointAt};
    pub use crate::shapes::{ellipse, heart, pie, regular_polygon, star, triangle, Pointing};
    pub use crate::video::Video;
    pub use crate::node::*;
    pub use crate::project::{Metadata, PropKind, RenderProgress, Composition, Project, RenderOptions};
    pub use crate::random::{noise2d, noise3d, random, random_range};
    pub use crate::transitions::{Presentation, TransitionSeries};
    pub use tiny_skia::BlendMode;
    pub use crate::Ctx;
}
