// SPDX-License-Identifier: GPL-3.0-only

//! Keep all device calls, including teardown, off the engine and webview threads.

use std::sync::{atomic::Ordering, mpsc};
use std::thread;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, Stream, StreamConfig};
use openskydive_core::Failure;
use openskydive_platform::{Output, Playback};

use super::{Render, pair};

pub struct Device;

impl Output for Device {
    fn open(&self) -> Result<Box<dyn Playback>, Failure> {
        let (owner, closed) = mpsc::channel();
        let (input, render) = pair(owner);
        let counts = render.counts.clone();
        thread::Builder::new()
            .name("voice-output".into())
            .spawn(move || {
                let Some(stream) = open(render) else {
                    counts.failed.store(true, Ordering::Release);
                    return;
                };
                let _ = closed.recv();
                drop(stream);
            })
            .map_err(|_| Failure::from("无法启动语音播放线程"))?;
        Ok(Box::new(input))
    }
}

fn open(render: Render) -> Option<Stream> {
    let device = cpal::default_host().default_output_device()?;
    let supported = device.default_output_config().ok()?;
    let config = supported.config();
    let stream = match supported.sample_format() {
        SampleFormat::F32 => build::<f32>(&device, &config, render),
        SampleFormat::F64 => build::<f64>(&device, &config, render),
        SampleFormat::I16 => build::<i16>(&device, &config, render),
        SampleFormat::U16 => build::<u16>(&device, &config, render),
        SampleFormat::I24 => build::<cpal::I24>(&device, &config, render),
        SampleFormat::I32 => build::<i32>(&device, &config, render),
        _ => None,
    }?;
    stream.play().ok()?;
    Some(stream)
}

fn build<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    config: &StreamConfig,
    mut render: Render,
) -> Option<Stream> {
    let channels = config.channels as usize;
    let rate = config.sample_rate as usize;
    let counts = render.counts.clone();
    device
        .build_output_stream(
            config,
            move |data: &mut [T], _| render.fill(data, channels, rate, T::from_sample),
            move |error| match error {
                cpal::StreamError::BufferUnderrun => {
                    counts.xruns.fetch_add(1, Ordering::Relaxed);
                }
                _ => counts.failed.store(true, Ordering::Release),
            },
            None,
        )
        .ok()
}
