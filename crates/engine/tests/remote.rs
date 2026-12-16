// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session on a realtime model service, against a scripted service,
//! microphone, display and wheel, under paused time.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Bench, Host, trae};
use openskydive_core::{DesktopAction, Failure};
use openskydive_engine::{Command, Phase, Provider, RealtimeAccess, Said};
use openskydive_platform::{Frame, Point, Rect, Sound};
use serde_json::json;
use tokio::time::sleep;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

fn access(provider: Provider, acts: bool) -> RealtimeAccess {
    RealtimeAccess {
        provider,
        key: "sample".into(),
        model: String::new(),
        base_url: String::new(),
        acts,
    }
}

impl Bench {
    /// The live session on a chosen service, with the microphone open.
    async fn calling(host: Host, acts: bool) -> Self {
        let bench = Bench::new(host);
        bench.call(acts).await;
        bench
    }

    async fn call(&self, acts: bool) {
        self.engine
            .command(Command::Realtime(Some(access(Provider::Gemini, acts))));
        self.engine.command(Command::ToggleLive);
        let view = self.view().await;
        assert!(view.live && view.realtime.is_some_and(|realtime| realtime.streaming));
    }

    /// How far the wheel turns over the next `n` ms. Positive is down.
    async fn turned(&self, n: u64) -> i64 {
        let before = self.desk.wheeled();
        sleep(ms(n)).await;
        self.desk.wheeled() - before
    }

    /// What the model was told about its last call.
    fn answer(&self) -> Result<String, String> {
        self.service.answers().pop().expect("a call was answered").1
    }

    fn show(&self, jpeg: &[u8]) {
        *self.desk.frame.lock().unwrap() = Ok(Frame {
            jpeg: jpeg.to_vec(),
            area: Rect {
                x: 0.0,
                y: 0.0,
                width: 2000.0,
                height: 1000.0,
            },
        });
    }
}

#[tokio::test(start_paused = true)]
async fn nothing_leaves_the_machine_unless_a_service_was_chosen() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    assert!(view.live && view.realtime.is_none());
    // The words are recognized here, and nobody was called.
    assert!(bench.desk.listening());
    assert_eq!(bench.desk.recording(), None);
    sleep(ms(5000)).await;
    assert!(bench.service.setups.lock().unwrap().is_empty());

    // A choice without a key is no choice.
    bench.engine.command(Command::Realtime(Some(RealtimeAccess {
        key: "  ".into(),
        ..access(Provider::Gemini, false)
    })));
    let view = bench.view().await;
    assert!(view.realtime.is_none() && view.status.contains("没有填写"));
}

#[tokio::test(start_paused = true)]
async fn the_chosen_service_gets_the_microphone_and_what_changes_on_the_display() {
    for (provider, rate) in [(Provider::Gemini, 16_000), (Provider::Openai, 24_000)] {
        let bench = Bench::new(Host::default());
        bench.engine.command(Command::Realtime(Some(access(provider, false))));
        let chosen = bench.view().await.realtime.expect("a service is chosen");
        assert_eq!((chosen.title, chosen.streaming), (provider.title(), false));
        assert!(!bench.service.connected());

        bench.engine.command(Command::ToggleLive);
        let view = bench.view().await;
        assert!(view.status.contains("声音和屏幕画面正在发送给"), "{}", view.status);
        assert!(
            view.realtime
                .is_some_and(|realtime| realtime.streaming && realtime.sees)
        );
        // The microphone runs at the rate the service takes, and nothing here recognizes words.
        assert_eq!(bench.desk.recording(), Some(rate));
        assert!(!bench.desk.listening());
        assert!(bench.desk.sound(Sound::Samples(vec![7; 1600])));
        assert_eq!(bench.service.samples(), 1600);

        // One picture at the start. The same display is not sent again, a changed one is.
        assert_eq!(bench.service.frames().len(), 1);
        sleep(ms(9000)).await;
        assert_eq!(bench.service.frames().len(), 1);
        bench.show(&[0xFF, 0xD8, 0x02, 0xFF, 0xD9]);
        sleep(ms(4500)).await;
        assert_eq!(bench.service.frames().len(), 2);
        // While someone talks it is looked at every second.
        bench.desk.sound(Sound::Voice(true));
        bench.show(&[0xFF, 0xD8, 0x03, 0xFF, 0xD9]);
        sleep(ms(1100)).await;
        assert_eq!(bench.service.frames().len(), 3);
    }
}

