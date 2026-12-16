// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session against a scripted microphone and desktop, under paused time.

mod common;

use std::collections::BTreeMap;
use std::time::Duration;

use common::{Bench, Host, trae};
use openskydive_core::DesktopAction;
use openskydive_engine::{Command, Phase};
use openskydive_platform::Heard;
use serde::Deserialize;
use tokio::time::{Instant, sleep, sleep_until};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

impl Bench {
    /// A picked target with the live session listening. `scroll` grants spoken scrolling.
    async fn listening(host: Host, scroll: bool) -> Self {
        let bench = Bench::new(host);
        bench.pick().await;
        bench.engine.command(Command::AllowScroll(scroll));
        bench.engine.command(Command::ToggleLive);
        assert!(bench.view().await.live);
        bench
    }

    /// One utterance: the voice starts, the recognizer reports each transcript in turn 100 ms
    /// apart, and the voice stops.
    async fn say(&self, transcripts: &[&str]) {
        self.desk.hear(Heard::Voice(true));
        for text in transcripts {
            sleep(ms(100)).await;
            self.desk.hear(Heard::Text((*text).into()));
        }
        self.desk.hear(Heard::Voice(false));
    }
}

fn downs(n: usize) -> Vec<&'static str> {
    vec!["scrollDown"; n]
}

#[tokio::test(start_paused = true)]
async fn a_correction_holds_the_scroll_at_once_and_then_reverses_it() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.say(&["向下", "向下滚动"]).await;
    sleep(ms(350)).await;
    assert!(
        bench.desk.inputs().is_empty(),
        "a command waits until it has stood in silence"
    );
    sleep(ms(200)).await;
    assert_eq!(bench.desk.inputs(), downs(2));

    // The voice alone holds the next step, long before any words arrive.
    bench.desk.hear(Heard::Voice(true));
    sleep(ms(600)).await;
    assert_eq!(bench.desk.inputs(), downs(2));
    assert!(bench.view().await.status.contains("已暂停"));

    bench.desk.hear(Heard::Text("向下滚动不对向上滚动".into()));
    bench.desk.hear(Heard::Voice(false));
    sleep(ms(1000)).await;
    assert_eq!(
        bench.desk.inputs(),
        [
            "scrollDown",
            "scrollDown",
            "scrollUp",
            "scrollUp",
            "scrollUp",
            "scrollUp"
        ]
    );
    assert_eq!(bench.view().await.status, "已向上滚动 4 步");
}

#[tokio::test(start_paused = true)]
async fn background_noise_only_pauses_and_a_negation_cancels() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.say(&["往下翻一页"]).await;
    sleep(ms(450)).await;
    assert_eq!(bench.desk.inputs(), downs(1));

    // A voice without words: the run waits, then carries on by itself.
    bench.say(&[]).await;
    sleep(ms(300)).await;
    assert_eq!(bench.desk.inputs(), downs(1));
    sleep(ms(400)).await;
    assert!(bench.desk.inputs().len() > 1);

    bench.say(&["往下翻一页不要向下滚动"]).await;
    sleep(ms(1500)).await;
    let reached = bench.desk.inputs().len();
    assert!(reached < 8, "the remaining steps were dropped");
    assert_eq!(bench.view().await.status, "已取消滚动");
    sleep(ms(2000)).await;
    assert_eq!(bench.desk.inputs().len(), reached);
}

#[tokio::test(start_paused = true)]
async fn a_spoken_stop_cancels_the_request_and_keeps_listening_on_the_target() {
    let bench = Bench::new(Host {
        delay: Duration::from_secs(600),
        ..Host::default()
    });
    bench.connect(trae()).await;
    bench.pick().await;
    bench.engine.command(Command::AllowScroll(true));
    assert!(bench.engine.submit("整理这张表".into()).await);
    bench.engine.command(Command::ToggleLive);

    // The recognizer is late with the rest of a question. Nothing stops on its first word.
    bench.say(&["停止"]).await;
    sleep(ms(300)).await;
    bench.desk.hear(Heard::Text("停止按钮在哪".into()));
    sleep(ms(2000)).await;
    let asked = bench.view().await;
    assert!(matches!(asked.phase, Phase::Running { .. }));
    assert_eq!(asked.dictation, "停止按钮在哪");

    bench.say(&["停止按钮在哪停一下"]).await;
    sleep(ms(600)).await;
    let stopped = bench.view().await;
    assert_eq!(stopped.phase, Phase::Stopped);
    assert_eq!(*bench.host.stops.lock().unwrap(), ["k"]);
    assert!(stopped.live && stopped.target.is_some() && stopped.allows_scroll);

    bench.say(&["停止按钮在哪停一下向上滚动一点"]).await;
    sleep(ms(1000)).await;
    assert_eq!(bench.desk.inputs(), ["scrollUp", "scrollUp"]);
}

