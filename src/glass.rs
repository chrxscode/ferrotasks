//! Design „Glas“: dunkles, durchscheinendes Fenster mit eigener Titelleiste und
//! schwebenden Symbolen, übernommen aus FerroFiles.

use eframe::egui::{self, Color32, Mesh, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Dwm::{
    DWMWA_SYSTEMBACKDROP_TYPE, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};

pub const ACCENT: Color32 = Color32::from_rgb(0xFF, 0x93, 0x50);

/// Lässt Windows den Hintergrund unscharf durchscheinen (Windows 11 ab 22H2).
/// `false`: nicht verfügbar, dann muss das Fenster deckend gezeichnet werden.
pub fn enable_blur(hwnd: HWND) -> bool {
    let set = |attr: DWMWINDOWATTRIBUTE, v: i32| unsafe { DwmSetWindowAttribute(hwnd, attr, std::ptr::from_ref(&v).cast(), 4).is_ok() };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
    set(DWMWA_WINDOW_CORNER_PREFERENCE, 2); // rund
    set(DWMWA_SYSTEMBACKDROP_TYPE, 3) // Acryl
}

/// Unter dem Grafikinhalt liegt noch die alte Zeichenfläche von Windows, anfangs
/// hell gefüllt. Schwarz ohne Deckkraft lässt das Glas durch.
pub fn clear_backing(hwnd: HWND) {
    use windows::Win32::Graphics::Gdi::{BLACKNESS, GetDC, PatBlt, ReleaseDC};
    use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
    let mut r = Default::default();
    unsafe {
        if GetClientRect(hwnd, &mut r).is_ok() {
            let dc = GetDC(Some(hwnd));
            let _ = PatBlt(dc, 0, 0, r.right, r.bottom, BLACKNESS);
            ReleaseDC(Some(hwnd), dc);
        }
    }
}

pub fn white(alpha: u8) -> Color32 {
    Color32::from_white_alpha(alpha)
}

/// Dunkle Glasfläche mit zwei weichen Spiegelungen.
pub fn background(p: &Painter, rect: Rect, opacity: f32) {
    p.rect_filled(rect, 0.0, Color32::from_rgba_unmultiplied(9, 9, 11, (opacity * 255.0) as u8));
    let at = |x: f32, y: f32| pos2(rect.left() + rect.width() * x, rect.top() + rect.height() * y);
    sheen(p, [at(-0.1, 0.95), at(0.35, 0.75), at(0.3, 0.1), at(1.05, -0.1)], rect.width() * 0.16, 15);
    sheen(p, [at(0.45, 1.1), at(0.55, 0.6), at(0.85, 0.75), at(1.1, 0.25)], rect.width() * 0.12, 11);
}

/// Band entlang einer Bézier-Kurve: feine Lichtkante, dahinter auslaufender Schimmer.
fn sheen(p: &Painter, c: [Pos2; 4], width: f32, alpha: u8) {
    const N: usize = 48;
    let point = |t: f32| {
        let u = 1.0 - t;
        (c[0].to_vec2() * (u * u * u) + c[1].to_vec2() * (3.0 * u * u * t) + c[2].to_vec2() * (3.0 * u * t * t) + c[3].to_vec2() * (t * t * t)).to_pos2()
    };
    let mut mesh = Mesh::default();
    for i in 0..=N {
        let t = i as f32 / N as f32;
        let dir = (point((t + 0.01).min(1.0)) - point((t - 0.01).max(0.0))).normalized();
        let a = point(t);
        // In der Mitte am hellsten, an den Enden ausgeblendet
        let fade = (t * std::f32::consts::PI).sin();
        for (off, k) in [(-1.2, 0.0), (0.0, 2.4), (1.2, 1.0), (width, 0.0)] {
            mesh.colored_vertex(a + dir.rot90() * off, white((alpha as f32 * fade * k) as u8));
        }
        if i > 0 {
            let b = (i as u32) * 4;
            for k in 0..3 {
                mesh.add_triangle(b - 4 + k, b - 3 + k, b + k);
                mesh.add_triangle(b - 3 + k, b + k, b + 1 + k);
            }
        }
    }
    p.add(Shape::mesh(mesh));
}

#[derive(Clone, Copy, PartialEq)]
pub enum Icon {
    Folder,
    Minus,
    Square,
    Restore,
    Close,
    Pulse,
    Cpu,
    Memory,
    Lock,
    Stop,
    Play,
    Chevron,
    ChevronDown,
    Program,
    Copy,
    Check,
    Empty,
    Info,
    Power,
    Gpu,
    Services,
    Windows,
    Reload,
}

/// Zeichnet ein Liniensymbol (Raster 24 × 24) in `rect`.
pub fn paint_icon(p: &Painter, rect: Rect, icon: Icon, color: Color32) {
    let s = rect.width() / 24.0;
    let stroke = Stroke::new((1.7 * s).max(1.1), color);
    let at = |x: f32, y: f32| rect.min + vec2(x, y) * s;
    let line = |pts: &[(f32, f32)]| {
        p.add(Shape::line(pts.iter().map(|(x, y)| at(*x, *y)).collect(), stroke));
    };
    let frame = |a: f32, b: f32, c: f32, d: f32, r: f32| {
        p.rect_stroke(Rect::from_min_max(at(a, b), at(c, d)), r * s, stroke, StrokeKind::Middle);
    };
    match icon {
        Icon::Folder => line(&[(12.0, 8.0), (20.0, 8.0), (21.0, 9.0), (21.0, 18.0), (20.0, 19.0), (4.0, 19.0), (3.0, 18.0), (3.0, 6.0), (4.0, 5.0), (9.5, 5.0), (12.0, 8.0)]),
        Icon::Minus => line(&[(6.0, 12.0), (18.0, 12.0)]),
        Icon::Square => frame(6.0, 6.0, 18.0, 18.0, 1.5),
        Icon::Restore => {
            frame(5.0, 8.0, 16.0, 19.0, 1.5);
            line(&[(8.0, 5.0), (19.0, 5.0), (19.0, 16.0)]);
        }
        Icon::Close => {
            line(&[(6.0, 6.0), (18.0, 18.0)]);
            line(&[(18.0, 6.0), (6.0, 18.0)]);
        }
        Icon::Pulse => line(&[(2.0, 13.0), (7.0, 13.0), (10.0, 4.0), (14.0, 20.0), (17.0, 13.0), (22.0, 13.0)]),
        Icon::Cpu => {
            frame(6.0, 6.0, 18.0, 18.0, 1.5);
            frame(9.5, 9.5, 14.5, 14.5, 0.5);
            for x in [9.0, 15.0] {
                line(&[(x, 3.0), (x, 6.0)]);
                line(&[(x, 18.0), (x, 21.0)]);
                line(&[(3.0, x), (6.0, x)]);
                line(&[(18.0, x), (21.0, x)]);
            }
        }
        Icon::Memory => {
            frame(3.0, 7.0, 21.0, 16.0, 1.5);
            for x in [7.0, 12.0, 17.0] {
                line(&[(x, 10.0), (x, 13.0)]);
                line(&[(x, 16.0), (x, 19.0)]);
            }
        }
        Icon::Lock => {
            frame(5.5, 11.0, 18.5, 20.0, 2.0);
            line(&[(8.5, 11.0), (8.5, 7.5), (10.0, 5.0), (12.0, 4.3), (14.0, 5.0), (15.5, 7.5), (15.5, 11.0)]);
        }
        Icon::Stop => frame(6.0, 6.0, 18.0, 18.0, 2.0),
        Icon::Play => line(&[(7.5, 5.0), (18.5, 12.0), (7.5, 19.0), (7.5, 5.0)]),
        Icon::Chevron => line(&[(9.0, 6.0), (15.0, 12.0), (9.0, 18.0)]),
        Icon::ChevronDown => line(&[(6.0, 9.0), (12.0, 15.0), (18.0, 9.0)]),
        Icon::Power => {
            line(&[(12.0, 3.0), (12.0, 11.0)]);
            line(&[(8.0, 5.5), (5.5, 8.0), (4.5, 12.0), (5.5, 16.0), (8.3, 18.7), (12.0, 19.8), (15.7, 18.7), (18.5, 16.0), (19.5, 12.0), (18.5, 8.0), (16.0, 5.5)]);
        }
        Icon::Gpu => {
            frame(3.0, 6.0, 21.0, 16.0, 1.5);
            frame(9.0, 8.5, 15.0, 13.5, 2.5);
            line(&[(6.0, 16.0), (6.0, 19.0), (14.0, 19.0), (14.0, 16.0)]);
        }
        Icon::Services => {
            for y in [4.0, 10.0, 16.0] {
                frame(4.0, y, 20.0, y + 4.0, 1.0);
                line(&[(7.0, y + 2.0), (9.0, y + 2.0)]);
            }
        }
        Icon::Windows => {
            for (x, y) in [(4.5, 4.5), (13.0, 4.5), (4.5, 13.0), (13.0, 13.0)] {
                frame(x, y, x + 6.5, y + 6.5, 0.5);
            }
        }
        Icon::Reload => {
            line(&[(19.0, 8.0), (16.5, 5.6), (13.0, 4.5), (9.0, 5.1), (5.8, 7.8), (4.5, 12.0), (5.8, 16.2), (9.0, 18.9), (13.0, 19.5), (16.8, 18.2), (19.2, 15.0)]);
            line(&[(19.5, 3.5), (19.5, 8.5), (14.5, 8.5)]);
        }
        Icon::Empty => {}
        Icon::Check => line(&[(5.0, 12.5), (10.0, 17.5), (19.0, 7.0)]),
        Icon::Copy => {
            frame(8.5, 8.5, 19.5, 19.5, 2.0);
            line(&[(15.5, 5.0), (15.5, 4.5), (4.5, 4.5), (4.5, 15.5), (5.0, 15.5)]);
        }
        Icon::Info => {
            frame(4.0, 4.0, 20.0, 20.0, 8.0);
            line(&[(12.0, 11.0), (12.0, 16.0)]);
            line(&[(12.0, 7.6), (12.0, 8.2)]);
        }
        Icon::Program => {
            frame(4.0, 5.0, 20.0, 19.0, 2.0);
            line(&[(4.0, 9.0), (20.0, 9.0)]);
        }
    }
}

/// In Ruhe unsichtbar, beim Darüberfahren und Klicken leicht hervorgehoben.
/// Zeile in einem Rechtsklick-Menü; `true`, wenn sie gewählt wurde.
pub fn menu_item(ui: &mut Ui, icon: Icon, text: &str, enabled: bool) -> bool {
    let (rect, r) = ui.allocate_exact_size(vec2(210.0, 30.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        highlight(ui, &r);
    }
    let c = Rect::from_center_size(pos2(rect.left() + 17.0, rect.center().y), Vec2::splat(17.0));
    paint_icon(ui.painter(), c, icon, white(if enabled { 165 } else { 70 }));
    let color = if enabled { white(225) } else { white(85) };
    ui.painter().text(pos2(rect.left() + 34.0, rect.center().y), egui::Align2::LEFT_CENTER, text, egui::TextStyle::Body.resolve(ui.style()), color);
    describe(&r, enabled, false, text);
    r.clicked()
}

fn highlight(ui: &Ui, r: &Response) {
    let (fill, line) = if r.is_pointer_button_down_on() {
        (30, 62)
    } else if r.hovered() || r.has_focus() {
        (16, 30)
    } else {
        return;
    };
    ui.painter().rect(r.rect, 8.0, white(fill), Stroke::new(1.0, white(line)), StrokeKind::Inside);
}

fn describe(r: &Response, enabled: bool, selected: bool, text: &str) {
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, selected, text));
}

