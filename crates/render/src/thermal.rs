//! Température de la carte graphique (NVIDIA, via `nvml.dll` fourni avec le pilote), lue
//! toutes les cinq secondes par un fil à part (jamais par celui qui dessine). Elle sert
//! au journal : sur un portable, une machine chaude explique des touches qui remontent
//! mal (le clavier est juste au-dessus) et des chutes d'images (bridage thermique).
//!
//! (v521) Et ce qui ralentit la carte (les raisons que donne son pilote, et son horloge), lu
//! quatre fois par seconde quand c'est elle qui dessine (`watch_clocks`). « Règle mes plus gros
//! drops de ma dernière session » (Viendax, 13 décembre) : ses plus grosses chutes (trois ou
//! quatre images de suite de 80 à 250 ms) ne venaient que la carte à 87-89 °C, jamais dans ses
//! parties à 67-83 °C, et même les passes au travail fixe (anticrénelage, affichage) y prenaient
//! 5 à 18 fois leur temps : la carte elle-même ralentie. Le journal dit maintenant par quoi (le
//! portable qui la freine faute de courant, la chaleur, sa limite de puissance), avec chaque image
//! bloquée et chaque minute où c'est arrivé. Pour le journal seulement : le jeu ne se bride
//! jamais lui-même (ni garde thermique, ni plafond d'images).

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};

/// Dernière température lue (°C) ; `i32::MIN` : inconnue.
static TEMP: AtomicI32 = AtomicI32::new(i32::MIN);
static STARTED: std::sync::Once = std::sync::Once::new();
/// (v521) La carte NVIDIA dessine le jeu : ses raisons de ralentir sont lues souvent.
static CLOCKS: AtomicBool = AtomicBool::new(false);
/// (v521) Raisons de ralentir vues (bits de NVML, voir `SLOWDOWNS`) depuis la dernière lecture
/// (`take_slowdowns`), et l'horloge de la carte la plus basse vue alors (MHz ; `u32::MAX` :
/// aucune).
static REASONS: AtomicU64 = AtomicU64::new(0);
static LOW_MHZ: AtomicU32 = AtomicU32::new(u32::MAX);

/// (v521) Les raisons de NVML (`nvmlClocksEventReasons`) qui ralentissent une carte au travail,
/// et ce qu'en dit le journal. (Les autres : carte au repos, réglages d'horloge, écran.)
pub const SLOWDOWNS: [(u64, &str); 5] = [
    (
        0x80,
        "le portable la freine (frein matériel : il manque de courant, chargeur trop faible ou batterie)",
    ),
    (0x40, "surchauffe (frein matériel)"),
    (0x08, "frein matériel"),
    (0x20, "chaleur (le pilote baisse son horloge)"),
    (0x04, "limite de puissance"),
];

/// Température de la carte graphique (°C), si elle est connue. Le premier appel lance
/// la lecture ; la valeur arrive un instant après.
pub fn gpu_temp() -> Option<f32> {
    STARTED.call_once(start);
    match TEMP.load(Ordering::Relaxed) {
        i32::MIN => None,
        t => Some(t as f32),
    }
}

/// (v521) La carte NVIDIA est celle qui dessine le jeu (`on`) : ses raisons de ralentir sont
/// lues quatre fois par seconde (sinon, rien de plus que la température toutes les 5 s : une
/// carte qui dort n'est pas réveillée).
pub fn watch_clocks(on: bool) {
    CLOCKS.store(on, Ordering::Relaxed);
    if on {
        STARTED.call_once(start);
    }
}

/// (v521) Ce qui a ralenti la carte depuis le dernier appel (en clair, voir `describe`) et son
/// horloge la plus basse alors (MHz) ; `None` : rien de tel vu.
pub fn take_slowdowns() -> Option<(String, Option<u32>)> {
    let bits = REASONS.swap(0, Ordering::Relaxed);
    let low = LOW_MHZ.swap(u32::MAX, Ordering::Relaxed);
    describe(bits).map(|text| (text, (low != u32::MAX).then_some(low)))
}

