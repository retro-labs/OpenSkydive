// SPDX-License-Identifier: GPL-3.0-only

//! A bounded read of the external window under a point, and acting on one of its controls.
//!
//! The walk keeps every control's accessibility element. Nothing is looked up by coordinates:
//! acting later re-reads that same element and refuses when it, its window or what covers it changed.

use std::time::{Duration, Instant};

use objc2_app_kit::NSRunningApplication;
use objc2_core_foundation::{CFArray, CFDictionary, CFNumber, CFRetained, CFString, CFType, CGPoint, CGRect};
use objc2_core_graphics::{
    CGRectMakeWithDictionaryRepresentation, CGWindowID, CGWindowListCopyWindowInfo, CGWindowListOption,
    kCGNullWindowID, kCGWindowAlpha, kCGWindowBounds, kCGWindowLayer, kCGWindowName, kCGWindowNumber,
    kCGWindowOwnerName, kCGWindowOwnerPID,
};
use openskydive_core::{DesktopAction, Failure};
use openskydive_platform::{
    BoxFuture, Control, Editor, Input, Performed, Permit, Point, Rect, TREE_DEPTH, TREE_LIMIT, Target, WindowTree,
};

use crate::ax::{self, Element};
use crate::pointer::{act, intersection};

/// How long one request to the inspected application may block during the walk.
const READ_TIMEOUT: f32 = 0.5;
/// How long one action may wait for its application.
const ACT_TIMEOUT: f32 = 5.0;
/// The whole walk gives up after this long and reports itself truncated.
const WALK_TIME: Duration = Duration::from_millis(3500);
const MAX_NAME: usize = 80;
const MAX_TITLE: usize = 140;
/// Windows of the normal layer up to the utility layer can cover a control.
const MAX_COVER_LAYER: i32 = 19;

const ROLE: usize = 0;
const SUBROLE: usize = 1;
const TITLE: usize = 2;
const DESCRIPTION: usize = 3;
const HELP: usize = 4;
const PLACEHOLDER: usize = 5;
const POSITION: usize = 6;
const SIZE: usize = 7;
const ENABLED: usize = 8;
const HIDDEN: usize = 9;
const SCROLL_BAR: usize = 10;
/// Read in one request per element. Values that are typed into fields are not among them.
const ATTRIBUTES: [&str; 11] = [
    ax::ROLE,
    "AXSubrole",
    "AXTitle",
    "AXDescription",
    "AXHelp",
    "AXPlaceholderValue",
    "AXPosition",
    "AXSize",
    "AXEnabled",
    "AXHidden",
    "AXVerticalScrollBar",
];

const SECURE: &str = "AXSecureTextField";
/// Elements that only hold others. They are listed only when they can be acted on.
const STRUCTURAL: [&str; 17] = [
    "AXGroup",
    "AXSplitGroup",
    "AXLayoutArea",
    "AXLayoutItem",
    "AXGenericElement",
    "AXUnknown",
    "AXMatte",
    "AXGrowArea",
    "AXCell",
    "AXColumn",
    "AXSplitter",
    "AXRuler",
    "AXScrollBar",
    "AXValueIndicator",
    "AXWebArea",
    "AXSheet",
    "AXDrawer",
];
/// Listed even without a name, so that what follows has its context.
const CONTEXT: [&str; 5] = ["AXTable", "AXOutline", "AXList", "AXBrowser", "AXRow"];
/// Their descendants are only visible inside their own frame.
const CLIPPING: [&str; 6] = [
    "AXScrollArea",
    "AXTable",
    "AXOutline",
    "AXList",
    "AXBrowser",
    "AXWebArea",
];
/// Nothing below them is worth a node.
const LEAVES: [&str; 14] = [
    "AXStaticText",
    "AXTextField",
    "AXTextArea",
    "AXComboBox",
    "AXImage",
    "AXScrollBar",
    "AXValueIndicator",
    "AXBusyIndicator",
    "AXProgressIndicator",
    "AXLevelIndicator",
    "AXRelevanceIndicator",
    "AXSlider",
    "AXSplitter",
    "AXIncrementor",
];
/// Named and actionable, their content is just their label.
const CLOSED: [&str; 9] = [
    "AXButton",
    "AXCheckBox",
    "AXRadioButton",
    "AXPopUpButton",
    "AXMenuButton",
    "AXLink",
    "AXDisclosureTriangle",
    "AXMenuItem",
    "AXTab",
];
/// Never pressed through `AXPress`, so the action list is not asked for.
const NOT_PRESSED: [&str; 9] = [
    "AXStaticText",
    "AXScrollArea",
    "AXScrollBar",
    "AXRow",
    "AXCell",
    "AXColumn",
    "AXTable",
    "AXOutline",
    "AXList",
];

