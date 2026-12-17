// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session: the microphone stays open and spoken commands turn the wheel over
//! whatever is under the pointer.
//!
//! A voice holds the wheel at once, long before any words arrive. Every transcript is read
//! as it comes and the wheel follows it straight away, also in the middle of a sentence, and
//! changes course when later words say otherwise. Silence then settles what cannot be taken
//! back: stopping the agent's request, sending the draft, keeping words for it.

use std::sync::Arc;
use std::sync::atomic::{AtomicI32, Ordering};
use std::time::Duration;

use openskydive_core::Failure;
use openskydive_core::speech::{Span, Spoken, Utterance, ends_sentence, interpret};
use openskydive_platform::Pointer;
use tokio::task::AbortHandle;
use tokio::time::{Instant, MissedTickBehavior, interval, sleep_until};

use super::{Msg, Workspace, abort, note};

/// How long a command must stand unchanged in silence before its words are spent and a stop
/// reaches the agent's request. Recognizers deliver words well after they were spoken, so a
/// shorter wait settles half a sentence: 停止 before 按钮在哪 arrives. The wheel does not
/// wait for this.
const COMMAND_HOLD: Duration = Duration::from_millis(400);
/// How long other words must stand before they count as a finished utterance.
const SETTLE: Duration = Duration::from_millis(1200);
/// How often the wheel turns.
const TICK: Duration = Duration::from_millis(16);
/// Pixels per second at each pace.
const PACES: [i32; 5] = [220, 520, 1100, 2200, 4000];
/// The pace an ongoing run starts at until the user asks for another.
const USUAL_PACE: usize = 1;
/// Pace and distance of a short run and of a page.
const SHORT: (usize, f64) = (2, 240.0);
const PAGE: (usize, f64) = (3, 800.0);
/// The share of the gap to the wanted speed that one tick closes, so a run eases in.
const EASE: f64 = 0.2;
/// An ongoing run ends by itself after turning this long.
const LONGEST: Duration = Duration::from_secs(60);
/// A stop this soon after the wheel last turned is about the wheel, not the agent's request.
const RECENT: Duration = Duration::from_secs(2);

/// What the live session has heard and not yet settled.
#[derive(Default)]
pub(super) struct Ear {
    speaking: bool,
    /// A voice began since the last decision.
    spoke: bool,
    /// The recognizer's transcript. Its first `consumed` bytes were decided on.
    whole: String,
    consumed: usize,
    /// When the voice stopped or the transcript last changed, whichever came later.
    quiet_since: Option<Instant>,
    /// Words kept for the draft.
    drafted: String,
    tag: u64,
    /// The command in the words still open that the wheel already follows, with its place.
    acted: Option<(Spoken, usize)>,
    /// The wheel was turning when these words began, or they turned it.
    about_wheel: bool,
    /// When a run last ended.
    rested: Option<Instant>,
    /// The pace the user last asked for.
    pace: Option<usize>,
}

impl Ear {
    fn pending(&self) -> &str {
        &self.whole[self.consumed..]
    }
}

/// One run of the wheel. Its task turns the wheel at `speed` until it ends or is aborted.
pub(super) struct Glide {
    /// Signed pixels per second, positive towards the end of the content. Zero while held.
    speed: Arc<AtomicI32>,
    down: bool,
    pace: usize,
    ongoing: bool,
    /// Someone is talking and the words have not said to go on.
    held_by_voice: bool,
    /// A spoken stop that silence has not settled yet.
    held_by_word: bool,
    task: AbortHandle,
    tag: u64,
}

impl Glide {
    fn apply(&self) {
        let pace = if self.held_by_voice || self.held_by_word {
            0
        } else {
            PACES[self.pace]
        };
        self.speed
            .store(if self.down { pace } else { -pace }, Ordering::Relaxed);
    }

    fn release(&mut self) {
        self.held_by_voice = false;
        self.held_by_word = false;
        self.apply();
    }
}

