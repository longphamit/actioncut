//! Turning a project into pictures: decoding, framing, transitions, overlays, text and the export.

use crate::audio;
use crate::detail;
use crate::ff;
use crate::grade::Grade;
use crate::media::{self, MediaInfo};
use crate::model::{Clip, Fit, Place, Placed, Project, TransitionKind};
use crate::text::{self, Layer, Style, Typesetter};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::collections::HashMap;
use std::io::{Read, Write};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Child;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};

/// Kills the child if the owner goes away early.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Decoder {
    child: Running,
    out: std::process::ChildStdout,
    /// Index of the frame in `frame`; -1 before the first one.
    at: i64,
    frame: Vec<u16>,
    ended: bool,
    name: String,
}

impl Decoder {
    /// Starts at output frame `first` of a clip, already scaled to `w` x `h`.
    fn open(p: &Project, c: &Clip, info: &MediaInfo, file: &Path, w: usize, h: usize, first: i64) -> Result<Self> {
        let begin = c.start + p.seconds(first) * c.speed;
        let matrix = if info.matrix_known { "" } else { ":in_color_matrix=bt709" };
        let mut filter = format!("scale={w}:{h}:flags=bicubic+accurate_rnd{matrix}:out_range=pc,format=rgb48le");
        let mut cmd = ff::ffmpeg()?;
        // A still gives its one picture, and `seek` keeps the last picture for as long as the clip runs.
        if !info.still {
            filter = format!("setpts=(PTS-STARTPTS)/{:.8},fps={}/{}:start_time=0,{filter}", c.speed, p.fps_num, p.fps_den);
            cmd.args(["-hwaccel", "auto", "-ss", &format!("{begin:.6}"), "-t", &format!("{:.6}", (c.end - begin).max(0.0) + 0.5)]);
        }
        cmd.arg("-i").arg(file);
        cmd.args(["-map", "0:v:0", "-an", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "rgb48le", "-"]);
        // Nobody reads this pipe while frames flow, and a full one would stall the decoder.
        cmd.stderr(std::process::Stdio::null());
        let mut child = cmd.spawn().context("could not start ffmpeg")?;
        let out = child.stdout.take().unwrap();
        Ok(Decoder { child: Running(child), out, at: first - 1, frame: vec![0; w * h * 3], ended: false, name: file.display().to_string() })
    }

    /// Moves forward to `index`. Past the end of the file the last picture stays.
    fn seek(&mut self, index: i64) -> Result<()> {
        while self.at < index && !self.ended {
            let bytes: &mut [u8] = bytemuck::cast_slice_mut(&mut self.frame);
            let mut have = 0;
            while have < bytes.len() {
                match self.out.read(&mut bytes[have..])? {
                    0 => break,
                    n => have += n,
                }
            }
            if have < bytes.len() {
                self.ended = true;
                let status = self.child.0.wait()?;
                if have > 0 || !status.success() {
                    bail!("decoding {} stopped early", self.name);
                }
                break;
            }
            self.at += 1;
        }
        Ok(())
    }
}

struct Source {
    clip: Clip,
    /// Size of the area the clip is drawn into.
    room: (usize, usize),
    info: MediaInfo,
    file: PathBuf,
    dw: usize,
    dh: usize,
    zoom_max: f64,
    grade: Option<Arc<Grade>>,
    decoder: Option<Decoder>,
    /// Graded opening frames, indexed relative to the cut. Preview only.
    opening: Vec<Option<Vec<u16>>>,
    /// For a still with see-through parts: its colors, and how solid each spot is.
    cutout: Option<(Vec<u16>, Vec<u16>)>,
}

impl Source {
    /// Without its decoder, which starts at the first picture that is wanted.
    fn open(c: &Clip, rw: usize, rh: usize, proxies: bool) -> Result<Self> {
        let info = media::probe(&c.file)?;
        if !info.has_video {
            bail!("{} has no picture", c.file.display());
        }
        let file = if proxies { info.proxy.clone() } else { None }.unwrap_or_else(|| c.file.clone());
        let (sx, sy) = (rw as f64 / info.width as f64, rh as f64 / info.height as f64);
        let base = if c.fit == Fit::Fill { sx.max(sy) } else { sx.min(sy) };
        let zoom_max = c.zoom.max(c.zoom_end);
        let (dw, dh) = (even(info.width as f64 * base * zoom_max), even(info.height as f64 * base * zoom_max));
        let grade = Grade::new(c)?.map(Arc::new);
        Ok(Source { clip: c.clone(), room: (rw, rh), info, file, dw, dh, zoom_max, grade, decoder: None, opening: vec![], cutout: None })
    }
}

