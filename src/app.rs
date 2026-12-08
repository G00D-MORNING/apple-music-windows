//! Main window, laid out like Apple Music (web / macOS): sidebar, content page, side panel,
//! floating player pill. Page contents live in `pages.rs`, the side panels in `panels.rs`.

use std::{cell::Cell, rc::Rc, sync::Arc, time::Duration};

use futures::StreamExt as _;

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::{tr, trf};
use crate::{
    api::{Api, Item, Kind, Track},
    images,
    library::{Library, Page},
    pages::SortKey,
    player::{Player, PlayerEvent},
    player_bar::{Panel, Panels, PlayerBar},
    settings::Settings,
    token,
    ui::{u, Tint, caption_buttons, color, h_flex, hex, icon, menu_item, rim_button, round_button, v_flex},
};

actions!(amr, [TogglePlay, NextTrack, PreviousTrack, VolumeUp, VolumeDown, FocusSearch, GoBack, FullPlayer]);

pub const CONTEXT: &str = "AppView";
pub const SIDEBAR_W: f32 = 260.;
/// Space the window buttons take at the top right.
const CAPTION_W: f32 = 138.;

/// Keyboard shortcuts: (action, label, default key); changeable in the settings.
pub const SHORTCUTS: &[(&str, &str, &str)] = &[
    ("TogglePlay", "Wiedergabe / Pause", "space"),
    ("NextTrack", "Nächster Titel#skip", "ctrl-right"),
    ("PreviousTrack", "Vorheriger Titel", "ctrl-left"),
    ("VolumeUp", "Lauter", "ctrl-up"),
    ("VolumeDown", "Leiser", "ctrl-down"),
    ("FocusSearch", "Suchen", "ctrl-f"),
    ("GoBack", "Zurück", "alt-left"),
    ("FullPlayer", "Vollbild-Player", "f11"),
];

fn binding(action: &str, key: &str) -> Option<KeyBinding> {
    // GPUI wants 'static keystrokes; a few bytes per (rare) shortcut change.
    let key: &'static str = Box::leak(key.to_string().into_boxed_str());
    // Space and arrows must not fire while typing in a text field.
    let typing = Some("AppView && !Input");
    Some(match action {
        "TogglePlay" => KeyBinding::new(key, TogglePlay, typing),
        "NextTrack" => KeyBinding::new(key, NextTrack, typing),
        "PreviousTrack" => KeyBinding::new(key, PreviousTrack, typing),
        "VolumeUp" => KeyBinding::new(key, VolumeUp, Some(CONTEXT)),
        "VolumeDown" => KeyBinding::new(key, VolumeDown, Some(CONTEXT)),
        "FocusSearch" => KeyBinding::new(key, FocusSearch, Some(CONTEXT)),
        "GoBack" => KeyBinding::new(key, GoBack, Some(CONTEXT)),
        "FullPlayer" => KeyBinding::new(key, FullPlayer, Some(CONTEXT)),
        _ => return None,
    })
}

/// Key of a shortcut: the user's choice, else the default.
pub fn shortcut_key(action: &str, keys: &[(String, String)]) -> String {
    keys.iter()
        .find(|(a, _)| a == action)
        .map(|(_, k)| k.clone())
        .or_else(|| SHORTCUTS.iter().find(|s| s.0 == action).map(|s| s.2.to_string()))
        .unwrap_or_default()
}

pub fn bind_keys(cx: &mut App, keys: &[(String, String)]) {
    cx.bind_keys(SHORTCUTS.iter().filter_map(|(a, _, _)| binding(a, &shortcut_key(a, keys))));
}

/// Move a shortcut to another key while running: the old key is switched off, the new one bound
/// (later bindings win).
pub fn rebind(cx: &mut App, action: &str, old: &str, new: &str) {
    let old: &'static str = Box::leak(old.to_string().into_boxed_str());
    cx.bind_keys([KeyBinding::new(old, NoAction, Some(CONTEXT))]);
    cx.bind_keys(binding(action, new));
}

/// Slide time of the side panel.
pub(crate) const PANEL_ANIM: Duration = Duration::from_millis(300);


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
    /// A category (search tile, Spotlight banner, curator).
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

    /// Library pages show their name centered in the toolbar, like the web player.
    fn toolbar_title(&self) -> Option<&'static str> {
        Some(match self {
            Route::Albums => tr("Alben"),
            Route::Artists => tr("Künstler"),
            Route::Songs => tr("Titel"),
            Route::MusicVideos => tr("Musikvideos"),
            Route::AllPlaylists => tr("Alle Playlists"),
            Route::RecentlyAdded => tr("Zuletzt hinzugefügt"),
            _ => return None,
        })
    }
}

pub struct AppView {
    pub(crate) library: Entity<Library>,
    pub(crate) player: Entity<Player>,
    pub(crate) panels: Entity<Panels>,
    bar: Entity<PlayerBar>,
    /// The full screen player is open; its controls are a second, larger player bar.
    pub(crate) full: bool,
    pub(crate) full_bar: Entity<PlayerBar>,
    /// Lyrics or Up Next beside the artwork in the full screen player.
    pub(crate) full_side: Option<Panel>,
    images: Entity<images::Images>,
    pub(crate) route: Route,
    history: Vec<Route>,
    pins_open: bool,
    pub(crate) search: Entity<InputState>,
    pub(crate) search_term: String,
    /// Search tr("Deine Mediathek") instead of Apple Music.
    pub(crate) search_library: bool,
    /// Column sort of list pages.
    pub(crate) sort: (SortKey, bool),
    /// Selected artist on the library's tr("Künstler") page.
    pub(crate) artist_sel: Option<String>,
    /// Bumped when a sidebar tab is clicked again: its page starts over (scroll, search).
    pub(crate) page_gen: usize,
    /// Bumped on every page change, restarting the fade-in.
    page_anim: usize,
    /// Side panel slide: bumped on open/close; the closing panel stays until it has slid out.
    panel_anim: usize,
    last_panel: Option<Panel>,
    closing: Option<Panel>,
    /// Bumped when the open panel switches between Lyrics and Up Next (content cross-fade).
    pub(crate) panel_swap: usize,
    /// The music video view is shown (opens by itself when a video starts).
    pub(crate) video_open: bool,
    /// Where the player view was last put (None = hidden).
    video_area: Rc<Cell<Option<Bounds<Pixels>>>>,
    /// The side panel's edge is being dragged.
    pub(crate) panel_drag: bool,
    /// The open page's animated cover (one at a time).
    pub(crate) motion: Option<Entity<crate::motion::MotionView>>,
    search_debounce: Option<Task<()>>,
    /// Track list of the open collection; recreated per page so each opens at the top.
    pub(crate) list: ListState,
    pub(crate) list_key: (String, usize),
    pub(crate) lyrics_scroll: ScrollHandle,
    /// The library song lists (Songs, Music Videos), for their scrollbar.
    pub(crate) songs_scroll: UniformListScrollHandle,
    /// Lyrics line shown as current, the glide to it (start offset, start time), and when the
    /// list was last scrolled by hand.
    pub(crate) lyrics_line: Option<usize>,
    pub(crate) lyrics_glide: Option<(Pixels, std::time::Instant)>,
    pub(crate) lyrics_scrolled: Option<std::time::Instant>,
    /// Interface language the views were last set up for (see `i18n`).
    lang: usize,
    /// What lists highlight; re-render only when it changes, not on every time tick.
    pub(crate) now: (Option<String>, bool),
    dev_token: Option<String>,
    /// Music user token and storefront the library is connected with.
    session: Option<(String, String)>,
    /// The sign-in page's moving cover wall (only while signed out).
    wall: Option<Entity<crate::wall::Wall>>,
    /// Signing in from the sign-in page: the window comes back to the front once Apple's is done.
    signing_in: bool,
    focus: FocusHandle,
    window: AnyWindowHandle,
}

