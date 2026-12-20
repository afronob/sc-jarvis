//! Every telemetry field a condition can test, from the SDK's field catalog (`sc-field-catalog`),
//! with French names and groups for the admin page.
//!
//! A [`Check`] tests one field: `{ field = "radar_alt", op = "below", value = 50 }`. Numbers are
//! compared in the unit shown (after the catalog's transform: km/h, %, hPa…).

use std::sync::LazyLock;

use sc_field_catalog::{FieldDef, Shape, Value, FIELDS};
use sc_telemetry_proto::v1::TelemetryStreamResponse;
use serde::{Deserialize, Serialize};

use crate::i18n::{tr, Lang};

/// Groups in the order the page shows them, then each field's group and French label.
/// Fields left out (force feedback, debug statistics) can't be tested.
pub const GROUPS_EN: &[&str] = &["Flight and gear", "Flight modes (IFCS)", "Instruments", "Quantum travel", "Power", "Hull and shields", "Cockpit warnings", "Weapons", "Pilot", "Location", "Health and environment", "Vehicle", "Display"];
pub const GROUPS: &[&str] = &[
    "Vol et train",
    "Modes de vol (IFCS)",
    "Instruments",
    "Saut quantique",
    "Alimentation",
    "Coque et boucliers",
    "Alertes du cockpit",
    "Armes",
    "Pilote",
    "Lieu",
    "Santé et environnement",
    "Véhicule",
    "Affichage",
];

