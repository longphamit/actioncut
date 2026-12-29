//! A whole edit written as one JSON file, by an agent or a person, and loaded in one go. It has the
//! shape of `project.json`, but anything left out gets its usual value. The messages are Vietnamese
//! because the person sees them in the window. All problems are reported at once, and with any
//! problem nothing is loaded.

use crate::grade::Lut3;
use crate::media::{self, AUDIO_EXT, VIDEO_EXT, has_ext};
use crate::model::*;
use crate::text;
use anyhow::{Result, anyhow, bail};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};

/// What an agent needs to know to write such a file.
pub const GUIDE: &str = include_str!("plan.md");

const LISTS: [&str; 5] = ["clips", "overlays", "titles", "music", "subtitles"];

/// Turns a path as written in the plan into a file that may be read.
pub type Open<'a> = &'a dyn Fn(&str) -> Result<PathBuf>;

struct Reader<'a> {
    open: Open<'a>,
    errors: Vec<String>,
}

fn range(key: &str) -> Option<(f64, f64)> {
    Some(match key {
        "speed" => (0.05, 100.0),
        "volume_db" => (-60.0, 30.0),
        "focus_x" | "focus_y" | "denoise" | "look_strength" => (0.0, 1.0),
        "zoom" | "zoom_end" => (0.1, 4.0),
        "sharpen" => (0.0, 2.0),
        "exposure" => (-4.0, 4.0),
        "contrast" => (0.2, 3.0),
        "saturation" => (0.0, 3.0),
        "temperature" | "tint" | "highlights" | "shadows" => (-1.0, 1.0),
        "start" | "end" | "at" | "duration" | "fade_in" | "fade_out" | "fade" => (0.0, 1e6),
        "size" => (1.0, 50.0),
        "duck_db" => (0.0, 60.0),
        "width" | "height" => (16.0, 7680.0),
        "fps" => (1.0, 240.0),
        "fps_num" => (1.0, 240_000.0),
        "fps_den" => (1.0, 1001.0),
        "target_lufs" => (-36.0, -6.0),
        _ => return None,
    })
}

fn choices(key: &str) -> &'static [&'static str] {
    match key {
        "fit" => &["fill", "fit", "blur"],
        "look" => &["none", "cinematic", "warm", "cool", "vintage", "vibrant", "black_white"],
        "kind" => &["dissolve", "dip_black", "wipe", "slide"],
        "place" => &["top", "center", "bottom", "top_left", "top_right", "bottom_left", "bottom_right"],
        _ => &[],
    }
}

fn number(v: f64) -> String {
    format!("{}", (v * 100.0).round() / 100.0)
}

