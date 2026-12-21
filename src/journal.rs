//! Jarvis's replies, and the event log that the admin page shows.
//!
//! The log is a JSON Lines file (one [`Event`] per line), appended by jarvis and
//! jarvis-admin, and read from a byte offset by the admin page.

use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::commands::{Command, CommandTable};

/// Default log file, next to commands.toml.
pub const DEFAULT_LOG: &str = "jarvis-log.jsonl";

const DEFAULT_OK: &[&str] = &["C'est fait.", "Bien reçu.", "Exécuté."];
const DEFAULT_SKIPPED: &[&str] = &["Inutile, {reason}.", "Je ne fais rien : {reason}."];
const DEFAULT_FAILED: &[&str] = &["Impossible : {reason}.", "Échec, {reason}."];
const DEFAULT_OK_EN: &[&str] = &["Done.", "Copy that.", "Executed."];
const DEFAULT_SKIPPED_EN: &[&str] = &["No need, {reason}.", "Nothing to do: {reason}."];
const DEFAULT_FAILED_EN: &[&str] = &["Unable: {reason}.", "Failed, {reason}."];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Ok,
    Skipped,
    Failed,
}

impl Outcome {
    pub fn kind(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Skipped => "skipped",
            Self::Failed => "failed",
        }
    }
}

/// Picks a reply for `outcome`: the command's own list, else the table's, else a built-in one.
pub fn reply(table: &CommandTable, command: &Command, outcome: Outcome, phrase: &str, reason: &str) -> String {
    let own = match outcome {
        Outcome::Ok => &command.replies.ok,
        Outcome::Skipped => &command.replies.skipped,
        Outcome::Failed => &command.replies.failed,
    };
    pick_reply(own, table, outcome, phrase, &command.action, reason)
}

/// Picks one of `own`, else of the table's replies for `outcome`, else a built-in one.
pub fn pick_reply(own: &[String], table: &CommandTable, outcome: Outcome, phrase: &str, action: &str, reason: &str) -> String {
    let mut list = own.to_vec();
    if list.is_empty() {
        list = match outcome {
            Outcome::Ok => table.replies.ok.clone(),
            Outcome::Skipped => table.replies.skipped.clone(),
            Outcome::Failed => table.replies.failed.clone(),
        };
    }
    if list.is_empty() {
        let en = crate::i18n::reply_lang() == crate::i18n::Lang::En;
        let builtin = match (outcome, en) {
            (Outcome::Ok, false) => DEFAULT_OK,
            (Outcome::Skipped, false) => DEFAULT_SKIPPED,
            (Outcome::Failed, false) => DEFAULT_FAILED,
            (Outcome::Ok, true) => DEFAULT_OK_EN,
            (Outcome::Skipped, true) => DEFAULT_SKIPPED_EN,
            (Outcome::Failed, true) => DEFAULT_FAILED_EN,
        };
        list = builtin.iter().map(|s| s.to_string()).collect();
    }
    let template = &list[random_index(list.len())];
    template.replace("{phrase}", phrase).replace("{action}", action).replace("{reason}", reason)
}

/// Good enough to vary replies; no need for a random crate.
pub(crate) fn random_index(len: usize) -> usize {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.subsec_nanos()).unwrap_or(0);
    (nanos as usize / 1000) % len
}

/// The reason, in the reply language, for a trigger status other than OK.
pub fn status_reason(status: &str) -> String {
    crate::i18n::speaking(|| status_reason_now(status))
}

fn status_reason_now(status: &str) -> String {
    use crate::i18n::tr;
    match status.trim_start_matches("TRIGGER_GAME_ACTION_STATUS_") {
        "UNKNOWN_ACTION" => tr("le jeu ne connaît pas cette action", "the game doesn't know this action").into(),
        "HOLD_NOT_ALLOWED" => tr("cette action ne peut pas être maintenue", "this action can't be held").into(),
        "MAP_INACTIVE" => tr("la commande n'est pas disponible ici", "the command isn't available here").into(),
        "RATE_LIMITED" => tr("trop de commandes à la suite", "too many commands in a row").into(),
        "FILTERED" => tr("le jeu a filtré l'action", "the game filtered the action").into(),
        "FAILED" => tr("le jeu a refusé l'action", "the game refused the action").into(),
        other => format!("{} {other}", tr("statut", "status")),
    }
}

/// One log line. `kind`: start, info, state, unknown, low, ok, skipped, failed, dry, test,
/// step (a workflow action not followed by a reply), say (a workflow's Say node).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Event {
    pub ts: u64,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phrase: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<serde_json::Value>,
}

