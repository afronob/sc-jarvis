//! The game connection: triggers actions and publishes the flight state.
//!
//! - Live: the SDK's stream task. It reconnects on its own when the game restarts,
//!   and each frame updates the [`FlightState`].
//! - Mock: the SDK mock for the action list and triggers. The mock sends no flight
//!   state, so the landing gear and the master mode are simulated here:
//!   `v_toggle_landing_system` moves the gear, `v_master_mode_set_nav` / `_scm` switch modes.

use std::time::Duration;

use anyhow::Result;
use sc_telemetry_client::stream::{self, ConnectionStatus, Dial, GameTask, Receivers};
use sc_telemetry_client::{Link, Passphrase};
use sc_telemetry_proto::v1::TriggerableAction;
use tokio::sync::watch;

use crate::state::{Deploy, FlightState, MasterMode};
use crate::Session;

/// Time the simulated gear takes to move.
const MOCK_GEAR_TIME: Duration = Duration::from_millis(1500);
const GEAR_TOGGLE: &str = "v_toggle_landing_system";
/// Time the simulated ship takes to spool into a master mode.
const MOCK_SPOOL_TIME: Duration = Duration::from_millis(1000);

pub struct Game {
    inner: Inner,
    state_tx: watch::Sender<FlightState>,
}

enum Inner {
    Mock(Session),
    Live { rx: Receivers, task: GameTask },
}

impl Drop for Game {
    fn drop(&mut self) {
        if let Inner::Live { task, .. } = &self.inner {
            task.abort();
        }
    }
}

impl Game {
    /// The in-process mock, with a landed ship, gear retracted.
    pub async fn mock() -> Result<Self> {
        let session = crate::open_session(true).await?;
        let state = FlightState {
            vehicle: Some(crate::i18n::tr("Vaisseau simulé", "Simulated ship").into()),
            landed: Some(true),
            lights: Some(false),
            gear: Some(Deploy::Retracted),
            master_mode: Some(MasterMode::Nav),
            master_spooled: true,
            ..FlightState::default()
        };
        let (state_tx, _) = watch::channel(state);
        Ok(Self { inner: Inner::Mock(session), state_tx })
    }

    /// The real game at [`crate::GAME_ADDR`]. Returns at once; the task keeps dialling.
    pub fn live(passphrase: Passphrase) -> Self {
        let (senders, rx) = stream::channels();
        let task = stream::spawn(
            Dial { addr: crate::GAME_ADDR.to_owned(), passphrase: Some(passphrase), after_rejection: false, fast_until: None },
            senders,
        );
        let (state_tx, _) = watch::channel(FlightState::default());
        let tx = state_tx.clone();
        let mut frames = rx.frames.clone();
        tokio::spawn(async move {
            loop {
                let state = FlightState::from_frame(frames.borrow_and_update().as_ref());
                // Every frame: waits on a number (altitude, speed…) need each new value.
                tx.send_replace(state);
                if frames.changed().await.is_err() {
                    break;
                }
            }
        });
        Self { inner: Inner::Live { rx, task }, state_tx }
    }

    pub fn is_mock(&self) -> bool {
        matches!(self.inner, Inner::Mock(_))
    }

    /// Waits until connected (`true`) or `timeout` passes (`false`, the task keeps trying).
    /// Fails if the game refuses the passphrase.
    pub async fn wait_connected(&self, timeout: Duration) -> Result<bool> {
        let Inner::Live { rx, .. } = &self.inner else { return Ok(true) };
        let mut status = rx.status.clone();
        let wait = async {
            status
                .wait_for(|s| matches!(s, ConnectionStatus::Connected | ConnectionStatus::Unauthenticated))
                .await
                .map(|s| s.clone())
        };
        match tokio::time::timeout(timeout, wait).await {
            Ok(Ok(ConnectionStatus::Unauthenticated)) => anyhow::bail!("the game refused the passphrase"),
            Ok(_) => Ok(true),
            Err(_) => Ok(false),
        }
    }

