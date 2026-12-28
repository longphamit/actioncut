//! Locating and running FFmpeg. FFmpeg is the only external program: it decodes and encodes, and
//! everything between (grading, compositing, text, mixing) is done by this crate.

use anyhow::{Context, Result, anyhow, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::OnceLock;

fn exe(name: &str) -> String {
    if cfg!(windows) { format!("{name}.exe") } else { name.to_string() }
}

/// Desktop apps start MCP servers with a short PATH, so the usual install folders are searched too.
fn find(name: &str) -> Option<PathBuf> {
    let file = exe(name);
    let mut folders: Vec<PathBuf> = Vec::new();
    if let Some(dir) = std::env::var_os("ACTIONCUT_FFMPEG_DIR") {
        folders.push(dir.into());
    }
    if let Some(dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
        folders.push(dir);
    }
    if let Some(path) = std::env::var_os("PATH") {
        folders.extend(std::env::split_paths(&path));
    }
    if cfg!(windows) {
        if let Some(local) = dirs::data_local_dir() {
            folders.push(local.join("Microsoft/WinGet/Links"));
        }
        folders.push("C:/ffmpeg/bin".into());
        folders.push("C:/ProgramData/chocolatey/bin".into());
        folders.push("C:/Program Files/Shotcut".into());
    } else {
        for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin", "/Applications/Shotcut.app/Contents/MacOS"] {
            folders.push(dir.into());
        }
    }
    folders.into_iter().map(|d| d.join(&file)).find(|p| p.is_file())
}

fn tool(name: &'static str, cell: &'static OnceLock<Option<PathBuf>>) -> Result<PathBuf> {
    cell.get_or_init(|| find(name)).clone().ok_or_else(|| {
        anyhow!(
            "{name} was not found. Install FFmpeg (Windows: `winget install Gyan.FFmpeg`, macOS: `brew install ffmpeg`), \
             or set ACTIONCUT_FFMPEG_DIR to the folder that holds it, then restart."
        )
    })
}

pub fn ffmpeg_path() -> Result<PathBuf> {
    static CELL: OnceLock<Option<PathBuf>> = OnceLock::new();
    tool("ffmpeg", &CELL)
}

pub fn ffprobe_path() -> Result<PathBuf> {
    static CELL: OnceLock<Option<PathBuf>> = OnceLock::new();
    tool("ffprobe", &CELL)
}

fn command(path: PathBuf) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    c
}

pub fn ffmpeg() -> Result<Command> {
    let mut c = command(ffmpeg_path()?);
    c.args(["-hide_banner", "-nostdin", "-loglevel", "error"]);
    Ok(c)
}

pub fn ffprobe() -> Result<Command> {
    let mut c = command(ffprobe_path()?);
    c.args(["-hide_banner", "-loglevel", "error"]);
    Ok(c)
}

/// Runs a command to its end and returns stdout; stderr becomes the error text.
pub fn run(mut c: Command, what: &str) -> Result<Vec<u8>> {
    let out = c.output().with_context(|| format!("could not start: {what}"))?;
    if !out.status.success() {
        bail!("{what} failed: {}", tail(&String::from_utf8_lossy(&out.stderr)));
    }
    Ok(out.stdout)
}

pub fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(4)..].join(" | ")
}
