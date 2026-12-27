//! Windows-Dienste: ansehen, starten und beenden.
//!
//! Dienste, ohne die Windows, der Schutz des PCs oder Anti-Cheat nicht
//! funktionieren, lassen sich hier nicht schalten.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SERVICE_ALREADY_RUNNING, ERROR_SERVICE_DISABLED, ERROR_SERVICE_NOT_ACTIVE};
use windows::Win32::System::Services::{
    ChangeServiceConfig2W, ChangeServiceConfigW, CloseServiceHandle, ControlService, ENUM_SERVICE_STATUS_PROCESSW, ENUM_SERVICE_STATUSW, ENUM_SERVICE_TYPE, EnumDependentServicesW, EnumServicesStatusExW, OpenSCManagerW,
    OpenServiceW, QUERY_SERVICE_CONFIGW, QueryServiceConfig2W, QueryServiceConfigW, QueryServiceStatusEx, SC_ENUM_PROCESS_INFO, SC_HANDLE,
    SC_MANAGER_CONNECT, SC_MANAGER_ENUMERATE_SERVICE, SC_STATUS_PROCESS_INFO, SERVICE_ACCEPT_STOP, SERVICE_ACTIVE, SERVICE_AUTO_START, SERVICE_CHANGE_CONFIG, SERVICE_CONFIG,
    SERVICE_CONFIG_DELAYED_AUTO_START_INFO, SERVICE_CONFIG_DESCRIPTION, SERVICE_CONTROL_STOP, SERVICE_DELAYED_AUTO_START_INFO, SERVICE_DEMAND_START,
    SERVICE_DESCRIPTIONW, SERVICE_DISABLED, SERVICE_ENUMERATE_DEPENDENTS, SERVICE_ERROR, SERVICE_NO_CHANGE, SERVICE_QUERY_CONFIG, SERVICE_QUERY_STATUS, SERVICE_RUNNING, SERVICE_START,
    SERVICE_STATE_ALL, SERVICE_STATUS, SERVICE_STATUS_PROCESS, SERVICE_STOP, SERVICE_STOPPED, SERVICE_WIN32, StartServiceW,
};
use windows::core::{Error, HSTRING, PCWSTR, PWSTR};

use crate::monitor::Lock;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum State {
    Running,
    Busy,
    Stopped,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Start {
    Auto,
    Delayed,
    Manual,
    Disabled,
    Unknown,
}

impl Start {
    pub fn text(self) -> &'static str {
        match self {
            Start::Auto => t!("Automatisch", "Automatic"),
            Start::Delayed => t!("Verzögert", "Delayed"),
            Start::Manual => t!("Bei Bedarf", "On demand"),
            Start::Disabled => t!("Deaktiviert", "Disabled"),
            Start::Unknown => "–",
        }
    }
}

/// Eigenschaften, die sich im Betrieb kaum ändern
#[derive(Clone, Debug, PartialEq)]
struct Config {
    start: Start,
    path: Option<PathBuf>,
    about: String,
    windows: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Service {
    pub name: String,
    pub label: String,
    pub state: State,
    /// Nimmt gerade den Befehl zum Beenden an
    pub stoppable: bool,
    pub pid: u32,
    /// Weitere Dienste laufen im selben Prozess.
    pub shared: bool,
    pub start: Start,
    pub path: Option<PathBuf>,
    pub about: String,
    /// Gehört zu Windows, nicht zu einem installierten Programm
    pub windows: bool,
    pub lock: Option<Lock>,
    /// Windows legt ihn bei jeder Anmeldung neu an, Änderungen gingen verloren.
    pub per_login: bool,
}

pub fn per_login() -> &'static str {
    t!("Windows legt diesen Dienst bei jeder Anmeldung neu an", "Windows creates this service anew at every sign-in")
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Start,
    Stop,
    Restart,
    /// Startart ändern
    Set(Start),
}

#[derive(Default)]
pub struct Shared {
    pub list: Vec<Service>,
    pub loaded: bool,
    /// Dienst, an dem gerade gearbeitet wird
    pub busy: Option<String>,
    /// Ergebnis der letzten Aktion; `true`: es fehlen Adminrechte
    pub result: Option<(String, bool)>,
}

