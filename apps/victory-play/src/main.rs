//! `victory-play`: a double-click launcher for `victory.exe`.
//!
//! It does what `scripts/play.ps1` does (the same `VICTORY_...` settings), but
//! as a program of the Windows subsystem: no console window opens, `victory.exe`
//! is started hidden, and everything it prints goes to a log file in
//! `%LOCALAPPDATA%\victory\logs`. Errors are shown in a message box.
//!
//! Which game to start, in this order:
//!   1. a path given as an argument (drag the title's executable onto this one),
//!   2. `exe = '<path>'` in `victory-play.toml`, next to this program (or in the
//!      repository root).
//!
//! `victory-play.toml` may also hold `safe = true` and `raytracing = true`
//! (the `-Safe` and `-RayTracing` of play.ps1). The same two words work as
//! arguments: `--safe`, `--raytracing`.
#![windows_subsystem = "windows"]

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

/// What scripts/play.ps1 sets in every mode.
const COMMON: &[(&str, &str)] = &[
    ("VICTORY_TEXTURE_NO_WAIT", "1"),
    ("VICTORY_RELAY", "2"),
    ("VICTORY_WIDE_BACK", "1"),
    ("VICTORY_CARD_REHASH_RUNS", "1"),
    ("VICTORY_JOIN_COPIES", "1"),
    ("VICTORY_INDIRECT_WINDOW", "1"),
    ("VICTORY_RELAY_COPY", "1"),
    ("VICTORY_CARD_STEPS", "2"),
    ("VICTORY_INDIRECT_BATCH", "2"),
    ("VICTORY_MAP_THREADS", "1"),
    ("VICTORY_TITLE_PRIORITIES", "0"),
    ("VICTORY_CARD_AWAKE", "1"),
    ("VICTORY_SHOW_AFTER", "1"),
    ("VICTORY_AMBIENT", "0.8"),
    ("VICTORY_D3D12_DRED", "light"),
    ("VICTORY_SKIP_PIPELINES", "none"),
];
/// play.ps1 `-Safe`: without the newer, faster ways.
const SAFE: &[(&str, &str)] = &[("VICTORY_UNDER_WIDE", "0"), ("VICTORY_LAND_ECHO", "0")];
/// play.ps1 without `-Safe`.
const FAST: &[(&str, &str)] = &[
    ("VICTORY_THIN", "1"),
    ("VICTORY_JOIN_PARTS", "8"),
    ("VICTORY_UPLOAD_AHEAD", "1"),
];
/// play.ps1 `-RayTracing`.
const RAY_TRACING: &[(&str, &str)] = &[("VICTORY_BVH_BUILDER", "1")];
/// Where the user's files are: kept when the other settings are cleared.
const PATH_VARS: &[&str] = &[
    "VICTORY_CONFIG",
    "VICTORY_GAME_DIR",
    "VICTORY_CACHE_DIR",
    "VICTORY_DATA_DIR",
];

#[derive(Default)]
struct Opts {
    exe: Option<PathBuf>,
    safe: bool,
    ray_tracing: bool,
}

fn main() {
    if let Err(e) = run() {
        message("VIctory", &e);
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    let me = std::env::current_exe().map_err(|e| format!("Cannot find this program: {e}"))?;
    let dir = me
        .parent()
        .ok_or("Cannot find this program's folder.")?
        .to_path_buf();
    let victory = dir.join("victory.exe");
    if !victory.is_file() {
        return Err(format!(
            "victory.exe is missing. It has to be in the same folder as victory-play.exe:\n{}",
            victory.display()
        ));
    }
    // The repository root if we run from inside it (victory.toml is looked for
    // in the working directory), else this folder.
    let root = dir
        .ancestors()
        .find(|d| d.join(".victory-root").is_file())
        .unwrap_or(dir.as_path())
        .to_path_buf();

    let mut opts = Opts::default();
    for settings in [root.join("victory-play.toml"), dir.join("victory-play.toml")] {
        if let Ok(text) = fs::read_to_string(&settings) {
            parse_settings(&text, &mut opts);
        }
    }
    for arg in std::env::args().skip(1) {
        match arg.to_ascii_lowercase().trim_start_matches('-') {
            "safe" => opts.safe = true,
            "raytracing" => opts.ray_tracing = true,
            _ => opts.exe = Some(PathBuf::from(arg)),
        }
    }
    let exe = opts.exe.ok_or(
        "No game chosen.\n\nDrag the game's executable onto victory-play.exe, or create \
         victory-play.toml next to it with this line:\n\nexe = 'D:\\path\\to\\the\\game.exe'",
    )?;
    let exe = std::path::absolute(&exe).map_err(|e| format!("Bad path {}: {e}", exe.display()))?;
    if !exe.is_file() {
        return Err(format!("The game's executable does not exist:\n{}", exe.display()));
    }

    let log_path = new_log_path()?;
    let log = File::create(&log_path).map_err(|e| format!("Cannot write {}: {e}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|e| format!("Cannot write {}: {e}", log_path.display()))?;

    let mut cmd = Command::new(&victory);
    cmd.arg("run")
        .arg(&exe)
        .arg("--execute")
        .current_dir(&root)
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(log_err));
    // Other settings left over in this environment go; where the files are stays.
    for (key, _) in std::env::vars_os() {
        let name = key.to_string_lossy();
        if name.starts_with("VICTORY_") && !PATH_VARS.contains(&&*name) {
            cmd.env_remove(&key);
        }
    }
    let mode = if opts.safe { SAFE } else { FAST };
    let ray = if opts.ray_tracing { RAY_TRACING } else { &[] };
    for (k, v) in COMMON.iter().chain(mode).chain(ray) {
        cmd.env(k, v);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let status = cmd
        .status()
        .map_err(|e| format!("Cannot start {}: {e}", victory.display()))?;
    if !status.success() {
        return Err(format!(
            "The game stopped with an error ({status}).\n\nThe log is here:\n{}",
            log_path.display()
        ));
    }
    Ok(())
}

/// `key = value` lines: `exe`, `safe`, `raytracing`. Quotes around the value
/// are dropped (use single quotes for paths: no escapes).
fn parse_settings(text: &str, opts: &mut Opts) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let value = value.trim().trim_matches(|c| c == '\'' || c == '"');
        match key.trim() {
            "exe" if !value.is_empty() => opts.exe = Some(PathBuf::from(value)),
            "safe" => opts.safe = value == "true",
            "raytracing" => opts.ray_tracing = value == "true",
            _ => {}
        }
    }
}

/// `%LOCALAPPDATA%\victory\logs\play-<seconds since 1970>.log`.
fn new_log_path() -> Result<PathBuf, String> {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .ok_or("LOCALAPPDATA is not set.")?;
    let dir: PathBuf = base.join("victory").join("logs");
    fs::create_dir_all(&dir).map_err(|e| format!("Cannot create {}: {e}", dir.display()))?;
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    Ok(dir.join(format!("play-{secs}.log")))
}

#[cfg(windows)]
fn message(title: &str, text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
    let (text, title) = (wide(text), wide(title));
    // SAFETY: both strings are NUL-terminated and outlive the call; no owner window.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(not(windows))]
fn message(title: &str, text: &str) {
    eprintln!("{title}: {text}");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_file_is_read() {
        let mut o = Opts::default();
        parse_settings(
            "# comment\nexe = 'D:\\games\\a#b\\game.exe'\nsafe = true\nraytracing = false\n",
            &mut o,
        );
        assert_eq!(o.exe.unwrap(), PathBuf::from("D:\\games\\a#b\\game.exe"));
        assert!(o.safe);
        assert!(!o.ray_tracing);
    }
}
