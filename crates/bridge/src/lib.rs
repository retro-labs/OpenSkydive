// SPDX-License-Identifier: GPL-3.0-only

//! Runs `Integrations/bridge.mjs` under Node.js and speaks its line-delimited JSON protocol.
//!
//! The wire format is fixed by `protocol/openskydive.schema.json`. The child starts on first
//! use and is replaced after it exits. Closing its input lets it cancel and clean up by itself.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use openskydive_core::{Failure, ToolStatus};
use openskydive_engine::{
    Access, Connection, Connector, ControlDelta, HostSession, Line, Listener, Provider, Realtime, Revision, Said,
    Setup, Tool, ToolCall, ToolReply,
};
use openskydive_platform::BoxFuture;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::{mpsc, oneshot};

const LINE_LIMIT: u64 = 12_000_000;

#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "method", rename_all = "lowercase")]
enum Request {
    Sessions,
    Desktop,
    Disconnect,
    Connect {
        #[serde(flatten)]
        access: Access,
    },
    Send {
        binding: String,
        text: String,
        /// Base64 JPEG.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
    },
    Steer {
        binding: String,
        text: String,
    },
    Queue {
        binding: String,
        text: String,
    },
    Stop {
        binding: String,
    },
    /// The reply to a desktop event.
    Answer {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        text: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        image: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        error: Option<String>,
    },
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
struct Envelope<T = Request> {
    id: String,
    #[serde(flatten)]
    request: T,
}

fn empty(text: &&str) -> bool {
    text.is_empty()
}

/// Opens a session with a realtime model service. Answered once the service is ready.
#[derive(Serialize)]
#[serde(tag = "method", rename = "realtime", rename_all = "camelCase")]
struct Dial<'a> {
    session: &'a str,
    provider: Provider,
    key: &'a str,
    /// Sample rate of the sound that follows.
    rate: u32,
    #[serde(skip_serializing_if = "empty")]
    model: &'a str,
    #[serde(skip_serializing_if = "empty")]
    base_url: &'a str,
    instructions: &'a str,
    tools: &'a [Tool],
}

/// What flows into an open realtime session. These lines carry no id and are never answered.
#[derive(Serialize)]
#[serde(tag = "method", rename_all = "lowercase")]
enum Note<'a> {
    Task {
        session: &'a str,
        turn: &'a str,
        text: &'a str,
    },
    /// Base64 of 16-bit little-endian mono samples.
    Audio {
        session: &'a str,
        data: String,
    },
    /// Base64 JPEG.
    Frame {
        session: &'a str,
        data: String,
        observation: &'a str,
    },
    Result {
        session: &'a str,
        call: &'a str,
        name: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<ToolStatus>,
        #[serde(skip_serializing_if = "Option::is_none")]
        observation: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        controls: Option<&'a ControlDelta>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<&'a str>,
    },
    Played {
        session: &'a str,
        samples: usize,
        interrupt: bool,
    },
    Hangup {
        session: &'a str,
    },
}

/// A response to a request, or an event when `event` is set: a desktop tool call, or
/// something from a realtime session.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Incoming {
    id: Option<String>,
    error: Option<String>,
    event: Option<String>,
    text: Option<String>,
    binding: Option<String>,
    session_id: Option<String>,
    images: Option<bool>,
    sessions: Option<Vec<HostSession>>,
    tool: Option<String>,
    channel: Option<String>,
    target: Option<String>,
    action: Option<String>,
    x: Option<f64>,
    y: Option<f64>,
    label: Option<String>,
    session: Option<String>,
    kind: Option<String>,
    turn: Option<String>,
    call: Option<String>,
    name: Option<String>,
    arguments: Option<serde_json::Value>,
    /// Base64 of Comni's voice, in a `playback` event.
    data: Option<String>,
    wall_ms: Option<u32>,
    decode_ms: Option<u32>,
    vision_tokens: Option<u32>,
    dropped_input: Option<u32>,
}

