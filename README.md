# sc-jarvis

Unofficial, independent voice-command tool for Star Citizen. Not affiliated with
Cloud Imperium Games. It uses the game telemetry service of the
[Star Citizen SDK](https://github.com/cig-oss/starcitizen-sdk) (tag `sc-5.0.4`) and
offline French speech recognition with [Vosk](https://alphacephei.com/vosk/).

Say a phrase from `commands.toml`, and the game runs the matching action via
`TriggerGameAction`. The grammar is closed: speech that isn't a command is ignored.

## Prerequisites

- Rust 1.88 or later, and `protoc` (the SDK build runs it).
- Fedora: `sudo dnf install rust cargo protobuf-compiler alsa-lib-devel gcc pkgconf-pkg-config unzip`
- Windows: Visual Studio Build Tools (C++), `rustup`, `protoc` (`winget install Google.Protobuf`).
- Vosk library and French model: `scripts/fetch-deps.sh` (Linux) or
  `scripts\fetch-deps.ps1` (Windows). They go to `third_party/`, which git ignores.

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

The action ids in `commands.toml` are the mock's placeholders. Replace them with ids
from `list-actions`.

## License

The SDK crates are under the Star Citizen Developer Terms and Licence: free,
non-commercial use only. Every action must be started deliberately by the player
(section 4): here, by a spoken command.
