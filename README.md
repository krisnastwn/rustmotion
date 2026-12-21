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
| input props                            | `.prop("k", "default")` + `--prop k=v` → `ctx.prop("k")` |
| `npx remotion render` / `still`        | `cargo run -- render <id>` / `still <id> --frame N` |
| Remotion Studio                        | `cargo run -- studio` → http://localhost:3000       |
| `<Audio>`                              | `.audio(Audio::new("a.mp3").from(30).volume(0.8).fade_out(1.0))` |
| `<OffthreadVideo>`                     | `video(&Video::open("a.mp4")?, x, y, w, h).start_from(60)` |
| CSS `filter: blur()` / `drop-shadow()` | `.blur(8.0)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)` |

## Kebutuhan
- Rust 1.75+
- `ffmpeg` di `PATH` (untuk render video; `still` tidak butuh ffmpeg)

## Coba contoh

```bash
cargo run --release --example showcase -- list
cargo run --release --example showcase -- render Intro out/intro.mp4
cargo run --release --example showcase -- render Intro out/intro.gif --frames 0-99
cargo run --release --example showcase -- still Intro --frame 150
cargo run --release --example showcase -- render Counter --prop title="Pengunjung" --prop target=9876
cargo run --release --example showcase -- render Fitur out/fitur.mp4   # video + audio + blur + RTL
cargo run --release --example showcase -- studio                       # preview di browser
```

Contoh `showcase` membuat sendiri aset demo (video uji & musik) di `out/assets/` memakai ffmpeg.

Output: `.mp4`/`.mov`/`.mkv` (H.264), `.webm` (VP9), `.gif`.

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
- edit props langsung (preview ter-update), pilih kualitas 25/50/100%
- tombol **Render** ke `out/<id>.mp4|webm|gif`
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

## Primitif
- Bentuk: `rect` (+ `.radius`), `circle`, `line`, `polygon`, `arc`, `path`
- Teks: `text(s, &font)` + `.size .at .align .line_height .letter_spacing .max_chars` (efek mesin ketik), multi-baris dengan `\n`
- Paint: `Color` (`hex`, `with_alpha`, `mix`), `Paint::linear`, `Paint::radial`
- Modifier (berlaku sesuai urutan panggil): `.fill .stroke .translate .scale_at .rotate_at .opacity .transform`
- Video/efek: `video(..)`, `.start_from .playback_rate .looped`, `.blur .shadow .glow`
- Font: `Font::load(path)`, `Font::find(&[..])`, `.fallback(&font)`, `Font::system_sans(bold)` (bisa ditimpa env `RUSTMOTION_FONT`)

## Struktur
```
src/anim.rs     interpolate, Easing, spring
src/node.rs     pohon scene + builder API
src/font.rs     shaping (rustybuzz) + bidi + fallback → path vektor
src/render.rs   rasterisasi (tiny-skia)
src/effects.rs  blur gaussian, tint bayangan
src/video.rs    decoder video streaming (ffmpeg) + cache
src/audio.rs    track audio → filter_complex ffmpeg
src/studio.rs   server preview + src/studio.html (UI)
src/project.rs  Composition, render paralel → ffmpeg, CLI
```

## Catatan
- Hot reload membangun ulang binary yang sedang berjalan; di Windows file .exe yang sedang dipakai
  tidak bisa ditimpa, jadi gunakan `--build` dengan `--target-dir` lain bila perlu.
- Blur penuh-kanvas dengan sigma besar tetap paling mahal; sebisa mungkin batasi ke elemen kecil.
