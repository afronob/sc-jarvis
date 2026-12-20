//! Voice commands for Star Citizen: say a phrase from commands.toml, the game runs its action.
//!
//!     cargo run --bin jarvis -- --mock --text      type phrases, mock game
//!     cargo run --bin jarvis -- --mock --wav f.wav recorded phrases, mock game
//!     cargo run --bin jarvis -- --mock             microphone, mock game
//!     cargo run --bin jarvis -- --dry-run          microphone, real game, nothing triggered
//!     cargo run --bin jarvis                       microphone, real game
//!
//! Options: --config <commands.toml>  --model <vosk model dir>

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;

use anyhow::Result;
use sc_jarvis::commands::CommandTable;
use sc_jarvis::voice::{self, Utterance};
use sc_telemetry_client::{list_triggerable_actions, trigger_game_action};
use tokio::sync::mpsc;

const DEFAULT_MODEL: &str = "third_party/models/vosk-model-small-fr-0.22";

struct Args {
    mock: bool,
    text: bool,
    wav: Option<String>,
    dry_run: bool,
    config: PathBuf,
    model: String,
}

fn parse_args() -> Result<Args> {
    let mut args = Args {
        mock: false,
        text: false,
        wav: None,
        dry_run: false,
        config: "commands.toml".into(),
        model: DEFAULT_MODEL.into(),
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mock" => args.mock = true,
            "--text" => args.text = true,
            "--dry-run" => args.dry_run = true,
            "--wav" => args.wav = Some(it.next().ok_or_else(|| anyhow::anyhow!("--wav needs a file"))?),
            "--config" => args.config = it.next().ok_or_else(|| anyhow::anyhow!("--config needs a path"))?.into(),
            "--model" => args.model = it.next().ok_or_else(|| anyhow::anyhow!("--model needs a path"))?,
            other => anyhow::bail!("unknown option {other}"),
        }
    }
    Ok(args)
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = parse_args()?;
    let table = CommandTable::load(&args.config)?;

    let session = sc_jarvis::open_session(args.mock).await?;
    let allowed: HashMap<String, bool> = list_triggerable_actions(&session.link)
        .await?
        .into_iter()
        .map(|a| (a.action_name, a.holdable))
        .collect();
    if allowed.is_empty() {
        eprintln!("warning: the game lists no action. Is \"Game Telemetry Actions\" set to Yes?");
    }
    for command in &table.commands {
        match allowed.get(&command.action) {
            None => eprintln!("warning: {} isn't in the game's action list", command.action),
            Some(false) if command.hold_ms.is_some() => {
                eprintln!("warning: {} isn't holdable, hold_ms will be refused", command.action)
            }
            _ => {}
        }
    }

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
        let listener = voice::listen(&args.model, table.grammar(), tx)?;
        eprintln!("listening… Ctrl+C to quit");
        Some(listener)
    };
    let phrases: usize = table.commands.iter().map(|c| c.phrases.len()).sum();
    eprintln!("{} commands, {phrases} phrases{}", table.commands.len(), if args.dry_run { ", dry run" } else { "" });

    while let Some(u) = rx.recv().await {
        let Some(text) = sc_jarvis::commands::trim_unknown(&u.text) else {
            println!("  ? « {} »", sc_jarvis::commands::normalize(&u.text));
            continue;
        };
        let u = Utterance { text, ..u };
        if u.confidence < table.min_confidence {
            println!("  ~ « {} » ignored (confidence {:.2})", sc_jarvis::commands::normalize(&u.text), u.confidence);
            continue;
        }
        let Some(command) = table.find(&u.text) else {
            println!("  ? « {} » matches no command", sc_jarvis::commands::normalize(&u.text));
            continue;
        };
        if args.dry_run {
            println!("» « {} » → {} (dry run)", sc_jarvis::commands::normalize(&u.text), command.action);
            continue;
        }
        let status = trigger_game_action(&session.link, &command.action, command.hold_ms).await;
        match status {
            Ok(s) => println!("» « {} » → {} : {}", sc_jarvis::commands::normalize(&u.text), command.action, s.as_str_name()),
            Err(e) => println!("» « {} » → {} : error {e}", sc_jarvis::commands::normalize(&u.text), command.action),
        }
    }
    Ok(())
}
