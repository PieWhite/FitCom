//! The themes as Rust: the palette, the alias tokens views use, the layout sizes, the radii,
//! the one soft shadow, and the fonts that ship inside the binary.
//!
//! Every token holds one value per theme ([`Tint`], [`Measure`], [`Face`]) and resolves to the
//! chosen one ([`current`]) when a view turns it into a GPUI colour, so a view names a token
//! and never asks which theme it is in. Only the layout differs outside this file:
//! `view/orbit.rs` is the shell of [`ThemeId::Orbit`].
//!
//! A colour that is not one of the [`c`] values (or an alpha of one, as [`BACKDROP`]) is a
//! bug. Views use the alias tokens below where one exists, so a later palette change stays
//! one edit.
//!
//! The grammar of Classic (design B, "black chrome"): pure black ground, 1px hairlines, no hard shadows. Hover is [`BG_HOVER`];
//! selected is [`BG_SELECTED`] with a [`SELECTED_EDGE`] line and [`TEXT_STRONG`] text, never
//! an inversion. Disabled is [`DISABLED_OPACITY`]. Only popovers and dialogs carry
//! [`soft_shadow`]. Radii: [`RADIUS_CONTROL`] for controls and rows, [`RADIUS_FIELD`] for the
//! composer and self panel, [`RADIUS_CARD`] for cards, popovers and dialogs, `rounded_full`
//! for avatars, dots and badges.
//!
//! Type: [`UI_FONT`] (Inter) for body at 14px, [`DISPLAY_FONT`] (Instrument Serif) for pane
//! and dialog titles, [`MONO_FONT`] for timestamps, counts, RTT, file names and the
//! uppercase section labels. Weights: names, buttons and badges 500, monograms 600, the
//! rest regular. GPUI has no `letter-spacing` (see `widgets::tracked`) and no
//! `text-transform` (call `.to_uppercase()`).

use gpui_kit::component::theme::{Theme, ThemeMode};
use gpui_kit::{
    point, px, AbsoluteLength, App, BoxShadow, DefiniteLength, Fill, FontWeight, Hsla, Length,
    Pixels, Rgba, SharedString,
};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::sync::atomic::{AtomicU8, Ordering};

/// The themes to choose from in Settings → Account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeId {
    /// Design B, "black chrome": rail, channel column, timeline, member list.
    Classic,
    /// A picture fills the window and everything floats over it: the conversation in a glass
    /// panel, who is in the call in orbit around the planet.
    #[default]
    Orbit,
}

impl ThemeId {
    pub const ALL: [ThemeId; 2] = [ThemeId::Classic, ThemeId::Orbit];

    /// The name in `config.toml`.
    pub fn name(self) -> &'static str {
        match self {
            ThemeId::Classic => "classic",
            ThemeId::Orbit => "orbit",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ThemeId::Classic => "Classic",
            ThemeId::Orbit => "Orbit",
        }
    }

    /// An unknown name (a theme of a newer version) is the default, never an error.
    pub fn from_name(name: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|t| t.name() == name)
            .unwrap_or_default()
    }
}

/// Which theme the tokens resolve to. An atomic because the engine asks for
/// [`viewer_menu_style`] from its own thread.
#[cfg(not(test))]
static CURRENT: AtomicU8 = AtomicU8::new(0);
// Window tests run side by side, each on a thread of its own: one that switches the theme must
// not change it under the others.
#[cfg(test)]
thread_local! {
    static CURRENT: AtomicU8 = const { AtomicU8::new(0) };
}

#[cfg(not(test))]
fn slot<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    f(&CURRENT)
}
#[cfg(test)]
fn slot<R>(f: impl FnOnce(&AtomicU8) -> R) -> R {
    CURRENT.with(f)
}

pub fn current() -> ThemeId {
    ThemeId::ALL[slot(|c| c.load(Ordering::Relaxed)) as usize]
}

/// Whether the window is drawn by `view/orbit.rs`: for the few places where a shared piece
/// needs another shape there, not only another token.
pub fn orbit() -> bool {
    current() == ThemeId::Orbit
}

