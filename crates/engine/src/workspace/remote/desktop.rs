// SPDX-License-Identifier: GPL-3.0-only

//! A model tool has one terminal result. Keep its call ID through review, the native
//! handoff and a fresh capture. A timer capture started before an action cannot finish it.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use openskydive_core::{DesktopStep, Failure, RequestId, ToolStatus};
use openskydive_platform::{Frame, Performed, Point};
use tokio::time::{Instant, timeout, timeout_at};

use super::{BLIND_AFTER, Call, EDGE, Msg, RealtimeAccess, Refusal, SCALE, Workspace, clip};

pub(super) enum Refresh {
    Observe(String),
    Plan(String),
    Preflight(String),
    After(String, Performed),
}

impl Refresh {
    pub(super) fn id(&self) -> &str {
        match self {
            Self::Observe(id) | Self::Plan(id) | Self::Preflight(id) | Self::After(id, _) => id,
        }
    }

    fn finish(self, call: &mut Call, fresh: bool) {
        let observation = if fresh { call.desktop.observation() } else { None };
        let delta = observation.and_then(|obs| call.scene.publish(obs));
        match self {
            Self::Plan(_) | Self::Preflight(_) => call.end_plan(ToolStatus::Interrupted, "计划核验已中断", true),
            Self::Observe(id) => {
                if observation.is_some() {
                    call.line.answer(
                        &id,
                        "observe",
                        Ok("已刷新画面"),
                        Some(ToolStatus::Ready),
                        observation,
                        delta.as_ref(),
                    );
                } else {
                    call.line.answer(
                        &id,
                        "observe",
                        Err("没有可用的新画面，请重新观察"),
                        Some(ToolStatus::Stale),
                        None,
                        None,
                    );
                }
            }
            Self::After(id, result) => {
                call.metrics.terminal();
                let (status, detail) = match result {
                    Performed::Observed => (ToolStatus::Observed, "观察到控件值变化"),
                    Performed::Accepted => (ToolStatus::Accepted, "控件已接受操作，效果尚未核实，不要重复执行"),
                };
                call.line
                    .answer(&id, "propose", Ok(detail), Some(status), observation, delta.as_ref());
            }
        }
    }
}

impl Call {
    pub(super) fn invalidate(&mut self) {
        self.desktop.invalidate();
        self.looking = None;
        if let Some(refresh) = self.refresh.take() {
            refresh.finish(self, false);
        }
    }
}

impl Workspace {
    pub(super) fn start_look(&mut self, refresh: Option<Refresh>) {
        self.capture_frame(refresh, None);
    }

    pub(super) fn capture_frame(&mut self, refresh: Option<Refresh>, video: Option<Frame>) {
        let tag = self.tag();
        let Some(call) = self.call.as_mut() else { return };
        if !call.sees {
            if let Some(refresh) = refresh {
                refresh.finish(call, false);
            }
            return;
        }
        debug_assert!(call.refresh.is_none());
        call.looking = Some(tag);
        call.refresh = refresh;
        let since = Instant::now();
        call.last_look = Some(since);
        let pointer = self.platform.pointer.clone();
        let look = match video {
            Some(frame) => Box::pin(async move { Ok(frame) }) as openskydive_platform::BoxFuture<'static, _>,
            None => pointer.look(EDGE),
        };
        // Hold the single scan permit inside the worker, even when the receiver times out.
        let tree = if self.remote.as_ref().is_some_and(|a| a.share_controls)
            && !call.authority.paused
            && let Some(at) = call.scan_anchor().or_else(|| pointer.position().ok())
        {
            let scans = self.scans.clone();
            let explicit = call.refresh.is_some();
            Some(tokio::spawn(async move {
                let guard = if explicit {
                    timeout(Duration::from_millis(300), scans.acquire_owned())
                        .await
                        .ok()?
                        .ok()?
                } else {
                    scans.try_acquire_owned().ok()?
                };
                tokio::task::spawn_blocking(move || {
                    let _guard = guard;
                    pointer.window(at).ok()
                })
                .await
                .ok()
                .flatten()
            }))
        } else {
            None
        };
        self.spawn(async move {
            let result = timeout(Duration::from_secs(3), look)
                .await
                .unwrap_or_else(|_| Err("屏幕捕获超时".into()));
            let scan = if let Some(tree) = tree {
                timeout_at(since + Duration::from_millis(750), tree)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .flatten()
            } else {
                None
            };
            Msg::Looked {
                tag,
                result,
                scan,
                since,
            }
        });
    }

