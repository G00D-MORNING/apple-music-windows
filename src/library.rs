//! Everything the app shows. Each page renders from the disk cache immediately; the API refreshes
//! it in the background (stale-while-revalidate), so no click ever waits on the network.

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

use anyhow::Result;
use gpui_kit::{Context, Task};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::api::{Api, Item, Kind, Track, cache_read, cache_write, data, items, tracks};


#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub artwork: Option<String>,
}

/// How a shelf is drawn, after the web player's section types.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShelfStyle {
    /// Square covers, 6 per row at full width.
    Covers,
    /// Bigger squares, 5 per row ("Richtungsweisende Alben").
    Large,
    /// Wide hero cards with a label above (top of New and Radio).
    Feature,
    /// Tall 3:4 cards with text on the artwork (Home's top picks).
    Tall,
    /// 16:9 cards (music videos, Spotlight).
    Wide,
    /// Square tiles without captions (live radio).
    Live,
    /// Round images (artists).
    Round,
    /// Song rows in columns (Top Songs).
    Songs,
    /// Radio episodes as rows with a big thumbnail.
    Episodes,
    /// Large result cards in a 3-column grid (top search results).
    Top,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Shelf {
    pub title: String,
    pub style: ShelfStyle,
    pub items: Vec<Item>,
    pub tracks: Vec<Track>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct ArtistPage {
    pub name: String,
    /// Square artist photo (info sheet), birth date, origin, genre.
    #[serde(default)]
    pub photo: Option<String>,
    #[serde(default)]
    pub born: String,
    #[serde(default)]
    pub origin: String,
    #[serde(default)]
    pub genre: String,
    /// Animated hero (HLS playlist), when Apple has one.
    #[serde(default)]
    pub motion: Option<String>,
    /// Wide hero image (editorial banner), falls back to the artist photo.
    pub hero: Option<String>,
    pub hero_color: Option<String>,
    /// The artist's name as a logo image, if Apple has one.
    pub logo: Option<String>,
    pub bio: String,
    pub latest: Option<Item>,
    pub top_songs: Vec<Track>,
    pub shelves: Vec<Shelf>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub text: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Page {
    Shelves(Vec<Shelf>),
    Artist(ArtistPage),
    Tracks(Vec<Track>),
    Items(Vec<Item>),
    Lyrics(Vec<Line>),
}

/// Recent searches, shown on the empty search page like the Mac app's "Recently Searched".
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct History {
    pub terms: Vec<String>,
    pub items: Vec<Item>,
}

const HISTORY_TERMS: usize = 8;
const HISTORY_ITEMS: usize = 12;

pub struct Library {
    api: Option<Api>,
    /// The first refresh after connecting (playlists, Favourite Songs) is still running.
    pub loading: bool,
    pub history: History,
    /// Pages/collections whose last fetch failed (the UI offers "Try Again" instead of spinning).
    failed: HashSet<String>,
    pub playlists: Vec<Item>,
    pub pins: Vec<Item>,
    pub recent: Vec<Item>,
    pub profile: Profile,
    tracks: HashMap<String, Arc<Vec<Track>>>,
    pages: HashMap<String, Arc<Page>>,
    /// Catalog items seen on any page, so their pages can be opened.
    known: HashMap<String, Item>,
    /// Keys already refreshed from the API (or in flight) this session.
    fresh: HashSet<String>,
    /// Albums/playlists/artists starred this session (Apple has no cheap "is favourite" lookup).
    starred: HashSet<String>,
    /// Catalog items added to the library this session (their "+" turns into a check).
    added: HashSet<String>,
    /// Languages the storefront has Apple's texts in ("de-DE", "en-GB").
    languages: Vec<String>,
}

impl Library {
    pub fn new() -> Self {
        let playlists: Vec<Item> = cache_read("playlists-v3").unwrap_or_default();
        // Favourite Songs from disk at once: every star in the app is drawn from it.
        let mut tracks = HashMap::new();
        if let Some(fav) = playlists.iter().find(|p| p.fixed)
            && let Some(list) = cache_read::<Vec<Track>>(&format!("tracks-{}", fav.id))
        {
            tracks.insert(fav.id.clone(), Arc::new(list));
        }
        Self {
            api: None,
            loading: false,
            history: cache_read("search-history").unwrap_or_default(),
            failed: HashSet::new(),
            playlists,
            pins: cache_read("pins-v2").unwrap_or_default(),
            recent: cache_read("recent-v2").unwrap_or_default(),
            profile: cache_read("profile").unwrap_or_default(),
            tracks,
            pages: HashMap::new(),
            known: HashMap::new(),
            fresh: HashSet::new(),
            starred: HashSet::new(),
            added: HashSet::new(),
            languages: Vec::new(),
        }
    }

    /// Apple's texts (shelf titles, notes, genres) follow the app language where the storefront
    /// has it; the open pages are fetched again in it.
    pub fn set_language(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.as_mut() else { return };
        let lang = content_language(&self.languages, crate::i18n::code());
        if api.lang == lang {
            return;
        }
        api.lang = lang;
        self.fresh.clear();
        let keys: Vec<String> = self.pages.keys().filter(|k| !k.contains("search:") && !k.starts_with("lyrics:") && !k.starts_with("songalbum:")).cloned().collect();
        for key in keys {
            self.load(&key, cx);
        }
    }

    /// Apple's "Favourite Songs" playlist (localized name, so found by being undeletable).
    pub fn favourites(&self) -> Option<&Item> {
        self.playlists.iter().find(|p| p.fixed)
    }

    pub fn editable_playlists(&self) -> Vec<Item> {
        self.playlists.iter().filter(|p| p.can_edit && !p.fixed).cloned().collect()
    }

    pub fn find(&self, id: &str) -> Option<&Item> {
        self.playlists.iter().chain(&self.pins).chain(&self.recent).find(|i| i.id == id).or_else(|| self.known.get(id))
    }

    pub fn remember(&mut self, item: &Item) {
        self.known.entry(item.id.clone()).or_insert_with(|| item.clone());
    }

    pub fn tracks(&self, id: &str) -> Option<Arc<Vec<Track>>> {
        self.tracks.get(id).cloned()
    }

    pub fn page(&self, key: &str) -> Option<Arc<Page>> {
        self.pages.get(key).cloned()
    }

    pub fn failed(&self, key: &str) -> bool {
        self.failed.contains(key)
    }

    /// Forget a failed fetch so the next `open`/`load` tries again.
    pub fn retry(&mut self, key: &str) {
        self.failed.remove(key);
        self.fresh.remove(key);
    }

    pub fn record_search(&mut self, term: &str) {
        let h = &mut self.history;
        h.terms.retain(|t| !t.eq_ignore_ascii_case(term));
        h.terms.insert(0, term.to_string());
        h.terms.truncate(HISTORY_TERMS);
        cache_write("search-history", &self.history);
    }

    pub fn record_item(&mut self, item: &Item) {
        let h = &mut self.history;
        h.items.retain(|i| i.id != item.id);
        h.items.insert(0, item.clone());
        h.items.truncate(HISTORY_ITEMS);
        cache_write("search-history", &self.history);
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.history = History::default();
        cache_write("search-history", &self.history);
        cx.notify();
    }

    /// A collection was opened: show the cached copy now, refresh it first in line.
    pub fn open(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.tracks.contains_key(id) {
            if let Some(cached) = cache_read::<Vec<Track>>(&format!("tracks-{id}")) {
                self.tracks.insert(id.into(), Arc::new(cached));
            }
        }
        if let Some(item) = self.find(id).cloned() {
            self.refresh_item(&item, cx);
            // Detach: dropping a GPUI task cancels it, which left pages stuck on "Lädt …".
            if let Some(task) = self.refresh_tracks(item, cx) {
                task.detach();
            }
        }
    }

    /// Full details of a playlist/album (page color, description, release date, copyright),
    /// which list endpoints leave out. Cached, so the page color is there instantly next time.
    pub fn refresh_item(&mut self, item: &Item, cx: &mut Context<Self>) {
        // item4: cached with the animated cover and its color.
        let key = format!("item4-{}", item.id);
        if !self.fresh.insert(key.clone()) {
            return;
        }
        if let Some(cached) = cache_read::<Item>(&key) {
            self.upsert(cached);
        }
        let Some(api) = self.api.clone() else {
            self.fresh.remove(&key);
            return;
        };
        let ty = match item.kind {
            Kind::Playlist => "playlists",
            Kind::Album => "albums",
            _ => return,
        };
        let path = if item.library {
            format!("/v1/me/library/{ty}/{}?include=catalog", item.id)
        } else {
            api.catalog(&format!("/{ty}/{}?extend=editorialArtwork,editorialVideo", item.id))
        };
        cx.spawn(async move |this, cx| {
            let Ok(v) = api.get(&path).await else { return };
            let d = &v["data"][0];
            let Some(mut full) = Item::from_api(d) else { return };
            // Library items: the catalog version has Apple's page color, curator and notes. A
            // subscribed playlist names its catalog twin only by id (playParams.globalId).
            let mut catalog = Item::from_api(&d["relationships"]["catalog"]["data"][0]);
            // The relationship lacks the animated cover (and its color), so fetch the catalog item.
            if full.library
                && let Some(id) = full.catalog_id.clone().filter(|id| !id.starts_with("pl.u-"))
                && let Ok(c) = api.get(&api.catalog(&format!("/{ty}/{id}?extend=editorialArtwork,editorialVideo"))).await
                && let Some(c) = Item::from_api(&c["data"][0])
            {
                catalog = Some(c);
            }
            if let Some(c) = catalog {
                // The web player uses the catalog color even when the library copy has its own.
                full.bg_color = c.bg_color.or(full.bg_color);
                full.motion = full.motion.or(c.motion);
                for (mine, theirs) in [
                    (&mut full.subtitle, c.subtitle),
                    (&mut full.description, c.description),
                    (&mut full.genre, c.genre),
                    (&mut full.date, c.date),
                    (&mut full.copyright, c.copyright),
                ] {
                    if mine.is_empty() {
                        *mine = theirs;
                    }
                }
            }
            // Your own playlists: Apple has no color for them, so take the cover's.
            if full.bg_color.is_none()
                && let Some(art) = full.artwork.clone()
            {
                full.bg_color = crate::images::dominant_hex(api.http(), &art).await;
            }
            cache_write(&key, &full);
            let _ = this.update(cx, |this, cx| {
                this.upsert(full);
                cx.notify();
            });
        })
        .detach();
    }

    /// Replace an item everywhere it is listed.
    fn upsert(&mut self, item: Item) {
        for list in [&mut self.playlists, &mut self.pins, &mut self.recent] {
            for i in list.iter_mut().filter(|i| i.id == item.id) {
                // Keep the list's own name (a rename shows before the API catches up).
                *i = Item { name: i.name.clone(), ..item.clone() };
            }
        }
        self.known.insert(item.id.clone(), item);
    }

    /// A page was opened: cached copy now, fresh copy from the API in the background.
    pub fn load(&mut self, key: &str, cx: &mut Context<Self>) {
        let cacheable = !key.contains("search:");
        if !self.pages.contains_key(key) && cacheable {
            // page2: cache format of the new shelf styles.
            if let Some(page) = cache_read::<Page>(&format!("page2-{key}")) {
                self.index(&page);
                self.pages.insert(key.into(), Arc::new(page));
            }
        }
        let Some(api) = self.api.clone() else { return };
        if !self.fresh.insert(key.to_string()) {
            return;
        }
        let key = key.to_string();
        self.failed.remove(&key);
        cx.spawn(async move |this, cx| {
            let result = fetch_page(&api, &key).await;
            let _ = this.update(cx, |this, cx| {
                match result {
                    Ok(page) => {
                        if cacheable {
                            cache_write(&format!("page2-{key}"), &page);
                        }
                        this.index(&page);
                        this.pages.insert(key, Arc::new(page));
                    }
                    Err(err) => {
                        eprintln!("library: page {key}: {err:#}");
                        this.fresh.remove(&key);
                        this.failed.insert(key);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn index(&mut self, page: &Page) {
        let mut add = |items: &[Item]| {
            for item in items {
                self.known.entry(item.id.clone()).or_insert_with(|| item.clone());
            }
        };
        match page {
            Page::Shelves(shelves) => shelves.iter().for_each(|s| add(&s.items)),
            Page::Artist(a) => {
                a.shelves.iter().for_each(|s| add(&s.items));
                add(a.latest.as_slice());
            }
            Page::Items(items) => add(items),
            _ => {}
        }
    }

    pub fn connect(&mut self, mut api: Api, cx: &mut Context<Self>) {
        let lang_key = format!("languages-{}", api.storefront);
        self.languages = cache_read(&lang_key).unwrap_or_default();
        api.lang = content_language(&self.languages, crate::i18n::code());
        self.api = Some(api.clone());
        // Which languages the storefront offers (cached, so later starts know at once).
        let sf = api.clone();
        cx.spawn(async move |this, cx| {
            let Ok(v) = sf.get(&format!("/v1/storefronts/{}", sf.storefront)).await else { return };
            let tags: Vec<String> = v["data"][0]["attributes"]["supportedLanguageTags"]
                .as_array()
                .map(|a| a.iter().filter_map(|t| t.as_str().map(String::from)).collect())
                .unwrap_or_default();
            cache_write(&lang_key, &tags);
            let _ = this.update(cx, |this, cx| {
                this.languages = tags;
                this.set_language(cx);
            });
        })
        .detach();
        // Pages opened before the login finished, plus every sidebar page, so no click waits.
        let mut keys: Vec<String> = self.pages.keys().cloned().collect();
        // Sidebar pages never fetched before, so their first click doesn't wait (later starts
        // show them from disk and refresh them when opened).
        let first_time = ["home", "new", "radio", "categories", "lib:albums", "lib:artists", "lib:songs", "lib:videos"]
            .into_iter()
            .filter(|k| crate::api::cache_read::<serde_json::Value>(&format!("page2-{k}")).is_none());
        keys.extend(first_time.map(String::from));
        for key in keys {
            self.load(&key, cx);
        }
        self.refresh_list("pins-v2", "/v1/me/library/pins".into(), true, cx);
        // Recently added is endless; the newest page is what the page shows.
        self.refresh_list("recent-v2", "/v1/me/library/recently-added?limit=25".into(), false, cx);
        self.refresh_profile(cx);
        self.loading = true;
        // Favourite Songs first, before anything else queues up: every star depends on it. Its id
        // is known from the last start; the first start waits for the playlist list.
        let early = self.favourites().cloned().and_then(|f| self.refresh_tracks(f, cx));
        cx.spawn(async move |this, cx| {
            let result: Result<()> = async {
                let playlists = items(&api.get_all("/v1/me/library/playlists").await?);
                cache_write("playlists-v3", &playlists);
                let late = this.update(cx, |this, cx| {
                    this.playlists = playlists.clone();
                    cx.notify();
                    this.favourites().cloned().and_then(|f| this.refresh_tracks(f, cx))
                })?;
                for task in [early, late].into_iter().flatten() {
                    task.await;
                }
                // Then page colors and details for the sidebar's playlists (one small request
                // each). Their songs load when a playlist is opened (shown from disk meanwhile).
                this.update(cx, |this, cx| playlists.iter().for_each(|p| this.refresh_item(p, cx)))?;
                Ok(())
            }
            .await;
            if let Err(err) = result {
                eprintln!("library: refresh failed: {err:#}");
            }
            let _ = this.update(cx, |this, cx| {
                this.loading = false;
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_list(&mut self, key: &'static str, path: String, all: bool, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        cx.spawn(async move |this, cx| {
            let result = if all { api.get_all(&path).await } else { api.get(&path).await.map(|v| data(&v)) };
            match result {
                Ok(raw) => {
                    let list = items(&raw);
                    cache_write(key, &list);
                    let _ = this.update(cx, |this, cx| {
                        match key {
                            "pins-v2" => this.pins = list,
                            _ => this.recent = list,
                        }
                        cx.notify();
                    });
                }
                Err(err) => eprintln!("library: {key}: {err:#}"),
            }
        })
        .detach();
    }

    fn refresh_profile(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        cx.spawn(async move |this, cx| {
            let Ok(v) = api.get("/v1/me/social/profile").await else { return };
            let a = &v["data"][0]["attributes"];
            let profile = Profile {
                name: a["name"].as_str().unwrap_or_default().into(),
                artwork: a["artwork"]["url"].as_str().map(Into::into),
            };
            cache_write("profile", &profile);
            let _ = this.update(cx, |this, cx| {
                this.profile = profile;
                cx.notify();
            });
        })
        .detach();
    }

    fn refresh_tracks(&mut self, item: Item, cx: &mut Context<Self>) -> Option<Task<()>> {
        let api = self.api.clone()?;
        let path = item.tracks_path(&api)?;
        if !self.fresh.insert(item.id.clone()) {
            return None;
        }
        self.failed.remove(&item.id);
        Some(cx.spawn(async move |this, cx| {
            let result = api.get_all(&path).await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(raw) => {
                    let list = tracks(&raw);
                    cache_write(&format!("tracks-{}", item.id), &list);
                    this.tracks.insert(item.id, Arc::new(list));
                    cx.notify();
                }
                Err(err) => {
                    eprintln!("library: tracks of {}: {err:#}", item.id);
                    this.fresh.remove(&item.id); // retry next time it is opened
                    this.failed.insert(item.id);
                    cx.notify();
                }
            });
        }))
    }

    /// Songs of a collection, from memory/disk if known, else fetched (for "Play" on a card).
    /// All songs of the library (the Songs page's list): from memory, from disk, or from Apple.
    pub fn library_songs(&mut self, cx: &mut Context<Self>) -> Task<Option<Arc<Vec<Track>>>> {
        // Reads the disk copy at once when there is one (and refreshes it).
        self.load("lib:songs", cx);
        if let Some(Page::Tracks(t)) = self.page("lib:songs").as_deref() {
            return Task::ready(Some(Arc::new(t.clone())));
        }
        let Some(api) = self.api.clone() else { return Task::ready(None) };
        cx.spawn(async move |_, _| match fetch_page(&api, "lib:songs").await.ok()? {
            Page::Tracks(t) => Some(Arc::new(t)),
            _ => None,
        })
    }

    pub fn tracks_of(&mut self, item: &Item, cx: &mut Context<Self>) -> Task<Option<Arc<Vec<Track>>>> {
        self.remember(item);
        if let Some(t) = self.tracks(&item.id) {
            return Task::ready(Some(t));
        }
        if let Some(cached) = cache_read::<Vec<Track>>(&format!("tracks-{}", item.id)) {
            let t = Arc::new(cached);
            self.tracks.insert(item.id.clone(), t.clone());
            return Task::ready(Some(t));
        }
        let (Some(api), id) = (self.api.clone(), item.id.clone()) else { return Task::ready(None) };
        let Some(path) = item.tracks_path(&api) else { return Task::ready(None) };
        cx.spawn(async move |this, cx| {
            let list = Arc::new(tracks(&api.get_all(&path).await.ok()?));
            cache_write(&format!("tracks-{id}"), &*list);
            let _ = this.update(cx, |this, _| this.tracks.insert(id, list.clone()));
            Some(list)
        })
    }

    // ── Writes ─────────────────────────────────────────────────────────────────────────────

    fn write(&self, what: &'static str, cx: &mut Context<Self>, f: impl AsyncFnOnce(Api) -> Result<Value> + 'static, after: impl FnOnce(&mut Self, &mut Context<Self>) + 'static) {
        let Some(api) = self.api.clone() else { return };
        cx.spawn(async move |this, cx| match f(api).await {
            Ok(_) => _ = this.update(cx, |this, cx| after(this, cx)),
            Err(err) => eprintln!("library: {what}: {err:#}"),
        })
        .detach();
    }

    /// Re-fetch a collection's songs (after it was changed).
    fn invalidate(&mut self, id: &str, cx: &mut Context<Self>) {
        self.fresh.remove(id);
        if let Some(item) = self.find(id).cloned() {
            // Detach: dropping a GPUI task cancels it, which left pages stuck on "Lädt …".
            if let Some(task) = self.refresh_tracks(item, cx) {
                task.detach();
            }
        }
    }

    pub fn add_to_playlist(&mut self, playlist: String, songs: Vec<Track>, cx: &mut Context<Self>) {
        let body = json!({"data": songs.iter().map(Track::resource).collect::<Vec<_>>()});
        let path = format!("/v1/me/library/playlists/{playlist}/tracks");
        self.write("add to playlist", cx, async move |api| api.post(&path, Some(body)).await, move |this, cx| {
            this.invalidate(&playlist, cx)
        });
    }

    /// Star a song (it lands in Favourite Songs), like the Mac app's "Favorite".
    pub fn favourite(&mut self, song: &Track, on: bool, cx: &mut Context<Self>) {
        // Until Favourite Songs is known, a star that looks empty may be a favourite: a click
        // then would take it away.
        let Some(id) = song.catalog_id.clone().filter(|_| self.favourites_known()) else { return };
        if let Some(fav) = self.favourites().map(|f| f.id.clone()) {
            let mut list: Vec<Track> = self.tracks.get(&fav).map(|l| l.to_vec()).unwrap_or_default();
            list.retain(|t| t.play_id() != song.play_id());
            if on {
                list.insert(0, song.clone());
            }
            self.tracks.insert(fav, Arc::new(list));
            cx.notify();
        }
        let path = format!("/v1/me/favorites?ids[songs]={id}");
        self.write(
            "favourite",
            cx,
            async move |api| if on { api.post(&path, None).await } else { api.delete(&path).await },
            |this, cx| {
                if let Some(fav) = this.favourites().map(|f| f.id.clone()) {
                    this.invalidate(&fav, cx);
                }
            },
        );
    }

    /// "Weniger vorschlagen": a dislike rating.
    pub fn dislike(&mut self, ty: &'static str, catalog_id: String, cx: &mut Context<Self>) {
        let path = format!("/v1/me/ratings/{ty}/{catalog_id}");
        let body = json!({"type": "rating", "attributes": {"value": -1}});
        self.write("dislike", cx, async move |api| api.request_json(gpui_kit::http_client::Method::PUT, &path, body).await, |_, _| {});
    }

    /// Favourite an album, playlist or artist (the star on their pages).
    pub fn favourite_item(&mut self, ty: &'static str, catalog_id: String, cx: &mut Context<Self>) {
        self.starred.insert(catalog_id.clone());
        cx.notify();
        let path = format!("/v1/me/favorites?ids[{ty}]={catalog_id}");
        self.write("favourite", cx, async move |api| api.post(&path, None).await, |_, _| {});
    }

    pub fn is_starred(&self, catalog_id: &str) -> bool {
        self.starred.contains(catalog_id)
    }

    /// "Aus Mediathek löschen" for a library song.
    pub fn delete_song(&mut self, song: &Track, cx: &mut Context<Self>) {
        let id = song.id.clone();
        for list in self.tracks.values_mut() {
            if list.iter().any(|t| t.id == id) {
                *list = Arc::new(list.iter().filter(|t| t.id != id).cloned().collect());
            }
        }
        // Gone from the library pages and searches at once, not only after the next visit
        // (Apple's library API lags behind for a while, so no re-fetch).
        for (key, page) in self.pages.iter_mut() {
            let hit = match &**page {
                Page::Tracks(list) => list.iter().any(|t| t.id == id),
                Page::Shelves(shelves) => shelves.iter().any(|s| s.tracks.iter().any(|t| t.id == id)),
                _ => false,
            };
            if !hit {
                continue;
            }
            let mut p = (**page).clone();
            match &mut p {
                Page::Tracks(list) => list.retain(|t| t.id != id),
                Page::Shelves(shelves) => shelves.iter_mut().for_each(|s| s.tracks.retain(|t| t.id != id)),
                _ => {}
            }
            if !key.contains("search:") {
                cache_write(&format!("page2-{key}"), &p);
            }
            *page = Arc::new(p);
        }
        cx.notify();
        let path = format!("/v1/me/library/songs/{id}");
        self.write("delete song", cx, async move |api| api.delete(&path).await, |_, _| {});
    }

    pub fn is_pinned(&self, id: &str) -> bool {
        self.pins.iter().any(|p| p.id == id)
    }

    /// Pin or unpin a library item in the sidebar ("Angepinnt"; Apple allows six).
    pub fn set_pinned(&mut self, item: Item, on: bool, cx: &mut Context<Self>) {
        // The sidebar changes at once; the refresh afterwards corrects it if Apple refused.
        self.pins.retain(|p| p.id != item.id);
        if on {
            self.pins.push(item.clone());
        }
        cx.notify();
        let Some(api) = self.api.clone() else { return };
        let path = format!("/v1/me/library/pins/{}", item.id);
        cx.spawn(async move |this, cx| {
            let result = if on { api.post(&path, None).await } else { api.delete(&path).await };
            if let Err(err) = result {
                eprintln!("library: pin: {err:#}");
            }
            let _ = this.update(cx, |this, cx| this.refresh_list("pins-v2", "/v1/me/library/pins".into(), true, cx));
        })
        .detach();
    }

    pub fn in_library(&self, catalog_id: &str) -> bool {
        self.added.contains(catalog_id)
    }

    /// Shareable music.apple.com link of an album/playlist/artist/station.
    pub fn item_url(&self, item: &Item) -> Option<String> {
        let ty = match item.kind {
            Kind::Album => "album",
            Kind::Playlist => "playlist",
            Kind::Artist => "artist",
            Kind::Station => "station",
            _ => return None,
        };
        let id = if item.library { item.catalog_id.as_ref()? } else { &item.id };
        Some(format!("https://music.apple.com/{}/{ty}/{id}", self.api.as_ref()?.storefront))
    }

    pub fn add_to_library(&mut self, ty: &'static str, catalog_id: String, cx: &mut Context<Self>) {
        self.added.insert(catalog_id.clone());
        cx.notify();
        let path = format!("/v1/me/library?ids[{ty}]={catalog_id}");
        self.write("add to library", cx, async move |api| api.post(&path, None).await, |_, _| {});
    }

    /// Shareable music.apple.com link of a catalog song.
    pub fn song_url(&self, song: &Track) -> Option<String> {
        Some(format!("https://music.apple.com/{}/song/{}", self.api.as_ref()?.storefront, song.catalog_id.as_ref()?))
    }

    /// Whether the stars can be trusted: Favourite Songs is loaded (or there is none).
    pub fn favourites_known(&self) -> bool {
        match self.favourites() {
            Some(f) => self.tracks.contains_key(&f.id),
            None => !self.loading && self.api.is_some(),
        }
    }

    /// Whether a song is starred, i.e. in Favourite Songs.
    pub fn is_favourite(&self, song: &Track) -> bool {
        let Some(fav) = self.favourites().and_then(|f| self.tracks.get(&f.id)) else { return false };
        fav.iter().any(|t| t.play_id() == song.play_id())
    }

    /// Re-fetch the playlist list (after creating/renaming/deleting one).
    fn refresh_playlists(&mut self, cx: &mut Context<Self>) {
        let Some(api) = self.api.clone() else { return };
        cx.spawn(async move |this, cx| {
            match api.get_all("/v1/me/library/playlists").await {
                Ok(raw) => {
                    let list = items(&raw);
                    cache_write("playlists-v3", &list);
                    let _ = this.update(cx, |this, cx| {
                        this.playlists = list;
                        cx.notify();
                    });
                }
                Err(err) => eprintln!("library: playlists: {err:#}"),
            }
        })
        .detach();
    }

    pub fn create_playlist(&mut self, name: String, songs: Vec<Track>, cx: &mut Context<Self>) {
        let body = json!({
            "attributes": {"name": name, "description": "", "isPublic": false},
            "relationships": {"tracks": {"data": songs.iter().map(Track::resource).collect::<Vec<_>>()}},
        });
        self.write("create playlist", cx, async move |api| api.post("/v1/me/library/playlists", Some(body)).await, |this, cx| {
            this.refresh_playlists(cx)
        });
    }

    pub fn rename_playlist(&mut self, id: String, name: String, cx: &mut Context<Self>) {
        // Optimistic: the sidebar shows the new name right away.
        if let Some(p) = self.playlists.iter_mut().find(|p| p.id == id) {
            p.name = name.clone();
            cx.notify();
        }
        let path = format!("/v1/me/library/playlists/{id}");
        self.write(
            "rename playlist",
            cx,
            async move |api| api.request_json(gpui_kit::http_client::Method::PATCH, &path, json!({"attributes": {"name": name}})).await,
            |this, cx| this.refresh_playlists(cx),
        );
    }

    pub fn delete_playlist(&mut self, id: String, cx: &mut Context<Self>) {
        self.playlists.retain(|p| p.id != id);
        self.pins.retain(|p| p.id != id);
        cx.notify();
        let path = format!("/v1/me/library/playlists/{id}");
        self.write("delete playlist", cx, async move |api| api.delete(&path).await, |this, cx| this.refresh_playlists(cx));
    }

    /// Remove one song (by its library id) from a playlist.
    pub fn remove_from_playlist(&mut self, playlist: String, song: &Track, cx: &mut Context<Self>) {
        let song_id = song.id.clone();
        if let Some(list) = self.tracks.get(&playlist) {
            let kept: Vec<Track> = list.iter().filter(|t| t.id != song_id).cloned().collect();
            self.tracks.insert(playlist.clone(), Arc::new(kept));
            cx.notify();
        }
        let path = format!("/v1/me/library/playlists/{playlist}/tracks?ids[library-songs]={song_id}&mode=all");
        self.write("remove from playlist", cx, async move |api| api.delete(&path).await, move |this, cx| {
            this.invalidate(&playlist, cx)
        });
    }

    /// Artist and album ids of a song, for "Go to Artist/Album".
    pub fn song_links(&self, song: &Track, cx: &mut Context<Self>) -> Task<Option<(Option<Item>, Option<Item>)>> {
        let (Some(api), Some(id)) = (self.api.clone(), song.catalog_id.clone()) else { return Task::ready(None) };
        cx.spawn(async move |this, cx| {
            let v = api.get(&api.catalog(&format!("/songs/{id}?include=artists,albums"))).await.ok()?;
            let rel = &v["data"][0]["relationships"];
            let artist = Item::from_api(&rel["artists"]["data"][0]);
            let album = Item::from_api(&rel["albums"]["data"][0]);
            let _ = this.update(cx, |this, _| {
                artist.iter().chain(&album).for_each(|i| this.remember(i));
            });
            Some((artist, album))
        })
    }
}

/// The storefront's tag for an app language ("en" -> "en-GB" in Germany), or "" for its default.
/// Apple quietly falls back to the default for tags a storefront lacks, even "en-US" in Germany.
fn content_language(tags: &[String], app: &str) -> String {
    tags.iter().find(|t| t.split('-').next() == Some(app)).cloned().unwrap_or_default()
}

// ── Fetching pages ─────────────────────────────────────────────────────────────────────────

/// Query for Apple's editorial pages: wide/tall artwork and short notes for the hero cards.
const EDITORIAL: &str = "platform=web&tabs=subscriber&extend=editorialArtwork,plainEditorialNotes";

async fn fetch_page(api: &Api, key: &str) -> Result<Page> {
    let (kind, arg) = key.split_once(':').unwrap_or((key, ""));
    Ok(match kind {
        "home" => Page::Shelves(recommendations(api).await?),
        "foryou" => {
            let recs = recommendations(api).await?;
            let personal = |i: &Item| i.id.starts_with("pl.pm-") || i.kind == Kind::Station;
            Page::Shelves(
                recs.into_iter()
                    .filter(|s| s.items.iter().any(personal))
                    .map(|mut s| {
                        s.items.retain(personal);
                        s.style = ShelfStyle::Covers;
                        s
                    })
                    .collect(),
            )
        }
        // New and Radio are Apple's editorial pages; shown section by section like the web player.
        "new" => Page::Shelves(grouping(api, format!("/v1/editorial/{}/groupings?name=music&{EDITORIAL}", api.storefront)).await?),
        "radio" => Page::Shelves(grouping(api, format!("/v1/editorial/{}/groupings?name=radio&{EDITORIAL}", api.storefront)).await?),
        "search" | "libsearch" => search(api, arg, kind == "libsearch").await?,
        "artist" => Page::Artist(artist_page(api, arg).await?),
        // "Browse Categories" tiles of the search page (Apple Music curators like "Deutschrap").
        "categories" => {
            let v = api.get(&format!("/v1/recommendations/{}?name=search-landing&platform=web", api.storefront)).await?;
            let tiles: Vec<Item> = data(&v).iter().flat_map(|g| items(&data(&g["relationships"]["contents"]))).collect();
            Page::Items(tiles)
        }
        // A category: the curator's editorial grouping.
        "category" => {
            let c = api.get(&api.catalog(&format!("/apple-curators/{arg}?include=grouping&platform=web"))).await?;
            let id = c["data"][0]["relationships"]["grouping"]["data"][0]["id"].as_str().unwrap_or_default().to_string();
            Page::Shelves(grouping(api, format!("/v1/editorial/{}/groupings/{id}?{EDITORIAL}", api.storefront)).await?)
        }
        "lib" => match arg {
            "songs" => {
                let mut list = tracks(&api.get_all("/v1/me/library/songs").await?);
                list.sort_by_key(|t| t.title.to_lowercase());
                Page::Tracks(list)
            }
            "videos" => Page::Tracks(tracks(&api.get_all("/v1/me/library/music-videos").await?)),
            "albums" => {
                let mut list = items(&api.get_all("/v1/me/library/albums").await?);
                list.sort_by_key(|i| i.name.to_lowercase());
                Page::Items(list)
            }
            _ => {
                let mut list = items(&api.get_all("/v1/me/library/artists?include=catalog").await?);
                list.sort_by_key(|i| i.name.to_lowercase());
                Page::Items(list)
            }
        },
        // Albums of one library artist, newest first (right pane of "Künstler").
        "libartist" => {
            let mut list = items(&api.get_all(&format!("/v1/me/library/artists/{arg}/albums")).await?);
            list.sort_by(|a, b| b.date.cmp(&a.date));
            Page::Items(list)
        }
        // A song's album, for its animated cover in the full screen player.
        "songalbum" => Page::Items(items(&data(&api.get(&api.catalog(&format!("/songs/{arg}/albums?extend=editorialVideo"))).await?))),
        "lyrics" => {
            let v = match api.get(&api.catalog(&format!("/songs/{arg}/syllable-lyrics"))).await {
                Ok(v) => v,
                Err(_) => api.get(&api.catalog(&format!("/songs/{arg}/lyrics"))).await?,
            };
            let a = &v["data"][0]["attributes"];
            let ttml = a["ttml"].as_str().or(a["ttmlLocalizations"].as_str()).unwrap_or_default();
            Page::Lyrics(parse_ttml(ttml))
        }
        _ => anyhow::bail!("unknown page {key}"),
    })
}

fn shelf(title: &str, style: ShelfStyle, items: Vec<Item>) -> Shelf {
    Shelf { title: title.into(), style, items, tracks: Vec::new() }
}

fn songs(title: &str, style: ShelfStyle, tracks: Vec<Track>) -> Shelf {
    Shelf { title: title.into(), style, items: Vec::new(), tracks }
}

fn non_empty(shelves: Vec<Shelf>) -> Vec<Shelf> {
    shelves.into_iter().filter(|s| !s.items.is_empty() || !s.tracks.is_empty()).collect()
}

/// An editorial page (New, Radio, a category) as shelves.
async fn grouping(api: &Api, path: String) -> Result<Vec<Shelf>> {
    let v = api.get(&path).await?;
    let children = data(&v["data"][0]["relationships"]["tabs"]["data"][0]["relationships"]["children"]);
    Ok(children.iter().filter_map(section).collect())
}

/// One section of an editorial page, styled the way the web player shows that section kind.
fn section(c: &Value) -> Option<Shelf> {
    let a = &c["attributes"];
    let title = a["name"].as_str().or(a["title"].as_str()).unwrap_or_default();
    let first = |e: &Value| data(&e["relationships"]["contents"]).into_iter().next();
    let subs = data(&c["relationships"]["children"]);
    let contents = data(&c["relationships"]["contents"]);
    let (style, list): (ShelfStyle, Vec<Item>) = match a["editorialElementKind"].as_str().unwrap_or_default() {
        // Hero row: one card per element with its badge ("NEUES ALBUM") above.
        "316" => (
            ShelfStyle::Feature,
            subs.iter()
                .filter_map(|e| {
                    let mut item = Item::from_api(&first(e)?)?;
                    item.badge = e["attributes"]["designBadge"].as_str().unwrap_or_default().into();
                    Some(item)
                })
                .collect(),
        ),
        // Spotlight: editorial banners with their own artwork and caption.
        "385" => (
            ShelfStyle::Wide,
            subs.iter()
                .filter_map(|e| {
                    let mut item = Item::from_api(&first(e)?)?;
                    let ea = &e["attributes"];
                    if let Some(tag) = ea["designTag"].as_str() {
                        item.name = tag.into();
                        item.subtitle.clear();
                    }
                    if let Some(url) = ea["artwork"]["url"].as_str() {
                        item.wide = Some(url.into());
                    }
                    Some(item)
                })
                .collect(),
        ),
        // "Jetzt live": the live stations as plain tiles.
        "488" => (ShelfStyle::Live, subs.iter().filter_map(|e| Item::from_api(&first(e)?)).collect()),
        // Link lists ("Mehr entdecken") lead to web-only pages.
        "391" => return None,
        _ => match contents.first()?["type"].as_str().unwrap_or_default() {
            "songs" => return Some(songs(title, ShelfStyle::Songs, tracks(&contents))),
            "music-videos" | "uploaded-videos" => {
                // Uploaded videos (interviews, extras) can't be played by MusicKit.
                let videos: Vec<Value> = contents.into_iter().filter(|c| c["type"] == "music-videos").collect();
                return (!videos.is_empty()).then(|| songs(title, ShelfStyle::Wide, tracks(&videos)));
            }
            "stations" if contents[0]["attributes"]["airTime"].is_object() => (ShelfStyle::Episodes, items(&contents)),
            _ => (ShelfStyle::Covers, items(&contents)),
        },
    };
    (!list.is_empty()).then(|| shelf(title, style, list))
}

async fn search(api: &Api, term: &str, library: bool) -> Result<Page> {
    let term = urlencode(term);
    if library {
        let v = api
            .get(&format!(
                "/v1/me/library/search?term={term}&types=library-songs,library-albums,library-artists,library-playlists,library-music-videos&limit=25"
            ))
            .await?;
        let r = &v["results"];
        return Ok(Page::Shelves(non_empty(vec![
            songs("Titel", ShelfStyle::Songs, tracks(&data(&r["library-songs"]))),
            shelf("Künstler:innen", ShelfStyle::Round, items(&data(&r["library-artists"]))),
            shelf("Alben", ShelfStyle::Covers, items(&data(&r["library-albums"]))),
            shelf("Playlists", ShelfStyle::Covers, items(&data(&r["library-playlists"]))),
            songs("Musikvideos", ShelfStyle::Wide, tracks(&data(&r["library-music-videos"]))),
        ])));
    }
    let v = api
        .get(&api.catalog(&format!("/search?term={term}&types=songs,albums,artists,playlists,stations,music-videos&limit=20&with=topResults")))
        .await?;
    let r = &v["results"];
    Ok(Page::Shelves(non_empty(vec![
        shelf("Top-Ergebnisse", ShelfStyle::Top, items(&data(&r["topResults"])).into_iter().take(6).collect()),
        shelf("Künstler:innen", ShelfStyle::Round, items(&data(&r["artists"]))),
        shelf("Alben", ShelfStyle::Covers, items(&data(&r["albums"]))),
        songs("Titel", ShelfStyle::Songs, tracks(&data(&r["songs"]))),
        shelf("Playlists", ShelfStyle::Covers, items(&data(&r["playlists"]))),
        shelf("Sender", ShelfStyle::Covers, items(&data(&r["stations"]))),
        songs("Musikvideos", ShelfStyle::Wide, tracks(&data(&r["music-videos"]))),
    ])))
}

async fn recommendations(api: &Api) -> Result<Vec<Shelf>> {
    let v = api.get("/v1/me/recommendations?limit=20&extend=editorialArtwork,editorialVideo,plainEditorialNotes").await?;
    Ok(non_empty(
        data(&v)
            .iter()
            .map(|r| {
                let a = &r["attributes"];
                let contents = data(&r["relationships"]["contents"]);
                let hero = a["display"]["kind"] == "MusicNotesHeroShelf";
                let list = contents
                    .iter()
                    .filter(|c| c["type"] != "songs")
                    .filter_map(|c| {
                        let mut item = Item::from_api(c)?;
                        // Why it's recommended ("Neuerscheinung"), shown on the top picks.
                        item.badge = c["meta"]["reason"]["stringForDisplay"].as_str().unwrap_or_default().into();
                        Some(item)
                    })
                    .collect();
                Shelf {
                    title: a["title"]["stringForDisplay"].as_str().unwrap_or_default().into(),
                    style: if hero { ShelfStyle::Tall } else { ShelfStyle::Covers },
                    items: list,
                    tracks: tracks(&contents.into_iter().filter(|c| c["type"] == "songs").collect::<Vec<_>>()),
                }
            })
            .collect(),
    ))
}

async fn artist_page(api: &Api, id: &str) -> Result<ArtistPage> {
    // Sections in the web player's order; the API leaves out what an artist doesn't have.
    const VIEWS: &[(&str, &str, ShelfStyle)] = &[
        ("featured-albums", "Richtungsweisende Alben", ShelfStyle::Large),
        ("full-albums", "Alben", ShelfStyle::Covers),
        ("singles", "Singles und EPs", ShelfStyle::Covers),
        ("live-albums", "Live-Alben", ShelfStyle::Covers),
        ("compilation-albums", "Compilations", ShelfStyle::Covers),
        ("appears-on-albums", "Enthalten in", ShelfStyle::Covers),
        ("featured-playlists", "Playlists", ShelfStyle::Covers),
        ("top-music-videos", "Musikvideos", ShelfStyle::Wide),
        ("more-to-hear", "Mehr anhören", ShelfStyle::Episodes),
        ("more-to-see", "Mehr ansehen", ShelfStyle::Wide),
        ("similar-artists", "Ähnliche Künstler:innen", ShelfStyle::Round),
    ];
    let names: Vec<&str> = VIEWS.iter().map(|v| v.0).collect();
    let path = api.catalog(&format!(
        "/artists/{id}?views=top-songs,latest-release,{}&extend=editorialArtwork,editorialVideo,artistBio,bornOrFormed,origin",
        names.join(",")
    ));
    let v = api.get(&path).await?;
    let d = &v["data"][0];
    let a = &d["attributes"];
    let ed = &a["editorialArtwork"];
    let hero = ed["bannerUber"]["url"].as_str().or(ed["centeredFullscreenBackground"]["url"].as_str()).or(a["artwork"]["url"].as_str());
    let view = |name: &str| data(&d["views"][name]);
    let title = |name: &str, fallback: &str| d["views"][name]["attributes"]["title"].as_str().unwrap_or(fallback).to_string();
    let mut shelves = Vec::new();
    for &(name, fallback, style) in VIEWS {
        let raw = view(name);
        let shelf = if style == ShelfStyle::Wide {
            let videos: Vec<Value> = raw.into_iter().filter(|c| c["type"] == "music-videos").collect();
            songs(&title(name, fallback), style, tracks(&videos))
        } else {
            Shelf { title: title(name, fallback), style, items: items(&raw), tracks: Vec::new() }
        };
        shelves.push(shelf);
    }
    let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
    Ok(ArtistPage {
        name: s(&a["name"]),
        photo: a["artwork"]["url"].as_str().map(Into::into),
        born: s(&a["bornOrFormed"]),
        origin: s(&a["origin"]),
        genre: s(&a["genreNames"][0]),
        motion: a["editorialVideo"]["motionArtistFullscreen16x9"]["video"]
            .as_str()
            .or(a["editorialVideo"]["motionArtistWide16x9"]["video"].as_str())
            .map(Into::into),
        hero: hero.map(Into::into),
        hero_color: ed["bannerUber"]["bgColor"].as_str().or(a["artwork"]["bgColor"].as_str()).map(Into::into),
        logo: ed["musicContentColorLogoTrimmed"]["url"].as_str().map(Into::into),
        bio: s(&a["artistBio"]),
        latest: items(&view("latest-release")).into_iter().next(),
        top_songs: tracks(&view("top-songs")),
        shelves: non_empty(shelves),
    })
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => (b as char).to_string(),
            b' ' => "+".into(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// Lines of a TTML lyrics document: `<p begin=".." end="..">text with <span>s</span></p>`.
pub fn parse_ttml(ttml: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut rest = ttml;
    while let Some(i) = rest.find("<p ") {
        rest = &rest[i..];
        let Some(close) = rest.find("</p>") else { break };
        let p = &rest[..close];
        rest = &rest[close + 4..];
        let attr = |name: &str| {
            let tag_end = p.find('>').unwrap_or(p.len());
            let head = &p[..tag_end];
            let k = head.find(&format!("{name}=\""))? + name.len() + 2;
            head[k..].split('"').next().and_then(parse_time)
        };
        let (Some(start), Some(end)) = (attr("begin"), attr("end")) else { continue };
        let body = &p[p.find('>').map_or(0, |i| i + 1)..];
        let mut text = String::new();
        let mut in_tag = false;
        for c in body.chars() {
            match c {
                '<' => in_tag = true,
                '>' => in_tag = false,
                c if !in_tag => text.push(c),
                _ => {}
            }
        }
        let text = text.replace("&amp;", "&").replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">");
        let text = text.split_whitespace().collect::<Vec<_>>().join(" ");
        if !text.is_empty() {
            lines.push(Line { start, end, text });
        }
    }
    lines
}

/// "83.4", "1:23.4" or "00:01:23.4" -> seconds.
fn parse_time(s: &str) -> Option<f64> {
    s.trim_end_matches('s').split(':').try_fold(0.0, |acc, part| Some(acc * 60.0 + part.parse::<f64>().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_lyrics() {
        let ttml = r#"<tt><body><div><p begin="12.5" end="1:02.250"><span begin="12.5">Hello</span> <span>world</span></p>
            <p begin="00:01:03.000" end="00:01:05.5">it&apos;s me</p><p begin="x" end="y">bad</p></div></body></tt>"#;
        let lines = parse_ttml(ttml);
        assert_eq!(lines.len(), 2);
        assert_eq!((lines[0].start, lines[0].end, lines[0].text.as_str()), (12.5, 62.25, "Hello world"));
        assert_eq!((lines[1].start, lines[1].text.as_str()), (63.0, "it's me"));
        assert_eq!(urlencode("ä b&"), "%C3%A4+b%26");
    }

    #[test]
    fn picks_content_language() {
        let tags = vec!["de-DE".to_string(), "en-GB".to_string()];
        assert_eq!(content_language(&tags, "en"), "en-GB");
        assert_eq!(content_language(&tags, "de"), "de-DE");
        assert_eq!(content_language(&tags, "es"), "");
    }
}