/// A window of the window server.
struct Window {
    id: CGWindowID,
    pid: i32,
    layer: i32,
    alpha: f64,
    bounds: CGRect,
    owner: Option<String>,
    name: Option<String>,
}

/// On-screen windows, front to back.
fn windows() -> Vec<Window> {
    let Some(rows) = CGWindowListCopyWindowInfo(
        CGWindowListOption::OptionOnScreenOnly | CGWindowListOption::ExcludeDesktopElements,
        kCGNullWindowID,
    ) else {
        return Vec::new();
    };
    // SAFETY: the window server documents an array of dictionaries keyed by strings.
    let rows = unsafe { CFRetained::cast_unchecked::<CFArray<CFDictionary<CFString, CFType>>>(rows) };
    // SAFETY: constants exported by CoreGraphics.
    let (layer, bounds, number, pid, alpha, owner, name) = unsafe {
        (
            kCGWindowLayer,
            kCGWindowBounds,
            kCGWindowNumber,
            kCGWindowOwnerPID,
            kCGWindowAlpha,
            kCGWindowOwnerName,
            kCGWindowName,
        )
    };
    rows.iter()
        .filter_map(|row| {
            let number_of =
                |key: &CFString| -> Option<CFRetained<CFNumber>> { row.get(key)?.downcast::<CFNumber>().ok() };
            let text_of = |key: &CFString| -> Option<String> {
                let value = row.get(key)?.downcast::<CFString>().ok()?.to_string();
                (!value.is_empty()).then_some(value)
            };
            let frame = row.get(bounds)?.downcast::<CFDictionary>().ok()?;
            let mut frame_rect = CGRect::ZERO;
            // SAFETY: `frame_rect` is a valid out-pointer and the dictionary is a window bounds dictionary.
            if !unsafe { CGRectMakeWithDictionaryRepresentation(Some(&frame), &mut frame_rect) } {
                return None;
            }
            Some(Window {
                id: CGWindowID::try_from(number_of(number)?.as_i64()?).ok()?,
                pid: number_of(pid)?.as_i32()?,
                layer: number_of(layer)?.as_i32()?,
                alpha: number_of(alpha).and_then(|alpha| alpha.as_f64()).unwrap_or(1.0),
                bounds: frame_rect,
                owner: text_of(owner),
                name: text_of(name),
            })
        })
        .collect()
}

fn contains(rect: CGRect, point: CGPoint) -> bool {
    point.x >= rect.origin.x
        && point.x < rect.origin.x + rect.size.width
        && point.y >= rect.origin.y
        && point.y < rect.origin.y + rect.size.height
}

fn near(a: CGRect, b: CGRect) -> bool {
    (a.origin.x - b.origin.x).abs() <= 2.0
        && (a.origin.y - b.origin.y).abs() <= 2.0
        && (a.size.width - b.size.width).abs() <= 2.0
        && (a.size.height - b.size.height).abs() <= 2.0
}

fn global(rect: CGRect) -> Rect {
    Rect {
        x: rect.origin.x,
        y: rect.origin.y,
        width: rect.size.width,
        height: rect.size.height,
    }
}

fn own_pid() -> i32 {
    std::process::id() as i32
}

/// Reads the external window under `at`.
pub(crate) fn scan(at: Point) -> Result<WindowTree, Failure> {
    if !ax::trusted() {
        return Err("读取其他应用的控件需要辅助功能权限，请在系统设置中授权后重试".into());
    }
    let at = CGPoint::new(at.x, at.y);
    let own = own_pid();
    let rows = windows();
    let window = rows
        .iter()
        .find(|row| row.layer == 0 && row.pid != own && row.alpha > 0.0 && contains(row.bounds, at))
        .ok_or_else(|| Failure::from("指针下没有其他应用的窗口"))?;
    read_window(window, at)
}

