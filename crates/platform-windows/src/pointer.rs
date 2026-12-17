// SPDX-License-Identifier: GPL-3.0-only

//! Sampling what is under the mouse pointer and acting on it later.

use std::path::Path;

use openskydive_core::Failure;
use openskydive_platform::{BoxFuture, Frame, Input, Performed, Permit, Point, Pointer, Rect, Target, WindowTree};
use windows::Win32::Foundation::{POINT, RECT};
use windows::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONULL, MONITORINFO, MonitorFromPoint};
use windows::Win32::System::Threading::{
    GetCurrentProcessId, OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Accessibility::{IUIAutomation, IUIAutomationElement};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_WHEEL, MOUSEINPUT, SendInput,
};
use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetCursorPos, WHEEL_DELTA, WindowFromPoint};
use windows::core::{Owned, PWSTR};

use crate::{Windows, action, capture, com, tree, uia};

/// Width and height of the sampled region in logical units, before scaling by the monitor DPI.
const REGION_WIDTH: f64 = 520.0;
const REGION_HEIGHT: f64 = 300.0;
const BASE_DPI: f64 = 96.0;

const CHANGED: &str = "目标已改变或无法核验，请重新取点";
/// How far most applications move for one notch of the wheel, in pixels.
const NOTCH_PIXELS: i32 = 100;

/// The control that was under the pointer, with what is needed to recognize it again.
struct Control {
    automation: IUIAutomation,
    element: IUIAutomationElement,
    bounds: Option<RECT>,
    caption: String,
}

// SAFETY: both interfaces come from a UI Automation client created in a multithreaded apartment
// (`com::init`), where the client proxies are free-threaded and may be used and released from any
// thread that is itself in a COM apartment. `Sampled::drop` enters one before releasing them.
unsafe impl Send for Control {}

struct Sampled {
    point: Point,
    region: Rect,
    region_pixels: RECT,
    description: String,
    cursor: POINT,
    /// The top-level window under the pointer, as a handle value so the struct stays `Send`.
    root: Option<isize>,
    control: Option<Control>,
}

impl Drop for Sampled {
    fn drop(&mut self) {
        // Releasing the interfaces needs a COM apartment on whichever thread drops the target.
        com::init();
    }
}

fn root_window(at: POINT) -> Option<isize> {
    // SAFETY: plain window lookups by screen position; null results are handled.
    let window = unsafe { WindowFromPoint(at) };
    if window.0.is_null() {
        return None;
    }
    // SAFETY: `window` was just returned by the system.
    let root = unsafe { GetAncestor(window, GA_ROOT) };
    (!root.0.is_null()).then_some(root.0 as isize)
}

pub(crate) fn executable_name(pid: u32) -> Option<String> {
    // SAFETY: opens a handle that `Owned` closes.
    let process = unsafe { Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?) };
    let mut buffer = [0u16; 1024];
    let mut len = buffer.len() as u32;
    // SAFETY: `buffer` holds `len` UTF-16 units and the call updates `len` to the written length.
    unsafe { QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, PWSTR(buffer.as_mut_ptr()), &mut len) }.ok()?;
    let path = String::from_utf16_lossy(&buffer[..len as usize]);
    Path::new(&path)
        .file_stem()
        .map(|name| name.to_string_lossy().into_owned())
}

/// Region around the pointer, in virtual-screen pixels, clipped to the monitor under it.
fn region_around(cursor: POINT) -> Result<RECT, Failure> {
    // SAFETY: lookup by position; a null monitor is rejected below.
    let monitor = unsafe { MonitorFromPoint(cursor, MONITOR_DEFAULTTONULL) };
    let no_screen = || Failure::from("未找到目标屏幕");
    if monitor.0.is_null() {
        return Err(no_screen());
    }
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: `info.cbSize` is set and `info` outlives the call.
    if !unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
        return Err(no_screen());
    }
    let (mut dpi_x, mut dpi_y) = (0u32, 0u32);
    // SAFETY: both out-parameters are valid for writes.
    let dpi = match unsafe { GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y) } {
        Ok(()) if dpi_x > 0 => f64::from(dpi_x),
        // A monitor without a reported DPI is treated as unscaled rather than refusing to sample.
        _ => BASE_DPI,
    };
    let scale = dpi / BASE_DPI;
    let width = (REGION_WIDTH * scale).round() as i32;
    let height = (REGION_HEIGHT * scale).round() as i32;
    let left = cursor.x - width / 2;
    let top = cursor.y - height / 2;
    let screen = info.rcMonitor;
    Ok(RECT {
        left: left.max(screen.left),
        top: top.max(screen.top),
        right: (left + width).min(screen.right),
        bottom: (top + height).min(screen.bottom),
    })
}

fn cursor_position() -> Result<POINT, Failure> {
    let mut cursor = POINT::default();
    // SAFETY: `cursor` is valid for writes.
    unsafe { GetCursorPos(&mut cursor) }.map_err(|_| Failure::from("未找到指针"))?;
    Ok(cursor)
}

