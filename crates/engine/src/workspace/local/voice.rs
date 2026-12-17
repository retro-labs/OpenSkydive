// SPDX-License-Identifier: GPL-3.0-only

//! One replaceable hypothesis at a time. A partial can point, never approve.
//! A later voice or correction invalidates the review *before* we interpret it.

use std::time::Duration;

use openskydive_core::DesktopAction;
use openskydive_platform::Heard;
use tokio::time::{Instant, sleep};

use super::super::{Mode, Msg, Workspace};
use super::Event;
use crate::controls::spoken::{Context, Drive, Phrase};

const HOLD: Duration = Duration::from_millis(400);

#[derive(Default)]
pub(super) struct Speech {
    whole: String,
    /// Byte offset at the last stable voice boundary. Silence alone cannot split a
    /// late hypothesis (e.g. 不要 … 向下滚动) into two independent commands.
    start: usize,
    speaking: bool,
    manual: bool,
    voiced: bool,
    context: Option<Context>,
    review: bool,
    drive: Option<Drive>,
    pub(super) timer: u64,
}

impl Speech {
    /// Manual selection/rejection wins over late recognition of that utterance.
    pub(super) fn supersede(&mut self) {
        self.context = None;
        self.manual = true;
    }

    /// Advance to the current end after a grant or a settled scroll command. A quiet
    /// appended stop must stand alone even without another voice-onset event.
    pub(super) fn begin_scroll(&mut self) {
        self.start = self.whole.len();
        self.context = None;
        self.manual = false;
        self.voiced = false;
    }
}

impl Workspace {
    pub(super) fn listen_local(&mut self, enabled: bool) {
        if !enabled {
            if self.mode() == Some(Mode::Controls) {
                if self.local.as_ref().unwrap().run.is_some() {
                    self.reset_local("已结束语音和滚动，请重新读取窗口");
                } else {
                    self.stop_voice();
                    self.status = "语音操控已结束，仍可用文字操作".into();
                }
            }
            return;
        }
        if self.mode().is_some() {
            return;
        }
        let panel = self.local.as_mut().unwrap();
        if panel.controls.is_empty() || Instant::now() >= panel.expires {
            self.status = "请先读取其他窗口的控件，再开启语音操控".into();
            return;
        }
        panel.speech = Speech::default();
        panel.prepared = None;
        self.gate.stop();
        self.status = "正在打开本机麦克风…".into();
        self.toggle_voice(Mode::Controls);
    }

    pub(in crate::workspace) fn clear_local_speech(&mut self) {
        let Some(panel) = self.local.as_mut() else { return };
        panel.run = None;
        panel.view.scrolling = false;
        panel.view.partial = false;
        panel.view.transcript.clear();
        panel.speech = Speech::default();
        panel.prepared = None;
        self.gate.stop();
    }

    pub(in crate::workspace) fn heard_local(&mut self, heard: Heard) {
        let panel = self.local.as_mut().unwrap();
        if Instant::now() >= panel.expires {
            self.reset_local("窗口信息已过期，请重新读取");
            return;
        }
        if let Heard::Ended(failure) = heard {
            let notice = failure.map_or_else(|| "本机语音识别已结束".into(), |failure| failure.0);
            if panel.run.is_some() {
                self.reset_local(&notice);
            } else {
                self.stop_voice();
                self.status = notice;
            }
            return;
        }
        let speech = &mut panel.speech;
        if speech.manual
            && panel.run.is_none()
            && let Heard::Text(text) = heard
        {
            speech.whole = text;
            return;
        }
        if let Heard::Text(text) = &heard {
            // A recognizer often appends punctuation after the review was shown.
            // Keep that review for a period, but never for a newly heard question.
            let separator = |c: char| c.is_whitespace() || "，,。.!！".contains(c);
            if text.trim_end_matches(separator) == speech.whole.trim_end_matches(separator) {
                return;
            }
        }
        speech.timer = 0;
        if let Heard::Voice(false) = heard {
            speech.speaking = false;
            self.after_silence();
            return;
        }
        panel.prepared = None;
        self.gate.stop();
        speech.review = false;
        speech.drive = None;
        if let Some(run) = &mut panel.run {
            run.hold();
            self.status = "滚动已暂停，说「继续」或「停」".into();
        }
        if let Heard::Voice(true) = heard {
            if !panel.view.partial {
                speech.start = speech
                    .whole
                    .trim_end_matches(['。', '.', '，', ',', '！', '!', ' '])
                    .len();
                speech.context = None;
                panel.view.transcript.clear();
            }
            panel.view.partial = true;
            speech.manual = false;
            speech.speaking = true;
            speech.voiced = true;
            // Freeze the referent at onset, not wherever the pointer ends up at ASR time.
            panel.stop_following();
            if panel.run.is_none() {
                self.status = "正在听，尚未执行任何操作".into();
            }
            return;
        }
        let Heard::Text(text) = heard else { return };
        // Speech returns cumulative replacement strings, not deltas. A reset
        // after new speech starts a fresh utterance; an old rewrite is not one.
        panel.view.partial = true;
        if !text.starts_with(&speech.whole[..speech.start]) {
            // During an authorized run even a quiet, standalone stop is valid.
            // Only a fresh voice may resume it (see the Drive guard below).
            speech.start = if speech.voiced || panel.run.is_some() {
                0
            } else {
                text.len()
            };
        }
        speech.whole = text;
        let words = speech.whole[speech.start..].trim();
        let base = speech.context.get_or_insert_with(|| Context::capture(&panel.view));
        let phrase = base.parse(words);
        panel.view.transcript.clear();
        panel
            .view
            .transcript
            .push_str(words.trim_start_matches(['，', ',', '。', '.', '！', '!', ' ']));
        if panel.run.is_some() {
            match phrase {
                Phrase::Stop => {
                    self.reset_local("已停止滚动，请重新读取窗口");
                    return;
                }
                Phrase::Drive(drive) if speech.voiced => speech.drive = Some(drive),
                _ => {}
            }
        } else {
            panel.stop_following();
            self.preview_words(phrase);
        }
        self.after_silence();
    }

