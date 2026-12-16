// SPDX-License-Identifier: GPL-3.0-only

//! The whole path of a realtime model session offline: the engine with a scripted desktop,
//! the real connector process, and a local stand-in for Gemini Live on a WebSocket. Needs
//! Node.js. No account, no network beyond this machine.

use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use openskydive_bridge::Bridge;
use openskydive_engine::{Command, Connector, Engine, Keys, Provider, RealtimeAccess, Shell, View};
use openskydive_platform::fake::Fake;
use openskydive_platform::{Point, Sound};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader, Lines};
use tokio::process::ChildStdout;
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

/// What the stand-in reports about itself, one JSON line at a time.
struct Stub(Lines<BufReader<ChildStdout>>);

impl Stub {
    async fn next(&mut self) -> Value {
        let line = timeout(Duration::from_secs(10), self.0.next_line())
            .await
            .expect("the stand-in reports in time")
            .unwrap()
            .expect("the stand-in runs");
        serde_json::from_str(&line).unwrap()
    }

    /// The next report of this kind. Others before it are skipped.
    async fn got(&mut self, kind: &str) -> Value {
        loop {
            let report = self.next().await;
            if report["got"] == kind {
                return report;
            }
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spoken_scroll_reaches_the_wheel_through_the_connector_and_back() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut service = tokio::process::Command::new("node")
        .arg(root.join("Tests/Integration/fixtures/gemini-stub.mjs"))
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stub = Stub(BufReader::new(service.stdout.take().unwrap()).lines());
    let port = stub.next().await["port"].as_u64().unwrap();

    let bridge = Arc::new(Bridge::new(root.join("Integrations")));
    let desk = Arc::new(Fake::default());
    let keys = Keys {
        pick: "P".into(),
        voice: "R".into(),
    };
    let engine = Engine::start(
        desk.platform(),
        bridge.clone(),
        bridge.clone(),
        Arc::new(Headless),
        keys,
    );

    engine.command(Command::Realtime(Some(RealtimeAccess {
        provider: Provider::Gemini,
        key: "sample-key".into(),
        model: String::new(),
        base_url: format!("http://127.0.0.1:{port}"),
        acts: false,
    })));
    engine.command(Command::ToggleLive);
    let view = wait_for(&engine, |view| view.listening && !view.status.starts_with("正在连接")).await;
    assert!(view.status.contains("正在发送给 Gemini Live"), "{}", view.status);

    // The key travels in a header, the setup names the default model and this session's tools.
    assert_eq!(stub.got("socket").await["key"], "sample-key");
    let setup = stub.got("setup").await;
    assert_eq!(setup["model"], "models/gemini-4-live");
    assert_eq!(setup["tools"], json!(["scroll", "stop_scroll", "scroll_speed", "show"]));
    // The display went over as it was captured.
    assert_eq!(stub.got("frame").await["bytes"], 5);

    // A tenth of a second of sound at the rate Gemini takes. The stand-in hears "scroll down"
    // in it and asks for the wheel.
    assert!(desk.sound(Sound::Samples(vec![1; 1600])));
    let audio = stub.got("audio").await;
    assert_eq!(
        (&audio["mime"], &audio["bytes"]),
        (&json!("audio/pcm;rate=16000"), &json!(3200))
    );
    let result = stub.got("result").await;
    assert_eq!(
        (&result["response"]["id"], &result["response"]["name"]),
        (&json!("c1"), &json!("scroll"))
    );
    assert!(
        result["response"]["response"]["output"]
            .as_str()
            .unwrap()
            .contains("向下滚动中")
    );
    for _ in 0..200 {
        if desk.wheeled() > 0 {
            break;
        }
        sleep(Duration::from_millis(10)).await;
    }
    assert!(desk.wheeled() > 0);
    // The model's reply is what the window shows last.
    wait_for(&engine, |view| view.status == "好的").await;

    // Ending the session closes the socket and stops the wheel.
    engine.command(Command::ToggleLive);
    stub.got("close").await;
    let view = wait_for(&engine, |view| !view.listening).await;
    assert!(!view.live);
    let turned = desk.wheeled();
    sleep(Duration::from_millis(200)).await;
    assert_eq!(desk.wheeled(), turned);
    assert!(!desk.sound(Sound::Samples(vec![1; 160])));

    // A connector that goes away takes the session with it, and the microphone is released.
    engine.command(Command::ToggleLive);
    wait_for(&engine, |view| view.listening && view.status.contains("正在发送给")).await;
    stub.got("setup").await;
    bridge.shutdown();
    stub.got("close").await;
    let view = wait_for(&engine, |view| !view.listening).await;
    assert_eq!(view.status, "连接器已退出，请重新连接");
    assert_eq!(desk.recording(), None);

    // A service that cannot be reached says so and leaves nothing open.
    drop(stub);
    let _ = service.kill().await;
    engine.command(Command::ToggleLive);
    let view = wait_for(&engine, |view| !view.listening && view.status.starts_with("无法连接")).await;
    assert!(
        view.status.contains("Gemini Live") && !view.status.contains("sample-key"),
        "{}",
        view.status
    );
    assert_eq!(desk.recording(), None);
    engine.command(Command::Shutdown);
}