impl Reader<'_> {
    fn wrong(&mut self, at: &str, what: impl std::fmt::Display) {
        self.errors.push(format!("{at}: {what}"));
    }

    /// Puts what the plan gives over the usual values. `plain` also says which names exist and of what kind they are.
    fn fill(&mut self, at: &str, plain: &mut Value, given: &Value) {
        let Some(given) = given.as_object() else {
            return self.wrong(at, "phải nằm trong ngoặc { }");
        };
        for (key, v) in given {
            // Ids are given anew, and a saved project says which plan an item came from.
            if key == "id" || key == "plan" {
                continue;
            }
            let here = format!("{at} > {key}");
            let Some(old) = plain.get_mut(key) else {
                self.wrong(&here, "ActionCut không có mục này, xem lại tên");
                continue;
            };
            if v.is_null() {
                continue;
            }
            if key == "transition" {
                *old = json!({"kind": "dissolve", "duration": 0.5});
            }
            if old.is_object() {
                self.fill(&here, old, v);
                continue;
            }
            let need = match old {
                Value::Null if key == "duration" || key == "target_lufs" => (v.is_number(), "một số"),
                Value::Null | Value::String(_) => (v.is_string(), "chữ trong ngoặc kép"),
                Value::Number(_) => (v.is_number(), "một số"),
                Value::Bool(_) => (v.is_boolean(), "true hoặc false"),
                _ => (v.is_array(), "một danh sách [ ]"),
            };
            if !need.0 {
                self.wrong(&here, format!("phải là {}", need.1));
                continue;
            }
            if let (Some(n), Some((low, high))) = (v.as_f64(), range(key))
                && !(low..=high).contains(&n)
            {
                self.wrong(&here, format!("{} nằm ngoài khoảng {} đến {}", number(n), number(low), number(high)));
                continue;
            }
            if let (Some(s), list @ [_, ..]) = (v.as_str(), choices(key))
                && !list.contains(&s)
            {
                self.wrong(&here, format!("không có {s:?}, chọn một trong: {}", list.join(", ")));
                continue;
            }
            *old = v.clone();
        }
    }

    fn finish<T: DeserializeOwned>(&mut self, at: &str, v: Value) -> Option<T> {
        serde_json::from_value(v).map_err(|e| self.wrong(at, format!("có giá trị sai kiểu ({e})"))).ok()
    }

    fn path(&mut self, at: &str, v: &Value) -> Option<PathBuf> {
        let Some(name) = v.as_str().filter(|s| !s.trim().is_empty()) else {
            self.wrong(at, "thiếu đường dẫn file");
            return None;
        };
        (self.open)(name).map_err(|e| self.wrong(at, format!("{e:#}"))).ok()
    }

    /// Takes `file` out of an item and reads what kind of file it is.
    fn source(&mut self, at: &str, item: &Value) -> Option<(Value, media::MediaInfo)> {
        let mut item = item.clone();
        let Some(map) = item.as_object_mut() else {
            self.wrong(at, "phải nằm trong ngoặc { }");
            return None;
        };
        let here = format!("{at} > file");
        let path = self.path(&here, &map.remove("file").unwrap_or_default())?;
        if !has_ext(&path, VIDEO_EXT) && !has_ext(&path, AUDIO_EXT) {
            self.wrong(&here, format!("{} không phải file video hay nhạc", path.display()));
            return None;
        }
        match media::probe(&path) {
            Ok(info) => Some((item, info)),
            Err(_) => {
                self.wrong(&here, format!("không đọc được {}", path.display()));
                None
            }
        }
    }

    fn clip(&mut self, at: &str, given: &Value, id: u32) -> Option<(Clip, media::MediaInfo)> {
        let (mut given, info) = self.source(at, given)?;
        if !info.has_video {
            self.wrong(at, "file này chỉ có tiếng, hãy đưa vào music");
            return None;
        }
        // A zoom on its own holds still, as in the agent's tools.
        if let (Some(z), None) = (given.get("zoom").cloned(), given.get("zoom_end")) {
            given["zoom_end"] = z;
        }
        let mut plain = json!(Clip::new(id, PathBuf::new(), info.duration));
        self.fill(at, &mut plain, &given);
        let lut = plain["lut"].take();
        let mut c: Clip = self.finish(at, plain)?;
        c.file = info.path.clone();
        if lut.as_str().is_some_and(|l| !l.is_empty()) {
            let here = format!("{at} > lut");
            c.lut = self.path(&here, &lut);
            if c.lut.as_ref().is_some_and(|l| Lut3::load(l).is_err()) {
                self.wrong(&here, "không phải file .cube dùng được");
            }
        }
        if c.end <= c.start {
            self.wrong(at, format!("end ({}) phải lớn hơn start ({})", number(c.end), number(c.start)));
        } else if c.end > info.duration + 0.05 {
            self.wrong(at, format!("end là {} giây nhưng video chỉ dài {} giây", number(c.end), number(info.duration)));
        } else if c.transition.is_some_and(|t| t.duration > 10.0) {
            self.wrong(at, "chuyển cảnh dài tối đa 10 giây");
        } else if check_clip(&c, info.duration).is_err() {
            // Everything else was checked by `fill`.
            self.wrong(at, "curves cần tối đa 16 điểm [vào, ra] từ 0 đến 1, giá trị vào tăng dần");
        }
        Some((c, info))
    }

    fn music(&mut self, at: &str, given: &Value, id: u32) -> Option<Music> {
        let (given, info) = self.source(at, given)?;
        let plain = Music {
            id,
            file: PathBuf::new(),
            at: 0.0,
            start: 0.0,
            duration: None,
            volume_db: -12.0,
            fade_in: 0.5,
            fade_out: 2.0,
            repeat: true,
            duck_db: 0.0,
            plan: None,
        };
        let mut plain = json!(plain);
        self.fill(at, &mut plain, &given);
        let mut m: Music = self.finish(at, plain)?;
        m.file = info.path;
        if !info.has_audio {
            self.wrong(at, "file này không có tiếng");
        } else if m.start >= info.duration {
            self.wrong(at, format!("start là {} giây nhưng file chỉ dài {} giây", number(m.start), number(info.duration)));
        } else if m.duration.is_some_and(|d| d <= 0.0) {
            self.wrong(at, "duration phải lớn hơn 0");
        }
        Some(m)
    }

    fn title(&mut self, at: &str, given: &Value, id: u32) -> Option<Title> {
        let plain = Title {
            id,
            text: String::new(),
            at: 0.0,
            duration: 3.0,
            place: Place::Center,
            size: 7.0,
            color: "#ffffff".into(),
            bold: true,
            background: false,
            fade: 0.3,
            font: None,
            plan: None,
        };
        let mut plain = json!(plain);
        self.fill(at, &mut plain, given);
        let t: Title = self.finish(at, plain)?;
        if t.text.trim().is_empty() {
            self.wrong(at, "thiếu text");
        }
        if given.get("at").is_none() {
            self.wrong(at, "thiếu at (giây bắt đầu hiện chữ)");
        }
        if t.duration <= 0.0 {
            self.wrong(at, "duration phải lớn hơn 0");
        }
        if text::parse_color(&t.color).is_none() {
            self.wrong(at, format!("màu {:?} phải có dạng #rrggbb", t.color));
        }
        Some(t)
    }

    fn overlay(&mut self, at: &str, given: &Value, id: u32) -> Option<Overlay> {
        let (clip, _) = self.clip(&format!("{at} > clip"), given.get("clip").unwrap_or(&Value::Null), id)?;
        let mut rest = given.clone();
        rest.as_object_mut()?.remove("clip");
        let mut plain = json!({"at": 0.0, "rect": [0.0, 0.0, 1.0, 1.0]});
        self.fill(at, &mut plain, &rest);
        let rect: Option<[f64; 4]> = serde_json::from_value(plain["rect"].take()).ok();
        let inside = |[x, y, w, h]: [f64; 4]| x >= 0.0 && y >= 0.0 && w > 0.0 && h > 0.0 && x + w <= 1.0001 && y + h <= 1.0001;
        let Some(rect) = rect.filter(|r| inside(*r)) else {
            self.wrong(at, "rect phải là [x, y, rộng, cao] từ 0 đến 1 và nằm trong khung hình");
            return None;
        };
        Some(Overlay { at: plain["at"].as_f64()?, rect, clip })
    }
}

