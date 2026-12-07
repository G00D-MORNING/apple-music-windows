//! Shelves and cards, sized like the web player's grid (see `ui::Grid`): rows that scroll
//! sideways only with the arrow buttons or by dragging, never with the mouse wheel.

use std::{cell::Cell, rc::Rc, sync::Arc};

use gpui_kit::component::menu::{ContextMenuExt as _, DropdownMenu as _, PopupMenu};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::i18n::{tr, trs};
use crate::{
    api::{Item, Kind, Track},
    images,
    library::{Shelf, ShelfStyle},
    pages::{Ctx, card_menu, track_menu},
    ui::{u, GUTTER, art, color, explicit, h_flex, hex, icon, v_flex},
};

/// Artwork download size: card widths follow the window, downloads come in steps of 80 px.
pub fn fetch_px(w: f32) -> u32 {
    ((w / 80.).ceil() * 80.) as u32
}

/// mzstatic template cropped to the exact box (`sr` = smart crop; `bb` would letterbox and GPUI
/// doesn't clip a `Cover` image), so the image's rounded corners are the card's.
pub fn cropped(template: &str) -> String {
    template.replace("{c}", "sr").replace("bb.", "sr.")
}

pub fn section_title(text: &str) -> Div {
    div()
        .px(u(GUTTER))
        .pb(u(10.))
        .text_size(u(17.))
        .line_height(u(22.))
        .font_weight(FontWeight::BOLD)
        .text_color(color::text())
        .child(text.to_string())
}

/// Artwork in a rounded box with Apple's hairline rim on top.
pub fn artwork_box(w: f32, h: f32, radius: f32, src: Option<ImageSource>) -> Div {
    div()
        .relative()
        .w(u(w))
        .h(u(h))
        .flex_none()
        .rounded(u(radius))
        // Gray only while loading: behind a picture it would show as a rim at the round corners.
        .when(src.is_none(), |d| d.bg(color::hover()))
        .when_some(src, |d, s| d.child(art(s, radius)))
        .child(div().absolute().inset_0().rounded(u(radius)).border_1().border_color(color::art_border()))
}

pub fn shelf(i: usize, s: &Shelf, ctx: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    let g = ctx.grid;
    let key = SharedString::from(format!("shelf-{i}-{}", s.title));
    let state = window
        .use_keyed_state(key.clone(), cx, |_, _| RowState { scroll: ScrollHandle::new(), drag: Rc::default() })
        .read(cx)
        .clone();
    let list_cols = g.cols.saturating_sub(2).max(2);
    let body = match s.style {
        ShelfStyle::Songs => {
            let w = g.item(list_cols);
            let all = Arc::new(s.tracks.clone());
            let cols = song_columns(&all, 4, w, |t| t.artist.clone(), ctx, cx);
            scroller(key, state, 110., cols)
        }
        ShelfStyle::Episodes => {
            let w = g.item(list_cols);
            let cols = s
                .items
                .chunks(2)
                .enumerate()
                .map(|(c, chunk)| {
                    v_flex()
                        .w(u(w))
                        .flex_none()
                        .gap(u(24.))
                        .children(chunk.iter().enumerate().map(|(r, item)| episode(c * 2 + r, item, w, ctx, cx)))
                        .into_any_element()
                })
                .collect();
            scroller(key, state, 108., cols)
        }
        ShelfStyle::Top => top_grid(&s.items, ctx, cx),
        style => {
            let n = match style {
                ShelfStyle::Large | ShelfStyle::Tall | ShelfStyle::Wide => g.cols - 1,
                ShelfStyle::Feature => (g.cols / 2).max(1),
                ShelfStyle::Round => g.cols * 5 / 3,
                _ => g.cols,
            };
            let w = g.item(n);
            let art_h = match style {
                ShelfStyle::Tall => w * 4. / 3.,
                ShelfStyle::Wide => w * 9. / 16.,
                ShelfStyle::Feature => 60. + w / 1.75,
                _ => w,
            };
            // Only cards on screen (and one either side) load artwork; the rest draw empty boxes,
            // so a page of long rows doesn't decode hundreds of covers.
            let unit = f32::from(window.rem_size()) / 16.;
            let first = (-f32::from(state.scroll.offset().x) / unit / (w + crate::ui::GAP)).floor().max(0.) as usize;
            let shown = first.saturating_sub(1)..=first + n + 1;
            let cards: Vec<AnyElement> = if style == ShelfStyle::Wide && !s.tracks.is_empty() {
                s.tracks
                    .iter()
                    .enumerate()
                    .map(|(j, t)| {
                        let blank;
                        let t = if shown.contains(&j) { t } else { blank = Track { artwork: None, ..t.clone() }; &blank };
                        video_card(j, t, w, ctx, cx)
                    })
                    .collect()
            } else {
                s.items
                    .iter()
                    .enumerate()
                    .map(|(j, item)| {
                        let blank;
                        let item = if shown.contains(&j) { item } else { blank = Item { artwork: None, tall: None, wide: None, ..item.clone() }; &blank };
                        match style {
                        ShelfStyle::Tall => tall_card(&format!("tall-{i}-{j}"), item, w, ctx, cx),
                        ShelfStyle::Feature => feature_card(j, item, w, ctx, cx),
                        ShelfStyle::Wide => wide_card(j, item, w, ctx, cx),
                        ShelfStyle::Live => cover_card(&format!("live-{i}-{j}"), item, w, 16., false, ctx, cx),
                        _ => cover_card(&format!("card-{i}-{j}"), item, w, 6., true, ctx, cx),
                        }
                    })
                    .collect()
            };
            scroller(key, state, art_h / 2., cards)
        }
    };
    v_flex().flex_none().child(section_title(&trs(&s.title))).child(body).into_any_element()
}

