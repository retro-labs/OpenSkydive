// SPDX-License-Identifier: GPL-3.0-only

//! A short manual lease on one *specific* native scroll area, never on the
//! system wheel. Each step is revalidated; there is at most one in flight.

use std::sync::Arc;
use std::time::Duration;

use openskydive_core::{DesktopAction, DesktopIntent, Failure};
use openskydive_platform::{Input, Performed, Permit, Target};
use tokio::task::spawn_blocking;
use tokio::time::{Instant, sleep, sleep_until};

use super::super::{Mode, Msg, Voice, Workspace};
use crate::controls::spoken::Drive;

const LEASE: Duration = Duration::from_secs(15);
const INTERVALS_MS: [u64; 3] = [850, 450, 220];

pub(crate) enum Event {
    Due(u64),
    Finished(u64, Box<dyn Target>, Result<Performed, Failure>),
    End(u64),
}

fn send(event: Event) -> Msg {
    Msg::Local(super::Event::Scroll(event))
}

pub(super) struct Run {
    target: Option<Box<dyn Target>>,
    pending: Option<Arc<Permit>>,
    down: bool,
    pace: usize,
    paused: bool,
    until: Instant,
    timer: u64,
}

impl Run {
    pub(super) fn hold(&mut self) {
        self.paused = true;
        self.timer = 0;
        if let Some(permit) = self.pending.take() {
            permit.revoke();
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        self.hold();
    }
}

impl Workspace {
    pub(super) fn start_scroll(&mut self, intent: DesktopIntent) {
        let panel = self.local.as_mut().unwrap();
        let Some(number) = panel.view.selected else { return };
        let down = match intent.action {
            DesktopAction::ScrollDown => true,
            DesktopAction::ScrollUp => false,
            _ => return,
        };
        if !matches!(
            self.voice,
            Voice::On {
                mode: Mode::Controls,
                ..
            }
        ) || !self.gate.consume(&intent)
        {
            return;
        }
        panel.speech.begin_scroll();
        // Scrolling invalidates all other row positions. They cannot be reused after the run.
        let control = panel.controls.swap_remove(number - 1);
        panel.controls.clear();
        let until = panel.expires.min(Instant::now() + LEASE);
        let revision = panel.view.revision;
        panel.view.scrolling = true;
        panel.run = Some(Run {
            target: Some(control.target),
            pending: None,
            down,
            pace: 1,
            paused: false,
            until,
            timer: 0,
        });
        self.spawn(async move {
            sleep_until(until).await;
            send(Event::End(revision))
        });
        self.drive_local(Drive::Resume);
    }

    pub(super) fn drive_local(&mut self, drive: Drive) {
        let panel = self.local.as_mut().unwrap();
        let Some(run) = panel.run.as_mut() else { return };
        match drive {
            Drive::Direction { down } => run.down = down,
            Drive::Faster => run.pace = (run.pace + 1).min(INTERVALS_MS.len() - 1),
            Drive::Slower => run.pace = run.pace.saturating_sub(1),
            Drive::Resume => {}
        }
        run.paused = false;
        let direction = if run.down { "向下" } else { "向上" };
        self.status = format!("{direction}滚动中 · 速度 {} / 3，说「停」结束", run.pace + 1);
        self.next_scroll();
    }

    fn next_scroll(&mut self) {
        let panel = self.local.as_mut().unwrap();
        let Some(run) = panel.run.as_mut() else { return };
        if Instant::now() >= run.until {
            self.reset_local("连续滚动到期，已停止，请重新读取窗口");
            return;
        }
        if run.paused {
            return;
        }
        let Some(target) = run.target.take() else { return };
        let revision = panel.view.revision;
        let input = if run.down { Input::ScrollDown } else { Input::ScrollUp };
        let permit = Arc::new(Permit::default());
        run.pending = Some(permit.clone());
        let step = spawn_blocking(move || {
            let result = target.perform(input, &permit);
            (target, result)
        });
        self.spawn(async move {
            send(match step.await {
                Ok((target, result)) => Event::Finished(revision, target, result),
                Err(_) => Event::End(revision),
            })
        });
    }

    pub(super) fn scroll_event(&mut self, event: Event) {
        let panel = self.local.as_mut().unwrap();
        let Some(run) = panel.run.as_mut() else { return };
        match event {
            Event::End(id) if id == panel.view.revision => self.reset_local("连续滚动已结束，请重新读取窗口"),
            Event::Due(tag) if run.timer == tag => self.next_scroll(),
            Event::Finished(id, target, result) if id == panel.view.revision => {
                run.target = Some(target);
                // A voice may already have revoked the permit during native validation.
                if run.pending.take().is_some()
                    && let Err(failure) = result
                {
                    self.reset_local(&format!("滚动已停止 · {failure}"));
                    return;
                }
                if run.paused {
                    return;
                }
                let delay = Duration::from_millis(INTERVALS_MS[run.pace]);
                let tag = self.tag();
                self.local.as_mut().unwrap().run.as_mut().unwrap().timer = tag;
                self.spawn(async move {
                    sleep(delay).await;
                    send(Event::Due(tag))
                });
            }
            _ => {}
        }
    }
}
