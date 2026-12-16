//! The daily Krillion dive: the card in `#general` (`render_card`, called by the timeline
//! for `TimelineItem::Krillion`) and the inside of the Krillion dialog (`render_panel`:
//! intro, 3-second preview, 25-second timed answer round, tier reveal, dive summary, and
//! standings).
//!
//! Mirrors `view::wordle` in layout, card structure, spoiler hiding, and Design B "black
//! chrome" styling. Future prompts stay in the engine until their round begins; the
//! countdown bar ticks locally via [`KrillionClock`] so the engine never emits per-tick
//! state snapshots while a round is running.

use super::super::commands;
use super::super::icons::Icon;
use super::super::state::{
    KrillionBoard, KrillionRound, KrillionScore, KrillionState, TimelineItem,
};
use super::super::theme::{self, c};
use super::format;
use super::widgets::{section_label, Btn, BtnKind};
use super::{AppHandle, AppSnapshot, Dialog};
use crate::krillion::{self, Tier};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    div, prelude::FluentBuilder, px, relative, AnyElement, App, AppContext, ClickEvent, Context,
    Div, Entity, Focusable, FontWeight, HighlightStyle, InteractiveElement, IntoElement,
    KeyDownEvent, ParentElement, Render, Rgba, SharedString, Styled, StyledText, Subscription,
    Task, Window,
};
use std::time::Duration;

const CLOCK_STEP_MS: u64 = 100;

// ------------------------------------------------------------------ tier visuals

fn tier_colour(code: u8) -> Rgba {
    match Tier::van_code(code) {
        Tier::Miss => theme::KRL_MISS,
        Tier::Plankton => theme::KRL_PLANKTON,
        Tier::TooClever => theme::KRL_TOO_CLEVER,
        Tier::Schooler => theme::KRL_SCHOOLER,
        Tier::Rare => theme::KRL_RARE,
        Tier::DeepCut => theme::KRL_DEEP_CUT,
        Tier::Krillion => theme::KRL_KRILLION,
    }
}

/// Text colour on a filled tier chip.
fn on_tier(code: u8) -> Rgba {
    match Tier::van_code(code) {
        Tier::Miss => theme::TEXT_MUTED,
        Tier::Plankton => theme::TEXT_STRONG,
        _ => c::VOID,
    }
}

fn depth_str(score: u16) -> String {
    format!(
        "{} m",
        format::fmt_thousands(u32::from(score) * krillion::METER_PER_PUNT)
    )
}

// ------------------------------------------------------------------ keys (non-input phases)

