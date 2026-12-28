//! The relay and the real engine, over pipes, the way an agent's app uses them.

use serde_json::{Value, json};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

const EXE: &str = std::env::consts::EXE_SUFFIX;

/// An installation of its own, so its cache and its engine belong to one test.
struct Place {
    dir: tempfile::TempDir,
}

impl Place {
    fn new() -> Place {
        let p = Place { dir: tempfile::tempdir().unwrap() };
        std::fs::create_dir_all(p.at("bin")).unwrap();
        std::fs::create_dir_all(p.at("media")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_actioncut"), p.engine()).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_actioncut-mcp"), p.at("bin").join(format!("actioncut-mcp{EXE}"))).unwrap();
        p
    }

    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }

    fn engine(&self) -> PathBuf {
        self.at("bin").join(format!("actioncut{EXE}"))
    }

    fn open(&self, idle: f64) -> Client {
        let mut child = Command::new(self.at("bin").join(format!("actioncut-mcp{EXE}")))
            .arg("--projects")
            .args([self.at("projects"), self.at("media")])
            .env("ACTIONCUT_CACHE_DIR", self.at("cache"))
            .env("ACTIONCUT_IDLE_SECONDS", idle.to_string())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (send, lines) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            for l in BufReader::new(out).lines().map_while(Result::ok) {
                // Anything that is not protocol fails here.
                let _ = send.send(serde_json::from_str::<Value>(&l).unwrap_or_else(|_| panic!("not JSON: {l}")));
            }
        });
        Client { stdin: child.stdin.take(), child, lines, next: 0, notices: vec![] }
    }

    fn video(&self, seconds: u32) -> PathBuf {
        let out = self.at("media").join("a.mp4");
        let mut c = actioncut::ff::ffmpeg().unwrap();
        c.args(["-y", "-f", "lavfi", "-i", &format!("testsrc2=s=640x360:r=30:d={seconds}"), "-c:v", "libx264", "-preset", "ultrafast"]).arg(&out);
        actioncut::ff::run(c, "making a test file").unwrap();
        out
    }

    fn log(&self) -> Vec<Value> {
        let text = std::fs::read_to_string(self.at("projects").join("activity.jsonl")).unwrap_or_default();
        text.lines().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// The process of the engine that took the newest call.
    fn pid(&self) -> u32 {
        self.log().last().unwrap()["call"].as_str().unwrap().split('-').next().unwrap().parse().unwrap()
    }

    fn record(&self, id: u32) -> Value {
        let f = self.at("projects").join(format!(".renders/{id}.json"));
        std::fs::read(f).ok().and_then(|r| serde_json::from_slice(&r).ok()).unwrap_or_default()
    }

    /// Starts a render that takes a few seconds.
    fn slow_render(&self, c: &mut Client) {
        let file = self.video(4);
        c.call("create_project", json!({"project": "p", "preset": "hd"}));
        c.call("add_clips", json!({"project": "p", "clips": [{"file": file}]}));
        assert_eq!(c.call("render", json!({"project": "p", "quality": "final"}))["job"], 1);
    }
}

struct Client {
    child: Child,
    stdin: Option<ChildStdin>,
    lines: Receiver<Value>,
    next: u64,
    notices: Vec<String>,
}

impl Client {
    fn send(&mut self, m: Value) {
        let mut line = m.to_string();
        line.push('\n');
        self.stdin.as_mut().unwrap().write_all(line.as_bytes()).unwrap();
    }

