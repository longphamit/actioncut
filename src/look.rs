//! What an agent looks at: contact sheets of footage or of the edit, and a per-second reading of a
//! long clip that says where something happens.

use crate::ff;
use crate::media::{self, MediaInfo};
use crate::model::{Place, Project};
use crate::render::{Renderer, to_rgb8};
use crate::text::{Style, Typesetter};
use anyhow::{Result, bail};
use rayon::prelude::*;
use std::io::Read;
use std::path::Path;

/// Tiles 16-bit pictures into one JPEG, each with its time in a strip above it, clear of any title.
fn sheet(tiles: &[(String, Vec<u16>)], w: usize, h: usize, columns: usize) -> Result<Vec<u8>> {
    let columns = columns.clamp(1, tiles.len().max(1));
    let rows = tiles.len().div_ceil(columns);
    let gap = 4;
    let strip = 26;
    let (sw, sh) = (columns * (w + gap) - gap, rows * (h + strip + gap) - gap);
    let mut all = vec![20u8; sw * sh * 3];
    let mut setter = Typesetter::shared();
    for (i, (label, px)) in tiles.iter().enumerate() {
        let mut bar = vec![20 * 257u16; w * strip * 3];
        let style = Style {
            text: label,
            place: Place::Center,
            size: 18.0,
            color: [255, 230, 80],
            bold: true,
            background: false,
            font: None,
        };
        setter.draw(&style, w as u32, strip as u32).blend(&mut bar, w, 1.0);
        let (x, y) = ((i % columns) * (w + gap), (i / columns) * (h + strip + gap));
        for (r, line) in [to_rgb8(&bar), to_rgb8(px)].concat().chunks_exact(w * 3).enumerate() {
            all[((y + r) * sw + x) * 3..][..w * 3].copy_from_slice(line);
        }
    }
    let mut jpg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, 82).encode(&all, sw as u32, sh as u32, image::ExtendedColorType::Rgb8)?;
    Ok(jpg)
}

/// One small 8-bit RGB picture of a source file; returns its height.
pub fn thumbnail(info: &MediaInfo, t: f64, w: usize) -> Result<(usize, Vec<u8>)> {
    let h = ((w as f64 * info.height as f64 / info.width.max(1) as f64 / 2.0).round() as usize).max(1) * 2;
    let mut c = ff::ffmpeg()?;
    c.args(["-ss", &format!("{t:.3}"), "-i"]).arg(info.proxy.as_deref().unwrap_or(&info.path));
    c.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &format!("scale={w}:{h}:flags=area,format=rgb24"), "-f", "rawvideo", "-"]);
    let raw = ff::run(c, "reading a picture")?;
    if raw.len() != w * h * 3 {
        bail!("there is no picture at {t:.2}s");
    }
    Ok((h, raw))
}

fn grid(count: usize, wide: bool) -> (usize, usize) {
    // (columns, tile width): big enough to judge a shot, small enough for one image.
    match (count, wide) {
        (1, true) => (1, 1280),
        (1, false) => (1, 720),
        (2..=4, true) => (2, 720),
        (2..=4, false) => (4, 360),
        (5..=9, true) => (3, 480),
        (_, true) => (4, 384),
        _ => (6, 240),
    }
}

/// Evenly spaced times inside a range, each in the middle of its own share.
pub fn spread(from: f64, to: f64, count: usize) -> Vec<f64> {
    (0..count).map(|i| from + (to - from) * (i as f64 + 0.5) / count as f64).collect()
}