/// Physical Enter on the intro or feedback screen advances the dive; when answering,
/// `InputEvent::PressEnter` on the text field handles submission instead.
pub fn handle_key_down(
    app: &mut super::AppView,
    ev: &KeyDownEvent,
    cx: &mut Context<super::AppView>,
) {
    let m = &ev.keystroke.modifiers;
    if m.control || m.alt || m.platform || m.shift {
        return;
    }
    if ev.keystroke.key.as_str() != "enter" {
        return;
    }
    let Some(board) = &app.state().krillion.board else {
        return;
    };
    let ui = app.ui().clone();
    match board.phase.as_str() {
        "intro" => {
            cx.stop_propagation();
            commands::krillion_start(&ui);
        }
        "feedback" => {
            cx.stop_propagation();
            commands::krillion_next(&ui);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ the chat card

/// `Krillion #154`, or bare `Krillion` for a day this machine did not fetch.
fn card_title(number: Option<u32>) -> String {
    match number {
        Some(n) if n > 0 => format!("Krillion #{}", format::fmt_thousands(n)),
        _ => "Krillion".into(),
    }
}

/// `415/700 · 1:42`, or `415/700` when the peer sent no duration.
fn result_line(r: &KrillionScore, max_score: u16) -> String {
    let score = format!("{}/{}", r.score, max_score);
    match r.seconds {
        Some(sec) => format!("{score} \u{00b7} {}", format::fmt_clock(sec)),
        None => score,
    }
}

/// The shared tier squares: one square per round, coloured by rarity tier.
fn pips(pattern: &str) -> Option<Div> {
    let cells: Vec<u8> = pattern
        .bytes()
        .filter(|b| matches!(b, b'0'..=b'6'))
        .map(|b| b - b'0')
        .collect();
    if cells.is_empty() {
        return None;
    }
    Some(
        div()
            .mt(px(9.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(3.))
            .children(
                cells
                    .into_iter()
                    .map(|code| div().size(px(9.)).rounded(px(2.)).bg(tier_colour(code))),
            ),
    )
}

/// The card's one button. Every action except "waiting" opens the Krillion dialog.
fn card_button(snap: &AppSnapshot, day: u32, action: &str, progress: u8, total: u8) -> Btn {
    let open = snap
        .app
        .listener(|app, _: &ClickEvent, window, cx| app.open_dialog(Dialog::Krillion, window, cx));
    let btn = |label: String, icon: Icon, kind: BtnKind| {
        Btn::new(("krl-btn", day), label).icon(icon).kind(kind)
    };
    match action {
        "play" => btn("Play today's dive".into(), Icon::Play, BtnKind::Primary).on_click(open),
        "continue" => btn(
            format!("Continue \u{00b7} {progress}/{total}"),
            Icon::Play,
            BtnKind::Primary,
        )
        .on_click(open),
        "done" => btn("Show results".into(), Icon::Dive, BtnKind::Ghost).on_click(open),
        "waiting" => btn(
            "Today's dive has not arrived yet".into(),
            Icon::Dive,
            BtnKind::Plain,
        )
        .disabled(true),
        _ => btn("Standings".into(), Icon::Dive, BtnKind::Ghost).on_click(open),
    }
}

/// The Krillion-of-the-day card in `#general`, mirroring `wordle::render_card`.
pub fn render_card(
    snap: &AppSnapshot,
    item: &TimelineItem,
    _window: &mut Window,
    _cx: &mut App,
) -> AnyElement {
    let TimelineItem::Krillion {
        day,
        at,
        number,
        action,
        progress,
        total,
        results,
    } = item
    else {
        return div().into_any_element();
    };
    let day = *day;
    let max_score = snap.s.krillion.max_score.max(krillion::MAX_SCORE);
    let past = action == "past";
    let spoilers = past || action == "done";

    let scores = (!results.is_empty()).then(|| {
        div().flex().gap(px(6.)).children(results.iter().map(|r| {
            let won = r.won;
            div()
                .flex_1()
                .min_w_0()
                .p(px(6.))
                .rounded(theme::RADIUS_FIELD)
                .border_1()
                .border_color(if won { theme::ONLINE } else { theme::BORDER })
                .when(won, |d| d.bg(theme::BG_SELECTED))
                .text_color(if won { theme::TEXT_STRONG } else { theme::TEXT })
                .flex()
                .flex_col()
                .items_center()
                .text_size(px(11.5))
                .child(div().w_full().text_center().truncate().child(if r.mine {
                    "You".to_string()
                } else {
                    r.name.clone()
                }))
                .child(
                    div()
                        .mt(px(1.))
                        .font_family(theme::MONO_FONT)
                        .text_color(theme::TEXT_MUTED)
                        .child(result_line(r, max_score)),
                )
                .when_some(spoilers.then(|| pips(&r.pattern)).flatten(), |d, row| {
                    d.child(row)
                })
        }))
    });

    let note: Option<String> = if results.is_empty() {
        Some(
            if past {
                "Nobody played this one."
            } else {
                "Nobody has played yet today."
            }
            .into(),
        )
    } else if !spoilers {
        Some("The dive chart appears once you have finished your own dive.".into())
    } else {
        None
    };

    let head = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(14.))
        .py(px(8.))
        .border_b_1()
        .border_color(theme::BORDER)
        .child(div().text_color(theme::ACCENT).child(Icon::Dive.size(14.)))
        .child(
            div()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme::TEXT_STRONG)
                .child(card_title(*number)),
        )
        .child(
            div()
                .ml_auto()
                .font_family(theme::MONO_FONT)
                .text_size(theme::LABEL_TEXT)
                .text_color(theme::TEXT_MUTED)
                .child(format::fmt_day(*at)),
        );

    let body = div()
        .p(px(12.))
        .flex()
        .flex_col()
        .when(!past, |d| {
            d.child(card_button(snap, day, action, *progress, *total).full_width())
        })
        .when_some(scores, |d, scores| {
            d.child(scores.when(!past, |s| s.mt(px(10.))))
        })
        .when_some(note, |d, note| {
            d.child(
                div()
                    .mt(px(8.))
                    .text_size(px(11.5))
                    .text_color(theme::TEXT_MUTED)
                    .line_height(relative(1.45))
                    .child(note),
            )
        })
        .when(past, |d| {
            d.child(
                div()
                    .mt(px(8.))
                    .flex()
                    .child(card_button(snap, day, action, *progress, *total)),
            )
        });

    div()
        .id(("krl-card", day))
        .mt(px(6.))
        .mb(px(2.))
        .max_w(px(440.))
        .rounded(theme::RADIUS_CARD)
        .overflow_hidden()
        .border_1()
        .border_color(theme::BORDER)
        .child(head)
        .child(body)
        .into_any_element()
}

// ------------------------------------------------------------------ the dialog

pub fn dialog_title(k: &KrillionState) -> String {
    match &k.board {
        Some(board) if board.number > 0 => {
            format!("Krillion #{}", format::fmt_thousands(board.number))
        }
        _ => "Krillion".into(),
    }
}

/// Persistent input state while the Krillion dialog is open, mirroring `PromptField`.
struct KrillionField {
    input: Entity<InputState>,
    last_answering: Option<(u32, usize)>,
    last_correction_seq: u64,
    last_error_seq: u64,
    _enter: Subscription,
}

/// Small ticking view for the 3-second preview countdown and the 25-second answer fuse bar.
/// Mirrors `TypingDots` in `composer.rs`: ticks only while open on a timed phase and fires
/// final-second auto-submit/timeout once per round.
struct KrillionClock {
    app: AppHandle,
    input: Entity<InputState>,
    timed_out_for: Option<(u32, usize)>,
    ticker: Option<Task<()>>,
}

impl KrillionClock {
    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.ticker = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(CLOCK_STEP_MS))
                .await;
            let active = this.update(cx, |clock, cx| {
                let Some(snap) = clock.app.snapshot(cx) else {
                    clock.ticker = None;
                    return false;
                };
                if snap.v.dialog != Some(Dialog::Krillion) {
                    clock.ticker = None;
                    return false;
                }
                let k = &snap.s.krillion;
                let Some(board) = &k.board else {
                    clock.ticker = None;
                    return false;
                };
                let timed = matches!(board.phase.as_str(), "preview" | "answering");
                if !timed {
                    clock.ticker = None;
                    return false;
                }
                if board.phase == "answering" {
                    if let Some(ends_at) = board.phase_ends_at {
                        let key = (k.day, board.round);
                        if format::now_ms() >= ends_at
                            && !k.submitting
                            && clock.timed_out_for != Some(key)
                        {
                            clock.timed_out_for = Some(key);
                            let draft = clock.input.read(cx).value().trim().to_string();
                            if draft.is_empty() {
                                commands::krillion_timeout(&snap.ui);
                            } else {
                                commands::krillion_submit(&snap.ui, &draft, true);
                            }
                        }
                    }
                }
                cx.notify();
                true
            });
            if !matches!(active, Ok(true)) {
                return;
            }
        }));
    }
}

