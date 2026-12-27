//! Ansicht „Dienste“: Zustand, Startart und Speicher, dazu Starten und Beenden.

use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, pos2, vec2};

use crate::app::{MUTED, ROW, TasksApp};
use crate::glass::{self, ACCENT, Icon, white};
use crate::monitor::{self, bytes};
use crate::services::{self, Action, Service, Services, Start, State};

const TEXT: Color32 = Color32::from_rgb(0xF1, 0xF1, 0xF3);
/// Breite der Spalten Zustand, Startet, Speicher
const COLS: [f32; 3] = [100.0, 110.0, 80.0];

pub struct View {
    services: Services,
    /// Auch Dienste zeigen, die zu Windows gehören
    all: bool,
    selected: Option<String>,
    ask: Option<Ask>,
    /// Offene Auswahl der Startart
    choose: Option<egui::Pos2>,
}

struct Ask {
    service: Service,
    action: Action,
    title: String,
    yes: &'static str,
    detail: String,
}

impl View {
    pub fn open(ctx: &egui::Context) -> Self {
        let ctx = ctx.clone();
        View { services: Services::open(move || ctx.request_repaint()), all: false, selected: None, ask: None, choose: None }
    }

    pub fn choosing(&self) -> bool {
        self.choose.is_some()
    }

    pub fn asking(&self) -> bool {
        self.ask.is_some()
    }
}

impl TasksApp {
    pub(crate) fn services_view(&mut self, ui: &mut egui::Ui, s: &monitor::State) {
        let Some(mut v) = self.services.take() else { return };
        let shared = v.services.shared.clone();
        let mut d = shared.lock().unwrap();
        if let Some((t, denied)) = d.result.take() {
            self.say(t, denied && !self.admin);
        }
        let running = d.list.iter().filter(|x| x.state != State::Stopped).count();
        let own = d.list.iter().filter(|x| x.state != State::Stopped && !x.windows).count();
        ui.add_space(8.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
            let (t, sub) = if d.loaded {
                (tf!("{running} Dienste laufen im Hintergrund", "{running} services are running in the background"), tf!("Davon {own} von installierten Programmen und Treibern, der Rest gehört zu Windows.", "{own} of them come from installed programs and drivers, the rest belong to Windows."))
            } else {
                (t!("Dienste werden gelesen …", "Reading services …").into(), " ".into())
            };
            ui.label(RichText::new(t).size(19.0).color(Color32::WHITE));
            ui.label(RichText::new(sub).color(MUTED));
        });
        ui.add_space(10.0);

