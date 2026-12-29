//! End to end with real FFmpeg files: is every frame the right one, and does sound stay with picture?

use actioncut::model::*;
use actioncut::render::{Encoder, Export, Renderer, export};
use actioncut::{audio, ff, look, media, plan};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64};

fn make(dir: &Path, name: &str, args: &[&str]) -> PathBuf {
    let out = dir.join(name);
    let mut c = ff::ffmpeg().unwrap();
    c.arg("-y").args(args).arg(&out);
    ff::run(c, "making a test file").unwrap();
    out
}

/// Frame n is a flat grey of level 40 + 2n, so a picture tells which source frame it is.
fn counter(dir: &Path, name: &str, fps: u32, seconds: u32) -> PathBuf {
    let src = format!("color=c=black:s=320x180:r={fps}:d={seconds},format=yuv420p,geq=lum='40+2*mod(N,100)':cb=128:cr=128");
    make(dir, name, &["-f", "lavfi", "-i", &src, "-c:v", "libx264", "-qp", "0", "-g", "25", "-pix_fmt", "yuv420p", "-color_range", "tv"])
}

fn clip(id: u32, file: &Path, start: f64, end: f64, speed: f64) -> Clip {
    serde_json::from_value(serde_json::json!({"id": id, "file": file, "start": start, "end": end, "speed": speed})).unwrap()
}

fn project(clips: Vec<Clip>, fps: u32) -> Project {
    let mut p = Project::new("t", 320, 180, (fps, 1));
    p.clips = clips;
    p
}

fn source_frame(r: &mut Renderer, n: i64) -> i64 {
    let px = r.frame(n).unwrap();
    let v = px[(90 * 320 + 160) * 3] as f64 / 65535.0 * 255.0;
    // The renderer expands video range to full range.
    // Grey levels were stored in video range and come back expanded.
    let raw = v / 255.0 * 219.0 + 16.0;
    ((raw - 40.0) / 2.0).round() as i64
}

#[test]
fn each_timeline_frame_shows_the_right_source_frame() {
    let dir = tempfile::tempdir().unwrap();
    let a = counter(dir.path(), "a.mp4", 30, 3);
    let fast = counter(dir.path(), "fast.mp4", 120, 3);
    let p = project(vec![clip(1, &a, 1.0, 2.0, 1.0), clip(2, &a, 0.0, 2.0, 2.0), clip(3, &fast, 0.0, 0.5, 0.25)], 30);
    assert_eq!(p.total_frames(), 30 + 30 + 60);
    let mut r = Renderer::new(&p, None, false).unwrap();
    let played: Vec<i64> = (0..120).map(|n| source_frame(&mut r, n)).collect();
    let want: Vec<i64> = (30..60).chain((0..30).map(|n| n * 2)).chain(0..60).collect();
    let wrong: Vec<_> = played.iter().zip(&want).enumerate().filter(|(_, (a, b))| (*a - *b).abs() > 0).collect();
    assert!(wrong.is_empty(), "(timeline frame, (shown, wanted)): {wrong:?}");
    // Jumping straight to a frame shows the same picture as playing up to it.
    for n in [100, 5, 45, 77] {
        assert_eq!(source_frame(&mut Renderer::new(&p, None, false).unwrap(), n), want[n as usize], "jump to {n}");
    }
}

#[test]
fn transitions_overlap_and_shorten_the_edit() {
    let f = Path::new("x.mp4");
    let mut p = project(vec![clip(1, f, 0.0, 2.0, 1.0), clip(2, f, 0.0, 1.0, 1.0), clip(3, f, 0.0, 2.0, 1.0)], 30);
    for c in &mut p.clips[1..] {
        c.transition = Some(Transition { kind: TransitionKind::Dissolve, duration: 0.8 });
    }
    let l: Vec<_> = p.layout().iter().map(|l| (l.start, l.len, l.overlap)).collect();
    // The third clip may only use what the second one's first transition left over.
    assert_eq!(l, [(0, 60, 0), (36, 30, 24), (60, 60, 6)]);
}

