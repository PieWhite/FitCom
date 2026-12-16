//! Synthesized ocean, sonar, and plunge sound effects for daily Krillion.
//!
//! Built in pure Rust at 48 kHz mono and played through [`crate::geluid::speel_samples`]
//! (Windows `PlaySoundW` in memory / macOS `afplay`), so there are zero audio asset files
//! and zero extra dependencies. Each plunge cue is timed to match [`plunge_duration_ms`]
//! so every tier-gate chirp and landing boom lines up with the visual diver on screen.

use crate::geluid::{self, DOEL_LUIDHEID, SAMPLERATE};
use crate::krillion::Tier;
use std::sync::OnceLock;

/// Shared duration (ms) of the choreographed plunge animation and its matching audio cue.
/// Deliberately unhurried so you feel the suspense of breaking through each ocean layer.
pub const fn plunge_duration_ms(tier: Tier) -> u32 {
    match tier {
        Tier::Miss => 1_050,
        Tier::Plankton => 1_050,
        Tier::TooClever => 1_400,
        Tier::Schooler => 1_650,
        Tier::Rare => 2_150,
        Tier::DeepCut => 2_550,
        Tier::Krillion => 3_000,
    }
}

/// Every sound cue Krillion plays during a dive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KrillionSfx {
    /// Starting the dive or descending to the next prompt.
    Descend,
    /// Submitting an answer (`Dive` / Enter).
    Submit,
    /// Answer rejected or spelling error.
    Reject,
    /// Urgency sonar double-blip during the final 5 seconds.
    Tick,
    /// Soft sonar bubble blip played when adjusting the Krillion volume slider.
    VolumeTest,
    /// Seamless plunge + tier-gate chirps + landing reveal for a round outcome.
    Plunge(Tier),
    /// Surfacing from round 7 to the final dive summary.
    Surface,
}

impl KrillionSfx {
    pub const ALL: [Self; 13] = [
        Self::Descend,
        Self::Submit,
        Self::Reject,
        Self::Tick,
        Self::VolumeTest,
        Self::Plunge(Tier::Miss),
        Self::Plunge(Tier::Plankton),
        Self::Plunge(Tier::TooClever),
        Self::Plunge(Tier::Schooler),
        Self::Plunge(Tier::Rare),
        Self::Plunge(Tier::DeepCut),
        Self::Plunge(Tier::Krillion),
        Self::Surface,
    ];

    fn slot(self) -> usize {
        Self::ALL.iter().position(|c| *c == self).unwrap_or(0)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Descend => "krillion-descend",
            Self::Submit => "krillion-submit",
            Self::Reject => "krillion-reject",
            Self::Tick => "krillion-tick",
            Self::VolumeTest => "krillion-volume-test",
            Self::Plunge(Tier::Miss) => "krillion-miss",
            Self::Plunge(Tier::Plankton) => "krillion-plankton",
            Self::Plunge(Tier::TooClever) => "krillion-tooclever",
            Self::Plunge(Tier::Schooler) => "krillion-schooler",
            Self::Plunge(Tier::Rare) => "krillion-rare",
            Self::Plunge(Tier::DeepCut) => "krillion-deepcut",
            Self::Plunge(Tier::Krillion) => "krillion-krillion",
            Self::Surface => "krillion-surface",
        }
    }

    /// Relative loudness multiplier compared to `DOEL_LUIDHEID`.
    fn weight(self) -> f32 {
        match self {
            Self::Tick => 0.72,
            Self::VolumeTest => 0.75,
            Self::Submit => 0.80,
            Self::Reject => 0.90,
            Self::Plunge(Tier::Krillion) => 1.12,
            Self::Plunge(Tier::DeepCut | Tier::Rare) => 1.00,
            _ => 0.92,
        }
    }
}

/// Play a Krillion SFX cue at `volume` (`0.0..=1.0`). Non-blocking and cached after first use.
pub fn play(sfx: KrillionSfx, volume: f32) {
    if volume <= 0.0 {
        return;
    }
    geluid::speel_samples(cached(sfx), volume, sfx.name());
}

