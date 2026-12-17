// SPDX-License-Identifier: GPL-3.0-only

//! State from the most recent bounded AX scan. Desktop targets never cross the connector.
//! Only a tool response advances the model's baseline, never an intervening timer scan.

use openskydive_core::{DesktopAction, Failure};
use openskydive_platform::{Point, Rect, Screen, Target, WindowTree};

use super::{SCALE, clip};
use crate::{ControlDelta, LiveControl};

const MAX_CONTROLS: usize = 48;

struct Slot {
    data: LiveControl,
    bounds: Rect,
    selection: bool,
    checked: Option<bool>,
    target: Option<Box<dyn Target>>,
}

#[derive(Default)]
pub(super) struct Scene {
    serial: u64,
    scope: Option<u64>,
    pub(super) title: String,
    nodes: Vec<Slot>,
    pub(super) headings: Vec<String>,
    pub(super) partial: bool,
    last: Option<(String, Vec<LiveControl>)>,
}

impl Scene {
    pub(super) fn clear(&mut self) {
        *self = Self {
            serial: self.serial,
            ..Self::default()
        };
    }

    pub(super) fn reset_base(&mut self) {
        self.last = None;
    }

    pub(super) fn scope(&self) -> Option<u64> {
        self.scope
    }

    pub(super) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn update(&mut self, screen: Screen, scan: Option<WindowTree>, pinned: bool) -> bool {
        let Some(tree) = scan.filter(|t| t.scope.is_some()) else {
            let changed = self.scope.is_some();
            self.clear();
            return changed;
        };
        let moved = self.scope != tree.scope || self.title != tree.title;
        if moved {
            self.clear();
        }
        self.scope = tree.scope;
        self.title = tree.title;
        let mut partial = tree.truncated;
        let mut nodes = Vec::new();
        let area = screen.area;
        self.headings.clear();
        for control in tree.controls {
            if control.role == "文本" && !control.name.is_empty() {
                self.headings.push(control.name.clone());
            }
            let actions: Vec<_> = control
                .actions
                .into_iter()
                .filter(|action| matches!(action, DesktopAction::Click | DesktopAction::Type))
                .collect();
            if actions.is_empty() {
                continue;
            }
            let Point { x, y } = control.target.point();
            if !(area.x..area.x + area.width).contains(&x) || !(area.y..area.y + area.height).contains(&y) {
                continue;
            }
            if nodes.len() == MAX_CONTROLS {
                partial = true;
                break;
            }
            let mut data = LiveControl {
                id: String::new(),
                name: clip(&control.name, 60),
                role: clip(&control.role, 32),
                x: ((x - area.x) * SCALE / area.width).round() as u16,
                y: ((y - area.y) * SCALE / area.height).round() as u16,
                actions,
            };
            // A moved, renamed or repurposed element earns a new ID. Never reuse an ID by row number.
            let same = |slot: &&Slot| {
                slot.data.name == data.name
                    && slot.data.role == data.role
                    && slot.bounds == control.bounds
                    && slot.data.actions == data.actions
                    && slot.selection == control.selection
            };
            let retained = self
                .nodes
                .iter()
                .find(same)
                .filter(|old| !nodes.iter().any(|n: &Slot| n.data.id == old.data.id));
            data.id = retained.map(|n| n.data.id.clone()).unwrap_or_else(|| {
                self.serial += 1;
                format!("c{}", self.serial)
            });
            nodes.push(Slot {
                data,
                bounds: control.bounds,
                selection: control.selection,
                checked: control.checked,
                target: Some(control.target),
            });
        }
        // A grant follows the original native elements. Identical labels at the same
        // coordinates cannot substitute newly created controls in an approved sequence.
        if pinned && !moved {
            for node in &mut nodes {
                if let Some(old) = self.nodes.iter_mut().find(|old| old.data.id == node.data.id)
                    && let Some(target) = old.target.take()
                {
                    node.target = Some(target);
                }
            }
        }
        let changed =
            moved || partial != self.partial || self.nodes.iter().map(|n| &n.data).ne(nodes.iter().map(|n| &n.data));
        self.partial = partial;
        self.nodes = nodes;
        changed
    }

    pub(super) fn publish(&mut self, observation: &str) -> Option<ControlDelta> {
        self.scope?;
        let current: Vec<_> = self.nodes.iter().map(|n| n.data.clone()).collect();
        let (base, before) = self
            .last
            .take()
            .map(|(id, nodes)| (Some(id), nodes))
            .unwrap_or_default();
        let upsert = current.iter().filter(|n| !before.contains(n)).cloned().collect();
        let removed = before
            .into_iter()
            .filter(|old| !current.iter().any(|n| n.id == old.id))
            .map(|old| old.id)
            .collect();
        self.last = Some((observation.into(), current));
        Some(ControlDelta {
            base,
            partial: self.partial,
            upsert,
            removed,
        })
    }

    pub(super) fn take(
        &mut self,
        observation: &str,
        id: &str,
        action: DesktopAction,
    ) -> Result<Box<dyn Target>, Failure> {
        if self.last.as_ref().is_none_or(|(obs, _)| obs != observation) {
            return Err("请先用 observe 获取控件列表".into());
        }
        self.nodes
            .iter_mut()
            .find(|n| n.data.id == id && n.data.actions.contains(&action))
            .and_then(|n| n.target.take())
            .ok_or_else(|| "控件已失效或不支持此动作，请重新观察".into())
    }

    pub(super) fn checkboxes(&self) -> Vec<openskydive_core::Choice> {
        let ids = self.choices();
        self.nodes
            .iter()
            .filter(|n| ids.contains(&n.data.id))
            .filter_map(|n| {
                Some(openskydive_core::Choice {
                    id: n.data.id.clone(),
                    name: n.data.name.clone(),
                    checked: n.checked?,
                })
            })
            .collect()
    }

    pub(super) fn published(&self, observation: &str) -> bool {
        self.last.as_ref().is_some_and(|(obs, _)| obs == observation)
    }
    pub(super) fn choices(&self) -> Vec<String> {
        if self.partial {
            return Vec::new();
        }
        self.nodes
            .iter()
            .filter(|n| {
                n.selection
                    && !n.data.name.is_empty()
                    && n.data.actions.contains(&DesktopAction::Click)
                    && self
                        .nodes
                        .iter()
                        .filter(|other| other.data.name == n.data.name && other.data.role == n.data.role)
                        .count()
                        == 1
            })
            .map(|n| n.data.id.clone())
            .collect()
    }
}