impl AppView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let library = cx.new(|_| Library::new());
        let player = cx.new(|_| Player::new());
        let panels = cx.new(|_| Panels { open: None });
        let app = cx.entity().downgrade();
        let bar = cx.new(|cx| PlayerBar::new(player.clone(), panels.clone(), library.clone(), app.clone(), false, cx));
        let full_bar = cx.new(|cx| PlayerBar::new(player.clone(), panels.clone(), library.clone(), app, true, cx));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(tr("Suchen")));

        cx.observe(&library, |_, _, cx| cx.notify()).detach();
        cx.observe(&panels, |this, panels, cx| {
            let open = panels.read(cx).open;
            if open != this.last_panel && open.is_some() && this.last_panel.is_some() {
                this.panel_swap += 1;
                this.last_panel = open;
            } else if open != this.last_panel {
                this.panel_anim += 1;
                this.closing = if open.is_none() { this.last_panel } else { None };
                this.last_panel = open;
                if this.closing.is_some() {
                    let anim = this.panel_anim;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(PANEL_ANIM).await;
                        let _ = this.update(cx, |this, cx| {
                            if this.panel_anim == anim {
                                this.closing = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            }
            this.load_lyrics(cx);
            cx.notify();
        })
        .detach();
        cx.observe(&player, |this, player, cx| {
            let p = player.read(cx);
            // MusicKit has no login (any more): the remembered one is no good.
            if p.authorized == Some(false) && this.session.take().is_some() {
                let _ = std::fs::remove_file(token::data_dir().join("cache").join("session.json"));
            }
            let now = (p.current().map(|t| t.play_id().to_string()), p.is_playing());
            let queue_open = this.panels.read(cx).open == Some(Panel::Queue);
            if now != this.now || p.authorized == Some(false) || queue_open {
                let track_changed = now.0 != this.now.0;
                this.now = now;
                // A music video starting brings up its picture, like the Mac app.
                if track_changed {
                    this.video_open = p.current().is_some_and(|t| t.video);
                }
                if track_changed {
                    this.load_lyrics(cx);
                }
                cx.notify();
            } else if this.panels.read(cx).open == Some(Panel::Lyrics) || this.full {
                cx.notify(); // follow the lyrics line
            }
        })
        .detach();
        cx.subscribe(&player, |this, _, event, cx| match event {
            PlayerEvent::Connected { user_token, storefront } => {
                if std::mem::take(&mut this.signing_in) {
                    crate::shell::show();
                }
                // Remembered for the next start, which connects before MusicKit has loaded
                // (signing out deletes it with the rest of the cache).
                let session = (user_token.clone(), storefront.clone());
                if this.session.as_ref() != Some(&session) {
                    crate::api::cache_write("session", &session);
                    this.connect(session, cx);
                }
                cx.notify(); // the loading badge waits for MusicKit too
            }
            PlayerEvent::Debug(v) => {
                let s = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                let route = match s("route").as_str() {
                    "search" => Route::Search,
                    "collection" => Route::Collection(s("id")),
                    "category" => Route::Category { id: s("id"), name: s("name") },
                    "artist" => Route::Artist(s("id")),
                    "new" => Route::New,
                    "radio" => Route::Radio,
                    "albums" => Route::Albums,
                    "artists" => Route::Artists,
                    "songs" => Route::Songs,
                    _ => Route::Home,
                };
                this.navigate(route, cx);
                if v["dialog"] == "settings" || v["dialog"] == "equalizer" {
                    let (player, window, eq) = (this.player.clone(), this.window, v["dialog"] == "equalizer");
                    cx.defer(move |cx| {
                        let _ = window.update(cx, |_, window, cx| if eq { crate::dialogs::equalizer(player, window, cx) } else { crate::dialogs::settings(player, window, cx) });
                    });
                }
                if v["panel"] == "lyrics" {
                    this.panels.update(cx, |p, cx| {
                        p.open = Some(Panel::Lyrics);
                        cx.notify();
                    });
                }
                // Full screen player without making the window full screen (tests run windowed).
                if v["fullside"].is_string() {
                    this.full_side = match v["fullside"].as_str() { Some("queue") => Some(Panel::Queue), Some("lyrics") => Some(Panel::Lyrics), _ => None };
                }
                if v["full"].is_boolean() {
                    this.full = v["full"] == true;
                    this.load_lyrics(cx);
                }
                // AirPlay to {host, port} (a test receiver), or back to this PC with "off".
                if let Some(addr) = v["airplay"]["addr"].as_str().and_then(|a| a.parse().ok()) {
                    let device = crate::airplay::Device { name: s("name"), addr };
                    this.player.update(cx, |p, cx| p.airplay_to(Some(device), cx));
                } else if v["airplay"] == "off" {
                    this.player.update(cx, |p, cx| p.airplay_to(None, cx));
                }
                if v["panel"] == "queue" || v["panel"] == "none" {
                    let open = (v["panel"] == "queue").then_some(Panel::Queue);
                    this.panels.update(cx, |p, cx| {
                        p.open = open;
                        cx.notify();
                    });
                }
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
                if this.route != Route::Search {
                    this.navigate(Route::Search, cx);
                }
                this.search_debounce = Some(cx.spawn(async move |this, cx| {
                    // Wait for a typing pause so each keystroke doesn't fire a request.
                    cx.background_executor().timer(Duration::from_millis(220)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.search_term = term.clone();
                        this.load_search(cx);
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
                    this.dev_token = Some(token.clone());
                    // Signed in last time: the library loads while MusicKit is still starting
                    // (and before the web view, which takes a moment to create).
                    if let Some(session) = crate::api::cache_read::<(String, String)>("session") {
                        this.connect(session, cx);
                    }
                    this.player.update(cx, |p, cx| p.start_engine(&token, window, cx));
                }
                Err(err) => this.player.update(cx, |p, _| p.error = Some(format!("Token: {err:#}"))),
            })
        })
        .detach();

        // Other copies of the app and the notification area icon talk to this window.
        if let Some(mut commands) = crate::shell::attach(window) {
            cx.spawn(async move |this, cx| {
                while let Some(command) = commands.next().await {
                    if this.update(cx, |this, cx| this.on_shell(command, cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        crate::shell::taskbar_menu(Settings::load().taskbar_controls);

        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            library,
            player,
            panels,
            bar,
            full: false,
            full_bar,
            full_side: Some(Panel::Lyrics),
            images: cx.new(|_| images::Images::new()),
            route: Route::Home,
            history: Vec::new(),
            pins_open: true,
            search,
            search_term: String::new(),
            search_library: false,
            sort: (SortKey::Default, false),
            artist_sel: None,
            page_gen: 0,
            page_anim: 0,
            panel_anim: 0,
            last_panel: None,
            closing: None,
            panel_swap: 0,
            panel_drag: false,
            motion: None,
            video_open: false,
            video_area: Rc::default(),
            search_debounce: None,
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            list_key: (String::new(), 0),
            lyrics_scroll: ScrollHandle::new(),
            songs_scroll: UniformListScrollHandle::new(),
            lyrics_line: None,
            lyrics_glide: None,
            lyrics_scrolled: None,
            lang: crate::i18n::lang(),
            now: (None, false),
            dev_token: None,
            session: None,
            wall: None,
            signing_in: false,
            focus,
            window: window.window_handle(),
        };
        this.load_route(cx);
        this
    }

    /// Signed out: back to the sign-in screen with nothing of the account left on this PC.
    fn sign_out(&mut self, cx: &mut Context<Self>) {
        self.player.update(cx, |p, cx| p.logout(cx));
        crate::api::clear_user_cache();
        self.session = None;
        self.library.update(cx, |l, cx| {
            *l = Library::new();
            cx.notify();
        });
        self.panels.update(cx, |p, cx| {
            p.open = None;
            cx.notify();
        });
        self.history.clear();
        self.route = Route::Home;
        self.motion = None;
        self.video_open = false;
        self.search_term.clear();
        cx.notify();
    }

    fn on_shell(&mut self, command: crate::shell::Command, cx: &mut Context<Self>) {
        use crate::shell::Command;
        match command {
            Command::Show => crate::shell::show(),
            Command::Toggle => self.player.update(cx, |p, cx| p.toggle(cx)),
            Command::Next => self.player.update(cx, |p, cx| p.next(cx)),
            Command::Previous => self.player.update(cx, |p, cx| p.previous(cx)),
            // Nothing is drawn while hidden; animated covers stop decoding too.
            Command::Hidden => {
                self.motion = None;
                cx.notify();
            }
            Command::Quit => {
                crate::shell::remove_icon();
                cx.quit();
            }
        }
    }

    pub(crate) fn navigate(&mut self, route: Route, cx: &mut Context<Self>) {
        if route == self.route {
            return;
        }
        self.sort = (SortKey::Default, false);
        if route == Route::Search {
            // Like the Mac app: going to Search puts the cursor in the search field.
            let (search, window) = (self.search.clone(), self.window);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| search.update(cx, |s, cx| s.focus(window, cx)));
            });
        }
        // Going somewhere else tucks the video away (it keeps playing; the pill brings it back).
        self.video_open = false;
        self.history.push(std::mem::replace(&mut self.route, route));
        self.page_anim += 1;
        self.load_route(cx);
        cx.notify();
    }

    /// A sidebar tab clicked while open: back to its start (top of the page, empty search).
    fn reset_tab(&mut self, cx: &mut Context<Self>) {
        self.video_open = false;
        self.page_gen += 1;
        self.page_anim += 1;
        self.sort = (SortKey::Default, false);
        if self.route == Route::Search {
            self.search_term.clear();
            let (search, window) = (self.search.clone(), self.window);
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    search.update(cx, |s, cx| {
                        s.set_value("", window, cx);
                        s.focus(window, cx);
                    })
                });
            });
        }
        cx.notify();
    }

    /// Page key of the current search ("Apple Music" or tr("Deine Mediathek")).
    pub(crate) fn search_key(&self) -> String {
        format!("{}:{}", if self.search_library { "libsearch" } else { "search" }, self.search_term)
    }

    fn load_search(&mut self, cx: &mut Context<Self>) {
        if !self.search_term.is_empty() {
            let key = self.search_key();
            self.library.update(cx, |lib, cx| lib.load(&key, cx));
        }
    }

    /// Search for a term as if it was typed (history chips; setting the field's text by code
    /// doesn't fire its change event).
    pub(crate) fn search_for(&mut self, term: String, window: &mut Window, cx: &mut Context<Self>) {
        self.search.update(cx, |s, cx| s.set_value(term.clone(), window, cx));
        self.search_term = term.clone();
        if !term.is_empty() {
            self.library.update(cx, |lib, _| lib.record_search(&term));
        }
        self.load_search(cx);
        cx.notify();
    }

    /// "Try again" after a failed fetch.
    pub(crate) fn retry(&mut self, key: &str, cx: &mut Context<Self>) {
        self.library.update(cx, |lib, _| lib.retry(key));
        if key.contains("search:") || key.starts_with("libartist:") {
            let key = key.to_string();
            self.library.update(cx, |lib, cx| lib.load(&key, cx));
        } else {
            self.load_route(cx);
        }
        cx.notify();
    }

    fn back(&mut self, cx: &mut Context<Self>) {
        if let Some(route) = self.history.pop() {
            self.sort = (SortKey::Default, false);
            self.route = route;
            self.page_anim += 1;
            self.load_route(cx);
            cx.notify();
        }
    }

    /// Column header click: ascending, then descending, then back to the list's own order.
    pub(crate) fn cycle_sort(&mut self, key: SortKey, cx: &mut Context<Self>) {
        self.sort = match self.sort {
            (k, false) if k == key => (key, true),
            (k, true) if k == key => (SortKey::Default, false),
            _ => (key, false),
        };
        cx.notify();
    }

    /// Open or close the full screen player (the window goes full screen with it).
    pub(crate) fn set_full(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.full == on || (on && self.player.read(cx).current().is_none()) {
            return;
        }
        self.full = on;
        self.lyrics_glide = None;
        if window.is_fullscreen() != on {
            window.toggle_fullscreen();
        }
        self.load_lyrics(cx);
        cx.notify();
    }

    fn connect(&mut self, session: (String, String), cx: &mut Context<Self>) {
        let Some(dev) = self.dev_token.clone() else { return };
        let api = Api::new(cx.http_client(), dev, session.0.clone(), session.1.clone());
        self.session = Some(session);
        self.library.update(cx, |lib, cx| lib.connect(api, cx));
        self.load_route(cx);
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

    /// Open whatever a card shows: playlists/albums get their page, artists theirs, stations and
    /// songs play, categories open.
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
            Kind::Song => {
                let t = Track { id: item.id.clone(), catalog_id: item.catalog_id.clone(), title: item.name.clone(), artist: item.subtitle.clone(), artwork: item.artwork.clone(), ..Default::default() };
                self.player.update(cx, |p, cx| p.play(Arc::new(vec![t]), 0, cx));
            }
            Kind::Curator => self.navigate(Route::Category { id: item.id.clone(), name: item.name.clone() }, cx),
            Kind::Other => {}
        }
    }

    /// The current song's lyrics, when shown (and in the full screen player its album, for the
    /// animated cover).
    pub(crate) fn load_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.full
            && let Some(id) = self.player.read(cx).current().and_then(|t| t.catalog_id.clone())
        {
            self.library.update(cx, |lib, cx| lib.load(&format!("songalbum:{id}"), cx));
        }
        if self.panels.read(cx).open != Some(Panel::Lyrics) && !(self.full && self.full_side == Some(Panel::Lyrics)) {
            return;
        }
        // Songs Apple has no lyrics for don't ask (the button is off for them).
        let Some(id) = self.player.read(cx).current().filter(|t| t.lyrics).and_then(|t| t.catalog_id.clone()) else { return };
        self.library.update(cx, |lib, cx| lib.load(&format!("lyrics:{id}"), cx));
    }

    /// Window colors for the open page: Apple's own color of the artwork, like the web player.
    pub(crate) fn tint(&self, cx: &mut Context<Self>) -> Tint {
        match &self.route {
            Route::Collection(id) => {
                let color = self.library.read(cx).find(id).and_then(|i| i.bg_color.as_deref().and_then(hex));
                color.map(Tint::from_artwork).unwrap_or_else(Tint::neutral)
            }
            Route::Artist(id) => match self.library.read(cx).page(&format!("artist:{id}")).as_deref() {
                Some(Page::Artist(a)) => a.hero_color.as_deref().and_then(hex).map(Tint::from_artwork).unwrap_or_else(Tint::artist),
                _ => Tint::artist(),
            },
            _ => Tint::neutral(),
        }
    }

    // ── Sidebar ────────────────────────────────────────────────────────────────────────────

    fn nav_row(&self, id: impl Into<ElementId>, route: Route, leading: AnyElement, label: SharedString, indent: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        self.row(id, self.route == route, leading, label, indent)
            .on_click(cx.listener(move |this, _, _, cx| if this.route == route { this.reset_tab(cx) } else { this.navigate(route.clone(), cx) }))
    }

    /// A sidebar row (symbol or artwork, label) without its click action.
    fn row(&self, id: impl Into<ElementId>, selected: bool, leading: AnyElement, label: SharedString, indent: bool) -> Stateful<Div> {
        h_flex()
            .id(id)
            .flex_none()
            .h(u(31.))
            .px_2()
            .when(indent, |d| d.pl(u(20.)))
            .gap(u(9.))
            .rounded(u(7.))
            .text_size(u(13.))
            .text_color(color::text())
            .when(selected, |d| d.bg(color::selected()).font_weight(FontWeight::SEMIBOLD))
            .when(!selected, |d| d.hover(|s| s.bg(color::hover())))
            .child(div().w(u(20.)).flex().justify_center().child(leading))
            .child(div().flex_1().min_w_0().truncate().child(label))
    }

    fn nav(&self, id: &'static str, route: Route, symbol: &'static str, label: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        let leading = icon(symbol, 15.).text_color(color::accent()).into_any_element();
        self.nav_row(id, route, leading, label.into(), false, cx)
    }

    /// Pinned item: its artwork, like the web player's tr("Angepinnt").
    fn pin_row(&self, id: impl Into<ElementId>, item: &Item, cx: &mut Context<Self>) -> AnyElement {
        let art = item.artwork.as_deref().and_then(|a| images::image(a, 20, cx));
        let round = item.kind == Kind::Artist;
        let leading = div()
            .size(u(20.))
            .bg(color::hover())
            .map(|d| if round { d.rounded_full() } else { d.rounded(u(3.)) })
            .when_some(art, |d, a| d.child(crate::ui::art(a, if round { 10. } else { 3. })))
            .into_any_element();
        let route = match item.kind {
            Kind::Artist => Route::Artist(item.catalog_id.clone().unwrap_or_else(|| item.id.clone())),
            _ => Route::Collection(item.id.clone()),
        };
        let menu = self.item_menu(item, cx);
        if item.kind != Kind::Song {
            return self.nav_row(id, route, leading, item.name.clone().into(), true, cx).context_menu(menu).into_any_element();
        }
        // A pinned song has no page: clicking it plays it.
        let it = item.clone();
        self.row(id, false, leading, item.name.clone().into(), true).on_click(cx.listener(move |this, _, _, cx| this.open_item(&it, cx))).context_menu(menu).into_any_element()
    }

    /// Right-click menu of a sidebar playlist or pin: the same as its card's.
    fn item_menu(&self, item: &Item, cx: &mut Context<Self>) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (item, ctx) = (item.clone(), self.ctx_simple(cx));
        move |menu, window, cx| crate::pages::card_menu(menu, &item, &ctx, window, cx)
    }

    /// Right-click menu of Songs, Albums and Artists: the library's songs in that order.
    fn library_menu(&self, order: SortKey) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
        let (library, player) = (self.library.clone(), self.player.clone());
        move |menu, _, _| {
            // The songs may not be loaded yet (Songs never opened): fetched on click.
            let play = |shuffle: bool| {
                let (library, player) = (library.clone(), player.clone());
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                    let task = library.update(cx, |l, cx| l.library_songs(cx));
                    let player = player.clone();
                    cx.spawn(async move |cx| {
                        if let Some(songs) = task.await.filter(|s| !s.is_empty()) {
                            cx.update(|cx| {
                                player.update(cx, |p, cx| if shuffle { p.play_shuffled(songs, cx) } else { p.play(crate::pages::arrange(&songs, (order, false)), 0, cx) })
                            });
                        }
                    })
                    .detach();
                }
            };
            menu.item(menu_item(tr("Wiedergabe"), "play").on_click(play(false)))
                .item(menu_item(tr("Zufällige Wiedergabe"), "shuffle").on_click(play(true)))
        }
    }

    fn sidebar(&self, tint: Tint, cx: &mut Context<Self>) -> impl IntoElement {
        let section = |title: &'static str| {
            div().flex_none().pt(u(14.)).pb(u(4.)).px_2().text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text3()).child(title)
        };
        let lib = self.library.read(cx);
        let pins = lib.pins.clone();
        let favourites = lib.favourites().cloned();
        let playlists: Vec<Item> = lib.playlists.iter().filter(|p| !p.fixed).cloned().collect();
        let profile = lib.profile.clone();

        let mut pin_rows = Vec::new();
        if self.pins_open {
            for (i, item) in pins.iter().enumerate() {
                pin_rows.push(self.pin_row(("pin", i), item, cx));
            }
        }
        let mut playlist_rows = Vec::new();
        for (i, item) in playlists.iter().enumerate() {
            let leading = icon("music.note.list", 15.).text_color(color::accent()).into_any_element();
            let menu = self.item_menu(item, cx);
            playlist_rows.push(self.nav_row(("pl", i), Route::Collection(item.id.clone()), leading, item.name.clone().into(), false, cx).context_menu(menu));
        }
        let fav_row = favourites.map(|f| {
            let leading = icon("star", 15.).text_color(color::accent()).into_any_element();
            let menu = self.item_menu(&f, cx);
            self.nav_row("fav", Route::Collection(f.id.clone()), leading, f.name.clone().into(), false, cx).context_menu(menu)
        });
        let avatar = profile.artwork.as_deref().and_then(|a| images::image(a, 26, cx));

        v_flex()
            .w(u(SIDEBAR_W))
            .h_full()
            .flex_none()
            .bg(tint.sidebar)
            // The web player's hairline between sidebar and page.
            .border_r_1()
            .border_color(white().opacity(0.06))
            // Title bar strip with the Apple Music mark, draggable like the macOS toolbar.
            .child(
                h_flex()
                    .h(u(50.))
                    .flex_none()
                    .px(u(22.))
                    .window_control_area(WindowControlArea::Drag)
                    .child(crate::icons::wordmark().h(u(19.)).w(u(96.)).text_color(white())),
            )
            .child(
                v_flex()
                    .id("sidebar")
                    .flex_1()
                    // Without min_h_0 the list grows past the window and the whole sidebar shifts.
                    .min_h_0()
                    .px(u(14.))
                    .pb_3()
                    .gap(u(1.))
                    .overflow_y_scroll()
                    .child(self.nav("n-search", Route::Search, "magnifyingglass", tr("Suchen"), cx))
                    .child(self.nav("n-home", Route::Home, "house", tr("Startseite"), cx))
                    .child(self.nav("n-new", Route::New, "square.grid.2x2", tr("Neu"), cx))
                    .child(self.nav("n-radio", Route::Radio, "dot.radiowaves.left.and.right", tr("Radio"), cx))
                    .child(section(tr("Mediathek")))
                    .child(
                        h_flex()
                            .id("pins")
                            .relative()
                            .flex_none()
                            .h(u(31.))
                            .px_2()
                            .gap(u(9.))
                            .rounded(u(7.))
                            .text_size(u(13.))
                            .hover(|s| s.bg(color::hover()))
                            // Disclosure triangle left of the symbol, as on the web.
                            .child(div().absolute().left(u(-9.)).text_color(color::text3()).child(icon(if self.pins_open { "arrowtriangle.down.fill" } else { "arrowtriangle.right.fill" }, 7.)))
                            .child(div().w(u(20.)).flex().justify_center().child(icon("pin", 15.).text_color(color::accent())))
                            .child(div().flex_1().child(tr("Angepinnt")))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.pins_open = !this.pins_open;
                                cx.notify();
                            })),
                    )
                    .children(pin_rows)
                    .child(self.nav("n-recent", Route::RecentlyAdded, "clock", tr("Zuletzt hinzugefügt"), cx))
                    .child(self.nav("n-artists", Route::Artists, "music.mic", tr("Künstler"), cx).context_menu(self.library_menu(SortKey::Artist)))
                    .child(self.nav("n-albums", Route::Albums, "square.stack", tr("Alben"), cx).context_menu(self.library_menu(SortKey::Album)))
                    .child(self.nav("n-songs", Route::Songs, "music.note", tr("Titel"), cx).context_menu(self.library_menu(SortKey::Title)))
                    .child(self.nav("n-videos", Route::MusicVideos, "tv", tr("Musikvideos"), cx))
                    .child(self.nav("n-foryou", Route::MadeForYou, "person.crop.square", tr("Für dich zusammengestellt"), cx))
                    .child(
                        h_flex()
                            .group("pl-header")
                            .flex_none()
                            .pr_1()
                            .child(section(tr("Playlists")))
                            .child(div().flex_1())
                            .child(
                                div()
                                    .id("new-playlist")
                                    .mt_3()
                                    .size(u(22.))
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
                                        crate::dialogs::prompt(tr("Neue Playlist"), tr("Erstellen"), "", window, cx, move |name, cx| lib.update(cx, |l, cx| l.create_playlist(name, Vec::new(), cx)));
                                    })),
                            ),
                    )
                    .child(self.nav("n-all", Route::AllPlaylists, "square.grid.3x2", tr("Alle Playlists"), cx))
                    .children(fav_row)
                    .children(playlist_rows),
            )
            .child(self.profile_button(profile.name, avatar, cx))
    }

    /// Your name at the bottom of the sidebar; opens settings like the web player's menu.
    fn profile_button(&self, name: String, avatar: Option<ImageSource>, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.clone();
        let app = cx.entity().downgrade();
        div().flex_none().px(u(12.)).pb(u(8.)).child(
            gpui_kit::component::button::Button::new("profile")
                .ghost()
                .w_full()
                .h(u(42.))
                .justify_start()
                .child(
                    h_flex()
                        .w_full()
                        .gap_2()
                        .text_size(u(13.))
                        .child(div().size(u(26.)).rounded_full().bg(color::pressed()).when_some(avatar, |d, a| d.child(crate::ui::art(a, 13.))))
                        .child(div().truncate().text_color(color::text()).child(name)),
                )
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _, _| {
                    let (p1, p2) = (player.clone(), player.clone());
                    menu.item(PopupMenuItem::new(tr("Einstellungen …")).on_click(move |_, window, cx| crate::dialogs::settings(p1.clone(), window, cx)))
                        .item(PopupMenuItem::new(tr("Equalizer …")).on_click(move |_, window, cx| crate::dialogs::equalizer(p2.clone(), window, cx)))
                        .separator()
                        .item(PopupMenuItem::new(tr("Abmelden …")).on_click({
                            let app = app.clone();
                            move |_, window, cx| {
                                let app = app.clone();
                                crate::dialogs::confirm(tr("Abmelden?"), tr("Deine Mediathek wird von diesem PC entfernt. Du kannst dich jederzeit wieder anmelden.").into(), tr("Abmelden"), window, cx, move |cx| {
                                    let _ = app.update(cx, |app, cx| app.sign_out(cx));
                                });
                            }
                        }))
                }),
        )
    }

    /// The playing music video over the page: black backdrop, the player view moved on top of it.
    fn video_view(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let show = self.video_open && self.player.read(cx).current().is_some_and(|t| t.video);
        if !show {
            if self.video_area.take().is_some() {
                self.player.read(cx).set_video_area(None);
            }
            return None;
        }
        let (player, applied) = (self.player.clone(), self.video_area.clone());
        Some(
            div()
                .absolute()
                .inset_0()
                .right(u(self.panel_inset(cx)))
                .bg(black())
                .occlude()
                .child(
                    // Leaves the toolbar and the player pill free: the view covers what's under it.
                    div().absolute().top(u(56.)).bottom(u(96.)).left(u(24.)).right(u(24.)).child(
                        canvas(|_, _, _| {}, move |bounds, _, _, cx| {
                            if applied.get() != Some(bounds) {
                                applied.set(Some(bounds));
                                player.read(cx).set_video_area(Some(bounds));
                            }
                        })
                        .size_full(),
                    ),
                )
                .child(
                    rim_button("video-close", "chevron.down", 30., 13.)
                        .absolute()
                        .top(u(10.))
                        .left(u(56.))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.video_open = false;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }

    // ── Toolbar ────────────────────────────────────────────────────────────────────────────

    /// Search field and "Apple Music | Deine Mediathek" switch, centered in the toolbar.
    fn search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let player = self.player.clone();
        let segment = |id: &'static str, label: &'static str, library: bool| {
            let selected = self.search_library == library;
            div()
                .id(id)
                .h_full()
                .px_3()
                .flex()
                .items_center()
                .rounded_full()
                .text_size(u(12.))
                .font_weight(FontWeight::MEDIUM)
                .when(selected, |d| d.bg(white().opacity(0.12)))
                .when(!selected, |d| d.cursor_pointer().hover(|s| s.bg(color::hover())))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.search_library = library;
                    this.load_search(cx);
                    cx.notify();
                }))
        };
        h_flex()
            .absolute()
            .top(u(6.))
            .left_0()
            .right_0()
            .px(u(60.))
            .gap_3()
            .justify_center()
            .child(
                h_flex()
                    .id("search-field")
                    .w(relative(0.5))
                    .max_w(u(560.))
                    .h(u(34.))
                    .px_3()
                    .gap_2()
                    .rounded_full()
                    .border_1()
                    .border_color(white().opacity(0.16))
                    // Nearly solid, so it stays readable over the tiles scrolling under it.
                    .bg(hsla(0., 0., 0.14, 0.95))
                    .shadow_md()
                    // Not part of the draggable title bar; clicks go to the field.
                    .occlude()
                    .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                        player.read(cx).release_focus();
                        cx.stop_propagation();
                    })
                    .child(icon("magnifyingglass", 12.).text_color(color::text2()))
                    .child(div().flex_1().text_size(u(13.)).child(Input::new(&self.search).appearance(false).cleanable(true))),
            )
            .child(
                h_flex()
                    .id("search-scope")
                    .h(u(32.))
                    .p(u(3.))
                    .rounded_full()
                    .border_1()
                    .border_color(white().opacity(0.16))
                    .bg(hsla(0., 0., 0.14, 0.95))
                    .shadow_md()
                    .occlude()
                    .child(segment("scope-catalog", "Apple Music", false))
                    .child(segment("scope-library", tr("Deine Mediathek"), true)),
            )
    }

    /// Share and "…" at the top right of playlist, album and artist pages.
    fn page_actions(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lib = self.library.read(cx);
        let item = match &self.route {
            Route::Collection(id) => lib.find(id).cloned()?,
            Route::Artist(id) => {
                let name = match lib.page(&format!("artist:{id}")).as_deref() {
                    Some(Page::Artist(a)) => a.name.clone(),
                    _ => String::new(),
                };
                Item { id: id.clone(), kind: Kind::Artist, name, ..Default::default() }
            }
            _ => return None,
        };
        let link = lib.item_url(&item);
        let ctx = self.ctx_simple(cx);
        let it = item.clone();
        let more = crate::player_bar::more_button("page-more").dropdown_menu(move |menu, window, cx| {
            if it.kind != Kind::Artist {
                return crate::pages::collection_menu(menu, &it, &ctx, window, cx);
            }
            let station = Item { id: format!("ra.{}", it.id), kind: Kind::Station, name: trf("{} (Sender)", &it.name), ..Default::default() };
            let (player, lib, id) = (ctx.player.clone(), ctx.library.clone(), it.id.clone());
            let menu = menu
                .item(PopupMenuItem::new(tr("Sender erstellen")).on_click(move |_, _, cx| player.update(cx, |p, cx| p.play_station(station.clone(), cx))))
                .item(PopupMenuItem::new(tr("Favorit:in")).on_click(move |_, _, cx| lib.update(cx, |l, cx| l.favourite_item("artists", id.clone(), cx))));
            match ctx.library.read(cx).item_url(&it) {
                Some(url) => menu.separator().item(PopupMenuItem::new(tr("Link kopieren")).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone())))),
                None => menu,
            }
        });
        Some(
            h_flex()
                .id("page-actions")
                .h(u(36.))
                .px(u(1.))
                .rounded_full()
                .bg(black().opacity(0.22))
                .border_1()
                .border_color(white().opacity(0.1))
                .occlude()
                .when_some(link, |d, url| {
                    let title = item.name.clone();
                    d.child(round_button("share", "square.and.arrow.up", 30., 13.).on_click(move |_, window, _| crate::share::share(window, &title, &url)))
                })
                .child(more)
                .into_any_element(),
        )
    }

    /// Sort menu of library pages ("⇅ ⌄").
    fn sort_menu(&self, cx: &mut Context<Self>) -> AnyElement {
        let songs = self.route == Route::Songs;
        let current = self.sort;
        let app = cx.entity().downgrade();
        gpui_kit::component::button::Button::new("sort")
            .ghost()
            .h(u(28.))
            .rounded_full()
            .text_color(color::text())
            .child(h_flex().gap_1().child(icon("arrow.up.arrow.down", 12.)).child(icon("chevron.down", 9.)))
            .dropdown_menu(move |mut menu, _, _| {
                let mut keys = vec![(tr("Titel"), SortKey::Title), (tr("Künstler:in"), SortKey::Artist)];
                if songs {
                    keys.extend([(tr("Album"), SortKey::Album), (tr("Länge"), SortKey::Duration)]);
                }
                for (label, key) in keys {
                    let app = app.clone();
                    menu = menu.item(PopupMenuItem::new(label).checked(current.0 == key).on_click(move |_, _, cx| {
                        let _ = app.update(cx, |this, cx| {
                            this.sort = (key, this.sort.0 == key && !this.sort.1);
                            cx.notify();
                        });
                    }));
                }
                menu
            })
            .into_any_element()
    }

    fn toolbar(&self, panel_open: bool, cx: &mut Context<Self>) -> AnyElement {
        let can_go_back = !self.history.is_empty();
        let title = self.route.toolbar_title();
        let sortable = matches!(self.route, Route::Albums | Route::Songs | Route::AllPlaylists | Route::RecentlyAdded);
        let actions = self.page_actions(cx);
        // Like Steam's "signing in": says the library is still on its way (stars, playlists).
        let syncing = (self.library.read(cx).loading || self.player.read(cx).authorized.is_none()).then(|| {
            h_flex()
                .flex_none()
                .h(u(28.))
                .px_3()
                .gap_2()
                .rounded_full()
                .bg(black().opacity(0.3))
                .border_1()
                .border_color(white().opacity(0.1))
                .text_size(u(12.))
                .text_color(color::text2())
                .child(crate::ui::spinner(14.))
                .child(tr("Mediathek wird geladen …"))
                .with_animation("syncing", Animation::new(Duration::from_millis(300)).with_easing(ease_out_quint()), |d, t| d.opacity(t))
        });
        div()
            .absolute()
            .top_0()
            .left_0()
            .right(u(if panel_open { self.panel_inset(cx) } else { CAPTION_W }))
            .h(u(crate::pages::TOP))
            .child(
                h_flex()
                    .size_full()
                    .px_3()
                    .gap_2()
                    .window_control_area(WindowControlArea::Drag)
                    .when(can_go_back, |d| {
                        d.child(
                            round_button("back", "chevron.left", 30., 13.)
                                .bg(black().opacity(0.22))
                                .border_1()
                                .border_color(white().opacity(0.1))
                                // Takes its clicks itself instead of passing them to the title bar
                                // (which made double clicks maximize the window).
                                .occlude()
                                .on_click(cx.listener(|this, _, _, cx| this.back(cx))),
                        )
                    })
                    .child(div().flex_1())
                    .when(sortable, |d| d.child(div().occlude().child(self.sort_menu(cx))))
                    .children(actions)
                    .children(syncing),
            )
            .when_some(title, |d, t| {
                d.child(div().absolute().inset_0().flex().items_center().justify_center().text_size(u(13.)).font_weight(FontWeight::SEMIBOLD).child(t))
            })
            .when(self.route == Route::Search, |d| d.child(self.search_bar(cx)))
            .into_any_element()
    }

    /// Signed out: the whole window is a sign-in page in Apple's style. The sign-in itself is
    /// Apple's own page (MusicKit's popup); this app never sees the password.
    fn login(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if self.wall.is_none()
            && let Some(dev) = self.dev_token.clone()
        {
            self.wall = Some(cx.new(|cx| crate::wall::Wall::new(dev, cx)));
        }
        let wall = self.wall.clone();
        let player = self.player.read(cx);
        let (language, error) = (player.settings.language.clone(), player.error.clone().filter(|e| e.starts_with("authorize")));
        let ready = self.dev_token.is_some();
        div()
            .size_full()
            .relative()
            .bg(rgb(0x1c1c1e))
            .children(wall)
            // Apple Music's red glowing in from the top.
            .child(div().absolute().inset_0().bg(linear_gradient(180., linear_color_stop(rgb(0xfa2d48).opacity(0.22), 0.), linear_color_stop(rgb(0xfa2d48).opacity(0.), 0.6))))
            // The covers fade out towards the bottom and behind the text, so it stays readable.
            .child(div().absolute().inset_0().bg(linear_gradient(180., linear_color_stop(rgb(0x1c1c1e).opacity(0.), 0.55), linear_color_stop(rgb(0x1c1c1e).opacity(0.92), 1.))))
            .child(div().absolute().top_0().left_0().right_0().h(u(50.)).window_control_area(WindowControlArea::Drag))
            .child(
                v_flex()
                    .absolute()
                    .inset_0()
                    .items_center()
                    .justify_center()
                    .child(img("amr/app-icon.png").size(u(104.)).rounded(u(23.)).shadow_2xl())
                    .child(h_flex().pt(u(28.)).gap(u(6.)).child(icon("apple.logo", 30.)).child(div().font_family(crate::ui::DISPLAY_FONT).text_size(u(34.)).font_weight(FontWeight::BOLD).child("Music")))
                    .child(div().pt(u(14.)).font_family(crate::ui::DISPLAY_FONT).text_size(u(22.)).font_weight(FontWeight::BOLD).child(tr("Bei Apple Music anmelden")))
                    .child(
                        div()
                            .pt(u(8.))
                            .max_w(u(380.))
                            .text_center()
                            .text_size(u(14.))
                            .line_height(u(20.))
                            .text_color(color::text2())
                            .child(tr("Melde dich mit deinem Apple Account an, um deine Mediathek, deine Playlists und über 100 Millionen Titel zu hören.")),
                    )
                    .child(
                        h_flex()
                            .id("login")
                            .mt(u(28.))
                            .w(u(300.))
                            .h(u(44.))
                            .gap(u(8.))
                            .justify_center()
                            .rounded(u(12.))
                            .bg(white())
                            .text_color(black())
                            .text_size(u(15.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .when(ready, |d| d.cursor_pointer().hover(|s| s.bg(white().opacity(0.88))).active(|s| s.bg(white().opacity(0.75))))
                            .when(!ready, |d| d.opacity(0.5))
                            .child(icon("apple.logo", 16.))
                            .child(tr("Mit Apple Account anmelden"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.player.update(cx, |p, cx| {
                                    p.error = None;
                                    p.authorize();
                                    cx.notify();
                                });
                                this.signing_in = true;
                                // Apple's sign-in window becomes the app's as soon as it shows.
                                cx.spawn(async move |this, cx| {
                                    for _ in 0..1200 {
                                        cx.background_executor().timer(Duration::from_millis(150)).await;
                                        crate::shell::brand_popups();
                                        if this.update(cx, |this, cx| this.player.read(cx).authorized == Some(true)).unwrap_or(true) {
                                            break;
                                        }
                                    }
                                })
                                .detach();
                            })),
                    )
                    .when_some(error, |d, _| d.child(div().pt(u(12.)).text_size(u(12.)).text_color(rgb(0xff6961)).child(tr("Die Anmeldung wurde abgebrochen. Versuche es noch einmal."))))
                    .child(
                        div()
                            .pt(u(16.))
                            .max_w(u(340.))
                            .text_center()
                            .text_size(u(11.))
                            .line_height(u(15.))
                            .text_color(color::text3())
                            .child(tr("Die Anmeldung läuft direkt über Apple. Dein Passwort sieht und speichert diese App nie.")),
                    ),
            )
            .child(
                h_flex()
                    .absolute()
                    .bottom(u(28.))
                    .left_0()
                    .right_0()
                    .justify_center()
                    .gap(u(10.))
                    .text_size(u(12.))
                    .text_color(color::text2())
                    .child(tr("Sprache"))
                    .child(crate::dialogs::language_button(self.player.clone(), language)),
            )
            .child(caption_buttons(window))
            .into_any_element()
    }
}