const NAMES: &[(&str, usize, &str, &str)] = &[
    ("is_landed", 0, "Posé", "Landed"),
    ("gear", 0, "Train d'atterrissage", "Landing gear"),
    ("vtol", 0, "VTOL", "VTOL"),
    ("transformation", 0, "Transformation", "Transformation"),
    ("lights", 0, "Feux extérieurs", "Exterior lights"),
    ("doors_open", 0, "Portes", "Doors"),
    ("doors_lock", 0, "Verrouillage des portes", "Door locks"),
    ("master_mode", 1, "Mode (NAV / SCM / furtif)", "Mode (NAV / SCM / stealth)"),
    ("master_spooled", 1, "Changement de mode terminé", "Mode switch finished"),
    ("ifcs_coupled", 1, "Vol couplé", "Coupled flight"),
    ("ifcs_esp", 1, "Précision du manche (ESP)", "Stick precision (ESP)"),
    ("ifcs_gravity_comp", 1, "Compensation de gravité", "Gravity compensation"),
    ("ifcs_g_safe", 1, "G-Safe", "G-Safe"),
    ("ifcs_cruise", 1, "Régulateur de croisière", "Cruise control"),
    ("ifcs_speed_limiter", 1, "Limiteur de vitesse", "Speed limiter"),
    ("ifcs_prox_assist", 1, "Aide de proximité", "Proximity assist"),
    ("ifcs_prox_assist_landing", 1, "Aide de proximité à l'atterrissage", "Landing proximity assist"),
    ("ifcs_stability", 1, "Assistance de stabilité", "Stability assist"),
    ("ifcs_core", 1, "IFCS principal", "IFCS core"),
    ("ifcs_wind_comp", 1, "Compensation du vent", "Wind compensation"),
    ("ifcs_command_behaviour", 1, "Comportement des commandes", "Command behaviour"),
    ("ifcs_spacebrake_boost", 1, "Le frein spatial active le boost", "Spacebrake engages boost"),
    ("ifcs_g_safe_boost_off", 1, "G-Safe coupé par le boost", "G-Safe disabled by boost"),
    ("speed", 2, "Vitesse", "Speed"),
    ("alt", 2, "Altitude", "Altitude"),
    ("radar_alt", 2, "Altitude radar (sol)", "Radar altitude (ground)"),
    ("vsi", 2, "Vitesse verticale", "Vertical speed"),
    ("heading", 2, "Cap", "Heading"),
    ("atmo_density", 2, "Densité atmosphérique", "Atmospheric density"),
    ("g_current", 2, "Facteur de charge (G)", "G-force"),
    ("g_max", 2, "Pic de G", "Peak G-force"),
    ("h2_fuel", 2, "Carburant hydrogène", "Hydrogen fuel"),
    ("boost_engaged", 2, "Boost enclenché", "Boost engaged"),
    ("boost_reserves", 2, "Réserves de boost", "Boost reserves"),
    ("boost_output", 2, "Puissance du boost", "Boost output"),
    ("boost_critical", 2, "Réserves de boost critiques", "Boost reserves critical"),
    ("qt_state", 3, "État du saut", "Jump state"),
    ("qt_spool", 3, "Charge du moteur quantique", "Quantum drive spool"),
    ("qt_calib", 3, "Étalonnage", "Calibration"),
    ("qt_fuel", 3, "Carburant quantique", "Quantum fuel"),
    ("qt_dest", 3, "Destination", "Destination"),
    ("qt_eta", 3, "Arrivée dans", "Arrival in"),
    ("qt_dist", 3, "Distance restante", "Distance left"),
    ("pwr_all", 4, "Tous les systèmes", "All systems"),
    ("pwr_plants", 4, "Réacteurs", "Power plants"),
    ("pwr_engines", 4, "Moteurs", "Engines"),
    ("pwr_weapons", 4, "Armes", "Weapons"),
    ("pwr_coolers", 4, "Refroidisseurs", "Coolers"),
    ("pwr_life_support", 4, "Support vie", "Life support"),
    ("pwr_gravity_gen", 4, "Générateurs de gravité", "Gravity generators"),
    ("pwr_sensors", 4, "Capteurs et radar", "Sensors and radar"),
    ("pwr_shields", 4, "Générateurs de boucliers", "Shield generators"),
    ("pwr_shield_emitters", 4, "Émetteurs de boucliers", "Shield emitters"),
    ("hull", 5, "État de la coque", "Hull health"),
    ("shields", 5, "Boucliers", "Shields"),
    ("shield_front", 5, "Bouclier avant", "Front shield"),
    ("shield_back", 5, "Bouclier arrière", "Back shield"),
    ("shield_left", 5, "Bouclier gauche", "Left shield"),
    ("shield_right", 5, "Bouclier droit", "Right shield"),
    ("ann_pwr", 6, "Alimentation", "Power"),
    ("ann_wpn", 6, "Armes", "Weapons"),
    ("ann_thr", 6, "Propulseurs", "Thrusters"),
    ("ann_shld", 6, "Boucliers", "Shields"),
    ("ann_cool", 6, "Refroidissement", "Cooling"),
    ("ann_qdrv", 6, "Moteur quantique", "Quantum drive"),
    ("ann_radr", 6, "Radar", "Radar"),
    ("ann_prox", 6, "Proximité", "Proximity"),
    ("ann_hit", 6, "Impact", "Hit"),
    ("ann_misl", 6, "Missile", "Missile"),
    ("wpn_ready_count", 7, "Armes prêtes à tirer", "Weapons ready to fire"),
    ("wpn_total_count", 7, "Armes installées", "Weapons installed"),
    ("wpn_preset_name", 7, "Préréglage d'armes", "Weapon preset"),
    ("wpn_gimbal", 7, "Cardans verrouillés", "Gimbals locked"),
    ("wpn_stagger", 7, "Tir décalé", "Staggered fire"),
    ("wpn_decoys", 7, "Leurres restants", "Decoys left"),
    ("wpn_noise", 7, "Brouilleurs restants", "Noise charges left"),
    ("wpn_prec_lines", 7, "Lignes de visée", "Precision lines"),
    ("wpn_single_pip", 7, "Réticule unique", "Single pip"),
    ("wpn_lag_pip", 7, "Réticules compensés", "Lag pips"),
    ("wpn_pip_fade", 7, "Réticules estompés", "Fading pips"),
    ("wpn_magnified", 7, "Interface d'armes agrandie", "Magnified weapon UI"),
    ("locomotion", 8, "Position du pilote", "Pilot position"),
    ("crew_role", 8, "Rôle", "Role"),
    ("operator_mode", 8, "Mode opérateur", "Operator mode"),
    ("seat_name", 8, "Siège", "Seat"),
    ("player_name", 8, "Nom du joueur", "Player name"),
    ("uec", 8, "Solde aUEC", "aUEC balance"),
    ("crime_stat", 8, "CrimeStat", "CrimeStat"),
    ("location", 9, "Lieu", "Location"),
    ("location_system", 9, "Système", "System"),
    ("jurisdiction", 9, "Juridiction", "Jurisdiction"),
    ("armistice_zone", 9, "Zone d'armistice", "Armistice zone"),
    ("health", 10, "Santé", "Health"),
    ("oxygen", 10, "Oxygène", "Oxygen"),
    ("hunger", 10, "Faim", "Hunger"),
    ("thirst", 10, "Soif", "Thirst"),
    ("body_temp", 10, "Température corporelle", "Body temperature"),
    ("heart_rate", 10, "Rythme cardiaque", "Heart rate"),
    ("gravity", 10, "Gravité locale", "Local gravity"),
    ("pressure", 10, "Pression", "Pressure"),
    ("intoxication", 10, "Intoxication", "Intoxication"),
    ("ext_temp", 10, "Température extérieure", "Outside temperature"),
    ("ambient_radiation", 10, "Radiations", "Radiation"),
    ("breathable", 10, "Atmosphère respirable", "Breathable atmosphere"),
    ("veh_name", 11, "Nom du véhicule", "Vehicle name"),
    ("veh_class", 11, "Classe", "Class"),
    ("veh_manufacturer", 11, "Constructeur", "Manufacturer"),
    ("veh_type", 11, "Type de véhicule", "Vehicle type"),
    ("hud_adv_scm", 12, "HUD avancé (SCM)", "Advanced HUD (SCM)"),
    ("hud_adv_nav", 12, "HUD avancé (NAV)", "Advanced HUD (NAV)"),
    ("hud_labels", 12, "Étiquettes du HUD", "HUD labels"),
    ("course_prediction", 12, "Prédiction de trajectoire", "Course prediction"),
    ("flight_light_amp", 12, "Amplification de lumière (cockpit)", "Light amplification (cockpit)"),
    ("light_amp", 12, "Amplification de lumière", "Light amplification"),
    ("turret_light_amp", 12, "Amplification de lumière (tourelle)", "Light amplification (turret)"),
];

