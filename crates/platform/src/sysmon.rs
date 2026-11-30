//! Moniteur système pour l'écran de debug (F3).
//!
//! Un thread mesure une fois par seconde :
//! - CPU et RAM (processus + système) via `sysinfo`, toutes plateformes ;
//! - GPU et VRAM :
//!   * Windows : DXGI (`QueryVideoMemoryInfo` → VRAM du processus et budget,
//!     `DedicatedVideoMemory` → VRAM totale) et compteurs de performance PDH
//!     (`GPU Engine` → utilisation, `GPU Adapter Memory` → VRAM utilisée), les mêmes
//!     sources que le Gestionnaire des tâches ;
//!   * Linux : sysfs des pilotes `amdgpu` (`gpu_busy_percent`, `mem_info_vram_*`).
//!
//! Ce qui n'est pas disponible reste à `None` et s'affiche « n/d ».

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use sysinfo::{
    CpuRefreshKind, MemoryRefreshKind, Pid, ProcessRefreshKind, ProcessesToUpdate, RefreshKind,
    System,
};

#[derive(Clone, Debug, Default)]
pub struct SysStats {
    pub cpu_name: String,
    pub cpu_threads: usize,
    /// Utilisation CPU du processus, en % de la machine entière (0..100).
    pub cpu_process: f32,
    /// Utilisation CPU globale (0..100).
    pub cpu_system: f32,
    pub ram_process: u64,
    pub ram_used: u64,
    pub ram_total: u64,
    /// Utilisation du GPU, toutes applications confondues (0..100).
    pub gpu_usage: Option<f32>,
    /// Part du GPU utilisée par ce processus (0..100).
    pub gpu_process: Option<f32>,
    pub vram_process: Option<u64>,
    pub vram_used: Option<u64>,
    pub vram_total: Option<u64>,
    pub vram_budget: Option<u64>,
    /// (v356) Température du processeur (°C), d'après les zones thermiques que Windows donne
    /// sans droits d'administrateur (compteur « Thermal Zone Information ») : la plus chaude.
    pub cpu_temp: Option<f32>,
    /// (v426) Moteur 3D de la carte du jeu (celle où il travaille le plus) : la part de ce
    /// processus, et celle de chacun des autres programmes qui s'en servent (numéro de
    /// processus, %), les plus gourmands d'abord. Le temps que la carte passe pour eux est pris
    /// sur les images du jeu (« entre deux images » des bilans, à-coups dans les passes).
    pub gpu3d_self: Option<f32>,
    pub gpu3d_others: Vec<(u32, f32)>,
    /// (v430) Le moteur 3D des autres cartes graphiques (sur un PC portable, la carte intégrée
    /// qui montre l'image : bureau de Windows, navigateur des écrans) : (carte, numéro de
    /// processus, %), ce jeu compris.
    pub gpu3d_elsewhere: Vec<(String, u32, f32)>,
}

pub struct SysMonitor {
    stats: Arc<Mutex<SysStats>>,
    gpu_name: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl SysMonitor {
    pub fn start() -> Self {
        let stats = Arc::new(Mutex::new(SysStats::default()));
        let gpu_name = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));
        let thread = {
            let (stats, gpu_name, stop) = (stats.clone(), gpu_name.clone(), stop.clone());
            std::thread::Builder::new()
                .name("minelib-sysmon".into())
                .spawn(move || monitor_loop(stats, gpu_name, stop))
                .ok()
        };
        Self {
            stats,
            gpu_name,
            stop,
            thread,
        }
    }

    /// Nom du GPU utilisé par le rendu, pour choisir le bon adaptateur.
    pub fn set_gpu_name(&self, name: &str) {
        *self.gpu_name.lock().unwrap() = Some(name.to_owned());
    }

    pub fn latest(&self) -> SysStats {
        self.stats.lock().unwrap().clone()
    }
}

impl Drop for SysMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

