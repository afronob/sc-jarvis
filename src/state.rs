//! Flight state read from telemetry frames, and the `when` conditions of commands.

use serde::{Deserialize, Serialize};
use sc_telemetry_proto::v1::{TelemetryStreamResponse, VehicleComponentDeploymentState, VehicleMasterMode};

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

    /// French past participle, agreed with the part's gender.
    fn french(self, feminine: bool) -> &'static str {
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

    pub fn french(self) -> &'static str {
        match self {
            Self::Nav => "NAV",
            Self::Scm => "SCM",
            Self::Stealth => "furtif",
        }
    }
}

/// What the commands can test. `None` means the game doesn't say (no vehicle, on foot…).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FlightState {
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

impl FlightState {
    pub fn from_frame(frame: Option<&TelemetryStreamResponse>) -> Self {
        let Some(vehicle) = frame.and_then(|f| f.vehicle.as_ref()).and_then(|v| v.state.as_ref()) else {
            return Self::default();
        };
        let flight = vehicle.flight.as_ref().and_then(|f| f.state.as_ref());
        Self {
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
            None if self == &Self::default() => return "aucun véhicule".into(),
            None => {}
        }
        if let Some(gear) = self.gear {
            parts.push(format!("train {}", gear.french(false)));
        }
        if let Some(vtol) = self.vtol {
            parts.push(format!("VTOL {}", vtol.french(false)));
        }
        if let Some(t) = self.transformation {
            parts.push(format!("transformation {}", t.french(true)));
        }
        if let Some(mode) = self.master_mode {
            parts.push(format!("mode {}{}", mode.french(), if self.master_spooled { "" } else { " (en cours)" }));
        }
        if let Some(landed) = self.landed {
            parts.push(if landed { "posé" } else { "en vol" }.into());
        }
        if let Some(lights) = self.lights {
            parts.push(if lights { "feux allumés" } else { "feux éteints" }.into());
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
}

impl When {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// `Err(reason)`, in French, when the state doesn't allow the command.
    /// An unknown state blocks the command: better to do nothing than the opposite.
    pub fn check(&self, state: &FlightState) -> Result<(), String> {
        deploy(("le train", "du train"), false, self.gear, state.gear)?;
        deploy(("le VTOL", "du VTOL"), false, self.vtol, state.vtol)?;
        deploy(("la transformation", "de la transformation"), true, self.transformation, state.transformation)?;
        if let Some(want) = self.landed {
            match state.landed {
                None => return Err("je ne sais pas si le vaisseau est posé".into()),
                Some(true) if !want => return Err("le vaisseau est posé".into()),
                Some(false) if want => return Err("le vaisseau est en vol".into()),
                _ => {}
            }
        }
        if let Some(want) = self.lights {
            match state.lights {
                None => return Err("je ne connais pas l'état des feux".into()),
                Some(true) if !want => return Err("les feux sont déjà allumés".into()),
                Some(false) if want => return Err("les feux sont déjà éteints".into()),
                _ => {}
            }
        }
        if let Some(want) = self.master_mode {
            match state.master_mode {
                None => return Err("je ne connais pas le mode du vaisseau".into()),
                Some(have) if have != want => return Err(format!("le vaisseau est déjà en mode {}", have.french())),
                Some(have) if !state.master_spooled => return Err(format!("le vaisseau passe en mode {}", have.french())),
                _ => {}
            }
        }
        Ok(())
    }
}

/// `names`: the part as a subject ("le train") and after "état" ("du train").
fn deploy(names: (&str, &str), feminine: bool, want: Option<Deploy>, have: Option<Deploy>) -> Result<(), String> {
    let Some(want) = want else { return Ok(()) };
    let (name, of_name) = names;
    match have {
        None => Err(format!("je ne connais pas l'état {of_name}")),
        Some(have) if have == want => Ok(()),
        Some(have @ (Deploy::Deploying | Deploy::Retracting)) => Err(format!("{name} est {}", have.french(feminine))),
        Some(have) => Err(format!("{name} est déjà {}", have.french(feminine))),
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
    fn parses_from_toml() {
        let when: When = toml::from_str("gear = \"deployed\"\nlanded = false").unwrap();
        assert_eq!(when.gear, Some(Deploy::Deployed));
        assert_eq!(when.landed, Some(false));
        assert!(toml::from_str::<When>("gaer = \"deployed\"").is_err());
    }
}
