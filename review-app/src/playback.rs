//! Deep playback session module backed by a narrow `MediaBackend` seam.
//!
//! Owns the single source of truth for playback speed tables, J/K/L shuttle progression,
//! end-of-video / replay transitions, deferred saved-position clamping, throttled playhead
//! persistence, frame-surface diffing, and first-frame load timeout.

use std::path::Path;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use std::ffi::{CString, c_char, c_void};

#[cfg(target_os = "macos")]
use core_foundation::base::TCFType;
#[cfg(target_os = "macos")]
use core_video::pixel_buffer::{CVPixelBuffer, CVPixelBufferRef};

pub const PLAYBACK_SPEEDS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
pub const FORWARD_SHUTTLE_STEPS: &[f32] = &[1.0, 1.5, 2.0, 3.0, 4.0];
pub const REVERSE_SHUTTLE_STEPS: &[f32] = &[-1.0, -2.0, -4.0];
pub const MIN_RATE: f32 = 0.25;
pub const MAX_RATE: f32 = 4.0;
pub const END_EPSILON_SEC: f64 = 0.015;
pub const RESTORE_END_MARGIN_SEC: f64 = 0.5;
pub const FRAME_LOAD_TIMEOUT: Duration = Duration::from_secs(5);
pub const REVERSE_FALLBACK_JUMP_SEC: f64 = -5.0;

#[cfg(target_os = "macos")]
unsafe extern "C" {
    fn avp_create(path: *const c_char) -> *mut c_void;
    fn avp_destroy(handle: *mut c_void);
    fn avp_play(handle: *mut c_void);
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
}

/// Opaque decoded video frame handle hiding macOS `CVPixelBuffer` details from UI callers.
#[derive(Clone)]
pub struct VideoFrame {
    inner: FrameInner,
}

#[derive(Clone)]
enum FrameInner {
    #[cfg(target_os = "macos")]
    PixelBuffer(CVPixelBuffer),
    #[cfg(any(test, not(target_os = "macos")))]
    Synthetic { id: u64, width: f32, height: f32 },
}

impl VideoFrame {
    #[cfg(target_os = "macos")]
    fn from_pixel_buffer(buffer: CVPixelBuffer) -> Self {
        Self {
            inner: FrameInner::PixelBuffer(buffer),
        }
    }

    #[cfg(any(test, not(target_os = "macos")))]
    pub fn synthetic(id: u64, width: f32, height: f32) -> Self {
        Self {
            inner: FrameInner::Synthetic { id, width, height },
        }
    }

    pub fn aspect_ratio(&self) -> Option<f32> {
        let (w, h) = match &self.inner {
            #[cfg(target_os = "macos")]
            FrameInner::PixelBuffer(buf) => (buf.get_width() as f32, buf.get_height() as f32),
            #[cfg(any(test, not(target_os = "macos")))]
            FrameInner::Synthetic { width, height, .. } => (*width, *height),
        };
        if w > 1.0 && h > 1.0 {
            Some(w / h)
        } else {
            None
        }
    }

    pub fn same_surface(&self, other: &Self) -> bool {
        match (&self.inner, &other.inner) {
            #[cfg(target_os = "macos")]
            (FrameInner::PixelBuffer(a), FrameInner::PixelBuffer(b)) => {
                a.as_concrete_TypeRef() == b.as_concrete_TypeRef()
            }
            #[cfg(any(test, not(target_os = "macos")))]
            (
                FrameInner::Synthetic { id: a, .. },
                FrameInner::Synthetic { id: b, .. },
            ) => a == b,
            #[allow(unreachable_patterns)]
            _ => false,
        }
    }

    #[cfg(target_os = "macos")]
    pub fn pixel_buffer(&self) -> Option<CVPixelBuffer> {
        match &self.inner {
            FrameInner::PixelBuffer(buf) => Some(buf.clone()),
            #[cfg(test)]
            FrameInner::Synthetic { .. } => None,
        }
    }
}

