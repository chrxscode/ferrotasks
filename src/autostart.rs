//! Was mit Windows startet, und ob es das darf.
//!
//! Ein- und ausgeschaltet wird wie im Windows-Taskmanager über
//! `StartupApproved`: Der Eintrag selbst bleibt unangetastet, es ändert sich
//! nur ein Merker. Beide Programme zeigen deshalb immer denselben Stand.
//! Store-Apps und geplante Aufgaben stehen in `autostart_more`.

use std::path::{Path, PathBuf};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SUCCESS};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY, REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_OPTION_NON_VOLATILE, REG_QWORD, REG_SZ, REG_VALUE_TYPE,
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyValueW, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetKeyValueW, RegSetValueExW,
};
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::core::{HSTRING, PWSTR};

use crate::autostart_more as more;
use crate::monitor::{self, Lock};
use crate::sys;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Source {
    Run,
    /// 32-Bit-Programme, nur für alle Benutzer
    Run32,
    Folder,
    Store,
    Task,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Name in Windows (Registrierung oder Dateiname)
    key: String,
    pub label: String,
    /// Was genau gestartet wird
    pub command: String,
    pub path: Option<PathBuf>,
    /// Das Programm dazu gibt es nicht mehr.
    pub missing: bool,
    /// Gilt für alle Benutzer; ändern dürfen das nur Administratoren.
    pub everyone: bool,
    source: Source,
    pub enabled: bool,
    pub lock: Option<Lock>,
    /// Aufgabe, die nicht nur beim Anmelden läuft
    pub also: bool,
}

impl Entry {
    /// Eindeutig innerhalb der Liste
    pub fn id(&self) -> String {
        format!("{:?} {} {}", self.source, self.everyone, self.key)
    }

    pub fn kind(&self) -> &'static str {
        match self.source {
            Source::Store => t!("Store-App", "Store app"),
            Source::Task => t!("Aufgabe", "Task"),
            _ => t!("Programm", "Program"),
        }
    }

    pub fn is_task(&self) -> bool {
        self.source == Source::Task
    }

    /// Derselbe Eintrag, auch wenn er inzwischen umgeschaltet wurde
    pub fn same(&self, o: &Entry) -> bool {
        (&self.key, self.everyone, self.source) == (&o.key, o.everyone, o.source)
    }
}

/// Wo gelesen wird; Tests nehmen einen eigenen Bereich.
#[derive(Clone)]
pub struct Place {
    user: (HKEY, String),
    machine: (HKEY, String),
    user_folder: Option<PathBuf>,
    common_folder: Option<PathBuf>,
    /// Auch geplante Aufgaben zeigen; einen Übungsbereich gibt es dafür nicht.
    tasks: bool,
}

// SAFETY: enthält nur die festen, prozessweiten Wurzelschlüssel.
unsafe impl Send for Place {}

impl Place {
    pub fn windows() -> Self {
        let folder = |var: &str| Some(PathBuf::from(std::env::var_os(var)?).join(r"Microsoft\Windows\Start Menu\Programs\Startup"));
        Place {
            user: (HKEY_CURRENT_USER, "Software".into()),
            machine: (HKEY_LOCAL_MACHINE, "Software".into()),
            user_folder: folder("APPDATA"),
            common_folder: folder("ProgramData"),
            tasks: true,
        }
    }

    /// Übungsbereich unter HKEY_CURRENT_USER
    #[cfg(debug_assertions)]
    pub fn practice(name: &str) -> Self {
        Place {
            user: (HKEY_CURRENT_USER, format!(r"Software\{name}\Benutzer")),
            machine: (HKEY_CURRENT_USER, format!(r"Software\{name}\Alle")),
            user_folder: None,
            common_folder: None,
            tasks: false,
        }
    }

    fn root(&self, everyone: bool) -> &(HKEY, String) {
        if everyone { &self.machine } else { &self.user }
    }

