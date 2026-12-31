use std::collections::HashMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub name: String,
    pub load: Option<f32>,
    pub used: u64,
    pub size: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Share {
    pub load: Option<f32>,
    pub memory: u64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sample {
    pub cards: Vec<Card>,
    pub processes: HashMap<u32, Share>,
}

#[cfg(any(test, windows))]
fn field<'a>(instance: &'a str, name: &str) -> Option<&'a str> {
    let at = instance.find(name)? + name.len();
    Some(&instance[at..])
}

#[cfg(any(test, windows))]
fn luid(instance: &str) -> Option<u64> {
    let mut parts = field(instance, "luid_0x")?.split('_');
    let (high, low) = (u64::from_str_radix(parts.next()?, 16).ok()?, parts.next()?.strip_prefix("0x")?);
    Some(high << 32 | u64::from_str_radix(low, 16).ok()?)
}

#[cfg(any(test, windows))]
fn pid(instance: &str) -> Option<u32> {
    field(instance, "pid_")?.split('_').next()?.parse().ok()
}

#[cfg(any(test, windows))]
fn combine(cards: &[(u64, Card)], engines: &[(String, f64)], processes: &[(String, f64)], adapters: &[(String, f64)]) -> Option<Sample> {
    let mut total: HashMap<(u64, &str), f64> = HashMap::new();
    let mut each: HashMap<(u32, u64, &str), f64> = HashMap::new();
    for (instance, value) in engines {
        let (Some(pid), Some(luid), Some(engine)) = (pid(instance), luid(instance), field(instance, "_phys_")) else { continue };
        *total.entry((luid, engine)).or_default() += value;
        *each.entry((pid, luid, engine)).or_default() += value;
    }
    let mut sample = Sample { cards: cards.iter().map(|c| c.1.clone()).collect(), ..Default::default() };
    let percent = |value: f64| value.clamp(0.0, 100.0) as f32;
    for (card, (id, _)) in sample.cards.iter_mut().zip(cards) {
        card.load = total.iter().filter(|(key, _)| key.0 == *id).map(|(_, v)| percent(*v)).reduce(f32::max);
        card.used = adapters.iter().filter(|(instance, _)| luid(instance) == Some(*id)).map(|(_, v)| *v as u64).sum();
    }
    for ((pid, ..), value) in each {
        let load = &mut sample.processes.entry(pid).or_default().load;
        *load = Some(load.unwrap_or(0.0).max(percent(value)));
    }
    for (instance, value) in processes {
        if let Some(pid) = pid(instance) {
            sample.processes.entry(pid).or_default().memory += *value as u64;
        }
    }
    (!sample.cards.is_empty() && (!engines.is_empty() || !adapters.is_empty())).then_some(sample)
}

