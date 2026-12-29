use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui::{
    Animation, AnimationExt, AnyElement, App, AppContext, DispatchPhase, Element, ElementId,
    FollowMode, GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, IntoElement,
    ListState, ParentElement, ScrollDelta, ScrollWheelEvent, SharedString, SpringAnimation,
    SpringConfig, Styled, Transformation, Window, div, px, radians, svg,
};
use hermes_theme::to_hsla;

use crate::primitives::{PortalIcon, render_icon};

const SMOOTH_SPINNER_SVG: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2"/></svg>"##;

/// Frame-paced smooth scroll state for a GPUI `ListState` chat transcript.
///
/// Always operates in scrollbar pixel space (`max_offset_for_scrollbar` /
/// `scroll_px_offset_for_scrollbar` / `set_offset_from_scrollbar`) so bottom-aligned
/// lists never jump by `viewport_height` when leaving `FollowMode::Tail`.
#[derive(Debug, Clone, Default)]
pub struct SmoothScrollState {
    pub pending_px: f32,
    pub scroll_to_end: bool,
    pub last_tick: Option<Instant>,
}

impl SmoothScrollState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Accumulate a discrete mouse-wheel delta in lines.
    ///
    /// Follows `gpui::List` sign convention: positive `lines_y` scrolls UP
    /// (toward older messages / smaller scroll offset).
    pub fn add_wheel_lines(&mut self, lines_y: f32) {
        self.scroll_to_end = false;
        let delta_px = -lines_y * 28.0;
        if self.pending_px * delta_px < 0.0 {
            self.pending_px = 0.0;
        }
        self.pending_px = (self.pending_px + delta_px).clamp(-960.0, 960.0);
    }

    pub fn start_scroll_to_end(&mut self) {
        self.pending_px = 0.0;
        self.scroll_to_end = true;
        self.last_tick = None;
    }

    pub fn cancel(&mut self) {
        self.pending_px = 0.0;
        self.scroll_to_end = false;
        self.last_tick = None;
    }

    pub fn is_active(&self) -> bool {
        self.scroll_to_end || self.pending_px.abs() >= 0.35
    }

    /// Advance scroll animation by one frame. Returns `true` if another frame should be requested.
    pub fn step(&mut self, list_state: &ListState, now: Instant, enabled: bool) -> bool {
        if !enabled {
            if self.scroll_to_end {
                list_state.set_follow_mode(FollowMode::Tail);
                list_state.scroll_to_end();
            }
            self.cancel();
            return false;
        }
        if !self.is_active() {
            self.last_tick = None;
            return false;
        }

        let dt = self.last_tick.map_or(1.0 / 60.0, |prev| {
            now.duration_since(prev).as_secs_f32().clamp(0.001, 0.05)
        });
        self.last_tick = Some(now);

        let scroll_max = f32::from(list_state.max_offset_for_scrollbar().y).max(0.0);
        let cur_scroll = (-f32::from(list_state.scroll_px_offset_for_scrollbar().y)).clamp(0.0, scroll_max);

        if self.scroll_to_end {
            let remaining = scroll_max - cur_scroll;
            if remaining <= 1.5 || scroll_max <= 0.0 {
                list_state.set_follow_mode(FollowMode::Tail);
                list_state.scroll_to_end();
                self.scroll_to_end = false;
                self.last_tick = None;
                return false;
            }
            let step = (remaining * (1.0 - (-dt * 16.0).exp()))
                .max(2.0 * dt * 60.0)
                .min(remaining);
            let next = (cur_scroll + step).min(scroll_max);
            list_state.set_offset_from_scrollbar(gpui::point(px(0.0), px(-next)));
            return true;
        }

        let alpha = 1.0 - (-dt * 18.0).exp();
        let step = if self.pending_px.abs() < 0.75 {
            self.pending_px
        } else {
            self.pending_px * alpha
        };
        self.pending_px -= step;
        let next = (cur_scroll + step).clamp(0.0, scroll_max);
        if (next <= 0.0 && step < 0.0) || (next >= scroll_max && step > 0.0) {
            self.pending_px = 0.0;
        }
        list_state.set_offset_from_scrollbar(gpui::point(px(0.0), px(-next)));

        if self.pending_px.abs() >= 0.35 {
            true
        } else {
            self.pending_px = 0.0;
            self.last_tick = None;
            false
        }
    }
}

