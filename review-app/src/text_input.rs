use std::ops::Range;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardItem, Context, CursorStyle, ElementId,
    ElementInputHandler, Entity, EntityInputHandler, EventEmitter, FocusHandle, Focusable,
    GlobalElementId, KeyBinding, LayoutId, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PaintQuad, Pixels, Point, SharedString, Style, TextAlign, TextRun,
    UTF16Selection, UnderlineStyle, Window, WrappedLine, actions, div, fill, point, prelude::*, px,
    relative, size,
};
use unicode_segmentation::UnicodeSegmentation;

use crate::theme::{ShadcnTheme, ThemeMode};

actions!(
    review_text_input,
    [
        Backspace,
        Delete,
        Left,
        Right,
        Up,
        Down,
        SelectLeft,
        SelectRight,
        SelectUp,
        SelectDown,
        SelectAll,
        Home,
        End,
        Paste,
        Cut,
        Copy,
        Newline,
        Submit,
        EscapeInput,
    ]
);

#[derive(Debug, Clone)]
pub enum TextInputEvent {
    Submit,
    Escape,
    PasteImage,
}

pub fn bind_text_input_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("backspace", Backspace, Some("TextInput")),
        KeyBinding::new("delete", Delete, Some("TextInput")),
        KeyBinding::new("left", Left, Some("TextInput")),
        KeyBinding::new("right", Right, Some("TextInput")),
        KeyBinding::new("up", Up, Some("TextInput")),
        KeyBinding::new("down", Down, Some("TextInput")),
        KeyBinding::new("shift-left", SelectLeft, Some("TextInput")),
        KeyBinding::new("shift-right", SelectRight, Some("TextInput")),
        KeyBinding::new("shift-up", SelectUp, Some("TextInput")),
        KeyBinding::new("shift-down", SelectDown, Some("TextInput")),
        KeyBinding::new("cmd-a", SelectAll, Some("TextInput")),
        KeyBinding::new("cmd-v", Paste, Some("TextInput")),
        KeyBinding::new("cmd-c", Copy, Some("TextInput")),
        KeyBinding::new("cmd-x", Cut, Some("TextInput")),
        KeyBinding::new("home", Home, Some("TextInput")),
        KeyBinding::new("end", End, Some("TextInput")),
        KeyBinding::new("cmd-left", Home, Some("TextInput")),
        KeyBinding::new("cmd-right", End, Some("TextInput")),
        KeyBinding::new("shift-enter", Newline, Some("TextInput")),
        KeyBinding::new("enter", Submit, Some("TextInput")),
        KeyBinding::new("cmd-enter", Submit, Some("TextInput")),
        KeyBinding::new("escape", EscapeInput, Some("TextInput")),
    ]);
}

#[derive(Clone)]
struct LaidOutLine {
    /// Byte offset of the start of this paragraph in `content`.
    start_offset: usize,
    /// Vertical offset from the top of `TextElement` bounds.
    y_top: Pixels,
    /// Number of visual rows occupied by this wrapped paragraph (>= 1).
    visual_rows: usize,
    line: WrappedLine,
}

pub struct TextInput {
    focus_handle: FocusHandle,
    content: SharedString,
    placeholder: SharedString,
    theme_mode: ThemeMode,
    compact: bool,
    selected_range: Range<usize>,
    selection_reversed: bool,
    marked_range: Option<Range<usize>>,
    last_lines: Vec<LaidOutLine>,
    last_line_height: Pixels,
    last_bounds: Option<Bounds<Pixels>>,
    is_selecting: bool,
}

impl EventEmitter<TextInputEvent> for TextInput {}