#[derive(Clone)]
struct RowState {
    scroll: ScrollHandle,
    /// Mouse x and scroll offset where the last press started.
    drag: Rc<Cell<Option<(Pixels, Pixels)>>>,
}

/// A row being dragged sideways (its key).
struct RowDrag(SharedString);

/// GPUI draws something under the pointer while dragging; rows show nothing.
struct NoDragImage;

impl Render for NoDragImage {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        Empty
    }
}

/// Horizontal row: arrow buttons on hover, drag with the mouse; the wheel keeps scrolling the page.
fn scroller(key: SharedString, state: RowState, arrow_center: f32, children: Vec<AnyElement>) -> AnyElement {
    let group = SharedString::from(format!("{key}-group"));
    let (offset, max) = (state.scroll.offset().x, state.scroll.max_offset().x);
    let arrow = |id: &'static str, symbol: &'static str, dir: f32| {
        let scroll = state.scroll.clone();
        div()
            .id(id)
            .absolute()
            .top(u(arrow_center - 18.))
            .size(u(36.))
            .rounded_full()
            .bg(hsla(0., 0., 0.16, 0.92))
            .border_1()
            .border_color(color::stroke())
            .shadow_md()
            .flex()
            .items_center()
            .justify_center()
            .text_color(color::text())
            .cursor_pointer()
            .invisible()
            .group_hover(group.clone(), |s| s.visible())
            .hover(|s| s.bg(hsla(0., 0., 0.24, 0.95)))
            .child(icon(symbol, 14.))
            .on_click(move |_, window, _| {
                let off = scroll.offset();
                let page = scroll.bounds().size.width * 0.85;
                let x = (off.x - page * dir).clamp(-scroll.max_offset().x, px(0.));
                scroll.set_offset(point(x, off.y));
                window.refresh();
            })
    };
    let (down, mv, row) = (state.clone(), state.clone(), key.clone());
    div()
        .relative()
        .group(group.clone())
        .child(
            h_flex()
                .id(key.clone())
                .items_start()
                .px(u(GUTTER))
                // Room above and below for a hovered card to grow into without being clipped.
                .py(u(8.))
                .my(u(-8.))
                .gap(u(crate::ui::GAP))
                .overflow_x_scroll()
                // A vertical wheel must scroll the page, not this row.
                .restrict_scroll_to_axis()
                .track_scroll(&state.scroll)
                .on_mouse_down(MouseButton::Left, move |e, _, _| down.drag.set(Some((e.position.x, down.scroll.offset().x))))
                // Moving with the button down drags the row (and cancels the click on the card).
                .on_drag(RowDrag(key.clone()), |_, _, _, cx| cx.new(|_| NoDragImage))
                .on_drag_move(move |e: &DragMoveEvent<RowDrag>, window, cx| {
                    if e.drag(cx).0 != row {
                        return;
                    }
                    let Some((x0, off0)) = mv.drag.get() else { return };
                    let x = (off0 + e.event.position.x - x0).clamp(-mv.scroll.max_offset().x, px(0.));
                    mv.scroll.set_offset(point(x, px(0.)));
                    window.refresh();
                })
                .children(children),
        )
        .when(offset < px(0.), |d| d.child(arrow("left", "chevron.left", -1.).left(u(14.))))
        .when(max > px(0.) && offset > -max + px(1.), |d| d.child(arrow("right", "chevron.right", 1.).right(u(14.))))
        .into_any_element()
}