/// How a run ended by itself.
pub(crate) enum Rest {
    /// It went as far as asked.
    Reached,
    /// Nobody stopped it for [`LONGEST`].
    Tired,
}

/// Turns the wheel every tick at whatever `speed` says, easing towards it.
async fn turn(pointer: Arc<dyn Pointer>, speed: Arc<AtomicI32>, reach: Option<f64>) -> Result<Rest, Failure> {
    let mut ticks = interval(TICK);
    ticks.set_missed_tick_behavior(MissedTickBehavior::Skip);
    let (mut current, mut owed, mut gone, mut turned) = (0.0, 0.0, 0.0, Duration::ZERO);
    loop {
        ticks.tick().await;
        let wanted = f64::from(speed.load(Ordering::Relaxed));
        if wanted == 0.0 {
            // A hold stops dead. Easing out would keep moving after the user said stop.
            current = 0.0;
            continue;
        }
        current += (wanted - current) * EASE;
        owed += current * TICK.as_secs_f64();
        let pixels = owed.trunc();
        if pixels != 0.0 {
            owed -= pixels;
            pointer.wheel(pixels as i32)?;
            gone += pixels.abs();
        }
        turned += TICK;
        if reach.is_some_and(|reach| gone >= reach) {
            return Ok(Rest::Reached);
        }
        if turned >= LONGEST {
            return Ok(Rest::Tired);
        }
    }
}

fn title(down: bool) -> &'static str {
    if down { "向下滚动" } else { "向上滚动" }
}

/// Length in bytes of what two strings share from the start.
fn shared_prefix(a: &str, b: &str) -> usize {
    a.char_indices()
        .zip(b.chars())
        .find(|((_, x), y)| x != y)
        .map_or(a.len().min(b.len()), |((at, _), _)| at)
}

impl Workspace {
    pub(super) fn voice_changed(&mut self, speaking: bool) {
        note(&mut self.trace, format_args!("voice {speaking}"));
        self.ear.speaking = speaking;
        if speaking {
            self.ear.spoke = true;
            self.ear.tag = 0;
            // Nothing moves while someone talks, until the words say to go on.
            if self.hold_wheel() {
                self.ear.about_wheel = true;
            }
        } else {
            self.ear.quiet_since = Some(Instant::now());
            self.weigh();
        }
    }

    pub(super) fn transcribed(&mut self, text: String) {
        note(&mut self.trace, format_args!("text {text}"));
        let ear = &mut self.ear;
        if !text.starts_with(&ear.whole[..ear.consumed]) {
            // The recognizer rewrote what was already decided on. After new speech it has
            // started over or revised, so only the part that still matches stays decided.
            // Without new speech it is a late correction of old words and asks for nothing.
            ear.consumed = if ear.spoke {
                shared_prefix(&ear.whole[..ear.consumed], &text)
            } else {
                text.len()
            };
        }
        ear.whole = text;
        ear.quiet_since = Some(Instant::now());
        self.show_heard();
        self.weigh();
    }

    fn show_heard(&mut self) {
        self.dictation.clear();
        self.dictation.push_str(&self.ear.drafted);
        self.dictation.push_str(self.ear.pending());
    }

    /// The window took the draft. What was heard for it is spent.
    pub(super) fn sent_draft(&mut self) {
        if !self.ear.drafted.is_empty() {
            self.ear.drafted.clear();
            self.show_heard();
        }
    }

    pub(super) fn settle(&mut self, tag: u64) {
        if tag == self.ear.tag {
            self.weigh();
        }
    }

    /// Lets the wheel follow the words so far, then settles them once they have stood long
    /// enough in silence, or sets a timer for then.
    fn weigh(&mut self) {
        let heard = interpret(self.ear.pending());
        if !self.mini() {
            self.follow(&heard);
        }
        let (false, Some(since)) = (self.ear.speaking, self.ear.quiet_since) else {
            return;
        };
        let pending = self.ear.pending();
        let hold = if ends_sentence(pending) {
            Duration::ZERO
        } else if heard.decisive() || pending.trim().is_empty() {
            COMMAND_HOLD
        } else {
            SETTLE
        };
        let due = since + hold;
        if Instant::now() >= due {
            self.decide(heard);
        } else {
            let tag = self.tag();
            self.ear.tag = tag;
            self.spawn(async move {
                sleep_until(due).await;
                Msg::Settle(tag)
            });
        }
    }