/// Where an overlay goes, in pixels: x, y, width, height.
fn area([x, y, rw, rh]: [f64; 4], w: usize, h: usize) -> (usize, usize, usize, usize) {
    let (x, y) = ((x * w as f64).round() as usize, (y * h as f64).round() as usize);
    (x, y, even(rw * w as f64).min(w - x.min(w)), even(rh * h as f64).min(h - y.min(h)))
}

/// A still with see-through parts, scaled. Both results have three values for each pixel.
fn cutout(info: &MediaInfo, w: usize, h: usize) -> Result<(Vec<u16>, Vec<u16>)> {
    let mut c = ff::ffmpeg()?;
    c.arg("-i").arg(&info.path);
    // Scaled with the color weighted by how solid it is, or hidden colors would bleed into the edges.
    let filter = format!("format=gbrap16le,premultiply=inplace=1,scale={w}:{h}:flags=bicubic+accurate_rnd,format=rgba64le");
    c.args(["-map", "0:v:0", "-frames:v", "1", "-vf", &filter, "-f", "rawvideo", "-pix_fmt", "rgba64le", "-"]);
    let raw = ff::run(c, &format!("reading {}", info.path.display()))?;
    if raw.len() != w * h * 8 {
        bail!("{} has no picture", info.path.display());
    }
    let raw: Vec<u16> = bytemuck::pod_collect_to_vec(&raw);
    let (mut color, mut solid) = (Vec::with_capacity(w * h * 3), Vec::with_capacity(w * h * 3));
    for &[r, g, b, a] in raw.as_chunks::<4>().0 {
        color.extend([r, g, b].map(|v| if a == 0 { 0 } else { (v as u32 * 65535 / a as u32).min(65535) as u16 }));
        solid.extend([a; 3]);
    }
    Ok((color, solid))
}

struct Cached {
    from: i64,
    to: i64,
    fade: i64,
    layer: Layer,
}

pub struct Renderer {
    p: Project,
    pub w: usize,
    pub h: usize,
    layout: Vec<Placed>,
    /// Sorted once per edit, including overlays that may start between two cuts.
    starts: Vec<(i64, u32, usize, usize)>,
    total: i64,
    max_side: Option<u32>,
    proxies: bool,
    sources: HashMap<u32, Source>,
    /// Clips that are about to start, being opened on other threads.
    warm: HashMap<u32, Warm>,
    text: Vec<Cached>,
}

struct Warm {
    clip: Clip,
    room: (usize, usize),
    ready: Receiver<Result<Source>>,
}

fn even(v: f64) -> usize {
    ((v / 2.0).round() as usize).max(1) * 2
}

impl Renderer {
    /// `max_height` renders a smaller picture for previews; `proxies` reads the camera's LRF files.
    pub fn new(project: &Project, max_side: Option<u32>, proxies: bool) -> Result<Self> {
        let p = project.active_timeline();
        let short = p.width.min(p.height);
        let k = max_side.map_or(1.0, |m| (m as f64 / short as f64).min(1.0));
        let (w, h) = (even(p.width as f64 * k), even(p.height as f64 * k));
        let layout = p.layout();
        let total = layout.last().map_or(0, |l| l.start + l.len);
        let mut starts: Vec<_> = layout.iter().map(|l| (l.start, p.clips[l.index].id, w, h)).collect();
        starts.extend(p.overlays.iter().filter_map(|o| {
            let (_, _, rw, rh) = area(o.rect, w, h);
            (rw > 0 && rh > 0).then(|| (p.frames(o.at), o.clip.id, rw, rh))
        }));
        starts.sort_by_key(|s| s.0);
        if total == 0 {
            bail!("the project has no clips yet");
        }
        let mut setter = Typesetter::shared();
        let mut text = Vec::new();
        let side = w.min(h) as f64;
        for t in &p.titles {
            let style = Style {
                text: &t.text,
                place: t.place,
                size: (side * t.size / 100.0) as f32,
                color: text::parse_color(&t.color).unwrap_or([255; 3]),
                bold: t.bold,
                background: t.background,
                font: t.font.as_deref(),
            };
            let from = p.frames(t.at);
            let layer = setter.draw(&style, w as u32, h as u32);
            text.push(Cached { from, to: from + p.frames(t.duration).max(1), fade: p.frames(t.fade), layer });
        }
        for c in &p.subtitles {
            let style = Style {
                text: &c.text,
                place: Place::Bottom,
                size: (side * 0.05) as f32,
                color: [255; 3],
                bold: true,
                background: false,
                font: None,
            };
            let layer = setter.draw(&style, w as u32, h as u32);
            text.push(Cached { from: p.frames(c.start), to: p.frames(c.end), fade: 0, layer });
        }
        Ok(Renderer { p, w, h, layout, starts, total, max_side, proxies, sources: HashMap::new(), warm: HashMap::new(), text })
    }

