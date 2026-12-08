// No console window; run.ps1 (dev) redirects stderr to a log file instead.
#![windows_subsystem = "windows"]

mod airplay;
mod api;
mod app;
mod engine;
mod icons;
mod i18n;
mod images;
mod library;
mod motion;
mod pages;
mod panels;
mod player;
mod player_bar;
mod settings;
mod share;
mod shell;
mod shelves;
mod eq;
mod fullscreen;
mod dialogs;
mod token;
mod ui;
mod wall;

use std::sync::Arc;

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use serde::{Deserialize, Serialize};

/// Window placement, restored on the next start.
#[derive(Serialize, Deserialize)]
struct Placement {
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    maximized: bool,
}

fn placement_path() -> std::path::PathBuf {
    token::data_dir().join("window.json")
}

/// Saved placement plus the monitor it is on (GPUI otherwise puts every new window on the primary one).
fn saved_bounds(cx: &App) -> (WindowBounds, Option<DisplayId>) {
    let saved = std::fs::read(placement_path()).ok().and_then(|b| serde_json::from_slice::<Placement>(&b).ok());
    match saved {
        Some(s) => {
            let b = Bounds::new(point(px(s.x), px(s.y)), size(px(s.w), px(s.h)));
            let display = cx.displays().into_iter().find(|d| d.bounds().contains(&b.origin)).map(|d| d.id());
            (if s.maximized { WindowBounds::Maximized(b) } else { WindowBounds::Windowed(b) }, display)
        }
        None => (WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(820.)), cx)), None),
    }
}

fn save_bounds(window: &Window) {
    let (b, maximized) = match window.window_bounds() {
        WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
        WindowBounds::Windowed(b) => (b, false),
    };
    let p = Placement {
        x: b.origin.x.into(),
        y: b.origin.y.into(),
        w: b.size.width.into(),
        h: b.size.height.into(),
        maximized,
    };
    let _ = std::fs::create_dir_all(token::data_dir());
    let _ = std::fs::write(placement_path(), serde_json::to_vec(&p).expect("serializable"));
}

fn dark_theme(window: &mut Window, cx: &mut App) {
    // Dark only, like the macOS app this mirrors.
    Theme::change(ThemeMode::Dark, Some(window), cx);
    let theme = Theme::global_mut(cx);
    theme.font_family = ui::FONT.into();
    // Menus and dialogs like the web player's: gray panel, faint rim, soft hover.
    theme.popover = rgb(0x2a2a2b).into();
    theme.border = white().opacity(0.1);
    theme.accent = white().opacity(0.08);
    theme.background = rgb(0x1f1f1f).into();
}

/// Release builds have no console: send `eprintln!` output to a log file instead, so problems
/// seen while using the installed app can be diagnosed afterwards.
#[cfg(not(debug_assertions))]
fn log_to_file() {
    use std::os::windows::io::IntoRawHandle;
    unsafe extern "system" {
        fn SetStdHandle(std_handle: u32, handle: *mut std::ffi::c_void) -> i32;
    }
    const STD_ERROR_HANDLE: u32 = -12i32 as u32;
    let _ = std::fs::create_dir_all(token::data_dir());
    if let Ok(file) = std::fs::File::create(token::data_dir().join("app.log")) {
        // std looks the handle up on every write, so this redirects all later eprintln!s.
        unsafe { SetStdHandle(STD_ERROR_HANDLE, file.into_raw_handle()) };
    }
}

fn main() {
    // Already running: that copy shows its window (or takes the taskbar menu's command).
    if shell::hand_over() {
        return;
    }
    #[cfg(not(debug_assertions))]
    log_to_file();
    gpui_kit::application().with_assets(icons::Assets).run(|cx| {
        gpui_kit::init(cx);
        if let Err(err) = cx.text_system().add_fonts(icons::fonts()) {
            eprintln!("fonts: {err:#}");
        }
        let settings = settings::Settings::load();
        i18n::set_language(&settings.language);
        shell::set_close_to_background(settings.close_to_background);
        app::bind_keys(cx, &settings.keys);
        let http = reqwest_client::ReqwestClient::user_agent(
            "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36",
        )
        .expect("http client");
        cx.set_http_client(Arc::new(http));

        let (bounds, display_id) = saved_bounds(cx);
        let options = WindowOptions {
            window_bounds: Some(bounds),
            display_id,
            titlebar: Some(TitlebarOptions { title: Some("Apple Music".into()), appears_transparent: true, traffic_light_position: None }),
            window_background: WindowBackgroundAppearance::MicaBackdrop,
            window_min_size: Some(size(px(900.), px(600.))),
            ..Default::default()
        };
        let opened = gpui_kit::open_window(options, cx, |window, cx| {
            dark_theme(window, cx);
            window.on_window_should_close(cx, |window, _| {
                save_bounds(window);
                shell::on_close()
            });
            cx.new(|cx| app::AppView::new(window, cx))
        });
        if let Err(err) = opened {
            eprintln!("could not open window: {err:#}");
            cx.quit();
        }
        cx.activate(true);
    });
}
