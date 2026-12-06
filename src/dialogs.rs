//! Small modal dialogs: text prompt (new/rename playlist), confirmation (delete), equalizer.

use std::rc::Rc;

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;
use gpui_kit::prelude::FluentBuilder as _;

use crate::{eq::EqView, player::Player, ui::{color, h_flex, v_flex}};

fn buttons(ok: &'static str, danger: bool, on_ok: Rc<dyn Fn(&mut Window, &mut App)>) -> impl IntoElement {
    h_flex()
        .justify_end()
        .gap_2()
        .child(Button::new("cancel").label("Abbrechen").on_click(|_, window, cx| window.close_dialog(cx)))
        .child(
            Button::new("ok")
                .label(ok)
                .map(|b| if danger { b.danger() } else { b.primary() })
                .on_click(move |_, window, cx| {
                    on_ok(window, cx);
                    window.close_dialog(cx);
                }),
        )
}

/// Ask for a name (Enter confirms). Empty input is ignored.
pub fn prompt(title: &'static str, ok: &'static str, initial: &str, window: &mut Window, cx: &mut App, on_ok: impl Fn(String, &mut App) + 'static) {
    let input = cx.new(|cx| InputState::new(window, cx).default_value(initial.to_string()));
    let on_ok: Rc<dyn Fn(String, &mut App)> = Rc::new(on_ok);
    let submit: Rc<dyn Fn(&mut Window, &mut App)> = {
        let (input, on_ok) = (input.clone(), on_ok.clone());
        Rc::new(move |_, cx| {
            let name = input.read(cx).value().trim().to_string();
            if !name.is_empty() {
                on_ok(name, cx);
            }
        })
    };
    {
        let submit = submit.clone();
        let handle = window.window_handle();
        cx.subscribe(&input, move |_, event: &InputEvent, cx| {
            if matches!(event, InputEvent::PressEnter { .. }) {
                let _ = handle.update(cx, |_, window, cx| {
                    submit(window, cx);
                    window.close_dialog(cx);
                });
            }
        })
        .detach();
    }
    input.update(cx, |s, cx| s.focus(window, cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title)
            .width(px(420.))
            .child(Input::new(&input))
            .footer(buttons(ok, false, submit.clone()))
    });
}

pub fn confirm(title: &'static str, message: String, ok: &'static str, window: &mut Window, cx: &mut App, on_ok: impl Fn(&mut App) + 'static) {
    let on_ok: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| on_ok(cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog
            .title(title)
            .width(px(420.))
            .child(div().text_size(px(13.)).text_color(color::text2()).child(message.clone()))
            .footer(buttons(ok, true, on_ok.clone()))
    });
}

pub fn equalizer(player: Entity<Player>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| EqView::new(player, cx));
    window.open_dialog(cx, move |dialog, _, _| dialog.title("Equalizer").width(px(560.)).child(v_flex().child(view.clone())));
}

/// Full text behind a "MEHR" link (playlist/album description).
pub fn text(title: String, subtitle: String, body: String, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.width(px(560.)).child(
            v_flex()
                .gap_1()
                .child(div().font_family(crate::ui::DISPLAY_FONT).text_size(px(22.)).font_weight(FontWeight::BOLD).child(title.clone()))
                .child(div().text_size(px(12.)).text_color(color::text2()).child(subtitle.clone()))
                .child(div().id("dialog-text").pt_3().max_h(px(420.)).overflow_y_scroll().text_size(px(13.)).line_height(px(19.)).child(body.clone())),
        )
    });
}

/// The artist page's "i": photo, birth date, origin, genre and biography.
pub fn artist_info(a: crate::library::ArtistPage, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let photo = a.photo.as_deref().and_then(|u| crate::images::image(u, 380, cx));
        let fact = |label: &'static str, value: &str| {
            v_flex()
                .flex_1()
                .child(div().text_size(px(11.)).text_color(color::text2()).child(label))
                .child(div().text_size(px(13.)).font_weight(FontWeight::SEMIBOLD).child(value.to_string()))
        };
        dialog.width(px(400.)).child(
            v_flex()
                .gap_3()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .h(px(300.))
                        .rounded(px(10.))
                        .bg(color::hover())
                        .when_some(photo, |d, p| d.child(img(p).size_full().rounded(px(10.)).object_fit(ObjectFit::Cover)))
                        .child(div().absolute().inset_0().rounded(px(10.)).bg(linear_gradient(
                            180.,
                            linear_color_stop(black().opacity(0.), 0.55),
                            linear_color_stop(black().opacity(0.75), 1.),
                        )))
                        .child(div().absolute().left(px(20.)).bottom(px(16.)).text_size(px(24.)).font_weight(FontWeight::BOLD).text_color(white()).child(a.name.clone())),
                )
                .child(
                    h_flex()
                        .items_start()
                        .gap_4()
                        .when(!a.born.is_empty(), |d| d.child(fact("Geboren", &a.born)))
                        .when(!a.origin.is_empty(), |d| d.child(fact("Aus", &a.origin))),
                )
                .when(!a.genre.is_empty(), |d| {
                    d.child(
                        v_flex()
                            .gap_1()
                            .child(div().text_size(px(11.)).text_color(color::text2()).child("Genre"))
                            .child(h_flex().child(div().px_2().py(px(2.)).rounded(px(5.)).bg(color::raised()).text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).child(a.genre.clone()))),
                    )
                })
                .when(!a.bio.is_empty(), |d| {
                    d.child(div().pt_1().text_size(px(15.)).font_weight(FontWeight::BOLD).child("Info"))
                        .child(div().id("artist-bio").max_h(px(260.)).overflow_y_scroll().text_size(px(13.)).line_height(px(19.)).child(a.bio.clone()))
                }),
        )
    });
}
