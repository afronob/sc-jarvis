//! Workflows: a voice phrase starts a graph of steps (conditions, game actions,
//! waits, speech). Every `[[command]]` of commands.toml is also run as a small
//! workflow, so one engine runs both.
//!
//! ```toml
//! [[flow]]
//! name = "Préparer l'atterrissage"
//! phrases = ["préparer l'atterrissage"]
//! start = "check"
//!
//! [flow.nodes.check]
//! type = "if"
//! when = { landed = false }
//! then = "gear"
//! else = "landed"
//!
//! [flow.nodes.gear]
//! type = "action"
//! action = "v_toggle_landing_system"
//! ok = "wait_gear"
//! failed = "failed"
//!
//! [flow.nodes.wait_gear]
//! type = "wait_state"
//! when = { gear = "deployed" }
//! timeout_ms = 3000
//! ok = "ready"
//! timeout = "failed"
//!
//! [flow.nodes.ready]
//! type = "reply"
//! outcome = "ok"
//! text = ["Prêt pour l'atterrissage."]
//! ```
//!
//! A port left out ends the run there. `parallel` starts other branches at the same
//! time as a node: `parallel = { gear = ["lights"] }` runs `lights` and what follows it
//! alongside `gear`; the run ends when every branch has. `layout` holds node positions
//! for the admin editor; jarvis ignores it.

use std::collections::BTreeMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{bail, Result};
use serde::{Deserialize, Serialize};

use crate::commands::{normalize, Command, CommandTable};
use crate::game::Game;
use crate::journal::{self, Event, Journal, Outcome};
use crate::state::When;

/// Longest wait a node may ask for.
pub const MAX_WAIT_MS: u32 = 60_000;
const DEFAULT_TIMEOUT_MS: u32 = 5_000;
/// Steps a run may take before it is stopped: guards against a loop in the graph.
pub const MAX_STEPS: usize = 100;

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Flow {
    /// Shown in logs and in the editor; the first phrase when empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub phrases: Vec<String>,
    /// Id of the first node.
    pub start: String,
    pub nodes: BTreeMap<String, Node>,
    /// Node id -> first nodes of the branches started at the same time as it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub parallel: BTreeMap<String, Vec<String>>,
    /// Node positions in the admin editor, `[x, y]`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<String, [f32; 2]>,
}

/// One step. The fields holding node ids are its output ports.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Node {
    /// Branches on the flight state. `else` receives the reason as `{reason}`.
    If {
        when: When,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        then: Option<String>,
        #[serde(rename = "else", default, skip_serializing_if = "Option::is_none")]
        otherwise: Option<String>,
    },
    /// Several conditions, tried in order: the first that holds picks the way.
    /// `else` (none holds) receives the first condition's reason as `{reason}`.
    Switch {
        cases: Vec<Case>,
        #[serde(rename = "else", default, skip_serializing_if = "Option::is_none")]
        otherwise: Option<String>,
    },
    /// Triggers a game action.
    Action {
        action: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hold_ms: Option<u32>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        failed: Option<String>,
    },
    /// Pauses.
    Wait {
        ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// Waits until the flight state matches, at most `timeout_ms`.
    WaitState {
        when: When,
        #[serde(default = "default_timeout")]
        timeout_ms: u32,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        ok: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        timeout: Option<String>,
    },
    /// Says one of `text`, whatever the outcome settings.
    Say {
        text: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
    /// Sets the run's outcome and says the reply: one of `text`, else the
    /// table's `[replies]` for that outcome. Said only if `[speech]` allows it.
    Reply {
        outcome: Outcome,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        text: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        next: Option<String>,
    },
}

/// One way out of a [`Node::Switch`].
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub when: When,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<String>,
}

fn default_timeout() -> u32 {
    DEFAULT_TIMEOUT_MS
}

impl Node {
    /// The output ports: (port name, target).
    pub fn ports(&self) -> Vec<(String, Option<&str>)> {
        fn named<'a>(list: &[(&str, &'a Option<String>)]) -> Vec<(String, Option<&'a str>)> {
            list.iter().map(|(n, t)| (n.to_string(), t.as_deref())).collect()
        }
        match self {
            Node::If { then, otherwise, .. } => named(&[("then", then), ("else", otherwise)]),
            Node::Switch { cases, otherwise } => cases
                .iter()
                .enumerate()
                .map(|(i, c)| (format!("cases[{i}]"), c.next.as_deref()))
                .chain([("else".to_owned(), otherwise.as_deref())])
                .collect(),
            Node::Action { ok, failed, .. } => named(&[("ok", ok), ("failed", failed)]),
            Node::Wait { next, .. } | Node::Say { next, .. } | Node::Reply { next, .. } => named(&[("next", next)]),
            Node::WaitState { ok, timeout, .. } => named(&[("ok", ok), ("timeout", timeout)]),
        }
    }
}

