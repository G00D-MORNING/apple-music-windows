//! Full screen player, like the Mac app's: big artwork with the controls under it, lyrics or
//! Up Next beside it, all over the artwork blurred into soft color.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    app::AppView,
    images,
    player_bar::Panel,
    ui::{u, color, h_flex, rim_button},
};

impl AppView {
    pub(crate) fn full_player(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let animate = player.settings.animations;
        let track = player.current().cloned();
        let background = track.as_ref().and_then(|t| t.artwork.as_deref()).and_then(|a| images::blurred(a, cx));
        let has_lyrics = track.as_ref().is_some_and(|t| t.lyrics && t.catalog_id.is_some());
        let side = match self.full_side {
            Some(Panel::Lyrics) if has_lyrics => Some(self.lyrics(animate, 34., 120., window, cx)),
            Some(Panel::Queue) => Some(div().size_full().pt(u(90.)).pr(u(40.)).child(self.queue(cx)).into_any_element()),
            _ => None,
        };
        let close = cx.listener(|this, _, window, cx| this.set_full(false, window, cx));
        let toggle = |panel: Panel| {
            cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx: &mut Context<Self>| {
                this.full_side = if this.full_side == Some(panel) { None } else { Some(panel) };
                this.lyrics_glide = None;
                this.load_lyrics(cx);
                cx.notify();
            })
        };
        // On: the symbol in the accent color, like the pill's buttons (a lighter fill stood out).
        let side_button = |id: &'static str, symbol: &'static str, on: bool| {
            rim_button(id, symbol, 34., 14.).when(on, |b| b.text_color(color::accent()))
        };
        let open = self.full_side;
        div()
            .id("full-player")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x101012))
            // Past the window's edges: stretched this far, the image's outermost pixels bled in
            // a stripe of other colors along the sides.
            .when_some(background, |d, a| {
                d.child(div().absolute().top(u(-64.)).left(u(-64.)).right(u(-64.)).bottom(u(-64.)).child(img(a).size_full().object_fit(ObjectFit::Cover)))
            })
            // Dark enough for white text on any artwork.
            .child(div().absolute().inset_0().bg(black().opacity(0.42)))
            .child(
                h_flex()
                    .size_full()
                    .px(u(72.))
                    .gap(u(64.))
                    .child(div().flex_1().h_full().flex().items_center().justify_center().child(self.full_bar.clone()))
                    .when_some(side, |d, s| d.child(div().flex_1().h_full().child(s))),
            )
            .child(
                h_flex()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(u(64.))
                    .px_5()
                    .gap_2()
                    .child(rim_button("full-close", "chevron.down", 34., 14.).on_click(close))
                    .child(div().flex_1())
                    .when(has_lyrics, |d| d.child(side_button("full-lyrics", "quote.bubble", open == Some(Panel::Lyrics)).on_click(toggle(Panel::Lyrics))))
                    .child(side_button("full-queue", "list.bullet", open == Some(Panel::Queue)).on_click(toggle(Panel::Queue))),
            )
            .with_animation("full-in", Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()), |d, t| d.opacity(t))
            .into_any_element()
    }
}