#[test]
fn an_export_never_truncates_another_jobs_files() {
    let dir = tempfile::tempdir().unwrap();
    let p = project(vec![clip(1, Path::new("unused.mp4"), 0.0, 1.0, 1.0)], 50);
    let output = dir.path().join("busy.mp4");
    let how = Export { draft: true, encoder: Encoder::X264 };
    for ext in ["sound.tmp", "part.mp4", "mp4"] {
        let taken = output.with_extension(ext);
        std::fs::write(&taken, b"already here").unwrap();
        assert!(export(&p, &how, &output, &AtomicI64::new(0), &AtomicBool::new(false)).is_err());
        assert_eq!(std::fs::read(&taken).unwrap(), b"already here");
        std::fs::remove_file(taken).unwrap();
        assert!(!output.with_extension("sound.tmp").exists());
    }
}

#[test]
fn two_creators_cannot_replace_each_others_project() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store { dir: dir.path().to_path_buf() };
    let start = std::sync::Barrier::new(2);
    let create = |fps| {
        let p = Project::new("same", 320, 180, (fps, 1));
        start.wait();
        store.create(&p).ok().map(|_| fps)
    };
    let winners = std::thread::scope(|s| {
        let one = s.spawn(|| create(25));
        let two = s.spawn(|| create(50));
        [one.join().unwrap(), two.join().unwrap()]
    });
    let rates: Vec<_> = winners.into_iter().flatten().collect();
    assert_eq!(rates, vec![store.load("same").unwrap().fps_num]);
}

#[test]
fn selected_export_resolution_preserves_orientation_and_project_size() {
    assert_eq!(actioncut::render::output_size(1920, 1080, 720).unwrap(), (1280, 720));
    assert_eq!(actioncut::render::output_size(720, 1280, 1080).unwrap(), (1080, 1920));
    assert_eq!(actioncut::render::output_size(1920, 1080, 2160).unwrap(), (3840, 2160));
    assert!(actioncut::render::output_size(1920, 1080, 999).is_err());
    let dir = tempfile::tempdir().unwrap();
    let source = counter(dir.path(), "source.mp4", 30, 1);
    let original = project(vec![clip(1, &source, 0.0, 0.1, 1.0)], 30);
    let mut output = original.clone();
    (output.width, output.height) = actioncut::render::output_size(output.width, output.height, 720).unwrap();
    let file = dir.path().join("720p.mp4");
    export(&output, &Export { draft: false, encoder: Encoder::X264 }, &file, &AtomicI64::new(0), &AtomicBool::new(false)).unwrap();
    let info = media::probe(&file).unwrap();
    assert_eq!((info.width, info.height), (1280, 720));
    assert_eq!((original.width, original.height), (320, 180));
}

#[test]
fn split_plays_the_same_and_undo_restores() {
    let dir = tempfile::tempdir().unwrap();
    let a = counter(dir.path(), "a.mp4", 30, 3);
    let store = Store { dir: dir.path().to_path_buf() };
    let mut p = project(vec![clip(1, &a, 0.5, 2.5, 1.0)], 30);
    p.next_id = 2;
    store.create(&p).unwrap();
    let before = p.clone();
    (p, _) = store.change("t", |p| p.split(0.7)).unwrap();
    assert_eq!((p.clips.len(), p.total_frames()), (2, 60));
    let (mut x, mut y) = (Renderer::new(&before, None, false).unwrap(), Renderer::new(&p, None, false).unwrap());
    for n in 0..60 {
        assert_eq!(source_frame(&mut x, n), source_frame(&mut y, n), "frame {n}");
    }
    assert_eq!(store.undo("t").unwrap(), before);
    assert_eq!(store.load("t").unwrap(), before);
    assert!(store.undo("t").is_err());
    assert_eq!(store.redo("t").unwrap(), p);
    assert!(store.redo("t").is_err());
    // Undo, then a new edit: the undone version is gone.
    store.undo("t").unwrap();
    store.change("t", |p| Ok(p.clips[0].mute = true)).unwrap();
    assert!(store.redo("t").is_err());
    assert!(store.change("t", |_| anyhow::bail!("no") as anyhow::Result<()>).is_err());
    assert_eq!(store.load("t").unwrap().revision, 1);
    assert_eq!(store.undo("t").unwrap(), before);
}

