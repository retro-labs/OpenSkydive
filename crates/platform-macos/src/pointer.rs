// SPDX-License-Identifier: GPL-3.0-only

//! Sampling what is under the pointer and acting on it through Accessibility.

use objc2_app_kit::NSRunningApplication;
use objc2_application_services::AXError;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    CGDirectDisplayID, CGDisplayBounds, CGError, CGEvent, CGEventTapLocation, CGGetDisplaysWithPoint,
    CGRectMakeWithDictionaryRepresentation, CGScrollEventUnit, CGWindowID, CGWindowListCopyWindowInfo,
    CGWindowListOption, kCGNullWindowID, kCGWindowBounds, kCGWindowLayer, kCGWindowNumber,
};
use openskydive_core::Failure;
use openskydive_platform::{
    BoxFuture, Frame, Input, Performed, Permit, Point, Pointer, Rect, Screen, Target, WindowTree,
};

use crate::ax::{self, Element};
use crate::capture::{self, Output};
use crate::tree;

const REGION_WIDTH: f64 = 520.0;
const REGION_HEIGHT: f64 = 300.0;

pub(crate) struct Desktop;

impl Pointer for Desktop {
    fn position(&self) -> Result<Point, Failure> {
        let at = pointer_location()?;
        Ok(Point { x: at.x, y: at.y })
    }

    fn activity(&self) -> Result<u64, Failure> {
        use objc2_core_graphics::{CGEventSource, CGEventSourceStateID, CGEventType as Event};
        Ok([
            Event::KeyDown,
            Event::LeftMouseDown,
            Event::RightMouseDown,
            Event::OtherMouseDown,
            Event::ScrollWheel,
        ]
        .into_iter()
        .map(|event| {
            u64::from(CGEventSource::counter_for_event_type(
                CGEventSourceStateID::HIDSystemState,
                event,
            ))
        })
        .sum())
    }

    fn screen(&self) -> Result<Screen, Failure> {
        let display = display_at(pointer_location()?)?;
        Ok(screen(display, CGDisplayBounds(display)))
    }

    fn window(&self, at: Point) -> Result<WindowTree, Failure> {
        tree::scan(at)
    }

    fn sample(&self, at: Option<Point>) -> Result<Box<dyn Target>, Failure> {
        let point = match at {
            Some(at) => CGPoint::new(at.x, at.y),
            None => pointer_location()?,
        };
        Ok(Box::new(Spot::at(point)?))
    }

    fn wheel(&self, pixels: i32) -> Result<(), Failure> {
        // Positive wheel values move the content back up, hence the sign. The event gets no
        // position: the system delivers it under the pointer, and setting one moves the pointer.
        let event = CGEvent::new_scroll_wheel_event2(None, CGScrollEventUnit::Pixel, 1, -pixels, 0, 0)
            .ok_or_else(|| Failure::from("无法生成滚轮事件"))?;
        // Events posted at the HID tap were not delivered on macOS 27.0.1. These were.
        CGEvent::post(CGEventTapLocation::SessionEventTap, Some(&event));
        Ok(())
    }

    fn stream(
        &self,
        screen: Screen,
        edge: u32,
        sink: openskydive_platform::VideoSink,
    ) -> BoxFuture<'static, Result<openskydive_platform::VideoStream, Failure>> {
        Box::pin(capture::open(screen, edge, sink))
    }

    fn look(&self, edge: u32) -> BoxFuture<'static, Result<Frame, Failure>> {
        // Decided now, not when the future is first polled: the pointer is where it is at the call.
        let display = pointer_location().and_then(display_at);
        Box::pin(async move {
            let display = display?;
            let bounds = CGDisplayBounds(display);
            let (width, height) = capture::fit(bounds.size.width, bounds.size.height, edge);
            let output = Output {
                width,
                height,
                cursor: true,
                quality: 0.6,
            };
            let jpeg = capture::capture(display, bounds, output).await?;
            Ok(Frame {
                jpeg,
                screen: screen(display, bounds),
            })
        })
    }
}

