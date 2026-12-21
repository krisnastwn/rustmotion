//! Video as a layer: frames are decoded via ffmpeg by streaming,
//! with a small cache and automatic seeking for random access (Studio).

use std::collections::BTreeMap;
use std::io::Read;
use std::process::{Child, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

use tiny_skia::{IntSize, Pixmap};

const CACHE: usize = 96;
/// If the requested frame is further than this ahead of the decoder position, seek.
const MAX_SKIP: i64 = 90;

struct Decoder {
    child: Child,
    out: ChildStdout,
    next: i64,
}

impl Drop for Decoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct State {
    fps: f32,
    decoder: Option<Decoder>,
    cache: BTreeMap<i64, Arc<Pixmap>>,
    eof: Option<i64>,
}

/// Video source. Cheap to clone; safe to use from many threads.
#[derive(Clone)]
pub struct Video {
    inner: Arc<Inner>,
}

struct Inner {
    path: String,
    width: u32,
    height: u32,
    duration: f32,
    ffmpeg: String,
    state: Mutex<State>,
}

impl Video {
    /// Open a video file (needs `ffprobe` & `ffmpeg` on PATH).
    pub fn open(path: impl Into<String>) -> Result<Self, String> {
        let path = path.into();
        let out = Command::new("ffprobe")
            .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height:format=duration", "-of", "default=nw=1", &path])
            .output()
            .map_err(|e| format!("failed to run ffprobe: {e}"))?;
        if !out.status.success() {
            return Err(format!("ffprobe failed for {path}: {}", String::from_utf8_lossy(&out.stderr)));
        }
        let s = String::from_utf8_lossy(&out.stdout);
        let get = |k: &str| s.lines().find_map(|l| l.strip_prefix(&format!("{k}="))).map(str::trim).unwrap_or("");
        let width: u32 = get("width").parse().map_err(|_| format!("{path}: no video stream"))?;
        let height: u32 = get("height").parse().map_err(|_| format!("{path}: invalid height"))?;
        let duration: f32 = get("duration").parse().unwrap_or(0.0);
        Ok(Self {
            inner: Arc::new(Inner {
                path,
                width,
                height,
                duration,
                ffmpeg: "ffmpeg".into(),
                state: Mutex::new(State { fps: 0.0, decoder: None, cache: BTreeMap::new(), eof: None }),
            }),
        })
    }

    pub fn width(&self) -> u32 {
        self.inner.width
    }
    pub fn height(&self) -> u32 {
        self.inner.height
    }
    /// Duration in seconds.
    pub fn duration(&self) -> f32 {
        self.inner.duration
    }
    /// Duration in frames at a given `fps`.
    pub fn duration_in_frames(&self, fps: f32) -> i64 {
        (self.inner.duration * fps).floor() as i64
    }
    pub fn path(&self) -> &str {
        &self.inner.path
    }
    /// Whether the file has an audio stream (via ffprobe; cached).
    pub fn has_audio(&self) -> bool {
        crate::audio::has_audio_stream(&self.inner.path)
    }

    /// Fetch frame number `index` (at rate `fps`). `None` if outside the video duration.
    pub fn frame(&self, index: i64, fps: f32) -> Option<Arc<Pixmap>> {
        if index < 0 {
            return None;
        }
        let inner = &*self.inner;
        let mut st = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if (st.fps - fps).abs() > 1e-3 {
            st.fps = fps;
            st.cache.clear();
            st.decoder = None;
            st.eof = None;
        }
        if let Some(p) = st.cache.get(&index) {
            return Some(p.clone());
        }
        if st.eof.is_some_and(|e| index >= e) {
            return None;
        }
        let usable = st.decoder.as_ref().is_some_and(|d| d.next <= index && index - d.next <= MAX_SKIP);
        if !usable {
            st.decoder = Some(self.spawn(index, fps)?);
        }
        let frame_len = (inner.width * inner.height * 4) as usize;
        loop {
            let dec = st.decoder.as_mut()?;
            let mut buf = vec![0u8; frame_len];
            if dec.out.read_exact(&mut buf).is_err() {
                let n = dec.next;
                st.decoder = None;
                // If it stops before the requested frame, record the end of the video.
                st.eof = Some(st.eof.map_or(n, |e| e.min(n)));
                return None;
            }
            let i = dec.next;
            dec.next += 1;
            premultiply(&mut buf);
            let pm = Arc::new(Pixmap::from_vec(buf, IntSize::from_wh(inner.width, inner.height)?)?);
            st.cache.insert(i, pm.clone());
            while st.cache.len() > CACHE {
                let k = *st.cache.keys().next().unwrap();
                st.cache.remove(&k);
            }
            if i == index {
                return Some(pm);
            }
        }
    }

    fn spawn(&self, index: i64, fps: f32) -> Option<Decoder> {
        let t = index as f32 / fps;
        let mut child = Command::new(&self.inner.ffmpeg)
            .args(["-v", "error", "-ss", &format!("{t:.4}"), "-i", &self.inner.path, "-an", "-vf", &format!("fps={fps}"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let out = child.stdout.take()?;
        Some(Decoder { child, out, next: index })
    }
}

fn premultiply(buf: &mut [u8]) {
    for p in buf.chunks_exact_mut(4) {
        let a = p[3] as u16;
        if a < 255 {
            p[0] = (p[0] as u16 * a / 255) as u8;
            p[1] = (p[1] as u16 * a / 255) as u8;
            p[2] = (p[2] as u16 * a / 255) as u8;
        }
    }
}
