//! Small modal dialogs: text prompt (new/rename playlist), confirmation (delete), equalizer.

use std::rc::Rc;

use gpui_kit::component::{
    WindowExt as _,
    button::{Button, ButtonVariants as _},
    input::{Input, InputEvent, InputState},
};
use gpui_kit::*;
use gpui_kit::component::dialog::DialogEntrance;
use gpui_kit::prelude::FluentBuilder as _;

use crate::i18n::{tr};
use crate::{eq::EqView, player::Player, ui::{u, color, h_flex, v_flex}};

fn buttons(ok: &'static str, danger: bool, on_ok: Rc<dyn Fn(&mut Window, &mut App)>) -> impl IntoElement {
    h_flex()
        .justify_end()
        .gap_2()
        .child(Button::new("cancel").label(tr("Abbrechen")).on_click(|_, window, cx| window.close_dialog(cx)))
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
        dialog.centered().entrance(DialogEntrance::Fade)
            .title(title)
            .width(px(420.))
            .child(Input::new(&input))
            .footer(buttons(ok, false, submit.clone()))
    });
}

pub fn confirm(title: &'static str, message: String, ok: &'static str, window: &mut Window, cx: &mut App, on_ok: impl Fn(&mut App) + 'static) {
    let on_ok: Rc<dyn Fn(&mut Window, &mut App)> = Rc::new(move |_, cx| on_ok(cx));
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.centered().entrance(DialogEntrance::Fade)
            .title(title)
            .width(px(420.))
            .child(div().text_size(u(13.)).text_color(color::text2()).child(message.clone()))
            .footer(buttons(ok, true, on_ok.clone()))
    });
}

pub fn equalizer(player: Entity<Player>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| EqView::new(player, cx));
    window.open_dialog(cx, move |dialog, _, _| dialog.centered().entrance(DialogEntrance::Fade).title(tr("Equalizer")).width(px(560.)).child(v_flex().child(view.clone())));
}

/// Full text behind a tr("MEHR") link (playlist/album description).
pub fn text(title: String, subtitle: String, body: String, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, _| {
        dialog.centered().entrance(DialogEntrance::Fade).width(px(560.)).child(
            v_flex()
                .gap_1()
                .child(div().font_family(crate::ui::DISPLAY_FONT).text_size(u(22.)).font_weight(FontWeight::BOLD).child(title.clone()))
                .child(div().text_size(u(12.)).text_color(color::text2()).child(subtitle.clone()))
                .child(div().id("dialog-text").pt_3().max_h(u(420.)).overflow_y_scroll().text_size(u(13.)).line_height(u(19.)).child(crate::ui::rich(&body, false))),
        )
    });
}


/// The artist page's "i": photo and facts side by side, the biography under them.
pub fn artist_info(a: crate::library::ArtistPage, window: &mut Window, cx: &mut App) {
    window.open_dialog(cx, move |dialog, _, cx| {
        let photo = a.photo.as_deref().and_then(|u| crate::images::image(u, 220, cx));
        let fact = |label: &'static str, value: &str| {
            v_flex()
                .gap(u(2.))
                .child(div().text_size(u(11.)).text_color(color::text2()).child(label))
                .child(div().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(value.to_string()))
        };
        dialog.centered().entrance(DialogEntrance::Fade).width(px(680.)).child(
            v_flex()
                .gap(u(20.))
                .child(
                    h_flex()
                        .items_start()
                        .gap(u(24.))
                        .child(crate::shelves::artwork_box(220., 220., 12., photo))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(u(14.))
                                .child(div().font_family(crate::ui::DISPLAY_FONT).text_size(u(28.)).font_weight(FontWeight::BOLD).child(a.name.clone()))
                                .when(!a.born.is_empty(), |d| d.child(fact(tr("Geboren"), &a.born)))
                                .when(!a.origin.is_empty(), |d| d.child(fact(tr("Aus"), &a.origin)))
                                .when(!a.genre.is_empty(), |d| {
                                    d.child(
                                        v_flex().gap(u(6.)).child(div().text_size(u(11.)).text_color(color::text2()).child(tr("Genre"))).child(
                                            h_flex().child(div().px_2().py(u(2.)).rounded(u(5.)).bg(color::raised()).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).child(a.genre.clone())),
                                        ),
                                    )
                                }),
                        ),
                )
                .when(!a.bio.is_empty(), |d| {
                    d.child(
                        v_flex()
                            .gap(u(8.))
                            .child(div().text_size(u(15.)).font_weight(FontWeight::BOLD).child(tr("Info")))
                            .child(div().id("artist-bio").max_h(u(300.)).overflow_y_scroll().text_size(u(13.)).line_height(u(19.)).child(a.bio.clone())),
                    )
                }),
        )
    });
}

