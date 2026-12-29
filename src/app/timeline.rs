//! The timeline: drawing, dragging, trimming and dropping.

use super::{App, theme};
use super::loader::Job;
use crate::edit::{self, Span};
use crate::media::{self, AUDIO_EXT};
use crate::model::*;
use eframe::egui::{self, Align2, Color32, CursorIcon, FontId, Pos2, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::path::{Path, PathBuf};

const RULER: f32 = 22.0;
const NAMES: f32 = 78.0;
const EDGE: f32 = 7.0;
const GAP: f32 = 4.0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Title,
    Overlay,
    Main,
    Music,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Body,
    Left,
    Right,
}

struct Item {
    kind: Kind,
    index: usize,
    id: u32,
    rect: Rect,
}

pub enum Drag {
    Seek,
    /// Drawing a box around items to choose them. Kept in time, as the timeline can scroll meanwhile.
    Area { from: (f64, f32), moved: bool, keep: Vec<u32> },
    /// Reordering a main clip; nothing changes until it is dropped. `moved` tells it from a click.
    Order { id: u32, moved: bool },
    /// Changing an item in place, from the project as it was when the drag began.
    Change { id: u32, kind: Kind2, original: Box<Project>, from: f64 },
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind2 {
    Move,
    Left,
    Right,
}

struct Row {
    kind: Kind,
    name: &'static str,
    top: f32,
    lane: f32,
    height: f32,
}

fn color(kind: Kind) -> Color32 {
    match kind {
        Kind::Title => Color32::from_rgb(150, 98, 190),
        Kind::Overlay => Color32::from_rgb(200, 125, 50),
        Kind::Main => Color32::from_rgb(48, 98, 150),
        Kind::Music => Color32::from_rgb(45, 135, 95),
    }
}

fn spans(p: &Project, kind: Kind, layout: &[Placed], end: f64) -> Vec<Span> {
    match kind {
        Kind::Title => p.titles.iter().map(|t| Span { id: t.id, start: t.at, end: t.at + t.duration }).collect(),
        Kind::Overlay => {
            p.overlays.iter().map(|o| Span { id: o.clip.id, start: o.at, end: o.at + p.seconds(p.clip_len(&o.clip)) }).collect()
        }
        Kind::Music => {
            p.music.iter().map(|m| Span { id: m.id, start: m.at, end: m.duration.map_or(end.max(m.at + 1.0), |d| m.at + d) }).collect()
        }
        Kind::Main => layout
            .iter()
            .map(|l| Span { id: p.clips[l.index].id, start: p.seconds(l.start), end: p.seconds(l.start + l.len) })
            .collect(),
    }
}

pub fn time_text(t: f64) -> String {
    let t = t.max(0.0);
    format!("{:02}:{:04.1}", (t / 60.0) as u32, (t * 10.0).floor() / 10.0 % 60.0)
}

impl App {
    pub fn timeline(&mut self, ui: &mut egui::Ui) {
        let area = ui.available_rect_before_wrap();
        let view = Rect::from_min_max(pos2(area.left() + NAMES, area.top()), area.max);
        let layout = self.p.layout();
        let end = self.p.seconds(layout.last().map_or(0, |l| l.start + l.len));
        if self.fit_timeline {
            self.fit_timeline = false;
            let total = end.max(5.0);
            self.scale = ((view.width() - 40.0) / total as f32).clamp(0.5, 400.0);
            self.scroll = 0.0;
        }

        // Rows from top to bottom, taller where items overlap.
        let mut rows = Vec::new();
        let mut placed = Vec::new();
        let mut y = area.top() + RULER + GAP;
        for (kind, name, lane) in [(Kind::Title, "Chữ", 24.0), (Kind::Overlay, "Lớp trên", 40.0), (Kind::Main, "Video chính", 62.0), (Kind::Music, "Nhạc", 28.0)] {
            let s = spans(&self.p, kind, &layout, end);
            let (lanes, count) = if kind == Kind::Main { (vec![0; s.len()], 1) } else { edit::lanes(&s) };
            let height = lane * count as f32 + GAP * (count - 1) as f32;
            rows.push(Row { kind, name, top: y, lane, height });
            placed.push((s, lanes));
            y += height + GAP;
        }
        let x = |app: &App, t: f64| view.left() + (t as f32 * app.scale) - app.scroll;
        let t = |app: &App, px: f32| ((px - view.left() + app.scroll) / app.scale) as f64;

        let r = ui.interact(area, ui.scope_id().with("timeline"), Sense::click_and_drag());
        self.zoom_and_scroll(ui, &r, view, end as f32);
        let paint = ui.painter().with_clip_rect(area);
        paint.rect_filled(area, 10.0, theme::PANEL);

        let mut items = Vec::new();
        for (row, (s, lanes)) in rows.iter().zip(&placed) {
            let back = Rect::from_min_size(pos2(area.left(), row.top), vec2(area.width(), row.height));
            paint.rect_filled(back.shrink2(vec2(4.0, 0.0)), 6.0, Color32::from_rgb(34, 36, 46));
            paint.text(back.left_center() + vec2(12.0, 0.0), Align2::LEFT_CENTER, row.name, FontId::proportional(12.0), Color32::from_gray(165));
            for (index, (s, lane)) in s.iter().zip(lanes).enumerate() {
                let top = row.top + *lane as f32 * (row.lane + GAP);
                let rect = Rect::from_min_max(pos2(x(self, s.start), top), pos2(x(self, s.end).max(x(self, s.start) + 3.0), top + row.lane));
                items.push(Item { kind: row.kind, index, id: s.id, rect });
            }
        }
        let clip = ui.painter().with_clip_rect(view);
        for i in &items {
            if i.rect.intersects(view) {
                self.draw_item(&clip, i, view);
            }
        }
        self.draw_transitions(&clip, &rows, &layout, |s| x(self, s));
        self.draw_ruler(&clip, view, |app, s| x(app, s));

        // Pointer: what is under it, and what a press starts.
        let hit = |p: Pos2| {
            // Later clips are drawn on top where a transition overlaps them.
            let i = items.iter().rev().find(|i| i.rect.contains(p) && view.contains(p))?;
            let edge = EDGE.min(i.rect.width() / 3.0);
            let part = if p.x < i.rect.left() + edge { Part::Left } else if p.x > i.rect.right() - edge { Part::Right } else { Part::Body };
            Some((i.kind, i.id, part))
        };
        let pointer = ui.input(|i| i.pointer.latest_pos());
        if let Some(p) = pointer.filter(|_| r.hovered() && self.drag.is_none()) {
            match hit(p) {
                Some((_, _, Part::Left | Part::Right)) => ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal),
                Some(_) => ui.ctx().set_cursor_icon(CursorIcon::Grab),
                None => {}
            }
        }
        // A quick click can press and release within one frame, so look at the press itself.
        if r.hovered() && ui.input(|i| i.pointer.primary_pressed())
            && let Some(p) = pointer.filter(|p| view.contains(*p))
        {
            // Ends typing in a field, so that the shortcut keys work again.
            ui.memory_mut(|m| m.focused().inspect(|id| m.surrender_focus(*id)));
            let what = if p.y < area.top() + RULER { None } else { hit(p) };
            let (add, up_to) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
            match what {
                None if p.y < area.top() + RULER => {
                    // Several clips stay chosen while the person looks along the video.
                    if self.chosen().len() < 2 {
                        self.selected = None;
                    }
                    self.drag = Some(Drag::Seek);
                }
                None => {
                    let keep = if add || up_to { self.chosen() } else { vec![] };
                    self.choose(keep.clone());
                    self.drag = Some(Drag::Area { from: (t(self, p.x), p.y), moved: false, keep });
                }
                Some((_, id, _)) if add => {
                    let mut ids = self.chosen();
                    match ids.iter().position(|x| *x == id) {
                        Some(i) => drop(ids.remove(i)),
                        None => ids.push(id),
                    }
                    self.choose(ids);
                }
                Some((Kind::Main, id, _)) if up_to => {
                    let place = |id: u32| self.p.clips.iter().position(|c| c.id == id);
                    let to = place(id).unwrap_or(0);
                    let from = self.selected.and_then(place).unwrap_or(to);
                    // The one it started from stays first, so that the next click measures from it too.
                    let mut ids = vec![self.p.clips[from].id];
                    ids.extend(self.p.clips[from.min(to)..=from.max(to)].iter().map(|c| c.id).filter(|c| *c != ids[0]).collect::<Vec<_>>());
                    self.choose(ids);
                }
                Some((kind, id, part)) => {
                    if !self.is_chosen(id) {
                        self.choose(vec![id]);
                    }
                    self.drag = Some(match (kind, part) {
                        (Kind::Main, Part::Body) => Drag::Order { id, moved: false },
                        _ => {
                            let kind = [Kind2::Move, Kind2::Left, Kind2::Right][part as usize];
                            Drag::Change { id, kind, original: Box::new(self.p.clone()), from: t(self, p.x) }
                        }
                    });
                }
            }
        }
        if let Some(p) = pointer {
            let now = t(self, p.x);
            match self.drag.take() {
                Some(Drag::Seek) => {
                    self.seek(self.p.frames(now));
                    self.drag = Some(Drag::Seek);
                }
                Some(Drag::Area { from, moved, keep }) => {
                    let start = pos2(x(self, from.0), from.1);
                    let moved = moved || start.distance(p) > 5.0;
                    if moved {
                        let frame = Rect::from_two_pos(start, p);
                        let mut ids = keep.clone();
                        ids.extend(items.iter().filter(|i| i.rect.intersects(frame) && !keep.contains(&i.id)).map(|i| i.id));
                        self.choose(ids);
                        clip.rect_filled(frame, 2.0, theme::YELLOW.gamma_multiply(0.15));
                        clip.rect_stroke(frame, 2.0, Stroke::new(1.0, theme::YELLOW), StrokeKind::Inside);
                    }
                    self.drag = Some(Drag::Area { from, moved, keep });
                }
                Some(Drag::Order { id, moved }) if moved || (r.dragged() && r.total_drag_delta().is_some_and(|d| d.length() > 6.0)) => {
                    self.mark_insert(&clip, &rows, edit::insert_index(&self.p, now, Some(id)), Some(id), |s| x(self, s));
                    ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
                    self.drag = Some(Drag::Order { id, moved: true });
                }
                Some(Drag::Change { id, kind, original, from }) => {
                    if r.dragged() {
                        self.drag_item(id, kind, &original, now - from);
                    }
                    self.drag = Some(Drag::Change { id, kind, original, from });
                }
                other => self.drag = other,
            }
        }
        if ui.input(|i| i.pointer.any_released()) || !ui.input(|i| i.pointer.any_down()) {
            match self.drag.take() {
                Some(Drag::Order { id, moved }) => {
                    match pointer {
                        Some(p) if moved => {
                            let to = edit::insert_index(&self.p, t(self, p.x), Some(id));
                            if self.p.clip_index(id).is_ok_and(|from| from != to) {
                                self.change(|p| {
                                    edit::reorder(p, id, to);
                                    Ok(())
                                });
                            }
                        }
                        // A plain click also moves the playhead there, to see the clip.
                        Some(p) => {
                            self.choose(vec![id]);
                            self.seek(self.p.frames(t(self, p.x)));
                        }
                        None => {}
                    }
                }
                Some(Drag::Change { id, original, .. }) => match *original != self.p {
                    true => self.touch(&[id]),
                    false => self.choose(vec![id]),
                },
                Some(Drag::Area { moved: false, .. }) => {
                    if let Some(p) = pointer {
                        self.seek(self.p.frames(t(self, p.x)));
                    }
                }
                _ => {}
            }
        }

