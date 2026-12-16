// SPDX-License-Identifier: GPL-3.0-only

//! On-device text recognition with Vision.

use objc2::AnyThread;
use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};
use objc2_vision::{VNImageRequestHandler, VNRecognizeTextRequest, VNRequest};
use openskydive_core::Failure;
use openskydive_platform::Recognizer;

pub(crate) struct Vision;

impl Recognizer for Vision {
    fn recognize(&self, jpeg: &[u8]) -> Result<String, Failure> {
        let data = NSData::with_bytes(jpeg);
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&[
            NSString::from_str("zh-Hans"),
            NSString::from_str("en-US"),
        ]));
        let handler =
            VNImageRequestHandler::initWithData_options(VNImageRequestHandler::alloc(), &data, &NSDictionary::new());
        let requests = NSArray::from_slice(&[AsRef::<VNRequest>::as_ref(&*request)]);
        handler
            .performRequests_error(&requests)
            .map_err(|error| Failure(format!("文字识别失败，{}", error.localizedDescription())))?;
        let lines: Vec<String> = request
            .results()
            .iter()
            .flat_map(|results| results.iter())
            .filter_map(|observation| observation.topCandidates(1).firstObject())
            .map(|candidate| candidate.string().to_string())
            .collect();
        Ok(lines.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use objc2::AnyThread;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{
        NSBitmapImageFileType, NSBitmapImageRep, NSColor, NSDeviceRGBColorSpace, NSFont, NSFontAttributeName,
        NSForegroundColorAttributeName, NSGraphicsContext, NSImageCompressionFactor, NSRectFill, NSStringDrawing,
    };
    use objc2_foundation::{NSDictionary, NSNumber, NSPoint, NSRect, NSSize, NSString};
    use openskydive_platform::Recognizer;

    use super::*;

    /// Black `TOTAL 12345` on white, like the Swift RecognitionTests.
    fn render() -> Vec<u8> {
        // SAFETY: null planes make AppKit allocate the pixel storage; the color space is an AppKit constant.
        let bitmap = unsafe {
            NSBitmapImageRep::initWithBitmapDataPlanes_pixelsWide_pixelsHigh_bitsPerSample_samplesPerPixel_hasAlpha_isPlanar_colorSpaceName_bytesPerRow_bitsPerPixel(
                NSBitmapImageRep::alloc(),
                std::ptr::null_mut(),
                900,
                240,
                8,
                4,
                true,
                false,
                NSDeviceRGBColorSpace,
                0,
                0,
            )
        }
        .expect("bitmap");
        let context = NSGraphicsContext::graphicsContextWithBitmapImageRep(&bitmap).expect("context");
        NSGraphicsContext::saveGraphicsState_class();
        NSGraphicsContext::setCurrentContext(Some(&context));
        NSColor::whiteColor().setFill();
        NSRectFill(NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(900.0, 240.0)));
        let font = NSFont::systemFontOfSize(80.0);
        let color = NSColor::blackColor();
        // SAFETY: constants exported by AppKit.
        let (font_key, color_key) = unsafe { (NSFontAttributeName, NSForegroundColorAttributeName) };
        let attributes: Retained<NSDictionary<NSString, AnyObject>> =
            NSDictionary::from_slices(&[font_key, color_key], &[font.as_ref(), color.as_ref()]);
        // SAFETY: the attributes hold a font and a color as AppKit documents.
        unsafe {
            NSString::from_str("TOTAL 12345").drawAtPoint_withAttributes(NSPoint::new(40.0, 80.0), Some(&attributes))
        };
        NSGraphicsContext::restoreGraphicsState_class();
        let quality = NSNumber::new_f64(0.9);
        // SAFETY: a constant exported by AppKit.
        let key = unsafe { NSImageCompressionFactor };
        let properties = NSDictionary::from_slices(&[key], &[quality.as_ref() as &AnyObject]);
        // SAFETY: the properties are the documented compression factor.
        let data = unsafe { bitmap.representationUsingType_properties(NSBitmapImageFileType::JPEG, &properties) };
        data.expect("jpeg").to_vec()
    }

    #[test]
    fn synthetic_image_uses_real_vision() {
        let text = Vision.recognize(&render()).expect("recognition");
        assert!(text.contains("12345"), "recognized {text:?}");
    }
}