/// A name that can be a folder.
fn folder_name(name: &str) -> String {
    let mut s: String = name.chars().map(|c| if c.is_control() || "/\\:*?\"<>|".contains(c) { '-' } else { c }).collect();
    while s.len() > 90 {
        s.pop();
    }
    let s = s.trim().trim_start_matches('.').trim_end_matches(['.', ' ']);
    if s.is_empty() { "Kế hoạch".into() } else { s.into() }
}

/// Finds a file named in a plan the person opens: as written, beside the plan, or by its name in the
/// library, because an agent that was sent a video does not know where it is kept.
pub fn find(folder: &Path, library: &[PathBuf], name: &str) -> Result<PathBuf> {
    if let Ok(p) = dunce::canonicalize(folder.join(name)) {
        return Ok(p);
    }
    let last = name.rsplit(['/', '\\']).next().unwrap_or(name).to_lowercase();
    let same: Vec<&PathBuf> = library.iter().filter(|p| p.file_name().is_some_and(|n| n.to_string_lossy().to_lowercase() == last)).collect();
    match same[..] {
        [one] => Ok(dunce::canonicalize(one)?),
        [] => bail!("không tìm thấy {name}. Hãy thêm thư mục chứa file này vào thư viện, hoặc sửa đường dẫn"),
        _ => bail!("có {} file tên {last} trong thư viện, cần ghi đường dẫn đầy đủ", same.len()),
    }
}

