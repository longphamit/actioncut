//! Color: 3D LUTs and the basic corrections, on 16-bit RGB so 10-bit log footage keeps its steps.

use crate::looks::{self, Look};
use crate::model::{Clip, Color, ColorLook};
use anyhow::{Context, Result, bail};
use rayon::prelude::*;
use std::path::Path;

pub struct Lut3 {
    size: usize,
    min: [f32; 3],
    max: [f32; 3],
    /// Red changes fastest, as in the .cube file.
    data: Vec<[f32; 3]>,
}

impl Lut3 {
    pub fn load(path: &Path) -> Result<Self> {
        let text = std::fs::read_to_string(path).with_context(|| format!("cannot read LUT {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("{} is not a usable .cube file", path.display()))
    }

    pub fn parse(text: &str) -> Result<Self> {
        let (mut size, mut min, mut max, mut data) = (0usize, [0.0; 3], [1.0; 3], Vec::new());
        let three = |parts: &[&str]| -> Result<[f32; 3]> {
            if parts.len() < 3 {
                bail!("a line has fewer than three numbers");
            }
            Ok([parts[0].parse()?, parts[1].parse()?, parts[2].parse()?])
        };
        for line in text.trim_start_matches('\u{feff}').lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            match parts.first() {
                None => {}
                Some(&"LUT_3D_SIZE") => size = parts.get(1).context("LUT_3D_SIZE has no value")?.parse()?,
                Some(&"LUT_1D_SIZE") => bail!("it is a 1D LUT; a 3D LUT is needed"),
                Some(&"DOMAIN_MIN") => min = three(&parts[1..])?,
                Some(&"DOMAIN_MAX") => max = three(&parts[1..])?,
                Some(w) if w.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '.' || c == '+') => data.push(three(&parts)?),
                _ => {}
            }
        }
        if !(2..=256).contains(&size) || data.len() != size * size * size {
            bail!("expected {size}x{size}x{size} colors, found {}", data.len());
        }
        if (0..3).any(|i| max[i] <= min[i]) {
            bail!("its domain is empty");
        }
        Ok(Lut3 { size, min, max, data })
    }

    /// Tetrahedral interpolation: keeps greys neutral, which trilinear does not quite do.
    #[inline]
    pub fn apply(&self, rgb: [f32; 3]) -> [f32; 3] {
        let n = self.size;
        let (mut base, mut f) = ([0usize; 3], [0f32; 3]);
        for i in 0..3 {
            let v = ((rgb[i] - self.min[i]) / (self.max[i] - self.min[i])).clamp(0.0, 1.0) * (n - 1) as f32;
            base[i] = (v as usize).min(n - 2);
            f[i] = v - base[i] as f32;
        }
        let at = |r: usize, g: usize, b: usize| self.data[(base[0] + r) + (base[1] + g) * n + (base[2] + b) * n * n];
        let (r, g, b) = (f[0], f[1], f[2]);
        let (c0, c1) = (at(0, 0, 0), at(1, 1, 1));
        // The two corners on the way from black to white, and the order the axes are walked in.
        let (a, d, w) = if r >= g {
            if g >= b {
                (at(1, 0, 0), at(1, 1, 0), [r, g, b])
            } else if r >= b {
                (at(1, 0, 0), at(1, 0, 1), [r, b, g])
            } else {
                (at(0, 0, 1), at(1, 0, 1), [b, r, g])
            }
        } else if b >= g {
            (at(0, 0, 1), at(0, 1, 1), [b, g, r])
        } else if b >= r {
            (at(0, 1, 0), at(0, 1, 1), [g, b, r])
        } else {
            (at(0, 1, 0), at(1, 1, 0), [g, r, b])
        };
        let k = [1.0 - w[0], w[0] - w[1], w[1] - w[2], w[2]];
        std::array::from_fn(|i| c0[i] * k[0] + a[i] * k[1] + d[i] * k[2] + c1[i] * k[3])
    }
}

/// A clip's whole grade, prepared once per clip.
pub struct Grade {
    lut: Option<Lut3>,
    /// Exposure, white balance and contrast act on one channel each, so they fit in tables.
    basic: Option<[Vec<f32>; 3]>,
    /// What the shadows and highlights settings multiply a pixel by, by its brightness.
    tone: Option<Vec<f32>>,
    saturation: f32,
    curves: Option<[Vec<f32>; 3]>,
}

const GAMMA: f32 = 2.4;
const PIVOT: f32 = 0.42;

