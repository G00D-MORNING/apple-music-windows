//! Animated covers: Apple's motion artwork (HLS whose variants are single fragmented MP4 files)
//! downloaded once at a size that fits, decoded by Windows Media Foundation on its own thread,
//! frames drawn by a small view so only the cover re-renders, not the page.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::Context as _;
use futures::AsyncReadExt as _;
use gpui_kit::http_client::HttpClient;
use gpui_kit::*;

use crate::token::data_dir;

/// One decoded frame, BGRA.
pub struct Frame {
    width: u32,
    height: u32,
    bgra: Vec<u8>,
}

/// A looping decoder thread; dropping it stops the thread.
struct Decoder {
    latest: Arc<Mutex<Option<Frame>>>,
    stop: Arc<AtomicBool>,
}

impl Decoder {
    fn start(path: PathBuf) -> Self {
        let (latest, stop) = (Arc::new(Mutex::new(None)), Arc::new(AtomicBool::new(false)));
        let (l, s) = (latest.clone(), stop.clone());
        std::thread::spawn(move || {
            if let Err(err) = decode(&path, &mut |f| *l.lock().unwrap() = Some(f), &s) {
                eprintln!("motion: {err:?}");
            }
        });
        Self { latest, stop }
    }
}

impl Drop for Decoder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// The animated cover of one item. Shows nothing until the first frame is decoded, so the static
/// artwork underneath stays visible meanwhile.
pub struct MotionView {
    pub url: String,
    decoder: Option<Decoder>,
    image: Option<Arc<RenderImage>>,
    /// Fill a wide box, cropping (artist heroes); else fit exactly (square covers).
    cover: bool,
    radius: f32,
}

impl MotionView {
    /// `px`: device pixels the cover is drawn at (picks the download size).
    pub fn new(url: String, px: u32, cover: bool, radius: f32, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Some(image) = this.image.take() {
                cx.drop_image(image, None);
            }
        })
        .detach();
        let (http, master) = (cx.http_client(), url.clone());
        cx.spawn(async move |this, cx| {
            let path = match file(&http, &master, px.min(1280)).await {
                Ok(path) => path,
                Err(err) => return eprintln!("motion {master}: {err:#}"),
            };
            if this.update(cx, |this, _| this.decoder = Some(Decoder::start(path))).is_err() {
                return;
            }
            // Pick up new frames ~30 times a second until the view is gone.
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let alive = this.update(cx, |this, cx| {
                    let Some(f) = this.decoder.as_ref().and_then(|d| d.latest.lock().unwrap().take()) else { return };
                    let Some(buffer) = image::RgbaImage::from_raw(f.width, f.height, f.bgra) else { return };
                    // GPUI's RenderImage holds BGRA, which is what Media Foundation gave us.
                    let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]));
                    if let Some(old) = this.image.replace(image) {
                        cx.drop_image(old, None);
                    }
                    cx.notify();
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        Self { url, decoder: None, image: None, cover, radius }
    }
}

impl Render for MotionView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        match &self.image {
            Some(image) => img(ImageSource::Render(image.clone())).size_full().object_fit(if self.cover { ObjectFit::Cover } else { ObjectFit::Fill }).rounded(crate::ui::u(self.radius)).into_any_element(),
            None => div().into_any_element(),
        }
    }
}

/// The motion cover's MP4 for `master` (.m3u8): the smallest H.264 variant at least `px` wide,
/// cached on disk.
async fn file(http: &Arc<dyn HttpClient>, master: &str, px: u32) -> anyhow::Result<PathBuf> {
    let hash = master.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3));
    let path = data_dir().join("motion").join(format!("{hash:016x}-{px}.mp4"));
    if path.exists() {
        return Ok(path);
    }
    let variant = resolve(master, &pick(&text(http, master).await?, px).context("no H.264 variant")?);
    let media = text(http, &variant).await?;
    let mp4 = media.lines().find_map(|l| l.strip_prefix("#EXT-X-MAP:URI=\"")).and_then(|r| r.split('"').next()).context("no init segment")?;
    // shortcut: only variants stored as one MP4 with byte-range segments (all Apple motion art so
    // far); split segment files would need concatenating.
    anyhow::ensure!(media.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()).all(|l| l.trim() == mp4), "segmented variant");
    let bytes = fetch(http, &resolve(&variant, mp4)).await?;
    std::fs::create_dir_all(path.parent().expect("motion dir"))?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, bytes)?;
    std::fs::rename(&tmp, &path)?;
    Ok(path)
}

