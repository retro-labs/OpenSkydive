// SPDX-License-Identifier: GPL-3.0-only

//! A scripted platform for offline tests. It never touches the screen, microphone or input.

use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};

use openskydive_core::{DesktopAction, Failure};

use crate::{
    BoxFuture, Frame, Heard, Input, Performed, Permissions, Platform, Point, Pointer, Recognizer, Rect, Sink, Sound,
    Speech, Tap, Target,
};

/// What the next sample returns.
#[derive(Clone)]
pub struct Spot {
    pub point: Point,
    pub region: Rect,
    pub description: String,
    pub jpeg: Result<Vec<u8>, Failure>,
    pub outcome: Result<Performed, Failure>,
    pub checked: Arc<std::sync::atomic::AtomicBool>,
    pub field: Option<Arc<Mutex<String>>>,
}

impl Default for Spot {
    fn default() -> Self {
        Self {
            point: Point { x: 90.0, y: 60.0 },
            region: Rect {
                x: 0.0,
                y: 0.0,
                width: 520.0,
                height: 300.0,
            },
            description: "Offline control".into(),
            jpeg: Ok(vec![0xFF, 0xD8, 0xFF, 0xD9]),
            outcome: Ok(Performed::Observed),
            checked: Default::default(),
            field: None,
        }
    }
}

/// One row in an offline window; its `Spot` models the result of native revalidation.
pub struct Node {
    pub name: String,
    pub role: String,
    pub depth: usize,
    pub bounds: Rect,
    pub actions: Vec<DesktopAction>,
    pub spot: Spot,
}

pub struct Fake {
    pub spot: Mutex<Result<Spot, Failure>>,
    pub controls: Mutex<Vec<Node>>,
    pub window_id: AtomicU64,
    pub last_window_at: Mutex<Option<Point>>,
    pub activity: AtomicU64,
    pub words: Mutex<Result<String, Failure>>,
    pub microphone: Mutex<Result<(), Failure>>,
    pub speaker: Arc<Mutex<Speaker>>,
    /// The system is asking the user for the microphone and gets no answer: a start never
    /// finishes.
    pub asking: AtomicBool,
    /// What the next look at the display returns.
    pub frame: Mutex<Result<Frame, Failure>>,
    pub video: AtomicBool,
    pub streams: Mutex<Vec<crate::VideoSink>>,
    pub screen_capture: AtomicBool,
    pub accessibility: AtomicBool,
    wheeled: AtomicI64,
    desk: Arc<Desk>,
    sink: Arc<Mutex<Option<Sink>>>,
    tap: Arc<Mutex<Option<(u32, Tap)>>>,
}

/// What sampled targets share with the test after they were handed to the engine.
struct Desk {
    inputs: Mutex<Vec<String>>,
    pending: Mutex<Option<mpsc::Receiver<()>>>,
    sampled: Mutex<Vec<Option<Point>>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            spot: Mutex::new(Ok(Spot::default())),
            controls: Mutex::default(),
            window_id: AtomicU64::new(1),
            last_window_at: Mutex::default(),
            activity: AtomicU64::new(0),
            words: Mutex::new(Ok("TOTAL 12345".into())),
            microphone: Mutex::new(Ok(())),
            speaker: Arc::default(),
            asking: AtomicBool::new(false),
            video: AtomicBool::new(false),
            streams: Mutex::default(),
            frame: Mutex::new(Ok(Frame {
                jpeg: vec![0xFF, 0xD8, 0x01, 0xFF, 0xD9],
                screen: crate::Screen {
                    id: 1,
                    area: Rect {
                        x: 0.0,
                        y: 0.0,
                        width: 2000.0,
                        height: 1000.0,
                    },
                },
            })),
            screen_capture: AtomicBool::new(true),
            accessibility: AtomicBool::new(true),
            desk: Arc::new(Desk {
                inputs: Mutex::default(),
                pending: Mutex::default(),
                sampled: Mutex::default(),
            }),
            wheeled: AtomicI64::new(0),
            sink: Arc::default(),
            tap: Arc::default(),
        }
    }
}

impl Fake {
    pub fn platform(self: &Arc<Self>) -> Platform {
        Platform {
            pointer: self.clone(),
            recognizer: self.clone(),
            speech: self.clone(),
            output: self.clone(),
            permissions: self.clone(),
        }
    }

    /// Hold the next committed input's result until the sender is dropped.
    pub fn hold_result(&self) -> mpsc::Sender<()> {
        let (tx, rx) = mpsc::channel();
        *self.desk.pending.lock().unwrap() = Some(rx);
        tx
    }

