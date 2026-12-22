//! Compositions, video rendering via ffmpeg, and the CLI.

use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use rayon::prelude::*;
use tiny_skia::{Pixmap, Transform};

use crate::audio::{self, Audio};
use crate::node::{Color, Component, Node};
use crate::render::draw;
use crate::Ctx;

/// Kind of prop (determines validation & the control in Studio), like a Zod schema in Remotion.
#[derive(Clone, Debug, PartialEq)]
pub enum PropKind {
    Text,
    /// Number, optionally with bounds & step (Studio shows a slider when both min & max are set).
    Number { min: Option<f32>, max: Option<f32>, step: f32 },
    /// Hex colour `#rgb`, `#rrggbb`, or `#rrggbbaa`.
    Color,
    /// One of several choices.
    Select(Vec<String>),
    Bool,
}

/// Definition of a single prop.
#[derive(Clone, Debug)]
pub struct PropSpec {
    pub key: String,
    pub kind: PropKind,
    pub default: String,
}

impl PropSpec {
    /// Check a value against its kind.
    pub fn validate(&self, v: &str) -> Result<(), String> {
        let k = &self.key;
        match &self.kind {
            PropKind::Text => Ok(()),
            PropKind::Number { min, max, .. } => {
                let n: f32 = v.trim().parse().map_err(|_| format!("prop '{k}' must be a number, not {v:?}"))?;
                if !n.is_finite() {
                    return Err(format!("prop '{k}' must be a finite number"));
                }
                if let Some(m) = min.filter(|m| n < *m) {
                    return Err(format!("prop '{k}' = {n} is below the minimum {m}"));
                }
                if let Some(m) = max.filter(|m| n > *m) {
                    return Err(format!("prop '{k}' = {n} is above the maximum {m}"));
                }
                Ok(())
            }
            PropKind::Color => Color::parse(v).map(|_| ()).ok_or_else(|| format!("prop '{k}' must be a hex colour (#rrggbb), not {v:?}")),
            PropKind::Select(opts) => {
                if opts.iter().any(|o| o == v) {
                    Ok(())
                } else {
                    Err(format!("prop '{k}' must be one of [{}], not {v:?}", opts.join(", ")))
                }
            }
            PropKind::Bool => match v {
                "true" | "false" | "1" | "0" | "yes" | "no" => Ok(()),
                _ => Err(format!("prop '{k}' must be true/false, not {v:?}")),
            },
        }
    }
}

/// Composition metadata that can be computed from props (like `calculateMetadata`).
#[derive(Clone, Debug)]
pub struct Metadata {
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub duration: i64,
    /// Final props received by the component (may be changed/extended).
    pub props: HashMap<String, String>,
    /// Audio tracks (may be replaced depending on props, e.g. a chosen song).
    pub audio: Vec<Audio>,
}

impl Metadata {
    pub fn prop(&self, key: &str) -> Option<&str> {
        self.props.get(key).map(String::as_str)
    }
    pub fn prop_f32(&self, key: &str) -> f32 {
        self.prop(key).and_then(|v| v.trim().parse().ok()).unwrap_or(0.0)
    }
    /// Convert seconds to frames at the current fps.
    pub fn seconds(&self, s: f32) -> i64 {
        (s * self.fps).round() as i64
    }
}

pub type MetadataFn = Arc<dyn Fn(Metadata) -> Metadata + Send + Sync>;

/// A single renderable video (like `<Composition>` in Remotion).
#[derive(Clone)]
pub struct Composition {
    pub id: String,
    pub width: u32,
    pub height: u32,
    pub fps: f32,
    pub duration: i64,
    pub background: Color,
    pub default_props: HashMap<String, String>,
    /// Ordered prop definitions (for validation & Studio controls).
    pub schema: Vec<PropSpec>,
    pub audio: Vec<Audio>,
    pub component: Component,
    pub metadata: Option<MetadataFn>,
}

