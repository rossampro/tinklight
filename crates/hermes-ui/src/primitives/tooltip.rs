//! Reusable themed floating tooltip view for GPUI `.tooltip(...)`.

use gpui::{AnyView, App, Context, FontWeight, Render, Window, div, prelude::*, px};
use hermes_theme::{PortalPalette, to_hsla};

pub struct TooltipCard {
    title: Option<String>,
    lines: Vec<String>,
    palette: PortalPalette,
}

impl Render for TooltipCard {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let p = &self.palette;
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(3.0))
            .max_w(px(300.0))
            .px(px(11.0))
            .py(px(7.0))
            .rounded(px(10.0))
            .bg(to_hsla(p.floating))
            .border_1()
            .border_color(to_hsla(p.stroke_floating))
            .shadow_md();

        if let Some(title) = &self.title {
            card = card.child(
                div()
                    .text_size(hermes_theme::ui_px(11.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(to_hsla(p.text_primary))
                    .child(title.clone()),
            );
        }

        for line in &self.lines {
            card = card.child(
                div()
                    .text_size(hermes_theme::ui_px(11.0))
                    .line_height(hermes_theme::ui_px(15.0))
                    .text_color(to_hsla(p.text_secondary))
                    .child(line.clone()),
            );
        }

        card
    }
}

/// Build a closure suitable for GPUI's `.tooltip(...)` displaying a themed card.
pub fn make_tooltip(
    title: Option<String>,
    lines: Vec<String>,
    palette: PortalPalette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_win, cx| {
        let title = title.clone();
        let lines = lines.clone();
        cx.new(move |_| TooltipCard {
            title,
            lines,
            palette,
        })
        .into()
    }
}