impl From<&Command> for Flow {
    /// The command as a workflow: [if] → action → reply ok / failed, else reply skipped.
    fn from(c: &Command) -> Self {
        let reply = |outcome, text: &Vec<String>| Node::Reply { outcome, text: text.clone(), next: None };
        let mut nodes = BTreeMap::new();
        nodes.insert(
            "action".to_owned(),
            Node::Action { action: c.action.clone(), hold_ms: c.hold_ms, ok: Some("ok".into()), failed: Some("failed".into()) },
        );
        nodes.insert("ok".to_owned(), reply(Outcome::Ok, &c.replies.ok));
        nodes.insert("failed".to_owned(), reply(Outcome::Failed, &c.replies.failed));
        let start = if c.when.is_empty() {
            "action"
        } else {
            nodes.insert(
                "check".to_owned(),
                Node::If { when: c.when.clone(), then: Some("action".into()), otherwise: Some("skipped".into()) },
            );
            nodes.insert("skipped".to_owned(), reply(Outcome::Skipped, &c.replies.skipped));
            "check"
        };
        Flow { name: String::new(), phrases: c.phrases.clone(), start: start.into(), nodes, parallel: BTreeMap::new(), layout: BTreeMap::new() }
    }
}

fn tidy(list: &mut Vec<String>) {
    list.iter_mut().for_each(|t| *t = t.trim().to_owned());
    list.retain(|t| !t.is_empty());
}

impl Flow {
    /// The name for logs: `name`, else the first phrase.
    pub fn label(&self) -> &str {
        if self.name.is_empty() {
            self.phrases.first().map_or("?", |p| p.as_str())
        } else {
            &self.name
        }
    }

    /// Normalises phrases and texts, drops layout entries of missing nodes.
    pub fn normalize(&mut self) {
        self.name = self.name.trim().to_owned();
        self.start = self.start.trim().to_owned();
        self.phrases = self.phrases.iter().map(|p| normalize(p)).filter(|p| !p.is_empty()).collect();
        for node in self.nodes.values_mut() {
            match node {
                Node::Action { action, .. } => *action = action.trim().to_owned(),
                Node::Say { text, .. } | Node::Reply { text, .. } => tidy(text),
                _ => {}
            }
        }
        let nodes = &self.nodes;
        self.layout.retain(|id, _| nodes.contains_key(id));
        for targets in self.parallel.values_mut() {
            targets.iter_mut().for_each(|t| *t = t.trim().to_owned());
            targets.retain(|t| !t.is_empty());
            targets.dedup();
        }
        self.parallel.retain(|id, targets| nodes.contains_key(id) && !targets.is_empty());
    }

