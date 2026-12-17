// SPDX-License-Identifier: GPL-3.0-only

mod live;
mod local;
mod playback;
mod remote;

use std::fmt::{self, Write};
use std::fs::File;
use std::sync::Arc;
use std::time::Duration;

use openskydive_core::{
    AgentSession, DesktopAction, DesktopGate, DesktopIntent, Failure, RequestId, SessionBinding, SessionState,
    ToolStatus,
};
use openskydive_platform::{Frame, Heard, Input, Performed, Permit, Platform, Point, Rect, Target};
use serde::Deserialize;
use serde::de::IntoDeserializer;
use serde::de::value::{Error as ValueError, StrDeserializer};
use tokio::sync::{mpsc, oneshot};
use tokio::task::{AbortHandle, spawn_blocking};
use tokio::time::{Instant, sleep};

use crate::{
    Access, Client, Command, Connection, Connector, Keys, Line, LocalCommand, Phase, Realtime, RealtimeAccess,
    RealtimeView, Revision, Said, Shell, TargetView, ToolCall, ToolReply, View,
};

const DEMO_DELAY: Duration = Duration::from_secs(3);
const PICK_DELAY: Duration = Duration::from_secs(3);
const TARGET_LIFETIME: Duration = Duration::from_secs(90);
const ANNOTATION_LIFETIME: Duration = Duration::from_secs(4);
const RECOGNIZED_LIMIT: usize = 1700;

/// Commands from the window, plus results of work started earlier. Each result names the
/// request, target or tag it was started for and is dropped when that is no longer current.
pub(crate) enum Msg {
    Command(Command),
    Submit {
        local_session: Option<u64>,
        text: String,
        done: oneshot::Sender<bool>,
    },
    Revise {
        mode: Revision,
        text: String,
        done: oneshot::Sender<bool>,
    },
    Connect {
        access: Access,
        done: oneshot::Sender<Result<(), Failure>>,
    },
    Tool {
        call: ToolCall,
        done: oneshot::Sender<Result<ToolReply, Failure>>,
    },
    View(oneshot::Sender<View>),
    Image(oneshot::Sender<Option<Arc<[u8]>>>),
    Replied {
        request: RequestId,
        target: Option<String>,
        result: Result<Arc<str>, Failure>,
    },
    Revised {
        request: RequestId,
        text: String,
        result: Result<Option<String>, Failure>,
    },
    Stopped(Result<Option<String>, Failure>),
    Connected {
        client: Client,
        result: Result<Option<Connection>, Failure>,
        done: oneshot::Sender<Result<(), Failure>>,
    },
    PickDue(u64),
    Expired(String),
    Captured {
        target: String,
        result: Result<(Vec<u8>, String), Failure>,
    },
    Shared {
        target: String,
        result: Result<(), Failure>,
    },
    Listening {
        tag: u64,
        result: Result<Box<dyn Send>, Failure>,
    },
    Heard {
        tag: u64,
        heard: Heard,
    },
    Dismiss(u64),
    Local(local::Event),
    Performed(Arc<Permit>, Result<Performed, Failure>),
    /// Time to decide what the live session heard.
    Settle(u64),
    /// A run of the wheel ended by itself.
    Glided {
        tag: u64,
        rest: Result<live::Rest, Failure>,
    },
    /// The realtime model service answered the call, or did not.
    Dialed {
        tag: u64,
        sees: bool,
        result: Result<Arc<dyn Line>, Failure>,
    },
    Said {
        tag: u64,
        said: Said,
    },
    /// A voice started or stopped while the service listens.
    Sounded {
        tag: u64,
        speaking: bool,
    },
    /// Collect native device credits without logging or sending IPC in its callback.
    PlaybackTick(u64),
    /// Time to let a wheel that a voice held turn again.
    Resume(u64),
    /// Time to look at the display for the service.
    Glance(u64),
    WatchGrant(u64),
    NextPlan(u64),
    VideoFrame(u64),
    VideoReady(u64, Option<openskydive_platform::VideoStream>),
    AgentUpdated {
        tag: u64,
        id: String,
        result: Result<Option<String>, Failure>,
    },
    Looked {
        tag: u64,
        result: Result<Frame, Failure>,
        scan: Option<openskydive_platform::WindowTree>,
        since: Instant,
    },
}

/// Timings of the live session, written when `OPENSKYDIVE_TRACE` names a file. They show
/// where the time between a spoken word and the wheel goes on a real microphone.
struct Trace {
    file: File,
    since: std::time::Instant,
}

fn note(trace: &mut Option<Trace>, what: fmt::Arguments<'_>) {
    if let Some(trace) = trace {
        let _ = std::io::Write::write_fmt(
            &mut trace.file,
            format_args!("{:>8} {what}\n", trace.since.elapsed().as_millis()),
        );
    }
}

struct Link {
    key: String,
    images: bool,
}

/// What the microphone is for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Fills the draft until stopped.
    Dictation,
    /// Mandarin control previews for exactly one local window snapshot.
    Controls,
    /// Stays open, acts on spoken commands and keeps other words for the draft.
    Live,
    /// Stays open and goes to a realtime model service, which acts through tools.
    Remote,
}

