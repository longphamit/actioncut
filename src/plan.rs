//! A whole edit written as one JSON file, by an agent or a person, and loaded in one go. It has the
//! shape of `project.json`, but anything left out gets its usual value. The messages are Vietnamese
//! because the person sees them in the window. All problems are reported at once, and with any
//! problem nothing is loaded.

use crate::grade::Lut3;
use crate::media::{self, IMAGE_EXT, has_ext, is_media};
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
        "look" => crate::looks::ids(),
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
        crate::stock::find(name).unwrap_or_else(|| (self.open)(name)).map_err(|e| self.wrong(at, format!("{e:#}"))).ok()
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
        if !is_media(&path) {
            self.wrong(&here, format!("{} không phải file video, ảnh hay nhạc", path.display()));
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
        let mut plain = json!(Clip::new(id, PathBuf::new(), info.clip_end()));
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
            let what = if info.still { "ảnh chỉ hiện được tối đa" } else { "video chỉ dài" };
            self.wrong(at, format!("end là {} giây nhưng {what} {} giây", number(c.end), number(info.duration)));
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
    if s.is_empty() { "Bản dựng".into() } else { s.into() }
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
        anyhow!("Bản chỉnh sửa viết sai định dạng JSON, lỗi ở dòng {}, cột {}. Thường là thiếu hoặc thừa dấu phẩy, ngoặc hay dấu ngoặc kép.", e.line(), e.column())
    })?;
    let Value::Object(mut top) = v else { bail!("Bản chỉnh sửa phải bắt đầu bằng dấu {{ và có mục clips.") };
    // A saved project is a plan too: the version it shows.
    top.remove("plans");
    top.remove("base");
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
            // A photo sets the frame only when there is no video.
            if first.as_ref().is_none_or(|f| f.still && !info.still) {
                first = Some(info);
            }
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
        let mut text = format!("Bản chỉnh sửa có {} lỗi nên chưa nạp gì:\n- {}", r.errors.len(), r.errors[..r.errors.len() - more].join("\n- "));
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

/// A plan with ids of its own in the project.
fn make(p: &mut Project, name: &str, from: Project) -> Plan {
    let mut new = Plan {
        id: p.take_id(),
        name: name.into(),
        used: false,
        size: [from.width, from.height],
        fps: [from.fps_num, from.fps_den],
        target_lufs: from.target_lufs,
        clips: from.clips,
        overlays: from.overlays,
        titles: from.titles,
        music: from.music,
        subtitles: from.subtitles,
        origin: None,
    };
    new.clips.iter_mut().chain(new.overlays.iter_mut().map(|o| &mut o.clip)).for_each(|c| c.id = p.take_id());
    new.titles.iter_mut().for_each(|t| t.id = p.take_id());
    new.music.iter_mut().for_each(|m| m.id = p.take_id());
    new
}

/// Puts a rewritten plan in the place of an old one, on the timeline too if that one is in use.
pub fn replace(p: &mut Project, id: u32, from: Project) -> Result<()> {
    upgrade(p);
    let n = p.plans.iter().position(|x| x.id == id).ok_or_else(|| anyhow!("bản chỉnh sửa này không còn trong dự án"))?;
    let name = p.plans[n].name.clone();
    let mut new = make(p, &name, from);
    new.origin = p.plans[n].origin.take();
    if p.plans[n].used {
        bring(p, &mut new);
    } else {
        new.id = id;
        p.plans[n] = new;
        return Ok(());
    }
    p.plans[n].origin = new.origin;
    Ok(())
}

