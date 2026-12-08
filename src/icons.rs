//! Apple's SF Symbols, drawn as glyphs of the bundled SF Pro font (private, never-published
//! project), plus the Apple Music wordmark as an SVG asset.

use std::borrow::Cow;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::ui::u;

/// SF Symbol name -> its private-use codepoint in SF Pro.
const SYMBOLS: &[(&str, u32)] = &[
    ("magnifyingglass", 0x1002ab),
    ("house", 0x10039e),
    ("square.grid.2x2", 0x1001f7),
    ("square.grid.3x2", 0x1001f5),
    ("dot.radiowaves.left.and.right", 0x100319),
    ("pin", 0x1003a6),
    ("pin.fill", 0x1003a7),
    ("clock", 0x10042b),
    ("music.mic", 0x10046b),
    ("square.stack", 0x10040b),
    ("music.note", 0x10046a),
    ("music.note.list", 0x10046c),
    ("tv", 0x1003b2),
    ("person.crop.square", 0x100279),
    ("person.crop.circle.fill", 0x10026e),
    ("star", 0x1002c2),
    ("star.fill", 0x1002c3),
    ("play", 0x100283),
    ("play.fill", 0x100284),
    ("pause.fill", 0x100286),
    ("backward.fill", 0x10028a),
    ("forward.fill", 0x10028c),
    ("shuffle", 0x10029d),
    ("repeat", 0x10029e),
    ("repeat.1", 0x10029f),
    ("quote.bubble", 0x10032e),
    ("list.bullet", 0x1002f2),
    ("airplayaudio", 0x100462),
    ("speaker.fill", 0x1002a1),
    ("speaker.1.fill", 0x1002a5),
    ("speaker.2.fill", 0x1002a7),
    ("speaker.3.fill", 0x1002a9),
    ("speaker.slash.fill", 0x1002a3),
    ("ellipsis", 0x100360),
    ("plus", 0x10017c),
    ("plus.circle", 0x10004c),
    ("minus.circle", 0x10004e),
    ("chevron.left", 0x100189),
    ("chevron.right", 0x10018a),
    ("chevron.down", 0x100188),
    ("arrow.up.left.and.arrow.down.right", 0x10014a),
    ("arrow.down.circle", 0x100078),
    ("heart", 0x1002b4),
    ("heart.fill", 0x1002b5),
    ("xmark", 0x100184),
    ("xmark.circle.fill", 0x100061),
    ("checkmark", 0x100185),
    ("square.and.arrow.up", 0x100202),
    ("info", 0x100173),
    ("arrow.up.arrow.down", 0x10012c),
    ("arrowtriangle.down.fill", 0x100125),
    ("arrowtriangle.right.fill", 0x100127),
    ("link", 0x100263),
    ("hand.thumbsdown", 0x100281),
    ("trash", 0x100211),
    ("star.slash", 0x1002c7),
    ("pin.slash", 0x1003a8),
    ("tv.fill", 0x1004b6),
    ("rectangle.stack.badge.plus", 0x1003f1),
    // The Apple logo in SF Pro.
    ("apple.logo", 0xf8ff),
];

pub const SYMBOL_FONT: &str = "SF Pro Text";

/// An SF Symbol at `size` px, colored by the surrounding text color.
pub fn icon(name: &str, size: f32) -> Div {
    let glyph = SYMBOLS
        .iter()
        .find(|(n, _)| *n == name)
        .and_then(|(_, cp)| char::from_u32(*cp))
        .unwrap_or('?');
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .font_family(SYMBOL_FONT)
        .text_size(u(size))
        .line_height(u(size * 1.2))
        .when(cfg!(debug_assertions) && glyph == '?', |d| d.text_color(red()))
        .child(glyph.to_string())
}

/// The "Apple music" wordmark (vector, no background), tinted via `text_color`.
pub fn wordmark() -> Svg {
    svg().path("amr/wordmark.svg")
}

/// SF Pro (text + symbols). Registered at startup so every view can use it.
pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    [
        &include_bytes!("../assets/fonts/SF-Pro-Text-Regular.otf")[..],
        &include_bytes!("../assets/fonts/SF-Pro-Text-Medium.otf")[..],
        &include_bytes!("../assets/fonts/SF-Pro-Text-Semibold.otf")[..],
        &include_bytes!("../assets/fonts/SF-Pro-Text-Bold.otf")[..],
        &include_bytes!("../assets/fonts/SF-Pro-Display-Bold.otf")[..],
    ]
    .into_iter()
    .map(Cow::Borrowed)
    .collect()
}

/// Our assets first, gpui-kit's own for everything else.
pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match path {
            "amr/wordmark.svg" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/icons/wordmark.svg")))),
            "amr/app-icon.png" => Ok(Some(Cow::Borrowed(include_bytes!("../assets/app-icon.png")))),
            _ => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        gpui_kit::assets::Assets.list(path)
    }
}
