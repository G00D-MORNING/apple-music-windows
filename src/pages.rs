//! Page contents after the web player (music.apple.com): playlists and albums, editorial shelf
//! pages, artist pages, library pages, search. Rendering only; data comes from `Library`.

use std::sync::Arc;

use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::{tr, trf};
use crate::{
    api::{Item, Kind, Track},
    app::{AppView, Route, SIDEBAR_W},
    images,
    library::{ArtistPage, Library, Page, Shelf},
    player::Player,
    shelves::{artwork_box, cover_card, cropped, fetch_px, result_card, section_title, shelf, song_columns},
    ui::{u, menu_item, DISPLAY_FONT, GAP, GUTTER, Grid, Tint, color, explicit, fmt_time, h_flex, icon, rim_button, round_button, v_flex},
};

const ROW_H: f32 = 54.;
/// Compact rows of the library's tr("Titel") list.
const SONG_ROW_H: f32 = 44.;
/// Space kept free under lists for the floating player pill.
pub const BOTTOM: f32 = 120.;
/// The toolbar strip (back button, window buttons) over the top of every page.
pub const TOP: f32 = 46.;
/// Width of the artist list on the library's tr("Künstler") page.
const ARTIST_LIST_W: f32 = 240.;

/// Handles rows and cards need for clicks and context menus.
#[derive(Clone)]
pub struct Ctx {
    pub player: Entity<Player>,
    pub library: Entity<Library>,
    pub app: WeakEntity<AppView>,
    /// Editable library playlist being shown (enables "Remove from Playlist").
    pub playlist: Option<String>,
    pub sort: (SortKey, bool),
    pub grid: Grid,
    /// Width of the side panel the page runs on under (0 when closed).
    pub inset: f32,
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

/// The list as shown: sorted by the clicked column.
pub fn arrange(tracks: &Arc<Vec<Track>>, (key, desc): (SortKey, bool)) -> Arc<Vec<Track>> {
    if key == SortKey::Default {
        return tracks.clone();
    }
    let mut list = tracks.to_vec();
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

/// Library grids sorted by the toolbar's sort menu.
fn arrange_items(mut items: Vec<Item>, (key, desc): (SortKey, bool)) -> Vec<Item> {
    match key {
        SortKey::Title => items.sort_by_cached_key(|i| i.name.to_lowercase()),
        SortKey::Artist => items.sort_by_cached_key(|i| (i.subtitle.to_lowercase(), i.name.to_lowercase())),
        _ => {}
    }
    if desc {
        items.reverse();
    }
    items
}

#[derive(Clone, Copy, PartialEq)]
pub enum RowMode {
    /// Cover, title, artist, album, time.
    Playlist,
    /// Track number, title, time.
    Album,
    /// Small cover, name, artist, album, time (library tr("Titel")).
    Library,
}

impl AppView {
    /// Shelf grid for the space the page has (window minus sidebar and side panel).
    pub(crate) fn grid(&self, window: &Window, cx: &App) -> Grid {
        let s = &self.player.read(cx).settings;
        let panel = self.panel_inset(cx);
        // Window pixels to design units (the UI zoom), minus sidebar, panel and gutters.
        Grid::new(f32::from(window.viewport_size().width) / s.zoom - SIDEBAR_W - panel - 2. * GUTTER)
    }

    /// Width of the open side panel, which lies over the page's right side (0 when closed).
    pub(crate) fn panel_inset(&self, cx: &App) -> f32 {
        if self.panels.read(cx).open.is_some() { self.player.read(cx).settings.panel_width } else { 0. }
    }

    fn ctx(&self, window: &Window, cx: &mut Context<Self>) -> Ctx {
        Ctx {
            player: self.player.clone(),
            library: self.library.clone(),
            app: cx.entity().downgrade(),
            playlist: None,
            sort: self.sort,
            grid: self.grid(window, cx),
            ..self.ctx_simple(cx)
        }
    }

    /// The animated cover for `url` at `px` device pixels; leaving the page stops it.
    fn motion_view(&mut self, url: Option<String>, px: f32, cover: bool, radius: f32, cx: &mut Context<Self>) -> Option<AnyView> {
        match url.filter(|_| self.player.read(cx).settings.motion) {
            Some(url) if self.motion.as_ref().is_some_and(|m| m.read(cx).url == url) => {}
            Some(url) => self.motion = Some(cx.new(|cx| crate::motion::MotionView::new(url, px as u32, cover, radius, cx))),
            None => self.motion = None,
        }
        self.motion.clone().map(Into::into)
    }

    pub(crate) fn page(&mut self, tint: Tint, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !matches!(self.route, Route::Collection(_) | Route::Artist(_)) {
            self.motion = None;
        }
        let lib = self.library.read(cx);
        let page = |key: &str| lib.page(key);
        match self.route.clone() {
            Route::Collection(id) => self.collection(&id, tint, window, cx),
            Route::Artist(id) => match page(&format!("artist:{id}")).as_deref() {
                Some(Page::Artist(a)) => self.artist(a.clone(), &id, tint, window, cx),
                _ => self.pending("", &format!("artist:{id}"), cx),
            },
            Route::AllPlaylists => {
                let items = arrange_items(lib.playlists.clone(), self.sort);
                self.grid_page("all-playlists", items, window, cx)
            }
            Route::RecentlyAdded => {
                let items = arrange_items(lib.recent.clone(), self.sort);
                self.grid_page("recent", items, window, cx)
            }
            Route::Albums => match page("lib:albums").as_deref() {
                Some(Page::Items(items)) => {
                    let items = arrange_items(items.clone(), self.sort);
                    self.grid_page("albums", items, window, cx)
                }
                _ => self.pending("", "lib:albums", cx),
            },
            Route::Artists => match page("lib:artists").as_deref() {
                Some(Page::Items(items)) => self.artists_page(items.clone(), window, cx),
                _ => self.pending("", "lib:artists", cx),
            },
            Route::Songs => match page("lib:songs").as_deref() {
                Some(Page::Tracks(t)) => self.song_list("songs", Arc::new(t.clone()), cx),
                _ => self.pending("", "lib:songs", cx),
            },
            Route::MusicVideos => match page("lib:videos").as_deref() {
                Some(Page::Tracks(t)) if !t.is_empty() => self.song_list("videos", Arc::new(t.clone()), cx),
                Some(Page::Tracks(_)) => self.videos_empty(cx),
                _ => self.pending("", "lib:videos", cx),
            },
            Route::Search => self.search_page(window, cx),
            Route::Category { id, name } => match page(&format!("category:{id}")).as_deref() {
                Some(Page::Shelves(s)) => self.shelves_page(Some(name), s.clone(), window, cx),
                _ => self.pending(&name, &format!("category:{id}"), cx),
            },
            r => {
                let (title, key) = match r {
                    Route::Home => (tr("Startseite"), "home"),
                    Route::New => (tr("Neu"), "new"),
                    Route::Radio => (tr("Radio"), "radio"),
                    _ => (tr("Für dich zusammengestellt"), "foryou"),
                };
                match page(key).as_deref() {
                    Some(Page::Shelves(s)) => self.shelves_page(Some(title.into()), s.clone(), window, cx),
                    _ => self.pending(title, key, cx),
                }
            }
        }
    }

    // ── Playlist / album ───────────────────────────────────────────────────────────────────

    fn collection(&mut self, id: &str, tint: Tint, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(mut item) = self.library.read(cx).find(id).cloned() else { return loading("") };
        if item.subtitle.is_empty() && item.library && item.kind == Kind::Playlist {
            // Your own playlists are "by" you, like on the web.
            item.subtitle = self.library.read(cx).profile.name.clone();
        }
        let tracks = self.library.read(cx).tracks(id).map(|t| arrange(&t, self.sort));
        // Rows: header, tracks, footer, bottom spacer (keeps the last song clear of the player).
        let count = tracks.as_ref().map_or(0, |t| t.len()) + 3;
        self.sync_list(&format!("{id}-{}", self.page_gen), count);
        let mut ctx = self.ctx(window, cx);
        ctx.playlist = (item.library && item.can_edit).then(|| item.id.clone());
        let in_library = item.library || self.library.read(cx).in_library(&item.id);
        let px = 270. * self.player.read(cx).settings.zoom * window.scale_factor();
        let motion = self.motion_view(item.motion.clone(), px, false, 8., cx);
        let header = Header { art: item.artwork.as_deref().and_then(|a| images::image(a, 270, cx)), item: item.clone(), tracks: tracks.clone(), in_library, motion, bg: tint.main };
        let mode = if item.kind == Kind::Album { RowMode::Album } else { RowMode::Playlist };
        let now = self.now.0.clone();
        let failed = self.library.read(cx).failed(id);
        let retry_id = id.to_string();
        let list = list(self.list.clone(), move |ix, window, cx| {
            if ix == 0 {
                return header.render(mode, &ctx).into_any_element();
            }
            let Some(tracks) = tracks.as_ref() else {
                if ix != 1 {
                    return div().into_any_element();
                }
                return if failed {
                    retry_box(&ctx.app, &retry_id).into_any_element()
                } else {
                    div().h(u(160.)).child(crate::ui::loading()).into_any_element()
                };
            };
            match tracks.get(ix - 1) {
                Some(track) => {
                    let playing = now.as_deref() == Some(track.play_id());
                    track_row(ix - 1, track, mode, playing, tracks.clone(), &ctx, window, cx).into_any_element()
                }
                None if ix == tracks.len() + 1 => footer(&header.item, tracks).into_any_element(),
                None => div().h(u(BOTTOM)).into_any_element(),
            }
        })
        .size_full();
        // A thumb to drag through long albums and playlists.
        div().relative().size_full().child(list).vertical_scrollbar(&self.list).into_any_element()
    }

    pub(crate) fn sync_list(&mut self, key: &str, count: usize) {
        if self.list_key.0 != key {
            self.list = ListState::new(count, ListAlignment::Top, px(800.));
        } else if self.list_key.1 != count {
            self.list.reset(count);
        }
        self.list_key = (key.to_string(), count);
    }

    // ── Shelves (Home, New, Radio, For You, categories, search results) ────────────────────

    fn shelves_page(&mut self, title: Option<String>, shelves: Vec<Shelf>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(window, cx);
        let n = shelves.len();
        self.sync_list(&format!("shelves-{}-{}", title.as_deref().unwrap_or("results"), self.page_gen), n + 2);
        let shelves = Arc::new(shelves);
        // Virtualized: only shelves on screen are laid out and load their artwork.
        list(self.list.clone(), move |ix, window, cx| match ix {
            0 => match &title {
                Some(t) => page_title(t.clone()).px(u(GUTTER)).pt(u(36.)).pb(u(32.)).into_any_element(),
                None => div().h(u(TOP + 4.)).into_any_element(),
            },
            i if i <= n => div().pb(u(40.)).child(shelf(i - 1, &shelves[i - 1], &ctx, window, cx)).into_any_element(),
            _ => div().h(u(BOTTOM)).into_any_element(),
        })
        .size_full()
        .into_any_element()
    }

    /// Library grids (Alben, Alle Playlists, Zuletzt hinzugefügt): covers filling the width.
    fn grid_page(&mut self, key: &'static str, items: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(window, cx);
        let cols = ctx.grid.cols;
        let w = ctx.grid.item(cols);
        let rows = items.len().div_ceil(cols);
        let items = Arc::new(items);
        // Virtualized rows: only visible covers are laid out and downloaded.
        // Rows must all be the same height (uniform_list measures the first), so the space above and
        // below is padding, not spacer rows.
        uniform_list(SharedString::from(format!("{key}-{}", self.page_gen)), rows, move |range, _, cx| {
            range
                .map(|r| {
                    h_flex()
                        .items_start()
                        .px(u(GUTTER))
                        .pb(u(28.))
                        .gap(u(GAP))
                        .children(items.iter().skip(r * cols).take(cols).enumerate().map(|(i, item)| cover_card(&format!("grid-{}", r * cols + i), item, w, 6., true, &ctx, cx)))
                        .into_any_element()
                })
                .collect()
        })
        .size_full()
        .pt(u(TOP))
        .pb(u(BOTTOM))
        .into_any_element()
    }

    fn song_list(&mut self, key: &'static str, tracks: Arc<Vec<Track>>, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx_simple(cx);
        let tracks = arrange(&tracks, self.sort);
        let now = self.now.0.clone();
        let count = tracks.len();
        v_flex()
            .size_full()
            .pt(u(TOP))
            .child(column_header(RowMode::Library, &ctx))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .child(
                        uniform_list(SharedString::from(format!("{key}-{}", self.page_gen)), count, move |range, window, cx| {
                            range
                                .filter_map(|i| tracks.get(i).map(|t| (i, t)))
                                .map(|(i, t)| {
                                    let playing = now.as_deref() == Some(t.play_id());
                                    track_row(i, t, RowMode::Library, playing, tracks.clone(), &ctx, window, cx).into_any_element()
                                })
                                .collect()
                        })
                        .track_scroll(&self.songs_scroll)
                        .size_full()
                        .pb(u(BOTTOM)),
                    )
                    .vertical_scrollbar(&self.songs_scroll),
            )
            .into_any_element()
    }

    /// Ctx where the grid doesn't matter (needs no window).
    pub(crate) fn ctx_simple(&self, cx: &mut Context<Self>) -> Ctx {
        Ctx {
            player: self.player.clone(),
            library: self.library.clone(),
            app: cx.entity().downgrade(),
            playlist: None,
            sort: self.sort,
            grid: Grid::new(800.),
            inset: self.panel_inset(cx),
        }
    }

    fn videos_empty(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let app = cx.entity().downgrade();
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .gap_2()
            .pb(u(BOTTOM))
            .child(icon("tv", 64.).text_color(color::text2()))
            .child(
                v_flex()
                    .pt_3()
                    .items_center()
                    .font_family(DISPLAY_FONT)
                    .text_size(u(22.))
                    .line_height(u(26.))
                    .font_weight(FontWeight::BOLD)
                    .child(tr("Musikvideos zu deiner"))
                    .child(tr("Mediathek hinzufügen")),
            )
            .child(div().max_w(u(300.)).text_center().text_size(u(13.)).text_color(color::text2()).child(tr("Entdecke Playlists mit neuen und beliebten Musikvideos und sammle deine Favoriten hier.")))
            .child(
                play_pill("discover-videos", tr("Musikvideos entdecken"), None).mt_2().h(u(28.)).px_4().text_size(u(12.)).on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.navigate(Route::New, cx));
                }),
            )
            .into_any_element()
    }

    /// Library tr("Künstler"): artist list on the left, the selected artist's albums on the right.
    fn artists_page(&mut self, artists: Vec<Item>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(sel) = self.artist_sel.clone().filter(|id| artists.iter().any(|a| &a.id == id)).or_else(|| artists.first().map(|a| a.id.clone())) else {
            return v_flex().pt(u(TOP + 24.)).child(hint(tr("Noch keine Künstler:innen in deiner Mediathek."))).into_any_element();
        };
        let key = format!("libartist:{sel}");
        self.library.update(cx, |l, cx| l.load(&key, cx));
        let albums: Vec<Item> = match self.library.read(cx).page(&key).as_deref() {
            Some(Page::Items(items)) => items.iter().map(|i| Item { subtitle: i.date.get(..4).unwrap_or_default().into(), ..i.clone() }).collect(),
            _ => Vec::new(),
        };
        let artist = artists.iter().find(|a| a.id == sel).cloned();
        let ctx = self.ctx(window, cx);
        let right = Grid::new(ctx.grid.width - ARTIST_LIST_W);
        let cols = right.cols.saturating_sub(1).max(2);
        let w = right.item(cols);
        let artists = Arc::new(artists);
        let this = cx.entity().downgrade();
        let selected = sel.clone();
        let list_el = uniform_list("lib-artists", artists.len(), move |range, _, cx| {
            range
                .filter_map(|i| artists.get(i).map(|a| (i, a)))
                .map(|(i, a)| {
                    let src = a.artwork.as_deref().and_then(|u| images::image(u, 36, cx));
                    let (this, id) = (this.clone(), a.id.clone());
                    h_flex()
                        .id(("lib-artist", i))
                        .w_full()
                        .h(u(54.))
                        .px(u(12.))
                        .gap(u(12.))
                        .border_b_1()
                        .border_color(color::stroke())
                        .when(a.id == selected, |d| d.bg(white().opacity(0.12)))
                        .when(a.id != selected, |d| d.hover(|s| s.bg(color::hover())))
                        .child(artwork_box(36., 36., 18., src))
                        .child(div().flex_1().min_w_0().truncate().text_size(u(13.)).child(a.name.clone()))
                        .on_click(move |_, _, cx| {
                            let _ = this.update(cx, |app, cx| {
                                app.artist_sel = Some(id.clone());
                                cx.notify();
                            });
                        })
                        .into_any_element()
                })
                .collect()
        })
        .w(u(ARTIST_LIST_W))
        .h_full()
        .pb(u(BOTTOM));

        let name = artist.as_ref().map(|a| a.name.clone()).unwrap_or_default();
        let songs = match self.library.read(cx).page("lib:songs").as_deref() {
            Some(Page::Tracks(t)) => Arc::new(t.iter().filter(|t| t.artist.contains(&name)).cloned().collect::<Vec<_>>()),
            _ => Arc::new(Vec::new()),
        };
        let (p1, p2, s1, s2) = (self.player.clone(), self.player.clone(), songs.clone(), songs);
        let (app, open) = (ctx.app.clone(), artist.clone());
        let rows: Vec<AnyElement> = albums
            .chunks(cols)
            .enumerate()
            .map(|(r, chunk)| {
                h_flex()
                    .items_start()
                    .gap(u(GAP))
                    .children(chunk.iter().enumerate().map(|(i, item)| cover_card(&format!("artist-album-{}", r * cols + i), item, w, 6., true, &ctx, cx)))
                    .into_any_element()
            })
            .collect();
        h_flex()
            .size_full()
            .items_start()
            .pt(u(TOP))
            .child(div().h_full().flex_none().border_r_1().border_color(color::stroke()).child(list_el))
            .child(
                v_flex()
                    .id(SharedString::from(format!("artist-albums-{sel}")))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_y_scroll()
                    .px(u(GUTTER))
                    .pb(u(BOTTOM))
                    .child(
                        h_flex()
                            .flex_none()
                            .h(u(52.))
                            .gap_2()
                            .mb(u(20.))
                            .border_b_1()
                            .border_color(color::stroke())
                            .child(
                                h_flex()
                                    .id("artist-name")
                                    .gap_2()
                                    .cursor_pointer()
                                    .hover(|s| s.opacity(0.8))
                                    .child(div().font_family(DISPLAY_FONT).text_size(u(20.)).font_weight(FontWeight::BOLD).child(name))
                                    .child(icon("chevron.right", 12.).text_color(color::text2()))
                                    .on_click(move |_, _, cx| {
                                        if let Some(a) = open.clone() {
                                            let _ = app.update(cx, |app, cx| app.open_item(&a, cx));
                                        }
                                    }),
                            )
                            .child(div().flex_1())
                            .child(round_button("artist-play-all", "play.fill", 30., 12.).on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play(s1.clone(), 0, cx))))
                            .child(round_button("artist-shuffle-all", "shuffle", 30., 12.).on_click(move |_, _, cx| p2.update(cx, |p, cx| p.play_shuffled(s2.clone(), cx)))),
                    )
                    .child(v_flex().gap(u(28.)).children(rows)),
            )
            .into_any_element()
    }

    // ── Search ─────────────────────────────────────────────────────────────────────────────

    fn search_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let term = self.search_term.clone();
        if term.is_empty() {
            return self.search_landing(window, cx);
        }
        let key = self.search_key();
        match self.library.read(cx).page(&key).as_deref() {
            Some(Page::Shelves(s)) if !s.is_empty() => {
                let s = s.clone();
                self.shelves_page(None, s, window, cx)
            }
            Some(Page::Shelves(_)) => v_flex().pt(u(TOP + 24.)).child(hint(&trf("Keine Ergebnisse für „{}“", &term))).into_any_element(),
            _ if self.library.read(cx).failed(&key) => v_flex().pt(u(TOP)).child(retry_box(&cx.entity().downgrade(), &key)).into_any_element(),
            _ => crate::ui::loading(),
        }
    }

    /// Empty search: tr("Zuletzt gesucht") and tr("Kategorien durchsuchen"), like the web player.
    fn search_landing(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(window, cx);
        let history = self.library.read(cx).history.clone();
        let tiles = match self.library.read(cx).page("categories").as_deref() {
            Some(Page::Items(t)) => t.clone(),
            _ => Vec::new(),
        };
        let n = ctx.grid.cols - 1;
        let w = ctx.grid.item(n);
        let tile_els: Vec<AnyElement> = tiles.iter().enumerate().map(|(i, t)| category_tile(i, t, w, &ctx, cx).into_any_element()).collect();
        let recent: Vec<AnyElement> = history
            .items
            .iter()
            .take(n * 2)
            .enumerate()
            .map(|(i, item)| result_card(SharedString::from(format!("recent-{i}-{}", item.id)), item, w, 70., 40., 15., &ctx, cx).into_any_element())
            .collect();
        let library = self.library.clone();
        v_flex()
            .id(SharedString::from(format!("search-landing-{}", self.page_gen)))
            .size_full()
            .overflow_y_scroll()
            .pt(u(TOP + 20.))
            .pb(u(BOTTOM))
            .gap(u(40.))
            .when(!history.terms.is_empty() || !history.items.is_empty(), |d| {
                d.child(
                    v_flex()
                        .flex_none()
                        .child(
                            h_flex()
                                .pr(u(GUTTER))
                                .child(section_title(tr("Zuletzt gesucht")).flex_1())
                                .child(
                                    div()
                                        .id("clear-history")
                                        .pb(u(10.))
                                        .text_size(u(15.))
                                        .text_color(rgb(0xff453a))
                                        .cursor_pointer()
                                        .hover(|s| s.opacity(0.8))
                                        .child(tr("Löschen"))
                                        .on_click(move |_, _, cx| library.update(cx, |l, cx| l.clear_history(cx))),
                                ),
                        )
                        .when(!recent.is_empty(), |d| d.child(div().px(u(GUTTER)).flex().flex_wrap().gap(u(GAP)).children(recent)))
                        .child(div().px(u(GUTTER)).pt(u(14.)).flex().flex_wrap().gap_2().children(history.terms.iter().enumerate().map(|(i, term)| {
                            let (app, term) = (ctx.app.clone(), term.clone());
                            h_flex()
                                .id(("term", i))
                                .h(u(30.))
                                .px_3()
                                .gap_2()
                                .rounded_full()
                                .border_1()
                                .border_color(color::raised_border())
                                .hover(|s| s.bg(color::hover()))
                                .cursor_pointer()
                                .text_size(u(13.))
                                .child(icon("magnifyingglass", 11.).text_color(color::text2()))
                                .child(term.clone())
                                .on_click(move |_, window, cx| {
                                    let _ = app.update(cx, |app, cx| app.search_for(term.clone(), window, cx));
                                })
                        }))),
                )
            })
            .child(
                v_flex()
                    .flex_none()
                    .child(section_title(tr("Kategorien durchsuchen")))
                    .child(div().px(u(GUTTER)).flex().flex_wrap().gap(u(GAP)).children(tile_els)),
            )
            .into_any_element()
    }

    // ── Artist page ────────────────────────────────────────────────────────────────────────

    fn artist(&mut self, a: ArtistPage, id: &str, tint: Tint, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let ctx = self.ctx(window, cx);
        let g = ctx.grid;
        let main_w = g.width + 2. * GUTTER;
        let hero_h = (main_w * 0.3).clamp(340., 640.).round();
        let fw = fetch_px(main_w);
        let hero = a.hero.as_deref().and_then(|u| images::image_wh(&cropped(u), fw, (fw as f32 * hero_h / main_w) as u32, cx));
        let motion = self.motion_view(a.motion.clone(), main_w * self.player.read(cx).settings.zoom * window.scale_factor(), true, 0., cx);
        // The name logo is a transparent PNG; as JPG it would get a white box.
        let logo = a.logo.as_deref().and_then(|u| images::image_wh(&u.replace("{f}", "png").replace("bb.jpg", "bb.png"), 600, 200, cx));
        let top = Arc::new(a.top_songs.clone());
        let list_cols = g.cols.saturating_sub(2).max(2);
        let col_w = g.item(list_cols);
        let song_cols = if a.latest.is_some() { list_cols - 1 } else { list_cols };
        let top_slice = Arc::new(top.iter().take(song_cols * 3).cloned().collect::<Vec<_>>());
        let top_cols = song_columns(&top_slice, 3, col_w, |t| if t.year.is_empty() { t.album.clone() } else { format!("{} · {}", t.album, t.year) }, &ctx, cx);
        let shelves: Vec<AnyElement> = a.shelves.iter().enumerate().map(|(i, s)| shelf(100 + i, s, &ctx, window, cx)).collect();
        let latest = a.latest.clone().map(|item| latest_release(&item, col_w, &ctx, cx));
        let (p1, t1) = (ctx.player.clone(), top.clone());
        let (lib, catalog) = (self.library.clone(), id.to_string());
        let starred = self.library.read(cx).is_starred(id);
        let info = a.clone();
        let inset = self.panel_inset(cx);

        v_flex()
            .id(SharedString::from(format!("artist-{id}-{}", self.page_gen)))
            .size_full()
            .overflow_y_scroll()
            .pb(u(BOTTOM))
            .child(
                div()
                    .relative()
                    .flex_none()
                    .w_full()
                    .h(u(hero_h))
                    .overflow_hidden()
                    .when_some(hero, |d, h| d.child(img(h).size_full().object_fit(ObjectFit::Cover)))
                    .when_some(motion, |d, m| d.child(div().absolute().inset_0().child(m)))
                    // Fade the photo into the page color, like Apple's hero.
                    .child(div().absolute().inset_0().bg(linear_gradient(180., linear_color_stop(tint.main.opacity(0.0), 0.4), linear_color_stop(tint.main, 1.0))))
                    // Darken the top so toolbar and window buttons stay visible on bright photos.
                    .child(div().absolute().top_0().left_0().right_0().h(u(110.)).bg(linear_gradient(180., linear_color_stop(black().opacity(0.45), 0.), linear_color_stop(black().opacity(0.), 1.))))
                    .child(
                        v_flex()
                            .absolute()
                            .left_0()
                            // Centered over the part the side panel leaves visible.
                            .right(u(inset))
                            .bottom(u(24.))
                            .items_center()
                            .gap(u(14.))
                            .child(match logo {
                                Some(l) => img(l).h(u(84.)).max_w(u(520.)).object_fit(ObjectFit::Contain).into_any_element(),
                                None => div()
                                    .font_family(DISPLAY_FONT)
                                    .text_size(u(40.))
                                    .line_height(u(46.))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(white())
                                    .child(a.name.clone())
                                    .into_any_element(),
                            })
                            .child(
                                h_flex()
                                    .gap(u(16.))
                                    .child(rim_button("artist-info", "info", 36., 15.).on_click(move |_, window, cx| {
                                        crate::dialogs::artist_info(info.clone(), window, cx)
                                    }))
                                    .child(
                                        div()
                                            .id("artist-play")
                                            .size(u(56.))
                                            .rounded_full()
                                            .bg(white())
                                            .text_color(black())
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.opacity(0.9))
                                            .child(icon("play.fill", 22.))
                                            .on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play(t1.clone(), 0, cx))),
                                    )
                                    .child(
                                        rim_button("artist-star", if starred { "star.fill" } else { "star" }, 36., 15.)
                                            .on_click(move |_, _, cx| lib.update(cx, |l, cx| l.favourite_item("artists", catalog.clone(), cx))),
                                    ),
                            ),
                    ),
            )
            .child(
                h_flex()
                    .items_start()
                    .px(u(GUTTER))
                    .pt(u(16.))
                    .gap(u(GAP))
                    .children(latest)
                    .when(!top_slice.is_empty(), |d| {
                        d.child(v_flex().min_w_0().child(section_title(tr("Top-Titel")).px_0()).child(h_flex().items_start().gap(u(GAP)).children(top_cols)))
                    }),
            )
            .child(v_flex().pt(u(40.)).gap(u(40.)).children(shelves))
            .into_any_element()
    }
}

