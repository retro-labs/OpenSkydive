// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session on a realtime model service, against a scripted service,
//! microphone, display and wheel, under paused time.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Bench, Host, trae};
use openskydive_core::{DesktopAction, Failure, ToolStatus};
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
        share_agent_reply: false,
        share_controls: false,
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
            screen: openskydive_platform::Screen {
                id: 1,
                area: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: 2000.0,
                    height: 1000.0,
                },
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

    bench.service.call(
        "c1",
        "show",
        json!({ "observation": "0.0.0", "x": 500, "y": 500, "label": "这里" }),
    );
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
        json!({ "observation": bench.service.observation(), "x": 100, "y": 100, "action": "click", "label": "保存" }),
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
    assert_eq!(
        bench.service.tools(),
        ["scroll", "stop_scroll", "scroll_speed", "observe", "show"]
    );
    bench.service.call(
        "c1",
        "propose",
        json!({ "observation": bench.service.observation(), "x": 500, "y": 500, "action": "click", "label": "保存" }),
    );
    let view = bench.view().await;
    assert_eq!(bench.answer(), Err("用户没有允许点击和输入".into()));
    assert!(view.pending.is_none() && view.target.is_none());

    // A place in the picture maps onto the display it shows: 2000 x 1000 here.
    bench.service.call(
        "c2",
        "show",
        json!({ "observation": bench.service.observation(), "x": 500, "y": 250, "label": "排序按钮" }),
    );
    bench.view().await;
    assert_eq!(
        bench.window.annotations.lock().unwrap().last(),
        Some(&(Point { x: 1000.0, y: 250.0 }, "排序按钮".to_owned()))
    );
    bench.service.call(
        "c3",
        "show",
        json!({ "observation": bench.service.observation(), "x": 1200, "y": 250, "label": "" }),
    );
    bench.view().await;
    assert!(bench.answer().is_err());

    // Allowed: the step is put before the user, on the control at that place, and waits.
    let bench = Bench::calling(Host::default(), true).await;
    assert!(bench.service.tools().contains(&"propose"));
    bench.service.call(
        "c1",
        "propose",
        json!({ "observation": bench.service.observation(), "x": 250, "y": 500, "action": "type", "label": "搜索框" }),
    );
    bench.view().await;
    assert_eq!(bench.answer(), Err("输入文字要带 text，点击不带".into()));
    bench.service.call(
        "c2",
        "propose",
        json!({ "observation": bench.service.observation(), "x": 250, "y": 500, "action": "type", "text": "华东区", "label": "搜索框" }),
    );
    let view = bench.view().await;
    assert_eq!(bench.desk.sampled().last(), Some(&Some(Point { x: 500.0, y: 500.0 })));
    let pending = view.pending.expect("a step waits for the user");
    assert_eq!(
        (pending.action, pending.text.as_deref()),
        (DesktopAction::Type, Some("华东区"))
    );
    assert_eq!(bench.service.answers().len(), 1, "no result while awaiting review");
    assert_eq!(*bench.window.reveals.lock().unwrap(), 1);
    // One at a time, and nothing happened yet.
    bench.service.call(
        "c3",
        "propose",
        json!({ "observation": bench.service.observation(), "x": 10, "y": 10, "action": "click", "label": "关闭" }),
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
    assert!(bench.service.answers().is_empty(), "the host has not finished");
    assert!(bench.service.connected() && bench.desk.sound(Sound::Samples(vec![0; 160])));

    bench.service.call("c2", "stop_agent", json!({}));
    let view = bench.view().await;
    assert_eq!(*bench.host.stops.lock().unwrap(), ["k"]);
    assert_eq!(bench.service.receipts()[0].status, Some(ToolStatus::Stopped));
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

    bench.service.call("early", "observe", json!({}));
    assert_eq!(bench.view().await.status, "正在打开麦克风…");
    assert!(bench.service.frames().is_empty());
    assert_eq!(bench.service.receipts()[0].status, Some(ToolStatus::Rejected));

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
            share_agent_reply: false,
            share_controls: false,
        }))
    );
    let offline: Command = serde_json::from_value(json!({ "type": "realtime", "value": null })).unwrap();
    assert_eq!(offline, Command::Realtime(None));
    // The key is in no text the engine prints.
    assert!(!format!("{chosen:?}").contains("sample"));
}

fn click(bench: &Bench, id: &str, observation: &str) {
    bench.service.call(
        id,
        "propose",
        json!({"observation": observation,"action":"click","x":500,"y":500,"label":"保存"}),
    );
}

