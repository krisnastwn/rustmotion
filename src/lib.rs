//! # rustmotion
//!
//! Make videos programmatically with Rust, inspired by [Remotion](https://remotion.dev).
//! Every frame is a pure function `Fn(&Ctx) -> Node`: read `ctx.frame`, return a scene.
//!
//! ```no_run
//! use rustmotion::prelude::*;
//!
//! fn main() {
//!     let font = Font::system_sans(true).unwrap();
//!     Project::new()
//!         .add(Composition::new("Hello", 1280, 720, 30.0, 90, move |ctx| {
//!             let s = spring(ctx.frame as f32, ctx.fps, SpringConfig::default());
//!             text("Hello!", &font).size(120.0).align(Align::Center).at(640.0, 300.0)
//!                 .scale_at(s, 640.0, 360.0)
//!         }))
//!         .run();
//! }
//! ```

#![allow(unknown_lints, clippy::chunks_exact_to_as_chunks, clippy::should_implement_trait, clippy::type_complexity, clippy::too_many_arguments, clippy::needless_range_loop)]

use std::collections::HashMap;
use std::sync::Arc;

pub mod anim;
pub mod audio;
pub mod audio_viz;
pub mod captions;
pub mod effects;
pub mod font;
pub mod google_fonts;
#[cfg(feature = "gpu")]
pub mod gpu;
pub mod images;
pub mod lottie;
pub mod node;
pub mod paths;
pub mod player;
pub mod project;
pub mod random;
pub mod render;
pub mod shapes;
pub mod spec;
pub mod studio;
pub mod three;
pub mod timeline;
pub mod transitions;
pub mod video;

pub use tiny_skia;

/// Frame context received by every component
/// (combines `useCurrentFrame()` + `useVideoConfig()` in Remotion).
#[derive(Clone, Debug)]
pub struct Ctx {
    /// Current frame, relative to the nearest `Sequence`.
    pub frame: i64,
    /// Absolute frame in the composition (unaffected by `Sequence`) — e.g. for
    /// syncing audio visualisation with the composition's music.
    pub global_frame: i64,
    /// Fraction of a frame (0..1) added to `frame` — non-zero only while rendering
    /// motion-blur samples. `f()`, `time()` and `progress()` include it.
    pub sub: f32,
    pub fps: f32,
    pub width: u32,
    pub height: u32,
    /// Duration (frames) of the composition or the nearest `Sequence`.
    pub duration: i64,
    pub props: Arc<HashMap<String, String>>,
}

impl Ctx {
    /// Frame as `f32`, including the sub-frame offset (use this for animation so
    /// [motion blur](crate::node::motion_blur) gets in-between positions).
    pub fn f(&self) -> f32 {
        self.frame as f32 + self.sub
    }
    /// Time in seconds (sub-frame accurate).
    pub fn time(&self) -> f32 {
        self.f() / self.fps
    }
    /// Progress 0..=1 within the current duration.
    pub fn progress(&self) -> f32 {
        if self.duration <= 1 { 1.0 } else { self.f() / (self.duration - 1) as f32 }
    }
    /// This context moved by `df` frames (may be fractional).
    pub fn shifted(&self, df: f32) -> Ctx {
        let t = self.f() + df;
        let frame = t.floor() as i64;
        Ctx { frame, global_frame: self.global_frame + (frame - self.frame), sub: t - t.floor(), ..self.clone() }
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
    /// Numeric prop (0 if missing / not a number).
    pub fn prop_f32(&self, key: &str) -> f32 {
        self.prop(key).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    }
    /// Integer prop (rounded; 0 if missing).
    pub fn prop_i64(&self, key: &str) -> i64 {
        self.prop_f32(key).round() as i64
    }
    /// Boolean prop (`true`/`1`/`yes`).
    pub fn prop_bool(&self, key: &str) -> bool {
        matches!(self.prop(key), Some("true" | "1" | "yes"))
    }
    /// Hex colour prop (white if invalid).
    pub fn prop_color(&self, key: &str) -> node::Color {
        self.prop(key).and_then(node::Color::parse).unwrap_or(node::Color::WHITE)
    }
    /// Convert seconds to frames.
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
    pub use crate::lottie::{lottie, lottie_with, Lottie};
    pub use crate::images::{gif, gif_with, load_image, svg, Gif, LoopBehavior, Svg};
    pub use crate::paths::{evolve_path, interpolate_path, parse_svg, path_length, point_at_length, trim_path, PathMeasure, PointAt};
    pub use crate::shapes::{ellipse, heart, pie, regular_polygon, star, triangle, Pointing};
    pub use crate::video::Video;
    pub use crate::node::*;
    pub use crate::project::{Metadata, PropKind, RenderProgress, Composition, Project, RenderOptions};
    pub use crate::random::{noise2d, noise3d, random, random_range};
    pub use crate::transitions::{Presentation, TransitionSeries};
    pub use crate::three::{vec3, Camera, Mesh, Object3d, Scene3d, Vec3};
    pub use tiny_skia::BlendMode;
    pub use crate::Ctx;
}
