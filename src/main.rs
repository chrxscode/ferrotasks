#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[macro_use]
mod lang;
mod app;
mod autostart;
mod autostart_more;
mod autostart_ui;
mod elevate;
mod glass;
mod gpu;
mod icons;
mod monitor;
mod net;
mod notes;
#[cfg(debug_assertions)]
mod script;
mod services;
mod services_ui;
mod sys;
mod tray;
mod update;
mod update_ui;

use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::{egui, wgpu};
use std::sync::Arc;

fn main() {
    std::panic::set_hook(Box::new(|i| {
        net::stop();
        let text = tf!("Programmfehler: {i}", "Program error: {i}");
        let file = std::env::temp_dir().join("FerroTasks.log");
        let _ = std::fs::write(&file, &text);
        message(&format!("{text}\n\nLog: {}", file.display()));
    }));
    lang::from_windows();
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Neustart als Administrator: warten, bis das alte Fenster zu ist.
    if let Some(pid) = args.iter().find_map(|a| a.strip_prefix("--wait-pid=")?.parse().ok()) {
        sys::wait_for(pid, 15_000);
    }
    let updated = update::on_startup(&args);
    // Ein Neustart wartet oben auf das alte Fenster, sonst reicht eines.
    #[cfg(debug_assertions)]
    let single = !script::active();
    #[cfg(not(debug_assertions))]
    let single = true;
    if single && tray::running(!args.iter().any(|a| a == tray::ARG)) {
        return;
    }
    let fallback = args.iter().any(|a| a == "--fallback-renderer");
    let Err(e) = run(fallback, updated) else { return };
    // Eine zweite Ereignisschleife im selben Prozess geht nicht, daher neu starten.
    if !fallback {
        if let Ok(exe) = std::env::current_exe() {
            if std::process::Command::new(exe).args(args).arg("--fallback-renderer").spawn().is_ok() {
                return;
            }
        }
    }
    message(&tf!("FerroTasks konnte die Oberfläche nicht starten.\n\n{e}", "FerroTasks could not start its window.\n\n{e}"));
}

fn run(fallback: bool, updated: bool) -> eframe::Result {
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = if fallback { wgpu::Backends::all() } else { wgpu::Backends::DX12 };
    // Nur so kann DirectX 12 durchsichtige Fenster zeichnen.
    setup.instance_descriptor.backend_options.dx12.presentation_system = wgpu::Dx12SwapchainKind::DxgiFromVisual;
    setup.power_preference = wgpu::PowerPreference::LowPower;
    // Kleine Speicherblöcke: spart gegenüber der Voreinstellung fast 200 MB.
    let base = setup.device_descriptor.clone();
    setup.device_descriptor = Arc::new(move |a| wgpu::DeviceDescriptor { memory_hints: wgpu::MemoryHints::MemoryUsage, ..base(a) });

    #[cfg(debug_assertions)]
    let focus = !script::active();
    #[cfg(not(debug_assertions))]
    let focus = true;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("FerroTasks")
            .with_icon(Arc::new(logo()))
            .with_inner_size([860.0, 680.0])
            .with_min_inner_size([720.0, 460.0])
            .with_active(focus)
            .with_transparent(true)
            .with_decorations(false),
        wgpu_options: WgpuConfiguration { wgpu_setup: WgpuSetup::CreateNew(setup), ..Default::default() },
        persist_window: focus,
        ..Default::default()
    };
    eframe::run_native("FerroTasks", options, Box::new(|cc| Ok(Box::new(app::TasksApp::new(cc, updated)))))
}

/// Fenstersymbol: orange Pulslinie auf dunklem Grund
fn logo() -> egui::IconData {
    const N: usize = 64;
    let line = [(6.0, 35.0), (19.0, 35.0), (27.0, 12.0), (37.0, 53.0), (45.0, 35.0), (58.0, 35.0f32)];
    let mut rgba = Vec::with_capacity(N * N * 4);
    for y in 0..N {
        for x in 0..N {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = line.windows(2).map(|w| {
                let ((ax, ay), (bx, by)) = (w[0], w[1]);
                let t = (((px - ax) * (bx - ax) + (py - ay) * (by - ay)) / ((bx - ax).powi(2) + (by - ay).powi(2))).clamp(0.0, 1.0);
                (px - ax - t * (bx - ax)).hypot(py - ay - t * (by - ay))
            }).fold(f32::MAX, f32::min);
            let k = (3.6 - d).clamp(0.0, 1.0);
            let q = |v: f32| (v - 32.0).abs() - 18.0;
            let edge = (14.5 - q(px).max(0.0).hypot(q(py).max(0.0))).clamp(0.0, 1.0);
            let mix = |a: f32, b: f32| (a + (b - a) * k) as u8;
            rgba.extend([mix(24.0, 255.0), mix(24.0, 147.0), mix(28.0, 80.0), (edge * 255.0) as u8]);
        }
    }
    egui::IconData { rgba, width: N as u32, height: N as u32 }
}

fn message(text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MessageBoxW};
    use windows::core::{HSTRING, w};
    unsafe {
        MessageBoxW(None, &HSTRING::from(text), w!("FerroTasks"), MB_ICONERROR);
    }
}
