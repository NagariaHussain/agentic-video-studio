use std::ffi::{CString, c_char, c_void};
use std::path::Path;

#[cfg(target_os = "macos")]
use core_foundation::base::TCFType;
#[cfg(target_os = "macos")]
use core_video::pixel_buffer::{CVPixelBuffer, CVPixelBufferRef};

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn avp_create(path: *const c_char) -> *mut c_void;
    fn avp_destroy(handle: *mut c_void);
    fn avp_play(handle: *mut c_void);
    fn avp_replay(handle: *mut c_void);
    fn avp_replay_with_rate(handle: *mut c_void, rate: f32);
    fn avp_pause(handle: *mut c_void);
    fn avp_is_playing(handle: *mut c_void) -> bool;
    fn avp_is_at_end(handle: *mut c_void) -> bool;
    fn avp_current_rate(handle: *mut c_void) -> f32;
    fn avp_set_rate(handle: *mut c_void, rate: f32);
    fn avp_shuttle(handle: *mut c_void, rate: f32) -> bool;
    fn avp_seek_and_play(handle: *mut c_void, seconds: f64);
    fn avp_seek(handle: *mut c_void, seconds: f64);
    fn avp_duration(handle: *mut c_void) -> f64;
    fn avp_current_time(handle: *mut c_void) -> f64;
    fn avp_copy_current_frame(handle: *mut c_void) -> *mut c_void;
    fn avp_request_preview(handle: *mut c_void, seconds: f64);
    fn avp_copy_preview_frame(handle: *mut c_void) -> *mut c_void;
    fn avp_has_clipboard_image() -> bool;
    fn avp_save_clipboard_image(dest_png_path: *const c_char) -> bool;
    fn avp_prefers_reduced_motion() -> bool;
}

pub struct VideoPlayer {
    handle: *mut c_void,
    rate: f32,
}

impl VideoPlayer {
    pub fn open(path: &Path) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let c_path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
            let handle = unsafe { avp_create(c_path.as_ptr()) };
            if handle.is_null() {
                None
            } else {
                Some(Self { handle, rate: 1.0 })
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            None
        }
    }

    pub fn play(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_play(self.handle);
        }
    }

    pub fn replay(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_replay(self.handle);
        }
    }

    pub fn replay_with_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 4.0);
        #[cfg(target_os = "macos")]
        unsafe {
            avp_replay_with_rate(self.handle, self.rate);
        }
    }

    pub fn pause(&self) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_pause(self.handle);
        }
    }

    pub fn is_playing(&self) -> bool {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_is_playing(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    pub fn is_at_end(&self) -> bool {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_is_at_end(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    #[allow(dead_code)]
    pub fn toggle_play(&self) -> bool {
        if self.is_playing() {
            self.pause();
            false
        } else {
            self.play();
            true
        }
    }

    pub fn rate(&self) -> f32 {
        self.rate
    }

    pub fn active_rate(&self) -> f32 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_current_rate(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.rate = rate.clamp(0.25, 4.0);
        #[cfg(target_os = "macos")]
        unsafe {
            avp_set_rate(self.handle, self.rate);
        }
    }

    pub fn shuttle(&mut self, rate: f32) -> bool {
        if rate > 0.0 {
            self.rate = rate.clamp(0.25, 4.0);
        }
        #[cfg(target_os = "macos")]
        unsafe {
            avp_shuttle(self.handle, rate)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    pub fn seek(&self, seconds: f64) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_seek(self.handle, seconds);
        }
    }

    pub fn seek_and_play(&self, seconds: f64) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_seek_and_play(self.handle, seconds);
        }
    }

    pub fn duration(&self) -> f64 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_duration(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    pub fn current_time(&self) -> f64 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_current_time(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    #[cfg(target_os = "macos")]
    pub fn copy_current_frame(&self) -> Option<CVPixelBuffer> {
        unsafe {
            let ptr = avp_copy_current_frame(self.handle);
            if ptr.is_null() {
                return None;
            }
            Some(CVPixelBuffer::wrap_under_create_rule(ptr as CVPixelBufferRef))
        }
    }

    pub fn request_preview(&self, seconds: f64) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_request_preview(self.handle, seconds);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = seconds;
    }

    #[cfg(target_os = "macos")]
    pub fn copy_preview_frame(&self) -> Option<CVPixelBuffer> {
        unsafe {
            let ptr = avp_copy_preview_frame(self.handle);
            if ptr.is_null() {
                return None;
            }
            Some(CVPixelBuffer::wrap_under_create_rule(ptr as CVPixelBufferRef))
        }
    }
}

impl Drop for VideoPlayer {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if !self.handle.is_null() {
            unsafe {
                avp_destroy(self.handle);
            }
            self.handle = std::ptr::null_mut();
        }
    }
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
