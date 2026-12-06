//! Contents of the floating mini player pill (macOS 27 layout). Its own view, so the 4 Hz time
//! updates only re-render this bar. The pill background is drawn by the window, which knows the
//! page color.

use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};

use crate::i18n::{tr};
use crate::{
    api::Track,
    images,
    library::Library,
    player::{Player, Repeat},
    ui::{u, color, fmt_time, h_flex, icon, menu_item, v_flex},
};

/// Which side panel is open (toggled from the pill, shown by the window).
#[derive(Clone, Copy, PartialEq)]
pub enum Panel {
    Lyrics,
    Queue,
}

pub struct Panels {
    pub open: Option<Panel>,
}

impl Panels {
    pub fn toggle(&mut self, panel: Panel, cx: &mut Context<Self>) {
        self.open = if self.open == Some(panel) { None } else { Some(panel) };
        cx.notify();
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Knob {
    Seek,
    Volume,
}

pub struct PlayerBar {
    player: Entity<Player>,
    library: Entity<Library>,
    app: WeakEntity<crate::app::AppView>,
    panels: Entity<Panels>,
    /// Slider being dragged and its current position (0..1).
    drag: Option<(Knob, f32)>,
    seek_bounds: Rc<Cell<Bounds<Pixels>>>,
    volume_bounds: Rc<Cell<Bounds<Pixels>>>,
    /// "Artist — Album" scrolling sideways: what it shows, when the cycle started, where it
    /// stopped while hovered, the last offset, and the widths of its box and its text.
    marquee_key: String,
    marquee_start: Instant,
    marquee_frozen: Option<f32>,
    marquee_at: f32,
    marquee_box: Rc<Cell<Pixels>>,
    marquee_text: Rc<Cell<Pixels>>,
    /// Redraws the pill while the text scrolls.
    ticker: Option<Task<()>>,
}

/// Space between the end of the scrolling text and its repeat, its speed (px/s) and the pause
/// at the start of each pass (s).
const MARQUEE_GAP: f32 = 40.;
const MARQUEE_SPEED: f32 = 28.;
const MARQUEE_PAUSE: f32 = 2.5;

impl PlayerBar {
    pub fn new(
        player: Entity<Player>,
        panels: Entity<Panels>,
        library: Entity<Library>,
        app: WeakEntity<crate::app::AppView>,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.observe(&player, |_, _, cx| cx.notify()).detach();
        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        cx.observe(&panels, |_, _, cx| cx.notify()).detach();
        Self {
            player,
            library,
            app,
            panels,
            drag: None,
            seek_bounds: Default::default(),
            volume_bounds: Default::default(),
            marquee_key: String::new(),
            marquee_start: Instant::now(),
            marquee_frozen: None,
            marquee_at: 0.,
            marquee_box: Default::default(),
            marquee_text: Default::default(),
            ticker: None,
        }
    }

    fn bounds(&self, knob: Knob) -> Bounds<Pixels> {
        match knob {
            Knob::Seek => self.seek_bounds.get(),
            Knob::Volume => self.volume_bounds.get(),
        }
    }

    fn fraction(&self, knob: Knob, at: Point<Pixels>) -> f32 {
        let b = self.bounds(knob);
        if b.size.width <= px(0.) { 0.0 } else { ((at.x - b.origin.x) / b.size.width).clamp(0.0, 1.0) }
    }

    fn drag_to(&mut self, knob: Knob, at: Point<Pixels>, cx: &mut Context<Self>) {
        let f = self.fraction(knob, at);
        self.drag = Some((knob, f));
        // Volume follows the pointer live; seeking happens on release (no stutter while dragging).
        if knob == Knob::Volume {
            self.player.update(cx, |p, cx| p.set_volume(f, cx));
        }
        cx.notify();
    }

    fn end_drag(&mut self, cx: &mut Context<Self>) {
        if let Some((Knob::Seek, f)) = self.drag {
            self.player.update(cx, |p, cx| {
                let to = f as f64 * p.duration;
                p.seek(to, cx)
            });
        }
        self.drag = None;
        cx.notify();
    }

    /// Apple-style slider: thin line in a 20 px tall hit area, thicker on hover/drag, draggable
    /// even when the pointer leaves it.
    fn slider(&self, knob: Knob, value: f32, cx: &mut Context<Self>) -> impl IntoElement {
        let dragging = self.drag.is_some_and(|(k, _)| k == knob);
        let shown = match self.drag {
            Some((k, f)) if k == knob => f,
            _ => value,
        };
        let bounds = match knob {
            Knob::Seek => self.seek_bounds.clone(),
            Knob::Volume => self.volume_bounds.clone(),
        };
        let group: SharedString = if knob == Knob::Seek { "seek".into() } else { "volume".into() };
        let this = cx.entity().downgrade();
        div()
            .id(group.clone())
            .group(group.clone())
            .relative()
            .h(u(20.))
            .w_full()
            .flex()
            .items_center()
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .h(u(if dragging { 6. } else { 3. }))
                    .group_hover(group.clone(), |s| s.h(u(6.)))
                    .rounded_full()
                    .bg(white().opacity(0.18))
                    .child(
                        div()
                            .h_full()
                            .w(relative(shown.clamp(0.0, 1.0)))
                            .rounded_full()
                            .bg(white().opacity(if dragging { 0.95 } else { 0.72 })),
                    ),
            )
            .child(
                canvas(
                    move |b, _, _| bounds.set(b),
                    move |_, _, window, _| {
                        if !dragging {
                            return;
                        }
                        // While dragging, follow the pointer anywhere in the window.
                        let mv = this.clone();
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble && e.dragging() {
                                let _ = mv.update(cx, |bar, cx| bar.drag_to(knob, e.position, cx));
                            }
                        });
                        let up = this.clone();
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                            if phase == DispatchPhase::Bubble {
                                let _ = up.update(cx, |bar, cx| bar.end_drag(cx));
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
            .on_mouse_down(MouseButton::Left, cx.listener(move |bar, e: &MouseDownEvent, _, cx| bar.drag_to(knob, e.position, cx)))
    }
}

/// Round "…" button that opens a menu on a normal click (like Apple's).
pub fn more_button(id: impl Into<ElementId>) -> gpui_kit::component::button::Button {
    use gpui_kit::component::button::{Button, ButtonVariants as _};
    Button::new(id).ghost().size(u(34.)).rounded_full().text_color(color::text()).child(icon("ellipsis", 15.))
}

fn control(id: &'static str, name: &'static str, size: f32, enabled: bool, active: bool) -> Stateful<Div> {
    div()
        .id(id)
        .size(u(34.))
        .flex_none()
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .text_color(if active {
            color::accent()
        } else if enabled {
            color::text()
        } else {
            color::text3()
        })
        .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(color::hover())).active(|s| s.bg(color::pressed())))
        .child(icon(name, size))
}

impl PlayerBar {
    /// The pill's "…" menu, like the Mac mini player's: favourite, links, equalizer, autoplay.
    fn more_menu(&self, track: Option<crate::api::Track>, favourite: bool) -> impl IntoElement {
        let (player, library, app) = (self.player.clone(), self.library.clone(), self.app.clone());
        // The pill sits at the bottom edge, so its menu opens upwards.
        more_button("more").dropdown_menu_with_anchor(Anchor::BottomRight, move |menu, _, cx| {
            let autoplay = player.read(cx).settings.autoplay;
            let (p_eq, p_auto) = (player.clone(), player.clone());
            let menu = match track.clone().filter(|t| t.catalog_id.is_some()) {
                Some(t) => {
                    let (lib1, lib2, lib3, t1, t2, t3, t4) = (library.clone(), library.clone(), library.clone(), t.clone(), t.clone(), t.clone(), t.clone());
                    let (app1, app2) = (app.clone(), app.clone());
                    let (lib4, t5) = (library.clone(), t.clone());
                    menu.item(menu_item(if favourite { tr("Favoriten widerrufen") } else { tr("Favorit:in") }, if favourite { "star.slash" } else { "star" }).on_click(move |_, _, cx| {
                        lib1.update(cx, |l, cx| l.favourite(&t1, !favourite, cx))
                    }))
                    .item(menu_item(tr("Teilen"), "square.and.arrow.up").on_click(move |_, window, cx| {
                        if let Some(url) = lib4.read(cx).song_url(&t5) {
                            crate::share::share(window, &t5.title, &url);
                        }
                    }))
                    .item(menu_item(tr("Link kopieren"), "link").on_click(move |_, _, cx| {
                        if let Some(url) = lib2.read(cx).song_url(&t2) {
                            cx.write_to_clipboard(ClipboardItem::new_string(url));
                        }
                    }))
                    .separator()
                    .item(PopupMenuItem::new(tr("Zum Album")).on_click(move |_, _, cx| crate::pages::go_to(&lib3, &app1, &t3, false, cx)))
                    .item(PopupMenuItem::new(tr("Zum/zur Künstler:in")).on_click({
                        let lib = library.clone();
                        move |_, _, cx| crate::pages::go_to(&lib, &app2, &t4, true, cx)
                    }))
                    .separator()
                }
                None => menu,
            };
            menu.item(PopupMenuItem::new(tr("Equalizer …")).on_click(move |_, window, cx| crate::dialogs::equalizer(p_eq.clone(), window, cx)))
                .item(PopupMenuItem::new(tr("Autoplay")).checked(autoplay).on_click(move |_, _, cx| p_auto.update(cx, |p, cx| p.toggle_autoplay(cx))))
        })
    }
}

impl PlayerBar {
    /// Artwork, title with the favourite star, "Artist — Album" and the progress line, on the
    /// pill itself (no box of its own, like the web player's).
    #[allow(clippy::too_many_arguments)]
    fn now_playing(&mut self, t: Track, art: Option<ImageSource>, favourite: bool, live: bool, time: f64, duration: f64, cx: &mut Context<Self>) -> AnyElement {
        let star = t.catalog_id.is_some().then(|| {
            let (lib, t) = (self.library.clone(), t.clone());
            // The star toggles the favourite, like the web player's.
            div()
                .id("fav")
                .flex_none()
                .cursor_pointer()
                .text_color(if favourite { color::accent() } else { color::text3() })
                .hover(|s| s.text_color(color::accent()))
                .child(icon(if favourite { "star.fill" } else { "star" }, 10.))
                .on_click(move |_, _, cx| lib.update(cx, |l, cx| l.favourite(&t, !favourite, cx)))
        });
        h_flex()
            .flex_1()
            .min_w_0()
            .h(u(44.))
            .px_2()
            .gap(u(10.))
            .child(
                div()
                    .size(u(34.))
                    .flex_none()
                    .rounded(u(5.))
                    .overflow_hidden()
                    .bg(color::hover())
                    .map(|d| match art {
                        Some(a) => d.child(crate::ui::art(a, 5.)),
                        None => d.flex().items_center().justify_center().text_color(color::text3()).child(icon("music.note", 15.)),
                    }),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        h_flex()
                            .gap_1()
                            .child(self.link("title", 0, t.title.clone(), false, &t).min_w_0().truncate().text_size(u(12.)).font_weight(FontWeight::MEDIUM).text_color(color::text()))
                            .children(star)
                            .child(div().flex_1())
                            .when(!live, |d| d.child(div().flex_none().text_size(u(11.)).text_color(color::text3()).child(format!("{} / {}", fmt_time(time), fmt_time(duration)))))
                            .when(live, |d| d.child(div().flex_none().text_size(u(10.)).font_weight(FontWeight::SEMIBOLD).text_color(color::accent()).child("LIVE"))),
                    )
                    .child(self.subtitle(&t, cx))
                    .when(!live, |d| d.child(div().mt(u(-5.)).mb(u(-6.)).child(self.slider(Knob::Seek, (time / duration.max(1.0)) as f32, cx)))),
            )
            .into_any_element()
    }

