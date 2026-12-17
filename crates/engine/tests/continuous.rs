// SPDX-License-Identifier: GPL-3.0-only

//! Replays of the remote desktop loop. No system permissions, accounts or real user events.
mod common;

use common::{Bench, Host, Receipt, trae};
use openskydive_core::{DesktopAction, ToolStatus};
use openskydive_engine::{Access, Command, Provider, RealtimeAccess, Said, View};
use openskydive_platform::{
    Point, Rect, Sound,
    fake::{Node, Spot},
};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};
use tokio::time::sleep;

fn window() -> Vec<Node> {
    ["华东", "华南", "华北", "西北", "西南", "提交", "城市"]
        .into_iter()
        .enumerate()
        .map(|(i, name)| {
            let x = 50. + 120. * i as f64;
            Node {
                name: name.into(),
                role: match i {
                    5 => "按钮",
                    6 => "输入框",
                    _ => "复选框",
                }
                .into(),
                depth: 0,
                bounds: Rect {
                    x,
                    y: 30.,
                    width: 100.,
                    height: 40.,
                },
                actions: vec![if i == 6 {
                    DesktopAction::Type
                } else {
                    DesktopAction::Click
                }],
                spot: Spot {
                    point: Point { x: x + 50., y: 50. },
                    ..Spot::default()
                },
            }
        })
        .collect()
}

impl Bench {
    async fn start(&self, share: bool) {
        *self.desk.controls.lock().unwrap() = window();
        self.engine.command(Command::Realtime(Some(RealtimeAccess {
            provider: Provider::Openai,
            key: "test".into(),
            model: String::new(),
            base_url: String::new(),
            acts: true,
            share_agent_reply: false,
            share_controls: share,
        })));
        self.engine.command(Command::ToggleLive);
        self.until(|v| {
            v.realtime
                .as_ref()
                .is_some_and(|r| r.streaming && r.desktop.as_ref().is_some_and(|d| d.stats.frames > 0))
        })
        .await;
    }
    async fn until(&self, ready: impl Fn(&View) -> bool) -> View {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            let view = self.engine.view().await.unwrap();
            if ready(&view) {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "{} {:?}",
                view.status,
                self.service.answers()
            );
            tokio::task::yield_now().await;
        }
    }
    async fn receipt(&self, id: &str) -> Receipt {
        self.until(|_| self.service.receipts().iter().any(|r| r.id == id)).await;
        self.service.receipts().into_iter().find(|r| r.id == id).unwrap()
    }
    async fn read(&self, id: &str) -> Receipt {
        self.service.call(id, "observe", json!({}));
        self.receipt(id).await
    }
    fn propose(&self, id: &str, control: &str) {
        self.service.call(
            id,
            "propose",
            json!({"control":control,"action":"click","observation":self.service.observation()}),
        );
    }
    async fn granted(&self) {
        self.start(true).await;
        self.read("read").await;
        self.propose("first", "c1");
        let view = self.until(|v| v.pending.is_some()).await;
        assert_eq!(
            view.realtime.unwrap().desktop.unwrap().grant_window.as_deref(),
            Some("离线窗口")
        );
        self.engine.command(Command::Grant(view.pending.unwrap()));
        assert_eq!(self.receipt("first").await.status, Some(ToolStatus::Observed));
        assert_eq!(self.view().await.realtime.unwrap().desktop.unwrap().remaining, 3);
    }
}

#[tokio::test]
async fn controls_are_opt_in_incremental_and_bound_to_the_native_target() {
    let b = Bench::new(Host::default());
    b.start(false).await;
    assert!(b.read("private").await.controls.is_none());
    b.propose("forged", "c1");
    assert_eq!(b.receipt("forged").await.status, Some(ToolStatus::Rejected));
    b.engine.command(Command::ToggleLive);
    b.start(true).await;
    let full = b.read("full").await;
    let controls = full.controls.unwrap();
    assert!(controls.base.is_none());
    assert_eq!(controls.upsert.len(), 7);
    assert_eq!(controls.upsert[1].name, "华南");
    b.desk.controls.lock().unwrap()[1].name = "华中".into();
    let delta = b.read("delta").await.controls.unwrap();
    assert_eq!(delta.base, full.observation);
    assert_eq!(delta.removed, ["c2"]);
    assert_eq!(delta.upsert.len(), 1);
    assert_eq!(delta.upsert[0].name, "华中");
    b.propose("old", "c2");
    assert_eq!(b.receipt("old").await.status, Some(ToolStatus::Rejected));
    b.service.call("reset", "observe", json!({"full":true}));
    assert!(b.receipt("reset").await.controls.unwrap().base.is_none());
    b.propose("fresh", &delta.upsert[0].id);
    let view = b.until(|v| v.pending.is_some()).await;
    assert!(b.desk.sampled().is_empty());
    b.engine.command(Command::Confirm(view.pending.unwrap()));
    assert_eq!(b.receipt("fresh").await.status, Some(ToolStatus::Observed));
    assert_eq!(b.desk.inputs(), ["click"]);
}

