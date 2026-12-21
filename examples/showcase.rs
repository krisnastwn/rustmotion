//! Run:
//!   cargo run --release --example showcase -- list
//!   cargo run --release --example showcase -- render Intro out/intro.mp4
//!   cargo run --release --example showcase -- still Intro --frame 45
//!   cargo run --release --example showcase -- render Counter --prop title="Visitors" --prop target=9876 --prop seconds=6 --prop theme=ocean
//!   cargo run --release --example showcase -- render Shapes out/shapes.mp4
//!   cargo run --release --example showcase -- render Caption out/caption.mp4 --prop style=subtitle
//!   cargo run --release --example showcase -- render Features out/features.mp4
//!   cargo run --release --example showcase -- render Package out/package.mp4
//!   cargo run --release --example showcase -- render Overlay out/overlay.mov     # transparent ProRes 4444
//!   cargo run --release --example showcase -- render Media out/media.mp4      # JPEG/WebP/GIF/SVG/Lottie + video soundtrack
//!   cargo run --release --example showcase -- render Typography out/typography.mp4
//!   cargo run --release --example showcase -- render ThreeD out/3d.mp4
//!   cargo run --release --example showcase -- render MotionBlur out/motion-blur.mp4
//!   cargo run --release --example showcase -- render Intro out/intro-4k.mp4 --scale 3 --crf 20 --hw
//!   cargo run --release --example showcase -- studio

use rustmotion::prelude::*;

const W: f32 = 1280.0;
const H: f32 = 720.0;

fn bg(ctx: &Ctx) -> Node {
    let t = ctx.time();
    // A gradient that slowly drifts.
    let shift = (t * 0.6).sin() * 200.0;
    let a = Color::hex("#0f172a");
    let b = Color::hex("#312e81");
    fill_frame(ctx, Paint::linear((shift, 0.0), (W - shift, H), &[(0.0, a), (1.0, b)]))
}

/// Fade in/out at the start & end of a sequence.
fn fade(ctx: &Ctx, frames: f32) -> f32 {
    let d = ctx.duration as f32;
    interpolate_clamped(ctx.f(), &[0.0, frames, d - frames, d], &[0.0, 1.0, 1.0, 0.0])
}

fn scene_logo(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let (cx, cy) = ctx.center();
    let s = spring(ctx.f(), ctx.fps, SpringConfig::default());
    let spin = interpolate_with(ctx.f(), &[0.0, 40.0], &[-180.0, 0.0], InterpolateOptions::clamp().easing(Easing::EaseOut));

    // A ring of orbiting dots.
    let dots: Vec<Node> = (0..12)
        .map(|i| {
            let ang = i as f32 / 12.0 * std::f32::consts::TAU + ctx.time() * 1.2;
            let r = 140.0 * spring((ctx.f() - i as f32 * 2.0).max(0.0), ctx.fps, SpringConfig { damping: 20.0, ..Default::default() });
            let hue = Color::hex("#38bdf8").mix(Color::hex("#f472b6"), i as f32 / 11.0);
            circle(cx + ang.cos() * r, cy - 40.0 + ang.sin() * r, 9.0).fill(hue)
        })
        .collect();

    // Logo: a "play" triangle.
    let logo = group([
        circle(cx, cy - 40.0, 90.0).fill(Paint::linear((cx - 90.0, cy - 130.0), (cx + 90.0, cy + 50.0), &[
            (0.0, Color::hex("#f97316")),
            (1.0, Color::hex("#ef4444")),
        ])),
        polygon(&[(cx - 25.0, cy - 85.0), (cx - 25.0, cy + 5.0), (cx + 45.0, cy - 40.0)]).fill(Color::WHITE),
    ])
    .rotate_at(spin, cx, cy - 40.0)
    .scale_at(s, cx, cy - 40.0);

    let title_in = interpolate_clamped(ctx.f(), &[20.0, 40.0], &[0.0, 1.0]);
    let title = text("rustmotion", bold)
        .size(84.0)
        .align(Align::Center)
        .at(cx, cy + 90.0)
        .letter_spacing(interpolate_clamped(ctx.f(), &[20.0, 50.0], &[20.0, 0.0]))
        .translate(0.0, (1.0 - title_in) * 30.0)
        .opacity(title_in);
    let sub = text("Video written in Rust", regular)
        .size(30.0)
        .align(Align::Center)
        .at(cx, cy + 190.0)
        .fill(Color::hex("#cbd5e1"))
        .opacity(interpolate_clamped(ctx.f(), &[35.0, 55.0], &[0.0, 1.0]));

    group([group(dots), logo, title, sub]).opacity(fade(ctx, 10.0))
}

fn scene_chart(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let data = [("Mon", 42.0), ("Tue", 68.0), ("Wed", 55.0), ("Thu", 90.0), ("Fri", 76.0), ("Sat", 30.0)];
    let colors = ["#38bdf8", "#818cf8", "#c084fc", "#f472b6", "#fb923c", "#facc15"];
    let base_y = 560.0;
    let bar_w = 110.0;
    let gap = 40.0;
    let total_w = data.len() as f32 * bar_w + (data.len() - 1) as f32 * gap;
    let x0 = (W - total_w) / 2.0;

    let mut nodes = vec![
        text("Weekly Stats", bold).size(56.0).at(x0, 70.0),
        line(x0 - 20.0, base_y, x0 + total_w + 20.0, base_y).stroke(Color::hex("#475569"), 3.0),
    ];
    for (i, (label, v)) in data.iter().enumerate() {
        let delay = 8.0 + i as f32 * 5.0;
        let p = spring((ctx.f() - delay).max(0.0), ctx.fps, SpringConfig { damping: 14.0, ..Default::default() });
        let h = v * 3.6 * p;
        let x = x0 + i as f32 * (bar_w + gap);
        nodes.push(rect(x, base_y - h, bar_w, h).radius(14.0).fill(Color::hex(colors[i])));
        nodes.push(
            text(format!("{}", (v * p.min(1.0)).round() as i32), bold)
                .size(32.0)
                .align(Align::Center)
                .at(x + bar_w / 2.0, base_y - h - 46.0)
                .opacity(p.min(1.0)),
        );
        nodes.push(text(*label, regular).size(26.0).align(Align::Center).at(x + bar_w / 2.0, base_y + 16.0).fill(Color::hex("#94a3b8")));
    }
    group(nodes).opacity(fade(ctx, 10.0))
}

