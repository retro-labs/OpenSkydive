// SPDX-License-Identifier: GPL-3.0-only

//! What a finished spoken utterance asks for. Text in, decision out, nothing else.
//!
//! The rules only accept an action when the whole utterance supports it. A negated or
//! questioned command is never an action, and of several commands the last one counts.

/// Steps of one scroll request. Every step is small and checked before the next.
const STEPS_SMALL: u8 = 2;
const STEPS_DEFAULT: u8 = 4;
const STEPS_LARGE: u8 = 8;

/// How close before the verb a negation must end to apply to it, in characters.
const NEGATION_REACH: usize = 6;
/// How far from the verb the direction may be, in characters.
const DIRECTION_REACH: usize = 4;

const CORRECTIONS: [&str; 4] = ["不对", "说错了", "错了", "nothat"];
const QUESTIONS: [&str; 12] = [
    "吗",
    "呢",
    "哪",
    "什么",
    "怎么",
    "为什么",
    "是否",
    "多少",
    "谁",
    "几个",
    "where",
    "what",
];
const NEGATIONS: [&str; 10] = [
    "不要",
    "别",
    "不用",
    "不能",
    "不许",
    "不准",
    "不可以",
    "甭",
    "dont",
    "donot",
];
/// 听一下 is how recognizers often hear 停一下. Stopping by mistake costs little.
const STOPS: [&str; 15] = [
    "停",
    "停止",
    "暂停",
    "停一下",
    "停下",
    "停下来",
    "停住",
    "别动",
    "取消",
    "算了",
    "听一下",
    "stop",
    "pause",
    "cancel",
    "holdon",
];
const CONTINUES: [&str; 5] = ["继续", "接着来", "接着滚", "continue", "goon"];
const SENDS: [&str; 6] = ["发送", "发出去", "发送出去", "提交", "send", "sendit"];
const SCROLL_VERBS: [&str; 5] = ["滚", "翻", "滑", "scroll", "page"];
const UP: [&str; 2] = ["上", "up"];
const DOWN: [&str; 2] = ["下", "down"];
const LARGE: [&str; 6] = ["一页", "一屏", "很多", "多一点", "alot", "page"];
const SMALL: [&str; 6] = ["一点", "一下", "一些", "稍微", "alittle", "abit"];
const SENTENCE_ENDS: [char; 6] = ['。', '？', '！', '.', '?', '!'];

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spoken {
    /// No words, or words that ask for nothing.
    Nothing,
    /// Stop what is running.
    Stop,
    /// Carry on with what was paused.
    Continue,
    Scroll {
        down: bool,
        steps: u8,
    },
    /// Submit the draft.
    Send,
    /// Words for the draft, as spoken.
    Text(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Utterance {
    /// The speaker took back what they asked for before: a correction, or a negated action.
    pub withdraws: bool,
    pub spoken: Spoken,
}

impl Utterance {
    /// Whether this settles what to do without waiting for more words.
    pub fn decisive(&self) -> bool {
        self.withdraws || !matches!(self.spoken, Spoken::Nothing | Spoken::Text(_))
    }
}

/// Whether the recognizer closed the sentence.
pub fn ends_sentence(text: &str) -> bool {
    text.trim_end().ends_with(SENTENCE_ENDS)
}

fn spoken_char(c: char) -> bool {
    c.is_alphanumeric()
}

/// Lowercase letters and digits only, so spacing and punctuation never decide a match.
fn squeeze(text: &str) -> String {
    text.chars()
        .filter(|c| spoken_char(*c))
        .flat_map(char::to_lowercase)
        .collect()
}

fn find_last(text: &str, words: &[&str]) -> Option<(usize, usize)> {
    words
        .iter()
        .filter_map(|word| text.rfind(word).map(|at| (at, at + word.len())))
        .max()
}

fn has(text: &str, words: &[&str]) -> bool {
    words.iter().any(|word| text.contains(word))
}

fn chars_between(text: &str, from: usize, to: usize) -> usize {
    text[from..to].chars().count()
}

/// The scroll this text asks for, and whether it is negated.
fn scroll(text: &str) -> Option<(Spoken, bool)> {
    let (verb, verb_end) = find_last(text, &SCROLL_VERBS)?;
    let before = find_last(&text[..verb], &[UP, DOWN].concat())
        .filter(|(_, end)| chars_between(text, *end, verb) < DIRECTION_REACH)
        .map(|(at, end)| &text[at..end]);
    let after = || {
        let rest = &text[verb_end..];
        let (up, down) = (
            UP.iter().filter_map(|w| rest.find(w)).min(),
            DOWN.iter().filter_map(|w| rest.find(w)).min(),
        );
        let at = up
            .into_iter()
            .chain(down)
            .min()
            .filter(|at| chars_between(rest, 0, *at) < DIRECTION_REACH)?;
        Some(if up == Some(at) { UP[0] } else { DOWN[0] })
    };
    let direction = before.or_else(after)?;
    let negated = NEGATIONS.iter().any(|word| {
        text[..verb]
            .rmatch_indices(word)
            .any(|(at, _)| chars_between(text, at + word.len(), verb) < NEGATION_REACH)
    });
    let steps = if has(text, &LARGE) {
        STEPS_LARGE
    } else if has(text, &SMALL) {
        STEPS_SMALL
    } else {
        STEPS_DEFAULT
    };
    Some((
        Spoken::Scroll {
            down: DOWN.contains(&direction),
            steps,
        },
        negated,
    ))
}

/// Reads one utterance. Give it everything said since the last decision.
pub fn interpret(text: &str) -> Utterance {
    let whole = squeeze(text);
    let corrected = find_last(&whole, &CORRECTIONS);
    let asked = &whole[corrected.map_or(0, |(_, end)| end)..];
    let withdraws = corrected.is_some();
    let done = |spoken| Utterance { withdraws, spoken };
    if asked.is_empty() {
        return done(Spoken::Nothing);
    }
    // The words for the draft keep their punctuation. A correction drops what came before it.
    let words = || {
        let kept = match corrected {
            Some(_) => {
                let spoken_after = asked.chars().count();
                let start = text
                    .char_indices()
                    .filter(|(_, c)| spoken_char(*c))
                    .rev()
                    .nth(spoken_after - 1);
                &text[start.map_or(0, |(at, _)| at)..]
            }
            None => text,
        };
        Spoken::Text(kept.trim().to_owned())
    };
    if text.contains(['？', '?']) || has(asked, &QUESTIONS) {
        return done(words());
    }
    let plain = asked
        .trim_start_matches(['请', '快'])
        .trim_end_matches(['吧', '了', '啊', '呀']);
    if STOPS.contains(&plain) {
        return done(Spoken::Stop);
    }
    if CONTINUES.contains(&plain)
        || NEGATIONS
            .iter()
            .any(|no| plain.strip_prefix(no).is_some_and(|rest| STOPS.contains(&rest)))
    {
        return done(Spoken::Continue);
    }
    if SENDS.contains(&plain) {
        return done(Spoken::Send);
    }
    match scroll(asked) {
        Some((_, true)) => Utterance {
            withdraws: true,
            spoken: Spoken::Nothing,
        },
        Some((spoken, false)) => done(spoken),
        None => done(words()),
    }
}
