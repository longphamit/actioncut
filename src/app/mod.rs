//! The ActionCut window. It edits the same project files as the agent's server, so both can work on
//! one video: every change is saved at once, and changes made elsewhere show up here.

mod activity;
mod dashboard;
mod loader;
mod picture;
mod player;
mod stock;
mod theme;
mod timeline;

use crate::edit;
use crate::looks;
use crate::media::{self, AUDIO_EXT, MediaInfo};
use crate::model::*;
use crate::render::{self, Encoder, Export};
use crate::text::Typesetter;
use anyhow::Result;
use eframe::egui::{self, Color32, Key, Modifiers, RichText, vec2};
use activity::Watching;
use loader::{Done, Job, Loader, Rewrite};
use picture::{Ask, Compare, fine_panel};
use player::Player;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};
use timeline::{Drag, time_text};

/// The text of one plan while the person changes it.
struct Raw {
    id: u32,
    before: String,
    text: String,
    error: Option<String>,
    saving: bool,
    /// Shown now, rather than the readable list.
    open: bool,
    /// The person wants to close it with changes that are not saved.
    leaving: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct Memory {
    project: Option<String>,
    /// By project name, which is never used twice.
    libraries: BTreeMap<String, Shelf>,
}

/// The library of one project.
#[derive(Serialize, Deserialize, Default, Clone)]
#[serde(default)]
struct Shelf {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
    /// Files the person took off the list.
    hidden: Vec<PathBuf>,
}

fn memory_file() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("ActionCut").join("window.json"))
}

struct Exporting {
    file: PathBuf,
    total: i64,
    done: Arc<AtomicI64>,
    stop: Arc<AtomicBool>,
    result: Arc<Mutex<Option<Result<String, String>>>>,
}

#[derive(PartialEq, Clone, Copy)]
enum Dialog {
    None,
    New,
    Export,
}

pub struct App {
    store: Store,
    /// The project as shown. During a drag it is ahead of the file until the button is let go.
    p: Project,
    saved: Project,
    history_buttons: (bool, bool),
    stamp: Option<SystemTime>,
    checked: Instant,
    open: bool,

    frame: i64,
    selected: Option<u32>,
    /// Several items chosen together, `selected` among them. Without that one in it, it is out of date and means nothing.
    group: Vec<u32>,
    drag: Option<Drag>,
    /// Items changed here that are not in the file yet.
    touched: Vec<u32>,
    scale: f32,
    scroll: f32,
    fit_timeline: bool,

    /// The library of the open project. On the start page: what was dropped there, for the next new project.
    folders: Vec<PathBuf>,
    hidden: Vec<PathBuf>,
    files: Vec<PathBuf>,
    shelves: BTreeMap<String, Shelf>,
    /// The usual place for videos and what is in it. Only for finding a file that a plan names; never listed.
    videos: PathBuf,
    around: Vec<PathBuf>,
    infos: HashMap<PathBuf, MediaInfo>,
    broken: HashMap<PathBuf, String>,
    pending_size: Option<(String, PathBuf)>,
    thumbs: HashMap<(PathBuf, u32), (Option<egui::TextureHandle>, u64)>,
    thumb_tick: u64,
    loader: Loader,
    camera_scanning: bool,
    camera_result: Option<Result<Vec<crate::camera::Candidate>, String>>,
    player: Player,
    picture: Option<egui::TextureHandle>,
    logo: egui::TextureHandle,

    watching: Watching,
    home: dashboard::Home,
    compare: Option<Compare>,
    /// A clip whose white balance is being worked out, or whose white spot the person is about to click.
    balancing: Option<picture::Balancing>,
    picking: Option<u32>,

    dialog: Dialog,
    new_name: String,
    new_shape: usize,
    new_fps: u32,
    delete_project: Option<String>,
    importing: bool,
    /// The list of what each plan changes is open.
    comparing_plans: bool,
    /// That list shows this plan alone.
    only_plan: Option<u32>,
    /// Its text is shown, to read or change.
    raw: Option<Raw>,
    /// Why a plan was not loaded.
    plan_error: Option<String>,
    export_final: bool,
    export_codec: usize,
    export_size: u32,
    exporting: Option<Exporting>,
    message: Option<(String, bool, Instant)>,
    /// See [`run`]; with the number of frames drawn so far.
    ready: Option<(PathBuf, u32)>,
    ready_file: Option<PathBuf>,
}

const SHAPES: [(&str, u32, u32); 3] =
    [("Theo video đầu tiên", 1920, 1080), ("Ngang 16:9 (1920x1080)", 1920, 1080), ("Dọc 9:16 (1080x1920)", 1080, 1920)];

