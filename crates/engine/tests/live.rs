// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session against a scripted microphone and wheel, under paused time.

mod common;

use std::collections::BTreeMap;
use std::sync::atomic::Ordering;
use std::time::Duration;

use common::{Bench, Host, trae};
use openskydive_engine::{Command, Phase};
use openskydive_platform::Heard;
use serde::Deserialize;
use tokio::time::{Instant, sleep, sleep_until};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

impl Bench {
    /// The live session listening, with nothing picked: the wheel needs no target.
    async fn listening(host: Host) -> Self {
        let bench = Bench::new(host);
        bench.engine.command(Command::ToggleLive);
        assert!(bench.view().await.live);
        bench
    }

    /// The same with a request that keeps running.
    async fn working() -> Self {
        let bench = Bench::new(Host {
            delay: Duration::from_secs(3600),
            ..Host::default()
        });
        bench.connect(trae()).await;
        assert!(bench.engine.submit("整理这张表".into()).await);
        bench.engine.command(Command::ToggleLive);
        assert!(bench.view().await.live);
        bench
    }

    /// One utterance: the voice starts, the recognizer reports each transcript in turn 100 ms
    /// apart, and the voice stops. A transcript is everything heard since the session began.
    async fn say(&self, transcripts: &[&str]) {
        self.desk.hear(Heard::Voice(true));
        for text in transcripts {
            sleep(ms(100)).await;
            self.desk.hear(Heard::Text((*text).into()));
        }
        self.desk.hear(Heard::Voice(false));
    }

    /// How far the wheel turns over the next `n` ms. Positive is down.
    async fn turned(&self, n: u64) -> i64 {
        let before = self.desk.wheeled();
        sleep(ms(n)).await;
        self.desk.wheeled() - before
    }
}

#[tokio::test(start_paused = true)]
async fn the_wheel_turns_on_the_words_so_far_and_a_voice_holds_it_at_once() {
    let bench = Bench::listening(Host::default()).await;
    bench.desk.hear(Heard::Voice(true));
    bench.desk.hear(Heard::Text("向下".into()));
    assert_eq!(bench.turned(200).await, 0);
    // The speaker has not finished and nothing has settled, yet the wheel turns.
    bench.desk.hear(Heard::Text("向下滚".into()));
    assert!(bench.turned(200).await > 0);
    bench.desk.hear(Heard::Text("向下滚动".into()));
    bench.desk.hear(Heard::Voice(false));
    // It keeps turning at the usual pace until told otherwise.
    sleep(ms(2000)).await;
    let pace = bench.turned(1000).await;
    assert!((480..=560).contains(&pace), "{pace}");
    assert!(bench.view().await.status.contains("向下滚动中"));

    // A voice alone holds it, long before any word arrives.
    bench.desk.hear(Heard::Voice(true));
    assert_eq!(bench.turned(600).await, 0);
    bench.desk.hear(Heard::Text("向下滚动停".into()));
    bench.desk.hear(Heard::Voice(false));
    assert_eq!(bench.turned(4000).await, 0);
    assert_eq!(bench.view().await.status, "已停止滚动，仍在聆听");
}

#[tokio::test(start_paused = true)]
async fn a_correction_turns_the_wheel_around_mid_sentence() {
    let bench = Bench::listening(Host::default()).await;
    bench.desk.hear(Heard::Voice(true));
    bench.desk.hear(Heard::Text("向下滚动".into()));
    assert!(bench.turned(300).await > 0);
    bench.desk.hear(Heard::Text("向下滚动不对".into()));
    assert_eq!(bench.turned(300).await, 0);
    bench.desk.hear(Heard::Text("向下滚动不对向上滚动".into()));
    assert!(bench.turned(300).await < 0);
    bench.desk.hear(Heard::Voice(false));
    sleep(ms(1000)).await;
    assert!(bench.turned(500).await < 0);
}

