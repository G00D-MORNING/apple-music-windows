//! Apple Music API (the web player's amp-api host) plus the on-disk cache every view renders from first.

use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Result;
use futures::{AsyncReadExt as _, future::try_join_all};
use gpui_kit::http_client::{AsyncBody, HttpClient, Method, Request};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::token::data_dir;

const HOST: &str = "https://amp-api.music.apple.com";
/// Max page size the library endpoints accept.
const PAGE: usize = 100;

/// HTTP status of a failed request, so callers can tell server hiccups (5xx) from real errors.
#[derive(Debug)]
pub struct Status(pub u16);

impl std::fmt::Display for Status {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "HTTP {}", self.0)
    }
}

impl std::error::Error for Status {}

/// Worth retrying: network errors and 5xx (Apple's library pages fail like that now and then).
fn retryable(err: &anyhow::Error) -> bool {
    err.downcast_ref::<Status>().is_none_or(|s| s.0 >= 500)
}

#[derive(Clone)]
pub struct Api {
    http: Arc<dyn HttpClient>,
    dev_token: String,
    user_token: String,
    pub storefront: String,
    /// Language of Apple's texts (`l=`), one the storefront offers; empty = its default.
    pub lang: String,
}

impl Api {
    pub fn http(&self) -> &Arc<dyn HttpClient> {
        &self.http
    }

    pub fn new(http: Arc<dyn HttpClient>, dev_token: String, user_token: String, storefront: String) -> Self {
        Self { http, dev_token, user_token, storefront, lang: String::new() }
    }

    async fn request(&self, method: Method, path: &str, body: Option<Value>) -> Result<Value> {
        let lang = if self.lang.is_empty() || path.contains("?l=") || path.contains("&l=") {
            String::new()
        } else {
            format!("{}l={}", if path.contains('?') { '&' } else { '?' }, self.lang)
        };
        let mut req = Request::builder().method(method.clone()).uri(format!("{HOST}{path}{lang}"));
        // Signed out (the sign-in page's charts) there is no user token; the catalog works without.
        if !self.user_token.is_empty() {
            req = req.header("Music-User-Token", &self.user_token);
        }
        let req = req
            .header("Authorization", format!("Bearer {}", self.dev_token))
            // The web player token only accepts apple.com origins.
            .header("Origin", "https://music.apple.com")
            .header("Content-Type", "application/json")
            .body(match body {
                Some(b) => AsyncBody::from_bytes(serde_json::to_vec(&b)?.into()),
                None => AsyncBody::empty(),
            })?;
        let mut res = self.http.send(req).await?;
        let mut bytes = Vec::new();
        res.body_mut().read_to_end(&mut bytes).await?;
        if !res.status().is_success() {
            let detail = format!("{method} {path}: {}", String::from_utf8_lossy(&bytes));
            return Err(anyhow::Error::new(Status(res.status().as_u16())).context(detail));
        }
        Ok(if bytes.is_empty() { Value::Null } else { serde_json::from_slice(&bytes)? })
    }

    pub async fn get(&self, path: &str) -> Result<Value> {
        let mut attempt = 0;
        loop {
            match self.request(Method::GET, path, None).await {
                Err(err) if attempt < 2 && retryable(&err) => {
                    attempt += 1;
                    smol::Timer::after(Duration::from_millis(400 * attempt)).await;
                }
                result => return result,
            }
        }
    }

    pub async fn post(&self, path: &str, body: Option<Value>) -> Result<Value> {
        self.request(Method::POST, path, body).await
    }

    pub async fn request_json(&self, method: Method, path: &str, body: Value) -> Result<Value> {
        self.request(method, path, Some(body)).await
    }

    pub async fn delete(&self, path: &str) -> Result<Value> {
        self.request(Method::DELETE, path, None).await
    }

    /// `/v1/catalog/{storefront}{rest}`
    pub fn catalog(&self, rest: &str) -> String {
        format!("/v1/catalog/{}{rest}", self.storefront)
    }