impl App {
    pub fn new(cc: &eframe::CreationContext, projects: PathBuf, videos: PathBuf, ready: Option<PathBuf>) -> Self {
        style(&cc.egui_ctx);
        let memory: Memory =
            memory_file().and_then(|f| std::fs::read(f).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        let empty = Project::new("", 1920, 1080, (crate::model::DEFAULT_FPS, 1));
        let mut app = App {
            store: Store { dir: projects },
            p: empty.clone(),
            saved: empty,
            history_buttons: (false, false),
            stamp: None,
            checked: Instant::now(),
            open: false,
            frame: 0,
            selected: None,
            group: vec![],
            drag: None,
            touched: vec![],
            scale: 60.0,
            scroll: 0.0,
            fit_timeline: true,
            folders: vec![],
            hidden: vec![],
            files: vec![],
            shelves: memory.libraries,
            videos: videos.clone(),
            around: vec![],
            infos: HashMap::new(),
            broken: HashMap::new(),
            pending_size: None,
            thumbs: HashMap::new(),
            thumb_tick: 0,
            loader: Loader::new(&cc.egui_ctx),
            camera_scanning: false,
            camera_result: None,
            player: Player::new(&cc.egui_ctx),
            picture: None,
            logo: {
                let i = icon();
                let image = egui::ColorImage::from_rgba_unmultiplied([i.width as usize, i.height as usize], &i.rgba);
                cc.egui_ctx.load_texture("logo", image, egui::TextureOptions::LINEAR)
            },
            watching: Watching::default(),
            home: dashboard::Home::default(),
            compare: None,
            balancing: None,
            picking: None,
            dialog: Dialog::None,
            new_name: String::new(),
            new_shape: 0,
            new_fps: crate::model::DEFAULT_FPS,
            delete_project: None,
            importing: false,
            comparing_plans: false,
            only_plan: None,
            raw: None,
            plan_error: None,
            export_final: true,
            export_codec: 0,
            export_size: 0,
            exporting: None,
            message: None,
            ready: ready.clone().map(|f| (f, 0)),
            ready_file: ready,
        };
        app.loader.ask(Job::Scan(videos));
        if let Err(e) = crate::ff::ffmpeg_path().and(crate::ff::ffprobe_path()) {
            app.say(Err(e));
        }
        app
    }

    fn remember(&mut self) {
        if self.open {
            let shelf = Shelf { files: self.files.clone(), folders: self.folders.clone(), hidden: self.hidden.clone() };
            self.shelves.insert(self.p.name.clone(), shelf);
        }
        let memory = Memory { project: self.open.then(|| self.p.name.clone()), libraries: self.shelves.clone() };
        if let Some(f) = memory_file() {
            let _ = std::fs::create_dir_all(f.parent().unwrap());
            let _ = std::fs::write(f, serde_json::to_vec_pretty(&memory).unwrap());
        }
    }

    fn say(&mut self, r: Result<String>) {
        self.message = Some(match r {
            Ok(s) => (s, true, Instant::now()),
            Err(e) => (format!("{e:#}"), false, Instant::now()),
        });
    }

    fn project_file(&self) -> Option<PathBuf> {
        self.store.folder(&self.p.name).ok().map(|d| d.join("project.json"))
    }

    fn stamp_now(&self) -> Option<SystemTime> {
        std::fs::metadata(self.project_file()?).ok()?.modified().ok()
    }

    /// Every file ActionCut knows of, for a plan that gives only a name. The library of the open project goes first:
    /// a file elsewhere with the same name as one in it is left out.
    fn known_files(&self) -> Vec<PathBuf> {
        let mut all = self.files.clone();
        for f in &self.around {
            if !all.contains(f) && !self.files.iter().any(|m| m.file_name() == f.file_name()) && f.is_file() {
                all.push(f.clone());
            }
        }
        all
    }

    /// Lists the files this project and its plans use, wherever they are kept.
    fn list_used(&mut self) {
        for f in used_files(&self.p) {
            if !self.files.contains(&f) && !self.hidden.contains(&f) && f.is_file() {
                self.files.push(f);
            }
        }
        self.files.sort();
    }

    /// Shows a version that is on disk.
    fn take(&mut self, p: Project) {
        self.history_buttons = self.store.can_step(&p.name);
        self.saved = p.clone();
        self.p = p;
        self.list_used();
        self.touched.clear();
        self.stamp = self.stamp_now();
        let known = replace_ids(&self.p);
        let left: Vec<u32> = self.chosen().into_iter().filter(|id| known.contains(id)).collect();
        self.choose(left);
        self.refresh();
    }

    /// Everything that is chosen, the main one first or among them.
    fn chosen(&self) -> Vec<u32> {
        match self.selected {
            Some(id) if self.group.contains(&id) => self.group.clone(),
            one => one.into_iter().collect(),
        }
    }

    fn is_chosen(&self, id: u32) -> bool {
        self.selected.is_some_and(|s| s == id || (self.group.contains(&s) && self.group.contains(&id)))
    }

    fn choose(&mut self, ids: Vec<u32>) {
        self.selected = ids.first().copied();
        self.group = if ids.len() > 1 { ids } else { vec![] };
    }

    fn choose_all(&mut self) {
        self.choose(self.p.clips.iter().map(|c| c.id).collect());
    }

    /// Notes changes to save once the person lets go.
    fn touch(&mut self, ids: &[u32]) {
        for id in ids {
            if !self.touched.contains(id) {
                self.touched.push(*id);
            }
        }
    }

    /// Takes back what was changed by hand since a plan was imported: all of it, or only on some items.
    fn reset_to_plan(&mut self, only: Option<Vec<u32>>) {
        self.save_now();
        let Some(used) = self.p.plans.iter().find(|x| x.used).map(|x| x.id) else { return };
        let Some(origin) = crate::plan::origin(&self.store, &self.p, used) else {
            return self.say(Err(anyhow::anyhow!("Bản này nhập từ trước nên không còn nội dung ban đầu. Nhập lại file rồi dùng bản mới nhập.")));
        };
        let before = self.saved.revision;
        self.change(|p| {
            if !p.plans.iter().any(|x| x.used && x.id == used) {
                anyhow::bail!("vừa có bản chỉnh sửa khác được chọn ở nơi khác");
            }
            crate::plan::reset(p, &origin, only.as_deref())
        });
        if self.saved.revision != before {
            self.fit_timeline |= only.is_none();
            self.say(Ok("Đã đặt lại theo bản chỉnh sửa. Ctrl+Z để lấy lại phần vừa bỏ.".into()));
        }
    }

    /// Sends the shown project to the preview.
    fn refresh(&mut self) {
        self.frame = self.frame.clamp(0, (self.p.total_frames() - 1).max(0));
        if self.p.clips.is_empty() {
            self.picture = None;
        }
        self.send_beside();
        self.player.set_project(&self.p, self.frame);
    }

    fn open_project(&mut self, name: &str) {
        self.save_now();
        let loaded = self.store.load(name).and_then(|p| match crate::plan::is_old(&p) {
            true => self.store.change(name, |p| Ok(crate::plan::upgrade(p))).map(|r| r.0),
            false => Ok(p),
        });
        match loaded {
            Ok(p) => {
                self.remember();
                let shelf = match self.shelves.get(name) {
                    Some(s) => s.clone(),
                    // What was dropped on the start page goes into the project made for it.
                    None if !self.open => Shelf { files: self.files.clone(), folders: self.folders.clone(), hidden: vec![] },
                    None => Shelf::default(),
                };
                (self.files, self.folders, self.hidden) = (shelf.files, shelf.folders, shelf.hidden);
                self.files.retain(|f| f.is_file());
                for f in &self.folders {
                    self.loader.ask_again(Job::Scan(f.clone()));
                }
                self.player.stop();
                self.show_beside(None);
                self.picking = None;
                self.pending_size = None;
                if let Some(c) = p.clips.first() {
                    self.loader.ask(Job::Probe(c.file.clone()));
                }
                (self.open, self.frame, self.selected, self.fit_timeline) = (true, 0, None, true);
                // What the project is made of is always there when it opens.
                let used = used_files(&p);
                self.hidden.retain(|h| !used.contains(h));
                self.take(p);
                self.remember();
            }
            Err(e) => self.say(Err(e)),
        }
    }

    fn change(&mut self, f: impl FnOnce(&mut Project) -> Result<()>) {
        if !self.open {
            self.dialog = Dialog::New;
            return;
        }
        self.save_now();
        match self.store.change(&self.p.name.clone(), f) {
            Ok((p, ())) => self.take(p),
            Err(e) => {
                self.say(Err(e));
                self.p = self.saved.clone();
                self.refresh();
            }
        }
    }

    /// Saves an item that was changed by a drag or a control, once the person lets go.
    fn save_touched(&mut self, ctx: &egui::Context) {
        if !ctx.input(|i| i.pointer.any_down()) && self.drag.is_none() && !ctx.text_edit_focused() {
            self.save_now();
        }
    }

    fn save_now(&mut self) {
        let ids = std::mem::take(&mut self.touched);
        if ids.is_empty() || self.p == self.saved {
            return;
        }
        let mine = self.p.clone();
        let infos = self.infos.clone();
        self.change(|p| {
            if !ids.iter().all(|id| edit::replace_item(p, &mine, *id)) {
                anyhow::bail!("mục này vừa bị xoá ở nơi khác");
            }
            for c in p.clips.iter().chain(p.overlays.iter().map(|o| &o.clip)).filter(|c| ids.contains(&c.id)) {
                check_clip(c, infos.get(&c.file).map_or(c.end, |i| i.duration))?;
            }
            Ok(())
        });
    }

    /// Picks up edits made by the agent or another window.
    fn watch(&mut self) {
        if !self.open || !self.touched.is_empty() || self.drag.is_some() || self.checked.elapsed() < Duration::from_millis(400) {
            return;
        }
        self.checked = Instant::now();
        let now = self.stamp_now();
        if now == self.stamp {
            return;
        }
        self.stamp = now;
        if let Ok(p) = self.store.load(&self.p.name)
            && p != self.saved
        {
            self.take(p);
            let by = self.watching.newest_editor(&self.store.dir, &self.p.name);
            self.say(Ok(format!("Project vừa được {} cập nhật", by.unwrap_or("nơi khác"))));
        }
    }

    fn step(&mut self, back: bool) {
        if !self.open {
            return;
        }
        self.save_now();
        let name = self.p.name.clone();
        let r = if back { self.store.undo(&name) } else { self.store.redo(&name) };
        if let Ok(p) = r {
            self.take(p);
        }
    }

    fn seek(&mut self, frame: i64) {
        let frame = frame.clamp(0, (self.p.total_frames() - 1).max(0));
        if self.player.playing() || self.player.preparing() {
            self.player.stop();
        } else if frame == self.frame {
            return;
        }
        self.frame = frame;
        self.player.show(frame);
    }

    fn toggle_play(&mut self) {
        if self.player.playing() || self.player.preparing() {
            self.player.stop();
        } else if !self.p.clips.is_empty() {
            let at_end = self.frame >= self.p.total_frames() - 1;
            self.player.play(if at_end { 0 } else { self.frame });
        }
    }

    fn known(&mut self, file: &Path) -> Option<MediaInfo> {
        if !self.infos.contains_key(file) {
            match media::probe(file) {
                Ok(i) => {
                    self.infos.insert(file.to_path_buf(), i);
                }
                Err(e) => self.say(Err(e)),
            }
        }
        self.infos.get(file).cloned()
    }

    fn add_clip(&mut self, file: &Path, index: Option<usize>) {
        let Some(info) = self.known(file) else { return };
        if !info.has_video {
            return self.add_music(file, 0.0);
        }
        let first = self.p.clips.is_empty();
        self.change(|p| {
            if !info.still {
                p.size_from_first_video(info.width, info.height);
            }
            let end = info.clip_end();
            let c = Clip::new(p.take_id(), info.path, end);
            p.clips.insert(index.unwrap_or(usize::MAX).min(p.clips.len()), c);
            Ok(())
        });
        self.fit_timeline |= first;
    }

    fn add_overlay(&mut self, file: &Path, at: f64) {
        if crate::stock::owns(file) {
            return self.add_sticker(file, at);
        }
        let Some(info) = self.known(file) else { return };
        self.change(|p| {
            let end = info.clip_end();
            let mut clip = Clip::new(p.take_id(), info.path, end);
            clip.mute = true;
            let mut rect = [0.0, 0.0, 1.0, 1.0];
            if info.alpha {
                // Most likely a logo: whole, in the top right corner.
                (rect, clip.fit) = ([0.66, 0.04, 0.3, 0.3], Fit::Fit);
            }
            p.overlays.push(Overlay { at, rect, clip });
            Ok(())
        });
    }

    fn add_music(&mut self, file: &Path, at: f64) {
        let Some(info) = self.known(file) else { return };
        self.change(|p| {
            let id = p.take_id();
            p.music.push(Music {
                id,
                file: info.path,
                at,
                start: 0.0,
                duration: None,
                volume_db: -12.0,
                fade_in: 0.5,
                fade_out: 2.0,
                repeat: true,
                duck_db: 0.0,
                plan: None,
            });
            Ok(())
        });
    }

    fn add_title(&mut self) {
        let at = self.p.seconds(self.frame);
        let mut new = None;
        self.change(|p| {
            let id = p.take_id();
            new = Some(id);
            p.titles.push(Title {
                id,
                text: "Tiêu đề".into(),
                at,
                duration: 3.0,
                place: Place::Center,
                size: 9.0,
                color: "#ffffff".into(),
                bold: true,
                background: false,
                fade: 0.3,
                font: None,
                plan: None,
            });
            Ok(())
        });
        self.selected = new;
        // Past the fade-in, so that the new title can be seen at once.
        self.seek(self.p.frames(at + 0.5));
    }

    fn split(&mut self) {
        let at = self.p.seconds(self.frame);
        self.change(|p| p.split(at).map(|_| ()));
    }

    fn delete(&mut self) {
        let ids = self.chosen();
        if !ids.is_empty() {
            self.choose(vec![]);
            self.change(|p| {
                ids.iter().for_each(|id| edit::remove(p, *id));
                Ok(())
            });
        }
    }

    fn collect(&mut self, ctx: &egui::Context) {
        while let Ok(d) = self.loader.done.try_recv() {
            match d {
                Done::Cameras(result) => {
                    self.camera_scanning = false;
                    self.camera_result = Some(result);
                }
                Done::Files(dir, found) => {
                    if dir == self.videos {
                        self.around = found.clone();
                    }
                    // The answer may be for a project that is no longer open.
                    if !self.folders.contains(&dir) {
                        continue;
                    }
                    let own = self.store.dir.clone();
                    self.files.retain(|f| !f.starts_with(&dir));
                    self.files.extend(found.into_iter().filter(|f| !f.starts_with(&own) || dir.starts_with(&own)));
                    self.files.retain(|f| !self.hidden.contains(f));
                    self.files.sort();
                    self.files.dedup();
                    if self.open {
                        self.list_used();
                    }
                }
                Done::Info(p, Ok(i)) => {
                    self.infos.insert(p.clone(), i.clone());
                    self.use_imported_size(&p, &i);
                }
                Done::Info(p, Err(e)) => {
                    if self.pending_size.as_ref().is_some_and(|(_, path)| path == &p) {
                        self.pending_size = None;
                    }
                    self.broken.insert(p, e);
                }
                Done::Thumb(p, t, picture) => {
                    let texture = picture.map(|i| ctx.load_texture("thumb", i, Default::default()));
                    // Evict in batches so long footage cannot keep growing GPU memory.
                    if self.thumbs.len() >= 512 {
                        let mut ages: Vec<_> = self.thumbs.values().map(|(_, tick)| *tick).collect();
                        let cutoff = *ages.select_nth_unstable(63).1;
                        for ((file, time), _) in self.thumbs.extract_if(|_, (_, tick)| *tick <= cutoff) {
                            self.loader.forget_thumb(file, time);
                        }
                    }
                    self.thumb_tick += 1;
                    self.thumbs.insert((p, t), (texture, self.thumb_tick));
                }
                Done::Rewrite(project, id, result) => {
                    let same = self.open && self.p.name == project;
                    if same && result.is_ok() {
                        if let Ok(p) = self.store.load(&project) {
                            self.take(p);
                            self.fit_timeline = true;
                        }
                        self.say(Ok("Đã lưu bản chỉnh sửa. Ctrl+Z để lấy lại bản trước.".into()));
                    }
                    let fresh = result.is_ok().then(|| self.plan_text(id));
                    if let Some(r) = self.raw.as_mut().filter(|r| same && r.id == id) {
                        r.saving = false;
                        r.error = result.err();
                        if let Some(text) = fresh {
                            (r.before, r.text) = (text.clone(), text);
                        }
                    }
                }
                Done::Plan(result) => {
                    self.importing = false;
                    match result {
                        Ok((name, new)) => {
                            if new || (self.open && self.p.name == name) {
                                self.dialog = Dialog::None;
                                self.open_project(&name);
                                self.comparing_plans = true;
                                self.only_plan = None;
                            }
                            self.say(Ok(format!("Đã nhập bản chỉnh sửa vào dự án {name}. Tích từng file trong Thư viện để xem và so sánh.")));
                        }
                        Err(e) => self.plan_error = Some(e),
                    }
                }
            }
        }
        if let Some(p) = self.player.picture() {
            if self.player.playing() {
                self.frame = p.frame;
            }
            let image = p.image;
            match &mut self.picture {
                Some(t) => t.set(image, Default::default()),
                None => self.picture = Some(ctx.load_texture("picture", image, Default::default())),
            }
        }
        if let Some(e) = self.player.error() {
            self.say(Err(anyhow::anyhow!(e)));
        }
        let dropped: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        let (plans, others): (Vec<_>, Vec<_>) = dropped.into_iter().partition(|f| media::has_ext(f, &["json"]));
        self.import_plans(plans);
        for f in others {
            self.import(f);
        }
    }

    /// Into the open project, or into a new one from the start page.
    fn import_plans(&mut self, files: Vec<PathBuf>) {
        if !self.importing && !files.is_empty() {
            self.save_now();
            self.importing = true;
            let into = self.open.then(|| self.p.name.clone());
            self.loader.ask_again(Job::Plan(files, self.store.dir.clone(), into, self.known_files()));
        }
    }

    fn plan_text(&self, id: u32) -> String {
        crate::plan::version(&self.p, id).map(|v| crate::plan::to_text(&v)).unwrap_or_default()
    }

    /// The text of one plan. The person can change it; it is saved only when all of it is right.
    fn raw_plan(&mut self, ui: &mut egui::Ui, height: f32) {
        let Some(r) = &mut self.raw else { return };
        let room = if r.error.is_some() { height - 120.0 } else { height };
        egui::ScrollArea::both().id_salt("raw").max_height(room.max(140.0)).show(ui, |ui| {
            ui.add_enabled(!r.saving, egui::TextEdit::multiline(&mut r.text).code_editor().desired_width(f32::INFINITY).desired_rows(12));
        });
        if let Some(e) = &r.error {
            egui::ScrollArea::vertical().id_salt("raw error").max_height(110.0).show(ui, |ui| ui.colored_label(Color32::from_rgb(255, 130, 110), e));
        }
        let changed = r.text != r.before;
        let (mut save, mut again) = (false, false);
        ui.horizontal(|ui| {
            save = ui.add_enabled(changed && !r.saving, theme::main_button("💾 Lưu thay đổi")).on_hover_text("Kiểm tra rồi mới lưu. Có lỗi thì giữ nguyên bản cũ.").clicked();
            again = ui.add_enabled(!r.saving, egui::Button::new("⟲ Hoàn lại")).on_hover_text("Bỏ phần vừa sửa, lấy lại nội dung đang lưu").clicked();
            if r.saving {
                ui.weak("Đang kiểm tra...");
            } else if ui.button("📋 Chép").clicked() {
                ui.ctx().copy_text(r.text.clone());
            }
        });
        let (id, before, text) = (r.id, r.before.clone(), r.text.clone());
        if save {
            (r.saving, r.error) = (true, None);
            let job = Rewrite { projects: self.store.dir.clone(), project: self.p.name.clone(), id, before, text, library: self.known_files() };
            self.loader.ask_again(Job::Rewrite(Box::new(job)));
        } else if again {
            let text = self.plan_text(id);
            self.raw = Some(Raw { id, before: text.clone(), text, error: None, saving: false, open: true, leaving: false });
        }
    }

    /// What each JSON file does to the source videos, side by side.
    fn plan_changes(&mut self, ctx: &egui::Context) {
        if !self.open || self.p.plans.is_empty() {
            self.comparing_plans = false;
            self.raw = None;
            return;
        }
        let mut columns = Vec::new();
        let only = self.only_plan.filter(|id| self.p.plans.iter().any(|x| x.id == *id));
        for x in self.p.plans.iter().filter(|x| only.is_none_or(|id| x.id == id)) {
            let Some(v) = crate::plan::version(&self.p, x.id) else { continue };
            for c in &v.clips {
                if !self.infos.contains_key(&c.file) {
                    self.loader.ask(Job::Probe(c.file.clone()));
                }
            }
            columns.push((x.id, x.name.clone(), x.used, crate::plan::summary(&v, |f| self.infos.get(f).map(|i| i.duration))));
        }
        const COLUMN: f32 = 290.0;
        let screen = ctx.content_rect().size();
        let reading = only.is_some() && self.raw.as_ref().is_some_and(|r| r.open);
        let wide = if reading { (screen.x - 80.0).min(820.0) } else { 0.0 }.max(columns.len() as f32 * (COLUMN + 20.0)).min(screen.x - 80.0).max(COLUMN);
        let mut tick = None;
        let m = egui::Modal::new(egui::Id::unique("plan_changes")).show(ctx, |ui| {
            ui.set_width(wide);
            let mut close = theme::title(ui, if only.is_some() { "Chi tiết bản chỉnh sửa" } else { "So sánh các bản chỉnh sửa" });
            if let Some(id) = only {
                let open = self.raw.as_ref().is_some_and(|r| r.id == id && r.open);
                let mut now = open;
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut now, false, "Thay đổi");
                    ui.selectable_value(&mut now, true, "Mã JSON").on_hover_text("Xem và sửa trực tiếp nội dung bản này");
                });
                if now != open {
                    self.save_now();
                    match self.raw.as_mut().filter(|r| r.id == id && (r.text != r.before || r.saving)) {
                        Some(r) => r.open = now,
                        None => {
                            let text = self.plan_text(id);
                            self.raw = Some(Raw { id, before: text.clone(), text, error: None, saving: false, open: now, leaving: false });
                        }
                    }
                }
            }
            let raw = only.is_some() && self.raw.as_ref().is_some_and(|r| r.open);
            if raw {
                self.raw_plan(ui, (screen.y - 270.0).max(200.0));
            } else {
            ui.weak("Thay đổi so với video gốc");
            ui.add_space(8.0);
            egui::ScrollArea::both().max_height((screen.y - 200.0).max(200.0)).show(ui, |ui| {
                ui.horizontal_top(|ui| {
                    for (id, name, used, lines) in &columns {
                        ui.push_id(id, |ui| {
                            ui.vertical(|ui| {
                                ui.set_width(COLUMN);
                                let mut on = *used;
                                if ui.checkbox(&mut on, RichText::new(name).strong()).changed() {
                                    tick = Some((*id, on));
                                }
                                for line in lines {
                                    ui.add(egui::Label::new(format!("• {line}")).wrap());
                                }
                            });
                        });
                    }
                });
            });
            }
            let dirty = only.is_some() && self.raw.as_ref().is_some_and(|r| r.text != r.before || r.saving);
            if let Some(r) = self.raw.as_mut().filter(|_| dirty) {
                // What was typed is not thrown away by one click.
                r.leaving |= close;
                close = false;
                if r.leaving && !r.saving {
                    ui.horizontal(|ui| {
                        ui.colored_label(theme::YELLOW, "Bạn chưa lưu thay đổi.");
                        close = ui.button("Bỏ thay đổi và đóng").clicked();
                        if ui.button("Sửa tiếp").clicked() {
                            r.leaving = false;
                        }
                    });
                }
            } else if only.is_some() && self.p.plans.len() > 1 {
                self.raw.iter_mut().for_each(|r| r.leaving = false);
                ui.add_space(8.0);
                if ui.button("So sánh với các bản khác").clicked() {
                    self.only_plan = None;
                }
            }
            close
        });
        // A click outside must not lose what was typed.
        let dirty = only.is_some() && self.raw.as_ref().is_some_and(|r| r.text != r.before || r.saving);
        if let Some((id, on)) = tick {
            self.change(|p| crate::plan::set_used(p, id, on));
            self.fit_timeline = true;
        }
        if m.inner || (!dirty && m.should_close()) {
            self.comparing_plans = false;
            self.raw = None;
        }
    }

    /// The imported JSON files, with a tick for the one in use.
    fn plan_list(&mut self, ui: &mut egui::Ui) {
        let plans: Vec<(u32, String, bool)> = self.p.plans.iter().map(|x| (x.id, x.name.clone(), x.used)).collect();
        if plans.is_empty() {
            return;
        }
        ui.separator();
        ui.strong("Bản chỉnh sửa").on_hover_text("Mỗi bản là một cách dựng. Tích một bản để xem và dùng nó; bỏ tích để về video gốc chưa chỉnh.");
        let (mut tick, mut drop) = (None, None);
        egui::ScrollArea::vertical().id_salt("plans").max_height(120.0).show(ui, |ui| {
            for (id, name, used) in &plans {
                ui.push_id(id, |ui| {
                    ui.horizontal(|ui| {
                        let short: String = if name.chars().count() > 24 { name.chars().take(23).chain(['…']).collect() } else { name.clone() };
                        let mut on = *used;
                        if ui.checkbox(&mut on, short).on_hover_text(name).changed() {
                            tick = Some((*id, on));
                        }
                        if ui.button("📊").on_hover_text("Xem chi tiết bản này đã chỉnh gì").clicked() {
                            self.comparing_plans = true;
                            self.only_plan = Some(*id);
                        }
                        if ui.button("🗑").on_hover_text("Xoá. Bỏ file này khỏi dự án, kể cả phần đã chỉnh trong nó. File trên máy vẫn còn. Ctrl+Z để lấy lại.").clicked() {
                            drop = Some(*id);
                        }
                    });
                });
            }
        });
        if let Some((id, on)) = tick {
            self.change(|p| crate::plan::set_used(p, id, on));
            self.fit_timeline = true;
        }
        if let Some(id) = drop {
            self.change(|p| crate::plan::forget(p, id));
            self.fit_timeline = true;
        }
    }

    fn plan_button(&mut self, ui: &mut egui::Ui) {
        let name = if self.importing { "Đang nạp..." } else { "📥 Nhập bản chỉnh sửa" };
        let b = ui.add_enabled(!self.importing, egui::Button::new(name)).on_hover_text("Nhập một hoặc nhiều bản chỉnh sửa (.json) do AI viết");
        if b.clicked()
            && let Some(f) = rfd::FileDialog::new().add_filter("Bản chỉnh sửa", &["json"]).pick_files()
        {
            self.import_plans(f);
        }
    }

    /// The format for an agent, with the videos in the library so that it can name them.
    fn plan_guide(&self) -> String {
        let mut text = String::from(crate::plan::GUIDE);
        text += &crate::looks::guide();
        text += "\n## Video, ảnh và nhạc trong thư viện\n\n";
        // The start page has no library of its own.
        let files = if self.open { self.files.clone() } else { self.known_files() };
        if files.is_empty() {
            text += "Thư viện đang trống. Hãy hỏi người dùng đường dẫn hoặc tên file video.\n";
        }
        for f in files.iter().take(200) {
            text += &format!("- {}", f.display());
            match self.infos.get(f) {
                Some(i) if i.still => text += &format!(" (ảnh, {}x{})\n", i.width, i.height),
                Some(i) if i.has_video => text += &format!(" ({:.1} giây, {}x{}, {:.0} fps)\n", i.duration, i.width, i.height, i.fps),
                Some(i) => text += &format!(" ({:.1} giây, chỉ có tiếng)\n", i.duration),
                None => text += "\n",
            }
        }
        text += &crate::stock::guide();
        text + "\n## Yêu cầu của người dùng\n\n"
    }

    /// Files or folders from outside, dropped on the window or chosen in a dialog.
    fn import(&mut self, path: PathBuf) {
        let path = dunce::canonicalize(&path).unwrap_or(path);
        if path.is_dir() {
            if !self.folders.contains(&path) {
                self.folders.push(path.clone());
            }
            // Choosing the folder again brings back what was taken off the list.
            self.hidden.retain(|h| !h.starts_with(&path));
            self.remember();
            self.loader.ask_again(Job::Scan(path));
            if !self.open {
                self.dialog = Dialog::New;
            }
        } else if media::has_ext(&path, &["json"]) {
            self.import_plans(vec![path]);
        } else if media::is_media(&path) {
            self.hidden.retain(|h| *h != path);
            if self.open && self.p.auto_size && self.p.clips.is_empty() && self.pending_size.is_none()
                && media::has_ext(&path, media::VIDEO_EXT)
            {
                self.pending_size = Some((self.p.name.clone(), path.clone()));
                if let Some(info) = self.infos.get(&path).cloned() {
                    self.use_imported_size(&path, &info);
                } else {
                    self.loader.ask_again(Job::Probe(path.clone()));
                }
            }
            if !self.files.contains(&path) {
                self.files.push(path);
                self.files.sort();
            }
            self.remember();
            if !self.open {
                self.dialog = Dialog::New;
            }
        } else {
            self.say(Err(anyhow::anyhow!("{} không phải file video, ảnh hay nhạc", path.display())));
        }
    }

    fn use_imported_size(&mut self, path: &Path, info: &MediaInfo) {
        if self.pending_size.as_ref().is_some_and(|(_, pending)| pending == path) {
            let (project, _) = self.pending_size.take().unwrap();
            if self.open && self.p.name == project && info.has_video && info.width >= 2 && info.height >= 2 {
                self.change(|p| {
                    p.size_from_first_video(info.width, info.height);
                    Ok(())
                });
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if !self.open || ctx.text_edit_focused() || self.dialog != Dialog::None || self.delete_project.is_some() || self.comparing_plans {
            return;
        }
        let hit = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
        if hit(Modifiers::NONE, Key::Escape) {
            self.picking = None;
            self.show_beside(None);
            if self.chosen().len() > 1 {
                self.choose(vec![]);
            }
        } else if hit(Modifiers::COMMAND, Key::A) {
            self.choose_all();
        } else if hit(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) || hit(Modifiers::COMMAND, Key::Y) {
            self.step(false);
        } else if hit(Modifiers::COMMAND, Key::Z) {
            self.step(true);
        } else if hit(Modifiers::NONE, Key::Space) {
            self.toggle_play();
        } else if hit(Modifiers::NONE, Key::S) {
            self.split();
        } else if hit(Modifiers::NONE, Key::Delete) || hit(Modifiers::NONE, Key::Backspace) {
            self.delete();
        } else if hit(Modifiers::NONE, Key::ArrowLeft) {
            self.seek(self.frame - 1);
        } else if hit(Modifiers::NONE, Key::ArrowRight) {
            self.seek(self.frame + 1);
        } else if hit(Modifiers::NONE, Key::Home) {
            self.seek(0);
        } else if hit(Modifiers::NONE, Key::End) {
            self.seek(i64::MAX);
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        // Reserve the right edge before laying out the variable-width project name.
        let mut row = ui.available_rect_before_wrap();
        row.max.x -= 6.0;
        let compact = row.width() < 1120.0;
        let progress = self.exporting.is_some() && !compact;
        let mut actions = ui.new_child(egui::UiBuilder::new().max_rect(row).layout(egui::Layout::right_to_left(egui::Align::Center)));
        if actions.add_enabled(!self.p.clips.is_empty(), theme::main_button("📤 Xuất video")).clicked() {
            self.dialog = Dialog::Export;
        }
        if let Some(e) = &self.exporting {
            let part = e.done.load(Ordering::Relaxed) as f32 / e.total.max(1) as f32;
            if progress {
                actions.add(egui::ProgressBar::new(part).desired_width(120.0).show_percentage());
            } else {
                actions.label(format!("{:.0}%", part * 100.0));
            }
        }
        ui.set_max_width(actions.available_width());
        if compact {
            ui.spacing_mut().button_padding.x = 5.0;
            ui.spacing_mut().item_spacing.x = 4.0;
        }
        ui.horizontal_centered(|ui| {
            if ui.button("🏠 Trang chủ").clicked() {
                self.save_now();
                self.player.stop();
                self.remember();
                self.open = false;
                self.home.refresh();
                self.pending_size = None;
                (self.files, self.folders, self.hidden) = (vec![], vec![], vec![]);
                self.remember();
            }
            let mut pick = None;
            let width = (ui.available_width() - if compact { 510.0 } else { 590.0 }).clamp(80.0, 220.0);
            ui.allocate_ui(vec2(width, ui.available_height()), |ui| {
                egui::ComboBox::from_id_salt("project").width(width).truncate().selected_text(&self.p.name).show_ui(ui, |ui| {
                    for n in self.store.list() {
                        if ui.selectable_label(self.open && n == self.p.name, &n).clicked() {
                            pick = Some(n);
                        }
                    }
                }).response.on_hover_text(&self.p.name);
            });
            if let Some(n) = pick {
                self.open_project(&n);
            }
            if ui.button("➕ Project mới").clicked() {
                self.dialog = Dialog::New;
            }
            ui.separator();
            let (undo, redo) = self.history_buttons;
            if ui.add_enabled(undo, egui::Button::new("⟲ Hoàn tác")).on_hover_text("Ctrl+Z").clicked() {
                self.step(true);
            }
            if ui.add_enabled(redo, egui::Button::new("⟳ Làm lại")).on_hover_text("Ctrl+Y").clicked() {
                self.step(false);
            }
            ui.separator();
            if ui.add_enabled(!self.p.clips.is_empty(), egui::Button::new("✂ Tách")).on_hover_text("Tách clip tại vạch đỏ (phím S)").clicked() {
                self.split();
            }
            if ui.add_enabled(self.selected.is_some(), egui::Button::new("🗑 Xoá")).on_hover_text("Xoá mục đang chọn (phím Delete)").clicked() {
                self.delete();
            }
            if ui.add_enabled(self.open, egui::Button::new("🗛 Thêm chữ")).clicked() {
                self.add_title();
            }
        });
    }

    fn dashboard_header(&mut self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add(egui::Image::new((self.logo.id(), vec2(40.0, 40.0))));
            ui.label(RichText::new("ActionCut").size(24.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add_sized([132.0, 34.0], theme::main_button("➕ Dự án mới")).clicked() {
                    self.dialog = Dialog::New;
                }
                self.plan_button(ui);
                if ui.button("📋 Chép mẫu cho AI").on_hover_text("Chép cách viết bản chỉnh sửa và danh sách video trong thư viện, để dán cho AI").clicked() {
                    ui.ctx().copy_text(self.plan_guide());
                    self.say(Ok("Đã chép. Dán cho AI rồi viết thêm yêu cầu của bạn.".into()));
                }
                if ui.button("💾 Lưu mẫu").on_hover_text("Lưu bản mẫu thành file để gửi cho AI").clicked()
                    && let Some(f) = rfd::FileDialog::new().add_filter("Văn bản", &["md", "txt"]).set_file_name("mau-json-actioncut.md").save_file()
                {
                    let saved = std::fs::write(&f, self.plan_guide());
                    self.say(saved.map(|()| format!("Đã lưu {}", f.display())).map_err(Into::into));
                }
            });
        });
    }

    fn library(&mut self, ui: &mut egui::Ui) {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.strong("Thư viện");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("🔃 Tải lại").on_hover_text("Tìm lại file mới trong các thư mục").clicked() {
                    for f in self.folders.clone() {
                        self.loader.ask_again(Job::Scan(f));
                    }
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            let all = [media::VIDEO_EXT, media::IMAGE_EXT, AUDIO_EXT].concat();
            if ui.add(theme::main_button("➕ Thêm video, ảnh, nhạc")).on_hover_text("Chọn một hoặc nhiều file video, ảnh, nhạc hay tiếng").clicked()
                && let Some(files) = rfd::FileDialog::new().add_filter("Video, ảnh và nhạc", &all).add_filter("Video", media::VIDEO_EXT).add_filter("Ảnh", media::IMAGE_EXT).add_filter("Nhạc", AUDIO_EXT).pick_files()
            {
                for file in files { self.import(file); }
            }
            if ui.button("📁 Thêm thư mục").on_hover_text("Thêm mọi video, ảnh và nhạc trong một thư mục").clicked()
                && let Some(d) = rfd::FileDialog::new().pick_folder()
            {
                self.import(d);
            }
            if self.open {
                self.plan_button(ui);
            }
        });
        if self.open {
            self.plan_list(ui);
        }
        ui.separator();
        if self.files.is_empty() {
            ui.label("Chưa có video, ảnh hay nhạc. Bấm Thêm video, ảnh, nhạc hoặc Thêm thư mục, hoặc kéo file từ máy thả vào cửa sổ này.");
        }
        let (mut add, mut hide) = (None, None);
        const ROW: f32 = 58.0;
        ui.scope(|ui| {
            for index in 0..self.files.len() {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), egui::Sense::click_and_drag());
                if !ui.is_rect_visible(rect) {
                    continue;
                }
                let file = self.files[index].clone();
                if !self.infos.contains_key(&file) && !self.broken.contains_key(&file) {
                    self.loader.ask(Job::Probe(file.clone()));
                }
                let info = self.infos.get(&file).cloned();
                if r.hovered() {
                    ui.painter().rect_filled(rect, 4.0, Color32::from_gray(52));
                }
                let frame = egui::Rect::from_min_size(rect.min + vec2(4.0, 4.0), vec2(88.0, 50.0));
                ui.painter().rect_filled(frame, 3.0, Color32::from_gray(18));
                if let Some(i) = info.as_ref().filter(|i| i.has_video) {
                    if let Some(t) = self.thumb(&file, i.duration / 2.0) {
                        let k = (frame.width() / i.width as f32).min(frame.height() / i.height as f32);
                        let r = egui::Rect::from_center_size(frame.center(), vec2(i.width as f32 * k, i.height as f32 * k));
                        ui.painter().image(t, r, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                    }
                } else if info.is_some() {
                    ui.painter().text(frame.center(), egui::Align2::CENTER_CENTER, "Nhạc", egui::FontId::proportional(13.0), Color32::from_rgb(110, 210, 160));
                }
                let mut words = rect.shrink(2.0);
                words.max.x -= 24.0;
                let paint = ui.painter().with_clip_rect(words);
                let left = frame.right() + 8.0;
                let name = file.file_name().unwrap_or_default().to_string_lossy();
                paint.text(egui::pos2(left, rect.top() + 18.0), egui::Align2::LEFT_CENTER, name, egui::FontId::proportional(13.0), Color32::from_gray(230));
                let note = match (&info, self.broken.get(&file)) {
                    (Some(i), _) if i.still => format!("Ảnh  {}x{}", i.width, i.height),
                    (Some(i), _) if i.has_video => format!("{}  {}x{}  {:.0} fps", time_text(i.duration), i.width, i.height, i.fps),
                    (Some(i), _) => time_text(i.duration),
                    (None, Some(_)) => "Không đọc được".into(),
                    _ => "Đang đọc...".into(),
                };
                paint.text(egui::pos2(left, rect.top() + 38.0), egui::Align2::LEFT_CENTER, note, egui::FontId::proportional(12.0), Color32::from_gray(150));
                let cross = egui::Rect::from_center_size(egui::pos2(rect.right() - 14.0, rect.top() + 18.0), vec2(22.0, 22.0));
                let x = ui.interact(cross, ui.unique_id().with(("hide", &file)), egui::Sense::click());
                let shade = if x.hovered() { Color32::from_rgb(255, 130, 110) } else { Color32::from_gray(150) };
                ui.painter().text(cross.center(), egui::Align2::CENTER_CENTER, "×", egui::FontId::proportional(18.0), shade);
                if x.on_hover_text("Bỏ khỏi thư viện. File trên máy vẫn còn; bấm Thêm video, ảnh, nhạc để đưa lại.").clicked() {
                    hide = Some(file.clone());
                }
                if info.is_some() {
                    r.dnd_set_drag_payload(file.clone());
                    if r.double_clicked() {
                        add = Some(file.clone());
                    }
                    r.on_hover_text("Kéo xuống timeline, hoặc nhấp đúp để thêm vào cuối");
                } else if let Some(e) = self.broken.get(&file) {
                    r.on_hover_text(e);
                }
            }
        });
        ui.separator();
        egui::CollapsingHeader::new("Camera DJI (thử nghiệm)").show(ui, |ui| {
            ui.label("Tìm thiết bị Bluetooth gần đây. Kết nối và tải video qua Wi-Fi đang phát triển.");
            if ui.add_enabled(!self.camera_scanning, egui::Button::new("📷 Tìm camera")).clicked() {
                self.camera_scanning = true;
                self.camera_result = None;
                self.loader.ask_again(Job::Cameras);
            }
            if self.camera_scanning { ui.label("Đang tìm Bluetooth..."); }
            if let Some(result) = &self.camera_result {
                match result {
                    Ok(items) if items.is_empty() => { ui.label("Không tìm thấy thiết bị DJI/Osmo. Bật camera và Bluetooth rồi thử lại."); }
                    Ok(items) => for item in items { ui.label(&item.name); },
                    Err(e) => { ui.label(format!("Không thể tìm Bluetooth: {e}")); }
                }
            }
        });
        if let Some(f) = add {
            self.add_clip(&f, None);
        }
        if let Some(f) = hide {
            self.files.retain(|x| *x != f);
            self.hidden.push(f);
            self.remember();
        }
    }

    /// The name of a file being dragged, beside the pointer.
    fn carried(&self, ui: &egui::Ui) {
        if let (Some(f), Some(at)) = (egui::DragAndDrop::payload::<PathBuf>(ui.ctx()), ui.input(|i| i.pointer.latest_pos())) {
            let paint = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("dragged")));
            paint.text(at + vec2(14.0, 14.0), egui::Align2::LEFT_TOP, f.file_name().unwrap_or_default().to_string_lossy(), egui::FontId::proportional(13.0), Color32::WHITE);
        }
    }

    fn monitor(&mut self, ui: &mut egui::Ui) {
        let controls = 40.0;
        let space = ui.available_size() - vec2(0.0, controls);
        let (rect, r) = ui.allocate_exact_size(space.max(vec2(10.0, 10.0)), egui::Sense::click_and_drag());
        let k = (rect.width() / self.p.width as f32).min(rect.height() / self.p.height as f32);
        let screen = egui::Rect::from_center_size(rect.center(), vec2(self.p.width as f32 * k, self.p.height as f32 * k));
        ui.painter().rect_filled(screen, 0.0, Color32::BLACK);
        if let Some(t) = &self.picture {
            ui.painter().image(t.id(), screen, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
        }
        if !self.over_picture(ui, screen, &r) && !self.move_overlay(ui, screen, &r) && r.clicked() {
            self.toggle_play();
        }
        ui.horizontal(|ui| {
            ui.set_height(controls - 8.0);
            let label = if self.player.preparing() {
                "Đang trộn tiếng..."
            } else if self.player.playing() {
                "⏸ Dừng"
            } else {
                "▶ Phát"
            };
            if ui.add_sized([130.0, 28.0], egui::Button::new(label)).on_hover_text("Phím cách").clicked() {
                self.toggle_play();
            }
            if ui.button("⏮ Về đầu").clicked() {
                self.seek(0);
            }
            ui.monospace(format!("{} / {}", time_text(self.p.seconds(self.frame)), time_text(self.p.seconds(self.p.total_frames()))));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("↔ Vừa khung").on_hover_text("Hiện cả timeline. Ctrl + lăn chuột để phóng to, thu nhỏ").clicked() {
                    self.fit_timeline = true;
                }
                if self.p.clips.len() > 1 && ui.button("Chọn tất cả").on_hover_text("Chọn mọi đoạn để chỉnh cùng lúc (Ctrl+A).\nHoặc kéo chuột ở chỗ trống trên timeline để khoanh vùng, Ctrl + bấm để thêm bớt từng đoạn, Shift + bấm để chọn một dãy.").clicked() {
                    self.choose_all();
                }
                if !self.p.clips.is_empty() && ui.selectable_label(self.compare.is_some(), "👁 So với gốc").on_hover_text("Bên trái là hình gốc chưa chỉnh màu, bên phải là bản hiện tại").clicked() {
                    self.show_beside(if self.compare.is_some() { None } else { Some(Compare::original()) });
                }
            });
        });
    }

    fn inspector(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().slider_width = (ui.available_width() - 185.0).clamp(82.0, 130.0);
        ui.spacing_mut().button_padding.x = 5.0;
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.add_space(6.0);
        let mut changed = vec![];
        let mut ask = None;
        let mut reset = None;
        let chosen = self.chosen();
        // The clips among them, on either track.
        let clips: Vec<u32> = self.p.clips.iter().chain(self.p.overlays.iter().map(|o| &o.clip)).map(|c| c.id).filter(|id| chosen.contains(id)).collect();
        let here = edit::clip_at_frame(&self.p, self.frame);
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if self.p.plans.iter().any(|x| x.used) {
                ui.menu_button("⟲ Đặt lại theo bản chỉnh sửa", |ui| {
                    let (some, name) = match chosen.len() {
                        0 => (here.into_iter().collect(), "Clip tại vị trí phát".to_string()),
                        1 => (chosen.clone(), "Mục đang chọn".to_string()),
                        n => (chosen.clone(), format!("{n} mục đang chọn")),
                    };
                    let hint = "Lấy lại màu, tốc độ, âm thanh... như lúc mới nhập. Chỗ cắt và thứ tự giữ nguyên.";
                    if !some.is_empty() && ui.button(name).on_hover_text(hint).clicked() {
                        reset = Some(Some(some));
                        ui.close();
                    }
                    if ui.button("Toàn bộ, như lúc mới nhập").on_hover_text("Bỏ hết phần đã sửa tay: cắt ghép, thứ tự, màu, chữ, nhạc").clicked() {
                        reset = Some(None);
                        ui.close();
                    }
                });
            }
            if clips.len() > 1 {
                changed = self.group_panel(ui, &clips, here, &mut ask);
                return;
            }
            if self.selected.is_some() && ui.button("Chỉnh clip tại vị trí phát").clicked() {
                self.save_now();
                self.selected = None;
            }
            if self.selected.is_none() {
                self.project_panel(ui);
                ui.separator();
            }
            let id = self.selected.or(self.touched.first().copied()).or(here);
            let Some(id) = id else { return };
            if self.selected.is_none() {
                ui.strong("Clip tại vị trí phát");
            }
            let limit = |infos: &HashMap<PathBuf, MediaInfo>, c: &Clip| infos.get(&c.file).map_or(c.end, |i| i.duration);
            if let Some((i, c)) = self.p.clips.iter_mut().enumerate().find(|(_, c)| c.id == id) {
                let before = c.clone();
                let end = limit(&self.infos, c);
                ask = clip_panel(ui, c, Some(end), i > 0).map(|a| (id, a));
                if *c != before { changed.push(id); }
            } else if let Some(o) = self.p.overlays.iter_mut().find(|o| o.clip.id == id) {
                let before = o.clone();
                overlay_panel(ui, o);
                let end = limit(&self.infos, &o.clip);
                ask = clip_panel(ui, &mut o.clip, Some(end), false).map(|a| (id, a));
                if *o != before { changed.push(id); }
            } else if let Some(t) = self.p.titles.iter_mut().find(|t| t.id == id) {
                let before = t.clone();
                title_panel(ui, t);
                if *t != before { changed.push(id); }
            } else if let Some(m) = self.p.music.iter_mut().find(|m| m.id == id) {
                let before = m.clone();
                music_panel(ui, m);
                if *m != before { changed.push(id); }
            }
        });
        if !changed.is_empty() {
            self.touch(&changed);
            self.refresh();
        }
        if let Some(only) = reset {
            self.reset_to_plan(only);
        }
        match ask {
            Some((id, Ask::Auto)) => self.balance(id, None),
            Some((id, Ask::Pick)) => self.picking = Some(id),
            Some((id, Ask::Plain)) => {
                let ids = if clips.len() > 1 { clips } else { vec![id] };
                self.change(|p| ids.iter().try_for_each(|id| p.clip_mut(*id).map(|c| c.color = Color::default())));
            }
            None => {}
        }
    }

    /// The controls of one clip, whose changes reach every chosen clip. Returns the clips that changed.
    fn group_panel(&mut self, ui: &mut egui::Ui, clips: &[u32], here: Option<u32>, ask: &mut Option<(u32, Ask)>) -> Vec<u32> {
        // The one in the picture, so that the person sees what the controls say.
        let id = here.filter(|id| clips.contains(id)).unwrap_or(clips[0]);
        let first = self.p.clips.first().map(|c| c.id);
        let joined = |p: &Project, id: u32| Some(id) != first && p.clips.iter().any(|c| c.id == id);
        let Some(mut before) = self.p.clip_mut(id).ok().map(|c| c.clone()) else { return vec![] };
        ui.strong(format!("Đang chọn {} đoạn", clips.len()));
        ui.weak(if Some(id) == here { "Số bên dưới là của đoạn tại vạch đỏ. Đổi số nào thì mọi đoạn đang chọn đổi theo số đó." } else { "Số bên dưới là của đoạn chọn đầu tiên. Đổi số nào thì mọi đoạn đang chọn đổi theo số đó." });
        let copy = ui.button("Chép hết màu của đoạn này cho cả nhóm").on_hover_text("Bộ lọc, LUT, màu, đường cong, giảm nhiễu và làm nét").clicked();
        if ui.button("Bỏ chọn").on_hover_text("Phím Esc").clicked() {
            self.save_now();
            self.choose(vec![]);
            return vec![];
        }
        // The first clip of the video has nothing to change over from; show what the next one does.
        let other = clips.iter().copied().find(|id| joined(&self.p, *id));
        if !joined(&self.p, id) && let Some(o) = other {
            before.transition = self.p.clip_mut(o).ok().and_then(|c| c.transition);
        }
        let mut now = before.clone();
        *ask = clip_panel(ui, &mut now, None, other.is_some()).map(|a| (id, a));
        if now == before && !copy {
            return vec![];
        }
        for to in clips {
            let join = joined(&self.p, *to);
            let Ok(c) = self.p.clip_mut(*to) else { continue };
            edit::carry(&before, &now, c, join);
            if copy {
                (c.look, c.look_strength, c.lut, c.color) = (now.look, now.look_strength, now.lut.clone(), now.color);
                (c.curves, c.denoise, c.sharpen) = (now.curves.clone(), now.denoise, now.sharpen);
            }
        }
        clips.to_vec()
    }

    fn project_panel(&mut self, ui: &mut egui::Ui) {
        ui.strong("Project");
        ui.label(format!("{}x{}, {:.4} fps", self.p.width, self.p.height, self.p.fps()));
        ui.label(if self.p.auto_size { "Tỷ lệ: chờ video đầu tiên" } else { "Tỷ lệ khung hình" });
        ui.horizontal(|ui| {
            if ui.button("16:9").clicked() {
                self.change(|p| { p.width = 1920; p.height = 1080; p.auto_size = false; Ok(()) });
            }
            if ui.button("9:16").clicked() {
                self.change(|p| { p.width = 1080; p.height = 1920; p.auto_size = false; Ok(()) });
            }
            if ui.button("Theo video").clicked() {
                if let Some(info) = self.p.clips.first().and_then(|c| self.infos.get(&c.file)).cloned() {
                    self.change(|p| {
                        if info.width < 2 || info.height < 2 { anyhow::bail!("không đọc được kích thước video"); }
                        p.width = info.width & !1;
                        p.height = info.height & !1;
                        p.auto_size = false;
                        Ok(())
                    });
                } else if self.p.clips.is_empty() {
                    self.change(|p| { p.auto_size = true; Ok(()) });
                } else {
                    self.say(Err(anyhow::anyhow!("Chờ đọc thông tin video đầu tiên rồi thử lại")));
                }
            }
        });
        ui.label(format!("{} clip, dài {}", self.p.clips.len(), time_text(self.p.seconds(self.p.total_frames()))));
        ui.add_space(8.0);
        let mut even = self.p.target_lufs.is_some();
        if ui.checkbox(&mut even, "Chỉnh âm lượng chuẩn YouTube (-14 LUFS)").clicked() {
            self.change(|p| {
                p.target_lufs = even.then_some(-14.0);
                Ok(())
            });
        }
        ui.add_space(8.0);
        ui.label(format!("Phụ đề: {} câu", self.p.subtitles.len()));
        ui.horizontal(|ui| {
            if ui.button("Nhập file .srt").clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter("Phụ đề", &["srt"]).pick_file()
            {
                let read = std::fs::read_to_string(&f).map_err(anyhow::Error::from).and_then(|t| parse_srt(&t));
                match read {
                    Ok(cues) if !cues.is_empty() => self.change(|p| {
                        p.subtitles = cues;
                        Ok(())
                    }),
                    Ok(_) => self.say(Err(anyhow::anyhow!("file này không có phụ đề"))),
                    Err(e) => self.say(Err(e)),
                }
            }
            if !self.p.subtitles.is_empty() && ui.button("Xoá phụ đề").clicked() {
                self.change(|p| {
                    p.subtitles.clear();
                    Ok(())
                });
            }
        });
        ui.add_space(12.0);
        if self.p.clips.is_empty() {
            ui.weak("Thêm video vào timeline để chỉnh clip tại vị trí phát.");
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        match self.dialog {
            Dialog::None => {}
            Dialog::New => {
                let mut close = false;
                let m = egui::Modal::new(egui::Id::unique("new")).show(ctx, |ui| {
                    ui.set_width(360.0);
                    close |= theme::title(ui, "Project mới");
                    ui.add_space(8.0);
                    let name = ui.add(egui::TextEdit::singleline(&mut self.new_name).hint_text("Tên project").desired_width(f32::INFINITY));
                    if self.new_name.is_empty() && !name.has_focus() {
                        name.request_focus();
                    }
                    ui.add_space(6.0);
                    for (i, s) in SHAPES.iter().enumerate() {
                        ui.radio_value(&mut self.new_shape, i, s.0);
                    }
                    ui.weak("Tự xác định khi bạn thêm video đầu tiên.");
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        ui.label("Khung hình/giây");
                        for f in [24, 25, 30, 50, 60] {
                            ui.selectable_value(&mut self.new_fps, f, f.to_string());
                        }
                    });
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        let enter = ui.input(|i| i.key_pressed(Key::Enter));
                        let ready = !self.new_name.trim().is_empty();
                        if ui.add_enabled(ready, theme::main_button("Tạo")).clicked() || (enter && ready) {
                            let (_, w, h) = SHAPES[self.new_shape];
                            let mut p = Project::new(self.new_name.trim(), w, h, (self.new_fps, 1));
                            p.auto_size = self.new_shape == 0;
                            let asked = p.name.clone();
                            // A deleted project keeps its folder, so its name is still taken and the new one gets a number.
                            let made = match self.store.folder(&asked) {
                                Ok(_) => crate::plan::create(&self.store, p),
                                Err(_) => Err(anyhow::anyhow!("Tên này không dùng được. Tránh các dấu / \\ : * ? \" < > | và dấu chấm ở đầu hay cuối.")),
                            };
                            match made {
                                Ok(p) => {
                                    self.message = None;
                                    self.open_project(&p.name);
                                    if p.name != asked {
                                        self.say(Ok(format!("Tên {asked} đã được dùng (có thể bởi dự án đã xoá), nên dự án mới là {}", p.name)));
                                    }
                                    self.new_name.clear();
                                    self.new_shape = 0;
                                    close = true;
                                }
                                Err(e) => self.say(Err(e)),
                            }
                        }
                        close |= ui.button("Huỷ").clicked();
                    });
                    if let Some((e, false, _)) = &self.message {
                        ui.colored_label(Color32::from_rgb(255, 130, 110), e);
                    }
                });
                if close || m.should_close() {
                    self.new_fps = crate::model::DEFAULT_FPS;
                    // Discard a cancelled drop on the home page before another project opens.
                    if !self.open {
                        self.files.clear();
                        self.folders.clear();
                        self.hidden.clear();
                    }
                    self.dialog = Dialog::None;
                }
            }
            Dialog::Export => {
                let mut close = false;
                let m = egui::Modal::new(egui::Id::unique("export")).show(ctx, |ui| {
                    ui.set_width(380.0);
                    close |= theme::title(ui, "Xuất video");
                    ui.add_space(8.0);
                    if let Some(e) = &self.exporting {
                        let done = e.done.load(Ordering::Relaxed);
                        ui.add(egui::ProgressBar::new(done as f32 / e.total.max(1) as f32).show_percentage());
                        ui.label(if done == 0 { "Đang trộn tiếng..." } else { "Bạn có thể đóng bảng này và edit tiếp." });
                        if ui.button("Dừng xuất").clicked() {
                            e.stop.store(true, Ordering::Relaxed);
                        }
                        return;
                    }
                    ui.strong("Chất lượng");
                    ui.radio_value(&mut self.export_final, true, "Bản đầy đủ, dùng video gốc");
                    ui.radio_value(&mut self.export_final, false, "Bản nháp nhỏ, xuất nhanh");
                    ui.add_space(6.0);
                    if self.export_final {
                        ui.horizontal(|ui| {
                            ui.label("Độ phân giải");
                            let label = if self.export_size == 0 {
                                format!("Theo project ({}x{})", self.p.width, self.p.height)
                            } else {
                                match render::output_size(self.p.width, self.p.height, self.export_size) {
                                    Ok((w, h)) => format!("{}p ({}x{})", self.export_size, w, h),
                                    Err(_) => "Không hỗ trợ".into(),
                                }
                            };
                            egui::ComboBox::from_id_salt("export_size").selected_text(label).show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.export_size, 0, format!("Theo project ({}x{})", self.p.width, self.p.height));
                                for short in [720, 1080, 1440, 2160] {
                                    if let Ok((w, h)) = render::output_size(self.p.width, self.p.height, short) {
                                        let note = if short == 1080 { " · YouTube" } else if short == 2160 { " · 4K" } else { "" };
                                        ui.selectable_value(&mut self.export_size, short, format!("{short}p ({w}x{h}){note}"));
                                    }
                                }
                            });
                        });
                        if self.export_size > self.p.width.min(self.p.height) {
                            ui.weak("Phóng lớn không tự thêm chi tiết cho video gốc độ phân giải thấp.");
                        }
                        ui.weak("YouTube: 1080p và H.264 là lựa chọn phổ biến.");
                        ui.add_space(6.0);
                        ui.strong("Kiểu nén video");
                        for (i, s) in ["H.264, xem được ở mọi nơi", "H.265, file nhỏ hơn nhưng chậm", "H.264 bằng card đồ hoạ, nhanh nhất"].iter().enumerate() {
                            ui.radio_value(&mut self.export_codec, i, *s);
                        }
                    } else {
                        ui.weak("Bản nháp tự dùng kích thước nhỏ và H.264 để xuất nhanh.");
                    }
                    ui.add_space(10.0);
                    if ui.add(theme::main_button("📤 Bắt đầu xuất")).clicked() {
                        self.start_export();
                    }
                });
                if close || m.should_close() {
                    self.dialog = Dialog::None;
                }
            }
        }
        if self.comparing_plans {
            self.plan_changes(ctx);
        }
        if let Some(e) = self.plan_error.clone() {
            let m = egui::Modal::new(egui::Id::unique("plan_error")).show(ctx, |ui| {
                ui.set_width(520.0);
                let close = theme::title(ui, "Chưa nạp được bản chỉnh sửa");
                ui.add_space(8.0);
                egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| ui.label(&e));
                ui.add_space(8.0);
                if ui.button("Chép lỗi để gửi cho AI").clicked() {
                    ui.ctx().copy_text(e.clone());
                }
                close
            });
            if m.inner || m.should_close() {
                self.plan_error = None;
            }
        }
        if let Some(name) = self.delete_project.clone() {
            let mut close = false;
            egui::Modal::new(egui::Id::unique("delete_project")).show(ctx, |ui| {
                ui.heading("Xoá dự án?");
                ui.label(format!("Dự án ‘{name}’ sẽ được ẩn khỏi danh sách."));
                ui.label("Video gốc, lịch sử và video đã xuất vẫn được giữ trong thư mục dự án.");
                ui.horizontal(|ui| {
                    if ui.button("Xoá dự án").clicked() {
                        match self.store.remove(&name) {
                            Ok(()) => { self.shelves.remove(&name); self.home.refresh(); self.remember(); self.say(Ok(format!("Đã xoá dự án {name}"))); close = true; }
                            Err(e) => { self.say(Err(e)); close = true; }
                        }
                    }
                    close |= ui.button("Huỷ").clicked();
                });
            });
            if close { self.delete_project = None; }
        }
    }

    fn start_export(&mut self) {
        let mut p = self.p.active_timeline();
        if self.export_final && self.export_size != 0 {
            match render::output_size(p.width, p.height, self.export_size) {
                Ok((w, h)) => (p.width, p.height) = (w, h),
                Err(e) => return self.say(Err(e)),
            }
        }
        let dir = match self.store.folder(&self.p.name).and_then(|d| Ok(std::fs::create_dir_all(d.join("exports")).map(|_| d.join("exports"))?)) {
            Ok(d) => d,
            Err(e) => return self.say(Err(e)),
        };
        let draft = !self.export_final;
        let file = render::unused_name(&dir, &format!("{}{}", self.p.name, if draft { " draft" } else { "" }));
        let e = Exporting { file: file.clone(), total: self.p.total_frames(), done: Default::default(), stop: Default::default(), result: Default::default() };
        let how = Export { draft, encoder: [Encoder::X264, Encoder::X265, Encoder::Gpu][self.export_codec] };
        let (done, stop, result) = (e.done.clone(), e.stop.clone(), e.result.clone());
        std::thread::spawn(move || {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render::export(&p, &how, &file, &done, &stop)));
            *result.lock().unwrap() = Some(match r {
                Ok(r) => r.map_err(|e| format!("{e:#}")),
                Err(_) => Err("lỗi bên trong khi xuất video".into()),
            });
        });
        self.exporting = Some(e);
    }

    fn check_export(&mut self) {
        let finished = self.exporting.as_ref().and_then(|e| e.result.lock().unwrap().take());
        if let Some(r) = finished {
            let e = self.exporting.take().unwrap();
            match r {
                Ok(_) => {
                    self.say(Ok(format!("Đã xuất xong: {}", e.file.display())));
                    self.dialog = Dialog::None;
                    show_in_folder(&e.file);
                }
                Err(_) if e.stop.load(Ordering::Relaxed) => self.say(Ok("Đã dừng xuất video".into())),
                Err(m) => self.say(Err(anyhow::anyhow!("Xuất video không được: {m}"))),
            }
        }
    }
}