    /// Input actions that reached the platform, as `click`, `type:<text>`, `scrollUp` or `scrollDown`.
    pub fn inputs(&self) -> Vec<String> {
        self.desk.inputs.lock().unwrap().clone()
    }

    /// How far the wheel has turned in all, in pixels. Positive is towards the end.
    pub fn wheeled(&self) -> i64 {
        self.wheeled.load(Ordering::Relaxed)
    }

    /// Where each sample was taken: `None` under the pointer, otherwise at the given place.
    pub fn sampled(&self) -> Vec<Option<Point>> {
        self.desk.sampled.lock().unwrap().clone()
    }

    /// Whether dictation holds the microphone.
    pub fn listening(&self) -> bool {
        self.sink.lock().unwrap().is_some()
    }

    /// The rate a recording asked for, while one holds the microphone.
    pub fn recording(&self) -> Option<u32> {
        self.tap.lock().unwrap().as_ref().map(|(rate, _)| *rate)
    }

    /// Delivers sound to a recording. Returns false when nothing records.
    pub fn sound(&self, sound: Sound) -> bool {
        match &*self.tap.lock().unwrap() {
            Some((_, tap)) => {
                tap(sound);
                true
            }
            None => false,
        }
    }

    /// Delivers a transcript or the end of recognition. Returns false when nothing listens.
    pub fn hear(&self, heard: Heard) -> bool {
        match &*self.sink.lock().unwrap() {
            Some(sink) => {
                sink(heard);
                true
            }
            None => false,
        }
    }
}

struct FakeTarget {
    spot: Spot,
    desk: Arc<Desk>,
}

impl Pointer for Fake {
    fn stream(
        &self,
        _: crate::Screen,
        _: u32,
        sink: crate::VideoSink,
    ) -> BoxFuture<'static, Result<crate::VideoStream, Failure>> {
        if !self.video.load(Ordering::Relaxed) {
            return Box::pin(async { Err("离线视频未开启".into()) });
        }
        self.streams.lock().unwrap().push(sink);
        Box::pin(async { Ok(Box::new(()) as crate::VideoStream) })
    }
    fn activity(&self) -> Result<u64, Failure> {
        Ok(self.activity.load(Ordering::Relaxed))
    }

    fn screen(&self) -> Result<crate::Screen, Failure> {
        self.frame
            .lock()
            .unwrap()
            .as_ref()
            .map(|frame| frame.screen)
            .map_err(Clone::clone)
    }

    fn position(&self) -> Result<Point, Failure> {
        self.spot
            .lock()
            .unwrap()
            .as_ref()
            .map(|spot| spot.point)
            .map_err(Clone::clone)
    }

    fn window(&self, at: Point) -> Result<crate::WindowTree, Failure> {
        *self.last_window_at.lock().unwrap() = Some(at);
        let controls = self
            .controls
            .lock()
            .unwrap()
            .iter()
            .map(|node| crate::Control {
                checked: (node.role == "复选框").then(|| node.spot.checked.load(Ordering::Relaxed)),
                selection: matches!(node.role.as_str(), "复选框" | "单选按钮"),
                name: node.name.clone(),
                role: node.role.clone(),
                depth: node.depth,
                bounds: node.bounds,
                actions: node.actions.clone(),
                target: Box::new(FakeTarget {
                    spot: node.spot.clone(),
                    desk: self.desk.clone(),
                }),
            })
            .collect();
        Ok(crate::WindowTree {
            scope: Some(self.window_id.load(Ordering::Relaxed)),
            title: "离线窗口".into(),
            controls,
            truncated: false,
        })
    }
    fn sample(&self, at: Option<Point>) -> Result<Box<dyn Target>, Failure> {
        let mut spot = self.spot.lock().unwrap().clone()?;
        self.desk.sampled.lock().unwrap().push(at);
        if let Some(at) = at {
            spot.point = at;
        }
        Ok(Box::new(FakeTarget {
            spot,
            desk: self.desk.clone(),
        }))
    }

    fn wheel(&self, pixels: i32) -> Result<(), Failure> {
        self.wheeled.fetch_add(i64::from(pixels), Ordering::Relaxed);
        Ok(())
    }

    fn look(&self, _edge: u32) -> BoxFuture<'static, Result<Frame, Failure>> {
        let frame = self.frame.lock().unwrap().clone();
        Box::pin(async move { frame })
    }
}

struct Field(Arc<Mutex<String>>);

impl crate::Editor for Field {
    fn value(&self) -> Result<String, Failure> {
        Ok(self.0.lock().unwrap().clone())
    }

