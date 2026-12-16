// SPDX-License-Identifier: GPL-3.0-only

//! Converts microphone samples to the 16-bit mono stream a speech service takes.

/// Streams the samples of one channel from the rate the microphone runs at to a fixed rate.
///
/// Going down, every output sample is the mean of the input it covers, so that what lies
/// above the new band is damped before it can fold back into it. Going up, it interpolates.
/// State carries over between buffers: feeding a recording in pieces gives the same samples
/// as feeding it whole.
#[derive(Clone, Debug)]
pub struct Resampler {
    to: f64,
    from: f64,
    /// Input samples per output sample.
    step: f64,
    /// Going down: the weighted input gathered for the next output sample, and its weight.
    sum: f64,
    filled: f64,
    /// Going up: the previous input sample, and how far past it the next output sample lies.
    last: Option<f32>,
    phase: f64,
}

fn pcm(value: f64) -> i16 {
    (value.clamp(-1.0, 1.0) * f64::from(i16::MAX)).round() as i16
}

impl Resampler {
    pub fn new(to: u32) -> Self {
        Self {
            to: f64::from(to),
            from: 0.0,
            step: 1.0,
            sum: 0.0,
            filled: 0.0,
            last: None,
            phase: 0.0,
        }
    }

    /// Converts the next samples, in -1.0..=1.0 at `rate` Hz, and appends them to `out`.
    /// A change of `rate` starts over, as a new input device does.
    pub fn feed(&mut self, samples: &[f32], rate: f64, out: &mut Vec<i16>) {
        if !rate.is_finite() || rate <= 0.0 {
            return;
        }
        if rate != self.from {
            *self = Self {
                from: rate,
                step: rate / self.to,
                ..Self::new(self.to as u32)
            };
        }
        out.reserve((samples.len() as f64 / self.step) as usize + 1);
        if self.step >= 1.0 {
            for &sample in samples {
                let sample = f64::from(sample);
                let room = self.step - self.filled;
                if room > 1.0 {
                    self.sum += sample;
                    self.filled += 1.0;
                } else {
                    // The sample straddles two output samples and is split by where it falls.
                    out.push(pcm((self.sum + sample * room) / self.step));
                    self.sum = sample * (1.0 - room);
                    self.filled = 1.0 - room;
                }
            }
        } else {
            for &sample in samples {
                let last = self.last.replace(sample).unwrap_or(sample);
                while self.phase < 1.0 {
                    out.push(pcm(f64::from(last) + f64::from(sample - last) * self.phase));
                    self.phase += self.step;
                }
                self.phase -= 1.0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Resampler;

    fn tone(hz: f32, rate: f32, seconds: f32, level: f32) -> Vec<f32> {
        (0..(rate * seconds) as usize)
            .map(|n| level * (n as f32 * hz * std::f32::consts::TAU / rate).sin())
            .collect()
    }

    fn convert(samples: &[f32], from: f64, to: u32, chunk: usize) -> Vec<i16> {
        let (mut resampler, mut out) = (Resampler::new(to), Vec::new());
        for part in samples.chunks(chunk) {
            resampler.feed(part, from, &mut out);
        }
        out
    }

    /// Loudness as a share of full scale.
    fn level(samples: &[i16]) -> f64 {
        let squares: f64 = samples.iter().map(|&sample| f64::from(sample).powi(2)).sum();
        (squares / samples.len() as f64).sqrt() / f64::from(i16::MAX)
    }

    #[test]
    fn a_voice_keeps_its_length_and_loudness_at_every_rate() {
        // A second of a 300 Hz tone at half scale has a level of 0.5 / sqrt(2).
        for (from, to) in [
            (48_000.0, 16_000),
            (44_100.0, 24_000),
            (16_000.0, 24_000),
            (24_000.0, 24_000),
        ] {
            let out = convert(&tone(300.0, from as f32, 1.0, 0.5), from, to, 1024);
            assert!(
                out.len().abs_diff(to as usize) <= 1,
                "{from} to {to}: {} samples",
                out.len()
            );
            assert!(
                (level(&out) - 0.3536).abs() < 0.01,
                "{from} to {to}: level {}",
                level(&out)
            );
        }
    }

    #[test]
    fn buffers_of_any_size_give_the_same_samples_as_one() {
        for (from, to) in [(48_000.0, 16_000), (44_100.0, 24_000), (16_000.0, 24_000)] {
            let sound = tone(300.0, from as f32, 0.5, 0.5);
            let whole = convert(&sound, from, to, sound.len());
            assert_eq!(convert(&sound, from, to, 1024), whole, "{from} to {to}");
            assert_eq!(convert(&sound, from, to, 7), whole, "{from} to {to}");
        }
    }

    #[test]
    fn sound_above_the_new_band_is_damped_instead_of_folding_into_it() {
        // 15 kHz cannot exist at 16 kHz. Picking every third sample would keep it at full
        // level as a 1 kHz tone.
        let out = convert(&tone(15_000.0, 48_000.0, 0.5, 0.5), 48_000.0, 16_000, 1024);
        assert!(level(&out) < 0.05, "level {}", level(&out));
    }

    #[test]
    fn a_new_input_rate_starts_over() {
        let (mut resampler, mut out) = (Resampler::new(16_000), Vec::new());
        resampler.feed(&tone(300.0, 48_000.0, 0.1, 0.5), 48_000.0, &mut out);
        let before = out.len();
        resampler.feed(&tone(300.0, 16_000.0, 0.1, 0.5), 16_000.0, &mut out);
        assert_eq!(out.len() - before, 1600);
        resampler.feed(&[0.5; 8], f64::NAN, &mut out);
        assert_eq!(out.len() - before, 1600);
    }
}