fn replace_ids(p: &Project) -> Vec<u32> {
    let mut v: Vec<u32> = p.clips.iter().chain(p.overlays.iter().map(|o| &o.clip)).map(|c| c.id).collect();
    v.extend(p.titles.iter().map(|t| t.id).chain(p.music.iter().map(|m| m.id)));
    v
}

/// Every source file in the edit on the timeline and in the other plans.
fn used_files(p: &Project) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let mut put = |clips: &[Clip], overlays: &[Overlay], music: &[Music]| {
        let all = clips.iter().map(|c| &c.file).chain(overlays.iter().map(|o| &o.clip.file)).chain(music.iter().map(|m| &m.file));
        for f in all {
            if !out.contains(f) && !crate::stock::owns(f) {
                out.push(f.clone());
            }
        }
    };
    put(&p.clips, &p.overlays, &p.music);
    for x in p.plans.iter().chain(p.base.as_deref()) {
        put(&x.clips, &x.overlays, &x.music);
    }
    out
}

fn show_in_folder(file: &Path) {
    let mut c;
    if cfg!(windows) {
        c = std::process::Command::new("explorer");
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // explorer wants the quotes around the path only, not around the whole argument.
            c.raw_arg(format!("/select,\"{}\"", file.display()));
        }
    } else if cfg!(target_os = "macos") {
        c = std::process::Command::new("open");
        c.arg("-R").arg(file);
    } else {
        return;
    }
    let _ = c.spawn();
}