/// The clip's own color with its look on top. Strength interpolates between neutral and the chosen look.
pub fn with_look(manual: &Color, look: ColorLook, strength: f32) -> Color {
    let Some(l) = looks::find(look).map(|l| l.color) else { return *manual };
    let s = strength.clamp(0.0, 1.0);
    Color {
        exposure: manual.exposure + l.exposure * s,
        contrast: manual.contrast * (1.0 + (l.contrast - 1.0) * s),
        saturation: manual.saturation * (1.0 + (l.saturation - 1.0) * s),
        temperature: manual.temperature + l.temperature * s,
        tint: manual.tint + l.tint * s,
        // Past these ends tones would trade places.
        highlights: (manual.highlights + l.highlights * s).clamp(-1.0, 1.0),
        shadows: (manual.shadows + l.shadows * s).clamp(-1.0, 1.0),
    }
}

/// The part of a look that treats dark and light tones of a channel differently. Black and white stay, but for the fade.
fn tone_look(l: &Look, channel: usize, s: f32, v: f32) -> f32 {
    let (dark, light) = (6.75 * v * (1.0 - v) * (1.0 - v), 6.75 * v * v * (1.0 - v));
    let toned = v + s * (l.dark[channel] * dark + l.light[channel] * light);
    let fade = l.fade * s;
    (fade + toned * (1.0 - fade)).clamp(0.0, 1.0)
}

impl Grade {
    pub fn new(clip: &Clip) -> Result<Option<Self>> {
        let c = &with_look(&clip.color, clip.look, clip.look_strength);
        let basic = ((c.exposure, c.contrast, c.temperature, c.tint) != (0.0, 1.0, 0.0, 0.0)).then(|| {
            // Warm lifts red and lowers blue; magenta lowers green.
            let gain = [1.0 + 0.35 * c.temperature + 0.1 * c.tint, 1.0 - 0.25 * c.tint, 1.0 - 0.35 * c.temperature + 0.1 * c.tint];
            // Keep the brightness of a grey where it was.
            let luma = 0.2126 * gain[0] + 0.7152 * gain[1] + 0.0722 * gain[2];
            gain.map(|g| {
                let k = 2f32.powf(c.exposure) * g / luma;
                (0..=65535u32)
                    .into_par_iter()
                    .map(|i| {
                        let v = ((i as f32 / 65535.0).powf(GAMMA) * k).powf(1.0 / GAMMA);
                        contrast(v, c.contrast)
                    })
                    .collect()
            })
        });
        let tone = (c.shadows != 0.0 || c.highlights != 0.0).then(|| {
            // Each end can be opened up further than it can be pressed together, or tones would trade places.
            let k = |v: f32, open: bool| v * if open { 2.0 } else { 0.9 };
            let (s, h) = (k(c.shadows, c.shadows > 0.0), k(c.highlights, c.highlights < 0.0));
            (0..=65535u32)
                .map(|i| {
                    let y = i.max(1) as f32 / 65535.0;
                    1.0 + (1.0 - y) * (s * (1.0 - y).powi(2) + h * y * y)
                })
                .collect()
        });
        let own = &clip.curves;
        let strength = clip.look_strength.clamp(0.0, 1.0);
        let toned = looks::find(clip.look).filter(|l| strength > 0.0 && (l.dark != [0.0; 3] || l.light != [0.0; 3] || l.fade != 0.0));
        let curves = (toned.is_some() || [&own.all, &own.red, &own.green, &own.blue].iter().any(|c| !c.is_empty())).then(|| {
            let all = curve(&own.all);
            [(0, &own.red), (1, &own.green), (2, &own.blue)].map(|(n, c)| {
                let one = curve(c);
                (0..=65535u32)
                    .map(|i| {
                        let v = i as f32 / 65535.0;
                        one(all(toned.map_or(v, |l| tone_look(l, n, strength, v))))
                    })
                    .collect()
            })
        });
        let lut = clip.lut.as_deref().map(Lut3::load).transpose()?;
        if lut.is_none() && basic.is_none() && tone.is_none() && curves.is_none() && c.saturation == 1.0 {
            return Ok(None);
        }
        Ok(Some(Grade { lut, basic, tone, saturation: c.saturation, curves }))
    }

