//! The daily Krillion dive dialog (`render_panel`: adjustable volume slider, 60 fps deep-sea
//! sonar & plunge stage with animated diving krill, parallax sea-life, labeled depth gates,
//! slower suspenseful plunges, animated 7-round ocean depth profile chart, today's dives,
//! and all-time standings).
//!
//! Mirrors `view::wordle` in spoiler hiding and Design B "black chrome" palette (`theme::c`
//! only, with translucent `Hsla` glows). Future prompts stay in the engine until their round
//! begins; the animation loop ticks only while `Dialog::Krillion` is open and stops itself
//! as soon as the dialog closes.

use super::super::commands;
use super::super::icons::Icon;
use super::super::state::{KrillionBoard, KrillionRound, KrillionScore, KrillionState};
use super::super::theme::{self, c};
use super::format;
use super::widgets::{section_label, tooltip, Btn, BtnKind};
use super::{AppHandle, AppSnapshot, Dialog};
use crate::krillion::{self, Tier};
use crate::krillion_sfx::{self, KrillionSfx};
use gpui_kit::base::slider::{
    Slider as BaseSlider, SliderEvent, SliderIndicator, SliderState, SliderThumb, SliderTrack,
};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::{
    canvas, div, point, prelude::FluentBuilder, px, relative, size, AnyElement, App, AppContext,
    BorderStyle, Bounds, ClickEvent, Context, Corners, Div, Edges, Entity, Focusable, FontWeight,
    HighlightStyle, Hsla, InteractiveElement, IntoElement, KeyDownEvent, PaintQuad, ParentElement,
    Pixels, Render, SharedString, StatefulInteractiveElement, Styled, StyledText, Subscription,
    Task, Window,
};
use std::cell::Cell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const FRAME_MS: u64 = 16;
const STAGE_HEIGHT: f32 = 240.0;

/// Guard against an accidental double-Enter skipping the plunge reveal before it lands.
static PLUNGE_READY: AtomicBool = AtomicBool::new(true);

// ------------------------------------------------------------------ tier visuals & depths

fn tier_colour(code: u8) -> theme::Tint {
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
fn on_tier(code: u8) -> theme::Tint {
    match Tier::van_code(code) {
        Tier::Miss => theme::TEXT_MUTED,
        Tier::Plankton => theme::TEXT_STRONG,
        _ => c::VOID,
    }
}

/// Normalized ocean depth (`0.0` surface .. `1.0` trench floor) for each tier.
fn tier_depth(tier: Tier) -> f32 {
    match tier {
        Tier::Miss => 0.14,
        Tier::Plankton => 0.20,
        Tier::TooClever => 0.30,
        Tier::Schooler => 0.46,
        Tier::Rare => 0.64,
        Tier::DeepCut => 0.80,
        Tier::Krillion => 0.92,
    }
}

fn plunge_duration(tier: Tier) -> f32 {
    krillion_sfx::plunge_duration_ms(tier) as f32 / 1000.0
}

/// The six labeled depth gates drawn across the ocean shaft.
const DEPTH_LINES: [(Tier, &str, f32); 6] = [
    (Tier::Plankton, "PLANKTON", 0.20),
    (Tier::TooClever, "TOO CLEVER", 0.30),
    (Tier::Schooler, "SCHOOLER", 0.46),
    (Tier::Rare, "RARE", 0.64),
    (Tier::DeepCut, "DEEP CUT", 0.80),
    (Tier::Krillion, "KRILLION", 0.92),
];

fn depth_str(score: u16) -> String {
    format!(
        "{} m",
        format::fmt_thousands(u32::from(score) * krillion::METER_PER_PUNT)
    )
}

fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

fn ease_in_out_cubic(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    if t < 0.5 {
        4.0 * t * t * t
    } else {
        1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
    }
}

/// Slight dramatic tension slowdown near the end of deep plunges.
fn plunge_progress(tier: Tier, t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    match tier {
        Tier::Miss => {
            // Starts diving, stalls at 0.55, floats slightly back up.
            if t < 0.55 {
                ease_out_cubic(t / 0.55) * 1.15
            } else {
                let u = (t - 0.55) / 0.45;
                1.15 - 0.15 * ease_in_out_cubic(u)
            }
        }
        Tier::Krillion | Tier::DeepCut => {
            // Smooth acceleration through upper gates, deliberate breath-holding settle at bottom.
            0.35 * ease_in_out_cubic(t) + 0.65 * ease_out_cubic(t)
        }
        _ => ease_in_out_cubic(t),
    }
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
        "feedback" if PLUNGE_READY.load(Ordering::Relaxed) => {
            cx.stop_propagation();
            commands::krillion_next(&ui);
        }
        _ => {}
    }
}

// ------------------------------------------------------------------ shared score helpers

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
            .mt(px(7.))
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

// ------------------------------------------------------------------ 60fps animation state

#[derive(Clone, Copy)]
struct Bubble {
    x: f32,
    y: f32,
    vy: f32,
    radius: f32,
    phase: f32,
    alpha: f32,
}

#[derive(Clone, Copy)]
struct Fish {
    x: f32,
    y: f32,
    vx: f32,
    size: f32,
    phase: f32,
    color: theme::Tint,
    alpha: f32,
    /// Temporary swarm fish (Too Clever) vanish once off-screen; ambient fish wrap around.
    temporary: bool,
}

#[derive(Clone, Copy)]
struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    radius: f32,
    age: f32,
    life: f32,
    color: theme::Tint,
}

#[derive(Clone, Copy)]
struct Ring {
    x: f32,
    y: f32,
    age: f32,
    life: f32,
    max_r: f32,
    color: theme::Tint,
}

#[derive(Clone, Copy)]
struct PlungeAnim {
    tier: Tier,
    round_score: u16,
    elapsed: f32,
    duration: f32,
    landed: bool,
    from_score: u16,
    to_score: u16,
    score_elapsed: f32,
    land_age: f32,
}

/// Deterministic fast PRNG for bubbles, fish, and splash particles.
struct Rng(u32);

impl Rng {
    fn next_f32(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        ((self.0 >> 8) as f32) / 16_777_216.0
    }

    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

/// Persistent input + volume slider state while the Krillion dialog is open.
struct KrillionField {
    input: Entity<InputState>,
    volume_slider: Entity<SliderState>,
    volume_held: Rc<Cell<bool>>,
    volume_synced: u32,
    type_pulse: Arc<AtomicU64>,
    last_answering: Option<(u32, usize)>,
    last_correction_seq: u64,
    last_error_seq: u64,
    _subs: Vec<Subscription>,
}

/// Compact black-chrome volume slider, matching `members::range`.
fn volume_range(state: &Entity<SliderState>, cx: &App) -> impl IntoElement {
    let pct = state.read(cx).percentage().end.clamp(0., 1.);
    BaseSlider::new(state)
        .w(px(64.))
        .h(px(18.))
        .flex()
        .items_center()
        .child(
            SliderTrack::new(state)
                .w_full()
                .h(px(18.))
                .flex()
                .items_center()
                .cursor_pointer()
                .child(
                    SliderIndicator::new(state)
                        .relative()
                        .w_full()
                        .h(px(5.))
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .size_full()
                                .rounded_full()
                                .bg(c::LIFT)
                                .border_1()
                                .border_color(theme::BORDER),
                        )
                        .child(
                            div()
                                .absolute()
                                .top(px(1.))
                                .bottom(px(1.))
                                .left(px(1.))
                                .right(px(1.))
                                .child(
                                    div()
                                        .absolute()
                                        .top_0()
                                        .bottom_0()
                                        .left_0()
                                        .w(relative(pct))
                                        .rounded_full()
                                        .bg(theme::ACCENT),
                                )
                                .child(
                                    SliderThumb::new(state)
                                        .absolute()
                                        .top(px(-3.5))
                                        .left(relative(pct))
                                        .ml(px(-10. * pct))
                                        .size(px(10.))
                                        .rounded_full()
                                        .bg(c::WHITE),
                                ),
                        ),
                ),
        )
}

/// Self-stopping 60 fps animation + audio controller rendered at the top of the Krillion
/// dialog. Drives the 240px deep-sea sonar & plunge canvas, animated diving krill, parallax
/// sea-life, labeled depth gates, adjustable volume slider, rolling score counter, urgency
/// ticks, reject recoil, auto-submit on timeout, and choreographed round reveal.
struct KrillionStage {
    app: AppHandle,
    input: Entity<InputState>,
    volume_slider: Entity<SliderState>,
    type_pulse: Arc<AtomicU64>,
    seen_type_pulse: u64,
    last_tick: Instant,
    clock_s: f32,
    ruler_scroll: f32,
    rng: Rng,
    bubbles: Vec<Bubble>,
    fish: Vec<Fish>,
    particles: Vec<Particle>,
    rings: Vec<Ring>,
    tier_flash: [f32; 6],
    wash_color: theme::Tint,
    wash_alpha: f32,
    /// Damped horizontal shake timer on reject or heavy landing (`< 0.65s`).
    reject_age: f32,
    /// Camera vertical impact bounce on deep landings (`< 0.55s`).
    impact_age: f32,
    impact_strength: f32,
    /// Downward sonar beam pulse while waiting for `/api/submit`.
    submit_beam_age: f32,
    /// Last tracked game state for edge-triggered SFX and animations.
    initialized: bool,
    last_day: u32,
    last_phase: String,
    last_round: usize,
    last_results_len: usize,
    last_submitting: bool,
    last_error_seq: u64,
    last_correction_seq: u64,
    last_urgent_sec: Option<i64>,
    timed_out_for: Option<(u32, usize)>,
    ambient_sonar_t: f32,
    plunge: Option<PlungeAnim>,
    finale_elapsed: f32,
    ticker: Option<Task<()>>,
}

