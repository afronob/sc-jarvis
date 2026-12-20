//! Every telemetry field a condition can test, from the SDK's field catalog (`sc-field-catalog`),
//! with French names and groups for the admin page.
//!
//! A [`Check`] tests one field: `{ field = "radar_alt", op = "below", value = 50 }`. Numbers are
//! compared in the unit shown (after the catalog's transform: km/h, %, hPa…).

use std::sync::LazyLock;

use sc_field_catalog::{FieldDef, Shape, Value, FIELDS};
use sc_telemetry_proto::v1::TelemetryStreamResponse;
use serde::{Deserialize, Serialize};

/// Groups in the order the page shows them, then each field's group and French label.
/// Fields left out (force feedback, debug statistics) can't be tested.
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

const NAMES: &[(&str, usize, &str)] = &[
    ("is_landed", 0, "Posé"),
    ("gear", 0, "Train d'atterrissage"),
    ("vtol", 0, "VTOL"),
    ("transformation", 0, "Transformation"),
    ("lights", 0, "Feux extérieurs"),
    ("doors_open", 0, "Portes"),
    ("doors_lock", 0, "Verrouillage des portes"),
    ("master_mode", 1, "Mode (NAV / SCM / furtif)"),
    ("master_spooled", 1, "Changement de mode terminé"),
    ("ifcs_coupled", 1, "Vol couplé"),
    ("ifcs_esp", 1, "Précision du manche (ESP)"),
    ("ifcs_gravity_comp", 1, "Compensation de gravité"),
    ("ifcs_g_safe", 1, "G-Safe"),
    ("ifcs_cruise", 1, "Régulateur de croisière"),
    ("ifcs_speed_limiter", 1, "Limiteur de vitesse"),
    ("ifcs_prox_assist", 1, "Aide de proximité"),
    ("ifcs_prox_assist_landing", 1, "Aide de proximité à l'atterrissage"),
    ("ifcs_stability", 1, "Assistance de stabilité"),
    ("ifcs_core", 1, "IFCS principal"),
    ("ifcs_wind_comp", 1, "Compensation du vent"),
    ("ifcs_command_behaviour", 1, "Comportement des commandes"),
    ("ifcs_spacebrake_boost", 1, "Le frein spatial active le boost"),
    ("ifcs_g_safe_boost_off", 1, "G-Safe coupé par le boost"),
    ("speed", 2, "Vitesse"),
    ("alt", 2, "Altitude"),
    ("radar_alt", 2, "Altitude radar (sol)"),
    ("vsi", 2, "Vitesse verticale"),
    ("heading", 2, "Cap"),
    ("atmo_density", 2, "Densité atmosphérique"),
    ("g_current", 2, "Facteur de charge (G)"),
    ("g_max", 2, "Pic de G"),
    ("h2_fuel", 2, "Carburant hydrogène"),
    ("boost_engaged", 2, "Boost enclenché"),
    ("boost_reserves", 2, "Réserves de boost"),
    ("boost_output", 2, "Puissance du boost"),
    ("boost_critical", 2, "Réserves de boost critiques"),
    ("qt_state", 3, "État du saut"),
    ("qt_spool", 3, "Charge du moteur quantique"),
    ("qt_calib", 3, "Étalonnage"),
    ("qt_fuel", 3, "Carburant quantique"),
    ("qt_dest", 3, "Destination"),
    ("qt_eta", 3, "Arrivée dans"),
    ("qt_dist", 3, "Distance restante"),
    ("pwr_all", 4, "Tous les systèmes"),
    ("pwr_plants", 4, "Réacteurs"),
    ("pwr_engines", 4, "Moteurs"),
    ("pwr_weapons", 4, "Armes"),
    ("pwr_coolers", 4, "Refroidisseurs"),
    ("pwr_life_support", 4, "Support vie"),
    ("pwr_gravity_gen", 4, "Générateurs de gravité"),
    ("pwr_sensors", 4, "Capteurs et radar"),
    ("pwr_shields", 4, "Générateurs de boucliers"),
    ("pwr_shield_emitters", 4, "Émetteurs de boucliers"),
    ("hull", 5, "État de la coque"),
    ("shields", 5, "Boucliers"),
    ("shield_front", 5, "Bouclier avant"),
    ("shield_back", 5, "Bouclier arrière"),
    ("shield_left", 5, "Bouclier gauche"),
    ("shield_right", 5, "Bouclier droit"),
    ("ann_pwr", 6, "Alimentation"),
    ("ann_wpn", 6, "Armes"),
    ("ann_thr", 6, "Propulseurs"),
    ("ann_shld", 6, "Boucliers"),
    ("ann_cool", 6, "Refroidissement"),
    ("ann_qdrv", 6, "Moteur quantique"),
    ("ann_radr", 6, "Radar"),
    ("ann_prox", 6, "Proximité"),
    ("ann_hit", 6, "Impact"),
    ("ann_misl", 6, "Missile"),
    ("wpn_ready_count", 7, "Armes prêtes à tirer"),
    ("wpn_total_count", 7, "Armes installées"),
    ("wpn_preset_name", 7, "Préréglage d'armes"),
    ("wpn_gimbal", 7, "Cardans verrouillés"),
    ("wpn_stagger", 7, "Tir décalé"),
    ("wpn_decoys", 7, "Leurres restants"),
    ("wpn_noise", 7, "Brouilleurs restants"),
    ("wpn_prec_lines", 7, "Lignes de visée"),
    ("wpn_single_pip", 7, "Réticule unique"),
    ("wpn_lag_pip", 7, "Réticules compensés"),
    ("wpn_pip_fade", 7, "Réticules estompés"),
    ("wpn_magnified", 7, "Interface d'armes agrandie"),
    ("locomotion", 8, "Position du pilote"),
    ("crew_role", 8, "Rôle"),
    ("operator_mode", 8, "Mode opérateur"),
    ("seat_name", 8, "Siège"),
    ("player_name", 8, "Nom du joueur"),
    ("uec", 8, "Solde aUEC"),
    ("crime_stat", 8, "CrimeStat"),
    ("location", 9, "Lieu"),
    ("location_system", 9, "Système"),
    ("jurisdiction", 9, "Juridiction"),
    ("armistice_zone", 9, "Zone d'armistice"),
    ("health", 10, "Santé"),
    ("oxygen", 10, "Oxygène"),
    ("hunger", 10, "Faim"),
    ("thirst", 10, "Soif"),
    ("body_temp", 10, "Température corporelle"),
    ("heart_rate", 10, "Rythme cardiaque"),
    ("gravity", 10, "Gravité locale"),
    ("pressure", 10, "Pression"),
    ("intoxication", 10, "Intoxication"),
    ("ext_temp", 10, "Température extérieure"),
    ("ambient_radiation", 10, "Radiations"),
    ("breathable", 10, "Atmosphère respirable"),
    ("veh_name", 11, "Nom du véhicule"),
    ("veh_class", 11, "Classe"),
    ("veh_manufacturer", 11, "Constructeur"),
    ("veh_type", 11, "Type de véhicule"),
    ("hud_adv_scm", 12, "HUD avancé (SCM)"),
    ("hud_adv_nav", 12, "HUD avancé (NAV)"),
    ("hud_labels", 12, "Étiquettes du HUD"),
    ("course_prediction", 12, "Prédiction de trajectoire"),
    ("flight_light_amp", 12, "Amplification de lumière (cockpit)"),
    ("light_amp", 12, "Amplification de lumière"),
    ("turret_light_amp", 12, "Amplification de lumière (tourelle)"),
];

