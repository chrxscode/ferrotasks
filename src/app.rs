//! Fenster von FerroTasks.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align, Align2, Color32, FontId, Key, Layout, Panel, Rect, ResizeDirection, RichText, Sense, Shape, Stroke, ViewportCommand, pos2, vec2};

use crate::glass::{self, ACCENT, Icon, white};
use crate::monitor::{self, KEEP, Lock, Metric, Proc, Shared, State, bytes, dec};
use crate::sys::{self, KillError};

pub(crate) const MUTED: Color32 = Color32::from_rgb(0xA9, 0xA9, 0xAE);
pub(crate) const ROW: f32 = 32.0;
/// Breite der Spalten CPU, Grafik, Speicher, Ein-/Ausgabe, Netzwerk
const COLS: [f32; 5] = [70.0, 74.0, 86.0, 98.0, 88.0];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sort {
    Name,
    Cpu,
    Gpu,
    Mem,
    Io,
    Net,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Sel {
    App(u32),
    Proc(u32, u32, i64),
}

impl Sel {
    fn app(self) -> u32 {
        match self {
            Sel::App(a) | Sel::Proc(a, ..) => a,
        }
    }
}

/// Eine sichtbare Zeile: Programm oder einzelner Prozess
#[derive(Clone)]
struct Line {
    sel: Sel,
    label: String,
    count: u16,
    lock: Option<Lock>,
    cpu: f32,
    gpu: f32,
    mem: u64,
    io: f32,
    net: f32,
}

struct Confirm {
    text: String,
    procs: Vec<Proc>,
}

pub struct TasksApp {
    shared: Shared,
    hwnd: Option<windows::Win32::Foundation::HWND>,
    blur: bool,
    clear: (egui::Vec2, u8),
    about: Metric,
    pub(crate) startup: Option<crate::autostart_ui::Startup>,
    pub(crate) services: Option<crate::services_ui::View>,
    /// Offenes Rechtsklick-Menü. Es gilt der Auswahl, nicht der Zeile unter der
    /// Maus, denn die Zeilen können inzwischen getauscht haben.
    pub(crate) menu: Option<egui::Pos2>,
    sort: Sort,
    desc: bool,
    /// Betrachteter Zeitpunkt, `None` = jetzt
    at: Option<Instant>,
    sel: Option<Sel>,
    open: HashSet<u32>,
    pub(crate) filter: String,
    /// Reihenfolge bleibt stehen, solange die Maus über der Liste ist.
    order: Vec<u32>,
    hover_list: bool,
    icons: HashMap<PathBuf, Option<egui::TextureHandle>>,
    confirm: Option<Confirm>,
    message: Option<(String, bool, Instant)>,
    pub(crate) update: crate::update_ui::Updates,
    pub(crate) admin: bool,
    /// FerroFiles.exe im selben Ordner
    neighbour: Option<PathBuf>,
    #[cfg(debug_assertions)]
    script: crate::script::Script,
}

impl TasksApp {
    pub fn new(cc: &eframe::CreationContext<'_>, updated: bool) -> Self {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        style(&cc.egui_ctx);
        if let Some(s) = cc.storage {
            crate::lang::load(s);
            crate::tray::load(s);
        }
        cc.egui_ctx.send_viewport_cmd(ViewportCommand::SetTheme(egui::SystemTheme::Dark));
        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => Some(windows::Win32::Foundation::HWND(h.hwnd.get() as *mut _)),
            _ => None,
        };
        let ctx = cc.egui_ctx.clone();
        let shared = monitor::start(move || {
            // Ohne Fenster gibt es nichts zu zeichnen.
            if !crate::tray::hidden() {
                ctx.request_repaint();
            }
        });
        if let Some(h) = hwnd {
            crate::tray::start(h, cc.egui_ctx.clone(), shared.clone(), std::env::args().any(|a| a == crate::tray::ARG));
        }
        TasksApp {
            shared,
            blur: hwnd.is_some_and(glass::enable_blur),
            hwnd,
            clear: Default::default(),
            about: Metric::Cpu,
            startup: std::env::args().any(|a| a == "--autostart").then(crate::autostart_ui::Startup::open),
            services: std::env::args().any(|a| a == "--dienste").then(|| crate::services_ui::View::open(&cc.egui_ctx)),
            sort: Sort::Cpu,
            desc: true,
            at: None,
            sel: None,
            menu: None,
            open: HashSet::new(),
            filter: String::new(),
            order: Vec::new(),
            hover_list: false,
            icons: HashMap::new(),
            confirm: None,
            message: updated.then(|| (tf!("FerroTasks ist jetzt auf Version {}", "FerroTasks is now on version {}", crate::update::current_version()), false, Instant::now())),
            update: crate::update_ui::Updates::new(cc),
            admin: crate::elevate::is_admin(),
            neighbour: std::env::current_exe().ok().map(|p| p.with_file_name("FerroFiles.exe")).filter(|p| p.is_file()),
            #[cfg(debug_assertions)]
            script: crate::script::Script::from_args(),
        }
    }

    pub(crate) fn say(&mut self, text: impl Into<String>, denied: bool) {
        self.message = Some((text.into(), denied, Instant::now()));
    }

    fn background(&mut self, ui: &egui::Ui) {
        let rect = ui.ctx().content_rect();
        if self.clear.0 != rect.size() {
            self.clear = (rect.size(), 5);
        }
        if let Some(w) = self.hwnd.filter(|_| self.clear.1 > 0) {
            self.clear.1 -= 1;
            glass::clear_backing(w);
            ui.ctx().request_repaint();
        }
        glass::background(&ui.ctx().layer_painter(egui::LayerId::background()), rect, if self.blur { 0.74 } else { 1.0 });
    }

    /// Zeigt gerade Programme, nicht Autostart oder Dienste.
    fn processes(&self) -> bool {
        self.startup.is_none() && self.services.is_none()
    }

    fn titlebar(&mut self, ui: &mut egui::Ui) {
        let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
        Panel::top("title").show_separator_line(false).frame(egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 6, top: 6, bottom: 2 })).show(ui, |ui| {
            let bar = Rect::from_min_size(ui.max_rect().min - vec2(12.0, 6.0), vec2(ui.max_rect().width() + 18.0, 40.0));
            let drag = ui.interact(bar, egui::Id::unique("drag"), Sense::click_and_drag());
            if drag.double_clicked() {
                ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
            } else if drag.drag_started_by(egui::PointerButton::Primary) {
                ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
            }
            ui.spacing_mut().interact_size.y = 32.0;
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(egui::Vec2::splat(20.0), Sense::hover());
                glass::paint_icon(ui.painter(), r, Icon::Pulse, ACCENT);
                // In schmalen Fenstern brauchen die Ansichten den Platz.
                if ui.ctx().content_rect().width() > 840.0 {
                    ui.label(RichText::new("FerroTasks").size(14.5).color(Color32::WHITE));
                    ui.add_space(4.0);
                }
                ui.spacing_mut().item_spacing.x = 2.0;
                for (icon, name, about, sort) in [
                    (Icon::Cpu, t!("Prozessor", "CPU"), Metric::Cpu, Sort::Cpu),
                    (Icon::Gpu, t!("Grafik", "GPU"), Metric::Gpu, Sort::Gpu),
                    (Icon::Memory, t!("Speicher", "Memory"), Metric::Mem, Sort::Mem),
                ] {
                    if glass::item(ui, icon, name, self.processes() && self.about == about, true).clicked() {
                        if !self.processes() {
                            self.filter.clear();
                        }
                        (self.startup, self.services) = (None, None);
                        self.about = about;
                        (self.sort, self.desc) = (sort, true);
                        self.order.clear();
                    }
                }
                // Erneutes Klicken liest neu ein.
                if glass::item(ui, Icon::Power, t!("Autostart", "Startup"), self.startup.is_some(), true).clicked() {
                    self.startup = Some(crate::autostart_ui::Startup::open());
                    self.services = None;
                    self.filter.clear();
                }
                if glass::item(ui, Icon::Services, t!("Dienste", "Services"), self.services.is_some(), true).clicked() && self.services.is_none() {
                    self.services = Some(crate::services_ui::View::open(ui.ctx()));
                    self.startup = None;
                    self.filter.clear();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if glass::icon_button(ui, Icon::Close, t!("Schließen", "Close"), true, false).clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Close);
                    }
                    let (icon, name) = if maximized { (Icon::Restore, t!("Verkleinern", "Restore")) } else { (Icon::Square, t!("Maximieren", "Maximize")) };
                    if glass::icon_button(ui, icon, name, true, false).clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Maximized(!maximized));
                    }
                    if glass::icon_button(ui, Icon::Minus, t!("Minimieren", "Minimize"), true, false).clicked() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true));
                    }
                    if glass::icon_button(ui, Icon::Info, t!("Über FerroTasks und Updates", "About FerroTasks and updates"), true, false).clicked() {
                        self.update.open = true;
                    }
                    if self.admin {
                        ui.label(RichText::new("Admin").size(11.5).color(MUTED)).on_hover_text(t!("FerroTasks läuft mit Administratorrechten", "FerroTasks is running as administrator"));
                    }
                });
            });
        });
    }

    fn verdict(&self, ui: &mut egui::Ui, s: &State) {
        ui.add_space(8.0);
        let v = s.point(self.at).map(|p| monitor::verdict(p, &s.apps, s.mem_total, self.at.is_none(), self.about));
        let (who, text, detail) = v.map_or((None, t!("Erste Messung läuft …", "Taking the first reading …").into(), " ".into()), |v| (v.who, v.text, v.detail));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            if let Some(w) = who {
                ui.label(RichText::new(w).size(19.0).color(ACCENT));
            }
            ui.label(RichText::new(text).size(19.0).color(Color32::WHITE));
        });
        ui.label(RichText::new(detail).color(MUTED));
    }

    /// Kurve der letzten zehn Minuten; Klicken und Ziehen wählt den Zeitpunkt.
    fn graph(&mut self, ui: &mut egui::Ui, s: &State) {
        let now = Instant::now();
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 96.0), Sense::click_and_drag());
        let r = r.on_hover_cursor(egui::CursorIcon::ResizeHorizontal);
        let ago = |t: Instant| (now - t).as_secs_f32() / KEEP.as_secs_f32();
        let x = |t: Instant| rect.right() - rect.width() * ago(t).clamp(0.0, 1.0);
        let base = rect.bottom() - 2.0;
        let y = |v: f32| base - v.clamp(0.0, 1.0) * (rect.height() - 8.0);
        let p = ui.painter_at(rect.expand(6.0));
        p.line_segment([pos2(rect.left(), base), pos2(rect.right(), base)], Stroke::new(1.0, white(20)));
        let value = |h: &monitor::Point| match self.about {
            Metric::Cpu => h.cpu / 100.0,
            Metric::Gpu => h.gpu.unwrap_or(0.0) / 100.0,
            Metric::Mem => h.mem as f32 / s.mem_total.max(1) as f32,
        };
        let mut pts: Vec<egui::Pos2> = s.history.iter().map(|h| pos2(x(h.at), y(value(h)))).collect();
        if let Some(l) = pts.last().copied() {
            pts.push(pos2(rect.right(), l.y));
        }
        let mut mesh = egui::Mesh::default();
        for (i, q) in pts.iter().enumerate() {
            mesh.colored_vertex(*q, ACCENT.gamma_multiply(0.26));
            mesh.colored_vertex(pos2(q.x, base), ACCENT.gamma_multiply(0.05));
            if i > 0 {
                let b = i as u32 * 2;
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b - 1, b, b + 1);
            }
        }
        p.add(Shape::mesh(mesh));
        p.add(Shape::line(pts, Stroke::new(1.6, ACCENT)));

        // Zeitpunkt wählen; ganz rechts heißt wieder „jetzt“.
        let step = Duration::from_secs(2);
        if let Some(m) = r.interact_pointer_pos().filter(|_| r.is_pointer_button_down_on() || r.clicked()) {
            r.request_focus();
            let back = ((rect.right() - m.x) / rect.width()).clamp(0.0, 1.0) * KEEP.as_secs_f32();
            let oldest = s.history.front().map_or(now, |h| h.at);
            self.at = (back > 4.0).then(|| (now - Duration::from_secs_f32(back)).max(oldest));
        }
        if r.has_focus() {
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, egui::EventFilter { horizontal_arrows: true, ..Default::default() }));
            let (l, ri) = ui.input(|i| (i.num_presses(Key::ArrowLeft) as u32, i.num_presses(Key::ArrowRight) as u32));
            if l > 0 {
                let oldest = s.history.front().map_or(now, |h| h.at);
                self.at = Some((self.at.unwrap_or(now) - step * l).max(oldest));
            }
            if ri > 0 {
                self.at = self.at.map(|t| t + step * ri).filter(|t| *t + step < now);
            }
        }
        // Aus dem Verlauf gefallen: mit dem ältesten Wert weitergehen.
        if let (Some(t), Some(f)) = (self.at, s.history.front()) {
            self.at = Some(t.max(f.at));
        }
        let cx = self.at.map_or(rect.right() - 1.0, x);
        p.line_segment([pos2(cx, rect.top()), pos2(cx, base)], Stroke::new(1.0, white(if self.at.is_some() || r.hovered() { 200 } else { 90 })));
        p.circle_filled(pos2(cx, base), if r.hovered() || r.has_focus() { 6.0 } else { 5.0 }, ACCENT);

        let (line, _) = ui.allocate_exact_size(vec2(rect.width(), 18.0), Sense::hover());
        let font = FontId::proportional(12.0);
        let put = |x: f32, a: Align2, t: String, c: Color32| {
            ui.painter().text(pos2(x, line.center().y), a, t, font.clone(), c)
        };
        let l = put(line.left(), Align2::LEFT_CENTER, t!("vor 10 Minuten", "10 minutes ago").into(), MUTED);
        let rr = put(line.right(), Align2::RIGHT_CENTER, t!("jetzt", "now").into(), if self.at.is_none() { Color32::WHITE } else { MUTED });
        if let Some(t) = self.at {
            let secs = (now - t).as_secs();
            let clock = jiff::Timestamp::try_from(std::time::SystemTime::now() - Duration::from_secs(secs)).map(|t| t.to_zoned_datetime(jiff::tz::TimeZone::system()).strftime("%H:%M:%S").to_string()).unwrap_or_default();
            let t = if secs >= 60 { tf!("vor {} min {} s, {clock} Uhr", "{} min {} s ago, {clock}", secs / 60, secs % 60) } else { tf!("vor {secs} s, {clock} Uhr", "{secs} s ago, {clock}") };
            let half = 80.0;
            let cx = cx.clamp(l.right() + half + 8.0, (rr.left() - half - 8.0).max(l.right() + half + 8.0));
            put(cx, Align2::CENTER_CENTER, t, Color32::WHITE);
        }
    }

    /// Zeilen in Anzeigereihenfolge, einzelne Prozesse nur in der Gegenwart.
    fn lines(&mut self, s: &State) -> Vec<Line> {
        let Some(p) = s.point(self.at) else { return Vec::new() };
        let q = self.filter.trim().to_lowercase();
        let mut rows: Vec<Line> = p
            .rows
            .iter()
            .map(|r| {
                let a = &s.apps[r.app as usize];
                Line { sel: Sel::App(r.app), label: a.label.clone(), count: r.count, lock: a.lock, cpu: r.cpu, gpu: r.gpu, mem: r.mem, io: r.io, net: r.net }
            })
            .filter(|l| q.is_empty() || l.label.to_lowercase().contains(&q) || s.apps[l.sel.app() as usize].exe.to_lowercase().contains(&q))
            .collect();
        let (sort, desc) = (self.sort, self.desc);
        let cmp = |a: &Line, b: &Line| {
            let o = match sort {
                Sort::Name => a.label.to_lowercase().cmp(&b.label.to_lowercase()),
                Sort::Cpu => a.cpu.total_cmp(&b.cpu),
                Sort::Gpu => a.gpu.total_cmp(&b.gpu),
                Sort::Mem => a.mem.cmp(&b.mem),
                Sort::Io => a.io.total_cmp(&b.io),
                Sort::Net => a.net.total_cmp(&b.net),
            };
            (if desc { o.reverse() } else { o }).then_with(|| b.mem.cmp(&a.mem)).then_with(|| a.sel.app().cmp(&b.sel.app()))
        };
        rows.sort_by(cmp);
        if self.hover_list && self.at.is_none() && !self.order.is_empty() {
            let pos: HashMap<u32, usize> = self.order.iter().enumerate().map(|(i, a)| (*a, i)).collect();
            rows.sort_by_key(|l| pos.get(&l.sel.app()).copied().unwrap_or(usize::MAX));
        }
        self.order = rows.iter().map(|l| l.sel.app()).collect();
        if self.at.is_some() || self.open.is_empty() {
            return rows;
        }
        let mut out = Vec::with_capacity(rows.len());
        for l in rows {
            let app = l.sel.app();
            let open = self.open.contains(&app) && l.count > 1;
            let lock = l.lock;
            out.push(l);
            if open {
                let mut kids: Vec<Line> = s
                    .procs
                    .iter()
                    .filter(|p| p.app == app)
                    .map(|p| Line { sel: Sel::Proc(app, p.pid, p.created), label: tf!("Prozess {}", "Process {}", p.pid), count: 1, lock, cpu: p.cpu, gpu: p.gpu, mem: p.mem, io: p.io, net: p.net })
                    .collect();
                kids.sort_by(|a, b| b.mem.cmp(&a.mem));
                out.extend(kids);
            }
        }
        out
    }

    pub(crate) fn search(&mut self, ui: &mut egui::Ui, hint: &str) {
        egui::Frame::new().fill(white(11)).corner_radius(16).inner_margin(egui::Margin::symmetric(12, 0)).show(ui, |ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut self.filter)
                    .id(egui::Id::unique("filter"))
                    .hint_text(hint)
                    .frame(egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 7)))
                    .desired_width(170.0),
            );
            if r.changed() {
                self.order.clear();
            }
        });
    }

    fn tools(&mut self, ui: &mut egui::Ui, s: &State) {
        ui.spacing_mut().interact_size.y = 32.0;
        ui.horizontal(|ui| {
            self.search(ui, t!("Programm suchen", "Search programs"));
            if self.at.is_some() && glass::item(ui, Icon::Play, t!("Zu jetzt", "Back to now"), false, true).clicked() {
                self.at = None;
            }
            let app = self.sel.and_then(|x| s.apps.get(x.app() as usize));
            let ready = self.at.is_none() && app.is_some_and(|a| a.lock.is_none());
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let r = glass::item(ui, Icon::Stop, t!("Beenden", "End task"), false, ready);
                if self.at.is_some() {
                    r.on_hover_text(t!("Im Rückblick lässt sich nichts beenden", "Nothing can be ended while looking back"));
                } else if let Some(l) = app.and_then(|a| a.lock) {
                    r.on_hover_text(format!("{} {}", app.unwrap().label, l.text()));
                } else if r.on_hover_text(t!("Ausgewähltes beenden (Entf)", "End selected (Del)")).clicked() {
                    self.ask_kill(s);
                }
                let path = app.and_then(|a| a.path.clone());
                let ferro = self.ferrofiles(s);
                let text = if ferro.is_some() { t!("In FerroFiles zeigen", "Show in FerroFiles") } else { t!("Ordner öffnen", "Open folder") };
                if glass::item(ui, Icon::Folder, text, false, path.is_some()).clicked() {
                    self.show_folder(&path.unwrap(), ferro);
                }
            });
        });
    }

    /// FerroFiles, wenn es gerade läuft oder neben FerroTasks liegt
    pub(crate) fn ferrofiles(&self, s: &State) -> Option<PathBuf> {
        let running = s.procs.iter().map(|p| &s.apps[p.app as usize]).find(|a| a.exe.eq_ignore_ascii_case("FerroFiles.exe"));
        running.and_then(|a| a.path.clone()).or_else(|| self.neighbour.clone())
    }

    pub(crate) fn show_folder(&mut self, path: &Path, ferrofiles: Option<PathBuf>) {
        use std::os::windows::process::CommandExt;
        let r = match (ferrofiles, path.parent()) {
            (Some(f), Some(dir)) => std::process::Command::new(f).arg(dir).spawn(),
            _ => std::process::Command::new("explorer.exe").raw_arg(format!("/select,\"{}\"", path.display())).spawn(),
        };
        if let Err(e) = r {
            self.say(tf!("Ordner lässt sich nicht öffnen: {e}", "The folder could not be opened: {e}"), false);
        }
    }

    /// Rechtsklick-Menü für das ausgewählte Programm oder den Prozess
    fn process_menu(&mut self, ctx: &egui::Context, s: &State) {
        let Some(sel) = self.sel.filter(|_| self.menu.is_some()) else { return };
        let app = &s.apps[sel.app() as usize];
        let live = self.at.is_none();
        let many = live && s.procs.iter().filter(|p| p.app == sel.app()).count() > 1;
        let ferro = self.ferrofiles(s);
        let mut kill = false;
        let mut menu = self.menu;
        popup(ctx, &mut menu, |ui| {
            kill = glass::menu_item(ui, Icon::Stop, if matches!(sel, Sel::Proc(..)) { t!("Prozess beenden", "End process") } else { t!("Beenden", "End task") }, live && app.lock.is_none());
            if many {
                let open = self.open.contains(&sel.app());
                if glass::menu_item(ui, if open { Icon::ChevronDown } else { Icon::Chevron }, if open { t!("Prozesse zuklappen", "Hide processes") } else { t!("Prozesse anzeigen", "Show processes") }, true) && !self.open.remove(&sel.app()) {
                    self.open.insert(sel.app());
                }
            }
            self.file_items(ui, app.path.as_deref(), ferro);
        });
        self.menu = menu;
        if kill {
            self.ask_kill(s);
        }
    }

    /// Menüpunkte rund um die Programmdatei
    pub(crate) fn file_items(&mut self, ui: &mut egui::Ui, path: Option<&Path>, ferro: Option<PathBuf>) {
        let there = path.is_some();
        if glass::menu_item(ui, Icon::Folder, if ferro.is_some() { t!("In FerroFiles zeigen", "Show in FerroFiles") } else { t!("Ordner öffnen", "Open folder") }, there) {
            self.show_folder(path.unwrap(), ferro);
        }
        if glass::menu_item(ui, Icon::Copy, t!("Pfad kopieren", "Copy path"), there) {
            ui.ctx().copy_text(path.unwrap().display().to_string());
            self.say(t!("Pfad kopiert", "Path copied"), false);
        }
        if glass::menu_item(ui, Icon::Info, t!("Eigenschaften", "Properties"), there) && !sys::properties(path.unwrap()) {
            self.say(t!("Die Eigenschaften lassen sich nicht öffnen", "The properties could not be opened"), false);
        }
    }

    fn ask_kill(&mut self, s: &State) {
        let Some(sel) = self.sel.filter(|_| self.at.is_none()) else { return };
        let app = &s.apps[sel.app() as usize];
        if let Some(l) = app.lock {
            self.say(format!("{} {}", app.label, l.text()), false);
            return;
        }
        let procs: Vec<Proc> = s.procs.iter().filter(|p| p.app == sel.app() && !matches!(sel, Sel::Proc(_, pid, c) if (pid, c) != (p.pid, p.created))).copied().collect();
        if procs.is_empty() {
            self.say(t!("Das läuft nicht mehr", "That is no longer running"), false);
            return;
        }
        let text = match (sel, procs.len()) {
            (Sel::Proc(_, pid, _), _) => tf!("Prozess {pid} von „{}“ beenden?", "End process {pid} of “{}”?", app.label),
            (_, 1) => tf!("„{}“ beenden?", "End “{}”?", app.label),
            (_, n) => tf!("„{}“ mit allen {n} Prozessen beenden?", "End “{}” and all {n} of its processes?", app.label),
        };
        self.confirm = Some(Confirm { text, procs });
    }

    fn confirm_ui(&mut self, ctx: &egui::Context) {
        let Some(c) = &self.confirm else { return };
        let Some(go) = ask(ctx, &c.text, t!("Nicht Gespeichertes geht dabei verloren.", "Unsaved work will be lost."), t!("Beenden", "End task")) else { return };
        let c = self.confirm.take().unwrap();
        if !go {
            return;
        }
        let results: Vec<_> = c.procs.iter().map(|p| sys::kill(p.pid, p.created)).collect();
        let n = |e: Result<(), KillError>| results.iter().filter(|r| **r == e).count();
        let (denied, critical) = (n(Err(KillError::Denied)), n(Err(KillError::Critical)));
        if critical > 0 {
            self.say(t!("Das braucht Windows zum Laufen, es wurde nicht beendet", "Windows needs this to run, so it was not ended"), false);
        } else if denied > 0 {
            self.say(tf!("{denied} von {} ließen sich nicht beenden", "{denied} of {} could not be ended", results.len()), !self.admin);
        } else {
            self.say(t!("Beendet", "Ended"), false);
            self.sel = None;
        }
    }

    pub(crate) fn icon(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        if let Some(t) = self.icons.get(path) {
            return t.clone();
        }
        let t = crate::icons::shell_icon(path).map(|i| ctx.load_texture("icon", i, egui::TextureOptions::LINEAR));
        self.icons.insert(path.to_path_buf(), t.clone());
        t
    }

    fn list(&mut self, ui: &mut egui::Ui, s: &State) {
        let lines = self.lines(s);
        egui::Frame::new().fill(Color32::from_black_alpha(80)).corner_radius(10).inner_margin(6).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing.y = 0.0;
            let area = ui.max_rect();
            // Spaltenköpfe
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let right = |i: usize| head.right() - 14.0 - COLS[i + 1..].iter().sum::<f32>();
            let mut cols = vec![(Sort::Name, "Name", Rect::from_min_max(head.min, pos2(head.left() + 90.0, head.bottom())))];
            for (i, (sort, name)) in [(Sort::Cpu, "CPU"), (Sort::Gpu, t!("Grafik", "GPU")), (Sort::Mem, t!("Speicher", "Memory")), (Sort::Io, t!("Ein-/Ausgabe", "Disk and I/O")), (Sort::Net, t!("Netzwerk", "Network"))].into_iter().enumerate() {
                cols.push((sort, name, Rect::from_min_max(pos2(right(i) - COLS[i] + 8.0, head.top()), pos2(right(i) + 8.0, head.bottom()))));
            }
            for (sort, name, rect) in cols {
                let mut r = ui.interact(rect, egui::Id::unique(("head", name)), Sense::click());
                if sort == Sort::Gpu {
                    r = r.on_hover_text(t!("Das am stärksten ausgelastete Rechenwerk der Grafikkarte zählt, zum Beispiel 3D oder Video", "Shows the busiest engine of the graphics card, for example 3D or video"));
                }
                if sort == Sort::Io {
                    r = r.on_hover_text(t!("Alles, was das Programm liest und schreibt, vor allem auf Datenträger", "Everything the program reads and writes, mostly on drives"));
                }
                let locked = sort == Sort::Net && !s.net_known;
                if locked {
                    r = r.on_hover_text(t!("Netzwerk je Programm zeigt Windows nur Administratoren. Klicken für den Neustart", "Windows shows network use per program to administrators only. Click to restart"));
                    if r.clicked() {
                        self.say(if self.admin { t!("Netzwerk je Programm lässt sich hier nicht messen", "Network use per program can’t be measured here") } else { t!("Netzwerk je Programm braucht Administratorrechte", "Network use per program needs administrator rights") }, !self.admin);
                    }
                } else if r.clicked() {
                    if self.sort == sort { self.desc = !self.desc } else { (self.sort, self.desc) = (sort, sort != Sort::Name) }
                    self.order.clear();
                }
                let color = if r.hovered() || self.sort == sort { Color32::WHITE } else { MUTED };
                let (pos, al) = if sort == Sort::Name { (pos2(rect.left() + 10.0, rect.center().y), Align2::LEFT_CENTER) } else { (pos2(rect.right() - 8.0, rect.center().y), Align2::RIGHT_CENTER) };
                let t = ui.painter().text(pos, al, name, FontId::proportional(12.0), color);
                if self.sort == sort {
                    let (y, d) = (t.center().y, if self.desc { 2.0 } else { -2.0 });
                    let cx = if sort == Sort::Name { t.right() + 9.0 } else { t.left() - 9.0 };
                    ui.painter().add(Shape::line(vec![pos2(cx - 3.0, y - d), pos2(cx, y + d), pos2(cx + 3.0, y - d)], Stroke::new(1.2, ACCENT)));
                }
            }
            let hover = ui.rect_contains_pointer(area.with_min_y(head.bottom()));
            // Erst nach dem Verlassen wird neu sortiert.
            self.hover_list = hover;
            if lines.is_empty() {
                let t = if s.history.is_empty() { t!("Erste Messung läuft …", "Taking the first reading …") } else { t!("Kein Programm mit diesem Namen", "No program with this name") };
                ui.add_space(10.0);
                ui.label(RichText::new(format!("  {t}")).color(MUTED));
                return;
            }
            egui::ScrollArea::vertical().auto_shrink(false).show_rows(ui, ROW, lines.len(), |ui, range| {
                for l in &lines[range] {
                    self.row(ui, s, l);
                }
            });
        });
    }

    fn row(&mut self, ui: &mut egui::Ui, s: &State, l: &Line) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let sel = self.sel == Some(l.sel);
        let app = &s.apps[l.sel.app() as usize];
        let kid = matches!(l.sel, Sel::Proc(..));
        let p = ui.painter().clone();
        if sel {
            p.rect_filled(rect, 8.0, ACCENT.gamma_multiply(0.17));
        } else if r.hovered() {
            p.rect_filled(rect, 8.0, white(14));
        }
        let mid = rect.center().y;
        let expandable = l.count > 1 && self.at.is_none();
        let toggle = Rect::from_center_size(pos2(rect.left() + 13.0, mid), vec2(22.0, ROW));
        let mut toggled = r.double_clicked();
        if expandable {
            let t = ui.interact(toggle, egui::Id::unique(("toggle", l.sel.app())), Sense::click());
            toggled |= t.clicked();
            let open = self.open.contains(&l.sel.app());
            glass::paint_icon(&p, Rect::from_center_size(toggle.center(), vec2(13.0, 13.0)), if open { Icon::ChevronDown } else { Icon::Chevron }, white(if t.hovered() { 255 } else { 130 }));
        }
        if toggled && expandable && !self.open.remove(&l.sel.app()) {
            self.open.insert(l.sel.app());
        }
        if r.clicked() || r.secondary_clicked() {
            self.sel = Some(l.sel);
        }
        if r.secondary_clicked() {
            self.menu = r.interact_pointer_pos();
        }
        let mut x = rect.left() + if kid { 54.0 } else { 26.0 };
        if !kid {
            let ir = Rect::from_center_size(pos2(x + 9.0, mid), vec2(18.0, 18.0));
            match app.path.as_deref().and_then(|p| self.icon(ui.ctx(), p)) {
                Some(t) => {
                    p.image(t.id(), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => glass::paint_icon(&p, ir, Icon::Program, white(140)),
            }
            x += 28.0;
        }
        let end = rect.right() - 8.0 - COLS.iter().sum::<f32>();
        let font = FontId::proportional(13.5);
        let mut job = egui::text::LayoutJob::simple_singleline(l.label.clone(), font.clone(), if kid { MUTED } else { Color32::from_rgb(0xF1, 0xF1, 0xF3) });
        job.wrap = egui::text::TextWrapping::truncate_at_width((end - x - 56.0).max(40.0));
        let g = p.layout_job(job);
        let w = g.size().x;
        p.galley(pos2(x, mid - g.size().y / 2.0), g, Color32::WHITE);
        x += w + 8.0;
        if l.count > 1 {
            x = p.text(pos2(x, mid), Align2::LEFT_CENTER, l.count, font.clone(), MUTED).right() + 8.0;
        }
        if l.lock.is_some() && !kid {
            glass::paint_icon(&p, Rect::from_center_size(pos2(x + 7.0, mid), vec2(14.0, 14.0)), Icon::Lock, white(120));
        }
        let percent = |v: f32| (tf!("{} %", "{}%", dec(v)), if v >= 25.0 { ACCENT } else if v >= 0.05 { Color32::from_rgb(0xF1, 0xF1, 0xF3) } else { white(95) });
        let gpu_known = s.point(self.at).is_some_and(|p| p.gpu.is_some());
        let vals = [
            percent(l.cpu),
            if gpu_known { percent(l.gpu) } else { ("–".into(), white(95)) },
            (bytes(l.mem), Color32::from_rgb(0xF1, 0xF1, 0xF3)),
            (rate(l.io), if l.io >= 1000.0 { MUTED } else { white(95) }),
            (if s.net_known { rate(l.net) } else { "–".into() }, if l.net >= 1000.0 { MUTED } else { white(95) }),
        ];
        let mut rx = rect.right() - 14.0;
        for (i, (t, c)) in vals.into_iter().enumerate().rev() {
            p.text(pos2(rx, mid), Align2::RIGHT_CENTER, t, font.clone(), c);
            rx -= COLS[i];
        }
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, sel, tf!("{}, {} Prozent, {}", "{}, {} percent, {}", l.label, dec(l.cpu), bytes(l.mem))));
        // Hinweis nur über dem Namen, sonst verdeckt er die Werte.
        let over_name = ui.input(|i| i.pointer.hover_pos()).is_some_and(|m| m.x > toggle.right() && m.x < x + 20.0);
        if !over_name {
            return;
        }
        r.on_hover_text_at_pointer(match (&app.path, l.lock) {
            (Some(p), Some(k)) => format!("{}\n{} {}", p.display(), app.label, k.text()),
            (Some(p), None) => p.display().to_string(),
            (None, _) => app.exe.clone(),
        });
    }

    fn footer(&mut self, ui: &mut egui::Ui, s: &State) {
        let mut restart = false;
        Panel::bottom("footer").show_separator_line(false).frame(egui::Frame::new().inner_margin(egui::Margin { left: 20, right: 20, top: 4, bottom: 8 })).show(ui, |ui| {
            ui.horizontal(|ui| {
                let small = |t: String| RichText::new(t).size(12.0).color(MUTED);
                if self.message.as_ref().is_some_and(|m| m.2.elapsed() > Duration::from_secs(if m.1 { 20 } else { 5 })) {
                    self.message = None;
                }
                if let Some((m, denied, _)) = &self.message {
                    ui.label(RichText::new(m).size(12.0).color(Color32::WHITE));
                    if *denied && ui.button(RichText::new(t!("Als Administrator neu starten", "Restart as administrator")).size(12.0).color(ACCENT)).on_hover_text(t!("Der bisherige Verlauf geht dabei verloren", "The recorded history will be lost")).clicked() {
                        restart = true;
                    }
                } else if let Some(v) = self.update.news() {
                    if ui.button(RichText::new(tf!("Version {v} ist da", "Version {v} is available")).size(12.0).color(ACCENT)).clicked() {
                        self.update.open = true;
                    }
                } else if let Some(p) = s.point(self.at) {
                    let procs: u32 = p.rows.iter().map(|r| r.count as u32).sum();
                    ui.label(small(tf!("{} Programme, {procs} Prozesse", "{} programs, {procs} processes", p.rows.len())));
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    // Ein langer Hinweis bekommt die ganze Zeile.
                    let room = self.message.as_ref().is_none_or(|m| !m.1 && ui.ctx().content_rect().width() > 800.0);
                    if let Some(p) = s.point(self.at).filter(|_| room) {
                        ui.spacing_mut().item_spacing.x = 18.0;
                        ui.label(small(tf!("Netzwerk {}", "Network {}", rate(p.net))));
                        ui.label(small(tf!("Speicher {} von {}", "Memory {} of {}", bytes(p.mem), bytes(s.mem_total))));
                        if let Some(g) = p.gpu {
                            ui.label(small(tf!("Grafik {} %", "GPU {}%", g.round())));
                        }
                        ui.label(small(tf!("Prozessor {} %", "CPU {}%", p.cpu.round())));
                    }
                });
            });
        });
        if restart {
            match crate::elevate::restart_as_admin(if self.startup.is_some() { " --autostart" } else if self.services.is_some() { " --dienste" } else { "" }) {
                Ok(()) => crate::tray::quit(ui.ctx()),
                Err(e) => self.say(e, false),
            }
        }
    }

    fn resize(&self, ctx: &egui::Context) {
        let (pos, pressed, max) = ctx.input(|i| (i.pointer.hover_pos(), i.pointer.primary_pressed(), i.viewport().maximized.unwrap_or(false)));
        let r = ctx.content_rect();
        let Some(p) = pos.filter(|p| !max && !r.shrink(5.0).contains(*p)) else { return };
        // Am Rand zählen die letzten Pixel vor der Ecke schon zur Ecke.
        const C: f32 = 16.0;
        let (w, e, n, s) = (p.x < r.left() + C, p.x > r.right() - C, p.y < r.top() + C, p.y > r.bottom() - C);
        use egui::CursorIcon as Cur;
        let (dir, cursor) = match (w, e, n, s) {
            (true, _, true, _) => (ResizeDirection::NorthWest, Cur::ResizeNwSe),
            (_, true, _, true) => (ResizeDirection::SouthEast, Cur::ResizeNwSe),
            (_, true, true, _) => (ResizeDirection::NorthEast, Cur::ResizeNeSw),
            (true, _, _, true) => (ResizeDirection::SouthWest, Cur::ResizeNeSw),
            (true, ..) => (ResizeDirection::West, Cur::ResizeHorizontal),
            (_, true, ..) => (ResizeDirection::East, Cur::ResizeHorizontal),
            (_, _, true, _) => (ResizeDirection::North, Cur::ResizeVertical),
            _ => (ResizeDirection::South, Cur::ResizeVertical),
        };
        ctx.set_cursor_icon(cursor);
        if pressed {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(dir));
        }
    }
}

