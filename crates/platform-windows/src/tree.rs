// SPDX-License-Identifier: GPL-3.0-only

//! Offline control access: reads the external window under a point as a bounded, numbered list of
//! labelled controls, and later drives exactly one of them.
//!
//! The window is the top-level window that is topmost at the point once this application's own
//! windows, click-through overlays, minimized and cloaked windows are ignored. Every listed
//! control keeps its UI Automation element from the traversal; the position of its bounds is used
//! only to prove, right before an action, that nothing else has come to cover it.

use std::ffi::c_void;
use std::sync::Arc;
use std::time::{Duration, Instant};

use openskydive_core::{DesktopAction, Failure};
use openskydive_platform::{
    BoxFuture, Control, Editor, Input, Performed, Permit, Point, Rect, TREE_DEPTH, TREE_LIMIT, Target, WindowTree,
};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationScrollPattern,
    IUIAutomationTreeWalker, IUIAutomationValuePattern, UIA_AppBarControlTypeId, UIA_ButtonControlTypeId,
    UIA_CONTROLTYPE_ID, UIA_CalendarControlTypeId, UIA_CheckBoxControlTypeId, UIA_ComboBoxControlTypeId,
    UIA_CustomControlTypeId, UIA_DataGridControlTypeId, UIA_DataItemControlTypeId, UIA_DocumentControlTypeId,
    UIA_EditControlTypeId, UIA_GroupControlTypeId, UIA_HeaderControlTypeId, UIA_HeaderItemControlTypeId,
    UIA_HyperlinkControlTypeId, UIA_ImageControlTypeId, UIA_InvokePatternId, UIA_ListControlTypeId,
    UIA_ListItemControlTypeId, UIA_MenuBarControlTypeId, UIA_MenuControlTypeId, UIA_MenuItemControlTypeId,
    UIA_PATTERN_ID, UIA_PaneControlTypeId, UIA_ProgressBarControlTypeId, UIA_RadioButtonControlTypeId,
    UIA_ScrollBarControlTypeId, UIA_ScrollPatternId, UIA_SemanticZoomControlTypeId, UIA_SeparatorControlTypeId,
    UIA_SliderControlTypeId, UIA_SpinnerControlTypeId, UIA_SplitButtonControlTypeId, UIA_StatusBarControlTypeId,
    UIA_TabControlTypeId, UIA_TabItemControlTypeId, UIA_TableControlTypeId, UIA_TextControlTypeId,
    UIA_ThumbControlTypeId, UIA_TitleBarControlTypeId, UIA_ToolBarControlTypeId, UIA_ToolTipControlTypeId,
    UIA_TreeControlTypeId, UIA_TreeItemControlTypeId, UIA_ValuePatternId, UIA_WindowControlTypeId,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
    WINDOW_EX_STYLE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
};
use windows::core::{BOOL, Interface};

use crate::{action, com, pointer, uia};

/// Wall-clock budget of one traversal. What is not reached by then is reported as truncated.
const SCAN_BUDGET: Duration = Duration::from_secs(3);
/// Longest a single cross-process call of a traversal may block on a slow application.
const CALL_LIMIT_MS: u32 = 1500;
const NAME_CHARS: usize = 120;
const TITLE_CHARS: usize = 120;
/// How many ancestors of the element under a control's center are searched for that control.
const PARENT_STEPS: usize = 64;

const NO_WINDOW: &str = "指针下没有可读取的其他窗口";
const STALE: &str = "窗口或控件已改变，请重新读取窗口";
const COVERED: &str = "目标已被其他内容遮挡，请重新读取窗口";
const UNSUPPORTED: &str = "该控件不支持此操作";
const SECURE: &str = "不采集密码框";

/// The window a scan read, shared by all of its controls.
struct Window {
    automation: IUIAutomation,
    /// The top-level window handle as a value, so the struct stays free of raw handles.
    handle: isize,
    /// Owner of the window, to notice a handle that was recycled for another application.
    pid: u32,
    frame: RECT,
}

// SAFETY: the client comes from a UI Automation instance created in a multithreaded apartment
// (`com::init`), whose proxies are free-threaded and may be used and released from any thread that
// is itself in a COM apartment. `Drop` enters one before the interface is released.
unsafe impl Send for Window {}
// SAFETY: as above; a target is only ever used by one thread at a time anyway.
unsafe impl Sync for Window {}

