// SPDX-License-Identifier: GPL-3.0-only

//! A selection is a desired end state, never a list of blind toggles.
use crate::Failure;

#[derive(Debug, Clone)]
pub struct Choice {
    pub id: String,
    pub name: String,
    pub checked: bool,
}

#[derive(Debug)]
pub struct SelectionPlan {
    steps: Vec<Choice>,
    done: usize,
    heading: Option<String>,
}

impl SelectionPlan {
    pub fn new(task: &str, ids: &[String], choices: &[Choice], headings: &[String]) -> Result<Self, Failure> {
        if task.trim().is_empty() || !(1..=8).contains(&ids.len()) {
            return Err("请先说明要勾选的 1 至 8 项".into());
        }
        let mut steps = Vec::new();
        for (i, id) in ids.iter().enumerate() {
            let item = choices
                .iter()
                .find(|c| &c.id == id)
                .ok_or("目标不唯一或无法核验勾选状态")?;
            if ids[..i].contains(id)
                || item.name.is_empty()
                || choices.iter().filter(|c| c.name == item.name).count() != 1
            {
                return Err("计划包含重复或同名目标".into());
            }
            steps.push(item.clone());
        }
        // A visual reference must be backed by independent static text in the same window.
        // Model transcriptions, editable values and checkbox labels are never evidence.
        let mut mentioned = Vec::new();
        for clause in task.split(['，', '。', '；', ',', '.', ';', '\n']) {
            let negative = [
                "不要",
                "别选",
                "不选",
                "排除",
                "取消",
                "跳过",
                "不要选",
                "except ",
                "not ",
                "skip ",
            ]
            .iter()
            .any(|marker| clause.to_lowercase().contains(marker));
            let mut found = choices
                .iter()
                .filter_map(|c| clause.find(&c.name).map(|at| (at, c)))
                .collect::<Vec<_>>();
            found.sort_by_key(|(at, _)| *at);
            for (_, item) in found {
                if negative && ids.contains(&item.id) {
                    return Err("计划包含用户排除的目标".into());
                }
                if !negative && !mentioned.contains(&item.id) {
                    mentioned.push(item.id.clone());
                }
            }
        }
        let heading = if mentioned.is_empty()
            && ids.len() == 1
            && (task.contains("推荐") || task.to_lowercase().contains("recommend"))
        {
            let mut matches = headings
                .iter()
                .filter(|h| h.contains("推荐") || h.to_lowercase().contains("recommend"));
            let line = matches.next().ok_or("未找到可独立核验的推荐标题")?;
            if matches.next().is_some()
                || !line.contains(&steps[0].name)
                || choices.iter().filter(|c| line.contains(&c.name)).count() != 1
            {
                return Err("推荐标题不唯一或与目标不符".into());
            }
            Some(line.clone())
        } else {
            if mentioned != ids {
                return Err("请按用户原话核对目标名称、数量和顺序".into());
            }
            None
        };
        let mut plan = Self {
            steps,
            heading,
            done: 0,
        };
        plan.skip_checked();
        Ok(plan)
    }

    fn skip_checked(&mut self) {
        while self.steps.get(self.done).is_some_and(|s| s.checked) {
            self.done += 1;
        }
    }
    pub fn next_choice(&self) -> Option<&Choice> {
        self.steps.get(self.done)
    }
    pub fn remaining(&self) -> impl Iterator<Item = &str> {
        self.steps[self.done..]
            .iter()
            .filter(|c| !c.checked)
            .map(|c| c.id.as_str())
    }
    pub fn summary(&self) -> String {
        format!(
            "已核验 {}/{} · {}",
            self.done,
            self.steps.len(),
            self.steps
                .iter()
                .map(|s| s.name.as_str())
                .collect::<Vec<_>>()
                .join(" → ")
        )
    }
    pub fn verify(&self, choices: &[Choice], headings: &[String], after: bool) -> bool {
        self.heading.as_ref().is_none_or(|h| headings.contains(h))
            && self.steps.iter().enumerate().all(|(i, step)| {
                let expected = step.checked || i < self.done || (after && i == self.done);
                choices
                    .iter()
                    .any(|c| c.id == step.id && c.name == step.name && c.checked == expected)
            })
    }
    pub fn advance(&mut self, choices: &[Choice], headings: &[String]) -> Result<(), Failure> {
        if self.next_choice().is_none() || !self.verify(choices, headings, true) {
            return Err("未核验到预期勾选结果或目标已变化，计划已停止".into());
        }
        self.done += 1;
        self.skip_checked();
        Ok(())
    }
}
