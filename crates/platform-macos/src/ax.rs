// SPDX-License-Identifier: GPL-3.0-only

//! Thin, owned wrapper over `AXUIElement` with the attribute reads the target needs.

use std::ptr::{self, NonNull};

use objc2_application_services::{
    AXCopyMultipleAttributeOptions, AXError, AXIsProcessTrusted, AXUIElement, AXValue, AXValueType,
};
use objc2_core_foundation::{CFArray, CFBoolean, CFRetained, CFString, CFType, CGPoint, CGRect, CGSize};

pub(crate) const ROLE: &str = "AXRole";
pub(crate) const VALUE: &str = "AXValue";
pub(crate) const TEXT_ROLES: [&str; 3] = ["AXTextField", "AXTextArea", "AXComboBox"];
const SELECTED_TEXT: &str = "AXSelectedText";
pub(crate) const PRESS: &str = "AXPress";
pub(crate) const DECREMENT: &str = "AXDecrement";
pub(crate) const INCREMENT: &str = "AXIncrement";
const SECURE_SUBROLE: &str = "AXSecureTextField";
const MAX_CAPTION: usize = 140;

#[derive(Clone)]
pub(crate) struct Element(CFRetained<AXUIElement>);

/// AppKit may expose a field editor (and AXSelectedText) only while focused.
/// Discovery checks capabilities, never field contents. Resolve again on approval.
#[derive(Debug, PartialEq)]
pub(crate) enum TextInput {
    Selection,
    EmptyField,
}

impl TextInput {
    pub(crate) fn supported(role: &str, writable: impl Fn(&str) -> bool) -> Option<Self> {
        if !TEXT_ROLES.contains(&role) {
            return None;
        }
        if writable(SELECTED_TEXT) {
            return Some(Self::Selection);
        }
        (role == "AXTextField" && writable(VALUE)).then_some(Self::EmptyField)
    }

    /// A whole-value write is an insertion only for a known empty string.
    pub(crate) fn attribute(self, before: Option<&CFType>) -> Option<&'static str> {
        match self {
            Self::Selection => Some(SELECTED_TEXT),
            Self::EmptyField => {
                let value = before?.downcast_ref::<CFString>()?;
                (value.length() == 0).then_some(VALUE)
            }
        }
    }
}

/// Whether this process may read and drive other applications' controls.
pub(crate) fn trusted() -> bool {
    // SAFETY: plain C call without arguments.
    unsafe { AXIsProcessTrusted() }
}

/// A string attribute value, as far as it is one.
pub(crate) fn text(value: &CFType) -> Option<String> {
    value.downcast_ref::<CFString>().map(ToString::to_string)
}

/// A boolean attribute value, as far as it is one.
pub(crate) fn flag(value: &CFType) -> Option<bool> {
    value.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)
}

