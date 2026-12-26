use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AvailableSpace, Bounds, Element, ElementId, Font, GlobalElementId,
    HighlightStyle, Hsla, InspectorElementId, LayoutId, MouseButton, MouseDownEvent, PaintQuad,
    Pixels, Point, ShapedText, SharedString, Style, TextAlign, TextRun, Window, div, prelude::*,
    px, relative, size,
};
use hermes_theme::FONT_MONO;

use crate::primitives::text_input::{next_word_boundary, prev_word_boundary};

pub type SelectFocusCallback = Rc<dyn Fn(&mut Window, &mut App)>;

/// One painted text block participating in cross-block click-and-drag selection.
pub struct PaintedTextBlock {
    pub id: String,
    pub text: String,
    pub links: Vec<(Range<usize>, String)>,
    pub bounds: Bounds<Pixels>,
    pub origin: Point<Pixels>,
    pub line_height: Pixels,
    pub shaped: ShapedText,
}

/// Shared double-buffered selection state for rendered chat messages.
#[derive(Default)]
pub struct ChatSelection {
    pub dragging: bool,
    pub anchor: Option<(String, usize)>,
    pub head: Option<(String, usize)>,
    pub pending_link: Option<String>,
    painted_blocks: Vec<PaintedTextBlock>,
    next_blocks: Vec<PaintedTextBlock>,
}

pub type SharedChatSelection = Rc<RefCell<ChatSelection>>;

/// Logical ordering of selection endpoints independent of `ShapedText` (unit-testable).
pub fn selection_range_in_order(
    block_order: &[(&str, usize)],
    anchor: &(String, usize),
    head: &(String, usize),
    block_id: &str,
    text_len: usize,
) -> Option<Range<usize>> {
    if anchor.0 == head.0 {
        if anchor.0 != block_id || anchor.1 == head.1 {
            return None;
        }
        let a = anchor.1.min(head.1).min(text_len);
        let b = anchor.1.max(head.1).min(text_len);
        return (a < b).then_some(a..b);
    }

    let pos_a = block_order.iter().position(|(id, _)| *id == anchor.0)?;
    let pos_h = block_order.iter().position(|(id, _)| *id == head.0)?;
    let pos_cur = block_order.iter().position(|(id, _)| *id == block_id)?;

    let ((start_idx, start_byte), (end_idx, end_byte)) = if pos_a < pos_h {
        ((pos_a, anchor.1), (pos_h, head.1))
    } else {
        ((pos_h, head.1), (pos_a, anchor.1))
    };

    if pos_cur < start_idx || pos_cur > end_idx {
        None
    } else if pos_cur == start_idx {
        let s = start_byte.min(text_len);
        (s < text_len).then_some(s..text_len)
    } else if pos_cur == end_idx {
        let e = end_byte.min(text_len);
        (e > 0).then_some(0..e)
    } else {
        (text_len > 0).then_some(0..text_len)
    }
}

fn clamp_char_boundary(s: &str, byte: usize) -> usize {
    let mut idx = byte.min(s.len());
    while idx > 0 && !s.is_char_boundary(idx) {
        idx -= 1;
    }
    idx
}

impl ChatSelection {
    pub fn new() -> SharedChatSelection {
        Rc::new(RefCell::new(Self::default()))
    }

    /// Promote the previous frame's painted blocks before a new render pass begins.
    pub fn begin_frame(&mut self) {
        if !self.next_blocks.is_empty() {
            self.painted_blocks = std::mem::take(&mut self.next_blocks);
        }
    }

    fn active_blocks(&self) -> &[PaintedTextBlock] {
        if !self.next_blocks.is_empty() {
            &self.next_blocks
        } else {
            &self.painted_blocks
        }
    }

    pub fn push_painted(&mut self, block: PaintedTextBlock) {
        self.next_blocks.push(block);
    }

    pub fn clear_selection(&mut self) {
        self.anchor = None;
        self.head = None;
        self.dragging = false;
        self.pending_link = None;
    }

    pub fn has_selection(&self) -> bool {
        match (&self.anchor, &self.head) {
            (Some(a), Some(h)) => a != h,
            _ => false,
        }
    }

    pub fn selection_for_block(&self, block_id: &str, text_len: usize) -> Option<Range<usize>> {
        let anchor = self.anchor.as_ref()?;
        let head = self.head.as_ref()?;
        if anchor.0 == head.0 {
            if anchor.0 != block_id || anchor.1 == head.1 {
                return None;
            }
            let a = anchor.1.min(head.1).min(text_len);
            let b = anchor.1.max(head.1).min(text_len);
            return (a < b).then_some(a..b);
        }
        let order: Vec<(&str, usize)> = self
            .active_blocks()
            .iter()
            .map(|b| (b.id.as_str(), b.text.len()))
            .collect();
        selection_range_in_order(&order, anchor, head, block_id, text_len)
    }