impl TextInput {
    pub fn new(placeholder: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            content: "".into(),
            placeholder: placeholder.into(),
            theme_mode: ThemeMode::Dark,
            compact: false,
            selected_range: 0..0,
            selection_reversed: false,
            marked_range: None,
            last_lines: Vec::new(),
            last_line_height: px(20.0),
            last_bounds: None,
            is_selecting: false,
        }
    }

    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.theme_mode = mode;
        cx.notify();
    }

    pub fn set_compact(&mut self, compact: bool) {
        self.compact = compact;
    }

    pub fn set_placeholder(&mut self, placeholder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.placeholder = placeholder.into();
        cx.notify();
    }

    pub fn text(&self) -> &str {
        self.content.as_ref()
    }

    pub fn set_text(&mut self, text: impl Into<SharedString>, cx: &mut Context<Self>) {
        let s: SharedString = text.into();
        let len = s.len();
        self.content = s;
        self.selected_range = len..len;
        self.selection_reversed = false;
        self.marked_range = None;
        cx.notify();
    }

    pub fn clear(&mut self, _window: &Window, cx: &mut Context<Self>) {
        self.content = "".into();
        self.selected_range = 0..0;
        self.selection_reversed = false;
        self.marked_range = None;
        self.last_lines.clear();
        self.last_bounds = None;
        self.is_selecting = false;
        cx.notify();
    }

    fn left(&mut self, _: &Left, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.previous_boundary(self.cursor_offset()), window, cx);
        } else {
            self.move_to(self.selected_range.start, window, cx)
        }
    }

    fn right(&mut self, _: &Right, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            self.move_to(self.next_boundary(self.selected_range.end), window, cx);
        } else {
            self.move_to(self.selected_range.end, window, cx)
        }
    }

    fn up(&mut self, _: &Up, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.offset_vertical(self.cursor_offset(), -1);
        self.move_to(target, window, cx);
    }

    fn down(&mut self, _: &Down, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.offset_vertical(self.cursor_offset(), 1);
        self.move_to(target, window, cx);
    }

    fn select_left(&mut self, _: &SelectLeft, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.previous_boundary(self.cursor_offset()), window, cx);
    }

    fn select_right(&mut self, _: &SelectRight, window: &mut Window, cx: &mut Context<Self>) {
        self.select_to(self.next_boundary(self.cursor_offset()), window, cx);
    }

    fn select_up(&mut self, _: &SelectUp, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.offset_vertical(self.cursor_offset(), -1);
        self.select_to(target, window, cx);
    }

    fn select_down(&mut self, _: &SelectDown, window: &mut Window, cx: &mut Context<Self>) {
        let target = self.offset_vertical(self.cursor_offset(), 1);
        self.select_to(target, window, cx);
    }

    fn select_all(&mut self, _: &SelectAll, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
        self.select_to(self.content.len(), window, cx)
    }

    fn home(&mut self, _: &Home, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(0, window, cx);
    }

    fn end(&mut self, _: &End, window: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.content.len(), window, cx);
    }

    fn backspace(&mut self, _: &Backspace, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let prev = self.previous_boundary(self.cursor_offset());
            if self.cursor_offset() == prev {
                return;
            }
            self.select_to(prev, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn delete(&mut self, _: &Delete, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected_range.is_empty() {
            let next = self.next_boundary(self.cursor_offset());
            if self.cursor_offset() == next {
                return;
            }
            self.select_to(next, window, cx)
        }
        self.replace_text_in_range(None, "", window, cx)
    }

    fn newline(&mut self, _: &Newline, window: &mut Window, cx: &mut Context<Self>) {
        self.replace_text_in_range(None, "\n", window, cx);
    }

    fn submit(&mut self, _: &Submit, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Submit);
    }

    fn escape(&mut self, _: &EscapeInput, _window: &mut Window, cx: &mut Context<Self>) {
        cx.emit(TextInputEvent::Escape);
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.is_selecting = true;
        window.focus(&self.focus_handle);
        if event.modifiers.shift {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        } else {
            self.move_to(self.index_for_mouse_position(event.position), window, cx)
        }
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _window: &mut Window, _: &mut Context<Self>) {
        self.is_selecting = false;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_selecting {
            self.select_to(self.index_for_mouse_position(event.position), window, cx);
        }
    }

    fn paste(&mut self, _: &Paste, window: &mut Window, cx: &mut Context<Self>) {
        if crate::platform::has_clipboard_image() {
            cx.emit(TextInputEvent::PasteImage);
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let cleaned = text.replace("\r\n", "\n").replace('\r', "\n");
            self.replace_text_in_range(None, &cleaned, window, cx);
        }
    }

    fn copy(&mut self, _: &Copy, _: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
        }
    }

    fn cut(&mut self, _: &Cut, window: &mut Window, cx: &mut Context<Self>) {
        if !self.selected_range.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(
                self.content[self.selected_range.clone()].to_string(),
            ));
            self.replace_text_in_range(None, "", window, cx)
        }
    }

    fn move_to(&mut self, offset: usize, _window: &Window, cx: &mut Context<Self>) {
        let clamped = offset.min(self.content.len());
        self.selected_range = clamped..clamped;
        self.selection_reversed = false;
        cx.notify()
    }

    fn cursor_offset(&self) -> usize {
        if self.selection_reversed {
            self.selected_range.start
        } else {
            self.selected_range.end
        }
    }

    fn local_position_for_offset(&self, offset: usize) -> Point<Pixels> {
        position_for_offset_in_lines(&self.last_lines, offset, self.last_line_height)
    }

    fn index_for_local_position(&self, local: Point<Pixels>) -> usize {
        if self.content.is_empty() || self.last_lines.is_empty() {
            return 0;
        }
        let lh = self.last_line_height.max(px(1.0));
        if local.y < px(0.0) {
            return 0;
        }
        for laid in &self.last_lines {
            let y_bottom = laid.y_top + lh * laid.visual_rows as f32;
            if local.y < y_bottom {
                let max_row_y = lh * laid.visual_rows.saturating_sub(1) as f32;
                let rel_y = (local.y - laid.y_top).clamp(px(0.0), max_row_y);
                let rel_x = local.x.max(px(0.0));
                if laid.line.len() == 0 {
                    return laid.start_offset;
                }
                let local_idx = match laid
                    .line
                    .closest_index_for_position(point(rel_x, rel_y), lh)
                {
                    Ok(i) | Err(i) => i,
                };
                return (laid.start_offset + local_idx.min(laid.line.len()))
                    .min(self.content.len());
            }
        }
        self.content.len()
    }

    fn offset_vertical(&self, offset: usize, delta_rows: i32) -> usize {
        if self.content.is_empty() || self.last_lines.is_empty() {
            return 0;
        }
        let lh = self.last_line_height.max(px(1.0));
        let cur = self.local_position_for_offset(offset);
        let target_y = cur.y + lh * (delta_rows as f32) + lh * 0.5;
        if target_y < px(0.0) {
            return 0;
        }
        self.index_for_local_position(point(cur.x, target_y))
    }

    fn index_for_mouse_position(&self, position: Point<Pixels>) -> usize {
        if self.content.is_empty() {
            return 0;
        }
        let Some(bounds) = self.last_bounds else {
            return 0;
        };
        if position.y < bounds.top() {
            return 0;
        }
        if position.y > bounds.bottom() {
            return self.content.len();
        }
        self.index_for_local_position(point(position.x - bounds.left(), position.y - bounds.top()))
    }

    fn select_to(&mut self, offset: usize, _window: &Window, cx: &mut Context<Self>) {
        let clamped = offset.min(self.content.len());
        if self.selection_reversed {
            self.selected_range.start = clamped
        } else {
            self.selected_range.end = clamped
        }
        if self.selected_range.end < self.selected_range.start {
            self.selection_reversed = !self.selection_reversed;
            self.selected_range = self.selected_range.end..self.selected_range.start;
        }
        cx.notify()
    }

    fn offset_from_utf16(&self, offset: usize) -> usize {
        let mut utf8_offset = 0;
        let mut utf16_count = 0;
        for ch in self.content.chars() {
            if utf16_count >= offset {
                break;
            }
            utf16_count += ch.len_utf16();
            utf8_offset += ch.len_utf8();
        }
        utf8_offset
    }

    fn offset_to_utf16(&self, offset: usize) -> usize {
        let mut utf16_offset = 0;
        let mut utf8_count = 0;
        for ch in self.content.chars() {
            if utf8_count >= offset {
                break;
            }
            utf8_count += ch.len_utf8();
            utf16_offset += ch.len_utf16();
        }
        utf16_offset
    }

    fn range_to_utf16(&self, range: &Range<usize>) -> Range<usize> {
        self.offset_to_utf16(range.start)..self.offset_to_utf16(range.end)
    }

    fn range_from_utf16(&self, range_utf16: &Range<usize>) -> Range<usize> {
        self.offset_from_utf16(range_utf16.start)..self.offset_from_utf16(range_utf16.end)
    }

    fn previous_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .rev()
            .find_map(|(idx, _)| (idx < offset).then_some(idx))
            .unwrap_or(0)
    }

    fn next_boundary(&self, offset: usize) -> usize {
        self.content
            .grapheme_indices(true)
            .find_map(|(idx, _)| (idx > offset).then_some(idx))
            .unwrap_or(self.content.len())
    }
}

