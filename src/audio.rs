//! The mix: every clip's sound, music with ducking, loudness and a peak limiter. 48 kHz stereo float.

use crate::ff;
use crate::media;
use crate::model::{Clip, Project};
use anyhow::{Result, anyhow};
use std::path::Path;

pub const RATE: usize = 48_000;
const CEILING_DB: f64 = -1.0;

pub fn db(v: f64) -> f32 {
    10f64.powf(v / 20.0) as f32
}

fn atempo(speed: f64) -> String {
    // One atempo stage only slows down to 0.5; chain them below that.
    let (mut s, mut parts) = (speed, Vec::new());
    while s < 0.5 {
        parts.push("atempo=0.5".to_string());
        s /= 0.5;
    }
    if (s - 1.0).abs() > 1e-6 {
        parts.push(format!("atempo={s:.6}"));
    }
    parts.push("aresample=48000:first_pts=0".into());
    parts.join(",")
}

/// Interleaved stereo samples of a stretch of a file, `duration` counted in the source's own time.
pub fn decode(path: &Path, start: f64, duration: f64, speed: f64) -> Result<Vec<f32>> {
    let mut c = ff::ffmpeg()?;
    c.args(["-ss", &format!("{start:.6}"), "-t", &format!("{duration:.6}"), "-i"]).arg(path);
    c.args(["-map", "0:a:0", "-af", &atempo(speed), "-ac", "2", "-f", "f32le", "-"]);
    let raw = ff::run(c, &format!("reading sound of {}", path.display()))?;
    Ok(bytemuck::pod_collect_to_vec(&raw[..raw.len() / 8 * 8]))
}

/// Equal-power ramp for the first `fade_in` and last `fade_out` frames.
fn envelope(i: usize, len: usize, fade_in: usize, fade_out: usize) -> f32 {
    let ramp = |n: usize, d: usize| if d == 0 || n >= d { 1.0 } else { ((n as f32 + 0.5) / d as f32 * std::f32::consts::FRAC_PI_2).sin() };
    ramp(i, fade_in) * ramp(len - 1 - i, fade_out)
}

pub struct Mix {
    pub samples: Vec<f32>,
    /// Loudness of the finished mix, None for silence.
    pub lufs: Option<f64>,
}

pub fn mix(p: &Project) -> Result<Mix> {
    mix_inner(p, true)
}

/// Playback needs normalized samples but never displays the final loudness report.
#[cfg(feature = "gui")]
pub(crate) fn playback_samples(p: &Project) -> Result<Vec<f32>> {
    Ok(mix_inner(p, false)?.samples)
}

fn mix_inner(p: &Project, report: bool) -> Result<Mix> {
    let sample = |frame: i64| (frame as i128 * RATE as i128 * p.fps_den as i128 / p.fps_num as i128) as usize;
    let secs = |s: f64| (s * RATE as f64).round().max(0.0) as usize;
    let layout = p.layout();
    let total = sample(layout.last().map_or(0, |l| l.start + l.len));
    let mut bus = vec![0f32; total * 2];

    // Multiple cuts from one recording share a probe for the lifetime of this mix.
    let mut files = std::collections::HashMap::new();
    let mut audio_info = |path: &Path| -> Result<(bool, f64)> {
        if let Some(&info) = files.get(path) {
            return Ok(info);
        }
        let info = media::probe(path)?;
        let audio = (info.has_audio, info.duration);
        files.insert(path.to_owned(), audio);
        Ok(audio)
    };
    let mut add = |c: &Clip, start: i64, len: i64, xin: i64, xout: i64| -> Result<()> {
        let (from, to) = (sample(start), sample(start + len).min(total));
        if c.mute || to <= from || !audio_info(&c.file)?.0 {
            return Ok(());
        }
        let pcm = decode(&c.file, c.start, c.end - c.start, c.speed)?;
        let n = to - from;
        // 5 ms at a hard cut hides the click.
        let fade_in = sample(xin).max(secs(c.fade_in)).max(secs(0.005)).min(n);
        let fade_out = sample(xout).max(secs(c.fade_out)).max(secs(0.005)).min(n);
        let gain = db(c.volume_db);
        for i in 0..n.min(pcm.len() / 2) {
            let g = gain * envelope(i, n, fade_in, fade_out);
            bus[(from + i) * 2] += pcm[i * 2] * g;
            bus[(from + i) * 2 + 1] += pcm[i * 2 + 1] * g;
        }
        Ok(())
    };
    for (i, pl) in layout.iter().enumerate() {
        let out = layout.get(i + 1).map_or(0, |n| n.overlap);
        add(&p.clips[pl.index], pl.start, pl.len, pl.overlap, out)?;
    }
    for o in &p.overlays {
        add(&o.clip, p.frames(o.at), p.clip_len(&o.clip), 0, 0)?;
    }

    let voice = p.music.iter().any(|m| m.duck_db > 0.0).then(|| loud_parts(&bus));
    for m in &p.music {
        let (has_audio, duration) = audio_info(&m.file)?;
        if !has_audio {
            return Err(anyhow!("{} has no sound", m.file.display()));
        }
        let from = secs(m.at).min(total);
        let n = m.duration.map_or(total - from, secs).min(total - from);
        let need = n as f64 / RATE as f64;
        let pcm = decode(&m.file, m.start, if m.repeat { duration } else { need }, 1.0)?;
        let have = pcm.len() / 2;
        if have == 0 || n == 0 {
            continue;
        }
        let n = if m.repeat { n } else { n.min(have) };
        let (gain, low) = (db(m.volume_db), db(-m.duck_db));
        let (fade_in, fade_out) = (secs(m.fade_in).min(n), secs(m.fade_out).min(n));
        for i in 0..n {
            let mut g = gain * envelope(i, n, fade_in, fade_out);
            if let Some(v) = &voice
                && m.duck_db > 0.0
            {
                g *= 1.0 + (low - 1.0) * v[(from + i) / BLOCK];
            }
            let s = i % have;
            bus[(from + i) * 2] += pcm[s * 2] * g;
            bus[(from + i) * 2 + 1] += pcm[s * 2 + 1] * g;
        }
    }

    if let Some(target) = p.target_lufs && let Some(now) = loudness(&bus)? {
        // Raising near-silence would only bring up noise.
        let gain = db((target - now).clamp(-40.0, 24.0));
        bus.iter_mut().for_each(|s| *s *= gain);
    }
    limit(&mut bus, db(CEILING_DB));
    let lufs = if report { loudness(&bus)? } else { None };
    Ok(Mix { samples: bus, lufs })
}

