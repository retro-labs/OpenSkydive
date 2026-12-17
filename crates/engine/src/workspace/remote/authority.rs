// SPDX-License-Identifier: GPL-3.0-only

//! A grant is created exclusively by the local confirm button. The model cannot mint one.

use super::{Call, Msg, Workspace};
use crate::LiveDesktopView;
use openskydive_core::{ClickGrant, DesktopIntent, ToolStatus};
use openskydive_platform::{Permit, Point, Screen};
use std::time::Duration;
use tokio::time::{Instant, sleep};

#[derive(Default)]
pub(super) struct Authority {
    pub(super) paused: bool,
    pub(super) candidate: Option<(String, Point)>,
    grant: Option<Grant>,
}

struct Grant {
    tag: u64,
    screen: Screen,
    scope: u64,
    title: String,
    anchor: Point,
    activity: u64,
    until: Instant,
    clicks: ClickGrant,
}

impl Call {
    pub(super) fn revoke(&mut self) {
        self.authority.grant = None;
        self.authority.candidate = None;
    }
    pub(super) fn granted(&self) -> bool {
        self.authority.grant.is_some()
    }
    // The pointer has to leave the target to click the approval button. Keep reading
    // the original window at the control, still checking display and window identity.
    pub(super) fn scan_anchor(&self) -> Option<Point> {
        self.authority
            .grant
            .as_ref()
            .map(|g| g.anchor)
            .or_else(|| self.authority.candidate.as_ref().map(|(_, at)| *at))
            .or_else(|| self.plan.as_ref().and_then(|run| run.anchor))
    }
    fn offer(&self) -> Option<(Point, Vec<String>)> {
        let (first, anchor) = self.authority.candidate.as_ref()?;
        let mut choices = self.scene.choices();
        if let Some(run) = &self.plan {
            choices.retain(|c| run.plan.remaining().any(|id| c == id));
        }
        if !choices.contains(first) || choices.len() < 2 {
            return None;
        }
        choices.retain(|c| c != first);
        Some((*anchor, choices))
    }
    pub(super) fn scope_changed(&self) -> bool {
        self.authority.grant.as_ref().is_some_and(|g| {
            self.scene.scope() != Some(g.scope)
                || self.scene.title != g.title
                || self.scene.partial
                || g.clicks.remaining() == 0
        })
    }
}

impl Workspace {
    pub(in crate::workspace) fn end_grant(&mut self) {
        if let Some(c) = &mut self.call
            && c.granted()
        {
            c.revoke();
            self.cancel_step(ToolStatus::Interrupted, "连续授权已结束", true);
        }
    }

    pub(in crate::workspace) fn live_desktop(&self) -> Option<LiveDesktopView> {
        let c = self.call.as_ref().filter(|c| c.playout.is_none())?;
        Some(LiveDesktopView {
            stats: c.metrics.counters.clone(),
            plan: c.plan.as_ref().map(|r| r.plan.summary()),
            controls: c.scene.len(),
            paused: c.authority.paused,
            remaining: c.authority.grant.as_ref().map_or(0, |g| g.clicks.remaining()),
            grant_window: if self.reviewing() && c.offer().is_some() || c.granted() {
                Some(c.scene.title.clone())
            } else {
                None
            },
            job: c.jobs.summary(),
        })
    }

    pub(in crate::workspace) fn grant(&mut self, intent: DesktopIntent) {
        if self.gate.pending() != Some(&intent) || !self.reviewing() || self.performing.is_some() {
            return;
        }
        let tag = self.tag();
        let Some(c) = self.call.as_mut() else {
            return;
        };
        let (Some((anchor, allowed)), Some(scope), Some(screen), Ok(activity)) =
            (c.offer(), c.scene.scope(), c.seen, self.platform.pointer.activity())
        else {
            self.status = "连续授权条件已变化，请重新观察或单步确认".into();
            return;
        };
        c.authority.grant = Some(Grant {
            tag,
            scope,
            title: c.scene.title.clone(),
            anchor,
            screen,
            activity,
            until: Instant::now() + Duration::from_secs(60),
            clicks: ClickGrant::new(allowed),
        });
        self.confirm(intent);
        if self.executing_remote() {
            self.watch_grant(tag);
        } else if let Some(c) = &mut self.call {
            c.revoke();
        }
    }

    fn grant_valid(&self) -> bool {
        self.call.as_ref().is_some_and(|c| {
            c.authority.grant.as_ref().is_some_and(|g| {
                Instant::now() < g.until
                    && c.scene.scope() == Some(g.scope)
                    && self.platform.pointer.screen() == Ok(g.screen)
                    && self.platform.pointer.activity() == Ok(g.activity)
            })
        })
    }

    pub(in crate::workspace) fn watch_grant(&mut self, tag: u64) {
        if self
            .call
            .as_ref()
            .and_then(|c| c.authority.grant.as_ref())
            .is_none_or(|g| g.tag != tag)
        {
            return;
        }
        if !self.grant_valid() {
            self.take_over(true);
            return;
        }
        self.spawn(async move {
            sleep(Duration::from_millis(100)).await;
            Msg::WatchGrant(tag)
        });
    }

    pub(in crate::workspace) fn take_over(&mut self, paused: bool) {
        let Some(c) = self
            .call
            .as_mut()
            .filter(|c| c.playout.is_none() && c.authority.paused != paused)
        else {
            return;
        };
        c.authority.paused = paused;
        c.turn = None;
        c.task.clear();
        c.revoke();
        c.invalidate();
        c.scene.clear();
        if paused {
            self.cancel_step(ToolStatus::Interrupted, "用户已接管", true);
            self.end_glide();
            self.status = "已接管，实时桌面操作暂停，通话继续".into();
        } else {
            self.start_look(None);
            self.status = "已恢复单步确认，请重新观察".into();
        }
    }

    pub(super) fn apply_grant(&mut self, control: Option<String>, intent: DesktopIntent) {
        let valid = self.grant_valid();
        let Some(c) = &mut self.call else {
            return;
        };
        if c.granted() && !valid {
            self.take_over(true);
            return;
        }
        let eligible = control.filter(|id| c.scene.choices().contains(id));
        if valid
            && let Some(g) = &mut c.authority.grant
            && eligible.as_ref().is_some_and(|id| g.clicks.consume(id))
        {
            self.confirm(intent);
        } else {
            c.revoke();
            c.authority.candidate = eligible.zip(self.target.as_ref().map(|target| target.point));
            self.shell.reveal();
        }
    }

    pub(in crate::workspace) fn input_permit(&self) -> Permit {
        if self.executing_remote()
            && let Some(g) = self.call.as_ref().and_then(|c| c.authority.grant.as_ref())
        {
            let (until, screen, activity) = (g.until, g.screen, g.activity);
            let pointer = self.platform.pointer.clone();
            return Permit::guarded(move || {
                Instant::now() < until && pointer.activity() == Ok(activity) && pointer.screen() == Ok(screen)
            });
        }
        Permit::default()
    }
}
