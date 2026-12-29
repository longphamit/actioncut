//! What an agent looks at: contact sheets of footage or of the edit, and a per-second reading of a
//! long clip that says where something happens.

use crate::ff;
use crate::media::{self, MediaInfo};
use crate::measure::{self, Cast};
use crate::model::{Clip, Place, Project};
use crate::render::{Renderer, to_rgb8};
use crate::text::{Style, Typesetter};
use anyhow::{Result, anyhow, bail};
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
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpg, if tiles.len() <= 4 { 92 } else { 82 }).encode(&all, sw as u32, sh as u32, image::ExtendedColorType::Rgb8)?;
    Ok(jpg)
}

/// One small 8-bit RGB picture of a source file; returns its height.
pub fn thumbnail(info: &MediaInfo, t: f64, w: usize) -> Result<(usize, Vec<u8>)> {
    let h = ((w as f64 * info.height as f64 / info.width.max(1) as f64 / 2.0).round() as usize).max(1) * 2;
    let mut c = ff::ffmpeg()?;
    if !info.still {
        c.args(["-ss", &format!("{t:.3}")]);
    }
    c.arg("-i").arg(info.proxy.as_deref().unwrap_or(&info.path));
    if info.alpha {
        // Shown on the dark grey of the window, or a dark sticker would vanish.
        c.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &format!("format=gbrap,premultiply=inplace=1,scale={w}:{h}:flags=area,format=rgba"), "-f", "rawvideo", "-pix_fmt", "rgba", "-"]);
        let raw = ff::run(c, "reading a picture")?;
        if raw.len() != w * h * 4 {
            bail!("there is no picture in {}", info.path.display());
        }
        let on = |v: u8, a: u8, under: u32| (v as u32 + under * (255 - a as u32) / 255).min(255) as u8;
        return Ok((h, raw.as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [on(r, a, 34), on(g, a, 36), on(b, a, 46)]).collect()));
    }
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

/// How much of the picture to show and how large.
#[derive(Clone, Copy, Default)]
pub struct View {
    /// x, y, width, height as fractions of the picture.
    pub region: Option<[f64; 4]>,
    /// Width of each picture in pixels.
    pub width: Option<usize>,
}

impl View {
    /// Columns and tile width for pictures of `pw` x `ph` pixels at full size.
    fn grid(&self, count: usize, pw: f64, ph: f64) -> (usize, usize) {
        let (cw, ch) = self.region.map_or((pw, ph), |r| (pw * r[2], ph * r[3]));
        let (columns, w) = grid(count, cw >= ch);
        // Never larger than the source, except that a very small part is still shown big enough to see.
        let w = (self.width.unwrap_or(w) as f64).min(cw.max(320.0));
        // The whole sheet stays a size that image models take.
        let most = (MOST_PIXELS / count as f64 * cw / ch).sqrt();
        (columns, (w.min(most) / 2.0).round().max(8.0) as usize * 2)
    }

    /// The camera's small proxy is enough for small pictures of the whole frame.
    fn close(&self) -> bool {
        self.region.is_some() || self.width.is_some_and(|w| w > 720)
    }
}

const MOST_PIXELS: f64 = 9_000_000.0;

pub fn of_media(info: &MediaInfo, times: &[f64], view: View) -> Result<Vec<u8>> {
    if !info.has_video {
        bail!("{} has no picture", info.path.display());
    }
    // A photo looks the same at every moment.
    let times = if info.still { &times[..times.len().min(1)] } else { times };
    let (columns, w) = view.grid(times.len(), info.width as f64, info.height as f64);
    let [x, y, rw, rh] = view.region.unwrap_or([0.0, 0.0, 1.0, 1.0]);
    let h = ((w as f64 * info.height as f64 * rh / (info.width as f64 * rw) / 2.0).round() as usize).max(1) * 2;
    let file = info.proxy.as_deref().filter(|_| !view.close()).unwrap_or(&info.path);
    let matrix = if info.matrix_known { "" } else { ":in_color_matrix=bt709" };
    let crop = if view.region.is_some() { format!("crop=iw*{rw:.5}:ih*{rh:.5}:iw*{x:.5}:ih*{y:.5},") } else { String::new() };
    let one = |t: &f64| -> Result<(String, Vec<u16>)> {
        let mut c = ff::ffmpeg()?;
        if !info.still {
            c.args(["-ss", &format!("{t:.3}")]);
        }
        c.arg("-i").arg(file);
        c.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &format!("{crop}scale={w}:{h}:flags=bicubic{matrix}:out_range=pc,format=rgb48le")]);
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

/// Finished pictures of the edit, all of one size.
struct Shots {
    w: usize,
    h: usize,
    pictures: Vec<Vec<u16>>,
}

/// `w` is the width wanted for what `view` shows. Times must rise.
fn shoot(p: &Project, times: &[f64], view: View, w: usize) -> Result<Shots> {
    let whole = w as f64 / view.region.map_or(1.0, |r| r[2]);
    let short = whole * (p.height as f64 / p.width as f64).min(1.0);
    let mut r = Renderer::new(p, Some(short.round().max(2.0) as u32), !view.close())?;
    let mut s = Shots { w: r.w, h: r.h, pictures: vec![] };
    for t in times {
        let px = r.frame(p.frames(*t))?;
        s.pictures.push(match view.region {
            None => px,
            Some(region) => {
                let (part, cw, ch) = measure::crop(&px, r.w, r.h, region);
                // Whole steps, so that what is seen are still the real pixels.
                let k = w.div_ceil(cw).max(1);
                (s.w, s.h) = (cw * k, ch * k);
                (0..s.w * s.h).flat_map(|i| part[(i / s.w / k * cw + i % s.w / k) * 3..][..3].iter().copied()).collect()
            }
        });
    }
    Ok(s)
}

