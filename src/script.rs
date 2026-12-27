//! Nur in Debug-Builds: Bedienung per Drehbuch und Bilder aus dem Fenster selbst,
//! damit sich die Oberfläche ohne Maus und auch bei gesperrtem PC prüfen lässt.
//! `--drehbuch=6:klick 100 200;8:bild C:/x.bmp;9:text abc;10:taste Entf;12:ende`

use std::time::Instant;

use eframe::egui::{self, Event, PointerButton, pos2};

pub struct Script {
    steps: Vec<(f32, String)>,
    start: Instant,
    up: Option<egui::Pos2>,
}

pub fn active() -> bool {
    std::env::args().any(|a| a.starts_with("--drehbuch="))
}

impl Script {
    pub fn from_args() -> Self {
        let text = std::env::args().find_map(|a| a.strip_prefix("--drehbuch=").map(str::to_string)).unwrap_or_default();
        let steps = text.split(';').filter_map(|s| s.split_once(':')).filter_map(|(t, c)| Some((t.trim().parse().ok()?, c.to_string()))).collect();
        Script { steps, start: Instant::now(), up: None }
    }

    pub fn tick(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        if self.steps.is_empty() && self.up.is_none() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(30));
        // Auch zeichnen, wenn das Fenster verdeckt oder der PC gesperrt ist.
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaintWhileHidden);
        let button = |pos, pressed| Event::PointerButton { pos, button: PointerButton::Primary, pressed, modifiers: Default::default() };
        if let Some(p) = self.up.take() {
            raw.events.push(button(p, false));
            return;
        }
        if self.steps.first().is_none_or(|s| s.0 > self.start.elapsed().as_secs_f32()) {
            return;
        }
        let (_, cmd) = self.steps.remove(0);
        let (verb, rest) = cmd.split_once(' ').unwrap_or((&cmd, ""));
        let point = || {
            let mut n = rest.split(' ').map(|x| x.parse::<f32>().unwrap());
            pos2(n.next().unwrap(), n.next().unwrap())
        };
        match verb {
            "maus" => raw.events.push(Event::PointerMoved(point())),
            "klick" => {
                raw.events.extend([Event::PointerMoved(point()), button(point(), true)]);
                self.up = Some(point());
            }
            "fenster" => ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(point().to_vec2())),
            "rechts" => {
                let b = |pressed| Event::PointerButton { pos: point(), button: PointerButton::Secondary, pressed, modifiers: Default::default() };
                raw.events.extend([Event::PointerMoved(point()), b(true), b(false)]);
            }
            "text" => raw.events.push(Event::Text(rest.into())),
            "taste" => {
                let key = egui::Key::from_name(rest).unwrap();
                raw.events.extend([true, false].map(|pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }));
            }
            "bild" => {
                let file = rest.to_string();
                ctx.request_screenshot(move |i| std::fs::write(file, bmp(&i)).unwrap());
            }
            "zu" => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
            _ => crate::tray::quit(ctx),
        }
    }
}

fn bmp(i: &egui::ColorImage) -> Vec<u8> {
    let (w, h) = (i.resolution()[0], i.resolution()[1]);
    let mut o = Vec::with_capacity(54 + w * h * 4);
    o.extend(b"BM");
    for v in [(54 + w * h * 4) as u32, 0, 54, 40, w as u32, (h as i32).wrapping_neg() as u32, 1 | 32 << 16, 0, 0, 0, 0, 0, 0] {
        o.extend(v.to_le_bytes());
    }
    i.pixels().iter().for_each(|p| o.extend([p.b(), p.g(), p.r(), 255]));
    o
}
