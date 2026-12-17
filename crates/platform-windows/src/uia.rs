// SPDX-License-Identifier: GPL-3.0-only

//! Thin safe wrappers over the UI Automation calls this crate needs. Every call goes through an
//! interface reference that is alive for the call, with out-parameters owned by the bindings, so
//! the only precondition is that the calling thread is in a COM apartment (see `com::init`).

use windows::Win32::Foundation::{E_NOINTERFACE, HWND, POINT, RECT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomation6, IUIAutomationElement, IUIAutomationInvokePattern,
    IUIAutomationScrollPattern, IUIAutomationTextPattern, IUIAutomationTreeWalker, IUIAutomationValuePattern,
    ScrollAmount_NoAmount, ScrollAmount_SmallDecrement, ScrollAmount_SmallIncrement, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, UIA_CONTROLTYPE_ID, UIA_PATTERN_ID, UIA_TextPatternId,
};
use windows::core::{BSTR, Error, Interface, Result};

pub fn automation() -> Result<IUIAutomation> {
    // SAFETY: plain in-process COM activation with no aggregation.
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
}

pub fn element_at(automation: &IUIAutomation, point: POINT) -> Option<IUIAutomationElement> {
    // SAFETY: see module docs.
    unsafe { automation.ElementFromPoint(point) }.ok()
}

pub fn element_from_handle(automation: &IUIAutomation, window: HWND) -> Result<IUIAutomationElement> {
    // SAFETY: see module docs. The window handle is only looked up, never dereferenced.
    unsafe { automation.ElementFromHandle(window) }
}

/// Bounds every cross-process call of `automation` to `millis` and returns the previous limit
/// for [`restore_call_limit`]. `None` when the system cannot set one, in which case nothing changed.
pub fn limit_calls(automation: &IUIAutomation, millis: u32) -> Option<u32> {
    let limited = automation.cast::<IUIAutomation6>().ok()?;
    // SAFETY: see module docs.
    let previous = unsafe { limited.TransactionTimeout() }.ok()?;
    // SAFETY: see module docs.
    unsafe { limited.SetTransactionTimeout(millis) }.ok()?;
    Some(previous)
}

pub fn restore_call_limit(automation: &IUIAutomation, millis: u32) {
    if let Ok(limited) = automation.cast::<IUIAutomation6>() {
        // SAFETY: see module docs. A failure leaves the shorter limit, which only makes calls fail sooner.
        let _ = unsafe { limited.SetTransactionTimeout(millis) };
    }
}

pub fn same_element(automation: &IUIAutomation, a: &IUIAutomationElement, b: &IUIAutomationElement) -> bool {
    // SAFETY: see module docs.
    unsafe { automation.CompareElements(a, b) }.is_ok_and(|same| same.as_bool())
}

pub fn process_id(element: &IUIAutomationElement) -> Option<u32> {
    // SAFETY: see module docs.
    unsafe { element.CurrentProcessId() }
        .ok()
        .and_then(|id| u32::try_from(id).ok())
}

/// Fails closed: an element whose flag cannot be read is treated as a password field.
pub fn is_password(element: &IUIAutomationElement) -> bool {
    // SAFETY: see module docs.
    unsafe { element.CurrentIsPassword() }.map_or(true, |flag| flag.as_bool())
}

pub fn bounds(element: &IUIAutomationElement) -> Option<RECT> {
    // SAFETY: see module docs.
    unsafe { element.CurrentBoundingRectangle() }.ok()
}

/// The element's name, empty when it has none or cannot be read.
pub fn name(element: &IUIAutomationElement) -> String {
    // SAFETY: see module docs.
    unsafe { element.CurrentName() }.map_or_else(|_| String::new(), |name| name.to_string())
}

/// The control type as the system words it in the user's language, empty when unreadable.
pub fn localized_type(element: &IUIAutomationElement) -> String {
    // SAFETY: see module docs.
    unsafe { element.CurrentLocalizedControlType() }.map_or_else(|_| String::new(), |kind| kind.to_string())
}

/// Localized control type and name joined with ` · `, at most 140 characters.
pub fn caption(element: &IUIAutomationElement) -> String {
    caption_of(&localized_type(element), &name(element))
}

/// [`caption`] for a type and name that were already read.
pub fn caption_of(kind: &str, name: &str) -> String {
    let parts: Vec<&str> = [kind, name].into_iter().filter(|part| !part.is_empty()).collect();
    parts.join(" · ").chars().take(140).collect()
}

pub fn control_type(element: &IUIAutomationElement) -> Option<UIA_CONTROLTYPE_ID> {
    // SAFETY: see module docs.
    unsafe { element.CurrentControlType() }.ok()
}

/// Fails closed: an element whose flag cannot be read is treated as not visible.
pub fn is_offscreen(element: &IUIAutomationElement) -> bool {
    // SAFETY: see module docs.
    unsafe { element.CurrentIsOffscreen() }.map_or(true, |flag| flag.as_bool())
}

