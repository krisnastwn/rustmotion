//! A composition compiled to WebAssembly and played in the browser by
//! `player/rustmotion-player.js`. Build with `./build.sh`, then serve this folder.

use rustmotion::prelude::*;

fn composition() -> Composition {
    Composition::new("WebPlayer", 960, 540, 30.0, 150, |ctx| {
        let (cx, cy) = ctx.center();
        let accent = ctx.prop_color("color");
        let t = ctx.f();
        let font = Font::system_sans(true).ok();
        let enter = spring(t, ctx.fps, SpringConfig::default());
        let ring = Scene3d::new()
            .camera(vec3(0.0, 1.2, 4.5), Vec3::default(), 45.0)
            .add(Object3d::new(Mesh::torus(1.0, 0.35, 40, 18), accent).rotate(t * 2.0, t * 3.0, 20.0));
        let mut v = vec![
            fill_frame(ctx, Paint::linear((0.0, 0.0), (960.0, 540.0), &[(0.0, Color::hex("#0f172a")), (1.0, Color::hex("#1e1b4b"))])),
            ring.render(cx - 230.0, cy - 230.0, 460.0, 460.0).scale_at(enter, cx, cy),
        ];
        if let Some(font) = font {
            let title = ctx.prop_or("title", "Hello from WebAssembly").to_string();
            v.push(
                text(title, &font)
                    .size(56.0)
                    .align(Align::Center)
                    .at(cx, 440.0)
                    .fill(Color::WHITE)
                    .stroke(Color::hex("#0f172a"), 8.0)
                    .opacity(interpolate_clamped(t, &[10.0, 25.0], &[0.0, 1.0])),
            );
        }
        group(v)
    })
    .prop("title", "Hello from WebAssembly")
    .prop_color("color", "#f97316")
}

rustmotion::export_player!(composition);
