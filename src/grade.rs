//! Color: 3D LUTs and the basic corrections, on 16-bit RGB so 10-bit log footage keeps its steps.

use crate::model::{Color, ColorLook};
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
    curves: Option<[Vec<f32>; 3]>,
    saturation: f32,
}

const GAMMA: f32 = 2.4;
const PIVOT: f32 = 0.42;

/// Original, restrained looks. Strength interpolates between neutral and the chosen look.
pub fn with_look(manual: &Color, look: ColorLook, strength: f32) -> Color {
    let (exposure, contrast, saturation, temperature, tint) = match look {
        ColorLook::None => (0.0, 1.0, 1.0, 0.0, 0.0),
        ColorLook::Cinematic => (-0.08, 1.20, 0.82, -0.10, 0.03),
        ColorLook::Warm => (0.04, 1.08, 1.06, 0.25, 0.02),
        ColorLook::Cool => (0.0, 1.10, 0.90, -0.25, -0.02),
        ColorLook::Vintage => (0.06, 0.83, 0.78, 0.16, 0.04),
        ColorLook::Vibrant => (0.03, 1.10, 1.28, 0.04, 0.0),
        ColorLook::BlackWhite => (0.0, 1.15, 0.0, 0.0, 0.0),
    };
    let s = strength.clamp(0.0, 1.0);
    Color {
        exposure: manual.exposure + exposure * s,
        contrast: manual.contrast * (1.0 + (contrast - 1.0) * s),
        saturation: manual.saturation * (1.0 + (saturation - 1.0) * s),
        temperature: manual.temperature + temperature * s,
        tint: manual.tint + tint * s,
    }
}

impl Grade {
    pub fn new(lut: Option<&Path>, c: &Color) -> Result<Option<Self>> {
        let plain = Color { saturation: c.saturation, ..Default::default() };
        let curves = (*c != plain).then(|| {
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
        let lut = lut.map(Lut3::load).transpose()?;
        if lut.is_none() && curves.is_none() && c.saturation == 1.0 {
            return Ok(None);
        }
        Ok(Some(Grade { lut, curves, saturation: c.saturation }))
    }

    pub fn apply(&self, pixels: &mut [u16]) {
        pixels.par_chunks_mut(3 * 4096).for_each(|chunk| {
            for px in chunk.as_chunks_mut::<3>().0 {
                let mut v = px.map(|c| c as f32 / 65535.0);
                if let Some(l) = &self.lut {
                    v = l.apply(v);
                }
                if let Some(c) = &self.curves {
                    v = std::array::from_fn(|i| c[i][(v[i].clamp(0.0, 1.0) * 65535.0 + 0.5) as usize]);
                }
                if self.saturation != 1.0 {
                    let y = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
                    v = v.map(|c| y + (c - y) * self.saturation);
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

#[cfg(test)]
mod tests {
    use super::*;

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
            if let Some(g) = Grade::new(None, &c).unwrap() {
                g.apply(&mut px);
            }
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
        for look in [ColorLook::Cinematic, ColorLook::Warm, ColorLook::Cool, ColorLook::Vintage, ColorLook::Vibrant, ColorLook::BlackWhite] {
            assert_eq!(with_look(&manual, look, 0.0), manual);
            assert_ne!(with_look(&manual, look, 1.0), manual);
        }
        assert_eq!(with_look(&manual, ColorLook::None, 1.0), manual);
        let bw = with_look(&manual, ColorLook::BlackWhite, 1.0);
        assert_eq!(bw.saturation, 0.0);
        assert_eq!(with_look(&manual, ColorLook::BlackWhite, 0.5).saturation, 0.5);
        assert_eq!(manual.exposure, 0.3);
    }
}