#[test]
fn sound_lands_where_the_picture_does() {
    let dir = tempfile::tempdir().unwrap();
    // White flash and beep together at 2.0 s.
    let src = "color=c=black:s=320x180:r=30:d=4,drawbox=c=white:t=fill:enable='between(n,60,62)'";
    let beep = "sine=f=1000:d=4:r=48000,volume='if(between(t,2,2.1),1,0)':eval=frame";
    let a = make(dir.path(), "sync.mp4", &["-f", "lavfi", "-i", src, "-f", "lavfi", "-i", beep, "-c:v", "libx264", "-pix_fmt", "yuv420p", "-c:a", "aac"]);
    let mut p = project(vec![clip(1, &a, 1.0, 3.0, 1.0), clip(2, &a, 1.5, 3.5, 1.0)], 30);
    p.target_lufs = None;
    let out = dir.path().join("out.mp4");
    export(&p, &Export { draft: false, encoder: Encoder::X264 }, &out, &AtomicI64::new(0), &AtomicBool::new(false)).unwrap();
    let done = media::probe(&out).unwrap();
    assert!((done.duration - 4.0).abs() < 0.03, "{}", done.duration);
    // Beeps belong at 1.0 s and at 2.0 + 0.5 s.
    let pcm = audio::decode(&out, 0.0, 4.0, 1.0).unwrap();
    for want in [1.0, 2.5] {
        let from = ((want - 0.3) * 48000.0) as usize;
        let first = (from..).find(|i| pcm[i * 2].abs() > 0.02).unwrap() as f64 / 48000.0;
        assert!((first - want).abs() < 0.03, "beep at {first}, wanted {want}");
        let mut c = project(vec![clip(1, &out, 0.0, 4.0, 1.0)], 30);
        c.target_lufs = None;
        let mut r = Renderer::new(&c, None, false).unwrap();
        let n = (want * 30.0) as i64;
        assert!(r.frame(n - 1).unwrap()[48000] < 9000 && r.frame(n).unwrap()[48000] > 50000, "flash at {want}");
    }
    let left: Vec<_> = std::fs::read_dir(dir.path()).unwrap().flatten().filter(|e| e.file_name().to_string_lossy().contains("tmp")).collect();
    assert!(left.is_empty());
}

#[test]
fn analysis_finds_cuts_and_the_busy_part() {
    let dir = tempfile::tempdir().unwrap();
    let graph = "color=c=0x204060:s=320x180:r=30:d=12[a];testsrc2=s=320x180:r=30:d=5[b];color=c=0x806020:s=320x180:r=30:d=6[c];[a][b][c]concat=n=3:v=1";
    let a = make(dir.path(), "cuts.mp4", &["-filter_complex", graph, "-c:v", "libx264", "-pix_fmt", "yuv420p"]);
    let r = look::analyze(&media::probe(&a).unwrap(), 0.0, 23.0).unwrap();
    assert_eq!(r.cuts.iter().map(|c| c.round() as i64).collect::<Vec<_>>(), [12, 17]);
    assert!((r.highlights[0].start - 12.0).abs() <= 1.0, "{}", r.highlights[0].start);
}

#[test]
fn srt_is_read_with_windows_line_ends() {
    let c = parse_srt("\u{feff}1\r\n00:00:01,500 --> 00:00:02,000\r\nXin chào\r\nbạn\r\n\r\n2\r\n01:00:00,000 --> 01:00:01,000\r\nHết\r\n").unwrap();
    assert_eq!((c.len(), c[0].start, c[0].text.as_str(), c[1].start), (2, 1.5, "Xin chào\nbạn", 3600.0));
}

#[test]
fn preloaded_cut_matches_sequential_frames_even_after_a_skipped_frame() {
    let dir = tempfile::tempdir().unwrap();
    let a = counter(dir.path(), "cut.mp4", 50, 3);
    let mut p = project(vec![clip(1, &a, 0.0, 1.0, 1.0), clip(2, &a, 1.0, 2.0, 1.0)], 50);
    p.clips[1].color.exposure = 0.4;
    p.clips[1].zoom_end = 1.2;
    let mut preview = Renderer::new(&p, Some(540), true).unwrap();
    let mut sequential = Renderer::new(&p, Some(540), false).unwrap();
    preview.look_ahead(45, 150);
    for n in 49..56 {
        let expected = sequential.frame(n).unwrap();
        if n != 50 {
            assert!(preview.frame(n).unwrap() == expected, "frame {n}");
        }
    }
}