pub fn loudness(samples: &[f32]) -> Result<Option<f64>> {
    let mut meter = ebur128::EbuR128::new(2, RATE as u32, ebur128::Mode::I)?;
    meter.add_frames_f32(samples)?;
    let v = meter.loudness_global()?;
    Ok((v.is_finite() && v > -70.0).then_some(v))
}

const BLOCK: usize = 480;

/// For each 10 ms, how much (0 to 1) the clips' sound stands above its own usual level, smoothed so
/// music dips quickly and comes back slowly. Wind and engine noise is constant, so it counts as "usual".
fn loud_parts(bus: &[f32]) -> Vec<f32> {
    let level: Vec<f32> = bus
        .chunks(BLOCK * 2)
        .map(|b| 10.0 * (b.iter().map(|s| s * s).sum::<f32>() / b.len() as f32 + 1e-9).log10())
        .collect();
    let mut heard: Vec<f32> = level.iter().copied().filter(|l| *l > -60.0).collect();
    heard.sort_by(f32::total_cmp);
    let usual = heard.get(heard.len() / 4).copied().unwrap_or(-60.0);
    let threshold = (usual + 8.0).clamp(-45.0, -20.0);
    let (mut v, mut hold) = (0f32, 0);
    let mut out: Vec<f32> = level
        .iter()
        .map(|l| {
            hold = if *l > threshold { 40 } else { hold - 1 };
            let goal = if hold > 0 { 1.0 } else { 0.0 };
            v += (goal - v) * if goal > v { 0.12 } else { 0.02 };
            v
        })
        .collect();
    out.push(v);
    out
}

/// Look-ahead peak limiter: the gain is already down when the peak arrives.
fn limit(bus: &mut [f32], ceiling: f32) {
    const WINDOW: usize = 240;
    let n = bus.len() / 2;
    let mut need = vec![1f32; n];
    let mut any = false;
    for (i, f) in bus.as_chunks::<2>().0.iter().enumerate() {
        let peak = f[0].abs().max(f[1].abs());
        if peak > ceiling {
            need[i] = ceiling / peak;
            any = true;
        }
    }
    if !any {
        return;
    }
    // Smallest gain within WINDOW on both sides, then the average over WINDOW: never above what a peak needs.
    let mut low = vec![1f32; n];
    let mut queue = std::collections::VecDeque::<usize>::new();
    for i in 0..n + WINDOW {
        if i < n {
            while queue.back().is_some_and(|&b| need[b] >= need[i]) {
                queue.pop_back();
            }
            queue.push_back(i);
        }
        if i >= WINDOW {
            let at = i - WINDOW;
            while queue.front().is_some_and(|&f| f + WINDOW < at) {
                queue.pop_front();
            }
            low[at] = need[queue[0]];
        }
    }
    let half = WINDOW / 2;
    let value = |i: i64| low[i.clamp(0, n as i64 - 1) as usize] as f64;
    let mut sum: f64 = (-(half as i64)..=half as i64).map(value).sum();
    for i in 0..n {
        let g = (sum / (2 * half + 1) as f64) as f32;
        bus[i * 2] *= g;
        bus[i * 2 + 1] *= g;
        sum += value(i as i64 + half as i64 + 1) - value(i as i64 - half as i64);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(level: f32, seconds: f64) -> Vec<f32> {
        (0..(seconds * RATE as f64) as usize)
            .flat_map(|i| [(i as f32 * 0.13).sin() * level; 2])
            .collect()
    }

    #[test]
    fn the_limiter_holds_the_ceiling_and_leaves_quiet_sound_alone() {
        let mut v = tone(0.2, 1.0);
        let quiet = v[1000];
        for i in 50_000..50_400 {
            v[i] *= 9.0;
        }
        limit(&mut v, 0.89);
        assert!(v.iter().all(|s| s.abs() <= 0.8901));
        assert_eq!(v[1000], quiet);
    }

    #[test]
    fn ducking_follows_speech_over_steady_noise() {
        let mut v = tone(0.02, 6.0);
        let loud = tone(0.4, 2.0);
        let at = 2 * RATE * 2;
        v[at..at + loud.len()].copy_from_slice(&loud);
        let d = loud_parts(&v);
        assert!(d[100] < 0.1 && d[300] > 0.9 && d[590] < 0.2, "{} {} {}", d[100], d[300], d[590]);
    }
}