fn monitor_loop(
    out: Arc<Mutex<SysStats>>,
    gpu_name: Arc<Mutex<Option<String>>>,
    stop: Arc<AtomicBool>,
) {
    // Mesures système désactivables (diagnostic, Wine).
    if std::env::var_os("MINELIB_NO_PDH").is_some() {
        return;
    }
    let pid = sysinfo::get_current_pid().ok();
    let mut sys = System::new_with_specifics(
        RefreshKind::nothing()
            .with_cpu(CpuRefreshKind::everything())
            .with_memory(MemoryRefreshKind::everything()),
    );
    let mut gpu = gpu::GpuProbe::new();
    // (v426) Les autres programmes sur la carte du jeu, cumulés sur 10 s (voir `GpuShare`).
    let mut share = GpuShare::default();

    while !stop.load(Ordering::Relaxed) {
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        if let Some(pid) = pid {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&[pid]),
                true,
                ProcessRefreshKind::nothing().with_cpu().with_memory(),
            );
        }
        let threads = sys.cpus().len().max(1);
        let proc = pid.and_then(|p: Pid| sys.process(p));

        let mut s = SysStats {
            cpu_name: sys
                .cpus()
                .first()
                .map(|c| c.brand().trim().to_owned())
                .unwrap_or_default(),
            cpu_threads: threads,
            // sysinfo donne le % d'un seul cœur : on ramène à la machine entière.
            cpu_process: proc.map(|p| p.cpu_usage() / threads as f32).unwrap_or(0.0),
            cpu_system: sys.global_cpu_usage(),
            ram_process: proc.map(|p| p.memory()).unwrap_or(0),
            ram_used: sys.used_memory(),
            ram_total: sys.total_memory(),
            ..Default::default()
        };
        let name = gpu_name.lock().unwrap().clone();
        gpu.sample(name.as_deref(), pid.map(|p| p.as_u32()), &mut s);
        share.add(&mut sys, &s);
        *out.lock().unwrap() = s;

        // Attente de 1 s, interruptible.
        for _ in 0..10 {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
}

/// (v426) « Vise 175 FPS au plus bas et au moins 200 de moyenne » (Viendax, 30 novembre) : dans
/// sa scène de soirée, la carte passe environ 2 ms par image hors du jeu (« entre deux images »
/// des bilans) et des passes prennent d'un coup 3 à 5 ms. Toutes les 10 s, le journal dit quels
/// programmes se servent du moteur 3D de la carte du jeu, et combien : le bureau de Windows
/// (dwm), le navigateur des écrans (msedgewebview2), un enregistrement, un fond d'écran animé…
#[derive(Default)]
struct GpuShare {
    samples: u32,
    own: f64,
    others: std::collections::HashMap<u32, f64>,
    names: std::collections::HashMap<u32, String>,
    /// (v430) Les autres cartes : (carte, processus) → somme des %.
    elsewhere: std::collections::HashMap<(String, u32), f64>,
    /// (v430) Compositions et rafraîchissements du bureau de Windows à la dernière mesure.
    #[cfg_attr(not(windows), allow(dead_code))]
    dwm_last: Option<(u64, u64, std::time::Instant)>,
}

impl GpuShare {
    const EVERY: u32 = 10;

