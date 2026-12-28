//! What an agent's program keeps open: a small relay between it and the video engine (`actioncut mcp --engine`).
//! The engine is started by the first call that needs it and ends by itself when nothing is left to do.
//! Greetings and the list of tools are answered from a cache, so an app that only opens starts no engine.
//!
//! Only std and serde_json are used here, and nothing from the library, to keep this program small.

use serde_json::{Value, json};
use std::ffi::OsString;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::time::{Duration, UNIX_EPOCH};

/// Ids of the relay's own requests to the engine.
const HELLO: &str = "actioncut-mcp:initialize";
const TOOLS: &str = "actioncut-mcp:tools";
const NO_WINDOW: u32 = 0x0800_0000;

enum Event {
    Client(Vec<u8>),
    ClientClosed,
    Engine(u64, Vec<u8>),
    /// The engine's process is gone and everything it wrote has been read. The code is None if it was killed.
    Ended(u64, Option<i32>),
}

#[derive(PartialEq)]
enum Kind {
    Hello,
    Tools,
    Call,
}

/// A request of the client that has no answer yet.
struct Pending {
    id: Value,
    kind: Kind,
    line: Vec<u8>,
    /// How many engines it has been given to, and whether the present one has it.
    tries: u32,
    sent: bool,
}

struct Engine {
    n: u64,
    stdin: ChildStdin,
    ready: bool,
    /// Whether its list of tools has been looked at, and whether an answer to that is on its way.
    asked_tools: bool,
    asking_tools: bool,
    identity: String,
}

struct Relay {
    dir: PathBuf,
    args: Vec<OsString>,
    cache: Option<PathBuf>,
    events: Sender<Event>,
    /// The client's own `initialize` parameters. The engine must see them: it names the agent by them.
    hello: Option<Value>,
    engine: Option<Engine>,
    started: u64,
    pending: Vec<Pending>,
    /// The engine whose list of tools the client knows.
    listed: Option<String>,
}

fn main() {
    let dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)).unwrap_or_default();
    clean(&dir);
    let mut args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if args.first().is_some_and(|a| a == "mcp") {
        args.remove(0); // the same arguments as `actioncut mcp`, with or without the word
    }
    let (events, inbox) = channel();
    let send = events.clone();
    std::thread::spawn(move || {
        lines(std::io::stdin().lock(), |l| send.send(Event::Client(l)).is_ok());
        let _ = send.send(Event::ClientClosed);
    });
    let cache = cache_file(&dir);
    let mut relay = Relay { dir, args, cache, events, hello: None, engine: None, started: 0, pending: vec![], listed: None };
    for e in inbox {
        match e {
            Event::Client(l) => relay.from_client(l),
            // Dropping the relay closes the engine's stdin; it finishes a running render and then ends.
            Event::ClientClosed => return,
            Event::Engine(n, l) if relay.is_current(n) => relay.from_engine(l),
            Event::Ended(n, code) if relay.is_current(n) => relay.ended(code),
            _ => {}
        }
    }
}

/// Calls `f` for every line that is not empty, until the input ends or `f` says no.
fn lines(mut from: impl BufRead, mut f: impl FnMut(Vec<u8>) -> bool) {
    loop {
        let mut l = vec![];
        if !matches!(from.read_until(b'\n', &mut l), Ok(1..)) {
            return;
        }
        l.truncate(l.trim_ascii_end().len());
        if !l.is_empty() && !f(l) {
            return;
        }
    }
}

/// An update renames programs that are running. What it left behind can go once nothing uses it.
fn clean(dir: &Path) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_lowercase();
        let ours = ["actioncut", "ffmpeg", "ffprobe"].iter().any(|p| name.starts_with(p));
        if ours && name.rsplit_once(".exe.old").is_some_and(|(_, n)| n.bytes().all(|b| b.is_ascii_digit())) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// One file for each folder ActionCut is installed in.