/// tr("Neuerscheinung") block of an artist page: cover, date, title, track count, "+".
fn latest_release(item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let size = (w * 0.42).clamp(100., 160.);
    let src = item.artwork.as_deref().and_then(|u| images::image(u, fetch_px(size), cx));
    let (app, it) = (ctx.app.clone(), item.clone());
    let (lib, add) = (ctx.library.clone(), item.clone());
    let added = ctx.library.read(cx).in_library(&item.id);
    v_flex()
        .w(u(w))
        .flex_none()
        .child(section_title(tr("Neuerscheinung")).px_0())
        .child(
            h_flex()
                .id("latest")
                .gap(u(16.))
                .cursor_pointer()
                .child(artwork_box(size, size, 6., src))
                .child(
                    v_flex()
                        .min_w_0()
                        .gap(u(2.))
                        .child(div().text_size(u(11.)).text_color(color::text2()).child(short_date(&item.date).unwrap_or_default()))
                        .child(
                            h_flex()
                                .gap_1()
                                .child(div().min_w_0().line_clamp(2).text_size(u(14.)).text_color(color::text()).child(item.name.clone()))
                                .when(item.explicit, |d| d.child(explicit())),
                        )
                        .when(item.count > 0, |d| d.child(div().text_size(u(13.)).text_color(color::text2()).child(trf("{} Titel", &item.count.to_string()))))
                        .child(
                            rim_button("latest-add", if added { "checkmark" } else { "plus" }, 28., 12.).mt_2().on_click(move |_, _, cx| {
                                cx.stop_propagation();
                                lib.update(cx, |l, cx| l.add_to_library("albums", add.id.clone(), cx));
                            }),
                        ),
                )
                .on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.open_item(&it, cx));
                }),
        )
        .into_any_element()
}

