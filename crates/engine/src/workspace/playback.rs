// SPDX-License-Identifier: GPL-3.0-only

//! Native playout belongs to one Comni call. Only numeric diagnostics go to the trace.
//! The connector's text turn ends before its last synthesized samples can arrive.

use std::time::Duration;

use openskydive_core::Failure;
use openskydive_platform::{Playback, PlaybackStats};
use tokio::time::Instant;

use super::{Trace, note};
use crate::Line;

pub(super) const PERIOD: Duration = Duration::from_millis(100);

pub(super) struct Playout {
    output: Box<dyn Playback>,
    since: Instant,
    next_text: bool,
    next_audio: bool,
    interrupted: bool,
    last_voice_end: Option<Instant>,
    first_piece: Option<Instant>,
    samples: usize,
    suppressed: usize,
    previous: PlaybackStats,
}

impl Playout {
    pub fn new(output: Box<dyn Playback>) -> Self {
        Self {
            output,
            since: Instant::now(),
            next_text: true,
            next_audio: true,
            interrupted: false,
            last_voice_end: None,
            first_piece: None,
            samples: 0,
            suppressed: 0,
            previous: PlaybackStats::default(),
        }
    }

    fn latency(&self, trace: &mut Option<Trace>, kind: &str) {
        if let Some(end) = self.last_voice_end {
            note(trace, format_args!("audio {kind}_ms={}", end.elapsed().as_millis()));
        }
    }

    pub fn reply(&mut self, trace: &mut Option<Trace>) {
        if self.next_text {
            self.next_text = false;
            self.next_audio = true;
            self.interrupted = false;
            self.samples = 0;
            self.first_piece = None;
            self.latency(trace, "first_text");
        }
    }

    pub fn turn_ended(&mut self) {
        // Do not stop the device, or even mark the next PCM as a new turn yet. A late
        // audio_only packet still belongs to this reply until new text actually starts.
        self.next_text = true;
    }

    pub fn voice(&mut self, speaking: bool, line: &dyn Line, trace: &mut Option<Trace>) {
        if !speaking {
            self.last_voice_end = Some(Instant::now());
            return;
        }
        if !self.interrupted && (!self.next_text || self.first_piece.is_some()) {
            self.output.interrupt();
            line.played(0, true);
            self.interrupted = true;
            note(trace, format_args!("audio interrupt"));
        }
    }

    pub fn push(&mut self, pcm: &[u8], line: &dyn Line, trace: &mut Option<Trace>) -> Result<(), Failure> {
        let count = pcm.len() / 4;
        if self.interrupted {
            // Both already-sent data and asynchronous TTS can trail the local interruption.
            self.suppressed += count;
            line.played(count, false);
            note(trace, format_args!("audio suppressed_samples={}", self.suppressed));
            return Ok(());
        }
        self.output.push(pcm, self.next_audio)?;
        if self.next_audio {
            self.latency(trace, "first_pcm");
            self.next_audio = false;
        }
        let first = self.first_piece.get_or_insert_with(Instant::now);
        let elapsed = first.elapsed();
        // Arrival pace, not model compute RTF. At arrival N the previous N-1 pieces
        // have had this much time to play. Includes transport and backpressure.
        let pace = (elapsed.as_millis() * 24_000)
            .checked_div(self.samples as u128)
            .unwrap_or(0);
        self.samples += count;
        note(
            trace,
            format_args!(
                "audio chunk samples={count} duration_ms={:.1} turn_ms={} pace_x1000={pace}",
                count as f64 / 24.,
                elapsed.as_millis()
            ),
        );
        Ok(())
    }

    pub fn poll(&mut self, line: &dyn Line, trace: &mut Option<Trace>) -> Result<(), Failure> {
        let stats = self.output.report()?;
        if stats.released > 0 {
            line.played(stats.released, false);
        }
        if stats != self.previous {
            note(
                trace,
                format_args!(
                    "audio output session_ms={} pending_ms={} target_ms={} gaps={} gap_ms={} xruns={} cancelled_samples={} first_output_us={} interrupt_us={}",
                    self.since.elapsed().as_millis(),
                    stats.buffered_ms,
                    stats.target_ms,
                    stats.gaps,
                    stats.gap_ms,
                    stats.xruns,
                    stats.cancelled,
                    stats.first_output_us,
                    stats.interrupt_us
                ),
            );
            self.previous = stats;
        }
        Ok(())
    }
}