impl KrillionStage {
    fn new(
        app: AppHandle,
        input: Entity<InputState>,
        volume_slider: Entity<SliderState>,
        type_pulse: Arc<AtomicU64>,
    ) -> Self {
        let mut rng = Rng(0x7A4D_19F3);
        let bubbles = (0..28)
            .map(|_| Bubble {
                x: rng.range(0.05, 0.86),
                y: rng.range(0.06, 0.98),
                vy: rng.range(0.035, 0.105),
                radius: rng.range(1.4, 3.4),
                phase: rng.range(0.0, std::f32::consts::TAU),
                alpha: rng.range(0.12, 0.34),
            })
            .collect();
        let fish = (0..5)
            .map(|i| {
                let right = i % 2 == 0;
                Fish {
                    x: rng.range(0.1, 0.9),
                    y: rng.range(0.32, 0.78),
                    vx: if right {
                        rng.range(0.035, 0.075)
                    } else {
                        -rng.range(0.035, 0.075)
                    },
                    size: rng.range(5.5, 9.0),
                    phase: rng.range(0.0, std::f32::consts::TAU),
                    color: if i % 3 == 0 { c::SKY } else { c::CHROME_DIM },
                    alpha: rng.range(0.10, 0.22),
                    temporary: false,
                }
            })
            .collect();
        Self {
            app,
            input,
            volume_slider,
            type_pulse,
            seen_type_pulse: 0,
            last_tick: Instant::now(),
            clock_s: 0.0,
            ruler_scroll: 0.0,
            rng,
            bubbles,
            fish,
            particles: Vec::new(),
            rings: Vec::new(),
            tier_flash: [0.0; 6],
            wash_color: c::SKY,
            wash_alpha: 0.0,
            reject_age: 10.0,
            impact_age: 10.0,
            impact_strength: 0.0,
            submit_beam_age: 10.0,
            initialized: false,
            last_day: 0,
            last_phase: String::new(),
            last_round: 0,
            last_results_len: 0,
            last_submitting: false,
            last_error_seq: 0,
            last_correction_seq: 0,
            last_urgent_sec: None,
            timed_out_for: None,
            ambient_sonar_t: 0.0,
            plunge: None,
            finale_elapsed: 0.0,
            ticker: None,
        }
    }

    fn spawn_ring(&mut self, x: f32, y: f32, max_r: f32, life: f32, color: theme::Tint) {
        if self.rings.len() < 20 {
            self.rings.push(Ring {
                x,
                y,
                age: 0.0,
                life,
                max_r,
                color,
            });
        }
    }

    fn spawn_burst(&mut self, x: f32, y: f32, count: usize, speed: f32, color: theme::Tint) {
        for _ in 0..count {
            if self.particles.len() >= 180 {
                self.particles.remove(0);
            }
            let ang = self.rng.range(0.0, std::f32::consts::TAU);
            let mag = self.rng.range(0.20, 1.0) * speed;
            self.particles.push(Particle {
                x,
                y,
                vx: ang.cos() * mag * 0.55,
                vy: ang.sin() * mag - 0.10,
                radius: self.rng.range(1.6, 4.0),
                age: 0.0,
                life: self.rng.range(0.65, 1.35),
                color,
            });
        }
    }

    fn spawn_too_clever_swarm(&mut self) {
        for i in 0..9 {
            let right = i % 2 == 0;
            self.fish.push(Fish {
                x: if right {
                    -0.08 - self.rng.range(0.0, 0.25)
                } else {
                    1.08 + self.rng.range(0.0, 0.25)
                },
                y: self.rng.range(0.22, 0.42),
                vx: if right {
                    self.rng.range(0.32, 0.52)
                } else {
                    -self.rng.range(0.32, 0.52)
                },
                size: self.rng.range(7.0, 11.0),
                phase: self.rng.range(0.0, std::f32::consts::TAU),
                color: if i % 3 == 0 { c::AMBER } else { c::RED },
                alpha: 0.65,
                temporary: true,
            });
        }
    }

    fn spawn_typing_bubbles(&mut self, count: usize) {
        for _ in 0..count {
            if self.particles.len() >= 180 {
                self.particles.remove(0);
            }
            self.particles.push(Particle {
                x: self.rng.range(0.16, 0.78),
                y: self.rng.range(0.86, 0.98),
                vx: self.rng.range(-0.03, 0.03),
                vy: self.rng.range(-0.30, -0.15),
                radius: self.rng.range(1.5, 3.0),
                age: 0.0,
                life: self.rng.range(0.75, 1.30),
                color: c::SKY,
            });
        }
    }

    fn step(&mut self, snap: &AppSnapshot, cx: &mut Context<Self>) {
        let now_inst = Instant::now();
        let dt = now_inst
            .duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.06);
        self.last_tick = now_inst;
        self.clock_s += dt;

        let k = &snap.s.krillion;
        let vol = (self.volume_slider.read(cx).value().end() / 100.0).clamp(0.0, 1.0);

        // Consume any typing-bubble pulses from the input field.
        let pulse = self.type_pulse.load(Ordering::Relaxed);
        if pulse != self.seen_type_pulse {
            self.seen_type_pulse = pulse;
            self.spawn_typing_bubbles(3);
        }

