//! Page contents: collections (playlist/album), shelf pages (Home, New, Radio, For You, Search),
//! artist pages, library lists. Rendering only; data comes from `Library`.

use std::sync::Arc;

use gpui_kit::component::input::Input;
use gpui_kit::component::menu::DropdownMenu as _;
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenu, PopupMenuItem};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::{
    api::{Item, Kind, Track},
    app::{AppView, Route},
    images,
    library::{ArtistPage, Library, Page, Shelf, ShelfStyle},
    player::Player,
    ui::{DISPLAY_FONT, Tint, art, color, fmt_time, fmt_total, h_flex, icon, round_button, v_flex},
};

const ROW_H: f32 = 54.;
/// Space kept free under lists for the floating player pill.
const BOTTOM: f32 = 120.;

/// Handles rows and cards need for clicks and context menus.
#[derive(Clone)]
pub struct Ctx {
    pub player: Entity<Player>,
    pub library: Entity<Library>,
    pub app: WeakEntity<AppView>,
    /// Editable library playlist being shown (enables "Remove from Playlist").
    pub playlist: Option<String>,
    pub sort: (SortKey, bool),
}

#[derive(Clone, Copy, PartialEq)]
pub enum SortKey {
    /// The collection's own order.
    Default,
    Title,
    Artist,
    Album,
    Duration,
}

/// The list as shown: filtered by the "Find" field, sorted by the clicked column.
pub fn arrange(tracks: &Arc<Vec<Track>>, filter: &str, (key, desc): (SortKey, bool)) -> Arc<Vec<Track>> {
    if filter.is_empty() && key == SortKey::Default {
        return tracks.clone();
    }
    let needle = filter.to_lowercase();
    let mut list: Vec<Track> = tracks
        .iter()
        .filter(|t| needle.is_empty() || [&t.title, &t.artist, &t.album].iter().any(|f| f.to_lowercase().contains(&needle)))
        .cloned()
        .collect();
    match key {
        SortKey::Default => {}
        SortKey::Title => list.sort_by_cached_key(|t| t.title.to_lowercase()),
        SortKey::Artist => list.sort_by_cached_key(|t| (t.artist.to_lowercase(), t.album.to_lowercase())),
        SortKey::Album => list.sort_by_cached_key(|t| (t.album.to_lowercase(), t.title.to_lowercase())),
        SortKey::Duration => list.sort_by_key(|t| t.duration_ms),
    }
    if desc {
        list.reverse();
    }
    Arc::new(list)
}

#[derive(Clone, Copy, PartialEq)]
pub enum RowMode {
    /// Cover, title + album, artist, time.
    Playlist,
    /// Track number, title, time.
    Album,
    /// Cover, title, artist, album, time (Songs page).
    Library,
}

impl AppView {
    fn ctx(&self, cx: &mut Context<Self>) -> Ctx {
        Ctx { player: self.player.clone(), library: self.library.clone(), app: cx.entity().downgrade(), playlist: None, sort: self.sort }
    }

    pub(crate) fn page(&mut self, tint: Tint, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let lib = self.library.read(cx);
        let page = |key: &str| lib.page(key);
        match self.route.clone() {
            Route::Collection(id) => self.collection(&id, tint, cx),
            Route::Artist(id) => match page(&format!("artist:{id}")).as_deref() {
                Some(Page::Artist(a)) => self.artist(a.clone(), tint, window, cx),
                _ => loading("Künstler:in"),
            },
            Route::AllPlaylists => {
                let items = lib.playlists.clone();
                self.grid_page("Alle Playlists", items, window, cx)
            }
            Route::RecentlyAdded => {
                let items = lib.recent.clone();
                self.grid_page("Zuletzt hinzugefügt", items, window, cx)
            }
            Route::Albums => match page("lib:albums").as_deref() {
                Some(Page::Items(items)) => self.grid_page("Alben", items.clone(), window, cx),
                _ => loading("Alben"),
            },
            Route::Artists => match page("lib:artists").as_deref() {
                Some(Page::Items(items)) => self.artist_list(items.clone(), cx),
                _ => loading("Künstler:innen"),
            },
            Route::Songs => match page("lib:songs").as_deref() {
                Some(Page::Tracks(t)) => self.song_list("Titel", Arc::new(t.clone()), cx),
                _ => loading("Titel"),
            },
            Route::MusicVideos => match page("lib:videos").as_deref() {
                Some(Page::Tracks(t)) => self.song_list("Musikvideos", Arc::new(t.clone()), cx),
                _ => loading("Musikvideos"),
            },
            Route::Search => self.search_page(window, cx),
            r => {
                let (title, key) = match r {
                    Route::Home => ("Home", "home"),
                    Route::New => ("Neu", "new"),
                    Route::Radio => ("Radio", "radio"),
                    _ => ("Für dich", "foryou"),
                };
                match page(key).as_deref() {
                    Some(Page::Shelves(s)) => self.shelves_page(Some(title), s.clone(), window, cx),
                    _ => loading(title),
                }
            }
        }
    }

    // ── Playlist / album ───────────────────────────────────────────────────────────────────