async fn fetch(http: &Arc<dyn HttpClient>, url: &str) -> anyhow::Result<Vec<u8>> {
    let mut res = http.get(url, Default::default(), true).await?;
    anyhow::ensure!(res.status().is_success(), "status {}", res.status());
    let mut bytes = Vec::new();
    res.body_mut().read_to_end(&mut bytes).await?;
    Ok(bytes)
}

async fn text(http: &Arc<dyn HttpClient>, url: &str) -> anyhow::Result<String> {
    Ok(String::from_utf8(fetch(http, url).await?)?)
}

/// URI of the smallest H.264 (avc1) variant at least `px` wide, else the largest.
fn pick(master: &str, px: u32) -> Option<String> {
    let mut variants = Vec::new();
    let mut lines = master.lines();
    while let Some(line) = lines.next() {
        let Some(attrs) = line.strip_prefix("#EXT-X-STREAM-INF:") else { continue };
        let uri = lines.next()?.trim();
        if !attrs.contains("avc1") {
            continue; // HEVC needs a paid codec on many Windows installs
        }
        let attr = |key: &str| attrs.split(',').find_map(|kv| kv.strip_prefix(key));
        let width = attr("RESOLUTION=").and_then(|r| r.split('x').next()?.parse::<u32>().ok()).unwrap_or(0);
        let bandwidth = attr("BANDWIDTH=").and_then(|b| b.parse::<u64>().ok()).unwrap_or(0);
        variants.push((width, bandwidth, uri.to_string()));
    }
    variants.sort_by_key(|(w, b, _)| (*w, *b));
    variants.iter().find(|(w, ..)| *w >= px).or(variants.last()).map(|(.., uri)| uri.clone())
}

/// `rel` against the playlist URL `base`.
fn resolve(base: &str, rel: &str) -> String {
    if rel.starts_with("http") { rel.to_string() } else { format!("{}{rel}", &base[..base.rfind('/').map_or(0, |i| i + 1)]) }
}