        if let Some(board) = &k.board {
            if !self.initialized || self.last_day != k.day {
                self.initialized = true;
                self.last_day = k.day;
                self.last_phase = board.phase.clone();
                self.last_round = board.round;
                self.last_results_len = board.results.len();
                self.last_submitting = k.submitting;
                self.last_error_seq = k.error_seq;
                self.last_correction_seq = k.correction_seq;
                self.last_urgent_sec = None;
                self.finale_elapsed = 0.0;
                self.plunge = if board.phase == "feedback" {
                    board.results.last().map(|r| {
                        let tier = Tier::van_code(r.tier);
                        PlungeAnim {
                            tier,
                            round_score: r.score,
                            elapsed: plunge_duration(tier),
                            duration: plunge_duration(tier),
                            landed: true,
                            from_score: board.total_score,
                            to_score: board.total_score,
                            score_elapsed: 1.0,
                            land_age: 1.0,
                        }
                    })
                } else {
                    None
                };
            } else {
                // Phase transitions
                if board.phase != self.last_phase {
                    let prev = self.last_phase.as_str();
                    match (prev, board.phase.as_str()) {
                        ("intro", "preview") | ("feedback", "preview") => {
                            krillion_sfx::play(KrillionSfx::Descend, vol);
                            self.spawn_ring(0.45, 0.14, 150.0, 1.05, c::SKY);
                            self.spawn_typing_bubbles(14);
                            self.plunge = None;
                            self.last_urgent_sec = None;
                        }
                        ("feedback", "done") => {
                            krillion_sfx::play(KrillionSfx::Surface, vol);
                            self.finale_elapsed = 0.0;
                            self.wash_color = c::SKY;
                            self.wash_alpha = 0.24;
                            self.spawn_typing_bubbles(20);
                            self.plunge = None;
                        }
                        (_, "done") => {
                            self.finale_elapsed = 0.0;
                            self.plunge = None;
                        }
                        (_, "answering") => {
                            self.spawn_ring(0.45, 0.48, 120.0, 0.85, c::CHROME);
                            self.last_urgent_sec = None;
                        }
                        _ => {}
                    }
                    self.last_phase = board.phase.clone();
                }

                // Fresh round result landed -> slow choreographed plunge + SFX!
                if board.results.len() > self.last_results_len {
                    self.last_results_len = board.results.len();
                    if let Some(last) = board.results.last() {
                        let tier = Tier::van_code(last.tier);
                        let prev_score = board.total_score.saturating_sub(last.score);
                        krillion_sfx::play(KrillionSfx::Plunge(tier), vol);
                        PLUNGE_READY.store(false, Ordering::Relaxed);
                        self.plunge = Some(PlungeAnim {
                            tier,
                            round_score: last.score,
                            elapsed: 0.0,
                            duration: plunge_duration(tier),
                            landed: false,
                            from_score: prev_score,
                            to_score: board.total_score,
                            score_elapsed: 0.0,
                            land_age: 0.0,
                        });
                        self.spawn_ring(0.45, 0.08, 85.0, 0.65, c::SKY);
                    }
                } else if board.results.len() < self.last_results_len {
                    self.last_results_len = board.results.len();
                }

                // Submit triggered
                if k.submitting && !self.last_submitting {
                    krillion_sfx::play(KrillionSfx::Submit, vol);
                    self.submit_beam_age = 0.0;
                    self.spawn_ring(0.45, 0.48, 125.0, 0.70, c::CHROME);
                    self.spawn_burst(0.45, 0.85, 16, 0.36, c::SKY);
                }
                self.last_submitting = k.submitting;

                // Rejection triggered
                if k.error_seq != self.last_error_seq {
                    self.last_error_seq = k.error_seq;
                    if board.phase == "answering" {
                        krillion_sfx::play(KrillionSfx::Reject, vol);
                        self.reject_age = 0.0;
                        self.wash_color = c::RED;
                        self.wash_alpha = 0.22;
                        self.spawn_ring(0.45, 0.48, 115.0, 0.65, c::RED);
                        self.spawn_burst(0.45, 0.48, 14, 0.32, c::RED);
                    }
                }

                // Typo correction preview
                if k.correction_seq != self.last_correction_seq {
                    self.last_correction_seq = k.correction_seq;
                    if board.phase == "answering" && k.correction.is_some() {
                        self.spawn_ring(0.45, 0.48, 95.0, 0.65, c::AMBER);
                    }
                }

                self.last_round = board.round;
            }

            // Active answering clock: urgency ticks in the final 5 seconds + auto-submit at 0s.
            if board.phase == "answering" {
                if let Some(ends_at) = board.phase_ends_at {
                    let rem_ms = ends_at - format::now_ms();
                    if rem_ms <= 0 {
                        let key = (k.day, board.round);
                        if !k.submitting && self.timed_out_for != Some(key) {
                            self.timed_out_for = Some(key);
                            let draft = self.input.read(cx).value().trim().to_string();
                            if draft.is_empty() {
                                commands::krillion_timeout(&snap.ui);
                            } else {
                                commands::krillion_submit(&snap.ui, &draft, true);
                            }
                        }
                    } else if rem_ms <= 5_000 {
                        let sec = (rem_ms + 999) / 1000;
                        if self.last_urgent_sec != Some(sec) {
                            self.last_urgent_sec = Some(sec);
                            krillion_sfx::play(KrillionSfx::Tick, vol);
                            self.spawn_ring(0.45, 0.48, 145.0, 0.85, c::RED);
                            self.wash_color = c::RED;
                            self.wash_alpha = 0.13;
                        }
                    }
                }
            } else if board.phase == "done" {
                self.finale_elapsed = (self.finale_elapsed + dt).min(15.0);
            }

            // Ambient sonar pings
            let sonar_period = match board.phase.as_str() {
                "preview" => 1.15,
                "answering" => 2.2,
                _ => 3.0,
            };
            self.ambient_sonar_t += dt;
            if self.ambient_sonar_t >= sonar_period
                && matches!(board.phase.as_str(), "intro" | "preview" | "answering")
            {
                self.ambient_sonar_t = 0.0;
                let ring_col = if board.phase == "preview" {
                    c::SKY
                } else {
                    c::CHROME
                };
                self.spawn_ring(0.45, 0.48, 125.0, 1.55, ring_col);
            }

            // Advance slower choreographed plunge
            let mut impact_event: Option<(Tier, f32)> = None;
            let mut crossed_lines: Vec<(usize, Tier, f32)> = Vec::new();
            let mut trail_drop: Option<(f32, f32, theme::Tint)> = None;
            let mut trigger_swarm = false;

            if let Some(p) = &mut self.plunge {
                if !p.landed {
                    let prev_u = (p.elapsed / p.duration).clamp(0.0, 1.0);
                    p.elapsed += dt;
                    let next_u = (p.elapsed / p.duration).clamp(0.0, 1.0);
                    let start_y = 0.08f32;
                    let target_y = tier_depth(p.tier);
                    let prev_y = start_y + (target_y - start_y) * plunge_progress(p.tier, prev_u);
                    let curr_y = start_y + (target_y - start_y) * plunge_progress(p.tier, next_u);

                    for (idx, &(line_tier, _, line_y)) in DEPTH_LINES.iter().enumerate() {
                        if prev_y < line_y && curr_y >= line_y {
                            crossed_lines.push((idx, line_tier, line_y));
                        }
                    }

                    // Trigger the laughing fish swarm halfway through a Too Clever drop!
                    if p.tier == Tier::TooClever && prev_u < 0.55 && next_u >= 0.55 {
                        trigger_swarm = true;
                    }

                    // Trailing wake bubbles & glow droplets during descent
                    if self.rng.next_f32() < 0.60 {
                        let sway = plunge_sway_x(p.tier, next_u);
                        let drop_col = if p.tier == Tier::Krillion && next_u > 0.6 {
                            c::AMBER
                        } else if p.tier == Tier::DeepCut && next_u > 0.5 {
                            c::GREEN
                        } else {
                            c::SKY
                        };
                        trail_drop = Some((0.45 + sway, curr_y - 0.02, drop_col));
                    }

                    if p.elapsed >= p.duration {
                        p.landed = true;
                        p.score_elapsed = 0.0;
                        p.land_age = 0.0;
                        PLUNGE_READY.store(true, Ordering::Relaxed);
                        impact_event = Some((p.tier, target_y));
                    }
                } else {
                    p.score_elapsed = (p.score_elapsed + dt).min(2.0);
                    p.land_age = (p.land_age + dt).min(10.0);
                }
            }

            if trigger_swarm {
                self.spawn_too_clever_swarm();
            }

            for (idx, line_tier, line_y) in crossed_lines {
                self.tier_flash[idx] = 1.0;
                let col = tier_colour(line_tier as u8);
                self.spawn_burst(0.45, line_y, 9, 0.28, col);
                self.spawn_ring(0.45, line_y, 75.0, 0.55, col);
            }
            if let Some((tx, ty, col)) = trail_drop {
                if self.particles.len() < 180 {
                    self.particles.push(Particle {
                        x: tx + self.rng.range(-0.025, 0.025),
                        y: ty,
                        vx: self.rng.range(-0.03, 0.03),
                        vy: self.rng.range(-0.14, -0.04),
                        radius: self.rng.range(1.5, 3.0),
                        age: 0.0,
                        life: self.rng.range(0.55, 0.95),
                        color: col,
                    });
                }
            }
            if let Some((tier, land_y)) = impact_event {
                let col = tier_colour(tier as u8);
                let (count, speed, wash, shake) = match tier {
                    Tier::Miss => (12, 0.22, 0.14, 0.0),
                    Tier::Plankton => (14, 0.26, 0.12, 0.0),
                    Tier::TooClever => (22, 0.36, 0.24, 5.0),
                    Tier::Schooler => (26, 0.42, 0.20, 2.5),
                    Tier::Rare => (34, 0.50, 0.26, 4.5),
                    Tier::DeepCut => (42, 0.58, 0.30, 6.0),
                    Tier::Krillion => (56, 0.68, 0.38, 8.0),
                };
                self.spawn_burst(0.45, land_y, count, speed, col);
                self.spawn_ring(0.45, land_y, 145.0, 1.05, col);
                if matches!(
                    tier,
                    Tier::Schooler | Tier::Rare | Tier::DeepCut | Tier::Krillion
                ) {
                    self.spawn_ring(0.45, land_y, 200.0, 1.40, col);
                }
                if tier == Tier::Krillion {
                    // Triple shockwave + golden trench floor star fountain!
                    self.spawn_ring(0.45, land_y, 240.0, 1.75, c::WHITE);
                    self.spawn_burst(0.25, land_y, 16, 0.44, c::WHITE);
                    self.spawn_burst(0.65, land_y, 16, 0.44, c::AMBER);
                }
                if tier == Tier::TooClever {
                    self.reject_age = 0.0;
                }
                if shake > 0.0 {
                    self.impact_age = 0.0;
                    self.impact_strength = shake;
                }
                self.wash_color = col;
                self.wash_alpha = wash;
            }
        }

        // Scroll left depth ruler ticks smoothly during descent / plunge.
        let descent_rate = match self.last_phase.as_str() {
            "preview" => 1.2,
            "feedback" if self.plunge.is_some_and(|p| !p.landed) => 2.1,
            _ => 0.12,
        };
        self.ruler_scroll = (self.ruler_scroll + dt * descent_rate * 26.0) % 24.0;

        // Update bubbles
        let bubble_mult = match self.last_phase.as_str() {
            "preview" => 2.3,
            "feedback" if self.plunge.is_some_and(|p| !p.landed) => 2.9,
            _ => 1.0,
        };
        for b in &mut self.bubbles {
            b.y -= b.vy * bubble_mult * dt;
            if b.y < -0.04 {
                b.y = 1.04;
                b.x = self.rng.range(0.05, 0.86);
            }
        }

        // Update swimming fish silhouettes
        self.fish.retain_mut(|f| {
            f.x += f.vx * dt;
            if f.temporary {
                f.x > -0.4 && f.x < 1.4
            } else {
                if f.x > 1.08 {
                    f.x = -0.08;
                } else if f.x < -0.08 {
                    f.x = 1.08;
                }
                true
            }
        });

        // Update particles (slower drag for graceful underwater floating)
        self.particles.retain_mut(|p| {
            p.age += dt;
            p.x += p.vx * dt;
            p.y += p.vy * dt;
            p.vx *= (1.0 - 1.3 * dt).max(0.0);
            p.vy *= (1.0 - 0.95 * dt).max(0.0);
            p.age < p.life
        });