    pub fn selected_text(&self) -> Option<String> {
        let anchor = self.anchor.as_ref()?;
        let head = self.head.as_ref()?;
        if anchor == head {
            return None;
        }
        let blocks = self.active_blocks();
        let order: Vec<(&str, usize)> = blocks
            .iter()
            .map(|b| (b.id.as_str(), b.text.len()))
            .collect();
        let mut parts: Vec<String> = Vec::new();
        for b in blocks {
            if let Some(range) = selection_range_in_order(&order, anchor, head, &b.id, b.text.len())
            {
                let s = clamp_char_boundary(&b.text, range.start);
                let e = clamp_char_boundary(&b.text, range.end);
                if s < e {
                    parts.push(b.text[s..e].to_string());
                }
            }
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join("\n\n"))
        }
    }

    fn hit_test_block(b: &PaintedTextBlock, pos: Point<Pixels>) -> usize {
        let rel = Point::new(pos.x - b.origin.x, pos.y - b.origin.y);
        let raw = match b
            .shaped
            .closest_byte_index_for_pixel_point(rel, b.line_height)
        {
            Ok(i) | Err(i) => i,
        };
        clamp_char_boundary(&b.text, raw)
    }

    fn hit_test_point(&self, pos: Point<Pixels>, allow_gap: bool) -> Option<(usize, usize)> {
        let blocks = self.active_blocks();
        if blocks.is_empty() {
            return None;
        }
        for (i, b) in blocks.iter().enumerate() {
            if b.bounds.contains(&pos) {
                return Some((i, Self::hit_test_block(b, pos)));
            }
        }
        let mut best: Option<(f32, usize, usize)> = None;
        for (i, b) in blocks.iter().enumerate() {
            let top = f32::from(b.bounds.origin.y);
            let bottom = f32::from(b.bounds.bottom());
            let py = f32::from(pos.y);
            let (dist, byte) = if py < top {
                (top - py, 0)
            } else if py >= bottom {
                (py - bottom, b.text.len())
            } else {
                (0.0, Self::hit_test_block(b, pos))
            };
            if !allow_gap && dist > 4.0 {
                continue;
            }
            if best.is_none_or(|(best_d, _, _)| dist < best_d) {
                best = Some((dist, i, byte));
            }
        }
        best.map(|(_, i, byte)| (i, byte))
    }

    pub fn handle_mouse_down(
        &mut self,
        pos: Point<Pixels>,
        click_count: usize,
        shift: bool,
    ) -> bool {
        let Some((idx, byte)) = self.hit_test_point(pos, false) else {
            return false;
        };
        let (id, text, links) = {
            let b = &self.active_blocks()[idx];
            (b.id.clone(), b.text.clone(), b.links.clone())
        };
        if click_count >= 3 {
            self.anchor = Some((id.clone(), 0));
            self.head = Some((id, text.len()));
            self.dragging = false;
            self.pending_link = None;
            return true;
        }
        if click_count == 2 {
            let a = prev_word_boundary(&text, byte);
            let h = next_word_boundary(&text, byte);
            self.anchor = Some((id.clone(), a));
            self.head = Some((id, h));
            self.dragging = false;
            self.pending_link = None;
            return true;
        }
        if shift && self.anchor.is_some() {
            self.head = Some((id, byte));
            self.dragging = true;
            self.pending_link = None;
            return true;
        }
        self.pending_link = links
            .iter()
            .find(|(r, _)| byte >= r.start && byte < r.end)
            .map(|(_, url)| url.clone());
        self.anchor = Some((id.clone(), byte));
        self.head = Some((id, byte));
        self.dragging = true;
        true
    }

    pub fn handle_mouse_move(&mut self, pos: Point<Pixels>, left_pressed: bool) -> bool {
        if !self.dragging {
            return false;
        }
        if !left_pressed {
            self.dragging = false;
            return false;
        }
        let Some((idx, byte)) = self.hit_test_point(pos, true) else {
            return false;
        };
        let id = self.active_blocks()[idx].id.clone();
        let next_head = (id, byte);
        if self.head.as_ref() != Some(&next_head) {
            self.head = Some(next_head);
            if self.head != self.anchor {
                self.pending_link = None;
            }
            return true;
        }
        false
    }

    /// Finish a mouse press. Returns a link URL if the press was a click without drag.
    pub fn handle_mouse_up(&mut self) -> Option<String> {
        let was_dragging = self.dragging;
        self.dragging = false;
        if self.anchor == self.head {
            let link = if was_dragging {
                self.pending_link.take()
            } else {
                None
            };
            self.anchor = None;
            self.head = None;
            self.pending_link = None;
            link
        } else {
            self.pending_link = None;
            None
        }
    }
}

