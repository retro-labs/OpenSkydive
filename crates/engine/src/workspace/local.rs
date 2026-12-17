// SPDX-License-Identifier: GPL-3.0-only

//! A read is explicit. Only the snapshot's original targets can be approved;
//! neither their labels nor the local command line enter an Agent request.

mod scroll;
mod voice;

use std::time::Duration;

use openskydive_core::{DesktopAction, DesktopIntent, Failure};
use openskydive_platform::{Control, Editor, Point, WindowTree};
use tokio::task::{AbortHandle, spawn_blocking};
use tokio::time::{Instant, sleep};

use super::{Mode, Msg, PICK_DELAY, TARGET_LIFETIME, Workspace, abort};
use crate::controls::{ControlsView, LocalCommand, Query};

pub(crate) enum Event {
    Read(u64),
    Ready(u64, Result<WindowTree, Failure>),
    Motion(u64, Result<Point, Failure>),
    Expired(u64),
    Quiet(u64),
    Checked(DesktopIntent, Result<CheckedEdit, Failure>),
    Scroll(scroll::Event),
}

/// The checked value stays out of View, transcripts, annotations and connector requests.
pub(crate) struct CheckedEdit {
    editor: Box<dyn Editor>,
    before: String,
}

pub(super) struct Panel {
    pub view: ControlsView,
    controls: Vec<Control>,
    expires: Instant,
    tracking: Option<AbortHandle>,
    motion: u64,
    speech: voice::Speech,
    run: Option<scroll::Run>,
    prepared: Option<CheckedEdit>,
}

impl Drop for Panel {
    fn drop(&mut self) {
        abort(&mut self.tracking);
    }
}

impl Panel {
    fn new(revision: u64) -> Self {
        Self {
            view: ControlsView {
                revision,
                scanning: false,
                following: false,
                transcript: String::new(),
                partial: false,
                scrolling: false,
                title: String::new(),
                total: 0,
                rows: Default::default(),
                selected: None,
                query: String::new(),
                truncated: false,
                action: DesktopAction::Highlight,
            },
            expires: Instant::now() + TARGET_LIFETIME,
            controls: Vec::new(),
            tracking: None,
            motion: 0,
            speech: voice::Speech::default(),
            run: None,
            prepared: None,
        }
    }

    fn at(&self, point: Point) -> Option<usize> {
        // Prefer an inner control over its enclosing scroll area.
        self.view
            .rows
            .iter()
            .filter(|row| {
                let b = self.controls[row.number - 1].bounds;
                point.x >= b.x && point.y >= b.y && point.x < b.x + b.width && point.y < b.y + b.height
            })
            .max_by_key(|row| row.depth)
            .map(|row| row.number)
    }

    fn stop_following(&mut self) {
        abort(&mut self.tracking);
        self.view.following = false;
        self.motion = 0;
    }
}

impl Workspace {
    pub(super) fn reset_local(&mut self, notice: &str) {
        if self.mode() == Some(Mode::Controls) {
            self.stop_voice();
        }
        self.clear_target();
        self.local = Some(Panel::new(self.tag()));
        self.status = notice.into();
    }

