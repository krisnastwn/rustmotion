//! Studio: preview interaktif di browser (`<bin> studio`).
//!
//! Server HTTP kecil berbasis `std::net` — tanpa dependensi tambahan.
//! Frame dirender sesuai permintaan sebagai PNG; audio dialirkan apa adanya.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::time::Instant;

use crate::project::{Composition, Project, RenderOptions};

const PAGE: &str = include_str!("studio.html");

/// Jalankan server Studio (memblok).
pub fn serve(project: &Project, port: u16) -> Result<(), String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("gagal membuka port {port}: {e}"))?;
    println!("rustmotion studio → http://localhost:{port}  (Ctrl+C untuk berhenti)");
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
                    format!(
                        "{{\"path\":{},\"from\":{},\"end\":{},\"trimStart\":{},\"volume\":{},\"fadeIn\":{},\"fadeOut\":{},\"loop\":{}}}",
                        json_str(&a.path),
                        a.from,
                        a.end(c.duration),
                        a.trim_start,
                        a.volume,
                        a.fade_in,
                        a.fade_out,
                        a.looped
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
            let fmt = if ["mp4", "webm", "gif"].contains(&fmt) { fmt } else { "mp4" };
            let out = format!("out/{}.{fmt}", c.id);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_percent_and_plus() {
        assert_eq!(decode("Halo+Dunia%21"), "Halo Dunia!");
        assert_eq!(decode("%E2%9C%93"), "✓");
        assert_eq!(decode("100%"), "100%");
    }
}
