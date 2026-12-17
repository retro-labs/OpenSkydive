// SPDX-License-Identifier: GPL-3.0-only

//! Ownership of delayed desktop results within a single live connection. The connection's
//! generation is unique in the engine. Native targets and captured pixels stay outside core.

use std::collections::HashSet;

use serde::Serialize;

use crate::RequestId;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolStatus {
    Ready,
    Observed,
    Accepted,
    Rejected,
    Stale,
    Interrupted,
    Failed,
    Running,
    Completed,
    Stopped,
}

#[derive(Debug, PartialEq, Eq)]
pub enum DesktopStep {
    Review { call: String, target: String },
    Executing { call: String },
}

impl DesktopStep {
    pub fn call(&self) -> &str {
        match self {
            Self::Review { call, .. } | Self::Executing { call } => call,
        }
    }
}

#[derive(Debug)]
pub struct DesktopSession {
    generation: u64,
    revision: u64,
    sequence: u64,
    observation: Option<String>,
    calls: HashSet<String>,
    step: Option<DesktopStep>,
    delegation: Option<(RequestId, String)>,
}

impl DesktopSession {
    pub fn new(generation: u64) -> Self {
        Self {
            generation,
            revision: 0,
            sequence: 0,
            observation: None,
            calls: HashSet::new(),
            step: None,
            delegation: None,
        }
    }

    /// A reconnect/resumption on the same live session may replay a tool call.
    pub fn register(&mut self, id: &str) -> bool {
        !id.is_empty() && self.calls.insert(id.to_owned())
    }

    pub fn observe(&mut self) -> &str {
        self.sequence += 1;
        self.observation
            .insert(format!("{}.{}.{}", self.generation, self.revision, self.sequence))
    }

    pub fn observation(&self) -> Option<&str> {
        self.observation.as_deref()
    }

    /// Nothing based on an earlier utterance may re-use a still identical picture.
    pub fn invalidate(&mut self) {
        self.revision += 1;
        self.observation = None;
    }

    pub fn step(&self) -> Option<&DesktopStep> {
        self.step.as_ref()
    }

    pub fn review(&mut self, call: &str, target: String) {
        debug_assert!(self.step.is_none());
        self.step = Some(DesktopStep::Review {
            call: call.to_owned(),
            target,
        });
    }

    pub fn approve(&mut self, target: &str) {
        if let Some(DesktopStep::Review { call, target: held }) = &self.step
            && held == target
        {
            self.step = Some(DesktopStep::Executing { call: call.clone() });
            self.invalidate();
        }
    }

    pub fn finish_step(&mut self) -> Option<DesktopStep> {
        self.step.take()
    }

    pub fn delegate(&mut self, request: RequestId, call: &str) {
        self.delegation = Some((request, call.to_owned()));
    }

    pub fn finish_request(&mut self, request: RequestId) -> Option<String> {
        self.delegation.take_if(|(id, _)| *id == request).map(|(_, call)| call)
    }

    pub fn forget_request(&mut self, call: &str) {
        self.delegation.take_if(|(_, id)| id == call);
    }
}

/// One explicit review can cover only other named selections already visible in that window.
/// Native validation and expiration are enforced again at the system handoff.
#[derive(Debug)]
pub struct ClickGrant {
    allowed: HashSet<String>,
    remaining: usize,
}

impl ClickGrant {
    pub fn new(allowed: impl IntoIterator<Item = String>) -> Self {
        let allowed: HashSet<_> = allowed.into_iter().collect();
        Self {
            remaining: allowed.len().min(3),
            allowed,
        }
    }

    pub fn remaining(&self) -> usize {
        self.remaining
    }

    pub fn consume(&mut self, id: &str) -> bool {
        if self.remaining == 0 || !self.allowed.remove(id) {
            return false;
        }
        self.remaining -= 1;
        true
    }
}