#[test]
fn an_updated_renderer_shows_what_a_new_one_would() {
    let dir = tempfile::tempdir().unwrap();
    let a = counter(dir.path(), "a.mp4", 30, 3);
    let mut p = project(vec![clip(1, &a, 0.0, 1.0, 1.0), clip(2, &a, 1.0, 2.0, 1.0)], 30);
    let mut r = Renderer::new(&p, None, false).unwrap();
    r.frame(10).unwrap();
    let changes: [fn(&mut Project); 7] = [
        |p| p.clips[0].color.exposure = 1.0,
        |p| p.clips[0].start = 0.2,
        |p| p.clips[0].zoom = 1.5,
        |p| p.clips.swap(0, 1),
        |p| p.clips[0].color = Color::default(),
        |p| p.clips[0].look = ColorLook::Cinematic,
        |p| p.clips[0].look_strength = 0.4,
    ];
    for (i, change) in changes.iter().enumerate() {
        change(&mut p);
        r.update(&p).unwrap();
        assert!(r.frame(10).unwrap() == Renderer::new(&p, None, false).unwrap().frame(10).unwrap(), "change {i}");
    }
}

#[test]
fn a_plan_becomes_a_project_that_exports_or_nothing_at_all() {
    let dir = tempfile::tempdir().unwrap();
    let a = counter(dir.path(), "a.mp4", 30, 3);
    let song = make(dir.path(), "song.wav", &["-f", "lavfi", "-i", "sine=d=2"]);
    let store = Store { dir: dir.path().join("projects") };
    let library = [a.clone(), song.clone()];
    let elsewhere = dir.path().join("plans");
    let read = |v: serde_json::Value| plan::read(&v.to_string(), "từ file", &|f| plan::find(&elsewhere, &library, f));
    let good = serde_json::json!({
        "clips": [
            {"file": "/mnt/data/A.MP4", "start": 0.5, "end": 1.5, "look": "warm", "zoom": 1.2},
            {"file": a, "end": 2, "speed": 2, "color": {"exposure": 0.3}, "transition": {"kind": "wipe", "duration": 0.2}, "lut": null}
        ],
        "overlays": [{"at": 0.2, "rect": [0.5, 0, 0.5, 0.5], "clip": {"file": "a.mp4", "end": 0.5, "mute": true}}],
        "titles": [{"text": "Xin chào", "at": 0.1, "duration": 1}],
        "music": [{"file": "song.wav", "duck_db": 6}],
        "subtitles": [{"start": 0, "end": 1, "text": "phụ đề"}]
    });
    let p = plan::create(&store, read(good.clone()).unwrap()).unwrap();
    assert_eq!((p.name.as_str(), p.width, p.height, p.fps_num, p.total_frames()), ("từ file", 320, 180, 50, 90));
    let mut explicit = good.clone();
    explicit["fps"] = 30.into();
    let original = read(explicit).unwrap();
    assert_eq!((original.fps_num, original.total_frames()), (30, 54));
    assert_eq!((p.clips[0].zoom_end, p.clips[1].color.exposure, p.clips[1].color.contrast), (1.2, 0.3, 1.0));
    let mut ids: Vec<u32> = p.clips.iter().map(|c| c.id).chain([p.overlays[0].clip.id, p.titles[0].id, p.music[0].id]).collect();
    ids.dedup();
    assert_eq!((ids.len(), p.next_id), (5, 6));
    let out = dir.path().join("out.mp4");
    export(&p, &Export { draft: true, encoder: Encoder::X264 }, &out, &AtomicI64::new(0), &AtomicBool::new(false)).unwrap();
    // The same plan again does not replace the first, and a saved project is itself a plan.
    assert_eq!(plan::create(&store, read(good.clone()).unwrap()).unwrap().name, "từ file 2");
    assert_eq!(read(serde_json::to_value(&p).unwrap()).unwrap(), p);

    // Every mistake is named, together.
    let mut bad = good.clone();
    bad["clips"][0]["sped"] = 2.into();
    bad["clips"][0]["look"] = "sunny".into();
    bad["clips"][1]["end"] = 9.into();
    bad["clips"][1]["color"]["exposure"] = "bright".into();
    bad["music"][0]["file"] = "none.mp3".into();
    bad["titles"][0]["color"] = "red".into();
    let e = read(bad).unwrap_err().to_string();
    for part in ["6 lỗi", "clip 1 > sped", "clip 1 > look", "clip 2: end", "clip 2 > color > exposure", "nhạc 1 > file", "chữ 1: màu"] {
        assert!(e.contains(part), "{part} is missing from: {e}");
    }
    let mut late = good;
    late["titles"][0]["at"] = 5.into();
    assert!(read(late).unwrap_err().to_string().contains("chỉ dài 1.8 giây"));
    assert!(plan::read("{\"clips\": [,]}", "x", &|_| unreachable!()).unwrap_err().to_string().contains("dòng 1"));
    assert_eq!(store.list().len(), 2);
}

