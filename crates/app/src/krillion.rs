//! Het Krillion-spel van de dag, plus het scorebord over alle dagen.
//!
//! # Waarom hier een verbinding buiten het tailnet gelegd wordt
//!
//! Net als bij `crate::wordle` is dit een bewuste uitzondering op invariant 1 (nul servers):
//! de zeven dagelijkse vragen én de beoordeling van de antwoorden (zeldzaamheidstiers) leven
//! bij `krillion.io`. Zonder die bron is het een ander spel dan de dagelijkse Krillion waar de
//! peers samen over praten.
//!
//! Wat de uitzondering zo klein mogelijk houdt:
//!
//! - **Geen account, geen sleutel, geen FitCom-identiteit.** `GET https://krillion.io/api/today`
//!   haalt één keer per dag de zeven vragen op (daarna van schijf). Bij het indienen van een
//!   antwoord gaat alleen een `POST https://krillion.io/api/submit` met een willekeurige lokale
//!   UUID (nooit je `PeerId`) en je getypte antwoord.
//! - **Iedere peer haalt en speelt zelf.** Over de mesh reizen nooit vragen of antwoorden —
//!   alleen de einduitslag (`OpKind::KrillionResult`: score, 7-cijferig tierpatroon en duur) en
//!   optioneel de handmatige kaart-op (`OpKind::KrillionCard`).
//! - **Alle HTTP zit in de motor**, net als bij `crate::wordle` en `crate::youtube`: het
//!   venster legt nooit zelf een verbinding naar buiten.
//! - **Mislukt het, dan is er die dag geen kaart** en werkt de rest van de app door
//!   (invariant 7: offline is normaal).
//!
//! # De dag wisselt om middernacht Eastern Time (`resetsAt`)
//!
//! `krillion.io` schakelt om 00:00 `America/New_York` over naar een nieuwe dag en weigert
//! inzendingen op een verlopen dag met HTTP 403. Daarom is de `date` uit `/api/today` de
//! sleutel van alles hieronder (als `YYYYMMDD`, net als bij Wordle), en bewaart elke dag zijn
//! `resets_at`-tijdstip zodat de app weet wanneer het tijd is om de volgende duik op te halen.

use anyhow::{ensure, Context, Result};
use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, TimeZone, Utc, Weekday};
use fitcom_proto::PeerId;
use fitcom_store::KrillionEntry;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Aantal vragen per dagelijkse duik.
pub const RONDEN: usize = 7;
/// Maximale score per dag (7 × 100 punten = 7.000 meter diepte).
pub const MAX_SCORE: u16 = 700;
/// Elke punt staat voor 10 meter diepte.
pub const METER_PER_PUNT: u32 = 10;
/// Wachttijd om de vraag te lezen voordat de 25-secondenklok start.
pub const PREVIEW_MS: i64 = 3_000;
/// Antwoordtijd per vraag, gelijk aan krillion.io.
pub const ANTWOORD_MS: i64 = 25_000;
/// Maximale lengte van een antwoord, gelijk aan krillion.io (`MAX_ANSWER_LENGTH`).
pub const MAX_ANTWOORD_LEN: usize = 256;
/// Korte respijtijd nadat de klok op nul staat, zodat een auto-inzending uit het venster
/// (van tekst die de speler net getypt had) nog kan landen voordat de motor zelf een misser
/// boekt.
const VERLOOP_GRACE_MS: i64 = 1_500;

/// Hoe lang we wachten voordat we `/api/today` opnieuw proberen.
const HERPROBEER: Duration = Duration::from_secs(15 * 60);

const ENDPOINT: &str = "https://krillion.io";
const MAX_ANTWOORD_BYTES: u64 = 64 * 1024;
const TIMEOUT: Duration = Duration::from_secs(10);
const VERBIND_TIMEOUT: Duration = Duration::from_secs(5);

/// Zeldzaamheidslaag van één antwoord. De cijfers `0..=6` zijn het wire-formaat van
/// `OpKind::KrillionResult::pattern` — niet veranderen zonder het patroon mee te verhuizen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum Tier {
    Miss = 0,
    Plankton = 1,
    TooClever = 2,
    Schooler = 3,
    Rare = 4,
    DeepCut = 5,
    Krillion = 6,
}

impl Tier {
    pub fn van_api(id: &str) -> Option<Self> {
        match id {
            "plankton" => Some(Self::Plankton),
            "tooclever" => Some(Self::TooClever),
            "schooler" => Some(Self::Schooler),
            "rare" => Some(Self::Rare),
            "deepcut" => Some(Self::DeepCut),
            "krillion" => Some(Self::Krillion),
            _ => None,
        }
    }

    pub fn van_code(code: u8) -> Self {
        match code {
            1 => Self::Plankton,
            2 => Self::TooClever,
            3 => Self::Schooler,
            4 => Self::Rare,
            5 => Self::DeepCut,
            6 => Self::Krillion,
            _ => Self::Miss,
        }
    }

    pub fn cijfer(self) -> char {
        match self {
            Self::Miss => '0',
            Self::Plankton => '1',
            Self::TooClever => '2',
            Self::Schooler => '3',
            Self::Rare => '4',
            Self::DeepCut => '5',
            Self::Krillion => '6',
        }
    }

    pub fn standaard_score(self) -> u16 {
        match self {
            Self::Miss => 0,
            Self::Plankton => 10,
            Self::TooClever => 15,
            Self::Schooler => 30,
            Self::Rare => 60,
            Self::DeepCut => 85,
            Self::Krillion => 100,
        }
    }

    pub fn naam(self) -> &'static str {
        match self {
            Self::Miss => "Miss",
            Self::Plankton => "Plankton",
            Self::TooClever => "Too Clever",
            Self::Schooler => "Schooler",
            Self::Rare => "Rare",
            Self::DeepCut => "Deep Cut",
            Self::Krillion => "One in a Krillion",
        }
    }

    pub fn omschrijving(self) -> &'static str {
        match self {
            Self::Miss => "No valid answer in time.",
            Self::Plankton => "The answer everyone blurts out.",
            Self::TooClever => "A famously \"obscure\" pick. Everyone reaches for it.",
            Self::Schooler => "Solid \u{2014} swims with the school.",
            Self::Rare => "Genuinely uncommon. Nice pull.",
            Self::DeepCut => "True obscurity. Few go this deep.",
            Self::Krillion => "The designated gem. Trench floor.",
        }
    }
}

/// De eindbeoordeling die bij een totaalscore hoort, rechtstreeks uit `krillion.io`.
pub fn eindband(score: u16) -> (Tier, &'static str) {
    match score {
        450.. => (Tier::Krillion, "One in a krillion. Trench dweller. Absurd."),
        351..=449 => (Tier::DeepCut, "Deep cut. Seriously deep dive."),
        251..=350 => (Tier::Rare, "Rare. Below the thermocline. Nice."),
        151..=250 => (Tier::Schooler, "Schooler. Swimming with the school."),
        _ => (Tier::Plankton, "Plankton. Plenty of ocean left down there."),
    }
}