type Handler = Arc<dyn Fn(ToolCall) -> BoxFuture<'static, Result<ToolReply, Failure>> + Send + Sync>;
type Waiters = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Incoming, Failure>>>>>;
/// Who hears each open realtime session, by session id.
type Listeners = Mutex<HashMap<String, Arc<dyn Fn(Said) + Send + Sync>>>;

// Bound queued real-time payloads by bytes without making a microphone callback wait
// or dropping a picture while still sending the matching tool result.
const STREAM_BUDGET: usize = 4 * 1024 * 1024;
type Outgoing = (String, Option<tokio::sync::OwnedSemaphorePermit>);
struct Process {
    lines: mpsc::UnboundedSender<Outgoing>,
    stream_budget: Arc<tokio::sync::Semaphore>,
    waiting: Waiters,
}

struct Inner {
    directory: PathBuf,
    environment: Vec<(OsString, OsString)>,
    process: Mutex<Option<Process>>,
    handler: Mutex<Option<Handler>>,
    listeners: Listeners,
}

#[derive(Clone)]
pub struct Bridge(Arc<Inner>);

/// What a realtime event line says. `None` for one this version does not know.
fn said(event: Incoming) -> Option<Said> {
    Some(match event.kind?.as_str() {
        "heard" => Said::Heard(event.text?),
        "reply" => Said::Reply(event.text?),
        "localReply" => Said::LocalReply {
            turn: event.turn?,
            text: event.text?,
        },
        "playback" => {
            let bytes = STANDARD.decode(event.data?).ok()?;
            if bytes.is_empty() || !bytes.len().is_multiple_of(4) || bytes.len() > 24_000 * 4 {
                return None;
            }
            Said::Playback(bytes)
        }
        "timing" => Said::Timing {
            wall_ms: event.wall_ms?,
            decode_ms: event.decode_ms?,
            vision_tokens: event.vision_tokens?,
            dropped_input: event.dropped_input?,
        },
        "call" => Said::Call {
            id: event.call?,
            name: event.name?,
            arguments: event.arguments?,
        },
        "cancel" => Said::Cancel(event.call?),
        "turn" => Said::TurnEnded,
        "closed" => Said::Closed(event.error.map(Failure)),
        _ => return None,
    })
}

fn exited() -> Failure {
    "连接器已退出，请重新连接".into()
}

/// Where a desktop app finds Node.js and the agent command-line clients. Applications started
/// from the Finder do not inherit the shell's PATH, so the usual install locations are added.
fn search_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|path| {
            std::env::split_paths(&path)
                .filter(|entry| entry.is_absolute())
                .collect()
        })
        .unwrap_or_default();
    if cfg!(unix)
        && let Some(home) = std::env::home_dir()
    {
        paths.extend(["/opt/homebrew/bin", "/usr/local/bin"].map(PathBuf::from));
        paths.extend([".local/bin", ".trae/bin", ".qoder/bin"].map(|entry| home.join(entry)));
        let nvm = home.join(".nvm/versions/node");
        let mut versions: Vec<(Vec<u32>, PathBuf)> = std::fs::read_dir(&nvm)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| {
                let name = entry.file_name();
                let numbers = name
                    .to_string_lossy()
                    .trim_start_matches('v')
                    .split('.')
                    .flat_map(str::parse)
                    .collect();
                (numbers, entry.path().join("bin"))
            })
            .collect();
        versions.sort_by(|a, b| b.0.cmp(&a.0));
        paths.extend(versions.into_iter().map(|(_, path)| path));
    }
    paths
}

fn node(paths: &[PathBuf]) -> Option<PathBuf> {
    let name = if cfg!(windows) { "node.exe" } else { "node" };
    paths.iter().map(|path| path.join(name)).find(|path| path.is_file())
}

impl Bridge {
    /// `directory` holds `bridge.mjs` and `mcp.mjs`.
    pub fn new(directory: PathBuf) -> Self {
        Self(Arc::new(Inner {
            directory,
            environment: Vec::new(),
            process: Mutex::default(),
            handler: Mutex::default(),
            listeners: Mutex::default(),
        }))
    }