pub fn of_media(info: &MediaInfo, times: &[f64]) -> Result<Vec<u8>> {
    if !info.has_video {
        bail!("{} has no picture", info.path.display());
    }
    let (columns, w) = grid(times.len(), info.width >= info.height);
    let h = ((w as f64 * info.height as f64 / info.width as f64 / 2.0).round() as usize) * 2;
    let file = info.proxy.as_deref().unwrap_or(&info.path);
    let matrix = if info.matrix_known { "" } else { ":in_color_matrix=bt709" };
    let one = |t: &f64| -> Result<(String, Vec<u16>)> {
        let mut c = ff::ffmpeg()?;
        c.args(["-ss", &format!("{t:.3}"), "-i"]).arg(file);
        c.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &format!("scale={w}:{h}:flags=bicubic{matrix}:out_range=pc,format=rgb48le")]);
        c.args(["-f", "rawvideo", "-"]);
        let raw = ff::run(c, "reading a picture")?;
        if raw.len() != w * h * 6 {
            bail!("there is no picture at {t:.2}s");
        }
        Ok((format!("{t:.1}s"), bytemuck::pod_collect_to_vec(&raw)))
    };
    // Each of these opens a decoder; a few at a time keeps 4K files from filling memory.
    let pool = rayon::ThreadPoolBuilder::new().num_threads(4).build()?;
    let tiles = pool.install(|| times.par_iter().map(one).collect::<Result<Vec<_>>>())?;
    sheet(&tiles, w, h, columns)
}

pub fn of_project(p: &Project, times: &[f64]) -> Result<Vec<u8>> {
    let (columns, tile) = grid(times.len(), p.width >= p.height);
    let short = (tile as f64 * (p.height as f64 / p.width as f64).min(1.0)) as u32;
    let mut order: Vec<f64> = times.to_vec();
    order.sort_by(f64::total_cmp);
    let mut r = Renderer::new(p, Some(short), true)?;
    let tiles = order.iter().map(|t| Ok((format!("{t:.1}s"), r.frame(p.frames(*t))?))).collect::<Result<Vec<_>>>()?;
    sheet(&tiles, r.w, r.h, columns)
}

#[derive(Default, Clone)]
pub struct Second {
    pub t: f64,
    /// Average change between pictures, 0 to 255.
    pub motion: f32,
    pub brightness: f32,
    /// Loudness of this second, dBFS; -90 is silence.
    pub sound_db: f32,
}

pub struct Highlight {
    pub start: f64,
    pub end: f64,
    pub score: f32,
}

pub struct Analysis {
    pub duration: f64,
    /// Hard cuts inside the file; empty for a normal camera recording.
    pub cuts: Vec<f64>,
    pub seconds: Vec<Second>,
    pub highlights: Vec<Highlight>,
}

/// Hue, saturation and value on OpenCV's 8-bit scale (hue 0 to 180), which the cut threshold is tuned for.
fn hsv(r: u8, g: u8, b: u8) -> [i32; 3] {
    let (rf, gf, bf) = (r as f32, g as f32, b as f32);
    let v = rf.max(gf).max(bf);
    let d = v - rf.min(gf).min(bf);
    if d == 0.0 {
        return [0, 0, v as i32];
    }
    let h = if v == rf { (gf - bf) / d } else if v == gf { 2.0 + (bf - rf) / d } else { 4.0 + (rf - gf) / d } * 30.0;
    [if h < 0.0 { h + 180.0 } else { h } as i32, (d / v * 255.0) as i32, v as i32]
}

