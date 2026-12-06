//! Windows share sheet ("Teilen") via DataTransferManager.

use std::cell::Cell;

use gpui_kit::Window;
use windows::ApplicationModel::DataTransfer::{DataRequestedEventArgs, DataTransferManager};
use windows::Foundation::{TypedEventHandler, Uri};
use windows::Win32::Foundation::HWND;
use windows::Win32::UI::Shell::IDataTransferManagerInterop;
use windows::core::{HSTRING, factory};
use wry::raw_window_handle::{HasWindowHandle, RawWindowHandle};

thread_local! {
    // Previous DataRequested handler; removed first so each share sends the latest URL.
    static TOKEN: Cell<Option<i64>> = const { Cell::new(None) };
}

#[allow(dead_code)]
pub fn share(window: &Window, title: &str, url: &str) {
    if let Err(err) = try_share(window, title, url) {
        eprintln!("share: {err:?}");
    }
}

fn try_share(window: &Window, title: &str, url: &str) -> anyhow::Result<()> {
    // Fully qualified: gpui's inherent Window::window_handle shadows the trait method.
    let RawWindowHandle::Win32(handle) = HasWindowHandle::window_handle(window)?.as_raw() else {
        anyhow::bail!("not a Win32 window");
    };
    let hwnd = HWND(handle.hwnd.get() as _);
    let interop = factory::<DataTransferManager, IDataTransferManagerInterop>()?;
    let manager: DataTransferManager = unsafe { interop.GetForWindow(hwnd)? };
    if let Some(token) = TOKEN.take() {
        let _ = manager.RemoveDataRequested(token);
    }
    let (title, url) = (HSTRING::from(title), HSTRING::from(url));
    let handler = TypedEventHandler::<DataTransferManager, DataRequestedEventArgs>::new(move |_, args| {
        let data = args.ok()?.Request()?.Data()?;
        data.Properties()?.SetTitle(&title)?; // the share UI rejects packages without a title
        data.SetWebLink(&Uri::CreateUri(&url)?)?;
        Ok(())
    });
    TOKEN.set(Some(manager.DataRequested(&handler)?));
    unsafe { interop.ShowShareUIForWindow(hwnd)? };
    Ok(())
}
