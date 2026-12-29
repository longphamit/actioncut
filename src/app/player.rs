//! Showing frames and playing the edit. One thread makes pictures, the sound card keeps the time.

use crate::audio;
use crate::model::Project;
use crate::render::Renderer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use eframe::egui;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub struct Picture {
    pub frame: i64,
    pub image: egui::ColorImage,
}

/// Playing time in seconds. The sound callback moves it on; without a sound device the wall clock does.
struct Clock {
    from: f64,
    started: Instant,
    has_sound: AtomicBool,
    heard: AtomicU64,
}

impl Clock {
    fn now(&self) -> f64 {
        if self.has_sound.load(Ordering::Relaxed) {
            f64::from_bits(self.heard.load(Ordering::Relaxed))
        } else {
            self.from + self.started.elapsed().as_secs_f64()
        }
    }
}

enum Order {
    Project(Arc<Project>),
    /// Another version to show in the left part of the picture, up to this share of its width.
    Beside(Option<Box<Project>>, f32),
    Show(i64),
    Play(Arc<Clock>),
    Stop,
}

#[derive(Default)]
struct Board {
    picture: Mutex<Option<Picture>>,
    error: Mutex<Option<String>>,
    playing: AtomicBool,
}

type Mixed = Arc<Vec<f32>>;

pub struct Player {
    orders: Sender<Order>,
    board: Arc<Board>,
    project: Option<Arc<Project>>,
    /// What the current sound depends on, and when it last changed.
    key: String,
    changed: Instant,
    mixed: Option<(String, Mixed)>,
    mixing: Option<Receiver<(String, Result<Vec<f32>, String>)>>,
    /// Start here as soon as the sound is ready.
    waiting: Option<i64>,
    stream: Option<cpal::Stream>,
    ctx: egui::Context,
}

fn sound_key(p: &Project) -> String {
    let clip = |c: &crate::model::Clip| {
        format!("{:?}", (&c.file, c.start, c.end, c.speed, c.volume_db, c.mute, c.fade_in, c.fade_out, c.transition.map(|t| t.duration)))
    };
    let main: Vec<String> = p.clips.iter().map(clip).collect();
    let over: Vec<String> = p.overlays.iter().map(|o| format!("{}{}", o.at, clip(&o.clip))).collect();
    format!("{main:?}{over:?}{:?}{:?}{}", p.music, p.target_lufs, p.fps())
}

impl Player {
    pub fn new(ctx: &egui::Context) -> Self {
        let (orders, inbox) = channel();
        let board = Arc::new(Board::default());
        let (b, c) = (board.clone(), ctx.clone());
        std::thread::spawn(move || paint(inbox, b, c));
        Player {
            orders,
            board,
            project: None,
            key: String::new(),
            changed: Instant::now(),
            mixed: None,
            mixing: None,
            waiting: None,
            stream: None,
            ctx: ctx.clone(),
        }
    }

    pub fn context(&self) -> &egui::Context {
        &self.ctx
    }

    pub fn set_project(&mut self, p: &Project, frame: i64) {
        let key = sound_key(p);
        if key != self.key {
            self.stop();
            self.key = key;
            self.changed = Instant::now();
        }
        let timeline = Arc::new(p.active_timeline());
        self.project = Some(timeline.clone());
        let _ = self.orders.send(Order::Project(timeline));
        if !self.playing() {
            self.show(frame);
        }
    }

    /// Shows `before` left of `split`, 0 to 1, and the project right of it.
    pub fn beside(&self, before: Option<Project>, split: f32) {
        let _ = self.orders.send(Order::Beside(before.map(Box::new), split));
    }

    pub fn show(&self, frame: i64) {
        let _ = self.orders.send(Order::Show(frame));
    }

    pub fn picture(&self) -> Option<Picture> {
        self.board.picture.lock().unwrap().take()
    }

    pub fn error(&self) -> Option<String> {
        self.board.error.lock().unwrap().take()
    }

    pub fn playing(&self) -> bool {
        self.board.playing.load(Ordering::Relaxed)
    }

    pub fn preparing(&self) -> bool {
        self.waiting.is_some()
    }

    pub fn stop(&mut self) {
        self.waiting = None;
        self.stream = None;
        self.board.playing.store(false, Ordering::Relaxed);
        let _ = self.orders.send(Order::Stop);
    }

    pub fn play(&mut self, from: i64) {
        self.stop();
        self.waiting = Some(from);
        self.tick();
    }