impl Focusable for AppView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A new interface language: Apple's texts and our own strings follow.
        if self.lang != crate::i18n::lang() {
            self.lang = crate::i18n::lang();
            self.library.update(cx, |l, cx| l.set_language(cx));
            self.search.update(cx, |s, cx| s.set_placeholder(tr("Suchen"), window, cx));
            crate::shell::taskbar_menu(self.player.read(cx).settings.taskbar_controls);
        }
        let zoom = self.player.read(cx).settings.zoom;
        // The UI zoom: every design size is in rems.
        window.set_rem_size(px(16. * zoom));
        images::set_scale(window.scale_factor() * zoom, cx);
        self.images.update(cx, |i, _| i.next_frame());
        crate::motion::next_frame(cx);
        // Signed out: only the sign-in page, no sidebar or player.
        if self.player.read(cx).authorized == Some(false) {
            return image_cache(self.images.clone()).size_full().font_family(crate::ui::FONT).text_color(color::text()).child(self.login(window, cx));
        }
        self.wall = None;
        let root = h_flex()
            .id("app")
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &TogglePlay, _, cx| this.player.update(cx, |p, cx| p.toggle(cx))))
            .on_action(cx.listener(|this, _: &NextTrack, _, cx| this.player.update(cx, |p, cx| p.next(cx))))
            .on_action(cx.listener(|this, _: &PreviousTrack, _, cx| this.player.update(cx, |p, cx| p.previous(cx))))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.player.update(cx, |p, cx| p.set_volume(p.volume + 0.1, cx))))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.player.update(cx, |p, cx| p.set_volume(p.volume - 0.1, cx))))
            .on_action(cx.listener(|this, _: &GoBack, window, cx| {
                if this.full {
                    this.set_full(false, window, cx);
                } else {
                    this.back(cx);
                }
            }))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| {
                this.set_full(false, window, cx);
                this.navigate(Route::Search, cx);
                this.search.update(cx, |s, cx| s.focus(window, cx));
            }))
            .on_action(cx.listener(|this, _: &FullPlayer, window, cx| this.set_full(!this.full, window, cx)))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                if this.full && e.keystroke.key == "escape" {
                    this.set_full(false, window, cx);
                }
            }))
            // Clicking empty space gives keyboard focus back to the app (space = play/pause).
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.player.read(cx).release_focus();
                window.focus(&this.focus, cx);
            }))
            .size_full()
            .items_start()
            .font_family(crate::ui::FONT)
            .text_color(color::text());
        if self.full {
            return image_cache(self.images.clone()).size_full().child(root.child(self.full_player(window, cx)));
        }
        let tint = self.tint(cx);
        let panel = self.panels.read(cx).open;
        let content = self.page(tint, window, cx);
        let animate = self.player.read(cx).settings.animations;
        let panel_w = self.player.read(cx).settings.panel_width;
        let side = panel.or(self.closing).map(|p| self.panel(p, panel.is_none(), self.panel_anim, animate, window, cx));
        let video = self.video_view(cx);
        let toolbar = self.toolbar(panel.is_some(), cx);
        // Content scrolling under the toolbar fades out behind it (macOS's scroll edge), so the
        // back button never sits on top of rows. Artist heroes run up to the edge instead.
        let fade = (!matches!(self.route, Route::Artist(_))).then(|| {
            div().absolute().top_0().left_0().right_0().h(u(crate::pages::TOP)).bg(linear_gradient(
                180.,
                linear_color_stop(tint.main.opacity(0.97), 0.35),
                linear_color_stop(tint.main.opacity(0.), 1.),
            ))
        });
        // The side panel lies over the page: lists keep clear of it, shelves run on under it.
        let clear = matches!(self.route, Route::Collection(_) | Route::Songs | Route::MusicVideos | Route::Artists);
        let inset = self.panel_inset(cx);
        // New pages fade in instead of popping.
        let content = div().size_full().when(clear, |d| d.pr(u(inset))).child(content);
        let content = if animate {
            content
                .with_animation(("page", self.page_anim), Animation::new(Duration::from_millis(260)).with_easing(ease_out_quint()), |d, t| d.opacity(0.25 + 0.75 * t))
                .into_any_element()
        } else {
            content.into_any_element()
        };
        let root = root
            .child(self.sidebar(tint, cx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .bg(tint.main)
                    .flex()
                    // The toolbar belongs to the page column, so it never covers the side panel.
                    .child(div().relative().flex_1().min_w_0().h_full().child(content).children(fade).child(toolbar).children(video))
                    .children(side)
                    .child(caption_buttons(window))
                    .child(
                        h_flex().absolute().bottom(u(14.)).left_0().right(u(if panel.is_some() { panel_w } else { 0. })).justify_center().child(
                            div()
                                .id("pill")
                                .relative()
                                .w(u(800.))
                                .max_w(relative(0.94))
                                .h(u(58.))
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
            );
        // While the panel edge is dragged, follow the pointer anywhere in the window.
        let drag = self.panel_drag.then(|| {
            let this = cx.entity().downgrade();
            canvas(|_, _, _| {}, move |_, _, window, _| {
                let (mv, up) = (this.clone(), this.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                    if phase == DispatchPhase::Bubble {
                        let right = window.viewport_size().width;
                        let _ = mv.update(cx, |app, cx| {
                            app.player.update(cx, |p, cx| {
                                p.settings.panel_width = (f32::from(right - e.position.x) / p.settings.zoom).clamp(260., 560.);
                                cx.notify();
                            })
                        });
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Bubble {
                        let _ = up.update(cx, |app, cx| {
                            app.panel_drag = false;
                            app.player.read(cx).settings.save();
                            cx.notify();
                        });
                    }
                });
            })
            .absolute()
            .size_full()
        });
        // Images are held only while shown (see images::Images).
        image_cache(self.images.clone()).size_full().child(root.children(drag))
    }
}
