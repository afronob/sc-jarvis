//! Flight state read from telemetry frames, and the `when` conditions of commands.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use sc_telemetry_proto::v1::{TelemetryStreamResponse, VehicleComponentDeploymentState, VehicleMasterMode};

use crate::i18n::tr;
use crate::signals::{Check, CheckValue, Op, Reading};

/// Deployment state of a mechanical part: landing gear, VTOL, transformation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Deploy {
    Retracted,
    Deploying,
    Deployed,
    Retracting,
}

impl Deploy {
    fn from_proto(value: Option<i32>) -> Option<Self> {
        match VehicleComponentDeploymentState::try_from(value?).ok()? {
            VehicleComponentDeploymentState::Retracted => Some(Self::Retracted),
            VehicleComponentDeploymentState::Deploying => Some(Self::Deploying),
            VehicleComponentDeploymentState::Deployed => Some(Self::Deployed),
            VehicleComponentDeploymentState::Retracting => Some(Self::Retracting),
            VehicleComponentDeploymentState::Unspecified => None,
        }
    }

    /// Past participle in the current language (agreed with the part's gender in French).
    fn french(self, feminine: bool) -> &'static str {
        if crate::i18n::lang() == crate::i18n::Lang::En {
            return match self {
                Self::Retracted => "retracted",
                Self::Deployed => "deployed",
                Self::Deploying => "deploying",
                Self::Retracting => "retracting",
            };
        }
        match (self, feminine) {
            (Self::Retracted, false) => "rentré",
            (Self::Retracted, true) => "rentrée",
            (Self::Deployed, false) => "sorti",
            (Self::Deployed, true) => "déployée",
            (Self::Deploying, _) => "en cours de sortie",
            (Self::Retracting, _) => "en cours de rentrée",
        }
    }
}

/// Ship master mode: navigation, space combat maneuvering, stealth.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MasterMode {
    Nav,
    Scm,
    Stealth,
}

impl MasterMode {
    fn from_proto(value: i32) -> Option<Self> {
        match VehicleMasterMode::try_from(value).ok()? {
            VehicleMasterMode::Navigation => Some(Self::Nav),
            VehicleMasterMode::Scm => Some(Self::Scm),
            VehicleMasterMode::Stealth => Some(Self::Stealth),
            VehicleMasterMode::Unspecified => None,
        }
    }

    /// The value the SDK's catalog uses for this mode.
    pub fn catalog_id(self) -> &'static str {
        match self {
            Self::Nav => "navigation",
            Self::Scm => "scm",
            Self::Stealth => "stealth",
        }
    }

    pub fn french(self) -> &'static str {
        match self {
            Self::Nav => "NAV",
            Self::Scm => "SCM",
            Self::Stealth => crate::i18n::tr("furtif", "stealth"),
        }
    }
}

/// What the commands can test. `None` means the game doesn't say (no vehicle, on foot…).
/// Equality ignores `frame`, so it changes only when one of the named parts does.
#[derive(Debug, Clone, Default, Serialize)]
pub struct FlightState {
    /// The whole last frame, for the [`Check`]s on any catalog field. `None` in the mock.
    #[serde(skip)]
    pub frame: Option<Arc<TelemetryStreamResponse>>,
    pub vehicle: Option<String>,
    pub landed: Option<bool>,
    pub lights: Option<bool>,
    pub gear: Option<Deploy>,
    pub vtol: Option<Deploy>,
    pub transformation: Option<Deploy>,
    /// `None` when the vehicle has no master modes.
    pub master_mode: Option<MasterMode>,
    /// False while the ship is still switching into `master_mode`.
    pub master_spooled: bool,
}

impl PartialEq for FlightState {
    fn eq(&self, o: &Self) -> bool {
        (&self.vehicle, self.landed, self.lights, self.gear, self.vtol, self.transformation, self.master_mode, self.master_spooled)
            == (&o.vehicle, o.landed, o.lights, o.gear, o.vtol, o.transformation, o.master_mode, o.master_spooled)
    }
}

