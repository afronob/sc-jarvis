//! Voice commands for Star Citizen: say a phrase from commands.toml, the game runs its action.
//!
//!     cargo run --bin jarvis -- --mock --text      type phrases, mock game
//!     cargo run --bin jarvis -- --mock --wav f.wav recorded phrases, mock game
//!     cargo run --bin jarvis -- --mock             microphone, mock game
//!     cargo run --bin jarvis -- --dry-run          microphone, real game, nothing triggered
//!     cargo run --bin jarvis                       microphone, real game
//!
//! Options: --config <commands.toml>  --model <vosk model dir>  --log <jarvis-log.jsonl>
//!
//! Every event goes to the log file, which jarvis-admin shows live.

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use sc_jarvis::commands::{normalize, trim_unknown, CommandTable};
use sc_jarvis::game::Game;
use sc_jarvis::journal::{self, Event, Journal, Outcome};
use sc_jarvis::speech::Speaker;
use sc_jarvis::voice::{self, Utterance};
use tokio::sync::mpsc;

const DEFAULT_MODEL: &str = "third_party/models/vosk-model-small-fr-0.22";
const CONNECT_WAIT: Duration = Duration::from_secs(15);

struct Args {
    mock: bool,
    text: bool,
    wav: Option<String>,
    dry_run: bool,
    config: PathBuf,
    model: String,
    log: PathBuf,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        mock: false,
        text: false,
        wav: None,
        dry_run: false,
        config: "commands.toml".into(),
        model: DEFAULT_MODEL.into(),
        log: journal::DEFAULT_LOG.into(),
    };
    let mut it = std::env::args().skip(1);
    let need = |name: &str, v: Option<String>| v.ok_or_else(|| anyhow::anyhow!("{name} needs a value"));
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mock" => args.mock = true,
            "--text" => args.text = true,
            "--dry-run" => args.dry_run = true,
            "--wav" => args.wav = Some(need("--wav", it.next())?),
            "--config" => args.config = need("--config", it.next())?.into(),
            "--model" => args.model = need("--model", it.next())?,
            "--log" => args.log = need("--log", it.next())?.into(),
            other => anyhow::bail!("unknown option {other}"),
        }
    }
    Ok(args)
}