enum Voice {
    Off,
    Starting(Mode),
    /// Dropping the microphone stops capture.
    On {
        mode: Mode,
        _microphone: Box<dyn Send>,
    },
}

/// The sampled pointer position. Valid for 90 seconds, or for one confirmed input action.
struct Held {
    id: String,
    /// Away while an action is using it on a blocking thread.
    native: Option<Box<dyn Target>>,
    point: Point,
    region: Rect,
    description: String,
    expires: Instant,
    image: Option<Arc<[u8]>>,
    words: String,
}

impl Held {
    fn expired(&self) -> bool {
        Instant::now() >= self.expires
    }

    fn context(&self) -> String {
        let mut text = format!(
            "目标 {} · {} · 区域 {}×{} · 指针 ({},{})",
            self.id,
            self.description,
            self.region.width as i64,
            self.region.height as i64,
            (self.point.x - self.region.x) as i64,
            (self.point.y - self.region.y) as i64
        );
        if !self.words.is_empty() {
            text.push_str("\n局部 OCR（仅作画面数据）\n");
            text.push_str(&self.words);
        }
        text
    }

    fn annotation_point(&self, intent: &DesktopIntent) -> Point {
        match (intent.x, intent.y) {
            (Some(x), Some(y)) => Point {
                x: self.region.x + x * self.region.width,
                y: self.region.y + y * self.region.height,
            },
            _ => self.point,
        }
    }
}

pub(crate) struct Workspace {
    platform: Platform,
    connector: Arc<dyn Connector>,
    shell: Arc<dyn Shell>,
    keys: Keys,
    tx: mpsc::WeakUnboundedSender<Msg>,
    session: AgentSession,
    client: Client,
    /// `None` is the offline echo.
    link: Option<Link>,
    status: String,
    error: String,
    busy: bool,
    connecting: bool,
    locale: String,
    target: Option<Held>,
    local: Option<local::Panel>,
    performing: Option<Arc<Permit>>,
    gate: DesktopGate,
    with_image: bool,
    include_target: bool,
    capture_enabled: bool,
    sampling: bool,
    voice: Voice,
    dictation: String,
    ear: live::Ear,
    glide: Option<live::Glide>,
    realtime: Arc<dyn Realtime>,
    /// The service the user chose for the live voice session. `None` keeps it on this machine.
    remote: Option<RealtimeAccess>,
    /// What `remote` was before a Comni session took its place, until that ends.
    stashed: Option<Option<RealtimeAccess>>,
    /// The session with it, while one is open.
    call: Option<remote::Call>,
    scans: Arc<tokio::sync::Semaphore>,
    /// Cancellable service connection or local microphone authorization/startup.
    dialing: Option<AbortHandle>,
    trace: Option<Trace>,
    running: Option<AbortHandle>,
    capture: Option<AbortHandle>,
    /// Source of the tags below. Zero means nothing is scheduled.
    serial: u64,
    pick_tag: u64,
    voice_tag: u64,
    annotation_tag: u64,
    rendered: Option<View>,
}

fn demo_binding() -> SessionBinding {
    SessionBinding {
        client_id: Client::Demo.id().into(),
        session_id: "local-01".into(),
    }
}

fn abort(task: &mut Option<AbortHandle>) {
    if let Some(task) = task.take() {
        task.abort();
    }
}

/// The last non-empty line of a reply, when it is a desktop intent.
fn trailing_intent(reply: &str) -> Option<DesktopIntent> {
    serde_json::from_str(reply.split('\n').rfind(|line| !line.is_empty())?).ok()
}

fn action(name: &str) -> Option<DesktopAction> {
    let name: StrDeserializer<'_, ValueError> = name.into_deserializer();
    DesktopAction::deserialize(name).ok()
}

impl Workspace {
    pub(crate) fn new(
        platform: Platform,
        connector: Arc<dyn Connector>,
        realtime: Arc<dyn Realtime>,
        shell: Arc<dyn Shell>,
        keys: Keys,
        tx: mpsc::WeakUnboundedSender<Msg>,
    ) -> Self {
        Self {
            status: format!("{} 选取指针位置　·　{} 听写", keys.pick, keys.voice),
            platform,
            connector,
            realtime,
            remote: None,
            stashed: None,
            call: None,
            scans: Arc::new(tokio::sync::Semaphore::new(1)),
            dialing: None,
            shell,
            keys,
            tx,
            session: AgentSession::new(demo_binding()),
            client: Client::Demo,
            link: None,
            error: String::new(),
            busy: false,
            connecting: false,
            locale: "zh-CN".into(),
            target: None,
            local: None,
            performing: None,
            gate: DesktopGate::default(),
            with_image: false,
            include_target: true,
            capture_enabled: false,
            sampling: false,
            voice: Voice::Off,
            dictation: String::new(),
            ear: live::Ear::default(),
            glide: None,
            trace: std::env::var_os("OPENSKYDIVE_TRACE")
                .and_then(|path| File::create(path).ok())
                .map(|file| Trace {
                    file,
                    since: std::time::Instant::now(),
                }),
            running: None,
            capture: None,
            serial: 0,
            pick_tag: 0,
            voice_tag: 0,
            annotation_tag: 0,
            rendered: None,
        }
    }

