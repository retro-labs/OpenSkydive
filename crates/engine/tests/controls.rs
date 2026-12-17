// SPDX-License-Identifier: GPL-3.0-only

mod common;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{Bench, Host, trae};
use openskydive_core::{DesktopAction, DesktopIntent, Failure};
use openskydive_engine::{Command, ControlsView, LocalCommand, Provider, RealtimeAccess, View};
use openskydive_platform::fake::{Node, Spot};
use openskydive_platform::{Heard, Performed, Point, Rect};
use tokio::time::sleep;

#[test]
fn a_stopped_or_spent_permit_cannot_reach_the_device() {
    use openskydive_platform::{Input, Permit, Pointer};
    let bench = openskydive_platform::fake::Fake::default();
    let sample = bench.sample(None).unwrap();
    let stopped = Permit::default();
    stopped.revoke();
    assert!(sample.perform(Input::Click, &stopped).is_err());
    let once = Permit::default();
    sample.perform(Input::ScrollDown, &once).unwrap();
    assert!(sample.perform(Input::Click, &once).is_err());
    assert_eq!(bench.inputs(), ["scrollDown"]);
}

fn window() -> Bench {
    let bench = Bench::new(Host::default());
    let nodes = [
        (
            "列表",
            "滚动区",
            vec![DesktopAction::ScrollUp, DesktopAction::ScrollDown],
        ),
        ("保存", "按钮", vec![DesktopAction::Click]),
        ("保存副本", "按钮", vec![DesktopAction::Click]),
        ("City", "输入框", vec![DesktopAction::Type]),
        ("保存", "文本", vec![]),
    ];
    *bench.desk.controls.lock().unwrap() = nodes
        .into_iter()
        .enumerate()
        .map(|(i, (name, role, actions))| Node {
            name: name.into(),
            role: role.into(),
            depth: usize::from(i != 0),
            actions,
            bounds: Rect {
                x: 60.0,
                y: i as f64 * 40.0,
                width: 60.0,
                height: if i == 0 { 210.0 } else { 40.0 },
            },
            spot: Spot::default(),
        })
        .collect();
    bench
}

impl Bench {
    fn local(&self, command: LocalCommand) {
        self.engine.command(Command::Local(command));
    }

    async fn until(&self, ready: impl Fn(&View) -> bool) -> View {
        // The native traversal and execution run on blocking threads, not Tokio's mock clock.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            let view = self.engine.view().await.unwrap();
            if ready(&view) {
                return view;
            }
            assert!(std::time::Instant::now() < deadline, "{}", view.status);
            tokio::task::yield_now().await;
        }
    }

    async fn scan(&self) -> ControlsView {
        self.local(LocalCommand::Scan);
        self.until(|v| v.controls.as_ref().is_some_and(|p| !p.scanning))
            .await
            .controls
            .unwrap()
    }

    async fn search(&self, revision: u64, text: &str) -> ControlsView {
        self.local(LocalCommand::Search {
            revision,
            text: text.into(),
        });
        self.view().await.controls.unwrap()
    }

    async fn preview(&self, panel: &ControlsView, number: usize) -> Option<DesktopIntent> {
        self.local(LocalCommand::Preview {
            revision: panel.revision,
            number,
            query: panel.query.clone(),
        });
        self.view().await.pending
    }
}

