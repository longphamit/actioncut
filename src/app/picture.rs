//! Correcting the picture by hand: white balance from a spot, curves, noise and sharpness, and the view
//! that shows an earlier version beside the current one.

use super::{App, grid, slider};
use crate::grade;
use crate::look;
use crate::measure::Cast;
use crate::model::{Clip, Project};
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Sense, Stroke, pos2, vec2};
use std::sync::mpsc::{Receiver, channel};

/// What a button in the color panel asks the window to do.
pub enum Ask {
    Auto,
    Pick,
    /// Take back the color set by hand.
    Plain,
}

pub struct Balancing {
    id: u32,
    project: String,
    auto: bool,
    result: Receiver<Result<Cast, String>>,
}

/// An earlier version shown left of a line that can be dragged.
pub struct Compare {
    /// None is the footage without corrections, which follows the edit as it changes.
    before: Option<Project>,
    label: &'static str,
    split: f32,
}

impl Compare {
    pub fn original() -> Self {
        Compare { before: None, label: "Gốc", split: 0.5 }
    }

    pub fn version(p: Project) -> Self {
        Compare { before: Some(p), label: "Trước bước này", split: 0.5 }
    }
}

impl App {
    pub(super) fn show_beside(&mut self, c: Option<Compare>) {
        if c.is_none() && self.compare.is_none() {
            return;
        }
        self.compare = c;
        self.send_beside();
        if !self.player.playing() {
            self.player.show(self.frame);
        }
    }

    pub(super) fn send_beside(&self) {
        let c = self.compare.as_ref();
        self.player.beside(c.map(|c| c.before.clone().unwrap_or_else(|| self.p.uncorrected())), c.map_or(0.0, |c| c.split));
    }

    /// Works out a clip's white balance in the background.
    pub(super) fn balance(&mut self, id: u32, point: Option<[f64; 3]>) {
        self.save_now();
        self.picking = None;
        let (send, result) = channel();
        let (p, ctx) = (self.p.active_timeline(), self.player.context().clone());
        self.balancing = Some(Balancing { id, project: p.name.clone(), auto: point.is_none(), result });
        std::thread::spawn(move || {
            let _ = send.send(look::white_balance(&p, id, point).map_err(|e| format!("{e:#}")));
            ctx.request_repaint();
        });
    }

    pub(super) fn check_balance(&mut self) {
        let Some(b) = &self.balancing else { return };
        let Ok(r) = b.result.try_recv() else { return };
        let b = self.balancing.take().unwrap();
        if b.project != self.p.name || !self.open {
            return;
        }
        match r {
            Err(e) => self.say(Err(anyhow::anyhow!("Không cân được màu trắng: {e}"))),
            Ok(c) => {
                self.change(|p| {
                    let color = &mut p.clip_mut(b.id)?.color;
                    (color.temperature, color.tint) = (c.temperature, c.tint);
                    Ok(())
                });
                let unsure = if b.auto && c.share < 0.12 { ". Trong hình ít chỗ màu xám, trắng nên có thể chưa đúng, bạn thử Chọn điểm trắng" } else { "" };
                self.say(Ok(format!("Đã cân trắng: ấm / lạnh {:.2}, hồng / lục {:.2}{unsure}", c.temperature, c.tint)));
            }
        }
    }

    /// Whatever lies over the picture. Returns whether it takes the mouse.
    pub(super) fn over_picture(&mut self, ui: &mut egui::Ui, screen: Rect, r: &egui::Response) -> bool {
        let tag = |text: &str, at: Pos2, align: Align2| {
            let g = ui.painter().layout_no_wrap(text.into(), FontId::proportional(13.0), Color32::WHITE);
            let box_ = align.anchor_size(at, g.size() + vec2(12.0, 6.0));
            ui.painter().rect_filled(box_, 3.0, Color32::from_black_alpha(170));
            ui.painter().galley(box_.min + vec2(6.0, 3.0), g, Color32::WHITE);
        };
        if self.balancing.is_some() {
            tag("Đang cân màu trắng...", screen.center_top() + vec2(0.0, 8.0), Align2::CENTER_TOP);
        }
        if let Some(id) = self.picking {
            tag("Bấm vào một chỗ đáng lẽ phải trắng hoặc xám. Esc để thôi", screen.center_top() + vec2(0.0, 8.0), Align2::CENTER_TOP);
            if r.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
            }
            if r.clicked()
                && let Some(at) = r.interact_pointer_pos().filter(|p| screen.contains(*p))
            {
                let v = (at - screen.min) / screen.size();
                self.balance(id, Some([self.p.seconds(self.frame), v.x as f64, v.y as f64]));
            }
            return true;
        }
        let Some(c) = &mut self.compare else { return false };
        let x = screen.left() + screen.width() * c.split;
        ui.painter().vline(x, screen.y_range(), Stroke::new(2.0, Color32::from_rgb(255, 220, 90)));
        ui.painter().circle_filled(pos2(x, screen.center().y), 7.0, Color32::from_rgb(255, 220, 90));
        tag(c.label, screen.left_bottom() + vec2(8.0, -8.0), Align2::LEFT_BOTTOM);
        tag("Hiện tại", screen.right_bottom() + vec2(-8.0, -8.0), Align2::RIGHT_BOTTOM);
        let near = ui.input(|i| i.pointer.latest_pos()).is_some_and(|p| (p.x - x).abs() < 10.0);
        if r.dragged() || (r.hovered() && near) {
            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        }
        if (r.dragged() || r.clicked())
            && let Some(at) = r.interact_pointer_pos()
        {
            let split = ((at.x - screen.left()) / screen.width()).clamp(0.0, 1.0);
            if split != c.split {
                c.split = split;
                self.send_beside();
                if !self.player.playing() {
                    self.player.show(self.frame);
                }
            }
        }
        true
    }
}

