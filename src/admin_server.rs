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

use std::collections::HashMap;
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

/// An action as the page gets it: with the game's own label, when the install has one.
#[derive(Serialize)]
struct ActionOut {
    #[serde(flatten)]
    action: Action,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    label: Option<crate::game_labels::Label>,
}

/// Where the labels come from, for the page.
#[derive(Clone, Serialize, Default)]
struct LabelSource {
    archive: Option<String>,
    count: usize,
    error: Option<String>,
}

async fn actions_out(app: &App) -> Vec<ActionOut> {
    let labels = app.labels.read().await;
    app.actions
        .read()
        .await
        .iter()
        .map(|a| ActionOut { label: labels.get(&a.name).cloned(), action: a.clone() })
        .collect()
}

/// Reads the actions' labels from the game install (Data.p4k), off the async threads.
async fn load_labels(app: &App) {
    let lang = crate::i18n::lang().code();
    let found = tokio::task::spawn_blocking(move || {
        let archive = crate::p4k::find()?;
        Some((archive.clone(), crate::game_labels::read_with_fallback(&archive, lang)))
    })
    .await
    .ok()
    .flatten();
    let source = match found {
        None => LabelSource { error: Some("Star Citizen introuvable (Data.p4k)".into()), ..Default::default() },
        Some((archive, Ok(labels))) => {
            let source = LabelSource { archive: Some(archive.display().to_string()), count: labels.len(), error: None };
            *app.labels.write().await = labels;
            source
        }
        Some((archive, Err(e))) => LabelSource { archive: Some(archive.display().to_string()), count: 0, error: Some(format!("{e:#}")) },
    };
    *app.label_source.write().await = source;
}

