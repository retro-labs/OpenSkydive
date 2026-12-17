// SPDX-License-Identifier: GPL-3.0-only

//! One single-producer ring per call. The engine writes 24 kHz PCM; only the device
//! callback advances the read clock. No locks, allocations, logging or IPC in that callback.

#![forbid(unsafe_code)]

#[cfg(any(target_os = "macos", windows))]
mod native;
#[cfg(any(target_os = "macos", windows))]
pub use native::Device;

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use openskydive_core::Failure;
use openskydive_platform::{Playback, PlaybackStats};
use rtrb::{Consumer, Producer, RingBuffer};

const RATE: usize = 24_000;
const WINDOW: usize = 3 * RATE;
const INITIAL: usize = 400;
const MIN: usize = 200;
const MAX: usize = 1200;

#[derive(Clone, Copy)]
struct Sample {
    value: f32,
    first: bool,
}

#[derive(Default)]
struct Counters {
    failed: AtomicBool,
    released: AtomicUsize,
    cancel_until: AtomicUsize,
    cancel_at: AtomicUsize,
    cancelled: AtomicUsize,
    target_ms: AtomicUsize,
    gaps: AtomicUsize,
    gap_ms: AtomicUsize,
    xruns: AtomicUsize,
    first_output_us: AtomicUsize,
    interrupt_us: AtomicUsize,
}

// Learn how much of the preceding piece's duration was missing at the next arrival.
// Increase quickly under jitter, decrease only after several well-supplied pieces.
struct Delay {
    target: usize,
    stable: usize,
    expected: Option<Instant>,
}

impl Delay {
    fn arrive(&mut self, now: Instant, samples: usize, first: bool, queued: usize) {
        if first {
            self.stable = 0;
        } else if let Some(expected) = self.expected {
            let late = now.saturating_duration_since(expected).as_millis() as usize;
            if late > 40 && queued < RATE / 4 {
                self.target = (self.target + late.min(MAX)).min(MAX);
                self.stable = 0;
            } else if late <= 20 && queued >= RATE / 5 {
                self.stable += 1;
                if self.stable == 4 {
                    self.target = (self.target - 50).max(MIN);
                    self.stable = 0;
                }
            } else {
                self.stable = 0;
            }
        }
        self.expected = Some(now + Duration::from_secs_f64(samples as f64 / RATE as f64));
    }
}

struct Input {
    queue: Producer<Sample>,
    counts: Arc<Counters>,
    since: Instant,
    written: usize,
    acknowledged: usize,
    progress: Instant,
    delay: Delay,
    // Dropping this handle wakes the stream owner even when the output device has stalled.
    _owner: mpsc::Sender<()>,
}

struct Render {
    queue: Consumer<Sample>,
    counts: Arc<Counters>,
    since: Instant,
    read: usize,
    phase: usize,
    primed: bool,
    wait: usize,
    dry: usize,
}

fn pair(owner: mpsc::Sender<()>) -> (Input, Render) {
    let (queue, reader) = RingBuffer::new(WINDOW);
    let counts = Arc::new(Counters::default());
    counts.target_ms.store(INITIAL, Ordering::Relaxed);
    let since = Instant::now();
    (
        Input {
            queue,
            counts: counts.clone(),
            since,
            written: 0,
            acknowledged: 0,
            progress: since,
            delay: Delay {
                target: INITIAL,
                stable: 0,
                expected: None,
            },
            _owner: owner,
        },
        Render {
            queue: reader,
            counts,
            since,
            read: 0,
            phase: 0,
            primed: false,
            wait: 0,
            dry: 0,
        },
    )
}

impl Playback for Input {
    fn push(&mut self, pcm: &[u8], new_reply: bool) -> Result<(), Failure> {
        let (samples, _) = pcm.as_chunks::<4>();
        let len = samples.len();
        let now = Instant::now();
        let queued = WINDOW - self.queue.slots();
        if queued == 0 {
            self.progress = now;
        }
        let chunk = self
            .queue
            .write_chunk_uninit(len)
            .map_err(|_| Failure::from("语音播放缓冲区已满"))?;
        self.delay.arrive(now, len, new_reply, queued);
        self.counts.target_ms.store(self.delay.target, Ordering::Relaxed);
        chunk.fill_from_iter(samples.iter().enumerate().map(|(i, &bytes)| Sample {
            value: f32::from_le_bytes(bytes),
            first: new_reply && i == 0,
        }));
        self.written += len;
        Ok(())
    }

    fn interrupt(&mut self) {
        // Absolute input position, not "clear the queue": new speech may arrive between
        // this request and the next device callback. Never discard that new speech.
        self.counts.cancel_until.store(self.written, Ordering::Relaxed);
        self.counts
            .cancel_at
            .store(self.since.elapsed().as_micros() as usize + 1, Ordering::Release);
        self.delay.expected = None;
    }