        // A file coming from the library.
        if let (Some(file), Some(p)) = (r.dnd_hover_payload::<PathBuf>(), pointer) {
            let sound = media::has_ext(&file, AUDIO_EXT);
            let over = !sound && p.y < rows[2].top - GAP / 2.0;
            let at = t(self, p.x).max(0.0);
            if sound || over {
                let row = &rows[if sound { 3 } else { 1 }];
                let width = 80.0;
                let ghost = Rect::from_min_size(pos2(p.x, row.top), vec2(width, row.lane));
                clip.rect_filled(ghost, 4.0, color(row.kind).gamma_multiply(0.5));
            } else {
                self.mark_insert(&clip, &rows, edit::insert_index(&self.p, at, None), None, |s| x(self, s));
            }
            if r.dnd_release_payload::<PathBuf>().is_some() {
                if sound {
                    self.add_music(&file, at);
                } else if over {
                    self.add_overlay(&file, at);
                } else {
                    let index = edit::insert_index(&self.p, at, None);
                    self.add_clip(&file, Some(index));
                }
            }
        }

        let head = x(self, self.p.seconds(self.frame));
        clip.line_segment([pos2(head, area.top()), pos2(head, area.bottom())], Stroke::new(1.5, Color32::from_rgb(255, 80, 70)));
        clip.circle_filled(pos2(head, area.top() + 5.0), 5.0, Color32::from_rgb(255, 80, 70));
        if self.p.clips.is_empty() {
            let c = pos2(view.center().x, rows[2].top + rows[2].height / 2.0);
            clip.text(c, Align2::CENTER_CENTER, "Kéo video hoặc ảnh từ thư viện thả vào đây", FontId::proportional(15.0), Color32::from_gray(150));
        }
    }