struct App {
    config: PathBuf,
    actions_file: PathBuf,
    actions: RwLock<Vec<Action>>,
    /// The game's labels for the actions, from the install (empty when the game isn't found).
    labels: RwLock<HashMap<String, crate::game_labels::Label>>,
    label_source: RwLock<LabelSource>,
    toggle_fullscreen: Option<Arc<dyn Fn() + Send + Sync>>,
    updater: Option<Arc<dyn Updater>>,
    update: std::sync::Mutex<UpdateState>,
    /// The game or mock connection, when started with --mock or --live.
    /// Replaced when the page connects to the game (first-run setup).
    game: RwLock<Option<Arc<Game>>>,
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
    /// The desktop app's window: F11 in the page toggles its full screen through this.
    pub toggle_fullscreen: Option<Arc<dyn Fn() + Send + Sync>>,
    /// The desktop app's self-update (signed releases on GitHub); `None` for jarvis-admin.
    pub updater: Option<Arc<dyn Updater>>,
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
            toggle_fullscreen: None,
            updater: None,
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
    let first = CommandTable::load(&args.config)?; // fail early on a broken file
    crate::i18n::set(first.lang);
    crate::i18n::set_reply(first.reply_lang());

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
    let game = RwLock::new(game.map(Arc::new));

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
        labels: RwLock::new(HashMap::new()),
        label_source: RwLock::new(LabelSource::default()),
        toggle_fullscreen: args.toggle_fullscreen.clone(),
        updater: args.updater.clone(),
        update: Default::default(),
        game,
        journal,
        jarvis,
        speaker,
        save_lock: Mutex::new(()),
    });
    match load_actions(&app).await {
        Ok(n) => eprintln!("{n} actions ({mode})"),
        Err(e) => eprintln!("warning: no action list: {e:#}"),
    }
    load_labels(&app).await;
    match &*app.label_source.read().await {
        LabelSource { error: Some(e), .. } => eprintln!("warning: no action labels: {e}"),
        s => eprintln!("{} action labels from {}", s.count, s.archive.as_deref().unwrap_or("?")),
    }

    let router = Router::new()
        // no-store: the page is built into the binary, so a rebuild must show at once.
        .route("/", get(|| async { ([(axum::http::header::CACHE_CONTROL, "no-store")], Html(page())) }))
        .route("/api/state", get(state))
        .route("/api/flows/export", post(export_flows))
        .route("/api/flows/import", post(import_flows))
        .route("/api/config", put(save_config))
        .route("/api/actions/refresh", post(refresh_actions))
        .route("/api/trigger", post(trigger))
        .route("/api/log", get(read_log))
        .route("/api/voices", get(voices))
        .route("/api/inputs", get(inputs))
        .route("/api/ptt/capture", post(ptt_capture))
        .route("/api/speak", post(speak))
        .route("/api/jarvis", get(jarvis_status))
        .route("/api/jarvis/start", post(jarvis_start))
        .route("/api/jarvis/stop", post(jarvis_stop))
        .route("/api/jarvis/restart", post(jarvis_restart))
        .route("/api/jarvis/say", post(jarvis_say))
        .route("/api/passphrase", put(set_passphrase).delete(clear_passphrase))
        .route("/api/lang", post(set_lang))
        .route("/api/reply_lang", post(set_reply_lang))
        .route("/api/game", get(game_info))
        .route("/api/signals", get(signals))
        .route("/api/window/fullscreen", post(fullscreen))
        .route("/api/update", get(update_state))
        .route("/api/update/check", post(update_check))
        .route("/api/update/install", post(update_install))
        .route("/api/game/connect", post(connect_game))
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
    let game = app.game.read().await.clone();
    let from_game = match &game {
        // Game not reachable (not started yet): fall back to the saved list.
        Some(game) => game.actions().await.ok().filter(|list| !list.is_empty()),
        None => None,
    };
    let from_game_list = from_game.is_some();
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
    if game.as_ref().is_some_and(|g| !g.is_mock()) && from_game_list && n > 0 {
        let text = match save_actions(&app.actions_file, &actions) {
            Ok(()) => format!("{n} {} {}", crate::i18n::tr("actions du jeu enregistrées dans", "game actions saved to"), app.actions_file.display()),
            Err(e) => format!("warning: {} {e:#}", crate::i18n::tr("liste des actions non enregistrée :", "action list not saved:")),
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
        return ApiError(StatusCode::FORBIDDEN, crate::i18n::tr("requête refusée : elle ne vient pas de la page d'admin", "request refused: it doesn't come from the admin page").into()).into_response();
    }
    next.run(req).await
}

#[derive(Deserialize)]
struct PassphraseBody {
    passphrase: String,
}

pub type BoxFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;

/// A newer release than the running app.
#[derive(Clone, Debug, Serialize)]
pub struct UpdateInfo {
    pub version: String,
    pub current: String,
    pub notes: Option<String>,
    pub date: Option<String>,
}

/// The desktop app's updater: the release's signature is checked before installing.
pub trait Updater: Send + Sync {
    fn check(&self) -> BoxFuture<anyhow::Result<Option<UpdateInfo>>>;
    /// Downloads, checks and installs the update, then restarts the app.
    /// `progress(received, total)` follows the download.
    fn install(&self, progress: Arc<dyn Fn(u64, Option<u64>) + Send + Sync>) -> BoxFuture<anyhow::Result<()>>;
}

#[derive(Clone, Default, Serialize)]
struct UpdateState {
    /// False outside the desktop app: nothing to update.
    enabled: bool,
    checked: bool,
    checking: bool,
    available: Option<UpdateInfo>,
    installing: bool,
    received: u64,
    total: Option<u64>,
    error: Option<String>,
}

fn update_snapshot(app: &App) -> UpdateState {
    UpdateState { enabled: app.updater.is_some(), ..app.update.lock().unwrap().clone() }
}

async fn update_state(State(app): State<Arc<App>>) -> Json<UpdateState> {
    Json(update_snapshot(&app))
}

