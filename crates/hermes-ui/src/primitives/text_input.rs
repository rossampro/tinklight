use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardEntry, ClipboardItem, ContentMask, Context, Edges,
    Element, ElementId, EventEmitter, FocusHandle, Focusable, Font, GlobalElementId, Hsla,
    ImageFormat, InspectorElementId, KeyDownEvent, LayoutId, PaintQuad, Pixels, Point, ShapedText,
    SharedString, Style, TextAlign, TextRun, TextSelectionKind, Window, div, point, prelude::*, px,
    relative, size,
};
use hermes_theme::{PortalPalette, TYPE_BODY, to_hsla};

const MAX_UNDO: usize = 64;

/// Actions emitted by `TextInput` to parent views (composer, palette, find bar, dialogs).
#[derive(Debug, Clone)]
pub enum TextInputAction {
    Changed(String),
    Submit(String),
    Escape,
    Up,
    Down,
    Tab,
    PasteImage { bytes: Vec<u8>, ext: String },
    PasteFiles(Vec<String>),
}

struct LastTextPaint {
    shaped: ShapedText,
    origin: Point<Pixels>,
    line_height: Pixels,
}

/// Native GPUI text input supporting cursor navigation, Shift selection, mouse click/drag
/// selection, Ctrl word jumps, real Ctrl+A select-all, Ctrl+C/X/V (incl. image/file paste),
/// Ctrl+Z undo, multiline Shift+Enter, and masking.
pub struct TextInput {
    pub text: String,
    pub cursor: usize,
    pub selection_anchor: Option<usize>,
    undo_stack: Vec<(String, usize)>,
    pub placeholder: String,
    pub masked: bool,
    pub multiline: bool,
    pub read_only: bool,
    pub font_size: f32,
    pub focus_handle: FocusHandle,
    last_paint: Rc<RefCell<Option<LastTextPaint>>>,
}

impl EventEmitter<TextInputAction> for TextInput {}

impl Focusable for TextInput {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl TextInput {
    pub fn new(
        cx: &mut Context<Self>,
        placeholder: impl Into<String>,
        multiline: bool,
        masked: bool,
    ) -> Self {
        Self {
            text: String::new(),
            cursor: 0,
            selection_anchor: None,
            undo_stack: Vec::new(),
            placeholder: placeholder.into(),
            masked,
            multiline,
            read_only: false,
            font_size: TYPE_BODY,
            focus_handle: cx.focus_handle(),
            last_paint: Rc::new(RefCell::new(None)),
        }
    }

    pub fn with_font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    pub fn set_text(&mut self, next: String, cx: &mut Context<Self>) {
        self.push_undo();
        self.text = next;
        self.cursor = self.text.len();
        self.selection_anchor = None;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            self.push_undo();
        }
        self.text.clear();
        self.cursor = 0;
        self.selection_anchor = None;
        cx.emit(TextInputAction::Changed(String::new()));
        cx.notify();
    }

    pub fn selection_range(&self) -> Option<Range<usize>> {
        let anchor = self.selection_anchor?;
        if anchor == self.cursor {
            return None;
        }
        let a = anchor.min(self.cursor).min(self.text.len());
        let b = anchor.max(self.cursor).min(self.text.len());
        Some(a..b)
    }

    fn push_undo(&mut self) {
        if self.undo_stack.len() >= MAX_UNDO {
            self.undo_stack.remove(0);
        }
        self.undo_stack.push((self.text.clone(), self.cursor));
    }

    fn delete_selection(&mut self) -> bool {
        if let Some(r) = self.selection_range() {
            self.text.drain(r.clone());
            self.cursor = r.start;
            self.selection_anchor = None;
            true
        } else {
            false
        }
    }

    pub fn insert_replacing_selection(&mut self, s: &str) {
        self.push_undo();
        self.delete_selection();
        self.text.insert_str(self.cursor, s);
        self.cursor += s.len();
    }

    pub fn undo(&mut self) -> bool {
        if let Some((prev_text, prev_cursor)) = self.undo_stack.pop() {
            self.text = prev_text;
            self.cursor = prev_cursor.min(self.text.len());
            self.selection_anchor = None;
            true
        } else {
            false
        }
    }

    fn move_cursor(&mut self, next_pos: usize, extend_selection: bool) {
        if extend_selection {
            if self.selection_anchor.is_none() {
                self.selection_anchor = Some(self.cursor);
            }
        } else {
            self.selection_anchor = None;
        }
        self.cursor = next_pos.min(self.text.len());
    }

