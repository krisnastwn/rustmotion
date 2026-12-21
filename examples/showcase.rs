//! Jalankan:
//!   cargo run --release --example showcase -- list
//!   cargo run --release --example showcase -- render Intro out/intro.mp4
//!   cargo run --release --example showcase -- still Intro --frame 45
//!   cargo run --release --example showcase -- render Counter --prop title="Pengunjung" --prop target=9876
//!   cargo run --release --example showcase -- render Fitur out/fitur.mp4
//!   cargo run --release --example showcase -- studio

use rustmotion::prelude::*;

const W: f32 = 1280.0;
const H: f32 = 720.0;

fn bg(ctx: &Ctx) -> Node {
    let t = ctx.time();
    // Gradien yang pelan-pelan bergeser.
    let shift = (t * 0.6).sin() * 200.0;
    let a = Color::hex("#0f172a");
    let b = Color::hex("#312e81");
    fill_frame(ctx, Paint::linear((shift, 0.0), (W - shift, H), &[(0.0, a), (1.0, b)]))
}

/// Fade in/out di awal & akhir sebuah sequence.
fn fade(ctx: &Ctx, frames: f32) -> f32 {
    let d = ctx.duration as f32;
    interpolate_clamped(ctx.f(), &[0.0, frames, d - frames, d], &[0.0, 1.0, 1.0, 0.0])
}

fn scene_logo(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let (cx, cy) = ctx.center();
    let s = spring(ctx.f(), ctx.fps, SpringConfig::default());
    let spin = interpolate_with(ctx.f(), &[0.0, 40.0], &[-180.0, 0.0], InterpolateOptions::clamp().easing(Easing::EaseOut));

    // Cincin titik-titik yang mengorbit.
    let dots: Vec<Node> = (0..12)
        .map(|i| {
            let ang = i as f32 / 12.0 * std::f32::consts::TAU + ctx.time() * 1.2;
            let r = 140.0 * spring((ctx.f() - i as f32 * 2.0).max(0.0), ctx.fps, SpringConfig { damping: 20.0, ..Default::default() });
            let hue = Color::hex("#38bdf8").mix(Color::hex("#f472b6"), i as f32 / 11.0);
            circle(cx + ang.cos() * r, cy - 40.0 + ang.sin() * r, 9.0).fill(hue)
        })
        .collect();

    // Logo: segitiga "play".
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
    let sub = text("Video yang ditulis dengan Rust", regular)
        .size(30.0)
        .align(Align::Center)
        .at(cx, cy + 190.0)
        .fill(Color::hex("#cbd5e1"))
        .opacity(interpolate_clamped(ctx.f(), &[35.0, 55.0], &[0.0, 1.0]));

    group([group(dots), logo, title, sub]).opacity(fade(ctx, 10.0))
}