impl Drop for Window {
    fn drop(&mut self) {
        com::init();
    }
}

impl Window {
    fn hwnd(&self) -> HWND {
        HWND(self.handle as *mut c_void)
    }
}

/// One listed control with everything needed to recognize it again.
#[derive(Clone)]
struct Node {
    window: Arc<Window>,
    element: IUIAutomationElement,
    /// Bounds as the system reported them at scan time.
    bounds: RECT,
    /// `bounds` clipped to the window frame; its center is the point that is hit-tested.
    visible: RECT,
    caption: String,
    description: String,
    actions: Vec<DesktopAction>,
    point: Point,
    region: Rect,
}

// SAFETY: see `Window`. The element is released after `Drop` entered a COM apartment.
unsafe impl Send for Node {}

impl Drop for Node {
    fn drop(&mut self) {
        com::init();
    }
}

impl Node {
    /// Whether `hit`, the element at the control's center, is the control or inside it.
    fn reaches(&self, hit: IUIAutomationElement) -> bool {
        let automation = &self.window.automation;
        let Ok(walker) = uia::control_walker(automation) else {
            return false;
        };
        let mut current = hit;
        for _ in 0..PARENT_STEPS {
            if uia::same_element(automation, &self.element, &current) {
                return true;
            }
            match uia::parent(&walker, &current) {
                Some(parent) => current = parent,
                None => return false,
            }
        }
        false
    }

    /// Fails unless the scanned window, control, bounds and caption are all still what they were
    /// and the control's center is still visible through the topmost other window.
    fn verify(&self) -> Result<(), Failure> {
        let stale = || Failure::from(STALE);
        let window = &*self.window;
        let mut owner = 0u32;
        // SAFETY: a handle value is only looked up. A destroyed window reports no owner.
        unsafe { GetWindowThreadProcessId(window.hwnd(), Some(&mut owner)) };
        if owner != window.pid {
            return Err(stale());
        }
        let center = center(self.visible);
        match window_at(center) {
            Some(found) if found.handle == window.handle && found.frame == window.frame => {}
            _ => return Err(Failure::from(COVERED)),
        }
        let element = &self.element;
        if uia::bounds(element) != Some(self.bounds) || uia::caption(element) != self.caption {
            return Err(stale());
        }
        if uia::is_password(element) {
            return Err(Failure::from(SECURE));
        }
        if !uia::is_enabled(element) || uia::is_offscreen(element) {
            return Err(stale());
        }
        let hit = uia::element_at(&window.automation, center).ok_or_else(|| Failure::from(COVERED))?;
        if uia::is_password(&hit) {
            return Err(Failure::from(SECURE));
        }
        if self.reaches(hit) {
            Ok(())
        } else {
            Err(Failure::from(COVERED))
        }
    }
}

impl Node {
    fn editable(&self) -> Result<IUIAutomationValuePattern, Failure> {
        com::init();
        self.verify()?;
        uia::pattern::<IUIAutomationValuePattern>(&self.element, UIA_ValuePatternId)
            .ok()
            .flatten()
            .filter(|p| uia::is_read_only(p).is_ok_and(|flag| !flag))
            .ok_or_else(|| Failure::from("输入框不可编辑，请重新读取"))
    }
}

impl Editor for Node {
    fn value(&self) -> Result<String, Failure> {
        let old = uia::value(&self.editable()?).map_err(|_| Failure::from("无法核对输入框原文，不会改写"))?;
        if old.len() > 1000 {
            return Err("仅支持 500 字以内的单行输入框".into());
        }
        String::from_utf16(&old).map_err(|_| Failure::from("无法核对输入框原文，不会改写"))
    }

    fn replace(&self, before: &str, text: &str, permit: &Permit) -> Result<Performed, Failure> {
        let pattern = self.editable()?;
        let next = windows::core::BSTR::from(text);
        if !uia::value(&pattern).is_ok_and(|v| v.iter().copied().eq(before.encode_utf16())) {
            return Err("输入框内容已变化，请重新预览".into());
        }
        permit.commit()?;
        uia::set_value(&pattern, &next).map_err(|_| Failure::from("输入框未接受替换，请核对原窗口"))?;
        Ok(if uia::value(&pattern).is_ok_and(|v| *v == *next) {
            Performed::Observed
        } else {
            Performed::Accepted
        })
    }
}

