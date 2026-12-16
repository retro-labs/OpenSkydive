// SPDX-License-Identifier: GPL-3.0-only

use crate::DesktopAction;

/// One small step of a run. Handed out once and finished at most once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    generation: u64,
    pub action: DesktopAction,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Progress {
    /// The run was stopped or replaced while this step was under way. It counts for nothing.
    Stale,
    /// The step moved the target and more remain.
    More,
    /// Every step ran and moved the target.
    Done(u8),
    /// The step did not visibly move the target, so the run ended after this many that did.
    Halted(u8),
}

#[derive(Clone, Copy, Debug)]
struct Run {
    action: DesktopAction,
    total: u8,
    sent: u8,
    under_way: bool,
}

/// Feeds a run of identical steps to the desktop one at a time. Each step must be seen to
/// move the target before the next goes out, a pause holds back the next step, and starting
/// or cancelling a run makes every step of the previous one stale.
#[derive(Clone, Debug, Default)]
pub struct Stepper {
    generation: u64,
    run: Option<Run>,
    paused: bool,
}

impl Stepper {
    /// Replaces any current run.
    pub fn start(&mut self, action: DesktopAction, steps: u8) {
        self.generation += 1;
        self.run = (steps > 0).then_some(Run {
            action,
            total: steps,
            sent: 0,
            under_way: false,
        });
    }

    /// Whether a run was dropped.
    pub fn cancel(&mut self) -> bool {
        self.generation += 1;
        self.run.take().is_some()
    }

    pub fn pause(&mut self) {
        self.paused = true;
    }

    pub fn resume(&mut self) {
        self.paused = false;
    }

    /// Whether a run is being held back by a pause.
    pub fn held(&self) -> bool {
        self.paused && self.run.is_some()
    }

    /// The next step to send, unless paused or one is still under way.
    pub fn take(&mut self) -> Option<Step> {
        let run = self.run.as_mut().filter(|run| !self.paused && !run.under_way)?;
        run.under_way = true;
        run.sent += 1;
        Some(Step {
            generation: self.generation,
            action: run.action,
        })
    }

    /// Records how a step ended. `moved` is whether the target was seen to change.
    pub fn finish(&mut self, step: Step, moved: bool) -> Progress {
        let Some(run) = self
            .run
            .as_mut()
            .filter(|run| step.generation == self.generation && run.under_way)
        else {
            return Progress::Stale;
        };
        run.under_way = false;
        let (sent, total) = (run.sent, run.total);
        if moved && sent < total {
            return Progress::More;
        }
        self.run = None;
        if moved {
            Progress::Done(sent)
        } else {
            Progress::Halted(sent - 1)
        }
    }
}
