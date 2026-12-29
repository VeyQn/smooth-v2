//! Load and memory of the graphics card, as Task Manager counts them.
use std::collections::HashMap;
use windows::core::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::System::Performance::*;

#[derive(Clone, Debug, PartialEq, Default)]
pub struct Gpu {
    pub name: String,
    /// 0–1.
    pub load: f32,
    /// Memory of its own. Zero for graphics that borrow the computer's.
    pub mem_used: u64,
    pub mem_total: u64,
}

/// Below this it is only what the firmware sets aside for built-in graphics.
const OWN_MEMORY: u64 = 1 << 30;

struct Adapter {
    id: String,
    name: String,
    memory: u64,
}

/// Counters that are open only while something shows them.
pub struct Reader {
    query: PDH_HQUERY,
    engines: PDH_HCOUNTER,
    memory: PDH_HCOUNTER,
    adapters: Vec<Adapter>,
    /// The share of each process at the last reading.
    pub processes: HashMap<u32, f32>,
}
impl Drop for Reader {
    fn drop(&mut self) {
        unsafe {
            PdhCloseQuery(self.query);
        }
    }
}

impl Reader {
    pub fn new() -> Option<Reader> {
        unsafe {
            let mut query = PDH_HQUERY::default();
            if PdhOpenQueryW(None, 0, &mut query) != 0 {
                return None;
            }
            let mut r = Reader { query, engines: Default::default(), memory: Default::default(), adapters: vec![], processes: HashMap::new() };
            if PdhAddEnglishCounterW(query, w!(r"\GPU Engine(*)\Utilization Percentage"), 0, &mut r.engines) != 0 {
                return None;
            }
            // Without it there is still the load.
            let _ = PdhAddEnglishCounterW(query, w!(r"\GPU Adapter Memory(*)\Dedicated Usage"), 0, &mut r.memory);
            // The load is what happened between two looks.
            PdhCollectQueryData(query);
            r.adapters = adapters().unwrap_or_default();
            Some(r)
        }
    }

    pub fn read(&mut self) -> Option<Gpu> {
        if unsafe { PdhCollectQueryData(self.query) } != 0 {
            return None;
        }
        let engines = values(self.engines)?;
        self.processes = processes(&engines);
        let loads = loads(&engines);
        let main = self.adapters.iter().max_by_key(|a| a.memory).map(|a| a.id.as_str());
        let (id, load) = busiest(&loads, main)?;
        let known = self.adapters.iter().find(|a| a.id == id);
        let mem_total = known.map(|a| a.memory).filter(|m| *m >= OWN_MEMORY).unwrap_or(0);
        let mem_used = if mem_total == 0 { 0.0 } else { values(self.memory).unwrap_or_default().iter().filter(|(n, _)| n.starts_with(&id)).map(|v| v.1).sum() };
        Some(Gpu { name: known.map(|a| a.name.clone()).unwrap_or_default(), load, mem_used: (mem_used as u64).min(mem_total), mem_total })
    }
}

fn values(c: PDH_HCOUNTER) -> Option<Vec<(String, f64)>> {
    if c.is_invalid() {
        return None;
    }
    unsafe {
        // Processes can start between the two calls.
        for _ in 0..3 {
            let (mut bytes, mut n) = (0u32, 0u32);
            if PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut n, None) != PDH_MORE_DATA {
                return None;
            }
            let mut buf = vec![PDH_FMT_COUNTERVALUE_ITEM_W::default(); bytes as usize / size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>() + 1];
            match PdhGetFormattedCounterArrayW(c, PDH_FMT_DOUBLE, &mut bytes, &mut n, Some(buf.as_mut_ptr())) {
                0 => {
                    // 0 and 1 are the two kinds of valid data.
                    let valid = buf.iter().take(n as usize).filter(|i| i.FmtValue.CStatus <= 1 && !i.szName.is_null());
                    return Some(valid.map(|i| (i.szName.to_string().unwrap_or_default().to_ascii_lowercase(), i.FmtValue.Anonymous.doubleValue)).collect());
                }
                PDH_MORE_DATA => continue,
                _ => return None,
            }
        }
    }
    None
}

/// `pid_12_luid_0x0_0x1_phys_0_eng_3_engtype_3d`: the process, the adapter and the engine on it.
fn parts(name: &str) -> Option<(u32, &str, &str)> {
    let (pid, rest) = name.strip_prefix("pid_")?.split_once('_')?;
    let engine = rest.split_once("_engtype")?.0;
    Some((pid.parse().ok()?, engine.split_once("_phys_")?.0, engine))
}