    fn zoom_and_scroll(&mut self, ui: &egui::Ui, r: &egui::Response, view: Rect, total: f32) {
        if r.contains_pointer() {
            let (zoom, wheel) = ui.input(|i| (i.zoom_delta(), i.smooth_scroll_delta()));
            if zoom != 1.0 {
                // Keep the time under the pointer where it is.
                let px = ui.input(|i| i.pointer.latest_pos()).map_or(0.0, |p| p.x - view.left());
                let time = (px + self.scroll) / self.scale;
                self.scale = (self.scale * zoom).clamp(0.5, 400.0);
                self.scroll = time * self.scale - px;
            } else {
                self.scroll -= wheel.x + wheel.y;
            }
        }
        if self.player.playing() {
            let head = self.p.seconds(self.frame) as f32 * self.scale - self.scroll;
            if head > view.width() - 20.0 || head < 0.0 {
                self.scroll += head - 60.0;
            }
        }
        self.scroll = self.scroll.clamp(0.0, (total * self.scale - view.width() * 0.5).max(0.0));
    }

    fn draw_ruler(&self, paint: &egui::Painter, view: Rect, x: impl Fn(&App, f64) -> f32) {
        let bar = Rect::from_min_size(view.min, vec2(view.width(), RULER));
        paint.rect_filled(bar, 0.0, Color32::from_gray(40));
        let step = [0.5, 1.0, 2.0, 5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0]
            .into_iter()
            .find(|s| *s as f32 * self.scale > 64.0)
            .unwrap_or(1800.0);
        let first = (self.scroll / self.scale) as f64 / step;
        for i in first as i64..=(first + (view.width() / self.scale) as f64 / step) as i64 + 1 {
            let time = i as f64 * step;
            let px = x(self, time);
            paint.line_segment([pos2(px, bar.bottom() - 6.0), pos2(px, bar.bottom())], Stroke::new(1.0, Color32::from_gray(110)));
            paint.text(pos2(px + 3.0, bar.top() + 3.0), Align2::LEFT_TOP, time_text(time), FontId::proportional(11.0), Color32::from_gray(170));
        }
    }

