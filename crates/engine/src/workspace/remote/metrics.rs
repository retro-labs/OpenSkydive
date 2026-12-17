// SPDX-License-Identifier: GPL-3.0-only

use crate::LiveStats;
use std::collections::VecDeque;
use tokio::time::Instant;

#[derive(Default)]
pub(super) struct Metrics {
    pub counters: LiveStats,
    captures: VecDeque<u64>,
    actions: VecDeque<u64>,
    pub started: Option<Instant>,
}

fn record(series: &mut VecDeque<u64>, since: Instant) -> u64 {
    if series.len() >= 64 {
        series.pop_front();
    }
    series.push_back(since.elapsed().as_millis() as u64);
    let mut samples: Vec<_> = series.iter().copied().collect();
    samples.sort_unstable();
    samples[(samples.len() * 95).div_ceil(100) - 1]
}

impl Metrics {
    pub(super) fn capture(&mut self, since: Instant) {
        self.counters.captures += 1;
        self.counters.capture_p95_ms = record(&mut self.captures, since);
    }
    pub(super) fn terminal(&mut self) {
        if let Some(since) = self.started.take() {
            self.counters.steps += 1;
            self.counters.step_p95_ms = record(&mut self.actions, since);
        }
    }
}
