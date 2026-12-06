//! Playback state. Rust owns the full queue; MusicKit only gets a small window that is topped up
//! as songs advance, so starting a 1000-song playlist costs the same as starting one song.

use std::sync::Arc;

use futures::StreamExt as _;
use gpui_kit::{Bounds, Context, EventEmitter, Pixels, Window};
use serde_json::{Value, json};

use crate::{
    api::{Item, Track},
    engine::Engine,
    settings::Settings,
};

/// Songs handed to MusicKit ahead of the current one (lets it preload the next track).
const AHEAD: usize = 3;

pub enum PlayerEvent {
    /// Logged in: the API can be used with this user token and storefront.
    Connected { user_token: String, storefront: String },
    /// Debug builds only: UI commands sent from DevTools, so tests don't need mouse input.
    Debug(Value),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Repeat {
    Off,
    All,
    One,
}

pub struct Player {
    engine: Option<Engine>,
    pub queue: Vec<Track>,
    /// Queue in its original order while shuffle is on.
    unshuffled: Option<Vec<Track>>,
    pub index: Option<usize>,
    /// Queue range MusicKit currently holds.
    window: (usize, usize),
    /// Now playing when it isn't from our queue (radio stations).
    live: Option<Track>,
    pub station: Option<Item>,
    pub state: String,
    pub time: f64,
    pub duration: f64,
    pub volume: f32,
    muted_volume: Option<f32>,
    pub repeat: Repeat,
    /// None until MusicKit reported whether a login is stored.
    pub authorized: Option<bool>,
    pub error: Option<String>,
    pub settings: Settings,
    /// The Web Audio graph exists only once MusicKit created its media element (first playback).
    eq_applied: bool,
}

impl EventEmitter<PlayerEvent> for Player {}

impl Player {
    pub fn new() -> Self {
        Self {
            engine: None,
            queue: Vec::new(),
            unshuffled: None,
            index: None,
            window: (0, 0),
            live: None,
            station: None,
            state: "none".into(),
            time: 0.0,
            duration: 0.0,
            volume: Settings::load().volume,
            muted_volume: None,
            repeat: Repeat::Off,
            authorized: None,
            error: None,
            settings: Settings::load(),
            eq_applied: false,
        }
    }

