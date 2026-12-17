// SPDX-License-Identifier: GPL-3.0-only

//! ScreenCaptureKit delivers changed images on a private serial queue. Decode only
//! there. Native objects never enter the engine or live past their owning stream.
use super::{Output, configuration, fit, jpeg};
use crate::oneshot;
use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2::{AnyThread, DefinedClass, define_class, msg_send};
use objc2_core_foundation::CFRetained;
use objc2_core_graphics::{CGDisplayBounds, CGImage};
use objc2_core_media::{CMSampleBuffer, CMTime};
use objc2_foundation::{NSError, NSObject, NSObjectProtocol};
use objc2_screen_capture_kit::{SCShareableContent, SCStream, SCStreamDelegate, SCStreamOutput, SCStreamOutputType};
use openskydive_core::Failure;
use openskydive_platform::{Frame, Screen, VideoSink, VideoStream};
use std::ptr::NonNull;
use std::sync::Arc;

#[link(name = "VideoToolbox", kind = "framework")]
unsafe extern "C" {
    fn VTCreateCGImageFromCVPixelBuffer(
        buffer: *const std::ffi::c_void,
        options: *const std::ffi::c_void,
        image: *mut *mut CGImage,
    ) -> i32;
}

struct Delivery {
    screen: Screen,
    sink: VideoSink,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements. The ivars are immutable and thread-safe.
    #[unsafe(super = NSObject)]
    #[ivars = Delivery]
    struct Receiver;
    unsafe impl NSObjectProtocol for Receiver {}
    unsafe impl SCStreamDelegate for Receiver {
        #[unsafe(method(stream:didStopWithError:))]
        fn stopped(&self, _: &SCStream, _: &NSError) {
            (self.ivars().sink)(Err("连续视频已中断".into()));
        }
    }
    unsafe impl SCStreamOutput for Receiver {
        #[unsafe(method(stream:didOutputSampleBuffer:ofType:))]
        fn sample(&self, _: &SCStream, sample: &CMSampleBuffer, kind: SCStreamOutputType) {
            if kind != SCStreamOutputType::Screen {
                return;
            }
            // SAFETY: the callback owns a live sample, and the returned buffer is retained.
            let Some(buffer) = (unsafe { sample.image_buffer() }) else {
                return;
            };
            let mut ptr = std::ptr::null_mut();
            // SAFETY: VideoToolbox borrows this pixel buffer and returns a +1 CGImage.
            let status = unsafe {
                VTCreateCGImageFromCVPixelBuffer(std::ptr::from_ref(&*buffer).cast(), std::ptr::null(), &mut ptr)
            };
            let Some(ptr) = NonNull::new(ptr).filter(|_| status == 0) else {
                return;
            };
            let image = unsafe { CFRetained::from_raw(ptr) };
            let state = self.ivars();
            (state.sink)(jpeg(&image, 0.6).map(|jpeg| Frame {
                jpeg,
                screen: state.screen,
            }));
        }
    }
);

struct Running {
    stream: Retained<SCStream>,
    _receiver: Retained<Receiver>,
}
// SAFETY: moving ownership only transfers the right to stop this SCStream. The receiver
// has immutable Send + Sync ivars and is retained by the callback during delivery.
unsafe impl Send for Running {}
impl Drop for Running {
    fn drop(&mut self) {
        // SAFETY: asynchronous stop is supported from any queue, with no completion block.
        unsafe { self.stream.stopCaptureWithCompletionHandler(None) };
    }
}

pub(crate) async fn open(screen: Screen, edge: u32, sink: VideoSink) -> Result<VideoStream, Failure> {
    let (tx, rx) = oneshot::channel();
    {
        let tx = Arc::new(tx);
        let handler = RcBlock::new(move |content: *mut SCShareableContent, _: *mut NSError| {
            // SAFETY: content is null or live for this entire callback.
            let result = unsafe { content.as_ref() }
                .ok_or_else(|| Failure::from("无法读取显示器"))
                .and_then(|content| start(content, screen, edge, sink.clone()));
            tx.send(result);
        });
        // SAFETY: ScreenCaptureKit copies the block before returning.
        unsafe {
            SCShareableContent::getShareableContentExcludingDesktopWindows_onScreenWindowsOnly_completionHandler(
                true, true, &handler,
            )
        };
    }
    rx.await.unwrap_or_else(|| Err("无法打开连续视频".into()))
}

fn start(content: &SCShareableContent, screen: Screen, edge: u32, sink: VideoSink) -> Result<VideoStream, Failure> {
    let display = u32::try_from(screen.id).map_err(|_| Failure::from("显示器已变化"))?;
    let rect = CGDisplayBounds(display);
    let (width, height) = fit(rect.size.width, rect.size.height, edge);
    let (filter, config) = configuration(
        content,
        display,
        rect,
        Output {
            width,
            height,
            cursor: true,
            quality: 0.6,
        },
    )?;
    let receiver = Receiver::alloc().set_ivars(Delivery {
        screen,
        sink: sink.clone(),
    });
    let queue = DispatchQueue::new("org.openskydive.video", None);
    // SAFETY: the receiver is initialized before it is registered with both protocols.
    // The stream retains its output queue. Retain the delegate explicitly through stop.
    unsafe {
        let receiver: Retained<Receiver> = msg_send![super(receiver), init];
        config.setQueueDepth(3);
        config.setMinimumFrameInterval(CMTime::new(1, 4));
        let stream = SCStream::initWithFilter_configuration_delegate(
            SCStream::alloc(),
            &filter,
            &config,
            Some(ProtocolObject::from_ref(&*receiver)),
        );
        stream
            .addStreamOutput_type_sampleHandlerQueue_error(
                ProtocolObject::from_ref(&*receiver),
                SCStreamOutputType::Screen,
                Some(&queue),
            )
            .map_err(|_| Failure::from("无法连接视频输出"))?;
        let started = RcBlock::new(move |error: *mut NSError| {
            if !error.is_null() {
                sink(Err("连续视频启动失败".into()));
            }
        });
        stream.startCaptureWithCompletionHandler(Some(&started));
        Ok(Box::new(Running {
            stream,
            _receiver: receiver,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pointer::Desktop;
    use openskydive_platform::Pointer;
    use std::time::Duration;

    #[tokio::test]
    #[ignore = "requires Screen Recording permission, discards images in memory"]
    async fn video() {
        let screen = Desktop.screen().unwrap();
        let (tx, mut rx) = tokio::sync::mpsc::channel(1);
        let running = Desktop
            .stream(
                screen,
                960,
                Arc::new(move |frame| {
                    let _ = tx.try_send(frame);
                }),
            )
            .await
            .unwrap();
        let frame = tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap()
            .unwrap();
        assert_eq!(frame.screen, screen);
        assert!(frame.jpeg.starts_with(&[255, 216]) && frame.jpeg.ends_with(&[255, 217]));
        drop(running);
    }
}
