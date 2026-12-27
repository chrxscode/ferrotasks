//! Autostart außerhalb der klassischen Einträge: Store-Apps und geplante Aufgaben.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use windows::Win32::Foundation::{E_ACCESSDENIED, ERROR_SUCCESS, VARIANT_BOOL};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx};
use windows::Win32::System::Registry::HKEY;
use windows::Win32::System::TaskScheduler::{
    IExecAction, ILogonTrigger, IRegisteredTask, ITaskFolder, ITaskService, TASK_ENUM_HIDDEN, TASK_TRIGGER_BOOT, TASK_TRIGGER_LOGON, TASK_TRIGGER_TYPE2, TaskScheduler,
};
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Shell::SHLoadIndirectString;
use windows::core::{BSTR, HSTRING, Interface, PWSTR, Result};

use crate::autostart::{Key, SetError, program};

/// Was beide gemeinsam haben
pub struct Found {
    pub key: String,
    pub label: String,
    pub command: String,
    pub path: Option<PathBuf>,
    pub everyone: bool,
    pub enabled: bool,
    /// Aufgabe, die nicht nur beim Anmelden läuft
    pub also: bool,
}

// Zustände von Store-Apps, wie Windows sie speichert (StartupTaskState)
const OFF_BY_USER: u32 = 1;
const ON: u32 = 2;
const OFF_BY_POLICY: u32 = 3;
const ON_BY_POLICY: u32 = 4;

/// Bereich der Store-Apps in der Registrierung unterhalb von „Software“
const APPS: &str = r"Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";

pub fn store(hive: HKEY, base: &str) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(all) = Key::open(hive, &format!(r"{base}\{APPS}")) else { return out };
    for family in all.keys() {
        let Ok(k) = Key::open(hive, &format!(r"{base}\{APPS}\{family}")) else { continue };
        let tasks: Vec<_> = k.keys().into_iter().filter_map(|t| Some((Key::open(hive, &format!(r"{base}\{APPS}\{family}\{t}")).ok()?.number("State")?, t))).collect();
        if tasks.is_empty() {
            continue;
        }
        // Reste deinstallierter Apps haben kein Paket mehr.
        let Some((full, dir)) = package(&family) else { continue };
        let Ok(manifest) = std::fs::read_to_string(dir.join("AppxManifest.xml")) else { continue };
        for (state, task) in tasks {
            let Some(i) = info(&manifest, &task) else { continue };
            let path = i.exe.map(|e| dir.join(e));
            out.push(Found {
                key: format!(r"{family}\{task}"),
                label: i.names.iter().find_map(|n| resolve(&full, n)).unwrap_or_else(|| family.split('_').next().unwrap_or(&family).to_string()),
                command: path.as_ref().map_or(family.clone(), |p| p.display().to_string()),
                path,
                everyone: false,
                enabled: state == ON || state == ON_BY_POLICY,
                also: false,
            });
        }
    }
    out
}

pub fn set_store(hive: HKEY, base: &str, key: &str, on: bool) -> std::result::Result<(), SetError> {
    let path = format!(r"{base}\{APPS}\{key}");
    let now = Key::open(hive, &path)?.number("State").ok_or(SetError::Failed)?;
    if now == OFF_BY_POLICY || now == ON_BY_POLICY {
        return Err(SetError::Policy);
    }
    let k = Key::create(hive, &path)?;
    let want = if on { ON } else { OFF_BY_USER };
    if on {
        k.set_number("UserEnabledStartupOnce", 1)?;
    } else {
        k.set_long("LastDisabledTime", SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()))?;
    }
    k.set_number("State", want)?;
    if Key::open(hive, &path)?.number("State") == Some(want) { Ok(()) } else { Err(SetError::Failed) }
}

