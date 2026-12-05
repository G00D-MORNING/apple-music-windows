//! The look: Apple Music for macOS 27 (dark), on Windows materials (Mica instead of Liquid Glass).

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub use crate::icons::icon;

pub const FONT: &str = "SF Pro Text";
pub const DISPLAY_FONT: &str = "SF Pro Display";

/// Dark-only palette modelled on Apple Music for macOS.
pub mod color {
    use gpui_kit::{Hsla, rgb, white};

    pub fn text() -> Hsla {
        white().opacity(0.92)
    }
    pub fn text2() -> Hsla {
        white().opacity(0.56)
    }
    pub fn text3() -> Hsla {
        white().opacity(0.34)
    }
    pub fn stroke() -> Hsla {
        white().opacity(0.08)
    }
    pub fn hover() -> Hsla {
        white().opacity(0.07)
    }
    pub fn pressed() -> Hsla {
        white().opacity(0.12)
    }
    /// Selected sidebar row.
    pub fn selected() -> Hsla {
        white().opacity(0.12)
    }
    /// Apple Music's new blue accent.
    pub fn accent() -> Hsla {
        rgb(0x0a84ff).into()
    }
}

/// Window colors for the current page. Like iPadOS/macOS 27.3, the sidebar is a lighter shade of
/// the page color and the main view a deeper one; the player pill picks up the main view's color
/// (where Liquid Glass would show it through).
#[derive(Clone, Copy, PartialEq)]
pub struct Tint {
    pub sidebar: Hsla,
    pub main: Hsla,
    pub pill: Hsla,
    /// Secondary title text (album artist, curator), a light shade of the page color.
    pub subtitle: Hsla,
}

impl Tint {
    /// Neutral dark window for pages without artwork.
    pub fn neutral() -> Self {
        Self {
            sidebar: hsla(0., 0., 0.2, 0.55),
            main: hsla(0., 0., 0.105, 0.97),
            pill: hsla(0., 0., 0.2, 0.96),
            subtitle: color::text2(),
        }
    }

    /// From an artwork color, with brightness capped so white text always stays readable.
    pub fn from_artwork(c: Hsla) -> Self {
        let s = c.s.min(0.62);
        let main = (c.l * 0.8).clamp(0.11, 0.24);
        Self {
            sidebar: hsla(c.h, s * 0.85, (main + 0.13).min(0.4), 0.92),
            main: hsla(c.h, s, main, 1.0),
            pill: hsla(c.h, s * 0.8, main + 0.075, 0.95),
            subtitle: hsla(c.h, (s + 0.15).min(1.0), 0.76, 1.0),
        }
    }
}

/// "f2002e" -> color.
pub fn hex(s: &str) -> Option<Hsla> {
    let v = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some(rgb(v).into())
}

pub fn fmt_time(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    format!("{}:{:02}", s / 60, s % 60)
}

pub fn fmt_total(ms: u64) -> String {
    let min = ms / 60_000;
    if min >= 60 { format!("{} Std. {} Min.", min / 60, min % 60) } else { format!("{min} Min.") }
}

/// Windows caption buttons (46 px wide like native ones, Segoe Fluent glyphs). GPUI hands their
/// hit-testing to Windows, so Snap Layouts on the maximize button work as in any native app.
pub fn caption_buttons(window: &Window) -> impl IntoElement {
    let button = |id: &'static str, glyph: char, area: WindowControlArea, close: bool| {
        div()
            .id(id)
            .w(px(46.))
            .h(px(38.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(color::text())
            .font_family("Segoe Fluent Icons")
            .text_size(px(10.))
            .window_control_area(area)
            .when(close, |d| d.hover(|s| s.bg(rgb(0xc42b1c)).text_color(white())))
            .when(!close, |d| d.hover(|s| s.bg(color::hover())))
            .child(glyph.to_string())
    };
    h_flex()
        .absolute()
        .top_0()
        .right_0()
        .child(button("min", '\u{E921}', WindowControlArea::Min, false))
        .child(button(
            "max",
            if window.is_maximized() { '\u{E923}' } else { '\u{E922}' },
            WindowControlArea::Max,
            false,
        ))
        .child(button("close", '\u{E8BB}', WindowControlArea::Close, true))
}

/// Round symbol button (toolbar / header / player).
pub fn round_button(id: impl Into<ElementId>, name: &str, size: f32, icon_size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(size))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .text_color(color::text())
        .hover(|s| s.bg(color::hover()))
        .active(|s| s.bg(color::pressed()))
        .child(icon(name, icon_size))
}

/// Artwork filling its box. GPUI clips children only rectangularly, so the image itself carries
/// the corner radius of its frame.
pub fn art(src: ImageSource, radius: f32) -> Img {
    img(src).size_full().rounded(px(radius))
}

pub fn h_flex() -> Div {
    div().flex().flex_row().items_center()
}

pub fn v_flex() -> Div {
    div().flex().flex_col()
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's glob export includes its own `test` macro.
    use super::{Tint, hex};
    use gpui_kit::hsla;

    #[test]
    fn tint_keeps_text_readable() {
        // A near-white cover must still give a dark page and a lighter sidebar.
        let t = Tint::from_artwork(hsla(0.9, 0.8, 0.95, 1.0));
        assert!(t.main.l <= 0.24 && t.sidebar.l > t.main.l && t.pill.l > t.main.l);
        assert!(hex("f2002e").is_some() && hex("zz").is_none());
    }
}
