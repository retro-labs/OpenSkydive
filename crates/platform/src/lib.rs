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

use openskydive_core::Failure;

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

/// A picture of one display.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    pub jpeg: Vec<u8>,
    /// The part of the desktop it shows, in the space of [`Point`]. A position in the picture
    /// maps onto it proportionally.
    pub area: Rect,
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

pub trait Pointer: Send + Sync {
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

/// A sampled pointer position that keeps its native window and control until dropped.
pub trait Target: Send {
    fn point(&self) -> Point;
    /// The area around the pointer that a capture covers, clipped to its display.
    fn region(&self) -> Rect;
    fn description(&self) -> &str;
    /// JPEG of [`Target::region`] without this application's windows.
    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>>;
    /// Performs one action if the window, control identity, bounds and caption still match
    /// the sample and the control is not a password field. May block on the target application.
    fn perform(&self, input: Input<'_>) -> Result<Performed, Failure>;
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
    /// Starts on-device dictation for a BCP 47 locale. Resolves once the microphone runs.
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