/// Eén vraag van de dag.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Vraag {
    pub id: String,
    pub tekst: String,
}

/// Eén dagelijkse duik zoals `krillion.io/api/today` hem uitgeeft.
#[derive(Debug, Clone)]
pub struct Duik {
    /// `date` als `YYYYMMDD` — de sleutel van alles hieronder en van de op.
    pub dag: u32,
    /// `YYYY-MM-DD` zoals `krillion.io/api/submit` hem terug wil zien.
    pub datum: String,
    /// Het dagnummer (`dayNumber`), bijv. `154`.
    pub nummer: u32,
    /// UTC-millis waarop de volgende duik live gaat (`resetsAt`).
    pub resets_at: i64,
    pub vragen: Vec<Vraag>,
}

/// De afgeronde uitslag van één ronde op schijf.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RondeUitslag {
    pub vraag_id: String,
    pub vraag_tekst: String,
    #[serde(default)]
    pub invoer: Option<String>,
    #[serde(default)]
    pub antwoord: Option<String>,
    pub tier: Tier,
    pub score: u16,
    #[serde(default)]
    pub quip: Option<String>,
}

/// In welke stap van de duik de speler zit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "fase", rename_all = "lowercase")]
pub enum Fase {
    Intro,
    Preview { ronde: usize, eindigt_op: i64 },
    Beantwoorden { ronde: usize, eindigt_op: i64 },
    Feedback { ronde: usize },
    Klaar,
}

impl Fase {
    pub fn tag(self) -> u8 {
        match self {
            Self::Intro => 0,
            Self::Preview { .. } => 1,
            Self::Beantwoorden { .. } => 2,
            Self::Feedback { .. } => 3,
            Self::Klaar => 4,
        }
    }

    pub fn naam(self) -> &'static str {
        match self {
            Self::Intro => "intro",
            Self::Preview { .. } => "preview",
            Self::Beantwoorden { .. } => "answering",
            Self::Feedback { .. } => "feedback",
            Self::Klaar => "done",
        }
    }

    pub fn eindigt_op(self) -> Option<i64> {
        match self {
            Self::Preview { eindigt_op, .. } | Self::Beantwoorden { eindigt_op, .. } => {
                Some(eindigt_op)
            }
            _ => None,
        }
    }
}

/// Wat er van één dag op schijf staat: vragen, fase, eigen antwoorden en tijden.
/// Puur lokaal, nooit op de draad.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Dag {
    datum: String,
    nummer: u32,
    resets_at: i64,
    run_id: String,
    vragen: Vec<Vraag>,
    fase: Fase,
    #[serde(default)]
    resultaten: Vec<RondeUitslag>,
    #[serde(default)]
    begonnen: Option<i64>,
    #[serde(default)]
    seconden: Option<u32>,
}

impl Dag {
    /// Alle vragen beantwoord (ook als ronde 7 nog op het feedbackscherm staat).
    fn afgerond(&self) -> bool {
        !self.vragen.is_empty() && self.resultaten.len() >= self.vragen.len()
    }

    fn totaal_score(&self) -> u16 {
        self.resultaten
            .iter()
            .fold(0u16, |acc, r| acc.saturating_add(r.score))
    }

    fn patroon(&self) -> String {
        self.resultaten.iter().map(|r| r.tier.cijfer()).collect()
    }

    /// Zorgt dat een opgeslagen fase klopt met `nu_ms` (bijv. na een herstart midden in een
    /// ronde). Levert `true` op als er iets verschoof en dus op schijf bewaard hoort te worden.
    fn herstel_klok(&mut self, nu_ms: i64, bezig: bool, met_grace: bool) -> (bool, bool) {
        let mut gewijzigd = false;
        let mut zojuist_afgerond = false;

        if let Fase::Preview { ronde, eindigt_op } = self.fase {
            if nu_ms >= eindigt_op {
                self.fase = Fase::Beantwoorden {
                    ronde,
                    eindigt_op: eindigt_op + ANTWOORD_MS,
                };
                gewijzigd = true;
            }
        }

        if let Fase::Beantwoorden { ronde, eindigt_op } = self.fase {
            let grens = if met_grace {
                eindigt_op + VERLOOP_GRACE_MS
            } else {
                eindigt_op
            };
            if !bezig && nu_ms >= grens {
                zojuist_afgerond = self.boek_misser(ronde, None, None, nu_ms);
                gewijzigd = true;
            }
        }

        (gewijzigd, zojuist_afgerond)
    }

    fn boek_ronde(&mut self, ronde: usize, uitslag: RondeUitslag, nu_ms: i64) -> bool {
        if self.resultaten.len() != ronde {
            return false;
        }
        self.resultaten.push(uitslag);
        self.fase = Fase::Feedback { ronde };
        if self.afgerond() {
            let begonnen = self.begonnen.unwrap_or(nu_ms);
            let sec = ((nu_ms - begonnen).max(0) / 1000).min(u32::MAX as i64) as u32;
            self.seconden = Some(sec);
            return true;
        }
        false
    }

    fn boek_misser(
        &mut self,
        ronde: usize,
        invoer: Option<String>,
        quip: Option<String>,
        nu_ms: i64,
    ) -> bool {
        let Some(vraag) = self.vragen.get(ronde).cloned() else {
            self.fase = Fase::Klaar;
            return false;
        };
        self.boek_ronde(
            ronde,
            RondeUitslag {
                vraag_id: vraag.id,
                vraag_tekst: vraag.tekst,
                invoer,
                antwoord: None,
                tier: Tier::Miss,
                score: 0,
                quip,
            },
            nu_ms,
        )
    }
}

/// Standaardvolume voor de geluidseffecten van Krillion (`0.0..=1.0`).
pub const STANDAARD_VOLUME: f32 = 0.7;

fn default_volume() -> f32 {
    STANDAARD_VOLUME
}

/// De inhoud van `<data>/krillion.json`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct OpSchijf {
    #[serde(default)]
    speler_id: String,
    #[serde(default = "default_volume")]
    volume: f32,
    #[serde(default)]
    dagen: BTreeMap<u32, Dag>,
}

/// Het bord van de huidige dag, zoals de motor het naar de UI stuurt.
/// Toekomstige vragen zitten hier niet in — alleen de huidige vraag en afgeronde rondes.
#[derive(Debug, Clone)]
pub struct Bord {
    pub dag: u32,
    pub nummer: u32,
    pub totaal_ronden: usize,
    pub fase: Fase,
    /// Index (0-based) van de actieve ronde tijdens Preview / Beantwoorden / Feedback.
    pub ronde: usize,
    /// De tekst van de huidige vraag (alleen tijdens Preview / Beantwoorden / Feedback).
    pub huidige_vraag: Option<String>,
    pub resultaten: Vec<RondeUitslag>,
    pub totaal_score: u16,
    /// Alle vragen beantwoord (ook als ronde 7 nog op Feedback staat).
    pub afgerond: bool,
    pub seconden: Option<u32>,
}

