//! Numbers about a picture, so an agent can tell what is wrong with it and whether a change helped.

use rayon::prelude::*;
use serde_json::{Value, json};

/// Brightness values are 0 to 1, as shown on screen.
#[derive(Clone, Debug, Default)]
pub struct Stats {
    pub mean: f32,
    /// 1st, 5th, 50th, 95th and 99th percentile.
    pub percentiles: [f32; 5],
    /// Share of pixels with a channel at its end, 0 to 1.
    pub clipped: f32,
    pub blocked: f32,
    pub saturation: f32,
    pub color: [f32; 3],
    /// How quickly the strongest edges change, 0 to 1. Independent of contrast and brightness.
    pub sharpness: Option<f32>,
    /// Grain in the calmest areas, in steps of 8-bit brightness.
    pub noise: Option<f32>,
    pub cast: Option<Cast>,
}

/// The white balance that would make the nearly grey things in the picture grey.
#[derive(Clone, Copy, Debug)]
pub struct Cast {
    pub temperature: f32,
    pub tint: f32,
    /// Share of the picture that looked nearly grey. A small one makes the rest a guess.
    pub share: f32,
}

fn luma(p: [f32; 3]) -> f32 {
    0.2126 * p[0] + 0.7152 * p[1] + 0.0722 * p[2]
}

impl Stats {
    pub fn of(px: &[u16], w: usize, h: usize) -> Stats {
        let px = px.as_chunks::<3>().0;
        let n = px.len().max(1);
        let mut bins = vec![0u32; 4096];
        let (mut sum, mut sat, mut clipped, mut blocked) = ([0f64; 3], 0f64, 0usize, 0usize);
        for p in px {
            let v = p.map(|c| c as f32 / 65535.0);
            let y = luma(v);
            bins[(y * 4095.0 + 0.5) as usize] += 1;
            (0..3).for_each(|i| sum[i] += v[i] as f64);
            let (hi, lo) = (v[0].max(v[1]).max(v[2]), v[0].min(v[1]).min(v[2]));
            if hi > 0.02 {
                sat += ((hi - lo) / hi) as f64;
            }
            clipped += (hi >= 0.995) as usize;
            blocked += (hi <= 0.012) as usize;
        }
        let percentiles = [0.01, 0.05, 0.5, 0.95, 0.99].map(|q| {
            let want = (n as f64 * q).ceil() as u64;
            let mut seen = 0u64;
            bins.iter().position(|b| { seen += *b as u64; seen >= want }).unwrap_or(4095) as f32 / 4095.0
        });
        let color = sum.map(|s| (s / n as f64) as f32);
        let big = w >= 32 && h >= 32;
        let y: Vec<f32> = if big { px.par_iter().with_min_len(1 << 14).map(|p| luma(p.map(|c| c as f32 / 65535.0))).collect() } else { vec![] };
        Stats {
            mean: luma(color),
            percentiles,
            clipped: clipped as f32 / n as f32,
            blocked: blocked as f32 / n as f32,
            saturation: (sat / n as f64) as f32,
            color,
            sharpness: if big { sharpness(&y, w, h) } else { None },
            noise: if big { noise(&y, w, h) } else { None },
            cast: Some(px).filter(|_| big).and_then(|p| neutral(p.iter().step_by((n / 200_000).max(1)).copied())).map(|(rgb, share)| {
                let (temperature, tint) = balance(rgb);
                Cast { temperature, tint, share }
            }),
        }
    }

    /// Percentages rounded for reading.
    pub fn report(&self) -> Value {
        let pc = |v: f32| (v as f64 * 1000.0).round() / 10.0;
        let r2 = |v: f32| (v as f64 * 100.0).round() / 100.0;
        let [p1, p5, p50, p95, p99] = self.percentiles.map(pc);
        let mut v = json!({
            "brightness": {"mean": pc(self.mean), "p1": p1, "p5": p5, "median": p50, "p95": p95, "p99": p99},
            "clipped_highlights": pc(self.clipped), "blocked_shadows": pc(self.blocked), "saturation": pc(self.saturation),
            "average_color": hex(self.color),
        });
        if let Some(s) = self.sharpness {
            v["sharpness"] = json!(pc(s));
        }
        if let Some(n) = self.noise {
            v["noise"] = json!(r2(n));
        }
        if let Some(c) = self.cast {
            v["white_balance_needed"] = json!({"temperature": r2(c.temperature), "tint": r2(c.tint), "neutral_share": pc(c.share)});
        }
        v
    }
}

