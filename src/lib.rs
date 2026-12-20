//! Shared helpers for sc-jarvis: connection setup, passphrase input and the mock game.

pub mod commands;
pub mod flow;
pub mod game;
pub mod journal;
pub mod speech;
pub mod state;
pub mod supervisor;
pub mod voice;

use std::io::{self, BufRead, Write};

use sc_telemetry_client::{connect, Link, Passphrase};
use sc_telemetry_mock::MockServer;

/// Default address of the game telemetry service.
pub const GAME_ADDR: &str = "127.0.0.1:2942";

/// Environment variable read for the passphrase before asking on stdin.
pub const PASSPHRASE_ENV: &str = "SC_TELEMETRY_PASSPHRASE";

const MOCK_PASSPHRASE: &str = "mock";

/// Sample actions served by the mock. Placeholder ids only: the real list comes from the game.
const MOCK_ACTIONS: &[(&str, &str)] = &[
    ("v_toggle_landing_system", "spaceship_movement"),
    ("v_invoke_ping", "spaceship_radar"),
    ("v_toggle_quantum_mode", "spaceship_quantum"),
    ("v_shield_raise_level_forward", "spaceship_defensive"),
];

/// A live connection, plus the mock server when one runs in this process.
/// The mock stops when this value is dropped.
pub struct Session {
    pub link: Link,
    _mock: Option<MockServer>,
}

/// Connects to the mock (`use_mock`) or to the game, reading the passphrase from
/// `SC_TELEMETRY_PASSPHRASE` or stdin. The passphrase never goes on the command line.
pub async fn open_session(use_mock: bool) -> anyhow::Result<Session> {
    if use_mock {
        let mock = MockServer::builder()
            .actions(MOCK_ACTIONS.iter().copied())
            .passphrase(MOCK_PASSPHRASE)
            .start()
            .await;
        let passphrase = Passphrase::parse(MOCK_PASSPHRASE)?;
        let link = connect(&mock.addr().to_string(), passphrase.as_ref()).await?;
        return Ok(Session { link, _mock: Some(mock) });
    }

    let passphrase = game_passphrase()?;
    let link = connect(GAME_ADDR, Some(&passphrase)).await?;
    Ok(Session { link, _mock: None })
}

/// The game passphrase, from `SC_TELEMETRY_PASSPHRASE` or stdin. Never from the command line.
pub fn game_passphrase() -> anyhow::Result<Passphrase> {
    Passphrase::parse(&read_passphrase()?)?
        .ok_or_else(|| anyhow::anyhow!("no passphrase: copy it from Options > Comms, FOIP, VR & Head Tracking"))
}

fn read_passphrase() -> io::Result<String> {
    if let Ok(value) = std::env::var(PASSPHRASE_ENV) {
        return Ok(value);
    }
    eprint!("Game telemetry passphrase: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}
