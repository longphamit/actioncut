//! The project: what the edit is, with no rendering in it. Saved as JSON, so a person or another
//! program can read it. Times are seconds in the API and whole frames once laid out.

use anyhow::{Context, Result, anyhow, bail};
use rmcp::schemars::{self, JsonSchema};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_FPS: u32 = 50;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// Fill the frame and crop what sticks out.
    #[default]
    Fill,
    /// Show the whole picture with black bars.
    Fit,
    /// Show the whole picture over a blurred copy of itself.
    Blur,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TransitionKind {
    Dissolve,
    DipBlack,
    Wipe,
    Slide,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    pub kind: TransitionKind,
    /// Seconds. The two clips overlap for this long, so the edit gets shorter by it.
    pub duration: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Color {
    /// Stops, -4 to 4.
    pub exposure: f32,
    /// 1 is unchanged, 0.5 to 2.
    pub contrast: f32,
    /// 1 is unchanged, 0 is black and white, up to 3.
    pub saturation: f32,
    /// -1 (cooler, bluer) to 1 (warmer).
    pub temperature: f32,
    /// -1 (greener) to 1 (more magenta).
    pub tint: f32,
    /// -1 (darker, brings back bright sky and clouds) to 1. Shadows stay.
    pub highlights: f32,
    /// -1 (deeper) to 1 (lifts dark areas). Highlights stay.
    pub shadows: f32,
}

/// Tone curves through points of [input, output], both 0 to 1. An empty list changes nothing.
/// Unless given, the ends stay at black and white.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct Curves {
    pub all: Vec<[f32; 2]>,
    pub red: Vec<[f32; 2]>,
    pub green: Vec<[f32; 2]>,
    pub blue: Vec<[f32; 2]>,
}

impl Default for Color {
    fn default() -> Self {
        Color { exposure: 0.0, contrast: 1.0, saturation: 1.0, temperature: 0.0, tint: 0.0, highlights: 0.0, shadows: 0.0 }
    }
}

pub use crate::looks::ColorLook;

fn one() -> f64 {
    1.0
}
fn one_f32() -> f32 {
    1.0
}
fn half() -> f64 {
    0.5
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: u32,
    pub file: PathBuf,
    /// In and out points in the source file, seconds.
    pub start: f64,
    pub end: f64,
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default)]
    pub volume_db: f64,
    #[serde(default)]
    pub mute: bool,
    #[serde(default)]
    pub fit: Fit,
    #[serde(default = "half")]
    pub focus_x: f64,
    #[serde(default = "half")]
    pub focus_y: f64,
    #[serde(default = "one")]
    pub zoom: f64,
    /// Zoom reached at the end of the clip; equal to `zoom` for a still frame.
    #[serde(default = "one")]
    pub zoom_end: f64,
    #[serde(default)]
    pub lut: Option<PathBuf>,
    #[serde(default)]
    pub color: Color,
    #[serde(default)]
    pub curves: Curves,
    /// 0 to 1.
    #[serde(default)]
    pub denoise: f64,
    /// 0 to 2.
    #[serde(default)]
    pub sharpen: f64,
    #[serde(default)]
    pub look: ColorLook,
    #[serde(default = "one_f32")]
    pub look_strength: f32,
    #[serde(default)]
    pub transition: Option<Transition>,
    #[serde(default)]
    pub fade_in: f64,
    #[serde(default)]
    pub fade_out: f64,
    /// Only read from 0.3.4 projects: the plan it came from. See `plan::upgrade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<u32>,
}