/// Switches every token and gpui-kit's own components. The caller redraws the window.
pub fn apply(theme: ThemeId, cx: &mut App) {
    slot(|c| c.store(theme as u8, Ordering::Relaxed));
    dress_kit(cx);
}

/// A colour per theme, in the order of [`ThemeId::ALL`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tint([Rgba; 2]);

impl Tint {
    /// The same colour in Classic, another one in Orbit.
    const fn orbit(self, colour: Rgba) -> Tint {
        Tint([self.0[0], colour])
    }
    pub fn get(self) -> Rgba {
        self.0[current() as usize]
    }
    /// The colour as bytes for what GPUI does not draw (the viewer's menu, the in-game
    /// overlay), which know no alpha: laid over `ground`.
    pub fn bytes_on(self, ground: Tint) -> [u8; 3] {
        let (c, g) = (self.get(), ground.get());
        [(c.r, g.r), (c.g, g.g), (c.b, g.b)]
            .map(|(v, under)| ((v * c.a + under * (1. - c.a)) * 255.).round() as u8)
    }
}

impl From<Tint> for Rgba {
    fn from(t: Tint) -> Self {
        t.get()
    }
}
impl From<Tint> for Hsla {
    fn from(t: Tint) -> Self {
        t.get().into()
    }
}
impl From<Tint> for Fill {
    fn from(t: Tint) -> Self {
        t.get().into()
    }
}

/// A size per theme.
#[derive(Debug, Clone, Copy)]
pub struct Measure([Pixels; 2]);

impl From<Measure> for Pixels {
    fn from(m: Measure) -> Self {
        m.0[current() as usize]
    }
}
impl From<Measure> for AbsoluteLength {
    fn from(m: Measure) -> Self {
        Pixels::from(m).into()
    }
}
impl From<Measure> for DefiniteLength {
    fn from(m: Measure) -> Self {
        Pixels::from(m).into()
    }
}
impl From<Measure> for Length {
    fn from(m: Measure) -> Self {
        Pixels::from(m).into()
    }
}