fn position_for_offset_in_lines(
    lines: &[LaidOutLine],
    offset: usize,
    line_height: Pixels,
) -> Point<Pixels> {
    if lines.is_empty() {
        return point(px(0.0), px(0.0));
    }
    for laid in lines {
        let end_offset = laid.start_offset + laid.line.len();
        if offset >= laid.start_offset && offset <= end_offset {
            let local = offset - laid.start_offset;
            let pos = laid
                .line
                .position_for_index(local, line_height)
                .unwrap_or(point(px(0.0), px(0.0)));
            return point(pos.x, laid.y_top + pos.y);
        }
    }
    let last = lines.last().unwrap();
    let pos = last
        .line
        .position_for_index(last.line.len(), line_height)
        .unwrap_or(point(px(0.0), px(0.0)));
    point(pos.x, last.y_top + pos.y)
}

fn shape_wrapped_lines(
    display_text: SharedString,
    font_size: Pixels,
    runs: &[TextRun],
    wrap_width: Pixels,
    line_height: Pixels,
    window: &Window,
) -> Vec<LaidOutLine> {
    let shaped = window
        .text_system()
        .shape_text(display_text, font_size, runs, Some(wrap_width), None)
        .unwrap_or_default();

    let mut out = Vec::with_capacity(shaped.len().max(1));
    let mut start_offset = 0usize;
    let mut y_top = px(0.0);
    for line in shaped {
        let visual_rows = line.wrap_boundaries().len() + 1;
        let len = line.len();
        out.push(LaidOutLine {
            start_offset,
            y_top,
            visual_rows,
            line,
        });
        start_offset += len + 1; // +1 skips the '\n' delimiter
        y_top += line_height * visual_rows as f32;
    }
    out
}