        // Update sonar rings
        self.rings.retain_mut(|r| {
            r.age += dt;
            r.age < r.life
        });

        // Decay flashes, impact bounce, submit beam, and reject shake
        for f in &mut self.tier_flash {
            *f = (*f - dt * 1.35).max(0.0);
        }
        self.wash_alpha = (self.wash_alpha - dt * 0.48).max(0.0);
        self.reject_age = (self.reject_age + dt).min(10.0);
        self.impact_age = (self.impact_age + dt).min(10.0);
        self.submit_beam_age = (self.submit_beam_age + dt).min(10.0);
    }

    fn keep_ticking(&mut self, cx: &mut Context<Self>) {
        if self.ticker.is_some() {
            return;
        }
        self.last_tick = Instant::now();
        self.ticker = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(FRAME_MS))
                .await;
            let alive = this.update(cx, |stage, cx| {
                let Some(snap) = stage.app.snapshot(cx) else {
                    stage.ticker = None;
                    return false;
                };
                if snap.v.dialog != Some(Dialog::Krillion) {
                    stage.ticker = None;
                    return false;
                }
                stage.step(&snap, cx);
                cx.notify();
                true
            });
            if !matches!(alive, Ok(true)) {
                return;
            }
        }));
    }

    /// Displayed total score (rolls smoothly from `from_score` -> `to_score` over 0.85s).
    fn displayed_score(&self, board: &KrillionBoard) -> u16 {
        if let Some(p) = self.plunge {
            if !p.landed {
                return p.from_score;
            }
            let t = ease_out_cubic((p.score_elapsed / 0.85).clamp(0.0, 1.0));
            return (f32::from(p.from_score) + f32::from(p.to_score - p.from_score) * t).round()
                as u16;
        }
        if board.phase == "done" {
            let t = ease_out_cubic((self.finale_elapsed / 1.25).clamp(0.0, 1.0));
            return (f32::from(board.total_score) * t).round() as u16;
        }
        board.total_score
    }

    /// Live depth meter (in meters) during an active plunge, aligned pixel-for-pixel with
    /// the visual ocean depth gates while diving so the final tier isn't spoiled early.
    fn live_plunge_meters(&self) -> Option<u32> {
        let p = self.plunge?;
        let target_m = u32::from(p.round_score) * krillion::METER_PER_PUNT;
        if p.landed {
            return Some(target_m);
        }
        let u = (p.elapsed / p.duration).clamp(0.0, 1.0);
        let start_y = 0.08f32;
        let target_y = tier_depth(p.tier);
        let ny = start_y + (target_y - start_y) * plunge_progress(p.tier, u);
        Some(depth_y_to_meters(ny))
    }

    /// Slower damped horizontal shake offset in pixels right after a rejected answer.
    fn shake_px(&self) -> f32 {
        if self.reject_age >= 0.60 {
            return 0.0;
        }
        (self.reject_age * 34.0).sin() * (-self.reject_age * 5.2).exp() * 8.0
    }

    /// Subtle vertical landing recoil in pixels on heavy landings.
    fn impact_y_px(&self) -> f32 {
        if self.impact_age >= 0.55 {
            return 0.0;
        }
        (self.impact_age * 24.0).sin() * (-self.impact_age * 6.5).exp() * self.impact_strength
    }
}

/// Piecewise-linear mapping from normalized ocean depth (`0.08` surface .. `0.92` trench)
/// to meters derived directly from `DEPTH_LINES` and `Tier::standaard_score()`, so the live
/// depth gauge matches each tier's exact depth at the millisecond the diver crosses its gate.
fn depth_y_to_meters(ny: f32) -> u32 {
    let mut prev_y = 0.08f32;
    let mut prev_m = 0.0f32;
    if ny <= prev_y {
        return 0;
    }
    for &(tier, _, y) in &DEPTH_LINES {
        let m = (u32::from(tier.standaard_score()) * krillion::METER_PER_PUNT) as f32;
        if ny <= y {
            let t = ((ny - prev_y) / (y - prev_y)).clamp(0.0, 1.0);
            return (prev_m + (m - prev_m) * t).round() as u32;
        }
        prev_y = y;
        prev_m = m;
    }
    prev_m.round() as u32
}

/// Horizontal wobble of the diving krill during a plunge (in normalized width units).
fn plunge_sway_x(tier: Tier, t: f32) -> f32 {
    match tier {
        Tier::Miss => (t * 11.0).sin() * (1.0 - t) * 0.035,
        Tier::Plankton => (t * 6.5).sin() * (1.0 - 0.2 * t) * 0.095,
        Tier::TooClever => {
            if t > 0.45 {
                (t * 46.0).sin() * 0.035
            } else {
                (t * 10.0).sin() * 0.025
            }
        }
        Tier::Krillion => (t * 18.0).sin() * (1.0 - t) * 0.075,
        _ => (t * 12.0).sin() * (1.0 - t) * 0.045,
    }
}

/// Snapshot of everything the GPU canvas closure needs for one 60 fps frame.
struct StageFrame {
    phase: String,
    clock_s: f32,
    ruler_scroll: f32,
    urgency: f32,
    submit_beam_age: f32,
    impact_y_px: f32,
    plunge: Option<PlungeAnim>,
    finale_elapsed: f32,
    results: Vec<(u8, u16)>,
    total_rounds: usize,
    bubbles: Vec<Bubble>,
    fish: Vec<Fish>,
    particles: Vec<Particle>,
    rings: Vec<Ring>,
    tier_flash: [f32; 6],
    wash_color: theme::Tint,
    wash_alpha: f32,
}

fn fill_rect(bounds: Bounds<Pixels>, color: Hsla, radius: f32) -> PaintQuad {
    PaintQuad {
        bounds,
        corner_radii: Corners::all(px(radius)),
        background: color.into(),
        border_widths: Edges::default(),
        border_color: gpui_kit::transparent_black(),
        border_style: BorderStyle::default(),
    }
}

fn fill_circle(cx: f32, cy: f32, r: f32, color: Hsla) -> PaintQuad {
    let r = r.max(0.5);
    PaintQuad {
        bounds: Bounds::new(
            point(px(cx - r), px(cy - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        corner_radii: Corners::all(px(r)),
        background: color.into(),
        border_widths: Edges::default(),
        border_color: gpui_kit::transparent_black(),
        border_style: BorderStyle::default(),
    }
}

fn stroke_ring(cx: f32, cy: f32, r: f32, width: f32, color: Hsla) -> PaintQuad {
    let r = r.max(1.0);
    PaintQuad {
        bounds: Bounds::new(
            point(px(cx - r), px(cy - r)),
            size(px(r * 2.0), px(r * 2.0)),
        ),
        corner_radii: Corners::all(px(r)),
        background: gpui_kit::transparent_black().into(),
        border_widths: Edges::all(px(width)),
        border_color: color,
        border_style: BorderStyle::default(),
    }
}

/// Draw a stylized swimming fish silhouette (body + flapping tail fin).
fn paint_fish(ox: f32, oy: f32, w: f32, h: f32, fish: &Fish, clock_s: f32, window: &mut Window) {
    let fx = ox + fish.x * w;
    let fy = oy + fish.y * h + (clock_s * 2.4 + fish.phase).sin() * 2.5;
    let dir = if fish.vx >= 0.0 { 1.0f32 } else { -1.0f32 };
    let s = fish.size;
    let col = Hsla::from(fish.color).opacity(fish.alpha);

    // Body oval
    window.paint_quad(fill_rect(
        Bounds::new(
            point(px(fx - s * 0.6), px(fy - s * 0.32)),
            size(px(s * 1.2), px(s * 0.64)),
        ),
        col,
        s * 0.32,
    ));
    // Wiggling tail fin behind body
    let wag = (clock_s * 10.0 + fish.phase).sin() * 1.8;
    let tx = fx - dir * s * 0.72;
    window.paint_quad(fill_rect(
        Bounds::new(
            point(px(tx - s * 0.22), px(fy - s * 0.38 + wag)),
            size(px(s * 0.44), px(s * 0.76)),
        ),
        col,
        2.0,
    ));
    // Tiny eye glint
    window.paint_quad(fill_circle(
        fx + dir * s * 0.32,
        fy - s * 0.08,
        1.1,
        Hsla::from(c::VOID).opacity(fish.alpha * 1.4),
    ));
}

/// Draw the stylized animated diving krill / submersible beacon with bioluminescent aura,
/// segmented hull, glowing visor eye, and animated swimming tail.
fn paint_diver(
    cx: f32,
    cy: f32,
    col: theme::Tint,
    clock_s: f32,
    diving: bool,
    celebrating: bool,
    window: &mut Window,
) {
    let pulse = 1.0 + (clock_s * if celebrating { 6.0 } else { 3.5 }).sin() * 0.14;
    // Bioluminescent multi-layer glow
    window.paint_quad(fill_circle(
        cx,
        cy,
        (if celebrating { 30.0 } else { 22.0 }) * pulse,
        Hsla::from(col).opacity(if celebrating { 0.16 } else { 0.11 }),
    ));
    window.paint_quad(fill_circle(
        cx,
        cy,
        (if celebrating { 17.0 } else { 13.0 }) * pulse,
        Hsla::from(col).opacity(0.26),
    ));

    let wag = (clock_s * if diving { 18.0 } else { 7.5 }).sin();

    if diving {
        // Nose-down diving silhouette: tail trailing above, glowing capsule diving downward.
        let tail_x = cx + wag * 3.5;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(tail_x - 3.5), px(cy - 15.0)),
                size(px(7.0), px(5.5)),
            ),
            Hsla::from(col).opacity(0.75),
            2.5,
        ));
        // Mid segment
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(cx + wag * 1.4 - 4.5), px(cy - 10.0)),
                size(px(9.0), px(6.5)),
            ),
            Hsla::from(col).opacity(0.90),
            3.5,
        ));
        // Main head / dive pod
        window.paint_quad(fill_rect(
            Bounds::new(point(px(cx - 6.0), px(cy - 4.5)), size(px(12.0), px(13.0))),
            Hsla::from(col).opacity(1.0),
            6.0,
        ));
        // Side fins
        window.paint_quad(fill_rect(
            Bounds::new(point(px(cx - 9.0), px(cy - 1.5)), size(px(3.5), px(6.0))),
            Hsla::from(col).opacity(0.80),
            1.5,
        ));
        window.paint_quad(fill_rect(
            Bounds::new(point(px(cx + 5.5), px(cy - 1.5)), size(px(3.5), px(6.0))),
            Hsla::from(col).opacity(0.80),
            1.5,
        ));
        // Bright downward visor light
        window.paint_quad(fill_circle(
            cx,
            cy + 3.5,
            3.0,
            Hsla::from(c::WHITE).opacity(0.95),
        ));
    } else {
        // Hovering horizontal krill/sub silhouette: tail on left, glowing visor on right.
        let tail_y = cy + wag * 2.5;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(cx - 15.0), px(tail_y - 3.5)),
                size(px(5.5), px(7.0)),
            ),
            Hsla::from(col).opacity(0.75),
            2.5,
        ));
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(cx - 10.0), px(cy + wag * 1.1 - 4.5)),
                size(px(6.5), px(9.0)),
            ),
            Hsla::from(col).opacity(0.90),
            3.5,
        ));
        window.paint_quad(fill_rect(
            Bounds::new(point(px(cx - 4.5), px(cy - 6.0)), size(px(13.5), px(12.0))),
            Hsla::from(col).opacity(1.0),
            6.0,
        ));
        // Glowing visor eye
        window.paint_quad(fill_circle(
            cx + 4.0,
            cy - 1.0,
            3.0,
            Hsla::from(c::WHITE).opacity(0.95),
        ));
    }
}