fn scene_outro(ctx: &Ctx, bold: &Font, mono: &Font) -> Node {
    let (cx, cy) = ctx.center();
    let code = "Composition::new(\"Intro\", 1280, 720, 30.0, 270, |ctx| {\n    let s = spring(ctx.f(), ctx.fps, SpringConfig::default());\n    text(\"Hello!\", &font).scale_at(s, 640.0, 360.0)\n})";
    let chars = interpolate_clamped(ctx.f(), &[5.0, 60.0], &[0.0, code.chars().count() as f32]) as usize;
    let cursor_on = (ctx.frame / 8) % 2 == 0;

    let progress = interpolate_with(ctx.f(), &[0.0, ctx.duration as f32 - 10.0], &[0.0, 1.0], InterpolateOptions::clamp().easing(Easing::EaseInOut));
    let ring = group([
        arc(cx, cy + 190.0, 40.0, 0.0, 360.0).stroke(Color::hex("#1e293b"), 10.0),
        arc(cx, cy + 190.0, 40.0, -90.0, 360.0 * progress).stroke(Color::hex("#22d3ee"), 10.0),
        text(format!("{}%", (progress * 100.0).round()), bold).size(22.0).align(Align::Center).at(cx, cy + 176.0),
    ]);

    let shown: String = code.chars().take(chars).collect();
    let cursor = if cursor_on { "▍" } else { "" };
    group([
        rect(140.0, 120.0, W - 280.0, 300.0).radius(20.0).fill(Color::hex("#020617").with_alpha(0.8)).stroke(Color::hex("#334155"), 2.0),
        circle(175.0, 150.0, 8.0).fill(Color::hex("#ef4444")),
        circle(200.0, 150.0, 8.0).fill(Color::hex("#eab308")),
        circle(225.0, 150.0, 8.0).fill(Color::hex("#22c55e")),
        text(format!("{shown}{cursor}"), mono).size(24.0).line_height(1.6).at(175.0, 190.0).fill(Color::hex("#a5f3fc")),
        ring,
    ])
    .opacity(fade(ctx, 10.0))
}

fn counter(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let (cx, cy) = ctx.center();
    // Typed props: already validated before rendering (number, colour, choice, bool).
    let target = ctx.prop_f32("target");
    let accent = ctx.prop_color("color");
    let (inner, outer) = match ctx.prop_or("theme", "forest") {
        "ocean" => ("#0c4a6e", "#020617"),
        "sunset" => ("#7c2d12", "#1c0a03"),
        _ => ("#14532d", "#020617"),
    };
    // The composition duration is computed from the "seconds" prop (see calculate_metadata in main).
    let end = (ctx.duration - 45).max(15) as f32;
    let v = interpolate_with(ctx.f(), &[0.0, end], &[0.0, target], InterpolateOptions::clamp().easing(Easing::EaseOut));
    // When counting finishes, the number "bounces" from 1.25x back to 1x.
    let pop = spring(ctx.f() - end, ctx.fps, SpringConfig::bouncy());
    let scale = if ctx.f() < end { 1.0 } else { interpolate(pop, &[0.0, 1.0], &[1.25, 1.0]) };
    let mut layers = vec![
        fill_frame(ctx, Paint::radial((cx, cy), 700.0, &[(0.0, Color::hex(inner)), (1.0, Color::hex(outer))])),
        text(ctx.prop_or("title", "Total"), regular).size(44.0).align(Align::Center).at(cx, cy - 140.0).fill(accent),
        text(format!("{}", v.round() as i64), bold).size(180.0).align(Align::Center).at(cx, cy - 80.0).scale_at(scale, cx, cy + 10.0),
    ];
    if ctx.prop_bool("emoji") && ctx.f() >= end {
        let s = spring(ctx.f() - end - 4.0, ctx.fps, SpringConfig::bouncy());
        layers.push(text("🎉 🚀 🎉", bold).size(96.0).align(Align::Center).at(cx, cy + 150.0).scale_at(s, cx, cy + 200.0));
    }
    group(layers)
}

// ---------------------------------------------------------------------------
// "Shapes" composition: shapes, SVG path, evolve, morph, following a path
// ---------------------------------------------------------------------------

const SIGNATURE: &str = "M60 120 C 90 20 130 20 120 90 S 160 160 190 80 Q 210 30 230 90 T 280 90 \
    C 300 140 330 40 350 90 A 30 30 0 1 0 410 90 L 440 60";

