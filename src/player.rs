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
    /// Paused with the play button (so the stall watchdog leaves it alone).
    paused_by_user: bool,
    /// Where the sound goes when not to this PC's speakers.
    pub airplay: Option<crate::airplay::Session>,
    /// Receiver being connected to, and why the last attempt failed.
    pub airplay_connecting: Option<String>,
    pub airplay_error: Option<String>,
    /// This PC's volume while the slider is the receiver's.
    local_volume: Option<f32>,
    /// AirPlay receivers on the network (searched for from the first look at the menu).
    pub devices: Vec<crate::airplay::Device>,
    searching: bool,
}

impl EventEmitter<PlayerEvent> for Player {}

/// Where MusicKit's now playing song `id` is in our queue: searched in the window MusicKit holds.
/// MusicKit sometimes plays a song under another id (an equivalent release); as it only holds our
/// window, it is then still ours (unless a radio station plays: `current` None): the current
/// song again (same title) or the next one. Missing it once used to stop playback.
fn locate(queue: &[Track], window: (usize, usize), current: Option<usize>, id: &str, title: &str) -> Option<usize> {
    let end = window.1.min(queue.len());
    (window.0..end).find(|&i| queue[i].play_id() == id).or_else(|| {
        let cur = current?;
        let ix = if queue[cur].title == title { cur } else { cur + 1 };
        (ix < end).then(|| {
            eprintln!("player: {id} not in queue, taking it as {ix}");
            ix
        })
    })
}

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
            paused_by_user: false,
            airplay: None,
            airplay_connecting: None,
            airplay_error: None,
            local_volume: None,
            devices: Vec::new(),
            searching: false,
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
                eprintln!("player: state {} at {:.0}/{:.0} s", self.state, self.time, self.duration);
                // MusicKit only knows its small window: going on past it (should it ever run dry)
                // and looping the whole queue are ours to do. Only at the natural end of a song,
                // so a queue being replaced doesn't count.
                let at_end = self.duration > 0.0 && self.time > self.duration - 5.0;
                let last = self.index.is_some_and(|i| i + 1 >= self.queue.len());
                if at_end && self.station.is_none() && (self.state == "completed" || (self.state == "ended" && last)) {
                    match self.index {
                        Some(i) if i + 1 < self.queue.len() => {
                            eprintln!("player: MusicKit ran out at {i}, going on");
                            self.start_at(i + 1, cx);
                        }
                        Some(_) if self.repeat == Repeat::All => self.start_at(0, cx),
                        _ => {}
                    }
                }
                // After a song ends MusicKit starts the next by itself, but it has been seen to
                // just stop there (with the next songs queued). If it hasn't moved on a few
                // seconds later, we do; never after a pause the user asked for.
                if at_end && self.station.is_none() && !self.paused_by_user && matches!(self.state.as_str(), "ended" | "paused" | "stopped") {
                    let at = self.index;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(4)).await;
                        let _ = this.update(cx, |p, cx| match at {
                            Some(i) if p.index == at && !p.paused_by_user && !p.is_playing() && i + 1 < p.queue.len() => {
                                eprintln!("player: stuck after {i} ({}), going on", p.state);
                                p.start_at(i + 1, cx);
                            }
                            _ => {}
                        });
                    })
                    .detach();
                }
            }
            Some("item") => {
                self.on_item(&e);
                eprintln!("player: item {:?} -> index {:?} window {:?} queue {}", e["id"], self.index, self.window, self.queue.len());
            }
            Some("time") => {
                // Over AirPlay the receiver plays a little behind the page: show what is heard,
                // so the lyrics stay in step.
                let behind = if self.airplay.is_some() { crate::airplay::DELAY } else { 0.0 };
                self.time = (e["time"].as_f64().unwrap_or(0.0) - behind).max(0.0);
                self.duration = e["duration"].as_f64().unwrap_or(0.0);
                if self.airplay.as_ref().is_some_and(|s| !s.alive()) {
                    let name = self.airplay.as_ref().map(|s| s.device.name.clone()).unwrap_or_default();
                    eprintln!("airplay: {name} went away");
                    self.airplay_to(None, cx);
                }
            }
            Some("started") => eprintln!("player: setQueue took {} ms", e["ms"]),
            // Debug builds only: lets tests drive the same code path as a click (window.ipc from DevTools).
            Some("debugApp") if cfg!(debug_assertions) => cx.emit(PlayerEvent::Debug(e.clone())),
            Some("debugPlay") if cfg!(debug_assertions) => {
                let tracks: Vec<Track> = serde_json::from_value(e["tracks"].clone()).unwrap_or_default();
                if e["shuffle"] == true { self.play_shuffled(Arc::new(tracks), cx) } else { self.play(Arc::new(tracks), 0, cx) }
            }
            // A song shown as paused at `time` without streaming it (screenshots while another
            // device of the account plays: a second stream would stop that one).
            Some("debugShow") if cfg!(debug_assertions) => {
                self.queue = serde_json::from_value(e["tracks"].clone()).unwrap_or_default();
                if let Some(t) = self.queue.first() {
                    self.duration = t.duration_ms as f64 / 1000.0;
                    self.time = e["time"].as_f64().unwrap_or(0.0);
                    self.index = Some(0);
                    self.window = (0, 1);
                    self.live = None;
                    self.station = None;
                    self.state = "paused".into();
                }
            }
            Some("error") => {
                eprintln!("engine error: {}", s("message"));
                self.error = Some(s("message"));
                // A song that can't be played leaves MusicKit standing: skip it.
                if s("message").starts_with("playback") {
                    let at = self.index;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(3)).await;
                        let _ = this.update(cx, |p, cx| {
                            if p.index == at && p.state != "playing" && p.station.is_none() && !p.paused_by_user {
                                eprintln!("player: skipping a song that failed");
                                p.next(cx);
                            }
                        });
                    })
                    .detach();
                }
            }
            _ => {}
        }
        cx.notify();
    }

    /// MusicKit moved to another song: find it in our queue and keep the window filled.
    fn on_item(&mut self, e: &Value) {
        let Some(id) = e["id"].as_str() else { return };
        let current = self.index.filter(|_| self.station.is_none());
        let Some(ix) = locate(&self.queue, self.window, current, id, e["title"].as_str().unwrap_or_default()) else {
            // Not ours: a radio station's song. Show what MusicKit reports.
            self.live = Some(Track {
                id: id.into(),
                catalog_id: Some(id.into()),
                title: e["title"].as_str().unwrap_or_default().into(),
                artist: e["artist"].as_str().unwrap_or_default().into(),
                album: e["album"].as_str().unwrap_or_default().into(),
                duration_ms: e["durationMs"].as_u64().unwrap_or(0),
                artwork: e["artwork"].as_str().map(Into::into),
                // Radio songs have lyrics too.
                lyrics: e["lyrics"].as_bool().unwrap_or(false),
                ..Default::default()
            });
            return;
        };
        self.live = None;
        self.index = Some(ix);
        if let Some(s) = &self.airplay {
            let t = &self.queue[ix];
            s.set_track(&t.title, &t.artist, &t.album);
        }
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
        self.paused_by_user = false;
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
        self.paused_by_user = self.is_playing();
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
        match &self.airplay {
            Some(s) => s.set_volume(self.volume),
            None => self.call("volume", &[json!(self.volume)]),
        }
        // Saved in steps, not on every pixel of a drag (and not the receiver's).
        if self.airplay.is_none() && ((self.volume - self.settings.volume).abs() >= 0.05 || self.volume == 0.0 || self.volume == 1.0) {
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
        self.airplay_to(None, cx);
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

    /// Start looking for AirPlay receivers (on first opening the menu: the search makes Windows
    /// ask once whether the app may use the network).
    pub fn search_devices(&mut self, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.searching, true) {
            return;
        }
        match crate::airplay::discover() {
            Ok(mut found) => {
                cx.spawn(async move |this, cx| {
                    while let Some(list) = found.next().await {
                        if this.update(cx, |p, cx| {
                            p.devices = list;
                            cx.notify();
                        })
                        .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(err) => eprintln!("airplay: search failed: {err:#}"),
        }
    }

    /// Play on an AirPlay receiver, or back on this PC (None).
    pub fn airplay_to(&mut self, device: Option<crate::airplay::Device>, cx: &mut Context<Self>) {
        let Some(device) = device else {
            self.airplay_connecting = None;
            if self.airplay.take().is_some() {
                self.volume = self.local_volume.take().unwrap_or(self.volume);
                self.call("airplay", &[json!(false)]);
                self.call("volume", &[json!(self.volume)]);
            }
            return cx.notify();
        };
        if self.airplay.as_ref().is_some_and(|s| s.device == device) {
            return;
        }
        self.airplay_connecting = Some(device.name.clone());
        self.airplay_error = None;
        cx.notify();
        let name = device.name.clone();
        let connect = cx.background_executor().spawn(async move { crate::airplay::Session::connect(device) });
        cx.spawn(async move |this, cx| {
            let result = connect.await;
            let _ = this.update(cx, |p, cx| {
                if p.airplay_connecting.as_deref() != Some(name.as_str()) {
                    return; // chose something else meanwhile
                }
                p.airplay_connecting = None;
                match result {
                    Ok(session) => {
                        // Never start a speaker in the next room at full blast: at most 40 %.
                        if p.airplay.is_none() {
                            p.local_volume = Some(p.volume);
                        }
                        p.volume = p.volume.min(0.4);
                        session.set_volume(p.volume);
                        if let Some(t) = p.current() {
                            session.set_track(&t.title, &t.artist, &t.album);
                        }
                        session.take_audio();
                        p.airplay = Some(session);
                        p.call("airplay", &[json!(true)]);
                    }
                    Err(err) => {
                        eprintln!("airplay: {name}: {err:#}");
                        p.airplay_error = Some(crate::i18n::trf("Verbindung mit {} fehlgeschlagen", &name));
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn call(&self, method: &str, args: &[Value]) {
        if let Some(engine) = &self.engine {
            engine.call(method, args);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Track, locate};

    #[test]
    fn finds_songs_even_under_another_id() {
        let t = |id: &str, title: &str| Track { id: id.into(), catalog_id: Some(id.into()), title: title.into(), ..Default::default() };
        let queue = vec![t("1", "A"), t("2", "B"), t("3", "C"), t("4", "D")];
        assert_eq!(locate(&queue, (0, 3), Some(0), "2", "B"), Some(1));
        // An equivalent release of the next song: still the next one.
        assert_eq!(locate(&queue, (0, 3), Some(1), "99", "C"), Some(2));
        // The current song reported again under another id stays current.
        assert_eq!(locate(&queue, (0, 3), Some(1), "98", "B"), Some(1));
        // Past what MusicKit holds, or a radio station playing: not ours.
        assert_eq!(locate(&queue, (0, 3), Some(2), "97", "X"), None);
        assert_eq!(locate(&queue, (0, 3), None, "97", "X"), None);
    }
}
