# Third-party components

SC Jarvis is released under the MIT license (see `LICENSE`). It is an unofficial fan
project, not affiliated with or endorsed by Cloud Imperium Games. Star Citizen® is a
trademark of Cloud Imperium Rights LLC.

## Shipped with the app

| Component | License | Source |
|---|---|---|
| Vosk API library (`libvosk.dll`) 0.3.45 | Apache-2.0 | https://github.com/alphacep/vosk-api |
| MinGW runtime DLLs bundled with libvosk (`libgcc_s_seh-1.dll`, `libstdc++-6.dll`, `libwinpthread-1.dll`) | GPL-3.0 with GCC Runtime Library Exception; winpthreads: MIT/BSD | https://www.mingw-w64.org |
| Star Citizen SDK telemetry crates (`sc-telemetry-*`, tag sc-5.0.4) | Star Citizen Developer Terms and Licence: free, non-commercial use only | https://github.com/cig-oss/starcitizen-sdk |
| Rust crates (tokio, axum, serde, cpal, vosk, toml, tauri, …) | MIT and/or Apache-2.0 (see `Cargo.lock`) | https://crates.io |

## Downloaded on demand (Réglages > Composants vocaux)

These are not part of the installer. The app downloads them from their official sources
when you ask for them; each stays under its own license.

| Component | License | Source |
|---|---|---|
| Vosk model `vosk-model-small-fr-0.22` | Apache-2.0 | https://alphacephei.com/vosk/models |
| Vosk model `vosk-model-small-en-us-0.15` (English) | Apache-2.0 | https://alphacephei.com/vosk/models |
| Piper 2023.11.14-2 (Windows build) | MIT | https://github.com/rhasspy/piper |
| espeak-ng (inside the Piper build) | GPL-3.0 | https://github.com/espeak-ng/espeak-ng |
| Piper voice `fr_FR-siwis-medium` | CC-BY-4.0 (dataset) | https://huggingface.co/rhasspy/piper-voices |
| Piper voice `fr_FR-tom-medium` | AGPL-3.0 (dataset) | https://huggingface.co/rhasspy/piper-voices |
| Piper voice `fr_FR-upmc-medium` | CC-BY-SA-4.0 (dataset) | https://huggingface.co/rhasspy/piper-voices |
| Piper voice `en_GB-northern_english_male-medium` | CC-BY-SA-4.0 (dataset) | https://huggingface.co/rhasspy/piper-voices |
| Piper voice `en_GB-cori-medium` | Public domain (LibriVox dataset) | https://huggingface.co/rhasspy/piper-voices |