impl Target for Node {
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
        Box::pin(async { Err(Failure::from("窗口控件不提供截图")) })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        if !self.actions.contains(&DesktopAction::Replace) {
            return None;
        }
        com::init();
        Some(Box::new(self.clone()))
    }

    fn perform(&self, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure> {
        com::init();
        let wanted = match input {
            Input::Click => DesktopAction::Click,
            Input::Type(_) => DesktopAction::Type,
            Input::ScrollUp => DesktopAction::ScrollUp,
            Input::ScrollDown => DesktopAction::ScrollDown,
        };
        if !self.actions.contains(&wanted) {
            return Err(Failure::from(UNSUPPORTED));
        }
        self.verify()?;
        action::perform(&self.window.automation, &self.element, input, permit)
    }
}

/// A top-level window found at a point.
#[derive(Clone, Copy)]
struct Found {
    handle: isize,
    pid: u32,
    /// The visible frame, without the invisible resize borders.
    frame: RECT,
}

struct Probe {
    point: POINT,
    own: u32,
    found: Option<Found>,
}

fn contains(rect: RECT, point: POINT) -> bool {
    point.x >= rect.left && point.x < rect.right && point.y >= rect.top && point.y < rect.bottom
}

fn intersect(a: RECT, b: RECT) -> Option<RECT> {
    let both = RECT {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (both.left < both.right && both.top < both.bottom).then_some(both)
}

fn center(rect: RECT) -> POINT {
    POINT {
        x: rect.left + (rect.right - rect.left) / 2,
        y: rect.top + (rect.bottom - rect.top) / 2,
    }
}

fn rect(rect: RECT) -> Rect {
    Rect {
        x: f64::from(rect.left),
        y: f64::from(rect.top),
        width: f64::from(rect.right - rect.left),
        height: f64::from(rect.bottom - rect.top),
    }
}

fn frame_bounds(window: HWND) -> Option<RECT> {
    let mut frame = RECT::default();
    // SAFETY: `frame` is valid for writes of the size passed.
    let dwm = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut frame).cast(),
            size_of::<RECT>() as u32,
        )
    };
    // SAFETY: `frame` is valid for writes.
    if dwm.is_err() && unsafe { GetWindowRect(window, &mut frame) }.is_err() {
        return None;
    }
    Some(frame)
}

fn candidate(window: HWND, point: POINT, own: u32) -> Option<Found> {
    // SAFETY: the handle comes from the enumeration; each call tolerates a window that just went away.
    if !unsafe { IsWindowVisible(window) }.as_bool() || unsafe { IsIconic(window) }.as_bool() {
        return None;
    }
    let mut pid = 0u32;
    // SAFETY: `pid` is valid for writes.
    unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
    if pid == 0 || pid == own {
        return None;
    }
    // SAFETY: see above.
    let style = WINDOW_EX_STYLE(unsafe { GetWindowLongPtrW(window, GWL_EXSTYLE) } as u32);
    let click_through = WS_EX_LAYERED | WS_EX_TRANSPARENT;
    if (style & click_through) == click_through {
        return None;
    }
    let mut cloaked = 0u32;
    // SAFETY: `cloaked` is valid for writes of the size passed.
    let read = unsafe {
        DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        )
    };
    if read.is_ok() && cloaked != 0 {
        return None;
    }
    let frame = frame_bounds(window)?;
    contains(frame, point).then_some(Found {
        handle: window.0 as isize,
        pid,
        frame,
    })
}

unsafe extern "system" fn probe_window(window: HWND, param: LPARAM) -> BOOL {
    // SAFETY: `param` is the address of the `Probe` that `window_at` keeps alive for the whole
    // enumeration, and the enumeration runs on the calling thread.
    let probe = unsafe { &mut *(param.0 as *mut Probe) };
    match candidate(window, probe.point, probe.own) {
        Some(found) => {
            probe.found = Some(found);
            false.into()
        }
        None => true.into(),
    }
}

/// The topmost window at `point` that is not ours. Enumeration runs from the top of the z-order.
fn window_at(point: POINT) -> Option<Found> {
    let mut probe = Probe {
        point,
        // SAFETY: no preconditions.
        own: unsafe { GetCurrentProcessId() },
        found: None,
    };
    // SAFETY: the callback only touches `probe`, which outlives the call. Stopping the enumeration
    // early makes the call report failure, which is expected and carries no information.
    let _ = unsafe { EnumWindows(Some(probe_window), LPARAM((&raw mut probe) as isize)) };
    probe.found
}

