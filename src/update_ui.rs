//! Fenster „Über FerroTasks“ mit der Suche nach Updates.

use std::sync::atomic::Ordering;

use eframe::egui::{self, Align, Color32, Layout, RichText};

use crate::app::MUTED;
use crate::autostart;
use crate::glass::{self, ACCENT, Icon};
use crate::monitor::bytes;
use crate::update::{self, State, Updater};

pub struct Updates {
    updater: Updater,
    /// Ist das Fenster gerade offen?
    pub open: bool,
    /// Beim Start suchen
    auto: bool,
    /// Diese Version nicht mehr anbieten
    skipped: String,
    restarting: bool,
}

impl Updates {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let get = |k| cc.storage.and_then(|s| s.get_string(k));
        let u = Updates {
            updater: Updater::default(),
            open: false,
            auto: get("updates").is_none_or(|v| v != "aus"),
            skipped: get("updates_ohne").unwrap_or_default(),
            restarting: false,
        };
        // Drehbücher fragen nur einen Testserver.
        #[cfg(debug_assertions)]
        let quiet = crate::script::active() && std::env::var_os("FERROTASKS_UPDATE_URL").is_none();
        #[cfg(not(debug_assertions))]
        let quiet = false;
        if u.auto && !quiet {
            u.updater.check(&cc.egui_ctx);
        }
        u
    }

    pub fn save(&self, s: &mut dyn eframe::Storage) {
        s.set_string("updates", if self.auto { "an" } else { "aus" }.into());
        s.set_string("updates_ohne", self.skipped.clone());
    }

    /// Neue Version, auf die unten im Fenster hingewiesen wird
    pub fn news(&self) -> Option<String> {
        match self.updater.state() {
            State::Available(r) if r.version != self.skipped => Some(r.version),
            _ => None,
        }
    }

    /// Zeichnet das Fenster; gibt einen Hinweis für die Fußzeile zurück.
    pub fn show(&mut self, ctx: &egui::Context) -> Option<String> {
        let state = self.updater.state();
        if let State::Installed(v) = &state {
            if !self.restarting {
                self.restarting = true;
                self.open = false;
                // Der neue Prozess wartet, bis dieser beendet ist.
                if update::restart() {
                    crate::tray::quit(ctx);
                } else {
                    return Some(tf!("Version {v} ist installiert, bitte FerroTasks neu starten", "Version {v} is installed, please restart FerroTasks"));
                }
            }
            return None;
        }
        if !self.open {
            return None;
        }
        let loading = matches!(state, State::Downloading(_));
        let frame = egui::Frame::window(&ctx.global_style()).inner_margin(20);
        let mut failed = None;
        let m = egui::Modal::new(egui::Id::unique("update")).frame(frame).show(ctx, |ui| {
            ui.set_width(420.0);
            ui.label(RichText::new(format!("FerroTasks {}", update::current_version())).size(16.0).color(Color32::WHITE));
            match &state {
                State::Available(r) | State::Downloading(r) => {
                    ui.label(RichText::new(tf!("Version {} ist da", "Version {} is available", r.version)).color(ACCENT));
                    if !r.notes.is_empty() {
                        ui.add_space(6.0);
                        egui::ScrollArea::vertical().max_height(200.0).show(ui, |ui| crate::notes::show(ui, crate::notes::for_language(&r.notes, crate::lang::english())));
                    }
                }
                State::Checking => drop(ui.label(RichText::new(t!("Sucht nach Updates …", "Checking for updates …")).color(MUTED))),
                State::UpToDate => drop(ui.label(RichText::new(t!("Das ist die neueste Version.", "You have the latest version.")).color(MUTED))),
                State::Failed(e) => drop(ui.label(RichText::new(e).color(ACCENT))),
                _ => drop(ui.label(RichText::new(t!("Taskmanager mit Rückblick", "The task manager that looks back")).color(MUTED))),
            }
            ui.add_space(8.0);
            if loading {
                let (done, total) = (self.updater.done.load(Ordering::Relaxed), self.updater.total.load(Ordering::Relaxed).max(1));
                ui.add(egui::ProgressBar::new(done as f32 / total as f32).fill(ACCENT.gamma_multiply(0.6)).text(tf!("{} von {}", "{} of {}", bytes(done), bytes(total))));
                return;
            }
            ui.spacing_mut().interact_size.y = 30.0;
            if glass::item(ui, if self.auto { Icon::Check } else { Icon::Empty }, t!("Beim Start nach Updates suchen", "Check for updates when FerroTasks starts"), self.auto, true).clicked() {
                self.auto = !self.auto;
            }
            let on = crate::tray::on();
            if glass::item(ui, if on { Icon::Check } else { Icon::Empty }, t!("Nach dem Schließen neben der Uhr weiterlaufen", "Keep running next to the clock when closed"), on, true)
                .on_hover_text(t!("Der Rückblick läuft weiter. Ganz beenden geht mit einem Rechtsklick auf das Symbol.", "The history keeps recording. To quit, right-click the icon."))
                .clicked()
            {
                crate::tray::set(!on);
            }
            let start = autostart::own();
            if glass::item(ui, if start { Icon::Check } else { Icon::Empty }, t!("Mit Windows starten, ohne Fenster", "Start with Windows, without a window"), start, true).clicked() {
                if let Err(e) = autostart::set_own(!start) {
                    failed = Some(e);
                } else if !start && !on {
                    crate::tray::set(true);
                }
            }
            if glass::item(ui, Icon::Folder, t!("Projektseite auf GitHub", "Project page on GitHub"), false, true).clicked() {
                crate::sys::open_page(&format!("https://github.com/{}", update::REPO));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.0;
                for (name, english) in [("Deutsch", false), ("English", true)] {
                    let on = crate::lang::english() == english;
                    if glass::item(ui, if on { Icon::Check } else { Icon::Empty }, name, on, true).clicked() {
                        crate::lang::choose(english);
                    }
                }
            });
            ui.add_space(6.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let State::Available(r) = &state {
                    if ui.button(RichText::new(t!("Installieren und neu starten", "Install and restart")).color(ACCENT)).on_hover_text(tf!("Lädt {} von GitHub", "Downloads {} from GitHub", bytes(r.asset_size))).clicked() {
                        self.updater.install(ctx, r.clone());
                    }
                    if ui.button(t!("Überspringen", "Skip")).on_hover_text(t!("Diese Version nicht mehr anbieten", "Don’t offer this version again")).clicked() {
                        self.skipped = r.version.clone();
                        self.open = false;
                    }
                    if ui.button(t!("Später", "Later")).clicked() {
                        self.open = false;
                    }
                    return;
                }
                if ui.button(t!("Schließen", "Close")).clicked() {
                    self.open = false;
                }
                if matches!(state, State::Failed(_)) && ui.button(t!("Download-Seite öffnen", "Open download page")).clicked() {
                    crate::sys::open_page(&update::releases_page());
                }
                if ui.add_enabled(!self.updater.busy(), egui::Button::new(RichText::new(t!("Nach Updates suchen", "Check for updates")).color(ACCENT))).clicked() {
                    self.updater.check(ctx);
                }
            });
        });
        // Während des Downloads nicht wegklicken.
        if m.should_close() && !loading {
            self.open = false;
        }
        failed
    }
}
