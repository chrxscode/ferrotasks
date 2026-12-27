<img src="assets/ferrotasks.png" width="96" alt="FerroTasks logo">

# FerroTasks

[Deutsch](README.de.md)

A task manager for Windows that looks back, written in Rust (egui/wgpu).
FerroTasks tells you in one sentence what is slowing down your PC, and shows what was going on a few minutes ago.

![CPU view](assets/cpu.png)

## Download

[Download FerroTasks.exe](https://github.com/chrxscode/ferrotasks/releases/latest) and run it. No installation needed.

Requires Windows 10 or 11 (x64). Developed and tested on Windows 11.
The blurred window background needs Windows 11 22H2 or later.

The EXE is not signed, so Windows may ask for confirmation the first time you run it.

## Features

* **Look back:** The last ten minutes as a curve. Click it to see which programs used how much at that moment.
* **In the background:** If you like, FerroTasks keeps running next to the clock when you close it and starts with Windows.
  That way the history also covers the time the window was closed. Both are off at first and can be found under ⓘ at the top right.
* **Programs, not processes:** Processes that belong together share one row, which you can expand.
* **CPU, GPU, memory, disk and I/O, and network** per program. Network per program needs administrator rights.
* **Startup:** Turn programs, Store apps and scheduled tasks on and off. Windows' own tasks are not shown.
* **Services:** View, start, stop and restart them, and change their startup type.
  FerroTasks tells you beforehand which other services are affected.
* **Right-click menu:** End task, open folder, copy path, properties.
* **English and German:** FerroTasks follows the Windows language. Change it with the ⓘ at the top right.
* **Protected:** Essential parts of Windows, antivirus and anti-cheat software can only be viewed, not ended.

| Startup | Services |
|---|---|
| ![Startup](assets/startup.png) | ![Services](assets/services.png) |

## Administrator rights

FerroTasks starts without administrator rights. If an action needs them, “Restart as administrator” appears at the
bottom of the window. They are needed to control services, to change startup entries that apply to all users,
and to show network use per program.

## Updates

When it starts, FerroTasks asks GitHub whether there is a new version. If there is, a note appears at the bottom of the window.
It is only downloaded after you click “Install and restart”. FerroTasks checks its size and SHA-256 checksum before replacing itself.
You can turn the check off with the ⓘ at the top right. FerroTasks makes no other connections to the internet.

## Keys

| Key | Action |
|---|---|
| Ctrl+F | Search |
| Del | End the selected program (asks first) |
| Esc | Clear the search and go back to “now” |

## Building

```powershell
cargo build --release    # target\release\FerroTasks.exe
cargo test
```

Sister project: [FerroFiles](https://github.com/chrxscode/ferrofiles), a file manager with the same design.
