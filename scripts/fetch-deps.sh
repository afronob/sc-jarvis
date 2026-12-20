#!/usr/bin/env bash
# Downloads libvosk (Linux x86_64), the small French Vosk model, and Piper with French
# voices (Jarvis's speech) into third_party/.
#   scripts/fetch-deps.sh                  default voice: fr_FR-tom-medium
#   scripts/fetch-deps.sh tom siwis upmc   more voices (male, female, two speakers)
set -euo pipefail
cd "$(dirname "$0")/.."

VOSK=0.3.45
MODEL=vosk-model-small-fr-0.22
PIPER=2023.11.14-2
VOICES_URL=https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR
VOICES=("${@:-tom}")

mkdir -p third_party/vosk-lib third_party/models third_party/piper-voices
if [ ! -d "third_party/vosk-lib/vosk-linux-x86_64-$VOSK" ]; then
  curl -fL -o /tmp/vosk-lib.zip "https://github.com/alphacep/vosk-api/releases/download/v$VOSK/vosk-linux-x86_64-$VOSK.zip"
  unzip -q -o /tmp/vosk-lib.zip -d third_party/vosk-lib && rm /tmp/vosk-lib.zip
fi
if [ ! -d "third_party/models/$MODEL" ]; then
  curl -fL -o /tmp/vosk-model.zip "https://alphacephei.com/vosk/models/$MODEL.zip"
  unzip -q -o /tmp/vosk-model.zip -d third_party/models && rm /tmp/vosk-model.zip
fi
if [ ! -x third_party/piper/piper ]; then
  curl -fL -o /tmp/piper.tar.gz "https://github.com/rhasspy/piper/releases/download/$PIPER/piper_linux_x86_64.tar.gz"
  tar -xzf /tmp/piper.tar.gz -C third_party && rm /tmp/piper.tar.gz
fi
for v in "${VOICES[@]}"; do
  name="fr_FR-$v-medium"
  for ext in .onnx .onnx.json; do
    [ -f "third_party/piper-voices/$name$ext" ] || curl -fL -o "third_party/piper-voices/$name$ext" "$VOICES_URL/$v/medium/$name$ext"
  done
done
echo "third_party ready"