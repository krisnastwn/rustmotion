//! Declarative JSON scene runner so AI agents and scripts can render videos
//! without compiling Rust code for every episode.
//!
//! Load a `scene.json` file into a [`Composition`] via [`load_spec`], or run it
//! directly with the `rustmotion` binary (`render-spec`, `sheet-spec`, `inspect-spec`, `validate-spec`).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;
use tiny_skia::Pixmap;

use crate::audio::Audio;
use crate::captions::{self, CaptionPage, CaptionStyle};
use crate::font::Font;
use crate::images::load_image;
use crate::node::{
    danger_flash_colored, fill_frame, group, image_contain, image_cover, ken_burns,
    ken_burns_motion, rect, text, vignette, Color, KenBurnsMotion,
};
use crate::project::Composition;
use crate::transitions::{Direction, Presentation, TransitionSeries};
use crate::Ctx;

fn resolve_path(base_dir: &Path, raw: &str) -> PathBuf {
    let p = Path::new(raw);
    if p.is_absolute() { p.to_path_buf() } else { base_dir.join(p) }
}

fn opt_f32(v: &Value, key: &str, default: f32) -> f32 {
    v.get(key).and_then(Value::as_f64).map(|x| x as f32).unwrap_or(default)
}

fn opt_u32(v: &Value, key: &str, default: u32) -> u32 {
    v.get(key).and_then(Value::as_u64).map(|x| x as u32).unwrap_or(default)
}

fn opt_color(v: &Value, key: &str, default: Color) -> Result<Color, String> {
    match v.get(key).and_then(Value::as_str) {
        Some(s) => Color::parse(s).ok_or_else(|| format!("invalid color for '{key}': {s:?}")),
        None => Ok(default),
    }
}

fn parse_transition(name: &str) -> Presentation {
    match name.to_ascii_lowercase().as_str() {
        "slide" | "slide_left" | "slide-left" => Presentation::slide_from_right(),
        "slide_right" | "slide-right" => Presentation::slide(Direction::FromLeft),
        "wipe" | "wipe_left" | "wipe-left" => Presentation::wipe(Direction::FromLeft),
        "wipe_right" | "wipe-right" => Presentation::wipe(Direction::FromRight),
        "zoom" => Presentation::zoom(),
        "clock" | "clock_wipe" => Presentation::clock_wipe(),
        "iris" => Presentation::iris(),
        _ => Presentation::fade(),
    }
}

struct ParsedScene {
    name: Option<String>,
    duration: i64,
    background: Option<Color>,
    image: Option<Arc<Pixmap>>,
    fit_contain: bool,
    kb: Option<[f32; 4]>,
    motion: Option<KenBurnsMotion>,
    danger_flash: Option<(Color, f32, f32)>,
    sfx: Option<(String, f32)>,
    vignette: Option<(f32, f32)>,
    title: Option<String>,
    subtitle: Option<String>,
    transition: Option<(String, i64)>,
}

struct ParsedCaptions {
    pages: Arc<Vec<CaptionPage>>,
    raw: Arc<Vec<captions::Caption>>,
    tiktok: bool,
    style: CaptionStyle,
    y: f32,
}

