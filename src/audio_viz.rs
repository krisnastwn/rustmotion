//! Data audio untuk visualisasi (mirip `@remotion/media-utils`):
//! spektrum frekuensi per frame, waveform, dan level volume (RMS).

use std::collections::HashMap;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, OnceLock};

/// Sampel audio mono yang sudah di-decode. Murah di-clone.
#[derive(Clone)]
pub struct AudioData {
    samples: Arc<Vec<f32>>,
    sample_rate: u32,
}

/// Opsi untuk [`AudioData::spectrum`].
#[derive(Clone, Copy, Debug)]
pub struct SpectrumOptions {
    /// Jumlah batang (bar) yang dihasilkan.
    pub bars: usize,
    pub min_freq: f32,
    pub max_freq: f32,
    /// Rentang desibel yang dipetakan ke 0..1.
    pub min_db: f32,
    pub max_db: f32,
    /// Rata-rata dengan frame sebelum & sesudahnya agar tidak berkedip.
    pub smoothing: bool,
}

impl Default for SpectrumOptions {
    fn default() -> Self {
        Self { bars: 32, min_freq: 40.0, max_freq: 12_000.0, min_db: -60.0, max_db: -6.0, smoothing: true }
    }
}

impl SpectrumOptions {
    pub fn bars(n: usize) -> Self {
        Self { bars: n.max(1), ..Default::default() }
    }
}

impl AudioData {
    /// Decode file audio/video apa pun yang bisa dibaca ffmpeg (hasil di-cache per path).
    pub fn load(path: impl AsRef<str>) -> Result<Self, String> {
        static CACHE: OnceLock<Mutex<HashMap<String, AudioData>>> = OnceLock::new();
        let path = path.as_ref();
        let cache = CACHE.get_or_init(Default::default);
        if let Some(d) = cache.lock().map_err(|e| e.to_string())?.get(path) {
            return Ok(d.clone());
        }
        let sr = 44_100u32;
        let out = Command::new("ffmpeg")
            .args(["-v", "error", "-i", path, "-vn", "-ac", "1", "-ar", &sr.to_string(), "-f", "f32le", "-"])
            .stdin(Stdio::null())
            .output()
            .map_err(|e| format!("gagal menjalankan ffmpeg: {e}"))?;
        if !out.status.success() {
            return Err(format!("gagal decode audio {path}: {}", String::from_utf8_lossy(&out.stderr)));
        }
        let samples: Vec<f32> = out.stdout.chunks_exact(4).map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        let d = AudioData { samples: Arc::new(samples), sample_rate: sr };
        cache.lock().map_err(|e| e.to_string())?.insert(path.to_string(), d.clone());
        Ok(d)
    }

    /// Buat dari sampel mentah (mono, -1..1).
    pub fn from_samples(samples: Vec<f32>, sample_rate: u32) -> Self {
        Self { samples: Arc::new(samples), sample_rate }
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }
    /// Durasi dalam detik.
    pub fn duration(&self) -> f32 {
        self.samples.len() as f32 / self.sample_rate as f32
    }

    fn sample(&self, i: i64) -> f32 {
        if i < 0 {
            0.0
        } else {
            self.samples.get(i as usize).copied().unwrap_or(0.0)
        }
    }

    /// Level volume (RMS) 0..1 di sekitar `frame` — cocok untuk animasi "berdenyut".
    pub fn volume(&self, frame: i64, fps: f32) -> f32 {
        let center = (frame as f32 / fps * self.sample_rate as f32) as i64;
        let half = (self.sample_rate as f32 / fps) as i64; // jendela ±1 frame
        let n = (2 * half).max(1);
        let sum: f32 = (center - half..center + half).map(|i| self.sample(i).powi(2)).sum();
        ((sum / n as f32).sqrt() * std::f32::consts::SQRT_2).min(1.0)
    }

    /// Bentuk gelombang: `points` nilai -1..1 dalam jendela `window_secs` yang berpusat di `frame`.
    pub fn waveform(&self, frame: i64, fps: f32, points: usize, window_secs: f32) -> Vec<f32> {
        let center = frame as f32 / fps * self.sample_rate as f32;
        let span = window_secs * self.sample_rate as f32;
        let start = center - span / 2.0;
        let per = span / points.max(1) as f32;
        (0..points)
            .map(|p| {
                // Ambil nilai dengan magnitudo terbesar per segmen (seperti peak meter).
                let a = (start + p as f32 * per) as i64;
                let b = (start + (p + 1) as f32 * per) as i64;
                let step = ((b - a) / 32).max(1);
                (a..b.max(a + 1)).step_by(step as usize).map(|i| self.sample(i)).fold(0.0f32, |m, v| if v.abs() > m.abs() { v } else { m })
            })
            .collect()
    }

