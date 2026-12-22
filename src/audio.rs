//! Audio tracks for a composition (like `<Audio>` in Remotion), mixed by ffmpeg.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

/// Volume curve: takes the frame relative to the clip start and returns a volume multiplier.
pub type VolumeFn = Arc<dyn Fn(i64) -> f32 + Send + Sync>;

/// One audio clip placed on the composition timeline.
#[derive(Clone)]
pub struct Audio {
    pub path: String,
    /// Composition frame at which the audio starts.
    pub from: i64,
    /// Playback length (frames); `None` = until the end of the composition.
    pub duration: Option<i64>,
    /// Trim the start of the audio file (seconds).
    pub trim_start: f32,
    pub volume: f32,
    /// Fade in/out in seconds.
    pub fade_in: f32,
    pub fade_out: f32,
    pub looped: bool,
    /// Per-frame volume curve (multiplied with `volume` and the fades).
    pub volume_fn: Option<VolumeFn>,
    /// Playback speed (2 = twice as fast); pitch is kept.
    pub playback_rate: f32,
    /// Pitch shift in semitones (+12 = an octave up); speed is kept.
    pub pitch: f32,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("path", &self.path)
            .field("from", &self.from)
            .field("duration", &self.duration)
            .field("trim_start", &self.trim_start)
            .field("volume", &self.volume)
            .field("fade_in", &self.fade_in)
            .field("fade_out", &self.fade_out)
            .field("looped", &self.looped)
            .field("volume_fn", &self.volume_fn.is_some())
            .field("playback_rate", &self.playback_rate)
            .field("pitch", &self.pitch)
            .finish()
    }
}

impl Audio {
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            from: 0,
            duration: None,
            trim_start: 0.0,
            volume: 1.0,
            fade_in: 0.0,
            fade_out: 0.0,
            looped: false,
            volume_fn: None,
            playback_rate: 1.0,
            pitch: 0.0,
        }
    }

    /// Playback speed (like `playbackRate`): 2 = twice as fast, 0.5 = half. Pitch is preserved.
    pub fn playback_rate(mut self, r: f32) -> Self {
        self.playback_rate = r.clamp(0.0625, 16.0);
        self
    }

    /// Shift the pitch by `semitones` without changing the speed.
    pub fn pitch(mut self, semitones: f32) -> Self {
        self.pitch = semitones.clamp(-24.0, 24.0);
        self
    }

    /// Volume that changes per frame (like `volume={(f) => ...}` in Remotion).
    /// `frame` counts from the start of the clip.
    ///
    /// ```
    /// use rustmotion::prelude::*;
    /// // Ducking: the music dips between frames 60–120 while the narration plays.
    /// let a = Audio::new("music.mp3").volume_fn(|f| interpolate_clamped(f as f32, &[50.0, 60.0, 120.0, 130.0], &[1.0, 0.25, 0.25, 1.0]));
    /// ```
    pub fn volume_fn(mut self, f: impl Fn(i64) -> f32 + Send + Sync + 'static) -> Self {
        self.volume_fn = Some(Arc::new(f));
        self
    }

    /// Final volume at clip frame `local` (without fades).
    pub fn volume_at(&self, local: i64) -> f32 {
        self.volume * self.volume_fn.as_ref().map_or(1.0, |f| f(local).max(0.0))
    }

    /// End of the clip that is actually audible: capped to the file length (unless `looped`).
    pub fn audible_end(&self, comp_duration: i64, fps: f32) -> i64 {
        let end = self.end(comp_duration);
        if self.looped {
            return end;
        }
        match probe_duration(&self.path) {
            Some(d) => end.min(self.from + ((d - self.trim_start).max(0.0) / self.playback_rate * fps).ceil() as i64),
            None => end,
        }
    }
    pub fn from(mut self, frame: i64) -> Self {
        self.from = frame;
        self
    }
    pub fn duration(mut self, frames: i64) -> Self {
        self.duration = Some(frames);
        self
    }
    pub fn trim_start(mut self, seconds: f32) -> Self {
        self.trim_start = seconds;
        self
    }
    pub fn volume(mut self, v: f32) -> Self {
        self.volume = v.max(0.0);
        self
    }
    pub fn fade_in(mut self, seconds: f32) -> Self {
        self.fade_in = seconds;
        self
    }
    pub fn fade_out(mut self, seconds: f32) -> Self {
        self.fade_out = seconds;
        self
    }
    /// Loop the audio file continuously.
    pub fn looped(mut self) -> Self {
        self.looped = true;
        self
    }

    /// End of the clip (composition frame, exclusive).
    pub fn end(&self, comp_duration: i64) -> i64 {
        self.duration.map_or(comp_duration, |d| (self.from + d).min(comp_duration))
    }
}

