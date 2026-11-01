# Builds a clean, distributable copy of LocalMonoDonate.
# Nothing from this machine's setup is included: no config.json, no %APPDATA% secrets,
# no logs, no user media. A recipient starts with empty fields.
#
#   powershell -File pack.ps1                          # exe + WebView2 bits only (~9 MB)
#   powershell -File pack.ps1 -WithTts                 # + tts-engine from .\tts-engine
#   powershell -File pack.ps1 -WithTts -TtsEngine D:\tts-engine-lite
#   powershell -File pack.ps1 -WithMsi                 # + offline Tailscale installer
#
# Release upload should include both:
#   dist\MONOBANK-lite-<ver>.zip   (first install and Reinstall, TTS engine included)
#   dist\LMD-Update-<ver>.exe      (self-contained updater for manual and automatic updates)
#
# The app downloads the current Tailscale release at install time, so the bundled MSI is
# only for offline machines and is left out by default (~37 MB saved).
#
# The portable tts-engine (venv2, ffmpeg.exe, serve.py, model, tokenizer, voices) is a
# ~550 MB runtime that is not stored in git - pass its folder with -TtsEngine.
param(
  [switch]$WithTts,
  [switch]$WithMsi,
  [string]$TtsEngine = (Join-Path $PSScriptRoot 'tts-engine')
)
$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$dist = Join-Path $root 'dist'
$ver = (Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $ver) { throw 'version not found in Cargo.toml' }
$app = Join-Path $dist 'LocalMonoDonate'
Remove-Item $dist -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $app | Out-Null

Push-Location $root
& cargo build --release
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
Pop-Location

Copy-Item (Join-Path $root 'target\release\LocalMonoDonate.exe') $app
Copy-Item (Join-Path $root 'WebView2Loader.dll') $app
$boot = Join-Path $root 'MicrosoftEdgeWebview2Setup.exe'
if (Test-Path $boot) { Copy-Item $boot $app }
$ts = Join-Path $root 'tailscale-setup.msi'
if ($WithMsi -and (Test-Path $ts)) { Copy-Item $ts $app }
if ($WithTts) {
  if (-not (Test-Path (Join-Path $TtsEngine 'serve.py'))) {
    throw "tts-engine not found at '$TtsEngine' (pass -TtsEngine <folder>)"
  }
  $dst = Join-Path $app 'tts-engine'
  New-Item -ItemType Directory -Force $dst | Out-Null
  Copy-Item (Join-Path $TtsEngine 'venv2') $dst -Recurse
  Copy-Item (Join-Path $TtsEngine 'ffmpeg.exe') $dst
  Copy-Item (Join-Path $TtsEngine 'serve.py') $dst
  Copy-Item (Join-Path $TtsEngine 'styletts_istftnet_fp16.onnx') $dst
  Copy-Item (Join-Path $TtsEngine 'tokenizer.py') $dst
  Copy-Item (Join-Path $TtsEngine 'vocab.json') $dst
  New-Item -ItemType Directory -Force (Join-Path $dst 'space') | Out-Null
  Copy-Item (Join-Path $TtsEngine 'space\voices') (Join-Path $dst 'space') -Recurse
}

# reference template only - deliberately empty, the app never reads it
@'
{
  "nickname": "",
  "overlayname": "overlay",
  "jars": [],
  "token": "",
  "features": { "donate": true, "stats": true, "overlay": true, "bits": true, "bitsOverlay": true, "youtube": true, "timer": true, "auction": true, "qr": true },
  "widgetJar": "",
  "qrAlign": "bottom",
  "qrSize": 100,
  "autoUpdate": true,
  "startWithWindows": false,
  "closeToTray": true,
  "streamelements": { "enabled": false, "donations": true, "soundAlerts": true, "accountId": "" }
}
'@ | Set-Content (Join-Path $app 'config.example.json') -Encoding UTF8

Copy-Item (Join-Path $root 'README.md') (Join-Path $app 'README.md')

# Self-contained updater: the app files (without the big tts-engine) are zipped
# and appended to LMDUpdate.exe. Doubling the file is idle; one click applies it.
$upd = Join-Path $root 'build\update-payload'
Remove-Item $upd -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory -Force $upd | Out-Null
Get-ChildItem $app -Force | Where-Object { $_.Name -ne 'tts-engine' } | ForEach-Object {
  Copy-Item $_.FullName -Destination $upd -Recurse -Force
}
$ver | Set-Content (Join-Path $upd 'update-version.txt') -Encoding ASCII
Get-ChildItem $upd -Recurse -File | ForEach-Object { $_.LastWriteTime = Get-Date }
$payload = Join-Path $env:TEMP "LMD-update-payload-$ver.zip"
Remove-Item $payload -Force -ErrorAction SilentlyContinue
Compress-Archive -Path (Join-Path $upd '*') -DestinationPath $payload -CompressionLevel Optimal -Force
$updater = Join-Path $root 'target\release\LMDUpdate.exe'
if (-not (Test-Path $updater)) { throw 'LMDUpdate.exe was not built' }
$out = Join-Path $dist "LMD-Update-$ver.exe"
$exeBytes = [System.IO.File]::ReadAllBytes($updater)
$zipBytes = [System.IO.File]::ReadAllBytes($payload)
$footer = [BitConverter]::GetBytes([int64]$zipBytes.Length) + [System.Text.Encoding]::ASCII.GetBytes('LMDZ')
$stream = [System.IO.File]::Create($out)
$stream.Write($exeBytes, 0, $exeBytes.Length)
$stream.Write($zipBytes, 0, $zipBytes.Length)
$stream.Write($footer, 0, $footer.Length)
$stream.Dispose()
Remove-Item $upd -Recurse -Force -ErrorAction SilentlyContinue
Remove-Item $payload -Force -ErrorAction SilentlyContinue

# zip can not store pre-1980 timestamps (WebView2Loader.dll ships with one)
Get-ChildItem $app -Recurse -File | ForEach-Object { $_.LastWriteTime = Get-Date }
$zip = Join-Path $dist ($(if ($WithTts) { "MONOBANK-lite-$ver.zip" } else { "LocalMonoDonate-$ver.zip" }))
Push-Location $dist
Remove-Item $zip -Force -ErrorAction SilentlyContinue
$seven = Get-Command 7z.exe -ErrorAction SilentlyContinue
if ($seven) {
  & $seven.Source a -tzip -mx=5 $zip 'LocalMonoDonate'
  if ($LASTEXITCODE -ne 0) { throw 'zip failed' }
} else {
  Compress-Archive -Path 'LocalMonoDonate' -DestinationPath $zip -CompressionLevel Optimal -Force -ErrorAction Stop
}
Pop-Location
"zip: $zip"
Get-ChildItem $app | Select-Object Name, @{n='MB';e={[math]::Round($_.Length/1MB,2)}}
