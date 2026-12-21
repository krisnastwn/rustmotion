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
            if !(m.fps > 0.0) {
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

    /// Add an audio track (see [`Audio`]).
    pub fn audio(mut self, a: Audio) -> Self {
        self.audio.push(a);
        self
    }

    fn ctx(&self, frame: i64, props: &Arc<HashMap<String, String>>) -> Ctx {
        Ctx { frame, global_frame: frame, fps: self.fps, width: self.width, height: self.height, duration: self.duration, props: props.clone() }
    }

    pub(crate) fn merged_props(&self, overrides: &HashMap<String, String>) -> Arc<HashMap<String, String>> {
        let mut p = self.default_props.clone();
        p.extend(overrides.iter().map(|(k, v)| (k.clone(), v.clone())));
        Arc::new(p)
    }

    fn render_with(&self, frame: i64, props: &Arc<HashMap<String, String>>) -> Pixmap {
        self.render_scaled(frame, props, 1.0)
    }

    /// Render with a scale factor (e.g. 0.5 for a faster preview).
    pub fn render_scaled(&self, frame: i64, props: &Arc<HashMap<String, String>>, scale: f32) -> Pixmap {
        let w = ((self.width as f32 * scale).round() as u32).max(1);
        let h = ((self.height as f32 * scale).round() as u32).max(1);
        let mut pm = Pixmap::new(w, h).expect("invalid canvas size");
        let bg = self.background;
        pm.fill(tiny_skia::Color::from_rgba8(bg.r, bg.g, bg.b, bg.a));
        let ctx = self.ctx(frame, props);
        let node = (self.component)(&ctx);
        draw(&node, &mut pm, Transform::from_scale(scale, scale), 1.0, &ctx);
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
        let (c, p) = self.resolve(props)?;
        if frame < 0 || frame >= c.duration {
            return Err(format!("frame {frame} is outside the duration ({} frames)", c.duration));
        }
        c.render_with(frame, &p).save_png(out).map_err(|e| e.to_string())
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
        let transparent = self.background.a < 255;
        let codec = opts.codec.unwrap_or_else(|| Codec::from_path(&opts.output, transparent));
        if codec == Codec::PngSequence {
            return self.render_png_sequence(opts, props, start, end);
        }
        let audio_only = codec.is_audio_only();
        let frames_total = end - start + 1;
        let secs = frames_total as f32 / self.fps;

        let mut args: Vec<String> = ["-y", "-loglevel", "error"].map(String::from).to_vec();
        if audio_only {
            // A silent track the length of the composition as the base of the mix.
            let full = self.duration as f32 / self.fps;
            args.extend(["-f", "lavfi", "-t", &format!("{full:.4}"), "-i", "anullsrc=r=44100:cl=stereo"].map(String::from));
        } else {
            args.extend(["-f", "rawvideo", "-pix_fmt", "rgba"].map(String::from));
            args.extend(["-s".into(), format!("{}x{}", self.width, self.height), "-r".into(), format!("{}", self.fps), "-i".into(), "-".into()]);
        }
        let mut temp_files = Vec::new();
        if codec.has_audio() && (audio_only || !self.audio.is_empty()) {
            // Mix with the composition's original timing (fades and volume_fn stay intact), then cut
            // the mix to the rendered range — identical to a slice of the full render.
            let (inputs, filter, temps) = audio::ffmpeg_args(&self.audio, self.fps, self.duration, audio_only, start as f32 / self.fps);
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
            args.extend(codec.video_args(transparent));
        }
        args.push(opts.output.to_string_lossy().into_owned());

        let mut child = Command::new(&opts.ffmpeg)
            .args(&args)
            .stdin(if audio_only { Stdio::null() } else { Stdio::piped() })
            .spawn()
            .map_err(|e| format!("failed to run ffmpeg ({}): {e}", opts.ffmpeg))?;

        let result = if audio_only { Ok(()) } else { self.pipe_frames(&mut child, opts, props, start, end, transparent) };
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

    /// Render in parallel per chunk, sending frames in order to ffmpeg's stdin.
    fn pipe_frames(&self, child: &mut std::process::Child, opts: &RenderOptions, props: &Arc<HashMap<String, String>>, start: i64, end: i64, transparent: bool) -> Result<(), String> {
        let mut stdin = child.stdin.take().ok_or("ffmpeg stdin is not available")?;
        let pool = self.pool(opts)?;
        let chunk = (pool.current_num_threads() * 4) as i64;
        let t0 = Instant::now();
        let mut f = start;
        while f <= end {
            opts.check_cancel()?;
            let upto = (f + chunk - 1).min(end);
            let frames: Vec<Pixmap> = pool.install(|| {
                (f..=upto)
                    .into_par_iter()
                    .map(|i| {
                        let mut pm = self.render_with(i, props);
                        if transparent {
                            demultiply(&mut pm);
                        }
                        pm
                    })
                    .collect()
            });
            for pm in &frames {
                stdin.write_all(pm.data()).map_err(|e| format!("ffmpeg stopped: {e}"))?;
            }
            self.progress(opts, upto - start + 1, end - start + 1, t0);
            f = upto + 1;
        }
        Ok(())
    }

    /// Write each frame as a PNG (with alpha). File names use the original frame number.
    fn render_png_sequence(&self, opts: &RenderOptions, props: &Arc<HashMap<String, String>>, start: i64, end: i64) -> Result<(), String> {
        let pattern = png_pattern(&opts.output);
        if let Some(dir) = Path::new(&format_frame(&pattern, 0)).parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
        }
        let pool = self.pool(opts)?;
        let chunk = (pool.current_num_threads() * 4) as i64;
        let t0 = Instant::now();
        let mut f = start;
        while f <= end {
            opts.check_cancel()?;
            let upto = (f + chunk - 1).min(end);
            pool.install(|| {
                (f..=upto).into_par_iter().try_for_each(|i| {
                    let path = format_frame(&pattern, i);
                    self.render_with(i, props).save_png(&path).map_err(|e| format!("{path}: {e}"))
                })
            })?;
            self.progress(opts, upto - start + 1, end - start + 1, t0);
            f = upto + 1;
        }
        if !opts.quiet {
            eprintln!();
        }
        // A PNG sequence can't carry audio: write audio.wav in the same folder
        // (same start and duration as the rendered frame range).
        if !self.audio.is_empty() && opts.sequence_audio {
            let dir = Path::new(&format_frame(&pattern, 0)).parent().map(Path::to_path_buf).unwrap_or_default();
            let wav = dir.join("audio.wav");
            self.render_resolved(&RenderOptions { output: wav.clone(), codec: Some(Codec::Wav), quiet: true, on_progress: None, ..opts.clone() }, props)?;
            if !opts.quiet {
                eprintln!("  + audio: {}", wav.display());
            }
        }
        Ok(())
    }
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

    fn video_args(self, transparent: bool) -> Vec<String> {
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
        v.into_iter().map(String::from).collect()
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
        }
    }

    /// Progress callback.
    pub fn on_progress(mut self, f: impl Fn(RenderProgress) + Send + Sync + 'static) -> Self {
        self.on_progress = Some(Arc::new(f));
        self
    }

    fn check_cancel(&self) -> Result<(), String> {
        match &self.cancel {
            Some(c) if c.load(Ordering::Relaxed) => Err("render dibatalkan".into()),
            _ => Ok(()),
        }
    }
}