impl eframe::App for TasksApp {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.update.save(storage);
        crate::lang::save(storage);
        crate::tray::save(storage);
    }

    fn on_exit(&mut self) {
        crate::net::stop();
        crate::tray::remove();
    }

    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        if ctx.input(|i| i.viewport().close_requested()) && crate::tray::close() {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
        }
    }

    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        [0.0; 4]
    }

    #[cfg(debug_assertions)]
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        self.script.tick(ctx, raw);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let shared = self.shared.clone();
        // Die Messung schreibt nur alle zwei Sekunden, Warten ist hier unkritisch.
        let s = shared.lock().unwrap();
        let had_menu = self.menu.is_some() || self.services.as_ref().is_some_and(|v| v.choosing());
        self.background(ui);
        self.titlebar(ui);
        self.footer(ui, &s);
        egui::CentralPanel::no_frame().show(ui, |ui| {
            egui::Frame::new().inner_margin(egui::Margin { left: 12, right: 12, top: 0, bottom: 0 }).show(ui, |ui| {
                if self.startup.is_some() {
                    self.startup_view(ui, &s);
                    return;
                }
                if self.services.is_some() {
                    self.services_view(ui, &s);
                    return;
                }
                self.process_menu(ui.ctx(), &s);
                egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
                    self.verdict(ui, &s);
                    ui.add_space(6.0);
                    self.graph(ui, &s);
                });
                ui.add_space(4.0);
                self.tools(ui, &s);
                ui.add_space(2.0);
                self.list(ui, &s);
            });
        });
        let typing = ctx.memory(|m| m.focused() == Some(egui::Id::unique("filter")));
        // Bei offener Rückfrage gehören die Tasten nur ihr.
        if self.confirm.is_none() && !self.update.open && !self.services.as_ref().is_some_and(|v| v.asking()) {
            if !typing && self.processes() && ctx.input(|i| i.key_pressed(Key::Delete)) {
                self.ask_kill(&s);
            }
            if ctx.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, Key::F)) {
                ctx.memory_mut(|m| m.request_focus(egui::Id::unique("filter")));
            }
            // Ist ein Menü offen, schließt Esc nur das Menü.
            if !had_menu && ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.at = None;
                self.filter.clear();
                self.order.clear();
            }
        }
        drop(s);
        self.confirm_ui(&ctx);
        self.services_ask(&ctx);
        let english = crate::lang::english();
        if let Some(m) = self.update.show(&ctx) {
            self.say(m, false);
        }
        if english != crate::lang::english() {
            shared.lock().unwrap().rename();
            self.message = None;
            ctx.request_repaint();
        }
        self.resize(&ctx);
    }
}