    /// Takes over a changed project. Files that are still read the same way stay open, so dragging a
    /// slider does not start the decoder again.
    pub fn update(&mut self, project: &Project) -> Result<()> {
        let mut next = Renderer::new(project, self.max_side, self.proxies)?;
        if (next.w, next.h, next.p.fps_num, next.p.fps_den) == (self.w, self.h, self.p.fps_num, self.p.fps_den) {
            let clips: Vec<&Clip> = next.p.clips.iter().chain(next.p.overlays.iter().map(|o| &o.clip)).collect();
            for (id, mut s) in self.sources.drain() {
                let Some(new) = clips.iter().find(|c| c.id == id) else { continue };
                let old = &s.clip;
                let reading = |c: &Clip| (c.file.clone(), c.start, c.end, c.speed, c.fit, c.zoom.max(c.zoom_end));
                if reading(old) != reading(new) {
                    continue;
                }
                if (&old.lut, old.color, old.look, old.look_strength, &old.curves) != (&new.lut, new.color, new.look, new.look_strength, &new.curves) {
                    s.grade = Grade::new(new)?.map(Arc::new);
                }
                s.opening.clear();
                s.clip = (*new).clone();
                next.sources.insert(id, s);
            }
        }
        *self = next;
        Ok(())
    }

    pub fn is_same_shape(&self, p: &Project) -> bool {
        p.name == self.p.name && (p.width, p.height) == (self.p.width, self.p.height)
    }

    pub fn total(&self) -> i64 {
        self.total
    }

    fn prepare(&mut self, c: &Clip, rw: usize, rh: usize) -> Result<()> {
        if self.sources.get(&c.id).is_some_and(|s| s.room == (rw, rh)) {
            return Ok(());
        }
        // Waiting for one that is being opened is still quicker than starting again.
        let warm = self.warm.remove(&c.id).filter(|w| w.room == (rw, rh) && w.clip == *c);
        let s = match warm.and_then(|w| w.ready.recv().ok()) {
            Some(Ok(s)) => s,
            _ => Source::open(c, rw, rh, self.proxies)?,
        };
        self.sources.insert(c.id, s);
        Ok(())
    }

    /// Gets the clips that start within `ahead` frames after `n` ready: starting a decoder takes long enough
    /// to be seen as a jerk at the cut.
    pub fn look_ahead(&mut self, n: i64, ahead: i64) {
        // Each one is a program that holds pictures in memory.
        const MOST: usize = 2;
        let first = self.starts.partition_point(|s| s.0 <= n);
        let soon = &self.starts[first..(first + MOST).min(self.starts.len())];
        let soon = &soon[..soon.partition_point(|s| s.0 <= n.saturating_add(ahead))];
        self.warm.retain(|id, _| soon.iter().any(|s| s.1 == *id));
        for &(_, id, w, h) in soon {
            if self.sources.contains_key(&id) || self.warm.contains_key(&id) {
                continue;
            }
            let Some(c) = self.p.clips.iter().chain(self.p.overlays.iter().map(|o| &o.clip)).find(|c| c.id == id) else { continue };
            let (send, ready) = channel();
            self.warm.insert(c.id, Warm { clip: c.clone(), room: (w, h), ready });
            // The decoder only needs the time base, even for projects with many alternative edits.
            let p = Project::new("", self.p.width, self.p.height, (self.p.fps_num, self.p.fps_den));
            let (c, proxies) = (c.clone(), self.proxies);
            std::thread::spawn(move || {
                let open = || -> Result<Source> {
                    let mut s = Source::open(&c, w, h, proxies)?;
                    if s.info.alpha {
                        s.cutout = Some(cutout(&s.info, s.dw, s.dh)?);
                    } else {
                        let d = Decoder::open(&p, &c, &s.info, &s.file, s.dw, s.dh, 0)?;
                        s.decoder = Some(d);
                        let len = p.clip_len(&c);
                        // Cover the cut even when playback skips the first frame to follow audio.
                        for i in 0..len.min(if s.info.still { 1 } else { 4 }) {
                            s.decoder.as_mut().unwrap().seek(i)?;
                            let (rgb, _) = Self::grade_picture(&s, &c, i, len)?;
                            s.opening.push(Some(rgb));
                        }
                    }
                    Ok(s)
                };
                let _ = send.send(open());
            });
        }
    }