#[tokio::test]
async fn only_three_distinct_selections_can_follow_a_grant() {
    let b = Bench::new(Host::default());
    b.granted().await;
    for choice in ["c2", "c3", "c4"] {
        b.propose(choice, choice);
        assert_eq!(b.receipt(choice).await.status, Some(ToolStatus::Observed));
    }
    assert_eq!(b.desk.inputs().len(), 4);
    assert_eq!(
        *b.window.reveals.lock().unwrap(),
        1,
        "automatic clicks must not steal focus"
    );
    b.propose("limit", "c5");
    let view = b.until(|v| v.pending.is_some()).await;
    assert_eq!(view.realtime.unwrap().desktop.unwrap().remaining, 0);
    assert_eq!(b.desk.inputs().len(), 4);
    b.engine.command(Command::Reject);
    assert_eq!(b.receipt("limit").await.status, Some(ToolStatus::Rejected));
}

#[tokio::test(start_paused = true)]
async fn moving_the_pointer_to_confirm_keeps_scanning_the_reviewed_window() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.read("read").await;
    b.propose("first", "c1");
    let view = b.until(|v| v.pending.is_some()).await;
    let captures = view.realtime.unwrap().desktop.unwrap().stats.captures;
    let target = Point { x: 100., y: 50. };
    let button = Point { x: 1500., y: 400. };
    b.desk.spot.lock().unwrap().as_mut().unwrap().point = button;
    sleep(Duration::from_millis(1100)).await;
    b.until(|v| v.realtime.as_ref().unwrap().desktop.as_ref().unwrap().stats.captures > captures)
        .await;
    assert_eq!(*b.desk.last_window_at.lock().unwrap(), Some(target));
    b.engine.command(Command::Grant(view.pending.unwrap()));
    assert_eq!(b.receipt("first").await.status, Some(ToolStatus::Observed));
    assert_eq!(*b.desk.last_window_at.lock().unwrap(), Some(target));
    b.engine.command(Command::TakeOver);
    b.engine.command(Command::ResumeRemote);
    b.until(|_| *b.desk.last_window_at.lock().unwrap() == Some(button))
        .await;
}

#[tokio::test]
async fn a_partial_tree_revokes_the_grant_even_when_full_visibility_returns() {
    let b = Bench::new(Host::default());
    b.granted().await;
    for _ in 0..7 {
        b.desk.controls.lock().unwrap().extend(window());
    }
    let controls = b.read("many").await.controls.unwrap();
    assert!(controls.partial);
    assert_eq!(b.view().await.realtime.unwrap().desktop.unwrap().remaining, 0);
    *b.desk.controls.lock().unwrap() = window();
    b.read("few").await;
    b.propose("next", "c2");
    b.until(|v| v.pending.is_some()).await;
    assert_eq!(b.desk.inputs(), ["click"]);
}

#[tokio::test]
async fn repeat_button_typing_and_window_switch_all_require_new_review() {
    for choice in ["c1", "c6", "c7", "other"] {
        let b = Bench::new(Host::default());
        b.granted().await;
        match choice {
            "c7" => b.service.call(
                "next",
                "propose",
                json!({"observation":b.service.observation(),"control":choice,"action":"type","text":"上海"}),
            ),
            "other" => {
                b.desk.window_id.fetch_add(1, Ordering::Relaxed);
                let controls = b.read("switch").await.controls.unwrap();
                assert!(controls.base.is_none());
                b.propose("next", &controls.upsert[1].id);
            }
            _ => b.propose("next", choice),
        }
        let view = b.until(|v| v.pending.is_some()).await;
        assert_eq!(view.realtime.unwrap().desktop.unwrap().remaining, 0);
        assert_eq!(b.desk.inputs(), ["click"]);
    }
}