    pub fn read(&self) -> Vec<Entry> {
        let mut out = Vec::new();
        for (everyone, source) in [(false, Source::Run), (true, Source::Run), (true, Source::Run32)] {
            let (hive, base) = self.root(everyone);
            let wow = if source == Source::Run32 { r"\WOW6432Node" } else { "" };
            let Ok(k) = Key::open(*hive, &format!(r"{base}{wow}\Microsoft\Windows\CurrentVersion\Run")) else { continue };
            for (key, command) in k.texts() {
                // Leere Einträge startet Windows nicht.
                if !command.trim().is_empty() {
                    out.push(self.entry(key, command, everyone, source));
                }
            }
        }
        for (everyone, dir) in [(false, &self.user_folder), (true, &self.common_folder)] {
            let Some(files) = dir.as_ref().and_then(|d| std::fs::read_dir(d).ok()) else { continue };
            for f in files.flatten() {
                let key = f.file_name().to_string_lossy().into_owned();
                if !key.eq_ignore_ascii_case("desktop.ini") && f.path().is_file() {
                    out.push(self.entry(key, f.path().to_string_lossy().into_owned(), everyone, Source::Folder));
                }
            }
        }
        let more = |f: more::Found, source| {
            let exe = f.path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
            let gone = |p: &PathBuf| p.is_absolute() && !p.to_string_lossy().starts_with(r"\\") && !more::in_store(p) && p.symlink_metadata().is_err();
            Entry {
                missing: f.path.as_ref().is_some_and(gone),
                lock: monitor::lock_of(&exe, None, 1, 0),
                key: f.key,
                label: f.label,
                command: f.command,
                path: f.path,
                everyone: f.everyone,
                source,
                enabled: f.enabled,
                also: f.also,
            }
        };
        out.extend(more::store(self.user.0, &self.user.1).into_iter().map(|f| more(f, Source::Store)));
        if self.tasks {
            out.extend(more::tasks().into_iter().map(|f| more(f, Source::Task)));
        }
        out.sort_by_cached_key(|e| e.label.to_lowercase());
        out
    }

    fn entry(&self, key: String, command: String, everyone: bool, source: Source) -> Entry {
        let path = if source == Source::Folder { Some(PathBuf::from(&command)) } else { program(&command) };
        // Netzwerkpfade nicht anfassen, das könnte lange dauern.
        let network = path.as_ref().is_some_and(|p| p.to_string_lossy().starts_with(r"\\"));
        let exe = path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        // Diese starten nur etwas anderes, ihr eigener Name sagt nichts.
        let host = ["rundll32.exe", "cmd.exe", "powershell.exe", "wscript.exe", "cscript.exe", "msiexec.exe", "regsvr32.exe", "mshta.exe", "update.exe"].contains(&exe.as_str());
        let label = match (source, &path) {
            (Source::Folder, Some(p)) => p.file_stem().map(|s| s.to_string_lossy().into_owned()),
            (_, Some(p)) if !host && !network => sys::description(p),
            _ => None,
        };
        let (hive, flags) = self.approved(everyone, source);
        let enabled = Key::open(hive, &flags).ok().and_then(|k| k.bytes(&key)).is_none_or(|b| allowed(&b));
        Entry {
            label: label.unwrap_or_else(|| key.clone()),
            missing: !network && path.as_ref().is_some_and(|p| p.is_absolute() && p.symlink_metadata().is_err()),
            lock: monitor::lock_of(&exe, None, 1, 0),
            key,
            command,
            path,
            everyone,
            source,
            enabled,
            also: false,
        }
    }

    fn approved(&self, everyone: bool, source: Source) -> (HKEY, String) {
        let (hive, base) = self.root(everyone);
        let name = match source {
            Source::Run => "Run",
            Source::Run32 => "Run32",
            Source::Folder => "StartupFolder",
            Source::Store | Source::Task => unreachable!("haben eigene Merker"),
        };
        (*hive, format!(r"{base}\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\{name}"))
    }