pub fn of_project(p: &Project, times: &[f64], view: View) -> Result<Vec<u8>> {
    let (columns, w) = view.grid(times.len(), p.width as f64, p.height as f64);
    let mut order: Vec<f64> = times.to_vec();
    order.sort_by(f64::total_cmp);
    let s = shoot(p, &order, view, w)?;
    let tiles: Vec<_> = order.iter().map(|t| format!("{t:.1}s")).zip(s.pictures).collect();
    sheet(&tiles, s.w, s.h, columns)
}

/// Two versions of the edit side by side at the same moments.
pub fn compare(before: &Project, after: &Project, times: &[f64], view: View) -> Result<Vec<u8>> {
    let count = times.len() * 2;
    let (_, w) = view.grid(count, after.width as f64, after.height as f64);
    let (a, b) = (shoot(before, times, view, w)?, shoot(after, times, view, w)?);
    if (a.w, a.h) != (b.w, b.h) {
        bail!("the two versions have different frame sizes");
    }
    let columns = if count > 2 && a.w < a.h { 4 } else { 2 };
    let tiles: Vec<_> = times
        .iter()
        .zip(a.pictures.into_iter().zip(b.pictures))
        .flat_map(|(t, (a, b))| [(format!("before {t:.1}s"), a), (format!("after {t:.1}s"), b)])
        .collect();
    sheet(&tiles, a.w, a.h, columns)
}

/// A project that shows one file as it is, to measure it with the same code as an edit.
pub fn as_project(info: &MediaInfo) -> Result<Project> {
    if !info.has_video {
        bail!("{} has no picture", info.path.display());
    }
    let fps = if info.fps > 0.0 { info.fps } else { 30.0 };
    let mut p = Project::new("source", (info.width & !1).max(2), (info.height & !1).max(2), ((fps * 1000.0).round() as u32, 1000));
    p.clips.push(Clip::new(1, info.path.clone(), info.clip_end()));
    Ok(p)
}

/// The white balance a clip needs, from pictures across it or from one spot in the finished frame
/// (timeline seconds, x and y as fractions) that should be white or grey.
pub fn white_balance(p: &Project, id: u32, point: Option<[f64; 3]>) -> Result<Cast> {
    let mut p = p.clone().without_text();
    let c = p.clip_mut(id)?;
    let lut = c.lut.take();
    c.uncorrect();
    c.lut = lut;
    let Some([t, x, y]) = point else {
        let c = Clip { transition: None, speed: 1.0, fade_in: 0.0, fade_out: 0.0, ..c.clone() };
        let mut one = as_project(&media::probe(&c.file)?)?;
        let len = c.end - c.start;
        one.clips = vec![c];
        let mut r = Renderer::new(&one, Some(540), false)?;
        let mut all = Vec::new();
        for t in spread(0.0, len, 8) {
            let px = r.frame(one.frames(t))?;
            all.extend(px.as_chunks::<3>().0.iter().step_by((r.w * r.h / 40_000).max(1)).copied());
        }
        let (rgb, share) = measure::neutral(all.into_iter()).ok_or_else(|| anyhow!("the picture is too dark or too bright to find anything grey in; give a point"))?;
        let (temperature, tint) = measure::balance(rgb);
        return Ok(Cast { temperature, tint, share });
    };
    let n = p.frames(t);
    let shown = |start: i64, len: i64| n >= start && n < start + len;
    let main = p.clips.iter().position(|c| c.id == id);
    let there = match main {
        Some(i) => p.layout().iter().any(|l| l.index == i && shown(l.start, l.len)),
        None => p.overlays.iter().any(|o| o.clip.id == id && shown(p.frames(o.at), p.clip_len(&o.clip))),
    };
    if !there {
        bail!("clip {id} is not on screen at {t:.2}s");
    }
    if main.is_some() {
        p.overlays.clear();
    }
    let mut r = Renderer::new(&p, None, false)?;
    let px = r.frame(n)?;
    let v = measure::spot(&px, r.w, r.h, x, y);
    if v.iter().any(|c| *c > 0.97) {
        bail!("that spot ({}) is overexposed and has lost its color; choose a grey or a less bright white", measure::hex(v));
    }
    if v.iter().all(|c| *c < 0.08) {
        bail!("that spot ({}) is too dark to judge; choose a brighter grey or white", measure::hex(v));
    }
    let (temperature, tint) = measure::balance(measure::linear(v));
    Ok(Cast { temperature, tint, share: 1.0 })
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
    if info.still {
        bail!("{} is a still picture; look at it with view_media", info.path.display());
    }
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
    let to = to.unwrap_or(info.clip_end()).min(info.duration);
    if to <= from {
        bail!("the range {from:.2}s to {to:.2}s is empty; the file is {:.2}s long", info.duration);
    }
    Ok((info, from, to))
}
