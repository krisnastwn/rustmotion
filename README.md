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
```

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

## Primitif
- Bentuk: `rect` (+ `.radius`), `circle`, `line`, `polygon`, `arc`, `path`
- Teks: `text(s, &font)` + `.size .at .align .line_height .letter_spacing .max_chars` (efek mesin ketik), multi-baris dengan `\n`
- Paint: `Color` (`hex`, `with_alpha`, `mix`), `Paint::linear`, `Paint::radial`
- Modifier (berlaku sesuai urutan panggil): `.fill .stroke .translate .scale_at .rotate_at .opacity .transform`
- Font: `Font::load(path)`, `Font::find(&[..])`, `Font::system_sans(bold)` (bisa ditimpa env `RUSTMOTION_FONT`)

## Struktur
```
src/anim.rs     interpolate, Easing, spring
src/node.rs     pohon scene + builder API
src/font.rs     font → path vektor (ttf-parser)
src/render.rs   rasterisasi (tiny-skia)
src/project.rs  Composition, render paralel → ffmpeg, CLI
```

## Batasan saat ini
Belum ada: preview studio interaktif, audio, video sebagai layer, blur/shadow, shaping teks kompleks (kerning/RTL).