fn build_text_runs(
    content: &SharedString,
    placeholder: &SharedString,
    marked_range: Option<&Range<usize>>,
    theme: &ShadcnTheme,
    window: &Window,
) -> (SharedString, Vec<TextRun>, bool) {
    let style = window.text_style();
    let is_placeholder = content.is_empty();
    let (display_text, text_color) = if is_placeholder {
        (placeholder.clone(), theme.muted_foreground.into())
    } else {
        (content.clone(), style.color)
    };

    let run = TextRun {
        len: display_text.len(),
        font: style.font(),
        color: text_color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };

    let runs = if !is_placeholder {
        if let Some(marked) = marked_range {
            let start = marked.start.min(display_text.len());
            let end = marked.end.min(display_text.len()).max(start);
            vec![
                TextRun {
                    len: start,
                    ..run.clone()
                },
                TextRun {
                    len: end - start,
                    underline: Some(UnderlineStyle {
                        color: Some(run.color),
                        thickness: px(1.0),
                        wavy: false,
                    }),
                    ..run.clone()
                },
                TextRun {
                    len: display_text.len() - end,
                    ..run
                },
            ]
            .into_iter()
            .filter(|r| r.len > 0)
            .collect()
        } else {
            vec![run]
        }
    } else {
        vec![run]
    };

    (display_text, runs, is_placeholder)
}

impl EntityInputHandler for TextInput {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        actual_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let range = self.range_from_utf16(&range_utf16);
        actual_range.replace(self.range_to_utf16(&range));
        Some(self.content[range].to_string())
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.range_to_utf16(&self.selected_range),
            reversed: self.selection_reversed,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.marked_range
            .as_ref()
            .map(|range| self.range_to_utf16(range))
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.marked_range = None;
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        self.selected_range = range.start + new_text.len()..range.start + new_text.len();
        self.selection_reversed = false;
        self.marked_range.take();
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = range_utf16
            .as_ref()
            .map(|r| self.range_from_utf16(r))
            .or(self.marked_range.clone())
            .unwrap_or(self.selected_range.clone());

