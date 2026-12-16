// SPDX-License-Identifier: GPL-3.0-only

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum DesktopAction {
    Highlight,
    Click,
    Type,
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
        }
    }

    /// Lengths count Unicode code points, as the protocol schema does.
    pub fn valid(&self) -> bool {
        if self.target.is_empty() || self.label.as_ref().is_some_and(|label| label.chars().count() > 60) {
            return false;
        }
        if self.action == DesktopAction::Type
            && !self
                .text
                .as_ref()
                .is_some_and(|text| !text.is_empty() && text.chars().count() <= 500)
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