/// Never even walk an unrelated accessibility tree in the opt-in desktop evaluation.
#[cfg(test)]
pub(crate) fn fixture(pid: i32, id: CGWindowID, at: Point) -> Result<WindowTree, Failure> {
    let rows = windows();
    let window = rows
        .iter()
        .find(|row| row.pid == pid && row.id == id && row.layer == 0)
        .ok_or_else(|| Failure::from("评测窗口已关闭"))?;
    read_window(window, CGPoint::new(at.x, at.y))
}

fn read_window(window: &Window, at: CGPoint) -> Result<WindowTree, Failure> {
    let root = ax_window(window, at).ok_or_else(|| Failure::from("无法读取该窗口的控件，该应用可能未开放辅助功能"))?;
    let Some(window_frame) = root.frame() else {
        return Err("无法读取该窗口的位置".into());
    };

    let mut walk = Walk {
        attributes: CFArray::from_retained_objects(&ATTRIBUTES.map(CFString::from_str)),
        deadline: Instant::now() + WALK_TIME,
        visited: 1,
        truncated: false,
        stopped: false,
        drafts: Vec::new(),
    };
    walk.descend(&root, "AXWindow", 0, 0, window.bounds);

    let app = NSRunningApplication::runningApplicationWithProcessIdentifier(window.pid)
        .and_then(|app| app.localizedName())
        .map(|name| name.to_string())
        .or_else(|| window.owner.clone())
        .unwrap_or_else(|| "目标应用".to_owned());
    let title = root
        .string("AXTitle")
        .map(|title| tidy(&title, MAX_TITLE))
        .filter(|title| !title.is_empty())
        .or_else(|| window.name.as_deref().map(|name| tidy(name, MAX_TITLE)));
    let title = match title {
        Some(title) => format!("{app} · {title}"),
        None => app.clone(),
    };

    if walk.drafts.is_empty() {
        return Err("该窗口没有可读取的控件，应用可能未开放辅助功能".into());
    }
    let controls = walk
        .drafts
        .into_iter()
        .map(|draft| {
            let point = CGPoint::new(
                draft.visible.origin.x + draft.visible.size.width / 2.0,
                draft.visible.origin.y + draft.visible.size.height / 2.0,
            );
            let description = if draft.name.is_empty() {
                format!("{app} · {}", draft.role)
            } else {
                format!("{app} · {} {}", draft.role, draft.name)
            };
            let item = Item {
                element: draft.element,
                window: root.clone(),
                window_frame,
                window_id: window.id,
                window_bounds: window.bounds,
                pid: window.pid,
                frame: draft.frame,
                visible: draft.visible,
                caption: draft.caption,
                point,
                actions: draft.actions.clone(),
                description,
            };
            Control {
                checked: if draft.role == "复选框" {
                    checked(&item.element)
                } else {
                    None
                },
                selection: draft.selection,
                name: draft.name,
                role: draft.role,
                depth: draft.depth,
                bounds: global(draft.visible),
                actions: draft.actions,
                target: Box::new(item),
            }
        })
        .collect();
    Ok(WindowTree {
        scope: Some(window_scope(window.pid, window.id)),
        title,
        controls,
        truncated: walk.truncated,
    })
}

pub(crate) fn window_scope(pid: i32, id: CGWindowID) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hash = DefaultHasher::new();
    (pid, id).hash(&mut hash);
    hash.finish()
}