async fn update_check(State(app): State<Arc<App>>) -> Result<Json<UpdateState>, ApiError> {
    let Some(updater) = app.updater.clone() else {
        return Err(ApiError(StatusCode::NOT_FOUND, crate::i18n::tr("mise à jour : seulement dans l'application", "updates: only in the desktop app").into()));
    };
    app.update.lock().unwrap().checking = true;
    let found = updater.check().await;
    {
        let mut st = app.update.lock().unwrap();
        st.checking = false;
        st.checked = true;
        match found {
            Ok(info) => {
                st.available = info;
                st.error = None;
            }
            Err(e) => st.error = Some(format!("{e:#}")),
        }
    }
    Ok(Json(update_snapshot(&app)))
}

async fn update_install(State(app): State<Arc<App>>) -> Result<StatusCode, ApiError> {
    let Some(updater) = app.updater.clone() else {
        return Err(ApiError(StatusCode::NOT_FOUND, crate::i18n::tr("mise à jour : seulement dans l'application", "updates: only in the desktop app").into()));
    };
    {
        let mut st = app.update.lock().unwrap();
        if st.installing {
            return Ok(StatusCode::ACCEPTED);
        }
        if st.available.is_none() {
            return Err(ApiError(StatusCode::CONFLICT, crate::i18n::tr("aucune mise à jour disponible", "no update available").into()));
        }
        *st = UpdateState { installing: true, checked: true, available: st.available.clone(), ..Default::default() };
    }
    let version = app.update.lock().unwrap().available.as_ref().map(|u| u.version.clone()).unwrap_or_default();
    app.journal.log(Event::new("info").detail(format!("{} {version}", crate::i18n::tr("mise à jour vers", "updating to"))));
    // Stop jarvis first: the installer replaces its files.
    let _ = app.jarvis.stop().await;
    let progress_app = app.clone();
    let progress: Arc<dyn Fn(u64, Option<u64>) + Send + Sync> = Arc::new(move |received, total| {
        let mut st = progress_app.update.lock().unwrap();
        st.received = received;
        st.total = total;
    });
    tokio::spawn(async move {
        if let Err(e) = updater.install(progress).await {
            let msg = format!("{e:#}");
            app.journal.log(Event::new("info").detail(format!("{} {msg}", crate::i18n::tr("mise à jour impossible :", "update failed:"))));
            let mut st = app.update.lock().unwrap();
            st.installing = false;
            st.error = Some(msg);
        }
    });
    Ok(StatusCode::ACCEPTED)
}

/// F11 in the desktop app. 404 in a browser, where the page uses the browser's own full screen.
async fn fullscreen(State(app): State<Arc<App>>) -> StatusCode {
    match &app.toggle_fullscreen {
        Some(toggle) => {
            toggle();
            StatusCode::NO_CONTENT
        }
        None => StatusCode::NOT_FOUND,
    }
}

#[derive(Serialize)]
struct SignalsBody {
    groups: &'static [&'static str],
    signals: &'static [crate::signals::Signal],
    /// Current value of each field, in French, when the game sends it.
    current: std::collections::BTreeMap<&'static str, String>,
}

/// The fields a condition can test (SDK field catalog), and their values right now.
async fn signals(State(app): State<Arc<App>>) -> Json<SignalsBody> {
    let game = app.game.read().await.clone();
    let frame = game.and_then(|g| g.current_state().frame);
    let current = crate::signals::signals()
        .iter()
        .filter_map(|s| Some((s.id, s.describe(&s.read(frame.as_deref()?)?))))
        .collect();
    Json(SignalsBody { groups: crate::signals::groups(), signals: crate::signals::signals(), current })
}

#[derive(Serialize)]
struct GameInfo {
    /// offline, mock or game.
    mode: &'static str,
    /// connected, connecting, passphrase refused, disconnected…; null without a connection.
    status: Option<String>,
    connected: bool,
    actions: usize,
    /// When actions.json was last written from the game (Unix ms).
    actions_saved: Option<u64>,
    sdk: &'static str,
    version: &'static str,
    labels: LabelSource,
}