impl Render for KrillionClock {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snap) = self.app.snapshot(cx) else {
            return div().into_any_element();
        };
        let Some(board) = &snap.s.krillion.board else {
            return div().into_any_element();
        };
        let now = format::now_ms();
        match board.phase.as_str() {
            "preview" => {
                let rem_ms = board
                    .phase_ends_at
                    .map_or(krillion::PREVIEW_MS, |e| (e - now).max(0));
                let secs = ((rem_ms + 999) / 1000).max(1);
                div()
                    .mt(px(14.))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(theme::RADIUS_FIELD)
                    .bg(theme::BG_WELL)
                    .border_1()
                    .border_color(theme::BORDER)
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap(px(6.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(12.))
                    .text_color(theme::TEXT_MUTED)
                    .child("Clock starts in")
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme::TEXT_STRONG)
                            .child(format!("{secs}s")),
                    )
                    .into_any_element()
            }
            "answering" => {
                let total = krillion::ANTWOORD_MS as f32;
                let rem_ms = board
                    .phase_ends_at
                    .map_or(krillion::ANTWOORD_MS, |e| (e - now).max(0));
                let frac = (rem_ms as f32 / total).clamp(0.0, 1.0);
                let secs = (rem_ms + 999) / 1000;
                let hot = rem_ms <= 5_000;
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .font_family(theme::MONO_FONT)
                            .text_size(px(11.5))
                            .child(div().text_color(theme::TEXT_MUTED).child(format!(
                                "PROMPT {} OF {}",
                                board.round + 1,
                                board.total_rounds
                            )))
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if hot {
                                        theme::DANGER_TEXT
                                    } else {
                                        theme::TEXT_STRONG
                                    })
                                    .child(format!("{secs}s")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(4.))
                            .rounded_full()
                            .bg(theme::BG_HOVER)
                            .overflow_hidden()
                            .child(div().h_full().w(relative(frac)).bg(if hot {
                                theme::DANGER
                            } else {
                                theme::ACCENT
                            })),
                    )
                    .into_any_element()
            }
            _ => div().into_any_element(),
        }
    }
}

