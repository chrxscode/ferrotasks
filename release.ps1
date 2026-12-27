# Veröffentlicht die Version aus Cargo.toml als GitHub-Release.
# FerroTasks findet sie danach selbst als Update.
#   powershell -ExecutionPolicy Bypass -File .\release.ps1 -NotesFile notizen.md
# Notizen zweisprachig: oben Englisch, dann eine Zeile <!-- deutsch -->, darunter Deutsch.

param([Parameter(Mandatory)][string]$NotesFile)

$ErrorActionPreference = "Stop"
$NotesFile = (Resolve-Path $NotesFile).Path
Set-Location $PSScriptRoot

$version = (Select-String -Path Cargo.toml -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$tag = "v$version"
if (git status --porcelain) { throw "Es gibt nicht committete Aenderungen, bitte erst committen." }
if (git tag -l $tag) { throw "Tag $tag gibt es schon, bitte die Version in Cargo.toml erhoehen." }

# Eigene Einstellungen ersetzen die aus .cargo\config.toml: ohne Zusatzpakete
# lauffaehig und ohne den Pfad des Benutzerordners in der EXE.
$env:RUSTFLAGS = "-C target-feature=+crt-static --remap-path-prefix=$env:USERPROFILE=."
cargo build --release --target-dir target\veroeffentlichen
if ($LASTEXITCODE -ne 0) { throw "Build fehlgeschlagen" }
git push origin HEAD
if ($LASTEXITCODE -ne 0) { throw "git push fehlgeschlagen" }
git tag -a $tag -m "FerroTasks $version"
git push origin $tag
if ($LASTEXITCODE -ne 0) { throw "Tag konnte nicht gepusht werden" }
gh release create $tag "target\veroeffentlichen\release\FerroTasks.exe" --title "FerroTasks $version" --notes-file $NotesFile
if ($LASTEXITCODE -ne 0) { throw "Release konnte nicht erstellt werden" }