impl Composition {
    pub fn new(
        id: impl Into<String>,
        width: u32,
        height: u32,
        fps: f32,
        duration_in_frames: i64,
        component: impl Fn(&Ctx) -> Node + Send + Sync + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            width,
            height,
            fps,
            duration: duration_in_frames,
            background: Color::BLACK,
            default_props: HashMap::new(),
            schema: Vec::new(),
            audio: Vec::new(),
            component: Arc::new(component),
            metadata: None,
        }
    }

    pub fn background(mut self, c: Color) -> Self {
        self.background = c;
        self
    }

    /// 1920×1080 Full HD landscape composition preset.
    pub fn hd_1080p(id: impl Into<String>, fps: f32, duration_in_frames: i64, component: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        Self::new(id, 1920, 1080, fps, duration_in_frames, component)
    }

    /// 1080×1920 vertical Shorts / Reels / TikTok composition preset.
    pub fn shorts_1080x1920(id: impl Into<String>, fps: f32, duration_in_frames: i64, component: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        Self::new(id, 1080, 1920, fps, duration_in_frames, component)
    }

    /// 3840×2160 4K UHD landscape composition preset.
    pub fn uhd_4k(id: impl Into<String>, fps: f32, duration_in_frames: i64, component: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        Self::new(id, 3840, 2160, fps, duration_in_frames, component)
    }

    /// 1080×1080 square social composition preset.
    pub fn square_1080(id: impl Into<String>, fps: f32, duration_in_frames: i64, component: impl Fn(&Ctx) -> Node + Send + Sync + 'static) -> Self {
        Self::new(id, 1080, 1080, fps, duration_in_frames, component)
    }

    fn spec(mut self, key: impl Into<String>, kind: PropKind, default: String) -> Self {
        let key = key.into();
        self.default_props.insert(key.clone(), default.clone());
        let spec = PropSpec { key: key.clone(), kind, default };
        match self.schema.iter_mut().find(|s| s.key == key) {
            Some(s) => *s = spec,
            None => self.schema.push(spec),
        }
        self
    }

    /// Text prop with a default value; can be overridden via `--prop key=value`.
    pub fn prop(self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.spec(key, PropKind::Text, value.into())
    }

    /// Number prop (`ctx.prop_f32`). `min`/`max` are validated; Studio shows a slider.
    pub fn prop_number(self, key: impl Into<String>, default: f32, min: Option<f32>, max: Option<f32>) -> Self {
        let step = match (min, max) {
            (Some(a), Some(b)) if (b - a) <= 1.0 => 0.01,
            (Some(a), Some(b)) if (b - a) <= 20.0 => 0.1,
            _ => 1.0,
        };
        self.spec(key, PropKind::Number { min, max, step }, format!("{default}"))
    }

    /// Hex colour prop (`ctx.prop_color`). Studio shows a colour picker.
    pub fn prop_color(self, key: impl Into<String>, default: &str) -> Self {
        assert!(Color::parse(default).is_some(), "invalid default colour: {default}");
        self.spec(key, PropKind::Color, default.to_string())
    }

    /// Choice prop. Studio shows a dropdown.
    pub fn prop_select(self, key: impl Into<String>, default: &str, options: &[&str]) -> Self {
        let opts: Vec<String> = options.iter().map(|s| s.to_string()).collect();
        assert!(opts.iter().any(|o| o == default), "default '{default}' is not among the options");
        self.spec(key, PropKind::Select(opts), default.to_string())
    }

    /// Boolean prop (`ctx.prop_bool`). Studio shows a checkbox.
    pub fn prop_bool(self, key: impl Into<String>, default: bool) -> Self {
        self.spec(key, PropKind::Bool, default.to_string())
    }

    /// Compute size/fps/duration/props/audio from props before rendering
    /// (like `calculateMetadata` in Remotion). Called once per render,
    /// and by Studio every time props change — keep it fast (use a cache if needed).
    ///
    /// ```
    /// use rustmotion::prelude::*;
    /// let c = Composition::new("Title", 1280, 720, 30.0, 60, |_| Node::Empty)
    ///     .prop_number("seconds", 2.0, Some(1.0), Some(10.0))
    ///     .calculate_metadata(|mut m| {
    ///         m.duration = m.seconds(m.prop_f32("seconds"));
    ///         m
    ///     });
    /// let props = [("seconds".to_string(), "4".to_string())].into();
    /// let (r, _) = c.resolve(&props).unwrap();
    /// assert_eq!(r.duration, 120);
    /// ```
    pub fn calculate_metadata(mut self, f: impl Fn(Metadata) -> Metadata + Send + Sync + 'static) -> Self {
        self.metadata = Some(Arc::new(f));
        self
    }

    /// Merge props, validate, then apply `calculate_metadata`.
    /// The result is a render-ready composition (final metadata) + the final props.
    pub fn resolve(&self, overrides: &HashMap<String, String>) -> Result<(Composition, Arc<HashMap<String, String>>), String> {
        let mut props = self.default_props.clone();
        props.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
        for spec in &self.schema {
            if let Some(v) = props.get(&spec.key) {
                spec.validate(v)?;
            }
        }
        let mut c = self.clone();
        if let Some(f) = &self.metadata {
            let m = f(Metadata { width: c.width, height: c.height, fps: c.fps, duration: c.duration, props, audio: c.audio.clone() });
            if m.width == 0 || m.height == 0 {
                return Err(format!("calculate_metadata: invalid size {}x{}", m.width, m.height));
            }
            if m.fps.is_nan() || m.fps <= 0.0 {
                return Err(format!("calculate_metadata: invalid fps {}", m.fps));
            }
            if m.duration < 1 {
                return Err(format!("calculate_metadata: invalid duration of {} frames", m.duration));
            }
            (c.width, c.height, c.fps, c.duration, c.audio) = (m.width, m.height, m.fps, m.duration, m.audio);
            props = m.props;
            c.metadata = None;
        }
        c.default_props = props.clone();
        Ok((c, Arc::new(props)))
    }

    /// Motion blur for the whole composition (like wrapping it in `<CameraMotionBlur>`).
    /// See [`crate::node::motion_blur`].
    pub fn motion_blur(mut self, samples: u32, shutter_angle: f32) -> Self {
        let inner = self.component.clone();
        self.component = Arc::new(move |_: &Ctx| {
            let inner = inner.clone();
            crate::node::motion_blur(samples, shutter_angle, move |c| inner(c))
        });
        self
    }

    /// Add an audio track (see [`Audio`]).
    pub fn audio(mut self, a: Audio) -> Self {
        self.audio.push(a);
        self
    }

    fn ctx(&self, frame: i64, props: &Arc<HashMap<String, String>>) -> Ctx {
        Ctx { frame, global_frame: frame, sub: 0.0, fps: self.fps, width: self.width, height: self.height, duration: self.duration, props: props.clone() }
    }

    pub(crate) fn merged_props(&self, overrides: &HashMap<String, String>) -> Arc<HashMap<String, String>> {
        let mut p = self.default_props.clone();
        p.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
        Arc::new(p)
    }

    fn render_with(&self, frame: i64, props: &Arc<HashMap<String, String>>) -> Pixmap {
        self.render_scaled(frame, props, 1.0)
    }

    /// Render with a scale factor into an existing `Pixmap` buffer (reuses allocation).
    pub fn render_scaled_into(&self, frame: i64, props: &Arc<HashMap<String, String>>, scale: f32, pm: &mut Pixmap) {
        let bg = self.background;
        pm.fill(tiny_skia::Color::from_rgba8(bg.r, bg.g, bg.b, bg.a));
        let ctx = self.ctx(frame, props);
        let node = (self.component)(&ctx);
        draw(&node, pm, Transform::from_scale(scale, scale), 1.0, &ctx);
    }

    /// Render with a scale factor (e.g. 0.5 for a faster preview).
    pub fn render_scaled(&self, frame: i64, props: &Arc<HashMap<String, String>>, scale: f32) -> Pixmap {
        let (w, h) = self.output_size(scale);
        let mut pm = Pixmap::new(w, h).expect("invalid canvas size");
        self.render_scaled_into(frame, props, scale, &mut pm);
        pm
    }

    /// Render one frame into a `Pixmap` (premultiplied RGBA).
    /// Props are not validated here (use [`Composition::resolve`] for that).
    pub fn render_frame(&self, frame: i64, props: &HashMap<String, String>) -> Pixmap {
        match self.resolve(props) {
            Ok((c, p)) => c.render_with(frame, &p),
            Err(_) => self.render_with(frame, &self.merged_props(props)),
        }
    }

    /// Save one frame as a PNG.
    pub fn render_still(&self, frame: i64, props: &HashMap<String, String>, out: &Path) -> Result<(), String> {
        self.render_still_with(frame, props, false, out)
    }

    /// Save one frame as a PNG, optionally overlaying platform safe-zone guides.
    pub fn render_still_with(&self, frame: i64, props: &HashMap<String, String>, safe_zones: bool, out: &Path) -> Result<(), String> {
        let (c, p) = self.resolve(props)?;
        if frame < 0 || frame >= c.duration {
            return Err(format!("frame {frame} is outside the duration ({} frames)", c.duration));
        }
        let mut pm = c.render_with(frame, &p);
        if safe_zones {
            let ctx = c.ctx(frame, &p);
            draw(&crate::node::safe_zone_overlay(&ctx), &mut pm, Transform::identity(), 1.0, &ctx);
        }
        pm.save_png(out).map_err(|e| e.to_string())
    }

    /// Render a grid contact sheet of `frames` into a single PNG for fast visual QC.
    /// Returns `(sheet_width, sheet_height)`.
    pub fn render_contact_sheet(
        &self,
        frames: &[i64],
        cols: u32,
        scale: f32,
        props: &HashMap<String, String>,
        out: &Path,
    ) -> Result<(u32, u32), String> {
        self.render_contact_sheet_with(frames, cols, scale, props, false, true, out)
    }

    /// Render a grid contact sheet with optional safe-zone guides and frame/timestamp badges.
    pub fn render_contact_sheet_with(
        &self,
        frames: &[i64],
        cols: u32,
        scale: f32,
        props: &HashMap<String, String>,
        safe_zones: bool,
        labels: bool,
        out: &Path,
    ) -> Result<(u32, u32), String> {
        let (c, p) = self.resolve(props)?;
        if frames.is_empty() {
            return Err("contact sheet requires at least 1 frame".into());
        }
        if !(scale > 0.0 && scale.is_finite()) {
            return Err(format!("scale must be > 0 (got {scale})"));
        }
        for &f in frames {
            if f < 0 || f >= c.duration {
                return Err(format!("frame {f} is outside the duration ({} frames)", c.duration));
            }
        }
        let cols = cols.max(1).min(frames.len() as u32);
        let rows = (frames.len() as u32).div_ceil(cols);
        let label_font = if labels { crate::font::Font::system_sans(true).ok() } else { None };
        let rendered: Vec<Pixmap> = frames
            .par_iter()
            .map(|&f| {
                let mut pm = c.render_scaled(f, &p, scale);
                let ctx = c.ctx(f, &p);
                if safe_zones {
                    draw(&crate::node::safe_zone_overlay(&ctx), &mut pm, Transform::from_scale(scale, scale), 1.0, &ctx);
                }
                if let Some(font) = &label_font {
                    let badge_h = (pm.height() as f32 * 0.085).clamp(16.0, 28.0);
                    let font_sz = (badge_h * 0.62).clamp(10.0, 18.0);
                    let txt = format!("f={f} · {:.1}s", f as f32 / c.fps);
                    let tw = font.measure(&txt, font_sz, 0.0);
                    let badge = crate::node::group([
                        crate::node::rect(6.0, 6.0, tw + 14.0, badge_h).radius(4.0).fill(Color::rgba(2, 6, 23, 200)),
                        crate::node::text(txt, font).size(font_sz).at(13.0, 6.0 + (badge_h - font_sz) * 0.4).fill(Color::WHITE),
                    ]);
                    draw(&badge, &mut pm, Transform::identity(), 1.0, &ctx);
                }
                pm
            })
            .collect();
        let cw = rendered[0].width();
        let ch = rendered[0].height();
        let gap = 2u32;
        let sw = cols * cw + (cols.saturating_sub(1)) * gap;
        let sh = rows * ch + (rows.saturating_sub(1)) * gap;
        let mut sheet = Pixmap::new(sw, sh).ok_or("invalid contact sheet dimensions")?;
        sheet.fill(tiny_skia::Color::from_rgba8(15, 23, 42, 255));
        let paint = tiny_skia::PixmapPaint::default();
        for (idx, pm) in rendered.iter().enumerate() {
            let col = (idx as u32) % cols;
            let row = (idx as u32) / cols;
            let x = (col * (cw + gap)) as i32;
            let y = (row * (ch + gap)) as i32;
            sheet.draw_pixmap(x, y, pm.as_ref(), &paint, Transform::identity(), None);
        }
        sheet.save_png(out).map_err(|e| e.to_string())?;
        Ok((sw, sh))
    }

    /// Render a frame range to a file: video (mp4/mov/mkv/webm/gif), PNG sequence, or audio only.
    /// The format is guessed from the output extension, or chosen with `opts.codec`.
    pub fn render_video(&self, opts: &RenderOptions) -> Result<(), String> {
        let (c, props) = self.resolve(&opts.props)?;
        c.render_resolved(opts, &props)
    }

    fn render_resolved(&self, opts: &RenderOptions, props: &Arc<HashMap<String, String>>) -> Result<(), String> {
        let (start, end) = opts.frames.unwrap_or((0, self.duration - 1));
        if start > end || end >= self.duration || start < 0 {
            return Err(format!("frame range {start}-{end} is invalid (duration {})", self.duration));
        }
        if !(opts.scale > 0.0 && opts.scale.is_finite()) {
            return Err(format!("scale must be > 0 (got {})", opts.scale));
        }
        let transparent = self.background.a < 255;
        let codec = opts.codec.unwrap_or_else(|| Codec::from_path(&opts.output, transparent));
        let nth = opts.every_nth_frame.max(1) as i64;
        let frames: Vec<i64> = (start..=end).step_by(nth as usize).collect();
        if codec == Codec::PngSequence {
            return self.render_png_sequence(opts, props, &frames);
        }
        let audio_only = codec.is_audio_only();
        if audio_only && opts.muted {
            return Err("--muted cannot be used with an audio-only output".into());
        }
        let secs = (end - start + 1) as f32 / self.fps;
        let (w, h) = self.output_size(opts.scale);
        let out_fps = self.fps / nth as f32;

        let mut args: Vec<String> = ["-y", "-loglevel", "error"].map(String::from).to_vec();
        if audio_only {
            // A silent track the length of the composition as the base of the mix.
            let full = self.duration as f32 / self.fps;
            args.extend(["-f", "lavfi", "-t", &format!("{full:.4}"), "-i", "anullsrc=r=44100:cl=stereo"].map(String::from));
        } else {
            args.extend(["-f", "rawvideo", "-pix_fmt", "rgba"].map(String::from));
            args.extend(["-s".into(), format!("{w}x{h}"), "-r".into(), format!("{out_fps}"), "-i".into(), "-".into()]);
        }
        let mut temp_files = Vec::new();
        let tracks = if opts.muted { Vec::new() } else { self.all_audio(props) };
        if codec.has_audio() && (audio_only || !tracks.is_empty()) {
            // Mix with the composition's original timing (fades and volume_fn stay intact), then cut
            // the mix to the rendered range — identical to a slice of the full render.
            let (inputs, filter, temps) = audio::ffmpeg_args(&tracks, self.fps, self.duration, audio_only, start as f32 / self.fps, opts.loudnorm);
            temp_files = temps;
            if let Some(filter) = filter {
                args.extend(inputs);
                args.extend(["-filter_complex".into(), filter]);
                if !audio_only {
                    args.extend(["-map".into(), "0:v".into()]);
                }
                args.extend(["-map".into(), "[aout]".into()]);
                args.extend(codec.audio_args().iter().map(|s| s.to_string()));
                args.extend(["-t".into(), format!("{secs:.4}")]);
            }
        }
        if !audio_only {
            let encoder = match (&opts.encoder, opts.hardware) {
                (Some(e), _) => Some(e.clone()),
                (None, true) => hardware_encoder(&opts.ffmpeg, codec),
                _ => None,
            };
            if opts.hardware && encoder.is_none() && !opts.quiet {
                eprintln!("  (no working hardware encoder for {codec:?}; using the software encoder)");
            }
            args.extend(codec.video_args(transparent, opts, encoder.as_deref(), (w, h)));
        }
        args.push(opts.output.to_string_lossy().into_owned());

        let mut child = Command::new(&opts.ffmpeg)
            .args(&args)
            .stdin(if audio_only { Stdio::null() } else { Stdio::piped() })
            .spawn()
            .map_err(|e| format!("failed to run ffmpeg ({}): {e}", opts.ffmpeg))?;

        let result = if audio_only { Ok(()) } else { self.pipe_frames(&mut child, opts, props, &frames, transparent) };
        if result.is_err() {
            let _ = child.kill();
        }
        let status = child.wait().map_err(|e| e.to_string());
        for f in &temp_files {
            let _ = std::fs::remove_file(f);
        }
        let _ = std::fs::remove_dir(".rustmotion-tmp");
        result?;
        let status = status?;
        if !opts.quiet && !audio_only {
            eprintln!();
        }
        if !status.success() {
            return Err(format!("ffmpeg exited with status {status}"));
        }
        if audio_only {
            self.progress(opts, 1, 1, Instant::now());
        }
        Ok(())
    }

    /// Output size in pixels for a scale factor.
    pub fn output_size(&self, scale: f32) -> (u32, u32) {
        (((self.width as f32 * scale).round() as u32).max(1), ((self.height as f32 * scale).round() as u32).max(1))
    }

    /// The composition's audio tracks plus the soundtracks of its video layers
    /// (unless a layer is `.muted()`).
    pub fn all_audio(&self, props: &Arc<HashMap<String, String>>) -> Vec<Audio> {
        let mut v = self.audio.clone();
        v.extend(crate::timeline::video_audio(self, props));
        v
    }

    fn pool(&self, opts: &RenderOptions) -> Result<rayon::ThreadPool, String> {
        rayon::ThreadPoolBuilder::new().num_threads(opts.concurrency.unwrap_or(0)).build().map_err(|e| e.to_string())
    }

    fn progress(&self, opts: &RenderOptions, done: i64, total: i64, t0: Instant) {
        if let Some(cb) = &opts.on_progress {
            cb(RenderProgress { done, total, fps: done as f32 / t0.elapsed().as_secs_f32().max(1e-3) });
        }
        if !opts.quiet {
            eprint!(
                "\r  Rendering {}: {done}/{total} frames ({:.0}%) — {:.1} fps   ",
                self.id,
                done as f32 / total as f32 * 100.0,
                done as f32 / t0.elapsed().as_secs_f32().max(1e-3)
            );
        }
    }

    /// Render in parallel per chunk while overlapping ffmpeg stdin writes on a dedicated
    /// writer thread. Recycles `Pixmap` batches through a bounded pool to avoid allocating
    /// ~8 MB per frame on long videos.
    fn pipe_frames(&self, child: &mut std::process::Child, opts: &RenderOptions, props: &Arc<HashMap<String, String>>, frames: &[i64], transparent: bool) -> Result<(), String> {
        let mut stdin = child.stdin.take().ok_or("ffmpeg stdin is not available")?;
        let pool = self.pool(opts)?;
        let chunk = pool.current_num_threads().clamp(4, 16);
        let (w, h) = self.output_size(opts.scale);
        let t0 = Instant::now();
        let total = frames.len() as i64;
        const RING: usize = 3;
        let (tx_full, rx_full) = std::sync::mpsc::sync_channel::<(Vec<Pixmap>, usize)>(RING);
        let (tx_empty, rx_empty) = std::sync::mpsc::sync_channel::<Vec<Pixmap>>(RING);
        for _ in 0..RING {
            let mut batch = Vec::with_capacity(chunk);
            for _ in 0..chunk {
                batch.push(Pixmap::new(w, h).ok_or("invalid canvas size")?);
            }
            let _ = tx_empty.send(batch);
        }

        std::thread::scope(|s| {
            let writer = s.spawn(move || -> Result<(), String> {
                let mut done = 0i64;
                while let Ok((batch, count)) = rx_full.recv() {
                    for pm in &batch[..count] {
                        stdin.write_all(pm.data()).map_err(|e| format!("ffmpeg stopped: {e}"))?;
                    }
                    done += count as i64;
                    self.progress(opts, done, total, t0);
                    let _ = tx_empty.send(batch);
                }
                drop(stdin);
                Ok(())
            });

            let mut prod_err: Option<String> = None;
            for part in frames.chunks(chunk) {
                if let Err(e) = opts.check_cancel() {
                    prod_err = Some(e);
                    break;
                }
                let Ok(mut batch) = rx_empty.recv() else { break };
                let count = part.len();
                pool.install(|| {
                    batch[..count].par_iter_mut().zip(part.par_iter()).for_each(|(pm, &i)| {
                        self.render_scaled_into(i, props, opts.scale, pm);
                        if transparent {
                            demultiply(pm);
                        }
                    });
                });
                if tx_full.send((batch, count)).is_err() {
                    break;
                }
            }
            drop(tx_full);
            let write_res = writer.join().map_err(|_| "ffmpeg writer thread panicked".to_string())?;
            if let Some(e) = prod_err {
                return Err(e);
            }
            write_res
        })
    }

    /// Write each frame as a PNG (with alpha). File names use the original frame number.
    fn render_png_sequence(&self, opts: &RenderOptions, props: &Arc<HashMap<String, String>>, frames: &[i64]) -> Result<(), String> {
        let pattern = png_pattern(&opts.output);
        if let Some(dir) = Path::new(&format_frame(&pattern, 0)).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
        }
        let pool = self.pool(opts)?;
        let chunk = pool.current_num_threads() * 4;
        let t0 = Instant::now();
        let mut done = 0;
        for part in frames.chunks(chunk) {
            opts.check_cancel()?;
            pool.install(|| {
                part.par_iter().try_for_each(|&i| {
                    let path = format_frame(&pattern, i);
                    self.render_scaled(i, props, opts.scale).save_png(&path).map_err(|e| format!("{path}: {e}"))
                })
            })?;
            done += part.len();
            self.progress(opts, done as i64, frames.len() as i64, t0);
        }
        if !opts.quiet {
            eprintln!();
        }
        // A PNG sequence can't carry audio: write audio.wav in the same folder
        // (same start and duration as the rendered frame range).
        if opts.sequence_audio && !opts.muted && !self.all_audio(props).is_empty() {
            let dir = Path::new(&format_frame(&pattern, 0)).parent().map(Path::to_path_buf).unwrap_or_default();
            let wav = dir.join("audio.wav");
            let range = (frames[0], *frames.last().unwrap());
            self.render_resolved(&RenderOptions { output: wav.clone(), codec: Some(Codec::Wav), quiet: true, on_progress: None, frames: Some(range), every_nth_frame: 1, ..opts.clone() }, props)?;
            if !opts.quiet {
                eprintln!("  + audio: {}", wav.display());
            }
        }
        Ok(())
    }
}

