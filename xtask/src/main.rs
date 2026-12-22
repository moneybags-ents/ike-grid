//! `cargo xtask install`
//!
//! 1. `cargo build --release` and `cargo test --release` (offline).
//! 2. Copies the new binary over every `ike-grid` found on PATH
//!    (or into `$CARGO_HOME/bin` if there is none yet).
//! 3. Mirrors `skill/ike_grid/` into the Claude Code skills folder
//!    (`$CLAUDE_CONFIG_DIR/skills`, else `~/.claude/skills`).

use std::collections::HashSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, exit};

type Res<T> = Result<T, String>;

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("install") => install(),
        _ => {
            eprintln!("usage: cargo xtask install");
            exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("xtask: {e}");
        exit(1);
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap().to_path_buf()
}

fn bin_name() -> String {
    format!("ike-grid{}", env::consts::EXE_SUFFIX)
}

fn install() -> Res<()> {
    let root = root();
    cargo(&root, &["build", "--release", "--offline"])?;
    cargo(&root, &["test", "--release", "--offline", "--quiet"])?;

    let built = root.join("target").join("release").join(bin_name());
    if !built.is_file() {
        return Err(format!("build output missing: {}", built.display()));
    }

    let targets = path_targets(&built)?;
    for t in &targets {
        replace_binary(&built, t)?;
        let v = Command::new(t)
            .arg("--version")
            .output()
            .map_err(|e| format!("running {}: {e}", t.display()))?;
        println!("binary  {}  ({})", t.display(), String::from_utf8_lossy(&v.stdout).trim());
    }

    let skill_src = root.join("skill").join("ike_grid");
    let skill_dst = claude_dir()?.join("skills").join("ike_grid");
    mirror(&skill_src, &skill_dst)?;
    println!("skill   {}", skill_dst.display());
    Ok(())
}

fn cargo(root: &Path, args: &[&str]) -> Res<()> {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = Command::new(cargo)
        .args(args)
        .current_dir(root)
        .status()
        .map_err(|e| format!("cargo {}: {e}", args.join(" ")))?;
    if status.success() { Ok(()) } else { Err(format!("cargo {} failed", args.join(" "))) }
}

/// Every distinct `ike-grid` on PATH. None found: `$CARGO_HOME/bin` (or `~/.cargo/bin`).
fn path_targets(built: &Path) -> Res<Vec<PathBuf>> {
    let name = bin_name();
    let built = fs::canonicalize(built).ok();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for dir in env::split_paths(&env::var_os("PATH").unwrap_or_default()) {
        let p = dir.join(&name);
        if !p.is_file() {
            continue;
        }
        let canon = fs::canonicalize(&p).unwrap_or_else(|_| p.clone());
        if Some(&canon) == built.as_ref() || !seen.insert(canon) {
            continue;
        }
        out.push(p);
    }
    if out.is_empty() {
        let cargo_home = match env::var_os("CARGO_HOME") {
            Some(h) => PathBuf::from(h),
            None => home()?.join(".cargo"),
        };
        let bin = cargo_home.join("bin");
        fs::create_dir_all(&bin).map_err(|e| format!("{}: {e}", bin.display()))?;
        eprintln!("xtask: no ike-grid on PATH; installing to {} (add it to PATH)", bin.display());
        out.push(bin.join(name));
    }
    Ok(out)
}

/// Copy over `dst`. Windows can't overwrite a running exe but can rename it,
/// so on failure move the old one aside to `<name>.old` and copy again.
fn replace_binary(src: &Path, dst: &Path) -> Res<()> {
    let mut old = dst.as_os_str().to_owned();
    old.push(".old");
    let old = PathBuf::from(old);
    let _ = fs::remove_file(&old); // left from an earlier run, if no longer in use
    if fs::copy(src, dst).is_ok() {
        return Ok(());
    }
    fs::rename(dst, &old).map_err(|e| format!("{} is in use and can't be moved: {e}", dst.display()))?;
    fs::copy(src, dst).map_err(|e| format!("copy to {}: {e}", dst.display()))?;
    eprintln!("xtask: {} was running; old copy left at {}", dst.display(), old.display());
    Ok(())
}

fn home() -> Res<PathBuf> {
    env::var_os("HOME")
        .or_else(|| env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| "neither HOME nor USERPROFILE is set".into())
}

fn claude_dir() -> Res<PathBuf> {
    match env::var_os("CLAUDE_CONFIG_DIR") {
        Some(d) => Ok(PathBuf::from(d)),
        None => Ok(home()?.join(".claude")),
    }
}

/// Replace `dst` with an exact copy of `src`, so files removed from the repo go too.
fn mirror(src: &Path, dst: &Path) -> Res<()> {
    if dst.exists() {
        fs::remove_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    }
    copy_dir(src, dst)
}

fn copy_dir(src: &Path, dst: &Path) -> Res<()> {
    fs::create_dir_all(dst).map_err(|e| format!("{}: {e}", dst.display()))?;
    for entry in fs::read_dir(src).map_err(|e| format!("{}: {e}", src.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        let (from, to) = (entry.path(), dst.join(entry.file_name()));
        if from.is_dir() {
            copy_dir(&from, &to)?;
        } else {
            fs::copy(&from, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        }
    }
    Ok(())
}
