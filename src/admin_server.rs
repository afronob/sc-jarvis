//! Local admin page for commands.toml: edit phrases, actions, conditions and replies,
//! test actions on the game, and follow jarvis's log live.
//!
//! Used by the `jarvis-admin` binary and by the desktop app.
//!
//! ```text
//! cargo run --bin jarvis-admin                  actions from actions.json, no game
//! cargo run --bin jarvis-admin -- --mock        mock game (list + test actions)
//! cargo run --bin jarvis-admin -- --live        real game (asks for the passphrase); saves actions.json
//! ```
//!
//! Options: --config <commands.toml>  --actions <actions.json>  --log <jarvis-log.jsonl>  --port <8787>
//!
//! The page can also start and stop jarvis (built next to this executable: `cargo build --bins`).
//!
//! Listens on 127.0.0.1 only and refuses requests from other sites. Restart jarvis after saving.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use crate::commands::CommandTable;
use crate::flow::{Flow, FlowFile};
use crate::game::Game;
use crate::journal::{self, Event, Journal};
use crate::speech::{self, Speaker, SpeechSettings};
use crate::supervisor::{Launch, Status, Supervisor};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

const PAGE: &str = include_str!("admin.html");
/// On first load, the page gets about this much of the end of the log.
const LOG_TAIL: u64 = 128 * 1024;

#[derive(Clone, Serialize, Deserialize)]
struct Action {
    name: String,
    category: String,
    holdable: bool,
}

struct App {
    config: PathBuf,
    actions_file: PathBuf,
    actions: RwLock<Vec<Action>>,
    /// The game or mock connection, when started with --mock or --live.
    game: Option<Game>,
    mode: &'static str,
    journal: Arc<Journal>,
    /// jarvis, started from the page.
    jarvis: Supervisor,
    /// For the page's "Écouter" buttons.
    speaker: Speaker,
    /// Serialises saves, so two tabs can't interleave writes.
    save_lock: Mutex<()>,
}

/// How to start the admin server.
pub struct Args {
    pub mock: bool,
    pub live: bool,
    pub config: PathBuf,
    pub actions: PathBuf,
    pub log: PathBuf,
    /// 0 picks a free port.
    pub port: u16,
    /// With `live`, how long to wait for the game before serving the page.
    pub connect_wait: Duration,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            mock: false,
            live: false,
            config: "commands.toml".into(),
            actions: "actions.json".into(),
            log: journal::DEFAULT_LOG.into(),
            port: 8787,
            connect_wait: Duration::from_secs(10),
        }
    }
}

/// The command line of `jarvis-admin`.
pub fn parse_args() -> Result<Args> {
    let mut args = Args::default();
    let mut it = std::env::args().skip(1);
    let need = |name: &str, v: Option<String>| v.ok_or_else(|| anyhow::anyhow!("{name} needs a value"));
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--mock" => args.mock = true,
            "--live" => args.live = true,
            "--config" => args.config = need("--config", it.next())?.into(),
            "--actions" => args.actions = need("--actions", it.next())?.into(),
            "--log" => args.log = need("--log", it.next())?.into(),
            "--port" => args.port = need("--port", it.next())?.parse().context("--port")?,
            other => anyhow::bail!("unknown option {other}"),
        }
    }
    if args.mock && args.live {
        anyhow::bail!("--mock and --live exclude each other");
    }
    Ok(args)
}