    pub fn check(&self) -> Result<()> {
        let name = self.label();
        if self.phrases.is_empty() {
            bail!("workflow {name:?} has no phrase");
        }
        if let Some(p) = self.phrases.iter().find(|p| p.contains('"')) {
            bail!("phrase {p:?} contains a double quote");
        }
        if !self.nodes.contains_key(&self.start) {
            bail!("workflow {name:?}: start node {:?} doesn't exist", self.start);
        }
        for (id, targets) in &self.parallel {
            for target in targets {
                if target == id || !self.nodes.contains_key(target) {
                    bail!("workflow {name:?}: node {id} starts {target:?} at the same time, which doesn't exist");
                }
            }
        }
        for (id, node) in &self.nodes {
            if id.is_empty() || id.chars().any(char::is_whitespace) {
                bail!("workflow {name:?}: node id {id:?} is empty or has spaces");
            }
            for (port, target) in node.ports() {
                if let Some(target) = target {
                    if !self.nodes.contains_key(target) {
                        bail!("workflow {name:?}: node {id}.{port} leads to {target:?}, which doesn't exist");
                    }
                }
            }
            let whens: Vec<&When> = match node {
                Node::If { when, .. } | Node::WaitState { when, .. } => vec![when],
                Node::Switch { cases, .. } => cases.iter().map(|c| &c.when).collect(),
                _ => vec![],
            };
            for w in whens {
                w.validate().map_err(|e| anyhow::anyhow!("workflow {name:?}: node {id}: {e}"))?;
            }
            match node {
                Node::If { when, .. } if when.is_empty() => bail!("workflow {name:?}: node {id} has no condition"),
                Node::Switch { cases, .. } if cases.is_empty() => bail!("workflow {name:?}: node {id} has no condition"),
                Node::Switch { cases, .. } if cases.iter().any(|c| c.when.is_empty()) => {
                    bail!("workflow {name:?}: node {id} has an empty condition")
                }
                Node::Action { action, .. } if action.is_empty() => bail!("workflow {name:?}: node {id} has no action"),
                Node::Wait { ms, .. } if *ms > MAX_WAIT_MS => {
                    bail!("workflow {name:?}: node {id} waits more than {MAX_WAIT_MS} ms")
                }
                Node::WaitState { when, timeout_ms, .. } => {
                    if when.is_empty() {
                        bail!("workflow {name:?}: node {id} has no condition");
                    }
                    if !(1..=MAX_WAIT_MS).contains(timeout_ms) {
                        bail!("workflow {name:?}: node {id}: timeout_ms must be between 1 and {MAX_WAIT_MS}");
                    }
                }
                Node::Say { text, .. } if text.is_empty() => bail!("workflow {name:?}: node {id} has no text"),
                _ => {}
            }
        }
        Ok(())
    }

    /// Every game action the workflow can trigger, with whether it holds.
    pub fn actions(&self) -> impl Iterator<Item = (&str, bool)> {
        self.nodes.values().filter_map(|n| match n {
            Node::Action { action, hold_ms, .. } => Some((action.as_str(), hold_ms.is_some())),
            _ => None,
        })
    }
}

/// A file of workflows, as the admin page exports and imports them: `[[flow]]` entries in
/// commands.toml's syntax. Other tables are ignored, so a whole commands.toml imports too.
#[derive(Debug, Default, Deserialize, Serialize)]
pub struct FlowFile {
    #[serde(rename = "flow", default)]
    pub flows: Vec<Flow>,
}

const EXPORT_HEADER: &str = "# sc-jarvis workflows. Import them in the admin page: Workflows > Importer.\n\n";

impl FlowFile {
    /// TOML text for `flows`.
    pub fn export(flows: Vec<Flow>) -> Result<String> {
        Ok(format!("{EXPORT_HEADER}{}", toml::to_string(&FlowFile { flows })?))
    }

    /// The workflows of a TOML text, normalised and checked one by one.
    pub fn import(text: &str) -> Result<Vec<Flow>> {
        let file: FlowFile = toml::from_str(text).map_err(|e| anyhow::anyhow!("fichier illisible : {e}"))?;
        if file.flows.is_empty() {
            bail!("aucun workflow ([[flow]]) dans ce fichier");
        }
        let mut flows = file.flows;
        for flow in &mut flows {
            flow.normalize();
            flow.check()?;
        }
        Ok(flows)
    }
}

fn fill(template: &str, phrase: &str, action: &str, reason: &str) -> String {
    template.replace("{phrase}", phrase).replace("{action}", action).replace("{reason}", reason)
}

/// What a run did, for tests and callers.
#[derive(Debug, Default)]
pub struct RunReport {
    /// Set by the last reply node reached; `None` if none was.
    pub outcome: Option<Outcome>,
    /// Everything Jarvis said or would have said, in order.
    pub spoken: Vec<String>,
    pub steps: usize,
}

/// Runs workflows against the game.
#[derive(Clone)]
pub struct Runner {
    pub game: Arc<Game>,
    pub table: Arc<CommandTable>,
    pub journal: Arc<Journal>,
    /// Says a text aloud; [`crate::speech::Speaker::say`] in jarvis.
    pub speak: Arc<dyn Fn(&str) + Send + Sync>,
    /// Actions are logged, not sent, and count as done.
    pub dry_run: bool,
}

/// One run of a workflow, shared by its branches.
struct RunCtx {
    flow: Flow,
    phrase: String,
    confidence: f32,
    steps: AtomicUsize,
    stopped: AtomicBool,
    report: Mutex<RunReport>,
    /// Branches started and not yet awaited.
    branches: Mutex<Vec<tokio::task::JoinHandle<()>>>,
}

