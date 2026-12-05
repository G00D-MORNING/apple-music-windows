// Embeds the app icon (resource id 1, which GPUI loads for the window and taskbar).
fn main() {
    println!("cargo:rerun-if-changed=assets/app-icon.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("assets/app-icon.ico");
        // Name shown in Task Manager, Windows search results and the taskbar.
        res.set("FileDescription", "Apple Music");
        res.set("ProductName", "Apple Music");
        res.set("OriginalFilename", "Apple Music.exe");
        res.compile().expect("embedding the app icon");
    }
}