    /// Schaltet einen Eintrag und liest zur Kontrolle nach.
    pub fn set(&self, e: &Entry, on: bool) -> Result<(), SetError> {
        match e.source {
            Source::Store => return more::set_store(self.user.0, &self.user.1, &e.key, on),
            Source::Task => return more::set_task(&e.key, on),
            _ => {}
        }
        let (hive, path) = self.approved(e.everyone, e.source);
        let old = Key::open(hive, &path).ok().and_then(|k| k.bytes(&e.key));
        let new = flag(old.as_deref(), on, unsafe { GetSystemTimeAsFileTime() }.into_ticks());
        Key::create(hive, &path)?.set_bytes(&e.key, &new)?;
        let now = Key::open(hive, &path).ok().and_then(|k| k.bytes(&e.key));
        if now.as_deref() == Some(&new[..]) { Ok(()) } else { Err(SetError::Failed) }
    }
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";

fn own_command() -> Option<String> {
    Some(format!("\"{}\" {}", std::env::current_exe().ok()?.display(), crate::tray::ARG))
}

/// Startet diese FerroTasks.exe mit Windows?
pub fn own() -> bool {
    let entry = Key::open(HKEY_CURRENT_USER, RUN).ok().and_then(|k| k.bytes("FerroTasks"));
    let (Some(e), Some(c)) = (entry, own_command()) else { return false };
    let e: Vec<u16> = e.chunks_exact(2).map(|b| u16::from_le_bytes([b[0], b[1]])).collect();
    let off = Key::open(HKEY_CURRENT_USER, RUN_APPROVED).ok().and_then(|k| k.bytes("FerroTasks")).is_some_and(|b| !allowed(&b));
    String::from_utf16_lossy(&e).trim_end_matches('\0').eq_ignore_ascii_case(&c) && !off
}

/// Trägt FerroTasks für den eigenen Benutzer ein oder aus.
pub fn set_own(on: bool) -> Result<(), String> {
    let name = HSTRING::from("FerroTasks");
    let run = HSTRING::from(RUN);
    unsafe {
        // Ein altes „ausgeschaltet“ gilt sonst weiter.
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(RUN_APPROVED), &name);
        if on {
            let c: Vec<u16> = own_command().unwrap_or_default().encode_utf16().chain([0]).collect();
            let _ = RegSetKeyValueW(HKEY_CURRENT_USER, &run, &name, REG_SZ.0, Some(c.as_ptr().cast()), c.len() as u32 * 2);
        } else {
            let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, &run, &name);
        }
    }
    if own() == on { Ok(()) } else { Err(t!("Der Autostart ließ sich nicht ändern", "Couldn’t change the startup entry").into()) }
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum SetError {
    Denied,
    /// Von der Organisation festgelegt
    Policy,
    Failed,
}

trait Ticks {
    fn into_ticks(self) -> u64;
}
impl Ticks for windows::Win32::Foundation::FILETIME {
    fn into_ticks(self) -> u64 {
        (self.dwHighDateTime as u64) << 32 | self.dwLowDateTime as u64
    }
}

/// Ungerade heißt ausgeschaltet.
fn allowed(b: &[u8]) -> bool {
    b.first().is_none_or(|x| x & 1 == 0)
}

/// Merker wie von Windows: erstes Byte der Zustand, beim Ausschalten mit Zeitpunkt.
fn flag(old: Option<&[u8]>, on: bool, now: u64) -> [u8; 12] {
    let state = old.and_then(|b| b.first()).copied().unwrap_or(2);
    let mut b = [0; 12];
    b[0] = if on { state & !1 } else { state | 1 };
    if !on {
        b[4..].copy_from_slice(&now.to_le_bytes());
    }
    b
}

/// Programmdatei aus einer Befehlszeile, auch ohne Anführungszeichen.
pub fn program(command: &str) -> Option<PathBuf> {
    let c = expand(command.trim());
    if let Some(rest) = c.strip_prefix('"') {
        return rest.split('"').next().filter(|p| !p.is_empty()).map(PathBuf::from);
    }
    if !c.starts_with(r"\\") {
        // Wie Windows: das kürzeste Stück bis zu einem Leerzeichen, das es gibt.
        for end in c.match_indices(' ').map(|(i, _)| i).chain([c.len()]) {
            for p in [c[..end].to_string(), format!("{}.exe", &c[..end])] {
                let p = PathBuf::from(p);
                if p.is_absolute() && p.is_file() {
                    return Some(p);
                }
            }
        }
    }
    // Nicht gefunden: bis zum Ende von „.exe“ raten, damit der Name stimmt.
    let end = c.to_ascii_lowercase().find(".exe").map(|i| i + 4).or_else(|| c.find(' ')).unwrap_or(c.len());
    (!c.is_empty()).then(|| PathBuf::from(&c[..end]))
}

