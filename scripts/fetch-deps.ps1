# Downloads libvosk (Windows x64) and the small French Vosk model into third_party\.
$ErrorActionPreference = "Stop"
Set-Location (Join-Path $PSScriptRoot "..")

$vosk = "0.3.45"
$model = "vosk-model-small-fr-0.22"

New-Item -ItemType Directory -Force third_party\vosk-lib, third_party\models | Out-Null
if (-not (Test-Path "third_party\vosk-lib\vosk-win64-$vosk")) {
    $zip = Join-Path $env:TEMP "vosk-lib.zip"
    Invoke-WebRequest "https://github.com/alphacep/vosk-api/releases/download/v$vosk/vosk-win64-$vosk.zip" -OutFile $zip
    Expand-Archive $zip third_party\vosk-lib -Force; Remove-Item $zip
}
if (-not (Test-Path "third_party\models\$model")) {
    $zip = Join-Path $env:TEMP "vosk-model.zip"
    Invoke-WebRequest "https://alphacephei.com/vosk/models/$model.zip" -OutFile $zip
    Expand-Archive $zip third_party\models -Force; Remove-Item $zip
}
"third_party ready"
