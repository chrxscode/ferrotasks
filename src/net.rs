//! Netzwerk je Prozess. Windows meldet jede Übertragung als Ereignis mit
//! Prozessnummer und Größe; mitlesen dürfen nur Administratoren. Gelesen werden
//! nur diese beiden Zahlen, keine Adressen und keine Inhalte.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use windows::Win32::Foundation::ERROR_ALREADY_EXISTS;
use windows::Win32::System::Diagnostics::Etw::{
    CONTROLTRACE_HANDLE, CloseTrace, ControlTraceW, EVENT_CONTROL_CODE_ENABLE_PROVIDER, EVENT_RECORD, EVENT_TRACE_CONTROL_STOP, EVENT_TRACE_LOGFILEW,
    EVENT_TRACE_PROPERTIES, EVENT_TRACE_REAL_TIME_MODE, EnableTraceEx2, OpenTraceW, PROCESS_TRACE_MODE_EVENT_RECORD, PROCESS_TRACE_MODE_REAL_TIME,
    ProcessTrace, StartTraceW, WNODE_FLAG_TRACED_GUID,
};
use windows::core::{GUID, HSTRING, PWSTR};

/// Fester Name: Ein nach einem Absturz übrig gebliebenes Mitlesen wird so wiedergefunden.
const SESSION: &str = "FerroTasks-Netzwerk";
/// Microsoft-Windows-Kernel-Network
const PROVIDER: GUID = GUID::from_u128(0x7dd42a49_5329_4832_8dfd_43d979153a88);
const IPV4_AND_IPV6: u64 = 0x30;

static RUNNING: AtomicBool = AtomicBool::new(false);
static BYTES: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

#[repr(C)]
struct Props {
    p: EVENT_TRACE_PROPERTIES,
    /// Hier legt Windows den Namen ab.
    name: [u16; 128],
}

fn props() -> Props {
    // SAFETY: reine Zahlenstruktur, Null ist überall gültig.
    let mut x: Props = unsafe { std::mem::zeroed() };
    x.p.Wnode.BufferSize = size_of::<Props>() as u32;
    x.p.Wnode.Flags = WNODE_FLAG_TRACED_GUID;
    x.p.Wnode.ClientContext = 1;
    x.p.LogFileMode = EVENT_TRACE_REAL_TIME_MODE;
    x.p.BufferSize = 64;
    x.p.FlushTimer = 1;
    x.p.LoggerNameOffset = std::mem::offset_of!(Props, name) as u32;
    x
}

/// Beginnt mitzulesen; `false` ohne Administratorrechte.
pub fn start() -> bool {
    let name = HSTRING::from(SESSION);
    let mut h = CONTROLTRACE_HANDLE::default();
    unsafe {
        let mut r = StartTraceW(&mut h, &name, &mut props().p);
        if r == ERROR_ALREADY_EXISTS {
            halt();
            r = StartTraceW(&mut h, &name, &mut props().p);
        }
        if r.is_err() {
            return false;
        }
        if EnableTraceEx2(h, &PROVIDER, EVENT_CONTROL_CODE_ENABLE_PROVIDER.0 as u32, 4, IPV4_AND_IPV6, 0, 0, None).is_err() {
            halt();
            return false;
        }
    }
    *BYTES.lock().unwrap() = Some(HashMap::new());
    RUNNING.store(true, Ordering::SeqCst);
    std::thread::spawn(|| unsafe {
        let mut name: Vec<u16> = SESSION.encode_utf16().chain([0]).collect();
        let mut log: EVENT_TRACE_LOGFILEW = std::mem::zeroed();
        log.LoggerName = PWSTR(name.as_mut_ptr());
        log.Anonymous1.ProcessTraceMode = PROCESS_TRACE_MODE_REAL_TIME | PROCESS_TRACE_MODE_EVENT_RECORD;
        log.Anonymous2.EventRecordCallback = Some(on_event);
        let t = OpenTraceW(&mut log);
        // Kehrt erst zurück, wenn das Mitlesen beendet wird.
        let _ = ProcessTrace(&[t], None, None);
        let _ = CloseTrace(t);
        RUNNING.store(false, Ordering::SeqCst);
    });
    true
}

/// Beendet das Mitlesen. Ohne das liefe es in Windows nach dem Schließen weiter.
pub fn stop() {
    if RUNNING.load(Ordering::SeqCst) {
        halt();
    }
}

fn halt() {
    let _ = unsafe { ControlTraceW(CONTROLTRACE_HANDLE::default(), &HSTRING::from(SESSION), &mut props().p, EVENT_TRACE_CONTROL_STOP) };
}

/// Übertragene Bytes je Prozess seit dem letzten Aufruf; `None`, wenn nicht mitgelesen wird.
pub fn take() -> Option<HashMap<u32, u64>> {
    if !RUNNING.load(Ordering::SeqCst) {
        return None;
    }
    BYTES.lock().unwrap().as_mut().map(std::mem::take)
}

unsafe extern "system" fn on_event(e: *mut EVENT_RECORD) {
    // SAFETY: Windows übergibt einen gültigen Datensatz mit `UserDataLength` Bytes.
    let (id, data) = unsafe {
        let e = &*e;
        if e.EventHeader.ProviderId != PROVIDER || e.UserData.is_null() {
            return;
        }
        (e.EventHeader.EventDescriptor.Id, std::slice::from_raw_parts(e.UserData.cast::<c_void>().cast::<u8>(), e.UserDataLength as usize))
    };
    if let Some((pid, size)) = transfer(id, data) {
        if let Some(m) = BYTES.lock().unwrap_or_else(|p| p.into_inner()).as_mut() {
            *m.entry(pid).or_default() += size as u64;
        }
    }
}

/// (Prozess, Bytes) aus einem Ereignis über gesendete oder empfangene Daten
fn transfer(id: u16, data: &[u8]) -> Option<(u32, u32)> {
    // TCP und UDP, jeweils IPv4 und IPv6
    if !matches!(id, 10 | 11 | 26 | 27 | 42 | 43 | 58 | 59) {
        return None;
    }
    let n = |i: usize| Some(u32::from_le_bytes(data.get(i..i + 4)?.try_into().ok()?));
    Some((n(0)?, n(4)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_events() {
        let mut d = Vec::new();
        d.extend(4711u32.to_le_bytes());
        d.extend(1500u32.to_le_bytes());
        d.extend([0; 12]);
        assert_eq!(transfer(11, &d), Some((4711, 1500)));
        assert_eq!(transfer(58, &d), Some((4711, 1500)));
        assert_eq!(transfer(12, &d), None); // Verbindungsaufbau
        assert_eq!(transfer(11, &d[..6]), None);
    }

    /// Nur als Administrator: überträgt 20 MB über eine lokale Verbindung.
    #[test]
    #[ignore = "braucht Administratorrechte"]
    fn live_transfer() {
        use std::io::{Read, Write};
        assert!(start(), "keine Administratorrechte?");
        std::thread::sleep(std::time::Duration::from_millis(500));
        take();
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let a = l.local_addr().unwrap();
        let t = std::thread::spawn(move || std::net::TcpStream::connect(a).unwrap().write_all(&vec![1; 20_000_000]).unwrap());
        let mut v = Vec::new();
        l.accept().unwrap().0.read_to_end(&mut v).unwrap();
        t.join().unwrap();
        std::thread::sleep(std::time::Duration::from_secs(3));
        let n = take().unwrap().get(&std::process::id()).copied().unwrap_or(0);
        stop();
        println!("gemessen: {n}");
        assert!((20_000_000..=44_000_000).contains(&n), "{n}");
    }
}
