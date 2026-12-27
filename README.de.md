<img src="assets/ferrotasks.png" width="96" alt="FerroTasks-Logo">

# FerroTasks

[English](README.md)

Taskmanager für Windows mit Rückblick, geschrieben in Rust (egui/wgpu).
FerroTasks sagt in einem Satz, was den PC gerade bremst, und zeigt auch, was vor ein paar Minuten los war.

![Prozessor-Ansicht](assets/prozessor.png)

## Download

[FerroTasks.exe herunterladen](https://github.com/chrxscode/ferrotasks/releases/latest) und starten. Eine Installation ist nicht nötig.

Voraussetzung ist Windows 10 oder 11 (x64). Entwickelt und getestet wird unter Windows 11.
Den unscharfen Fensterhintergrund gibt es ab Windows 11 22H2.

Die EXE ist nicht signiert. Windows kann beim ersten Start deshalb nachfragen.

## Funktionen

* **Rückblick:** Die letzten zehn Minuten als Kurve. Ein Klick darauf zeigt, welche Programme in dem Moment wie viel gebraucht haben.
* **Im Hintergrund:** Auf Wunsch läuft FerroTasks nach dem Schließen neben der Uhr weiter und startet mit Windows.
  So reicht der Rückblick auch in die Zeit, in der das Fenster zu war. Beides ist anfangs aus und steht im ⓘ oben rechts.
* **Programme statt Prozesse:** Zusammengehörige Prozesse stehen in einer Zeile und lassen sich aufklappen.
* **Prozessor, Grafik, Speicher, Ein-/Ausgabe und Netzwerk** je Programm. Netzwerk je Programm braucht Adminrechte.
* **Autostart:** Programme, Store-Apps und geplante Aufgaben an- und ausschalten.
  Aufgaben von Windows selbst werden nicht gezeigt.
* **Dienste:** ansehen, starten, beenden, neu starten und die Startart ändern.
  Vorher steht da, welche anderen Dienste betroffen sind.
* **Rechtsklick-Menü:** Beenden, Ordner öffnen, Pfad kopieren, Eigenschaften.
* **Deutsch und Englisch:** FerroTasks richtet sich nach der Sprache von Windows. Umstellen geht über das ⓘ oben rechts.
* **Geschützt:** Wichtige Teile von Windows, Virenschutz und Anti-Cheat werden nur angezeigt und lassen sich nicht beenden.

| Autostart | Dienste |
|---|---|
| ![Autostart](assets/autostart.png) | ![Dienste](assets/dienste.png) |

## Administratorrechte

FerroTasks startet ohne Adminrechte. Braucht eine Aktion sie doch, erscheint unten im Fenster
„Als Administrator neu starten“. Nötig sind sie zum Schalten von Diensten, für Autostart-Einträge,
die für alle Benutzer gelten, und für das Netzwerk je Programm.

## Updates

Beim Start fragt FerroTasks bei GitHub nach einer neuen Version. Gibt es eine, steht unten im Fenster ein Hinweis.
Geladen wird sie erst nach einem Klick auf „Installieren und neu starten“. Vor dem Austausch prüft FerroTasks Größe und SHA-256-Prüfsumme.
Abschalten lässt sich die Suche über das ⓘ oben rechts. Andere Verbindungen ins Internet baut FerroTasks nicht auf.

## Tasten

| Taste | Aktion |
|---|---|
| Strg+F | Suchen |
| Entf | Ausgewähltes Programm beenden (mit Rückfrage) |
| Esc | Suche leeren und zurück zu „jetzt“ |

## Bauen

```powershell
cargo build --release    # target\release\FerroTasks.exe
cargo test
```

Neue Version: Version in `Cargo.toml` erhöhen, committen, dann `.\release.ps1 -NotesFile notizen.md`.

Schwesterprojekt: [FerroFiles](https://github.com/chrxscode/ferrofiles), ein Dateimanager im gleichen Design.