/// Decode `path` in a loop, calling `frame` at each frame's time, until `stop`.
fn decode(path: &Path, frame: &mut dyn FnMut(Frame), stop: &AtomicBool) -> windows::core::Result<()> {
    use windows::{
        Win32::{
            Media::MediaFoundation::*,
            System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
        },
        core::{HSTRING, Interface as _},
    };
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
        MFStartup(MF_VERSION, MFSTARTUP_NOSOCKET)?;
        let result = (|| {
            let mut attrs = None;
            MFCreateAttributes(&mut attrs, 1)?;
            let attrs = attrs.expect("attributes");
            // Let Media Foundation convert to RGB32 for us.
            attrs.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1)?;
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            let open = || -> windows::core::Result<IMFSourceReader> {
                let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), &attrs)?;
                let want = MFCreateMediaType()?;
                want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32)?;
                reader.SetCurrentMediaType(stream, None, &want)?;
                Ok(reader)
            };
            let mut reader = open()?;
            let got = reader.GetCurrentMediaType(stream)?;
            let size = got.GetUINT64(&MF_MT_FRAME_SIZE)?;
            let (w, h) = ((size >> 32) as usize, (size & 0xffff_ffff) as usize);
            // Frame times start anywhere; play them relative to the first one.
            let (mut clock, mut first) = (Instant::now(), None);
            while !stop.load(Ordering::Relaxed) {
                let (mut flags, mut time) = (0u32, 0i64);
                let mut sample = None;
                reader.ReadSample(stream, 0, None, Some(&mut flags), Some(&mut time), Some(&mut sample))?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    // Loop, like Apple's covers (reopening is cheaper to write than a seek).
                    reader = open()?;
                    (clock, first) = (Instant::now(), None);
                    continue;
                }
                let Some(sample) = sample else { continue };
                // Rows are padded (486 px wide, 512 px apart). The sample's own buffer is usually 2D
                // and tells the real pitch (and points at the top row even when stored bottom-up);
                // otherwise the pitch is what the plain buffer holds per row.
                let row = w * 4;
                let mut bgra = vec![0u8; row * h];
                let copy = |top: *const u8, pitch: isize, bgra: &mut [u8]| {
                    for y in 0..h {
                        let line = std::slice::from_raw_parts(top.offset(y as isize * pitch), row);
                        bgra[y * row..(y + 1) * row].copy_from_slice(line);
                    }
                };
                if let Ok(buffer) = sample.GetBufferByIndex(0)?.cast::<IMF2DBuffer>() {
                    let (mut top, mut pitch) = (std::ptr::null_mut(), 0i32);
                    buffer.Lock2D(&mut top, &mut pitch)?;
                    copy(top, pitch as isize, &mut bgra);
                    buffer.Unlock2D()?;
                } else {
                    let buffer = sample.ConvertToContiguousBuffer()?;
                    let (mut top, mut len) = (std::ptr::null_mut(), 0u32);
                    buffer.Lock(&mut top, None, Some(&mut len))?;
                    // The decoder works on 16-pixel blocks: a 486 px frame arrives 496 px wide and
                    // tall. Take the first pitch the buffer size splits into whole rows.
                    let len = len as usize;
                    let pitch = [w.next_multiple_of(16) * 4, w.next_multiple_of(32) * 4, row]
                        .into_iter()
                        .find(|p| len % p == 0 && len / p >= h)
                        .unwrap_or((len / h).max(row));
                    copy(top, pitch as isize, &mut bgra);
                    buffer.Unlock()?;
                }
                for px in bgra.chunks_exact_mut(4) {
                    px[3] = 255; // RGB32's fourth byte is padding
                }
                let start = *first.get_or_insert(time);
                let due = clock + Duration::from_nanos((time - start).max(0) as u64 * 100);
                if let Some(wait) = due.checked_duration_since(Instant::now()) {
                    std::thread::sleep(wait);
                }
                frame(Frame { width: w as u32, height: h as u32, bgra });
            }
            Ok(())
        })();
        let _ = MFShutdown();
        CoUninitialize();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::{decode, pick, resolve};
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn picks_variants() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:AVERAGE-BANDWIDTH=9,BANDWIDTH=2295866,CODECS=\"avc1.64001f\",RESOLUTION=768x768\nhi.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=2257726,CODECS=\"hvc1.2\",RESOLUTION=360x360\nhevc.m3u8\n\
            #EXT-X-STREAM-INF:BANDWIDTH=276068,CODECS=\"avc1.64001f\",RESOLUTION=360x360\nlo.m3u8\n";
        assert_eq!(pick(master, 300).as_deref(), Some("lo.m3u8"));
        assert_eq!(pick(master, 500).as_deref(), Some("hi.m3u8"));
        assert_eq!(pick(master, 4000).as_deref(), Some("hi.m3u8"));
        assert_eq!(resolve("https://a/b/c.m3u8", "d.mp4"), "https://a/b/d.mp4");
        assert_eq!(resolve("https://a/b/c.m3u8", "https://x/y.mp4"), "https://x/y.mp4");
    }

    /// Decodes a downloaded motion cover (set AMR_MOTION_TEST to its path) and writes frame 10
    /// as a PNG next to it, to eyeball orientation and colors.
    #[test]
    #[ignore]
    fn decodes_file() {
        let Ok(path) = std::env::var("AMR_MOTION_TEST") else { return };
        let (stop, mut n) = (AtomicBool::new(false), 0);
        decode(std::path::Path::new(&path), &mut |f| {
            n += 1;
            if n == 10 {
                let rgba: Vec<u8> = f.bgra.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0], 255]).collect();
                image::RgbaImage::from_raw(f.width, f.height, rgba).unwrap().save(format!("{path}.png")).unwrap();
                stop.store(true, Ordering::Relaxed);
            }
        }, &stop)
        .unwrap();
        assert!(n >= 10);
    }
}
