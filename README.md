# rustmotion 🎬

Make videos **programmatically with Rust**, inspired by [Remotion](https://remotion.dev).
Every frame is a pure function `Fn(&Ctx) -> Node`: read the frame number, return a scene.

- **2–6× faster than Remotion** at 1080p with ~60 ms startup — no Webpack, no Node.js, no headless Chromium.
- **Lean native pipeline**: parallel `rayon` + `tiny-skia` rasterization with a recycled `Pixmap` ring buffer streamed straight to `ffmpeg` (plus `--hw` GPU encoding).
- **Built for automation & AI agents**: zero-compile JSON spec runner (`render-spec`), structured `--json` CLI, contact-sheet QC (`sheet --safe-zones`), and built-in `--loudnorm -14`.
- **MIT licensed** — single binary + `ffmpeg`, free for personal and commercial use at any scale.

> **Status:** early (v0.3), not published on crates.io yet. The API may change.
> rustmotion is an independent project and is not affiliated with or endorsed by Remotion;
> the table below only maps Remotion concepts to their rustmotion equivalents.

```toml
[dependencies]
rustmotion = { git = "https://github.com/krisnastwn/rustmotion", tag = "v0.3.0" }
```

Or start from the ready-made project in [`template/`](template) (copy the folder, then `cargo run --release -- studio`).

| Remotion (React)                       | rustmotion (Rust)                                   |
|----------------------------------------|-----------------------------------------------------|
| `<Composition>`                        | `Composition::new(id, w, h, fps, frames, \|ctx\| …)`|
| `useCurrentFrame()` / `useVideoConfig()` | `ctx.frame`, `ctx.fps`, `ctx.width`, `ctx.duration` |
| `interpolate()` + `Easing`             | `interpolate`, `interpolate_clamped`, `interpolate_with`, `Easing` |
| `spring()`                             | `spring(frame, fps, SpringConfig)`                  |
| `<Sequence from durationInFrames>`     | `sequence(from, duration, \|ctx\| …)`               |
| `<Series>`                             | `Series::new().then(dur, …).then(dur, …).build()`   |
| `<AbsoluteFill>`                       | `fill_frame(ctx, paint)`                            |
| `<Img>` (PNG/JPEG/WebP/GIF/SVG)        | `image(&load_image("a.png")?, x, y, w, h)` / `svg(&Svg::load("a.svg")?, x, y, w, h)` |
| input props + Zod schema               | `.prop("k", "text")`, `.prop_number(..)`, `.prop_color(..)`, `.prop_select(..)`, `.prop_bool(..)` + `--prop k=v` → `ctx.prop_f32("k")`, `ctx.prop_color(..)`, … |
| `calculateMetadata()`                  | `.calculate_metadata(\|mut m\| { m.duration = m.seconds(m.prop_f32("seconds")); m })` |
| `@remotion/shapes`                     | `star`, `regular_polygon`, `triangle`, `pie`, `heart`, `ellipse` (+ `.radius(r)` for rounded corners) |
| `@remotion/paths`                      | `svg_path("M0 0 L…")`, `.evolve(t)`, `.trim(a, b)`, `PathMeasure` (`length`, `point_at`), `interpolate_path(a, b, t)` |
| `@remotion/captions`, SRT              | `captions::load("a.srt")` (SRT/VTT/JSON), `caption_pages`, `tiktok_pages`, `captions_at(..)`, `subtitle_at(..)` |
| `<Gif>`, `@remotion/lottie`            | `gif(&Gif::load("a.gif")?, ctx, x, y, w, h)`, `lottie(&Lottie::load("a.json")?, ctx, x, y, w, h)` |
| `@remotion/motion-blur`                | `motion_blur(samples, shutter_angle, \|ctx\| …)` or `Composition::motion_blur(..)` |
| `@remotion/google-fonts`, variable fonts | `Font::google("Poppins", 700)`, `Font::google_variable("Inter", false)`, `font.weight(650.0)`, `font.variation("wdth", 90.0)` |
| `@remotion/three`                      | `Scene3d::new().camera(..).add(Object3d::new(Mesh::torus(..), color))` → `.render(x, y, w, h)`; `Mesh::load_obj("a.obj")` |
| `@remotion/player`                     | `export_player!(composition)` → WebAssembly + `player/rustmotion-player.js` (see [`examples/web-player`](examples/web-player)) |
| Remotion Lambda (distributed render)   | `render --shard 2/8` on each machine, then `merge` |
| `npx remotion render` / `still`        | `cargo run -- render <id>` / `still <id> --frame N` |
| Remotion Studio                        | `cargo run -- studio` → http://localhost:3000       |
| `<Audio>`                              | `.audio(Audio::new("a.mp3").from(30).volume(0.8).fade_out(1.0))` |
| `<OffthreadVideo>`                     | `video(&Video::open("a.mp4")?, x, y, w, h).start_from(60)` |
| CSS `filter: blur()` / `drop-shadow()` | `.blur(8.0)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)` |
| CSS colour `filter`, `mix-blend-mode`  | `.grayscale(1.0) .sepia() .hue_rotate(deg) .brightness() .contrast() .saturate() .invert()`, `.blend(BlendMode::Screen)` |
| `overflow: hidden`, `clip-path`, mask  | `.clip_rect(x, y, w, h, radius)`, `.clip_circle(..)`, `.clip_path(..)`, `.mask(node)`, `.mask_inverted(node)` |
| `<TransitionSeries>` (`@remotion/transitions`) | `TransitionSeries::new().then(..).transition(Presentation::slide_from_right(), 20).then(..)` |
| `<Loop>`, `<Freeze>`                   | `loop_sequence(duration, Some(times), \|ctx\| ..)`, `freeze(frame, \|ctx\| ..)` |
| `interpolateColors()`                  | `interpolate_colors(x, &[0.0, 30.0], &[color1, color2])` |
| `random(seed)`, `@remotion/noise`      | `random("seed")`, `random_range(seed, a, b)`, `noise2d(seed, x, y)`, `noise3d(seed, x, y, z)` |
| `visualizeAudio()`, waveform           | `AudioData::load(path)?.spectrum(frame, fps, SpectrumOptions::bars(32))`, `.waveform(..)`, `.volume(..)` |
| `fitText()`, `measureText()`, word wrap| `.fit(width)`, `.fit_max(width, max)`, `.wrap(width)`, `font.measure_text(..)` |

## Benchmarks (`rustmotion` vs Remotion)

Measured at **1920×1080 @ 30fps** (software H.264 `libx264`, same machine, matching scenes):

| Scene (1080p) | Metric | `rustmotion` | Remotion | Speedup |
| :--- | :--- | :--- | :--- | :--- |
| **`HeavyVectors`** (300f)<br>60 particles, 3 orbital rings (120 ticks), 24 bars, 60-pt wave path, 6 cards | Render + encode<br>Total wall-clock | **12.9s**<br>**12.97s** (23.1 fps) | 28.57s<br>38.61s (7.8 fps) | **2.21× faster**<br>**2.98× faster** |
| **`HeavyBlurShadow`** (150f)<br>4 large `blur(30)` orbs + 6 cards with `blur(18)` drop shadows | Render + encode<br>Total wall-clock | **3.6s**<br>**3.68s** (40.8 fps) | 12.53s<br>22.78s (6.6 fps) | **3.48× faster**<br>**6.19× faster** |
| **`HeavyMediaImage`** (150f)<br>1080p PNG Ken Burns zoom/pan + radial vignette + lower-third + outlined captions | Render + encode<br>Total wall-clock | **3.3s**<br>**3.92s** (38.3 fps) | 6.79s<br>11.71s (12.8 fps) | **2.06× faster**<br>**2.99× faster** |

**Why `rustmotion` is faster & leaner:**
- **Zero browser overhead**: No Webpack bundling, no headless Chromium launch, no DOM/IPC serialization — startup takes **~60 ms**.
- **Optimized native pipeline**: Parallel frame rendering (`rayon` + `tiny-skia`) overlapped with streaming `ffmpeg` encoding, integer bilinear image scaling, LUT radial gradients, and 1-channel alpha drop shadows (verified **SSIM > 0.995** against full-precision reference).
- **Predictable memory & hardware encoding**: Small memory footprint for long-form 15+ minute videos, plus `--hw` support (VideoToolbox / NVENC / QSV) for even faster exports.

*(Single-machine macOS benchmark; real-world numbers vary by hardware, codec, and scene complexity.)*

### How it renders & when to choose which

| Aspect | `rustmotion` | Remotion |
| :--- | :--- | :--- |
| **Render pipeline** | Native Rust binary → parallel `rayon` + `tiny-skia` into a recycled `Pixmap` ring buffer → raw RGBA piped to `ffmpeg` stdin | Webpack/bundler → Headless Chromium (Puppeteer) frame-by-frame capture via DevTools IPC → `ffmpeg` |
| **Layout & ecosystem** | Explicit coordinates + `vstack`/`hstack`/`center_in` helpers; zero browser/Node dependencies | Full HTML/CSS (Flexbox, Grid, Tailwind), entire npm & React ecosystem |
| **3D** | Perspective 3D transforms (`rotate_3d`) & lightweight software mesh renderer (`Scene3d`) | Full WebGL / Three.js (`@remotion/three`, shaders, PBR) |
| **Scaling & license** | Built-in `--shard k/N` + `merge`; **MIT License** | Remotion Lambda / Cloud Run; source-available (commercial license required at scale) |

- **Choose `rustmotion`** for fast local/server rendering, low memory usage on long-form videos, automated/AI-agent pipelines (explainers, Shorts, data videos, captions), single-binary deployment, and unrestricted MIT licensing.
- **Choose Remotion** when you need complex HTML/CSS/Tailwind layouts, existing React/npm UI libraries, full WebGL/Three.js scenes, or managed serverless rendering with Remotion Lambda.

## Requirements
- Rust 1.75+
- `ffmpeg` on your `PATH` (for rendering video; `still` doesn't need ffmpeg)

## Try the examples

```bash
cargo run --release --example showcase -- list
cargo run --release --example showcase -- render Intro out/intro.mp4
cargo run --release --example showcase -- render Intro out/intro.gif --frames 0-99
cargo run --release --example showcase -- still Intro --frame 150
cargo run --release --example showcase -- render Counter --prop title="Visitors" --prop target=9876 --prop seconds=6 --prop theme=ocean
cargo run --release --example showcase -- render Shapes out/shapes.mp4    # shapes, evolve path, morph
cargo run --release --example showcase -- render Caption out/caption.mp4  # TikTok-style subtitles + emoji
cargo run --release --example showcase -- render Features out/features.mp4 # video + audio + blur + RTL
cargo run --release --example showcase -- studio                          # preview in the browser
```

The `showcase` example creates its own demo assets (test video & music) in `out/assets/` using ffmpeg.

## Output formats
| Output | Codec | Alpha |
|---|---|---|
| `.mp4`, `.mkv` | H.264 (`--codec h265` for HEVC) | – |
| `.mov` | ProRes 422 HQ; **ProRes 4444** when the background is transparent (`--codec prores4444`) | ✔ |
| `.webm` | VP9 (`--codec vp8` also works) | ✔ |
| `.gif` | optimal palette | ✔ (1-bit) |
| `folder/`, `x.png`, `x-%04d.png` | PNG sequence (name = frame number) + `audio.wav` in the same folder (`--no-audio` to disable) | ✔ |
| `.mp3`, `.m4a`, `.wav` | audio only (mix of all tracks) | – |

A partial render (`--frames A-B`) produces audio that is sample-for-sample identical to a slice of the
full render: audio is mixed with the composition's original timing (fades & `volume_fn` intact), then cut.

Transparent video: `Composition::new(..).background(Color::TRANSPARENT)` and then render to `.mov`,
`.webm`, or PNG. Example: `render Overlay out/overlay.mov` (a lower third for video editors).

## Minimal example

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
                text("Hello, Rust!", &font)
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

## Render options

```sh
cargo run --release -- render Intro out/intro.mp4 --crf 20 --preset fast   # quality + x264/x265 speed preset
cargo run --release -- render Intro out/intro.mp4 --bitrate 8M             # fixed bitrate instead of CRF
cargo run --release -- render Intro out/intro.mp4 --loudnorm -14           # EBU R128 loudness normalization (LUFS)
cargo run --release -- render Intro out/intro-4k.mp4 --scale 3             # 3× the resolution (vectors stay sharp)
cargo run --release -- render Intro out/draft.mp4 --scale 0.5 --every-nth-frame 2   # fast draft
cargo run --release -- render Intro out/silent.mp4 --muted                 # no audio
cargo run --release -- render Intro out/fast.mp4 --hw                      # hardware encoder (NVENC / QuickSync / VideoToolbox) if one works, else software
cargo run --release -- render Intro out/x.mp4 --encoder h264_nvenc         # choose any ffmpeg encoder
```

In code: `RenderOptions { crf: Some(20), preset: Some("fast".into()), loudnorm: Some(-14.0), scale: 2.0, hardware: true, ..RenderOptions::new("out.mp4") }`.

### Distributed rendering

Split one video over several machines — each renders a slice, then `merge` joins them without
re-encoding and adds the audio once:

```sh
# machine 1..4 (same binary, same props):
cargo run --release -- render Intro part-1.mp4 --shard 1/4
cargo run --release -- render Intro part-2.mp4 --shard 2/4   # …etc.
# anywhere, with the parts copied together:
cargo run --release -- merge Intro out/intro.mp4 part-1.mp4 part-2.mp4 part-3.mp4 part-4.mp4
```

All parts must use the same codec and settings (the `--crf`, `--scale`, … you pass must match).

## Studio
`<bin> studio [--port 3000]` opens an interactive preview in the browser:
- composition list, real-time play/pause with frame prefetching, timeline scrubbing, loop, frame stepping
- audio plays in sync (including fades & volume), audio tracks are shown on the timeline
- **Sequence timeline**: every `Sequence` (including `Series`/`TransitionSeries`, nested) is shown
  as a bar; name them with `.named("Intro")` or `.then_named("Intro", 60, ..)`; click to jump
- edit props with controls matching their kind (number slider, colour picker, dropdown, checkbox);
  `calculate_metadata` is recomputed so duration/size follow along; invalid props are flagged
- pick a quality of 25/50/100%
- the **Render** button (mp4/mov/webm/gif/PNG/mp3/wav) runs in the background with a **progress bar**,
  fps, and a **Cancel** button
- shortcuts: Space, ←/→ (Shift = 10 frames), Home/End, L (loop), M (mute)

**Hot reload**: run from the project folder; Studio watches `src/`, `examples/`, `assets/`, and
`Cargo.toml`. When a file is saved, Studio runs `cargo build` (the command is guessed from the
binary's location, e.g. `cargo build --release --example showcase`), restarts the server, and the
browser reloads automatically **without losing the composition, frame, and props** that are open.
If the build fails, the compiler error is shown in the browser and Studio keeps using the last
version that built successfully.
Options: `--no-watch` (disable), `--build "cargo build --release --bin app"` (custom command).

The HTTP server uses only `std::net`, with no extra dependencies.

### Studio extras

- **Save as default** writes the current props to `rustmotion.props.json`; `Project::run()` (CLI and Studio) uses them as defaults from then on. **Reset** removes them.
- Renders go into a **queue** (one at a time) with progress and Cancel.
- **▦** shows a checkerboard behind transparent compositions (key `T`).
- **Zoom** the timeline with the slider, `+`/`-`, or Ctrl + scroll.

## Audio
```rust
Composition::new(...)
    .audio(Audio::new("music.mp3").volume(0.6).fade_in(1.0).fade_out(2.0).looped())
    .audio(Audio::new("whoosh.wav").from(45))               // starts at frame 45
    .audio(Audio::new("narration.wav").from(90).duration(120).trim_start(2.5))
    // Per-frame volume curve (frames counted from the clip start), e.g. ducking during narration:
    .audio(Audio::new("bgm.mp3").volume_fn(|f| interpolate_clamped(f as f32, &[80.0, 90.0, 210.0, 220.0], &[1.0, 0.2, 0.2, 1.0])))
```
The volume curve is linearly interpolated 100×/second (via ffmpeg's `asendcmd`) so it doesn't
"crackle", and the Studio preview uses the same curve. Clips shorter than their duration are shown at
the length of the original file (read with ffprobe).
All tracks are mixed by ffmpeg (`amix`) and muxed as AAC (mp4) or Opus (webm).
Partial renders (`--frames A-B`) shift the audio so it stays in sync. GIFs have no audio.

Audio clips also support `.playback_rate(1.5)` (speed, pitch preserved) and `.pitch(semitones)`.
The soundtrack of a `video(..)` layer is added to the render automatically (with its start, trim and
playback rate); use `.volume(0.5)` or `.muted()` on the layer to change that.

## Video as a layer
```rust
let clip = Video::open("clip.mp4")?;          // probed with ffprobe
video(&clip, 0.0, 0.0, 1280.0, 720.0)          // follows ctx.frame
    .start_from(30).playback_rate(1.5).looped()
```
Frames are decoded by streaming through ffmpeg with a cache and automatic seeking (random access in Studio stays fast).
Put it inside `sequence(...)` to delay its start. For the clip's sound, add `Audio::new("clip.mp4")`.

## Effects
`.blur(sigma)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)` — the subtree is rendered into a
layer the size of its *bounding box* only (not the whole canvas), then given a gaussian blur (3× box blur,
processed in parallel; large sigmas are computed at reduced resolution). Effects scale along with the
transform and can be stacked: `text(..).glow(orange, 10.0).blur(focus)`.

`.opacity()` on a group with several elements uses a layer, so overlapping parts don't
"show through" (just like CSS `opacity`). A single element still takes the fast path.

## Text
Shaping uses **rustybuzz** (a HarfBuzz port): kerning, ligatures, joined Arabic letters, and
bidi ordering (mixed RTL/LTR) via **unicode-bidi**. Fonts have a fallback chain:
`Font::load("a.ttf")?.fallback(&Font::load("noto-arabic.ttf")?)`. `Font::system_sans` automatically
adds a wide-coverage fallback (DejaVu/Noto) when available.

### Outline, mixed styles, variable fonts, Google Fonts

```rust
// Outline behind the fill (TikTok look)
text("HELLO", &font).size(120.0).fill(Color::WHITE).stroke(Color::BLACK, 14.0)

// Several styles in one wrapped paragraph
rich_text([span("Made with "), span("Rust").font(&bold).fill(Color::hex("#f74c00")).size(64.0)], &regular)
    .size(40.0).align(Align::Center).at(640.0, 300.0).wrap(900.0)

// Variable fonts and Google Fonts (downloaded once, cached on disk)
let inter = Font::google_variable("Inter", false)?;
text("Weight", &inter.weight(650.0))
let poppins = Font::google("Poppins", 800)?;
```

`CaptionStyle { outline: Some((Color::BLACK, 10.0)), .. }` adds the outline to captions.

### Colour emoji
Colour emoji are drawn directly from the system emoji font (Noto Color Emoji / Apple Color Emoji
as CBDT/sbix bitmaps, Segoe UI Emoji as COLR layers). `Font::system_sans` adds it
automatically; for other fonts: `font.fallback(&Font::emoji()?)`. ZWJ sequences (👨‍👩‍👧), flags (🇮🇩),
keycaps (1️⃣), and variation selectors (❤️) are handled through shaping.

## Props & `calculate_metadata`
```rust
Composition::new("Counter", 1080, 1080, 30.0, 120, |ctx| {
    let target = ctx.prop_f32("target");        // number
    let color = ctx.prop_color("color");        // Color
    let theme = ctx.prop_or("theme", "forest"); // choice
    let emoji = ctx.prop_bool("emoji");         // bool
    // …
})
.prop("title", "Total Users")
.prop_number("target", 12345.0, Some(0.0), Some(1_000_000.0))
.prop_number("seconds", 4.0, Some(2.0), Some(10.0))
.prop_color("color", "#86efac")
.prop_select("theme", "forest", &["forest", "ocean", "sunset"])
.prop_bool("emoji", true)
// Duration, size, fps, props, even audio can be computed from props:
.calculate_metadata(|mut m| {
    m.duration = m.seconds(m.prop_f32("seconds"));
    m
})
```
Props are validated before rendering (`--prop target=abc` → a clear error). `list` shows each
composition's props schema. `Composition::resolve(&props)` returns the composition with its final metadata.

## Paths & shapes
```rust
star(cx, cy, 5, 70.0, 30.0).radius(6.0).fill(orange)          // ready-made shapes
pie(cx, cy, 66.0, progress)                                    // pie slice / progress
svg_path("M10 80 C 40 10, 65 10, 95 80 S 150 150, 180 80")     // full SVG paths (M L H V C S Q T A Z)
    .no_fill().stroke(Color::WHITE, 4.0).evolve(t)             // "draw" the line
let m = PathMeasure::new(&p);                                   // measure a path
let pt = m.point_at_progress(t);                                // position + angle (pt.angle)
interpolate_path(&star, &heart, t)                              // morph between shapes
```

## Captions & subtitles
```rust
use rustmotion::captions::*;
let caps = load("subtitles.srt")?;                 // also .vtt and Remotion/Whisper Caption[] JSON
let pages = caption_pages(&caps, 3);               // at most 3 words per page, per sentence
// or, for per-word timing (Whisper): tiktok_pages(&words, 1200.0)
let style = CaptionStyle { size: 76.0, highlight: Color::hex("#facc15"), ..Default::default() };
// inside a component:
captions_at(&pages, ctx.time() as f64 * 1000.0, &font, &style, cx, cy)   // active word highlighted + pop
subtitle_at(&caps, ms, &font, &style, cx, cy)                            // classic subtitle
```
`to_srt` / `to_vtt` write them back out; `split_words` splits sentences into words with timing
proportional to word length.

## Transitions
```rust
let s = TransitionSeries::new()
    .then(80, scene_a)
    .transition(Presentation::slide_from_right(), 20)        // fade, slide, wipe, clock_wipe, iris,
    .then(80, scene_b)                                       // zoom, flip (3D), cube (3D), custom
    .transition_with(Presentation::wipe(Direction::FromLeft), 15, Easing::Linear)
    .then(60, scene_c);
let total = s.total();  // 80 + 80 + 60 − 20 − 15 (transitions overlap, like Remotion)
```

## Images, GIF, SVG, Lottie

```rust
image(&load_image("photo.jpg")?, x, y, w, h)                  // PNG, JPEG, WebP, GIF (first frame), SVG
svg(&Svg::load("logo.svg")?, x, y, w, h)                      // vector: sharp at any scale
gif(&Gif::load("spin.gif")?, ctx, x, y, w, h)                 // animated, follows ctx.time()
lottie(&Lottie::load("loader.json")?, ctx, x, y, w, h)        // Lottie / Bodymovin
```

The Lottie player covers shape layers (rect/ellipse/path, fill/stroke, trim paths, group transforms),
solids, null layers and parenting, precompositions, bezier easing and hold keyframes.
Not supported: text/image layers, masks and mattes, gradients (drawn with their first colour),
expressions, effects.

## Motion blur

```rust
motion_blur(12, 180.0, |ctx| my_scene(ctx))   // 12 samples, 180° shutter
```

Animate with `ctx.f()` / `ctx.time()` (they include the sub-frame offset) so the in-between samples move.
`Composition::motion_blur(samples, angle)` applies it to the whole composition.

## 3D
`.rotate_3d(rx, ry, cx, cy)`, `.rotate_x_3d(..)`, `.rotate_y_3d(..)` rotate a node with real
perspective (like CSS `perspective(1000px) rotateX() rotateY()`); `.transform_3d(Rotate3d { .. })`
lets you set the perspective distance and Z shift. The node is rendered flat into a layer and then mapped onto the
projected quad (homography + bilinear sampling), so text, video, and effects tilt correctly too.
The `flip` and `cube(direction)` transitions use this engine.

### Real 3D scenes

```rust
let scene = Scene3d::new()
    .camera(vec3(0.0, 2.0, 6.0), Vec3::default(), 45.0)
    .light(vec3(-0.4, 1.0, 0.6), 0.25)
    .add(Object3d::new(Mesh::torus(1.0, 0.3, 40, 16), Color::hex("#f97316")).rotate(t * 2.0, t * 3.0, 0.0))
    .add(Object3d::new(Mesh::load_obj("model.obj")?.normalized(1.5), Color::hex("#22c55e")).at(2.0, 0.0, 0.0));
scene.render(0.0, 0.0, 1280.0, 720.0)   // → a Node
```

A small software renderer: meshes (`cube`, `sphere`, `torus`, `plane`, OBJ files), perspective camera,
diffuse + ambient light, depth-sorted triangles. No textures, shadows or intersecting geometry.

## Web player

Compile a composition to WebAssembly and play it in a `<canvas>` — no server-side rendering:

```rust
// a cdylib crate; build with `cargo build --release --target wasm32-unknown-unknown`
fn composition() -> Composition { Composition::new("Hello", 1280, 720, 30.0, 90, |ctx| fill_frame(ctx, Color::hex("#0f172a"))) }
rustmotion::export_player!(composition);
```

```js
import { RustmotionPlayer } from './rustmotion-player.js';
const player = await RustmotionPlayer.create({ wasm: 'hello.wasm', canvas, controls, fonts: ['Inter.ttf'], autoplay: true });
player.seek(30); player.setProp('title', 'Hi');
```

Browsers have no system fonts, so pass font files (`fonts: [...]`). A full demo with controls and
editable props is in [`examples/web-player`](examples/web-player) (`./build.sh`, then serve the folder).

## Randomness & noise
`random(seed)` is deterministic (same result on every frame, thread, and machine). A seed can be a string, a number,
or a tuple: `random(("particle", i))`. `noise2d`/`noise3d` produce smooth values in −1..1;
use `z = time` for flowing motion.

## Audio visualisation
```rust
let music = AudioData::load("music.mp3")?;            // decoded once, cached
let bars  = music.spectrum(ctx.global_frame, ctx.fps, SpectrumOptions::bars(64)); // 0..1, low frequencies first
let level = music.volume(ctx.global_frame, ctx.fps);  // RMS 0..1
let wave  = music.waveform(ctx.global_frame, ctx.fps, 160, 0.08);
```
`ctx.global_frame` is the absolute frame in the composition, so it stays in sync with the music even
when used inside a `Sequence`/transition.

## Primitives
- Shapes: `rect` (+ `.radius`), `circle`, `line`, `polygon`, `arc`, `path`, `svg_path`, `star`, `regular_polygon`, `triangle`, `pie`, `heart`, `ellipse`; `.trim(a, b)`, `.evolve(t)`
- Text: `text(s, &font)` + `.size .at .align .line_height .letter_spacing .max_chars` (typewriter effect), multi-line with `\n`
- Paint: `Color` (`hex`, `with_alpha`, `mix`), `Paint::linear`, `Paint::radial`
- Modifiers (applied in call order): `.fill .stroke .translate .scale_at .rotate_at .opacity .transform`
- Video/effects: `video(..)`, `.start_from .playback_rate .looped`, `.blur .shadow .glow`, colour filters, `.blend`
- Mask: `.clip_rect .clip_circle .clip_path .mask .mask_inverted`
- Time: `sequence` (+ `.named("..")`), `Series`, `TransitionSeries` (+ `then_named`), `loop_sequence`, `freeze`
- Fonts: `Font::load(path)`, `Font::find(&[..])`, `.fallback(&font)`, `Font::system_sans(bold)` (can be overridden with the env var `RUSTMOTION_FONT`)

## Structure
```
src/anim.rs     interpolate, Easing, spring
src/node.rs     scene tree + builder API
src/font.rs     shaping (rustybuzz) + bidi + fallback → vector paths + colour emoji
src/paths.rs    SVG path parser, PathMeasure, trim/evolve, morph
src/shapes.rs   star, polygon, triangle, pie, heart, ellipse, rounded corners
src/captions.rs SRT/VTT/JSON, word pages, caption rendering
src/timeline.rs Sequence collector for the Studio timeline
src/render.rs   rasterisation (tiny-skia)
src/effects.rs  gaussian blur, shadows, colour matrices, 3D projection + warp
src/transitions.rs TransitionSeries + presentations
src/random.rs   random(seed), noise2d/noise3d
src/audio_viz.rs audio decoding, FFT spectrum, waveform, RMS
src/video.rs    streaming video decoder (ffmpeg) + cache
src/audio.rs    audio tracks → ffmpeg filter_complex
src/images.rs   JPEG/WebP/GIF/SVG loading, animated GIF
src/lottie.rs   Lottie (Bodymovin) player
src/three.rs    meshes, OBJ, camera, lighting (software 3D)
src/google_fonts.rs  Google Fonts download + cache
src/player.rs   WebAssembly player export (+ player/rustmotion-player.js)
src/studio.rs   preview server + src/studio.html (UI)
src/project.rs  Composition, typed props, calculate_metadata, buffer-pooled render → ffmpeg, CLI
src/spec.rs     declarative JSON video spec loader (scenes, Ken Burns, captions, audio)
src/bin/rustmotion.rs  standalone CLI for zero-compile JSON spec rendering (`render-spec`, `sheet-spec`, …)
```

## Notes
- Hot reload rebuilds the binary that is currently running; on Windows a running .exe
  can't be overwritten, so use `--build` with a different `--target-dir` if needed.
- Full-canvas blur with a large sigma is still the most expensive; limit it to small elements where possible.
- Gradients in COLRv1 emoji are approximated by their average colour; bitmap emoji (Noto/Apple) render exactly.
- Hardware encoders (`--hw`) need an ffmpeg build with them and a matching GPU; otherwise rustmotion falls back to software.
- Google Fonts need `curl` and internet access the first time; later runs use the cache (`RUSTMOTION_CACHE` overrides its folder).
- Lottie and 3D cover the common subset (see their sections) — not a full After Effects / game engine.
- `calculate_metadata` is called by Studio every time props change — keep it fast (cache if needed).

## AI Agent Workflow
`rustmotion` includes first-class CLI ergonomics and documentation for coding & video-production AI agents (see [`AGENTS.md`](AGENTS.md) and [`llms.txt`](llms.txt)):

```sh
cargo run --release -- list --json                                                           # structured composition & props schema
cargo run --release -- validate Intro --props-file props.json --json                         # validate props, metadata & boundary frames
cargo run --release -- inspect Intro --props-file props.json --json                          # resolved duration, sequences & audio tracks
cargo run --release -- sheet Intro qc.png --count 9 --cols 3 --scale 0.35 --safe-zones --json # labeled contact-sheet PNG + safe zones for QC
cargo run --release -- render Intro out/intro.mp4 --hw --preset fast --loudnorm -14 --props-file props.json --json
```

**Zero-compile declarative JSON runner** (`rustmotion` binary):
```sh
cargo run --release --bin rustmotion -- validate-spec scene.json --json
cargo run --release --bin rustmotion -- sheet-spec    scene.json qc.png --safe-zones --json
cargo run --release --bin rustmotion -- render-spec   scene.json out.mp4 --hw --loudnorm -14 --json
```

Explainer/Shorts helpers in `prelude::*`: `ken_burns`, `vignette`, `image_cover`, `image_contain`, `vstack`, `hstack`, `center_in`, `safe_zone_overlay`, `.cached("key")`, and `Composition::hd_1080p` / `shorts_1080x1920` / `uhd_4k` / `square_1080`.

## License
MIT — see [LICENSE](LICENSE).
