//! Invisible WebView2 running MusicKit JS: the only thing that can play Apple Music's DRM streams.
//! Rust sends commands via `evaluate_script`; the page reports back as JSON over the IPC channel.

use std::borrow::Cow;

use anyhow::Result;
use futures::channel::mpsc::UnboundedSender;
use gpui_kit::Window;
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows as _, http::Response};

const PLAYER_HTML: &str = include_str!("player.html");

pub struct Engine {
    webview: WebView,
    _context: WebContext,
}

impl Engine {
    pub fn new(window: &Window, dev_token: &str, events: UnboundedSender<serde_json::Value>) -> Result<Self> {
        // Persistent profile keeps the Apple ID login (MusicKit stores it in localStorage).
        let mut context = WebContext::new(Some(crate::token::data_dir().join("webview")));
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            // `amr` + https scheme makes wry serve https://amr.apple.com/, an apple.com origin.
            .with_https_scheme(true)
            // Replaces wry's defaults, so they are repeated here. Autoplay: commands come from Rust, not a click.
            // The background/occlusion flags keep playback running while the app is minimized.
            .with_additional_browser_args(if cfg!(debug_assertions) {
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion --disable-renderer-backgrounding --disable-background-media-suspend --disable-backgrounding-occluded-windows --disable-background-timer-throttling --autoplay-policy=no-user-gesture-required --disable-gpu --disable-gpu-compositing --enable-low-end-device-mode --renderer-process-limit=1 --disable-extensions --disable-background-networking --remote-debugging-port=9222"
            } else {
                "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,CalculateNativeWinOcclusion --disable-renderer-backgrounding --disable-background-media-suspend --disable-backgrounding-occluded-windows --disable-background-timer-throttling --autoplay-policy=no-user-gesture-required --disable-gpu --disable-gpu-compositing --enable-low-end-device-mode --renderer-process-limit=1 --disable-extensions --disable-background-networking"
            })
            .with_custom_protocol("amr".into(), |_, _| {
                Response::builder()
                    .header("Content-Type", "text/html; charset=utf-8")
                    .body(Cow::Borrowed(PLAYER_HTML.as_bytes()))
                    .expect("static response")
            })
            .with_initialization_script(format!("window.AMR_DEV_TOKEN = {};", serde_json::to_string(dev_token)?))
            .with_ipc_handler(move |req| {
                // AirPlay audio (~30 messages a second) goes straight to the sender, past the UI.
                if let Some(b64) = req.body().strip_prefix(r#"{"type":"pcm","d":""#).and_then(|s| s.strip_suffix(r#""}"#)) {
                    return crate::airplay::feed(b64);
                }
                match serde_json::from_str(req.body()) {
                    Ok(event) => _ = events.unbounded_send(event),
                    Err(err) => eprintln!("engine: bad ipc message: {err}"),
                }
            })
            // The Apple ID login opens a popup; wry blocks popups unless allowed.
            .with_new_window_req_handler(|_, _| NewWindowResponse::Allow)
            .with_devtools(cfg!(debug_assertions))
            // The engine is invisible; it must never take keyboard focus from the app.
            .with_focused(false)
            // 0x0 makes WebView2 stop media loading; a 1x1 view just outside the parent's client area
            // counts as visible but is clipped away.
            .with_bounds(Rect { position: wry::dpi::LogicalPosition::new(-4, -4).into(), size: wry::dpi::LogicalSize::new(1, 1).into() })
            .with_url("https://amr.apple.com/")
            .build_as_child(window)?;
        let _ = webview.focus_parent();
        Ok(Self { webview, _context: context })
    }

    /// Give keyboard focus back to the app window (WebView2 grabs it, e.g. after the login popup).
    pub fn release_focus(&self) {
        let _ = self.webview.focus_parent();
    }

    /// Show the page (a playing music video) over `area` of the window, or hide it again.
    pub fn set_video_area(&self, area: Option<gpui_kit::Bounds<gpui_kit::Pixels>>) {
        let rect = match area {
            Some(b) => Rect {
                position: wry::dpi::LogicalPosition::new(f32::from(b.origin.x), f32::from(b.origin.y)).into(),
                size: wry::dpi::LogicalSize::new(f32::from(b.size.width), f32::from(b.size.height)).into(),
            },
            // Hidden like at start: 1x1 just outside the window (0x0 would stall media).
            None => Rect { position: wry::dpi::LogicalPosition::new(-4, -4).into(), size: wry::dpi::LogicalSize::new(1, 1).into() },
        };
        if let Err(err) = self.webview.set_bounds(rect) {
            eprintln!("engine: video area: {err}");
        }
    }

    /// Signing out: cookies and storage of the web profile go, so the next sign-in starts clean.
    pub fn clear_data(&self) {
        if let Err(err) = self.webview.clear_all_browsing_data() {
            eprintln!("engine: clear data: {err}");
        }
    }

    /// Calls `window.amr.<method>(...args)` in the page.
    pub fn call(&self, method: &str, args: &[serde_json::Value]) {
        let args: Vec<String> = args.iter().map(|a| a.to_string()).collect();
        if let Err(err) = self.webview.evaluate_script(&format!("amr.{method}({})", args.join(","))) {
            eprintln!("engine: {method} failed: {err}");
        }
    }

}