impl Pointer for Windows {
    fn activity(&self) -> Result<u64, Failure> {
        Err("Windows 暂不支持实时接管检测".into())
    }

    fn position(&self) -> Result<Point, Failure> {
        let cursor = cursor_position()?;
        Ok(Point {
            x: f64::from(cursor.x),
            y: f64::from(cursor.y),
        })
    }

    fn window(&self, at: Point) -> Result<WindowTree, Failure> {
        tree::scan(at)
    }

    fn sample(&self, at: Option<Point>) -> Result<Box<dyn Target>, Failure> {
        com::init();
        let cursor = match at {
            Some(point) => POINT {
                x: point.x.round() as i32,
                y: point.y.round() as i32,
            },
            None => cursor_position()?,
        };
        let region = region_around(cursor)?;
        let root = root_window(cursor);
        let automation =
            uia::automation().map_err(|error| Failure(format!("无法使用界面自动化（{}）", uia::hex(&error))))?;

        let mut control = None;
        let mut description = format!("屏幕位置 ({}, {})", cursor.x, cursor.y);
        if let Some(element) = uia::element_at(&automation, cursor) {
            if uia::is_password(&element) {
                return Err(Failure::from("不采集密码框"));
            }
            // An element whose owner cannot be read is dropped: it can neither be vouched for
            // as foreign nor driven later, so the sample falls back to the position alone.
            if let Some(pid) = uia::process_id(&element) {
                // SAFETY: no preconditions.
                if pid == unsafe { GetCurrentProcessId() } {
                    return Err(Failure::from("请将指针移到其他窗口后再取点"));
                }
                let caption = uia::caption(&element);
                let app = executable_name(pid).unwrap_or_else(|| "目标窗口".into());
                description = format!("{app} · {caption}");
                control = Some(Control {
                    bounds: uia::bounds(&element),
                    caption,
                    automation,
                    element,
                });
            }
        }

        Ok(Box::new(Sampled {
            point: Point {
                x: f64::from(cursor.x),
                y: f64::from(cursor.y),
            },
            region: Rect {
                x: f64::from(region.left),
                y: f64::from(region.top),
                width: f64::from(region.right - region.left),
                height: f64::from(region.bottom - region.top),
            },
            region_pixels: region,
            description,
            cursor,
            root,
            control,
        }))
    }

    fn wheel(&self, pixels: i32) -> Result<(), Failure> {
        // A positive wheel delta moves the content back up, hence the sign.
        let delta = -pixels * WHEEL_DELTA as i32 / NOTCH_PIXELS;
        let input = INPUT {
            r#type: INPUT_MOUSE,
            Anonymous: INPUT_0 {
                mi: MOUSEINPUT {
                    mouseData: delta as u32,
                    dwFlags: MOUSEEVENTF_WHEEL,
                    ..Default::default()
                },
            },
        };
        // SAFETY: one initialized input of the size passed.
        if unsafe { SendInput(&[input], size_of::<INPUT>() as i32) } == 1 {
            Ok(())
        } else {
            Err("系统未接受滚轮输入".into())
        }
    }

    // Only the realtime model session looks at a whole display, and it cannot start here
    // without a microphone. See `Speech::record` in this crate.
    fn screen(&self) -> Result<openskydive_platform::Screen, Failure> {
        Err("Windows 版暂不支持实时模型".into())
    }

    fn look(&self, _edge: u32) -> BoxFuture<'static, Result<Frame, Failure>> {
        Box::pin(async { Err(Failure::from("Windows 版暂不支持实时模型")) })
    }
}

impl Sampled {
    /// The element under the pointer now, if it is still the sampled one.
    fn verified(&self) -> Result<(&Control, IUIAutomationElement), Failure> {
        let changed = || Failure::from(CHANGED);
        let (Some(root), Some(control)) = (self.root, &self.control) else {
            return Err(changed());
        };
        let bounds = control.bounds.ok_or_else(changed)?;
        if root_window(self.cursor) != Some(root) {
            return Err(changed());
        }
        let current = uia::element_at(&control.automation, self.cursor).ok_or_else(changed)?;
        let unchanged = uia::same_element(&control.automation, &control.element, &current)
            && uia::bounds(&current) == Some(bounds)
            && uia::caption(&current) == control.caption
            && !uia::is_password(&current);
        if unchanged {
            Ok((control, current))
        } else {
            Err(changed())
        }
    }
}

impl Target for Sampled {
    fn point(&self) -> Point {
        self.point
    }

    fn region(&self) -> Rect {
        self.region
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
        capture::capture(self.region_pixels)
    }

    fn perform(&self, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure> {
        com::init();
        let (control, current) = self.verified()?;
        action::perform(&control.automation, &current, input, permit)
    }
}