fn caption(item: &Item, centered: bool) -> Div {
    if centered {
        return v_flex()
            .w_full()
            .pt(u(10.))
            .child(div().w_full().text_center().truncate().text_size(u(13.)).text_color(color::text()).child(item.name.clone()));
    }
    v_flex()
        .w_full()
        .pt(u(7.))
        .text_size(u(13.))
        .line_height(u(16.))
        .child(
            h_flex()
                .w_full()
                .items_start()
                .gap_1()
                .child(div().flex_1().min_w_0().line_clamp(2).text_color(color::text()).child(item.name.clone()))
                .when(item.explicit, |d| d.child(explicit().mt(u(2.)))),
        )
        .when(!item.subtitle.is_empty(), |d| d.child(div().w_full().truncate().text_color(color::text2()).child(item.subtitle.clone())))
}

fn open(item: &Item, ctx: &Ctx) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let (app, item) = (ctx.app.clone(), item.clone());
    move |_, _, cx| {
        let _ = app.update(cx, |app, cx| app.open_item(&item, cx));
    }
}

fn menu_for(item: &Item, ctx: &Ctx) -> impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static {
    let (item, ctx) = (item.clone(), ctx.clone());
    move |menu, window, cx| card_menu(menu, &item, &ctx, window, cx)
}

/// `el` (`w`×`h`) scaled by `1 + 4% · t` around its center. GPUI has no transforms: it grows
/// in size, and negative margins keep the layout around it in place.
fn grown<E: Styled>(el: E, w: f32, h: f32, t: f32) -> E {
    let (dw, dh) = (w * 0.02 * t, h * 0.02 * t);
    el.w(u(w + 2. * dw)).h(u(h + 2. * dh)).ml(u(-dw)).mr(u(-dw)).mt(u(-dh)).mb(u(-dh))
}

/// The hovered card grows a little (and the one just left shrinks back), so it's clear what the
/// pointer is on. How far each card is grown comes from the app (`AppView::hover_card`).
fn hover_scale<E: Styled + IntoElement + 'static>(el: E, key: &SharedString, w: f32, h: f32, ctx: &Ctx) -> AnyElement {
    match ctx.grow.get(key) {
        Some(&t) if t > 0.001 => grown(el, w, h, t).into_any_element(),
        _ => el.into_any_element(),
    }
}