    fn collection(&mut self, id: &str, tint: Tint, cx: &mut Context<Self>) -> AnyElement {
        let Some(item) = self.library.read(cx).find(id).cloned() else { return loading("") };
        let filter = self.filter.read(cx).value().trim().to_string();
        let tracks = self.library.read(cx).tracks(id).map(|t| arrange(&t, &filter, self.sort));
        // Rows: header, tracks, bottom spacer (keeps the last song clear of the player).
        let count = tracks.as_ref().map_or(0, |t| t.len()) + 2;
        self.sync_list(id, count);
        let mut ctx = self.ctx(cx);
        ctx.playlist = (item.library && item.can_edit).then(|| item.id.clone());
        let header = Header {
            art: item.artwork.as_deref().and_then(|a| images::image(a, 270, cx)),
            item: item.clone(),
            tracks: tracks.clone(),
            tint,
        };
        let mode = if item.kind == Kind::Album { RowMode::Album } else { RowMode::Playlist };
        let now = self.now.0.clone();
        list(self.list.clone(), move |ix, _, cx| {
            if ix == 0 {
                return header.render(&ctx).into_any_element();
            }
            let Some(tracks) = tracks.as_ref() else {
                return div().px_10().py_4().text_color(color::text2()).child(if ix == 1 { "Lädt…" } else { "" }).into_any_element();
            };
            match tracks.get(ix - 1) {
                Some(track) => {
                    let playing = now.as_deref() == Some(track.play_id());
                    track_row(ix - 1, track, mode, playing, tracks.clone(), &ctx, cx).into_any_element()
                }
                None => div().h(px(BOTTOM)).into_any_element(),
            }
        })
        .size_full()
        .into_any_element()
    }

    pub(crate) fn sync_list(&mut self, key: &str, count: usize) {
        if self.list_key.0 != key {
            self.list = ListState::new(count, ListAlignment::Top, px(800.));
        } else if self.list_key.1 != count {
            self.list.reset(count);
        }
        self.list_key = (key.to_string(), count);
    }

    // ── Shelves (Home, New, Radio, For You, Search results) ────────────────────────────────

    fn shelves_page(&mut self, title: Option<&'static str>, shelves: Vec<Shelf>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(cx);
        let mut body = Vec::new();
        for (i, s) in shelves.iter().enumerate() {
            body.push(shelf(i, s, &ctx, window, cx).into_any_element());
        }
        v_flex()
            .id(SharedString::from(format!("shelves-{}", title.unwrap_or("search"))))
            .size_full()
            .overflow_y_scroll()
            .pt(px(if title.is_some() { 60. } else { 0. }))
            .pb(px(BOTTOM))
            .gap_8()
            .when_some(title, |d, t| d.child(page_title(t).px_10()))
            .children(body)
            .into_any_element()
    }

    fn grid_page(&mut self, title: &'static str, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        const CARD: f32 = 180.;
        const GAP: f32 = 24.;
        let ctx = self.ctx(cx);
        let width = f32::from(window.viewport_size().width) - 240. - 80.;
        let cols = ((width + GAP) / (CARD + GAP)).floor().max(1.) as usize;
        let rows = items.len().div_ceil(cols);
        let items = Arc::new(items);
        v_flex()
            .size_full()
            .pt(px(60.))
            .child(page_title(title).px_10().pb_6())
            .child(
                // Virtualized rows: only visible covers are laid out and downloaded.
                uniform_list(SharedString::from(title), rows + 1, move |range, _, cx| {
                    range
                        .map(|r| {
                            if r == rows {
                                return div().h(px(BOTTOM)).into_any_element();
                            }
                            h_flex()
                                .items_start()
                                .px_10()
                                .pb_6()
                                .gap(px(GAP))
                                .children(items.iter().skip(r * cols).take(cols).enumerate().map(|(i, item)| {
                                    card(r * cols + i, item, CARD, &ctx, cx).into_any_element()
                                }))
                                .into_any_element()
                        })
                        .collect()
                })
                .flex_1(),
            )
            .into_any_element()
    }

    fn song_list(&mut self, title: &'static str, tracks: Arc<Vec<Track>>, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(cx);
        let filter = self.filter.read(cx).value().trim().to_string();
        let tracks = arrange(&tracks, &filter, self.sort);
        let now = self.now.0.clone();
        let count = tracks.len();
        v_flex()
            .size_full()
            .pt(px(60.))
            .child(
                h_flex()
                    .px_10()
                    .pb_4()
                    .gap_4()
                    .child(page_title(title))
                    .child(div().text_size(px(13.)).text_color(color::text3()).child(format!("{count} Titel")))
                    .child(div().flex_1())
                    .child(header_buttons("list", tracks.clone(), &ctx)),
            )
            .child(column_header(RowMode::Library, &ctx))
            .child(
                uniform_list(SharedString::from(title), count + 1, move |range, _, cx| {
                    range
                        .map(|i| match tracks.get(i) {
                            Some(t) => {
                                let playing = now.as_deref() == Some(t.play_id());
                                track_row(i, t, RowMode::Library, playing, tracks.clone(), &ctx, cx).into_any_element()
                            }
                            None => div().h(px(BOTTOM)).into_any_element(),
                        })
                        .collect()
                })
                .flex_1(),
            )
            .into_any_element()
    }