/// (v521) Les raisons de `SLOWDOWNS` levées dans `bits`, en clair (`None` : aucune). Le frein
/// matériel en général (0x08) n'est dit que sans l'une de ses deux causes précises.
pub fn describe(bits: u64) -> Option<String> {
    let parts: Vec<&str> = SLOWDOWNS
        .iter()
        .filter(|(bit, _)| bits & bit != 0 && !(*bit == 0x08 && bits & 0xc0 != 0))
        .map(|(_, name)| *name)
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

#[cfg(windows)]
fn start() {
    let _ = std::thread::Builder::new()
        .name("température".into())
        .spawn(watch);
}

#[cfg(not(windows))]
fn start() {}

/// (v521) Ce que le fil a vu en une minute de lectures des raisons : lectures en tout, et pour
/// chaque raison de `SLOWDOWNS`, combien la disaient ; l'horloge la plus basse et la plus haute.
#[cfg(any(windows, test))]
#[derive(Default)]
struct Minute {
    reads: u32,
    hits: [u32; SLOWDOWNS.len()],
    any: u32,
    low: Option<u32>,
    high: Option<u32>,
}

#[cfg(any(windows, test))]
impl Minute {
    fn add(&mut self, bits: u64, mhz: Option<u32>) {
        self.reads += 1;
        // (Le frein matériel en général : compté seulement sans l'une de ses causes précises.)
        let bits = if bits & 0xc0 != 0 { bits & !0x08 } else { bits };
        let mut slow = false;
        for (k, (bit, _)) in SLOWDOWNS.iter().enumerate() {
            if bits & bit != 0 {
                self.hits[k] += 1;
                slow = true;
            }
        }
        if slow {
            self.any += 1;
        }
        if let Some(m) = mhz {
            self.low = Some(self.low.map_or(m, |l| l.min(m)));
            self.high = Some(self.high.map_or(m, |h| h.max(m)));
        }
    }

    /// La ligne du journal (`None` : aucun ralentissement pendant la minute).
    fn line(&self) -> Option<String> {
        if self.any == 0 || self.reads == 0 {
            return None;
        }
        let pct = |n: u32| 100.0 * n as f32 / self.reads as f32;
        let parts: Vec<String> = SLOWDOWNS
            .iter()
            .zip(self.hits)
            .filter(|(_, n)| *n > 0)
            .map(|((_, name), n)| format!("{name} {:.0} %", pct(n)))
            .collect();
        let clock = match (self.low, self.high) {
            (Some(l), Some(h)) => format!(" ; horloge de {l} à {h} MHz"),
            _ => String::new(),
        };
        Some(format!(
            "carte graphique (60 s) : ralentie {:.0} % du temps — {}{clock}",
            pct(self.any),
            parts.join(", ")
        ))
    }
}

#[cfg(windows)]
fn watch() {
    use std::ffi::{c_char, c_void, CStr};

    #[link(name = "kernel32")]
    extern "system" {
        fn LoadLibraryA(name: *const c_char) -> *mut c_void;
        fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
    }
    type Init = unsafe extern "C" fn() -> i32;
    type ByIndex = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
    type Temperature = unsafe extern "C" fn(*mut c_void, i32, *mut u32) -> i32;
    /// (v521) `nvmlDeviceGetCurrentClocksEventReasons` (ou son ancien nom) : appareil, raisons.
    type Reasons = unsafe extern "C" fn(*mut c_void, *mut u64) -> i32;
    /// (v521) `nvmlDeviceGetClockInfo` : appareil, sorte d'horloge, MHz.
    type ClockInfo = unsafe extern "C" fn(*mut c_void, i32, *mut u32) -> i32;
    /// NVML_TEMPERATURE_GPU : la sonde de la puce graphique.
    const SENSOR_GPU: i32 = 0;
    /// NVML_CLOCK_GRAPHICS : l'horloge de ses cœurs.
    const CLOCK_GRAPHICS: i32 = 0;
    /// NVML_TEMPERATURE_THRESHOLD_GPU_MAX et NVML_TEMPERATURE_THRESHOLD_SLOWDOWN.
    const THRESHOLDS: [(i32, &str); 2] = [(3, "maximum annoncé"), (1, "bridage matériel à")];
    /// (v521) Lectures : une tous les quarts de seconde ; la température une fois sur vingt.
    const TICK: std::time::Duration = std::time::Duration::from_millis(250);
    const TEMP_EVERY: u32 = 20;
    const MINUTE: u32 = 240;

    // SAFETY : fonctions documentées de NVML (bibliothèque du pilote NVIDIA), appelées
    // avec les types de leur déclaration C ; chaque retour est vérifié avant la suite.
    unsafe {
        let module = LoadLibraryA(c"nvml.dll".as_ptr());
        if module.is_null() {
            return;
        }
        let get = |name: &CStr| {
            let f = GetProcAddress(module, name.as_ptr());
            (!f.is_null()).then_some(f)
        };
        let (Some(init), Some(by_index), Some(temperature)) = (
            get(c"nvmlInit_v2"),
            get(c"nvmlDeviceGetHandleByIndex_v2"),
            get(c"nvmlDeviceGetTemperature"),
        ) else {
            return;
        };
        // (Même forme que la lecture de la température : appareil, numéro, valeur rendue.)
        let threshold = get(c"nvmlDeviceGetTemperatureThreshold")
            .map(|f| std::mem::transmute::<*mut c_void, Temperature>(f));
        // (v521) Le nom d'aujourd'hui, sinon celui des pilotes d'avant (même forme).
        let reasons = get(c"nvmlDeviceGetCurrentClocksEventReasons")
            .or_else(|| get(c"nvmlDeviceGetCurrentClocksThrottleReasons"))
            .map(|f| std::mem::transmute::<*mut c_void, Reasons>(f));
        let clock = get(c"nvmlDeviceGetClockInfo")
            .map(|f| std::mem::transmute::<*mut c_void, ClockInfo>(f));
        let init: Init = std::mem::transmute(init);
        let by_index: ByIndex = std::mem::transmute(by_index);
        let temperature: Temperature = std::mem::transmute(temperature);
        if init() != 0 {
            return;
        }
        let mut dev = std::ptr::null_mut();
        if by_index(0, &mut dev) != 0 || dev.is_null() {
            return;
        }
        // Seuils annoncés par le pilote (pour le journal seulement : sur un portable, la
        // machine tient souvent la carte bien en dessous, vers 87 °C).
        let mut limit = String::new();
        if let Some(threshold) = threshold {
            for (kind, name) in THRESHOLDS {
                let mut t = 0u32;
                if threshold(dev, kind, &mut t) == 0 && (60..=130).contains(&t) {
                    limit += &format!(", {name} {t} °C");
                }
            }
        }
        let mut told = false;
        let mut tick = 0u32;
        let mut minute = Minute::default();
        let mut minute_ticks = 0u32;
        loop {
            if tick.is_multiple_of(TEMP_EVERY) {
                let mut t = 0u32;
                if temperature(dev, SENSOR_GPU, &mut t) == 0 && t < 200 {
                    TEMP.store(t as i32, Ordering::Relaxed);
                    if !std::mem::replace(&mut told, true) {
                        log::info!(
                            "carte graphique : {t} °C au lancement (lue toutes les 5 s){limit}"
                        );
                    }
                } else {
                    TEMP.store(i32::MIN, Ordering::Relaxed);
                }
            }
            tick = tick.wrapping_add(1);
            // (v521) Ses raisons de ralentir, quand c'est elle qui dessine.
            if let (Some(reasons), true) = (reasons, CLOCKS.load(Ordering::Relaxed)) {
                let mut bits = 0u64;
                if reasons(dev, &mut bits) == 0 {
                    let mut mhz = 0u32;
                    let mhz = clock
                        .filter(|clock| clock(dev, CLOCK_GRAPHICS, &mut mhz) == 0 && mhz > 0)
                        .map(|_| mhz);
                    let slow: u64 = SLOWDOWNS.iter().map(|(b, _)| b).sum();
                    if bits & slow != 0 {
                        REASONS.fetch_or(bits & slow, Ordering::Relaxed);
                        if let Some(m) = mhz {
                            LOW_MHZ.fetch_min(m, Ordering::Relaxed);
                        }
                    }
                    minute.add(bits, mhz);
                }
                minute_ticks += 1;
                if minute_ticks >= MINUTE {
                    if let Some(line) = minute.line() {
                        log::warn!("{line}");
                    }
                    minute = Minute::default();
                    minute_ticks = 0;
                }
                std::thread::sleep(TICK);
            } else {
                // Comme avant : la température seule, toutes les 5 s.
                tick = 0;
                std::thread::sleep(TICK * TEMP_EVERY);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v521) Les raisons de ralentir en clair : le frein matériel dit avec sa cause quand le
    /// pilote la donne ; les raisons sans effet sous la charge (carte au repos, écran) ignorées.
    #[test]
    fn the_slowdown_reasons_read_plainly() {
        assert_eq!(describe(0), None);
        assert_eq!(describe(0x1 | 0x100), None, "au repos, réglage de l'écran");
        let brake = describe(0x08 | 0x80).unwrap();
        assert!(brake.starts_with("le portable la freine"), "{brake}");
        assert!(!brake.contains(", frein matériel"), "{brake}");
        assert_eq!(describe(0x08).as_deref(), Some("frein matériel"));
        let hot = describe(0x20 | 0x04).unwrap();
        assert!(
            hot.contains("chaleur") && hot.contains("limite de puissance"),
            "{hot}"
        );
        // Une minute : 240 lectures, 24 avec le frein du portable (10 %).
        let mut m = Minute::default();
        assert_eq!(m.line(), None);
        for k in 0..240u32 {
            let bits = if k.is_multiple_of(10) {
                0x88
            } else {
                0x4 * u64::from(k % 2)
            };
            m.add(bits, Some(if k.is_multiple_of(10) { 210 } else { 2100 }));
        }
        let line = m.line().unwrap();
        assert!(line.contains("ralentie 60 % du temps"), "{line}");
        assert!(line.contains("ou batterie) 10 %"), "{line}");
        assert!(line.contains("limite de puissance 50 %"), "{line}");
        assert!(!line.contains(", frein matériel"), "{line}");
        assert!(line.contains("horloge de 210 à 2100 MHz"), "{line}");
    }
}
