// SPDX-License-Identifier: GPL-3.0-only

//! Session and desktop review state shared by every OpenSkydive shell.
//!
//! Everything here is plain data and transitions. No I/O, clocks, threads or system calls.

#![forbid(unsafe_code)]

mod desktop;
mod gate;
mod plan;
pub use plan::{Choice, SelectionPlan};
mod intent;
mod session;
pub mod speech;

pub use desktop::{ClickGrant, DesktopSession, DesktopStep, ToolStatus};
pub use gate::DesktopGate;
pub use intent::{DesktopAction, DesktopIntent};
pub use session::{AgentRequest, AgentSession, RequestId, SessionBinding, SessionState};

/// A message that can be shown to the user as is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure(pub String);

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Failure {}

impl From<&str> for Failure {
    fn from(text: &str) -> Self {
        Self(text.to_owned())
    }
}