/// Reads and checks a whole plan. `name` is used when the plan has none.
pub fn read(text: &str, name: &str, open: Open) -> Result<Project> {
    let v: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| {
        anyhow!("File không phải JSON đúng, lỗi ở dòng {}, cột {}. Thường là thiếu hoặc thừa dấu phẩy, ngoặc hay dấu ngoặc kép.", e.line(), e.column())
    })?;
    let Value::Object(mut top) = v else { bail!("File JSON phải bắt đầu bằng dấu {{ và có mục clips.") };
    let mut r = Reader { open, errors: vec![] };
    let mut lists: Map<String, Value> = Map::new();
    for key in LISTS {
        match top.remove(key) {
            Some(Value::Array(a)) => {
                lists.insert(key.into(), Value::Array(a));
            }
            None | Some(Value::Null) => {}
            Some(_) => r.wrong(key, "phải là một danh sách [ ]"),
        }
    }
    let items = |key: &str| lists.get(key).and_then(|v| v.as_array()).cloned().unwrap_or_default();

    let start = Project::new(name, 1920, 1080, (30, 1));
    let mut head = json!(start);
    for key in LISTS {
        head.as_object_mut().unwrap().remove(key);
    }
    head["fps"] = json!(30.0);
    let quiet = top.get("target_lufs").is_some_and(|v| v.is_null());
    let has = |key: &str| top.get(key).is_some_and(|v| !v.is_null());
    let (sized, half_sized) = (has("width") && has("height"), has("width") != has("height"));
    let (rated, counted) = (has("fps"), has("fps_num") && has("fps_den"));
    r.fill("project", &mut head, &Value::Object(top));
    if half_sized {
        r.wrong("project", "cần ghi cả width và height, hoặc bỏ cả hai");
    }
    let fps = head["fps"].as_f64().unwrap_or(30.0);
    for key in LISTS {
        head[key] = json!([]);
    }
    let mut p: Project = r.finish("project", head).unwrap_or(start);
    p.name = folder_name(&p.name);
    (p.format, p.revision, p.next_id, p.auto_size) = (1, 0, 1, false);
    p.plans.clear();
    if quiet {
        p.target_lufs = None;
    }

    let mut first: Option<media::MediaInfo> = None;
    for (i, v) in items("clips").iter().enumerate() {
        let id = p.take_id();
        if let Some((c, info)) = r.clip(&format!("clip {}", i + 1), v, id) {
            p.clips.push(c);
            first.get_or_insert(info);
        }
    }
    if items("clips").is_empty() {
        r.wrong("clips", "cần ít nhất một clip");
    }
    if let Some(info) = first.filter(|i| i.width >= 2 && i.height >= 2) {
        if !sized {
            (p.width, p.height) = (info.width, info.height);
        }
        // Above 60 is footage for slow motion, not a rate for the finished video.
        if !rated && !counted && info.fps <= 60.5 {
            (p.fps_num, p.fps_den) = frame_rate(info.fps).or_else(|_| frame_rate(info.fps.round())).unwrap_or((30, 1));
        }
    }
    (p.width, p.height) = (p.width & !1, p.height & !1);
    if rated {
        match frame_rate(fps) {
            Ok(rate) => (p.fps_num, p.fps_den) = rate,
            Err(_) => r.wrong("project > fps", "dùng 24, 25, 30, 50, 60, 23.976, 29.97 hoặc 59.94"),
        }
    }
    for (i, v) in items("overlays").iter().enumerate() {
        let id = p.take_id();
        p.overlays.extend(r.overlay(&format!("lớp trên {}", i + 1), v, id));
    }
    for (i, v) in items("titles").iter().enumerate() {
        let id = p.take_id();
        p.titles.extend(r.title(&format!("chữ {}", i + 1), v, id));
    }
    for (i, v) in items("music").iter().enumerate() {
        let id = p.take_id();
        p.music.extend(r.music(&format!("nhạc {}", i + 1), v, id));
    }
    for (i, v) in items("subtitles").iter().enumerate() {
        let at = format!("phụ đề {}", i + 1);
        let mut plain = json!({"start": 0.0, "end": 0.0, "text": ""});
        r.fill(&at, &mut plain, v);
        if let Some(c) = r.finish::<Cue>(&at, plain) {
            if c.end <= c.start || c.text.trim().is_empty() {
                r.wrong(&at, "cần có text, và end phải lớn hơn start");
            }
            p.subtitles.push(c);
        }
    }
    // Only when the main track is right is its length worth comparing with.
    if r.errors.is_empty() {
        let total = p.seconds(p.total_frames());
        let late = |at: f64| at >= total;
        let mut found = Vec::new();
        found.extend(p.overlays.iter().enumerate().filter(|(_, o)| late(o.at)).map(|(i, o)| (format!("lớp trên {}", i + 1), o.at)));
        found.extend(p.titles.iter().enumerate().filter(|(_, t)| late(t.at)).map(|(i, t)| (format!("chữ {}", i + 1), t.at)));
        found.extend(p.music.iter().enumerate().filter(|(_, m)| late(m.at)).map(|(i, m)| (format!("nhạc {}", i + 1), m.at)));
        found.extend(p.subtitles.iter().enumerate().filter(|(_, c)| late(c.start)).map(|(i, c)| (format!("phụ đề {}", i + 1), c.start)));
        for (at, t) in found {
            r.wrong(&at, format!("bắt đầu ở giây {} nhưng video đã ghép chỉ dài {} giây", number(t), number(total)));
        }
    }
    if !r.errors.is_empty() {
        const SHOWN: usize = 20;
        let more = r.errors.len().saturating_sub(SHOWN);
        let mut text = format!("File kế hoạch có {} lỗi nên chưa nạp gì:\n- {}", r.errors.len(), r.errors[..r.errors.len() - more].join("\n- "));
        if more > 0 {
            text += &format!("\n- và {more} lỗi khác");
        }
        bail!(text);
    }
    Ok(p)
}

