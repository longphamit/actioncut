//! The list of what agents do, as they do it.

use super::picture::Compare;
use super::App;
use crate::activity::{Change, Entry, Reader, Version, now};
use crate::model::Project;
use eframe::egui::{self, Color32, RichText};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Watching {
    log: Reader,
    looked: Option<Instant>,
    /// Shown instead of the library.
    open: bool,
    /// The stickers and music that come with ActionCut are shown instead.
    stock: bool,
    /// Reading one project's tab must not clear another project's badge.
    seen: std::collections::HashMap<String, String>,
    /// The mark of the saved project, with the revision and name it was worked out for.
    mark: Option<(String, Project, u64)>,
}

impl Watching {
    pub fn poll(&mut self, projects: &Path, at_once: bool) {
        if !at_once && self.looked.is_some_and(|t| t.elapsed() < Duration::from_millis(400)) {
            return;
        }
        let first = self.looked.is_none();
        self.looked = Some(Instant::now());
        self.log.poll(projects);
        if first {
            // What happened before the window opened is not news.
            for e in &self.log.entries {
                if let Some(name) = &e.project {
                    self.seen.insert(name.clone(), e.call.clone());
                }
            }
        }
    }

    fn unseen(&self, project: &str) -> usize {
        let seen = self.seen.get(project);
        self.log.entries.iter().rev().filter(|e| e.project.as_deref() == Some(project))
            .take_while(|e| Some(&e.call) != seen).count()
    }

    /// Who made the newest edit, if it was an agent and just now.
    pub fn newest_editor(&mut self, projects: &Path, project: &str) -> Option<&'static str> {
        self.poll(projects, true);
        let e = self.log.entries.iter().rev().find(|e| e.project.as_deref() == Some(project) && (e.after.is_some() || !e.done))?;
        (now() - e.time < 60.0).then(|| agent(&e.agent))
    }

    fn mark(&mut self, p: &Project) -> u64 {
        match &self.mark {
            Some((n, old, m)) if *n == p.name && old == p => *m,
            _ => {
                let m = Version::of(p).mark;
                self.mark = Some((p.name.clone(), p.clone(), m));
                m
            }
        }
    }
}

fn agent(name: &str) -> &'static str {
    let n = name.to_lowercase();
    let known = [("claude", "Claude"), ("codex", "ChatGPT"), ("openai", "ChatGPT"), ("chatgpt", "ChatGPT"), ("gemini", "Gemini"), ("cursor", "Cursor"), ("antigravity", "Antigravity")];
    known.iter().find(|k| n.contains(k.0)).map_or("Agent", |k| k.1)
}

fn ago(seconds: f64) -> String {
    match seconds as i64 {
        ..10 => "vừa xong".into(),
        s @ 10..60 => format!("{s} giây trước"),
        s @ 60..3600 => format!("{} phút trước", s / 60),
        s @ 3600..86400 => format!("{} giờ trước", s / 3600),
        s => format!("{} ngày trước", s / 86400),
    }
}

/// How the person knows an item: clips by their place in the edit.
fn name(p: &Project, id: u32) -> String {
    if let Some(i) = p.clips.iter().position(|c| c.id == id) {
        format!("clip {}", i + 1)
    } else if let Some(i) = p.overlays.iter().position(|o| o.clip.id == id) {
        format!("lớp trên {}", i + 1)
    } else if let Some(t) = p.titles.iter().find(|t| t.id == id) {
        format!("chữ “{}”", cut(&t.text, 20))
    } else if p.music.iter().any(|m| m.id == id) {
        "nhạc".into()
    } else {
        "mục đã bỏ".into()
    }
}

fn cut(s: &str, most: usize) -> String {
    let s = s.replace('\n', " ");
    if s.chars().count() > most { s.chars().take(most - 1).chain(['…']).collect() } else { s }
}

