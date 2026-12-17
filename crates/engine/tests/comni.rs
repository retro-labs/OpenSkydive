// SPDX-License-Identifier: GPL-3.0-only

//! The local Comni session: one fixed setup, the display every second, a voice that comes
//! back as sound, and the user's own choice of service left as it was.

mod common;

use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Bench, Host};
use openskydive_core::Failure;
use openskydive_engine::{Command, Provider, RealtimeAccess, Said};
use openskydive_platform::{Frame, Rect, Sound};
use serde_json::json;
use tokio::time::sleep;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// What a window may ask for. Whatever else it puts in is not wanted.
fn asked() -> RealtimeAccess {
    RealtimeAccess {
        provider: Provider::Comni,
        key: "secret".into(),
        model: "other".into(),
        base_url: "https://relay.example/v1".into(),
        acts: true,
        share_agent_reply: false,
        share_controls: false,
    }
}

fn gemini() -> RealtimeAccess {
    RealtimeAccess {
        provider: Provider::Gemini,
        key: "sample".into(),
        model: String::new(),
        base_url: String::new(),
        acts: false,
        share_agent_reply: false,
        share_controls: false,
    }
}

fn provider(view: &openskydive_engine::View) -> Option<Provider> {
    view.realtime.as_ref().map(|realtime| realtime.provider)
}

impl Bench {
    /// A running Comni session, as the window starts it.
    async fn duplex() -> Self {
        let bench = Bench::new(Host::default());
        bench.engine.command(Command::ToggleDuplex);
        let view = bench.view().await;
        assert!(view.realtime.is_some_and(|realtime| realtime.stream_id.is_some()));
        bench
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

    fn fail_to_look(&self) {
        *self.desk.frame.lock().unwrap() = Err(Failure("无法取屏".into()));
    }

    async fn stream(&self) -> Option<u64> {
        self.view().await.realtime.and_then(|realtime| realtime.stream_id)
    }

    fn voices(&self) -> Vec<Vec<u8>> {
        self.desk.speaker.lock().unwrap().audio.clone()
    }
}

#[tokio::test(start_paused = true)]
async fn comni_runs_in_its_one_local_setup_whatever_it_was_given() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::Realtime(Some(asked())));
    let chosen = bench.view().await.realtime.expect("chosen without a key");
    assert!(!chosen.acts && chosen.model.is_empty() && chosen.base_url.is_empty());
    assert_eq!(chosen.stream_id, None);

    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    let realtime = view.realtime.expect("still chosen");
    assert!(realtime.streaming && realtime.sees && realtime.stream_id.is_some());
    assert!(!realtime.acts && realtime.model.is_empty() && realtime.base_url.is_empty());
    assert_eq!(bench.desk.recording(), Some(16_000));
    let setups = bench.service.setups.lock().unwrap();
    assert_eq!(setups.len(), 1);
    assert!(setups[0].tools.is_empty());
    assert_eq!(
        setups[0].access,
        RealtimeAccess {
            key: String::new(),
            model: String::new(),
            base_url: String::new(),
            acts: false,
            share_agent_reply: false,
            share_controls: false,
            ..asked()
        }
    );
    assert!(setups[0].instructions.contains("中文"));
}

#[tokio::test(start_paused = true)]
async fn comni_never_acts_and_never_answers_a_call() {
    let bench = Bench::duplex().await;
    bench
        .service
        .call("c1", "scroll", json!({ "direction": "down", "amount": "continuous" }));
    bench
        .service
        .call("c2", "show", json!({ "x": 500, "y": 500, "label": "这里" }));
    bench.service.say(Said::Cancel("c1".into()));
    let before = bench.desk.wheeled();
    sleep(ms(2000)).await;
    assert_eq!(bench.desk.wheeled(), before);
    assert!(bench.service.answers().is_empty());
    assert!(bench.window.annotations.lock().unwrap().is_empty());
    assert!(bench.view().await.live);
}

