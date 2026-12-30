//! Narrow macOS AppKit platform adapter (clipboard image & accessibility preferences),
//! intentionally decoupled from AVFoundation video playback so UI modules like `text_input`
//! do not depend on the playback seam.

use std::path::Path;

#[cfg(target_os = "macos")]
use std::ffi::{CString, c_char};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn avp_has_clipboard_image() -> bool;
    fn avp_save_clipboard_image(dest_png_path: *const c_char) -> bool;
    fn avp_prefers_reduced_motion() -> bool;
}

pub fn has_clipboard_image() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        avp_has_clipboard_image()
    }
    #[cfg(not(target_os = "macos"))]
    false
}

pub fn save_clipboard_image(dest_png: &Path) -> bool {
    #[cfg(target_os = "macos")]
    {
        let Some(s) = dest_png.to_str() else {
            return false;
        };
        let Ok(cstr) = CString::new(s) else {
            return false;
        };
        unsafe { avp_save_clipboard_image(cstr.as_ptr()) }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = dest_png;
        false
    }
}

pub fn prefers_reduced_motion() -> bool {
    #[cfg(target_os = "macos")]
    unsafe {
        avp_prefers_reduced_motion()
    }
    #[cfg(not(target_os = "macos"))]
    false
}