#[cfg(windows)]
mod system {
    use super::{Card, Sample, combine};
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE, IDXGIFactory1};
    use windows::Win32::System::Performance::{
        PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA, PDH_FMT, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA, PdhAddEnglishCounterW,
        PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW, PdhOpenQueryW,
    };
    use windows::core::{PCWSTR, w};

    const UNCAPPED: PDH_FMT = PDH_FMT(PDH_FMT_DOUBLE.0 | 0x8000);

    pub struct Gpu {
        query: PDH_HQUERY,
        counters: [PDH_HCOUNTER; 3],
        cards: Vec<(u64, Card)>,
    }

    fn cards() -> Vec<(u64, Card)> {
        let mut found = vec![];
        unsafe {
            let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return found };
            for index in 0..16 {
                let Ok(desc) = factory.EnumAdapters1(index).and_then(|adapter| adapter.GetDesc1()) else { break };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let end = desc.Description.iter().position(|c| *c == 0).unwrap_or(desc.Description.len());
                let id = (desc.AdapterLuid.HighPart as u32 as u64) << 32 | desc.AdapterLuid.LowPart as u64;
                if found.iter().any(|c: &(u64, Card)| c.0 == id) {
                    continue;
                }
                found.push((id, Card { name: String::from_utf16_lossy(&desc.Description[..end]), size: desc.DedicatedVideoMemory as u64, ..Default::default() }));
            }
        }
        found
    }

    fn values(counter: PDH_HCOUNTER) -> Vec<(String, f64)> {
        let (mut size, mut count) = (0, 0);
        let mut items: Vec<PDH_FMT_COUNTERVALUE_ITEM_W> = vec![];
        for _ in 0..4 {
            let buffer = (!items.is_empty()).then_some(items.as_mut_ptr());
            match unsafe { PdhGetFormattedCounterArrayW(counter, UNCAPPED, &mut size, &mut count, buffer) } {
                0 if !items.is_empty() => {
                    let valid = |item: &&PDH_FMT_COUNTERVALUE_ITEM_W| matches!(item.FmtValue.CStatus, PDH_CSTATUS_VALID_DATA | PDH_CSTATUS_NEW_DATA) && !item.szName.is_null();
                    let read = |item: &PDH_FMT_COUNTERVALUE_ITEM_W| unsafe { (item.szName.to_string().unwrap_or_default(), item.FmtValue.Anonymous.doubleValue) };
                    return items.iter().take(count as usize).filter(valid).map(read).collect();
                }
                PDH_MORE_DATA => {
                    items = vec![Default::default(); (size as usize).div_ceil(size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()) + 64];
                    size = (items.len() * size_of::<PDH_FMT_COUNTERVALUE_ITEM_W>()) as u32;
                }
                _ => break,
            }
        }
        vec![]
    }

    impl Gpu {
        pub fn open() -> Option<Self> {
            let cards = cards();
            if cards.is_empty() {
                return None;
            }
            let mut query = PDH_HQUERY::default();
            if unsafe { PdhOpenQueryW(PCWSTR::null(), 0, &mut query) } != 0 {
                return None;
            }
            let mut gpu = Self { query, counters: Default::default(), cards };
            let paths = [w!(r"\GPU Engine(*)\Utilization Percentage"), w!(r"\GPU Process Memory(*)\Dedicated Usage"), w!(r"\GPU Adapter Memory(*)\Dedicated Usage")];
            for (path, counter) in paths.into_iter().zip(&mut gpu.counters) {
                if unsafe { PdhAddEnglishCounterW(query, path, 0, counter) } != 0 {
                    return None;
                }
            }
            unsafe { PdhCollectQueryData(query) };
            Some(gpu)
        }

        pub fn sample(&mut self) -> Option<Sample> {
            if unsafe { PdhCollectQueryData(self.query) } != 0 {
                return None;
            }
            let [engines, processes, adapters] = self.counters.map(values);
            combine(&self.cards, &engines, &processes, &adapters)
        }
    }

    impl Drop for Gpu {
        fn drop(&mut self) {
            unsafe { PdhCloseQuery(self.query) };
        }
    }
}

#[cfg(any(test, not(windows)))]
fn smi(cards: &str, processes: &str) -> Option<Sample> {
    let mut sample = Sample::default();
    for line in cards.lines() {
        let mut parts = line.rsplitn(4, ',').map(str::trim);
        let (Some(size), Some(used), Some(load), Some(name)) = (parts.next(), parts.next(), parts.next(), parts.next()) else { continue };
        let bytes = |text: &str| text.parse::<u64>().unwrap_or(0).saturating_mul(1 << 20);
        sample.cards.push(Card { name: name.to_owned(), load: load.parse().ok(), used: bytes(used), size: bytes(size) });
    }
    for line in processes.lines() {
        if let Some((pid, used)) = line.split_once(',')
            && let (Ok(pid), Ok(used)) = (pid.trim().parse(), used.trim().parse::<u64>())
        {
            sample.processes.entry(pid).or_default().memory += used.saturating_mul(1 << 20);
        }
    }
    (!sample.cards.is_empty()).then_some(sample)
}