    fn add(&mut self, sys: &mut System, s: &SysStats) {
        let Some(own) = s.gpu3d_self else {
            return;
        };
        self.samples += 1;
        self.own += f64::from(own);
        for (pid, v) in &s.gpu3d_others {
            *self.others.entry(*pid).or_default() += f64::from(*v);
        }
        for (card, pid, v) in &s.gpu3d_elsewhere {
            *self.elsewhere.entry((card.clone(), *pid)).or_default() += f64::from(*v);
        }
        if self.samples < Self::EVERY {
            return;
        }
        let n = f64::from(self.samples);
        let mut list: Vec<(u32, f64)> = self.others.drain().map(|(p, v)| (p, v / n)).collect();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let mut elsewhere: Vec<((String, u32), f64)> = self.elsewhere.drain().map(|(k, v)| (k, v / n)).collect();
        elsewhere.sort_by(|a, b| b.1.total_cmp(&a.1));
        let unknown: Vec<Pid> = list
            .iter()
            .map(|(p, _)| *p)
            .chain(elsewhere.iter().map(|((_, p), _)| *p))
            .filter(|p| !self.names.contains_key(p))
            .map(Pid::from_u32)
            .collect();
        if !unknown.is_empty() {
            sys.refresh_processes_specifics(
                ProcessesToUpdate::Some(&unknown),
                false,
                ProcessRefreshKind::nothing(),
            );
            for p in unknown {
                let name = sys
                    .process(p)
                    .map(|x| x.name().to_string_lossy().into_owned())
                    .unwrap_or_else(|| format!("processus {}", p.as_u32()));
                self.names.insert(p.as_u32(), name);
            }
        }
        let total: f64 = list.iter().map(|(_, v)| v).sum();
        let shown: Vec<String> = list
            .iter()
            .filter(|(_, v)| *v >= 0.5)
            .take(6)
            .map(|(p, v)| format!("{} {:.0} %", self.names.get(p).map_or("?", String::as_str), v))
            .collect();
        log::info!(
            "carte graphique, moteur 3D (moyenne sur {} s) : ce jeu {:.0} %, autres programmes {:.0} %{}",
            self.samples,
            self.own / n,
            total,
            if shown.is_empty() { String::new() } else { format!(" ({})", shown.join(", ")) }
        );
        // (v430) Les autres cartes (sur un portable, l'intégrée qui montre l'image) : la part de
        // chaque programme sur leur moteur 3D. Une carte qui montre l'image et qui est pleine
        // fait attendre la présentation des images du jeu.
        let me = sysinfo::get_current_pid().ok().map(|p| p.as_u32());
        let mut cards: Vec<String> = elsewhere.iter().map(|((c, _), _)| c.clone()).collect();
        cards.sort();
        cards.dedup();
        for card in cards {
            let rows: Vec<(u32, f64)> = elsewhere.iter().filter(|((c, _), _)| *c == card).map(|((_, p), v)| (*p, *v)).collect();
            let sum: f64 = rows.iter().map(|(_, v)| v).sum();
            if sum < 0.5 {
                continue;
            }
            let parts: Vec<String> = rows
                .iter()
                .filter(|(_, v)| *v >= 0.5)
                .take(6)
                .map(|(p, v)| {
                    let who = if Some(*p) == me { "ce jeu" } else { self.names.get(p).map_or("?", String::as_str) };
                    format!("{who} {v:.0} %")
                })
                .collect();
            log::info!(
                "autre carte graphique « {card} », moteur 3D (moyenne sur {} s) : {sum:.0} %{}",
                self.samples,
                if parts.is_empty() { String::new() } else { format!(" ({})", parts.join(", ")) }
            );
        }
        self.log_dwm();
        self.samples = 0;
        self.own = 0.0;
    }

    /// (v430) Le bureau de Windows : combien de fois par seconde il a composé l'écran (une image
    /// qui bouge sur l'écran, une vidéo, un curseur : il recompose), et l'écran.
    #[cfg(windows)]
    fn log_dwm(&mut self) {
        let Some((frames, refreshes, hz)) = gpu::dwm_timing() else {
            return;
        };
        let now = std::time::Instant::now();
        if let Some((f0, r0, t0)) = self.dwm_last {
            let dt = now.duration_since(t0).as_secs_f64().max(1e-3);
            // (v436) Sous Windows 11, ses compteurs ne bougent plus (« 0 compositions/s » à
            // chaque relevé, 30 novembre) : seulement quand ils bougent. (v437) Ils bougent à
            // peine (moins d'une fois par seconde : « 0 compositions/s » toutes les 10 s avec
            // la v436) : seulement à une par seconde au moins.
            let per_s = |a: u64, b: u64| a.saturating_sub(b) as f64 / dt;
            if per_s(frames, f0) >= 1.0 || per_s(refreshes, r0) >= 1.0 {
                log::info!(
                    "bureau de Windows (dwm) : {:.0} compositions/s, écran à {hz:.0} Hz ({:.0} rafraîchissements/s)",
                    per_s(frames, f0),
                    per_s(refreshes, r0),
                );
            }
        } else {
            log::info!("bureau de Windows (dwm) : écran à {hz:.0} Hz");
        }
        self.dwm_last = Some((frames, refreshes, now));
    }

    #[cfg(not(windows))]
    fn log_dwm(&mut self) {}
}

// ------------------------------------------------------------------ Windows

#[cfg(windows)]
mod gpu {
    use super::SysStats;
    use std::collections::HashMap;
    use windows::core::{Interface, PCWSTR};
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::System::Performance::*;

    pub struct GpuProbe {
        adapter: Option<IDXGIAdapter3>,
        adapter_for: Option<String>,
        vram_total: Option<u64>,
        pdh: Option<Pdh>,
        /// (v430) Nom de chaque carte, par son LUID (`luid_key`).
        names: HashMap<String, String>,
        /// (v430) Les cartes et leurs écrans déjà au journal.
        listed: bool,
    }

