//! Ansicht „Autostart“: was mit Windows startet, mit einem Schalter je Eintrag.

use eframe::egui::{self, Align, Align2, Color32, FontId, Layout, Rect, RichText, Sense, pos2, vec2};

use crate::app::{MUTED, ROW, TasksApp};
use crate::autostart::{Entry, Place, SetError};
use crate::glass::{self, ACCENT, Icon, white};
use crate::monitor::{State, bytes};

const TEXT: Color32 = Color32::from_rgb(0xF1, 0xF1, 0xF3);
/// Breite der Spalten „Gilt für“ und „Speicher jetzt“ sowie des Schalters
const COLS: [f32; 3] = [130.0, 110.0, 70.0];
/// Breite der Spalte „Art“
const KIND: f32 = 90.0;

pub struct Startup {
    place: Place,
    entries: Vec<Entry>,
    selected: Option<Entry>,
}

impl Startup {
    pub fn open() -> Self {
        let place = Place::windows();
        // Drehbücher schalten nur im Übungsbereich.
        #[cfg(debug_assertions)]
        let place = std::env::var("FERROTASKS_UEBUNG").map_or(place, |n| Place::practice(&n));
        Startup { entries: place.read(), place, selected: None }
    }
}

/// „1 Programm startet“ oder „5 Programme starten“
fn count(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

impl TasksApp {
    pub(crate) fn startup_view(&mut self, ui: &mut egui::Ui, s: &State) {
        let Some(st) = &self.startup else { return };
        // Der Eintrag wird frisch gesucht, er kann inzwischen umgeschaltet sein.
        let sel = st.selected.as_ref().and_then(|x| st.entries.iter().find(|e| e.same(x))).cloned();
        if let Some(e) = sel.filter(|_| self.menu.is_some()) {
            let ferro = self.ferrofiles(s);
            let mut menu = self.menu;
            crate::app::popup(ui.ctx(), &mut menu, |ui| {
                if glass::menu_item(ui, Icon::Power, if e.enabled { t!("Autostart ausschalten", "Don’t start with Windows") } else { t!("Autostart einschalten", "Start with Windows") }, e.lock.is_none()) {
                    self.switch(&e);
                }
                self.file_items(ui, e.path.as_deref().filter(|_| !e.missing), ferro);
            });
            self.menu = menu;
        }
        let Some(st) = &self.startup else { return };
        let on = st.entries.iter().filter(|e| e.enabled && !e.is_task()).count();
        let tasks = st.entries.iter().filter(|e| e.enabled && e.is_task()).count();
        let off = st.entries.len() - on - tasks;
        ui.add_space(8.0);
        egui::Frame::new().inner_margin(egui::Margin::symmetric(8, 0)).show(ui, |ui| {
            let t = if on == 0 { t!("Kein Programm startet mit Windows", "No programs start with Windows").into() } else { count(on, t!("Programm startet mit Windows", "program starts with Windows"), t!("Programme starten mit Windows", "programs start with Windows")) };
            ui.label(RichText::new(t).size(19.0).color(Color32::WHITE));
            let extra = if tasks == 0 { String::new() } else { tf!("Dazu {}", "Plus {}", count(tasks, t!("geplante Aufgabe. ", "scheduled task. "), t!("geplante Aufgaben. ", "scheduled tasks. "))) };
            let t = if off == 0 { String::new() } else { count(off, t!("ist ausgeschaltet. ", "is turned off. "), t!("sind ausgeschaltet. ", "are turned off. ")) };
            ui.label(RichText::new(extra + &t + t!("Änderungen gelten ab der nächsten Anmeldung.", "Changes apply the next time you sign in.")).color(MUTED));
        });
        ui.add_space(10.0);
        ui.scope(|ui| {
            ui.spacing_mut().interact_size.y = 32.0;
            ui.horizontal(|ui| {
                self.search(ui, t!("Programm suchen", "Search programs"));
                let path = self.startup.as_ref().and_then(|s| s.selected.as_ref()).filter(|e| !e.missing).and_then(|e| e.path.clone());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let ferro = self.ferrofiles(s);
                    let text = if ferro.is_some() { t!("In FerroFiles zeigen", "Show in FerroFiles") } else { t!("Ordner öffnen", "Open folder") };
                    if glass::item(ui, Icon::Folder, text, false, path.is_some()).clicked() {
                        self.show_folder(&path.unwrap(), ferro);
                    }
                });
            });
        });
        ui.add_space(2.0);
        self.startup_list(ui, s);
    }

    fn startup_list(&mut self, ui: &mut egui::Ui, s: &State) {
        let q = self.filter.trim().to_lowercase();
        let Some(st) = &self.startup else { return };
        let list: Vec<Entry> = st.entries.iter().filter(|e| q.is_empty() || e.label.to_lowercase().contains(&q) || e.command.to_lowercase().contains(&q)).cloned().collect();
        egui::Frame::new().fill(Color32::from_black_alpha(80)).corner_radius(10).inner_margin(6).show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.spacing_mut().item_spacing.y = 0.0;
            let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
            let right = head.right() - 14.0;
            let put = |x: f32, a: Align2, t: &str| ui.painter().text(pos2(x, head.center().y), a, t, FontId::proportional(12.0), MUTED);
            put(head.left() + 10.0, Align2::LEFT_CENTER, "Name");
            put(right - COLS[2] - COLS[1] - COLS[0] + 14.0, Align2::LEFT_CENTER, t!("Gilt für", "Applies to"));
            put(right - COLS.iter().sum::<f32>() + 14.0 - KIND, Align2::LEFT_CENTER, t!("Art", "Type"));
            put(right - COLS[2], Align2::RIGHT_CENTER, t!("Speicher jetzt", "Memory now"));
            put(right, Align2::RIGHT_CENTER, t!("Startet", "Starts"));
            if list.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new(if q.is_empty() { t!("  Hier ist nichts eingetragen", "  Nothing is listed here") } else { t!("  Kein Eintrag mit diesem Namen", "  No entry with this name") }).color(MUTED));
                return;
            }
            egui::ScrollArea::vertical().id_salt("autostart").auto_shrink(false).show_rows(ui, ROW, list.len(), |ui, range| {
                for e in &list[range] {
                    self.startup_row(ui, s, e);
                }
            });
        });
    }

    fn startup_row(&mut self, ui: &mut egui::Ui, s: &State, e: &Entry) {
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        let selected = self.startup.as_ref().is_some_and(|s| s.selected.as_ref().is_some_and(|x| x.same(e)));
        let p = ui.painter().clone();
        if selected {
            p.rect_filled(rect, 8.0, ACCENT.gamma_multiply(0.17));
        } else if r.hovered() {
            p.rect_filled(rect, 8.0, white(14));
        }
        let mid = rect.center().y;
        let ir = Rect::from_center_size(pos2(rect.left() + 21.0, mid), vec2(18.0, 18.0));
        let tint = if e.enabled { Color32::WHITE } else { white(120) };
        match e.path.as_deref().filter(|_| !e.missing).and_then(|p| self.icon(ui.ctx(), p)) {
            Some(t) => {
                p.image(t.id(), ir, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), tint);
            }
            None => glass::paint_icon(&p, ir, Icon::Program, white(140)),
        }
        let right = rect.right() - 14.0;
        let scope = right - COLS[2] - COLS[1] - COLS[0] + 14.0;
        let font = FontId::proportional(13.5);
        let x = rect.left() + 40.0;
        let mut job = egui::text::LayoutJob::simple_singleline(e.label.clone(), font.clone(), if e.enabled { TEXT } else { white(130) });
        job.wrap = egui::text::TextWrapping::truncate_at_width((scope - KIND - x - 30.0).max(40.0));
        let g = p.layout_job(job);
        let end = x + g.size().x;
        p.galley(pos2(x, mid - g.size().y / 2.0), g, TEXT);
        if e.lock.is_some() {
            glass::paint_icon(&p, Rect::from_center_size(pos2(end + 15.0, mid), vec2(14.0, 14.0)), Icon::Lock, white(120));
        }
        p.text(pos2(scope - KIND, mid), Align2::LEFT_CENTER, e.kind(), font.clone(), MUTED);
        p.text(pos2(scope, mid), Align2::LEFT_CENTER, if e.everyone { t!("Alle Benutzer", "All users") } else { t!("Nur dich", "Only you") }, font.clone(), MUTED);
        // Belegt das Programm gerade Speicher? Nur vergleichbar über die Programmdatei.
        let mem = s.history.back().and_then(|h| h.rows.iter().find(|r| s.apps[r.app as usize].path.as_ref().zip(e.path.as_ref()).is_some_and(|(a, b)| a.as_os_str().eq_ignore_ascii_case(b)))).map(|r| r.mem);
        let (t, c) = if e.missing { (t!("Datei fehlt", "File missing").into(), ACCENT) } else { mem.map_or(("–".into(), white(95)), |m| (bytes(m), TEXT)) };
        p.text(pos2(right - COLS[2], mid), Align2::RIGHT_CENTER, t, font, c);

        let sw = Rect::from_center_size(pos2(right - 17.0, mid), vec2(34.0, 18.0));
        let mut t = ui.interact(sw.expand2(vec2(8.0, 6.0)), egui::Id::unique(("schalter", e.id())), if e.lock.is_none() { Sense::click() } else { Sense::hover() });
        let k = ui.ctx().animate_bool(t.id, e.enabled);
        let dim = if e.lock.is_some() { 0.4 } else { 1.0 };
        let track = white(if t.hovered() && e.lock.is_none() { 46 } else { 30 }).lerp_to_gamma(ACCENT, k).gamma_multiply(dim);
        p.rect_filled(sw, 9.0, track);
        if t.has_focus() {
            p.rect_stroke(sw.expand(2.5), 11.0, egui::Stroke::new(1.0, white(200)), egui::StrokeKind::Middle);
        }
        p.circle_filled(pos2(egui::lerp(sw.left() + 9.0..=sw.right() - 9.0, k), mid), 6.5, Color32::WHITE.gamma_multiply(dim));
        t.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, e.lock.is_none(), e.enabled, tf!("{} startet mit Windows", "{} starts with Windows", e.label)));
        if let Some(l) = e.lock {
            t = t.on_hover_text(format!("{} {}", e.label, l.text()));
        }
        if t.clicked() {
            self.switch(e);
        } else if r.clicked() || r.secondary_clicked() {
            if r.secondary_clicked() {
                self.menu = r.interact_pointer_pos();
            }
            if let Some(s) = &mut self.startup {
                s.selected = Some(e.clone());
            }
        }
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &e.label));
        if ui.input(|i| i.pointer.hover_pos()).is_some_and(|m| m.x < end + 25.0) {
            r.on_hover_ui_at_pointer(|ui| {
                ui.set_max_width(460.0);
                ui.label(&e.command);
                if e.also {
                    ui.label(RichText::new(t!("Läuft auch zu anderen Zeiten. Ausschalten stoppt sie ganz.", "Also runs at other times. Turning it off stops it completely.")).color(ACCENT));
                }
            });
        }
    }

    fn switch(&mut self, e: &Entry) {
        let Some(st) = &mut self.startup else { return };
        let r = st.place.set(e, !e.enabled);
        // Immer neu lesen, damit der Schalter zeigt, was wirklich gilt.
        st.entries = st.place.read();
        match r {
            Ok(()) if e.also => self.say(if e.enabled { tf!("{} läuft nicht mehr, auch nicht zu anderen Zeiten", "{} no longer runs, not at other times either", e.label) } else { tf!("{} läuft wieder", "{} runs again", e.label) }, false),
            Ok(()) => self.say(if e.enabled { tf!("{} startet nicht mehr mit Windows", "{} no longer starts with Windows", e.label) } else { tf!("{} startet wieder mit Windows", "{} starts with Windows again", e.label) }, false),
            Err(SetError::Policy) => self.say(tf!("{}: Das legt deine Organisation fest", "{}: Your organization controls this setting", e.label), false),
            Err(SetError::Denied) if e.is_task() => self.say(t!("Diese Aufgabe umzuschalten braucht Administratorrechte", "Switching this task needs administrator rights"), !self.admin),
            Err(SetError::Denied) => self.say(t!("Das gilt für alle Benutzer und braucht Administratorrechte", "This applies to all users and needs administrator rights"), !self.admin),
            Err(SetError::Failed) => self.say(tf!("{} ließ sich nicht umschalten", "{} could not be switched", e.label), false),
        }
    }
}