    /// Moves the wheel as the words still open ask, without waiting for them to end. Only
    /// a change in what they ask for does anything, so a growing transcript does not start
    /// the same run twice, and a command said again counts again.
    fn follow(&mut self, heard: &Utterance) {
        let now = match heard.spoken {
            Spoken::Stop | Spoken::Continue | Spoken::Scroll { .. } | Spoken::Faster | Spoken::Slower => {
                Some((heard.spoken.clone(), heard.at))
            }
            Spoken::Nothing if heard.withdraws => Some((Spoken::Nothing, heard.at)),
            _ => None,
        };
        if now == self.ear.acted {
            return;
        }
        note(&mut self.trace, format_args!("wheel {now:?}"));
        let before = std::mem::replace(&mut self.ear.acted, now);
        match self.ear.acted.as_ref().map(|(spoken, _)| spoken.clone()) {
            Some(Spoken::Scroll { down, span }) => {
                self.glide(down, span);
            }
            Some(Spoken::Stop) => {
                if let Some(glide) = &mut self.glide {
                    glide.held_by_word = true;
                    glide.apply();
                    self.status = "已停下".into();
                }
            }
            Some(Spoken::Continue) => {
                if let Some(glide) = &mut self.glide {
                    glide.release();
                    self.status = format!("继续{}", title(glide.down));
                }
            }
            Some(Spoken::Faster) => self.pace(1),
            Some(Spoken::Slower) => self.pace(-1),
            // A correction or a negated command.
            Some(_) => {
                if self.end_glide() {
                    self.status = "已取消滚动".into();
                }
            }
            // More words made a sentence of what sounded like a command.
            None => match before {
                Some((Spoken::Scroll { .. }, _)) => {
                    self.end_glide();
                }
                Some((Spoken::Stop, _)) => {
                    if let Some(glide) = &mut self.glide {
                        glide.held_by_word = false;
                        glide.apply();
                    }
                }
                _ => {}
            },
        }
    }

    fn decide(&mut self, heard: Utterance) {
        note(&mut self.trace, format_args!("settle {:?}", heard.spoken));
        let task = self.mini().then(|| self.ear.pending().trim().to_owned());
        let ear = &mut self.ear;
        let about_wheel = ear.about_wheel || ear.rested.is_some_and(|at| at.elapsed() < RECENT);
        ear.consumed = ear.whole.len();
        ear.spoke = false;
        ear.quiet_since = None;
        ear.tag = 0;
        ear.acted = None;
        ear.about_wheel = false;
        if let Some(text) = task {
            if matches!(heard.spoken, Spoken::Stop) {
                self.status = "已停止本机任务".into();
            } else if !text.is_empty() {
                self.local_task(&text);
            }
            return;
        }
        if heard.withdraws {
            self.gate.reject();
        }
        match heard.spoken {
            // The wheel already followed these.
            Spoken::Nothing | Spoken::Continue | Spoken::Scroll { .. } | Spoken::Faster | Spoken::Slower => {}
            Spoken::Stop => {
                // The first stop is for what the user watches move. The request goes on.
                if self.end_glide() || about_wheel {
                    self.status = "已停止滚动，仍在聆听".into();
                } else {
                    self.halt();
                }
            }
            Spoken::Send => self.shell.send_draft(),
            Spoken::Text(words) => {
                let drafted = &mut self.ear.drafted;
                // Latin words need a space between utterances. Chinese does not.
                let latin = |c: char| c.is_ascii_alphanumeric();
                if drafted.ends_with(latin) && words.starts_with(latin) {
                    drafted.push(' ');
                }
                drafted.push_str(&words);
            }
        }
        self.show_heard();
        // Words that did not stop the wheel leave it running: someone talking nearby, or
        // the user dictating, is no reason to lose the place.
        if let Some(glide) = &mut self.glide {
            glide.held_by_voice = false;
            glide.apply();
        }
    }