/// Adds a plan to the choices of a project. It is used at once only if no other is.
pub fn add(p: &mut Project, name: &str, from: Project) -> u32 {
    upgrade(p);
    let mut new = make(p, name, from);
    new.origin = Some(Box::new(new.clone()));
    if p.base.is_none() {
        let empty = p.clips.is_empty() && p.overlays.is_empty() && p.titles.is_empty() && p.music.is_empty();
        if empty || same_cut(&p.clips, &new.clips) {
            let mut plain = original(p, &new);
            bring(p, &mut plain);
        }
        p.base = Some(Box::new(nothing(p)));
    }
    let id = new.id;
    p.plans.push(new);
    if !p.plans.iter().any(|x| x.used) {
        let _ = set_used(p, id, true);
    }
    id
}

/// An empty place to keep a version of the edit in.
fn nothing(p: &Project) -> Plan {
    Plan {
        id: 0,
        name: String::new(),
        used: false,
        size: [p.width, p.height],
        fps: [p.fps_num, p.fps_den],
        target_lufs: p.target_lufs,
        clips: vec![],
        overlays: vec![],
        titles: vec![],
        music: vec![],
        subtitles: vec![],
        origin: None,
    }
}

/// The videos a plan uses, whole and as the camera made them.
fn original(p: &mut Project, plan: &Plan) -> Plan {
    let mut out = Plan { size: plan.size, fps: plan.fps, target_lufs: plan.target_lufs, ..nothing(p) };
    let photo = |c: &Clip| has_ext(&c.file, IMAGE_EXT);
    let only_photos = plan.clips.iter().all(photo);
    for c in &plan.clips {
        // Photos were added by the edit; the original is the footage.
        if out.clips.iter().any(|x| x.file == c.file) || (photo(c) && !only_photos) {
            continue;
        }
        if let Ok(info) = media::probe(&c.file) {
            if out.clips.is_empty() && info.width >= 2 && info.height >= 2 {
                out.size = [info.width & !1, info.height & !1];
            }
            out.clips.push(Clip::new(p.take_id(), c.file.clone(), info.clip_end()));
        }
    }
    out
}

/// Whether two main tracks are cut alike: one is then an earlier import of the other's file.
fn same_cut(a: &[Clip], b: &[Clip]) -> bool {
    let near = |x: f64, y: f64| (x - y).abs() < 0.01;
    !a.is_empty() && a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.file.file_name() == b.file.file_name() && near(a.start, b.start) && near(a.end, b.end))
}

/// Moves the whole edit out of the project.
fn put_away(p: &mut Project, to: &mut Plan) {
    use std::mem::take;
    *to = Plan {
        id: to.id,
        name: take(&mut to.name),
        used: false,
        clips: take(&mut p.clips),
        overlays: take(&mut p.overlays),
        titles: take(&mut p.titles),
        music: take(&mut p.music),
        subtitles: take(&mut p.subtitles),
        origin: to.origin.take(),
        ..nothing(p)
    };
}

/// Makes a kept version the edit. What was there must have been put away.
fn bring(p: &mut Project, from: &mut Plan) {
    use std::mem::take;
    from.used = true;
    (p.clips, p.overlays, p.titles) = (take(&mut from.clips), take(&mut from.overlays), take(&mut from.titles));
    (p.music, p.subtitles) = (take(&mut from.music), take(&mut from.subtitles));
    ([p.width, p.height], [p.fps_num, p.fps_den], p.target_lufs, p.auto_size) = (from.size, from.fps, from.target_lufs, false);
}

/// Shows a plan instead of what is shown now, or goes back to the original. Each version keeps its own changes.
pub fn set_used(p: &mut Project, id: u32, used: bool) -> Result<()> {
    upgrade(p);
    let n = p.plans.iter().position(|x| x.id == id).ok_or_else(|| anyhow!("không có bản chỉnh sửa {id} trong dự án"))?;
    if p.plans[n].used == used {
        return Ok(());
    }
    let mut plans = std::mem::take(&mut p.plans);
    let mut base = p.base.take().unwrap_or_else(|| Box::new(nothing(p)));
    let now = plans.iter_mut().find(|x| x.used).unwrap_or(&mut *base);
    put_away(p, now);
    bring(p, if used { &mut plans[n] } else { &mut *base });
    (p.plans, p.base) = (plans, Some(base));
    Ok(())
}

