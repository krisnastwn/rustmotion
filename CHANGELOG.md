# Changelog

All notable changes to this project are documented here.
The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/) (while below 1.0, minor versions may contain breaking changes).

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