fn screen(display: CGDirectDisplayID, bounds: CGRect) -> Screen {
    Screen {
        id: u64::from(display),
        area: Rect {
            x: bounds.origin.x,
            y: bounds.origin.y,
            width: bounds.size.width,
            height: bounds.size.height,
        },
    }
}

fn pointer_location() -> Result<CGPoint, Failure> {
    CGEvent::new(None)
        .map(|event| CGEvent::location(Some(&event)))
        .ok_or_else(|| Failure::from("未找到指针"))
}

/// The display under a point and the part of it a capture around the point covers.
fn region_at(point: CGPoint) -> Result<(CGDirectDisplayID, CGRect), Failure> {
    let display = display_at(point)?;
    Ok((display, intersection(around(point), CGDisplayBounds(display))))
}

/// The area a capture around a point covers before it is clipped to a display.
fn around(point: CGPoint) -> CGRect {
    CGRect::new(
        CGPoint::new(
            point.x.floor() - REGION_WIDTH / 2.0,
            point.y.floor() - REGION_HEIGHT / 2.0,
        ),
        CGSize::new(REGION_WIDTH, REGION_HEIGHT),
    )
}

/// A picture of a region of a display, twice the points, as sharp as a retina display shows them.
fn capture_region(display: CGDirectDisplayID, rect: CGRect) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
    let output = Output {
        width: rect.size.width as usize * 2,
        height: rect.size.height as usize * 2,
        cursor: false,
        quality: 0.8,
    };
    capture::capture(display, rect, output)
}

fn display_at(point: CGPoint) -> Result<CGDirectDisplayID, Failure> {
    let mut display = 0;
    let mut count = 0;
    // SAFETY: both out-pointers address live locals and the capacity is one display.
    let found = unsafe { CGGetDisplaysWithPoint(point, 1, &mut display, &mut count) };
    if found != CGError::Success || count == 0 {
        return Err("未找到目标屏幕".into());
    }
    Ok(display)
}

/// The control under the pointer when it was sampled, with what identifies it later.
struct Anchor {
    element: Element,
    bounds: Option<CGRect>,
    caption: String,
}

struct Spot {
    point: CGPoint,
    rect: CGRect,
    display: CGDirectDisplayID,
    window: Option<CGWindowID>,
    anchor: Option<Anchor>,
    description: String,
}

impl Spot {
    /// Samples what is under a global point.
    fn at(point: CGPoint) -> Result<Self, Failure> {
        let (display, rect) = region_at(point)?;
        let window = top_window(point);
        let anchor = Element::at(point).map(|element| Anchor {
            bounds: element.frame(),
            caption: element.caption(),
            element,
        });
        let description = match &anchor {
            Some(anchor) => {
                if anchor.element.is_secure() {
                    return Err("不采集密码框".into());
                }
                let pid = anchor.element.pid();
                if pid == Some(std::process::id() as i32) {
                    return Err("请将指针移到其他窗口后再取点".into());
                }
                let app = pid
                    .and_then(NSRunningApplication::runningApplicationWithProcessIdentifier)
                    .and_then(|app| app.localizedName())
                    .map_or_else(|| "目标窗口".to_owned(), |name| name.to_string());
                format!("{app} · {}", anchor.caption)
            }
            None => format!("屏幕位置 ({}, {})", point.x as i64, point.y as i64),
        };
        Ok(Self {
            point,
            rect,
            display,
            window,
            anchor,
            description,
        })
    }
}

impl Target for Spot {
    fn point(&self) -> Point {
        Point {
            x: self.point.x,
            y: self.point.y,
        }
    }

    fn region(&self) -> Rect {
        Rect {
            x: self.rect.origin.x,
            y: self.rect.origin.y,
            width: self.rect.size.width,
            height: self.rect.size.height,
        }
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
        capture_region(self.display, self.rect)
    }