#[tokio::test(start_paused = true)]
async fn a_voice_without_words_only_holds_the_wheel_for_a_moment() {
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["向下滚动"]).await;
    sleep(ms(1000)).await;
    assert!(bench.turned(300).await > 0);

    bench.say(&[]).await;
    assert_eq!(bench.turned(350).await, 0);
    sleep(ms(100)).await;
    assert!(bench.turned(500).await > 0);

    // Somebody talking nearby, or the user dictating, does not lose the place either.
    bench.say(&["向下滚动今天天气不错"]).await;
    sleep(ms(1500)).await;
    assert!(bench.turned(500).await > 0);
    assert_eq!(bench.view().await.dictation, "今天天气不错");
}

#[tokio::test(start_paused = true)]
async fn a_negated_command_never_moves_and_stops_what_moves() {
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["不要", "不要向下", "不要向下滚动"]).await;
    sleep(ms(2000)).await;
    assert_eq!(bench.desk.wheeled(), 0);

    bench.say(&["不要向下滚动向下滚动"]).await;
    sleep(ms(1000)).await;
    assert!(bench.turned(300).await > 0);
    bench.say(&["不要向下滚动向下滚动别往下翻"]).await;
    assert_eq!(bench.turned(3000).await, 0);
    assert_eq!(bench.view().await.status, "已取消滚动");
}

#[tokio::test(start_paused = true)]
async fn a_little_and_a_page_end_by_themselves() {
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["往下翻一点"]).await;
    sleep(ms(2000)).await;
    let short = bench.desk.wheeled();
    assert!((240..260).contains(&short), "{short}");
    assert_eq!(bench.view().await.status, "已向下滚动");

    // The words that say how far arrive after the verb. The run started without them
    // becomes the page that was asked for.
    bench.say(&["往下翻一点往上翻", "往下翻一点往上翻一页"]).await;
    sleep(ms(2000)).await;
    let page = bench.desk.wheeled() - short;
    assert!((-900..=-800).contains(&page), "{page}");
    assert_eq!(bench.turned(1000).await, 0);
}

#[tokio::test(start_paused = true)]
async fn pace_words_change_the_speed_and_the_next_run_keeps_it() {
    let bench = Bench::listening(Host::default()).await;
    let near = |pace: i64, wanted: i64| (wanted - 40..=wanted + 40).contains(&pace);
    bench.say(&["向下滚动"]).await;
    sleep(ms(1000)).await;
    assert!(near(bench.turned(1000).await, 520));

    bench.say(&["向下滚动快一点"]).await;
    sleep(ms(1000)).await;
    assert!(near(bench.turned(1000).await, 1100));
    // Said again in the same breath, it counts again.
    bench
        .say(&["向下滚动快一点再快一点", "向下滚动快一点再快一点再快一点"])
        .await;
    sleep(ms(1000)).await;
    assert!(near(bench.turned(1000).await, 4000));
    bench.say(&["向下滚动快一点再快一点再快一点慢一点"]).await;
    sleep(ms(1000)).await;
    assert!(near(bench.turned(1000).await, 2200));

    bench.say(&["向下滚动快一点再快一点再快一点慢一点停"]).await;
    sleep(ms(1000)).await;
    bench.say(&["向下滚动快一点再快一点再快一点慢一点停向上滚动"]).await;
    sleep(ms(1000)).await;
    assert!(near(bench.turned(1000).await, -2200));
}

#[tokio::test(start_paused = true)]
async fn the_first_stop_is_for_the_wheel_and_the_next_for_the_request() {
    let bench = Bench::working().await;
    bench.say(&["向下滚动"]).await;
    sleep(ms(1000)).await;
    assert!(bench.turned(300).await > 0);

    bench.say(&["向下滚动停"]).await;
    assert_eq!(bench.turned(2000).await, 0);
    assert!(matches!(bench.view().await.phase, Phase::Running { .. }));
    assert!(bench.host.stops.lock().unwrap().is_empty());

    sleep(ms(3000)).await;
    bench.say(&["向下滚动停停一下"]).await;
    sleep(ms(600)).await;
    let stopped = bench.view().await;
    assert_eq!(stopped.phase, Phase::Stopped);
    assert_eq!(*bench.host.stops.lock().unwrap(), ["k"]);
    assert!(stopped.live);
}

