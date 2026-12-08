//! Right side panels toggled from the player pill: Lyrics (time-synced) and Playing Next.

use std::time::{Duration, Instant};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::{tr, trf};
use crate::{
    app::AppView,
    images,
    library::Page,
    player_bar::Panel,
    ui::{u, DISPLAY_FONT, color, h_flex, icon, v_flex},
};

/// How long the lyrics stay where they were scrolled by hand before gliding back.
const LYRICS_PAUSE: Duration = Duration::from_secs(3);

impl AppView {
    /// The panel slides in and out (`closing`), and its left edge can be dragged to resize it.
    pub(crate) fn panel(&mut self, panel: Panel, closing: bool, anim: usize, animate: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let body = match panel {
            Panel::Lyrics => self.lyrics(animate, 22., 0., window, cx),
            Panel::Queue => self.queue(cx),
        };
        let w = self.player.read(cx).settings.panel_width;
        let edge = div()
            .id("panel-edge")
            .absolute()
            .left_0()
            .top_0()
            .bottom_0()
            .w(px(6.))
            .cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.panel_drag = true;
                cx.stop_propagation();
                cx.notify();
            }));
        // Over the page, which runs on underneath: see-through like the pill.
        let el = div()
            .absolute()
            .top_0()
            .right_0()
            .bottom_0()
            .w(u(w))
            .overflow_hidden()
            .occlude()
            .bg(self.tint(cx).pill.opacity(0.9))
            .border_l_1()
            .border_color(color::stroke())
            // Fixed width inside, so the content slides instead of squeezing.
            .child(v_flex().w(u(w)).h_full().pt(u(46.)).child(if animate {
                div()
                    .size_full()
                    .child(body)
                    .with_animation(("panel-body", self.panel_swap), Animation::new(std::time::Duration::from_millis(240)).with_easing(ease_out_quint()), |d, t| d.opacity(t))
                    .into_any_element()
            } else {
                body
            }))
            .child(edge);
        if !animate {
            return el.into_any_element();
        }
        el.with_animation(("panel", anim), Animation::new(crate::app::PANEL_ANIM).with_easing(ease_in_out), move |d, t| {
            d.w(u(w * if closing { 1. - t } else { t }))
        })
        .into_any_element()
    }

    /// Time-synced lyrics at text size `size` (the panel's 22, bigger in the full screen player).
    /// `top`: room above the first line, inside the list (lines scroll on up past it).
    pub(crate) fn lyrics(&mut self, animate: bool, size: f32, top: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let player = self.player.read(cx);
        let time = player.time;
        let Some(id) = player.current().filter(|t| t.lyrics).and_then(|t| t.catalog_id.clone()) else {
            return no_lyrics();
        };
        let key = format!("lyrics:{id}");
        let lines = match self.library.read(cx).page(&key).as_deref() {
            Some(Page::Lyrics(lines)) if !lines.is_empty() => lines.clone(),
            Some(Page::Lyrics(_)) => return no_lyrics(),
            _ if self.library.read(cx).failed(&key) => return no_lyrics(),
            _ => return crate::ui::loading(),
        };
        // Current line: the last one that has started (a small lead feels in sync, like Apple's).
        let current = lines.iter().rposition(|l| l.start <= time + 0.25);
        // A new line glides into place, unless the list was scrolled by hand in the last 3 s;
        // after that pause it glides back to the current line.
        let browsing = self.lyrics_scrolled.is_some_and(|t| t.elapsed() < LYRICS_PAUSE);
        if !browsing && (current != self.lyrics_line || self.lyrics_scrolled.take().is_some()) {
            self.lyrics_glide = Some((self.lyrics_scroll.offset().y, Instant::now()));
        }
        self.lyrics_line = current;
        if !browsing && self.lyrics_glide.is_some() {
            self.follow_lyrics(current.unwrap_or(0), animate, window);
        }
        v_flex()
            .id("lyrics")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.lyrics_scroll)
            .on_scroll(cx.listener(|this, _, _, cx| {
                this.lyrics_scrolled = Some(Instant::now());
                this.lyrics_glide = None;
                // Come back once the pause is over, even if nothing else redraws (paused song).
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(LYRICS_PAUSE + Duration::from_millis(50)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
            }))
            .px_6()
            .pt(u(top))
            // Room to keep even the last lines up at the current line's spot.
            .pb(u(560.))
            .gap_4()
            .children(lines.into_iter().enumerate().map(|(i, line)| {
                let active = Some(i) == current;
                div()
                    .id(("line", i))
                    .flex_none()
                    .font_family(DISPLAY_FONT)
                    .text_size(u(size))
                    .line_height(u((size * 1.27).round()))
                    .font_weight(FontWeight::BOLD)
                    .text_color(if active { white() } else { white().opacity(0.32) })
                    .cursor_pointer()
                    .hover(|s| s.text_color(white().opacity(if active { 1.0 } else { 0.6 })))
                    .child(line.text.clone())
                    // Click a line to jump there, like in Apple Music (and follow again at once).
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.lyrics_scrolled = None;
                        this.player.update(cx, |p, cx| p.seek(line.start, cx));
                    }))
            }))
            .into_any_element()
    }

    /// One frame of gliding the current line to a fifth down the panel (Apple's spot for it):
    /// 0.7 s, eased in and out, from where the list was when the glide began.
    fn follow_lyrics(&mut self, line: usize, animate: bool, window: &mut Window) {
        let Some((from, since)) = self.lyrics_glide else { return };
        let s = &self.lyrics_scroll;
        // Line positions are known after the first layout; until then try again next frame.
        let Some(item) = s.bounds_for_item(line) else {
            window.request_animation_frame();
            return;
        };
        let view = s.bounds();
        let target = (view.top() + view.size.height * 0.2 - item.top()).clamp(-s.max_offset().y, px(0.));
        let t = if animate { (since.elapsed().as_secs_f32() / 0.7).min(1.) } else { 1. };
        let eased = if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. };
        s.set_offset(point(px(0.), from + (target - from) * eased));
        if t < 1. {
            window.request_animation_frame();
        } else {
            self.lyrics_glide = None;
        }
    }

    pub(crate) fn queue(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
                    .h(u(48.))
                    .px_2()
                    .gap_3()
                    .rounded(u(7.))
                    .hover(|s| s.bg(color::hover()))
                    .child(div().size(u(36.)).flex_none().rounded(u(4.)).overflow_hidden().bg(color::hover()).when_some(art, |d, a| d.child(crate::ui::art(a, 4.))))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().text_size(u(13.)).child(t.title.clone()))
                            .child(div().truncate().text_size(u(12.)).text_color(color::text2()).child(t.artist.clone())),
                    )
                    .child(
                        div()
                            .id(("rm", at))
                            .size(u(26.))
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
            .pb(u(140.))
            .child(section(tr("Als Nächstes")))
            .when_some(station, |d, s| d.child(div().px_2().pb_2().text_size(u(12.)).text_color(color::text2()).child(trf("Sender: {}", &s.name))))
            .when(rows.is_empty(), |d| d.child(div().px_2().text_size(u(13.)).text_color(color::text3()).child(tr("Keine weiteren Titel"))))
            .children(rows)
            .when(!history.is_empty(), |d| {
                d.child(section(tr("Verlauf"))).children(history.into_iter().map(|t| {
                    v_flex()
                        .px_2()
                        .py_1()
                        .child(div().truncate().text_size(u(13.)).text_color(color::text2()).child(t.title))
                        .child(div().truncate().text_size(u(12.)).text_color(color::text3()).child(t.artist))
                }))
            })
            .into_any_element()
    }
}

fn section(title: &str) -> Div {
    div().flex_none().px_2().pt_3().pb_2().text_size(u(15.)).font_weight(FontWeight::BOLD).child(title.to_string())
}

/// The web player's wording when a song has no lyrics.
fn no_lyrics() -> AnyElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_2()
        .px_6()
        .pb(u(120.))
        .child(div().text_size(u(13.)).font_weight(FontWeight::BOLD).child(tr("Kein Liedtext verfügbar")))
        .child(div().text_center().text_size(u(12.)).text_color(color::text2()).child(tr("Für diesen Titel ist kein Liedtext verfügbar.")))
        .into_any_element()
}

#[allow(dead_code)]
fn empty(text: &str) -> AnyElement {
    v_flex().size_full().items_center().justify_center().px_6().text_size(u(13.)).text_color(color::text3()).child(text.to_string()).into_any_element()
}