    /// Call on every repaint: collects a finished mix, prepares the next one, starts what is waiting.
    pub fn tick(&mut self) {
        if let Some(r) = &self.mixing
            && let Ok((key, result)) = r.try_recv()
        {
            self.mixing = None;
            match result {
                Ok(m) => self.mixed = Some((key, Arc::new(m))),
                Err(e) => {
                    *self.board.error.lock().unwrap() = Some(e);
                    // Play silently rather than not at all.
                    self.mixed = Some((key, Arc::new(Vec::new())));
                }
            }
        }
        if !self.playing() {
            self.stream = None;
        }
        let Some(p) = self.project.as_ref().filter(|p| !p.clips.is_empty()) else {
            self.waiting = None;
            return;
        };
        let ready = self.mixed.as_ref().filter(|m| m.0 == self.key).map(|m| m.1.clone());
        match ready {
            Some(sound) => {
                if let Some(from) = self.waiting.take() {
                    let from = p.seconds(from);
                    let clock = Arc::new(Clock {
                        from,
                        started: Instant::now(),
                        has_sound: AtomicBool::new(false),
                        heard: AtomicU64::new(from.to_bits()),
                    });
                    self.stream = speak(sound, clock.clone()).ok();
                    self.board.playing.store(true, Ordering::Relaxed);
                    let _ = self.orders.send(Order::Play(clock));
                }
            }
            // Mix ahead of time once edits pause, so Play starts at once.
            None if self.mixing.is_none() && (self.waiting.is_some() || self.changed.elapsed() > Duration::from_millis(900)) => {
                let (send, receive) = channel();
                let (p, key, ctx) = (p.clone(), self.key.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    let r = audio::playback_samples(&p).map_err(|e| format!("{e:#}"));
                    let _ = send.send((key, r));
                    ctx.request_repaint();
                });
                self.mixing = Some(receive);
            }
            None => self.ctx.request_repaint_after(Duration::from_millis(300)),
        }
    }
}

fn speak(sound: Mixed, clock: Arc<Clock>) -> anyhow::Result<cpal::Stream> {
    use cpal::SampleFormat as F;
    if sound.is_empty() {
        anyhow::bail!("silent");
    }
    let device = cpal::default_host().default_output_device().ok_or_else(|| anyhow::anyhow!("no sound device"))?;
    let config = device.default_output_config()?;
    let stream = match config.sample_format() {
        F::F32 => stream::<f32>(&device, config.into(), sound, clock.clone())?,
        F::I16 => stream::<i16>(&device, config.into(), sound, clock.clone())?,
        F::I32 => stream::<i32>(&device, config.into(), sound, clock.clone())?,
        F::U16 => stream::<u16>(&device, config.into(), sound, clock.clone())?,
        F::U8 => stream::<u8>(&device, config.into(), sound, clock.clone())?,
        f => anyhow::bail!("sound format {f} is not supported"),
    };
    clock.has_sound.store(true, Ordering::Relaxed);
    if let Err(e) = stream.play() {
        clock.has_sound.store(false, Ordering::Relaxed);
        return Err(e.into());
    }
    Ok(stream)
}

fn stream<T: cpal::SizedSample + cpal::FromSample<f32>>(
    device: &cpal::Device,
    config: cpal::StreamConfig,
    sound: Mixed,
    clock: Arc<Clock>,
) -> anyhow::Result<cpal::Stream> {
    let channels = config.channels as usize;
    let step = audio::RATE as f64 / config.sample_rate as f64;
    let mut at = clock.from * audio::RATE as f64;
    let fail = clock.clone();
    let fill = move |out: &mut [T], _: &cpal::OutputCallbackInfo| {
        clock.heard.store((at / audio::RATE as f64).to_bits(), Ordering::Relaxed);
        for frame in out.chunks_mut(channels) {
            let (i, f) = (at as usize, at.fract() as f32);
            let one = |c: usize| {
                let v = |n: usize| sound.get(n * 2 + c).copied().unwrap_or(0.0);
                v(i) + (v(i + 1) - v(i)) * f
            };
            let (l, r) = (one(0), one(1));
            for (c, s) in frame.iter_mut().enumerate() {
                *s = T::from_sample(match c {
                    _ if channels == 1 => (l + r) / 2.0,
                    0 => l,
                    1 => r,
                    _ => 0.0,
                });
            }
            at += step;
        }
    };
    let broken = move |e: cpal::Error| {
        // An unplugged device must not freeze the picture; keep the last known time going.
        if matches!(e.kind(), cpal::ErrorKind::DeviceNotAvailable | cpal::ErrorKind::StreamInvalidated) {
            fail.has_sound.store(false, Ordering::Relaxed);
        }
    };
    Ok(device.build_output_stream(config, fill, broken, None)?)
}

