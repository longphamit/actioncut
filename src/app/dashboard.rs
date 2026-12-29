 //! Project browser. Disk access and cover decoding stay off the UI thread.
use super::{App, theme, time_text};
use crate::{look, media, model::Store};
use eframe::egui::{self, Align2, Color32, FontId, Rect, Sense, Stroke, StrokeKind, pos2, vec2};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant, SystemTime};

#[derive(Clone)]
struct Card {
    name: String,
    stamp: Option<SystemTime>,
    details: String,
    duration: String,
    cover: Option<(PathBuf, f64)>,
}

#[derive(Default)]
pub(super) struct Home {
    cards: Vec<Card>,
    pending: Option<Receiver<Vec<Card>>>,
    checked: Option<Instant>,
    search: String,
    alphabetical: bool,
    covers: std::collections::HashMap<String, (Option<SystemTime>, Option<egui::TextureHandle>)>,
    decoding: Option<Receiver<(String, Option<SystemTime>, Option<egui::ColorImage>)>>,
}

impl Home {
    pub(super) fn refresh(&mut self) {
        self.checked = None;
        self.pending = None;
    }

    fn poll(&mut self, store: &Store, ctx: &egui::Context) {
        if let Some(rx) = &self.decoding {
            match rx.try_recv() {
                Ok((name, stamp, image)) => {
                    let handle = image.map(|i| ctx.load_texture("cover", i, egui::TextureOptions::LINEAR));
                    self.covers.insert(name, (stamp, handle));
                    self.decoding = None;
                }
                Err(TryRecvError::Disconnected) => self.decoding = None,
                Err(TryRecvError::Empty) => {}
            }
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok(cards) => {
                    self.cards = cards;
                    self.pending = None;
                    self.checked = Some(Instant::now());
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.pending = None,
            }
        }
        if self.checked.is_some_and(|t| t.elapsed() < Duration::from_secs(3)) { return; }
        let (tx, rx) = channel();
        self.pending = Some(rx);
        let (store, ctx) = (store.clone(), ctx.clone());
        let cache: std::collections::HashMap<_, _> = self.cards.iter().map(|c| (c.name.clone(), c.clone())).collect();
        std::thread::spawn(move || {
            let mut cards = Vec::new();
            for name in store.list() {
                let stamp = store.folder(&name).ok().and_then(|d| d.join("project.json").metadata().ok()).and_then(|m| m.modified().ok());
                if let Some(old) = cache.get(&name).filter(|c| stamp.is_some() && c.stamp == stamp) {
                    cards.push(old.clone());
                    continue;
                }
                let mut card = Card { name, stamp, details: "Không đọc được dự án".into(), duration: String::new(), cover: None };
                if let Ok(p) = store.load(&card.name) {
                    let count = p.clips.len();
                    let label = if count == 0 { "Chưa có video".into() } else { format!("{count} đoạn") };
                    card.details = format!("{label}   ·   {} × {}   ·   {} fps", p.width, p.height, (p.fps() * 100.0).round() / 100.0);
                    if let Some(c) = p.clips.first() {
                        card.duration = time_text(p.seconds(p.total_frames()));
                        card.cover = Some((c.file.clone(), c.start + ((c.end - c.start) * 0.35).min(3.0)));
                    }
                }
                cards.push(card);
            }
            cards.sort_by_key(|c| std::cmp::Reverse(c.stamp));
            let _ = tx.send(cards);
            ctx.request_repaint();
        });
    }

    // Decode only visible covers, one at a time, even when a folder has hundreds of projects.
    fn cover(&mut self, card: &Card, ctx: &egui::Context) -> Option<egui::TextureHandle> {
        let (file, at) = card.cover.as_ref()?;
        if let Some((stamp, handle)) = self.covers.get(&card.name) && *stamp == card.stamp {
            return handle.clone();
        }
        if self.decoding.is_none() {
            let (tx, rx) = channel();
            self.decoding = Some(rx);
            let (name, stamp, file, at, ctx) = (card.name.clone(), card.stamp, file.clone(), *at, ctx.clone());
            std::thread::spawn(move || {
                let image = media::probe(&file).ok().filter(|m| m.has_video && m.width > 0 && m.height > 0).and_then(|m| {
                    let w = (384.0 * m.width as f64 / m.height as f64).min(384.0).max(2.0) as usize;
                    let (h, rgb) = look::thumbnail(&m, at.min((m.duration - 0.1).max(0.0)), w).ok()?;
                    Some(egui::ColorImage::from_rgb([w, h], &rgb))
                });
                let _ = tx.send((name, stamp, image));
                ctx.request_repaint();
            });
        }
        None
    }
}