/// The card's hover area: smaller than the card while it isn't hovered and larger once it is,
/// so a pointer resting on the edge doesn't make it flicker between the two. After a second on
/// the card its animated cover (if Apple has one) starts, at `px` device pixels.
fn hover_zone(key: &SharedString, motion: Option<String>, cover: bool, px: f32, radius: f32, ctx: &Ctx) -> Stateful<Div> {
    let hovered = ctx.hover.as_ref() == Some(key);
    let (app, key) = (ctx.app.clone(), key.clone());
    div()
        .id(SharedString::from(format!("{key}-hover")))
        .absolute()
        .inset(u(if hovered { -6. } else { 6. }))
        .on_hover(move |hovered, _, cx| {
            let _ = app.update(cx, |app, cx| app.hover_card(key.clone(), *hovered, motion.clone(), cover, px, radius, cx));
        })
}

/// Square cover (round for artists) with title and subtitle under it.
pub fn cover_card(key: &str, item: &Item, w: f32, radius: f32, captions: bool, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let round = item.kind == Kind::Artist;
    let src = item.artwork.as_deref().and_then(|a| images::image(a, fetch_px(w), cx));
    let r = if round { w / 2. } else { radius };
    let id = SharedString::from(format!("{key}-{}", item.id));
    let motion = ctx.hover_motion.clone().filter(|_| ctx.hover.as_ref() == Some(&id));
    let art = artwork_box(w, w, r, src).when_some(motion, |d, m| d.child(div().absolute().inset_0().child(m)));
    let px = w * images::scale(cx);
    v_flex()
        .id(id.clone())
        .relative()
        .w(u(w))
        .flex_none()
        .cursor_pointer()
        .child(hover_scale(art, &id, w, w, ctx))
        .when(captions, |d| d.child(caption(item, round)))
        .child(hover_zone(&id, item.motion.clone(), false, px, r, ctx))
        .on_click(open(item, ctx))
        .context_menu(menu_for(item, ctx))
        .into_any_element()
}

/// Home's top picks: 3:4 card, text on the artwork.
fn tall_card(key: &str, item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let h = (w * 4. / 3.).round();
    let bg: Hsla = item.bg_color.as_deref().and_then(hex).unwrap_or(rgb(0x2a2a2a).into());
    let fw = fetch_px(w);
    let full = item.tall.as_deref().and_then(|t| images::image_wh(&cropped(t), fw, fw * 4 / 3, cx));
    let cover = if full.is_none() { item.artwork.as_deref().and_then(|a| images::image(a, fw, cx)) } else { None };
    let fade = if full.is_some() { black() } else { bg };
    let backing = full.is_none();
    let id = SharedString::from(format!("{key}-{}", item.id));
    // Home's top picks have tall animated covers (Apple's 3:4 motion art).
    let motion = ctx.hover_motion.clone().filter(|_| ctx.hover.as_ref() == Some(&id));
    let px = w * images::scale(cx);
    let card = div()
        .id(id.clone())
        .relative()
        .w(u(w))
        .h(u(h))
        .flex_none()
        .rounded(u(6.))
        .when(backing, |d| d.bg(bg))
        .cursor_pointer()
        .hover(|s| s.opacity(0.9))
        .when_some(full, |d, s| d.child(img(s).absolute().inset_0().size_full().rounded(u(6.)).object_fit(ObjectFit::Cover)))
        .when_some(cover, |d, s| d.child(img(s).absolute().top_0().left_0().w(u(w)).h(u(w)).rounded_t(u(6.))))
        .child(div().absolute().inset_0().rounded(u(6.)).bg(linear_gradient(
            180.,
            linear_color_stop(fade.opacity(0.), 0.5),
            linear_color_stop(fade.opacity(0.92), 0.92),
        )))
        .child(
            v_flex()
                .absolute()
                .left(u(16.))
                .right(u(16.))
                .bottom(u(16.))
                .text_color(white())
                .when(!item.badge.is_empty(), |d| d.child(div().text_size(u(11.)).font_weight(FontWeight::SEMIBOLD).opacity(0.85).truncate().child(item.badge.clone())))
                .child(
                    h_flex()
                        .items_start()
                        .gap_1()
                        .child(div().min_w_0().text_size(u(14.)).line_height(u(17.)).font_weight(FontWeight::SEMIBOLD).line_clamp(2).child(item.name.clone()))
                        .when(item.explicit, |d| d.child(explicit().mt(u(3.)))),
                )
                .when(!item.subtitle.is_empty(), |d| d.child(div().text_size(u(12.)).opacity(0.82).truncate().child(item.subtitle.clone()))),
        )
        .when_some(motion, |d, m| d.child(div().absolute().inset_0().child(m)))
        .child(hover_zone(&id, item.tall_motion.clone(), true, px, 6., ctx))
        .on_click(open(item, ctx))
        .context_menu(menu_for(item, ctx));
    hover_scale(card, &id, w, h, ctx)
}