    /// All items of a paginated collection: first page, then the rest in parallel using `meta.total`.
    pub async fn get_all(&self, path: &str) -> Result<Vec<Value>> {
        let sep = if path.contains('?') { '&' } else { '?' };
        let first = self.get(&format!("{path}{sep}limit={PAGE}")).await?;
        let mut items = data(&first);
        let total = first["meta"]["total"].as_u64().unwrap_or(0) as usize;
        if total > PAGE {
            let pages = (PAGE..total)
                .step_by(PAGE)
                .map(|offset| self.get_owned(format!("{path}{sep}limit={PAGE}&offset={offset}")));
            for page in try_join_all(pages).await? {
                items.extend(data(&page));
            }
        } else if total == 0 {
            // No total given: follow `next` links one by one.
            let mut next = first["next"].as_str().map(String::from);
            while let Some(path) = next {
                let page = self.get(&path).await?;
                items.extend(data(&page));
                next = page["next"].as_str().map(String::from);
            }
        }
        Ok(items)
    }

    async fn get_owned(&self, path: String) -> Result<Value> {
        self.get(&path).await
    }
}

pub fn data(page: &Value) -> Vec<Value> {
    page["data"].as_array().cloned().unwrap_or_default()
}

fn cache_path(key: &str) -> PathBuf {
    let safe: String = key.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
    data_dir().join("cache").join(format!("{safe}.json"))
}

/// Signing out: everything cached from the account goes; the settings stay.
pub fn clear_user_cache() {
    let Ok(dir) = std::fs::read_dir(data_dir().join("cache")) else { return };
    for entry in dir.flatten().filter(|e| e.file_name() != "settings.json") {
        let _ = std::fs::remove_file(entry.path());
    }
}

pub fn cache_read<T: DeserializeOwned>(key: &str) -> Option<T> {
    serde_json::from_slice(&std::fs::read(cache_path(key)).ok()?).ok()
}