impl App {
    pub(super) fn dashboard(&mut self, ui: &mut egui::Ui) {
        self.home.poll(&self.store, ui.ctx());
        self.dashboard_header(ui);
        ui.add_space(14.0);
        ui.separator();
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Dự án của bạn").size(23.0).strong());
            ui.weak(self.home.cards.len().to_string());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::ComboBox::from_id_salt("home_order").width(132.0)
                    .selected_text(if self.home.alphabetical { "Tên A–Z" } else { "Mới sửa gần đây" }).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.home.alphabetical, false, "Mới sửa gần đây");
                        ui.selectable_value(&mut self.home.alphabetical, true, "Tên A–Z");
                    });
                ui.add(egui::TextEdit::singleline(&mut self.home.search).hint_text("Tìm dự án…").desired_width(202.0));
            });
        });
        ui.add_space(12.0);
        let query = self.home.search.trim().to_lowercase();
        let mut shown: Vec<_> = self.home.cards.iter().enumerate().filter(|(_, c)| query.is_empty() || c.name.to_lowercase().contains(&query)).map(|(i, _)| i).collect();
        if self.home.alphabetical { shown.sort_by_cached_key(|&i| self.home.cards[i].name.to_lowercase()); }
        if shown.is_empty() {
            ui.add_space(64.0);
            ui.vertical_centered(|ui| {
                if !self.home.cards.is_empty() {
                    ui.heading("Không tìm thấy dự án");
                    if ui.button("Xoá tìm kiếm").clicked() { self.home.search.clear(); }
                } else if self.home.pending.is_some() {
                    ui.spinner();
                } else {
                    ui.heading("Bắt đầu dựng video");
                    ui.weak("Kéo video vào đây hoặc chọn Dự án mới.");
                }
            });
            return;
        }
        let mut visible = std::collections::HashSet::new();
        let mut open = None;
        egui::ScrollArea::vertical().id_salt(("cards", &query, self.home.alphabetical)).auto_shrink(false).show(ui, |ui| {
            let gap = 16.0;
            let cols = ((ui.available_width() + gap) / 298.0).floor().clamp(1.0, 6.0) as usize;
            let w = ((ui.available_width() - gap * (cols - 1) as f32) / cols as f32).floor();
            let h = (w * 0.52).round() + 66.0;
            for row in shown.chunks(cols) {
                let (strip, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
                if ui.is_rect_visible(strip) {
                    for (column, &index) in row.iter().enumerate() {
                        let card = self.home.cards[index].clone();
                        let rect = Rect::from_min_size(strip.min + vec2(column as f32 * (w + gap), 0.0), vec2(w, h));
                        let cover = self.home.cover(&card, ui.ctx());
                        visible.insert(card.name.clone());
                        let locked = self.exporting.is_some() && self.p.name == card.name;
                        let (clicked, delete) = draw_card(ui, rect, &card, cover.as_ref(), locked);
                        if clicked { open = Some(card.name.clone()); }
                        if delete { self.delete_project = Some(card.name); }
                    }
                }
                ui.add_space(9.0);
            }
        });
        if self.home.covers.len() > 32 { self.home.covers.retain(|name, _| visible.contains(name)); }
        if let Some(name) = open { self.open_project(&name); }
    }
}

fn draw_card(ui: &mut egui::Ui, rect: Rect, card: &Card, image: Option<&egui::TextureHandle>, locked: bool) -> (bool, bool) {
    let id = ui.id().with(&card.name);
    let art = Rect::from_min_max(rect.min, rect.right_bottom() - vec2(0.0, 66.0));
    let remove = Rect::from_center_size(rect.right_bottom() - vec2(24.0, 33.0), vec2(32.0, 32.0));
    let hit = ui.interact(art, id.with("art"), Sense::click());
    let title = ui.interact(Rect::from_min_max(art.left_bottom(), rect.max - vec2(44.0, 0.0)), id.with("name"), Sense::click());
    let del = ui.interact(remove, id.with("remove"), if locked { Sense::hover() } else { Sense::click() });
    let hover = hit.hovered() || title.hovered();
    let p = ui.painter();
    p.rect_filled(rect, 12.0, if hover { theme::CARD } else { theme::PANEL });
    let radius = egui::CornerRadius { nw: 12, ne: 12, sw: 0, se: 0 };
    if let Some(texture) = image {
        let size = texture.size_vec2();
        let ratio = (art.width() / art.height()) / (size.x / size.y);
        let uv = Rect::from_center_size(pos2(0.5, 0.5), vec2(ratio.min(1.0), (1.0 / ratio).min(1.0)));
        egui::Image::new((texture.id(), size)).uv(uv).corner_radius(radius).paint_at(ui, art);
    } else {
        p.rect_filled(art, radius, theme::CARD);
        let c = art.center();
        for (i, width) in [42.0, 68.0, 52.0].into_iter().enumerate() {
            let at = c + vec2(-35.0, i as f32 * 11.0 - 15.0);
            p.rect_filled(Rect::from_min_size(at, vec2(width, 7.0)), 2.0, Color32::from_rgb(68, 73, 90));
        }
        p.line_segment([c - vec2(7.0, 23.0), c + vec2(-7.0, 23.0)], Stroke::new(2.0, theme::YELLOW));
    }
    if !card.duration.is_empty() {
        let badge = Rect::from_min_size(art.right_bottom() - vec2(81.0, 33.0), vec2(70.0, 22.0));
        p.rect_filled(badge, 5.0, Color32::from_black_alpha(205));
        p.text(badge.center(), Align2::CENTER_CENTER, &card.duration, FontId::monospace(12.0), Color32::WHITE);
    }
    if hover {
        p.rect_stroke(rect, 12.0, Stroke::new(1.5, theme::YELLOW), StrokeKind::Inside);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let text = p.with_clip_rect(Rect::from_min_max(art.left_bottom(), rect.max - vec2(42.0, 0.0)));
    text.text(art.left_bottom() + vec2(14.0, 19.0), Align2::LEFT_CENTER, &card.name, FontId::proportional(16.0), Color32::WHITE);
    text.text(art.left_bottom() + vec2(14.0, 44.0), Align2::LEFT_CENTER, &card.details, FontId::proportional(12.0), Color32::from_rgb(170, 177, 194));
    p.text(remove.center(), Align2::CENTER_CENTER, "🗑", FontId::proportional(16.0), if del.hovered() && !locked { Color32::LIGHT_RED } else { Color32::GRAY });
    let clicked = hit.clicked() || title.clicked();
    title.on_hover_text(&card.name);
    let delete = !locked && del.clicked();
    del.on_hover_text(if locked { "Đang xuất video" } else { "Xoá dự án" });
    (clicked, delete)
}