        self.content =
            (self.content[0..range.start].to_owned() + new_text + &self.content[range.end..])
                .into();
        if !new_text.is_empty() {
            self.marked_range = Some(range.start..range.start + new_text.len());
        } else {
            self.marked_range = None;
        }
        let insertion_start_utf16 = self.offset_to_utf16(range.start);
        let inserted_length_utf16 = new_text.encode_utf16().count();
        self.selected_range = new_selected_range_utf16
            .map(|selected| {
                self.range_from_utf16(
                    &(insertion_start_utf16 + selected.start.min(inserted_length_utf16)
                        ..insertion_start_utf16 + selected.end.min(inserted_length_utf16)),
                )
            })
            .unwrap_or_else(|| range.start + new_text.len()..range.start + new_text.len());
        self.selection_reversed = false;
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        if self.last_lines.is_empty() {
            return None;
        }
        let range = self.range_from_utf16(&range_utf16);
        let start_pos = self.local_position_for_offset(range.start);
        let end_pos = self.local_position_for_offset(range.end);
        Some(Bounds::from_corners(
            point(bounds.left() + start_pos.x, bounds.top() + start_pos.y),
            point(
                bounds.left() + end_pos.x,
                bounds.top() + end_pos.y + self.last_line_height,
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        pt: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        let local = self.last_bounds?.localize(&pt)?;
        let utf8_index = self.index_for_local_position(local);
        Some(self.offset_to_utf16(utf8_index))
    }
}

struct TextElement {
    input: Entity<TextInput>,
}

struct PrepaintState {
    lines: Vec<LaidOutLine>,
    line_height: Pixels,
    cursor: Option<PaintQuad>,
    selections: Vec<PaintQuad>,
}

impl IntoElement for TextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextElement {
    type RequestLayoutState = ();
    type PrepaintState = PrepaintState;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let mut style = Style::default();
        style.size.width = relative(1.).into();

        let input = self.input.read(cx);
        let theme = ShadcnTheme::from_mode(input.theme_mode);
        let (display_text, runs, _) = build_text_runs(
            &input.content,
            &input.placeholder,
            input.marked_range.as_ref(),
            &theme,
            window,
        );
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();

        let layout_id =
            window.request_measured_layout(style, move |known_dimensions, available_space, window, _cx| {
                let width = match known_dimensions.width {
                    Some(w) => w,
                    None => match available_space.width {
                        AvailableSpace::Definite(w) => w,
                        AvailableSpace::MinContent => px(120.0),
                        AvailableSpace::MaxContent => px(600.0),
                    },
                };
                let wrap_width = (width - px(2.0)).max(px(40.0));
                let lines = shape_wrapped_lines(
                    display_text.clone(),
                    font_size,
                    &runs,
                    wrap_width,
                    line_height,
                    window,
                );
                let total_rows: usize = lines.iter().map(|l| l.visual_rows).sum::<usize>().max(1);
                size(width, line_height * total_rows as f32)
            });

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let input = self.input.read(cx);
        let theme = ShadcnTheme::from_mode(input.theme_mode);
        let selected_range = input.selected_range.clone();
        let cursor = input.cursor_offset();
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();

        let (display_text, runs, is_placeholder) = build_text_runs(
            &input.content,
            &input.placeholder,
            input.marked_range.as_ref(),
            &theme,
            window,
        );
        let wrap_width = (bounds.size.width - px(2.0)).max(px(40.0));
        let lines = shape_wrapped_lines(display_text, font_size, &runs, wrap_width, line_height, window);

        let mut selections = Vec::new();
        let cursor_quad = if selected_range.is_empty() {
            let caret_pos = if is_placeholder {
                point(px(0.0), px(0.0))
            } else {
                position_for_offset_in_lines(&lines, cursor, line_height)
            };
            Some(fill(
                Bounds::new(
                    point(bounds.left() + caret_pos.x, bounds.top() + caret_pos.y + px(2.0)),
                    size(px(1.5), (line_height - px(4.0)).max(px(8.0))),
                ),
                theme.foreground,
            ))
        } else if !is_placeholder {
            for laid in &lines {
                let line_start = laid.start_offset;
                let line_len = laid.line.len();
                let line_end = line_start + line_len;
                if selected_range.end < line_start || selected_range.start > line_end {
                    continue;
                }
                let sel_start = selected_range.start.saturating_sub(line_start).min(line_len);
                let sel_end = selected_range.end.saturating_sub(line_start).min(line_len);
                let includes_newline = selected_range.end > line_end;

                // Collect byte boundaries of each visual row in this wrapped paragraph
                let mut row_bounds: Vec<usize> = Vec::with_capacity(laid.visual_rows + 1);
                row_bounds.push(0);
                for wb in laid.line.wrap_boundaries() {
                    if let Some(run) = laid.line.runs().get(wb.run_ix) {
                        if let Some(glyph) = run.glyphs.get(wb.glyph_ix) {
                            row_bounds.push(glyph.index);
                        }
                    }
                }
                row_bounds.push(line_len);

                for row_ix in 0..(row_bounds.len().saturating_sub(1)) {
                    let r_start = row_bounds[row_ix];
                    let r_end = row_bounds[row_ix + 1];
                    let hi_start = sel_start.max(r_start);
                    let hi_end = sel_end.min(r_end);
                    let is_last_row = row_ix + 2 == row_bounds.len();

                    if hi_start < hi_end || (is_last_row && includes_newline && sel_start <= r_end) {
                        let start_x = laid
                            .line
                            .unwrapped_layout
                            .x_for_index(hi_start)
                            - laid.line.unwrapped_layout.x_for_index(r_start);
                        let mut end_x = laid
                            .line
                            .unwrapped_layout
                            .x_for_index(hi_end)
                            - laid.line.unwrapped_layout.x_for_index(r_start);
                        if is_last_row && includes_newline {
                            end_x += px(6.0);
                        }
                        if end_x > start_x {
                            let y = bounds.top() + laid.y_top + line_height * row_ix as f32;
                            selections.push(fill(
                                Bounds::from_corners(
                                    point(bounds.left() + start_x, y),
                                    point(bounds.left() + end_x, y + line_height),
                                ),
                                theme.selection,
                            ));
                        }
                    }
                }
            }
            None
        } else {
            None
        };

        PrepaintState {
            lines,
            line_height,
            cursor: cursor_quad,
            selections,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let focus_handle = self.input.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.input.clone()),
            cx,
        );
        for selection in prepaint.selections.drain(..) {
            window.paint_quad(selection);
        }
        let line_height = prepaint.line_height;
        for laid in &prepaint.lines {
            let origin = point(bounds.origin.x, bounds.origin.y + laid.y_top);
            let _ = laid.line.paint(
                origin,
                line_height,
                TextAlign::Left,
                Some(bounds),
                window,
                cx,
            );
        }
        if focus_handle.is_focused(window)
            && let Some(cursor) = prepaint.cursor.take()
        {
            window.paint_quad(cursor);
        }
        let lines = std::mem::take(&mut prepaint.lines);
        self.input.update(cx, |input, _cx| {
            input.last_lines = lines;
            input.last_line_height = line_height;
            input.last_bounds = Some(bounds);
        });
    }
}

