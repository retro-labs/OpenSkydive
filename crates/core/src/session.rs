// SPDX-License-Identifier: GPL-3.0-only

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_REQUEST: AtomicU64 = AtomicU64::new(1);

/// Identifies one conversation within one client. A foreground window is not a session ID.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionBinding {
    pub client_id: String,
    pub session_id: String,
}

/// Unique for the life of the process, so a repeated prompt is still a new request.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RequestId(u64);

/// Each submission gets a new identity, including repeated prompts in the same conversation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AgentRequest {
    pub id: RequestId,
    pub binding: SessionBinding,
    pub text: Arc<str>,
    /// JPEG bytes.
    pub image: Option<Arc<[u8]>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionState {
    Idle,
    Running(AgentRequest),
    Completed(Arc<str>),
    Stopped,
    Failed,
}

/// Single-flight session state. The caller owns the async work for the active request.
#[derive(Clone, Debug)]
pub struct AgentSession {
    binding: SessionBinding,
    state: SessionState,
}

impl AgentSession {
    pub fn new(binding: SessionBinding) -> Self {
        Self {
            binding,
            state: SessionState::Idle,
        }
    }

    pub fn binding(&self) -> &SessionBinding {
        &self.binding
    }

    pub fn state(&self) -> &SessionState {
        &self.state
    }

    pub fn active_request(&self) -> Option<&AgentRequest> {
        match &self.state {
            SessionState::Running(request) => Some(request),
            _ => None,
        }
    }

    /// Replaces the current local request. Blank input leaves it untouched.
    pub fn submit(&mut self, text: &str, image: Option<Arc<[u8]>>) -> Option<&AgentRequest> {
        let prompt = text.trim();
        if prompt.is_empty() {
            return None;
        }
        self.state = SessionState::Running(AgentRequest {
            id: RequestId(NEXT_REQUEST.fetch_add(1, Ordering::Relaxed)),
            binding: self.binding.clone(),
            text: prompt.into(),
            image,
        });
        self.active_request()
    }

    /// Immediately invalidates local replies. This does not acknowledge any remote cancellation.
    pub fn stop(&mut self) {
        if self.active_request().is_some() {
            self.state = SessionState::Stopped;
        }
    }

    /// A transport may still complete after its work has been cancelled or superseded, so
    /// only the active request can finish the session.
    pub fn complete(&mut self, request: RequestId, reply: Arc<str>) {
        if self.is_active(request) {
            self.state = SessionState::Completed(reply);
        }
    }

    pub fn fail(&mut self, request: RequestId) {
        if self.is_active(request) {
            self.state = SessionState::Failed;
        }
    }

    fn is_active(&self, request: RequestId) -> bool {
        self.active_request().is_some_and(|active| active.id == request)
    }
}
