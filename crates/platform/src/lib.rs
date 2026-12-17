// SPDX-License-Identifier: GPL-3.0-only

//! What the engine needs from an operating system.
//!
//! The per-system crates implement these traits. Native handles never cross this boundary:
//! a sampled control stays inside its [`Target`], and the engine only sees neutral values.

#![forbid(unsafe_code)]

#[cfg(feature = "fake")]
pub mod fake;
mod resample;
mod voice;

use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use openskydive_core::{DesktopAction, Failure};

pub use resample::Resampler;
pub use voice::VoiceGate;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A position in the global desktop space of the running system: points from the top left of
/// the primary display on macOS, physical pixels of the virtual screen on Windows. The engine
/// only does arithmetic inside one sampled region and never converts between the two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// Same space as [`Point`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

/// Geometry plus an opaque, platform-local display identity. No OS handles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Screen {
    pub id: u64,
    pub area: Rect,
}

/// A picture of one display.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    /// The part of the desktop it shows, in the space of [`Point`]. A position in the picture
    /// maps onto it proportionally.
    pub screen: Screen,
}

/// One input action on the sampled control. Annotations never reach the platform.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Input<'a> {
    Click,
    /// Inserts at the current selection of an editable text control and keeps the rest.
    Type(&'a str),
    ScrollUp,
    ScrollDown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Performed {
    /// The control accepted the action and its value changed.
    Observed,
    /// The control accepted the action. Its effect could not be read back.
    Accepted,
}

/// One bounded traversal of the external window at a point. In tree order; only
/// labels, never editable values. A fresh read invalidates all previous numbers.
pub struct WindowTree {
    /// Opaque local window identity for live review. Unavailable on Windows.
    pub scope: Option<u64>,
    pub title: String,
    pub controls: Vec<Control>,
    pub truncated: bool,
}

/// A visible node. Its native identity is retained from traversal through review,
/// never reconstructed from the row number or by blindly sampling its center.
pub struct Control {
    /// Native selection control eligible for a user-limited sequence of clicks.
    pub selection: bool,
    /// Only readable checkboxes. Never proxy field values to a model. Windows lacks live selection.
    pub checked: Option<bool>,
    pub name: String,
    pub role: String,
    pub depth: usize,
    pub bounds: Rect,
    /// Supported inputs only. Every listed node can also be highlighted.
    pub actions: Vec<DesktopAction>,
    pub target: Box<dyn Target>,
}

/// Visit at most this many nodes (including skipped containers) per scan.
pub const TREE_LIMIT: usize = 512;
pub const TREE_DEPTH: usize = 24;

pub type VideoSink = Arc<dyn Fn(Result<Frame, Failure>) + Send + Sync>;
pub type VideoStream = Box<dyn Send>;

pub trait Pointer: Send + Sync {
    /// One display, excluding this app. Drop to stop. Windows lacks live video and uses
    /// its existing explicit screen-capture error. An unavailable stream permits snapshots.
    fn stream(
        &self,
        _screen: Screen,
        _edge: u32,
        _sink: VideoSink,
    ) -> BoxFuture<'static, Result<VideoStream, Failure>> {
        Box::pin(async { Err("当前平台不支持连续屏幕视频".into()) })
    }
    /// Cheap position only, no accessibility lookup or screen capture.
    fn position(&self) -> Result<Point, Failure>;
    /// Recheck the pointer display immediately before using a picture. Windows has no
    /// whole-screen live capture yet and cannot resolve a live picture there.
    fn screen(&self) -> Result<Screen, Failure>;
    /// Hardware input counter only, never keystrokes. Windows lacks live input monitoring.
    fn activity(&self) -> Result<u64, Failure>;
    /// The window under `at`, excluding our windows and password fields. May block.
    fn window(&self, at: Point) -> Result<WindowTree, Failure>;
    /// Samples what is under `at` right now, or under the pointer when `None`. Refuses
    /// password fields and this application's own windows. Without an accessible control the
    /// target is position only.
    fn sample(&self, at: Option<Point>) -> Result<Box<dyn Target>, Failure>;
    /// Turns the wheel by about this many pixels over whatever is under the pointer, as the
    /// user's own mouse would. Positive moves towards the end of the content.
    fn wheel(&self, pixels: i32) -> Result<(), Failure>;
    /// A picture of the display the pointer is on, pointer included, without this
    /// application's windows, at most `edge` pixels on its longer side.
    fn look(&self, edge: u32) -> BoxFuture<'static, Result<Frame, Failure>>;
}

/// Confirmation precedes potentially slow native validation. Stop can still
/// revoke an action up to the final handoff to the operating system.
#[derive(Default)]
pub struct Permit {
    spent: AtomicBool,
    check: Option<Box<dyn Fn() -> bool + Send + Sync>>,
}

impl Permit {
    /// Automatic inputs must recheck their scope after any slow native validation.
    pub fn guarded(check: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self {
            check: Some(Box::new(check)),
            ..Self::default()
        }
    }