/// Een afgeronde duik die de oplog in moet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voltooid {
    pub dag: u32,
    pub score: u16,
    pub patroon: String,
    pub seconden: Option<u32>,
}

/// Alles wat de blocking HTTP-taak nodig heeft voor `POST /api/submit`.
#[derive(Debug, Clone)]
pub struct InzendingVerzoek {
    pub dag: u32,
    pub datum: String,
    pub ronde: usize,
    pub vraag_id: String,
    pub invoer: String,
    pub preview_correction: bool,
    pub definitief: bool,
    pub speler_id: String,
    pub run_id: String,
}

/// Wat `POST /api/submit` teruggeeft.
#[derive(Debug, Clone)]
pub enum IndieningUitkomst {
    Geaccepteerd {
        antwoord: String,
        tier: Tier,
        score: u16,
        quip: Option<String>,
    },
    Correctie(String),
    Afgewezen {
        reden: Option<String>,
        controleer_spelling: bool,
    },
    /// HTTP 403: de duik is over middernacht ET heengegaan en kan niet meer scoren.
    Verlopen,
    NetwerkFout,
}

/// Wat de motor na het verwerken van een inzending nog moet doen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InzendingGevolg {
    Verder,
    Klaar(Voltooid),
    /// De duik is verlopen (HTTP 403): motor moet de nieuwe dag ophalen.
    Verlopen,
}

/// Alles wat deze pc over Krillion weet.
pub struct Krillion {
    pad: PathBuf,
    speler_id: String,
    dagen: BTreeMap<u32, Dag>,
    laatste_poging: Option<Instant>,
    /// Melding onder het invoerveld of in het nog-niet-geladen scherm.
    pub fout: Option<String>,
    /// Loopt op bij elke nieuwe weigering zodat de UI kan zien of het veld leeggemaakt moet.
    pub fout_seq: u64,
    /// Of de laatste weigering het tekstveld leeg moet maken (bij een spelfout juist niet).
    pub wis_invoer: bool,
    /// Suggestie van krillion.io bij een kleine typfout ("Baseball cap").
    pub correctie: Option<String>,
    pub correctie_seq: u64,
    /// Er loopt een `/api/submit`-verzoek.
    pub bezig: bool,
    /// Eigen geluidssterkte voor Krillion-effecten (`0.0..=1.0`), bewaard in `krillion.json`.
    pub volume: f32,
}

impl Krillion {
    /// Leest `<data>/krillion.json`. Een onleesbaar bestand is geen fatale fout.
    pub fn nieuw(data_dir: &Path) -> Self {
        let pad = data_dir.join("krillion.json");
        let (mut speler_id, volume, mut dagen) = match std::fs::read_to_string(&pad) {
            Ok(tekst) => match serde_json::from_str::<OpSchijf>(&tekst) {
                Ok(s) => (s.speler_id, s.volume.clamp(0.0, 1.0), s.dagen),
                Err(e) => {
                    tracing::warn!(error = %e, "krillion.json is onleesbaar; opnieuw beginnen");
                    (String::new(), STANDAARD_VOLUME, BTreeMap::new())
                }
            },
            Err(_) => (String::new(), STANDAARD_VOLUME, BTreeMap::new()),
        };

        let mut gewijzigd = false;
        if speler_id.is_empty() {
            speler_id = uuid::Uuid::new_v4().to_string();
            gewijzigd = true;
        }
        dagen.retain(|dag, d| {
            let goed = !d.vragen.is_empty() && d.datum.len() == 10;
            if !goed {
                tracing::warn!(dag, "krillion-dag met onbruikbare inhoud overgeslagen");
                gewijzigd = true;
            }
            goed
        });

        let nu = now_utc_ms();
        for d in dagen.values_mut() {
            let (changed, _) = d.herstel_klok(nu, false, false);
            gewijzigd |= changed;
        }

        let k = Self {
            pad,
            speler_id,
            dagen,
            laatste_poging: None,
            fout: None,
            fout_seq: 0,
            wis_invoer: false,
            correctie: None,
            correctie_seq: 0,
            bezig: false,
            volume,
        };
        if gewijzigd {
            k.bewaar();
        }
        k
    }

    /// De dag waar de huidige Krillion-duik bij hoort, als `YYYYMMDD`.
    /// Gebruikt de meest recente opgehaalde dag waarvan `resets_at` nog in de toekomst ligt;
    /// anders de huidige Eastern-Time-datum (exact de resetklok van krillion.io).
    pub fn huidige_dag(&self) -> u32 {
        self.huidige_dag_op(Utc::now())
    }

    fn huidige_dag_op(&self, nu: DateTime<Utc>) -> u32 {
        let nu_ms = nu.timestamp_millis();
        if let Some((&dag, _)) = self.dagen.iter().rev().find(|(_, d)| d.resets_at > nu_ms) {
            return dag;
        }
        dagnummer(et_datum(nu))
    }

    /// Moet de motor `/api/today` ophalen? Hoogstens eens per kwartier zolang we de actieve
    /// dag nog niet hebben.
    pub fn moet_ophalen(&mut self) -> bool {
        let nu = Utc::now();
        let dag = self.huidige_dag_op(nu);
        if self
            .dagen
            .get(&dag)
            .is_some_and(|d| d.resets_at > nu.timestamp_millis())
        {
            return false;
        }
        if self
            .laatste_poging
            .is_some_and(|t| t.elapsed() < HERPROBEER)
        {
            return false;
        }
        self.laatste_poging = Some(Instant::now());
        true
    }

    /// Handmatige poging vanuit het `+`-menu: negeert het kwartier wachten.
    pub fn nu_ophalen(&mut self) -> bool {
        self.laatste_poging = None;
        let halen = self.moet_ophalen();
        if halen {
            self.fout = None;
        }
        halen
    }

    /// Een opgehaalde duik opbergen. Overschrijft nooit een dag die we al hadden (daar kunnen
    /// eigen antwoorden in zitten), maar werkt desnoods `resets_at` bij als die ontbrak.
    pub fn neem_op(&mut self, r: Duik) {
        if r.vragen.is_empty() || r.datum.len() != 10 {
            return;
        }
        if self.dagen.contains_key(&r.dag) {
            return;
        }
        self.dagen.insert(
            r.dag,
            Dag {
                datum: r.datum,
                nummer: r.nummer,
                resets_at: r.resets_at,
                run_id: uuid::Uuid::new_v4().to_string(),
                vragen: r.vragen,
                fase: Fase::Intro,
                resultaten: Vec::new(),
                begonnen: None,
                seconden: None,
            },
        );
        self.fout = None;
        self.correctie = None;
        self.bewaar();
    }