impl FlightState {
    /// The reading of a catalog field that this state names itself (gear, master mode…),
    /// so the mock answers too; else `None`.
    fn named(&self, field: &str) -> Option<Option<Reading>> {
        let deploy = |d: Option<Deploy>| d.map(|d| Reading::Choice(serde_plain(&d)));
        Some(match field {
            "gear" => deploy(self.gear),
            "vtol" => deploy(self.vtol),
            "transformation" => deploy(self.transformation),
            "is_landed" => self.landed.map(Reading::Bool),
            "lights" => self.lights.map(Reading::Bool),
            "master_mode" => self.master_mode.map(|m| Reading::Choice(m.catalog_id().into())),
            _ => return None,
        })
    }

    pub fn from_frame(frame: Option<&TelemetryStreamResponse>) -> Self {
        let Some(vehicle) = frame.and_then(|f| f.vehicle.as_ref()).and_then(|v| v.state.as_ref()) else {
            return Self::default();
        };
        let flight = vehicle.flight.as_ref().and_then(|f| f.state.as_ref());
        Self {
            frame: frame.map(|f| Arc::new(f.clone())),
            vehicle: Some(vehicle.name.clone()).filter(|n| !n.is_empty()),
            landed: flight.map(|f| f.is_landed),
            lights: Some(vehicle.lights_enabled),
            gear: flight.and_then(|f| Deploy::from_proto(f.gear)),
            vtol: flight.and_then(|f| Deploy::from_proto(f.vtol)),
            transformation: flight.and_then(|f| Deploy::from_proto(f.transformation)),
            master_mode: vehicle.master_mode.as_ref().and_then(|m| MasterMode::from_proto(m.mode)),
            master_spooled: vehicle.master_mode.as_ref().is_some_and(|m| m.spooled),
        }
    }

    /// One line for the log, in French.
    pub fn describe(&self) -> String {
        let mut parts = Vec::new();
        match &self.vehicle {
            Some(name) => parts.push(name.clone()),
            None if self == &Self::default() => return tr("aucun véhicule", "no vehicle").into(),
            None => {}
        }
        if let Some(gear) = self.gear {
            parts.push(format!("{} {}", tr("train", "gear"), gear.french(false)));
        }
        if let Some(vtol) = self.vtol {
            parts.push(format!("VTOL {}", vtol.french(false)));
        }
        if let Some(t) = self.transformation {
            parts.push(format!("transformation {}", t.french(true)));
        }
        if let Some(mode) = self.master_mode {
            parts.push(format!("mode {}{}", mode.french(), if self.master_spooled { "" } else { tr(" (en cours)", " (switching)") }));
        }
        if let Some(landed) = self.landed {
            parts.push(if landed { tr("posé", "landed") } else { tr("en vol", "flying") }.into());
        }
        if let Some(lights) = self.lights {
            parts.push(if lights { tr("feux allumés", "lights on") } else { tr("feux éteints", "lights off") }.into());
        }
        parts.join(", ")
    }
}

/// Conditions a command needs before it runs. Every field set must match.
///
/// ```toml
/// when = { gear = "retracted" }
/// when = { landed = false, lights = false }
/// when = { master_mode = "scm" }
/// ```
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct When {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gear: Option<Deploy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vtol: Option<Deploy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transformation: Option<Deploy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub landed: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lights: Option<bool>,
    /// nav, scm or stealth; met only once the ship has finished switching.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub master_mode: Option<MasterMode>,
    /// Tests on any field of the SDK's catalog; all must pass.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub checks: Vec<Check>,
}

impl When {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// Every check names a known field with a fitting test.
    pub fn validate(&self) -> Result<(), String> {
        self.checks.iter().try_for_each(|c| c.validate().map(|_| ()))
    }