    pub(super) fn local_command(&mut self, command: LocalCommand) {
        use LocalCommand::*;
        if matches!(command, Open | Scan | Delay) {
            if self.active().is_some()
                || self.busy
                || self.connecting
                || self.performing.is_some()
                || self.mode().is_some_and(|mode| mode != Mode::Controls)
                || (self.local.is_none() && self.gate.pending().is_some())
            {
                self.status = "请先结束当前任务、听写或待审操作".into();
                self.shell.reveal();
                return;
            }
            if self.local.as_ref().is_some_and(|p| p.view.scanning) {
                return;
            }
            self.reset_local("把鼠标移到另一个窗口，按快捷键读取控件");
            if matches!(command, Open) {
                return;
            }
            let panel = self.local.as_mut().unwrap();
            panel.view.scanning = true;
            let revision = panel.view.revision;
            if matches!(command, Delay) {
                self.status = "请在 3 秒内把鼠标移到目标窗口…".into();
                self.spawn(async move {
                    sleep(PICK_DELAY).await;
                    Msg::Local(Event::Read(revision))
                });
            } else {
                self.read_window(revision);
            }
            return;
        }
        let Some(panel) = &mut self.local else { return };
        if command == Close {
            self.stop_voice();
            self.local = None;
            self.clear_target();
            self.status = "已退出本机操控".into();
            return;
        }
        if let Listen { revision, enabled } = command {
            if revision == panel.view.revision {
                self.listen_local(enabled);
            }
            return;
        }
        if panel.controls.is_empty() || panel.run.is_some() {
            return;
        }
        if Instant::now() >= panel.expires {
            self.reset_local("窗口信息已过期，请重新读取");
            return;
        }
        let current = panel.view.revision;
        match command {
            Search { revision, text } if revision == current => {
                // An edit takes over from the microphone, including in-flight hypotheses.
                if self.mode() == Some(Mode::Controls) {
                    self.stop_voice();
                }
                self.search_local(text, None);
            }
            _ if panel.view.partial => {}
            Continuous { revision, intent } if revision == current => self.start_scroll(intent),
            Select { revision, number } if revision == current => {
                if panel.view.rows.iter().any(|row| row.number == number) {
                    panel.speech.supersede();
                    panel.stop_following();
                    panel.prepared = None;
                    self.gate.stop();
                    self.select_row(Some(number));
                }
            }
            Follow { revision, enabled } if revision == current => {
                panel.speech.supersede();
                panel.prepared = None;
                self.gate.stop();
                panel.stop_following();
                if enabled {
                    self.follow_local();
                } else {
                    self.status = "已停止跟随指针".into();
                }
            }
            Preview {
                revision,
                number,
                query,
            } if revision == current
                && panel.view.query == query
                && panel.view.selected == Some(number)
                && !panel.view.following
                && self.gate.pending().is_none() =>
            {
                panel.speech.supersede();
                self.review_local(number);
            }
            _ => {}
        }
    }

    fn search_local(&mut self, text: String, preferred: Option<usize>) {
        let panel = self.local.as_mut().unwrap();
        panel.stop_following();
        panel.prepared = None;
        self.gate.stop();
        let query = Query::resolve(&text, &panel.controls);
        // Growing dictation changes the insertion, not the set of editable controls.
        if panel.view.action != query.action
            || Query::resolve(&panel.view.query, &panel.controls).selector != query.selector
        {
            panel.view.rows = query.matches(&panel.controls);
        }
        panel.view.action = query.action;
        panel.view.query = text;
        let rows = &panel.view.rows;
        let choice = preferred.filter(|&id| rows.iter().any(|row| row.number == id));
        if let Some(id) = choice.or_else(|| (rows.len() == 1).then(|| rows[0].number)) {
            if panel.view.selected != Some(id) {
                self.select_row(Some(id));
            } else {
                self.status = format!("已选 #{id}，仅预览，不会移动真实鼠标");
            }
        } else {
            panel.view.selected = None;
            self.status = if rows.is_empty() {
                match panel.view.action {
                    DesktopAction::ScrollUp | DesktopAction::ScrollDown => {
                        "没有可沿该方向滚动的区域，请重新读取目标窗口"
                    }
                    DesktopAction::Replace => "找不到可替换的输入框，请检查名称或选择单行输入框",
                    _ => "没有符合条件的控件，试试名称、角色或 #编号",
                }
            } else {
                "用上下键或点击列表选择目标"
            }
            .into();
            self.dismiss();
        }
    }

