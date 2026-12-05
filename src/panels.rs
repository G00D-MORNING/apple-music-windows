//! Right side panels toggled from the player pill: Lyrics (time-synced) and Playing Next.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    app::{AppView, PANEL_W},
    images,
    library::Page,
    player_bar::Panel,
    ui::{DISPLAY_FONT, color, h_flex, icon, v_flex},
};

impl AppView {
    pub(crate) fn panel(&mut self, panel: Panel, cx: &mut Context<Self>) -> AnyElement {
        let body = match panel {
            Panel::Lyrics => self.lyrics(cx),
            Panel::Queue => self.queue(cx),
        };
        v_flex()
            .w(px(PANEL_W))
            .h_full()
            .flex_none()
            .pt(px(46.))
            .bg(white().opacity(0.04))
            .border_l_1()
            .border_color(color::stroke())
            .child(body)
            .into_any_element()
    }

    fn lyrics(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let time = player.time;
        let Some(id) = player.current().and_then(|t| t.catalog_id.clone()) else {
            return empty("Keine Lyrics verfügbar");
        };
        let lines = match self.library.read(cx).page(&format!("lyrics:{id}")).as_deref() {
            Some(Page::Lyrics(lines)) if !lines.is_empty() => lines.clone(),
            Some(Page::Lyrics(_)) => return empty("Für diesen Titel gibt es keine Lyrics."),
            _ => return empty("Lyrics werden geladen …"),
        };
        // Current line: the last one that has started (a small lead feels in sync, like Apple's).
        let current = lines.iter().rposition(|l| l.start <= time + 0.25);
        if let Some(c) = current {
            self.lyrics_scroll.scroll_to_item(c.saturating_sub(2));
        }
        let player = self.player.clone();
        v_flex()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.lyrics_scroll)
            .px_6()
            .pb(px(140.))
            .gap_4()
            .children(lines.into_iter().enumerate().map(|(i, line)| {
                let active = Some(i) == current;
                let player = player.clone();
                div()
                    .id(("line", i))
                    .flex_none()
                    .font_family(DISPLAY_FONT)
                    .text_size(px(22.))
                    .line_height(px(28.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if active { white() } else { white().opacity(0.32) })
                    .cursor_pointer()
                    .hover(|s| s.text_color(white().opacity(if active { 1.0 } else { 0.6 })))
                    .child(line.text.clone())
                    // Click a line to jump there, like in Apple Music.
                    .on_click(move |_, _, cx| player.update(cx, |p, cx| p.seek(line.start, cx)))
            }))
            .into_any_element()
    }

    fn queue(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let upcoming: Vec<_> = player.upcoming().iter().take(200).cloned().collect();
        let history: Vec<_> = player.history().iter().rev().take(30).cloned().collect();
        let index = player.index.unwrap_or(0);
        let station = player.station.clone();
        let entity = self.player.clone();
        let mut rows = Vec::new();
        for (i, t) in upcoming.iter().enumerate() {
            let at = index + 1 + i;
            let art = t.artwork.as_deref().and_then(|a| images::image(a, 36, cx));
            let (jump, remove) = (entity.clone(), entity.clone());
            rows.push(
                h_flex()
                    .id(("q", at))
                    .group("q")
                    .flex_none()
                    .h(px(48.))
                    .px_2()
                    .gap_3()
                    .rounded(px(7.))
                    .hover(|s| s.bg(color::hover()))
                    .child(div().size(px(36.)).flex_none().rounded(px(4.)).overflow_hidden().bg(color::hover()).when_some(art, |d, a| d.child(crate::ui::art(a, 4.))))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(px(13.)).child(t.title.clone()))
                            .child(div().truncate().text_size(px(12.)).text_color(color::text2()).child(t.artist.clone())),
                    )
                    .child(
                        div()
                            .id(("rm", at))
                            .size(px(26.))
                            .rounded_full()
                            .flex()
                            .items_center()
                            .justify_center()
                            .invisible()
                            .group_hover("q", |s| s.visible())
                            .text_color(color::text2())
                            .hover(|s| s.bg(color::hover()))
                            .child(icon("minus.circle", 14.))
                            .on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                remove.update(cx, |p, cx| p.remove(at, cx));
                            }),
                    )
                    .on_click(move |e, _, cx| {
                        if e.click_count() >= 2 {
                            jump.update(cx, |p, cx| p.jump(at, cx));
                        }
                    })
                    .into_any_element(),
            );
        }
        v_flex()
            .id("queue")
            .size_full()
            .overflow_y_scroll()
            .px_3()
            .pb(px(140.))
            .child(section("Als Nächstes"))
            .when_some(station, |d, s| d.child(div().px_2().pb_2().text_size(px(12.)).text_color(color::text2()).child(format!("Sender: {}", s.name))))
            .when(rows.is_empty(), |d| d.child(div().px_2().text_size(px(13.)).text_color(color::text3()).child("Keine weiteren Titel")))
            .children(rows)
            .when(!history.is_empty(), |d| {
                d.child(section("Verlauf")).children(history.into_iter().map(|t| {
                    v_flex()
                        .px_2()
                        .py_1()
                        .child(div().truncate().text_size(px(13.)).text_color(color::text2()).child(t.title))
                        .child(div().truncate().text_size(px(12.)).text_color(color::text3()).child(t.artist))
                }))
            })
            .into_any_element()
    }
}

fn section(title: &str) -> Div {
    div().flex_none().px_2().pt_3().pb_2().text_size(px(15.)).font_weight(FontWeight::BOLD).child(title.to_string())
}

fn empty(text: &str) -> AnyElement {
    v_flex().size_full().items_center().justify_center().px_6().text_size(px(13.)).text_color(color::text3()).child(text.to_string()).into_any_element()
}
