//! Full screen player, like the Mac app's: big artwork with the controls under it, lyrics beside
//! it, all over the artwork blurred into soft color.

use std::time::Duration;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    app::AppView,
    images,
    ui::{u, h_flex, rim_button},
};

impl AppView {
    pub(crate) fn full_player(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let animate = player.settings.animations;
        let track = player.current().cloned();
        let background = track.as_ref().and_then(|t| t.artwork.as_deref()).and_then(|a| images::blurred(a, cx));
        let has_lyrics = track.as_ref().is_some_and(|t| t.lyrics && t.catalog_id.is_some());
        let lyrics = (self.full_lyrics && has_lyrics).then(|| self.lyrics(animate, 34., window, cx));
        let close = cx.listener(|this, _, window, cx| this.set_full(false, window, cx));
        let toggle_lyrics = cx.listener(|this, _, _, cx| {
            this.full_lyrics = !this.full_lyrics;
            this.lyrics_glide = None;
            this.load_lyrics(cx);
            cx.notify();
        });
        let full_lyrics = self.full_lyrics;
        div()
            .id("full-player")
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(rgb(0x101012))
            .when_some(background, |d, a| d.child(img(a).absolute().inset_0().size_full().object_fit(ObjectFit::Cover)))
            // Dark enough for white text on any artwork.
            .child(div().absolute().inset_0().bg(black().opacity(0.42)))
            .child(
                h_flex()
                    .size_full()
                    .px(u(72.))
                    .gap(u(64.))
                    .child(div().flex_1().h_full().flex().items_center().justify_center().child(self.full_bar.clone()))
                    .when_some(lyrics, |d, l| d.child(div().flex_1().h_full().pt(u(120.)).child(l))),
            )
            .child(
                h_flex()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(u(64.))
                    .px_5()
                    .child(rim_button("full-close", "chevron.down", 34., 14.).on_click(close))
                    .child(div().flex_1())
                    .when(has_lyrics, |d| {
                        d.child(rim_button("full-lyrics", "quote.bubble", 34., 14.).when(full_lyrics, |b| b.bg(white().opacity(0.3))).on_click(toggle_lyrics))
                    }),
            )
            .with_animation("full-in", Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()), |d, t| d.opacity(t))
            .into_any_element()
    }
}