    /// One graded clip picture, `rw` x `rh`, and how solid each spot is when parts are see-through.
    fn picture(&mut self, c: &Clip, index: i64, len: i64, rw: usize, rh: usize) -> Result<(Vec<u16>, Option<Vec<u16>>)> {
        self.prepare(c, rw, rh)?;
        let s = self.sources.get_mut(&c.id).unwrap();
        if let Some(rgb) = s.opening.get_mut(index as usize).and_then(Option::take) {
            return Ok((rgb, None));
        }
        s.opening.clear();
        if s.info.alpha && s.cutout.is_none() {
            s.cutout = Some(cutout(&s.info, s.dw, s.dh)?);
        }
        let far = s.cutout.is_none() && s.decoder.as_ref().is_none_or(|d| !s.info.still && (index < d.at || index > d.at + 90));
        if far {
            s.decoder = Some(Decoder::open(&self.p, c, &s.info, &s.file, s.dw, s.dh, index)?);
        }
        if let Some(d) = s.decoder.as_mut() {
            d.seek(index)?;
        }
        Self::grade_picture(s, c, index, len)
    }

    fn grade_picture(s: &Source, c: &Clip, index: i64, len: i64) -> Result<(Vec<u16>, Option<Vec<u16>>)> {
        let (rw, rh) = s.room;
        let src = match (&s.cutout, &s.decoder) {
            (Some((color, _)), _) => color,
            (None, Some(d)) => &d.frame,
            (None, None) => bail!("{} has no picture", s.file.display()),
        };
        let part = if len > 1 { index as f64 / (len - 1) as f64 } else { 0.0 };
        // Ease in and out, so a push-in does not start with a jolt.
        let part = part * part * (3.0 - 2.0 * part);
        let step = s.zoom_max / (c.zoom + (c.zoom_end - c.zoom) * part);
        let mut out = if (s.dw, s.dh) == (rw, rh) && step == 1.0 {
            src.clone()
        } else {
            let mut out = vec![0u16; rw * rh * 3];
            if c.fit == Fit::Blur {
                blurred_fill(src, s.dw, s.dh, &mut out, rw, rh);
            }
            place(src, s.dw, s.dh, &mut out, rw, rh, step, c.focus_x, c.focus_y);
            out
        };
        let solid = s.cutout.as_ref().map(|(_, solid)| {
            let mut out = vec![0u16; rw * rh * 3];
            place(solid, s.dw, s.dh, &mut out, rw, rh, step, c.focus_x, c.focus_y);
            out
        });
        let scale = (s.dw as f64 / s.info.width as f64 / step) as f32;
        detail::denoise(&mut out, rw, rh, c.denoise as f32, scale);
        if let Some(g) = &s.grade {
            g.apply(&mut out);
        }
        detail::sharpen(&mut out, rw, rh, c.sharpen as f32, scale);
        Ok((out, solid))
    }

