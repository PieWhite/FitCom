//! The shell of [`ThemeId::Orbit`](super::super::theme::ThemeId): a planet fills the window and
//! everything floats over it. Left the conversation in a glass panel, right the call: who is in
//! it circles the planet, you included, and who is not waits small at the top (both drawn by
//! `members.rs`, which owns the audio popovers). At the foot the dock with the call's buttons,
//! and yourself for as long as you are not in it.
//!
//! It holds the same panes and the same buttons as Classic, only placed differently: what a
//! button does lives with its area (`rail::games`, `channels::voice_toggles`,
//! `call::media_buttons`, ..). [`Geo`] is the one place that knows where things go.

use super::super::commands;
use super::super::icons::{Icon, Picture};
use super::super::theme;
use super::widgets::{
    avatar, badge, face, focus_ring, meter_view, pane_title, selectable, tooltip, Btn, BtnKind,
};
use super::{call, channels, globe, rail, status, strip, timeline, titlebar};
use super::{AppSnapshot, AppView, Overlay, View};
use gpui_kit::{
    div, img, prelude::FluentBuilder, px, radians, AnyElement, App, ClickEvent, Context, Div,
    ElementId, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement, RenderImage,
    Stateful, StatefulInteractiveElement, Styled, StyledImage, Task, TestSupportExt, Window,
};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

/// Between the window's edge, the panel and the scene.
const MARGIN: f32 = 18.;
/// The dock at its smallest, so the scene is never narrower.
const SCENE_MIN: f32 = 386.;
/// The strip with who is not in the call and the window buttons, above the first friend.
pub(super) const TOP: f32 = 54.;
/// The three window buttons at the end of that strip.
const WINDOW_BUTTONS: f32 = if cfg!(target_os = "macos") { 0. } else { 138. };
const GAP: f32 = 10.;
/// The room one friend takes sideways, name tag included.
pub(super) const NODE_W: f32 = 128.;
/// The avatar of friends who stand in rows, smaller than any other.
pub(super) const CROWD: f32 = 44.;
/// The update chip, above the dock.
const UPDATE_H: f32 = 20.;
/// Around a friend's avatar: the ring and the gap in it.
pub(super) const RING: f32 = 6.;
pub(super) const TAG_H: f32 = 26.;

/// The picture and the planet in it, measured in the file.
const PICTURE: (f32, f32) = (2240., 1367.);
const PLANET: (f32, f32, f32) = (1476., 890., 584.);

/// Where everything goes, in window pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Geo {
    pub w: f32,
    pub h: f32,
    pub panel_w: f32,
    /// Widening the conversation would make a difference at this window size.
    pub can_widen: bool,
}

/// One friend: the top left corner of their [`NODE_W`] wide box and the avatar's diameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Node {
    pub x: f32,
    pub y: f32,
    pub size: f32,
}

impl Node {
    pub fn height(size: f32) -> f32 {
        size + 2. * RING + 6. + TAG_H
    }
}

impl Geo {
    pub fn new(w: f32, h: f32, wide: bool) -> Geo {
        let narrow = (w * 0.31).clamp(340., 560.);
        let widest = (w * 0.6).min(w - 3. * MARGIN - SCENE_MIN).max(narrow);
        let can_widen = widest >= narrow + 60.;
        Geo {
            w,
            h,
            panel_w: if wide && can_widen { widest } else { narrow },
            can_widen,
        }
    }

    pub fn of(snap: &AppSnapshot, window: &Window) -> Geo {
        let size = window.viewport_size();
        Geo::new(size.width.into(), size.height.into(), snap.v.wide_chat)
    }

    pub fn scene_x(&self) -> f32 {
        self.panel_w + 2. * MARGIN
    }
    pub fn scene_w(&self) -> f32 {
        self.w - self.scene_x() - MARGIN
    }

    /// The width and height of one of `n` shared screens. They shrink a little before the last
    /// one falls off the edge.
    pub fn tile(&self, n: usize) -> (f32, f32) {
        let most = if self.h < 600. { 180. } else { 256. };
        let fit = (self.scene_w() - 12. * n.saturating_sub(1) as f32) / n.max(1) as f32;
        let w = fit.clamp(180., most);
        (w, (w - 2.) * 9. / 16. + 2.)
    }

    /// The picture covers the window: its left top corner and its scale.
    fn picture(&self) -> (f32, f32, f32) {
        let scale = (self.w / PICTURE.0).max(self.h / PICTURE.1);
        (
            (self.w - PICTURE.0 * scale) / 2.,
            (self.h - PICTURE.1 * scale) / 2.,
            scale,
        )
    }

    /// Who is not in the call waits here: left, top and the width up to the window buttons.
    pub fn waiting(&self) -> (f32, f32, f32) {
        let width = self.scene_w() + MARGIN - WINDOW_BUTTONS - GAP;
        (self.scene_x(), MARGIN, width)
    }

    /// The orbit on screen: its centre and radius.
    pub fn orbit(&self) -> (f32, f32, f32) {
        let (x, y, scale) = self.picture();
        (
            x + PLANET.0 * scale,
            y + PLANET.1 * scale,
            PLANET.2 * scale * 1.1,
        )
    }