/// Convert premultiplied RGBA → plain RGBA in place (what ffmpeg and `ImageData` expect).
pub fn demultiply_pixmap(pm: &mut Pixmap) {
    demultiply(pm)
}

/// Convert premultiplied RGBA → plain RGBA (what ffmpeg expects for `rgba` input).
fn demultiply(pm: &mut Pixmap) {
    for p in pm.data_mut().chunks_exact_mut(4) {
        let a = p[3] as u32;
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = ((*c as u32 * 255 + a / 2) / a).min(255) as u8;
            }
        }
    }
}

/// Determine the PNG file name pattern: `dir/` → `dir/frame-%05d.png`; `x.png` → `x-%05d.png`;
/// a pattern with `%0Nd` is used as-is.
fn png_pattern(out: &Path) -> String {
    let s = out.to_string_lossy().into_owned();
    if s.contains('%') {
        return s;
    }
    if s.ends_with('/') || s.ends_with('\\') || out.extension().is_none() {
        return format!("{}/frame-%05d.png", s.trim_end_matches(['/', '\\']));
    }
    let stem = s.trim_end_matches(".png").trim_end_matches(".PNG");
    format!("{stem}-%05d.png")
}

/// Fill in `%0Nd` / `%d` with the frame number.
fn format_frame(pattern: &str, frame: i64) -> String {
    let Some(i) = pattern.find('%') else { return pattern.to_string() };
    let rest = &pattern[i + 1..];
    let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !rest[digits.len()..].starts_with('d') {
        return pattern.to_string();
    }
    let width: usize = digits.trim_start_matches('0').parse().unwrap_or(0);
    format!("{}{:0width$}{}", &pattern[..i], frame, &rest[digits.len() + 1..], width = width)
}