    /// The finished picture at a timeline frame, 16-bit RGB.
    pub fn frame(&mut self, n: i64) -> Result<Vec<u16>> {
        let n = n.clamp(0, self.total - 1);
        let (w, h) = (self.w, self.h);
        // Transitions never extend past the following clip, so ends are ordered too.
        let first = self.layout.partition_point(|l| l.start + l.len <= n);
        let active = first..self.layout.partition_point(|l| l.start <= n);
        let overlays: Vec<_> = self
            .p
            .overlays
            .iter()
            .map(|o| (o, self.p.frames(o.at), self.p.clip_len(&o.clip)))
            .filter(|(_, at, len)| n >= *at && n < at + len)
            .map(|(o, at, len)| (o.clone(), at, len))
            .collect();
        let keep = |id: u32| self.layout[active.clone()].iter().any(|l| self.p.clips[l.index].id == id)
            || overlays.iter().any(|o| o.0.clip.id == id);
        let done: Vec<Source> = self.sources.extract_if(|id, _| !keep(*id)).map(|(_, s)| s).collect();
        if !done.is_empty() {
            // Ending a decoder takes a moment too.
            std::thread::spawn(move || drop(done));
        }

        let mut out: Option<Vec<u16>> = None;
        for index in active {
            let l = self.layout[index];
            let c = self.p.clips[l.index].clone();
            let i = n - l.start;
            let (mut pic, solid) = self.picture(&c, i, l.len, w, h)?;
            if let Some(solid) = solid {
                // Nothing lies under the main track but black.
                pic.iter_mut().zip(&solid).for_each(|(v, a)| *v = (*v as u32 * *a as u32 / 65535) as u16);
            }
            dim(&mut pic, fade(i, l.len, self.p.frames(c.fade_in), self.p.frames(c.fade_out)));
            out = Some(match (out, c.transition) {
                (Some(prev), Some(t)) => join(t.kind, &prev, &pic, w, (i + 1) as f32 / (l.overlap + 1) as f32),
                _ => pic,
            });
        }
        let mut out = out.unwrap_or_else(|| vec![0; w * h * 3]);

        for (o, at, len) in overlays {
            let (x, y, rw, rh) = area(o.rect, w, h);
            if rw == 0 || rh == 0 {
                continue;
            }
            let (pic, solid) = self.picture(&o.clip, n - at, len, rw, rh)?;
            let a = fade(n - at, len, self.p.frames(o.clip.fade_in), self.p.frames(o.clip.fade_out));
            for r in 0..rh {
                let to = &mut out[((y + r) * w + x) * 3..][..rw * 3];
                for (i, (d, s)) in to.iter_mut().zip(&pic[r * rw * 3..][..rw * 3]).enumerate() {
                    let a = solid.as_ref().map_or(a, |k| a * k[r * rw * 3 + i] as f32 / 65535.0);
                    *d = (*d as f32 + (*s as f32 - *d as f32) * a) as u16;
                }
            }
        }
        for t in self.text.iter().filter(|t| n >= t.from && n < t.to) {
            t.layer.blend(&mut out, w, fade(n - t.from, t.to - t.from, t.fade, t.fade));
        }
        Ok(out)
    }
}

fn fade(i: i64, len: i64, fin: i64, fout: i64) -> f32 {
    let up = if fin > 0 { (i as f32 + 0.5) / fin as f32 } else { 1.0 };
    let down = if fout > 0 { ((len - i) as f32 - 0.5) / fout as f32 } else { 1.0 };
    up.min(down).clamp(0.0, 1.0)
}

fn dim(px: &mut [u16], k: f32) {
    if k < 1.0 {
        px.par_iter_mut().with_min_len(1 << 14).for_each(|v| *v = (*v as f32 * k) as u16);
    }
}