/// An adapter is as busy as its busiest engine; the processes on one engine add up.
fn loads(list: &[(String, f64)]) -> HashMap<String, f32> {
    let mut engines: HashMap<&str, (&str, f64)> = HashMap::new();
    for (name, v) in list {
        if let Some((_, adapter, engine)) = parts(name) {
            engines.entry(engine).or_insert((adapter, 0.0)).1 += v;
        }
    }
    let mut out = HashMap::new();
    for (adapter, v) in engines.into_values() {
        let most = out.entry(adapter.to_owned()).or_insert(0.0f32);
        *most = most.max((v / 100.0).clamp(0.0, 1.0) as f32);
    }
    out
}

fn processes(list: &[(String, f64)]) -> HashMap<u32, f32> {
    let mut out = HashMap::new();
    for (name, v) in list {
        if let Some((pid, ..)) = parts(name) {
            let most = out.entry(pid).or_insert(0.0f32);
            *most = most.max((v / 100.0).clamp(0.0, 1.0) as f32);
        }
    }
    out
}

/// The card with the most memory, unless another one clearly does the work.
fn busiest(loads: &HashMap<String, f32>, main: Option<&str>) -> Option<(String, f32)> {
    let top = loads.iter().max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))?;
    let own = main.and_then(|m| loads.get_key_value(m)).filter(|m| *m.1 + 0.1 >= *top.1);
    own.or(Some(top)).map(|(k, v)| (k.clone(), *v))
}

fn adapters() -> Result<Vec<Adapter>> {
    let mut out = vec![];
    unsafe {
        let f: IDXGIFactory1 = CreateDXGIFactory1()?;
        let mut i = 0;
        while let Ok(a) = f.EnumAdapters1(i) {
            i += 1;
            let d = a.GetDesc1()?;
            if d.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 == 0 {
                let id = format!("luid_0x{:08x}_0x{:08x}", d.AdapterLuid.HighPart, d.AdapterLuid.LowPart);
                out.push(Adapter { id, name: crate::util::text(&d.Description), memory: d.DedicatedVideoMemory as u64 });
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list() -> Vec<(String, f64)> {
        [
            ("pid_10_luid_0x0_0xa_phys_0_eng_0_engtype_3d", 40.0),
            ("pid_20_luid_0x0_0xa_phys_0_eng_0_engtype_3d", 20.0),
            ("pid_20_luid_0x0_0xa_phys_0_eng_6_engtype_videoencode", 35.0),
            ("pid_20_luid_0x0_0xb_phys_0_eng_0_engtype_3d", 5.0),
            ("something else", 99.0),
        ]
        .map(|(n, v)| (n.to_string(), v))
        .to_vec()
    }

    #[test]
    fn load_is_the_busiest_engine_and_not_their_sum() {
        let l = loads(&list());
        assert_eq!(l.len(), 2);
        assert!((l["luid_0x0_0xa"] - 0.6).abs() < 1e-6);
        assert!((l["luid_0x0_0xb"] - 0.05).abs() < 1e-6);
        assert!(loads(&[("pid_1_luid_0x0_0xa_phys_0_eng_0_engtype_3d".into(), 180.0)]).values().all(|v| *v == 1.0));
        let p = processes(&list());
        assert!((p[&10] - 0.4).abs() < 1e-6 && (p[&20] - 0.35).abs() < 1e-6);
    }

    #[test]
    fn the_main_card_stays_unless_another_one_works() {
        let l = |a, b| HashMap::from([("a".to_string(), a), ("b".to_string(), b)]);
        assert_eq!(busiest(&l(0.02, 0.05), Some("a")).unwrap().0, "a");
        assert_eq!(busiest(&l(0.02, 0.5), Some("a")).unwrap().0, "b");
        assert_eq!(busiest(&l(0.3, 0.1), None).unwrap().0, "a");
        assert_eq!(busiest(&HashMap::new(), Some("a")), None);
    }

    #[test]
    fn this_computer_can_be_read() {
        // A machine without a graphics driver has no such counters.
        let Some(mut r) = Reader::new() else { return };
        std::thread::sleep(std::time::Duration::from_millis(300));
        if let Some(g) = r.read() {
            eprintln!("{g:?}, {} processes", r.processes.len());
            assert!((0.0..=1.0).contains(&g.load) && g.mem_used <= g.mem_total);
        }
    }
}