/// French words for the catalog's enum states, by state name.
const STATES: &[(&str, &str, &str)] = &[
    ("RETRACTED", "rentré", "retracted"),
    ("DEPLOYING", "en cours de sortie", "deploying"),
    ("DEPLOYED", "sorti", "deployed"),
    ("RETRACTING", "en cours de rentrée", "retracting"),
    ("NAVIGATION", "NAV", "NAV"),
    ("SCM", "SCM", "SCM"),
    ("STEALTH", "furtif", "stealth"),
    ("IDLE", "prêt", "ready"),
    ("ALIGNING", "alignement", "aligning"),
    ("TRAVELING", "en saut", "travelling"),
    ("COOLDOWN", "refroidissement", "cooldown"),
    ("SPACESHIP", "vaisseau", "spaceship"),
    ("GROUND", "véhicule terrestre", "ground vehicle"),
    ("GRAVLEV", "gravlev", "gravlev"),
    ("BOAT", "bateau", "boat"),
    ("OPENED", "ouvertes", "open"),
    ("CLOSED", "fermées", "closed"),
    ("UNLOCKED", "déverrouillées", "unlocked"),
    ("LOCKED", "verrouillées", "locked"),
    ("NOMINAL", "normal", "nominal"),
    ("OFF", "éteint", "off"),
    ("MINOR_FLASHING", "alerte mineure (clignote)", "minor warning (flashing)"),
    ("MINOR_ON", "alerte mineure", "minor warning"),
    ("MAJOR_FLASHING", "alerte majeure (clignote)", "major warning (flashing)"),
    ("MAJOR_ON", "alerte majeure", "major warning"),
    ("ON_FOOT", "à pied", "on foot"),
    ("EVA", "en EVA", "in EVA"),
    ("SEATED", "assis", "seated"),
    ("PILOT", "pilote", "pilot"),
    ("GUNNER", "tireur", "gunner"),
    ("CREW", "équipage", "crew"),
    ("INACTIVE", "inactif", "inactive"),
    ("FLIGHT", "vol", "flight"),
    ("COMBAT", "combat", "combat"),
    ("TURRET", "tourelle", "turret"),
    ("MISSILE", "missiles", "missiles"),
    ("SCANNING", "scan", "scanning"),
    ("MINING", "minage", "mining"),
    ("QUANTUM_NAVIGATION", "navigation quantique", "quantum navigation"),
    ("REFUEL", "ravitaillement", "refuelling"),
    ("SALVAGE", "récupération", "salvage"),
];

