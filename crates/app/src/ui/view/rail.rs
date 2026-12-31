//! The icon rail: channels, direct messages (with the unread badge), daily Wordle & Krillion
//! buttons, and settings. `.rail` and `.rail-btn` in the old stylesheet; the clicks are the
//! old `#nav-*` handler.

use super::super::commands;
use super::super::icons::Icon;
use super::super::state::{KrillionState, WordleState};
use super::super::theme;
use super::format;
use super::widgets::{badge, focus_ring, selectable, tooltip};
use super::{AppSnapshot, Dialog, View};
use gpui_kit::{
    div, prelude::FluentBuilder, px, AnyElement, App, ClickEvent, Context, Div, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
};

fn wordle_tooltip(w: &WordleState) -> String {
    let Some(board) = &w.board else {
        return "Wordle \u{00b7} Fetch today's puzzle".into();
    };
    let head = if board.number > 0 {
        format!("Wordle {}", format::fmt_thousands(board.number))
    } else {
        "Wordle".into()
    };
    let tries = w.tries.max(crate::wordle::POGINGEN);
    if board.done {
        if board.won {
            format!("{head} \u{00b7} {}/{tries}", board.rows.len())
        } else {
            format!("{head} \u{00b7} Failed")
        }
    } else if board.rows.is_empty() {
        format!("{head} \u{00b7} Play today's puzzle")
    } else {
        format!("{head} \u{00b7} Continue ({}/{tries})", board.rows.len())
    }
}

fn krillion_tooltip(k: &KrillionState) -> String {
    let Some(board) = &k.board else {
        return "Krillion \u{00b7} Fetch today's dive".into();
    };
    let head = if board.number > 0 {
        format!("Krillion #{}", format::fmt_thousands(board.number))
    } else {
        "Krillion".into()
    };
    let max_score = k.max_score.max(crate::krillion::MAX_SCORE);
    if board.finished {
        format!("{head} \u{00b7} {}/{max_score}", board.total_score)
    } else if board.phase == "intro" {
        format!("{head} \u{00b7} Play today's dive")
    } else {
        format!(
            "{head} \u{00b7} Continue ({}/{})",
            board.results.len(),
            board.total_rounds
        )
    }
}

/// The buttons of the two daily games, drawn by `btn` (id, icon, open now, tooltip, still to
/// play today).
pub(super) fn games(
    snap: &AppSnapshot,
    btn: impl Fn(&'static str, Icon, bool, String, bool) -> Stateful<Div>,
) -> [Stateful<Div>; 2] {
    let app = &snap.app;
    [
        btn(
            "nav-wordle",
            Icon::Tiles,
            snap.v.dialog == Some(Dialog::Wordle),
            wordle_tooltip(&snap.s.wordle),
            snap.s.wordle.board.as_ref().is_some_and(|b| !b.done),
        )
        .on_click(app.listener(|app, _: &ClickEvent, window, cx| {
            if app.state().wordle.board.is_none() {
                commands::wordle_fetch(app.ui());
            }
            app.open_dialog(Dialog::Wordle, window, cx);
        })),
        btn(
            "nav-krillion",
            Icon::Dive,
            snap.v.dialog == Some(Dialog::Krillion),
            krillion_tooltip(&snap.s.krillion),
            snap.s.krillion.board.as_ref().is_some_and(|b| !b.finished),
        )
        .on_click(app.listener(|app, _: &ClickEvent, window, cx| {
            if app.state().krillion.board.is_none() {
                commands::krillion_fetch(app.ui());
            }
            app.open_dialog(Dialog::Krillion, window, cx);
        })),
    ]
}

pub fn render(snap: &AppSnapshot, _window: &mut Window, _cx: &mut App) -> AnyElement {
    let view = snap.v.view;
    let unread = snap.total_dm_unread();
    let app = &snap.app;
    let game_open = matches!(snap.v.dialog, Some(Dialog::Wordle | Dialog::Krillion));

    div()
        .w(theme::RAIL_W)
        .flex_none()
        .h_full()
        .flex()
        .flex_col()
        .items_center()
        .py(px(12.))
        .gap(px(8.))
        .bg(theme::BG_SIDEBAR)
        .border_r_1()
        .border_color(theme::BORDER)
        .child(
            rail_btn(
                "nav-channels",
                Icon::Hash,
                view == View::Channels && !game_open,
                "Channels",
                0,
                false,
            )
            .on_click(
                app.listener(|app, _: &ClickEvent, window, cx| app.show_channels(window, cx)),
            ),
        )
        .child(
            rail_btn(
                "nav-dms",
                Icon::At,
                view == View::Dms && !game_open,
                "Direct messages",
                unread,
                false,
            )
            .on_click(app.listener(|app, _: &ClickEvent, window, cx| app.show_dms(window, cx))),
        )
        .child(div().w(px(24.)).h(px(1.)).my(px(4.)).bg(theme::BORDER))
        .children(games(snap, |id, icon, open, tip, ready| {
            rail_btn(id, icon, open, tip, 0, ready)
        }))
        .child(div().flex_1())
        .child(div().w(px(24.)).h(px(1.)).my(px(4.)).bg(theme::BORDER))
        .child(
            rail_btn(
                "nav-settings",
                Icon::Gear,
                view == View::Settings && !game_open,
                "Settings",
                0,
                false,
            )
            .on_click(
                app.listener(|app, _: &ClickEvent, _, cx: &mut Context<_>| app.show_settings(cx)),
            ),
        )
        .into_any_element()
}

/// A 40×40 rail button: muted glyph, hover lifts it, current is the selected look. The
/// unread count is a badge on its top-right corner; `dot` draws a subtle accent pip for a
/// daily game ready to play.
fn rail_btn(
    id: &'static str,
    icon: Icon,
    current: bool,
    title: impl Into<SharedString>,
    unread: usize,
    dot: bool,
) -> Stateful<Div> {
    selectable(
        div()
            .id(id)
            .tab_index(0)
            .focus_visible(|s| s.shadow(focus_ring()))
            .relative()
            .flex_none()
            .size(px(40.))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .text_color(theme::TEXT_MUTED)
            .tooltip(tooltip(title.into())),
        current,
    )
    .when(!current, |d| {
        d.hover(|s| s.bg(theme::BG_HOVER).text_color(theme::TEXT_STRONG))
    })
    .child(icon.size(18.))
    .when(unread > 0, |d| {
        d.child(badge(unread, false).absolute().top(px(-4.)).right(px(-6.)))
    })
    .when(unread == 0 && dot && !current, |d| {
        d.child(
            div()
                .absolute()
                .top(px(6.))
                .right(px(6.))
                .size(px(6.))
                .rounded_full()
                .bg(theme::ACCENT),
        )
    })
}