/// Convert sorted, non-overlapping highlight spans into contiguous `TextRun`s covering `0..text.len()`.
pub fn build_text_runs(
    text: &str,
    base_font: &Font,
    base_color: Hsla,
    highlights: &[(Range<usize>, HighlightStyle)],
) -> Vec<TextRun> {
    let len = text.len();
    if len == 0 {
        return Vec::new();
    }
    let mut runs = Vec::new();
    let mut cursor = 0usize;

    for (range, style) in highlights {
        let start = clamp_char_boundary(text, range.start);
        let end = clamp_char_boundary(text, range.end);
        if end <= cursor || start >= len {
            continue;
        }
        let start = start.max(cursor);
        if start > cursor {
            runs.push(TextRun {
                len: start - cursor,
                font: base_font.clone(),
                color: base_color,
                ..Default::default()
            });
        }
        if end > start {
            let mut font = base_font.clone();
            if let Some(w) = style.font_weight {
                font.weight = w;
            }
            if let Some(st) = style.font_style {
                font.style = st;
            }
            runs.push(TextRun {
                len: end - start,
                font,
                color: style.color.unwrap_or(base_color),
                background_color: style.background_color,
                underline: style.underline,
                strikethrough: style.strikethrough,
                ..Default::default()
            });
            cursor = end;
        }
    }
    if cursor < len {
        runs.push(TextRun {
            len: len - cursor,
            font: base_font.clone(),
            color: base_color,
            ..Default::default()
        });
    }
    runs
}

struct SelectableTextLayout {
    font_size: Pixels,
    line_height: Pixels,
    font: Font,
}

struct SelectableTextPrepaint {
    shaped: Option<ShapedText>,
    selection_rects: Vec<Bounds<Pixels>>,
}

struct SelectableTextElement {
    id: String,
    text: String,
    links: Vec<(Range<usize>, String)>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    font_size: f32,
    line_height: f32,
    base_color: Hsla,
    selection_color: Hsla,
    mono: bool,
    selection: SharedChatSelection,
}

impl IntoElement for SelectableTextElement {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SelectableTextElement {
    type RequestLayoutState = SelectableTextLayout;
    type PrepaintState = SelectableTextPrepaint;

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
        let mut font = window.text_style().font();
        if self.mono {
            font.family = SharedString::from(FONT_MONO);
        }
        let font_size = px(self.font_size);
        let line_height = window.pixel_snap(px(self.line_height));

        let mut style = Style::default();
        style.size.width = relative(1.0).into();

        let text = self.text.clone();
        let highlights = self.highlights.clone();
        let base_color = self.base_color;
        let measure_font = font.clone();

        let layout_id = window.request_measured_layout(
            style,
            move |known_dimensions, available_space, window, _cx| {
                let wrap_w = known_dimensions.width.or(match available_space.width {
                    AvailableSpace::Definite(w) => Some(w),
                    _ => None,
                });
                if text.is_empty() {
                    return size(wrap_w.unwrap_or(px(0.0)), px(0.0));
                }
                let runs = build_text_runs(&text, &measure_font, base_color, &highlights);
                let shaped = window.text_system().shape_text(
                    SharedString::from(text.clone()),
                    font_size,
                    &runs,
                    wrap_w.map(|w| w.max(px(1.0))),
                    None,
                );
                match shaped {
                    Ok(s) => {
                        let sz = s.size(line_height);
                        let w = wrap_w.unwrap_or(sz.width);
                        size(w, sz.height.max(line_height))
                    }
                    Err(_) => size(wrap_w.unwrap_or(px(120.0)), line_height),
                }
            },
        );