/// UIA exposes capabilities through patterns. The type only determines which
/// patterns to ask for and whether the node can safely be traversed.
#[derive(Clone, Copy, Default)]
struct Profile {
    role: &'static str,
    structural: bool,
    passive: bool,
    scroll: bool,
    edit: bool,
    opaque: bool,
    skip: bool,
}

impl Profile {
    fn of(kind: UIA_CONTROLTYPE_ID) -> Self {
        // Use SDK constants as data, including their original mixed-case names.
        const PLAIN: Profile = Profile {
            role: "",
            structural: false,
            passive: false,
            scroll: false,
            edit: false,
            opaque: false,
            skip: false,
        };
        const PANEL: Profile = Profile {
            structural: true,
            scroll: true,
            ..PLAIN
        };
        const HEADER: Profile = Profile {
            structural: true,
            ..PLAIN
        };
        const LIST: Profile = Profile { scroll: true, ..PLAIN };
        const FIELD: Profile = Profile {
            edit: true,
            opaque: true,
            ..PLAIN
        };
        const PASSIVE: Profile = Profile { passive: true, ..PLAIN };
        const SKIP: Profile = Profile { skip: true, ..PLAIN };
        const TYPES: &[(UIA_CONTROLTYPE_ID, &str, Profile)] = &[
            (UIA_ButtonControlTypeId, "按钮", PLAIN),
            (UIA_TextControlTypeId, "文本", PASSIVE),
            (UIA_GroupControlTypeId, "分组", PANEL),
            (UIA_PaneControlTypeId, "面板", PANEL),
            (UIA_EditControlTypeId, "输入框", FIELD),
            (UIA_WindowControlTypeId, "窗口", PANEL),
            (UIA_SemanticZoomControlTypeId, "语义缩放", PANEL),
            (UIA_CustomControlTypeId, "自定义控件", Profile { edit: true, ..PANEL }),
            (UIA_AppBarControlTypeId, "应用栏", HEADER),
            (UIA_TitleBarControlTypeId, "标题栏", HEADER),
            (UIA_HeaderControlTypeId, "表头", HEADER),
            (UIA_ComboBoxControlTypeId, "下拉框", FIELD),
            (UIA_DocumentControlTypeId, "文档", Profile { edit: true, ..LIST }),
            (UIA_DataGridControlTypeId, "数据表格", LIST),
            (UIA_ListControlTypeId, "列表", LIST),
            (UIA_TableControlTypeId, "表格", LIST),
            (UIA_TreeControlTypeId, "树", LIST),
            (UIA_ImageControlTypeId, "图片", PASSIVE),
            (UIA_ProgressBarControlTypeId, "进度条", PASSIVE),
            (UIA_ToolTipControlTypeId, "提示", PASSIVE),
            (UIA_ScrollBarControlTypeId, "", SKIP),
            (UIA_SeparatorControlTypeId, "", SKIP),
            (UIA_ThumbControlTypeId, "", SKIP),
            (UIA_CalendarControlTypeId, "日历", PLAIN),
            (UIA_CheckBoxControlTypeId, "复选框", PLAIN),
            (UIA_DataItemControlTypeId, "数据项", PLAIN),
            (UIA_HeaderItemControlTypeId, "表头项", PLAIN),
            (UIA_HyperlinkControlTypeId, "链接", PLAIN),
            (UIA_ListItemControlTypeId, "列表项", PLAIN),
            (UIA_MenuControlTypeId, "菜单", PLAIN),
            (UIA_MenuBarControlTypeId, "菜单栏", PLAIN),
            (UIA_MenuItemControlTypeId, "菜单项", PLAIN),
            (UIA_RadioButtonControlTypeId, "单选按钮", PLAIN),
            (UIA_SliderControlTypeId, "滑块", PLAIN),
            (UIA_SpinnerControlTypeId, "步进器", PLAIN),
            (UIA_SplitButtonControlTypeId, "拆分按钮", PLAIN),
            (UIA_StatusBarControlTypeId, "状态栏", PLAIN),
            (UIA_TabControlTypeId, "标签栏", PLAIN),
            (UIA_TabItemControlTypeId, "标签页", PLAIN),
            (UIA_ToolBarControlTypeId, "工具栏", PLAIN),
            (UIA_TreeItemControlTypeId, "树节点", PLAIN),
        ];
        TYPES
            .iter()
            .find(|entry| entry.0 == kind)
            .map_or(PLAIN, |&(_, role, profile)| Self { role, ..profile })
    }
}