/// Voller Name und Ordner des installierten Pakets
fn package(family: &str) -> Option<(String, PathBuf)> {
    let f = HSTRING::from(family);
    let (mut n, mut len) = (0u32, 0u32);
    unsafe {
        let _ = GetPackagesByPackageFamily(&f, &mut n, None, &mut len, None);
        if n == 0 {
            return None;
        }
        let mut names = vec![PWSTR::null(); n as usize];
        let mut buf = vec![0u16; len as usize];
        if GetPackagesByPackageFamily(&f, &mut n, Some(names.as_mut_ptr()), &mut len, Some(PWSTR(buf.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        let full = names.first()?.to_string().ok()?;
        let mut path = vec![0u16; 1024];
        let mut len = path.len() as u32;
        if GetPackagePathByFullName(&HSTRING::from(&full), &mut len, Some(PWSTR(path.as_mut_ptr()))) != ERROR_SUCCESS {
            return None;
        }
        Some((full, PathBuf::from(PWSTR(path.as_mut_ptr()).to_string().ok()?)))
    }
}

#[derive(Debug, PartialEq)]
struct Info {
    /// Mögliche Anzeigenamen, der beste zuerst
    names: Vec<String>,
    exe: Option<String>,
}

fn info(manifest: &str, task: &str) -> Option<Info> {
    let at = manifest.match_indices("StartupTask").map(|(i, _)| i).find(|i| attr(&manifest[*i..], "TaskId").as_deref() == Some(task))?;
    let before = &manifest[..at];
    let app = before.rfind("<Application ").map(|i| &manifest[i..]);
    let ext = before.rfind("Extension ").map(|i| &manifest[i..]);
    let visual = app.and_then(|a| a.find("VisualElements").map(|i| &a[i..]));
    Some(Info {
        names: [attr(&manifest[at..], "DisplayName"), visual.and_then(|v| attr(v, "DisplayName"))].into_iter().flatten().collect(),
        exe: ext.and_then(|e| attr(e, "Executable")).or_else(|| app.and_then(|a| attr(a, "Executable"))),
    })
}

/// Wert eines Attributs im ersten Element von `s`
fn attr(s: &str, name: &str) -> Option<String> {
    let tag = &s[..s.find('>')?];
    let i = tag.match_indices(name).map(|(i, _)| i).find(|i| tag[..*i].ends_with(char::is_whitespace) && tag[i + name.len()..].trim_start().starts_with('='))?;
    let v = tag[i + name.len()..].trim_start()[1..].trim_start();
    let quote = v.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let v = v[1..].split(quote).next()?;
    Some(v.replace("&quot;", "\"").replace("&apos;", "'").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
}

/// Löst Namen auf, die im Paket je Sprache hinterlegt sind.
fn resolve(full: &str, name: &str) -> Option<String> {
    let Some(r) = name.strip_prefix("ms-resource:") else { return Some(name.to_string()).filter(|n| !n.is_empty()) };
    let id = full.split('_').next()?;
    let uri = if r.starts_with("//") {
        format!("ms-resource:{r}")
    } else if r.contains('/') {
        format!("ms-resource://{id}/{}", r.trim_start_matches('/'))
    } else {
        format!("ms-resource://{id}/Resources/{r}")
    };
    let mut buf = vec![0u16; 512];
    unsafe { SHLoadIndirectString(&HSTRING::from(format!("@{{{full}?{uri}}}")), &mut buf, None) }.ok()?;
    let n = buf.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&buf[..n])).filter(|n| !n.is_empty())
}

fn service() -> Result<ITaskService> {
    unsafe {
        // Im Fenster ist COM schon bereit, dann ändert das nichts.
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
        let no = VARIANT::default();
        s.Connect(&no, &no, &no, &no)?;
        Ok(s)
    }
}

/// Aufgaben, die beim Anmelden oder Hochfahren laufen, ohne die von Windows selbst
pub fn tasks() -> Vec<Found> {
    let mut out = Vec::new();
    if let Ok(root) = service().and_then(|s| unsafe { s.GetFolder(&BSTR::from("\\")) }) {
        let _ = folder(&root, &mut out);
    }
    out
}

fn folder(f: &ITaskFolder, out: &mut Vec<Found>) -> Result<()> {
    unsafe {
        if text(&f.Path()?).eq_ignore_ascii_case(r"\Microsoft\Windows") {
            return Ok(());
        }
        // Einzelne unlesbare Aufgaben oder Ordner überspringen.
        let l = f.GetTasks(TASK_ENUM_HIDDEN.0)?;
        for i in 1..=l.Count()? {
            if let Ok(Some(t)) = l.get_Item(&VARIANT::from(i)).and_then(|t| task(&t)) {
                out.push(t);
            }
        }
        let l = f.GetFolders(0)?;
        for i in 1..=l.Count()? {
            if let Ok(d) = l.get_Item(&VARIANT::from(i)) {
                let _ = folder(&d, out);
            }
        }
    }
    Ok(())
}

fn text(b: &BSTR) -> String {
    String::from_utf16_lossy(b)
}

fn is_me(user: &BSTR) -> bool {
    let u = text(user);
    let me = std::env::var("USERNAME").unwrap_or_default();
    !me.is_empty() && u.rsplit('\\').next().is_some_and(|n| n.eq_ignore_ascii_case(&me))
}

fn task(t: &IRegisteredTask) -> Result<Option<Found>> {
    unsafe {
        let d = t.Definition()?;
        let (mut starts, mut also, mut mine) = (false, false, false);
        let l = d.Triggers()?;
        let mut n = 0;
        l.Count(&mut n)?;
        for i in 1..=n {
            let g = l.get_Item(i)?;
            let (mut on, mut kind) = (VARIANT_BOOL::default(), TASK_TRIGGER_TYPE2::default());
            g.Enabled(&mut on)?;
            g.Type(&mut kind)?;
            if !on.as_bool() {
                continue;
            }
            if kind == TASK_TRIGGER_LOGON {
                let mut u = BSTR::new();
                g.cast::<ILogonTrigger>()?.UserId(&mut u)?;
                mine |= is_me(&u);
            }
            if kind == TASK_TRIGGER_LOGON || kind == TASK_TRIGGER_BOOT { starts = true } else { also = true }
        }
        if !starts {
            return Ok(None);
        }
        let mut user = BSTR::new();
        d.Principal()?.UserId(&mut user)?;
        let a = d.Actions()?;
        a.Count(&mut n)?;
        // Aufgaben ohne Programm rufen einen Baustein von Windows auf.
        let run = (1..=n).find_map(|i| a.get_Item(i).ok()?.cast::<IExecAction>().ok());
        let mut command = String::new();
        let mut path = None;
        if let Some(r) = run {
            let (mut p, mut x) = (BSTR::new(), BSTR::new());
            r.Path(&mut p)?;
            r.Arguments(&mut x)?;
            path = program(&format!("\"{}\"", text(&p).trim_matches('"')));
            command = format!("{} {}", text(&p), text(&x)).trim().to_string();
        }
        let key = text(&t.Path()?);
        Ok(Some(Found { label: short(&text(&t.Name()?)), command, path, everyone: !(mine || is_me(&user)), enabled: t.Enabled()?.as_bool(), also, key }))
    }
}

/// Manche hängen die lange Kennung des Benutzers an den Namen.
fn short(name: &str) -> String {
    name.split("S-1-5-").next().map(|n| n.trim_end_matches(['-', '_', ' '])).filter(|n| !n.is_empty()).unwrap_or(name).to_string()
}

pub fn set_task(key: &str, on: bool) -> std::result::Result<(), SetError> {
    let go = || unsafe {
        let (dir, name) = key.rsplit_once('\\').unwrap_or(("", key));
        let t = service()?.GetFolder(&BSTR::from(if dir.is_empty() { "\\" } else { dir }))?.GetTask(&BSTR::from(name))?;
        t.SetEnabled(on.into())?;
        t.Enabled()
    };
    match go() {
        Ok(now) if now.as_bool() == on => Ok(()),
        Err(e) if e.code() == E_ACCESSDENIED => Err(SetError::Denied),
        _ => Err(SetError::Failed),
    }
}

/// Store-Apps liegen in einem geschützten Ordner und lassen sich nicht immer prüfen.
pub fn in_store(p: &Path) -> bool {
    p.to_string_lossy().to_lowercase().contains(r"\windowsapps\")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_manifests() {
        let m = r#"<Package><Applications><Application Id="A" Executable="app\a.exe" EntryPoint="x">
            <uap:VisualElements Square="q" DisplayName="ms-resource:AppName"/><Extensions>
            <desktop:Extension Category="windows.startupTask" Executable="app\start &amp; los.exe" EntryPoint="y">
            <desktop:StartupTask TaskId="Eins" Enabled="true" DisplayName='Mein "A"' /></desktop:Extension>
            <uap5:Extension Category="windows.startupTask"><uap5:StartupTask
              TaskId = "Zwei" Enabled="true"/></uap5:Extension></Extensions></Application></Applications></Package>"#;
        let i = info(m, "Eins").unwrap();
        assert_eq!((i.names[0].as_str(), i.exe.as_deref()), ("Mein \"A\"", Some(r"app\start & los.exe")));
        let i = info(m, "Zwei").unwrap();
        assert_eq!((i.names, i.exe.as_deref()), (vec!["ms-resource:AppName".to_string()], Some(r"app\a.exe")));
        assert_eq!(info(m, "Drei"), None);
    }

    #[test]
    fn short_names() {
        assert_eq!(short("OneDrive Startup Task-S-1-5-21-20-1001"), "OneDrive Startup Task");
        assert_eq!(short("Adobe Acrobat Update Task"), "Adobe Acrobat Update Task");
        assert_eq!(short("S-1-5-21"), "S-1-5-21");
    }

    #[test]
    fn missing_task_fails_cleanly() {
        assert_eq!(set_task(r"\Gibt es nicht\FerroTasks", true), Err(SetError::Failed));
    }
}