    pub fn apply(&self, pixels: &mut [u16]) {
        pixels.par_chunks_mut(3 * 4096).for_each(|chunk| {
            for px in chunk.as_chunks_mut::<3>().0 {
                let look_up = |t: &[f32], v: f32| t[(v.clamp(0.0, 1.0) * 65535.0 + 0.5) as usize];
                let mut v = match (&self.lut, &self.basic) {
                    // Without a LUT the original u16 is already the exact table index.
                    (None, Some(c)) => std::array::from_fn(|i| c[i][px[i] as usize]),
                    (lut, basic) => {
                        let mut v = px.map(|c| c as f32 / 65535.0);
                        if let Some(l) = lut { v = l.apply(v); }
                        if let Some(c) = basic { v = std::array::from_fn(|i| look_up(&c[i], v[i])); }
                        v
                    }
                };
                if let Some(t) = &self.tone {
                    let k = look_up(t, 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2]);
                    v = v.map(|c| c * k);
                }
                if self.saturation != 1.0 {
                    let y = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
                    v = v.map(|c| y + (c - y) * self.saturation);
                }
                if let Some(c) = &self.curves {
                    v = std::array::from_fn(|i| look_up(&c[i], v[i]));
                }
                *px = v.map(|c| (c.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16);
            }
        });
    }
}

/// An S-curve through black, the pivot and white, so contrast never clips by itself.
fn contrast(v: f32, k: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v < PIVOT { PIVOT * (v / PIVOT).powf(k) } else { 1.0 - (1.0 - PIVOT) * ((1.0 - v) / (1.0 - PIVOT)).powf(k) }
}

