//! Studio: interactive browser preview (`<bin> studio`).
//!
//! A small HTTP server built on `std::net` — no extra dependencies.
//! Frames are rendered on demand as PNG; audio is streamed as-is.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::project::{Composition, Project, PropKind, RenderOptions};

const PAGE: &str = include_str!("studio.html");

/// Env var: this process is a child of the hot-reload supervisor.
pub const CHILD_ENV: &str = "RUSTMOTION_STUDIO_CHILD";
/// Env var: path of the build status file written by the supervisor.
pub const STATUS_ENV: &str = "RUSTMOTION_STUDIO_STATUS";

fn server_id() -> u128 {
    static ID: OnceLock<u128> = OnceLock::new();
    *ID.get_or_init(|| SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0))
}

/// Run the Studio server (blocks).
pub fn serve(project: &Project, port: u16) -> Result<(), String> {
    server_id();
    // During hot reload the old process may not have released the port yet: retry a few times.
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind(("127.0.0.1", port)) {
            Ok(l) => break l,
            Err(e) if tries < 40 => {
                tries += 1;
                let _ = e;
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("failed to open port {port}: {e}")),
        }
    };
    if std::env::var_os(CHILD_ENV).is_none() {
        println!("rustmotion studio → http://localhost:{port}  (Ctrl+C to stop)");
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

fn num_or_null(v: Option<f32>) -> String {
    v.map(|x| format!("{x}")).unwrap_or_else(|| "null".into())
}

fn schema_json(c: &Composition) -> String {
    let items: Vec<String> = c
        .schema
        .iter()
        .map(|s| {
            let kind = match &s.kind {
                PropKind::Text => "\"kind\":\"text\"".to_string(),
                PropKind::Number { min, max, step } => {
                    format!("\"kind\":\"number\",\"min\":{},\"max\":{},\"step\":{step}", num_or_null(*min), num_or_null(*max))
                }
                PropKind::Color => "\"kind\":\"color\"".into(),
                PropKind::Select(o) => format!("\"kind\":\"select\",\"options\":[{}]", o.iter().map(|x| json_str(x)).collect::<Vec<_>>().join(",")),
                PropKind::Bool => "\"kind\":\"bool\"".into(),
            };
            format!("{{\"key\":{},\"default\":{},{kind}}}", json_str(&s.key), json_str(&s.default))
        })
        .collect();
    format!("[{}]", items.join(","))
}

/// JSON for one composition with the metadata from `resolve(props)`.
fn comp_json(orig: &Composition, overrides: &HashMap<String, String>) -> String {
    let (c, props, error) = match orig.resolve(overrides) {
        Ok((c, p)) => (c, p, None),
        Err(e) => (orig.clone(), orig.merged_props(overrides), Some(e)),
    };
    let audio: Vec<String> = c
        .all_audio(&props)
        .iter()
        .map(|a| {
            let end = a.audible_end(c.duration, c.fps);
            // Per-frame volume (including volume_fn) so the preview matches the render.
            let vols: Vec<String> = (0..(end - a.from).max(0)).map(|f| format!("{:.4}", a.volume_at(f))).collect();
            format!(
                "{{\"path\":{},\"rate\":{},\"pitch\":{},\"from\":{},\"end\":{},\"trimStart\":{},\"fadeIn\":{},\"fadeOut\":{},\"loop\":{},\"volumes\":[{}]}}",
                json_str(&a.path),
                a.playback_rate,
                a.pitch,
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
        "{{\"id\":{},\"width\":{},\"height\":{},\"fps\":{},\"duration\":{},\"schema\":{},\"audio\":[{}],\"error\":{}}}",
        json_str(&c.id),
        c.width,
        c.height,
        c.fps,
        c.duration,
        schema_json(orig),
        audio.join(","),
        error.map(|e| json_str(&e)).unwrap_or_else(|| "null".into())
    )
}

fn compositions_json(p: &Project) -> String {
    // Props saved while this server runs are shown as the new defaults right away.
    let saved = crate::project::load_saved_props();
    let comps: Vec<String> = p
        .compositions
        .iter()
        .map(|c| match saved.get(&c.id) {
            Some(v) => comp_json(&c.clone().with_defaults(v), &HashMap::new()),
            None => comp_json(c, &HashMap::new()),
        })
        .collect();
    format!("[{}]", comps.join(","))
}

fn timeline_json(c: &Composition, overrides: &HashMap<String, String>) -> Result<String, String> {
    let (c, props) = c.resolve(overrides)?;
    let rows: Vec<String> = crate::timeline::collect(&c, &props)
        .iter()
        .map(|s| {
            format!(
                "{{\"name\":{},\"from\":{},\"duration\":{},\"depth\":{}}}",
                s.name.as_deref().map(json_str).unwrap_or_else(|| "null".into()),
                s.from,
                s.duration,
                s.depth
            )
        })
        .collect();
    Ok(format!("[{}]", rows.join(",")))
}

// Background render jobs (a queue: one render at a time)
// ----------------------------------------------------------------------------

#[derive(Clone)]
struct Job {
    comp: String,
    output: String,
    state: &'static str, // queued | running | done | error | cancelled
    done: i64,
    total: i64,
    fps: f32,
    seconds: f32,
    error: Option<String>,
    cancel: Arc<AtomicBool>,
}

fn jobs() -> &'static Mutex<HashMap<u64, Job>> {
    static JOBS: OnceLock<Mutex<HashMap<u64, Job>>> = OnceLock::new();
    JOBS.get_or_init(Default::default)
}

fn job_json(id: u64, j: &Job) -> String {
    format!(
        "{{\"id\":{id},\"comp\":{},\"output\":{},\"state\":\"{}\",\"done\":{},\"total\":{},\"fps\":{:.1},\"seconds\":{:.2},\"error\":{}}}",
        json_str(&j.comp),
        json_str(&j.output),
        j.state,
        j.done,
        j.total,
        j.fps,
        j.seconds,
        j.error.as_deref().map(json_str).unwrap_or_else(|| "null".into())
    )
}

/// Start a render on a separate thread; returns the job id.
fn start_job(orig: &Composition, fmt: &str, overrides: HashMap<String, String>) -> Result<u64, String> {
    static NEXT: OnceLock<Mutex<u64>> = OnceLock::new();
    // Resolve first so props errors are reported immediately.
    let (c, _) = orig.resolve(&overrides)?;
    // PNG = a sequence of images in the folder out/<id>/.
    let out = if fmt == "png" { format!("out/{}/", c.id) } else { format!("out/{}.{fmt}", c.id) };
    std::fs::create_dir_all("out").map_err(|e| e.to_string())?;
    let id = {
        let mut n = NEXT.get_or_init(|| Mutex::new(1)).lock().unwrap();
        *n += 1;
        *n - 1
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let total = if fmt == "mp3" || fmt == "wav" { 1 } else { c.duration };
    let job = Job { comp: c.id.clone(), output: out.clone(), state: "queued", done: 0, total, fps: 0.0, seconds: 0.0, error: None, cancel: cancel.clone() };
    jobs().lock().unwrap().insert(id, job);
    println!("  studio: queued {} → {out} (job {id})", c.id);
    let (lock, cv) = queue();
    lock.lock().unwrap().push_back((id, orig.clone(), overrides));
    cv.notify_one();
    Ok(id)
}

type QueueItem = (u64, Composition, HashMap<String, String>);

/// The render queue; the worker thread starts with the first job.
fn queue() -> &'static (Mutex<std::collections::VecDeque<QueueItem>>, std::sync::Condvar) {
    static Q: OnceLock<(Mutex<std::collections::VecDeque<QueueItem>>, std::sync::Condvar)> = OnceLock::new();
    static WORKER: std::sync::Once = std::sync::Once::new();
    let q = Q.get_or_init(Default::default);
    WORKER.call_once(|| {
        std::thread::spawn(|| loop {
            let (lock, cv) = queue();
            let item = {
                let mut g = lock.lock().unwrap();
                loop {
                    if let Some(x) = g.pop_front() {
                        break x;
                    }
                    g = cv.wait(g).unwrap();
                }
            };
            run_job(item);
        });
    });
    q
}

fn run_job((id, orig, overrides): QueueItem) {
    let (out, cancel) = {
        let mut all = jobs().lock().unwrap();
        let Some(j) = all.get_mut(&id) else { return };
        if j.cancel.load(Ordering::Relaxed) {
            j.state = "cancelled";
            return;
        }
        j.state = "running";
        (j.output.clone(), j.cancel.clone())
    };
    let t0 = Instant::now();
    let opts = RenderOptions { props: overrides, quiet: true, cancel: Some(cancel), ..RenderOptions::new(&out) }.on_progress(move |p| {
        if let Some(j) = jobs().lock().unwrap().get_mut(&id) {
            (j.done, j.total, j.fps) = (p.done, p.total, p.fps);
            j.seconds = t0.elapsed().as_secs_f32();
        }
    });
    let r = orig.render_video(&opts);
    let mut all = jobs().lock().unwrap();
    if let Some(j) = all.get_mut(&id) {
        j.seconds = t0.elapsed().as_secs_f32();
        match r {
            Ok(()) => {
                j.state = "done";
                j.done = j.total;
                j.output = std::fs::canonicalize(&j.output).map(|p| p.display().to_string()).unwrap_or(j.output.clone());
            }
            Err(_) if j.cancel.load(Ordering::Relaxed) => {
                j.state = "cancelled";
                // Delete the half-written video file (PNG sequences are left alone).
                if Path::new(&j.output).is_file() {
                    let _ = std::fs::remove_file(&j.output);
                }
            }
            Err(e) => {
                j.state = "error";
                j.error = Some(e);
            }
        }
    }
}

/// Props from the query `p.<key>=<value>`.
fn props_from(q: &HashMap<String, String>) -> HashMap<String, String> {
    q.iter().filter_map(|(k, v)| k.strip_prefix("p.").map(|k| (k.to_string(), v.clone()))).collect()
}

fn find<'a>(p: &'a Project, q: &HashMap<String, String>) -> Result<&'a Composition, String> {
    let id = q.get("comp").ok_or("parameter comp is required")?;
    p.get(id).ok_or_else(|| format!("composition '{id}' does not exist"))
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
        ("GET", "/api/meta") => match find(project, &req.query) {
            Ok(c) => respond(&mut stream, "200 OK", "application/json", "", comp_json(c, &props_from(&req.query)).as_bytes()),
            Err(e) => err(&mut stream, "404 Not Found", e),
        },
        ("GET", "/api/timeline") => match find(project, &req.query).and_then(|c| timeline_json(c, &props_from(&req.query))) {
            Ok(j) => respond(&mut stream, "200 OK", "application/json", "", j.as_bytes()),
            Err(e) => err(&mut stream, "400 Bad Request", e),
        },
        ("GET", "/frame") => {
            let c = match find(project, &req.query) {
                Ok(c) => c,
                Err(e) => return err(&mut stream, "404 Not Found", e),
            };
            let t0 = Instant::now();
            let (c, props) = match c.resolve(&props_from(&req.query)) {
                Ok(r) => r,
                Err(e) => return err(&mut stream, "400 Bad Request", e),
            };
            let frame: i64 = req.query.get("frame").and_then(|f| f.parse().ok()).unwrap_or(0).clamp(0, c.duration - 1);
            let scale: f32 = req.query.get("scale").and_then(|f| f.parse().ok()).unwrap_or(0.5f32).clamp(0.05, 2.0);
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
            let (c, props) = c.resolve(&props_from(&req.query)).unwrap_or_else(|_| (c.clone(), c.merged_props(&HashMap::new())));
            let tracks = c.all_audio(&props);
            let Some(a) = tracks.get(i) else { return err(&mut stream, "404 Not Found", "track does not exist".into()) };
            let data = match std::fs::read(&a.path) {
                Ok(d) => d,
                Err(e) => return err(&mut stream, "404 Not Found", e.to_string()),
            };
            let ct = mime(&a.path);
            // Range support so the browser can seek.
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
            match start_job(c, fmt, props_from(&req.query)) {
                Ok(id) => respond(&mut stream, "200 OK", "application/json", "", format!("{{\"ok\":true,\"job\":{id}}}").as_bytes()),
                Err(e) => respond(&mut stream, "400 Bad Request", "application/json", "", format!("{{\"ok\":false,\"error\":{}}}", json_str(&e)).as_bytes()),
            }
        }
        ("GET", "/api/jobs") => {
            let all = jobs().lock().unwrap();
            let mut ids: Vec<_> = all.keys().copied().collect();
            ids.sort_unstable_by(|a, b| b.cmp(a));
            let body: Vec<String> = ids.iter().map(|id| job_json(*id, &all[id])).collect();
            respond(&mut stream, "200 OK", "application/json", "", format!("[{}]", body.join(",")).as_bytes())
        }
        ("POST", "/api/props/save") | ("POST", "/api/props/reset") => {
            let c = match find(project, &req.query) {
                Ok(c) => c,
                Err(e) => return err(&mut stream, "404 Not Found", e),
            };
            let props = props_from(&req.query);
            let r = if req.path.ends_with("save") {
                c.resolve(&props).and_then(|_| crate::project::save_props(&c.id, Some(&props)))
            } else {
                crate::project::save_props(&c.id, None)
            };
            match r {
                Ok(()) => respond(&mut stream, "200 OK", "application/json", "", b"{\"ok\":true}"),
                Err(e) => respond(&mut stream, "400 Bad Request", "application/json", "", format!("{{\"ok\":false,\"error\":{}}}", json_str(&e)).as_bytes()),
            }
        }
        ("POST", "/api/jobs/cancel") => {
            let id: u64 = req.query.get("job").and_then(|j| j.parse().ok()).unwrap_or(0);
            match jobs().lock().unwrap().get_mut(&id) {
                Some(j) => {
                    j.cancel.store(true, Ordering::Relaxed);
                    if j.state == "queued" {
                        j.state = "cancelled";
                    }
                    respond(&mut stream, "200 OK", "application/json", "", b"{\"ok\":true}")
                }
                None => err(&mut stream, "404 Not Found", "job does not exist".into()),
            }
        }
        _ => err(&mut stream, "404 Not Found", "not found".into()),
    }
}

