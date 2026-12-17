// SPDX-License-Identifier: GPL-3.0-only

//! One background request per bound Agent, concurrent with display and voice tools.
//! Keep only this call's latest status and the already redacted, bounded reply.

use super::{Call, Msg, Refusal, Workspace};
use crate::{Client, Revision};
use openskydive_core::{Failure, RequestId, ToolStatus};

#[derive(Default)]
pub(super) struct Jobs {
    current: Option<Job>,
    update: Option<String>,
}
struct Job {
    id: String,
    request: RequestId,
    status: ToolStatus,
    message: Result<String, String>,
    waiter: Option<String>,
}
impl Jobs {
    pub(super) fn summary(&self) -> Option<String> {
        let job = self.current.as_ref()?;
        let state = match job.status {
            ToolStatus::Running => "运行中",
            ToolStatus::Completed => "已完成",
            ToolStatus::Stopped => "本地已停止",
            _ => "失败",
        };
        Some(format!("Agent {state}"))
    }
    pub(super) fn active(&self) -> Option<&str> {
        self.current
            .as_ref()
            .filter(|j| j.status == ToolStatus::Running)
            .map(|j| j.id.as_str())
    }
    pub(super) fn forget(&mut self, id: &str) {
        if let Some(job) = &mut self.current {
            job.waiter.take_if(|w| w == id);
        }
        self.update.take_if(|u| u == id);
    }
}

impl Call {
    pub(super) fn background(&mut self, id: String, request: RequestId, tool: &str) {
        self.line
            .answer(tool, "ask_agent", Ok(&id), Some(ToolStatus::Running), None, None);
        self.jobs.current = Some(Job {
            id,
            request,
            status: ToolStatus::Running,
            message: Ok("Agent 正在处理".into()),
            waiter: None,
        });
    }
    pub(super) fn job_status(&mut self, id: &str, tool: &str, wait: bool) -> Result<(), Refusal> {
        let job = self
            .jobs
            .current
            .as_mut()
            .filter(|j| j.id == id)
            .ok_or("没有该任务，请核对当前通话的任务编号")?;
        if wait && job.status == ToolStatus::Running {
            if job.waiter.is_some() {
                return Err("已在等待该任务".into());
            }
            job.waiter = Some(tool.into());
        } else {
            self.line.answer(
                tool,
                "agent_status",
                job.message.as_deref().map_err(String::as_str),
                Some(job.status),
                None,
                None,
            );
        }
        Ok(())
    }
    pub(super) fn finish_job(&mut self, request: RequestId, status: ToolStatus, message: Result<&str, &str>) {
        if let Some(job) = self
            .jobs
            .current
            .as_mut()
            .filter(|j| j.request == request && j.status == ToolStatus::Running)
        {
            job.status = status;
            job.message = message.map(str::to_owned).map_err(str::to_owned);
            if let Some(waiter) = job.waiter.take() {
                self.line
                    .answer(&waiter, "agent_status", message, Some(status), None, None);
            }
            if let Some(update) = self.jobs.update.take() {
                self.line.answer(
                    &update,
                    "update_agent",
                    Err("原任务已结束"),
                    Some(ToolStatus::Stale),
                    None,
                    None,
                );
            }
        }
    }
}

impl Workspace {
    pub(super) fn update_job(&mut self, tool: &str, job: &str, mode: Revision, text: &str) -> Result<(), Refusal> {
        let Some(link) = &self.link else {
            return Err("尚未连接 Agent".into());
        };
        if self.client != Client::Live || text.trim().is_empty() {
            return Err("只有 DSH 原会话支持改口和排队，请提供任务内容".into());
        }
        let c = self.call.as_mut().unwrap();
        if c.jobs.active() != Some(job) || c.jobs.update.is_some() {
            return Err("任务已变化或仍在等待回执".into());
        }
        c.jobs.update = Some(tool.into());
        let result = self.connector.revise(&link.key, mode, text);
        let tag = self.voice_tag;
        let id = tool.to_owned();
        self.spawn(async move {
            Msg::AgentUpdated {
                tag,
                id,
                result: result.await,
            }
        });
        Ok(())
    }
    pub(in crate::workspace) fn job_updated(&mut self, tag: u64, id: &str, result: Result<Option<String>, Failure>) {
        let Some(c) = self
            .call
            .as_mut()
            .filter(|c| tag == self.voice_tag && c.jobs.update.as_deref() == Some(id))
        else {
            return;
        };
        c.jobs.update = None;
        let (message, status) = match &result {
            Ok(Some(_)) => (Ok("已收到宿主回执，请在窗口核对"), ToolStatus::Accepted),
            Ok(None) => (Ok("已发送，宿主未提供回执"), ToolStatus::Accepted),
            Err(_) => (Err("宿主未接受请求"), ToolStatus::Failed),
        };
        self.status = match result {
            Ok(Some(s)) => s,
            Err(f) => f.0,
            _ => "已发送，宿主未提供回执".into(),
        };
        c.line.answer(id, "update_agent", message, Some(status), None, None);
    }
}
