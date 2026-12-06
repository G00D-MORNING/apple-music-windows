//! Persisted user settings: equalizer, autoplay, volume, look, language, shortcuts.

use serde::{Deserialize, Serialize};

use crate::api::{cache_read, cache_write};

pub const BANDS: [&str; 10] = ["32", "64", "125", "250", "500", "1K", "2K", "4K", "8K", "16K"];

/// Apple Music's equalizer presets (dB per band, 32 Hz … 16 kHz), names as in the German Mac app.
pub const PRESETS: &[(&str, [f32; 10])] = &[
    ("Flach", [0.0; 10]),
    ("Akustik", [5.0, 5.0, 4.0, 1.0, 1.5, 1.5, 3.5, 4.0, 3.5, 2.0]),
    ("Bass-Booster", [5.5, 4.5, 3.5, 2.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Bass-Booster stark", [8.0, 7.0, 5.5, 3.5, 1.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Sub-Bass", [9.0, 7.0, 4.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Bass & Höhen", [6.0, 5.0, 3.0, 0.0, -1.5, -1.5, 0.0, 3.0, 4.5, 5.5]),
    ("Club", [6.0, 5.5, 4.0, 1.0, 0.0, 0.0, 1.0, 2.0, 3.0, 2.0]),
    ("Trap / 808", [8.0, 6.5, 3.0, 0.0, -1.0, -0.5, 1.0, 2.0, 2.5, 3.0]),
    ("Phonk", [7.5, 6.0, 3.0, 0.5, -1.0, 0.0, 1.5, 2.5, 3.0, 2.0]),
    ("Bass-Reduzierer", [-5.5, -4.5, -3.5, -2.5, -1.5, 0.0, 0.0, 0.0, 0.0, 0.0]),
    ("Dance", [3.5, 6.5, 5.0, 0.0, 2.0, 3.5, 5.0, 4.5, 3.5, 0.0]),
    ("Deep", [5.0, 3.5, 1.5, 1.0, 3.0, 2.5, 1.5, -2.0, -3.5, -4.5]),
    ("Elektronisch", [4.5, 4.0, 1.5, 0.0, -2.0, 2.0, 1.0, 1.5, 4.0, 5.0]),
    ("Hip-Hop", [5.0, 4.5, 1.5, 3.0, -1.0, -1.0, 1.5, -0.5, 2.0, 3.0]),
    ("Höhen-Booster", [0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.5, 4.0, 4.5, 5.5]),
    ("Höhen-Reduzierer", [0.0, 0.0, 0.0, 0.0, 0.0, -1.0, -2.5, -4.0, -4.5, -5.5]),
    ("Jazz", [4.0, 3.0, 1.5, 2.0, -1.5, -1.5, 0.0, 1.5, 3.0, 3.5]),
    ("Klassik", [4.5, 3.5, 3.0, 2.5, -1.5, -1.5, 0.0, 2.0, 3.0, 3.5]),
    ("Kleine Lautsprecher", [5.5, 4.0, 3.5, 2.5, 1.0, 0.0, -1.0, -2.0, -3.0, -4.0]),
    ("Latin", [4.5, 3.0, 0.0, 0.0, -1.5, -1.5, -1.5, 0.0, 3.0, 4.5]),
    ("Loudness", [6.0, 4.0, 0.0, 0.0, -2.0, 0.0, -1.0, -5.0, 5.0, 1.0]),
    ("Lounge", [-3.0, -1.5, -0.5, 1.5, 4.0, 2.5, 0.0, -1.5, 2.0, 1.0]),
    ("Piano", [3.0, 2.0, 0.0, 2.5, 3.0, 1.5, 3.5, 4.5, 3.0, 3.5]),
    ("Pop", [-1.5, -1.0, 0.0, 2.0, 4.0, 4.0, 2.0, 0.0, -1.0, -1.5]),
    ("R&B", [2.5, 7.0, 5.5, 1.5, -2.5, -1.5, 2.0, 2.5, 3.0, 3.5]),
    ("Rock", [5.0, 4.0, 3.0, 1.5, -0.5, -1.0, 0.5, 2.5, 3.5, 4.5]),
    ("Sprache", [-3.5, -0.5, 0.0, 0.5, 3.5, 4.5, 4.0, 3.0, 1.5, 0.0]),
    ("Stimmen-Booster", [-1.5, -3.0, -3.0, 1.5, 4.0, 4.0, 3.0, 1.5, 0.0, -1.5]),
];

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub eq_on: bool,
    pub eq: [f32; 10],
    /// Preset name, or "Manuell" after dragging a band.
    pub eq_preset: String,
    pub autoplay: bool,
    pub volume: f32,
    /// UI size; 0.8 matches the web player at the browser zoom the user compares with.
    pub zoom: f32,
    pub animations: bool,
    /// Animated covers and artist heroes.
    pub motion: bool,
    /// UI language code ("system", "de", "en", "es", "fr", "zh").
    pub language: String,
    /// 256 kbit/s instead of 64.
    pub high_quality: bool,
    pub panel_width: f32,
    /// Play/pause, next and previous in the taskbar icon's menu.
    pub taskbar_controls: bool,
    /// Closing the window keeps the app (and the music) running in the notification area.
    pub close_to_background: bool,
    /// Changed shortcuts: action name -> keystroke ("ctrl-right").
    pub keys: Vec<(String, String)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            eq_on: false,
            eq: [0.0; 10],
            eq_preset: "Flach".into(),
            autoplay: true,
            volume: 1.0,
            zoom: 0.8,
            animations: true,
            motion: true,
            language: "system".into(),
            high_quality: true,
            panel_width: 330.,
            taskbar_controls: true,
            close_to_background: false,
            keys: Vec::new(),
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        cache_read("settings").unwrap_or_default()
    }

    pub fn save(&self) {
        cache_write("settings", self);
    }

    /// Gains actually applied (all zero while the equalizer is off).
    pub fn active_eq(&self) -> [f32; 10] {
        if self.eq_on { self.eq } else { [0.0; 10] }
    }
}