/// Wrapper element that intercepts discrete `ScrollDelta::Lines` wheel events in the
/// Capture phase for smooth momentum scrolling, while leaving precision touchpad
/// `ScrollDelta::Pixels` events completely untouched.
pub struct SmoothScrollCapture {
    child: AnyElement,
    scroll_state: Rc<RefCell<SmoothScrollState>>,
    enabled: bool,
}

impl IntoElement for SmoothScrollCapture {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for SmoothScrollCapture {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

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
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        self.child.prepaint(window, cx);
        hitbox
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        hitbox: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_view = window.current_view();
        let hitbox_id = hitbox.id;
        let scroll_state = Rc::clone(&self.scroll_state);
        let enabled = self.enabled;
        window.on_mouse_event(move |event: &ScrollWheelEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !hitbox_id.should_handle_scroll(window) {
                return;
            }
            match event.delta {
                ScrollDelta::Lines(delta)
                    if enabled && delta.y.abs() > 0.0 && !event.modifiers.shift =>
                {
                    cx.stop_propagation();
                    scroll_state.borrow_mut().add_wheel_lines(delta.y);
                    cx.notify(current_view);
                }
                ScrollDelta::Pixels(delta) if delta.y > px(0.0) => {
                    let mut st = scroll_state.borrow_mut();
                    if st.scroll_to_end {
                        st.scroll_to_end = false;
                        st.last_tick = None;
                    }
                }
                _ => {}
            }
        });
        self.child.paint(window, cx);
    }
}

pub fn wrap_smooth_scroll(
    child: AnyElement,
    scroll_state: Rc<RefCell<SmoothScrollState>>,
    enabled: bool,
) -> AnyElement {
    SmoothScrollCapture {
        child,
        scroll_state,
        enabled,
    }
    .into_any_element()
}

/// Adaptive frame-paced streaming text reveal state.
/// Smoothly catches up to newly received chunks so bursty SSE/WS tokens flow naturally.
#[derive(Debug, Clone)]
pub struct StreamRevealState {
    pub displayed_len: usize,
    pub last_tick: Instant,
}

impl StreamRevealState {
    pub fn snap_to_char_boundary(s: &str, idx: usize) -> usize {
        let len = s.len();
        let mut i = idx.min(len);
        while i < len && !s.is_char_boundary(i) {
            i += 1;
        }
        i
    }

    pub fn new_for_text(text: &str, now: Instant) -> Self {
        let displayed_len = if text.len() > 400 { text.len() } else { 0 };
        Self {
            displayed_len,
            last_tick: now,
        }
    }

    /// Advance the revealed byte length. Returns `(displayed_len, has_more)`.
    pub fn advance(&mut self, text: &str, now: Instant) -> (usize, bool) {
        if self.displayed_len >= text.len() {
            self.displayed_len = text.len();
            self.last_tick = now;
            return (text.len(), false);
        }
        let dt = now
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        let backlog = text.len() - self.displayed_len;
        let rate = 140.0 + (backlog as f32) * 9.5;
        let step = ((rate * dt).ceil() as usize).clamp(1, backlog);
        let next = Self::snap_to_char_boundary(text, self.displayed_len + step);
        self.displayed_len = next;
        self.last_tick = now;
        (next, next < text.len())
    }
}

/// GPU-rotated 60–144fps circular arc spinner driven by GPUI's synced clock.
pub fn render_smooth_spinner(
    id: impl Into<ElementId>,
    size_px: f32,
    color: gpui::Rgba,
) -> AnyElement {
    svg()
        .data(SMOOTH_SPINNER_SVG)
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(to_hsla(color))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(850)).repeat_synced(),
            |el, delta| el.with_transformation(Transformation::rotate(radians(delta * std::f32::consts::TAU))),
        )
        .into_any_element()
}

/// Spring-rotated disclosure chevron (0° collapsed, 90° expanded).
pub fn render_animated_chevron(
    id: impl Into<ElementId>,
    expanded: bool,
    size_px: f32,
    color: gpui::Rgba,
) -> AnyElement {
    let target = if expanded {
        std::f32::consts::FRAC_PI_2
    } else {
        0.0
    };
    render_icon(PortalIcon::ChevronRight, size_px, color)
        .with_spring(
            id,
            SpringAnimation::new(SpringConfig::new(380.0, 36.0, 1.0)).to(target),
            |icon, angle| icon.with_transformation(Transformation::rotate(radians(angle))),
        )
        .into_any_element()
}

