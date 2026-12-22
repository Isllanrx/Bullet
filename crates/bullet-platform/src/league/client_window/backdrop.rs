#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowBackdrop {
    None,
    Transparent,
    Mica,
    Acrylic,
    Tabbed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BackdropValues {
    pub system_backdrop: i32,
    pub extend_frame: bool,
}

#[must_use]
pub const fn backdrop_values(kind: WindowBackdrop) -> BackdropValues {
    let (system_backdrop, extend_frame) = match kind {
        WindowBackdrop::None => (1, false),
        WindowBackdrop::Transparent => (1, true),
        WindowBackdrop::Mica => (2, true),
        WindowBackdrop::Acrylic => (3, true),
        WindowBackdrop::Tabbed => (4, true),
    };
    BackdropValues {
        system_backdrop,
        extend_frame,
    }
}

#[cfg(windows)]
mod apply {
    use std::ffi::c_void;

    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWINDOWATTRIBUTE,
        DwmExtendFrameIntoClientArea, DwmSetWindowAttribute,
    };
    use windows::Win32::UI::Controls::MARGINS;

    use super::{WindowBackdrop, backdrop_values};
    use crate::error::PlatformError;

    fn set_attribute(
        hwnd: HWND,
        attribute: DWMWINDOWATTRIBUTE,
        value: i32,
    ) -> Result<(), PlatformError> {
        let size = u32::try_from(std::mem::size_of::<i32>()).unwrap_or(4);
        unsafe {
            DwmSetWindowAttribute(
                hwnd,
                attribute,
                std::ptr::from_ref(&value).cast::<c_void>(),
                size,
            )
        }
        .map_err(|e| {
            PlatformError::Window(format!(
                "DwmSetWindowAttribute({}) failed: {e}",
                attribute.0
            ))
        })
    }

    pub fn set_window_backdrop(hwnd: HWND, kind: WindowBackdrop) -> Result<(), PlatformError> {
        let values = backdrop_values(kind);
        let edge = if values.extend_frame { -1 } else { 0 };
        let margins = MARGINS {
            cxLeftWidth: edge,
            cxRightWidth: edge,
            cyTopHeight: edge,
            cyBottomHeight: edge,
        };
        unsafe { DwmExtendFrameIntoClientArea(hwnd, &margins) }.map_err(|e| {
            PlatformError::Window(format!("DwmExtendFrameIntoClientArea failed: {e}"))
        })?;
        set_attribute(hwnd, DWMWA_SYSTEMBACKDROP_TYPE, values.system_backdrop)
    }

    pub fn set_window_dark_mode(hwnd: HWND, dark: bool) -> Result<(), PlatformError> {
        set_attribute(hwnd, DWMWA_USE_IMMERSIVE_DARK_MODE, i32::from(dark))
    }
}

#[cfg(windows)]
pub use apply::{set_window_backdrop, set_window_dark_mode};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn none_restores_the_frame_and_removes_the_backdrop() {
        assert_eq!(
            backdrop_values(WindowBackdrop::None),
            BackdropValues {
                system_backdrop: 1,
                extend_frame: false
            }
        );
    }

    #[test]
    fn every_visible_backdrop_extends_the_frame() {
        let kinds = [
            (WindowBackdrop::Transparent, 1),
            (WindowBackdrop::Mica, 2),
            (WindowBackdrop::Acrylic, 3),
            (WindowBackdrop::Tabbed, 4),
        ];
        for (kind, expected) in kinds {
            let values = backdrop_values(kind);
            assert!(values.extend_frame, "{kind:?}");
            assert_eq!(values.system_backdrop, expected, "{kind:?}");
        }
    }
}