pub fn cache_write<T: Serialize>(key: &str, value: &T) {
    let path = cache_path(key);
    let tmp = path.with_extension("tmp");
    // Write-then-rename so a crash never leaves a half-written cache file behind.
    let result = std::fs::create_dir_all(path.parent().expect("cache dir"))
        .and_then(|_| std::fs::write(&tmp, serde_json::to_vec(value).expect("serializable")))
        .and_then(|_| std::fs::rename(&tmp, &path));
    if let Err(err) = result {
        eprintln!("cache: writing {key} failed: {err}");
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Kind {
    Playlist,
    Album,
    Artist,
    Song,
    Station,
    /// Apple Music curator / category ("Deutschrap", "Musik zum Fest"): opens as a category page.
    Curator,
    #[default]
    Other,
}

/// Anything a page lists: playlist, album, artist, song, station — library or catalog.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: Kind,
    /// Library resource (`p.…`, `l.…`) rather than catalog.
    pub library: bool,
    pub name: String,
    /// Artist for albums/songs, curator for playlists.
    pub subtitle: String,
    pub description: String,
    /// mzstatic template with `{w}x{h}`.
    pub artwork: Option<String>,
    /// Apple's own page color for this artwork (catalog items only), hex like "f2002e".
    pub bg_color: Option<String>,
    /// Catalog id behind a library item (artist pages and favourites need it).
    #[serde(default)]
    pub catalog_id: Option<String>,
    pub can_edit: bool,
    /// Can't be deleted: Apple's own library playlists, i.e. Favourite Songs.
    pub fixed: bool,
    /// Small label over a card: "NEUES ALBUM", "Für dich zusammengestellt".
    #[serde(default)]
    pub badge: String,
    /// One-line editorial note ("Die beste Musik von heute").
    #[serde(default)]
    pub tagline: String,
    /// Editorial artwork: 3:4 card (Home's top picks) and wide banner (New/Radio heroes).
    #[serde(default)]
    pub tall: Option<String>,
    #[serde(default)]
    pub wide: Option<String>,
    #[serde(default)]
    pub genre: String,
    /// Release date (albums) or last update (playlists), ISO like "2025-02-21".
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub copyright: String,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub count: u32,
    /// Animated cover (HLS playlist), when Apple has one.
    #[serde(default)]
    pub motion: Option<String>,
    /// Tall (3:4) animated cover of Home's "Made for You" playlists.
    #[serde(default)]
    pub tall_motion: Option<String>,
}

impl Item {
    pub fn from_api(v: &Value) -> Option<Self> {
        let a = &v["attributes"];
        let ty = v["type"].as_str()?;
        let kind = match ty.trim_start_matches("library-") {
            "playlists" => Kind::Playlist,
            "albums" => Kind::Album,
            "artists" => Kind::Artist,
            "songs" | "music-videos" => Kind::Song,
            "stations" => Kind::Station,
            "apple-curators" | "curators" => Kind::Curator,
            _ => Kind::Other,
        };
        // Library artists carry their artwork on the catalog relationship (`include=catalog`).
        let catalog = &v["relationships"]["catalog"]["data"][0]["attributes"];
        let artwork = &if a["artwork"].is_object() { &a["artwork"] } else { &catalog["artwork"] };
        let ed = &a["editorialArtwork"];
        let notes = if a["editorialNotes"].is_object() { &a["editorialNotes"] } else { &a["plainEditorialNotes"] };
        let s = |v: &Value| v.as_str().unwrap_or_default().to_string();
        Some(Self {
            id: v["id"].as_str()?.into(),
            kind,
            library: ty.starts_with("library-"),
            name: a["name"].as_str()?.trim().into(),
            subtitle: a["artistName"].as_str().or(a["curatorName"].as_str()).or(a["showHostName"].as_str()).unwrap_or_default().into(),
            description: a["description"]["standard"]
                .as_str()
                .or(notes["standard"].as_str())
                .or(notes["short"].as_str())
                .unwrap_or_default()
                .into(),
            artwork: artwork["url"].as_str().map(Into::into),
            // The web player colors a page after the animated cover's first frame when there is one
            // (Chill House: navy, though its artwork says black), else after the artwork.
            bg_color: a["editorialVideo"]["motionDetailSquare"]["previewFrame"]["bgColor"]
                .as_str()
                .or(a["editorialVideo"]["motionSquareVideo1x1"]["previewFrame"]["bgColor"].as_str())
                .or(artwork["bgColor"].as_str())
                .or(catalog["artwork"]["bgColor"].as_str())
                .map(Into::into),
            catalog_id: v["relationships"]["catalog"]["data"][0]["id"]
                .as_str()
                .or(a["playParams"]["catalogId"].as_str())
                .or(a["playParams"]["globalId"].as_str())
                .or_else(|| (!ty.starts_with("library-")).then(|| v["id"].as_str()).flatten())
                .map(Into::into),
            can_edit: a["canEdit"].as_bool().unwrap_or(false),
            fixed: kind == Kind::Playlist && a["canDelete"].as_bool() == Some(false),
            badge: String::new(),
            tagline: notes["short"].as_str().or(notes["tagline"].as_str()).unwrap_or_default().into(),
            tall: ed["superHeroTall"]["url"].as_str().map(Into::into),
            wide: ed["superHeroWide"]["url"].as_str().or(ed["subscriptionHero"]["url"].as_str()).map(Into::into),
            genre: a["genreNames"][0].as_str().filter(|g| *g != "Musik" && *g != "Music").unwrap_or_default().into(),
            date: a["releaseDate"].as_str().or(a["lastModifiedDate"].as_str()).map(|d| d.get(..10).unwrap_or(d)).unwrap_or_default().into(),
            copyright: s(&a["copyright"]),
            explicit: a["contentRating"] == "explicit",
            count: a["trackCount"].as_u64().unwrap_or(0) as u32,
            motion: a["editorialVideo"]["motionDetailSquare"]["video"]
                .as_str()
                .or(a["editorialVideo"]["motionSquareVideo1x1"]["video"].as_str())
                .map(Into::into),
            tall_motion: a["editorialVideo"]["motionTallVideo3x4"]["video"].as_str().map(Into::into),
        })
    }

    /// Endpoint listing this collection's songs.
    pub fn tracks_path(&self, api: &Api) -> Option<String> {
        let ty = match self.kind {
            Kind::Playlist => "playlists",
            Kind::Album => "albums",
            _ => return None,
        };
        Some(if self.library {
            format!("/v1/me/library/{ty}/{}/tracks", self.id)
        } else {
            api.catalog(&format!("/{ty}/{}/tracks", self.id))
        })
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Track {
    /// Library id (`i.…`/`a.…`) or catalog id.
    pub id: String,
    pub catalog_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: u64,
    pub artwork: Option<String>,
    #[serde(default)]
    pub video: bool,
    #[serde(default)]
    pub explicit: bool,
    #[serde(default)]
    pub number: u32,
    /// Release year, for "Album · 2018" subtitles.
    #[serde(default)]
    pub year: String,
    /// Apple has lyrics for it (`hasLyrics`); unknown counts as yes.
    #[serde(default = "yes")]
    pub lyrics: bool,
}

fn yes() -> bool {
    true
}

impl Track {
    pub fn from_api(v: &Value) -> Option<Self> {
        let a = &v["attributes"];
        let ty = v["type"].as_str()?;
        Some(Self {
            id: v["id"].as_str()?.into(),
            catalog_id: a["playParams"]["catalogId"]
                .as_str()
                .or_else(|| (!ty.starts_with("library-")).then(|| v["id"].as_str()).flatten())
                .map(Into::into),
            title: a["name"].as_str()?.into(),
            artist: a["artistName"].as_str().unwrap_or_default().into(),
            album: a["albumName"].as_str().unwrap_or_default().into(),
            duration_ms: a["durationInMillis"].as_u64().unwrap_or(0),
            artwork: a["artwork"]["url"].as_str().map(Into::into),
            video: ty.ends_with("music-videos"),
            explicit: a["contentRating"] == "explicit",
            number: a["trackNumber"].as_u64().unwrap_or(0) as u32,
            year: a["releaseDate"].as_str().and_then(|d| d.get(..4)).unwrap_or_default().into(),
            lyrics: a["hasLyrics"].as_bool().unwrap_or(true),
        })
    }

    /// The id MusicKit reports in `nowPlayingItem`, see `toItem` in player.html.
    pub fn play_id(&self) -> &str {
        self.catalog_id.as_deref().unwrap_or(&self.id)
    }

    /// `{"id","type"}` reference used by library write endpoints.
    pub fn resource(&self) -> Value {
        match &self.catalog_id {
            Some(id) => serde_json::json!({"id": id, "type": if self.video { "music-videos" } else { "songs" }}),
            None => serde_json::json!({"id": self.id, "type": "library-songs"}),
        }
    }
}

pub fn items(values: &[Value]) -> Vec<Item> {
    values.iter().filter_map(Item::from_api).collect()
}

pub fn tracks(values: &[Value]) -> Vec<Track> {
    values.iter().filter_map(Track::from_api).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_items_and_tracks() {
        let t = Track::from_api(&json!({"id": "a.1", "type": "library-songs", "attributes": {
            "name": "White Flag", "artistName": "Cladigal", "albumName": "X", "durationInMillis": 145366,
            "playParams": {"catalogId": "6781784832"}, "artwork": {"url": "https://a/{w}x{h}bb.jpg"}}}))
        .unwrap();
        assert_eq!(t.play_id(), "6781784832");
        assert_eq!(t.resource(), json!({"id": "6781784832", "type": "songs"}));
        let c = Track::from_api(&json!({"id": "42", "type": "songs", "attributes": {"name": "S"}})).unwrap();
        assert_eq!(c.play_id(), "42");
        let p = Item::from_api(&json!({"id": "p.1", "type": "library-playlists", "attributes": {"name": "Feeling Good ", "canEdit": true, "canDelete": false}})).unwrap();
        assert_eq!(p.name, "Feeling Good");
        assert!(p.can_edit && p.fixed && p.library);
        let api = Api::new(Arc::new(gpui_kit::http_client::BlockedHttpClient), String::new(), String::new(), "de".into());
        assert_eq!(p.tracks_path(&api).unwrap(), "/v1/me/library/playlists/p.1/tracks");
        let al = Item::from_api(&json!({"id": "9", "type": "albums", "attributes": {"name": "Currents", "artistName": "Tame Impala", "artwork": {"url": "u", "bgColor": "112233"}}})).unwrap();
        assert_eq!((al.kind, al.library, al.bg_color.as_deref()), (Kind::Album, false, Some("112233")));
        let ed = Item::from_api(&json!({"id": "1", "type": "albums", "attributes": {"name": "N", "releaseDate": "2025-02-21", "contentRating": "explicit",
            "genreNames": ["Electronic", "Musik"], "editorialArtwork": {"superHeroTall": {"url": "t"}}, "editorialNotes": {"short": "s"}}})).unwrap();
        assert_eq!((ed.date.as_str(), ed.genre.as_str(), ed.tall.as_deref(), ed.tagline.as_str(), ed.explicit), ("2025-02-21", "Electronic", Some("t"), "s", true));
        assert_eq!(al.tracks_path(&api).unwrap(), "/v1/catalog/de/albums/9/tracks");
        let ar = Item::from_api(&json!({"id": "r.1", "type": "library-artists", "attributes": {"name": "Jungle"},
            "relationships": {"catalog": {"data": [{"attributes": {"artwork": {"url": "x"}}}]}}})).unwrap();
        assert_eq!(ar.artwork.as_deref(), Some("x"));
    }
}