impl Runner {
    pub async fn run(&self, flow: &Flow, phrase: &str, confidence: f32) -> RunReport {
        let ctx = Arc::new(RunCtx {
            flow: flow.clone(),
            phrase: phrase.to_owned(),
            confidence,
            steps: AtomicUsize::new(0),
            stopped: AtomicBool::new(false),
            report: Mutex::new(RunReport::default()),
            branches: Mutex::new(Vec::new()),
        });
        self.clone().walk(ctx.clone(), flow.start.clone()).await;
        // Branches may start more branches: wait until none is left.
        loop {
            let started = std::mem::take(&mut *ctx.branches.lock().unwrap());
            if started.is_empty() {
                break;
            }
            for branch in started {
                let _ = branch.await;
            }
        }
        let mut report = std::mem::take(&mut *ctx.report.lock().unwrap());
        report.steps = ctx.steps.load(Ordering::SeqCst).min(MAX_STEPS);
        report
    }

    /// Follows one branch from `start`; the branches it meets run on their own tasks.
    fn walk(self, ctx: Arc<RunCtx>, start: String) -> Pin<Box<dyn Future<Output = ()> + Send>> {
        Box::pin(async move {
            let flow = &ctx.flow;
            let phrase = ctx.phrase.as_str();
            let confidence = ctx.confidence;
            let mut reason = String::new();
            let mut last_action = String::new();
            let mut last_status: Option<String> = None;
            let mut current = Some(start);

            while let Some(id) = current.take() {
                // Shared by every branch, so a loop that starts branches stops too.
                if ctx.steps.fetch_add(1, Ordering::SeqCst) >= MAX_STEPS {
                    if !ctx.stopped.swap(true, Ordering::SeqCst) {
                        self.info(match crate::i18n::lang() {
                            crate::i18n::Lang::Fr => format!("workflow « {} » arrêté : plus de {MAX_STEPS} étapes", flow.label()),
                            crate::i18n::Lang::En => format!("workflow \"{}\" stopped: more than {MAX_STEPS} steps", flow.label()),
                        });
                    }
                    break;
                }
                let Some(node) = flow.nodes.get(&id) else { break };
                for target in flow.parallel.get(&id).into_iter().flatten() {
                    let branch = tokio::spawn(self.clone().walk(ctx.clone(), target.clone()));
                    ctx.branches.lock().unwrap().push(branch);
                }
                current = match node {
                    Node::If { when, then, otherwise } => match when.check(&self.game.current_state()) {
                        Ok(()) => then.clone(),
                        Err(r) => {
                            reason = r;
                            otherwise.clone()
                        }
                    },
                    Node::Switch { cases, otherwise } => {
                        let state = self.game.current_state();
                        match cases.iter().find(|c| c.when.check(&state).is_ok()) {
                            Some(case) => case.next.clone(),
                            None => {
                                if let Some(Err(r)) = cases.first().map(|c| c.when.check(&state)) {
                                    reason = r;
                                }
                                otherwise.clone()
                            }
                        }
                    }
                    Node::Action { action, hold_ms, ok, failed } => {
                        last_action = action.clone();
                        let (next, step_ok) = if self.dry_run {
                            println!("» « {phrase} » → {action} (dry run)");
                            self.journal.log(Event::new("dry").phrase(phrase).action(action).confidence(confidence));
                            last_status = None;
                            (ok, true)
                        } else {
                            match self.game.trigger(action, *hold_ms).await {
                                Ok(status) if status.ends_with("_OK") => {
                                    last_status = Some(status);
                                    (ok, true)
                                }
                                Ok(status) => {
                                    reason = journal::status_reason(&status);
                                    last_status = Some(status);
                                    (failed, false)
                                }
                                Err(r) => {
                                    reason = r;
                                    last_status = None;
                                    (failed, false)
                                }
                            }
                        };
                        // A result going straight to a reply is reported by that reply.
                        let replied = next.as_ref().and_then(|n| flow.nodes.get(n)).is_some_and(|n| matches!(n, Node::Reply { .. }));
                        if !replied && !self.dry_run {
                            let mut event = Event::new("step").phrase(phrase).action(action);
                            if let Some(s) = &last_status {
                                event = event.detail(s.clone());
                            }
                            if !step_ok {
                                event = event.reason(reason.clone());
                            }
                            self.journal.log(event);
                        }
                        next.clone()
                    }
                    Node::Wait { ms, next } => {
                        tokio::time::sleep(Duration::from_millis(u64::from(*ms))).await;
                        next.clone()
                    }
                    Node::WaitState { when, timeout_ms, ok, timeout } => {
                        let mut rx = self.game.state();
                        let wait = async { rx.wait_for(|s| when.check(s).is_ok()).await.is_ok() };
                        let reached = tokio::time::timeout(Duration::from_millis(u64::from(*timeout_ms)), wait).await;
                        match reached {
                            Ok(true) => ok.clone(),
                            _ => {
                                reason = when.check(&self.game.current_state()).err().unwrap_or_else(|| crate::i18n::speaking(|| crate::i18n::tr("délai dépassé", "timed out")).into());
                                timeout.clone()
                            }
                        }
                    }
                    Node::Say { text, next } => {
                        let text = fill(&text[journal::random_index(text.len())], phrase, &last_action, &reason);
                        println!("  Jarvis : « {text} »");
                        (self.speak)(&text);
                        self.journal.log(Event::new("say").phrase(phrase).reply(text.clone()));
                        ctx.report.lock().unwrap().spoken.push(text);
                        next.clone()
                    }
                    Node::Reply { outcome, text, next } => {
                        let reply = journal::pick_reply(text, &self.table, *outcome, phrase, &last_action, &reason);
                        let status_text = last_status.as_deref().map_or("-", |s| s.trim_start_matches("TRIGGER_GAME_ACTION_STATUS_"));
                        println!("» « {phrase} » → {} : {status_text}", if last_action.is_empty() { "-" } else { &last_action });
                        println!("  Jarvis : « {reply} »");
                        if self.table.speech.says(outcome.kind()) {
                            (self.speak)(&reply);
                        }
                        let mut event = Event::new(outcome.kind()).phrase(phrase).reply(reply.clone()).confidence(confidence);
                        if !last_action.is_empty() {
                            event = event.action(&last_action);
                        }
                        if *outcome != Outcome::Ok && !reason.is_empty() {
                            event = event.reason(reason.clone());
                        }
                        if let Some(s) = &last_status {
                            event = event.detail(s.clone());
                        }
                        self.journal.log(event);
                        let mut report = ctx.report.lock().unwrap();
                        report.outcome = Some(*outcome);
                        report.spoken.push(reply);
                        drop(report);
                        next.clone()
                    }
                };
            }
        })
    }