// ── Building blocks ────────────────────────────────────────────────────────────────────────

fn loading(title: &str) -> AnyElement {
    v_flex()
        .size_full()
        .pt(u(if title.is_empty() { TOP + 12. } else { 36. }))
        .px(u(GUTTER))
        .gap_3()
        .when(!title.is_empty(), |d| d.child(page_title(title.to_string())))
        .child(div().flex_1().pb(u(BOTTOM)).child(crate::ui::loading()))
        .into_any_element()
}

impl AppView {
    /// Page not there yet: "Loading …", or "Try again" if its fetch failed.
    fn pending(&self, title: &str, key: &str, cx: &mut Context<Self>) -> AnyElement {
        if !self.library.read(cx).failed(key) {
            return loading(title);
        }
        v_flex()
            .size_full()
            .pt(u(if title.is_empty() { TOP } else { 36. }))
            .when(!title.is_empty(), |d| d.child(page_title(title.to_string()).px(u(GUTTER))))
            .child(retry_box(&cx.entity().downgrade(), key))
            .into_any_element()
    }
}

fn hint(text: &str) -> AnyElement {
    div().px(u(GUTTER)).text_size(u(14.)).text_color(color::text3()).child(text.to_string()).into_any_element()
}

fn page_title(text: String) -> Div {
    div().font_family(DISPLAY_FONT).text_size(u(34.)).line_height(u(41.)).font_weight(FontWeight::BOLD).text_color(color::text()).child(text)
}