/// Takes a plan out of the project. The JSON file itself stays.
pub fn forget(p: &mut Project, id: u32) -> Result<()> {
    set_used(p, id, false)?;
    p.plans.retain(|x| x.id != id);
    if p.plans.is_empty() {
        p.base = None;
    }
    Ok(())
}

/// Version 0.3.4 put a plan behind what was already on the timeline and marked its items.
pub fn is_old(p: &Project) -> bool {
    p.base.is_none() && !p.plans.is_empty()
}

fn take_own<T>(list: &mut Vec<T>, own: impl Fn(&T) -> bool) -> Vec<T> {
    let (taken, left) = std::mem::take(list).into_iter().partition(|x| own(x));
    *list = left;
    taken
}

/// Gives a project from 0.3.4 a version of its own for what was not in the plan.
pub fn upgrade(p: &mut Project) {
    if !is_old(p) {
        return;
    }
    let mut base = nothing(p);
    let mut plans = std::mem::take(&mut p.plans);
    let shown = plans.iter().position(|x| x.used);
    if let Some(n) = shown {
        let own = Some(plans[n].id);
        let start = p.layout().iter().find(|l| p.clips[l.index].plan == own).map_or(0.0, |l| p.seconds(l.start));
        base.clips = take_own(&mut p.clips, |c| c.plan != own);
        base.overlays = take_own(&mut p.overlays, |o| o.clip.plan != own);
        base.titles = take_own(&mut p.titles, |t| t.plan != own);
        base.music = take_own(&mut p.music, |m| m.plan != own);
        base.subtitles = take_own(&mut p.subtitles, |c| c.plan != own);
        p.overlays.iter_mut().for_each(|o| o.at = (o.at - start).max(0.0));
        p.titles.iter_mut().for_each(|t| t.at = (t.at - start).max(0.0));
        p.music.iter_mut().for_each(|m| m.at = (m.at - start).max(0.0));
        p.subtitles.iter_mut().for_each(|c| (c.start, c.end) = (c.start - start, c.end - start));
        if base.clips.is_empty() || same_cut(&base.clips, &p.clips) {
            let made = Plan { clips: p.clips.clone(), ..nothing(p) };
            base = original(p, &made);
        }
    } else if p.clips.is_empty() || same_cut(&p.clips, &plans[0].clips) {
        let mut plain = original(p, &plans[0]);
        bring(p, &mut plain);
    }
    for x in &mut plans {
        unmark(&mut x.clips, &mut x.overlays, &mut x.titles, &mut x.music, &mut x.subtitles);
    }
    unmark(&mut p.clips, &mut p.overlays, &mut p.titles, &mut p.music, &mut p.subtitles);
    (p.plans, p.base) = (plans, Some(Box::new(base)));
}

fn unmark(clips: &mut [Clip], overlays: &mut [Overlay], titles: &mut [Title], music: &mut [Music], subtitles: &mut [Cue]) {
    clips.iter_mut().chain(overlays.iter_mut().map(|o| &mut o.clip)).for_each(|c| c.plan = None);
    titles.iter_mut().for_each(|t| t.plan = None);
    music.iter_mut().for_each(|m| m.plan = None);
    subtitles.iter_mut().for_each(|c| c.plan = None);
}

/// A plan as it was imported. For one from before 0.3.8 it is looked up in the versions kept for undo.
pub fn origin(store: &Store, p: &Project, id: u32) -> Option<Plan> {
    if let Some(o) = &p.plans.iter().find(|x| x.id == id)?.origin {
        return Some((**o).clone());
    }
    store.first(&p.name, |old| {
        let v = version(old, id).filter(|_| !is_old(old))?;
        Some(Plan { clips: v.clips.clone(), overlays: v.overlays.clone(), titles: v.titles.clone(), music: v.music.clone(), subtitles: v.subtitles.clone(), ..nothing(&v) })
    })
}

