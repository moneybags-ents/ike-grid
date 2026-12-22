//! Files a task asks the human to approve (images, video, audio, documents):
//! resolving them, linking to them, opening them in the OS viewer, and drawing
//! a preview in terminals that support Sixel.
//!
//! Decoding is left to `ffmpeg` when it is on PATH, so there is no image
//! dependency. Without it the file is still listed, linked and opened.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const IMAGE: &[&str] = &["png", "jpg", "jpeg", "gif", "webp", "bmp", "tif", "tiff", "avif"];
const VIDEO: &[&str] = &["mp4", "webm", "mov", "mkv", "avi", "m4v"];
/// Other files the OS viewer may be handed. Anything not listed (scripts,
/// programs, shortcuts) is shown and linked but never launched.
const OTHER: &[&str] = &["svg", "heic", "mp3", "wav", "ogg", "flac", "m4a", "pdf", "txt", "md", "html", "htm", "glb", "gltf"];

pub fn is_url(a: &str) -> bool {
    let l = a.to_ascii_lowercase();
    l.starts_with("http://") || l.starts_with("https://")
}

/// A `\\server\share` path. Merely looking at one sends Windows credentials to
/// that server, so these are never read, linked or opened.
pub fn is_network(a: &str) -> bool {
    a.replace('\\', "/").starts_with("//")
}

/// Relative paths are relative to the grid's folder.
pub fn resolve(folder: &Path, asset: &str) -> PathBuf {
    folder.join(asset)
}

fn ext(a: &str) -> String {
    Path::new(a).extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default()
}

/// Can a still be shown for it: an image, or a frame of a video.
pub fn has_preview(a: &str) -> bool {
    let e = ext(a);
    !is_url(a) && !is_network(a) && (IMAGE.contains(&e.as_str()) || VIDEO.contains(&e.as_str()))
}