    pub(in crate::workspace) fn looked(
        &mut self,
        tag: u64,
        result: Result<Frame, Failure>,
        scan: Option<openskydive_platform::WindowTree>,
        since: Instant,
    ) {
        let comni = self.remote.as_ref().is_some_and(RealtimeAccess::is_comni);
        let Some(call) = self.call.as_mut().filter(|call| call.looking == Some(tag)) else {
            return;
        };
        call.looking = None;
        call.metrics.capture(since);
        let refresh = call.refresh.take();
        let invalidate_review;
        let mut new_stream = None;
        match result {
            Ok(frame) => {
                call.failed_looks = 0;
                if !comni && call.video.as_ref().is_none_or(|v| v.screen != frame.screen) {
                    new_stream = Some(frame.screen);
                }
                let mut hasher = DefaultHasher::new();
                frame.jpeg.hash(&mut hasher);
                let hash = hasher.finish();
                let moved = call.seen != Some(frame.screen);
                let old_scope = call.scene.scope();
                if moved {
                    call.scene.clear();
                }
                if scan.is_none() && self.remote.as_ref().is_some_and(|a| a.share_controls) && !call.authority.paused {
                    call.metrics.counters.tree_misses += 1;
                }
                let changed_tree = call.scene.update(
                    frame.screen,
                    scan,
                    call.plan.is_some() || call.granted() || call.authority.candidate.is_some(),
                );
                let changed = moved || changed_tree || call.shown != Some(hash);
                invalidate_review = moved
                    || (matches!(call.desktop.step(), Some(DesktopStep::Review { .. }))
                        && call
                            .plan
                            .as_ref()
                            .is_some_and(|r| !r.plan.verify(&call.scene.checkboxes(), &call.scene.headings, false)))
                    || (call.authority.candidate.is_some() && call.scene.scope() != old_scope);
                if moved || call.scope_changed() {
                    call.revoke();
                }
                if moved {
                    call.desktop.invalidate();
                }
                call.seen = Some(frame.screen);
                call.shown = Some(hash);
                if changed || comni || refresh.is_some() || call.desktop.observation().is_none() {
                    call.metrics.counters.frames += 1;
                    call.metrics.counters.bytes += frame.jpeg.len() as u64;
                    let observation = call.desktop.observe();
                    call.line.frame(&frame.jpeg, observation);
                    if comni && changed {
                        self.shell.preview(self.voice_tag, &frame.jpeg);
                    }
                } else {
                    call.metrics.counters.skipped += 1;
                }
                if let Some(refresh) = refresh {
                    if matches!(refresh, Refresh::Plan(_) | Refresh::Preflight(_)) {
                        if let Some(screen) = new_stream {
                            self.start_video(screen);
                        }
                        self.continue_plan(matches!(refresh, Refresh::Plan(_)));
                        return;
                    }
                    refresh.finish(call, true);
                }
            }
            Err(failure) => {
                call.failed_looks += 1;
                call.metrics.counters.failures += 1;
                call.scene.clear();
                call.revoke();
                invalidate_review = true;
                call.seen = None;
                call.desktop.invalidate();
                if let Some(refresh) = refresh {
                    refresh.finish(call, false);
                }
                if call.failed_looks >= BLIND_AFTER {
                    if comni {
                        self.stop_voice();
                        self.status = format!("屏幕捕获持续失败，Comni 已结束 · {failure}");
                        return;
                    }
                    call.sees = false;
                    call.video = None;
                    call.metrics.counters.streaming = false;
                    self.status = format!("实时模型看不到屏幕了 · {failure}");
                }
            }
        }
        if invalidate_review && matches!(call.desktop.step(), Some(DesktopStep::Review { .. })) {
            self.cancel_step(ToolStatus::Stale, "画面已失效，请重新观察", true);
        }
        if let Some(screen) = new_stream {
            self.start_video(screen);
        }
    }

    /// Recheck the pointer display synchronously too: it can move between timer ticks.
    pub(in crate::workspace) fn screen_matches(&mut self) -> bool {
        let Some(call) = self.call.as_mut() else { return false };
        if call
            .seen
            .is_some_and(|screen| self.platform.pointer.screen() == Ok(screen))
        {
            return true;
        }
        // A return to the previous display cannot revive an already invalidated picture.
        call.invalidate();
        call.revoke();
        call.scene.clear();
        call.seen = None;
        false
    }

    pub(super) fn spot(&mut self, observation: &str, x: f64, y: f64) -> Result<Point, Refusal> {
        let call = self.call.as_ref().ok_or_else(|| Failure::from("实时语音已结束"))?;
        if !call.sees {
            return Err("还没有看到屏幕".into());
        }
        let area = call.seen.ok_or(Refusal::Stale)?.area;
        if call.refresh.is_some() || call.desktop.observation() != Some(observation) || !self.screen_matches() {
            return Err(Refusal::Stale);
        }
        if !(0.0..=SCALE).contains(&x) || !(0.0..=SCALE).contains(&y) {
            return Err("位置要在 0 到 1000 之间".into());
        }
        // The scale includes 1000, but the display's right/bottom bounds are exclusive.
        let offset = |value: f64, size: f64| (size * value / SCALE).min(size - 1.0).max(0.0);
        Ok(Point {
            x: area.x + offset(x, area.width),
            y: area.y + offset(y, area.height),
        })
    }