fn expand(s: &str) -> String {
    let src = HSTRING::from(s);
    let mut buf = vec![0u16; 4096];
    let n = unsafe { ExpandEnvironmentStringsW(&src, Some(&mut buf)) } as usize;
    if n == 0 || n > buf.len() { s.into() } else { String::from_utf16_lossy(&buf[..n - 1]) }
}

pub struct Key(HKEY);
impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

impl Key {
    pub fn open(hive: HKEY, path: &str) -> Result<Key, SetError> {
        let mut k = HKEY::default();
        let r = unsafe { RegOpenKeyExW(hive, &HSTRING::from(path), None, KEY_READ | KEY_WOW64_64KEY, &mut k) };
        if r == ERROR_SUCCESS { Ok(Key(k)) } else { Err(SetError::Failed) }
    }

    pub fn create(hive: HKEY, path: &str) -> Result<Key, SetError> {
        let mut k = HKEY::default();
        let r = unsafe { RegCreateKeyExW(hive, &HSTRING::from(path), None, None, REG_OPTION_NON_VOLATILE, KEY_SET_VALUE | KEY_WOW64_64KEY, None, &mut k, None) };
        match r {
            ERROR_SUCCESS => Ok(Key(k)),
            ERROR_ACCESS_DENIED => Err(SetError::Denied),
            _ => Err(SetError::Failed),
        }
    }

    /// Alle Textwerte mit Namen
    fn texts(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let mut name = vec![0u16; 16_384];
        let mut data = vec![0u8; 65_536];
        for i in 0.. {
            let (mut n, mut d, mut kind) = (name.len() as u32, data.len() as u32, 0u32);
            let r = unsafe { RegEnumValueW(self.0, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, Some(&mut kind), Some(data.as_mut_ptr()), Some(&mut d)) };
            if r != ERROR_SUCCESS {
                break;
            }
            if kind == REG_SZ.0 || kind == REG_EXPAND_SZ.0 {
                let text: Vec<u16> = data[..d as usize].chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
                out.push((String::from_utf16_lossy(&name[..n as usize]), String::from_utf16_lossy(&text)));
            }
        }
        out
    }