/// Collapses whitespace, drops control characters and cuts to `limit` characters.
fn clean(raw: &str, limit: usize) -> String {
    let mut out = String::new();
    for word in raw.split_whitespace() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.extend(word.chars().filter(|c| !c.is_control()));
        if out.chars().nth(limit).is_some() {
            break;
        }
    }
    if let Some((end, _)) = out.char_indices().nth(limit) {
        out.truncate(end);
    }
    out
}

fn supports<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> bool {
    uia::pattern::<T>(element, id).ok().flatten().is_some()
}

fn writable(element: &IUIAutomationElement) -> bool {
    uia::pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)
        .ok()
        .flatten()
        .is_some_and(|pattern| uia::is_read_only(&pattern).is_ok_and(|read_only| !read_only))
}

fn scrollable(element: &IUIAutomationElement) -> bool {
    uia::pattern::<IUIAutomationScrollPattern>(element, UIA_ScrollPatternId)
        .ok()
        .flatten()
        .is_some_and(|pattern| uia::vertically_scrollable(&pattern))
}

/// The inputs the control accepts now. Editable values are never read, only whether they can be set.
fn probe(element: &IUIAutomationElement, profile: Profile) -> Vec<DesktopAction> {
    let mut actions = Vec::new();
    if !uia::is_enabled(element) {
        return actions;
    }
    if supports::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId) {
        actions.push(DesktopAction::Click);
    }
    if profile.edit && writable(element) {
        actions.push(DesktopAction::Type);
        if uia::control_type(element) == Some(UIA_EditControlTypeId) {
            actions.push(DesktopAction::Replace);
        }
    }
    if profile.scroll && scrollable(element) {
        actions.push(DesktopAction::ScrollUp);
        actions.push(DesktopAction::ScrollDown);
    }
    actions
}

/// What the traversal learned about an element before deciding whether to list it.
#[derive(Clone, Copy)]
struct Seen {
    profile: Profile,
    /// Bounds as the system reported them.
    bounds: RECT,
    /// `bounds` clipped to the window frame.
    visible: RECT,
}

/// A control that was added to the list.
struct Listed {
    name: String,
    typable: bool,
}

struct Scan {
    window: Arc<Window>,
    walker: IUIAutomationTreeWalker,
    app: String,
    frame: RECT,
    deadline: Instant,
    visited: usize,
    truncated: bool,
    stopped: bool,
    controls: Vec<Control>,
}

impl Scan {
    /// Depth-first over the children of `parent`. `shown_depth` counts listed ancestors only, so
    /// skipped containers do not indent their content.
    fn walk(&mut self, parent: &IUIAutomationElement, native_depth: usize, shown_depth: usize, parent_name: &str) {
        let mut next = uia::first_child(&self.walker, parent);
        while let Some(element) = next {
            if self.visited >= TREE_LIMIT || Instant::now() >= self.deadline {
                self.truncated = true;
                self.stopped = true;
                return;
            }
            self.visited += 1;
            self.visit(&element, native_depth, shown_depth, parent_name);
            if self.stopped {
                return;
            }
            next = uia::next_sibling(&self.walker, &element);
        }
    }

    fn visit(&mut self, element: &IUIAutomationElement, native_depth: usize, shown_depth: usize, parent_name: &str) {
        // Hidden and secure elements are dropped together with everything below them.
        if uia::is_offscreen(element) || uia::is_password(element) {
            return;
        }
        let Some(kind) = uia::control_type(element) else {
            return;
        };
        let profile = Profile::of(kind);
        if profile.skip {
            return;
        }
        let Some(raw) = uia::bounds(element) else {
            return;
        };
        let visible = if raw.right > raw.left && raw.bottom > raw.top {
            match intersect(raw, self.frame) {
                Some(visible) => Some(visible),
                None => return,
            }
        } else {
            // Without an area of its own it is never listed, but its children may still have one.
            None
        };

        let listed = visible.and_then(|visible| {
            let seen = Seen {
                profile,
                bounds: raw,
                visible,
            };
            self.list(element, seen, shown_depth, parent_name)
        });
        let typable = listed.as_ref().is_some_and(|listed| listed.typable);
        if profile.opaque || typable {
            return;
        }
        let (child_depth, child_name) = match &listed {
            Some(listed) => (shown_depth + 1, listed.name.as_str()),
            None => (shown_depth, parent_name),
        };
        if native_depth + 1 < TREE_DEPTH {
            self.walk(element, native_depth + 1, child_depth, child_name);
        } else if uia::first_child(&self.walker, element).is_some() {
            self.truncated = true;
        }
    }

