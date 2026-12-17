// SPDX-License-Identifier: GPL-3.0-only

//! The use cases of the desktop app, independent of the operating system and the window toolkit.
//!
//! One task owns all state and handles one message at a time. Work that takes time runs
//! beside it and reports back tagged with the request, target or generation it belongs to,
//! so a result that arrives after a stop or a replacement changes nothing.

#![forbid(unsafe_code)]

mod controls;
mod realtime;
mod workspace;

use std::sync::Arc;

use openskydive_core::{DesktopAction, DesktopIntent, Failure};
use openskydive_platform::{BoxFuture, Platform, Point, Rect};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot};

pub use controls::{ControlRow, ControlsView, LocalCommand};
pub use realtime::{ControlDelta, Line, Listener, LiveControl, Provider, Realtime, RealtimeAccess, Said, Setup, Tool};
use workspace::{Msg, Workspace};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Client {
    Demo,
    Live,
    Dsh,
    Trae,
    Qoder,
    Workbuddy,
}

impl Client {
    /// The name used on the wire and as the client part of a session binding.
    pub fn id(self) -> &'static str {
        match self {
            Client::Demo => "demo",
            Client::Live => "live",
            Client::Dsh => "dsh",
            Client::Trae => "trae",
            Client::Qoder => "qoder",
            Client::Workbuddy => "workbuddy",
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            Client::Demo => "本地演示",
            Client::Live => "DeepSeek Harness · 原会话",
            Client::Dsh => "DeepSeek Harness · ACP",
            Client::Trae => "TRAE · ACP",
            Client::Qoder => "Qoder · ACP",
            Client::Workbuddy => "WorkBuddy · 本地助理",
        }
    }
}

/// How to reach an agent. Each client takes only what it needs.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Access {
    Demo,
    Live {
        host: String,
        #[serde(rename = "sessionId")]
        session_id: String,
    },
    Dsh {
        cwd: String,
    },
    Trae {
        cwd: String,
    },
    Qoder {
        cwd: String,
    },
    Workbuddy {
        token: String,
    },
}