/// How a field is compared, which decides the page's last selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// true / false.
    Bool,
    /// One of `values`.
    Choice,
    /// Compared with below / above, in `unit`.
    Number,
    /// Free text: equals, differs, contains.
    Text,
}

#[derive(Debug, Clone, Serialize)]
pub struct Choice {
    pub id: String,
    pub label: String,
}

/// One testable field, as the page lists it.
#[derive(Debug, Clone, Serialize)]
pub struct Signal {
    pub id: &'static str,
    pub group: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    pub unit: &'static str,
    /// For `choice`; for `bool`, the words for true and false.
    pub values: Vec<Choice>,
    #[serde(skip)]
    def: &'static FieldDef,
}

/// The testable fields, in the page's order, in each language.
static SIGNALS_FR: LazyLock<Vec<Signal>> = LazyLock::new(|| build(Lang::Fr));
static SIGNALS_EN: LazyLock<Vec<Signal>> = LazyLock::new(|| build(Lang::En));

/// The testable fields in Jarvis's current language.
pub fn signals() -> &'static [Signal] {
    match crate::i18n::lang() {
        Lang::Fr => &SIGNALS_FR,
        Lang::En => &SIGNALS_EN,
    }
}

pub fn groups() -> &'static [&'static str] {
    match crate::i18n::lang() {
        Lang::Fr => GROUPS,
        Lang::En => GROUPS_EN,
    }
}

fn build(lang: Lang) -> Vec<Signal> {
    let en = lang == Lang::En;
    let pick = |fr: &'static str, e: &'static str| if en { e } else { fr };
    NAMES
        .iter()
        .filter_map(|&(id, group, fr, en_label)| {
            let def = FIELDS.iter().find(|f| f.id == id)?;
            let (kind, values) = match def.shape {
                Shape::Bool => (Kind::Bool, vec![choice("true", pick("oui", "yes")), choice("false", pick("non", "no"))]),
                Shape::Availability => (
                    Kind::Choice,
                    vec![
                        choice("active", pick("actif", "on")),
                        choice("inactive", pick("inactif", "off")),
                        choice("unavailable", pick("non installé", "not installed")),
                    ],
                ),
                Shape::Enum(states) => (
                    Kind::Choice,
                    states
                        .iter()
                        .filter(|s| s.ordinal != 0)
                        .map(|s| choice(&s.name.to_lowercase(), state_word(s.name, en)))
                        .collect(),
                ),
                Shape::Str => (Kind::Text, Vec::new()),
                Shape::F32 | Shape::I32 | Shape::I64 | Shape::U32 | Shape::Gauge => (Kind::Number, Vec::new()),
            };
            let group = if en { GROUPS_EN[group] } else { GROUPS[group] };
            Some(Signal { id, group, label: pick(fr, en_label), kind, unit: def.unit.unwrap_or(""), values, def })
        })
        .collect()
}