#[tokio::test(start_paused = true)]
async fn a_display_change_invalidates_coordinates_even_when_the_pixels_are_identical() {
    let b = Bench::calling(Host::default(), true).await;
    let first = b.service.observation();
    b.desk.frame.lock().unwrap().as_mut().unwrap().screen.area.x = 2000.0;
    click(&b, "early", &first);
    assert!(b.view().await.pending.is_none());
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Stale));
    b.desk.frame.lock().unwrap().as_mut().unwrap().screen.area.x = 0.0;
    click(&b, "back", &first);
    assert!(
        b.view().await.pending.is_none(),
        "returning cannot revive the old picture"
    );
    b.desk.frame.lock().unwrap().as_mut().unwrap().screen.area.x = 2000.0;
    sleep(ms(4500)).await;
    assert_eq!(b.service.frames().len(), 2);
    let next = b.service.observation();
    assert_ne!(first, next);
    click(&b, "late", &first);
    b.service.call("bad", "show", json!({"x":500,"y":500}));
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.sampled().is_empty());
    assert!(b.window.annotations.lock().unwrap().is_empty());
    click(&b, "valid", &next);
    let pending = b.view().await.pending.unwrap();
    assert_eq!(b.desk.sampled()[0].unwrap().x, 3000.0);
    b.service.call(
        "corner",
        "show",
        json!({"observation":next, "x":1000, "y":1000, "label":"边角"}),
    );
    b.view().await;
    assert_eq!(
        b.window.annotations.lock().unwrap().last().unwrap().0,
        Point { x: 3999.0, y: 999.0 }
    );
    // A different display can occupy the very same desktop bounds between timer ticks.
    b.desk.frame.lock().unwrap().as_mut().unwrap().screen.id += 1;
    b.engine.command(Command::Confirm(pending));
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.inputs().is_empty());
    assert_eq!(b.service.receipts().last().unwrap().status, Some(ToolStatus::Stale));
}

#[tokio::test(start_paused = true)]
async fn speech_alone_retires_the_old_proposal_and_old_calls_cannot_recreate_it() {
    let b = Bench::calling(Host::default(), true).await;
    let first = b.service.observation();
    click(&b, "c1", &first);
    let old = b.view().await.pending.unwrap();
    b.desk.sound(Sound::Voice(true));
    b.service.say(Said::Heard("不对，别点保存".into()));
    assert!(b.view().await.pending.is_none());
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Interrupted));
    b.desk.sound(Sound::Voice(false));
    b.service.say(Said::Cancel("c1".into()));
    b.engine.command(Command::Confirm(old));
    click(&b, "delayed", &first);
    assert!(b.view().await.pending.is_none());
    assert_eq!(b.service.receipts().len(), 2);
    sleep(ms(1100)).await;
    click(&b, "c1", &b.service.observation());
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.inputs().is_empty());
    assert_eq!(b.service.receipts().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn three_reviewed_steps_each_receive_one_new_observation_before_continuing() {
    let b = Bench::calling(Host::default(), true).await;
    b.service.call("read", "observe", json!({}));
    b.view().await;
    let mut token = b.service.receipts()[0].observation.clone().unwrap();
    for (index, id) in ["filter", "region", "sort"].iter().enumerate() {
        click(&b, id, &token);
        let pending = b.view().await.pending.unwrap();
        assert_eq!(b.service.receipts().len(), index + 1);
        assert_eq!(b.desk.inputs().len(), index);
        b.engine.command(Command::Confirm(pending.clone()));
        b.engine.command(Command::Confirm(pending));
        for _ in 0..100 {
            b.view().await;
            if b.service.receipts().len() == index + 2 {
                break;
            }
        }
        let receipts = b.service.receipts();
        assert_eq!(receipts.len(), index + 2);
        let receipt = receipts.last().unwrap();
        assert_eq!(&receipt.id, id);
        assert_eq!(receipt.status, Some(ToolStatus::Observed));
        let fresh = receipt.observation.clone().unwrap();
        assert_ne!(token, fresh);
        assert_eq!(fresh, b.service.observation());
        token = fresh;
    }
    assert_eq!(b.desk.inputs(), ["click", "click", "click"]);
    assert_eq!(
        b.service.frames().len(),
        5,
        "initial, explicit read and three forced frames"
    );
}

#[tokio::test(start_paused = true)]
async fn acceptance_failure_and_refusal_are_distinct_terminal_results() {
    let b = Bench::calling(Host::default(), true).await;
    click(&b, "r", &b.service.observation());
    b.engine.command(Command::Reject);
    assert!(b.view().await.pending.is_none());
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Rejected));
    for (id, result, status) in [
        (
            "ok",
            Ok(openskydive_platform::Performed::Accepted),
            ToolStatus::Accepted,
        ),
        ("fail", Err(Failure::from("本机错误详情")), ToolStatus::Failed),
    ] {
        b.desk.spot.lock().unwrap().as_mut().unwrap().outcome = result;
        click(&b, id, &b.service.observation());
        let action = b.view().await.pending.unwrap();
        b.engine.command(Command::Confirm(action));
        for _ in 0..100 {
            b.view().await;
            if b.service.receipts().last().is_some_and(|r| r.id == id) {
                break;
            }
        }
        assert_eq!(b.service.receipts().last().unwrap().status, Some(status));
    }
    assert_eq!(b.desk.inputs(), ["click"]);
    assert!(!b.answer().unwrap_err().contains("本机错误详情"));
}