fn slider(ui: &mut egui::Ui, name: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>, unit: &str) {
    ui.label(name);
    ui.add(egui::Slider::new(v, range).suffix(unit).max_decimals(2));
    ui.end_row();
}

fn slider32(ui: &mut egui::Ui, name: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>) {
    ui.label(name);
    ui.add(egui::Slider::new(v, range).max_decimals(2));
    ui.end_row();
}

fn seconds(ui: &mut egui::Ui, name: &str, v: &mut f64, range: std::ops::RangeInclusive<f64>) {
    ui.label(name);
    ui.add(egui::DragValue::new(v).range(range).speed(0.05).suffix(" giây").max_decimals(2));
    ui.end_row();
}

fn grid(ui: &mut egui::Ui, name: &str, f: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(8.0);
    ui.strong(name);
    egui::Grid::new(name).num_columns(2).spacing([10.0, 6.0]).show(ui, f);
}

/// `file` is how long the source is, or None for several clips at once: each keeps its own part of its file.
fn clip_panel(ui: &mut egui::Ui, c: &mut Clip, file: Option<f64>, can_join: bool) -> Option<Ask> {
    let ask = color_panel(ui, c);
    fine_panel(ui, c);
    grid(ui, "Clip", |ui| {
        if let Some(file) = file {
            let end = c.end;
            seconds(ui, "Từ", &mut c.start, 0.0..=(end - 0.1).max(0.0));
            let start = c.start;
            seconds(ui, "Đến", &mut c.end, start + 0.1..=file.max(start + 0.1));
        }
        ui.label("Tốc độ");
        ui.add(egui::Slider::new(&mut c.speed, 0.1..=8.0).logarithmic(true).suffix("x").max_decimals(2));
        ui.end_row();
        ui.label("");
        ui.horizontal(|ui| {
            for s in [0.25, 0.5, 1.0, 2.0, 4.0] {
                if ui.small_button(format!("{s}x")).clicked() {
                    c.speed = s;
                }
            }
        });
        ui.end_row();
    });
    grid(ui, "Âm thanh", |ui| {
        ui.label("Tắt tiếng");
        ui.checkbox(&mut c.mute, "");
        ui.end_row();
        slider(ui, "Âm lượng", &mut c.volume_db, -40.0..=20.0, " dB");
    });
    grid(ui, "Khung hình", |ui| {
        ui.label("Kiểu");
        ui.horizontal(|ui| {
            ui.selectable_value(&mut c.fit, Fit::Fill, "Lấp đầy");
            ui.selectable_value(&mut c.fit, Fit::Fit, "Viền đen");
            ui.selectable_value(&mut c.fit, Fit::Blur, "Nền mờ");
        });
        ui.end_row();
        slider(ui, "Lệch ngang", &mut c.focus_x, 0.0..=1.0, "");
        slider(ui, "Lệch dọc", &mut c.focus_y, 0.0..=1.0, "");
        slider(ui, "Zoom đầu", &mut c.zoom, 0.5..=4.0, "x");
        slider(ui, "Zoom cuối", &mut c.zoom_end, 0.5..=4.0, "x");
    });
    grid(ui, "Chuyển cảnh", |ui| {
        if can_join {
            ui.label("Vào clip");
            ui.vertical(|ui| {
                let now = c.transition.map(|t| t.kind);
                let all = [(None, "Cắt thẳng"), (Some(TransitionKind::Dissolve), "Hoà tan"), (Some(TransitionKind::DipBlack), "Qua màu đen"), (Some(TransitionKind::Wipe), "Quét ngang"), (Some(TransitionKind::Slide), "Trượt")];
                let shown = all.iter().find(|a| a.0 == now).unwrap().1;
                egui::ComboBox::from_id_salt("transition").selected_text(shown).show_ui(ui, |ui| {
                    for (kind, name) in all {
                        if ui.selectable_label(kind == now, name).clicked() && kind != now {
                            let duration = c.transition.map_or(0.5, |t| t.duration);
                            c.transition = kind.map(|kind| Transition { kind, duration });
                        }
                    }
                });
            });
            ui.end_row();
            if let Some(t) = &mut c.transition {
                seconds(ui, "Dài", &mut t.duration, 0.1..=5.0);
            }
        }
        seconds(ui, "Sáng dần", &mut c.fade_in, 0.0..=10.0);
        seconds(ui, "Tối dần", &mut c.fade_out, 0.0..=10.0);
    });
    ask
}