fn scene_shapes(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let f = ctx.f();
    let (cx, _) = ctx.center();
    let ease = |a: f32, b: f32| interpolate_with(f, &[a, b], &[0.0, 1.0], InterpolateOptions::clamp().easing(Easing::EaseInOut));
    let pop = |delay: f32| spring(f - delay, ctx.fps, SpringConfig { damping: 12.0, ..Default::default() });

    // 1) A gallery of ready-made shapes, appearing one by one with a spring.
    let accent = [Color::hex("#f97316"), Color::hex("#38bdf8"), Color::hex("#a78bfa"), Color::hex("#f472b6"), Color::hex("#4ade80"), Color::hex("#facc15")];
    let y = 250.0;
    let xs = [130.0, 310.0, 490.0, 670.0, 850.0, 1040.0];
    let shapes = [
        star(xs[0], y, 5, 70.0, 30.0).radius(6.0),
        regular_polygon(xs[1], y, 66.0, 6).radius(12.0),
        triangle(xs[2], y + 8.0, 130.0, Pointing::Up).radius(14.0),
        heart(xs[3], y, 130.0),
        ellipse(xs[4], y, 80.0, 50.0),
        pie(xs[5], y, 66.0, ease(10.0, 110.0)),
    ];
    let names = ["star", "regular_polygon", "triangle", "heart", "ellipse", "pie"];
    let gallery: Vec<Node> = shapes
        .into_iter()
        .enumerate()
        .map(|(i, sh)| {
            let s = pop(i as f32 * 5.0);
            let rot = noise2d("rot", i as f32, f * 0.01) * 20.0;
            group([
                sh.fill(accent[i]).rotate_at(rot, xs[i], y).scale_at(s, xs[i], y),
                text(names[i], regular).size(18.0).align(Align::Center).at(xs[i], y + 95.0).fill(Color::hex("#94a3b8")).opacity(s.min(1.0)),
            ])
        })
        .collect();

    // 2) A signature from an SVG path that gets "drawn" (evolve) + a pen that follows the path.
    let sig = parse_svg(SIGNATURE).expect("path SVG");
    let sig = sig.transform(tiny_skia::Transform::from_row(1.35, 0.0, 0.0, 1.35, 20.0, 360.0)).unwrap();
    let t = ease(20.0, 110.0);
    let m = PathMeasure::new(&sig);
    let pen = m.point_at_progress(t);
    let signature = group([
        path(sig.clone()).no_fill().stroke(Color::hex("#ffffff").with_alpha(0.12), 3.0),
        path(sig).no_fill().stroke(Color::hex("#fdba74"), 5.0).evolve(t),
        // A small arrow rotated to match the tangent direction.
        triangle(pen.x, pen.y, 22.0, Pointing::Right).fill(Color::WHITE).rotate_at(pen.angle, pen.x, pen.y).opacity(if t > 0.0 && t < 1.0 { 1.0 } else { 0.0 }),
    ]);

    // 3) Morph: star → circle → heart → star.
    let (mx, my) = (1000.0, 540.0);
    let shape_path = |n: Node| match n {
        Node::Shape { shape: rustmotion::node::Shape::Path(p), .. } => p,
        Node::Shape { shape: rustmotion::node::Shape::Polygon(pts), .. } => {
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(pts[0].0, pts[0].1);
            pts[1..].iter().for_each(|p| pb.line_to(p.0, p.1));
            pb.close();
            pb.finish().unwrap()
        }
        _ => unreachable!(),
    };
    let forms = [
        shape_path(star(mx, my, 5, 110.0, 45.0)),
        tiny_skia::PathBuilder::from_circle(mx, my, 90.0).unwrap(),
        shape_path(heart(mx, my, 200.0)),
    ];
    let cycle = 50.0;
    let k = (f / cycle).floor() as usize;
    let local = interpolate_with(f % cycle, &[20.0, 45.0], &[0.0, 1.0], InterpolateOptions::clamp().easing(Easing::EaseInOut));
    let (a, b) = (&forms[k % 3], &forms[(k + 1) % 3]);
    let morph_color = interpolate_colors(local, &[0.0, 1.0], &[accent[k % 3], accent[(k + 1) % 3]]);
    let morph = interpolate_path(a, b, local).map(path).unwrap_or_default().fill(morph_color).shadow(Color::rgba(0, 0, 0, 160), 20.0, 0.0, 12.0);

    group([
        scene_bg(ctx, "#0b1020", "#1e1b4b"),
        text("Paths & Shapes", bold).size(54.0).align(Align::Center).at(cx, 50.0),
        group(gallery),
        text("evolve_path · point_at_length", regular).size(20.0).at(110.0, 640.0).fill(Color::hex("#94a3b8")),
        signature,
        text("interpolate_path (morph)", regular).size(20.0).align(Align::Center).at(mx, 670.0).fill(Color::hex("#94a3b8")),
        morph,
    ])
}

// ---------------------------------------------------------------------------
// "Caption" composition: SRT subtitles → TikTok-style word by word
// ---------------------------------------------------------------------------

const SRT: &str = "1
00:00:00,300 --> 00:00:02,200
Make videos with Rust code 🦀

2
00:00:02,400 --> 00:00:04,600
Subtitles from an SRT file, word by word

3
00:00:04,800 --> 00:00:07,000
complete with colour emoji 🎬✨

4
00:00:07,200 --> 00:00:09,000
Render straight to MP4 🚀
";

fn scene_captions(ctx: &Ctx, clip: &Video, pages: &[CaptionPage], caps: &[Caption], bold: &Font) -> Node {
    let (w, h) = (ctx.width as f32, ctx.height as f32);
    let ms = ctx.time() as f64 * 1000.0;
    let highlight = ctx.prop_color("color");
    let backdrop = group([
        video(clip, -200.0, 0.0, h * 16.0 / 9.0, h).looped().blur(6.0),
        fill_frame(ctx, Paint::linear((0.0, 0.0), (0.0, h), &[(0.0, Color::rgba(2, 6, 23, 60)), (1.0, Color::rgba(2, 6, 23, 230))])),
    ]);
    let cap = match ctx.prop_or("style", "tiktok") {
        "subtitle" => {
            let style = CaptionStyle { size: 46.0, max_width: w - 120.0, background: Some(Color::rgba(0, 0, 0, 170)), shadow: None, ..Default::default() };
            rustmotion::captions::subtitle_at(caps, ms, bold, &style, w / 2.0, h - 200.0)
        }
        _ => {
            let style = CaptionStyle {
                size: 76.0,
                highlight,
                highlight_bg: Some(Color::hex("#0f172a").with_alpha(0.9)),
                outline: Some((Color::BLACK, 10.0)),
                max_width: w - 140.0,
                upcoming_opacity: 0.55,
                uppercase: ctx.prop_bool("uppercase"),
                ..Default::default()
            };
            rustmotion::captions::captions_at(pages, ms, bold, &style, w / 2.0, h * 0.68)
        }
    };
    group([backdrop, cap])
}

/// Create demo assets (test video + music + sound effect) with ffmpeg if missing.
fn make_assets() -> (String, String, String) {
    let dir = "out/assets";
    std::fs::create_dir_all(dir).expect("create assets folder");
    let clip = format!("{dir}/clip.mp4");
    let music = format!("{dir}/music.wav");
    let pop = format!("{dir}/pop.wav");
    let run = |args: &[&str], out: &str| {
        if std::path::Path::new(out).exists() {
            return;
        }
        let ok = std::process::Command::new("ffmpeg").args(["-y", "-v", "error"]).args(args).arg(out).status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "ffmpeg failed to create {out}");
    };
    run(&["-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30:duration=8", "-c:v", "libx264", "-pix_fmt", "yuv420p"], &clip);
    run(
        &["-f", "lavfi", "-i",
          "aevalsrc='(0.16*sin(2*PI*261.63*t)+0.12*sin(2*PI*329.63*t)+0.10*sin(2*PI*392*t)+0.06*sin(2*PI*523.25*t))*(0.65+0.35*sin(2*PI*2*t))':s=44100:d=12"],
        &music,
    );
    run(&["-f", "lavfi", "-i", "sine=f=880:d=0.25", "-af", "afade=t=out:st=0.02:d=0.23,volume=0.8"], &pop);
    (clip, music, pop)
}

