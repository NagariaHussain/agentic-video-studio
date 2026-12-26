mod db;
mod mcp;
mod model;
mod player;
mod text_input;
mod theme;

use std::cell::Cell;
use std::collections::HashSet;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
use core_foundation::base::TCFType;
#[cfg(target_os = "macos")]
use core_video::pixel_buffer::CVPixelBuffer;
use gpui::{
    App, Application, Bounds, ClipboardItem, Context, CursorStyle, Div, Entity, FocusHandle,
    Focusable, Global, KeyBinding, Menu, MenuItem, ModifiersChangedEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PathBuilder, PathPromptOptions,
    Pixels, Point, SharedString, SystemMenuType, TitlebarOptions, Window, WindowBounds,
    WindowControlArea, WindowHandle, WindowOptions, actions, canvas, div, fill, img, point,
    prelude::*, px, rgb, rgba, size, surface,
};

use db::{ReviewDb, VideoRecord};
use model::{
    AnnotationRect, FEEDBACK_TAGS, FeedbackItem, TimelineEntry, TranscriptCue, build_agent_prompt,
    format_mmss, format_timecode, load_timeline_map_for, load_transcript_cues_for,
    resolve_entry_at,
};
use player::{VideoPlayer, save_clipboard_image};
use text_input::{Copy, Cut, Paste, SelectAll, TextInput, TextInputEvent, bind_text_input_keys};
use theme::{ShadcnTheme, ThemeMode};

actions!(
    studio_review,
    [
        TogglePlay,
        SeekBack2,
        SeekForward2,
        SeekBack10,
        SeekForward10,
        StepFrameBack,
        StepFrameForward,
        ShuttleReverse,
        ShuttleStop,
        ShuttleForward,
        SpeedDown,
        SpeedUp,
        MarkIn,
        MarkOut,
        JumpStart,
        StartComment,
        PasteImageAction,
        ToggleAnnotateMode,
        OpenVideoTab,
        CloseActiveTab,
        CopyAgentPrompt,
        ToggleThemeAction,
        ToggleFullScreen,
        ExitFullScreen,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        QuitApp,
    ]
);

const IPC_SOCKET_PATH: &str = "/tmp/studio-review.sock";

struct MainWindowHolder(Option<WindowHandle<ReviewApp>>);
impl Global for MainWindowHolder {}

fn canonical_video_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn try_send_to_existing_instance(video_path: &Path) -> bool {
    let Ok(mut stream) = UnixStream::connect(IPC_SOCKET_PATH) else {
        return false;
    };
    let canon = canonical_video_path(video_path);
    let line = format!("{}\n", canon.to_string_lossy());
    stream.write_all(line.as_bytes()).is_ok()
}