impl Clip {
    /// The whole file, unchanged. `duration` is the file's length.
    pub fn new(id: u32, file: PathBuf, duration: f64) -> Self {
        Clip {
            id,
            file,
            start: 0.0,
            end: duration,
            speed: 1.0,
            volume_db: 0.0,
            mute: false,
            fit: Fit::Fill,
            focus_x: 0.5,
            focus_y: 0.5,
            zoom: 1.0,
            zoom_end: 1.0,
            lut: None,
            color: Color::default(),
            curves: Curves::default(),
            denoise: 0.0,
            sharpen: 0.0,
            look: ColorLook::None,
            look_strength: 1.0,
            transition: None,
            fade_in: 0.0,
            fade_out: 0.0,
            plan: None,
        }
    }

    /// Takes away everything that changes color or detail.
    pub fn uncorrect(&mut self) {
        let plain = Clip::new(self.id, PathBuf::new(), 0.0);
        (self.look, self.look_strength) = (plain.look, plain.look_strength);
        (self.lut, self.color, self.curves, self.denoise, self.sharpen) = (None, plain.color, plain.curves, plain.denoise, plain.sharpen);
    }
}

/// B-roll or picture-in-picture over the main track.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Overlay {
    /// Where it starts on the timeline, seconds.
    pub at: f64,
    /// x, y, width, height as fractions of the frame.
    pub rect: [f64; 4],
    pub clip: Clip,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, JsonSchema, Default)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    Top,
    #[default]
    Center,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub id: u32,
    pub text: String,
    pub at: f64,
    pub duration: f64,
    pub place: Place,
    /// Letter height as a percentage of the frame's shorter side.
    pub size: f64,
    /// #rrggbb
    pub color: String,
    pub bold: bool,
    /// Dark box behind the text.
    pub background: bool,
    pub fade: f64,
    #[serde(default)]
    pub font: Option<String>,
    /// Only read from 0.3.4 projects: the plan it came from. See `plan::upgrade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Music {
    pub id: u32,
    pub file: PathBuf,
    pub at: f64,
    /// Where to start inside the music file, seconds.
    pub start: f64,
    /// None plays to the end of the edit.
    pub duration: Option<f64>,
    pub volume_db: f64,
    pub fade_in: f64,
    pub fade_out: f64,
    pub repeat: bool,
    /// How far to turn the music down while the clips' own sound is loud, dB. 0 is off.
    pub duck_db: f64,
    /// Only read from 0.3.4 projects: the plan it came from. See `plan::upgrade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Only read from 0.3.4 projects: the plan it came from. See `plan::upgrade`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<u32>,
}

/// An imported JSON plan: one of several ways to cut the video. The one in use is on the timeline and
/// its lists here are empty; the others wait here with the changes made to them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: u32,
    pub name: String,
    pub used: bool,
    /// The frame and sound level it was made for.
    pub size: [u32; 2],
    pub fps: [u32; 2],
    pub target_lufs: Option<f64>,
    pub clips: Vec<Clip>,
    pub overlays: Vec<Overlay>,
    pub titles: Vec<Title>,
    pub music: Vec<Music>,
    pub subtitles: Vec<Cue>,
    /// The plan as its file had it, to go back to after changes by hand. Missing before 0.3.8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub origin: Option<Box<Plan>>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Project {
    pub format: u32,
    pub revision: u64,
    pub name: String,
    pub width: u32,
    pub height: u32,
    /// Use the first main-track video's dimensions when it is added.
    #[serde(default)]
    pub auto_size: bool,
    pub fps_num: u32,
    pub fps_den: u32,
    pub next_id: u32,
    pub clips: Vec<Clip>,
    pub overlays: Vec<Overlay>,
    pub titles: Vec<Title>,
    pub music: Vec<Music>,
    pub subtitles: Vec<Cue>,
    /// Loudness the finished mix is brought to; None leaves it alone.
    pub target_lufs: Option<f64>,
    /// Imported JSON plans to choose from.
    #[serde(default)]
    pub plans: Vec<Plan>,
    /// The edit without any plan, kept while a plan is in use. There whenever there are plans.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<Box<Plan>>,
}

