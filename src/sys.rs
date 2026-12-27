//! Rohdaten von Windows. Die Prozessliste kommt aus einer einzigen Abfrage,
//! ohne einzelne Prozesse zu öffnen: Das ist schnell und fasst weder
//! Virenschutz noch Anti-Cheat an.

use std::ffi::c_void;
use std::path::Path;

use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{FreeMibTable, GetIfTable2, MIB_IF_TABLE2};
use windows::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, QueryDosDeviceW, VerQueryValueW};
use windows::Win32::System::SystemInformation::{GetSystemInfo, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO};
use windows::Win32::System::Threading::{
    GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, TerminateProcess,
    WaitForSingleObject,
};
use windows::core::{BOOL, HSTRING, w};

/// Stand eines Prozesses zum Zeitpunkt der Abfrage.
#[derive(Clone, Debug, PartialEq)]
pub struct RawProc {
    pub pid: u32,
    /// Unterscheidet Prozesse, wenn Windows eine Nummer neu vergibt.
    pub created: i64,
    pub name: String,
    pub session: u32,
    /// Rechenzeit in 100-ns-Schritten
    pub cpu: i64,
    /// Nur diesem Prozess gehörender Arbeitsspeicher, wie im Windows-Taskmanager
    pub mem: u64,
    /// Gelesene und geschriebene Bytes seit dem Start
    pub io: i64,
}

#[repr(C)]
struct UnicodeString {
    len: u16,
    max: u16,
    buf: *mut u16,
}

/// SYSTEM_PROCESS_INFORMATION (x64)
#[repr(C)]
struct Spi {
    next: u32,
    threads: u32,
    ws_private: i64,
    hard_faults: u32,
    threads_peak: u32,
    cycles: u64,
    created: i64,
    user: i64,
    kernel: i64,
    name: UnicodeString,
    priority: i32,
    pid: usize,
    parent: usize,
    handles: u32,
    session: u32,
    key: usize,
    peak_virtual: usize,
    virt: usize,
    faults: u32,
    peak_ws: usize,
    ws: usize,
    quota: [usize; 4],
    pagefile: usize,
    peak_pagefile: usize,
    private: usize,
    ops: [i64; 3],
    read: i64,
    write: i64,
    other: i64,
}

const PROCESSES: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(5);
const PROCESS_PATH: SYSTEM_INFORMATION_CLASS = SYSTEM_INFORMATION_CLASS(88);

/// Alle Prozesse; `buf` wird zwischen den Aufrufen wiederverwendet.
/// Prozess 0 ist die Leerlaufzeit.
pub fn processes(buf: &mut Vec<u64>) -> Option<Vec<RawProc>> {
    if buf.is_empty() {
        buf.resize(64 * 1024, 0);
    }
    loop {
        let mut need = 0u32;
        let r = unsafe { NtQuerySystemInformation(PROCESSES, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut need) };
        if r.0 as u32 == 0xC000_0004 {
            // Puffer zu klein
            let len = (need as usize / 8 + 8192).max(buf.len() + 8192);
            buf.resize(len, 0);
            continue;
        }
        if r.is_err() {
            return None;
        }
        break;
    }
    let mut out = Vec::with_capacity(400);
    let mut p = buf.as_ptr().cast::<u8>();
    loop {
        // SAFETY: Windows verkettet die Einträge über `next` innerhalb des Puffers.
        let s = unsafe { &*p.cast::<Spi>() };
        let name = if s.name.buf.is_null() {
            if s.pid == 0 { "Leerlauf".into() } else { "System".into() }
        } else {
            String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(s.name.buf, s.name.len as usize / 2) })
        };
        out.push(RawProc {
            pid: s.pid as u32,
            created: s.created,
            name,
            session: s.session,
            cpu: s.user + s.kernel,
            mem: s.ws_private.max(0) as u64,
            io: s.read + s.write,
        });
        if s.next == 0 {
            return Some(out);
        }
        p = unsafe { p.add(s.next as usize) };
    }
}

