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
    /// The downloaded video, to start decoding again after a pause.
    path: Option<PathBuf>,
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
        cx.spawn(async move |this, cx| match file(&http, &master, px.min(1280)).await {
            Ok(path) => _ = this.update(cx, |this, _| this.path = Some(path)),
            Err(err) => eprintln!("motion {master}: {err:#}"),
        })
        .detach();
        // All animated covers are ticked from one loop, so several on screen redraw in the same
        // frames instead of each forcing its own.
        let me = cx.entity().downgrade();
        let ticker = cx.default_global::<Ticker>();
        ticker.views.push(me);
        if !ticker.running {
            ticker.running = true;
            cx.spawn(async move |_, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(33)).await;
                    let more = cx.update(|cx| {
                        let views = std::mem::take(&mut cx.default_global::<Ticker>().views);
                        let alive: Vec<_> = views.into_iter().filter(|v| v.update(cx, |this, cx| this.tick(cx)).is_ok()).collect();
                        let ticker = cx.default_global::<Ticker>();
                        ticker.views.extend(alive);
                        ticker.running = !ticker.views.is_empty();
                        ticker.running
                    });
                    if !more {
                        break;
                    }
                }
            })
            .detach();
        }
        Self { url, decoder: None, path: None, image: None, cover, radius }
    }

    /// Takes the newest decoded frame (about 30 times a second). While the window is minimized
    /// or in the notification area nothing shows, so the decoder stops until it's back.
    fn tick(&mut self, cx: &mut Context<Self>) {
        if crate::shell::window_hidden() {
            self.decoder = None;
            return;
        }
        if self.decoder.is_none()
            && let Some(path) = &self.path
        {
            self.decoder = Some(Decoder::start(path.clone()));
        }
        let Some(f) = self.decoder.as_ref().and_then(|d| d.latest.lock().unwrap().take()) else { return };
        let Some(buffer) = image::RgbaImage::from_raw(f.width, f.height, f.bgra) else { return };
        // GPUI's RenderImage holds BGRA, which is what Media Foundation gave us.
        let image = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]));
        if let Some(old) = self.image.replace(image) {
            cx.drop_image(old, None);
        }
        cx.notify();
    }
}

/// The animated covers alive now, ticked together (see `MotionView::new`).
#[derive(Default)]
struct Ticker {
    views: Vec<WeakEntity<MotionView>>,
    running: bool,
}

impl Global for Ticker {}

/// Covers that play whenever their card is on screen (Home's "Made for You"): kept while their
/// card is drawn, stopped once a frame passes without it (scrolled away, another page).
#[derive(Default)]
struct Live {
    views: std::collections::HashMap<SharedString, (Entity<MotionView>, u64)>,
    frame: u64,
}

impl Global for Live {}

/// The playing cover for the card `key` (started on first use), at `px` device pixels wide.
pub fn live(key: SharedString, url: &str, px: f32, radius: f32, cx: &mut App) -> AnyView {
    let live = cx.default_global::<Live>();
    let frame = live.frame;
    if let Some((view, seen)) = live.views.get_mut(&key) {
        *seen = frame;
        return view.clone().into();
    }
    let view = cx.new(|cx| MotionView::new(url.to_string(), px as u32, false, radius, cx));
    cx.default_global::<Live>().views.insert(key, (view.clone(), frame));
    view.into()
}

/// Start of a window frame: covers whose card wasn't drawn in the last one stop.
pub fn next_frame(cx: &mut App) {
    let live = cx.default_global::<Live>();
    let frame = live.frame;
    live.views.retain(|_, (_, seen)| *seen >= frame);
    live.frame += 1;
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
            let stream = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
            // The decoder's own NV12, converted here (cheaper than Media Foundation's RGB conversion;
            // decoding on the graphics card was tried too: more CPU and RAM for these small videos).
            let open = || -> windows::core::Result<IMFSourceReader> {
                let reader = MFCreateSourceReaderFromURL(&HSTRING::from(path.as_os_str()), None)?;
                let want = MFCreateMediaType()?;
                want.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video)?;
                want.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_NV12)?;
                reader.SetCurrentMediaType(stream, None, &want)?;
                // One worker thread per cover: by default the decoder runs a thread per core for
                // each video, which cost far more than these small loops need.
                if let Ok(ex) = reader.cast::<IMFSourceReaderEx>() {
                    let mut decoder = None;
                    if ex.GetTransformForStream(stream, 0, None, &mut decoder).is_ok()
                        && let Some(attrs) = decoder.and_then(|d| d.GetAttributes().ok())
                    {
                        let _ = attrs.SetUINT32(&CODECAPI_AVDecNumWorkerThreads, 1);
                    }
                }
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
                // NV12 as the decoder gives it: a Y plane, then U/V pairs at half resolution, rows
                // and plane height padded to the decoder's 16-pixel blocks (a 486 px frame comes
                // 496 or 512 px apart). Take the first pitch the buffer size splits into whole planes.
                let buffer = sample.ConvertToContiguousBuffer()?;
                let (mut top, mut len) = (std::ptr::null_mut(), 0u32);
                buffer.Lock(&mut top, None, Some(&mut len))?;
                let len = len as usize;
                let plane = [w.next_multiple_of(16), w.next_multiple_of(32), w.next_multiple_of(64), w.next_multiple_of(128), w]
                    .into_iter()
                    .find_map(|p| {
                        let rows = len * 2 / (3 * p);
                        (len * 2 % (3 * p) == 0 && rows >= h && rows < h + 64).then_some((p, rows))
                    });
                let bgra = plane.map(|(pitch, rows)| nv12_to_bgra(std::slice::from_raw_parts(top, len), w, h, pitch, rows));
                buffer.Unlock()?;
                let Some(bgra) = bgra else { continue };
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

/// NV12 (BT.709, video range) to BGRA. `pitch`: bytes per row of both planes; `rows`: rows of the
/// padded Y plane, after which the U/V plane starts.
fn nv12_to_bgra(src: &[u8], w: usize, h: usize, pitch: usize, rows: usize) -> Vec<u8> {
    let mut out = vec![255u8; w * h * 4];
    let uv = &src[pitch * rows..];
    for y in 0..h {
        let (luma, chroma) = (&src[y * pitch..y * pitch + w], &uv[(y / 2) * pitch..(y / 2) * pitch + (w & !1)]);
        for x in 0..w {
            let c = 298 * (luma[x] as i32 - 16);
            let (u, v) = (chroma[(x & !1).min(chroma.len() - 2)] as i32 - 128, chroma[(x & !1).min(chroma.len() - 2) + 1] as i32 - 128);
            let px = &mut out[(y * w + x) * 4..(y * w + x) * 4 + 3];
            px[0] = ((c + 541 * u + 128) >> 8).clamp(0, 255) as u8;
            px[1] = ((c - 55 * u - 136 * v + 128) >> 8).clamp(0, 255) as u8;
            px[2] = ((c + 459 * v + 128) >> 8).clamp(0, 255) as u8;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode, nv12_to_bgra, pick, resolve};

    #[test]
    fn converts_nv12() {
        // 2x2 frame, pitch 4, 2 padded Y rows: white top row, black bottom row, neutral chroma.
        let mut src = vec![235, 235, 0, 0, 16, 16, 0, 0];
        src.extend([128, 128, 0, 0]);
        let px = nv12_to_bgra(&src, 2, 2, 4, 2);
        assert_eq!(&px[0..4], &[255, 255, 255, 255]);
        assert_eq!(&px[8..12], &[0, 0, 0, 255]);
    }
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