/// Runs the admin server until the process ends. `ready` gets the address once it listens.
pub async fn serve(args: Args, ready: Option<tokio::sync::oneshot::Sender<std::net::SocketAddr>>) -> Result<()> {
    CommandTable::load(&args.config)?; // fail early on a broken file

    let game = if args.mock {
        Some(Game::mock().await?)
    } else if args.live {
        let game = Game::live(crate::game_passphrase()?);
        if !game.wait_connected(args.connect_wait).await? {
            eprintln!("warning: game not reachable yet ({}), still trying", game.status());
        }
        Some(game)
    } else {
        None
    };
    let mode = if args.mock { "mock" } else if args.live { "game" } else { "offline" };

    let journal = Arc::new(Journal::open(&args.log));
    let jarvis = Supervisor::new(args.config.clone(), args.log.clone(), journal.clone());
    let speaker = {
        let journal = journal.clone();
        Speaker::new(move |text| {
            eprintln!("{text}");
            journal.log(Event::new("info").detail(text));
        })
    };
    let app = Arc::new(App {
        config: args.config,
        actions_file: args.actions,
        actions: RwLock::new(Vec::new()),
        game,
        mode,
        journal,
        jarvis,
        speaker,
        save_lock: Mutex::new(()),
    });
    match load_actions(&app).await {
        Ok(n) => eprintln!("{n} actions ({mode})"),
        Err(e) => eprintln!("warning: no action list: {e:#}"),
    }

    let router = Router::new()
        // no-store: the page is built into the binary, so a rebuild must show at once.
        .route("/", get(|| async { ([(axum::http::header::CACHE_CONTROL, "no-store")], Html(PAGE)) }))
        .route("/api/state", get(state))
        .route("/api/flows/export", post(export_flows))
        .route("/api/flows/import", post(import_flows))
        .route("/api/config", put(save_config))
        .route("/api/actions/refresh", post(refresh_actions))
        .route("/api/trigger", post(trigger))
        .route("/api/log", get(read_log))
        .route("/api/voices", get(voices))
        .route("/api/speak", post(speak))
        .route("/api/jarvis", get(jarvis_status))
        .route("/api/jarvis/start", post(jarvis_start))
        .route("/api/jarvis/stop", post(jarvis_stop))
        .route("/api/jarvis/restart", post(jarvis_restart))
        .route("/api/jarvis/say", post(jarvis_say))
        .route("/api/passphrase", put(set_passphrase).delete(clear_passphrase))
        .route("/api/components", get(|| async { Json(crate::components::list()) }))
        .route("/api/components/{id}/install", post(install_component))
        .layer(axum::middleware::from_fn(same_origin))
        .with_state(app);

    let addr = std::net::SocketAddr::from(([127, 0, 0, 1], args.port));
    let listener = tokio::net::TcpListener::bind(addr).await.with_context(|| format!("binding {addr}"))?;
    let addr = listener.local_addr()?;
    eprintln!("admin page: http://{addr}/  (Ctrl+C to quit)");
    if let Some(ready) = ready {
        let _ = ready.send(addr);
    }
    axum::serve(listener, router).await?;
    Ok(())
}

/// Fills the action list from the game when connected, else from the JSON file of list-actions.
async fn load_actions(app: &App) -> Result<usize> {
    let from_game = match &app.game {
        // Game not reachable (not started yet): fall back to the saved list.
        Some(game) => game.actions().await.ok().filter(|list| !list.is_empty()),
        None => None,
    };
    let mut actions: Vec<Action> = match from_game {
        Some(list) => list
            .into_iter()
            .map(|a| Action { name: a.action_name, category: a.category, holdable: a.holdable })
            .collect(),
        None => {
            let text = std::fs::read_to_string(&app.actions_file).with_context(|| {
                format!("{} not found: run list-actions --json, or start with --mock / --live", app.actions_file.display())
            })?;
            serde_json::from_str(&text).with_context(|| format!("parsing {}", app.actions_file.display()))?
        }
    };
    actions.sort_by(|a, b| (&a.category, &a.name).cmp(&(&b.category, &b.name)));
    let n = actions.len();
    // From the real game (not the mock): keep a copy, so the list is there with the game closed.
    if app.game.as_ref().is_some_and(|g| !g.is_mock()) && n > 0 {
        let text = match save_actions(&app.actions_file, &actions) {
            Ok(()) => format!("{n} actions du jeu enregistrées dans {}", app.actions_file.display()),
            Err(e) => format!("warning: liste des actions non enregistrée : {e:#}"),
        };
        eprintln!("{text}");
        app.journal.log(Event::new("info").detail(text));
    }
    *app.actions.write().await = actions;
    Ok(n)
}

