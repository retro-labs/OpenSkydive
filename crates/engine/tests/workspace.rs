// SPDX-License-Identifier: GPL-3.0-only

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use openskydive_core::{DesktopAction, DesktopIntent, Failure};
use openskydive_engine::{
    Access, Client, Command, Connection, Connector, Engine, HostSession, Keys, Phase, Revision, Shell, ToolCall, View,
};
use openskydive_platform::fake::Fake;
use openskydive_platform::{BoxFuture, Heard, Point};
use tokio::time::sleep;

/// A scripted agent host. Replies arrive after `delay`, so tests can act in between.
struct Host {
    delay: Duration,
    reply: Mutex<Result<String, Failure>>,
    steer: Mutex<Result<Option<String>, Failure>>,
    sent: Mutex<Vec<(String, bool)>>,
    stops: Mutex<Vec<String>>,
}

impl Default for Host {
    fn default() -> Self {
        Self {
            delay: Duration::from_secs(1),
            reply: Mutex::new(Ok("好的".into())),
            steer: Mutex::new(Ok(Some("宿主接受改口".into()))),
            sent: Mutex::default(),
            stops: Mutex::default(),
        }
    }
}

impl Connector for Host {
    fn sessions(&self) -> BoxFuture<'static, Result<Vec<HostSession>, Failure>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn connect(&self, _access: &Access) -> BoxFuture<'static, Result<Connection, Failure>> {
        Box::pin(async {
            Ok(Connection {
                session_id: "s-1".into(),
                key: "k".into(),
                images: true,
            })
        })
    }

    fn disconnect(&self) -> BoxFuture<'static, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn send(&self, _key: &str, text: &str, image: Option<&[u8]>) -> BoxFuture<'static, Result<String, Failure>> {
        self.sent.lock().unwrap().push((text.to_owned(), image.is_some()));
        let (delay, reply) = (self.delay, self.reply.lock().unwrap().clone());
        Box::pin(async move {
            sleep(delay).await;
            reply
        })
    }

    fn revise(&self, _key: &str, _mode: Revision, _text: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        let receipt = self.steer.lock().unwrap().clone();
        Box::pin(async { receipt })
    }

    fn stop(&self, key: &str) -> BoxFuture<'static, Result<Option<String>, Failure>> {
        self.stops.lock().unwrap().push(key.to_owned());
        Box::pin(async { Ok(Some("宿主接受取消 · 本应用移除 0 条，剩余 0 条".into())) })
    }

    fn share(&self) -> BoxFuture<'static, Result<(), Failure>> {
        Box::pin(async { Ok(()) })
    }

    fn mcp_config(&self) -> Option<String> {
        None
    }

    fn shutdown(&self) {}
}

#[derive(Default)]
struct Window {
    views: Mutex<Vec<View>>,
    annotations: Mutex<Vec<(Point, String)>>,
    reveals: Mutex<usize>,
    restored: Mutex<Vec<String>>,
}

impl Shell for Window {
    fn render(&self, view: &View) {
        self.views.lock().unwrap().push(view.clone());
    }

    fn reveal(&self) {
        *self.reveals.lock().unwrap() += 1;
    }

    fn annotate(&self, point: Point, label: &str) {
        self.annotations.lock().unwrap().push((point, label.to_owned()));
    }

    fn clear_annotation(&self) {}

    fn restore_draft(&self, text: &str) {
        self.restored.lock().unwrap().push(text.to_owned());
    }

    fn copy(&self, _text: &str) {}
}

struct Bench {
    engine: Engine,
    desk: Arc<Fake>,
    host: Arc<Host>,
    window: Arc<Window>,
}

impl Bench {
    fn new(host: Host) -> Self {
        let (desk, host, window) = (Arc::new(Fake::default()), Arc::new(host), Arc::new(Window::default()));
        let keys = Keys {
            pick: "⌃⌥P".into(),
            voice: "⌃⌥R".into(),
        };
        let engine = Engine::start(desk.platform(), host.clone(), window.clone(), keys);
        Self {
            engine,
            desk,
            host,
            window,
        }
    }

    /// The state after everything already under way has finished.
    async fn view(&self) -> View {
        sleep(Duration::from_millis(1)).await;
        self.engine.view().await.unwrap()
    }

    async fn connect(&self, access: Access) {
        self.engine.connect(access).await.unwrap();
    }

    async fn pick(&self) -> String {
        self.engine.command(Command::Pick);
        self.view().await.target.expect("target sampled").id
    }

    async fn tool(
        &self,
        tool: &str,
        channel: &str,
        target: Option<&str>,
        action: Option<&str>,
    ) -> Result<String, Failure> {
        let call = ToolCall {
            tool: format!("openskydive_{tool}"),
            channel: channel.into(),
            target: target.map(Into::into),
            action: action.map(Into::into),
            x: None,
            y: None,
            label: None,
            text: None,
        };
        self.engine.tool(call).await.map(|reply| reply.text)
    }
}