/// White pill with black label (tr("Wiedergabe")).
pub fn play_pill(id: &'static str, label: &'static str, symbol: Option<&'static str>) -> Stateful<Div> {
    h_flex()
        .id(id)
        .h(u(36.))
        .px(u(18.))
        .gap(u(6.))
        .justify_center()
        .rounded_full()
        .bg(white())
        .text_color(black())
        .text_size(u(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.88)))
        .active(|s| s.bg(white().opacity(0.75)))
        .when_some(symbol, |d, s| d.child(icon(s, 13.)))
        .child(label)
}

#[derive(Clone, Copy)]
enum How {
    Play,
    Shuffle,
    Next,
    Later,
}

fn start(player: &Entity<Player>, tracks: Arc<Vec<Track>>, how: How, cx: &mut App) {
    player.update(cx, |p, cx| match how {
        How::Play => p.play(tracks, 0, cx),
        How::Shuffle => p.play_shuffled(tracks, cx),
        How::Next => p.play_next(tracks.to_vec(), cx),
        How::Later => p.play_later(tracks.to_vec(), cx),
    });
}

/// Run `f` with a playlist's/album's songs, fetching them first if they aren't loaded yet.
fn with_tracks(ctx: &Ctx, item: &Item, cx: &mut App, f: impl FnOnce(Arc<Vec<Track>>, &mut App) + 'static) {
    let task = ctx.library.update(cx, |l, cx| l.tracks_of(item, cx));
    cx.spawn(async move |cx| {
        if let Some(t) = task.await {
            cx.update(|cx| f(t, cx));
        }
    })
    .detach();
}

