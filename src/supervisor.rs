//! Starts and stops jarvis as a child process of jarvis-admin.
//!
//! The child gets the same config and log files as the admin page. Its events reach the
//! page through the log; stdout and stderr are drained, and the last stderr lines go to
//! the log if jarvis exits with an error.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{bail, Context, Result};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};
use tokio::sync::{oneshot, Mutex};

use crate::journal::{Event, Journal};

/// Stderr lines kept to explain a crash.
const STDERR_KEEP: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    /// In-process mock game.
    Mock,
    /// Real game, actions triggered.
    Live,
    /// Real game, nothing triggered.
    DryRun,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Input {
    Microphone,
    /// Phrases typed in the admin page, sent on jarvis's stdin.
    Text,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Launch {
    pub mode: Mode,
    pub input: Input,
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub running: bool,
    pub pid: Option<u32>,
    pub launch: Option<Launch>,
    /// Unix ms.
    pub started: Option<u64>,
    /// The passphrase is in the admin's environment or `.env`, so live mode needs none from the page.
    pub passphrase_in_env: bool,
    /// "environment", "file" (.env) or null. Never the passphrase itself.
    pub passphrase_source: Option<&'static str>,
    pub binary: String,
}

struct Running {
    pid: u32,
    launch: Launch,
    started: u64,
    stdin: Option<ChildStdin>,
    kill: Option<oneshot::Sender<()>>,
    /// Kept in memory for a restart only; never written anywhere.
    passphrase: Option<String>,
}

pub struct Supervisor {
    binary: PathBuf,
    config: PathBuf,
    log: PathBuf,
    journal: Arc<Journal>,
    running: Arc<Mutex<Option<Running>>>,
}

fn now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

impl Supervisor {
    /// jarvis is looked up next to the running jarvis-admin executable.
    pub fn new(config: PathBuf, log: PathBuf, journal: Arc<Journal>) -> Self {
        let binary = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join(format!("jarvis{}", std::env::consts::EXE_SUFFIX))))
            .unwrap_or_else(|| PathBuf::from("jarvis"));
        Self { binary, config, log, journal, running: Arc::new(Mutex::new(None)) }
    }

    pub async fn status(&self) -> Status {
        let guard = self.running.lock().await;
        Status {
            running: guard.is_some(),
            pid: guard.as_ref().map(|r| r.pid),
            launch: guard.as_ref().map(|r| r.launch.clone()),
            started: guard.as_ref().map(|r| r.started),
            passphrase_in_env: crate::env_passphrase().is_some(),
            passphrase_source: crate::passphrase_source(),
            binary: self.binary.display().to_string(),
        }
    }

    /// Starts jarvis. `passphrase` (live modes) goes to the child's environment only,
    /// never on its command line.
    pub async fn start(&self, launch: Launch, passphrase: Option<String>) -> Result<Status> {
        let mut guard = self.running.lock().await;
        if guard.is_some() {
            bail!("{}", crate::i18n::tr("jarvis tourne déjà", "jarvis is already running"));
        }
        if !self.binary.exists() {
            bail!("{} introuvable : lancez `cargo build --bins`", self.binary.display());
        }
        let live = launch.mode != Mode::Mock;
        // From the page, else from the environment or .env (passed on, whatever jarvis's folder).
        let passphrase = passphrase.filter(|p| !p.trim().is_empty()).or_else(crate::env_passphrase);
        if live && passphrase.is_none() {
            bail!("{}", crate::i18n::tr("passphrase du jeu requise pour le mode jeu", "game passphrase needed for game mode"));
        }

        let mut cmd = Command::new(&self.binary);
        #[cfg(windows)]
        cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: the desktop app has no console
        cmd.arg("--config").arg(&self.config).arg("--log").arg(&self.log);
        match launch.mode {
            Mode::Mock => {
                cmd.arg("--mock");
            }
            Mode::DryRun => {
                cmd.arg("--dry-run");
            }
            Mode::Live => {}
        }
        if launch.input == Input::Text {
            cmd.arg("--text");
        }
        if let Some(p) = &passphrase {
            cmd.env(crate::PASSPHRASE_ENV, p);
        }
        cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
        let mut child = cmd.spawn().with_context(|| format!("starting {}", self.binary.display()))?;
        let pid = child.id().unwrap_or(0);

        drain(child.stdout.take(), None);
        let stderr_tail = Arc::new(std::sync::Mutex::new(VecDeque::new()));
        drain(child.stderr.take(), Some(stderr_tail.clone()));

        let (kill_tx, kill_rx) = oneshot::channel();
        *guard = Some(Running {
            pid,
            launch: launch.clone(),
            started: now_ms(),
            stdin: child.stdin.take(),
            kill: Some(kill_tx),
            passphrase,
        });
        drop(guard);

        let running = self.running.clone();
        let journal = self.journal.clone();
        tokio::spawn(async move {
            let stopped = tokio::select! {
                status = child.wait() => status.ok(),
                _ = kill_rx => {
                    let _ = child.kill().await;
                    None
                }
            };
            let mut text = match stopped {
                None => crate::i18n::tr("jarvis arrêté", "jarvis stopped").to_owned(),
                Some(s) if s.success() => crate::i18n::tr("jarvis s'est terminé", "jarvis exited").to_owned(),
                Some(s) => format!("{} ({s})", crate::i18n::tr("jarvis s'est arrêté avec une erreur", "jarvis stopped with an error")),
            };
            if stopped.is_some_and(|s| !s.success()) {
                let tail: Vec<String> = stderr_tail.lock().map(|t| t.iter().cloned().collect()).unwrap_or_default();
                if !tail.is_empty() {
                    text.push_str(" : ");
                    text.push_str(&tail.join(" | "));
                }
            }
            eprintln!("{text}");
            journal.log(Event::new("info").detail(text));
            let mut guard = running.lock().await;
            if guard.as_ref().is_some_and(|r| r.pid == pid) {
                *guard = None;
            }
        });

        self.journal.log(Event::new("info").detail(format!("{} (pid {pid})", crate::i18n::tr("jarvis lancé depuis la page", "jarvis started from the page"))));
        Ok(self.status().await)
    }

    pub async fn stop(&self) -> Result<()> {
        let mut guard = self.running.lock().await;
        let Some(running) = guard.as_mut() else { bail!("jarvis ne tourne pas") };
        if let Some(kill) = running.kill.take() {
            let _ = kill.send(());
        }
        // The wait task clears the state once the process is gone.
        drop(guard);
        for _ in 0..50 {
            if self.running.lock().await.is_none() {
                return Ok(());
            }
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        }
        bail!("{}", crate::i18n::tr("jarvis ne s'arrête pas", "jarvis won't stop"))
    }

    /// Stops jarvis and starts it again with the same mode, input and passphrase.
    pub async fn restart(&self) -> Result<Status> {
        let (launch, passphrase) = {
            let guard = self.running.lock().await;
            let Some(r) = guard.as_ref() else { bail!("jarvis ne tourne pas") };
            (r.launch.clone(), r.passphrase.clone())
        };
        self.stop().await?;
        self.start(launch, passphrase).await
    }

    /// Text mode: sends one phrase to jarvis, as if typed in its terminal.
    pub async fn say(&self, text: &str) -> Result<()> {
        let mut guard = self.running.lock().await;
        let Some(running) = guard.as_mut() else { bail!("jarvis ne tourne pas") };
        if running.launch.input != Input::Text {
            bail!("{}", crate::i18n::tr("jarvis écoute le micro : relancez-le en mode texte", "jarvis is listening to the microphone: restart it in text mode"));
        }
        let line = text.replace(['\r', '\n'], " ");
        let stdin = running.stdin.as_mut().context(crate::i18n::tr("entrée de jarvis fermée", "jarvis input closed"))?;
        stdin.write_all(format!("{line}\n").as_bytes()).await?;
        stdin.flush().await?;
        Ok(())
    }
}

/// Reads a child pipe to the end, so the child never blocks on a full pipe.
fn drain(pipe: Option<impl AsyncRead + Unpin + Send + 'static>, tail: Option<Arc<std::sync::Mutex<VecDeque<String>>>>) {
    let Some(pipe) = pipe else { return };
    tokio::spawn(async move {
        let mut lines = BufReader::new(pipe).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(tail) = &tail {
                if let Ok(mut t) = tail.lock() {
                    if t.len() == STDERR_KEEP {
                        t.pop_front();
                    }
                    t.push_back(line);
                }
            }
        }
    });
}