/// Liest im Hintergrund alle zwei Sekunden und führt Aktionen aus, bis es weggeworfen wird.
pub struct Services {
    pub shared: Arc<Mutex<Shared>>,
    send: Sender<(Service, Action)>,
}

impl Services {
    pub fn open(changed: impl Fn() + Send + 'static) -> Self {
        let shared = Arc::new(Mutex::new(Shared::default()));
        let (send, recv) = channel();
        let out = shared.clone();
        std::thread::spawn(move || work(&out, &recv, changed));
        Services { shared, send }
    }

    pub fn run(&self, s: &Service, a: Action) {
        self.shared.lock().unwrap().busy = Some(s.name.clone());
        let _ = self.send.send((s.clone(), a));
    }
}

fn work(out: &Mutex<Shared>, recv: &Receiver<(Service, Action)>, changed: impl Fn()) {
    let mut configs = HashMap::new();
    loop {
        if let Some(l) = read(&mut configs) {
            let mut o = out.lock().unwrap();
            (o.list, o.loaded) = (l, true);
        }
        changed();
        match recv.recv_timeout(Duration::from_secs(2)) {
            Ok((s, a)) => {
                let r = act(&s, a);
                // Die Startart kann sich geändert haben.
                configs.remove(&s.name);
                let done = match a {
                    Action::Start => t!("läuft jetzt", "is running now"),
                    Action::Stop => t!("ist beendet", "has stopped"),
                    Action::Restart => t!("wurde neu gestartet", "was restarted"),
                    Action::Set(Start::Auto) => t!("startet jetzt automatisch", "now starts automatically"),
                    Action::Set(Start::Delayed) => t!("startet jetzt verzögert", "now starts with a delay"),
                    Action::Set(Start::Disabled) => t!("ist jetzt deaktiviert", "is now disabled"),
                    Action::Set(_) => t!("startet jetzt nur bei Bedarf", "now starts only on demand"),
                };
                let mut o = out.lock().unwrap();
                o.busy = None;
                o.result = Some(match r {
                    Ok(()) => (format!("{} {done}", s.label), false),
                    Err(Fail::Denied) if crate::elevate::is_admin() => (tf!("{}: Windows erlaubt das nicht", "{}: Windows does not allow this", s.label), false),
                    Err(Fail::Denied) => (t!("Dienste schalten braucht Administratorrechte", "Controlling services needs administrator rights").into(), true),
                    Err(Fail::Other(t)) => (format!("{}: {t}", s.label), false),
                });
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

#[derive(Debug, PartialEq)]
pub enum Fail {
    Denied,
    Other(String),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        let c = e.code();
        if c == ERROR_ACCESS_DENIED.to_hresult() {
            Fail::Denied
        } else if c == ERROR_SERVICE_DISABLED.to_hresult() {
            Fail::Other(t!("Der Dienst ist deaktiviert", "The service is disabled").into())
        } else {
            Fail::Other(e.message().trim().to_string())
        }
    }
}

struct Handle(SC_HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseServiceHandle(self.0) };
    }
}

fn manager() -> Result<Handle, Fail> {
    Ok(Handle(unsafe { OpenSCManagerW(PCWSTR::null(), PCWSTR::null(), SC_MANAGER_CONNECT | SC_MANAGER_ENUMERATE_SERVICE) }?))
}

fn open(m: &Handle, name: &str, access: u32) -> Result<Handle, Fail> {
    Ok(Handle(unsafe { OpenServiceW(m.0, &HSTRING::from(name), access) }?))
}

fn text(p: PWSTR) -> String {
    // SAFETY: zeigt in den gerade von Windows gefüllten Puffer.
    if p.is_null() { String::new() } else { unsafe { String::from_utf16_lossy(p.as_wide()) } }
}

/// Als Bytes, aber passend ausgerichtet für die Strukturen von Windows
fn as_bytes(b: &mut [u64]) -> &mut [u8] {
    unsafe { std::slice::from_raw_parts_mut(b.as_mut_ptr().cast(), b.len() * 8) }
}

fn read(configs: &mut HashMap<String, Config>) -> Option<Vec<Service>> {
    let m = manager().ok()?;
    let mut buf = vec![0u64; 32 * 1024];
    let mut n = 0u32;
    loop {
        let (mut need, mut resume) = (0u32, 0u32);
        let r = unsafe {
            EnumServicesStatusExW(m.0, SC_ENUM_PROCESS_INFO, SERVICE_WIN32, SERVICE_STATE_ALL, Some(as_bytes(&mut buf)), &mut need, &mut n, Some(&mut resume), PCWSTR::null())
        };
        match r {
            Ok(()) => break,
            // `need` nennt nur den Rest, der nicht mehr hineinpasste.
            Err(_) if need > 0 => buf.resize(buf.len() + need as usize / 8 + 1024, 0),
            Err(_) => return None,
        }
    }
    // SAFETY: Windows hat `n` Einträge an den Anfang des Puffers geschrieben.
    let items = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>(), n as usize) };
    let mut per_pid: HashMap<u32, u32> = HashMap::new();
    items.iter().for_each(|i| *per_pid.entry(i.ServiceStatusProcess.dwProcessId).or_default() += 1);
    let mut list: Vec<Service> = items
        .iter()
        .map(|i| {
            let name = text(i.lpServiceName);
            let st = &i.ServiceStatusProcess;
            let lock = lock_of(&name);
            let c = configs.entry(name.clone()).or_insert_with(|| config(&m, &name, lock)).clone();
            Service {
                label: Some(text(i.lpDisplayName)).filter(|l| !l.is_empty()).unwrap_or_else(|| name.clone()),
                state: match st.dwCurrentState {
                    SERVICE_RUNNING => State::Running,
                    SERVICE_STOPPED => State::Stopped,
                    _ => State::Busy,
                },
                stoppable: st.dwControlsAccepted & SERVICE_ACCEPT_STOP != 0,
                pid: st.dwProcessId,
                shared: st.dwProcessId != 0 && per_pid[&st.dwProcessId] > 1,
                start: c.start,
                path: c.path,
                about: c.about,
                windows: c.windows,
                lock,
                per_login: st.dwServiceType.0 & 0x80 != 0,
                name,
            }
        })
        .collect();
    list.sort_by_cached_key(|s| s.label.to_lowercase());
    Some(list)
}

