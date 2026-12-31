use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, AvailableSpace, Bounds, ClipboardEntry, ClipboardItem, ContentMask, Context, Edges,
    Element, ElementId, Entity, EventEmitter, FocusHandle, Focusable, Font, FontStyle, FontWeight,
    GlobalElementId, Hsla, ImageFormat, InspectorElementId, KeyDownEvent, LayoutId, MouseButton,
    MouseDownEvent, MouseMoveEvent, PaintQuad, Pixels, Point, ScrollWheelEvent, ShapedText,
    SharedString, StrikethroughStyle, Style, TextAlign, TextRun, TextSelectionKind, Window, div,
    point, prelude::*, px, relative, size,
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
    redo_stack: Vec<(String, usize)>,
    pub placeholder: String,
    pub masked: bool,
    pub multiline: bool,
    pub read_only: bool,
    pub max_height: Option<f32>,
    pub intercept_arrows: bool,
    pub markdown_highlight: bool,
    pub font_size: f32,
    pub scale_with_rem: bool,
    pub focus_handle: FocusHandle,
    dragging: bool,
    scroll_y: Rc<RefCell<f32>>,
    follow_caret: Rc<RefCell<bool>>,
    last_max_scroll: Rc<RefCell<f32>>,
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
            redo_stack: Vec::new(),
            placeholder: placeholder.into(),
            masked,
            multiline,
            read_only: false,
            max_height: if multiline { Some(160.0) } else { None },
            intercept_arrows: false,
            markdown_highlight: false,
            font_size: TYPE_BODY,
            scale_with_rem: true,
            focus_handle: cx.focus_handle(),
            dragging: false,
            scroll_y: Rc::new(RefCell::new(0.0)),
            follow_caret: Rc::new(RefCell::new(true)),
            last_max_scroll: Rc::new(RefCell::new(0.0)),
            last_paint: Rc::new(RefCell::new(None)),
        }
    }

    pub fn with_font_size(mut self, size: f32) -> Self {
        self.font_size = size;
        self
    }

    pub fn with_fixed_font_size(mut self) -> Self {
        self.scale_with_rem = false;
        self
    }

    pub fn with_max_height(mut self, max_h: Option<f32>) -> Self {
        self.max_height = max_h;
        self
    }

    pub fn with_intercept_arrows(mut self, intercept: bool) -> Self {
        self.intercept_arrows = intercept;
        self
    }

    pub fn with_markdown_highlight(mut self) -> Self {
        self.markdown_highlight = true;
        self
    }

    /// Wrap or unwrap the current selection (or insert markers centered at caret) with markdown syntax.
    pub fn wrap_selection(&mut self, prefix: &str, suffix: &str, cx: &mut Context<Self>) {
        if self.read_only {
            return;
        }
        self.push_undo();
        if let Some(range) = self.selection_range()
            && !range.is_empty()
        {
            let selected = self.text[range.clone()].to_string();
            let already_inside = selected.len() >= prefix.len() + suffix.len()
                && selected.starts_with(prefix)
                && selected.ends_with(suffix);
            let already_outside = range.start >= prefix.len()
                && range.end + suffix.len() <= self.text.len()
                && &self.text[range.start - prefix.len()..range.start] == prefix
                && &self.text[range.end..range.end + suffix.len()] == suffix;
            if already_inside {
                let inner = &selected[prefix.len()..selected.len() - suffix.len()];
                let new_end = range.start + inner.len();
                self.text.replace_range(range.clone(), inner);
                self.selection_anchor = Some(range.start);
                self.cursor = new_end;
            } else if already_outside {
                let new_start = range.start - prefix.len();
                let new_end = new_start + selected.len();
                self.text
                    .replace_range(new_start..range.end + suffix.len(), &selected);
                self.selection_anchor = Some(new_start);
                self.cursor = new_end;
            } else {
                let replacement = format!("{prefix}{selected}{suffix}");
                let new_start = range.start + prefix.len();
                let new_end = new_start + selected.len();
                self.text.replace_range(range, &replacement);
                self.selection_anchor = Some(new_start);
                self.cursor = new_end;
            }
        } else {
            let pos = self.cursor.min(self.text.len());
            self.text.insert_str(pos, &format!("{prefix}{suffix}"));
            self.cursor = pos + prefix.len();
            self.selection_anchor = None;
        }
        *self.follow_caret.borrow_mut() = true;
        cx.emit(TextInputAction::Changed(self.text.clone()));
        cx.notify();
    }

    pub fn set_text(&mut self, next: String, cx: &mut Context<Self>) {
        self.push_undo();
        self.text = next;
        self.cursor = self.text.len();
        self.selection_anchor = None;
        *self.follow_caret.borrow_mut() = true;
        cx.notify();
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if !self.text.is_empty() {
            self.push_undo();
        }
        self.text.clear();
        self.cursor = 0;
        self.selection_anchor = None;
        *self.scroll_y.borrow_mut() = 0.0;
        *self.follow_caret.borrow_mut() = true;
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
        self.redo_stack.clear();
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
        *self.follow_caret.borrow_mut() = true;
    }

    pub fn delete_prev_word(&mut self) -> bool {
        if self.selection_range().is_some() {
            self.push_undo();
            self.delete_selection();
            *self.follow_caret.borrow_mut() = true;
            return true;
        }
        if self.cursor == 0 {
            return false;
        }
        self.push_undo();
        let prev = prev_word_boundary(&self.text, self.cursor);
        self.text.drain(prev..self.cursor);
        self.cursor = prev;
        *self.follow_caret.borrow_mut() = true;
        true
    }

    pub fn delete_next_word(&mut self) -> bool {
        if self.selection_range().is_some() {
            self.push_undo();
            self.delete_selection();
            *self.follow_caret.borrow_mut() = true;
            return true;
        }
        if self.cursor >= self.text.len() {
            return false;
        }
        self.push_undo();
        let next = next_word_boundary(&self.text, self.cursor);
        self.text.drain(self.cursor..next);
        *self.follow_caret.borrow_mut() = true;
        true
    }

    pub fn undo(&mut self) -> bool {
        if let Some((prev_text, prev_cursor)) = self.undo_stack.pop() {
            if self.redo_stack.len() >= MAX_UNDO {
                self.redo_stack.remove(0);
            }
            self.redo_stack.push((self.text.clone(), self.cursor));
            self.text = prev_text;
            self.cursor = prev_cursor.min(self.text.len());
            self.selection_anchor = None;
            *self.follow_caret.borrow_mut() = true;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some((next_text, next_cursor)) = self.redo_stack.pop() {
            if self.undo_stack.len() >= MAX_UNDO {
                self.undo_stack.remove(0);
            }
            self.undo_stack.push((self.text.clone(), self.cursor));
            self.text = next_text;
            self.cursor = next_cursor.min(self.text.len());
            self.selection_anchor = None;
            *self.follow_caret.borrow_mut() = true;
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
        *self.follow_caret.borrow_mut() = true;
    }

    /// Move caret up (`delta_lines < 0`) or down (`delta_lines > 0`) by visual line when painted,
    /// falling back to `\n` line/column math. Returns `false` if already at the top/bottom line.
    pub fn move_vertical(&mut self, delta_lines: i32, extend_selection: bool) -> bool {
        if self.text.is_empty() || delta_lines == 0 {
            return false;
        }
        let visual_target = {
            let guard = self.last_paint.borrow();
            guard.as_ref().and_then(|lp| {
                let cur_disp = display_byte_offset(&self.text, self.cursor, self.masked);
                let cur_pos = lp
                    .shaped
                    .visual_position_for_byte_index(cur_disp, lp.line_height)?;
                let total_h = lp.shaped.size(lp.line_height).height;
                let target_y = cur_pos.y + lp.line_height * (delta_lines as f32);
                if target_y < px(0.0) || target_y >= total_h {
                    return Some(None);
                }
                let idx = match lp
                    .shaped
                    .closest_byte_index_for_pixel_point(point(cur_pos.x, target_y), lp.line_height)
                {
                    Ok(i) | Err(i) => i,
                };
                Some(Some(display_byte_offset(&self.text, idx, false)))
            })
        };
        if let Some(res) = visual_target {
            if let Some(next) = res {
                self.move_cursor(next, extend_selection);
                return true;
            }
            return false;
        }

        let Some(next) = vertical_line_fallback(&self.text, self.cursor, delta_lines) else {
            return false;
        };
        self.move_cursor(next, extend_selection);
        true
    }

    pub fn handle_scroll_wheel(&mut self, ev: &ScrollWheelEvent, cx: &mut Context<Self>) -> bool {
        if !self.multiline {
            return false;
        }
        let max_s = *self.last_max_scroll.borrow();
        if max_s <= 0.0 {
            return false;
        }
        let dy = f32::from(ev.delta.pixel_delta(px(self.font_size + 7.0)).y);
        let old = *self.scroll_y.borrow();
        let next = (old - dy).clamp(0.0, max_s);
        *self.scroll_y.borrow_mut() = next;
        *self.follow_caret.borrow_mut() = false;
        if (next - old).abs() > 0.01 {
            cx.notify();
            true
        } else {
            false
        }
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
                            if !cleaned.is_empty() {
                                self.insert_replacing_selection(&cleaned);
                                cx.emit(TextInputAction::Changed(self.text.clone()));
                                cx.notify();
                                return;
                            }
                        }
                    }
                    if let Some((bytes, ext)) = hermes_host::read_wayland_clipboard_image() {
                        cx.emit(TextInputAction::PasteImage {
                            bytes,
                            ext: ext.to_string(),
                        });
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
                "b" if self.markdown_highlight && !self.read_only => {
                    self.wrap_selection("**", "**", cx);
                    return;
                }
                "i" if self.markdown_highlight && !self.read_only => {
                    self.wrap_selection("*", "*", cx);
                    return;
                }
                "e" if self.markdown_highlight && !self.read_only => {
                    self.wrap_selection("`", "`", cx);
                    return;
                }
                "x" if shift && self.markdown_highlight && !self.read_only => {
                    self.wrap_selection("~~", "~~", cx);
                    return;
                }
                "z" if !self.read_only => {
                    let changed = if shift { self.redo() } else { self.undo() };
                    if changed {
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                    return;
                }
                "y" if !self.read_only => {
                    if self.redo() {
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                    return;
                }
                "backspace" if !self.read_only => {
                    if self.delete_prev_word() {
                        cx.emit(TextInputAction::Changed(self.text.clone()));
                        cx.notify();
                    }
                    return;
                }
                "delete" if !self.read_only => {
                    if self.delete_next_word() {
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
            "up" => {
                if !self.intercept_arrows && self.multiline {
                    self.move_vertical(-1, shift);
                    cx.notify();
                } else {
                    cx.emit(TextInputAction::Up);
                }
            }
            "down" => {
                if !self.intercept_arrows && self.multiline {
                    self.move_vertical(1, shift);
                    cx.notify();
                } else {
                    cx.emit(TextInputAction::Down);
                }
            }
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
            .when(self.scale_with_rem, |d| {
                d.text_size(hermes_theme::ui_px(self.font_size))
                    .line_height(hermes_theme::ui_px(self.font_size + 7.0))
            })
            .when(!self.scale_with_rem, |d| {
                d.text_size(px(self.font_size))
                    .line_height(px(self.font_size + 7.0))
            })
            .child(TextInputElement {
                display_text,
                is_placeholder,
                focused,
                multiline: self.multiline,
                max_height: self.max_height,
                cursor_byte,
                selection,
                text_color: to_hsla(palette.text_primary),
                placeholder_color: to_hsla(palette.text_tertiary),
                selection_color: to_hsla(palette.surface_brand_selected),
                caret_color: to_hsla(palette.text_brand),
                markdown_highlight: self.markdown_highlight,
                syntax_color: to_hsla(palette.text_quaternary),
                accent_color: to_hsla(palette.text_brand),
                scroll_y: Rc::clone(&self.scroll_y),
                follow_caret: Rc::clone(&self.follow_caret),
                last_max_scroll: Rc::clone(&self.last_max_scroll),
                last_paint: Rc::clone(&self.last_paint),
            })
    }

    /// Interactive wrapper wiring mouse click/double/triple-click/drag selection and wheel scroll.
    pub fn interactive_box(
        entity: &Entity<Self>,
        palette: &PortalPalette,
        focused: bool,
        cx: &App,
    ) -> gpui::Div {
        let e_down = entity.clone();
        let e_move = entity.clone();
        let e_up = entity.clone();
        let e_wheel = entity.clone();
        entity
            .read(cx)
            .render_box(palette, focused)
            .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, win, cx| {
                e_down.update(cx, |inp, cx| {
                    let fh = inp.focus_handle.clone();
                    win.focus(&fh, cx);
                    inp.dragging = true;
                    inp.handle_mouse_down(ev.position, ev.click_count, ev.modifiers.shift, cx);
                });
            })
            .on_mouse_move(move |ev: &MouseMoveEvent, _win, cx| {
                let left = ev.pressed_button == Some(MouseButton::Left);
                e_move.update(cx, |inp, cx| {
                    if !left {
                        inp.dragging = false;
                        return;
                    }
                    if inp.dragging {
                        inp.handle_mouse_move(ev.position, true, cx);
                    }
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _win, cx| {
                e_up.update(cx, |inp, _cx| {
                    inp.dragging = false;
                });
            })
            .on_scroll_wheel(move |ev: &ScrollWheelEvent, _win, cx| {
                let consumed = e_wheel.update(cx, |inp, cx| inp.handle_scroll_wheel(ev, cx));
                if consumed {
                    cx.stop_propagation();
                }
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
    max_height: Option<f32>,
    cursor_byte: usize,
    selection: Option<Range<usize>>,
    text_color: Hsla,
    placeholder_color: Hsla,
    selection_color: Hsla,
    caret_color: Hsla,
    markdown_highlight: bool,
    syntax_color: Hsla,
    accent_color: Hsla,
    scroll_y: Rc<RefCell<f32>>,
    follow_caret: Rc<RefCell<bool>>,
    last_max_scroll: Rc<RefCell<f32>>,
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
        let max_height = self.max_height;
        let display_text = self.display_text.clone();
        let color = if self.is_placeholder {
            self.placeholder_color
        } else {
            self.text_color
        };
        let measure_font = font.clone();
        let md_hl = self.markdown_highlight && !self.is_placeholder;
        let syntax_color = self.syntax_color;
        let accent_color = self.accent_color;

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
                    let runs: Vec<TextRun> = if md_hl {
                        build_markdown_text_runs(
                            &display_text,
                            &measure_font,
                            color,
                            syntax_color,
                            accent_color,
                        )
                    } else {
                        vec![TextRun {
                            len: display_text.len(),
                            font: measure_font.clone(),
                            color,
                            ..Default::default()
                        }]
                    };
                    window
                        .text_system()
                        .shape_text(
                            display_text.clone(),
                            font_size,
                            &runs,
                            wrap_w.map(|w| w.max(px(1.0))),
                            None,
                        )
                        .map(|shaped| shaped.size(line_height).height.max(line_height))
                        .unwrap_or(line_height)
                };
                let height = if let Some(mh) = max_height {
                    height.min(px(mh))
                } else {
                    height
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
            let runs: Vec<TextRun> = if self.markdown_highlight && !self.is_placeholder {
                build_markdown_text_runs(
                    &self.display_text,
                    &layout.font,
                    color,
                    self.syntax_color,
                    self.accent_color,
                )
            } else {
                vec![TextRun {
                    len: self.display_text.len(),
                    font: layout.font.clone(),
                    color,
                    ..Default::default()
                }]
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
                    &runs,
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
            let lh = f32::from(line_height);
            let content_h = prepaint
                .shaped
                .as_ref()
                .map(|s| f32::from(s.size(line_height).height))
                .unwrap_or(lh);
            let view_h = f32::from(bounds.size.height);
            let max_scroll = (content_h - view_h).max(0.0);
            *self.last_max_scroll.borrow_mut() = max_scroll;
            let mut sy = *self.scroll_y.borrow();
            if *self.follow_caret.borrow() {
                let caret_top = f32::from(prepaint.caret_pos.y);
                let caret_bottom = caret_top + lh;
                if caret_bottom > sy + view_h {
                    sy = caret_bottom - view_h;
                } else if caret_top < sy {
                    sy = caret_top;
                }
            }
            sy = sy.clamp(0.0, max_scroll);
            *self.scroll_y.borrow_mut() = sy;
            (px(0.0), px(sy))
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

/// Fallback `\n`-based vertical caret movement used before first paint and in unit tests.
pub fn vertical_line_fallback(s: &str, cursor: usize, delta_lines: i32) -> Option<usize> {
    let cur = cursor.min(s.len());
    let mut lines: Vec<(usize, usize)> = Vec::new();
    let mut start = 0;
    for (i, b) in s.bytes().enumerate() {
        if b == b'\n' {
            lines.push((start, i));
            start = i + 1;
        }
    }
    lines.push((start, s.len()));
    let cur_line = lines
        .iter()
        .position(|&(a, b)| cur >= a && cur <= b)
        .unwrap_or(lines.len().saturating_sub(1));
    let target_line = if delta_lines < 0 {
        cur_line.checked_sub(delta_lines.unsigned_abs() as usize)?
    } else {
        let next = cur_line.checked_add(delta_lines as usize)?;
        if next >= lines.len() {
            return None;
        }
        next
    };
    let (ls, _) = lines[cur_line];
    let col = s[ls..cur].chars().count();
    let (ts, te) = lines[target_line];
    let offset = s[ts..te]
        .char_indices()
        .nth(col)
        .map(|(i, _)| i)
        .unwrap_or(te - ts);
    Some(ts + offset)
}

/// Scan raw markdown text into GPUI `TextRun`s preserving exact byte offsets.
/// Unclosed markers fall back to plain text so typing never flickers.
pub fn build_markdown_text_runs(
    text: &str,
    base_font: &Font,
    base_color: Hsla,
    syntax_color: Hsla,
    accent_color: Hsla,
) -> Vec<TextRun> {
    if text.is_empty() {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut push = |len: usize, font: Font, color: Hsla, strike: bool| {
        if len == 0 {
            return;
        }
        runs.push(TextRun {
            len,
            font,
            color,
            strikethrough: strike.then_some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(color),
            }),
            ..Default::default()
        });
    };

    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        let line_end = text[pos..]
            .find('\n')
            .map(|rel| pos + rel)
            .unwrap_or(bytes.len());
        let line = &text[pos..line_end];

        // Heading prefix: "# " .. "###### "
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && line.as_bytes().get(hashes) == Some(&b' ') {
            let mut hfont = base_font.clone();
            hfont.weight = FontWeight::BOLD;
            push(hashes + 1, base_font.clone(), syntax_color, false);
            push(line.len() - (hashes + 1), hfont, accent_color, false);
        } else if let Some(rest) = line.strip_prefix("> ") {
            let mut qfont = base_font.clone();
            qfont.style = FontStyle::Italic;
            let mut qcolor = base_color;
            qcolor.alpha *= 0.85;
            push(2, base_font.clone(), syntax_color, false);
            push(rest.len(), qfont, qcolor, false);
        } else {
            let mut i = 0usize;
            let mut plain_start = 0usize;
            while i < line.len() {
                let tail = &line[i..];
                let matched = if let Some(rest) = tail.strip_prefix('`') {
                    rest.find('`').filter(|&n| n > 0).map(|n| {
                        let mut f = base_font.clone();
                        f.family = hermes_theme::FONT_MONO.into();
                        (1usize, n, f, accent_color, false)
                    })
                } else if let Some(rest) = tail.strip_prefix("***") {
                    rest.find("***").filter(|&n| n > 0).map(|n| {
                        let mut f = base_font.clone();
                        f.weight = FontWeight::BOLD;
                        f.style = FontStyle::Italic;
                        (3usize, n, f, base_color, false)
                    })
                } else if let Some(rest) = tail.strip_prefix("**") {
                    rest.find("**").filter(|&n| n > 0).map(|n| {
                        let mut f = base_font.clone();
                        f.weight = FontWeight::BOLD;
                        (2usize, n, f, base_color, false)
                    })
                } else if let Some(rest) = tail.strip_prefix("~~") {
                    rest.find("~~").filter(|&n| n > 0).map(|n| {
                        (2usize, n, base_font.clone(), base_color, true)
                    })
                } else if let Some(rest) = tail.strip_prefix('*')
                    && !rest.starts_with('*')
                {
                    rest.find('*').filter(|&n| n > 0).map(|n| {
                        let mut f = base_font.clone();
                        f.style = FontStyle::Italic;
                        (1usize, n, f, base_color, false)
                    })
                } else {
                    None
                };

                if let Some((delim_len, inner_len, font, color, strike)) = matched {
                    push(i - plain_start, base_font.clone(), base_color, false);
                    push(delim_len, base_font.clone(), syntax_color, false);
                    push(inner_len, font, color, strike);
                    push(delim_len, base_font.clone(), syntax_color, false);
                    i += delim_len + inner_len + delim_len;
                    plain_start = i;
                } else {
                    i = next_char_boundary(line, i);
                }
            }
            push(line.len() - plain_start, base_font.clone(), base_color, false);
        }

        if line_end < bytes.len() {
            push(1, base_font.clone(), base_color, false);
            pos = line_end + 1;
        } else {
            break;
        }
    }
    runs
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
    fn vertical_line_fallback_preserves_column_and_clamps() {
        let s = "hello\nhi\nworld!";
        assert_eq!(vertical_line_fallback(s, 4, -1), None);
        assert_eq!(vertical_line_fallback(s, 4, 1), Some(8)); // end of "hi"
        assert_eq!(vertical_line_fallback(s, 8, 1), Some(11)); // 'o'/'r' col 2
        assert_eq!(vertical_line_fallback(s, 11, 1), None);
        assert_eq!(vertical_line_fallback(s, 14, -1), Some(8));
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

    #[test]
    fn build_markdown_text_runs_covers_exact_byte_length() {
        let font = gpui::font("Mona Sans");
        let base = gpui::hsla(0.0, 0.0, 0.9, 1.0);
        let syntax = gpui::hsla(0.0, 0.0, 0.5, 1.0);
        let accent = gpui::hsla(0.6, 0.7, 0.6, 1.0);
        let samples = [
            "plain text",
            "**bold** and *italic* and ***both***",
            "~~struck~~ and `code()`",
            "# Heading\n> quote\n*unclosed and **also open",
            "emoji 💜 **héllo** `a+b`",
        ];
        for s in samples {
            let runs = build_markdown_text_runs(s, &font, base, syntax, accent);
            let total: usize = runs.iter().map(|r| r.len).sum();
            assert_eq!(total, s.len(), "byte mismatch for {s:?}");
            let mut offset = 0usize;
            for r in &runs {
                offset += r.len;
                assert!(s.is_char_boundary(offset), "split UTF-8 in {s:?}");
            }
        }
    }
}