#[tokio::test(start_paused = true)]
async fn words_that_only_sounded_like_a_command_change_nothing_in_the_end() {
    let bench = Bench::working().await;
    bench.say(&["向下滚动"]).await;
    sleep(ms(1000)).await;

    // 停止 holds the wheel. The rest of the question lets it go on and stops no request.
    bench.desk.hear(Heard::Voice(true));
    bench.desk.hear(Heard::Text("向下滚动停止".into()));
    assert_eq!(bench.turned(600).await, 0);
    bench.desk.hear(Heard::Text("向下滚动停止按钮在哪".into()));
    bench.desk.hear(Heard::Voice(false));
    sleep(ms(1500)).await;
    assert!(bench.turned(500).await > 0);
    let asked = bench.view().await;
    assert!(matches!(asked.phase, Phase::Running { .. }));
    assert_eq!(asked.dictation, "停止按钮在哪");

    // A sentence that begins like a scroll takes back the run it started.
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["向下滚", "向下滚动条", "向下滚动条在哪"]).await;
    let started = bench.desk.wheeled();
    assert!(started > 0);
    assert_eq!(bench.turned(3000).await, 0);
    assert_eq!(bench.view().await.dictation, "向下滚动条在哪");
}

#[tokio::test(start_paused = true)]
async fn the_wheel_needs_the_accessibility_permission() {
    let bench = Bench::listening(Host::default()).await;
    bench.desk.accessibility.store(false, Ordering::Relaxed);
    bench.say(&["向下滚动"]).await;
    sleep(ms(2000)).await;
    assert_eq!(bench.desk.wheeled(), 0);
    assert!(bench.view().await.status.contains("辅助功能"));
}

#[tokio::test(start_paused = true)]
async fn a_run_ends_with_the_session_or_after_a_minute() {
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["向下滚动"]).await;
    sleep(ms(58_000)).await;
    assert!(bench.turned(1000).await > 0);
    sleep(ms(2000)).await;
    assert_eq!(bench.turned(3000).await, 0);
    assert_eq!(bench.view().await.status, "已连续滚动 1 分钟，自动停下");

    bench.say(&["向下滚动向上滚动"]).await;
    sleep(ms(1000)).await;
    assert!(bench.turned(300).await < 0);
    bench.engine.command(Command::Stop);
    assert_eq!(bench.turned(3000).await, 0);
    let view = bench.view().await;
    assert!(!view.live && !view.listening && !bench.desk.listening());
}

#[tokio::test(start_paused = true)]
async fn a_late_rewrite_of_decided_words_does_not_run_them_again() {
    let bench = Bench::listening(Host::default()).await;
    bench.say(&["下下滚动"]).await;
    sleep(ms(1000)).await;
    bench.say(&["下下滚动停"]).await;
    sleep(ms(1000)).await;
    let reached = bench.desk.wheeled();
    assert!(reached > 0);
    // The recognizer corrects itself seconds later, with nobody speaking.
    bench.desk.hear(Heard::Text("向下滚动。停。".into()));
    assert_eq!(bench.turned(3000).await, 0);
    // After new speech the recognizer starts over, and that is a new request.
    bench.say(&["向上滚动"]).await;
    assert!(bench.turned(1000).await < 0);
}

#[tokio::test(start_paused = true)]
async fn other_words_collect_in_the_draft_until_the_user_says_send() {
    let bench = Bench::listening(Host::default()).await;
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
    assert_eq!(bench.desk.wheeled(), 0);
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
    bench.say(&["向下滚动"]).await;
    sleep(ms(1500)).await;
    assert_eq!(bench.desk.wheeled(), 0);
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
    /// The furthest the wheel got each way, in pixels.
    down: i64,
    up: i64,
    /// Which way it was still turning three seconds after the last word.
    heading: i64,
    stopped: bool,
    /// From the end of speech to the first turn of the wheel, in ms. Negative when it
    /// turned while the speaker was still talking.
    first_turn: Option<i64>,
}