    /// Het bord van vandaag, of `None` zolang de duik niet binnen is.
    pub fn bord(&self) -> Option<Bord> {
        let dag = self.huidige_dag();
        let d = self.dagen.get(&dag)?;
        let ronde = match d.fase {
            Fase::Intro => 0,
            Fase::Preview { ronde, .. }
            | Fase::Beantwoorden { ronde, .. }
            | Fase::Feedback { ronde } => ronde,
            Fase::Klaar => d.vragen.len().saturating_sub(1),
        };
        let huidige_vraag = match d.fase {
            Fase::Preview { ronde, .. }
            | Fase::Beantwoorden { ronde, .. }
            | Fase::Feedback { ronde } => d.vragen.get(ronde).map(|v| v.tekst.clone()),
            Fase::Intro | Fase::Klaar => None,
        };
        Some(Bord {
            dag,
            nummer: d.nummer,
            totaal_ronden: d.vragen.len(),
            fase: d.fase,
            ronde,
            huidige_vraag,
            resultaten: d.resultaten.clone(),
            totaal_score: d.totaal_score(),
            afgerond: d.afgerond(),
            seconden: d.seconden,
        })
    }

    pub fn nummer_van(&self, dag: u32) -> Option<u32> {
        self.dagen.get(&dag).map(|d| d.nummer)
    }

    pub fn bekende_dagen(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.dagen.iter().map(|(dag, d)| (*dag, d.nummer))
    }

    /// Start de duik vanuit `Intro` (ronde 1 gaat in de 3-seconden-preview).
    pub fn start(&mut self) -> bool {
        let dag = self.huidige_dag();
        let Some(d) = self.dagen.get_mut(&dag) else {
            return false;
        };
        if !matches!(d.fase, Fase::Intro) {
            return false;
        }
        let nu = now_utc_ms();
        d.begonnen.get_or_insert(nu);
        d.fase = Fase::Preview {
            ronde: 0,
            eindigt_op: nu + PREVIEW_MS,
        };
        self.fout = None;
        self.correctie = None;
        self.bewaar();
        true
    }

    /// Van `Feedback` naar de volgende vraag, of naar het eindoverzicht na de laatste ronde.
    pub fn volgende(&mut self) -> bool {
        let dag = self.huidige_dag();
        let Some(d) = self.dagen.get_mut(&dag) else {
            return false;
        };
        let Fase::Feedback { ronde } = d.fase else {
            return false;
        };
        let nu = now_utc_ms();
        if ronde + 1 < d.vragen.len() {
            d.fase = Fase::Preview {
                ronde: ronde + 1,
                eindigt_op: nu + PREVIEW_MS,
            };
        } else {
            d.fase = Fase::Klaar;
        }
        self.fout = None;
        self.correctie = None;
        self.bewaar();
        true
    }

    /// Motor-tik: schuift een verlopen `Preview` naar `Beantwoorden` en boekt een misser als
    /// `Beantwoorden` (inclusief grace) verlopen is zonder lopende inzending.
    pub fn tik(&mut self, nu_ms: i64) -> Option<Voltooid> {
        let dag = self.huidige_dag();
        let bezig = self.bezig;
        let d = self.dagen.get_mut(&dag)?;
        let (gewijzigd, afgerond) = d.herstel_klok(nu_ms, bezig, true);
        if !gewijzigd {
            return None;
        }
        let voltooid = afgerond.then(|| Voltooid {
            dag,
            score: d.totaal_score(),
            patroon: d.patroon(),
            seconden: d.seconden,
        });
        if matches!(d.fase, Fase::Beantwoorden { .. } | Fase::Feedback { .. }) {
            self.fout = None;
            self.correctie = None;
        }
        self.bewaar();
        voltooid
    }

    /// Het venster meldt dat de klok op nul staat met een leeg invoerveld.
    pub fn verloop_nu(&mut self, nu_ms: i64) -> Option<Voltooid> {
        if self.bezig {
            return None;
        }
        let dag = self.huidige_dag();
        let d = self.dagen.get_mut(&dag)?;
        let Fase::Beantwoorden { ronde, eindigt_op } = d.fase else {
            return None;
        };
        // Kleine speling voor klok-afronding in de UI.
        if nu_ms + 250 < eindigt_op {
            return None;
        }
        let afgerond = d.boek_misser(ronde, None, None, nu_ms);
        let voltooid = afgerond.then(|| Voltooid {
            dag,
            score: d.totaal_score(),
            patroon: d.patroon(),
            seconden: d.seconden,
        });
        self.fout = None;
        self.correctie = None;
        self.bewaar();
        voltooid
    }