    fn report(&mut self) -> Result<PlaybackStats, Failure> {
        let c = &self.counts;
        let total = c.released.load(Ordering::Acquire);
        let released = total - self.acknowledged;
        self.acknowledged = total;
        if released != 0 {
            self.progress = Instant::now();
        }
        let pending = self.written - total;
        if c.failed.load(Ordering::Acquire)
            || self.queue.is_abandoned()
            || (pending > 0 && self.progress.elapsed() > Duration::from_secs(4))
        {
            return Err("声音输出不可用，请检查默认输出设备后重新开始共享".into());
        }
        Ok(PlaybackStats {
            released,
            buffered_ms: pending * 1000 / RATE,
            target_ms: c.target_ms.load(Ordering::Relaxed),
            gaps: c.gaps.load(Ordering::Relaxed),
            gap_ms: c.gap_ms.load(Ordering::Relaxed),
            xruns: c.xruns.load(Ordering::Relaxed),
            cancelled: c.cancelled.load(Ordering::Relaxed),
            first_output_us: c.first_output_us.load(Ordering::Relaxed),
            interrupt_us: c.interrupt_us.load(Ordering::Relaxed),
        })
    }
}

impl Render {
    fn cancel(&mut self) {
        let at = self.counts.cancel_at.swap(0, Ordering::Acquire);
        if at == 0 {
            return;
        }
        let skip = self
            .counts
            .cancel_until
            .load(Ordering::Relaxed)
            .saturating_sub(self.read);
        if let Ok(chunk) = self.queue.read_chunk(skip) {
            chunk.commit_all();
            self.read += skip;
            self.counts.cancelled.fetch_add(skip, Ordering::Relaxed);
            self.counts.released.store(self.read, Ordering::Release);
        }
        self.primed = false;
        self.phase = 0;
        self.dry = 0;
        self.wait = 0;
        let latency = (self.since.elapsed().as_micros() as usize + 1).saturating_sub(at);
        self.counts.interrupt_us.store(latency, Ordering::Relaxed);
    }

    fn fill<T: Copy>(&mut self, out: &mut [T], channels: usize, rate: usize, convert: impl Fn(f32) -> T) {
        let silence = convert(0.0);
        if self.queue.is_abandoned() {
            out.fill(silence);
            return;
        }
        self.cancel();
        let available = self.queue.slots();
        if available == 0 {
            out.fill(silence);
            if self.primed {
                self.dry += out.len() / channels;
            }
            return;
        }
        // One snapshot of the ring. Subsequent writes are for the next callback.
        let Ok(chunk) = self.queue.read_chunk(available) else {
            out.fill(silence);
            return;
        };
        let (a, b) = chunk.as_slices();
        let at = |i: usize| if i < a.len() { a[i] } else { b[i - a.len()] };
        if !self.primed || self.dry > 0 {
            let target = self.counts.target_ms.load(Ordering::Relaxed);
            if !self.primed || at(0).first {
                // Bound the startup wait by time, not a minimum fill: a one-word answer
                // must still play even if no more data ever arrives.
                self.wait = rate * target / 1000;
            } else if self.dry > rate / 100 {
                // Only a continuation confirms a gap. Idle time between answers is normal.
                // A full packet can resume now. Reprime short fragments only.
                let ahead = available * 1000 / RATE;
                self.wait = rate * target.saturating_sub(ahead).min(MIN) / 1000;
                self.counts.gaps.fetch_add(1, Ordering::Relaxed);
                self.counts
                    .gap_ms
                    .fetch_add((self.dry + self.wait) * 1000 / rate, Ordering::Relaxed);
            }
            self.primed = true;
            self.dry = 0;
        }
        let skip = self.wait.min(out.len() / channels);
        self.wait -= skip;
        let (padding, output) = out.split_at_mut(skip * channels);
        padding.fill(silence);
        if output.is_empty() {
            return;
        }
        if self.counts.first_output_us.load(Ordering::Relaxed) == 0 {
            self.counts.first_output_us.store(
                self.since.elapsed().as_micros() as usize + skip * 1_000_000 / rate,
                Ordering::Relaxed,
            );
        }
        // Fractional source position in units of 1 / device_rate. Carries exactly across
        // callbacks and packet boundaries, including 44.1 kHz and multichannel devices.
        let mut source = 0;
        let mut frames = output.chunks_exact_mut(channels);
        while source < available {
            let Some(frame) = frames.next() else { break };
            let v = at(source).value;
            let next = at((source + 1).min(available - 1)).value;
            frame.fill(convert(v + (next - v) * (self.phase as f32 / rate as f32)));
            self.phase += RATE;
            source += self.phase / rate;
            self.phase %= rate;
        }
        self.dry = frames.len();
        frames.into_remainder().fill(silence);
        if self.dry > 0 {
            let from = output.len() - self.dry * channels;
            output[from..].fill(silence);
        }
        let consumed = source.min(available);
        chunk.commit(consumed);
        self.read += consumed;
        self.counts.released.store(self.read, Ordering::Release);
    }
}

#[cfg(test)]
mod tests;