impl Access {
    pub fn client(&self) -> Client {
        match self {
            Access::Demo => Client::Demo,
            Access::Live { .. } => Client::Live,
            Access::Dsh { .. } => Client::Dsh,
            Access::Trae { .. } => Client::Trae,
            Access::Qoder { .. } => Client::Qoder,
            Access::Workbuddy { .. } => Client::Workbuddy,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostSession {
    pub host: String,
    pub session_id: String,
    pub title: String,
    pub running: bool,
}

/// A conversation the connector holds open. `key` names it in later calls.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connection {
    pub session_id: String,
    pub key: String,
    pub images: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Revision {
    Steer,
    Queue,
}

/// The connectors that talk to agent clients. Every call is bound to one connection key, so
/// a reply can never be attributed to another conversation.
pub trait Connector: Send + Sync {
    fn sessions(&self) -> BoxFuture<'static, Result<Vec<HostSession>, Failure>>;
    fn connect(&self, access: &Access) -> BoxFuture<'static, Result<Connection, Failure>>;
    fn disconnect(&self) -> BoxFuture<'static, Result<(), Failure>>;
    /// Resolves with the final text reply. `image` is JPEG.
    fn send(&self, key: &str, text: &str, image: Option<&[u8]>) -> BoxFuture<'static, Result<String, Failure>>;
    /// Resolves with the host's receipt, if it sent one.
    fn revise(&self, key: &str, mode: Revision, text: &str) -> BoxFuture<'static, Result<Option<String>, Failure>>;
    /// Asks the host to cancel. Local state is already stopped when this is called.
    fn stop(&self, key: &str) -> BoxFuture<'static, Result<Option<String>, Failure>>;
    /// Opens the local channel that MCP processes use to reach [`Engine::tool`].
    fn share(&self) -> BoxFuture<'static, Result<(), Failure>>;
    /// The MCP client configuration for this installation, when Node.js is available.
    fn mcp_config(&self) -> Option<String>;
    fn shutdown(&self);
}

/// A desktop tool call from one local MCP process, identified by `channel`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct ToolCall {
    pub tool: String,
    pub channel: String,
    pub target: Option<String>,
    pub action: Option<String>,
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub label: Option<String>,
    pub text: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolReply {
    pub text: String,
    /// JPEG bytes.
    pub image: Option<Arc<[u8]>>,
}

/// The window side. Calls arrive from the engine task and must not block.
pub trait Shell: Send + Sync {
    fn render(&self, view: &View);
    /// Brings the window forward because something needs the user's decision.
    fn reveal(&self);
    fn annotate(&self, point: Point, label: &str);
    /// A numbered virtual pointer, not a system cursor event.
    fn highlight(&self, bounds: Rect, label: &str) {
        self.annotate(
            Point {
                x: bounds.x + bounds.width / 2.0,
                y: bounds.y + bounds.height / 2.0,
            },
            label,
        );
    }
    fn clear_annotation(&self);
    /// Hands back text the engine took but could not deliver.
    fn restore_draft(&self, text: &str);
    /// Submits the window's draft, because the user said so.
    fn send_draft(&self);
    fn copy(&self, text: &str);
    /// A JPEG of what Comni is being shown, for the stream `tag`. Called when it changes.
    fn preview(&self, _tag: u64, _jpeg: &[u8]) {}
}

/// How the shell names the global shortcuts in status text.
#[derive(Clone, Debug)]
pub struct Keys {
    pub pick: String,
    pub voice: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "camelCase")]
pub enum Command {
    Stop,
    Local(LocalCommand),
    Pick,
    SchedulePick,
    ClearTarget,
    /// Shows the annotation of the current target again.
    Annotate,
    ToggleVoice,
    /// Starts or ends the live voice session.
    ToggleLive,
    /// Ends the local Comni session when one runs, otherwise starts one, whatever service is
    /// chosen for the live voice session. That choice is back as it was once Comni ends.
    ToggleDuplex,
    /// A stale stop button must never start another capture.
    EndDuplex,
    /// Chooses what the live voice session runs on: a realtime model service, or with `None`
    /// the rules on this machine.
    Realtime(Option<RealtimeAccess>),
    Locale(String),
    Capture(bool),
    IncludeTarget(bool),
    WithImage(bool),
    ToggleShare,
    AllowInput(bool),
    /// Previews one input action on the current target for review.
    Propose {
        action: DesktopAction,
        text: Option<String>,
    },
    /// Executes the pending action once, if it still is the one that was shown.
    Confirm(DesktopIntent),
    /// Authorizes a bounded series of selection clicks in this exact window.
    Grant(DesktopIntent),
    TakeOver,
    ResumeRemote,
    Reject,
    CheckAccessibility,
    CopyMcpConfig,
    Notice(String),
    /// Stops everything and closes the connectors before the process exits.
    Shutdown,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "state", rename_all = "camelCase")]
pub enum Phase {
    Idle,
    Running { text: Arc<str> },
    Completed { reply: Arc<str> },
    Stopped,
    Failed { error: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetView {
    pub id: String,
    pub description: String,
    pub words: String,
    /// The JPEG itself comes from [`Engine::image`].
    pub has_image: bool,
}

/// Local counters for the current call. Latency percentiles cover the last 64 samples.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveStats {
    pub streaming: bool,
    pub video_frames: u64,
    pub captures: u64,
    pub frames: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub failures: u64,
    pub tree_misses: u64,
    pub capture_p95_ms: u64,
    pub step_p95_ms: u64,
    pub steps: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LiveDesktopView {
    pub plan: Option<String>,
    pub stats: LiveStats,
    pub controls: usize,
    pub grant_window: Option<String>,
    pub remaining: usize,
    pub paused: bool,
    pub job: Option<String>,
}

/// The realtime model service the user chose for the live voice session. Never the key.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeView {
    /// Typed MiniCPM tasks are valid for this live generation only.
    pub local_session: Option<u64>,
    pub local_pending: bool,
    pub provider: Provider,
    pub title: &'static str,
    pub model: String,
    pub base_url: String,
    pub acts: bool,
    pub share_agent_reply: bool,
    pub share_controls: bool,
    pub desktop: Option<LiveDesktopView>,
    /// The microphone is going to it right now. Not yet while the call is being set up.
    pub streaming: bool,
    /// So are pictures of the display.
    pub sees: bool,
    /// Names the Comni stream, for [`Shell::preview`]. Only while Comni is streaming.
    pub stream_id: Option<u64>,
}

/// Everything a window needs to draw. Rendered again whenever it changes.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub controls: Option<ControlsView>,
    pub client: Client,
    pub title: &'static str,
    pub session_id: String,
    pub phase: Phase,
    pub status: String,
    pub busy: bool,
    pub connecting: bool,
    pub listening: bool,
    /// The microphone is open for the live voice session, not for plain dictation.
    pub live: bool,
    /// `None` when the live voice session runs on this machine alone.
    pub realtime: Option<RealtimeView>,
    /// What was heard for the draft. The window appends it to what was typed before.
    pub dictation: String,
    pub locale: String,
    pub capture_enabled: bool,
    pub target: Option<TargetView>,
    pub sampling: bool,
    pub include_target: bool,
    pub with_image: bool,
    pub sharing: bool,
    pub allows_input: bool,
    pub pending: Option<DesktopIntent>,
}

#[derive(Clone)]
pub struct Engine {
    tx: mpsc::UnboundedSender<Msg>,
    connector: Arc<dyn Connector>,
}

const CLOSED: &str = "应用正在退出";

impl Engine {
    /// Starts the engine task on the current Tokio runtime. It ends when every handle is dropped.
    pub fn start(
        platform: Platform,
        connector: Arc<dyn Connector>,
        realtime: Arc<dyn Realtime>,
        shell: Arc<dyn Shell>,
        keys: Keys,
    ) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        let workspace = Workspace::new(platform, connector.clone(), realtime, shell, keys, tx.downgrade());
        tokio::spawn(workspace.run(rx));
        Self { tx, connector }
    }