    fn draw_item(&mut self, paint: &egui::Painter, i: &Item, view: Rect) {
        let body = i.rect.shrink2(vec2(0.5, 0.0));
        let inside = paint.with_clip_rect(body.intersect(view));
        paint.rect_filled(body, 4.0, color(i.kind));
        let mut label = String::new();
        match i.kind {
            Kind::Main | Kind::Overlay => {
                let c = if i.kind == Kind::Main { &self.p.clips[i.index] } else { &self.p.overlays[i.index].clip };
                let (file, start, end) = (c.file.clone(), c.start, c.end);
                label = c.file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                if c.speed != 1.0 {
                    label += &format!("  {}x", (c.speed * 100.0).round() / 100.0);
                }
                if c.mute {
                    label += "  (tắt tiếng)";
                }
                self.film(&inside, &file, start, end, body, view);
            }
            Kind::Title => {
                if let Some(t) = self.p.titles.get(i.index) {
                    label = t.text.replace('\n', " ");
                }
            }
            Kind::Music => {
                if let Some(m) = self.p.music.get(i.index) {
                    label = m.file.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                }
            }
        }
        let font = FontId::proportional(12.0);
        let at = pos2(body.left().max(view.left()) + 6.0, if i.kind == Kind::Main || i.kind == Kind::Overlay { body.top() + 9.0 } else { body.center().y });
        inside.text(at + vec2(1.0, 1.0), Align2::LEFT_CENTER, &label, font.clone(), Color32::from_black_alpha(200));
        inside.text(at, Align2::LEFT_CENTER, &label, font, Color32::WHITE);
        let line = if self.is_chosen(i.id) { Stroke::new(2.0, Color32::from_rgb(255, 214, 80)) } else { Stroke::new(1.0, Color32::from_black_alpha(130)) };
        paint.rect_stroke(body, 4.0, line, StrokeKind::Inside);
    }