/// Saves a plan as a new project. Never replaces one: a taken name gets a number.
pub fn create(store: &Store, mut p: Project) -> Result<Project> {
    std::fs::create_dir_all(&store.dir)?;
    let base = p.name.clone();
    let taken = |name: &str| store.folder(name).is_ok_and(|d| d.join("project.json").exists() || d.join("project.deleted.json").exists());
    let mut n = 2;
    while taken(&p.name) {
        p.name = format!("{base} {n}");
        n += 1;
    }
    store.create(&p)?;
    Ok(p)
}

/// A new project with one or more plans to choose from. The first gives its name and is used.
pub fn create_from(store: &Store, plans: Vec<(String, Project)>) -> Result<Project> {
    let first = &plans.first().ok_or_else(|| anyhow!("Chưa chọn file nào"))?.1;
    let mut p = Project::new(&first.name, first.width, first.height, (first.fps_num, first.fps_den));
    p.target_lufs = first.target_lufs;
    for (name, plan) in plans {
        add(&mut p, &name, plan);
    }
    create(store, p)
}

/// Adds a plan to the choices of a project. It is used at once only if no other is.
pub fn add(p: &mut Project, name: &str, from: Project) -> u32 {
    let id = p.take_id();
    let own = Some(id);
    let mut new = Plan {
        id,
        name: name.into(),
        used: false,
        index: p.clips.len(),
        size: [from.width, from.height],
        fps: [from.fps_num, from.fps_den],
        target_lufs: from.target_lufs,
        clips: from.clips,
        overlays: from.overlays,
        titles: from.titles,
        music: from.music,
        subtitles: from.subtitles,
    };
    for c in new.clips.iter_mut().chain(new.overlays.iter_mut().map(|o| &mut o.clip)) {
        (c.id, c.plan) = (p.take_id(), own);
    }
    for t in &mut new.titles {
        (t.id, t.plan) = (p.take_id(), own);
    }
    for m in &mut new.music {
        (m.id, m.plan) = (p.take_id(), own);
    }
    for c in &mut new.subtitles {
        c.plan = own;
    }
    p.plans.push(new);
    if !p.plans.iter().any(|x| x.used) {
        let _ = set_used(p, id, true);
    }
    id
}