fn scene_chart(ctx: &Ctx, bold: &Font, regular: &Font) -> Node {
    let data = [("Sen", 42.0), ("Sel", 68.0), ("Rab", 55.0), ("Kam", 90.0), ("Jum", 76.0), ("Sab", 30.0)];
    let colors = ["#38bdf8", "#818cf8", "#c084fc", "#f472b6", "#fb923c", "#facc15"];
    let base_y = 560.0;
    let bar_w = 110.0;
    let gap = 40.0;
    let total_w = data.len() as f32 * bar_w + (data.len() - 1) as f32 * gap;
    let x0 = (W - total_w) / 2.0;

    let mut nodes = vec![
        text("Statistik Mingguan", bold).size(56.0).at(x0, 70.0),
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
    let code = "Composition::new(\"Intro\", 1280, 720, 30.0, 270, |ctx| {\n    let s = spring(ctx.f(), ctx.fps, SpringConfig::default());\n    text(\"Halo!\", &font).scale_at(s, 640.0, 360.0)\n})";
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
    let target: f32 = ctx.prop_or("target", "1000").parse().unwrap_or(1000.0);
    let v = interpolate_with(ctx.f(), &[0.0, 75.0], &[0.0, target], InterpolateOptions::clamp().easing(Easing::EaseOut));
    // Saat hitungan selesai, angka "memantul" dari 1.25x kembali ke 1x.
    let pop = spring(ctx.f() - 75.0, ctx.fps, SpringConfig::bouncy());
    let scale = if ctx.frame < 75 { 1.0 } else { interpolate(pop, &[0.0, 1.0], &[1.25, 1.0]) };
    group([
        fill_frame(ctx, Paint::radial((cx, cy), 700.0, &[(0.0, Color::hex("#14532d")), (1.0, Color::hex("#020617"))])),
        text(ctx.prop_or("title", "Total"), regular).size(44.0).align(Align::Center).at(cx, cy - 140.0).fill(Color::hex("#86efac")),
        text(format!("{}", v.round() as i64), bold).size(180.0).align(Align::Center).at(cx, cy - 80.0).scale_at(scale, cx, cy + 10.0),
    ])
}

/// Buat aset demo (video uji + musik + efek suara) dengan ffmpeg jika belum ada.
fn make_assets() -> (String, String, String) {
    let dir = "out/assets";
    std::fs::create_dir_all(dir).expect("buat folder aset");
    let clip = format!("{dir}/clip.mp4");
    let music = format!("{dir}/music.wav");
    let pop = format!("{dir}/pop.wav");
    let run = |args: &[&str], out: &str| {
        if std::path::Path::new(out).exists() {
            return;
        }
        let ok = std::process::Command::new("ffmpeg").args(["-y", "-v", "error"]).args(args).arg(out).status().map(|s| s.success()).unwrap_or(false);
        assert!(ok, "ffmpeg gagal membuat {out}");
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

fn scene_features(ctx: &Ctx, clip: &Video, bold: &Font, regular: &Font) -> Node {
    let (cx, _) = ctx.center();
    let f = ctx.f();

    // 1) Video sebagai latar, di-blur + digelapkan.
    let backdrop = group([
        video(clip, -70.0, -70.0, W + 140.0, H + 140.0).looped().blur(14.0),
        fill_frame(ctx, Color::hex("#020617").with_alpha(0.55)),
    ]);

    // 2) Kartu video tajam dengan drop shadow, masuk dengan pegas.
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

    // 3) Judul yang "fokus" dari blur ke tajam, dengan glow.
    let focus = interpolate_with(f, &[0.0, 30.0], &[24.0, 0.0], InterpolateOptions::clamp().easing(Easing::EaseOut));
    let title = text("Blur · Shadow · Video · Audio", bold)
        .size(54.0)
        .align(Align::Center)
        .at(cx, 70.0)
        .glow(Color::hex("#f97316"), 10.0)
        .blur(focus)
        .opacity(interpolate_clamped(f, &[0.0, 15.0], &[0.0, 1.0]));

    // 4) Text shaping: kerning, ligatur, RTL (Arab & Ibrani) + fallback font otomatis.
    let lines = [
        ("Kerning", "AVATAR · Wave · To"),
        ("Arab", "مرحبا بالعالم"),
        ("Ibrani", "שלום עולם"),
        ("Campuran", "Rust ❤ مرحبا 123"),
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

    // 5) Visualisasi "beat" yang mengikuti musik (2 Hz tremolo).
    let bars: Vec<Node> = (0..24)
        .map(|i| {
            let t = ctx.time();
            let h = 10.0 + 30.0 * (0.5 + 0.5 * (2.0 * std::f32::consts::TAU * t + i as f32 * 0.5).sin()).powi(2);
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
        .then(100, move |ctx| scene_logo(ctx, &b1, &r1))
        .then(90, move |ctx| scene_chart(ctx, &b2, &r2))
        .then(110, move |ctx| scene_outro(ctx, &b3, &m3));
    let total = series.total();
    let series = series.build();

    let (clip_path, music, pop) = make_assets();
    let clip = Video::open(&clip_path).expect("buka video");

    let (b4, r4) = (bold.clone(), regular.clone());
    let (b5, r5) = (bold.clone(), regular.clone());
    Project::new()
        .add(
            Composition::new("Intro", W as u32, H as u32, 30.0, total, move |ctx| group([bg(ctx), series.clone()]))
                .audio(Audio::new(&music).volume(0.6).fade_in(1.0).fade_out(1.5).looped())
                .audio(Audio::new(&pop).from(8))
                .audio(Audio::new(&pop).from(100))
                .audio(Audio::new(&pop).from(190)),
        )
        .add(
            Composition::new("Fitur", W as u32, H as u32, 30.0, 180, move |ctx| scene_features(ctx, &clip, &b5, &r5))
                // Kurva volume: musik "ducking" (mengecil) di detik 2–4,5, lalu naik lagi.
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
            Composition::new("Counter", 1080, 1080, 30.0, 120, move |ctx| counter(ctx, &b4, &r4))
                .prop("title", "Total Pengguna")
                .prop("target", "12345"),
        )
        .run();
}