        (
            layout_id,
            SelectableTextLayout {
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
        if self.text.is_empty() {
            return SelectableTextPrepaint {
                shaped: None,
                selection_rects: Vec::new(),
            };
        }
        let runs = build_text_runs(&self.text, &layout.font, self.base_color, &self.highlights);
        let shaped = window
            .text_system()
            .shape_text(
                SharedString::from(self.text.clone()),
                layout.font_size,
                &runs,
                Some(bounds.size.width.max(px(1.0))),
                None,
            )
            .ok();

        let sel_range = self
            .selection
            .borrow()
            .selection_for_block(&self.id, self.text.len());
        let selection_rects = match (&shaped, sel_range) {
            (Some(s), Some(r)) if !r.is_empty() => {
                s.selection_bounds(r, layout.line_height).to_vec()
            }
            _ => Vec::new(),
        };

        SelectableTextPrepaint {
            shaped,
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
        let origin = bounds.origin;
        let line_height = layout.line_height;
        for r in &prepaint.selection_rects {
            let rect = Bounds::new(
                point(origin.x + r.origin.x, origin.y + r.origin.y),
                r.size,
            );
            window.paint_quad(PaintQuad::new(rect).background(self.selection_color));
        }
        if let Some(shaped) = prepaint.shaped.take() {
            let _ = shaped.paint(origin, line_height, TextAlign::Left, None, window, cx);
            self.selection.borrow_mut().push_painted(PaintedTextBlock {
                id: self.id.clone(),
                text: self.text.clone(),
                links: self.links.clone(),
                bounds,
                origin,
                line_height,
                shaped,
            });
        }
    }
}

use gpui::point;

/// Render a mouse-selectable text block supporting click-and-drag, double/triple click,
/// cross-block selection, inline highlights, and link clicking.
#[allow(clippy::too_many_arguments)]
pub fn render_selectable_text(
    id: impl Into<String>,
    text: String,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    links: Vec<(Range<usize>, String)>,
    font_size: f32,
    line_height: f32,
    base_color: Hsla,
    selection_color: Hsla,
    mono: bool,
    selection: SharedChatSelection,
    on_select_focus: SelectFocusCallback,
) -> AnyElement {
    let id_s = id.into();
    let sel_down = Rc::clone(&selection);
    div()
        .id(SharedString::from(format!("sel-{id_s}")))
        .cursor_text()
        .w_full()
        .min_w_0()
        .on_mouse_down(MouseButton::Left, move |ev: &MouseDownEvent, win, cx| {
            cx.stop_propagation();
            sel_down
                .borrow_mut()
                .handle_mouse_down(ev.position, ev.click_count, ev.modifiers.shift);
            on_select_focus(win, cx);
        })
        .child(SelectableTextElement {
            id: id_s,
            text,
            links,
            highlights,
            font_size,
            line_height,
            base_color,
            selection_color,
            mono,
            selection,
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{FontWeight, hsla};

    #[test]
    fn build_text_runs_covers_full_text_and_applies_styles() {
        let font = Font {
            family: "Segoe UI".into(),
            features: Default::default(),
            fallbacks: None,
            weight: FontWeight::NORMAL,
            style: Default::default(),
            width: Default::default(),
        };
        let base = hsla(0.0, 0.0, 0.9, 1.0);
        let text = "Hello bold world";
        let hi = vec![(
            6..10,
            HighlightStyle {
                font_weight: Some(FontWeight::BOLD),
                ..Default::default()
            },
        )];
        let runs = build_text_runs(text, &font, base, &hi);
        assert_eq!(runs.len(), 3);
        assert_eq!(runs[0].len, 6);
        assert_eq!(runs[1].len, 4);
        assert_eq!(runs[1].font.weight, FontWeight::BOLD);
        assert_eq!(runs[2].len, 6);
        let total: usize = runs.iter().map(|r| r.len).sum();
        assert_eq!(total, text.len());
    }

    #[test]
    fn single_block_and_multi_block_selection_slicing() {
        let order = vec![("p1", 10), ("p2", 8), ("p3", 12)];

        // Single block forward & backward
        assert_eq!(
            selection_range_in_order(&order, &("p2".into(), 2), &("p2".into(), 6), "p2", 8),
            Some(2..6)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p2".into(), 6), &("p2".into(), 2), "p2", 8),
            Some(2..6)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p2".into(), 2), &("p2".into(), 6), "p1", 10),
            None
        );

        // Multi-block forward
        assert_eq!(
            selection_range_in_order(&order, &("p1".into(), 4), &("p3".into(), 5), "p1", 10),
            Some(4..10)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p1".into(), 4), &("p3".into(), 5), "p2", 8),
            Some(0..8)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p1".into(), 4), &("p3".into(), 5), "p3", 12),
            Some(0..5)
        );

        // Multi-block backward
        assert_eq!(
            selection_range_in_order(&order, &("p3".into(), 5), &("p1".into(), 4), "p1", 10),
            Some(4..10)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p3".into(), 5), &("p1".into(), 4), "p2", 8),
            Some(0..8)
        );
        assert_eq!(
            selection_range_in_order(&order, &("p3".into(), 5), &("p1".into(), 4), "p3", 12),
            Some(0..5)
        );
    }
}
