// SPDX-License-Identifier: GPL-3.0-only

use openskydive_core::speech::{Spoken, Utterance, ends_sentence, interpret};

fn heard(text: &str) -> Spoken {
    let Utterance { withdraws, spoken } = interpret(text);
    assert!(!withdraws, "{text}");
    spoken
}

fn withdrawn(text: &str) -> Spoken {
    let Utterance { withdraws, spoken } = interpret(text);
    assert!(withdraws, "{text}");
    spoken
}

fn down(steps: u8) -> Spoken {
    Spoken::Scroll { down: true, steps }
}

fn up(steps: u8) -> Spoken {
    Spoken::Scroll { down: false, steps }
}

#[test]
fn scroll_requests_carry_direction_and_a_bounded_size() {
    assert_eq!(heard("向下滚动"), down(4));
    assert_eq!(heard("请往上滚一点。"), up(2));
    assert_eq!(heard("再往下面翻一页"), down(8));
    assert_eq!(heard("滚到上面去"), up(4));
    assert_eq!(heard("Scroll down a little"), down(2));
    // What recognizers made of 向下滚动 for some voices.
    assert_eq!(heard("乡下滚动。"), down(4));
    assert_eq!(heard("下下滚动"), down(4));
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
fn stop_and_send_need_the_whole_utterance() {
    for text in ["停", "停止。", "暂停", "停一下", "听一下", "请停下来吧", "Stop!"] {
        assert_eq!(heard(text), Spoken::Stop, "{text}");
    }
    assert_eq!(heard("别动"), Spoken::Stop);
    assert_eq!(heard("继续"), Spoken::Continue);
    assert_eq!(heard("发送"), Spoken::Send);
    assert_eq!(
        heard("把这封邮件发送给张三"),
        Spoken::Text("把这封邮件发送给张三".into())
    );
    assert_eq!(heard("停止录制这个视频"), Spoken::Text("停止录制这个视频".into()));
}

#[test]
fn a_correction_keeps_only_what_follows_it() {
    assert_eq!(withdrawn("向下滚动，不对，向上滚动"), up(4));
    assert_eq!(withdrawn("向下滚动不对"), Spoken::Nothing);
    assert_eq!(
        withdrawn("向下滚动。不对，帮我打开设置。"),
        Spoken::Text("帮我打开设置。".into())
    );
    // Without a correction word the last request still wins.
    assert_eq!(heard("向下滚动向上滚动"), up(4));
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
    assert!(interpret("不对").decisive());
    assert!(!interpret("打开设置").decisive());
    assert!(!interpret("").decisive());
}