/// The exact rate for a usual number of frames per second.
pub fn frame_rate(fps: f64) -> Result<(u32, u32)> {
    for (value, rate) in [(23.976, (24000, 1001)), (29.97, (30000, 1001)), (59.94, (60000, 1001))] {
        if (fps - value).abs() < 0.01 {
            return Ok(rate);
        }
    }
    if fps.fract().abs() < 1e-6 && (1.0..=240.0).contains(&fps) {
        return Ok((fps as u32, 1));
    }
    bail!("fps {fps} is not supported");
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placed {
    pub index: usize,
    pub start: i64,
    pub len: i64,
    /// Frames shared with the previous clip.
    pub overlap: i64,
}

impl Project {
    /// Only the live timeline is needed by playback, mixing and rendering.
    pub(crate) fn active_timeline(&self) -> Self {
        Self {
            name: self.name.clone(),
            clips: self.clips.clone(),
            overlays: self.overlays.clone(),
            titles: self.titles.clone(),
            music: self.music.clone(),
            subtitles: self.subtitles.clone(),
            plans: vec![],
            base: None,
            ..*self
        }
    }

    pub fn new(name: &str, width: u32, height: u32, fps: (u32, u32)) -> Self {
        Project {
            format: 1,
            revision: 0,
            name: name.into(),
            width,
            height,
            auto_size: false,
            fps_num: fps.0,
            fps_den: fps.1,
            next_id: 1,
            clips: vec![],
            overlays: vec![],
            titles: vec![],
            music: vec![],
            subtitles: vec![],
            target_lufs: Some(-14.0),
            plans: vec![],
            base: None,
        }
    }

    pub fn fps(&self) -> f64 {
        self.fps_num as f64 / self.fps_den as f64
    }

    pub fn size_from_first_video(&mut self, width: u32, height: u32) {
        if self.auto_size && self.clips.is_empty() && width > 0 && height > 0 {
            self.width = width.max(2) & !1;
            self.height = height.max(2) & !1;
            self.auto_size = false;
        }
    }

    pub fn frames(&self, seconds: f64) -> i64 {
        (seconds * self.fps()).round() as i64
    }

    pub fn seconds(&self, frames: i64) -> f64 {
        frames as f64 / self.fps()
    }

    pub fn take_id(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id - 1
    }

    pub fn clip_len(&self, c: &Clip) -> i64 {
        self.frames((c.end - c.start) / c.speed).max(1)
    }

    /// Clips sit end to end; a transition pulls a clip back over the one before it.
    pub fn layout(&self) -> Vec<Placed> {
        let mut out: Vec<Placed> = Vec::with_capacity(self.clips.len());
        for (index, c) in self.clips.iter().enumerate() {
            let len = self.clip_len(c);
            let (mut start, mut overlap) = (0, 0);
            if let Some(prev) = out.last() {
                // The previous clip's own opening transition must be over before this one starts.
                let room = (prev.len - prev.overlap).min(len);
                overlap = c.transition.map_or(0, |t| self.frames(t.duration)).clamp(0, room);
                start = prev.start + prev.len - overlap;
            }
            out.push(Placed { index, start, len, overlap });
        }
        out
    }

    pub fn total_frames(&self) -> i64 {
        self.layout().last().map_or(0, |p| p.start + p.len)
    }

    pub fn clip_index(&self, id: u32) -> Result<usize> {
        self.clips.iter().position(|c| c.id == id).ok_or_else(|| anyhow!("there is no clip {id} on the main track"))
    }

    /// Finds a clip on the main track or among the overlays.
    pub fn clip_mut(&mut self, id: u32) -> Result<&mut Clip> {
        if let Some(i) = self.clips.iter().position(|c| c.id == id) {
            return Ok(&mut self.clips[i]);
        }
        self.overlays.iter_mut().map(|o| &mut o.clip).find(|c| c.id == id).ok_or_else(|| anyhow!("there is no clip {id}"))
    }

    /// The same edit with the pictures as the camera made them.
    pub fn uncorrected(&self) -> Project {
        let mut p = self.clone();
        p.clips.iter_mut().chain(p.overlays.iter_mut().map(|o| &mut o.clip)).for_each(Clip::uncorrect);
        p
    }

    /// Only the footage: no titles or subtitles, which would count as part of the picture.
    pub fn without_text(mut self) -> Project {
        self.titles.clear();
        self.subtitles.clear();
        self
    }

    /// Cuts a main-track clip in two at a timeline position. The right half gets a new id.
    pub fn split(&mut self, at: f64) -> Result<(u32, u32)> {
        let frame = self.frames(at);
        let hit = self.layout().into_iter().rev().find(|p| frame > p.start && frame < p.start + p.len);
        let p = hit.ok_or_else(|| anyhow!("no clip can be split at {at:.2}s (it is outside the edit or exactly on a cut)"))?;
        let part = (frame - p.start) as f64 / p.len as f64;
        let id = self.take_id();
        let left = &mut self.clips[p.index];
        let mut right = left.clone();
        let middle = left.start + (left.end - left.start) * part;
        let zoom = left.zoom + (left.zoom_end - left.zoom) * part;
        (left.end, right.start) = (middle, middle);
        (left.zoom_end, right.zoom) = (zoom, zoom);
        left.fade_out = 0.0;
        (right.id, right.fade_in, right.transition) = (id, 0.0, None);
        let left_id = left.id;
        self.clips.insert(p.index + 1, right);
        Ok((left_id, id))
    }
}

pub fn check_clip(c: &Clip, duration: f64) -> Result<()> {
    let numbers = [c.start, c.end, c.speed, c.volume_db, c.focus_x, c.focus_y, c.zoom, c.zoom_end, c.fade_in, c.fade_out];
    if numbers.iter().any(|n| !n.is_finite()) {
        bail!("clip values must be ordinary numbers");
    }
    if c.start < 0.0 || c.end <= c.start {
        bail!("the clip's end ({:.2}s) must come after its start ({:.2}s)", c.end, c.start);
    }
    if c.end > duration + 0.05 {
        bail!("the clip ends at {:.2}s but {} is only {duration:.2}s long", c.end, c.file.display());
    }
    if !(0.05..=100.0).contains(&c.speed) {
        bail!("speed must be between 0.05 and 100");
    }
    if ![c.zoom, c.zoom_end].iter().all(|z| (0.1..=4.0).contains(z)) {
        bail!("zoom must be between 0.1 and 4");
    }
    if !(0.0..=1.0).contains(&c.focus_x) || !(0.0..=1.0).contains(&c.focus_y) {
        bail!("focus_x and focus_y must be between 0 and 1");
    }
    if c.fade_in < 0.0 || c.fade_out < 0.0 || !(-60.0..=30.0).contains(&c.volume_db) {
        bail!("fades cannot be negative, and volume_db must be between -60 and 30");
    }
    if let Some(t) = c.transition
        && !(t.duration.is_finite() && (0.0..=10.0).contains(&t.duration))
    {
        bail!("a transition must last between 0 and 10 seconds");
    }
    let k = c.color;
    let ok = (-4.0..=4.0).contains(&k.exposure)
        && (0.2..=3.0).contains(&k.contrast)
        && (0.0..=3.0).contains(&k.saturation)
        && [k.temperature, k.tint, k.highlights, k.shadows].iter().all(|v| (-1.0..=1.0).contains(v));
    if !ok {
        bail!("a color value is out of range");
    }
    if !(0.0..=1.0).contains(&c.denoise) || !(0.0..=2.0).contains(&c.sharpen) {
        bail!("denoise must be between 0 and 1, and sharpen between 0 and 2");
    }
    let v = &c.curves;
    for line in [&v.all, &v.red, &v.green, &v.blue] {
        let inside = line.iter().flatten().all(|n| (0.0..=1.0).contains(n));
        if line.len() > 16 || !inside || line.windows(2).any(|w| w[1][0] - w[0][0] < 0.001) {
            bail!("a curve takes at most 16 points [input, output], from 0 to 1, with the inputs rising");
        }
    }
    if !(c.look_strength.is_finite() && (0.0..=1.0).contains(&c.look_strength)) {
        bail!("look_strength must be between 0 and 1");
    }
    Ok(())
}

/// Projects live in one folder each: `project.json`, `history/` for undo and `exports/`.
#[derive(Clone, Debug)]
pub struct Store {
    pub dir: PathBuf,
}

const HISTORY: usize = 200;

impl Store {
    pub fn folder(&self, name: &str) -> Result<PathBuf> {
        let bad = name.trim().is_empty()
            || name.len() > 100
            || name.starts_with('.')
            || name.ends_with(['.', ' '])
            || name.chars().any(|c| c.is_control() || "/\\:*?\"<>|".contains(c));
        if bad {
            bail!("{name:?} cannot be used as a project name");
        }
        Ok(self.dir.join(name))
    }

    pub fn list(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().join("project.json").is_file())
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        names.sort();
        names
    }

    pub fn load(&self, name: &str) -> Result<Project> {
        let path = self.folder(name)?.join("project.json");
        let raw = std::fs::read(&path).map_err(|_| anyhow!("there is no project {name:?}; existing: {:?}", self.list()))?;
        serde_json::from_slice(&raw).with_context(|| format!("{} is damaged", path.display()))
    }

    pub fn create(&self, p: &Project) -> Result<()> {
        let dir = self.folder(&p.name)?;
        std::fs::create_dir_all(dir.join("history"))?;
        let _turn = self.lock(&p.name)?;
        if dir.join("project.json").exists() || dir.join("project.deleted.json").exists() {
            bail!("a project named {:?} already exists", p.name);
        }
        write_json(&dir.join("project.json"), p)
    }

    /// Hide a project without deleting its history, exports or source media.
    pub fn remove(&self, name: &str) -> Result<()> {
        let dir = self.folder(name)?;
        let root = dunce::canonicalize(&self.dir)?;
        let actual = dunce::canonicalize(&dir)?;
        if actual.parent() != Some(root.as_path()) {
            bail!("project folder is outside the projects directory");
        }
        let _turn = self.lock(name)?;
        let archived = dir.join("project.deleted.json");
        if archived.exists() {
            bail!("a deleted project with this name already exists");
        }
        std::fs::rename(dir.join("project.json"), archived)?;
        Ok(())
    }

    /// Loads the newest version, changes it and saves it. The window and the agent's server are separate
    /// programs, so a lock file makes them take turns.
    pub fn change<T>(&self, name: &str, f: impl FnOnce(&mut Project) -> Result<T>) -> Result<(Project, T)> {
        let _turn = self.lock(name)?;
        let mut p = self.load(name)?;
        let note = f(&mut p)?;
        self.save(&mut p)?;
        Ok((p, note))
    }

    fn lock(&self, name: &str) -> Result<std::fs::File> {
        let path = self.folder(name)?.join("history").join("lock");
        let _ = std::fs::create_dir(path.parent().unwrap());
        let file = std::fs::File::create(path).map_err(|_| anyhow!("there is no project {name:?}; existing: {:?}", self.list()))?;
        file.lock()?;
        Ok(file)
    }

    /// Saves an edit and keeps the version before it for undo.
    fn save(&self, p: &mut Project) -> Result<()> {
        let dir = self.folder(&p.name)?;
        let current = dir.join("project.json");
        let history = dir.join("history");
        std::fs::copy(&current, history.join(format!("{:08}.json", p.revision)))?;
        let old = steps(&history);
        for f in old.iter().take(old.len().saturating_sub(HISTORY)) {
            let _ = std::fs::remove_file(f);
        }
        // A new edit starts a new future.
        for f in steps(&dir.join("redo")) {
            let _ = std::fs::remove_file(f);
        }
        p.revision += 1;
        write_json(&current, p)
    }

    pub fn undo(&self, name: &str) -> Result<Project> {
        let _turn = self.lock(name)?;
        let last = steps(&self.folder(name)?.join("history")).pop().ok_or_else(|| anyhow!("there is nothing to undo"))?;
        self.step(name, &last, "redo")
    }

    pub fn redo(&self, name: &str) -> Result<Project> {
        let _turn = self.lock(name)?;
        let next = steps(&self.folder(name)?.join("redo")).into_iter().next().ok_or_else(|| anyhow!("there is nothing to redo"))?;
        self.step(name, &next, "history")
    }

    /// Makes `file` the current version and puts the one it replaces into the other pile.
    fn step(&self, name: &str, file: &Path, pile: &str) -> Result<Project> {
        let dir = self.folder(name)?;
        let current = dir.join("project.json");
        let p: Project = serde_json::from_slice(&std::fs::read(file)?)?;
        let now = self.load(name)?;
        std::fs::create_dir_all(dir.join(pile))?;
        std::fs::copy(&current, dir.join(pile).join(format!("{:08}.json", now.revision)))?;
        write_json(&current, &p)?;
        std::fs::remove_file(file)?;
        Ok(p)
    }

    /// Looks through the kept versions, oldest first.
    pub fn first<T>(&self, name: &str, f: impl Fn(&Project) -> Option<T>) -> Option<T> {
        steps(&self.folder(name).ok()?.join("history")).iter().find_map(|s| f(&serde_json::from_slice(&std::fs::read(s).ok()?).ok()?))
    }

    /// The version undo would go back to.
    pub fn previous(&self, name: &str) -> Result<Project> {
        let last = steps(&self.folder(name)?.join("history")).pop().ok_or_else(|| anyhow!("this project has no earlier version"))?;
        Ok(serde_json::from_slice(&std::fs::read(last)?)?)
    }

    /// A version kept for undo or redo. After an undo, a new edit can take over a number.
    pub fn version(&self, name: &str, revision: u64) -> Result<Project> {
        let dir = self.folder(name)?;
        let file = ["history", "redo"].iter().map(|d| dir.join(d).join(format!("{revision:08}.json"))).find(|f| f.is_file());
        let file = file.ok_or_else(|| anyhow!("version {revision} is no longer kept"))?;
        Ok(serde_json::from_slice(&std::fs::read(file)?)?)
    }

    /// Whether undo and redo have somewhere to go.
    pub fn can_step(&self, name: &str) -> (bool, bool) {
        let has = |pile: &str| self.folder(name).is_ok_and(|d| {
            std::fs::read_dir(d.join(pile)).into_iter().flatten().flatten()
                .any(|e| e.path().extension().is_some_and(|ext| ext == "json"))
        });
        (has("history"), has("redo"))
    }
}