/// Output codec/format.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Codec {
    H264,
    H265,
    /// ProRes 422 HQ.
    ProRes,
    /// ProRes 4444 with alpha (transparent video).
    ProRes4444,
    /// VP8 (webm), supports alpha.
    Vp8,
    /// VP9 (webm), supports alpha.
    Vp9,
    Gif,
    /// One PNG per frame (with alpha).
    PngSequence,
    Mp3,
    Aac,
    Wav,
}

impl Codec {
    pub fn from_name(s: &str) -> Option<Codec> {
        Some(match s.to_ascii_lowercase().as_str() {
            "h264" | "x264" | "avc" => Codec::H264,
            "h265" | "x265" | "hevc" => Codec::H265,
            "prores" => Codec::ProRes,
            "prores4444" | "prores-4444" => Codec::ProRes4444,
            "vp8" => Codec::Vp8,
            "vp9" => Codec::Vp9,
            "gif" => Codec::Gif,
            "png" | "png-sequence" | "png_sequence" => Codec::PngSequence,
            "mp3" => Codec::Mp3,
            "aac" => Codec::Aac,
            "wav" => Codec::Wav,
            _ => return None,
        })
    }

    /// Guess from the extension. `.mov` uses ProRes 4444 when the background is transparent.
    pub fn from_path(p: &Path, transparent: bool) -> Codec {
        let s = p.to_string_lossy();
        if s.ends_with('/') || s.contains('%') {
            return Codec::PngSequence;
        }
        match p.extension().and_then(|e| e.to_str()).map(|e| e.to_ascii_lowercase()).as_deref() {
            Some("webm") => Codec::Vp9,
            Some("gif") => Codec::Gif,
            Some("mov") if transparent => Codec::ProRes4444,
            Some("mov") => Codec::ProRes,
            Some("png") | None => Codec::PngSequence,
            Some("mp3") => Codec::Mp3,
            Some("aac") | Some("m4a") => Codec::Aac,
            Some("wav") => Codec::Wav,
            _ => Codec::H264,
        }
    }

    pub fn is_audio_only(self) -> bool {
        matches!(self, Codec::Mp3 | Codec::Aac | Codec::Wav)
    }

    pub fn has_audio(self) -> bool {
        !matches!(self, Codec::Gif | Codec::PngSequence)
    }

    /// Whether this codec can store transparency.
    pub fn supports_alpha(self) -> bool {
        matches!(self, Codec::ProRes4444 | Codec::Vp8 | Codec::Vp9 | Codec::PngSequence | Codec::Gif)
    }

    fn video_args(self, transparent: bool, o: &RenderOptions, encoder: Option<&str>, (w, h): (u32, u32)) -> Vec<String> {
        let alpha = transparent && self.supports_alpha();
        let v: Vec<&str> = match self {
            Codec::H264 => vec!["-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "18", "-preset", "medium", "-movflags", "+faststart"],
            Codec::H265 => vec!["-c:v", "libx265", "-pix_fmt", "yuv420p", "-crf", "22", "-preset", "medium", "-tag:v", "hvc1", "-x265-params", "log-level=error", "-movflags", "+faststart"],
            Codec::ProRes => vec!["-c:v", "prores_ks", "-profile:v", "3", "-pix_fmt", "yuv422p10le"],
            Codec::ProRes4444 => vec!["-c:v", "prores_ks", "-profile:v", "4444", "-pix_fmt", "yuva444p10le", "-alpha_bits", "16"],
            Codec::Vp8 => vec!["-c:v", "libvpx", "-b:v", "4M", "-crf", "10", "-auto-alt-ref", "0", "-pix_fmt", if alpha { "yuva420p" } else { "yuv420p" }],
            Codec::Vp9 => vec!["-c:v", "libvpx-vp9", "-b:v", "0", "-crf", "30", "-auto-alt-ref", "0", "-pix_fmt", if alpha { "yuva420p" } else { "yuv420p" }],
            Codec::Gif if alpha => vec!["-vf", "split[a][b];[a]palettegen=reserve_transparent=1[p];[b][p]paletteuse=alpha_threshold=128"],
            Codec::Gif => vec!["-vf", "split[a][b];[a]palettegen[p];[b][p]paletteuse"],
            Codec::PngSequence | Codec::Mp3 | Codec::Aac | Codec::Wav => vec![],
        };
        let mut v: Vec<String> = v.into_iter().map(String::from).collect();
        let set = |v: &mut Vec<String>, key: &str, val: Option<String>| {
            let pos = v.iter().position(|a| a == key);
            match (pos, val) {
                (Some(i), Some(val)) => v[i + 1] = val,
                (Some(i), None) => {
                    v.drain(i..i + 2);
                }
                (None, Some(val)) => {
                    v.push(key.into());
                    v.push(val);
                }
                (None, None) => {}
            }
        };
        match encoder {
            Some(e) if matches!(self, Codec::H264 | Codec::H265) && !e.starts_with("libx26") => {
                // Hardware encoders: a quality flag of their own, no x264/x265 options.
                v = vec!["-c:v".into(), e.into(), "-pix_fmt".into(), if e.contains("videotoolbox") { "nv12".into() } else { "yuv420p".into() }];
                if let Some(b) = &o.bitrate {
                    v.extend(["-b:v".into(), b.clone()]);
                } else {
                    let crf = o.crf.unwrap_or(if self == Codec::H264 { 20 } else { 24 }) as i32;
                    if e.contains("nvenc") {
                        v.extend(["-rc".into(), "vbr".into(), "-cq".into(), crf.to_string(), "-b:v".into(), "0".into()]);
                    } else if e.contains("qsv") {
                        v.extend(["-global_quality".into(), crf.to_string()]);
                    } else if e.contains("videotoolbox") {
                        v.extend(["-q:v".into(), (100 - crf * 2).clamp(1, 100).to_string()]);
                    } else if e.contains("amf") {
                        v.extend(["-rc".into(), "cqp".into(), "-qp_i".into(), crf.to_string(), "-qp_p".into(), crf.to_string()]);
                    }
                }
                if self == Codec::H265 {
                    v.extend(["-tag:v".into(), "hvc1".into()]);
                }
                v.extend(["-movflags".into(), "+faststart".into()]);
            }
            other => {
                if let Some(e) = other {
                    set(&mut v, "-c:v", Some(e.into()));
                }
                if let Some(c) = o.crf {
                    if v.iter().any(|a| a == "-crf") {
                        set(&mut v, "-crf", Some(c.to_string()));
                    }
                }
                if let Some(p) = &o.preset {
                    if v.iter().any(|a| a == "-preset") {
                        set(&mut v, "-preset", Some(p.clone()));
                    }
                }
                if let Some(b) = &o.bitrate {
                    if !matches!(self, Codec::Gif | Codec::ProRes | Codec::ProRes4444) {
                        set(&mut v, "-crf", None);
                        set(&mut v, "-b:v", Some(b.clone()));
                    }
                }
            }
        }
        // 4:2:0 needs even dimensions.
        if matches!(self, Codec::H264 | Codec::H265 | Codec::Vp8 | Codec::Vp9) && !alpha && (w % 2 == 1 || h % 2 == 1) {
            v.extend(["-vf".into(), "crop=trunc(iw/2)*2:trunc(ih/2)*2".into()]);
        }
        v
    }

    fn audio_args(self) -> &'static [&'static str] {
        match self {
            Codec::Vp8 | Codec::Vp9 => &["-c:a", "libopus", "-b:a", "160k"],
            Codec::ProRes | Codec::ProRes4444 | Codec::Wav => &["-c:a", "pcm_s16le"],
            Codec::Mp3 => &["-c:a", "libmp3lame", "-b:a", "192k"],
            _ => &["-c:a", "aac", "-b:a", "192k"],
        }
    }
}