async fn game_info(State(app): State<Arc<App>>) -> Json<GameInfo> {
    let game = app.game.read().await.clone();
    let status = game.as_ref().map(|g| g.status());
    let saved = std::fs::metadata(&app.actions_file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as u64);
    Json(GameInfo {
        mode: mode(&app).await,
        connected: matches!(status.as_deref(), Some("connected" | "mock")),
        status,
        actions: app.actions.read().await.len(),
        actions_saved: saved,
        sdk: crate::SDK_TAG,
        version: env!("CARGO_PKG_VERSION"),
        labels: app.label_source.read().await.clone(),
    })
}

#[derive(Serialize)]
struct ConnectAnswer {
    connected: bool,
    /// connected, connecting, passphrase refused, disconnected: …
    status: String,
    /// Actions read from the game (0 when not connected).
    actions: usize,
}

/// Connects to the game with the saved passphrase (first-run setup, or after changing it),
/// then reads the action list from the game and saves it.
async fn connect_game(State(app): State<Arc<App>>) -> Result<Json<ConnectAnswer>, ApiError> {
    if app.game.read().await.as_ref().is_some_and(|g| g.is_mock()) {
        return Err(ApiError(StatusCode::CONFLICT, "le BO tourne avec le mock (--mock)".into()));
    }
    let pass = crate::env_passphrase()
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, crate::i18n::tr("aucune passphrase : renseignez-la d'abord", "no passphrase: enter it first").into()))?;
    let pass = sc_telemetry_client::Passphrase::parse(&pass)
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("passphrase invalide : {e}")))?
        .ok_or_else(|| ApiError(StatusCode::BAD_REQUEST, "passphrase vide".into()))?;
    let game = Arc::new(Game::live(pass));
    let connected = game.wait_connected(Duration::from_secs(8)).await.unwrap_or(false);
    let status = game.status();
    // Keep it even when not connected yet: it keeps trying in the background.
    *app.game.write().await = Some(game.clone());
    let mut actions = 0;
    if connected {
        if let Ok(list) = game.actions().await {
            if !list.is_empty() {
                actions = load_actions(&app).await.unwrap_or(0);
            }
        }
    }
    app.journal.log(Event::new("info").detail(format!("{} {status}, {actions} actions", crate::i18n::tr("connexion au jeu :", "game connection:"))));
    Ok(Json(ConnectAnswer { connected, status, actions }))
}

async fn install_component(State(app): State<Arc<App>>, axum::extract::Path(id): axum::extract::Path<String>) -> Result<StatusCode, ApiError> {
    crate::components::install(&id).map_err(bad)?;
    app.journal.log(Event::new("info").detail(format!("{} {id}", crate::i18n::tr("téléchargement du composant", "downloading component"))));
    Ok(StatusCode::ACCEPTED)
}

/// Saves the game passphrase to .env. The value is never sent back nor logged.
async fn set_passphrase(State(app): State<Arc<App>>, Json(body): Json<PassphraseBody>) -> Result<Json<Status>, ApiError> {
    if body.passphrase.trim().is_empty() {
        return Err(ApiError(StatusCode::BAD_REQUEST, "passphrase vide".into()));
    }
    crate::save_env_passphrase(Some(&body.passphrase)).map_err(|e| bad(e.into()))?;
    app.journal.log(Event::new("info").detail(crate::i18n::tr("passphrase du jeu enregistrée dans .env (redémarrer jarvis pour l'appliquer)", "game passphrase saved to .env (restart jarvis to apply)")));
    Ok(Json(app.jarvis.status().await))
}

async fn clear_passphrase(State(app): State<Arc<App>>) -> Result<Json<Status>, ApiError> {
    crate::save_env_passphrase(None).map_err(|e| bad(e.into()))?;
    app.journal.log(Event::new("info").detail(crate::i18n::tr("passphrase du jeu retirée de .env", "game passphrase removed from .env")));
    Ok(Json(app.jarvis.status().await))
}