/// How early the next clips are opened: a slow computer needs a second or more for one.
fn ahead(p: &Project) -> i64 {
    p.frames(3.0)
}

fn paint(inbox: Receiver<Order>, board: Arc<Board>, ctx: egui::Context) {
    let mut renderer: Option<Renderer> = None;
    let mut project: Option<Arc<Project>> = None;
    let mut beside: (Option<Box<Project>>, f32) = (None, 0.0);
    let mut second: Option<Renderer> = None;
    let mut clock: Option<Arc<Clock>> = None;
    let mut last = -1;
    // The frame shown while nothing plays, until what follows it has been made ready.
    let mut resting: Option<i64> = None;
    loop {
        let mut show = None;
        let mut orders: Vec<Order> = inbox.try_iter().collect();
        if orders.is_empty() && clock.is_none() {
            let next = match resting {
                Some(_) => inbox.recv_timeout(Duration::from_millis(400)),
                None => inbox.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match next {
                Ok(o) => orders.push(o),
                Err(RecvTimeoutError::Disconnected) => return, // the window is closed
                Err(RecvTimeoutError::Timeout) => {
                    if let (Some(n), Some(r), Some(p)) = (resting.take(), &mut renderer, &project) {
                        r.look_ahead(n, ahead(p));
                    }
                    continue;
                }
            }
            orders.extend(inbox.try_iter());
        }
        // Only the newest project and frame matter: a slider sends many.
        let mut changed = false;
        for o in orders {
            match o {
                Order::Project(p) => {
                    project = Some(p);
                    changed = true;
                }
                Order::Beside(p, split) => {
                    if p != beside.0 {
                        second = None;
                    }
                    beside = (p, split);
                    last = -1;
                }
                Order::Show(n) => show = Some(n),
                Order::Play(c) => (clock, last) = (Some(c), -1),
                Order::Stop => clock = None,
            }
        }
        let result = (|| -> anyhow::Result<()> {
            let Some(p) = &project else { return Ok(()) };
            if p.clips.is_empty() {
                renderer = None;
                return Ok(());
            }
            if changed || renderer.is_none() {
                match &mut renderer {
                    Some(r) if r.is_same_shape(p) => r.update(p)?,
                    _ => renderer = Some(Renderer::new(p, Some(540), true)?),
                }
                last = -1;
            }
            let Some(r) = &mut renderer else { return Ok(()) };
            let total = r.total();
            let mut put = |n: i64| -> anyhow::Result<()> {
                let mut px = r.frame(n)?;
                if let (Some(b), split) = (&beside.0, beside.1) {
                    if second.is_none() {
                        second = Some(Renderer::new(b, Some(540), true)?);
                    }
                    let s = second.as_mut().unwrap();
                    let left = ((r.w as f32 * split) as usize).min(r.w) * 3;
                    if (s.w, s.h) == (r.w, r.h) && left > 0 && n < s.total() {
                        let old = s.frame(n)?;
                        for (to, from) in px.chunks_mut(r.w * 3).zip(old.chunks(r.w * 3)) {
                            to[..left].copy_from_slice(&from[..left]);
                        }
                    }
                }
                // Convert once on the producer thread. The UI only uploads the finished texture.
                let pixels = px.as_chunks::<3>().0.iter().map(|rgb| {
                    let [r, g, b] = rgb.map(|v| ((v as u32 + 128) / 257) as u8);
                    egui::Color32::from_rgb(r, g, b)
                }).collect();
                let image = egui::ColorImage::new([r.w, r.h], pixels);
                *board.picture.lock().unwrap() = Some(Picture { frame: n, image });
                ctx.request_repaint();
                Ok(())
            };
            if let Some(c) = &clock {
                let n = (c.now() * p.fps()).floor() as i64;
                if n >= total {
                    clock = None;
                    board.playing.store(false, Ordering::Relaxed);
                    put(total - 1)?;
                } else if n != last {
                    last = n;
                    put(n)?;
                    r.look_ahead(n, ahead(p));
                    if let Some(s) = second.as_mut().filter(|_| beside.0.is_some()) {
                        s.look_ahead(n, ahead(p));
                    }
                } else {
                    std::thread::sleep(Duration::from_millis(3));
                }
            } else if let Some(n) = show {
                put(n)?;
                resting = Some(n);
            }
            Ok(())
        })();
        if let Err(e) = result {
            clock = None;
            renderer = None;
            second = None;
            board.playing.store(false, Ordering::Relaxed);
            *board.error.lock().unwrap() = Some(format!("{e:#}"));
            ctx.request_repaint();
        }
    }
}
