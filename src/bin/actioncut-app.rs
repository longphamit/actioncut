#![windows_subsystem = "windows"]
//! Opens the window. Graphics drivers differ: some fail or crash with one graphics system and work
//! with another. So the window runs in a child process, and if that ends before it has drawn anything,
//! the next graphics system is tried. When none works, the person gets the reason.

use anyhow::{Context, Result, bail};
use std::fs::File;
use std::path::PathBuf;
use std::process::{Command, ExitCode};
use std::time::{Duration, Instant};

const RENDERER: &str = "ACTIONCUT_RENDERER";
const READY: &str = "ACTIONCUT_READY";

fn main() -> ExitCode {
    if let Some(renderer) = std::env::var_os(RENDERER) {
        return match window(&renderer.to_string_lossy()) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e:#}");
                ExitCode::FAILURE
            }
        };
    }
    // A Mac always has Metal. The program that Finder started must own the window itself, or the
    // Dock shows one icon that never finishes opening and a second one for the child.
    let opened = if cfg!(target_os = "macos") { window("auto") } else { open() };
    if let Err(e) = opened {
        rfd::MessageDialog::new()
            .set_level(rfd::MessageLevel::Error)
            .set_title("ActionCut")
            .set_description(format!("Không mở được cửa sổ ActionCut.\n\n{e:#}"))
            .show();
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn window(renderer: &str) -> Result<()> {
    log::set_logger(&Stderr).map(|_| log::set_max_level(log::LevelFilter::Info)).ok();
    let mut args = std::env::args_os().skip(1);
    let (videos, projects) = actioncut::setup::default_folders()?;
    // Folders can be given for testing: VIDEOS PROJECTS
    let videos = args.next().map_or(videos, Into::into);
    let projects = args.next().map_or(projects, Into::into);
    actioncut::app::run(projects, videos, renderer == "glow", std::env::var_os(READY).map(PathBuf::from))
}

fn open() -> Result<()> {
    let dir = dirs::config_dir().context("không tìm thấy thư mục cấu hình")?.join("ActionCut");
    std::fs::create_dir_all(&dir).with_context(|| format!("không tạo được {}", dir.display()))?;
    let ready = dir.join(format!("ready-{}", std::process::id()));
    let log = dir.join("window.log");
    let exe = std::env::current_exe()?;
    // Vulkan comes last on Windows: older Intel drivers crash in it as soon as a window opens.
    let ways: &[&str] = if cfg!(windows) { &["dx12", "glow", "vulkan"] } else { &["auto", "glow"] };
    let mut reasons = vec![];
    for (n, way) in ways.iter().enumerate() {
        let part = dir.join(format!("window-{way}.log"));
        let err = File::create(&part).with_context(|| format!("không ghi được {}", part.display()))?;
        let mut c = Command::new(&exe);
        c.args(std::env::args_os().skip(1)).env(RENDERER, way).env(READY, &ready).env("RUST_BACKTRACE", "1").stderr(err);
        if cfg!(windows) && *way != "glow" {
            c.env("WGPU_BACKEND", way);
        }
        let mut child = c.spawn().context("không chạy được actioncut-app")?;
        let started = Instant::now();
        let status = loop {
            if let Some(s) = child.try_wait()? {
                break Some(s);
            }
            if ready.exists() {
                break Some(child.wait()?);
            }
            // The first start can be slow while antivirus software reads the files.
            if started.elapsed() > Duration::from_secs(45) {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let opened = ready.exists();
        // Some drivers crash while the window is being taken down; nothing is lost by then.
        let closed = std::fs::read_to_string(&ready).is_ok_and(|t| t == actioncut::app::CLOSED);
        let _ = std::fs::remove_file(&ready);
        let text = std::fs::read_to_string(&part).unwrap_or_default();
        let _ = std::fs::rename(&part, &log);
        match status {
            Some(s) if s.success() || closed => return Ok(()),
            Some(s) if opened => bail!("ActionCut vừa bị tắt đột ngột ({s}). Các thay đổi đã lưu vẫn còn.\n{}\n\nChi tiết: {}", tail(&text), log.display()),
            Some(s) => reasons.push(format!("{way}: {s}. {}", tail(&text))),
            None => reasons.push(format!("{way}: không phản hồi. {}", tail(&text))),
        }
        if n + 1 == ways.len() {
            let all = reasons.join("\n");
            let _ = std::fs::write(&log, &all);
            bail!("{all}\n\nHãy cập nhật driver card màn hình rồi thử lại. Chi tiết: {}", log.display());
        }
    }
    Ok(())
}

/// The lines that say what went wrong, without the backtrace.
fn tail(text: &str) -> String {
    let lines: Vec<&str> = text.lines().take_while(|l| !l.starts_with("stack backtrace")).filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(3)..].join("\n").chars().take(600).collect()
}

struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, m: &log::Metadata) -> bool {
        // Graphics libraries report every small step at the info level.
        m.level() <= log::Level::Warn || m.target().starts_with("egui_wgpu") || m.target().starts_with("eframe")
    }
    fn log(&self, r: &log::Record) {
        if self.enabled(r.metadata()) {
            eprintln!("{} {}: {}", r.level(), r.target(), r.args());
        }
    }
    fn flush(&self) {}
}
