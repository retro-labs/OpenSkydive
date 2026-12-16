// SPDX-License-Identifier: GPL-3.0-only

//! The live voice session: the microphone stays open, a voice pauses whatever is moving at
//! once, and the words decide afterwards whether to stop, correct, scroll, send or draft.

use std::time::Duration;

use openskydive_core::speech::{Spoken, Utterance, ends_sentence, interpret};
use openskydive_core::{DesktopAction, DesktopIntent, Failure, Progress, Step};
use openskydive_platform::{Input, Performed, Target};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, sleep_until};

use super::{Msg, TARGET_LIFETIME, Workspace, abort};

/// How long a command must stand unchanged in silence before it runs. Recognizers deliver
/// words well after they were spoken, so a shorter wait acts on half a sentence: 停止 before
/// 按钮在哪 arrives. Measured against recorded transcripts, not yet against a microphone.
const COMMAND_HOLD: Duration = Duration::from_millis(400);
/// How long other words must stand before they count as a finished utterance.
const SETTLE: Duration = Duration::from_millis(1200);
/// The gap between scroll steps, in which a voice can still hold back the next one.
const STEP_INTERVAL: Duration = Duration::from_millis(120);

/// What the live session has heard and not yet decided on.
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
}

impl Ear {
    fn pending(&self) -> &str {
        &self.whole[self.consumed..]
    }
}

fn title(action: DesktopAction) -> &'static str {
    if action == DesktopAction::ScrollUp {
        "向上滚动"
    } else {
        "向下滚动"
    }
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
        self.ear.speaking = speaking;
        if speaking {
            self.ear.spoke = true;
            self.ear.tag = 0;
            // Nothing new moves while someone talks. A step already under way finishes.
            self.stepper.pause();
            if self.stepper.held() {
                self.status = "听到说话，滚动已暂停".into();
            }
        } else {
            self.ear.quiet_since = Some(Instant::now());
            self.weigh();
        }
    }

    pub(super) fn transcribed(&mut self, text: String) {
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

    /// Decides on what was heard once it has stood long enough, or sets a timer for then.
    fn weigh(&mut self) {
        let (false, Some(since)) = (self.ear.speaking, self.ear.quiet_since) else {
            return;
        };
        let pending = self.ear.pending();
        let heard = interpret(pending);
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

    fn decide(&mut self, heard: Utterance) {
        let ear = &mut self.ear;
        ear.consumed = ear.whole.len();
        ear.spoke = false;
        ear.quiet_since = None;
        ear.tag = 0;
        if heard.withdraws {
            self.gate.reject();
            if self.stepper.cancel() {
                self.status = "已取消滚动".into();
            }
        }
        match heard.spoken {
            Spoken::Nothing | Spoken::Continue => {}
            Spoken::Stop => self.halt(),
            Spoken::Scroll { down, steps } => self.say_scroll(down, steps),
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
        self.stepper.resume();
        self.pump();
    }

    /// A spoken stop: ends what is running and keeps listening on the same target.
    fn halt(&mut self) {
        let active = self.active().is_some();
        self.session.stop();
        abort(&mut self.running);
        self.stepper.cancel();
        self.gate.reject();
        self.dismiss();
        self.stopped(active, "已停止，仍在聆听");
    }

    fn say_scroll(&mut self, down: bool, steps: u8) {
        let action = if down {
            DesktopAction::ScrollDown
        } else {
            DesktopAction::ScrollUp
        };
        let Some(target) = self.target.as_ref().filter(|target| !target.expired()) else {
            self.status = "请先取点，再说滚动方向".into();
            return;
        };
        if self.gate.allows_scroll() {
            self.stepper.start(action, steps);
            self.status = format!("{}，最多 {steps} 步", title(action));
        } else {
            // Without the standing permission a spoken scroll is one more proposal to review.
            let intent = DesktopIntent::new(target.id.clone(), action);
            if self.propose(&intent).is_err() {
                self.status = "语音滚动未开启。取点后打开「语音滚动」，或开启单步操作逐次确认".into();
            }
        }
    }

    /// Sends the next scroll step if one is due and the target is free.
    pub(super) fn pump(&mut self) {
        let Some(held) = self.target.as_mut().filter(|held| !held.expired()) else {
            self.stepper.cancel();
            return;
        };
        let Some(native) = held.native.take() else { return };
        let Some(step) = self.stepper.take() else {
            held.native = Some(native);
            return;
        };
        let target = held.id.clone();
        let input = if step.action == DesktopAction::ScrollUp {
            Input::ScrollUp
        } else {
            Input::ScrollDown
        };
        let work = spawn_blocking(move || {
            let result = native.perform(input);
            (native, result)
        });
        self.spawn(async move {
            let (native, result) = match work.await {
                Ok((native, result)) => (Some(native), result),
                Err(_) => (None, Err(Failure::from("操作未完成"))),
            };
            Msg::Stepped {
                step,
                target,
                native,
                result,
            }
        });
    }

    pub(super) fn stepped(
        &mut self,
        step: Step,
        target: &str,
        native: Option<Box<dyn Target>>,
        result: Result<Performed, Failure>,
    ) {
        if let (Some(held), Some(native)) = (self.target.as_mut().filter(|held| held.id == target), native) {
            held.native = Some(native);
            // A target in use does not expire under the user.
            held.expires = Instant::now() + TARGET_LIFETIME;
            let id = held.id.clone();
            self.spawn(async move {
                sleep(TARGET_LIFETIME).await;
                Msg::Expired(id)
            });
        }
        let name = title(step.action);
        match self.stepper.finish(step, matches!(result, Ok(Performed::Observed))) {
            // Stopped or replaced while this step was under way. Whoever did that reported it.
            Progress::Stale => {}
            Progress::More => {
                let tag = self.tag();
                self.step_tag = tag;
                self.spawn(async move {
                    sleep(STEP_INTERVAL).await;
                    Msg::StepDue(tag)
                });
            }
            Progress::Done(steps) => self.status = format!("已{name} {steps} 步"),
            Progress::Halted(steps) => {
                self.status = match result {
                    Err(failure) => failure.0,
                    Ok(_) => format!("{name} {steps} 步后位置不再变化，已停下"),
                }
            }
        }
    }
}