pub fn hex(c: [f32; 3]) -> String {
    let [r, g, b] = c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8);
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// Share of a strong edge's change over four pixels that happens within one.
fn sharpness(y: &[f32], w: usize, h: usize) -> Option<f32> {
    let edges: Vec<(f32, f32)> = (0..h - 5)
        .into_par_iter()
        .flat_map_iter(|r| {
            (0..w - 5).step_by(2).flat_map(move |c| {
                let i = r * w + c;
                [1, w].map(|s| {
                    let v: [f32; 5] = std::array::from_fn(|k| y[i + k * s]);
                    let steepest = v.windows(2).map(|p| (p[1] - p[0]).abs()).fold(0.0, f32::max);
                    ((v[4] - v[0]).abs(), steepest)
                })
            })
        })
        .filter(|(wide, _)| *wide > 0.08)
        .collect();
    if edges.len() < 50 {
        return None;
    }
    let mut all = edges;
    let keep = (all.len() / 5).max(50);
    all.select_nth_unstable_by(keep - 1, |a, b| b.0.total_cmp(&a.0));
    let (wide, steep) = all[..keep].iter().fold((0f64, 0f64), |s, e| (s.0 + e.0 as f64, s.1 + e.1 as f64));
    // An even ramp over the four steps gives 0.25: no visible edge at all.
    Some((((steep / wide) as f32 - 0.25) / 0.75).clamp(0.0, 1.0))
}

