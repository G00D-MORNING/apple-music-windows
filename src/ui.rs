//! The look: Apple Music (web / macOS 27, dark), on Windows materials. Values measured from
//! music.apple.com screenshots.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

pub use crate::icons::icon;

/// Design units: the sizes below are web-player CSS pixels, scaled by the UI zoom setting
/// (GPUI's rem size), like zooming a web page.
pub fn u(v: f32) -> Rems {
    rems(v / 16.)
}

pub const FONT: &str = "SF Pro Text";
pub const DISPLAY_FONT: &str = "SF Pro Display";

/// Dark-only palette. Translucent whites so text and lines read on any page color.
pub mod color {
    use gpui_kit::{Hsla, rgb, white};

    pub fn text() -> Hsla {
        white().opacity(0.94)
    }
    pub fn text2() -> Hsla {
        white().opacity(0.62)
    }
    pub fn text3() -> Hsla {
        white().opacity(0.4)
    }
    /// Lines between songs, under column titles.
    pub fn stroke() -> Hsla {
        white().opacity(0.09)
    }
    pub fn hover() -> Hsla {
        white().opacity(0.07)
    }
    pub fn pressed() -> Hsla {
        white().opacity(0.12)
    }
    /// Selected sidebar row.
    pub fn selected() -> Hsla {
        white().opacity(0.09)
    }
    /// Raised cards (search results, "Recently Searched") and their rim.
    pub fn raised() -> Hsla {
        white().opacity(0.09)
    }
    pub fn raised_border() -> Hsla {
        white().opacity(0.18)
    }
    /// Hairline around artwork.
    pub fn art_border() -> Hsla {
        white().opacity(0.1)
    }
    /// Apple Music's accent (sidebar symbols, active shuffle/repeat): #5AC8F5.
    pub fn accent() -> Hsla {
        rgb(0x5ac8f5).into()
    }
}

/// Side padding of every page.
pub const GUTTER: f32 = 40.;
/// Space between cards in shelves and grids.
pub const GAP: f32 = 20.;

/// Apple Music's shelf grid: how many cards fill the content width. At full HD that is 6 covers,
/// 5 large cards, 10 artists or 4 song columns per row.
#[derive(Clone, Copy)]
pub struct Grid {
    pub width: f32,
    pub cols: usize,
}

impl Grid {
    pub fn new(content_width: f32) -> Self {
        let cols = match content_width {
            w if w >= 1340. => 6,
            w if w >= 980. => 5,
            w if w >= 700. => 4,
            _ => 3,
        };
        Self { width: content_width.max(300.), cols }
    }

    /// Width of one of `n` items filling a row.
    pub fn item(&self, n: usize) -> f32 {
        let n = n.max(1) as f32;
        ((self.width - GAP * (n - 1.)) / n).floor()
    }
}

/// Grey "E" badge for explicit songs and albums.
pub fn explicit() -> Div {
    div()
        .flex_none()
        .size(u(11.))
        .rounded(u(2.))
        .bg(rgb(0xacadb1))
        .text_color(rgb(0x1f1f1f))
        .text_size(u(8.))
        .line_height(u(11.))
        .font_weight(FontWeight::BOLD)
        .flex()
        .justify_center()
        .child("E")
}

/// Window colors for the current page, as Apple Music does it: the page takes the artwork's own
/// color (Apple's `bgColor`, darkened to at most 18% lightness), the sidebar a lighter, softer
/// shade of it, the player pill a slightly deeper one.
#[derive(Clone, Copy, PartialEq)]
pub struct Tint {
    pub sidebar: Hsla,
    pub main: Hsla,
    pub pill: Hsla,
}

impl Tint {
    /// Pages without artwork (#1F1F1F like the web player).
    pub fn neutral() -> Self {
        Self { sidebar: rgb(0x262627).into(), main: rgb(0x1f1f1f).into(), pill: hsla(0., 0., 0.112, 0.97) }
    }

    pub fn from_artwork(c: Hsla) -> Self {
        let l = c.l.min(0.18);
        Self {
            sidebar: hsla(c.h, c.s * 0.65, l + 0.035, 1.0),
            main: hsla(c.h, c.s, l, 1.0),
            pill: hsla(c.h, c.s, l * 0.94, 0.97),
        }
    }