    /// `Err(reason)`, in the reply language, when the state doesn't allow the command.
    /// An unknown state blocks the command: better to do nothing than the opposite.
    pub fn check(&self, state: &FlightState) -> Result<(), String> {
        crate::i18n::speaking(|| self.check_now(state))
    }

    fn check_now(&self, state: &FlightState) -> Result<(), String> {
        deploy((tr("le train", "the landing gear"), tr("du train", "the landing gear")), false, self.gear, state.gear)?;
        deploy((tr("le VTOL", "VTOL"), tr("du VTOL", "VTOL")), false, self.vtol, state.vtol)?;
        deploy((tr("la transformation", "the transformation"), tr("de la transformation", "the transformation")), true, self.transformation, state.transformation)?;
        if let Some(want) = self.landed {
            match state.landed {
                None => return Err(tr("je ne sais pas si le vaisseau est posé", "I don't know if the ship is landed").into()),
                Some(true) if !want => return Err(tr("le vaisseau est posé", "the ship is landed").into()),
                Some(false) if want => return Err(tr("le vaisseau est en vol", "the ship is flying").into()),
                _ => {}
            }
        }
        if let Some(want) = self.lights {
            match state.lights {
                None => return Err(tr("je ne connais pas l'état des feux", "I don't know the lights' state").into()),
                Some(true) if !want => return Err(tr("les feux sont déjà allumés", "the lights are already on").into()),
                Some(false) if want => return Err(tr("les feux sont déjà éteints", "the lights are already off").into()),
                _ => {}
            }
        }
        if let Some(want) = self.master_mode {
            match state.master_mode {
                None => return Err(tr("je ne connais pas le mode du vaisseau", "I don't know the ship's mode").into()),
                Some(have) if have != want => return Err(format!("{} {}", tr("le vaisseau est déjà en mode", "the ship is already in"), have.french()) + tr("", " mode")),
                Some(have) if !state.master_spooled => return Err(format!("{} {}", tr("le vaisseau passe en mode", "the ship is switching to"), have.french()) + tr("", " mode")),
                _ => {}
            }
        }
        for c in &self.checks {
            // "is" on a part the state names: the reasons above, aware of moving parts.
            if let Some(legacy) = c.legacy() {
                legacy.check(state)?;
                continue;
            }
            match state.named(&c.field) {
                Some(reading) => c.check_reading(reading)?,
                None => c.check(state.frame.as_deref())?,
            }
        }
        Ok(())
    }
}

impl Check {
    /// The legacy condition for "is" on gear, VTOL, transformation, landed, lights or mode.
    fn legacy(&self) -> Option<When> {
        if self.op != Op::Is {
            return None;
        }
        let text = || match &self.value { CheckValue::Text(t) => Some(t.as_str()), _ => None };
        let flag = || match &self.value { CheckValue::Bool(b) => Some(*b), _ => None };
        let deploy = || text().and_then(|t| serde_json::from_value::<Deploy>(serde_json::Value::String(t.into())).ok());
        let mut w = When::default();
        match self.field.as_str() {
            "gear" => w.gear = Some(deploy()?),
            "vtol" => w.vtol = Some(deploy()?),
            "transformation" => w.transformation = Some(deploy()?),
            "is_landed" => w.landed = Some(flag()?),
            "lights" => w.lights = Some(flag()?),
            "master_mode" => {
                w.master_mode = Some(match text()? {
                    "navigation" => MasterMode::Nav,
                    "scm" => MasterMode::Scm,
                    "stealth" => MasterMode::Stealth,
                    _ => return None,
                })
            }
            _ => return None,
        }
        Some(w)
    }
}

/// A unit enum's serde name ("retracted").
fn serde_plain<T: Serialize>(v: &T) -> String {
    serde_json::to_value(v).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
}

