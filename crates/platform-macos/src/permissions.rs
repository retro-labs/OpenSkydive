// SPDX-License-Identifier: GPL-3.0-only

use objc2_application_services::{AXIsProcessTrusted, AXIsProcessTrustedWithOptions, kAXTrustedCheckOptionPrompt};
use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};
use openskydive_platform::Permissions;

pub(crate) struct System;

impl Permissions for System {
    fn screen_capture(&self, request: bool) -> bool {
        // Like the Swift app: ask only after the silent check failed.
        CGPreflightScreenCaptureAccess() || (request && CGRequestScreenCaptureAccess())
    }

    fn accessibility(&self, request: bool) -> bool {
        if !request {
            // SAFETY: plain C call without arguments.
            return unsafe { AXIsProcessTrusted() };
        }
        // SAFETY: the key is a constant exported by ApplicationServices.
        let key = unsafe { kAXTrustedCheckOptionPrompt };
        let options = CFDictionary::<CFString, CFBoolean>::from_slices(&[key], &[CFBoolean::new(true)]);
        // SAFETY: the dictionary maps a CFString to a CFBoolean, as the function documents.
        unsafe { AXIsProcessTrustedWithOptions(Some(options.as_ref())) }
    }
}