/// New/Radio hero card: label, title and curator above a wide banner.
fn feature_card(j: usize, item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let h = (w / 1.75).round();
    let fw = fetch_px(w);
    let wide = item.wide.as_deref().and_then(|t| images::image_wh(&cropped(t), fw, fw * 4 / 7, cx));
    let cover = if wide.is_none() { item.artwork.as_deref().and_then(|a| images::image(a, fetch_px(h * 0.6), cx)) } else { None };
    let bg: Hsla = item.bg_color.as_deref().and_then(hex).unwrap_or(rgb(0x2a2a2a).into());
    let subtitle = if item.subtitle.is_empty() { item.tagline.clone() } else { item.subtitle.clone() };
    let overlay = (!item.subtitle.is_empty() && !item.tagline.is_empty()).then(|| item.tagline.clone());
    let line = |text: String, c: Hsla| div().text_size(u(17.)).line_height(u(22.)).text_color(c).truncate().child(text);
    v_flex()
        .id(SharedString::from(format!("feature-{j}-{}", item.id)))
        .w(u(w))
        .flex_none()
        .cursor_pointer()
        .child(
            v_flex()
                .h(u(60.))
                .child(div().text_size(u(11.)).line_height(u(16.)).font_weight(FontWeight::SEMIBOLD).text_color(color::text2()).truncate().child(item.badge.clone()))
                .child(line(item.name.clone(), color::text()))
                .child(line(subtitle, color::text2())),
        )
        .child(
            div()
                .relative()
                .mt(u(8.))
                .w(u(w))
                .h(u(h))
                .rounded(u(9.))
                .bg(bg)
                .hover(|s| s.opacity(0.9))
                .when_some(wide, |d, s| d.child(img(s).size_full().rounded(u(9.)).object_fit(ObjectFit::Cover)))
                .when_some(cover, |d, s| {
                    d.child(div().absolute().right(u(16.)).bottom(u(16.)).size(u(h * 0.6)).rounded(u(4.)).shadow_lg().child(art(s, 4.)))
                })
                .when_some(overlay, |d, text| {
                    d.child(div().absolute().inset_0().rounded(u(9.)).bg(linear_gradient(
                        180.,
                        linear_color_stop(black().opacity(0.), 0.6),
                        linear_color_stop(black().opacity(0.6), 1.),
                    )))
                    .child(
                        div()
                            .absolute()
                            .left(u(16.))
                            .bottom(u(16.))
                            .right(u(16.))
                            .text_size(u(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(white())
                            .line_clamp(2)
                            .child(text),
                    )
                })
                .child(div().absolute().inset_0().rounded(u(9.)).border_1().border_color(color::art_border())),
        )
        .on_click(open(item, ctx))
        .context_menu(menu_for(item, ctx))
        .into_any_element()
}

fn wide_box(id: SharedString, w: f32, src: Option<ImageSource>, title: String, subtitle: String, explicit_: bool) -> Stateful<Div> {
    v_flex()
        .id(id)
        .w(u(w))
        .flex_none()
        .cursor_pointer()
        .child(artwork_box(w, (w * 9. / 16.).round(), 6., src).hover(|s| s.opacity(0.85)))
        .child(
            v_flex()
                .w_full()
                .pt(u(7.))
                .text_size(u(13.))
                .line_height(u(16.))
                .child(
                    h_flex()
                        .w_full()
                        .items_start()
                        .gap_1()
                        .child(div().flex_1().min_w_0().line_clamp(2).text_color(color::text()).child(title))
                        .when(explicit_, |d| d.child(explicit().mt(u(2.)))),
                )
                .when(!subtitle.is_empty(), |d| d.child(div().w_full().truncate().text_color(color::text2()).child(subtitle))),
        )
}

/// 16:9 editorial card (Spotlight).
fn wide_card(j: usize, item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let fw = fetch_px(w);
    let src = match item.wide.as_deref() {
        Some(t) => images::image_wh(&cropped(t), fw, fw * 9 / 16, cx),
        None => item.artwork.as_deref().and_then(|a| images::image_wh(&cropped(a), fw, fw * 9 / 16, cx)),
    };
    wide_box(SharedString::from(format!("wide-{j}-{}", item.id)), w, src, item.name.clone(), item.subtitle.clone(), item.explicit)
        .on_click(open(item, ctx))
        .context_menu(menu_for(item, ctx))
        .into_any_element()
}

/// Music video: click plays it.
pub fn video_card(j: usize, t: &Track, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let fw = fetch_px(w);
    let src = t.artwork.as_deref().and_then(|a| images::image_wh(&cropped(a), fw, fw * 9 / 16, cx));
    let (player, track) = (ctx.player.clone(), t.clone());
    let (mt, mc) = (t.clone(), ctx.clone());
    wide_box(SharedString::from(format!("video-{j}-{}", t.id)), w, src, t.title.clone(), t.artist.clone(), t.explicit)
        .on_click(move |_, _, cx| player.update(cx, |p, cx| p.play(Arc::new(vec![track.clone()]), 0, cx)))
        .context_menu(move |menu, window, cx| track_menu(menu, &mt, &mc, window, cx))
        .into_any_element()
}

/// Columns of song rows (Top Songs grids).
pub fn song_columns(all: &Arc<Vec<Track>>, rows: usize, w: f32, subtitle: fn(&Track) -> String, ctx: &Ctx, cx: &mut App) -> Vec<AnyElement> {
    all.chunks(rows)
        .enumerate()
        .map(|(c, chunk)| {
            v_flex()
                .w(u(w))
                .flex_none()
                .children(chunk.iter().enumerate().map(|(r, t)| song_cell(c * rows + r, t, all.clone(), w, subtitle(t), ctx, cx)))
                .into_any_element()
        })
        .collect()
}

/// One song in a grid: cover, title, subtitle, "…"; double click plays from here.
pub fn song_cell(ix: usize, t: &Track, all: Arc<Vec<Track>>, w: f32, subtitle: String, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let src = t.artwork.as_deref().and_then(|a| images::image(a, 40, cx));
    let player = ctx.player.clone();
    let (mt, mc, dt, dc) = (t.clone(), ctx.clone(), t.clone(), ctx.clone());
    h_flex()
        .id(SharedString::from(format!("song-{ix}-{}", t.id)))
        .w(u(w))
        .h(u(56.))
        .flex_none()
        .gap(u(16.))
        .border_t_1()
        .border_color(color::stroke())
        .child(artwork_box(40., 40., 4., src))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .text_size(u(13.))
                .line_height(u(16.))
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().min_w_0().truncate().text_color(color::text()).child(t.title.clone()))
                        .when(t.explicit, |d| d.child(explicit())),
                )
                .child(div().truncate().text_color(color::text2()).child(subtitle)),
        )
        .child(
            crate::player_bar::more_button(SharedString::from(format!("song-more-{ix}-{}", t.id)))
                .dropdown_menu(move |menu, window, cx| track_menu(menu, &dt, &dc, window, cx)),
        )
        .on_click(move |e, _, cx| {
            if e.click_count() >= 2 {
                player.update(cx, |p, cx| p.play(all.clone(), ix, cx));
            }
        })
        .context_menu(move |menu, window, cx| track_menu(menu, &mt, &mc, window, cx))
        .into_any_element()
}