    /// Thumbnails along a clip, each from the moment it stands over.
    fn film(&mut self, paint: &egui::Painter, file: &Path, start: f64, end: f64, body: Rect, view: Rect) {
        let Some(info) = self.infos.get(file) else {
            self.loader.ask(Job::Probe(file.to_path_buf()));
            return;
        };
        if !info.has_video || info.width == 0 || info.height == 0 || body.width() <= 0.0 || body.height() <= 0.0 {
            return;
        }
        let size = vec2(body.height() * info.width as f32 / info.height.max(1) as f32, body.height());
        let first = ((view.left() - body.left()) / size.x).max(0.0) as i32;
        let mut n = first;
        while body.left() + n as f32 * size.x < body.right().min(view.right()) {
            let left = body.left() + n as f32 * size.x;
            let part = ((left + size.x / 2.0 - body.left()) / body.width()).min(1.0) as f64;
            // Half-second steps, so zooming reuses pictures.
            let time = ((start + (end - start) * part) * 2.0).round() / 2.0;
            if let Some(texture) = self.thumb(file, time) {
                paint.image(texture, Rect::from_min_size(pos2(left, body.top()), size), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::from_gray(200));
            }
            n += 1;
        }
    }

    pub fn thumb(&mut self, file: &Path, time: f64) -> Option<egui::TextureId> {
        // A photo looks the same at every moment.
        let time = if media::has_ext(file, media::IMAGE_EXT) { 0.0 } else { time };
        let key = (file.to_path_buf(), (time * 10.0).round().max(0.0) as u32);
        if let Some((t, tick)) = self.thumbs.get_mut(&key) {
            self.thumb_tick += 1;
            *tick = self.thumb_tick;
            return t.as_ref().map(|t| t.id());
        }
        self.loader.ask(Job::Thumb(key.0, key.1));
        None
    }

    fn draw_transitions(&self, paint: &egui::Painter, rows: &[Row], layout: &[Placed], x: impl Fn(f64) -> f32) {
        for l in layout.iter().filter(|l| l.overlap > 0) {
            let (a, b) = (x(self.p.seconds(l.start)), x(self.p.seconds(l.start + l.overlap)));
            let r = Rect::from_min_max(pos2(a, rows[2].top), pos2(b, rows[2].top + rows[2].height));
            paint.rect_filled(r, 0.0, Color32::from_white_alpha(45));
            paint.line_segment([r.left_bottom(), r.right_top()], Stroke::new(1.5, Color32::WHITE));
        }
    }