        let sel = v.selected.as_ref().and_then(|n| d.list.iter().find(|x| x.name == *n)).cloned();
        let free = d.busy.is_none();
        let mut wish = None;
        let open = sel.as_ref().filter(|x| x.lock.is_none() && free);
        let stop = open.is_some_and(|x| x.state == State::Running && x.stoppable);
        let start = open.is_some_and(|x| x.state == State::Stopped && x.start != Start::Disabled);
        if let Some(x) = &sel {
            crate::app::popup(ui.ctx(), &mut v.choose, |ui| {
                for t in [Start::Auto, Start::Delayed, Start::Manual, Start::Disabled] {
                    let now = x.start == t;
                    if glass::menu_item(ui, if now { Icon::Check } else { Icon::Empty }, t.text(), true) && !now {
                        wish = Some((x.clone(), Action::Set(t)));
                    }
                }
            });
        }
        let change = open.is_some_and(|x| x.start != Start::Unknown);
        if let Some(x) = sel.as_ref().filter(|_| self.menu.is_some()) {
            let ferro = self.ferrofiles(s);
            let mut menu = self.menu;
            crate::app::popup(ui.ctx(), &mut menu, |ui| {
                let mut entry = |icon, text, action, on| {
                    if glass::menu_item(ui, icon, text, on) {
                        wish = Some((x.clone(), action));
                    }
                };
                if x.state == State::Stopped {
                    entry(Icon::Play, t!("Starten", "Start"), Action::Start, start);
                } else {
                    entry(Icon::Reload, t!("Neu starten", "Restart"), Action::Restart, stop);
                    entry(Icon::Stop, t!("Beenden", "Stop"), Action::Stop, stop);
                }
                if glass::menu_item(ui, Icon::Power, t!("Startart ändern", "Change startup type"), change) {
                    v.choose = self.menu;
                }
                self.file_items(ui, x.path.as_deref(), ferro);
            });
            self.menu = menu;
        }
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 32.0;
            ui.horizontal(|ui| {
                self.search(ui, t!("Dienst suchen", "Search services"));
                if glass::item(ui, Icon::Windows, t!("Auch von Windows", "Include Windows services"), v.all, true).clicked() {
                    v.all = !v.all;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let mut button = |icon, text, action, on: bool| {
                        let r = glass::item(ui, icon, text, false, on);
                        if let Some((x, l)) = sel.as_ref().and_then(|x| Some((x, x.lock?))) {
                            r.on_hover_text(format!("{} {}", x.label, l.text()));
                        } else if r.clicked() {
                            wish = open.map(|x| (x.clone(), action));
                        }
                    };
                    if open.is_some_and(|x| x.state == State::Stopped) {
                        button(Icon::Play, t!("Starten", "Start"), Action::Start, start);
                    } else {
                        button(Icon::Stop, t!("Beenden", "Stop"), Action::Stop, stop);
                        button(Icon::Reload, t!("Neu starten", "Restart"), Action::Restart, stop);
                    }
                    let r = glass::item(ui, Icon::Power, t!("Startart", "Startup type"), false, change);
                    if let Some((x, l)) = sel.as_ref().and_then(|x| Some((x, x.lock?))) {
                        r.on_hover_text(format!("{} {}", x.label, l.text()));
                    } else if r.clicked() {
                        v.choose = Some(r.rect.left_bottom());
                    }
                });
            });
        });
        if let Some((service, action)) = wish {
            if matches!(action, Action::Set(_)) && service.per_login {
                self.say(services::per_login(), false);
            } else if action != Action::Start && !self.admin && !(cfg!(debug_assertions) && std::env::var_os("FERROTASKS_UEBUNG").is_some()) {
                // (Im Übungsmodus lässt sich die Rückfrage auch ohne Adminrechte ansehen.)
                self.say(t!("Dienste schalten braucht Administratorrechte", "Controlling services needs administrator rights"), true);
            } else if action == Action::Start || matches!(action, Action::Set(t) if t != Start::Disabled) {
                drop(d);
                v.services.run(&service, action);
                d = shared.lock().unwrap();
            } else {
                let off = action == Action::Set(Start::Disabled);
                let deps = services::dependents(&service.name, off).unwrap_or_default();
                let also = deps.iter().map(|x| x.1.as_str()).collect::<Vec<_>>().join(", ");
                let detail = match (deps.is_empty(), action) {
                    (false, _) if off => tf!("Diese Dienste brauchen ihn und starten dann auch nicht mehr: {also}", "These services need it and will no longer start either: {also}"),
                    _ if off => t!("Er startet dann gar nicht mehr, auch nicht bei Bedarf. Läuft er gerade, bleibt er bis zum Beenden an.", "It will no longer start at all, not even on demand. If it is running now, it keeps running until it is stopped.").into(),
                    (false, Action::Stop) => tf!("Davon abhängige Dienste werden mit beendet: {also}", "Services that depend on it will be stopped too: {also}"),
                    (false, _) => tf!("Davon abhängige Dienste starten mit neu: {also}", "Services that depend on it will restart too: {also}"),
                    (_, Action::Stop) => t!("Programme, die ihn brauchen, funktionieren dann eventuell nicht mehr.", "Programs that need it may stop working.").into(),
                    _ => t!("Er ist dabei kurz nicht verfügbar.", "It will be unavailable for a moment.").into(),
                };
                let (verb, yes) = match action {
                    _ if off => (t!("deaktivieren", "Disable"), t!("Deaktivieren", "Disable")),
                    Action::Stop => (t!("beenden", "Stop"), t!("Beenden", "Stop")),
                    _ => (t!("neu starten", "Restart"), t!("Neu starten", "Restart")),
                };
                v.ask = Some(Ask { title: tf!("Dienst „{0}“ {1}?", "{1} the service “{0}”?", service.label, verb), yes, service, action, detail });
            }
        }
        ui.add_space(2.0);

        let q = self.filter.trim().to_lowercase();
        // Wer sucht, findet auch die Dienste von Windows.
        let list: Vec<&Service> = d
            .list
            .iter()
            .filter(|x| if q.is_empty() { v.all || !x.windows } else { x.label.to_lowercase().contains(&q) || x.name.to_lowercase().contains(&q) })
            .collect();
        egui::Frame::new().fill(Color32::from_black_alpha(80)).corner_radius(10).inner_margin(6).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing.y = 0.0;
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let right = head.right() - 14.0;
            let put = |x: f32, a: Align2, t: &str| ui.painter().text(pos2(x, head.center().y), a, t, FontId::proportional(12.0), MUTED);
            put(head.left() + 10.0, Align2::LEFT_CENTER, "Name");
            put(right - COLS.iter().sum::<f32>(), Align2::LEFT_CENTER, t!("Zustand", "Status"));
            put(right - COLS[1] - COLS[2], Align2::LEFT_CENTER, t!("Startet", "Starts"));
            put(right, Align2::RIGHT_CENTER, t!("Speicher", "Memory"));
            if list.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(if d.loaded { t!("  Kein Dienst mit diesem Namen", "  No service with this name") } else { t!("  Einen Moment …", "  One moment …") }).color(MUTED));
                return;
            }
            egui::ScrollArea::vertical().id_salt("dienste").auto_shrink(false).show_rows(ui, ROW, list.len(), |ui, range| {
                for x in &list[range] {
                    let busy = d.busy.as_ref() == Some(&x.name);
                    let r = row(ui, s, x, v.selected.as_ref() == Some(&x.name), busy, self);
                    if r.secondary_clicked() {
                        self.menu = r.interact_pointer_pos();
                    }
                    if r.clicked() || r.secondary_clicked() {
                        v.selected = Some(x.name.clone());
                    }
                }
            });
        });
        drop(d);
        self.services = Some(v);
    }

    /// Rückfrage vor dem Beenden, Neustarten oder Deaktivieren
    pub(crate) fn services_ask(&mut self, ctx: &egui::Context) {
        let Some(a) = self.services.as_ref().and_then(|v| v.ask.as_ref()) else { return };
        let Some(go) = crate::app::ask(ctx, &a.title, &a.detail, a.yes) else { return };
        if let Some(v) = &mut self.services {
            if let Some(a) = v.ask.take().filter(|_| go) {
                v.services.run(&a.service, a.action);
            }
        }
    }
}

