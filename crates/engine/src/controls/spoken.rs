// SPDX-License-Identifier: GPL-3.0-only

//! Turn one *replacement* hypothesis into a command over the list that was visible
//! before speech started. Never interpret arbitrary words as a search or as consent.

use std::sync::Arc;

use openskydive_core::DesktopAction;

use super::{ControlRow, ControlsView, Query};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Drive {
    Direction { down: bool },
    Faster,
    Slower,
    Resume,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Phrase {
    Search(String),
    Choose(usize),
    Drive(Drive),
    Stop,
    Withdraw,
    Missing,
    Conversation,
}

/// Ordinals refer to this list, while a spoken number ("三号") refers to the tree.
pub(crate) struct Context {
    rows: Arc<[ControlRow]>,
    selected: Option<usize>,
    query: String,
}

impl Context {
    pub(crate) fn capture(view: &ControlsView) -> Self {
        Self {
            rows: view.rows.clone(),
            selected: view.selected,
            query: view.query.clone(),
        }
    }

    pub(crate) fn query(&self) -> &str {
        &self.query
    }

    pub(crate) fn selected(&self) -> Option<usize> {
        self.selected
    }

    fn current(&self) -> Option<&ControlRow> {
        self.rows.iter().find(|r| Some(r.number) == self.selected)
    }

    fn reference(&self, text: &str) -> Option<usize> {
        if matches!(text, "这个" | "它" | "这里" | "当前控件" | "这个按钮" | "这个输入框") {
            return self.selected;
        }
        if let Some(id) = text
            .strip_suffix('号')
            .or_else(|| text.strip_prefix('#'))
            .or_else(|| text.strip_prefix("编号"))
        {
            return number(id);
        }
        let index = match text {
            "最后一个" => self.rows.len().checked_sub(1)?,
            "下一个" | "上一个" => {
                let index = self.rows.iter().position(|row| Some(row.number) == self.selected)?;
                if text == "下一个" {
                    index + 1
                } else {
                    index.checked_sub(1)?
                }
            }
            _ => number(text.strip_prefix('第')?.strip_suffix(['个', '项', '条'])?)?.checked_sub(1)?,
        };
        self.rows.get(index).map(|r| r.number)
    }

    fn insert(&self, at: Option<usize>, text: &str) -> Phrase {
        let text = text.trim_start_matches([' ', '，', ',', '：', ':']);
        match at {
            Some(id) => Phrase::Search(format!("输入 #{id} {text}")),
            None if text.starts_with('#') => Phrase::Missing,
            None => Phrase::Search(format!("输入 {text}")),
        }
    }

    pub(crate) fn parse(&self, text: &str) -> Phrase {
        use Phrase::{Choose, Conversation, Missing, Search, Stop, Withdraw};
        let trimmed = |s: char| s.is_whitespace() || "，,。.!！：:、…".contains(s);
        let text = text.trim_matches(trimmed);
        let (before, last) = ["不对", "说错了", "错了"]
            .into_iter()
            .filter_map(|word| text.rsplit_once(word))
            .max_by_key(|(before, _)| before.len())
            .unwrap_or(("", text));
        // A quoted correction in a conversation is not permission to resume a
        // paused control. Only take back a command, or start with the correction.
        let prior = before.trim_matches(trimmed);
        if !prior.is_empty()
            && ![
                "请", "帮我", "麻烦", "点", "打开", "输入", "在", "改成", "向", "往", "查找", "高亮", "第", "上滚",
                "下滚", "快点", "慢点", "滚", "滑", "把", "将", "窗口", "页面", "删除", "清空",
            ]
            .iter()
            .any(|verb| prior.starts_with(verb))
        {
            return Conversation;
        }
        let last = last.trim_matches(trimmed);
        let line = ["请帮我", "麻烦帮我", "帮我", "请你", "请", "麻烦"]
            .into_iter()
            .find_map(|prefix| last.strip_prefix(prefix))
            .unwrap_or(last)
            .trim_start_matches(trimmed);
        if line.is_empty()
            || [
                "不要",
                "别",
                "不用",
                "不能",
                "不许",
                "不准",
                "不可以",
                "先不",
                "取消刚才",
                "撤销",
            ]
            .iter()
            .any(|no| line.starts_with(no))
        {
            return Withdraw;
        }
        if [
            "?",
            "？",
            "吗",
            "呢",
            "什么",
            "哪",
            "怎么",
            "是否",
            "能不能",
            "为什么",
            "可不可以",
            "好不好",
            "行不行",
        ]
        .iter()
        .any(|word| line.contains(word))
        {
            return Conversation;
        }
        let command = line.trim_end_matches(['吧', '呀', '啊']).trim_end();
        match command {
            "停" | "停止" | "停止滚动" | "停下来" | "停下" | "停一下" | "听一下" | "停住" | "取消" | "算了"
            | "stop" => return Stop,
            "暂停" | "暂停滚动" | "取消操作" | "取消预览" => return Withdraw,
            "继续" | "继续滚动" => return Phrase::Drive(Drive::Resume),
            "快一点" | "快点" | "加速" => return Phrase::Drive(Drive::Faster),
            "慢一点" | "慢点" | "减速" => return Phrase::Drive(Drive::Slower),
            _ => {}
        }
        if let Some(down) = super::scroll_direction(command) {
            return Phrase::Drive(Drive::Direction { down });
        }
        if let Some(value) = line
            .strip_prefix("输入")
            .filter(|tail| !tail.starts_with(['框', '法', '栏']) && !tail.starts_with("窗口"))
        {
            let field = self.current().filter(|r| r.actions.contains(&DesktopAction::Type));
            return self.insert(field.map(|r| r.number), value);
        }
        if let Some(rest) = line.strip_prefix('在')
            && let Some((target, value)) = rest.split_once("输入框输入").or_else(|| rest.split_once("输入"))
        {
            let target = target.trim();
            if let Some(id) = self.reference(target) {
                return self.insert(Some(id), value);
            }
            return if target.is_empty() || looks_relative(target) {
                Missing
            } else {
                Search(format!("在{target} 输入 {}", value.trim_start_matches(trimmed)))
            };
        }
        // Correct an uncommitted draft in place. Never turn an insertion into a
        // whole-field replacement just because the speaker revised its text.
        for verb in ["把它改成", "改成", "改为", "换成", "换为", "修改为", "追加", "加上"] {
            if let Some(value) = line.strip_prefix(verb) {
                let previous = Query::parse(&self.query);
                let append = matches!(verb, "追加" | "加上");
                let value = value.trim_start_matches(trimmed);
                if value.is_empty() {
                    return Withdraw;
                }
                if let Some(inline) = prior.strip_prefix("输入") {
                    let id = self
                        .current()
                        .filter(|r| r.actions.contains(&DesktopAction::Type))
                        .map(|r| r.number);
                    return if append {
                        self.insert(id, &format!("{inline}{value}"))
                    } else {
                        self.insert(id, value)
                    };
                }
                if let Some((name, old)) = prior.strip_prefix('在').and_then(|s| s.split_once("输入")) {
                    let old = if append { old } else { "" };
                    return Search(format!("在{name} 输入 {old}{value}"));
                }
                if let Some(old) = previous.text.filter(|old| !old.is_empty()) {
                    if previous.action == DesktopAction::Type
                        && let Some(id) = self.selected
                    {
                        return if append {
                            self.insert(Some(id), &format!("{old}{value}"))
                        } else {
                            self.insert(Some(id), value)
                        };
                    }
                    let Some(head) = self.query.strip_suffix(old) else {
                        return Missing;
                    };
                    return Search(format!("{}{value}", if append { &self.query } else { head }));
                }
                if append {
                    return Missing;
                }
                break;
            }
        }
        if super::edit::parse(line).is_some() {
            return Search(line.to_owned());
        }
        for (verb, action) in [
            ("点击", "点击"),
            ("点一下", "点击"),
            ("点", "点击"),
            ("打开", "点击"),
            ("查找", "查找"),
            ("高亮", "查找"),
            ("选中", "查找"),
            ("找一下", "查找"),
        ] {
            if let Some(name) = command.strip_prefix(verb) {
                let name = name.trim_matches(trimmed);
                if let Some(id) = self.reference(name) {
                    return Search(format!("{action} #{id}"));
                }
                if looks_relative(name) {
                    return Missing;
                }
                return Search(format!("{action}{name}"));
            }
        }
        let choice = command
            .strip_prefix("选择")
            .or_else(|| command.strip_prefix('选'))
            .unwrap_or(command)
            .trim();
        if let Some(id) = self.reference(choice) {
            return if self.rows.iter().any(|row| row.number == id) {
                Choose(id)
            } else {
                Missing
            };
        }
        if looks_relative(choice) { Missing } else { Conversation }
    }
}

fn looks_relative(name: &str) -> bool {
    matches!(name, "它" | "这里" | "上一个" | "下一个" | "最后一个")
        || name.starts_with(['第', '#'])
        || name.starts_with("这个")
        || name.starts_with("编号")
}

fn number(text: &str) -> Option<usize> {
    if let Ok(n) = text.parse::<usize>() {
        return Some(n);
    }
    let mut result = 0;
    let mut digit = None;
    let mut unit = 1000;
    for c in text.chars() {
        if matches!(c, '百' | '十') {
            let next = if c == '百' { 100 } else { 10 };
            if next >= unit {
                return None;
            }
            result += digit.take().or_else(|| (next == 10 && result == 0).then_some(1))? * next;
            unit = next;
        } else if c == '零' && result != 0 && digit.is_none() {
            continue;
        } else {
            if digit.is_some() {
                return None;
            }
            digit = Some(if c == '两' {
                2
            } else {
                "零一二三四五六七八九".chars().position(|v| v == c)?
            });
        }
    }
    Some(result + digit.unwrap_or(0)).filter(|n| *n > 0)
}
