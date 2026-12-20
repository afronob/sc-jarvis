//! Lists the game actions that a client can trigger, grouped by category.
//!
//!     cargo run --bin list-actions -- --mock
//!     cargo run --bin list-actions                      (asks for the passphrase)
//!     cargo run --bin list-actions -- --json actions.json

use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Serialize)]
struct Action {
    name: String,
    category: String,
    holdable: bool,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let use_mock = args.iter().any(|a| a == "--mock");
    let json_path = args
        .iter()
        .position(|a| a == "--json")
        .map(|i| args.get(i + 1).cloned().ok_or("--json needs a file path"))
        .transpose()?;

    let session = sc_jarvis::open_session(use_mock).await?;
    let mut actions: Vec<Action> = sc_telemetry_client::list_triggerable_actions(&session.link)
        .await?
        .into_iter()
        .map(|a| Action { name: a.action_name, category: a.category, holdable: a.holdable })
        .collect();
    actions.sort_by(|a, b| (&a.category, &a.name).cmp(&(&b.category, &b.name)));

    if actions.is_empty() {
        eprintln!("The game lists no action. Is \"Game Telemetry Actions\" set to Yes?");
    }

    let mut by_category: BTreeMap<&str, Vec<&Action>> = BTreeMap::new();
    for action in &actions {
        by_category.entry(&action.category).or_default().push(action);
    }
    for (category, list) in &by_category {
        println!("[{category}]");
        for action in list {
            let hold = if action.holdable { "  (holdable)" } else { "" };
            println!("  {}{hold}", action.name);
        }
    }
    println!("\n{} actions", actions.len());

    if let Some(path) = json_path {
        std::fs::write(&path, serde_json::to_string_pretty(&actions)?)?;
        println!("written to {path}");
    }
    Ok(())
}