fn steps(history: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(history).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.retain(|p| p.extension().is_some_and(|e| e == "json"));
    v.sort();
    v
}

/// Writes beside the target and renames, so a crash cannot leave half a project.
fn write_json(path: &Path, p: &Project) -> Result<()> {
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(p)?)?;
    std::fs::rename(&tmp, path).with_context(|| format!("could not save {}", path.display()))
}

pub fn parse_srt(text: &str) -> Result<Vec<Cue>> {
    let time = |s: &str| -> Option<f64> {
        let s = s.trim().replace(',', ".");
        s.split(':').try_fold(0.0, |total, part| part.parse::<f64>().ok().map(|v| total * 60.0 + v))
    };
    let clean = text.trim_start_matches('\u{feff}').replace("\r\n", "\n");
    let mut cues = Vec::new();
    for block in clean.split("\n\n") {
        let mut lines = block.lines().skip_while(|l| !l.contains("-->"));
        let Some(head) = lines.next() else { continue };
        let (a, b) = head.split_once("-->").unwrap();
        let (Some(start), Some(end)) = (time(a), time(b.split_whitespace().next().unwrap_or(""))) else {
            bail!("bad subtitle time: {head}");
        };
        let text = lines.collect::<Vec<_>>().join("\n").trim().to_string();
        if !text.is_empty() && end > start {
            cues.push(Cue { start, end, text, plan: None });
        }
    }
    Ok(cues)
}