#[tokio::test(start_paused = true)]
async fn searches_keep_numbers_and_ambiguity_needs_selection_before_review() {
    let bench = window();
    let revision = bench.scan().await.revision;
    let results = bench.search(revision, "点击保存").await;
    assert_eq!(results.rows.iter().map(|r| r.number).collect::<Vec<_>>(), [2, 3]);
    assert_eq!(results.selected, None);
    assert!(bench.preview(&results, 2).await.is_none());
    bench.local(LocalCommand::Select { revision, number: 3 });
    assert!(bench.preview(&results, 2).await.is_none());
    assert_eq!(
        bench.window.annotations.lock().unwrap().last().unwrap().0,
        Point { x: 90.0, y: 100.0 }
    );
    let pending = bench.preview(&results, 3).await.unwrap();
    assert_eq!(pending.action, DesktopAction::Click);
    let read_only = bench.search(revision, "#5").await;
    assert_eq!(read_only.selected, Some(5));
    assert!(bench.preview(&read_only, 5).await.is_none());
    bench.engine.command(Command::Confirm(pending));
    assert!(bench.search(revision, "点击 #5").await.rows.is_empty());
    assert!(bench.search(revision, "不要点击保存").await.rows.is_empty());
    assert_eq!(bench.search(revision, "输入框").await.action, DesktopAction::Highlight);
    assert_eq!(bench.search(revision, "city").await.selected, Some(4));
    assert!(bench.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn one_confirmation_per_snapshot_no_agent_capture_or_sharing() {
    let bench = window();
    bench.connect(trae()).await;
    bench.engine.command(Command::Capture(true));
    bench.pick().await;
    bench.engine.command(Command::ToggleShare);
    assert!(bench.view().await.sharing);
    for (text, number, expected) in [
        ("点击 #2", 2, "click"),
        ("输入 #4 北京 上海", 4, "type:北京 上海"),
        ("向上滚动", 1, "scrollUp"),
        ("下滚 列表", 1, "scrollDown"),
    ] {
        let panel = bench.scan().await;
        let results = bench.search(panel.revision, text).await;
        assert_eq!(results.selected, Some(number));
        let intent = bench.preview(&results, number).await.unwrap();
        assert!(!bench.engine.submit(text.into()).await);
        assert!(bench.engine.image().await.is_none());
        bench.engine.command(Command::ToggleShare);
        assert!(bench.tool("context", "a", None, None).await.is_err());
        let count = bench.desk.inputs().len();
        bench
            .engine
            .command(Command::Confirm(DesktopIntent::new("old", intent.action)));
        assert_eq!(bench.view().await.pending, Some(intent.clone()));
        assert_eq!(bench.desk.inputs().len(), count);
        bench.engine.command(Command::Confirm(intent.clone()));
        bench.engine.command(Command::Confirm(intent));
        let result = bench.until(|v| v.status.contains("已执行")).await;
        assert!(result.controls.unwrap().rows.is_empty());
        assert!(result.pending.is_none() && !result.allows_input && !result.sharing);
        assert_eq!(&bench.desk.inputs()[count..], [expected]);
    }
    assert!(bench.host.sent.lock().unwrap().is_empty());
    assert_eq!(bench.desk.sampled(), [None]);
}

#[tokio::test(start_paused = true)]
async fn following_tracks_the_deepest_match_and_pinning_freezes_it() {
    let bench = window();
    let revision = bench.scan().await.revision;
    bench.local(LocalCommand::Follow {
        revision,
        enabled: true,
    });
    sleep(Duration::from_millis(100)).await;
    assert_eq!(bench.view().await.controls.unwrap().selected, Some(2));
    bench.desk.spot.lock().unwrap().as_mut().unwrap().point.y = 100.0;
    sleep(Duration::from_millis(100)).await;
    let following = bench.view().await.controls.unwrap();
    assert_eq!(following.selected, Some(3));
    assert!(bench.preview(&following, 3).await.is_none());
    bench.engine.command(Command::Pick);
    assert!(!bench.view().await.controls.unwrap().following);
    bench.desk.spot.lock().unwrap().as_mut().unwrap().point.y = 60.0;
    sleep(Duration::from_millis(200)).await;
    assert_eq!(bench.view().await.controls.unwrap().selected, Some(3));
    assert!(bench.desk.sampled().is_empty());
}

#[tokio::test(start_paused = true)]
async fn stale_numbers_replaced_approvals_and_stopped_reads_cannot_act() {
    let bench = window();
    let old = bench.scan().await.revision;
    let first = bench.search(old, "点击 #2").await;
    let stale = bench.preview(&first, 2).await.unwrap();
    let new = bench.scan().await.revision;
    assert!(bench.preview(&first, 2).await.is_none());
    let second = bench.search(new, "点击 #2").await;
    let rejected = bench.preview(&second, 2).await.unwrap();
    bench.engine.command(Command::Reject);
    let current = bench.preview(&second, 2).await.unwrap();
    for old in [stale, rejected] {
        bench.engine.command(Command::Confirm(old));
    }
    assert_eq!(bench.view().await.pending, Some(current.clone()));
    sleep(Duration::from_secs(91)).await;
    bench.engine.command(Command::Confirm(current));
    assert!(bench.view().await.status.contains("过期"));
    bench.local(LocalCommand::Delay);
    bench.engine.command(Command::Stop);
    sleep(Duration::from_secs(4)).await;
    let v = bench.view().await;
    assert!(v.controls.unwrap().rows.is_empty() && v.pending.is_none());
    assert!(bench.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn permission_failure_refused_action_and_unobserved_effect_are_distinct() {
    let bench = window();
    bench.desk.accessibility.store(false, Ordering::Relaxed);
    assert!(bench.scan().await.rows.is_empty());
    assert!(bench.view().await.status.contains("辅助功能"));
    bench.desk.accessibility.store(true, Ordering::Relaxed);
    for (outcome, notice) in [
        (Err(Failure::from("窗口已移动")), "窗口已移动"),
        (Ok(Performed::Accepted), "核对"),
    ] {
        bench.desk.controls.lock().unwrap()[3].spot.outcome = outcome;
        let revision = bench.scan().await.revision;
        for text in ["输入 #4 ".into(), format!("输入 #4 {}", "字".repeat(501))] {
            let panel = bench.search(revision, &text).await;
            assert!(bench.preview(&panel, 4).await.is_none());
        }
        let panel = bench.search(revision, "输入 北京").await;
        let pending = bench.preview(&panel, 4).await.unwrap();
        bench.engine.command(Command::Confirm(pending));
        let view = bench.until(|v| v.pending.is_none() && v.status.contains(notice)).await;
        assert!(!view.status.contains("已执行"));
    }
    assert_eq!(bench.desk.inputs(), ["type:北京"]);
}

impl Bench {
    async fn speaking_panel(&self) -> u64 {
        let panel = self.scan().await;
        self.engine.command(Command::ToggleVoice);
        let view = self.view().await;
        assert!(view.listening && !view.live && self.desk.listening());
        panel.revision
    }

    fn hears(&self, text: &str) {
        assert!(self.desk.hear(Heard::Text(text.into())));
    }

    async fn sentence(&self, text: &str) -> View {
        assert!(self.desk.hear(Heard::Voice(true)));
        self.hears(text);
        assert!(self.desk.hear(Heard::Voice(false)));
        sleep(Duration::from_millis(410)).await;
        self.view().await
    }

    async fn scroll(&self) -> u64 {
        let revision = self.speaking_panel().await;
        let intent = self.sentence("往下翻").await.pending.unwrap();
        assert_eq!(intent.action, DesktopAction::ScrollDown);
        assert!(self.desk.inputs().is_empty());
        self.local(LocalCommand::Continuous { revision, intent });
        revision
    }
}

#[tokio::test(start_paused = true)]
async fn speech_points_immediately_but_only_the_corrected_stable_choice_can_be_confirmed() {
    let b = window();
    let revision = b.speaking_panel().await;
    b.desk.hear(Heard::Voice(true));
    b.hears("请帮我点击保存副本按钮");
    let pointing = b.view().await.controls.unwrap();
    assert_eq!(pointing.selected, Some(3));
    assert_eq!(b.window.annotations.lock().unwrap().last().unwrap().0.y, 100.0);
    assert!(pointing.partial && b.preview(&pointing, 3).await.is_none());
    sleep(Duration::from_secs(1)).await;
    assert!(b.view().await.pending.is_none());
    b.hears("请帮我点击保存副本按钮，不对");
    assert_eq!(b.view().await.controls.unwrap().selected, None);
    b.hears("请帮我点击保存副本按钮，不对，点击保存");
    b.desk.hear(Heard::Voice(false));
    sleep(Duration::from_millis(450)).await;
    let many = b.view().await;
    assert!(many.pending.is_none());
    assert_eq!(
        many.controls.unwrap().rows.iter().map(|r| r.number).collect::<Vec<_>>(),
        [2, 3]
    );
    // Not snapshot row 2: the second row *among the matches* is #3.
    let picked = b.sentence("请帮我点击保存副本按钮，不对，点击保存。第二个").await;
    let intent = picked.pending.unwrap();
    assert_eq!(picked.controls.unwrap().selected, Some(3));
    assert_eq!(intent.action, DesktopAction::Click);
    b.local(LocalCommand::Continuous {
        revision,
        intent: intent.clone(),
    });
    assert_eq!(b.view().await.pending, Some(intent.clone()));
    b.desk.hear(Heard::Voice(true));
    b.engine.command(Command::Confirm(intent));
    assert!(b.view().await.pending.is_none());
    b.hears("不对，点击二号");
    b.desk.hear(Heard::Voice(false));
    let draft = b.view().await;
    assert!(draft.pending.is_none());
    assert_eq!(draft.controls.unwrap().selected, Some(2));
    sleep(Duration::from_millis(410)).await;
    let final_choice = b.view().await.pending.unwrap();
    assert!(b.desk.inputs().is_empty());
    b.engine.command(Command::Confirm(final_choice.clone()));
    b.engine.command(Command::Confirm(final_choice));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(b.desk.inputs(), ["click"]);
    assert!(!b.desk.listening());
}

#[tokio::test(start_paused = true)]
async fn named_speech_insertion_needs_one_writable_match_and_manual_review() {
    let b = window();
    {
        let mut controls = b.desk.controls.lock().unwrap();
        controls[3].name = "城市".into();
        controls[4].name = "城市".into(); // A matching read-only label is not a field.
    }
    b.speaking_panel().await;
    let one = b.sentence("在城市输入北京").await;
    assert_eq!(one.controls.unwrap().selected, Some(4));
    let intent = one.pending.unwrap();
    assert_eq!(intent.action, DesktopAction::Type);
    assert_eq!(intent.text.as_deref(), Some("北京"));
    assert!(b.desk.inputs().is_empty());

    {
        let mut controls = b.desk.controls.lock().unwrap();
        controls[4].role = "输入框".into();
        controls[4].actions.push(DesktopAction::Type);
    }
    b.speaking_panel().await;
    let many = b.sentence("在城市输入北京").await;
    let panel = many.controls.unwrap();
    assert_eq!(panel.rows.iter().map(|r| r.number).collect::<Vec<_>>(), [4, 5]);
    assert!(panel.selected.is_none() && many.pending.is_none());
    b.engine.command(Command::Confirm(intent));
    assert!(b.view().await.pending.is_none() && b.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_partial_never_changes_the_base_of_a_reference_or_reapplies_an_append() {
    let b = window();
    let revision = b.scan().await.revision;
    b.search(revision, "City").await;
    b.engine.command(Command::ToggleVoice);
    b.view().await;
    b.desk.hear(Heard::Voice(true));
    b.hears("在这");
    b.view().await;
    b.hears("在这里输入北京");
    b.desk.hear(Heard::Voice(false));
    sleep(Duration::from_millis(250)).await;
    b.hears("在这里输入北经");
    sleep(Duration::from_millis(200)).await;
    assert!(b.view().await.pending.is_none());
    b.hears("在这里输入北京");
    sleep(Duration::from_millis(410)).await;
    let first = b.view().await.pending.unwrap();
    assert_eq!(first.text.as_deref(), Some("北京"));
    let changed = b.sentence("在这里输入北京，把它改成南京").await;
    assert_eq!(changed.pending.unwrap().text.as_deref(), Some("南京"));
    b.desk.hear(Heard::Voice(true));
    b.hears("在这里输入北京，把它改成南京，追加南");
    b.hears("在这里输入北京，把它改成南京，追加南站");
    b.desk.hear(Heard::Voice(false));
    sleep(Duration::from_millis(410)).await;
    let last = b.view().await.pending.unwrap();
    assert_eq!(last.text.as_deref(), Some("南京南站"));
    b.engine.command(Command::Confirm(first));
    assert!(b.desk.inputs().is_empty());
    b.engine.command(Command::Confirm(last));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(b.desk.inputs(), ["type:南京南站"]);
}

#[tokio::test(start_paused = true)]
async fn a_chosen_remote_service_does_not_hear_local_commands_or_conversation() {
    let b = window();
    b.connect(trae()).await;
    b.engine.command(Command::Realtime(Some(RealtimeAccess {
        provider: Provider::Gemini,
        key: "sample".into(),
        model: String::new(),
        base_url: String::new(),
        acts: true,
        share_agent_reply: false,
        share_controls: false,
    })));
    b.speaking_panel().await;
    for phrase in [
        "不要点击保存副本",
        "请别向下滚动",
        "点保存副本吗？",
        "告诉我怎么点击这个",
        "你能输入北京吗",
        "我在说向下滚动",
        "停止按钮在哪",
        "确认执行",
        "发送",
        "第十二个",
        "点击这个",
    ] {
        let v = b.sentence(phrase).await;
        assert!(
            v.pending.is_none() && v.controls.unwrap().selected.is_none(),
            "{phrase}"
        );
        assert!(v.dictation.is_empty() && !v.sharing, "{phrase}");
    }
    let pending = b.sentence("在City输入北京").await.pending.unwrap();
    assert_eq!(pending.text.as_deref(), Some("北京"));
    assert!(b.sentence("取消刚才那个").await.pending.is_none());
    b.engine.command(Command::Confirm(pending));
    assert!(b.view().await.controls.is_some());
    assert!(b.desk.inputs().is_empty() && b.desk.wheeled() == 0);
    assert!(b.host.sent.lock().unwrap().is_empty() && *b.window.sends.lock().unwrap() == 0);
    assert!(b.service.setups.lock().unwrap().is_empty() && b.desk.recording().is_none());
    b.local(LocalCommand::Close);
    assert!(!b.view().await.listening);
    assert_eq!(b.view().await.realtime.unwrap().provider, Provider::Gemini);
}

#[tokio::test(start_paused = true)]
async fn late_completions_cannot_split_a_negation_or_revive_a_rejected_operation() {
    let b = window();
    b.speaking_panel().await;
    b.sentence("不要").await;
    b.hears("不要向下滚动");
    sleep(Duration::from_millis(410)).await;
    assert!(b.view().await.pending.is_none());
    let pending = b.sentence("输入北").await.pending.unwrap();
    b.hears("输入北京");
    sleep(Duration::from_millis(410)).await;
    assert_eq!(b.view().await.pending.unwrap().text.as_deref(), Some("北京"));
    b.engine.command(Command::Reject);
    b.hears("输入北京市");
    sleep(Duration::from_millis(410)).await;
    b.engine.command(Command::Confirm(pending));
    assert!(b.view().await.pending.is_none());
    assert!(b.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn questions_revised_after_the_hold_and_keyboard_edits_invalidate_old_reviews() {
    let b = window();
    let revision = b.speaking_panel().await;
    let prior = b.sentence("点击保存副本").await.pending.unwrap();
    b.hears("点击保存副本吗？");
    b.engine.command(Command::Confirm(prior));
    sleep(Duration::from_millis(450)).await;
    assert!(b.view().await.pending.is_none());
    assert_eq!(b.sentence("查找按钮").await.controls.unwrap().rows.len(), 2);
    assert_eq!(b.sentence("打开第一个").await.controls.unwrap().selected, Some(2));
    assert!(b.sentence("点这个").await.pending.is_some());
    b.desk.hear(Heard::Voice(true));
    b.hears("输入上海");
    b.desk.hear(Heard::Voice(false));
    b.search(revision, "#5").await;
    sleep(Duration::from_secs(1)).await;
    let v = b.view().await;
    assert!(!v.listening && v.pending.is_none());
    assert_eq!(v.controls.unwrap().selected, Some(5));
    assert!(b.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn restarting_stopping_expiring_and_losing_the_microphone_revoke_pending_speech() {
    let b = window();
    let revision = b.speaking_panel().await;
    b.hears("点击保存副本");
    let next = b.scan().await;
    assert_ne!(revision, next.revision);
    b.local(LocalCommand::Listen {
        revision,
        enabled: true,
    });
    sleep(Duration::from_secs(1)).await;
    assert!(!b.view().await.listening && b.view().await.pending.is_none());
    *b.desk.microphone.lock().unwrap() = Err("未连接麦克风".into());
    b.engine.command(Command::ToggleVoice);
    assert!(
        b.until(|v| v.status.contains("麦克风") && !v.listening)
            .await
            .controls
            .is_some()
    );
    *b.desk.microphone.lock().unwrap() = Ok(());
    b.engine.command(Command::ToggleVoice);
    b.view().await;
    let stale = b.sentence("往下翻").await.pending.unwrap();
    b.desk.hear(Heard::Ended(Some("设备断开".into())));
    b.local(LocalCommand::Continuous {
        revision: next.revision,
        intent: stale,
    });
    assert!(!b.view().await.listening && b.view().await.pending.is_none());
    b.engine.command(Command::ToggleVoice);
    b.view().await;
    b.hears("点击保存副本");
    b.engine.command(Command::Stop);
    sleep(Duration::from_secs(1)).await;
    assert!(!b.view().await.listening && b.view().await.pending.is_none());
    b.speaking_panel().await;
    sleep(Duration::from_secs(91)).await;
    assert!(!b.view().await.listening && b.view().await.controls.unwrap().rows.is_empty());
    assert!(b.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_scroll_request_can_name_the_window_without_naming_a_control() {
    let b = window();
    b.speaking_panel().await;
    for (words, action) in [
        ("滚动窗口", DesktopAction::ScrollDown),
        ("请帮我滚动一下这个窗口", DesktopAction::ScrollDown),
        ("滚一下窗口", DesktopAction::ScrollDown),
        ("把窗口往上滚一点", DesktopAction::ScrollUp),
        ("向下滚动页面", DesktopAction::ScrollDown),
        ("窗口往上滑动一下", DesktopAction::ScrollUp),
        ("往下翻一页", DesktopAction::ScrollDown),
        ("上一页", DesktopAction::ScrollUp),
    ] {
        let v = b.sentence(words).await;
        assert_eq!(v.controls.unwrap().selected, Some(1), "{words}");
        assert_eq!(v.pending.map(|i| i.action), Some(action), "{words}");
    }
    for words in ["我在说滚动窗口", "不要滚动窗口", "能不能往下滚动窗口", "滚动窗口吗？"] {
        assert!(b.sentence(words).await.pending.is_none(), "{words}");
    }
    assert!(b.desk.inputs().is_empty());
    let intent = b.sentence("帮我滚动窗口").await.pending.unwrap();
    b.engine.command(Command::Confirm(intent));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(b.desk.inputs(), ["scrollDown"]);
    assert_eq!(b.desk.wheeled(), 0);
}

#[tokio::test(start_paused = true)]
async fn multiple_scroll_areas_require_a_choice_and_a_question_cannot_resume_scrolling() {
    let b = window();
    {
        let mut controls = b.desk.controls.lock().unwrap();
        controls[4].actions = vec![DesktopAction::ScrollUp, DesktopAction::ScrollDown];
        controls[4].role = "滚动区".into();
    }
    let revision = b.speaking_panel().await;
    let v = b.sentence("滚动窗口").await;
    assert!(v.pending.is_none() && v.controls.unwrap().selected.is_none());
    let v = b.sentence("滚动窗口，第二个").await;
    assert_eq!(v.controls.unwrap().selected, Some(5));
    assert!(b.desk.inputs().is_empty());
    b.local(LocalCommand::Continuous {
        revision,
        intent: v.pending.unwrap(),
    });
    b.until(|_| !b.desk.inputs().is_empty()).await;
    b.sentence("滚动窗口，第二个，窗口往上滚吗？").await;
    sleep(Duration::from_secs(1)).await;
    assert_eq!(b.desk.inputs(), ["scrollDown"]);
    b.sentence("把窗口往上滚一点").await;
    b.until(|_| b.desk.inputs().last().is_some_and(|s| s == "scrollUp"))
        .await;
    b.hears("把窗口往上滚一点，停");
    assert!(!b.view().await.listening);
    assert_eq!(b.desk.wheeled(), 0);
}

fn field_window(old: &str) -> (Bench, Arc<Mutex<String>>) {
    let b = window();
    let field = Arc::new(Mutex::new(old.to_owned()));
    {
        let mut rows = b.desk.controls.lock().unwrap();
        rows[3].name = "城市".into();
        rows[3].actions.push(DesktopAction::Replace);
        rows[3].spot.field = Some(field.clone());
    }
    (b, field)
}

#[tokio::test(start_paused = true)]
async fn an_edit_needs_exact_approval_and_a_fresh_unchanged_field() {
    let (b, field) = field_window("北京");
    b.speaking_panel().await;
    b.sentence("把输入窗口的内容改成南京").await;
    let review = b.until(|v| v.pending.is_some()).await;
    assert_eq!(review.controls.as_ref().unwrap().selected, Some(4));
    assert!(!serde_json::to_string(&review).unwrap().contains("北京"));
    let intent = review.pending.unwrap();
    assert_eq!(intent.action, DesktopAction::Replace);
    assert_eq!(intent.text.as_deref(), Some("南京"));
    assert_eq!(*field.lock().unwrap(), "北京");
    let mut forged = intent.clone();
    forged.text = Some(String::new());
    b.engine.command(Command::Confirm(forged));
    assert_eq!(b.view().await.pending, Some(intent.clone()));
    *field.lock().unwrap() = "用户改过".into();
    b.engine.command(Command::Confirm(intent));
    b.until(|v| v.status.contains("内容已变化")).await;
    assert_eq!(*field.lock().unwrap(), "用户改过");

    b.speaking_panel().await;
    b.sentence("把城市输入框改成上海").await;
    let edit = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    b.engine.command(Command::Confirm(edit));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(*field.lock().unwrap(), "上海");
}

#[tokio::test(start_paused = true)]
async fn deleting_a_literal_is_not_an_unconditional_clear() {
    let (b, field) = field_window("北京市");
    b.speaking_panel().await;
    b.sentence("删除北京").await;
    let refusal = b.until(|v| v.status.contains("原文不同")).await;
    assert!(refusal.pending.is_none());
    assert_eq!(*field.lock().unwrap(), "北京市");
    *field.lock().unwrap() = "北京".into();
    for words in [
        "不要删除北京",
        "删除北京吗",
        "把输入框改成",
        "删除",
        "说说怎么清空输入框",
    ] {
        let v = b.sentence(words).await;
        assert!(v.pending.is_none() && v.controls.unwrap().selected.is_none(), "{words}");
    }
    b.sentence("删除北京").await;
    let clear = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    assert_eq!(clear.expected.as_deref(), Some("北京"));
    assert_eq!(clear.text.as_deref(), Some(""));
    b.engine.command(Command::Reject);
    b.engine.command(Command::Confirm(clear));
    assert!(b.view().await.pending.is_none());
    assert_eq!(*field.lock().unwrap(), "北京");
    b.sentence("清空城市输入框").await;
    let clear = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    assert!(clear.expected.is_none());
    b.engine.command(Command::Confirm(clear));
    b.until(|v| v.status.contains("已执行")).await;
    assert!(field.lock().unwrap().is_empty());
}

#[tokio::test(start_paused = true)]
async fn draft_correction_never_implies_overwriting_an_existing_value() {
    let (b, field) = field_window("已有内容");
    b.speaking_panel().await;
    for (line, text) in [
        ("在城市输入北京，不对，改成南京", "南京"),
        ("输入把输入框改成上海", "把输入框改成上海"),
    ] {
        let intent = b.sentence(line).await.pending.unwrap();
        assert_eq!(intent.action, DesktopAction::Type);
        assert_eq!(intent.text.as_deref(), Some(text));
    }
    assert_eq!(*field.lock().unwrap(), "已有内容");
}

#[tokio::test(start_paused = true)]
async fn changing_a_literal_matches_the_entire_original_and_preserves_the_new_payload() {
    let (b, field) = field_window("北京");
    b.speaking_panel().await;
    b.sentence("把北京改成New York 123").await;
    let intent = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    assert_eq!(intent.expected.as_deref(), Some("北京"));
    assert_eq!(intent.text.as_deref(), Some("New York 123"));
    b.engine.command(Command::Confirm(intent));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(*field.lock().unwrap(), "New York 123");
}

#[tokio::test(start_paused = true)]
async fn a_typed_replacement_uses_the_named_field_and_rejects_a_stale_confirmation() {
    let (b, field) = field_window("北京");
    let revision = b.scan().await.revision;
    let result = b.search(revision, "把城市改成上海").await;
    assert_eq!(result.selected, Some(4));
    b.local(LocalCommand::Preview {
        revision,
        number: 4,
        query: result.query,
    });
    let pending = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    assert_eq!(pending.action, DesktopAction::Replace);
    assert!(pending.expected.is_none());
    b.search(revision, "滚动窗口").await;
    b.engine.command(Command::Confirm(pending));
    let now = b.view().await;
    assert!(now.pending.is_none());
    assert_eq!(now.controls.unwrap().action, DesktopAction::ScrollDown);
    assert_eq!(*field.lock().unwrap(), "北京");
}

#[tokio::test(start_paused = true)]
async fn an_ambiguous_replacement_stays_unapproved_until_the_user_selects_a_field() {
    let (b, field) = field_window("北京");
    {
        let mut rows = b.desk.controls.lock().unwrap();
        rows[4].role = "输入框".into();
        rows[4].actions.push(DesktopAction::Replace);
        rows[4].spot.field = Some(Arc::new(Mutex::new("保留".into())));
    }
    b.speaking_panel().await;
    let v = b.sentence("改成上海").await;
    assert!(v.pending.is_none() && v.controls.unwrap().selected.is_none());
    b.sentence("第一个").await;
    let old = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    b.desk.hear(Heard::Voice(true));
    b.engine.command(Command::Confirm(old));
    b.hears("第一个，改成广州");
    b.desk.hear(Heard::Voice(false));
    sleep(Duration::from_millis(410)).await;
    let next = b.until(|v| v.pending.is_some()).await.pending.unwrap();
    assert_eq!(next.text.as_deref(), Some("广州"));
    b.engine.command(Command::Confirm(next));
    b.until(|v| v.status.contains("已执行")).await;
    assert_eq!(*field.lock().unwrap(), "广州");
}

#[tokio::test(start_paused = true)]
async fn continuous_voice_control_is_bound_to_one_area_and_does_not_resume_for_chatter() {
    let b = window();
    b.scroll().await;
    b.until(|v| v.controls.as_ref().unwrap().scrolling && !b.desk.inputs().is_empty())
        .await;
    b.desk.spot.lock().unwrap().as_mut().unwrap().point.y = 900.0;
    b.desk.hear(Heard::Voice(true));
    b.view().await;
    let stopped = b.desk.inputs();
    assert_eq!(stopped, ["scrollDown"]);
    sleep(Duration::from_secs(1)).await;
    b.hears("往下翻我刚才说的对吗？");
    b.desk.hear(Heard::Voice(false));
    sleep(Duration::from_secs(1)).await;
    assert_eq!(b.desk.inputs(), stopped);
    let faster = b.sentence("快一点").await;
    assert!(faster.status.contains("3 / 3"));
    b.until(|_| b.desk.inputs().len() > stopped.len()).await;
    b.sentence("向上滚动").await;
    b.until(|_| b.desk.inputs().last().is_some_and(|s| s == "scrollUp"))
        .await;
    b.desk.hear(Heard::Voice(true));
    b.hears("停");
    let ended = b.view().await;
    assert!(!ended.listening && ended.controls.unwrap().rows.is_empty());
    let count = b.desk.inputs().len();
    sleep(Duration::from_secs(2)).await;
    assert_eq!(b.desk.inputs().len(), count);
    assert_eq!(b.desk.wheeled(), 0);
}

#[tokio::test(start_paused = true)]
async fn scroll_authority_expires_even_while_held_and_dies_with_the_device() {
    for stop in [false, true] {
        let b = window();
        b.scroll().await;
        b.until(|_| !b.desk.inputs().is_empty()).await;
        if stop {
            b.desk.hear(Heard::Ended(Some("设备断开".into())));
        } else {
            b.desk.hear(Heard::Voice(true));
        }
        sleep(Duration::from_secs(16)).await;
        let v = b.view().await;
        assert!(!v.listening && v.controls.unwrap().rows.is_empty());
        assert_eq!(b.desk.inputs(), ["scrollDown"]);
    }
    let b = window();
    b.desk.controls.lock().unwrap()[0].spot.outcome = Err("窗口已移动".into());
    b.scroll().await;
    b.until(|v| v.status.contains("已移动") && !v.listening).await;
    assert!(b.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_late_asr_reset_during_manual_selection_cannot_hide_a_stop_after_grant() {
    let b = window();
    let revision = b.speaking_panel().await;
    b.sentence("查找一个很长的控件名字").await;
    let view = b.sentence("查找一个很长的控件名字往下翻").await;
    let panel = view.controls.unwrap();
    b.local(LocalCommand::Select { revision, number: 1 });
    let intent = b.preview(&panel, 1).await.unwrap();
    // ASR replaces the cumulative string while manual selection owns the UI.
    b.hears("翻");
    b.local(LocalCommand::Continuous { revision, intent });
    b.until(|_| !b.desk.inputs().is_empty()).await;
    // A quiet stop can arrive without a new Voice(true). It may stop but not resume.
    b.hears("翻停");
    let ended = b.view().await;
    assert!(!ended.listening && ended.controls.unwrap().rows.is_empty());
    assert_eq!(b.desk.inputs(), ["scrollDown"]);

    let b = window();
    b.scroll().await;
    b.until(|_| !b.desk.inputs().is_empty()).await;
    b.hears("继续");
    sleep(Duration::from_secs(1)).await;
    assert_eq!(b.desk.inputs(), ["scrollDown"]);
    b.hears("停");
    assert!(!b.view().await.listening);
}

#[tokio::test(start_paused = true)]
async fn stopping_a_run_or_a_delayed_mic_start_invalidates_their_callbacks() {
    let b = window();
    let revision = b.scan().await.revision;
    b.desk.asking.store(true, Ordering::Relaxed);
    b.local(LocalCommand::Listen {
        revision,
        enabled: true,
    });
    assert!(b.view().await.listening && !b.desk.listening());
    b.local(LocalCommand::Listen {
        revision,
        enabled: false,
    });
    assert!(!b.view().await.listening);
    b.desk.asking.store(false, Ordering::Relaxed);
    b.scroll().await;
    b.until(|_| !b.desk.inputs().is_empty()).await;
    b.engine.command(Command::Stop);
    b.view().await;
    assert!(!b.desk.hear(Heard::Text("向上滚动".into())));
    sleep(Duration::from_secs(1)).await;
    assert_eq!(b.desk.inputs(), ["scrollDown"]);
    assert!(!b.view().await.controls.unwrap().scrolling);
}