    /// Stops the wheel where it is because someone is talking. Returns whether a run is
    /// under way.
    pub(super) fn hold_wheel(&mut self) -> bool {
        let Some(glide) = &mut self.glide else {
            return false;
        };
        glide.held_by_voice = true;
        glide.apply();
        self.status = "听到说话，滚动已暂停".into();
        true
    }

    /// Whether a voice holds a run of the wheel right now.
    pub(super) fn wheel_held(&self) -> bool {
        self.glide.as_ref().is_some_and(|glide| glide.held_by_voice)
    }

    /// Lets a wheel that a voice held turn again.
    pub(super) fn release_wheel(&mut self) {
        if let Some(glide) = self.glide.as_mut().filter(|glide| glide.held_by_voice) {
            glide.held_by_voice = false;
            glide.apply();
            self.status = format!("继续{}", title(glide.down));
        }
    }

    /// A spoken stop with nothing moving: ends the request and keeps listening.
    pub(super) fn halt(&mut self) {
        let active = self.active().is_some();
        if let Some(request) = self.active() {
            self.finish_delegation(request, None);
        }
        self.session.stop();
        abort(&mut self.running);
        self.gate.reject();
        self.dismiss();
        self.stopped(active, "已停止，仍在聆听");
    }

    /// Starts a run in place of any other. Returns whether the wheel turns.
    pub(super) fn glide(&mut self, down: bool, span: Span) -> bool {
        if !self.platform.permissions.accessibility(true) {
            self.status = "滚动需要辅助功能权限，请为 OpenSkydive 开启后再说一次".into();
            return false;
        }
        self.end_glide();
        let (pace, reach) = match span {
            Span::Short => (SHORT.0, Some(SHORT.1)),
            Span::Page => (PAGE.0, Some(PAGE.1)),
            Span::Ongoing => (self.ear.pace.unwrap_or(USUAL_PACE), None),
        };
        let speed = Arc::new(AtomicI32::new(0));
        let tag = self.tag();
        let turning = turn(self.platform.pointer.clone(), speed.clone(), reach);
        let task = self.spawn(async move {
            Msg::Glided {
                tag,
                rest: turning.await,
            }
        });
        let glide = Glide {
            speed,
            down,
            pace,
            ongoing: reach.is_none(),
            held_by_voice: false,
            held_by_word: false,
            task,
            tag,
        };
        glide.apply();
        self.glide = Some(glide);
        self.ear.about_wheel = true;
        self.status = if reach.is_none() {
            format!("{}中，说「停」停下，「快一点」「慢一点」调速", title(down))
        } else {
            title(down).into()
        };
        true
    }

    pub(super) fn pace(&mut self, step: isize) {
        let Some(glide) = &mut self.glide else { return };
        glide.pace = glide.pace.saturating_add_signed(step).min(PACES.len() - 1);
        glide.release();
        if glide.ongoing {
            self.ear.pace = Some(glide.pace);
        }
        self.status = format!("{}，速度 {}/{}", title(glide.down), glide.pace + 1, PACES.len());
    }

    /// Ends the run. Returns whether one was under way.
    pub(super) fn end_glide(&mut self) -> bool {
        let Some(glide) = self.glide.take() else {
            return false;
        };
        glide.task.abort();
        self.ear.rested = Some(Instant::now());
        true
    }

    /// A run ended by itself.
    pub(super) fn glided(&mut self, tag: u64, rest: Result<Rest, Failure>) {
        let Some(glide) = self.glide.take_if(|glide| glide.tag == tag) else {
            return;
        };
        self.ear.rested = Some(Instant::now());
        self.status = match rest {
            Ok(Rest::Reached) => format!("已{}", title(glide.down)),
            Ok(Rest::Tired) => "已连续滚动 1 分钟，自动停下".into(),
            Err(failure) => failure.0,
        };
    }
}
