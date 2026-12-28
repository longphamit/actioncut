//! Probing source files and finding the camera's own low-resolution proxies.

use crate::ff;
use anyhow::{Context, Result, bail};
use serde::Serialize;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::SystemTime;

pub const VIDEO_EXT: &[&str] = &["mp4", "mov", "m4v", "mkv", "webm", "avi", "mts", "lrf"];
pub const AUDIO_EXT: &[&str] = &["mp3", "wav", "m4a", "aac", "flac", "ogg", "opus"];

#[derive(Clone, Debug, Serialize, Default)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub duration: f64,
    /// Display size, after the rotation flag.
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub bit_depth: u32,
    pub color_transfer: String,
    #[serde(skip)]
    pub matrix_known: bool,
    pub has_video: bool,
    pub has_audio: bool,
    /// The camera's LRF file next to the original, when it covers the same picture.
    pub proxy: Option<PathBuf>,
}

pub fn has_ext(path: &Path, list: &[&str]) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| list.contains(&e.to_ascii_lowercase().as_str()))
}

fn ratio(text: &str) -> f64 {
    match text.split_once('/') {
        Some((a, b)) => {
            let (a, b): (f64, f64) = (a.parse().unwrap_or(0.0), b.parse().unwrap_or(0.0));
            if b > 0.0 { a / b } else { 0.0 }
        }
        None => text.parse().unwrap_or(0.0),
    }
}

fn probe_file(path: &Path) -> Result<MediaInfo> {
    let mut c = ff::ffprobe()?;
    c.args(["-of", "json", "-show_streams", "-show_format"]).arg(path);
    let raw = ff::run(c, &format!("reading {}", path.display()))?;
    let json: serde_json::Value = serde_json::from_slice(&raw).context("ffprobe gave no JSON")?;
    let mut info = MediaInfo { path: path.to_path_buf(), ..Default::default() };
    let number = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    info.duration = number(&json["format"]["duration"]);
    for s in json["streams"].as_array().into_iter().flatten() {
        match s["codec_type"].as_str() {
            Some("audio") => info.has_audio = true,
            // DJI files carry an MJPEG thumbnail as a second video stream; only the first one is the picture.
            Some("video") if !info.has_video && s["disposition"]["attached_pic"].as_i64() != Some(1) => {
                info.has_video = true;
                let (mut w, mut h) = (s["width"].as_u64().unwrap_or(0) as u32, s["height"].as_u64().unwrap_or(0) as u32);
                let turn = s["side_data_list"].as_array().into_iter().flatten().find_map(|d| d["rotation"].as_f64());
                if turn.is_some_and(|r| (r.abs() as i64) % 180 == 90) {
                    std::mem::swap(&mut w, &mut h);
                }
                (info.width, info.height) = (w, h);
                info.fps = ratio(s["avg_frame_rate"].as_str().unwrap_or("0"));
                info.codec = s["codec_name"].as_str().unwrap_or("").into();
                info.color_transfer = s["color_transfer"].as_str().unwrap_or("unknown").into();
                info.matrix_known = s["color_space"].as_str().is_some_and(|m| m != "unknown");
                let pix = s["pix_fmt"].as_str().unwrap_or("");
                info.bit_depth = if pix.contains("10") { 10 } else if pix.contains("12") { 12 } else { 8 };
                let d = number(&s["duration"]);
                if d > 0.0 {
                    info.duration = d;
                }
            }
            _ => {}
        }
    }
    if !info.has_video && !info.has_audio {
        bail!("{} has no video or audio", path.display());
    }
    Ok(info)
}

/// The LRF file DJI cameras write beside each MP4: same name, same length, small H.264 picture.
fn find_proxy(info: &MediaInfo) -> Option<PathBuf> {
    if !info.has_video || has_ext(&info.path, &["lrf"]) {
        return None;
    }
    let path = ["LRF", "lrf"].iter().map(|e| info.path.with_extension(e)).find(|p| p.is_file())?;
    let p = probe_file(&path).ok()?;
    let same_shape = (p.width as f64 * info.height as f64 / (p.height.max(1) as f64 * info.width.max(1) as f64) - 1.0).abs() < 0.02;
    (p.has_video && same_shape && (p.duration - info.duration).abs() < 0.5).then_some(path)
}

type Cache = Mutex<HashMap<PathBuf, (SystemTime, MediaInfo)>>;

pub fn probe(path: &Path) -> Result<MediaInfo> {
    static CACHE: OnceLock<Cache> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    let stamp = std::fs::metadata(path).with_context(|| format!("{} not found", path.display()))?.modified()?;
    if let Some((t, info)) = cache.lock().unwrap().get(path)
        && *t == stamp
    {
        return Ok(info.clone());
    }
    let mut info = probe_file(path)?;
    info.proxy = find_proxy(&info);
    cache.lock().unwrap().insert(path.to_path_buf(), (stamp, info.clone()));
    Ok(info)
}

/// Media files in a folder (DJI cards nest them one or two levels down).
pub fn scan(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) -> Result<()> {
    let mut entries: Vec<PathBuf> =
        std::fs::read_dir(dir).with_context(|| format!("cannot open {}", dir.display()))?.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        let hidden = p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with('.'));
        if hidden {
            continue;
        }
        if p.is_dir() {
            if depth > 0 {
                let _ = scan(&p, depth - 1, out);
            }
        } else if (has_ext(&p, VIDEO_EXT) && !has_ext(&p, &["lrf"])) || has_ext(&p, AUDIO_EXT) {
            out.push(p);
        }
    }
    Ok(())
}
