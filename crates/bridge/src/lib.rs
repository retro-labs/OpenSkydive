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
use openskydive_core::Failure;
use openskydive_engine::{Access, Connection, Connector, HostSession, Revision, ToolCall, ToolReply};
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
struct Envelope {
    id: String,
    #[serde(flatten)]
    request: Request,
}

/// A response to a request, or a desktop event when `event` is set.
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
}

type Handler = Arc<dyn Fn(ToolCall) -> BoxFuture<'static, Result<ToolReply, Failure>> + Send + Sync>;
type Waiters = Arc<Mutex<HashMap<String, oneshot::Sender<Result<Incoming, Failure>>>>>;

struct Process {
    lines: mpsc::UnboundedSender<String>,
    waiting: Waiters,
}

struct Inner {
    directory: PathBuf,
    environment: Vec<(OsString, OsString)>,
    process: Mutex<Option<Process>>,
    handler: Mutex<Option<Handler>>,
}

#[derive(Clone)]
pub struct Bridge(Arc<Inner>);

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

    fn call(&self, request: Request) -> impl Future<Output = Result<Incoming, Failure>> + Send + use<> {
        let inner = self.0.clone();
        async move {
            let id = uuid::Uuid::new_v4().to_string();
            let line = serde_json::to_string(&Envelope {
                id: id.clone(),
                request,
            })
            .map_err(|_| Failure::from("无法编码连接器请求"))?;
            let answer = {
                let mut slot = inner.process.lock().unwrap();
                let process = match &mut *slot {
                    Some(process) => process,
                    empty => empty.insert(inner.start()?),
                };
                let (done, answer) = oneshot::channel();
                process.waiting.lock().unwrap().insert(id, done);
                process.lines.send(line).map_err(|_| exited())?;
                answer
            };
            answer.await.map_err(|_| exited())?
        }
    }
}

impl Inner {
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

        let (lines, mut outgoing) = mpsc::unbounded_channel::<String>();
        tokio::spawn(async move {
            // Ends when every sender is gone, which closes the child's input.
            while let Some(mut line) = outgoing.recv().await {
                line.push('\n');
                if input.write_all(line.as_bytes()).await.is_err() {
                    break;
                }
            }
        });
        let waiting = Waiters::default();
        tokio::spawn(self.clone().read(child, output, lines.downgrade(), waiting.clone()));
        Ok(Process { lines, waiting })
    }

    async fn read(
        self: Arc<Self>,
        mut child: Child,
        output: ChildStdout,
        lines: mpsc::WeakUnboundedSender<String>,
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
            if incoming.event.as_deref() == Some("desktop") {
                let handler = self.handler.lock().unwrap().clone();
                let lines = lines.clone();
                tokio::spawn(async move {
                    if let (Some(line), Some(lines)) = (answer(incoming, handler).await, lines.upgrade()) {
                        let _ = lines.send(line);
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
    use serde::Deserialize;
    use serde_json::Value;

    use super::{Envelope, Incoming};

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
}