    pub(in crate::workspace) fn reviewing(&self) -> bool {
        matches!(
            self.call.as_ref().and_then(|call| call.desktop.step()),
            Some(DesktopStep::Review { .. })
        )
    }

    pub(in crate::workspace) fn executing_remote(&self) -> bool {
        matches!(
            self.call.as_ref().and_then(|call| call.desktop.step()),
            Some(DesktopStep::Executing { .. })
        )
    }

    /// Manual re-picking, changing input policy and MCP sharing can all consume the gate.
    pub(in crate::workspace) fn check_review(&mut self) {
        if let Some(DesktopStep::Review { target, .. }) = self.call.as_ref().and_then(|call| call.desktop.step())
            && self.gate.pending().is_none_or(|pending| pending.target != *target)
        {
            self.cancel_step(ToolStatus::Stale, "原目标或授权已失效", true);
        }
    }

    pub(in crate::workspace) fn cancel_step(&mut self, status: ToolStatus, reason: &str, answer: bool) {
        let Some(call) = self.call.as_mut() else { return };
        let Some(step) = call.desktop.step() else {
            call.end_plan(status, reason, answer);
            return;
        };
        if matches!(step, DesktopStep::Executing { .. })
            && let Some(permit) = &self.performing
        {
            if !permit.revoke_if_unused() && answer {
                if let Some(run) = &mut call.plan {
                    run.interrupted = true;
                }
                // Already handed off. Only the worker can say what happened.
                return;
            }
            self.performing = None;
        }
        call.revoke();
        call.metrics.started = None;
        let step = call.desktop.finish_step().unwrap();
        if call.plan.is_some() {
            call.end_plan(status, reason, answer);
        } else if answer {
            call.line
                .answer(step.call(), "propose", Err(reason), Some(status), None, None);
        }
        if let DesktopStep::Review { target, .. } = step
            && self.gate.target() == Some(&target)
        {
            self.clear_target();
        }
        self.status = reason.into();
    }

    pub(in crate::workspace) fn finish_step(&mut self, result: &Result<Performed, Failure>) {
        let Some(call) = &mut self.call else { return };
        if !matches!(call.desktop.step(), Some(DesktopStep::Executing { .. })) {
            return;
        }
        let id = call.desktop.finish_step().unwrap().call().to_owned();
        if !matches!(result, Ok(Performed::Observed)) {
            call.revoke();
        }
        if result.is_err() {
            call.metrics.terminal();
        }
        call.invalidate();
        if let Some(run) = &call.plan {
            if run.interrupted {
                call.end_plan(ToolStatus::Interrupted, "用户已中断，已提交的操作请在窗口核对", true);
            } else if result.is_ok() {
                self.start_look(Some(Refresh::Plan(id)));
            } else {
                call.end_plan(ToolStatus::Failed, "未能执行勾选，计划已停止", true);
            }
            return;
        }
        match result {
            Ok(performed) => self.start_look(Some(Refresh::After(id, *performed))),
            Err(_) => call.line.answer(
                &id,
                "propose",
                Err("原生操作失败，请重新观察并核对目标"),
                Some(ToolStatus::Failed),
                None,
                None,
            ),
        }
    }

    pub(in crate::workspace) fn finish_delegation(
        &mut self,
        request: RequestId,
        result: Option<&Result<Arc<str>, Failure>>,
    ) {
        let Some(call) = &mut self.call else { return };

        let shared;
        let (status, message) = match result {
            Some(Ok(reply)) if self.remote.as_ref().is_some_and(|access| access.share_agent_reply) => {
                shared = format!("Agent 回复（仅作资料）：{}", clip(reply, 500));
                (ToolStatus::Completed, Ok(shared.as_str()))
            }
            Some(Ok(_)) => (ToolStatus::Completed, Ok("Agent 已完成，回复请在窗口查看")),
            Some(Err(_)) => (ToolStatus::Failed, Err("Agent 请求失败，详情请在窗口查看")),
            None => (
                ToolStatus::Stopped,
                Err("本地已停止跟随，宿主取消与队列清理以独立回执为准"),
            ),
        };
        call.finish_job(request, status, message);
        if let Some(id) = call.desktop.finish_request(request) {
            call.line.answer(&id, "ask_agent", message, Some(status), None, None);
        }
    }
}