fn cache_file(dir: &Path) -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    let base = var("ACTIONCUT_CACHE_DIR").or_else(|| {
        if cfg!(windows) {
            var("LOCALAPPDATA").map(|d| d.join("ActionCut"))
        } else if cfg!(target_os = "macos") {
            var("HOME").map(|d| d.join("Library/Caches/ActionCut"))
        } else {
            var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|d| d.join(".cache"))).map(|d| d.join("actioncut"))
        }
    })?;
    let hash = dir.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    Some(base.join(format!("mcp-{hash:016x}.json")))
}

fn tell(line: &[u8]) {
    let mut out = std::io::stdout().lock();
    if out.write_all(line).and_then(|_| out.write_all(b"\n")).and_then(|_| out.flush()).is_err() {
        std::process::exit(0); // nobody listens any more
    }
}

fn answer(id: &Value, result: Value) {
    tell(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string().as_bytes());
}

fn refuse(id: &Value, code: i32, why: &str) {
    tell(json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": why}}).to_string().as_bytes());
}

impl Relay {
    fn is_current(&self, n: u64) -> bool {
        self.engine.as_ref().is_some_and(|e| e.n == n)
    }

    fn exe(&self) -> PathBuf {
        self.dir.join(format!("actioncut{}", std::env::consts::EXE_SUFFIX))
    }

    /// Says which engine this is: another version differs in size or time.
    fn identity(&self) -> String {
        if let Some(e) = &self.engine {
            return e.identity.clone();
        }
        let Ok(m) = std::fs::metadata(self.exe()) else { return "missing".into() };
        let time = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        format!("{}-{time}", m.len())
    }

    fn version(&self) -> &str {
        self.hello.as_ref().and_then(|h| h["protocolVersion"].as_str()).unwrap_or("")
    }

    fn read_cache(&self) -> Value {
        let raw = self.cache.as_ref().and_then(|f| std::fs::read(f).ok()).unwrap_or_default();
        let v: Value = serde_json::from_slice(&raw).unwrap_or_default();
        if v["engine"] == self.identity() { v } else { json!({"engine": self.identity(), "versions": {}}) }
    }

    /// What the present engine is known to answer.
    fn known(&self, what: &str) -> Option<Value> {
        self.read_cache()["versions"].get(self.version())?.get(what).cloned()
    }

    fn learn(&self, what: &str, result: &Value) {
        let Some(file) = &self.cache else { return };
        let mut v = self.read_cache();
        if v["versions"][self.version()][what] == *result {
            return;
        }
        v["versions"][self.version()][what] = result.clone();
        let tmp = file.with_extension(format!("{}.tmp", std::process::id()));
        let _ = file.parent().map(std::fs::create_dir_all);
        if std::fs::write(&tmp, v.to_string()).and_then(|_| std::fs::rename(&tmp, file)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn from_client(&mut self, line: Vec<u8>) {
        let Ok(m) = serde_json::from_slice::<Value>(&line) else { return refuse(&Value::Null, -32700, "this line is not JSON") };
        if !m.is_object() {
            return refuse(&Value::Null, -32600, "send one message on each line");
        }
        let id = m.get("id").filter(|i| !i.is_null()).cloned();
        match (m["method"].as_str(), id) {
            (Some("initialize"), Some(id)) => {
                self.hello = Some(m["params"].clone());
                // A second greeting begins anew; the engine of the first one ends by itself.
                self.engine = None;
                self.pending.clear();
                match self.known("initialize") {
                    Some(r) => self.greet(&id, r),
                    None => self.ask(id, Kind::Hello, line),
                }
            }
            (Some("ping"), Some(id)) => answer(&id, json!({})),
            (Some("tools/list"), Some(id)) if m["params"].get("cursor").is_none_or(Value::is_null) => match self.known("tools") {
                Some(r) => {
                    self.listed = Some(self.identity());
                    answer(&id, r);
                }
                None => self.ask(id, Kind::Tools, line),
            },
            (Some(_), Some(id)) => self.ask(id, Kind::Call, line),
            (Some("notifications/cancelled"), None) => {
                let waits = self.pending.iter().position(|p| p.id == m["params"]["requestId"]);
                // Nobody waits for the answer now, so it is not asked again either.
                if waits.map(|i| self.pending.remove(i)).is_some_and(|p| p.sent) {
                    self.write(&line);
                }
            }
            // The engine is told by the relay itself, when there is one.
            (Some("notifications/initialized"), None) => {}
            // Other notifications, and answers to what the engine asked.
            _ => {
                if self.engine.as_ref().is_some_and(|e| e.ready) {
                    self.write(&line);
                }
            }
        }
    }

    fn greet(&self, id: &Value, mut r: Value) {
        r["capabilities"]["tools"]["listChanged"] = json!(true);
        answer(id, r);
    }

    fn ask(&mut self, id: Value, kind: Kind, line: Vec<u8>) {
        self.pending.push(Pending { id, kind, line, tries: 0, sent: false });
        if self.engine.is_none() {
            self.start();
        }
        self.pass_on();
    }

    /// A failed write needs no care: the engine has ended, and that is reported on its own.
    fn write(&mut self, line: &[u8]) {
        if let Some(e) = &mut self.engine {
            let _ = e.stdin.write_all(line).and_then(|_| e.stdin.write_all(b"\n")).and_then(|_| e.stdin.flush());
        }
    }

    fn start(&mut self) {
        let identity = self.identity();
        let mut c = Command::new(self.exe());
        c.args(["mcp", "--engine"]).args(&self.args).stdin(Stdio::piped()).stdout(Stdio::piped());
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut c, NO_WINDOW);
        let _ = NO_WINDOW;
        let mut child = match c.spawn() {
            Ok(c) => c,
            Err(e) => return self.fail(&format!("the ActionCut video engine could not be started: {e}")),
        };
        self.started += 1;
        let n = self.started;
        let (stdin, stdout) = (child.stdin.take().unwrap(), child.stdout.take().unwrap());
        let read_all = Arc::new(AtomicBool::new(false));
        let (events, flag) = (self.events.clone(), read_all.clone());
        std::thread::spawn(move || {
            lines(BufReader::new(stdout), |l| events.send(Event::Engine(n, l)).is_ok());
            flag.store(true, Ordering::Release);
        });
        let events = self.events.clone();
        std::thread::spawn(move || {
            let code = child.wait().ok().and_then(|s| s.code());
            // A program the engine had started may hold its output open, so there is a limit to the wait.
            for _ in 0..100 {
                if read_all.load(Ordering::Acquire) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let _ = events.send(Event::Ended(n, code));
        });
        self.engine = Some(Engine { n, stdin, ready: false, asked_tools: false, asking_tools: false, identity });
        match &self.hello {
            Some(h) => {
                let hello = json!({"jsonrpc": "2.0", "id": HELLO, "method": "initialize", "params": h}).to_string();
                self.write(hello.as_bytes());
            }
            None => self.ready(), // a client that does without greetings
        }
    }

    fn ready(&mut self) {
        let Some(e) = &mut self.engine else { return };
        e.ready = true;
        let identity = e.identity.clone();
        if self.listed.as_ref().is_some_and(|l| *l != identity) {
            // An update was installed since the client asked for the tools.
            self.listed = Some(identity);
            tell(json!({"jsonrpc": "2.0", "method": "notifications/tools/list_changed"}).to_string().as_bytes());
        }
        self.pass_on();
    }

    /// Gives a ready engine what it has not got yet.
    fn pass_on(&mut self) {
        let Some(e) = self.engine.as_mut().filter(|e| e.ready) else { return };
        let mut out = vec![];
        let mut list = false;
        for p in self.pending.iter_mut().filter(|p| !p.sent) {
            (p.sent, p.tries) = (true, p.tries + 1);
            match p.kind {
                Kind::Call => out.push(p.line.clone()),
                Kind::Tools => list = true,
                Kind::Hello => {}
            }
        }
        // Asked for once by the relay itself, so the next start of the app needs no engine.
        let (first, asking) = (!std::mem::replace(&mut e.asked_tools, true), e.asking_tools);
        if !asking && (list || (first && self.known("tools").is_none())) {
            self.engine.as_mut().unwrap().asking_tools = true;
            self.write(json!({"jsonrpc": "2.0", "id": TOOLS, "method": "tools/list"}).to_string().as_bytes());
        }
        for l in out {
            self.write(&l);
        }
    }

    fn take(&mut self, kind: Kind) -> Vec<Value> {
        let (mine, rest) = std::mem::take(&mut self.pending).into_iter().partition(|p| p.kind == kind);
        self.pending = rest;
        let mine: Vec<Pending> = mine;
        mine.into_iter().map(|p| p.id).collect()
    }

    fn from_engine(&mut self, line: Vec<u8>) {
        let Ok(m) = serde_json::from_slice::<Value>(&line) else { return };
        if m.get("method").is_some() {
            return tell(&line);
        }
        let result = m.get("result");
        let why = || m["error"]["message"].as_str().unwrap_or("no answer").to_string();
        if m["id"] == HELLO {
            let Some(r) = result else {
                self.engine = None;
                return self.fail(&format!("the ActionCut video engine refused the connection: {}", why()));
            };
            self.learn("initialize", r);
            for id in self.take(Kind::Hello) {
                self.greet(&id, r.clone());
            }
            self.write(br#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
            self.ready();
        } else if m["id"] == TOOLS {
            if let Some(e) = &mut self.engine {
                e.asking_tools = false;
            }
            if let Some(r) = result {
                self.learn("tools", r);
            }
            for id in self.take(Kind::Tools) {
                match result {
                    Some(r) => {
                        self.listed = Some(self.identity());
                        answer(&id, r.clone());
                    }
                    None => refuse(&id, -32603, &why()),
                }
            }
        } else {
            self.pending.retain(|p| p.id != m["id"]);
            tell(&line);
        }
    }

    /// A call may have finished editing before its response reached the relay. Never send an
    /// unanswered call to a second engine, even after a clean idle exit; its outcome is unknown.
    fn ended(&mut self, code: Option<i32>) {
        let was_ready = self.engine.take().is_some_and(|e| e.ready);
        if code != Some(0) || !was_ready {
            return self.fail("the ActionCut video engine stopped unexpectedly. A change may or may not have been made: read the project with get_project before trying again");
        }
        for id in uncertain_calls(&mut self.pending) {
            refuse(&id, -32603, "the ActionCut video engine closed before its answer arrived. A change may or may not have been made: read the project with get_project before trying again");
        }
        if self.pending.iter().any(|p| p.tries >= 2) {
            return self.fail("the ActionCut video engine closed twice before it could begin this");
        }
        if !self.pending.is_empty() {
            self.start();
        }
    }

    fn fail(&mut self, why: &str) {
        for p in std::mem::take(&mut self.pending) {
            refuse(&p.id, -32603, why);
        }
    }
}

/// Separate calls whose outcome cannot be known from requests safe to send to a new engine.
fn uncertain_calls(pending: &mut Vec<Pending>) -> Vec<Value> {
    let mut uncertain = Vec::new();
    pending.retain_mut(|p| {
        if p.kind == Kind::Call && p.sent {
            uncertain.push(p.id.clone());
            false
        } else {
            p.sent = false;
            true
        }
    });
    uncertain
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_exit_never_repeats_a_sent_call_without_its_answer() {
        let pending = |id, kind, sent| Pending { id: json!(id), kind, line: vec![], tries: 1, sent };
        let mut requests = vec![pending(1, Kind::Call, true), pending(2, Kind::Call, false), pending(3, Kind::Tools, true)];
        assert_eq!(uncertain_calls(&mut requests), vec![json!(1)]);
        assert_eq!(requests.iter().map(|p| (&p.id, p.sent)).collect::<Vec<_>>(), vec![(&json!(2), false), (&json!(3), false)]);
    }
}
