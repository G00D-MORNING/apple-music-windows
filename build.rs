// Embeds the app icon (resource id 1, which GPUI loads for the window and taskbar) and the
// taskbar menu's play/pause, next and previous icons (ids 2-4, see shell.rs).
fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    println!("cargo:rerun-if-changed=assets/icons");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app-icon.ico");
        res.set_icon_with_id("assets/icons/playpause.ico", "2");
        res.set_icon_with_id("assets/icons/forward.ico", "3");
        res.set_icon_with_id("assets/icons/backward.ico", "4");
        // Name shown in Task Manager, Windows search results and the taskbar.
        res.set("FileDescription", "Apple Music");
        res.set("ProductName", "Apple Music");
        res.set("OriginalFilename", "Apple Music.exe");
        res.compile().expect("embedding the app icon");
    }
}