    fn ask(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        let id = self.next;
        self.send(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}));
        loop {
            let m = self.lines.recv_timeout(Duration::from_secs(60)).expect("an answer");
            if let Some(n) = m["method"].as_str() {
                self.notices.push(n.into());
            } else {
                assert_eq!(m["id"], id, "{m}");
                return m;
            }
        }
    }

    fn greet(&mut self) -> Value {
        let who = json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "claude-ai", "version": "1"}});
        let r = self.ask("initialize", who);
        self.send(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}));
        r["result"].clone()
    }

    fn call(&mut self, tool: &str, args: Value) -> Value {
        let m = self.ask("tools/call", json!({"name": tool, "arguments": args}));
        assert!(m["result"]["content"].is_array() && m["result"]["isError"] != true, "{tool}: {m}");
        serde_json::from_str(m["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.stdin = None;
        let _ = self.child.wait();
    }
}

fn alive(pid: u32) -> bool {
    let out = if cfg!(windows) {
        Command::new("tasklist").args(["/NH", "/FI", &format!("PID eq {pid}")]).output()
    } else {
        Command::new("ps").args(["-o", "pid=", "-p", &pid.to_string()]).output()
    };
    String::from_utf8_lossy(&out.unwrap().stdout).split_whitespace().any(|w| w == pid.to_string())
}

fn until(what: &str, seconds: u64, mut f: impl FnMut() -> bool) {
    let start = Instant::now();
    while !f() {
        assert!(start.elapsed() < Duration::from_secs(seconds), "waited too long until {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn touch(file: &Path) {
    let later = std::time::SystemTime::now() + Duration::from_secs(5);
    std::fs::File::options().write(true).open(file).unwrap().set_modified(later).unwrap();
}

#[test]
fn opening_an_app_starts_no_engine_once_the_cache_is_there() {
    let p = Place::new();
    let mut c = p.open(0.5);
    let hello = c.greet();
    assert_eq!(hello["serverInfo"]["name"], "actioncut");
    assert_eq!(hello["capabilities"]["tools"]["listChanged"], true);
    let tools = c.ask("tools/list", json!({}))["result"].clone();
    assert!(tools["tools"].as_array().unwrap().len() > 20);
    assert!(tools["tools"].as_array().unwrap().iter().any(|tool| tool["name"] == "discover_cameras"));
    drop(c);
    // The engine makes the projects folder as it starts, so without the folder none has.
    until("the engine is gone", 10, || std::fs::remove_dir_all(p.at("projects")).is_ok());
    let mut c = p.open(0.5);
    assert_eq!(c.greet(), hello);
    assert_eq!(c.ask("ping", json!({}))["result"], json!({}));
    assert_eq!(c.ask("tools/list", json!({}))["result"], tools);
    std::thread::sleep(Duration::from_millis(500));
    assert!(!p.at("projects").exists(), "an engine was started");
    c.call("list_projects", json!({}));
    assert!(p.at("projects").exists());
    assert_eq!(p.log().last().unwrap()["agent"], "claude-ai");
    assert!(c.notices.is_empty());
}

#[test]
fn an_idle_engine_goes_and_comes_back_and_every_edit_is_made_once() {
    let p = Place::new();
    let mut c = p.open(0.4);
    c.greet();
    c.call("create_project", json!({"project": "p"}));
    let first = p.pid();
    // The short-lived engine may already have stopped before tasklist reports its PID.
    until("the idle engine is gone", 10, || !alive(first));
    let title = |n: u64| json!({"project": "p", "titles": [{"text": format!("t{n}"), "at": 0}]});
    let add = |c: &mut Client, n: u64| {
        let r = c.ask("tools/call", json!({"name": "add_titles", "arguments": title(n)}));
        if let Some(error) = r.get("error") {
            assert!(error["message"].as_str().unwrap().contains("get_project"), "{r}");
            // A lost answer is uncertain: inspect the project before deciding whether to retry.
            let p = c.call("get_project", json!({"project": "p"}));
            if p["revision"].as_u64() == Some(n - 1) { c.call("add_titles", title(n)) } else { p }
        } else {
            serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap()
        }
    };
    assert_eq!(add(&mut c, 1)["revision"], 1);
    assert_ne!(p.pid(), first);
    // Calls that arrive just as the engine decides to go.
    let mut engines = std::collections::BTreeSet::new();
    for n in 2..40u64 {
        std::thread::sleep(Duration::from_millis(385 + n * 2));
        let r = add(&mut c, n);
        assert_eq!((r["revision"].as_u64(), r["titles"].as_array().unwrap().len() as u64), (Some(n), n));
        engines.insert(p.pid());
    }
    assert!(engines.len() > 3, "the engine never went: {engines:?}");
}

#[test]
fn an_update_under_a_running_relay_is_noticed_and_tidied_up() {
    let p = Place::new();
    let mut c = p.open(0.4);
    c.greet();
    c.ask("tools/list", json!({}));
    c.call("list_projects", json!({}));
    let old = p.engine().with_extension(if cfg!(windows) { "exe.old" } else { "old" });
    std::fs::rename(p.engine(), &old).unwrap();
    std::fs::copy(env!("CARGO_BIN_EXE_actioncut"), p.engine()).unwrap();
    touch(&p.engine());
    let pid = p.pid();
    until("the old engine is gone", 10, || !alive(pid));
    c.call("list_projects", json!({}));
    assert_eq!(c.notices, ["notifications/tools/list_changed"]);
    assert!(c.ask("tools/list", json!({}))["result"]["tools"].is_array());
    drop(c);
    if cfg!(windows) {
        p.open(0.4).greet();
        assert!(!old.exists());
    }
}

#[test]
fn a_missing_or_killed_engine_is_an_error_and_no_edit_is_repeated() {
    let p = Place::new();
    let mut c = p.open(30.0);
    c.greet();
    let file = p.video(12);
    c.call("create_project", json!({"project": "p", "preset": "uhd"}));
    c.call("add_clips", json!({"project": "p", "clips": [{"file": file}]}));
    let pid = p.pid().to_string();
    // Killed in the middle of a slow call.
    let kill = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(500));
        let (tool, args) = if cfg!(windows) { ("taskkill", vec!["/F", "/PID", &pid]) } else { ("kill", vec!["-9", &pid]) };
        assert!(Command::new(tool).args(args).output().unwrap().status.success());
    });
    let r = c.ask("tools/call", json!({"name": "measure", "arguments": {"project": "p", "count": 24}}));
    kill.join().unwrap();
    assert!(r["error"]["message"].as_str().unwrap().contains("get_project"), "{r}");
    assert_eq!(p.log().iter().filter(|e| e["tool"] == "measure").count(), 1, "asked twice");
    assert_eq!(c.call("get_project", json!({"project": "p"}))["revision"], 1);
}

