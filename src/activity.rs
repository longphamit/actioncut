//! What agents do, written down as they do it, so the window can show it while it happens.
//! One line of JSON at the start of a call and one at its end, in a file beside the projects.

use crate::model::Project;
use anyhow::Result;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The clip, overlay, title or music it is about; None for the project itself.
    pub id: Option<u32>,
    /// Name of the field, such as `color.temperature`, or `added`, `removed`, `moved`.
    pub field: String,
    pub from: Value,
    pub to: Value,
}

/// A saved version. The mark tells whether a revision number still means the same one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub revision: u64,
    pub mark: u64,
}

impl Version {
    pub fn of(p: &Project) -> Version {
        // FNV-1a: the same in every build, unlike the standard hasher.
        let raw = serde_json::to_vec(p).unwrap_or_default();
        Version { revision: p.revision, mark: raw.iter().fold(0xcbf29ce484222325, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3)) }
    }
}

#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    /// The same in the line for the start and the one for the end.
    pub call: String,
    /// Seconds since 1970.
    pub time: f64,
    pub done: bool,
    /// What the agent's program calls itself.
    pub agent: String,
    pub tool: String,
    pub project: Option<String>,
    pub file: Option<PathBuf>,
    /// The item and the timeline position it looked at or changed.
    pub item: Option<u32>,
    pub at: Option<f64>,
    pub before: Option<Version>,
    pub after: Option<Version>,
    pub changes: Vec<Change>,
    pub error: Option<String>,
}

pub fn now() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

pub fn file(projects: &Path) -> PathBuf {
    projects.join("activity.jsonl")
}

fn lock(projects: &Path) -> Result<std::fs::File> {
    let f = std::fs::File::create(projects.join("activity.lock"))?;
    f.lock()?;
    Ok(f)
}

/// Each agent runs its own server, so several programs write to the one file.
pub fn write(projects: &Path, e: &Entry) -> Result<()> {
    let _turn = lock(projects)?;
    let mut line = serde_json::to_vec(e)?;
    line.push(b'\n');
    std::fs::OpenOptions::new().create(true).append(true).open(file(projects))?.write_all(&line)?;
    Ok(())
}

/// Keeps the newest part of a log that has grown long.
pub fn trim(projects: &Path) -> Result<()> {
    const MOST: u64 = 2 << 20;
    let _turn = lock(projects)?;
    let path = file(projects);
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > MOST) {
        let all = std::fs::read(&path)?;
        let cut = all.len() - (MOST / 2) as usize;
        let start = all[cut..].iter().position(|b| *b == b'\n').map_or(all.len(), |i| cut + i + 1);
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, &all[start..])?;
        std::fs::rename(tmp, path)?;
    }
    Ok(())
}

/// Reads what was added since the last time.
#[derive(Default)]
pub struct Reader {
    at: u64,
    pub entries: Vec<Entry>,
}

impl Reader {
    const KEEP: usize = 300;

    /// Whether there is anything new.
    pub fn poll(&mut self, projects: &Path) -> bool {
        let Ok(mut f) = std::fs::File::open(file(projects)) else { return false };
        let len = f.metadata().map_or(0, |m| m.len());
        if len == self.at {
            return false;
        }
        if len < self.at {
            *self = Reader::default(); // trimmed
        }
        let mut raw = Vec::new();
        if f.seek(SeekFrom::Start(self.at)).is_err() || f.read_to_end(&mut raw).is_err() {
            return false;
        }
        // A line still being written waits for the next look.
        let whole = raw.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        self.at += whole as u64;
        for line in raw[..whole].split(|b| *b == b'\n') {
            let Ok(e) = serde_json::from_slice::<Entry>(line) else { continue };
            match self.entries.iter_mut().rev().find(|o| o.call == e.call) {
                Some(old) => *old = e,
                None => self.entries.push(e),
            }
        }
        let extra = self.entries.len().saturating_sub(Self::KEEP);
        self.entries.drain(..extra);
        whole > 0
    }
}

