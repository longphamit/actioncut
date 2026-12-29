//! The stickers and music that come with ActionCut, and moving things that lie over the picture.

use super::App;
use crate::model::{Clip, Fit, Overlay, Project};
use crate::stock::{self, Item};
use eframe::egui::{self, Color32, Rect, RichText, Sense, Stroke, StrokeKind, pos2, vec2};
use std::path::{Path, PathBuf};

fn groups(list: &'static [Item]) -> Vec<&'static str> {
    let mut out: Vec<&str> = Vec::new();
    for i in list {
        if !out.contains(&i.group.as_str()) {
            out.push(&i.group);
        }
    }
    out
}

/// Plays a file in whatever program the person uses for music.
fn listen(file: &Path) {
    let name = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
    let _ = std::process::Command::new(name).arg(file).spawn();
}

impl App {
    pub(super) fn stock(&mut self, ui: &mut egui::Ui) {
        let s = stock::all();
        if s.stickers.is_empty() && s.music.is_empty() {
            ui.label("Không tìm thấy thư mục kho cạnh ActionCut. Hãy cài lại phần mềm.");
            return;
        }
        let now = self.p.seconds(self.frame);
        let (mut sticker, mut music): (Option<PathBuf>, Option<PathBuf>) = (None, None);
        egui::ScrollArea::vertical().id_salt("stock").auto_shrink(false).show(ui, |ui| {
            egui::CollapsingHeader::new(RichText::new("🎵 Nhạc").strong()).default_open(true).show(ui, |ui| {
                for i in &s.music {
                    ui.push_id(&i.id, |ui| {
                        ui.horizontal(|ui| {
                            if ui.small_button("▶").on_hover_text("Nghe thử bằng trình phát nhạc của máy").clicked() {
                                listen(&i.file);
                            }
                            if ui.small_button("➕").on_hover_text("Thêm vào hàng Nhạc, từ đầu video").clicked() {
                                music = Some(i.file.clone());
                            }
                            let r = ui.add(egui::Label::new(format!("{} · {}", i.name, i.group)).truncate().selectable(false).sense(Sense::click_and_drag()));
                            r.dnd_set_drag_payload(i.file.clone());
                            r.on_hover_text(format!("{}\n{}\n{}\nKéo xuống hàng Nhạc để thêm", i.by, i.license, i.source));
                        });
                    });
                }
                ui.weak("Nhạc CC0, dùng tự do. YouTube đôi khi vẫn báo nhầm; nguồn từng bài hiện khi rê chuột vào tên.");
            });
            for g in groups(&s.stickers) {
                egui::CollapsingHeader::new(RichText::new(g).strong()).default_open(true).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                        for i in s.stickers.iter().filter(|i| i.group == g) {
                            let (rect, r) = ui.allocate_exact_size(vec2(56.0, 56.0), Sense::click_and_drag());
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let fill = if r.hovered() { Color32::from_rgb(60, 64, 80) } else { super::theme::CARD };
                            ui.painter().rect_filled(rect, 8.0, fill);
                            if let Some(t) = self.thumb(&i.file, 0.0) {
                                ui.painter().image(t, rect.shrink(6.0), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                            }
                            r.dnd_set_drag_payload(i.file.clone());
                            if r.clicked() {
                                sticker = Some(i.file.clone());
                            }
                            r.on_hover_text(format!("{}. Bấm để dán vào vị trí đang xem, hoặc kéo xuống hàng Lớp trên", i.name));
                        }
                    });
                });
            }
        });
        if let Some(f) = sticker {
            self.add_overlay(&f, now);
        }
        if let Some(f) = music {
            self.add_music(&f, 0.0);
        }
    }

    /// A sticker: small, in the middle, for three seconds.
    pub(super) fn add_sticker(&mut self, file: &Path, at: f64) {
        let mut new = None;
        let tall = (0.2 * self.p.width as f64 / self.p.height as f64).min(0.4);
        self.change(|p| {
            let id = p.take_id();
            new = Some(id);
            let mut clip = Clip::new(id, file.to_path_buf(), 3.0);
            (clip.mute, clip.fit, clip.fade_in, clip.fade_out) = (true, Fit::Fit, 0.2, 0.2);
            p.overlays.push(Overlay { at, rect: [0.4, 0.5 - tall / 2.0, 0.2, tall], clip });
            Ok(())
        });
        self.selected = new;
        self.seek(self.p.frames(at + 0.5));
    }

    /// Dragging a small overlay on the picture moves it. Returns whether it takes the mouse.
    pub(super) fn move_overlay(&mut self, ui: &egui::Ui, screen: Rect, r: &egui::Response) -> bool {
        let area = |[x, y, w, h]: [f64; 4]| {
            Rect::from_min_size(screen.min + vec2(x as f32, y as f32) * screen.size(), vec2(w as f32, h as f32) * screen.size())
        };
        let small = |o: &&Overlay| o.rect[2] < 0.999 || o.rect[3] < 0.999;
        let frame = self.frame;
        let shown = |p: &Project, o: &Overlay| (p.frames(o.at)..p.frames(o.at) + p.clip_len(&o.clip)).contains(&frame);
        if r.drag_started()
            && let Some(at) = ui.input(|i| i.pointer.press_origin())
            && let Some(id) = self.p.overlays.iter().rev().filter(|o| shown(&self.p, o)).filter(small).find(|o| area(o.rect).contains(at)).map(|o| o.clip.id)
            && self.selected != Some(id)
        {
            self.save_now();
            self.selected = Some(id);
        }
        let Some(o) = self.p.overlays.iter().filter(|o| shown(&self.p, o)).filter(small).find(|o| Some(o.clip.id) == self.selected) else { return false };
        let (id, rect) = (o.clip.id, area(o.rect));
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(1.5, super::theme::YELLOW), StrokeKind::Outside);
        if ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| rect.contains(p)) && r.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Move);
        }
        let by = r.drag_delta() / screen.size();
        if r.dragged() && by != vec2(0.0, 0.0) {
            if let Some(o) = self.p.overlays.iter_mut().find(|o| o.clip.id == id) {
                let [x, y, w, h] = o.rect;
                o.rect = [(x + by.x as f64).clamp(0.0, (1.0 - w).max(0.0)), (y + by.y as f64).clamp(0.0, (1.0 - h).max(0.0)), w, h];
            }
            self.touched = Some(id);
            self.refresh();
        }
        r.dragged()
    }
}
