pub mod chat_motion;
pub mod icons;
pub mod markdown;
pub mod selectable_text;
pub mod text_input;
pub mod tooltip;

pub use chat_motion::{
    SmoothScrollState, StreamRevealState, render_animated_chevron, render_smooth_spinner,
    render_streaming_pulse, render_thinking_wave, wrap_smooth_scroll,
};

pub use icons::{PortalIcon, SPINNER_FRAME_COUNT, render_icon, render_spinner, spinner_svg_bytes};
pub use markdown::{
    CopyCallback, FileOpenCallback, ImageClickCallback, MarkdownItems, SessionOpenCallback,
    VideoClickCallback, extract_markdown_items, extract_remote_image_refs,
    extract_remote_image_urls, render_audio_card, render_collapsible_image_card,
    render_highlighted_code, render_image_card, render_markdown, render_markdown_with_callbacks,
    render_markdown_with_file_cb, render_video_card, resolve_image_source,
};
pub use selectable_text::{
    ChatSelection, SelectFocusCallback, SharedChatSelection, render_selectable_text,
};
pub use text_input::{TextInput, TextInputAction};
pub use tooltip::{TooltipCard, make_tooltip};