/// Immerkaer's operator, which ignores even slopes, on small blocks. The calmest tenth has no texture of its own.
fn noise(y: &[f32], w: usize, h: usize) -> Option<f32> {
    const B: usize = 16;
    let mut found: Vec<f32> = (0..(h - 2) / B)
        .into_par_iter()
        .flat_map_iter(|by| {
            (0..(w - 2) / B).filter_map(move |bx| {
                let (mut sum, mut mean) = (0f32, 0f32);
                for r in 0..B {
                    for c in 0..B {
                        let i = (by * B + r + 1) * w + bx * B + c + 1;
                        let v = y[i - w - 1] - 2.0 * y[i - w] + y[i - w + 1] - 2.0 * y[i - 1] + 4.0 * y[i] - 2.0 * y[i + 1] + y[i + w - 1] - 2.0 * y[i + w] + y[i + w + 1];
                        sum += v.abs();
                        mean += y[i];
                    }
                }
                let n = (B * B) as f32;
                // At the ends the noise is cut off and would read as none.
                (0.04..0.96).contains(&(mean / n)).then_some(sum / n * (std::f32::consts::PI / 2.0).sqrt() / 6.0 * 255.0)
            })
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    let at = found.len() / 10;
    Some(*found.select_nth_unstable_by(at, f32::total_cmp).1)
}

const GAMMA: f32 = 2.4;

/// The average light of the things that look nearly grey, found by moving toward it in ever smaller circles.
/// Returns linear RGB and the share of the picture it rests on.
pub fn neutral(px: impl Iterator<Item = [u16; 3]>) -> Option<([f32; 3], f32)> {
    let mut all = 0usize;
    let light: Vec<[f32; 3]> = px
        .inspect(|_| all += 1)
        .map(|p| p.map(|c| c as f32 / 65535.0))
        // Clipped or very dark pixels have lost their color.
        .filter(|v| v.iter().all(|c| *c < 0.97) && v.iter().any(|c| *c > 0.1))
        .map(|v| v.map(|c| c.max(0.004).powf(GAMMA)))
        .collect();
    if light.len() < 100 {
        return None;
    }
    let mut gain = [0f32; 2];
    for step in 0..14 {
        let width = (0.55 * 0.82f32.powi(step)).max(0.12);
        let (mut sum, mut weight) = ([0f64; 2], 0f64);
        for v in &light {
            let d = [(v[0] / v[1]).ln() - gain[0], (v[2] / v[1]).ln() - gain[1]];
            // Far from plain white, a large even area is more likely colored than badly lit, and whites are bright.
            let far = ((v[0] / v[1]).ln().powi(2) + (v[2] / v[1]).ln().powi(2)) / (2.0 * 0.45 * 0.45);
            let k = (-(d[0] * d[0] + d[1] * d[1] + (d[0] - d[1]).powi(2)) / (2.0 * width * width) - far).exp() * v[1].sqrt();
            let k = k as f64;
            sum[0] += d[0] as f64 * k;
            sum[1] += d[1] as f64 * k;
            weight += k;
        }
        if weight < 1.0 {
            return None;
        }
        (0..2).for_each(|i| gain[i] += (sum[i] / weight) as f32);
    }
    let near = light.iter().filter(|v| ((v[0] / v[1]).ln() - gain[0]).hypot((v[2] / v[1]).ln() - gain[1]) < 0.18);
    let share = near.count() as f32 / all as f32;
    Some(([gain[0].exp(), 1.0, gain[1].exp()], share))
}

/// Temperature and tint that turn this linear color grey, with the gains `grade` uses for them.
pub fn balance([r, g, b]: [f32; 3]) -> (f32, f32) {
    // gain_r * r = gain_g * g = gain_b * b, solved for the two unknowns.
    let (a1, b1, c1) = (0.35 * r, 0.1 * r + 0.25 * g, g - r);
    let (a2, b2, c2) = (-0.35 * b, 0.1 * b + 0.25 * g, g - b);
    let det = a1 * b2 - a2 * b1;
    if det.abs() < 1e-9 {
        return (0.0, 0.0);
    }
    (((c1 * b2 - c2 * b1) / det).clamp(-1.0, 1.0), ((a1 * c2 - a2 * c1) / det).clamp(-1.0, 1.0))
}

pub fn linear(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v.max(0.004).powf(GAMMA))
}

/// Average color of a small spot, wide enough that grain does not decide it. x and y are fractions.
pub fn spot(px: &[u16], w: usize, h: usize, x: f64, y: f64) -> [f32; 3] {
    let r = (w.min(h) / 200).max(1);
    let near = |v: f64, n: usize| {
        let c = ((v * n as f64) as usize).min(n - 1);
        c.saturating_sub(r)..(c + r + 1).min(n)
    };
    let (rows, cols) = (near(y, h), near(x, w));
    let n = (rows.len() * cols.len()) as f32;
    let mut sum = [0f32; 3];
    for row in rows {
        for c in cols.clone() {
            (0..3).for_each(|i| sum[i] += px[(row * w + c) * 3 + i] as f32 / 65535.0);
        }
    }
    sum.map(|s| s / n)
}

/// Part of a picture. `region` is x, y, width, height as fractions of it.
pub fn crop(px: &[u16], w: usize, h: usize, region: [f64; 4]) -> (Vec<u16>, usize, usize) {
    let span = |at: f64, size: f64, n: usize| {
        let a = ((at * n as f64).round() as usize).min(n - 1);
        (a, ((size * n as f64).round() as usize).clamp(1, n - a))
    };
    let ((x, cw), (y, ch)) = (span(region[0], region[2], w), span(region[1], region[3], h));
    ((y..y + ch).flat_map(|r| px[(r * w + x) * 3..][..cw * 3].iter().copied()).collect(), cw, ch)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::grade::Grade;
    use crate::model::{Clip, Color};

    fn scene(cast: [f32; 3]) -> Vec<u16> {
        // Mostly grey steps, with a quarter of strong green that must not count as grey.
        (0..200 * 200)
            .flat_map(|i| {
                let k = 0.15 + 0.6 * ((i % 200) as f32 / 200.0);
                let c = if i % 4 == 0 { [k * 0.4, k, k * 0.2] } else { [k; 3] };
                std::array::from_fn::<u16, 3, _>(|n| (c[n] * cast[n] * 65535.0) as u16)
            })
            .collect()
    }

    #[test]
    fn the_suggested_white_balance_makes_greys_grey() {
        for cast in [[1.0, 0.93, 0.82], [0.85, 0.95, 1.0], [0.95, 1.0, 0.93]] {
            let mut px = scene(cast);
            let c = Stats::of(&px, 200, 200).cast.unwrap();
            assert!(c.share > 0.5, "{c:?}");
            let clip = Clip { color: Color { temperature: c.temperature, tint: c.tint, ..Default::default() }, ..Clip::new(1, "a".into(), 1.0) };
            Grade::new(&clip).unwrap().unwrap().apply(&mut px);
            let p = &px[(200 * 100 + 101) * 3..][..3];
            let (lo, hi) = (*p.iter().min().unwrap() as f32, *p.iter().max().unwrap() as f32);
            assert!(hi / lo < 1.02, "{cast:?}: {p:?} after {c:?}");
        }
        let c = Stats::of(&scene([1.0; 3]), 200, 200).cast.unwrap();
        assert!(c.temperature.abs() < 0.03 && c.tint.abs() < 0.03, "{c:?}");
    }

    #[test]
    fn brightness_ends_and_regions_are_read_right() {
        let mut px = vec![0u16; 100 * 100 * 3];
        px[50 * 100 * 3..].fill(65535);
        let s = Stats::of(&px, 100, 100);
        assert!((s.clipped - 0.5).abs() < 1e-3 && (s.blocked - 0.5).abs() < 1e-3 && (s.mean - 0.5).abs() < 1e-3);
        let (part, w, h) = crop(&px, 100, 100, [0.2, 0.5, 0.1, 0.25]);
        assert_eq!((w, h), (10, 25));
        assert!(part.iter().all(|v| *v == 65535));
        assert_eq!(crop(&px, 100, 100, [1.0, 1.0, 0.5, 0.5]).1, 1);
    }
}
