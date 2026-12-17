// SPDX-License-Identifier: GPL-3.0-only

//! Windows implementation of the OpenSkydive platform traits: UI Automation for controls, GDI and
//! the WinRT imaging encoder for screenshots, and the WinRT OCR engine for text recognition.
//!
//! Coordinates are physical pixels of the virtual screen. The host process must be per-monitor
//! DPI aware (v2), otherwise the system hands out virtualized coordinates.

#![cfg(windows)]

mod action;
mod capture;
mod com;
mod ocr;
mod oneshot;
mod pointer;
mod tree;
mod uia;

use std::sync::Arc;

use openskydive_core::Failure;
use openskydive_platform::{BoxFuture, Permissions, Platform, Recognizer, Sink, Speech, Tap};

struct Windows;

impl Recognizer for Windows {
    fn recognize(&self, jpeg: &[u8]) -> Result<String, Failure> {
        ocr::recognize(jpeg)
    }
}

impl Speech for Windows {
    // On-device dictation on Windows is an open product decision. Reporting it as unsupported,
    // without ever calling the sink or touching the microphone, is the intended behavior.
    fn listen(&self, _locale: &str, _sink: Sink) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        Box::pin(async {
            Err(Failure::from("Windows 版暂不支持本机听写和语音操控，请直接输入文字"))
        })
    }

    // Microphone capture is part of the same open decision. The tap is never called.
    fn record(&self, _rate: u32, _tap: Tap) -> BoxFuture<'static, Result<Box<dyn Send>, Failure>> {
        Box::pin(async { Err(Failure::from("Windows 版暂不支持实时模型，请直接输入文字")) })
    }
}

impl Permissions for Windows {
    // Windows has no per-application grant for screen capture or UI Automation.
    fn screen_capture(&self, _request: bool) -> bool {
        true
    }

    fn accessibility(&self, _request: bool) -> bool {
        true
    }
}

pub fn platform() -> Platform {
    let system = Arc::new(Windows);
    Platform {
        pointer: system.clone(),
        recognizer: system.clone(),
        speech: system.clone(),
        output: Arc::new(openskydive_audio::Device),
        permissions: system,
    }
}