#[test]
fn a_render_outlasts_the_idle_time_and_a_new_engine_knows_the_result() {
    let p = Place::new();
    let mut c = p.open(0.4);
    c.greet();
    p.slow_render(&mut c);
    let (pid, start) = (p.pid(), Instant::now());
    until("the render is done", 120, || p.record(1)["state"] == "finished");
    assert!(start.elapsed() > Duration::from_millis(1200), "too quick to prove anything: {:?}", start.elapsed());
    until("the engine is gone", 10, || !alive(pid));
    let r = c.call("render_status", json!({}));
    assert_eq!((&r["job"], &r["state"]), (&json!(1), &json!("finished")));
    assert!(std::fs::metadata(r["file"].as_str().unwrap()).unwrap().len() > 10_000);
}

#[test]
fn closing_the_app_leaves_a_finished_render_and_others_can_stop_one() {
    let p = Place::new();
    let mut c = p.open(30.0);
    c.greet();
    p.slow_render(&mut c);
    let pid = p.pid();
    drop(c);
    assert_eq!(p.record(1)["state"], "rendering");
    let mut other = p.open(30.0);
    other.greet();
    let r = other.call("render_status", json!({"job": 1}));
    assert_eq!(r["state"], "rendering", "{r}");
    until("the render is done", 120, || p.record(1)["state"] == "finished");
    assert!(Path::new(p.record(1)["file"].as_str().unwrap()).is_file());
    until("the engine is gone", 10, || !alive(pid));

    assert_eq!(other.call("render", json!({"project": "p", "quality": "final"}))["job"], 2);
    let mut third = p.open(30.0);
    third.greet();
    assert_eq!(third.call("cancel_render", json!({}))["state"], "stopping");
    until("the render has stopped", 20, || p.record(2)["state"] == "failed");
    assert_eq!(other.call("render_status", json!({"job": 2}))["error"], "cancelled");
}