fn row(ui: &mut egui::Ui, s: &monitor::State, x: &Service, selected: bool, busy: bool, app: &mut TasksApp) -> egui::Response {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
    let p = ui.painter().clone();
    if selected {
        p.rect_filled(rect, 8.0, ACCENT.gamma_multiply(0.17));
    } else if r.hovered() {
        p.rect_filled(rect, 8.0, white(14));
    }
    let mid = rect.center().y;
    let on = x.state != State::Stopped;
    let ir = Rect::from_center_size(pos2(rect.left() + 21.0, mid), vec2(18.0, 18.0));
    match x.path.as_deref().and_then(|p| app.icon(ui.ctx(), p)) {
        Some(t) => {
            p.image(t.id(), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), if on { Color32::WHITE } else { white(120) });
        }
        None => glass::paint_icon(&p, ir, Icon::Program, white(140)),
    }
    let right = rect.right() - 14.0;
    let state_x = right - COLS.iter().sum::<f32>();
    let font = FontId::proportional(13.5);
    let left = rect.left() + 40.0;
    let mut job = egui::text::LayoutJob::simple_singleline(x.label.clone(), font.clone(), if on { TEXT } else { white(130) });
    job.wrap = egui::text::TextWrapping::truncate_at_width((state_x - left - 34.0).max(40.0));
    let g = p.layout_job(job);
    let end = left + g.size().x;
    p.galley(pos2(left, mid - g.size().y / 2.0), g, TEXT);
    if x.lock.is_some() {
        glass::paint_icon(&p, Rect::from_center_size(pos2(end + 15.0, mid), vec2(14.0, 14.0)), Icon::Lock, white(120));
    }
    let (t, c) = match x.state {
        _ if busy => (t!("Moment …", "Working …"), ACCENT),
        State::Running => (t!("Läuft", "Running"), TEXT),
        State::Busy => (t!("Wechselt", "Changing"), ACCENT),
        State::Stopped => (t!("Aus", "Off"), white(95)),
    };
    p.text(pos2(state_x, mid), Align2::LEFT_CENTER, t, font.clone(), c);
    p.text(pos2(right - COLS[1] - COLS[2], mid), Align2::LEFT_CENTER, x.start.text(), font.clone(), MUTED);
    // Teilen sich mehrere Dienste einen Prozess, lässt sich der Speicher nicht zuordnen.
    let mem = s.procs.iter().find(|p| p.pid == x.pid && x.pid != 0).map(|p| p.mem);
    let (t, c) = if x.shared { (t!("geteilt", "shared").into(), white(95)) } else { mem.map_or(("–".into(), white(95)), |m| (bytes(m), TEXT)) };
    p.text(pos2(right, mid), Align2::RIGHT_CENTER, t, font, c);
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, format!("{}, {}", x.label, if on { t!("läuft", "running") } else { t!("aus", "off") })));
    if ui.input(|i| i.pointer.hover_pos()).is_some_and(|m| m.x < end + 25.0) {
        return r.on_hover_ui_at_pointer(|ui| {
            ui.set_max_width(420.0);
            ui.label(RichText::new(&x.name).color(Color32::WHITE));
            if !x.about.is_empty() {
                ui.label(&x.about);
            }
            if let Some(l) = x.lock {
                ui.label(RichText::new(format!("{} {}", x.label, l.text())).color(ACCENT));
            }
        });
    }
    r
}