/// Fails closed: an element whose flag cannot be read is treated as disabled.
pub fn is_enabled(element: &IUIAutomationElement) -> bool {
    // SAFETY: see module docs.
    unsafe { element.CurrentIsEnabled() }.is_ok_and(|flag| flag.as_bool())
}

/// `Ok(None)` when the element does not support the pattern; other errors are real refusals.
pub fn pattern<T: Interface>(element: &IUIAutomationElement, id: UIA_PATTERN_ID) -> Result<Option<T>> {
    // SAFETY: see module docs.
    match unsafe { element.GetCurrentPatternAs::<T>(id) } {
        Ok(pattern) => Ok(Some(pattern)),
        // An unsupported pattern comes back as a null interface (an empty error) or E_NOINTERFACE.
        Err(error) if error.code().is_ok() || error.code() == E_NOINTERFACE => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn invoke(pattern: &IUIAutomationInvokePattern) -> Result<()> {
    // SAFETY: see module docs.
    unsafe { pattern.Invoke() }
}

pub fn value(pattern: &IUIAutomationValuePattern) -> Result<BSTR> {
    // SAFETY: see module docs.
    unsafe { pattern.CurrentValue() }
}

pub fn is_read_only(pattern: &IUIAutomationValuePattern) -> Result<bool> {
    // SAFETY: see module docs.
    unsafe { pattern.CurrentIsReadOnly() }.map(|flag| flag.as_bool())
}

pub fn set_value(pattern: &IUIAutomationValuePattern, text: &BSTR) -> Result<()> {
    // SAFETY: see module docs.
    unsafe { pattern.SetValue(text) }
}

/// The selection of a text control as UTF-16 offsets into `value`, or `None` unless the Text
/// pattern exposes exactly one selection range and its document text equals `value`.
pub fn selection(element: &IUIAutomationElement, value: &[u16]) -> Option<(usize, usize)> {
    let text = pattern::<IUIAutomationTextPattern>(element, UIA_TextPatternId)
        .ok()
        .flatten()?;
    // SAFETY: see module docs.
    unsafe { selection_offsets(&text, value) }.ok().flatten()
}

/// # Safety
/// See module docs.
unsafe fn selection_offsets(text: &IUIAutomationTextPattern, value: &[u16]) -> Result<Option<(usize, usize)>> {
    unsafe {
        let ranges = text.GetSelection()?;
        if ranges.Length()? != 1 {
            return Ok(None);
        }
        let selected = ranges.GetElement(0)?;
        let document = text.DocumentRange()?;
        if *document.GetText(-1)? != *value {
            return Ok(None);
        }
        // Shrinking a copy of the document range to end where the selection starts, then where it
        // ends, makes the text length of each copy the UTF-16 offset of that boundary.
        let head = document.Clone()?;
        head.MoveEndpointByRange(TextPatternRangeEndpoint_End, &selected, TextPatternRangeEndpoint_Start)?;
        let start = head.GetText(-1)?.len();
        let tail = document.Clone()?;
        tail.MoveEndpointByRange(TextPatternRangeEndpoint_End, &selected, TextPatternRangeEndpoint_End)?;
        let end = tail.GetText(-1)?.len();
        Ok((start <= end && end <= value.len()).then_some((start, end)))
    }
}

pub fn control_walker(automation: &IUIAutomation) -> Result<IUIAutomationTreeWalker> {
    // SAFETY: see module docs.
    unsafe { automation.ControlViewWalker() }
}

pub fn parent(walker: &IUIAutomationTreeWalker, element: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    // SAFETY: see module docs.
    unsafe { walker.GetParentElement(element) }.ok()
}

pub fn first_child(walker: &IUIAutomationTreeWalker, element: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    // SAFETY: see module docs.
    unsafe { walker.GetFirstChildElement(element) }.ok()
}

pub fn next_sibling(walker: &IUIAutomationTreeWalker, element: &IUIAutomationElement) -> Option<IUIAutomationElement> {
    // SAFETY: see module docs.
    unsafe { walker.GetNextSiblingElement(element) }.ok()
}

pub fn vertically_scrollable(pattern: &IUIAutomationScrollPattern) -> bool {
    // SAFETY: see module docs.
    unsafe { pattern.CurrentVerticallyScrollable() }.is_ok_and(|flag| flag.as_bool())
}

pub fn vertical_percent(pattern: &IUIAutomationScrollPattern) -> Option<f64> {
    // SAFETY: see module docs.
    unsafe { pattern.CurrentVerticalScrollPercent() }.ok()
}

/// One small step up or down.
pub fn scroll(pattern: &IUIAutomationScrollPattern, up: bool) -> Result<()> {
    let vertical = if up {
        ScrollAmount_SmallDecrement
    } else {
        ScrollAmount_SmallIncrement
    };
    // SAFETY: see module docs.
    unsafe { pattern.Scroll(ScrollAmount_NoAmount, vertical) }
}

pub fn hex(error: &Error) -> String {
    format!("0x{:08X}", error.code().0 as u32)
}