/// The accessibility window that is the window server's `window`.
fn ax_window(window: &Window, at: CGPoint) -> Option<Element> {
    let app = Element::application(window.pid).timeout(READ_TIMEOUT);
    let mut matching: Vec<Element> = app
        .elements("AXWindows", 64)?
        .into_iter()
        .map(|candidate| candidate.timeout(READ_TIMEOUT))
        .filter(|candidate| candidate.frame().is_some_and(|frame| near(frame, window.bounds)))
        .collect();
    if matching.len() <= 1 {
        return matching.pop();
    }
    // Native tabs share one frame: prefer the window the system hit-tests there, then the title, then the main one.
    let under = Element::at(at)
        .filter(|hit| hit.pid() == Some(window.pid))
        .and_then(|hit| hit.element("AXWindow"));
    matching.into_iter().min_by_key(|candidate| {
        if under.as_ref().is_some_and(|under| under.same(candidate)) {
            0
        } else if window.name.is_some() && candidate.string("AXTitle") == window.name {
            1
        } else if candidate.flag("AXMain") == Some(true) {
            2
        } else {
            3
        }
    })
}

/// What one element reports about itself in a single request.
struct Node {
    role: String,
    subrole: Option<String>,
    title: Option<String>,
    description: Option<String>,
    help: Option<String>,
    placeholder: Option<String>,
    frame: Option<CGRect>,
    enabled: Option<bool>,
    hidden: bool,
    scroll_bar: Option<Element>,
}

impl Node {
    fn read(values: &[CFRetained<CFType>]) -> Self {
        let at = |index: usize| values.get(index).map(|value| &**value);
        let string = |index: usize| at(index).and_then(ax::text).filter(|text| !text.is_empty());
        Self {
            role: string(ROLE).unwrap_or_default(),
            subrole: string(SUBROLE),
            title: string(TITLE),
            description: string(DESCRIPTION),
            help: string(HELP),
            placeholder: string(PLACEHOLDER),
            frame: at(POSITION)
                .zip(at(SIZE))
                .and_then(|(origin, size)| ax::rect(origin, size)),
            enabled: at(ENABLED).and_then(ax::flag),
            hidden: at(HIDDEN).and_then(ax::flag) == Some(true),
            scroll_bar: values.get(SCROLL_BAR).cloned().and_then(Element::from_value),
        }
    }

    /// Passwords, closed menus and hidden elements are neither read nor entered.
    fn excluded(&self) -> bool {
        self.hidden
            || self.role == SECURE
            || self.subrole.as_deref() == Some(SECURE)
            || matches!(self.role.as_str(), "AXMenu" | "AXMenuBar")
    }

    /// What the control is called, never what it contains: only static text gives its text.
    fn label(&self, element: &Element) -> String {
        first([self.title.as_deref(), self.description.as_deref()])
            .or_else(|| {
                if self.role != "AXStaticText" {
                    return None;
                }
                let text = tidy(&element.string("AXValue")?, MAX_NAME);
                (!text.is_empty()).then_some(text)
            })
            .or_else(|| first([self.placeholder.as_deref(), self.help.as_deref()]))
            .unwrap_or_default()
    }

    fn actions(&self, element: &Element) -> Vec<DesktopAction> {
        let mut actions = Vec::new();
        if self.enabled == Some(false) {
            return actions;
        }
        let role = self.role.as_str();
        let text = ax::TEXT_ROLES.contains(&role);
        if !text && !NOT_PRESSED.contains(&role) && element.actions().iter().any(|name| name == ax::PRESS) {
            actions.push(DesktopAction::Click);
        }
        if let Some(route) = ax::TextInput::supported(role, |name| element.settable(name)) {
            actions.push(DesktopAction::Type);
            if role == "AXTextField" && (route == ax::TextInput::EmptyField || element.settable(ax::VALUE)) {
                actions.push(DesktopAction::Replace);
            }
        }
        if role == "AXScrollArea"
            && let Some(bar) = &self.scroll_bar
        {
            let writable = bar.settable(ax::VALUE);
            let names = bar.actions();
            if writable || names.iter().any(|name| name == ax::DECREMENT) {
                actions.push(DesktopAction::ScrollUp);
            }
            if writable || names.iter().any(|name| name == ax::INCREMENT) {
                actions.push(DesktopAction::ScrollDown);
            }
        }
        actions
    }
}

fn first(parts: [Option<&str>; 2]) -> Option<String> {
    parts
        .into_iter()
        .flatten()
        .map(|part| tidy(part, MAX_NAME))
        .find(|part| !part.is_empty())
}

