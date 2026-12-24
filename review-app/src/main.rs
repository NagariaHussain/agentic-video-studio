mod db;
mod model;
mod player;
mod text_input;
mod theme;

use std::cell::Cell;
use std::collections::HashMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc;
use std::time::{Duration, Instant};

#[cfg(target_os = "macos")]
use core_foundation::base::TCFType;
#[cfg(target_os = "macos")]
use core_video::pixel_buffer::CVPixelBuffer;
use gpui::{
    App, Application, Bounds, ClipboardItem, Context, CursorStyle, Entity, FocusHandle, Focusable,
    Global, KeyBinding, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit,
    PathBuilder, PathPromptOptions, Pixels, SharedString, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowOptions, actions, canvas, div, fill, point, prelude::*, px, rgb, rgba,
    size, surface,
};

use db::{ReviewDb, VideoRecord};
use model::{
    FEEDBACK_TAGS, FeedbackItem, TimelineEntry, TranscriptCue, build_agent_prompt, format_mmss,
    format_timecode, is_same_file, load_timeline_map, load_transcript_cues, resolve_entry_at,
};
use player::VideoPlayer;
use text_input::{TextInput, TextInputEvent, bind_text_input_keys};
use theme::{ShadcnTheme, ThemeMode};

actions!(
    studio_review,
    [
        TogglePlay,
        SeekBack2,
        SeekForward2,
        SeekBack10,
        SeekForward10,
        SeekBack5,
        SeekForward5,
        PausePlayback,
        StartComment,
        OpenVideo,
        OpenVideoNewWindow,
        QuitApp,
    ]
);

const IPC_SOCKET_PATH: &str = "/tmp/studio-review.sock";

#[derive(Default)]
struct WindowRegistry {
    windows: HashMap<PathBuf, WindowHandle<ReviewApp>>,
    cascade_index: usize,
}

impl Global for WindowRegistry {}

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

struct SocketCleanup;
impl Drop for SocketCleanup {
    fn drop(&mut self) {
        let _ = fs::remove_file(IPC_SOCKET_PATH);
    }
}