/// A smooth line through the points that never swings past them (Fritsch and Carlson's monotone cubic).
pub fn curve(points: &[[f32; 2]]) -> impl Fn(f32) -> f32 + Sync + use<> {
    let mut p = points.to_vec();
    if p.first().is_none_or(|a| a[0] > 0.0) {
        p.insert(0, [0.0, 0.0]);
    }
    if p.last().is_none_or(|a| a[0] < 1.0) {
        p.push([1.0, 1.0]);
    }
    let n = p.len();
    let slope: Vec<f32> = p.windows(2).map(|a| (a[1][1] - a[0][1]) / (a[1][0] - a[0][0])).collect();
    let mut m: Vec<f32> = (0..n)
        .map(|i| match i {
            0 => slope[0],
            i if i == n - 1 => slope[n - 2],
            i if slope[i - 1] * slope[i] <= 0.0 => 0.0,
            i => (slope[i - 1] + slope[i]) / 2.0,
        })
        .collect();
    for i in 0..n - 1 {
        if slope[i] == 0.0 {
            (m[i], m[i + 1]) = (0.0, 0.0);
            continue;
        }
        let (a, b) = (m[i] / slope[i], m[i + 1] / slope[i]);
        let d = a * a + b * b;
        if d > 9.0 {
            let t = 3.0 / d.sqrt();
            (m[i], m[i + 1]) = (t * a * slope[i], t * b * slope[i]);
        }
    }
    move |x| {
        let x = x.clamp(0.0, 1.0);
        let i = p[1..n - 1].iter().take_while(|a| a[0] <= x).count();
        let w = p[i + 1][0] - p[i][0];
        let t = (x - p[i][0]) / w;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p[i][1] + (t3 - 2.0 * t2 + t) * w * m[i] + (3.0 * t2 - 2.0 * t3) * p[i + 1][1] + (t3 - t2) * w * m[i + 1];
        y.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Color, Curves};

    fn graded(color: Color, curves: Curves, mut px: [u16; 6]) -> [u16; 6] {
        if let Some(g) = Grade::new(&Clip { color, curves, ..Clip::new(1, "a".into(), 1.0) }).unwrap() {
            g.apply(&mut px);
        }
        px
    }

    #[test]
    fn shadows_and_highlights_move_their_own_end_and_never_swap_tones() {
        let px = [8000u16, 8000, 8000, 58000, 58000, 58000];
        let run = |shadows, highlights| graded(Color { shadows, highlights, ..Default::default() }, Curves::default(), px);
        let up = run(1.0, 0.0);
        assert!(up[0] > 14000 && up[3] < 59000, "{up:?}");
        let down = run(0.0, -1.0);
        assert!(down[3] < 50000 && down[0] > 7000, "{down:?}");
        for (s, h) in [(1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (-1.0, -1.0)] {
            let line: Vec<u16> = (0..=255u16).map(|i| graded(Color { shadows: s, highlights: h, ..Default::default() }, Curves::default(), [i * 257; 6])[0]).collect();
            assert!(line.windows(2).all(|w| w[1] >= w[0]), "{s} {h}");
            assert_eq!((line[0], line[255]), (0, 65535));
        }
    }

    #[test]
    fn curves_pass_through_their_points() {
        let f = curve(&[[0.25, 0.15], [0.75, 0.85]]);
        for (x, y) in [(0.0, 0.0), (0.25, 0.15), (0.75, 0.85), (1.0, 1.0)] {
            assert!((f(x) - y).abs() < 1e-5);
        }
        assert!((0..100).all(|i| f((i + 1) as f32 / 100.0) >= f(i as f32 / 100.0)));
        assert!((curve(&[])(0.37) - 0.37).abs() < 1e-6);
        let blue = Curves { blue: vec![[0.5, 0.7]], ..Default::default() };
        let px = graded(Color::default(), blue, [32768; 6]);
        assert!(px[0].abs_diff(32768) < 3 && px[2] > 45000, "{px:?}");
    }

    fn cube(f: impl Fn([f32; 3]) -> [f32; 3]) -> Lut3 {
        let n = 9;
        let mut s = format!("TITLE \"t\"\nLUT_3D_SIZE {n}\n");
        for b in 0..n {
            for g in 0..n {
                for r in 0..n {
                    let v = f([r, g, b].map(|c| c as f32 / (n - 1) as f32));
                    s += &format!("{} {} {}\n", v[0], v[1], v[2]);
                }
            }
        }
        Lut3::parse(&s).unwrap()
    }

    #[test]
    fn linear_luts_are_reproduced_exactly_in_every_tetrahedron() {
        let f = |v: [f32; 3]| [0.5 * v[0] + 0.3 * v[1], v[2], 0.2 * v[0] + 0.7 * v[1] + 0.1 * v[2]];
        let l = cube(f);
        for v in [[0.9, 0.5, 0.1], [0.9, 0.1, 0.5], [0.5, 0.1, 0.9], [0.1, 0.5, 0.9], [0.1, 0.9, 0.5], [0.5, 0.9, 0.1], [1.0, 1.0, 1.0], [0.0; 3]] {
            let (got, want) = (l.apply(v), f(v));
            assert!((0..3).all(|i| (got[i] - want[i]).abs() < 1e-5), "{v:?}: {got:?} is not {want:?}");
        }
    }

    #[test]
    fn a_short_cube_file_is_refused() {
        assert!(Lut3::parse("LUT_3D_SIZE 3\n0 0 0\n").is_err());
        assert!(Lut3::parse("hello").is_err());
    }

    #[test]
    fn corrections_move_the_right_way() {
        let run = |c: Color| {
            let mut px = [20000u16, 20000, 20000, 45000, 20000, 9000];
            px = graded(c, Curves::default(), px);
            px
        };
        let same = run(Color::default());
        assert_eq!(same, [20000, 20000, 20000, 45000, 20000, 9000]);
        assert!(run(Color { exposure: 1.0, ..Default::default() })[0] > 25000);
        let warm = run(Color { temperature: 0.5, ..Default::default() });
        assert!(warm[0] > warm[1] && warm[1] > warm[2]);
        let grey = run(Color { saturation: 0.0, ..Default::default() });
        assert!(grey[3] == grey[4] && grey[4] == grey[5]);
        let hard = run(Color { contrast: 1.6, ..Default::default() });
        assert!(hard[0] < 20000 && hard[3] > 45000);
    }

    #[test]
    fn look_strength_preserves_manual_controls_and_can_be_disabled() {
        let manual = Color { exposure: 0.3, temperature: 0.1, ..Color::default() };
        for l in looks::LOOKS {
            assert_eq!(with_look(&manual, l.look, 0.0), manual);
            assert_ne!(with_look(&manual, l.look, 1.0), manual);
            for channel in 0..3 {
                let line: Vec<f32> = (0..=100).map(|i| tone_look(l, channel, 1.0, i as f32 / 100.0)).collect();
                assert!(line.windows(2).all(|w| w[1] > w[0]), "{}", l.name);
            }
        }
        assert_eq!(with_look(&manual, ColorLook::None, 1.0), manual);
        let bw = with_look(&manual, ColorLook::BlackWhite, 1.0);
        assert_eq!(bw.saturation, 0.0);
        assert_eq!(with_look(&manual, ColorLook::BlackWhite, 0.5).saturation, 0.5);
        assert_eq!(manual.exposure, 0.3);
    }
}