    /// Text that opens the song's album or artist (underlined on hover), like the web player's.
    fn link(&self, id: &'static str, copy: usize, label: String, artist: bool, t: &Track) -> Stateful<Div> {
        let (lib, app, t) = (self.library.clone(), self.app.clone(), t.clone());
        div().id((id, copy)).child(label).when(t.catalog_id.is_some(), move |d| {
            d.cursor_pointer().hover(|s| s.underline()).on_click(move |_, _, cx| crate::pages::go_to(&lib, &app, &t, artist, cx))
        })
    }

    /// "Artist — Album" in full. Too long for the pill, it scrolls right to left in a loop with a
    /// pause at the start, and stops while the pointer is on it so the links can be clicked.
    fn subtitle(&mut self, t: &Track, cx: &mut Context<Self>) -> AnyElement {
        let key = format!("{}|{}|{}", t.id, t.artist, t.album);
        if key != self.marquee_key {
            self.marquee_key = key;
            self.marquee_start = Instant::now();
            self.marquee_frozen = None;
        }
        let (boxed, text_w) = (self.marquee_box.get(), self.marquee_text.get());
        let overflow = text_w > boxed + px(1.);
        let offset = if overflow {
            self.marquee_offset(f32::from(text_w) + MARQUEE_GAP, cx)
        } else {
            self.ticker = None;
            0.
        };
        let text = |copy: usize| {
            h_flex()
                .flex_none()
                .whitespace_nowrap()
                .child(self.link("artist", copy, t.artist.clone(), true, t))
                .when(!t.album.is_empty(), |d| d.child(div().px(u(4.)).child("—")).child(self.link("album", copy, t.album.clone(), false, t)))
        };
        let (box_cell, text_cell) = (self.marquee_box.clone(), self.marquee_text.clone());
        div()
            .id("subtitle")
            .relative()
            .w_full()
            .overflow_hidden()
            .text_size(u(11.))
            .text_color(color::text2())
            .on_hover(cx.listener(|bar, hovered: &bool, _, cx| bar.hover_marquee(*hovered, cx)))
            .child(canvas(move |b, _, _| box_cell.set(b.size.width), |_, _, _, _| {}).absolute().size_full())
            .child(
                h_flex()
                    .ml(px(-offset))
                    .child(text(0).relative().child(canvas(move |b, _, _| text_cell.set(b.size.width), |_, _, _, _| {}).absolute().size_full()))
                    .when(overflow, |d| d.child(div().flex_none().w(px(MARQUEE_GAP))).child(text(1))),
            )
            .into_any_element()
    }