/// Port at the OS media decoder seam. Two concrete adapters exist:
/// `AvFoundationBackend` in production and `FakeMediaBackend` in unit tests.
pub trait MediaBackend {
    fn play(&mut self, rate: f32);
    fn replay(&mut self, rate: f32);
    fn pause(&mut self);
    fn set_rate(&mut self, rate: f32);
    fn shuttle(&mut self, rate: f32) -> bool;
    fn seek(&mut self, seconds: f64);
    fn seek_and_play(&mut self, seconds: f64, rate: f32);
    fn is_playing(&self) -> bool;
    fn is_at_end(&self) -> bool;
    fn active_rate(&self) -> f32;
    fn duration(&self) -> f64;
    fn current_time(&self) -> f64;
    fn copy_current_frame(&self) -> Option<VideoFrame>;
    fn request_preview(&self, seconds: f64);
    fn copy_preview_frame(&self) -> Option<VideoFrame>;
}

/// Production macOS AVFoundation adapter satisfying `MediaBackend`.
pub struct AvFoundationBackend {
    #[cfg(target_os = "macos")]
    handle: *mut c_void,
}

impl AvFoundationBackend {
    pub fn open(path: &Path) -> Option<Self> {
        #[cfg(target_os = "macos")]
        {
            let c_path = CString::new(path.to_string_lossy().as_bytes()).ok()?;
            let handle = unsafe { avp_create(c_path.as_ptr()) };
            if handle.is_null() {
                None
            } else {
                Some(Self { handle })
            }
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = path;
            None
        }
    }
}

impl MediaBackend for AvFoundationBackend {
    fn play(&mut self, rate: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_set_rate(self.handle, rate);
            avp_play(self.handle);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = rate;
    }

    fn replay(&mut self, rate: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_replay_with_rate(self.handle, rate);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = rate;
    }

