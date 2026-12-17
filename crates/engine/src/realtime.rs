// SPDX-License-Identifier: GPL-3.0-only

//! A realtime model service that hears the microphone and sees the display while the user
//! talks, and asks for things to be done. Nothing reaches one unless the user chose it.

use std::fmt;
use std::sync::Arc;

use openskydive_core::{Failure, ToolStatus};
use openskydive_platform::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Provider {
    Minicpm,
    Gemini,
    Openai,
    /// The Comni duplex model on this machine. It hears and sees and answers in sound, and
    /// has no tools.
    Comni,
}

impl Provider {
    pub fn title(self) -> &'static str {
        match self {
            Provider::Minicpm => "MiniCPM-o 本机",
            Provider::Gemini => "Gemini Live",
            Provider::Openai => "OpenAI Realtime",
            Provider::Comni => "Comni 本机",
        }
    }

    /// The sample rate of the sound it takes.
    pub fn rate(self) -> u32 {
        match self {
            Provider::Minicpm | Provider::Gemini | Provider::Comni => 16_000,
            Provider::Openai => 24_000,
        }
    }
}

/// How to reach the service. An empty `model` or `base_url` means the provider's own.
#[derive(Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeAccess {
    pub provider: Provider,
    pub key: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub base_url: String,
    /// Whether the model may propose clicks and typing. Each one still waits for the user.
    #[serde(default)]
    pub acts: bool,
    /// Only applies to tasks this very call delegated. Default to status only.
    #[serde(default)]
    pub share_agent_reply: bool,
    #[serde(default)]
    pub share_controls: bool,
}

impl RealtimeAccess {
    /// The only setup Comni runs in: on this machine, no credentials, never acting.
    pub(crate) fn comni() -> Self {
        Self {
            provider: Provider::Comni,
            key: String::new(),
            model: String::new(),
            base_url: String::new(),
            acts: false,
            share_agent_reply: false,
            share_controls: false,
        }
    }

    pub(crate) fn is_minicpm(&self) -> bool {
        self.provider == Provider::Minicpm
    }

    pub(crate) fn is_comni(&self) -> bool {
        self.provider == Provider::Comni
    }
}

// Commands are printed when debugging. The key must not be.
impl fmt::Debug for RealtimeAccess {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RealtimeAccess")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("base_url", &self.base_url)
            .field("acts", &self.acts)
            .finish_non_exhaustive()
    }
}

/// Something the model may ask for. `parameters` is a JSON Schema object, absent for a tool
/// that takes no arguments.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Tool {
    pub name: &'static str,
    pub description: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parameters: Option<Value>,
}

pub struct Setup {
    pub access: RealtimeAccess,
    pub instructions: String,
    pub tools: Vec<Tool>,
}

/// What comes back from the service.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// The user's words in this turn so far, as the service understood them.
    Heard(String),
    /// The model's words in this turn so far.
    Reply(String),
    LocalReply {
        turn: String,
        text: String,
    },
    /// Decoded Float32LE mono at 24 kHz. Only Comni speaks this way.
    Playback(Vec<u8>),
    /// Comni reports aggregate audiovisual time, not vision-only processing time.
    Timing {
        wall_ms: u32,
        decode_ms: u32,
        vision_tokens: u32,
        dropped_input: u32,
    },
    /// The model asks for a tool. Answer with [`Line::answer`] under the same id.
    Call {
        id: String,
        name: String,
        arguments: Value,
    },
    /// The service withdrew a call because the user spoke on.
    Cancel(String),
    /// The model finished answering what it heard.
    TurnEnded,
    /// The session ended by itself, with the reason when it failed. Nothing follows.
    Closed(Option<Failure>),
}

pub type Listener = Box<dyn Fn(Said) + Send + Sync>;

pub trait Realtime: Send + Sync {
    /// Opens a session. Resolves once the service has accepted the setup and input may flow.
    fn open(&self, setup: Setup, listener: Listener) -> BoxFuture<'static, Result<Arc<dyn Line>, Failure>>;
}

/// Only actionable controls and their labels. Never serialize native targets or field values.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LiveControl {
    pub id: String,
    pub role: String,
    pub name: String,
    pub x: u16,
    pub y: u16,
    pub actions: Vec<openskydive_core::DesktopAction>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ControlDelta {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    pub partial: bool,
    pub upsert: Vec<LiveControl>,
    pub removed: Vec<String>,
}

/// An open session. Dropping the last handle hangs up, after which the listener is not
/// called again. Nothing here waits for the service.
pub trait Line: Send + Sync {
    /// A local turn, never sent to audio providers.
    fn task(&self, turn: &str, text: &str);
    /// 16-bit mono at the provider's [`Provider::rate`].
    fn audio(&self, samples: &[i16]);
    /// A JPEG of the display. Comni gets one about every second, changed or not.
    fn frame(&self, jpeg: &[u8], observation: &str);
    /// Return output sample credits and optionally cancel the connector's waiting speech.
    fn played(&self, samples: usize, interrupt: bool);
    /// The outcome of a [`Said::Call`]: what happened, or why it did not.
    fn answer(
        &self,
        call: &str,
        name: &str,
        outcome: Result<&str, &str>,
        status: Option<ToolStatus>,
        observation: Option<&str>,
        controls: Option<&ControlDelta>,
    );
}