/// Programmdatei eines Prozesses, ebenfalls ohne ihn zu öffnen.
pub fn path_of(pid: u32, drives: &[(String, String)]) -> Option<String> {
    #[repr(C)]
    struct Query {
        pid: usize,
        name: UnicodeString,
    }
    let mut text = vec![0u16; 1024];
    let mut q = Query { pid: pid as usize, name: UnicodeString { len: 0, max: (text.len() * 2) as u16, buf: text.as_mut_ptr() } };
    let r = unsafe { NtQuerySystemInformation(PROCESS_PATH, (&raw mut q).cast(), size_of::<Query>() as u32, std::ptr::null_mut()) };
    if r.is_err() || q.name.len == 0 {
        return None;
    }
    dos_path(&String::from_utf16_lossy(&text[..q.name.len as usize / 2]), drives)
}

fn dos_path(native: &str, drives: &[(String, String)]) -> Option<String> {
    drives.iter().find_map(|(device, letter)| {
        let rest = native.strip_prefix(device.as_str())?;
        rest.starts_with('\\').then(|| format!("{letter}{rest}"))
    })
}

/// (`\Device\HarddiskVolume3`, `C:`) für alle Laufwerke
pub fn drives() -> Vec<(String, String)> {
    let mut out = Vec::new();
    for c in b'A'..=b'Z' {
        let letter = format!("{}:", c as char);
        let mut t = [0u16; 512];
        if unsafe { QueryDosDeviceW(&HSTRING::from(&letter), Some(&mut t)) } > 0 {
            let end = t.iter().position(|x| *x == 0).unwrap_or(0);
            out.push((String::from_utf16_lossy(&t[..end]), letter));
        }
    }
    out
}

pub fn cpu_count() -> u32 {
    let mut i = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut i) };
    i.dwNumberOfProcessors.max(1)
}

/// (belegt, gesamt) in Bytes
pub fn memory() -> (u64, u64) {
    let mut m = MEMORYSTATUSEX { dwLength: size_of::<MEMORYSTATUSEX>() as u32, ..Default::default() };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    (m.ullTotalPhys - m.ullAvailPhys, m.ullTotalPhys)
}

/// Bytes, die alle echten Netzwerkkarten bisher übertragen haben
pub fn network() -> u64 {
    let mut t: *mut MIB_IF_TABLE2 = std::ptr::null_mut();
    unsafe {
        if GetIfTable2(&mut t).is_err() || t.is_null() {
            return 0;
        }
        let rows = std::slice::from_raw_parts((*t).Table.as_ptr(), (*t).NumEntries as usize);
        // Bit 0: Hardware, Bit 1: Filter (zählt dieselben Daten noch einmal)
        let sum = rows.iter().filter(|r| r.InterfaceAndOperStatusFlags._bitfield & 3 == 1).map(|r| r.InOctets + r.OutOctets).sum();
        FreeMibTable(t.cast());
        sum
    }
}

/// Anzeigename aus den Versionsinfos der Programmdatei
pub fn description(path: &Path) -> Option<String> {
    let file = HSTRING::from(path.as_os_str());
    unsafe {
        let size = GetFileVersionInfoSizeW(&file, None);
        if size == 0 {
            return None;
        }
        let mut data = vec![0u8; size as usize];
        GetFileVersionInfoW(&file, None, size, data.as_mut_ptr().cast()).ok()?;
        let mut p: *mut c_void = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(data.as_ptr().cast(), w!("\\VarFileInfo\\Translation"), &mut p, &mut len).as_bool() || len < 4 {
            return None;
        }
        let lang = *p.cast::<[u16; 2]>();
        let key = HSTRING::from(format!("\\StringFileInfo\\{:04x}{:04x}\\FileDescription", lang[0], lang[1]));
        if !VerQueryValueW(data.as_ptr().cast(), &key, &mut p, &mut len).as_bool() || len < 2 {
            return None;
        }
        let s = String::from_utf16_lossy(std::slice::from_raw_parts(p.cast::<u16>(), len as usize));
        let s = s.trim_matches(|c: char| c == '\0' || c.is_whitespace()).to_string();
        (!s.is_empty()).then_some(s)
    }
}