/// One line of at most `max` characters: whitespace collapsed, control characters dropped.
fn tidy(text: &str, max: usize) -> String {
    let mut line = String::new();
    for word in text.split_whitespace() {
        if !line.is_empty() {
            line.push(' ');
        }
        line.push_str(word);
        if line.len() >= max * 4 {
            break;
        }
    }
    line.chars().filter(|c| !c.is_control()).take(max).collect()
}

/// The role as the user reads it; the native role when there is no translation.
fn role_name(role: &str, subrole: Option<&str>) -> String {
    let named = match subrole {
        Some("AXSearchField") => "搜索框",
        Some("AXTabButton") => "标签页",
        Some("AXSwitch" | "AXToggle") => "开关",
        Some("AXCloseButton") => "关闭按钮",
        Some("AXMinimizeButton") => "最小化按钮",
        Some("AXZoomButton") => "缩放按钮",
        Some("AXFullScreenButton") => "全屏按钮",
        _ => match role {
            "AXButton" => "按钮",
            "AXCheckBox" => "复选框",
            "AXRadioButton" => "单选按钮",
            "AXPopUpButton" => "弹出按钮",
            "AXMenuButton" => "菜单按钮",
            "AXMenuItem" => "菜单项",
            "AXTextField" | "AXTextArea" => "输入框",
            "AXComboBox" => "组合框",
            "AXStaticText" => "文本",
            "AXLink" => "链接",
            "AXImage" => "图片",
            "AXHeading" => "标题",
            "AXScrollArea" => "滚动区",
            "AXTable" => "表格",
            "AXOutline" => "大纲",
            "AXList" => "列表",
            "AXBrowser" => "分栏浏览",
            "AXRow" => "行",
            "AXCell" => "单元格",
            "AXColumn" => "列",
            "AXTabGroup" => "标签页组",
            "AXRadioGroup" => "单选组",
            "AXSegmentedControl" => "分段控件",
            "AXSlider" => "滑块",
            "AXIncrementor" => "步进器",
            "AXDisclosureTriangle" => "展开按钮",
            "AXToolbar" => "工具栏",
            "AXProgressIndicator" => "进度条",
            "AXBusyIndicator" => "加载指示",
            "AXLevelIndicator" => "电平条",
            "AXColorWell" => "颜色框",
            "AXWebArea" => "网页",
            "AXGroup" => "分组",
            "AXSplitGroup" => "分栏",
            "AXSheet" => "面板",
            "AXWindow" => "窗口",
            "AXScrollBar" => "滚动条",
            "" => "控件",
            other => other,
        },
    };
    named.to_owned()
}

/// A control kept from the walk, before its name is final.
struct Draft {
    selection: bool,
    element: Element,
    role: String,
    name: String,
    depth: usize,
    visible: CGRect,
    frame: CGRect,
    caption: String,
    actions: Vec<DesktopAction>,
    text: bool,
}

struct Walk {
    attributes: CFRetained<CFArray<CFString>>,
    deadline: Instant,
    visited: usize,
    truncated: bool,
    stopped: bool,
    drafts: Vec<Draft>,
}

impl Walk {
    /// Visits the children of `element`, in order, unless the walk is out of depth or budget.
    fn descend(&mut self, element: &Element, role: &str, depth: usize, shown: usize, clip: CGRect) {
        if depth >= TREE_DEPTH {
            if element
                .elements("AXChildren", 1)
                .is_some_and(|children| !children.is_empty())
            {
                self.truncated = true;
            }
            return;
        }
        let room = TREE_LIMIT.saturating_sub(self.visited);
        for child in children(element, role, room + 1) {
            if self.stopped {
                break;
            }
            self.visit(child, depth + 1, shown, clip);
        }
    }