#[tokio::test(start_paused = true)]
async fn without_screen_recording_the_model_listens_but_cannot_point() {
    let bench = Bench::new(Host::default());
    bench.desk.screen_capture.store(false, Ordering::Relaxed);
    bench
        .engine
        .command(Command::Realtime(Some(access(Provider::Gemini, true))));
    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    assert!(view.status.contains("看不到屏幕"), "{}", view.status);
    assert!(
        view.realtime
            .is_some_and(|realtime| realtime.streaming && !realtime.sees)
    );
    sleep(ms(5000)).await;
    assert!(bench.service.frames().is_empty());
    assert_eq!(bench.service.tools(), ["scroll", "stop_scroll", "scroll_speed"]);

    bench
        .service
        .call("c1", "show", json!({ "x": 500, "y": 500, "label": "这里" }));
    bench.view().await;
    assert_eq!(bench.answer(), Err("还没有看到屏幕".into()));
}

#[tokio::test(start_paused = true)]
async fn the_model_turns_the_wheel_and_a_voice_holds_it_until_someone_decides() {
    let bench = Bench::calling(Host::default(), false).await;
    bench
        .service
        .call("c1", "scroll", json!({ "direction": "down", "amount": "continuous" }));
    sleep(ms(2000)).await;
    let pace = bench.turned(1000).await;
    assert!((480..=560).contains(&pace), "{pace}");
    assert!(bench.answer().is_ok_and(|told| told.contains("向下滚动中")));

    // The user speaks. The wheel stops on this machine, before the service knows.
    bench.desk.sound(Sound::Voice(true));
    assert_eq!(bench.turned(1500).await, 0);
    assert_eq!(bench.view().await.status, "听到说话，滚动已暂停");
    // It was not about the wheel: the model answers without touching it, and it turns again.
    bench.desk.sound(Sound::Voice(false));
    bench.service.say(Said::Reply("这是设置页".into()));
    assert_eq!(bench.turned(500).await, 0);
    bench.service.say(Said::TurnEnded);
    assert!(bench.turned(1000).await > 300);

    bench.service.call("c2", "scroll_speed", json!({ "change": "faster" }));
    sleep(ms(1000)).await;
    assert!(bench.turned(1000).await > 1000);

    // This time it was: the model stops it and it stays stopped.
    bench.desk.sound(Sound::Voice(true));
    bench.desk.sound(Sound::Voice(false));
    bench.service.call("c3", "stop_scroll", json!({}));
    bench.service.say(Said::TurnEnded);
    assert_eq!(bench.turned(6000).await, 0);
    assert_eq!(bench.answer(), Ok("已停止滚动".into()));

    // The words for stop end it here, whether or not the model ever calls the tool. Other
    // words do not, and neither does a stop that was heard while nobody spoke over the wheel.
    bench
        .service
        .call("c6", "scroll", json!({ "direction": "down", "amount": "continuous" }));
    sleep(ms(1000)).await;
    bench.service.say(Said::Heard("停".into()));
    assert!(bench.turned(500).await > 0);
    bench.desk.sound(Sound::Voice(true));
    bench.service.say(Said::Heard("这是什么".into()));
    assert_eq!(bench.view().await.status, "听到：这是什么");
    bench.service.say(Said::Heard("停".into()));
    bench.desk.sound(Sound::Voice(false));
    assert_eq!(bench.view().await.status, "已停止滚动");
    assert_eq!(bench.turned(6000).await, 0);

    // A model that says nothing at all does not leave the wheel held for good.
    bench
        .service
        .call("c4", "scroll", json!({ "direction": "up", "amount": "continuous" }));
    sleep(ms(1000)).await;
    bench.desk.sound(Sound::Voice(true));
    bench.desk.sound(Sound::Voice(false));
    assert_eq!(bench.turned(2900).await, 0);
    assert!(bench.turned(1000).await < -100);

    // A fixed distance ends by itself.
    bench
        .service
        .call("c5", "scroll", json!({ "direction": "down", "amount": "page" }));
    let page = bench.turned(5000).await;
    assert!((780..=820).contains(&page), "{page}");
}

#[tokio::test(start_paused = true)]
async fn a_call_the_service_takes_back_is_undone() {
    let bench = Bench::calling(Host::default(), true).await;
    bench
        .service
        .call("c1", "scroll", json!({ "direction": "down", "amount": "continuous" }));
    assert!(bench.turned(1000).await > 0);
    // Another call's withdrawal is not this one's.
    bench.service.say(Said::Cancel("c0".into()));
    assert!(bench.turned(1000).await > 0);
    bench.service.say(Said::Cancel("c1".into()));
    assert_eq!(bench.view().await.status, "已取消滚动");
    assert_eq!(bench.turned(3000).await, 0);

    bench.service.call(
        "c2",
        "propose",
        json!({ "x": 100, "y": 100, "action": "click", "label": "保存" }),
    );
    assert!(bench.view().await.pending.is_some());
    bench.service.say(Said::Cancel("c2".into()));
    let view = bench.view().await;
    assert_eq!((view.pending, view.status.as_str()), (None, "已撤回待确认的操作"));
}

