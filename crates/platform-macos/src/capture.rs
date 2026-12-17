// SPDX-License-Identifier: GPL-3.0-only

//! Screenshots of a display or a part of it through ScreenCaptureKit, delivered as JPEG.

mod stream;
use std::sync::Arc;
pub(crate) use stream::open;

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

/// What the picture looks like, independent of what it shows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Output {
    /// Size in pixels.
    pub width: usize,
    pub height: usize,
    pub cursor: bool,
    /// JPEG quality, 0.0..=1.0.
    pub quality: f64,
}

/// The pixel size of a display of `width` x `height` points whose longer side is at most `edge`
/// pixels: the aspect ratio is kept, nothing is scaled up and no side drops below one pixel.
pub(crate) fn fit(width: f64, height: f64, edge: u32) -> (usize, usize) {
    let longer = width.max(height);
    let scale = if longer > f64::from(edge) {
        f64::from(edge) / longer
    } else {
        1.0
    };
    let side = |points: f64| ((points * scale).round() as usize).max(1);
    (side(width), side(height))
}

/// Captures `rect` (global points) of a display without this application's windows.
pub(crate) fn capture(display: CGDirectDisplayID, rect: CGRect, output: Output) -> BoxFuture<'static, Shot> {
    Box::pin(async move {
        let (tx, rx) = oneshot::channel();
        find_content(display, rect, output, Arc::new(tx));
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

fn find_content(display: CGDirectDisplayID, rect: CGRect, output: Output, tx: Arc<Sender<Shot>>) {
    let handler = RcBlock::new(move |content: *mut SCShareableContent, error: *mut NSError| {
        // SAFETY: the system passes null or a live object for the duration of the call.
        match unsafe { content.as_ref() } {
            Some(content) => shoot(content, display, rect, output, &tx),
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
fn shoot(
    content: &SCShareableContent,
    display: CGDirectDisplayID,
    rect: CGRect,
    output: Output,
    tx: &Arc<Sender<Shot>>,
) {
    match configuration(content, display, rect, output) {
        Ok((filter, config)) => deliver(&filter, &config, output.quality, tx.clone()),
        Err(error) => tx.send(Err(error)),
    }
}

fn configuration(
    content: &SCShareableContent,
    display: CGDirectDisplayID,
    rect: CGRect,
    output: Output,
) -> Result<(Retained<SCContentFilter>, Retained<SCStreamConfiguration>), Failure> {
    // SAFETY: plain property reads on live objects.
    let screen = unsafe { content.displays() }
        .iter()
        .find(|screen| unsafe { screen.displayID() } == display);
    let Some(screen) = screen else {
        return Err("显示器已变化".into());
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
        config.setWidth(output.width);
        config.setHeight(output.height);
        config.setShowsCursor(output.cursor);
        config
    };
    Ok((filter, config))
}

fn deliver(filter: &SCContentFilter, config: &SCStreamConfiguration, quality: f64, tx: Arc<Sender<Shot>>) {
    let handler = RcBlock::new(move |image: *mut CGImage, error: *mut NSError| {
        // SAFETY: the system passes null or a live image for the duration of the call.
        match unsafe { image.as_ref() } {
            Some(image) => tx.send(jpeg(image, quality)),
            // SAFETY: as above.
            None => tx.send(Err(failed(unsafe { describe(error) }))),
        }
    });
    // SAFETY: the handler matches the documented completion signature and is copied by the callee.
    unsafe {
        SCScreenshotManager::captureImageWithFilter_configuration_completionHandler(filter, config, Some(&handler));
    }
}

/// A desktop-independent filter cannot capture another app, even if it covers the test window.
#[cfg(test)]
pub(crate) async fn fixture(pid: i32, id: u32, width: usize, height: usize) -> Shot {
    let (tx, rx) = oneshot::channel();
    {
        let tx = Arc::new(tx);
        let handler = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
            // SAFETY: properties on live objects in the system completion handler.
            let window = unsafe {
                content.as_ref().and_then(|content| {
                    content.windows().iter().find(|window| {
                        window.windowID() == id && window.owningApplication().is_some_and(|app| app.processID() == pid)
                    })
                })
            };
            let Some(window) = window else {
                tx.send(Err("无法获取评测窗口，请检查屏幕录制权限".into()));
                return;
            };
            // SAFETY: a single retained SCWindow and a newly allocated configuration.
            unsafe {
                let filter = SCContentFilter::initWithDesktopIndependentWindow(SCContentFilter::alloc(), &window);
                let config = SCStreamConfiguration::new();
                config.setWidth(width);
                config.setHeight(height);
                config.setShowsCursor(false);
                deliver(&filter, &config, 0.8, tx.clone());
            }
        });
        // SAFETY: the system copies the matching completion block.
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                true, true, &handler,
            );
        }
    }
    rx.await.unwrap_or_else(|| Err("评测窗口截图未完成".into()))
}

fn jpeg(image: &CGImage, quality: f64) -> Shot {
    let bitmap = NSBitmapImageRep::initWithCGImage(NSBitmapImageRep::alloc(), image);
    let quality = NSNumber::new_f64(quality);
    let value: &AnyObject = &quality;
    // SAFETY: a constant exported by AppKit.
    let key = unsafe { NSImageCompressionFactor };
    let properties = NSDictionary::from_slices(&[key], &[value]);
    // SAFETY: the properties are the documented `NSImageCompressionFactor` number.
    let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties) };
    data.map(|data| data.to_vec()).ok_or_else(|| "截图编码失败".into())
}

#[cfg(test)]
pub(crate) mod testing {
    use std::future::Future;
    use std::sync::Arc;
    use std::task::{Context, Poll, Wake, Waker};
    use std::thread::{self, Thread};

    struct Unpark(Thread);

    impl Wake for Unpark {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }

    /// Runs a future on the calling thread; the real-device probes need no executor beyond this.
    pub(crate) fn block_on<T>(future: impl Future<Output = T>) -> T {
        let mut future = std::pin::pin!(future);
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut cx = Context::from_waker(&waker);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
            thread::park();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fit;

    #[test]
    fn displays_shrink_to_the_edge_and_keep_their_shape() {
        assert_eq!(fit(1512.0, 982.0, 1280), (1280, 831));
        assert_eq!(fit(982.0, 1512.0, 1280), (831, 1280));
        assert_eq!(fit(2560.0, 1440.0, 1280), (1280, 720));
    }

    #[test]
    fn displays_are_never_scaled_up() {
        assert_eq!(fit(800.0, 600.0, 1280), (800, 600));
        assert_eq!(fit(1280.0, 720.0, 1280), (1280, 720));
    }

    #[test]
    fn no_side_drops_below_one_pixel() {
        assert_eq!(fit(1920.0, 1080.0, 1), (1, 1));
        assert_eq!(fit(1920.0, 1080.0, 4), (4, 2));
        assert_eq!(fit(1000.0, 10.0, 20), (20, 1));
    }
}