/// Music with a beat (kick, hi-hat, chords) so the audio visualisation looks alive.
fn make_beat() -> String {
    let beat = "out/assets/beat.wav".to_string();
    if !std::path::Path::new(&beat).exists() {
        let expr = "aevalsrc='0.7*sin(2*PI*55*t)*exp(-mod(t,0.5)*9)\
+0.12*(random(0)*2-1)*exp(-mod(t+0.25,0.5)*35)\
+(0.07*sin(2*PI*130.81*t)+0.06*sin(2*PI*261.63*t)+0.05*sin(2*PI*329.63*t)+0.05*sin(2*PI*392*t)+0.03*sin(2*PI*1046.5*t))\
*(0.55+0.45*sin(2*PI*0.25*t))':s=44100:d=12";
        let ok = std::process::Command::new("ffmpeg")
            .args(["-y", "-v", "error", "-f", "lavfi", "-i", expr, &beat])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(ok, "ffmpeg failed to create {beat}");
    }
    beat
}

/// Images, GIF, SVG, Lottie and a clip with sound, made with ffmpeg if missing.
fn make_media_assets() -> (String, String, String, String) {
    let dir = "out/assets";
    std::fs::create_dir_all(dir).expect("create assets folder");
    let run = |args: &[&str], out: &str| {
        if std::path::Path::new(out).exists() {
            return;
        }
        let ok = std::process::Command::new("ffmpeg").args(["-y", "-v", "error"]).args(args).arg(out).status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "ffmpeg failed to create {out}");
    };
    let (jpg, webp, gif, talk) = (format!("{dir}/photo.jpg"), format!("{dir}/photo.webp"), format!("{dir}/spin.gif"), format!("{dir}/talk.mp4"));
    run(&["-f", "lavfi", "-i", "mandelbrot=size=640x400:end_pts=2", "-frames:v", "1", "-ss", "1"], &jpg);
    run(&["-f", "lavfi", "-i", "testsrc2=size=640x400", "-frames:v", "1"], &webp);
    run(&["-f", "lavfi", "-i", "testsrc=size=240x240:rate=10:duration=2"], &gif);
    // A clip with its own soundtrack: rendered with the video layer automatically.
    run(
        &["-f", "lavfi", "-i", "smptebars=size=640x360:rate=30:duration=6", "-f", "lavfi", "-i", "sine=f=440:d=6,volume=0.25",
          "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac", "-shortest"],
        &talk,
    );
    (jpg, webp, gif, talk)
}

fn card(x: f32, y: f32, w: f32, h: f32, title: &str, font: &Font, inner: Node) -> Node {
    group([
        rect(x, y, w, h).radius(18.0).fill(Color::hex("#111827").with_alpha(0.85)).stroke(Color::hex("#334155"), 2.0),
        inner.clip_rect(x + 12.0, y + 12.0, w - 24.0, h - 64.0, 10.0),
        text(title, font).size(24.0).at(x + w / 2.0, y + h - 44.0).align(Align::Center).fill(Color::hex("#cbd5e1")),
    ])
}

fn scene_media(ctx: &Ctx, m: &MediaKit, bold: &Font) -> Node {
    let enter = |i: f32| spring(ctx.f() - i * 5.0, ctx.fps, SpringConfig::default());
    let (cw, ch) = (380.0, 300.0);
    let slot = |i: usize| (40.0 + (i % 3) as f32 * (cw + 20.0), 20.0 + (i / 3) as f32 * (ch + 20.0));
    let mut v = vec![fill_frame(ctx, Paint::linear((0.0, 0.0), (W, H), &[(0.0, Color::hex("#020617")), (1.0, Color::hex("#1e293b"))]))];
    let items: Vec<(&str, Node)> = vec![
        ("JPEG", image(&m.jpg, 0.0, 0.0, cw - 24.0, ch - 64.0)),
        ("WebP", image(&m.webp, 0.0, 0.0, cw - 24.0, ch - 64.0)),
        ("Animated GIF", gif(&m.gif, ctx, (cw - 24.0 - 236.0) / 2.0, 0.0, 236.0, 236.0)),
        ("SVG (vector)", svg(&m.svg, (cw - 24.0 - 236.0) / 2.0, 0.0, 236.0, 236.0).rotate_at(ctx.f() * 1.5, cw / 2.0 - 12.0, 118.0)),
        ("Lottie", lottie(&m.lottie, ctx, (cw - 24.0 - 236.0) / 2.0, 0.0, 236.0, 236.0)),
        ("Video + its sound", video(&m.talk, 0.0, 0.0, cw - 24.0, ch - 64.0)),
    ];
    for (i, (title, n)) in items.into_iter().enumerate() {
        let (x, y) = slot(i);
        let s = enter(i as f32);
        v.push(card(x, y, cw, ch, title, bold, n.translate(x + 12.0, y + 12.0)).scale_at(s, x + cw / 2.0, y + ch / 2.0));
    }
    group(v)
}

#[derive(Clone)]
struct MediaKit {
    jpg: std::sync::Arc<rustmotion::tiny_skia::Pixmap>,
    webp: std::sync::Arc<rustmotion::tiny_skia::Pixmap>,
    gif: Gif,
    svg: Svg,
    lottie: Lottie,
    talk: Video,
}

fn scene_typography(ctx: &Ctx, var: &Font, display: &Font, regular: &Font) -> Node {
    let t = ctx.f();
    let mut v = vec![fill_frame(ctx, Color::hex("#0b1020"))];
    // Variable font: the weight is animated smoothly.
    let w = interpolate_with(t, &[0.0, 60.0, 120.0], &[100.0, 900.0, 100.0], InterpolateOptions { easing: Easing::EaseInOut, ..InterpolateOptions::clamp() });
    v.push(text("Variable", &var.weight(w)).size(150.0).align(Align::Center).at(W / 2.0, 40.0));
    v.push(text(format!("wght {w:.0}"), regular).size(26.0).align(Align::Center).at(W / 2.0, 230.0).fill(Color::hex("#94a3b8")));
    // Outline (stroke behind the fill).
    let pop = spring(t - 20.0, ctx.fps, SpringConfig::default());
    v.push(
        text("OUTLINE", display)
            .size(110.0)
            .align(Align::Center)
            .at(W / 2.0, 290.0)
            .fill(Color::hex("#facc15"))
            .stroke(Color::BLACK, 16.0)
            .scale_at(pop, W / 2.0, 350.0),
    );
    // Rich text: one paragraph with several styles, wrapped.
    let rt = rich_text(
        [
            span("Mixed styles in one paragraph: "),
            span("bold ").font(display).fill(Color::hex("#f97316")),
            span("big ").size(64.0).fill(Color::hex("#38bdf8")),
            span("outlined ").fill(Color::WHITE).stroke(Color::hex("#be123c"), 6.0).font(display),
            span("and wrapped to the width of the box, with emoji 🎬✨"),
        ],
        regular,
    )
    .size(40.0)
    .fill(Color::hex("#e2e8f0"))
    .align(Align::Center)
    .at(W / 2.0, 470.0)
    .wrap(1000.0);
    v.push(rt.opacity(interpolate_clamped(t, &[40.0, 55.0], &[0.0, 1.0])));
    group(v)
}