fn cached(sfx: KrillionSfx) -> &'static [f32] {
    static CACHE: [OnceLock<Vec<f32>>; KrillionSfx::ALL.len()] =
        [const { OnceLock::new() }; KrillionSfx::ALL.len()];
    CACHE[sfx.slot()].get_or_init(|| synth(sfx))
}

// ------------------------------------------------------------------ synthesis primitives

#[derive(Clone, Copy)]
enum Wave {
    Sine,
    /// Softened triangle wave (first three odd harmonics) so high notes stay warm without
    /// aliasing.
    Triangle,
}

fn ms(t_ms: u32) -> usize {
    (u64::from(SAMPLERATE) * u64::from(t_ms) / 1000) as usize
}

fn raised_cosine(i: usize, len: usize) -> f32 {
    if i >= len {
        return 1.0;
    }
    0.5 - 0.5 * (std::f32::consts::PI * i as f32 / len as f32).cos()
}

fn sample_wave(wave: Wave, phase: f32) -> f32 {
    match wave {
        Wave::Sine => phase.sin(),
        Wave::Triangle => {
            0.810_569_5 * (phase.sin() - (3.0 * phase).sin() / 9.0 + (5.0 * phase).sin() / 25.0)
        }
    }
}

fn ensure_len(buf: &mut Vec<f32>, end: usize) {
    if buf.len() < end {
        buf.resize(end, 0.0);
    }
}

/// Add one oscillator voice with optional exponential frequency glide (`f0` -> `f1`),
/// optional single-pole lowpass (`lp_hz`), smooth attack (`attack_ms`), and exponential
/// decay to exact zero at the tail.
#[allow(clippy::too_many_arguments)]
fn add_tone(
    buf: &mut Vec<f32>,
    wave: Wave,
    delay_ms: u32,
    dur_ms: u32,
    f0: f32,
    f1: Option<f32>,
    peak: f32,
    attack_ms: u32,
    lp_hz: Option<f32>,
) {
    let start = ms(delay_ms);
    let len = ms(dur_ms);
    if len == 0 {
        return;
    }
    ensure_len(buf, start + len);
    let attack = ms(attack_ms).max(1).min(len);
    let release = ms(28).max(1).min(len);
    let dur_s = (dur_ms as f32 / 1000.0).max(0.001);
    let f1 = f1.unwrap_or(f0).max(1.0);
    let ratio = (f1 / f0.max(1.0)).max(1e-4);
    let lp_a = lp_hz.map(|fc| 1.0 - (-std::f32::consts::TAU * fc / SAMPLERATE as f32).exp());

    let mut phase = 0.0f32;
    let mut lp_state = 0.0f32;
    for i in 0..len {
        let u = i as f32 / len as f32;
        let hz = f0 * ratio.powf(u);
        phase += std::f32::consts::TAU * hz / SAMPLERATE as f32;
        let mut s = sample_wave(wave, phase);
        if let Some(a) = lp_a {
            lp_state += a * (s - lp_state);
            s = lp_state;
        }
        let t = i as f32 / SAMPLERATE as f32;
        let decay = (-5.8 * t / dur_s).exp();
        let over = len - i;
        let tail = if over < release {
            raised_cosine(over, release)
        } else {
            1.0
        };
        let env = raised_cosine(i, attack) * decay * tail;
        buf[start + i] += s * peak * env;
    }
}