/// Radio episode row: big thumbnail, title and note.
fn episode(j: usize, item: &Item, w: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let src = item.artwork.as_deref().and_then(|a| images::image(a, 96, cx));
    let note = if item.tagline.is_empty() { item.subtitle.clone() } else { item.tagline.clone() };
    let (mi, mc) = (item.clone(), ctx.clone());
    h_flex()
        .id(SharedString::from(format!("episode-{j}-{}", item.id)))
        .w(u(w))
        .h(u(96.))
        .flex_none()
        .gap(u(20.))
        .cursor_pointer()
        .child(artwork_box(96., 96., 4., src).hover(|s| s.opacity(0.85)))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(div().text_size(u(15.)).line_height(u(19.)).text_color(color::text()).line_clamp(2).child(item.name.clone()))
                .when(!note.is_empty(), |d| d.child(div().text_size(u(12.)).line_height(u(16.)).text_color(color::text2()).line_clamp(2).child(note))),
        )
        .child(
            crate::player_bar::more_button(SharedString::from(format!("episode-more-{j}")))
                .dropdown_menu(move |menu, window, cx| card_menu(menu, &mi, &mc, window, cx)),
        )
        .on_click(open(item, ctx))
        .into_any_element()
}

/// tr("Künstler:in"), "Titel · Drake", "Album · Drake" under top results and recent searches.
pub fn kind_line(item: &Item) -> String {
    let kind = match item.kind {
        Kind::Artist => return tr("Künstler:in").into(),
        Kind::Station => return tr("Sender#one").into(),
        Kind::Album => tr("Album"),
        Kind::Playlist => tr("Playlist"),
        Kind::Song => tr("Titel#one"),
        _ => return item.subtitle.clone(),
    };
    let kind = tr(kind);
    if item.subtitle.is_empty() { kind.into() } else { format!("{kind} · {}", item.subtitle) }
}