#[cfg(not(windows))]
mod system {
    use super::{Sample, smi};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    pub struct Gpu;

    fn query(what: &str) -> Option<String> {
        let mut child = Command::new("nvidia-smi").args([what, "--format=csv,noheader,nounits"]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
        let end = Instant::now() + Duration::from_secs(5);
        while child.try_wait().ok()?.is_none() {
            if Instant::now() > end {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        let out = child.wait_with_output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    }

    impl Gpu {
        pub fn open() -> Option<Self> {
            query("--query-gpu=name").map(|_| Self)
        }

        pub fn sample(&mut self) -> Option<Sample> {
            smi(&query("--query-gpu=name,utilization.gpu,memory.used,memory.total")?, &query("--query-compute-apps=pid,used_memory").unwrap_or_default())
        }
    }
}

pub use system::Gpu;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_engine_and_memory_counters_up_per_card_and_process() {
        let card = |name: &str| Card { name: name.into(), size: 8 << 30, ..Default::default() };
        let cards = [(0xABCD, card("Big")), (0x1_0000_0002, card("Small"))];
        let of = |list: &[(&str, f64)]| list.iter().map(|(n, v)| ((*n).to_owned(), *v)).collect::<Vec<_>>();
        let engines = of(&[
            ("pid_10_luid_0x00000000_0x0000ABCD_phys_0_eng_0_engtype_3D", 30.0),
            ("pid_11_luid_0x00000000_0x0000ABCD_phys_0_eng_0_engtype_3D", 25.0),
            ("pid_10_luid_0x00000000_0x0000ABCD_phys_0_eng_5_engtype_Compute_0", 40.0),
            ("pid_10_luid_0x00000001_0x00000002_phys_0_eng_0_engtype_3D", 170.0),
            ("_Total", 9.0),
        ]);
        let processes = of(&[("pid_10_luid_0x00000000_0x0000ABCD_phys_0", 100.0), ("pid_10_luid_0x00000001_0x00000002_phys_0", 20.0)]);
        let adapters = of(&[("luid_0x00000000_0x0000ABCD_phys_0", 500.0)]);
        let sample = combine(&cards, &engines, &processes, &adapters).unwrap();
        assert_eq!((sample.cards[0].load, sample.cards[0].used), (Some(55.0), 500));
        assert_eq!((sample.cards[1].load, sample.cards[1].used), (Some(100.0), 0));
        assert_eq!(sample.processes[&10], Share { load: Some(100.0), memory: 120 });
        assert_eq!(sample.processes[&11], Share { load: Some(25.0), memory: 0 });
        assert_eq!(combine(&[], &engines, &processes, &adapters), None);
        assert_eq!(combine(&cards, &[], &[], &[]), None);
    }

    #[test]
    fn reads_nvidia_smi_tables() {
        let sample = smi("NVIDIA RTX 5060, Laptop, 12, 1024, 8192\nTesla, [N/A], [N/A], 100\nbroken\n", "42, 512\n42, 8\n7, [N/A]\n").unwrap();
        assert_eq!(sample.cards[0], Card { name: "NVIDIA RTX 5060, Laptop".into(), load: Some(12.0), used: 1 << 30, size: 8 << 30 });
        assert_eq!((sample.cards.len(), sample.cards[1].load), (2, None));
        assert_eq!(sample.processes, HashMap::from([(42, Share { load: None, memory: 520 << 20 })]));
        assert_eq!(smi("", ""), None);
    }

    #[cfg(windows)]
    #[test]
    fn asks_this_computer_without_failing() {
        if let Some(sample) = Gpu::open().and_then(|mut gpu| gpu.sample()) {
            assert!(sample.cards.iter().all(|c| !c.name.is_empty() && c.load.is_none_or(|l| (0.0..=100.0).contains(&l))));
        }
    }
}