    /// `shown` counts the listed ancestors, `clip` is the area in which this element can be seen.
    fn visit(&mut self, element: Element, depth: usize, shown: usize, clip: CGRect) {
        if self.visited >= TREE_LIMIT || Instant::now() >= self.deadline {
            self.truncated = true;
            self.stopped = true;
            return;
        }
        self.visited += 1;
        let Some(values) = element.values(AsRef::<CFArray>::as_ref(&*self.attributes)) else {
            return;
        };
        let node = Node::read(&values);
        if node.excluded() {
            return;
        }
        let visible = match node.frame {
            Some(frame) if frame.size.width >= 1.0 && frame.size.height >= 1.0 => {
                let inside = intersection(frame, clip);
                if inside.size.width < 1.0 || inside.size.height < 1.0 {
                    return;
                }
                Some(inside)
            }
            _ => None,
        };

        let role = node.role.as_str();
        let (name, actions) = match visible {
            Some(_) => (node.label(&element), node.actions(&element)),
            None => (String::new(), Vec::new()),
        };
        let listed =
            !actions.is_empty() || CONTEXT.contains(&role) || (!name.is_empty() && !STRUCTURAL.contains(&role));
        let pressable = actions.contains(&DesktopAction::Click);
        let closed = !actions.is_empty() && !name.is_empty() && CLOSED.contains(&role);

        let index = self.drafts.len();
        let mut below = shown;
        if let (true, Some(visible), Some(frame)) = (listed, visible, node.frame) {
            below += 1;
            self.drafts.push(Draft {
                selection: matches!(role, "AXCheckBox" | "AXRadioButton"),
                caption: ax::caption(Some(role), node.title.as_deref(), node.description.as_deref()),
                role: role_name(role, node.subrole.as_deref()),
                name,
                depth: shown,
                visible,
                frame,
                actions,
                text: role == "AXStaticText",
                element: element.clone(),
            });
        }
        let emitted = self.drafts.len() > index;

        if !LEAVES.contains(&role) && !closed {
            let clip = if CLIPPING.contains(&role) {
                visible.unwrap_or(clip)
            } else {
                clip
            };
            self.descend(&element, role, depth, below, clip);
        }

        // A button holding only a label, a row holding its cells: they are named by what they show.
        let row = role == "AXRow";
        if emitted && (pressable || row) && self.drafts[index].name.is_empty() {
            let parts: Vec<&str> = self.drafts[index + 1..]
                .iter()
                .filter(|draft| draft.text && !draft.name.is_empty())
                .take(if row { 4 } else { 1 })
                .map(|draft| draft.name.as_str())
                .collect();
            let name = tidy(&parts.join(" · "), MAX_NAME);
            self.drafts[index].name = name;
        }
    }
}

/// The children worth visiting: tables and lists give the rows that are on screen first.
fn children(element: &Element, role: &str, max: usize) -> Vec<Element> {
    let attributes: &[&str] = match role {
        "AXTable" | "AXOutline" => &["AXVisibleRows", "AXChildren"],
        "AXList" | "AXBrowser" => &["AXVisibleChildren", "AXChildren"],
        _ => &["AXChildren"],
    };
    attributes
        .iter()
        .find_map(|name| element.elements(name, max).filter(|found| !found.is_empty()))
        .unwrap_or_default()
        .into_iter()
        .map(|child| child.timeout(READ_TIMEOUT))
        .collect()
}

/// A control of the walk, with everything needed to tell later that it is still the same one.
#[derive(Clone)]
struct Item {
    element: Element,
    window: Element,
    window_frame: CGRect,
    window_id: CGWindowID,
    window_bounds: CGRect,
    pid: i32,
    frame: CGRect,
    visible: CGRect,
    caption: String,
    point: CGPoint,
    actions: Vec<DesktopAction>,
    description: String,
}

impl Item {
    /// Whether the window is still the one that was read and nothing in front of it covers the
    /// control, and the control is still the same, enabled, allowed element inside that window.
    fn unchanged(&self) -> bool {
        let own = own_pid();
        let rows = windows();
        let Some(position) = rows.iter().position(|row| row.id == self.window_id) else {
            return false;
        };
        let window = &rows[position];
        if window.pid != self.pid
            || window.pid == own
            || window.layer != 0
            || window.bounds != self.window_bounds
            || self.window.frame() != Some(self.window_frame)
        {
            return false;
        }
        let covered = rows[..position].iter().any(|row| {
            row.pid != own
                && row.alpha > 0.0
                && (0..=MAX_COVER_LAYER).contains(&row.layer)
                && contains(row.bounds, self.point)
        });
        if covered {
            #[cfg(test)]
            eprintln!("AX target covered by another window");
            return false;
        }
        self.element.pid() == Some(self.pid)
            && self.element.frame() == Some(self.frame)
            && self.element.caption() == self.caption
            && !self.element.is_secure()
            && self.element.flag("AXEnabled") != Some(false)
            && self.element.flag("AXHidden") != Some(true)
            && self.inside_window()
            && self.hit_matches()
    }