    /// A place above `bottom` for each of the `n` in the call. They stand in
    /// columns of equal width, so they never cover each other whatever their number, each at
    /// the height where the orbit crosses the column; more than fit beside each other become
    /// rows. Also returns the height all of them need, which is more than there is room for
    /// only with a crowd in a small window: then the scene scrolls.
    pub fn place(&self, bottom: f32, n: usize) -> (Vec<Node>, f32) {
        let (left, width, room) = (self.scene_x(), self.scene_w(), bottom - TOP);
        let cols = ((width / NODE_W) as usize).max(1);
        if n > cols {
            let size = CROWD;
            let step = width / cols as f32;
            let nodes = (0..n)
                .map(|i| Node {
                    x: left + (i % cols) as f32 * step + (step - NODE_W) / 2.,
                    y: TOP + (i / cols) as f32 * (Node::height(size) + 6.),
                    size,
                })
                .collect();
            return (nodes, n.div_ceil(cols) as f32 * (Node::height(size) + 6.));
        }
        let (cx, cy, r) = self.orbit();
        let size = if room >= 330. { 96. } else { 60. };
        let step = width / n.max(1) as f32;
        let nodes = (0..n)
            .map(|i| {
                let x = left + (i as f32 + 0.5) * step;
                let rise = (r * r - (x - cx).powi(2)).max(0.).sqrt();
                let y = cy - rise - size / 2. - RING;
                Node {
                    x: x - NODE_W / 2.,
                    y: y.min(bottom - Node::height(size)).max(TOP),
                    size,
                }
            })
            .collect();
        (nodes, 0.)
    }
}

/// What stands at the foot of the scene, so the friends stay above it.
pub(super) struct Foot {
    /// Your name beside your avatar in the dock.
    named: bool,
    btn: f32,
    tiles: usize,
    /// The shared screens fit to the right of the dock instead of above it.
    beside: bool,
    /// Where the friends' room ends.
    pub bottom: f32,
}

impl Foot {
    pub fn of(snap: &AppSnapshot, geo: &Geo) -> Foot {
        let ids: Vec<&str> = snap.call_peers().map(|p| p.id.as_str()).collect();
        let tiles = strip::tiles(&snap.s.streams, &snap.s.own_streams, &ids).len();
        let joined = snap.s.voice.joined;
        let extras = if joined {
            let lines = call::lines(snap).len();
            let lines = if lines > 0 {
                lines as f32 * 22. + 16. + GAP
            } else {
                0.
            };
            lines
                + if call::game_btn(snap).is_some() {
                    30. + GAP
                } else {
                    0.
                }
        } else {
            0.
        };
        let update = if snap.s.update.is_some() {
            UPDATE_H + GAP
        } else {
            0.
        };
        Foot::new(geo, tiles, extras + update)
    }

    fn new(geo: &Geo, tiles: usize, extras: f32) -> Foot {
        let (tile_w, tile_h) = geo.tile(tiles);
        let strip_w = tiles as f32 * (tile_w + 12.);
        let width = geo.scene_w();
        let btn = if width >= 440. { 44. } else { 38. };
        // A shared screen beside the dock goes before your own name in it.
        let beside = tiles > 0 && btn * 8. + 100. + strip_w <= width;
        let named = width >= 580. + if beside { strip_w } else { 0. };
        let dock_top = geo.h - MARGIN - (btn + 18.) - extras;
        let top = match (tiles, beside) {
            (0, _) => dock_top,
            (_, true) => dock_top.min(geo.h - MARGIN - tile_h),
            (_, false) => dock_top - GAP - tile_h,
        };
        Foot {
            named,
            btn,
            tiles,
            beside,
            bottom: top - GAP,
        }
    }
}

// ------------------------------------------------------------------ the ground

/// The planet, covering the window.
pub(super) fn sky(geo: &Geo) -> AnyElement {
    let (x, y, scale) = geo.picture();
    img(Picture::Planet.path())
        .absolute()
        .left(px(x))
        .top(px(y))
        .w(px(PICTURE.0 * scale))
        .h(px(PICTURE.1 * scale))
        .object_fit(ObjectFit::Fill)
        .into_any_element()
}

/// From one step of the planet to the next. A step is about a pixel at its middle, so more frames
/// would show nothing more; the whole way round takes three and a half minutes.
const STEP: Duration = Duration::from_millis(67);

/// The turning planet, over the one in the picture.
#[derive(Default)]
pub(super) struct Planet {
    /// The steps made so far.
    turn: usize,
    frame: Option<Arc<RenderImage>>,
    /// Makes the frames, and holds all it needs for that: there only while the planet turns.
    turning: Option<Task<()>>,
}

impl Planet {
    fn show(&mut self, frame: Option<Arc<RenderImage>>, window: &mut Window, cx: &mut App) {
        if let Some(old) = std::mem::replace(&mut self.frame, frame) {
            cx.drop_image(old, Some(window));
        }
    }

    pub fn element(&self, geo: &Geo) -> Option<AnyElement> {
        let frame = self.frame.clone()?;
        let size = frame.size(0);
        let (x, y, scale) = geo.picture();
        Some(
            img(frame)
                .absolute()
                .left(px(x + globe::AT.0 * scale))
                .top(px(y + globe::AT.1 * scale))
                .w(px(size.width.0 as f32 * scale))
                .h(px(size.height.0 as f32 * scale))
                .object_fit(ObjectFit::Fill)
                .into_any_element(),
        )
    }
}