    /// (v430) Un LUID de carte écrit comme dans les compteurs de Windows (« 0x00000000_0x0000d1f3 »,
    /// en minuscules : les compteurs l'écrivent en majuscules).
    pub(super) fn luid_key(high: u32, low: u32) -> String {
        format!("0x{high:08x}_0x{low:08x}")
    }

    /// (v430) Le bureau de Windows (dwm) : compositions et rafraîchissements de l'écran depuis
    /// son démarrage, et la fréquence de l'écran (Hz).
    pub fn dwm_timing() -> Option<(u64, u64, f64)> {
        use windows::Win32::Graphics::Dwm::{DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
        let mut t = DWM_TIMING_INFO {
            cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
            ..Default::default()
        };
        // SAFETY : appel documenté, structure à sa taille.
        unsafe { DwmGetCompositionTimingInfo(windows::Win32::Foundation::HWND::default(), &mut t) }.ok()?;
        let hz = if t.rateRefresh.uiDenominator > 0 {
            f64::from(t.rateRefresh.uiNumerator) / f64::from(t.rateRefresh.uiDenominator)
        } else {
            0.0
        };
        Some((t.cFrame, t.cRefresh, hz))
    }

    impl GpuProbe {
        pub fn new() -> Self {
            Self {
                adapter: None,
                adapter_for: None,
                vram_total: None,
                pdh: Pdh::open(),
                names: HashMap::new(),
                listed: false,
            }
        }

        pub fn sample(&mut self, gpu_name: Option<&str>, pid: Option<u32>, s: &mut SysStats) {
            if self.adapter.is_none() || self.adapter_for.as_deref() != gpu_name {
                self.pick_adapter(gpu_name);
            }
            if let Some(a) = &self.adapter {
                let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
                if unsafe { a.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }
                    .is_ok()
                {
                    s.vram_process = Some(info.CurrentUsage);
                    s.vram_budget = Some(info.Budget);
                }
            }
            s.vram_total = self.vram_total;
            if let Some(p) = &mut self.pdh {
                p.sample(pid, s);
            }
            // (v430) Les autres cartes, par leur nom.
            for (card, _, _) in s.gpu3d_elsewhere.iter_mut() {
                if let Some(n) = self.names.get(card.as_str()) {
                    *card = n.clone();
                }
            }
        }

        /// Choisit l'adaptateur DXGI dont le nom correspond au GPU du rendu,
        /// sinon celui qui a le plus de VRAM dédiée.
        fn pick_adapter(&mut self, gpu_name: Option<&str>) {
            self.adapter_for = gpu_name.map(str::to_owned);
            let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else {
                return;
            };
            let mut best: Option<(bool, u64, IDXGIAdapter1)> = None;
            let mut listed = Vec::new();
            for i in 0.. {
                let Ok(a) = (unsafe { factory.EnumAdapters1(i) }) else {
                    break;
                };
                let Ok(desc) = (unsafe { a.GetDesc1() }) else {
                    continue;
                };
                if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                    continue;
                }
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..len]);
                // (v430) Son nom pour les compteurs, et les écrans du bureau branchés sur elle
                // (sur un portable, souvent la carte intégrée seule : les images de la carte du
                // jeu y sont recopiées).
                self.names.insert(
                    luid_key(desc.AdapterLuid.HighPart as u32, desc.AdapterLuid.LowPart),
                    name.trim().to_owned(),
                );
                let mut screens = 0;
                for j in 0.. {
                    let Ok(o) = (unsafe { a.EnumOutputs(j) }) else {
                        break;
                    };
                    if unsafe { o.GetDesc() }.is_ok_and(|d| d.AttachedToDesktop.as_bool()) {
                        screens += 1;
                    }
                }
                listed.push(format!(
                    "{} ({} Mo, {} écran(s) du bureau)",
                    name.trim(),
                    desc.DedicatedVideoMemory >> 20,
                    screens
                ));
                let matches = gpu_name.is_some_and(|g| g.contains(name.trim()) || name.contains(g));
                let vram = desc.DedicatedVideoMemory as u64;
                let better = match &best {
                    None => true,
                    Some((m, v, _)) => (matches, vram) > (*m, *v),
                };
                if better {
                    best = Some((matches, vram, a));
                }
            }
            if let Some((_, vram, a)) = best {
                self.vram_total = Some(vram);
                self.adapter = a.cast::<IDXGIAdapter3>().ok();
            }
            if !self.listed && !listed.is_empty() {
                self.listed = true;
                log::info!("cartes graphiques : {}", listed.join(" ; "));
            }
        }
    }

    struct Pdh {
        query: isize,
        engines: isize,
        memory: isize,
        /// (v356) Zones thermiques (en kelvins), 0 si Windows ne les donne pas.
        thermal: isize,
        primed: bool,
    }

    // Les handles PDH ne sont utilisés que depuis le thread du moniteur.
    impl Pdh {
        fn open() -> Option<Self> {
            // Compteurs GPU de Windows désactivables (absents sous Wine).
            if std::env::var_os("MINELIB_NO_PDH").is_some() {
                return None;
            }
            unsafe {
                let mut query = 0isize;
                if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
                    return None;
                }
                let mut engines = 0isize;
                let mut memory = 0isize;
                let e = PdhAddEnglishCounterW(
                    query,
                    windows::core::w!("\\GPU Engine(*)\\Utilization Percentage"),
                    0,
                    &mut engines,
                );
                let m = PdhAddEnglishCounterW(
                    query,
                    windows::core::w!("\\GPU Adapter Memory(*)\\Dedicated Usage"),
                    0,
                    &mut memory,
                );
                // (v356) La température : celle des zones thermiques de l'ACPI (souvent celle
                // du processeur sur un portable).
                let mut thermal = 0isize;
                let t = PdhAddEnglishCounterW(
                    query,
                    windows::core::w!("\\Thermal Zone Information(*)\\Temperature"),
                    0,
                    &mut thermal,
                );
                if t != 0 {
                    thermal = 0;
                }
                if e != 0 && m != 0 && t != 0 {
                    let _ = PdhCloseQuery(query);
                    return None;
                }
                let _ = PdhCollectQueryData(query);
                Some(Self {
                    query,
                    engines,
                    memory,
                    thermal,
                    primed: false,
                })
            }
        }

        fn sample(&mut self, pid: Option<u32>, s: &mut SysStats) {
            unsafe {
                if PdhCollectQueryData(self.query) != 0 {
                    return;
                }
            }
            // Les pourcentages ont besoin de deux mesures : la première est ignorée.
            if !self.primed {
                self.primed = true;
                return;
            }
            if let Some(items) = read_array(self.engines) {
                share_3d(&items, pid, s);
                // Comme le Gestionnaire des tâches : somme par type de moteur, puis le max.
                let tag = pid.map(|p| format!("pid_{p}_"));
                let mut all: HashMap<String, f64> = HashMap::new();
                let mut mine: HashMap<String, f64> = HashMap::new();
                for (name, v) in items {
                    let Some(i) = name.find("engtype_") else {
                        continue;
                    };
                    let ty = name[i..].to_owned();
                    *all.entry(ty.clone()).or_default() += v;
                    if tag.as_ref().is_some_and(|t| name.starts_with(t.as_str())) {
                        *mine.entry(ty).or_default() += v;
                    }
                }
                let max = |m: &HashMap<String, f64>| {
                    m.values().copied().fold(0.0, f64::max).min(100.0) as f32
                };
                s.gpu_usage = Some(max(&all));
                s.gpu_process = Some(max(&mine));
            }
            if let Some(items) = read_array(self.memory) {
                let used = items.iter().map(|(_, v)| *v).fold(0.0, f64::max);
                s.vram_used = Some(used as u64);
            }
            if self.thermal != 0 {
                if let Some(items) = read_array(self.thermal) {
                    // En kelvins ; de 0 à 125 °C (une zone sans sonde dit souvent 0).
                    let k = items
                        .iter()
                        .map(|(_, v)| *v)
                        .filter(|k| (273.2..398.2).contains(k))
                        .fold(f64::NAN, f64::max);
                    if k.is_finite() {
                        s.cpu_temp = Some((k - 273.15) as f32);
                    }
                }
            }
        }
    }

    /// (v426) Le moteur 3D de la carte où ce processus (`pid`) travaille le plus : sa part, et
    /// celle de chacun des autres programmes sur la même carte (voir `SysStats::gpu3d_others`).
    /// Instances du compteur : « pid_1234_luid_0x…_0x…_phys_0_eng_0_engtype_3D ».
    fn share_3d(items: &[(String, f64)], pid: Option<u32>, s: &mut SysStats) {
        let Some(me) = pid else {
            return;
        };
        fn parse(name: &str) -> Option<(u32, &str)> {
            let rest = name.strip_prefix("pid_")?;
            let (p, rest) = rest.split_once('_')?;
            let luid = rest.strip_prefix("luid_")?;
            let end = luid.find("_phys")?;
            Some((p.parse().ok()?, &luid[..end]))
        }
        let mut per: HashMap<(u32, &str), f64> = HashMap::new();
        for (name, v) in items {
            if !name.ends_with("engtype_3D") {
                continue;
            }
            if let Some(key) = parse(name) {
                *per.entry(key).or_default() += v;
            }
        }
        let Some(luid) = per
            .iter()
            .filter(|((p, _), _)| *p == me)
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map(|((_, l), _)| *l)
        else {
            return;
        };
        s.gpu3d_self = Some(per.get(&(me, luid)).copied().unwrap_or(0.0).min(100.0) as f32);
        let mut others: Vec<(u32, f32)> = per
            .iter()
            .filter(|((p, l), v)| *p != me && *l == luid && **v > 0.0)
            .map(|((p, _), v)| (*p, v.min(100.0) as f32))
            .collect();
        others.sort_by(|a, b| b.1.total_cmp(&a.1));
        s.gpu3d_others = others;
        // (v430) Les autres cartes : par LUID écrit comme `luid_key` (nommées ensuite).
        let key = |l: &str| -> Option<String> {
            let (h, lo) = l.split_once('_')?;
            let h = u32::from_str_radix(h.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
            let lo = u32::from_str_radix(lo.trim_start_matches("0x").trim_start_matches("0X"), 16).ok()?;
            Some(luid_key(h, lo))
        };
        s.gpu3d_elsewhere = per
            .iter()
            .filter(|((_, l), v)| *l != luid && **v > 0.0)
            .filter_map(|((p, l), v)| Some((key(l)?, *p, v.min(100.0) as f32)))
            .collect();
    }

    impl Drop for Pdh {
        fn drop(&mut self) {
            unsafe {
                let _ = PdhCloseQuery(self.query);
            }
        }
    }

    fn read_array(counter: isize) -> Option<Vec<(String, f64)>> {
        unsafe {
            let mut size = 0u32;
            let mut count = 0u32;
            let _ =
                PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
            if size == 0 {
                return None;
            }
            // Tampon aligné sur 8 octets pour les structures PDH.
            let mut buf = vec![0u64; (size as usize).div_ceil(8)];
            let items = buf.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W;
            if PdhGetFormattedCounterArrayW(
                counter,
                PDH_FMT_DOUBLE,
                &mut size,
                &mut count,
                Some(items),
            ) != 0
            {
                return None;
            }
            let slice = std::slice::from_raw_parts(items, count as usize);
            Some(
                slice
                    .iter()
                    .filter(|it| it.FmtValue.CStatus == 0)
                    .map(|it| {
                        (
                            it.szName.to_string().unwrap_or_default(),
                            it.FmtValue.Anonymous.doubleValue,
                        )
                    })
                    .collect(),
            )
        }
    }
}