fn config(m: &Handle, name: &str, lock: Option<Lock>) -> Config {
    let mut c = Config { start: Start::Unknown, path: None, about: String::new(), windows: lock != Some(Lock::AntiCheat) };
    // Anti-Cheat wird nicht einmal zum Lesen geöffnet.
    if lock == Some(Lock::AntiCheat) {
        return c;
    }
    let Ok(h) = open(m, name, SERVICE_QUERY_CONFIG) else { return c };
    // Größer erlaubt Windows hier nicht.
    let mut buf = vec![0u64; 1024];
    let mut need = 0u32;
    let q = buf.as_mut_ptr().cast::<QUERY_SERVICE_CONFIGW>();
    if unsafe { QueryServiceConfigW(h.0, Some(q), 8192, &mut need) }.is_err() {
        return c;
    }
    let q = unsafe { &*q };
    c.start = match q.dwStartType {
        SERVICE_AUTO_START => Start::Auto,
        SERVICE_DEMAND_START => Start::Manual,
        SERVICE_DISABLED => Start::Disabled,
        _ => Start::Unknown,
    };
    c.path = crate::autostart::program(&text(q.lpBinaryPathName));
    c.windows = c.path.as_ref().is_none_or(|p| of_windows(&p.to_string_lossy()));
    let mut more = |what: SERVICE_CONFIG| {
        let mut need = 0u32;
        unsafe { QueryServiceConfig2W(h.0, what, Some(as_bytes(&mut buf)), &mut need) }.is_ok().then_some(buf.as_ptr())
    };
    if let Some(p) = more(SERVICE_CONFIG_DELAYED_AUTO_START_INFO) {
        if c.start == Start::Auto && unsafe { &*p.cast::<SERVICE_DELAYED_AUTO_START_INFO>() }.fDelayedAutostart.as_bool() {
            c.start = Start::Delayed;
        }
    }
    if let Some(p) = more(SERVICE_CONFIG_DESCRIPTION) {
        c.about = text(unsafe { &*p.cast::<SERVICE_DESCRIPTIONW>() }.lpDescription);
    }
    c
}