    /// Adds a variable to the connector's environment. Call before the first request.
    pub fn env(mut self, key: impl Into<OsString>, value: impl Into<OsString>) -> Self {
        let inner = Arc::get_mut(&mut self.0).expect("configured before sharing");
        inner.environment.push((key.into(), value.into()));
        self
    }

    /// Installs the receiver for desktop tool calls from local MCP processes.
    pub fn serve(
        &self,
        handler: impl Fn(ToolCall) -> BoxFuture<'static, Result<ToolReply, Failure>> + Send + Sync + 'static,
    ) {
        *self.0.handler.lock().unwrap() = Some(Arc::new(handler));
    }

    /// Sends a request and resolves with its answer. The line is written out here, so the
    /// request may borrow.
    fn call(&self, request: impl Serialize) -> BoxFuture<'static, Result<Incoming, Failure>> {
        let inner = self.0.clone();
        let id = uuid::Uuid::new_v4().to_string();
        let line = serde_json::to_string(&Envelope {
            id: id.clone(),
            request,
        });
        Box::pin(async move {
            let line = line.map_err(|_| Failure::from("无法编码连接器请求"))?;
            let answer = {
                let mut slot = inner.process.lock().unwrap();
                let process = match &mut *slot {
                    Some(process) => process,
                    empty => empty.insert(inner.start()?),
                };
                let (done, answer) = oneshot::channel();
                process.waiting.lock().unwrap().insert(id, done);
                process.lines.send((line, None)).map_err(|_| exited())?;
                answer
            };
            answer.await.map_err(|_| exited())?
        })
    }
}

impl Inner {
    /// Writes a line that expects no answer, when the connector runs. It is not started for one.
    fn note(&self, note: &Note<'_>) {
        let Ok(line) = serde_json::to_string(note) else { return };
        let slot = self.process.lock().unwrap();
        let Some(process) = slot.as_ref() else {
            return;
        };
        let session = match note {
            Note::Hangup { .. } => {
                let _ = process.lines.send((line, None));
                return;
            }
            Note::Task { session, .. }
            | Note::Audio { session, .. }
            | Note::Frame { session, .. }
            | Note::Played { session, .. }
            | Note::Result { session, .. } => *session,
        };
        // A dropped picture closes the stream immediately. A smaller matching result
        // must not slip through while the engine is still processing the close event.
        let mut listeners = self.listeners.lock().unwrap();
        if !listeners.contains_key(session) {
            return;
        }
        let Ok(permit) = process
            .stream_budget
            .clone()
            .try_acquire_many_owned(line.len().min(STREAM_BUDGET + 1) as u32)
        else {
            let notify = listeners.remove(session);
            drop(listeners);
            drop(slot);
            if let Some(notify) = notify {
                notify(Said::Closed(Some("实时连接器积压过多，通话已结束".into())));
            }
            return;
        };
        let _ = process.lines.send((line, Some(permit)));
    }

    /// Passes a realtime event to whoever opened its session.
    fn hear(&self, mut event: Incoming) {
        let Some(session) = event.session.take() else { return };
        let Some(said) = said(event) else { return };
        let listener = {
            let mut listeners = self.listeners.lock().unwrap();
            if matches!(said, Said::Closed(_)) {
                listeners.remove(&session)
            } else {
                listeners.get(&session).cloned()
            }
        };
        // Called without the lock: the listener may hang up, which takes it again.
        if let Some(listener) = listener {
            listener(said);
        }
    }

