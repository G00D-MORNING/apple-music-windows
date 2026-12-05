//! Artwork: fetched once at the exact pixel size needed, kept on disk, so covers show instantly on
//! the next start. Also derives the tint color for playlist pages.

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
};

use futures::AsyncReadExt as _;
use gpui_kit::{App, Global, Hsla, ImageSource, Rgba};

use crate::token::data_dir;

#[derive(Default)]
pub struct Artwork {
    on_disk: HashSet<String>,
    pending: HashSet<String>,
    colors: HashMap<String, Option<Hsla>>,
}

impl Global for Artwork {}

/// Fills an mzstatic template (`…/{w}x{h}bb.jpg`, sometimes `{c}`/`{f}`) for a square size.
pub fn sized(template: &str, px: u32) -> String {
    sized_wh(template, px, px)
}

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

/// Average color of the artwork, for tinting a page. None until computed (or if it failed).
pub fn tint(template: &str, cx: &mut App) -> Option<Hsla> {
    let url = sized(template, 32);
    let state = cx.default_global::<Artwork>();
    if let Some(color) = state.colors.get(&url) {
        return *color;
    }
    state.colors.insert(url.clone(), None);
    let http = cx.http_client();
    let task = cx.background_executor().spawn(async move {
        let mut res = http.get(&url, Default::default(), true).await.ok()?;
        let mut bytes = Vec::new();
        res.body_mut().read_to_end(&mut bytes).await.ok()?;
        average(&bytes)
    });
    let key = sized(template, 32);
    cx.spawn(async move |cx| {
        let color = task.await;
        cx.update(|cx| {
            cx.default_global::<Artwork>().colors.insert(key, color);
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

fn average(bytes: &[u8]) -> Option<Hsla> {
    let img = image::load_from_memory(bytes).ok()?.to_rgb8();
    dominant(img.pixels().map(|p| [p[0], p[1], p[2]]))
}

/// The artwork's characteristic color, like Apple's `bgColor`: the most common color bucket,
/// weighted towards saturated pixels so a colorful cover doesn't come out as muddy gray.
fn dominant(pixels: impl Iterator<Item = [u8; 3]>) -> Option<Hsla> {
    let mut buckets = std::collections::HashMap::<u16, (f32, [f32; 3])>::new();
    for [r, g, b] in pixels {
        let c: Hsla = Rgba { r: r as f32 / 255.0, g: g as f32 / 255.0, b: b as f32 / 255.0, a: 1.0 }.into();
        let weight = 0.15 + c.s * (1.0 - (c.l - 0.5).abs() * 2.0);
        let key = ((r as u16 >> 5) << 6) | ((g as u16 >> 5) << 3) | (b as u16 >> 5);
        let e = buckets.entry(key).or_default();
        e.0 += weight;
        e.1 = [e.1[0] + r as f32 * weight, e.1[1] + g as f32 * weight, e.1[2] + b as f32 * weight];
    }
    let (w, sum) = buckets.into_values().max_by(|a, b| a.0.total_cmp(&b.0))?;
    Some(Rgba { r: sum[0] / w / 255.0, g: sum[1] / w / 255.0, b: sum[2] / w / 255.0, a: 1.0 }.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_templates() {
        assert_eq!(sized("https://a/x/{w}x{h}bb.jpg", 80), "https://a/x/80x80bb.jpg");
        assert_eq!(sized("https://a/x/{w}x{h}{c}.{f}", 40), "https://a/x/40x40bb.jpg");
        assert_ne!(file_for("a"), file_for("b"));
        // Mostly saturated green with some gray noise -> green wins.
        let px = std::iter::repeat_n([40u8, 200, 60], 30).chain(std::iter::repeat_n([120u8, 120, 120], 40));
        let c = dominant(px).unwrap();
        assert!((c.h * 360.0 - 128.0).abs() < 10.0, "hue {}", c.h * 360.0);
    }
}