    /// Namen der Unterschlüssel
    pub fn keys(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut name = [0u16; 256];
        for i in 0.. {
            let mut n = name.len() as u32;
            if unsafe { RegEnumKeyExW(self.0, i, Some(PWSTR(name.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            out.push(String::from_utf16_lossy(&name[..n as usize]));
        }
        out
    }

    pub fn number(&self, name: &str) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(name)?.try_into().ok()?))
    }

    pub fn set_number(&self, name: &str, n: u32) -> Result<(), SetError> {
        self.write(name, REG_DWORD, &n.to_le_bytes())
    }

    pub fn set_long(&self, name: &str, n: u64) -> Result<(), SetError> {
        self.write(name, REG_QWORD, &n.to_le_bytes())
    }

    fn bytes(&self, name: &str) -> Option<Vec<u8>> {
        let mut b = vec![0u8; 4096];
        let mut n = b.len() as u32;
        let r = unsafe { RegQueryValueExW(self.0, &HSTRING::from(name), None, None, Some(b.as_mut_ptr()), Some(&mut n)) };
        (r == ERROR_SUCCESS).then(|| b[..n as usize].to_vec())
    }

    fn set_bytes(&self, name: &str, b: &[u8]) -> Result<(), SetError> {
        self.write(name, REG_BINARY, b)
    }

    fn write(&self, name: &str, kind: REG_VALUE_TYPE, b: &[u8]) -> Result<(), SetError> {
        match unsafe { RegSetValueExW(self.0, &HSTRING::from(name), None, kind, Some(b)) } {
            ERROR_SUCCESS => Ok(()),
            ERROR_ACCESS_DENIED => Err(SetError::Denied),
            _ => Err(SetError::Failed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::RegDeleteTreeW;

    #[test]
    fn flags_like_windows() {
        assert!(allowed(&[2, 0]) && allowed(&[6]) && allowed(&[]));
        assert!(!allowed(&[3, 0]) && !allowed(&[7]));
        assert_eq!(flag(None, true, 9), [2, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(flag(Some(&[2; 12]), false, 0x0102), [3, 0, 0, 0, 2, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(flag(Some(&[7; 12]), true, 9)[0], 6);
    }

    #[test]
    fn finds_programs() {
        let p = |s: &str| program(s).unwrap().to_string_lossy().to_lowercase();
        assert_eq!(p(r#""C:\Gibt es nicht\a b.exe" --still"#), r"c:\gibt es nicht\a b.exe");
        assert_eq!(p(r"%SystemRoot%\explorer.exe /x"), r"c:\windows\explorer.exe");
        assert_eq!(p(r"C:\Windows\explorer /x"), r"c:\windows\explorer.exe");
        assert_eq!(p(r"C:\Fehlt hier\x.exe -a"), r"c:\fehlt hier\x.exe");
        assert_eq!(program("  "), None);
    }

    #[test]
    fn switches_only_the_flag() {
        let name = "FerroTasks-Test";
        let place = Place::practice(name);
        let run = r"Software\FerroTasks-Test\Benutzer\Microsoft\Windows\CurrentVersion\Run";
        let text: Vec<u8> = "C:\\Windows\\explorer.exe\0".encode_utf16().flat_map(u16::to_le_bytes).collect();
        let k = Key::create(HKEY_CURRENT_USER, run).unwrap();
        unsafe { RegSetValueExW(k.0, &HSTRING::from("Größe"), None, REG_SZ, Some(&text)) }.ok().unwrap();
        let one = |p: &Place| p.read().into_iter().next().unwrap();
        let e = one(&place);
        assert!(e.enabled && !e.everyone && !e.missing && e.lock == Some(Lock::Windows));
        place.set(&e, false).unwrap();
        let off = one(&place);
        assert!(!off.enabled);
        assert_eq!(off.command, e.command);
        place.set(&off, true).unwrap();
        assert_eq!(one(&place), e);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"Software\{name}"))) }.ok().unwrap();
        assert!(place.read().is_empty());
    }

    #[test]
    fn switches_store_apps() {
        // Eine App, die es auf dem PC gibt, aber mit einem Merker im eigenen Bereich
        let Some(real) = Place::windows().read().into_iter().find(|e| e.source == Source::Store) else { return };
        let name = "FerroTasks-Test-Store";
        let place = Place::practice(name);
        let at = format!(r"Software\{name}\Benutzer\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData\{}", real.key);
        let state = || Key::open(HKEY_CURRENT_USER, &at).unwrap().number("State");
        Key::create(HKEY_CURRENT_USER, &at).unwrap().set_number("State", 2).unwrap();
        let one = || place.read().into_iter().next().unwrap();
        let e = one();
        assert!(e.enabled && e.label == real.label && e.kind() == "Store-App");
        place.set(&e, false).unwrap();
        assert!(!one().enabled && state() == Some(1));
        place.set(&e, true).unwrap();
        assert!(one() == e && state() == Some(2));
        // Vorgaben der Organisation bleiben stehen.
        Key::create(HKEY_CURRENT_USER, &at).unwrap().set_number("State", 4).unwrap();
        assert_eq!(place.set(&e, false), Err(SetError::Policy));
        assert_eq!(state(), Some(4));
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"Software\{name}"))) }.ok().unwrap();
    }

    #[test]
    fn everyone_needs_admin() {
        if crate::elevate::is_admin() {
            return;
        }
        // Scheitert schon beim Öffnen, geschrieben wird nichts.
        let (hive, path) = Place::windows().approved(true, Source::Run);
        assert_eq!(Key::create(hive, &path).err(), Some(SetError::Denied));
    }

    /// Zum Vergleich mit der Registrierung von Hand starten.
    #[test]
    #[ignore = "gibt nur Werte aus"]
    fn print_entries() {
        let t = std::time::Instant::now();
        let l = Place::windows().read();
        println!("{} Einträge in {} ms", l.len(), t.elapsed().as_millis());
        for e in l {
            println!("{}|{}|{}|{}|{}|{}|{:?}|{:?}", e.kind(), e.everyone, if e.enabled { "AN" } else { "AUS" }, e.key, e.label, e.missing, e.lock, e.path);
        }
    }
}