    /// Artist pages without a hero color fade into near black, like the web player.
    pub fn artist() -> Self {
        Self { sidebar: rgb(0x1a1a1c).into(), main: rgb(0x070709).into(), pill: hsla(0., 0., 0.1, 0.97) }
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

/// Windows caption buttons (46 px wide like native ones, Segoe Fluent glyphs). GPUI hands their
/// hit-testing to Windows, so Snap Layouts on the maximize button work as in any native app.
pub fn caption_buttons(window: &Window) -> impl IntoElement {
    let button = |id: &'static str, glyph: char, area: WindowControlArea, close: bool| {
        div()
            .id(id)
            .w(u(46.))
            .h(u(38.))
            .flex()
            .items_center()
            .justify_center()
            .text_color(color::text())
            .font_family("Segoe Fluent Icons")
            .text_size(u(10.))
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
        .size(u(size))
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
    img(src).size_full().rounded(u(radius))
}

/// Round button with the web player's translucent fill and hairline rim (header, hero, toolbar).
pub fn rim_button(id: impl Into<ElementId>, name: &str, size: f32, icon_size: f32) -> Stateful<Div> {
    round_button(id, name, size, icon_size).bg(white().opacity(0.14)).border_1().border_color(white().opacity(0.1))
}

/// Apple's activity indicator: eight dots fading round a circle.
pub fn spinner(size: f32) -> AnyElement {
    let r = size / 2. - 2.;
    div()
        .relative()
        .size(u(size))
        .flex_none()
        .children((0..8usize).map(|i| {
            let a = i as f32 / 8. * std::f32::consts::TAU;
            let (x, y) = (size / 2. + r * a.sin() - 1.5, size / 2. - r * a.cos() - 1.5);
            div()
                .absolute()
                .left(u(x))
                .top(u(y))
                .size(u(3.))
                .rounded_full()
                .bg(white().opacity(0.8))
                .with_animation(("spin", i), Animation::new(std::time::Duration::from_millis(900)).repeat(), move |d, t| {
                    d.opacity(1. - (t - i as f32 / 8.).rem_euclid(1.) * 0.85)
                })
        }))
        .into_any_element()
}

/// Spinner centered in the page.
pub fn loading() -> AnyElement {
    div().size_full().flex().items_center().justify_center().child(spinner(22.)).into_any_element()
}

/// Menu entry with its symbol on the right, like the web player's menus.
pub fn menu_item(label: impl Into<SharedString>, symbol: &'static str) -> gpui_kit::component::menu::PopupMenuItem {
    let label = label.into();
    gpui_kit::component::menu::PopupMenuItem::element(move |_, _| {
        h_flex().w_full().gap(u(24.)).child(div().flex_1().child(label.clone())).child(icon(symbol, 13.).text_color(color::text2()))
    })
}

/// Apple's note markup (`<b>`, `<i>`, `<br>`, entities) as text with bold and italic runs.
/// `one_paragraph` folds line breaks into spaces, for the three-line previews.
pub fn rich(markup: &str, one_paragraph: bool) -> StyledText {
    let (text, runs) = parse_rich(markup, one_paragraph);
    StyledText::new(text).with_highlights(runs)
}

fn parse_rich(markup: &str, one_paragraph: bool) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let mut out = String::new();
    let mut runs = Vec::new();
    let (mut bold, mut italic) = (None, None);
    let push = |out: &mut String, c: char| {
        if one_paragraph && c.is_whitespace() {
            if !out.is_empty() && !out.ends_with(' ') {
                out.push(' ');
            }
        } else {
            out.push(c);
        }
    };
    let style = |bold: bool| HighlightStyle {
        font_weight: bold.then_some(FontWeight::BOLD),
        font_style: (!bold).then_some(FontStyle::Italic),
        ..Default::default()
    };
    let mut rest = markup;
    while let Some(c) = rest.chars().next() {
        if c == '<'
            && let Some(end) = rest.find('>')
        {
            match rest[1..end].trim().trim_end_matches('/').trim().to_ascii_lowercase().as_str() {
                "b" | "strong" => bold = Some(out.len()),
                "i" | "em" => italic = Some(out.len()),
                "/b" | "/strong" => runs.extend(bold.take().map(|s| (s..out.len(), style(true)))),
                "/i" | "/em" => runs.extend(italic.take().map(|s| (s..out.len(), style(false)))),
                "br" | "p" | "/p" => push(&mut out, '\n'),
                _ => {}
            }
            rest = &rest[end + 1..];
            continue;
        }
        if c == '&'
            && let Some((end, _)) = rest.char_indices().take(8).find(|(_, c)| *c == ';')
            && let Some(r) = match &rest[1..end] {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" | "#39" => Some('\''),
                "nbsp" => Some(' '),
                _ => None,
            }
        {
            push(&mut out, r);
            rest = &rest[end + 1..];
            continue;
        }
        push(&mut out, c);
        rest = &rest[c.len_utf8()..];
    }
    // GPUI wants ordered, non-overlapping runs; of nested tags the outer one stays.
    runs.retain(|(r, _)| !r.is_empty());
    runs.sort_by_key(|(r, _)| r.start);
    let mut end = 0;
    runs.retain(|(r, _)| {
        let keep = r.start >= end;
        if keep {
            end = r.end;
        }
        keep
    });
    (out, runs)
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
        // A near-white cover must still give a dark page, a lighter sidebar, a deeper pill.
        let t = Tint::from_artwork(hsla(0.9, 0.8, 0.95, 1.0));
        assert!(t.main.l <= 0.18 && t.sidebar.l > t.main.l && t.pill.l < t.main.l);
        let g = super::Grid::new(1521.);
        assert_eq!((g.cols, g.item(6)), (6, 236.));
        assert!(hex("f2002e").is_some() && hex("zz").is_none());
    }

    #[test]
    fn parses_notes_markup() {
        let (text, runs) = super::parse_rich("Hi <b>Don</b> &amp; <i>X</i>\n\nY &bogus; <br/>Z", true);
        assert_eq!(text, "Hi Don & X Y &bogus; Z");
        assert_eq!(runs.iter().map(|(r, _)| r.clone()).collect::<Vec<_>>(), vec![3..6, 9..10]);
        assert_eq!(super::parse_rich("a<br>b", false).0, "a\nb");
    }
}
