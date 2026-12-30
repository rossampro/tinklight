use gpui::{Svg, prelude::*, px, svg};
use hermes_theme::to_hsla;

/// Crisp pixel-grid Portal icons rendered via GPUI's single-color SVG alpha-mask renderer.
///
/// Every SVG MUST use opaque `fill="#ffffff"` shapes (never `currentColor`) because GPUI
/// drops SVG colors and fills the rasterized alpha channel with `.text_color(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PortalIcon {
    Chat,
    Inbox,
    Agents,
    Groups,
    Board,
    Routines,
    Library,
    Skills,
    Messaging,
    Connections,
    Settings,
    Sun,
    Moon,
    CollapseLeft,
    ExpandRight,
    ChevronDown,
    ChevronRight,
    Folder,
    WindowMinimize,
    WindowMaximize,
    WindowRestore,
    WindowClose,
    Plus,
    SplitPane,
    PopOut,
    PanelRight,
    Search,
    AudioLines,
    Mic,
    MicOff,
}

impl PortalIcon {
    pub const ALL: &'static [PortalIcon] = &[
        Self::Chat,
        Self::Inbox,
        Self::Agents,
        Self::Groups,
        Self::Board,
        Self::Routines,
        Self::Library,
        Self::Skills,
        Self::Messaging,
        Self::Connections,
        Self::Settings,
        Self::Sun,
        Self::Moon,
        Self::CollapseLeft,
        Self::ExpandRight,
        Self::ChevronDown,
        Self::ChevronRight,
        Self::Folder,
        Self::WindowMinimize,
        Self::WindowMaximize,
        Self::WindowRestore,
        Self::WindowClose,
        Self::Plus,
        Self::SplitPane,
        Self::PopOut,
        Self::PanelRight,
        Self::Search,
        Self::AudioLines,
        Self::Mic,
        Self::MicOff,
    ];

    pub fn svg_bytes(self) -> &'static [u8] {
        match self {
            // Pixel speech bubble with bottom-left tail and two inner message lines.
            Self::Chat => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="14" fill="#ffffff"/><rect x="20" y="6" width="2" height="10" fill="#ffffff"/><rect x="8" y="16" width="12" height="2" fill="#ffffff"/><rect x="6" y="18" width="2" height="2" fill="#ffffff"/><rect x="4" y="20" width="2" height="2" fill="#ffffff"/><rect x="2" y="20" width="2" height="2" fill="#ffffff"/><rect x="6" y="8" width="12" height="2" fill="#ffffff"/><rect x="6" y="12" width="8" height="2" fill="#ffffff"/></svg>"##,
            // Pixel inbox tray.
            Self::Inbox => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="12" fill="#ffffff"/><rect x="20" y="6" width="2" height="12" fill="#ffffff"/><rect x="2" y="18" width="20" height="2" fill="#ffffff"/><rect x="4" y="12" width="5" height="2" fill="#ffffff"/><rect x="15" y="12" width="5" height="2" fill="#ffffff"/><rect x="9" y="14" width="6" height="2" fill="#ffffff"/></svg>"##,
            // Exact geometry from apps/desktop/src/assets/figma-rail-robot.svg (rail robot 906:19430).
            Self::Agents => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 12"><rect x="2.5" y="3.5" width="7" height="1" fill="#ffffff"/><rect x="2.5" y="9.5" width="7" height="1" fill="#ffffff"/><rect x="1.5" y="4.5" width="1" height="5" fill="#ffffff"/><rect x="9.5" y="4.5" width="1" height="5" fill="#ffffff"/><rect x="0.5" y="6.5" width="1" height="1" fill="#ffffff"/><rect x="10.5" y="6.5" width="1" height="1" fill="#ffffff"/><rect x="5.5" y="2.5" width="1" height="1" fill="#ffffff"/><rect x="3.5" y="1.5" width="2" height="1" fill="#ffffff"/><rect x="4" y="6" width="1" height="2" fill="#ffffff"/><rect x="7" y="6" width="1" height="2" fill="#ffffff"/></svg>"##,
            // Two-user pixel silhouette.
            Self::Groups => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="6" y="4" width="6" height="2" fill="#ffffff"/><rect x="6" y="10" width="6" height="2" fill="#ffffff"/><rect x="4" y="6" width="2" height="4" fill="#ffffff"/><rect x="12" y="6" width="2" height="4" fill="#ffffff"/><rect x="4" y="14" width="10" height="2" fill="#ffffff"/><rect x="2" y="16" width="2" height="4" fill="#ffffff"/><rect x="14" y="16" width="2" height="4" fill="#ffffff"/><rect x="16" y="6" width="4" height="2" fill="#ffffff"/><rect x="20" y="8" width="2" height="2" fill="#ffffff"/><rect x="16" y="10" width="4" height="2" fill="#ffffff"/><rect x="16" y="14" width="4" height="2" fill="#ffffff"/><rect x="20" y="16" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Three-column kanban board.
            Self::Board => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="6" height="2" fill="#ffffff"/><rect x="2" y="18" width="6" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="12" fill="#ffffff"/><rect x="6" y="6" width="2" height="12" fill="#ffffff"/><rect x="9" y="4" width="6" height="2" fill="#ffffff"/><rect x="9" y="12" width="6" height="2" fill="#ffffff"/><rect x="9" y="6" width="2" height="6" fill="#ffffff"/><rect x="13" y="6" width="2" height="6" fill="#ffffff"/><rect x="16" y="4" width="6" height="2" fill="#ffffff"/><rect x="16" y="16" width="6" height="2" fill="#ffffff"/><rect x="16" y="6" width="2" height="10" fill="#ffffff"/><rect x="20" y="6" width="2" height="10" fill="#ffffff"/></svg>"##,
            // Clock ring with 12-to-3 hands.
            Self::Routines => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="8" y="2" width="8" height="2" fill="#ffffff"/><rect x="8" y="20" width="8" height="2" fill="#ffffff"/><rect x="2" y="8" width="2" height="8" fill="#ffffff"/><rect x="20" y="8" width="2" height="8" fill="#ffffff"/><rect x="6" y="4" width="2" height="2" fill="#ffffff"/><rect x="4" y="6" width="2" height="2" fill="#ffffff"/><rect x="16" y="4" width="2" height="2" fill="#ffffff"/><rect x="18" y="6" width="2" height="2" fill="#ffffff"/><rect x="4" y="16" width="2" height="2" fill="#ffffff"/><rect x="6" y="18" width="2" height="2" fill="#ffffff"/><rect x="18" y="16" width="2" height="2" fill="#ffffff"/><rect x="16" y="18" width="2" height="2" fill="#ffffff"/><rect x="11" y="7" width="2" height="6" fill="#ffffff"/><rect x="11" y="11" width="6" height="2" fill="#ffffff"/></svg>"##,
            // 2x2 pixel gallery grid.
            Self::Library => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="3" width="8" height="2" fill="#ffffff"/><rect x="3" y="9" width="8" height="2" fill="#ffffff"/><rect x="3" y="5" width="2" height="4" fill="#ffffff"/><rect x="9" y="5" width="2" height="4" fill="#ffffff"/><rect x="13" y="3" width="8" height="2" fill="#ffffff"/><rect x="13" y="9" width="8" height="2" fill="#ffffff"/><rect x="13" y="5" width="2" height="4" fill="#ffffff"/><rect x="19" y="5" width="2" height="4" fill="#ffffff"/><rect x="3" y="13" width="8" height="2" fill="#ffffff"/><rect x="3" y="19" width="8" height="2" fill="#ffffff"/><rect x="3" y="15" width="2" height="4" fill="#ffffff"/><rect x="9" y="15" width="2" height="4" fill="#ffffff"/><rect x="13" y="13" width="8" height="2" fill="#ffffff"/><rect x="13" y="19" width="8" height="2" fill="#ffffff"/><rect x="13" y="15" width="2" height="4" fill="#ffffff"/><rect x="19" y="15" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Modular blocks (three aligned squares + offset top-right block).
            Self::Skills => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="8" height="2" fill="#ffffff"/><rect x="2" y="10" width="8" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="4" fill="#ffffff"/><rect x="8" y="6" width="2" height="4" fill="#ffffff"/><rect x="2" y="14" width="8" height="2" fill="#ffffff"/><rect x="2" y="20" width="8" height="2" fill="#ffffff"/><rect x="2" y="16" width="2" height="4" fill="#ffffff"/><rect x="8" y="16" width="2" height="4" fill="#ffffff"/><rect x="12" y="14" width="8" height="2" fill="#ffffff"/><rect x="12" y="20" width="8" height="2" fill="#ffffff"/><rect x="12" y="16" width="2" height="4" fill="#ffffff"/><rect x="18" y="16" width="2" height="4" fill="#ffffff"/><rect x="14" y="2" width="8" height="2" fill="#ffffff"/><rect x="14" y="8" width="8" height="2" fill="#ffffff"/><rect x="14" y="4" width="2" height="4" fill="#ffffff"/><rect x="20" y="4" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Envelope with V-flap.
            Self::Messaging => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="2" fill="#ffffff"/><rect x="2" y="18" width="20" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="12" fill="#ffffff"/><rect x="20" y="6" width="2" height="12" fill="#ffffff"/><rect x="4" y="8" width="2" height="2" fill="#ffffff"/><rect x="6" y="10" width="2" height="2" fill="#ffffff"/><rect x="8" y="12" width="2" height="2" fill="#ffffff"/><rect x="10" y="14" width="4" height="2" fill="#ffffff"/><rect x="14" y="12" width="2" height="2" fill="#ffffff"/><rect x="16" y="10" width="2" height="2" fill="#ffffff"/><rect x="18" y="8" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Vertical plug (two prongs + body + cord).
            Self::Connections => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="7" y="2" width="2" height="4" fill="#ffffff"/><rect x="15" y="2" width="2" height="4" fill="#ffffff"/><rect x="4" y="6" width="16" height="2" fill="#ffffff"/><rect x="4" y="8" width="2" height="6" fill="#ffffff"/><rect x="18" y="8" width="2" height="6" fill="#ffffff"/><rect x="6" y="14" width="2" height="2" fill="#ffffff"/><rect x="16" y="14" width="2" height="2" fill="#ffffff"/><rect x="8" y="16" width="8" height="2" fill="#ffffff"/><rect x="11" y="18" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Eight-tooth pixel gear cog with inner cutout.
            Self::Settings => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="10" y="2" width="4" height="2" fill="#ffffff"/><rect x="10" y="20" width="4" height="2" fill="#ffffff"/><rect x="2" y="10" width="2" height="4" fill="#ffffff"/><rect x="20" y="10" width="2" height="4" fill="#ffffff"/><rect x="4" y="4" width="2" height="2" fill="#ffffff"/><rect x="18" y="4" width="2" height="2" fill="#ffffff"/><rect x="4" y="18" width="2" height="2" fill="#ffffff"/><rect x="18" y="18" width="2" height="2" fill="#ffffff"/><rect x="6" y="6" width="12" height="2" fill="#ffffff"/><rect x="6" y="16" width="12" height="2" fill="#ffffff"/><rect x="6" y="8" width="2" height="8" fill="#ffffff"/><rect x="16" y="8" width="2" height="8" fill="#ffffff"/><rect x="10" y="4" width="4" height="2" fill="#ffffff"/><rect x="10" y="18" width="4" height="2" fill="#ffffff"/><rect x="4" y="10" width="2" height="4" fill="#ffffff"/><rect x="18" y="10" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Sun center ring + 8 pixel rays.
            Self::Sun => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="8" y="8" width="8" height="2" fill="#ffffff"/><rect x="8" y="14" width="8" height="2" fill="#ffffff"/><rect x="8" y="10" width="2" height="4" fill="#ffffff"/><rect x="14" y="10" width="2" height="4" fill="#ffffff"/><rect x="11" y="2" width="2" height="4" fill="#ffffff"/><rect x="11" y="18" width="2" height="4" fill="#ffffff"/><rect x="2" y="11" width="4" height="2" fill="#ffffff"/><rect x="18" y="11" width="4" height="2" fill="#ffffff"/><rect x="5" y="5" width="2" height="2" fill="#ffffff"/><rect x="17" y="5" width="2" height="2" fill="#ffffff"/><rect x="5" y="17" width="2" height="2" fill="#ffffff"/><rect x="17" y="17" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Pixel crescent moon.
            Self::Moon => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="10" y="2" width="4" height="2" fill="#ffffff"/><rect x="6" y="4" width="4" height="2" fill="#ffffff"/><rect x="4" y="6" width="2" height="4" fill="#ffffff"/><rect x="2" y="10" width="2" height="6" fill="#ffffff"/><rect x="4" y="16" width="2" height="2" fill="#ffffff"/><rect x="6" y="18" width="4" height="2" fill="#ffffff"/><rect x="10" y="20" width="6" height="2" fill="#ffffff"/><rect x="16" y="18" width="4" height="2" fill="#ffffff"/><rect x="18" y="16" width="2" height="2" fill="#ffffff"/><rect x="12" y="4" width="2" height="4" fill="#ffffff"/><rect x="10" y="8" width="2" height="4" fill="#ffffff"/><rect x="12" y="12" width="2" height="2" fill="#ffffff"/><rect x="14" y="14" width="4" height="2" fill="#ffffff"/></svg>"##,
            // Arrow-bar-left (collapse sidebar/rail).
            Self::CollapseLeft => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="4" width="2" height="16" fill="#ffffff"/><rect x="7" y="11" width="14" height="2" fill="#ffffff"/><rect x="9" y="9" width="2" height="2" fill="#ffffff"/><rect x="11" y="7" width="2" height="2" fill="#ffffff"/><rect x="9" y="13" width="2" height="2" fill="#ffffff"/><rect x="11" y="15" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Arrow-bar-right (expand sidebar/rail).
            Self::ExpandRight => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="4" width="2" height="16" fill="#ffffff"/><rect x="7" y="11" width="14" height="2" fill="#ffffff"/><rect x="17" y="9" width="2" height="2" fill="#ffffff"/><rect x="15" y="7" width="2" height="2" fill="#ffffff"/><rect x="17" y="13" width="2" height="2" fill="#ffffff"/><rect x="15" y="15" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Pixel chevron down.
            Self::ChevronDown => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="5" y="8" width="2" height="2" fill="#ffffff"/><rect x="7" y="10" width="2" height="2" fill="#ffffff"/><rect x="9" y="12" width="2" height="2" fill="#ffffff"/><rect x="11" y="14" width="2" height="2" fill="#ffffff"/><rect x="13" y="12" width="2" height="2" fill="#ffffff"/><rect x="15" y="10" width="2" height="2" fill="#ffffff"/><rect x="17" y="8" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Pixel chevron right.
            Self::ChevronRight => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="8" y="5" width="2" height="2" fill="#ffffff"/><rect x="10" y="7" width="2" height="2" fill="#ffffff"/><rect x="12" y="9" width="2" height="2" fill="#ffffff"/><rect x="14" y="11" width="2" height="2" fill="#ffffff"/><rect x="12" y="13" width="2" height="2" fill="#ffffff"/><rect x="10" y="15" width="2" height="2" fill="#ffffff"/><rect x="8" y="17" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Pixel folder silhouette matching the portal icon grid.
            Self::Folder => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="5" width="8" height="2" fill="#ffffff"/><rect x="10" y="7" width="12" height="2" fill="#ffffff"/><rect x="2" y="7" width="2" height="12" fill="#ffffff"/><rect x="20" y="9" width="2" height="10" fill="#ffffff"/><rect x="2" y="17" width="20" height="2" fill="#ffffff"/></svg>"##,
            // Win11 minimize bar (1px crisp at 12px).
            Self::WindowMinimize => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="11" width="16" height="2" fill="#ffffff"/></svg>"##,
            // Win11 maximize hollow square (1px crisp at 12px).
            Self::WindowMaximize => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="16" height="2" fill="#ffffff"/><rect x="4" y="18" width="16" height="2" fill="#ffffff"/><rect x="4" y="6" width="2" height="12" fill="#ffffff"/><rect x="18" y="6" width="2" height="12" fill="#ffffff"/></svg>"##,
            // Win11 restore overlapping double square.
            Self::WindowRestore => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="8" width="12" height="2" fill="#ffffff"/><rect x="4" y="18" width="12" height="2" fill="#ffffff"/><rect x="4" y="10" width="2" height="8" fill="#ffffff"/><rect x="14" y="10" width="2" height="8" fill="#ffffff"/><rect x="8" y="4" width="12" height="2" fill="#ffffff"/><rect x="18" y="6" width="2" height="10" fill="#ffffff"/><rect x="8" y="6" width="2" height="2" fill="#ffffff"/><rect x="16" y="14" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Win11 pixel-stepped close X.
            Self::WindowClose => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="4" y="4" width="2" height="2" fill="#ffffff"/><rect x="6" y="6" width="2" height="2" fill="#ffffff"/><rect x="8" y="8" width="2" height="2" fill="#ffffff"/><rect x="10" y="10" width="2" height="2" fill="#ffffff"/><rect x="12" y="12" width="2" height="2" fill="#ffffff"/><rect x="14" y="14" width="2" height="2" fill="#ffffff"/><rect x="16" y="16" width="2" height="2" fill="#ffffff"/><rect x="18" y="18" width="2" height="2" fill="#ffffff"/><rect x="18" y="4" width="2" height="2" fill="#ffffff"/><rect x="16" y="6" width="2" height="2" fill="#ffffff"/><rect x="14" y="8" width="2" height="2" fill="#ffffff"/><rect x="12" y="10" width="2" height="2" fill="#ffffff"/><rect x="10" y="12" width="2" height="2" fill="#ffffff"/><rect x="8" y="14" width="2" height="2" fill="#ffffff"/><rect x="6" y="16" width="2" height="2" fill="#ffffff"/><rect x="4" y="18" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Centered plus glyph.
            Self::Plus => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="5" y="11" width="14" height="2" fill="#ffffff"/><rect x="11" y="5" width="2" height="14" fill="#ffffff"/></svg>"##,
            // Split pane (vertical divider in frame).
            Self::SplitPane => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="2" fill="#ffffff"/><rect x="2" y="18" width="20" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="12" fill="#ffffff"/><rect x="20" y="6" width="2" height="12" fill="#ffffff"/><rect x="11" y="6" width="2" height="12" fill="#ffffff"/></svg>"##,
            // Pop-out window (open box + top-right diagonal arrow).
            Self::PopOut => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="7" width="8" height="2" fill="#ffffff"/><rect x="3" y="9" width="2" height="10" fill="#ffffff"/><rect x="3" y="19" width="14" height="2" fill="#ffffff"/><rect x="15" y="13" width="2" height="6" fill="#ffffff"/><rect x="14" y="3" width="7" height="2" fill="#ffffff"/><rect x="19" y="5" width="2" height="5" fill="#ffffff"/><rect x="17" y="5" width="2" height="2" fill="#ffffff"/><rect x="15" y="7" width="2" height="2" fill="#ffffff"/><rect x="13" y="9" width="2" height="2" fill="#ffffff"/><rect x="11" y="11" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Right sidebar panel toggle.
            Self::PanelRight => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="2" y="4" width="20" height="2" fill="#ffffff"/><rect x="2" y="18" width="20" height="2" fill="#ffffff"/><rect x="2" y="6" width="2" height="12" fill="#ffffff"/><rect x="20" y="6" width="2" height="12" fill="#ffffff"/><rect x="14" y="6" width="2" height="12" fill="#ffffff"/><rect x="17" y="8" width="2" height="2" fill="#ffffff"/><rect x="17" y="12" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Search magnifying glass.
            Self::Search => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="7" y="3" width="6" height="2" fill="#ffffff"/><rect x="7" y="15" width="6" height="2" fill="#ffffff"/><rect x="3" y="7" width="2" height="6" fill="#ffffff"/><rect x="15" y="7" width="2" height="6" fill="#ffffff"/><rect x="5" y="5" width="2" height="2" fill="#ffffff"/><rect x="13" y="5" width="2" height="2" fill="#ffffff"/><rect x="5" y="13" width="2" height="2" fill="#ffffff"/><rect x="13" y="13" width="2" height="2" fill="#ffffff"/><rect x="15" y="15" width="2" height="2" fill="#ffffff"/><rect x="17" y="17" width="2" height="2" fill="#ffffff"/><rect x="19" y="19" width="2" height="2" fill="#ffffff"/></svg>"##,
            // Soundwave bars for Voice Chat / Live Voice.
            Self::AudioLines => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="3" y="10" width="2" height="4" fill="#ffffff"/><rect x="7" y="6" width="2" height="12" fill="#ffffff"/><rect x="11" y="3" width="2" height="18" fill="#ffffff"/><rect x="15" y="7" width="2" height="10" fill="#ffffff"/><rect x="19" y="10" width="2" height="4" fill="#ffffff"/></svg>"##,
            // Microphone silhouette.
            Self::Mic => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="9" y="3" width="6" height="2" fill="#ffffff"/><rect x="8" y="5" width="8" height="7" fill="#ffffff"/><rect x="9" y="12" width="6" height="2" fill="#ffffff"/><rect x="6" y="11" width="2" height="3" fill="#ffffff"/><rect x="16" y="11" width="2" height="3" fill="#ffffff"/><rect x="7" y="14" width="10" height="2" fill="#ffffff"/><rect x="11" y="16" width="2" height="3" fill="#ffffff"/><rect x="8" y="19" width="8" height="2" fill="#ffffff"/></svg>"##,
            // Muted microphone silhouette with diagonal slash.
            Self::MicOff => br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><rect x="9" y="3" width="6" height="2" fill="#ffffff"/><rect x="8" y="5" width="8" height="7" fill="#ffffff"/><rect x="9" y="12" width="6" height="2" fill="#ffffff"/><rect x="6" y="11" width="2" height="3" fill="#ffffff"/><rect x="16" y="11" width="2" height="3" fill="#ffffff"/><rect x="7" y="14" width="10" height="2" fill="#ffffff"/><rect x="11" y="16" width="2" height="3" fill="#ffffff"/><rect x="8" y="19" width="8" height="2" fill="#ffffff"/><rect x="4" y="4" width="2" height="2" fill="#ffffff"/><rect x="6" y="6" width="2" height="2" fill="#ffffff"/><rect x="8" y="8" width="2" height="2" fill="#ffffff"/><rect x="10" y="10" width="2" height="2" fill="#ffffff"/><rect x="12" y="12" width="2" height="2" fill="#ffffff"/><rect x="14" y="14" width="2" height="2" fill="#ffffff"/><rect x="16" y="16" width="2" height="2" fill="#ffffff"/><rect x="18" y="18" width="2" height="2" fill="#ffffff"/></svg>"##,
        }
    }
}