/// Changes only the main track. What lies over a clip moves along with it, except music added by hand.
fn with_clips(p: &mut Project, change: impl FnOnce(&mut Vec<Clip>)) {
    let places = |p: &Project| -> Vec<(u32, i64, i64)> { p.layout().iter().map(|l| (p.clips[l.index].id, l.start, l.start + l.len)).collect() };
    let old = places(p);
    change(&mut p.clips);
    let new = places(p);
    let fps = p.fps();
    let moved = |at: f64| {
        let frame = (at * fps).round() as i64;
        let under = old.iter().rev().find(|o| frame >= o.1 && frame < o.2);
        under.and_then(|o| new.iter().find(|n| n.0 == o.0).map(|n| (n.1 - o.1) as f64 / fps)).unwrap_or(0.0)
    };
    for at in p.overlays.iter_mut().map(|o| &mut o.at).chain(p.titles.iter_mut().map(|t| &mut t.at)) {
        *at = (*at + moved(*at)).max(0.0);
    }
    for m in p.music.iter_mut().filter(|m| m.plan.is_some()) {
        m.at = (m.at + moved(m.at)).max(0.0);
    }
    for c in &mut p.subtitles {
        let by = moved(c.start).max(-c.start);
        (c.start, c.end) = (c.start + by, c.end + by);
    }
}

fn take<T>(list: &mut Vec<T>, own: impl Fn(&T) -> bool) -> Vec<T> {
    let (taken, left) = std::mem::take(list).into_iter().partition(|x| own(x));
    *list = left;
    taken
}

/// Where a plan begins in the edit: the number of its first clip, and its time.
fn beginning(p: &Project, id: u32) -> Option<(usize, f64)> {
    p.layout().iter().find(|l| p.clips[l.index].plan == Some(id)).map(|l| (l.index, p.seconds(l.start)))
}

/// Puts a plan's items into the edit in place of the plan used before, or takes them out and keeps them for later.
pub fn set_used(p: &mut Project, id: u32, used: bool) -> Result<()> {
    let n = p.plans.iter().position(|x| x.id == id).ok_or_else(|| anyhow!("không có file JSON {id} trong dự án"))?;
    if p.plans[n].used == used {
        return Ok(());
    }
    let own = Some(id);
    let mut plan = p.plans[n].clone();
    plan.used = used;
    if used {
        let mut at = plan.index;
        if let Some(other) = p.plans.iter().position(|x| x.used) {
            set_used(p, p.plans[other].id, false)?;
            at = p.plans[other].index;
        }
        let at = at.min(p.clips.len());
        ([p.width, p.height], [p.fps_num, p.fps_den], p.target_lufs, p.auto_size) = (plan.size, plan.fps, plan.target_lufs, false);
        let clips = std::mem::take(&mut plan.clips);
        with_clips(p, |list| drop(list.splice(at..at, clips)));
        let start = beginning(p, id).map_or(0.0, |b| b.1);
        let on = |at: f64| (at + start).max(0.0);
        p.overlays.extend(plan.overlays.drain(..).map(|o| Overlay { at: on(o.at), ..o }));
        p.titles.extend(plan.titles.drain(..).map(|t| Title { at: on(t.at), ..t }));
        p.music.extend(plan.music.drain(..).map(|m| Music { at: on(m.at), ..m }));
        p.subtitles.extend(plan.subtitles.drain(..).map(|c| Cue { start: on(c.start), end: on(c.end), ..c }));
        p.subtitles.sort_by(|a, b| a.start.total_cmp(&b.start));
    } else {
        let (index, start) = beginning(p, id).unwrap_or((p.clips.len(), 0.0));
        plan.index = index;
        (plan.size, plan.fps, plan.target_lufs) = ([p.width, p.height], [p.fps_num, p.fps_den], p.target_lufs);
        plan.overlays = take(&mut p.overlays, |o| o.clip.plan == own);
        plan.titles = take(&mut p.titles, |t| t.plan == own);
        plan.music = take(&mut p.music, |m| m.plan == own);
        plan.subtitles = take(&mut p.subtitles, |c| c.plan == own);
        plan.overlays.iter_mut().for_each(|o| o.at -= start);
        plan.titles.iter_mut().for_each(|t| t.at -= start);
        plan.music.iter_mut().for_each(|m| m.at -= start);
        for c in &mut plan.subtitles {
            (c.start, c.end) = (c.start - start, c.end - start);
        }
        with_clips(p, |list| plan.clips = take(list, |c| c.plan == own));
    }
    p.plans[n] = plan;
    Ok(())
}

/// Takes a plan and everything it brought out of the project. The JSON file itself stays.
pub fn forget(p: &mut Project, id: u32) -> Result<()> {
    set_used(p, id, false)?;
    p.plans.retain(|x| x.id != id);
    Ok(())
}
