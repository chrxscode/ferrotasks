//! Auslastung der Grafikkarten je Prozess, aus den Leistungsindikatoren von
//! Windows. Braucht keine Adminrechte und öffnet keine Prozesse.

use std::collections::HashMap;

use windows::Win32::System::Performance::{
    PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData,
    PdhGetFormattedCounterArrayW, PdhOpenQueryW,
};
use windows::core::w;

/// Ein Rechenwerk einer Grafikkarte, z. B. 3D oder Videodekodierung
type Engine = u32;

pub struct Gpu {
    query: PDH_HQUERY,
    counter: PDH_HCOUNTER,
    buf: Vec<u64>,
    engines: HashMap<String, Engine>,
}

/// Auslastung in Prozent je Prozess und Rechenwerk
#[derive(Default, Debug)]
pub struct Load(pub Vec<(u32, Engine, f32)>);

// SAFETY: Die Abfrage gehört immer nur einem Thread auf einmal.
unsafe impl Send for Gpu {}

impl Gpu {
    /// `None` auf Systemen ohne diese Indikatoren (z. B. manche Server)
    pub fn new() -> Option<Self> {
        let mut g = Gpu { query: PDH_HQUERY::default(), counter: PDH_HCOUNTER::default(), buf: Vec::new(), engines: HashMap::new() };
        unsafe {
            if PdhOpenQueryW(None, 0, &mut g.query) != 0 {
                return None;
            }
            if PdhAddEnglishCounterW(g.query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut g.counter) != 0 {
                return None;
            }
            PdhCollectQueryData(g.query);
        }
        Some(g)
    }

    /// Mittel seit dem letzten Aufruf; `None`, wenn Windows nichts liefert.
    pub fn read(&mut self) -> Option<Load> {
        unsafe {
            if PdhCollectQueryData(self.query) != 0 {
                return None;
            }
            let mut n = 0u32;
            loop {
                let mut size = (self.buf.len() * 8) as u32;
                let p = if self.buf.is_empty() { None } else { Some(self.buf.as_mut_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>()) };
                match PdhGetFormattedCounterArrayW(self.counter, PDH_FMT_DOUBLE, &mut size, &mut n, p) {
                    0 => break,
                    PDH_MORE_DATA => self.buf.resize(size as usize / 8 + 1024, 0),
                    _ => return None,
                }
            }
            if self.buf.is_empty() {
                return Some(Load::default());
            }
            let items = std::slice::from_raw_parts(self.buf.as_ptr().cast::<PDH_FMT_COUNTERVALUE_ITEM_W>(), n as usize);
            let mut out = Vec::new();
            for i in items {
                let v = i.FmtValue.Anonymous.doubleValue as f32;
                // Status 0 und 1: gültiger Wert
                if i.FmtValue.CStatus > 1 || v.is_nan() || v <= 0.0 {
                    continue;
                }
                let name = String::from_utf16_lossy(i.szName.as_wide());
                let Some((pid, engine)) = parse(&name) else { continue };
                let next = self.engines.len() as u32;
                let e = *self.engines.entry(engine.to_string()).or_insert(next);
                out.push((pid, e, v.min(100.0)));
            }
            Some(Load(out))
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe { PdhCloseQuery(self.query) };
    }
}

/// `pid_1234_luid_0x0_0xD1E2_phys_0_eng_0_engtype_3D` → (1234, Rechenwerk)
fn parse(name: &str) -> Option<(u32, &str)> {
    let (pid, engine) = name.strip_prefix("pid_")?.split_once('_')?;
    Some((pid.parse().ok()?, engine))
}

impl Load {
    /// Das am stärksten ausgelastete Rechenwerk zählt, wie im Windows-Taskmanager:
    /// zusammengerechnet je Gruppe (Prozess, Programm oder alles).
    pub fn by<K: std::hash::Hash + Eq + Copy>(&self, group: impl Fn(u32) -> Option<K>) -> HashMap<K, f32> {
        let mut sums: HashMap<(K, Engine), f32> = HashMap::new();
        for (pid, e, v) in &self.0 {
            if let Some(k) = group(*pid) {
                *sums.entry((k, *e)).or_default() += v;
            }
        }
        let mut out = HashMap::new();
        for ((k, _), v) in sums {
            let m = out.entry(k).or_insert(0.0f32);
            *m = m.max(v.min(100.0));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(parse("pid_1234_luid_0x0_0xD1E2_phys_0_eng_0_engtype_3D"), Some((1234, "luid_0x0_0xD1E2_phys_0_eng_0_engtype_3D")));
        assert_eq!(parse("_Total"), None);
        assert_eq!(parse("pid_x_y"), None);
    }

    #[test]
    fn busiest_engine_counts() {
        // Prozess 1 und 2 gehören zusammen; Werk 0 = 3D, Werk 1 = Video
        let l = Load(vec![(1, 0, 30.0), (2, 0, 25.0), (1, 1, 40.0), (3, 0, 60.0)]);
        let per = l.by(Some);
        assert_eq!((per[&1], per[&2], per[&3]), (40.0, 25.0, 60.0));
        let app = l.by(|p| if p < 3 { Some('a') } else { None });
        assert_eq!((app.len(), app[&'a']), (1, 55.0));
        assert_eq!(l.by(|_| Some(()))[&()], 100.0);
    }

    #[test]
    #[ignore = "gibt nur Werte aus"]
    fn print_gpu() {
        let t = std::time::Instant::now();
        let mut g = Gpu::new().expect("keine GPU-Indikatoren");
        println!("Öffnen {} ms", t.elapsed().as_millis());
        for i in 0..4 {
            std::thread::sleep(std::time::Duration::from_secs(2));
            let t = std::time::Instant::now();
            let l = g.read().unwrap();
            println!("Lesen {:.1} ms, gesamt {:?}", t.elapsed().as_secs_f32() * 1000.0, l.by(|_| Some(())).values().next());
            if i == 3 {
                let mut v: Vec<_> = l.by(Some).into_iter().collect();
                v.sort_by(|a, b| b.1.total_cmp(&a.1));
                v.iter().take(8).for_each(|(p, x)| println!("G {p} {x:.2}"));
            }
        }
    }
}
