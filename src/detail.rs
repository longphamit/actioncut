//! Noise and sharpness. Noise is taken out before the grade, which would make it stronger;
//! sharpening comes last, on the picture as it will be seen.

use rayon::prelude::*;

const LUMA: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn luma(v: [f32; 3]) -> f32 {
    LUMA[0] * v[0] + LUMA[1] * v[1] + LUMA[2] * v[2]
}

fn load(px: &[u16]) -> Vec<[f32; 3]> {
    px.as_chunks::<3>().0.par_iter().with_min_len(1 << 14).map(|p| p.map(|c| c as f32 / 65535.0)).collect()
}

fn store(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16
}

/// Averages each pixel with the ones around it that look alike, so flat areas calm down and edges stay.
/// `strength` 0 to 1. `scale` is output pixels per source pixel: enlarged footage has enlarged noise.
pub fn denoise(px: &mut [u16], w: usize, h: usize, strength: f32, scale: f32) {
    if strength <= 0.0 || w < 3 || h < 3 {
        return;
    }
    let src = load(px);
    let step = scale.round().max(1.0) as usize;
    let near = |i: usize, d: isize, n: usize| (i as isize + d * step as isize).clamp(0, n as isize - 1) as usize;
    // Likeness is judged on a slightly blurred copy, or the noise itself would decide it.
    let mut guide = vec![[0f32; 3]; w * h];
    guide.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        let rows = [-1, 0, 1].map(|d| near(y, d, h) * w);
        for (x, g) in row.iter_mut().enumerate() {
            let cols = [-1, 0, 1].map(|d| near(x, d, w));
            for (r, a) in rows.iter().zip([1.0, 2.0, 1.0]) {
                for (c, b) in cols.iter().zip([1.0, 2.0, 1.0]) {
                    let s = src[r + c];
                    (0..3).for_each(|i| g[i] += s[i] * a * b / 16.0);
                }
            }
        }
    });
    let limit = 3.0 * (0.11 * strength).powi(2);
    px.par_chunks_mut(w * 3).enumerate().for_each(|(y, row)| {
        let rows = [-2, -1, 0, 1, 2].map(|d| near(y, d, h) * w);
        for (x, out) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let cols = [-2, -1, 0, 1, 2].map(|d| near(x, d, w));
            let (here, mine) = (src[y * w + x], guide[y * w + x]);
            let (mut sum, mut all) = ([0f32; 3], 0f32);
            for r in rows {
                for c in cols {
                    let g = guide[r + c];
                    let d = (g[0] - mine[0]).powi(2) + (g[1] - mine[1]).powi(2) + (g[2] - mine[2]).powi(2);
                    let k = (1.0 - d / limit).max(0.0);
                    let k = k * k;
                    let s = src[r + c];
                    (0..3).for_each(|i| sum[i] += s[i] * k);
                    all += k;
                }
            }
            // The pixel itself always counts, so `all` is at least 1.
            let calm = sum.map(|v| v / all);
            // A trace of the grain stays in the brightness, or skin and rock look like plastic; colored specks go.
            let (a, b) = (luma(here), luma(calm));
            let y = b + (a - b) * 0.15;
            *out = calm.map(|v| store(v - b + y));
        }
    });
}