fn scene_3d(ctx: &Ctx, gem: &Mesh, bold: &Font) -> Node {
    let t = ctx.f();
    let orbit = t * 0.8;
    let cam = vec3(orbit.to_radians().sin() * 7.0, 2.5, orbit.to_radians().cos() * 7.0);
    let scene = Scene3d::new()
        .camera(cam, vec3(0.0, 0.3, 0.0), 45.0)
        .light(vec3(-0.4, 1.0, 0.6), 0.25)
        .add(Object3d::new(Mesh::plane(9.0), Color::hex("#1e293b")).at(0.0, -1.0, 0.0).double_sided())
        .add(Object3d::new(Mesh::cube(1.2), Color::hex("#f97316")).at(-2.2, -0.35, 0.0).rotate(0.0, t * 2.0, 0.0))
        .add(Object3d::new(Mesh::sphere(0.8, 32, 16), Color::hex("#38bdf8")).at(0.0, -0.2 + (t / 10.0).sin().abs() * 0.8, 0.0))
        .add(Object3d::new(Mesh::torus(0.7, 0.25, 36, 14), Color::hex("#a78bfa")).at(2.2, 0.0, 0.0).rotate(t * 3.0, 0.0, 30.0))
        .add(Object3d::new(gem.clone(), Color::hex("#22c55e")).at(0.0, 1.8, -1.5).rotate(0.0, t * 1.5, 0.0).scaled(1.4).double_sided());
    group([
        fill_frame(ctx, Paint::linear((0.0, 0.0), (0.0, H), &[(0.0, Color::hex("#0f172a")), (1.0, Color::hex("#020617"))])),
        scene.render(0.0, 0.0, W, H),
        text("Real 3D: meshes, OBJ, camera, lighting", bold).size(34.0).at(40.0, 30.0).fill(Color::WHITE),
    ])
}

fn scene_motion_blur(ctx: &Ctx, bold: &Font) -> Node {
    // Same animation twice: without and with motion blur. Animate with ctx.f() (sub-frame aware).
    let ball = |c: &Ctx, y: f32, col: &str| {
        let x = interpolate_with(c.f() % 45.0, &[0.0, 45.0], &[120.0, W - 120.0], InterpolateOptions { easing: Easing::EaseInOut, ..InterpolateOptions::clamp() });
        let r = (c.f() * 12.0) % 360.0;
        group([circle(x, y, 46.0).fill(Color::hex(col)), rect(x - 8.0, y - 60.0, 16.0, 120.0).radius(8.0).fill(Color::WHITE).rotate_at(r, x, y)])
    };
    group([
        fill_frame(ctx, Color::hex("#111827")),
        text("No motion blur", bold).size(30.0).at(60.0, 120.0).fill(Color::hex("#94a3b8")),
        ball(ctx, 240.0, "#f97316"),
        text("motion_blur(12 samples, 180°)", bold).size(30.0).at(60.0, 420.0).fill(Color::hex("#94a3b8")),
        motion_blur(12, 180.0, move |c| ball(c, 540.0, "#38bdf8")),
    ])
}

// ---------------------------------------------------------------------------
// "Package" composition: transitions, text wrap/fit, random+noise, mask, filters, audio viz
// ---------------------------------------------------------------------------

fn scene_bg(ctx: &Ctx, a: &str, b: &str) -> Node {
    fill_frame(ctx, Paint::linear((0.0, 0.0), (W, H), &[(0.0, Color::hex(a)), (1.0, Color::hex(b))]))
}

fn label(t: &str, font: &Font) -> Node {
    text(t.to_uppercase(), font).size(18.0).letter_spacing(3.0).at(80.0, 60.0).fill(Color::hex("#fdba74"))
}

fn p_text(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let f = ctx.f();
    let body = "Text now wraps automatically to the width of the box, including very long words such as \
Supercalifragilisticexpialidocious. The title above uses fit() so it always fills the box width, whatever it says.";
    let box_w = interpolate_with(f, &[0.0, 60.0], &[620.0, 900.0], InterpolateOptions::clamp().easing(Easing::EaseInOut));
    let x = (W - box_w) / 2.0;
    let title = "Text That Fits & Wraps";
    let size = bold.fit_size(title, box_w - 60.0);
    let (_, body_h) = regular.measure_text(body, 30.0, 1.45, 0.0, Some(box_w - 60.0));
    let card_h = size * 1.1 + body_h + 100.0;
    let t = ctx.time();
    let card = group([
        rect(x, 130.0, box_w, card_h).radius(24.0).fill(Color::hex("#ffffff").with_alpha(0.07)).stroke(Color::hex("#ffffff").with_alpha(0.15), 1.5),
        text(title, bold).size(size).align(Align::Center).at(W / 2.0, 140.0 + size * 0.05),
        text(body, regular).size(30.0).line_height(1.45).wrap(box_w - 60.0).at(x + 30.0, 170.0 + size * 1.1).fill(Color::hex("#cbd5e1")),
        // Guide lines for the box width (showing that wrapping follows the width).
        line(x, 130.0 + card_h + 16.0, x + box_w, 130.0 + card_h + 16.0).stroke(Color::hex("#f97316"), 3.0),
    ])
    // A gentle 3D tilt (real perspective).
    .rotate_3d(6.0 * (t * 1.3).sin(), 10.0 * (t * 0.9).cos(), W / 2.0, 130.0 + card_h / 2.0);
    group([scene_bg(ctx, "#1e1b4b", "#0f172a"), label("Wrap · fitText · measureText · 3D", regular), card])
}