/// The cut test is PySceneDetect's ContentDetector (BSD-3-Clause, see NOTICE), written anew in Rust.
pub fn analyze(info: &MediaInfo, from: f64, to: f64) -> Result<Analysis> {
    const W: usize = 160;
    const H: usize = 90;
    const CUT: f32 = 27.0;
    const RATE: f64 = 15.0;
    let count = ((to - from).ceil() as usize).max(1);
    let mut seconds: Vec<Second> =
        (0..count).map(|i| Second { t: from + i as f64, sound_db: -90.0, ..Default::default() }).collect();
    let mut cuts = Vec::new();
    if info.has_video {
        let file = info.proxy.as_deref().unwrap_or(&info.path);
        let mut c = ff::ffmpeg()?;
        c.args(["-hwaccel", "auto", "-ss", &format!("{from:.3}"), "-t", &format!("{:.3}", to - from), "-i"]).arg(file);
        c.args(["-map", "0:v:0", "-vf", &format!("fps={RATE},scale={W}:{H}:flags=area,format=rgb24"), "-f", "rawvideo", "-"]);
        c.stderr(std::process::Stdio::null());
        let mut child = c.spawn()?;
        let mut pipe = std::io::BufReader::new(child.stdout.take().unwrap());
        let mut raw = vec![0u8; W * H * 3];
        let mut last: Option<Vec<[i32; 3]>> = None;
        let mut frames = vec![0u32; count];
        let mut n = 0u64;
        while pipe.read_exact(&mut raw).is_ok() {
            let now: Vec<[i32; 3]> = raw.as_chunks::<3>().0.iter().map(|p| hsv(p[0], p[1], p[2])).collect();
            let t = n as f64 / RATE;
            let i = (t as usize).min(count - 1);
            let size = (W * H) as f32;
            seconds[i].brightness += now.iter().map(|p| p[2] as f32).sum::<f32>() / size;
            if let Some(last) = &last {
                let mut d = [0i64; 3];
                for (a, b) in now.iter().zip(last) {
                    (0..3).for_each(|c| d[c] += (a[c] - b[c]).abs() as i64);
                }
                let d = d.map(|v| v as f32 / size);
                seconds[i].motion += d[2];
                // Ignore a second hit within half a second, so a flash is not two cuts.
                if (d[0] + d[1] + d[2]) / 3.0 >= CUT && cuts.last().is_none_or(|c| from + t - c > 0.5) {
                    cuts.push(from + t);
                }
            }
            frames[i] += 1;
            last = Some(now);
            n += 1;
        }
        child.wait()?;
        if n == 0 {
            bail!("no pictures could be read from {}", file.display());
        }
        for (s, f) in seconds.iter_mut().zip(&frames) {
            s.motion /= (*f).max(1) as f32;
            s.brightness /= (*f).max(1) as f32;
        }
    }
    if info.has_audio {
        let pcm = crate::audio::decode(&info.path, from, to - from, 1.0)?;
        for (s, part) in seconds.iter_mut().zip(pcm.chunks(crate::audio::RATE * 2)) {
            s.sound_db = (10.0 * (part.iter().map(|v| v * v).sum::<f32>() / part.len() as f32 + 1e-9).log10()).max(-90.0);
        }
    }
    let highlights = highlights(&seconds, to);
    Ok(Analysis { duration: info.duration, cuts, seconds, highlights })
}

/// Five-second windows that move or sound most, compared with the rest of the same clip.
fn highlights(s: &[Second], end: f64) -> Vec<Highlight> {
    let spread = |v: Vec<f32>| {
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        let dev = (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt();
        v.into_iter().map(|x| if dev > 0.1 { (x - mean) / dev } else { 0.0 }).collect::<Vec<_>>()
    };
    let motion = spread(s.iter().map(|x| x.motion).collect());
    let sound = spread(s.iter().map(|x| x.sound_db).collect());
    let score: Vec<f32> = (0..s.len()).map(|i| motion[i] + 0.7 * sound[i] - if s[i].brightness < 16.0 { 2.0 } else { 0.0 }).collect();
    let window = 5.min(s.len());
    let mut all: Vec<(usize, f32)> =
        (0..=s.len() - window).map(|i| (i, score[i..i + window].iter().sum::<f32>() / window as f32)).collect();
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut picked: Vec<(usize, f32)> = Vec::new();
    for (i, v) in all {
        if picked.len() < 8 && picked.iter().all(|(j, _)| i.abs_diff(*j) >= window) {
            picked.push((i, v));
        }
    }
    picked.into_iter().map(|(i, score)| Highlight { start: s[i].t, end: (s[i].t + window as f64).min(end), score }).collect()
}

pub fn probe_times(path: &Path, from: Option<f64>, to: Option<f64>) -> Result<(MediaInfo, f64, f64)> {
    let info = media::probe(path)?;
    let from = from.unwrap_or(0.0).max(0.0);
    let to = to.unwrap_or(info.duration).min(info.duration);
    if to <= from {
        bail!("the range {from:.2}s to {to:.2}s is empty; the file is {:.2}s long", info.duration);
    }
    Ok((info, from, to))
}