    pub fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        let ctrl = ks.modifiers.control || ks.modifiers.platform;
        let shift = ks.modifiers.shift;
        let key = ks.key.as_str();

        if ctrl {
            match key {
                "v" if !self.read_only => {
                    if let Some(item) = cx.read_from_clipboard() {
                        for entry in item.entries() {
                            match entry {
                                ClipboardEntry::Image(img) => {
                                    let ext = match img.format {
                                        ImageFormat::Png => "png",
                                        ImageFormat::Jpeg => "jpg",
                                        ImageFormat::Webp => "webp",
                                        ImageFormat::Gif => "gif",
                                        _ => "png",
                                    }
                                    .to_string();
                                    cx.emit(TextInputAction::PasteImage {
                                        bytes: img.bytes.clone(),
                                        ext,
                                    });
                                    return;
                                }
                                ClipboardEntry::ExternalPaths(ext_paths) => {
                                    let paths: Vec<String> = ext_paths
                                        .paths()
                                        .iter()
                                        .map(|p| p.display().to_string())
                                        .collect();
                                    if !paths.is_empty() {
                                        cx.emit(TextInputAction::PasteFiles(paths));
                                        return;
                                    }
                                }
                                ClipboardEntry::String(_) => {}
                            }
                        }
                        if let Some(pasted) = item.text() {
                            let cleaned = if self.multiline {
                                pasted
                            } else {
                                pasted.replace(['\r', '\n'], " ")
                            };
                            self.insert_replacing_selection(&cleaned);
                            cx.emit(TextInputAction::Changed(self.text.clone()));
                            cx.notify();
                        }
                    }
                    return;
                }
                "c" => {
                    if !self.masked && !self.text.is_empty() {
                        let copied = self
                            .selection_range()
                            .map(|r| self.text[r].to_string())
                            .unwrap_or_else(|| self.text.clone());
                        cx.write_to_clipboard(ClipboardItem::new_string(copied));
                    }
                    return;
                }
                "x" if !self.read_only => {
                    if !self.masked && !self.text.is_empty() {
                        self.push_undo();
                        let cut = if let Some(r) = self.selection_range() {
                            let s = self.text[r.clone()].to_string();
                            self.text.drain(r.clone());
                            self.cursor = r.start;
                            self.selection_anchor = None;
                            s
                        } else {
                            let s = std::mem::take(&mut self.text);
                            self.cursor = 0;
                            self.selection_anchor = None;
                            s
                        };
                        cx.write_to_clipboard(ClipboardItem::new_string(cut));
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                    return;
                }
                "a" => {
                    self.selection_anchor = Some(0);
                    self.cursor = self.text.len();
                    cx.notify();
                    return;
                }
                "z" if !self.read_only => {
                    if self.undo() {
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    let target = prev_word_boundary(&self.text, self.cursor);
                    self.move_cursor(target, shift);
                    cx.notify();
                    return;
                }
                "right" => {
                    let target = next_word_boundary(&self.text, self.cursor);
                    self.move_cursor(target, shift);
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }

        match key {
            "escape" => cx.emit(TextInputAction::Escape),
            "tab" => cx.emit(TextInputAction::Tab),
            "up" => cx.emit(TextInputAction::Up),
            "down" => cx.emit(TextInputAction::Down),
            "enter" => {
                if self.read_only {
                    return;
                }
                if self.multiline && shift {
                    self.insert_replacing_selection("\n");
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                } else {
                    cx.emit(TextInputAction::Submit(self.text.clone()));
                }
            }
            "backspace" => {
                if self.read_only {
                    return;
                }
                if self.selection_range().is_some() {
                    self.push_undo();
                    self.delete_selection();
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                } else if self.cursor > 0 {
                    self.push_undo();
                    let prev = prev_char_boundary(&self.text, self.cursor);
                    self.text.drain(prev..self.cursor);
                    self.cursor = prev;
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                }
            }
            "delete" => {
                if self.read_only {
                    return;
                }
                if self.selection_range().is_some() {
                    self.push_undo();
                    self.delete_selection();
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                } else if self.cursor < self.text.len() {
                    self.push_undo();
                    let next = next_char_boundary(&self.text, self.cursor);
                    self.text.drain(self.cursor..next);
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                }
            }
            "left" => {
                let target = if !shift && let Some(r) = self.selection_range() {
                    r.start
                } else {
                    prev_char_boundary(&self.text, self.cursor)
                };
                self.move_cursor(target, shift);
                cx.notify();
            }
            "right" => {
                let target = if !shift && let Some(r) = self.selection_range() {
                    r.end
                } else {
                    next_char_boundary(&self.text, self.cursor)
                };
                self.move_cursor(target, shift);
                cx.notify();
            }
            "home" => {
                self.move_cursor(0, shift);
                cx.notify();
            }
            "end" => {
                let len = self.text.len();
                self.move_cursor(len, shift);
                cx.notify();
            }
            "space" => {
                if self.read_only {
                    return;
                }
                self.insert_replacing_selection(" ");
                cx.emit(TextInputAction::Changed(self.text.clone()));
                cx.notify();
            }
            _ => {
                if self.read_only {
                    return;
                }
                if let Some(ch) = &ks.key_char {
                    if !ch.chars().any(char::is_control) {
                        self.insert_replacing_selection(ch);
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                } else if key.chars().count() == 1 && !ks.modifiers.alt {
                    let s = if shift {
                        key.to_uppercase()
                    } else {
                        key.to_string()
                    };
                    self.insert_replacing_selection(&s);
                    cx.emit(TextInputAction::Changed(self.text.clone()));
                    cx.notify();
                }
            }
        }
    }

    fn byte_index_for_window_point(&self, pos: Point<Pixels>) -> usize {
        if self.text.is_empty() || self.masked {
            return self.text.len();
        }
        let guard = self.last_paint.borrow();
        let Some(lp) = guard.as_ref() else {
            return self.text.len();
        };
        let local = point(pos.x - lp.origin.x, pos.y - lp.origin.y);
        let idx = match lp
            .shaped
            .closest_byte_index_for_pixel_point(local, lp.line_height)
        {
            Ok(i) | Err(i) => i,
        };
        display_byte_offset(&self.text, idx, false)
    }

    pub fn handle_mouse_down(
        &mut self,
        pos: Point<Pixels>,
        click_count: usize,
        shift: bool,
        cx: &mut Context<Self>,
    ) {
        if self.text.is_empty() {
            self.cursor = 0;
            self.selection_anchor = None;
            cx.notify();
            return;
        }
        if click_count >= 3 {
            self.selection_anchor = Some(0);
            self.cursor = self.text.len();
            cx.notify();
            return;
        }
        if click_count == 2 && !self.masked {
            let range = {
                let guard = self.last_paint.borrow();
                guard.as_ref().map(|lp| {
                    let local = point(pos.x - lp.origin.x, pos.y - lp.origin.y);
                    lp.shaped
                        .selection_from_pixel_point(local, lp.line_height, TextSelectionKind::Word)
                })
            };
            if let Some(r) = range {
                let start = display_byte_offset(&self.text, r.start, false);
                let end = display_byte_offset(&self.text, r.end, false);
                if start < end {
                    self.selection_anchor = Some(start);
                    self.cursor = end;
                    cx.notify();
                    return;
                }
            }
        }
        let idx = self.byte_index_for_window_point(pos);
        self.move_cursor(idx, shift);
        cx.notify();
    }

    pub fn handle_mouse_move(
        &mut self,
        pos: Point<Pixels>,
        dragging: bool,
        cx: &mut Context<Self>,
    ) {
        if !dragging || self.text.is_empty() {
            return;
        }
        let idx = self.byte_index_for_window_point(pos);
        if idx != self.cursor {
            self.move_cursor(idx, true);
            cx.notify();
        }
    }

    pub fn render_box(&self, palette: &PortalPalette, focused: bool) -> gpui::Div {
        let is_placeholder = self.text.is_empty();
        let display_text: SharedString = if is_placeholder {
            self.placeholder.clone().into()
        } else if self.masked {
            "•".repeat(self.text.chars().count()).into()
        } else {
            self.text.clone().into()
        };

        let cursor_byte = if is_placeholder {
            0
        } else {
            display_byte_offset(&self.text, self.cursor, self.masked)
        };
        let selection = if is_placeholder || self.masked || !focused {
            None
        } else {
            self.selection_range().map(|r| {
                let a = display_byte_offset(&self.text, r.start, false);
                let b = display_byte_offset(&self.text, r.end, false);
                a..b
            })
        };

        div()
            .w_full()
            .min_w_0()
            .overflow_hidden()
            .text_size(px(self.font_size))
            .line_height(px(self.font_size + 7.0))
            .child(TextInputElement {
                display_text,
                is_placeholder,
                focused,
                multiline: self.multiline,
                cursor_byte,
                selection,
                text_color: to_hsla(palette.text_primary),
                placeholder_color: to_hsla(palette.text_tertiary),
                selection_color: to_hsla(palette.surface_brand_selected),
                caret_color: to_hsla(palette.text_brand),
                last_paint: Rc::clone(&self.last_paint),
            })
    }
}

/// Maps a raw UTF-8 byte offset in `text` to the byte offset in its display string
/// (identical when unmasked, clamped to char boundary; `chars * 3` when masked with `'•'`).
pub fn display_byte_offset(text: &str, raw_byte: usize, masked: bool) -> usize {
    let mut idx = raw_byte.min(text.len());
    while idx > 0 && !text.is_char_boundary(idx) {
        idx -= 1;
    }
    if masked {
        text[..idx].chars().count() * '•'.len_utf8()
    } else {
        idx
    }
}

struct TextInputLayoutState {
    font_size: Pixels,
    line_height: Pixels,
    font: Font,
}

struct TextInputPrepaint {
    shaped: Option<ShapedText>,
    caret_pos: Point<Pixels>,
    selection_rects: Vec<Bounds<Pixels>>,
}

struct TextInputElement {
    display_text: SharedString,
    is_placeholder: bool,
    focused: bool,
    multiline: bool,
    cursor_byte: usize,
    selection: Option<Range<usize>>,
    text_color: Hsla,
    placeholder_color: Hsla,
    selection_color: Hsla,
    caret_color: Hsla,
    last_paint: Rc<RefCell<Option<LastTextPaint>>>,
}

impl IntoElement for TextInputElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for TextInputElement {
    type RequestLayoutState = TextInputLayoutState;
    type PrepaintState = TextInputPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        _cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();
        let font_size = text_style.font_size.to_pixels(window.rem_size());
        let line_height = window.pixel_snap(font_size + px(7.0));
        let font = text_style.font();

        let mut style = Style::default();
        style.size.width = relative(1.0).into();

        let multiline = self.multiline;
        let display_text = self.display_text.clone();
        let color = if self.is_placeholder {
            self.placeholder_color
        } else {
            self.text_color
        };
        let measure_font = font.clone();

        let layout_id =
            window.request_measured_layout(style, move |known_dimensions, available_space, window, _cx| {
                if !multiline {
                    let width = known_dimensions.width.unwrap_or(match available_space.width {
                        AvailableSpace::Definite(w) => w,
                        _ => px(120.0),
                    });
                    return size(width, line_height);
                }

                let wrap_w = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                let height = if display_text.is_empty() {
                    line_height
                } else {
                    let run = TextRun {
                        len: display_text.len(),
                        font: measure_font.clone(),
                        color,
                        ..Default::default()
                    };
                    window
                        .text_system()
                        .shape_text(
                            display_text.clone(),
                            font_size,
                            &[run],
                            wrap_w.map(|w| w.max(px(1.0))),
                            None,
                        )
                        .map(|shaped| shaped.size(line_height).height.max(line_height))
                        .unwrap_or(line_height)
                };
                size(wrap_w.unwrap_or(px(120.0)), height)
            });

        (
            layout_id,
            TextInputLayoutState {
                font_size,
                line_height,
                font,
            },
        )
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
        let color = if self.is_placeholder {
            self.placeholder_color
        } else {
            self.text_color
        };

        let shaped = if self.display_text.is_empty() {
            None
        } else {
            let run = TextRun {
                len: self.display_text.len(),
                font: layout.font.clone(),
                color,
                ..Default::default()
            };
            let wrap_width = if self.multiline {
                Some(bounds.size.width.max(px(1.0)))
            } else {
                None
            };
            window
                .text_system()
                .shape_text(
                    self.display_text.clone(),
                    layout.font_size,
                    &[run],
                    wrap_width,
                    None,
                )
                .ok()
        };

        let caret_pos = match &shaped {
            Some(_) if self.is_placeholder => point(px(0.0), px(0.0)),
            Some(s) => s
                .visual_position_for_byte_index(self.cursor_byte, layout.line_height)
                .unwrap_or_else(|| point(s.width(), px(0.0))),
            None => point(px(0.0), px(0.0)),
        };

        let selection_rects = match (&shaped, &self.selection) {
            (Some(s), Some(sel)) if self.focused && !self.is_placeholder && !sel.is_empty() => {
                s.selection_bounds(sel.clone(), layout.line_height).to_vec()
            }
            _ => Vec::new(),
        };

        TextInputPrepaint {
            shaped,
            caret_pos,
            selection_rects,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let line_height = layout.line_height;
        let (scroll_x, scroll_y) = if self.multiline {
            (
                px(0.0),
                (prepaint.caret_pos.y + line_height - bounds.size.height).max(px(0.0)),
            )
        } else {
            (
                (prepaint.caret_pos.x - (bounds.size.width - px(4.0))).max(px(0.0)),
                px(0.0),
            )
        };
        let origin = point(bounds.origin.x - scroll_x, bounds.origin.y - scroll_y);

        window.with_content_mask(
            Some(ContentMask {
                bounds,
                fade_out: Edges::default(),
            }),
            |window| {
                for r in &prepaint.selection_rects {
                    let rect = Bounds::new(
                        point(origin.x + r.origin.x, origin.y + r.origin.y),
                        r.size,
                    );
                    window.paint_quad(PaintQuad::new(rect).background(self.selection_color));
                }
                if let Some(shaped) = &prepaint.shaped {
                    let _ =
                        shaped.paint(origin, line_height, TextAlign::Left, Some(bounds), window, cx);
                }
                if self.focused {
                    let caret_h = (layout.font_size + px(3.0)).min(line_height);
                    let y_pad = ((line_height - caret_h) / 2.0).max(px(0.0));
                    let caret_bounds = Bounds::new(
                        point(
                            origin.x + prepaint.caret_pos.x,
                            origin.y + prepaint.caret_pos.y + y_pad,
                        ),
                        size(px(1.5), caret_h),
                    );
                    window.paint_quad(PaintQuad::new(caret_bounds).background(self.caret_color));
                }
                if !self.is_placeholder {
                    if let Some(shaped) = prepaint.shaped.take() {
                        *self.last_paint.borrow_mut() = Some(LastTextPaint {
                            shaped,
                            origin,
                            line_height,
                        });
                    } else {
                        *self.last_paint.borrow_mut() = None;
                    }
                }
            },
        );
    }
}

impl Render for TextInput {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let focused = self.focus_handle.is_focused(window);
        div()
            .flex()
            .items_center()
            .w_full()
            .child(if self.text.is_empty() {
                self.placeholder.clone()
            } else if focused {
                format!("{}|", self.text)
            } else {
                self.text.clone()
            })
    }
}

pub fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

pub fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub fn prev_word_boundary(s: &str, idx: usize) -> usize {
    let mut i = prev_char_boundary(s, idx);
    while i > 0 && s[..i].chars().last().is_some_and(char::is_whitespace) {
        i = prev_char_boundary(s, i);
    }
    while i > 0 && s[..i].chars().last().is_some_and(|c| !c.is_whitespace()) {
        i = prev_char_boundary(s, i);
    }
    i
}

pub fn next_word_boundary(s: &str, idx: usize) -> usize {
    let mut i = next_char_boundary(s, idx);
    while i < s.len() && s[i..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        i = next_char_boundary(s, i);
    }
    while i < s.len() && s[i..].chars().next().is_some_and(char::is_whitespace) {
        i = next_char_boundary(s, i);
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_boundaries_navigate_cleanly() {
        let s = "hello world  foo";
        assert_eq!(prev_word_boundary(s, s.len()), 13);
        assert_eq!(prev_word_boundary(s, 13), 6);
        assert_eq!(prev_word_boundary(s, 6), 0);
        assert_eq!(next_word_boundary(s, 0), 6);
        assert_eq!(next_word_boundary(s, 6), 13);
    }

    #[test]
    fn display_byte_offset_handles_utf8_spaces_and_masking() {
        assert_eq!(display_byte_offset("ab c", 0, false), 0);
        assert_eq!(display_byte_offset("ab c", 3, false), 3);
        assert_eq!(display_byte_offset("ab c", 99, false), 4);

        // Trailing space preserved cleanly.
        assert_eq!(display_byte_offset("hi ", 3, false), 3);

        // Multi-byte UTF-8 clamps back to a char boundary.
        let utf8 = "aé b";
        assert_eq!(utf8.len(), 5);
        assert_eq!(display_byte_offset(utf8, 2, false), 1);
        assert_eq!(display_byte_offset(utf8, 3, false), 3);

        // Masked bullets are 3 UTF-8 bytes each ('•').
        assert_eq!(display_byte_offset("ab c", 0, true), 0);
        assert_eq!(display_byte_offset("ab c", 1, true), 3);
        assert_eq!(display_byte_offset("ab c", 2, true), 6);
        assert_eq!(display_byte_offset("ab c", 3, true), 9);
        assert_eq!(display_byte_offset("ab c", 4, true), 12);
        assert_eq!(display_byte_offset(utf8, 3, true), 6);
    }
}