    /// Scroll position now (px); keeps a ~30 fps redraw going while it moves.
    fn marquee_offset(&mut self, distance: f32, cx: &mut Context<Self>) -> f32 {
        let at = match self.marquee_frozen {
            Some(at) => at,
            None => {
                if self.ticker.is_none() {
                    // 30 frames a second look smooth at this speed and cost far less than every vsync.
                    self.ticker = Some(cx.spawn(async move |this, cx| {
                        loop {
                            cx.background_executor().timer(Duration::from_millis(33)).await;
                            if this.update(cx, |_, cx| cx.notify()).is_err() {
                                break;
                            }
                        }
                    }));
                }
                let t = self.marquee_start.elapsed().as_secs_f32() % (MARQUEE_PAUSE + distance / MARQUEE_SPEED);
                (t - MARQUEE_PAUSE).max(0.) * MARQUEE_SPEED
            }
        };
        self.marquee_at = at;
        at
    }

    fn hover_marquee(&mut self, hovered: bool, cx: &mut Context<Self>) {
        if hovered {
            self.marquee_frozen = Some(self.marquee_at);
            self.ticker = None;
        } else if let Some(at) = self.marquee_frozen.take() {
            // Go on from where it stopped.
            let since = if at > 0. { MARQUEE_PAUSE + at / MARQUEE_SPEED } else { 0. };
            self.marquee_start = Instant::now().checked_sub(Duration::from_secs_f32(since)).unwrap_or_else(Instant::now);
        }
        cx.notify();
    }
}