/// Parse a declarative JSON video spec string, resolving relative asset paths against `base_dir`.
pub fn parse_spec(json_str: &str, base_dir: &Path) -> Result<Composition, String> {
    let root: Value = serde_json::from_str(json_str).map_err(|e| format!("invalid spec JSON: {e}"))?;
    let id = root.get("id").and_then(Value::as_str).unwrap_or("SpecVideo").to_string();
    let width = opt_u32(&root, "width", 1920).max(2);
    let height = opt_u32(&root, "height", 1080).max(2);
    let fps = opt_f32(&root, "fps", 30.0).max(1.0);
    let background = opt_color(&root, "background", Color::hex("#020617"))?;

    let bold_font = match root.get("font").and_then(Value::as_str) {
        Some(p) => Font::load(resolve_path(base_dir, p))?,
        None => Font::system_sans(true)?,
    };
    let regular_font = match root.get("regular_font").and_then(Value::as_str) {
        Some(p) => Font::load(resolve_path(base_dir, p))?,
        None => Font::system_sans(false).unwrap_or_else(|_| bold_font.clone()),
    };

    let global_vignette = root.get("vignette").and_then(Value::as_array).and_then(|arr| {
        if arr.len() == 2 {
            Some((arr[0].as_f64()? as f32, arr[1].as_f64()? as f32))
        } else {
            None
        }
    });

    // Parse scenes
    let scenes_arr = root
        .get("scenes")
        .and_then(Value::as_array)
        .ok_or("spec JSON must contain a non-empty 'scenes' array")?;
    if scenes_arr.is_empty() {
        return Err("spec JSON 'scenes' array cannot be empty".into());
    }

    let mut parsed_scenes = Vec::with_capacity(scenes_arr.len());
    for (idx, sv) in scenes_arr.iter().enumerate() {
        let duration = sv
            .get("duration")
            .and_then(Value::as_i64)
            .or_else(|| sv.get("seconds").and_then(Value::as_f64).map(|s| (s * fps as f64).round() as i64))
            .ok_or_else(|| format!("scene[{idx}] requires 'duration' (frames) or 'seconds'"))?;
        if duration < 1 {
            return Err(format!("scene[{idx}] duration must be >= 1 (got {duration})"));
        }
        let image = match sv.get("image").and_then(Value::as_str) {
            Some(p) => Some(load_image(resolve_path(base_dir, p))?),
            None => None,
        };
        let fit_contain = sv.get("fit").and_then(Value::as_str).is_some_and(|s| s.eq_ignore_ascii_case("contain"));
        let kb = sv.get("ken_burns").and_then(Value::as_array).and_then(|a| {
            if a.len() == 4 {
                Some([a[0].as_f64()? as f32, a[1].as_f64()? as f32, a[2].as_f64()? as f32, a[3].as_f64()? as f32])
            } else {
                None
            }
        });
        let motion = sv.get("motion").and_then(Value::as_str).and_then(KenBurnsMotion::parse);
        let danger_flash = match sv.get("danger_flash") {
            Some(Value::Bool(true)) => Some((Color::hex("#FF3B30"), 8.0, 0.26)),
            Some(Value::Object(obj)) => {
                let col = match obj.get("color").and_then(Value::as_str) {
                    Some(c) => Color::parse(c).ok_or_else(|| format!("invalid danger_flash color: {c:?}"))?,
                    None => Color::hex("#FF3B30"),
                };
                let frames = obj.get("frames").and_then(Value::as_f64).unwrap_or(8.0) as f32;
                let alpha = obj.get("alpha").and_then(Value::as_f64).unwrap_or(0.26) as f32;
                Some((col, frames, alpha))
            }
            _ => None,
        };
        let sfx = sv.get("sfx").and_then(Value::as_str).map(|p| {
            let vol = opt_f32(sv, "sfx_volume", 0.30);
            (resolve_path(base_dir, p).to_string_lossy().into_owned(), vol)
        });
        let sc_vignette = sv.get("vignette").and_then(Value::as_array).and_then(|a| {
            if a.len() == 2 {
                Some((a[0].as_f64()? as f32, a[1].as_f64()? as f32))
            } else {
                None
            }
        });
        let bg = if sv.get("background").is_some() {
            Some(opt_color(sv, "background", background)?)
        } else {
            None
        };
        let transition = sv.get("transition").and_then(Value::as_str).map(|t| {
            let frames = sv.get("transition_frames").and_then(Value::as_i64).unwrap_or(12).max(1);
            (t.to_string(), frames)
        });
        parsed_scenes.push(ParsedScene {
            name: sv.get("name").and_then(Value::as_str).map(String::from),
            duration,
            background: bg,
            image,
            fit_contain,
            kb,
            motion,
            danger_flash,
            sfx,
            vignette: sc_vignette,
            title: sv.get("title").and_then(Value::as_str).map(String::from),
            subtitle: sv.get("subtitle").and_then(Value::as_str).map(String::from),
            transition,
        });
    }

    // Parse optional captions
    let parsed_captions = if let Some(cv) = root.get("captions") {
        let cap_path = cv.get("path").and_then(Value::as_str).ok_or("captions.path is required")?;
        let raw = captions::load(resolve_path(base_dir, cap_path))?;
        let mode = cv.get("mode").and_then(Value::as_str).unwrap_or("tiktok");
        let tiktok = !mode.eq_ignore_ascii_case("subtitle");
        let pages = if let Some(max_w) = cv.get("max_words").and_then(Value::as_u64) {
            captions::caption_pages(&raw, max_w.max(1) as usize)
        } else {
            let combine_ms = cv.get("combine_ms").and_then(Value::as_f64).unwrap_or(1200.0);
            captions::tiktok_pages(&raw, combine_ms)
        };
        let mut style = CaptionStyle {
            size: opt_f32(cv, "size", if height > width { 76.0 } else { 68.0 }),
            color: opt_color(cv, "color", Color::WHITE)?,
            highlight: opt_color(cv, "highlight", Color::hex("#facc15"))?,
            ..Default::default()
        };
        if let Some(arr) = cv.get("outline").and_then(Value::as_array) {
            if arr.len() == 2 {
                if let (Some(c_str), Some(w)) = (arr[0].as_str(), arr[1].as_f64()) {
                    let col = Color::parse(c_str).ok_or_else(|| format!("invalid captions.outline color: {c_str:?}"))?;
                    style.outline = Some((col, w as f32));
                }
            }
        } else {
            style.outline = Some((Color::BLACK, (style.size * 0.16).max(6.0)));
        }
        let default_y = if height > width { height as f32 - 380.0 } else { height as f32 - 190.0 };
        let y = opt_f32(cv, "y", default_y);
        Some(Arc::new(ParsedCaptions {
            pages: Arc::new(pages),
            raw: Arc::new(raw),
            tiktok,
            style,
            y,
        }))
    } else {
        None
    };

    // Build TransitionSeries + track per-scene start frames for per-scene SFX
    let mut series = TransitionSeries::new();
    let mut scene_sfx_tracks: Vec<(i64, String, f32)> = Vec::new();
    let mut cursor_frame: i64 = 0;
    let total_scenes = parsed_scenes.len();
    for (idx, sc) in parsed_scenes.into_iter().enumerate() {
        let trans = sc.transition.clone();
        let bfont = bold_font.clone();
        let rfont = regular_font.clone();
        let dur = sc.duration;
        if let Some((sfx_path, sfx_vol)) = sc.sfx.clone() {
            scene_sfx_tracks.push((cursor_frame, sfx_path, sfx_vol));
        }
        let name = sc.name.clone().unwrap_or_else(|| format!("Scene {}", idx + 1));
        series = series.then_named(&name, dur, move |ctx: &Ctx| {
            let mut nodes = Vec::new();
            if let Some(bg) = sc.background {
                nodes.push(fill_frame(ctx, bg));
            }
            if let Some(pm) = &sc.image {
                let img_node = if let Some([s0, s1, px, py]) = sc.kb {
                    ken_burns(pm, ctx, s0, s1, px, py)
                } else if let Some(mot) = sc.motion {
                    ken_burns_motion(pm, ctx, mot)
                } else if sc.fit_contain {
                    image_contain(pm, 0.0, 0.0, ctx.width as f32, ctx.height as f32)
                } else {
                    image_cover(pm, 0.0, 0.0, ctx.width as f32, ctx.height as f32)
                };
                nodes.push(img_node);
            }
            if let Some((a0, a1)) = sc.vignette {
                nodes.push(vignette(ctx, a0, a1));
            }
            if let Some((col, frames, alpha)) = sc.danger_flash {
                nodes.push(danger_flash_colored(ctx, col, frames, alpha));
            }
            if sc.title.is_some() || sc.subtitle.is_some() {
                let is_vert = ctx.height > ctx.width;
                let pad_x = if is_vert { 64.0 } else { 90.0 };
                let top_y = if is_vert { 220.0 } else { 72.0 };
                let box_w = (ctx.width as f32 - pad_x * 2.0).min(760.0);
                let box_h = if sc.subtitle.is_some() { 108.0 } else { 68.0 };
                nodes.push(
                    rect(pad_x, top_y, box_w, box_h)
                        .radius(14.0)
                        .fill(Color::rgba(2, 6, 23, 200))
                        .stroke(Color::hex("#facc15"), 2.5),
                );
                if let Some(t) = &sc.title {
                    nodes.push(text(t, &bfont).size(32.0).at(pad_x + 24.0, top_y + 18.0).fill(Color::hex("#facc15")));
                }
                if let Some(sub) = &sc.subtitle {
                    nodes.push(text(sub, &rfont).size(22.0).at(pad_x + 24.0, top_y + 60.0).fill(Color::hex("#e2e8f0")));
                }
            }
            group(nodes)
        });
        cursor_frame += dur;
        if idx + 1 < total_scenes {
            if let Some((tname, tframes)) = trans {
                series = series.transition(parse_transition(&tname), tframes);
                cursor_frame = (cursor_frame - tframes).max(0);
            }
        }
    }

    let total_frames = series.total().max(1);
    let series_node = Arc::new(series.build());
    let cap_font = bold_font.clone();

    let mut comp = Composition::new(id, width, height, fps, total_frames, move |ctx| {
        let mut layers = vec![(*series_node).clone()];
        if let Some((a0, a1)) = global_vignette {
            layers.push(vignette(ctx, a0, a1).cached("spec-global-vignette"));
        }
        if let Some(caps) = &parsed_captions {
            let ms = ctx.time() as f64 * 1000.0;
            let cx = ctx.width as f32 * 0.5;
            let node = if caps.tiktok {
                captions::captions_at(&caps.pages, ms, &cap_font, &caps.style, cx, caps.y)
            } else {
                captions::subtitle_at(&caps.raw, ms, &cap_font, &caps.style, cx, caps.y)
            };
            layers.push(node);
        }
        group(layers)
    })
    .background(background);

    // Attach per-scene SFX tracks
    for (start_f, sfx_path, sfx_vol) in scene_sfx_tracks {
        comp = comp.audio(Audio::new(sfx_path).from(start_f).volume(sfx_vol));
    }

    // Attach audio tracks
    if let Some(audio_arr) = root.get("audio").and_then(Value::as_array) {
        for (idx, av) in audio_arr.iter().enumerate() {
            let p = av.get("path").and_then(Value::as_str).ok_or_else(|| format!("audio[{idx}].path is required"))?;
            let resolved = resolve_path(base_dir, p).to_string_lossy().into_owned();
            let mut track = Audio::new(resolved)
                .from(av.get("from").and_then(Value::as_i64).unwrap_or(0))
                .volume(opt_f32(av, "volume", 1.0))
                .fade_in(opt_f32(av, "fade_in", 0.0))
                .fade_out(opt_f32(av, "fade_out", 0.0))
                .trim_start(opt_f32(av, "trim_start", 0.0))
                .playback_rate(opt_f32(av, "playback_rate", 1.0))
                .pitch(opt_f32(av, "pitch", 0.0));
            if let Some(d) = av.get("duration").and_then(Value::as_i64) {
                track = track.duration(d);
            }
            if av.get("looped").and_then(Value::as_bool).unwrap_or(false) {
                track = track.looped();
            }
            comp = comp.audio(track);
        }
    }

    Ok(comp)
}

