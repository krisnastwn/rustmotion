//! Studio: preview interaktif di browser (`<bin> studio`).
//!
//! Server HTTP kecil berbasis `std::net` — tanpa dependensi tambahan.
//! Frame dirender sesuai permintaan sebagai PNG; audio dialirkan apa adanya.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::project::{Composition, Project, RenderOptions};

const PAGE: &str = include_str!("studio.html");

/// Env var: proses ini adalah anak dari supervisor hot-reload.
pub const CHILD_ENV: &str = "RUSTMOTION_STUDIO_CHILD";
/// Env var: path file status build yang ditulis supervisor.
pub const STATUS_ENV: &str = "RUSTMOTION_STUDIO_STATUS";

fn server_id() -> u128 {
    static ID: OnceLock<u128> = OnceLock::new();
    *ID.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
}

/// Jalankan server Studio (memblok).
pub fn serve(project: &Project, port: u16) -> Result<(), String> {
    server_id();
    // Saat hot-reload, proses lama mungkin belum melepas port: coba beberapa kali.
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => break l,
            Err(e) if tries < 40 => {
                tries += 1;
                let _ = e;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("gagal membuka port {port}: {e}")),
        }
    };
    if std::env::var_os(CHILD_ENV).is_none() {
        println!("rustmotion studio → http://localhost:{port}  (Ctrl+C untuk berhenti)");
    }
    std::thread::scope(|s| {
        for stream in listener.incoming().flatten() {
            s.spawn(move || {
                let _ = handle(project, stream);
            });
        }
    });
    Ok(())
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
}