/// Duration of an audio/video file (seconds) via ffprobe; results are cached.
pub fn probe_duration(path: &str) -> Option<f32> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<f32>>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok()?.get(path) {
        return *v;
    }
    let v = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-show_entries", "format=duration", "-of", "default=nw=1:nk=1", path])
        .output()
        .ok()
        .and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f32>().ok());
    cache.lock().ok()?.insert(path.to_string(), v);
    v
}

/// Whether a media file has an audio stream (via ffprobe; cached).
pub fn has_audio_stream(path: &str) -> bool {
    static CACHE: OnceLock<Mutex<HashMap<String, bool>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(v) = cache.lock().ok().and_then(|c| c.get(path).copied()) {
        return v;
    }
    let v = std::process::Command::new("ffprobe")
        .args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0", path])
        .output()
        .is_ok_and(|o| o.status.success() && !String::from_utf8_lossy(&o.stdout).trim().is_empty());
    if let Ok(mut c) = cache.lock() {
        c.insert(path.to_string(), v);
    }
    v
}

/// `atempo` only accepts 0.5..=100 per instance: chain several for larger changes.
fn atempo_chain(mut r: f32) -> String {
    let mut parts = Vec::new();
    while r < 0.5 {
        parts.push("atempo=0.5".to_string());
        r /= 0.5;
    }
    while r > 100.0 {
        parts.push("atempo=100".to_string());
        r /= 100.0;
    }
    if (r - 1.0).abs() > 1e-4 {
        parts.push(format!("atempo={r:.6}"));
    }
    parts.join(",")
}

/// Rate of volume commands (per second) for the volume curve — fine enough to avoid "crackling".
const VOLUME_RATE: f32 = 100.0;

/// Write the `asendcmd` command file for a volume curve; linear interpolation between frames.
fn write_volume_cmds(a: &Audio, label: &str, frames: i64, fps: f32, path: &std::path::Path) -> std::io::Result<()> {
    let mut out = String::new();
    let steps = ((frames as f32 / fps) * VOLUME_RATE).ceil() as i64;
    let mut last = f32::NAN;
    for i in 0..=steps {
        let t = i as f32 / VOLUME_RATE;
        let fr = t * fps;
        let f0 = fr.floor() as i64;
        let k = fr - f0 as f32;
        let v = a.volume_at(f0) * (1.0 - k) + a.volume_at(f0 + 1) * k;
        if (v - last).abs() > 0.0005 || i == 0 {
            out += &format!("{t:.4} {label} volume {v:.5};\n");
            last = v;
        }
    }
    std::fs::write(path, out)
}

