// SPDX-License-Identifier: GPL-3.0-only

//! The four input actions, driven through UI Automation patterns on an already verified element.

use openskydive_core::Failure;
use openskydive_platform::{Input, Performed, Permit};
use windows::Win32::UI::Accessibility::{
    IUIAutomation, IUIAutomationElement, IUIAutomationInvokePattern, IUIAutomationScrollPattern,
    IUIAutomationValuePattern, UIA_InvokePatternId, UIA_ScrollPatternId, UIA_ValuePatternId,
};
use windows::core::{BSTR, Error};

use crate::uia;

/// How many ancestors are searched for something that scrolls, the control itself included.
const SCROLL_SEARCH_DEPTH: usize = 15;

fn refused(error: Error) -> Failure {
    Failure(format!("控件未接受该操作（{}）", uia::hex(&error)))
}

fn observed(changed: bool) -> Performed {
    if changed {
        Performed::Observed
    } else {
        Performed::Accepted
    }
}

/// The value of an element that has a Value pattern. `None` when it has none or cannot be read.
fn current_value(element: &IUIAutomationElement) -> Option<String> {
    let pattern = uia::pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId).ok()??;
    uia::value(&pattern).ok().map(|value| value.to_string())
}

pub fn perform(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    input: Input<'_>,
    permit: &Permit,
) -> Result<Performed, Failure> {
    match input {
        Input::Click => click(element, permit),
        Input::Type(text) => type_text(element, text, permit),
        Input::ScrollUp => scroll(automation, element, true, permit),
        Input::ScrollDown => scroll(automation, element, false, permit),
    }
}

fn click(element: &IUIAutomationElement, permit: &Permit) -> Result<Performed, Failure> {
    let invoke = uia::pattern::<IUIAutomationInvokePattern>(element, UIA_InvokePatternId)
        .map_err(refused)?
        .ok_or_else(|| Failure::from("控件未接受该操作"))?;
    let before = current_value(element);
    permit.commit()?;
    uia::invoke(&invoke).map_err(refused)?;
    let after = current_value(element);
    Ok(observed(
        matches!((before, after), (Some(before), Some(after)) if before != after),
    ))
}

fn type_text(element: &IUIAutomationElement, text: &str, permit: &Permit) -> Result<Performed, Failure> {
    let not_editable = || Failure::from("仅支持可编辑文本控件");
    let pattern = uia::pattern::<IUIAutomationValuePattern>(element, UIA_ValuePatternId)
        .map_err(refused)?
        .ok_or_else(not_editable)?;
    if uia::is_read_only(&pattern).map_err(refused)? {
        return Err(not_editable());
    }
    let before = uia::value(&pattern).map_err(refused)?;
    let old: &[u16] = &before;
    // Without a usable selection the text goes to the end, keeping everything already there.
    let (start, end) = uia::selection(element, old).unwrap_or((old.len(), old.len()));
    let mut spliced: Vec<u16> = Vec::with_capacity(old.len() + text.len());
    spliced.extend_from_slice(&old[..start]);
    spliced.extend(text.encode_utf16());
    spliced.extend_from_slice(&old[end..]);
    permit.commit()?;
    uia::set_value(&pattern, &BSTR::from_wide(&spliced)).map_err(refused)?;
    let changed = uia::value(&pattern).is_ok_and(|after| *after != *old);
    Ok(observed(changed))
}

fn scroll(
    automation: &IUIAutomation,
    element: &IUIAutomationElement,
    up: bool,
    permit: &Permit,
) -> Result<Performed, Failure> {
    let walker = uia::control_walker(automation).map_err(refused)?;
    let mut candidate = element.clone();
    let mut scroller = None;
    for _ in 0..SCROLL_SEARCH_DEPTH {
        if let Some(pattern) = uia::pattern::<IUIAutomationScrollPattern>(&candidate, UIA_ScrollPatternId)
            .ok()
            .flatten()
            .filter(uia::vertically_scrollable)
        {
            scroller = Some(pattern);
            break;
        }
        match uia::parent(&walker, &candidate) {
            Some(parent) => candidate = parent,
            None => break,
        }
    }
    let scroller = scroller.ok_or_else(|| Failure::from("未找到可访问的滚动条"))?;
    let before = uia::vertical_percent(&scroller);
    permit.commit()?;
    uia::scroll(&scroller, up).map_err(refused)?;
    let after = uia::vertical_percent(&scroller);
    Ok(observed(
        matches!((before, after), (Some(before), Some(after)) if before != after),
    ))
}