fn read_request(stream: &mut TcpStream) -> Option<Request> {
    let mut buf = Vec::with_capacity(2048);
    let mut chunk = [0u8; 2048];
    while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
        let n = stream.read(&mut chunk).ok()?;
        if n == 0 || buf.len() > 32 * 1024 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    let text = String::from_utf8_lossy(&buf);
    let mut lines = text.split("\r\n");
    let mut first = lines.next()?.split_whitespace();
    let method = first.next()?.to_string();
    let target = first.next()?.to_string();
    let headers = lines
        .take_while(|l| !l.is_empty())
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim().to_string()))
        .collect();
    let (path, qs) = target.split_once('?').unwrap_or((&target, ""));
    let query = qs
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect();
    Some(Request { method, path: decode(path), query, headers })
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                let hex = |c: u8| (c as char).to_digit(16);
                match (hex(b[i + 1]), hex(b[i + 2])) {
                    (Some(h), Some(l)) => {
                        out.push((h * 16 + l) as u8);
                        i += 2;
                    }
                    _ => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn respond(stream: &mut TcpStream, status: &str, ctype: &str, extra: &str, body: &[u8]) -> std::io::Result<()> {
    write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n{extra}\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()
}

fn json_str(s: &str) -> String {
    let mut o = String::from("\"");
    for c in s.chars() {
        match c {
            '"' => o += "\\\"",
            '\\' => o += "\\\\",
            '\n' => o += "\\n",
            '\r' => o += "\\r",
            '\t' => o += "\\t",
            c if (c as u32) < 0x20 => o += &format!("\\u{:04x}", c as u32),
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

fn compositions_json(p: &Project) -> String {
    let comps: Vec<String> = p
        .compositions
        .iter()
        .map(|c| {
            let mut keys: Vec<_> = c.default_props.iter().collect();
            keys.sort();
            let props: Vec<String> = keys.iter().map(|(k, v)| format!("{}:{}", json_str(k), json_str(v))).collect();
            let audio: Vec<String> = c
                .audio
                .iter()
                .map(|a| {
                    let end = a.audible_end(c.duration, c.fps);
                    // Volume per frame (termasuk volume_fn) agar preview sama dengan hasil render.
                    let vols: Vec<String> = (0..(end - a.from).max(0)).map(|f| format!("{:.4}", a.volume_at(f))).collect();
                    format!(
                        "{{\"path\":{},\"from\":{},\"end\":{},\"trimStart\":{},\"fadeIn\":{},\"fadeOut\":{},\"loop\":{},\"volumes\":[{}]}}",
                        json_str(&a.path),
                        a.from,
                        end,
                        a.trim_start,
                        a.fade_in,
                        a.fade_out,
                        a.looped,
                        vols.join(",")
                    )
                })
                .collect();
            format!(
                "{{\"id\":{},\"width\":{},\"height\":{},\"fps\":{},\"duration\":{},\"props\":{{{}}},\"audio\":[{}]}}",
                json_str(&c.id),
                c.width,
                c.height,
                c.fps,
                c.duration,
                props.join(","),
                audio.join(",")
            )
        })
        .collect();
    format!("[{}]", comps.join(","))
}

/// Props dari query `p.<key>=<value>`.
fn props_from(q: &HashMap<String, String>) -> HashMap<String, String> {
    q.iter().filter_map(|(k, v)| k.strip_prefix("p.").map(|k| (k.to_string(), v.clone()))).collect()
}

fn find<'a>(p: &'a Project, q: &HashMap<String, String>) -> Result<&'a Composition, String> {
    let id = q.get("comp").ok_or("parameter comp wajib")?;
    p.get(id).ok_or_else(|| format!("komposisi '{id}' tidak ada"))
}

fn mime(path: &str) -> &'static str {
    match Path::new(path).extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "m4a" | "aac" => "audio/mp4",
        "flac" => "audio/flac",
        "mp4" | "m4v" | "mov" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

fn handle(project: &Project, mut stream: TcpStream) -> std::io::Result<()> {
    let Some(req) = read_request(&mut stream) else { return Ok(()) };
    let err = |stream: &mut TcpStream, code: &str, msg: String| respond(stream, code, "text/plain; charset=utf-8", "", msg.as_bytes());
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => respond(&mut stream, "200 OK", "text/html; charset=utf-8", "", PAGE.as_bytes()),
        ("GET", "/api/status") => {
            let build = std::env::var(STATUS_ENV)
                .ok()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .filter(|s| s.trim_start().starts_with('{'))
                .unwrap_or_else(|| "{\"state\":\"ok\"}".into());
            let watching = std::env::var_os(CHILD_ENV).is_some();
            let body = format!("{{\"server\":\"{}\",\"watching\":{watching},\"build\":{build}}}", server_id());
            respond(&mut stream, "200 OK", "application/json", "", body.as_bytes())
        }
        ("GET", "/api/compositions") => respond(&mut stream, "200 OK", "application/json", "", compositions_json(project).as_bytes()),
        ("GET", "/frame") => {
            let c = match find(project, &req.query) {
                Ok(c) => c,
                Err(e) => return err(&mut stream, "404 Not Found", e),
            };
            let frame: i64 = req.query.get("frame").and_then(|f| f.parse().ok()).unwrap_or(0).clamp(0, c.duration - 1);
            let scale: f32 = req.query.get("scale").and_then(|f| f.parse().ok()).unwrap_or(0.5f32).clamp(0.05, 2.0);
            let props = c.merged_props(&props_from(&req.query));
            let t0 = Instant::now();
            let pm = c.render_scaled(frame, &props, scale);
            let ms = t0.elapsed().as_secs_f32() * 1000.0;
            match pm.encode_png() {
                Ok(png) => respond(&mut stream, "200 OK", "image/png", &format!("X-Render-Ms: {ms:.1}\r\n"), &png),
                Err(e) => err(&mut stream, "500 Internal Server Error", e.to_string()),
            }
        }
        ("GET", "/audio") => {
            let c = match find(project, &req.query) {
                Ok(c) => c,
                Err(e) => return err(&mut stream, "404 Not Found", e),
            };
            let i: usize = req.query.get("i").and_then(|f| f.parse().ok()).unwrap_or(usize::MAX);
            let Some(a) = c.audio.get(i) else { return err(&mut stream, "404 Not Found", "track tidak ada".into()) };
            let data = match std::fs::read(&a.path) {
                Ok(d) => d,
                Err(e) => return err(&mut stream, "404 Not Found", e.to_string()),
            };
            let ct = mime(&a.path);
            // Dukungan Range agar browser bisa seek.
            if let Some(r) = req.headers.get("range").and_then(|r| r.strip_prefix("bytes=")) {
                let (s, e) = r.split_once('-').unwrap_or((r, ""));
                let len = data.len();
                let start: usize = s.parse().unwrap_or(0).min(len.saturating_sub(1));
                let end: usize = e.parse().unwrap_or(len - 1).min(len - 1);
                let extra = format!("Accept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{len}\r\n");
                return respond(&mut stream, "206 Partial Content", ct, &extra, &data[start..=end]);
            }
            respond(&mut stream, "200 OK", ct, "Accept-Ranges: bytes\r\n", &data)
        }
        ("POST", "/api/render") => {
            let c = match find(project, &req.query) {
                Ok(c) => c,
                Err(e) => return err(&mut stream, "404 Not Found", e),
            };
            let fmt = req.query.get("format").map(String::as_str).unwrap_or("mp4");
            let fmt = if ["mp4", "mov", "webm", "gif", "png", "mp3", "wav"].contains(&fmt) { fmt } else { "mp4" };
            // PNG = deretan gambar di folder out/<id>/.
            let out = if fmt == "png" { format!("out/{}/", c.id) } else { format!("out/{}.{fmt}", c.id) };
            let _ = std::fs::create_dir_all("out");
            let t0 = Instant::now();
            let opts = RenderOptions { props: props_from(&req.query), quiet: true, ..RenderOptions::new(&out) };
            println!("  studio: merender {} → {out}", c.id);
            match c.render_video(&opts) {
                Ok(()) => {
                    let abs = std::fs::canonicalize(&out).map(|p| p.display().to_string()).unwrap_or(out);
                    let body = format!("{{\"ok\":true,\"path\":{},\"seconds\":{:.2}}}", json_str(&abs), t0.elapsed().as_secs_f32());
                    respond(&mut stream, "200 OK", "application/json", "", body.as_bytes())
                }
                Err(e) => respond(&mut stream, "500 Internal Server Error", "application/json", "", format!("{{\"ok\":false,\"error\":{}}}", json_str(&e)).as_bytes()),
            }
        }
        _ => err(&mut stream, "404 Not Found", "tidak ditemukan".into()),
    }
}

// ----------------------------------------------------------------------------
// Hot reload: supervisor yang memantau file, menjalankan `cargo build`,
// lalu memulai ulang server Studio dengan binary baru.
// ----------------------------------------------------------------------------

/// Tebak perintah `cargo build` dari lokasi binary (target/<profil>/[examples/]<nama>).
pub fn infer_build_command(exe: &Path) -> Option<Vec<String>> {
    let name = exe.file_stem()?.to_str()?.to_string();
    let parent = exe.parent()?;
    let (is_example, profile_dir) = if parent.file_name()? == "examples" { (true, parent.parent()?) } else { (false, parent) };
    let profile = profile_dir.file_name()?.to_str()?.to_string();
    // Pastikan memang di bawah folder target/.
    if !profile_dir.ancestors().any(|a| a.file_name().is_some_and(|n| n == "target")) {
        return None;
    }
    let mut cmd = vec!["cargo".to_string(), "build".into()];
    match profile.as_str() {
        "debug" => {}
        "release" => cmd.push("--release".into()),
        p => cmd.extend(["--profile".into(), p.into()]),
    }
    cmd.extend([if is_example { "--example" } else { "--bin" }.into(), name]);
    Some(cmd)
}

fn json_status(state: &str, message: &str) -> String {
    format!("{{\"state\":{},\"message\":{}}}", json_str(state), json_str(message))
}

/// Ambil snapshot waktu modifikasi semua file sumber yang dipantau.
fn snapshot(roots: &[PathBuf]) -> Vec<(PathBuf, SystemTime)> {
    fn walk(p: &Path, out: &mut Vec<(PathBuf, SystemTime)>) {
        let Ok(meta) = std::fs::metadata(p) else { return };
        if meta.is_dir() {
            let skip = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.') || n == "target" || n == "out");
            if skip {
                return;
            }
            if let Ok(rd) = std::fs::read_dir(p) {
                for e in rd.flatten() {
                    walk(&e.path(), out);
                }
            }
        } else if let Ok(m) = meta.modified() {
            out.push((p.to_path_buf(), m));
        }
    }
    let mut out = Vec::new();
    for r in roots {
        walk(r, &mut out);
    }
    out.sort();
    out
}

/// Jalankan Studio dengan hot reload. Memblok.
pub fn supervise(port: u16, build: Vec<String>, watch: Vec<PathBuf>) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let status = std::env::temp_dir().join(format!("rustmotion-studio-{}.json", std::process::id()));
    let write = |s: String| {
        let _ = std::fs::write(&status, s);
    };
    write(json_status("ok", ""));
    let spawn = || -> Result<Child, String> {
        Command::new(&exe)
            .args(["studio", "--port", &port.to_string(), "--no-watch"])
            .env(CHILD_ENV, "1")
            .env(STATUS_ENV, &status)
            .stdin(Stdio::null())
            .spawn()
            .map_err(|e| format!("gagal memulai server: {e}"))
    };
    let mut child = spawn()?;
    println!("rustmotion studio → http://localhost:{port}  (hot reload aktif, Ctrl+C untuk berhenti)");
    println!("  memantau: {}", watch.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
    println!("  build   : {}", build.join(" "));
    let mut snap = snapshot(&watch);
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(Some(code)) = child.try_wait() {
            eprintln!("  server berhenti ({code}); menunggu perubahan file untuk memulai ulang…");
        }
        let now = snapshot(&watch);
        if now == snap {
            continue;
        }
        // Debounce: tunggu editor selesai menyimpan.
        std::thread::sleep(Duration::from_millis(200));
        snap = snapshot(&watch);
        println!("  perubahan terdeteksi → {}", build.join(" "));
        write(json_status("building", ""));
        let t0 = Instant::now();
        let out = Command::new(&build[0]).args(&build[1..]).stdin(Stdio::null()).output();
        match out {
            Ok(o) if o.status.success() => {
                let _ = child.kill();
                let _ = child.wait();
                child = spawn()?;
                write(json_status("ok", ""));
                println!("  ✔ dimuat ulang ({:.1}s)", t0.elapsed().as_secs_f32());
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                // Tampilkan blok error saja (tanpa baris "Compiling ...").
                let msg: String = err.lines().filter(|l| !l.trim_start().starts_with("Compiling") && !l.trim_start().starts_with("Blocking")).collect::<Vec<_>>().join("\n");
                eprintln!("  ✖ build gagal:\n{msg}");
                write(json_status("error", &msg));
            }
            Err(e) => write(json_status("error", &format!("gagal menjalankan {}: {e}", build[0]))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn infers_cargo_command() {
        let c = infer_build_command(Path::new("/p/target/release/examples/showcase")).unwrap();
        assert_eq!(c.join(" "), "cargo build --release --example showcase");
        let c = infer_build_command(Path::new("/p/target/debug/myapp")).unwrap();
        assert_eq!(c.join(" "), "cargo build --bin myapp");
        assert!(infer_build_command(Path::new("/usr/bin/myapp")).is_none());
    }

    #[test]
    fn decode_percent_and_plus() {
        assert_eq!(decode("Halo+Dunia%21"), "Halo Dunia!");
        assert_eq!(decode("%E2%9C%93"), "✓");
        assert_eq!(decode("100%"), "100%");
    }
}