fn play_item(ctx: &Ctx, item: &Item, how: How, cx: &mut App) {
    let player = ctx.player.clone();
    with_tracks(ctx, item, cx, move |t, cx| start(&player, t, how, cx));
}

/// "Couldn't load" with a Try Again button, instead of an endless spinner.
fn retry_box(app: &WeakEntity<AppView>, key: &str) -> impl IntoElement {
    let (app, key) = (app.clone(), key.to_string());
    v_flex()
        .px(u(GUTTER))
        .py_6()
        .gap_3()
        .items_start()
        .child(div().text_size(u(14.)).text_color(color::text2()).child(tr("Konnte nicht geladen werden.")))
        .child(
            div()
                .id("retry")
                .px_4()
                .py_1()
                .rounded_full()
                .bg(white().opacity(0.12))
                .hover(|s| s.bg(white().opacity(0.18)))
                .cursor_pointer()
                .text_size(u(13.))
                .child(tr("Erneut versuchen"))
                .on_click(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| app.retry(&key, cx));
                }),
        )
}

struct Header {
    item: Item,
    tracks: Option<Arc<Vec<Track>>>,
    art: Option<ImageSource>,
    in_library: bool,
    /// Animated cover drawn over the static one once it has frames.
    motion: Option<AnyView>,
    /// Page color, for the fade under "MEHR".
    bg: Hsla,
}

impl Header {
    fn render(&self, mode: RowMode, ctx: &Ctx) -> impl IntoElement {
        let item = &self.item;
        let meta = if item.kind == Kind::Album {
            [item.genre.as_str(), item.date.get(..4).unwrap_or_default()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join(" · ")
        } else {
            updated(&item.date, today()).unwrap_or_default()
        };
        let subtitle = if item.subtitle.is_empty() { if item.kind == Kind::Album { tr("Album") } else { tr("Playlist") }.to_string() } else { item.subtitle.clone() };
        let go = |how: How| {
            let (ctx, tracks, item) = (ctx.clone(), self.tracks.clone().filter(|t| !t.is_empty()), item.clone());
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| match &tracks {
                Some(t) => start(&ctx.player, t.clone(), how, cx),
                None => play_item(&ctx, &item, how, cx),
            }
        };
        let (lib, add) = (ctx.library.clone(), item.clone());
        let desc = (item.name.clone(), subtitle.clone(), item.description.clone());
        v_flex()
            .w_full()
            .child(
                h_flex()
                    .items_end()
                    .px(u(GUTTER))
                    .pt(u(TOP))
                    .pb(u(40.))
                    .gap(u(32.))
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .child(artwork_box(270., 270., 8., self.art.clone()).shadow_2xl())
                            .when_some(self.motion.clone(), |d, m| d.child(div().absolute().inset_0().child(m))),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            // Grows instead of letting long texts run over the title.
                            .min_h(u(270.))
                            .justify_end()
                            .child(
                                h_flex()
                                    .flex_none()
                                    .items_start()
                                    .gap(u(8.))
                                    .child(div().min_w_0().font_family(DISPLAY_FONT).text_size(u(26.)).line_height(u(31.)).font_weight(FontWeight::BOLD).line_clamp(2).child(item.name.clone()))
                                    .when(item.explicit, |d| d.child(explicit().mt(u(7.)).size(u(18.)).rounded(u(3.)).text_size(u(12.)).line_height(u(18.)))),
                            )
                            .child(div().flex_none().text_size(u(26.)).line_height(u(31.)).text_color(color::text()).truncate().child(subtitle))
                            .when(!meta.is_empty(), |d| d.child(div().flex_none().pt(u(4.)).text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text2()).child(meta)))
                            .when(!item.description.is_empty(), |d| {
                                // More than three lines' worth, or more paragraphs: "MEHR" opens all of it.
                                let long = item.description.chars().count() > 230 || item.description.trim().contains('\n');
                                let bg = self.bg;
                                d.child(
                                    div()
                                        .relative()
                                        .flex_none()
                                        .mt(u(18.))
                                        .max_w(u(560.))
                                        .text_size(u(12.))
                                        .line_height(u(17.))
                                        .text_color(color::text2())
                                        .line_clamp(3)
                                        .child(crate::ui::rich(&item.description, true))
                                        .when(long, |d| {
                                            d.child(
                                                div()
                                                    .id("more-text")
                                                    .absolute()
                                                    .right_0()
                                                    .bottom_0()
                                                    .pl(u(36.))
                                                    // The text fades out under the link, like the web player's.
                                                    .bg(linear_gradient(90., linear_color_stop(bg.opacity(0.), 0.), linear_color_stop(bg, 0.5)))
                                                    .text_size(u(11.))
                                                    .font_weight(FontWeight::BOLD)
                                                    .text_color(color::text())
                                                    .cursor_pointer()
                                                    .hover(|s| s.opacity(0.75))
                                                    .child(tr("MEHR"))
                                                    .on_click(move |_, window, cx| crate::dialogs::text(desc.0.clone(), desc.1.clone(), desc.2.clone(), window, cx)),
                                            )
                                        }),
                                )
                            })
                            .child(
                                h_flex()
                                    .pt(u(18.))
                                    .gap(u(12.))
                                    .child(rim_button("hdr-shuffle", "shuffle", 36., 14.).on_click(go(How::Shuffle)))
                                    .child(play_pill("play-all", tr("Wiedergabe"), Some("play.fill")).on_click(go(How::Play)))
                                    .child(
                                        rim_button("hdr-add", if self.in_library { "checkmark" } else { "plus" }, 36., 14.)
                                            .when(!self.in_library, |b| {
                                                b.on_click(move |_, _, cx| {
                                                    let ty = if add.kind == Kind::Album { "albums" } else { "playlists" };
                                                    lib.update(cx, |l, cx| l.add_to_library(ty, add.id.clone(), cx));
                                                })
                                            }),
                                    ),
                            ),
                    ),
            )
            .child(column_header(mode, ctx))
    }
}

/// Under the list: "10 Titel, 39 Minuten"; albums add the release date and copyright.
fn footer(item: &Item, tracks: &Arc<Vec<Track>>) -> impl IntoElement {
    let total: u64 = tracks.iter().map(|t| t.duration_ms).sum();
    let line = |t: String| div().child(t);
    v_flex()
        .px(u(GUTTER + 6.))
        .pt(u(24.))
        .text_size(u(13.))
        .line_height(u(18.))
        .text_color(color::text2())
        .when(item.kind == Kind::Album, |d| d.children(long_date(&item.date).map(line)))
        .child(line(count_line(tracks.len(), total)))
        .when(item.kind == Kind::Album && !item.copyright.is_empty(), |d| d.child(line(item.copyright.clone())))
}