    fn info(&self, text: String) {
        eprintln!("{text}");
        self.journal.log(Event::new("info").detail(text));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MACRO: &str = r#"
        [[flow]]
        name = "Préparer l'atterrissage"
        phrases = ["Préparer  l'atterrissage"]
        start = "gear"

        [flow.nodes.gear]
        type = "action"
        action = "v_toggle_landing_system"
        ok = "wait_gear"
        failed = "failed"

        [flow.nodes.wait_gear]
        type = "wait_state"
        when = { gear = "deployed" }
        timeout_ms = 3000
        ok = "ready"
        timeout = "failed"

        [flow.nodes.ready]
        type = "reply"
        outcome = "ok"
        text = ["Prêt pour l'atterrissage."]

        [flow.nodes.failed]
        type = "reply"
        outcome = "failed"
        text = ["Échec : {reason}."]

        [flow.layout]
        gear = [24.0, 174.0]
        gone = [0.0, 0.0]
    "#;

    fn table(text: &str) -> CommandTable {
        toml::from_str::<CommandTable>(text).unwrap().normalized().unwrap()
    }

    async fn runner(table: CommandTable) -> (Runner, Arc<Mutex<Vec<String>>>, std::path::PathBuf) {
        static N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = N.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let log = std::env::temp_dir().join(format!("jarvis-flow-test-{}-{n}.jsonl", std::process::id()));
        let said = Arc::new(Mutex::new(Vec::new()));
        let sink = said.clone();
        let runner = Runner {
            game: Arc::new(Game::mock().await.unwrap()),
            table: Arc::new(table),
            journal: Arc::new(Journal::open(&log)),
            speak: Arc::new(move |t: &str| sink.lock().unwrap().push(t.to_owned())),
            dry_run: false,
        };
        (runner, said, log)
    }

    #[test]
    fn parses_normalizes_and_round_trips() {
        let t = table(MACRO);
        let flow = &t.flows[0];
        assert_eq!(flow.phrases, ["préparer l'atterrissage"]);
        assert_eq!(flow.layout.keys().collect::<Vec<_>>(), ["gear"]);
        let text = toml::to_string(&t).unwrap();
        let back = table(&text);
        assert_eq!(back.flows, t.flows);
    }

    #[test]
    fn exports_and_imports_flow_files() {
        let t = table(MACRO);
        let text = FlowFile::export(t.flows.clone()).unwrap();
        assert!(text.starts_with("# sc-jarvis workflows"));
        assert_eq!(FlowFile::import(&text).unwrap(), t.flows);
        // A whole commands.toml: only its workflows are taken.
        let whole = format!("min_confidence = 0.5\n[[command]]\nphrases = [\"ping\"]\naction = \"v_invoke_ping\"\n{MACRO}");
        assert_eq!(FlowFile::import(&whole).unwrap().len(), 1);
        assert!(FlowFile::import("min_confidence = 0.5").unwrap_err().to_string().contains("aucun workflow"));
        assert!(FlowFile::import(&MACRO.replace("ok = \"ready\"", "ok = \"nowhere\"")).is_err());
    }

    #[test]
    fn rejects_typos_and_broken_links() {
        let typo = MACRO.replace("timeout = \"failed\"", "timout = \"failed\"");
        assert!(toml::from_str::<CommandTable>(&typo).is_err());
        let broken = MACRO.replace("ok = \"ready\"", "ok = \"nowhere\"");
        let err = toml::from_str::<CommandTable>(&broken).unwrap().normalized().unwrap_err();
        assert!(err.to_string().contains("nowhere"), "{err}");
    }

    #[test]
    fn phrases_are_unique_across_commands_and_flows() {
        let text = format!("{MACRO}\n[[command]]\nphrases = [\"préparer l'atterrissage\"]\naction = \"v_invoke_ping\"\n");
        assert!(toml::from_str::<CommandTable>(&text).unwrap().normalized().is_err());
    }

    #[tokio::test]
    async fn command_runs_as_a_flow() {
        let t = table(
            r#"
            [[command]]
            phrases = ["sortir le train"]
            action = "v_toggle_landing_system"
            when = { gear = "retracted" }
            replies = { ok = ["Train sorti."], skipped = ["Inutile, {reason}."] }
            "#,
        );
        let flow = Flow::from(&t.commands[0]);
        flow.check().unwrap();
        let (r, said, log) = runner(t).await;
        let first = r.run(&flow, "sortir le train", 1.0).await;
        assert_eq!(first.outcome, Some(Outcome::Ok));
        assert_eq!(first.spoken, ["Train sorti."]);
        // The mock gear is now moving: the condition no longer holds.
        let second = r.run(&flow, "sortir le train", 1.0).await;
        assert_eq!(second.outcome, Some(Outcome::Skipped));
        assert_eq!(second.spoken, ["Inutile, le train est en cours de sortie."]);
        assert_eq!(said.lock().unwrap().len(), 2);
        let _ = std::fs::remove_file(log);
    }

    const PARALLEL: &str = r#"
        [[flow]]
        phrases = ["tout ensemble"]
        start = "gear"

        [flow.parallel]
        gear = ["hello"]

        [flow.nodes.gear]
        type = "action"
        action = "v_toggle_landing_system"
        ok = "ok"

        [flow.nodes.ok]
        type = "reply"
        outcome = "ok"
        text = ["Train sorti."]

        [flow.nodes.hello]
        type = "say"
        text = ["Bonjour."]
    "#;

    #[tokio::test]
    async fn runs_parallel_branches() {
        let t = table(PARALLEL);
        let flow = t.flows[0].clone();
        let (r, _said, log) = runner(t).await;
        let report = r.run(&flow, "tout ensemble", 1.0).await;
        assert_eq!(report.outcome, Some(Outcome::Ok));
        let mut spoken = report.spoken.clone();
        spoken.sort();
        assert_eq!(spoken, ["Bonjour.", "Train sorti."]);
        assert_eq!(report.steps, 3);
        assert_eq!(r.game.current_state().gear, Some(crate::state::Deploy::Deploying));
        let _ = std::fs::remove_file(log);
    }

    #[test]
    fn checks_parallel_targets() {
        assert!(toml::from_str::<CommandTable>(&PARALLEL.replace("[\"hello\"]", "[\"nowhere\"]")).unwrap().normalized().is_err());
        assert!(toml::from_str::<CommandTable>(&PARALLEL.replace("[\"hello\"]", "[\"gear\"]")).unwrap().normalized().is_err());
        // A branch from a node that no longer exists is dropped, like its layout.
        let t = table(&PARALLEL.replace("gear = [\"hello\"]", "gone = [\"hello\"]"));
        assert!(t.flows[0].parallel.is_empty());
    }

    #[tokio::test]
    async fn parallel_loops_are_stopped() {
        // Each step starts one more branch on itself: the shared step count ends it.
        let t = table(
            r#"
            [[flow]]
            phrases = ["boucle"]
            start = "a"
            parallel = { a = ["b"], b = ["a"] }
            [flow.nodes.a]
            type = "wait"
            ms = 1
            next = "b"
            [flow.nodes.b]
            type = "wait"
            ms = 1
            next = "a"
            "#,
        );
        let flow = t.flows[0].clone();
        let (r, _said, log) = runner(t).await;
        let report = tokio::time::timeout(Duration::from_secs(10), r.run(&flow, "boucle", 1.0)).await.unwrap();
        assert_eq!(report.steps, MAX_STEPS);
        let _ = std::fs::remove_file(log);
    }

    #[tokio::test]
    async fn waits_for_the_flight_state() {
        let t = table(MACRO);
        let flow = t.flows[0].clone();
        let (r, _, log) = runner(t).await;
        let report = r.run(&flow, "préparer l'atterrissage", 1.0).await;
        assert_eq!(report.outcome, Some(Outcome::Ok));
        assert_eq!(report.spoken, ["Prêt pour l'atterrissage."]);
        let _ = std::fs::remove_file(log);
    }

    #[tokio::test]
    async fn wait_state_times_out_with_a_reason() {
        let t = table(&MACRO.replace("timeout_ms = 3000", "timeout_ms = 100"));
        let flow = t.flows[0].clone();
        let (r, _, log) = runner(t).await;
        let report = r.run(&flow, "préparer l'atterrissage", 1.0).await;
        assert_eq!(report.outcome, Some(Outcome::Failed));
        assert_eq!(report.spoken, ["Échec : le train est en cours de sortie."]);
        let _ = std::fs::remove_file(log);
    }

    #[tokio::test]
    async fn switch_takes_the_first_matching_case() {
        // Mock start: landed, gear retracted, lights off.
        let text = r#"
            [[flow]]
            phrases = ["statut"]
            start = "s"
            [flow.nodes.s]
            type = "switch"
            cases = [
                { when = { gear = "deployed" }, next = "deployed" },
                { when = { landed = true, lights = false }, next = "dark" },
                { when = { landed = true }, next = "landed" },
            ]
            else = "other"
            [flow.nodes.deployed]
            type = "say"
            text = ["deployed"]
            [flow.nodes.dark]
            type = "say"
            text = ["dark"]
            [flow.nodes.landed]
            type = "say"
            text = ["landed"]
            [flow.nodes.other]
            type = "say"
            text = ["{reason}"]
            "#;
        let t = table(text);
        let flow = t.flows[0].clone();
        let (r, _, log) = runner(t.clone()).await;
        assert_eq!(r.run(&flow, "statut", 1.0).await.spoken, ["dark"]);
        let mut only_deployed = flow.clone();
        if let Some(Node::Switch { cases, .. }) = only_deployed.nodes.get_mut("s") {
            cases.truncate(1);
        }
        assert_eq!(r.run(&only_deployed, "statut", 1.0).await.spoken, ["le train est déjà rentré"]);
        let empty = text.replace("{ when = { landed = true }, next", "{ when = {}, next");
        assert_ne!(empty, text);
        assert!(toml::from_str::<CommandTable>(&empty).unwrap().normalized().is_err());
        let _ = std::fs::remove_file(log);
    }

    #[tokio::test]
    async fn a_loop_is_stopped() {
        let t = table(
            r#"
            [[flow]]
            phrases = ["boucle"]
            start = "a"
            nodes.a = { type = "wait", ms = 0, next = "a" }
            "#,
        );
        let flow = t.flows[0].clone();
        let (r, _, log) = runner(t).await;
        let report = r.run(&flow, "boucle", 1.0).await;
        assert_eq!(report.steps, MAX_STEPS);
        assert_eq!(report.outcome, None);
        let _ = std::fs::remove_file(log);
    }
}