fn bad(e: anyhow::Error) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, format!("{e:#}"))
}

#[derive(Serialize)]
struct StateBody {
    config: CommandTable,
    config_path: String,
    actions: Vec<ActionOut>,
    mode: &'static str,
    log_path: String,
}

async fn mode(app: &App) -> &'static str {
    match &*app.game.read().await {
        None => "offline",
        Some(g) if g.is_mock() => "mock",
        Some(_) => "game",
    }
}

async fn state(State(app): State<Arc<App>>) -> Result<Json<StateBody>, ApiError> {
    let config = CommandTable::load(&app.config).map_err(bad)?;
    crate::i18n::set_reply(config.reply_lang());
    if config.lang != crate::i18n::lang() {
        crate::i18n::set(config.lang);
        load_labels(&app).await;
    }
    Ok(Json(StateBody {
        config,
        config_path: app.config.display().to_string(),
        actions: actions_out(&app).await,
        mode: mode(&app).await,
        log_path: app.journal.path().display().to_string(),
    }))
}

/// The page, in Jarvis's language (read by the page from `<html lang>`).
fn page() -> String {
    PAGE.replacen("<html lang=\"fr\">", &format!("<html lang=\"{}\">", crate::i18n::lang().code()), 1)
}

#[derive(Deserialize)]
struct LangBody {
    lang: crate::i18n::Lang,
}

#[derive(Serialize)]
struct LangDone {
    lang: crate::i18n::Lang,
    /// The workflows were the other language's defaults and were swapped for this one's.
    replaced_workflows: bool,
}

/// Switches Jarvis's language: saved in commands.toml, with, when the workflows are still the
/// other language's defaults, this language's default workflows. Default replies follow the
/// reply language, and so does the voice.
async fn set_lang(State(app): State<Arc<App>>, Json(body): Json<LangBody>) -> Result<Json<LangDone>, ApiError> {
    use crate::i18n::Lang;
    let _guard = app.save_lock.lock().await;
    let mut table = CommandTable::load(&app.config).map_err(bad)?;
    let lang = body.lang;
    let defaults = |l: Lang| -> anyhow::Result<CommandTable> { toml::from_str::<CommandTable>(l.default_config())?.normalized() };
    let flows_text = |t: &CommandTable| toml::to_string(&t.flows).unwrap_or_default();
    let mut replaced = false;
    if table.lang != lang {
        // Default workflows whose replies were put in another reply language are still untouched.
        let mut probe = table.clone();
        probe.localize_default_texts(table.lang).map_err(bad)?;
        if flows_text(&probe) == flows_text(&defaults(table.lang).map_err(bad)?) && table.commands.is_empty() {
            table.flows = defaults(lang).map_err(bad)?.flows;
            replaced = true;
        }
    }
    table.lang = lang;
    table.localize_default_texts(table.reply_lang()).map_err(bad)?;
    table.fit_voice();
    table.save(&app.config).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    crate::i18n::set(lang);
    crate::i18n::set_reply(table.reply_lang());
    load_labels(&app).await;
    app.journal.log(Event::new("info").detail(match lang {
        Lang::Fr => "langue : français (redémarrer jarvis pour appliquer)".to_owned(),
        Lang::En => "language: English (restart jarvis to apply)".to_owned(),
    }));
    Ok(Json(LangDone { lang, replaced_workflows: replaced }))
}

#[derive(Deserialize)]
struct ReplyLangBody {
    /// `None`: the same as `lang`.
    reply_lang: Option<crate::i18n::Lang>,
}