/// Add filtered deterministic noise with an optional exponential lowpass cutoff sweep
/// (`lp0` -> `lp1`) and optional highpass (`hp_hz`), creating authentic underwater rushes,
/// splashes, and trench shimmer.
#[allow(clippy::too_many_arguments)]
fn add_noise(
    buf: &mut Vec<f32>,
    delay_ms: u32,
    dur_ms: u32,
    lp0: f32,
    lp1: Option<f32>,
    hp_hz: Option<f32>,
    peak: f32,
    attack_ms: u32,
    seed: u32,
) {
    let start = ms(delay_ms);
    let len = ms(dur_ms);
    if len == 0 {
        return;
    }
    ensure_len(buf, start + len);
    let attack = ms(attack_ms).max(1).min(len);
    let release = ms(40).max(1).min(len);
    let dur_s = (dur_ms as f32 / 1000.0).max(0.001);
    let lp1 = lp1.unwrap_or(lp0).max(40.0);
    let ratio = (lp1 / lp0.max(40.0)).max(1e-4);
    let hp_a = hp_hz.map(|fc| (-std::f32::consts::TAU * fc / SAMPLERATE as f32).exp());

    let mut state = seed;
    let (mut y1, mut y2) = (0.0f32, 0.0f32);
    let (mut hp_x_prev, mut hp_y) = (0.0f32, 0.0f32);
    let mut raw = Vec::with_capacity(len);
    for i in 0..len {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let x = (state >> 8) as f32 / 8_388_608.0 - 1.0;
        let u = i as f32 / len as f32;
        let fc = lp0 * ratio.powf(u);
        let a = 1.0 - (-std::f32::consts::TAU * fc / SAMPLERATE as f32).exp();
        y1 += a * (x - y1);
        y2 += a * (y1 - y2);
        let out = if let Some(ha) = hp_a {
            hp_y = ha * (hp_y + y2 - hp_x_prev);
            hp_x_prev = y2;
            hp_y
        } else {
            y2
        };
        raw.push(out);
    }

    let max_abs = raw.iter().fold(0.0f32, |m, s| m.max(s.abs())).max(1e-9);
    for (i, s) in raw.into_iter().enumerate() {
        let t = i as f32 / SAMPLERATE as f32;
        let decay = (-4.0 * t / dur_s).exp();
        let over = len - i;
        let tail = if over < release {
            raised_cosine(over, release)
        } else {
            1.0
        };
        let env = raised_cosine(i, attack) * decay * tail;
        buf[start + i] += (s / max_abs) * peak * env;
    }
}

/// Add a crisp ascending triangle ping as the diver crosses a depth gate.
fn add_tierline(buf: &mut Vec<f32>, delay_ms: u32, pitch_mult: f32) {
    add_tone(
        buf,
        Wave::Triangle,
        delay_ms,
        105,
        740.0 * pitch_mult,
        Some(1480.0 * pitch_mult),
        0.16,
        3,
        Some(3000.0),
    );
}

// ------------------------------------------------------------------ cue recipes