    fn review_local(&mut self, number: usize) {
        let panel = self.local.as_ref().unwrap();
        let parsed = Query::resolve(&panel.view.query, &panel.controls);
        if parsed.action == DesktopAction::Highlight {
            self.select_row(Some(number));
            return;
        }
        let control = &panel.controls[number - 1];
        let mut intent = DesktopIntent::new(uuid::Uuid::new_v4().to_string(), parsed.action);
        intent.text = parsed.text.map(str::to_owned);
        intent.expected = parsed.expected.map(str::to_owned);
        if !control.actions.contains(&intent.action) || !intent.valid() {
            self.status = if parsed.action == DesktopAction::Replace {
                "请检查输入框和替换内容（单行，最多 500 字）"
            } else {
                "请检查控件能力和输入内容（1–500 字）"
            }
            .into();
            return;
        }
        self.gate.bind(&intent.target);
        self.gate.enable_input(true);
        if intent.action == DesktopAction::Replace {
            let Some(editor) = control.target.editor() else {
                self.gate.stop();
                self.status = "此输入框不支持替换内容".into();
                return;
            };
            self.status = "正在核对输入框，尚未改写…".into();
            let check = spawn_blocking(move || {
                let before = editor.value()?;
                if before.chars().count() > 500 || before.contains(['\r', '\n']) {
                    return Err("仅支持 500 字以内的单行输入框".into());
                }
                Ok(CheckedEdit { editor, before })
            });
            self.spawn(async move {
                Msg::Local(Event::Checked(
                    intent,
                    check.await.unwrap_or_else(|_| Err("核对输入框失败".into())),
                ))
            });
            return;
        }
        if self.gate.propose(&intent) {
            self.status = if self.mode() == Some(Mode::Controls)
                && matches!(parsed.action, DesktopAction::ScrollUp | DesktopAction::ScrollDown)
            {
                format!("请核对 #{number}，可单次滚动或授权连续滚动")
            } else {
                format!("请核对 #{number} 的操作，确认后只执行一次")
            };
        }
    }

    fn read_window(&mut self, revision: u64) {
        let pointer = self.platform.pointer.clone();
        let permissions = self.platform.permissions.clone();
        let at = pointer.position();
        self.status = "正在读取指针所在窗口…".into();
        let read = spawn_blocking(move || {
            let at = at?;
            if !permissions.accessibility(false) {
                return Err("请在设置中检查辅助功能权限，授权后重新读取".into());
            }
            pointer.window(at)
        });
        self.spawn(async move {
            let result = read.await.unwrap_or_else(|_| Err("读取窗口失败".into()));
            Msg::Local(Event::Ready(revision, result))
        });
    }

    pub(super) fn local_event(&mut self, event: Event) {
        let Some(panel) = &mut self.local else { return };
        let current = panel.view.revision;
        match event {
            Event::Read(revision) if revision == current => self.read_window(revision),
            Event::Ready(revision, result) if revision == current => {
                panel.view.scanning = false;
                match result {
                    Ok(tree) => {
                        panel.view.title = tree.title;
                        panel.view.truncated = tree.truncated;
                        panel.controls = tree.controls;
                        panel.view.total = panel.controls.len();
                        panel.view.rows = Query::parse("").matches(&panel.controls);
                        self.status = if panel.controls.is_empty() {
                            "窗口没有提供可见控件，请换一个窗口重试"
                        } else {
                            "仅本机读取，90 秒有效。窗口变化后请重新读取"
                        }
                        .into();
                        panel.expires = Instant::now() + TARGET_LIFETIME;
                        let expires = panel.expires;
                        self.spawn(async move {
                            tokio::time::sleep_until(expires).await;
                            Msg::Local(Event::Expired(revision))
                        });
                    }
                    Err(failure) => self.status = failure.0,
                }
                self.shell.reveal();
            }
            // Every new preview has a fresh gate identity. Revisions, speech,
            // rejection and stop all revoke it before a slow field read can return.
            Event::Checked(intent, result) if self.gate.target() == Some(intent.target.as_str()) => {
                if Instant::now() >= panel.expires {
                    self.reset_local("窗口信息已过期，请重新读取");
                    return;
                }
                let checked = match result {
                    Ok(edit) => edit,
                    Err(failure) => {
                        self.gate.stop();
                        self.status = failure.0;
                        return;
                    }
                };
                if intent.expected.as_ref().is_some_and(|old| old != &checked.before) {
                    self.gate.stop();
                    self.status = "输入框全文与指定的原文不同，未修改。请核对原文或指定输入框名称".into();
                } else if intent.text.as_deref() == Some(checked.before.as_str()) {
                    self.gate.stop();
                    self.status = "输入框已是目标内容，无需修改".into();
                } else if self.gate.propose(&intent) {
                    panel.prepared = Some(checked);
                    self.status = "这会改写整个输入框。请核对目标和内容，确认后只执行一次".into();
                }
            }
            Event::Expired(revision) if revision == current => self.reset_local("窗口信息已过期，请重新读取"),
            Event::Quiet(tag) if tag == panel.speech.timer => self.settle_local(),
            Event::Scroll(event) => self.scroll_event(event),
            Event::Motion(tag, result) if tag == panel.motion && panel.view.following => match result {
                Ok(point) => {
                    let next = panel.at(point);
                    if next != panel.view.selected {
                        self.select_row(next);
                    }
                }
                Err(failure) => {
                    panel.stop_following();
                    self.select_row(None);
                    self.status = failure.0;
                }
            },
            _ => {}
        }
    }