struct SocketCleanup(Option<&'static str>);
impl Drop for SocketCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Feedback,
    Transcript,
    Videos,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HudIcon {
    Play,
    Pause,
    Replay,
}

struct VideoTab {
    video_id: i64,
    video_path: PathBuf,
    player: Option<VideoPlayer>,
    #[cfg(target_os = "macos")]
    current_frame: Option<CVPixelBuffer>,
    current_time: f64,
    duration: f64,
    is_playing: bool,
    is_at_end: bool,
    entries: Vec<TimelineEntry>,
    transcript: Vec<TranscriptCue>,
    feedback: Vec<FeedbackItem>,
    locked_start_sec: Option<f64>,
    locked_end_sec: Option<f64>,
    pending_attachment: Option<PathBuf>,
    pending_rect: Option<AnnotationRect>,
    active_view_rect: Option<(AnnotationRect, String)>,
    last_saved_pos: f64,
    last_pos_save: Instant,
    pending_restore_sec: Option<f64>,
}

impl VideoTab {
    fn open(project_root: &Path, db: &ReviewDb, raw_path: PathBuf) -> Self {
        let canon = canonical_video_path(&raw_path);
        let player = VideoPlayer::open(&canon);
        let timeline = load_timeline_map_for(project_root, &canon);
        let entries = timeline
            .as_ref()
            .map(|t| t.entries.clone())
            .unwrap_or_default();
        let mut duration = player.as_ref().map(|p| p.duration()).unwrap_or(0.0);
        if duration <= 0.1 {
            duration = timeline
                .as_ref()
                .and_then(|t| t.actual_duration.or(t.expected_duration))
                .unwrap_or(1.0);
        }
        let transcript = load_transcript_cues_for(project_root, &canon);
        let video_id = db.upsert_video(&canon, duration).unwrap_or(1);
        let feedback = db.list_feedback(video_id).unwrap_or_default();
        let saved_pos = db.get_video_position(video_id);
        let restore_pos = if saved_pos > 0.1 {
            if duration > 1.5 && saved_pos >= duration - 0.5 {
                0.0
            } else {
                saved_pos
            }
        } else {
            0.0
        };
        if restore_pos > 0.1 {
            if let Some(p) = &player {
                p.seek(restore_pos);
            }
        }

        Self {
            video_id,
            video_path: canon,
            player,
            #[cfg(target_os = "macos")]
            current_frame: None,
            current_time: restore_pos,
            duration: duration.max(1.0),
            is_playing: false,
            is_at_end: false,
            entries,
            transcript,
            feedback,
            locked_start_sec: None,
            locked_end_sec: None,
            pending_attachment: None,
            pending_rect: None,
            active_view_rect: None,
            last_saved_pos: restore_pos,
            last_pos_save: Instant::now(),
            pending_restore_sec: if restore_pos > 0.1 {
                Some(restore_pos)
            } else {
                None
            },
        }
    }

    fn pause(&mut self) {
        if let Some(p) = &self.player {
            p.pause();
        }
        self.is_playing = false;
    }

    fn short_filename(&self) -> String {
        self.video_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
            .to_string()
    }

    fn parent_and_filename(&self) -> String {
        let file = self.short_filename();
        if let Some(parent) = self
            .video_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
        {
            format!("{parent}/{file}")
        } else {
            file
        }
    }
}

struct ReviewApp {
    project_root: PathBuf,
    db: ReviewDb,
    tabs: Vec<VideoTab>,
    active_tab_idx: usize,
    videos: Vec<VideoRecord>,

    // Comment composer state
    comment_input: Entity<TextInput>,
    selected_tag_idx: usize,
    copied_until: Option<Instant>,

    // Play/Pause / Shuttle HUD overlay state
    hud_until: Option<Instant>,
    hud_icon: HudIcon,
    hud_label: Option<String>,

    // Timeline scrubbing, Shift+Drag range selection & hover frame preview state
    scrubber_bounds: Rc<Cell<Bounds<Pixels>>>,
    is_scrubbing: bool,
    is_range_selecting: bool,
    range_anchor_sec: Option<f64>,
    hover_time_sec: Option<f64>,
    #[cfg(target_os = "macos")]
    hover_frame: Option<CVPixelBuffer>,

    // Video-stage rectangle annotation state
    stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    annotate_mode: bool,
    is_drawing_rect: bool,
    rect_anchor_norm: Option<(f32, f32)>,

    // UI state
    theme_mode: ThemeMode,
    sidebar_tab: SidebarTab,
    expanded_resolved_ids: HashSet<i64>,
    video_fullscreen: bool,
    entered_os_fullscreen: bool,
    cmd_held: bool,
    dev_mode: bool,
    last_db_version: i64,
    last_db_poll: Instant,
    focus_handle: FocusHandle,
}

impl ReviewApp {
    fn new(
        project_root: PathBuf,
        initial_video: PathBuf,
        dev_mode: bool,
        seed_comment: Option<String>,
        seed_hover_sec: Option<f64>,
        seed_fullscreen: bool,
        seed_rect: Option<AnnotationRect>,
        seed_attach: Option<PathBuf>,
        seed_end: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let db = if dev_mode {
            ReviewDb::open_at(PathBuf::from("/tmp/studio-review-dev.db"))
                .expect("failed to open dev SQLite review database")
        } else {
            ReviewDb::open(&project_root).expect("failed to open SQLite review database")
        };
        let mut first_tab = VideoTab::open(&project_root, &db, initial_video);
        if seed_end {
            let end_pos = first_tab.duration;
            first_tab.pending_restore_sec = None;
            first_tab.current_time = end_pos;
            first_tab.is_playing = false;
            first_tab.is_at_end = true;
            if let Some(p) = &first_tab.player {
                p.seek(end_pos);
            }
        }
        if let Some(r) = seed_rect {
            first_tab.pending_rect = Some(r);
        }
        if let Some(att) = seed_attach {
            first_tab.pending_attachment = Some(att);
        }
        let videos = db.list_videos().unwrap_or_default();

        let comment_input = cx.new(|cx| {
            let mut input = TextInput::new(
                "Add feedback… (Enter save · ⌘V paste screenshot · Box/⌥+Drag on video)",
                cx,
            );
            if let Some(seed) = seed_comment.as_deref() {
                input.set_text(seed.to_string(), cx);
            }
            input
        });

        cx.subscribe_in(
            &comment_input,
            window,
            |this, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Submit => this.save_current_comment(window, cx),
                TextInputEvent::PasteImage => this.paste_clipboard_image(window, cx),
                TextInputEvent::Escape => {
                    this.annotate_mode = false;
                    this.is_drawing_rect = false;
                    this.rect_anchor_norm = None;
                    let tab = this.active_tab_mut();
                    tab.locked_start_sec = None;
                    tab.locked_end_sec = None;
                    tab.pending_attachment = None;
                    tab.pending_rect = None;
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            },
        )
        .detach();

        cx.observe_window_activation(window, |this, window, cx| {
            let active = window.is_window_active();
            if !active {
                this.persist_active_position();
            }
            let held = active && window.modifiers().platform;
            if this.cmd_held != held {
                this.cmd_held = held;
                cx.notify();
            }
        })
        .detach();

        // 60fps playback + frame pump for active tab
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let keep_going = this.update(cx, |app, cx| {
                    app.tick(cx);
                });
                if keep_going.is_err() {
                    break;
                }
            }
        })
        .detach();

        let focus_handle = cx.focus_handle();
        if seed_comment.is_some() {
            let input_focus = comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
        } else {
            window.focus(&focus_handle);
        }
        let title_prefix = if dev_mode {
            "BWH Review [TEST]"
        } else {
            "BWH Review"
        };
        window.set_window_title(&format!("{title_prefix} — {}", first_tab.parent_and_filename()));

        let last_db_version = db.data_version();
        if let Some(hs) = seed_hover_sec {
            if let Some(p) = &first_tab.player {
                p.request_preview(hs);
            }
        }

        Self {
            project_root,
            db,
            tabs: vec![first_tab],
            active_tab_idx: 0,
            videos,
            comment_input,
            selected_tag_idx: 0,
            copied_until: None,
            hud_until: None,
            hud_icon: HudIcon::Pause,
            hud_label: None,
            scrubber_bounds: Rc::new(Cell::new(Bounds::default())),
            is_scrubbing: false,
            is_range_selecting: false,
            range_anchor_sec: None,
            hover_time_sec: seed_hover_sec,
            #[cfg(target_os = "macos")]
            hover_frame: None,
            stage_bounds: Rc::new(Cell::new(Bounds::default())),
            annotate_mode: false,
            is_drawing_rect: false,
            rect_anchor_norm: None,
            theme_mode: ThemeMode::Dark,
            sidebar_tab: SidebarTab::Feedback,
            expanded_resolved_ids: HashSet::new(),
            video_fullscreen: seed_fullscreen,
            entered_os_fullscreen: false,
            cmd_held: false,
            dev_mode,
            last_db_version,
            last_db_poll: Instant::now(),
            focus_handle,
        }
    }

    fn active_tab(&self) -> &VideoTab {
        &self.tabs[self.active_tab_idx]
    }

    fn active_tab_mut(&mut self) -> &mut VideoTab {
        &mut self.tabs[self.active_tab_idx]
    }

    fn tab_label(&self, idx: usize) -> String {
        let name = self.tabs[idx].short_filename();
        let duplicate = self
            .tabs
            .iter()
            .enumerate()
            .any(|(i, t)| i != idx && t.short_filename() == name);
        if duplicate {
            self.tabs[idx].parent_and_filename()
        } else {
            name
        }
    }

    fn persist_tab_position(&mut self, idx: usize) {
        if let Some(tab) = self.tabs.get_mut(idx) {
            if tab.pending_restore_sec.is_some() {
                return;
            }
            let pos = tab.current_time;
            if (pos - tab.last_saved_pos).abs() > 0.05 {
                self.db.update_video_position(tab.video_id, pos);
                tab.last_saved_pos = pos;
                tab.last_pos_save = Instant::now();
            }
        }
    }

    fn persist_active_position(&mut self) {
        let idx = self.active_tab_idx;
        self.persist_tab_position(idx);
    }

    fn persist_all_positions(&mut self) {
        for idx in 0..self.tabs.len() {
            self.persist_tab_position(idx);
        }
    }

    fn open_or_switch_tab(&mut self, raw_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let canon = canonical_video_path(&raw_path);
        if let Some(existing_idx) = self.tabs.iter().position(|t| t.video_path == canon) {
            self.switch_to_tab(existing_idx, window, cx);
            window.activate_window();
            cx.activate(true);
            return;
        }

        // Pause and persist current tab playhead so two audio tracks never collide
        self.active_tab_mut().pause();
        self.persist_active_position();
        let new_tab = VideoTab::open(&self.project_root, &self.db, canon);
        self.tabs.push(new_tab);
        self.active_tab_idx = self.tabs.len() - 1;
        self.hud_until = None;
        self.hover_time_sec = None;
        #[cfg(target_os = "macos")]
        {
            self.hover_frame = None;
        }
        self.videos = self.db.list_videos().unwrap_or_default();
        self.sidebar_tab = SidebarTab::Feedback;
        window.set_window_title(&format!(
            "BWH Review — {}",
            self.active_tab().parent_and_filename()
        ));
        window.activate_window();
        cx.activate(true);
        cx.notify();
    }

    fn switch_to_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if idx >= self.tabs.len() || idx == self.active_tab_idx {
            return;
        }
        self.active_tab_mut().pause();
        self.persist_active_position();
        self.active_tab_idx = idx;
        self.hud_until = None;
        self.is_scrubbing = false;
        self.is_range_selecting = false;
        self.range_anchor_sec = None;
        self.hover_time_sec = None;
        #[cfg(target_os = "macos")]
        {
            self.hover_frame = None;
        }
        window.set_window_title(&format!(
            "BWH Review — {}",
            self.active_tab().parent_and_filename()
        ));
        cx.notify();
    }

    fn close_tab(&mut self, idx: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 || idx >= self.tabs.len() {
            return;
        }
        self.tabs[idx].pause();
        self.persist_tab_position(idx);
        self.tabs.remove(idx);
        if self.active_tab_idx >= self.tabs.len() {
            self.active_tab_idx = self.tabs.len() - 1;
        } else if idx < self.active_tab_idx {
            self.active_tab_idx -= 1;
        }
        self.hud_until = None;
        self.hover_time_sec = None;
        #[cfg(target_os = "macos")]
        {
            self.hover_frame = None;
        }
        window.set_window_title(&format!(
            "BWH Review — {}",
            self.active_tab().parent_and_filename()
        ));
        cx.notify();
    }

    fn theme(&self) -> ShadcnTheme {
        ShadcnTheme::from_mode(self.theme_mode)
    }

    fn toggle_theme(&mut self, cx: &mut Context<Self>) {
        self.theme_mode = match self.theme_mode {
            ThemeMode::Dark => ThemeMode::Light,
            ThemeMode::Light => ThemeMode::Dark,
        };
        let mode = self.theme_mode;
        self.comment_input
            .update(cx, |input, cx| input.set_theme_mode(mode, cx));
        cx.notify();
    }

    fn enter_video_fullscreen(&mut self, window: &mut Window) {
        if self.video_fullscreen {
            return;
        }
        self.video_fullscreen = true;
        if !window.is_fullscreen() {
            self.entered_os_fullscreen = true;
            window.toggle_fullscreen();
        } else {
            self.entered_os_fullscreen = false;
        }
    }

    fn exit_video_fullscreen(&mut self, window: &mut Window) {
        if !self.video_fullscreen {
            return;
        }
        self.video_fullscreen = false;
        if self.entered_os_fullscreen && window.is_fullscreen() {
            window.toggle_fullscreen();
        }
        self.entered_os_fullscreen = false;
    }

    fn toggle_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.video_fullscreen {
            self.exit_video_fullscreen(window);
        } else {
            self.enter_video_fullscreen(window);
        }
        self.flash_hud(
            self.active_tab_hud_icon(),
            if self.video_fullscreen {
                "Full Screen (Esc / F to exit)"
            } else {
                "Exited Full Screen"
            },
        );
        cx.notify();
    }

    fn exit_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.annotate_mode || self.is_drawing_rect {
            self.annotate_mode = false;
            self.is_drawing_rect = false;
            self.rect_anchor_norm = None;
            cx.notify();
            return;
        }
        if self.active_tab().active_view_rect.is_some() {
            self.active_tab_mut().active_view_rect = None;
            cx.notify();
            return;
        }
        if self.video_fullscreen {
            self.exit_video_fullscreen(window);
            cx.notify();
        }
    }

    fn attachments_dir(&self) -> PathBuf {
        let dir = if self.dev_mode {
            PathBuf::from("/tmp/studio-review-dev-attachments")
        } else {
            self.project_root.join("work/review_attachments")
        };
        let _ = fs::create_dir_all(&dir);
        dir
    }

    fn unique_attachment_path(&self, ext: &str) -> PathBuf {
        let ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let clean_ext = ext
            .trim_start_matches('.')
            .to_ascii_lowercase();
        let ext_use = if clean_ext.is_empty() {
            "png".to_string()
        } else {
            clean_ext
        };
        self.attachments_dir().join(format!("att_{ms}.{ext_use}"))
    }

    fn paste_clipboard_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dest = self.unique_attachment_path("png");
        if save_clipboard_image(&dest) {
            self.exit_video_fullscreen(window);
            {
                let tab = self.active_tab_mut();
                tab.pause();
                if tab.locked_start_sec.is_none() {
                    tab.locked_start_sec = Some(tab.current_time);
                }
                tab.pending_attachment = Some(dest);
            }
            self.sidebar_tab = SidebarTab::Feedback;
            self.flash_hud(HudIcon::Pause, "Attached image from clipboard");
            let input_focus = self.comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
            cx.notify();
        } else {
            self.flash_hud(
                self.active_tab_hud_icon(),
                "No image in clipboard (copy a screenshot first)",
            );
            cx.notify();
        }
    }

    fn attach_image_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Attach Image to Comment".into()),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(src) = paths.into_iter().next() {
                    let ext = src
                        .extension()
                        .and_then(|e| e.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    let is_image = matches!(
                        ext.as_str(),
                        "png" | "jpg" | "jpeg" | "webp" | "gif" | "tiff" | "tif" | "heic"
                    );
                    if !is_image {
                        return;
                    }
                    let _ = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            let dest = app.unique_attachment_path(&ext);
                            if fs::copy(&src, &dest).is_ok() {
                                {
                                    let tab = app.active_tab_mut();
                                    tab.pause();
                                    if tab.locked_start_sec.is_none() {
                                        tab.locked_start_sec = Some(tab.current_time);
                                    }
                                    tab.pending_attachment = Some(dest);
                                }
                                app.sidebar_tab = SidebarTab::Feedback;
                                app.flash_hud(HudIcon::Pause, "Attached image");
                                let input_focus = app.comment_input.read(cx).focus_handle(cx);
                                window.focus(&input_focus);
                                cx.notify();
                            }
                        });
                    });
                }
            }
        })
        .detach();
    }

    fn toggle_annotate_mode(&mut self, cx: &mut Context<Self>) {
        self.annotate_mode = !self.annotate_mode;
        self.is_drawing_rect = false;
        self.rect_anchor_norm = None;
        if self.annotate_mode {
            let tab = self.active_tab_mut();
            tab.pause();
            tab.active_view_rect = None;
            if tab.locked_start_sec.is_none() {
                tab.locked_start_sec = Some(tab.current_time);
            }
            self.flash_hud(HudIcon::Pause, "Box mode: drag on video (Esc to cancel)");
        }
        cx.notify();
    }

    fn video_aspect(&self) -> f32 {
        #[cfg(target_os = "macos")]
        {
            if let Some(frame) = &self.active_tab().current_frame {
                let w = frame.get_width() as f32;
                let h = frame.get_height() as f32;
                if w > 1.0 && h > 1.0 {
                    return w / h;
                }
            }
        }
        16.0 / 9.0
    }

    fn stage_content_rect(stage: Bounds<Pixels>, aspect: f32) -> (f32, f32, f32, f32) {
        let sx = f32::from(stage.origin.x);
        let sy = f32::from(stage.origin.y);
        let sw = f32::from(stage.size.width).max(1.0);
        let sh = f32::from(stage.size.height).max(1.0);
        let a = if aspect > 0.1 { aspect } else { 16.0 / 9.0 };
        if sw / sh > a {
            let ch = sh;
            let cw = sh * a;
            (sx + (sw - cw) * 0.5, sy, cw, ch)
        } else {
            let cw = sw;
            let ch = sw / a;
            (sx, sy + (sh - ch) * 0.5, cw, ch)
        }
    }

    fn stage_point_to_norm(&self, pos: Point<Pixels>) -> Option<(f32, f32)> {
        let b = self.stage_bounds.get();
        if f32::from(b.size.width) <= 1.0 || f32::from(b.size.height) <= 1.0 {
            return None;
        }
        let (cx0, cy0, cw, ch) = Self::stage_content_rect(b, self.video_aspect());
        let nx = ((f32::from(pos.x) - cx0) / cw).clamp(0.0, 1.0);
        let ny = ((f32::from(pos.y) - cy0) / ch).clamp(0.0, 1.0);
        Some((nx, ny))
    }

    fn finish_rect_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_drawing_rect {
            return;
        }
        self.is_drawing_rect = false;
        self.rect_anchor_norm = None;
        let meaningful = self
            .active_tab()
            .pending_rect
            .filter(|r| r.is_meaningful());
        if let Some(rect) = meaningful {
            self.annotate_mode = false;
            self.exit_video_fullscreen(window);
            self.sidebar_tab = SidebarTab::Feedback;
            let (px_x, px_y, px_w, px_h) = rect.px_1080p();
            self.flash_hud(HudIcon::Pause, format!("Box {px_x},{px_y} ({px_w}×{px_h})"));
            let input_focus = self.comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
        } else {
            self.active_tab_mut().pending_rect = None;
        }
        cx.notify();
    }

    fn paint_playback_icon(
        icon: HudIcon,
        bounds: Bounds<Pixels>,
        scale: f32,
        color: gpui::Rgba,
        window: &mut Window,
    ) {
        let cx = f32::from(bounds.origin.x) + f32::from(bounds.size.width) * 0.5;
        let cy = f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5;

        match icon {
            HudIcon::Play => {
                let mut builder = PathBuilder::fill();
                builder.move_to(point(px(cx - 8.0 * scale), px(cy - 13.0 * scale)));
                builder.line_to(point(px(cx + 14.0 * scale), px(cy)));
                builder.line_to(point(px(cx - 8.0 * scale), px(cy + 13.0 * scale)));
                builder.close();
                if let Ok(path) = builder.build() {
                    window.paint_path(path, color);
                }
            }
            HudIcon::Pause => {
                let bar_w = (6.5 * scale).max(2.0);
                let bar_h = 24.0 * scale;
                let half_h = bar_h * 0.5;
                let offset = (10.0 * scale).max(bar_w + 1.0);
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cx - offset), px(cy - half_h)),
                        size(px(bar_w), px(bar_h)),
                    ),
                    color,
                ));
                window.paint_quad(fill(
                    Bounds::new(
                        point(px(cx + offset - bar_w), px(cy - half_h)),
                        size(px(bar_w), px(bar_h)),
                    ),
                    color,
                ));
            }
            HudIcon::Replay => {
                let r = 12.0 * scale;
                let cy_c = cy + 1.5 * scale;
                let stroke_w = (2.8 * scale).max(1.5);
                let segments = 32usize;
                let start_angle = std::f32::consts::PI; // 9 o'clock
                let end_angle = -std::f32::consts::FRAC_PI_2; // 12 o'clock
                let mut arc = PathBuilder::stroke(px(stroke_w));
                for i in 0..=segments {
                    let frac = i as f32 / segments as f32;
                    let a = start_angle + (end_angle - start_angle) * frac;
                    let pt = point(px(cx + r * a.cos()), px(cy_c + r * a.sin()));
                    if i == 0 {
                        arc.move_to(pt);
                    } else {
                        arc.line_to(pt);
                    }
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, color);
                }

                // Counter-clockwise arrowhead at 12 o'clock pointing left
                let tip_y = cy_c - r;
                let head_len = (6.2 * scale).max(2.6);
                let head_back = (1.5 * scale).max(0.7);
                let head_half_h = (5.0 * scale).max(2.2);
                let mut arrow = PathBuilder::fill();
                arrow.move_to(point(px(cx - head_len), px(tip_y)));
                arrow.line_to(point(px(cx + head_back), px(tip_y - head_half_h)));
                arrow.line_to(point(px(cx + head_back), px(tip_y + head_half_h)));
                arrow.close();
                if let Ok(path) = arrow.build() {
                    window.paint_path(path, color);
                }
            }
        }
    }

    fn render_playback_icon(
        icon: HudIcon,
        px_size: f32,
        scale: f32,
        color: gpui::Rgba,
    ) -> impl IntoElement {
        div().size(px(px_size)).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    Self::paint_playback_icon(icon, bounds, scale, color, window);
                },
            )
            .size_full(),
        )
    }

    fn render_fullscreen_icon(is_fs: bool, color: gpui::Rgba) -> impl IntoElement {
        div().size(px(14.0)).child(
            canvas(
                |_, _, _| {},
                move |bounds, _, window, _| {
                    let x0 = f32::from(bounds.origin.x) + 1.5;
                    let y0 = f32::from(bounds.origin.y) + 1.5;
                    let w = (f32::from(bounds.size.width) - 3.0).max(6.0);
                    let h = (f32::from(bounds.size.height) - 3.0).max(6.0);
                    let x1 = x0 + w;
                    let y1 = y0 + h;
                    let arm = 4.0f32;
                    let t = 1.5f32;
                    if !is_fs {
                        // Four outward corner brackets (Enter Full Screen)
                        // Top-left
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(arm), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(y0)), size(px(t), px(arm))), color));
                        // Top-right
                        window.paint_quad(fill(Bounds::new(point(px(x1 - arm), px(y0)), size(px(arm), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(x1 - t), px(y0)), size(px(t), px(arm))), color));
                        // Bottom-left
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(y1 - t)), size(px(arm), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(y1 - arm)), size(px(t), px(arm))), color));
                        // Bottom-right
                        window.paint_quad(fill(Bounds::new(point(px(x1 - arm), px(y1 - t)), size(px(arm), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(x1 - t), px(y1 - arm)), size(px(t), px(arm))), color));
                    } else {
                        // Four inward corner brackets (Exit Full Screen)
                        let ix0 = x0 + 3.0;
                        let iy0 = y0 + 3.0;
                        let ix1 = x1 - 3.0;
                        let iy1 = y1 - 3.0;
                        // Top-left inward
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(iy0)), size(px(3.0 + t), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(ix0), px(y0)), size(px(t), px(3.0 + t))), color));
                        // Top-right inward
                        window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy0)), size(px(3.0 + t), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(y0)), size(px(t), px(3.0 + t))), color));
                        // Bottom-left inward
                        window.paint_quad(fill(Bounds::new(point(px(x0), px(iy1 - t)), size(px(3.0 + t), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(ix0), px(iy1 - t)), size(px(t), px(3.0 + t))), color));
                        // Bottom-right inward
                        window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy1 - t)), size(px(3.0 + t), px(t))), color));
                        window.paint_quad(fill(Bounds::new(point(px(ix1 - t), px(iy1 - t)), size(px(t), px(3.0 + t))), color));
                    }
                },
            )
            .size_full(),
        )
    }

    fn tick(&mut self, cx: &mut Context<Self>) {
        let mut dirty = false;
        let now = Instant::now();

        if let Some(until) = self.copied_until {
            if now >= until {
                self.copied_until = None;
                dirty = true;
            }
        }
        if let Some(until) = self.hud_until {
            if now >= until {
                self.hud_until = None;
                self.hud_label = None;
                dirty = true;
            }
        }

        let mut updated_dur: Option<(i64, f64)> = None;
        let mut pos_to_save: Option<(i64, f64)> = None;
        {
            let tab = &mut self.tabs[self.active_tab_idx];
            if let Some(player) = &tab.player {
                let playing = player.is_playing();
                let at_end = !playing && player.is_at_end();
                let d = player.duration();
                if d > 0.1 && (d - tab.duration).abs() > 0.05 {
                    tab.duration = d;
                    updated_dur = Some((tab.video_id, d));
                    dirty = true;
                }
                // Once AVPlayerItem reports valid duration, accurately restore saved playhead
                if d > 0.1 {
                    if let Some(restore) = tab.pending_restore_sec.take() {
                        let clamped = if restore >= d - 0.5 {
                            0.0
                        } else {
                            restore.clamp(0.0, d)
                        };
                        player.seek(clamped);
                        tab.current_time = clamped;
                        tab.is_at_end = false;
                        tab.last_saved_pos = clamped;
                        tab.last_pos_save = now;
                        dirty = true;
                    }
                }
                let t = player.current_time();
                if playing != tab.is_playing {
                    tab.is_playing = playing;
                    dirty = true;
                }
                if at_end != tab.is_at_end {
                    tab.is_at_end = at_end;
                    dirty = true;
                }
                if tab.pending_restore_sec.is_none() && (t - tab.current_time).abs() > 0.015 {
                    tab.current_time = t;
                    dirty = true;
                }
                if tab.pending_restore_sec.is_none()
                    && (tab.current_time - tab.last_saved_pos).abs() > 0.2
                    && now.duration_since(tab.last_pos_save) >= Duration::from_secs(1)
                {
                    tab.last_saved_pos = tab.current_time;
                    tab.last_pos_save = now;
                    pos_to_save = Some((tab.video_id, tab.current_time));
                }

                #[cfg(target_os = "macos")]
                if let Some(frame) = player.copy_current_frame() {
                    let changed = tab
                        .current_frame
                        .as_ref()
                        .map(|prev| prev.as_concrete_TypeRef() != frame.as_concrete_TypeRef())
                        .unwrap_or(true);
                    if changed {
                        tab.current_frame = Some(frame);
                        dirty = true;
                    }
                }
            }
        }
        #[cfg(target_os = "macos")]
        if self.hover_time_sec.is_some() {
            if let Some(player) = &self.tabs[self.active_tab_idx].player {
                if let Some(pframe) = player.copy_preview_frame() {
                    let changed = self
                        .hover_frame
                        .as_ref()
                        .map(|prev| prev.as_concrete_TypeRef() != pframe.as_concrete_TypeRef())
                        .unwrap_or(true);
                    if changed {
                        self.hover_frame = Some(pframe);
                        dirty = true;
                    }
                }
            }
        }
        if let Some((vid, d)) = updated_dur {
            self.db.update_video_duration(vid, d);
        }
        if let Some((vid, p)) = pos_to_save {
            self.db.update_video_position(vid, p);
        }

        // Auto-refresh comments if an external MCP client modified SQLite
        if now.duration_since(self.last_db_poll) >= Duration::from_millis(500) {
            self.last_db_poll = now;
            let ver = self.db.data_version();
            if ver != self.last_db_version {
                self.last_db_version = ver;
                for tab in &mut self.tabs {
                    tab.feedback = self.db.list_feedback(tab.video_id).unwrap_or_default();
                }
                self.videos = self.db.list_videos().unwrap_or_default();
                dirty = true;
            }
        }

        if dirty {
            cx.notify();
        }
    }

    fn active_tab_hud_icon(&self) -> HudIcon {
        let tab = self.active_tab();
        if tab.is_playing {
            HudIcon::Play
        } else if tab.is_at_end {
            HudIcon::Replay
        } else {
            HudIcon::Pause
        }
    }

    fn flash_hud(&mut self, icon: HudIcon, label: impl Into<String>) {
        self.hud_icon = icon;
        self.hud_label = Some(label.into());
        self.hud_until = Some(Instant::now() + Duration::from_millis(750));
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        enum PlaybackAction {
            Paused,
            Played,
            Replayed,
        }

        let mut action = None;
        let mut active_speed = 1.0f32;
        {
            let tab = self.active_tab_mut();
            let was_at_end = tab.is_at_end;
            if let Some(player) = &mut tab.player {
                if player.is_playing() {
                    player.pause();
                    action = Some(PlaybackAction::Paused);
                } else if was_at_end || player.is_at_end() {
                    active_speed = player.rate();
                    player.replay();
                    action = Some(PlaybackAction::Replayed);
                } else {
                    active_speed = player.rate();
                    player.play();
                    action = Some(PlaybackAction::Played);
                }
            }
        }
        if let Some(act) = action {
            match act {
                PlaybackAction::Replayed => {
                    {
                        let tab = self.active_tab_mut();
                        tab.is_playing = true;
                        tab.is_at_end = false;
                        tab.current_time = 0.0;
                        tab.pending_restore_sec = None;
                        tab.active_view_rect = None;
                    }
                    self.annotate_mode = false;
                    self.flash_hud(
                        HudIcon::Replay,
                        format!("Replaying {active_speed:.2}x · 00:00.0"),
                    );
                }
                PlaybackAction::Played => {
                    {
                        let tab = self.active_tab_mut();
                        tab.is_playing = true;
                        tab.is_at_end = false;
                        tab.active_view_rect = None;
                    }
                    self.annotate_mode = false;
                    let t = self.active_tab().current_time;
                    self.flash_hud(
                        HudIcon::Play,
                        format!("Playing {active_speed:.2}x · {}", format_timecode(t)),
                    );
                }
                PlaybackAction::Paused => {
                    self.active_tab_mut().is_playing = false;
                    let t = self.active_tab().current_time;
                    self.persist_active_position();
                    self.flash_hud(HudIcon::Pause, format!("Paused · {}", format_timecode(t)));
                }
            }
            cx.notify();
        }
    }

    /// NLE L key: start forward playback at 1.0x, or step up 1.0x -> 1.5x -> 2.0x -> 3.0x -> 4.0x
    fn shuttle_forward(&mut self, cx: &mut Context<Self>) {
        let steps: &[f32] = &[1.0, 1.5, 2.0, 3.0, 4.0];
        let mut replayed = false;
        let next_rate = {
            let tab = self.active_tab_mut();
            let was_at_end = tab.is_at_end;
            if let Some(player) = &mut tab.player {
                if was_at_end || player.is_at_end() {
                    replayed = true;
                    player.replay_with_rate(1.0);
                    Some(1.0)
                } else {
                    let cur = player.active_rate();
                    let target = if cur <= 0.05 {
                        1.0
                    } else {
                        steps
                            .iter()
                            .copied()
                            .find(|&r| r > cur + 0.05)
                            .unwrap_or(4.0)
                    };
                    player.shuttle(target);
                    Some(target)
                }
            } else {
                None
            }
        };
        if let Some(r) = next_rate {
            let tab = self.active_tab_mut();
            tab.is_playing = true;
            tab.is_at_end = false;
            if replayed {
                tab.current_time = 0.0;
                tab.pending_restore_sec = None;
            }
            tab.active_view_rect = None;
            self.annotate_mode = false;
            if replayed {
                self.flash_hud(HudIcon::Replay, format!("Replaying {r:.1}x"));
            } else {
                self.flash_hud(HudIcon::Play, format!("Forward {r:.1}x"));
            }
            cx.notify();
        }
    }

    /// NLE J key: reverse shuttle -1.0x -> -2.0x -> -4.0x (falls back to -5s jump if codec rejects reverse)
    fn shuttle_reverse(&mut self, cx: &mut Context<Self>) {
        let steps: &[f32] = &[-1.0, -2.0, -4.0];
        let result = if let Some(player) = &mut self.active_tab_mut().player {
            let cur = player.active_rate();
            let target = if cur >= -0.05 {
                -1.0
            } else {
                steps
                    .iter()
                    .copied()
                    .find(|&r| r < cur - 0.05)
                    .unwrap_or(-4.0)
            };
            if player.shuttle(target) {
                Some(Ok(target))
            } else {
                Some(Err(()))
            }
        } else {
            None
        };
        match result {
            Some(Ok(r)) => {
                let tab = self.active_tab_mut();
                tab.is_playing = true;
                tab.is_at_end = false;
                tab.active_view_rect = None;
                self.annotate_mode = false;
                self.flash_hud(HudIcon::Play, format!("Reverse {:.1}x", r.abs()));
                cx.notify();
            }
            Some(Err(())) => {
                self.seek_by(-5.0, cx);
                self.flash_hud(HudIcon::Pause, "Jump -5s");
                cx.notify();
            }
            None => {}
        }
    }

    /// NLE K key: pause and reset speed back to 1.0x
    fn shuttle_stop(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = &mut self.active_tab_mut().player {
            player.pause();
            player.set_rate(1.0);
        }
        self.active_tab_mut().is_playing = false;
        self.persist_active_position();
        let t = self.active_tab().current_time;
        self.flash_hud(HudIcon::Pause, format!("Paused · {}", format_timecode(t)));
        cx.notify();
    }

    fn step_speed(&mut self, dir: i32, cx: &mut Context<Self>) {
        let speeds: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0];
        let new_rate = if let Some(player) = &mut self.active_tab_mut().player {
            let cur = player.rate();
            let idx = speeds
                .iter()
                .enumerate()
                .min_by(|(_, a), (_, b)| (*a - cur).abs().total_cmp(&(*b - cur).abs()))
                .map(|(i, _)| i)
                .unwrap_or(2);
            let next_idx = if dir > 0 {
                (idx + 1).min(speeds.len() - 1)
            } else {
                idx.saturating_sub(1)
            };
            let target = speeds[next_idx];
            player.set_rate(target);
            Some(target)
        } else {
            None
        };
        if let Some(r) = new_rate {
            self.flash_hud(self.active_tab_hud_icon(), format!("Speed {r}x"));
            cx.notify();
        }
    }

    fn step_frame(&mut self, frames: f64, cx: &mut Context<Self>) {
        self.active_tab_mut().pause();
        self.seek_by(frames / 30.0, cx);
    }

    fn mark_in(&mut self, cx: &mut Context<Self>) {
        let t = self.active_tab().current_time;
        {
            let tab = self.active_tab_mut();
            tab.locked_start_sec = Some(t);
            if let Some(end) = tab.locked_end_sec {
                if end < t {
                    tab.locked_end_sec = None;
                }
            }
        }
        self.flash_hud(self.active_tab_hud_icon(), format!("In @ {}", format_timecode(t)));
        cx.notify();
    }

    fn mark_out(&mut self, cx: &mut Context<Self>) {
        let t = self.active_tab().current_time;
        {
            let tab = self.active_tab_mut();
            match tab.locked_start_sec {
                None => {
                    tab.locked_start_sec = Some((t - 2.0).max(0.0));
                    tab.locked_end_sec = Some(t);
                }
                Some(start) if t < start => {
                    tab.locked_start_sec = Some(t);
                    tab.locked_end_sec = Some(start);
                }
                Some(_) => {
                    tab.locked_end_sec = Some(t);
                }
            }
        }
        self.flash_hud(self.active_tab_hud_icon(), format!("Out @ {}", format_timecode(t)));
        cx.notify();
    }

    fn seek_to(&mut self, target: f64, cx: &mut Context<Self>) {
        let tab = self.active_tab_mut();
        let clamped = target.clamp(0.0, tab.duration.max(0.0));
        tab.pending_restore_sec = None;
        tab.current_time = clamped;
        if tab.duration > 0.1 && clamped >= tab.duration - 0.015 {
            tab.is_playing = false;
            tab.is_at_end = true;
        } else {
            tab.is_at_end = false;
        }
        if let Some(player) = &tab.player {
            player.seek(clamped);
        }
        if !self.is_scrubbing {
            self.persist_active_position();
        }
        cx.notify();
    }

    fn seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        let cur = self.active_tab().current_time;
        self.seek_to(cur + delta, cx);
    }

    fn toggle_play_action(&mut self, _: &TogglePlay, _w: &mut Window, cx: &mut Context<Self>) {
        self.toggle_playback(cx);
    }

    fn start_comment_action(
        &mut self,
        _: &StartComment,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.begin_comment(window, cx);
    }

    fn begin_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.exit_video_fullscreen(window);
        {
            let tab = self.active_tab_mut();
            tab.pause();
            let has_range = match (tab.locked_start_sec, tab.locked_end_sec) {
                (Some(s), Some(e)) => e > s + 0.05,
                _ => false,
            };
            if !has_range {
                tab.locked_start_sec = Some(tab.current_time);
                tab.locked_end_sec = None;
            }
        }
        self.sidebar_tab = SidebarTab::Feedback;
        let input_focus = self.comment_input.read(cx).focus_handle(cx);
        window.focus(&input_focus);
        cx.notify();
    }

    fn kbd_badge(text: impl Into<SharedString>, active: bool, t: &ShadcnTheme) -> Div {
        div()
            .px_1()
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(if active { rgba(0x5b9dff26) } else { t.secondary })
            .border_1()
            .border_color(if active { rgb(0x5b9dff) } else { t.border })
            .text_size(px(10.0))
            .line_height(px(12.0))
            .text_color(if active { rgb(0x5b9dff) } else { t.foreground })
            .child(text.into())
    }

    fn refresh_db_lists(&mut self) {
        let vid = self.active_tab().video_id;
        let items = self.db.list_feedback(vid).unwrap_or_default();
        self.active_tab_mut().feedback = items;
        self.videos = self.db.list_videos().unwrap_or_default();
    }

    fn save_current_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let raw_text = self.comment_input.read(cx).text().trim().to_string();
        let pending_att = self.active_tab().pending_attachment.clone();
        let pending_rect = self.active_tab().pending_rect.filter(|r| r.is_meaningful());
        if raw_text.is_empty() && pending_att.is_none() && pending_rect.is_none() {
            return;
        }
        let text = if !raw_text.is_empty() {
            raw_text
        } else if pending_att.is_some() && pending_rect.is_some() {
            "Annotated region + attached image".to_string()
        } else if pending_att.is_some() {
            "Attached image".to_string()
        } else {
            "Annotated region".to_string()
        };
        let (vid, ts, end_sec, cut_id, layout, source_sec) = {
            let tab = self.active_tab();
            let ts = tab.locked_start_sec.unwrap_or(tab.current_time);
            let end_sec = tab.locked_end_sec.filter(|&e| e > ts + 0.05);
            let (cut_id, layout, source_sec) =
                if let Some((entry, src)) = resolve_entry_at(&tab.entries, ts) {
                    (
                        Some(entry.id.clone()),
                        if entry.layout.is_empty() {
                            None
                        } else {
                            Some(entry.layout.clone())
                        },
                        Some(src),
                    )
                } else {
                    (None, None, None)
                };
            (tab.video_id, ts, end_sec, cut_id, layout, source_sec)
        };
        let att_str = pending_att
            .as_ref()
            .map(|p| p.to_string_lossy().to_string());
        let tag = FEEDBACK_TAGS[self.selected_tag_idx];

        let _ = self.db.insert_feedback(
            vid,
            ts,
            end_sec,
            tag,
            &text,
            cut_id.as_deref(),
            layout.as_deref(),
            source_sec,
            false,
            att_str.as_deref(),
            pending_rect,
        );
        self.refresh_db_lists();

        self.comment_input
            .update(cx, |input, cx| input.clear(window, cx));
        self.annotate_mode = false;
        self.is_drawing_rect = false;
        self.rect_anchor_norm = None;
        let tab = self.active_tab_mut();
        tab.locked_start_sec = None;
        tab.locked_end_sec = None;
        tab.pending_attachment = None;
        tab.pending_rect = None;
        tab.active_view_rect =
            pending_rect.map(|r| (r, format!("{} · {}", format_timecode(ts), tag)));
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn toggle_resolved(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = self.db.toggle_resolved(id);
        self.expanded_resolved_ids.remove(&id);
        self.refresh_db_lists();
        cx.notify();
    }

    fn toggle_resolved_expanded(&mut self, id: i64, cx: &mut Context<Self>) {
        if !self.expanded_resolved_ids.remove(&id) {
            self.expanded_resolved_ids.insert(id);
        }
        cx.notify();
    }

    fn delete_feedback(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = self.db.delete_feedback(id);
        self.expanded_resolved_ids.remove(&id);
        self.refresh_db_lists();
        cx.notify();
    }

    fn copy_agent_prompt(&mut self, cx: &mut Context<Self>) {
        let tab = self.active_tab();
        let prompt = build_agent_prompt(self.db.path(), &tab.video_path, &tab.feedback);
        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
        cx.notify();
    }

    fn open_video_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Open Video in Tab".into()),
        });
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(path) = paths.into_iter().next() {
                    let _ = win_handle.update(cx, |_, window, cx| {
                        let _ = this.update(cx, |app, cx| {
                            app.open_or_switch_tab(path, window, cx);
                        });
                    });
                }
            }
        })
        .detach();
    }

    fn time_at_mouse_x(&self, x: Pixels) -> Option<f64> {
        let b = self.scrubber_bounds.get();
        let track_x = f32::from(b.origin.x) + 10.0;
        let track_w = f32::from(b.size.width) - 20.0;
        let duration = self.active_tab().duration;
        if track_w <= 1.0 || duration <= 0.0 {
            return None;
        }
        let rel = ((f32::from(x) - track_x) / track_w).clamp(0.0, 1.0) as f64;
        Some(rel * duration)
    }

    fn seek_from_mouse_x(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let Some(t) = self.time_at_mouse_x(x) {
            self.seek_to(t, cx);
        }
    }

    fn finish_range_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_range_selecting {
            return;
        }
        self.is_range_selecting = false;
        self.range_anchor_sec = None;
        let range = (
            self.active_tab().locked_start_sec,
            self.active_tab().locked_end_sec,
        );
        if let (Some(st), Some(en)) = range {
            if en - st >= 0.1 {
                self.seek_to(st, cx);
                self.sidebar_tab = SidebarTab::Feedback;
                let input_focus = self.comment_input.read(cx).focus_handle(cx);
                window.focus(&input_focus);
            } else {
                self.active_tab_mut().locked_end_sec = None;
            }
        }
        cx.notify();
    }

    fn layout_color(layout: &str) -> u32 {
        match layout {
            "talking_head" => 0x3b82f6, // blue-500
            "pip" => 0x8b5cf6,          // violet-500
            "pip_right" => 0xc084fc,    // purple-400
            "screen_only" => 0x10b981,  // emerald-500
            "graphic_card" => 0x6366f1, // indigo-500
            "split" => 0xf59e0b,        // amber-500
            _ => 0x71717a,              // zinc-500
        }
    }

    fn render_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab_count = self.tabs.len();
        let active_tab = self.active_tab();
        let active_entry = resolve_entry_at(&active_tab.entries, active_tab.current_time);
        let open_count = active_tab.feedback.iter().filter(|i| !i.resolved).count();
        let copied = self.copied_until.is_some();

        div()
            .flex()
            .flex_col()
            .bg(t.background)
            .border_b_1()
            .border_color(t.border)
            // Unified transparent macOS titlebar + Snatch-style flush top tabs
            .child(
                div()
                    .flex()
                    .items_center()
                    .h(px(38.0))
                    .w_full()
                    .bg(t.muted)
                    .border_b_1()
                    .border_color(t.border)
                    // Traffic-light pocket + crisp BWH brand badge
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .pl(px(76.0))
                            .pr_2p5()
                            .border_r_1()
                            .border_color(t.border)
                            .window_control_area(WindowControlArea::Drag)
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(t.primary)
                                    .text_color(t.primary_foreground)
                                    .text_size(px(10.0))
                                    .child("BWH"),
                            ),
                    )
                    // Flush Snatch-style full-height tabs with 2px top blue accent line on active tab
                    .children((0..tab_count).map(|idx| {
                        let is_active = idx == self.active_tab_idx;
                        let label = self.tab_label(idx);
                        let open_notes = self.tabs[idx]
                            .feedback
                            .iter()
                            .filter(|f| !f.resolved)
                            .count();
                        let can_close = tab_count > 1;
                        div()
                            .id(("video-tab", idx))
                            .relative()
                            .flex()
                            .items_center()
                            .gap_2()
                            .h_full()
                            .px_3p5()
                            .cursor(CursorStyle::PointingHand)
                            .bg(if is_active { t.background } else { t.muted })
                            .hover(|s| {
                                s.bg(if is_active {
                                    t.background
                                } else {
                                    t.card_hover
                                })
                            })
                            .border_r_1()
                            .border_color(t.border)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.switch_to_tab(idx, window, cx);
                            }))
                            // 2px bright blue top accent line on active tab (Snatch Cam style)
                            .when(is_active, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .left_0()
                                        .right_0()
                                        .h(px(2.0))
                                        .bg(rgb(0x5b9dff)),
                                )
                            })
                            .when(self.cmd_held && idx < 9, |el| {
                                el.child(Self::kbd_badge(format!("⌘{}", idx + 1), is_active, &t))
                            })
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(if is_active {
                                        t.foreground
                                    } else {
                                        t.muted_foreground
                                    })
                                    .child(label),
                            )
                            .when(open_notes > 0, |el| {
                                el.child(
                                    div()
                                        .px_1p5()
                                        .rounded_full()
                                        .bg(t.secondary)
                                        .text_size(px(10.0))
                                        .text_color(t.foreground)
                                        .child(format!("{open_notes}")),
                                )
                            })
                            .when(can_close, |el| {
                                el.child(
                                    div()
                                        .id(("close-tab", idx))
                                        .px_1()
                                        .rounded_sm()
                                        .text_size(px(12.0))
                                        .text_color(t.muted_foreground)
                                        .hover(|s| s.bg(t.secondary))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.close_tab(idx, window, cx);
                                        }))
                                        .child("×"),
                                )
                            })
                    }))
                    // Flush "+ New Tab" button right next to the tabs
                    .child(
                        div()
                            .id("new-tab-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .px_3()
                            .h_full()
                            .cursor(CursorStyle::PointingHand)
                            .bg(t.muted)
                            .hover(|s| s.bg(t.card_hover))
                            .border_r_1()
                            .border_color(t.border)
                            .text_size(px(12.0))
                            .text_color(t.muted_foreground)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_video_dialog(window, cx);
                            }))
                            .child("+ New Tab")
                            .when(self.cmd_held, |el| {
                                el.child(Self::kbd_badge("⌘T", false, &t))
                            }),
                    )
                    // Draggable empty titlebar spacer
                    .child(
                        div()
                            .flex_1()
                            .h_full()
                            .window_control_area(WindowControlArea::Drag),
                    )
                    // Right-aligned compact status + Theme + Copy Prompt inside the unified top bar
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .pr_3()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(t.secondary)
                                    .text_color(t.secondary_foreground)
                                    .text_size(px(11.0))
                                    .child(format!(
                                        "{} / {}",
                                        format_timecode(active_tab.current_time),
                                        format_mmss(active_tab.duration)
                                    )),
                            )
                            .when_some(active_entry, |el, (entry, src_t)| {
                                let dot = Self::layout_color(&entry.layout);
                                el.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(t.background)
                                        .border_1()
                                        .border_color(t.border)
                                        .text_size(px(11.0))
                                        .text_color(t.muted_foreground)
                                        .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
                                        .child(format!(
                                            "{} · {} · src {}",
                                            entry.id,
                                            if entry.layout.is_empty() {
                                                &entry.kind
                                            } else {
                                                &entry.layout
                                            },
                                            format_mmss(src_t)
                                        )),
                                )
                            })
                            .child(
                                div()
                                    .id("theme-toggle-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .cursor(CursorStyle::PointingHand)
                                    .bg(t.background)
                                    .hover(|s| s.bg(t.accent))
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(11.0))
                                    .text_color(t.muted_foreground)
                                    .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                                    .child(match self.theme_mode {
                                        ThemeMode::Dark => "Light",
                                        ThemeMode::Light => "Dark",
                                    })
                                    .when(self.cmd_held, |el| {
                                        el.child(Self::kbd_badge("⌘⇧D", false, &t))
                                    }),
                            )
                            .child(
                                div()
                                    .id("copy-prompt-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2p5()
                                    .py_0p5()
                                    .rounded_md()
                                    .cursor(CursorStyle::PointingHand)
                                    .bg(if copied { t.success } else { t.primary })
                                    .hover(|s| {
                                        s.bg(if copied { t.success } else { t.primary_hover })
                                    })
                                    .text_size(px(11.0))
                                    .text_color(if copied {
                                        rgb(0xffffff)
                                    } else {
                                        t.primary_foreground
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.copy_agent_prompt(cx)
                                    }))
                                    .child(if copied {
                                        SharedString::from("Copied")
                                    } else {
                                        SharedString::from(format!("Copy Prompt ({open_count})"))
                                    })
                                    .when(self.cmd_held && !copied, |el| {
                                        el.child(
                                            div()
                                                .px_1()
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(rgba(0x00000028))
                                                .text_size(px(10.0))
                                                .line_height(px(12.0))
                                                .child("⌘⇧C"),
                                        )
                                    }),
                            ),
                    ),
            )
    }

    fn render_play_pause_overlay(&self) -> impl IntoElement {
        let tab = self.active_tab();
        let suppressing_paused = self.annotate_mode
            || self.is_drawing_rect
            || tab.pending_rect.is_some()
            || tab.active_view_rect.is_some();
        let show_paused = !tab.is_playing && !suppressing_paused;
        let show_transient = self.hud_until.is_some();
        let visible = show_paused || show_transient;
        let overlay_icon = if show_transient {
            self.hud_icon
        } else if tab.is_at_end {
            HudIcon::Replay
        } else {
            HudIcon::Play
        };
        let status_text = if let Some(lbl) = &self.hud_label {
            lbl.clone()
        } else if tab.is_playing {
            format!("Playing · {}", format_timecode(tab.current_time))
        } else if tab.is_at_end {
            "Replay".to_string()
        } else {
            format!("Paused · {}", format_timecode(tab.current_time))
        };

        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_2p5()
            .when(visible, |el| {
                el.bg(if show_paused {
                    rgba(0x09090b44)
                } else {
                    rgba(0x00000000)
                })
                .child(
                    div()
                        .size(px(68.0))
                        .rounded_full()
                        .bg(rgba(0x09090bd9))
                        .border_1()
                        .border_color(rgba(0xfafafa2e))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    Self::paint_playback_icon(
                                        overlay_icon,
                                        bounds,
                                        1.0,
                                        rgb(0xfafafa),
                                        window,
                                    );
                                },
                            )
                            .size_full(),
                        ),
                )
                .child(
                    div()
                        .px_2p5()
                        .py_1()
                        .rounded_full()
                        .bg(rgba(0x09090bd9))
                        .border_1()
                        .border_color(rgba(0xfafafa24))
                        .text_size(px(11.0))
                        .text_color(rgb(0xe4e4e7))
                        .child(status_text),
                )
            })
    }

    fn render_annotation_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let tab = self.active_tab();
        let pending_rect = tab.pending_rect;
        let active_view = tab.active_view_rect.clone();
        let stage_bounds_cell = self.stage_bounds.clone();
        let aspect = self.video_aspect();
        let annotate_mode = self.annotate_mode;

        let active_label = active_view.as_ref().map(|(_, lbl)| lbl.clone());
        let active_rect = active_view.as_ref().map(|(r, _)| *r);

        div()
            .absolute()
            .inset_0()
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        stage_bounds_cell.set(bounds);
                    },
                    move |bounds, _, window, _cx| {
                        let (cx0, cy0, cw, ch) = Self::stage_content_rect(bounds, aspect);
                        let paint_box =
                            |rect: AnnotationRect,
                             fill_rgba: u32,
                             stroke_rgb: u32,
                             show_handles: bool,
                             window: &mut Window| {
                                let rx = cx0 + rect.x * cw;
                                let ry = cy0 + rect.y * ch;
                                let rw = (rect.w * cw).max(2.0);
                                let rh = (rect.h * ch).max(2.0);
                                let border = 2.5f32;
                                // Translucent tint inside box
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(rw), px(rh))),
                                    rgba(fill_rgba),
                                ));
                                // Crisp 4-edge frame
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(rw), px(border))),
                                    rgb(stroke_rgb),
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(rx), px(ry + rh - border)),
                                        size(px(rw), px(border)),
                                    ),
                                    rgb(stroke_rgb),
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(border), px(rh))),
                                    rgb(stroke_rgb),
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(rx + rw - border), px(ry)),
                                        size(px(border), px(rh)),
                                    ),
                                    rgb(stroke_rgb),
                                ));
                                if show_handles {
                                    let hs = 7.0f32;
                                    let half = hs * 0.5;
                                    for (hx, hy) in [
                                        (rx, ry),
                                        (rx + rw, ry),
                                        (rx, ry + rh),
                                        (rx + rw, ry + rh),
                                    ] {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(hx - half), px(hy - half)),
                                                size(px(hs), px(hs)),
                                            ),
                                            rgb(0xfef3c7),
                                        ));
                                    }
                                }
                            };

                        if let Some(r) = active_rect {
                            paint_box(r, 0xf59e0b1f, 0xf59e0b, false, window);
                        }
                        if let Some(r) = pending_rect {
                            paint_box(r, 0xf59e0b2e, 0xfbbf24, true, window);
                        }
                    },
                )
                .size_full(),
            )
            .when(annotate_mode, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_3()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(rgba(0x09090be0))
                                .border_1()
                                .border_color(rgb(0xf59e0b))
                                .text_size(px(11.0))
                                .text_color(rgb(0xfef3c7))
                                .child("Drag on video to draw a callout box · Esc to cancel"),
                        ),
                )
            })
            .when_some(active_label, |el, lbl| {
                el.child(
                    div()
                        .id("active-rect-badge")
                        .absolute()
                        .top_3()
                        .left_3()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .px_2p5()
                        .py_1()
                        .rounded_md()
                        .bg(rgba(0x09090bd9))
                        .border_1()
                        .border_color(rgb(0xf59e0b))
                        .text_size(px(11.0))
                        .text_color(rgb(0xfef3c7))
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.active_tab_mut().active_view_rect = None;
                            cx.notify();
                        }))
                        .child(div().size(px(7.0)).rounded_full().bg(rgb(0xf59e0b)))
                        .child(format!("Box · {lbl}"))
                        .child(div().text_color(rgb(0xa1a1aa)).child("×")),
                )
            })
    }

    fn render_timeline_scrubber(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let entries = tab.entries.clone();
        let feedback = tab.feedback.clone();
        let duration = tab.duration.max(0.001);
        let current_time = tab.current_time;
        let selected_range = match (tab.locked_start_sec, tab.locked_end_sec) {
            (Some(st), Some(en)) if en > st + 0.02 => Some((st, en)),
            _ => None,
        };
        let bounds_cell = self.scrubber_bounds.clone();
        let rail_color = t.secondary;
        let playhead_color = t.foreground;
        let pin_open = t.warning;
        let pin_done = t.muted_foreground;
        let hover_time = self.hover_time_sec;
        let hover_entry = hover_time.and_then(|ht| resolve_entry_at(&tab.entries, ht));
        let bar_w = f32::from(self.scrubber_bounds.get().size.width).max(320.0);
        let card_w = 240.0f32;
        let hover_card_left = hover_time.map(|ht| {
            let frac = (ht / duration).clamp(0.0, 1.0) as f32;
            let anchor_x = 10.0 + frac * (bar_w - 20.0).max(1.0);
            (anchor_x - card_w * 0.5).clamp(0.0, (bar_w - card_w).max(0.0))
        });

        div()
            .relative()
            .w_full()
            .when_some(hover_time.zip(hover_card_left), |el, (ht, left_px)| {
                el.child(
                    div()
                        .absolute()
                        .bottom(px(44.0))
                        .left(px(left_px))
                        .w(px(card_w))
                        .p_1p5()
                        .rounded_lg()
                        .bg(t.card)
                        .border_1()
                        .border_color(t.border)
                        .shadow_lg()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .w_full()
                                .h(px(126.0))
                                .rounded_md()
                                .overflow_hidden()
                                .bg(rgb(0x000000))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child({
                                    #[cfg(target_os = "macos")]
                                    {
                                        if let Some(frame) = self.hover_frame.clone() {
                                            surface(frame)
                                                .size_full()
                                                .object_fit(ObjectFit::Contain)
                                                .into_any_element()
                                        } else {
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(t.muted_foreground)
                                                .child(format_timecode(ht))
                                                .into_any_element()
                                        }
                                    }
                                    #[cfg(not(target_os = "macos"))]
                                    {
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(t.muted_foreground)
                                            .child(format_timecode(ht))
                                            .into_any_element()
                                    }
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .px_1()
                                .child(
                                    div()
                                        .text_size(px(11.0))
                                        .text_color(t.foreground)
                                        .child(format_timecode(ht)),
                                )
                                .when_some(hover_entry, |row, (entry, _)| {
                                    let dot = Self::layout_color(&entry.layout);
                                    let lay = if entry.layout.is_empty() {
                                        entry.kind.clone()
                                    } else {
                                        entry.layout.clone()
                                    };
                                    row.child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_1()
                                            .text_size(px(10.0))
                                            .text_color(t.muted_foreground)
                                            .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
                                            .child(format!("{} · {}", entry.id, lay)),
                                    )
                                }),
                        ),
                )
            })
            .child(
                div()
                    .id("timeline-scrubber")
                    .w_full()
                    .h(px(36.0))
                    .rounded_md()
                    .bg(t.card)
                    .border_1()
                    .border_color(if self.is_range_selecting || selected_range.is_some() {
                        t.warning
                    } else {
                        t.border
                    })
                    .cursor(CursorStyle::PointingHand)
                    .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                        if !*hovered && !this.is_scrubbing && !this.is_range_selecting {
                            if this.hover_time_sec.is_some() {
                                this.hover_time_sec = None;
                                cx.notify();
                            }
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                            if let Some(ht) = this.time_at_mouse_x(ev.position.x) {
                                this.hover_time_sec = Some(ht);
                                if let Some(p) = &this.active_tab().player {
                                    p.request_preview(ht);
                                }
                            }
                            if ev.modifiers.shift {
                                this.active_tab_mut().pause();
                                if let Some(anchor) = this.time_at_mouse_x(ev.position.x) {
                                    this.is_range_selecting = true;
                                    this.is_scrubbing = false;
                                    this.range_anchor_sec = Some(anchor);
                                    let tab = this.active_tab_mut();
                                    tab.locked_start_sec = Some(anchor);
                                    tab.locked_end_sec = Some(anchor);
                                    this.seek_to(anchor, cx);
                                }
                            } else {
                                this.is_scrubbing = true;
                                this.is_range_selecting = false;
                                this.range_anchor_sec = None;
                                window.focus(&this.focus_handle);
                                this.seek_from_mouse_x(ev.position.x, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                        if let Some(ht) = this.time_at_mouse_x(ev.position.x) {
                            this.hover_time_sec = Some(ht);
                            if let Some(p) = &this.active_tab().player {
                                p.request_preview(ht);
                            }
                        }
                        if this.is_range_selecting {
                            if let (Some(anchor), Some(cur)) =
                                (this.range_anchor_sec, this.time_at_mouse_x(ev.position.x))
                            {
                                let tab = this.active_tab_mut();
                                tab.locked_start_sec = Some(anchor.min(cur));
                                tab.locked_end_sec = Some(anchor.max(cur));
                                this.seek_to(cur, cx);
                            }
                        } else if this.is_scrubbing {
                            this.seek_from_mouse_x(ev.position.x, cx);
                        } else {
                            cx.notify();
                        }
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, window, cx| {
                            let was_scrubbing = this.is_scrubbing;
                            this.is_scrubbing = false;
                            if was_scrubbing {
                                this.persist_active_position();
                            }
                            this.finish_range_selection(window, cx);
                        }),
                    )
                    .on_mouse_up_out(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, window, cx| {
                            let was_scrubbing = this.is_scrubbing;
                            this.is_scrubbing = false;
                            this.hover_time_sec = None;
                            if was_scrubbing {
                                this.persist_active_position();
                            }
                            this.finish_range_selection(window, cx);
                            cx.notify();
                        }),
                    )
                    .child(
                        canvas(
                            move |bounds, _window, _cx| {
                                bounds_cell.set(bounds);
                            },
                            move |bounds, _, window, _cx| {
                                let track_x = f32::from(bounds.origin.x) + 10.0;
                                let track_w = (f32::from(bounds.size.width) - 20.0).max(1.0);
                                let bar_y = f32::from(bounds.origin.y) + 14.0;
                                let bar_h = 10.0;

                                window.paint_quad(fill(
                                    Bounds::new(point(px(track_x), px(bar_y)), size(px(track_w), px(bar_h))),
                                    rail_color,
                                ));

                                for e in &entries {
                                    let x0 = track_x
                                        + ((e.output_start / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let x1 = track_x
                                        + ((e.output_end / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let w = (x1 - x0 - 0.8).max(1.0);
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(x0), px(bar_y)), size(px(w), px(bar_h))),
                                        rgb(Self::layout_color(&e.layout)),
                                    ));
                                }

                                let play_frac = (current_time / duration).clamp(0.0, 1.0) as f32;
                                let play_x = track_x + play_frac * track_w;
                                if entries.is_empty() {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(track_x), px(bar_y)),
                                            size(px((play_x - track_x).max(0.0)), px(bar_h)),
                                        ),
                                        playhead_color,
                                    ));
                                } else {
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(track_x), px(bar_y)),
                                            size(px((play_x - track_x).max(0.0)), px(bar_h)),
                                        ),
                                        rgba(0xffffff30),
                                    ));
                                }

                                if let Some((st, en)) = selected_range {
                                    let rx0 = track_x + ((st / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let rx1 = track_x + ((en / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let rw = (rx1 - rx0).max(2.0);
                                    let full_y = f32::from(bounds.origin.y) + 3.0;
                                    let full_h = f32::from(bounds.size.height) - 6.0;
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(rx0), px(full_y)), size(px(rw), px(full_h))),
                                        rgba(0xf59e0b44),
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(rx0), px(full_y)), size(px(2.0), px(full_h))),
                                        pin_open,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px((rx1 - 2.0).max(rx0)), px(full_y)),
                                            size(px(2.0), px(full_h)),
                                        ),
                                        pin_open,
                                    ));
                                }

                                for fb in &feedback {
                                    let fx = track_x
                                        + ((fb.timestamp_sec / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let pin_color = if fb.resolved { pin_done } else { pin_open };
                                    if let Some(en) = fb.end_sec {
                                        if en > fb.timestamp_sec + 0.05 {
                                            let fx1 = track_x
                                                + ((en / duration) as f32).clamp(0.0, 1.0) * track_w;
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(px(fx), px(f32::from(bounds.origin.y) + 5.0)),
                                                    size(px((fx1 - fx).max(3.0)), px(4.0)),
                                                ),
                                                pin_color,
                                            ));
                                        }
                                    }
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(fx - 3.0), px(f32::from(bounds.origin.y) + 3.0)),
                                            size(px(6.0), px(8.0)),
                                        ),
                                        pin_color,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(fx - 1.0), px(bar_y)),
                                            size(px(2.0), px(bar_h + 6.0)),
                                        ),
                                        pin_color,
                                    ));
                                }

                                if let Some(ht) = hover_time {
                                    let hx = track_x + ((ht / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(hx - 0.75), px(f32::from(bounds.origin.y) + 4.0)),
                                            size(px(1.5), px(f32::from(bounds.size.height) - 8.0)),
                                        ),
                                        rgba(0xffffff88),
                                    ));
                                }

                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(play_x - 1.0), px(f32::from(bounds.origin.y) + 4.0)),
                                        size(px(2.5), px(f32::from(bounds.size.height) - 8.0)),
                                    ),
                                    playhead_color,
                                ));
                            },
                        )
                        .size_full(),
                    ),
            )
    }

    fn render_transport_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let rate = tab.player.as_ref().map(|p| p.rate()).unwrap_or(1.0);
        let speeds: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

        let nav_btn = |id: &'static str, label: &'static str, delta: f64, cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .py_1()
                .rounded_md()
                .bg(t.background)
                .hover(|s| s.bg(t.accent))
                .border_1()
                .border_color(t.border)
                .text_size(px(12.0))
                .text_color(t.foreground)
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(move |this, _, _, cx| this.seek_by(delta, cx)))
                .child(label)
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child({
                        let (btn_icon, btn_label) = if tab.is_playing {
                            (HudIcon::Pause, "Pause")
                        } else if tab.is_at_end {
                            (HudIcon::Replay, "Replay")
                        } else {
                            (HudIcon::Play, "Play")
                        };
                        div()
                            .id("play-pause-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(t.primary)
                            .hover(|s| s.bg(t.primary_hover))
                            .text_size(px(12.0))
                            .text_color(t.primary_foreground)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
                            .child(Self::render_playback_icon(
                                btn_icon,
                                13.0,
                                0.36,
                                t.primary_foreground,
                            ))
                            .child(btn_label)
                    })
                    .child(nav_btn("back-5s", "-5s", -5.0, cx))
                    .child(nav_btn("back-1s", "-1s", -1.0, cx))
                    .child(nav_btn("back-1f", "-1f", -1.0 / 30.0, cx))
                    .child(nav_btn("fwd-1f", "+1f", 1.0 / 30.0, cx))
                    .child(nav_btn("fwd-1s", "+1s", 1.0, cx))
                    .child(nav_btn("fwd-5s", "+5s", 5.0, cx)),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .p_0p5()
                    .rounded_md()
                    .bg(t.muted)
                    .border_1()
                    .border_color(t.border)
                    .children(speeds.iter().enumerate().map(|(idx, &sp)| {
                        let active = (rate - sp).abs() < 0.05;
                        div()
                            .id(("speed-btn", idx))
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(if active { t.background } else { t.muted })
                            .hover(|s| s.bg(if active { t.background } else { t.secondary_hover }))
                            .text_size(px(11.0))
                            .text_color(if active {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(p) = &mut this.active_tab_mut().player {
                                    p.set_rate(sp);
                                    cx.notify();
                                }
                            }))
                            .child(format!("{sp}x"))
                    })),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .when(!tab.entries.is_empty(), |el| {
                        el.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .text_size(px(11.0))
                                .text_color(t.muted_foreground)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div().size(px(7.0)).rounded_full().bg(rgb(0x3b82f6)),
                                        )
                                        .child("Cam"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div().size(px(7.0)).rounded_full().bg(rgb(0x8b5cf6)),
                                        )
                                        .child("PiP"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1()
                                        .child(
                                            div().size(px(7.0)).rounded_full().bg(rgb(0x10b981)),
                                        )
                                        .child("Screen"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("fullscreen-toggle-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .bg(t.secondary)
                            .hover(|s| s.bg(t.secondary_hover))
                            .border_1()
                            .border_color(t.border)
                            .text_size(px(12.0))
                            .text_color(t.secondary_foreground)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_full_screen(window, cx);
                            }))
                            .child(Self::render_fullscreen_icon(
                                self.video_fullscreen,
                                t.secondary_foreground,
                            ))
                            .child(if self.video_fullscreen {
                                "Exit"
                            } else {
                                "Full Screen"
                            })
                            .when(self.cmd_held, |el| {
                                el.child(Self::kbd_badge("F", false, &t))
                            }),
                    ),
            )
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let start_ts = tab.locked_start_sec.unwrap_or(tab.current_time);
        let range_label = match tab.locked_end_sec {
            Some(en) if en > start_ts + 0.05 => {
                format!(
                    "{} → {} ({:.1}s)",
                    format_timecode(start_ts),
                    format_timecode(en),
                    en - start_ts
                )
            }
            _ => format!("@ {}", format_timecode(start_ts)),
        };
        let has_locked = tab.locked_start_sec.is_some() || tab.locked_end_sec.is_some();
        let pending_att = tab.pending_attachment.clone();
        let pending_rect = tab.pending_rect.filter(|r| r.is_meaningful());
        let has_pending_media = pending_att.is_some() || pending_rect.is_some();
        let box_active = self.annotate_mode || pending_rect.is_some();

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(t.card)
            .border_1()
            .border_color(if box_active {
                t.warning
            } else if has_locked {
                t.ring
            } else {
                t.border
            })
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(t.secondary)
                                    .text_size(px(11.0))
                                    .text_color(t.foreground)
                                    .child(range_label),
                            )
                            .child(
                                div()
                                    .id("lock-in-btn")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(t.background)
                                    .hover(|s| s.bg(t.accent))
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(11.0))
                                    .text_color(t.muted_foreground)
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let tab = this.active_tab_mut();
                                        tab.locked_start_sec = Some(tab.current_time);
                                        cx.notify();
                                    }))
                                    .child("Set In"),
                            )
                            .child(
                                div()
                                    .id("lock-out-btn")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(t.background)
                                    .hover(|s| s.bg(t.accent))
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(11.0))
                                    .text_color(t.muted_foreground)
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        let tab = this.active_tab_mut();
                                        if tab.locked_start_sec.is_none() {
                                            tab.locked_start_sec =
                                                Some((tab.current_time - 2.0).max(0.0));
                                        }
                                        tab.locked_end_sec = Some(tab.current_time);
                                        cx.notify();
                                    }))
                                    .child("Set Out"),
                            )
                            .when(has_locked, |el| {
                                el.child(
                                    div()
                                        .id("clear-range-btn")
                                        .px_2()
                                        .py_0p5()
                                        .rounded_md()
                                        .bg(t.background)
                                        .hover(|s| s.bg(t.accent))
                                        .border_1()
                                        .border_color(t.border)
                                        .text_size(px(11.0))
                                        .text_color(t.muted_foreground)
                                        .cursor(CursorStyle::PointingHand)
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            let tab = this.active_tab_mut();
                                            tab.locked_start_sec = None;
                                            tab.locked_end_sec = None;
                                            cx.notify();
                                        }))
                                        .child("Clear"),
                                )
                            })
                            .child(
                                div()
                                    .id("annotate-box-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(if box_active {
                                        rgba(0xf59e0b26)
                                    } else {
                                        t.background
                                    })
                                    .hover(|s| {
                                        s.bg(if box_active {
                                            rgba(0xf59e0b38)
                                        } else {
                                            t.accent
                                        })
                                    })
                                    .border_1()
                                    .border_color(if box_active { t.warning } else { t.border })
                                    .text_size(px(11.0))
                                    .text_color(if box_active {
                                        t.warning
                                    } else {
                                        t.muted_foreground
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_annotate_mode(cx);
                                    }))
                                    .child(if self.annotate_mode {
                                        "Drawing…"
                                    } else {
                                        "Box"
                                    })
                                    .when(self.cmd_held, |el| {
                                        el.child(Self::kbd_badge("A", box_active, &t))
                                    }),
                            )
                            .child(
                                div()
                                    .id("attach-image-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(if pending_att.is_some() {
                                        t.secondary
                                    } else {
                                        t.background
                                    })
                                    .hover(|s| s.bg(t.accent))
                                    .border_1()
                                    .border_color(if pending_att.is_some() {
                                        t.ring
                                    } else {
                                        t.border
                                    })
                                    .text_size(px(11.0))
                                    .text_color(if pending_att.is_some() {
                                        t.foreground
                                    } else {
                                        t.muted_foreground
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.attach_image_dialog(window, cx);
                                    }))
                                    .child("+ Image")
                                    .when(self.cmd_held, |el| {
                                        el.child(Self::kbd_badge("⌘V", pending_att.is_some(), &t))
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .children(FEEDBACK_TAGS.iter().enumerate().map(|(idx, &tag)| {
                                let selected = idx == self.selected_tag_idx;
                                div()
                                    .id(("tag-pill", idx))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_md()
                                    .bg(if selected { t.primary } else { t.background })
                                    .hover(|s| {
                                        s.bg(if selected { t.primary_hover } else { t.accent })
                                    })
                                    .border_1()
                                    .border_color(if selected { t.primary } else { t.border })
                                    .text_size(px(11.0))
                                    .text_color(if selected {
                                        t.primary_foreground
                                    } else {
                                        t.muted_foreground
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.selected_tag_idx = idx;
                                        cx.notify();
                                    }))
                                    .child(tag)
                            })),
                    ),
            )
            .when(has_pending_media, |el| {
                el.child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .when_some(pending_att.clone(), |row, att_path| {
                            let fname = att_path
                                .file_name()
                                .and_then(|n| n.to_str())
                                .unwrap_or("image.png")
                                .to_string();
                            row.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .pl_1()
                                    .pr_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(t.muted)
                                    .border_1()
                                    .border_color(t.border)
                                    .child(
                                        img(att_path)
                                            .w(px(52.0))
                                            .h(px(30.0))
                                            .rounded_sm()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(11.0))
                                            .text_color(t.foreground)
                                            .child(fname),
                                    )
                                    .child(
                                        div()
                                            .id("clear-pending-att")
                                            .px_1()
                                            .rounded_sm()
                                            .text_size(px(11.0))
                                            .text_color(t.muted_foreground)
                                            .hover(|s| s.bg(t.secondary))
                                            .cursor(CursorStyle::PointingHand)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_tab_mut().pending_attachment = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            )
                        })
                        .when_some(pending_rect, |row, rect| {
                            let (px_x, px_y, px_w, px_h) = rect.px_1080p();
                            row.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .px_2()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgba(0xf59e0b1f))
                                    .border_1()
                                    .border_color(t.warning)
                                    .text_size(px(11.0))
                                    .text_color(t.warning)
                                    .child(format!("Box · {px_x},{px_y} ({px_w}×{px_h})"))
                                    .child(
                                        div()
                                            .id("clear-pending-rect")
                                            .px_1()
                                            .rounded_sm()
                                            .text_size(px(11.0))
                                            .text_color(t.warning)
                                            .hover(|s| s.bg(rgba(0xf59e0b33)))
                                            .cursor(CursorStyle::PointingHand)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_tab_mut().pending_rect = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    ),
                            )
                        }),
                )
            })
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .child(div().flex_1().min_w_0().child(self.comment_input.clone()))
                    .child(
                        div()
                            .id("save-comment-btn")
                            .flex_shrink_0()
                            .px_4()
                            .py_2()
                            .rounded_md()
                            .bg(t.primary)
                            .hover(|s| s.bg(t.primary_hover))
                            .text_size(px(12.0))
                            .text_color(t.primary_foreground)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save_current_comment(window, cx);
                            }))
                            .child("Save"),
                    ),
            )
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let fb_total = self.active_tab().feedback.len();
        let fb_open = self
            .active_tab()
            .feedback
            .iter()
            .filter(|f| !f.resolved)
            .count();
        let notes_label = if fb_open < fb_total {
            format!("Notes ({fb_open}/{fb_total})")
        } else {
            format!("Notes ({fb_total})")
        };
        let vid_count = self.videos.len();
        let active_side = self.sidebar_tab;

        let tab_btn = |id: &'static str, label: String, tab: SidebarTab, cx: &mut Context<Self>| {
            let active = active_side == tab;
            div()
                .id(id)
                .flex_1()
                .py_1()
                .rounded_sm()
                .text_center()
                .text_size(px(12.0))
                .cursor(CursorStyle::PointingHand)
                .bg(if active { t.background } else { t.muted })
                .text_color(if active {
                    t.foreground
                } else {
                    t.muted_foreground
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sidebar_tab = tab;
                    cx.notify();
                }))
                .child(label)
        };

        div()
            .flex()
            .flex_col()
            .w(px(380.0))
            .h_full()
            .bg(t.background)
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .p_3()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .p_1()
                            .rounded_md()
                            .bg(t.muted)
                            .child(tab_btn(
                                "tab-feedback",
                                notes_label,
                                SidebarTab::Feedback,
                                cx,
                            ))
                            .child(tab_btn(
                                "tab-transcript",
                                "Transcript".to_string(),
                                SidebarTab::Transcript,
                                cx,
                            ))
                            .child(tab_btn(
                                "tab-videos",
                                format!("Library ({vid_count})"),
                                SidebarTab::Videos,
                                cx,
                            )),
                    ),
            )
            .child(match active_side {
                SidebarTab::Feedback => self.render_feedback_list(cx).into_any_element(),
                SidebarTab::Transcript => self.render_transcript_list(cx).into_any_element(),
                SidebarTab::Videos => self.render_videos_list(cx).into_any_element(),
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(t.border)
                    .text_size(px(11.0))
                    .text_color(t.muted_foreground)
                    .child(if self.dev_mode {
                        "SQLite · /tmp/studio-review-dev.db"
                    } else {
                        "SQLite · work/review.db"
                    })
                    .child("J/K/L Shuttle · I/O · ,/. · C"),
            )
    }

    fn render_feedback_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let feedback = &self.active_tab().feedback;
        div()
            .id("feedback-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .when(feedback.is_empty(), |el| {
                el.child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(t.card)
                        .border_1()
                        .border_color(t.border)
                        .text_size(px(12.0))
                        .text_color(t.muted_foreground)
                        .child("No notes for this video yet. Press C or Shift+Drag on the timeline to leave timestamped feedback."),
                )
            })
            .children(feedback.iter().enumerate().map(|(idx, item)| {
                let ts = item.timestamp_sec;
                let item_id = item.id;
                let resolved = item.resolved;
                let is_expanded = !resolved || self.expanded_resolved_ids.contains(&item_id);
                let time_label = match item.end_sec {
                    Some(en) if en > ts + 0.05 => {
                        format!("{} – {}", format_timecode(ts), format_timecode(en))
                    }
                    _ => format_timecode(ts),
                };
                let meta = match (&item.cut_id, item.source_sec) {
                    (Some(c), Some(s)) => format!("{c} · src {}", format_mmss(s)),
                    (Some(c), None) => c.clone(),
                    _ => String::new(),
                };
                let item_rect = item.rect;
                let item_att = item.attachment_path.clone();
                let has_att_file = item_att
                    .as_deref()
                    .map(|p| Path::new(p).exists())
                    .unwrap_or(false);
                let rect_label_for_click = format!("{time_label} · {}", item.tag);

                // Collapsed compact row for acted-upon (resolved) comments at lighter opacity
                if resolved && !is_expanded {
                    let preview_one_line = {
                        let clean: String = item
                            .text
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        let chars: Vec<char> = clean.chars().collect();
                        if chars.len() > 36 {
                            format!("{}…", chars[..35].iter().collect::<String>())
                        } else {
                            clean
                        }
                    };
                    let rect_click_lbl = rect_label_for_click.clone();
                    return div()
                        .id(("fb-card", idx))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .w_full()
                        .min_w_0()
                        .px_2p5()
                        .py_1p5()
                        .rounded_md()
                        .bg(t.muted)
                        .opacity(0.55)
                        .hover(|s| s.opacity(0.88).bg(t.card_hover))
                        .border_1()
                        .border_color(t.border)
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.toggle_resolved_expanded(item_id, cx);
                            this.active_tab_mut().active_view_rect =
                                item_rect.map(|r| (r, rect_click_lbl.clone()));
                            this.seek_to(ts, cx);
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_size(px(11.0))
                                        .text_color(t.success)
                                        .child("✓"),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(t.secondary)
                                        .text_size(px(10.0))
                                        .text_color(t.muted_foreground)
                                        .child(time_label),
                                )
                                .when(item_rect.is_some(), |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(rgba(0xf59e0b22))
                                            .text_size(px(9.0))
                                            .text_color(t.warning)
                                            .child("Box"),
                                    )
                                })
                                .when(has_att_file, |row| {
                                    row.child(
                                        div()
                                            .flex_shrink_0()
                                            .px_1()
                                            .py(px(1.0))
                                            .rounded_sm()
                                            .bg(t.secondary)
                                            .text_size(px(9.0))
                                            .text_color(t.muted_foreground)
                                            .child("Img"),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(11.0))
                                        .text_color(t.muted_foreground)
                                        .child(preview_one_line),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .flex_shrink_0()
                                .child(
                                    div()
                                        .text_size(px(10.0))
                                        .text_color(t.muted_foreground)
                                        .child("▸"),
                                )
                                .child(
                                    div()
                                        .id(("fb-resolve", idx))
                                        .px_1p5()
                                        .py(px(1.0))
                                        .rounded_sm()
                                        .bg(t.background)
                                        .hover(|s| s.bg(t.accent))
                                        .border_1()
                                        .border_color(t.border)
                                        .text_size(px(10.0))
                                        .text_color(t.muted_foreground)
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.toggle_resolved(item_id, cx);
                                        }))
                                        .child("Reopen"),
                                ),
                        )
                        .into_any_element();
                }

                let rect_click_lbl = rect_label_for_click;
                div()
                    .id(("fb-card", idx))
                    .flex()
                    .flex_col()
                    .w_full()
                    .min_w_0()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(if resolved { t.muted } else { t.card })
                    .opacity(if resolved { 0.72 } else { 1.0 })
                    .hover(|s| {
                        if resolved {
                            s.opacity(0.95).bg(t.card_hover)
                        } else {
                            s.bg(t.card_hover)
                        }
                    })
                    .border_1()
                    .border_color(t.border)
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.active_tab_mut().active_view_rect =
                            item_rect.map(|r| (r, rect_click_lbl.clone()));
                        this.seek_to(ts, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .when(resolved, |row| {
                                        row.child(
                                            div()
                                                .text_size(px(11.0))
                                                .text_color(t.success)
                                                .child("✓"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(t.secondary)
                                            .text_size(px(11.0))
                                            .text_color(if resolved {
                                                t.muted_foreground
                                            } else {
                                                t.foreground
                                            })
                                            .child(time_label),
                                    )
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .border_1()
                                            .border_color(t.border)
                                            .text_size(px(11.0))
                                            .text_color(t.muted_foreground)
                                            .child(item.tag.clone()),
                                    )
                                    .when(item_rect.is_some(), |row| {
                                        row.child(
                                            div()
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(rgba(0xf59e0b22))
                                                .border_1()
                                                .border_color(t.warning)
                                                .text_size(px(10.0))
                                                .text_color(t.warning)
                                                .child("Box"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .when(resolved, |row| {
                                        row.child(
                                            div()
                                                .id(("fb-collapse", idx))
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(t.background)
                                                .hover(|s| s.bg(t.accent))
                                                .border_1()
                                                .border_color(t.border)
                                                .text_size(px(11.0))
                                                .text_color(t.muted_foreground)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.toggle_resolved_expanded(item_id, cx);
                                                }))
                                                .child("▾"),
                                        )
                                    })
                                    .child(
                                        div()
                                            .id(("fb-resolve", idx))
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(t.background)
                                            .hover(|s| s.bg(t.accent))
                                            .border_1()
                                            .border_color(t.border)
                                            .text_size(px(11.0))
                                            .text_color(t.muted_foreground)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.toggle_resolved(item_id, cx);
                                            }))
                                            .child(if resolved { "Reopen" } else { "Done" }),
                                    )
                                    .child(
                                        div()
                                            .id(("fb-delete", idx))
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded_sm()
                                            .bg(t.background)
                                            .hover(|s| s.bg(t.destructive))
                                            .border_1()
                                            .border_color(t.border)
                                            .text_size(px(11.0))
                                            .text_color(t.muted_foreground)
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.delete_feedback(item_id, cx);
                                            }))
                                            .child("×"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(px(13.0))
                            .text_color(if resolved {
                                t.muted_foreground
                            } else {
                                t.foreground
                            })
                            .child(item.text.clone()),
                    )
                    .when(has_att_file, |el| {
                        let att = item_att.clone().unwrap();
                        let att_open = att.clone();
                        let fname = Path::new(&att)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("attachment.png")
                            .to_string();
                        el.child(
                            div()
                                .id(("fb-att", idx))
                                .flex()
                                .flex_col()
                                .gap_1()
                                .p_1()
                                .rounded_md()
                                .bg(t.background)
                                .border_1()
                                .border_color(t.border)
                                .hover(|s| s.border_color(t.ring))
                                .cursor(CursorStyle::PointingHand)
                                .on_click(cx.listener(move |_, _, _, cx| {
                                    cx.stop_propagation();
                                    let _ = Command::new("open").arg(&att_open).spawn();
                                }))
                                .child(
                                    div()
                                        .w_full()
                                        .h(px(112.0))
                                        .rounded_sm()
                                        .overflow_hidden()
                                        .bg(rgb(0x000000))
                                        .child(
                                            img(PathBuf::from(att))
                                                .size_full()
                                                .object_fit(ObjectFit::Contain),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .px_1()
                                        .text_size(px(10.0))
                                        .text_color(t.muted_foreground)
                                        .child(fname)
                                        .child("Open ↗"),
                                ),
                        )
                    })
                    .when(!meta.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(t.muted_foreground)
                                .child(meta),
                        )
                    })
                    .into_any_element()
            }))
    }

    fn render_transcript_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let cur_t = tab.current_time;
        div()
            .id("transcript-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(tab.transcript.is_empty(), |el| {
                el.child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(t.card)
                        .border_1()
                        .border_color(t.border)
                        .text_size(px(12.0))
                        .text_color(t.muted_foreground)
                        .child("No synced transcript available for this video."),
                )
            })
            .children(tab.transcript.iter().enumerate().map(|(idx, cue)| {
                let start = cue.start;
                let active = cur_t >= cue.start - 0.1 && cur_t <= cue.end + 0.15;
                div()
                    .id(("cue-row", idx))
                    .flex()
                    .flex_col()
                    .gap_0p5()
                    .px_2p5()
                    .py_2()
                    .rounded_md()
                    .bg(if active { t.secondary } else { t.card })
                    .hover(|s| s.bg(t.card_hover))
                    .border_1()
                    .border_color(if active { t.ring } else { t.border })
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.seek_to(start, cx);
                    }))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(t.muted_foreground)
                            .child(format!("{} · {}", format_timecode(cue.start), cue.cut_id)),
                    )
                    .child(
                        div()
                            .text_size(px(12.0))
                            .text_color(t.foreground)
                            .child(cue.text.clone()),
                    )
            }))
    }

    fn render_videos_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let active_vid = self.active_tab().video_id;
        div()
            .id("videos-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.videos.iter().enumerate().map(|(idx, vid)| {
                let is_current = vid.id == active_vid;
                let path_open = vid.path.clone();
                div()
                    .id(("vid-card", idx))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .p_3()
                    .rounded_lg()
                    .bg(if is_current { t.secondary } else { t.card })
                    .hover(|s| s.bg(t.card_hover))
                    .border_1()
                    .border_color(if is_current { t.ring } else { t.border })
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_or_switch_tab(path_open.clone(), window, cx);
                    }))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(t.foreground)
                                    .child(vid.filename.clone()),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(t.background)
                                    .border_1()
                                    .border_color(t.border)
                                    .text_size(px(11.0))
                                    .text_color(t.muted_foreground)
                                    .child(format!("{} open / {}", vid.open_count, vid.total_count)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(t.muted_foreground)
                            .child(if vid.last_position_sec > 1.0 {
                                format!(
                                    "{} / {} · {}",
                                    format_mmss(vid.last_position_sec),
                                    format_mmss(vid.duration_sec),
                                    vid.path.display()
                                )
                            } else {
                                format!(
                                    "{} · {}",
                                    format_mmss(vid.duration_sec),
                                    vid.path.display()
                                )
                            }),
                    )
            }))
    }
}