/// ffmpeg input arguments and `-filter_complex` for mixing all tracks.
/// The video input is assumed to be index 0; audio starts at index 1.
/// Also returns temporary files that must be deleted after rendering.
/// If `with_base`, input 0 is a silent track that is mixed in (for audio-only export).
/// `cut` (seconds) trims the start of the mix (for partial-frame renders).
/// If `loudnorm` is `Some(target_lufs)` (e.g. `-14.0`), appends an EBU R128 `loudnorm` filter.
pub(crate) fn ffmpeg_args(tracks: &[Audio], fps: f32, comp_duration: i64, with_base: bool, cut: f32, loudnorm: Option<f32>) -> (Vec<String>, Option<String>, Vec<std::path::PathBuf>) {
    let mut temps = Vec::new();
    let mut inputs = Vec::new();
    let mut filters = Vec::new();
    let mut labels = String::new();
    let mut n = 0;
    for a in tracks {
        let end = a.end(comp_duration);
        if end <= a.from {
            continue;
        }
        if a.looped {
            inputs.extend(["-stream_loop".into(), "-1".into()]);
        }
        inputs.extend(["-i".into(), a.path.clone()]);
        let len = (end - a.from) as f32 / fps;
        // Seconds of the source consumed: more than `len` when sped up.
        let src_len = len * a.playback_rate;
        let mut f = format!("[{}:a]atrim=start={:.4}:duration={src_len:.4},asetpts=PTS-STARTPTS", n + 1, a.trim_start);
        let tempo = atempo_chain(a.playback_rate);
        if !tempo.is_empty() {
            f += &format!(",{tempo}");
        }
        if a.pitch.abs() > 1e-3 {
            let k = 2f32.powf(a.pitch / 12.0);
            f += &format!(",aresample=48000,asetrate={:.2},aresample=48000", 48000.0 * k);
            let back = atempo_chain(1.0 / k);
            if !back.is_empty() {
                f += &format!(",{back}");
            }
        }
        if a.volume_fn.is_some() {
            // Relative path (no Windows-style ':') so it is safe inside the filtergraph.
            let dir = std::path::Path::new(".rustmotion-tmp");
            let _ = std::fs::create_dir_all(dir);
            let file = dir.join(format!("vol-{}-{n}.cmd", std::process::id()));
            let label = format!("volume@v{n}");
            if write_volume_cmds(a, &label, end - a.from, fps, &file).is_ok() {
                f += &format!(",asendcmd=f={},{label}=volume={:.5}:eval=frame", file.to_string_lossy().replace('\\', "/"), a.volume_at(0));
                temps.push(file);
            } else {
                f += &format!(",volume={:.4}", a.volume);
            }
        } else {
            f += &format!(",volume={:.4}", a.volume);
        }
        if a.fade_in > 0.0 {
            f += &format!(",afade=t=in:st=0:d={:.4}", a.fade_in);
        }
        if a.fade_out > 0.0 {
            f += &format!(",afade=t=out:st={:.4}:d={:.4}", (len - a.fade_out).max(0.0), a.fade_out);
        }
        let delay = (a.from.max(0) as f32 / fps * 1000.0).round() as i64;
        f += &format!(",adelay={delay}:all=1[a{n}]");
        filters.push(f);
        labels += &format!("[a{n}]");
        n += 1;
    }
    if with_base {
        labels = format!("[0:a]{labels}");
    } else if n == 0 {
        return (inputs, None, temps);
    }
    let count = n + with_base as usize;
    let mut post = Vec::new();
    if cut > 0.0 {
        post.push(format!("atrim=start={cut:.6},asetpts=PTS-STARTPTS"));
    }
    if let Some(lufs) = loudnorm {
        post.push(format!("loudnorm=I={lufs:.1}:TP=-1.5:LRA=11"));
    }
    if post.is_empty() {
        filters.push(format!("{labels}amix=inputs={count}:normalize=0:dropout_transition=0[aout]"));
    } else {
        filters.push(format!("{labels}amix=inputs={count}:normalize=0:dropout_transition=0[mix]"));
        filters.push(format!("[mix]{}[aout]", post.join(",")));
    }
    (inputs, Some(filters.join(";")), temps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempo_chains_stay_in_range() {
        assert_eq!(atempo_chain(1.0), "");
        assert_eq!(atempo_chain(2.0), "atempo=2.000000");
        assert_eq!(atempo_chain(0.25), "atempo=0.5,atempo=0.500000");
    }

    #[test]
    fn rate_and_pitch_filters() {
        let a = Audio::new("x.wav").playback_rate(2.0).pitch(12.0);
        let (_, f, _) = ffmpeg_args(&[a], 30.0, 60, false, 0.0, None);
        let f = f.unwrap();
        assert!(f.contains("duration=4.0000"), "2 s of composition consume 4 s of source: {f}");
        assert!(f.contains("atempo=2.000000") && f.contains("asetrate=96000.00") && f.contains("atempo=0.500000"), "{f}");
    }
}
