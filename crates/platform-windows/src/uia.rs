// SPDX-License-Identifier: GPL-3.0-only

//! Thin safe wrappers over the UI Automation calls this crate needs. Every call goes through an
//! interface reference that is alive for the call, with out-parameters owned by the bindings, so
//! the only precondition is that the calling thread is in a COM apartment (see `com::init`).

use windows::Win32::Foundation::{E_NOINTERFACE, POINT, RECT};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationScrollPattern,
    IUIAutomationTextPattern, IUIAutomationTreeWalker, IUIAutomationValuePattern, ScrollAmount_NoAmount,
    ScrollAmount_SmallDecrement, ScrollAmount_SmallIncrement, TextPatternRangeEndpoint_End,
    TextPatternRangeEndpoint_Start, UIA_PATTERN_ID, UIA_TextPatternId,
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

/// Localized control type and name joined with ` · `, at most 140 characters.
pub fn caption(element: &IUIAutomationElement) -> String {
    // SAFETY: see module docs.
    let kind = unsafe { element.CurrentLocalizedControlType() };
    // SAFETY: see module docs.
    let name = unsafe { element.CurrentName() };
    let parts: Vec<String> = [kind, name]
        .into_iter()
        .filter_map(|part| part.ok())
        .map(|part| part.to_string())
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" · ").chars().take(140).collect()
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