    fn start(self: &Arc<Self>) -> Result<Process, Failure> {
        let paths = search_paths();
        let node = node(&paths).ok_or_else(|| Failure::from("找不到 Node.js，请安装 Node.js 22 或更新版本"))?;
        let mut command = Command::new(node);
        command
            .arg(self.directory.join("bridge.mjs"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        if let Ok(path) = std::env::join_paths(&paths) {
            command.env("PATH", path);
        }
        command.envs(self.environment.iter().map(|(key, value)| (key, value)));
        #[cfg(windows)]
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        let mut child = command
            .spawn()
            .map_err(|error| Failure(format!("无法启动连接器 · {error}")))?;
        let (mut input, output) = (child.stdin.take().expect("piped"), child.stdout.take().expect("piped"));

        let (lines, mut outgoing) = mpsc::unbounded_channel::<Outgoing>();
        tokio::spawn(async move {
            // Ends when every sender is gone, which closes the child's input.
            while let Some((mut line, _budget)) = outgoing.recv().await {
                line.push('\n');
                if input.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let waiting = Waiters::default();
        tokio::spawn(self.clone().read(child, output, lines.downgrade(), waiting.clone()));
        Ok(Process {
            lines,
            waiting,
            stream_budget: Arc::new(tokio::sync::Semaphore::new(STREAM_BUDGET)),
        })
    }

    async fn read(
        self: Arc<Self>,
        mut child: Child,
        output: ChildStdout,
        lines: mpsc::WeakUnboundedSender<Outgoing>,
        waiting: Waiters,
    ) {
        let mut reader = BufReader::new(output);
        let mut line = Vec::new();
        // A line that is too long or not protocol JSON ends the child. A closed output means it left.
        let violated = loop {
            line.clear();
            match (&mut reader).take(LINE_LIMIT).read_until(b'\n', &mut line).await {
                Ok(0) | Err(_) => break false,
                Ok(_) if line.last() != Some(&b'\n') => break true,
                Ok(_) => {}
            }
            let Ok(incoming) = serde_json::from_slice::<Incoming>(&line) else {
                break true;
            };
            if incoming.event.as_deref() == Some("realtime") {
                self.hear(incoming);
            } else if incoming.event.as_deref() == Some("desktop") {
                let handler = self.handler.lock().unwrap().clone();
                let lines = lines.clone();
                tokio::spawn(async move {
                    if let (Some(line), Some(lines)) = (answer(incoming, handler).await, lines.upgrade()) {
                        let _ = lines.send((line, None));
                    }
                });
            } else if let Some(waiter) = incoming.id.as_ref().and_then(|id| waiting.lock().unwrap().remove(id)) {
                let _ = waiter.send(match incoming.error {
                    Some(message) => Err(Failure(message)),
                    None => Ok(incoming),
                });
            }
        };
        {
            let mut slot = self.process.lock().unwrap();
            if slot
                .as_ref()
                .is_some_and(|process| Arc::ptr_eq(&process.waiting, &waiting))
            {
                *slot = None;
            }
            // Dropping the waiters reports the exit to every pending call.
            waiting.lock().unwrap().clear();
        }
        // Realtime sessions lived in the connector and ended with it.
        let orphaned: Vec<_> = self.listeners.lock().unwrap().drain().collect();
        for (_, listener) in orphaned {
            listener(Said::Closed(Some(exited())));
        }
        if violated {
            let _ = child.kill().await;
        } else {
            let _ = child.wait().await;
        }
    }
}

async fn answer(event: Incoming, handler: Option<Handler>) -> Option<String> {
    let id = event.id?;
    let result = match (event.tool, event.channel, handler) {
        (_, _, None) => Err("桌面服务不可用".into()),
        (Some(tool), Some(channel), Some(handler)) => {
            let call = ToolCall {
                tool,
                channel,
                target: event.target,
                action: event.action,
                x: event.x,
                y: event.y,
                label: event.label,
                text: event.text,
            };
            handler(call).await
        }
        _ => Err("请先在 OpenSkydive 取点并共享".into()),
    };
    let request = match result {
        Ok(reply) => Request::Answer {
            text: Some(reply.text),
            image: reply.image.map(|jpeg| STANDARD.encode(jpeg)),
            error: None,
        },
        Err(failure) => Request::Answer {
            text: None,
            image: None,
            error: Some(failure.0),
        },
    };
    serde_json::to_string(&Envelope { id, request }).ok()
}

fn mcp_config(node: &Path, script: &Path) -> Option<String> {
    let config = serde_json::json!({ "mcpServers": { "openskydive": { "command": node, "args": [script] } } });
    serde_json::to_string_pretty(&config).ok()
}

/// One open realtime session in the connector.
struct Wire {
    inner: Arc<Inner>,
    session: String,
}

impl Line for Wire {
    fn task(&self, turn: &str, text: &str) {
        self.inner.note(&Note::Task {
            session: &self.session,
            turn,
            text,
        });
    }
    fn audio(&self, samples: &[i16]) {
        let bytes: Vec<u8> = samples.iter().flat_map(|sample| sample.to_le_bytes()).collect();
        self.inner.note(&Note::Audio {
            session: &self.session,
            data: STANDARD.encode(bytes),
        });
    }

    fn frame(&self, jpeg: &[u8], observation: &str) {
        self.inner.note(&Note::Frame {
            session: &self.session,
            data: STANDARD.encode(jpeg),
            observation,
        });
    }

    fn played(&self, samples: usize, interrupt: bool) {
        self.inner.note(&Note::Played {
            session: &self.session,
            samples,
            interrupt,
        });
    }

    fn answer(
        &self,
        call: &str,
        name: &str,
        outcome: Result<&str, &str>,
        status: Option<ToolStatus>,
        observation: Option<&str>,
        controls: Option<&ControlDelta>,
    ) {
        self.inner.note(&Note::Result {
            session: &self.session,
            call,
            name,
            status,
            observation,
            controls,
            output: outcome.ok(),
            error: outcome.err(),
        });
    }
}

impl Drop for Wire {
    fn drop(&mut self) {
        // The listener goes first, so nothing is heard after the hang-up.
        self.inner.listeners.lock().unwrap().remove(&self.session);
        self.inner.note(&Note::Hangup { session: &self.session });
    }
}

impl Realtime for Bridge {
    fn open(&self, setup: Setup, listener: Listener) -> BoxFuture<'static, Result<Arc<dyn Line>, Failure>> {
        let wire = Wire {
            inner: self.0.clone(),
            session: uuid::Uuid::new_v4().to_string(),
        };
        // Registered before the request leaves, so no event can arrive unheard. Dropping the
        // wire on a failed or abandoned start takes it out again.
        (self.0.listeners.lock().unwrap()).insert(wire.session.clone(), Arc::from(listener));
        let access = &setup.access;
        let call = self.call(Dial {
            session: &wire.session,
            provider: access.provider,
            key: &access.key,
            rate: access.provider.rate(),
            model: &access.model,
            base_url: &access.base_url,
            instructions: &setup.instructions,
            tools: &setup.tools,
        });
        Box::pin(async move {
            call.await?;
            Ok(Arc::new(wire) as Arc<dyn Line>)
        })
    }
}

impl Connector for Bridge {
    fn sessions(&self) -> BoxFuture<'static, Result<Vec<HostSession>, Failure>> {
        let call = self.call(Request::Sessions);
        Box::pin(async move { Ok(call.await?.sessions.unwrap_or_default()) })
    }

    fn connect(&self, access: &Access) -> BoxFuture<'static, Result<Connection, Failure>> {
        let call = self.call(Request::Connect { access: access.clone() });
        Box::pin(async move {
            let reply = call.await?;
            match (reply.session_id, reply.binding) {
                (Some(session_id), Some(key)) => Ok(Connection {
                    session_id,
                    key,
                    images: reply.images == Some(true),
                }),
                _ => Err("未取得绑定信息".into()),
            }
        })
    }

    fn disconnect(&self) -> BoxFuture<'static, Result<(), Failure>> {
        let call = self.call(Request::Disconnect);
        Box::pin(async move { call.await.map(|_| ()) })
    }

    fn send(&self, key: &str, text: &str, image: Option<&[u8]>) -> BoxFuture<'static, Result<String, Failure>> {
        let image = image.map(|jpeg| STANDARD.encode(jpeg));
        let call = self.call(Request::Send {
            binding: key.to_owned(),
            text: text.to_owned(),
            image,
        });
        Box::pin(async move { Ok(call.await?.text.unwrap_or_default()) })
    }