/// Load a declarative JSON video spec from disk.
pub fn load_spec(path: impl AsRef<Path>) -> Result<Composition, String> {
    let p = path.as_ref();
    let text = std::fs::read_to_string(p).map_err(|e| format!("failed to read spec {}: {e}", p.display()))?;
    let base_dir = p.parent().unwrap_or_else(|| Path::new("."));
    parse_spec(&text, base_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_declarative_spec_and_renders_frame() {
        let json = r##"{
            "id": "AgentShort",
            "width": 360,
            "height": 640,
            "fps": 30,
            "vignette": [0.05, 0.6],
            "scenes": [
                { "name": "Hook", "duration": 30, "background": "#0f172a", "motion": "punchIn", "danger_flash": true, "title": "HELLO", "transition": "fade", "transition_frames": 6 },
                { "name": "Body", "duration": 30, "background": "#1e293b", "motion": "zoomIn", "subtitle": "World" }
            ]
        }"##;
        let comp = parse_spec(json, Path::new(".")).unwrap();
        assert_eq!(comp.id, "AgentShort");
        assert_eq!((comp.width, comp.height, comp.duration), (360, 640, 54));
        let pm = comp.render_frame(10, &std::collections::HashMap::new());
        assert_eq!((pm.width(), pm.height()), (360, 640));
    }
}
