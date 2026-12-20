//! Local admin page for commands.toml: see `sc_jarvis::admin_server`.
//!
//!     cargo run --bin jarvis-admin                  actions from actions.json, no game
//!     cargo run --bin jarvis-admin -- --mock        mock game (list + test actions)
//!     cargo run --bin jarvis-admin -- --live        real game; saves actions.json
//!
//! Options: --config <commands.toml>  --actions <actions.json>  --log <jarvis-log.jsonl>  --port <8787>

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    sc_jarvis::admin_server::serve(sc_jarvis::admin_server::parse_args()?, None).await
}