    /// Bereidt een antwoord voor om via `dien_in` naar `krillion.io/api/submit` te sturen.
    pub fn bereid_inzending(
        &mut self,
        ruw: &str,
        definitief: bool,
    ) -> Result<InzendingVerzoek, &'static str> {
        if self.bezig {
            return Err("Checking your answer\u{2026}");
        }
        let dag = self.huidige_dag();
        let Some(d) = self.dagen.get(&dag) else {
            return Err("Today's dive has not arrived yet.");
        };
        let Fase::Beantwoorden { ronde, .. } = d.fase else {
            return Err("Not currently answering a prompt.");
        };
        let Some(vraag) = d.vragen.get(ronde) else {
            return Err("Prompt not found.");
        };
        let invoer: String = ruw.trim().chars().take(MAX_ANTWOORD_LEN).collect();
        if invoer.is_empty() {
            return Err("Type an answer first.");
        }
        self.bezig = true;
        self.fout = None;
        self.correctie = None;
        Ok(InzendingVerzoek {
            dag,
            datum: d.datum.clone(),
            ronde,
            vraag_id: vraag.id.clone(),
            invoer,
            preview_correction: !definitief,
            definitief,
            speler_id: self.speler_id.clone(),
            run_id: d.run_id.clone(),
        })
    }

    /// Verwerkt het antwoord van `krillion.io/api/submit`.
    pub fn verwerk_inzending(
        &mut self,
        verzoek: &InzendingVerzoek,
        uitkomst: IndieningUitkomst,
        nu_ms: i64,
    ) -> InzendingGevolg {
        self.bezig = false;
        let Some(d) = self.dagen.get_mut(&verzoek.dag) else {
            return InzendingGevolg::Verder;
        };
        let Fase::Beantwoorden { ronde, eindigt_op } = d.fase else {
            return InzendingGevolg::Verder;
        };
        if ronde != verzoek.ronde {
            return InzendingGevolg::Verder;
        }
        let verlopen = verzoek.definitief || nu_ms >= eindigt_op;

        match uitkomst {
            IndieningUitkomst::Verlopen => {
                self.laatste_poging = None;
                self.fout = Some(
                    "Midnight passed \u{2014} a fresh dive went live on krillion.io. Refreshing\u{2026}"
                        .into(),
                );
                self.fout_seq += 1;
                self.wis_invoer = false;
                // Markeer deze dag als verlopen zodat `huidige_dag()` naar de nieuwe dag gaat.
                d.resets_at = nu_ms.saturating_sub(1);
                self.bewaar();
                InzendingGevolg::Verlopen
            }
            IndieningUitkomst::Correctie(voorstel) if !verlopen => {
                self.correctie = Some(voorstel);
                self.correctie_seq += 1;
                self.fout = None;
                InzendingGevolg::Verder
            }
            IndieningUitkomst::Correctie(_) => {
                // Klok was al voorbij: boek als misser zodat het spel nooit blijft hangen.
                let afgerond = d.boek_misser(ronde, Some(verzoek.invoer.clone()), None, nu_ms);
                let voltooid = afgerond.then(|| Voltooid {
                    dag: verzoek.dag,
                    score: d.totaal_score(),
                    patroon: d.patroon(),
                    seconden: d.seconden,
                });
                self.bewaar();
                match voltooid {
                    Some(v) => InzendingGevolg::Klaar(v),
                    None => InzendingGevolg::Verder,
                }
            }
            IndieningUitkomst::Geaccepteerd {
                antwoord,
                tier,
                score,
                quip,
            } => {
                let Some(vraag) = d.vragen.get(ronde).cloned() else {
                    return InzendingGevolg::Verder;
                };
                let afgerond = d.boek_ronde(
                    ronde,
                    RondeUitslag {
                        vraag_id: vraag.id,
                        vraag_tekst: vraag.tekst,
                        invoer: Some(verzoek.invoer.clone()),
                        antwoord: Some(antwoord),
                        tier,
                        score,
                        quip,
                    },
                    nu_ms,
                );
                self.fout = None;
                self.correctie = None;
                let voltooid = afgerond.then(|| Voltooid {
                    dag: verzoek.dag,
                    score: d.totaal_score(),
                    patroon: d.patroon(),
                    seconden: d.seconden,
                });
                self.bewaar();
                match voltooid {
                    Some(v) => InzendingGevolg::Klaar(v),
                    None => InzendingGevolg::Verder,
                }
            }
            IndieningUitkomst::Afgewezen {
                reden,
                controleer_spelling,
            } => {
                if verlopen {
                    let afgerond = d.boek_misser(ronde, Some(verzoek.invoer.clone()), reden, nu_ms);
                    let voltooid = afgerond.then(|| Voltooid {
                        dag: verzoek.dag,
                        score: d.totaal_score(),
                        patroon: d.patroon(),
                        seconden: d.seconden,
                    });
                    self.fout = None;
                    self.correctie = None;
                    self.bewaar();
                    match voltooid {
                        Some(v) => InzendingGevolg::Klaar(v),
                        None => InzendingGevolg::Verder,
                    }
                } else {
                    self.fout = Some(if controleer_spelling {
                        "Check your spelling.".into()
                    } else if let Some(r) = reden {
                        format!("{r} Try again.")
                    } else {
                        format!("\"{}\": not recognized. Try again.", verzoek.invoer)
                    });
                    self.fout_seq += 1;
                    self.wis_invoer = !controleer_spelling;
                    InzendingGevolg::Verder
                }
            }
            IndieningUitkomst::NetwerkFout => {
                if verlopen {
                    let afgerond = d.boek_misser(
                        ronde,
                        Some(verzoek.invoer.clone()),
                        Some("Signal lost.".into()),
                        nu_ms,
                    );
                    let voltooid = afgerond.then(|| Voltooid {
                        dag: verzoek.dag,
                        score: d.totaal_score(),
                        patroon: d.patroon(),
                        seconden: d.seconden,
                    });
                    self.fout = None;
                    self.correctie = None;
                    self.bewaar();
                    match voltooid {
                        Some(v) => InzendingGevolg::Klaar(v),
                        None => InzendingGevolg::Verder,
                    }
                } else {
                    self.fout = Some("Signal lost \u{2014} try sending again.".into());
                    self.fout_seq += 1;
                    self.wis_invoer = false;
                    InzendingGevolg::Verder
                }
            }
        }
    }

    /// Wat er van de huidige dag in de oplog hoort te staan als de duik afgerond is.
    /// Gebruikt bij het starten (`krillion_inhaalslag`).
    pub fn te_melden(&self) -> Option<Voltooid> {
        let dag = self.huidige_dag();
        let d = self.dagen.get(&dag)?;
        d.afgerond().then(|| Voltooid {
            dag,
            score: d.totaal_score(),
            patroon: d.patroon(),
            seconden: d.seconden,
        })
    }

    pub fn zet_volume(&mut self, volume: f32) {
        let v = if volume.is_finite() {
            volume.clamp(0.0, 1.0)
        } else {
            STANDAARD_VOLUME
        };
        if (self.volume - v).abs() > 0.0005 {
            self.volume = v;
            self.bewaar();
        }
    }

    fn bewaar(&self) {
        let inhoud = OpSchijf {
            speler_id: self.speler_id.clone(),
            volume: self.volume,
            dagen: self.dagen.clone(),
        };
        match serde_json::to_string_pretty(&inhoud) {
            Ok(json) => {
                if let Err(e) = std::fs::write(&self.pad, json) {
                    tracing::warn!(error = %e, pad = %self.pad.display(), "krillion.json niet weggeschreven");
                }
            }
            Err(e) => tracing::warn!(error = %e, "krillion-stand niet te serialiseren"),
        }
    }
}

fn now_utc_ms() -> i64 {
    Utc::now().timestamp_millis()
}

/// De huidige kalenderdatum in `America/New_York` (ET), exact de dagovergang van krillion.io.
/// US-zomertijd (UTC-4) loopt van de 2e zondag van maart 07:00 UTC tot de 1e zondag van
/// november 06:00 UTC; daarbuiten is het UTC-5.
fn et_datum(nu_utc: DateTime<Utc>) -> NaiveDate {
    let jaar = nu_utc.year();
    let dst_begin = nth_zondag(jaar, 3, 2)
        .and_hms_opt(7, 0, 0)
        .map(|t| Utc.from_utc_datetime(&t));
    let dst_einde = nth_zondag(jaar, 11, 1)
        .and_hms_opt(6, 0, 0)
        .map(|t| Utc.from_utc_datetime(&t));
    let offset_uur = match (dst_begin, dst_einde) {
        (Some(b), Some(e)) if nu_utc >= b && nu_utc < e => 4,
        _ => 5,
    };
    (nu_utc - ChronoDuration::hours(offset_uur)).date_naive()
}

fn nth_zondag(jaar: i32, maand: u32, n: u32) -> NaiveDate {
    let eerste = NaiveDate::from_ymd_opt(jaar, maand, 1).expect("geldige maand");
    let dagen_tot_zondag =
        (Weekday::Sun.num_days_from_monday() + 7 - eerste.weekday().num_days_from_monday()) % 7;
    eerste + ChronoDuration::days(i64::from(dagen_tot_zondag) + 7 * i64::from(n - 1))
}

pub fn dagnummer(d: NaiveDate) -> u32 {
    crate::wordle::dagnummer(d)
}

