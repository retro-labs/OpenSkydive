// SPDX-License-Identifier: GPL-3.0-only

use openskydive_core::speech::{Span, Spoken, Utterance, ends_sentence, interpret};

fn heard(text: &str) -> Spoken {
    let Utterance { withdraws, spoken, .. } = interpret(text);
    assert!(!withdraws, "{text}");
    spoken
}

fn withdrawn(text: &str) -> Spoken {
    let Utterance { withdraws, spoken, .. } = interpret(text);
    assert!(withdraws, "{text}");
    spoken
}

fn down(span: Span) -> Spoken {
    Spoken::Scroll { down: true, span }
}

fn up(span: Span) -> Spoken {
    Spoken::Scroll { down: false, span }
}

#[test]
fn scroll_requests_carry_direction_and_how_far() {
    assert_eq!(heard("向下滚动"), down(Span::Ongoing));
    assert_eq!(heard("请往上滚一点。"), up(Span::Short));
    assert_eq!(heard("稍微往下翻"), down(Span::Short));
    assert_eq!(heard("再往下面翻一页"), down(Span::Page));
    assert_eq!(heard("滚到上面去"), up(Span::Ongoing));
    assert_eq!(heard("Scroll down a little"), down(Span::Short));
    assert_eq!(heard("向下滚动多一点"), down(Span::Ongoing));
    // What recognizers made of 向下滚动 for some voices.
    assert_eq!(heard("乡下滚动。"), down(Span::Ongoing));
    assert_eq!(heard("下下滚动"), down(Span::Ongoing));
}

#[test]
fn a_scroll_verb_without_a_direction_is_only_text() {
    assert_eq!(heard("香山滚动"), Spoken::Text("香山滚动".into()));
    assert_eq!(heard("向下"), Spoken::Text("向下".into()));
}

#[test]
fn negated_and_questioned_commands_are_never_actions() {
    assert_eq!(withdrawn("不要向下滚动"), Spoken::Nothing);
    assert_eq!(withdrawn("别往上翻"), Spoken::Nothing);
    assert_eq!(withdrawn("Don't scroll down"), Spoken::Nothing);
    assert_eq!(heard("不要停止"), Spoken::Continue);
    assert_eq!(heard("别停"), Spoken::Continue);
    assert_eq!(heard("停止按钮在哪 ？"), Spoken::Text("停止按钮在哪 ？".into()));
    assert_eq!(heard("向下滚动条在哪"), Spoken::Text("向下滚动条在哪".into()));
    assert_eq!(heard("要不要向下滚动呢"), Spoken::Text("要不要向下滚动呢".into()));
}

#[test]
fn stop_and_send_stand_alone_or_follow_a_command() {
    for text in ["停", "停止。", "暂停", "停一下", "听一下", "请停下来吧", "Stop!"] {
        assert_eq!(heard(text), Spoken::Stop, "{text}");
    }
    assert_eq!(heard("别动"), Spoken::Stop);
    assert_eq!(heard("继续"), Spoken::Continue);
    assert_eq!(heard("发送"), Spoken::Send);
    // Inside a sentence the same words are only words, also while it is still arriving.
    for text in [
        "把这封邮件发送给张三",
        "停止录制这个视频",
        "停止按钮",
        "把订单取消",
        "我想听一下",
    ] {
        assert_eq!(heard(text), Spoken::Text(text.into()), "{text}");
    }
}

#[test]
fn of_commands_said_in_one_breath_the_last_counts() {
    assert_eq!(heard("向下滚动停"), Spoken::Stop);
    assert_eq!(heard("往下翻一点，停一下"), Spoken::Stop);
    assert_eq!(heard("向下滚动不要停"), Spoken::Continue);
    assert_eq!(heard("向下滚动停，继续"), Spoken::Continue);
    assert_eq!(heard("向下滚动停再往上翻"), up(Span::Ongoing));
    assert_eq!(heard("向下滚动向上滚动"), up(Span::Ongoing));
    // How far belongs to the scroll it was said with.
    assert_eq!(heard("往上翻一点，向下滚动"), down(Span::Ongoing));
    assert_eq!(withdrawn("向下滚动，不要往上翻"), Spoken::Nothing);
}

#[test]
fn pace_is_its_own_command_and_not_a_short_scroll() {
    for text in ["快一点", "再快点", "向下滚动快一点", "加速"] {
        assert_eq!(heard(text), Spoken::Faster, "{text}");
    }
    for text in ["慢一点", "向下滚动，再慢一点", "减速"] {
        assert_eq!(heard(text), Spoken::Slower, "{text}");
    }
    assert_eq!(heard("快一点向下滚动"), down(Span::Ongoing));
    assert_eq!(heard("快停"), Spoken::Stop);
    assert_eq!(heard("快点停"), Spoken::Stop);
    assert_eq!(heard("快一点做完"), Spoken::Text("快一点做完".into()));
}

#[test]
fn a_command_keeps_its_place_as_the_utterance_grows() {
    let place = |text| interpret(text).at;
    // The run that 向下滚 started is the one 向下滚动 and 向下滚动。 still mean.
    assert_eq!(place("向下滚"), place("向下滚动。"));
    // Said again, it is a new request.
    assert!(place("快一点再快一点") > place("快一点"));
    assert!(place("向下滚动向下滚动") > place("向下滚动"));
    assert!(place("向下滚动不对向上滚动") > place("向下滚动"));
}

#[test]
fn a_correction_keeps_only_what_follows_it() {
    assert_eq!(withdrawn("向下滚动，不对，向上滚动"), up(Span::Ongoing));
    assert_eq!(withdrawn("向下滚动不对"), Spoken::Nothing);
    assert_eq!(
        withdrawn("向下滚动。不对，帮我打开设置。"),
        Spoken::Text("帮我打开设置。".into())
    );
}

#[test]
fn silence_and_punctuation_ask_for_nothing() {
    assert_eq!(heard(""), Spoken::Nothing);
    assert_eq!(heard(" 。"), Spoken::Nothing);
    assert!(ends_sentence("向下滚动。 ") && ends_sentence("在哪 ？"));
    assert!(!ends_sentence("向下滚动，"));
}

#[test]
fn only_actions_and_withdrawals_settle_without_more_words() {
    assert!(interpret("向下滚动").decisive());
    assert!(interpret("停").decisive());
    assert!(interpret("快一点").decisive());
    assert!(interpret("不对").decisive());
    assert!(!interpret("打开设置").decisive());
    assert!(!interpret("").decisive());
}
