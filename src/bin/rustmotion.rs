//! Standalone `rustmotion` CLI for declarative JSON specs (zero Rust compile per video).
//!
//! Usage:
//!   rustmotion render-spec   <scene.json> [out.mp4] [--hw] [--crf 20] [--preset fast] [--loudnorm -14] [--json]
//!   rustmotion sheet-spec    <scene.json> [qc.png]  [--count 9] [--cols 3] [--scale 0.35] [--safe-zones] [--json]
//!   rustmotion still-spec    <scene.json> [out.png] [--frame 0] [--safe-zones] [--json]
//!   rustmotion inspect-spec  <scene.json> [--json]
//!   rustmotion validate-spec <scene.json> [--json]

use rustmotion::project::Project;
use rustmotion::spec::load_spec;

const CLI_USAGE: &str = "\
rustmotion — declarative JSON video renderer (no Rust compile per video)

Usage:
  rustmotion render-spec   <scene.json> [out.mp4] [--hw] [--crf N] [--preset fast] [--loudnorm -14] [--json]
  rustmotion sheet-spec    <scene.json> [qc.png]  [--count 9] [--cols 3] [--scale 0.35] [--safe-zones] [--json]
  rustmotion still-spec    <scene.json> [out.png] [--frame N] [--safe-zones] [--json]
  rustmotion inspect-spec  <scene.json> [--json]
  rustmotion validate-spec <scene.json> [--json]";

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{CLI_USAGE}");
        return;
    }
    let mapped = match args[0].as_str() {
        "render-spec" => "render",
        "sheet-spec" => "sheet",
        "still-spec" => "still",
        "inspect-spec" => "inspect",
        "validate-spec" => "validate",
        other => {
            eprintln!("error: unknown command '{other}'\n\n{CLI_USAGE}");
            std::process::exit(1);
        }
    };
    let Some(spec_path) = args.get(1) else {
        eprintln!("error: missing <scene.json> path\n\n{CLI_USAGE}");
        std::process::exit(1);
    };
    let comp = match load_spec(spec_path) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let id = comp.id.clone();
    let mut forwarded = vec![mapped.to_string(), id];
    forwarded.extend_from_slice(&args[2..]);
    let proj = Project::new().add(comp);
    if let Err(e) = proj.run_with(&forwarded) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}