/// A link for the terminal (OSC 8): the URL itself, or `file://` for a path.
pub fn uri(folder: &Path, asset: &str) -> String {
    if is_network(asset) {
        return String::new();
    }
    let (prefix, rest) = if is_url(asset) {
        ("", asset.to_string())
    } else {
        let p = resolve(folder, asset).display().to_string().replace('\\', "/");
        (if p.starts_with('/') { "file://" } else { "file:///" }, p)
    };
    let mut out = prefix.to_string();
    for b in rest.bytes() {
        // URLs keep their own punctuation; only bytes that would break out of
        // the escape sequence, or a path's special characters, are encoded.
        let plain = b.is_ascii_alphanumeric()
            || b"-._~/:".contains(&b)
            || (prefix.is_empty() && b"?#[]@!$&'()*+,;=%".contains(&b));
        if plain {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Hand the asset to the OS viewer. No shell is involved.
pub fn open(folder: &Path, asset: &str) -> Result<(), String> {
    let target = if is_url(asset) {
        asset.to_string()
    } else {
        let allowed = |a: &str| [IMAGE, VIDEO, OTHER].iter().any(|l| l.contains(&ext(a).as_str()));
        let refused = || format!("not opening {asset}: not a media or document file");
        if is_network(asset) || !allowed(asset) {
            return Err(refused());
        }
        // Resolves `..`, and on Windows turns `/` into `\`.
        let p = std::path::absolute(resolve(folder, asset)).map_err(|e| e.to_string())?;
        if !p.is_file() {
            return Err(format!("missing file: {asset}"));
        }
        // A link named like a picture must not lead to a program.
        let real = std::fs::canonicalize(&p).map_err(|e| e.to_string())?;
        if !allowed(&real.display().to_string()) {
            return Err(refused());
        }
        p.display().to_string()
    };
    let mut cmd = viewer(&target, is_url(asset));
    cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    cmd.spawn().map(|_| ()).map_err(|e| format!("opening {asset}: {e}"))
}

#[cfg(windows)]
fn viewer(target: &str, url: bool) -> Command {
    use std::os::windows::process::CommandExt;
    if url {
        let mut c = Command::new("rundll32");
        c.arg("url.dll,FileProtocolHandler").arg(target);
        c
    } else {
        // explorer splits unquoted arguments at commas; names can't hold quotes.
        let mut c = Command::new("explorer");
        c.raw_arg(format!("\"{target}\""));
        c
    }
}

#[cfg(not(windows))]
fn viewer(target: &str, _url: bool) -> Command {
    let mut c = Command::new(if cfg!(target_os = "macos") { "open" } else { "xdg-open" });
    c.arg(target);
    c
}

/// A still of `path` fitted into `w`×`h` pixels, as a Sixel sequence.
pub fn thumbnail(path: &Path, w: usize, h: usize) -> Result<String, String> {
    if is_network(&path.display().to_string()) {
        return Err("network paths are not read".into());
    }
    if !path.is_file() {
        return Err("missing file".into());
    }
    let video = VIDEO.contains(&ext(&path.display().to_string()).as_str());
    // A video's first frame is often black; `thumbnail` picks a typical one.
    let pick = if video { "thumbnail," } else { "" };
    let filter = format!(
        "{pick}scale={w}:{h}:force_original_aspect_ratio=decrease,format=rgba,pad={w}:{h}:0:0:color=black@0"
    );
    let out = Command::new("ffmpeg")
        .args(["-v", "error", "-protocol_whitelist", "file,pipe", "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .map_err(|_| "install ffmpeg for inline previews".to_string())?;
    if !out.status.success() || out.stdout.len() < w * h * 4 {
        return Err("ffmpeg could not read it".into());
    }
    Ok(sixel(&out.stdout[..w * h * 4], w, h))
}

/// RGBA pixels as Sixel, on a fixed 6×7×6 palette with ordered dithering.
/// Transparent pixels are left unpainted.
pub fn sixel(rgba: &[u8], w: usize, h: usize) -> String {
    const LEVELS: [usize; 3] = [6, 7, 6];
    const BAYER: [[usize; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
    let index: Vec<Option<u8>> = rgba
        .chunks_exact(4)
        .take(w * h)
        .enumerate()
        .map(|(n, p)| {
            if p[3] < 128 {
                return None;
            }
            let t = BAYER[n / w % 4][n % w % 4];
            let q = |c: usize| (p[c] as usize * (LEVELS[c] - 1) * 16 + t * 255 + 127) / (255 * 16);
            Some(((q(0) * LEVELS[1] + q(1)) * LEVELS[2] + q(2)) as u8)
        })
        .collect();
    let mut out = format!("\x1bP0;1;0q\"1;1;{w};{h}");
    let mut used = [false; 252];
    index.iter().flatten().for_each(|&c| used[c as usize] = true);
    for (c, _) in used.iter().enumerate().filter(|(_, u)| **u) {
        let (r, g, b) = (c / (LEVELS[1] * LEVELS[2]), c / LEVELS[2] % LEVELS[1], c % LEVELS[2]);
        let pc = |v: usize, n: usize| v * 100 / (n - 1);
        out.push_str(&format!("#{c};2;{};{};{}", pc(r, LEVELS[0]), pc(g, LEVELS[1]), pc(b, LEVELS[2])));
    }
    for top in (0..h).step_by(6) {
        let mut rows: Vec<Option<Vec<u8>>> = vec![None; 252];
        for y in top..(top + 6).min(h) {
            for x in 0..w {
                if let Some(c) = index[y * w + x] {
                    rows[c as usize].get_or_insert_with(|| vec![0; w])[x] |= 1 << (y - top);
                }
            }
        }
        let mut first = true;
        for (c, bits) in rows.iter().enumerate() {
            let Some(bits) = bits else { continue };
            if !first {
                out.push('$'); // back to the left edge for the next colour
            }
            first = false;
            out.push_str(&format!("#{c}"));
            let mut x = 0;
            while x < w {
                let run = bits[x..].iter().take_while(|&&b| b == bits[x]).count();
                let ch = (63 + bits[x]) as char;
                if run > 3 {
                    out.push_str(&format!("!{run}{ch}"));
                } else {
                    (0..run).for_each(|_| out.push(ch));
                }
                x += run;
            }
        }
        out.push('-');
    }
    out.push_str("\x1b\\");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sixel_encodes_colour_runs_and_transparency() {
        // 5×6: four red columns, one transparent.
        let row = [[255, 0, 0, 255]; 4].concat().into_iter().chain([0, 0, 0, 0]).collect::<Vec<u8>>();
        let s = sixel(&row.repeat(6), 5, 6);
        assert_eq!(s, "\x1bP0;1;0q\"1;1;5;6#210;2;100;0;0#210!4~?-\x1b\\");
    }

    #[test]
    fn links_are_safe_to_embed() {
        let u = uri(Path::new("/tmp/a b"), "x#1.png");
        assert!(u.starts_with("file://") && u.ends_with("/a%20b/x%231.png"), "{u}");
        assert_eq!(uri(Path::new("."), "https://x.test/a?b=1&c=2"), "https://x.test/a?b=1&c=2");
        assert!(!uri(Path::new("."), "https://x.test/\x1b]8;;").contains('\x1b'));
    }

    #[test]
    fn network_paths_are_left_alone() {
        for a in [r"\\host\share\a.png", "//host/share/a.png", r"\\?\UNC\host\a.png"] {
            assert!(is_network(a) && !has_preview(a) && uri(Path::new("."), a).is_empty(), "{a}");
            assert!(open(Path::new("."), a).is_err(), "{a}");
        }
    }

    #[test]
    fn programs_are_never_launched() {
        for a in ["run.exe", "go.bat", "x.lnk", "x.ps1", "noext"] {
            assert!(open(Path::new("."), a).unwrap_err().contains("not opening"), "{a}");
        }
    }
}