/// Het moment waarop de kaart van deze dag in de chat hoort te staan: 07:00 lokaal,
/// gelijk aan Wordle zodat beide dagelijkse kaarten netjes bovenaan de dag staan.
pub fn openbaar_op(dag: u32) -> i64 {
    crate::wordle::openbaar_op(dag)
}

// -- scorebord -------------------------------------------------------------

/// Wat één peer in het Krillion-scorebord staat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stand {
    pub peer: PeerId,
    /// Dagen waarop deze peer een punt kreeg: hoogste score (en snelst bij gelijkspel).
    pub punten: u32,
    pub gespeeld: u32,
    /// Gemiddelde score (afgerond), voor de AVG-kolom en terugblik.
    pub gemiddeld: u32,
    /// Hoogste dagscore tot nu toe.
    pub beste: u16,
}

/// De peers die op deze dag een punt krijgen.
///
/// Leeg als niemand boven nul scoorde, of als er maar één peer speelde (2027-01-01): zonder
/// tegenstander valt er niets te winnen. Wordle geeft op een solo-dag wél een punt.
/// **De hoogste score wint, en bij gelijke score de kortste speeltijd.** Een uitslag zonder
/// gemeten tijd telt als traagst denkbaar (`u32::MAX`).
pub fn winnaars(dag: &[KrillionEntry]) -> Vec<PeerId> {
    if dag.len() < 2 {
        return Vec::new();
    }
    let tijd = |e: &KrillionEntry| e.seconds.unwrap_or(u32::MAX);
    let Some(beste) = dag.iter().filter(|e| e.score > 0).map(|e| e.score).max() else {
        return Vec::new();
    };
    let op_beste = || dag.iter().filter(|e| e.score == beste);
    let snelste = op_beste().map(tijd).min().unwrap_or(u32::MAX);
    op_beste()
        .filter(|e| tijd(e) == snelste)
        .map(|e| e.author)
        .collect()
}

/// Het scorebord over alle dagen, hoogste punten eerst, dan hoogste gemiddelde, dan peer-id.
///
/// `uitslagen` komt uit `Timeline::krillion` en staat op `(dag, auteur)` gesorteerd.
pub fn standen(uitslagen: &[KrillionEntry]) -> Vec<Stand> {
    struct Acc {
        punten: u32,
        gespeeld: u32,
        totaal_score: u64,
        beste: u16,
    }
    let mut per_peer: HashMap<PeerId, Acc> = HashMap::new();
    for e in uitslagen {
        let a = per_peer.entry(e.author).or_insert(Acc {
            punten: 0,
            gespeeld: 0,
            totaal_score: 0,
            beste: 0,
        });
        a.gespeeld += 1;
        a.totaal_score += u64::from(e.score);
        a.beste = a.beste.max(e.score);
    }
    for groep in per_dag(uitslagen) {
        for peer in winnaars(groep) {
            if let Some(a) = per_peer.get_mut(&peer) {
                a.punten += 1;
            }
        }
    }

    let mut uit: Vec<Stand> = per_peer
        .into_iter()
        .map(|(peer, a)| Stand {
            peer,
            punten: a.punten,
            gespeeld: a.gespeeld,
            gemiddeld: if a.gespeeld > 0 {
                ((a.totaal_score * 2 + u64::from(a.gespeeld)) / (2 * u64::from(a.gespeeld))) as u32
            } else {
                0
            },
            beste: a.beste,
        })
        .collect();
    uit.sort_by(|a, b| {
        (b.punten, b.gemiddeld, b.beste, a.peer).cmp(&(a.punten, a.gemiddeld, a.beste, b.peer))
    });
    uit
}

/// De uitslagen opgedeeld in aaneengesloten stukken van één dag.
pub fn per_dag(uitslagen: &[KrillionEntry]) -> Vec<&[KrillionEntry]> {
    let mut uit = Vec::new();
    let mut begin = 0;
    for i in 1..=uitslagen.len() {
        if i == uitslagen.len() || uitslagen[i].day != uitslagen[begin].day {
            uit.push(&uitslagen[begin..i]);
            begin = i;
        }
    }
    uit
}

// -- ophalen en indienen ---------------------------------------------------

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(TIMEOUT))
        .timeout_connect(Some(VERBIND_TIMEOUT))
        .user_agent(concat!("fitcom/", env!("CARGO_PKG_VERSION")))
        .build()
        .into()
}

#[derive(Deserialize)]
struct TodayAntwoord {
    date: String,
    #[serde(rename = "dayNumber", default)]
    day_number: u32,
    #[serde(rename = "resetsAt", default)]
    resets_at: String,
    prompts: Vec<TodayPrompt>,
}

#[derive(Deserialize)]
struct TodayPrompt {
    id: String,
    text: String,
}

/// De dagelijkse duik ophalen bij `krillion.io/api/today`. Blokkeert (ureq), dus op een
/// blocking-thread aanroepen.
pub fn haal_op() -> Result<Duik> {
    let antwoord: TodayAntwoord = agent()
        .get(format!("{ENDPOINT}/api/today"))
        .call()
        .context("de Krillion van vandaag is niet op te halen")?
        .body_mut()
        .with_config()
        .limit(MAX_ANTWOORD_BYTES)
        .read_json()
        .context("krillion-antwoord is geen bruikbare JSON")?;

    let datum = antwoord.date.trim().to_string();
    let parsed = NaiveDate::parse_from_str(&datum, "%Y-%m-%d")
        .context("datum uit krillion-antwoord is niet te lezen")?;
    let dag = dagnummer(parsed);

    let resets_at = DateTime::parse_from_rfc3339(antwoord.resets_at.trim())
        .map(|dt| dt.timestamp_millis())
        .unwrap_or_else(|_| {
            // Terugval: middernacht ET de volgende dag (~05:00 UTC).
            let morgen = parsed.succ_opt().unwrap_or(parsed);
            morgen
                .and_hms_opt(5, 0, 0)
                .map(|t| Utc.from_utc_datetime(&t).timestamp_millis())
                .unwrap_or(0)
        });

    let vragen: Vec<Vraag> = antwoord
        .prompts
        .into_iter()
        .filter(|p| !p.id.trim().is_empty() && !p.text.trim().is_empty())
        .map(|p| Vraag {
            id: p.id.trim().to_string(),
            tekst: p.text.trim().to_string(),
        })
        .collect();
    ensure!(
        !vragen.is_empty() && vragen.len() <= 16,
        "onverwacht aantal vragen ({}) in krillion-antwoord",
        vragen.len()
    );

    Ok(Duik {
        dag,
        datum,
        nummer: antwoord.day_number,
        resets_at,
        vragen,
    })
}

#[derive(Serialize)]
struct SubmitBody<'a> {
    date: &'a str,
    #[serde(rename = "promptId")]
    prompt_id: &'a str,
    answer: &'a str,
    #[serde(rename = "previewCorrection")]
    preview_correction: bool,
    #[serde(rename = "playerId")]
    player_id: &'a str,
    #[serde(rename = "runId")]
    run_id: &'a str,
}