impl Event {
    pub fn new(kind: &str) -> Self {
        let ts = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        Self { ts, kind: kind.to_owned(), ..Self::default() }
    }
    pub fn phrase(mut self, v: impl Into<String>) -> Self {
        self.phrase = Some(v.into());
        self
    }
    pub fn action(mut self, v: impl Into<String>) -> Self {
        self.action = Some(v.into());
        self
    }
    pub fn reason(mut self, v: impl Into<String>) -> Self {
        self.reason = Some(v.into());
        self
    }
    pub fn reply(mut self, v: impl Into<String>) -> Self {
        self.reply = Some(v.into());
        self
    }
    pub fn detail(mut self, v: impl Into<String>) -> Self {
        self.detail = Some(v.into());
        self
    }
    pub fn confidence(mut self, v: f32) -> Self {
        self.confidence = Some(v);
        self
    }
}

/// Appends events to the log file. A write error is reported once on stderr, never fatal.
pub struct Journal {
    path: PathBuf,
    file: Mutex<Option<File>>,
}

impl Journal {
    pub fn open(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let file = OpenOptions::new().create(true).append(true).open(&path);
        if let Err(e) = &file {
            eprintln!("warning: log {} not writable: {e}", path.display());
        }
        Self { path, file: Mutex::new(file.ok()) }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn log(&self, event: Event) {
        let Ok(mut line) = serde_json::to_string(&event) else { return };
        line.push('\n');
        let mut guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(file) = guard.as_mut() {
            // One write per line, so lines from jarvis and jarvis-admin don't interleave.
            if let Err(e) = file.write_all(line.as_bytes()) {
                eprintln!("warning: log write failed, logging stops: {e}");
                *guard = None;
            }
        }
    }
}

/// Reads complete lines from byte `offset`. Returns the events and the offset to ask next.
/// With `offset == None`, starts near the end (the last `tail` bytes). If the file shrank
/// (deleted or truncated), starts again from the beginning.
pub fn read_from(path: &Path, offset: Option<u64>, tail: u64) -> std::io::Result<(Vec<Event>, u64)> {
    let mut file = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), 0)),
        Err(e) => return Err(e),
    };
    let len = file.metadata()?.len();
    let mut start = match offset {
        Some(o) if o <= len => o,
        Some(_) => 0,
        None => len.saturating_sub(tail),
    };
    file.seek(SeekFrom::Start(start))?;
    let mut bytes = Vec::new();
    file.take(len - start).read_to_end(&mut bytes)?;
    // Starting mid-file: drop the partial first line.
    let mut body = &bytes[..];
    if offset.is_none() && start > 0 {
        let cut = body.iter().position(|b| *b == b'\n').map_or(body.len(), |i| i + 1);
        body = &body[cut..];
        start += cut as u64;
    }
    // Keep a partial last line for the next read.
    let complete = body.iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
    let events = String::from_utf8_lossy(&body[..complete])
        .lines()
        .filter_map(|l| serde_json::from_str(l).ok())
        .collect();
    Ok((events, start + complete as u64))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reply_falls_back_and_fills_placeholders() {
        let table: CommandTable = toml::from_str(
            r#"
            [replies]
            skipped = ["Non : {reason}."]
            [[command]]
            phrases = ["sortir le train"]
            action = "v_toggle_landing_system"
            replies = { ok = ["Train sorti ({phrase})."] }
            "#,
        )
        .unwrap();
        let c = &table.commands[0];
        assert_eq!(reply(&table, c, Outcome::Ok, "sortir le train", ""), "Train sorti (sortir le train).");
        assert_eq!(reply(&table, c, Outcome::Skipped, "x", "le train est déjà sorti"), "Non : le train est déjà sorti.");
        let failed = reply(&table, c, Outcome::Failed, "x", "r");
        assert!(DEFAULT_FAILED.iter().any(|t| t.replace("{reason}", "r") == failed));
    }

    #[test]
    fn reads_complete_lines_from_an_offset() {
        let path = std::env::temp_dir().join(format!("jarvis-journal-test-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let j = Journal::open(&path);
        j.log(Event::new("info").detail("a"));
        j.log(Event::new("ok").action("b"));
        let (events, next) = read_from(&path, Some(0), 0).unwrap();
        assert_eq!(events.len(), 2);
        j.log(Event::new("failed"));
        let (events, _) = read_from(&path, Some(next), 0).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].kind, "failed");
        drop(j);
        let _ = std::fs::remove_file(&path);
    }
}