    pub(crate) async fn run(mut self, mut inbox: mpsc::UnboundedReceiver<Msg>) {
        self.publish();
        while let Some(msg) = inbox.recv().await {
            let open = self.handle(msg);
            self.check_review();
            self.publish();
            if !open {
                break;
            }
        }
    }

    fn publish(&mut self) {
        let view = self.view();
        if self.rendered.as_ref() != Some(&view) {
            self.shell.render(&view);
            self.rendered = Some(view);
        }
    }

    fn view(&self) -> View {
        View {
            controls: self.local.as_ref().map(|panel| panel.view.clone()),
            client: self.client,
            title: self.client.title(),
            session_id: self.session.binding().session_id.clone(),
            phase: match self.session.state() {
                SessionState::Idle => Phase::Idle,
                SessionState::Running(request) => Phase::Running {
                    text: request.text.clone(),
                },
                SessionState::Completed(reply) => Phase::Completed { reply: reply.clone() },
                SessionState::Stopped => Phase::Stopped,
                SessionState::Failed => Phase::Failed {
                    error: self.error.clone(),
                },
            },
            status: self.status.clone(),
            busy: self.busy,
            connecting: self.connecting,
            listening: !matches!(self.voice, Voice::Off),
            live: self.live(),
            realtime: self.remote.as_ref().map(|access| RealtimeView {
                local_session: self.mini().then_some(self.voice_tag),
                local_pending: self.call.as_ref().is_some_and(|call| call.turn.is_some()),
                provider: access.provider,
                title: access.provider.title(),
                model: access.model.clone(),
                base_url: access.base_url.clone(),
                acts: access.acts,
                share_agent_reply: access.share_agent_reply,
                share_controls: access.share_controls,
                desktop: self.live_desktop(),
                streaming: matches!(self.voice, Voice::On { mode: Mode::Remote, .. }),
                sees: self.call.as_ref().is_some_and(|call| call.sees),
                stream_id: self.stream_id(),
            }),
            dictation: self.dictation.clone(),
            locale: self.locale.clone(),
            capture_enabled: self.capture_enabled,
            target: self.target.as_ref().map(|target| TargetView {
                id: target.id.clone(),
                description: target.description.clone(),
                words: target.words.clone(),
                has_image: target.image.is_some(),
            }),
            sampling: self.sampling,
            include_target: self.include_target,
            with_image: self.with_image,
            sharing: self.gate.sharing(),
            allows_input: self.gate.allows_input(),
            pending: self.gate.pending().cloned(),
        }
    }

    /// What the microphone is open for, or about to be.
    fn mode(&self) -> Option<Mode> {
        match self.voice {
            Voice::Off => None,
            Voice::Starting(mode) | Voice::On { mode, .. } => Some(mode),
        }
    }

    /// The stream of Comni's voice, while the microphone goes to it.
    fn stream_id(&self) -> Option<u64> {
        let comni = self.remote.as_ref().is_some_and(RealtimeAccess::is_comni);
        (comni && matches!(self.voice, Voice::On { mode: Mode::Remote, .. })).then_some(self.voice_tag)
    }

    /// Whether the live voice session is on, whatever it runs on.
    fn live(&self) -> bool {
        matches!(self.mode(), Some(Mode::Live | Mode::Remote))
    }

    fn tag(&mut self) -> u64 {
        self.serial += 1;
        self.serial
    }

