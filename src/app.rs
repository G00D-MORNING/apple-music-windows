//! Main window, laid out like Apple Music for macOS: sidebar, content page, side panel, floating
//! player pill. Page contents live in `pages.rs`, the side panels in `panels.rs`.

use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    api::{Api, Item, Kind},
    images,
    library::{Library, Page},
    player::{Player, PlayerEvent},
    player_bar::{Panel, Panels, PlayerBar},
    token,
    ui::{Tint, caption_buttons, color, h_flex, hex, icon, round_button, v_flex},
};

actions!(amr, [TogglePlay, NextTrack, PreviousTrack, VolumeUp, VolumeDown, FocusSearch, GoBack]);

pub const CONTEXT: &str = "AppView";
const SIDEBAR_W: f32 = 240.;
pub const PANEL_W: f32 = 330.;

pub fn bind_keys(cx: &mut App) {
    // Not while typing in a text field (the search box handles its own keys).
    let ctx = Some("AppView && !Input");
    cx.bind_keys([
        KeyBinding::new("space", TogglePlay, ctx),
        KeyBinding::new("ctrl-right", NextTrack, ctx),
        KeyBinding::new("ctrl-left", PreviousTrack, ctx),
        KeyBinding::new("ctrl-up", VolumeUp, Some(CONTEXT)),
        KeyBinding::new("ctrl-down", VolumeDown, Some(CONTEXT)),
        KeyBinding::new("ctrl-f", FocusSearch, Some(CONTEXT)),
        KeyBinding::new("alt-left", GoBack, Some(CONTEXT)),
    ]);
}

#[derive(Clone, PartialEq)]
pub enum Route {
    Search,
    Home,
    New,
    Radio,
    RecentlyAdded,
    Artists,
    Albums,
    Songs,
    MusicVideos,
    MadeForYou,
    AllPlaylists,
    /// A playlist or album page.
    Collection(String),
    /// Catalog artist page.
    Artist(String),
    /// A "Browse Categories" tile from the search page.
    Category { id: String, name: String },
}

impl Route {
    /// Library page backing this route, if any.
    fn page_key(&self) -> Option<String> {
        Some(match self {
            Route::Home => "home".into(),
            Route::New => "new".into(),
            Route::Radio => "radio".into(),
            Route::MadeForYou => "foryou".into(),
            Route::Songs => "lib:songs".into(),
            Route::Albums => "lib:albums".into(),
            Route::Artists => "lib:artists".into(),
            Route::MusicVideos => "lib:videos".into(),
            Route::Artist(id) => format!("artist:{id}"),
            Route::Search => "categories".into(),
            Route::Category { id, .. } => format!("category:{id}"),
            _ => return None,
        })
    }
}

