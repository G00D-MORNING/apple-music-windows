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

/// Collections refreshed in parallel during the startup sweep.
const PARALLEL: usize = 4;

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Profile {
    pub name: String,
    pub artwork: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ShelfStyle {
    /// Square covers in a row.
    Covers,
    /// Large covers (top shelf of Home).
    Hero,
    /// Round images (artists).
    Round,
    /// Song list in columns (Top Songs).
    Songs,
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
}

impl Library {
    pub fn new() -> Self {
        Self {
            api: None,
            history: cache_read("search-history").unwrap_or_default(),
            failed: HashSet::new(),
            playlists: cache_read("playlists-v3").unwrap_or_default(),
            pins: cache_read("pins-v2").unwrap_or_default(),
            recent: cache_read("recent-v2").unwrap_or_default(),
            profile: cache_read("profile").unwrap_or_default(),
            tracks: HashMap::new(),
            pages: HashMap::new(),
            known: HashMap::new(),
            fresh: HashSet::new(),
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
            // Detach: dropping a GPUI task cancels it, which left pages stuck on "Lädt …".
            if let Some(task) = self.refresh_tracks(item, cx) {
                task.detach();
            }
        }
    }

    /// A page was opened: cached copy now, fresh copy from the API in the background.
    pub fn load(&mut self, key: &str, cx: &mut Context<Self>) {
        let cacheable = !key.starts_with("search:");
        if !self.pages.contains_key(key) && cacheable {
            if let Some(page) = cache_read::<Page>(&format!("page-{key}")) {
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
                            cache_write(&format!("page-{key}"), &page);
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

    pub fn connect(&mut self, api: Api, cx: &mut Context<Self>) {
        self.api = Some(api.clone());
        // Pages that were opened before the login finished.
        let opened: Vec<String> = self.pages.keys().cloned().collect();
        for key in opened {
            self.load(&key, cx);
        }
        self.refresh_list("pins-v2", "/v1/me/library/pins".into(), true, cx);
        // Recently added is endless; the newest page is what the page shows.
        self.refresh_list("recent-v2", "/v1/me/library/recently-added?limit=25".into(), false, cx);
        self.refresh_profile(cx);
        cx.spawn(async move |this, cx| {
            let result: Result<()> = async {
                let playlists = items(&api.get_all("/v1/me/library/playlists").await?);
                cache_write("playlists-v3", &playlists);
                this.update(cx, |this, cx| {
                    this.playlists = playlists.clone();
                    cx.notify();
                })?;
                // Warm every playlist so the first click on any of them is instant too.
                for chunk in playlists.chunks(PARALLEL) {
                    let tasks: Vec<_> = this.update(cx, |this, cx| {
                        chunk.iter().filter_map(|p| this.refresh_tracks(p.clone(), cx)).collect()
                    })?;
                    futures::future::join_all(tasks).await;
                }
                Ok(())
            }
            .await;
            if let Err(err) = result {
                eprintln!("library: refresh failed: {err:#}");
            }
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
        let Some(id) = song.catalog_id.clone() else { return };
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

    pub fn add_to_library(&mut self, ty: &'static str, catalog_id: String, cx: &mut Context<Self>) {
        let path = format!("/v1/me/library?ids[{ty}]={catalog_id}");
        self.write("add to library", cx, async move |api| api.post(&path, None).await, |_, _| {});
    }

    /// Shareable music.apple.com link of a catalog song.
    pub fn song_url(&self, song: &Track) -> Option<String> {
        Some(format!("https://music.apple.com/{}/song/{}", self.api.as_ref()?.storefront, song.catalog_id.as_ref()?))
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

// ── Fetching pages ─────────────────────────────────────────────────────────────────────────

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
                        s
                    })
                    .collect(),
            )
        }
        "radio" => {
            let live = api.get(&api.catalog("/stations?filter[featured]=apple-music-live-radio")).await?;
            let recent = api.get("/v1/me/recent/radio-stations?limit=20").await.map(|v| data(&v)).unwrap_or_default();
            let mut shelves = vec![shelf("Live-Radio", ShelfStyle::Hero, items(&data(&live)))];
            if !recent.is_empty() {
                shelves.push(shelf("Zuletzt gespielt", ShelfStyle::Covers, items(&recent)));
            }
            shelves.extend(recommendations(api).await.unwrap_or_default().into_iter().filter(|s| s.items.iter().all(|i| i.kind == Kind::Station)));
            Page::Shelves(shelves)
        }
        "new" => {
            let charts = api.get(&api.catalog("/charts?types=songs,albums,playlists&limit=24")).await?;
            let chart = |ty: &str| &charts["results"][ty][0];
            let mut shelves = Vec::new();
            let songs = chart("songs");
            shelves.push(Shelf {
                title: songs["name"].as_str().unwrap_or("Top-Titel").into(),
                style: ShelfStyle::Songs,
                items: Vec::new(),
                tracks: tracks(&data(songs)),
            });
            if let Some(new) = recommendations(api).await.unwrap_or_default().into_iter().find(|s| s.title.contains("Neu")) {
                shelves.push(new);
            }
            for ty in ["albums", "playlists"] {
                let c = chart(ty);
                shelves.push(shelf(c["name"].as_str().unwrap_or(ty), ShelfStyle::Covers, items(&data(c))));
            }
            Page::Shelves(shelves)
        }
        "search" => {
            let term = urlencode(arg);
            let v = api.get(&api.catalog(&format!("/search?term={term}&types=songs,albums,artists,playlists,stations&limit=12&with=topResults"))).await?;
            let r = &v["results"];
            let lib = api
                .get(&format!("/v1/me/library/search?term={term}&types=library-songs,library-albums,library-playlists&limit=10"))
                .await
                .unwrap_or_default();
            let top: Vec<Item> = items(&data(&r["topResults"])).into_iter().filter(|i| i.kind != Kind::Song).collect();
            let mut shelves = vec![
                shelf("Top-Ergebnisse", ShelfStyle::Covers, top),
                Shelf { title: "Titel".into(), style: ShelfStyle::Songs, items: Vec::new(), tracks: tracks(&data(&r["songs"])) },
                shelf("Künstler:innen", ShelfStyle::Round, items(&data(&r["artists"]))),
                shelf("Alben", ShelfStyle::Covers, items(&data(&r["albums"]))),
                shelf("Playlists", ShelfStyle::Covers, items(&data(&r["playlists"]))),
                shelf("Sender", ShelfStyle::Covers, items(&data(&r["stations"]))),
            ];
            let lr = &lib["results"];
            let mut mine = items(&data(&lr["library-albums"]));
            mine.extend(items(&data(&lr["library-playlists"])));
            shelves.push(shelf("In deiner Mediathek", ShelfStyle::Covers, mine));
            shelves.push(Shelf {
                title: "Titel in deiner Mediathek".into(),
                style: ShelfStyle::Songs,
                items: Vec::new(),
                tracks: tracks(&data(&lr["library-songs"])),
            });
            Page::Shelves(shelves.into_iter().filter(|s| !s.items.is_empty() || !s.tracks.is_empty()).collect())
        }
        "artist" => Page::Artist(artist_page(api, arg).await?),
        // "Browse Categories" tiles of the search page (Apple Music curators like "Deutschrap").
        "categories" => {
            let v = api.get(&format!("/v1/recommendations/{}?name=search-landing&platform=web", api.storefront)).await?;
            let tiles: Vec<Item> = data(&v).iter().flat_map(|g| items(&data(&g["relationships"]["contents"]))).collect();
            Page::Items(tiles)
        }
        // A category: the curator's editorial grouping, one shelf per section.
        "category" => {
            let c = api.get(&api.catalog(&format!("/apple-curators/{arg}?include=grouping&platform=web"))).await?;
            let grouping = c["data"][0]["relationships"]["grouping"]["data"][0]["id"].as_str().unwrap_or_default().to_string();
            let g = api.get(&format!("/v1/editorial/{}/groupings/{grouping}?platform=web", api.storefront)).await?;
            let sections = data(&g["data"][0]["relationships"]["tabs"]["data"][0]["relationships"]["children"]);
            Page::Shelves(
                sections
                    .iter()
                    .filter_map(|s| {
                        let list = items(&data(&s["relationships"]["contents"]));
                        let title = s["attributes"]["name"].as_str()?;
                        (!list.is_empty()).then(|| shelf(title, ShelfStyle::Covers, list))
                    })
                    .collect(),
            )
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

async fn recommendations(api: &Api) -> Result<Vec<Shelf>> {
    let v = api.get("/v1/me/recommendations?limit=20").await?;
    Ok(data(&v)
        .iter()
        .map(|r| {
            let a = &r["attributes"];
            let contents = data(&r["relationships"]["contents"]);
            let hero = a["display"]["kind"] == "MusicNotesHeroShelf";
            Shelf {
                title: a["title"]["stringForDisplay"].as_str().unwrap_or_default().into(),
                style: if hero { ShelfStyle::Hero } else { ShelfStyle::Covers },
                items: items(&contents).into_iter().filter(|i| i.kind != Kind::Song).collect(),
                tracks: tracks(&contents.into_iter().filter(|c| c["type"] == "songs").collect::<Vec<_>>()),
            }
        })
        .filter(|s| !s.items.is_empty() || !s.tracks.is_empty())
        .collect())
}

async fn artist_page(api: &Api, id: &str) -> Result<ArtistPage> {
    let path = api.catalog(&format!(
        "/artists/{id}?views=top-songs,latest-release,full-albums,singles,featured-playlists,similar-artists&extend=editorialArtwork,artistBio"
    ));
    let v = api.get(&path).await?;
    let d = &v["data"][0];
    let a = &d["attributes"];
    let ed = &a["editorialArtwork"];
    let hero = ed["bannerUber"]["url"].as_str().or(ed["centeredFullscreenBackground"]["url"].as_str()).or(a["artwork"]["url"].as_str());
    let view = |name: &str| data(&d["views"][name]);
    let title = |name: &str, fallback: &str| d["views"][name]["attributes"]["title"].as_str().unwrap_or(fallback).to_string();
    let mut shelves = Vec::new();
    for (name, fallback, style) in [
        ("full-albums", "Alben", ShelfStyle::Covers),
        ("singles", "Singles und EPs", ShelfStyle::Covers),
        ("featured-playlists", "Playlists", ShelfStyle::Covers),
        ("similar-artists", "Ähnliche Künstler:innen", ShelfStyle::Round),
    ] {
        let list = items(&view(name));
        if !list.is_empty() {
            shelves.push(Shelf { title: title(name, fallback), style, items: list, tracks: Vec::new() });
        }
    }
    Ok(ArtistPage {
        name: a["name"].as_str().unwrap_or_default().into(),
        hero: hero.map(Into::into),
        hero_color: ed["bannerUber"]["bgColor"].as_str().or(a["artwork"]["bgColor"].as_str()).map(Into::into),
        logo: ed["musicContentColorLogoTrimmed"]["url"].as_str().map(Into::into),
        bio: a["artistBio"].as_str().unwrap_or_default().into(),
        latest: items(&view("latest-release")).into_iter().next(),
        top_songs: tracks(&view("top-songs")),
        shelves,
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
}