    fn follow_local(&mut self) {
        let tag = self.tag();
        let pointer = self.platform.pointer.clone();
        let tx = self.tx.clone();
        let panel = self.local.as_mut().unwrap();
        panel.view.following = true;
        panel.motion = tag;
        panel.tracking = Some(
            tokio::spawn(async move {
                let mut last = None;
                loop {
                    let position = pointer.position();
                    if last.as_ref() != position.as_ref().ok() || position.is_err() {
                        last = position.as_ref().ok().copied();
                        let Some(tx) = tx.upgrade() else { return };
                        if tx.send(Msg::Local(Event::Motion(tag, position))).is_err() || last.is_none() {
                            return;
                        }
                    }
                    sleep(Duration::from_millis(50)).await;
                }
            })
            .abort_handle(),
        );
        self.select_row(None);
    }

    pub(super) fn pin_local(&mut self) {
        let panel = self.local.as_mut().unwrap();
        if panel.controls.is_empty() || panel.view.partial || panel.run.is_some() {
            return;
        }
        panel.speech.supersede();
        let number = self.platform.pointer.position().ok().and_then(|p| panel.at(p));
        panel.stop_following();
        panel.prepared = None;
        self.gate.stop();
        self.select_row(number);
    }

    fn select_row(&mut self, number: Option<usize>) {
        let panel = self.local.as_mut().unwrap();
        panel.view.selected = number;
        self.status = if panel.view.following {
            format!("正在跟随指针，按 {} 固定目标", self.keys.pick)
        } else if let Some(id) = number {
            format!("已选 #{}，仅预览，不会移动真实鼠标", id)
        } else {
            "指针不在匹配的控件内".into()
        };
        if let Some(id) = number {
            let c = &panel.controls[id - 1];
            let label = format!("#{id}  {} {}", c.role, c.name);
            self.shell.highlight(c.bounds, &label);
            // Remain visible through review, until deselection, invalidation or stop.
            self.annotation_tag = self.tag();
        } else {
            self.dismiss();
        }
    }

    pub(super) fn reject_local(&mut self) {
        if self.gate.target().is_none() {
            return;
        }
        let panel = self.local.as_mut().unwrap();
        panel.speech.supersede();
        panel.prepared = None;
        self.gate.stop();
        self.status = "已取消预览，未执行".into();
    }

    pub(super) fn confirm_local(&mut self, intent: DesktopIntent) {
        let panel = self.local.as_mut().unwrap();
        if panel.view.partial || panel.run.is_some() {
            return;
        }
        let Some(number) = panel.view.selected else { return };
        if Instant::now() >= panel.expires {
            self.reset_local("窗口信息已过期，请重新读取");
            return;
        }
        if !self.gate.consume(&intent) {
            return;
        }
        if intent.action == DesktopAction::Replace {
            let Some(edit) = panel.prepared.take() else { return };
            let Some(text) = intent.text else { return };
            self.reset_local("");
            self.dispatch(move |permit| edit.editor.replace(&edit.before, &text, permit));
        } else {
            let control = panel.controls.swap_remove(number - 1);
            self.reset_local("");
            self.perform(control.target, intent);
        }
    }
}