fn choice(id: &str, label: &str) -> Choice {
    Choice { id: id.into(), label: label.into() }
}

fn state_word(name: &str, en: bool) -> &str {
    STATES.iter().find(|(n, _, _)| *n == name).map_or(name, |(_, fr, e)| if en { e } else { fr })
}

pub fn signal(id: &str) -> Option<&'static Signal> {
    signals().iter().find(|s| s.id == id)
}

/// A value read from a frame, in the unit shown.
#[derive(Debug, Clone, PartialEq)]
pub enum Reading {
    Bool(bool),
    /// A choice id (lowercase state name, or active / inactive / unavailable).
    Choice(String),
    Number(f64),
    Text(String),
}

impl Signal {
    /// `None`: the frame has no data for this field.
    pub fn read(&self, frame: &TelemetryStreamResponse) -> Option<Reading> {
        let scale = |v: f64| v * self.def.transform.map_or(1.0, |t| t.multiply);
        Some(match self.def.read(frame)? {
            Value::Bool(b) => Reading::Bool(b),
            Value::Availability { enabled: false, .. } => Reading::Choice("unavailable".into()),
            Value::Availability { active, .. } => Reading::Choice(if active { "active" } else { "inactive" }.into()),
            Value::Enum { name: Some(name), ordinal } if ordinal != 0 => Reading::Choice(name.to_lowercase()),
            Value::Enum { .. } => return None,
            Value::Str("") => return None,
            Value::Str(s) => Reading::Text(s.to_owned()),
            Value::F32(v) if !v.is_finite() => return None,
            Value::F32(v) => Reading::Number(scale(v.into())),
            Value::Gauge { current, .. } => Reading::Number(scale(current.into())),
            Value::I32(v) => Reading::Number(scale(v.into())),
            Value::I64(v) => Reading::Number(scale(v as f64)),
            Value::U32(v) => Reading::Number(scale(v.into())),
        })
    }

    /// The reading in French, for reasons and the page.
    pub fn describe(&self, reading: &Reading) -> String {
        match reading {
            Reading::Bool(b) => if *b { tr("oui", "yes") } else { tr("non", "no") }.into(),
            Reading::Choice(id) => self.values.iter().find(|c| &c.id == id).map_or(id.clone(), |c| c.label.clone()),
            Reading::Number(v) => {
                let n = if v.abs() >= 100.0 || v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") };
                let n = if crate::i18n::lang() == Lang::Fr { n.replace('.', ",") } else { n };
                if self.unit.is_empty() { n } else { format!("{n} {}", self.unit) }
            }
            Reading::Text(t) => t.clone(),
        }
    }
}

/// How a [`Check`] compares.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    Is,
    Not,
    Below,
    Above,
    Contains,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum CheckValue {
    Bool(bool),
    Number(f64),
    Text(String),
}

/// One test on one field. `{ field = "qt_state", op = "is", value = "idle" }`
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Check {
    pub field: String,
    pub op: Op,
    pub value: CheckValue,
}