#[tokio::test(start_paused = true)]
async fn the_model_points_and_proposes_but_only_the_user_acts() {
    // Not allowed to act: the tool is not offered, and a call for it anyway is refused.
    let bench = Bench::calling(Host::default(), false).await;
    assert_eq!(bench.service.tools(), ["scroll", "stop_scroll", "scroll_speed", "show"]);
    bench.service.call(
        "c1",
        "propose",
        json!({ "x": 500, "y": 500, "action": "click", "label": "保存" }),
    );
    let view = bench.view().await;
    assert_eq!(bench.answer(), Err("用户没有允许点击和输入".into()));
    assert!(view.pending.is_none() && view.target.is_none());

    // A place in the picture maps onto the display it shows: 2000 x 1000 here.
    bench
        .service
        .call("c2", "show", json!({ "x": 500, "y": 250, "label": "排序按钮" }));
    bench.view().await;
    assert_eq!(
        bench.window.annotations.lock().unwrap().last(),
        Some(&(Point { x: 1000.0, y: 250.0 }, "排序按钮".to_owned()))
    );
    bench
        .service
        .call("c3", "show", json!({ "x": 1200, "y": 250, "label": "" }));
    bench.view().await;
    assert!(bench.answer().is_err());

    // Allowed: the step is put before the user, on the control at that place, and waits.
    let bench = Bench::calling(Host::default(), true).await;
    assert!(bench.service.tools().contains(&"propose"));
    bench.service.call(
        "c1",
        "propose",
        json!({ "x": 250, "y": 500, "action": "type", "label": "搜索框" }),
    );
    bench.view().await;
    assert_eq!(bench.answer(), Err("输入文字要带 text，点击不带".into()));
    bench.service.call(
        "c2",
        "propose",
        json!({ "x": 250, "y": 500, "action": "type", "text": "华东区", "label": "搜索框" }),
    );
    let view = bench.view().await;
    assert_eq!(bench.desk.sampled().last(), Some(&Some(Point { x: 500.0, y: 500.0 })));
    let pending = view.pending.expect("a step waits for the user");
    assert_eq!(
        (pending.action, pending.text.as_deref()),
        (DesktopAction::Type, Some("华东区"))
    );
    assert_eq!(bench.answer(), Ok("已请用户在窗口里确认，尚未执行".into()));
    assert_eq!(*bench.window.reveals.lock().unwrap(), 1);
    // One at a time, and nothing happened yet.
    bench.service.call(
        "c3",
        "propose",
        json!({ "x": 10, "y": 10, "action": "click", "label": "关闭" }),
    );
    bench.view().await;
    assert_eq!(bench.answer(), Err("上一步还在等用户确认".into()));
    sleep(ms(5000)).await;
    assert!(bench.desk.inputs().is_empty());

    bench.engine.command(Command::Confirm(pending));
    bench.view().await;
    assert_eq!(bench.desk.inputs(), ["type:华东区"]);
    assert!(bench.view().await.live);
}

#[tokio::test(start_paused = true)]
async fn a_task_goes_to_the_connected_agent_and_the_session_stays_on() {
    // Nobody to hand a task to: the model is not offered the tool.
    let alone = Bench::calling(Host::default(), false).await;
    assert!(!alone.service.tools().contains(&"ask_agent"));

    let bench = Bench::new(Host {
        delay: Duration::from_secs(3600),
        ..Host::default()
    });
    bench.connect(trae()).await;
    bench.call(false).await;
    assert!(bench.service.tools().ends_with(&["ask_agent", "stop_agent"]));

    bench
        .service
        .call("c1", "ask_agent", json!({ "text": "把这张表按成交额排序" }));
    let view = bench.view().await;
    assert_eq!(bench.host.sent.lock().unwrap()[0].0, "把这张表按成交额排序");
    assert!(matches!(view.phase, Phase::Running { .. }) && view.live);
    assert_eq!(bench.answer(), Ok("已交给 TRAE · ACP".into()));
    assert!(bench.service.connected() && bench.desk.sound(Sound::Samples(vec![0; 160])));

    bench.service.call("c2", "stop_agent", json!({}));
    let view = bench.view().await;
    assert_eq!(*bench.host.stops.lock().unwrap(), ["k"]);
    assert!(view.phase == Phase::Stopped && view.live);
    bench.service.call("c3", "stop_agent", json!({}));
    bench.view().await;
    assert_eq!(bench.answer(), Ok("没有在处理的请求".into()));

    bench.service.call("c4", "restart", json!({}));
    bench.view().await;
    assert!(bench.answer().is_err_and(|told| told.contains("restart")));
}

