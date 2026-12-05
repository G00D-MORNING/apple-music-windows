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