/// A font family per theme.
#[derive(Debug, Clone, Copy)]
pub struct Face([&'static str; 2]);

impl From<Face> for SharedString {
    fn from(f: Face) -> Self {
        f.0[current() as usize].into()
    }
}

const fn hex(v: u32) -> Rgba {
    Rgba {
        r: ((v >> 16) & 0xff) as f32 / 255.0,
        g: ((v >> 8) & 0xff) as f32 / 255.0,
        b: (v & 0xff) as f32 / 255.0,
        a: 1.0,
    }
}

const fn alpha(v: u32, a: f32) -> Rgba {
    Rgba { a, ..hex(v) }
}

const CLEAR: Rgba = alpha(0x000000, 0.);

/// Classic's colour, then Orbit's.
const fn t(classic: u32, orbit: u32) -> Tint {
    Tint([hex(classic), hex(orbit)])
}

/// The palette; nothing else exists.
pub mod c {
    use super::{alpha, hex, t, Tint};
    /// The ground of everything: panes, buttons, popovers, dialogs.
    pub const VOID: Tint = t(0x000000, 0x0B121B);
    /// Hover and selected rows, avatar grounds, meter tracks.
    pub const LIFT: Tint = Tint([hex(0x0B0E14), alpha(0xFFFFFF, 0.1)]);
    /// A message under the pointer, wells, empty video tiles.
    pub const WELL: Tint = Tint([hex(0x05070A), alpha(0xFFFFFF, 0.05)]);
    /// Every line: pane edges, card and control frames.
    pub const HAIRLINE: Tint = Tint([hex(0x292D30), alpha(0xFFFFFF, 0.14)]);
    /// The offline ring, the unlit dot.
    pub const CHARCOAL: Tint = t(0x464A4D, 0x5C6B78);
    /// Hover frames, timestamps, quiet glyphs.
    pub const IRON: Tint = t(0x6E727A, 0x8798A3);
    /// Muted text: secondary lines, section labels.
    pub const ASH: Tint = t(0xA1A4A5, 0xB9C9CF);
    /// Body text.
    pub const BONE: Tint = t(0xF0F0F0, 0xEEF5F5);
    /// Headings, names, selected rows.
    pub const WHITE: Tint = t(0xFFFFFF, 0xFFFFFF);
    /// The one accent: focus ring, badges, sliders, the watched stream, the NEW divider.
    pub const CHROME: Tint = t(0xD4D7DB, 0xFFE3B8);
    /// Links and code numbers.
    pub const CHROME_DIM: Tint = t(0xB8BCC2, 0xFFC9A0);
    /// Presence: online, in call, speaking, success.
    pub const GREEN: Tint = t(0x3AD389, 0x86E3AE);
    /// LIVE, errors, Leave, do-not-disturb, a switched-off toggle.
    pub const RED: Tint = t(0xFF9592, 0xFF8F7D);
    /// The frame of anything red.
    pub const RED_LINE: Tint = t(0x5A2A2A, 0x8A3B33);
    /// The ground of a switched-off toggle.
    pub const RED_BG: Tint = t(0x1A0B0B, 0x4A1D1B);
    /// Connecting, away, Wordle near.
    pub const AMBER: Tint = t(0xFFCA16, 0xFFCB6B);
    /// Identity hue 1, code keys and file names.
    pub const SKY: Tint = t(0x70B8FF, 0x9CC8FF);
}

// ------------------------------------------------------------------ alias tokens

pub const BG_CANVAS: Tint = c::VOID.orbit(CLEAR);
pub const BG_SIDEBAR: Tint = c::VOID.orbit(CLEAR);
pub const BG_RAISED: Tint = c::VOID.orbit(hex(0x121D29));
pub const BG_CODE: Tint = c::VOID.orbit(alpha(0x000000, 0.35));
/// The ground of a text button. Orbit's lies on glass, so it lets that through.
pub const BG_BUTTON: Tint = c::VOID.orbit(alpha(0xFFFFFF, 0.1));
/// Behind a monogram. Opaque, because an avatar also floats over the picture.
pub const BG_AVATAR: Tint = c::LIFT.orbit(hex(0x2A3B4C));
/// What floats over the picture in Orbit: the dock, the name tags, the banner.
pub const BG_FLOAT: Tint = c::VOID.orbit(alpha(0x0B121B, 0.8));
/// The tint over the blurred picture in Orbit's panels: the conversation has to be readable.
pub const BG_GLASS: Tint = c::VOID.orbit(alpha(0x0B121B, 0.74));
/// The message field.
pub const BG_FIELD: Tint = c::VOID.orbit(alpha(0xFFFFFF, 0.08));
/// The ring around a friend who is not speaking.
pub const RING: Tint = c::HAIRLINE.orbit(alpha(0xFFFFFF, 0.55));
/// Your place in orbit while you are not in the call: the planet shows through.
pub const EMPTY_SEAT: Tint = c::VOID.orbit(alpha(0x0B121B, 0.45));
/// The line of an orbit.
pub const PATH: Tint = c::HAIRLINE.orbit(alpha(0xFFFFFF, 0.2));
/// The filled Leave button.
pub const LEAVE: Tint = c::RED_BG.orbit(hex(0xE4503E));
/// The count in a badge.
pub const BADGE: Tint = c::CHROME.orbit(hex(0xFF9F73));
pub const BG_WELL: Tint = c::WELL.orbit(hex(0x0F1A25));

/// Hover is a flat lift; selected is the same lift with a hairline frame and white text.
pub const BG_HOVER: Tint = c::LIFT;
pub const BG_SELECTED: Tint = c::LIFT.orbit(alpha(0xFFFFFF, 0.16));
pub const SELECTED_EDGE: Tint = c::HAIRLINE.orbit(CLEAR);
pub const BG_MSG_HOVER: Tint = c::WELL;

pub const BORDER: Tint = c::HAIRLINE;
/// The frame of a control under the pointer.
pub const BORDER_HOVER: Tint = c::IRON.orbit(alpha(0xFFFFFF, 0.36));

/// Three text tiers plus white for what must stand out.
pub const TEXT_STRONG: Tint = c::WHITE;
pub const TEXT: Tint = c::BONE;
pub const TEXT_MUTED: Tint = c::ASH;
pub const TEXT_DIM: Tint = c::IRON;

pub const ACCENT: Tint = c::CHROME;
/// Text on a chrome fill (badges, the drop target).
pub const ON_ACCENT: Tint = c::VOID;
pub const LINK: Tint = c::CHROME_DIM;

pub const ONLINE: Tint = c::GREEN;
pub const CONNECTING: Tint = c::AMBER;
pub const DND: Tint = c::RED;
pub const OFFLINE: Tint = c::CHARCOAL;

/// A message that mentions you: a lift with a chrome edge.
pub const MENTION_BG: Tint = c::LIFT.orbit(alpha(0xFFE3B8, 0.13));
pub const MENTION_BORDER: Tint = c::CHROME.orbit(alpha(0xFFE3B8, 0.32));

pub const DANGER: Tint = c::RED;
pub const DANGER_TEXT: Tint = c::RED;
pub const DANGER_LINE: Tint = c::RED_LINE;
/// The ground of a pressed "off" toggle (mic off, deafened, do-not-disturb).
pub const DANGER_BG: Tint = c::RED_BG;

/// Per-peer identity hues, indexed by `PeerState::avatar` (1, 2, 3).
pub const AV_1: Tint = c::SKY;
pub const AV_2: Tint = c::AMBER.orbit(hex(0xFFB48C));
pub const AV_3: Tint = c::GREEN;

/// The identity hue for an `avatar` number from the state (1..=3; anything else is 3, the
/// same fallback `state.rs` uses). It colours the monogram, not a fill.
pub fn avatar_hue(avatar: u8) -> Tint {
    match avatar {
        1 => AV_1,
        2 => AV_2,
        _ => AV_3,
    }
}

/// The author above a message: Orbit names people in their own hue.
pub fn author_colour(avatar: u8) -> Tint {
    TEXT_STRONG.orbit(avatar_hue(avatar).0[1])
}

pub const WDL_HIT: Tint = c::GREEN;
pub const WDL_NEAR: Tint = c::AMBER;
pub const WDL_MISS: Tint = c::HAIRLINE;

/// Krillion rarity tiers, mapped strictly onto the `c` palette.
pub const KRL_MISS: Tint = c::HAIRLINE;
pub const KRL_PLANKTON: Tint = c::IRON;
pub const KRL_TOO_CLEVER: Tint = c::RED;
pub const KRL_SCHOOLER: Tint = c::CHROME;
pub const KRL_RARE: Tint = c::SKY;
pub const KRL_DEEP_CUT: Tint = c::GREEN;
pub const KRL_KRILLION: Tint = c::AMBER;

pub const CODE_KEY: Tint = c::SKY;
pub const CODE_STR: Tint = c::BONE;
pub const CODE_NUM: Tint = c::CHROME_DIM;

/// The modal dim and the drop overlay: flat void at 85%.
pub const BACKDROP: Tint = Tint([alpha(0x000000, 0.85), alpha(0x03070C, 0.72)]);
/// `:disabled`: everything unavailable is this transparent, never a second colour.
pub const DISABLED_OPACITY: f32 = 0.45;

// ------------------------------------------------------------------ sizes

pub const TITLEBAR_H: Pixels = px(36.);
pub const STATUS_H: Pixels = px(28.);
pub const RAIL_W: Pixels = px(60.);
pub const CHAN_W: Pixels = px(248.);
/// `@media (max-width: 820px)` in the stylesheet.
pub const CHAN_W_NARROW: Pixels = px(200.);
pub const MEMBER_W: Pixels = px(240.);
/// Every pane's head (channels, timeline, members).
pub const HEAD_H: Pixels = px(60.);
/// The empty strip left and right of the conversation.
pub const GUTTER: Measure = Measure([px(28.), px(20.)]);
pub const SETTINGS_NAV_W: Pixels = px(220.);
/// Below this the member list closes, as state (see `AppView::apply_width`).
pub const NARROW_MEMBERS: Pixels = px(1080.);
/// Below this the channel column slims and the topic hides.
pub const NARROW_CHANNELS: Pixels = px(820.);
/// The macOS traffic lights sit in the titlebar; this keeps the brand clear of them.
pub const MAC_TITLEBAR_INSET: Pixels = px(84.);

pub const RADIUS_CONTROL: Measure = Measure([px(6.), px(12.)]);
pub const RADIUS_FIELD: Measure = Measure([px(10.), px(24.)]);
pub const RADIUS_CARD: Measure = Measure([px(16.), px(22.)]);

// ------------------------------------------------------------------ type

/// The bundled Inter as the system knows it: Windows names a family after the font's `STAT`
/// table, which calls this cut of it "Inter Text".
const INTER: &str = if cfg!(windows) { "Inter Text" } else { "Inter" };
/// Classic asks for "Inter" everywhere, which Windows does not find and answers with Segoe UI:
/// the look everybody there knows, so it stays.
pub const UI_FONT: Face = Face(["Inter", INTER]);
pub const DISPLAY_FONT: Face = Face(["Instrument Serif", INTER]);
/// Times, counts and the small labels: figures in mono in Classic only.
pub const MONO_FONT: Face = Face([CODE_FONT, INTER]);
/// Code, addresses and keys, mono in every theme.
pub const CODE_FONT: &str = "JetBrains Mono";
/// `body { font-size: 14px; line-height: 1.45 }`.
pub const BASE_TEXT: Pixels = px(14.);
pub const BASE_LINE_HEIGHT: f32 = 1.45;
/// A pane head's title; the settings page uses [`DISPLAY_TEXT_LARGE`].
pub const DISPLAY_TEXT: Pixels = px(26.);
pub const DISPLAY_TEXT_LARGE: Pixels = px(32.);
/// The weight of anything in [`DISPLAY_FONT`].
pub fn display_weight() -> FontWeight {
    match current() {
        ThemeId::Classic => FontWeight::NORMAL,
        ThemeId::Orbit => FontWeight::SEMIBOLD,
    }
}
/// The uppercase mono section labels and every small mono reading.
pub const LABEL_TEXT: Pixels = px(11.5);

/// Also the in-game overlay's font (decision 53), loaded into GDI as "Inter Medium".
pub const INTER_MEDIUM: &[u8] = include_bytes!("assets/fonts/Inter-Medium.ttf");

const FONTS: [&[u8]; 5] = [
    include_bytes!("assets/fonts/Inter-Regular.ttf"),
    INTER_MEDIUM,
    include_bytes!("assets/fonts/Inter-SemiBold.ttf"),
    include_bytes!("assets/fonts/InstrumentSerif-Regular.ttf"),
    include_bytes!("assets/fonts/JetBrainsMono-Regular.ttf"),
];

/// The pop-out viewer's right-click menu in the B tokens: the popover's ground, hairline and
/// corners, `popover_item`'s text and hover. The video crate draws it and knows no colours.
pub fn viewer_menu_style() -> fitcom_video::MenuStijl {
    let rgb = |t: Tint| t.bytes_on(BG_RAISED);
    fitcom_video::MenuStijl {
        grond: rgb(BG_RAISED),
        rand: rgb(BORDER),
        hover: rgb(BG_HOVER),
        tekst: rgb(TEXT_MUTED),
        sterk: rgb(TEXT_STRONG),
        gedimd: rgb(TEXT_DIM),
        accent: rgb(ACCENT),
        hoek: f32::from(Pixels::from(RADIUS_CARD)),
        hoek_rij: f32::from(Pixels::from(RADIUS_CONTROL)),
        font: INTER_MEDIUM,
        font_naam: "Inter Medium",
    }
}

// ------------------------------------------------------------------ shadow

/// `0 20px 50px rgba(0,0,0,.8)`: the only shadow, for popovers and dialogs.
pub fn soft_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(c::VOID).opacity(0.8),
        offset: point(px(0.), px(20.)),
        blur_radius: px(50.),
        spread_radius: px(0.),
        inset: false,
    }]
}

