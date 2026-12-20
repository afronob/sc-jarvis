#!/usr/bin/env bash
# Downloads libvosk (Linux x86_64) and the small French Vosk model into third_party/.
set -euo pipefail
cd "$(dirname "$0")/.."

VOSK=0.3.45
MODEL=vosk-model-small-fr-0.22

mkdir -p third_party/vosk-lib third_party/models
if [ ! -d "third_party/vosk-lib/vosk-linux-x86_64-$VOSK" ]; then
  curl -fL -o /tmp/vosk-lib.zip "https://github.com/alphacep/vosk-api/releases/download/v$VOSK/vosk-linux-x86_64-$VOSK.zip"
  unzip -q -o /tmp/vosk-lib.zip -d third_party/vosk-lib && rm /tmp/vosk-lib.zip
fi
if [ ! -d "third_party/models/$MODEL" ]; then
  curl -fL -o /tmp/vosk-model.zip "https://alphacephei.com/vosk/models/$MODEL.zip"
  unzip -q -o /tmp/vosk-model.zip -d third_party/models && rm /tmp/vosk-model.zip
fi
echo "third_party ready"
