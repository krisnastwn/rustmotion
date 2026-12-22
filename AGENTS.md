# AGENTS.md — AI Agent Guide for `rustmotion`

This guide helps coding and video-production AI agents author, validate, visually QC, and render videos with `rustmotion` cleanly on the first try.

## 1. Mental Model
- Every video is a `Composition` whose body is a pure function `Fn(&Ctx) -> Node`.
- Coordinate system: `(0, 0)` is **top-left**, `+x` right, `+y` down. `ctx.center()` returns `(width/2, height/2)`.
- `ctx.frame` (`i64`) is 0-indexed relative to the nearest `sequence(...)`. Use `ctx.f()` (`f32`), `ctx.time()` (seconds), or `ctx.progress()` (`0.0..=1.0`) for smooth animation and motion blur.
- **Load heavy assets ONCE outside the closure** (`Font::system_sans`, `Font::load`, `load_image`, `Svg::load`, `Gif::load`, `Video::open`, `captions::load`) and move/clone their cheap `Arc` handles into the composition closure. Never read files from disk inside `Fn(&Ctx) -> Node`.

## 2. Recommended Agent Workflow (Zero-Guesswork Loop)

Always run in `--release` mode (dev builds are much slower for rasterization).

```bash
# 1. Discover compositions and props schema as JSON
cargo run --release -- list --json

# 2. Validate props, calculate_metadata, and boundary frames before rendering
cargo run --release -- validate MyVideo --props-file props.json --json

# 3. Inspect resolved duration, sequences, and audio tracks
cargo run --release -- inspect MyVideo --props-file props.json --json

# 4. Visual self-QC: render 9 evenly-spaced labeled frames into ONE contact sheet PNG
cargo run --release -- sheet MyVideo out/qc-sheet.png --count 9 --cols 3 --scale 0.35 --safe-zones --props-file props.json --json

# 5. Final render (hardware encode + YouTube -14 LUFS loudness normalization)
cargo run --release -- render MyVideo out/final.mp4 --hw --crf 20 --preset fast --loudnorm -14 --props-file props.json --json
```

### Zero-Compile Declarative JSON Mode (`rustmotion` binary)
For fast iteration without compiling Rust per video, install/build the standalone `rustmotion` binary and drive it with a `scene.json` file (scenes, Ken Burns, transitions, audio tracks, Whisper/SRT captions):

```bash
rustmotion validate-spec scene.json --json
rustmotion sheet-spec    scene.json qc.png --count 9 --cols 3 --safe-zones --json
rustmotion render-spec   scene.json out.mp4 --hw --crf 20 --loudnorm -14 --json
```

### Why these flags matter for agents
- `--json`: Emits clean structured JSON to `stdout` and suppresses `\r` progress bar spam on `render`.
- `--props-file <file.json>`: Passes complex/multi-line props cleanly without shell-escaping bugs. Individual `--prop key=value` flags override keys from the file.
- `sheet`: Lets multimodal agents inspect pacing, typography, framing, and safe zones across the entire video by reading **1 image** instead of rendering/opening dozens of frames.
- `validate`: Catches invalid prop types/ranges, invalid metadata, and frame-0 / last-frame construction errors before spending time encoding.

## 3. Core API Cheatsheet (`use rustmotion::prelude::*;`)

