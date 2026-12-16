// SPDX-License-Identifier: GPL-3.0-only

//! Thin, owned wrapper over `AXUIElement` with the attribute reads the target needs.

use std::ptr::{self, NonNull};

use objc2_application_services::{AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType};
use objc2_core_foundation::{CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};

pub(crate) const ROLE: &str = "AXRole";
pub(crate) const VALUE: &str = "AXValue";
pub(crate) const TEXT_ROLES: [&str; 3] = ["AXTextField", "AXTextArea", "AXComboBox"];
pub(crate) const PRESS: &str = "AXPress";
pub(crate) const DECREMENT: &str = "AXDecrement";
pub(crate) const INCREMENT: &str = "AXIncrement";
const SECURE_SUBROLE: &str = "AXSecureTextField";
const MAX_CAPTION: usize = 140;

pub(crate) struct Element(CFRetained<AXUIElement>);

// SAFETY: an AXUIElement is an immutable, reference-counted handle to an out-of-process object;
// the Accessibility API may be called from any thread.
unsafe impl Send for Element {}

impl Element {
    /// The control under a point of the global desktop space. Needs the Accessibility permission.
    pub(crate) fn at(point: CGPoint) -> Option<Self> {
        // SAFETY: plain C call without arguments.
        if !unsafe { AXIsProcessTrusted() } {
            return None;
        }
        // SAFETY: plain C call without arguments.
        let system = unsafe { AXUIElement::new_system_wide() };
        let mut found: *const AXUIElement = ptr::null();
        // SAFETY: `found` is a valid out-pointer for the call.
        let status =
            unsafe { system.copy_element_at_position(point.x as f32, point.y as f32, NonNull::from(&mut found)) };
        if status != AXError::Success {
            return None;
        }
        // SAFETY: on success the Copy rule hands over one retained reference.
        NonNull::new(found.cast_mut()).map(|found| Self(unsafe { CFRetained::from_raw(found) }))
    }

    pub(crate) fn attribute(&self, name: &str) -> Option<CFRetained<CFType>> {
        let mut value: *const CFType = ptr::null();
        // SAFETY: `value` is a valid out-pointer for the call.
        let status = unsafe {
            self.0
                .copy_attribute_value(&CFString::from_str(name), NonNull::from(&mut value))
        };
        if status != AXError::Success {
            return None;
        }
        // SAFETY: on success the Copy rule hands over one retained reference.
        NonNull::new(value.cast_mut()).map(|value| unsafe { CFRetained::from_raw(value) })
    }

    pub(crate) fn string(&self, name: &str) -> Option<String> {
        let value = self.attribute(name)?;
        value.downcast_ref::<CFString>().map(ToString::to_string)
    }

    /// An attribute value that is itself an accessibility element.
    pub(crate) fn element(&self, name: &str) -> Option<Self> {
        Self::from_value(self.attribute(name)?)
    }

    pub(crate) fn from_value(value: CFRetained<CFType>) -> Option<Self> {
        value.downcast::<AXUIElement>().ok().map(Self)
    }

    pub(crate) fn frame(&self) -> Option<CGRect> {
        let origin = self.attribute("AXPosition")?;
        let size = self.attribute("AXSize")?;
        let mut position = CGPoint::ZERO;
        let mut extent = CGSize::ZERO;
        let origin = origin.downcast_ref::<AXValue>()?;
        let size = size.downcast_ref::<AXValue>()?;
        // SAFETY: each pointer addresses a live local of the structure type requested.
        let read = unsafe {
            origin.value(AXValueType::CGPoint, NonNull::from(&mut position).cast())
                && size.value(AXValueType::CGSize, NonNull::from(&mut extent).cast())
        };
        read.then(|| CGRect::new(position, extent))
    }

    /// Role, title and description, as far as present, joined for display and identity checks.
    pub(crate) fn caption(&self) -> String {
        let parts: Vec<String> = [ROLE, "AXTitle", "AXDescription"]
            .into_iter()
            .filter_map(|name| self.string(name))
            .filter(|part| !part.is_empty())
            .collect();
        parts.join(" · ").chars().take(MAX_CAPTION).collect()
    }

    pub(crate) fn is_secure(&self) -> bool {
        self.string("AXSubrole").as_deref() == Some(SECURE_SUBROLE)
    }

    pub(crate) fn pid(&self) -> Option<i32> {
        let mut pid = 0;
        // SAFETY: `pid` is a valid out-pointer for the call.
        let status = unsafe { self.0.pid(NonNull::from(&mut pid)) };
        (status == AXError::Success).then_some(pid)
    }

    /// `CFEqual`: the same accessibility object, not merely the same address.
    pub(crate) fn same(&self, other: &Self) -> bool {
        let (a, b): (&CFType, &CFType) = (self.0.as_ref(), other.0.as_ref());
        a == b
    }

    pub(crate) fn perform(&self, action: &str) -> AXError {
        // SAFETY: both arguments are valid references.
        unsafe { self.0.perform_action(&CFString::from_str(action)) }
    }

    pub(crate) fn set(&self, name: &str, value: &CFType) -> AXError {
        // SAFETY: both arguments are valid references.
        unsafe { self.0.set_attribute_value(&CFString::from_str(name), value) }
    }
}