/// Undoes the changes made by hand to the plan in use: all of them, or those to some items. An item keeps its
/// place on the timeline, and a clip where it is cut.
pub fn reset(p: &mut Project, origin: &Plan, only: Option<&[u32]>) -> Result<()> {
    if !p.plans.iter().any(|x| x.used) {
        bail!("chưa có bản chỉnh sửa nào đang được dùng");
    }
    let Some(ids) = only else {
        bring(p, &mut origin.clone());
        return Ok(());
    };
    let mut found = false;
    for c in p.clips.iter_mut().filter(|c| ids.contains(&c.id)) {
        let shared = |x: &Clip| x.end.min(c.end) - x.start.max(c.start);
        let same = origin.clips.iter().find(|x| x.id == c.id && x.file == c.file);
        // A piece that was split off has a new id: it takes after the clip it was cut from.
        let near = || origin.clips.iter().filter(|x| x.file == c.file && shared(x) > 0.0).max_by(|a, b| shared(a).total_cmp(&shared(b)));
        let Some(from) = same.or_else(near) else { continue };
        let mut new = Clip { id: c.id, start: c.start, end: c.end, ..from.clone() };
        if same.is_none() {
            (new.transition, new.fade_in, new.fade_out) = (c.transition, c.fade_in, c.fade_out);
        }
        *c = new;
        found = true;
    }
    macro_rules! same { ($list:ident, $x:ident => $id:expr) => {
        for a in p.$list.iter_mut() {
            let id = { let $x = &*a; $id };
            if let Some(from) = origin.$list.iter().find(|$x| ids.contains(&id) && $id == id) {
                *a = from.clone();
                found = true;
            }
        }
    } }
    same!(overlays, o => o.clip.id);
    same!(titles, t => t.id);
    same!(music, m => m.id);
    if !found {
        bail!("mục này không có trong bản đã nhập, bạn thử đặt lại toàn bộ");
    }
    Ok(())
}

/// The edit as a plan has it, whether it is on the timeline or waiting.
pub fn version(p: &Project, id: u32) -> Option<Project> {
    let x = p.plans.iter().find(|x| x.id == id)?;
    let mut out = Project { plans: vec![], base: None, ..p.clone() };
    if !x.used {
        ([out.width, out.height], [out.fps_num, out.fps_den], out.target_lufs) = (x.size, x.fps, x.target_lufs);
        (out.clips, out.overlays, out.titles) = (x.clips.clone(), x.overlays.clone(), x.titles.clone());
        (out.music, out.subtitles) = (x.music.clone(), x.subtitles.clone());
    }
    Some(out)
}

/// Drops what a plan does not need and rounds away the tails of 32-bit numbers.
fn tidy(v: Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(o.into_iter().filter(|(k, v)| !v.is_null() && k != "id" && k != "plan").map(|(k, v)| (k, tidy(v))).collect()),
        Value::Array(a) => Value::Array(a.into_iter().map(tidy).collect()),
        Value::Number(n) if n.is_f64() => {
            let n = (n.as_f64().unwrap_or(0.0) * 1e4).round() / 1e4;
            if n.fract() == 0.0 && n.abs() < 1e15 { json!(n as i64) } else { json!(n) }
        }
        v => v,
    }
}

/// Leaves out what is as usual.
fn strip(v: &mut Value, usual: &Value) {
    let (Some(o), Some(usual)) = (v.as_object_mut(), usual.as_object()) else { return };
    for (k, u) in usual {
        if let Some(x) = o.get_mut(k) {
            strip(x, u);
            if x == u || (u.is_object() && x.as_object().is_some_and(|x| x.is_empty())) {
                o.shift_remove(k);
            }
        }
    }
}