    fn artist_list(&mut self, artists: Vec<Item>, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(cx);
        let artists = Arc::new(artists);
        let count = artists.len();
        v_flex()
            .size_full()
            .pt(px(60.))
            .child(page_title("Künstler:innen").px_10().pb_4())
            .child(
                uniform_list("artists", count + 1, move |range, _, cx| {
                    range
                        .map(|i| {
                            let Some(a) = artists.get(i) else { return div().h(px(BOTTOM)).into_any_element() };
                            let art = a.artwork.as_deref().and_then(|u| images::image(u, 40, cx));
                            let (app, item) = (ctx.app.clone(), a.clone());
                            div()
                                .px_8()
                                .child(
                                    h_flex()
                                        .id(("artist", i))
                                        .h(px(52.))
                                        .px_2()
                                        .gap_3()
                                        .rounded(px(8.))
                                        .hover(|s| s.bg(color::hover()))
                                        .child(
                                            div()
                                                .size(px(40.))
                                                .rounded_full()
                                                .overflow_hidden()
                                                .bg(color::hover())
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_color(color::text3())
                                                .map(|d| match art {
                                                    Some(a) => d.child(crate::ui::art(a, 20.)),
                                                    None => d.child(icon("music.mic", 16.)),
                                                }),
                                        )
                                        .child(div().text_size(px(14.)).child(a.name.clone()))
                                        .on_click(move |_, _, cx| {
                                            let _ = app.update(cx, |app, cx| app.open_item(&item, cx));
                                        }),
                                )
                                .into_any_element()
                        })
                        .collect()
                })
                .flex_1(),
            )
            .into_any_element()
    }

    fn search_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let term = self.search_term.clone();
        let results = (!term.is_empty())
            .then(|| self.library.read(cx).page(&format!("search:{term}")))
            .flatten();
        let body = match results.as_deref() {
            Some(Page::Shelves(s)) if !s.is_empty() => self.shelves_page(None, s.clone(), window, cx),
            Some(Page::Shelves(_)) => hint(&format!("Keine Ergebnisse für „{term}“")),
            _ if term.is_empty() => hint("Suche in Apple Music und deiner Mediathek."),
            _ => hint("Suche …"),
        };
        v_flex()
            .size_full()
            .pt(px(60.))
            .child(page_title("Suchen").px_10())
            .child(
                div().px_10().pt_4().pb_6().child(
                    div()
                        .max_w(px(560.))
                        .h(px(40.))
                        .px_3()
                        .flex()
                        .items_center()
                        .gap_2()
                        .rounded(px(10.))
                        .bg(white().opacity(0.08))
                        .border_1()
                        .border_color(color::stroke())
                        // Keep the window's "click empty space = focus the app" from stealing focus.
                        .on_mouse_down(MouseButton::Left, {
                            let player = self.player.clone();
                            move |_, _, cx| {
                                player.read(cx).release_focus();
                                cx.stop_propagation();
                            }
                        })
                        .child(icon("magnifyingglass", 14.).text_color(color::text2()))
                        .child(div().flex_1().child(Input::new(&self.search).appearance(false).cleanable(true))),
                ),
            )
            .child(div().flex_1().min_h_0().child(body))
            .into_any_element()
    }

    // ── Artist page (Apple's new design: hero, name, play, latest release, top songs) ──────

    fn artist(&mut self, a: ArtistPage, tint: Tint, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(cx);
        let width = (f32::from(window.viewport_size().width) - 240.).max(400.);
        let hero_h = 420.;
        let hero = a.hero.as_deref().and_then(|u| images::image_wh(u, width as u32, hero_h as u32, cx));
        // The name logo is a transparent PNG; as JPG it would get a white box.
        let logo = a.logo.as_deref().and_then(|u| images::image_wh(&u.replace("{f}", "png"), 600, 200, cx));
        let top = Arc::new(a.top_songs.clone());
        let now = self.now.0.clone();
        let mut shelves = Vec::new();
        for (i, s) in a.shelves.iter().enumerate() {
            shelves.push(shelf(100 + i, s, &ctx, window, cx).into_any_element());
        }
        let latest = a.latest.clone().map(|item| {
            let art_src = item.artwork.as_deref().and_then(|u| images::image(u, 96, cx));
            let (app, it) = (ctx.app.clone(), item.clone());
            h_flex()
                .id("latest")
                .w(px(340.))
                .flex_none()
                .p_3()
                .gap_3()
                .rounded(px(14.))
                .bg(white().opacity(0.08))
                .hover(|s| s.bg(white().opacity(0.12)))
                .cursor_pointer()
                .child(div().size(px(96.)).flex_none().rounded(px(6.)).overflow_hidden().bg(color::hover()).when_some(art_src, |d, a| d.child(art(a, 6.))))
                .child(
                    v_flex()
                        .min_w_0()
                        .gap_1()
                        .child(div().text_size(px(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text2()).child("NEUESTE VERÖFFENTLICHUNG"))
                        .child(div().text_size(px(14.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(item.name.clone()))
                        .child(div().text_size(px(12.)).text_color(color::text2()).child(item.subtitle.clone())),
                )
                .on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.open_item(&it, cx));
                })
        });
        let top_rows: Vec<AnyElement> = top
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, t)| compact_song(i, t, now.as_deref() == Some(t.play_id()), top.clone(), &ctx, cx).into_any_element())
            .collect();
        let (p1, p2, t1, t2) = (ctx.player.clone(), ctx.player.clone(), top.clone(), top.clone());

        v_flex()
            .id(SharedString::from(format!("artist-{}", a.name)))
            .size_full()
            .overflow_y_scroll()
            .pb(px(BOTTOM))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(px(hero_h))
                    .overflow_hidden()
                    .when_some(hero, |d, h| d.child(img(h).size_full().object_fit(ObjectFit::Cover)))
                    // Fade the photo into the page color, like Apple's hero.
                    .child(div().absolute().inset_0().bg(linear_gradient(
                        180.,
                        linear_color_stop(tint.main.opacity(0.0), 0.45),
                        linear_color_stop(tint.main, 1.0),
                    )))
                    .child(
                        v_flex()
                            .absolute()
                            .left(px(40.))
                            .bottom(px(28.))
                            .gap_4()
                            .child(match logo {
                                Some(l) => img(l).h(px(96.)).max_w(px(460.)).object_fit(ObjectFit::Contain).into_any_element(),
                                None => div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(56.))
                                    .line_height(px(60.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(a.name.clone())
                                    .into_any_element(),
                            })
                            .child(
                                h_flex()
                                    .gap_3()
                                    .child(
                                        div()
                                            .id("artist-play")
                                            .size(px(50.))
                                            .rounded_full()
                                            .bg(white())
                                            .text_color(black())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .child(icon("play.fill", 20.))
                                            .on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play(t1.clone(), 0, cx))),
                                    )
                                    .child(
                                        round_button("artist-shuffle", "shuffle", 40., 15.)
                                            .bg(white().opacity(0.16))
                                            .on_click(move |_, _, cx| p2.update(cx, |p, cx| p.play_shuffled(t2.clone(), cx))),
                                    ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_start()
                    .px_10()
                    .pt_4()
                    .gap_8()
                    .children(latest)
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(shelf_title("Top-Titel"))
                            .child(div().flex().flex_wrap().children(top_rows)),
                    ),
            )
            .child(v_flex().pt_8().gap_8().children(shelves))
            .when(!a.bio.is_empty(), |d| {
                d.child(
                    v_flex()
                        .px_10()
                        .pt_8()
                        .gap_2()
                        .child(shelf_title(&format!("Über {}", a.name)))
                        .child(div().max_w(px(760.)).text_size(px(13.)).line_height(px(20.)).text_color(color::text2()).line_clamp(6).child(a.bio.clone())),
                )
            })
            .into_any_element()
    }
}