/// Schwebendes Symbol; der Name erscheint als Hinweis. `on` = eingeschaltet (orange).
pub fn icon_button(ui: &mut Ui, icon: Icon, name: &str, enabled: bool, on: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::splat(32.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        highlight(ui, &r);
    }
    let color = match (enabled, on) {
        (false, _) => white(70),
        (_, true) => ACCENT,
        _ if r.hovered() => Color32::WHITE,
        _ => white(200),
    };
    paint_icon(ui.painter(), Rect::from_center_size(rect.center(), Vec2::splat(18.0)), icon, color);
    describe(&r, enabled, on, name);
    r.on_hover_text(name)
}

/// Schwebender Eintrag mit Symbol und Text für Seitenleiste, Tabs und Menüs.
pub fn item(ui: &mut Ui, icon: Icon, text: &str, selected: bool, enabled: bool) -> Response {
    let font = egui::TextStyle::Body.resolve(ui.style());
    let color = if !enabled { white(85) } else if selected { Color32::WHITE } else { white(215) };
    let want = ui.painter().layout_no_wrap(text.to_owned(), font.clone(), color).size().x;
    let w = want + 44.0;
    let (rect, r) = ui.allocate_exact_size(vec2(w, 32.0), if enabled { Sense::click() } else { Sense::hover() });
    if enabled {
        highlight(ui, &r);
    }
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(w - 42.0);
    let galley = ui.painter().layout_job(job);
    let c = Rect::from_center_size(pos2(rect.left() + 18.0, rect.center().y), Vec2::splat(18.0));
    paint_icon(ui.painter(), c, icon, if !enabled { white(70) } else if selected { ACCENT } else { white(165) });
    ui.painter().galley(pos2(rect.left() + 34.0, rect.center().y - galley.size().y / 2.0), galley, color);
    describe(&r, enabled, selected, text);
    r
}