fn p_noise(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let t = ctx.time();
    let mut nodes = vec![scene_bg(ctx, "#042f2e", "#0c0a09"), label("random(seed) · noise2d / noise3d", regular)];
    // Flow field: lines that wind along 3D noise (z = time).
    for row in 0..14 {
        let y0 = 150.0 + row as f32 * 34.0;
        let pts: Vec<(f32, f32)> = (0..=64).map(|i| {
            let x = i as f32 * W / 64.0;
            (x, y0 + 40.0 * noise3d("flow", x * 0.004, row as f32 * 0.25, t * 0.4))
        }).collect();
        let mut pb = tiny_skia::PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        for p in &pts[1..] { pb.line_to(p.0, p.1); }
        if let Some(p) = pb.finish() {
            let c = Color::hex("#2dd4bf").mix(Color::hex("#a78bfa"), row as f32 / 13.0).with_alpha(0.55);
            nodes.push(path(p).no_fill().stroke(c, 2.0));
        }
    }
    // Particles: position/size/colour from random(seed) — identical on every render.
    for i in 0..90 {
        let x = random(("px", i)) * W;
        let y = random(("py", i)) * H;
        let r = random_range(("pr", i), 2.0, 7.0);
        let dx = 30.0 * noise2d(("nx", i), t * 0.5, 0.0);
        let dy = 30.0 * noise2d(("ny", i), 0.0, t * 0.5);
        let tw = 0.4 + 0.6 * (0.5 + 0.5 * noise2d(("tw", i), t * 2.0, 1.0));
        nodes.push(circle(x + dx, y + dy, r).fill(Color::hex("#fef3c7").with_alpha(tw)));
    }
    nodes.push(text("Deterministic & smooth", bold).size(64.0).align(Align::Center).at(W / 2.0, 300.0).shadow(Color::rgba(0, 0, 0, 180), 12.0, 0.0, 6.0));
    group(nodes)
}

fn p_media(ctx: &Ctx, clip: &Video, bold: &Font, regular: &Font) -> Node {
    let f = ctx.f();
    let (tw, th) = (340.0, 191.25);
    type Filter = fn(Node, f32) -> Node;
    let filters: [(&str, Filter); 3] = [
        ("grayscale(1)", |n, _| n.grayscale(1.0)),
        ("sepia + contrast", |n, _| n.sepia(1.0).contrast(1.3)),
        ("hue-rotate(t)", |n, f| n.hue_rotate(f * 6.0).saturate(1.4)),
    ];
    let mut nodes = vec![scene_bg(ctx, "#18181b", "#27272a"), label("clip / mask · colour filters · blend mode", regular)];
    for (i, (name, apply)) in filters.iter().enumerate() {
        let x = 80.0 + i as f32 * (tw + 40.0);
        let s = spring(f - i as f32 * 6.0, ctx.fps, SpringConfig { damping: 14.0, ..Default::default() });
        let thumb = apply(video(clip, x, 150.0, tw, th).start_from(30), f)
            .clip_rect(x, 150.0, tw, th, 22.0)
            .shadow(Color::rgba(0, 0, 0, 160), 14.0, 0.0, 10.0)
            .translate(0.0, (1.0 - s) * 60.0)
            .opacity(s.min(1.0));
        nodes.push(thumb);
        nodes.push(text(*name, regular).size(22.0).align(Align::Center).at(x + tw / 2.0, 360.0).fill(Color::hex("#a1a1aa")));
    }
    // Video inside a circle + a text mask (video "inside" the letters).
    let r = 110.0 * spring(f - 20.0, ctx.fps, SpringConfig::default());
    nodes.push(group([
        video(clip, 80.0, 420.0, 400.0, 225.0).looped().clip_circle(280.0, 532.0, r.max(0.1)),
        circle(280.0, 532.0, r.max(0.1)).no_fill().stroke(Color::hex("#f97316"), 5.0),
    ]));
    nodes.push(
        video(clip, 520.0, 430.0, 680.0, 220.0).start_from(90)
            .mask(text("MASK", bold).size(200.0).at(540.0, 430.0)),
    );
    // Blend mode: a "screen" circle moving over everything.
    for (i, c) in ["#ef4444", "#22c55e", "#3b82f6"].iter().enumerate() {
        let a = f * 0.05 + i as f32 * 2.094;
        nodes.push(circle(1150.0 + 40.0 * a.cos(), 120.0 + 30.0 * (a * 1.3).sin(), 55.0).fill(Color::hex(c)).blend(BlendMode::Screen));
    }
    group(nodes)
}

fn p_audio(ctx: &Ctx, music: &AudioData, bold: &Font, regular: &Font) -> Node {
    let g = ctx.global_frame;
    let n = 64;
    let spec = music.spectrum(g, ctx.fps, SpectrumOptions::bars(n));
    let level = music.volume(g, ctx.fps);
    let wave = music.waveform(g, ctx.fps, 160, 0.08);
    let mut nodes = vec![scene_bg(ctx, "#0b1020", "#1e1b4b"), label("visualizeAudio · waveform · volume", regular)];
    // A circle that pulses with the level (RMS).
    let (cx, cy) = (W / 2.0, 300.0);
    let pulse = 70.0 + 120.0 * level;
    nodes.push(circle(cx, cy, pulse).fill(Paint::radial((cx, cy), pulse, &[(0.0, Color::hex("#f97316")), (1.0, Color::hex("#f97316").with_alpha(0.0))])));
    nodes.push(text("♪", bold).size(90.0).align(Align::Center).at(cx, cy - 58.0).scale_at(1.0 + level * 0.5, cx, cy));
    // Circular spectrum bars.
    for (i, v) in spec.iter().enumerate() {
        let a = (i as f32 / n as f32) * std::f32::consts::TAU - std::f32::consts::FRAC_PI_2;
        let (r0, r1) = (150.0, 150.0 + 8.0 + 110.0 * v);
        let c = interpolate_colors(i as f32, &[0.0, 32.0, 63.0], &[Color::hex("#38bdf8"), Color::hex("#a78bfa"), Color::hex("#f472b6")]);
        nodes.push(line(cx + r0 * a.cos(), cy + r0 * a.sin(), cx + r1 * a.cos(), cy + r1 * a.sin()).stroke(c, 6.0));
    }
    // Waveform at the bottom.
    let mut pb = tiny_skia::PathBuilder::new();
    for (i, v) in wave.iter().enumerate() {
        let x = 80.0 + i as f32 * (W - 160.0) / (wave.len() - 1) as f32;
        let y = 620.0 - v * 60.0;
        if i == 0 { pb.move_to(x, y) } else { pb.line_to(x, y) }
    }
    if let Some(p) = pb.finish() {
        nodes.push(path(p).no_fill().stroke(Color::hex("#e2e8f0"), 2.0).glow(Color::hex("#38bdf8"), 6.0));
    }
    group(nodes)
}