fn synth(sfx: KrillionSfx) -> Vec<f32> {
    let mut buf = Vec::new();
    match sfx {
        KrillionSfx::Descend => {
            add_noise(
                &mut buf,
                0,
                1250,
                2000.0,
                Some(220.0),
                None,
                0.16,
                18,
                0xA1B2_C3D4,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                1300,
                112.0,
                Some(46.0),
                0.30,
                14,
                None,
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                0,
                560,
                784.0,
                None,
                0.14,
                6,
                Some(3000.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                240,
                800,
                523.25,
                None,
                0.14,
                6,
                Some(3000.0),
            );
        }
        KrillionSfx::Submit => {
            add_tone(&mut buf, Wave::Sine, 0, 190, 1150.0, None, 0.22, 3, None);
        }
        KrillionSfx::Reject => {
            add_noise(&mut buf, 0, 260, 420.0, None, None, 0.22, 4, 0x55AA_1234);
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                420,
                150.0,
                Some(58.0),
                0.26,
                4,
                Some(700.0),
            );
        }
        KrillionSfx::Tick => {
            add_tone(&mut buf, Wave::Sine, 0, 80, 880.0, None, 0.20, 3, None);
            add_tone(&mut buf, Wave::Sine, 130, 60, 880.0, None, 0.08, 3, None);
        }
        KrillionSfx::VolumeTest => {
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                150,
                320.0,
                Some(740.0),
                0.20,
                4,
                Some(2400.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                80,
                220,
                784.0,
                None,
                0.13,
                4,
                Some(2800.0),
            );
        }
        KrillionSfx::Plunge(Tier::Miss) => {
            // Brief start, sputter, then slow disappointed dive & dull surface pop at ~1.05s.
            add_noise(
                &mut buf,
                0,
                650,
                650.0,
                Some(260.0),
                None,
                0.12,
                16,
                0xDEAD_BEEF,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                280,
                920,
                220.0,
                Some(50.0),
                0.26,
                10,
                None,
            );
            add_noise(&mut buf, 920, 460, 380.0, None, None, 0.16, 10, 0xBEEF_CAFE);
        }
        KrillionSfx::Plunge(Tier::Plankton) => {
            // Lazy sunlit bob down to Plankton (1.05s) + soft bubble blub on landing.
            add_noise(
                &mut buf,
                0,
                1050,
                1100.0,
                Some(340.0),
                None,
                0.13,
                20,
                0x1111_2222,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                950,
                240.0,
                Some(130.0),
                0.10,
                15,
                None,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                980,
                320,
                140.0,
                Some(70.0),
                0.26,
                6,
                Some(600.0),
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                1060,
                150,
                280.0,
                Some(720.0),
                0.18,
                4,
                Some(2200.0),
            );
        }
        KrillionSfx::Plunge(Tier::TooClever) => {
            // Crosses Plankton (~650ms), then shudders into the Too Clever trap at 1.40s.
            add_noise(
                &mut buf,
                0,
                1400,
                1200.0,
                Some(260.0),
                None,
                0.14,
                18,
                0x3333_4444,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                1300,
                260.0,
                Some(95.0),
                0.11,
                15,
                None,
            );
            add_tierline(&mut buf, 620, 1.0);
            add_tone(
                &mut buf,
                Wave::Sine,
                1340,
                300,
                145.0,
                Some(68.0),
                0.28,
                6,
                Some(600.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                1380,
                210,
                466.16,
                Some(415.30),
                0.17,
                4,
                Some(2400.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                1540,
                290,
                349.23,
                Some(311.13),
                0.16,
                4,
                Some(2200.0),
            );
        }
        KrillionSfx::Plunge(Tier::Schooler) => {
            // Smooth dive crossing Plankton (~650ms) and Too Clever (~920ms), landing at 1.65s.
            add_noise(
                &mut buf,
                0,
                1650,
                1450.0,
                Some(220.0),
                None,
                0.15,
                22,
                0x5555_6666,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                1600,
                290.0,
                Some(72.0),
                0.11,
                18,
                None,
            );
            add_tierline(&mut buf, 630, 1.0);
            add_tierline(&mut buf, 920, 1.12);
            add_tone(
                &mut buf,
                Wave::Sine,
                1620,
                560,
                88.0,
                Some(46.0),
                0.34,
                6,
                None,
            );
            add_noise(
                &mut buf,
                1640,
                480,
                780.0,
                Some(200.0),
                None,
                0.14,
                8,
                0x6666_7777,
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                1730,
                520,
                523.25,
                None,
                0.14,
                6,
                Some(2800.0),
            );
        }
        KrillionSfx::Plunge(Tier::Rare) => {
            // Suspenseful descent crossing 3 gates (680, 950, 1360ms), booming Rare landing at 2.15s.
            add_noise(
                &mut buf,
                0,
                2150,
                1500.0,
                Some(190.0),
                None,
                0.15,
                24,
                0x7777_8888,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                2100,
                300.0,
                Some(62.0),
                0.11,
                20,
                None,
            );
            add_tierline(&mut buf, 670, 1.0);
            add_tierline(&mut buf, 940, 1.12);
            add_tierline(&mut buf, 1360, 1.25);
            add_tone(
                &mut buf,
                Wave::Sine,
                2120,
                680,
                78.0,
                Some(44.0),
                0.36,
                6,
                None,
            );
            add_noise(
                &mut buf,
                2140,
                600,
                920.0,
                Some(190.0),
                None,
                0.16,
                8,
                0x8888_9999,
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                2230,
                460,
                523.25,
                None,
                0.15,
                5,
                Some(3200.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                2360,
                620,
                783.99,
                None,
                0.16,
                5,
                Some(3400.0),
            );
        }
        KrillionSfx::Plunge(Tier::DeepCut) => {
            // Deep trench descent crossing 4 gates (710, 970, 1320, 1740ms), emerald landing at 2.55s.
            add_noise(
                &mut buf,
                0,
                2550,
                1550.0,
                Some(165.0),
                None,
                0.16,
                28,
                0x9999_AAAA,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                2500,
                315.0,
                Some(56.0),
                0.11,
                22,
                None,
            );
            add_tierline(&mut buf, 700, 1.0);
            add_tierline(&mut buf, 960, 1.12);
            add_tierline(&mut buf, 1310, 1.25);
            add_tierline(&mut buf, 1730, 1.40);
            add_tone(
                &mut buf,
                Wave::Sine,
                2520,
                780,
                72.0,
                Some(40.0),
                0.38,
                8,
                None,
            );
            add_noise(
                &mut buf,
                2540,
                720,
                980.0,
                Some(180.0),
                None,
                0.17,
                8,
                0xAAAA_BBBB,
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                2630,
                480,
                987.77,
                None,
                0.15,
                5,
                Some(4000.0),
            );
            add_tone(
                &mut buf,
                Wave::Triangle,
                2780,
                740,
                1318.51,
                None,
                0.17,
                5,
                Some(4200.0),
            );
        }
        KrillionSfx::Plunge(Tier::Krillion) => {
            // Full 3-second trench-floor cinematic! Crosses ALL FIVE gates, then golden climax at 3.00s.
            add_noise(
                &mut buf,
                0,
                3000,
                1650.0,
                Some(150.0),
                None,
                0.16,
                30,
                0xBBBB_CCCC,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                2950,
                325.0,
                Some(52.0),
                0.10,
                24,
                None,
            );
            add_tierline(&mut buf, 760, 1.0);
            add_tierline(&mut buf, 1020, 1.12);
            add_tierline(&mut buf, 1380, 1.25);
            add_tierline(&mut buf, 1770, 1.40);
            add_tierline(&mut buf, 2210, 1.58);
            // Thunderous trench impact + golden G-major arpeggio + high shimmer!
            add_tone(
                &mut buf,
                Wave::Sine,
                2960,
                1400,
                62.0,
                Some(38.0),
                0.38,
                10,
                None,
            );
            for (idx, freq) in [784.0f32, 987.77, 1174.66, 1567.98].into_iter().enumerate() {
                add_tone(
                    &mut buf,
                    Wave::Triangle,
                    3000 + idx as u32 * 155,
                    860,
                    freq,
                    None,
                    0.16,
                    6,
                    Some(3600.0),
                );
            }
            add_noise(
                &mut buf,
                3200,
                1450,
                2600.0,
                None,
                Some(1200.0),
                0.08,
                40,
                0xCCCC_DDDD,
            );
        }
        KrillionSfx::Surface => {
            // Unhurried buoyant rise back to the surface + warm C-major shimmer chord.
            add_noise(
                &mut buf,
                0,
                1950,
                260.0,
                Some(3200.0),
                None,
                0.16,
                35,
                0xDDDD_EEEE,
            );
            add_tone(
                &mut buf,
                Wave::Sine,
                0,
                1850,
                78.0,
                Some(620.0),
                0.13,
                30,
                None,
            );
            for (idx, freq) in [523.25f32, 659.25, 783.99, 1046.50].into_iter().enumerate() {
                add_tone(
                    &mut buf,
                    Wave::Triangle,
                    1250 + idx as u32 * 95,
                    700,
                    freq,
                    None,
                    0.11,
                    10,
                    Some(3400.0),
                );
            }
        }
    }

    if let Some(first) = buf.first_mut() {
        *first = 0.0;
    }
    geluid::normaliseer(&mut buf, DOEL_LUIDHEID * sfx.weight());
    buf
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_krillion_cue_is_non_empty_and_click_free() {
        for sfx in KrillionSfx::ALL {
            let sm = cached(sfx);
            assert!(sm.len() > 2000, "{} too short: {}", sfx.name(), sm.len());
            assert_eq!(sm[0], 0.0, "{} starts with a click", sfx.name());
            assert!(
                sm[sm.len() - 1].abs() < 0.005,
                "{} ends on {} (click)",
                sfx.name(),
                sm[sm.len() - 1]
            );
            let peak = sm.iter().fold(0.0f32, |m, s| m.max(s.abs()));
            assert!(
                peak > 0.02 && peak <= 0.61,
                "{} unexpected peak {peak}",
                sfx.name()
            );
        }
    }
}