#[tokio::test(start_paused = true)]
async fn without_the_standing_permission_a_spoken_scroll_is_only_proposed() {
    let bench = Bench::listening(Host::default(), false).await;
    bench.say(&["向下滚动"]).await;
    sleep(ms(600)).await;
    let refused = bench.view().await;
    assert!(refused.status.contains("语音滚动未开启") && refused.pending.is_none());

    bench.engine.command(Command::AllowInput(true));
    bench.say(&["向下滚动向下滚动"]).await;
    sleep(ms(600)).await;
    let proposed = bench.view().await;
    assert_eq!(
        proposed.pending.map(|intent| intent.action),
        Some(DesktopAction::ScrollDown)
    );
    assert!(bench.desk.inputs().is_empty());

    // Taking it back by voice withdraws the proposal too.
    bench.say(&["向下滚动向下滚动不对"]).await;
    sleep(ms(600)).await;
    assert_eq!(bench.view().await.pending, None);
    assert!(bench.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn a_run_ends_where_the_content_ends_or_the_window_moved() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.desk.leave_room(2);
    bench.say(&["向下滚动"]).await;
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.inputs(), downs(3));
    assert_eq!(bench.view().await.status, "向下滚动 2 步后位置不再变化，已停下");

    bench.desk.leave_room(usize::MAX);
    bench.desk.move_away();
    bench.say(&["向下滚动向上滚动"]).await;
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.inputs(), downs(3));
    assert!(bench.view().await.status.contains("目标已改变"));
}

#[tokio::test(start_paused = true)]
async fn a_global_stop_mid_run_sends_nothing_more_and_ends_the_session() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.say(&["往下翻一页"]).await;
    sleep(ms(450)).await;
    assert_eq!(bench.desk.inputs(), downs(1));
    bench.engine.command(Command::Stop);
    sleep(ms(3000)).await;
    let view = bench.view().await;
    assert_eq!(bench.desk.inputs(), downs(1));
    assert!(!view.live && !view.listening && !bench.desk.listening() && view.target.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_late_rewrite_of_decided_words_does_not_run_them_again() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.say(&["下下滚动"]).await;
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.inputs(), downs(4));
    // The recognizer corrects itself seconds later, with nobody speaking.
    bench.desk.hear(Heard::Text("向下滚动。".into()));
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.inputs(), downs(4));
    // After new speech the recognizer starts over, and that is a new request.
    bench.say(&["向上滚动"]).await;
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.inputs().len(), 8);
}

#[tokio::test(start_paused = true)]
async fn other_words_collect_in_the_draft_until_the_user_says_send() {
    let bench = Bench::listening(Host::default(), true).await;
    bench.say(&["打开", "打开设置"]).await;
    sleep(ms(1000)).await;
    assert_eq!(*bench.window.sends.lock().unwrap(), 0);
    bench.say(&["打开设置把字号调大"]).await;
    sleep(ms(1300)).await;
    assert_eq!(bench.view().await.dictation, "打开设置把字号调大");

    bench.say(&["打开设置把字号调大发送"]).await;
    sleep(ms(600)).await;
    assert_eq!(*bench.window.sends.lock().unwrap(), 1);
    assert_eq!(bench.view().await.dictation, "打开设置把字号调大");

    // The window submits its draft in answer. The session stays open with an empty one.
    assert!(bench.engine.submit("打开设置把字号调大".into()).await);
    let sent = bench.view().await;
    assert!(sent.live && sent.dictation.is_empty());
    assert_eq!(
        sent.phase,
        Phase::Running {
            text: "打开设置把字号调大".into()
        }
    );
    assert!(bench.desk.inputs().is_empty());
}

#[tokio::test(start_paused = true)]
async fn dictation_and_the_live_session_share_one_microphone() {
    let bench = Bench::new(Host::default());
    bench.engine.command(Command::ToggleVoice);
    assert!(bench.view().await.listening && !bench.view().await.live);
    bench.engine.command(Command::ToggleLive);
    let switched = bench.view().await;
    assert!(switched.live && bench.desk.listening());
    // Plain dictation never acts on what it hears.
    bench.engine.command(Command::ToggleVoice);
    bench.pick().await;
    bench.engine.command(Command::AllowScroll(true));
    bench.say(&["向下滚动"]).await;
    sleep(ms(1500)).await;
    assert!(bench.desk.inputs().is_empty());
    assert_eq!(bench.view().await.dictation, "向下滚动");
}