/// Languages the interface can show.
pub const LANGUAGES: &[(&str, &str)] = &[("system", "System"), ("de", "Deutsch"), ("en", "English"), ("es", "Español"), ("fr", "Français"), ("zh", "中文")];

/// How a language setting is shown: "System (Deutsch)", "English".
pub fn language_name(code: &str) -> String {
    let name = |c: &str| LANGUAGES.iter().find(|l| l.0 == c).map_or("English", |l| l.1);
    if code == "system" { format!("{} ({})", tr("System"), name(crate::i18n::system())) } else { name(code).to_string() }
}

/// Language picker (settings and sign-in screen); a pick applies at once.
pub fn language_button(player: Entity<Player>, current: String) -> AnyElement {
    use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
    Button::new("language").outline().label(language_name(&current)).dropdown_menu(move |mut menu, _, _| {
        for (code, _) in LANGUAGES {
            let player = player.clone();
            menu = menu.item(PopupMenuItem::new(language_name(code)).checked(current == *code).on_click(move |_, _, cx| {
                crate::i18n::set_language(code);
                player.update(cx, |p, cx| {
                    p.settings.language = code.to_string();
                    p.settings.save();
                    cx.notify();
                });
                cx.refresh_windows();
            }));
        }
        menu
    })
    .into_any_element()
}

/// Settings: language, size, animations, audio, shortcuts.
pub fn settings(player: Entity<Player>, window: &mut Window, cx: &mut App) {
    let view = cx.new(|cx| SettingsView { player, capturing: None, focus: cx.focus_handle() });
    window.open_dialog(cx, move |dialog, _, _| dialog.centered().entrance(DialogEntrance::Fade).title(tr("Einstellungen")).width(px(560.)).child(view.clone()));
}

pub struct SettingsView {
    player: Entity<Player>,
    /// Shortcut waiting for its new key.
    capturing: Option<&'static str>,
    focus: FocusHandle,
}

impl SettingsView {
    fn change(&self, cx: &mut Context<Self>, f: impl FnOnce(&mut crate::settings::Settings)) {
        self.player.update(cx, |p, cx| {
            f(&mut p.settings);
            p.settings.save();
            cx.notify();
        });
        // Size, language and animations affect every view.
        cx.refresh_windows();
    }
}