/// Short things on one line, the rest indented.
fn write(v: &Value, pad: usize, out: &mut String) {
    let flat = v.to_string();
    let simple = match v {
        Value::Array(a) => !a.iter().any(|x| x.is_object()),
        Value::Object(o) => !o.values().any(|x| x.is_object() || x.is_array()),
        _ => true,
    };
    if simple && flat.len() < 100 {
        *out += &flat;
        return;
    }
    let (open, close, items): (_, _, Vec<(Option<&String>, &Value)>) = match v {
        Value::Array(a) => ("[", "]", a.iter().map(|x| (None, x)).collect()),
        Value::Object(o) => ("{", "}", o.iter().map(|(k, x)| (Some(k), x)).collect()),
        _ => return *out += &flat,
    };
    *out += open;
    for (i, (k, x)) in items.iter().enumerate() {
        *out += if i > 0 { ",\n" } else { "\n" };
        *out += &" ".repeat(pad + 2);
        if let Some(k) = k {
            *out += &format!("{}: ", json!(k));
        }
        write(x, pad + 2, out);
    }
    *out += &format!("\n{}{close}", " ".repeat(pad));
}

/// The edit written as a plan, which `read` takes back.
pub fn to_text(p: &Project) -> String {
    let slashes = |v: &mut Value, key: &str| {
        if let Some(s) = v.get(key).and_then(|s| s.as_str()).map(|s| if cfg!(windows) { s.replace('\\', "/") } else { s.into() }) {
            v[key] = json!(s);
        }
    };
    let mut usual = tidy(json!(Clip::new(0, PathBuf::new(), 0.0)));
    for key in ["file", "start", "end"] {
        usual.as_object_mut().unwrap().shift_remove(key);
    }
    let clip = |c: &Clip| {
        let mut v = tidy(json!(c));
        let zoom = v["zoom_end"].clone();
        strip(&mut v, &usual);
        // A zoom on its own is read as one that holds still.
        if v.get("zoom").is_some() {
            v["zoom_end"] = zoom;
        }
        slashes(&mut v, "file");
        slashes(&mut v, "lut");
        v
    };
    let mut top = Map::new();
    top.insert("width".into(), json!(p.width));
    top.insert("height".into(), json!(p.height));
    let fps = (p.fps() * 1000.0).round() / 1000.0;
    if frame_rate(fps).is_ok_and(|r| r == (p.fps_num, p.fps_den)) {
        top.insert("fps".into(), tidy(json!(fps)));
    } else {
        top.insert("fps_num".into(), json!(p.fps_num));
        top.insert("fps_den".into(), json!(p.fps_den));
    }
    top.insert("target_lufs".into(), tidy(json!(p.target_lufs)));
    top.insert("clips".into(), p.clips.iter().map(clip).collect());
    let music = p.music.iter().map(|m| {
        let mut v = tidy(json!(m));
        slashes(&mut v, "file");
        v
    });
    for (key, list) in [
        ("overlays", p.overlays.iter().map(|o| json!({"at": tidy(json!(o.at)), "rect": tidy(json!(o.rect)), "clip": clip(&o.clip)})).collect::<Vec<_>>()),
        ("titles", p.titles.iter().map(|t| tidy(json!(t))).collect()),
        ("music", music.collect()),
        ("subtitles", p.subtitles.iter().map(|c| tidy(json!(c))).collect()),
    ] {
        if !list.is_empty() {
            top.insert(key.into(), Value::Array(list));
        }
    }
    let mut out = String::new();
    write(&Value::Object(top), 0, &mut out);
    out + "\n"
}

fn clock(t: f64) -> String {
    let tenths = (t * 10.0).round() as i64;
    format!("{}:{:02}.{}", tenths / 600, tenths / 10 % 60, tenths % 10)
}

fn signed(v: f64) -> String {
    let v = (v * 100.0).round() / 100.0;
    if v > 0.0 { format!("+{v}") } else { format!("{v}") }
}