fn trae() -> Access {
    Access::Trae {
        cwd: "/work/app".into(),
    }
}

#[tokio::test(start_paused = true)]
async fn replacing_the_demo_prompt_echoes_only_the_second() {
    let bench = Bench::new(Host::default());
    assert!(bench.engine.submit("按成交额排序".into()).await);
    sleep(Duration::from_secs(1)).await;
    assert!(bench.engine.submit("只看华东区".into()).await);
    sleep(Duration::from_secs(4)).await;
    assert_eq!(
        bench.view().await.phase,
        Phase::Completed {
            reply: "只看华东区".into()
        }
    );
    let echoed = |view: &View| {
        view.phase
            == Phase::Completed {
                reply: "按成交额排序".into(),
            }
    };
    assert!(!bench.window.views.lock().unwrap().iter().any(echoed));
}

#[tokio::test(start_paused = true)]
async fn stop_cancels_delayed_pick_and_voice_startup() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::SchedulePick);
    bench.engine.command(Command::ToggleVoice);
    bench.engine.command(Command::Stop);
    sleep(Duration::from_secs(5)).await;
    let view = bench.view().await;
    assert_eq!(view.target, None);
    assert!(!view.listening && !bench.desk.listening());
    assert!(view.status.contains("已停止"));
}

#[tokio::test(start_paused = true)]
async fn missing_microphone_allows_retry_and_text_submission() {
    let bench = Bench::new(Host::default());
    *bench.desk.microphone.lock().unwrap() = Err("未检测到可用麦克风，请连接后重试，或直接输入文字".into());
    for _ in 0..2 {
        bench.engine.command(Command::ToggleVoice);
        let view = bench.view().await;
        assert!(view.status.contains("麦克风"));
        assert!(!view.listening);
    }
    assert!(bench.engine.submit("保留这段草稿".into()).await);
    assert_eq!(
        bench.view().await.phase,
        Phase::Running {
            text: "保留这段草稿".into()
        }
    );
}

#[tokio::test(start_paused = true)]
async fn dictation_replaces_the_transcript_and_releases_the_microphone_when_it_ends() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::ToggleVoice);
    assert!(bench.view().await.listening && bench.desk.listening());
    bench.desk.hear(Heard::Text("只看".into()));
    bench.desk.hear(Heard::Text("只看华东区".into()));
    assert_eq!(bench.view().await.dictation, "只看华东区");
    bench.desk.hear(Heard::Ended(None));
    let view = bench.view().await;
    assert!(!view.listening && !bench.desk.listening());
    assert_eq!(view.dictation, "只看华东区");
}

#[tokio::test(start_paused = true)]
async fn a_trailing_intent_annotates_inside_the_region_and_input_waits_for_one_confirmation() {
    let bench = Bench::new(Host::default());
    bench.connect(trae()).await;
    let id = bench.pick().await;

    *bench.host.reply.lock().unwrap() = Ok(format!(
        "在这里\n{{\"target\":\"{id}\",\"action\":\"highlight\",\"x\":0.75,\"y\":0.5,\"label\":\"排序入口\"}}\n"
    ));
    assert!(bench.engine.submit("排序在哪".into()).await);
    sleep(Duration::from_secs(2)).await;
    let (prompt, _) = bench.host.sent.lock().unwrap()[0].clone();
    assert!(prompt.contains(&format!("目标 {id}")) && prompt.contains("允许 action 为 highlight。"));
    assert_eq!(
        bench.window.annotations.lock().unwrap().last().unwrap(),
        &(Point { x: 390.0, y: 150.0 }, "排序入口".to_owned())
    );

    let click = DesktopIntent::new(id.clone(), DesktopAction::Click);
    *bench.host.reply.lock().unwrap() = Ok(serde_json::to_string(&click).unwrap());
    assert!(bench.engine.submit("点一下".into()).await);
    sleep(Duration::from_secs(2)).await;
    let guided = bench.view().await;
    assert_eq!(guided.pending, None);
    assert!(guided.status.contains("单步模式"));

    bench.engine.command(Command::AllowInput(true));
    assert!(bench.engine.submit("点一下".into()).await);
    sleep(Duration::from_secs(2)).await;
    assert_eq!(bench.view().await.pending, Some(click.clone()));
    assert_eq!(*bench.window.reveals.lock().unwrap(), 1);

    bench
        .engine
        .command(Command::Confirm(DesktopIntent::new(id, DesktopAction::ScrollUp)));
    assert!(bench.view().await.pending.is_some() && bench.desk.inputs().is_empty());
    bench.engine.command(Command::Confirm(click.clone()));
    bench.engine.command(Command::Confirm(click));
    let done = bench.view().await;
    assert_eq!(bench.desk.inputs(), ["click"]);
    assert_eq!((done.target, done.pending), (None, None));
    assert!(done.status.contains("已执行"));
}