    fn revise(&self, key: &str, mode: Revision, text: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        let (binding, text) = (key.to_owned(), text.to_owned());
        let call = self.call(match mode {
            Revision::Steer => Request::Steer { binding, text },
            Revision::Queue => Request::Queue { binding, text },
        });
        Box::pin(async move { Ok(call.await?.text) })
    }

    fn stop(&self, key: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        let call = self.call(Request::Stop {
            binding: key.to_owned(),
        });
        Box::pin(async move { Ok(call.await?.text) })
    }

    fn share(&self) -> BoxFuture<'static, Result<(), Failure>> {
        let call = self.call(Request::Desktop);
        Box::pin(async move { call.await.map(|_| ()) })
    }

    fn mcp_config(&self) -> Option<String> {
        mcp_config(&node(&search_paths())?, &self.0.directory.join("mcp.mjs"))
    }

    fn shutdown(&self) {
        *self.0.process.lock().unwrap() = None;
    }
}

#[cfg(test)]
mod tests {
    use openskydive_core::Failure;
    use openskydive_engine::{Provider, Said, Tool};
    use serde::Deserialize;
    use serde_json::{Value, json};

    use super::{Dial, Envelope, Incoming, Note, said};

    #[test]
    fn a_stalled_connector_bounds_media_and_closes_only_the_congested_session() {
        use std::sync::{Arc, Mutex};
        let bridge = super::Bridge::new(std::path::PathBuf::new());
        let (lines, mut queue) = tokio::sync::mpsc::unbounded_channel();
        *bridge.0.process.lock().unwrap() = Some(super::Process {
            lines,
            waiting: Default::default(),
            stream_budget: Arc::new(tokio::sync::Semaphore::new(80)),
        });
        let events = Arc::new(Mutex::new(Vec::new()));
        let closed = events.clone();
        bridge
            .0
            .listeners
            .lock()
            .unwrap()
            .insert("s1".into(), Arc::new(move |s| closed.lock().unwrap().push(s)));
        for _ in 0..3 {
            bridge.0.note(&Note::Audio {
                session: "s1",
                data: "AAAA".into(),
            });
        }
        assert!(matches!(events.lock().unwrap().as_slice(), [Said::Closed(Some(_))]));
        assert!(queue.try_recv().unwrap().0.contains("audio"));
        // Space is available again, but s1 cannot send any more media or results.
        bridge.0.listeners.lock().unwrap().insert("s2".into(), Arc::new(|_| {}));
        for session in ["s1", "s2"] {
            bridge.0.note(&Note::Audio {
                session,
                data: "AAAA".into(),
            });
        }
        bridge.0.note(&Note::Hangup { session: "s1" });
        assert!(queue.try_recv().unwrap().0.contains("s2"));
        assert!(queue.try_recv().unwrap().0.contains("hangup"));
        assert!(queue.try_recv().is_err());
    }