#[cfg(test)]
mod project_tests {
    use super::*;

    #[test]
    fn looks_open_old_clips_and_undo_without_changing_lut_or_manual_color() {
        let old: Clip = serde_json::from_value(serde_json::json!({"id": 1, "file": "old.mp4", "start": 0.0, "end": 1.0})).unwrap();
        assert_eq!((old.look, old.look_strength), (ColorLook::None, 1.0));
        let dir = tempfile::tempdir().unwrap();
        let store = Store { dir: dir.path().to_path_buf() };
        let mut p = Project::new("look", 1920, 1080, (30, 1));
        let mut c = old;
        c.lut = Some("input.cube".into());
        c.color.exposure = 0.4;
        p.clips.push(c);
        store.create(&p).unwrap();
        let (changed, ()) = store.change("look", |p| {
            p.clips[0].look = ColorLook::Warm;
            p.clips[0].look_strength = 0.5;
            Ok(())
        }).unwrap();
        assert_eq!(changed.clips[0].lut, p.clips[0].lut);
        assert_eq!(changed.clips[0].color, p.clips[0].color);
        assert_eq!(store.undo("look").unwrap(), p);
        assert_eq!(store.redo("look").unwrap(), changed);
    }

    #[test]
    fn automatic_size_is_set_once_and_undoable() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store { dir: dir.path().to_path_buf() };
        let mut p = Project::new("test", 1920, 1080, (30, 1));
        p.auto_size = true;
        store.create(&p).unwrap();
        let (p, ()) = store.change("test", |p| {
            p.size_from_first_video(1080, 1920);
            p.clips.push(Clip::new(1, "source.mp4".into(), 1.0));
            Ok(())
        }).unwrap();
        assert_eq!((p.width, p.height, p.auto_size), (1080, 1920, false));
        let old = store.undo("test").unwrap();
        assert!(old.auto_size && old.clips.is_empty());
        assert_eq!((store.redo("test").unwrap().width, store.load("test").unwrap().height), (1080, 1920));
    }

    #[test]
    fn old_project_keeps_its_explicit_size() {
        let p = Project::new("old", 1920, 1080, (30, 1));
        let mut json = serde_json::to_value(p).unwrap();
        json.as_object_mut().unwrap().remove("auto_size");
        let mut old: Project = serde_json::from_value(json).unwrap();
        old.size_from_first_video(1080, 1920);
        assert_eq!((old.width, old.height), (1920, 1080));
    }

    #[test]
    fn removed_project_keeps_its_files_and_cannot_be_overwritten() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store { dir: dir.path().to_path_buf() };
        let p = Project::new("test", 1920, 1080, (30, 1));
        store.create(&p).unwrap();
        let project = store.folder("test").unwrap();
        std::fs::create_dir(project.join("exports")).unwrap();
        std::fs::write(project.join("exports").join("video.mp4"), b"video").unwrap();
        store.remove("test").unwrap();
        assert!(store.list().is_empty());
        assert!(project.join("project.deleted.json").is_file());
        assert_eq!(std::fs::read(project.join("exports").join("video.mp4")).unwrap(), b"video");
        assert!(store.create(&p).is_err());
        // The person can still use the name again: the new project gets a number.
        assert_eq!(crate::plan::create(&store, p).unwrap().name, "test 2");
        assert_eq!(store.list(), ["test 2"]);
        assert!(project.join("project.deleted.json").is_file());
    }
}