fn paint_stage(bounds: Bounds<Pixels>, f: &StageFrame, window: &mut Window) {
    let ox = f32::from(bounds.origin.x);
    let oy = f32::from(bounds.origin.y) + f.impact_y_px;
    let w = f32::from(bounds.size.width).max(1.0);
    let h = f32::from(bounds.size.height).max(1.0);

    // 1. Layered ocean depth strata (strictly Design B `c::*` palette at low alpha).
    let bands: [(f32, f32, theme::Tint, f32); 5] = [
        (0.00, 0.20, c::SKY, 0.065),
        (0.20, 0.36, c::SKY, 0.040),
        (0.36, 0.58, c::SKY, 0.022),
        (0.58, 0.80, c::GREEN, 0.028),
        (0.80, 1.00, c::AMBER, 0.036),
    ];
    for (y0, y1, col, a) in bands {
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(ox), px(oy + y0 * h)),
                size(px(w), px((y1 - y0) * h)),
            ),
            Hsla::from(col).opacity(a),
            0.0,
        ));
    }

    // Sunlit caustic vertical light shafts swaying softly down from the surface.
    for ray in 0..5 {
        let base_x = 0.14 + ray as f32 * 0.17;
        let sway = (f.clock_s * (0.55 + ray as f32 * 0.12) + ray as f32 * 1.7).sin() * 14.0;
        let ray_w = 18.0 + (ray % 2) as f32 * 10.0;
        let ray_h = h * (0.34 + (ray % 3) as f32 * 0.08);
        let alpha = 0.024 + (f.clock_s * 0.9 + ray as f32).sin().abs() * 0.018;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(ox + base_x * w + sway - ray_w * 0.5), px(oy)),
                size(px(ray_w), px(ray_h)),
            ),
            Hsla::from(c::SKY).opacity(alpha),
            8.0,
        ));
    }

    // Animated rippled water surface crest.
    let segs = 28usize;
    let seg_w = (w - 16.0) / segs as f32;
    for s in 0..segs {
        let x0 = ox + 8.0 + s as f32 * seg_w;
        let u = s as f32 / segs as f32 * std::f32::consts::TAU;
        let dy = (u * 2.0 + f.clock_s * 2.1).sin() * 1.8 + (u * 3.0 - f.clock_s * 1.4).sin() * 0.9;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(x0), px(oy + 10.0 + dy)),
                size(px(seg_w + 1.0), px(2.0)),
            ),
            Hsla::from(c::SKY).opacity(0.28),
            1.0,
        ));
    }

    // Left depth ruler ticks scrolling vertically during descent & plunge!
    let mut ty = 20.0 - f.ruler_scroll;
    while ty < h - 8.0 {
        if ty > 14.0 {
            let major = ((ty + f.ruler_scroll) / 24.0).round() as i32 % 2 == 0;
            let tw = if major { 8.0 } else { 4.5 };
            window.paint_quad(fill_rect(
                Bounds::new(point(px(ox + 6.0), px(oy + ty)), size(px(tw), px(1.0))),
                Hsla::from(c::IRON).opacity(if major { 0.45 } else { 0.25 }),
                0.5,
            ));
        }
        ty += 12.0;
    }

    // 2. Six horizontal tier depth gates (light up dramatically when crossed!).
    for (idx, &(line_tier, _, line_y)) in DEPTH_LINES.iter().enumerate() {
        let flash = f.tier_flash[idx];
        let col = tier_colour(line_tier as u8);
        let y = oy + line_y * h;
        let line_alpha = 0.16 + flash * 0.78;
        let line_h = 1.0 + flash * 2.0;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(ox + 18.0), px(y - line_h * 0.5)),
                size(px(w - 82.0), px(line_h)),
            ),
            Hsla::from(if flash > 0.04 { col } else { c::HAIRLINE }).opacity(line_alpha),
            1.0,
        ));
        if flash > 0.05 {
            // Soft horizontal glow bar along the freshly breached gate.
            window.paint_quad(fill_rect(
                Bounds::new(
                    point(px(ox + 18.0), px(y - 5.0)),
                    size(px(w - 82.0), px(10.0)),
                ),
                Hsla::from(col).opacity(flash * 0.16),
                4.0,
            ));
        }
        // Colored depth-gate anchor pip next to the right-side label.
        window.paint_quad(fill_circle(
            ox + w - 62.0,
            y,
            2.2 + flash * 2.0,
            Hsla::from(col).opacity(0.45 + flash * 0.55),
        ));
    }

    // 3. Parallax swimming fish silhouettes (and Too Clever swarm fish!).
    for fish in &f.fish {
        paint_fish(ox, oy, w, h, fish, f.clock_s, window);
    }

    // 4. Ambient rising bubbles.
    for b in &f.bubbles {
        let sway = (f.clock_s * 1.8 + b.phase).sin() * 4.0;
        let bx = ox + b.x * w + sway;
        let by = oy + b.y * h;
        window.paint_quad(stroke_ring(
            bx,
            by,
            b.radius,
            1.0,
            Hsla::from(c::SKY).opacity(b.alpha),
        ));
    }

    // 5. Downward submit sonar beam pulse.
    if f.submit_beam_age < 0.75 {
        let u = (f.submit_beam_age / 0.75).clamp(0.0, 1.0);
        let beam_y = oy + (0.48 + u * 0.48) * h;
        let alpha = (1.0 - u) * 0.55;
        let beam_w = 24.0 + u * 64.0;
        window.paint_quad(fill_rect(
            Bounds::new(
                point(px(ox + w * 0.45 - beam_w * 0.5), px(beam_y)),
                size(px(beam_w), px(2.5)),
            ),
            Hsla::from(c::CHROME).opacity(alpha),
            1.5,
        ));
    }

    // 6. Expanding sonar / impact rings.
    for r in &f.rings {
        let u = (r.age / r.life).clamp(0.0, 1.0);
        let rad = 6.0 + ease_out_cubic(u) * r.max_r;
        let alpha = (1.0 - u) * (1.0 - u) * 0.65;
        window.paint_quad(stroke_ring(
            ox + r.x * w,
            oy + r.y * h,
            rad,
            1.6,
            Hsla::from(r.color).opacity(alpha),
        ));
    }

    // 7. Phase-specific centerpiece.
    match f.phase.as_str() {
        "done" => {
            // Slower staggered 7-round ocean trench profile chart!
            let count = f.total_rounds.max(f.results.len()).max(1);
            let left_x = ox + 34.0;
            let right_x = ox + w - 82.0;
            let span_x = (right_x - left_x).max(1.0);
            for (i, &(tier_code, _score)) in f.results.iter().enumerate() {
                let tier = Tier::van_code(tier_code);
                let col = tier_colour(tier_code);
                let delay = i as f32 * 0.18;
                let local_t = ((f.finale_elapsed - delay) / 0.95).clamp(0.0, 1.0);
                let sink = ease_out_cubic(local_t);
                let cx = if count > 1 {
                    left_x + (i as f32 / (count - 1) as f32) * span_x
                } else {
                    (left_x + right_x) * 0.5
                };
                let target_y = oy + tier_depth(tier) * h;
                let top_y = oy + 14.0;
                let cy = top_y + (target_y - top_y) * sink;
                let bob = if local_t >= 1.0 {
                    (f.clock_s * 1.9 + i as f32 * 0.9).sin() * 2.4
                } else {
                    0.0
                };
                let py = cy + bob;

                // Vertical glowing depth tether from surface to orb.
                let tether_h = (py - top_y).max(1.0);
                window.paint_quad(fill_rect(
                    Bounds::new(point(px(cx - 1.0), px(top_y)), size(px(2.0), px(tether_h))),
                    Hsla::from(col).opacity(0.32),
                    1.0,
                ));

                // Orbiting golden sparkles on One in a Krillion orbs!
                if tier == Tier::Krillion && local_t > 0.7 {
                    for s in 0..4 {
                        let ang = f.clock_s * 2.4 + s as f32 * std::f32::consts::FRAC_PI_2;
                        window.paint_quad(fill_circle(
                            cx + ang.cos() * 14.0,
                            py + ang.sin() * 9.0,
                            1.8,
                            Hsla::from(if s % 2 == 0 { c::AMBER } else { c::WHITE }).opacity(0.85),
                        ));
                    }
                }

                let pulse = if tier == Tier::Krillion {
                    1.0 + (f.clock_s * 3.8).sin() * 0.22
                } else {
                    1.0
                };
                window.paint_quad(fill_circle(
                    cx,
                    py,
                    if tier == Tier::Krillion { 16.0 } else { 10.5 } * pulse,
                    Hsla::from(col).opacity(if tier == Tier::Krillion { 0.25 } else { 0.16 }),
                ));
                window.paint_quad(fill_circle(
                    cx,
                    py,
                    if tier == Tier::Miss { 4.8 } else { 6.5 },
                    Hsla::from(col).opacity(0.96),
                ));
                if tier == Tier::Krillion {
                    window.paint_quad(fill_circle(cx, py, 2.6, Hsla::from(c::WHITE).opacity(0.95)));
                }
            }
        }
        "feedback" => {
            if let Some(p) = f.plunge {
                let col = tier_colour(p.tier as u8);
                let start_y = 0.08f32;
                let target_y = tier_depth(p.tier);
                let u = (p.elapsed / p.duration).clamp(0.0, 1.0);
                let ny = if p.landed {
                    target_y
                } else {
                    start_y + (target_y - start_y) * plunge_progress(p.tier, u)
                };
                let nx = if p.landed {
                    0.45
                } else {
                    0.45 + plunge_sway_x(p.tier, u)
                };
                // Celebratory bounce right on landing, then gentle underwater float.
                let land_bounce = if p.landed && p.land_age < 0.7 {
                    let b = p.land_age / 0.7;
                    -(b * std::f32::consts::PI).sin() * (1.0 - b) * 9.0
                } else {
                    0.0
                };
                let bob = if p.landed {
                    (f.clock_s * 2.1).sin() * 3.2 + land_bounce
                } else {
                    0.0
                };
                let cx = ox + nx * w;
                let cy = oy + ny * h + bob;

                // Glowing trench sunbeams rising from the bottom on One in a Krillion!
                if p.tier == Tier::Krillion && p.landed {
                    for beam in 0..5 {
                        let bx = cx + (beam as f32 - 2.0) * 28.0;
                        let bh = 55.0 + (f.clock_s * 2.5 + beam as f32).sin().abs() * 35.0;
                        window.paint_quad(fill_rect(
                            Bounds::new(
                                point(px(bx - 5.0), px(oy + h - bh)),
                                size(px(10.0), px(bh)),
                            ),
                            Hsla::from(c::AMBER).opacity(0.09),
                            5.0,
                        ));
                    }
                }

                // Glowing plunge dive wake from surface to diver.
                let top_y = oy + start_y * h;
                let wake_h = (cy - top_y).max(1.0);
                window.paint_quad(fill_rect(
                    Bounds::new(point(px(cx - 2.0), px(top_y)), size(px(4.0), px(wake_h))),
                    Hsla::from(col).opacity(if p.landed { 0.22 } else { 0.44 }),
                    2.0,
                ));

                // Orbiting golden star halo on One in a Krillion!
                if p.tier == Tier::Krillion {
                    for s in 0..10 {
                        let ang = f.clock_s * 2.0 + s as f32 * (std::f32::consts::TAU / 10.0);
                        let orb_r = if p.landed { 28.0 } else { 16.0 }
                            + (f.clock_s * 2.6 + s as f32).sin() * 4.5;
                        let sx = cx + ang.cos() * orb_r;
                        let sy = cy + ang.sin() * (orb_r * 0.52);
                        window.paint_quad(fill_circle(
                            sx,
                            sy,
                            if s % 2 == 0 { 2.6 } else { 1.7 },
                            Hsla::from(if s % 2 == 0 { c::AMBER } else { c::WHITE }).opacity(0.88),
                        ));
                    }
                }

                paint_diver(
                    cx,
                    cy,
                    col,
                    f.clock_s,
                    !p.landed,
                    p.landed && matches!(p.tier, Tier::Rare | Tier::DeepCut | Tier::Krillion),
                    window,
                );
            }
        }
        _ => {
            // Intro / Preview / Answering: animated diving krill + rotating 360-degree sonar radar!
            let bob_speed = 1.6 + f.urgency * 4.8;
            let bob_amp = 5.5 + f.urgency * 2.8;
            let base_y = match f.phase.as_str() {
                "preview" => 0.46,
                "answering" => 0.48,
                _ => 0.44,
            };
            let cx = ox + w * 0.45 + (f.clock_s * 0.9).sin() * 7.0;
            let cy = oy + base_y * h + (f.clock_s * bob_speed).sin() * bob_amp;
            let beacon_col = if f.urgency > 0.78 {
                c::RED
            } else if f.phase == "preview" {
                c::SKY
            } else {
                c::CHROME
            };

            // Concentric sonar radar circles + rotating multi-dot sweep arc!
            for &radar_r in &[28.0f32, 48.0f32] {
                window.paint_quad(stroke_ring(
                    cx,
                    cy,
                    radar_r,
                    1.0,
                    Hsla::from(beacon_col).opacity(0.12 + f.urgency * 0.18),
                ));
            }
            let sweep_speed = 1.9 + f.urgency * 2.8;
            let head_ang = f.clock_s * sweep_speed;
            for tail in 0..7 {
                let ang = head_ang - tail as f32 * 0.14;
                let a = (1.0 - tail as f32 / 7.0) * 0.75;
                let r = 3.0 - tail as f32 * 0.25;
                window.paint_quad(fill_circle(
                    cx + ang.cos() * 48.0,
                    cy + ang.sin() * 48.0,
                    r,
                    Hsla::from(beacon_col).opacity(a),
                ));
            }

            paint_diver(
                cx,
                cy,
                beacon_col,
                f.clock_s,
                f.phase == "preview",
                false,
                window,
            );
        }
    }

    // 8. Burst & wake particles.
    for p in &f.particles {
        let u = (p.age / p.life).clamp(0.0, 1.0);
        let alpha = (1.0 - u) * 0.90;
        let rad = p.radius * (1.0 - 0.35 * u);
        window.paint_quad(fill_circle(
            ox + p.x * w,
            oy + p.y * h,
            rad,
            Hsla::from(p.color).opacity(alpha),
        ));
    }

    // 9. Urgency crimson wall glow in final 5 seconds.
    if f.urgency > 0.78 {
        let pulse = ((f.clock_s * 7.0).sin() * 0.5 + 0.5) * ((f.urgency - 0.78) / 0.22);
        window.paint_quad(fill_rect(
            bounds,
            Hsla::from(c::RED).opacity(pulse * 0.09),
            0.0,
        ));
    }

    // 10. Full-stage translucent wash on impact / reject / surface.
    if f.wash_alpha > 0.005 {
        window.paint_quad(fill_rect(
            bounds,
            Hsla::from(f.wash_color).opacity(f.wash_alpha),
            0.0,
        ));
    }
}