fn color_panel(ui: &mut egui::Ui, c: &mut Clip) -> Option<Ask> {
    let mut ask = None;
    grid(ui, "Màu", |ui| {
        ui.label("Bộ lọc");
        let selected = looks::find(c.look).map_or("Không", |l| l.name);
        egui::ComboBox::from_id_salt("color_look").width(182.0).truncate().height(420.0).selected_text(selected).show_ui(ui, |ui| {
            ui.selectable_value(&mut c.look, ColorLook::None, "Không");
            let mut group = "";
            for l in looks::LOOKS {
                if l.group != group {
                    group = l.group;
                    ui.add_space(4.0);
                    ui.weak(group);
                }
                ui.selectable_value(&mut c.look, l.look, l.name).on_hover_text(format!("Hợp với: {}", l.suits));
            }
        });
        ui.end_row();
        if c.look != ColorLook::None {
            slider32(ui, "Cường độ", &mut c.look_strength, 0.0..=1.0);
        }
        ui.label("LUT");
        ui.horizontal(|ui| {
            let name = c.lut.as_ref().and_then(|l| l.file_stem()).map_or("Chọn file .cube".into(), |n| {
                let n = n.to_string_lossy();
                if n.chars().count() > 18 { n.chars().take(17).chain(['…']).collect() } else { n.into_owned() }
            });
            if ui.button(name).clicked()
                && let Some(f) = rfd::FileDialog::new().add_filter("LUT", &["cube"]).pick_file()
            {
                c.lut = Some(f);
            }
            if c.lut.is_some() && ui.button("Bỏ").clicked() {
                c.lut = None;
            }
        });
        ui.end_row();
        slider32(ui, "Sáng", &mut c.color.exposure, -3.0..=3.0);
        slider32(ui, "Tương phản", &mut c.color.contrast, 0.5..=2.0);
        slider32(ui, "Vùng sáng", &mut c.color.highlights, -1.0..=1.0);
        slider32(ui, "Vùng tối", &mut c.color.shadows, -1.0..=1.0);
        slider32(ui, "Đậm màu", &mut c.color.saturation, 0.0..=3.0);
        slider32(ui, "Ấm / lạnh", &mut c.color.temperature, -1.0..=1.0);
        slider32(ui, "Hồng / lục", &mut c.color.tint, -1.0..=1.0);
        ui.label("Cân trắng");
        ui.horizontal(|ui| {
            if ui.small_button("Tự động").on_hover_text("Tìm những chỗ màu xám, trắng trong clip rồi đặt Ấm / lạnh và Hồng / lục").clicked() {
                ask = Some(Ask::Auto);
            }
            if ui.small_button("Chọn điểm trắng").on_hover_text("Rồi bấm vào một chỗ đáng lẽ phải trắng hoặc xám trên hình").clicked() {
                ask = Some(Ask::Pick);
            }
        });
        ui.end_row();
        ui.label("");
        if ui.small_button("Đặt lại chỉnh tay").clicked() {
            ask = Some(Ask::Plain);
        }
        ui.end_row();
    });
    ask
}

