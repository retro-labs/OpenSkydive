// SPDX-License-Identifier: GPL-3.0-only

use super::*;

fn playback() -> (Input, Render) {
    let (owner, _) = mpsc::channel();
    pair(owner)
}

fn pcm(n: usize, value: f32) -> Vec<u8> {
    value.to_le_bytes().repeat(n)
}

fn pull(render: &mut Render, ms: usize) -> Vec<f32> {
    let mut output = vec![f32::NAN; ms * RATE / 1000];
    render.fill(&mut output, 1, RATE, |v| v);
    output
}

#[test]
fn startup_absorbs_jitter_and_short_answers_finish_without_a_following_chunk() {
    let (mut input, mut device) = playback();
    input.push(&pcm(2400, 0.5), true).unwrap();
    // A 100 ms packet, then nothing for 350 ms: the fixed 160 ms schedule would
    // leave a 90 ms hole here. The output clock should see 200 ms of unbroken PCM.
    assert_eq!(pull(&mut device, 350), vec![0.; 8400]);
    input.push(&pcm(2400, 0.5), false).unwrap();
    let output = pull(&mut device, 270);
    assert_eq!(output[..1200], vec![0.; 1200]);
    assert_eq!(output[1200..6000], vec![0.5; 4800]);
    assert_eq!(output[6000..], vec![0.; 480]);
    let stats = input.report().unwrap();
    assert_eq!((stats.gaps, stats.released), (0, 4800));
    assert_eq!(input.report().unwrap().released, 0);
    input.push(&pcm(240, 0.25), true).unwrap();
    assert_eq!(pull(&mut device, 450).iter().filter(|v| **v == 0.25).count(), 240);
    assert_eq!(input.report().unwrap().gaps, 0);
}

#[test]
fn target_rises_under_jitter_and_falls_gradually_when_stable() {
    let (mut input, _) = playback();
    let delay = &mut input.delay;
    let mut now = Instant::now();
    delay.arrive(now, RATE, true, 0);
    now += Duration::from_millis(1300);
    delay.arrive(now, RATE, false, 0);
    assert_eq!(delay.target, 700);
    now += Duration::from_secs(3);
    delay.arrive(now, RATE, false, 0);
    assert_eq!(delay.target, 1200);
    for _ in 0..4 {
        now += Duration::from_secs(1);
        delay.arrive(now, RATE, false, RATE / 2);
    }
    assert_eq!(delay.target, 1150);
    for _ in 0..100 {
        now += Duration::from_secs(1);
        delay.arrive(now, RATE, false, RATE / 2);
    }
    assert_eq!(delay.target, 200);
}

#[test]
fn continuous_resampling_preserves_duration_across_callbacks_and_ring_wrap() {
    for rate in [16_000, 24_000, 44_100, 48_000, 96_000] {
        let (mut input, mut device) = playback();
        let mut frames = 0;
        for part in 0..5 {
            input.push(&pcm(RATE, 0.25), part == 0).unwrap();
            let mut output = vec![0.; rate * 2];
            for slice in output.chunks_mut(514) {
                device.fill(slice, 2, rate, |v| v);
            }
            for &[left, right] in output.as_chunks::<2>().0 {
                assert_eq!(left, right);
                frames += usize::from(left == 0.25);
            }
        }
        let mut end = vec![0.; rate / 2];
        device.fill(&mut end, 1, rate, |v| v);
        frames += end.iter().filter(|sample| **sample == 0.25).count();
        assert_eq!(frames, rate * 5);
        let stats = input.report().unwrap();
        assert_eq!((stats.released, stats.gaps), (RATE * 5, 0));
    }
}

#[test]
fn underrun_is_counted_only_on_continuation_not_normal_silence() {
    let (mut input, mut device) = playback();
    input.push(&pcm(RATE, 0.5), true).unwrap();
    pull(&mut device, 1450);
    pull(&mut device, 50);
    assert_eq!(input.report().unwrap().gaps, 0);
    input.push(&pcm(RATE, 0.25), false).unwrap();
    assert_eq!(pull(&mut device, 1000), vec![0.25; RATE]);
    let stats = input.report().unwrap();
    assert_eq!((stats.gaps, stats.gap_ms), (1, 100));
}

#[test]
fn interrupt_cancels_buffered_speech_not_new_pcm_and_disposal_is_immediate() {
    let (mut input, mut device) = playback();
    input.push(&pcm(RATE, 0.5), true).unwrap();
    pull(&mut device, 500);
    input.interrupt();
    input.push(&pcm(RATE, -0.5), true).unwrap();
    let output = pull(&mut device, 500);
    assert_eq!(output[..9600], vec![0.; 9600]);
    assert_eq!(output[9600..], vec![-0.5; 2400]);
    let stats = input.report().unwrap();
    assert_eq!((stats.released, stats.cancelled), (26400, 21600));
    drop(input);
    assert_eq!(pull(&mut device, 50), vec![0.; 1200]);
}

#[test]
fn a_full_ring_fails_atomically_and_device_failure_is_reported() {
    let (mut input, mut device) = playback();
    input.push(&pcm(WINDOW, 0.5), true).unwrap();
    assert!(input.push(&pcm(1200, -0.25), false).is_err());
    pull(&mut device, 400);
    assert_eq!(pull(&mut device, 3000), vec![0.5; WINDOW]);
    assert_eq!(input.report().unwrap().released, WINDOW);
    drop(device);
    assert!(input.report().is_err());
}

#[cfg(any(target_os = "macos", windows))]
#[test]
#[ignore = "opens the default audio output, emitting silence only"]
fn native_device_consumes_silent_pcm() {
    use openskydive_platform::Output;
    let mut output = Device.open().unwrap();
    output.push(&pcm(2400, 0.), true).unwrap();
    std::thread::sleep(Duration::from_millis(1200));
    let stats = output.report().unwrap();
    assert_eq!(stats.released, 2400);
    assert_eq!(stats.gaps, 0);
    eprintln!("{stats:?}");
}
