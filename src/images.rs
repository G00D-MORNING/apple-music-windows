//! Artwork: fetched once at the exact pixel size needed, kept on disk, so covers show instantly on
//! the next start.

use std::{collections::HashSet, path::PathBuf};

use futures::AsyncReadExt as _;
use gpui_kit::{App, Global, ImageSource};

use crate::token::data_dir;

#[derive(Default)]
pub struct Artwork {
    on_disk: HashSet<String>,
    pending: HashSet<String>,
}

impl Global for Artwork {}

/// Fills an mzstatic template (`…/{w}x{h}bb.jpg`, sometimes `{c}`/`{f}`).
pub fn sized_wh(template: &str, w: u32, h: u32) -> String {
    template
        .replace("{w}", &w.to_string())
        .replace("{h}", &h.to_string())
        .replace("{c}", "bb")
        .replace("{f}", "jpg")
}

fn file_for(url: &str) -> PathBuf {
    // FNV-1a: stable across runs and Rust versions, unlike std's hasher.
    let hash = url.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    data_dir().join("art").join(format!("{hash:016x}.jpg"))
}

/// Image for `template` at `px` logical pixels (fetched at 2x for HiDPI), or None while it downloads.
pub fn image(template: &str, px: u32, cx: &mut App) -> Option<ImageSource> {
    image_wh(template, px, px, cx)
}

/// Like `image` for a non-square size (artist banners).
pub fn image_wh(template: &str, w: u32, h: u32, cx: &mut App) -> Option<ImageSource> {
    let url = sized_wh(template, w * 2, h * 2);
    let path = file_for(&url);
    let state = cx.default_global::<Artwork>();
    if state.on_disk.contains(&url) {
        return Some(path.into());
    }
    if path.exists() {
        state.on_disk.insert(url);
        return Some(path.into());
    }
    if state.pending.insert(url.clone()) {
        download(url, path, cx);
    }
    None
}

fn download(url: String, path: PathBuf, cx: &mut App) {
    let http = cx.http_client();
    cx.spawn(async move |cx| {
        let result: anyhow::Result<()> = async {
            let mut res = http.get(&url, Default::default(), true).await?;
            anyhow::ensure!(res.status().is_success(), "status {}", res.status());
            let mut bytes = Vec::new();
            res.body_mut().read_to_end(&mut bytes).await?;
            std::fs::create_dir_all(path.parent().expect("art dir"))?;
            let tmp = path.with_extension("tmp");
            std::fs::write(&tmp, bytes)?;
            std::fs::rename(&tmp, &path)?;
            Ok(())
        }
        .await;
        cx.update(|cx| {
            let state = cx.default_global::<Artwork>();
            state.pending.remove(&url);
            match result {
                Ok(()) => _ = state.on_disk.insert(url),
                Err(err) => eprintln!("artwork {url}: {err:#}"),
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_templates() {
        assert_eq!(sized_wh("https://a/x/{w}x{h}bb.jpg", 80, 80), "https://a/x/80x80bb.jpg");
        assert_eq!(sized_wh("https://a/x/{w}x{h}{c}.{f}", 40, 40), "https://a/x/40x40bb.jpg");
        assert_ne!(file_for("a"), file_for("b"));
    }
}