    #[derive(Deserialize)]
    struct Sample {
        valid: bool,
        value: Value,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Samples {
        bridge_request: Vec<Sample>,
        bridge_response: Vec<Sample>,
        bridge_event: Vec<Sample>,
        realtime_request: Vec<Sample>,
        realtime_event: Vec<Sample>,
        comni_request: Vec<Sample>,
        comni_event: Vec<Sample>,
    }

    fn valid(samples: Vec<Sample>) -> impl Iterator<Item = Value> {
        samples
            .into_iter()
            .filter(|sample| sample.valid)
            .map(|sample| sample.value)
    }

    /// The Node.js tests check the same samples against the JSON schema.
    #[test]
    fn requests_and_responses_agree_with_the_protocol_samples() {
        let samples: Samples = serde_json::from_str(include_str!("../../../protocol/samples.json")).unwrap();
        for value in valid(samples.bridge_request) {
            let request: Envelope = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(serde_json::to_value(&request).unwrap(), value);
        }
        for value in valid(samples.bridge_response) {
            let response: Incoming = serde_json::from_value(value.clone()).unwrap();
            assert_eq!(response.event, None, "{value}");
            assert_eq!(response.error.is_some(), value.get("error").is_some());
        }
        for value in valid(samples.bridge_event) {
            let event: Incoming = serde_json::from_value(value.clone()).unwrap();
            assert!(
                event.event.is_some() && event.tool.is_some() && event.channel.is_some(),
                "{value}"
            );
        }
    }