#[tokio::test(start_paused = true)]
async fn comni_needs_the_screen_and_does_not_listen_without_it() {
    let bench = Bench::new(Host::default());
    bench.desk.screen_capture.store(false, Ordering::Relaxed);
    bench.engine.command(Command::ToggleDuplex);
    let view = bench.view().await;
    assert!(
        !view.live && !view.listening && view.status.contains("屏幕录制"),
        "{}",
        view.status
    );
    assert!(bench.service.setups.lock().unwrap().is_empty());
    assert_eq!(bench.desk.recording(), None);
    assert_eq!(provider(&view), None);

    // The same when it is the chosen service.
    bench.engine.command(Command::Realtime(Some(asked())));
    bench.engine.command(Command::ToggleLive);
    let view = bench.view().await;
    assert!(!view.live && view.status.contains("屏幕录制"));
    assert!(bench.service.setups.lock().unwrap().is_empty());
    assert_eq!(bench.desk.recording(), None);
}

#[tokio::test(start_paused = true)]
async fn comni_gets_the_display_every_second_and_the_window_every_change() {
    let bench = Bench::duplex().await;
    let stream = bench.stream().await.unwrap();
    assert_eq!(bench.service.frames().len(), 1);
    // Quiet and unchanged: still one a second.
    sleep(ms(4500)).await;
    assert_eq!(bench.service.frames().len(), 5);
    assert_eq!(bench.window.previews.lock().unwrap().len(), 1);

    bench.show(&[0xFF, 0xD8, 0x02, 0xFF, 0xD9]);
    sleep(ms(1000)).await;
    assert_eq!(bench.service.frames().len(), 6);
    assert_eq!(
        *bench.window.previews.lock().unwrap().last().unwrap(),
        (stream, vec![0xFF, 0xD8, 0x02, 0xFF, 0xD9])
    );
    assert_eq!(bench.window.previews.lock().unwrap().len(), 2);
}