/// Field by field, what is different between two versions.
pub fn changes(a: &Project, b: &Project) -> Vec<Change> {
    let mut out = Vec::new();
    let (va, vb) = (json!(a), json!(b));
    for k in ["width", "height", "auto_size", "fps_num", "fps_den", "target_lufs"] {
        if va[k] != vb[k] {
            out.push(Change { id: None, field: k.into(), from: va[k].clone(), to: vb[k].clone() });
        }
    }
    if a.subtitles != b.subtitles {
        out.push(Change { id: None, field: "subtitles".into(), from: json!(a.subtitles.len()), to: json!(b.subtitles.len()) });
    }
    for list in ["clips", "overlays", "titles", "music"] {
        let read = |v: &Value| -> Vec<(u32, Map<String, Value>)> {
            v[list].as_array().into_iter().flatten().filter_map(flat).collect()
        };
        let (old, new) = (read(&va), read(&vb));
        let label = |m: &Map<String, Value>| m.get("text").or(m.get("file")).cloned().unwrap_or_default();
        for (id, m) in &old {
            match new.iter().find(|n| n.0 == *id) {
                None => out.push(Change { id: Some(*id), field: "removed".into(), from: label(m), to: Value::Null }),
                Some((_, n)) => {
                    for (k, v) in n {
                        let was = m.get(k).cloned().unwrap_or_default();
                        if was != *v {
                            out.push(Change { id: Some(*id), field: k.clone(), from: was, to: v.clone() });
                        }
                    }
                }
            }
        }
        for (id, m) in new.iter().filter(|n| !old.iter().any(|o| o.0 == n.0)) {
            out.push(Change { id: Some(*id), field: "added".into(), from: Value::Null, to: label(m) });
        }
        let order = |v: &[(u32, Map<String, Value>)], other: &[(u32, Map<String, Value>)]| -> Vec<u32> {
            v.iter().map(|i| i.0).filter(|id| other.iter().any(|o| o.0 == *id)).collect()
        };
        let (x, y) = (order(&old, &new), order(&new, &old));
        // The item whose removal makes both orders the same is the one that moved.
        let moved = x.iter().find(|id| x.iter().filter(|i| i != id).eq(y.iter().filter(|i| i != id)));
        if let Some(id) = moved.filter(|_| x != y) {
            let place = |v: &[u32]| json!(v.iter().position(|i| i == id).unwrap_or(0) + 1);
            out.push(Change { id: Some(*id), field: "moved".into(), from: place(&x), to: place(&y) });
        }
    }
    out
}

/// An item's own fields, with those of its color, curves and (for overlays) clip beside them.
fn flat(v: &Value) -> Option<(u32, Map<String, Value>)> {
    let mut out = Map::new();
    for (k, v) in v.as_object()? {
        match (k.as_str(), v) {
            ("clip", Value::Object(m)) => out.extend(flat(&Value::Object(m.clone()))?.1),
            ("color" | "curves", Value::Object(m)) => out.extend(m.iter().map(|(n, v)| (format!("{k}.{n}"), v.clone()))),
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    let id = out.remove("id")?.as_u64()? as u32;
    Some((id, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Clip;

    #[test]
    fn changes_name_the_field_and_both_values() {
        let mut a = Project::new("p", 1920, 1080, (30, 1));
        a.clips = (1..=3).map(|i| Clip::new(i, "a.mp4".into(), 2.0)).collect();
        let mut b = a.clone();
        b.clips[1].color.temperature = 0.5;
        b.clips[1].curves.blue = vec![[0.5, 0.75]];
        let c = changes(&a, &b);
        assert_eq!(c.len(), 2);
        assert_eq!((c[0].id, c[0].field.as_str(), &c[0].to), (Some(2), "color.temperature", &json!(0.5)));
        assert_eq!(c[1].field, "curves.blue");
        let mut b = a.clone();
        let c = b.clips.remove(0);
        b.clips.push(c);
        assert_eq!(changes(&a, &b), [Change { id: Some(1), field: "moved".into(), from: json!(1), to: json!(3) }]);
        b.clips.remove(2);
        b.clips.push(Clip::new(9, "b.mp4".into(), 1.0));
        let c = changes(&a, &b);
        assert_eq!(c.iter().map(|c| (c.id.unwrap(), c.field.as_str())).collect::<Vec<_>>(), [(1, "removed"), (9, "added")]);
    }

    #[test]
    fn the_reader_joins_start_and_end_and_survives_a_trim() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Reader::default();
        assert!(!r.poll(dir.path()));
        let mut e = Entry { call: "1".into(), tool: "preview".into(), ..Default::default() };
        write(dir.path(), &e).unwrap();
        assert!(r.poll(dir.path()) && !r.entries[0].done);
        e.done = true;
        write(dir.path(), &e).unwrap();
        assert!(r.poll(dir.path()) && r.entries.len() == 1 && r.entries[0].done);
        assert!(!r.poll(dir.path()));
        let long = Entry { error: Some("x".repeat(5000)), ..e };
        for i in 0..500 {
            write(dir.path(), &Entry { call: format!("n{i}"), ..long.clone() }).unwrap();
        }
        r.poll(dir.path());
        trim(dir.path()).unwrap();
        assert!(std::fs::metadata(file(dir.path())).unwrap().len() <= 1 << 20);
        write(dir.path(), &Entry { call: "last".into(), ..Default::default() }).unwrap();
        assert!(r.poll(dir.path()));
        assert_eq!(r.entries.last().unwrap().call, "last");
        assert!(r.entries.len() > 100);
    }
}
