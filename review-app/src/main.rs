mod db;
mod icons;
mod mcp;
mod model;
mod player;
mod text_input;
mod theme;

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "macos")]
use core_foundation::base::TCFType;
#[cfg(target_os = "macos")]
use core_video::pixel_buffer::CVPixelBuffer;
use gpui::{
    Animation, AnimationExt, AnyView, App, Application, Bounds, ClipboardItem, Context,
    CursorStyle, Div, Entity, FocusHandle, Focusable, FontWeight, Global, Image, ImageFormat, KeyBinding, Menu,
    MenuItem, ModifiersChangedEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ObjectFit, PathPromptOptions, Pixels, Point, ScrollHandle, SharedString, SystemMenuType,
    TitlebarOptions, Window, WindowBounds, WindowControlArea, WindowHandle, WindowOptions, actions,
    canvas, deferred, div, ease_out_quint, fill, img, point, prelude::*, pulsating_between, px,
    relative, rgb, rgba, size, surface,
};

use db::{ReviewDb, VideoRecord};
use icons::{
    HudIcon, paint_playback_icon, render_box_icon, render_check_icon, render_chevron_icon,
    render_empty_icon, render_fullscreen_icon, render_image_icon, render_playback_icon,
    render_plus_icon, render_sidebar_icon, render_theme_icon,
};
use model::{
    AnnotationRect, FEEDBACK_TAGS, FeedbackItem, TimelineEntry, TranscriptCue, build_agent_prompt,
    format_compact_path, format_mmss, format_timecode, human_clip_label, human_layout_label,
    load_timeline_map_for, load_transcript_cues_for, resolve_entry_at,
};
use player::{VideoPlayer, prefers_reduced_motion, save_clipboard_image};
use text_input::{Copy, Cut, Paste, SelectAll, TextInput, TextInputEvent, bind_text_input_keys};
use theme::{MONO_FONT, ShadcnTheme, TEXT_BODY, TEXT_META, TEXT_TITLE, TEXT_UI, ThemeMode};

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
        UndoDeleteNote,
        OpenVideoTab,
        CloseActiveTab,
        CopyAgentPrompt,
        ToggleThemeAction,
        ToggleSidebarAction,
        ToggleShortcutsAction,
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

/// Title bar logo, 36px so it stays sharp at 18pt on Retina displays.
static APP_MARK: LazyLock<Arc<Image>> = LazyLock::new(|| {
    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        include_bytes!("../assets/mark.png").to_vec(),
    ))
});

const IPC_SOCKET_PATH: &str = "/tmp/studio-review.sock";
const SPEEDS: &[f32] = &[0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0];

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

/// Native GPUI tooltip view with optional keyboard shortcut keycap.
struct SimpleTooltip {
    label: SharedString,
    shortcut: Option<SharedString>,
    mode: ThemeMode,
}

impl Render for SimpleTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = ShadcnTheme::from_mode(self.mode);
        div()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2()
            .py_1()
            .rounded_md()
            .bg(t.toast_bg)
            .border_1()
            .border_color(t.toast_border)
            .shadow_lg()
            .child(
                div()
                    .text_size(px(TEXT_META))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(t.toast_fg)
                    .child(self.label.clone()),
            )
            .when_some(self.shortcut.clone(), |el, sc| {
                el.child(
                    div()
                        .px_1()
                        .py(px(0.5))
                        .rounded(px(3.0))
                        .bg(rgba(0xffffff1a))
                        .font_family(MONO_FONT)
                        .text_size(px(TEXT_META))
                        .text_color(rgba(0xffffffcc))
                        .child(sc),
                )
            })
    }
}