    fn perform(&self, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure> {
        let stale = || Failure::from("目标已改变或无法核验，请开启辅助功能并重新取点");
        let (Some(anchor), Some(window)) = (&self.anchor, self.window) else {
            return Err(stale());
        };
        let Some(bounds) = anchor.bounds else {
            return Err(stale());
        };
        if top_window(self.point) != Some(window) {
            return Err(stale());
        }
        let current = Element::at(self.point).ok_or_else(stale)?;
        if !anchor.element.same(&current)
            || current.frame() != Some(bounds)
            || current.caption() != anchor.caption
            || current.is_secure()
        {
            return Err(stale());
        }

        act(current, input, permit)
    }
}

/// Performs one action on a control that was already verified to be the sampled one.
pub(crate) fn act(current: Element, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure> {
    let observed;
    let before;
    let result = match input {
        Input::Click => {
            observed = current;
            before = observed.attribute(ax::VALUE);
            permit.commit()?;
            observed.perform(ax::PRESS)
        }
        Input::Type(text) => {
            let route = current
                .string(ax::ROLE)
                .and_then(|role| ax::TextInput::supported(&role, |name| current.settable(name)))
                .ok_or_else(|| Failure::from("仅支持可编辑文本控件"))?;
            observed = current;
            let insertion = CFString::from_str(text);
            before = observed.attribute(ax::VALUE);
            let attribute = route
                .attribute(before.as_deref())
                .ok_or_else(|| Failure::from("无法安全插入，未改写原文。请先在输入框中放置光标，再重新读取或取点"))?;
            permit.commit()?;
            observed.set(attribute, &insertion)
        }
        Input::ScrollUp | Input::ScrollDown => {
            observed = vertical_scroll_bar(current).ok_or_else(|| Failure::from("未找到可访问的滚动条"))?;
            before = observed.attribute(ax::VALUE);
            let action = if input == Input::ScrollUp {
                ax::DECREMENT
            } else {
                ax::INCREMENT
            };
            // AppKit scrollers often expose a writable numeric value rather than
            // AXIncrement/AXDecrement. Choose one route *before* spending the permit.
            if observed.actions().iter().any(|name| name == action) {
                permit.commit()?;
                observed.perform(action)
            } else {
                let value = before
                    .as_deref()
                    .and_then(|value| value.downcast_ref::<CFNumber>())
                    .and_then(CFNumber::as_f64)
                    .filter(|_| observed.settable(ax::VALUE))
                    .ok_or_else(|| Failure::from("滚动条不支持此方向的操作"))?;
                let bound = |name| observed.attribute(name)?.downcast_ref::<CFNumber>()?.as_f64();
                let min = bound("AXMinValue").unwrap_or(0.0);
                let max = bound("AXMaxValue").unwrap_or(1.0);
                let next = scroll_step(value, min, max, input == Input::ScrollUp)?;
                permit.commit()?;
                observed.set(ax::VALUE, &CFNumber::new_f64(next))
            }
        }
    };
    if result != AXError::Success {
        return Err(Failure(format!("控件未接受该操作（AX {}）", result.0)));
    }
    let changed = matches!((before, observed.attribute(ax::VALUE)), (Some(before), Some(after)) if *before != *after);
    Ok(if changed {
        Performed::Observed
    } else {
        Performed::Accepted
    })
}

/// One twentieth of the documented range, without ever wrapping past an edge.
fn scroll_step(value: f64, min: f64, max: f64, up: bool) -> Result<f64, Failure> {
    let step = (max - min) / 20.0;
    if !step.is_finite() || step <= 0.0 || !(min..=max).contains(&value) {
        return Err("无法核对滚动条的范围".into());
    }
    let next = if up { value - step } else { value + step }.clamp(min, max);
    if next == value {
        return Err("已到滚动区域边缘".into());
    }
    Ok(next)
}

/// The nearest vertical scroll bar of the control or of one of its first 15 ancestors.
fn vertical_scroll_bar(control: Element) -> Option<Element> {
    let mut ancestor = control;
    for _ in 0..15 {
        if let Some(bar) = ancestor.attribute("AXVerticalScrollBar") {
            return Element::from_value(bar);
        }
        ancestor = ancestor.element("AXParent")?;
    }
    None
}

pub(crate) fn intersection(a: CGRect, b: CGRect) -> CGRect {
    let left = a.origin.x.max(b.origin.x);
    let top = a.origin.y.max(b.origin.y);
    let right = (a.origin.x + a.size.width).min(b.origin.x + b.size.width);
    let bottom = (a.origin.y + a.size.height).min(b.origin.y + b.size.height);
    CGRect::new(
        CGPoint::new(left, top),
        CGSize::new((right - left).max(0.0), (bottom - top).max(0.0)),
    )
}

/// The frontmost normal-layer window under a point, in front-to-back order of the window server.
fn top_window(point: CGPoint) -> Option<CGWindowID> {
    let windows = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    )?;
    // SAFETY: the window server documents an array of dictionaries keyed by strings.
    let windows = unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(windows) };
    // SAFETY: constants exported by CoreGraphics.
    let (layer_key, bounds_key, number_key) = unsafe { (kCGWindowLayer, kCGWindowBounds, kCGWindowNumber) };
    windows.iter().find_map(|row| {
        let layer = row.get(layer_key)?.downcast::<CFNumber>().ok()?.as_i32()?;
        if layer != 0 {
            return None;
        }
        let bounds = row.get(bounds_key)?.downcast::<CFDictionary>().ok()?;
        let mut frame = CGRect::ZERO;
        // SAFETY: `frame` is a valid out-pointer and the dictionary is a window bounds dictionary.
        if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(&bounds), &mut frame) } {
            return None;
        }
        let inside = point.x >= frame.origin.x
            && point.x < frame.origin.x + frame.size.width
            && point.y >= frame.origin.y
            && point.y < frame.origin.y + frame.size.height;
        if !inside {
            return None;
        }
        let number = row.get(number_key)?.downcast::<CFNumber>().ok()?.as_i64()?;
        CGWindowID::try_from(number).ok()
    })
}