// ----------------------------------------------------------------------------
// Hot reload: a supervisor that watches files, runs `cargo build`,
// then restarts the Studio server with the new binary.
// ----------------------------------------------------------------------------

/// Guess the `cargo build` command from the binary's location (target/<profile>/[examples/]<name>).
pub fn infer_build_command(exe: &Path) -> Option<Vec<String>> {
    let name = exe.file_stem()?.to_str()?.to_string();
    let parent = exe.parent()?;
    let (is_example, profile_dir) = if parent.file_name()? == "examples" { (true, parent.parent()?) } else { (false, parent) };
    let profile = profile_dir.file_name()?.to_str()?.to_string();
    // Make sure it really is under the target/ folder.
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

/// Take a snapshot of the modification times of all watched source files.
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

/// Run Studio with hot reload. Blocks.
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
            .map_err(|e| format!("failed to start the server: {e}"))
    };
    let mut child = spawn()?;
    println!("rustmotion studio → http://localhost:{port}  (hot reload on, Ctrl+C to stop)");
    println!("  memantau: {}", watch.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(", "));
    println!("  build   : {}", build.join(" "));
    let mut snap = snapshot(&watch);
    loop {
        std::thread::sleep(Duration::from_millis(400));
        if let Ok(Some(code)) = child.try_wait() {
            eprintln!("  server stopped ({code}); waiting for a file change to restart…");
        }
        let now = snapshot(&watch);
        if now == snap {
            continue;
        }
        // Debounce: wait for the editor to finish saving.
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
                println!("  ✔ reloaded ({:.1}s)", t0.elapsed().as_secs_f32());
            }
            Ok(o) => {
                let err = String::from_utf8_lossy(&o.stderr);
                // Show only the error block (without the "Compiling ..." lines).
                let msg: String = err.lines().filter(|l| !l.trim_start().starts_with("Compiling") && !l.trim_start().starts_with("Blocking")).collect::<Vec<_>>().join("\n");
                eprintln!("  ✖ build failed:\n{msg}");
                write(json_status("error", &msg));
            }
            Err(e) => write(json_status("error", &format!("failed to run {}: {e}", build[0]))),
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