// ── Building blocks ────────────────────────────────────────────────────────────────────────

fn loading(title: &str) -> AnyElement {
    v_flex()
        .size_full()
        .pt(px(60.))
        .px_10()
        .gap_3()
        .when(!title.is_empty(), |d| d.child(page_title_owned(title.to_string())))
        .child(div().text_color(color::text3()).child("Lädt …"))
        .into_any_element()
}

fn hint(text: &str) -> AnyElement {
    div().px_10().text_size(px(14.)).text_color(color::text3()).child(text.to_string()).into_any_element()
}

fn page_title(text: &'static str) -> Div {
    page_title_owned(text.to_string())
}

fn page_title_owned(text: String) -> Div {
    div().font_family(DISPLAY_FONT).text_size(px(30.)).font_weight(FontWeight::BOLD).text_color(color::text()).child(text)
}

fn shelf_title(text: &str) -> Div {
    div()
        .pb_3()
        .font_family(DISPLAY_FONT)
        .text_size(px(20.))
        .font_weight(FontWeight::BOLD)
        .text_color(color::text())
        .child(text.to_string())
}

/// White play pill with black label, as in Apple Music.
pub fn play_pill(id: &'static str, label: &'static str, symbol: Option<&'static str>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(px(36.))
        .px_6()
        .gap_2()
        .justify_center()
        .rounded_full()
        .bg(white())
        .text_color(black())
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .active(|s| s.opacity(0.78))
        .when_some(symbol, |d, s| d.child(icon(s, 14.)))
        .child(label)
}

fn header_buttons(id: &'static str, tracks: Arc<Vec<Track>>, ctx: &Ctx) -> impl IntoElement {
    let (p1, p2, t1, t2) = (ctx.player.clone(), ctx.player.clone(), tracks.clone(), tracks);
    h_flex()
        .gap_3()
        .child(
            round_button(SharedString::from(format!("{id}-shuffle")), "shuffle", 36., 14.)
                .bg(white().opacity(0.14))
                .on_click(move |_, _, cx| p2.update(cx, |p, cx| p.play_shuffled(t2.clone(), cx))),
        )
        .child(
            play_pill("play-all", "Abspielen", Some("play.fill"))
                .w(px(130.))
                .on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play(t1.clone(), 0, cx))),
        )
}

struct Header {
    item: Item,
    tracks: Option<Arc<Vec<Track>>>,
    art: Option<ImageSource>,
    tint: Tint,
}