    pub fn revoke(&self) {
        self.spent.store(true, Ordering::Release);
    }

    /// True only if the worker had not yet handed the input to the OS.
    pub fn revoke_if_unused(&self) -> bool {
        !self.spent.swap(true, Ordering::AcqRel)
    }

    pub fn commit(&self) -> Result<(), Failure> {
        if self.check.as_ref().is_some_and(|valid| !valid()) || self.spent.swap(true, Ordering::AcqRel) {
            return Err("操作授权已失效".into());
        }
        Ok(())
    }
}

/// Only an explicitly selected non-secret field in a local window may offer this.
/// Read on a worker for review; check the same field and value again before writing.
pub trait Editor: Send {
    fn value(&self) -> Result<String, Failure>;
    fn replace(&self, before: &str, text: &str, permit: &Permit) -> Result<Performed, Failure>;
}

/// A sampled pointer position that keeps its native window and control until dropped.
pub trait Target: Send {
    fn point(&self) -> Point;
    /// The area around the pointer that a capture covers, clipped to its display.
    fn region(&self) -> Rect;
    fn description(&self) -> &str;
    /// JPEG of [`Target::region`] without this application's windows.
    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>>;
    /// Obtains a handle only; scanning and pointing must not read editable values.
    fn editor(&self) -> Option<Box<dyn Editor>> {
        None
    }
    /// Verify that a checkbox is still off immediately before pressing it.
    fn select(&self, _permit: &Permit) -> Result<Performed, Failure> {
        Err("此平台或控件不支持核验勾选".into())
    }
    /// Performs one action if the window, control identity, bounds and caption still match
    /// the sample and the control is not a password field. May block on the target application.
    /// Commit `permit` immediately before issuing the native input.
    fn perform(&self, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure>;
}

pub trait Recognizer: Send + Sync {
    /// On-device text recognition of a JPEG. Blocks until done.
    fn recognize(&self, jpeg: &[u8]) -> Result<String, Failure>;
}

pub enum Heard {
    /// Someone nearby started or stopped speaking, judged from loudness alone. It arrives
    /// well before the words do. See [`VoiceGate`].
    Voice(bool),
    /// The whole transcript so far. It replaces the previous one.
    Text(String),
    /// Recognition finished, with the reason when it failed. Nothing follows.
    Ended(Option<Failure>),
}

pub type Sink = Box<dyn Fn(Heard) + Send + Sync>;

/// What an open microphone delivers when nothing on this machine recognizes the words.
pub enum Sound {
    /// As [`Heard::Voice`].
    Voice(bool),
    /// The next stretch of sound: 16-bit mono at the rate that was asked for.
    Samples(Vec<i16>),
}

pub type Tap = Box<dyn Fn(Sound) + Send + Sync>;

pub trait Speech: Send + Sync {
    /// Starts on-device streaming recognition for a BCP 47 locale. Resolves once the
    /// microphone runs. Currently unavailable on Windows, including local voice controls.
    /// Dropping the returned value stops capture, after which the sink is not called again.
    fn listen(&self, locale: &str, sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>>;
    /// Opens the microphone without recognizing anything and delivers what it picks up at
    /// `rate` Hz, for a service that listens elsewhere. Resolves once the microphone runs.
    /// Dropping the returned value stops capture, after which the tap is not called again.
    fn record(&self, rate: u32, tap: Tap) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>>;
}

/// One native voice output per local conversation. These calls must not wait for a device.
pub trait Output: Send + Sync {
    fn open(&self) -> Result<Box<dyn Playback>, Failure>;
}

pub trait Playback: Send {
    /// Whole Float32LE mono samples at 24 kHz. A new reply is not an underrun.
    fn push(&mut self, pcm: &[u8], new_reply: bool) -> Result<(), Failure>;
    /// Discard everything already queued, not the next reply.
    fn interrupt(&mut self);
    /// Returns credits freed since the previous report and cumulative device telemetry.
    fn report(&mut self) -> Result<PlaybackStats, Failure>;
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaybackStats {
    /// Input samples played or cancelled. The sender must get these back exactly once.
    pub released: usize,
    pub buffered_ms: usize,
    pub target_ms: usize,
    pub gaps: usize,
    pub gap_ms: usize,
    pub xruns: usize,
    pub cancelled: usize,
    pub first_output_us: usize,
    pub interrupt_us: usize,
}

pub trait Permissions: Send + Sync {
    /// Whether screen capture is allowed. With `request` the system may prompt the user.
    fn screen_capture(&self, request: bool) -> bool;
    /// Whether other applications' controls can be read and driven.
    fn accessibility(&self, request: bool) -> bool;
}

#[derive(Clone)]
pub struct Platform {
    pub pointer: Arc<dyn Pointer>,
    pub recognizer: Arc<dyn Recognizer>,
    pub speech: Arc<dyn Speech>,
    pub output: Arc<dyn Output>,
    pub permissions: Arc<dyn Permissions>,
}