impl Check {
    /// The field, op and value fit together.
    pub fn validate(&self) -> Result<&'static Signal, String> {
        let s = signal(&self.field).ok_or_else(|| format!("unknown field {:?}", self.field))?;
        let ok = match (s.kind, self.op, &self.value) {
            (Kind::Bool, Op::Is | Op::Not, CheckValue::Bool(_)) => true,
            (Kind::Choice, Op::Is | Op::Not, CheckValue::Text(v)) => s.values.iter().any(|c| &c.id == v),
            (Kind::Number, Op::Below | Op::Above | Op::Is | Op::Not, CheckValue::Number(v)) => v.is_finite(),
            (Kind::Text, Op::Is | Op::Not | Op::Contains, CheckValue::Text(_)) => true,
            _ => false,
        };
        if ok { Ok(s) } else { Err(format!("{}: invalid test {:?} {:?}", self.field, self.op, self.value)) }
    }

    /// `Err(reason)` in French when the frame doesn't pass. No data blocks it.
    pub fn check(&self, frame: Option<&TelemetryStreamResponse>) -> Result<(), String> {
        let s = self.validate()?;
        self.check_reading(frame.and_then(|f| s.read(f)))
    }

    /// Same as [`Check::check`], on a reading taken elsewhere.
    pub fn check_reading(&self, have: Option<Reading>) -> Result<(), String> {
        let s = self.validate()?;
        let label = s.label.to_lowercase();
        let Some(have) = have else {
            return Err(match crate::i18n::lang() {
                Lang::Fr => format!("je ne connais pas la valeur « {label} »"),
                Lang::En => format!("I don't know the {label}"),
            });
        };
        let pass = match (&have, &self.value) {
            (Reading::Bool(a), CheckValue::Bool(b)) => a == b,
            (Reading::Choice(a), CheckValue::Text(b)) | (Reading::Text(a), CheckValue::Text(b)) => match self.op {
                Op::Contains => a.to_lowercase().contains(&b.to_lowercase()),
                _ => a.eq_ignore_ascii_case(b),
            },
            (Reading::Number(a), CheckValue::Number(b)) => match self.op {
                Op::Below => a < b,
                Op::Above => a > b,
                _ => (a - b).abs() < 0.5,
            },
            _ => false,
        };
        let pass = if self.op == Op::Not { !pass } else { pass };
        if pass { Ok(()) } else { Err(format!("{label}{} {}", tr(" :", ":"), s.describe(&have))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_telemetry_proto::v1::{VehicleFlight, VehicleFlightInstruments, VehicleFrame, VehicleState};

    fn frame(radar: f32, speed: f32) -> TelemetryStreamResponse {
        TelemetryStreamResponse {
            vehicle: Some(VehicleFrame {
                state: Some(VehicleState {
                    flight: Some(VehicleFlight {
                        instruments: Some(VehicleFlightInstruments { radar_altitude: radar, speed, ..Default::default() }),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
            }),
            ..Default::default()
        }
    }

    #[test]
    fn every_name_is_in_the_catalog() {
        for (id, _, _, _) in NAMES {
            assert!(signal(id).is_some(), "{id} isn't in the SDK's field catalog");
        }
    }

    #[test]
    fn numbers_compare_in_the_unit_shown() {
        let low = Check { field: "radar_alt".into(), op: Op::Below, value: CheckValue::Number(50.0) };
        assert!(low.check(Some(&frame(20.0, 0.0))).is_ok());
        assert_eq!(low.check(Some(&frame(120.0, 0.0))).unwrap_err(), "altitude radar (sol) : 120 m");
        // speed: m/s in the frame, km/h on screen.
        let slow = Check { field: "speed".into(), op: Op::Below, value: CheckValue::Number(100.0) };
        assert!(slow.check(Some(&frame(0.0, 20.0))).is_ok()); // 72 km/h
        assert!(slow.check(Some(&frame(0.0, 30.0))).is_err()); // 108 km/h
        assert!(low.check(None).unwrap_err().starts_with("je ne connais pas"));
    }

    #[test]
    fn validates_and_parses() {
        let c: Check = toml::from_str("field = \"qt_state\"\nop = \"is\"\nvalue = \"idle\"").unwrap();
        assert!(c.validate().is_ok());
        let n: Check = toml::from_str("field = \"radar_alt\"\nop = \"below\"\nvalue = 50").unwrap();
        assert_eq!(n.value, CheckValue::Number(50.0));
        assert!(n.validate().is_ok());
        let bad: Check = toml::from_str("field = \"qt_state\"\nop = \"is\"\nvalue = \"flying\"").unwrap();
        assert!(bad.validate().is_err());
        let bad: Check = toml::from_str("field = \"radar_alt\"\nop = \"is\"\nvalue = \"low\"").unwrap();
        assert!(bad.validate().is_err());
    }
}