/// Sets the language Jarvis answers in, whatever the commands' language: saved in
/// commands.toml, with the voice and the default replies and workflow texts of that language.
async fn set_reply_lang(State(app): State<Arc<App>>, Json(body): Json<ReplyLangBody>) -> Result<Json<CommandTable>, ApiError> {
    use crate::i18n::{tr, Lang};
    let _guard = app.save_lock.lock().await;
    let mut table = CommandTable::load(&app.config).map_err(bad)?;
    table.reply_lang = body.reply_lang;
    table.localize_default_texts(table.reply_lang()).map_err(bad)?;
    table.fit_voice();
    table.save(&app.config).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    crate::i18n::set_reply(table.reply_lang());
    let which = match table.reply_lang() {
        Lang::Fr => tr("français", "French"),
        Lang::En => tr("anglais", "English"),
    };
    app.journal.log(Event::new("info").detail(format!(
        "{} {which} {}",
        tr("réponses de Jarvis :", "Jarvis's replies:"),
        tr("(redémarrer jarvis pour appliquer)", "(restart jarvis to apply)")
    )));
    Ok(Json(table))
}

async fn save_config(State(app): State<Arc<App>>, Json(table): Json<CommandTable>) -> Result<Json<CommandTable>, ApiError> {
    let mut table = table.normalized().map_err(bad)?;
    let _guard = app.save_lock.lock().await;
    // The languages have their own routes (/api/lang, /api/reply_lang): the page doesn't send them.
    match CommandTable::load(&app.config) {
        Ok(disk) => (table.lang, table.reply_lang) = (disk.lang, disk.reply_lang),
        Err(_) => (table.lang, table.reply_lang) = (crate::i18n::lang(), None),
    }
    table.save(&app.config).map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    crate::i18n::set(table.lang);
    crate::i18n::set_reply(table.reply_lang());
    let text = format!(
        "{} {} {} {} {}",
        table.commands.len(),
        crate::i18n::tr("commandes et", "commands and"),
        table.flows.len(),
        crate::i18n::tr("workflows enregistrés dans", "workflows saved to"),
        app.config.display()
    );
    eprintln!("{text}");
    app.journal.log(Event::new("info").detail(format!("{text} {}", crate::i18n::tr("(redémarrer jarvis pour appliquer)", "(restart jarvis to apply)"))));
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

async fn refresh_actions(State(app): State<Arc<App>>) -> Result<Json<Vec<ActionOut>>, ApiError> {
    // Only from the game: a refresh that silently reread the saved file would be misleading.
    let game = app.game.read().await.clone();
    match &game {
        Some(g) if g.is_mock() => {}
        Some(g) if g.status() == "connected" => {}
        _ => return Err(ApiError(StatusCode::CONFLICT, crate::i18n::tr("jeu non détecté : lancez Star Citizen, puis « Se connecter »", "game not detected: start Star Citizen, then \"Connect\"").into())),
    }
    load_actions(&app).await.map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    load_labels(&app).await;
    Ok(Json(actions_out(&app).await))
}

#[derive(Deserialize)]
struct TriggerBody {
    action: String,
    hold_ms: Option<u32>,
}

async fn trigger(State(app): State<Arc<App>>, Json(body): Json<TriggerBody>) -> Result<Json<serde_json::Value>, ApiError> {
    let game = app.game.read().await.clone();
    let Some(game) = &game else {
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
/// Microphones for Settings: the Windows default and the others.
async fn inputs() -> Result<Json<crate::voice::Inputs>, ApiError> {
    tokio::task::spawn_blocking(crate::voice::inputs)
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))
}

/// Waits up to 10 s for the key, mouse button or joystick button to use as push-to-talk.
/// `null` when Escape is pressed or nothing comes.
async fn ptt_capture() -> Result<Json<Option<crate::ptt::PushToTalk>>, ApiError> {
    tokio::task::spawn_blocking(|| crate::ptt::capture(Duration::from_secs(10)))
        .await
        .map_err(|e| ApiError(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(Json)
        .map_err(|e| ApiError(StatusCode::BAD_REQUEST, format!("{e:#}")))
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