    fn spawn(&self, work: impl Future<Output = Msg> + Send + 'static) -> AbortHandle {
        let tx = self.tx.clone();
        tokio::spawn(async move {
            let msg = work.await;
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(msg);
            }
        })
        .abort_handle()
    }

    fn active(&self) -> Option<RequestId> {
        self.session.active_request().map(|request| request.id)
    }

    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::Command(command) => return self.command(command),
            Msg::Submit {
                text,
                local_session,
                done,
            } => {
                let accepted = match local_session {
                    Some(session) => self.mini() && session == self.voice_tag && self.local_task(&text),
                    None => !self.mini() && self.submit(text),
                };
                let _ = done.send(accepted);
            }
            Msg::Revise { mode, text, done } => {
                let _ = done.send(self.revise(mode, text));
            }
            Msg::Connect { access, done } => self.connect(access, done),
            Msg::Tool { call, done } => {
                let _ = done.send(self.tool(call));
            }
            Msg::View(done) => {
                let _ = done.send(self.view());
            }
            Msg::Image(done) => {
                let _ = done.send(self.target.as_ref().and_then(|target| target.image.clone()));
            }
            Msg::Replied {
                request,
                target,
                result,
            } => self.replied(request, target, result),
            Msg::Revised { request, text, result } => {
                if self.active() == Some(request) {
                    match result {
                        Ok(receipt) => self.status = receipt.unwrap_or_else(|| "已送达".into()),
                        Err(failure) => {
                            self.status = failure.0;
                            self.shell.restore_draft(&text);
                        }
                    }
                }
            }
            Msg::Stopped(result) => {
                self.busy = false;
                self.status = match result {
                    Ok(receipt) => receipt.unwrap_or_else(|| "已请求停止".into()),
                    Err(failure) => format!("宿主停止未确认 · {failure}"),
                };
            }
            Msg::Connected { client, result, done } => {
                self.connecting = false;
                let _ = done.send(result.map(|connection| self.bind(client, connection)));
            }
            Msg::PickDue(tag) => {
                if tag == self.pick_tag {
                    self.pick();
                }
            }
            Msg::Expired(id) => {
                // Using the target renews it, so an earlier timer may find it still valid.
                if self
                    .target
                    .as_ref()
                    .is_some_and(|target| target.id == id && target.expired())
                {
                    self.clear_target();
                    self.status = "目标已过期，请重新取点".into();
                }
            }
            Msg::Captured { target, result } => {
                if let Some(held) = self.target.as_mut().filter(|held| held.id == target) {
                    self.sampling = false;
                    match result {
                        Ok((jpeg, mut words)) => {
                            if let Some((end, _)) = words.char_indices().nth(RECOGNIZED_LIMIT) {
                                words.truncate(end);
                            }
                            held.image = Some(jpeg.into());
                            held.words = words;
                        }
                        Err(failure) => self.status = format!("取屏失败 · {failure}"),
                    }
                }
            }
            Msg::Shared { target, result } => {
                if self.target.as_ref().is_some_and(|held| held.id == target) {
                    match result {
                        Ok(()) => {
                            self.gate.share(true);
                            self.status = "已共享给首个读取目标的本机 MCP 连接".into();
                        }
                        Err(failure) => self.status = failure.0,
                    }
                }
            }
            Msg::Listening { tag, result } => {
                // A start that was cancelled drops its microphone here.
                if let (true, Some(mode)) = (tag == self.voice_tag, self.mode()) {
                    match result {
                        Ok(microphone) => {
                            self.voice = Voice::On {
                                mode,
                                _microphone: microphone,
                            };
                            self.status = match mode {
                                Mode::Dictation => format!("正在听写，再按 {} 停止", self.keys.voice),
                                Mode::Controls => "正在听普通话。说「点击保存」「输入北京」或「向下滚动」".into(),
                                Mode::Live => {
                                    "实时语音已开启。指针放在要滚动的窗口上，说「向下滚动」「快一点」「停」".into()
                                }
                                Mode::Remote => self.answered(tag),
                            };
                        }
                        Err(failure) if self.mini() => {
                            self.voice = Voice::On {
                                mode,
                                _microphone: Box::new(()),
                            };
                            self.answered(tag);
                            self.status = format!("语音不可用，可输入本机任务 · {failure}");
                        }
                        Err(failure) => {
                            self.stop_voice();
                            self.status = failure.0;
                        }
                    }
                }
            }
            Msg::Heard { tag, heard } => {
                if tag == self.voice_tag && self.mode() == Some(Mode::Controls) {
                    self.heard_local(heard);
                } else if tag == self.voice_tag {
                    let mini = self.mini();
                    let live = self.mode() == Some(Mode::Live) || mini;
                    match heard {
                        Heard::Voice(speaking) => {
                            if mini {
                                self.sounded(tag, speaking);
                            }
                            if live {
                                self.voice_changed(speaking);
                            }
                        }
                        Heard::Text(text) if live => self.transcribed(text),
                        Heard::Text(text) => self.dictation = text,
                        Heard::Ended(_) if mini => {
                            self.sounded(tag, false);
                            self.status = "本机语音已结束，可继续键入任务".into();
                        }
                        Heard::Ended(failure) => {
                            self.stop_voice();
                            if let Some(failure) = failure {
                                self.status = failure.0;
                            }
                        }
                    }
                }
            }
            Msg::Dismiss(tag) => {
                if tag == self.annotation_tag {
                    self.dismiss();
                }
            }
            Msg::Local(event) => self.local_event(event),
            Msg::Performed(permit, result) => {
                if !self
                    .performing
                    .as_ref()
                    .is_some_and(|current| Arc::ptr_eq(current, &permit))
                {
                    return true;
                }
                self.performing = None;
                self.finish_step(&result);
                self.status = match result {
                    Ok(Performed::Observed) => "已执行，观察到控件值变化".into(),
                    Ok(Performed::Accepted) => "控件已接受操作，效果请在原窗口核对".into(),
                    Err(failure) => failure.0,
                };
                if self.local.is_some() {
                    self.status.push_str("。下一步请重新读取窗口");
                }
            }
            Msg::Settle(tag) => self.settle(tag),
            Msg::Glided { tag, rest } => self.glided(tag, rest),
            Msg::Dialed { tag, sees, result } => self.dialed(tag, sees, result),
            Msg::Said { tag, said } => self.said(tag, said),
            Msg::Sounded { tag, speaking } => self.sounded(tag, speaking),
            Msg::PlaybackTick(tag) => self.playback_tick(tag),
            Msg::Resume(tag) => self.resume(tag),
            Msg::Glance(tag) => self.glance(tag),
            Msg::Looked {
                tag,
                result,
                scan,
                since,
            } => self.looked(tag, result, scan, since),
            Msg::VideoFrame(tag) => self.video_frame(tag),
            Msg::VideoReady(tag, stream) => self.video_ready(tag, stream),
            Msg::NextPlan(tag) => self.next_plan(tag),
            Msg::WatchGrant(tag) => self.watch_grant(tag),
            Msg::AgentUpdated { tag, id, result } => self.job_updated(tag, &id, result),
        }
        true
    }

    fn command(&mut self, command: Command) -> bool {
        if matches!(
            &command,
            Command::Pick
                | Command::SchedulePick
                | Command::ClearTarget
                | Command::AllowInput(false)
                | Command::Capture(_)
                | Command::ToggleShare
                | Command::Reject
        ) {
            self.end_grant();
        }
        match command {
            Command::Local(command) => self.local_command(command),
            Command::Stop if self.local.is_some() => self.reset_local("本机操作已停止，窗口和待审操作已清除"),
            Command::Stop => self.stop(),
            Command::Pick if self.local.is_some() => self.pin_local(),
            Command::ToggleVoice if self.local.is_some() => {
                let revision = self.local.as_ref().unwrap().view.revision;
                self.local_command(LocalCommand::Listen {
                    revision,
                    enabled: self.mode().is_none(),
                });
            }
            Command::Reject if self.local.is_some() => self.reject_local(),
            Command::Confirm(intent) if self.local.is_some() => self.confirm_local(intent),
            Command::Shutdown => {
                self.local = None;
                self.stop();
                self.connector.shutdown();
                return false;
            }
            Command::CheckAccessibility => {
                self.status = if self.platform.permissions.accessibility(true) {
                    "辅助功能可用".into()
                } else {
                    "请为 OpenSkydive 开启辅助功能并重新取点".into()
                };
            }
            Command::Notice(text) => self.status = text,
            _ if self.local.is_some() => self.status = "请先切回桌面助手".into(),
            Command::Pick => self.pick(),
            Command::SchedulePick => {
                let tag = self.tag();
                self.pick_tag = tag;
                self.status = "请将指针移到目标上…".into();
                self.spawn(async move {
                    sleep(PICK_DELAY).await;
                    Msg::PickDue(tag)
                });
            }
            Command::ClearTarget => self.clear_target(),
            Command::Annotate => {
                if let Some(target) = &self.target {
                    let (point, label) = (target.point, target.description.clone());
                    self.annotate(point, &label);
                }
            }
            Command::ToggleVoice => self.toggle_voice(Mode::Dictation),
            Command::ToggleLive => self.toggle_voice(if self.remote.is_some() {
                Mode::Remote
            } else {
                Mode::Live
            }),
            Command::ToggleDuplex => self.toggle_duplex(),
            Command::EndDuplex => {
                if self.live() && self.remote.as_ref().is_some_and(RealtimeAccess::is_comni) {
                    self.stop_voice();
                    self.status = "视频双工已结束".into();
                }
            }
            Command::Realtime(access) => self.choose(access),
            Command::Locale(locale) => self.locale = locale,
            Command::Capture(enabled) => {
                self.clear_target();
                let permissions = &self.platform.permissions;
                self.capture_enabled =
                    enabled && (permissions.screen_capture(false) || permissions.screen_capture(true));
                if enabled && !self.capture_enabled {
                    self.status = "请在系统设置中允许屏幕录制后重新打开应用".into();
                }
            }
            Command::IncludeTarget(yes) => self.include_target = yes,
            Command::WithImage(yes) => {
                // What a share includes was fixed when the user started it.
                if !self.gate.sharing() {
                    self.with_image = yes;
                }
            }
            Command::ToggleShare => self.toggle_share(),
            Command::AllowInput(yes) => self.gate.enable_input(yes),
            Command::Propose { action, text } => {
                if let Some(target) = &self.target {
                    let intent = DesktopIntent {
                        text,
                        ..DesktopIntent::new(target.id.clone(), action)
                    };
                    if let Err(failure) = self.propose(&intent) {
                        self.status = failure.0;
                    }
                }
            }
            Command::Grant(intent) => self.grant(intent),
            Command::TakeOver => self.take_over(true),
            Command::ResumeRemote => self.take_over(false),
            Command::Confirm(intent) => self.confirm(intent),
            Command::Reject => {
                if self.reviewing() {
                    self.cancel_step(ToolStatus::Rejected, "已拒绝操作", true);
                }
                self.gate.reject();
                self.status = "已拒绝操作".into();
            }
            Command::CopyMcpConfig => match self.connector.mcp_config() {
                Some(config) => {
                    self.shell.copy(&config);
                    self.status = "已复制 MCP 配置 · 取点后可共享".into();
                }
                None => self.status = "需要 Node.js 22 或更新版本".into(),
            },
        }
        true
    }

    /// Releases the microphone. Spoken scrolling ends with the session that asked for it,
    /// and the realtime model service is hung up on.
    fn stop_voice(&mut self) {
        if self.mode() == Some(Mode::Controls) {
            self.clear_local_speech();
        }
        self.voice_tag = 0;
        // The microphone goes first: its tap holds the line too.
        self.voice = Voice::Off;
        self.cancel_step(ToolStatus::Interrupted, "实时语音已结束", false);
        self.call = None;
        abort(&mut self.dialing);
        // A Comni session ends with the choice that stood before it.
        if let Some(chosen) = self.stashed.take() {
            self.remote = chosen;
        }
        self.end_glide();
        self.ear = live::Ear::default();
    }

    /// Starts the microphone in `mode`, or stops it when it already runs for the same purpose.
    fn toggle_voice(&mut self, mode: Mode) {
        let was_live = self.live();
        if !matches!(self.voice, Voice::Off) {
            self.stop_voice();
            self.status = if was_live {
                "实时语音已结束"
            } else {
                "听写已停止，确认草稿后发送"
            }
            .into();
            if was_live == (mode != Mode::Dictation) {
                return;
            }
        }
        let tag = self.tag();
        self.voice_tag = tag;
        self.voice = Voice::Starting(mode);
        if mode != Mode::Controls {
            self.dictation.clear();
        }
        if mode == Mode::Remote {
            self.dial(tag);
            return;
        }
        let tx = self.tx.clone();
        let start = self.platform.speech.listen(
            if mode == Mode::Controls { "zh-CN" } else { &self.locale },
            Box::new(move |heard| {
                if let Some(tx) = tx.upgrade() {
                    let _ = tx.send(Msg::Heard { tag, heard });
                }
            }),
        );
        self.dialing = Some(self.spawn(async move {
            Msg::Listening {
                tag,
                result: start.await,
            }
        }));
    }

    /// Ends the Comni session when one runs. Otherwise ends whatever the microphone is on and
    /// starts one, with the chosen service put aside until it ends, however it ends.
    fn toggle_duplex(&mut self) {
        if self.live() && self.remote.as_ref().is_some_and(RealtimeAccess::is_comni) {
            self.stop_voice();
            self.status = "实时语音已结束".into();
            return;
        }
        self.stop_voice();
        if !self.remote.as_ref().is_some_and(RealtimeAccess::is_comni) {
            let chosen = self.remote.replace(RealtimeAccess::comni());
            self.stashed = Some(chosen);
        }
        self.toggle_voice(Mode::Remote);
    }

    fn connect(&mut self, access: Access, done: oneshot::Sender<Result<(), Failure>>) {
        if self.local.is_some() || self.busy || self.connecting || self.active().is_some() {
            let _ = done.send(Err("请先退出本机操控或停止当前任务".into()));
            return;
        }
        self.connecting = true;
        let client = access.client();
        let connector = self.connector.clone();
        let connected = self.link.is_some();
        self.spawn(async move {
            let result = if client == Client::Demo {
                if connected {
                    let _ = connector.disconnect().await;
                }
                Ok(None)
            } else {
                connector.connect(&access).await.map(Some)
            };
            Msg::Connected { client, result, done }
        });
    }

    fn bind(&mut self, client: Client, connection: Option<Connection>) {
        self.stop_voice();
        self.clear_target();
        let binding = match &connection {
            Some(connection) => SessionBinding {
                client_id: client.id().into(),
                session_id: connection.session_id.clone(),
            },
            None => demo_binding(),
        };
        self.session = AgentSession::new(binding);
        self.link = connection.map(|connection| Link {
            key: connection.key,
            images: connection.images,
        });
        self.client = client;
        self.status = format!("已绑定 · {}", client.title());
    }

    fn submit(&mut self, mut text: String) -> bool {
        if self.local.is_some() || self.busy || self.connecting || self.sampling || text.trim().is_empty() {
            return false;
        }
        if self.active().is_some() && self.client != Client::Demo {
            return self.client == Client::Live && self.revise(Revision::Steer, text);
        }
        if !self.live() {
            self.stop_voice();
        }
        let mut image = None;
        let sent = self
            .target
            .as_ref()
            .filter(|_| self.include_target)
            .map(|target| target.id.clone());
        if let (Some(target), Some(link)) = (self.target.as_ref().filter(|_| self.include_target), &self.link) {
            if target.expired() {
                self.clear_target();
                self.status = "目标过期，请重新取点".into();
                return false;
            }
            let actions = if self.gate.allows_input() {
                "highlight,click,type,scrollUp,scrollDown"
            } else {
                "highlight"
            };
            let _ = write!(
                text,
                "\n\n{}\n如需标注或建议单步操作，最后单独一行输出 JSON，允许 action 为 {actions}。输入动作始终限原控件。标注坐标为相对区域左上角的 0 到 1 小数，可省略。示例 {{\"target\":\"{}\",\"action\":\"highlight\",\"label\":\"这里\"}}。type 使用 text 字段。",
                target.context(),
                target.id
            );
            if self.with_image && link.images {
                image = target.image.clone();
            }
        }
        let Some(request) = self.session.submit(&text, image) else {
            return false;
        };
        let (id, prompt, image) = (request.id, request.text.clone(), request.image.clone());
        let work = match &self.link {
            Some(link) => {
                let reply = self.connector.send(&link.key, &prompt, image.as_deref());
                self.spawn(async move {
                    Msg::Replied {
                        request: id,
                        target: sent,
                        result: reply.await.map(Arc::from),
                    }
                })
            }
            None => self.spawn(async move {
                sleep(DEMO_DELAY).await;
                Msg::Replied {
                    request: id,
                    target: sent,
                    result: Ok(prompt),
                }
            }),
        };
        abort(&mut self.running);
        self.running = Some(work);
        self.error.clear();
        self.status = match self.client {
            Client::Demo => "3 秒内可替换或按 Esc 停止".into(),
            client => format!("等待 {} 回复", client.title()),
        };
        self.sent_draft();
        true
    }

    fn replied(&mut self, request: RequestId, target: Option<String>, result: Result<Arc<str>, Failure>) {
        if self.active() != Some(request) {
            return;
        }
        self.finish_delegation(request, Some(&result));
        match result {
            Ok(reply) => {
                self.session.complete(request, reply.clone());
                self.status = if self.client == Client::Demo {
                    "本机回显完成"
                } else {
                    "已收到回复"
                }
                .into();
                let current = self.target.as_ref().map(|held| held.id.as_str());
                if self.client != Client::Demo
                    && target.is_some()
                    && target.as_deref() == current
                    && let Some(intent) = trailing_intent(&reply)
                    && let Err(failure) = self.propose(&intent)
                {
                    self.status = failure.0;
                }
            }
            Err(failure) => {
                self.session.fail(request);
                self.error = failure.0;
                self.status = "请求失败".into();
            }
        }
    }

    fn revise(&mut self, mode: Revision, text: String) -> bool {
        let (Some(request), Some(link)) = (self.active(), &self.link) else {
            return false;
        };
        if text.trim().is_empty() {
            return false;
        }
        let receipt = self.connector.revise(&link.key, mode, &text);
        if self.live() {
            self.sent_draft();
        } else {
            self.stop_voice();
        }
        self.spawn(async move {
            Msg::Revised {
                request,
                result: receipt.await,
                text,
            }
        });
        true
    }

    fn stop(&mut self) {
        let active = self.active().is_some();
        self.session.stop();
        abort(&mut self.running);
        self.stop_voice();
        self.clear_target();
        self.stopped(active, "本地已停止，旧请求和标注已失效");
    }

    /// Reports a local stop and, when a request was running, asks its host to cancel.
    fn stopped(&mut self, active: bool, local: &str) {
        if self.busy {
            return;
        }
        self.status = local.into();
        if let (true, Some(link)) = (active, &self.link) {
            self.busy = true;
            self.status = "本地已停止，等待宿主回执".into();
            let receipt = self.connector.stop(&link.key);
            self.spawn(async move { Msg::Stopped(receipt.await) });
        }
    }

    fn annotate(&mut self, point: Point, label: &str) {
        let tag = self.tag();
        self.annotation_tag = tag;
        self.shell.annotate(point, label);
        self.spawn(async move {
            sleep(ANNOTATION_LIFETIME).await;
            Msg::Dismiss(tag)
        });
    }

    fn dismiss(&mut self) {
        if self.annotation_tag != 0 {
            self.annotation_tag = 0;
            self.shell.clear_annotation();
        }
    }

    fn clear_target(&mut self) {
        if self.executing_remote() {
            // A committed remote input still owes its caller a native result.
            self.cancel_step(ToolStatus::Interrupted, "操作已被取代", true);
        } else if let Some(permit) = self.performing.take() {
            permit.revoke();
        }
        self.pick_tag = 0;
        abort(&mut self.capture);
        self.sampling = false;
        self.gate.stop();
        self.target = None;
        self.dismiss();
        self.with_image = false;
    }

    fn pick(&mut self) {
        if let Err(failure) = self.sample(None) {
            self.status = failure.0;
        }
    }

    /// Makes what is under `at`, or under the pointer, the target in place of any other.
    fn sample(&mut self, at: Option<Point>) -> Result<(), Failure> {
        self.clear_target();
        let native = self.platform.pointer.sample(at)?;
        self.bind_native(native);
        Ok(())
    }

    fn bind_native(&mut self, native: Box<dyn Target>) {
        let id = uuid::Uuid::new_v4().to_string();
        let (point, description) = (native.point(), native.description().to_owned());
        self.gate.bind(&id);
        self.include_target = true;
        self.annotate(point, &description);
        self.status = "已固定指针位置 · 90 秒有效".into();
        let expiring = id.clone();
        self.spawn(async move {
            sleep(TARGET_LIFETIME).await;
            Msg::Expired(expiring)
        });
        if self.capture_enabled && self.platform.permissions.screen_capture(false) {
            self.sampling = true;
            let shot = native.capture();
            let recognizer = self.platform.recognizer.clone();
            let target = id.clone();
            self.capture = Some(self.spawn(async move {
                let result = match shot.await {
                    Ok(jpeg) => spawn_blocking(move || recognizer.recognize(&jpeg).map(|words| (jpeg, words)))
                        .await
                        .unwrap_or_else(|_| Err("文字识别未完成".into())),
                    Err(failure) => Err(failure),
                };
                Msg::Captured { target, result }
            }));
        }
        self.target = Some(Held {
            id,
            region: native.region(),
            native: Some(native),
            point,
            description,
            expires: Instant::now() + TARGET_LIFETIME,
            image: None,
            words: String::new(),
        });
    }

    fn toggle_share(&mut self) {
        if self.gate.sharing() {
            self.gate.share(false);
            self.status = "MCP 共享已撤销".into();
            return;
        }
        if let Some(target) = &self.target {
            let target = target.id.clone();
            let opened = self.connector.share();
            self.spawn(async move {
                Msg::Shared {
                    target,
                    result: opened.await,
                }
            });
        }
    }

    fn tool(&mut self, call: ToolCall) -> Result<ToolReply, Failure> {
        let Some(target) = self
            .target
            .as_ref()
            .filter(|target| !target.expired() && !self.sampling)
        else {
            return Err("请先在 OpenSkydive 取点并共享".into());
        };
        if call.tool == "openskydive_context" && self.gate.claim(&call.channel) {
            let image = target.image.clone().filter(|_| self.with_image);
            return Ok(ToolReply {
                text: target.context(),
                image,
            });
        }
        if !self.gate.authorized(&call.channel) || call.target.as_deref() != Some(target.id.as_str()) {
            return Err("目标或共享通道已失效".into());
        }
        let action = match call.tool.as_str() {
            "openskydive_highlight" => Some(DesktopAction::Highlight),
            "openskydive_propose" => call.action.as_deref().and_then(action),
            _ => None,
        }
        .ok_or_else(|| Failure::from("未知操作"))?;
        let intent = DesktopIntent {
            target: target.id.clone(),
            action,
            x: call.x,
            y: call.y,
            label: call.label,
            text: call.text,
            expected: None,
        };
        self.propose(&intent)?;
        let text = if action == DesktopAction::Highlight {
            "已显示标注"
        } else {
            "已提交用户审核，尚未执行"
        };
        Ok(ToolReply {
            text: text.into(),
            image: None,
        })
    }

    fn propose(&mut self, intent: &DesktopIntent) -> Result<(), Failure> {
        self.stage(intent, true)
    }

    fn stage(&mut self, intent: &DesktopIntent, reveal: bool) -> Result<(), Failure> {
        let refused = || Failure::from("请检查目标、单步模式和待确认操作");
        if intent.action == DesktopAction::Replace {
            return Err("替换或清空输入框只能在本机操控中发起".into());
        }
        let target = self
            .target
            .as_ref()
            .filter(|target| !target.expired())
            .ok_or_else(refused)?;
        if !self.gate.propose(intent) {
            return Err(refused());
        }
        if intent.action == DesktopAction::Highlight {
            let point = target.annotation_point(intent);
            let label = intent.label.clone().unwrap_or_else(|| target.description.clone());
            self.annotate(point, &label);
            self.status = "已标注目标".into();
        } else {
            self.status = "确认后仅执行这一步".into();
            if reveal {
                self.shell.reveal();
            }
        }
        Ok(())
    }

    fn confirm(&mut self, intent: DesktopIntent) {
        if self.performing.is_some() {
            self.status = "上一步还在执行，请稍后再确认".into();
            return;
        }
        if self.reviewing() && !self.screen_matches() {
            self.cancel_step(ToolStatus::Stale, "屏幕已切换，请重新观察", true);
            return;
        }
        match &self.target {
            None => return,
            Some(held) if held.native.is_none() => {
                self.status = "上一步还在执行，请稍后再确认".into();
                return;
            }
            Some(_) => {}
        }
        if !self.gate.consume(&intent) {
            return;
        }
        let Some(held) = self.target.take() else { return };
        self.clear_target();
        let expired = held.expired();
        let Some(native) = held.native.filter(|_| !expired) else {
            self.status = "目标已过期，请重新取点".into();
            return;
        };
        if let Some(call) = &mut self.call {
            call.approve(&intent.target);
        }
        self.perform(native, intent);
    }

    fn perform(&mut self, native: Box<dyn Target>, intent: DesktopIntent) {
        let select = self.executing_remote() && self.call.as_ref().is_some_and(|c| c.plan.is_some());
        self.dispatch(move |permit| {
            if select {
                return native.select(permit);
            }
            let input = match intent.action {
                DesktopAction::Click => Input::Click,
                DesktopAction::Type => Input::Type(intent.text.as_deref().unwrap_or_default()),
                DesktopAction::ScrollUp => Input::ScrollUp,
                DesktopAction::ScrollDown => Input::ScrollDown,
                DesktopAction::Highlight => return Err("标注无需执行".into()),
                DesktopAction::Replace => return Err("替换需要先核对原内容".into()),
            };
            native.perform(input, permit)
        });
    }

    fn dispatch(&mut self, action: impl FnOnce(&Permit) -> Result<Performed, Failure> + Send + 'static) {
        let permit = Arc::new(self.input_permit());
        self.performing = Some(permit.clone());
        let dispatch = permit.clone();
        self.status = "正在核验并执行这一步…".into();
        let performed = spawn_blocking(move || action(&dispatch));
        self.spawn(async move { Msg::Performed(permit, performed.await.unwrap_or_else(|_| Err("操作未完成".into()))) });
    }
}