/// Find a hardware encoder that actually works here (a 1-frame test encode); cached.
pub fn hardware_encoder(ffmpeg: &str, codec: Codec) -> Option<String> {
    use std::sync::{Mutex, OnceLock};
    static CACHE: OnceLock<Mutex<HashMap<(String, u8), Option<String>>>> = OnceLock::new();
    let base = match codec {
        Codec::H264 => "h264",
        Codec::H265 => "hevc",
        _ => return None,
    };
    let key = (ffmpeg.to_string(), codec as u8);
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok()?.get(&key) {
        return v.clone();
    }
    let suffixes: &[&str] = if cfg!(target_os = "macos") { &["videotoolbox"] } else if cfg!(windows) { &["nvenc", "qsv", "amf"] } else { &["nvenc", "qsv"] };
    let found = suffixes.iter().map(|s| format!("{base}_{s}")).find(|enc| {
        Command::new(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-f", "lavfi", "-i", "color=c=black:s=256x256:d=0.1", "-frames:v", "1", "-c:v", enc, "-f", "null", "-"])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    });
    cache.lock().ok()?.insert(key, found.clone());
    found
}

/// Render progress, sent to [`RenderOptions::on_progress`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderProgress {
    pub done: i64,
    pub total: i64,
    /// Average render speed (frames/second).
    pub fps: f32,
}

pub type ProgressFn = Arc<dyn Fn(RenderProgress) + Send + Sync>;

/// Options for [`Composition::render_video`].
#[derive(Clone)]
pub struct RenderOptions {
    pub output: PathBuf,
    /// Inclusive frame range; `None` = all.
    pub frames: Option<(i64, i64)>,
    pub props: HashMap<String, String>,
    /// Number of threads; `None` = all cores.
    pub concurrency: Option<usize>,
    /// Force a particular codec; `None` = guess from the output extension.
    pub codec: Option<Codec>,
    /// For PNG sequences: also write `audio.wav` in the same folder (default: yes).
    pub sequence_audio: bool,
    pub ffmpeg: String,
    pub quiet: bool,
    /// Called after each chunk of frames completes.
    pub on_progress: Option<ProgressFn>,
    /// Set to `true` to cancel a running render.
    pub cancel: Option<Arc<AtomicBool>>,
    /// Quality (Constant Rate Factor) for H.264/H.265/VP8/VP9; `None` = codec default.
    pub crf: Option<u8>,
    /// Target video bitrate, e.g. `"8M"` (overrides `crf`).
    pub bitrate: Option<String>,
    /// Output scale: 2.0 = twice the resolution, 0.5 = half (like `--scale`).
    pub scale: f32,
    /// Leave out all audio.
    pub muted: bool,
    /// Render only every n-th frame (output fps = fps / n), like `--every-nth-frame`.
    pub every_nth_frame: u32,
    /// Explicit ffmpeg encoder, e.g. `h264_nvenc`, `hevc_videotoolbox`.
    pub encoder: Option<String>,
    /// Use a hardware encoder when one works on this machine (falls back to software).
    pub hardware: bool,
    /// Software encoder preset for H.264/H.265 (e.g. `"veryfast"`, `"fast"`, `"medium"`, `"slow"`).
    pub preset: Option<String>,
    /// Target integrated loudness in LUFS for EBU R128 audio normalization (e.g. `-14.0`).
    pub loudnorm: Option<f32>,
}

impl std::fmt::Debug for RenderOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RenderOptions")
            .field("output", &self.output)
            .field("frames", &self.frames)
            .field("props", &self.props)
            .field("concurrency", &self.concurrency)
            .field("codec", &self.codec)
            .field("sequence_audio", &self.sequence_audio)
            .field("ffmpeg", &self.ffmpeg)
            .field("quiet", &self.quiet)
            .field("on_progress", &self.on_progress.is_some())
            .field("cancel", &self.cancel)
            .field("crf", &self.crf)
            .field("bitrate", &self.bitrate)
            .field("scale", &self.scale)
            .field("muted", &self.muted)
            .field("every_nth_frame", &self.every_nth_frame)
            .field("encoder", &self.encoder)
            .field("hardware", &self.hardware)
            .field("preset", &self.preset)
            .field("loudnorm", &self.loudnorm)
            .finish()
    }
}

impl RenderOptions {
    pub fn new(output: impl Into<PathBuf>) -> Self {
        Self {
            output: output.into(),
            frames: None,
            props: HashMap::new(),
            concurrency: None,
            codec: None,
            sequence_audio: true,
            ffmpeg: "ffmpeg".into(),
            quiet: false,
            on_progress: None,
            cancel: None,
            crf: None,
            bitrate: None,
            scale: 1.0,
            muted: false,
            every_nth_frame: 1,
            encoder: None,
            hardware: false,
            preset: None,
            loudnorm: None,
        }
    }

    /// A copy of these options writing to another file.
    pub fn with_output(&self, output: impl Into<PathBuf>) -> Self {
        Self { output: output.into(), ..self.clone() }
    }

    /// Progress callback.
    pub fn on_progress(mut self, f: impl Fn(RenderProgress) + Send + Sync + 'static) -> Self {
        self.on_progress = Some(Arc::new(f));
        self
    }

    fn check_cancel(&self) -> Result<(), String> {
        match &self.cancel {
            Some(c) if c.load(Ordering::Relaxed) => Err("render cancelled".into()),
            _ => Ok(()),
        }
    }
}

/// File where Studio's "Save as default" stores props (in the working folder).
pub const SAVED_PROPS_FILE: &str = "rustmotion.props.json";

/// Saved default props per composition id (empty if the file is missing).
pub fn load_saved_props() -> HashMap<String, HashMap<String, String>> {
    let Ok(s) = std::fs::read_to_string(SAVED_PROPS_FILE) else { return HashMap::new() };
    let Ok(serde_json::Value::Object(m)) = serde_json::from_str::<serde_json::Value>(&s) else { return HashMap::new() };
    m.into_iter()
        .filter_map(|(id, v)| {
            let obj = v.as_object()?;
            Some((id, obj.iter().map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string()))).collect()))
        })
        .collect()
}

/// Save (or with `None`, remove) the default props of one composition.
pub fn save_props(id: &str, props: Option<&HashMap<String, String>>) -> Result<(), String> {
    let mut all = load_saved_props();
    match props {
        Some(p) => {
            all.insert(id.to_string(), p.clone());
        }
        None => {
            all.remove(id);
        }
    }
    let mut ids: Vec<&String> = all.keys().collect();
    ids.sort();
    let obj: serde_json::Map<String, serde_json::Value> = ids
        .into_iter()
        .map(|id| {
            let mut keys: Vec<(&String, &String)> = all[id].iter().collect();
            keys.sort();
            (id.clone(), serde_json::Value::Object(keys.into_iter().map(|(k, v)| (k.clone(), serde_json::Value::String(v.clone()))).collect()))
        })
        .collect();
    let text = serde_json::to_string_pretty(&serde_json::Value::Object(obj)).map_err(|e| e.to_string())?;
    std::fs::write(SAVED_PROPS_FILE, text + "\n").map_err(|e| format!("{SAVED_PROPS_FILE}: {e}"))
}