/// Writes the action list in list-actions' format, through a temporary file.
fn save_actions(path: &std::path::Path, actions: &[Action]) -> Result<()> {
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(actions)?).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))?;
    Ok(())
}

struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

/// Refuses requests sent by another site open in the browser: only this page may change things.
async fn same_origin(req: axum::extract::Request, next: axum::middleware::Next) -> Response {
    let host = req.headers().get(axum::http::header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("").to_owned();
    let origin = req.headers().get(axum::http::header::ORIGIN).and_then(|h| h.to_str().ok());
    let foreign = origin.is_some_and(|o| o != format!("http://{host}"));
    let local = host.starts_with("127.0.0.1:") || host.starts_with("localhost:");
    if foreign || !local {
        return ApiError(StatusCode::FORBIDDEN, "requête refusée : elle ne vient pas de la page d'admin".into()).into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
struct PassphraseBody {
    passphrase: String,
}

async fn install_component(State(app): State<Arc<App>>, axum::extract::Path(id): axum::extract::Path<String>) -> Result<StatusCode, ApiError> {
    crate::components::install(&id).map_err(bad)?;
    app.journal.log(Event::new("info").detail(format!("téléchargement du composant {id}")));
    Ok(StatusCode::ACCEPTED)
}

/// Saves the game passphrase to .env. The value is never sent back nor logged.
async fn set_passphrase(State(app): State<Arc<App>>, Json(body): Json<PassphraseBody>) -> Result<Json<Status>, ApiError> {
    if body.passphrase.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "passphrase vide".into()));
    }
    crate::save_env_passphrase(Some(&body.passphrase)).map_err(|e| bad(e.into()))?;
    app.journal.log(Event::new("info").detail("passphrase du jeu enregistrée dans .env (redémarrer jarvis pour l'appliquer)"));
    Ok(Json(app.jarvis.status().await))
}

async fn clear_passphrase(State(app): State<Arc<App>>) -> Result<Json<Status>, ApiError> {
    crate::save_env_passphrase(None).map_err(|e| bad(e.into()))?;
    app.journal.log(Event::new("info").detail("passphrase du jeu retirée de .env"));
    Ok(Json(app.jarvis.status().await))
}

fn bad(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, format!("{e:#}"))
}

#[derive(Serialize)]
struct StateBody {
    config: CommandTable,
    config_path: String,
    actions: Vec<Action>,
    mode: &'static str,
    log_path: String,
}

async fn state(State(app): State<Arc<App>>) -> Result<Json<StateBody>, ApiError> {
    let config = CommandTable::load(&app.config).map_err(bad)?;
    Ok(Json(StateBody {
        config,
        config_path: app.config.display().to_string(),
        actions: app.actions.read().await.clone(),
        mode: app.mode,
        log_path: app.journal.path().display().to_string(),
    }))
}

async fn save_config(State(app): State<Arc<App>>, Json(table): Json<CommandTable>) -> Result<Json<CommandTable>, ApiError> {
    let table = table.normalized().map_err(bad)?;
    let _guard = app.save_lock.lock().await;
    table.save(&app.config).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    let text = format!(
        "{} commandes et {} workflows enregistrés dans {}",
        table.commands.len(),
        table.flows.len(),
        app.config.display()
    );
    eprintln!("{text}");
    app.journal.log(Event::new("info").detail(format!("{text} (redémarrer jarvis pour appliquer)")));
    Ok(Json(table))
}

/// Workflows (as the page edits them) -> a TOML file to download.
async fn export_flows(Json(flows): Json<Vec<Flow>>) -> Result<Response, ApiError> {
    let text = FlowFile::export(flows).map_err(bad)?;
    Ok(([(axum::http::header::CONTENT_TYPE, "application/toml; charset=utf-8")], text).into_response())
}

/// A TOML file's text -> its workflows, checked, for the page to add.
async fn import_flows(text: String) -> Result<Json<Vec<Flow>>, ApiError> {
    FlowFile::import(&text).map(Json).map_err(bad)
}

async fn refresh_actions(State(app): State<Arc<App>>) -> Result<Json<Vec<Action>>, ApiError> {
    load_actions(&app).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(app.actions.read().await.clone()))
}