fn p_end(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let (cx, cy) = ctx.center();
    let s = spring(ctx.f(), ctx.fps, SpringConfig::bouncy());
    group([
        scene_bg(ctx, "#7c2d12", "#0f172a"),
        text("Package done ✓", bold).fit_max(900.0, 110.0).align(Align::Center).at(cx, cy - 80.0).scale_at(s, cx, cy),
        text("transitions · mask · wrap · noise · audio viz · filters · alpha", regular).size(28.0).align(Align::Center).at(cx, cy + 50.0).fill(Color::hex("#fed7aa")).opacity(s.min(1.0)),
    ])
}

/// Transparent overlay (lower third) to stack in a video editor.
fn overlay(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let f = ctx.f();
    let d = ctx.duration as f32;
    let inn = spring(f, ctx.fps, SpringConfig { damping: 16.0, ..Default::default() });
    let out = interpolate_with(f, &[d - 15.0, d], &[0.0, 1.0], InterpolateOptions::clamp().easing(Easing::EaseIn));
    let w = 620.0 * inn;
    group([
        rect(80.0, 520.0, w, 120.0).radius(14.0).fill(Color::hex("#0f172a").with_alpha(0.85)),
        rect(80.0, 520.0, 10.0, 120.0).fill(Color::hex("#f97316")),
        group([
            text(ctx.prop_or("name", "Rustmotion"), bold).size(46.0).at(112.0, 536.0),
            text(ctx.prop_or("tagline", "A video framework in Rust"), regular).size(24.0).at(112.0, 596.0).fill(Color::hex("#cbd5e1")),
        ])
        .clip_rect(80.0, 520.0, w, 120.0, 14.0),
    ])
    .translate(-out * 760.0, 0.0)
}

fn scene_features(ctx: &Ctx, clip: &Video, music: &AudioData, bold: &Font, regular: &Font) -> Node {
    let (cx, _) = ctx.center();
    let f = ctx.f();

    // 1) Video as a backdrop, blurred + darkened.
    let backdrop = group([
        video(clip, -70.0, -70.0, W + 140.0, H + 140.0).looped().blur(14.0),
        fill_frame(ctx, Color::hex("#020617").with_alpha(0.55)),
    ]);

    // 2) A sharp video card with a drop shadow, entering with a spring.
    let s = spring(f - 10.0, ctx.fps, SpringConfig { damping: 14.0, ..Default::default() });
    let (vw, vh) = (480.0, 270.0);
    let (vx, vy) = (110.0, 210.0);
    let card = group([
        rect(vx - 8.0, vy - 8.0, vw + 16.0, vh + 16.0).radius(16.0).fill(Color::hex("#f8fafc")),
        video(clip, vx, vy, vw, vh).start_from(60),
    ])
    .shadow(Color::rgba(0, 0, 0, 200), 18.0, 0.0, 16.0)
    .scale_at(s, vx + vw / 2.0, vy + vh / 2.0)
    .opacity(s.min(1.0));

    // 3) A title that "focuses" from blurred to sharp, with a glow.
    let focus = interpolate_with(f, &[0.0, 30.0], &[24.0, 0.0], InterpolateOptions::clamp().easing(Easing::EaseOut));
    let title = text("Blur · Shadow · Video · Audio", bold)
        .size(54.0)
        .align(Align::Center)
        .at(cx, 70.0)
        .glow(Color::hex("#f97316"), 10.0)
        .blur(focus)
        .opacity(interpolate_clamped(f, &[0.0, 15.0], &[0.0, 1.0]));

    // 4) Text shaping: kerning, ligatures, RTL (Arabic & Hebrew) + automatic font fallback.
    let lines = [
        ("Kerning", "AVATAR · Wave · To"),
        ("Arabic", "مرحبا بالعالم"),
        ("Hebrew", "שלום עולם"),
        ("Mixed", "Rust ❤ مرحبا 123"),
    ];
    let mut rows = Vec::new();
    for (i, (label, sample)) in lines.iter().enumerate() {
        let appear = interpolate_clamped(f, &[40.0 + i as f32 * 12.0, 55.0 + i as f32 * 12.0], &[0.0, 1.0]);
        let y = 215.0 + i as f32 * 72.0;
        rows.push(
            group([
                text(*label, regular).size(18.0).at(700.0, y).fill(Color::hex("#94a3b8")),
                text(*sample, bold).size(40.0).at(700.0, y + 22.0),
            ])
            .translate((1.0 - appear) * 40.0, 0.0)
            .opacity(appear),
        );
    }

    // 5) A real spectrum from the music that is playing.
    let spec = music.spectrum(ctx.global_frame, ctx.fps, SpectrumOptions::bars(24));
    let bars: Vec<Node> = (0..24)
        .map(|i| {
            let h = 6.0 + 60.0 * spec[i];
            rect(110.0 + i as f32 * 20.0, 600.0 - h, 12.0, h).radius(4.0).fill(Color::hex("#38bdf8").mix(Color::hex("#f472b6"), i as f32 / 23.0))
        })
        .collect();

    group([backdrop, card, title, group(rows), group(bars).opacity(interpolate_clamped(f, &[20.0, 40.0], &[0.0, 1.0]))])
}