// ------------------------------------------------------------------ Linux et autres

#[cfg(not(windows))]
mod gpu {
    use super::SysStats;

    pub struct GpuProbe;

    impl GpuProbe {
        pub fn new() -> Self {
            Self
        }

        pub fn sample(&mut self, _gpu_name: Option<&str>, _pid: Option<u32>, s: &mut SysStats) {
            #[cfg(target_os = "linux")]
            {
                let read = |card: &std::path::Path, f: &str| -> Option<u64> {
                    std::fs::read_to_string(card.join("device").join(f))
                        .ok()?
                        .trim()
                        .parse()
                        .ok()
                };
                let Ok(dir) = std::fs::read_dir("/sys/class/drm") else {
                    return;
                };
                for e in dir.flatten() {
                    let p = e.path();
                    let name = e.file_name();
                    let name = name.to_string_lossy();
                    if !name.starts_with("card") || name.contains('-') {
                        continue;
                    }
                    if let Some(busy) = read(&p, "gpu_busy_percent") {
                        s.gpu_usage = Some(busy as f32);
                        s.vram_used = read(&p, "mem_info_vram_used");
                        s.vram_total = read(&p, "mem_info_vram_total");
                        break;
                    }
                }
            }
            #[cfg(not(target_os = "linux"))]
            let _ = s;
        }
    }
}