/// Render a `PortalIcon` tinted via GPUI's single-color SVG alpha mask.
pub fn render_icon(icon: PortalIcon, size_px: f32, color: gpui::Rgba) -> Svg {
    svg()
        .data(icon.svg_bytes())
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(to_hsla(color))
}

pub const SPINNER_FRAME_COUNT: usize = 12;

// 12 pre-rotated 16x16 circular arc spinner frames (30 deg steps, full 1200ms rev at 100ms/tick).
// Uses opaque white stroke for GPUI's single-color SVG alpha-mask renderer.
const SPINNER_FRAMES: [&[u8]; SPINNER_FRAME_COUNT] = [
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(0 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(30 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(60 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(90 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(120 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(150 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(180 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(210 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(240 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(270 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(300 8 8)"/></svg>"##,
    br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><circle cx="8" cy="8" r="5.5" fill="none" stroke="#ffffff" stroke-opacity="0.22" stroke-width="2"/><path d="M 8 2.5 A 5.5 5.5 0 0 1 13.5 8" fill="none" stroke="#ffffff" stroke-linecap="round" stroke-width="2" transform="rotate(330 8 8)"/></svg>"##,
];

pub fn spinner_svg_bytes(frame: usize) -> &'static [u8] {
    SPINNER_FRAMES[frame % SPINNER_FRAME_COUNT]
}

/// Render a circular arc spinner tinted via GPUI's single-color SVG alpha mask.
pub fn render_spinner(frame: usize, size_px: f32, color: gpui::Rgba) -> Svg {
    svg()
        .data(spinner_svg_bytes(frame))
        .size(px(size_px))
        .flex_shrink_0()
        .text_color(to_hsla(color))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_portal_icons_are_valid_alpha_mask_svgs() {
        for &icon in PortalIcon::ALL {
            let text = std::str::from_utf8(icon.svg_bytes())
                .unwrap_or_else(|e| panic!("{icon:?} not UTF-8: {e}"));
            assert!(text.starts_with("<svg"), "{icon:?} missing <svg opening");
            assert!(text.ends_with("</svg>"), "{icon:?} missing </svg> closing");
            assert!(text.contains("viewBox="), "{icon:?} missing viewBox");
            assert!(
                text.contains(r##"fill="#ffffff""##),
                "{icon:?} missing opaque white fill"
            );
            assert!(
                !text.contains("currentColor"),
                "{icon:?} must not use currentColor with GPUI alpha mask"
            );
        }
    }

    #[test]
    fn spinner_frames_are_valid_and_wrap() {
        for i in 0..SPINNER_FRAME_COUNT {
            let text = std::str::from_utf8(spinner_svg_bytes(i)).expect("spinner UTF-8");
            assert!(text.starts_with("<svg"), "frame {i} missing <svg");
            assert!(text.ends_with("</svg>"), "frame {i} missing </svg>");
            assert!(
                text.contains(r##"stroke="#ffffff""##),
                "frame {i} missing white stroke"
            );
        }
        assert_eq!(spinner_svg_bytes(SPINNER_FRAME_COUNT), spinner_svg_bytes(0));
    }
}