impl Drop for ReviewApp {
    fn drop(&mut self) {
        self.persist_all_positions();
    }
}

impl Focusable for ReviewApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReviewApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.cmd_held = window.is_window_active() && window.modifiers().platform;
        let t = self.theme();
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .key_context("ReviewWorkspace")
            .track_focus(&self.focus_handle)
            .on_modifiers_changed(cx.listener(|this, ev: &ModifiersChangedEvent, _, cx| {
                if this.cmd_held != ev.modifiers.platform {
                    this.cmd_held = ev.modifiers.platform;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(Self::toggle_play_action))
            .on_action(cx.listener(Self::start_comment_action))
            .on_action(cx.listener(|this, _: &PasteImageAction, window, cx| {
                this.paste_clipboard_image(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleAnnotateMode, _, cx| {
                this.toggle_annotate_mode(cx);
            }))
            .on_action(cx.listener(|this, _: &ShuttleReverse, _, cx| this.shuttle_reverse(cx)))
            .on_action(cx.listener(|this, _: &ShuttleStop, _, cx| this.shuttle_stop(cx)))
            .on_action(cx.listener(|this, _: &ShuttleForward, _, cx| this.shuttle_forward(cx)))
            .on_action(cx.listener(|this, _: &SpeedDown, _, cx| this.step_speed(-1, cx)))
            .on_action(cx.listener(|this, _: &SpeedUp, _, cx| this.step_speed(1, cx)))
            .on_action(cx.listener(|this, _: &StepFrameBack, _, cx| this.step_frame(-1.0, cx)))
            .on_action(cx.listener(|this, _: &StepFrameForward, _, cx| this.step_frame(1.0, cx)))
            .on_action(cx.listener(|this, _: &MarkIn, _, cx| this.mark_in(cx)))
            .on_action(cx.listener(|this, _: &MarkOut, _, cx| this.mark_out(cx)))
            .on_action(cx.listener(|this, _: &JumpStart, _, cx| this.seek_to(0.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBack2, _, cx| this.seek_by(-2.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForward2, _, cx| this.seek_by(2.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBack10, _, cx| this.seek_by(-10.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForward10, _, cx| this.seek_by(10.0, cx)))
            .on_action(cx.listener(|this, _: &OpenVideoTab, window, cx| {
                this.open_video_dialog(window, cx)
            }))
            .on_action(cx.listener(|this, _: &CloseActiveTab, window, cx| {
                let idx = this.active_tab_idx;
                this.close_tab(idx, window, cx);
            }))
            .on_action(cx.listener(|this, _: &CopyAgentPrompt, _, cx| {
                this.copy_agent_prompt(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleThemeAction, _, cx| {
                this.toggle_theme(cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleFullScreen, window, cx| {
                this.toggle_full_screen(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ExitFullScreen, window, cx| {
                this.exit_full_screen(window, cx);
            }))
            .on_action(cx.listener(|this, _: &SelectTab1, w, cx| this.switch_to_tab(0, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab2, w, cx| this.switch_to_tab(1, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab3, w, cx| this.switch_to_tab(2, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab4, w, cx| this.switch_to_tab(3, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab5, w, cx| this.switch_to_tab(4, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab6, w, cx| this.switch_to_tab(5, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab7, w, cx| this.switch_to_tab(6, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab8, w, cx| this.switch_to_tab(7, w, cx)))
            .on_action(cx.listener(|this, _: &SelectTab9, w, cx| this.switch_to_tab(8, w, cx)))
            .on_action(cx.listener(|this, _: &QuitApp, _, cx| {
                this.persist_all_positions();
                cx.quit();
            }))
            .when(!self.video_fullscreen, |el| {
                el.child(self.render_tab_bar(cx))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Left: Video Stage + Scrubber + Transport + Composer (or edge-to-edge Full Screen)
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .when(!self.video_fullscreen, |el| el.p_4().gap_3())
                            .when(self.video_fullscreen, |el| el.bg(rgb(0x000000)))
                            .child(
                                div()
                                    .id("video-stage")
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .when(!self.video_fullscreen, |el| {
                                        el.rounded_lg().border_1().border_color(t.border)
                                    })
                                    .overflow_hidden()
                                    .bg(rgb(0x000000))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor(if self.annotate_mode || self.is_drawing_rect {
                                        CursorStyle::Crosshair
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            if this.annotate_mode || ev.modifiers.alt {
                                                {
                                                    let tab = this.active_tab_mut();
                                                    tab.pause();
                                                    tab.active_view_rect = None;
                                                    if tab.locked_start_sec.is_none() {
                                                        tab.locked_start_sec =
                                                            Some(tab.current_time);
                                                    }
                                                }
                                                if let Some((nx, ny)) =
                                                    this.stage_point_to_norm(ev.position)
                                                {
                                                    this.is_drawing_rect = true;
                                                    this.rect_anchor_norm = Some((nx, ny));
                                                    this.active_tab_mut().pending_rect =
                                                        Some(AnnotationRect::normalized(
                                                            nx, ny, nx, ny,
                                                        ));
                                                    cx.notify();
                                                }
                                            } else {
                                                window.focus(&this.focus_handle);
                                                this.toggle_playback(cx);
                                            }
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(
                                        |this, ev: &MouseMoveEvent, _, cx| {
                                            if this.is_drawing_rect {
                                                if let (Some((ax, ay)), Some((nx, ny))) = (
                                                    this.rect_anchor_norm,
                                                    this.stage_point_to_norm(ev.position),
                                                ) {
                                                    this.active_tab_mut().pending_rect =
                                                        Some(AnnotationRect::normalized(
                                                            ax, ay, nx, ny,
                                                        ));
                                                    cx.notify();
                                                }
                                            }
                                        },
                                    ))
                                    .on_mouse_up(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseUpEvent, window, cx| {
                                            this.finish_rect_annotation(window, cx);
                                        }),
                                    )
                                    .on_mouse_up_out(
                                        MouseButton::Left,
                                        cx.listener(|this, _: &MouseUpEvent, window, cx| {
                                            this.finish_rect_annotation(window, cx);
                                        }),
                                    )
                                    .child({
                                        #[cfg(target_os = "macos")]
                                        {
                                            if let Some(frame) =
                                                self.active_tab().current_frame.clone()
                                            {
                                                surface(frame)
                                                    .size_full()
                                                    .object_fit(ObjectFit::Contain)
                                                    .into_any_element()
                                            } else {
                                                div()
                                                    .text_size(px(13.0))
                                                    .text_color(rgb(0x71717a))
                                                    .child("Loading hardware video surface…")
                                                    .into_any_element()
                                            }
                                        }
                                        #[cfg(not(target_os = "macos"))]
                                        {
                                            div()
                                                .text_color(rgb(0x71717a))
                                                .child("macOS AVFoundation surface required")
                                                .into_any_element()
                                        }
                                    })
                                    .child(self.render_annotation_overlay(cx))
                                    .child(self.render_play_pause_overlay())
                                    .child(
                                        div()
                                            .id("stage-fullscreen-btn")
                                            .absolute()
                                            .bottom_3()
                                            .right_3()
                                            .p_2()
                                            .rounded_md()
                                            .bg(rgba(0x09090bcc))
                                            .hover(|s| s.bg(rgba(0x18181bf0)))
                                            .border_1()
                                            .border_color(rgba(0xfafafa28))
                                            .cursor(CursorStyle::PointingHand)
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.toggle_full_screen(window, cx);
                                            }))
                                            .child(Self::render_fullscreen_icon(
                                                self.video_fullscreen,
                                                rgb(0xfafafa),
                                            )),
                                    ),
                            )
                            .when(!self.video_fullscreen, |el| {
                                el.child(self.render_timeline_scrubber(cx))
                                    .child(self.render_transport_bar(cx))
                                    .child(self.render_composer(cx))
                            })
                            .when(self.video_fullscreen, |el| {
                                el.child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_2()
                                        .px_4()
                                        .py_2p5()
                                        .bg(t.background)
                                        .border_t_1()
                                        .border_color(t.border)
                                        .child(self.render_timeline_scrubber(cx))
                                        .child(self.render_transport_bar(cx)),
                                )
                            }),
                    )
                    .when(!self.video_fullscreen, |el| {
                        el.child(self.render_sidebar(cx))
                    }),
            )
    }
}

struct LaunchArgs {
    project_root: PathBuf,
    video_path: PathBuf,
    dev_mode: bool,
    seed_comment: Option<String>,
    seed_hover_sec: Option<f64>,
    seed_fullscreen: bool,
    seed_rect: Option<AnnotationRect>,
    seed_attach: Option<PathBuf>,
    seed_end: bool,
}

fn parse_launch_args() -> LaunchArgs {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let project_root = if cwd.join("output/final.mp4").exists() || cwd.join("work").exists() {
        cwd
    } else if let Some(parent) = cwd.parent() {
        parent.to_path_buf()
    } else {
        cwd
    };

    let mut dev_mode = false;
    let mut seed_comment: Option<String> = None;
    let mut seed_hover_sec: Option<f64> = None;
    let mut seed_fullscreen = false;
    let mut seed_rect: Option<AnnotationRect> = None;
    let mut seed_attach: Option<PathBuf> = None;
    let mut seed_end = false;
    let mut positional_video: Option<PathBuf> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dev" | "--test" => dev_mode = true,
            "--seed-fullscreen" => seed_fullscreen = true,
            "--seed-end" => seed_end = true,
            "--seed-comment" => {
                if let Some(val) = args.next() {
                    seed_comment = Some(val);
                }
            }
            "--seed-hover" => {
                if let Some(val) = args.next() {
                    seed_hover_sec = val.parse::<f64>().ok();
                }
            }
            "--seed-rect" => {
                if let Some(val) = args.next() {
                    let parts: Vec<f32> = val
                        .split(',')
                        .filter_map(|p| p.trim().parse::<f32>().ok())
                        .collect();
                    if parts.len() == 4 {
                        seed_rect = Some(AnnotationRect {
                            x: parts[0],
                            y: parts[1],
                            w: parts[2],
                            h: parts[3],
                        });
                    }
                }
            }
            "--seed-attach" => {
                if let Some(val) = args.next() {
                    seed_attach = Some(PathBuf::from(val));
                }
            }
            other if !other.starts_with("--") && positional_video.is_none() => {
                positional_video = Some(PathBuf::from(other));
            }
            _ => {}
        }
    }

    let video_path = positional_video.unwrap_or_else(|| project_root.join("output/final.mp4"));
    LaunchArgs {
        project_root,
        video_path,
        dev_mode,
        seed_comment,
        seed_hover_sec,
        seed_fullscreen,
        seed_rect,
        seed_attach,
        seed_end,
    }
}

fn detect_project_root(explicit_root: Option<PathBuf>) -> PathBuf {
    if let Some(root) = explicit_root {
        if let Ok(cwd) = std::env::current_dir() {
            if cwd.join("work/review.db").exists() {
                return cwd;
            }
        }
        return root;
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    if cwd.join("output/final.mp4").exists() || cwd.join("work").exists() {
        cwd
    } else if let Some(parent) = cwd.parent() {
        parent.to_path_buf()
    } else {
        cwd
    }
}

fn maybe_run_mcp_mode() -> bool {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if !matches!(args.first().map(String::as_str), Some("mcp" | "--mcp")) {
        return false;
    }

    let mut explicit_root: Option<PathBuf> = None;
    let mut db_path: Option<PathBuf> = None;
    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--root" => {
                if let Some(val) = args.get(i + 1) {
                    explicit_root = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            "--db" => {
                if let Some(val) = args.get(i + 1) {
                    db_path = Some(PathBuf::from(val));
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }

    let project_root = detect_project_root(explicit_root);
    let cfg = mcp::McpConfig {
        project_root,
        db_path,
        ipc_socket: IPC_SOCKET_PATH.to_string(),
    };
    if let Err(err) = mcp::run_stdio_server(cfg) {
        eprintln!("[bwh-review mcp] fatal: {err}");
        std::process::exit(1);
    }
    true
}

fn main() {
    if maybe_run_mcp_mode() {
        return;
    }

    let launch = parse_launch_args();
    let project_root = launch.project_root;
    let video_path = launch.video_path;
    let dev_mode = launch.dev_mode;
    let seed_comment = launch.seed_comment;
    let seed_hover_sec = launch.seed_hover_sec;
    let seed_fullscreen = launch.seed_fullscreen;
    let seed_rect = launch.seed_rect;
    let seed_attach = launch.seed_attach;
    let seed_end = launch.seed_end;

    // In normal mode, if Studio Review is already running, open this video as a tab in the existing window and exit.
    // In --dev/--test mode, run completely isolated without touching the production socket or database.
    if !dev_mode && try_send_to_existing_instance(&video_path) {
        return;
    }

    let _socket_guard = if dev_mode {
        SocketCleanup(None)
    } else {
        let _ = fs::remove_file(IPC_SOCKET_PATH);
        SocketCleanup(Some(IPC_SOCKET_PATH))
    };
    let (ipc_tx, ipc_rx) = mpsc::channel::<PathBuf>();
    if !dev_mode {
        if let Ok(listener) = UnixListener::bind(IPC_SOCKET_PATH) {
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let reader = BufReader::new(stream);
                    for line in reader.lines().map_while(Result::ok) {
                        let trimmed = line.trim();
                        if !trimmed.is_empty() {
                            let _ = ipc_tx.send(PathBuf::from(trimmed));
                        }
                    }
                }
            });
        }
    }

    Application::new().run(move |cx: &mut App| {
        cx.set_global(MainWindowHolder(None));
        cx.on_action(|_: &QuitApp, cx: &mut App| cx.quit());
        bind_text_input_keys(cx);
        let ws = Some("ReviewWorkspace && !TextInput");
        cx.bind_keys([
            KeyBinding::new("space", TogglePlay, ws),
            KeyBinding::new("j", ShuttleReverse, ws),
            KeyBinding::new("k", ShuttleStop, ws),
            KeyBinding::new("l", ShuttleForward, ws),
            KeyBinding::new("-", SpeedDown, ws),
            KeyBinding::new("=", SpeedUp, ws),
            KeyBinding::new(",", StepFrameBack, ws),
            KeyBinding::new(".", StepFrameForward, ws),
            KeyBinding::new("i", MarkIn, ws),
            KeyBinding::new("o", MarkOut, ws),
            KeyBinding::new("0", JumpStart, ws),
            KeyBinding::new("left", SeekBack2, ws),
            KeyBinding::new("right", SeekForward2, ws),
            KeyBinding::new("shift-left", SeekBack10, ws),
            KeyBinding::new("shift-right", SeekForward10, ws),
            KeyBinding::new("c", StartComment, ws),
            KeyBinding::new("m", StartComment, ws),
            KeyBinding::new("enter", StartComment, ws),
            KeyBinding::new("a", ToggleAnnotateMode, ws),
            KeyBinding::new("cmd-v", PasteImageAction, ws),
            KeyBinding::new("f", ToggleFullScreen, ws),
            KeyBinding::new("escape", ExitFullScreen, ws),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
            KeyBinding::new("cmd-/", StartComment, None),
            KeyBinding::new("cmd-o", OpenVideoTab, None),
            KeyBinding::new("cmd-t", OpenVideoTab, None),
            KeyBinding::new("cmd-w", CloseActiveTab, None),
            KeyBinding::new("cmd-shift-c", CopyAgentPrompt, None),
            KeyBinding::new("cmd-shift-d", ToggleThemeAction, None),
            KeyBinding::new("cmd-1", SelectTab1, None),
            KeyBinding::new("cmd-2", SelectTab2, None),
            KeyBinding::new("cmd-3", SelectTab3, None),
            KeyBinding::new("cmd-4", SelectTab4, None),
            KeyBinding::new("cmd-5", SelectTab5, None),
            KeyBinding::new("cmd-6", SelectTab6, None),
            KeyBinding::new("cmd-7", SelectTab7, None),
            KeyBinding::new("cmd-8", SelectTab8, None),
            KeyBinding::new("cmd-9", SelectTab9, None),
            KeyBinding::new("cmd-q", QuitApp, None),
        ]);

        // Native macOS Menu Bar (Snatch Cam style)
        cx.set_menus(vec![
            Menu {
                name: "BWH Review".into(),
                items: vec![
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    MenuItem::separator(),
                    MenuItem::action("Quit BWH Review", QuitApp),
                ],
            },
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("New Tab…", OpenVideoTab),
                    MenuItem::action("Copy Prompt for Agent", CopyAgentPrompt),
                    MenuItem::separator(),
                    MenuItem::action("Close Tab", CloseActiveTab),
                ],
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Cut", Cut),
                    MenuItem::action("Copy", Copy),
                    MenuItem::action("Paste", Paste),
                    MenuItem::separator(),
                    MenuItem::action("Select All", SelectAll),
                ],
            },
            Menu {
                name: "View".into(),
                items: vec![
                    MenuItem::action("Toggle Full Screen (F)", ToggleFullScreen),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Light / Dark Theme", ToggleThemeAction),
                ],
            },
            Menu {
                name: "Playback".into(),
                items: vec![
                    MenuItem::action("Play / Pause", TogglePlay),
                    MenuItem::action("Shuttle Forward / Speed Up (L)", ShuttleForward),
                    MenuItem::action("Stop & Reset 1x (K)", ShuttleStop),
                    MenuItem::action("Shuttle Reverse (J)", ShuttleReverse),
                    MenuItem::separator(),
                    MenuItem::action("Increase Speed (=)", SpeedUp),
                    MenuItem::action("Decrease Speed (-)", SpeedDown),
                    MenuItem::action("Prev Frame (,)", StepFrameBack),
                    MenuItem::action("Next Frame (.)", StepFrameForward),
                    MenuItem::separator(),
                    MenuItem::action("Mark In (I)", MarkIn),
                    MenuItem::action("Mark Out (O)", MarkOut),
                    MenuItem::action("Comment at Current Time (C)", StartComment),
                ],
            },
            Menu {
                name: "Window".into(),
                items: vec![
                    MenuItem::action("Tab 1", SelectTab1),
                    MenuItem::action("Tab 2", SelectTab2),
                    MenuItem::action("Tab 3", SelectTab3),
                    MenuItem::action("Tab 4", SelectTab4),
                    MenuItem::action("Tab 5", SelectTab5),
                ],
            },
        ]);

        let make_titlebar = || {
            Some(TitlebarOptions {
                title: None,
                appears_transparent: true,
                traffic_light_position: Some(point(px(12.0), px(12.0))),
            })
        };

        let bounds = Bounds::centered(None, size(px(1440.0), px(920.0)), cx);
        let root_init = project_root.clone();
        let vid_init = video_path.clone();
        let seed_init = seed_comment.clone();
        let seed_attach_init = seed_attach.clone();

        if let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: make_titlebar(),
                focus: true,
                ..Default::default()
            },
            move |window, cx| {
                cx.new(|cx| {
                    ReviewApp::new(
                        root_init,
                        vid_init,
                        dev_mode,
                        seed_init,
                        seed_hover_sec,
                        seed_fullscreen,
                        seed_rect,
                        seed_attach_init,
                        seed_end,
                        window,
                        cx,
                    )
                })
            },
        ) {
            cx.global_mut::<MainWindowHolder>().0 = Some(handle);
        }
        cx.activate(true);

        // Poll IPC channel: open incoming videos as new tabs (or focus existing tab)
        let root_ipc = project_root.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                while let Ok(new_video) = ipc_rx.try_recv() {
                    let root = root_ipc.clone();
                    let _ = cx.update(|cx| {
                        let handle = cx.try_global::<MainWindowHolder>().and_then(|h| h.0);
                        let delivered = handle
                            .map(|h| {
                                h.update(cx, |app, window, cx| {
                                    app.open_or_switch_tab(new_video.clone(), window, cx);
                                })
                                .is_ok()
                            })
                            .unwrap_or(false);
                        if !delivered {
                            // Main window was closed; recreate it for this video
                            let bounds = Bounds::centered(None, size(px(1440.0), px(920.0)), cx);
                            if let Ok(h) = cx.open_window(
                                WindowOptions {
                                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                                    titlebar: make_titlebar(),
                                    focus: true,
                                    ..Default::default()
                                },
                                move |window, cx| {
                                    cx.new(|cx| {
                                        ReviewApp::new(
                                            root, new_video, dev_mode, None, None, false, None,
                                            None, false, window, cx,
                                        )
                                    })
                                },
                            ) {
                                cx.global_mut::<MainWindowHolder>().0 = Some(h);
                                cx.activate(true);
                            }
                        }
                    });
                }
            }
        })
        .detach();
    });
}