/// Zeichnet ein Rechtsklick-Menü und schließt es nach einem Klick oder mit Esc.
pub(crate) fn popup(ctx: &egui::Context, at: &mut Option<egui::Pos2>, content: impl FnOnce(&mut egui::Ui)) {
    let Some(pos) = *at else { return };
    let mut open = true;
    egui::Popup::new(egui::Id::unique("rechtsklick"), ctx.clone(), pos, egui::LayerId::background())
        .kind(egui::PopupKind::Menu)
        .align(egui::RectAlign::BOTTOM_START)
        .gap(0.0)
        .open_bool(&mut open)
        .show(|ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            content(ui);
        });
    if !open {
        *at = None;
    }
}

/// Rückfrage; `None`, solange noch nicht entschieden ist.
pub(crate) fn ask(ctx: &egui::Context, title: &str, detail: &str, yes: &str) -> Option<bool> {
    let mut go = None;
    let m = egui::Modal::new(egui::Id::unique("confirm")).frame(egui::Frame::window(&ctx.global_style()).inner_margin(20)).show(ctx, |ui| {
        ui.set_width(340.0);
        ui.label(RichText::new(title).size(16.0).color(Color32::WHITE));
        ui.label(RichText::new(detail).color(MUTED));
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui.button(RichText::new(yes).color(ACCENT)).clicked() {
                go = Some(true);
            }
            let b = ui.button(t!("Abbrechen", "Cancel"));
            if b.clicked() {
                go = Some(false);
            }
            // Enter bricht ab, damit nichts aus Versehen beendet wird.
            if ui.memory(|m| m.focused().is_none()) {
                b.request_focus();
            }
        });
    });
    if m.should_close() {
        go = go.or(Some(false));
    }
    go
}