fn main() {
    let bold = Font::system_sans(true).expect("font bold");
    let regular = Font::system_sans(false).expect("font regular");
    let mono = Font::find(&[
        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono.ttf",
        "/System/Library/Fonts/Menlo.ttc",
        "C:\\Windows\\Fonts\\consola.ttf",
    ])
    .unwrap_or_else(|_| regular.clone());

    let (b1, r1, b2, r2, b3, m3) = (bold.clone(), regular.clone(), bold.clone(), regular.clone(), bold.clone(), mono);
    let series = Series::new()
        .then_named("Logo", 100, move |ctx| scene_logo(ctx, &b1, &r1))
        .then_named("Chart", 90, move |ctx| scene_chart(ctx, &b2, &r2))
        .then_named("Outro", 110, move |ctx| scene_outro(ctx, &b3, &m3));
    let total = series.total();
    let series = series.build();

    let (clip_path, music, pop) = make_assets();
    let clip = Video::open(&clip_path).expect("buka video");
    let music_data = AudioData::load(&music).expect("decode music");
    let beat = make_beat();
    let beat_data = AudioData::load(&beat).expect("decode beat");

    let paket = {
        let (b, r) = (bold.clone(), regular.clone());
        let (b2, r2) = (bold.clone(), regular.clone());
        let (b3, r3, c3) = (bold.clone(), regular.clone(), clip.clone());
        let (b4, r4, m4) = (bold.clone(), regular.clone(), beat_data.clone());
        let (b5, r5) = (bold.clone(), regular.clone());
        TransitionSeries::new()
            .then_named("Text", 80, move |ctx| p_text(ctx, &b, &r))
            .transition(Presentation::cube(rustmotion::transitions::Direction::FromRight), 20)
            .then_named("Noise", 80, move |ctx| p_noise(ctx, &b2, &r2))
            .transition(Presentation::clock_wipe(), 25)
            .then_named("Media", 95, move |ctx| p_media(ctx, &c3, &b3, &r3))
            .transition(Presentation::iris(), 25)
            .then_named("Audio", 95, move |ctx| p_audio(ctx, &m4, &b4, &r4))
            .transition(Presentation::flip(), 20)
            .then_named("End", 40, move |ctx| p_end(ctx, &b5, &r5))
    };
    let paket_total = paket.total();
    let paket = paket.build();

    let (b4, r4) = (bold.clone(), regular.clone());
    let (b5, r5) = (bold.clone(), regular.clone());
    let (b6, r6) = (bold.clone(), regular.clone());
    let (b7, r7) = (bold.clone(), regular.clone());
    let (b8, clip8) = (bold.clone(), Video::open(&clip_path).expect("buka video"));
    let caps = rustmotion::captions::parse_srt(SRT).expect("SRT");
    // Captions per sentence → pages of at most 3 words (for per-word data, e.g. Whisper, use tiktok_pages).
    let pages = rustmotion::captions::caption_pages(&caps, 3);
    let caps_end = caps.last().map(|c| c.end_ms).unwrap_or(0.0);
    let (jpg, webp, gif_path, talk) = make_media_assets();
    let kit = MediaKit {
        jpg: load_image(&jpg).expect("jpeg"),
        webp: load_image(&webp).expect("webp"),
        gif: Gif::load(&gif_path).expect("gif"),
        svg: Svg::load("examples/assets/logo.svg").expect("svg"),
        lottie: Lottie::load("examples/assets/loader.json").expect("lottie"),
        talk: Video::open(&talk).expect("talk.mp4"),
    };
    let b9 = bold.clone();
    // Google Fonts are downloaded once and cached; fall back to the system font offline.
    let var = Font::google_variable("Inter", false).unwrap_or_else(|e| {
        eprintln!("  (Google Fonts unavailable: {e}; using the system font)");
        regular.clone()
    });
    let display = Font::google("Poppins", 800).map(|f| f.fallback(&bold)).unwrap_or_else(|_| bold.clone());
    let r10 = regular.clone();
    let gem = Mesh::load_obj("examples/assets/gem.obj").expect("gem.obj").normalized(1.2);
    let (b11, b12) = (bold.clone(), bold.clone());
    Project::new()
        .add(Composition::new("Media", W as u32, H as u32, 30.0, 180, move |ctx| scene_media(ctx, &kit, &b9)))
        .add(Composition::new("Typography", W as u32, H as u32, 30.0, 120, move |ctx| scene_typography(ctx, &var, &display, &r10)))
        .add(Composition::new("ThreeD", W as u32, H as u32, 30.0, 180, move |ctx| scene_3d(ctx, &gem, &b11)))
        .add(Composition::new("MotionBlur", W as u32, H as u32, 30.0, 90, move |ctx| scene_motion_blur(ctx, &b12)))
        .add(
            Composition::new("Intro", W as u32, H as u32, 30.0, total, move |ctx| group([bg(ctx), series.clone()]))
                .audio(Audio::new(&music).volume(0.6).fade_in(1.0).fade_out(1.5).looped())
                .audio(Audio::new(&pop).from(8))
                .audio(Audio::new(&pop).from(100))
                .audio(Audio::new(&pop).from(190)),
        )
        .add(
            Composition::new("Features", W as u32, H as u32, 30.0, 180, move |ctx| scene_features(ctx, &clip, &music_data, &b5, &r5))
                // Volume curve: the music "ducks" (gets quieter) from 2–4.5 s, then rises again.
                .audio(
                    Audio::new(&music)
                        .volume(0.7)
                        .fade_in(0.5)
                        .fade_out(1.0)
                        .volume_fn(|f| interpolate_clamped(f as f32, &[60.0, 75.0, 120.0, 135.0], &[1.0, 0.15, 0.15, 1.0])),
                )
                .audio(Audio::new(&pop).from(10)),
        )
        .add(
            Composition::new("Package", W as u32, H as u32, 30.0, paket_total, move |_| paket.clone())
                .audio(Audio::new(&beat).volume(0.8).fade_in(0.3).fade_out(1.0)),
        )
        .add(
            Composition::new("Overlay", 1280, 720, 30.0, 120, move |ctx| overlay(ctx, &b6, &r6))
                .background(Color::TRANSPARENT)
                .prop("name", "Rustmotion")
                .prop("tagline", "A video framework in Rust"),
        )
        .add(
            Composition::new("Counter", 1080, 1080, 30.0, 120, move |ctx| counter(ctx, &b4, &r4))
                .prop("title", "Total Users")
                .prop_number("target", 12345.0, Some(0.0), Some(1_000_000.0))
                .prop_number("seconds", 4.0, Some(2.0), Some(10.0))
                .prop_color("color", "#86efac")
                .prop_select("theme", "forest", &["forest", "ocean", "sunset"])
                .prop_bool("emoji", true)
                // The duration follows the "seconds" prop (like calculateMetadata in Remotion).
                .calculate_metadata(|mut m| {
                    m.duration = m.seconds(m.prop_f32("seconds"));
                    m
                }),
        )
        .add(Composition::new("Shapes", W as u32, H as u32, 30.0, 150, move |ctx| scene_shapes(ctx, &b7, &r7)))
        .add(
            Composition::new("Caption", 1080, 1350, 30.0, 300, move |ctx| scene_captions(ctx, &clip8, &pages, &caps, &b8))
                .prop_select("style", "tiktok", &["tiktok", "subtitle"])
                .prop_color("color", "#facc15")
                .prop_bool("uppercase", false)
                // Duration = end of the last caption + 1 second.
                .calculate_metadata(move |mut m| {
                    m.duration = m.seconds(caps_end as f32 / 1000.0 + 1.0);
                    m
                })
                .audio(Audio::new(&beat).volume(0.5).fade_out(1.0)),
        )
        .run();
}
