//! Sign-in page background: tilted rows of chart albums, playlists and songs drifting slowly,
//! every other row the other way (like Steam's sign-in wall), faint under the page's gradient.
//! GPUI can't rotate elements, so each cover is rotated once on the CPU.

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use futures::future::join_all;
use gpui_kit::*;
use image::RgbaImage;

use crate::{api::Api, images, ui::u};

/// Row tilt (radians; rows fall to the right) and drift speed (design px per second).
const ANGLE: f32 = 0.33;
const SPEED: f32 = 9.;
/// Cover side and gap (design px), cover download size (px).
const SIDE: f32 = 170.;
const GAP: f32 = 18.;
const FETCH: u32 = 200;
/// How strongly the covers show through.
const OPACITY: f32 = 0.2;

pub struct Wall {
    tiles: Vec<Arc<RenderImage>>,
    start: Instant,
    /// Redraws ~30 times a second while the wall moves.
    ticker: Option<Task<()>>,
}

impl Wall {
    pub fn new(dev_token: String, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| this.tiles.drain(..).for_each(|t| cx.drop_image(t, None))).detach();
        let http = cx.http_client();
        cx.spawn(async move |this, cx| {
            // Signed out there is no storefront yet: the Windows region's charts.
            let api = Api::new(http.clone(), dev_token, String::new(), region());
            let Ok(v) = api.get(&api.catalog("/charts?types=albums,playlists,songs&limit=40")).await else { return };
            let mut urls: Vec<String> = ["albums", "playlists", "songs"]
                .iter()
                .flat_map(|k| v["results"][k][0]["data"].as_array().cloned().unwrap_or_default())
                .filter_map(|d| d["attributes"]["artwork"]["url"].as_str().map(|t| images::sized_wh(t, FETCH, FETCH)))
                .collect();
            urls.sort();
            urls.dedup();
            fastrand::shuffle(&mut urls);
            urls.truncate(36);
            let downloads = join_all(urls.iter().map(|url| images::fetch(&http, url))).await;
            let tiles: Vec<RenderImage> = cx
                .background_executor()
                .spawn(async move { downloads.into_iter().filter_map(|b| tilt(&image::load_from_memory(&b.ok()?).ok()?.to_rgba8(), ANGLE)).collect() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.tiles = tiles.into_iter().map(Arc::new).collect();
                this.start = Instant::now();
                this.ticker = Some(cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor().timer(Duration::from_millis(33)).await;
                        if this.update(cx, |_, cx| cx.notify()).is_err() {
                            break;
                        }
                    }
                }));
                cx.notify();
            });
        })
        .detach();
        Self { tiles: Vec::new(), start: Instant::now(), ticker: None }
    }
}

impl Render for Wall {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let mut wall = div().absolute().inset_0().overflow_hidden();
        if self.tiles.is_empty() {
            return wall;
        }
        // Window size in design units (the UI zoom is the rem size).
        let unit = f32::from(window.rem_size()) / 16.;
        let (w, h) = (f32::from(window.viewport_size().width) / unit, f32::from(window.viewport_size().height) / unit);
        let (sin, cos) = ANGLE.sin_cos();
        let pitch = SIDE + GAP;
        let boxed = SIDE * (sin.abs() + cos.abs());
        let diag = (w * w + h * h).sqrt();
        let rows = (diag / pitch / 2.).ceil() as i32 + 1;
        let per_row = (diag / pitch).ceil() as i32 + 3;
        let len = per_row as f32 * pitch;
        let t = self.start.elapsed().as_secs_f32();
        let fade = OPACITY * (t / 1.5).min(1.);
        for r in -rows..=rows {
            let dir = if r % 2 == 0 { 1. } else { -1. };
            for k in 0..per_row {
                // Along the row, wrapping around off-screen; across, one row per pitch.
                let along = (k as f32 * pitch + dir * SPEED * t).rem_euclid(len) - len / 2.;
                let across = r as f32 * pitch;
                let (x, y) = (w / 2. + cos * along - sin * across, h / 2. + sin * along + cos * across);
                if x < -boxed || y < -boxed || x > w + boxed || y > h + boxed {
                    continue;
                }
                let tile = &self.tiles[((r + rows) as usize * 7 + k as usize) % self.tiles.len()];
                // Fainter towards the middle, where the sign-in text is.
                let d = (((x - w / 2.) / (w * 0.3)).powi(2) + ((y - h / 2.) / (h * 0.42)).powi(2)).sqrt().min(1.);
                let calm = 0.25 + 0.75 * d * d * (3. - 2. * d);
                wall = wall.child(img(ImageSource::Render(tile.clone())).absolute().left(u(x - boxed / 2.)).top(u(y - boxed / 2.)).size(u(boxed)).opacity(fade * calm));
            }
        }
        wall
    }
}