impl Render for PlayerBar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.read(cx);
        let track: Option<Track> = player.current().cloned();
        let has = track.is_some();
        // Greyed out for songs without lyrics (Apple's `hasLyrics`).
        let has_lyrics = track.as_ref().is_some_and(|t| t.lyrics && t.catalog_id.is_some());
        let in_queue = player.index.is_some();
        let playing = player.is_playing();
        let (time, duration, volume) = (player.time, player.duration, player.volume);
        let (shuffled, repeat, live) = (player.shuffled(), player.repeat, player.station.is_some());
        let open = self.panels.read(cx).open;
        let favourite = track.as_ref().is_some_and(|t| self.library.read(cx).is_favourite(t));
        let art = track.as_ref().and_then(|t| t.artwork.clone()).and_then(|a| images::image(&a, 38, cx));
        let entity = self.player.clone();
        let panels = self.panels.clone();
        if !has {
            self.ticker = None;
        }

        let on = |f: fn(&mut Player, &mut Context<Player>)| {
            let entity = entity.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| entity.update(cx, f)
        };
        let panel = |p: Panel| {
            let panels = panels.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| panels.update(cx, |s, cx| s.toggle(p, cx))
        };
        let volume_icon = match volume {
            v if v == 0.0 => "speaker.slash.fill",
            v if v < 0.34 => "speaker.1.fill",
            v if v < 0.67 => "speaker.2.fill",
            _ => "speaker.3.fill",
        };

        h_flex()
            .size_full()
            .px_3()
            .gap_2()
            .child(
                h_flex()
                    .gap(u(1.))
                    .child(control("shuffle", "shuffle", 14., in_queue, shuffled).on_click(on(Player::toggle_shuffle)))
                    .child(control("prev", "backward.fill", 17., in_queue, false).on_click(on(Player::previous)))
                    .child(
                        control("toggle", if playing { "pause.fill" } else { "play.fill" }, 22., has, false)
                            .size(u(40.))
                            .on_click(on(Player::toggle)),
                    )
                    .child(control("next", "forward.fill", 17., has, false).on_click(on(Player::next)))
                    .child(
                        control("repeat", if repeat == Repeat::One { "repeat.1" } else { "repeat" }, 14., in_queue, repeat != Repeat::Off)
                            .on_click(on(Player::cycle_repeat)),
                    ),
            )
            .child(match track.clone() {
                // Nothing chosen yet: the Apple logo, like the web player's empty pill.
                None => h_flex().flex_1().min_w_0().h(u(44.)).justify_center().text_color(color::text3()).child(icon("apple.logo", 20.)).into_any_element(),
                Some(t) => self.now_playing(t, art, favourite, live, time, duration, cx),
            })
            .child(
                h_flex()
                    .gap(u(1.))
                    .child(self.more_menu(track.clone(), favourite))
                    .when(track.as_ref().is_some_and(|t| t.video), |d| {
                        let app = self.app.clone();
                        d.child(control("video", "tv.fill", 14., true, false).on_click(move |_, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                app.video_open = !app.video_open;
                                cx.notify();
                            });
                        }))
                    })
                    .child(control("lyrics", "quote.bubble", 15., has_lyrics || open == Some(Panel::Lyrics), open == Some(Panel::Lyrics)).on_click(panel(Panel::Lyrics)))
                    .child(control("queue", "list.bullet", 15., true, open == Some(Panel::Queue)).on_click(panel(Panel::Queue)))
                    .child(control("mute", volume_icon, 14., true, false).on_click(on(Player::toggle_mute)))
                    .child(div().w(u(84.)).child(self.slider(Knob::Volume, volume, cx))),
            )
    }
}