fn line(text: String, bold: Option<std::ops::Range<usize>>, error: bool) -> Div {
    let styled = StyledText::new(text).with_highlights(bold.map(|range| {
        (
            range,
            HighlightStyle {
                color: Some(theme::TEXT_STRONG.into()),
                ..Default::default()
            },
        )
    }));
    div()
        .mt(px(10.))
        .min_h(px(18.))
        .text_size(px(12.5))
        .text_center()
        .text_color(if error {
            theme::DANGER_TEXT
        } else {
            theme::TEXT_MUTED
        })
        .child(styled)
}

/// Top strip during an active dive: 7 round pips on the left, running total on the right.
fn progress_bar(board: &KrillionBoard) -> Div {
    let active = if board.phase == "done" {
        None
    } else {
        Some(board.round)
    };
    div()
        .mb(px(14.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(10.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(5.))
                .children((0..board.total_rounds).map(|i| {
                    let result = board.results.get(i);
                    let current = active == Some(i) && result.is_none();
                    let d = div().size(px(12.)).rounded(px(3.)).border_1();
                    match result {
                        Some(r) => d.bg(tier_colour(r.tier)).border_color(tier_colour(r.tier)),
                        None if current => d.bg(c::VOID).border_color(theme::ACCENT),
                        None => d.bg(c::VOID).border_color(theme::BORDER),
                    }
                })),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .text_color(theme::TEXT_MUTED)
                .child(format!(
                    "{} pts \u{00b7} {}",
                    board.total_score,
                    depth_str(board.total_score)
                )),
        )
}

fn intro_view(snap: &AppSnapshot, board: &KrillionBoard) -> Div {
    let tiers = [
        Tier::Plankton,
        Tier::TooClever,
        Tier::Schooler,
        Tier::Rare,
        Tier::DeepCut,
        Tier::Krillion,
    ];
    let rules = [
        "7 prompts a day, the same for everyone.",
        "25 seconds per prompt to name one valid answer.",
        "Obvious picks float near the surface; rarer answers sink deeper and score more.",
        "One dive per day. Scores sync automatically to the chat when you finish.",
    ];
    div()
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .p(px(12.))
                .rounded(theme::RADIUS_FIELD)
                .bg(theme::BG_WELL)
                .border_1()
                .border_color(theme::BORDER)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(section_label("How to play"))
                .children(rules.into_iter().map(|r| {
                    div()
                        .text_size(px(12.5))
                        .text_color(theme::TEXT)
                        .line_height(relative(1.45))
                        .child(format!("\u{2022} {r}"))
                }))
                .child(div().mt(px(6.)).flex().flex_wrap().gap(px(6.)).children(
                    tiers.into_iter().map(|t| {
                        let code = t as u8;
                        div()
                            .px(px(7.))
                            .py(px(3.))
                            .rounded(theme::RADIUS_CONTROL)
                            .border_1()
                            .border_color(tier_colour(code))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.5))
                            .text_color(tier_colour(code))
                            .child(format!("{} {}", t.naam(), t.standaard_score()))
                    }),
                )),
        )
        .child(
            Btn::new(
                "krl-start",
                format!("Begin dive ({} prompts)", board.total_rounds),
            )
            .icon(Icon::Play)
            .kind(BtnKind::Primary)
            .full_width()
            .on_click(snap.app.listener(|app, _: &ClickEvent, _, _| {
                commands::krillion_start(app.ui());
            })),
        )
}