#[derive(Deserialize)]
struct SubmitAntwoord {
    #[serde(default)]
    accepted: bool,
    #[serde(default)]
    answer: Option<String>,
    #[serde(rename = "displayAnswer", default)]
    display_answer: Option<String>,
    #[serde(default)]
    tier: Option<String>,
    #[serde(default)]
    score: Option<u16>,
    #[serde(default)]
    quip: Option<String>,
    #[serde(default)]
    correction: Option<String>,
    #[serde(rename = "rejectionReason", default)]
    rejection_reason: Option<String>,
    #[serde(rename = "checkSpelling", default)]
    check_spelling: bool,
}

/// Eén antwoord laten beoordelen door `krillion.io/api/submit`. Blokkeert (ureq), dus op een
/// blocking-thread aanroepen.
pub fn dien_in(verzoek: &InzendingVerzoek) -> IndieningUitkomst {
    let body = SubmitBody {
        date: &verzoek.datum,
        prompt_id: &verzoek.vraag_id,
        answer: &verzoek.invoer,
        preview_correction: verzoek.preview_correction,
        player_id: &verzoek.speler_id,
        run_id: &verzoek.run_id,
    };
    let resp = agent()
        .post(format!("{ENDPOINT}/api/submit"))
        .send_json(&body);
    let mut resp = match resp {
        Ok(r) => r,
        Err(ureq::Error::StatusCode(403)) => return IndieningUitkomst::Verlopen,
        Err(e) => {
            tracing::debug!(error = %e, "krillion /api/submit mislukt");
            return IndieningUitkomst::NetwerkFout;
        }
    };
    let parsed: SubmitAntwoord = match resp
        .body_mut()
        .with_config()
        .limit(MAX_ANTWOORD_BYTES)
        .read_json()
    {
        Ok(p) => p,
        Err(e) => {
            tracing::debug!(error = %e, "krillion /api/submit gaf onleesbare JSON");
            return IndieningUitkomst::NetwerkFout;
        }
    };

    if let Some(corr) = parsed.correction.filter(|s| !s.trim().is_empty()) {
        return IndieningUitkomst::Correctie(corr);
    }
    if parsed.accepted {
        if let Some(tier) = parsed.tier.as_deref().and_then(Tier::van_api) {
            let antwoord = parsed
                .display_answer
                .or(parsed.answer)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| verzoek.invoer.clone());
            let score = parsed.score.unwrap_or_else(|| tier.standaard_score());
            return IndieningUitkomst::Geaccepteerd {
                antwoord,
                tier,
                score,
                quip: parsed.quip.filter(|s| !s.trim().is_empty()),
            };
        }
        bail_log_unknown_tier(parsed.tier.as_deref());
    }
    IndieningUitkomst::Afgewezen {
        reden: parsed.rejection_reason.filter(|s| !s.trim().is_empty()),
        controleer_spelling: parsed.check_spelling,
    }
}