/// Draws `src` centred on the focus point. `step` is source pixels per output pixel.
#[allow(clippy::too_many_arguments)]
fn place(src: &[u16], sw: usize, sh: usize, out: &mut [u16], w: usize, h: usize, step: f64, fx: f64, fy: f64) {
    let origin = |size: usize, room: usize, focus: f64| {
        let slack = size as f64 - room as f64 * step;
        slack * if slack > 0.0 { focus } else { 0.5 }
    };
    let (ox, oy) = (origin(sw, w, fx), origin(sh, h, fy));
    if (step - 1.0).abs() < 1e-9 {
        let (ox, oy) = (ox.round() as i64, oy.round() as i64);
        let (from, to) = ((-ox).clamp(0, w as i64), (sw as i64 - ox).clamp(0, w as i64));
        out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
            let sy = y as i64 + oy;
            if sy >= 0 && sy < sh as i64 && to > from {
                let a = (sy as usize * sw + (from + ox) as usize) * 3;
                row[from as usize * 3..to as usize * 3].copy_from_slice(&src[a..a + (to - from) as usize * 3]);
            }
        });
        return;
    }
    // Column positions are the same on every row.
    let xs: Vec<(usize, usize, f32, bool)> = (0..w)
        .map(|x| {
            let s = ox + (x as f64 + 0.5) * step - 0.5;
            let inside = s > -0.5 && s < sw as f64 - 0.5;
            let s = s.clamp(0.0, (sw - 1) as f64);
            (s as usize, (s as usize + 1).min(sw - 1), s.fract() as f32, inside)
        })
        .collect();
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let s = oy + (y as f64 + 0.5) * step - 0.5;
        if s <= -0.5 || s >= sh as f64 - 0.5 {
            return;
        }
        let s = s.clamp(0.0, (sh - 1) as f64);
        let (a, b, fy) = (s as usize * sw, (s as usize + 1).min(sh - 1) * sw, s.fract() as f32);
        for (px, &(x0, x1, fx, inside)) in row.as_chunks_mut::<3>().0.iter_mut().zip(&xs) {
            if !inside {
                continue;
            }
            for c in 0..3 {
                let at = |line: usize, x: usize| src[(line + x) * 3 + c] as f32;
                let top = at(a, x0) + (at(a, x1) - at(a, x0)) * fx;
                let low = at(b, x0) + (at(b, x1) - at(b, x0)) * fx;
                px[c] = (top + (low - top) * fy + 0.5) as u16;
            }
        }
    });
}

/// A dark, soft, frame-filling copy of the picture. Made tiny first, so the blur costs nothing.
fn blurred_fill(src: &[u16], sw: usize, sh: usize, out: &mut [u16], w: usize, h: usize) {
    let (tw, th) = ((w / 24).max(8), (h / 24).max(8));
    let step = (sw as f64 / w as f64).min(sh as f64 / h as f64) * w as f64 / tw as f64;
    let mut tiny = vec![0u16; tw * th * 3];
    // Averaging a few samples per cell keeps fine detail from flickering.
    for y in 0..th {
        for x in 0..tw {
            let mut sum = [0u32; 3];
            for k in 0..16 {
                let at = |i: usize, sub: usize, n: usize, size: usize| {
                    let s = size as f64 / 2.0 + (i as f64 + (sub as f64 + 0.5) / 4.0 - n as f64 / 2.0) * step;
                    s.clamp(0.0, (size - 1) as f64) as usize
                };
                let i = (at(y, k / 4, th, sh) * sw + at(x, k % 4, tw, sw)) * 3;
                (0..3).for_each(|c| sum[c] += src[i + c] as u32);
            }
            (0..3).for_each(|c| tiny[(y * tw + x) * 3 + c] = (sum[c] / 16 * 6 / 10) as u16);
        }
    }
    for _ in 0..2 {
        let t = tiny.clone();
        for y in 0..th {
            for x in 0..tw {
                for c in 0..3 {
                    let mut sum = 0u32;
                    for (dy, dx) in (0..9).map(|k| (k / 3, k % 3)) {
                        let yy = (y + dy).saturating_sub(1).min(th - 1);
                        let xx = (x + dx).saturating_sub(1).min(tw - 1);
                        sum += t[(yy * tw + xx) * 3 + c] as u32;
                    }
                    tiny[(y * tw + x) * 3 + c] = (sum / 9) as u16;
                }
            }
        }
    }
    let k = (tw as f64 / w as f64).min(th as f64 / h as f64);
    place(&tiny, tw, th, out, w, h, k, 0.5, 0.5);
}

fn join(kind: TransitionKind, a: &[u16], b: &[u16], w: usize, t: f32) -> Vec<u16> {
    let mut out = vec![0u16; a.len()];
    let soft = t * t * (3.0 - 2.0 * t);
    out.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let (a, b) = (&a[y * w * 3..][..w * 3], &b[y * w * 3..][..w * 3]);
        match kind {
            TransitionKind::Dissolve => {
                for ((o, a), b) in row.iter_mut().zip(a).zip(b) {
                    *o = (*a as f32 + (*b as f32 - *a as f32) * t) as u16;
                }
            }
            TransitionKind::DipBlack => {
                let (from, k) = if t < 0.5 { (a, 1.0 - 2.0 * t) } else { (b, 2.0 * t - 1.0) };
                for (o, v) in row.iter_mut().zip(from) {
                    *o = (*v as f32 * k) as u16;
                }
            }
            TransitionKind::Wipe => {
                // The edge is a tenth of the frame wide and starts and ends outside it.
                let edge = soft * 1.1;
                for x in 0..w {
                    let k = ((edge - x as f32 / w as f32) / 0.1).clamp(0.0, 1.0);
                    for i in x * 3..x * 3 + 3 {
                        row[i] = (a[i] as f32 + (b[i] as f32 - a[i] as f32) * k) as u16;
                    }
                }
            }
            TransitionKind::Slide => {
                let cut = w - (soft * w as f32) as usize;
                row[..cut * 3].copy_from_slice(&a[(w - cut) * 3..]);
                row[cut * 3..].copy_from_slice(&b[..(w - cut) * 3]);
            }
        }
    });
    out
}

