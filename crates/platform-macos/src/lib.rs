// SPDX-License-Identifier: GPL-3.0-only

//! macOS implementation of the OpenSkydive platform traits: Accessibility for controls,
//! ScreenCaptureKit for capture, Vision for text, Speech and AVFAudio for dictation.

#![cfg(target_os = "macos")]

mod ax;
mod capture;
#[cfg(test)]
mod evaluation;
mod oneshot;
mod permissions;
mod pointer;
mod speech;
mod tree;
mod vision;

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use objc2_foundation::NSError;
use openskydive_platform::Platform;

pub fn platform() -> Platform {
    Platform {
        pointer: Arc::new(pointer::Desktop),
        recognizer: Arc::new(vision::Vision),
        speech: Arc::new(speech::Dictation),
        output: Arc::new(openskydive_audio::Device),
        permissions: Arc::new(permissions::System),
    }
}

/// None of the guarded states can be left half-updated by a panic, so poisoning is ignored.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Callbacks pass a nullable `NSError *`.
///
/// # Safety
/// `error` must be null or point to a live `NSError`.
unsafe fn describe(error: *mut NSError) -> Option<String> {
    // SAFETY: guaranteed by the caller.
    unsafe { error.as_ref() }.map(|error| error.localizedDescription().to_string())
}