fn bail_log_unknown_tier(tier: Option<&str>) {
    tracing::warn!(
        ?tier,
        "krillion gaf een geaccepteerd antwoord zonder bekende tier"
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn peer(n: u8) -> PeerId {
        let mut b = [0u8; 16];
        b[0] = n;
        PeerId::from_bytes(b)
    }

    fn uitslag(day: u32, author: PeerId, score: u16, seconds: Option<u32>) -> KrillionEntry {
        KrillionEntry {
            day,
            author,
            score,
            pattern: "1345620".into(),
            seconds,
        }
    }

    fn test_duik(dag: u32, resets_at: i64) -> Duik {
        let d = crate::wordle::datum_van_dagnummer(dag).unwrap();
        Duik {
            dag,
            datum: d.format("%Y-%m-%d").to_string(),
            nummer: 154,
            resets_at,
            vragen: (1..=RONDEN)
                .map(|i| Vraag {
                    id: format!("p{i}"),
                    tekst: format!("Prompt {i}"),
                })
                .collect(),
        }
    }

    #[test]
    fn et_datum_schakelt_op_middernacht_eastern_time() {
        // Wintertijd (EST = UTC-5): 04:59:59 UTC is nog gisteren, 05:00:00 UTC is vandaag.
        let voor = Utc.with_ymd_and_hms(2026, 12, 17, 4, 59, 59).unwrap();
        let na = Utc.with_ymd_and_hms(2026, 12, 17, 5, 0, 0).unwrap();
        assert_eq!(dagnummer(et_datum(voor)), 20_261_216);
        assert_eq!(dagnummer(et_datum(na)), 20_261_217);

        // Zomertijd (EDT = UTC-4): 03:59:59 UTC is nog gisteren, 04:00:00 UTC is vandaag.
        let zomer_voor = Utc.with_ymd_and_hms(2026, 7, 15, 3, 59, 59).unwrap();
        let zomer_na = Utc.with_ymd_and_hms(2026, 7, 15, 4, 0, 0).unwrap();
        assert_eq!(dagnummer(et_datum(zomer_voor)), 20_260_714);
        assert_eq!(dagnummer(et_datum(zomer_na)), 20_260_715);
    }

    #[test]
    fn hoogste_score_wint_en_snelste_breekt_gelijkspel() {
        let dag = [
            uitslag(20_261_216, peer(1), 415, Some(140)),
            uitslag(20_261_216, peer(2), 415, Some(95)),
            uitslag(20_261_216, peer(3), 300, Some(40)),
        ];
        assert_eq!(winnaars(&dag), vec![peer(2)]);

        // Exact gelijk (ook tijd) deelt het punt.
        let gelijk = [
            uitslag(20_261_216, peer(1), 500, Some(80)),
            uitslag(20_261_216, peer(2), 500, Some(80)),
        ];
        assert_eq!(winnaars(&gelijk), vec![peer(1), peer(2)]);

        // Alleen spelen levert niets op; een ander die meedeed telt ook met score nul.
        let solo = [uitslag(20_261_216, peer(1), 10, Some(30))];
        assert!(winnaars(&solo).is_empty());
        assert_eq!(standen(&solo)[0].punten, 0);
        assert_eq!(standen(&solo)[0].gespeeld, 1);
        let samen = [solo[0].clone(), uitslag(20_261_216, peer(2), 0, Some(30))];
        assert_eq!(winnaars(&samen), vec![peer(1)]);
        let nullen = [
            uitslag(20_261_216, peer(1), 0, Some(30)),
            uitslag(20_261_216, peer(2), 0, Some(30)),
        ];
        assert!(winnaars(&nullen).is_empty());

        // Zonder tijd verliest van gemeten tijd.
        let zonder_tijd = [
            uitslag(20_261_216, peer(1), 400, None),
            uitslag(20_261_216, peer(2), 400, Some(500)),
        ];
        assert_eq!(winnaars(&zonder_tijd), vec![peer(2)]);
    }

    #[test]
    fn scorebord_telt_punten_gemiddelde_en_beste() {
        let uitslagen = [
            uitslag(20_261_214, peer(1), 400, Some(100)),
            uitslag(20_261_214, peer(2), 200, Some(100)),
            uitslag(20_261_215, peer(1), 300, Some(100)),
            uitslag(20_261_215, peer(2), 500, Some(100)),
        ];
        let s = standen(&uitslagen);
        assert_eq!(s.len(), 2);
        // Allebei 1 punt en gemiddeld 350; peer(2) heeft hogere beste (500 vs 400).
        assert_eq!(s[0].peer, peer(2));
        assert_eq!(s[0].punten, 1);
        assert_eq!(s[0].gespeeld, 2);
        assert_eq!(s[0].gemiddeld, 350);
        assert_eq!(s[0].beste, 500);
        assert_eq!(s[1].peer, peer(1));
        assert_eq!(s[1].beste, 400);
    }

    #[test]
    fn een_volledige_duik_overleeft_een_herstart_en_levert_een_uitslag_op() {
        let map =
            std::env::temp_dir().join(format!("fitcom-krillion-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&map).unwrap();

        let nu = now_utc_ms();
        let mut k = Krillion::nieuw(&map);
        let dag = k.huidige_dag();
        k.neem_op(test_duik(dag, nu + 3_600_000));

        assert!(k.start());
        let b = k.bord().unwrap();
        assert_eq!(b.fase.naam(), "preview");
        assert_eq!(b.huidige_vraag.as_deref(), Some("Prompt 1"));

        // Simuleer alle 7 rondes met wisselende tiers.
        let tiers = [
            Tier::Plankton,
            Tier::TooClever,
            Tier::Schooler,
            Tier::Rare,
            Tier::DeepCut,
            Tier::Krillion,
            Tier::Miss,
        ];
        let mut eind = None;
        for (i, tier) in tiers.into_iter().enumerate() {
            let preview_eind = k.bord().unwrap().fase.eindigt_op().unwrap();
            assert_eq!(k.tik(preview_eind), None);
            assert_eq!(k.bord().unwrap().fase.naam(), "answering");

            if tier == Tier::Miss {
                let ans_eind = k.bord().unwrap().fase.eindigt_op().unwrap();
                eind = k.verloop_nu(ans_eind);
            } else {
                let req = k.bereid_inzending("answer", false).unwrap();
                let gevolg = k.verwerk_inzending(
                    &req,
                    IndieningUitkomst::Geaccepteerd {
                        antwoord: format!("Ans {i}"),
                        tier,
                        score: tier.standaard_score(),
                        quip: None,
                    },
                    preview_eind + 1_000,
                );
                if let InzendingGevolg::Klaar(v) = gevolg {
                    eind = Some(v);
                }
            }
            assert_eq!(k.bord().unwrap().fase.naam(), "feedback");
            assert!(k.volgende());
        }

        let v = eind.expect("na 7 rondes hoort er een einduitslag te zijn");
        assert_eq!(v.dag, dag);
        assert_eq!(v.score, 10 + 15 + 30 + 60 + 85 + 100);
        assert_eq!(v.patroon, "1234560");

        // Herstart leest het eindresultaat terug.
        let k2 = Krillion::nieuw(&map);
        let b2 = k2.bord().unwrap();
        assert!(b2.afgerond);
        assert_eq!(b2.fase, Fase::Klaar);
        assert_eq!(b2.totaal_score, 300);
        assert_eq!(
            k2.te_melden().map(|t| (t.score, t.patroon)),
            Some((300, "1234560".into()))
        );

        let _ = std::fs::remove_dir_all(&map);
    }

    #[test]
    fn typfout_en_weigering_laten_je_opnieuw_proberen_zolang_de_klok_loopt() {
        let map =
            std::env::temp_dir().join(format!("fitcom-krillion-retry-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&map).unwrap();

        let nu = now_utc_ms();
        let mut k = Krillion::nieuw(&map);
        let dag = k.huidige_dag();
        k.neem_op(test_duik(dag, nu + 3_600_000));
        k.start();
        let t0 = k.bord().unwrap().fase.eindigt_op().unwrap();
        k.tik(t0);

        // Correctie-voorstel houdt het spel in Beantwoorden en zet `correctie`.
        let req = k.bereid_inzending("basebal cap", false).unwrap();
        assert_eq!(
            k.verwerk_inzending(
                &req,
                IndieningUitkomst::Correctie("Baseball cap".into()),
                t0 + 2_000
            ),
            InzendingGevolg::Verder
        );
        assert_eq!(k.correctie.as_deref(), Some("Baseball cap"));
        assert_eq!(k.bord().unwrap().fase.naam(), "answering");

        // Spelfout wist het tekstveld niet; gewone weigering wel.
        let req2 = k.bereid_inzending("ushnka", false).unwrap();
        k.verwerk_inzending(
            &req2,
            IndieningUitkomst::Afgewezen {
                reden: None,
                controleer_spelling: true,
            },
            t0 + 3_000,
        );
        assert!(!k.wis_invoer);
        assert_eq!(k.fout.as_deref(), Some("Check your spelling."));

        let req3 = k.bereid_inzending("xyzzy", false).unwrap();
        k.verwerk_inzending(
            &req3,
            IndieningUitkomst::Afgewezen {
                reden: None,
                controleer_spelling: false,
            },
            t0 + 4_000,
        );
        assert!(k.wis_invoer);
        assert_eq!(k.bord().unwrap().fase.naam(), "answering");

        let _ = std::fs::remove_dir_all(&map);
    }

    #[test]
    fn volume_wordt_begrensd_en_bewaard() {
        let map =
            std::env::temp_dir().join(format!("fitcom-krillion-vol-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&map).unwrap();

        let mut k = Krillion::nieuw(&map);
        assert!((k.volume - STANDAARD_VOLUME).abs() < 1e-4);

        k.zet_volume(1.8);
        assert!((k.volume - 1.0).abs() < 1e-4);

        k.zet_volume(-0.5);
        assert!(k.volume.abs() < 1e-4);

        k.zet_volume(f32::NAN);
        assert!((k.volume - STANDAARD_VOLUME).abs() < 1e-4);

        k.zet_volume(0.35);
        let opnieuw = Krillion::nieuw(&map);
        assert!((opnieuw.volume - 0.35).abs() < 1e-4);

        let _ = std::fs::remove_dir_all(&map);
    }

    /// Praat met krillion.io, dus `--ignored` — zelfde patroon als de NYT-test in `wordle.rs`.
    /// `cargo test -p fitcom --lib krillion -- --ignored --nocapture`
    #[test]
    #[ignore = "praat met krillion.io"]
    fn haalt_de_echte_krillion_van_vandaag_op() {
        let d = haal_op().expect("krillion ophalen");
        println!(
            "dag {} ({}) nummer {} vragen {}",
            d.dag,
            d.datum,
            d.nummer,
            d.vragen.len()
        );
        assert_eq!(d.vragen.len(), RONDEN);
        assert!(d.nummer > 0);
        assert!(d.resets_at > 0);
    }
}