    /// Spektrum frekuensi di `frame`: `opts.bars` nilai 0..1, frekuensi rendah lebih dulu
    /// (seperti `visualizeAudio()` di Remotion). Bar dibagi secara logaritmik.
    pub fn spectrum(&self, frame: i64, fps: f32, opts: SpectrumOptions) -> Vec<f32> {
        if opts.smoothing {
            let a = self.spectrum_raw(frame - 1, fps, &opts);
            let b = self.spectrum_raw(frame, fps, &opts);
            let c = self.spectrum_raw(frame + 1, fps, &opts);
            return (0..b.len()).map(|i| (a[i] + 2.0 * b[i] + c[i]) / 4.0).collect();
        }
        self.spectrum_raw(frame, fps, &opts)
    }

    fn spectrum_raw(&self, frame: i64, fps: f32, o: &SpectrumOptions) -> Vec<f32> {
        let n = (o.bars * 32).next_power_of_two().clamp(2048, 16384);
        let center = (frame as f32 / fps * self.sample_rate as f32) as i64;
        let start = center - n as i64 / 2;
        let mut re: Vec<f32> = (0..n)
            .map(|i| {
                let w = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * i as f32 / (n - 1) as f32).cos(); // Hann
                self.sample(start + i as i64) * w
            })
            .collect();
        let mut im = vec![0.0f32; n];
        fft(&mut re, &mut im);
        // Amplitudo: sinus berpuncak A → |X| ≈ A·N/4 (gain koheren Hann = 0,5).
        let mag: Vec<f32> = (0..n / 2).map(|k| (re[k] * re[k] + im[k] * im[k]).sqrt() * 4.0 / n as f32).collect();
        let hz_per_bin = self.sample_rate as f32 / n as f32;
        let (lo, hi) = (o.min_freq.max(hz_per_bin).ln(), o.max_freq.min(self.sample_rate as f32 / 2.0).ln());
        (0..o.bars)
            .map(|b| {
                let f0 = (lo + (hi - lo) * b as f32 / o.bars as f32).exp();
                let f1 = (lo + (hi - lo) * (b + 1) as f32 / o.bars as f32).exp();
                let k0 = (f0 / hz_per_bin).floor() as usize;
                let k1 = ((f1 / hz_per_bin).ceil() as usize).max(k0 + 1).min(mag.len());
                let peak = mag[k0.min(mag.len() - 1)..k1].iter().cloned().fold(0.0f32, f32::max);
                let db = 20.0 * peak.max(1e-9).log10();
                ((db - o.min_db) / (o.max_db - o.min_db)).clamp(0.0, 1.0)
            })
            .collect()
    }
}

/// FFT radix-2 in-place (panjang harus pangkat dua).
fn fft(re: &mut [f32], im: &mut [f32]) {
    let n = re.len();
    let mut j = 0;
    for i in 1..n {
        let mut bit = n >> 1;
        while j & bit != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j |= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2;
    while len <= n {
        let ang = -2.0 * std::f32::consts::PI / len as f32;
        let (wr, wi) = (ang.cos(), ang.sin());
        for i in (0..n).step_by(len) {
            let (mut cr, mut ci) = (1.0f32, 0.0f32);
            for k in 0..len / 2 {
                let (a, b) = (i + k, i + k + len / 2);
                let tr = re[b] * cr - im[b] * ci;
                let ti = re[b] * ci + im[b] * cr;
                re[b] = re[a] - tr;
                im[b] = im[a] - ti;
                re[a] += tr;
                im[a] += ti;
                let nr = cr * wr - ci * wi;
                ci = cr * wi + ci * wr;
                cr = nr;
            }
        }
        len <<= 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(freq: f32, amp: f32, secs: f32) -> AudioData {
        let sr = 44_100;
        AudioData::from_samples((0..(sr as f32 * secs) as usize).map(|i| amp * (2.0 * std::f32::consts::PI * freq * i as f32 / sr as f32).sin()).collect(), sr)
    }

    #[test]
    fn spectrum_peaks_at_tone() {
        let d = tone(440.0, 0.5, 1.0);
        let opts = SpectrumOptions { bars: 24, smoothing: false, ..Default::default() };
        let s = d.spectrum(15, 30.0, opts);
        let peak = s.iter().enumerate().max_by(|a, b| a.1.partial_cmp(b.1).unwrap()).unwrap().0;
        // Bar yang memuat 440 Hz pada skala log 40..12000 Hz.
        let expected = (((440f32).ln() - 40f32.ln()) / (12000f32.ln() - 40f32.ln()) * 24.0) as usize;
        assert_eq!(peak, expected, "{s:?}");
        assert!(s[peak] > 0.8);
        assert!(s[0] < 0.2 && s[23] < 0.2);
    }

    #[test]
    fn volume_tracks_amplitude() {
        let loud = tone(200.0, 0.8, 0.5).volume(5, 30.0);
        let quiet = tone(200.0, 0.1, 0.5).volume(5, 30.0);
        assert!((loud - 0.8).abs() < 0.05, "{loud}");
        assert!((quiet - 0.1).abs() < 0.02, "{quiet}");
        assert_eq!(tone(200.0, 0.8, 0.5).volume(100, 30.0), 0.0, "setelah audio habis = senyap");
    }
}