/// Which parts of a source file are left out of the edit.
fn left_out(clips: &[&Clip], length: f64) -> Vec<(f64, f64)> {
    const SMALL: f64 = 0.15;
    let mut kept: Vec<(f64, f64)> = clips.iter().map(|c| (c.start, c.end)).collect();
    kept.sort_by(|a, b| a.0.total_cmp(&b.0));
    let (mut at, mut out) = (0.0, Vec::new());
    for (start, end) in kept {
        if start - at > SMALL {
            out.push((at, start));
        }
        at = end.max(at);
    }
    if length - at > SMALL {
        out.push((at, length));
    }
    out
}

/// What an edit does to the source videos, line by line, for a person to read and compare.
/// `length` gives a file's duration when it is known.
pub fn summary(p: &Project, length: impl Fn(&Path) -> Option<f64>) -> Vec<String> {
    let mut out = Vec::new();
    let all = p.clips.len();
    let name = |f: &Path| f.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let mut files: Vec<&PathBuf> = Vec::new();
    let photo = |c: &Clip| has_ext(&c.file, IMAGE_EXT);
    for c in p.clips.iter().filter(|c| !photo(c)) {
        if !files.contains(&&c.file) {
            files.push(&c.file);
        }
    }
    for f in &files {
        let clips: Vec<&Clip> = p.clips.iter().filter(|c| c.file == **f).collect();
        let whose = if files.len() > 1 { format!("{}: ", name(f)) } else { String::new() };
        let Some(total) = length(f) else {
            out.push(format!("{whose}dùng {} đoạn, chưa biết độ dài video gốc", clips.len()));
            continue;
        };
        let gone = left_out(&clips, total);
        if gone.is_empty() {
            out.push(format!("{whose}{}", if clips.len() == 1 { "Giữ nguyên video, không cắt".into() } else { format!("Giữ đủ video, chia thành {} đoạn", clips.len()) }));
        } else {
            let parts: Vec<String> = gone
                .iter()
                .map(|(a, b)| {
                    let place = if *a <= 0.0 { "đầu" } else if *b >= total { "cuối" } else { "giữa" };
                    format!("{place} {}–{}", clock(*a), clock(*b))
                })
                .collect();
            out.push(format!("{whose}Cắt bỏ đoạn {}", parts.join(", ")));
        }
    }
    for c in p.clips.iter().filter(|c| photo(c)) {
        out.push(format!("Thêm ảnh {}, hiện {} giây", name(&c.file), number((c.end - c.start) / c.speed)));
    }
    out.push(format!("Video dài {}, gồm {all} clip", clock(p.seconds(p.total_frames()))));

    // One line for each setting: its value, or its range when clips differ.
    let mut setting = |up: &str, down: &str, plain: f64, scale: bool, get: &dyn Fn(&Clip) -> f64| {
        let values: Vec<f64> = p.clips.iter().map(|c| get(c) - plain).collect();
        let (low, high) = values.iter().fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
        if values.iter().all(|v| v.abs() < 0.005) {
            return;
        }
        let word = if high.abs() >= low.abs() { up } else { down };
        let becomes = |v: f64| if scale { format!(" (thành {})", number(v + plain)) } else { String::new() };
        if high - low < 0.005 {
            out.push(format!("{word} {}{}", signed(high), becomes(high)));
        } else {
            out.push(format!("{word}, tuỳ clip từ {} đến {}", signed(low), signed(high)));
        }
    };
    setting("Tăng độ sáng", "Giảm độ sáng", 0.0, false, &|c| c.color.exposure as f64);
    setting("Tăng tương phản", "Giảm tương phản", 1.0, true, &|c| c.color.contrast as f64);
    setting("Tăng đậm màu", "Giảm đậm màu", 1.0, true, &|c| c.color.saturation as f64);
    setting("Tăng vùng sáng", "Giảm vùng sáng", 0.0, false, &|c| c.color.highlights as f64);
    setting("Tăng vùng tối", "Giảm vùng tối", 0.0, false, &|c| c.color.shadows as f64);
    setting("Màu ấm hơn", "Màu lạnh hơn", 0.0, false, &|c| c.color.temperature as f64);
    setting("Ngả hồng", "Ngả lục", 0.0, false, &|c| c.color.tint as f64);
    setting("Giảm nhiễu", "Giảm nhiễu", 0.0, false, &|c| c.denoise);
    setting("Làm nét", "Làm nét", 0.0, false, &|c| c.sharpen);
    setting("Tăng âm lượng (dB)", "Giảm âm lượng (dB)", 0.0, false, &|c| if c.mute { 0.0 } else { c.volume_db });

    // Things clips have or do not have, with how many have each.
    let mut count = |title: &str, get: &dyn Fn(&Clip) -> Option<String>| {
        let mut found: Vec<(String, usize)> = Vec::new();
        for v in p.clips.iter().filter_map(get) {
            match found.iter_mut().find(|f| f.0 == v) {
                Some(f) => f.1 += 1,
                None => found.push((v, 1)),
            }
        }
        if !found.is_empty() {
            let parts: Vec<String> = found.iter().map(|(v, n)| if *n == all { v.clone() } else { format!("{v} ở {n} clip") }).collect();
            out.push(format!("{title}{}", parts.join(", ")));
        }
    };
    count("Bộ lọc ", &|c| {
        Some(format!("{} {:.0}%", crate::looks::find(c.look)?.name, c.look_strength * 100.0))
    });
    count("LUT ", &|c| c.lut.as_deref().map(name));
    count("Đường cong màu ", &|c| {
        let v = &c.curves;
        let lines = [("Chung", &v.all), ("Đỏ", &v.red), ("Lục", &v.green), ("Lam", &v.blue)];
        let used: Vec<&str> = lines.iter().filter(|l| !l.1.is_empty()).map(|l| l.0).collect();
        (!used.is_empty()).then(|| used.join(" + "))
    });
    count("Tốc độ ", &|c| ((c.speed - 1.0).abs() > 0.001).then(|| format!("{}x", number(c.speed))));
    count("", &|c| c.mute.then(|| "Tắt tiếng gốc".into()));
    count("", &|c| (c.zoom != 1.0 || c.zoom_end != 1.0).then(|| "Zoom hình".into()));
    count("", &|c| match c.fit {
        Fit::Fill => None,
        Fit::Fit => Some("Viền đen".into()),
        Fit::Blur => Some("Nền mờ".into()),
    });
    let first = p.clips.first().map(|c| c.id);
    count("Chuyển cảnh ", &|c| {
        let t = c.transition.filter(|t| t.duration > 0.0 && Some(c.id) != first)?;
        Some(match t.kind {
            TransitionKind::Dissolve => "Hoà tan",
            TransitionKind::DipBlack => "Qua màu đen",
            TransitionKind::Wipe => "Quét ngang",
            TransitionKind::Slide => "Trượt",
        }.into())
    });
    count("", &|c| (c.fade_in > 0.0).then(|| "Sáng dần".into()));
    count("", &|c| (c.fade_out > 0.0).then(|| "Tối dần".into()));

    for t in &p.titles {
        out.push(format!("Chữ “{}” lúc {}", t.text.replace('\n', " "), clock(t.at)));
    }
    for m in &p.music {
        out.push(format!("Nhạc {}", name(&m.file)));
    }
    if !p.overlays.is_empty() {
        out.push(format!("{} lớp hình phía trên", p.overlays.len()));
    }
    if !p.subtitles.is_empty() {
        out.push(format!("{} câu phụ đề", p.subtitles.len()));
    }
    out.push(format!("Khung hình {}x{}, {} hình/giây", p.width, p.height, number(p.fps())));
    out
}
