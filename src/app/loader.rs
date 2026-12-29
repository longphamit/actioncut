//! Slow file work for the window: finding media, probing it and making thumbnails.

use crate::look;
use crate::model::Store;
use crate::plan;
use crate::media::{self, MediaInfo};
use eframe::egui;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};

pub const THUMB: usize = 160;

#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub enum Job {
    Cameras,
    Scan(PathBuf),
    Probe(PathBuf),
    /// Time in tenths of a second.
    Thumb(PathBuf, u32),
    /// Plan files, where projects are kept, the project to add to (or a new one), and the library to look for files in.
    Plan(Vec<PathBuf>, PathBuf, Option<String>, Vec<PathBuf>),
    Rewrite(Box<Rewrite>),
}

/// A plan whose text the person changed.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Rewrite {
    pub projects: PathBuf,
    pub project: String,
    pub id: u32,
    /// The text before the change, to notice that someone else changed the plan meanwhile.
    pub before: String,
    pub text: String,
    pub library: Vec<PathBuf>,
}

pub enum Done {
    Cameras(Result<Vec<crate::camera::Candidate>, String>),
    Files(PathBuf, Vec<PathBuf>),
    Info(PathBuf, Result<MediaInfo, String>),
    Thumb(PathBuf, u32, Option<egui::ColorImage>),
    /// The project they are in now, and whether it is new.
    Plan(Result<(String, bool), String>),
    /// The project and plan it was about.
    Rewrite(String, u32, Result<(), String>),
}

type Queue = Arc<(Mutex<Vec<Job>>, Condvar)>;

pub struct Loader {
    queue: Queue,
    asked: HashSet<Job>,
    pub done: Receiver<Done>,
}

impl Loader {
    pub fn new(ctx: &egui::Context) -> Self {
        let queue: Queue = Default::default();
        let (send, done) = channel();
        for _ in 0..3 {
            let (queue, send, ctx) = (queue.clone(), send.clone(), ctx.clone());
            std::thread::spawn(move || work(queue, send, ctx));
        }
        Loader { queue, asked: HashSet::new(), done }
    }

    /// Each job runs once. The newest request goes first: it is what the person is looking at.
    pub fn ask(&mut self, job: Job) {
        // Never keep whole JSON edits or library snapshots in the deduplication set.
        if matches!(job, Job::Probe(_) | Job::Thumb(..)) && !self.asked.insert(job.clone()) {
            return;
        }
        let mut queue = self.queue.0.lock().unwrap();
        if matches!(job, Job::Thumb(..)) && queue.len() >= 64
            && let Some(i) = queue.iter().position(|j| matches!(j, Job::Thumb(..)))
        {
            self.asked.remove(&queue.remove(i));
        }
        queue.push(job);
        self.queue.1.notify_one();
    }

    pub fn forget_thumb(&mut self, file: PathBuf, time: u32) {
        self.asked.remove(&Job::Thumb(file, time));
    }

    pub fn ask_again(&mut self, job: Job) {
        self.asked.remove(&job);
        self.ask(job);
    }
}

fn work(queue: Queue, send: Sender<Done>, ctx: egui::Context) {
    loop {
        let job = {
            let mut q = queue.0.lock().unwrap();
            loop {
                // Scrubbing should not starve a request to load or save an edit.
                let next = q.iter().rposition(|j| !matches!(j, Job::Thumb(..)));
                match next.map(|i| q.remove(i)).or_else(|| q.pop()) {
                    Some(j) => break j,
                    None => q = queue.1.wait(q).unwrap(),
                }
            }
        };
        let done = match job {
            Job::Cameras => Done::Cameras(crate::camera::discover().map_err(|e| format!("{e:#}"))),
            Job::Scan(dir) => {
                let mut files = Vec::new();
                let _ = media::scan(&dir, 4, &mut files);
                Done::Files(dir, files)
            }
            Job::Probe(p) => {
                let info = media::probe(&p).map_err(|e| format!("{e:#}"));
                Done::Info(p, info)
            }
            Job::Thumb(p, t) => {
                let picture = thumb(&p, t);
                Done::Thumb(p, t, picture)
            }
            Job::Rewrite(r) => Done::Rewrite(r.project.clone(), r.id, rewrite(&r).map_err(|e| format!("{e:#}"))),
            Job::Plan(files, projects, into, library) => Done::Plan(load_plans(&files, projects, into, &library).map_err(|e| format!("{e:#}"))),
        };
        if send.send(done).is_err() {
            return; // the window is closed
        }
        ctx.request_repaint();
    }
}

/// Nothing is changed unless the whole text is right.
fn rewrite(r: &Rewrite) -> anyhow::Result<()> {
    let new = plan::read(&r.text, &r.project, &|f| plan::find(Path::new(""), &r.library, f))?;
    let store = Store { dir: r.projects.clone() };
    store.change(&r.project, |p| {
        if plan::version(p, r.id).is_none_or(|v| plan::to_text(&v) != r.before) {
            anyhow::bail!("Bản này vừa được chỉnh ở nơi khác, nên chưa lưu. Chép phần bạn sửa, bấm Hoàn lại để lấy nội dung mới, rồi sửa lại.");
        }
        plan::replace(p, r.id, new)
    })?;
    Ok(())
}

fn load_plans(files: &[PathBuf], projects: PathBuf, into: Option<String>, library: &[PathBuf]) -> anyhow::Result<(String, bool)> {
    let (mut plans, mut wrong) = (Vec::new(), Vec::new());
    for f in files {
        let name = f.file_name().unwrap_or_default().to_string_lossy().into_owned();
        match read_plan(f, library) {
            Ok(p) => plans.push((name, p)),
            Err(e) => wrong.push(format!("{name}\n{e:#}")),
        }
    }
    if !wrong.is_empty() {
        anyhow::bail!(wrong.join("\n\n"));
    }
    let store = Store { dir: projects };
    let Some(to) = into else { return Ok((plan::create_from(&store, plans)?.name, true)) };
    store.change(&to, |p| {
        for (name, plan) in plans {
            plan::add(p, &name, plan);
        }
        Ok(())
    })?;
    Ok((to, false))
}

fn read_plan(file: &Path, library: &[PathBuf]) -> anyhow::Result<crate::model::Project> {
    let text = std::fs::read_to_string(file).map_err(|_| anyhow::anyhow!("Không đọc được {}. File phải là chữ UTF-8.", file.display()))?;
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let folder = file.parent().unwrap_or(Path::new(""));
    plan::read(&text, &name, &|f| plan::find(folder, library, f))
}

fn thumb(p: &Path, t: u32) -> Option<egui::ColorImage> {
    let info = media::probe(p).ok().filter(|i| i.has_video)?;
    let t = (t as f64 / 10.0).min((info.duration - 0.2).max(0.0));
    let (h, rgb) = look::thumbnail(&info, t, THUMB).ok()?;
    Some(egui::ColorImage::from_rgb([THUMB, h], &rgb))
}