/// `names`: the part as a subject ("le train") and after "état" ("du train").
fn deploy(names: (&str, &str), feminine: bool, want: Option<Deploy>, have: Option<Deploy>) -> Result<(), String> {
    let Some(want) = want else { return Ok(()) };
    let (name, of_name) = names;
    match have {
        None => Err(format!("{} {of_name}", tr("je ne connais pas l'état", "I don't know the state of"))),
        Some(have) if have == want => Ok(()),
        Some(have @ (Deploy::Deploying | Deploy::Retracting)) => Err(format!("{name} {} {}", tr("est", "is"), have.french(feminine))),
        Some(have) => Err(format!("{name} {} {}", tr("est déjà", "is already"), have.french(feminine))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gear(g: Deploy) -> FlightState {
        FlightState { gear: Some(g), landed: Some(true), ..Default::default() }
    }

    #[test]
    fn gear_condition() {
        let when = When { gear: Some(Deploy::Retracted), ..Default::default() };
        assert!(when.check(&gear(Deploy::Retracted)).is_ok());
        assert_eq!(when.check(&gear(Deploy::Deployed)).unwrap_err(), "le train est déjà sorti");
        assert_eq!(when.check(&gear(Deploy::Deploying)).unwrap_err(), "le train est en cours de sortie");
        assert_eq!(when.check(&FlightState::default()).unwrap_err(), "je ne connais pas l'état du train");
        assert!(When::default().check(&FlightState::default()).is_ok());
    }

    #[test]
    fn master_mode_condition() {
        let when = When { master_mode: Some(MasterMode::Scm), ..Default::default() };
        let state = |mode, spooled| FlightState { master_mode: Some(mode), master_spooled: spooled, ..Default::default() };
        assert!(when.check(&state(MasterMode::Scm, true)).is_ok());
        assert_eq!(when.check(&state(MasterMode::Scm, false)).unwrap_err(), "le vaisseau passe en mode SCM");
        assert_eq!(when.check(&state(MasterMode::Nav, true)).unwrap_err(), "le vaisseau est déjà en mode NAV");
        assert_eq!(when.check(&FlightState::default()).unwrap_err(), "je ne connais pas le mode du vaisseau");
        let parsed: When = toml::from_str("master_mode = \"nav\"").unwrap();
        assert_eq!(parsed.master_mode, Some(MasterMode::Nav));
        assert!(toml::from_str::<When>("master_mode = \"cruise\"").is_err());
        assert_eq!(state(MasterMode::Nav, false).describe(), "mode NAV (en cours)");
    }

    #[test]
    fn catalog_checks() {
        let when: When = toml::from_str("checks = [{ field = \"gear\", op = \"is\", value = \"deployed\" }, { field = \"master_mode\", op = \"not\", value = \"stealth\" }]").unwrap();
        assert!(when.validate().is_ok());
        let ok = FlightState { gear: Some(Deploy::Deployed), master_mode: Some(MasterMode::Scm), master_spooled: true, ..Default::default() };
        assert!(when.check(&ok).is_ok());
        assert_eq!(when.check(&gear(Deploy::Deploying)).unwrap_err(), "le train est en cours de sortie");
        let stealth = FlightState { master_mode: Some(MasterMode::Stealth), master_spooled: true, ..ok };
        assert_eq!(when.check(&stealth).unwrap_err(), "mode (nav / scm / furtif) : furtif");
        // A field only the frame carries: unknown without one.
        let qt: When = toml::from_str("checks = [{ field = \"qt_state\", op = \"is\", value = \"idle\" }]").unwrap();
        assert!(qt.check(&FlightState::default()).unwrap_err().starts_with("je ne connais pas"));
        let bad: When = toml::from_str("checks = [{ field = \"nope\", op = \"is\", value = true }]").unwrap();
        assert!(bad.validate().is_err());
    }

    #[test]
    fn parses_from_toml() {
        let when: When = toml::from_str("gear = \"deployed\"\nlanded = false").unwrap();
        assert_eq!(when.gear, Some(Deploy::Deployed));
        assert_eq!(when.landed, Some(false));
        assert!(toml::from_str::<When>("gaer = \"deployed\"").is_err());
    }
}