    pub fn start_engine(&mut self, dev_token: &str, window: &Window, cx: &mut Context<Self>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Value>();
        match Engine::new(window, dev_token, tx) {
            Ok(engine) => self.engine = Some(engine),
            Err(err) => return self.error = Some(format!("Engine: {err:#}")),
        }
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                this.update(cx, |this, cx| this.on_event(event, cx))?;
            }
            anyhow::Ok(())
        })
        .detach();
    }

    fn on_event(&mut self, e: Value, cx: &mut Context<Self>) {
        let s = |k: &str| e[k].as_str().unwrap_or_default().to_string();
        match e["type"].as_str() {
            Some("ready" | "authorized") => {
                // WebView2 grabs focus again once its page has loaded; hand it back.
                self.release_focus();
                let token = s("userToken");
                self.authorized = Some(!token.is_empty());
                if !token.is_empty() {
                    cx.emit(PlayerEvent::Connected { user_token: token, storefront: s("storefront") });
                }
                self.call("volume", &[json!(self.volume)]);
                self.call("autoplay", &[json!(self.settings.autoplay)]);
                self.call("bitrate", &[json!(if self.settings.high_quality { 256 } else { 64 })]);
            }
            Some("state") => {
                self.state = s("state");
                if self.state == "playing" && !self.eq_applied && self.settings.eq_on {
                    self.eq_applied = true;
                    self.call("eq", &[json!(self.settings.active_eq())]);
                }
                // MusicKit only knows its small window; looping the whole queue is ours to do.
                if matches!(self.state.as_str(), "completed" | "ended")
                    && self.repeat == Repeat::All
                    && self.index.is_some_and(|i| i + 1 >= self.queue.len())
                    && !self.queue.is_empty()
                {
                    self.start_at(0, cx);
                }
            }
            Some("item") => {
                self.on_item(&e);
                eprintln!("player: item {:?} -> index {:?} window {:?} queue {}", e["id"], self.index, self.window, self.queue.len());
            }
            Some("time") => {
                self.time = e["time"].as_f64().unwrap_or(0.0);
                self.duration = e["duration"].as_f64().unwrap_or(0.0);
            }
            Some("started") => eprintln!("player: setQueue took {} ms", e["ms"]),
            // Debug builds only: lets tests drive the same code path as a click (window.ipc from DevTools).
            Some("debugApp") if cfg!(debug_assertions) => cx.emit(PlayerEvent::Debug(e.clone())),
            Some("debugPlay") if cfg!(debug_assertions) => {
                let tracks: Vec<Track> = serde_json::from_value(e["tracks"].clone()).unwrap_or_default();
                if e["shuffle"] == true { self.play_shuffled(Arc::new(tracks), cx) } else { self.play(Arc::new(tracks), 0, cx) }
            }
            Some("error") => {
                eprintln!("engine error: {}", s("message"));
                self.error = Some(s("message"));
            }
            _ => {}
        }
        cx.notify();
    }

    /// MusicKit moved to another song: find it in our queue and keep the window filled.
    fn on_item(&mut self, e: &Value) {
        let Some(id) = e["id"].as_str() else { return };
        let (start, end) = self.window;
        let Some(ix) = (start..end.min(self.queue.len())).find(|&i| self.queue[i].play_id() == id) else {
            // Not ours: a radio station's song. Show what MusicKit reports.
            self.live = Some(Track {
                id: id.into(),
                catalog_id: Some(id.into()),
                title: e["title"].as_str().unwrap_or_default().into(),
                artist: e["artist"].as_str().unwrap_or_default().into(),
                album: e["album"].as_str().unwrap_or_default().into(),
                duration_ms: e["durationMs"].as_u64().unwrap_or(0),
                artwork: e["artwork"].as_str().map(Into::into),
                ..Default::default()
            });
            return;
        };
        self.live = None;
        self.index = Some(ix);
        // Songs started from a card know no album yet; MusicKit does.
        let t = &mut self.queue[ix];
        if t.album.is_empty() {
            t.album = e["album"].as_str().unwrap_or_default().into();
        }
        if t.artwork.is_none() {
            t.artwork = e["artwork"].as_str().map(Into::into);
        }
        self.top_up();
    }

    fn top_up(&mut self) {
        let Some(ix) = self.index else { return };
        let end = self.window.1;
        let want = (ix + 1 + AHEAD).min(self.queue.len());
        if want > end {
            self.call("append", &[json!(&self.queue[end..want])]);
            self.window.1 = want;
        }
    }

    pub fn play(&mut self, tracks: Arc<Vec<Track>>, start: usize, cx: &mut Context<Self>) {
        if start >= tracks.len() {
            return;
        }
        self.queue = tracks.to_vec();
        self.unshuffled = None;
        self.start_at(start, cx);
    }

    /// Play in random order: Fisher-Yates over the whole list, every order equally likely.
    pub fn play_shuffled(&mut self, tracks: Arc<Vec<Track>>, cx: &mut Context<Self>) {
        if tracks.is_empty() {
            return;
        }
        let mut queue = tracks.to_vec();
        fastrand::shuffle(&mut queue);
        self.unshuffled = Some(tracks.to_vec());
        self.queue = queue;
        self.start_at(0, cx);
    }

    pub fn play_station(&mut self, station: Item, cx: &mut Context<Self>) {
        self.queue.clear();
        self.unshuffled = None;
        self.index = None;
        self.window = (0, 0);
        self.live = Some(Track {
            id: station.id.clone(),
            catalog_id: None,
            title: station.name.clone(),
            artist: "Radio".into(),
            artwork: station.artwork.clone(),
            ..Default::default()
        });
        self.call("playStation", &[json!(station.id)]);
        self.station = Some(station);
        self.state = "loading".into();
        cx.notify();
    }

    fn start_at(&mut self, start: usize, cx: &mut Context<Self>) {
        let end = (start + 1 + AHEAD).min(self.queue.len());
        self.window = (start, end);
        self.index = Some(start);
        self.live = None;
        self.station = None;
        self.time = 0.0;
        self.duration = self.queue[start].duration_ms as f64 / 1000.0;
        self.state = "loading".into(); // optimistic: the UI reacts before MusicKit does
        self.call("setQueue", &[json!(&self.queue[start..end]), json!(true)]);
        cx.notify();
    }

    /// The upcoming songs changed in Rust: give MusicKit the new next ones.
    fn resync_upcoming(&mut self) {
        let Some(ix) = self.index else { return };
        let end = (ix + 1 + AHEAD).min(self.queue.len());
        self.call("replaceUpcoming", &[json!(&self.queue[ix + 1..end])]);
        self.window = (ix, end);
    }

    pub fn current(&self) -> Option<&Track> {
        self.live.as_ref().or_else(|| self.index.and_then(|i| self.queue.get(i)))
    }

    pub fn upcoming(&self) -> &[Track] {
        self.index.map_or(&[], |i| &self.queue[(i + 1).min(self.queue.len())..])
    }

    pub fn history(&self) -> &[Track] {
        self.index.map_or(&[], |i| &self.queue[..i])
    }

    pub fn is_playing(&self) -> bool {
        matches!(self.state.as_str(), "playing" | "loading" | "waiting" | "seeking" | "stalled")
    }

    pub fn shuffled(&self) -> bool {
        self.unshuffled.is_some()
    }

    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        if self.current().is_none() {
            return;
        }
        self.state = if self.is_playing() { "paused" } else { "playing" }.into();
        self.call("toggle", &[]);
        cx.notify();
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        match self.index {
            Some(i) if i + 1 < self.queue.len() => {
                self.index = Some(i + 1);
                self.time = 0.0;
                self.call("next", &[]);
                self.top_up();
                cx.notify();
            }
            Some(_) if self.repeat == Repeat::All => self.start_at(0, cx),
            _ if self.station.is_some() => self.call("next", &[]),
            _ => {}
        }
    }

    pub fn previous(&mut self, cx: &mut Context<Self>) {
        let Some(i) = self.index else { return };
        if self.time > 3.0 || i == 0 {
            self.seek(0.0, cx);
        } else if i > self.window.0 {
            self.index = Some(i - 1);
            self.call("prev", &[]);
            cx.notify();
        } else {
            self.start_at(i - 1, cx); // previous song is outside MusicKit's window
        }
    }

    pub fn jump(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.queue.len() {
            self.start_at(index, cx);
        }
    }

    pub fn remove(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(cur) = self.index else { return };
        if index == cur || index >= self.queue.len() {
            return;
        }
        let removed = self.queue.remove(index);
        if let Some(orig) = &mut self.unshuffled {
            if let Some(p) = orig.iter().position(|t| t.id == removed.id) {
                orig.remove(p);
            }
        }
        if index < cur {
            self.index = Some(cur - 1);
            self.window = (self.window.0.saturating_sub(1), self.window.1.saturating_sub(1));
        } else if index < self.window.1 {
            self.resync_upcoming();
        }
        cx.notify();
    }

    pub fn play_next(&mut self, songs: Vec<Track>, cx: &mut Context<Self>) {
        let Some(cur) = self.index else { return self.play(Arc::new(songs), 0, cx) };
        let n = songs.len();
        self.queue.splice(cur + 1..cur + 1, songs);
        // MusicKit holds cur..end; inserting right after cur shifts that window by n.
        self.window.1 += n;
        self.call("playNext", &[json!(&self.queue[cur + 1..cur + 1 + n])]);
        cx.notify();
    }

    pub fn play_later(&mut self, songs: Vec<Track>, cx: &mut Context<Self>) {
        if self.index.is_none() {
            return self.play(Arc::new(songs), 0, cx);
        }
        let start = self.queue.len();
        self.queue.extend(songs.iter().cloned());
        if let Some(orig) = &mut self.unshuffled {
            orig.extend(songs);
        }
        if self.window.1 == start {
            self.top_up();
        }
        cx.notify();
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        let Some(cur) = self.index else { return };
        let current = self.queue[cur].clone();
        match self.unshuffled.take() {
            // Off: back to the original order, continuing from the current song.
            Some(orig) => {
                let pos = orig.iter().position(|t| t.id == current.id).unwrap_or(0);
                self.queue = orig;
                self.index = Some(pos);
            }
            // On: shuffle everything that hasn't played yet; the current song stays.
            None => {
                self.unshuffled = Some(self.queue.clone());
                fastrand::shuffle(&mut self.queue[cur + 1..]);
            }
        }
        self.resync_upcoming();
        cx.notify();
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.repeat = match self.repeat {
            Repeat::Off => Repeat::All,
            Repeat::All => Repeat::One,
            Repeat::One => Repeat::Off,
        };
        self.call("repeatOne", &[json!(self.repeat == Repeat::One)]);
        cx.notify();
    }

    pub fn seek(&mut self, seconds: f64, cx: &mut Context<Self>) {
        self.time = seconds;
        self.call("seek", &[json!(seconds)]);
        cx.notify();
    }

    pub fn set_volume(&mut self, volume: f32, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0.0, 1.0);
        self.muted_volume = None;
        self.call("volume", &[json!(self.volume)]);
        // Saved in steps, not on every pixel of a drag.
        if (self.volume - self.settings.volume).abs() >= 0.05 || self.volume == 0.0 || self.volume == 1.0 {
            self.settings.volume = self.volume;
            self.settings.save();
        }
        cx.notify();
    }

    pub fn set_eq(&mut self, on: bool, gains: [f32; 10], preset: &str, cx: &mut Context<Self>) {
        self.settings.eq_on = on;
        self.settings.eq = gains;
        self.settings.eq_preset = preset.into();
        self.settings.save();
        // Before the first playback there is no audio graph yet; "state: playing" applies it.
        if self.eq_applied || self.current().is_some() {
            self.eq_applied = true;
            self.call("eq", &[json!(self.settings.active_eq())]);
        }
        cx.notify();
    }

    /// 256 or 64 kbit/s streams.
    pub fn set_quality(&mut self, high: bool, cx: &mut Context<Self>) {
        self.settings.high_quality = high;
        self.settings.save();
        self.call("bitrate", &[json!(if high { 256 } else { 64 })]);
        cx.notify();
    }

    pub fn toggle_autoplay(&mut self, cx: &mut Context<Self>) {
        self.settings.autoplay = !self.settings.autoplay;
        self.settings.save();
        self.call("autoplay", &[json!(self.settings.autoplay)]);
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        match self.muted_volume.take() {
            Some(v) => self.set_volume(v, cx),
            None => {
                let before = self.volume;
                self.set_volume(0.0, cx);
                self.muted_volume = Some(before.max(0.05));
            }
        }
    }

    pub fn set_video_area(&self, area: Option<Bounds<Pixels>>) {
        if let Some(engine) = &self.engine {
            engine.set_video_area(area);
        }
    }

    pub fn release_focus(&self) {
        if let Some(engine) = &self.engine {
            engine.release_focus();
        }
    }

    pub fn authorize(&self) {
        self.call("authorize", &[]);
    }

    /// Sign out of the Apple Account: playback stops, the stored login and cookies go.
    pub fn logout(&mut self, cx: &mut Context<Self>) {
        self.call("logout", &[]);
        if let Some(engine) = &self.engine {
            engine.clear_data();
        }
        self.queue.clear();
        self.unshuffled = None;
        self.index = None;
        self.window = (0, 0);
        self.live = None;
        self.station = None;
        self.state = "none".into();
        self.time = 0.0;
        self.authorized = Some(false);
        cx.notify();
    }

    fn call(&self, method: &str, args: &[Value]) {
        if let Some(engine) = &self.engine {
            engine.call(method, args);
        }
    }
}