    fn list(&mut self, element: &IUIAutomationElement, seen: Seen, depth: usize, parent_name: &str) -> Option<Listed> {
        let Seen {
            profile,
            bounds,
            visible,
        } = seen;
        let raw_name = uia::name(element);
        let name = clean(&raw_name, NAME_CHARS);
        let actions = if profile.passive {
            // A label that only repeats its parent is noise.
            if name.is_empty() || name == parent_name {
                return None;
            }
            Vec::new()
        } else {
            let actions = probe(element, profile);
            let wanted = if profile.structural {
                !actions.is_empty()
            } else {
                !name.is_empty() || !actions.is_empty()
            };
            if !wanted {
                return None;
            }
            actions
        };

        let kind_text = uia::localized_type(element);
        let caption = uia::caption_of(&kind_text, &raw_name);
        let scrolling = actions.contains(&DesktopAction::ScrollUp);
        let role = if scrolling && profile.structural {
            "滚动区".to_owned()
        } else if profile.role.is_empty() {
            let native = clean(&kind_text, NAME_CHARS);
            if native.is_empty() { "控件".to_owned() } else { native }
        } else {
            profile.role.to_owned()
        };
        let description = if caption.is_empty() {
            self.app.clone()
        } else {
            format!("{} · {caption}", self.app)
        };
        let middle = center(visible);
        let point = Point {
            x: f64::from(middle.x),
            y: f64::from(middle.y),
        };
        let region = rect(visible);
        let typable = actions.contains(&DesktopAction::Type);
        let node = Node {
            window: self.window.clone(),
            element: element.clone(),
            bounds,
            visible,
            caption,
            description,
            actions: actions.clone(),
            point,
            region,
        };
        self.controls.push(Control {
            selection: false,
            checked: None,
            name: name.clone(),
            role,
            depth,
            bounds: region,
            actions,
            target: Box::new(node),
        });
        Some(Listed { name, typable })
    }
}

/// Reads the external window under `at`.
pub fn scan(at: Point) -> Result<WindowTree, Failure> {
    com::init();
    let point = POINT {
        x: at.x.round() as i32,
        y: at.y.round() as i32,
    };
    let found = window_at(point).ok_or_else(|| Failure::from(NO_WINDOW))?;
    let unavailable = |error: windows::core::Error| Failure(format!("无法使用界面自动化（{}）", uia::hex(&error)));
    let automation = uia::automation().map_err(unavailable)?;
    let window = Arc::new(Window {
        automation,
        handle: found.handle,
        pid: found.pid,
        frame: found.frame,
    });
    let root = uia::element_from_handle(&window.automation, window.hwnd()).map_err(unavailable)?;
    // SAFETY: no preconditions.
    if uia::process_id(&root) == Some(unsafe { GetCurrentProcessId() }) || uia::is_password(&root) {
        return Err(Failure::from(NO_WINDOW));
    }
    let walker = uia::control_walker(&window.automation).map_err(unavailable)?;

    let app = pointer::executable_name(found.pid).unwrap_or_else(|| "目标窗口".into());
    let heading = clean(&uia::name(&root), TITLE_CHARS);
    let title = if heading.is_empty() {
        app.clone()
    } else {
        format!("{app} · {heading}")
    };

    let previous_limit = uia::limit_calls(&window.automation, CALL_LIMIT_MS);
    let mut reader = Scan {
        window: window.clone(),
        walker,
        app,
        frame: found.frame,
        deadline: Instant::now() + SCAN_BUDGET,
        visited: 0,
        truncated: false,
        stopped: false,
        controls: Vec::new(),
    };
    reader.walk(&root, 0, 0, "");
    if let Some(previous) = previous_limit {
        uia::restore_call_limit(&window.automation, previous);
    }
    Ok(WindowTree {
        scope: None,
        title,
        controls: reader.controls,
        truncated: reader.truncated,
    })
}
