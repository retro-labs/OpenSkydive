// SPDX-License-Identifier: GPL-3.0-only

//! Tells from microphone samples when someone nearby starts and stops speaking.
//!
//! This is loudness against a tracked noise floor, not speech recognition: it answers within
//! tens of milliseconds so that a running action can pause long before any words arrive. A
//! door slam or music passes as a voice, which costs a short pause and nothing else.

/// Level below which nothing counts as a voice, as RMS of full scale (about -40 dBFS).
const MIN_LEVEL: f32 = 0.01;
/// How far above the noise floor a voice must be.
const FLOOR_RATIO: f32 = 3.0;
/// How quickly the noise floor follows quiet frames.
const FLOOR_FOLLOW: f32 = 0.05;
/// Loud time before a voice counts as started, so clicks do not.
const ONSET_MS: f32 = 40.0;
/// Quiet time before a voice counts as stopped, so pauses between syllables do not.
const HANGOVER_MS: f32 = 250.0;
/// Levels are measured over stretches of about this length.
const FRAME_MS: f64 = 20.0;

#[derive(Clone, Debug, Default)]
pub struct VoiceGate {
    floor: f32,
    loud_ms: f32,
    quiet_ms: f32,
    active: bool,
}

impl VoiceGate {
    /// Takes the next samples of one channel in -1.0..=1.0. Returns the new state when this
    /// buffer changed it.
    pub fn feed(&mut self, samples: &[f32], rate: f64) -> Option<bool> {
        let was = self.active;
        // Equal parts, so that no leftover sliver of a few samples reads as silence.
        let parts = ((samples.len() as f64 * 1000.0 / rate / FRAME_MS).round() as usize).max(1);
        for chunk in samples.chunks(samples.len().div_ceil(parts).max(1)) {
            let level = (chunk.iter().map(|sample| sample * sample).sum::<f32>() / chunk.len() as f32).sqrt();
            let span = (chunk.len() as f64 * 1000.0 / rate) as f32;
            if level > MIN_LEVEL.max(self.floor * FLOOR_RATIO) {
                self.loud_ms += span;
                self.quiet_ms = 0.0;
                self.active |= self.loud_ms >= ONSET_MS;
            } else {
                self.floor += (level - self.floor) * FLOOR_FOLLOW;
                self.quiet_ms += span;
                self.loud_ms = 0.0;
                self.active &= self.quiet_ms < HANGOVER_MS;
            }
        }
        (self.active != was).then_some(self.active)
    }
}

#[cfg(test)]
mod tests {
    use super::VoiceGate;

    const RATE: f64 = 48_000.0;

    /// A 220 Hz tone, in the 1024-sample buffers a microphone tap delivers.
    fn tone(ms: usize, level: f32) -> Vec<Vec<f32>> {
        let samples: Vec<f32> = (0..(RATE as usize * ms / 1000))
            .map(|n| level * (n as f32 * 220.0 * std::f32::consts::TAU / RATE as f32).sin())
            .collect();
        samples.chunks(1024).map(<[f32]>::to_vec).collect()
    }

    /// Feeds the buffers and returns each change with the time it was reported at.
    fn run(gate: &mut VoiceGate, clock: &mut f64, buffers: Vec<Vec<f32>>) -> Vec<(bool, f64)> {
        let mut changes = Vec::new();
        for buffer in buffers {
            *clock += buffer.len() as f64 * 1000.0 / RATE;
            if let Some(active) = gate.feed(&buffer, RATE) {
                changes.push((active, *clock));
            }
        }
        changes
    }

    #[test]
    fn a_voice_starts_within_two_buffers_and_stops_after_the_hangover() {
        let (mut gate, mut clock) = (VoiceGate::default(), 0.0);
        assert!(run(&mut gate, &mut clock, tone(500, 0.002)).is_empty());
        let started = run(&mut gate, &mut clock, tone(600, 0.1));
        assert_eq!(started.len(), 1);
        assert!(started[0].0 && started[0].1 - 500.0 < 70.0, "{started:?}");
        let stopped = run(&mut gate, &mut clock, tone(600, 0.002));
        assert_eq!(stopped.len(), 1);
        assert!(
            !stopped[0].0 && (250.0..330.0).contains(&(stopped[0].1 - 1100.0)),
            "{stopped:?}"
        );
    }

    #[test]
    fn a_click_or_a_pause_between_syllables_changes_nothing() {
        let (mut gate, mut clock) = (VoiceGate::default(), 0.0);
        run(&mut gate, &mut clock, tone(300, 0.002));
        assert!(run(&mut gate, &mut clock, tone(20, 0.5)).is_empty());
        assert!(run(&mut gate, &mut clock, tone(300, 0.002)).is_empty());

        assert_eq!(run(&mut gate, &mut clock, tone(300, 0.1)).len(), 1);
        assert!(run(&mut gate, &mut clock, tone(150, 0.002)).is_empty());
        assert!(run(&mut gate, &mut clock, tone(300, 0.1)).is_empty());
    }

    #[test]
    fn steady_room_noise_raises_the_bar() {
        let (mut gate, mut clock) = (VoiceGate::default(), 0.0);
        // Once the floor has followed a steady fan, a sound twice as loud is above the fixed
        // minimum but still not a voice. Speech well above both is.
        run(&mut gate, &mut clock, tone(3000, 0.01));
        assert!(run(&mut gate, &mut clock, tone(300, 0.02)).is_empty());
        assert_eq!(run(&mut gate, &mut clock, tone(300, 0.1)).len(), 1);
    }
}
