// SPDX-License-Identifier: GPL-3.0-only

//! Window behavior that the cross-platform window options cannot express on macOS.

use objc2_app_kit::{NSScreenSaverWindowLevel, NSWindow, NSWindowCollectionBehavior};
use tauri::WebviewWindow;

fn with_native(window: Option<WebviewWindow>, change: impl FnOnce(&NSWindow)) {
    if let Some(pointer) = window.and_then(|window| window.ns_window().ok()) {
        // SAFETY: Tauri returns the live NSWindow of a window it owns, and this runs during
        // setup on the main thread, where AppKit windows may be used.
        change(unsafe { &*pointer.cast::<NSWindow>() });
    }
}

/// The session window follows the user to the active Space instead of pulling them back to
/// its own. The annotation shows on every Space and above full-screen applications.
pub fn arrange(main: Option<WebviewWindow>, overlay: Option<WebviewWindow>) {
    with_native(main, |window| {
        window.setCollectionBehavior(window.collectionBehavior() | NSWindowCollectionBehavior::MoveToActiveSpace);
    });
    with_native(overlay, |window| {
        window.setLevel(NSScreenSaverWindowLevel);
        window.setCollectionBehavior(
            NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary,
        );
    });
}