/// French words for the catalog's enum states, by state name.
const STATES: &[(&str, &str)] = &[
    ("RETRACTED", "rentré"),
    ("DEPLOYING", "en cours de sortie"),
    ("DEPLOYED", "sorti"),
    ("RETRACTING", "en cours de rentrée"),
    ("NAVIGATION", "NAV"),
    ("SCM", "SCM"),
    ("STEALTH", "furtif"),
    ("IDLE", "prêt"),
    ("ALIGNING", "alignement"),
    ("TRAVELING", "en saut"),
    ("COOLDOWN", "refroidissement"),
    ("SPACESHIP", "vaisseau"),
    ("GROUND", "véhicule terrestre"),
    ("GRAVLEV", "gravlev"),
    ("BOAT", "bateau"),
    ("OPENED", "ouvertes"),
    ("CLOSED", "fermées"),
    ("UNLOCKED", "déverrouillées"),
    ("LOCKED", "verrouillées"),
    ("NOMINAL", "normal"),
    ("OFF", "éteint"),
    ("MINOR_FLASHING", "alerte mineure (clignote)"),
    ("MINOR_ON", "alerte mineure"),
    ("MAJOR_FLASHING", "alerte majeure (clignote)"),
    ("MAJOR_ON", "alerte majeure"),
    ("ON_FOOT", "à pied"),
    ("EVA", "en EVA"),
    ("SEATED", "assis"),
    ("PILOT", "pilote"),
    ("GUNNER", "tireur"),
    ("CREW", "équipage"),
    ("INACTIVE", "inactif"),
    ("FLIGHT", "vol"),
    ("COMBAT", "combat"),
    ("TURRET", "tourelle"),
    ("MISSILE", "missiles"),
    ("SCANNING", "scan"),
    ("MINING", "minage"),
    ("QUANTUM_NAVIGATION", "navigation quantique"),
    ("REFUEL", "ravitaillement"),
    ("SALVAGE", "récupération"),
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

/// The testable fields, in the page's order.
pub static SIGNALS: LazyLock<Vec<Signal>> = LazyLock::new(|| {
    NAMES
        .iter()
        .filter_map(|&(id, group, label)| {
            let def = FIELDS.iter().find(|f| f.id == id)?;
            let (kind, values) = match def.shape {
                Shape::Bool => (Kind::Bool, vec![choice("true", "oui"), choice("false", "non")]),
                Shape::Availability => (
                    Kind::Choice,
                    vec![choice("active", "actif"), choice("inactive", "inactif"), choice("unavailable", "non installé")],
                ),
                Shape::Enum(states) => (
                    Kind::Choice,
                    states
                        .iter()
                        .filter(|s| s.ordinal != 0)
                        .map(|s| choice(&s.name.to_lowercase(), state_word(s.name)))
                        .collect(),
                ),
                Shape::Str => (Kind::Text, Vec::new()),
                Shape::F32 | Shape::I32 | Shape::I64 | Shape::U32 | Shape::Gauge => (Kind::Number, Vec::new()),
            };
            Some(Signal { id, group: GROUPS[group], label, kind, unit: def.unit.unwrap_or(""), values, def })
        })
        .collect()
});

fn choice(id: &str, label: &str) -> Choice {
    Choice { id: id.into(), label: label.into() }
}

fn state_word(name: &str) -> &str {
    STATES.iter().find(|(n, _)| *n == name).map_or(name, |(_, w)| w)
}

pub fn signal(id: &str) -> Option<&'static Signal> {
    SIGNALS.iter().find(|s| s.id == id)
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
            Reading::Bool(b) => if *b { "oui" } else { "non" }.into(),
            Reading::Choice(id) => self.values.iter().find(|c| &c.id == id).map_or(id.clone(), |c| c.label.clone()),
            Reading::Number(v) => {
                let n = if v.abs() >= 100.0 || v.fract() == 0.0 { format!("{v:.0}") } else { format!("{v:.1}") };
                let n = n.replace('.', ",");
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
            return Err(format!("je ne connais pas la valeur « {label} »"));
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
        if pass { Ok(()) } else { Err(format!("{label} : {}", s.describe(&have))) }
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
        for (id, _, _) in NAMES {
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