fn prompt_box(text: &str) -> Div {
    div()
        .mt(px(10.))
        .p(px(14.))
        .rounded(theme::RADIUS_FIELD)
        .bg(theme::BG_WELL)
        .border_1()
        .border_color(theme::BORDER)
        .text_size(px(15.5))
        .font_weight(FontWeight::MEDIUM)
        .text_color(theme::TEXT_STRONG)
        .line_height(relative(1.45))
        .child(text.to_string())
}

fn preview_view(board: &KrillionBoard, clock: Entity<KrillionClock>) -> Div {
    let prompt = board.current_prompt.as_deref().unwrap_or("");
    div()
        .flex()
        .flex_col()
        .child(progress_bar(board))
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .text_color(theme::TEXT_MUTED)
                .child(format!(
                    "PROMPT {} OF {}",
                    board.round + 1,
                    board.total_rounds
                )),
        )
        .child(prompt_box(prompt))
        .child(clock)
}

fn answering_view(
    snap: &AppSnapshot,
    k: &KrillionState,
    board: &KrillionBoard,
    input: &Entity<InputState>,
    clock: Entity<KrillionClock>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let prompt = board.current_prompt.as_deref().unwrap_or("");
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let submit_input = input.clone();
    let app = snap.app.clone();
    let submitting = k.submitting;

    let well = div()
        .flex_1()
        .min_w_0()
        .h(px(38.))
        .flex()
        .items_center()
        .px(px(10.))
        .rounded(theme::RADIUS_CONTROL)
        .border_1()
        .border_color(if focused {
            theme::ACCENT
        } else {
            theme::BORDER
        })
        .bg(c::VOID)
        .child(
            Input::new(input)
                .appearance(false)
                .text_size(px(14.))
                .text_color(theme::TEXT)
                .px_0()
                .py_0(),
        );

    let submit_btn = Btn::new(
        "krl-submit",
        if submitting {
            "Checking\u{2026}"
        } else {
            "Dive"
        },
    )
    .kind(BtnKind::Primary)
    .disabled(submitting)
    .on_click(move |_, _, cx| {
        let value = submit_input.read(cx).value().trim().to_string();
        if value.is_empty() {
            return;
        }
        if let Some(snap) = app.snapshot(cx) {
            if !snap.s.krillion.submitting {
                commands::krillion_submit(&snap.ui, &value, false);
            }
        }
    });

    div()
        .flex()
        .flex_col()
        .child(progress_bar(board))
        .child(clock)
        .child(prompt_box(prompt))
        .child(
            div()
                .mt(px(12.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(well)
                .child(submit_btn),
        )
        .when_some(k.correction.as_ref(), |d, corr| {
            let text = format!("Did you mean \"{corr}\"? Press Enter to confirm, or edit.");
            let start = text.find(corr.as_str()).map(|i| i..i + corr.len());
            d.child(line(text, start, false))
        })
        .when_some(k.error.as_ref(), |d, err| {
            d.child(line(err.clone(), None, true))
        })
}

fn feedback_view(snap: &AppSnapshot, board: &KrillionBoard) -> Div {
    let Some(last) = board.results.last() else {
        return div();
    };
    let tier = Tier::van_code(last.tier);
    let col = tier_colour(last.tier);
    let last_round = board.round + 1 >= board.total_rounds;
    let shown_answer = last
        .answer
        .clone()
        .or_else(|| last.raw_answer.as_ref().map(|r| format!("\"{r}\"")))
        .unwrap_or_else(|| "No answer".into());
    let sub = last
        .quip
        .clone()
        .unwrap_or_else(|| tier.omschrijving().to_string());

    div()
        .flex()
        .flex_col()
        .child(progress_bar(board))
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(11.5))
                .text_color(theme::TEXT_MUTED)
                .child(format!(
                    "PROMPT {} OF {}",
                    board.round + 1,
                    board.total_rounds
                )),
        )
        .child(
            div()
                .mt(px(4.))
                .text_size(px(13.))
                .text_color(theme::TEXT_MUTED)
                .line_height(relative(1.4))
                .child(last.prompt.clone()),
        )
        .child(
            div()
                .mt(px(12.))
                .p(px(14.))
                .rounded(theme::RADIUS_FIELD)
                .bg(theme::BG_SELECTED)
                .border_1()
                .border_color(col)
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .px(px(8.))
                                .py(px(2.))
                                .rounded(theme::RADIUS_CONTROL)
                                .bg(col)
                                .font_family(theme::MONO_FONT)
                                .text_size(px(11.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(on_tier(last.tier))
                                .child(tier.naam().to_uppercase()),
                        )
                        .child(
                            div()
                                .font_family(theme::MONO_FONT)
                                .text_size(px(13.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(col)
                                .child(format!(
                                    "+{} pts \u{00b7} +{}",
                                    last.score,
                                    depth_str(last.score)
                                )),
                        ),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(18.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(theme::TEXT_STRONG)
                        .child(shown_answer),
                )
                .child(
                    div()
                        .text_size(px(12.5))
                        .text_color(theme::TEXT_MUTED)
                        .line_height(relative(1.45))
                        .child(sub),
                ),
        )
        .child(
            div().mt(px(12.)).child(
                Btn::new(
                    "krl-next",
                    if last_round {
                        "View summary"
                    } else {
                        "Next prompt"
                    },
                )
                .icon(if last_round { Icon::Dive } else { Icon::Next })
                .kind(BtnKind::Primary)
                .full_width()
                .on_click(snap.app.listener(|app, _: &ClickEvent, _, _| {
                    commands::krillion_next(app.ui());
                })),
            ),
        )
}

fn done_round_row(i: usize, r: &KrillionRound) -> Div {
    let tier = Tier::van_code(r.tier);
    let col = tier_colour(r.tier);
    let answer = r
        .answer
        .clone()
        .or_else(|| r.raw_answer.as_ref().map(|s| format!("\"{s}\"")))
        .unwrap_or_else(|| "\u{2014}".into());
    div()
        .py(px(7.))
        .when(i > 0, |d| d.border_t_1().border_color(theme::BORDER))
        .flex()
        .items_start()
        .gap(px(8.))
        .child(
            div()
                .mt(px(3.))
                .size(px(10.))
                .flex_none()
                .rounded(px(2.))
                .bg(col),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(theme::TEXT_MUTED)
                        .line_height(relative(1.35))
                        .child(r.prompt.clone()),
                )
                .child(
                    div()
                        .mt(px(2.))
                        .text_size(px(13.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if r.score > 0 {
                            theme::TEXT_STRONG
                        } else {
                            theme::TEXT_DIM
                        })
                        .child(answer),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .font_family(theme::MONO_FONT)
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(col)
                        .child(format!("+{}", r.score)),
                )
                .child(
                    div()
                        .text_size(px(10.))
                        .text_color(theme::TEXT_DIM)
                        .child(tier.naam()),
                ),
        )
}

fn done_view(board: &KrillionBoard, max_score: u16) -> Div {
    let (band_tier, verdict) = krillion::eindband(board.total_score);
    let band_col = tier_colour(band_tier as u8);
    let clock = board
        .seconds
        .map(|s| format!(" \u{00b7} {}", format::fmt_clock(s)))
        .unwrap_or_default();

    div()
        .flex()
        .flex_col()
        .child(
            div()
                .p(px(14.))
                .rounded(theme::RADIUS_FIELD)
                .bg(theme::BG_WELL)
                .border_1()
                .border_color(theme::BORDER)
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.))
                .child(
                    div()
                        .font_family(theme::DISPLAY_FONT)
                        .text_size(px(30.))
                        .line_height(px(32.))
                        .text_color(theme::TEXT_STRONG)
                        .child(format!("{} / {}", board.total_score, max_score)),
                )
                .child(
                    div()
                        .font_family(theme::MONO_FONT)
                        .text_size(px(12.))
                        .text_color(theme::TEXT_MUTED)
                        .child(format!("{}{clock}", depth_str(board.total_score))),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_size(px(12.5))
                        .text_center()
                        .text_color(band_col)
                        .child(verdict),
                )
                .child(
                    div().mt(px(6.)).flex().gap(px(4.)).children(
                        board
                            .results
                            .iter()
                            .map(|r| div().size(px(10.)).rounded(px(2.)).bg(tier_colour(r.tier))),
                    ),
                ),
        )
        .child(
            div()
                .mt(px(12.))
                .px(px(10.))
                .py(px(4.))
                .rounded(theme::RADIUS_FIELD)
                .border_1()
                .border_color(theme::BORDER)
                .children(
                    board
                        .results
                        .iter()
                        .enumerate()
                        .map(|(i, r)| done_round_row(i, r)),
                ),
        )
}

fn standings(k: &KrillionState) -> Div {
    let wrap = div()
        .mt(px(16.))
        .pt(px(10.))
        .border_t_1()
        .border_color(theme::BORDER)
        .child(section_label("Standings").mb(px(6.)));
    if k.standings.is_empty() {
        return wrap.child(
            div()
                .my(px(12.))
                .text_size(px(12.))
                .text_color(theme::TEXT_MUTED)
                .line_height(relative(1.5))
                .child(
                    "Nobody has finished a dive yet. A day is worth one point to whoever scores the highest, and on a tie to whoever was quickest.",
                ),
        );
    }
    let row = |name: String, pts: String, played: String, avg: String, best: String| {
        div()
            .flex()
            .items_center()
            .gap(px(10.))
            .px(px(6.))
            .py(px(4.))
            .child(div().flex_1().min_w_0().child(name))
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .min_w(px(28.))
                    .flex()
                    .justify_end()
                    .child(pts),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .min_w(px(44.))
                    .flex()
                    .justify_end()
                    .text_color(theme::TEXT_MUTED)
                    .child(played),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .min_w(px(36.))
                    .flex()
                    .justify_end()
                    .text_color(theme::TEXT_MUTED)
                    .child(avg),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .min_w(px(36.))
                    .flex()
                    .justify_end()
                    .text_color(theme::TEXT_MUTED)
                    .child(best),
            )
    };
    wrap.child(
        row(
            "NAME".into(),
            "PTS".into(),
            "PLAYED".into(),
            "AVG".into(),
            "BEST".into(),
        )
        .font_family(theme::MONO_FONT)
        .text_size(px(10.5))
        .text_color(theme::TEXT_MUTED),
    )
    .children(k.standings.iter().map(|st| {
        row(
            if st.mine {
                "You".into()
            } else {
                st.name.clone()
            },
            st.points.to_string(),
            st.played.to_string(),
            st.avg_score.to_string(),
            st.best_score.to_string(),
        )
        .text_size(px(12.))
        .when(st.mine, |d| d.bg(theme::BG_HOVER))
    }))
}

