//! Installing: registering with the Claude desktop app, and a self-test that proves this computer can edit.

use crate::model::{Clip, Project, Transition, TransitionKind};
use crate::render::{Encoder, Export, export};
use crate::{ff, look, media};
use anyhow::{Context, Result, bail};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

const NAME: &str = "actioncut";

/// Where a person's videos are, and where projects are kept unless told otherwise.
pub fn default_folders() -> Result<(PathBuf, PathBuf)> {
    let videos = dirs::video_dir().or_else(|| dirs::home_dir().map(|h| h.join("Videos"))).context("no home folder was found")?;
    let projects = videos.join("ActionCut");
    Ok((videos, projects))
}

/// Every place the Claude app may keep its settings. The Windows Store build has its own copy.
fn claude_folders() -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = dirs::config_dir().map(|d| d.join("Claude")).into_iter().collect();
    if let Some(packages) = dirs::data_local_dir().filter(|_| cfg!(windows)).map(|d| d.join("Packages")) {
        for e in std::fs::read_dir(packages).into_iter().flatten().flatten() {
            if e.file_name().to_string_lossy().starts_with("Claude_") {
                found.push(e.path().join("LocalCache/Roaming/Claude"));
            }
        }
    }
    found.retain(|d| d.is_dir());
    found
}

/// Adds or removes ActionCut in one settings file, leaving everything else as it was. Returns whether it changed.
pub fn edit_config(file: &Path, server: Option<Value>) -> Result<bool> {
    let text = match std::fs::read_to_string(file) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    let body = text.trim_start_matches('\u{feff}').trim();
    let before: Value = if body.is_empty() { json!({}) } else { serde_json::from_str(body).with_context(|| format!("{} is not valid JSON, so it was left alone", file.display()))? };
    let mut after = before.clone();
    let root = after.as_object_mut().with_context(|| format!("{} is not a settings file", file.display()))?;
    match server {
        Some(s) => {
            let list = root.entry("mcpServers").or_insert_with(|| json!({}));
            list.as_object_mut().with_context(|| format!("mcpServers in {} is not a list of servers", file.display()))?.insert(NAME.into(), s);
        }
        None => {
            if let Some(list) = root.get_mut("mcpServers").and_then(Value::as_object_mut) {
                list.shift_remove(NAME);
            }
        }
    }
    if after == before {
        return Ok(false);
    }
    if !text.is_empty() {
        std::fs::write(file.with_extension("json.actioncut-backup"), &text)?;
    }
    let tmp = file.with_extension("json.actioncut-tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&after)?)?;
    std::fs::rename(&tmp, file)?;
    Ok(true)
}

pub fn connect(on: bool) -> Result<()> {
    let exe = dunce::canonicalize(std::env::current_exe()?)?;
    let folders = claude_folders();
    if folders.is_empty() {
        if on {
            bail!("Không tìm thấy ứng dụng Claude trên máy này. Hãy cài Claude, mở một lần, rồi chạy lại bước này.");
        }
        return Ok(());
    }
    for f in folders {
        let file = f.join("claude_desktop_config.json");
        let changed = edit_config(&file, on.then(|| json!({"command": exe, "args": ["mcp"]})))?;
        println!("{}: {}", if changed { "Đã cập nhật" } else { "Không cần đổi" }, file.display());
    }
    if on {
        println!("\nĐã kết nối. Hãy thoát hẳn Claude (cả biểu tượng ở khay hệ thống) rồi mở lại.");
    }
    Ok(())
}

/// Makes a small clip, edits it and reads the result back: everything a real edit needs.
pub fn selftest() -> Result<()> {
    println!("ActionCut {}", env!("CARGO_PKG_VERSION"));
    println!("FFmpeg: {}", ff::ffmpeg_path()?.display());
    let dir = std::env::temp_dir().join(format!("actioncut thử {}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    let result = (|| -> Result<()> {
        let source = dir.join("nguồn.mp4");
        let mut c = ff::ffmpeg()?;
        c.args(["-y", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=60:d=2", "-f", "lavfi", "-i", "sine=f=440:d=2"]);
        c.args(["-c:v", "libx265", "-preset", "ultrafast", "-x265-params", "log-level=error", "-pix_fmt", "yuv420p10le", "-c:a", "aac"]).arg(&source);
        ff::run(c, "tạo clip thử")?;
        println!("[1/3] Giải mã và nén video 10-bit: được");
        let clip = |id: u32| -> Result<Clip> { Ok(serde_json::from_value(json!({"id": id, "file": source, "start": 0.0, "end": 1.5}))?) };
        let mut p = Project::new("thử", 1280, 720, (30, 1));
        p.clips = vec![clip(1)?, clip(2)?];
        p.clips[1].transition = Some(Transition { kind: TransitionKind::Dissolve, duration: 0.5 });
        look::of_project(&p, &[0.5, 1.2], Default::default())?;
        println!("[2/3] Ghép hình và xem thử: được");
        let out = dir.join("kết quả.mp4");
        export(&p, &Export { draft: false, encoder: Encoder::X264 }, &out, &Default::default(), &Default::default())?;
        let done = media::probe(&out)?;
        if (done.duration - 2.5).abs() > 0.05 || !done.has_audio {
            bail!("video xuất ra không đúng: dài {:.2}s", done.duration);
        }
        println!("[3/3] Xuất video có tiếng: được");
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&dir);
    result?;
    println!("\nActionCut chạy tốt trên máy này.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_settings_survive_connecting_and_disconnecting() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("claude_desktop_config.json");
        let first = "\u{feff}{\"zeta\": 1, \"mcpServers\": {\"other\": {\"command\": \"x\"}}, \"alpha\": {\"b\": [1, 2]}}";
        std::fs::write(&f, first).unwrap();
        assert!(edit_config(&f, Some(json!({"command": "c"}))).unwrap());
        assert!(!edit_config(&f, Some(json!({"command": "c"}))).unwrap());
        let read = || serde_json::from_str::<Value>(&std::fs::read_to_string(&f).unwrap()).unwrap();
        assert_eq!(read()["mcpServers"], json!({"other": {"command": "x"}, "actioncut": {"command": "c"}}));
        assert!(edit_config(&f, None).unwrap());
        assert_eq!(read(), serde_json::from_str::<Value>(first.trim_start_matches('\u{feff}')).unwrap());

        std::fs::write(&f, "{ broken").unwrap();
        assert!(edit_config(&f, Some(json!({}))).is_err());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "{ broken");
    }

    #[test]
    fn a_missing_settings_file_is_created() {
        let dir = tempfile::tempdir().unwrap();
        let f = dir.path().join("claude_desktop_config.json");
        assert!(!edit_config(&f, None).unwrap());
        assert!(edit_config(&f, Some(json!({"command": "c"}))).unwrap() && f.is_file());
    }
}
