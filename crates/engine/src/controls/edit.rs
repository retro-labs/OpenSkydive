// SPDX-License-Identifier: GPL-3.0-only

//! Whole-field edits only. A literal such as 删除北京 is a condition, not a selector.

use super::{DesktopAction, Query};

const CHANGE: [&str; 9] = [
    "修改成",
    "修改为",
    "替换成",
    "替换为",
    "更改为",
    "改成",
    "改为",
    "换成",
    "换为",
];
const FIELDS: [&str; 7] = [
    "文本输入框",
    "输入窗口",
    "输入框",
    "文本框",
    "输入栏",
    "搜索框",
    "搜索栏",
];

fn literal(text: &str) -> &str {
    let text = text.trim();
    for (start, end) in [('「', '」'), ('“', '”'), ('"', '"')] {
        if let Some(inner) = text.strip_prefix(start).and_then(|s| s.strip_suffix(end)) {
            return inner;
        }
    }
    text
}

fn change(line: &str) -> Option<(&str, &str)> {
    CHANGE
        .iter()
        .filter_map(|verb| line.split_once(verb))
        .min_by_key(|(head, _)| head.len())
}

pub(super) fn is_named_change(line: &str, name: &str) -> bool {
    line.trim_start()
        .strip_prefix(['把', '将'])
        .and_then(change)
        .is_some_and(|(object, _)| object.trim() == name)
}

/// Return the selector and optional required original value for a field expression.
/// Use only the name for named fields; e.g. 输入框 is not a suffix of 搜索框.
fn field(object: &str) -> Option<(&str, Option<&str>)> {
    let object = object.trim();
    let (name, rest) = FIELDS.iter().find_map(|kind| object.split_once(kind))?;
    let selector = match name.trim() {
        "这个" | "当前" | "当前的" | "这里的" => "",
        name => name.trim_end_matches('的'),
    };
    // Remove one location marker, not the 内 in 内容 or the start of a literal.
    let rest = rest.trim();
    let rest = rest
        .strip_prefix(['中', '里'])
        .or_else(|| rest.strip_prefix("内的"))
        .unwrap_or(rest);
    let rest = rest.strip_prefix('的').unwrap_or(rest).trim();
    let old = match rest {
        "" | "内容" | "文字" | "文本" | "所有内容" | "全部内容" => None,
        text => Some(literal(text)),
    };
    Some((selector, old))
}

pub(super) fn parse(line: &str) -> Option<Query<'_>> {
    // The payload of a command may itself be an editing instruction.
    if line.starts_with("输入 ") || (line.starts_with('在') && line.contains(" 输入 ")) {
        return None;
    }
    let introduced = line.strip_prefix(['把', '将']);
    let body = introduced.unwrap_or(line).trim_start();
    let (selector, expected, text) = if let Some(object) = body
        .strip_prefix("清空")
        .or_else(|| body.strip_suffix("清空").filter(|_| introduced.is_some()))
    {
        let object = object.trim();
        if object.is_empty() {
            return None;
        }
        let (field, old) = field(object).unwrap_or((object, None));
        (field, old, "")
    } else if let Some(object) = body
        .strip_prefix("删除")
        .or_else(|| body.strip_prefix("删掉"))
        .or_else(|| introduced.and_then(|_| body.strip_suffix("删除").or_else(|| body.strip_suffix("删掉"))))
    {
        let object = object.trim();
        if object.is_empty() {
            return None;
        }
        let (field, old) = field(object).unwrap_or(("", Some(literal(object))));
        (field, old, "")
    } else {
        let (object, value) = change(body)?;
        let value = literal(value.trim_start_matches([' ', '，', ',', '：', ':']));
        if value.is_empty() {
            return None; // An unfinished “改成…” must never clear the field.
        }
        let object = object.trim();
        let (selector, expected) = if matches!(object, "" | "它" | "内容" | "文字" | "文本") {
            ("", None)
        } else if let Some(parts) = field(object) {
            parts
        } else if introduced.is_some() {
            ("", Some(literal(object)))
        } else {
            return None;
        };
        (selector, expected, value)
    };
    Some(Query {
        action: DesktopAction::Replace,
        selector,
        expected,
        text: Some(text),
    })
}