    // A nested sheet or a new control can cover an old control in the same window.
    // Accept a descendant hit (e.g. the contents of a scroll area), never a sibling.
    fn hit_matches(&self) -> bool {
        let mut hit = Element::at(self.point);
        for _ in 0..TREE_DEPTH * 2 {
            let Some(current) = hit else { return false };
            if current.is_secure() {
                return false;
            }
            if self.element.same(&current) {
                return true;
            }
            if current.same(&self.window) {
                break;
            }
            hit = current.element("AXParent");
        }
        false
    }

    fn inside_window(&self) -> bool {
        if let Some(top) = self.element.element("AXWindow") {
            return top.same(&self.window);
        }
        let mut ancestor = self.element.element("AXParent");
        for _ in 0..TREE_DEPTH * 2 {
            let Some(parent) = ancestor else {
                return false;
            };
            if parent.same(&self.window) {
                return true;
            }
            ancestor = parent.element("AXParent");
        }
        false
    }
}

impl Editor for Item {
    fn value(&self) -> Result<String, Failure> {
        if !ax::trusted() || !self.unchanged() || !self.element.settable(ax::VALUE) {
            return Err("输入框已变化或无法核验，请重新读取窗口".into());
        }
        let value = self.element.attribute(ax::VALUE);
        let text = value
            .as_deref()
            .and_then(|v| v.downcast_ref::<CFString>())
            .ok_or_else(|| Failure::from("无法核对输入框原文，不会改写"))?;
        if text.length() > 1000 {
            return Err("仅支持 500 字以内的单行输入框".into());
        }
        Ok(text.to_string())
    }

    fn replace(&self, before: &str, text: &str, permit: &Permit) -> Result<Performed, Failure> {
        let replacement = CFString::from_str(text);
        if self.value()? != before {
            return Err("输入框内容已变化，请重新预览".into());
        }
        permit.commit()?;
        if self.element.set(ax::VALUE, &replacement) != objc2_application_services::AXError::Success {
            return Err("输入框未接受替换，请核对原窗口".into());
        }
        Ok(if self.element.string(ax::VALUE).as_deref() == Some(text) {
            Performed::Observed
        } else {
            Performed::Accepted
        })
    }
}

fn checked(element: &Element) -> Option<bool> {
    let value = element.attribute(ax::VALUE)?;
    ax::flag(&value).or_else(|| match value.downcast_ref::<CFNumber>()?.as_i32()? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    })
}

impl Target for Item {
    fn select(&self, permit: &Permit) -> Result<Performed, Failure> {
        if !ax::trusted() || !self.unchanged() {
            return Err("目标窗口或控件已移动、被遮挡或无法核验，请重新读取窗口".into());
        }
        if self.element.string(ax::ROLE).as_deref() != Some("AXCheckBox")
            || !self.actions.contains(&DesktopAction::Click)
            || checked(&self.element) != Some(false)
        {
            return Err("目标已变化、已选中或无法核验，请重新观察".into());
        }
        act(self.element.clone().timeout(ACT_TIMEOUT), Input::Click, permit)
    }
    fn point(&self) -> Point {
        Point {
            x: self.point.x,
            y: self.point.y,
        }
    }

    fn region(&self) -> Rect {
        global(self.visible)
    }

    fn description(&self) -> &str {
        &self.description
    }