fn overlay_panel(ui: &mut egui::Ui, o: &mut Overlay) {
    grid(ui, "Lớp trên", |ui| {
        seconds(ui, "Bắt đầu", &mut o.at, 0.0..=36000.0);
        ui.label("Vị trí");
        ui.vertical(|ui| {
            for row in [
                &[("Cả khung", [0.0, 0.0, 1.0, 1.0])][..],
                &[("Góc trái trên", [0.04, 0.04, 0.3, 0.3]), ("Góc phải trên", [0.66, 0.04, 0.3, 0.3])],
                &[("Góc trái dưới", [0.04, 0.66, 0.3, 0.3]), ("Góc phải dưới", [0.66, 0.66, 0.3, 0.3])],
            ] {
                ui.horizontal(|ui| {
                    for (name, rect) in row {
                        ui.selectable_value(&mut o.rect, *rect, *name);
                    }
                });
            }
            ui.weak("Hoặc kéo thẳng trên hình");
        });
        ui.end_row();
        // Grows and shrinks around its own middle, and stays inside the frame.
        let [x, y, w, h] = o.rect;
        let mut size = w.max(h);
        slider(ui, "Cỡ", &mut size, 0.05..=1.0, "");
        if size != w.max(h) {
            let k = size / w.max(h);
            let (nw, nh) = (w * k, h * k);
            let keep = |at: f64, old: f64, new: f64| (at + (old - new) / 2.0).clamp(0.0, (1.0 - new).max(0.0));
            o.rect = [keep(x, w, nw), keep(y, h, nh), nw, nh];
        }
    });
}

