//! Your first rustmotion video.
//!
//!   cargo run --release -- render Hello out/hello.mp4     # render to a file
//!   cargo run --release -- studio                          # live preview in the browser
//!
//! Needs `ffmpeg` on your PATH.

use rustmotion::prelude::*;

fn main() {
    let font = Font::system_sans(true).expect("no system font found (set RUSTMOTION_FONT=/path/to/font.ttf)");

    Project::new()
        .add(
            Composition::new("Hello", 1280, 720, 30.0, 120, move |ctx| {
                let pop = spring(ctx.f(), ctx.fps, SpringConfig::default());
                let fade = interpolate_clamped(ctx.f(), &[0.0, 15.0], &[0.0, 1.0]);
                let name = ctx.prop_or("name", "world").to_string();
                group([
                    fill_frame(ctx, Paint::linear((0.0, 0.0), (1280.0, 720.0), &[(0.0, Color::hex("#0f172a")), (1.0, Color::hex("#312e81"))])),
                    text(format!("Hello, {name}!"), &font)
                        .size(110.0)
                        .align(Align::Center)
                        .at(640.0, 270.0)
                        .fill(ctx.prop_color("color"))
                        .scale_at(pop, 640.0, 330.0)
                        .opacity(fade),
                ])
            })
            .prop("name", "world")
            .prop_color("color", "#fdba74"),
        )
        .run();
}