impl Render for SettingsView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        use gpui_kit::component::{
            menu::{DropdownMenu as _, PopupMenuItem},
            switch::Switch,
        };
        let s = self.player.read(cx).settings.clone();
        let this = cx.entity().downgrade();
        let row = |label: &'static str, control: AnyElement| {
            h_flex().py(u(9.)).gap_4().border_b_1().border_color(color::stroke()).child(div().flex_1().text_size(u(13.)).child(label)).child(control)
        };
        let section = |title: &'static str| div().pt(u(16.)).pb(u(2.)).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text2()).child(title);
        let set = |f: fn(&mut crate::settings::Settings, bool)| {
            let this = this.clone();
            move |on: &bool, _: &mut Window, cx: &mut App| {
                let on = *on;
                let _ = this.update(cx, |v, cx| v.change(cx, |s| f(s, on)));
            }
        };
        let language = language_button(self.player.clone(), s.language.clone());
        let zoom = {
            let this = this.clone();
            let current = s.zoom;
            Button::new("zoom").outline().label(format!("{:.0} %", current * 100.)).dropdown_menu(move |mut menu, _, _| {
                for z in [0.7f32, 0.8, 0.9, 1.0, 1.1, 1.25] {
                    let this = this.clone();
                    menu = menu.item(PopupMenuItem::new(format!("{:.0} %", z * 100.)).checked((current - z).abs() < 0.01).on_click(move |_, _, cx| {
                        let _ = this.update(cx, |v, cx| v.change(cx, |s| s.zoom = z));
                    }));
                }
                menu
            })
        };
        let quality_player = self.player.clone();
        let autoplay_player = self.player.clone();
        let eq_player = self.player.clone();
        let shortcuts: Vec<_> = crate::app::SHORTCUTS
            .iter()
            .map(|(action, label, _)| {
                let key = crate::app::shortcut_key(action, &s.keys);
                let waiting = self.capturing == Some(*action);
                let this = this.clone();
                row(
                    tr(label),
                    Button::new(*action)
                        .outline()
                        .label(if waiting { tr("Taste drücken …").to_string() } else { key })
                        .on_click(move |_, window, cx| {
                            let _ = this.update(cx, |v, cx| {
                                v.capturing = Some(*action);
                                window.focus(&v.focus, cx);
                                cx.notify();
                            });
                        })
                        .into_any_element(),
                )
            })
            .collect();
        v_flex()
            .track_focus(&self.focus)
            // A shortcut waiting for its key takes the next key press (Escape cancels).
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, _, cx| {
                let Some(action) = this.capturing.take() else { return };
                cx.stop_propagation();
                let k = &e.keystroke;
                if k.key != "escape" {
                    let m = &k.modifiers;
                    let key = format!(
                        "{}{}{}{}{}",
                        if m.control { "ctrl-" } else { "" },
                        if m.alt { "alt-" } else { "" },
                        if m.shift { "shift-" } else { "" },
                        if m.platform { "win-" } else { "" },
                        k.key
                    );
                    let old = crate::app::shortcut_key(action, &this.player.read(cx).settings.keys);
                    this.change(cx, |s| {
                        s.keys.retain(|(a, _)| a != action);
                        s.keys.push((action.to_string(), key.clone()));
                    });
                    crate::app::rebind(cx, action, &old, &key);
                }
                cx.notify();
            }))
            .child(
                div().id("settings-scroll").max_h(u(560.)).overflow_y_scroll().child(
                    v_flex()
                        .child(section(tr("Allgemein")))
                        .child(row(tr("Sprache"), language))
                        .child(row(tr("Darstellungsgröße"), zoom.into_any_element()))
                        .child(row(tr("Animationen"), Switch::new("animations").checked(s.animations).on_click(set(|s, on| s.animations = on)).into_any_element()))
                        .child(row(tr("Animierte Cover"), Switch::new("motion").checked(s.motion).on_click(set(|s, on| s.motion = on)).into_any_element()))
                        .child(section("Windows"))
                        .child(row(
                            tr("Steuerung im Taskleistenmenü"),
                            Switch::new("taskbar").checked(s.taskbar_controls).on_click({
                                let this = this.clone();
                                move |on: &bool, _, cx| {
                                    let on = *on;
                                    crate::shell::taskbar_menu(on);
                                    let _ = this.update(cx, |v, cx| v.change(cx, |s| s.taskbar_controls = on));
                                }
                            }).into_any_element(),
                        ))
                        .child(row(
                            tr("Beim Schließen im Hintergrund weiterspielen"),
                            Switch::new("background").checked(s.close_to_background).on_click({
                                let this = this.clone();
                                move |on: &bool, _, cx| {
                                    let on = *on;
                                    crate::shell::set_close_to_background(on);
                                    let _ = this.update(cx, |v, cx| v.change(cx, |s| s.close_to_background = on));
                                }
                            }).into_any_element(),
                        ))
                        .child(section(tr("Wiedergabe")))
                        .child(row(
                            tr("Hohe Audioqualität (256 kbit/s)"),
                            Switch::new("quality").checked(s.high_quality).on_click(move |on, _, cx| quality_player.update(cx, |p, cx| p.set_quality(*on, cx))).into_any_element(),
                        ))
                        .child(row(
                            tr("Autoplay"),
                            Switch::new("autoplay")
                                .checked(s.autoplay)
                                .on_click(move |on, _, cx| autoplay_player.update(cx, |p, cx| if p.settings.autoplay != *on { p.toggle_autoplay(cx) }))
                                .into_any_element(),
                        ))
                        .child(row(tr("Equalizer"), Button::new("eq").outline().label(tr("Öffnen …")).on_click(move |_, window, cx| equalizer(eq_player.clone(), window, cx)).into_any_element()))
                        .child(section(tr("Tastenkürzel")))
                        .children(shortcuts),
                ),
            )
    }
}