/// Prints to the console and writes to the log.
fn info(journal: &Journal, text: impl Into<String>) {
    let text = text.into();
    eprintln!("{text}");
    journal.log(Event::new("info").detail(text));
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = parse_args()?;
    let table = CommandTable::load(&args.config)?;
    let journal = Arc::new(Journal::open(&args.log));
    journal.log(Event::new("start").detail(format!(
        "jarvis démarré ({}{})",
        if args.mock { "mock" } else { "jeu" },
        if args.dry_run { ", essai à blanc" } else { "" }
    )));

    let game = if args.mock {
        Game::mock().await?
    } else {
        let game = Game::live(sc_jarvis::game_passphrase()?);
        if !game.wait_connected(CONNECT_WAIT).await? {
            info(&journal, format!("warning: jeu injoignable ({}), nouvelle tentative en arrière-plan", game.status()));
        }
        game
    };

    let allowed: HashMap<String, bool> =
        game.actions().await?.into_iter().map(|a| (a.action_name, a.holdable)).collect();
    if allowed.is_empty() {
        info(&journal, "warning: the game lists no action. Is \"Game Telemetry Actions\" set to Yes?");
    } else {
        for command in &table.commands {
            match allowed.get(&command.action) {
                None => info(&journal, format!("warning: {} isn't in the game's action list", command.action)),
                Some(false) if command.hold_ms.is_some() => {
                    info(&journal, format!("warning: {} isn't holdable, hold_ms will be refused", command.action))
                }
                _ => {}
            }
        }
    }

    // Log each change of the flight state.
    let mut state_rx = game.state();
    let state_journal = journal.clone();
    tokio::spawn(async move {
        loop {
            let state = state_rx.borrow_and_update().clone();
            let text = state.describe();
            eprintln!("  état : {text}");
            let mut event = Event::new("state").detail(text);
            event.state = serde_json::to_value(&state).ok();
            state_journal.log(event);
            if state_rx.changed().await.is_err() {
                break;
            }
        }
    });

    let speaker = {
        let journal = journal.clone();
        Speaker::new(move |text| {
            eprintln!("{text}");
            journal.log(Event::new("info").detail(text));
        })
    };

    let (tx, mut rx) = mpsc::unbounded_channel::<Utterance>();
    let _listener = if let Some(wav) = &args.wav {
        for u in voice::recognize_wav(&args.model, &table.grammar(), wav)? {
            let _ = tx.send(u);
        }
        drop(tx);
        None
    } else if args.text {
        std::thread::spawn(move || {
            for line in std::io::stdin().lock().lines().map_while(Result::ok) {
                if tx.send(Utterance { text: line, confidence: 1.0 }).is_err() {
                    break;
                }
            }
        });
        eprintln!("text mode: type a phrase, Ctrl+Z then Enter to quit");
        None
    } else {
        let listener = voice::listen(&args.model, table.grammar(), tx, speaker.speaking())?;
        eprintln!("listening… Ctrl+C to quit");
        Some(listener)
    };
    let phrases: usize = table.commands.iter().map(|c| c.phrases.len()).sum();
    info(
        &journal,
        format!("{} commands, {phrases} phrases{}", table.commands.len(), if args.dry_run { ", dry run" } else { "" }),
    );

    while let Some(u) = rx.recv().await {
        let Some(text) = trim_unknown(&u.text) else {
            println!("  ? « {} »", normalize(&u.text));
            journal.log(Event::new("unknown").phrase(normalize(&u.text)).confidence(u.confidence));
            continue;
        };
        let text = normalize(&text);
        if u.confidence < table.min_confidence {
            println!("  ~ « {text} » ignored (confidence {:.2})", u.confidence);
            journal.log(Event::new("low").phrase(&text).confidence(u.confidence));
            continue;
        }
        let Some(command) = table.find(&text) else {
            println!("  ? « {text} » matches no command");
            journal.log(Event::new("unknown").phrase(&text).confidence(u.confidence));
            continue;
        };

        let (outcome, reason, status) = if let Err(reason) = command.when.check(&game.current_state()) {
            (Outcome::Skipped, reason, None)
        } else if args.dry_run {
            println!("» « {text} » → {} (dry run)", command.action);
            journal.log(Event::new("dry").phrase(&text).action(&command.action).confidence(u.confidence));
            continue;
        } else {
            match game.trigger(&command.action, command.hold_ms).await {
                Ok(status) if status.ends_with("_OK") => (Outcome::Ok, String::new(), Some(status)),
                Ok(status) => (Outcome::Failed, journal::status_reason(&status), Some(status)),
                Err(reason) => (Outcome::Failed, reason, None),
            }
        };

        let reply = journal::reply(&table, command, outcome, &text, &reason);
        let status_text = status.as_deref().map(|s| s.trim_start_matches("TRIGGER_GAME_ACTION_STATUS_")).unwrap_or("-");
        println!("» « {text} » → {} : {status_text}", command.action);
        println!("  Jarvis : « {reply} »");
        if table.speech.says(outcome.kind()) {
            speaker.say(&reply, &table.speech);
        }
        let mut event = Event::new(outcome.kind()).phrase(&text).action(&command.action).reply(reply).confidence(u.confidence);
        if !reason.is_empty() {
            event = event.reason(reason);
        }
        if let Some(s) = status {
            event = event.detail(s);
        }
        journal.log(event);
    }
    // Input ended (text or WAV): let Jarvis finish speaking.
    speaker.wait_idle(Duration::from_secs(30));
    Ok(())
}