impl Composition {
    /// Replace default prop values (e.g. ones saved from Studio). Values that fail
    /// validation are skipped with a warning.
    pub fn with_defaults(mut self, values: &HashMap<String, String>) -> Self {
        for (k, v) in values {
            if let Some(spec) = self.schema.iter_mut().find(|s| &s.key == k) {
                if let Err(e) = spec.validate(v) {
                    eprintln!("  warning: saved prop ignored for {}: {e}", self.id);
                    continue;
                }
                spec.default = v.clone();
            }
            self.default_props.insert(k.clone(), v.clone());
        }
        self
    }
}

/// A set of compositions + the CLI (like `Root.tsx` + `npx remotion render`).
#[derive(Default)]
pub struct Project {
    pub compositions: Vec<Composition>,
}

const USAGE: &str = "\
Usage:
  <bin> list [--json]
  <bin> inspect <id> [--props-file p.json] [--prop k=v]... [--json]
                                   show resolved metadata, props schema, sequences, and audio tracks
  <bin> validate [id] [--props-file p.json] [--prop k=v]... [--json]
                                   validate props, metadata, and dry-build boundary frames
  <bin> sheet <id> [output.png] [--count 9] [--cols 3] [--scale 0.35] [--frames A-B]
              [--safe-zones] [--props-file p.json] [--prop k=v]... [--json]
                                   render a contact sheet PNG of sampled frames for quick visual QC
  <bin> render <id> [output] [--codec C] [--frames A-B] [--props-file p.json] [--prop k=v]...
               [--concurrency N] [--json]
         quality: --crf N · --preset fast · --bitrate 8M · --scale 2 · --muted · --loudnorm -14
                  --every-nth-frame N · --encoder h264_nvenc · --hw (hardware encoder fallback)
         shard  : --shard I/N renders part I of N (video only) — for several machines, then `merge`
         output: .mp4 .mkv (H.264) · .mov (ProRes; 4444+alpha if the background is transparent) · .webm (VP9)
                 .gif · folder/ or x-%05d.png (PNG sequence) · .mp3 .m4a .wav (audio only)
         codec : h264 h265 prores prores4444 vp8 vp9 gif png mp3 aac wav
         PNG   : audio is written to <folder>/audio.wav (disable with --no-audio)
  <bin> still  <id> [output.png] [--frame N] [--safe-zones] [--props-file p.json] [--prop k=v]... [--json]
  <bin> all    [folder]            render all compositions to a folder (default: out/)
  <bin> merge  <id> <output> <part>... [--props-file p.json] [--prop k=v]...
                                   join shard renders (in order) and add the composition's audio
  <bin> studio [--port 3000] [--no-watch] [--build \"cargo build ...\"]
                                   interactive browser preview (automatic hot reload)";

impl Project {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add(mut self, c: Composition) -> Self {
        self.compositions.push(c);
        self
    }

    pub fn get(&self, id: &str) -> Option<&Composition> {
        self.compositions.iter().find(|c| c.id == id)
    }

    /// Apply the props saved from Studio ([`SAVED_PROPS_FILE`]) as defaults.
    pub fn with_saved_props(mut self) -> Self {
        let saved = load_saved_props();
        self.compositions = self.compositions.into_iter().map(|c| match saved.get(&c.id) {
            Some(v) => c.with_defaults(v),
            None => c,
        }).collect();
        self
    }

    /// Run the CLI with the process arguments (props saved from Studio become the defaults).
    pub fn run(self) {
        let this = self.with_saved_props();
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Err(e) = this.run_with(&args) {
            eprintln!("error: {e}\n\n{USAGE}");
            std::process::exit(1);
        }
    }

    pub fn run_with(&self, args: &[String]) -> Result<(), String> {
        let mut positional = Vec::new();
        let mut file_props = HashMap::new();
        let mut cli_props = HashMap::new();
        let mut frames = None;
        let mut frame = 0i64;
        let mut concurrency = None;
        let mut codec = None;
        let mut sequence_audio = true;
        let mut port = 3000u16;
        let mut watch = true;
        let mut build_cmd: Option<String> = None;
        let mut quality = RenderOptions::new("");
        let mut shard: Option<(usize, usize)> = None;
        let mut json_out = false;
        let mut sheet_count = 9usize;
        let mut sheet_cols = 3u32;
        let mut scale_explicit = false;
        let mut safe_zones = false;
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut val = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
            match a.as_str() {
                "--props-file" => {
                    let path = val(a)?;
                    file_props.extend(load_props_file(&path)?);
                }
                "--prop" | "-p" => {
                    let kv = val(a)?;
                    let (k, v) = kv.split_once('=').ok_or("--prop format must be key=value")?;
                    cli_props.insert(k.to_string(), v.to_string());
                }
                "--frames" => {
                    let r = val(a)?;
                    let (s, e) = r.split_once('-').ok_or("--frames format must be A-B")?;
                    frames = Some((s.parse().map_err(|_| "start frame is not a number")?, e.parse().map_err(|_| "end frame is not a number")?));
                }
                "--frame" => frame = val(a)?.parse().map_err(|_| "--frame is not a number")?,
                "--count" => sheet_count = val(a)?.parse().map_err(|_| "--count is not a number")?,
                "--cols" => sheet_cols = val(a)?.parse().map_err(|_| "--cols is not a number")?,
                "--json" => json_out = true,
                "--codec" => {
                    let c = val(a)?;
                    codec = Some(Codec::from_name(&c).ok_or_else(|| format!("unknown codec: {c}"))?);
                }
                "--crf" => quality.crf = Some(val(a)?.parse().map_err(|_| "--crf must be a number 0-63")?),
                "--preset" => quality.preset = Some(val(a)?),
                "--loudnorm" => quality.loudnorm = Some(val(a)?.parse().map_err(|_| "--loudnorm must be a LUFS number, e.g. -14")?),
                "--safe-zones" => safe_zones = true,
                "--bitrate" => quality.bitrate = Some(val(a)?),
                "--scale" => {
                    quality.scale = val(a)?.parse().map_err(|_| "--scale is not a number")?;
                    scale_explicit = true;
                }
                "--muted" => quality.muted = true,
                "--every-nth-frame" => quality.every_nth_frame = val(a)?.parse().map_err(|_| "--every-nth-frame is not a number")?,
                "--encoder" => quality.encoder = Some(val(a)?),
                "--hw" => quality.hardware = true,
                "--shard" => {
                    let v = val(a)?;
                    let (i, n) = v.split_once('/').ok_or("--shard format must be I/N, e.g. 1/4")?;
                    let (i, n): (usize, usize) = (i.parse().map_err(|_| "--shard I is not a number")?, n.parse().map_err(|_| "--shard N is not a number")?);
                    if n == 0 || i == 0 || i > n {
                        return Err(format!("--shard {v}: need 1 <= I <= N"));
                    }
                    shard = Some((i, n));
                }
                "--no-watch" => watch = false,
                "--no-audio" => sequence_audio = false,
                "--build" => build_cmd = Some(val(a)?),
                "--port" => port = val(a)?.parse().map_err(|_| "--port is not a number")?,
                "--concurrency" => concurrency = Some(val(a)?.parse().map_err(|_| "--concurrency is not a number")?),
                "-h" | "--help" => {
                    println!("{USAGE}");
                    return Ok(());
                }
                _ => positional.push(a.clone()),
            }
        }
        let mut props = file_props;
        props.extend(cli_props);
        let comp = |id: Option<&String>| -> Result<&Composition, String> {
            let id = id.ok_or("composition id is required")?;
            self.get(id).ok_or_else(|| format!("composition '{id}' does not exist (try `list`)"))
        };
        match positional.first().map(String::as_str) {
            None | Some("list") => {
                if json_out {
                    let items: Vec<serde_json::Value> = self
                        .compositions
                        .iter()
                        .map(|c| {
                            let r = c.resolve(&props);
                            let (c2, err) = match &r {
                                Ok((resolved, _)) => (resolved, None),
                                Err(e) => (c, Some(e.as_str())),
                            };
                            serde_json::json!({
                                "id": c.id,
                                "width": c2.width,
                                "height": c2.height,
                                "fps": c2.fps,
                                "duration": c2.duration,
                                "duration_seconds": c2.duration as f64 / c2.fps as f64,
                                "transparent": c2.background.a < 255,
                                "schema": c.schema.iter().map(prop_spec_json).collect::<Vec<_>>(),
                                "error": err,
                            })
                        })
                        .collect();
                    println!("{}", serde_json::to_string_pretty(&items).map_err(|e| e.to_string())?);
                    return Ok(());
                }
                println!("Compositions:");
                for c in &self.compositions {
                    let r = c.resolve(&props).map(|r| r.0);
                    let c2 = r.as_ref().unwrap_or(c);
                    println!(
                        "  {:<16} {}x{} @ {}fps, {} frames ({:.2}s)",
                        c.id, c2.width, c2.height, c2.fps, c2.duration, c2.duration as f32 / c2.fps
                    );
                    for s in &c.schema {
                        let kind = match &s.kind {
                            PropKind::Text => "text".to_string(),
                            PropKind::Number { min, max, .. } => match (min, max) {
                                (Some(a), Some(b)) => format!("number {a}..{b}"),
                                _ => "number".into(),
                            },
                            PropKind::Color => "colour".into(),
                            PropKind::Select(o) => format!("choice: {}", o.join("|")),
                            PropKind::Bool => "bool".into(),
                        };
                        println!("      --prop {:<34} ({kind})", format!("{}={}", s.key, s.default));
                    }
                    if let Err(e) = r {
                        println!("      ⚠ {e}");
                    }
                }
                Ok(())
            }
            Some("inspect") => {
                let c = comp(positional.get(1))?;
                let (resolved, final_props) = c.resolve(&props)?;
                let seqs = crate::timeline::collect(&resolved, &final_props);
                let tracks = resolved.all_audio(&final_props);
                if json_out {
                    let obj = serde_json::json!({
                        "id": resolved.id,
                        "width": resolved.width,
                        "height": resolved.height,
                        "fps": resolved.fps,
                        "duration": resolved.duration,
                        "duration_seconds": resolved.duration as f64 / resolved.fps as f64,
                        "transparent": resolved.background.a < 255,
                        "props": *final_props,
                        "schema": resolved.schema.iter().map(prop_spec_json).collect::<Vec<_>>(),
                        "sequences": seqs.iter().map(|s| serde_json::json!({
                            "name": s.name,
                            "from": s.from,
                            "duration": s.duration,
                            "depth": s.depth,
                        })).collect::<Vec<_>>(),
                        "audio_tracks": tracks.len(),
                    });
                    println!("{}", serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?);
                } else {
                    println!(
                        "{}: {}x{} @ {}fps, {} frames ({:.2}s), {} sequence(s), {} audio track(s)",
                        resolved.id,
                        resolved.width,
                        resolved.height,
                        resolved.fps,
                        resolved.duration,
                        resolved.duration as f32 / resolved.fps,
                        seqs.len(),
                        tracks.len()
                    );
                    for s in &seqs {
                        let indent = "  ".repeat(s.depth + 1);
                        let name = s.name.as_deref().unwrap_or("<unnamed>");
                        println!("{indent}{name}: frames {}..{} ({}f)", s.from, s.from + s.duration, s.duration);
                    }
                }
                Ok(())
            }
            Some("validate") => {
                let targets: Vec<&Composition> = match positional.get(1) {
                    Some(id) => vec![comp(Some(id))?],
                    None => self.compositions.iter().collect(),
                };
                let mut results = Vec::new();
                let mut all_ok = true;
                for c in targets {
                    let res = c.resolve(&props).map(|(resolved, p)| {
                        // Dry-evaluate first and last frame node trees to catch runtime panics/missing assets early.
                        let _ = (resolved.component)(&resolved.ctx(0, &p));
                        if resolved.duration > 1 {
                            let _ = (resolved.component)(&resolved.ctx(resolved.duration - 1, &p));
                        }
                        resolved
                    });
                    match res {
                        Ok(r) => results.push(serde_json::json!({
                            "id": c.id,
                            "ok": true,
                            "width": r.width,
                            "height": r.height,
                            "fps": r.fps,
                            "duration": r.duration,
                        })),
                        Err(e) => {
                            all_ok = false;
                            results.push(serde_json::json!({
                                "id": c.id,
                                "ok": false,
                                "error": e,
                            }));
                        }
                    }
                }
                if json_out {
                    println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "ok": all_ok, "compositions": results })).map_err(|e| e.to_string())?);
                } else {
                    for r in &results {
                        let id = r["id"].as_str().unwrap_or("");
                        if r["ok"].as_bool().unwrap_or(false) {
                            println!("✔ {id} ({}x{} @ {}fps, {}f)", r["width"], r["height"], r["fps"], r["duration"]);
                        } else {
                            println!("✖ {id}: {}", r["error"].as_str().unwrap_or("invalid"));
                        }
                    }
                }
                if all_ok { Ok(()) } else { Err("validation failed".into()) }
            }
            Some("sheet") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).cloned().unwrap_or_else(|| format!("out/{}-sheet.png", c.id));
                ensure_parent(&out)?;
                let (resolved, _) = c.resolve(&props)?;
                let (start, end) = frames.unwrap_or((0, resolved.duration - 1));
                if start > end || end >= resolved.duration || start < 0 {
                    return Err(format!("frame range {start}-{end} is invalid (duration {})", resolved.duration));
                }
                let span = (end - start + 1) as usize;
                let count = sheet_count.max(1).min(span);
                let sample_frames: Vec<i64> = if count == 1 {
                    vec![start]
                } else {
                    (0..count)
                        .map(|i| start + ((end - start) as f64 * i as f64 / (count - 1) as f64).round() as i64)
                        .collect()
                };
                let scale = if scale_explicit { quality.scale } else { 0.35 };
                let t0 = Instant::now();
                let (sw, sh) = c.render_contact_sheet_with(&sample_frames, sheet_cols, scale, &props, safe_zones, true, Path::new(&out))?;
                if json_out {
                    let obj = serde_json::json!({
                        "ok": true,
                        "composition": c.id,
                        "output": out,
                        "width": sw,
                        "height": sh,
                        "cols": sheet_cols.min(sample_frames.len() as u32),
                        "frames": sample_frames,
                        "scale": scale,
                        "elapsed_sec": (t0.elapsed().as_secs_f64() * 1000.0).round() / 1000.0,
                    });
                    println!("{}", serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?);
                } else {
                    println!("✔ {out} ({sw}x{sh}, {} frames, {:.1}s)", sample_frames.len(), t0.elapsed().as_secs_f32());
                }
                Ok(())
            }
            Some("render") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).cloned().unwrap_or_else(|| format!("out/{}.mp4", c.id));
                ensure_parent(&out)?;
                let t0 = Instant::now();
                let mut frames = frames;
                let mut muted = quality.muted;
                let resolved = c.resolve(&props)?.0;
                if let Some((i, n)) = shard {
                    let range = frames.unwrap_or((0, resolved.duration - 1));
                    frames = Some(shard_range(range, i, n).ok_or_else(|| format!("shard {i}/{n} is empty: the range has fewer frames than shards"))?);
                    // Audio is added once by `merge` (no gaps at the joins).
                    muted = true;
                }
                let quiet = quality.quiet || json_out;
                c.render_video(&RenderOptions { frames, props, concurrency, codec, sequence_audio, muted, quiet, ..quality.with_output(&out) })?;
                let elapsed = t0.elapsed().as_secs_f64();
                if json_out {
                    let (w, h) = resolved.output_size(quality.scale);
                    let (s, e) = frames.unwrap_or((0, resolved.duration - 1));
                    let nth = quality.every_nth_frame.max(1) as i64;
                    let rendered_frames = ((e - s) / nth) + 1;
                    let bytes = std::fs::metadata(&out).map(|m| m.len()).ok();
                    let obj = serde_json::json!({
                        "ok": true,
                        "composition": c.id,
                        "output": out,
                        "width": w,
                        "height": h,
                        "fps": resolved.fps / nth as f32,
                        "frames": rendered_frames,
                        "elapsed_sec": (elapsed * 1000.0).round() / 1000.0,
                        "bytes": bytes,
                    });
                    println!("{}", serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?);
                } else {
                    println!("✔ {out} ({:.1}s)", elapsed as f32);
                }
                Ok(())
            }
            Some("still") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).cloned().unwrap_or_else(|| format!("out/{}-{frame}.png", c.id));
                ensure_parent(&out)?;
                let resolved = c.resolve(&props)?.0;
                c.render_still_with(frame, &props, safe_zones, Path::new(&out))?;
                if json_out {
                    let obj = serde_json::json!({
                        "ok": true,
                        "composition": c.id,
                        "frame": frame,
                        "output": out,
                        "width": resolved.width,
                        "height": resolved.height,
                    });
                    println!("{}", serde_json::to_string_pretty(&obj).map_err(|e| e.to_string())?);
                } else {
                    println!("✔ {out}");
                }
                Ok(())
            }
            Some("all") => {
                let dir = positional.get(1).cloned().unwrap_or_else(|| "out".into());
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                for c in &self.compositions {
                    let out = format!("{dir}/{}.mp4", c.id);
                    c.render_video(&RenderOptions { props: props.clone(), concurrency, ..quality.with_output(&out) })?;
                    println!("✔ {out}");
                }
                Ok(())
            }
            Some("studio") => {
                use crate::studio;
                let is_child = std::env::var_os(studio::CHILD_ENV).is_some();
                let build = build_cmd
                    .map(|b| b.split_whitespace().map(String::from).collect::<Vec<_>>())
                    .or_else(|| std::env::current_exe().ok().and_then(|e| studio::infer_build_command(&e)));
                let roots: Vec<PathBuf> = ["src", "examples", "benches", "Cargo.toml", "assets"]
                    .iter()
                    .map(PathBuf::from)
                    .filter(|p| p.exists())
                    .collect();
                match build {
                    Some(b) if watch && !is_child && !b.is_empty() && Path::new("Cargo.toml").exists() => studio::supervise(port, b, roots),
                    _ => {
                        if watch && !is_child {
                            eprintln!("  (hot reload disabled: run from a Cargo project folder, or pass --build \"cargo build ...\")");
                        }
                        studio::serve(self, port)
                    }
                }
            }
            Some("merge") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).ok_or("merge needs an output file")?;
                let parts = &positional[3.min(positional.len())..];
                if parts.is_empty() {
                    return Err("merge needs the shard files, in order".into());
                }
                ensure_parent(out)?;
                c.merge(parts, Path::new(out), &props, &quality.ffmpeg)?;
                println!("✔ {out}");
                Ok(())
            }
            Some(other) => Err(format!("unknown command: {other}")),
        }
    }
}