#[derive(Deserialize)]
struct Sample {
    i: u32,
    group: String,
    text: String,
    start: u64,
    end: u64,
    traces: BTreeMap<String, Vec<(u64, String)>>,
}

#[derive(Deserialize)]
struct Recorded {
    samples: Vec<Sample>,
}

struct Outcome {
    inputs: Vec<String>,
    stopped: bool,
    /// From the end of speech to the first scroll step.
    first_step: Option<Duration>,
}

/// Plays one recorded utterance into a live session that has a request running and may
/// scroll. The voice is reported from onset until the gate's 250 ms hangover after offset.
async fn replay(sample: &Sample, trace: &[(u64, String)]) -> Outcome {
    let bench = Bench::new(Host {
        delay: Duration::from_secs(3600),
        ..Host::default()
    });
    bench.connect(trae()).await;
    bench.pick().await;
    bench.engine.command(Command::AllowScroll(true));
    assert!(bench.engine.submit("先做着".into()).await);
    bench.engine.command(Command::ToggleLive);
    bench.view().await;

    let mut events: Vec<(u64, Heard)> = trace
        .iter()
        .map(|(at, text)| (*at, Heard::Text(text.clone())))
        .collect();
    events.push((sample.start, Heard::Voice(true)));
    events.push((sample.end + 250, Heard::Voice(false)));
    events.sort_by_key(|(at, _)| *at);
    let last = events.last().map_or(0, |(at, _)| *at);
    let mut events = events.into_iter().peekable();
    let (origin, mut first_step) = (Instant::now(), None);
    for now in (0..last + 4000).step_by(10) {
        sleep_until(origin + ms(now)).await;
        while let Some((_, heard)) = events.next_if(|(at, _)| *at <= now) {
            bench.desk.hear(heard);
        }
        if first_step.is_none() && !bench.desk.inputs().is_empty() {
            first_step = Some(ms(now.saturating_sub(sample.end)));
        }
    }
    Outcome {
        inputs: bench.desk.inputs(),
        stopped: !bench.host.stops.lock().unwrap().is_empty(),
        first_step,
    }
}

/// 390 recorded transcripts of real recognizers, errors and delays included. What matters is
/// what never happens: a negated or questioned command, or one for somebody else to carry
/// out, moves nothing and stops nothing. Run with `--nocapture` for the coverage figures.
#[tokio::test(start_paused = true)]
async fn recorded_transcripts_never_act_against_what_was_said() {
    let recorded: Recorded = serde_json::from_str(include_str!("fixtures/speech-zh.json")).unwrap();
    assert_eq!(recorded.samples.len(), 130);
    let mut figures = BTreeMap::<(String, &str), (usize, usize, Vec<u128>)>::new();
    for sample in &recorded.samples {
        for (recognizer, trace) in &sample.traces {
            let outcome = replay(sample, trace).await;
            let said = format!("#{} {recognizer} {}: {:?}", sample.i, sample.text, outcome.inputs);
            let heard_right = trace
                .last()
                .is_some_and(|(_, text)| text.trim_end_matches(['。', '？', ' ']) == sample.text);
            let wanted = match sample.text.as_str() {
                "向下滚动" => "scrollDown",
                "向上滚动" | "向下滚动，不对，向上滚动" => "scrollUp",
                _ => "",
            };
            assert!(outcome.inputs.iter().all(|input| input == wanted), "{said}");
            let acted = match sample.group.as_str() {
                "scroll" | "correct" => {
                    assert!(!outcome.stopped, "{said}");
                    !outcome.inputs.is_empty()
                }
                "stop" | "short" => outcome.stopped,
                _ => {
                    assert!(!outcome.stopped, "{said}");
                    false
                }
            };
            let kind = match sample.group.as_str() {
                "short" => "stop",
                "neg" | "question" | "task" => "no action",
                group => group,
            };
            let entry = figures.entry((recognizer.clone(), kind)).or_default();
            entry.0 += 1;
            if acted {
                entry.1 += 1;
                entry.2.extend(outcome.first_step.map(|wait| wait.as_millis()));
            }
            if heard_right && kind != "no action" {
                assert!(acted, "heard right but not carried out: {said}");
            }
        }
    }
    for ((recognizer, kind), (total, acted, mut waits)) in figures {
        waits.sort_unstable();
        let median = waits
            .get(waits.len() / 2)
            .map_or(String::new(), |wait| format!(", median {wait} ms after speech"));
        println!("{recognizer:7} {kind:10} carried out {acted}/{total}{median}");
    }
}
