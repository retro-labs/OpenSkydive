// SPDX-License-Identifier: GPL-3.0-only

use super::{Call, Refusal, Step, Tool, Wish, Workspace};
use openskydive_core::{SelectionPlan, ToolStatus};
use serde_json::json;

pub(super) fn tool() -> Tool {
    Tool {
        name: "select",
        description: "按用户要求一次提交有序复选框编号，最多 8 项。已选项会跳过，等待最终核验。",
        parameters: Some(json!({"type":"object", "properties": {
            "observation":{"type":"string"}, "controls":{"type":"array","items":{"type":"string"},"minItems":1,"maxItems":8}
        }, "required":["observation", "controls"]})),
    }
}

pub(in crate::workspace) struct Run {
    pub id: String,
    pub anchor: Option<openskydive_platform::Point>,
    pub waiting: Option<u64>,
    pub interrupted: bool,
    retries: u8,
    pub plan: SelectionPlan,
}

impl Call {
    pub(super) fn end_plan(&mut self, status: ToolStatus, reason: &str, reply: bool) {
        let Some(run) = self.plan.take() else { return };
        self.revoke();
        self.scene.reset_base();
        if reply {
            let result = if status == ToolStatus::Completed {
                Ok(reason)
            } else {
                Err(reason)
            };
            self.line.answer(
                &run.id,
                "select",
                result,
                Some(status),
                self.desktop.observation(),
                None,
            );
        }
    }
}

impl Workspace {
    pub(super) fn select(
        &mut self,
        id: &str,
        observation: String,
        ids: Vec<String>,
    ) -> Result<Option<String>, Refusal> {
        if !self.remote.as_ref().is_some_and(|a| a.acts && a.share_controls)
            || self.gate.pending().is_some()
            || self.performing.is_some()
        {
            return Err("请先开启控件共享和操作提议，并完成待审操作".into());
        }
        self.spot(&observation, 0., 0.)?;
        let call = self.call.as_mut().unwrap();
        if call.speaking || !call.scene.published(&observation) || call.plan.is_some() {
            return Err(Refusal::Stale);
        }
        let plan = SelectionPlan::new(&call.task, &ids, &call.scene.checkboxes(), &call.scene.headings)?;
        call.revoke();
        call.task.clear();
        call.plan = Some(Run {
            retries: 0,
            waiting: None,
            anchor: None,
            interrupted: false,
            id: id.to_owned(),
            plan,
        });
        self.continue_plan(false);
        Ok(None)
    }

    pub(in crate::workspace) fn next_plan(&mut self, tag: u64) {
        let Some(call) = &mut self.call else { return };
        let Some(run) = call.plan.as_mut().filter(|r| r.waiting == Some(tag)) else {
            return;
        };
        run.waiting = None;
        let id = run.id.clone();
        let refresh = if run.retries > 0 {
            super::Refresh::Plan(id)
        } else {
            super::Refresh::Preflight(id)
        };
        self.start_look(Some(refresh));
    }

    fn schedule_plan(&mut self, ms: u64) {
        let tag = self.tag();
        self.call.as_mut().unwrap().plan.as_mut().unwrap().waiting = Some(tag);
        self.spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(ms)).await;
            super::Msg::NextPlan(tag)
        });
    }

    pub(super) fn continue_plan(&mut self, after: bool) {
        let Some(call) = &mut self.call else { return };
        let Some(run) = &mut call.plan else { return };
        if after {
            let choices = call.scene.checkboxes();
            // Chrome can publish the old AX value briefly after AXPress. Only retry reads
            // while every original element and its previous value are still present.
            if run.retries < 3 && run.plan.verify(&choices, &call.scene.headings, false) {
                run.retries += 1;
                self.schedule_plan(120);
                return;
            }
            run.retries = 0;
            call.metrics.terminal();
            if let Err(reason) = run.plan.advance(&choices, &call.scene.headings) {
                call.end_plan(ToolStatus::Failed, &reason.0, true);
                self.status = reason.0;
                return;
            }
        }
        let summary = run.plan.summary();
        let Some(next) = run.plan.next_choice() else {
            call.end_plan(ToolStatus::Completed, &summary, true);
            self.status = summary;
            return;
        };
        if after {
            // Publish progress and leave time for speech or takeover before another handoff.
            self.status = summary;
            self.schedule_plan(350);
            return;
        }
        if !run.plan.verify(&call.scene.checkboxes(), &call.scene.headings, false) {
            self.status = "操作前复核失败，窗口或勾选状态已变化".into();
            call.end_plan(ToolStatus::Stale, &self.status, true);
            return;
        }
        let observation = call.desktop.observation().unwrap().to_owned();
        let id = run.id.clone();
        let ask = Wish::Propose {
            observation: observation.clone(),
            control: Some(next.id.clone()),
            x: None,
            y: None,
            action: Step::Click,
            text: None,
            label: next.name.clone(),
        };
        // Intermediate observations are private. The next external baseline will be full.
        if !call.scene.published(&observation) {
            call.scene.publish(&observation);
        }
        if self.fulfil(&id, ask).is_err() {
            self.status = "计划目标失效，请重新观察".into();
            self.call
                .as_mut()
                .unwrap()
                .end_plan(ToolStatus::Stale, &self.status, true);
        }
    }
}
