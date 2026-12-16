// SPDX-License-Identifier: GPL-3.0-only

use crate::{DesktopAction, DesktopIntent};

/// One visible target and at most one pending action. Stopping revokes both.
#[derive(Clone, Debug, Default)]
pub struct DesktopGate {
    target: Option<String>,
    pending: Option<DesktopIntent>,
    allows_input: bool,
    allows_scroll: bool,
    channel: Option<String>,
    sharing: bool,
}

impl DesktopGate {
    pub fn target(&self) -> Option<&str> {
        self.target.as_deref()
    }

    pub fn pending(&self) -> Option<&DesktopIntent> {
        self.pending.as_ref()
    }

    pub fn allows_input(&self) -> bool {
        self.allows_input
    }

    pub fn sharing(&self) -> bool {
        self.sharing
    }

    /// Whether spoken scroll requests may run on this target without a confirmation each.
    pub fn allows_scroll(&self) -> bool {
        self.allows_scroll
    }

    pub fn enable_scroll(&mut self, yes: bool) {
        self.allows_scroll = yes && self.target.is_some();
    }

    pub fn bind(&mut self, id: &str) {
        self.stop();
        self.target = Some(id.to_owned());
    }

    pub fn stop(&mut self) {
        *self = Self::default();
    }

    pub fn enable_input(&mut self, yes: bool) {
        self.allows_input = yes && self.target.is_some();
        self.pending = None;
    }

    pub fn share(&mut self, yes: bool) {
        self.sharing = yes && self.target.is_some();
        self.channel = None;
        self.pending = None;
    }

    /// The first local channel to read the shared target owns the share.
    pub fn claim(&mut self, id: &str) -> bool {
        if !self.sharing || id.is_empty() || self.channel.as_deref().is_some_and(|owner| owner != id) {
            return false;
        }
        self.channel = Some(id.to_owned());
        true
    }

    pub fn authorized(&self, id: &str) -> bool {
        self.sharing && self.channel.as_deref() == Some(id)
    }

    pub fn reject(&mut self) {
        self.pending = None;
    }

    /// Annotations pass straight through. An input action waits for one confirmation.
    pub fn propose(&mut self, intent: &DesktopIntent) -> bool {
        if !intent.valid() || self.target.as_deref() != Some(intent.target.as_str()) {
            return false;
        }
        if intent.action == DesktopAction::Highlight {
            return true;
        }
        if !self.allows_input || self.pending.is_some() {
            return false;
        }
        self.pending = Some(intent.clone());
        true
    }

    /// Confirms exactly the action that was shown, once, and revokes the target with it.
    pub fn consume(&mut self, intent: &DesktopIntent) -> bool {
        if !self.allows_input
            || self.pending.as_ref() != Some(intent)
            || self.target.as_deref() != Some(intent.target.as_str())
        {
            return false;
        }
        self.stop();
        true
    }
}