pub struct AppView {
    pub(crate) library: Entity<Library>,
    pub(crate) player: Entity<Player>,
    pub(crate) panels: Entity<Panels>,
    bar: Entity<PlayerBar>,
    pub(crate) route: Route,
    history: Vec<Route>,
    pins_open: bool,
    pub(crate) search: Entity<InputState>,
    pub(crate) search_term: String,
    /// "Find in Playlist" field and column sort of list pages.
    pub(crate) filter: Entity<InputState>,
    pub(crate) sort: (crate::pages::SortKey, bool),
    search_debounce: Option<Task<()>>,
    /// Track list of the open collection; recreated per page so each opens at the top.
    pub(crate) list: ListState,
    pub(crate) list_key: (String, usize),
    pub(crate) lyrics_scroll: ScrollHandle,
    /// What lists highlight; re-render only when it changes, not on every time tick.
    pub(crate) now: (Option<String>, bool),
    dev_token: Option<String>,
    focus: FocusHandle,
    window: AnyWindowHandle,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = cx.new(|_| Library::new());
        let player = cx.new(|_| Player::new());
        let panels = cx.new(|_| Panels { open: None });
        let app = cx.entity().downgrade();
        let bar = cx.new(|cx| PlayerBar::new(player.clone(), panels.clone(), library.clone(), app, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Künstler:innen, Titel, Texte und mehr"));
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder("Suchen"));
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();

        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        cx.observe(&panels, |this, _, cx| {
            this.load_lyrics(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&player, |this, player, cx| {
            let p = player.read(cx);
            let now = (p.current().map(|t| t.play_id().to_string()), p.is_playing());
            let queue_open = this.panels.read(cx).open == Some(Panel::Queue);
            if now != this.now || p.authorized == Some(false) || queue_open {
                let track_changed = now.0 != this.now.0;
                this.now = now;
                if track_changed {
                    this.load_lyrics(cx);
                }
                cx.notify();
            } else if this.panels.read(cx).open == Some(Panel::Lyrics) {
                cx.notify(); // follow the lyrics line
            }
        })
        .detach();
        cx.subscribe(&player, |this, _, event, cx| match event {
            PlayerEvent::Connected { user_token, storefront } => {
                let Some(dev) = this.dev_token.clone() else { return };
                let api = Api::new(cx.http_client(), dev, user_token.clone(), storefront.clone());
                this.library.update(cx, |lib, cx| lib.connect(api, cx));
                this.load_route(cx);
            }
            PlayerEvent::Debug(v) => {
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                let route = match s("route").as_str() {
                    "search" => Route::Search,
                    "collection" => Route::Collection(s("id")),
                    "category" => Route::Category { id: s("id"), name: s("name") },
                    "artist" => Route::Artist(s("id")),
                    _ => Route::Home,
                };
                this.navigate(route, cx);
                if v["term"].is_string() {
                    let (app, window, term) = (cx.entity(), this.window, s("term"));
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| app.update(cx, |app, cx| app.search_for(term, window, cx)));
                    });
                }
            }
        })
        .detach();
        cx.subscribe(&search, |this, input, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change | InputEvent::PressEnter { .. }) {
                let term = input.read(cx).value().trim().to_string();
                if matches!(event, InputEvent::PressEnter { .. }) && !term.is_empty() {
                    this.library.update(cx, |lib, _| lib.record_search(&term));
                }
                this.search_debounce = Some(cx.spawn(async move |this, cx| {
                    // Wait for a typing pause so each keystroke doesn't fire a request.
                    cx.background_executor().timer(Duration::from_millis(220)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.search_term = term.clone();
                        if !term.is_empty() {
                            this.library.update(cx, |lib, cx| lib.load(&format!("search:{term}"), cx));
                        }
                        cx.notify();
                    });
                }));
            }
        })
        .detach();

        let http = cx.http_client();
        cx.spawn_in(window, async move |this, cx| {
            let token = token::dev_token(http).await;
            this.update_in(cx, |this, window, cx| match token {
                Ok(token) => {
                    this.player.update(cx, |p, cx| p.start_engine(&token, window, cx));
                    this.dev_token = Some(token);
                }
                Err(err) => this.player.update(cx, |p, _| p.error = Some(format!("Token: {err:#}"))),
            })
        })
        .detach();

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            library,
            player,
            panels,
            bar,
            route: Route::Home,
            history: Vec::new(),
            pins_open: true,
            search,
            search_term: String::new(),
            filter,
            sort: (crate::pages::SortKey::Default, false),
            search_debounce: None,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            list_key: (String::new(), 0),
            lyrics_scroll: ScrollHandle::new(),
            now: (None, false),
            dev_token: None,
            focus,
            window: window.window_handle(),
        };
        this.load_route(cx);
        this
    }

    pub(crate) fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        if route == self.route {
            return;
        }
        self.reset_list_tools(cx);
        if route == Route::Search {
            // Like the Mac app: going to Search puts the cursor in the search field.
            let (search, window) = (self.search.clone(), self.window);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| search.update(cx, |s, cx| s.focus(window, cx)));
            });
        }
        self.history.push(std::mem::replace(&mut self.route, route));
        self.load_route(cx);
        cx.notify();
    }

    /// Search for a term as if it was typed (history chips; setting the field's text by code
    /// doesn't fire its change event).
    pub(crate) fn search_for(&mut self, term: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value(term.clone(), window, cx));
        self.search_term = term.clone();
        if !term.is_empty() {
            self.library.update(cx, |lib, cx| {
                lib.record_search(&term);
                lib.load(&format!("search:{term}"), cx);
            });
        }
        cx.notify();
    }

    /// "Try again" after a failed fetch.
    pub(crate) fn retry(&mut self, key: &str, cx: &mut Context<Self>) {
        self.library.update(cx, |lib, _| lib.retry(key));
        if key.starts_with("search:") {
            let key = key.to_string();
            self.library.update(cx, |lib, cx| lib.load(&key, cx));
        } else {
            self.load_route(cx);
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.pop() {
            self.reset_list_tools(cx);
            self.route = route;
            self.load_route(cx);
            cx.notify();
        }
    }

    /// Each page starts unfiltered and in its own order.
    fn reset_list_tools(&mut self, cx: &mut Context<Self>) {
        self.sort = (crate::pages::SortKey::Default, false);
        if self.filter.read(cx).value().is_empty() {
            return;
        }
        // Setting an input's text needs the window, which is busy while a click is handled.
        let (filter, window) = (self.filter.clone(), self.window);
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| filter.update(cx, |f, cx| f.set_value("", window, cx)));
        });
    }

    /// Column header click: ascending, then descending, then back to the list's own order.
    pub(crate) fn cycle_sort(&mut self, key: crate::pages::SortKey, cx: &mut Context<Self>) {
        use crate::pages::SortKey;
        self.sort = match self.sort {
            (k, false) if k == key => (key, true),
            (k, true) if k == key => (SortKey::Default, false),
            _ => (key, false),
        };
        cx.notify();
    }

    fn load_route(&mut self, cx: &mut Context<Self>) {
        let route = self.route.clone();
        self.library.update(cx, |lib, cx| match &route {
            Route::Collection(id) => lib.open(id, cx),
            r => {
                if let Some(key) = r.page_key() {
                    lib.load(&key, cx);
                }
            }
        });
    }

    /// Open whatever a card shows: playlists/albums get their page, artists theirs, stations play.
    pub(crate) fn open_item(&mut self, item: &Item, cx: &mut Context<Self>) {
        let from_search = (self.route == Route::Search && !self.search_term.is_empty()).then(|| self.search_term.clone());
        self.library.update(cx, |lib, _| {
            lib.remember(item);
            // What you open from search results becomes "Recently Searched".
            if let Some(term) = &from_search {
                lib.record_search(term);
                lib.record_item(item);
            }
        });
        match item.kind {
            Kind::Playlist | Kind::Album => self.navigate(Route::Collection(item.id.clone()), cx),
            Kind::Artist => {
                let id = item.catalog_id.clone().unwrap_or_else(|| item.id.clone());
                self.navigate(Route::Artist(id), cx)
            }
            Kind::Station => self.player.update(cx, |p, cx| p.play_station(item.clone(), cx)),
            _ => {}
        }
    }

    fn load_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.panels.read(cx).open != Some(Panel::Lyrics) {
            return;
        }
        let Some(id) = self.player.read(cx).current().and_then(|t| t.catalog_id.clone()) else { return };
        self.library.update(cx, |lib, cx| lib.load(&format!("lyrics:{id}"), cx));
    }

    /// Window colors for the open page (artwork color on album/playlist/artist pages).
    fn tint(&self, cx: &mut Context<Self>) -> Tint {
        let base = match &self.route {
            Route::Collection(id) => {
                let item = self.library.read(cx).find(id).cloned();
                item.and_then(|i| i.bg_color.as_deref().and_then(hex).or_else(|| images::tint(i.artwork.as_deref()?, cx)))
            }
            Route::Artist(id) => match self.library.read(cx).page(&format!("artist:{id}")).as_deref() {
                Some(Page::Artist(a)) => a.hero_color.as_deref().and_then(hex),
                _ => None,
            },
            _ => None,
        };
        base.map(Tint::from_artwork).unwrap_or_else(Tint::neutral)
    }

    // ── Sidebar ────────────────────────────────────────────────────────────────────────────

    fn nav_row(&self, id: impl Into<ElementId>, route: Route, leading: AnyElement, label: SharedString, indent: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let selected = self.route == route;
        h_flex()
            .id(id)
            .flex_none()
            .h(px(30.))
            .px_2()
            .when(indent, |d| d.pl(px(26.)))
            .gap_2()
            .rounded(px(7.))
            .text_size(px(13.))
            .text_color(color::text())
            .when(selected, |d| d.bg(color::selected()))
            .when(!selected, |d| d.hover(|s| s.bg(color::hover())))
            .child(div().w(px(22.)).flex().justify_center().child(leading))
            .child(div().flex_1().min_w_0().truncate().child(label))
            .on_click(cx.listener(move |this, _, _, cx| this.navigate(route.clone(), cx)))
    }

    fn nav(&self, id: &'static str, route: Route, symbol: &'static str, label: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let leading = icon(symbol, 15.).text_color(color::accent()).into_any_element();
        self.nav_row(id, route, leading, label.into(), false, cx)
    }

    fn item_row(&self, id: impl Into<ElementId>, item: &Item, indent: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let art = item.artwork.as_deref().and_then(|a| images::image(a, 20, cx));
        let leading = div()
            .size(px(20.))
            .overflow_hidden()
            .bg(color::hover())
            .map(|d| if item.kind == Kind::Artist { d.rounded_full() } else { d.rounded(px(3.)) })
            .when_some(art, |d, a| d.child(crate::ui::art(a, if item.kind == Kind::Artist { 10. } else { 3. })))
            .into_any_element();
        let route = match item.kind {
            Kind::Artist => Route::Artist(item.catalog_id.clone().unwrap_or_else(|| item.id.clone())),
            _ => Route::Collection(item.id.clone()),
        };
        self.nav_row(id, route, leading, item.name.clone().into(), indent, cx)
    }

    fn sidebar(&self, tint: Tint, cx: &mut Context<Self>) -> impl IntoElement {
        let section = |title: &'static str| {
            div().flex_none().pt_4().pb_1().px_2().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text3()).child(title)
        };
        let lib = self.library.read(cx);
        let pins = lib.pins.clone();
        let favourites = lib.favourites().cloned();
        let playlists: Vec<Item> = lib.playlists.iter().filter(|p| !p.fixed).cloned().collect();
        let profile = lib.profile.clone();

        let mut pin_rows = Vec::new();
        if self.pins_open {
            for (i, item) in pins.iter().enumerate() {
                pin_rows.push(self.item_row(("pin", i), item, true, cx));
            }
        }
        let mut playlist_rows = Vec::new();
        for (i, item) in playlists.iter().enumerate() {
            let (lib, player, it) = (self.library.clone(), self.player.clone(), item.clone());
            playlist_rows.push(self.item_row(("pl", i), item, false, cx).context_menu(move |menu, _, cx| {
                let tracks = lib.read(cx).tracks(&it.id);
                let (p1, p2, t1, t2) = (player.clone(), player.clone(), tracks.clone(), tracks);
                let menu = menu
                    .item(PopupMenuItem::new("Abspielen").disabled(t1.is_none()).on_click(move |_, _, cx| {
                        if let Some(t) = t1.clone() {
                            p1.update(cx, |p, cx| p.play(t, 0, cx));
                        }
                    }))
                    .item(PopupMenuItem::new("Zufällig").disabled(t2.is_none()).on_click(move |_, _, cx| {
                        if let Some(t) = t2.clone() {
                            p2.update(cx, |p, cx| p.play_shuffled(t, cx));
                        }
                    }));
                if it.can_edit {
                    crate::pages::playlist_edit_items(menu.separator(), &it, &lib)
                } else {
                    menu
                }
            }));
        }
        let fav_row = favourites.map(|f| {
            let leading = icon("star", 15.).text_color(color::accent()).into_any_element();
            self.nav_row("fav", Route::Collection(f.id.clone()), leading, f.name.clone().into(), false, cx)
        });
        let avatar = profile.artwork.as_deref().and_then(|a| images::image(a, 26, cx));

        v_flex()
            .w(px(SIDEBAR_W))
            .h_full()
            .flex_none()
            .bg(tint.sidebar)
            // Title bar strip with the Apple Music mark, draggable like the macOS toolbar.
            .child(
                h_flex()
                    .h(px(46.))
                    .flex_none()
                    .px_4()
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .child(crate::icons::wordmark().h(px(17.)).w(px(86.)).text_color(white())),
            )
            .child(
                v_flex()
                    .id("sidebar")
                    .flex_1()
                    // Without min_h_0 the list grows past the window and the whole sidebar shifts.
                    .min_h_0()
                    .px_3()
                    .pb_3()
                    .gap(px(1.))
                    .overflow_y_scroll()
                    .child(self.nav("n-search", Route::Search, "magnifyingglass", "Suchen", cx))
                    .child(self.nav("n-home", Route::Home, "house", "Home", cx))
                    .child(self.nav("n-new", Route::New, "square.grid.2x2", "Neu", cx))
                    .child(self.nav("n-radio", Route::Radio, "dot.radiowaves.left.and.right", "Radio", cx))
                    .child(section("Mediathek"))
                    .child(
                        h_flex()
                            .id("pins")
                            .flex_none()
                            .h(px(30.))
                            .px_2()
                            .gap_2()
                            .rounded(px(7.))
                            .text_size(px(13.))
                            .hover(|s| s.bg(color::hover()))
                            .child(div().w(px(22.)).flex().justify_center().child(icon("pin", 15.).text_color(color::accent())))
                            .child(div().flex_1().child("Pins"))
                            .child(icon(if self.pins_open { "chevron.down" } else { "chevron.right" }, 10.).text_color(color::text3()))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pins_open = !this.pins_open;
                                cx.notify();
                            })),
                    )
                    .children(pin_rows)
                    .child(self.nav("n-recent", Route::RecentlyAdded, "clock", "Zuletzt hinzugefügt", cx))
                    .child(self.nav("n-artists", Route::Artists, "music.mic", "Künstler:innen", cx))
                    .child(self.nav("n-albums", Route::Albums, "square.stack", "Alben", cx))
                    .child(self.nav("n-songs", Route::Songs, "music.note", "Titel", cx))
                    .child(self.nav("n-videos", Route::MusicVideos, "tv", "Musikvideos", cx))
                    .child(self.nav("n-foryou", Route::MadeForYou, "person.crop.square", "Für dich", cx))
                    .child(
                        h_flex()
                            .group("pl-header")
                            .flex_none()
                            .pr_1()
                            .child(section("Playlists"))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("new-playlist")
                                    .mt_3()
                                    .size(px(22.))
                                    .rounded_full()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .text_color(color::text2())
                                    .invisible()
                                    .group_hover("pl-header", |s| s.visible())
                                    .hover(|s| s.bg(color::hover()).text_color(color::text()))
                                    .child(icon("plus", 11.))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let lib = this.library.clone();
                                        crate::dialogs::prompt("Neue Playlist", "Erstellen", "", window, cx, move |name, cx| {
                                            lib.update(cx, |l, cx| l.create_playlist(name, Vec::new(), cx))
                                        });
                                    })),
                            ),
                    )
                    .child(self.nav("n-all", Route::AllPlaylists, "square.grid.3x2", "Alle Playlists", cx))
                    .children(fav_row)
                    .children(playlist_rows),
            )
            .child(
                h_flex()
                    .h(px(50.))
                    .flex_none()
                    .px_4()
                    .gap_2()
                    .text_size(px(13.))
                    .child(
                        div()
                            .size(px(26.))
                            .rounded_full()
                            .overflow_hidden()
                            .bg(color::pressed())
                            .when_some(avatar, |d, a| d.child(crate::ui::art(a, 13.))),
                    )
                    .child(div().truncate().text_color(color::text()).child(profile.name)),
            )
    }

    fn login(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_3()
            .child(crate::icons::wordmark().h(px(40.)).w(px(202.)).text_color(white()))
            .child(div().font_family(crate::ui::DISPLAY_FONT).text_2xl().font_weight(FontWeight::SEMIBOLD).child("Bei Apple Music anmelden"))
            .child(div().text_sm().text_color(color::text2()).child("Melde dich mit deiner Apple ID an, um deine Mediathek zu sehen."))
            .child(crate::pages::play_pill("login", "Anmelden", None).on_click(cx.listener(|this, _, _, cx| this.player.read(cx).authorize())))
    }
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let tint = self.tint(cx);
        let can_go_back = !self.history.is_empty();
        let panel = self.panels.read(cx).open;
        let content = if self.player.read(cx).authorized == Some(false) {
            self.login(cx).into_any_element()
        } else {
            self.page(tint, window, cx)
        };
        let side = panel.map(|p| self.panel(p, cx));

        h_flex()
            .id("app")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &TogglePlay, _, cx| this.player.update(cx, |p, cx| p.toggle(cx))))
            .on_action(cx.listener(|this, _: &NextTrack, _, cx| this.player.update(cx, |p, cx| p.next(cx))))
            .on_action(cx.listener(|this, _: &PreviousTrack, _, cx| this.player.update(cx, |p, cx| p.previous(cx))))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.player.update(cx, |p, cx| p.set_volume(p.volume + 0.1, cx))))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.player.update(cx, |p, cx| p.set_volume(p.volume - 0.1, cx))))
            .on_action(cx.listener(|this, _: &GoBack, _, cx| this.back(cx)))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.navigate(Route::Search, cx);
                this.search.update(cx, |s, cx| s.focus(window, cx));
            }))
            // Clicking empty space gives keyboard focus back to the app (space = play/pause).
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.player.read(cx).release_focus();
                window.focus(&this.focus, cx);
            }))
            .size_full()
            .items_start()
            .font_family(crate::ui::FONT)
            .text_color(color::text())
            .child(self.sidebar(tint, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .bg(tint.main)
                    .flex()
                    .child(div().relative().flex_1().min_w_0().h_full().child(content))
                    .children(side)
                    // Toolbar strip: draggable, back button on the left, window buttons on the right.
                    .child(
                        h_flex()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right(px(138.))
                            .h(px(46.))
                            .px_3()
                            .window_control_area(WindowControlArea::Drag)
                            .when(can_go_back, |d| {
                                d.child(
                                    round_button("back", "chevron.left", 30., 14.)
                                        .bg(white().opacity(0.1))
                                        .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                                )
                            })
                            .child(div().flex_1())
                            // "Find in Playlist" like the Mac toolbar, on list pages.
                            .when(matches!(self.route, Route::Collection(_) | Route::Songs | Route::MusicVideos), |d| {
                                d.child(
                                    h_flex()
                                        .w(px(220.))
                                        .h(px(30.))
                                        .px_2()
                                        .gap_1()
                                        .rounded_full()
                                        .bg(white().opacity(0.1))
                                        .border_1()
                                        .border_color(white().opacity(0.08))
                                        .on_mouse_down(MouseButton::Left, {
                                            let player = self.player.clone();
                                            move |_, _, cx| {
                                                player.read(cx).release_focus();
                                                cx.stop_propagation();
                                            }
                                        })
                                        .child(icon("magnifyingglass", 12.).text_color(color::text2()))
                                        .child(div().flex_1().text_size(px(12.)).child(Input::new(&self.filter).appearance(false).cleanable(true))),
                                )
                            }),
                    )
                    .child(caption_buttons(window))
                    .child(
                        h_flex().absolute().bottom(px(14.)).left_0().right(px(if panel.is_some() { PANEL_W } else { 0. })).justify_center().child(
                            div()
                                .id("pill")
                                .w(px(800.))
                                .max_w(relative(0.94))
                                .h(px(58.))
                                .rounded_full()
                                .bg(tint.pill)
                                .border_1()
                                .border_color(white().opacity(0.1))
                                .shadow_xl()
                                // The pill swallows clicks: nothing underneath reacts to them.
                                .occlude()
                                .on_click(|_, _, _| {})
                                .child(self.bar.clone()),
                        ),
                    ),
            )
    }
}