impl Render for KrillionStage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(snap) = self.app.snapshot(cx) else {
            return div().into_any_element();
        };
        // Step immediately on render so phase/result transitions start their plunge and SFX
        // on frame 0 with zero single-frame spoiler flash.
        self.step(&snap, cx);
        if self.plunge.is_none_or(|p| p.landed) {
            PLUNGE_READY.store(true, Ordering::Relaxed);
        }
        let Some(board) = &snap.s.krillion.board else {
            return div().into_any_element();
        };
        let now = format::now_ms();
        let urgency = if board.phase == "answering" {
            board.phase_ends_at.map_or(0.0, |ends_at| {
                let rem = (ends_at - now).max(0) as f32;
                (1.0 - rem / krillion::ANTWOORD_MS as f32).clamp(0.0, 1.0)
            })
        } else {
            0.0
        };
        let shown_score = self.displayed_score(board);
        let vol_pct = self
            .volume_slider
            .read(cx)
            .value()
            .end()
            .round()
            .clamp(0.0, 100.0) as u32;
        let muted = vol_pct == 0;
        let active_round = if board.phase == "done" {
            None
        } else {
            Some(board.round)
        };

        // Top progress strip + animated depth readout + adjustable Krillion SFX volume slider!
        let top_bar = div()
            .mb(px(10.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(8.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .children((0..board.total_rounds).map(|i| {
                        let result = board.results.get(i);
                        let current = active_round == Some(i) && result.is_none();
                        let plunging_this = board.phase == "feedback"
                            && active_round == Some(i)
                            && self.plunge.is_some_and(|p| !p.landed);
                        let d = div().size(px(11.)).rounded(px(3.)).border_1();
                        if plunging_this {
                            d.bg(c::VOID).border_color(theme::ACCENT)
                        } else if let Some(r) = result {
                            d.bg(tier_colour(r.tier)).border_color(tier_colour(r.tier))
                        } else if current {
                            d.bg(c::VOID).border_color(theme::ACCENT)
                        } else {
                            d.bg(c::VOID).border_color(theme::BORDER)
                        }
                    })),
            )
            .child(
                div()
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.))
                    .text_color(theme::TEXT_MUTED)
                    .child(format!(
                        "{} pts \u{00b7} {}",
                        shown_score,
                        depth_str(shown_score)
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.))
                    .child(
                        div()
                            .id("krl-mute")
                            .size(px(22.))
                            .rounded(theme::RADIUS_CONTROL)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .text_color(if muted {
                                theme::TEXT_DIM
                            } else {
                                theme::TEXT_MUTED
                            })
                            .hover(|s| s.bg(theme::BG_HOVER).text_color(theme::TEXT_STRONG))
                            .tooltip(tooltip(if muted {
                                "Unmute Krillion sounds"
                            } else {
                                "Mute Krillion sounds"
                            }))
                            .child((if muted { Icon::VolumeOff } else { Icon::Volume }).size(14.))
                            .on_click(snap.app.listener(|app, _: &ClickEvent, _, cx| {
                                let cur = app.state().krillion.volume;
                                let ui = app.ui().clone();
                                let next = if cur > 0.005 {
                                    app.v_mut().krillion_prev_volume = cur;
                                    0.0
                                } else {
                                    let restored = app.v_mut().krillion_prev_volume.clamp(0.1, 1.0);
                                    krillion_sfx::play(KrillionSfx::VolumeTest, restored);
                                    restored
                                };
                                commands::krillion_volume(&ui, next);
                                cx.notify();
                            })),
                    )
                    .child(volume_range(&self.volume_slider, cx))
                    .child(
                        div()
                            .w(px(28.))
                            .font_family(theme::MONO_FONT)
                            .text_size(px(10.5))
                            .text_color(theme::TEXT_DIM)
                            .flex()
                            .justify_end()
                            .child(format!("{vol_pct}%")),
                    ),
            );

        // GPU ocean stage canvas + crisp right-margin tier depth labels + live plunge meter!
        let frame = Rc::new(StageFrame {
            phase: board.phase.clone(),
            clock_s: self.clock_s,
            ruler_scroll: self.ruler_scroll,
            urgency,
            submit_beam_age: self.submit_beam_age,
            impact_y_px: self.impact_y_px(),
            plunge: self.plunge,
            finale_elapsed: self.finale_elapsed,
            results: board.results.iter().map(|r| (r.tier, r.score)).collect(),
            total_rounds: board.total_rounds,
            bubbles: self.bubbles.clone(),
            fish: self.fish.clone(),
            particles: self.particles.clone(),
            rings: self.rings.clone(),
            tier_flash: self.tier_flash,
            wash_color: self.wash_color,
            wash_alpha: self.wash_alpha,
        });
        let stage_border = if urgency > 0.78 {
            theme::DANGER
        } else if let Some(p) = self.plunge.filter(|p| p.landed) {
            tier_colour(p.tier as u8)
        } else {
            theme::BORDER
        };
        let live_meters = if board.phase == "feedback" {
            self.live_plunge_meters()
        } else {
            None
        };
        let tier_labels = DEPTH_LINES
            .iter()
            .enumerate()
            .map(|(idx, &(lt, label, ly))| {
                let flash = self.tier_flash[idx];
                let lit = flash > 0.08 || self.plunge.is_some_and(|p| p.landed && p.tier == lt);
                div()
                    .absolute()
                    .right(px(7.))
                    .top(px(ly * STAGE_HEIGHT - 6.0))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(8.5))
                    .text_color(if lit {
                        tier_colour(lt as u8)
                    } else {
                        theme::TEXT_DIM
                    })
                    .child(label)
            });

        let ocean = div()
            .relative()
            .w_full()
            .h(px(STAGE_HEIGHT))
            .rounded(theme::RADIUS_FIELD)
            .overflow_hidden()
            .bg(theme::BG_WELL)
            .border_1()
            .border_color(stage_border)
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, _, window, _| paint_stage(bounds, &frame, window),
                )
                .size_full(),
            )
            .children(tier_labels)
            .when_some(live_meters, |d, meters| {
                let col = self
                    .plunge
                    .map(|p| {
                        if p.landed {
                            tier_colour(p.tier as u8)
                        } else {
                            theme::TEXT_STRONG
                        }
                    })
                    .unwrap_or(theme::TEXT_STRONG);
                d.child(
                    div()
                        .absolute()
                        .left(px(18.))
                        .top(px(14.))
                        .px(px(7.))
                        .py(px(3.))
                        .rounded(theme::RADIUS_CONTROL)
                        .bg(Hsla::from(c::VOID).opacity(0.75))
                        .border_1()
                        .border_color(theme::BORDER)
                        .font_family(theme::MONO_FONT)
                        .text_size(px(11.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(col)
                        .child(format!("{} m", format::fmt_thousands(meters))),
                )
            });

        // Dynamic phase status / live reveal under the canvas.
        let shake = self.shake_px();
        let lower: Option<AnyElement> = match board.phase.as_str() {
            "preview" => {
                let rem_ms = board
                    .phase_ends_at
                    .map_or(krillion::PREVIEW_MS, |e| (e - now).max(0));
                let secs = ((rem_ms + 999) / 1000).max(1);
                Some(
                    div()
                        .mt(px(10.))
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
                        .child(format!(
                            "PROMPT {} OF {} \u{00b7} CLOCK STARTS IN",
                            board.round + 1,
                            board.total_rounds
                        ))
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme::TEXT_STRONG)
                                .child(format!("{secs}s")),
                        )
                        .into_any_element(),
                )
            }
            "answering" => {
                let total = krillion::ANTWOORD_MS as f32;
                let rem_ms = board
                    .phase_ends_at
                    .map_or(krillion::ANTWOORD_MS, |e| (e - now).max(0));
                let frac = (rem_ms as f32 / total).clamp(0.0, 1.0);
                let secs = (rem_ms + 999) / 1000;
                let hot = rem_ms <= 5_000;
                Some(
                    div()
                        .mt(px(10.))
                        .ml(px(shake))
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
                        .into_any_element(),
                )
            }
            "feedback" => Some(
                feedback_body(&snap, board, self.plunge.is_none_or(|p| p.landed))
                    .into_any_element(),
            ),
            "done" => {
                let max_score = snap.s.krillion.max_score.max(krillion::MAX_SCORE);
                Some(done_hero(board, shown_score, max_score).into_any_element())
            }
            _ => None,
        };

        div()
            .flex()
            .flex_col()
            .child(top_bar)
            .child(ocean)
            .children(lower)
            .into_any_element()
    }
}

