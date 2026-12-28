//! One small file for each render that agents start, so its progress and result can be read after the
//! program that made it has ended, or from another one.
//!
//! `<projects>/.renders/<id>.json` is the record, `<id>.lock` is locked while the render runs, and
//! `<id>.stop` asks for it to stop.

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

const KEEP: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Rendering,
    Finished,
    Failed,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub id: u32,
    pub project: String,
    pub file: PathBuf,
    pub state: State,
    #[serde(default)]
    pub percent: i64,
    #[serde(default)]
    pub result: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// A render of this process.
pub struct Running {
    dir: PathBuf,
    pub record: Record,
    /// Freed by the system even if the process is killed, which is how others know that it is over.
    _lock: File,
}

fn folder(projects: &Path) -> PathBuf {
    projects.join(".renders")
}

fn path(dir: &Path, id: u32, ext: &str) -> PathBuf {
    dir.join(format!("{id}.{ext}"))
}

fn save(dir: &Path, r: &Record) -> Result<()> {
    let tmp = path(dir, r.id, &format!("{}.tmp", std::process::id()));
    std::fs::write(&tmp, serde_json::to_vec_pretty(r)?)?;
    // On Windows a file cannot be replaced in the moment that someone reads it.
    for _ in 0..40 {
        if std::fs::rename(&tmp, path(dir, r.id, "json")).is_ok() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let _ = std::fs::remove_file(&tmp);
    bail!("the record of render {} cannot be written", r.id);
}

fn read(dir: &Path, id: u32) -> Option<Record> {
    serde_json::from_slice(&std::fs::read(path(dir, id, "json")).ok()?).ok()
}

/// Every number in use, oldest first. A number is taken by its lock file.
fn ids(dir: &Path, ext: &str) -> Vec<u32> {
    let name = |e: std::fs::DirEntry| e.file_name().to_str()?.strip_suffix(ext)?.strip_suffix('.')?.parse().ok();
    let mut v: Vec<u32> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(name).collect();
    v.sort();
    v
}

pub fn begin(projects: &Path, project: &str, file: &Path) -> Result<Running> {
    let dir = folder(projects);
    std::fs::create_dir_all(&dir)?;
    let mut id = ids(&dir, "lock").last().map_or(1, |n| n + 1);
    let lock = loop {
        match File::options().write(true).create_new(true).open(path(&dir, id, "lock")) {
            Ok(f) => break f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => id += 1,
            Err(e) => return Err(e).with_context(|| format!("cannot write in {}", dir.display())),
        }
    };
    lock.lock()?;
    let record = Record { id, project: project.into(), file: file.into(), state: State::Rendering, percent: 0, result: None, error: None };
    save(&dir, &record)?;
    let all = ids(&dir, "json");
    for old in &all[..all.len().saturating_sub(KEEP)] {
        if find(projects, *old).is_some_and(|r| r.state != State::Rendering) {
            // The lock file goes last, so its number is not free before the rest is gone.
            for ext in ["json", "stop", "lock"] {
                let _ = std::fs::remove_file(path(&dir, *old, ext));
            }
        }
    }
    Ok(Running { dir, record, _lock: lock })
}

impl Running {
    /// Does the work while keeping the record current and watching for a wish to stop.
    /// The result is on disk when this returns.
    pub fn run(mut self, done: &Arc<AtomicI64>, total: i64, stop: &Arc<AtomicBool>, work: impl FnOnce() -> Result<String, String>) -> Result<String, String> {
        let (over, wait) = channel::<()>();
        let (dir, mut r, done, stop) = (self.dir.clone(), self.record.clone(), done.clone(), stop.clone());
        let watcher = std::thread::spawn(move || {
            let mut saved = Instant::now();
            while wait.recv_timeout(Duration::from_millis(250)) == Err(RecvTimeoutError::Timeout) {
                if path(&dir, r.id, "stop").exists() {
                    stop.store(true, Ordering::Relaxed);
                }
                let percent = done.load(Ordering::Relaxed) * 100 / total.max(1);
                if percent != r.percent && saved.elapsed() > Duration::from_secs(1) {
                    (r.percent, saved) = (percent, Instant::now());
                    let _ = save(&dir, &r);
                }
            }
        });
        let result = work();
        drop(over);
        let _ = watcher.join();
        match &result {
            Ok(note) => (self.record.state, self.record.percent, self.record.result) = (State::Finished, 100, Some(note.clone())),
            Err(e) => (self.record.state, self.record.error) = (State::Failed, Some(e.clone())),
        }
        let _ = save(&self.dir, &self.record);
        let _ = std::fs::remove_file(path(&self.dir, self.record.id, "stop"));
        result
    }
}

/// The newest render of all, in whichever program.
pub fn newest(projects: &Path) -> Option<u32> {
    ids(&folder(projects), "json").last().copied()
}

/// What is known of a render. One whose program is gone reads as failed.
pub fn find(projects: &Path, id: u32) -> Option<Record> {
    let dir = folder(projects);
    let r = read(&dir, id)?;
    if r.state != State::Rendering {
        return Some(r);
    }
    let lock = File::options().write(true).open(path(&dir, id, "lock"));
    if lock.as_ref().is_ok_and(|l| l.try_lock().is_err()) {
        return Some(r);
    }
    // It may have finished between the two looks.
    let mut r = read(&dir, id)?;
    if r.state == State::Rendering {
        (r.state, r.error) = (State::Failed, Some("ActionCut was closed or stopped before this render was done".into()));
        let _ = save(&dir, &r);
        for ext in ["part.mp4", "sound.tmp"] {
            let _ = std::fs::remove_file(r.file.with_extension(ext));
        }
    }
    Some(r)
}

/// Asks the program that renders to stop.
pub fn ask_to_stop(projects: &Path, id: u32) -> Result<()> {
    File::create(path(&folder(projects), id, "stop"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn quick(projects: &Path, r: Result<String, String>) -> u32 {
        let run = begin(projects, "p", Path::new("a.mp4")).unwrap();
        let id = run.record.id;
        let _ = run.run(&Default::default(), 1, &Default::default(), || r);
        id
    }

    #[test]
    fn a_record_outlives_its_render_and_a_dead_one_reads_as_failed() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(newest(dir.path()), None);
        assert_eq!(quick(dir.path(), Ok("fine".into())), 1);
        assert_eq!(find(dir.path(), 1).unwrap().result.as_deref(), Some("fine"));
        let run = begin(dir.path(), "p", &dir.path().join("b.mp4")).unwrap();
        let left = dir.path().join("b.sound.tmp");
        std::fs::write(&left, "x").unwrap();
        assert_eq!(find(dir.path(), 2).unwrap().state, State::Rendering);
        assert_eq!(newest(dir.path()), Some(2));
        drop(run); // as if its process had died
        let r = find(dir.path(), 2).unwrap();
        assert!(r.state == State::Failed && r.error.is_some() && !left.exists());
        assert_eq!(quick(dir.path(), Err("no".into())), 3);
        assert_eq!(find(dir.path(), 3).unwrap().error.as_deref(), Some("no"));
        assert!(find(dir.path(), 9).is_none());
    }

    #[test]
    fn a_stop_from_outside_arrives_and_only_the_newest_are_kept() {
        let dir = tempfile::tempdir().unwrap();
        let run = begin(dir.path(), "p", Path::new("a.mp4")).unwrap();
        ask_to_stop(dir.path(), 1).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let seen = stop.clone();
        let r = run.run(&Default::default(), 1, &stop, || {
            let start = Instant::now();
            while !seen.load(Ordering::Relaxed) && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(if seen.load(Ordering::Relaxed) { "cancelled" } else { "nobody came" }.into())
        });
        assert_eq!(r, Err("cancelled".into()));
        for _ in 0..KEEP + 3 {
            quick(dir.path(), Ok("".into()));
        }
        let all = ids(&folder(dir.path()), "json");
        assert_eq!((all.len(), all[0], *all.last().unwrap()), (KEEP, 5, KEEP as u32 + 4));
    }
}