fn open_or_focus_video_window(project_root: PathBuf, video_path: PathBuf, cx: &mut App) {
    let canon = canonical_video_path(&video_path);

    // 1. If a live window is already showing this exact video, bring it to front.
    let existing = cx
        .try_global::<WindowRegistry>()
        .and_then(|reg| reg.windows.get(&canon).copied());
    if let Some(handle) = existing {
        let still_alive = handle
            .update(cx, |_app, window, _cx| {
                window.activate_window();
            })
            .is_ok();
        if still_alive {
            cx.activate(true);
            return;
        }
        // Closed earlier — prune stale entry.
        if cx.has_global::<WindowRegistry>() {
            cx.global_mut::<WindowRegistry>().windows.remove(&canon);
        }
    }

    // 2. Otherwise open a brand-new cascaded window for this video.
    let cascade = cx
        .try_global::<WindowRegistry>()
        .map(|r| r.cascade_index % 6)
        .unwrap_or(0);
    let mut bounds = Bounds::centered(None, size(px(1440.0), px(900.0)), cx);
    let offset = px((cascade as f32) * 32.0);
    bounds.origin.x += offset;
    bounds.origin.y += offset;

    let title = format!(
        "Studio Review — {}",
        canon
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
    );
    let root_for_win = project_root.clone();
    let path_for_win = canon.clone();

    if let Ok(handle) = cx.open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: false,
                traffic_light_position: None,
            }),
            focus: true,
            ..Default::default()
        },
        move |window, cx| cx.new(|cx| ReviewApp::new(root_for_win, path_for_win, window, cx)),
    ) {
        if cx.has_global::<WindowRegistry>() {
            let reg = cx.global_mut::<WindowRegistry>();
            reg.windows.insert(canon, handle);
            reg.cascade_index += 1;
        }
        cx.activate(true);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SidebarTab {
    Feedback,
    Transcript,
    Videos,
}

struct ReviewApp {
    project_root: PathBuf,
    db: ReviewDb,
    video_id: i64,
    video_path: PathBuf,
    player: Option<VideoPlayer>,
    #[cfg(target_os = "macos")]
    current_frame: Option<CVPixelBuffer>,
    current_time: f64,
    duration: f64,
    is_playing: bool,
    entries: Vec<TimelineEntry>,
    transcript: Vec<TranscriptCue>,
    feedback: Vec<FeedbackItem>,
    videos: Vec<VideoRecord>,

    // Comment composer state
    comment_input: Entity<TextInput>,
    selected_tag_idx: usize,
    locked_start_sec: Option<f64>,
    locked_end_sec: Option<f64>,
    copied_until: Option<Instant>,

    // Play/Pause HUD overlay state
    hud_until: Option<Instant>,
    hud_playing: bool,

    // Timeline scrubbing & Shift+Drag range selection state
    scrubber_bounds: Rc<Cell<Bounds<Pixels>>>,
    is_scrubbing: bool,
    is_range_selecting: bool,
    range_anchor_sec: Option<f64>,

    // UI state
    theme_mode: ThemeMode,
    active_tab: SidebarTab,
    focus_handle: FocusHandle,
}

impl ReviewApp {
    fn new(
        project_root: PathBuf,
        video_path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let db = ReviewDb::open(&project_root).expect("failed to open SQLite review database");
        let player = VideoPlayer::open(&video_path);

        let timeline = load_timeline_map(&project_root);
        let matches_timeline = timeline
            .as_ref()
            .and_then(|t| t.output_video.as_deref())
            .map(|p| is_same_file(&video_path, std::path::Path::new(p)))
            .unwrap_or(false);
        let entries = if matches_timeline {
            timeline
                .as_ref()
                .map(|t| t.entries.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut duration = player.as_ref().map(|p| p.duration()).unwrap_or(0.0);
        if duration <= 0.1 && matches_timeline {
            duration = timeline
                .as_ref()
                .and_then(|t| t.actual_duration.or(t.expected_duration))
                .unwrap_or(1.0);
        }

        let transcript = if matches_timeline {
            load_transcript_cues(&project_root)
        } else {
            Vec::new()
        };

        let video_id = db.upsert_video(&video_path, duration).unwrap_or(1);
        let feedback = db.list_feedback(video_id).unwrap_or_default();
        let videos = db.list_videos().unwrap_or_default();

        let comment_input = cx.new(|cx| {
            TextInput::new(
                "Add timestamped feedback… (Enter to save, Esc to cancel)",
                cx,
            )
        });

        cx.subscribe_in(
            &comment_input,
            window,
            |this, _, event: &TextInputEvent, window, cx| match event {
                TextInputEvent::Submit => this.save_current_comment(window, cx),
                TextInputEvent::Escape => {
                    this.locked_start_sec = None;
                    this.locked_end_sec = None;
                    window.focus(&this.focus_handle);
                    cx.notify();
                }
            },
        )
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
        window.focus(&focus_handle);

        Self {
            project_root,
            db,
            video_id,
            video_path,
            player,
            #[cfg(target_os = "macos")]
            current_frame: None,
            current_time: 0.0,
            duration: duration.max(1.0),
            is_playing: false,
            entries,
            transcript,
            feedback,
            videos,
            comment_input,
            selected_tag_idx: 0,
            locked_start_sec: None,
            locked_end_sec: None,
            copied_until: None,
            hud_until: None,
            hud_playing: false,
            scrubber_bounds: Rc::new(Cell::new(Bounds::default())),
            is_scrubbing: false,
            is_range_selecting: false,
            range_anchor_sec: None,
            theme_mode: ThemeMode::Dark,
            active_tab: SidebarTab::Feedback,
            focus_handle,
        }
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
                dirty = true;
            }
        }

        if let Some(player) = &self.player {
            let playing = player.is_playing();
            let t = player.current_time();
            let d = player.duration();
            if d > 0.1 && (d - self.duration).abs() > 0.05 {
                self.duration = d;
                self.db.update_video_duration(self.video_id, d);
                dirty = true;
            }
            if playing != self.is_playing {
                self.is_playing = playing;
                dirty = true;
            }
            if (t - self.current_time).abs() > 0.015 {
                self.current_time = t;
                dirty = true;
            }

            #[cfg(target_os = "macos")]
            if let Some(frame) = player.copy_current_frame() {
                let changed = self
                    .current_frame
                    .as_ref()
                    .map(|prev| prev.as_concrete_TypeRef() != frame.as_concrete_TypeRef())
                    .unwrap_or(true);
                if changed {
                    self.current_frame = Some(frame);
                    dirty = true;
                }
            }
        }

        if dirty {
            cx.notify();
        }
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if let Some(player) = &self.player {
            let playing = player.toggle_play();
            self.is_playing = playing;
            self.hud_playing = playing;
            self.hud_until = Some(Instant::now() + Duration::from_millis(650));
            cx.notify();
        }
    }

    fn seek_to(&mut self, target: f64, cx: &mut Context<Self>) {
        let clamped = target.clamp(0.0, self.duration.max(0.0));
        self.current_time = clamped;
        if let Some(player) = &self.player {
            player.seek(clamped);
        }
        cx.notify();
    }

    fn seek_by(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.seek_to(self.current_time + delta, cx);
    }

    fn toggle_play_action(&mut self, _: &TogglePlay, _w: &mut Window, cx: &mut Context<Self>) {
        self.toggle_playback(cx);
    }

    fn pause_action(&mut self, _: &PausePlayback, _w: &mut Window, cx: &mut Context<Self>) {
        if let Some(player) = &self.player {
            player.pause();
            self.is_playing = false;
            self.hud_playing = false;
            self.hud_until = Some(Instant::now() + Duration::from_millis(650));
            cx.notify();
        }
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
        if let Some(player) = &self.player {
            player.pause();
            self.is_playing = false;
        }
        self.locked_start_sec = Some(self.current_time);
        self.locked_end_sec = None;
        self.active_tab = SidebarTab::Feedback;
        let input_focus = self.comment_input.read(cx).focus_handle(cx);
        window.focus(&input_focus);
        cx.notify();
    }

    fn refresh_db_lists(&mut self) {
        self.feedback = self.db.list_feedback(self.video_id).unwrap_or_default();
        self.videos = self.db.list_videos().unwrap_or_default();
    }

    fn save_current_comment(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.comment_input.read(cx).text().trim().to_string();
        if text.is_empty() {
            return;
        }
        let ts = self.locked_start_sec.unwrap_or(self.current_time);
        let end_sec = self.locked_end_sec.filter(|&e| e > ts + 0.05);
        let (cut_id, layout, source_sec) =
            if let Some((entry, src)) = resolve_entry_at(&self.entries, ts) {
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

        let _ = self.db.insert_feedback(
            self.video_id,
            ts,
            end_sec,
            FEEDBACK_TAGS[self.selected_tag_idx],
            &text,
            cut_id.as_deref(),
            layout.as_deref(),
            source_sec,
            false,
        );
        self.refresh_db_lists();

        self.comment_input
            .update(cx, |input, cx| input.clear(window, cx));
        self.locked_start_sec = None;
        self.locked_end_sec = None;
        window.focus(&self.focus_handle);
        cx.notify();
    }

    fn toggle_resolved(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = self.db.toggle_resolved(id);
        self.refresh_db_lists();
        cx.notify();
    }

    fn delete_feedback(&mut self, id: i64, cx: &mut Context<Self>) {
        let _ = self.db.delete_feedback(id);
        self.refresh_db_lists();
        cx.notify();
    }

    fn copy_agent_prompt(&mut self, cx: &mut Context<Self>) {
        let prompt = build_agent_prompt(self.db.path(), &self.video_path, &self.feedback);
        cx.write_to_clipboard(ClipboardItem::new_string(prompt));
        self.copied_until = Some(Instant::now() + Duration::from_secs(2));
        cx.notify();
    }

    fn open_video_dialog(&mut self, in_new_window: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !in_new_window {
            if let Some(p) = &self.player {
                p.pause();
                self.is_playing = false;
            }
        }
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                if in_new_window {
                    "Open Video in New Window"
                } else {
                    "Open Video to Review"
                }
                .into(),
            ),
        });
        let root = self.project_root.clone();
        let win_handle = window.window_handle();
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(Some(paths))) = receiver.await {
                if let Some(path) = paths.into_iter().next() {
                    if in_new_window {
                        let _ = cx.update(|cx| {
                            open_or_focus_video_window(root, path, cx);
                        });
                    } else {
                        let _ = win_handle.update(cx, |_, window, cx| {
                            let _ = this.update(cx, |app, cx| {
                                app.load_video(path, window, cx);
                            });
                        });
                    }
                }
            }
        })
        .detach();
    }

    fn load_video(&mut self, new_path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let old_canon = canonical_video_path(&self.video_path);
        let new_canon = canonical_video_path(&new_path);

        self.video_path = new_canon.clone();
        self.player = VideoPlayer::open(&new_canon);
        #[cfg(target_os = "macos")]
        {
            self.current_frame = None;
        }
        self.current_time = 0.0;
        self.is_playing = false;
        self.hud_until = None;
        self.locked_start_sec = None;
        self.locked_end_sec = None;

        let timeline = load_timeline_map(&self.project_root);
        let matches_timeline = timeline
            .as_ref()
            .and_then(|t| t.output_video.as_deref())
            .map(|p| is_same_file(&new_canon, std::path::Path::new(p)))
            .unwrap_or(false);

        self.entries = if matches_timeline {
            timeline
                .as_ref()
                .map(|t| t.entries.clone())
                .unwrap_or_default()
        } else {
            Vec::new()
        };
        let mut dur = self.player.as_ref().map(|p| p.duration()).unwrap_or(0.0);
        if dur <= 0.1 && matches_timeline {
            dur = timeline
                .as_ref()
                .and_then(|t| t.actual_duration.or(t.expected_duration))
                .unwrap_or(1.0);
        }
        self.duration = dur.max(1.0);

        self.transcript = if matches_timeline {
            load_transcript_cues(&self.project_root)
        } else {
            Vec::new()
        };

        self.video_id = self
            .db
            .upsert_video(&new_canon, self.duration)
            .unwrap_or(self.video_id);
        self.refresh_db_lists();
        self.active_tab = SidebarTab::Feedback;

        // Update window title and WindowRegistry key for this window
        let title = format!(
            "Studio Review — {}",
            new_canon
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("video.mp4")
        );
        window.set_window_title(&title);
        if let Some(typed_handle) = window.window_handle().downcast::<ReviewApp>() {
            if cx.has_global::<WindowRegistry>() {
                let reg = cx.global_mut::<WindowRegistry>();
                if old_canon != new_canon {
                    if reg.windows.get(&old_canon) == Some(&typed_handle) {
                        reg.windows.remove(&old_canon);
                    }
                }
                reg.windows.insert(new_canon, typed_handle);
            }
        }
        cx.notify();
    }

    fn time_at_mouse_x(&self, x: Pixels) -> Option<f64> {
        let b = self.scrubber_bounds.get();
        let track_x = f32::from(b.origin.x) + 10.0;
        let track_w = f32::from(b.size.width) - 20.0;
        if track_w <= 1.0 || self.duration <= 0.0 {
            return None;
        }
        let rel = ((f32::from(x) - track_x) / track_w).clamp(0.0, 1.0) as f64;
        Some(rel * self.duration)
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
        if let (Some(st), Some(en)) = (self.locked_start_sec, self.locked_end_sec) {
            if en - st >= 0.1 {
                self.seek_to(st, cx);
                self.active_tab = SidebarTab::Feedback;
                let input_focus = self.comment_input.read(cx).focus_handle(cx);
                window.focus(&input_focus);
            } else {
                self.locked_end_sec = None;
            }
        }
        cx.notify();
    }

    fn layout_color(layout: &str) -> u32 {
        match layout {
            "talking_head" => 0x3b82f6, // blue-500
            "pip" => 0x8b5cf6,          // violet-500
            "screen_only" => 0x10b981,  // emerald-500
            "split" => 0xf59e0b,        // amber-500
            _ => 0x71717a,              // zinc-500
        }
    }

    fn render_top_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let active_entry = resolve_entry_at(&self.entries, self.current_time);
        let open_count = self.feedback.iter().filter(|i| !i.resolved).count();
        let copied = self.copied_until.is_some();
        let file_label = self
            .video_path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("video.mp4")
            .to_string();

        div()
            .flex()
            .items_center()
            .justify_between()
            .h(px(52.0))
            .px_4()
            .bg(t.background)
            .border_b_1()
            .border_color(t.border)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .child(
                        // Minimal brand mark + title
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .size(px(22.0))
                                    .rounded_md()
                                    .bg(t.primary)
                                    .text_color(t.primary_foreground)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_size(px(11.0))
                                    .child("S"),
                            )
                            .child(
                                div()
                                    .text_size(px(13.0))
                                    .text_color(t.foreground)
                                    .child("Studio Review"),
                            ),
                    )
                    .child(div().w(px(1.0)).h(px(18.0)).bg(t.border))
                    .child(
                        // shadcn Outline Button: Open Video (current window)
                        div()
                            .id("open-video-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .bg(t.background)
                            .hover(|s| s.bg(t.accent))
                            .border_1()
                            .border_color(t.border)
                            .text_size(px(12.0))
                            .text_color(t.foreground)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_video_dialog(false, window, cx)
                            }))
                            .child("Open…"),
                    )
                    .child(
                        // shadcn Outline Button: Open Video in a New Window
                        div()
                            .id("new-window-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .bg(t.background)
                            .hover(|s| s.bg(t.accent))
                            .border_1()
                            .border_color(t.border)
                            .text_size(px(12.0))
                            .text_color(t.muted_foreground)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.open_video_dialog(true, window, cx)
                            }))
                            .child("+ Window"),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(t.muted_foreground)
                            .child(file_label),
                    )
                    .child(
                        // shadcn Secondary Badge: Timecode
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_md()
                            .bg(t.secondary)
                            .text_color(t.secondary_foreground)
                            .text_size(px(12.0))
                            .child(format!(
                                "{} / {}",
                                format_timecode(self.current_time),
                                format_mmss(self.duration)
                            )),
                    )
                    .when_some(active_entry, |el, (entry, src_t)| {
                        let dot = Self::layout_color(&entry.layout);
                        el.child(
                            // shadcn Outline Badge with subtle layout dot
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
                                .child(div().size(px(7.0)).rounded_full().bg(rgb(dot)))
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
                    }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        // Theme toggle (shadcn outline button)
                        div()
                            .id("theme-toggle-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .bg(t.background)
                            .hover(|s| s.bg(t.accent))
                            .border_1()
                            .border_color(t.border)
                            .text_size(px(12.0))
                            .text_color(t.muted_foreground)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_theme(cx)))
                            .child(match self.theme_mode {
                                ThemeMode::Dark => "Light",
                                ThemeMode::Light => "Dark",
                            }),
                    )
                    .child(
                        // shadcn Primary Button: Copy Prompt
                        div()
                            .id("copy-prompt-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .cursor(CursorStyle::PointingHand)
                            .bg(if copied { t.success } else { t.primary })
                            .hover(|s| s.bg(if copied { t.success } else { t.primary_hover }))
                            .text_size(px(12.0))
                            .text_color(if copied {
                                rgb(0xffffff)
                            } else {
                                t.primary_foreground
                            })
                            .on_click(cx.listener(|this, _, _, cx| this.copy_agent_prompt(cx)))
                            .child(if copied {
                                SharedString::from("Copied Prompt")
                            } else {
                                SharedString::from(format!("Copy Prompt ({open_count})"))
                            }),
                    ),
            )
    }

    fn render_play_pause_overlay(&self) -> impl IntoElement {
        let show_paused = !self.is_playing;
        let show_transient = self.hud_until.is_some();
        let visible = show_paused || show_transient;
        let draw_play_icon = if show_transient {
            self.hud_playing
        } else {
            true // When paused, show Play icon inviting click/Space
        };
        let status_text = if self.is_playing {
            format!("Playing · {}", format_timecode(self.current_time))
        } else {
            format!("Paused · {}", format_timecode(self.current_time))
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
                    // Translucent shadcn glass circle with crisp geometric Play/Pause icon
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
                                    let cx = f32::from(bounds.origin.x)
                                        + f32::from(bounds.size.width) * 0.5;
                                    let cy = f32::from(bounds.origin.y)
                                        + f32::from(bounds.size.height) * 0.5;

                                    if draw_play_icon {
                                        // Crisp centered Play triangle (slightly optically offset right)
                                        let mut builder = PathBuilder::fill();
                                        builder.move_to(point(px(cx - 8.0), px(cy - 13.0)));
                                        builder.line_to(point(px(cx + 14.0), px(cy)));
                                        builder.line_to(point(px(cx - 8.0), px(cy + 13.0)));
                                        builder.close();
                                        if let Ok(path) = builder.build() {
                                            window.paint_path(path, rgb(0xfafafa));
                                        }
                                    } else {
                                        // Crisp centered Pause double bars
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(cx - 10.0), px(cy - 12.0)),
                                                size(px(6.5), px(24.0)),
                                            ),
                                            rgb(0xfafafa),
                                        ));
                                        window.paint_quad(fill(
                                            Bounds::new(
                                                point(px(cx + 3.5), px(cy - 12.0)),
                                                size(px(6.5), px(24.0)),
                                            ),
                                            rgb(0xfafafa),
                                        ));
                                    }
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

    fn render_timeline_scrubber(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let entries = self.entries.clone();
        let feedback = self.feedback.clone();
        let duration = self.duration.max(0.001);
        let current_time = self.current_time;
        let selected_range = match (self.locked_start_sec, self.locked_end_sec) {
            (Some(st), Some(en)) if en > st + 0.02 => Some((st, en)),
            _ => None,
        };
        let bounds_cell = self.scrubber_bounds.clone();
        let rail_color = t.secondary;
        let playhead_color = t.foreground;
        let pin_open = t.warning;
        let pin_done = t.muted_foreground;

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
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if ev.modifiers.shift {
                        if let Some(p) = &this.player {
                            p.pause();
                            this.is_playing = false;
                        }
                        if let Some(anchor) = this.time_at_mouse_x(ev.position.x) {
                            this.is_range_selecting = true;
                            this.is_scrubbing = false;
                            this.range_anchor_sec = Some(anchor);
                            this.locked_start_sec = Some(anchor);
                            this.locked_end_sec = Some(anchor);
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
                if this.is_range_selecting {
                    if let (Some(anchor), Some(cur)) =
                        (this.range_anchor_sec, this.time_at_mouse_x(ev.position.x))
                    {
                        this.locked_start_sec = Some(anchor.min(cur));
                        this.locked_end_sec = Some(anchor.max(cur));
                        this.seek_to(cur, cx);
                    }
                } else if this.is_scrubbing {
                    this.seek_from_mouse_x(ev.position.x, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.is_scrubbing = false;
                    this.finish_range_selection(window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, window, cx| {
                    this.is_scrubbing = false;
                    this.finish_range_selection(window, cx);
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

                        // Base rail
                        window.paint_quad(fill(
                            Bounds::new(point(px(track_x), px(bar_y)), size(px(track_w), px(bar_h))),
                            rail_color,
                        ));

                        // Cut/layout segments when available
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

                        // Played progress fill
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

                        // Active Shift+Drag selection range band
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

                        // Feedback comment pins (and range spans for saved range notes)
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

                        // Playhead needle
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
            )
    }

    fn render_transport_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let rate = self.player.as_ref().map(|p| p.rate()).unwrap_or(1.0);
        let speeds: &[f32] = &[0.75, 1.0, 1.25, 1.5, 2.0];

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
                    .child(
                        // shadcn Primary Button: Play / Pause
                        div()
                            .id("play-pause-btn")
                            .px_3()
                            .py_1()
                            .rounded_md()
                            .bg(t.primary)
                            .hover(|s| s.bg(t.primary_hover))
                            .text_size(px(12.0))
                            .text_color(t.primary_foreground)
                            .cursor(CursorStyle::PointingHand)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx)))
                            .child(if self.is_playing { "Pause" } else { "Play" }),
                    )
                    .child(nav_btn("back-5s", "-5s", -5.0, cx))
                    .child(nav_btn("back-1s", "-1s", -1.0, cx))
                    .child(nav_btn("back-1f", "-1f", -1.0 / 30.0, cx))
                    .child(nav_btn("fwd-1f", "+1f", 1.0 / 30.0, cx))
                    .child(nav_btn("fwd-1s", "+1s", 1.0, cx))
                    .child(nav_btn("fwd-5s", "+5s", 5.0, cx)),
            )
            .child(
                // shadcn Toggle Group for playback speed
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
                                if let Some(p) = &mut this.player {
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
                    .when(!self.entries.is_empty(), |el| {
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
                        // shadcn Secondary Button with amber accent dot
                        div()
                            .id("drop-comment-btn")
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .px_3()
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
                                this.begin_comment(window, cx);
                            }))
                            .child(div().size(px(7.0)).rounded_full().bg(t.warning))
                            .child(format!("Comment @ {}", format_timecode(self.current_time))),
                    ),
            )
    }

    fn render_composer(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let start_ts = self.locked_start_sec.unwrap_or(self.current_time);
        let range_label = match self.locked_end_sec {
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
        let has_locked = self.locked_start_sec.is_some() || self.locked_end_sec.is_some();

        div()
            .flex()
            .flex_col()
            .gap_2p5()
            .p_3()
            .rounded_lg()
            .bg(t.card)
            .border_1()
            .border_color(if self.locked_start_sec.is_some() {
                t.ring
            } else {
                t.border
            })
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
                                        this.locked_start_sec = Some(this.current_time);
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
                                        if this.locked_start_sec.is_none() {
                                            this.locked_start_sec =
                                                Some((this.current_time - 2.0).max(0.0));
                                        }
                                        this.locked_end_sec = Some(this.current_time);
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
                                            this.locked_start_sec = None;
                                            this.locked_end_sec = None;
                                            cx.notify();
                                        }))
                                        .child("Clear"),
                                )
                            }),
                    )
                    .child(
                        // shadcn Badge / Toggle pills for category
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
                                    .hover(|s| s.bg(if selected { t.primary_hover } else { t.accent }))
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
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(self.comment_input.clone()))
                    .child(
                        div()
                            .id("save-comment-btn")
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
        let fb_count = self.feedback.len();
        let vid_count = self.videos.len();
        let active_tab = self.active_tab;

        let tab_btn = |id: &'static str, label: String, tab: SidebarTab, cx: &mut Context<Self>| {
            let active = active_tab == tab;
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
                    this.active_tab = tab;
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
                // shadcn TabsList container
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
                                format!("Notes ({fb_count})"),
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
                                format!("Videos ({vid_count})"),
                                SidebarTab::Videos,
                                cx,
                            )),
                    ),
            )
            .child(match active_tab {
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
                    .child("SQLite · work/review.db")
                    .child("⇧Drag: Range · C: Note · ⌘O"),
            )
    }

    fn render_feedback_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        div()
            .id("feedback-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .when(self.feedback.is_empty(), |el| {
                el.child(
                    div()
                        .p_4()
                        .rounded_lg()
                        .bg(t.card)
                        .border_1()
                        .border_color(t.border)
                        .text_size(px(12.0))
                        .text_color(t.muted_foreground)
                        .child("No notes for this video yet. Press C (or click Comment) to leave timestamped feedback."),
                )
            })
            .children(self.feedback.iter().enumerate().map(|(idx, item)| {
                let ts = item.timestamp_sec;
                let item_id = item.id;
                let resolved = item.resolved;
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

                div()
                    .id(("fb-card", idx))
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded_lg()
                    .bg(if resolved { t.muted } else { t.card })
                    .hover(|s| s.bg(t.card_hover))
                    .border_1()
                    .border_color(t.border)
                    .cursor(CursorStyle::PointingHand)
                    .on_click(cx.listener(move |this, _, _, cx| {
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
                                    ),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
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
                                                this.delete_feedback(item_id, cx);
                                            }))
                                            .child("×"),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(if resolved {
                                t.muted_foreground
                            } else {
                                t.foreground
                            })
                            .child(item.text.clone()),
                    )
                    .when(!meta.is_empty(), |el| {
                        el.child(
                            div()
                                .text_size(px(11.0))
                                .text_color(t.muted_foreground)
                                .child(meta),
                        )
                    })
            }))
    }

    fn render_transcript_list(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        let cur_t = self.current_time;
        div()
            .id("transcript-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_1p5()
            .when(self.transcript.is_empty(), |el| {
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
            .children(self.transcript.iter().enumerate().map(|(idx, cue)| {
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
        div()
            .id("videos-scroll")
            .flex_1()
            .overflow_y_scroll()
            .p_3()
            .flex()
            .flex_col()
            .gap_2()
            .children(self.videos.iter().enumerate().map(|(idx, vid)| {
                let is_current = vid.id == self.video_id;
                let path_same_win = vid.path.clone();
                let path_new_win = vid.path.clone();
                let root_new_win = self.project_root.clone();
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
                        if !is_current {
                            this.load_video(path_same_win.clone(), window, cx);
                        }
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
                                    .flex()
                                    .items_center()
                                    .gap_1()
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
                                            .child(format!(
                                                "{} open / {}",
                                                vid.open_count, vid.total_count
                                            )),
                                    )
                                    .when(!is_current, |el| {
                                        el.child(
                                            div()
                                                .id(("vid-popout", idx))
                                                .px_1p5()
                                                .py_0p5()
                                                .rounded_sm()
                                                .bg(t.background)
                                                .hover(|s| s.bg(t.accent))
                                                .border_1()
                                                .border_color(t.border)
                                                .text_size(px(11.0))
                                                .text_color(t.foreground)
                                                .on_click(cx.listener(move |_, _, _, cx| {
                                                    open_or_focus_video_window(
                                                        root_new_win.clone(),
                                                        path_new_win.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child("↗"),
                                        )
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(11.0))
                            .text_color(t.muted_foreground)
                            .child(format!(
                                "{} · {}",
                                format_mmss(vid.duration_sec),
                                vid.path.display()
                            )),
                    )
            }))
    }
}

impl Focusable for ReviewApp {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ReviewApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme();
        div()
            .flex()
            .flex_col()
            .size_full()
            .bg(t.background)
            .text_color(t.foreground)
            .key_context("ReviewWorkspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::toggle_play_action))
            .on_action(cx.listener(Self::pause_action))
            .on_action(cx.listener(Self::start_comment_action))
            .on_action(cx.listener(|this, _: &SeekBack2, _, cx| this.seek_by(-2.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForward2, _, cx| this.seek_by(2.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBack5, _, cx| this.seek_by(-5.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForward5, _, cx| this.seek_by(5.0, cx)))
            .on_action(cx.listener(|this, _: &SeekBack10, _, cx| this.seek_by(-10.0, cx)))
            .on_action(cx.listener(|this, _: &SeekForward10, _, cx| this.seek_by(10.0, cx)))
            .on_action(cx.listener(|this, _: &OpenVideo, window, cx| {
                this.open_video_dialog(false, window, cx)
            }))
            .on_action(cx.listener(|this, _: &OpenVideoNewWindow, window, cx| {
                this.open_video_dialog(true, window, cx)
            }))
            .on_action(|_: &QuitApp, _, cx| cx.quit())
            .child(self.render_top_bar(cx))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .child(
                        // Left: Video Stage + Scrubber + Transport + Composer
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .p_4()
                            .gap_3()
                            .child(
                                // Video Stage + Play/Pause Overlay
                                div()
                                    .id("video-stage")
                                    .relative()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .rounded_lg()
                                    .overflow_hidden()
                                    .bg(rgb(0x000000))
                                    .border_1()
                                    .border_color(t.border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor(CursorStyle::PointingHand)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        window.focus(&this.focus_handle);
                                        this.toggle_playback(cx);
                                    }))
                                    .child({
                                        #[cfg(target_os = "macos")]
                                        {
                                            if let Some(frame) = self.current_frame.clone() {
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
                                    .child(self.render_play_pause_overlay()),
                            )
                            .child(self.render_timeline_scrubber(cx))
                            .child(self.render_transport_bar(cx))
                            .child(self.render_composer(cx)),
                    )
                    .child(self.render_sidebar(cx)),
            )
    }
}

fn resolve_paths() -> (PathBuf, PathBuf) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let project_root = if cwd.join("output/final.mp4").exists() || cwd.join("work").exists() {
        cwd
    } else if let Some(parent) = cwd.parent() {
        parent.to_path_buf()
    } else {
        cwd
    };

    let video_path = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| project_root.join("output/final.mp4"));

    (project_root, video_path)
}

fn main() {
    let (project_root, video_path) = resolve_paths();

    // If Studio Review is already open, ask it to open a new window (or focus the existing one) and exit immediately.
    if try_send_to_existing_instance(&video_path) {
        return;
    }

    // Bind Unix IPC socket for subsequent launches
    let _ = fs::remove_file(IPC_SOCKET_PATH);
    let _socket_guard = SocketCleanup;
    let (ipc_tx, ipc_rx) = mpsc::channel::<PathBuf>();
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

    Application::new().run(move |cx: &mut App| {
        cx.set_global(WindowRegistry::default());
        bind_text_input_keys(cx);
        cx.bind_keys([
            KeyBinding::new("space", TogglePlay, Some("ReviewWorkspace")),
            KeyBinding::new("left", SeekBack2, Some("ReviewWorkspace")),
            KeyBinding::new("right", SeekForward2, Some("ReviewWorkspace")),
            KeyBinding::new("shift-left", SeekBack10, Some("ReviewWorkspace")),
            KeyBinding::new("shift-right", SeekForward10, Some("ReviewWorkspace")),
            KeyBinding::new("j", SeekBack5, Some("ReviewWorkspace")),
            KeyBinding::new("k", PausePlayback, Some("ReviewWorkspace")),
            KeyBinding::new("l", SeekForward5, Some("ReviewWorkspace")),
            KeyBinding::new("c", StartComment, Some("ReviewWorkspace")),
            KeyBinding::new("m", StartComment, Some("ReviewWorkspace")),
            KeyBinding::new("cmd-o", OpenVideo, None),
            KeyBinding::new("cmd-shift-o", OpenVideoNewWindow, None),
            KeyBinding::new("cmd-q", QuitApp, None),
        ]);

        // Poll IPC channel for new video open requests from other invocations
        let root_ipc = project_root.clone();
        cx.spawn(async move |cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(60))
                    .await;
                while let Ok(new_video) = ipc_rx.try_recv() {
                    let root = root_ipc.clone();
                    let _ = cx.update(|cx| {
                        open_or_focus_video_window(root, new_video, cx);
                    });
                }
            }
        })
        .detach();

        open_or_focus_video_window(project_root.clone(), video_path.clone(), cx);
    });
}