#[tokio::test(start_paused = true)]
async fn manual_takeover_speech_and_timeout_revoke_automatic_input() {
    for kind in ["activity", "button", "speech", "timeout"] {
        let b = Bench::new(Host::default());
        b.granted().await;
        let old = b.service.observation();
        match kind {
            "activity" => {
                b.desk.activity.fetch_add(1, Ordering::Relaxed);
                sleep(Duration::from_millis(150)).await;
            }
            "button" => b.engine.command(Command::TakeOver),
            "speech" => {
                b.desk.sound(Sound::Voice(true));
                b.desk.sound(Sound::Voice(false));
            }
            _ => sleep(Duration::from_secs(61)).await,
        }
        let desktop = b.view().await.realtime.unwrap().desktop.unwrap();
        assert_eq!(desktop.remaining, 0);
        if kind != "speech" {
            assert!(desktop.paused);
        }
        b.service.call(
            "late",
            "propose",
            json!({"observation":old,"control":"c2","action":"click"}),
        );
        assert!(b.receipt("late").await.status != Some(ToolStatus::Observed));
        assert_eq!(b.desk.inputs(), ["click"]);
        b.engine.command(Command::ResumeRemote);
        assert!(!b.view().await.realtime.unwrap().desktop.unwrap().paused);
    }
}

#[tokio::test(start_paused = true)]
async fn a_background_task_can_be_steered_while_the_model_keeps_working() {
    let b = Bench::new(Host::default());
    b.connect(Access::Live {
        host: "dsh-0123456789ab".into(),
        session_id: "s-1".into(),
    })
    .await;
    b.start(false).await;
    b.service
        .call("bg", "ask_agent", json!({"text":"整理记录","background":true}));
    assert_eq!(b.receipt("bg").await.status, Some(ToolStatus::Running));
    let job = b.service.answers()[0].1.clone().unwrap();
    b.service.call("bad", "stop_agent", json!({"job":"old"}));
    assert_eq!(b.receipt("bad").await.status, Some(ToolStatus::Rejected));
    assert_eq!(b.read("screen").await.status, Some(ToolStatus::Ready));
    for mode in ["steer", "queue"] {
        b.service
            .call(mode, "update_agent", json!({"job":job,"mode":mode,"text":"只看华南"}));
        assert_eq!(b.receipt(mode).await.status, Some(ToolStatus::Accepted));
    }
    b.service.call("progress", "agent_status", json!({"job":job}));
    assert_eq!(b.receipt("progress").await.status, Some(ToolStatus::Running));
    b.service.call("wait", "agent_status", json!({"job":job,"wait":true}));
    b.view().await;
    assert!(!b.service.receipts().iter().any(|r| r.id == "wait"));
    sleep(Duration::from_secs(2)).await;
    assert_eq!(b.receipt("wait").await.status, Some(ToolStatus::Completed));
    assert!(!b.service.answers().last().unwrap().1.as_ref().unwrap().contains("好的"));
    assert_eq!(b.host.sent.lock().unwrap().len(), 1);
    assert!(b.host.stops.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn cancellation_of_a_waiter_does_not_stop_or_rebind_the_job() {
    let b = Bench::new(Host::default());
    b.connect(trae()).await;
    b.start(false).await;
    b.service
        .call("start", "ask_agent", json!({"text":"查资料","background":true}));
    b.receipt("start").await;
    let job = b.service.answers()[0].1.clone().unwrap();
    b.service.call("wait", "agent_status", json!({"job":job,"wait":true}));
    b.service.say(Said::Cancel("wait".into()));
    b.service.call("stop", "stop_agent", json!({"job":job}));
    b.receipt("stop").await;
    b.service.call("query", "agent_status", json!({"job":job}));
    assert_eq!(b.receipt("query").await.status, Some(ToolStatus::Stopped));
    assert_eq!(b.host.stops.lock().unwrap().len(), 1);
    assert!(!b.service.receipts().iter().any(|r| r.id == "wait"));
    b.engine.command(Command::ToggleLive);
    b.start(false).await;
    b.service.call("late", "agent_status", json!({"job":job}));
    assert_eq!(b.receipt("late").await.status, Some(ToolStatus::Rejected));
}

#[tokio::test(start_paused = true)]
async fn replay_input_wakes_idle_capture_and_deduplicates_static_frames() {
    let b = Bench::new(Host::default());
    b.start(false).await;
    sleep(Duration::from_secs(40)).await;
    let idle = b.view().await.realtime.unwrap().desktop.unwrap().stats;
    assert_eq!(idle.frames, 1);
    assert!(idle.skipped >= 9);
    b.desk.frame.lock().unwrap().as_mut().unwrap().jpeg[2] += 1;
    b.desk.activity.fetch_add(1, Ordering::Relaxed);
    sleep(Duration::from_millis(750)).await;
    let stats = b.view().await.realtime.unwrap().desktop.unwrap().stats;
    assert_eq!(stats.frames, 2);
    assert_eq!(stats.captures, stats.skipped + stats.frames);
    assert_eq!(stats.bytes, 10);
    eprintln!("40s idle + input: {stats:?}");
}

#[tokio::test]
async fn slow_validation_keeps_the_original_native_target_and_falls_back_to_review() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.desk.controls.lock().unwrap()[1].spot.outcome = Err("original control no longer valid".into());
    b.read("first").await;
    b.propose("start", "c1");
    let first = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    // The replacement has the same name, role and bounds, but would accept a click.
    *b.desk.controls.lock().unwrap() = window();
    b.engine.command(Command::Grant(first));
    b.receipt("start").await;
    b.propose("replaced", "c2");
    assert_eq!(b.receipt("replaced").await.status, Some(ToolStatus::Failed));
    assert_eq!(b.desk.inputs(), ["click"]);
    assert_eq!(b.view().await.realtime.unwrap().desktop.unwrap().remaining, 0);
}

#[tokio::test]
async fn an_unverified_action_ends_the_grant_and_latency_is_measured_after_confirmation() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.desk.controls.lock().unwrap()[0].spot.outcome = Ok(openskydive_platform::Performed::Accepted);
    b.read("first").await;
    b.propose("start", "c1");
    let first = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    let held = b.desk.hold_result();
    b.engine.command(Command::Grant(first));
    b.until(|_| !b.desk.inputs().is_empty()).await;
    sleep(Duration::from_millis(25)).await;
    drop(held);
    assert_eq!(b.receipt("start").await.status, Some(ToolStatus::Accepted));
    let d = b.view().await.realtime.unwrap().desktop.unwrap();
    assert_eq!(d.remaining, 0);
    assert_eq!(d.stats.steps, 1);
    assert!(d.stats.step_p95_ms >= 24);
    b.propose("later", "c2");
    b.until(|v| v.pending.is_some()).await;
    assert_eq!(b.desk.inputs(), ["click"]);
}