    fn replace(&self, before: &str, text: &str, permit: &crate::Permit) -> Result<Performed, Failure> {
        let mut current = self.0.lock().unwrap();
        if *current != before {
            return Err("输入框内容已变化，请重新预览".into());
        }
        permit.commit()?;
        text.clone_into(&mut current);
        Ok(Performed::Observed)
    }
}

impl Target for FakeTarget {
    fn point(&self) -> Point {
        self.spot.point
    }

    fn region(&self) -> Rect {
        self.spot.region
    }

    fn description(&self) -> &str {
        &self.spot.description
    }

    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
        let jpeg = self.spot.jpeg.clone();
        Box::pin(async move { jpeg })
    }

    fn editor(&self) -> Option<Box<dyn crate::Editor>> {
        Some(Box::new(Field(self.spot.field.clone()?)))
    }
    fn select(&self, permit: &crate::Permit) -> Result<Performed, Failure> {
        if self.spot.checked.load(Ordering::Relaxed) {
            return Err("复选框已变更".into());
        }
        let result = self.perform(Input::Click, permit)?;
        if result == Performed::Observed {
            self.spot.checked.store(true, Ordering::Relaxed);
        }
        Ok(result)
    }
    fn perform(&self, input: Input<'_>, permit: &crate::Permit) -> Result<Performed, Failure> {
        let performed = self.spot.outcome.clone()?;
        permit.commit()?;
        self.desk.inputs.lock().unwrap().push(match input {
            Input::Click => "click".into(),
            Input::Type(text) => format!("type:{text}"),
            Input::ScrollUp => "scrollUp".into(),
            Input::ScrollDown => "scrollDown".into(),
        });
        let pending = self.desk.pending.lock().unwrap().take();
        if let Some(pending) = pending {
            let _ = pending.recv();
        }
        Ok(performed)
    }
}

impl Recognizer for Fake {
    fn recognize(&self, _jpeg: &[u8]) -> Result<String, Failure> {
        self.words.lock().unwrap().clone()
    }
}

/// Holds the microphone until dropped.
struct Microphone<T: Send>(Arc<Mutex<Option<T>>>);

impl<T: Send> Drop for Microphone<T> {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

impl Speech for Fake {
    fn listen(&self, _locale: &str, sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        let ready = self.microphone.lock().unwrap().clone();
        let asking = self.asking.load(Ordering::Relaxed);
        let slot = self.sink.clone();
        Box::pin(async move {
            if asking {
                std::future::pending::<()>().await;
            }
            ready?;
            *slot.lock().unwrap() = Some(sink);
            Ok(Box::new(Microphone(slot)) as Box<dyn Send>)
        })
    }

    fn record(&self, rate: u32, tap: Tap) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        let ready = self.microphone.lock().unwrap().clone();
        let asking = self.asking.load(Ordering::Relaxed);
        let slot = self.tap.clone();
        Box::pin(async move {
            if asking {
                std::future::pending::<()>().await;
            }
            ready?;
            *slot.lock().unwrap() = Some((rate, tap));
            Ok(Box::new(Microphone(slot)) as Box<dyn Send>)
        })
    }
}

/// Offline output with explicit lifetime so tests can assert release on all exit paths.
#[derive(Default)]
pub struct Speaker {
    pub active: bool,
    pub error: Option<Failure>,
    pub audio: Vec<Vec<u8>>,
    pub interrupts: usize,
    pub released: usize,
}

struct Playback(Arc<Mutex<Speaker>>);

impl crate::Output for Fake {
    fn open(&self) -> Result<Box<dyn crate::Playback>, Failure> {
        self.speaker.lock().unwrap().active = true;
        Ok(Box::new(Playback(self.speaker.clone())))
    }
}

impl crate::Playback for Playback {
    fn push(&mut self, pcm: &[u8], _: bool) -> Result<(), Failure> {
        self.0.lock().unwrap().audio.push(pcm.to_vec());
        Ok(())
    }

    fn interrupt(&mut self) {
        self.0.lock().unwrap().interrupts += 1;
    }

    fn report(&mut self) -> Result<crate::PlaybackStats, Failure> {
        let mut speaker = self.0.lock().unwrap();
        if let Some(error) = &speaker.error {
            return Err(error.clone());
        }
        Ok(crate::PlaybackStats {
            released: std::mem::take(&mut speaker.released),
            ..Default::default()
        })
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        self.0.lock().unwrap().active = false;
    }
}

impl Permissions for Fake {
    fn screen_capture(&self, _request: bool) -> bool {
        self.screen_capture.load(Ordering::Relaxed)
    }

    fn accessibility(&self, _request: bool) -> bool {
        self.accessibility.load(Ordering::Relaxed)
    }
}
