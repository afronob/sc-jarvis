# Downloads libvosk (Windows x64), the small French Vosk model, and Piper with French
# voices (Jarvis's speech) into third_party\.
#   scripts\fetch-deps.ps1                          default voice: fr_FR-tom-medium
#   scripts\fetch-deps.ps1 -Voices tom,siwis,upmc   more voices (male, female, two speakers)
#   scripts\fetch-deps.ps1 -LibOnly                 libvosk only: enough to build (CI, app)
param([string[]]$Voices = @("tom"), [switch]$LibOnly)
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$vosk = "0.3.45"
$model = "vosk-model-small-fr-0.22"
$piper = "2023.11.14-2"
$voicesUrl = "https://huggingface.co/rhasspy/piper-voices/resolve/v1.0.0/fr/fr_FR"

New-Item -ItemType Directory -Force third_party\vosk-lib, third_party\models, third_party\piper-voices | Out-Null
if (-not (Test-Path "third_party\vosk-lib\vosk-win64-$vosk")) {
    $zip = Join-Path $env:TEMP "vosk-lib.zip"
    Invoke-WebRequest "https://github.com/alphacep/vosk-api/releases/download/v$vosk/vosk-win64-$vosk.zip" -OutFile $zip
    Expand-Archive $zip third_party\vosk-lib -Force; Remove-Item $zip
}
if ($LibOnly) { "third_party\vosk-lib ready"; exit 0 }
if (-not (Test-Path "third_party\models\$model")) {
    $zip = Join-Path $env:TEMP "vosk-model.zip"
    Invoke-WebRequest "https://alphacephei.com/vosk/models/$model.zip" -OutFile $zip
    Expand-Archive $zip third_party\models -Force; Remove-Item $zip
}
if (-not (Test-Path "third_party\piper\piper.exe")) {
    $zip = Join-Path $env:TEMP "piper.zip"
    Invoke-WebRequest "https://github.com/rhasspy/piper/releases/download/$piper/piper_windows_amd64.zip" -OutFile $zip
    Expand-Archive $zip third_party -Force; Remove-Item $zip
}
foreach ($v in $Voices) {
    $name = "fr_FR-$v-medium"
    foreach ($ext in ".onnx", ".onnx.json") {
        $out = "third_party\piper-voices\$name$ext"
        if (-not (Test-Path $out)) {
            Invoke-WebRequest "$voicesUrl/$v/medium/$name$ext" -OutFile $out
        }
    }
}
"third_party ready"