/// 8-bit JPEG of a 16-bit picture.
pub fn to_rgb8(px: &[u16]) -> Vec<u8> {
    px.iter().map(|v| ((*v as u32 + 128) / 257) as u8).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Encoder {
    X264,
    X265,
    Gpu,
}

pub struct Export {
    pub draft: bool,
    pub encoder: Encoder,
}

/// Scale the shorter side to a chosen output size while preserving the project aspect ratio.
pub fn output_size(width: u32, height: u32, short: u32) -> Result<(u32, u32)> {
    if width == 0 || height == 0 || ![720, 1080, 1440, 2160].contains(&short) {
        bail!("invalid export resolution");
    }
    let base = width.min(height) as u64;
    let scale = |side: u32| ((side as u64 * short as u64 + base) / (2 * base)) * 2;
    let (w, h) = (scale(width), scale(height));
    if w < 2 || h < 2 || w > 16384 || h > 16384 {
        bail!("export dimensions exceed the supported size");
    }
    Ok((w as u32, h as u32))
}

/// The first hardware H.264 encoder that really works on this computer.
fn hardware() -> Option<&'static [&'static str]> {
    const TRY: &[&[&str]] = if cfg!(target_os = "macos") {
        // Intel Macs have no constant quality mode, so they get a bitrate.
        &[&["-c:v", "h264_videotoolbox", "-q:v", "70"], &["-c:v", "h264_videotoolbox", "-b:v", "50M"]]
    } else {
        &[
            &["-c:v", "h264_nvenc", "-preset", "p5", "-rc", "vbr", "-cq", "19", "-b:v", "0"],
            &["-c:v", "h264_qsv", "-global_quality", "19"],
            &["-c:v", "h264_amf", "-rc", "cqp", "-qp_i", "19", "-qp_p", "21"],
        ]
    };
    TRY.iter().copied().find(|args| {
        let Ok(mut c) = ff::ffmpeg() else { return false };
        c.args(["-f", "lavfi", "-i", "color=s=640x360:d=0.2"]).args(*args).args(["-pix_fmt", "yuv420p", "-f", "null", "-"]);
        ff::run(c, "test").is_ok()
    })
}

/// A name in `dir` that neither a finished export nor one being written uses.
pub fn unused_name(dir: &Path, stem: &str) -> PathBuf {
    (1..)
        .map(|n| dir.join(if n == 1 { format!("{stem}.mp4") } else { format!("{stem} {n}.mp4") }))
        .find(|f| !f.exists() && !f.with_extension("sound.tmp").exists() && !f.with_extension("part.mp4").exists())
        .unwrap()
}

/// Renders the whole project to `out`. Writes to a temporary name first, so `out` is only ever complete.
pub fn export(p: &Project, e: &Export, out: &Path, done: &AtomicI64, stop: &AtomicBool) -> Result<String> {
    export_part(p, e, 0..p.total_frames(), e.draft.then_some(540), out, done, stop)
}