impl Focusable for TextInput {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let t = ShadcnTheme::from_mode(self.theme_mode);
        div()
            .w_full()
            .min_w_0()
            .min_h(px(if self.compact { 28.0 } else { 36.0 }))
            .px(px(if self.compact { 8.0 } else { 12.0 }))
            .py(px(if self.compact { 4.0 } else { 6.0 }))
            .rounded_md()
            .bg(t.input_bg)
            .border_1()
            .border_color(if is_focused { t.focus_accent } else { t.input_border })
            .text_color(t.foreground)
            .text_size(px(if self.compact { 12.0 } else { 13.0 }))
            .line_height(px(if self.compact { 18.0 } else { 20.0 }))
            .key_context("TextInput")
            .track_focus(&self.focus_handle)
            .cursor(CursorStyle::IBeam)
            .on_action(cx.listener(Self::backspace))
            .on_action(cx.listener(Self::delete))
            .on_action(cx.listener(Self::left))
            .on_action(cx.listener(Self::right))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::select_left))
            .on_action(cx.listener(Self::select_right))
            .on_action(cx.listener(Self::select_up))
            .on_action(cx.listener(Self::select_down))
            .on_action(cx.listener(Self::select_all))
            .on_action(cx.listener(Self::home))
            .on_action(cx.listener(Self::end))
            .on_action(cx.listener(Self::paste))
            .on_action(cx.listener(Self::cut))
            .on_action(cx.listener(Self::copy))
            .on_action(cx.listener(Self::newline))
            .on_action(cx.listener(Self::submit))
            .on_action(cx.listener(Self::escape))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .child(
                div()
                    .id("comment-input-scroll")
                    .w_full()
                    .min_w_0()
                    .max_h(px(104.0))
                    .overflow_y_scroll()
                    .child(TextElement { input: cx.entity() }),
            )
    }
}
