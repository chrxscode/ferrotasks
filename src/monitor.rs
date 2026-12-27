//! Misst im Hintergrund und merkt sich zehn Minuten Verlauf je Programm.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::gpu::Gpu;
use crate::net;
use crate::sys::{self, RawProc};

pub const KEEP: Duration = Duration::from_secs(600);
const EVERY: Duration = Duration::from_secs(2);

/// Warum FerroTasks ein Programm nur anzeigt.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Lock {
    Windows,
    Security,
    AntiCheat,
    Myself,
}

impl Lock {
    pub fn text(self) -> &'static str {
        match self {
            Lock::Windows => t!("gehört zu Windows und wird nur angezeigt", "is part of Windows and can only be viewed"),
            Lock::Security => t!("schützt den PC und wird nur angezeigt", "protects this PC and can only be viewed"),
            Lock::AntiCheat => t!("ist durch Anti-Cheat geschützt und wird nur angezeigt", "is protected by anti-cheat and can only be viewed"),
            Lock::Myself => t!("ist dieses Fenster", "is this window"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct App {
    pub label: String,
    pub exe: String,
    pub path: Option<PathBuf>,
    pub lock: Option<Lock>,
}

/// Werte eines Programms (alle Prozesse zusammen) zu einem Zeitpunkt
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Row {
    pub app: u32,
    pub count: u16,
    /// Prozent der gesamten Rechenleistung
    pub cpu: f32,
    /// Prozent des am stärksten ausgelasteten Rechenwerks der Grafikkarte
    pub gpu: f32,
    pub mem: u64,
    /// Bytes pro Sekunde
    pub io: f32,
    /// Netzwerk, Bytes pro Sekunde
    pub net: f32,
}

pub struct Point {
    pub at: Instant,
    pub cpu: f32,
    /// `None`, solange oder weil Windows dazu nichts meldet
    pub gpu: Option<f32>,
    pub mem: u64,
    pub net: f32,
    pub rows: Box<[Row]>,
}

#[derive(Clone, Copy, Debug)]
pub struct Proc {
    pub app: u32,
    pub pid: u32,
    pub created: i64,
    pub cpu: f32,
    pub gpu: f32,
    pub mem: u64,
    pub io: f32,
    pub net: f32,
}

#[derive(Default)]
pub struct State {
    pub apps: Vec<App>,
    pub history: VecDeque<Point>,
    /// Einzelne Prozesse der letzten Messung
    pub procs: Vec<Proc>,
    pub mem_total: u64,
    /// Netzwerk je Programm wird gemessen (nur als Administrator)
    pub net_known: bool,
}

impl State {
    /// Messung, die dem Zeitpunkt am nächsten liegt; `None` = die neueste.
    pub fn point(&self, at: Option<Instant>) -> Option<&Point> {
        let Some(at) = at else { return self.history.back() };
        let i = self.history.partition_point(|p| p.at < at);
        let dist = |p: &&Point| if p.at > at { p.at - at } else { at - p.at };
        [i.checked_sub(1), Some(i)].into_iter().flatten().filter_map(|i| self.history.get(i)).min_by_key(dist)
    }
}

pub type Shared = Arc<Mutex<State>>;

/// Startet die Messung; `changed` wird nach jeder neuen Messung gerufen.
pub fn start(changed: impl Fn() + Send + 'static) -> Shared {
    let shared = Shared::default();
    let out = shared.clone();
    std::thread::spawn(move || {
        net::start();
        let mut m = Meter::new();
        // Erste Werte schon nach einer halben Sekunde zeigen.
        let mut wait = Duration::from_millis(500);
        loop {
            m.step(&out);
            changed();
            // Das Öffnen dauert fast eine Sekunde, deshalb erst, wenn schon Werte da sind.
            if m.gpu.is_none() && !out.lock().unwrap().history.is_empty() {
                m.gpu = Some(Gpu::new());
            }
            std::thread::sleep(wait);
            wait = if out.lock().unwrap().history.is_empty() { wait } else { EVERY };
        }
    });
    shared
}

struct Meter {
    buf: Vec<u64>,
    cpus: u32,
    drives: Vec<(String, String)>,
    prev: HashMap<(u32, i64), (i64, i64)>,
    prev_at: Instant,
    prev_net: u64,
    /// Außen `None`: noch nicht geöffnet, innen: gibt es hier nicht
    gpu: Option<Option<Gpu>>,
    app_of: HashMap<(u32, i64), u32>,
    by_key: HashMap<String, u32>,
}

impl Meter {
    fn new() -> Self {
        Meter {
            buf: Vec::new(),
            cpus: sys::cpu_count(),
            drives: sys::drives(),
            prev: HashMap::new(),
            prev_at: Instant::now(),
            prev_net: 0,
            gpu: None,
            app_of: HashMap::new(),
            by_key: HashMap::new(),
        }
    }

    fn step(&mut self, out: &Shared) {
        let Some(list) = sys::processes(&mut self.buf) else { return };
        let now = Instant::now();
        let (mem, mem_total) = sys::memory();
        let net = sys::network();
        let per_pid = net::take();
        let gpu = self.gpu.as_mut().and_then(|g| g.as_mut()?.read());
        let secs = (now - self.prev_at).as_secs_f64().max(0.001);

        // Unbekannte Programme nachschlagen, bevor die Oberfläche warten muss.
        let mut new_apps = Vec::new();
        for p in list.iter().filter(|p| p.pid != 0) {
            if self.app_of.contains_key(&(p.pid, p.created)) {
                continue;
            }
            let path = sys::path_of(p.pid, &self.drives);
            let key = path.as_deref().unwrap_or(&p.name).to_lowercase();
            let next = self.by_key.len() as u32;
            let id = *self.by_key.entry(key).or_insert_with(|| {
                new_apps.push(describe(p, path));
                next
            });
            self.app_of.insert((p.pid, p.created), id);
        }

        let first = self.prev.is_empty();
        let (mut procs, cpu) = measure(&list, &self.prev, &self.app_of, secs, self.cpus);
        for (p, b) in procs.iter_mut().filter_map(|p| Some((per_pid.as_ref()?.get(&p.pid)?, p))).map(|(b, p)| (p, *b)) {
            p.net = (b as f64 / secs) as f32;
        }
        let mut rows = group(&procs);
        if let Some(g) = &gpu {
            let per = g.by(Some);
            procs.iter_mut().for_each(|p| p.gpu = per.get(&p.pid).copied().unwrap_or(0.0));
            let app_of: HashMap<u32, u32> = procs.iter().map(|p| (p.pid, p.app)).collect();
            let per = g.by(|pid| app_of.get(&pid).copied());
            rows.iter_mut().for_each(|r| r.gpu = per.get(&r.app).copied().unwrap_or(0.0));
        }
        let gpu = gpu.map(|g| g.by(|_| Some(())).get(&()).copied().unwrap_or(0.0));
        self.prev = list.iter().map(|p| ((p.pid, p.created), (p.cpu, p.io))).collect();
        self.app_of.retain(|k, _| self.prev.contains_key(k));
        let net_rate = if first { 0.0 } else { net.saturating_sub(self.prev_net) as f64 / secs };
        (self.prev_at, self.prev_net) = (now, net);

        let mut s = out.lock().unwrap();
        s.apps.extend(new_apps);
        s.mem_total = mem_total;
        s.net_known = per_pid.is_some();
        if first {
            return; // Raten gibt es erst ab der zweiten Messung.
        }
        s.procs = procs;
        s.history.push_back(Point { at: now, cpu, gpu, mem, net: net_rate as f32, rows });
        while s.history.front().is_some_and(|p| now - p.at > KEEP) {
            s.history.pop_front();
        }
    }
}

/// Raten aus zwei Messungen und die Gesamtauslastung (alles außer Leerlauf).
fn measure(list: &[RawProc], prev: &HashMap<(u32, i64), (i64, i64)>, app_of: &HashMap<(u32, i64), u32>, secs: f64, cpus: u32) -> (Vec<Proc>, f32) {
    let percent = |ticks: i64| (ticks.max(0) as f64 / (secs * 1e7 * cpus as f64) * 100.0).min(100.0) as f32;
    let mut total = 0.0;
    let mut procs = Vec::with_capacity(list.len());
    for p in list {
        // Neu gestartet: zählt mit allem, was er seither getan hat.
        let (cpu0, io0) = prev.get(&(p.pid, p.created)).copied().unwrap_or(if p.pid == 0 { (p.cpu, p.io) } else { (0, 0) });
        let cpu = percent(p.cpu - cpu0);
        if p.pid == 0 {
            total = 100.0 - cpu;
            continue;
        }
        let Some(app) = app_of.get(&(p.pid, p.created)) else { continue };
        procs.push(Proc { app: *app, pid: p.pid, created: p.created, cpu, gpu: 0.0, mem: p.mem, io: ((p.io - io0).max(0) as f64 / secs) as f32, net: 0.0 });
    }
    (procs, total)
}

fn group(procs: &[Proc]) -> Box<[Row]> {
    let mut map: HashMap<u32, Row> = HashMap::new();
    for p in procs {
        let r = map.entry(p.app).or_insert(Row { app: p.app, count: 0, cpu: 0.0, gpu: 0.0, mem: 0, io: 0.0, net: 0.0 });
        r.count = r.count.saturating_add(1);
        r.cpu += p.cpu;
        r.mem += p.mem;
        r.io += p.io;
        r.net += p.net;
    }
    map.into_values().collect()
}

/// Eigene Namen für Teile von Windows, je nach Sprache
fn own_name(exe: &str) -> Option<&'static str> {
    Some(match exe.to_lowercase().as_str() {
        "svchost.exe" => t!("Windows-Dienste", "Windows services"),
        "system" => t!("Windows-Kern", "Windows kernel"),
        "memory compression" => t!("Komprimierter Speicher", "Compressed memory"),
        "msmpeng.exe" => "Microsoft Defender",
        _ => return None,
    })
}

impl State {
    /// Nach einem Wechsel der Sprache
    pub fn rename(&mut self) {
        for a in &mut self.apps {
            if let Some(n) = own_name(&a.exe) {
                a.label = n.into();
            }
        }
    }
}

fn describe(p: &RawProc, path: Option<String>) -> App {
    let lock = lock_of(&p.name, path.as_deref(), p.session, p.pid);
    let stem = p.name.strip_suffix(".exe").or(p.name.strip_suffix(".EXE")).unwrap_or(&p.name);
    let label = match own_name(&p.name) {
        Some(n) => n.into(),
        None => path.as_deref().and_then(|p| sys::description(Path::new(p))).unwrap_or_else(|| stem.to_string()),
    };
    App { label, exe: p.name.clone(), path: path.map(PathBuf::from), lock }
}

pub fn lock_of(name: &str, path: Option<&str>, session: u32, pid: u32) -> Option<Lock> {
    let n = name.to_lowercase();
    let any = |list: &[&str]| list.iter().any(|x| n.starts_with(x));
    if pid == std::process::id() {
        Some(Lock::Myself)
    } else if any(&["valorant", "vgc.exe", "vgtray", "easyanticheat", "beservice", "faceit"]) {
        Some(Lock::AntiCheat)
    } else if any(&["msmpeng", "nissrv", "mpdefendercoreservice", "securityhealth", "sense"]) {
        Some(Lock::Security)
    } else {
        let windows = ["system", "registry", "secure system", "memory compression", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe",
            "services.exe", "lsass.exe", "lsaiso.exe", "svchost.exe", "dwm.exe", "fontdrvhost.exe", "sihost.exe", "explorer.exe", "logonui.exe"];
        // Dienste, die Windows selbst mitbringt
        let service = session == 0 && path.is_some_and(|p| p.to_lowercase().contains(r":\windows\"));
        (windows.contains(&n.as_str()) || service).then_some(Lock::Windows)
    }
}

/// Der Satz oben im Fenster
#[derive(Debug, PartialEq)]
pub struct Verdict {
    /// Schuldiger, wird hervorgehoben
    pub who: Option<String>,
    pub text: String,
    pub detail: String,
}

/// Worum es in einer Ansicht geht
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Metric {
    Cpu,
    Gpu,
    Mem,
}

/// Sagt nur, was gemessen wurde.
pub fn verdict(p: &Point, apps: &[App], mem_total: u64, live: bool, about: Metric) -> Verdict {
    let label = |r: &Row| apps[r.app as usize].label.clone();
    let say = |now: &str, then: &str| if live { now.to_string() } else { then.to_string() };
    let mem_top = p.rows.iter().max_by_key(|r| r.mem);
    let cpu_top = p.rows.iter().max_by(|a, b| a.cpu.total_cmp(&b.cpu));
    let gpu_top = p.rows.iter().max_by(|a, b| a.gpu.total_cmp(&b.gpu));
    let used = p.mem as f64 / mem_total.max(1) as f64;
    let busy = p.cpu >= 70.0;
    if about == Metric::Mem || (about == Metric::Cpu && used > 0.92 && !busy) {
        let Some(r) = mem_top else { return Verdict { who: None, text: t!("Noch keine Werte", "No readings yet").into(), detail: String::new() } };
        return if used > 0.92 {
            let detail = tf!("Am meisten belegt {}: {}. Belegt sind {} von {}.", "{} uses the most: {}. {} of {} are in use.", label(r), bytes(r.mem), bytes(p.mem), bytes(mem_total));
            Verdict { who: None, text: say(t!("Der Arbeitsspeicher ist fast voll", "Memory is almost full"), t!("Der Arbeitsspeicher war fast voll", "Memory was almost full")), detail }
        } else {
            let detail = tf!("{} von {} sind belegt, davon {} durch dieses Programm.", "{} of {} are in use, {} of that by this program.", bytes(p.mem), bytes(mem_total), bytes(r.mem));
            Verdict { who: Some(label(r)), text: say(t!("belegt den meisten Speicher", "uses the most memory"), t!("belegte den meisten Speicher", "used the most memory")), detail }
        };
    }
    if let (Some(total), Some(r)) = (p.gpu, gpu_top) {
        let share = tf!("{} % der Grafikkarte, insgesamt {} %.", "{}% of the graphics card, {}% in total.", r.gpu.round(), total.round());
        if total >= 90.0 && r.gpu >= 50.0 && (about == Metric::Gpu || !busy) {
            return Verdict { who: Some(label(r)), text: say(t!("lastet die Grafikkarte aus", "is maxing out the graphics card"), t!("hat die Grafikkarte ausgelastet", "maxed out the graphics card")), detail: share };
        }
        // Auch in der Prozessor-Ansicht nicht „bremst nichts“ sagen, wenn die Grafikkarte viel tut.
        let strong = total >= 70.0 && r.gpu >= 50.0 && !busy;
        if about == Metric::Gpu || strong {
            return if r.gpu >= 25.0 {
                Verdict { who: Some(label(r)), text: say(t!("beschäftigt die Grafikkarte", "is keeping the graphics card busy"), t!("hat die Grafikkarte beschäftigt", "kept the graphics card busy")), detail: share }
            } else {
                let detail = if r.gpu < 0.05 { t!("Kein Programm nutzt sie nennenswert.", "No program is using it to speak of.").into() } else { if live { tf!("Am meisten nutzt sie {} mit {} %.", "{} uses it the most, at {}%.", label(r), dec(r.gpu)) } else { tf!("Am meisten nutzte sie {} mit {} %.", "{} used it the most, at {}%.", label(r), dec(r.gpu)) } };
                Verdict { who: None, text: say(t!("Die Grafikkarte hat wenig zu tun", "The graphics card has little to do"), t!("Die Grafikkarte hatte wenig zu tun", "The graphics card had little to do")), detail }
            };
        }
    } else if about == Metric::Gpu {
        return Verdict { who: None, text: t!("Zur Grafikkarte gibt es keine Werte", "There are no readings for the graphics card").into(), detail: t!("Direkt nach dem Start dauert es ein paar Sekunden. Manche Systeme melden nichts.", "Right after startup this takes a few seconds. Some systems report nothing.").into() };
    }
    let Some(r) = cpu_top else { return Verdict { who: None, text: t!("Noch keine Werte", "No readings yet").into(), detail: String::new() } };
    let share = tf!("{} % der Rechenleistung, insgesamt {} %.", "{}% of the processing power, {}% in total.", r.cpu.round(), p.cpu.round());
    if p.cpu >= 70.0 && r.cpu >= 25.0 {
        Verdict { who: Some(label(r)), text: if live { t!("bremst gerade den PC", "is slowing down your PC") } else { t!("hat den PC gebremst", "was slowing down your PC") }.into(), detail: share }
    } else if p.cpu >= 70.0 {
        Verdict { who: None, text: if live { t!("Viele Programme arbeiten gleichzeitig", "Many programs are working at once") } else { t!("Viele Programme haben gleichzeitig gearbeitet", "Many programs were working at once") }.into(), detail: tf!("Insgesamt {} %, am meisten {} mit {} %.", "{}% in total, most of it {} at {}%.", p.cpu.round(), label(r), dec(r.cpu)) }
    } else if r.cpu >= 25.0 {
        Verdict { who: Some(label(r)), text: if live { t!("arbeitet gerade viel", "is working hard") } else { t!("hat viel gearbeitet", "was working hard") }.into(), detail: share }
    } else {
        Verdict { who: None, text: if live { t!("Gerade bremst nichts", "Nothing is slowing down your PC") } else { t!("Hier lief alles ruhig", "Everything was calm here") }.into(), detail: if live { tf!("Am meisten braucht {} mit {} %.", "{} uses the most, at {}%.", label(r), dec(r.cpu)) } else { tf!("Am meisten brauchte {} mit {} %.", "{} used the most, at {}%.", label(r), dec(r.cpu)) } }
    }
}

pub fn dec(v: f32) -> String {
    let t = format!("{v:.1}");
    if crate::lang::english() { t } else { t.replace('.', ",") }
}

pub fn bytes(b: u64) -> String {
    let mb = b as f64 / 1_048_576.0;
    if mb >= 1000.0 { format!("{} GB", dec((mb / 1024.0) as f32)) } else { format!("{mb:.0} MB") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(pid: u32, created: i64, cpu: i64, io: i64) -> RawProc {
        RawProc { pid, created, name: "a.exe".into(), session: 1, cpu, mem: 10, io }
    }

    #[test]
    fn rates_and_total() {
        // 2 s auf 4 Kernen = 8e7 Einheiten; Leerlauf 6e7 davon
        let prev = HashMap::from([((0, 0), (0, 0)), ((5, 1), (1_000, 100))]);
        let app_of = HashMap::from([((5, 1), 0), ((6, 2), 0), ((5, 9), 0)]);
        let (p, total) = measure(&[raw(0, 0, 60_000_000, 0), raw(5, 1, 8_001_000, 2_100), raw(6, 2, 4_000_000, 0)], &prev, &app_of, 2.0, 4);
        assert!((total - 25.0).abs() < 0.01);
        assert!((p[0].cpu - 10.0).abs() < 0.01 && (p[0].io - 1000.0).abs() < 0.1);
        assert!((p[1].cpu - 5.0).abs() < 0.01);
        let g = group(&p);
        assert_eq!((g.len(), g[0].count, g[0].mem), (1, 2, 20));
        assert!((g[0].cpu - 15.0).abs() < 0.01);
        // Wiederverwendete Nummer rechnet nicht mit den Werten des alten Prozesses.
        let (p, _) = measure(&[raw(5, 9, 800_000, 0)], &prev, &app_of, 2.0, 4);
        assert!((p[0].cpu - 1.0).abs() < 0.01);
    }

    fn at(cpu: f32, rows: Vec<(u32, f32, u64)>, mem: u64) -> Point {
        Point { at: Instant::now(), cpu, gpu: None, mem, net: 0.0, rows: rows.into_iter().map(|(app, cpu, mem)| Row { app, count: 1, cpu, gpu: 0.0, mem, io: 0.0, net: 0.0 }).collect() }
    }

    #[test]
    fn verdicts() {
        let apps: Vec<App> = ["Godot", "Chrome"].iter().map(|l| App { label: l.to_string(), exe: String::new(), path: None, lock: None }).collect();
        let v = |p: &Point, live, mem| { let v = verdict(p, &apps, 1000, live, if mem { Metric::Mem } else { Metric::Cpu }); (v.who, v.text) };
        assert_eq!(v(&at(82.0, vec![(0, 70.0, 1), (1, 4.0, 5)], 500), false, false), (Some("Godot".into()), "hat den PC gebremst".into()));
        assert_eq!(v(&at(18.0, vec![(0, 4.0, 1), (1, 6.0, 5)], 500), true, false), (None, "Gerade bremst nichts".into()));
        assert_eq!(v(&at(40.0, vec![(0, 30.0, 1)], 500), true, false), (Some("Godot".into()), "arbeitet gerade viel".into()));
        assert_eq!(v(&at(90.0, vec![(0, 20.0, 1), (1, 19.0, 1)], 500), true, false).0, None);
        assert_eq!(v(&at(10.0, vec![(0, 4.0, 1), (1, 6.0, 5)], 950), true, false).1, "Der Arbeitsspeicher ist fast voll");
        assert_eq!(v(&at(10.0, vec![(0, 4.0, 1), (1, 6.0, 5)], 500), true, true).0, Some("Chrome".into()));
    }

    #[test]
    fn gpu_verdicts() {
        let apps: Vec<App> = ["Godot", "Chrome"].iter().map(|l| App { label: l.to_string(), exe: String::new(), path: None, lock: None }).collect();
        let v = |cpu, gpu, about| {
            let mut p = at(cpu, vec![(0, 30.0, 1), (1, 40.0, 5)], 500);
            p.gpu = gpu;
            p.rows[0].gpu = gpu.unwrap_or(0.0);
            let v = verdict(&p, &apps, 1000, true, about);
            (v.who.unwrap_or_default(), v.text)
        };
        let full = ("Godot".to_string(), "lastet die Grafikkarte aus".to_string());
        assert_eq!(v(40.0, Some(97.0), Metric::Cpu), full);
        assert_eq!(v(40.0, Some(97.0), Metric::Gpu), full);
        // Ist auch der Prozessor am Anschlag, geht der in seiner Ansicht vor.
        assert_eq!(v(90.0, Some(97.0), Metric::Cpu).0, "Chrome");
        assert_eq!(v(40.0, Some(80.0), Metric::Cpu).1, "beschäftigt die Grafikkarte");
        assert_eq!(v(40.0, Some(60.0), Metric::Cpu).0, "Chrome");
        assert_eq!(v(40.0, Some(97.0), Metric::Mem).0, "Chrome");
        assert_eq!(v(40.0, Some(40.0), Metric::Gpu).1, "beschäftigt die Grafikkarte");
        assert_eq!(v(40.0, Some(3.0), Metric::Gpu).1, "Die Grafikkarte hat wenig zu tun");
        assert_eq!(v(40.0, None, Metric::Gpu).1, "Zur Grafikkarte gibt es keine Werte");
    }

    #[test]
    fn nearest_point() {
        let t = Instant::now();
        let mut s = State::default();
        assert!(s.point(None).is_none() && s.point(Some(t)).is_none());
        for i in 0..5 {
            s.history.push_back(Point { at: t + Duration::from_secs(i * 2), cpu: i as f32, gpu: None, mem: 0, net: 0.0, rows: Box::new([]) });
        }
        assert_eq!(s.point(None).unwrap().cpu, 4.0);
        assert_eq!(s.point(Some(t + Duration::from_millis(2900))).unwrap().cpu, 1.0);
        assert_eq!(s.point(Some(t + Duration::from_millis(3100))).unwrap().cpu, 2.0);
        assert_eq!(s.point(Some(t + Duration::from_secs(99))).unwrap().cpu, 4.0);
    }

    #[test]
    fn locks() {
        let l = |n: &str, p: Option<&str>, s| lock_of(n, p, s, 0);
        assert_eq!(l("VALORANT-Win64-Shipping.exe", None, 1), Some(Lock::AntiCheat));
        assert_eq!(l("vgc.exe", None, 0), Some(Lock::AntiCheat));
        assert_eq!(l("csrss.exe", None, 1), Some(Lock::Windows));
        assert_eq!(l("spoolsv.exe", Some(r"C:\Windows\System32\spoolsv.exe"), 0), Some(Lock::Windows));
        assert_eq!(l("notepad.exe", Some(r"C:\Windows\System32\notepad.exe"), 1), None);
        assert_eq!(l("SystemSettings.exe", Some(r"C:\Windows\ImmersiveControlPanel\SystemSettings.exe"), 1), None);
        assert_eq!(l("chrome.exe", Some(r"C:\Program Files\Google\chrome.exe"), 1), None);
    }

    #[test]
    fn measures_the_real_pc() {
        let s = Shared::default();
        let mut m = Meter::new();
        m.step(&s);
        std::thread::sleep(Duration::from_millis(300));
        m.step(&s);
        let s = s.lock().unwrap();
        let p = s.history.back().unwrap();
        assert_eq!(s.history.len(), 1);
        assert!((0.0..=100.0).contains(&p.cpu) && p.rows.len() > 10);
        assert!(p.rows.iter().all(|r| (r.app as usize) < s.apps.len() && r.cpu >= 0.0));
        assert!(s.mem_total > p.mem && p.mem > 0);
    }
    /// Zum Vergleich mit den Windows-Leistungsindikatoren von Hand starten.
    #[test]
    #[ignore = "gibt nur Werte aus"]
    fn print_values() {
        let s = Shared::default();
        let mut m = Meter::new();
        m.step(&s);
        let net = sys::network();
        std::thread::sleep(Duration::from_secs(10));
        m.step(&s);
        let s = s.lock().unwrap();
        let p = s.history.back().unwrap();
        println!("NETZ {} (seit Start der Zähler: {net})", p.net);
        println!("GESAMT {:.1}", p.cpu);
        for x in &s.procs {
            println!("P {} {:.2} {}", x.pid, x.cpu, x.mem);
        }
    }
}
