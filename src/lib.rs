//! Shared helpers for sc-jarvis: connection setup, passphrase input and the mock game.

pub mod admin_server;
pub mod game_labels;
pub mod i18n;
pub mod p4k;
pub mod ptt;
pub mod signals;
pub mod commands;
pub mod components;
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
/// The Star Citizen SDK tag this build uses (from Cargo.toml). Its protocol must match the game.
pub const SDK_TAG: &str = env!("SC_SDK_TAG");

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

/// Windows: start a console child (jarvis, Piper, PowerShell) without opening a console
/// window, which the desktop app (a GUI process) would otherwise get for each of them.
pub(crate) fn no_window(cmd: &mut std::process::Command) -> &mut std::process::Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    cmd
}

/// Where the passphrase comes from: `"environment"` (wins), `"file"` (`.env`) or `None`.
pub fn passphrase_source() -> Option<&'static str> {
    if std::env::var(PASSPHRASE_ENV).is_ok_and(|v| !v.trim().is_empty()) {
        Some("environment")
    } else if std::fs::read_to_string(ENV_FILE).ok().and_then(|t| env_file_value(&t, PASSPHRASE_ENV)).is_some() {
        Some("file")
    } else {
        None
    }
}

/// Writes (or with `None` removes) the passphrase line of `.env`, keeping every other line.
pub fn save_env_passphrase(value: Option<&str>) -> io::Result<()> {
    let text = std::fs::read_to_string(ENV_FILE).unwrap_or_default();
    let text = with_env_value(&text, PASSPHRASE_ENV, value).map_err(|e| io::Error::new(io::ErrorKind::InvalidInput, e))?;
    let tmp = format!("{ENV_FILE}.tmp");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, ENV_FILE)
}

/// `.env` text with `key` set to `value` (or removed), other lines kept as they are.
fn with_env_value(text: &str, key: &str, value: Option<&str>) -> Result<String, &'static str> {
    let mut lines: Vec<String> = text
        .lines()
        .filter(|line| {
            let l = line.trim();
            let l = l.strip_prefix("export ").unwrap_or(l);
            l.starts_with('#') || l.split_once('=').is_none_or(|(k, _)| k.trim() != key)
        })
        .map(str::to_owned)
        .collect();
    if let Some(v) = value.map(str::trim).filter(|v| !v.is_empty()) {
        if v.contains(['\n', '\r']) {
            return Err("la passphrase tient sur une seule ligne");
        }
        let quoted = if v.contains([' ', '#', '\'', '"']) {
            if v.contains('"') {
                if v.contains('\'') {
                    return Err("la passphrase ne peut pas contenir à la fois ' et \"");
                }
                format!("'{v}'")
            } else {
                format!("\"{v}\"")
            }
        } else {
            v.to_owned()
        };
        lines.push(format!("{key}={quoted}"));
    }
    let mut out = lines.join("\n");
    out.push('\n');
    Ok(out)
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
    use super::{env_file_value, with_env_value};

    #[test]
    fn writes_the_env_file_value() {
        let text = "# comment\nOTHER=1\nexport SC_TELEMETRY_PASSPHRASE=old\n";
        let new = with_env_value(text, "SC_TELEMETRY_PASSPHRASE", Some(" new-pass ")).unwrap();
        assert_eq!(new, "# comment\nOTHER=1\nSC_TELEMETRY_PASSPHRASE=new-pass\n");
        assert_eq!(env_file_value(&new, "SC_TELEMETRY_PASSPHRASE").as_deref(), Some("new-pass"));
        for v in ["two words", "with#hash", "it's", "say \"hi\""] {
            let t = with_env_value("", "K", Some(v)).unwrap();
            assert_eq!(env_file_value(&t, "K").as_deref(), Some(v), "{t}");
        }
        assert_eq!(with_env_value(text, "SC_TELEMETRY_PASSPHRASE", None).unwrap(), "# comment\nOTHER=1\n");
        assert!(with_env_value("", "K", Some("a\nb")).is_err());
        assert!(with_env_value("", "K", Some("a'b\"c")).is_err());
    }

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