/// Raises the brightness difference between each pixel and its surroundings. `amount` 0 to 2, where 1 is
/// clearly crisper. Color is left alone, faint differences (noise) count less and halos are held down.
pub fn sharpen(px: &mut [u16], w: usize, h: usize, amount: f32, scale: f32) {
    if amount <= 0.0 || w < 3 || h < 3 {
        return;
    }
    let y: Vec<f32> = px.as_chunks::<3>().0.par_iter().with_min_len(1 << 14).map(|p| luma(p.map(|c| c as f32 / 65535.0))).collect();
    let sigma = 0.9 * scale.clamp(0.7, 4.0);
    let n = (sigma * 2.5).ceil() as isize;
    let mut k: Vec<f32> = (-n..=n).map(|i| (-(i * i) as f32 / (2.0 * sigma * sigma)).exp()).collect();
    let sum: f32 = k.iter().sum();
    k.iter_mut().for_each(|v| *v /= sum);
    let mut wide = vec![0f32; w * h];
    wide.par_chunks_mut(w).zip(y.par_chunks(w)).for_each(|(to, from)| {
        // Accumulate contiguous runs in kernel order. Clamp only the edge pixels.
        for (&weight, d) in k.iter().zip(-n..) {
            let left = (-d).clamp(0, w as isize) as usize;
            let right = d.clamp(0, w as isize) as usize;
            let edge = if d < 0 { from[0] } else { from[w - 1] };
            for v in &mut to[..left] {
                *v += weight * edge;
            }
            for (v, &s) in to[left..w - right].iter_mut().zip(&from[right..w - left]) {
                *v += weight * s;
            }
            for v in &mut to[w - right..] {
                *v += weight * edge;
            }
        }
    });
    // Consume each vertical pass immediately instead of allocating a third full image.
    px.par_chunks_mut(w * 3).enumerate().for_each_init(|| vec![0f32; w], |soft, (r, row)| {
        soft.fill(0.0);
        for (&weight, d) in k.iter().zip(-n..) {
            let start = (r as isize + d).clamp(0, h as isize - 1) as usize * w;
            for (v, &s) in soft.iter_mut().zip(&wide[start..start + w]) {
                *v += weight * s;
            }
        }
        for (x, p) in row.as_chunks_mut::<3>().0.iter_mut().enumerate() {
            let i = r * w + x;
            let d = y[i] - soft[x];
            let d = d * d.abs() / (d.abs() + 0.004);
            const HALO: f32 = 0.13;
            let add = HALO * (1.7 * amount * d / HALO).tanh();
            *p = p.map(|c| store(c as f32 / 65535.0 + add));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::Stats;

    /// Two flat halves with an edge between them, and repeatable noise.
    fn picture(noise: f32, soft: usize) -> Vec<u16> {
        let mut seed = 7u32;
        let mut v = Vec::new();
        for _ in 0..120 {
            for x in 0..160usize {
                let k = ((x as f32 - 80.0) / soft.max(1) as f32 + 0.5).clamp(0.0, 1.0);
                for _ in 0..3 {
                    seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                    v.push(store(0.3 + 0.4 * k + ((seed >> 16) as f32 / 65535.0 - 0.5) * noise));
                }
            }
        }
        v
    }

    #[test]
    fn denoising_calms_flat_areas_and_keeps_the_edge() {
        let noisy = picture(0.06, 1);
        let mut px = noisy.clone();
        denoise(&mut px, 160, 120, 0.5, 1.0);
        let (a, b) = (Stats::of(&noisy, 160, 120), Stats::of(&px, 160, 120));
        assert!(b.noise.unwrap() < a.noise.unwrap() * 0.5, "{:?} {:?}", a.noise, b.noise);
        let row = |x: usize| px[(60 * 160 + x) * 3 + 1] as f32 / 65535.0;
        assert!(row(77) < 0.35 && row(83) > 0.65, "{} {}", row(77), row(83));
    }

    #[test]
    fn sharpening_steepens_edges_without_shifting_color_or_flat_areas() {
        let soft = picture(0.0, 6);
        let mut px = soft.clone();
        sharpen(&mut px, 160, 120, 1.0, 1.0);
        let (a, b) = (Stats::of(&soft, 160, 120), Stats::of(&px, 160, 120));
        assert!(b.sharpness.unwrap() > a.sharpness.unwrap(), "{:?} {:?}", a.sharpness, b.sharpness);
        assert_eq!(px[..30], soft[..30]);
        let mut none = soft.clone();
        sharpen(&mut none, 160, 120, 0.0, 1.0);
        denoise(&mut none, 160, 120, 0.0, 1.0);
        assert_eq!(none, soft);
    }
}