fn headline(e: &Entry, p: &Project) -> String {
    let item = || e.item.map(|id| name(p, id)).unwrap_or_else(|| "project".into());
    let file = || e.file.as_ref().and_then(|f| f.file_name()).map(|f| cut(&f.to_string_lossy(), 24));
    let of = || file().unwrap_or_else(|| "bản dựng".into());
    let at = e.at.map(|t| format!(" ở {}", super::time_text(t))).unwrap_or_default();
    match e.tool.as_str() {
        "discover_cameras" => "Tìm camera qua Bluetooth".into(),
        "list_media" => "Xem danh sách video".into(),
        "list_projects" => "Xem danh sách dự án".into(),
        "view_media" => format!("Xem hình trong {}{at}", of()),
        "analyze_media" => format!("Phân tích {}", of()),
        "read_video" => format!("Xem video {}{at}", of()),
        "preview" => format!("Xem bản dựng{at}"),
        "measure" => format!("Đo màu và độ nét {}{at}", of()),
        "compare" => format!("So sánh trước và sau{at}"),
        "white_balance" => format!("Cân bằng trắng {}", item()),
        "get_project" => "Đọc project".into(),
        "create_project" => "Tạo project".into(),
        "plan_format" => "Xem mẫu bản chỉnh sửa".into(),
        "import_plan" => "Nạp bản chỉnh sửa".into(),
        "use_plan" => "Chọn bản chỉnh sửa để dùng".into(),
        "reset_plan" => "Đặt lại theo bản chỉnh sửa".into(),
        "delete_project" => "Ẩn project".into(),
        "set_project_size" => "Đổi khung hình".into(),
        "add_clips" => "Thêm clip".into(),
        "edit_clips" => format!("Chỉnh {}", item()),
        "move_clip" => format!("Chuyển chỗ {}", item()),
        "split_clip" => format!("Cắt đôi clip{at}"),
        "add_overlay" => "Thêm lớp trên".into(),
        "add_titles" => "Chèn chữ".into(),
        "set_subtitles" => "Đặt phụ đề".into(),
        "add_music" => "Thêm nhạc".into(),
        "remove_items" => "Bỏ mục khỏi timeline".into(),
        "undo" => "Hoàn tác một bước".into(),
        "redo" => "Làm lại một bước".into(),
        "render" => "Bắt đầu xuất video".into(),
        "cancel_render" => "Dừng xuất video".into(),
        t => t.into(),
    }
}

fn field(f: &str) -> &str {
    match f {
        "color.exposure" => "Sáng",
        "color.contrast" => "Tương phản",
        "color.saturation" => "Đậm màu",
        "color.temperature" => "Ấm / lạnh",
        "color.tint" => "Hồng / lục",
        "color.highlights" => "Vùng sáng",
        "color.shadows" => "Vùng tối",
        "curves.all" => "Đường cong",
        "curves.red" => "Đường cong đỏ",
        "curves.green" => "Đường cong lục",
        "curves.blue" => "Đường cong lam",
        "denoise" => "Giảm nhiễu",
        "sharpen" => "Làm nét",
        "look" => "Bộ lọc",
        "look_strength" => "Cường độ bộ lọc",
        "lut" => "LUT",
        "start" => "Từ giây",
        "end" => "Đến giây",
        "speed" => "Tốc độ",
        "volume_db" => "Âm lượng",
        "mute" => "Tắt tiếng",
        "fit" => "Kiểu khung hình",
        "focus_x" => "Lệch ngang",
        "focus_y" => "Lệch dọc",
        "zoom" => "Zoom đầu",
        "zoom_end" => "Zoom cuối",
        "transition" => "Chuyển cảnh",
        "fade_in" => "Hiện dần",
        "fade_out" => "Tắt dần",
        "at" => "Bắt đầu",
        "duration" => "Dài",
        "rect" => "Vị trí",
        "place" => "Vị trí",
        "text" => "Nội dung",
        "size" => "Cỡ chữ",
        "width" => "Chiều ngang",
        "height" => "Chiều cao",
        "auto_size" => "Khung hình theo video",
        "target_lufs" => "Âm lượng chuẩn",
        "subtitles" => "Số câu phụ đề",
        f => f,
    }
}