    pub fn command(&self, command: Command) {
        let _ = self.tx.send(Msg::Command(command));
    }

    /// Whether the engine took the text. The window then clears its draft.
    pub async fn submit(&self, text: String) -> bool {
        self.ask(|done| Msg::Submit {
            text,
            local_session: None,
            done,
        })
        .await
        .unwrap_or(false)
    }

    /// Never route a late local draft to the currently connected host.
    pub async fn submit_local(&self, session: u64, text: String) -> bool {
        self.ask(|done| Msg::Submit {
            text,
            local_session: Some(session),
            done,
        })
        .await
        .unwrap_or(false)
    }

    /// Steers or queues behind the running request. Whether the engine took the text.
    pub async fn revise(&self, mode: Revision, text: String) -> bool {
        self.ask(|done| Msg::Revise { mode, text, done }).await.unwrap_or(false)
    }

    pub async fn connect(&self, access: Access) -> Result<(), Failure> {
        self.ask(|done| Msg::Connect { access, done })
            .await
            .unwrap_or_else(|| Err(CLOSED.into()))
    }

    pub async fn sessions(&self) -> Result<Vec<HostSession>, Failure> {
        self.connector.sessions().await
    }

    pub async fn tool(&self, call: ToolCall) -> Result<ToolReply, Failure> {
        self.ask(|done| Msg::Tool { call, done })
            .await
            .unwrap_or_else(|| Err(CLOSED.into()))
    }

    pub async fn view(&self) -> Option<View> {
        self.ask(Msg::View).await
    }

    /// JPEG of the current target's region, when one was captured.
    pub async fn image(&self) -> Option<Arc<[u8]>> {
        self.ask(Msg::Image).await.flatten()
    }

    async fn ask<T>(&self, message: impl FnOnce(oneshot::Sender<T>) -> Msg) -> Option<T> {
        let (done, answer) = oneshot::channel();
        self.tx.send(message(done)).ok()?;
        answer.await.ok()
    }
}
