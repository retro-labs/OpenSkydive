// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopAction {
    Highlight,
    Click,
    Type,
    /// Explicit whole-field editing in local controls only. Never proposed by a connector.
    Replace,
    ScrollUp,
    ScrollDown,
}

/// Normalized positions can only move annotations. Input stays bound to the sampled control.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DesktopIntent {
    pub target: String,
    pub action: DesktopAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// A literal supplied in the command, never the native field's contents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected: Option<String>,
}

impl DesktopIntent {
    pub fn new(target: impl Into<String>, action: DesktopAction) -> Self {
        Self {
            target: target.into(),
            action,
            x: None,
            y: None,
            label: None,
            text: None,
            expected: None,
        }
    }

    /// Lengths count Unicode code points, as the protocol schema does.
    pub fn valid(&self) -> bool {
        if self.target.is_empty() || self.label.as_ref().is_some_and(|label| label.chars().count() > 60) {
            return false;
        }
        if self.action == DesktopAction::Replace
            && self
                .text
                .as_deref()
                .is_some_and(|text| text.contains(['\r', '\n', '\0']))
        {
            return false;
        }
        if let Some(old) = &self.expected
            && (self.action != DesktopAction::Replace || old.is_empty() || old.chars().count() > 500)
        {
            return false;
        }
        if matches!(self.action, DesktopAction::Type | DesktopAction::Replace)
            && !self.text.as_ref().is_some_and(|text| {
                (self.action == DesktopAction::Replace || !text.is_empty()) && text.chars().count() <= 500
            })
        {
            return false;
        }
        match (self.x, self.y) {
            (None, None) => true,
            (Some(x), Some(y)) => {
                self.action == DesktopAction::Highlight && (0.0..=1.0).contains(&x) && (0.0..=1.0).contains(&y)
            }
            _ => false,
        }
    }
}
