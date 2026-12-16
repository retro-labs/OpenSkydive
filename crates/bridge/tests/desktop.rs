// SPDX-License-Identifier: GPL-3.0-only

//! The real connector process and a real MCP server process around the engine, with a
//! scripted desktop. Needs Node.js. Uses a private directory, never the user's own.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use openskydive_bridge::Bridge;
use openskydive_core::DesktopAction;
use openskydive_engine::{Command, Engine, Keys, Shell, View};
use openskydive_platform::Point;
use openskydive_platform::fake::Fake;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{ChildStdin, ChildStdout};
use tokio::time::{sleep, timeout};

struct Headless;

impl Shell for Headless {
    fn render(&self, _view: &View) {}
    fn reveal(&self) {}
    fn annotate(&self, _point: Point, _label: &str) {}
    fn clear_annotation(&self) {}
    fn restore_draft(&self, _text: &str) {}
    fn send_draft(&self) {}
    fn copy(&self, _text: &str) {}
}

async fn wait_for(engine: &Engine, ready: impl Fn(&View) -> bool) -> View {
    for _ in 0..200 {
        let view = engine.view().await.unwrap();
        if ready(&view) {
            return view;
        }
        sleep(Duration::from_millis(25)).await;
    }
    panic!("the engine did not reach the expected state");
}

struct Mcp {
    input: ChildStdin,
    output: Lines<BufReader<ChildStdout>>,
    next: u64,
}

impl Mcp {
    async fn write(&mut self, message: Value) {
        self.input.write_all(format!("{message}\n").as_bytes()).await.unwrap();
    }

    async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next += 1;
        self.write(json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params }))
            .await;
        let line = timeout(Duration::from_secs(10), self.output.next_line())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        serde_json::from_str(&line).unwrap()
    }

    /// The text of a tool result, as `Err` when the server marked it as an error.
    async fn call(&mut self, tool: &str, arguments: Value) -> Result<String, String> {
        let reply = self
            .request(
                "tools/call",
                json!({ "name": format!("openskydive_{tool}"), "arguments": arguments }),
            )
            .await;
        let text = reply["result"]["content"][0]["text"].as_str().unwrap().to_owned();
        if reply["result"]["isError"] == true {
            Err(text)
        } else {
            Ok(text)
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn mcp_process_reaches_the_engine_only_through_an_explicit_share() {
    let integrations = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../Integrations");
    let private = std::env::temp_dir().join(format!("osd-{}", std::process::id()));
    let bridge = Bridge::new(integrations.clone()).env("OPENSKYDIVE_DIR", &private);
    let desk = Arc::new(Fake::default());
    let keys = Keys {
        pick: "P".into(),
        voice: "R".into(),
    };
    let connector = Arc::new(bridge.clone());
    let engine = Engine::start(desk.platform(), connector.clone(), connector, Arc::new(Headless), keys);
    let tools = engine.clone();
    bridge.serve(move |call| {
        let engine = tools.clone();
        Box::pin(async move { engine.tool(call).await })
    });

    engine.command(Command::Pick);
    let id = wait_for(&engine, |view| view.target.is_some()).await.target.unwrap().id;

    let mut server = tokio::process::Command::new("node")
        .arg(integrations.join("mcp.mjs"))
        .env("OPENSKYDIVE_DIR", &private)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let output = BufReader::new(server.stdout.take().unwrap()).lines();
    let mut mcp = Mcp {
        input: server.stdin.take().unwrap(),
        output,
        next: 0,
    };
    mcp.request("initialize", json!({ "protocolVersion": "2025-11-25" }))
        .await;
    mcp.write(json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))
        .await;

    assert!(mcp.call("context", json!({})).await.is_err());
    engine.command(Command::ToggleShare);
    wait_for(&engine, |view| view.sharing).await;
    assert!(mcp.call("context", json!({})).await.unwrap().contains(&id));

    let propose = json!({ "target": id, "action": "click" });
    assert!(mcp.call("propose", propose.clone()).await.is_err());
    assert_eq!(engine.view().await.unwrap().pending, None);
    engine.command(Command::AllowInput(true));
    assert!(mcp.call("propose", propose.clone()).await.unwrap().contains("尚未执行"));
    let pending = engine.view().await.unwrap().pending;
    assert_eq!(pending.map(|intent| intent.action), Some(DesktopAction::Click));

    engine.command(Command::Stop);
    assert!(mcp.call("propose", propose).await.is_err());
    assert_eq!(engine.view().await.unwrap().pending, None);
    assert!(desk.inputs().is_empty());

    engine.command(Command::Shutdown);
    drop(mcp);
    let _ = timeout(Duration::from_secs(5), server.wait()).await;
    let _ = std::fs::remove_dir_all(&private);
}
