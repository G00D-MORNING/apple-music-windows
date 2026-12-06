//! Artwork: fetched once at the pixel size the screen needs, kept on disk, and held in memory only
//! while it's on screen (a bounded cache instead of GPUI's keep-everything default).

use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

use futures::AsyncReadExt as _;
use gpui_kit::http_client::HttpClient;
use gpui_kit::{App, Global, Hsla, ImageCache, ImageCacheError, ImageCacheItem, ImageSource, RenderImage, Resource, Rgba, Window};

use crate::token::data_dir;

pub struct Artwork {
    on_disk: HashSet<String>,
    pending: HashSet<String>,
    /// Device pixels per design unit (display scale × UI zoom).
    scale: f32,
}

impl Default for Artwork {
    fn default() -> Self {
        Self { on_disk: HashSet::new(), pending: HashSet::new(), scale: 1.0 }
    }
}

impl Global for Artwork {}

/// Called each frame with the window's display scale × UI zoom, so downloads match the screen.
pub fn set_scale(scale: f32, cx: &mut App) {
    cx.default_global::<Artwork>().scale = scale;
}

/// Device pixels per design unit now (display scale × UI zoom).
pub fn scale(cx: &mut App) -> f32 {
    cx.default_global::<Artwork>().scale
}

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

/// Image for `template` at `size` design units, or None while it downloads.
pub fn image(template: &str, size: u32, cx: &mut App) -> Option<ImageSource> {
    image_wh(template, size, size, cx)
}