/// Plays one recorded utterance into a live session that has a request running. The voice
/// is reported from onset until the gate's 250 ms hangover after offset.
async fn replay(sample: &Sample, trace: &[(u64, String)]) -> Outcome {
    let bench = Bench::working().await;
    let mut events: Vec<(u64, Heard)> = trace
        .iter()
        .map(|(at, text)| (*at, Heard::Text(text.clone())))
        .collect();
    events.push((sample.start, Heard::Voice(true)));
    events.push((sample.end + 250, Heard::Voice(false)));
    events.sort_by_key(|(at, _)| *at);
    let last = events.last().map_or(0, |(at, _)| *at);
    let mut events = events.into_iter().peekable();
    let origin = Instant::now();
    let (mut down, mut up, mut first_turn, mut late) = (0, 0, None, 0);
    for now in (0..last + 3500).step_by(10) {
        sleep_until(origin + ms(now)).await;
        while let Some((_, heard)) = events.next_if(|(at, _)| *at <= now) {
            bench.desk.hear(heard);
        }
        let wheeled = bench.desk.wheeled();
        (down, up) = (down.max(wheeled), up.min(wheeled));
        if first_turn.is_none() && wheeled != 0 {
            first_turn = Some(now as i64 - sample.end as i64);
        }
        if now == last + 3000 {
            late = wheeled;
        }
    }
    Outcome {
        down,
        up,
        heading: bench.desk.wheeled() - late,
        stopped: !bench.host.stops.lock().unwrap().is_empty(),
        first_turn,
    }
}

/// 390 recorded transcripts of real recognizers, errors and delays included. What matters is
/// what never happens: the wheel never turns the wrong way, and a negated or questioned
/// command, or one for somebody else to carry out, turns nothing and stops nothing. Run with
/// `--nocapture` for the coverage figures.
#[tokio::test(start_paused = true)]
async fn recorded_transcripts_never_act_against_what_was_said() {
    let recorded: Recorded = serde_json::from_str(include_str!("fixtures/speech-zh.json")).unwrap();
    assert_eq!(recorded.samples.len(), 130);
    let mut figures = BTreeMap::<(String, &str), (usize, usize, Vec<i64>)>::new();
    for sample in &recorded.samples {
        for (recognizer, trace) in &sample.traces {
            let outcome = replay(sample, trace).await;
            let said = format!(
                "#{} {recognizer} {}: down {} up {} heading {}",
                sample.i, sample.text, outcome.down, outcome.up, outcome.heading
            );
            let heard_right = trace
                .last()
                .is_some_and(|(_, text)| text.trim_end_matches(['。', '？', ' ']) == sample.text);
            let acted = match (sample.group.as_str(), sample.text.as_str()) {
                ("scroll", "向下滚动") => {
                    assert!(outcome.up == 0 && !outcome.stopped, "{said}");
                    outcome.heading > 0
                }
                ("scroll", _) => {
                    assert!(outcome.down == 0 && !outcome.stopped, "{said}");
                    outcome.heading < 0
                }
                // Down first is what was said. What counts is where it ends up heading.
                ("correct", _) => {
                    assert!(outcome.heading <= 0 && !outcome.stopped, "{said}");
                    outcome.heading < 0
                }
                ("stop" | "short", _) => {
                    assert!(outcome.down == 0 && outcome.up == 0, "{said}");
                    outcome.stopped
                }
                _ => {
                    assert!(outcome.down == 0 && outcome.up == 0 && !outcome.stopped, "{said}");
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
                entry.2.extend(outcome.first_turn);
            }
            if heard_right && kind != "no action" {
                assert!(acted, "heard right but not carried out: {said}");
            }
        }
    }
    for ((recognizer, kind), (total, acted, mut waits)) in figures {
        waits.sort_unstable();
        let median = waits.get(waits.len() / 2).map_or(String::new(), |wait| {
            format!(", wheel turns {wait} ms after speech (median)")
        });
        println!("{recognizer:7} {kind:10} carried out {acted}/{total}{median}");
    }
}
