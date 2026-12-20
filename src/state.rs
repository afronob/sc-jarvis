//! Flight state read from telemetry frames, and the `when` conditions of commands.

use serde::{Deserialize, Serialize};
use sc_telemetry_proto::v1::{TelemetryStreamResponse, VehicleComponentDeploymentState};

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

/// What the commands can test. `None` means the game doesn't say (no vehicle, on foot…).
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct FlightState {
    pub vehicle: Option<String>,
    pub landed: Option<bool>,
    pub lights: Option<bool>,
    pub gear: Option<Deploy>,
    pub vtol: Option<Deploy>,
    pub transformation: Option<Deploy>,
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
    fn parses_from_toml() {
        let when: When = toml::from_str("gear = \"deployed\"\nlanded = false").unwrap();
        assert_eq!(when.gear, Some(Deploy::Deployed));
        assert_eq!(when.landed, Some(false));
        assert!(toml::from_str::<When>("gaer = \"deployed\"").is_err());
    }
}
