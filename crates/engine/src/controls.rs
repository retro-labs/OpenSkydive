// SPDX-License-Identifier: GPL-3.0-only

//! Text commands over a single, numbered window snapshot. Search results always
//! keep their original numbers. Voice and keyboard share the same review gate.

mod edit;
pub(crate) mod spoken;

use std::sync::Arc;

use openskydive_core::DesktopAction;
use openskydive_platform::Control;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum LocalCommand {
    Open,
    Close,
    Scan,
    Delay,
    Listen {
        revision: u64,
        enabled: bool,
    },
    /// A separate manual approval, never inferred from a transcript.
    Continuous {
        revision: u64,
        intent: openskydive_core::DesktopIntent,
    },
    Search {
        revision: u64,
        text: String,
    },
    Follow {
        revision: u64,
        enabled: bool,
    },
    Select {
        revision: u64,
        number: usize,
    },
    Preview {
        revision: u64,
        number: usize,
        query: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ControlsView {
    pub revision: u64,
    pub scanning: bool,
    pub following: bool,
    pub transcript: String,
    pub partial: bool,
    pub scrolling: bool,
    pub title: String,
    pub truncated: bool,
    pub total: usize,
    pub rows: Arc<[ControlRow]>,
    pub selected: Option<usize>,
    pub query: String,
    pub action: DesktopAction,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ControlRow {
    pub number: usize,
    pub name: String,
    pub role: String,
    pub depth: usize,
    pub actions: Vec<DesktopAction>,
}

pub(crate) struct Query<'a> {
    pub action: DesktopAction,
    pub text: Option<&'a str>,
    pub selector: &'a str,
    pub expected: Option<&'a str>,
}

impl<'a> Query<'a> {
    pub fn parse(line: &'a str) -> Self {
        let line = line.trim_start();
        if let Some(edit) = edit::parse(line) {
            return edit;
        }
        if let Some(down) = scroll_direction(line) {
            return Self {
                action: if down {
                    DesktopAction::ScrollDown
                } else {
                    DesktopAction::ScrollUp
                },
                selector: "",
                text: None,
                expected: None,
            };
        }
        if let Some((selector, text)) = line.strip_prefix('在').and_then(|s| s.split_once(" 输入 ")) {
            return Self {
                action: DesktopAction::Type,
                selector: selector.trim(),
                text: Some(text),
                expected: None,
            };
        }
        if let Some(value) = line.strip_prefix("输入").filter(|s| !s.starts_with('框')) {
            let rest = value.trim_start();
            let (selector, text) = if rest.starts_with('#') {
                rest.split_once(char::is_whitespace).unwrap_or((rest, ""))
            } else {
                ("", rest)
            };
            return Self {
                action: DesktopAction::Type,
                selector,
                text: Some(text),
                expected: None,
            };
        }
        for (prefix, action) in [
            ("向上滚动", DesktopAction::ScrollUp),
            ("向下滚动", DesktopAction::ScrollDown),
            ("上滚", DesktopAction::ScrollUp),
            ("下滚", DesktopAction::ScrollDown),
            ("点击", DesktopAction::Click),
            ("点一下", DesktopAction::Click),
            ("高亮", DesktopAction::Highlight),
            ("查找", DesktopAction::Highlight),
        ] {
            if let Some(rest) = line.strip_prefix(prefix) {
                return Self {
                    action,
                    selector: rest.trim(),
                    text: None,
                    expected: None,
                };
            }
        }
        Self {
            action: DesktopAction::Highlight,
            selector: line.trim_end(),
            text: None,
            expected: None,
        }
    }

    /// A bare object in “把北京改成上海” may be a field name instead. Resolve against
    /// names, not values. An unknown object is always an exact-value condition.
    pub fn resolve(line: &'a str, controls: &[Control]) -> Self {
        let mut query = Self::parse(line);
        if let Some(old) = query.expected
            && query.selector.is_empty()
            && edit::is_named_change(line, old)
            && controls
                .iter()
                .any(|c| c.name == old && c.actions.contains(&DesktopAction::Replace))
        {
            query.selector = old;
            query.expected = None;
        }
        query
    }

    pub fn matches(&self, controls: &[Control]) -> Arc<[ControlRow]> {
        let needle = self.selector.to_lowercase();
        let matches = |number: usize, control: &Control| {
            if self.action != DesktopAction::Highlight && !control.actions.contains(&self.action) {
                return false;
            }
            if let Some(id) = needle.strip_prefix('#') {
                return id.parse::<usize>() == Ok(number);
            }
            if needle.is_empty() {
                return true;
            }
            let name = control.name.to_lowercase();
            let role = control.role.to_lowercase();
            needle.split_whitespace().all(|word| {
                name.contains(word)
                    || role.contains(word)
                    || word.strip_suffix(&role).is_some_and(|prefix| name.contains(prefix))
            })
        };
        controls
            .iter()
            .enumerate()
            .filter(|(i, control)| matches(i + 1, control))
            .map(|(i, control)| ControlRow {
                number: i + 1,
                name: control.name.clone(),
                role: control.role.clone(),
                depth: control.depth,
                actions: control.actions.clone(),
            })
            .collect()
    }
}

/// Match complete movement requests, never a scroll verb inside a conversation.
/// Only a preview is produced outside an already authorized continuous run.
fn scroll_direction(line: &str) -> Option<bool> {
    const AREAS: [&str; 6] = ["窗口", "页面", "网页", "列表", "滚动区", "屏幕"];
    fn without_amount(text: &str) -> &str {
        ["一下", "一点点", "一点", "一些", "一页", "一屏"]
            .iter()
            .find_map(|amount| text.strip_suffix(amount))
            .unwrap_or(text)
            .trim_end()
    }
    let mut rest = line.trim_end().trim_end_matches(['吧', '呀', '啊']);
    for prefix in ["再", "继续", "稍微", "去"] {
        if let Some(after) = rest.strip_prefix(prefix) {
            rest = after.trim_start();
        }
    }
    let object = rest.strip_prefix(['把', '将', '让']).unwrap_or(rest);
    let area = object
        .strip_prefix("这个")
        .or_else(|| object.strip_prefix("当前"))
        .unwrap_or(object);
    if let Some(after) = AREAS.iter().find_map(|name| area.strip_prefix(name)) {
        rest = after.trim_start();
    } else if let Some(before) = AREAS.iter().find_map(|name| without_amount(rest).strip_suffix(name)) {
        rest = before
            .strip_suffix("这个")
            .or_else(|| before.strip_suffix("当前"))
            .unwrap_or(before)
            .trim_end();
    }
    if matches!(rest, "上一页" | "上一屏" | "下一页" | "下一屏") {
        return Some(rest.starts_with('下'));
    }
    let rest = without_amount(rest);
    if matches!(rest, "滚动" | "滑动" | "翻页") || (rest == "滚" && line.contains("一下")) {
        return Some(true);
    }
    let direction = rest.strip_prefix(['向', '往', '朝']).unwrap_or(rest);
    if let Some(verb) = direction.strip_prefix(['上', '下'])
        && matches!(verb.trim_start(), "滚" | "滚动" | "翻" | "翻页" | "滑" | "滑动")
    {
        return Some(direction.starts_with('下'));
    }
    let tail = ["滚动", "滚", "滑动", "滑", "翻"]
        .iter()
        .find_map(|verb| rest.strip_prefix(verb))?
        .trim();
    match tail.strip_prefix(['向', '往', '到']).unwrap_or(tail) {
        "下" | "下面" => Some(true),
        "上" | "上面" => Some(false),
        _ => None,
    }
}