/// Two-letter region of Windows ("de"), which is also the Apple Music storefront.
fn region() -> String {
    let mut name = [0u16; 16];
    let n = unsafe { windows::Win32::Globalization::GetUserDefaultGeoName(&mut name) };
    let code = String::from_utf16_lossy(&name[..(n.max(1) - 1) as usize]).to_lowercase();
    if code.len() == 2 && code.chars().all(|c| c.is_ascii_alphabetic()) { code } else { "us".into() }
}

/// The cover with rounded corners, rotated by `angle` into a transparent square (BGRA, straight
/// alpha, as GPUI's RenderImage wants). Bilinear sampling keeps the edges smooth.
fn tilt(src: &RgbaImage, angle: f32) -> Option<RenderImage> {
    let (w, h) = (src.width() as f32, src.height() as f32);
    if w < 2. || h < 2. {
        return None;
    }
    let (sin, cos) = angle.sin_cos();
    let side = (w * cos.abs() + h * sin.abs()).max(w * sin.abs() + h * cos.abs()).ceil() as u32 + 2;
    let radius = w * 0.04;
    let mut out = RgbaImage::new(side, side);
    let c = side as f32 / 2.;
    let texel = |x: i32, y: i32| -> [f32; 4] {
        if x < 0 || y < 0 || x >= w as i32 || y >= h as i32 {
            return [0.; 4];
        }
        src.get_pixel(x as u32, y as u32).0.map(|v| v as f32)
    };
    for (x, y, px) in out.enumerate_pixels_mut() {
        let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
        // Inverse rotation: where this pixel comes from in the cover.
        let (sx, sy) = (cos * dx + sin * dy + w / 2. - 0.5, -sin * dx + cos * dy + h / 2. - 0.5);
        let (x0, y0) = (sx.floor(), sy.floor());
        let (fx, fy) = (sx - x0, sy - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let mut v = [0f32; 4];
        for (ox, oy, wt) in [(0, 0, (1. - fx) * (1. - fy)), (1, 0, fx * (1. - fy)), (0, 1, (1. - fx) * fy), (1, 1, fx * fy)] {
            let t = texel(x0 + ox, y0 + oy);
            // Transparent outside: weight colors by alpha so the edge doesn't darken.
            let a = if t == [0.; 4] { 0. } else { 1. };
            for i in 0..3 {
                v[i] += t[i] * wt * a;
            }
            v[3] += wt * a;
        }
        if v[3] <= 0. {
            continue;
        }
        // Rounded corners, anti-aliased over one pixel.
        let (qx, qy) = ((sx + 0.5 - w / 2.).abs() - (w / 2. - radius), (sy + 0.5 - h / 2.).abs() - (h / 2. - radius));
        let corner = if qx > 0. && qy > 0. { (radius - (qx * qx + qy * qy).sqrt() + 0.5).clamp(0., 1.) } else { 1. };
        *px = image::Rgba([(v[2] / v[3]) as u8, (v[1] / v[3]) as u8, (v[0] / v[3]) as u8, (v[3] * corner * 255.) as u8]);
    }
    Some(RenderImage::new(smallvec::smallvec![image::Frame::new(out)]))
}

#[cfg(test)]
mod tests {
    // Not `super::*`: gpui's glob export includes its own `test` macro.
    use super::{ANGLE, RgbaImage, tilt};

    #[test]
    fn tilts_into_a_larger_square() {
        let red = RgbaImage::from_pixel(40, 40, image::Rgba([255, 0, 0, 255]));
        let flat = tilt(&red, 0.).unwrap();
        assert_eq!(flat.size(0).width.0, 42);
        let tilted = tilt(&red, ANGLE).unwrap();
        // 40 · (sin + cos) of 19°, plus the margin.
        assert_eq!(tilted.size(0).width.0, (40. * (ANGLE.sin() + ANGLE.cos())).ceil() as i32 + 2);
    }
}