    fn capture(&self) -> BoxFuture<'static, Result<Vec<u8>, Failure>> {
        Box::pin(async { Err(Failure::from("窗口控件不提供截图")) })
    }

    fn editor(&self) -> Option<Box<dyn Editor>> {
        self.actions
            .contains(&DesktopAction::Replace)
            .then(|| Box::new(self.clone()) as Box<dyn Editor>)
    }
    fn perform(&self, input: Input<'_>, permit: &Permit) -> Result<Performed, Failure> {
        let wanted = match input {
            Input::Click => DesktopAction::Click,
            Input::Type(_) => DesktopAction::Type,
            Input::ScrollUp => DesktopAction::ScrollUp,
            Input::ScrollDown => DesktopAction::ScrollDown,
        };
        if !self.actions.contains(&wanted) {
            return Err("该控件不支持此操作".into());
        }
        if !ax::trusted() {
            return Err("操作其他应用的控件需要辅助功能权限，请在系统设置中授权后重试".into());
        }
        if !self.unchanged() {
            return Err("目标窗口或控件已改变、被遮挡或无法核验，请重新读取窗口".into());
        }
        act(self.element.clone().timeout(ACT_TIMEOUT), input, permit)
    }
}

#[cfg(test)]
pub(crate) fn test_window(marker: &str) -> Option<(i32, u32, Rect)> {
    let rows = windows();
    let mut hits = rows
        .iter()
        .filter(|w| w.layer == 0 && w.alpha > 0. && w.name.as_ref().is_some_and(|n| n.contains(marker)));
    let hit = hits.next()?;
    if hits.next().is_some() {
        return None;
    }
    if marker.starts_with("Table") && !hit.name.as_ref()?.starts_with(marker) {
        return None;
    }
    Some((hit.pid, hit.id, global(hit.bounds)))
}

#[cfg(test)]
pub(crate) fn close_fixture(pid: i32, id: u32, marker: &str) {
    // Numbers drops the extension from its AX title once the CSV is imported.
    // Never close a different tab, including one opened over the original test window.
    if !windows().iter().any(|w| w.pid == pid && w.id == id) {
        return;
    }
    let app = Element::application(pid).timeout(READ_TIMEOUT);
    if let Some(windows) = app.elements("AXWindows", 64)
        && let Some(root) = windows.into_iter().find(|w| {
            w.string("AXTitle")
                .is_some_and(|name| name == marker || name == format!("{marker}.csv"))
        })
        && let Some(button) = root.element("AXCloseButton")
    {
        button.timeout(ACT_TIMEOUT).perform(ax::PRESS);
    }
}

#[cfg(test)]
mod tests {
    use openskydive_platform::{Pointer, TREE_LIMIT};

    use super::{role_name, tidy};
    use crate::pointer::Desktop;

    #[test]
    fn names_are_one_short_line() {
        assert_eq!(tidy("  保存\n\t文件\u{0}  ", 80), "保存 文件");
        assert_eq!(tidy(&"字".repeat(200), 80).chars().count(), 80);
        assert_eq!(tidy(" \n ", 80), "");
    }

    #[test]
    fn roles_read_in_chinese_with_the_native_role_as_fallback() {
        assert_eq!(role_name("AXButton", None), "按钮");
        assert_eq!(role_name("AXTextField", Some("AXSearchField")), "搜索框");
        assert_eq!(role_name("AXDockItem", None), "AXDockItem");
        assert_eq!(role_name("", None), "控件");
    }

    /// Reads, never acts. Needs the Accessibility permission for the terminal running the tests
    /// and another application's window under the pointer.
    #[test]
    #[ignore = "reads the real window under the pointer"]
    fn the_window_under_the_pointer_reads_as_a_bounded_ordered_tree() {
        let at = Desktop.position().expect("a pointer position");
        let tree = Desktop.window(at).expect("a window tree");
        eprintln!("{} controls · truncated {}", tree.controls.len(), tree.truncated);
        assert!(!tree.title.is_empty());
        assert!(tree.controls.len() <= TREE_LIMIT);
        let mut depth = 0;
        for control in &tree.controls {
            assert!(!control.role.is_empty());
            assert!(control.name.chars().count() <= 80 && !control.name.contains('\n'));
            assert!(control.bounds.width >= 1.0 && control.bounds.height >= 1.0);
            assert!(control.depth <= depth, "depth jumps from {depth} to {}", control.depth);
            depth = control.depth + 1;
            let target = control.target.point();
            let region = control.target.region();
            assert!(target.x >= control.bounds.x && target.x <= control.bounds.x + control.bounds.width);
            assert!(region.width > 0.0 && region.height > 0.0);
        }
    }
}
