//! Track audio untuk komposisi (mirip `<Audio>` di Remotion), dicampur oleh ffmpeg.

/// Satu klip audio yang ditempatkan di timeline komposisi.
#[derive(Clone, Debug)]
pub struct Audio {
    pub path: String,
    /// Frame komposisi saat audio mulai.
    pub from: i64,
    /// Lama diputar (frame); `None` = sampai akhir komposisi.
    pub duration: Option<i64>,
    /// Potong awal file audio (detik).
    pub trim_start: f32,
    pub volume: f32,
    /// Fade in/out dalam detik.
    pub fade_in: f32,
    pub fade_out: f32,
    pub looped: bool,
}

impl Audio {
    pub fn new(path: impl Into<String>) -> Self {
        Self { path: path.into(), from: 0, duration: None, trim_start: 0.0, volume: 1.0, fade_in: 0.0, fade_out: 0.0, looped: false }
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
    /// Ulangi file audio terus-menerus.
    pub fn looped(mut self) -> Self {
        self.looped = true;
        self
    }

    /// Akhir klip (frame komposisi, eksklusif).
    pub fn end(&self, comp_duration: i64) -> i64 {
        self.duration.map_or(comp_duration, |d| (self.from + d).min(comp_duration))
    }
}

/// Argumen input ffmpeg dan `-filter_complex` untuk mencampur semua track.
/// Input video diasumsikan index 0; audio mulai index 1.
pub(crate) fn ffmpeg_args(tracks: &[Audio], fps: f32, comp_duration: i64) -> (Vec<String>, Option<String>) {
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
        let mut f = format!(
            "[{}:a]atrim=start={:.4}:duration={len:.4},asetpts=PTS-STARTPTS,volume={:.4}",
            n + 1,
            a.trim_start,
            a.volume
        );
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
    if n == 0 {
        return (inputs, None);
    }
    filters.push(format!("{labels}amix=inputs={n}:normalize=0:dropout_transition=0[aout]"));
    (inputs, Some(filters.join(";")))
}