/// Raised card with a thumbnail and two lines (top results, recently searched).
pub fn result_card(id: SharedString, item: &Item, w: f32, h: f32, thumb: f32, title_size: f32, ctx: &Ctx, cx: &mut App) -> AnyElement {
    let round = item.kind == Kind::Artist;
    let src = item.artwork.as_deref().and_then(|a| images::image(a, fetch_px(thumb), cx));
    h_flex()
        .id(id)
        .w(u(w))
        .h(u(h))
        .flex_none()
        .px(u(12.))
        .gap(u(16.))
        .rounded(u(8.))
        .bg(color::raised())
        .border_1()
        .border_color(color::raised_border())
        .cursor_pointer()
        .hover(|s| s.bg(white().opacity(0.13)))
        .child(artwork_box(thumb, thumb, if round { thumb / 2. } else { 4. }, src))
        .child(
            v_flex()
                .flex_1()
                .min_w_0()
                .child(
                    h_flex()
                        .gap_1()
                        .child(div().min_w_0().truncate().text_size(u(title_size)).text_color(color::text()).child(item.name.clone()))
                        .when(item.explicit, |d| d.child(explicit())),
                )
                .child(div().truncate().text_size(u(13.)).text_color(color::text2()).child(kind_line(item))),
        )
        .on_click(open(item, ctx))
        .context_menu(menu_for(item, ctx))
        .into_any_element()
}

/// Top search results: big cards, three per row.
fn top_grid(items: &[Item], ctx: &Ctx, cx: &mut App) -> AnyElement {
    let w = ctx.grid.item(3);
    div()
        .px(u(GUTTER))
        .flex()
        .flex_wrap()
        .gap(u(crate::ui::GAP))
        .children(items.iter().enumerate().map(|(j, item)| result_card(SharedString::from(format!("top-{j}-{}", item.id)), item, w, 150., 120., 16., ctx, cx)))
        .into_any_element()
}