/// The example in the guide must be one that ActionCut takes.
#[test]
fn the_example_in_the_plan_guide_is_right() {
    let dir = tempfile::tempdir().unwrap();
    let video = make(dir.path(), "v.mp4", &["-f", "lavfi", "-i", "color=s=64x36:r=10:d=20", "-c:v", "libx264", "-pix_fmt", "yuv420p"]);
    let song = make(dir.path(), "s.wav", &["-f", "lavfi", "-i", "sine=d=1"]);
    let json = plan::GUIDE.split("```json").nth(1).unwrap().split("```").next().unwrap();
    let p = plan::read(json, "", &|f| Ok(if f.ends_with(".mp3") { song.clone() } else { video.clone() })).unwrap();
    assert_eq!((p.name.as_str(), p.clips.len(), p.titles.len(), p.music.len()), ("Chuyến đi Đà Lạt", 2, 1, 1));
    assert_eq!(p.fps(), 50.0);
    assert_eq!((p.clips[0].look_strength, p.clips[1].look_strength), (0.4, 0.8));
    assert!(p.clips.iter().all(|c| c.look == actioncut::looks::ColorLook::Cinematic2));
}

/// The text a person edits in the window says all there is, and takes the place of the old plan only.
#[test]
fn a_plan_can_be_written_out_changed_and_put_back() {
    let dir = tempfile::tempdir().unwrap();
    counter(dir.path(), "a.mp4", 30, 3);
    let read = |s: &str| plan::read(s, "x", &|f| plan::find(dir.path(), &[], f));
    let one = read(
        r##"{"clips": [
            {"file": "a.mp4", "start": 0.5, "end": 1.5, "look": "warm", "zoom": 1.2, "zoom_end": 1, "color": {"exposure": 0.15, "tint": -0.03}},
            {"file": "a.mp4", "end": 2, "speed": 0.7, "transition": {"kind": "wipe", "duration": 0.2}, "curves": {"all": [[0, 0], [0.25, 0.22], [1, 1]]}}],
          "target_lufs": null, "fps": 23.976,
          "overlays": [{"at": 0.2, "rect": [0.5, 0, 0.5, 0.5], "clip": {"file": "a.mp4", "end": 0.5, "mute": true}}],
          "titles": [{"text": "Xin \"chào\"", "at": 0.1, "color": "#ff0000"}], "subtitles": [{"start": 0, "end": 1, "text": "phụ đề"}]}"##,
    )
    .unwrap();
    let text = plan::to_text(&one);
    assert_eq!(read(&text).unwrap(), one, "{text}");

    let mut p = Project::new("p", 1920, 1080, (30, 1));
    let (first, second) = (plan::add(&mut p, "1.json", one.clone()), plan::add(&mut p, "2.json", one));
    let shown = |p: &Project, id| plan::to_text(&plan::version(p, id).unwrap());
    let changed = read(&text.replace("0.15", "0.4")).unwrap();
    for id in [first, second] {
        let other = if id == first { second } else { first };
        let before = shown(&p, other);
        plan::replace(&mut p, id, changed.clone()).unwrap();
        assert_eq!((shown(&p, id), shown(&p, other)), (plan::to_text(&changed), before));
        assert_eq!(p.clips[0].color.exposure, 0.4);
    }
    assert_eq!(p.plans.iter().map(|x| (x.id, x.used)).collect::<Vec<_>>(), [(first, true), (second, false)]);
}