/// The light around someone who speaks, in Orbit.
pub fn glow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(ACCENT).opacity(0.55),
        offset: point(px(0.), px(0.)),
        blur_radius: px(26.),
        spread_radius: px(2.),
        inset: false,
    }]
}

// ------------------------------------------------------------------ installation

/// Registers the bundled fonts and dresses gpui-kit's own components in this world, so a
/// Select, Slider, Switch, Tooltip or PopupMenu from the kit arrives in black chrome. Call
/// once, after `gpui_kit::init` and before the window opens: the fonts must exist before
/// the theme names them, or the kit swaps in a fallback.
pub fn install(cx: &mut App) {
    if let Err(e) = cx
        .text_system()
        .add_fonts(FONTS.iter().map(|f| Cow::Borrowed(*f)).collect())
    {
        tracing::warn!(error = %e, "registering the bundled fonts failed");
    }
    Theme::change(ThemeMode::Dark, None, cx);
    dress_kit(cx);
}

/// The kit's half of a theme: called once at the start and again on every switch.
fn dress_kit(cx: &mut App) {
    Theme::update(cx, |t| {
        t.font_family = UI_FONT.into();
        t.font_size = BASE_TEXT;
        t.mono_font_family = CODE_FONT.into();
        t.mono_font_size = px(12.5);
        t.radius = RADIUS_CONTROL.into();
        t.radius_lg = RADIUS_CARD.into();
        t.shadow = false;

        let k = &mut t.colors;
        let h = |v: Tint| Hsla::from(v);
        k.background = h(c::VOID);
        k.foreground = h(TEXT);
        k.border = h(BORDER);
        k.input = h(BORDER);
        k.ring = h(ACCENT);
        k.caret = h(TEXT_STRONG);
        k.selection = h(c::CHROME).opacity(0.25);
        k.accent = h(BG_HOVER);
        k.accent_foreground = h(TEXT_STRONG);
        k.primary = h(c::VOID);
        k.primary_hover = h(BG_HOVER);
        k.primary_active = h(BG_SELECTED);
        k.primary_foreground = h(TEXT_STRONG);
        k.secondary = h(c::VOID);
        k.secondary_hover = h(BG_HOVER);
        k.secondary_active = h(BG_SELECTED);
        k.secondary_foreground = h(TEXT);
        k.muted = h(c::LIFT);
        k.muted_foreground = h(TEXT_MUTED);
        k.popover = h(BG_RAISED);
        k.popover_foreground = h(TEXT);
        k.danger = h(DANGER_BG);
        k.danger_hover = h(DANGER_BG);
        k.danger_active = h(DANGER_BG);
        k.danger_foreground = h(DANGER_TEXT);
        k.success = h(ONLINE);
        k.warning = h(CONNECTING);
        k.info = h(ACCENT);
        k.link = h(LINK);
        k.link_hover = h(TEXT_STRONG);
        k.link_active = h(TEXT_STRONG);
        k.list = h(c::VOID);
        k.list_hover = h(BG_HOVER);
        k.list_active = h(BG_SELECTED);
        k.list_active_border = h(SELECTED_EDGE);
        k.scrollbar = h(c::VOID).opacity(0.);
        k.scrollbar_thumb = h(c::CHARCOAL);
        k.scrollbar_thumb_hover = h(c::IRON);
        k.slider_bar = h(ACCENT);
        k.slider_thumb = h(c::WHITE);
        k.switch = h(c::LIFT);
        k.switch_thumb = h(c::ASH);
        k.progress_bar = h(ACCENT);
        k.overlay = h(BACKDROP);
        k.window_border = h(BORDER);
        k.title_bar = h(c::VOID);
        k.title_bar_border = h(BORDER);
        k.sidebar = h(c::VOID);
        k.sidebar_foreground = h(TEXT);
        k.sidebar_border = h(BORDER);
        k.drop_target = h(c::LIFT);
        k.drag_border = h(ACCENT);
    });
}
