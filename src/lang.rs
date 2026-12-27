//! Sprache der Oberfläche: Deutsch oder Englisch. Beide Texte stehen im Code
//! nebeneinander, so fehlt nie eine Übersetzung.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static ENGLISH: AtomicBool = AtomicBool::new(false);
/// Von Hand gewählt; sonst gilt die Sprache von Windows.
static CHOSEN: AtomicBool = AtomicBool::new(false);

/// Text in der aktuellen Sprache: `t!("deutsch", "englisch")`
macro_rules! t {
    ($de:literal, $en:literal) => {
        if crate::lang::english() { $en } else { $de }
    };
}

/// Wie `format!`, mit einer Vorlage je Sprache
macro_rules! tf {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if crate::lang::english() { format!($en $(, $arg)*) } else { format!($de $(, $arg)*) }
    };
}

pub fn english() -> bool {
    ENGLISH.load(Relaxed)
}

/// Deutsch, wenn Windows deutsch ist, sonst Englisch
pub fn from_windows() {
    const GERMAN: u16 = 7;
    let id = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
    ENGLISH.store(id & 0x3FF != GERMAN, Relaxed);
    // Für Drehbücher, ohne die Einstellung zu speichern
    #[cfg(debug_assertions)]
    if let Ok(l) = std::env::var("FERROTASKS_SPRACHE") {
        ENGLISH.store(l == "en", Relaxed);
    }
}

pub fn choose(english: bool) {
    ENGLISH.store(english, Relaxed);
    CHOSEN.store(true, Relaxed);
}

pub fn load(s: &dyn eframe::Storage) {
    #[cfg(debug_assertions)]
    if std::env::var_os("FERROTASKS_SPRACHE").is_some() {
        return;
    }
    match s.get_string("sprache").as_deref() {
        Some("de") => choose(false),
        Some("en") => choose(true),
        _ => {}
    }
}

pub fn save(s: &mut dyn eframe::Storage) {
    if CHOSEN.load(Relaxed) {
        s.set_string("sprache", if english() { "en" } else { "de" }.into());
    }
}