    /// What Rust writes for Comni is the valid sample, and what the connector sends for it is
    /// read as the engine expects. The invalid ones are the connector's to refuse.
    #[test]
    fn comni_lines_are_the_protocol_samples() {
        let samples: Samples = serde_json::from_str(include_str!("../../../protocol/samples.json")).unwrap();
        let request = Dial {
            session: "s1",
            provider: Provider::Comni,
            key: "",
            rate: Provider::Comni.rate(),
            model: "",
            base_url: "",
            instructions: "你是屏幕助手，回答简短",
            tools: &[],
        };
        let written = serde_json::to_value(Envelope {
            id: "c1".into(),
            request,
        })
        .unwrap();
        assert_eq!(valid(samples.comni_request).collect::<Vec<_>>(), [written]);

        let heard: Vec<Option<Said>> = valid(samples.comni_event)
            .map(|value| said(serde_json::from_value::<Incoming>(value).unwrap()))
            .collect();
        assert_eq!(
            heard,
            [
                Some(Said::Reply("这是一个表格".into())),
                Some(Said::Playback(vec![0, 0, 0, 0, 0, 0, 0, 63])),
                Some(Said::Timing {
                    wall_ms: 450,
                    decode_ms: 310,
                    vision_tokens: 64,
                    dropped_input: 0
                }),
                Some(Said::TurnEnded),
                Some(Said::Closed(Some(Failure(
                    "Comni 已断开 · 上下文已满，请重新开始".into()
                )))),
            ]
        );
    }

    #[test]
    fn the_voice_of_comni_is_heard_as_it_came() {
        let event = |value: Value| said(serde_json::from_value::<Incoming>(value).unwrap());
        assert_eq!(
            event(json!({ "event": "realtime", "session": "s1", "kind": "playback", "data": "AACAPw==" })),
            Some(Said::Playback(1f32.to_le_bytes().to_vec()))
        );
        // A voice without sound is nothing to play.
        assert_eq!(
            event(json!({ "event": "realtime", "session": "s1", "kind": "playback" })),
            None
        );
    }

    fn dial<'a>(id: &str, session: &'a str, provider: Provider, model: &'a str, tools: &'a [Tool]) -> Value {
        let request = Dial {
            session,
            provider,
            key: if provider == Provider::Minicpm { "" } else { "sample" },
            rate: provider.rate(),
            model,
            base_url: if model.is_empty() {
                ""
            } else {
                "https://api.openai.com/v1"
            },
            instructions: "你是屏幕助手",
            tools,
        };
        serde_json::to_value(Envelope { id: id.into(), request }).unwrap()
    }