#[cfg(test)]
mod tests {
    use objc2::AnyThread;
    use objc2_app_kit::NSBitmapImageRep;
    use objc2_foundation::NSData;
    use openskydive_platform::Pointer;

    use super::Desktop;
    use crate::capture::testing::block_on;

    #[test]
    fn scroll_values_are_bounded_and_cannot_cross_an_edge() {
        use super::scroll_step;
        assert_eq!(scroll_step(0.99, 0., 1., false), Ok(1.));
        assert_eq!(scroll_step(110., 100., 500., true), Ok(100.));
        assert_eq!(scroll_step(110., 100., 500., false), Ok(130.));
        assert!(scroll_step(0., 0., 1., true).is_err());
        assert!(scroll_step(2., 0., 1., false).is_err());
        assert!(scroll_step(0., 0., f64::NAN, false).is_err());
    }

    /// Needs screen recording permission for the terminal running the tests.
    #[test]
    #[ignore = "captures the real display"]
    fn looking_at_the_real_display_gives_a_jpeg_within_the_edge() {
        let frame = block_on(Desktop.look(1280)).expect("a picture of the display");
        assert_eq!(frame.jpeg[..2], [0xFF, 0xD8], "not a JPEG");
        let data = NSData::with_bytes(&frame.jpeg);
        let bitmap = NSBitmapImageRep::initWithData(NSBitmapImageRep::alloc(), &data).expect("a decodable image");
        let (width, height) = (bitmap.pixelsWide() as f64, bitmap.pixelsHigh() as f64);
        eprintln!(
            "{width} x {height} pixels of {:?}, {} bytes",
            frame.screen.area,
            frame.jpeg.len()
        );
        assert!(width.max(height) <= 1280.0);
        let (shown, wanted) = (width / height, frame.screen.area.width / frame.screen.area.height);
        assert!((shown / wanted - 1.0).abs() < 0.01, "aspect {shown} against {wanted}");
    }
}