#[tokio::test(start_paused = true)]
async fn other_services_keep_their_dedupe_and_never_get_a_preview() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::Realtime(Some(gemini())));
    bench.engine.command(Command::ToggleLive);
    bench.view().await;
    sleep(ms(9000)).await;
    assert_eq!(bench.service.frames().len(), 1);
    assert!(bench.window.previews.lock().unwrap().is_empty());
    // Their words are all they have: a voice is not played.
    bench.service.say(Said::Playback(vec![1; 4]));
    bench.view().await;
    assert!(bench.voices().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_screen_that_keeps_failing_ends_the_session_and_a_blip_does_not() {
    let bench = Bench::duplex().await;
    for _ in 0..3 {
        // One or two looks fail, never three in a row.
        bench.fail_to_look();
        sleep(ms(1500)).await;
        bench.show(&[0xFF, 0xD8, 0x04, 0xFF, 0xD9]);
        sleep(ms(1000)).await;
        assert!(bench.view().await.live);
    }

    bench.fail_to_look();
    sleep(ms(4000)).await;
    let view = bench.view().await;
    assert!(!view.live && !view.listening);
    assert!(
        view.status.contains("屏幕捕获持续失败") && view.status.contains("无法取屏"),
        "{}",
        view.status
    );
    assert!(!bench.service.connected());
    assert_eq!(bench.desk.recording(), None);
    assert_eq!(view.realtime, None);
}

#[tokio::test(start_paused = true)]
async fn a_second_end_does_not_reopen_capture() {
    let bench = Bench::duplex().await;
    bench.engine.command(Command::EndDuplex);
    bench.engine.command(Command::EndDuplex);
    assert!(!bench.view().await.listening);
    assert_eq!(bench.desk.recording(), None);
    assert!(!bench.service.connected());
}

#[tokio::test(start_paused = true)]
async fn giving_up_while_connecting_hangs_up_before_the_service_answers() {
    let ends: [&dyn Fn(&Bench); 5] = [
        &|bench| bench.engine.command(Command::ToggleDuplex),
        &|bench| bench.engine.command(Command::ToggleLive),
        &|bench| bench.engine.command(Command::Stop),
        &|bench| bench.engine.command(Command::Realtime(None)),
        &|bench| bench.engine.command(Command::Realtime(Some(gemini()))),
    ];
    for end in ends {
        let bench = Bench::new(Host::default());
        bench.service.stall.store(true, Ordering::Relaxed);
        bench.engine.command(Command::ToggleDuplex);
        let view = bench.view().await;
        assert!(view.live && view.status.contains("正在连接"), "{}", view.status);
        assert!(
            view.realtime
                .is_some_and(|realtime| !realtime.streaming && realtime.stream_id.is_none())
        );
        assert_eq!(bench.service.abandoned.load(Ordering::Relaxed), 0);

        end(&bench);
        assert!(!bench.view().await.live);
        assert_eq!(bench.service.abandoned.load(Ordering::Relaxed), 1);
        assert_eq!(bench.desk.recording(), None);
    }
}

#[tokio::test(start_paused = true)]
async fn the_voice_is_handed_over_only_for_the_stream_that_plays_it() {
    let bench = Bench::duplex().await;
    let first = bench.stream().await.unwrap();
    bench.service.say(Said::Playback(vec![1; 4]));
    bench.service.say(Said::Playback(Vec::new()));
    bench.view().await;
    assert_eq!(bench.voices(), [vec![1; 4]]);

    // A new session is another stream. The old one's late voice reaches nobody.
    bench.engine.command(Command::ToggleDuplex);
    assert_eq!(bench.stream().await, None);
    bench.service.say_late(0, Said::Playback(vec![2; 4]));
    bench.engine.command(Command::ToggleDuplex);
    let second = bench.stream().await.unwrap();
    assert_ne!(first, second);
    bench.service.say_late(0, Said::Playback(vec![3; 4]));
    bench.service.say(Said::Playback(vec![4; 4]));
    bench.view().await;
    assert_eq!(bench.voices(), [vec![1; 4], vec![4; 4]]);
}

#[tokio::test(start_paused = true)]
async fn barge_in_cuts_queued_and_late_audio_but_not_input_or_the_next_reply() {
    let bench = Bench::duplex().await;
    bench.service.say(Said::Reply("前半句".into()));
    bench.service.say(Said::Playback(vec![1; 8]));
    bench.desk.sound(Sound::Voice(true));
    bench.view().await;
    assert_eq!(bench.desk.speaker.lock().unwrap().interrupts, 1);
    assert_eq!(bench.service.credits(), [(0, true)]);
    bench.service.say(Said::Reply("前半句，后半句".into()));
    bench.service.say(Said::Playback(vec![2; 4]));
    bench.desk.sound(Sound::Voice(false));
    bench.service.say(Said::TurnEnded);
    bench.service.say(Said::Playback(vec![3; 4]));
    bench.view().await;
    assert_eq!(bench.voices(), [vec![1; 8]]);
    bench.desk.speaker.lock().unwrap().released = 2;
    sleep(ms(250)).await;
    assert_eq!(bench.service.credits(), [(0, true), (1, false), (1, false), (2, false)]);
    assert!(bench.desk.sound(Sound::Samples(vec![1; 160])));
    bench.service.say(Said::Reply("新话题".into()));
    bench.service.say(Said::TurnEnded);
    bench.service.say(Said::Playback(vec![4; 4]));
    assert!(bench.view().await.live);
    assert_eq!(bench.voices(), [vec![1; 8], vec![4; 4]]);
    bench.engine.command(Command::EndDuplex);
    assert!(!bench.view().await.live);
    assert!(!bench.desk.speaker.lock().unwrap().active);
}

#[tokio::test(start_paused = true)]
async fn a_lost_output_device_releases_both_capture_and_the_local_model() {
    let bench = Bench::duplex().await;
    bench.desk.speaker.lock().unwrap().error = Some(Failure::from("声音输出已断开"));
    sleep(ms(150)).await;
    let view = bench.view().await;
    assert_eq!(view.status, "声音输出已断开");
    assert!(!view.listening && !view.live);
    assert!(!bench.desk.speaker.lock().unwrap().active);
    assert_eq!(bench.desk.recording(), None);
    assert!(!bench.service.connected());
}

#[tokio::test(start_paused = true)]
async fn no_voice_is_played_before_the_microphone_is_open() {
    let bench = Bench::new(Host::default());
    bench.desk.asking.store(true, Ordering::Relaxed);
    bench.engine.command(Command::ToggleDuplex);
    sleep(ms(2000)).await;
    assert!(bench.service.connected());
    assert!(!bench.desk.speaker.lock().unwrap().active);
    bench.service.say(Said::Playback(vec![1; 4]));
    assert_eq!(bench.stream().await, None);
    assert!(bench.voices().is_empty());
    assert_eq!(bench.service.credits(), [(1, false)]);
}

#[tokio::test(start_paused = true)]
async fn what_comni_says_is_shown_and_its_end_is_told() {
    let bench = Bench::duplex().await;
    bench.service.say(Said::Reply("这是  设置页\n".into()));
    assert_eq!(bench.view().await.status, "这是 设置页");
    // A long answer shows its latest words.
    let long = format!("{}结尾", "长".repeat(300));
    bench.service.say(Said::Reply(long));
    let status = bench.view().await.status;
    assert_eq!(status.chars().count(), 120);
    assert!(status.starts_with('…') && status.ends_with("结尾"));

    bench
        .service
        .say(Said::Closed(Some(Failure("Comni 已断开 · 本机服务退出".into()))));
    let view = bench.view().await;
    assert!(!view.live && view.status == "Comni 已断开 · 本机服务退出");
    assert!(!bench.service.connected());
}

#[tokio::test(start_paused = true)]
async fn the_chosen_service_is_back_however_comni_ends() {
    let ends: [&dyn Fn(&Bench); 5] = [
        &|bench| bench.engine.command(Command::ToggleDuplex),
        &|bench| bench.engine.command(Command::ToggleLive),
        &|bench| bench.engine.command(Command::Stop),
        &|bench| {
            bench.service.say(Said::Closed(None));
        },
        &|bench| bench.fail_to_look(),
    ];
    for chosen in [None, Some(gemini())] {
        for end in ends {
            let bench = Bench::new(Host::default());
            bench.engine.command(Command::Realtime(chosen.clone()));
            bench.engine.command(Command::ToggleDuplex);
            let view = bench.view().await;
            assert_eq!(provider(&view), Some(Provider::Comni));
            end(&bench);
            sleep(ms(4000)).await;
            let view = bench.view().await;
            assert!(!view.live && !bench.service.connected());
            assert_eq!(provider(&view), chosen.as_ref().map(|access| access.provider));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn the_chosen_service_is_back_when_comni_does_not_start() {
    let breaks: [&dyn Fn(&Bench); 3] = [
        &|bench| *bench.service.refusal.lock().unwrap() = Some(Failure("无法连接 Comni".into())),
        &|bench| *bench.desk.microphone.lock().unwrap() = Err(Failure("未检测到可用麦克风".into())),
        &|bench| bench.desk.screen_capture.store(false, Ordering::Relaxed),
    ];
    for broken in breaks {
        let bench = Bench::new(Host::default());
        bench.engine.command(Command::Realtime(Some(gemini())));
        broken(&bench);
        bench.engine.command(Command::ToggleDuplex);
        let view = bench.view().await;
        assert!(!view.live && !view.listening);
        assert_eq!(provider(&view), Some(Provider::Gemini));
        assert!(!bench.service.connected());
    }
}

#[tokio::test(start_paused = true)]
async fn starting_comni_takes_over_from_a_running_session_and_gives_it_back() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::Realtime(Some(gemini())));
    bench.engine.command(Command::ToggleLive);
    bench.view().await;
    assert_eq!(bench.desk.recording(), Some(16_000));
    bench.engine.command(Command::ToggleDuplex);
    let view = bench.view().await;
    assert!(
        view.realtime
            .as_ref()
            .is_some_and(|realtime| realtime.stream_id.is_some())
    );
    assert_eq!(
        bench.service.setups.lock().unwrap().last().unwrap().access.provider,
        Provider::Comni
    );

    bench.engine.command(Command::ToggleDuplex);
    let view = bench.view().await;
    assert!(!view.live);
    assert_eq!(provider(&view), Some(Provider::Gemini));
    // The next ordinary live session is on it again.
    bench.engine.command(Command::ToggleLive);
    bench.view().await;
    assert_eq!(
        bench.service.setups.lock().unwrap().last().unwrap().access.provider,
        Provider::Gemini
    );

    // A Comni chosen on purpose stays chosen.
    bench.engine.command(Command::Realtime(Some(asked())));
    bench.engine.command(Command::ToggleDuplex);
    bench.engine.command(Command::ToggleDuplex);
    let view = bench.view().await;
    assert!(!view.live);
    assert_eq!(provider(&view), Some(Provider::Comni));
}