// ------------------------------------------------------------------ the dialog panels

pub fn dialog_title(k: &KrillionState) -> String {
    match &k.board {
        Some(board) if board.number > 0 => {
            format!("Krillion #{}", format::fmt_thousands(board.number))
        }
        _ => "Krillion".into(),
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
        "One dive per day. Scores sync automatically to the leaderboard when you finish.",
    ];
    div()
        .mt(px(12.))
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

fn answering_controls(
    snap: &AppSnapshot,
    k: &KrillionState,
    board: &KrillionBoard,
    input: &Entity<InputState>,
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
        .border_color(if k.error.is_some() {
            theme::DANGER
        } else if focused {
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

fn feedback_body(snap: &AppSnapshot, board: &KrillionBoard, landed: bool) -> Div {
    let Some(last) = board.results.last() else {
        return div();
    };
    if !landed {
        return div()
            .mt(px(12.))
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
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .text_color(theme::TEXT_MUTED)
                    .child("DESCENDING\u{2026}"),
            )
            .child(
                div()
                    .text_size(px(15.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::TEXT_STRONG)
                    .child(
                        last.answer
                            .clone()
                            .or_else(|| last.raw_answer.clone())
                            .unwrap_or_else(|| "Time's up".into()),
                    ),
            );
    }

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
        .child(
            div()
                .mt(px(10.))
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
                .mt(px(3.))
                .text_size(px(12.5))
                .text_color(theme::TEXT_MUTED)
                .line_height(relative(1.4))
                .child(last.prompt.clone()),
        )
        .child(
            div()
                .mt(px(10.))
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
                        "Surface \u{2014} view summary"
                    } else {
                        "Descend to next prompt"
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

fn done_hero(board: &KrillionBoard, shown_score: u16, max_score: u16) -> Div {
    let (band_tier, verdict) = krillion::eindband(board.total_score);
    let band_col = tier_colour(band_tier as u8);
    let clock = board
        .seconds
        .map(|s| format!(" \u{00b7} {}", format::fmt_clock(s)))
        .unwrap_or_default();

    div()
        .mt(px(10.))
        .p(px(12.))
        .rounded(theme::RADIUS_FIELD)
        .bg(theme::BG_WELL)
        .border_1()
        .border_color(theme::BORDER)
        .flex()
        .flex_col()
        .items_center()
        .gap(px(3.))
        .child(
            div()
                .font_family(theme::DISPLAY_FONT)
                .text_size(px(30.))
                .line_height(px(32.))
                .text_color(theme::TEXT_STRONG)
                .child(format!("{shown_score} / {max_score}")),
        )
        .child(
            div()
                .font_family(theme::MONO_FONT)
                .text_size(px(12.))
                .text_color(theme::TEXT_MUTED)
                .child(format!("{}{clock}", depth_str(shown_score))),
        )
        .child(
            div()
                .mt(px(3.))
                .text_size(px(12.5))
                .text_center()
                .text_color(band_col)
                .child(verdict),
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

fn done_breakdown(board: &KrillionBoard) -> Div {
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
        )
}

/// Everyone who finished today's dive, shown inside the dialog with spoiler protection
/// until you finish your own run.
fn today_dives(k: &KrillionState, spoilers: bool) -> Option<Div> {
    if k.today_results.is_empty() {
        return None;
    }
    let max_score = k.max_score.max(krillion::MAX_SCORE);
    let cards = div()
        .flex()
        .flex_wrap()
        .gap(px(6.))
        .children(k.today_results.iter().map(|r| {
            let won = r.won;
            div()
                .flex_1()
                .min_w(px(116.))
                .p(px(8.))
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
        }));

    Some(
        div()
            .mt(px(16.))
            .pt(px(10.))
            .border_t_1()
            .border_color(theme::BORDER)
            .child(section_label("Today's dives").mb(px(8.)))
            .child(cards)
            .when(!spoilers, |d| {
                d.child(
                    div()
                        .mt(px(7.))
                        .text_size(px(11.5))
                        .text_color(theme::TEXT_MUTED)
                        .child("Dive charts appear once you have finished your own dive."),
                )
            }),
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
                    "Nobody has finished a dive yet. A day with at least two divers is worth one point to whoever scores the highest, and on a tie to whoever was quickest.",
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

    let Some(board) = &k.board else {
        let mut lines = Vec::new();
        if let Some(e) = &k.error {
            lines.push(line(e.clone(), None, true));
        }
        lines.push(line(
            "Today's dive could not be fetched yet. FitCom retries automatically every 15 minutes, or you can try again right now.".into(),
            None,
            false,
        ));
        return div()
            .flex()
            .flex_col()
            .children(lines)
            .child(
                div().mt(px(12.)).child(
                    Btn::new("krl-retry", "Fetch today's dive")
                        .icon(Icon::Dive)
                        .kind(BtnKind::Primary)
                        .full_width()
                        .on_click(snap.app.listener(|app, _: &ClickEvent, _, _| {
                            commands::krillion_fetch(app.ui());
                        })),
                ),
            )
            .children(today_dives(k, false))
            .child(standings(k))
            .into_any_element();
    };

    let init_vol_pct = format::vol_pct(k.volume);
    let field = window.use_keyed_state(
        SharedString::from("krillion-field"),
        cx,
        |window, cx: &mut Context<KrillionField>| {
            let input =
                cx.new(|cx| InputState::new(window, cx).placeholder("Type one answer\u{2026}"));
            let volume_slider = cx.new(|_| {
                SliderState::new()
                    .min(0.)
                    .max(100.)
                    .step(1.)
                    .default_value(init_vol_pct as f32)
            });
            let volume_held = Rc::new(Cell::new(false));
            let type_pulse = Arc::new(AtomicU64::new(0));

            let app = snap.app.clone();
            let pulse = type_pulse.clone();
            let input_sub = cx.subscribe_in(
                &input,
                window,
                move |_, input, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => {
                        pulse.fetch_add(1, Ordering::Relaxed);
                    }
                    InputEvent::PressEnter { .. } => {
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
                    _ => {}
                },
            );

            let vol_app = snap.app.clone();
            let held = volume_held.clone();
            let vol_sub =
                cx.subscribe(&volume_slider, move |_, _, ev: &SliderEvent, cx| match ev {
                    SliderEvent::Change(v) => {
                        held.set(true);
                        let level = (v.end() / 100.0).clamp(0.0, 1.0);
                        if let Some(snap) = vol_app.snapshot(cx) {
                            commands::krillion_volume(&snap.ui, level);
                        }
                        cx.notify();
                    }
                    SliderEvent::Release(v) => {
                        held.set(false);
                        let level = (v.end() / 100.0).clamp(0.0, 1.0);
                        if level > 0.005 {
                            vol_app.update(cx, |app, _| {
                                app.v_mut().krillion_prev_volume = level;
                            });
                            krillion_sfx::play(KrillionSfx::VolumeTest, level);
                        }
                        if let Some(snap) = vol_app.snapshot(cx) {
                            commands::krillion_volume(&snap.ui, level);
                        }
                        cx.notify();
                    }
                });

            KrillionField {
                input,
                volume_slider,
                volume_held,
                volume_synced: init_vol_pct,
                type_pulse,
                last_answering: None,
                last_correction_seq: 0,
                last_error_seq: 0,
                _subs: vec![input_sub, vol_sub],
            }
        },
    );

    let (input, volume_slider, volume_held, type_pulse) = {
        let f = field.read(cx);
        (
            f.input.clone(),
            f.volume_slider.clone(),
            f.volume_held.clone(),
            f.type_pulse.clone(),
        )
    };

    // Keep the slider synced to engine state only when the engine value actually moves and
    // the thumb isn't being dragged (matches `members::MembersPane::slider` so releasing
    // the thumb never flashes back to the previous level).
    let engine_vol_pct = format::vol_pct(k.volume);
    let should_sync_slider = !volume_held.get() && field.read(cx).volume_synced != engine_vol_pct;
    if should_sync_slider {
        field.update(cx, |f, _| f.volume_synced = engine_vol_pct);
        volume_slider.update(cx, |s, cx| s.set_value(engine_vol_pct as f32, window, cx));
    }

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

    let stage = window.use_keyed_state(SharedString::from("krillion-stage"), cx, |_, _| {
        KrillionStage::new(
            snap.app.clone(),
            input.clone(),
            volume_slider.clone(),
            type_pulse.clone(),
        )
    });
    stage.update(cx, |s, cx| s.keep_ticking(cx));

    let extra: Option<AnyElement> = match board.phase.as_str() {
        "intro" => Some(intro_view(snap, board).into_any_element()),
        "preview" => {
            Some(prompt_box(board.current_prompt.as_deref().unwrap_or("")).into_any_element())
        }
        "answering" => {
            Some(answering_controls(snap, k, board, &input, window, cx).into_any_element())
        }
        "feedback" => None,
        _ => Some(done_breakdown(board).into_any_element()),
    };

    let show_standings = matches!(board.phase.as_str(), "intro" | "done");
    let show_spoilers = board.finished || board.phase == "done";
    div()
        .flex()
        .flex_col()
        .child(stage)
        .children(extra)
        .when_some(
            show_standings
                .then(|| today_dives(k, show_spoilers))
                .flatten(),
            |d, block| d.child(block),
        )
        .when(show_standings, |d| d.child(standings(k)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn result_line_formats_cleanly() {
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

    #[test]
    fn tier_depths_are_strictly_increasing() {
        let ordered = [
            Tier::Miss,
            Tier::Plankton,
            Tier::TooClever,
            Tier::Schooler,
            Tier::Rare,
            Tier::DeepCut,
            Tier::Krillion,
        ];
        for pair in ordered.windows(2) {
            assert!(
                tier_depth(pair[0]) < tier_depth(pair[1]),
                "{:?} should be shallower than {:?}",
                pair[0],
                pair[1]
            );
        }
    }

    #[test]
    fn depth_gauge_matches_tier_gates() {
        assert_eq!(depth_y_to_meters(0.08), 0);
        for &(tier, _, y) in &DEPTH_LINES {
            assert_eq!(
                depth_y_to_meters(y),
                u32::from(tier.standaard_score()) * krillion::METER_PER_PUNT,
                "gate mismatch for {:?}",
                tier
            );
        }
    }
}