#[tokio::test(start_paused = true)]
async fn a_call_that_fails_or_ends_releases_everything_and_says_why() {
    // The service does not answer.
    let bench = Bench::new(Host::default());
    *bench.service.refusal.lock().unwrap() = Some(Failure("无法连接 Gemini Live，请检查网络、密钥和模型".into()));
    bench
        .engine
        .command(Command::Realtime(Some(access(Provider::Gemini, false))));
    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    assert!(!view.live && !view.listening && view.status.starts_with("无法连接"));
    assert_eq!(bench.desk.recording(), None);

    // It answers, but there is no microphone: it is hung up on.
    let bench = Bench::new(Host::default());
    *bench.desk.microphone.lock().unwrap() = Err(Failure("未检测到可用麦克风".into()));
    bench
        .engine
        .command(Command::Realtime(Some(access(Provider::Gemini, false))));
    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    assert!(!view.live && view.status == "未检测到可用麦克风");
    assert!(!bench.service.connected());

    // It ends the session while the wheel turns.
    let bench = Bench::calling(Host::default(), false).await;
    bench
        .service
        .call("c1", "scroll", json!({ "direction": "down", "amount": "continuous" }));
    assert!(bench.turned(1000).await > 0);
    bench
        .service
        .say(Said::Closed(Some(Failure("Gemini Live 已断开 · quota".into()))));
    let view = bench.view().await;
    assert!(!view.live && !view.listening);
    assert_eq!(view.status, "Gemini Live 已断开 · quota");
    assert_eq!(bench.turned(3000).await, 0);
    assert_eq!(bench.desk.recording(), None);
    assert!(!bench.service.connected());
}

#[tokio::test(start_paused = true)]
async fn nothing_is_claimed_or_kept_while_the_system_still_asks_for_the_microphone() {
    let bench = Bench::new(Host::default());
    bench.desk.asking.store(true, Ordering::Relaxed);
    bench
        .engine
        .command(Command::Realtime(Some(access(Provider::Gemini, false))));
    bench.engine.command(Command::ToggleLive);
    sleep(ms(5000)).await;
    // The service answered and waits. No sound goes to it yet, and the window does not say so.
    let view = bench.view().await;
    assert!(bench.service.connected() && view.live);
    assert_eq!(view.status, "正在打开麦克风…");
    assert!(view.realtime.is_some_and(|realtime| !realtime.streaming));
    assert!(bench.service.frames().is_empty());

    // Giving up hangs up, though the question is still open.
    bench.engine.command(Command::ToggleLive);
    assert!(!bench.view().await.live);
    assert!(!bench.service.connected());
}

#[tokio::test(start_paused = true)]
async fn ending_the_session_hangs_up_however_it_ends() {
    let ends: [&dyn Fn(&Bench); 4] = [
        &|bench| bench.engine.command(Command::ToggleLive),
        &|bench| bench.engine.command(Command::Stop),
        &|bench| bench.engine.command(Command::Realtime(None)),
        &|bench| bench.engine.command(Command::ToggleVoice),
    ];
    for end in ends {
        let bench = Bench::calling(Host::default(), false).await;
        bench
            .service
            .call("c1", "scroll", json!({ "direction": "down", "amount": "continuous" }));
        assert!(bench.turned(1000).await > 0);
        let frames = bench.service.frames().len();
        end(&bench);
        let view = bench.view().await;
        assert!(!view.live);
        assert!(!bench.service.connected());
        assert_eq!(bench.desk.recording(), None);
        // Nothing follows: no sound, no picture, no turn of the wheel.
        assert!(!bench.desk.sound(Sound::Samples(vec![0; 160])));
        bench.show(&[0xFF, 0xD8, 0x09, 0xFF, 0xD9]);
        assert_eq!(bench.turned(6000).await, 0);
        assert_eq!(bench.service.frames().len(), frames);
    }
}

#[test]
fn the_window_and_the_engine_agree_on_the_choice_of_service() {
    let chosen: Command = serde_json::from_value(json!({
        "type": "realtime",
        "value": { "provider": "openai", "key": "sample", "model": "", "baseUrl": "https://relay.example/v1", "acts": true }
    }))
    .unwrap();
    assert_eq!(
        chosen,
        Command::Realtime(Some(RealtimeAccess {
            provider: Provider::Openai,
            key: "sample".into(),
            model: String::new(),
            base_url: "https://relay.example/v1".into(),
            acts: true,
        }))
    );
    let offline: Command = serde_json::from_value(json!({ "type": "realtime", "value": null })).unwrap();
    assert_eq!(offline, Command::Realtime(None));
    // The key is in no text the engine prints.
    assert!(!format!("{chosen:?}").contains("sample"));
}