fn title_panel(ui: &mut egui::Ui, t: &mut Title) {
    ui.strong("Chữ");
    ui.add(egui::TextEdit::multiline(&mut t.text).desired_rows(3).desired_width(f32::INFINITY));
    if t.text.trim().is_empty() {
        t.text = " ".into();
    }
    grid(ui, "Kiểu chữ", |ui| {
        ui.label("Vị trí");
        egui::ComboBox::from_id_salt("place").selected_text(place_name(t.place)).show_ui(ui, |ui| {
            for p in [Place::Top, Place::Center, Place::Bottom, Place::TopLeft, Place::TopRight, Place::BottomLeft, Place::BottomRight] {
                ui.selectable_value(&mut t.place, p, place_name(p));
            }
        });
        ui.end_row();
        slider(ui, "Cỡ chữ", &mut t.size, 2.0..=40.0, "%");
        ui.label("Màu");
        let mut rgb = crate::text::parse_color(&t.color).unwrap_or([255; 3]);
        if ui.color_edit_button_srgb(&mut rgb).changed() {
            t.color = format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2]);
        }
        ui.end_row();
        ui.label("Đậm");
        ui.checkbox(&mut t.bold, "");
        ui.end_row();
        ui.label("Nền tối");
        ui.checkbox(&mut t.background, "");
        ui.end_row();
    });
    grid(ui, "Thời gian", |ui| {
        seconds(ui, "Bắt đầu", &mut t.at, 0.0..=36000.0);
        seconds(ui, "Dài", &mut t.duration, 0.1..=36000.0);
        seconds(ui, "Hiện dần", &mut t.fade, 0.0..=5.0);
    });
}

