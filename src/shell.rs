//! Windows shell integration: only one copy runs (starting the app again brings its window back,
//! the taskbar menu's controls reach it), play/pause/next/previous in the taskbar icon's menu,
//! and closing into the notification area while the music keeps playing.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicIsize, Ordering},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui_kit::{App, MenuItem};
use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, SetWindowSubclass, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR};
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::i18n::tr;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Command {
    Show,
    Toggle,
    Next,
    Previous,
    Quit,
    /// The window went into the notification area (not sent by other copies).
    Hidden,
}

/// Commands another copy can send, by index (0 = just show the window).
const SENT: [Command; 4] = [Command::Show, Command::Toggle, Command::Next, Command::Previous];
/// Callback message of the notification area icon.
const TRAY_MSG: u32 = WM_APP + 77;

static WINDOW: AtomicIsize = AtomicIsize::new(0);
static COMMANDS: OnceLock<UnboundedSender<Command>> = OnceLock::new();
static CLOSE_TO_BACKGROUND: AtomicBool = AtomicBool::new(false);

/// Names unique per data folder, so a test copy with its own profile runs next to the real app.
fn name(prefix: &str) -> HSTRING {
    let dir = crate::token::data_dir();
    let hash = dir.to_string_lossy().bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    HSTRING::from(format!("{prefix}AppleMusicRust-{hash:016x}"))
}

fn message() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(&name("")) })
}

/// Called first thing: if the app already runs, hand it what this start was for (show its
/// window, or a taskbar menu control: `--dock-action N` from GPUI's jump list) and return true,
/// so this copy quits.
pub fn hand_over() -> bool {
    let args: Vec<String> = std::env::args().collect();
    let action = args.iter().position(|a| a == "--dock-action").and_then(|i| args.get(i + 1)?.parse::<usize>().ok());
    unsafe {
        // Held (never closed) for as long as this copy runs.
        if CreateMutexW(None, false, &name("Local\\")).is_err() || GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        // Lets the running copy bring its window to the front.
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        let _ = PostMessageW(Some(HWND_BROADCAST), message(), WPARAM(action.map_or(0, |n| n + 1)), LPARAM(0));
    }
    true
}

/// Listens on the app window for other copies and the notification area icon.
pub fn attach(window: &gpui_kit::Window) -> Option<UnboundedReceiver<Command>> {
    // Fully qualified: gpui's inherent Window::window_handle shadows the trait method.
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window).ok()?.as_raw() else { return None };
    let hwnd = HWND(handle.hwnd.get() as _);
    let (tx, rx) = unbounded();
    COMMANDS.set(tx).ok()?;
    WINDOW.store(hwnd.0 as isize, Ordering::Relaxed);
    message();
    unsafe { SetWindowSubclass(hwnd, Some(subclass), 1, 0) }.as_bool().then_some(rx)
}

fn send(command: Option<Command>) {
    if let (Some(c), Some(tx)) = (command, COMMANDS.get()) {
        let _ = tx.unbounded_send(c);
    }
}

fn hwnd() -> HWND {
    HWND(WINDOW.load(Ordering::Relaxed) as _)
}

unsafe extern "system" fn subclass(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == message() {
        send(SENT.get(wparam.0).copied());
        return LRESULT(0);
    }
    if msg == TRAY_MSG {
        match lparam.0 as u32 & 0xffff {
            WM_LBUTTONUP => send(Some(Command::Show)),
            WM_RBUTTONUP => send(tray_menu(hwnd)),
            _ => {}
        }
        return LRESULT(0);
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Right click on the notification area icon.
fn tray_menu(hwnd: HWND) -> Option<Command> {
    let items = [
        (1, tr("Wiedergabe / Pause")),
        (2, tr("Nächster Titel#skip")),
        (3, tr("Vorheriger Titel")),
        (0, ""),
        (4, tr("Apple Music öffnen")),
        (5, tr("Beenden")),
    ];
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for (id, label) in items {
            let _ = if label.is_empty() { AppendMenuW(menu, MF_SEPARATOR, 0, PCWSTR::null()) } else { AppendMenuW(menu, MF_STRING, id, &HSTRING::from(label)) };
        }
        let mut at = POINT::default();
        let _ = GetCursorPos(&mut at);
        // Without this the menu stays open when clicking elsewhere.
        let _ = SetForegroundWindow(hwnd);
        let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_RIGHTBUTTON | TPM_BOTTOMALIGN, at.x, at.y, None, hwnd, None);
        let _ = DestroyMenu(menu);
        [None, Some(Command::Toggle), Some(Command::Next), Some(Command::Previous), Some(Command::Show), Some(Command::Quit)].get(picked.0 as usize).copied().flatten()
    }
}

pub fn set_close_to_background(on: bool) {
    CLOSE_TO_BACKGROUND.store(on, Ordering::Relaxed);
}

/// The window's close button: hide into the notification area instead of quitting (when that's
/// switched on). Returns whether the window may close.
pub fn on_close() -> bool {
    if !CLOSE_TO_BACKGROUND.load(Ordering::Relaxed) || WINDOW.load(Ordering::Relaxed) == 0 {
        return true;
    }
    let hwnd = hwnd();
    unsafe {
        let _ = ShowWindow(hwnd, SW_HIDE);
        let mut icon = icon_data(hwnd);
        icon.uFlags = NIF_ICON | NIF_MESSAGE | NIF_TIP;
        icon.uCallbackMessage = TRAY_MSG;
        let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
        // Resource 1 is the app icon (see build.rs), at the small icon size.
        let size = (GetSystemMetrics(SM_CXSMICON), GetSystemMetrics(SM_CYSMICON));
        if let Ok(h) = LoadImageW(module, PCWSTR(1 as _), IMAGE_ICON, size.0, size.1, LR_DEFAULTCOLOR) {
            icon.hIcon = HICON(h.0);
        }
        for (dst, src) in icon.szTip.iter_mut().zip("Apple Music".encode_utf16()) {
            *dst = src;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &icon);
    }
    send(Some(Command::Hidden));
    false
}

/// Back from the notification area (or just to the front).
pub fn show() {
    let hwnd = hwnd();
    unsafe {
        remove_icon();
        let _ = ShowWindow(hwnd, if IsIconic(hwnd).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(hwnd);
    }
}

/// Before quitting: an icon left behind would linger until the pointer passes over it.
pub fn remove_icon() {
    let _ = unsafe { Shell_NotifyIconW(NIM_DELETE, &icon_data(hwnd())) };
}

fn icon_data(hwnd: HWND) -> NOTIFYICONDATAW {
    NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: hwnd, uID: 1, ..Default::default() }
}

/// Play/pause, next and previous at the top of the taskbar icon's menu (a jump list; GPUI starts
/// the app with `--dock-action N` for them, which `hand_over` passes on). Off = empty list.
pub fn taskbar_menu(on: bool, cx: &mut App) {
    use crate::app::{NextTrack, PreviousTrack, TogglePlay};
    let items = if on {
        vec![
            MenuItem::action(tr("Wiedergabe / Pause"), TogglePlay),
            MenuItem::action(tr("Nächster Titel#skip"), NextTrack),
            MenuItem::action(tr("Vorheriger Titel"), PreviousTrack),
        ]
    } else {
        Vec::new()
    };
    cx.set_dock_menu(items);
}