#[derive(Deserialize)]
struct TriggerBody {
    action: String,
    hold_ms: Option<u32>,
}

async fn trigger(State(app): State<Arc<App>>, Json(body): Json<TriggerBody>) -> Result<Json<serde_json::Value>, ApiError> {
    let Some(game) = &app.game else {
        return Err(ApiError(StatusCode::CONFLICT, "not connected: start jarvis-admin with --mock or --live".into()));
    };
    let result = game.trigger(&body.action, body.hold_ms).await;
    let mut event = Event::new("test").action(&body.action);
    let answer = match &result {
        Ok(status) => {
            event = event.detail(status.clone());
            if !status.ends_with("_OK") {
                event = event.reason(journal::status_reason(status));
            }
            Ok(Json(serde_json::json!({ "status": status })))
        }
        Err(reason) => {
            event = event.reason(reason.clone());
            Err(ApiError(StatusCode::BAD_GATEWAY, reason.clone()))
        }
    };
    app.journal.log(event);
    answer
}

#[derive(Deserialize)]
struct LogQuery {
    /// Byte offset from the previous answer; absent on first load.
    from: Option<u64>,
}

async fn read_log(State(app): State<Arc<App>>, Query(q): Query<LogQuery>) -> Result<Json<serde_json::Value>, ApiError> {
    let path = app.journal.path().to_owned();
    let (events, next) = tokio::task::spawn_blocking(move || journal::read_from(&path, q.from, LOG_TAIL))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(serde_json::json!({ "events": events, "next": next })))
}

async fn jarvis_status(State(app): State<Arc<App>>) -> Json<Status> {
    Json(app.jarvis.status().await)
}

#[derive(Deserialize)]
struct StartBody {
    #[serde(flatten)]
    launch: Launch,
    /// Live modes only, when the admin's environment has none. Goes to jarvis's environment.
    passphrase: Option<String>,
}

async fn jarvis_start(State(app): State<Arc<App>>, Json(body): Json<StartBody>) -> Result<Json<Status>, ApiError> {
    app.jarvis.start(body.launch, body.passphrase).await.map(Json).map_err(bad)
}

async fn jarvis_stop(State(app): State<Arc<App>>) -> Result<Json<Status>, ApiError> {
    app.jarvis.stop().await.map_err(bad)?;
    Ok(Json(app.jarvis.status().await))
}

#[derive(Deserialize)]
struct SayBody {
    text: String,
}

async fn jarvis_say(State(app): State<Arc<App>>, Json(body): Json<SayBody>) -> Result<StatusCode, ApiError> {
    app.jarvis.say(&body.text).await.map_err(bad)?;
    Ok(StatusCode::NO_CONTENT)
}
async fn jarvis_restart(State(app): State<Arc<App>>) -> Result<Json<Status>, ApiError> {
    app.jarvis.restart().await.map(Json).map_err(bad)
}
async fn voices() -> Json<serde_json::Value> {
    let system = tokio::task::spawn_blocking(speech::system_voices).await.unwrap_or_default();
    let piper = speech::piper_voices();
    let speakers: serde_json::Map<String, serde_json::Value> =
        piper.iter().map(|v| (v.clone(), speech::piper_speakers(v).into())).filter(|(_, s)| s != &serde_json::json!([])).collect();
    Json(serde_json::json!({
        "piper": piper,
        "piper_speakers": speakers,
        "piper_installed": speech::piper_binary().exists(),
        "system": system,
    }))
}

#[derive(Deserialize)]
struct SpeakBody {
    text: String,
    speech: SpeechSettings,
}

/// Says a text with the settings being edited (not yet saved), on this computer.
async fn speak(State(app): State<Arc<App>>, Json(body): Json<SpeakBody>) -> Result<StatusCode, ApiError> {
    body.speech.check().map_err(bad)?;
    let settings = SpeechSettings { enabled: true, ..body.speech };
    app.speaker.say(&body.text, &settings);
    Ok(StatusCode::NO_CONTENT)
}