/// The scrolling middle of the Krillion dialog.
pub fn render_panel(snap: &AppSnapshot, window: &mut Window, cx: &mut App) -> AnyElement {
    let k = &snap.s.krillion;
    let max_score = k.max_score.max(krillion::MAX_SCORE);

    let Some(board) = &k.board else {
        let mut lines = Vec::new();
        if let Some(e) = &k.error {
            lines.push(line(e.clone(), None, true));
        }
        let text = "Today's dive could not be fetched yet. It is tried again every quarter of an hour; without it there is nothing to play. + beside the message box tries now and puts the card in the chat for everyone.";
        let plus = text.find("+ beside").map(|i| i..i + 1);
        lines.push(line(text.into(), plus, false));
        return div()
            .flex()
            .flex_col()
            .children(lines)
            .child(standings(k))
            .into_any_element();
    };

    let field = window.use_keyed_state(
        SharedString::from("krillion-field"),
        cx,
        |window, cx: &mut Context<KrillionField>| {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Type one answer\u{2026}"));
            let app = snap.app.clone();
            let enter = cx.subscribe_in(&input, window, move |_, input, ev: &InputEvent, _, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    let value = input.read(cx).value().trim().to_string();
                    if value.is_empty() {
                        return;
                    }
                    if let Some(snap) = app.snapshot(cx) {
                        if !snap.s.krillion.submitting {
                            commands::krillion_submit(&snap.ui, &value, false);
                        }
                    }
                }
            });
            KrillionField {
                input,
                last_answering: None,
                last_correction_seq: 0,
                last_error_seq: 0,
                _enter: enter,
            }
        },
    );

    let input = field.read(cx).input.clone();

    // Synchronize the input box when entering a new answering round, receiving a spelling
    // correction, or getting a rejection back from krillion.io.
    let mut deferred_text: Option<String> = None;
    let mut deferred_focus = false;
    field.update(cx, |f, _| {
        if board.phase == "answering" {
            let key = (k.day, board.round);
            if f.last_answering != Some(key) {
                f.last_answering = Some(key);
                f.last_correction_seq = k.correction_seq;
                f.last_error_seq = k.error_seq;
                deferred_text = Some(String::new());
                deferred_focus = true;
            } else {
                if k.correction_seq != f.last_correction_seq {
                    f.last_correction_seq = k.correction_seq;
                    if let Some(corr) = &k.correction {
                        deferred_text = Some(corr.clone());
                        deferred_focus = true;
                    }
                }
                if k.error_seq != f.last_error_seq {
                    f.last_error_seq = k.error_seq;
                    if k.clear_input {
                        deferred_text = Some(String::new());
                    }
                    deferred_focus = true;
                }
            }
        } else {
            f.last_answering = None;
        }
    });
    if deferred_text.is_some() || deferred_focus {
        let target = input.clone();
        window.defer(cx, move |window, cx| {
            target.update(cx, |s, cx| {
                if let Some(text) = deferred_text {
                    s.set_value(text, window, cx);
                }
                if deferred_focus {
                    s.focus(window, cx);
                }
            });
        });
    }

    let clock = window.use_keyed_state(SharedString::from("krillion-clock"), cx, |_, _| {
        KrillionClock {
            app: snap.app.clone(),
            input: input.clone(),
            timed_out_for: None,
            ticker: None,
        }
    });
    if matches!(board.phase.as_str(), "preview" | "answering") {
        clock.update(cx, |c, cx| c.keep_ticking(cx));
    }

    let body = match board.phase.as_str() {
        "intro" => intro_view(snap, board),
        "preview" => preview_view(board, clock),
        "answering" => answering_view(snap, k, board, &input, clock, window, cx),
        "feedback" => feedback_view(snap, board),
        _ => done_view(board, max_score),
    };

    let show_standings = matches!(board.phase.as_str(), "intro" | "done");
    div()
        .flex()
        .flex_col()
        .child(body)
        .when(show_standings, |d| d.child(standings(k)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn card_title_and_result_line_format_cleanly() {
        assert_eq!(card_title(Some(154)), "Krillion #154");
        assert_eq!(card_title(Some(1234)), "Krillion #1,234");
        assert_eq!(card_title(Some(0)), "Krillion");
        assert_eq!(card_title(None), "Krillion");

        let s = KrillionScore {
            peer: "p".into(),
            name: "Alice".into(),
            avatar: 1,
            mine: true,
            score: 415,
            pattern: "1345620".into(),
            seconds: Some(102),
            won: true,
        };
        assert_eq!(result_line(&s, 700), "415/700 \u{00b7} 1:42");
        let no_time = KrillionScore { seconds: None, ..s };
        assert_eq!(result_line(&no_time, 700), "415/700");
    }
}