#[tokio::test]
async fn selection_matches_evidence_and_verifies_every_checked_state() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.desk.controls.lock().unwrap()[0]
        .spot
        .checked
        .store(true, Ordering::Relaxed);
    b.read("snapshot").await;
    b.service
        .say(Said::Heard("不要选华北。依次勾选华东、华南、西北".into()));
    let ask = |id, controls| {
        b.service.call(
            id,
            "select",
            json!({"observation": b.service.observation(), "controls": controls}),
        )
    };
    ask("forbidden", vec!["c1", "c2", "c3"]);
    ask("reorder", vec!["c2", "c1", "c4"]);
    ask("duplicate", vec!["c1", "c1", "c4"]);
    for id in ["forbidden", "reorder", "duplicate"] {
        assert_eq!(b.receipt(id).await.status, Some(ToolStatus::Rejected));
    }
    ask("plan", vec!["c1", "c2", "c4"]);
    let view = b.until(|v| v.pending.is_some()).await;
    assert_eq!(view.pending.as_ref().unwrap().label.as_deref(), Some("华南"));
    assert!(
        view.realtime
            .unwrap()
            .desktop
            .unwrap()
            .plan
            .unwrap()
            .contains("华东 → 华南 → 西北")
    );
    b.engine.command(Command::Grant(view.pending.unwrap()));
    assert_eq!(b.receipt("plan").await.status, Some(ToolStatus::Completed));
    assert_eq!(b.desk.inputs(), ["click", "click"]);
    assert_eq!(b.service.receipts().iter().filter(|r| r.id == "plan").count(), 1);
    assert_eq!(b.view().await.realtime.unwrap().desktop.unwrap().remaining, 0);
}

#[tokio::test]
async fn an_unchanged_checkbox_cannot_be_retried_or_advance_the_plan() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.desk.controls.lock().unwrap()[0].spot.outcome = Ok(openskydive_platform::Performed::Accepted);
    b.read("read").await;
    b.service.say(Said::Heard("勾选华东和华南".into()));
    b.service.call(
        "select",
        "select",
        json!({"observation": b.service.observation(), "controls":["c1","c2"]}),
    );
    let pending = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    b.engine.command(Command::Grant(pending));
    assert_eq!(b.receipt("select").await.status, Some(ToolStatus::Failed));
    assert_eq!(b.desk.inputs(), ["click"]);
    assert!(b.view().await.pending.is_none());
}