/// The frame described by an `AXPosition` and an `AXSize` value, in global points.
pub(crate) fn rect(origin: &CFType, size: &CFType) -> Option<CGRect> {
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
pub(crate) fn caption(role: Option<&str>, title: Option<&str>, description: Option<&str>) -> String {
    let parts: Vec<&str> = [role, title, description]
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    parts.join(" · ").chars().take(MAX_CAPTION).collect()
}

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
        self.attribute(name).as_deref().and_then(text)
    }

    pub(crate) fn flag(&self, name: &str) -> Option<bool> {
        self.attribute(name).as_deref().and_then(flag)
    }

    /// The accessibility element of a running process.
    pub(crate) fn application(pid: i32) -> Self {
        // SAFETY: plain C call without pointer arguments.
        Self(unsafe { AXUIElement::new_application(pid) })
    }

    /// Bounds how long one request through this handle may wait for its application.
    pub(crate) fn timeout(self, seconds: f32) -> Self {
        // SAFETY: plain C call on a valid element.
        let _ = unsafe { self.0.set_messaging_timeout(seconds) };
        self
    }

    /// One request for several attributes. The result has one value per name, in order; a
    /// value that could not be read is an error marker that no typed accessor accepts.
    pub(crate) fn values(&self, names: &CFArray) -> Option<Vec<CFRetained<CFType>>> {
        let mut values: *const CFArray = ptr::null();
        // SAFETY: `values` is a valid out-pointer for the call.
        let status = unsafe {
            self.0
                .copy_multiple_attribute_values(names, AXCopyMultipleAttributeOptions(0), NonNull::from(&mut values))
        };
        if status != AXError::Success {
            return None;
        }
        // SAFETY: on success the Copy rule hands over one retained reference.
        let values = NonNull::new(values.cast_mut()).map(|values| unsafe { CFRetained::from_raw(values) })?;
        // SAFETY: the array holds one CF object per requested attribute.
        let values = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(values) };
        Some(values.to_vec())
    }

    /// At most `max` elements of an array attribute. `None` when it cannot be read.
    pub(crate) fn elements(&self, name: &str, max: usize) -> Option<Vec<Self>> {
        let mut values: *const CFArray = ptr::null();
        // SAFETY: `values` is a valid out-pointer for the call.
        let status = unsafe {
            self.0.copy_attribute_values(
                &CFString::from_str(name),
                0,
                max.try_into().unwrap_or(isize::MAX),
                NonNull::from(&mut values),
            )
        };
        if status != AXError::Success {
            return None;
        }
        // SAFETY: on success the Copy rule hands over one retained reference.
        let values = NonNull::new(values.cast_mut()).map(|values| unsafe { CFRetained::from_raw(values) })?;
        // SAFETY: the array holds CF objects, and anything that is not an element is skipped below.
        let values = unsafe { CFRetained::cast_unchecked::<CFArray<CFType>>(values) };
        Some(values.iter().filter_map(Self::from_value).collect())
    }

    /// The names of the actions the element performs.
    pub(crate) fn actions(&self) -> Vec<String> {
        let mut names: *const CFArray = ptr::null();
        // SAFETY: `names` is a valid out-pointer for the call.
        let status = unsafe { self.0.copy_action_names(NonNull::from(&mut names)) };
        if status != AXError::Success {
            return Vec::new();
        }
        // SAFETY: on success the Copy rule hands over one retained reference.
        let Some(names) = NonNull::new(names.cast_mut()).map(|names| unsafe { CFRetained::from_raw(names) }) else {
            return Vec::new();
        };
        // SAFETY: action names are strings.
        let names = unsafe { CFRetained::cast_unchecked::<CFArray<CFString>>(names) };
        names.iter().map(|name| name.to_string()).collect()
    }

    /// Whether the attribute exists and the application lets others set it.
    pub(crate) fn settable(&self, name: &str) -> bool {
        let mut settable = 0u8;
        // SAFETY: `settable` is a valid out-pointer for the call.
        let status = unsafe {
            self.0
                .is_attribute_settable(&CFString::from_str(name), NonNull::from(&mut settable))
        };
        status == AXError::Success && settable != 0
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
        rect(&origin, &size)
    }

    pub(crate) fn caption(&self) -> String {
        caption(
            self.string(ROLE).as_deref(),
            self.string("AXTitle").as_deref(),
            self.string("AXDescription").as_deref(),
        )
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

#[cfg(test)]
mod tests {
    use objc2_core_foundation::{CFNumber, CFString};

    use super::{SELECTED_TEXT, TextInput, VALUE};

    #[test]
    fn value_only_insertion_needs_a_known_empty_single_line_field() {
        let value_only = |name: &str| name == VALUE;
        let field = || TextInput::supported("AXTextField", value_only).unwrap();
        assert_eq!(field().attribute(Some(&CFString::from_str(""))), Some(VALUE));
        for old in [" ", "原内容"] {
            assert_eq!(field().attribute(Some(&CFString::from_str(old))), None);
        }
        assert_eq!(field().attribute(Some(&CFNumber::new_f64(0.0))), None);
        assert_eq!(field().attribute(None), None);
        for role in ["AXTextArea", "AXComboBox", "AXButton", "AXSecureTextField"] {
            assert_eq!(TextInput::supported(role, value_only), None);
        }
        assert_eq!(TextInput::supported("AXTextField", |_| false), None);
    }

    #[test]
    fn a_writable_selection_always_wins_over_whole_value_replacement() {
        let route = TextInput::supported("AXTextField", |_| true).unwrap();
        assert_eq!(
            route.attribute(Some(&CFString::from_str("原内容"))),
            Some(SELECTED_TEXT)
        );
    }
}
