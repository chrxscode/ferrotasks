//! Symbol neben der Uhr: FerroTasks misst weiter, auch wenn das Fenster zu ist.
//! Dasselbe unsichtbare Hilfsfenster holt ein laufendes FerroTasks nach vorn,
//! wenn es ein zweites Mal gestartet wird.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use eframe::egui;
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Shell::{
    DefSubclassProc, NIF_ICON, NIF_INFO, NIF_MESSAGE, NIF_SHOWTIP, NIF_TIP, NIIF_NONE, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW, SetWindowSubclass, Shell_NotifyIconW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, PCWSTR, w};

use crate::monitor::{Shared, bytes};

const CLASS: PCWSTR = w!("FerroTasksTray");
/// Startet ohne Fenster, nur mit dem Symbol.
pub const ARG: &str = "--hintergrund";
/// Meldung vom Symbol
const ICON: u32 = WM_APP + 1;
/// Von einem zweiten Start: Fenster zeigen
const SHOW: u32 = WM_APP + 2;

/// Beim Schließen des Fensters weiterlaufen?
static ON: AtomicBool = AtomicBool::new(false);
/// Fenster ist zu, es wird nur gemessen.
static HIDDEN: AtomicBool = AtomicBool::new(false);
static QUIT: AtomicBool = AtomicBool::new(false);
/// Der Hinweis auf das Symbol kommt nur beim ersten Mal.
static TOLD: AtomicBool = AtomicBool::new(false);

struct Target {
    main: isize,
    helper: isize,
    /// Windows meldet damit, dass die Taskleiste neu gestartet ist.
    taskbar: u32,
    ctx: egui::Context,
    shared: Shared,
}
static TARGET: OnceLock<Target> = OnceLock::new();

pub fn on() -> bool {
    ON.load(Relaxed)
}

pub fn set(on: bool) {
    ON.store(on, Relaxed);
    icon(if on { NIM_ADD } else { NIM_DELETE }, None);
}

pub fn hidden() -> bool {
    HIDDEN.load(Relaxed)
}

pub fn load(s: &dyn eframe::Storage) {
    ON.store(s.get_string("hintergrund").as_deref() == Some("an"), Relaxed);
    TOLD.store(s.get_string("hintergrund_hinweis").is_some(), Relaxed);
}

pub fn save(s: &mut dyn eframe::Storage) {
    s.set_string("hintergrund", if on() { "an" } else { "aus" }.into());
    if TOLD.load(Relaxed) {
        s.set_string("hintergrund_hinweis", "gezeigt".into());
    }
}

/// Nur dieselbe EXE gilt als dasselbe Programm.
fn title() -> Option<HSTRING> {
    Some(HSTRING::from(std::env::current_exe().ok()?.to_string_lossy().to_lowercase()))
}

/// Läuft FerroTasks schon? Mit `show` kommt dessen Fenster nach vorn.
pub fn running(show: bool) -> bool {
    let Some(title) = title() else { return false };
    unsafe {
        let Ok(h) = FindWindowW(CLASS, &title) else { return false };
        if !show {
            return true;
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = AllowSetForegroundWindow(pid);
        let mut answer = 0;
        let r = SendMessageTimeoutW(h, SHOW, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 3000, Some(&mut answer));
        r.0 != 0 && answer == 1
    }
}

/// Einmal im Thread der Oberfläche aufrufen. `hide`: ohne Fenster starten.
pub fn start(main: HWND, ctx: egui::Context, shared: Shared, hide: bool) {
    let Some(title) = title() else { return };
    if hide {
        ON.store(true, Relaxed);
        HIDDEN.store(true, Relaxed);
    }
    unsafe {
        // eframe zeigt das Fenster nach dem ersten Bild immer. Das hält diese
        // Unterklasse auf, sonst stünde es nach dem Anmelden doch da.
        let _ = SetWindowSubclass(main, Some(stay_hidden), 1, 0);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), lpszClassName: CLASS, ..Default::default() });
        // Kein reines Nachrichtenfenster, denn das bekäme „TaskbarCreated“ nicht.
        let Ok(helper) = CreateWindowExW(WS_EX_TOOLWINDOW, CLASS, &title, WS_POPUP, 0, 0, 0, 0, None, None, None, None) else { return };
        let taskbar = RegisterWindowMessageW(w!("TaskbarCreated"));
        // Als Administrator kämen diese beiden sonst nicht an.
        for m in [SHOW, taskbar] {
            let _ = ChangeWindowMessageFilterEx(helper, m, MSGFLT_ALLOW, None);
        }
        let _ = TARGET.set(Target { main: main.0 as isize, helper: helper.0 as isize, taskbar, ctx, shared });
    }
    if on() {
        icon(NIM_ADD, None);
    }
}

/// Das Fenster soll zugehen. `true`: Es wurde nur versteckt.
pub fn close() -> bool {
    let Some(t) = TARGET.get().filter(|_| on() && !QUIT.load(Relaxed)) else { return false };
    HIDDEN.store(true, Relaxed);
    let _ = unsafe { ShowWindow(HWND(t.main as *mut _), SW_HIDE) };
    if !TOLD.swap(true, Relaxed) {
        icon(NIM_MODIFY, Some(t!("FerroTasks läuft hier weiter. Beenden geht mit einem Rechtsklick auf das Symbol.", "FerroTasks keeps running here. Right-click the icon to quit.")));
    }
    true
}

