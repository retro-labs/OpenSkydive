// SPDX-License-Identifier: GPL-3.0-only

//! What the engine needs from an operating system.
//!
//! The per-system crates implement these traits. Native handles never cross this boundary:
//! a sampled control stays inside its [`Target`], and the engine only sees neutral values.

#![forbid(unsafe_code)]

#[cfg(feature = "fake")]
pub mod fake;
mod voice;

use std::pin::Pin;
use std::sync::Arc;

use openskydive_core::Failure;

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
    /// Samples what is under the pointer right now. Refuses password fields and this
    /// application's own windows. Without an accessible control the target is position only.
    fn sample(&self) -> Result<Box<dyn Target>, Failure>;
    /// Turns the wheel by about this many pixels over whatever is under the pointer, as the
    /// user's own mouse would. Positive moves towards the end of the content.
    fn wheel(&self, pixels: i32) -> Result<(), Failure>;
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

pub trait Speech: Send + Sync {
    /// Starts on-device dictation for a BCP 47 locale. Resolves once the microphone runs.
    /// Dropping the returned value stops capture, after which the sink is not called again.
    fn listen(&self, locale: &str, sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>>;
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
    pub permissions: Arc<dyn Permissions>,
}
