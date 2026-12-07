//! Equalizer (the Mac app's Window > Equalizer): on/off, presets, ten draggable bands.

use std::{cell::Cell, rc::Rc};

use gpui_kit::component::{
    button::Button,
    menu::{DropdownMenu as _, PopupMenuItem},
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::{tr};
use crate::{
    player::Player,
    settings::{BANDS, PRESETS},
    ui::{u, color, h_flex, v_flex},
};

const RANGE: f32 = 12.0;
const TRACK_H: f32 = 160.;

pub struct EqView {
    player: Entity<Player>,
    bounds: Vec<Rc<Cell<Bounds<Pixels>>>>,
    dragging: Option<usize>,
}

impl EqView {
    pub fn new(player: Entity<Player>, cx: &mut Context<Self>) -> Self {
        cx.observe(&player, |_, _, cx| cx.notify()).detach();
        Self { player, bounds: (0..10).map(|_| Rc::default()).collect(), dragging: None }
    }

    fn drag(&mut self, band: usize, at: Point<Pixels>, cx: &mut Context<Self>) {
        let b = self.bounds[band].get();
        if b.size.height <= px(0.) {
            return;
        }
        // Top = +12 dB, bottom = -12 dB, snapped to half dB like the Mac app.
        let f = ((at.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
        let db = ((1.0 - f) * 2.0 * RANGE - RANGE) * 2.0;
        let db = db.round() / 2.0;
        self.dragging = Some(band);
        self.player.update(cx, |p, cx| {
            let mut gains = p.settings.eq;
            gains[band] = db;
            p.set_eq(true, gains, "Manuell", cx);
        });
    }

    fn band(&self, i: usize, db: f32, enabled: bool, cx: &mut Context<Self>) -> impl IntoElement {
        let bounds = self.bounds[i].clone();
        let dragging = self.dragging == Some(i);
        let this = cx.entity().downgrade();
        let knob_top = (1.0 - (db + RANGE) / (2.0 * RANGE)) * TRACK_H;
        v_flex()
            .items_center()
            .gap_2()
            .child(div().text_size(u(10.)).text_color(color::text3()).child(format!("{db:+.1}")))
            .child(
                div()
                    .id(("band", i))
                    .relative()
                    .w(u(28.))
                    .h(u(TRACK_H))
                    .cursor_pointer()
                    .child(div().absolute().left(u(12.5)).top_0().w(u(3.)).h_full().rounded_full().bg(white().opacity(0.15)))
                    // 0 dB line
                    .child(div().absolute().left(u(6.)).top(u(TRACK_H / 2.)).w(u(16.)).h(u(1.)).bg(white().opacity(0.2)))
                    .child(
                        div()
                            .absolute()
                            .left(u(5.))
                            .top(u(knob_top - 9.))
                            .size(u(18.))
                            .rounded_full()
                            .bg(if enabled { white() } else { white().opacity(0.4) })
                            .shadow_md(),
                    )
                    .child(
                        canvas(
                            move |b, _, _| bounds.set(b),
                            move |_, _, window, _| {
                                if !dragging {
                                    return;
                                }
                                let mv = this.clone();
                                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Bubble && e.dragging() {
                                        let _ = mv.update(cx, |eq, cx| eq.drag(i, e.position, cx));
                                    }
                                });
                                let up = this.clone();
                                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                                    if phase == DispatchPhase::Bubble {
                                        let _ = up.update(cx, |eq, cx| {
                                            eq.dragging = None;
                                            cx.notify();
                                        });
                                    }
                                });
                            },
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_mouse_down(MouseButton::Left, cx.listener(move |eq, e: &MouseDownEvent, _, cx| eq.drag(i, e.position, cx))),
            )
            .child(div().text_size(u(11.)).text_color(color::text2()).child(BANDS[i]))
    }
}

impl Render for EqView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let s = self.player.read(cx).settings.clone();
        let player = self.player.clone();
        let toggle_player = self.player.clone();
        let (gains, on) = (s.eq, s.eq_on);
        let bands: Vec<AnyElement> = (0..10).map(|i| self.band(i, gains[i], on, cx).into_any_element()).collect();
        v_flex()
            .gap_5()
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Switch::new("eq-on").checked(on).on_click(move |checked, _, cx| {
                            toggle_player.update(cx, |p, cx| {
                                let (g, preset) = (p.settings.eq, p.settings.eq_preset.clone());
                                p.set_eq(*checked, g, &preset, cx)
                            })
                        }),
                    )
                    .child(div().text_size(u(13.)).child(tr("Ein")))
                    .child(div().flex_1())
                    .child(Button::new("preset").outline().label(crate::i18n::preset(&s.eq_preset)).dropdown_menu(move |mut menu, _, _| {
                        for (name, values) in PRESETS {
                            let player = player.clone();
                            menu = menu.item(PopupMenuItem::new(crate::i18n::preset(name)).on_click(move |_, _, cx| {
                                player.update(cx, |p, cx| p.set_eq(true, *values, name, cx))
                            }));
                        }
                        menu
                    })),
            )
            .child(h_flex().justify_between().px_2().children(bands))
            .when(!on, |d| d.child(div().text_size(u(12.)).text_color(color::text3()).child(tr("Der Equalizer ist aus."))))
    }
}