/// Some frames of the project. `max_side` limits the shorter side.
pub fn export_part(p: &Project, e: &Export, frames: Range<i64>, max_side: Option<u32>, out: &Path, done: &AtomicI64, stop: &AtomicBool) -> Result<String> {
    let mut r = Renderer::new(p, max_side, e.draft)?;
    let sound = out.with_extension("sound.tmp");
    let part = out.with_extension("part.mp4");
    // Two processes may have picked the same unused name before either worker started.
    let mut audio_file = std::fs::File::create_new(&sound)?;
    if out.exists() || part.exists() {
        drop(audio_file);
        let _ = std::fs::remove_file(&sound);
        bail!("{} is already in use", out.display());
    }
    let result = (|| -> Result<String> {
        if stop.load(Ordering::Relaxed) { bail!("cancelled"); }
        let mix = audio::mix(p)?;
        if stop.load(Ordering::Relaxed) { bail!("cancelled"); }
        let at = |n: i64| ((p.seconds(n) * audio::RATE as f64).round() as usize * 2).min(mix.samples.len());
        let end = if frames.end == r.total() { mix.samples.len() } else { at(frames.end) };
        audio_file.write_all(bytemuck::cast_slice(&mix.samples[at(frames.start)..end]))?;
        drop(audio_file);
        drop(mix.samples);
        let mut c = ff::ffmpeg()?;
        c.args(["-y", "-f", "rawvideo", "-pix_fmt", "rgb48le", "-s", &format!("{}x{}", r.w, r.h)]);
        c.args(["-r", &format!("{}/{}", p.fps_num, p.fps_den), "-i", "pipe:0"]);
        c.args(["-f", "f32le", "-ar", "48000", "-ac", "2", "-i"]).arg(&sound);
        c.args(["-map", "0:v", "-map", "1:a"]);
        c.args(["-vf", "scale=flags=bicubic+accurate_rnd:out_color_matrix=bt709:out_range=tv,format=yuv420p"]);
        let video: &[&str] = match e.encoder {
            _ if e.draft => &["-c:v", "libx264", "-preset", "veryfast", "-crf", "24"],
            Encoder::X264 => &["-c:v", "libx264", "-preset", "medium", "-crf", "18"],
            Encoder::X265 => &["-c:v", "libx265", "-preset", "medium", "-crf", "20", "-tag:v", "hvc1", "-x265-params", "log-level=error"],
            Encoder::Gpu => hardware().context("no working graphics-card encoder was found on this computer; use codec h264")?,
        };
        c.args(video).args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"]);
        c.args(["-c:a", "aac", "-b:a", "256k", "-movflags", "+faststart"]).arg(&part);
        // -nostdin only stops ffmpeg from reading keys; the pictures still arrive on this pipe.
        c.stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null());
        let mut child = Running(c.spawn().context("could not start ffmpeg")?);
        let mut pipe = child.0.stdin.take().unwrap();
        let mut errors = child.0.stderr.take().unwrap();
        let log = std::thread::spawn(move || {
            let mut s = String::new();
            let _ = errors.read_to_string(&mut s);
            s
        });
        // Pictures are made on this thread while a second one feeds the encoder.
        // Keep the pipe fed without queuing three 48 MiB pictures at 4K.
        let capacity = (64 * 1024 * 1024 / (r.w * r.h * 6)).clamp(1, 3);
        let (send, receive) = std::sync::mpsc::sync_channel::<Vec<u16>>(capacity);
        let writer = std::thread::spawn(move || -> std::io::Result<()> {
            for f in receive {
                pipe.write_all(bytemuck::cast_slice(&f))?;
            }
            Ok(())
        });
        let mut failed = None;
        for n in frames.clone() {
            if stop.load(Ordering::Relaxed) {
                failed = Some(anyhow::anyhow!("cancelled"));
                break;
            }
            match r.frame(n) {
                Ok(f) => {
                    if send.send(f).is_err() {
                        break; // the encoder stopped; its own message follows
                    }
                    done.store(n + 1 - frames.start, Ordering::Relaxed);
                }
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            }
        }
        drop(send);
        if let Some(e) = failed {
            let _ = child.0.kill();
            let _ = writer.join();
            return Err(e);
        }
        let wrote = writer.join().expect("writer thread");
        let status = child.0.wait()?;
        let log = log.join().unwrap_or_default();
        if !status.success() || wrote.is_err() {
            bail!("the encoder failed: {}", ff::tail(&log));
        }
        std::fs::rename(&part, out)?;
        Ok(match mix.lufs {
            Some(l) => format!("{}x{}, {:.2}s, {l:.1} LUFS", r.w, r.h, p.seconds(frames.end - frames.start)),
            None => format!("{}x{}, {:.2}s, silent", r.w, r.h, p.seconds(frames.end - frames.start)),
        })
    })();
    let _ = std::fs::remove_file(&sound);
    let _ = std::fs::remove_file(&part);
    result
}