/// Column layout shared by the header and the rows: title, artist, album, time, "…".
fn columns(mode: RowMode, title: impl IntoElement, artist: impl IntoElement, album: impl IntoElement, time: impl IntoElement, more: impl IntoElement) -> Vec<Div> {
    let mut cols = vec![div().flex_1().min_w_0().child(title)];
    if mode != RowMode::Album {
        cols.push(div().w(relative(0.27)).flex_none().pl_4().truncate().child(artist));
        cols.push(div().w(relative(0.28)).flex_none().pl_4().truncate().child(album));
    }
    cols.push(div().w(u(76.)).flex_none().pl_4().flex().justify_end().child(time));
    cols.push(div().w(u(40.)).flex_none().flex().justify_end().child(more));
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
            .when(active, |d| d.text_color(color::text()).child(text).child(div().text_size(u(8.)).child(if desc { "▼" } else { "▲" })))
            .when(!active, |d| d.child(text))
            .on_click(move |_, _, cx| {
                let _ = app.update(cx, |app, cx| app.cycle_sort(key, cx));
            })
    };
    let lib = mode == RowMode::Library;
    let cols = columns(
        mode,
        label(if lib { tr("Name") } else { tr("Titel#col") }, SortKey::Title),
        label(if lib { tr("Künstler#col") } else { tr("Künstler:in") }, SortKey::Artist),
        label(tr("Album"), SortKey::Album),
        label(tr("Länge"), SortKey::Duration),
        div(),
    );
    div().w_full().px(u(GUTTER)).child(
        h_flex()
            .w_full()
            .h(u(28.))
            .px(u(6.))
            .text_size(u(11.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(color::text2())
            .border_b_1()
            .border_color(color::stroke())
            // Album lists show only the line, like the web player.
            // Album lists show only the line; others divide their column titles like the web.
            .when(mode != RowMode::Album, |d| d.children(cols.into_iter().enumerate().map(|(i, c)| if (1..=3).contains(&i) { c.border_l_1().border_color(color::stroke()) } else { c }))),
    )
}

pub fn track_row(ix: usize, track: &Track, mode: RowMode, playing: bool, tracks: Arc<Vec<Track>>, ctx: &Ctx, _window: &mut Window, cx: &mut App) -> impl IntoElement {
    let player = ctx.player.clone();
    let fav = ctx.library.read(cx).is_favourite(track);
    let title_color = if playing { color::accent() } else { color::text() };
    let leading = match mode {
        RowMode::Album => div()
            .w(u(32.))
            .flex_none()
            .text_size(u(13.))
            .text_color(if playing { color::accent() } else { color::text2() })
            .child(if playing { icon("speaker.2.fill", 12.).into_any_element() } else { (if track.number > 0 { track.number as usize } else { ix + 1 }).to_string().into_any_element() })
            .into_any_element(),
        _ => {
            let size = if mode == RowMode::Library { 32. } else { 40. };
            let src = track.artwork.as_deref().and_then(|a| images::image(a, size as u32, cx));
            artwork_box(size, size, 4., src).into_any_element()
        }
    };
    let title = h_flex()
        .gap(u(12.))
        .child(leading)
        .child(div().min_w_0().truncate().text_size(u(13.)).text_color(title_color).child(track.title.clone()))
        .when(track.explicit, |d| d.child(explicit()));
    let group = SharedString::from(format!("row-{ix}"));
    let (mt, mc) = (track.clone(), ctx.clone());
    let more = div()
        .when(mode == RowMode::Library, |d| d.invisible().group_hover(group.clone(), |s| s.visible()))
        .child(crate::player_bar::more_button(("row-more", ix)).dropdown_menu(move |menu, window, cx| track_menu(menu, &mt, &mc, window, cx)));
    let cols = columns(mode, title, track.artist.clone(), track.album.clone(), fmt_time(track.duration_ms as f64 / 1000.0), more);
    let (menu_track, menu_ctx) = (track.clone(), ctx.clone());
    v_flex().w_full().px(u(GUTTER)).child(
        h_flex()
            .id(("row", ix))
            .group(group)
            .relative()
            .w_full()
            .h(u(if mode == RowMode::Library { SONG_ROW_H } else { ROW_H }))
            .px(u(6.))
            .rounded(u(6.))
            .hover(|s| s.bg(color::hover()))
            .when(playing, |d| d.bg(color::hover()))
            .when(fav, |d| d.child(div().absolute().left(u(-18.)).text_color(rgb(0xfed70d)).child(icon("star.fill", 9.))))
            .children(cols.into_iter().enumerate().map(|(i, c)| if i == 0 { c } else { c.text_size(u(13.)).text_color(color::text2()) }))
            // Double click plays from this song on, like Apple Music and every Windows player.
            .on_click(move |e, _, cx| {
                if e.click_count() >= 2 {
                    player.update(cx, |pl, cx| pl.play(tracks.clone(), ix, cx));
                }
            })
            .context_menu(move |menu, window, cx| track_menu(menu, &menu_track, &menu_ctx, window, cx)),
    )
    // A straight line under the rounded row (a border would curve up at its corners).
    .child(div().mx(u(6.)).h(px(1.)).bg(color::stroke()))
}

/// Songs a menu entry acts on: handed to the callback once known (a playlist may load first).
type Songs = Rc<dyn Fn(&Ctx, &mut App, Box<dyn FnOnce(Vec<Track>, &mut App)>)>;

use std::rc::Rc;

/// "Zur Playlist hinzufügen ▸": new playlist, then every editable playlist.
fn add_to_playlist_submenu(menu: PopupMenu, ctx: &Ctx, songs: Songs, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let playlists = ctx.library.read(cx).editable_playlists();
    let ctx = ctx.clone();
    menu.submenu(tr("Zur Playlist hinzufügen"), window, cx, move |mut m, _, _| {
        let (c, get) = (ctx.clone(), songs.clone());
        m = m
            .item(PopupMenuItem::new(tr("Neue Playlist …")).on_click(move |_, window, cx| {
                let (c, get) = (c.clone(), get.clone());
                crate::dialogs::prompt(tr("Neue Playlist"), tr("Erstellen"), "", window, cx, move |name, cx| {
                    let lib = c.library.clone();
                    get(&c, cx, Box::new(move |songs, cx| lib.update(cx, |l, cx| l.create_playlist(name, songs, cx))));
                });
            }))
            .separator();
        for pl in &playlists {
            let (c, get, id) = (ctx.clone(), songs.clone(), pl.id.clone());
            m = m.item(PopupMenuItem::new(pl.name.clone()).on_click(move |_, _, cx| {
                let (lib, id) = (c.library.clone(), id.clone());
                get(&c, cx, Box::new(move |songs, cx| lib.update(cx, |l, cx| l.add_to_playlist(id, songs, cx))));
            }));
        }
        m
    })
}

/// tr("Teilen") (Windows share sheet) and tr("Link kopieren") for anything with a music.apple.com link.
fn copy_link(menu: PopupMenu, link: Option<String>, title: &str) -> PopupMenu {
    match link {
        Some(url) => {
            let (shared, title) = (url.clone(), title.to_string());
            menu.separator()
                .item(menu_item(tr("Teilen"), "square.and.arrow.up").on_click(move |_, window, _| crate::share::share(window, &title, &shared)))
                .item(menu_item(tr("Link kopieren"), "link").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(url.clone()))))
        }
        None => menu,
    }
}