    /// Connection status in a few words.
    pub fn status(&self) -> String {
        match &self.inner {
            Inner::Mock(_) => "mock".into(),
            Inner::Live { rx, .. } => match &*rx.status.borrow() {
                ConnectionStatus::Connected => "connected".into(),
                ConnectionStatus::Connecting => "connecting".into(),
                ConnectionStatus::Unauthenticated => "passphrase refused".into(),
                ConnectionStatus::Disconnected { last_error: Some(e) } => format!("disconnected: {e}"),
                _ => "disconnected".into(),
            },
        }
    }

    fn link(&self) -> Option<Link> {
        match &self.inner {
            Inner::Mock(session) => Some(session.link.clone()),
            Inner::Live { rx, .. } => rx.channel.borrow().clone(),
        }
    }

    /// The game's allowlist. Empty while not connected.
    pub async fn actions(&self) -> Result<Vec<TriggerableAction>> {
        match &self.inner {
            Inner::Mock(session) => Ok(sc_telemetry_client::list_triggerable_actions(&session.link).await?),
            Inner::Live { rx, .. } => {
                let cached = rx.actions.borrow().clone();
                match (cached, self.link()) {
                    (Some(list), _) => Ok(list.to_vec()),
                    (None, Some(link)) => Ok(sc_telemetry_client::list_triggerable_actions(&link).await?),
                    (None, None) => Ok(Vec::new()),
                }
            }
        }
    }

    /// Follows the flight state.
    pub fn state(&self) -> watch::Receiver<FlightState> {
        self.state_tx.subscribe()
    }

    pub fn current_state(&self) -> FlightState {
        self.state_tx.borrow().clone()
    }

    /// Triggers `action`. `Ok` carries the game's status name (OK or a refusal);
    /// `Err` is a French reason when nothing reached the game.
    pub async fn trigger(&self, action: &str, hold_ms: Option<u32>) -> Result<String, String> {
        let Some(link) = self.link() else {
            return Err(format!("{} ({})", crate::i18n::tr("le jeu n'est pas connecté", "the game isn't connected"), self.status()));
        };
        let status = sc_telemetry_client::trigger_game_action(&link, action, hold_ms)
            .await
            .map_err(|e| format!("erreur de connexion au jeu : {e}"))?;
        let name = status.as_str_name().to_owned();
        if self.is_mock() && name.ends_with("_OK") {
            match action {
                GEAR_TOGGLE => self.simulate_gear(),
                "v_master_mode_set_nav" => self.simulate_master_mode(MasterMode::Nav),
                "v_master_mode_set_scm" => self.simulate_master_mode(MasterMode::Scm),
                // Assumed order: the game's own may differ.
                "v_master_mode_cycle" => {
                    let next = match self.state_tx.borrow().master_mode {
                        Some(MasterMode::Nav) => MasterMode::Scm,
                        Some(MasterMode::Scm) => MasterMode::Stealth,
                        _ => MasterMode::Nav,
                    };
                    self.simulate_master_mode(next)
                }
                _ => {}
            }
        }
        Ok(name)
    }

    /// Mock only: switches the master mode, spooled after [`MOCK_SPOOL_TIME`].
    fn simulate_master_mode(&self, mode: MasterMode) {
        if self.state_tx.borrow().master_mode == Some(mode) {
            return;
        }
        self.state_tx.send_modify(|s| {
            s.master_mode = Some(mode);
            s.master_spooled = false;
        });
        let tx = self.state_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(MOCK_SPOOL_TIME).await;
            tx.send_if_modified(|s| if s.master_mode == Some(mode) && !s.master_spooled { s.master_spooled = true; true } else { false });
        });
    }

    /// Mock only: starts the gear moving, then settles it after [`MOCK_GEAR_TIME`].
    /// A toggle while it moves reverses it, as in the game.
    fn simulate_gear(&self) {
        let (moving, end) = match self.state_tx.borrow().gear {
            Some(Deploy::Retracted | Deploy::Retracting) => (Deploy::Deploying, Deploy::Deployed),
            _ => (Deploy::Retracting, Deploy::Retracted),
        };
        self.state_tx.send_modify(|s| s.gear = Some(moving));
        let tx = self.state_tx.clone();
        tokio::spawn(async move {
            tokio::time::sleep(MOCK_GEAR_TIME).await;
            // Only settle if no later toggle changed the direction.
            tx.send_if_modified(|s| if s.gear == Some(moving) { s.gear = Some(end); true } else { false });
        });
    }
}
