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

async fn start(acts: bool, structured: bool) -> (tokio::process::Child, Stub, Arc<Bridge>, Arc<Fake>, Engine) {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut service = tokio::process::Command::new("node")
        .arg(root.join("Tests/Integration/fixtures/gemini-stub.mjs"))
        .args(acts.then_some("--review"))
        .args(structured.then_some("--controls"))
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut stub = Stub(BufReader::new(service.stdout.take().unwrap()).lines());
    let port = stub.next().await["port"].as_u64().unwrap();

    let bridge = Arc::new(Bridge::new(root.join("Integrations")));
    let desk = Arc::new(Fake::default());
    if structured {
        use openskydive_platform::fake::{Node, Spot};
        *desk.controls.lock().unwrap() = ["华南区", "华北区", "华东区"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| {
                let x = 120. + 200. * i as f64;
                Node {
                    name: name.into(),
                    role: "复选框".into(),
                    depth: 0,
                    bounds: openskydive_platform::Rect {
                        x,
                        y: 50.,
                        width: 100.,
                        height: 40.,
                    },
                    actions: vec![openskydive_core::DesktopAction::Click],
                    spot: Spot {
                        point: Point { x: x + 50., y: 70. },
                        ..Spot::default()
                    },
                }
            })
            .collect();
    }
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
        acts,
        share_agent_reply: false,
        share_controls: structured,
    })));
    engine.command(Command::ToggleLive);
    (service, stub, bridge, desk, engine)
}

#[tokio::test(flavor = "multi_thread")]
async fn structured_selections_follow_the_granted_controls_through_the_connector() {
    let (_server, mut stub, _bridge, desk, engine) = start(true, true).await;
    stub.got("frame").await;
    assert!(desk.sound(Sound::Samples(vec![1; 1600])));
    let start = stub.got("result").await;
    let mut base = start["response"]["response"]["observation"].clone();
    assert_eq!(
        start["response"]["response"]["controls"]["upsert"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    let first = wait_for(&engine, |v| v.pending.is_some()).await.pending.unwrap();
    assert_eq!(first.label.as_deref(), Some("华南区"));
    let since = std::time::Instant::now();
    engine.command(Command::Grant(first));
    for step in 1..=3 {
        let receipt = stub.got("result").await;
        let result = &receipt["response"]["response"];
        assert_eq!(receipt["response"]["id"], format!("select{step}"));
        assert_eq!(result["status"], "observed");
        assert_eq!(result["controls"]["base"], base);
        assert_eq!(result["controls"]["upsert"], json!([]));
        base = result["observation"].clone();
    }
    let live = engine.view().await.unwrap().realtime.unwrap().desktop.unwrap();
    eprintln!("3 selections via loopback: {:?}, {:?}", since.elapsed(), live.stats);
    assert_eq!(live.stats.steps, 3);
    assert_eq!(live.remaining, 0);
    assert!(desk.sampled().is_empty());
    assert_eq!(desk.inputs(), ["click", "click", "click"]);
    engine.command(Command::Shutdown);
    stub.got("close").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_reviewed_sequence_returns_the_new_picture_before_each_tool_result() {
    let (_service, mut stub, _bridge, desk, engine) = start(true, false).await;
    let setup = stub.got("setup").await;
    assert!(setup["tools"].as_array().unwrap().contains(&json!("propose")));
    stub.got("frame").await;
    assert!(desk.sound(Sound::Samples(vec![1; 1600])));
    stub.got("audio").await;
    let mut last = String::new();
    for (index, label) in ["筛选", "华南区", "成交额降序", ""].iter().enumerate() {
        assert_eq!(stub.next().await["got"], "frame");
        let result = stub.next().await;
        let response = &result["response"];
        let expected = if index == 0 {
            "read".to_owned()
        } else {
            format!("step{index}")
        };
        assert_eq!(response["id"], expected);
        assert_eq!(
            response["response"]["status"],
            if index == 0 { "ready" } else { "observed" }
        );
        let fresh = response["response"]["observation"].as_str().unwrap();
        assert_ne!(last, fresh);
        last = fresh.to_owned();
        assert_eq!(desk.inputs().len(), index);
        if label.is_empty() {
            break;
        }
        let step = wait_for(&engine, |v| v.pending.is_some()).await.pending.unwrap();
        assert_eq!(step.label.as_deref(), Some(*label));
        desk.frame.lock().unwrap().as_mut().unwrap().jpeg[2] += 1;
        engine.command(Command::Confirm(step));
    }
    assert_eq!(desk.inputs(), ["click", "type:华南区", "click"]);
    assert_eq!(
        desk.sampled().iter().map(|p| p.unwrap().x).collect::<Vec<_>>(),
        [400.0, 800.0, 1200.0]
    );
    engine.command(Command::Shutdown);
    stub.got("close").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn a_spoken_scroll_reaches_the_wheel_through_the_connector_and_back() {
    let (mut service, mut stub, bridge, desk, engine) = start(false, false).await;
    let view = wait_for(&engine, |view| view.listening && !view.status.starts_with("正在连接")).await;
    assert!(view.status.contains("正在发送给 Gemini Live"), "{}", view.status);

    // The key travels in a header, the setup names the default model and this session's tools.
    assert_eq!(stub.got("socket").await["key"], "sample-key");
    let setup = stub.got("setup").await;
    assert_eq!(setup["model"], "models/gemini-4-live");
    assert_eq!(
        setup["tools"],
        json!(["scroll", "stop_scroll", "scroll_speed", "observe", "show"])
    );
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