impl Header {
    fn render(&self, ctx: &Ctx) -> impl IntoElement {
        let count = self.tracks.as_ref().map_or(0, |t| t.len());
        let total: u64 = self.tracks.as_ref().map_or(0, |t| t.iter().map(|t| t.duration_ms).sum());
        let tracks = self.tracks.clone().unwrap_or_default();
        let kind = if self.item.kind == Kind::Album { "Album" } else { "Playlist" };
        let item = self.item.clone();
        let library = ctx.library.clone();
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .gap_8()
                    .px_10()
                    .pt(px(58.))
                    .pb_8()
                    .child(
                        div()
                            .size(px(270.))
                            .flex_none()
                            .rounded(px(8.))
                            .overflow_hidden()
                            .bg(color::hover())
                            .shadow_2xl()
                            .when_some(self.art.clone(), |d, a| d.child(art(a, 8.))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap_1()
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(30.))
                                    .line_height(px(36.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(self.item.name.clone()),
                            )
                            .child(
                                div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(px(22.))
                                    .line_height(px(28.))
                                    .text_color(self.tint.subtitle)
                                    .child(if self.item.subtitle.is_empty() { kind.to_string() } else { self.item.subtitle.clone() }),
                            )
                            .when(!self.item.description.is_empty(), |d| {
                                d.child(div().pt_2().text_size(px(12.)).text_color(color::text2()).line_clamp(2).child(self.item.description.clone()))
                            })
                            .child(div().pt_1().text_size(px(12.)).text_color(color::text3()).child(format!("{count} Titel · {}", fmt_total(total))))
                            .child(
                                h_flex().pt_5().gap_3().child(header_buttons("hdr", Arc::new(tracks.to_vec()), ctx)).child(
                                    crate::player_bar::more_button("hdr-more").bg(white().opacity(0.14)).size(px(36.)).dropdown_menu(move |menu, _, _| {
                                        collection_menu(menu, &item, &library)
                                    }),
                                ),
                            ),
                    ),
            )
            .child(column_header(if self.item.kind == Kind::Album { RowMode::Album } else { RowMode::Playlist }, ctx))
    }
}

fn columns(mode: RowMode, song: impl IntoElement, artist: impl IntoElement, album: impl IntoElement, time: impl IntoElement) -> Vec<Div> {
    let mut cols = vec![div().flex_1().min_w_0().child(song)];
    if mode != RowMode::Album {
        cols.push(div().w(relative(0.28)).flex_none().pl_4().truncate().child(artist));
    }
    if mode == RowMode::Library {
        cols.push(div().w(relative(0.24)).flex_none().pl_4().truncate().child(album));
    }
    cols.push(div().w(px(64.)).flex_none().text_right().pr_2().child(time));
    cols
}

/// Clickable column titles: click sorts by that column, again reverses, a third time restores.
fn column_header(mode: RowMode, ctx: &Ctx) -> impl IntoElement {
    let label = |text: &'static str, key: SortKey| {
        let (active, desc) = (ctx.sort.0 == key, ctx.sort.1);
        let app = ctx.app.clone();
        h_flex()
            .id(text)
            .gap_1()
            .cursor_pointer()
            .hover(|s| s.text_color(color::text()))
            .when(active, |d| d.text_color(color::text()).child(text).child(div().text_size(px(9.)).child(if desc { "▼" } else { "▲" })))
            .when(!active, |d| d.child(text))
            .on_click(move |_, _, cx| {
                let _ = app.update(cx, |app, cx| app.cycle_sort(key, cx));
            })
    };
    let cols = columns(mode, label("Titel", SortKey::Title), label("Künstler:in", SortKey::Artist), label("Album", SortKey::Album), label("Dauer", SortKey::Duration));
    div().w_full().px_8().child(
        h_flex()
            .w_full()
            .h(px(30.))
            .px_2()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(color::text3())
            .border_b_1()
            .border_color(color::stroke())
            .children(cols),
    )
}

pub fn track_row(ix: usize, track: &Track, mode: RowMode, playing: bool, tracks: Arc<Vec<Track>>, ctx: &Ctx, cx: &mut App) -> impl IntoElement {
    let player = ctx.player.clone();
    let accent_or = |c: Hsla| if playing { color::accent() } else { c };
    let leading = if mode == RowMode::Album {
        div().w(px(28.)).flex_none().text_size(px(13.)).text_color(accent_or(color::text3())).child((ix + 1).to_string()).into_any_element()
    } else {
        let art_src = track.artwork.as_deref().and_then(|a| images::image(a, 40, cx));
        div()
            .size(px(40.))
            .flex_none()
            .rounded(px(4.))
            .overflow_hidden()
            .bg(color::hover())
            .when_some(art_src, |d, a| d.child(art(a, 4.)))
            .into_any_element()
    };
    let title = v_flex()
        .min_w_0()
        .child(div().truncate().text_size(px(13.)).text_color(accent_or(color::text())).child(track.title.clone()))
        .when(mode == RowMode::Playlist, |d| d.child(div().truncate().text_size(px(12.)).text_color(color::text2()).child(track.album.clone())));
    let cols = columns(
        mode,
        h_flex().gap_3().child(leading).child(title),
        track.artist.clone(),
        track.album.clone(),
        fmt_time(track.duration_ms as f64 / 1000.0),
    );
    let menu_track = track.clone();
    let menu_ctx = ctx.clone();
    div().w_full().px_8().child(
        h_flex()
            .id(("row", ix))
            .w_full()
            .h(px(ROW_H))
            .px_2()
            .rounded(px(7.))
            .hover(|s| s.bg(color::hover()))
            .when(playing, |d| d.bg(color::hover()))
            .children(cols.into_iter().enumerate().map(|(i, c)| if i == 0 { c } else { c.text_size(px(13.)).text_color(color::text2()) }))
            // Double click plays from this song on, like Apple Music and every Windows player.
            .on_click(move |e, _, cx| {
                if e.click_count() >= 2 {
                    player.update(cx, |pl, cx| pl.play(tracks.clone(), ix, cx));
                }
            })
            .context_menu(move |menu, window, cx| track_menu(menu, &menu_track, &menu_ctx, window, cx)),
    )
}

