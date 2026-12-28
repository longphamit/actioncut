//! Titles and subtitles: shaped and drawn once into a layer, then blended on every frame.

use crate::model::Place;
use cosmic_text::{Align, Attrs, Buffer, Color as Ink, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use rayon::prelude::*;

pub struct Style<'a> {
    pub text: &'a str,
    pub place: Place,
    /// Letter height in pixels.
    pub size: f32,
    pub color: [u8; 3],
    pub bold: bool,
    pub background: bool,
    pub font: Option<&'a str>,
}

/// Premultiplied RGBA covering only the area the text needs.
pub struct Layer {
    x: i32,
    y: i32,
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

pub struct Typesetter {
    fonts: FontSystem,
    cache: SwashCache,
    family: String,
}

const PREFERRED: &[&str] = &["Segoe UI", "Helvetica Neue", "Arial", "Noto Sans", "Liberation Sans", "DejaVu Sans"];

impl Typesetter {
    /// Reading the installed fonts is slow, so the whole program shares one.
    pub fn shared() -> std::sync::MutexGuard<'static, Typesetter> {
        static ONE: std::sync::OnceLock<std::sync::Mutex<Typesetter>> = std::sync::OnceLock::new();
        ONE.get_or_init(|| std::sync::Mutex::new(Typesetter::new())).lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The font file titles use by default, for the window's own text.
    pub fn default_font(&self) -> Option<(Vec<u8>, u32)> {
        let id = self.fonts.db().query(&cosmic_text::fontdb::Query { families: &[Family::Name(&self.family)], ..Default::default() })?;
        self.fonts.db().with_face_data(id, |data, index| (data.to_vec(), index))
    }

    fn new() -> Self {
        let fonts = FontSystem::new();
        let has = |n: &str| fonts.db().faces().any(|f| f.families.iter().any(|(name, _)| name == n));
        let family = PREFERRED.iter().find(|n| has(n)).unwrap_or(&"sans-serif").to_string();
        Typesetter { fonts, cache: SwashCache::new(), family }
    }

    pub fn draw(&mut self, s: &Style, frame_w: u32, frame_h: u32) -> Layer {
        let (fw, fh) = (frame_w as f32, frame_h as f32);
        let margin = fw.min(fh) * 0.06;
        let family = s.font.unwrap_or(&self.family).to_string();
        let attrs = Attrs::new().family(Family::Name(&family)).weight(if s.bold { Weight::BOLD } else { Weight::NORMAL });
        let align = match s.place {
            Place::TopLeft | Place::BottomLeft => Align::Left,
            Place::TopRight | Place::BottomRight => Align::Right,
            _ => Align::Center,
        };
        let room = fw - 2.0 * margin;
        let mut buffer = Buffer::new(&mut self.fonts, Metrics::new(s.size, s.size * 1.25));
        buffer.set_size(Some(room), None);
        buffer.set_text(s.text, &attrs, Shaping::Advanced, Some(align));
        buffer.shape_until_scroll(&mut self.fonts, false);
        let runs: Vec<_> = buffer.layout_runs().map(|r| (r.line_w, r.line_top + r.line_height)).collect();
        let text_w = runs.iter().map(|r| r.0).fold(0.0, f32::max);
        let text_h = runs.last().map_or(0.0, |r| r.1);

        let pad = (s.size * 0.45).ceil();
        let (w, h) = ((text_w + 2.0 * pad).ceil() as usize + 2, (text_h + 2.0 * pad).ceil() as usize + 2);
        // Where the lines' left edge sits inside the shaping width.
        let shift = match align {
            Align::Left => 0.0,
            Align::Right => room - text_w,
            _ => (room - text_w) / 2.0,
        };
        let left = margin + shift - pad;
        let top = match s.place {
            Place::Top | Place::TopLeft | Place::TopRight => margin - pad,
            Place::Center => (fh - text_h) / 2.0 - pad,
            _ => fh - margin - text_h - pad,
        };

        let mut mask = vec![0f32; w * h];
        let mut ink = vec![None::<[f32; 3]>; w * h];
        buffer.draw(&mut self.fonts, &mut self.cache, Ink::rgb(255, 255, 255), |x, y, gw, gh, c| {
            for (yy, xx) in (y..y + gh as i32).flat_map(|yy| (x..x + gw as i32).map(move |xx| (yy, xx))) {
                let (px, py) = (xx + (pad - shift).round() as i32, yy + pad as i32);
                if px >= 0 && py >= 0 && (px as usize) < w && (py as usize) < h {
                    let i = py as usize * w + px as usize;
                    let a = c.a() as f32 / 255.0;
                    mask[i] = mask[i].max(a);
                    // Emoji bring their own colors; plain glyphs arrive in the white asked for above.
                    if (c.r(), c.g(), c.b()) != (255, 255, 255) {
                        ink[i] = Some([c.r(), c.g(), c.b()].map(|v| v as f32 / 255.0));
                    }
                }
            }
        });

        // A soft dark halo keeps text readable on any footage; the box replaces it.
        let shade = if s.background { vec![0.6; w * h] } else { halo(&mask, w, h, (s.size * 0.09).max(1.0) as usize) };
        let tint = s.color.map(|c| c as f32 / 255.0);
        let px = (0..w * h)
            .map(|i| {
                let (a, c) = (mask[i], ink[i].unwrap_or(tint));
                [c[0] * a, c[1] * a, c[2] * a, a + shade[i] * (1.0 - a)]
            })
            .collect();
        Layer { x: left.round() as i32, y: top.round() as i32, w, h, px }
    }
}

fn halo(mask: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let mut m = mask.to_vec();
    for _ in 0..2 {
        m = box_blur(&m, w, h, r);
    }
    m.iter().map(|v| (v * 2.2).min(1.0) * 0.75).collect()
}

fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
    let pass = |src: &[f32], n: usize, lines: usize, step: usize, next: usize| {
        let mut out = vec![0f32; src.len()];
        for l in 0..lines {
            let at = |i: usize| l * next + i * step;
            let mut sum: f32 = (0..r.min(n)).map(|i| src[at(i)]).sum();
            for i in 0..n {
                if i + r < n {
                    sum += src[at(i + r)];
                }
                out[at(i)] = sum / (2 * r + 1) as f32;
                if i >= r {
                    sum -= src[at(i - r)];
                }
            }
        }
        out
    };
    pass(&pass(src, w, h, 1, w), h, w, w, 1)
}

impl Layer {
    pub fn blend(&self, frame: &mut [u16], fw: usize, opacity: f32) {
        if opacity <= 0.0 {
            return;
        }
        frame.par_chunks_mut(fw * 3).enumerate().for_each(|(y, row)| {
            let ly = y as i32 - self.y;
            if ly < 0 || ly as usize >= self.h {
                return;
            }
            for lx in 0..self.w {
                let x = self.x + lx as i32;
                if x < 0 || x as usize >= fw {
                    continue;
                }
                let p = self.px[ly as usize * self.w + lx];
                if p[3] <= 0.0 {
                    continue;
                }
                let keep = 1.0 - p[3] * opacity;
                for c in 0..3 {
                    let v = &mut row[x as usize * 3 + c];
                    *v = (*v as f32 * keep + p[c] * opacity * 65535.0 + 0.5).min(65535.0) as u16;
                }
            }
        });
    }
}

pub fn parse_color(s: &str) -> Option<[u8; 3]> {
    let h = s.strip_prefix('#').unwrap_or(s);
    if h.len() != 6 || !h.is_ascii() {
        return None;
    }
    let part = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?])
}