fn place_name(p: Place) -> &'static str {
    match p {
        Place::Top => "Trên",
        Place::Center => "Giữa",
        Place::Bottom => "Dưới",
        Place::TopLeft => "Trên trái",
        Place::TopRight => "Trên phải",
        Place::BottomLeft => "Dưới trái",
        Place::BottomRight => "Dưới phải",
    }
}

fn music_panel(ui: &mut egui::Ui, m: &mut Music) {
    grid(ui, "Nhạc", |ui| {
        slider(ui, "Âm lượng", &mut m.volume_db, -40.0..=12.0, " dB");
        slider(ui, "Hạ khi có tiếng", &mut m.duck_db, 0.0..=30.0, " dB");
        seconds(ui, "Bắt đầu", &mut m.at, 0.0..=36000.0);
        seconds(ui, "Từ giây trong nhạc", &mut m.start, 0.0..=36000.0);
        seconds(ui, "To dần", &mut m.fade_in, 0.0..=20.0);
        seconds(ui, "Nhỏ dần", &mut m.fade_out, 0.0..=20.0);
        ui.label("Lặp lại");
        ui.checkbox(&mut m.repeat, "");
        ui.end_row();
        ui.label("Đến hết video");
        let mut whole = m.duration.is_none();
        if ui.checkbox(&mut whole, "").clicked() {
            m.duration = if whole { None } else { Some(10.0) };
        }
        ui.end_row();
    });
}

fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../packaging/icon.png")).unwrap_or_default()
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    // The built-in font lacks some Vietnamese letters; the one used for titles has them.
    if let Some((data, index)) = Typesetter::shared().default_font() {
        let mut fonts = egui::FontDefinitions::default();
        let mut font = egui::FontData::from_owned(data);
        font.index = index;
        fonts.font_data.insert("system".into(), Arc::new(font));
        for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
            fonts.families.entry(family).or_default().insert(0, "system".into());
        }
        ctx.set_fonts(fonts);
    }
    ctx.global_style_mut(theme::apply);
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        theme::BASE.to_normalized_gamma_f32()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        // By the third frame, the first ones have been shown.
        if let Some((file, frames)) = &mut self.ready {
            *frames += 1;
            if *frames < 3 {
                ctx.request_repaint();
            } else {
                let _ = std::fs::write(file, "");
                self.ready = None;
            }
        }
        self.collect(&ctx);
        self.player.tick();
        self.watch();
        self.check_export();
        self.check_balance();
        self.watching.poll(&self.store.dir, false);
        self.keys(&ctx);

        if self.open {
            egui::Panel::top("bar").exact_size(50.0).show_separator_line(false).frame(theme::tile()).show(ui, |ui| self.top_bar(ui));
        }
        if let Some((text, good, at)) = &self.message {
            let (text, good, old) = (text.clone(), *good, at.elapsed() > Duration::from_secs(if *good { 6 } else { 20 }));
            let mut close = old;
            egui::Panel::bottom("message").show_separator_line(false).frame(theme::tile()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    let c = if good { Color32::from_rgb(130, 220, 150) } else { Color32::from_rgb(255, 130, 110) };
                    close |= theme::cross(ui);
                    ui.add(egui::Label::new(RichText::new(text).color(c)).truncate());
                });
            });
            if close {
                self.message = None;
            }
        }
        if self.open {
            egui::Panel::bottom("timeline").default_size(236.0).min_size(210.0).resizable(true).show_separator_line(false).frame(egui::Frame::NONE.outer_margin(3.0)).show(ui, |ui| self.timeline(ui));
            egui::Panel::left("library").default_size(300.0).min_size(220.0).show_separator_line(false).frame(theme::tile()).show(ui, |ui| self.side(ui));
            egui::Panel::right("inspector").default_size(352.0).min_size(330.0).show_separator_line(false).frame(theme::tile().inner_margin(egui::Margin { right: 18, ..egui::Margin::symmetric(10, 6) })).show(ui, |ui| self.inspector(ui));
            egui::CentralPanel::default().frame(theme::tile()).show(ui, |ui| self.monitor(ui));
        } else {
            egui::CentralPanel::default().frame(egui::Frame::NONE.fill(theme::BASE).inner_margin(egui::Margin::symmetric(30, 12))).show(ui, |ui| self.dashboard(ui));
        }
        self.dialogs(&ctx);
        self.save_touched(&ctx);
        // Often enough to notice edits made by the agent.
        ctx.request_repaint_after(Duration::from_millis(if self.exporting.is_some() { 200 } else { 500 }));
    }

    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.save_now();
        // Lets a running export remove its half-written files.
        if let Some(e) = &self.exporting {
            e.stop.store(true, Ordering::Relaxed);
            let asked = Instant::now();
            while e.result.lock().unwrap().is_none() && asked.elapsed() < Duration::from_secs(5) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        if let Some(f) = &self.ready_file {
            let _ = std::fs::write(f, CLOSED);
        }
    }
}

/// What the ready file holds once the person has closed the window.
pub const CLOSED: &str = "closed";

/// `ready` is a file to create once the window has drawn, which tells the parent that it works.
pub fn run(projects: PathBuf, videos: PathBuf, glow: bool, ready: Option<PathBuf>) -> Result<()> {
    let icon = icon();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_title("ActionCut").with_icon(icon).with_inner_size([1280.0, 680.0]).with_min_inner_size([960.0, 560.0]).with_maximized(true),
        renderer: if glow { eframe::Renderer::Glow } else { eframe::Renderer::Wgpu },
        ..Default::default()
    };
    let start = move |cc: &eframe::CreationContext| -> Result<Box<dyn eframe::App>, _> { Ok(Box::new(App::new(cc, projects, videos, ready))) };
    eframe::run_native("ActionCut", options, Box::new(start)).map_err(|e| anyhow::anyhow!("{e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A character that no font has shows as an empty box.
    #[test]
    fn every_icon_in_the_window_has_a_glyph() {
        let ctx = egui::Context::default();
        style(&ctx);
        let _ = ctx.run_ui(egui::RawInput::default(), |_| {});
        let sources = [include_str!("mod.rs"), include_str!("activity.rs"), include_str!("picture.rs"), include_str!("stock.rs"), include_str!("timeline.rs")];
        let mut missing: Vec<char> = sources.iter().flat_map(|s| s.chars()).filter(|c| *c as u32 >= 0x2000).collect();
        missing.sort();
        missing.dedup();
        assert!(missing.len() > 15);
        missing.retain(|c| !ctx.fonts_mut(|f| f.has_glyph(&egui::FontId::proportional(14.0), *c)));
        assert!(missing.is_empty(), "no glyph for {missing:?}");
    }
}