/// Song menu ("…" button and right click), with the web player's entries.
pub fn track_menu(menu: PopupMenu, track: &Track, ctx: &Ctx, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let lib_ref = ctx.library.read(cx);
    let fav = lib_ref.is_favourite(track);
    let link = lib_ref.song_url(track);
    let in_library = track.id.starts_with("i.");
    let pin = Item { id: track.id.clone(), kind: Kind::Song, library: true, name: track.title.clone(), subtitle: track.artist.clone(), artwork: track.artwork.clone(), ..Default::default() };
    let menu = if in_library { pin_entry(menu, &pin, &ctx.library, cx).separator() } else { menu };
    let t = track.clone();
    let (p1, p2, t1, t2) = (ctx.player.clone(), ctx.player.clone(), t.clone(), t.clone());
    let menu = menu
        .item(menu_item(tr("Nächster Titel"), "list.bullet").on_click(move |_, _, cx| p1.update(cx, |p, cx| p.play_next(vec![t1.clone()], cx))))
        .item(menu_item(tr("Zuletzt wiedergeben"), "list.bullet").on_click(move |_, _, cx| p2.update(cx, |p, cx| p.play_later(vec![t2.clone()], cx))))
        .separator()
        .when(!in_library && t.catalog_id.is_some(), |m| {
            let (lib, id) = (ctx.library.clone(), t.catalog_id.clone().unwrap_or_default());
            m.item(menu_item(tr("Zur Mediathek hinzufügen"), "plus").on_click(move |_, _, cx| lib.update(cx, |l, cx| l.add_to_library("songs", id.clone(), cx))))
        })
        .when(in_library, |m| {
            let (lib, song) = (ctx.library.clone(), t.clone());
            m.item(menu_item(tr("Aus Mediathek löschen"), "trash").on_click(move |_, _, cx| lib.update(cx, |l, cx| l.delete_song(&song, cx))))
        });
    let song = t.clone();
    let menu = add_to_playlist_submenu(menu, ctx, Rc::new(move |_, cx, f| f(vec![song.clone()], cx)), window, cx);
    let menu = menu
        .when_some(t.catalog_id.clone(), |m, id| {
            let station = Item { id: format!("ra.{id}"), kind: Kind::Station, name: trf("{} (Sender)", &t.title), artwork: t.artwork.clone(), ..Default::default() };
            let player = ctx.player.clone();
            m.item(menu_item(tr("Sender erstellen"), "dot.radiowaves.left.and.right").on_click(move |_, _, cx| player.update(cx, |p, cx| p.play_station(station.clone(), cx))))
        })
        .item({
            let (lib, song) = (ctx.library.clone(), t.clone());
            menu_item(if fav { tr("Favoriten widerrufen") } else { tr("Favorit:in") }, if fav { "star.slash" } else { "star" }).on_click(move |_, _, cx| lib.update(cx, |l, cx| l.favourite(&song, !fav, cx)))
        })
        .when_some(t.catalog_id.clone(), |m, id| {
            let lib = ctx.library.clone();
            m.item(menu_item(tr("Weniger vorschlagen"), "hand.thumbsdown").on_click(move |_, _, cx| lib.update(cx, |l, cx| l.dislike("songs", id.clone(), cx))))
        })
        .when_some(ctx.playlist.clone(), |m, pl| {
            let (lib, song) = (ctx.library.clone(), t.clone());
            m.item(menu_item(tr("Aus Playlist entfernen"), "minus.circle").on_click(move |_, _, cx| lib.update(cx, |l, cx| l.remove_from_playlist(pl.clone(), &song, cx))))
        });
    copy_link(menu, link, &t.title)
        .separator()
        .item({
            let (lib, app, song) = (ctx.library.clone(), ctx.app.clone(), t.clone());
            menu_item(tr("Zum/zur Künstler:in"), "music.mic").on_click(move |_, _, cx| go_to(&lib, &app, &song, true, cx))
        })
        .item({
            let (lib, app, song) = (ctx.library.clone(), ctx.app.clone(), t.clone());
            menu_item(tr("Zum Album"), "square.stack").on_click(move |_, _, cx| go_to(&lib, &app, &song, false, cx))
        })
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

/// "Playlist anpinnen" / "… loslösen" for library items, like the web player's menus.
pub fn pin_entry(menu: PopupMenu, item: &Item, library: &Entity<Library>, cx: &App) -> PopupMenu {
    if !item.library {
        return menu;
    }
    let pinned = library.read(cx).is_pinned(&item.id);
    let label = match (item.kind, pinned) {
        (Kind::Playlist, false) => "Playlist anpinnen",
        (Kind::Playlist, true) => "Playlist loslösen",
        (Kind::Album, false) => "Album anpinnen",
        (Kind::Album, true) => "Album loslösen",
        (Kind::Artist, false) => "Künstler:in anpinnen",
        (Kind::Artist, true) => "Künstler:in loslösen",
        (_, false) => "Titel anpinnen",
        (_, true) => "Titel loslösen",
    };
    let (lib, it) = (library.clone(), item.clone());
    menu.item(menu_item(tr(label), if pinned { "pin.slash" } else { "pin" }).on_click(move |_, _, cx| lib.update(cx, |l, cx| l.set_pinned(it.clone(), !pinned, cx))))
}

/// Right-click / "…" menu of a card.
pub fn card_menu(menu: PopupMenu, item: &Item, ctx: &Ctx, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let link = ctx.library.read(cx).item_url(item);
    match item.kind {
        Kind::Station => {
            let (player, item, name) = (ctx.player.clone(), item.clone(), item.name.clone());
            copy_link(menu.item(menu_item(tr("Sender starten"), "dot.radiowaves.left.and.right").on_click(move |_, _, cx| player.update(cx, |p, cx| p.play_station(item.clone(), cx)))), link, &name)
        }
        Kind::Artist => {
            let menu = pin_entry(menu, item, &ctx.library, cx);
            let (lib, id) = (ctx.library.clone(), item.catalog_id.clone().unwrap_or_else(|| item.id.clone()));
            copy_link(menu.item(menu_item(tr("Favorit:in"), "star").on_click(move |_, _, cx| lib.update(cx, |l, cx| l.favourite_item("artists", id.clone(), cx)))), link, &item.name)
        }
        Kind::Song => {
            let (player, it) = (ctx.player.clone(), item.clone());
            menu.item(menu_item(tr("Wiedergabe"), "play").on_click(move |_, _, cx| {
                let t = Track { id: it.id.clone(), catalog_id: it.catalog_id.clone(), title: it.name.clone(), artist: it.subtitle.clone(), artwork: it.artwork.clone(), ..Default::default() };
                player.update(cx, |p, cx| p.play(Arc::new(vec![t]), 0, cx));
            }))
        }
        Kind::Album | Kind::Playlist => {
            let play = |how: How| {
                let (ctx, item) = (ctx.clone(), item.clone());
                move |_: &ClickEvent, _: &mut Window, cx: &mut App| play_item(&ctx, &item, how, cx)
            };
            let menu = menu
                .item(menu_item(tr("Wiedergabe"), "play").on_click(play(How::Play)))
                .item(menu_item(tr("Zufällige Wiedergabe"), "shuffle").on_click(play(How::Shuffle)))
                .separator()
                .item(menu_item(tr("Nächster Titel"), "list.bullet").on_click(play(How::Next)))
                .item(menu_item(tr("Zuletzt wiedergeben"), "list.bullet").on_click(play(How::Later)))
                .separator();
            copy_link(collection_items(menu, item, ctx, window, cx), link, &item.name)
        }
        _ => menu,
    }
}

/// Library / playlist / favourite entries shared by card menus and the toolbar "…" of a page.
fn collection_items(menu: PopupMenu, item: &Item, ctx: &Ctx, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let menu = pin_entry(menu, item, &ctx.library, cx);
    let menu = if item.library {
        menu
    } else {
        let (lib, it) = (ctx.library.clone(), item.clone());
        menu.item(menu_item(tr("Zur Mediathek hinzufügen"), "plus").on_click(move |_, _, cx| {
            let ty = if it.kind == Kind::Album { "albums" } else { "playlists" };
            lib.update(cx, |l, cx| l.add_to_library(ty, it.id.clone(), cx));
        }))
    };
    let it = item.clone();
    let menu = add_to_playlist_submenu(menu, ctx, Rc::new(move |c, cx, f| with_tracks(c, &it, cx, move |t, cx| f(t.to_vec(), cx))), window, cx);
    let catalog = if item.library { item.catalog_id.clone() } else { Some(item.id.clone()) };
    let ty = match item.kind {
        Kind::Album => "albums",
        _ => "playlists",
    };
    let menu = match catalog {
        Some(id) => {
            let (lib1, lib2, id2) = (ctx.library.clone(), ctx.library.clone(), id.clone());
            menu.item(menu_item(tr("Favorit:in"), "star").on_click(move |_, _, cx| lib1.update(cx, |l, cx| l.favourite_item(ty, id.clone(), cx))))
                .item(menu_item(tr("Weniger vorschlagen"), "hand.thumbsdown").on_click(move |_, _, cx| lib2.update(cx, |l, cx| l.dislike(ty, id2.clone(), cx))))
        }
        None => menu,
    };
    if item.library && item.can_edit && item.kind == Kind::Playlist {
        playlist_edit_items(menu.separator(), item, &ctx.library)
    } else {
        menu
    }
}

/// The toolbar "…" menu of a playlist/album page.
pub fn collection_menu(menu: PopupMenu, item: &Item, ctx: &Ctx, window: &mut Window, cx: &mut Context<PopupMenu>) -> PopupMenu {
    let link = ctx.library.read(cx).item_url(item);
    copy_link(collection_items(menu, item, ctx, window, cx), link, &item.name)
}

/// "Rename …" / "Delete …" for an editable library playlist (header menu and sidebar).
pub fn playlist_edit_items(menu: PopupMenu, item: &Item, library: &Entity<Library>) -> PopupMenu {
    let (lib1, lib2, id1, id2, name1, name2) = (library.clone(), library.clone(), item.id.clone(), item.id.clone(), item.name.clone(), item.name.clone());
    menu.item(PopupMenuItem::new(tr("Umbenennen …")).on_click(move |_, window, cx| {
        let (lib, id) = (lib1.clone(), id1.clone());
        crate::dialogs::prompt(tr("Playlist umbenennen"), tr("Umbenennen"), &name1, window, cx, move |name, cx| lib.update(cx, |l, cx| l.rename_playlist(id.clone(), name, cx)));
    }))
    .item(PopupMenuItem::new(tr("Löschen …")).on_click(move |_, window, cx| {
        let (lib, id) = (lib2.clone(), id2.clone());
        crate::dialogs::confirm(tr("Playlist löschen?"), trf("„{}“ wird aus deiner Mediathek gelöscht.", &name2), "Löschen", window, cx, move |cx| {
            lib.update(cx, |l, cx| l.delete_playlist(id.clone(), cx))
        });
    }))
}

/// A "Browse Categories" tile: the category's 16:9 artwork, name at the bottom left.
fn category_tile(i: usize, item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> impl IntoElement {
    let h = (w * 9. / 16.).round();
    let fw = fetch_px(w);
    // Cut from the top of the square artwork like the web player (Apple's smart crop cuts heads),
    // to the tile's exact shape so its rounded corners are the image's corners.
    let src = item.artwork.as_deref().and_then(|a| images::image_anchored(a, fw, fw * 9 / 16, cx));
    let bg = item.bg_color.as_deref().and_then(crate::ui::hex).unwrap_or(color::hover());
    // Apple writes "Apple Music\u{a0}Rock" with a no-break space on some tiles.
    let name = item.name.replace('\u{a0}', " ").trim_start_matches("Apple Music ").to_string();
    let (app, id, title) = (ctx.app.clone(), item.id.clone(), name.clone());
    div()
        .id(("category", i))
        .relative()
        .w(u(w))
        .h(u(h))
        .flex_none()
        .rounded(u(10.))
        .bg(bg)
        .cursor_pointer()
        .when_some(src, |d, a| d.child(img(a).size_full().rounded(u(10.)).object_fit(ObjectFit::Cover)))
        .child(div().absolute().inset_0().rounded(u(10.)).border_1().border_color(white().opacity(0.12)))
        .child(div().absolute().left(u(13.)).bottom(u(11.)).right(u(13.)).truncate().text_size(u(15.)).font_weight(FontWeight::BOLD).text_color(white()).child(name))
        .on_click(move |_, _, cx| {
            let _ = app.update(cx, |app, cx| app.navigate(Route::Category { id: id.clone(), name: title.clone() }, cx));
        })
}

// ── Dates ──────────────────────────────────────────────────────────────────────────────────

const WEEKDAYS: [&str; 7] = ["Montag", "Dienstag", "Mittwoch", "Donnerstag", "Freitag", "Samstag", "Sonntag"];

/// Days since 1970-01-01 of a calendar date (Howard Hinnant's days_from_civil).
fn days(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

/// "2025-02-21…" -> (2025, 2, 21)
fn ymd(s: &str) -> Option<(i64, i64, i64)> {
    let mut it = s.get(..10)?.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, d) = (it.next()??, it.next()??, it.next()??);
    (1..=12).contains(&m).then_some((y, m, d))
}

fn today() -> i64 {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
    (secs / 86_400) as i64
}

/// "21. Februar 2025"
fn long_date(s: &str) -> Option<String> {
    let (y, m, d) = ymd(s)?;
    Some(crate::i18n::date(y, m, d, false))
}

/// "2. Okt. 2026"
fn short_date(s: &str) -> Option<String> {
    let (y, m, d) = ymd(s)?;
    Some(crate::i18n::date(y, m, d, true))
}

/// tr("Heute aktualisiert"), "Freitag aktualisiert", "Aktualisiert: 3. März 2025".
fn updated(s: &str, today: i64) -> Option<String> {
    let (y, m, d) = ymd(s)?;
    let day = days(y, m, d);
    Some(match today - day {
        0 => tr("Heute aktualisiert").into(),
        1 => tr("Gestern aktualisiert").into(),
        2..=6 => trf("{} aktualisiert", tr(WEEKDAYS[(day + 3).rem_euclid(7) as usize])),
        _ => trf("Aktualisiert: {}", &long_date(s)?),
    })
}

/// "10 Titel, 39 Minuten", "400 Titel, 20 Stunden, 49 Minuten".
fn count_line(n: usize, ms: u64) -> String {
    let min = ms / 60_000;
    let unit = |v: u64, one: &'static str, many: &'static str| format!("{v} {}", tr(if v == 1 { one } else { many }));
    let time = if min >= 60 { format!("{}, {}", unit(min / 60, tr("Stunde"), tr("Stunden")), unit(min % 60, tr("Minute"), tr("Minuten"))) } else { unit(min, tr("Minute"), tr("Minuten")) };
    format!("{}, {time}", trf("{} Titel", &n.to_string()))
}

#[cfg(test)]
mod tests {
    use super::{SortKey, arrange, count_line, days, long_date, updated};
    use crate::api::Track;
    use std::sync::Arc;

    fn t(title: &str, artist: &str, ms: u64) -> Track {
        Track { id: title.into(), title: title.into(), artist: artist.into(), duration_ms: ms, ..Default::default() }
    }

    #[test]
    fn sorts() {
        let list = Arc::new(vec![t("b", "Zed", 3), t("A", "amy", 1), t("c", "Bob", 2)]);
        assert!(Arc::ptr_eq(&arrange(&list, (SortKey::Default, false)), &list));
        let titles = |l: Arc<Vec<Track>>| l.iter().map(|t| t.title.clone()).collect::<Vec<_>>();
        assert_eq!(titles(arrange(&list, (SortKey::Title, false))), ["A", "b", "c"]);
        assert_eq!(titles(arrange(&list, (SortKey::Duration, true))), ["b", "c", "A"]);
    }

    #[test]
    fn dates() {
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(long_date("2025-02-21T00:00:00Z").as_deref(), Some("21. Februar 2025"));
        let today = days(2026, 12, 6);
        assert_eq!(updated("2026-12-04", today).as_deref(), Some("Freitag aktualisiert"));
        assert_eq!(updated("2026-12-06", today).as_deref(), Some("Heute aktualisiert"));
        assert_eq!(count_line(10, 39 * 60_000), "10 Titel, 39 Minuten");
        assert_eq!(count_line(1, 3 * 60_000 + 20_000), "1 Titel, 3 Minuten");
        assert_eq!(count_line(400, (20 * 60 + 49) * 60_000), "400 Titel, 20 Stunden, 49 Minuten");
    }
}
