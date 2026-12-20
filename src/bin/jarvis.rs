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

use std::collections::{HashMap, HashSet};
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use sc_jarvis::commands::{normalize, trim_unknown, CommandTable};
use sc_jarvis::flow::{Flow, Runner};
use sc_jarvis::game::Game;
use sc_jarvis::journal::{self, Event, Journal};
use sc_jarvis::speech::Speaker;
use sc_jarvis::voice::{self, Utterance};
use tokio::sync::mpsc;
use tokio::task::JoinSet;

const CONNECT_WAIT: Duration = Duration::from_secs(15);

struct Args {
    mock: bool,
    text: bool,
    wav: Option<String>,
    dry_run: bool,
    config: PathBuf,
    /// Empty: the model of the config's language.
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
        model: String::new(),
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
    let mut args = parse_args()?;
    let mut table = CommandTable::load(&args.config)?;
    let lang = table.lang;
    sc_jarvis::i18n::set(lang);
    if args.model.is_empty() {
        args.model = format!("third_party/models/{}", lang.vosk_model());
    }
    // A voice of the other language would read the replies with the wrong accent.
    if !table.speech.piper_voice.starts_with(lang.voice_prefix()) {
        table.speech.piper_voice = lang.default_voice().into();
        table.speech.piper_speaker.clear();
    }
    let table = Arc::new(table);
    let flows: Arc<Vec<Flow>> = Arc::new(table.all_flows());
    let journal = Arc::new(Journal::open(&args.log));
    let tr = sc_jarvis::i18n::tr;
    journal.log(Event::new("start").detail(format!(
        "{} ({}{})",
        tr("jarvis démarré", "jarvis started"),
        if args.mock { "mock" } else { tr("jeu", "game") },
        if args.dry_run { tr(", essai à blanc", ", dry run") } else { "" }
    )));

    let game = if args.mock {
        Game::mock().await?
    } else {
        let game = Game::live(sc_jarvis::game_passphrase()?);
        if !game.wait_connected(CONNECT_WAIT).await? {
            info(&journal, format!("warning: {} ({}), {}", tr("jeu injoignable", "game unreachable"), game.status(), tr("nouvelle tentative en arrière-plan", "retrying in the background")));
        }
        game
    };

    let allowed: HashMap<String, bool> =
        game.actions().await?.into_iter().map(|a| (a.action_name, a.holdable)).collect();
    if allowed.is_empty() {
        info(&journal, "warning: the game lists no action. Is \"Game Telemetry Actions\" set to Yes?");
    } else {
        let used: HashSet<(&str, bool)> = flows.iter().flat_map(|f| f.actions()).collect();
        for (action, holds) in used {
            match allowed.get(action) {
                None => info(&journal, format!("warning: {action} isn't in the game's action list")),
                Some(false) if holds => info(&journal, format!("warning: {action} isn't holdable, hold_ms will be refused")),
                _ => {}
            }
        }
    }

    // Log each change of the flight state.
    let mut state_rx = game.state();
    let state_journal = journal.clone();
    tokio::spawn(async move {
        // The state is sent with every frame: log only when its description changes.
        let mut last = None;
        loop {
            let state = state_rx.borrow_and_update().clone();
            let text = state.describe();
            if last.as_ref() == Some(&text) {
                if state_rx.changed().await.is_err() {
                    break;
                }
                continue;
            }
            last = Some(text.clone());
            eprintln!("  {} {text}", sc_jarvis::i18n::tr("état :", "state:"));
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
        Arc::new(Speaker::new(move |text| {
            eprintln!("{text}");
            journal.log(Event::new("info").detail(text));
        }))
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
        let listener = voice::listen(&args.model, table.grammar(), tx, speaker.speaking(), &table.voice)?;
        eprintln!("listening… Ctrl+C to quit");
        Some(listener)
    };
    let phrases: usize = flows.iter().map(|f| f.phrases.len()).sum();
    info(
        &journal,
        format!(
            "{} commands, {} workflows, {phrases} phrases{}",
            table.commands.len(),
            table.flows.len(),
            if args.dry_run { ", dry run" } else { "" }
        ),
    );

    let runner = Arc::new(Runner {
        game: Arc::new(game),
        table: table.clone(),
        journal: journal.clone(),
        speak: {
            let (speaker, settings) = (speaker.clone(), table.speech.clone());
            Arc::new(move |text: &str| speaker.say(text, &settings))
        },
        dry_run: args.dry_run,
    });
    // Workflows run side by side; the same one never twice at once.
    let running: Arc<Mutex<HashSet<usize>>> = Arc::default();
    let mut tasks = JoinSet::new();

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
        let Some(index) = flows.iter().position(|f| f.phrases.contains(&text)) else {
            println!("  ? « {text} » matches no command");
            journal.log(Event::new("unknown").phrase(&text).confidence(u.confidence));
            continue;
        };
        while tasks.try_join_next().is_some() {}
        if !running.lock().unwrap().insert(index) {
            info(&journal, match sc_jarvis::i18n::lang() {
                sc_jarvis::i18n::Lang::Fr => format!("« {} » est déjà en cours", flows[index].label()),
                sc_jarvis::i18n::Lang::En => format!("\"{}\" is already running", flows[index].label()),
            });
            continue;
        }
        let (runner, flows, running, confidence) = (runner.clone(), flows.clone(), running.clone(), u.confidence);
        tasks.spawn(async move {
            runner.run(&flows[index], &text, confidence).await;
            running.lock().unwrap().remove(&index);
        });
    }
    while tasks.join_next().await.is_some() {}
    // Input ended (text or WAV): let Jarvis finish speaking.
    speaker.wait_idle(Duration::from_secs(30));
    Ok(())
}