fn rate(b: f32) -> String {
    if b >= 1_048_576.0 { format!("{} MB/s", dec(b / 1_048_576.0)) } else { format!("{:.0} KB/s", b / 1024.0) }
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |s| {
        s.spacing.item_spacing = vec2(8.0, 5.0);
        s.spacing.button_padding = vec2(10.0, 5.0);
        s.spacing.scroll.floating = true;
        for (t, f) in &mut s.text_styles {
            if matches!(t, egui::TextStyle::Body | egui::TextStyle::Button) {
                f.size = 13.5;
            }
        }
        let v = &mut s.visuals;
        v.panel_fill = Color32::TRANSPARENT;
        v.window_fill = Color32::from_rgb(0x1B, 0x1B, 0x1E);
        v.window_stroke = Stroke::new(1.0, white(28));
        s.spacing.window_margin = 16.into();
        v.window_corner_radius = 12.into();
        v.menu_corner_radius = 8.into();
        v.selection.bg_fill = ACCENT.gamma_multiply(0.3);
        v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
        let w = &mut v.widgets;
        w.inactive.weak_bg_fill = Color32::TRANSPARENT;
        w.inactive.bg_stroke = Stroke::NONE;
        w.inactive.fg_stroke.color = Color32::from_rgb(0xDC, 0xDC, 0xE0);
        for (x, fill, line) in [(&mut w.hovered, 16, 30), (&mut w.active, 30, 62), (&mut w.open, 20, 30)] {
            x.weak_bg_fill = white(fill);
            x.bg_stroke = Stroke::new(1.0, white(line));
            x.expansion = 0.0;
        }
        for x in [&mut w.inactive, &mut w.hovered, &mut w.active, &mut w.open] {
            x.corner_radius = 8.into();
        }
    });
}
