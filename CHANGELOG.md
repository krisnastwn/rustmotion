# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/) (while below 1.0, minor versions may contain breaking changes).

## [0.3.1] - 2026-12-22

### Fixed
- CI is green on Linux, macOS, Windows and WebAssembly again.
- Clippy errors in the 0.3.0 code (`div_ceil`, struct initialiser in `spec.rs`, range loops) and the new `chunks_exact_to_as_chunks` lint of recent stable toolchains.
- Font tests no longer fail on Windows: they now require DejaVu Sans / a bitmap emoji font specifically and are skipped otherwise.

## [0.3.0] - 2026-12-22

### Performance
- **Fast integer bilinear scaling**: Axis-aligned `Node::Image` and `Node::Video` scaling/panning (e.g. Ken Burns 1080p) uses a fixed-point bilinear blitter with opaque fast-path — **2.06× faster render / 2.99× faster wall-clock than Remotion**.
- **Fast radial gradient LUT**: Axis-aligned `Paint::Radial` fills (e.g. vignettes) use a 1024-entry premultiplied RGBA LUT with a dedicated black-vignette fast-path.
- **Fast Gaussian blur & 1-channel alpha drop shadows**: `Effect::Shadow` blurs only 1 alpha channel and composites directly onto the canvas without intermediate RGBA layer clones; `Effect::Blur` uses fast box/area downscaling and direct upscaled compositing; nested Rayon contention inside `pipe_frames` is eliminated (**3.48× faster render / 6.19× faster wall-clock than Remotion**).
- **Overlapped buffer-pooled `ffmpeg` pipeline**: `pipe_frames` overlaps parallel rendering with a dedicated `ffmpeg` writer thread and recycles `Pixmap` batches through a bounded ring pool.
- **Font & `TextLayout` caching + lazy emoji loading**: Path-cached `Font::load`, lazy loading of system colour emoji fonts (cutting macOS startup overhead from ~8.5s to ~60ms), and origin-relative `TextLayout` caching across frames.
- **Static subtree cache**: `.cached("key")` rasterizes static overlays once and blits on subsequent frames.

### Added
- **AI-Agent CLI**: `--json` machine-readable output, `--props-file <file.json>`, `inspect`, `validate`, and labeled `sheet` contact-sheet generator (`Composition::render_contact_sheet` / `render_contact_sheet_with`).
- **Declarative JSON scene runner**: Standalone `rustmotion` binary (`render-spec`, `sheet-spec`, `still-spec`, `inspect-spec`, `validate-spec`) and `rustmotion::spec` module for zero-compile video iteration.
- **Explainer, Shorts & Layout helpers**: `ken_burns`, `vignette`, `image_cover`, `image_contain`, `vstack`, `hstack`, `center_in`, `safe_zone_overlay` (`--safe-zones`), and canvas presets (`Composition::hd_1080p`, `shorts_1080x1920`, `uhd_4k`, `square_1080`).
- **Encoding & audio options**: `--preset <veryfast|fast|medium|slow>` for H.264/H.265 and `--loudnorm <LUFS>` (EBU R128 loudness normalization, e.g. `-14`).
- **AI Agent docs**: Added `AGENTS.md`, `llms.txt`, and 1080p benchmark comparison in `README.md`.

### Fixed
- `font::tests::kerning_reduces_width` now selects a font with kerning tables on macOS.

## [0.2.0] - 2026-12-21

### Added
- **Images**: JPEG, WebP, GIF and SVG input (`load_image`), vector `svg(..)` that stays sharp at any scale, animated GIF (`Gif`, `gif(..)`, `LoopBehavior`).
- **Lottie** player (`Lottie`, `lottie(..)`): shape layers, trim paths, parenting, precomps, bezier easing.
- **Text**: outline (`.stroke(..)` on text, `CaptionStyle::outline`), mixed styles in one paragraph (`rich_text`, `span`), variable fonts (`Font::weight`, `Font::variation`, `Font::axes`).
- **Google Fonts**: `Font::google`, `Font::google_italic`, `Font::google_variable` with an on-disk cache.
- **Render options**: `--crf`, `--bitrate`, `--scale`, `--muted`, `--every-nth-frame`, `--encoder`, `--hw` (hardware encoders with software fallback).
- **Distributed rendering**: `render --shard I/N` and the `merge` command.
- **Motion blur**: `motion_blur(..)` and `Composition::motion_blur(..)`; `Ctx::sub`, `Ctx::shifted`.
- **Audio**: `Audio::playback_rate` and `Audio::pitch`; the soundtrack of `video(..)` layers is mixed in automatically (`.volume()`, `.muted()`).
- **3D**: real meshes, OBJ loader, perspective camera and lighting (`Scene3d`, `Mesh`, `Object3d`).
- **Web player**: compile a composition to WebAssembly (`export_player!`) and play it with `player/rustmotion-player.js`; demo in `examples/web-player`.
- **Studio**: "Save as default" props (`rustmotion.props.json`), render queue, checkerboard for transparent compositions, timeline zoom.
- Project template (`template/`), GitHub Actions CI (Linux, macOS, Windows, WebAssembly) and a release workflow.

### Changed
- `Ctx::f()`, `Ctx::time()` and `Ctx::progress()` include the sub-frame offset (identical to before outside motion blur).
- `Ctx` has a new public field `sub`; code that builds a `Ctx` by hand must set it (`0.0`).
- `Node` has new variants (`Svg`, `RichText`, `MotionBlur`) and `TextNode` / `VideoNode` / `RenderOptions` / `Audio` have new fields.
- `Project::run()` applies props saved from Studio as defaults.

## [0.1.0] - 2026-12-01

Initial public release: compositions, springs and interpolation, Studio with hot reload, audio, video layers,
blur/shadow/colour filters/masks, text shaping with colour emoji, paths and shapes, captions, transitions,
2.5D transforms, typed props with `calculate_metadata`, and many output formats.