fn build_tooltip(
    label: &'static str,
    shortcut: Option<&'static str>,
    mode: ThemeMode,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_window, cx| {
        cx.new(|_| SimpleTooltip {
            label: label.into(),
            shortcut: shortcut.map(Into::into),
            mode,
        })
        .into()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Feedback,
    Transcript,
    Videos,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    Info,
    Success,
    Error,
    UndoDelete,
}

#[derive(Clone)]
struct ToastState {
    seq: u64,
    message: String,
    kind: ToastKind,
    duration: Duration,
    until: Instant,
}

#[derive(Clone, Copy)]
enum RectDragMode {
    Create { anchor: (f32, f32) },
    Resize { anchor: (f32, f32) },
    Move { grab_offset: (f32, f32), size: (f32, f32) },
}

struct VideoTab {
    video_id: i64,
    video_path: PathBuf,
    player: Option<VideoPlayer>,
    #[cfg(target_os = "macos")]
    current_frame: Option<CVPixelBuffer>,
    opened_at: Instant,
    load_error: Option<String>,
    current_time: f64,
    duration: f64,
    is_playing: bool,
    is_at_end: bool,
    entries: Vec<TimelineEntry>,
    transcript: Vec<TranscriptCue>,
    feedback: Vec<FeedbackItem>,
    selected_feedback_id: Option<i64>,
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
        let file_missing = !canon.exists();
        let player = if file_missing {
            None
        } else {
            VideoPlayer::open(&canon)
        };
        let load_error = if file_missing {
            Some("Video file not found on disk.".to_string())
        } else if player.is_none() {
            Some("Unable to open video with AVFoundation.".to_string())
        } else {
            None
        };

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
            opened_at: Instant::now(),
            load_error,
            current_time: restore_pos,
            duration: duration.max(1.0),
            is_playing: false,
            is_at_end: false,
            entries,
            transcript,
            feedback,
            selected_feedback_id: None,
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

    fn reload(&mut self, project_root: &Path, db: &ReviewDb) {
        let reopened = Self::open(project_root, db, self.video_path.clone());
        *self = reopened;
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
        format_compact_path(&self.video_path)
    }

    fn active_note_id(&self) -> Option<i64> {
        if let Some(sel) = self.selected_feedback_id {
            if self.feedback.iter().any(|f| f.id == sel) {
                return Some(sel);
            }
        }
        let t = self.current_time;
        self.feedback
            .iter()
            .filter(|f| !f.resolved)
            .find(|f| match f.end_sec {
                Some(en) if en > f.timestamp_sec + 0.05 => {
                    t >= f.timestamp_sec - 0.5 && t <= en + 0.5
                }
                _ => (t - f.timestamp_sec).abs() <= 1.5,
            })
            .map(|f| f.id)
    }

    fn active_transcript_idx(&self) -> Option<usize> {
        let cur_t = self.current_time;
        if let Some(i) = self
            .transcript
            .iter()
            .position(|c| cur_t >= c.start - 0.1 && cur_t <= c.end + 0.15)
        {
            return Some(i);
        }
        // Fallback to closest preceding cue
        self.transcript
            .iter()
            .rposition(|c| c.start <= cur_t + 0.25)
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
    search_input: Entity<TextInput>,
    selected_tag_idx: usize,
    tag_selected_explicitly: bool,
    copied_until: Option<Instant>,

    // Transient HUD overlay state
    hud_until: Option<Instant>,
    hud_icon: HudIcon,
    hud_label: Option<String>,
    hud_seq: u64,

    // Toast + Undo delete state
    toast: Option<ToastState>,
    toast_seq: u64,
    last_deleted_note: Option<(i64, FeedbackItem)>,

    // Timeline scrubbing, range selection & hover frame preview state
    scrubber_bounds: Rc<Cell<Bounds<Pixels>>>,
    is_scrubbing: bool,
    resume_after_scrub: bool,
    is_range_selecting: bool,
    range_anchor_sec: Option<f64>,
    scrubber_entered: bool,
    hover_time_sec: Option<f64>,
    hover_preview_seq: u64,
    #[cfg(target_os = "macos")]
    hover_frame: Option<CVPixelBuffer>,

    // Video-stage interactive rectangle annotation state (create + drag + corner resize!)
    stage_bounds: Rc<Cell<Bounds<Pixels>>>,
    annotate_mode: bool,
    rect_drag: Option<RectDragMode>,

    // Scroll handles for auto-sync
    transcript_scroll: ScrollHandle,
    needs_transcript_sync: bool,

    // Popovers & UI state
    theme_mode: ThemeMode,
    sidebar_tab: SidebarTab,
    sidebar_tab_seq: u64,
    sidebar_visible: bool,
    show_resolved_section: bool,
    expanded_resolved_ids: HashSet<i64>,
    show_speed_menu: bool,
    show_tag_menu: bool,
    show_shortcuts: bool,
    video_fullscreen: bool,
    entered_os_fullscreen: bool,
    last_pointer_move: Instant,
    cmd_held: bool,
    reduce_motion: bool,
    dev_mode: bool,
    last_db_version: i64,
    last_db_poll: Instant,
    focus_handle: FocusHandle,
}

impl ReviewApp {
    fn new(launch: &LaunchArgs, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let project_root = launch.project_root.clone();
        let dev_mode = launch.dev_mode;
        let db = if dev_mode {
            ReviewDb::open_at(PathBuf::from("/tmp/studio-review-dev.db"))
                .expect("failed to open dev SQLite review database")
        } else {
            ReviewDb::open(&project_root).expect("failed to open SQLite review database")
        };

        let mut first_tab = VideoTab::open(&project_root, &db, launch.video_path.clone());
        if launch.seed_error {
            first_tab.player = None;
            #[cfg(target_os = "macos")]
            {
                first_tab.current_frame = None;
            }
            first_tab.load_error = Some(
                "Could not decode video stream. Check that the file exists and is a valid MP4 or MOV."
                    .to_string(),
            );
        }
        if launch.seed_end {
            let end_pos = first_tab.duration;
            first_tab.pending_restore_sec = None;
            first_tab.current_time = end_pos;
            first_tab.is_playing = false;
            first_tab.is_at_end = true;
            if let Some(p) = &first_tab.player {
                p.seek(end_pos);
            }
        }
        if let Some(r) = launch.seed_rect {
            first_tab.pending_rect = Some(r);
        }
        if let Some(att) = launch.seed_attach.clone() {
            first_tab.pending_attachment = Some(att);
        }
        if let Some(sel_idx) = launch.seed_select_note {
            if let Some(item) = first_tab.feedback.get(sel_idx) {
                first_tab.selected_feedback_id = Some(item.id);
                if let Some(r) = item.rect {
                    first_tab.active_view_rect = Some((
                        r,
                        format!("{} · {}", format_timecode(item.timestamp_sec), item.tag),
                    ));
                }
            }
        }

        let videos = db.list_videos().unwrap_or_default();
        let initial_theme = if launch.seed_light {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };

        let comment_input = cx.new(|cx| {
            let mut input = TextInput::new("Add a note…", cx);
            input.set_theme_mode(initial_theme, cx);
            if let Some(seed) = launch.seed_comment.as_deref() {
                input.set_text(seed.to_string(), cx);
            }
            input
        });

        let initial_sidebar = launch.seed_sidebar.unwrap_or(SidebarTab::Feedback);
        let search_placeholder = match initial_sidebar {
            SidebarTab::Videos => "Filter videos…",
            _ => "Filter transcript…",
        };
        let search_input = cx.new(|cx| {
            let mut input = TextInput::new(search_placeholder, cx);
            input.set_compact(true);
            input.set_theme_mode(initial_theme, cx);
            input
        });
        cx.observe(&search_input, |_, _, cx| {
            cx.notify();
        })
        .detach();
        cx.subscribe_in(
            &search_input,
            window,
            |this, input, event: &TextInputEvent, window, cx| {
                if matches!(event, TextInputEvent::Escape) {
                    input.update(cx, |inp, cx| inp.clear(window, cx));
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            },
        )
        .detach();

        cx.subscribe_in(
            &comment_input,
            window,
            |this, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Submit => this.save_current_comment(window, cx),
                TextInputEvent::PasteImage => this.paste_clipboard_image(window, cx),
                TextInputEvent::Escape => {
                    this.annotate_mode = false;
                    this.rect_drag = None;
                    this.show_tag_menu = false;
                    this.show_speed_menu = false;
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

        // 60fps playback + frame pump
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
        if launch.seed_comment.is_some() {
            let input_focus = comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
        } else {
            window.focus(&focus_handle);
        }
        let title_prefix = if dev_mode {
            "Nitpick [TEST]"
        } else {
            "Nitpick"
        };
        window.set_window_title(&format!(
            "{title_prefix} — {}",
            first_tab.parent_and_filename()
        ));

        let last_db_version = db.data_version();
        if let Some(hs) = launch.seed_hover_sec {
            if let Some(p) = &first_tab.player {
                p.request_preview(hs);
            }
        }

        let initial_toast = launch.seed_toast.as_ref().map(|msg| {
            let now = Instant::now();
            let dur = Duration::from_secs(6);
            ToastState {
                seq: 1,
                message: msg.clone(),
                kind: ToastKind::UndoDelete,
                duration: dur,
                until: now + dur,
            }
        });

        Self {
            project_root,
            db,
            tabs: vec![first_tab],
            active_tab_idx: 0,
            videos,
            comment_input,
            search_input,
            selected_tag_idx: 0,
            tag_selected_explicitly: false,
            copied_until: None,
            hud_until: None,
            hud_icon: HudIcon::Pause,
            hud_label: None,
            hud_seq: 0,
            toast: initial_toast,
            toast_seq: 1,
            last_deleted_note: None,
            scrubber_bounds: Rc::new(Cell::new(Bounds::default())),
            is_scrubbing: false,
            resume_after_scrub: false,
            is_range_selecting: false,
            range_anchor_sec: None,
            scrubber_entered: false,
            hover_time_sec: launch.seed_hover_sec,
            hover_preview_seq: 1,
            #[cfg(target_os = "macos")]
            hover_frame: None,
            stage_bounds: Rc::new(Cell::new(Bounds::default())),
            annotate_mode: false,
            rect_drag: None,
            transcript_scroll: ScrollHandle::new(),
            needs_transcript_sync: initial_sidebar == SidebarTab::Transcript,
            theme_mode: initial_theme,
            sidebar_tab: initial_sidebar,
            sidebar_tab_seq: 1,
            sidebar_visible: true,
            show_resolved_section: true,
            expanded_resolved_ids: HashSet::new(),
            show_speed_menu: false,
            show_tag_menu: false,
            show_shortcuts: launch.seed_shortcuts,
            video_fullscreen: launch.seed_fullscreen,
            entered_os_fullscreen: false,
            last_pointer_move: Instant::now(),
            cmd_held: false,
            reduce_motion: prefers_reduced_motion(),
            dev_mode,
            last_db_version,
            last_db_poll: Instant::now(),
            focus_handle,
        }
    }

    fn anim_duration(&self, ms: u64) -> Duration {
        if self.reduce_motion {
            Duration::from_millis(1)
        } else {
            Duration::from_millis(ms)
        }
    }

    fn show_toast(&mut self, kind: ToastKind, message: impl Into<String>, secs: u64) {
        let now = Instant::now();
        let dur = Duration::from_secs(secs);
        self.toast_seq = self.toast_seq.wrapping_add(1);
        self.toast = Some(ToastState {
            seq: self.toast_seq,
            message: message.into(),
            kind,
            duration: dur,
            until: now + dur,
        });
    }

    fn close_popovers(&mut self) {
        self.show_speed_menu = false;
        self.show_tag_menu = false;
        self.show_shortcuts = false;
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

    fn sync_transcript_to_playhead(&self) {
        let len = self.active_tab().transcript.len();
        if len == 0 {
            return;
        }
        if let Some(idx) = self.active_tab().active_transcript_idx() {
            // Scroll 5 items past active when descending so the active cue sits cleanly in the upper third
            let target = (idx + 5).min(len - 1);
            self.transcript_scroll.scroll_to_item(target);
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

        self.active_tab_mut().pause();
        self.persist_active_position();
        self.close_popovers();
        let new_tab = VideoTab::open(&self.project_root, &self.db, canon);
        self.tabs.push(new_tab);
        self.active_tab_idx = self.tabs.len() - 1;
        self.hud_until = None;
        self.hover_time_sec = None;
        self.scrubber_entered = false;
        #[cfg(target_os = "macos")]
        {
            self.hover_frame = None;
        }
        self.videos = self.db.list_videos().unwrap_or_default();
        self.sidebar_tab = SidebarTab::Feedback;
        self.sidebar_tab_seq = self.sidebar_tab_seq.wrapping_add(1);
        window.set_window_title(&format!(
            "Nitpick — {}",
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
        self.close_popovers();
        self.active_tab_idx = idx;
        self.hud_until = None;
        self.is_scrubbing = false;
        self.is_range_selecting = false;
        self.range_anchor_sec = None;
        self.hover_time_sec = None;
        self.scrubber_entered = false;
        #[cfg(target_os = "macos")]
        {
            self.hover_frame = None;
        }
        if self.sidebar_tab == SidebarTab::Transcript {
            self.needs_transcript_sync = true;
        }
        window.set_window_title(&format!(
            "Nitpick — {}",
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
            "Nitpick — {}",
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
        self.search_input
            .update(cx, |input, cx| input.set_theme_mode(mode, cx));
        cx.notify();
    }

    fn enter_video_fullscreen(&mut self, window: &mut Window) {
        if self.video_fullscreen {
            return;
        }
        self.close_popovers();
        self.video_fullscreen = true;
        self.last_pointer_move = Instant::now();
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
                "Full Screen · Esc to exit"
            } else {
                "Exited Full Screen"
            },
        );
        cx.notify();
    }

    fn exit_full_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.show_shortcuts || self.show_speed_menu || self.show_tag_menu {
            self.close_popovers();
            window.focus(&self.focus_handle);
            cx.notify();
            return;
        }
        if self.annotate_mode || self.rect_drag.is_some() {
            self.annotate_mode = false;
            self.rect_drag = None;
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
        let clean_ext = ext.trim_start_matches('.').to_ascii_lowercase();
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
            self.sidebar_visible = true;
            self.show_toast(ToastKind::Success, "Image attached from clipboard", 3);
            let input_focus = self.comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
            cx.notify();
        } else {
            self.show_toast(ToastKind::Error, "No image in clipboard", 3);
            cx.notify();
        }
    }

    fn attach_image_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers();
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Attach Image to Note".into()),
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
                                app.sidebar_visible = true;
                                app.show_toast(ToastKind::Success, "Image attached", 3);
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
        self.close_popovers();
        self.annotate_mode = !self.annotate_mode;
        self.rect_drag = None;
        if self.annotate_mode {
            self.hover_time_sec = None;
            let tab = self.active_tab_mut();
            tab.pause();
            tab.active_view_rect = None;
            if tab.locked_start_sec.is_none() {
                tab.locked_start_sec = Some(tab.current_time);
            }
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

    /// Hit-test pending_rect corners (for real resize) or body (for real move).
    fn hit_test_pending_rect(&self, nx: f32, ny: f32) -> Option<RectDragMode> {
        let r = self.active_tab().pending_rect?;
        let tol = 0.025;
        let corners = [
            ((r.x, r.y), (r.x + r.w, r.y + r.h)),             // TL -> anchor BR
            ((r.x + r.w, r.y), (r.x, r.y + r.h)),             // TR -> anchor BL
            ((r.x, r.y + r.h), (r.x + r.w, r.y)),             // BL -> anchor TR
            ((r.x + r.w, r.y + r.h), (r.x, r.y)),             // BR -> anchor TL
        ];
        for ((hx, hy), opposite) in corners {
            if (nx - hx).abs() <= tol && (ny - hy).abs() <= tol {
                return Some(RectDragMode::Resize { anchor: opposite });
            }
        }
        if nx >= r.x && nx <= r.x + r.w && ny >= r.y && ny <= r.y + r.h {
            return Some(RectDragMode::Move {
                grab_offset: (nx - r.x, ny - r.y),
                size: (r.w, r.h),
            });
        }
        None
    }

    fn finish_rect_annotation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mode) = self.rect_drag.take() else {
            return;
        };
        let meaningful = self
            .active_tab()
            .pending_rect
            .filter(|r| r.is_meaningful());
        if meaningful.is_some() {
            self.annotate_mode = false;
            self.exit_video_fullscreen(window);
            self.sidebar_tab = SidebarTab::Feedback;
            self.sidebar_visible = true;
            if matches!(mode, RectDragMode::Create { .. }) {
                self.show_toast(ToastKind::Info, "Region attached to note", 3);
            }
            let input_focus = self.comment_input.read(cx).focus_handle(cx);
            window.focus(&input_focus);
        } else {
            self.active_tab_mut().pending_rect = None;
        }
        cx.notify();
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
            } else if until.saturating_duration_since(now) <= Duration::from_millis(220) {
                dirty = true;
            }
        }
        if let Some(toast) = &self.toast {
            if now >= toast.until {
                self.toast = None;
                dirty = true;
            } else if toast.kind == ToastKind::UndoDelete
                || toast.until.saturating_duration_since(now) <= Duration::from_millis(260)
            {
                // Animate countdown bar & smooth exit fade
                dirty = true;
            }
        }

        // Fullscreen dock smooth fade-out tail between 1.9s and 2.3s idle while playing
        if self.video_fullscreen && self.active_tab().is_playing && !self.is_scrubbing {
            let idle = now.duration_since(self.last_pointer_move);
            if idle >= Duration::from_millis(1850) && idle <= Duration::from_millis(2350) {
                dirty = true;
            }
        }

        let mut updated_dur: Option<(i64, f64)> = None;
        let mut pos_to_save: Option<(i64, f64)> = None;
        let mut playhead_moved = false;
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
                        playhead_moved = true;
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
                    playhead_moved = true;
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
                        tab.load_error = None;
                        dirty = true;
                    }
                } else if tab.current_frame.is_none()
                    && tab.load_error.is_none()
                    && now.duration_since(tab.opened_at) >= Duration::from_secs(5)
                {
                    tab.load_error = Some(
                        "Timed out waiting for the first video frame. Try reloading or choosing another file."
                            .to_string(),
                    );
                    dirty = true;
                }
            }
        }

        if self.sidebar_tab == SidebarTab::Transcript
            && (self.needs_transcript_sync || (playhead_moved && self.active_tab().is_playing))
        {
            self.sync_transcript_to_playhead();
            self.needs_transcript_sync = false;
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
        let now = Instant::now();
        self.hud_seq = self.hud_seq.wrapping_add(1);
        self.hud_icon = icon;
        self.hud_label = Some(label.into());
        self.hud_until = Some(now + Duration::from_millis(700));
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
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
            self.last_pointer_move = Instant::now();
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
                    self.flash_hud(HudIcon::Replay, format!("Replaying {active_speed}×"));
                }
                PlaybackAction::Played => {
                    {
                        let tab = self.active_tab_mut();
                        tab.is_playing = true;
                        tab.is_at_end = false;
                        tab.active_view_rect = None;
                    }
                    self.annotate_mode = false;
                    self.flash_hud(HudIcon::Play, format!("Play {active_speed}×"));
                }
                PlaybackAction::Paused => {
                    self.active_tab_mut().is_playing = false;
                    self.persist_active_position();
                    self.flash_hud(HudIcon::Pause, "Paused");
                }
            }
            cx.notify();
        }
    }

    fn shuttle_forward(&mut self, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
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
            self.flash_hud(
                if replayed { HudIcon::Replay } else { HudIcon::Play },
                format!("Forward {r}×"),
            );
            cx.notify();
        }
    }

    fn shuttle_reverse(&mut self, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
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
                self.flash_hud(HudIcon::Play, format!("Reverse {}×", r.abs()));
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

    fn shuttle_stop(&mut self, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
        if let Some(player) = &mut self.active_tab_mut().player {
            player.pause();
            player.set_rate(1.0);
        }
        self.active_tab_mut().is_playing = false;
        self.persist_active_position();
        self.flash_hud(HudIcon::Pause, "Paused");
        cx.notify();
    }

    fn step_speed(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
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
            self.flash_hud(self.active_tab_hud_icon(), format!("Speed {r}×"));
            cx.notify();
        }
    }

    fn step_frame(&mut self, frames: f64, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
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
        self.flash_hud(
            self.active_tab_hud_icon(),
            format!("In @ {}", format_timecode(t)),
        );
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
        self.flash_hud(
            self.active_tab_hud_icon(),
            format!("Out @ {}", format_timecode(t)),
        );
        cx.notify();
    }

    fn seek_to(&mut self, target: f64, cx: &mut Context<Self>) {
        if self.active_tab().load_error.is_some() {
            return;
        }
        let keep_playing = self.is_scrubbing && self.resume_after_scrub;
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
            if keep_playing {
                player.seek_and_play(clamped);
            } else {
                player.seek(clamped);
            }
        }
        if !self.is_scrubbing {
            self.persist_active_position();
        }
        if self.sidebar_tab == SidebarTab::Transcript {
            self.sync_transcript_to_playhead();
        }
        cx.notify();
    }

    fn seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        let cur = self.active_tab().current_time;
        self.seek_to(cur + delta, cx);
    }

    fn select_note(&mut self, item_id: i64, cx: &mut Context<Self>) {
        let found = self
            .active_tab()
            .feedback
            .iter()
            .find(|f| f.id == item_id)
            .cloned();
        if let Some(item) = found {
            let time_label = match item.end_sec {
                Some(en) if en > item.timestamp_sec + 0.05 => format!(
                    "{} – {}",
                    format_timecode(item.timestamp_sec),
                    format_timecode(en)
                ),
                _ => format_timecode(item.timestamp_sec),
            };
            {
                let tab = self.active_tab_mut();
                tab.selected_feedback_id = Some(item.id);
                tab.active_view_rect = item
                    .rect
                    .map(|r| (r, format!("{time_label} · {}", item.tag)));
            }
            self.sidebar_tab = SidebarTab::Feedback;
            self.sidebar_visible = true;
            if item.resolved {
                self.show_resolved_section = true;
                self.expanded_resolved_ids.insert(item.id);
            }
            self.seek_to(item.timestamp_sec, cx);
        }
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
        self.close_popovers();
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
        self.sidebar_visible = true;
        let input_focus = self.comment_input.read(cx).focus_handle(cx);
        window.focus(&input_focus);
        cx.notify();
    }

    fn kbd_badge(text: impl Into<SharedString>, active: bool, t: &ShadcnTheme) -> Div {
        div()
            .px_1p5()
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(if active {
                t.focus_accent_soft
            } else {
                t.secondary
            })
            .border_1()
            .border_color(if active { t.focus_accent } else { t.border })
            .font_family(MONO_FONT)
            .text_size(px(TEXT_META))
            .line_height(px(14.0))
            .text_color(if active {
                t.focus_accent
            } else {
                t.muted_foreground
            })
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

        let new_id = self
            .db
            .insert_feedback(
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
            )
            .ok();
        self.refresh_db_lists();

        self.comment_input
            .update(cx, |input, cx| input.clear(window, cx));
        self.annotate_mode = false;
        self.rect_drag = None;
        self.show_tag_menu = false;
        self.tag_selected_explicitly = false;
        let tab = self.active_tab_mut();
        tab.locked_start_sec = None;
        tab.locked_end_sec = None;
        tab.pending_attachment = None;
        tab.pending_rect = None;
        tab.selected_feedback_id = new_id;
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
        let deleted = self
            .active_tab()
            .feedback
            .iter()
            .find(|f| f.id == id)
            .cloned();
        let vid = self.active_tab().video_id;
        let _ = self.db.delete_feedback(id);
        self.expanded_resolved_ids.remove(&id);
        if self.active_tab().selected_feedback_id == Some(id) {
            self.active_tab_mut().selected_feedback_id = None;
            self.active_tab_mut().active_view_rect = None;
        }
        if let Some(item) = deleted {
            self.last_deleted_note = Some((vid, item));
            self.show_toast(ToastKind::UndoDelete, "Note deleted", 5);
        }
        self.refresh_db_lists();
        cx.notify();
    }

    fn undo_delete_feedback(&mut self, cx: &mut Context<Self>) {
        if let Some((vid, item)) = self.last_deleted_note.take() {
            let restored_id = self
                .db
                .insert_feedback(
                    vid,
                    item.timestamp_sec,
                    item.end_sec,
                    &item.tag,
                    &item.text,
                    item.cut_id.as_deref(),
                    item.layout.as_deref(),
                    item.source_sec,
                    item.resolved,
                    item.attachment_path.as_deref(),
                    item.rect,
                )
                .ok();
            self.refresh_db_lists();
            if self.active_tab().video_id == vid {
                self.active_tab_mut().selected_feedback_id = restored_id;
            }
            self.show_toast(ToastKind::Success, "Note restored", 2);
            cx.notify();
        }
    }

    fn copy_agent_prompt(&mut self, cx: &mut Context<Self>) {
        let open_count = self
            .active_tab()
            .feedback
            .iter()
            .filter(|f| !f.resolved)
            .count();
        if open_count == 0 {
            self.show_toast(ToastKind::Info, "No open notes to copy", 2);
            cx.notify();
            return;
        }
        let tab = self.active_tab();
        let prompt = build_agent_prompt(self.db.path(), &tab.video_path, &tab.feedback);
        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
        let noun = if open_count == 1 { "note" } else { "notes" };
        self.show_toast(
            ToastKind::Success,
            format!("Copied {open_count} {noun} for agent"),
            2,
        );
        cx.notify();
    }

    fn open_video_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers();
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
        let track_x = f32::from(b.origin.x) + 12.0;
        let track_w = f32::from(b.size.width) - 24.0;
        let duration = self.active_tab().duration;
        if track_w <= 1.0 || duration <= 0.0 {
            return None;
        }
        let rel = ((f32::from(x) - track_x) / track_w).clamp(0.0, 1.0) as f64;
        Some(rel * duration)
    }

    fn note_pin_hit_at_x(&self, x: Pixels) -> Option<i64> {
        let b = self.scrubber_bounds.get();
        let track_x = f32::from(b.origin.x) + 12.0;
        let track_w = f32::from(b.size.width) - 24.0;
        let duration = self.active_tab().duration;
        if track_w <= 1.0 || duration <= 0.0 {
            return None;
        }
        let mx = f32::from(x);
        let mut best: Option<(f32, i64)> = None;
        for fb in &self.active_tab().feedback {
            let fx = track_x + ((fb.timestamp_sec / duration) as f32).clamp(0.0, 1.0) * track_w;
            let dist = match fb.end_sec {
                Some(en) if en > fb.timestamp_sec + 0.05 => {
                    let fx1 = track_x + ((en / duration) as f32).clamp(0.0, 1.0) * track_w;
                    let span_end = fx + (fx1 - fx).max(12.0);
                    if mx >= fx && mx <= span_end {
                        0.0
                    } else {
                        (mx - fx).abs().min((mx - span_end).abs())
                    }
                }
                _ => (mx - fx).abs(),
            };
            if dist <= 12.0 {
                let score = if fb.resolved { dist + 4.0 } else { dist };
                if best.map(|(d, _)| score < d).unwrap_or(true) {
                    best = Some((score, fb.id));
                }
            }
        }
        best.map(|(_, id)| id)
    }

    fn note_near_time(&self, sec: f64) -> Option<&FeedbackItem> {
        let dur = self.active_tab().duration.max(1.0);
        let window_sec = (dur * 0.012).clamp(0.8, 12.0);
        self.active_tab()
            .feedback
            .iter()
            .filter(|f| !f.resolved)
            .min_by(|a, b| {
                (a.timestamp_sec - sec)
                    .abs()
                    .total_cmp(&(b.timestamp_sec - sec).abs())
            })
            .filter(|f| (f.timestamp_sec - sec).abs() <= window_sec)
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
                self.sidebar_visible = true;
                let input_focus = self.comment_input.read(cx).focus_handle(cx);
                window.focus(&input_focus);
            } else {
                self.active_tab_mut().locked_end_sec = None;
            }
        }
        cx.notify();
    }

    fn draft_ready_to_save(&self, cx: &App) -> bool {
        let tab = self.active_tab();
        !self.comment_input.read(cx).text().trim().is_empty()
            || tab.pending_attachment.is_some()
            || tab.pending_rect.filter(|r| r.is_meaningful()).is_some()
    }

    fn render_tab_bar(&self, win_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let mode = self.theme_mode;
        let tab_count = self.tabs.len();
        let active_tab = self.active_tab();
        let open_count = active_tab.feedback.iter().filter(|i| !i.resolved).count();
        let copied = self.copied_until.is_some();
        let compact = win_w < 1100.0;
        let is_dark = mode == ThemeMode::Dark;
        let has_error = active_tab.load_error.is_some();
        // Single-primary discipline: step Copy Notes down while drafting or when error Retry leads!
        let drafting = self.draft_ready_to_save(cx);
        let copy_is_primary = open_count > 0 && !drafting && !copied && !has_error;

        let copy_label: SharedString = if copied {
            "Copied".into()
        } else if open_count == 0 {
            if compact {
                "Copy".into()
            } else {
                "Copy Notes".into()
            }
        } else if open_count == 1 {
            "Copy 1 Note".into()
        } else {
            format!("Copy {open_count} Notes").into()
        };

        div()
            .flex()
            .items_center()
            .h(px(38.0))
            .w_full()
            .bg(t.muted)
            .border_b_1()
            .border_color(t.border)
            // Traffic-light pocket + logo and wordmark
            .child(
                div()
                    .flex()
                    .items_center()
                    .h_full()
                    .gap(px(6.0))
                    .pl(px(84.0))
                    .pr_3()
                    .border_r_1()
                    .border_color(t.border)
                    .window_control_area(WindowControlArea::Drag)
                    .child(img(APP_MARK.clone()).size(px(18.0)).flex_shrink_0())
                    .child(
                        div()
                            .text_color(t.subtle_foreground)
                            .text_size(px(TEXT_META))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child("Nitpick"),
                    ),
            )
            // Flush tabs with crisp bottom accent bar (never lost at the window bezel!)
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
                    .group(SharedString::from(format!("tab-grp-{idx}")))
                    .relative()
                    .flex()
                    .items_center()
                    .gap_2()
                    .h_full()
                    .max_w(px(if compact { 165.0 } else { 220.0 }))
                    .px_3()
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
                    .when(is_active, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .right_0()
                                .h(px(2.0))
                                .bg(t.focus_accent),
                        )
                    })
                    .when(self.cmd_held && idx < 9, |el| {
                        el.child(Self::kbd_badge(format!("⌘{}", idx + 1), is_active, &t))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .text_size(px(TEXT_UI))
                            .font_weight(if is_active {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            })
                            .text_color(if is_active {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .child(label),
                    )
                    // Neutral open-note count badge (reserves amber strictly for regions/annotations!)
                    .when(open_notes > 0, |el| {
                        el.child(
                            div()
                                .flex_shrink_0()
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_full()
                                .bg(t.secondary)
                                .text_size(px(TEXT_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.foreground)
                                .child(format!("{open_notes}")),
                        )
                    })
                    .when(can_close, |el| {
                        el.child(
                            div()
                                .id(("close-tab", idx))
                                .flex_shrink_0()
                                .px_1()
                                .rounded_sm()
                                .opacity(if is_active { 0.7 } else { 0.0 })
                                .group_hover(SharedString::from(format!("tab-grp-{idx}")), |s| {
                                    s.opacity(1.0)
                                })
                                .text_size(px(TEXT_UI))
                                .text_color(t.muted_foreground)
                                .hover(|s| s.bg(t.secondary).text_color(t.foreground))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(idx, window, cx);
                                }))
                                .child("×"),
                        )
                    })
            }))
            // Compact "+" new tab icon button with tooltip
            .child(
                div()
                    .id("new-tab-btn")
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_1()
                    .px_2p5()
                    .h_full()
                    .cursor(CursorStyle::PointingHand)
                    .bg(t.muted)
                    .hover(|s| s.bg(t.card_hover))
                    .active(|s| s.opacity(0.75))
                    .border_r_1()
                    .border_color(t.border)
                    .tooltip(build_tooltip("Open video in new tab", Some("⌘T"), mode))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.open_video_dialog(window, cx);
                    }))
                    .child(render_plus_icon(t.muted_foreground))
                    .when(self.cmd_held, |el| {
                        el.child(Self::kbd_badge("⌘T", false, &t))
                    }),
            )
            // Draggable empty titlebar spacer
            .child(
                div()
                    .flex_1()
                    .min_w(px(24.0))
                    .h_full()
                    .window_control_area(WindowControlArea::Drag),
            )
            // Right utility icons (all with tooltips!) + dynamic single primary CTA
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .pr_3()
                    .child(
                        div()
                            .id("theme-toggle-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .h(px(26.0))
                            .px_2()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(t.secondary))
                            .active(|s| s.opacity(0.75))
                            .tooltip(build_tooltip(
                                if is_dark {
                                    "Switch to Light mode"
                                } else {
                                    "Switch to Dark mode"
                                },
                                Some("⌘⇧D"),
                                mode,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                            .child(render_theme_icon(is_dark, t.muted_foreground))
                            .when(self.cmd_held, |el| {
                                el.child(Self::kbd_badge("⌘⇧D", false, &t))
                            }),
                    )
                    // Show '?' in top bar ONLY when sidebar is hidden (avoids duplicate help trigger!)
                    .when(!self.sidebar_visible, |el| {
                        el.child(
                            div()
                                .id("shortcuts-toggle-btn")
                                .flex()
                                .items_center()
                                .justify_center()
                                .h(px(26.0))
                                .min_w(px(26.0))
                                .px_1p5()
                                .rounded_md()
                                .cursor(CursorStyle::PointingHand)
                                .bg(if self.show_shortcuts {
                                    t.secondary
                                } else {
                                    rgba(0x00000000)
                                })
                                .hover(|s| s.bg(t.secondary))
                                .active(|s| s.opacity(0.75))
                                .tooltip(build_tooltip("Keyboard shortcuts", Some("?"), mode))
                                .text_size(px(TEXT_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if self.show_shortcuts {
                                    t.foreground
                                } else {
                                    t.muted_foreground
                                })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.show_speed_menu = false;
                                    this.show_tag_menu = false;
                                    this.show_shortcuts = !this.show_shortcuts;
                                    cx.notify();
                                }))
                                .child("?"),
                        )
                    })
                    .child(
                        div()
                            .id("sidebar-toggle-btn")
                            .flex()
                            .items_center()
                            .justify_center()
                            .gap_1()
                            .h(px(26.0))
                            .px_2()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .bg(if self.sidebar_visible {
                                t.secondary
                            } else {
                                rgba(0x00000000)
                            })
                            .hover(|s| s.bg(t.secondary))
                            .active(|s| s.opacity(0.75))
                            .tooltip(build_tooltip(
                                if self.sidebar_visible {
                                    "Hide inspector"
                                } else {
                                    "Show inspector"
                                },
                                Some("⌘\\"),
                                mode,
                            ))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.sidebar_visible = !this.sidebar_visible;
                                cx.notify();
                            }))
                            .child(render_sidebar_icon(
                                self.sidebar_visible,
                                if self.sidebar_visible {
                                    t.foreground
                                } else {
                                    t.muted_foreground
                                },
                            ))
                            .when(self.cmd_held, |el| {
                                el.child(Self::kbd_badge("⌘\\", self.sidebar_visible, &t))
                            }),
                    )
                    .child(div().h(px(16.0)).w(px(1.0)).mx_1().bg(t.border))
                    .child(
                        div()
                            .id("copy-prompt-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .h(px(26.0))
                            .px_2p5()
                            .rounded_md()
                            .cursor(if open_count > 0 || copied {
                                CursorStyle::PointingHand
                            } else {
                                CursorStyle::Arrow
                            })
                            .bg(if copied {
                                t.success
                            } else if copy_is_primary {
                                t.primary
                            } else {
                                t.secondary
                            })
                            .when(!copy_is_primary && !copied && open_count > 0, |el| {
                                el.border_1().border_color(t.border)
                            })
                            .when(open_count > 0 || copied, |el| {
                                el.hover(|s| {
                                    s.bg(if copied {
                                        t.success
                                    } else if copy_is_primary {
                                        t.primary_hover
                                    } else {
                                        t.secondary_hover
                                    })
                                })
                                .active(|s| s.opacity(0.85))
                            })
                            .when(open_count == 0 && !copied, |el| el.opacity(0.55))
                            .tooltip(build_tooltip("Copy open notes prompt", Some("⌘⇧C"), mode))
                            .text_size(px(TEXT_UI))
                            .font_weight(if copy_is_primary || copied {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if copied {
                                rgb(0xffffff)
                            } else if copy_is_primary {
                                t.primary_foreground
                            } else if open_count > 0 {
                                t.secondary_foreground
                            } else {
                                t.muted_foreground
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.copy_agent_prompt(cx);
                            }))
                            .when(copied, |el| {
                                el.child(render_check_icon(12.0, rgb(0xffffff)))
                            })
                            .child(copy_label)
                            .when(self.cmd_held && !copied && open_count > 0, |el| {
                                el.child(
                                    div()
                                        .px_1()
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(rgba(0x00000024))
                                        .font_family(MONO_FONT)
                                        .text_size(px(TEXT_META))
                                        .line_height(px(12.0))
                                        .child("⌘⇧C"),
                                )
                            }),
                    ),
            )
    }

    /// Transient playback/shuttle HUD (never covers paused or end frames permanently!).
    fn render_play_pause_overlay(&self, _cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let suppressing = self.annotate_mode
            || self.rect_drag.is_some()
            || tab.pending_rect.is_some()
            || tab.active_view_rect.is_some()
            || tab.load_error.is_some();

        let show_transient = self.hud_until.is_some() && !suppressing;

        let tail_opacity = if let Some(until) = self.hud_until {
            let rem = until.saturating_duration_since(Instant::now()).as_secs_f32();
            if rem < 0.22 {
                (rem / 0.22).clamp(0.0, 1.0)
            } else {
                1.0
            }
        } else {
            1.0
        };

        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .when(show_transient, |el| {
                let icon = self.hud_icon;
                let label = self.hud_label.clone().unwrap_or_default();
                let hud_pill = div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_4()
                    .py_2p5()
                    .rounded_full()
                    .bg(t.hud_bg)
                    .border_1()
                    .border_color(t.hud_border)
                    .shadow_lg()
                    .child(
                        div().size(px(18.0)).flex_shrink_0().child(
                            canvas(
                                |_, _, _| {},
                                move |bounds, _, window, _| {
                                    paint_playback_icon(icon, bounds, 0.56, t.hud_fg, window);
                                },
                            )
                            .size_full(),
                        ),
                    )
                    .when(!label.is_empty(), |row| {
                        row.child(
                            div()
                                .text_size(px(TEXT_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.hud_fg)
                                .child(label),
                        )
                    })
                    .with_animation(
                        ("hud-flash", self.hud_seq),
                        Animation::new(self.anim_duration(150)).with_easing(ease_out_quint()),
                        move |pill, delta| {
                            let alpha = (delta * tail_opacity).clamp(0.0, 1.0);
                            pill.opacity(alpha).mt(px((1.0 - delta) * 6.0))
                        },
                    );
                el.child(hud_pill)
            })
    }

    /// Region callout overlay with subtle outside-dimming spotlight + genuinely interactive corner handles.
    fn render_annotation_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let pending_rect = tab.pending_rect;
        let active_view = tab.active_view_rect.clone();
        let stage_bounds_cell = self.stage_bounds.clone();
        let aspect = self.video_aspect();
        let annotate_mode = self.annotate_mode;

        let active_label = active_view.as_ref().map(|(_, lbl)| lbl.clone());
        let active_rect = active_view.as_ref().map(|(r, _)| *r);
        let box_stroke = t.warning;
        let handle_fill = rgb(0xffffff);
        let handle_border = t.warning;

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
                        let spotlight_rect = pending_rect.or(active_rect);

                        // Cinema-clarity spotlight dimmer (55% black) so annotated region pops even on dark footage
                        if let Some(r) = spotlight_rect {
                            let rx = cx0 + r.x * cw;
                            let ry = cy0 + r.y * ch;
                            let rw = (r.w * cw).max(2.0);
                            let rh = (r.h * ch).max(2.0);
                            let dim = rgba(0x0000008c);
                            // Top strip
                            if ry > cy0 {
                                window.paint_quad(fill(
                                    Bounds::new(point(px(cx0), px(cy0)), size(px(cw), px(ry - cy0))),
                                    dim,
                                ));
                            }
                            // Bottom strip
                            let bot_y = ry + rh;
                            if bot_y < cy0 + ch {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(cx0), px(bot_y)),
                                        size(px(cw), px((cy0 + ch - bot_y).max(0.0))),
                                    ),
                                    dim,
                                ));
                            }
                            // Left strip
                            if rx > cx0 {
                                window.paint_quad(fill(
                                    Bounds::new(point(px(cx0), px(ry)), size(px(rx - cx0), px(rh))),
                                    dim,
                                ));
                            }
                            // Right strip
                            let right_x = rx + rw;
                            if right_x < cx0 + cw {
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(right_x), px(ry)),
                                        size(px((cx0 + cw - right_x).max(0.0)), px(rh)),
                                    ),
                                    dim,
                                ));
                            }
                        }

                        let paint_box =
                            |rect: AnnotationRect, show_handles: bool, window: &mut Window| {
                                let rx = cx0 + rect.x * cw;
                                let ry = cy0 + rect.y * ch;
                                let rw = (rect.w * cw).max(2.0);
                                let rh = (rect.h * ch).max(2.0);
                                let border = 2.0f32;
                                // Crisp 4-edge amber frame + subtle inner 1px luminous hairline
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(rw), px(border))),
                                    box_stroke,
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(rx), px(ry + rh - border)),
                                        size(px(rw), px(border)),
                                    ),
                                    box_stroke,
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(point(px(rx), px(ry)), size(px(border), px(rh))),
                                    box_stroke,
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(rx + rw - border), px(ry)),
                                        size(px(border), px(rh)),
                                    ),
                                    box_stroke,
                                ));
                                if rw > 8.0 && rh > 8.0 {
                                    let inner_glow = rgba(0xffffff66);
                                    let irx = rx + border;
                                    let iry = ry + border;
                                    let irw = rw - border * 2.0;
                                    let irh = rh - border * 2.0;
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(irx), px(iry)), size(px(irw), px(1.0))),
                                        inner_glow,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(irx), px(iry + irh - 1.0)),
                                            size(px(irw), px(1.0)),
                                        ),
                                        inner_glow,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(point(px(irx), px(iry)), size(px(1.0), px(irh))),
                                        inner_glow,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(irx + irw - 1.0), px(iry)),
                                            size(px(1.0), px(irh)),
                                        ),
                                        inner_glow,
                                    ));
                                }
                                if show_handles {
                                    // Real interactive resize handles (outer amber + inner white)
                                    let outer = 9.0f32;
                                    let inner = 5.0f32;
                                    for (hx, hy) in [
                                        (rx, ry),
                                        (rx + rw, ry),
                                        (rx, ry + rh),
                                        (rx + rw, ry + rh),
                                    ] {
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(hx - outer * 0.5), px(hy - outer * 0.5)),
                                                size(px(outer), px(outer)),
                                            ),
                                            handle_border,
                                        ));
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(hx - inner * 0.5), px(hy - inner * 0.5)),
                                                size(px(inner), px(inner)),
                                            ),
                                            handle_fill,
                                        ));
                                    }
                                }
                            };

                        if let Some(r) = active_rect {
                            paint_box(r, false, window);
                        }
                        if let Some(r) = pending_rect {
                            paint_box(r, true, window);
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
                                .bg(t.hud_bg)
                                .border_1()
                                .border_color(t.warning)
                                .shadow_md()
                                .text_size(px(TEXT_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.warning_fg)
                                .child("Drag to mark a region · Drag corners to resize · Esc to cancel"),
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
                        .bg(t.hud_bg)
                        .border_1()
                        .border_color(t.warning)
                        .shadow_md()
                        .text_size(px(TEXT_META))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(t.warning_fg)
                        .cursor(CursorStyle::PointingHand)
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.stop_propagation();
                            this.active_tab_mut().active_view_rect = None;
                            cx.notify();
                        }))
                        .child(div().size(px(6.0)).rounded_full().bg(t.warning))
                        .child(format!("Region · {lbl}"))
                        .child(div().text_color(t.muted_foreground).child("×")),
                )
            })
    }

    fn render_timeline_scrubber_with_theme(
        &self,
        t: ShadcnTheme,
        in_dock: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tab = self.active_tab();
        let entries = tab.entries.clone();
        let feedback = tab.feedback.clone();
        let active_note_id = tab.active_note_id();
        let duration = tab.duration.max(0.001);
        let current_time = tab.current_time;
        let selected_range = match (tab.locked_start_sec, tab.locked_end_sec) {
            (Some(st), Some(en)) if en > st + 0.02 => Some((st, en)),
            _ => None,
        };
        let bounds_cell = self.scrubber_bounds.clone();

        let suppress_hover =
            disabled || self.annotate_mode || self.rect_drag.is_some() || self.is_range_selecting;
        let hover_time = if suppress_hover {
            None
        } else {
            self.hover_time_sec
        };
        let hover_entry = hover_time.and_then(|ht| resolve_entry_at(&tab.entries, ht));
        let hover_note_preview = hover_time
            .and_then(|ht| self.note_near_time(ht))
            .map(|n| {
                let ts_lbl = match n.end_sec {
                    Some(en) if en > n.timestamp_sec + 0.05 => format!(
                        "{} – {}",
                        format_timecode(n.timestamp_sec),
                        format_timecode(en)
                    ),
                    _ => format_timecode(n.timestamp_sec),
                };
                (ts_lbl, n.tag.clone(), n.text.clone())
            });
        let has_layout_segments = !entries.is_empty();

        let stored_bounds = self.scrubber_bounds.get();
        let bar_w = f32::from(stored_bounds.size.width).max(600.0);
        let card_w = 264.0f32;
        let hover_card_left = hover_time.map(|ht| {
            let frac = (ht / duration).clamp(0.0, 1.0) as f32;
            let anchor_x = 12.0 + frac * (bar_w - 24.0).max(1.0);
            (anchor_x - card_w * 0.5).clamp(4.0, (bar_w - card_w - 4.0).max(4.0))
        });

        // Compute major labeled ticks (including 00:00) + subtle minor half-ticks
        let tick_step = if duration <= 60.0 {
            15.0
        } else if duration <= 300.0 {
            60.0
        } else if duration <= 900.0 {
            120.0
        } else {
            300.0
        };
        let mut tick_labels: Vec<(f32, String, bool)> = vec![(0.0, "00:00".to_string(), true)];
        let mut minor_fracs: Vec<f32> = Vec::new();
        let mut tt = tick_step;
        while tt < duration - tick_step * 0.22 {
            let half = tt - tick_step * 0.5;
            if half > 0.0 && half < duration {
                minor_fracs.push((half / duration) as f32);
            }
            tick_labels.push(((tt / duration) as f32, format_mmss(tt), false));
            tt += tick_step;
        }
        let last_half = tt - tick_step * 0.5;
        if last_half > 0.0 && last_half < duration - 2.0 {
            minor_fracs.push((last_half / duration) as f32);
        }
        let tick_fracs: Vec<f32> = tick_labels.iter().map(|(f, _, _)| *f).collect();

        let segment_spans: Vec<(f32, f32, gpui::Rgba)> = entries
            .iter()
            .map(|e| {
                (
                    (e.output_start / duration) as f32,
                    (e.output_end / duration) as f32,
                    t.layout_segment_color(&e.layout),
                )
            })
            .collect();

        let rail_color = t.scrubber_rail;
        let played_color = t.scrubber_played;
        let tick_color = t.scrubber_tick;
        let hover_line_color = t.scrubber_hover_line;
        let playhead_fill = t.playhead_fill;
        let playhead_casing = t.playhead_casing;
        let pin_open = t.warning;
        let pin_selected = t.focus_accent;
        let pin_done = t.subtle_foreground;
        let range_fill = t.warning_soft;
        let is_light = t.mode == ThemeMode::Light;

        div()
            .relative()
            .w_full()
            .when(disabled, |el| el.opacity(0.35))
            // Hover frame preview card wrapped in deferred() so it ALWAYS floats cleanly above video stage!
            .when_some(hover_time.zip(hover_card_left), |el, (ht, left_px)| {
                let preview_card = div()
                    .w(px(card_w))
                    .p_1p5()
                    .rounded_lg()
                    .bg(t.popover)
                    .border_1()
                    .border_color(t.border)
                    .shadow_xl()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(
                        div()
                            .w_full()
                            .h(px(130.0))
                            .rounded_md()
                            .overflow_hidden()
                            .bg(t.stage_bg)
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
                                            .font_family(MONO_FONT)
                                            .text_size(px(TEXT_META))
                                            .text_color(t.muted_foreground)
                                            .child(format_timecode(ht))
                                            .into_any_element()
                                    }
                                }
                                #[cfg(not(target_os = "macos"))]
                                {
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(TEXT_META))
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
                                    .font_family(MONO_FONT)
                                    .text_size(px(TEXT_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.foreground)
                                    .child(format_timecode(ht)),
                            )
                            .when_some(hover_entry, |row, (entry, _)| {
                                let dot = t.layout_dot_color(&entry.layout);
                                let lay = human_layout_label(&entry.layout, &entry.kind);
                                let clip = human_clip_label(&entry.id);
                                let lbl = if clip.is_empty() {
                                    lay
                                } else {
                                    format!("{clip} · {lay}")
                                };
                                row.child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .text_size(px(TEXT_META))
                                        .text_color(t.muted_foreground)
                                        .child(div().size(px(6.0)).rounded_full().bg(dot))
                                        .child(lbl),
                                )
                            }),
                    )
                    // If hovering near a note pin, show exact range/time + up to 2 wrapped lines of feedback!
                    .when_some(hover_note_preview, |card, (nts, ntag, ntext)| {
                        let (tbg, tfg) = t.tag_badge_colors(&ntag);
                        let snippet: String = ntext
                            .split_whitespace()
                            .collect::<Vec<_>>()
                            .join(" ");
                        let max_c = 84usize;
                        let short = if snippet.chars().count() > max_c {
                            let mut acc = String::new();
                            for w in snippet.split_whitespace() {
                                let nl = if acc.is_empty() {
                                    w.chars().count()
                                } else {
                                    acc.chars().count() + 1 + w.chars().count()
                                };
                                if nl > max_c && !acc.is_empty() {
                                    break;
                                }
                                if !acc.is_empty() {
                                    acc.push(' ');
                                }
                                acc.push_str(w);
                            }
                            format!("{acc}…")
                        } else {
                            snippet
                        };
                        card.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .px_1()
                                .pt_1p5()
                                .border_t_1()
                                .border_color(t.border_subtle)
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .px_1p5()
                                                .py(px(0.5))
                                                .rounded_sm()
                                                .bg(tbg)
                                                .text_size(px(TEXT_META))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(tfg)
                                                .child(ntag),
                                        )
                                        .child(
                                            div()
                                                .font_family(MONO_FONT)
                                                .text_size(px(TEXT_META))
                                                .text_color(t.subtle_foreground)
                                                .child(nts),
                                        ),
                                )
                                .child(
                                    div()
                                        .w_full()
                                        .text_size(px(TEXT_META))
                                        .line_height(px(15.0))
                                        .text_color(t.foreground)
                                        .child(short),
                                ),
                        )
                    })
                    // Whisper-quiet editorial layout key right inside hover preview (zero static clutter!)
                    .when(has_layout_segments, |card| {
                        let key_dot = |col: gpui::Rgba, name: &'static str| {
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .child(div().size(px(5.0)).rounded_full().bg(col))
                                .child(name)
                        };
                        card.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .px_1()
                                .pt_1()
                                .border_t_1()
                                .border_color(t.border_subtle)
                                .text_size(px(TEXT_META))
                                .text_color(t.subtle_foreground)
                                .child(key_dot(t.layout_dot_color("talking_head"), "Cam"))
                                .child(key_dot(t.layout_dot_color("pip"), "PiP"))
                                .child(key_dot(t.layout_dot_color("screen_only"), "Screen")),
                        )
                    })
                    .with_animation(
                        ("hover-preview", self.hover_preview_seq),
                        Animation::new(self.anim_duration(120)).with_easing(ease_out_quint()),
                        |card, delta| card.opacity(delta).mb(px((1.0 - delta) * -4.0)),
                    );

                el.child(deferred(
                    div()
                        .absolute()
                        .bottom(px(64.0))
                        .left(px(left_px))
                        .child(preview_card),
                ))
            })
            .child(
                div()
                    .id("timeline-scrubber")
                    .relative()
                    .w_full()
                    .h(px(56.0))
                    .when(!in_dock, |el| {
                        el.rounded_lg()
                            .bg(t.card)
                            .border_1()
                            .border_color(if self.is_range_selecting || selected_range.is_some() {
                                t.warning
                            } else {
                                t.border
                            })
                            .when(is_light, |e| e.shadow_xs())
                    })
                    .cursor(if disabled {
                        CursorStyle::Arrow
                    } else {
                        CursorStyle::PointingHand
                    })
                    // Pixel-aligned ruler labels inside exact track bounds (left=12..right=12)
                    .child(
                        div()
                            .absolute()
                            .top(px(3.0))
                            .left(px(12.0))
                            .right(px(12.0))
                            .h(px(14.0))
                            .children(tick_labels.into_iter().map(|(frac, lbl, is_zero)| {
                                div()
                                    .absolute()
                                    .top_0()
                                    .left(relative(frac.clamp(0.0, 0.98)))
                                    .when(!is_zero, |d| d.ml(px(-16.0)))
                                    .font_family(MONO_FONT)
                                    .text_size(px(TEXT_META))
                                    .line_height(px(12.0))
                                    .text_color(t.subtle_foreground)
                                    .child(lbl)
                            })),
                    )
                    .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                        if disabled {
                            return;
                        }
                        if *hovered {
                            this.scrubber_entered = true;
                        } else if this.scrubber_entered
                            && !this.is_scrubbing
                            && !this.is_range_selecting
                        {
                            this.scrubber_entered = false;
                            if this.hover_time_sec.is_some() {
                                this.hover_time_sec = None;
                                cx.notify();
                            }
                        }
                    }))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            if disabled {
                                return;
                            }
                            this.close_popovers();
                            this.last_pointer_move = Instant::now();
                            if ev.modifiers.shift {
                                this.active_tab_mut().pause();
                                if let Some(anchor) = this.time_at_mouse_x(ev.position.x) {
                                    this.is_range_selecting = true;
                                    this.is_scrubbing = false;
                                    this.hover_time_sec = None;
                                    this.range_anchor_sec = Some(anchor);
                                    let tab = this.active_tab_mut();
                                    tab.locked_start_sec = Some(anchor);
                                    tab.locked_end_sec = Some(anchor);
                                    this.seek_to(anchor, cx);
                                }
                            } else if let Some(hit_note_id) = this.note_pin_hit_at_x(ev.position.x) {
                                window.focus(&this.focus_handle);
                                this.select_note(hit_note_id, cx);
                            } else {
                                if let Some(ht) = this.time_at_mouse_x(ev.position.x) {
                                    if this.hover_time_sec.is_none() {
                                        this.hover_preview_seq =
                                            this.hover_preview_seq.wrapping_add(1);
                                    }
                                    this.hover_time_sec = Some(ht);
                                    if let Some(p) = &this.active_tab().player {
                                        p.request_preview(ht);
                                    }
                                }
                                this.is_scrubbing = true;
                                this.resume_after_scrub = this.active_tab().is_playing;
                                this.is_range_selecting = false;
                                this.range_anchor_sec = None;
                                this.active_tab_mut().selected_feedback_id = None;
                                window.focus(&this.focus_handle);
                                this.seek_from_mouse_x(ev.position.x, cx);
                            }
                        }),
                    )
                    .on_mouse_move(cx.listener(move |this, ev: &MouseMoveEvent, _, cx| {
                        if disabled {
                            return;
                        }
                        this.last_pointer_move = Instant::now();
                        this.scrubber_entered = true;
                        if !this.annotate_mode && this.rect_drag.is_none() && !this.is_range_selecting
                        {
                            if let Some(ht) = this.time_at_mouse_x(ev.position.x) {
                                if this.hover_time_sec.is_none() {
                                    this.hover_preview_seq =
                                        this.hover_preview_seq.wrapping_add(1);
                                }
                                this.hover_time_sec = Some(ht);
                                if let Some(p) = &this.active_tab().player {
                                    p.request_preview(ht);
                                }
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
                                let ox = f32::from(bounds.origin.x);
                                let oy = f32::from(bounds.origin.y);
                                let bh = f32::from(bounds.size.height);
                                let track_x = ox + 12.0;
                                let track_w = (f32::from(bounds.size.width) - 24.0).max(1.0);

                                // Major + minor vertical tick hairlines below timecode labels
                                for frac in &tick_fracs {
                                    let tx = track_x + frac.clamp(0.0, 1.0) * track_w;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(tx), px(oy + 16.0)),
                                            size(px(1.0), px(6.0)),
                                        ),
                                        tick_color,
                                    ));
                                }
                                for frac in &minor_fracs {
                                    let tx = track_x + frac.clamp(0.0, 1.0) * track_w;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(tx), px(oy + 18.0)),
                                            size(px(1.0), px(3.0)),
                                        ),
                                        tick_color,
                                    ));
                                }

                                // Heavier 10px main progress rail for easier visual tracking & scrubbing
                                let bar_y = oy + 28.0;
                                let bar_h = 10.0;
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(track_x), px(bar_y)),
                                        size(px(track_w), px(bar_h)),
                                    ),
                                    rail_color,
                                ));

                                // Played progress bar
                                let play_frac = (current_time / duration).clamp(0.0, 1.0) as f32;
                                let play_x = track_x + play_frac * track_w;
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(track_x), px(bar_y)),
                                        size(px((play_x - track_x).max(0.0)), px(bar_h)),
                                    ),
                                    played_color,
                                ));

                                // Boosted 6px editorial layout strip directly beneath the progress rail
                                if !segment_spans.is_empty() {
                                    let seg_y = bar_y + bar_h + 3.0;
                                    let seg_h = 6.0;
                                    for (s_start, s_end, seg_col) in &segment_spans {
                                        let x0 = track_x + s_start.clamp(0.0, 1.0) * track_w;
                                        let x1 = track_x + s_end.clamp(0.0, 1.0) * track_w;
                                        let w = (x1 - x0 - 0.8).max(1.0);
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(x0), px(seg_y)),
                                                size(px(w), px(seg_h)),
                                            ),
                                            *seg_col,
                                        ));
                                    }
                                }

                                // Active draft range selection band
                                if let Some((st, en)) = selected_range {
                                    let rx0 =
                                        track_x + ((st / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let rx1 =
                                        track_x + ((en / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    let rw = (rx1 - rx0).max(2.0);
                                    let full_y = oy + 18.0;
                                    let full_h = bh - 24.0;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(rx0), px(full_y)),
                                            size(px(rw), px(full_h)),
                                        ),
                                        range_fill,
                                    ));
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(rx0), px(full_y)),
                                            size(px(2.0), px(full_h)),
                                        ),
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

                                // Dedicated marker lane (y: 17..26): distinct range brackets vs point pins!
                                for fb in &feedback {
                                    let fx = track_x
                                        + ((fb.timestamp_sec / duration) as f32).clamp(0.0, 1.0)
                                            * track_w;
                                    let is_selected = active_note_id == Some(fb.id);
                                    let pin_color = if is_selected {
                                        pin_selected
                                    } else if fb.resolved {
                                        pin_done
                                    } else {
                                        pin_open
                                    };

                                    let is_range = matches!(fb.end_sec, Some(en) if en > fb.timestamp_sec + 0.05);
                                    if let Some(en) = fb.end_sec.filter(|_| is_range) {
                                        let fx1 = track_x
                                            + ((en / duration) as f32).clamp(0.0, 1.0) * track_w;
                                        let span_w = (fx1 - fx).max(12.0);
                                        // Subtle span tint right on the progress rail so ranges are unmistakable
                                        if !fb.resolved {
                                            window.paint_quad(fill(
                                                Bounds::new(
                                                    point(px(fx), px(bar_y)),
                                                    size(px(span_w), px(bar_h)),
                                                ),
                                                if is_selected {
                                                    t.focus_accent_soft
                                                } else {
                                                    range_fill
                                                },
                                            ));
                                        }
                                        // Range bracket band + crisp left/right end caps
                                        let band_y = oy + 20.0;
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(fx), px(band_y)),
                                                size(px(span_w), px(4.0)),
                                            ),
                                            pin_color,
                                        ));
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(fx), px(band_y - 2.0)),
                                                size(px(2.0), px(8.0)),
                                            ),
                                            pin_color,
                                        ));
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(fx + span_w - 2.0), px(band_y - 2.0)),
                                                size(px(2.0), px(8.0)),
                                            ),
                                            pin_color,
                                        ));
                                    } else {
                                        // Point pin: crisp centered dot + stem down to rail
                                        let head = if is_selected {
                                            8.0
                                        } else if fb.resolved {
                                            5.0
                                        } else {
                                            7.0
                                        };
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(fx - head * 0.5), px(oy + 22.0 - head * 0.5)),
                                                size(px(head), px(head)),
                                            ),
                                            pin_color,
                                        ));
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(fx - 0.75), px(oy + 22.0 + head * 0.5)),
                                                size(px(1.5), px(bar_y + bar_h - (oy + 22.0 + head * 0.5))),
                                            ),
                                            pin_color,
                                        ));
                                    }
                                }

                                // Hover hairline
                                if let Some(ht) = hover_time {
                                    let hx = track_x
                                        + ((ht / duration) as f32).clamp(0.0, 1.0) * track_w;
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(px(hx - 0.5), px(oy + 17.0)),
                                            size(px(1.0), px(bh - 23.0)),
                                        ),
                                        hover_line_color,
                                    ));
                                }

                                // High-contrast playhead with subtle casing (never blends into progress rail!)
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(play_x - 2.0), px(bar_y - 2.0)),
                                        size(px(4.0), px(bar_h + 13.0)),
                                    ),
                                    playhead_casing,
                                ));
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(play_x - 1.0), px(bar_y - 2.0)),
                                        size(px(2.0), px(bar_h + 13.0)),
                                    ),
                                    playhead_fill,
                                ));
                                // Tactile bottom diamond/cap indicator below track (de-collided from top pins!)
                                window.paint_quad(fill(
                                    Bounds::new(
                                        point(px(play_x - 3.5), px(bar_y + bar_h + 10.0)),
                                        size(px(7.0), px(3.5)),
                                    ),
                                    playhead_fill,
                                ));
                            },
                        )
                        .size_full(),
                    ),
            )
    }

    fn render_transport_bar_with_theme(
        &self,
        t: ShadcnTheme,
        win_w: f32,
        in_dock: bool,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = t.mode;
        let tab = self.active_tab();
        let rate = tab.player.as_ref().map(|p| p.rate()).unwrap_or(1.0);
        let compact = win_w < 1120.0;
        let ultra_compact = win_w < 1020.0;

        let (btn_icon, btn_label) = if tab.is_playing {
            (HudIcon::Pause, "Pause")
        } else if tab.is_at_end {
            (HudIcon::Replay, "Replay")
        } else {
            (HudIcon::Play, "Play")
        };

        let seg_step_btn = |id: &'static str,
                            label: &'static str,
                            tip: &'static str,
                            sc: Option<&'static str>,
                            delta: f64,
                            with_left_border: bool,
                            cx: &mut Context<Self>| {
            div()
                .id(id)
                .px_2()
                .h(px(28.0))
                .flex()
                .items_center()
                .justify_center()
                .when(with_left_border, |el| el.border_l_1().border_color(t.border))
                .when(!disabled, |el| {
                    el.hover(|s| s.bg(t.card_hover).text_color(t.foreground))
                        .active(|s| s.opacity(0.72))
                })
                .tooltip(build_tooltip(tip, sc, mode))
                .font_family(MONO_FONT)
                .text_size(px(TEXT_META))
                .text_color(t.muted_foreground)
                .cursor(if disabled {
                    CursorStyle::Arrow
                } else {
                    CursorStyle::PointingHand
                })
                .on_click(cx.listener(move |this, _, _, cx| this.seek_by(delta, cx)))
                .child(label)
        };

        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_3()
            .w_full()
            .when(disabled, |el| el.opacity(0.35))
            // Left: Play/Pause + Authoritative Tabular Timecode + Compact Segmented Stepper
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        div()
                            .id("play-pause-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .h(px(30.0))
                            .px(px(if ultra_compact && !in_dock { 9.0 } else { 11.0 }))
                            .rounded_md()
                            .bg(t.secondary)
                            .when(!disabled, |el| {
                                el.hover(|s| s.bg(t.secondary_hover))
                                    .active(|s| s.opacity(0.8))
                            })
                            .border_1()
                            .border_color(t.border)
                            .tooltip(build_tooltip("Play / Pause", Some("Space"), mode))
                            .text_size(px(TEXT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.secondary_foreground)
                            .cursor(if disabled {
                                CursorStyle::Arrow
                            } else {
                                CursorStyle::PointingHand
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
                            .child(render_playback_icon(
                                btn_icon,
                                12.0,
                                0.34,
                                t.secondary_foreground,
                            ))
                            .when(!ultra_compact || in_dock, |el| el.child(btn_label)),
                    )
                    // Authoritative tabular timecode (matched 0.1s precision)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_UI))
                            .child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.foreground)
                                    .child(format_timecode(tab.current_time)),
                            )
                            .child(div().text_color(t.subtle_foreground).child("/"))
                            .child(
                                div()
                                    .text_color(t.muted_foreground)
                                    .child(format_timecode(tab.duration)),
                            ),
                    )
                    // Unified segmented stepper (-5s | -1f | +1f | +5s)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .overflow_hidden()
                            .bg(t.card)
                            .border_1()
                            .border_color(t.border)
                            .when(!ultra_compact || in_dock, |el| {
                                el.child(seg_step_btn(
                                    "back-5s",
                                    "-5s",
                                    "Jump back 5 seconds",
                                    None,
                                    -5.0,
                                    false,
                                    cx,
                                ))
                            })
                            .child(seg_step_btn(
                                "back-1f",
                                "-1f",
                                "Previous frame",
                                Some(","),
                                -1.0 / 30.0,
                                !ultra_compact || in_dock,
                                cx,
                            ))
                            .child(seg_step_btn(
                                "fwd-1f",
                                "+1f",
                                "Next frame",
                                Some("."),
                                1.0 / 30.0,
                                true,
                                cx,
                            ))
                            .when(!ultra_compact || in_dock, |el| {
                                el.child(seg_step_btn(
                                    "fwd-5s",
                                    "+5s",
                                    "Jump forward 5 seconds",
                                    None,
                                    5.0,
                                    true,
                                    cx,
                                ))
                            }),
                    ),
            )
            // Right: Optional Fullscreen "+ Note" + Speed Popover + One Full Screen Toggle
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .when(in_dock, |el| {
                        el.child(
                            div()
                                .id("dock-add-note-btn")
                                .flex()
                                .items_center()
                                .gap_1()
                                .h(px(30.0))
                                .px_2p5()
                                .rounded_md()
                                .bg(t.card)
                                .hover(|s| s.bg(t.card_hover))
                                .active(|s| s.opacity(0.8))
                                .border_1()
                                .border_color(t.border)
                                .tooltip(build_tooltip("Add note at playhead", Some("C"), mode))
                                .text_size(px(TEXT_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.foreground)
                                .cursor(CursorStyle::PointingHand)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.begin_comment(window, cx);
                                }))
                                .child(render_plus_icon(t.muted_foreground))
                                .child("Note"),
                        )
                    })
                    .child(
                        div()
                            .relative()
                            .child(
                                div()
                                    .id("speed-popover-trigger")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(30.0))
                                    .px_2p5()
                                    .rounded_md()
                                    .bg(if self.show_speed_menu {
                                        t.secondary
                                    } else {
                                        t.card
                                    })
                                    .when(!disabled, |el| {
                                        el.hover(|s| s.bg(t.card_hover))
                                            .active(|s| s.opacity(0.8))
                                    })
                                    .border_1()
                                    .border_color(if self.show_speed_menu {
                                        t.focus_accent
                                    } else {
                                        t.border
                                    })
                                    .tooltip(build_tooltip("Playback speed", Some("- / ="), mode))
                                    .font_family(MONO_FONT)
                                    .text_size(px(TEXT_UI))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.foreground)
                                    .cursor(if disabled {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if disabled {
                                            return;
                                        }
                                        this.show_tag_menu = false;
                                        this.show_shortcuts = false;
                                        this.show_speed_menu = !this.show_speed_menu;
                                        cx.notify();
                                    }))
                                    .child(format!("{rate}×"))
                                    .child(render_chevron_icon(true, t.muted_foreground)),
                            )
                            .when(self.show_speed_menu && !disabled, |el| {
                                el.child(deferred(
                                    div()
                                        .absolute()
                                        .bottom(px(36.0))
                                        .right_0()
                                        .w(px(96.0))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .p_1()
                                        .rounded_lg()
                                        .bg(t.popover)
                                        .border_1()
                                        .border_color(t.border)
                                        .shadow_xl()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .children(SPEEDS.iter().enumerate().map(|(idx, &sp)| {
                                            let active = (rate - sp).abs() < 0.05;
                                            div()
                                                .id(("speed-opt", idx))
                                                .flex()
                                                .items_center()
                                                .justify_between()
                                                .px_2()
                                                .py_1()
                                                .rounded_sm()
                                                .bg(if active {
                                                    t.secondary
                                                } else {
                                                    rgba(0x00000000)
                                                })
                                                .hover(|s| s.bg(t.card_hover))
                                                .font_family(MONO_FONT)
                                                .text_size(px(TEXT_UI))
                                                .text_color(if active {
                                                    t.foreground
                                                } else {
                                                    t.muted_foreground
                                                })
                                                .cursor(CursorStyle::PointingHand)
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if let Some(p) =
                                                        &mut this.active_tab_mut().player
                                                    {
                                                        p.set_rate(sp);
                                                    }
                                                    this.show_speed_menu = false;
                                                    this.flash_hud(
                                                        this.active_tab_hud_icon(),
                                                        format!("Speed {sp}×"),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(format!("{sp}×"))
                                                .when(active, |row| {
                                                    row.child(render_check_icon(
                                                        11.0,
                                                        t.focus_accent,
                                                    ))
                                                })
                                        }))
                                        .with_animation(
                                            "speed-menu-anim",
                                            Animation::new(self.anim_duration(120))
                                                .with_easing(ease_out_quint()),
                                            |menu, d| menu.opacity(d),
                                        ),
                                ))
                            }),
                    )
                    .child(
                        div()
                            .id("fullscreen-toggle-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .h(px(30.0))
                            .px(px(if compact && !self.video_fullscreen {
                                8.0
                            } else {
                                10.0
                            }))
                            .rounded_md()
                            .bg(t.card)
                            .hover(|s| s.bg(t.card_hover))
                            .active(|s| s.opacity(0.8))
                            .border_1()
                            .border_color(t.border)
                            .tooltip(build_tooltip(
                                if self.video_fullscreen {
                                    "Exit Full Screen"
                                } else {
                                    "Full Screen"
                                },
                                Some("F"),
                                mode,
                            ))
                            .text_size(px(TEXT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.foreground)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_full_screen(window, cx);
                            }))
                            .child(render_fullscreen_icon(self.video_fullscreen, t.foreground))
                            .when(!compact || self.video_fullscreen, |el| {
                                el.child(if self.video_fullscreen {
                                    "Exit"
                                } else {
                                    "Full Screen"
                                })
                            })
                            .when(self.cmd_held, |el| {
                                el.child(Self::kbd_badge("F", false, &t))
                            }),
                    ),
            )
    }

    /// Zero-layout-shift 2-row composer with disabled error state, calm neutral default tag, and inline media chips.
    fn render_composer(
        &self,
        win_w: f32,
        disabled: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let t = self.theme();
        let mode = self.theme_mode;
        let is_light = mode == ThemeMode::Light;
        let tab = self.active_tab();
        let compact = win_w < 1080.0;
        let start_ts = tab.locked_start_sec.unwrap_or(tab.current_time);
        let has_range = matches!(tab.locked_end_sec, Some(en) if en > start_ts + 0.05);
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
        let can_save = !disabled && self.draft_ready_to_save(cx);
        let current_tag = FEEDBACK_TAGS[self.selected_tag_idx];
        let (tag_bg, tag_fg) = t.tag_badge_colors(current_tag);
        let tag_tinted = self.tag_selected_explicitly;

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2p5()
            .rounded_lg()
            .bg(t.card)
            .border_1()
            .border_color(t.border)
            .when(is_light, |el| el.shadow_xs())
            .when(disabled, |el| el.opacity(0.35))
            // Row 1: Anchor + Compact Tools + Inline Media Chips + Category Dropdown
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_2()
                    .w_full()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .flex_wrap()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if has_range {
                                        t.warning_soft
                                    } else {
                                        t.secondary
                                    })
                                    .border_1()
                                    .border_color(if has_range { t.warning } else { t.border })
                                    .font_family(MONO_FONT)
                                    .text_size(px(TEXT_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if has_range {
                                        t.warning_fg
                                    } else {
                                        t.foreground
                                    })
                                    .child(range_label)
                                    .when(has_locked, |el| {
                                        el.child(
                                            div()
                                                .id("clear-range-btn")
                                                .ml_0p5()
                                                .px_0p5()
                                                .rounded_sm()
                                                .cursor(CursorStyle::PointingHand)
                                                .hover(|s| s.bg(t.card_hover))
                                                .text_color(t.muted_foreground)
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let tab = this.active_tab_mut();
                                                    tab.locked_start_sec = None;
                                                    tab.locked_end_sec = None;
                                                    cx.notify();
                                                }))
                                                .child("×"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .h(px(24.0))
                                    .rounded_md()
                                    .overflow_hidden()
                                    .bg(t.background)
                                    .border_1()
                                    .border_color(t.border)
                                    .child(
                                        div()
                                            .id("lock-in-btn")
                                            .h_full()
                                            .px_2()
                                            .flex()
                                            .items_center()
                                            .when(!disabled, |el| {
                                                el.hover(|s| s.bg(t.card_hover).text_color(t.foreground))
                                            })
                                            .tooltip(build_tooltip("Set range start", Some("I"), mode))
                                            .text_size(px(TEXT_META))
                                            .text_color(t.muted_foreground)
                                            .cursor(if disabled {
                                                CursorStyle::Arrow
                                            } else {
                                                CursorStyle::PointingHand
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if disabled {
                                                    return;
                                                }
                                                let tab = this.active_tab_mut();
                                                tab.locked_start_sec = Some(tab.current_time);
                                                cx.notify();
                                            }))
                                            .child("In"),
                                    )
                                    .child(
                                        div()
                                            .id("lock-out-btn")
                                            .h_full()
                                            .px_2()
                                            .flex()
                                            .items_center()
                                            .border_l_1()
                                            .border_color(t.border)
                                            .when(!disabled, |el| {
                                                el.hover(|s| s.bg(t.card_hover).text_color(t.foreground))
                                            })
                                            .tooltip(build_tooltip("Set range end", Some("O"), mode))
                                            .text_size(px(TEXT_META))
                                            .text_color(t.muted_foreground)
                                            .cursor(if disabled {
                                                CursorStyle::Arrow
                                            } else {
                                                CursorStyle::PointingHand
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                if disabled {
                                                    return;
                                                }
                                                let tab = this.active_tab_mut();
                                                if tab.locked_start_sec.is_none() {
                                                    tab.locked_start_sec =
                                                        Some((tab.current_time - 2.0).max(0.0));
                                                }
                                                tab.locked_end_sec = Some(tab.current_time);
                                                cx.notify();
                                            }))
                                            .child("Out"),
                                    ),
                            )
                            // Inline Region / Box button
                            .child(if pending_rect.is_some() {
                                div()
                                    .id("pending-rect-chip")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_md()
                                    .bg(t.warning_soft)
                                    .border_1()
                                    .border_color(t.warning)
                                    .text_size(px(TEXT_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(t.warning_fg)
                                    .child(render_box_icon(t.warning_fg))
                                    .child(if compact { "Region" } else { "Region attached" })
                                    .child(
                                        div()
                                            .id("clear-pending-rect")
                                            .px_0p5()
                                            .rounded_sm()
                                            .cursor(CursorStyle::PointingHand)
                                            .hover(|s| s.bg(t.card_hover))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_tab_mut().pending_rect = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id("annotate-box-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if self.annotate_mode {
                                        t.warning_soft
                                    } else {
                                        t.background
                                    })
                                    .when(!disabled, |el| el.hover(|s| s.bg(t.card_hover)))
                                    .border_1()
                                    .border_color(if self.annotate_mode {
                                        t.warning
                                    } else {
                                        t.border
                                    })
                                    .tooltip(build_tooltip(
                                        "Draw callout region on video",
                                        Some("A"),
                                        mode,
                                    ))
                                    .text_size(px(TEXT_META))
                                    .text_color(if self.annotate_mode {
                                        t.warning_fg
                                    } else {
                                        t.muted_foreground
                                    })
                                    .cursor(if disabled {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if disabled {
                                            return;
                                        }
                                        this.toggle_annotate_mode(cx);
                                    }))
                                    .child(render_box_icon(if self.annotate_mode {
                                        t.warning_fg
                                    } else {
                                        t.muted_foreground
                                    }))
                                    .child(if self.annotate_mode {
                                        "Drawing…"
                                    } else {
                                        "Region"
                                    })
                                    .when(self.cmd_held, |el| {
                                        el.child(Self::kbd_badge("A", self.annotate_mode, &t))
                                    })
                                    .into_any_element()
                            })
                            // Inline Image attach button
                            .child(if let Some(att_path) = pending_att.clone() {
                                let fname = att_path
                                    .file_name()
                                    .and_then(|n| n.to_str())
                                    .unwrap_or("image.png")
                                    .to_string();
                                div()
                                    .id("pending-att-chip")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(24.0))
                                    .pl_1()
                                    .pr_1p5()
                                    .rounded_md()
                                    .bg(t.secondary)
                                    .border_1()
                                    .border_color(t.border)
                                    .child(
                                        img(att_path)
                                            .w(px(26.0))
                                            .h(px(16.0))
                                            .rounded_sm()
                                            .object_fit(ObjectFit::Cover),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(110.0))
                                            .overflow_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .text_size(px(TEXT_META))
                                            .text_color(t.foreground)
                                            .child(fname),
                                    )
                                    .child(
                                        div()
                                            .id("clear-pending-att")
                                            .px_0p5()
                                            .rounded_sm()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_color(t.muted_foreground)
                                            .hover(|s| s.bg(t.card_hover).text_color(t.foreground))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.active_tab_mut().pending_attachment = None;
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                    .into_any_element()
                            } else {
                                div()
                                    .id("attach-image-btn")
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_md()
                                    .bg(t.background)
                                    .when(!disabled, |el| el.hover(|s| s.bg(t.card_hover)))
                                    .border_1()
                                    .border_color(t.border)
                                    .tooltip(build_tooltip(
                                        "Attach image or paste screenshot",
                                        Some("⌘V"),
                                        mode,
                                    ))
                                    .text_size(px(TEXT_META))
                                    .text_color(t.muted_foreground)
                                    .cursor(if disabled {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if disabled {
                                            return;
                                        }
                                        this.attach_image_dialog(window, cx);
                                    }))
                                    .child(render_image_icon(t.muted_foreground))
                                    .child("Image")
                                    .when(self.cmd_held, |el| {
                                        el.child(Self::kbd_badge("⌘V", false, &t))
                                    })
                                    .into_any_element()
                            }),
                    )
                    // Right: Calm neutral Category Picker at rest; tints only when explicitly chosen!
                    .child(
                        div()
                            .relative()
                            .flex_shrink_0()
                            .child(
                                div()
                                    .id("tag-picker-trigger")
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .h(px(24.0))
                                    .px_2()
                                    .rounded_md()
                                    .bg(if tag_tinted { tag_bg } else { t.background })
                                    .when(!disabled, |el| {
                                        el.hover(|s| {
                                            if tag_tinted {
                                                s.opacity(0.9)
                                            } else {
                                                s.bg(t.card_hover)
                                            }
                                        })
                                    })
                                    .border_1()
                                    .border_color(if self.show_tag_menu {
                                        t.focus_accent
                                    } else if tag_tinted {
                                        t.border_subtle
                                    } else {
                                        t.border
                                    })
                                    .tooltip(build_tooltip("Note category", None, mode))
                                    .text_size(px(TEXT_META))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if tag_tinted { tag_fg } else { t.foreground })
                                    .cursor(if disabled {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if disabled {
                                            return;
                                        }
                                        this.show_speed_menu = false;
                                        this.show_shortcuts = false;
                                        this.show_tag_menu = !this.show_tag_menu;
                                        cx.notify();
                                    }))
                                    .child(div().size(px(6.0)).rounded_full().bg(tag_fg))
                                    .child(current_tag)
                                    .child(render_chevron_icon(
                                        true,
                                        if tag_tinted { tag_fg } else { t.muted_foreground },
                                    )),
                            )
                            .when(self.show_tag_menu && !disabled, |el| {
                                el.child(deferred(
                                    div()
                                        .absolute()
                                        .bottom(px(30.0))
                                        .right_0()
                                        .w(px(152.0))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation();
                                        })
                                        .p_1()
                                        .rounded_lg()
                                        .bg(t.popover)
                                        .border_1()
                                        .border_color(t.border)
                                        .shadow_xl()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .children(FEEDBACK_TAGS.iter().enumerate().map(
                                            |(idx, &tag)| {
                                                let selected = idx == self.selected_tag_idx;
                                                let (_, dot_col) = t.tag_badge_colors(tag);
                                                div()
                                                    .id(("tag-opt", idx))
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .px_2()
                                                    .py_1()
                                                    .rounded_sm()
                                                    .bg(if selected {
                                                        t.secondary
                                                    } else {
                                                        rgba(0x00000000)
                                                    })
                                                    .hover(|s| s.bg(t.card_hover))
                                                    .text_size(px(TEXT_UI))
                                                    .font_weight(if selected {
                                                        FontWeight::MEDIUM
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(if selected {
                                                        t.foreground
                                                    } else {
                                                        t.muted_foreground
                                                    })
                                                    .cursor(CursorStyle::PointingHand)
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            this.selected_tag_idx = idx;
                                                            this.tag_selected_explicitly = true;
                                                            this.show_tag_menu = false;
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .flex()
                                                            .items_center()
                                                            .gap_2()
                                                            .child(
                                                                div()
                                                                    .size(px(6.0))
                                                                    .rounded_full()
                                                                    .bg(dot_col),
                                                            )
                                                            .child(tag),
                                                    )
                                                    .when(selected, |row| {
                                                        row.child(render_check_icon(
                                                            11.0,
                                                            t.focus_accent,
                                                        ))
                                                    })
                                            },
                                        ))
                                        .with_animation(
                                            "tag-menu-anim",
                                            Animation::new(self.anim_duration(120))
                                                .with_easing(ease_out_quint()),
                                            |menu, d| menu.opacity(d),
                                        ),
                                ))
                            }),
                    ),
            )
            // Row 2: Clean Input + Context-Aware Save Button (intentional subtle border when idle)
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
                            .h(px(36.0))
                            .px_4()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_md()
                            .bg(if can_save { t.primary } else { t.background })
                            .border_1()
                            .border_color(if can_save { t.primary } else { t.border })
                            .when(can_save, |el| {
                                el.hover(|s| s.bg(t.primary_hover))
                                    .active(|s| s.opacity(0.85))
                            })
                            .tooltip(build_tooltip("Save note", Some("Enter"), mode))
                            .text_size(px(TEXT_UI))
                            .font_weight(if can_save {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if can_save {
                                t.primary_foreground
                            } else {
                                t.subtle_foreground
                            })
                            .cursor(if can_save {
                                CursorStyle::PointingHand
                            } else {
                                CursorStyle::Arrow
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if disabled {
                                    return;
                                }
                                this.save_current_comment(window, cx);
                            }))
                            .child("Save"),
                    ),
            )
    }

    fn render_sidebar(&self, win_w: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let is_light = t.mode == ThemeMode::Light;
        let fb_total = self.active_tab().feedback.len();
        let fb_open = self
            .active_tab()
            .feedback
            .iter()
            .filter(|f| !f.resolved)
            .count();
        let fb_done = fb_total.saturating_sub(fb_open);
        let vid_count = self.videos.len();
        let active_side = self.sidebar_tab;
        let sidebar_w = if win_w >= 1320.0 {
            364.0
        } else if win_w >= 1080.0 {
            312.0
        } else {
            288.0
        };
        let compact = win_w < 1100.0;

        let tab_btn = |id: &'static str,
                       label: &'static str,
                       count: Option<usize>,
                       tab: SidebarTab,
                       cx: &mut Context<Self>| {
            let active = active_side == tab;
            div()
                .id(id)
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .gap_1p5()
                .py_1()
                .rounded_sm()
                .text_size(px(TEXT_UI))
                .font_weight(if active {
                    FontWeight::MEDIUM
                } else {
                    FontWeight::NORMAL
                })
                .cursor(CursorStyle::PointingHand)
                // Elevated active pill in BOTH Dark (seg_active_bg > muted!) and Light modes!
                .bg(if active {
                    t.seg_active_bg
                } else {
                    rgba(0x00000000)
                })
                .when(active, |el| {
                    el.border_1()
                        .border_color(t.seg_active_border)
                        .when(is_light, |e| e.shadow_xs())
                })
                .hover(|s| {
                    if !active {
                        s.text_color(t.foreground)
                    } else {
                        s
                    }
                })
                .text_color(if active {
                    t.foreground
                } else {
                    t.muted_foreground
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    if this.sidebar_tab != tab {
                        this.sidebar_tab = tab;
                        this.sidebar_tab_seq = this.sidebar_tab_seq.wrapping_add(1);
                        let ph = match tab {
                            SidebarTab::Videos => "Filter videos…",
                            _ => "Filter transcript…",
                        };
                        this.search_input.update(cx, |inp, cx| {
                            inp.clear(window, cx);
                            inp.set_placeholder(ph, cx);
                        });
                        if tab == SidebarTab::Transcript {
                            this.needs_transcript_sync = true;
                        }
                        cx.notify();
                    }
                }))
                .child(label)
                .when_some(count.filter(|&c| c > 0), |el, c| {
                    el.child(
                        div()
                            .px_1p5()
                            .rounded_full()
                            .bg(if active { t.muted } else { t.card_hover })
                            .text_size(px(TEXT_META))
                            .text_color(if active {
                                t.foreground
                            } else {
                                t.muted_foreground
                            })
                            .child(format!("{c}")),
                    )
                })
        };

        let footer_summary = if fb_total == 0 {
            "Ready to review".to_string()
        } else if fb_done > 0 {
            format!("{fb_open} open · {fb_done} resolved")
        } else if fb_open == 1 {
            "1 open note".to_string()
        } else {
            format!("{fb_open} open notes")
        };

        div()
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(sidebar_w))
            .h_full()
            .bg(t.background)
            .border_l_1()
            .border_color(t.border)
            .child(
                div()
                    .px_3()
                    .py_2p5()
                    .border_b_1()
                    .border_color(t.border)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1()
                            .p_0p5()
                            .rounded_md()
                            .bg(t.muted)
                            .border_1()
                            .border_color(t.border_subtle)
                            .child(tab_btn(
                                "tab-feedback",
                                "Notes",
                                Some(fb_open),
                                SidebarTab::Feedback,
                                cx,
                            ))
                            .child(tab_btn(
                                "tab-transcript",
                                "Transcript",
                                None,
                                SidebarTab::Transcript,
                                cx,
                            ))
                            .child(tab_btn(
                                "tab-videos",
                                "Library",
                                Some(vid_count),
                                SidebarTab::Videos,
                                cx,
                            )),
                    ),
            )
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .size_full()
                            .min_h_0()
                            .flex()
                            .flex_col()
                            .child(match active_side {
                                SidebarTab::Feedback => {
                                    self.render_feedback_list(compact, cx).into_any_element()
                                }
                                SidebarTab::Transcript => {
                                    self.render_transcript_list(cx).into_any_element()
                                }
                                SidebarTab::Videos => {
                                    self.render_videos_list(cx).into_any_element()
                                }
                            })
                            .with_animation(
                                ("sidebar-content", self.sidebar_tab_seq),
                                Animation::new(self.anim_duration(140))
                                    .with_easing(ease_out_quint()),
                                |panel, d| panel.opacity(0.65 + 0.35 * d),
                            ),
                    ),
            )
            // Single clean help entry in footer (zero dev plumbing)
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .border_t_1()
                    .border_color(t.border)
                    .text_size(px(TEXT_META))
                    .text_color(t.muted_foreground)
                    .child(footer_summary)
                    .child(
                        div()
                            .id("footer-shortcuts-btn")
                            .flex()
                            .items_center()
                            .gap_1()
                            .px_1p5()
                            .py_0p5()
                            .rounded_sm()
                            .cursor(CursorStyle::PointingHand)
                            .hover(|s| s.bg(t.secondary).text_color(t.foreground))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.show_speed_menu = false;
                                this.show_tag_menu = false;
                                this.show_shortcuts = !this.show_shortcuts;
                                cx.notify();
                            }))
                            .child("Shortcuts")
                            .child(Self::kbd_badge("?", self.show_shortcuts, &t)),
                    ),
            )
    }

    fn render_feedback_list(&self, compact: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let feedback = &tab.feedback;
        let active_note_id = tab.active_note_id();
        let cur_time_str = format_timecode(tab.current_time);

        let open_items: Vec<(usize, &FeedbackItem)> = feedback
            .iter()
            .enumerate()
            .filter(|(_, f)| !f.resolved)
            .collect();
        let resolved_items: Vec<(usize, &FeedbackItem)> = feedback
            .iter()
            .enumerate()
            .filter(|(_, f)| f.resolved)
            .collect();
        let resolved_count = resolved_items.len();

        div()
            .id("feedback-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .when(feedback.is_empty(), |el| {
                el.justify_center().items_center().child(
                    div()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_2p5()
                        .max_w(px(250.0))
                        .p_4()
                        .child(render_empty_icon(t.subtle_foreground))
                        .child(
                            div()
                                .text_size(px(TEXT_TITLE))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.foreground)
                                .child("No notes yet"),
                        )
                        .child(
                            div()
                                .text_center()
                                .text_size(px(TEXT_UI))
                                .line_height(px(18.0))
                                .text_color(t.muted_foreground)
                                .child("Press C or Shift-drag the timeline to leave timestamped feedback."),
                        )
                        .child(
                            div()
                                .id("empty-add-note-btn")
                                .mt_1()
                                .px_3()
                                .py_1p5()
                                .rounded_md()
                                .bg(t.secondary)
                                .hover(|s| s.bg(t.secondary_hover))
                                .active(|s| s.opacity(0.8))
                                .border_1()
                                .border_color(t.border)
                                .text_size(px(TEXT_UI))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.foreground)
                                .cursor(CursorStyle::PointingHand)
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.begin_comment(window, cx);
                                }))
                                .child(format!("Add note at {cur_time_str}")),
                        ),
                )
            })
            .children(open_items.into_iter().map(|(idx, item)| {
                self.render_note_card(idx, item, active_note_id == Some(item.id), compact, cx)
            }))
            .when(resolved_count > 0, |el| {
                el.child(
                    div()
                        .id("resolved-section-header")
                        .flex_shrink_0()
                        .mt_2()
                        .pt_2()
                        .border_t_1()
                        .border_color(t.border_subtle)
                        .flex()
                        .items_center()
                        .justify_between()
                        .px_1()
                        .py_1()
                        .rounded_sm()
                        .cursor(CursorStyle::PointingHand)
                        .hover(|s| s.bg(t.card_hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.show_resolved_section = !this.show_resolved_section;
                            cx.notify();
                        }))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(render_chevron_icon(
                                    self.show_resolved_section,
                                    t.muted_foreground,
                                ))
                                .child(
                                    div()
                                        .text_size(px(TEXT_META))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.muted_foreground)
                                        .child(format!("Resolved ({resolved_count})")),
                                ),
                        ),
                )
                .when(self.show_resolved_section, |el| {
                    el.children(resolved_items.into_iter().map(|(idx, item)| {
                        self.render_note_card(
                            idx,
                            item,
                            active_note_id == Some(item.id),
                            compact,
                            cx,
                        )
                    }))
                })
            })
    }

    fn render_note_card(
        &self,
        idx: usize,
        item: &FeedbackItem,
        is_active: bool,
        compact: bool,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let t = self.theme();
        let is_light = t.mode == ThemeMode::Light;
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
            (Some(c), Some(s)) => {
                let clip = human_clip_label(c);
                if clip.is_empty() {
                    format!("Source {}", format_timecode(s))
                } else {
                    format!("{clip} · src {}", format_mmss(s))
                }
            }
            (Some(c), None) => human_clip_label(c),
            _ => String::new(),
        };
        let item_rect = item.rect;
        let item_att = item.attachment_path.clone();
        let has_att_path = item_att.is_some();
        let has_att_file = item_att
            .as_deref()
            .map(|p| Path::new(p).exists())
            .unwrap_or(false);
        let rect_label_for_click = format!("{time_label} · {}", item.tag);
        let (tag_bg, tag_fg) = t.tag_badge_colors(&item.tag);

        // Collapsed compact resolved row
        if resolved && !is_expanded {
            let clean_one_line: String = item
                .text
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let max_chars = if time_label.len() > 10 { 24 } else { 32 };
            let preview_text = if clean_one_line.chars().count() > max_chars {
                let mut acc = String::new();
                for word in clean_one_line.split_whitespace() {
                    let next_len = if acc.is_empty() {
                        word.chars().count()
                    } else {
                        acc.chars().count() + 1 + word.chars().count()
                    };
                    if next_len > max_chars && !acc.is_empty() {
                        break;
                    }
                    if !acc.is_empty() {
                        acc.push(' ');
                    }
                    acc.push_str(word);
                }
                if acc.is_empty() {
                    format!(
                        "{}…",
                        clean_one_line.chars().take(max_chars).collect::<String>()
                    )
                } else {
                    format!("{acc}…")
                }
            } else {
                clean_one_line
            };
            let rect_click_lbl = rect_label_for_click;
            return div()
                .id(("fb-card", idx))
                .group(SharedString::from(format!("fb-row-{idx}")))
                .relative()
                .flex_shrink_0()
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
                .hover(|s| s.bg(t.card_hover))
                .border_1()
                .border_color(t.border_subtle)
                .cursor(CursorStyle::PointingHand)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.toggle_resolved_expanded(item_id, cx);
                    this.active_tab_mut().selected_feedback_id = Some(item_id);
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
                        .child(render_check_icon(11.0, t.success))
                        .child(
                            div()
                                .flex_shrink_0()
                                .font_family(MONO_FONT)
                                .text_size(px(TEXT_META))
                                .text_color(t.muted_foreground)
                                .child(time_label),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_size(px(TEXT_UI))
                                .text_color(t.muted_foreground)
                                .child(preview_text),
                        ),
                )
                .child(
                    div()
                        .id(("fb-resolve", idx))
                        .absolute()
                        .right_1p5()
                        .h(px(22.0))
                        .px_2()
                        .flex()
                        .items_center()
                        .rounded_sm()
                        .opacity(0.0)
                        .group_hover(SharedString::from(format!("fb-row-{idx}")), |s| {
                            s.opacity(1.0)
                        })
                        .bg(t.background)
                        .hover(|s| s.bg(t.secondary))
                        .border_1()
                        .border_color(t.border)
                        .text_size(px(TEXT_META))
                        .text_color(t.foreground)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_resolved(item_id, cx);
                        }))
                        .child("Reopen"),
                )
                .into_any_element();
        }

        // Open (or expanded resolved) card: calm selection (left bar + subtle tint, NO full blue box!)
        let rect_click_lbl = rect_label_for_click;
        div()
            .id(("fb-card", idx))
            .group(SharedString::from(format!("fb-card-grp-{idx}")))
            .relative()
            .flex_shrink_0()
            .overflow_hidden()
            .flex()
            .flex_col()
            .w_full()
            .min_w_0()
            .gap_2()
            .p_3()
            .rounded_lg()
            .bg(if is_active {
                t.card_active
            } else if resolved {
                t.muted
            } else {
                t.card
            })
            .hover(|s| {
                s.bg(if is_active {
                    t.card_active
                } else {
                    t.card_hover
                })
            })
            .border_1()
            .border_color(t.border)
            .when(is_light && !resolved, |el| el.shadow_xs())
            .cursor(CursorStyle::PointingHand)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.active_tab_mut().selected_feedback_id = Some(item_id);
                this.active_tab_mut().active_view_rect =
                    item_rect.map(|r| (r, rect_click_lbl.clone()));
                this.seek_to(ts, cx);
            }))
            // Single refined left accent stripe on active card
            .when(is_active, |el| {
                el.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(px(3.0))
                        .bg(t.focus_accent),
                )
            })
            // Header row: Timestamp + Semantic Category Pill + Neutral Attachment Chip (full width — actions float!)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .w_full()
                    .min_w_0()
                    .flex_wrap()
                    .when(resolved, |row| row.child(render_check_icon(11.0, t.success)))
                    .child(
                        div()
                            .font_family(MONO_FONT)
                            .text_size(px(TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(if is_active {
                                t.focus_accent
                            } else if resolved {
                                t.muted_foreground
                            } else {
                                t.foreground
                            })
                            .child(time_label),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py(px(1.0))
                            .rounded_sm()
                            .bg(tag_bg)
                            .text_size(px(TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(tag_fg)
                            .child(item.tag.clone()),
                    )
                    // Neutral attachment chip (keeps colored pills strictly for categories!)
                    .when(item_rect.is_some(), |row| {
                        row.child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_1p5()
                                .py(px(1.0))
                                .rounded_sm()
                                .bg(t.secondary)
                                .border_1()
                                .border_color(t.border)
                                .text_size(px(TEXT_META))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(t.foreground)
                                .child(render_box_icon(t.warning))
                                .child("Region"),
                        )
                    }),
            )
            // Floating hover/selected actions: take ZERO header width when hidden, generous 26px targets!
            .child(
                div()
                    .absolute()
                    .top_2()
                    .right_2()
                    .flex()
                    .items_center()
                    .gap_1()
                    .pl_1p5()
                    .py(px(1.0))
                    .rounded_md()
                    .bg(if is_active {
                        t.card_active
                    } else if resolved {
                        t.muted
                    } else {
                        t.card_hover
                    })
                    .opacity(if is_active { 1.0 } else { 0.0 })
                    .group_hover(SharedString::from(format!("fb-card-grp-{idx}")), |s| {
                        s.opacity(1.0)
                    })
                    .when(resolved, |row| {
                        row.child(
                            div()
                                .id(("fb-collapse", idx))
                                .h(px(26.0))
                                .px_2()
                                .flex()
                                .items_center()
                                .rounded_sm()
                                .bg(t.background)
                                .hover(|s| s.bg(t.secondary))
                                .border_1()
                                .border_color(t.border)
                                .text_size(px(TEXT_META))
                                .text_color(t.muted_foreground)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_resolved_expanded(item_id, cx);
                                }))
                                .child("Hide"),
                        )
                    })
                    .child(
                        div()
                            .id(("fb-resolve", idx))
                            .h(px(26.0))
                            .px_2()
                            .flex()
                            .items_center()
                            .rounded_sm()
                            .bg(t.background)
                            .hover(|s| s.bg(t.success_soft).text_color(t.success))
                            .border_1()
                            .border_color(t.border)
                            .text_size(px(TEXT_META))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.foreground)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.toggle_resolved(item_id, cx);
                            }))
                            .child(if resolved { "Reopen" } else { "Done" }),
                    )
                    .child(
                        div()
                            .id(("fb-delete", idx))
                            .size(px(26.0))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_sm()
                            .hover(|s| s.bg(t.destructive_soft).text_color(t.destructive))
                            .text_size(px(TEXT_BODY))
                            .text_color(t.muted_foreground)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.delete_feedback(item_id, cx);
                            }))
                            .child("×"),
                    ),
            )
            // Body copy
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .text_size(px(TEXT_BODY))
                    .line_height(px(19.0))
                    .text_color(if resolved {
                        t.muted_foreground
                    } else {
                        t.foreground
                    })
                    .child(item.text.clone()),
            )
            // Compact attachment preview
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
                        .hover(|s| s.border_color(t.focus_accent))
                        .cursor(CursorStyle::PointingHand)
                        .on_click(cx.listener(move |_, _, _, cx| {
                            cx.stop_propagation();
                            let _ = Command::new("open").arg(&att_open).spawn();
                        }))
                        .child(
                            div()
                                .w_full()
                                .h(px(if compact { 60.0 } else { 78.0 }))
                                .rounded_sm()
                                .overflow_hidden()
                                .bg(t.stage_bg)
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
                                .text_size(px(TEXT_META))
                                .text_color(t.muted_foreground)
                                .child(fname)
                                .child("Open ↗"),
                        ),
                )
            })
            .when(has_att_path && !has_att_file, |el| {
                el.child(
                    div()
                        .px_2()
                        .py_1()
                        .rounded_sm()
                        .bg(t.warning_soft)
                        .text_size(px(TEXT_META))
                        .text_color(t.warning_fg)
                        .child("Attached image missing on disk"),
                )
            })
            // Subtle readable clip reference (WCAG AA contrast!)
            .when(!meta.is_empty(), |el| {
                el.child(
                    div()
                        .font_family(MONO_FONT)
                        .text_size(px(TEXT_META))
                        .text_color(t.subtle_foreground)
                        .child(meta),
                )
            })
            .into_any_element()
    }

    /// Clean, borderless editorial Transcript stream with live filter, clip group headers, and "+ Note" cue actions!
    fn render_transcript_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let tab = self.active_tab();
        let cur_t = tab.current_time;
        let active_idx = tab.active_transcript_idx();
        let query = self.search_input.read(cx).text().trim().to_lowercase();
        let has_query = !query.is_empty();

        // Filter transcript cues and track clip-change dividers
        let mut prev_cut = String::new();
        let mut rows: Vec<(usize, &TranscriptCue, Option<String>)> = Vec::new();
        for (idx, cue) in tab.transcript.iter().enumerate() {
            if has_query
                && !cue.text.to_lowercase().contains(&query)
                && !format_timecode(cue.start).contains(&query)
            {
                continue;
            }
            let clip_header = if !cue.cut_id.is_empty() && cue.cut_id != prev_cut {
                prev_cut = cue.cut_id.clone();
                let lbl = human_clip_label(&cue.cut_id);
                if lbl.is_empty() {
                    None
                } else {
                    Some(lbl.to_uppercase())
                }
            } else {
                None
            };
            rows.push((idx, cue, clip_header));
        }
        let no_matches = !tab.transcript.is_empty() && rows.is_empty();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            // Compact filter bar + playhead sync strip
            .when(!tab.transcript.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(t.border_subtle)
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .w_full()
                                .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                                .when(has_query, |bar| {
                                    bar.child(
                                        div()
                                            .id("clear-transcript-search")
                                            .absolute()
                                            .right_1p5()
                                            .size(px(20.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_size(px(TEXT_UI))
                                            .text_color(t.muted_foreground)
                                            .hover(|s| s.bg(t.secondary).text_color(t.foreground))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.search_input.update(cx, |inp, cx| {
                                                    inp.clear(window, cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .text_size(px(TEXT_META))
                                        .text_color(t.muted_foreground)
                                        .child(if has_query {
                                            format!("{} matching", rows.len())
                                        } else {
                                            format!("Playhead · {}", format_timecode(cur_t))
                                        }),
                                )
                                .when(!has_query, |row| {
                                    row.child(
                                        div()
                                            .id("transcript-sync-btn")
                                            .px_2()
                                            .py(px(2.0))
                                            .rounded_sm()
                                            .bg(t.secondary)
                                            .hover(|s| s.bg(t.secondary_hover))
                                            .text_size(px(TEXT_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.foreground)
                                            .cursor(CursorStyle::PointingHand)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.sync_transcript_to_playhead();
                                                cx.notify();
                                            }))
                                            .child("Sync to playhead"),
                                    )
                                }),
                        ),
                )
            })
            .child(
                div()
                    .id("transcript-scroll")
                    .track_scroll(&self.transcript_scroll)
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(tab.transcript.is_empty(), |el| {
                        el.p_4().justify_center().items_center().child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2()
                                .max_w(px(240.0))
                                .p_4()
                                .child(render_empty_icon(t.subtle_foreground))
                                .child(
                                    div()
                                        .text_size(px(TEXT_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.foreground)
                                        .child("No transcript"),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(TEXT_UI))
                                        .line_height(px(18.0))
                                        .text_color(t.muted_foreground)
                                        .child("No word-level transcript was found for this video."),
                                ),
                        )
                    })
                    .when(no_matches, |el| {
                        el.p_6().items_center().child(
                            div()
                                .text_size(px(TEXT_UI))
                                .text_color(t.muted_foreground)
                                .child("No matching lines"),
                        )
                    })
                    .children(rows.into_iter().map(|(idx, cue, clip_header)| {
                        let start = cue.start;
                        let is_active = active_idx == Some(idx);
                        let is_past = active_idx.map(|a| idx < a).unwrap_or(false);
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .when_some(clip_header, |wrap, hdr| {
                                wrap.child(
                                    div()
                                        .px_3p5()
                                        .pt_2p5()
                                        .pb_1()
                                        .bg(t.muted)
                                        .border_b_1()
                                        .border_color(t.border_subtle)
                                        .font_family(MONO_FONT)
                                        .text_size(px(TEXT_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.subtle_foreground)
                                        .child(hdr),
                                )
                            })
                            .child(
                                div()
                                    .id(("cue-row", idx))
                                    .group(SharedString::from(format!("cue-grp-{idx}")))
                                    .relative()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .px_3p5()
                                    .py_2p5()
                                    .border_b_1()
                                    .border_color(t.border_subtle)
                                    .bg(if is_active {
                                        t.card_active
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .hover(|s| {
                                        s.bg(if is_active {
                                            t.card_active
                                        } else {
                                            t.card_hover
                                        })
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.seek_to(start, cx);
                                    }))
                                    .when(is_active, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(px(3.0))
                                                .bg(t.focus_accent),
                                        )
                                    })
                                    .child(
                                        div()
                                            .font_family(MONO_FONT)
                                            .text_size(px(TEXT_META))
                                            .font_weight(if is_active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_active {
                                                t.focus_accent
                                            } else {
                                                t.subtle_foreground
                                            })
                                            .child(format_timecode(cue.start)),
                                    )
                                    .child(
                                        div()
                                            .text_size(px(TEXT_BODY))
                                            .line_height(px(19.0))
                                            .font_weight(if is_active {
                                                FontWeight::MEDIUM
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if is_past {
                                                t.muted_foreground
                                            } else {
                                                t.foreground
                                            })
                                            .child(cue.text.clone()),
                                    )
                                    // Hover-revealed "+ Note" action right on each transcript line!
                                    .child(
                                        div()
                                            .id(("cue-add-note", idx))
                                            .absolute()
                                            .top_2()
                                            .right_2p5()
                                            .h(px(22.0))
                                            .px_2()
                                            .flex()
                                            .items_center()
                                            .rounded_sm()
                                            .opacity(0.0)
                                            .group_hover(
                                                SharedString::from(format!("cue-grp-{idx}")),
                                                |s| s.opacity(1.0),
                                            )
                                            .bg(t.background)
                                            .hover(|s| s.bg(t.secondary))
                                            .border_1()
                                            .border_color(t.border)
                                            .text_size(px(TEXT_META))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(t.foreground)
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                this.seek_to(start, cx);
                                                this.begin_comment(window, cx);
                                            }))
                                            .child("+ Note"),
                                    ),
                            )
                    })),
            )
    }

    /// Clean flush Library grouped by project folder with live search and crisp watched/status badges.
    fn render_videos_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let active_vid = self.active_tab().video_id;
        let query = self.search_input.read(cx).text().trim().to_lowercase();
        let has_query = !query.is_empty();

        // Group videos by parent folder name, keeping active project first
        let active_folder = self
            .active_tab()
            .video_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Other")
            .to_string();

        let mut grouped: BTreeMap<String, Vec<(usize, &VideoRecord)>> = BTreeMap::new();
        for (idx, vid) in self.videos.iter().enumerate() {
            let folder = vid
                .path
                .parent()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("Other")
                .to_string();
            if has_query
                && !vid.filename.to_lowercase().contains(&query)
                && !folder.to_lowercase().contains(&query)
            {
                continue;
            }
            grouped.entry(folder).or_default().push((idx, vid));
        }

        let mut ordered_groups: Vec<(String, Vec<(usize, &VideoRecord)>)> = Vec::new();
        if let Some(active_items) = grouped.remove(&active_folder) {
            ordered_groups.push((active_folder, active_items));
        }
        for (k, v) in grouped {
            ordered_groups.push((k, v));
        }
        let no_matches = !self.videos.is_empty() && ordered_groups.is_empty();

        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .when(!self.videos.is_empty(), |el| {
                el.child(
                    div()
                        .flex_shrink_0()
                        .px_3()
                        .py_2()
                        .border_b_1()
                        .border_color(t.border_subtle)
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_center()
                                .w_full()
                                .child(div().flex_1().min_w_0().child(self.search_input.clone()))
                                .when(has_query, |bar| {
                                    bar.child(
                                        div()
                                            .id("clear-videos-search")
                                            .absolute()
                                            .right_1p5()
                                            .size(px(20.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded_sm()
                                            .cursor(CursorStyle::PointingHand)
                                            .text_size(px(TEXT_UI))
                                            .text_color(t.muted_foreground)
                                            .hover(|s| s.bg(t.secondary).text_color(t.foreground))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.search_input.update(cx, |inp, cx| {
                                                    inp.clear(window, cx);
                                                });
                                                cx.notify();
                                            }))
                                            .child("×"),
                                    )
                                }),
                        ),
                )
            })
            .child(
                div()
                    .id("videos-scroll")
                    .flex_1()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .when(self.videos.is_empty(), |el| {
                        el.p_4().justify_center().items_center().child(
                            div()
                                .flex()
                                .flex_col()
                                .items_center()
                                .gap_2p5()
                                .max_w(px(240.0))
                                .p_4()
                                .child(render_empty_icon(t.subtle_foreground))
                                .child(
                                    div()
                                        .text_size(px(TEXT_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.foreground)
                                        .child("Library is empty"),
                                )
                                .child(
                                    div()
                                        .text_center()
                                        .text_size(px(TEXT_UI))
                                        .line_height(px(18.0))
                                        .text_color(t.muted_foreground)
                                        .child("Open a rendered video to start reviewing and leaving notes."),
                                )
                                .child(
                                    div()
                                        .id("empty-open-video-btn")
                                        .mt_1()
                                        .px_3()
                                        .py_1p5()
                                        .rounded_md()
                                        .bg(t.secondary)
                                        .hover(|s| s.bg(t.secondary_hover))
                                        .border_1()
                                        .border_color(t.border)
                                        .text_size(px(TEXT_UI))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(t.foreground)
                                        .cursor(CursorStyle::PointingHand)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_video_dialog(window, cx);
                                        }))
                                        .child("Open Video…"),
                                ),
                        )
                    })
                    .when(no_matches, |el| {
                        el.p_6().items_center().child(
                            div()
                                .text_size(px(TEXT_UI))
                                .text_color(t.muted_foreground)
                                .child("No matching videos"),
                        )
                    })
                    .children(ordered_groups.into_iter().map(|(folder, items)| {
                        let count = items.len();
                        div()
                            .flex_shrink_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .px_3p5()
                                    .pt_3()
                                    .pb_1p5()
                                    .text_size(px(TEXT_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(t.subtle_foreground)
                                    .child(folder.to_uppercase())
                                    .child(format!("{count}")),
                            )
                            .children(items.into_iter().map(|(idx, vid)| {
                                let is_current = vid.id == active_vid;
                                let path_open = vid.path.clone();
                                let progress = if vid.duration_sec > 0.5 {
                                    (vid.last_position_sec / vid.duration_sec).clamp(0.0, 1.0)
                                        as f32
                                } else {
                                    0.0
                                };
                                let is_watched = vid.duration_sec > 0.5 && progress >= 0.97;
                                let show_progress = progress > 0.02 && !is_watched;
                                let time_str = if is_watched {
                                    format_mmss(vid.duration_sec)
                                } else if vid.last_position_sec > 1.0 {
                                    format!(
                                        "{} / {}",
                                        format_mmss(vid.last_position_sec),
                                        format_mmss(vid.duration_sec)
                                    )
                                } else {
                                    format_mmss(vid.duration_sec)
                                };

                                div()
                                    .id(("vid-card", idx))
                                    .relative()
                                    .flex_shrink_0()
                                    .flex()
                                    .flex_col()
                                    .gap_1()
                                    .px_3p5()
                                    .py_2()
                                    .border_b_1()
                                    .border_color(t.border_subtle)
                                    .bg(if is_current {
                                        t.card_active
                                    } else {
                                        rgba(0x00000000)
                                    })
                                    .hover(|s| {
                                        s.bg(if is_current {
                                            t.card_active
                                        } else {
                                            t.card_hover
                                        })
                                    })
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_or_switch_tab(path_open.clone(), window, cx);
                                    }))
                                    .when(is_current, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top_0()
                                                .bottom_0()
                                                .left_0()
                                                .w(px(3.0))
                                                .bg(t.focus_accent),
                                        )
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_size(px(TEXT_BODY))
                                                    .font_weight(if is_current {
                                                        FontWeight::MEDIUM
                                                    } else {
                                                        FontWeight::NORMAL
                                                    })
                                                    .text_color(t.foreground)
                                                    .child(vid.filename.clone()),
                                            )
                                            .when(vid.open_count > 0, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(t.secondary)
                                                        .text_size(px(TEXT_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(t.foreground)
                                                        .child(format!("{} open", vid.open_count)),
                                                )
                                            })
                                            .when(vid.open_count == 0 && vid.total_count > 0, |row| {
                                                row.child(
                                                    div()
                                                        .flex_shrink_0()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .px_1p5()
                                                        .py(px(1.0))
                                                        .rounded_sm()
                                                        .bg(t.success_soft)
                                                        .text_size(px(TEXT_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(t.success)
                                                        .child(render_check_icon(10.0, t.success))
                                                        .child(format!("{} done", vid.total_count)),
                                                )
                                            }),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_2()
                                            .child(
                                                div()
                                                    .font_family(MONO_FONT)
                                                    .text_size(px(TEXT_META))
                                                    .text_color(t.muted_foreground)
                                                    .child(time_str),
                                            )
                                            .when(is_watched, |row| {
                                                row.child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_1()
                                                        .text_size(px(TEXT_META))
                                                        .text_color(t.subtle_foreground)
                                                        .child(render_check_icon(10.0, t.success))
                                                        .child("Watched"),
                                                )
                                            })
                                            .when(show_progress, |row| {
                                                row.child(
                                                    div()
                                                        .w(px(56.0))
                                                        .h(px(3.0))
                                                        .rounded_full()
                                                        .bg(t.scrubber_rail)
                                                        .overflow_hidden()
                                                        .child(
                                                            div()
                                                                .h_full()
                                                                .w(relative(progress))
                                                                .bg(if is_current {
                                                                    t.focus_accent
                                                                } else {
                                                                    t.subtle_foreground
                                                                }),
                                                        ),
                                                )
                                            }),
                                    )
                            }))
                    })),
            )
    }

    fn render_shortcuts_overlay(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let groups: &[(&str, &[(&[&str], &str)])] = &[
            (
                "Playback",
                &[
                    (&["Space"], "Play / Pause / Replay"),
                    (&["J", "K", "L"], "Shuttle reverse, stop, forward"),
                    (&[",", "."], "Step frame backward / forward"),
                    (&["←", "→"], "Seek ±2s (Shift for ±10s)"),
                    (&["-", "="], "Decrease / increase speed"),
                ],
            ),
            (
                "Review & Annotations",
                &[
                    (&["C"], "Add note at playhead"),
                    (&["Enter", "⇧Enter"], "Save note / Insert newline"),
                    (&["I", "O"], "Mark range In / Out"),
                    (&["⇧Drag"], "Select range on timeline"),
                    (&["A", "⌥Drag"], "Draw or resize callout region"),
                    (&["⌘V"], "Paste clipboard screenshot"),
                    (&["⌘Z"], "Undo deleted note"),
                ],
            ),
            (
                "Workspace",
                &[
                    (&["⌘⇧C"], "Copy open notes prompt"),
                    (&["F"], "Toggle Full Screen"),
                    (&["⌘\\"], "Toggle inspector sidebar"),
                    (&["⌘⇧D"], "Toggle Light / Dark theme"),
                    (&["⌘T", "⌘W", "⌘1–9"], "New, close, or switch tabs"),
                ],
            ),
        ];

        deferred(
            div()
                .id("shortcuts-backdrop")
                .absolute()
                .inset_0()
                .bg(rgba(0x00000078))
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(|this, _, window, cx| {
                    this.show_shortcuts = false;
                    window.focus(&this.focus_handle);
                    cx.notify();
                }))
                .child(
                    div()
                        .id("shortcuts-modal")
                        .w(px(500.0))
                        .p_5()
                        .rounded_xl()
                        .bg(t.popover)
                        .border_1()
                        .border_color(t.border)
                        .shadow_2xl()
                        .flex()
                        .flex_col()
                        .gap_3p5()
                        .on_click(|_, _, cx| cx.stop_propagation())
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .pb_2()
                                .border_b_1()
                                .border_color(t.border_subtle)
                                .child(
                                    div()
                                        .text_size(px(TEXT_TITLE))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.foreground)
                                        .child("Keyboard Shortcuts"),
                                )
                                .child(
                                    div()
                                        .id("close-shortcuts-btn")
                                        .cursor(CursorStyle::PointingHand)
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.show_shortcuts = false;
                                            window.focus(&this.focus_handle);
                                            cx.notify();
                                        }))
                                        .child(Self::kbd_badge("Esc", false, &t)),
                                ),
                        )
                        .children(groups.iter().enumerate().map(|(gi, (section, rows))| {
                            div()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .when(gi > 0, |el| {
                                    el.pt_2p5().border_t_1().border_color(t.border_subtle)
                                })
                                .child(
                                    div()
                                        .text_size(px(TEXT_META))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(t.muted_foreground)
                                        .child(*section),
                                )
                                .children(rows.iter().map(|(keys, desc)| {
                                    div()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .py_0p5()
                                        .child(
                                            div()
                                                .text_size(px(TEXT_UI))
                                                .text_color(t.foreground)
                                                .child(*desc),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .children(
                                                    keys.iter()
                                                        .map(|k| Self::kbd_badge(*k, false, &t)),
                                                ),
                                        )
                                }))
                        }))
                        .with_animation(
                            "shortcuts-modal-anim",
                            Animation::new(self.anim_duration(150)).with_easing(ease_out_quint()),
                            |modal, d| modal.opacity(d).mt(px((1.0 - d) * 8.0)),
                        ),
                ),
        )
    }

    /// Stage-centered floating toast with Undo countdown bar + smooth exit fade.
    fn render_stage_toast(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let Some(toast) = self.toast.clone() else {
            return div().into_any_element();
        };
        let now = Instant::now();
        let total = toast.duration.as_secs_f32().max(0.1);
        let rem = toast.until.saturating_duration_since(now).as_secs_f32();
        let progress = (rem / total).clamp(0.0, 1.0);
        let exit_alpha = if rem < 0.25 {
            (rem / 0.25).clamp(0.0, 1.0)
        } else {
            1.0
        };

        let accent = match toast.kind {
            ToastKind::Success => t.success,
            ToastKind::Error => t.destructive,
            ToastKind::UndoDelete | ToastKind::Info => t.toast_action_fg,
        };
        let is_undo = toast.kind == ToastKind::UndoDelete
            && (self.last_deleted_note.is_some() || self.dev_mode);

        div()
            .absolute()
            .bottom_4()
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .child(
                div()
                    .id("app-toast")
                    .relative()
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .px_3p5()
                    .py_2()
                    .rounded_lg()
                    .bg(t.toast_bg)
                    .border_1()
                    .border_color(t.toast_border)
                    .shadow_xl()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .child(div().size(px(6.0)).rounded_full().bg(accent))
                    .child(
                        div()
                            .text_size(px(TEXT_UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(t.toast_fg)
                            .child(toast.message),
                    )
                    .when(is_undo, |el| {
                        el.child(
                            div()
                                .id("toast-undo-btn")
                                .flex()
                                .items_center()
                                .gap_1()
                                .px_2()
                                .py_0p5()
                                .rounded_sm()
                                .bg(t.toast_action_bg)
                                .hover(|s| s.bg(t.focus_accent).text_color(rgb(0xffffff)))
                                .text_size(px(TEXT_META))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(t.toast_action_fg)
                                .cursor(CursorStyle::PointingHand)
                                .on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.undo_delete_feedback(cx);
                                }))
                                .child("Undo")
                                .child(
                                    div()
                                        .font_family(MONO_FONT)
                                        .opacity(0.75)
                                        .child("⌘Z"),
                                ),
                        )
                    })
                    // Subtle live countdown progress strip along bottom edge of Undo toast
                    .when(is_undo, |el| {
                        el.child(
                            div()
                                .absolute()
                                .bottom_0()
                                .left_0()
                                .h(px(2.0))
                                .w(relative(progress))
                                .bg(t.toast_action_fg)
                                .opacity(0.65),
                        )
                    })
                    .with_animation(
                        ("toast-anim", toast.seq),
                        Animation::new(self.anim_duration(160)).with_easing(ease_out_quint()),
                        move |pill, d| {
                            pill.opacity((d * exit_alpha).clamp(0.0, 1.0))
                                .mb(px((1.0 - d) * -6.0))
                        },
                    ),
            )
            .into_any_element()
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
        let cinema_theme = ShadcnTheme::dark();
        let win_w = f32::from(window.viewport_size().width).max(960.0);
        let tab = self.active_tab();
        let load_error = tab.load_error.clone();
        let has_error = load_error.is_some();
        let active_filename = tab.parent_and_filename();

        // Smooth fullscreen dock idle fade-out (1.9s..2.25s idle while playing)
        let fs_dock_opacity = if !self.video_fullscreen {
            0.0
        } else if !tab.is_playing
            || self.is_scrubbing
            || self.is_range_selecting
            || self.show_speed_menu
        {
            1.0
        } else {
            let idle = self.last_pointer_move.elapsed().as_secs_f32();
            if idle < 1.9 {
                1.0
            } else if idle < 2.25 {
                (1.0 - (idle - 1.9) / 0.35).clamp(0.0, 1.0)
            } else {
                0.0
            }
        };
        let fs_controls_visible = fs_dock_opacity > 0.01;

        div()
            .relative()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .key_context("ReviewWorkspace")
            .track_focus(&self.focus_handle)
            .on_mouse_move(cx.listener(|this, _: &MouseMoveEvent, _, cx| {
                if this.video_fullscreen {
                    let was_hidden = this.last_pointer_move.elapsed() >= Duration::from_millis(1900);
                    this.last_pointer_move = Instant::now();
                    if was_hidden {
                        cx.notify();
                    }
                }
            }))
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
            .on_action(cx.listener(|this, _: &UndoDeleteNote, _, cx| {
                this.undo_delete_feedback(cx);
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
            .on_action(cx.listener(|this, _: &ToggleSidebarAction, _, cx| {
                this.sidebar_visible = !this.sidebar_visible;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleShortcutsAction, _, cx| {
                this.show_speed_menu = false;
                this.show_tag_menu = false;
                this.show_shortcuts = !this.show_shortcuts;
                cx.notify();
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
                el.child(self.render_tab_bar(win_w, cx))
            })
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Left column: Video Stage + Scrubber + Transport + Composer
                        div()
                            .relative()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .when(!self.video_fullscreen, |el| el.p_3().gap_2p5())
                            .when(self.video_fullscreen, |el| el.bg(cinema_theme.stage_bg))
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
                                    .bg(if self.video_fullscreen {
                                        cinema_theme.stage_bg
                                    } else {
                                        t.stage_bg
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor(if self.annotate_mode || self.rect_drag.is_some() {
                                        CursorStyle::Crosshair
                                    } else if has_error {
                                        CursorStyle::Arrow
                                    } else {
                                        CursorStyle::PointingHand
                                    })
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                            this.close_popovers();
                                            if this.active_tab().load_error.is_some() {
                                                return;
                                            }
                                            if let Some((nx, ny)) =
                                                this.stage_point_to_norm(ev.position)
                                            {
                                                // Real interactive resize or drag if clicking pending region box!
                                                if let Some(hit_mode) =
                                                    this.hit_test_pending_rect(nx, ny)
                                                {
                                                    this.rect_drag = Some(hit_mode);
                                                    cx.notify();
                                                    return;
                                                }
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
                                                    this.rect_drag = Some(RectDragMode::Create {
                                                        anchor: (nx, ny),
                                                    });
                                                    this.active_tab_mut().pending_rect =
                                                        Some(AnnotationRect::normalized(
                                                            nx, ny, nx, ny,
                                                        ));
                                                    cx.notify();
                                                    return;
                                                }
                                            }
                                            window.focus(&this.focus_handle);
                                            this.toggle_playback(cx);
                                        }),
                                    )
                                    .on_mouse_move(cx.listener(
                                        |this, ev: &MouseMoveEvent, _, cx| {
                                            if let (Some(mode), Some((nx, ny))) =
                                                (this.rect_drag, this.stage_point_to_norm(ev.position))
                                            {
                                                match mode {
                                                    RectDragMode::Create { anchor: (ax, ay) }
                                                    | RectDragMode::Resize { anchor: (ax, ay) } => {
                                                        this.active_tab_mut().pending_rect =
                                                            Some(AnnotationRect::normalized(
                                                                ax, ay, nx, ny,
                                                            ));
                                                    }
                                                    RectDragMode::Move {
                                                        grab_offset: (ox, oy),
                                                        size: (w, h),
                                                    } => {
                                                        let rx = (nx - ox).clamp(0.0, (1.0 - w).max(0.0));
                                                        let ry = (ny - oy).clamp(0.0, (1.0 - h).max(0.0));
                                                        this.active_tab_mut().pending_rect =
                                                            Some(AnnotationRect {
                                                                x: rx,
                                                                y: ry,
                                                                w,
                                                                h,
                                                            });
                                                    }
                                                }
                                                cx.notify();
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
                                        if let Some(err_msg) = load_error.clone() {
                                            // Error state: Retry leads as single primary CTA while Copy Notes steps down!
                                            div()
                                                .flex_shrink_0()
                                                .flex()
                                                .flex_col()
                                                .items_center()
                                                .gap_3p5()
                                                .max_w(px(380.0))
                                                .px_6()
                                                .py_6()
                                                .rounded_xl()
                                                .bg(t.card)
                                                .border_1()
                                                .border_color(t.border)
                                                .shadow_lg()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(
                                                    div()
                                                        .size(px(36.0))
                                                        .rounded_full()
                                                        .bg(t.destructive_soft)
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .text_size(px(TEXT_TITLE))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(t.destructive)
                                                        .child("!"),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(px(TEXT_TITLE))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(t.foreground)
                                                        .child("Unable to load video"),
                                                )
                                                .child(
                                                    div()
                                                        .text_center()
                                                        .text_size(px(TEXT_UI))
                                                        .line_height(px(18.0))
                                                        .text_color(t.muted_foreground)
                                                        .child(format!(
                                                            "{active_filename} — {err_msg}"
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .flex()
                                                        .items_center()
                                                        .gap_2()
                                                        .pt_1()
                                                        .child(
                                                            div()
                                                                .id("error-retry-btn")
                                                                .px_3p5()
                                                                .py_1p5()
                                                                .rounded_md()
                                                                .bg(t.primary)
                                                                .hover(|s| {
                                                                    s.bg(t.primary_hover)
                                                                })
                                                                .active(|s| s.opacity(0.85))
                                                                .text_size(px(TEXT_UI))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(t.primary_foreground)
                                                                .cursor(CursorStyle::PointingHand)
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        let root = this
                                                                            .project_root
                                                                            .clone();
                                                                        let idx =
                                                                            this.active_tab_idx;
                                                                        this.tabs[idx]
                                                                            .reload(&root, &this.db);
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child("Retry"),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("error-open-btn")
                                                                .px_3p5()
                                                                .py_1p5()
                                                                .rounded_md()
                                                                .bg(t.secondary)
                                                                .hover(|s| s.bg(t.secondary_hover))
                                                                .border_1()
                                                                .border_color(t.border)
                                                                .text_size(px(TEXT_UI))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(t.foreground)
                                                                .cursor(CursorStyle::PointingHand)
                                                                .on_click(cx.listener(
                                                                    |this, _, window, cx| {
                                                                        this.open_video_dialog(
                                                                            window, cx,
                                                                        );
                                                                    },
                                                                ))
                                                                .child("Choose Video…"),
                                                        ),
                                                )
                                                .into_any_element()
                                        } else {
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
                                                    let skeleton = div()
                                                        .flex()
                                                        .flex_col()
                                                        .items_center()
                                                        .gap_2()
                                                        .child(
                                                            div()
                                                                .w(px(180.0))
                                                                .h(px(6.0))
                                                                .rounded_full()
                                                                .bg(cinema_theme.secondary),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(px(TEXT_UI))
                                                                .text_color(
                                                                    cinema_theme.muted_foreground,
                                                                )
                                                                .child(format!(
                                                                    "Loading {active_filename}…"
                                                                )),
                                                        );
                                                    if self.reduce_motion {
                                                        skeleton.into_any_element()
                                                    } else {
                                                        skeleton
                                                            .with_animation(
                                                                "video-loading-pulse",
                                                                Animation::new(
                                                                    Duration::from_millis(1400),
                                                                )
                                                                .repeat()
                                                                .with_easing(pulsating_between(
                                                                    0.4, 0.95,
                                                                )),
                                                                |el, alpha| el.opacity(alpha),
                                                            )
                                                            .into_any_element()
                                                    }
                                                }
                                            }
                                            #[cfg(not(target_os = "macos"))]
                                            {
                                                div()
                                                    .text_color(cinema_theme.muted_foreground)
                                                    .child("macOS AVFoundation required")
                                                    .into_any_element()
                                            }
                                        }
                                    })
                                    .child(self.render_annotation_overlay(cx))
                                    .child(self.render_play_pause_overlay(cx))
                                    // Stage-centered toast (NEVER straddles sidebar edge or composer!)
                                    .child(self.render_stage_toast(cx))
                                    // Fullscreen floating filename header
                                    .when(self.video_fullscreen && fs_controls_visible, |el| {
                                        el.child(
                                            div()
                                                .absolute()
                                                .top_3()
                                                .left_0()
                                                .right_0()
                                                .flex()
                                                .justify_center()
                                                .opacity(fs_dock_opacity)
                                                .child(
                                                    div()
                                                        .px_3()
                                                        .py_1()
                                                        .rounded_full()
                                                        .bg(cinema_theme.dock_bg)
                                                        .border_1()
                                                        .border_color(cinema_theme.dock_border)
                                                        .text_size(px(TEXT_META))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(cinema_theme.hud_fg)
                                                        .child(active_filename.clone()),
                                                ),
                                        )
                                    }),
                            )
                            .when(!self.video_fullscreen, |el| {
                                el.child(self.render_timeline_scrubber_with_theme(
                                    t, false, has_error, cx,
                                ))
                                .child(self.render_transport_bar_with_theme(
                                    t, win_w, false, has_error, cx,
                                ))
                                .child(self.render_composer(win_w, has_error, cx))
                            })
                            // Compact centered floating cinema dock (always crisp Dark cinema contrast!)
                            .when(self.video_fullscreen && fs_controls_visible, |el| {
                                el.child(
                                    div()
                                        .absolute()
                                        .bottom_5()
                                        .left_0()
                                        .right_0()
                                        .flex()
                                        .justify_center()
                                        .px_6()
                                        .opacity(fs_dock_opacity)
                                        .child(
                                            div()
                                                .w_full()
                                                .max_w(px(780.0))
                                                .flex()
                                                .flex_col()
                                                .gap_1p5()
                                                .px_3p5()
                                                .py_2p5()
                                                .rounded_xl()
                                                .bg(cinema_theme.dock_bg)
                                                .border_1()
                                                .border_color(cinema_theme.dock_border)
                                                .shadow_2xl()
                                                // The stage sits underneath and toggles playback on click
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(self.render_timeline_scrubber_with_theme(
                                                    cinema_theme,
                                                    true,
                                                    has_error,
                                                    cx,
                                                ))
                                                .child(self.render_transport_bar_with_theme(
                                                    cinema_theme,
                                                    win_w,
                                                    true,
                                                    has_error,
                                                    cx,
                                                )),
                                        ),
                                )
                            }),
                    )
                    .when(!self.video_fullscreen && self.sidebar_visible, |el| {
                        el.child(self.render_sidebar(win_w, cx))
                    }),
            )
            .when(self.show_shortcuts, |el| {
                el.child(self.render_shortcuts_overlay(cx))
            })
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
    seed_light: bool,
    seed_sidebar: Option<SidebarTab>,
    seed_width: Option<f32>,
    seed_height: Option<f32>,
    seed_shortcuts: bool,
    seed_error: bool,
    seed_toast: Option<String>,
    seed_select_note: Option<usize>,
}

/// Studio folder for launches without a useful working directory, such as from Finder.
/// `scripts/install_app.sh` sets it in the app bundle.
fn bundled_project_root() -> Option<PathBuf> {
    std::env::var_os("NITPICK_PROJECT_ROOT")
        .map(PathBuf::from)
        .filter(|root| root.is_dir())
}

/// Most recently opened video that still exists, else the studio's default render.
fn default_video_path(project_root: &Path) -> PathBuf {
    ReviewDb::open(project_root)
        .and_then(|db| db.list_videos())
        .unwrap_or_default()
        .into_iter()
        .map(|video| video.path)
        .find(|path| path.is_file())
        .unwrap_or_else(|| project_root.join("output/final.mp4"))
}

fn parse_launch_args() -> LaunchArgs {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let project_root = if let Some(root) = bundled_project_root() {
        root
    } else if cwd.join("output/final.mp4").exists() || cwd.join("work").exists() {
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
    let mut seed_light = false;
    let mut seed_sidebar: Option<SidebarTab> = None;
    let mut seed_width: Option<f32> = None;
    let mut seed_height: Option<f32> = None;
    let mut seed_shortcuts = false;
    let mut seed_error = false;
    let mut seed_toast: Option<String> = None;
    let mut seed_select_note: Option<usize> = None;
    let mut positional_video: Option<PathBuf> = None;

    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dev" | "--test" => dev_mode = true,
            "--seed-fullscreen" => seed_fullscreen = true,
            "--seed-end" => seed_end = true,
            "--seed-light" => seed_light = true,
            "--seed-shortcuts" => seed_shortcuts = true,
            "--seed-error" => seed_error = true,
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
            "--seed-sidebar" => {
                if let Some(val) = args.next() {
                    seed_sidebar = match val.to_lowercase().as_str() {
                        "transcript" => Some(SidebarTab::Transcript),
                        "library" | "videos" => Some(SidebarTab::Videos),
                        _ => Some(SidebarTab::Feedback),
                    };
                }
            }
            "--seed-width" => {
                if let Some(val) = args.next() {
                    seed_width = val.parse::<f32>().ok();
                }
            }
            "--seed-height" => {
                if let Some(val) = args.next() {
                    seed_height = val.parse::<f32>().ok();
                }
            }
            "--seed-toast" => {
                if let Some(val) = args.next() {
                    seed_toast = Some(val);
                }
            }
            "--seed-select-note" => {
                if let Some(val) = args.next() {
                    seed_select_note = val.parse::<usize>().ok();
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

    let video_path = positional_video.unwrap_or_else(|| default_video_path(&project_root));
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
        seed_light,
        seed_sidebar,
        seed_width,
        seed_height,
        seed_shortcuts,
        seed_error,
        seed_toast,
        seed_select_note,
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
        eprintln!("[nitpick mcp] fatal: {err}");
        std::process::exit(1);
    }
    true
}

fn main() {
    if maybe_run_mcp_mode() {
        return;
    }

    let launch = parse_launch_args();
    let project_root = launch.project_root.clone();
    let video_path = launch.video_path.clone();
    let dev_mode = launch.dev_mode;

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
    let reopen_tx = ipc_tx.clone();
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

    let application = Application::new();
    // Clicking the Dock icon after the window was closed brings the last video back.
    let reopen_root = project_root.clone();
    application.on_reopen(move |_| {
        let _ = reopen_tx.send(default_video_path(&reopen_root));
    });
    application.run(move |cx: &mut App| {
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
            KeyBinding::new("cmd-z", UndoDeleteNote, ws),
            KeyBinding::new("f", ToggleFullScreen, ws),
            KeyBinding::new("shift-/", ToggleShortcutsAction, ws),
            KeyBinding::new("escape", ExitFullScreen, ws),
            KeyBinding::new("ctrl-cmd-f", ToggleFullScreen, None),
            KeyBinding::new("cmd-/", StartComment, None),
            KeyBinding::new("cmd-\\", ToggleSidebarAction, None),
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

        cx.set_menus(vec![
            Menu {
                name: "Nitpick".into(),
                items: vec![
                    MenuItem::os_submenu("Services", SystemMenuType::Services),
                    MenuItem::separator(),
                    MenuItem::action("Quit Nitpick", QuitApp),
                ],
            },
            Menu {
                name: "File".into(),
                items: vec![
                    MenuItem::action("New Tab…", OpenVideoTab),
                    MenuItem::action("Copy Notes for Agent", CopyAgentPrompt),
                    MenuItem::separator(),
                    MenuItem::action("Close Tab", CloseActiveTab),
                ],
            },
            Menu {
                name: "Edit".into(),
                items: vec![
                    MenuItem::action("Undo Delete Note (⌘Z)", UndoDeleteNote),
                    MenuItem::separator(),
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
                    MenuItem::action("Toggle Inspector Sidebar (⌘\\)", ToggleSidebarAction),
                    MenuItem::separator(),
                    MenuItem::action("Toggle Light / Dark Theme", ToggleThemeAction),
                    MenuItem::action("Keyboard Shortcuts (?)", ToggleShortcutsAction),
                ],
            },
            Menu {
                name: "Playback".into(),
                items: vec![
                    MenuItem::action("Play / Pause", TogglePlay),
                    MenuItem::action("Shuttle Forward / Speed Up (L)", ShuttleForward),
                    MenuItem::action("Stop & Reset 1× (K)", ShuttleStop),
                    MenuItem::action("Shuttle Reverse (J)", ShuttleReverse),
                    MenuItem::separator(),
                    MenuItem::action("Increase Speed (=)", SpeedUp),
                    MenuItem::action("Decrease Speed (-)", SpeedDown),
                    MenuItem::action("Prev Frame (,)", StepFrameBack),
                    MenuItem::action("Next Frame (.)", StepFrameForward),
                    MenuItem::separator(),
                    MenuItem::action("Mark In (I)", MarkIn),
                    MenuItem::action("Mark Out (O)", MarkOut),
                    MenuItem::action("Add Note at Playhead (C)", StartComment),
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

        let init_w = launch.seed_width.unwrap_or(1440.0).max(960.0);
        let init_h = launch.seed_height.unwrap_or(920.0).max(620.0);
        let bounds = Bounds::centered(None, size(px(init_w), px(init_h)), cx);

        if let Ok(handle) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(960.0), px(620.0))),
                titlebar: make_titlebar(),
                focus: true,
                ..Default::default()
            },
            move |window, cx| cx.new(|cx| ReviewApp::new(&launch, window, cx)),
        ) {
            cx.global_mut::<MainWindowHolder>().0 = Some(handle);
        }
        cx.activate(true);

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
                            let bounds = Bounds::centered(None, size(px(1440.0), px(920.0)), cx);
                            let recreate_args = LaunchArgs {
                                project_root: root,
                                video_path: new_video,
                                dev_mode,
                                seed_comment: None,
                                seed_hover_sec: None,
                                seed_fullscreen: false,
                                seed_rect: None,
                                seed_attach: None,
                                seed_end: false,
                                seed_light: false,
                                seed_sidebar: None,
                                seed_width: None,
                                seed_height: None,
                                seed_shortcuts: false,
                                seed_error: false,
                                seed_toast: None,
                                seed_select_note: None,
                            };
                            if let Ok(h) = cx.open_window(
                                WindowOptions {
                                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                                    window_min_size: Some(size(px(960.0), px(620.0))),
                                    titlebar: make_titlebar(),
                                    focus: true,
                                    ..Default::default()
                                },
                                move |window, cx| {
                                    cx.new(|cx| ReviewApp::new(&recreate_args, window, cx))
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
