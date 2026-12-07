//! Windows shell integration: only one copy runs (starting the app again brings its window back,
//! the taskbar menu's controls reach it), play/pause/next/previous in the taskbar icon's menu,
//! and closing into the notification area while the music keeps playing.

use std::sync::{
    OnceLock,
    atomic::{AtomicBool, AtomicIsize, Ordering},
};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HINSTANCE, HWND, LPARAM, LRESULT, POINT, PROPERTYKEY, WPARAM};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, StructuredStorage::PROPVARIANT};
use windows::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS};
use windows::Win32::UI::Shell::Common::{IObjectArray, IObjectCollection};
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{DestinationList, EnumerableObjectCollection, ICustomDestinationList, IShellLinkW, ITaskbarList, ShellLink, TaskbarList};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Shell::{DefSubclassProc, NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, SetWindowSubclass, Shell_NotifyIconW};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, GUID, HSTRING, Interface, PCWSTR};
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
        if let Some(h) = app_icon(false) {
            icon.hIcon = h;
        }
        for (dst, src) in icon.szTip.iter_mut().zip("Apple Music".encode_utf16()) {
            *dst = src;
        }
        let _ = Shell_NotifyIconW(NIM_ADD, &icon);
    }
    send(Some(Command::Hidden));
    false
}

/// Minimized or in the notification area: nothing of the window shows.
pub fn window_hidden() -> bool {
    let h = WINDOW.load(Ordering::Relaxed);
    h != 0 && unsafe { IsIconic(HWND(h as _)).as_bool() || !IsWindowVisible(HWND(h as _)).as_bool() }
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

/// The app icon (resource 1, see build.rs) at the small or large system size.
fn app_icon(large: bool) -> Option<HICON> {
    unsafe {
        let module = GetModuleHandleW(None).ok().map(|m| HINSTANCE(m.0));
        let (w, h) = if large { (SM_CXICON, SM_CYICON) } else { (SM_CXSMICON, SM_CYSMICON) };
        let icon = LoadImageW(module, PCWSTR(1 as _), IMAGE_ICON, GetSystemMetrics(w), GetSystemMetrics(h), LR_DEFAULTCOLOR).ok()?;
        Some(HICON(icon.0))
    }
}

/// Play/pause, next and previous at the top of the taskbar icon's menu, under "Steuerung" and
/// with their symbols (icons 2-4 of the exe). Each starts the app with `--dock-action N`, which
/// `hand_over` passes to the running copy. Off = no list.
pub fn taskbar_menu(on: bool) {
    if let Err(err) = write_jump_list(on) {
        eprintln!("taskbar menu: {err:?}");
    }
}

fn write_jump_list(on: bool) -> windows::core::Result<()> {
    // System.Title: the text the jump list shows for a link.
    const TITLE: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0xf29f85e0_4ff9_1068_ab91_08002b27b3d9), pid: 2 };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let list: ICustomDestinationList = CoCreateInstance(&DestinationList, None, CLSCTX_INPROC_SERVER)?;
        if !on {
            return list.DeleteList(PCWSTR::null());
        }
        let mut slots = 0;
        // Entries the user removed from the list must not come back (Windows refuses the list then).
        let removed: IObjectArray = list.BeginList(&mut slots)?;
        let mut gone = Vec::new();
        for i in 0..removed.GetCount()? {
            let link: IShellLinkW = removed.GetAt(i)?;
            let mut args = [0u16; 64];
            link.GetArguments(&mut args)?;
            gone.push(String::from_utf16_lossy(&args).trim_end_matches(' ').to_string());
        }
        let exe = HSTRING::from(std::env::current_exe().unwrap_or_default().as_os_str());
        let items: IObjectCollection = CoCreateInstance(&EnumerableObjectCollection, None, CLSCTX_INPROC_SERVER)?;
        for (i, (label, icon)) in [(tr("Wiedergabe / Pause"), 2), (tr("Nächster Titel#skip"), 3), (tr("Vorheriger Titel"), 4)].into_iter().enumerate() {
            let args = format!("--dock-action {i}");
            if gone.contains(&args) {
                continue;
            }
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&exe)?;
            link.SetArguments(&HSTRING::from(args))?;
            link.SetDescription(&HSTRING::from(label))?;
            // Negative index = resource id.
            link.SetIconLocation(&exe, -icon)?;
            let store: IPropertyStore = link.cast()?;
            store.SetValue(&TITLE, &PROPVARIANT::from(label))?;
            store.Commit()?;
            items.AddObject(&link)?;
        }
        list.AppendCategory(&HSTRING::from(tr("Steuerung")), &items)?;
        list.CommitList()
    }
}

/// Apple's sign-in opens in a popup of the web view, which Windows shows as a separate app with
/// the web view's icon. Our web view's popups become windows of the app instead: owned by its
/// window (so no taskbar button of their own; it comes back to the front when they close) and
/// with its icon.
pub fn brand_popups() {
    let me = std::process::id();
    let mut ours = Vec::new();
    unsafe {
        // Our WebView2 browser process is started by us; its popups are its top-level windows.
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return };
        let mut entry = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut ok = Process32FirstW(snap, &mut entry).is_ok();
        while ok {
            if entry.th32ParentProcessID == me {
                ours.push(entry.th32ProcessID);
            }
            ok = Process32NextW(snap, &mut entry).is_ok();
        }
        let _ = CloseHandle(snap);
        let (Some(small), Some(large)) = (app_icon(false), app_icon(true)) else { return };
        let state = (ours, small, large, hwnd());
        unsafe extern "system" fn each(popup: HWND, data: LPARAM) -> BOOL {
            let (ours, small, large, app) = unsafe { &*(data.0 as *const (Vec<u32>, HICON, HICON, HWND)) };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(popup, Some(&mut pid)) };
            // Real windows only (title bar), not the web view's menus and tooltips.
            let framed = unsafe { GetWindowLongW(popup, GWL_STYLE) } as u32 & WS_CAPTION.0 == WS_CAPTION.0;
            if !ours.contains(&pid) || !framed || !unsafe { IsWindowVisible(popup) }.as_bool() {
                return BOOL(1);
            }
            unsafe {
                if GetWindowLongPtrW(popup, GWLP_HWNDPARENT) != app.0 as isize {
                    SetWindowLongPtrW(popup, GWLP_HWNDPARENT, app.0 as isize);
                    let ex = GetWindowLongW(popup, GWL_EXSTYLE) & !(WS_EX_APPWINDOW.0 as i32);
                    SetWindowLongW(popup, GWL_EXSTYLE, ex);
                    // The taskbar keeps a button it already made; take it away.
                    if let Ok(bar) = CoCreateInstance::<_, ITaskbarList>(&TaskbarList, None, CLSCTX_INPROC_SERVER) {
                        let _ = bar.HrInit();
                        let _ = bar.DeleteTab(popup);
                    }
                }
                SendMessageW(popup, WM_SETICON, Some(WPARAM(ICON_SMALL as usize)), Some(LPARAM(small.0 as isize)));
                SendMessageW(popup, WM_SETICON, Some(WPARAM(ICON_BIG as usize)), Some(LPARAM(large.0 as isize)));
            }
            BOOL(1)
        }
        let _ = EnumWindows(Some(each), LPARAM(&state as *const _ as isize));
    }
}