/// Frames of shard `i` (1-based) out of `n` for an inclusive range — contiguous, sizes differ by at most 1.
///
/// ```
/// use rustmotion::project::shard_range;
/// assert_eq!(shard_range((0, 9), 1, 3), Some((0, 2)));
/// assert_eq!(shard_range((0, 9), 2, 3), Some((3, 5)));
/// assert_eq!(shard_range((0, 9), 3, 3), Some((6, 9)));
/// ```
pub fn shard_range((start, end): (i64, i64), i: usize, n: usize) -> Option<(i64, i64)> {
    let total = end - start + 1;
    if n == 0 || i == 0 || i > n || total < n as i64 {
        return None;
    }
    let (n, i) = (n as i64, i as i64 - 1);
    let a = start + total * i / n;
    let b = start + total * (i + 1) / n - 1;
    Some((a, b))
}

impl Composition {
    /// Join shard renders (same codec, made with `--shard`) without re-encoding the video,
    /// then add the composition's audio once — like the merge step of Remotion Lambda.
    pub fn merge(&self, parts: &[String], out: &Path, props: &HashMap<String, String>, ffmpeg: &str) -> Result<(), String> {
        let (c, props) = self.resolve(props)?;
        let dir = std::env::temp_dir().join(format!("rustmotion-merge-{}", std::process::id()));
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let list = dir.join("parts.txt");
        let mut txt = String::new();
        for p in parts {
            let abs = std::fs::canonicalize(p).map_err(|e| format!("{p}: {e}"))?;
            txt += &format!("file '{}'\n", abs.to_string_lossy().replace('\\', "/").replace('\'', "'\\''"));
        }
        std::fs::write(&list, txt).map_err(|e| e.to_string())?;
        let run = |args: Vec<String>| -> Result<(), String> {
            let st = Command::new(ffmpeg).args(&args).status().map_err(|e| format!("failed to run ffmpeg: {e}"))?;
            if st.success() { Ok(()) } else { Err(format!("ffmpeg exited with status {st}")) }
        };
        let ext = out.extension().and_then(|e| e.to_str()).unwrap_or("mp4");
        let joined = dir.join(format!("joined.{ext}"));
        let mut args: Vec<String> = ["-y", "-loglevel", "error", "-f", "concat", "-safe", "0", "-i"].map(String::from).to_vec();
        args.push(list.to_string_lossy().into_owned());
        args.extend(["-c", "copy"].map(String::from));
        args.push(joined.to_string_lossy().into_owned());
        let result = (|| {
            run(args)?;
            let tracks = c.all_audio(&props);
            let codec = Codec::from_path(out, c.background.a < 255);
            if tracks.is_empty() || !codec.has_audio() {
                std::fs::copy(&joined, out).map_err(|e| e.to_string())?;
                return Ok(());
            }
            let wav = dir.join("audio.wav");
            c.render_resolved(&RenderOptions { output: wav.clone(), codec: Some(Codec::Wav), quiet: true, ffmpeg: ffmpeg.into(), ..RenderOptions::new("") }, &props)?;
            let mut a: Vec<String> = ["-y", "-loglevel", "error", "-i"].map(String::from).to_vec();
            a.push(joined.to_string_lossy().into_owned());
            a.push("-i".into());
            a.push(wav.to_string_lossy().into_owned());
            a.extend(["-map", "0:v", "-map", "1:a", "-c:v", "copy", "-shortest"].map(String::from));
            a.extend(codec.audio_args().iter().map(|s| s.to_string()));
            a.push(out.to_string_lossy().into_owned());
            run(a)
        })();
        let _ = std::fs::remove_dir_all(&dir);
        result
    }
}