    fn preview_words(&mut self, phrase: Phrase) {
        let panel = self.local.as_mut().unwrap();
        let base = panel.speech.context.as_ref().unwrap();
        let (query, preferred) = match phrase {
            Phrase::Search(query) => {
                let parsed = super::Query::parse(&query);
                let preferred = if parsed.action == DesktopAction::Replace && parsed.selector.is_empty() {
                    base.selected()
                } else {
                    None
                };
                (query, preferred)
            }
            Phrase::Choose(id) => (base.query().to_owned(), Some(id)),
            Phrase::Drive(Drive::Direction { down }) => {
                let query = if down { "向下滚动" } else { "向上滚动" };
                (query.into(), base.selected())
            }
            other => {
                let notice = match other {
                    Phrase::Stop | Phrase::Withdraw => "已撤销预演，仍在聆听",
                    Phrase::Missing => "没有对应的控件，请说名称或选择列表中的一项",
                    Phrase::Drive(_) => "先说滚动方向，再手动允许连续滚动",
                    _ => "未识别为操作。可以说「滚动窗口」或「把输入框改成上海」",
                };
                // A withdrawn or questioned prefix must leave no actionable suggestion.
                if !panel.view.query.is_empty() {
                    panel.view.query.clear();
                    panel.view.rows = super::Query::parse("").matches(&panel.controls);
                }
                panel.view.action = DesktopAction::Highlight;
                panel.view.selected = None;
                self.dismiss();
                self.status = notice.into();
                return;
            }
        };
        let bare_click = query == "点击" && preferred.is_none();
        self.search_local(query, preferred);
        let panel = self.local.as_mut().unwrap();
        if panel.view.selected.is_some() {
            panel.speech.review = !bare_click && panel.view.action != DesktopAction::Highlight;
            self.status = "正在预演，等你说完后再确认".into();
        } else if !panel.view.rows.is_empty() {
            self.status = "请说「第几个」选择，或用上下键选择".into();
        }
    }

    fn after_silence(&mut self) {
        if self.local.as_ref().unwrap().speech.speaking {
            return;
        }
        let tag = self.tag();
        self.local.as_mut().unwrap().speech.timer = tag;
        // Allow for delayed ASR after the VAD closes. Without new words this
        // timeout only clears the partial indicator; it cannot resume motion.
        let wait = if self.local.as_ref().unwrap().speech.context.is_none() {
            Duration::from_secs(2)
        } else {
            HOLD
        };
        self.spawn(async move {
            sleep(wait).await;
            Msg::Local(Event::Quiet(tag))
        });
    }

    pub(super) fn settle_local(&mut self) {
        let panel = self.local.as_mut().unwrap();
        if Instant::now() >= panel.expires {
            self.reset_local("窗口信息已过期，请重新读取");
            return;
        }
        let speech = &mut panel.speech;
        speech.timer = 0;
        speech.voiced = false;
        panel.view.partial = false;
        if panel.run.is_some() {
            speech.begin_scroll();
            if let Some(drive) = speech.drive.take() {
                self.drive_local(drive);
            }
        } else if speech.review
            && let Some(number) = panel.view.selected
        {
            speech.review = false;
            self.review_local(number);
        } else if panel.view.selected.is_some() {
            self.status = "已高亮，可以继续说指令".into();
        } else if panel.view.transcript.is_empty() {
            self.status = "仍在聆听，请说操作指令".into();
        }
    }
}