/// Right-click menu for a song, like the Mac app's.
fn track_menu(menu: PopupMenu, track: &Track, ctx: &Ctx, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let playlists = ctx.library.read(cx).editable_playlists();
    let t = track.clone();
    let (p1, p2, t1, t2) = (ctx.player.clone(), ctx.player.clone(), t.clone(), t.clone());
    let (lib1, lib2, t3, t4) = (ctx.library.clone(), ctx.library.clone(), t.clone(), t.clone());
    let (lib3, app, t5) = (ctx.library.clone(), ctx.app.clone(), t.clone());
    let (lib4, app2, t6) = (ctx.library.clone(), ctx.app.clone(), t.clone());
    let lib_add = ctx.library.clone();
    menu.item(PopupMenuItem::new("Als Nächstes spielen").on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play_next(vec![t1.clone()], cx))))
        .item(PopupMenuItem::new("Zuletzt spielen").on_click(move |_, _, cx| p2.update(cx, |p, cx| p.play_later(vec![t2.clone()], cx))))
        .separator()
        .submenu("Zur Playlist hinzufügen", window, cx, move |mut m, _, _| {
            let (lib, song) = (lib_add.clone(), t.clone());
            m = m
                .item(PopupMenuItem::new("Neue Playlist …").on_click(move |_, window, cx| {
                    let (lib, song) = (lib.clone(), song.clone());
                    crate::dialogs::prompt("Neue Playlist", "Erstellen", "", window, cx, move |name, cx| {
                        lib.update(cx, |l, cx| l.create_playlist(name, vec![song.clone()], cx))
                    });
                }))
                .separator();
            for pl in &playlists {
                let (lib, id, song) = (lib_add.clone(), pl.id.clone(), t.clone());
                m = m.item(PopupMenuItem::new(pl.name.clone()).on_click(move |_, _, cx| {
                    lib.update(cx, |l, cx| l.add_to_playlist(id.clone(), vec![song.clone()], cx))
                }));
            }
            m
        })
        .item(PopupMenuItem::new("Favorisieren").on_click(move |_, _, cx| lib1.update(cx, |l, cx| l.favourite(&t3, true, cx))))
        .when(t4.catalog_id.is_some(), |m| {
            m.item(PopupMenuItem::new("Zur Mediathek hinzufügen").on_click(move |_, _, cx| {
                if let Some(id) = t4.catalog_id.clone() {
                    lib2.update(cx, |l, cx| l.add_to_library("songs", id, cx));
                }
            }))
        })
        .when_some(ctx.playlist.clone(), |m, pl| {
            let (lib, song) = (ctx.library.clone(), track.clone());
            m.item(PopupMenuItem::new("Aus Playlist entfernen").on_click(move |_, _, cx| {
                lib.update(cx, |l, cx| l.remove_from_playlist(pl.clone(), &song, cx))
            }))
        })
        .when(track.catalog_id.is_some(), |m| {
            let (lib, song) = (ctx.library.clone(), track.clone());
            m.item(PopupMenuItem::new("Link zum Titel kopieren").on_click(move |_, _, cx| {
                if let Some(url) = lib.read(cx).song_url(&song) {
                    cx.write_to_clipboard(ClipboardItem::new_string(url));
                }
            }))
        })
        .separator()
        .item(PopupMenuItem::new("Zum/zur Künstler:in").on_click(move |_, _, cx| go_to(&lib3, &app, &t5, true, cx)))
        .item(PopupMenuItem::new("Zum Album").on_click(move |_, _, cx| go_to(&lib4, &app2, &t6, false, cx)))
}

pub fn go_to(library: &Entity<Library>, app: &WeakEntity<AppView>, track: &Track, artist: bool, cx: &mut App) {
    let task = library.update(cx, |l, cx| l.song_links(track, cx));
    let app = app.clone();
    cx.spawn(async move |cx| {
        let Some((a, b)) = task.await else { return };
        if let Some(item) = if artist { a } else { b } {
            let _ = app.update(cx, |app, cx| app.open_item(&item, cx));
        }
    })
    .detach();
}