#[tokio::test(start_paused = true)]
async fn only_this_calls_delegated_task_can_return_a_bounded_reply_when_opted_in() {
    for share in [false, true] {
        let b = Bench::new(Host::default());
        *b.host.reply.lock().unwrap() = Ok(format!("{}不外发", "字".repeat(500)));
        b.connect(trae()).await;
        let mut settings = access(Provider::Openai, false);
        settings.share_agent_reply = share;
        b.engine.command(Command::Realtime(Some(settings)));
        b.engine.command(Command::ToggleLive);
        b.view().await;
        b.service.call("delegate", "ask_agent", json!({"text":"整理表格"}));
        assert!(matches!(b.view().await.phase, Phase::Running { .. }));
        assert!(b.service.answers().is_empty());
        sleep(ms(1100)).await;
        assert!(matches!(b.view().await.phase, Phase::Completed { .. }));
        let reply = b.answer().unwrap();
        assert_eq!(reply.contains(&"字".repeat(500)), share);
        assert!(!reply.contains("不外发"));
        assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Completed));
        b.engine.submit("手工任务".into()).await;
        sleep(ms(1100)).await;
        assert_eq!(b.service.answers().len(), 1);
        b.service.call("old", "ask_agent", json!({"text":"旧任务"}));
        b.view().await;
        b.engine.command(Command::ToggleLive);
        b.view().await;
        b.call(false).await;
        sleep(ms(1100)).await;
        assert_eq!(b.service.answers().len(), 1);
    }
}

#[tokio::test(start_paused = true)]
async fn changing_the_target_or_ending_the_call_invalidates_only_owned_reviews() {
    let b = Bench::calling(Host::default(), true).await;
    click(&b, "first", &b.service.observation());
    let old = b.view().await.pending.unwrap();
    let target = b.pick().await;
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Stale));
    b.engine.command(Command::Confirm(old));
    assert_eq!(b.view().await.target.unwrap().id, target);
    click(&b, "second", &b.service.observation());
    let old = b.view().await.pending.unwrap();
    b.engine.command(Command::ToggleLive);
    b.engine.command(Command::Confirm(old));
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.inputs().is_empty());
    assert_eq!(b.service.receipts().len(), 1);
}

#[tokio::test]
async fn a_committed_step_keeps_its_result_through_speech_and_manual_repicking() {
    let b = Bench::calling(Host::default(), true).await;
    let release = b.desk.hold_result();
    click(&b, "step", &b.service.observation());
    let pending = b.view().await.pending.unwrap();
    b.engine.command(Command::Confirm(pending));
    for _ in 0..100 {
        b.view().await;
        if !b.desk.inputs().is_empty() {
            break;
        }
    }
    assert_eq!(b.desk.inputs(), ["click"]);
    b.desk.sound(Sound::Voice(true));
    let target = b.pick().await;
    assert!(b.service.receipts().is_empty());
    drop(release);
    for _ in 0..100 {
        b.view().await;
        if !b.service.receipts().is_empty() {
            break;
        }
    }
    assert_eq!(b.service.receipts().len(), 1);
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Observed));
    assert_eq!(b.view().await.target.unwrap().id, target);
}

#[tokio::test(start_paused = true)]
async fn a_realtime_steer_in_dsh_does_not_claim_the_manual_task() {
    let b = Bench::new(Host::default());
    b.connect(openskydive_engine::Access::Live {
        host: "dsh-0123456789ab".into(),
        session_id: "s-1".into(),
    })
    .await;
    b.call(false).await;
    assert!(b.engine.submit("排序".into()).await);
    b.service.call("edit", "ask_agent", json!({"text":"只看华南区"}));
    assert_eq!(b.view().await.status, "宿主接受改口");
    assert!(b.answer().unwrap().contains("提交改口"));
    assert_eq!(b.host.sent.lock().unwrap().len(), 1);
    sleep(ms(1100)).await;
    assert!(matches!(b.view().await.phase, Phase::Completed { .. }));
    assert_eq!(b.service.receipts().len(), 1);
}

#[tokio::test(start_paused = true)]
async fn a_failed_observation_invalidates_the_old_frame_and_an_expired_review_never_runs() {
    let b = Bench::calling(Host::default(), true).await;
    let old = b.service.observation();
    let frame = b.desk.frame.lock().unwrap().clone();
    *b.desk.frame.lock().unwrap() = Err("capture failed".into());
    b.service.call("bad", "observe", json!({}));
    b.view().await;
    assert_eq!(b.service.receipts()[0].status, Some(ToolStatus::Stale));
    assert!(b.service.receipts()[0].observation.is_none());
    *b.desk.frame.lock().unwrap() = frame;
    click(&b, "old", &old);
    assert!(b.view().await.pending.is_none());
    b.service.call("again", "observe", json!({}));
    b.view().await;
    click(&b, "expire", &b.service.observation());
    let pending = b.view().await.pending.unwrap();
    sleep(ms(91_000)).await;
    b.engine.command(Command::Confirm(pending));
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.inputs().is_empty());
    assert_eq!(b.service.receipts().last().unwrap().status, Some(ToolStatus::Stale));
}