    fn mark_insert(&self, paint: &egui::Painter, rows: &[Row], index: usize, moving: Option<u32>, x: impl Fn(f64) -> f32) {
        let rest: Vec<Placed> = self.p.layout().into_iter().filter(|l| moving != Some(self.p.clips[l.index].id)).collect();
        let at = match rest.get(index) {
            Some(l) => l.start,
            None => rest.last().map_or(0, |l| l.start + l.len),
        };
        let px = x(self.p.seconds(at));
        paint.line_segment([pos2(px, rows[2].top - 3.0), pos2(px, rows[2].top + rows[2].height + 3.0)], Stroke::new(4.0, Color32::from_rgb(255, 214, 80)));
    }

    fn drag_item(&mut self, id: u32, kind: Kind2, original: &Project, by: f64) {
        // Snap the moved edge to the playhead, to cuts and to zero within 8 pixels.
        let near = 8.0 / self.scale as f64;
        let mut marks = vec![0.0, original.seconds(self.frame)];
        marks.extend(original.layout().iter().flat_map(|l| [original.seconds(l.start), original.seconds(l.start + l.len)]));
        let snap = |v: f64| marks.iter().copied().filter(|m| (m - v).abs() < near).min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs())).unwrap_or(v);
        let file_end = |c: &Clip| self.infos.get(&c.file).map_or(c.end, |i| i.duration);

        if let Some(o) = original.clips.iter().find(|c| c.id == id) {
            let end = file_end(o);
            let c = self.p.clip_mut(id).unwrap();
            match kind {
                Kind2::Left => edit::trim_start(c, o, by),
                _ => edit::trim_end(c, o, by, end),
            }
        } else if let Some(o) = original.overlays.iter().find(|o| o.clip.id == id) {
            let end = file_end(&o.clip);
            let Some(now) = self.p.overlays.iter_mut().find(|x| x.clip.id == id) else { return };
            match kind {
                Kind2::Move => now.at = snap((o.at + by).max(0.0)),
                Kind2::Left => {
                    edit::trim_start(&mut now.clip, &o.clip, by.max(-o.at));
                    now.at = o.at + (now.clip.start - o.clip.start) / o.clip.speed;
                }
                Kind2::Right => edit::trim_end(&mut now.clip, &o.clip, by, end),
            }
        } else if let Some(o) = original.titles.iter().find(|t| t.id == id) {
            let Some(now) = self.p.titles.iter_mut().find(|t| t.id == id) else { return };
            match kind {
                Kind2::Move => now.at = snap((o.at + by).max(0.0)),
                Kind2::Left => {
                    now.at = snap(o.at + by).clamp(0.0, o.at + o.duration - 0.2);
                    now.duration = o.at + o.duration - now.at;
                }
                Kind2::Right => now.duration = (snap(o.at + o.duration + by) - o.at).max(0.2),
            }
        } else if let Some(o) = original.music.iter().find(|m| m.id == id) {
            let total = original.seconds(original.total_frames());
            let Some(now) = self.p.music.iter_mut().find(|m| m.id == id) else { return };
            match kind {
                Kind2::Move => now.at = snap((o.at + by).max(0.0)),
                Kind2::Left => {
                    // The music keeps its place in time; only its beginning is cut.
                    now.at = snap(o.at + by).clamp((o.at - o.start).max(0.0), (o.at + o.duration.unwrap_or(total - o.at) - 0.2).max(0.0));
                    now.start = o.start + now.at - o.at;
                    now.duration = o.duration.map(|d| d - (now.at - o.at));
                }
                Kind2::Right => now.duration = Some((snap(o.at + o.duration.unwrap_or(total - o.at) + by) - o.at).max(0.2)),
            }
        }
        self.refresh();
    }
}