/// Treiberpakete liegen auch im Windows-Ordner, stammen aber von anderen Herstellern.
fn of_windows(path: &str) -> bool {
    let p = path.to_lowercase();
    (p.contains(r":\windows\") && !p.contains(r"\driverstore\")) || p.contains(r"\microsoft\windows defender\") || p.contains(r":\program files\windows ")
}

fn lock_of(name: &str) -> Option<Lock> {
    let n = name.to_lowercase();
    let any = |l: &[&str]| l.iter().any(|x| n.starts_with(x));
    let is = |l: &[&str]| l.contains(&n.as_str());
    if is(&["vgc", "beservice", "faceit", "faceitservice", "pnkbstra", "pnkbstrb"]) || any(&["easyanticheat", "battleye"]) {
        Some(Lock::AntiCheat)
    } else if is(&["windefend", "wdnissvc", "mdcoresvc", "sense", "securityhealthservice", "wscsvc", "mpssvc", "bfe"]) || any(&["webthreatdef"]) {
        Some(Lock::Security)
    } else if is(&[
        "rpcss", "rpceptmapper", "dcomlaunch", "lsm", "samss", "plugplay", "power", "brokerinfrastructure", "systemeventsbroker", "profsvc", "usermanager",
        "coremessagingregistrar", "eventlog", "schedule", "gpsvc", "cryptsvc", "trustedinstaller", "keyiso", "vaultsvc", "netlogon",
        "staterepository", "appxsvc", "winmgmt", "nsi", "deviceinstall", "msiserver", "themes", "eventsystem", "sens", "timebrokersvc", "textinputmanagementservice",
    ]) {
        Some(Lock::Windows)
    } else {
        None
    }
}

/// Dienste, die diesen brauchen, in der Reihenfolge zum Beenden: (Name, Anzeigename)
/// `all`: auch solche, die gerade nicht laufen
pub fn dependents(name: &str, all: bool) -> Result<Vec<(String, String)>, Fail> {
    let h = manager().and_then(|m| open(&m, name, SERVICE_ENUMERATE_DEPENDENTS))?;
    let mut buf = vec![0u64; 8 * 1024];
    let (mut need, mut n) = (0u32, 0u32);
    let which = if all { SERVICE_STATE_ALL } else { SERVICE_ACTIVE };
    unsafe { EnumDependentServicesW(h.0, which, Some(buf.as_mut_ptr().cast()), (buf.len() * 8) as u32, &mut need, &mut n) }?;
    let l = unsafe { std::slice::from_raw_parts(buf.as_ptr().cast::<ENUM_SERVICE_STATUSW>(), n as usize) };
    Ok(l.iter().map(|d| (text(d.lpServiceName), text(d.lpDisplayName))).collect())
}

/// Führt die Aktion aus und wartet, bis der Dienst wirklich so weit ist.
fn act(s: &Service, a: Action) -> Result<(), Fail> {
    if let Some(l) = s.lock {
        return Err(Fail::Other(l.text().into()));
    }
    let m = manager()?;
    if let Action::Set(to) = a {
        return set_start(&m, s, to);
    }
    let deps = if a == Action::Start { Vec::new() } else { dependents(&s.name, false)? };
    if let Some(d) = deps.iter().find(|d| lock_of(&d.0).is_some()) {
        return Err(Fail::Other(tf!("Davon hängt {} ab, das nicht beendet werden darf", "{} depends on it and must not be stopped", d.1)));
    }
    if a != Action::Start {
        // Rechte prüfen, bevor abhängige Dienste angehalten werden.
        open(&m, &s.name, SERVICE_STOP | if a == Action::Restart { SERVICE_START } else { 0 })?;
        for d in &deps {
            stop(&m, &d.0)?;
        }
        stop(&m, &s.name)?;
    }
    if a != Action::Stop {
        start(&m, &s.name)?;
        for d in deps.iter().rev() {
            start(&m, &d.0)?;
        }
    }
    Ok(())
}

fn set_start(m: &Handle, s: &Service, to: Start) -> Result<(), Fail> {
    if s.per_login {
        return Err(Fail::Other(per_login().into()));
    }
    if to == Start::Disabled {
        if let Some(d) = dependents(&s.name, true)?.iter().find(|d| lock_of(&d.0).is_some()) {
            return Err(Fail::Other(tf!("{} braucht ihn, deshalb bleibt er eingeschaltet", "{} needs it, so it stays enabled", d.1)));
        }
    }
    let kind = |t| match t {
        Start::Auto | Start::Delayed => Some(SERVICE_AUTO_START),
        Start::Manual => Some(SERVICE_DEMAND_START),
        Start::Disabled => Some(SERVICE_DISABLED),
        Start::Unknown => None,
    };
    // Unbekannt heißt: beim Hochfahren geladen oder nicht lesbar. Beides bleibt, wie es ist.
    let (Some(new), Some(old)) = (kind(to), kind(s.start)) else { return Err(Fail::Other(t!("Die Startart lässt sich nicht ändern", "The startup type can’t be changed").into())) };
    let h = open(m, &s.name, SERVICE_CHANGE_CONFIG)?;
    let set = |t| unsafe {
        let same = PCWSTR::null();
        ChangeServiceConfigW(h.0, ENUM_SERVICE_TYPE(SERVICE_NO_CHANGE), t, SERVICE_ERROR(SERVICE_NO_CHANGE), same, same, None, same, same, same, same)
    };
    set(new)?;
    if new == SERVICE_AUTO_START {
        let d = SERVICE_DELAYED_AUTO_START_INFO { fDelayedAutostart: (to == Start::Delayed).into() };
        if let Err(e) = unsafe { ChangeServiceConfig2W(h.0, SERVICE_CONFIG_DELAYED_AUTO_START_INFO, Some((&raw const d).cast())) } {
            // Nicht jeder Dienst darf verzögert starten. Dann gilt wieder das Alte.
            set(old)?;
            return Err(e.into());
        }
    }
    Ok(())
}

fn stop(m: &Handle, name: &str) -> Result<(), Fail> {
    let h = open(m, name, SERVICE_STOP | SERVICE_QUERY_STATUS)?;
    let mut st = SERVICE_STATUS::default();
    match unsafe { ControlService(h.0, SERVICE_CONTROL_STOP, &mut st) } {
        Err(e) if e.code() == ERROR_SERVICE_NOT_ACTIVE.to_hresult() => return Ok(()),
        r => r?,
    }
    wait(&h, true)
}

fn start(m: &Handle, name: &str) -> Result<(), Fail> {
    let h = open(m, name, SERVICE_START | SERVICE_QUERY_STATUS)?;
    match unsafe { StartServiceW(h.0, None) } {
        Err(e) if e.code() == ERROR_SERVICE_ALREADY_RUNNING.to_hresult() => return Ok(()),
        r => r?,
    }
    wait(&h, false)
}

fn wait(h: &Handle, stopped: bool) -> Result<(), Fail> {
    let end = Instant::now() + Duration::from_secs(30);
    let mut buf = [0u64; size_of::<SERVICE_STATUS_PROCESS>().div_ceil(8)];
    loop {
        let mut need = 0u32;
        unsafe { QueryServiceStatusEx(h.0, SC_STATUS_PROCESS_INFO, Some(as_bytes(&mut buf)), &mut need) }?;
        let now = unsafe { &*buf.as_ptr().cast::<SERVICE_STATUS_PROCESS>() }.dwCurrentState;
        if now == if stopped { SERVICE_STOPPED } else { SERVICE_RUNNING } {
            return Ok(());
        }
        if !stopped && now == SERVICE_STOPPED {
            // Manche Dienste erledigen etwas und beenden sich dann selbst.
            return Err(Fail::Other(t!("Der Dienst hat sich gleich wieder beendet", "The service stopped again right away").into()));
        }
        if Instant::now() > end {
            return Err(Fail::Other(t!("Der Dienst reagiert seit 30 Sekunden nicht", "The service has not responded for 30 seconds").into()));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whose_service() {
        assert!(of_windows(r"C:\WINDOWS\system32\svchost.exe"));
        assert!(of_windows(r"C:\ProgramData\Microsoft\Windows Defender\Platform\4\MsMpEng.exe"));
        assert!(!of_windows(r"C:\WINDOWS\System32\DriverStore\FileRepository\hp.inf\hp.exe"));
        assert!(!of_windows(r"C:\Program Files\WindowsApps\App\x.exe"));
        assert!(!of_windows(r"C:\Program Files\PDF24\pdf24.exe"));
    }

    #[test]
    fn locks() {
        assert_eq!(lock_of("vgc"), Some(Lock::AntiCheat));
        assert_eq!(lock_of("EasyAntiCheat_EOS"), Some(Lock::AntiCheat));
        assert_eq!(lock_of("WinDefend"), Some(Lock::Security));
        assert_eq!(lock_of("RpcSs"), Some(Lock::Windows));
        assert_eq!(lock_of("Spooler"), None);
        assert_eq!(lock_of("PDF24"), None);
    }

    #[test]
    fn reads_and_refuses() {
        let l = read(&mut HashMap::new()).unwrap();
        assert!(l.len() > 50);
        let rpc = l.iter().find(|s| s.name.eq_ignore_ascii_case("RpcSs")).unwrap();
        assert!(rpc.state == State::Running && rpc.windows && rpc.start == Start::Auto && !rpc.about.is_empty());
        for a in [Action::Start, Action::Stop, Action::Restart, Action::Set(Start::Disabled), Action::Set(Start::Manual)] {
            assert!(matches!(act(rpc, a), Err(Fail::Other(_))));
        }
        // Ohne Adminrechte: abgelehnt, bevor irgendetwas geschieht.
        if !crate::elevate::is_admin() {
            let spooler = l.iter().find(|s| s.name.eq_ignore_ascii_case("Spooler")).unwrap();
            assert_eq!(act(spooler, Action::Restart), Err(Fail::Denied));
            assert_eq!(act(spooler, Action::Set(spooler.start)), Err(Fail::Denied));
        }
    }

    #[test]
    fn keeps_what_locked_services_need() {
        // Die Firewall braucht mpsdrv/BFE; gesucht wird ein freier Dienst, von dem ein geschützter abhängt.
        let l = read(&mut HashMap::new()).unwrap();
        let needed = l.iter().filter(|s| s.lock.is_none() && !s.per_login && s.start != Start::Unknown).find(|s| {
            dependents(&s.name, true).is_ok_and(|d| d.iter().any(|d| lock_of(&d.0).is_some()))
        });
        if let Some(s) = needed {
            println!("geprüft an {}", s.name);
            assert!(matches!(act(s, Action::Set(Start::Disabled)), Err(Fail::Other(_))));
        }
        if let Some(s) = l.iter().find(|s| s.per_login && s.lock.is_none()) {
            assert_eq!(act(s, Action::Set(Start::Manual)), Err(Fail::Other(per_login().into())));
        }
    }

    #[test]
    #[ignore = "gibt nur Werte aus"]
    fn print_services() {
        let mut c = HashMap::new();
        for _ in 0..2 {
            let t = Instant::now();
            println!("{} Dienste in {} ms", read(&mut c).unwrap().len(), t.elapsed().as_millis());
        }
        for s in read(&mut c).unwrap() {
            println!("D|{}|{:?}|{:?}|{}|{}|{}|{:?}|{}", s.name, s.state, s.start, s.pid, s.stoppable, s.windows, s.lock, s.label);
        }
    }
}