fn load_props_file(path: &str) -> Result<HashMap<String, String>, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("failed to read --props-file {path}: {e}"))?;
    let val: serde_json::Value = serde_json::from_str(&text).map_err(|e| format!("invalid JSON in {path}: {e}"))?;
    let obj = val.as_object().ok_or_else(|| format!("{path}: root JSON value must be an object"))?;
    let mut out = HashMap::with_capacity(obj.len());
    for (k, v) in obj {
        let s = match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => continue,
            other => other.to_string(),
        };
        out.insert(k.clone(), s);
    }
    Ok(out)
}

fn prop_spec_json(s: &PropSpec) -> serde_json::Value {
    match &s.kind {
        PropKind::Text => serde_json::json!({ "key": s.key, "kind": "text", "default": s.default }),
        PropKind::Number { min, max, step } => serde_json::json!({
            "key": s.key, "kind": "number", "default": s.default, "min": min, "max": max, "step": step
        }),
        PropKind::Color => serde_json::json!({ "key": s.key, "kind": "color", "default": s.default }),
        PropKind::Select(opts) => serde_json::json!({ "key": s.key, "kind": "select", "default": s.default, "options": opts }),
        PropKind::Bool => serde_json::json!({ "key": s.key, "kind": "bool", "default": s.default }),
    }
}

fn ensure_parent(out: &str) -> Result<(), String> {
    if let Some(p) = Path::new(out).parent() {
        if !p.as_os_str().is_empty() {
            std::fs::create_dir_all(p).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod agent_cli_tests {
    use super::*;
    use crate::node::{fill_frame, ken_burns, vignette};

    #[test]
    fn contact_sheet_and_helpers_work() {
        let img = Arc::new(Pixmap::new(16, 16).unwrap());
        let comp = Composition::new("Demo", 64, 36, 30.0, 30, move |ctx| {
            crate::node::group([
                fill_frame(ctx, Color::hex("#0f172a")),
                ken_burns(&img, ctx, 1.0, 1.2, -10.0, -5.0),
                vignette(ctx, 0.05, 0.7),
            ])
        })
        .prop_number("seconds", 1.0, Some(0.5), Some(10.0));
        let out = std::env::temp_dir().join(format!("rustmotion-sheet-test-{}.png", std::process::id()));
        let (sw, sh) = comp.render_contact_sheet(&[0, 15, 29], 2, 0.5, &HashMap::new(), &out).unwrap();
        assert_eq!((sw, sh), (32 * 2 + 2, 18 * 2 + 2));
        assert!(out.exists());
        let _ = std::fs::remove_file(&out);
    }

    #[test]
    fn cli_json_validate_and_props_file() {
        let p = Project::new().add(
            Composition::new("Test", 100, 100, 30.0, 10, |ctx| fill_frame(ctx, ctx.prop_color("bg")))
                .prop_color("bg", "#112233")
                .prop_number("n", 5.0, Some(1.0), Some(10.0)),
        );
        let props_path = std::env::temp_dir().join(format!("rustmotion-props-test-{}.json", std::process::id()));
        std::fs::write(&props_path, r##"{"bg":"#ff0000","n":7}"##).unwrap();
        let path_str = props_path.to_string_lossy().into_owned();
        p.run_with(&["list".into(), "--json".into()]).unwrap();
        p.run_with(&["inspect".into(), "Test".into(), "--props-file".into(), path_str.clone(), "--json".into()]).unwrap();
        p.run_with(&["validate".into(), "--props-file".into(), path_str.clone(), "--json".into()]).unwrap();
        let bad = p.run_with(&["validate".into(), "--prop".into(), "n=99".into(), "--json".into()]);
        assert!(bad.is_err());
        let _ = std::fs::remove_file(&props_path);
    }
}