/// A set of compositions + the CLI (like `Root.tsx` + `npx remotion render`).
#[derive(Default)]
pub struct Project {
    pub compositions: Vec<Composition>,
}

const USAGE: &str = "\
Usage:
  <bin> list
  <bin> render <id> [output] [--codec C] [--frames A-B] [--prop k=v]... [--concurrency N]
         output: .mp4 .mkv (H.264) · .mov (ProRes; 4444+alpha if the background is transparent) · .webm (VP9)
                 .gif · folder/ or x-%05d.png (PNG sequence) · .mp3 .m4a .wav (audio only)
         codec : h264 h265 prores prores4444 vp8 vp9 gif png mp3 aac wav
         PNG   : audio is written to <folder>/audio.wav (disable with --no-audio)
  <bin> still  <id> [output.png] [--frame N] [--prop k=v]...
  <bin> all    [folder]            render all compositions to a folder (default: out/)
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

    /// Run the CLI with the process arguments.
    pub fn run(self) {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Err(e) = self.run_with(&args) {
            eprintln!("error: {e}\n\n{USAGE}");
            std::process::exit(1);
        }
    }

    pub fn run_with(&self, args: &[String]) -> Result<(), String> {
        let mut positional = Vec::new();
        let mut props = HashMap::new();
        let mut frames = None;
        let mut frame = 0i64;
        let mut concurrency = None;
        let mut codec = None;
        let mut sequence_audio = true;
        let mut port = 3000u16;
        let mut watch = true;
        let mut build_cmd: Option<String> = None;
        let mut it = args.iter();
        while let Some(a) = it.next() {
            let mut val = |name: &str| it.next().cloned().ok_or_else(|| format!("{name} needs a value"));
            match a.as_str() {
                "--prop" | "-p" => {
                    let kv = val(a)?;
                    let (k, v) = kv.split_once('=').ok_or("--prop format must be key=value")?;
                    props.insert(k.to_string(), v.to_string());
                }
                "--frames" => {
                    let r = val(a)?;
                    let (s, e) = r.split_once('-').ok_or("--frames format must be A-B")?;
                    frames = Some((s.parse().map_err(|_| "start frame is not a number")?, e.parse().map_err(|_| "end frame is not a number")?));
                }
                "--frame" => frame = val(a)?.parse().map_err(|_| "--frame is not a number")?,
                "--codec" => {
                    let c = val(a)?;
                    codec = Some(Codec::from_name(&c).ok_or_else(|| format!("unknown codec: {c}"))?);
                }
                "--no-watch" => watch = false,
                "--no-audio" => sequence_audio = false,
                "--build" => build_cmd = Some(val(a)?),
                "--port" => port = val(a)?.parse().map_err(|_| "--port bukan angka")?,
                "--concurrency" => concurrency = Some(val(a)?.parse().map_err(|_| "--concurrency bukan angka")?),
                "-h" | "--help" => {
                    println!("{USAGE}");
                    return Ok(());
                }
                _ => positional.push(a.clone()),
            }
        }
        let comp = |id: Option<&String>| -> Result<&Composition, String> {
            let id = id.ok_or("composition id is required")?;
            self.get(id).ok_or_else(|| format!("composition '{id}' does not exist (try `list`)"))
        };
        match positional.first().map(String::as_str) {
            None | Some("list") => {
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
            Some("render") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).cloned().unwrap_or_else(|| format!("out/{}.mp4", c.id));
                ensure_parent(&out)?;
                let t0 = Instant::now();
                c.render_video(&RenderOptions { frames, props, concurrency, codec, sequence_audio, ..RenderOptions::new(&out) })?;
                println!("✔ {out} ({:.1}s)", t0.elapsed().as_secs_f32());
                Ok(())
            }
            Some("still") => {
                let c = comp(positional.get(1))?;
                let out = positional.get(2).cloned().unwrap_or_else(|| format!("out/{}-{frame}.png", c.id));
                ensure_parent(&out)?;
                c.render_still(frame, &props, Path::new(&out))?;
                println!("✔ {out}");
                Ok(())
            }
            Some("all") => {
                let dir = positional.get(1).cloned().unwrap_or_else(|| "out".into());
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                for c in &self.compositions {
                    let out = format!("{dir}/{}.mp4", c.id);
                    c.render_video(&RenderOptions { props: props.clone(), concurrency, ..RenderOptions::new(&out) })?;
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
            Some(other) => Err(format!("unknown command: {other}")),
        }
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