    fn pause(&mut self) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_pause(self.handle);
        }
    }

    fn set_rate(&mut self, rate: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_set_rate(self.handle, rate);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = rate;
    }

    fn shuttle(&mut self, rate: f32) -> bool {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_shuttle(self.handle, rate)
        }
        #[cfg(not(target_os = "macos"))]
        {
            let _ = rate;
            false
        }
    }

    fn seek(&mut self, seconds: f64) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_seek(self.handle, seconds);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = seconds;
    }

    fn seek_and_play(&mut self, seconds: f64, rate: f32) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_set_rate(self.handle, rate);
            avp_seek_and_play(self.handle, seconds);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = (seconds, rate);
    }

    fn is_playing(&self) -> bool {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_is_playing(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    fn is_at_end(&self) -> bool {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_is_at_end(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        false
    }

    fn active_rate(&self) -> f32 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_current_rate(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    fn duration(&self) -> f64 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_duration(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    fn current_time(&self) -> f64 {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_current_time(self.handle)
        }
        #[cfg(not(target_os = "macos"))]
        0.0
    }

    fn copy_current_frame(&self) -> Option<VideoFrame> {
        #[cfg(target_os = "macos")]
        unsafe {
            let ptr = avp_copy_current_frame(self.handle);
            if ptr.is_null() {
                None
            } else {
                Some(VideoFrame::from_pixel_buffer(
                    CVPixelBuffer::wrap_under_create_rule(ptr as CVPixelBufferRef),
                ))
            }
        }
        #[cfg(not(target_os = "macos"))]
        None
    }

    fn request_preview(&self, seconds: f64) {
        #[cfg(target_os = "macos")]
        unsafe {
            avp_request_preview(self.handle, seconds);
        }
        #[cfg(not(target_os = "macos"))]
        let _ = seconds;
    }

    fn copy_preview_frame(&self) -> Option<VideoFrame> {
        #[cfg(target_os = "macos")]
        unsafe {
            let ptr = avp_copy_preview_frame(self.handle);
            if ptr.is_null() {
                None
            } else {
                Some(VideoFrame::from_pixel_buffer(
                    CVPixelBuffer::wrap_under_create_rule(ptr as CVPixelBufferRef),
                ))
            }
        }
        #[cfg(not(target_os = "macos"))]
        None
    }
}

impl Drop for AvFoundationBackend {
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

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PlaybackEvent {
    Played(f32),
    Replayed(f32),
    Paused,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ShuttleReverseOutcome {
    Reversing(f32),
    FallbackSeek,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct TickOutcome {
    pub dirty: bool,
    pub playhead_moved: bool,
    pub updated_duration: Option<f64>,
    pub position_to_save: Option<f64>,
}

pub fn clamp_rate(rate: f32) -> f32 {
    rate.clamp(MIN_RATE, MAX_RATE)
}

pub fn compute_restore_position(saved_pos: f64, duration: f64, duration_known: bool) -> f64 {
    if saved_pos <= 0.1 {
        return 0.0;
    }
    if !duration_known {
        return saved_pos;
    }
    if duration > 1.5 && saved_pos >= duration - RESTORE_END_MARGIN_SEC {
        0.0
    } else if duration > 0.1 {
        saved_pos.clamp(0.0, duration)
    } else {
        saved_pos
    }
}

pub struct PlaybackSession<B: MediaBackend = AvFoundationBackend> {
    backend: Option<B>,
    desired_rate: f32,
    current_frame: Option<VideoFrame>,
    opened_at: Instant,
    load_error: Option<String>,
    current_time: f64,
    duration: f64,
    is_playing: bool,
    is_at_end: bool,
    last_saved_pos: f64,
    last_pos_save: Instant,
    pending_restore_sec: Option<f64>,
}

impl PlaybackSession<AvFoundationBackend> {
    pub fn open_file(path: &Path) -> (Option<AvFoundationBackend>, Option<String>, f64) {
        if !path.exists() {
            return (
                None,
                Some("Video file not found on disk.".to_string()),
                0.0,
            );
        }
        match AvFoundationBackend::open(path) {
            Some(backend) => {
                let dur = backend.duration();
                (Some(backend), None, dur)
            }
            None => (
                None,
                Some("Unable to open video with AVFoundation.".to_string()),
                0.0,
            ),
        }
    }
}

impl<B: MediaBackend> PlaybackSession<B> {
    pub fn new(
        mut backend: Option<B>,
        load_error: Option<String>,
        fallback_duration: f64,
        saved_pos: f64,
        now: Instant,
    ) -> Self {
        let backend_dur = backend.as_ref().map(|b| b.duration()).unwrap_or(0.0);
        let duration_known = backend_dur > 0.1 || fallback_duration > 1.5;
        let effective_dur = if backend_dur > 0.1 {
            backend_dur
        } else {
            fallback_duration.max(1.0)
        };
        let restore_pos = compute_restore_position(saved_pos, effective_dur, duration_known);
        if restore_pos > 0.1 {
            if let Some(b) = backend.as_mut() {
                b.seek(restore_pos);
            }
        }
        Self {
            backend,
            desired_rate: 1.0,
            current_frame: None,
            opened_at: now,
            load_error,
            current_time: restore_pos,
            duration: effective_dur,
            is_playing: false,
            is_at_end: false,
            last_saved_pos: restore_pos,
            last_pos_save: now,
            pending_restore_sec: if restore_pos > 0.1 {
                Some(restore_pos)
            } else {
                None
            },
        }
    }

    pub fn current_time(&self) -> f64 {
        self.current_time
    }

    pub fn duration(&self) -> f64 {
        self.duration
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn is_at_end(&self) -> bool {
        self.is_at_end
    }

    pub fn rate(&self) -> f32 {
        self.desired_rate
    }

    pub fn load_error(&self) -> Option<&str> {
        self.load_error.as_deref()
    }

    pub fn current_frame(&self) -> Option<&VideoFrame> {
        self.current_frame.as_ref()
    }

    pub fn aspect_ratio(&self) -> f32 {
        self.current_frame
            .as_ref()
            .and_then(VideoFrame::aspect_ratio)
            .unwrap_or(16.0 / 9.0)
    }

    pub fn take_position_to_persist(&mut self, now: Instant) -> Option<f64> {
        if self.pending_restore_sec.is_some() {
            return None;
        }
        let pos = self.current_time;
        if (pos - self.last_saved_pos).abs() > 0.05 {
            self.last_saved_pos = pos;
            self.last_pos_save = now;
            Some(pos)
        } else {
            None
        }
    }

    pub fn seed_error(&mut self, msg: impl Into<String>) {
        self.backend = None;
        self.current_frame = None;
        self.is_playing = false;
        self.load_error = Some(msg.into());
    }

    pub fn seed_at_end(&mut self) {
        let end_pos = self.duration;
        self.pending_restore_sec = None;
        self.current_time = end_pos;
        self.is_playing = false;
        self.is_at_end = true;
        if let Some(b) = self.backend.as_mut() {
            b.seek(end_pos);
        }
    }

    pub fn pause(&mut self) {
        if let Some(b) = self.backend.as_mut() {
            b.pause();
        }
        self.is_playing = false;
    }

    pub fn toggle_play(&mut self) -> Option<PlaybackEvent> {
        if self.load_error.is_some() {
            return None;
        }
        let was_at_end = self.is_at_end;
        let rate = self.desired_rate;
        let b = self.backend.as_mut()?;
        if b.is_playing() {
            b.pause();
            self.is_playing = false;
            Some(PlaybackEvent::Paused)
        } else if was_at_end || b.is_at_end() {
            b.replay(rate);
            self.is_playing = true;
            self.is_at_end = false;
            self.current_time = 0.0;
            self.pending_restore_sec = None;
            Some(PlaybackEvent::Replayed(rate))
        } else {
            b.play(rate);
            self.is_playing = true;
            self.is_at_end = false;
            Some(PlaybackEvent::Played(rate))
        }
    }

    pub fn shuttle_forward(&mut self) -> Option<PlaybackEvent> {
        if self.load_error.is_some() {
            return None;
        }
        let was_at_end = self.is_at_end;
        let b = self.backend.as_mut()?;
        if was_at_end || b.is_at_end() {
            self.desired_rate = 1.0;
            b.replay(1.0);
            self.is_playing = true;
            self.is_at_end = false;
            self.current_time = 0.0;
            self.pending_restore_sec = None;
            return Some(PlaybackEvent::Replayed(1.0));
        }
        let cur = b.active_rate();
        let target = if cur <= 0.05 {
            1.0
        } else {
            FORWARD_SHUTTLE_STEPS
                .iter()
                .copied()
                .find(|&r| r > cur + 0.05)
                .unwrap_or(MAX_RATE)
        };
        self.desired_rate = clamp_rate(target);
        b.shuttle(self.desired_rate);
        self.is_playing = true;
        self.is_at_end = false;
        Some(PlaybackEvent::Played(self.desired_rate))
    }

    pub fn shuttle_reverse(&mut self) -> Option<ShuttleReverseOutcome> {
        if self.load_error.is_some() {
            return None;
        }
        let target = {
            let b = self.backend.as_mut()?;
            let cur = b.active_rate();
            let target = if cur >= -0.05 {
                -1.0
            } else {
                REVERSE_SHUTTLE_STEPS
                    .iter()
                    .copied()
                    .find(|&r| r < cur - 0.05)
                    .unwrap_or(-MAX_RATE)
            };
            if b.shuttle(target) {
                Some(target)
            } else {
                None
            }
        };
        match target {
            Some(r) => {
                self.is_playing = true;
                self.is_at_end = false;
                Some(ShuttleReverseOutcome::Reversing(r))
            }
            None => {
                self.seek_by(REVERSE_FALLBACK_JUMP_SEC, false);
                Some(ShuttleReverseOutcome::FallbackSeek)
            }
        }
    }

    pub fn shuttle_stop(&mut self) -> bool {
        if self.load_error.is_some() {
            return false;
        }
        self.desired_rate = 1.0;
        if let Some(b) = self.backend.as_mut() {
            b.pause();
            b.set_rate(1.0);
        }
        self.is_playing = false;
        true
    }

    pub fn set_speed(&mut self, rate: f32) -> Option<f32> {
        if self.load_error.is_some() {
            return None;
        }
        let clamped = clamp_rate(rate);
        self.desired_rate = clamped;
        if let Some(b) = self.backend.as_mut() {
            b.set_rate(clamped);
            Some(clamped)
        } else {
            None
        }
    }

    pub fn step_speed(&mut self, dir: i32) -> Option<f32> {
        if self.load_error.is_some() {
            return None;
        }
        let b = self.backend.as_mut()?;
        let cur = self.desired_rate;
        let idx = PLAYBACK_SPEEDS
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
            .map(|(i, _)| i)
            .unwrap_or(2);
        let next_idx = if dir > 0 {
            (idx + 1).min(PLAYBACK_SPEEDS.len() - 1)
        } else {
            idx.saturating_sub(1)
        };
        let target = PLAYBACK_SPEEDS[next_idx];
        self.desired_rate = target;
        b.set_rate(target);
        Some(target)
    }

    pub fn step_frame(&mut self, frames: f64) -> bool {
        if self.load_error.is_some() {
            return false;
        }
        self.pause();
        self.seek_by(frames / 30.0, false)
    }

    pub fn seek_to(&mut self, target: f64, keep_playing: bool) -> bool {
        if self.load_error.is_some() {
            return false;
        }
        let clamped = target.clamp(0.0, self.duration.max(0.0));
        self.pending_restore_sec = None;
        self.current_time = clamped;
        if self.duration > 0.1 && clamped >= self.duration - END_EPSILON_SEC {
            self.is_playing = false;
            self.is_at_end = true;
        } else {
            self.is_at_end = false;
        }
        let rate = self.desired_rate;
        if let Some(b) = self.backend.as_mut() {
            if keep_playing {
                b.seek_and_play(clamped, rate);
            } else {
                b.seek(clamped);
            }
        }
        true
    }

    pub fn seek_by(&mut self, delta: f64, keep_playing: bool) -> bool {
        self.seek_to(self.current_time + delta, keep_playing)
    }

    pub fn request_preview(&self, seconds: f64) {
        if let Some(b) = self.backend.as_ref() {
            b.request_preview(seconds);
        }
    }

    pub fn poll_preview_frame(&self, slot: &mut Option<VideoFrame>) -> bool {
        let Some(b) = self.backend.as_ref() else {
            return false;
        };
        let Some(frame) = b.copy_preview_frame() else {
            return false;
        };
        let changed = slot
            .as_ref()
            .map(|prev| !prev.same_surface(&frame))
            .unwrap_or(true);
        if changed {
            *slot = Some(frame);
        }
        changed
    }

    pub fn tick(&mut self, now: Instant) -> TickOutcome {
        let mut out = TickOutcome::default();
        let Some(b) = self.backend.as_mut() else {
            return out;
        };

        let playing = b.is_playing();
        let at_end = !playing && b.is_at_end();
        let d = b.duration();
        if d > 0.1 && (d - self.duration).abs() > 0.05 {
            self.duration = d;
            out.updated_duration = Some(d);
            out.dirty = true;
        }
        if d > 0.1 {
            if let Some(restore) = self.pending_restore_sec.take() {
                let clamped = compute_restore_position(restore, d, true);
                b.seek(clamped);
                self.current_time = clamped;
                self.is_at_end = false;
                self.last_saved_pos = clamped;
                self.last_pos_save = now;
                out.playhead_moved = true;
                out.dirty = true;
            }
        }
        let t = b.current_time();
        if playing != self.is_playing {
            self.is_playing = playing;
            out.dirty = true;
        }
        if at_end != self.is_at_end {
            self.is_at_end = at_end;
            out.dirty = true;
        }
        if self.pending_restore_sec.is_none() && (t - self.current_time).abs() > END_EPSILON_SEC {
            self.current_time = t;
            out.playhead_moved = true;
            out.dirty = true;
        }
        if self.pending_restore_sec.is_none()
            && (self.current_time - self.last_saved_pos).abs() > 0.2
            && now.duration_since(self.last_pos_save) >= Duration::from_secs(1)
        {
            self.last_saved_pos = self.current_time;
            self.last_pos_save = now;
            out.position_to_save = Some(self.current_time);
        }

        if let Some(frame) = b.copy_current_frame() {
            let changed = self
                .current_frame
                .as_ref()
                .map(|prev| !prev.same_surface(&frame))
                .unwrap_or(true);
            if changed {
                self.current_frame = Some(frame);
                self.load_error = None;
                out.dirty = true;
            }
        } else if self.current_frame.is_none()
            && self.load_error.is_none()
            && now.duration_since(self.opened_at) >= FRAME_LOAD_TIMEOUT
        {
            self.load_error = Some(
                "Timed out waiting for the first video frame. Try reloading or choosing another file."
                    .to_string(),
            );
            out.dirty = true;
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeMediaBackend {
        duration: f64,
        current_time: f64,
        playing: bool,
        at_end: bool,
        active_rate: f32,
        can_reverse: bool,
        current_frame: Option<VideoFrame>,
        preview_frame: Option<VideoFrame>,
        last_seek_and_play: Option<(f64, f32)>,
        last_seek: Option<f64>,
    }

    impl FakeMediaBackend {
        fn new(duration: f64) -> Self {
            Self {
                duration,
                current_time: 0.0,
                playing: false,
                at_end: false,
                active_rate: 0.0,
                can_reverse: true,
                current_frame: Some(VideoFrame::synthetic(1, 1920.0, 1080.0)),
                preview_frame: None,
                last_seek_and_play: None,
                last_seek: None,
            }
        }
    }

    impl MediaBackend for FakeMediaBackend {
        fn play(&mut self, rate: f32) {
            self.playing = true;
            self.at_end = false;
            self.active_rate = rate;
        }
        fn replay(&mut self, rate: f32) {
            self.current_time = 0.0;
            self.playing = true;
            self.at_end = false;
            self.active_rate = rate;
        }
        fn pause(&mut self) {
            self.playing = false;
            self.active_rate = 0.0;
        }
        fn set_rate(&mut self, rate: f32) {
            if self.playing {
                self.active_rate = rate;
            }
        }
        fn shuttle(&mut self, rate: f32) -> bool {
            if rate < 0.0 && !self.can_reverse {
                return false;
            }
            self.playing = true;
            self.at_end = false;
            self.active_rate = rate;
            true
        }
        fn seek(&mut self, seconds: f64) {
            self.last_seek = Some(seconds);
            self.current_time = seconds;
            self.at_end = self.duration > 0.1 && seconds >= self.duration - END_EPSILON_SEC;
            if self.at_end {
                self.playing = false;
                self.active_rate = 0.0;
            }
        }
        fn seek_and_play(&mut self, seconds: f64, rate: f32) {
            self.last_seek_and_play = Some((seconds, rate));
            self.seek(seconds);
            if !self.at_end {
                self.playing = true;
                self.active_rate = rate;
            }
        }
        fn is_playing(&self) -> bool {
            self.playing
        }
        fn is_at_end(&self) -> bool {
            self.at_end
        }
        fn active_rate(&self) -> f32 {
            self.active_rate
        }
        fn duration(&self) -> f64 {
            self.duration
        }
        fn current_time(&self) -> f64 {
            self.current_time
        }
        fn copy_current_frame(&self) -> Option<VideoFrame> {
            self.current_frame.clone()
        }
        fn request_preview(&self, _seconds: f64) {}
        fn copy_preview_frame(&self) -> Option<VideoFrame> {
            self.preview_frame.clone()
        }
    }

    #[test]
    fn toggle_play_replays_from_end_and_preserves_desired_speed() {
        let now = Instant::now();
        let mut backend = FakeMediaBackend::new(60.0);
        backend.at_end = true;
        backend.current_time = 60.0;
        let mut session = PlaybackSession::new(Some(backend), None, 60.0, 0.0, now);
        assert_eq!(session.set_speed(2.0), Some(2.0));

        assert_eq!(session.toggle_play(), Some(PlaybackEvent::Replayed(2.0)));
        assert!(session.is_playing());
        assert!(!session.is_at_end());
        assert_eq!(session.current_time(), 0.0);

        assert_eq!(session.toggle_play(), Some(PlaybackEvent::Paused));
        assert!(!session.is_playing());

        assert_eq!(session.toggle_play(), Some(PlaybackEvent::Played(2.0)));
        assert!(session.is_playing());
    }

    #[test]
    fn shuttle_forward_reverse_stop_and_fallback_seek() {
        let now = Instant::now();
        let mut backend = FakeMediaBackend::new(120.0);
        backend.current_time = 20.0;
        let mut session = PlaybackSession::new(Some(backend), None, 120.0, 0.0, now);

        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(1.0)));
        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(1.5)));
        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(2.0)));
        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(3.0)));
        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(4.0)));
        assert_eq!(session.shuttle_forward(), Some(PlaybackEvent::Played(4.0)));

        assert_eq!(
            session.shuttle_reverse(),
            Some(ShuttleReverseOutcome::Reversing(-1.0))
        );
        assert_eq!(
            session.shuttle_reverse(),
            Some(ShuttleReverseOutcome::Reversing(-2.0))
        );
        assert_eq!(
            session.shuttle_reverse(),
            Some(ShuttleReverseOutcome::Reversing(-4.0))
        );

        assert!(session.shuttle_stop());
        assert!(!session.is_playing());
        assert_eq!(session.rate(), 1.0);

        // Reverse unsupported -> jumps back 5 seconds
        let mut no_rev = FakeMediaBackend::new(120.0);
        no_rev.can_reverse = false;
        let mut s2 = PlaybackSession::new(Some(no_rev), None, 120.0, 25.0, now);
        assert_eq!(
            s2.shuttle_reverse(),
            Some(ShuttleReverseOutcome::FallbackSeek)
        );
        assert!((s2.current_time() - 20.0).abs() < 1e-6);
    }

    #[test]
    fn speed_stepping_includes_4x_and_clamps_bounds() {
        let now = Instant::now();
        let mut session =
            PlaybackSession::new(Some(FakeMediaBackend::new(30.0)), None, 30.0, 0.0, now);
        assert!(PLAYBACK_SPEEDS.contains(&4.0));
        for expected in [1.25, 1.5, 2.0, 3.0, 4.0, 4.0] {
            assert_eq!(session.step_speed(1), Some(expected));
        }
        assert_eq!(session.set_speed(10.0), Some(4.0));
        assert_eq!(session.set_speed(0.05), Some(0.25));
    }

    #[test]
    fn tick_handles_deferred_restore_throttled_save_frame_diff_and_timeout() {
        let t0 = Instant::now();
        // Saved near end (59.8 of 60.0s) when backend initially reports 0.0 duration
        let mut backend = FakeMediaBackend::new(0.0);
        backend.current_frame = None;
        let mut session = PlaybackSession::new(Some(backend), None, 1.0, 59.8, t0);
        assert!(session.pending_restore_sec.is_some());

        // Backend resolves duration to 60.0s -> pending restore near end clamps to 0.0
        session.backend.as_mut().unwrap().duration = 60.0;
        let out1 = session.tick(t0 + Duration::from_millis(50));
        assert!(out1.dirty);
        assert_eq!(out1.updated_duration, Some(60.0));
        assert_eq!(session.current_time(), 0.0);
        assert!(session.pending_restore_sec.is_none());

        // Waiting 5s with no frame surfaces load error
        let out_timeout = session.tick(t0 + Duration::from_secs(6));
        assert!(out_timeout.dirty);
        assert!(session.load_error().is_some());

        // Arriving frame clears error, and repeating identical frame does not mark dirty
        session.backend.as_mut().unwrap().current_frame =
            Some(VideoFrame::synthetic(42, 1280.0, 720.0));
        let out_frame = session.tick(t0 + Duration::from_secs(6));
        assert!(out_frame.dirty);
        assert!(session.load_error().is_none());
        assert!((session.aspect_ratio() - (16.0 / 9.0)).abs() < 1e-4);

        let out_same = session.tick(t0 + Duration::from_secs(6));
        assert!(!out_same.dirty);

        // Moving playhead > 0.2s after >= 1s triggers throttled position save
        session.backend.as_mut().unwrap().current_time = 12.5;
        let out_save = session.tick(t0 + Duration::from_secs(8));
        assert_eq!(out_save.position_to_save, Some(12.5));
    }

    #[test]
    fn seek_to_clamps_detects_end_and_honors_keep_playing() {
        let now = Instant::now();
        let mut session =
            PlaybackSession::new(Some(FakeMediaBackend::new(10.0)), None, 10.0, 0.0, now);
        session.set_speed(1.5);
        assert!(session.seek_to(4.0, true));
        assert_eq!(
            session.backend.as_ref().unwrap().last_seek_and_play,
            Some((4.0, 1.5))
        );
        assert!(!session.is_at_end());

        assert!(session.seek_to(10.0, true));
        assert!(session.is_at_end());
        assert!(!session.is_playing());
    }
}
