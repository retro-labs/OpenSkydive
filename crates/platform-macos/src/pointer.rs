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
use openskydive_platform::{BoxFuture, Input, Performed, Point, Pointer, Rect, Target};

use crate::ax::{self, Element};
use crate::capture;

const REGION_WIDTH: f64 = 520.0;
const REGION_HEIGHT: f64 = 300.0;

pub(crate) struct Desktop;

impl Pointer for Desktop {
    fn sample(&self) -> Result<Box<dyn Target>, Failure> {
        Ok(Box::new(Spot::sample()?))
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
    fn sample() -> Result<Self, Failure> {
        let point = CGEvent::new(None)
            .map(|event| CGEvent::location(Some(&event)))
            .ok_or_else(|| Failure::from("未找到指针"))?;
        let mut display = 0;
        let mut count = 0;
        // SAFETY: both out-pointers address live locals and the capacity is one display.
        let found = unsafe { CGGetDisplaysWithPoint(point, 1, &mut display, &mut count) };
        if found != CGError::Success || count == 0 {
            return Err("未找到目标屏幕".into());
        }
        let window = top_window(point);
        let region = CGRect::new(
            CGPoint::new(
                point.x.floor() - REGION_WIDTH / 2.0,
                point.y.floor() - REGION_HEIGHT / 2.0,
            ),
            CGSize::new(REGION_WIDTH, REGION_HEIGHT),
        );
        let rect = intersection(region, CGDisplayBounds(display));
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
        capture::capture(self.display, self.rect)
    }

    fn perform(&self, input: Input<'_>) -> Result<Performed, Failure> {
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

        let observed;
        let before;
        let result = match input {
            Input::Click => {
                observed = current;
                before = observed.attribute(ax::VALUE);
                observed.perform(ax::PRESS)
            }
            Input::Type(text) => {
                let editable = current
                    .string(ax::ROLE)
                    .is_some_and(|role| ax::TEXT_ROLES.contains(&role.as_str()));
                if !editable {
                    return Err("仅支持可编辑文本控件".into());
                }
                observed = current;
                before = observed.attribute(ax::VALUE);
                observed.set("AXSelectedText", &CFString::from_str(text))
            }
            Input::ScrollUp | Input::ScrollDown => {
                observed = vertical_scroll_bar(current).ok_or_else(|| Failure::from("未找到可访问的滚动条"))?;
                before = observed.attribute(ax::VALUE);
                let action = if input == Input::ScrollUp {
                    ax::DECREMENT
                } else {
                    ax::INCREMENT
                };
                observed.perform(action)
            }
        };
        if result != AXError::Success {
            return Err(Failure(format!("控件未接受该操作（AX {}）", result.0)));
        }
        let changed =
            matches!((before, observed.attribute(ax::VALUE)), (Some(before), Some(after)) if *before != *after);
        Ok(if changed {
            Performed::Observed
        } else {
            Performed::Accepted
        })
    }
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

fn intersection(a: CGRect, b: CGRect) -> CGRect {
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