/// Öffnet das Windows-Fenster „Eigenschaften“ zu einer Datei.
pub fn properties(path: &Path) -> bool {
    use windows::Win32::UI::Shell::{SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW};
    let file = HSTRING::from(path.as_os_str());
    let mut i = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_INVOKEIDLIST,
        lpVerb: w!("properties"),
        lpFile: windows::core::PCWSTR(file.as_ptr()),
        nShow: 1,
        ..Default::default()
    };
    unsafe { ShellExecuteExW(&mut i) }.is_ok()
}

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum KillError {
    /// Schon beendet, oder die Nummer gehört inzwischen einem anderen Prozess
    Gone,
    /// Windows würde ohne diesen Prozess abstürzen
    Critical,
    Denied,
}

struct Owned(HANDLE);
impl Drop for Owned {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Beendet genau den Prozess, der in der Liste stand.
pub fn kill(pid: u32, created: i64) -> Result<(), KillError> {
    unsafe {
        let h = match OpenProcess(PROCESS_TERMINATE | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
            Ok(h) => Owned(h),
            // ERROR_INVALID_PARAMETER: Prozess gibt es nicht mehr
            Err(e) if e.code().0 as u32 == 0x8007_0057 => return Err(KillError::Gone),
            Err(_) => return Err(KillError::Denied),
        };
        let mut t = [FILETIME::default(); 4];
        let [c, e, k, u] = &mut t;
        GetProcessTimes(h.0, c, e, k, u).map_err(|_| KillError::Denied)?;
        if ((c.dwHighDateTime as i64) << 32 | c.dwLowDateTime as i64) != created {
            return Err(KillError::Gone);
        }
        let mut critical = BOOL(0);
        IsProcessCritical(h.0, &mut critical).map_err(|_| KillError::Denied)?;
        if critical.as_bool() {
            return Err(KillError::Critical);
        }
        TerminateProcess(h.0, 1).map_err(|_| KillError::Denied)
    }
}

/// Öffnet eine Internetseite. Über den Explorer, damit der Browser auch dann
/// ohne Adminrechte startet, wenn FerroTasks welche hat.
pub fn open_page(url: &str) {
    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
}

/// Wartet höchstens `ms`, bis ein Prozess beendet ist.
pub fn wait_for(pid: u32, ms: u32) {
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) {
            WaitForSingleObject(Owned(h).0, ms);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_itself() {
        assert_eq!(size_of::<Spi>(), 256);
        let mut buf = Vec::new();
        let me = std::process::id();
        let list = processes(&mut buf).unwrap();
        let p = list.iter().find(|p| p.pid == me).unwrap();
        let exe = std::env::current_exe().unwrap();
        assert_eq!(p.name.to_lowercase(), exe.file_name().unwrap().to_string_lossy().to_lowercase());
        assert!(p.mem > 100_000 && p.mem < 4_000_000_000);
        assert_eq!(path_of(me, &drives()).unwrap().to_lowercase(), exe.to_string_lossy().to_lowercase());
        assert!(list.iter().any(|p| p.pid == 0) && list.len() > 20);
    }

    #[test]
    fn device_names() {
        let d = vec![(r"\Device\HarddiskVolume1".into(), "C:".into()), (r"\Device\HarddiskVolume12".into(), "F:".into())];
        assert_eq!(dos_path(r"\Device\HarddiskVolume12\a\b.exe", &d).unwrap(), r"F:\a\b.exe");
        assert_eq!(dos_path(r"\Device\Mup\server\x.exe", &d), None);
    }

    #[test]
    fn kills_only_the_listed_process() {
        let mut child = std::process::Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let list = processes(&mut Vec::new()).unwrap();
        let p = list.iter().find(|p| p.pid == child.id()).unwrap();
        // Gleiche Nummer, andere Startzeit: muss verschont bleiben.
        assert_eq!(kill(p.pid, p.created + 1), Err(KillError::Gone));
        assert!(child.try_wait().unwrap().is_none());
        assert_eq!(kill(p.pid, p.created), Ok(()));
        assert_eq!(child.wait().unwrap().code(), Some(1));
    }
}
