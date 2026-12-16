// SPDX-License-Identifier: GPL-3.0-only

//! What spoken words ask for. Text in, decision out, nothing else.
//!
//! The same rules read a finished utterance and one that is still arriving, so that a
//! listener can act on the words so far and change course as more come in. Of several
//! commands the last one counts. A negated or questioned command is never an action.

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
const FASTER: [&str; 7] = ["快一点", "快点", "快些", "加速", "加快", "faster", "speedup"];
const SLOWER: [&str; 7] = ["慢一点", "慢点", "慢些", "减速", "放慢", "slower", "slowdown"];
const SCROLL_VERBS: [&str; 5] = ["滚", "翻", "滑", "scroll", "page"];
const UP: [&str; 2] = ["上", "up"];
const DOWN: [&str; 2] = ["下", "down"];
const DIRECTIONS: [&str; 4] = ["上", "up", "下", "down"];
const PAGE: [&str; 3] = ["一页", "一屏", "page"];
const SMALL: [&str; 6] = ["一点", "一下", "一些", "稍微", "alittle", "abit"];
/// Before 一点 these make it about pace or plenty, not about a short way.
const NOT_SMALL: [char; 3] = ['快', '慢', '多'];
const PARTICLES: [char; 4] = ['吧', '了', '啊', '呀'];
const SENTENCE_ENDS: [char; 6] = ['。', '？', '！', '.', '?', '!'];

/// How far a spoken scroll goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Span {
    /// A few lines.
    Short,
    /// About a screen.
    Page,
    /// Until told to stop.
    Ongoing,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Spoken {
    /// No words, or words that ask for nothing.
    Nothing,
    /// Stop what is moving or running.
    Stop,
    /// Carry on with what was held.
    Continue,
    Scroll {
        down: bool,
        span: Span,
    },
    Faster,
    Slower,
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
    /// How many spoken characters the deciding command reaches to. As an utterance grows,
    /// the same command keeps its place and a command said again gets a later one.
    pub at: usize,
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

/// A command found in squeezed text.
struct Order {
    spoken: Spoken,
    negated: bool,
    /// Characters from the start of the text to where the command ends.
    at: usize,
}

/// Whether a command may follow `head`: nothing came before it, or another command did.
/// 取消 after 把订单 is part of a sentence, after 向下滚动 it is a command.
fn opens(head: &str) -> bool {
    let head = head.trim_end_matches('再');
    head.is_empty() || order(head).is_some_and(|before| !before.negated)
}

/// Whether `tail` ends in one of `words` as a command of its own.
fn closes(tail: &str, words: &[&str]) -> bool {
    words.iter().filter_map(|word| tail.strip_suffix(word)).any(opens)
}

/// The command this text ends in.
fn order(asked: &str) -> Option<Order> {
    let tail = asked.trim_end_matches(PARTICLES);
    let plain = tail.trim_start_matches(['请', '快']);
    let ends = |spoken| {
        Some(Order {
            spoken,
            negated: false,
            at: asked.chars().count(),
        })
    };
    if STOPS.contains(&plain) {
        return ends(Spoken::Stop);
    }
    let kept_going = NEGATIONS.iter().any(|no| {
        STOPS.iter().any(|stop| {
            tail.strip_suffix(stop)
                .and_then(|head| head.strip_suffix(no))
                .is_some_and(opens)
        })
    });
    if kept_going || closes(tail, &CONTINUES) {
        return ends(Spoken::Continue);
    }
    if closes(tail, &STOPS) {
        return ends(Spoken::Stop);
    }
    if SENDS.contains(&plain) {
        return ends(Spoken::Send);
    }
    if closes(tail, &FASTER) {
        return ends(Spoken::Faster);
    }
    if closes(tail, &SLOWER) {
        return ends(Spoken::Slower);
    }
    scroll(asked)
}

/// The last scroll this text asks for.
fn scroll(text: &str) -> Option<Order> {
    let (verb, verb_end) = find_last(text, &SCROLL_VERBS)?;
    let before =
        find_last(&text[..verb], &DIRECTIONS).filter(|(_, end)| chars_between(text, *end, verb) < DIRECTION_REACH);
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
    let direction = before.map(|(at, end)| &text[at..end]).or_else(after)?;
    let negated = NEGATIONS.iter().any(|word| {
        text[..verb]
            .rmatch_indices(word)
            .any(|(at, _)| chars_between(text, at + word.len(), verb) < NEGATION_REACH)
    });
    // How far is said with this scroll: after its direction, or as 稍微 right before it.
    // Anything earlier belongs to a command that came before.
    let clause = before.map_or(verb, |(at, _)| at);
    let (lead, amount) = text.split_at(clause);
    let small = lead.trim_end_matches(['往', '向', '朝', '再']).ends_with("稍微")
        || SMALL.iter().any(|word| {
            amount
                .match_indices(word)
                .any(|(at, _)| !amount[..at].ends_with(NOT_SMALL))
        });
    let span = if has(amount, &PAGE) {
        Span::Page
    } else if small {
        Span::Short
    } else {
        Span::Ongoing
    };
    Some(Order {
        spoken: Spoken::Scroll {
            down: DOWN.contains(&direction),
            span,
        },
        negated,
        at: text[..verb_end].chars().count(),
    })
}

/// Reads what was said since the last decision, finished or not.
pub fn interpret(text: &str) -> Utterance {
    let whole = squeeze(text);
    let corrected = find_last(&whole, &CORRECTIONS);
    let (taken_back, asked) = whole.split_at(corrected.map_or(0, |(_, end)| end));
    let withdraws = corrected.is_some();
    let done = |spoken, at| Utterance { withdraws, spoken, at };
    if asked.is_empty() {
        return done(Spoken::Nothing, 0);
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
        return done(words(), 0);
    }
    match order(asked) {
        Some(found) => {
            let at = taken_back.chars().count() + found.at;
            if found.negated {
                Utterance {
                    withdraws: true,
                    spoken: Spoken::Nothing,
                    at,
                }
            } else {
                done(found.spoken, at)
            }
        }
        None => done(words(), 0),
    }
}
