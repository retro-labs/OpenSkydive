// SPDX-License-Identifier: GPL-3.0-only

//! Region screenshots through ScreenCaptureKit, delivered as JPEG.

use std::sync::Arc;

use block2::RcBlock;
use objc2::AnyThread;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImageCompressionFactor};
use objc2_core_foundation::{CGPoint, CGRect};
use objc2_core_graphics::{CGDirectDisplayID, CGDisplayBounds, CGImage};
use objc2_foundation::{NSArray, NSDictionary, NSError, NSNumber};
use objc2_screen_capture_kit::{
    SCContentFilter, SCRunningApplication, SCScreenshotManager, SCShareableContent, SCStreamConfiguration, SCWindow,
};
use openskydive_core::Failure;
use openskydive_platform::BoxFuture;

use crate::describe;
use crate::oneshot::{self, Sender};

type Shot = Result<Vec<u8>, Failure>;

/// Captures `rect` (global points) of a display without this application's windows.
pub(crate) fn capture(display: CGDirectDisplayID, rect: CGRect) -> BoxFuture<'static, Shot> {
    Box::pin(async move {
        let (tx, rx) = oneshot::channel();
        find_content(display, rect, Arc::new(tx));
        // Without a result the system dropped the completion handler, which it does not do on success.
        rx.await.unwrap_or_else(|| Err("截图失败，请检查屏幕录制权限".into()))
    })
}

fn failed(reason: Option<String>) -> Failure {
    Failure(format!(
        "截图失败，{}",
        reason.unwrap_or_else(|| "请检查屏幕录制权限".into())
    ))
}

fn find_content(display: CGDirectDisplayID, rect: CGRect, tx: Arc<Sender<Shot>>) {
    let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        // SAFETY: the system passes null or a live object for the duration of the call.
        match unsafe { content.as_ref() } {
            Some(content) => shoot(content, display, rect, &tx),
            // SAFETY: as above.
            None => tx.send(Err(failed(unsafe { describe(error) }))),
        }
    });
    // SAFETY: the handler matches the documented completion signature and is copied by the callee.
    unsafe {
        SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
            true, true, &handler,
        );
    }
}

/// Runs inside the content completion handler so that no Objective-C object crosses an await.
fn shoot(content: &SCShareableContent, display: CGDirectDisplayID, rect: CGRect, tx: &Arc<Sender<Shot>>) {
    // SAFETY: plain property reads on live objects.
    let screen = unsafe { content.displays() }
        .iter()
        .find(|screen| unsafe { screen.displayID() } == display);
    let Some(screen) = screen else {
        tx.send(Err("显示器已变化".into()));
        return;
    };
    let own = std::process::id() as i32;
    // SAFETY: plain property reads on live objects.
    let own: Vec<Retained<SCRunningApplication>> = unsafe { content.applications() }
        .iter()
        .filter(|app| unsafe { app.processID() } == own)
        .collect();
    let own = NSArray::from_retained_slice(&own);
    let none = NSArray::<SCWindow>::new();
    // SAFETY: all arguments are live objects of the expected classes.
    let filter = unsafe {
        SCContentFilter::initWithDisplay_excludingApplications_exceptingWindows(
            SCContentFilter::alloc(),
            &screen,
            &own,
            &none,
        )
    };
    let origin = CGDisplayBounds(display).origin;
    // SAFETY: plain setters on a configuration this function owns.
    let config = unsafe {
        let config = SCStreamConfiguration::new();
        config.setSourceRect(CGRect::new(
            CGPoint::new(rect.origin.x - origin.x, rect.origin.y - origin.y),
            rect.size,
        ));
        config.setWidth(rect.size.width as usize * 2);
        config.setHeight(rect.size.height as usize * 2);
        config.setShowsCursor(false);
        config
    };
    let tx = tx.clone();
    let handler = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        // SAFETY: the system passes null or a live image for the duration of the call.
        match unsafe { image.as_ref() } {
            Some(image) => tx.send(jpeg(image)),
            // SAFETY: as above.
            None => tx.send(Err(failed(unsafe { describe(error) }))),
        }
    });
    // SAFETY: the handler matches the documented completion signature and is copied by the callee.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(&filter, &config, Some(&handler));
    }
}

fn jpeg(image: &CGImage) -> Shot {
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), image);
    let quality = NSNumber::new_f64(0.8);
    let value: &AnyObject = &quality;
    // SAFETY: a constant exported by AppKit.
    let key = unsafe { NSImageCompressionFactor };
    let properties = NSDictionary::from_slices(&[key], &[value]);
    // SAFETY: the properties are the documented `NSImageCompressionFactor` number.
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties) };
    data.map(|data| data.to_vec()).ok_or_else(|| "截图编码失败".into())
}