/// Like `image` for a non-square size (banners, wide cards).
pub fn image_wh(template: &str, w: u32, h: u32, cx: &mut App) -> Option<ImageSource> {
    let scale = cx.default_global::<Artwork>().scale;
    // Steps of 40 px, so a slightly resized window reuses the same files.
    let fw = ((w as f32 * scale / 40.).ceil() * 40.).max(40.);
    let fh = (fw * h as f32 / w.max(1) as f32).round();
    let url = sized_wh(template, fw as u32, fh as u32);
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
            let bytes = fetch(&http, &url).await?;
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

async fn fetch(http: &Arc<dyn HttpClient>, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut res = http.get(url, Default::default(), true).await?;
    anyhow::ensure!(res.status().is_success(), "status {}", res.status());
    let mut bytes = Vec::new();
    res.body_mut().read_to_end(&mut bytes).await?;
    Ok(bytes)
}

/// Page color for artwork Apple gives none for (your own playlists): its dominant color as hex.
pub async fn dominant_hex(http: &Arc<dyn HttpClient>, template: &str) -> Option<String> {
    let bytes = fetch(http, &sized_wh(template, 32, 32)).await.ok()?;
    let img = image::load_from_memory(&bytes).ok()?.to_rgb8();
    let c: Rgba = dominant(img.pixels().map(|p| [p[0], p[1], p[2]]))?.into();
    Some(format!("{:02x}{:02x}{:02x}", (c.r * 255.) as u8, (c.g * 255.) as u8, (c.b * 255.) as u8))
}

/// The most common color bucket, weighted towards saturated pixels so a colorful cover doesn't
/// come out as muddy gray (Apple's `bgColor` works the same way).
fn dominant(pixels: impl Iterator<Item = [u8; 3]>) -> Option<Hsla> {
    let mut buckets = HashMap::<u16, (f32, [f32; 3])>::new();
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

/// Blurred artwork washes made so far (newest last) and the ones being made.
#[derive(Default)]
struct Washes {
    done: Vec<(String, Arc<RenderImage>)>,
    pending: HashSet<String>,
}

impl Global for Washes {}

/// A soft, blurred copy of the artwork: GPUI can't blur what's behind an element, so the pill
/// and the side panel get their frosted-glass color from the song instead. Made once from a
/// 32 px download; the last few stay in memory.
pub fn wash(template: &str, cx: &mut App) -> Option<Arc<RenderImage>> {
    let url = sized_wh(template, 32, 32);
    let state = cx.default_global::<Washes>();
    if let Some((_, image)) = state.done.iter().find(|(u, _)| *u == url) {
        return Some(image.clone());
    }
    if !state.pending.insert(url.clone()) {
        return None;
    }
    let http = cx.http_client();
    cx.spawn(async move |cx| {
        let made = match fetch(&http, &url).await {
            Ok(bytes) => cx.background_executor().spawn(async move { make_wash(&bytes) }).await,
            Err(err) => Err(err),
        };
        cx.update(|cx| {
            let state = cx.default_global::<Washes>();
            state.pending.remove(&url);
            match made {
                Ok(image) => {
                    state.done.push((url, Arc::new(image)));
                    if state.done.len() > 3 {
                        let (_, old) = state.done.remove(0);
                        cx.drop_image(old, None);
                    }
                }
                Err(err) => eprintln!("wash {url}: {err:#}"),
            }
            cx.refresh_windows();
        });
    })
    .detach();
    None
}

/// 32 px artwork -> 192 px blur. Large enough that GPUI's stretching (it samples past the edges
/// of small images) stays invisible.
fn make_wash(bytes: &[u8]) -> anyhow::Result<RenderImage> {
    use image::imageops::{FilterType, blur, resize};
    let small = image::load_from_memory(bytes)?.to_rgba8();
    let mut big = blur(&resize(&resize(&small, 12, 12, FilterType::Triangle), 192, 192, FilterType::Triangle), 9.0);
    // GPUI's RenderImage holds BGRA.
    big.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Ok(RenderImage::new(smallvec::smallvec![image::Frame::new(big)]))
}

/// Decoded images, kept only while they're being drawn: anything not shown for a while is freed
/// once more than `MAX` images are held. GPUI's default keeps every image ever shown.
pub struct Images {
    items: HashMap<u64, (ImageCacheItem, u64)>,
    frame: u64,
}

const MAX: usize = 160;

impl Images {
    pub fn new() -> Self {
        Self { items: HashMap::new(), frame: 0 }
    }

    /// Start of a frame: what's drawn from now on counts as in use.
    pub fn next_frame(&mut self) {
        self.frame += 1;
    }
}

impl ImageCache for Images {
    fn load(&mut self, resource: &Resource, window: &mut Window, cx: &mut App) -> Option<Result<Arc<RenderImage>, ImageCacheError>> {
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            resource.hash(&mut h);
            h.finish()
        };
        if !self.items.contains_key(&key) && self.items.len() >= MAX {
            // Free the longest-unused images that weren't drawn in this or the last frame.
            let mut old: Vec<(u64, u64)> = self.items.iter().filter(|(_, (_, f))| *f + 1 < self.frame).map(|(k, (_, f))| (*k, *f)).collect();
            old.sort_by_key(|(_, f)| *f);
            for (k, _) in old.into_iter().take(MAX / 4) {
                if let Some((item, _)) = self.items.remove(&k)
                    && let Some(Ok(image)) = item.get()
                {
                    cx.drop_image(image, Some(window));
                }
            }
        }
        let frame = self.frame;
        let entry = self.items.entry(key).or_insert_with(|| (ImageCacheItem::new(resource, cx), frame));
        entry.1 = frame;
        entry.0.use_image(window)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_templates() {
        assert_eq!(sized_wh("https://a/x/{w}x{h}bb.jpg", 80, 80), "https://a/x/80x80bb.jpg");
        assert_eq!(sized_wh("https://a/x/{w}x{h}{c}.{f}", 40, 40), "https://a/x/40x40bb.jpg");
        assert_ne!(file_for("a"), file_for("b"));
        // Mostly saturated green with some gray noise -> green wins.
        let px = std::iter::repeat_n([40u8, 200, 60], 30).chain(std::iter::repeat_n([120u8, 120, 120], 40));
        let c = dominant(px).unwrap();
        assert!((c.h * 360.0 - 128.0).abs() < 10.0, "hue {}", c.h * 360.0);
    }
}