/// Smooth three-dot wave indicator shown while the assistant is thinking or running tools.
pub fn render_thinking_wave(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    dot_color: gpui::Rgba,
    text_color: gpui::Rgba,
) -> AnyElement {
    let dot_hsla = to_hsla(dot_color);
    let text_hsla = to_hsla(text_color);
    let lbl: SharedString = label.into();
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_row()
        .items_start()
        .gap(px(6.0))
        .py(px(2.0))
        .child(
            div()
                .flex_shrink_0()
                .mt(px(3.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(3.5))
                .h(px(12.0))
                .child(div().size(px(4.0)).rounded(px(99.0)).bg(dot_hsla))
                .child(div().size(px(4.0)).rounded(px(99.0)).bg(dot_hsla))
                .child(div().size(px(4.0)).rounded(px(99.0)).bg(dot_hsla))
                .with_animation(
                    id,
                    Animation::new(Duration::from_millis(1100)).repeat_synced(),
                    move |_el, delta| {
                        let dot = |offset: f32| {
                            let phase = ((delta + offset) * std::f32::consts::TAU).sin();
                            let t = (phase * 0.5 + 0.5).clamp(0.0, 1.0);
                            div()
                                .size(px(4.0))
                                .rounded(px(99.0))
                                .bg(dot_hsla)
                                .opacity(0.25 + 0.75 * t)
                                .mb(px(2.5 * t))
                        };
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(3.5))
                            .h(px(12.0))
                            .child(dot(0.0))
                            .child(dot(1.0 / 3.0))
                            .child(dot(2.0 / 3.0))
                    },
                ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(hermes_theme::ui_px(hermes_theme::TYPE_META))
                .text_color(text_hsla)
                .child(lbl),
        )
        .into_any_element()
}

/// Subtle pulsing indicator dot shown beneath streaming assistant markdown.
pub fn render_streaming_pulse(id: impl Into<ElementId>, color: gpui::Rgba) -> AnyElement {
    div()
        .flex_shrink_0()
        .w(px(6.0))
        .h(px(6.0))
        .rounded(px(99.0))
        .bg(to_hsla(color))
        .with_animation(
            id,
            Animation::new(Duration::from_millis(900))
                .repeat_synced()
                .with_easing(gpui::pulsating_between(0.22, 1.0)),
            |el, alpha| el.opacity(alpha),
        )
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_reveal_respects_utf8_boundaries_and_catches_up() {
        let now = Instant::now();
        let text = "Hello 🚀 world! 你好世界";
        let mut st = StreamRevealState::new_for_text(text, now);
        assert_eq!(st.displayed_len, 0);

        let mut t = now;
        for _ in 0..80 {
            t += Duration::from_millis(16);
            let (shown, more) = st.advance(text, t);
            assert!(text.is_char_boundary(shown), "invalid boundary at {shown}");
            assert!(shown <= text.len());
            if !more {
                assert_eq!(shown, text.len());
                break;
            }
        }
        assert_eq!(st.displayed_len, text.len());
    }

    #[test]
    fn stream_reveal_snaps_large_initial_text() {
        let now = Instant::now();
        let large = "a".repeat(500);
        let st = StreamRevealState::new_for_text(&large, now);
        assert_eq!(st.displayed_len, large.len());
    }

    #[test]
    fn smooth_scroll_accumulates_reverses_clamps_and_cancels() {
        let mut s = SmoothScrollState::new();
        assert!(!s.is_active());

        // Scroll up (positive lines_y -> negative pending_px)
        s.add_wheel_lines(3.0);
        assert!(s.pending_px < 0.0);
        assert!(s.is_active());
        let first = s.pending_px;
        s.add_wheel_lines(2.0);
        assert!(s.pending_px < first);

        // Reverse direction resets previous momentum immediately
        s.add_wheel_lines(-1.0);
        assert!(s.pending_px > 0.0);
        assert!((s.pending_px - 28.0).abs() < 0.01);

        // Clamp check
        for _ in 0..100 {
            s.add_wheel_lines(-10.0);
        }
        assert_eq!(s.pending_px, 960.0);

        // Jump to end clears pending wheel momentum
        s.start_scroll_to_end();
        assert_eq!(s.pending_px, 0.0);
        assert!(s.scroll_to_end);
        assert!(s.is_active());

        // Cancel clears everything
        s.cancel();
        assert!(!s.is_active());
        assert_eq!(s.pending_px, 0.0);
        assert!(!s.scroll_to_end);
    }
}
