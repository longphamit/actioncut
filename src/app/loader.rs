//! Slow file work for the window: finding media, probing it and making thumbnails.

use crate::look;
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
}

pub enum Done {
    Cameras(Result<Vec<crate::camera::Candidate>, String>),
    Files(PathBuf, Vec<PathBuf>),
    Info(PathBuf, Result<MediaInfo, String>),
    Thumb(PathBuf, u32, Option<egui::ColorImage>),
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
        if self.asked.insert(job.clone()) {
            self.queue.0.lock().unwrap().push(job);
            self.queue.1.notify_one();
        }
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
                match q.pop() {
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
        };
        if send.send(done).is_err() {
            return; // the window is closed
        }
        ctx.request_repaint();
    }
}

fn thumb(p: &Path, t: u32) -> Option<egui::ColorImage> {
    let info = media::probe(p).ok().filter(|i| i.has_video)?;
    let t = (t as f64 / 10.0).min((info.duration - 0.2).max(0.0));
    let (h, rgb) = look::thumbnail(&info, t, THUMB).ok()?;
    Some(egui::ColorImage::from_rgb([THUMB, h], &rgb))
}