/// Wirklich beenden, auch wenn FerroTasks im Hintergrund weiterlaufen soll
pub fn quit(ctx: &egui::Context) {
    QUIT.store(true, Relaxed);
    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    ctx.request_repaint();
}

/// Vor dem Ende, sonst bliebe das Symbol stehen, bis die Maus darüberfährt.
pub fn remove() {
    icon(NIM_DELETE, None);
}

fn show(t: &Target) {
    HIDDEN.store(false, Relaxed);
    let main = HWND(t.main as *mut _);
    unsafe {
        let _ = ShowWindow(main, if IsIconic(main).as_bool() { SW_RESTORE } else { SW_SHOW });
        let _ = SetForegroundWindow(main);
    }
    t.ctx.request_repaint();
}

fn put<const N: usize>(to: &mut [u16; N], text: &str) {
    let mut n = 0;
    for c in text.chars() {
        let mut b = [0; 2];
        let c = c.encode_utf16(&mut b);
        if n + c.len() >= N {
            break;
        }
        to[n..n + c.len()].copy_from_slice(c);
        n += c.len();
    }
    to[n] = 0;
}

fn icon(what: windows::Win32::UI::Shell::NOTIFY_ICON_MESSAGE, news: Option<&str>) {
    let Some(t) = TARGET.get() else { return };
    let mut d = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: HWND(t.helper as *mut _), uID: 1, ..Default::default() };
    if what != NIM_DELETE {
        d.uFlags = NIF_MESSAGE | NIF_TIP | NIF_SHOWTIP;
        d.uCallbackMessage = ICON;
        put(&mut d.szTip, &tip(t));
    }
    unsafe {
        if what == NIM_ADD {
            let size = GetSystemMetrics(SM_CXSMICON);
            // winresource legt das Programmsymbol unter der Nummer 1 ab.
            if let Ok(h) = GetModuleHandleW(None).and_then(|m| LoadImageW(Some(m.into()), PCWSTR(1 as _), IMAGE_ICON, size, size, LR_SHARED)) {
                d.uFlags |= NIF_ICON;
                d.hIcon = HICON(h.0);
            }
        }
        if let Some(n) = news {
            d.uFlags |= NIF_INFO;
            d.dwInfoFlags = NIIF_NONE;
            put(&mut d.szInfo, n);
            put(&mut d.szInfoTitle, "FerroTasks");
        }
        let _ = Shell_NotifyIconW(what, &d);
    }
}

fn tip(t: &Target) -> String {
    let now = t.shared.try_lock().ok().and_then(|s| Some((s.point(None)?.cpu.round(), s.point(None)?.mem)));
    match now {
        Some((cpu, mem)) => tf!("FerroTasks\nProzessor {cpu} %\nSpeicher {}", "FerroTasks\nCPU {cpu}%\nMemory {}", bytes(mem)),
        None => "FerroTasks".into(),
    }
}

fn menu(t: &Target, helper: HWND) {
    unsafe {
        let Ok(m) = CreatePopupMenu() else { return };
        let _ = AppendMenuW(m, MF_STRING, 1, &HSTRING::from(t!("FerroTasks öffnen", "Open FerroTasks")));
        let _ = AppendMenuW(m, MF_STRING, 2, &HSTRING::from(t!("Beenden", "Quit")));
        let _ = SetMenuDefaultItem(m, 1, 0);
        let mut p = POINT::default();
        let _ = GetCursorPos(&mut p);
        // Ohne das bliebe das Menü offen, wenn man daneben klickt.
        let _ = SetForegroundWindow(helper);
        let r = TrackPopupMenu(m, TPM_RETURNCMD | TPM_NONOTIFY | TPM_RIGHTBUTTON, p.x, p.y, None, helper, None);
        let _ = DestroyMenu(m);
        match r.0 {
            1 => show(t),
            2 => quit(&t.ctx),
            _ => {}
        }
    }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if let Some(t) = TARGET.get() {
        match msg {
            SHOW => {
                show(t);
                return LRESULT(1);
            }
            ICON => {
                match lp.0 as u32 {
                    WM_LBUTTONUP => show(t),
                    WM_RBUTTONUP => menu(t, h),
                    WM_MOUSEMOVE => icon(NIM_MODIFY, None),
                    _ => {}
                }
                return LRESULT(0);
            }
            m if m == t.taskbar && on() => icon(NIM_ADD, None),
            _ => {}
        }
    }
    unsafe { DefWindowProcW(h, msg, wp, lp) }
}

unsafe extern "system" fn stay_hidden(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    unsafe {
        if hidden() && lp.0 != 0 {
            if msg == WM_WINDOWPOSCHANGING {
                (*(lp.0 as *mut WINDOWPOS)).flags &= !SWP_SHOWWINDOW;
            } else if msg == WM_STYLECHANGING && wp.0 as i32 == GWL_STYLE.0 {
                // winit setzt „sichtbar“ zusätzlich direkt im Fensterstil.
                (*(lp.0 as *mut STYLESTRUCT)).styleNew &= !WS_VISIBLE.0;
            }
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_fits_and_ends() {
        let mut b = [7u16; 5];
        put(&mut b, "ab");
        assert_eq!(b[..3], [97, 98, 0]);
        // Zeichen aus zwei Teilen werden nicht zerschnitten.
        put(&mut b, "abc😀");
        assert_eq!(b[..4], [97, 98, 99, 0]);
    }
}