#[tokio::test(start_paused = true)]
async fn a_reply_after_stop_or_for_a_replaced_target_changes_nothing() {
    let bench = Bench::new(Host {
        delay: Duration::from_secs(10),
        ..Host::default()
    });
    bench.connect(trae()).await;
    let first = bench.pick().await;
    *bench.host.reply.lock().unwrap() =
        Ok(serde_json::to_string(&DesktopIntent::new(first, DesktopAction::Highlight)).unwrap());

    assert!(bench.engine.submit("标一下".into()).await);
    bench.engine.command(Command::Stop);
    let stopped = bench.view().await;
    assert_eq!((stopped.phase.clone(), stopped.busy), (Phase::Stopped, false));
    assert!(stopped.status.contains("宿主接受取消"));
    assert_eq!(*bench.host.stops.lock().unwrap(), ["k"]);
    sleep(Duration::from_secs(11)).await;
    assert_eq!(bench.view().await.phase, Phase::Stopped);

    bench.pick().await;
    assert!(bench.engine.submit("标一下".into()).await);
    bench.pick().await;
    let marks = bench.window.annotations.lock().unwrap().len();
    sleep(Duration::from_secs(11)).await;
    assert!(matches!(bench.view().await.phase, Phase::Completed { .. }));
    assert_eq!(bench.window.annotations.lock().unwrap().len(), marks);
}

#[tokio::test(start_paused = true)]
async fn a_refused_steer_hands_the_text_back() {
    let bench = Bench::new(Host {
        delay: Duration::from_secs(10),
        ..Host::default()
    });
    bench
        .connect(Access::Live {
            host: "dsh-0123456789ab".into(),
            session_id: "s-1".into(),
        })
        .await;
    assert_eq!(bench.view().await.client, Client::Live);
    assert!(bench.engine.submit("按成交额排序".into()).await);
    *bench.host.steer.lock().unwrap() = Err("此任务已不接受改口或排队".into());
    assert!(bench.engine.submit("只看华东区".into()).await);
    assert_eq!(bench.view().await.status, "此任务已不接受改口或排队");
    assert_eq!(*bench.window.restored.lock().unwrap(), ["只看华东区"]);
    assert_eq!(bench.host.sent.lock().unwrap().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn shared_target_belongs_to_the_first_channel_until_stop() {
    let bench = Bench::new(Host::default());
    let id = bench.pick().await;
    assert!(bench.tool("context", "a", None, None).await.is_err());

    bench.engine.command(Command::ToggleShare);
    assert!(bench.view().await.sharing);
    assert!(bench.tool("context", "a", None, None).await.unwrap().contains(&id));
    assert!(bench.tool("context", "b", None, None).await.is_err());
    assert!(bench.tool("highlight", "b", Some(&id), None).await.is_err());
    assert_eq!(
        bench.tool("highlight", "a", Some(&id), None).await.unwrap(),
        "已显示标注"
    );

    assert!(bench.tool("propose", "a", Some(&id), Some("click")).await.is_err());
    bench.engine.command(Command::AllowInput(true));
    assert!(
        bench
            .tool("propose", "a", Some(&id), Some("click"))
            .await
            .unwrap()
            .contains("尚未执行")
    );
    assert_eq!(
        bench.view().await.pending.map(|intent| intent.action),
        Some(DesktopAction::Click)
    );

    bench.engine.command(Command::Stop);
    assert!(bench.tool("propose", "a", Some(&id), Some("click")).await.is_err());
    assert_eq!(bench.view().await.pending, None);
    assert!(bench.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn capture_attaches_the_image_only_when_asked_and_the_target_expires() {
    let bench = Bench::new(Host::default());
    bench.connect(trae()).await;
    bench.desk.screen_capture.store(false, Ordering::Relaxed);
    bench.engine.command(Command::Capture(true));
    assert!(!bench.view().await.capture_enabled);
    bench.desk.screen_capture.store(true, Ordering::Relaxed);
    bench.engine.command(Command::Capture(true));

    let id = bench.pick().await;
    let target = bench.view().await.target.unwrap();
    assert!(target.has_image && target.words.contains("12345"));
    assert!(bench.engine.image().await.is_some());

    assert!(bench.engine.submit("不带图".into()).await);
    sleep(Duration::from_secs(2)).await;
    bench.engine.command(Command::WithImage(true));
    assert!(bench.engine.submit("带图".into()).await);
    sleep(Duration::from_secs(2)).await;
    let sent = bench.host.sent.lock().unwrap().clone();
    assert!(sent[0].0.contains("TOTAL 12345") && !sent[0].1 && sent[1].1);

    sleep(Duration::from_secs(90)).await;
    let expired = bench.view().await;
    assert_eq!(expired.target, None);
    assert!(expired.status.contains("过期"));
    bench.engine.command(Command::ToggleShare);
    assert!(bench.tool("context", "a", Some(&id), None).await.is_err());
}