### Layout & Primitives
- Canvas presets: `Composition::hd_1080p(...)`, `Composition::shorts_1080x1920(...)`, `Composition::uhd_4k(...)`, `Composition::square_1080(...)`.
- `group([node1, node2, ...])` — stack children back-to-front (painter's order).
- `vstack(x, y, gap, ctx, [...])`, `hstack(x, y, gap, ctx, [...])`, `center_in(node, x, y, w, h, ctx)` — bounds-based auto-layout helpers.
- `fill_frame(ctx, color_or_paint)` — full-canvas background rectangle.
- `rect(x, y, w, h).radius(r).fill(paint).stroke(paint, width)`
- `circle(cx, cy, r)`, `ellipse(cx, cy, rx, ry)`, `line(x1, y1, x2, y2)`, `polygon(&pts)`, `svg_path(d)`
- `image(&pixmap, x, y, w, h)`, `image_cover(&pixmap, x, y, w, h)`, `image_contain(&pixmap, x, y, w, h)`.
- `video(&clip, x, y, w, h).start_from(f).playback_rate(r).looped().muted()`
- `svg(&svg_doc, x, y, w, h)`, `gif(&gif_doc, ctx, x, y, w, h)`, `lottie(&lottie_doc, ctx, x, y, w, h)`
- `.cached("static-key")` — rasterize static overlays (vignette, lower-third, watermark) once and reuse across frames.
- `safe_zone_overlay(ctx)` — translucent Shorts 9:16 or YouTube 16:9 safe-zone QC guide (or pass `--safe-zones` to `sheet`/`still`).

### Explainer & Shorts Fast-Path Helpers
- `ken_burns(&pixmap, ctx, start_scale, end_scale, pan_x, pan_y)` — full-frame Ken Burns zoom + pan (hits the fast integer bilinear blitter).
- `vignette(ctx, inner_alpha, outer_alpha)` — full-frame black radial vignette (hits the fast radial LUT path).
- `text(s, &font).size(px).align(Align::Center).at(x, y).fill(color).stroke(Color::BLACK, 14.0).wrap(max_w)`
- `rich_text([span("A "), span("B").fill(yellow).font(&bold)], &regular).size(56.0).wrap(900.0)`
- Captions: `captions::load("subs.srt" | "subs.json")`, `tiktok_pages(&words, 1200.0)`, `captions_at(&pages, ms, &font, &style, x, y)`.

### Transforms, Effects & Masking (chained on any `Node`)
- `.translate(dx, dy)`, `.scale_at(s, cx, cy)`, `.rotate_at(deg, cx, cy)`, `.opacity(0.0..=1.0)`
- `.blur(sigma)`, `.shadow(color, blur, dx, dy)`, `.glow(color, blur)`
- `.grayscale(v)`, `.brightness(v)`, `.contrast(v)`, `.saturate(v)`, `.blend(BlendMode::Multiply)`
- `.clip_rect(x, y, w, h, radius)`, `.clip_circle(cx, cy, r)`, `.mask(mask_node)`

### Animation & Sequencing
- `interpolate_clamped(ctx.f(), &[0.0, 30.0], &[0.0, 1.0])`
- `interpolate_with(ctx.f(), &[0.0, 30.0], &[0.0, 100.0], Easing::EaseOutCubic)`
- `spring(ctx.f(), ctx.fps, SpringConfig { damping: 12.0, ..Default::default() })`
- `sequence(from, duration, |ctx| ...).named("Intro")`
- `Series::new().then_named("Hook", 90, |ctx| ...).then_named("Body", 180, |ctx| ...).build()`
- `TransitionSeries::new().then(90, scene_a).transition(Presentation::fade(), 15).then(90, scene_b)`

### Audio
- Attach to `Composition`: `.audio(Audio::new("vo.wav").from(0).volume(1.0).fade_out(0.5))`
- Dynamic ducking: `.audio(Audio::new("bgm.mp3").looped().volume_fn(|f| ...))`

## 4. Performance Rules for Generated Code
1. **Always compile with `--release`** for `sheet`, `still`, and `render`.
2. **Preload assets once** before `Project::new()`, never inside the frame closure.
3. **Prefer axis-aligned transforms** (`translate` + `scale_at`, e.g. `ken_burns`) for 1080p/4K images and video layers — they use the SIMD-friendly integer bilinear fast path.
4. **Use `--hw`** when rendering H.264/H.265 on machines with GPU encoders (macOS VideoToolbox, NVIDIA NVENC, Intel QSV).
5. **Short-circuit invisible nodes**: return `Node::Empty` when opacity is `0.0` or a scene is outside its active frame range (or wrap in `sequence(from, dur, ...)`).

## 5. Common Pitfalls
- `Font::system_sans(true)` works on macOS/Linux/Windows; if running in a minimal container without system fonts, pass `Font::load("path/to/font.ttf")` or set `RUSTMOTION_FONT`.
- Text `(x, y)` is the **top** of the text box (not baseline), and horizontal alignment (`Align::Left/Center/Right`) anchors at `x`.
- For transparent output (`.mov` ProRes 4444 or `.webm` VP9), set `.background(Color::TRANSPARENT)` on `Composition`.
- All dimensions for H.264/H.265 `yuv420p` should be even (e.g. `1920x1080`, `1080x1920`).