fn card_menu(menu: PopupMenu, item: &Item, ctx: &Ctx) -> PopupMenu {
    let play = |shuffle: bool, next: Option<bool>| {
        let (library, player, item) = (ctx.library.clone(), ctx.player.clone(), item.clone());
        move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            let task = library.update(cx, |l, cx| l.tracks_of(&item, cx));
            let player = player.clone();
            cx.spawn(async move |cx| {
                let Some(t) = task.await else { return };
                player.update(cx, |p, cx| match next {
                    Some(true) => p.play_next(t.to_vec(), cx),
                    Some(false) => p.play_later(t.to_vec(), cx),
                    None if shuffle => p.play_shuffled(t, cx),
                    None => p.play(t, 0, cx),
                });
            })
            .detach();
        }
    };
    if item.kind == Kind::Station {
        let (player, item) = (ctx.player.clone(), item.clone());
        return menu.item(PopupMenuItem::new("Sender starten").on_click(move |_, _, cx| player.update(cx, |p, cx| p.play_station(item.clone(), cx))));
    }
    if item.kind == Kind::Artist {
        return menu;
    }
    let (library, it) = (ctx.library.clone(), item.clone());
    menu.item(PopupMenuItem::new("Abspielen").on_click(play(false, None)))
        .item(PopupMenuItem::new("Zufällig").on_click(play(true, None)))
        .separator()
        .item(PopupMenuItem::new("Als Nächstes spielen").on_click(play(false, Some(true))))
        .item(PopupMenuItem::new("Zuletzt spielen").on_click(play(false, Some(false))))
        .when(!item.library, |m| {
            m.separator().item(PopupMenuItem::new("Zur Mediathek hinzufügen").on_click(move |_, _, cx| {
                let ty = if it.kind == Kind::Album { "albums" } else { "playlists" };
                library.update(cx, |l, cx| l.add_to_library(ty, it.id.clone(), cx));
            }))
        })
}

/// Cover card (or round artist card) that opens its page; right click for play options.
fn card(ix: usize, item: &Item, size: f32, ctx: &Ctx, cx: &mut App) -> impl IntoElement {
    let round = item.kind == Kind::Artist;
    let art_src = item.artwork.as_deref().and_then(|a| images::image(a, size as u32, cx));
    let (app, it) = (ctx.app.clone(), item.clone());
    let (menu_item, menu_ctx) = (item.clone(), ctx.clone());
    v_flex()
        .id(SharedString::from(format!("card-{ix}-{}", item.id)))
        .w(px(size))
        .flex_none()
        .gap(px(6.))
        .cursor_pointer()
        .when(round, |d| d.items_center())
        .child(
            div()
                .size(px(size))
                .overflow_hidden()
                .bg(color::hover())
                .shadow_md()
                .map(|d| if round { d.rounded_full() } else { d.rounded(px(8.)) })
                .hover(|s| s.opacity(0.88))
                .when_some(art_src, |d, a| d.child(art(a, if round { size / 2. } else { 8. }))),
        )
        .child(div().w_full().text_size(px(13.)).text_color(color::text()).truncate().when(round, |d| d.text_center()).child(item.name.clone()))
        .when(!item.subtitle.is_empty() && !round, |d| {
            d.child(div().w_full().text_size(px(12.)).text_color(color::text2()).truncate().child(item.subtitle.clone()))
        })
        .on_click(move |_, _, cx| {
            let _ = app.update(cx, |app, cx| app.open_item(&it, cx));
        })
        .context_menu(move |menu, _, _| card_menu(menu, &menu_item, &menu_ctx))
}

/// Small song cell (title + artist) for Top Songs grids; double click plays.
fn compact_song(i: usize, t: &Track, playing: bool, all: Arc<Vec<Track>>, ctx: &Ctx, cx: &mut App) -> impl IntoElement {
    let art = t.artwork.as_deref().and_then(|a| images::image(a, 44, cx));
    let player = ctx.player.clone();
    let (menu_track, menu_ctx) = (t.clone(), ctx.clone());
    h_flex()
        .id(SharedString::from(format!("song-{i}-{}", t.id)))
        .w(relative(0.5))
        .h(px(58.))
        .pr_4()
        .gap_3()
        .rounded(px(8.))
        .hover(|s| s.bg(color::hover()))
        .child(div().size(px(44.)).flex_none().rounded(px(5.)).overflow_hidden().bg(color::hover()).when_some(art, |d, a| d.child(crate::ui::art(a, 5.))))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().truncate().text_size(px(13.)).text_color(if playing { color::accent() } else { color::text() }).child(t.title.clone()))
                .child(div().truncate().text_size(px(12.)).text_color(color::text2()).child(t.artist.clone())),
        )
        .on_click(move |e, _, cx| {
            if e.click_count() >= 2 {
                player.update(cx, |p, cx| p.play(all.clone(), i, cx));
            }
        })
        .context_menu(move |menu, window, cx| track_menu(menu, &menu_track, &menu_ctx, window, cx))
}

