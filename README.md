# sc-jarvis

Unofficial, independent voice-command tool for Star Citizen. Not affiliated with
Cloud Imperium Games. It uses the game telemetry service of the
[Star Citizen SDK](https://github.com/cig-oss/starcitizen-sdk) (tag `sc-5.0.4`) and
offline French or English speech recognition with [Vosk](https://alphacephei.com/vosk/).

Say a phrase from `commands.toml`, and the game runs the matching action via
`TriggerGameAction`. The grammar is closed: speech that isn't a command is ignored.

![The workflow editor: "quantum mode" switches to NAV if needed, waits for it, then engages the quantum drive](docs/workflow-quantum.png)

*The "Quantum Mode" workflow: if the ship isn't in NAV mode, Jarvis switches to NAV,
waits until the game reports NAV, then engages the quantum drive and answers.*

Jarvis speaks **English and French** (*Jarvis parle aussi français*): the language
chosen at first launch sets the speech recognition, Jarvis's voice and replies, the
game's action names and the whole interface. It can be changed later in Settings.

## Desktop app (Windows)

Download the installer from the [Releases](https://github.com/afronob/sc-jarvis/releases)
page and run it. The first-run setup asks for the language, downloads the Vosk model,
Piper and a voice from their official sources (about 125 MB), then takes the game
passphrase and reads the game's actions. Data lives in `%APPDATA%\sc-jarvis`.

The app updates itself: at start, and from **Settings > About**, it reads `latest.json`
from the latest GitHub release, offers the new version, and installs it only if its
signature matches the public key in `app/tauri.conf.json`.

Build it yourself (after the prerequisites below and `scripts\fetch-deps.ps1 -LibOnly`):

```
cargo install tauri-cli --version "^2" --locked
cd app && cargo tauri build      # installers in target/release/bundle/
```

The build signs the installers for the updater, so it needs the private key:
`TAURI_SIGNING_PRIVATE_KEY` (the key, or the path of its file) and
`TAURI_SIGNING_PRIVATE_KEY_PASSWORD`. A fork makes its own pair with
`cargo tauri signer generate` and puts the public key in `app/tauri.conf.json`.

Releases are built by GitHub Actions when a tag `v<version>` is pushed; the version must
match `app/Cargo.toml`, and the repository secret `TAURI_SIGNING_PRIVATE_KEY` must hold
the private key. The release carries the installers, their signatures and `latest.json`.

## Prerequisites

- Rust 1.88 or later, and `protoc` (the SDK build runs it).
- Fedora: `sudo dnf install rust cargo protobuf-compiler alsa-lib-devel gcc pkgconf-pkg-config unzip`
- Windows: Visual Studio Build Tools (C++), `rustup`, `protoc` (`winget install Google.Protobuf`).
- Vosk library, French model, and [Piper](https://github.com/rhasspy/piper) with a French
  voice: `scripts/fetch-deps.sh` (Linux) or `scripts\fetch-deps.ps1` (Windows). They go to
  `third_party/`, which git ignores. More voices: `scripts\fetch-deps.ps1 -Voices tom,siwis,upmc`
  (Linux: `scripts/fetch-deps.sh tom siwis upmc`).
- Fallback voice on Linux: `spd-say` (Fedora: `sudo dnf install speech-dispatcher-utils`).

## Game settings

**Options > Comms, FOIP, VR & Head Tracking**: **Game Telemetry** = Yes,
**Game Telemetry Actions** = Yes. Copy **Game Telemetry Passphrase**.
The tools read it from `SC_TELEMETRY_PASSPHRASE`, or ask for it. Never pass it as an argument.

## Use

```
cargo run --bin list-actions -- --json actions.json   # the game's action allowlist
cargo run --bin jarvis -- --mock --text               # type phrases, mock game
cargo run --bin jarvis -- --mock --wav tests/audio/commandes.wav
cargo run --bin jarvis -- --mock                      # microphone, mock game
cargo run --bin jarvis -- --dry-run                   # microphone, real game, nothing triggered
cargo run --bin jarvis                                # microphone, real game
```

Options: `--config <file>` (default `commands.toml`),
`--model <dir>` (default `third_party/models/vosk-model-small-fr-0.22`).

### Admin page

```
cargo build --bins                          # jarvis and jarvis-admin
cargo run --bin jarvis-admin                # actions from actions.json, no game
cargo run --bin jarvis-admin -- --mock      # mock game: list and test actions
cargo run --bin jarvis-admin -- --live      # real game (asks for the passphrase), saves actions.json
```

Open http://127.0.0.1:8787/ to edit `commands.toml`: phrases, actions, `hold_ms`,
minimum confidence. One action can have several phrases, and several entries (for
example one with `hold_ms`). "Tester" triggers the action in the game. It listens on
127.0.0.1 only, without authentication. Saving rewrites the file (comments are not
kept); restart `jarvis` to apply. Options: `--config`, `--actions`, `--log`, `--port`.

The **Jarvis** bar starts, stops and restarts jarvis (mock, game dry run, game; microphone
or text typed in the page). The dot and the button stay green while it runs. It runs the
`jarvis` binary next to `jarvis-admin`, so build both first: `cargo build --bins`. For the
game modes, the passphrase comes from `SC_TELEMETRY_PASSPHRASE`, from a `.env` file
(copy `.env.example`; ignored by git), or from the page, which
passes it to jarvis's environment and keeps it in memory only.

The page also shows a live console: what jarvis heard, the action, the result and its
reply, plus the flight state. jarvis writes these events to `jarvis-log.jsonl`
(`--log` to change it); the page reads the same file.

### Conditions and replies

A command can require a flight state, read from the telemetry stream. If the state
doesn't match, nothing is sent to the game:

```toml
[[command]]
phrases = ["sortir le train"]
action = "v_toggle_landing_system"
when = { gear = "retracted" }
replies = { ok = ["Train sorti."], skipped = ["Inutile, {reason}."] }
```

`when` keys: `gear`, `vtol`, `transformation` (`retracted`, `deploying`, `deployed`,
`retracting`), `landed`, `lights` (`true`, `false`), `master_mode` (`nav`, `scm`, `stealth`;
met only once the ship has finished switching). An unknown state (no vehicle) blocks
the command. Replies per outcome: `ok`, `skipped` (condition not met), `failed` (refused
by the game, or not connected); one is picked at random. Placeholders: `{phrase}`,
`{action}`, `{reason}`. Commands without replies use the top-level `[replies]`.

### Workflows

A `[[flow]]` runs several steps for one phrase: a graph of nodes, each pointing to the
next through its ports. A port left out ends the run.

```toml
[[flow]]
name = "Préparer l'atterrissage"
phrases = ["préparer l'atterrissage"]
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
type = "say"
text = ["Prêt pour l'atterrissage."]

[flow.nodes.failed]
type = "reply"
outcome = "failed"
```

| type | fields | ports |
|---|---|---|
| `if` | `when` | `then`, `else` |
| `switch` | `cases = [{ when = {…}, next = "id" }, …]`, tried in order | each case's `next`, `else` |
| `action` | `action`, `hold_ms` | `ok`, `failed` |
| `wait` | `ms` | `next` |
| `wait_state` | `when`, `timeout_ms` (default 5000) | `ok`, `timeout` |
| `say` | `text` (one picked at random) | `next` |
| `reply` | `outcome` (ok, skipped, failed), `text` (else `[replies]`) | `next` |

Several criteria in one `when` must all hold. In the admin page, "Conditions après « ok »" on an
action inserts a `switch` after its `ok` port. Waits are capped at 60 s, and a run stops after 100 steps. Each `[[command]]` runs as a
small workflow (if → action → reply), so both behave the same. Workflows run side by side,
but the same one never twice at once. With `--dry-run`, actions are logged and count as
done. An action not followed by a `reply` is logged as a step (`ÉTAPE` in the admin console).
The admin page's **Workflows** tab edits them on a canvas: drag a node's header to move it
(or use the arrow keys), drag from an output dot to a node to link them, or to empty space
to cut the link; the panel on the right edits the selected node and its links. "→ Workflow"
on a command converts it. Node positions are saved in `[flow.layout]`.

Branches can run at the same time: `[flow.parallel]` maps a node to the nodes that start
along with it, e.g. `action2 = ["si1"]` checks the power state while the ATC request is sent.
Each branch follows its own ports; the run ends when every branch has, and the 100-step limit
counts all of them. In the editor, the **+** under a node adds a node that starts with it
(or drag it to an existing node); these links are drawn dashed.

### Language

Jarvis speaks French or English: `lang = "fr"` or `lang = "en"` at the top of
`commands.toml`, or **Settings > Language** (also in the setup). The language picks the
Vosk model (`vosk-model-small-fr-0.22` or `vosk-model-small-en-us-0.15`), the Piper voice
(a voice of the other language is replaced by `fr_FR-siwis-medium` or
`en_GB-northern_english_male-medium`), the spoken reasons and default replies, the
conditions' names, the game's action labels and the admin page. Phrases must be words of
that language; switching language swaps the default workflows (`defaults/commands.*.toml`)
only if they were not changed. Restart jarvis after a switch.

Jarvis can also answer in another language than the commands': `reply_lang = "en"` (or
`"fr"`) in `commands.toml`, or **Settings > Language > Reply language**. The commands,
the speech model and the admin page keep `lang`. The voice, the built-in replies, the
spoken reasons and the default workflows' replies switch to `reply_lang`. Replies you
wrote yourself stay as they are, so write them in the reply language. Without
`reply_lang`, Jarvis answers in `lang`.

### Voice

Jarvis says its replies with Piper (local neural speech), or with the system voice if
Piper is missing or fails (Windows SAPI, `spd-say` on Linux). The `[speech]` table sets
the engine, voice, volume, speed, and which outcomes are said aloud; the admin page edits
it and has "Écouter" buttons. The microphone is muted while Jarvis speaks, so it never
hears itself.

With `--mock`, the mock sends no flight state: jarvis simulates the landing gear, which
`v_toggle_landing_system` moves in 1.5 s.

The action ids in `commands.toml` are the mock's placeholders. Replace them with ids
from `list-actions`.

## License

sc-jarvis is released under the [MIT license](LICENSE). Third-party components keep their
own licenses: see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md).

The SDK crates are under the Star Citizen Developer Terms and Licence: free,
non-commercial use only. Every action must be started deliberately by the player
(section 4): here, by a spoken command.
