// SPDX-License-Identifier: GPL-3.0-only

//! A scripted platform for offline tests. It never touches the screen, microphone or input.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use openskydive_core::Failure;

use crate::{
    BoxFuture, Heard, Input, Performed, Permissions, Platform, Point, Pointer, Recognizer, Rect, Sink, Speech, Target,
};

/// What the next sample returns.
#[derive(Clone)]
pub struct Spot {
    pub point: Point,
    pub region: Rect,
    pub description: String,
    pub jpeg: Result<Vec<u8>, Failure>,
    pub outcome: Result<Performed, Failure>,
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
        }
    }
}

pub struct Fake {
    pub spot: Mutex<Result<Spot, Failure>>,
    pub words: Mutex<Result<String, Failure>>,
    pub microphone: Mutex<Result<(), Failure>>,
    pub screen_capture: AtomicBool,
    pub accessibility: AtomicBool,
    inputs: Arc<Mutex<Vec<String>>>,
    sink: Arc<Mutex<Option<Sink>>>,
}

impl Default for Fake {
    fn default() -> Self {
        Self {
            spot: Mutex::new(Ok(Spot::default())),
            words: Mutex::new(Ok("TOTAL 12345".into())),
            microphone: Mutex::new(Ok(())),
            screen_capture: AtomicBool::new(true),
            accessibility: AtomicBool::new(true),
            inputs: Arc::default(),
            sink: Arc::default(),
        }
    }
}

impl Fake {
    pub fn platform(self: &Arc<Self>) -> Platform {
        Platform {
            pointer: self.clone(),
            recognizer: self.clone(),
            speech: self.clone(),
            permissions: self.clone(),
        }
    }

    /// Input actions that reached the platform, as `click`, `type:<text>`, `scrollUp` or `scrollDown`.
    pub fn inputs(&self) -> Vec<String> {
        self.inputs.lock().unwrap().clone()
    }

    /// Whether dictation holds the microphone.
    pub fn listening(&self) -> bool {
        self.sink.lock().unwrap().is_some()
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
    inputs: Arc<Mutex<Vec<String>>>,
}

impl Pointer for Fake {
    fn sample(&self) -> Result<Box<dyn Target>, Failure> {
        let spot = self.spot.lock().unwrap().clone()?;
        Ok(Box::new(FakeTarget {
            spot,
            inputs: self.inputs.clone(),
        }))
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

    fn perform(&self, input: Input<'_>) -> Result<Performed, Failure> {
        let performed = self.spot.outcome.clone()?;
        self.inputs.lock().unwrap().push(match input {
            Input::Click => "click".into(),
            Input::Type(text) => format!("type:{text}"),
            Input::ScrollUp => "scrollUp".into(),
            Input::ScrollDown => "scrollDown".into(),
        });
        Ok(performed)
    }
}

impl Recognizer for Fake {
    fn recognize(&self, _jpeg: &[u8]) -> Result<String, Failure> {
        self.words.lock().unwrap().clone()
    }
}

struct Microphone(Arc<Mutex<Option<Sink>>>);

impl Drop for Microphone {
    fn drop(&mut self) {
        *self.0.lock().unwrap() = None;
    }
}

impl Speech for Fake {
    fn listen(&self, _locale: &str, sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        let ready = self.microphone.lock().unwrap().clone();
        let slot = self.sink.clone();
        Box::pin(async move {
            ready?;
            *slot.lock().unwrap() = Some(sink);
            Ok(Box::new(Microphone(slot)) as Box<dyn Send>)
        })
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