    /// The valid samples are exactly what this side writes, and the Node.js tests hold them
    /// against the schema the connector reads by.
    #[test]
    fn realtime_lines_are_the_protocol_samples() {
        let samples: Samples = serde_json::from_str(include_str!("../../../protocol/samples.json")).unwrap();
        let scroll = [Tool {
            name: "scroll",
            description: "滚动页面",
            parameters: Some(json!({ "type": "object", "properties": {}, "required": [] })),
        }];
        let refresh = [Tool {
            name: "refresh",
            description: "刷新页面",
            parameters: None,
        }];
        let result = |output, error| Note::Result {
            controls: None,
            session: "s1",
            call: "c1",
            name: "scroll",
            status: None,
            observation: None,
            output,
            error,
        };
        let note = |note: Note<'_>| serde_json::to_value(note).unwrap();
        let written = [
            dial("r1", "s1", Provider::Gemini, "", &[]),
            dial("r2", "s2", Provider::Openai, "gpt-realtime-2.1", &scroll),
            dial("r6", "s3", Provider::Gemini, "", &refresh),
            dial("r7", "s4", Provider::Minicpm, "", &[]),
            note(Note::Task {
                session: "s4",
                turn: "t12",
                text: "勾选华南",
            }),
            note(Note::Audio {
                session: "s1",
                data: "AAA=".into(),
            }),
            note(Note::Frame {
                session: "s1",
                data: "QQ==".into(),
                observation: "1.0.2",
            }),
            note(Note::Result {
                controls: None,
                session: "s1",
                call: "c2",
                name: "propose",
                status: Some(openskydive_core::ToolStatus::Observed),
                observation: Some("1.0.2"),
                output: Some("观察到控件值变化"),
                error: None,
            }),
            note(Note::Result {
                controls: None,
                session: "s1",
                call: "c3",
                name: "ask_agent",
                status: Some(openskydive_core::ToolStatus::Completed),
                observation: None,
                output: Some("Agent 已完成"),
                error: None,
            }),
            note(Note::Result {
                session: "s1",
                call: "read",
                name: "observe",
                status: Some(openskydive_core::ToolStatus::Ready),
                observation: Some("1.0.3"),
                controls: Some(&openskydive_engine::ControlDelta {
                    base: Some("1.0.2".into()),
                    partial: false,
                    removed: vec!["c1".into()],
                    upsert: vec![openskydive_engine::LiveControl {
                        id: "c2".into(),
                        role: "复选框".into(),
                        name: "华南区".into(),
                        x: 200,
                        y: 400,
                        actions: vec![openskydive_core::DesktopAction::Click],
                    }],
                }),
                output: Some("已刷新画面"),
                error: None,
            }),
            note(Note::Result {
                session: "s1",
                call: "bg",
                name: "ask_agent",
                status: Some(openskydive_core::ToolStatus::Running),
                observation: None,
                controls: None,
                output: Some("job-1"),
                error: None,
            }),
            note(result(Some("正在向下滚动"), None)),
            note(result(None, Some("滚动需要辅助功能权限"))),
            note(Note::Played {
                session: "s1",
                samples: 2400,
                interrupt: false,
            }),
            note(Note::Hangup { session: "s1" }),
        ];
        assert_eq!(valid(samples.realtime_request).collect::<Vec<_>>(), written);

        let heard: Vec<Said> = valid(samples.realtime_event)
            .map(|value| {
                let event: Incoming = serde_json::from_value(value.clone()).unwrap();
                assert_eq!(
                    (event.event.as_deref(), event.session.as_deref()),
                    (Some("realtime"), Some("s1"))
                );
                said(event).unwrap_or_else(|| panic!("{value}"))
            })
            .collect();
        assert_eq!(
            heard,
            [
                Said::Heard("向下滚动".into()),
                Said::Reply("好的".into()),
                Said::LocalReply {
                    turn: "t12".into(),
                    text: "已核验".into()
                },
                Said::Call {
                    id: "c1".into(),
                    name: "scroll".into(),
                    arguments: json!({ "direction": "down" }),
                },
                Said::Call {
                    id: "c2".into(),
                    name: "propose".into(),
                    arguments: json!({"observation":"1.0.1","x":500,"y":300,"action":"click"})
                },
                Said::Call {
                    id: "pick".into(),
                    name: "propose".into(),
                    arguments: json!({"observation":"1.0.3","control":"c2","action":"click"})
                },
                Said::Call {
                    id: "t12-select".into(),
                    name: "select".into(),
                    arguments: json!({"observation":"1.0.3","controls":["c2","c5"]})
                },
                Said::Call {
                    id: "job".into(),
                    name: "agent_status".into(),
                    arguments: json!({"job":"job-1","wait":true})
                },
                Said::Cancel("c1".into()),
                Said::TurnEnded,
                Said::Closed(None),
                Said::Closed(Some(Failure("Gemini Live 已断开 · 密钥无效".into()))),
            ]
        );
    }
}