impl AppView {
    /// Starts or stops the planet. It turns only while FitCom is in front, so never beside a
    /// game; behind another window it stands where it was.
    pub(super) fn turn_planet(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !theme::orbit() || !self.s.planet_turns || cx.reduce_motion() {
            self.planet.turning = None;
            self.planet.turn = 0;
            self.planet.show(None, window, cx);
            return;
        }
        if !window.is_window_active() {
            self.planet.turning = None;
            return;
        }
        if self.planet.turning.is_some() {
            return;
        }
        self.planet.turning = Some(cx.spawn_in(window, async move |this, cx| {
            let background = cx.background_executor().clone();
            let globe = match background.spawn(async { globe::Globe::new() }).await {
                Ok(globe) => Arc::new(globe),
                Err(e) => {
                    tracing::warn!(error = %e, "the pictures of the planet are broken");
                    return;
                }
            };
            loop {
                let next = background.timer(STEP);
                let Ok(turn) = this.read_with(cx, |this, _| this.planet.turn) else {
                    return;
                };
                let globe = globe.clone();
                let frame = background
                    .spawn(async move {
                        let frame = image::Frame::new(globe.frame(turn));
                        Arc::new(RenderImage::new(vec![frame]))
                    })
                    .await;
                let shown = this.update_in(cx, |this, window, cx| {
                    this.planet.turn = turn.wrapping_add(1);
                    this.planet.show(Some(frame), window, cx);
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
                next.await;
            }
        }));
    }
}

/// The blurred picture behind one glass panel. GPUI cannot blur what is behind an element, so
/// this is the same crop out of a small, already blurred copy, kept until the size changes.
#[derive(Default)]
pub(super) struct Glass {
    made: Option<([u32; 4], Arc<RenderImage>)>,
}

impl Glass {
    fn crop(
        &mut self,
        geo: &Geo,
        [x, y, w, h]: [f32; 4],
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Arc<RenderImage>> {
        static SOFT: OnceLock<Option<image::RgbaImage>> = OnceLock::new();
        let soft = SOFT
            .get_or_init(|| {
                let mut soft = image::load_from_memory(Picture::Glass.bytes())
                    .inspect_err(|e| tracing::warn!(error = %e, "the glass picture is broken"))
                    .ok()?
                    .to_rgba8();
                // GPUI images are BGRA.
                for px in soft.chunks_exact_mut(4) {
                    px.swap(0, 2);
                }
                Some(soft)
            })
            .as_ref()?;
        let (px0, py0, scale) = geo.picture();
        let scale = scale * PICTURE.0 / soft.width() as f32;
        let at = |v: f32, max: u32| ((v / scale).round().max(0.) as u32).min(max - 1);
        let (x, y) = (at(x - px0, soft.width()), at(y - py0, soft.height()));
        let part = [
            x,
            y,
            at(w, soft.width()).clamp(1, soft.width() - x),
            at(h, soft.height()).clamp(1, soft.height() - y),
        ];
        if self.made.as_ref().is_none_or(|(p, _)| *p != part) {
            let [x, y, w, h] = part;
            let crop = image::imageops::crop_imm(soft, x, y, w, h).to_image();
            let made = Arc::new(RenderImage::new(vec![image::Frame::new(crop)]));
            if let Some((_, old)) = self.made.replace((part, made)) {
                cx.drop_image(old, Some(window));
            }
        }
        self.made.as_ref().map(|(_, image)| image.clone())
    }

    /// A glass panel at `rect` for `content` to go in.
    fn panel(
        &mut self,
        id: &'static str,
        geo: &Geo,
        rect: [f32; 4],
        window: &mut Window,
        cx: &mut App,
    ) -> Stateful<Div> {
        let soft = self.crop(geo, rect, window, cx);
        let [x, y, w, h] = rect;
        let layer = || div().absolute().top_0().left_0().size_full();
        div()
            .id(id)
            .absolute()
            .left(px(x))
            .top(px(y))
            .w(px(w))
            .h(px(h))
            .occlude()
            .flex()
            .flex_col()
            .rounded(theme::RADIUS_CARD)
            .bg(theme::c::VOID)
            .border_1()
            .border_color(theme::BORDER)
            .shadow(theme::soft_shadow())
            .children(soft.map(|soft| {
                layer().child(
                    img(soft)
                        .size_full()
                        .rounded(theme::RADIUS_CARD)
                        .object_fit(ObjectFit::Fill),
                )
            }))
            .child(layer().rounded(theme::RADIUS_CARD).bg(theme::BG_GLASS))
    }
}

// ------------------------------------------------------------------ the top edge

/// The window buttons and the strip that moves the window; in Settings also the way back and
/// the update chip, which is above the dock otherwise.
pub(super) fn top_edge(
    snap: &AppSnapshot,
    geo: &Geo,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let mac = cfg!(target_os = "macos");
    let settings = snap.v.view == View::Settings;
    let left = if settings {
        if mac {
            f32::from(theme::MAC_TITLEBAR_INSET)
        } else {
            MARGIN
        }
    } else {
        geo.scene_x()
    };
    let drag = div().id("titlebar-drag").flex_1().h_full();
    div()
        .absolute()
        .top_0()
        .left(px(left))
        .right_0()
        .h(px(TOP - 6.))
        .flex()
        .items_center()
        .gap(px(GAP))
        .when(settings, |d| {
            d.child(
                div()
                    .id("nav-back")
                    .child(
                        Btn::new("nav-back-btn", "Back")
                            .icon(Icon::Leave)
                            .kind(BtnKind::Plain)
                            .on_click(snap.app.listener(|app, _: &ClickEvent, window, cx| {
                                app.leave_settings(window, cx)
                            })),
                    )
                    .test_support(),
            )
        })
        .when(settings, |d| d.children(status::update_chip(snap)))
        .child(titlebar::draggable(drag, window, cx))
        .when(!mac, |d| d.child(titlebar::window_buttons()))
        .into_any_element()
}

/// Someone asks for, or has, control of a screen: over the scene, in front of everything.
pub(super) fn banner(snap: &AppSnapshot, geo: &Geo) -> Option<AnyElement> {
    let banner = call::control_banner(snap)?;
    Some(
        div()
            .absolute()
            .top(px(TOP))
            .left(px(geo.scene_x()))
            .right(px(MARGIN))
            .occlude()
            .rounded(theme::RADIUS_CARD)
            .border_1()
            .border_color(theme::ACCENT)
            .bg(theme::BG_RAISED)
            .shadow(theme::soft_shadow())
            .child(banner)
            .into_any_element(),
    )
}

// ------------------------------------------------------------------ the conversation

/// The other conversations as pills, unread ones first.
#[derive(Debug, Clone, PartialEq)]
struct Pill {
    /// A channel key, or `dm:<peer>`.
    key: String,
    name: String,
    unread: usize,
}

/// Every channel but the open one, and the direct messages with something new.
fn pills(snap: &AppSnapshot) -> Vec<Pill> {
    let open = snap.active_channel();
    let channels = snap.s.channels.iter().map(|c| Pill {
        key: c.key.clone(),
        name: c.name.clone(),
        unread: c.unread,
    });
    let dms = snap.known_peers().filter(|p| p.unread > 0).map(|p| Pill {
        key: format!("dm:{}", p.id),
        name: p.name.clone(),
        unread: p.unread,
    });
    let mut all: Vec<Pill> = channels.chain(dms).filter(|p| p.key != open).collect();
    all.sort_by_key(|p| p.unread == 0);
    all
}

/// How many of `pills` fit in `room` px. The widths are an estimate on the wide side: GPUI
/// clips squarely, so a pill that only half fits must not be there at all.
fn fitting(pills: &[Pill], room: f32) -> usize {
    let mut used = 0.;
    pills
        .iter()
        .take_while(|p| {
            let letters = p.name.chars().count().min(14) as f32;
            used += 30. + letters * 8. + if p.unread > 0 { 28. } else { 0. };
            used <= room
        })
        .count()
}

/// A round 32px glyph button on the glass; `dot` marks something still to do.
fn round_btn(
    id: &'static str,
    icon: Icon,
    on: bool,
    tip: impl Into<gpui_kit::SharedString> + 'static,
    dot: bool,
) -> Stateful<Div> {
    selectable(
        div()
            .id(id)
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .relative()
            .size(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(theme::TEXT)
            .hover(|s| s.bg(theme::BG_HOVER).text_color(theme::TEXT_STRONG))
            .tooltip(tooltip(tip)),
        on,
    )
    .child(icon.size(18.))
    .when(dot && !on, |d| {
        d.child(
            div()
                .absolute()
                .top(px(4.))
                .right(px(4.))
                .size(px(7.))
                .rounded_full()
                .bg(theme::BADGE),
        )
    })
}

fn pill(snap: &AppSnapshot, p: &Pill) -> AnyElement {
    let key = p.key.clone();
    div()
        .id(ElementId::Name(format!("pill-{}", p.key).into()))
        .tab_index(0)
        .focus_visible(|s| s.shadow(focus_ring()))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(7.))
        .h(px(30.))
        .px(px(12.))
        .rounded_full()
        .bg(theme::BG_BUTTON)
        .cursor_pointer()
        .hover(|s| s.bg(theme::BG_SELECTED))
        .text_size(px(13.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT_STRONG)
        .child(div().max_w(px(112.)).truncate().child(p.name.clone()))
        .when(p.unread > 0, |d| d.child(badge(p.unread, false)))
        .on_click(snap.app.listener(move |app, _: &ClickEvent, window, cx| {
            match key.strip_prefix("dm:") {
                Some(peer) => app.open_dm(peer, window, cx),
                None => app.open_channel(&key, window, cx),
            }
        }))
        .test_support()
        .into_any_element()
}

/// The left panel: the app's own buttons, the open conversation and the way to the others.
pub(super) fn conversation(
    snap: &AppSnapshot,
    geo: &Geo,
    glass: &mut Glass,
    timeline: impl IntoElement,
    composer: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // The traffic lights of macOS sit where the panel starts.
    let top = if cfg!(target_os = "macos") {
        40.
    } else {
        MARGIN
    };
    let rect = [MARGIN, top, geo.panel_w, geo.h - top - MARGIN];
    let low = geo.h < 600.;
    let switching = snap.v.overlay == Overlay::Conversations;

    let brand = div()
        .id("orbit-brand")
        .flex_1()
        .h_full()
        .flex()
        .items_center()
        .text_size(px(15.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme::TEXT_STRONG)
        .child("FitCom");
    let head = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .h(px(if low { 42. } else { 52. }))
        .pl(px(20.))
        .pr(px(12.))
        .child(titlebar::draggable(brand, window, cx))
        .children(rail::games(snap, round_btn).map(|b| b.test_support()))
        .child(
            round_btn("nav-settings", Icon::Gear, false, "Settings", false)
                .on_click(
                    snap.app
                        .listener(|app, _: &ClickEvent, _, cx| app.show_settings(cx)),
                )
                .test_support(),
        );

    let tools = 2 + usize::from(geo.can_widen);
    let all = pills(snap);
    let shown = fitting(&all, geo.panel_w - 32. - tools as f32 * 30. - 8.);
    let hidden: usize = all.iter().skip(shown).map(|p| p.unread).sum();

    let title = div()
        .id("switch-conversation")
        .tab_index(0)
        .focus_visible(|s| s.shadow(focus_ring()))
        .flex()
        .items_center()
        .gap(px(10.))
        .mx(px(12.))
        .px(px(8.))
        .rounded(theme::RADIUS_CONTROL)
        .cursor_pointer()
        .hover(|s| s.bg(theme::BG_HOVER))
        .tooltip(tooltip(if switching {
            "Back to the conversation"
        } else {
            "Channels and direct messages"
        }))
        .child(pane_title(
            snap.active_name(),
            px(if low { 26. } else { 34. }),
        ))
        .child(
            Icon::Chev
                .size(20.)
                .text_color(theme::TEXT_MUTED)
                .when(switching, |i| i.rotate(radians(std::f32::consts::PI))),
        )
        .when(hidden > 0, |d| d.child(badge(hidden, false)))
        .on_click(snap.app.listener(|app, _: &ClickEvent, _, cx| {
            let v = app.v_mut();
            v.overlay = if v.overlay == Overlay::Conversations {
                Overlay::None
            } else {
                Overlay::Conversations
            };
            cx.notify();
        }))
        .test_support();

    let bar = div()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .px(px(16.))
        .pt(px(8.))
        .pb(px(6.))
        .children(all.iter().take(shown).map(|p| pill(snap, p)))
        .child(div().flex_1())
        .child(
            div()
                .flex()
                .flex_none()
                .gap(px(2.))
                .children(timeline::find_buttons(snap))
                .when(geo.can_widen, |d| {
                    let wide = snap.v.wide_chat;
                    d.child(
                        super::widgets::icon_btn("toggle-wide", Icon::Max, wide)
                            .tooltip(tooltip(if wide {
                                "Smaller conversation"
                            } else {
                                "Wider conversation"
                            }))
                            .on_click(snap.app.listener(|app, _: &ClickEvent, _, cx| {
                                app.v_mut().wide_chat ^= true;
                                cx.notify();
                            }))
                            .test_support(),
                    )
                }),
        );

    glass
        .panel("orbit-panel", geo, rect, window, cx)
        .child(head)
        .child(title)
        .when(!switching, |d| {
            d.child(bar)
                .child(div().relative().flex_1().min_h_0().child(timeline))
        })
        .when(switching, |d| d.child(switcher(snap)))
        .child(div().relative().flex_none().child(composer))
        .into_any_element()
}

/// Every channel and direct message, in place of the timeline.
fn switcher(snap: &AppSnapshot) -> impl IntoElement {
    div()
        .id("conversations")
        .relative()
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .px(px(16.))
        .pt(px(12.))
        .pb(px(12.))
        .flex()
        .flex_col()
        .gap(px(18.))
        .child(
            div()
                .flex_none()
                .children(channels::channel_list(snap))
                .child(
                    div().px(px(10.)).pt(px(8.)).flex().child(
                        Btn::new("new-channel", "New channel")
                            .icon(Icon::Plus)
                            .kind(BtnKind::Ghost)
                            .on_click(snap.app.listener(|app, _: &ClickEvent, window, cx| {
                                app.open_dialog(super::Dialog::new_channel(), window, cx)
                            })),
                    ),
                ),
        )
        .child(div().flex_none().children(channels::dm_list(snap)))
        .test_support()
}

/// The settings in one large panel, under the strip with Back and the window buttons.
pub(super) fn settings(
    geo: &Geo,
    glass: &mut Glass,
    pane: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let rect = [MARGIN, TOP, geo.w - 2. * MARGIN, geo.h - TOP - MARGIN];
    glass
        .panel("orbit-settings", geo, rect, window, cx)
        .child(div().relative().flex_1().min_h_0().child(pane))
        .into_any_element()
}

// ------------------------------------------------------------------ the foot of the scene

/// The dock, what you share and the update above it, and the shared screens beside it or on top.
pub(super) fn foot(
    snap: &AppSnapshot,
    geo: &Geo,
    strip: impl IntoElement,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let foot = Foot::of(snap, geo);
    let joined = snap.s.voice.joined;
    let lines = if joined {
        call::lines(snap)
    } else {
        Vec::new()
    };
    let screens = div()
        .max_w(px(geo.scene_w()))
        .flex()
        .when(foot.beside, |d| d.absolute().right_0().bottom_0())
        .child(strip);
    let (above, beside) = match (foot.tiles, foot.beside) {
        (0, _) => (None, None),
        (_, true) => (None, Some(screens)),
        (_, false) => (Some(screens), None),
    };
    div()
        .absolute()
        .left(px(geo.scene_x()))
        .right(px(MARGIN))
        .bottom(px(MARGIN))
        .flex()
        .flex_col()
        .items_start()
        .gap(px(GAP))
        .children(above)
        .children(status::update_chip(snap))
        .when(!lines.is_empty(), |d| {
            d.child(
                div()
                    .w(px(geo.scene_w().min(420.)))
                    .px(px(14.))
                    .py(px(8.))
                    .rounded(px(19.))
                    .bg(theme::BG_FLOAT)
                    .occlude()
                    .children(lines),
            )
        })
        .when(joined, |d| {
            d.children(call::game_btn(snap).map(|b| {
                div()
                    .rounded(theme::RADIUS_CONTROL)
                    .bg(theme::BG_FLOAT)
                    .child(b)
            }))
        })
        .child(dock(snap, &foot, window, cx))
        .children(beside)
        .into_any_element()
}

/// The call's buttons, and yourself until you join: then you are in orbit. The camera, screen and Spotify buttons are there only in a call, as
/// in Classic.
fn dock(snap: &AppSnapshot, foot: &Foot, window: &mut Window, cx: &mut App) -> impl IntoElement {
    let s = &snap.s;
    let size = foot.btn;
    let look = move |id: &'static str, icon: Icon, ground: theme::Tint, over: theme::Tint| {
        div()
            .id(id)
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .size(px(size))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(ground)
            .cursor_pointer()
            .text_color(theme::TEXT_STRONG)
            .hover(move |s| s.bg(over))
            .child(icon.size(20.))
    };
    let [mic, deafen, dnd] = channels::voice_toggles(snap, |id, icon, off, tip| {
        if off {
            look(id, icon, theme::DANGER_BG, theme::DANGER_LINE).text_color(theme::DANGER_TEXT)
        } else {
            look(id, icon, theme::BG_BUTTON, theme::BG_SELECTED)
        }
        .tooltip(tooltip(tip))
    });
    let media = s.voice.joined.then(|| {
        call::media_buttons(snap, |id, icon, on| {
            if on {
                look(id, icon, theme::ACCENT, theme::TEXT_STRONG).text_color(theme::ON_ACCENT)
            } else {
                look(id, icon, theme::BG_BUTTON, theme::BG_SELECTED)
            }
        })
    });

    let (name, hue) = (s.me.name.clone(), s.me.avatar);
    let picture = face(&snap.ui, s.me.picture.as_deref());
    let me = meter_view("self-avatar", &snap.meters, window, cx, move |m, _, _| {
        let speaking = m.self_speaking();
        div()
            .rounded_full()
            .border_2()
            .border_color(if speaking { theme::ACCENT } else { theme::RING })
            .child(avatar(&name, hue, picture.clone(), size - 4., None, false))
            .into_any_element()
    });
    let state = if s.do_not_disturb {
        "do not disturb"
    } else if snap.call_running() {
        "not in the call"
    } else {
        "online"
    };

    let ui = snap.ui.clone();
    let joined = s.voice.joined;
    let main = if joined {
        look("call-leave", Icon::Leave, theme::LEAVE, theme::DANGER)
            .w(px(if size > 40. { 64. } else { 46. }))
            .tooltip(tooltip("Leave the call"))
    } else {
        div()
            .id("btn-join")
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .h(px(size))
            .px(px(18.))
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .rounded_full()
            .bg(theme::ACCENT)
            .text_color(theme::ON_ACCENT)
            .font_weight(FontWeight::SEMIBOLD)
            .cursor_pointer()
            .hover(|s| s.bg(theme::TEXT_STRONG))
            .child(Icon::Wave.size(18.))
            .child(if snap.call_running() {
                "Join the call"
            } else {
                "Join voice"
            })
    }
    .on_click(move |_: &ClickEvent, _, _| commands::set_joined(&ui, !joined))
    .test_support();

    div()
        .id("dock")
        .occlude()
        .flex()
        .flex_none()
        .items_center()
        .gap(px(if size > 40. { 6. } else { 4. }))
        .p(px(8.))
        .rounded_full()
        .bg(theme::BG_FLOAT)
        .border_1()
        .border_color(theme::BORDER)
        .when(!joined, |d| d.child(me))
        .when(foot.named && !joined, |d| {
            d.child(
                div()
                    .w(px(130.))
                    .pl(px(6.))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(14.))
                            .line_height(px(18.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::TEXT_STRONG)
                            .child(s.me.name.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .text_color(theme::TEXT_MUTED)
                            .truncate()
                            .child(state),
                    ),
            )
        })
        .child(mic.test_support())
        .child(deafen.test_support())
        .children(media.into_iter().flatten().map(|b| b.test_support()))
        .child(dnd.test_support())
        .child(main)
        .test_support()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From the smallest window to a 4K one, with and without shared screens and the wide
    /// conversation: nobody stands on somebody else, on the panel or under the dock. Revert to
    /// see it fail: place the columns closer than `NODE_W`, or drop the clamp to `bottom`.
    #[test]
    fn friends_never_cover_each_other() {
        for (w, h) in [
            (780., 460.),
            (1024., 700.),
            (1180., 720.),
            (1920., 1040.),
            (2560., 1080.),
            (3840., 2160.),
            (900., 1400.),
        ] {
            for wide in [false, true] {
                let geo = Geo::new(w, h, wide);
                assert!(geo.scene_w() >= SCENE_MIN, "{w}x{h} wide {wide}: {geo:?}");
                for tiles in 0..4 {
                    let bottom = Foot::new(&geo, tiles, 60.).bottom;
                    for n in 0..14 {
                        let (nodes, height) = geo.place(bottom, n);
                        assert_eq!(nodes.len(), n);
                        let at = format!("{w}x{h} wide {wide} tiles {tiles} n {n}");
                        for (i, a) in nodes.iter().enumerate() {
                            assert!(a.x >= geo.scene_x() - 1., "{at}: on the panel {a:?}");
                            assert!(a.x + NODE_W <= w - MARGIN + 1., "{at}: off the edge {a:?}");
                            let end = (TOP + height).max(bottom).max(TOP + Node::height(a.size));
                            assert!(
                                a.y >= TOP && a.y + Node::height(a.size) <= end + 1.,
                                "{at}: {a:?}"
                            );
                            for b in &nodes[i + 1..] {
                                let apart = (a.x - b.x).abs() >= NODE_W - 0.5
                                    || (a.y - b.y).abs() >= Node::height(a.size.min(b.size));
                                assert!(apart, "{at}: {a:?} covers {b:?}");
                            }
                        }
                    }
                }
            }
        }
    }

    /// Unread pills come first and the row stops before one that would be cut in half.
    #[test]
    fn pills_stop_before_the_edge() {
        let p = |name: &str, unread| Pill {
            key: name.into(),
            name: name.into(),
            unread,
        };
        let all = [p("weekend", 5), p("server talk", 0), p("plaatjes", 0)];
        assert_eq!(fitting(&all, 0.), 0);
        assert_eq!(fitting(&all, 250.), 2);
        assert_eq!(fitting(&all, 1000.), 3);
    }
}

#[cfg(test)]
mod window_tests {
    use super::super::composer::window_tests::{Harness, BOB};
    use super::*;
    use crate::engine::UiCommand;
    use crate::ui::state::Presence;
    use crate::ui::theme::ThemeId;
    use gpui_kit::test::TestWindowExt;
    use gpui_kit::{size, TestAppContext, VisualTestContext};

    fn frame(h: &Harness, cx: &mut TestAppContext) {
        cx.run_until_parked();
        h.with_window(cx, |window, cx| window.render_frame(cx));
    }

    fn orbit(cx: &mut TestAppContext, joined: bool) -> Harness {
        let h = Harness::new(cx);
        h.change(cx, |s| {
            s.theme = ThemeId::Orbit;
            s.voice.joined = joined;
        });
        frame(&h, cx);
        h
    }

    /// Orbit has no rail, no member list and no status bar, so everything they held must be on
    /// the glass or in the dock, whole, from the smallest window up. Revert to see it fail:
    /// make the dock's buttons 60px, or drop one from `dock`.
    #[gpui_kit::test]
    fn every_control_is_on_screen(cx: &mut TestAppContext) {
        let h = orbit(cx, true);
        for (w, hi) in [(780., 460.), (1180., 720.), (2560., 1080.)] {
            cx.simulate_window_resize(h.window, size(px(w), px(hi)));
            frame(&h, cx);
            for id in [
                "switch-conversation",
                "nav-wordle",
                "nav-krillion",
                "nav-settings",
                "composer-send",
                "dock",
                "btn-mic",
                "btn-deaf",
                "btn-dnd",
                "call-cam",
                "call-share",
                "call-spotify",
                "call-leave",
            ] {
                let b = h.with_window(cx, |window, _| window.find(id).bounds());
                let (right, bottom) = (f32::from(b.right()), f32::from(b.bottom()));
                assert!(
                    f32::from(b.left()) >= 0.
                        && f32::from(b.top()) >= 0.
                        && right <= w
                        && bottom <= hi,
                    "{id} at {w}x{hi}: {b:?}"
                );
            }
        }
    }

    /// The title is the only way to another channel or person. Revert to see it fail: leave
    /// the overlay open in `show_channel`/`show_dm`, or drop the click on the title.
    #[gpui_kit::test]
    fn the_title_leads_to_every_conversation(cx: &mut TestAppContext) {
        let h = orbit(cx, false);
        h.with_window(cx, |window, cx| window.click("switch-conversation", cx));
        frame(&h, cx);
        let row = ElementId::Name(format!("dm-{BOB}").into());
        h.with_window(cx, |window, cx| window.click(row, cx));
        frame(&h, cx);
        let (dm, overlay) = h
            .app
            .read_with(cx, |app, _| (app.v.dm.clone(), app.v.overlay));
        assert_eq!((dm, overlay), (Some(BOB.to_string()), Overlay::None));
        assert!(h.with_window(cx, |window, _| window.try_find("conversations").is_none()));
    }

    /// Settings cover everything, so Back must bring the conversation back. And the theme is
    /// chosen there. Revert to see it fail: drop `nav-back`, or the click on `theme_card`.
    #[gpui_kit::test]
    fn settings_have_a_way_back_and_the_theme(cx: &mut TestAppContext) {
        let mut h = orbit(cx, false);
        h.with_window(cx, |window, cx| window.click("nav-settings", cx));
        frame(&h, cx);
        assert!(h.with_window(cx, |window, _| window.try_find("composer-send").is_none()));
        h.with_window(cx, |window, cx| window.click("theme-classic", cx));
        let sent = h.drain();
        assert!(
            sent.iter()
                .any(|c| matches!(c, UiCommand::ZetThema(t) if t == "classic")),
            "{sent:?}"
        );
        h.with_window(cx, |window, cx| window.click("nav-back", cx));
        frame(&h, cx);
        h.with_window(cx, |window, _| window.find("composer-send"));
    }

    /// The choice takes effect in the open window, both ways. Revert to see it fail: drop
    /// `theme::apply` from `apply_state`.
    #[gpui_kit::test]
    fn a_theme_switch_rebuilds_the_open_window(cx: &mut TestAppContext) {
        let h = orbit(cx, false);
        let shells = |cx: &mut TestAppContext| {
            h.with_window(cx, |window, _| {
                (
                    window.try_find("dock").is_some(),
                    window.try_find("composer-send").is_some(),
                )
            })
        };
        assert_eq!(shells(cx), (true, true));
        h.change(cx, |s| s.theme = ThemeId::Classic);
        frame(&h, cx);
        assert_eq!(shells(cx), (false, false));
    }

    /// The planet takes work only while somebody looks at it: with FitCom in front, in Orbit,
    /// switched on, and with Windows' animations on. Revert to see it fail: drop a condition
    /// from `turn_planet`, or its call in the activation observer.
    #[gpui_kit::test]
    fn the_planet_turns_only_while_you_look(cx: &mut TestAppContext) {
        let h = orbit(cx, false);
        let turning = |cx: &mut TestAppContext| {
            frame(&h, cx);
            h.app.read_with(cx, |app, _| app.planet.turning.is_some())
        };
        assert!(!turning(cx), "switched off");
        h.change(cx, |s| s.planet_turns = true);
        h.with_window(cx, |window, _| window.activate_window());
        assert!(turning(cx));
        for _ in 0..2 {
            cx.executor().advance_clock(STEP);
            cx.run_until_parked();
        }
        let (turn, shown) = h
            .app
            .read_with(cx, |app, _| (app.planet.turn, app.planet.frame.is_some()));
        assert!(turn >= 2 && shown, "{turn} steps");

        // Not drawn again, as a window in the tray: it has to stop without that.
        VisualTestContext::from_window(h.window, cx).deactivate_window();
        cx.run_until_parked();
        let still = h.app.read_with(cx, |app, _| app.planet.turning.is_some());
        assert!(!still, "behind another window");
        let stays = h.app.read_with(cx, |app, _| app.planet.frame.is_some());
        assert!(stays, "it must not jump back");
        h.with_window(cx, |window, _| window.activate_window());
        assert!(turning(cx));

        cx.update(|cx| cx.set_reduce_motion(true));
        assert!(!turning(cx), "no animations");
        cx.update(|cx| cx.set_reduce_motion(false));
        assert!(turning(cx));
        h.change(cx, |s| s.theme = ThemeId::Classic);
        assert!(!turning(cx), "Classic");
    }

    /// Revert to see it fail: drop the switch from the theme's field, or its click.
    #[gpui_kit::test]
    fn the_planet_has_an_off_switch(cx: &mut TestAppContext) {
        let mut h = orbit(cx, false);
        h.change(cx, |s| s.planet_turns = true);
        h.with_window(cx, |window, cx| window.click("nav-settings", cx));
        frame(&h, cx);
        h.with_window(cx, |window, cx| window.click("planet-turns", cx));
        let sent = h.drain();
        assert!(
            sent.iter()
                .any(|c| matches!(c, UiCommand::ZetPlaneetDraait(false))),
            "{sent:?}"
        );
    }

    /// The system is the call: who is only online waits in the strip at the top, who is offline
    /// is not in sight, and joining puts somebody in orbit. Revert to see it fail: send every
    /// row to `call` in `MembersPane::scene`.
    #[gpui_kit::test]
    fn only_the_call_circles_the_planet(cx: &mut TestAppContext) {
        let h = orbit(cx, false);
        let place = |cx: &mut TestAppContext, id: String| {
            h.with_window(cx, |window, _| {
                let found = window.try_find(ElementId::Name(id.into()));
                found.map(|e| f32::from(e.bounds().top()))
            })
        };
        let bob = || format!("mem-{BOB}");
        let presence = |cx: &mut TestAppContext, presence, in_call| {
            h.change(cx, |s| {
                s.peers[0].presence = presence;
                s.peers[0].in_call = in_call;
            });
            frame(&h, cx);
        };
        presence(cx, Presence::Online, false);
        assert!(place(cx, bob()).unwrap() < TOP, "online: at the top");
        presence(cx, Presence::Online, true);
        assert!(place(cx, bob()).unwrap() >= TOP, "in the call: in orbit");
        presence(cx, Presence::Offline, false);
        assert_eq!(place(cx, bob()), None, "offline: out of sight");
        assert!(place(cx, "away".into()).unwrap() < TOP);

        assert!(place(cx, "orbit-join".into()).is_some());
        assert_eq!(place(cx, "mem-@self".into()), None);
        h.change(cx, |s| s.voice.joined = true);
        frame(&h, cx);
        assert_eq!(place(cx, "orbit-join".into()), None);
        assert!(place(cx, "mem-@self".into()).is_some(), "you go into orbit");
    }

    /// Your empty place is a way into the call. Revert to see it fail: drop its click.
    #[gpui_kit::test]
    fn the_empty_place_joins_the_call(cx: &mut TestAppContext) {
        let mut h = orbit(cx, false);
        h.with_window(cx, |window, cx| window.click("orbit-join", cx));
        let sent = h.drain();
        assert!(
            sent.iter().any(|c| matches!(c, UiCommand::VoiceDeelnemen)),
            "{sent:?}"
        );
    }

    /// Who is offline is one click away, and a second one writes to them. Revert to see it
    /// fail: drop `on_open_change` from `away_button`, or the click from `away_row`.
    #[gpui_kit::test]
    fn the_offline_button_leads_to_their_conversation(cx: &mut TestAppContext) {
        let h = orbit(cx, false);
        h.change(cx, |s| s.peers[0].presence = Presence::Offline);
        frame(&h, cx);
        h.with_window(cx, |window, cx| window.click("away", cx));
        frame(&h, cx);
        frame(&h, cx);
        let row = ElementId::Name(format!("away-{BOB}").into());
        h.with_window(cx, |window, cx| window.click(row, cx));
        frame(&h, cx);
        let (dm, overlay) = h
            .app
            .read_with(cx, |app, _| (app.v.dm.clone(), app.v.overlay));
        assert_eq!((dm, overlay), (Some(BOB.to_string()), Overlay::None));
        assert!(h.with_window(cx, |window, _| window.try_find("away-list").is_none()));
    }

    /// A friend by the planet is the row of the member list. Revert to see it fail: drop
    /// `with_audio` from `friend`.
    #[gpui_kit::test]
    fn a_click_on_a_friend_opens_their_audio(cx: &mut TestAppContext) {
        let h = orbit(cx, true);
        let who = ElementId::Name(format!("mem-{BOB}").into());
        h.with_window(cx, |window, cx| window.click(who, cx));
        frame(&h, cx);
        frame(&h, cx);
        let open = h.app.read_with(cx, |app, _| app.v.audio_for.clone());
        assert_eq!(open.as_deref(), Some(BOB));
        h.with_window(cx, |window, _| window.find("audio-popover"));
    }
}
