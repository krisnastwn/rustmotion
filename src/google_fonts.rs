//! Google Fonts by name (like `@remotion/google-fonts`): downloaded on first use with `curl`,
//! then cached on disk so later renders work offline.
//!
//! Cache folder: `$RUSTMOTION_CACHE/fonts`, else the platform cache folder
//! (`~/.cache/rustmotion/fonts`, `~/Library/Caches/rustmotion/fonts`, `%LOCALAPPDATA%\rustmotion\fonts`).

use std::path::PathBuf;
use std::process::Command;

use crate::font::Font;

fn cache_dir() -> PathBuf {
    let base = if let Some(d) = std::env::var_os("RUSTMOTION_CACHE") {
        return PathBuf::from(d).join("fonts");
    } else if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Caches"))
    } else {
        std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
    };
    base.unwrap_or_else(std::env::temp_dir).join("rustmotion").join("fonts")
}

fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let out = Command::new("curl")
        .args(["-sfL", "--retry", "2", "-A", "rustmotion", url])
        .output()
        .map_err(|e| format!("failed to run curl (needed to download Google Fonts): {e}"))?;
    if !out.status.success() {
        return Err(format!("download failed ({}): {url}", out.status));
    }
    Ok(out.stdout)
}

fn safe_name(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect()
}

/// Load from the cache, or download with `get` and store.
fn cached(name: &str, get: impl FnOnce() -> Result<Vec<u8>, String>) -> Result<Font, String> {
    let path = cache_dir().join(safe_name(name));
    if let Ok(f) = Font::load(&path) {
        return Ok(f);
    }
    let bytes = get()?;
    let font = Font::from_bytes(bytes.clone()).map_err(|e| format!("{name}: {e}"))?;
    if std::fs::create_dir_all(path.parent().unwrap()).is_ok() {
        // Write to a temp file first so a half-written file is never used.
        let tmp = path.with_extension(format!("tmp{}", std::process::id()));
        if std::fs::write(&tmp, &bytes).is_ok() {
            let _ = std::fs::rename(&tmp, &path);
        }
    }
    Ok(font)
}

/// The first `url(...)` in Google's CSS response.
fn css_font_url(css: &str) -> Option<&str> {
    let i = css.find("url(")? + 4;
    let j = css[i..].find(')')? + i;
    Some(css[i..j].trim_matches(['\'', '"']))
}

fn static_font(family: &str, weight: u16, italic: bool) -> Result<Font, String> {
    let name = format!("{family}-{weight}{}.ttf", if italic { "i" } else { "" });
    cached(&name, || {
        let fam = family.trim().replace(' ', "+");
        let url = format!("https://fonts.googleapis.com/css2?family={fam}:ital,wght@{},{weight}", italic as u8);
        let css = String::from_utf8(fetch(&url)?).map_err(|e| e.to_string())?;
        let font_url = css_font_url(&css).ok_or_else(|| format!("Google Fonts has no '{family}' at weight {weight}"))?;
        fetch(font_url)
    })
}

impl Font {
    /// A Google Font by family name and weight (100–900), e.g. `Font::google("Poppins", 700)`.
    pub fn google(family: &str, weight: u16) -> Result<Font, String> {
        static_font(family, weight, false)
    }

    /// The italic style of a Google Font.
    pub fn google_italic(family: &str, weight: u16) -> Result<Font, String> {
        static_font(family, weight, true)
    }

    /// The variable version of a Google Font (all weights in one file; set them with
    /// [`Font::weight`] / [`Font::variation`]), from the `google/fonts` repository on GitHub.
    pub fn google_variable(family: &str, italic: bool) -> Result<Font, String> {
        let name = format!("{family}-variable{}.ttf", if italic { "-italic" } else { "" });
        cached(&name, || {
            let dir: String = family.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
            for license in ["ofl", "apache", "ufl"] {
                let base = format!("https://raw.githubusercontent.com/google/fonts/main/{license}/{dir}");
                let Ok(meta) = fetch(&format!("{base}/METADATA.pb")) else { continue };
                let meta = String::from_utf8_lossy(&meta);
                let style = if italic { "italic" } else { "normal" };
                let file = meta.split("fonts {").skip(1).find_map(|block| {
                    let field = |k: &str| block.lines().find_map(|l| l.trim().strip_prefix(&format!("{k}: ")).map(|v| v.trim_matches('"').to_string()));
                    let f = field("filename")?;
                    (field("style").as_deref() == Some(style) && f.contains('[')).then_some(f)
                });
                let Some(file) = file else {
                    return Err(format!("'{family}' has no variable {style} font on Google Fonts"));
                };
                return fetch(&format!("{base}/{}", file.replace('[', "%5B").replace(']', "%5D")));
            }
            Err(format!("font family '{family}' was not found on Google Fonts"))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_css_url() {
        let css = "@font-face {\n  src: url(https://fonts.gstatic.com/s/x.ttf) format('truetype');\n}";
        assert_eq!(css_font_url(css), Some("https://fonts.gstatic.com/s/x.ttf"));
        assert_eq!(safe_name("Open Sans-700.ttf"), "Open_Sans-700.ttf");
    }
}