fn value(v: &Value) -> String {
    match v {
        Value::Null => "không".into(),
        Value::Bool(b) => if *b { "bật" } else { "tắt" }.into(),
        Value::Number(n) => {
            let s = format!("{:.2}", n.as_f64().unwrap_or(0.0));
            s.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
        }
        Value::String(s) => cut(s.rsplit(['/', '\\']).next().unwrap_or(s), 24),
        Value::Array(a) if a.is_empty() => "thẳng".into(),
        Value::Array(a) => format!("{} điểm", a.len()),
        Value::Object(o) => o.get("kind").map(value).unwrap_or_else(|| "có".into()),
    }
}

fn describe(c: &Change) -> String {
    match c.field.as_str() {
        "added" => format!("Thêm {}", value(&c.to)),
        "removed" => format!("Bỏ {}", value(&c.from)),
        "moved" => format!("Vị trí {} → {}", value(&c.from), value(&c.to)),
        f => format!("{}: {} → {}", field(f), value(&c.from), value(&c.to)),
    }
}

impl App {
    /// The left panel: the library, or what agents are doing.
    pub(super) fn side(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            let mut open = (self.watching.open, self.watching.stock);
            ui.selectable_value(&mut open, (false, false), "📚 Thư viện");
            if !crate::stock::all().stickers.is_empty() || !crate::stock::all().music.is_empty() {
                ui.selectable_value(&mut open, (false, true), "🎁 Kho nhãn dán, nhạc");
            }
            let busy = self.watching.log.entries.iter().rev().any(|e| e.project.as_ref() == Some(&self.p.name) && !e.done && now() - e.time < 600.0);
            let title = match (busy, self.watching.unseen(&self.p.name)) {
                (true, _) => "Hoạt động của agent ●".to_string(),
                (false, 0) => "Hoạt động của agent".into(),
                (false, n) => format!("Hoạt động của agent ({n})"),
            };
            ui.selectable_value(&mut open, (true, false), title);
            (self.watching.open, self.watching.stock) = open;
        });
        ui.separator();
        match (self.watching.open, self.watching.stock) {
            (true, _) => self.activity(ui),
            (_, true) => self.stock(ui),
            _ => {
                egui::ScrollArea::vertical().id_salt("library").auto_shrink(false).show(ui, |ui| self.library(ui));
            }
        }
        self.carried(ui);
    }

    fn activity(&mut self, ui: &mut egui::Ui) {
        let mark = self.watching.mark(&self.saved);
        let mine = |e: &&Entry| e.project.as_ref() == Some(&self.p.name);
        let list: Vec<Entry> = self.watching.log.entries.iter().rev().filter(mine).take(100).cloned().collect();
        if let Some(e) = list.first() {
            self.watching.seen.insert(self.p.name.clone(), e.call.clone());
        }
        if list.is_empty() {
            ui.weak("Khi Claude hay ChatGPT xem hoặc chỉnh project này, từng việc sẽ hiện ở đây. Việc của dự án khác nằm trong dự án đó.");
            return;
        }
        // Only the step that led to the version now shown can be taken back without losing later ones.
        let newest = list.iter().position(|e| e.after.is_some_and(|v| v.mark == mark) && !matches!(e.tool.as_str(), "undo" | "redo"));
        let (mut go, mut back) = (None, false);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            for (i, e) in list.iter().enumerate() {
                let frame = egui::Frame::NONE.fill(Color32::from_gray(38)).corner_radius(4.0).inner_margin(7.0);
                let r = frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let age = now() - e.time;
                    let state = match (&e.error, e.done) {
                        (Some(_), _) => RichText::new("không được").color(Color32::from_rgb(255, 130, 110)),
                        (None, true) => RichText::new(ago(age)).weak(),
                        (None, false) if age < 600.0 => RichText::new("đang làm...").color(Color32::from_rgb(255, 220, 90)),
                        _ => RichText::new("bị ngắt").weak(),
                    };
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(agent(&e.agent)).color(Color32::from_rgb(140, 190, 255)).small());
                        ui.label(state.small());
                    });
                    ui.add(egui::Label::new(headline(e, &self.p)).wrap());
                    let mut last = e.item;
                    for c in e.changes.iter().take(8) {
                        // An edit of several items says which one each line is about.
                        let who = c.id.filter(|id| Some(*id) != last).map(|id| format!("{}: ", name(&self.p, id))).unwrap_or_default();
                        last = c.id.or(last);
                        ui.add(egui::Label::new(RichText::new(format!("{who}{}", describe(c))).small().color(Color32::from_gray(190))).wrap());
                    }
                    if e.changes.len() > 8 {
                        ui.small(format!("và {} thay đổi nữa", e.changes.len() - 8));
                    }
                    if let Some(err) = &e.error {
                        ui.add(egui::Label::new(RichText::new(err).small().weak()).wrap());
                    }
                });
                let r = r.response.interact(egui::Sense::click());
                let useful = e.item.is_some() || e.before.is_some() || (e.at.is_some() && e.file.is_none());
                if useful {
                    if r.hovered() {
                        ui.painter().rect_stroke(r.rect, 4.0, egui::Stroke::new(1.0, Color32::from_gray(110)), egui::StrokeKind::Inside);
                    }
                    let r = r.on_hover_text(if e.before.is_some() { "Bấm để tới chỗ này và xem trước, sau" } else { "Bấm để tới chỗ này" });
                    if r.clicked() {
                        go = Some(e.clone());
                    }
                }
                if newest == Some(i) && ui.small_button("Hoàn tác bước này").clicked() {
                    back = true;
                }
                ui.add_space(4.0);
            }
        });
        if back {
            self.show_beside(None);
            self.step(true);
        } else if let Some(e) = go {
            self.go_to(&e);
        }
    }

    fn go_to(&mut self, e: &Entry) {
        let id = e.item.filter(|id| super::replace_ids(&self.p).contains(id));
        let start = id.and_then(|id| {
            let main = self.p.layout().iter().find(|l| self.p.clips[l.index].id == id).map(|l| (l.start, l.len));
            let over = self.p.overlays.iter().find(|o| o.clip.id == id).map(|o| (self.p.frames(o.at), self.p.clip_len(&o.clip)));
            let title = self.p.titles.iter().find(|t| t.id == id).map(|t| (self.p.frames(t.at), self.p.frames(t.duration)));
            main.or(over).or(title)
        });
        if id.is_some() {
            self.save_now();
            self.selected = id;
        }
        match (e.at.filter(|_| e.file.is_none()), start) {
            (Some(t), _) => self.seek(self.p.frames(t)),
            // Already inside the item: stay, so the same picture can be compared step by step.
            (None, Some((s, len))) if !(s..s + len).contains(&self.frame) => self.seek(s + len / 2),
            _ => {}
        }
        let Some(v) = e.before else { return self.show_beside(None) };
        match self.store.version(&self.p.name, v.revision) {
            Ok(p) if Version::of(&p).mark == v.mark => {
                if (p.width, p.height) != (self.p.width, self.p.height) || p.clips.is_empty() {
                    self.show_beside(None);
                    self.say(Ok("Bước này đổi cả khung hình hoặc timeline nên không đặt cạnh nhau được".into()));
                } else {
                    self.show_beside(Some(Compare::version(p)));
                }
            }
            _ => {
                self.show_beside(None);
                self.say(Ok("Bản trước của bước này không còn được giữ".into()));
            }
        }
    }
}