#[tokio::test]
async fn switching_window_between_planned_clicks_stops_the_whole_run() {
    let b = Bench::new(Host::default());
    b.start(true).await;
    b.read("read").await;
    b.service.say(Said::Heard("勾选华东和华南".into()));
    b.service.call(
        "plan",
        "select",
        json!({"observation":b.service.observation(), "controls":["c1","c2"]}),
    );
    let pending = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    b.engine.command(Command::Grant(pending));
    b.until(|v| v.realtime.as_ref().unwrap().desktop.as_ref().unwrap().stats.steps > 0)
        .await;
    b.desk.window_id.store(99, Ordering::Relaxed);
    assert_eq!(b.receipt("plan").await.status, Some(ToolStatus::Stale));
    assert_eq!(b.desk.inputs(), ["click"]);
    assert!(b.view().await.pending.is_none());
}

#[tokio::test]
async fn local_typed_turn_isolated_from_cloud_agent_and_replaced_calls() {
    let b = Bench::new(Host::default());
    *b.desk.controls.lock().unwrap() = window();
    *b.desk.microphone.lock().unwrap() = Err("没有语音权限".into());
    b.engine.command(Command::Realtime(Some(RealtimeAccess {
        provider: Provider::Minicpm,
        key: "secret".into(),
        base_url: "https://example.invalid".into(),
        model: "wrong".into(),
        share_controls: true,
        acts: true,
        share_agent_reply: true,
    })));
    b.engine.command(Command::ToggleLive);
    b.until(|v| v.realtime.as_ref().is_some_and(|r| r.streaming)).await;
    assert_eq!(b.service.tools(), ["observe", "select"]);
    {
        let setups = b.service.setups.lock().unwrap();
        let access = &setups[0].access;
        assert!(
            access.key.is_empty() && access.base_url.is_empty() && access.model.is_empty() && !access.share_agent_reply
        );
    }
    let session = b.view().await.realtime.unwrap().local_session.unwrap();
    assert!(b.engine.submit_local(session, "勾选华东".into()).await);
    assert!(b.engine.submit_local(session, "勾选华南".into()).await);
    let tasks = b.service.tasks();
    b.service.say(Said::LocalReply {
        turn: tasks[0].0.clone(),
        text: "旧答复".into(),
    });
    assert_ne!(b.view().await.status, "旧答复");
    let old = format!("{}-observe", tasks[0].0);
    let current = format!("{}-observe", tasks[1].0);
    assert_eq!(b.read(&old).await.status, Some(ToolStatus::Stale));
    assert_eq!(b.read(&current).await.status, Some(ToolStatus::Ready));
    let id = format!("{}-select", tasks[1].0);
    b.service.call(
        &id,
        "select",
        json!({"observation": b.service.observation(), "controls":["c2"]}),
    );
    b.until(|v| v.pending.is_some()).await;
    b.engine.command(Command::TakeOver);
    assert_eq!(b.receipt(&id).await.status, Some(ToolStatus::Interrupted));
    assert!(b.desk.inputs().is_empty());
    b.engine.command(Command::ToggleLive);
    assert!(!b.engine.submit_local(session, "延迟提交".into()).await);
}

#[tokio::test]
async fn video_events_use_only_the_current_stream_and_fail_over_to_observe() {
    let b = Bench::new(Host::default());
    b.desk.video.store(true, Ordering::Relaxed);
    b.start(false).await;
    let old = b.desk.streams.lock().unwrap()[0].clone();
    let mut frame = b.desk.frame.lock().unwrap().clone().unwrap();
    frame.jpeg = vec![1, 2, 3];
    old(Ok(frame.clone()));
    b.until(|_| b.service.frames().last() == Some(&frame.jpeg)).await;
    old(Err("video stopped".into()));
    assert_eq!(b.read("snapshot").await.status, Some(ToolStatus::Ready));
    assert!(!b.view().await.realtime.unwrap().desktop.unwrap().stats.streaming);
    b.engine.command(Command::ToggleLive);
    b.start(false).await;
    let before = b.service.frames().len();
    old(Ok(frame));
    b.view().await;
    assert_eq!(b.service.frames().len(), before);
}