fn shelf(i: usize, s: &Shelf, ctx: &Ctx, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let body = match s.style {
        ShelfStyle::Songs => {
            let all = Arc::new(s.tracks.clone());
            div()
                .px_10()
                .flex()
                .flex_wrap()
                .children(all.iter().take(12).enumerate().map(|(j, t)| compact_song(j, t, false, all.clone(), ctx, cx).into_any_element()))
                .into_any_element()
        }
        style => {
            let size = match style {
                ShelfStyle::Hero => 250.,
                ShelfStyle::Round => 150.,
                _ => 176.,
            };
            let scroll = window.use_keyed_state(SharedString::from(format!("shelf-{i}-{}", s.title)), cx, |_, _| ScrollHandle::new()).read(cx).clone();
            let group = SharedString::from(format!("shelf-group-{i}"));
            // Chevrons on hover page through the row, like the Mac app's shelves.
            let arrow = |id: &'static str, symbol: &'static str, dir: f32| {
                let scroll = scroll.clone();
                div()
                    .id(id)
                    .absolute()
                    .top(px(size / 2. - 18.))
                    .size(px(36.))
                    .rounded_full()
                    .bg(hsla(0., 0., 0.15, 0.9))
                    .border_1()
                    .border_color(color::stroke())
                    .shadow_md()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_color(color::text())
                    .cursor_pointer()
                    .invisible()
                    .group_hover(group.clone(), |s| s.visible())
                    .hover(|s| s.bg(hsla(0., 0., 0.22, 0.95)))
                    .child(icon(symbol, 14.))
                    .on_click(move |_, _, cx| {
                        let off = scroll.offset();
                        let page = scroll.bounds().size.width * 0.8;
                        let max = scroll.max_offset().x;
                        let x = (off.x - page * dir).clamp(-max, px(0.));
                        scroll.set_offset(point(x, off.y));
                        cx.refresh_windows();
                    })
            };
            div()
                .relative()
                .group(group.clone())
                .child(
                    h_flex()
                        .id(("shelf", i))
                        .items_start()
                        .px_10()
                        .gap_5()
                        .overflow_x_scroll()
                        .track_scroll(&scroll)
                        .children(s.items.iter().enumerate().map(|(j, item)| card(j, item, size, ctx, cx).into_any_element())),
                )
                .child(arrow("left", "chevron.left", -1.).left(px(16.)))
                .child(arrow("right", "chevron.right", 1.).right(px(16.)))
                .into_any_element()
        }
    };
    v_flex().child(shelf_title(&s.title).px_10()).child(body)
}

/// The header "…" menu of a playlist/album page.
fn collection_menu(menu: PopupMenu, item: &Item, library: &Entity<Library>) -> PopupMenu {
    let menu = if item.library {
        menu
    } else {
        let (library, it) = (library.clone(), item.clone());
        menu.item(PopupMenuItem::new("Zur Mediathek hinzufügen").on_click(move |_, _, cx| {
            let ty = if it.kind == Kind::Album { "albums" } else { "playlists" };
            library.update(cx, |l, cx| l.add_to_library(ty, it.id.clone(), cx));
        }))
    };
    if !(item.library && item.can_edit && item.kind == Kind::Playlist) {
        return menu;
    }
    playlist_edit_items(menu, item, library)
}

/// "Rename …" / "Delete …" for an editable library playlist (header menu and sidebar).
pub fn playlist_edit_items(menu: PopupMenu, item: &Item, library: &Entity<Library>) -> PopupMenu {
    let (lib1, lib2, id1, id2, name1, name2) = (library.clone(), library.clone(), item.id.clone(), item.id.clone(), item.name.clone(), item.name.clone());
    menu.item(PopupMenuItem::new("Umbenennen …").on_click(move |_, window, cx| {
        let (lib, id) = (lib1.clone(), id1.clone());
        crate::dialogs::prompt("Playlist umbenennen", "Umbenennen", &name1, window, cx, move |name, cx| {
            lib.update(cx, |l, cx| l.rename_playlist(id.clone(), name, cx))
        });
    }))
    .item(PopupMenuItem::new("Löschen …").on_click(move |_, window, cx| {
        let (lib, id) = (lib2.clone(), id2.clone());
        crate::dialogs::confirm("Playlist löschen?", format!("„{name2}“ wird aus deiner Mediathek gelöscht."), "Löschen", window, cx, move |cx| {
            lib.update(cx, |l, cx| l.delete_playlist(id.clone(), cx))
        });
    }))
}

#[cfg(test)]
mod tests {
    use super::{SortKey, arrange};
    use crate::api::Track;
    use std::sync::Arc;

    fn t(title: &str, artist: &str, ms: u64) -> Track {
        Track { id: title.into(), catalog_id: None, title: title.into(), artist: artist.into(), album: String::new(), duration_ms: ms, artwork: None, video: false }
    }

    #[test]
    fn filters_and_sorts() {
        let list = Arc::new(vec![t("b", "Zed", 3), t("A", "amy", 1), t("c", "Bob", 2)]);
        assert!(Arc::ptr_eq(&arrange(&list, "", (SortKey::Default, false)), &list));
        let titles = |l: Arc<Vec<Track>>| l.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(arrange(&list, "", (SortKey::Title, false))), ["A", "b", "c"]);
        assert_eq!(titles(arrange(&list, "", (SortKey::Duration, true))), ["b", "c", "A"]);
        assert_eq!(titles(arrange(&list, "BO", (SortKey::Default, false))), ["c"]);
    }
}
