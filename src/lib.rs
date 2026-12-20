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

/// Local file that may hold `SC_TELEMETRY_PASSPHRASE=...`, in the working folder. Ignored by git.
pub const ENV_FILE: &str = ".env";

const MOCK_PASSPHRASE: &str = "mock";

/// Actions served by the mock: a few real ids from the game's list (sc-5.0.4).
const MOCK_ACTIONS: &[(&str, &str)] = &[
    ("v_toggle_landing_system", "spaceship_movement"),
    ("v_master_mode_set_nav", "spaceship_movement"),
    ("v_master_mode_set_scm", "spaceship_movement"),
    ("v_master_mode_cycle", "spaceship_movement"),
    ("v_invoke_ping", "spaceship_radar"),
    ("v_power_toggle_shields", "spaceship_power"),
    ("v_set_quantum_mode", "seat_general"),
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

/// The passphrase from `SC_TELEMETRY_PASSPHRASE`, else from the `.env` file; `None` if neither
/// holds a non-empty value. The environment wins, so a shell can override the file.
pub fn env_passphrase() -> Option<String> {
    let from_env = std::env::var(PASSPHRASE_ENV).ok().filter(|v| !v.trim().is_empty());
    from_env.or_else(|| std::fs::read_to_string(ENV_FILE).ok().and_then(|text| env_file_value(&text, PASSPHRASE_ENV)))
}

/// The value of `key` in `.env` text: `KEY=value` lines, `#` comments, optional `export `
/// and quotes. Empty values count as missing.
fn env_file_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim();
        let line = line.strip_prefix("export ").unwrap_or(line);
        let (k, v) = line.split_once('=')?;
        if line.starts_with('#') || k.trim() != key {
            return None;
        }
        let v = v.trim();
        let v = [('"', '"'), ('\'', '\'')]
            .iter()
            .find_map(|(a, b)| v.strip_prefix(*a)?.strip_suffix(*b))
            .unwrap_or(v);
        Some(v.to_owned()).filter(|v| !v.is_empty())
    })
}

fn read_passphrase() -> io::Result<String> {
    if let Some(value) = env_passphrase() {
        return Ok(value);
    }
    eprint!("Game telemetry passphrase: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().lock().read_line(&mut line)?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::env_file_value;

    #[test]
    fn reads_the_env_file() {
        let key = "SC_TELEMETRY_PASSPHRASE";
        assert_eq!(env_file_value("# c\nSC_TELEMETRY_PASSPHRASE=abc-def\n", key).as_deref(), Some("abc-def"));
        assert_eq!(env_file_value("export SC_TELEMETRY_PASSPHRASE = \"a b\"", key).as_deref(), Some("a b"));
        assert_eq!(env_file_value("OTHER=x\nSC_TELEMETRY_PASSPHRASE='q'", key).as_deref(), Some("q"));
        assert_eq!(env_file_value("SC_TELEMETRY_PASSPHRASE=\n", key), None);
        assert_eq!(env_file_value("#SC_TELEMETRY_PASSPHRASE=x", key), None);
    }
}
