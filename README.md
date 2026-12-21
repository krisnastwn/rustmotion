# rustmotion 🎬

Bikin video **secara programatik dengan Rust**, terinspirasi [Remotion](https://remotion.dev).
Setiap frame adalah fungsi murni `Fn(&Ctx) -> Node`: baca nomor frame, kembalikan scene.
Frame dirender paralel (rayon + tiny-skia) lalu di-encode oleh **ffmpeg**.

| Remotion (React)                       | rustmotion (Rust)                                   |
|----------------------------------------|-----------------------------------------------------|
| `<Composition>`                        | `Composition::new(id, w, h, fps, frames, \|ctx\| …)`|
| `useCurrentFrame()` / `useVideoConfig()` | `ctx.frame`, `ctx.fps`, `ctx.width`, `ctx.duration` |
| `interpolate()` + `Easing`             | `interpolate`, `interpolate_clamped`, `interpolate_with`, `Easing` |
| `spring()`                             | `spring(frame, fps, SpringConfig)`                  |
| `<Sequence from durationInFrames>`     | `sequence(from, duration, \|ctx\| …)`               |
| `<Series>`                             | `Series::new().then(dur, …).then(dur, …).build()`   |
| `<AbsoluteFill>`                       | `fill_frame(ctx, paint)`                            |
| `<Img>`                                | `image(&load_png("a.png")?, x, y, w, h)`            |
| input props + skema Zod                | `.prop("k", "teks")`, `.prop_number(..)`, `.prop_color(..)`, `.prop_select(..)`, `.prop_bool(..)` + `--prop k=v` → `ctx.prop_f32("k")`, `ctx.prop_color(..)`, … |
| `calculateMetadata()`                  | `.calculate_metadata(\|mut m\| { m.duration = m.seconds(m.prop_f32("detik")); m })` |
| `@remotion/shapes`                     | `star`, `regular_polygon`, `triangle`, `pie`, `heart`, `ellipse` (+ `.radius(r)` untuk sudut bulat) |
| `@remotion/paths`                      | `svg_path("M0 0 L…")`, `.evolve(t)`, `.trim(a, b)`, `PathMeasure` (`length`, `point_at`), `interpolate_path(a, b, t)` |
| `@remotion/captions`, SRT              | `captions::load("a.srt")` (SRT/VTT/JSON), `caption_pages`, `tiktok_pages`, `captions_at(..)`, `subtitle_at(..)` |
| `npx remotion render` / `still`        | `cargo run -- render <id>` / `still <id> --frame N` |
| Remotion Studio                        | `cargo run -- studio` → http://localhost:3000       |
| `<Audio>`                              | `.audio(Audio::new("a.mp3").from(30).volume(0.8).fade_out(1.0))` |
| `<OffthreadVideo>`                     | `video(&Video::open("a.mp4")?, x, y, w, h).start_from(60)` |
| CSS `filter: blur()` / `drop-shadow()` | `.blur(8.0)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)` |
| CSS `filter` warna, `mix-blend-mode`   | `.grayscale(1.0) .sepia() .hue_rotate(deg) .brightness() .contrast() .saturate() .invert()`, `.blend(BlendMode::Screen)` |
| `overflow: hidden`, `clip-path`, mask  | `.clip_rect(x, y, w, h, radius)`, `.clip_circle(..)`, `.clip_path(..)`, `.mask(node)`, `.mask_inverted(node)` |
| `<TransitionSeries>` (`@remotion/transitions`) | `TransitionSeries::new().then(..).transition(Presentation::slide_from_right(), 20).then(..)` |
| `<Loop>`, `<Freeze>`                   | `loop_sequence(durasi, Some(kali), \|ctx\| ..)`, `freeze(frame, \|ctx\| ..)` |
| `interpolateColors()`                  | `interpolate_colors(x, &[0.0, 30.0], &[warna1, warna2])` |
| `random(seed)`, `@remotion/noise`      | `random("seed")`, `random_range(seed, a, b)`, `noise2d(seed, x, y)`, `noise3d(seed, x, y, z)` |
| `visualizeAudio()`, waveform           | `AudioData::load(path)?.spectrum(frame, fps, SpectrumOptions::bars(32))`, `.waveform(..)`, `.volume(..)` |
| `fitText()`, `measureText()`, word wrap| `.fit(lebar)`, `.fit_max(lebar, maks)`, `.wrap(lebar)`, `font.measure_text(..)` |

## Kebutuhan
- Rust 1.75+
- `ffmpeg` di `PATH` (untuk render video; `still` tidak butuh ffmpeg)

## Coba contoh

```bash
cargo run --release --example showcase -- list
cargo run --release --example showcase -- render Intro out/intro.mp4
cargo run --release --example showcase -- render Intro out/intro.gif --frames 0-99
cargo run --release --example showcase -- still Intro --frame 150
cargo run --release --example showcase -- render Counter --prop title="Pengunjung" --prop target=9876 --prop detik=6 --prop tema=laut
cargo run --release --example showcase -- render Bentuk out/bentuk.mp4  # shapes, evolve path, morph
cargo run --release --example showcase -- render Caption out/caption.mp4 # subtitle gaya TikTok + emoji
cargo run --release --example showcase -- render Fitur out/fitur.mp4   # video + audio + blur + RTL
cargo run --release --example showcase -- studio                       # preview di browser
```

Contoh `showcase` membuat sendiri aset demo (video uji & musik) di `out/assets/` memakai ffmpeg.

## Format output
| Output | Codec | Alpha |
|---|---|---|
| `.mp4`, `.mkv` | H.264 (`--codec h265` untuk HEVC) | – |
| `.mov` | ProRes 422 HQ; **ProRes 4444** bila latar transparan (`--codec prores4444`) | ✔ |
| `.webm` | VP9 (`--codec vp8` juga bisa) | ✔ |
| `.gif` | palet optimal | ✔ (1-bit) |
| `folder/`, `x.png`, `x-%04d.png` | deretan PNG (nama = nomor frame) + `audio.wav` di folder yang sama (`--no-audio` untuk mematikan) | ✔ |
| `.mp3`, `.m4a`, `.wav` | audio saja (campuran semua track) | – |

Render sebagian (`--frames A-B`) menghasilkan audio yang identik sampel-per-sampel dengan potongan
render penuh: audio dicampur dengan timing asli komposisi (fade & `volume_fn` utuh), baru dipotong.

Video transparan: `Composition::new(..).background(Color::TRANSPARENT)` lalu render ke `.mov`,
`.webm`, atau PNG. Contoh: `render Overlay out/overlay.mov` (lower third untuk editor video).

## Contoh minimal

```rust
use rustmotion::prelude::*;

fn main() {
    let font = Font::system_sans(true).unwrap();
    Project::new()
        .add(Composition::new("Hello", 1280, 720, 30.0, 90, move |ctx| {
            let (cx, cy) = ctx.center();
            let s = spring(ctx.f(), ctx.fps, SpringConfig::default());
            let o = interpolate_clamped(ctx.f(), &[60.0, 90.0], &[1.0, 0.0]);
            group([
                fill_frame(ctx, Color::hex("#0f172a")),
                text("Halo, Rust!", &font)
                    .size(120.0)
                    .align(Align::Center)
                    .at(cx, cy - 70.0)
                    .scale_at(s, cx, cy),
            ])
            .opacity(o)
        }))
        .run();
}
```

## Studio
`<bin> studio [--port 3000]` membuka preview interaktif di browser:
- daftar komposisi, play/pause real-time dengan prefetch frame, scrub timeline, loop, langkah per frame
- audio diputar sinkron (termasuk fade & volume), track audio terlihat di timeline
- **timeline Sequence**: setiap `Sequence` (termasuk `Series`/`TransitionSeries`, bertingkat) tampil
  sebagai bar; beri nama dengan `.named("Intro")` atau `.then_named("Intro", 60, ..)`; klik untuk lompat
- edit props dengan kontrol sesuai jenisnya (slider angka, pemilih warna, dropdown, checkbox);
  `calculate_metadata` dihitung ulang sehingga durasi/ukuran ikut berubah; props tidak valid ditandai
- pilih kualitas 25/50/100%
- tombol **Render** (mp4/mov/webm/gif/PNG/mp3/wav) berjalan di background dengan **progress bar**,
  fps, dan tombol **Batal**
- pintasan: Spasi, ←/→ (Shift = 10 frame), Home/End, L (loop), M (mute)

**Hot reload**: jalankan dari folder proyek; Studio memantau `src/`, `examples/`, `assets/`, dan
`Cargo.toml`. Saat file disimpan, Studio menjalankan `cargo build` (perintahnya ditebak dari lokasi
binary, mis. `cargo build --release --example showcase`), memulai ulang server, dan browser memuat
ulang otomatis **tanpa kehilangan komposisi, frame, dan props** yang sedang dibuka. Jika build gagal,
error compiler tampil di browser dan Studio tetap memakai versi terakhir yang berhasil.
Opsi: `--no-watch` (matikan), `--build "cargo build --release --bin app"` (perintah kustom).

Server HTTP-nya memakai `std::net` saja, tanpa dependensi tambahan.

## Audio
```rust
Composition::new(...)
    .audio(Audio::new("musik.mp3").volume(0.6).fade_in(1.0).fade_out(2.0).looped())
    .audio(Audio::new("whoosh.wav").from(45))               // mulai di frame 45
    .audio(Audio::new("narasi.wav").from(90).duration(120).trim_start(2.5))
    // Kurva volume per frame (frame dihitung dari awal klip), mis. ducking saat narasi:
    .audio(Audio::new("bgm.mp3").volume_fn(|f| interpolate_clamped(f as f32, &[80.0, 90.0, 210.0, 220.0], &[1.0, 0.2, 0.2, 1.0])))
```
Kurva volume diinterpolasi linear 100×/detik (via `asendcmd` ffmpeg) agar tidak "berderak", dan
preview di Studio memakai kurva yang sama. Klip yang lebih pendek dari durasinya ditampilkan sesuai
panjang file aslinya (dibaca dengan ffprobe).
Semua track dicampur ffmpeg (`amix`) dan dimuxing sebagai AAC (mp4) atau Opus (webm).
Render parsial (`--frames A-B`) menggeser audio agar tetap sinkron. GIF tidak punya audio.

## Video sebagai layer
```rust
let clip = Video::open("klip.mp4")?;          // diprobe dengan ffprobe
video(&clip, 0.0, 0.0, 1280.0, 720.0)          // mengikuti ctx.frame
    .start_from(30).playback_rate(1.5).looped()
```
Frame di-decode streaming lewat ffmpeg dengan cache dan seek otomatis (akses acak di Studio tetap cepat).
Taruh di dalam `sequence(...)` untuk menunda mulainya. Untuk suara klip, tambahkan `Audio::new("klip.mp4")`.

## Efek
`.blur(sigma)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)` — subtree dirender ke layer
seukuran *bounding box*-nya saja (bukan seluruh kanvas), lalu diberi blur gaussian (3× box blur,
diproses paralel; sigma besar dihitung pada resolusi diperkecil). Efek ikut ter-skala bersama
transform dan bisa ditumpuk: `text(..).glow(orange, 10.0).blur(fokus)`.

`.opacity()` pada grup berisi beberapa elemen memakai layer, sehingga bagian yang tumpang-tindih
tidak "tembus" (sama seperti `opacity` CSS). Untuk satu elemen tetap memakai jalur cepat.

## Teks
Shaping memakai **rustybuzz** (port HarfBuzz): kerning, ligatur, huruf Arab tersambung, dan
urutan bidi (RTL/LTR campuran) via **unicode-bidi**. Font punya rantai fallback:
`Font::load("a.ttf")?.fallback(&Font::load("noto-arabic.ttf")?)`. `Font::system_sans` otomatis
menambahkan fallback berjangkauan luas (DejaVu/Noto) bila ada.

### Emoji berwarna
Emoji berwarna digambar langsung dari font emoji sistem (Noto Color Emoji / Apple Color Emoji
sebagai bitmap CBDT/sbix, Segoe UI Emoji sebagai layer COLR). `Font::system_sans` menambahkannya
otomatis; untuk font lain: `font.fallback(&Font::emoji()?)`. Urutan ZWJ (👨‍👩‍👧), bendera (🇮🇩),
keycap (1️⃣), dan variation selector (❤️) ditangani lewat shaping.

## Props & `calculate_metadata`
```rust
Composition::new("Counter", 1080, 1080, 30.0, 120, |ctx| {
    let target = ctx.prop_f32("target");      // angka
    let warna = ctx.prop_color("warna");      // Color
    let tema = ctx.prop_or("tema", "hutan");  // pilihan
    let emoji = ctx.prop_bool("emoji");       // bool
    // …
})
.prop("title", "Total Pengguna")
.prop_number("target", 12345.0, Some(0.0), Some(1_000_000.0))
.prop_number("detik", 4.0, Some(2.0), Some(10.0))
.prop_color("warna", "#86efac")
.prop_select("tema", "hutan", &["hutan", "laut", "senja"])
.prop_bool("emoji", true)
// Durasi, ukuran, fps, props, bahkan audio bisa dihitung dari props:
.calculate_metadata(|mut m| {
    m.duration = m.seconds(m.prop_f32("detik"));
    m
})
```
Props divalidasi sebelum render (`--prop target=abc` → error yang jelas). `list` menampilkan skema
props setiap komposisi. `Composition::resolve(&props)` memberi komposisi dengan metadata final.

## Paths & shapes
```rust
star(cx, cy, 5, 70.0, 30.0).radius(6.0).fill(oranye)          // bentuk siap pakai
pie(cx, cy, 66.0, progres)                                     // juring / progress
svg_path("M10 80 C 40 10, 65 10, 95 80 S 150 150, 180 80")     // path SVG lengkap (M L H V C S Q T A Z)
    .no_fill().stroke(Color::WHITE, 4.0).evolve(t)             // "menggambar" garis
let m = PathMeasure::new(&p);                                   // ukur path
let pt = m.point_at_progress(t);                                // posisi + sudut (pt.angle)
interpolate_path(&bintang, &hati, t)                           // morph antar bentuk
```

## Caption & subtitle
```rust
use rustmotion::captions::*;
let caps = load("subtitle.srt")?;                  // juga .vtt dan JSON Caption[] Remotion/Whisper
let pages = caption_pages(&caps, 3);               // maks 3 kata per halaman, per kalimat
// atau, untuk timing per kata (Whisper): tiktok_pages(&words, 1200.0)
let style = CaptionStyle { size: 76.0, highlight: Color::hex("#facc15"), ..Default::default() };
// di dalam komponen:
captions_at(&pages, ctx.time() as f64 * 1000.0, &font, &style, cx, cy)   // kata aktif disorot + pop
subtitle_at(&caps, ms, &font, &style, cx, cy)                            // subtitle klasik
```
`to_srt` / `to_vtt` untuk menulis balik; `split_words` membagi kalimat jadi kata dengan timing
sebanding panjang kata.

## Transisi
```rust
let s = TransitionSeries::new()
    .then(80, scene_a)
    .transition(Presentation::slide_from_right(), 20)        // fade, slide, wipe, clock_wipe, iris,
    .then(80, scene_b)                                       // zoom, flip (3D), cube (3D), custom
    .transition_with(Presentation::wipe(Direction::FromLeft), 15, Easing::Linear)
    .then(60, scene_c);
let total = s.total();  // 80 + 80 + 60 − 20 − 15 (transisi tumpang-tindih seperti Remotion)
```

## 3D
`.rotate_3d(rx, ry, cx, cy)`, `.rotate_x_3d(..)`, `.rotate_y_3d(..)` memutar node dengan perspektif
sungguhan (seperti CSS `perspective(1000px) rotateX() rotateY()`); `.transform_3d(Rotate3d { .. })`
untuk mengatur jarak perspektif dan geser Z. Node dirender datar ke layer lalu dipetakan ke segi empat
hasil proyeksi (homografi + sampling bilinear), jadi teks, video, dan efek ikut miring dengan benar.
Transisi `flip` dan `cube(arah)` memakai mesin ini.

## Keacakan & noise
`random(seed)` deterministik (hasil sama di setiap frame, thread, dan mesin). Seed bisa string, angka,
atau tuple: `random(("partikel", i))`. `noise2d`/`noise3d` menghasilkan nilai halus −1..1;
pakai `z = waktu` untuk gerak yang mengalir.

## Visualisasi audio
```rust
let musik = AudioData::load("musik.mp3")?;            // decode sekali, di-cache
let bars  = musik.spectrum(ctx.global_frame, ctx.fps, SpectrumOptions::bars(64)); // 0..1, frekuensi rendah dulu
let level = musik.volume(ctx.global_frame, ctx.fps);  // RMS 0..1
let wave  = musik.waveform(ctx.global_frame, ctx.fps, 160, 0.08);
```
`ctx.global_frame` adalah frame absolut komposisi, sehingga tetap sinkron dengan musik walau
dipakai di dalam `Sequence`/transisi.

## Primitif
- Bentuk: `rect` (+ `.radius`), `circle`, `line`, `polygon`, `arc`, `path`, `svg_path`, `star`, `regular_polygon`, `triangle`, `pie`, `heart`, `ellipse`; `.trim(a, b)`, `.evolve(t)`
- Teks: `text(s, &font)` + `.size .at .align .line_height .letter_spacing .max_chars` (efek mesin ketik), multi-baris dengan `\n`
- Paint: `Color` (`hex`, `with_alpha`, `mix`), `Paint::linear`, `Paint::radial`
- Modifier (berlaku sesuai urutan panggil): `.fill .stroke .translate .scale_at .rotate_at .opacity .transform`
- Video/efek: `video(..)`, `.start_from .playback_rate .looped`, `.blur .shadow .glow`, filter warna, `.blend`
- Mask: `.clip_rect .clip_circle .clip_path .mask .mask_inverted`
- Waktu: `sequence` (+ `.named("..")`), `Series`, `TransitionSeries` (+ `then_named`), `loop_sequence`, `freeze`
- Font: `Font::load(path)`, `Font::find(&[..])`, `.fallback(&font)`, `Font::system_sans(bold)` (bisa ditimpa env `RUSTMOTION_FONT`)

## Struktur
```
src/anim.rs     interpolate, Easing, spring
src/node.rs     pohon scene + builder API
src/font.rs     shaping (rustybuzz) + bidi + fallback → path vektor + emoji berwarna
src/paths.rs    parser path SVG, PathMeasure, trim/evolve, morph
src/shapes.rs   star, polygon, triangle, pie, heart, ellipse, sudut bulat
src/captions.rs SRT/VTT/JSON, halaman kata, render caption
src/timeline.rs pengumpul Sequence untuk timeline Studio
src/render.rs   rasterisasi (tiny-skia)
src/effects.rs  blur gaussian, bayangan, matriks warna, proyeksi 3D + warp
src/transitions.rs TransitionSeries + presentasi
src/random.rs   random(seed), noise2d/noise3d
src/audio_viz.rs decode audio, FFT spektrum, waveform, RMS
src/video.rs    decoder video streaming (ffmpeg) + cache
src/audio.rs    track audio → filter_complex ffmpeg
src/studio.rs   server preview + src/studio.html (UI)
src/project.rs  Composition, props bertipe, calculate_metadata, render paralel → ffmpeg, CLI
```

## Catatan
- Hot reload membangun ulang binary yang sedang berjalan; di Windows file .exe yang sedang dipakai
  tidak bisa ditimpa, jadi gunakan `--build` dengan `--target-dir` lain bila perlu.
- Blur penuh-kanvas dengan sigma besar tetap paling mahal; sebisa mungkin batasi ke elemen kecil.
- Gradien di emoji COLRv1 didekati dengan warna rata-rata; emoji bitmap (Noto/Apple) tampil persis.
- `calculate_metadata` dipanggil Studio setiap props berubah — buat tetap cepat (cache bila perlu).