pub fn fine_panel(ui: &mut egui::Ui, c: &mut Clip) {
    grid(ui, "Độ nét", |ui| {
        slider(ui, "Giảm nhiễu", &mut c.denoise, 0.0..=1.0, "");
        slider(ui, "Làm nét", &mut c.sharpen, 0.0..=2.0, "");
    });
    ui.add_space(8.0);
    ui.strong("Đường cong");
    let which = egui::Id::unique("curve line");
    let mut line: usize = ui.data(|d| d.get_temp(which)).unwrap_or(0);
    ui.horizontal(|ui| {
        for (i, name) in ["Chung", "Đỏ", "Lục", "Lam"].iter().enumerate() {
            ui.selectable_value(&mut line, i, *name);
        }
        let points = pick(c, line);
        if ui.add_enabled(!points.is_empty(), egui::Button::new("Đặt lại").small()).clicked() {
            points.clear();
        }
    });
    ui.data_mut(|d| d.insert_temp(which, line));
    let color = [Color32::from_gray(230), Color32::from_rgb(255, 110, 100), Color32::from_rgb(110, 220, 120), Color32::from_rgb(110, 160, 255)][line];
    curve(ui, pick(c, line), color);
}

fn pick(c: &mut Clip, line: usize) -> &mut Vec<[f32; 2]> {
    let v = &mut c.curves;
    [&mut v.all, &mut v.red, &mut v.green, &mut v.blue].into_iter().nth(line).unwrap()
}

/// Click to add a point, drag to move it, double-click to take it away.
fn curve(ui: &mut egui::Ui, points: &mut Vec<[f32; 2]>, color: Color32) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width().min(290.0), 170.0), Sense::click_and_drag());
    let r = r.on_hover_text("Bấm để thêm điểm, kéo để chỉnh, nhấp đúp để bỏ điểm");
    let area = rect.shrink(7.0);
    let paint = ui.painter();
    paint.rect_filled(rect, 3.0, Color32::from_gray(18));
    for i in 0..=4 {
        let t = i as f32 / 4.0;
        paint.vline(egui::lerp(area.x_range(), t), area.y_range(), Stroke::new(1.0, Color32::from_gray(42)));
        paint.hline(area.x_range(), egui::lerp(area.y_range(), t), Stroke::new(1.0, Color32::from_gray(42)));
    }
    let to = |p: [f32; 2]| pos2(area.left() + p[0] * area.width(), area.bottom() - p[1] * area.height());
    let from = |p: Pos2| [((p.x - area.left()) / area.width()).clamp(0.0, 1.0), ((area.bottom() - p.y) / area.height()).clamp(0.0, 1.0)];

    let mut all = points.clone();
    if all.first().is_none_or(|p| p[0] > 0.0) {
        all.insert(0, [0.0, 0.0]);
    }
    if all.last().is_none_or(|p| p[0] < 1.0) {
        all.push([1.0, 1.0]);
    }
    let held = r.id.with("held");
    let mut grabbed: Option<usize> = ui.data(|d| d.get_temp(held));
    let near = |all: &[[f32; 2]], at: Pos2| all.iter().position(|p| to(*p).distance(at) < 10.0);
    let mut changed = false;
    if let Some(at) = r.interact_pointer_pos() {
        let pressed = ui.input(|i| i.pointer.primary_pressed());
        if r.double_clicked() {
            if let Some(i) = near(&all, at).filter(|i| *i > 0 && *i + 1 < all.len()) {
                all.remove(i);
                changed = true;
            }
            grabbed = None;
        } else if pressed {
            grabbed = near(&all, at);
            if grabbed.is_none() && all.len() < 16 {
                let p = from(at);
                let i = all.iter().take_while(|q| q[0] < p[0]).count().clamp(1, all.len() - 1);
                if p[0] - all[i - 1][0] > 0.02 && all[i][0] - p[0] > 0.02 {
                    all.insert(i, p);
                    grabbed = Some(i);
                    changed = true;
                }
            }
        } else if let Some(i) = grabbed.filter(|i| *i < all.len())
            && r.dragged()
        {
            let mut p = from(at);
            p[0] = match i {
                0 => 0.0,
                i if i + 1 == all.len() => 1.0,
                i => p[0].clamp(all[i - 1][0] + 0.02, all[i + 1][0] - 0.02),
            };
            changed |= all[i] != p;
            all[i] = p;
        }
    }
    if !ui.input(|i| i.pointer.any_down()) {
        grabbed = None;
    }
    ui.data_mut(|d| match grabbed {
        Some(i) => {
            d.insert_temp(held, i);
        }
        None => d.remove::<usize>(held),
    });
    if changed {
        *points = if all == [[0.0, 0.0], [1.0, 1.0]] { vec![] } else { all.clone() };
    }
    let f = grade::curve(&all);
    let line: Vec<Pos2> = (0..=80).map(|i| i as f32 / 80.0).map(|x| to([x, f(x)])).collect();
    ui.painter().line(line, Stroke::new(1.5, color));
    for p in &all {
        ui.painter().circle_filled(to(*p), 4.0, color);
    }
}
