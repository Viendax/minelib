//! Empreinte matérielle (ban de 3 mois d'une machine), en plusieurs composants : changer
//! un seul composant (disque, carte réseau, réinstallation de Windows) ne suffit pas à
//! échapper au ban, il en faut au moins deux en commun. Rien n'est envoyé tel quel : pour
//! chaque composant, le jeu n'envoie que `sha256(relais ‖ composant)`, différent pour
//! chaque relais, qui ne permet ni de retrouver la machine ni de la suivre d'un relais à
//! l'autre.

use sha2::{Digest, Sha256};

/// (v463) Empreinte de l'appareil sur téléphone, posée au démarrage par le code de
/// lancement : `identifierForVendor` (iPhone), `ANDROID_ID` (Android). Ces valeurs ne se
/// lisent qu'avec le système (UIKit, JNI), pas depuis Rust seul, d'où ce crochet. Sans elle,
/// aucun composant sur téléphone : empreinte vide partagée par tous (moins sûr qu'ailleurs,
/// ni ban de machine, ni clé des fichiers de connexion liée à l'appareil).
#[cfg(any(target_os = "ios", target_os = "android"))]
static DEVICE_ID: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();

/// (v463) Fixe l'empreinte de l'appareil (voir `DEVICE_ID`). À appeler une fois, avant toute
/// lecture. Les appels suivants sont ignorés.
#[cfg(any(target_os = "ios", target_os = "android"))]
pub fn set_device_id(id: Vec<u8>) {
    let _ = DEVICE_ID.set(id);
}

/// Composants de la machine : identifiant Windows, UUID de la carte mère (SMBIOS),
/// numéro de série du BIOS, du disque système et du volume, processeur, cartes réseau
/// physiques. Linux : /etc/machine-id et identifiant DMI. (v463) Mac : identifiant matériel
/// (`IOPlatformUUID`), numéro de série et modèle, lus dans le registre d'IOKit. (v463)
/// Téléphone : un seul composant, l'empreinte d'appareil posée par `set_device_id`.
pub fn components() -> Vec<Vec<u8>> {
    kept(raw())
}

/// Les composants qui ne changent pas avec ce qu'on branche (carte mère, BIOS, processeur,
/// installation de Windows) : pas le disque ni la carte réseau. Ce qui lie à ce PC les
/// fichiers de connexion du jeu (`minelib::account`) : un disque ou une clé Wi-Fi changés
/// ne les ferment pas, une autre machine si.
pub fn stable() -> Vec<Vec<u8>> {
    let mut raw = raw();
    raw.truncate(STABLE);
    kept(raw)
}

/// Combien des premiers composants de `raw` sont ceux de `stable`.
#[cfg(windows)]
const STABLE: usize = 5;
#[cfg(not(windows))]
const STABLE: usize = 3;

/// Composants vides ou génériques (« To be filled by O.E.M. », zéros) : ignorés.
fn kept(mut out: Vec<Vec<u8>>) -> Vec<Vec<u8>> {
    out.retain(|c| {
        let t = String::from_utf8_lossy(c).trim().to_lowercase();
        t.len() >= 4
            && !t.contains("o.e.m")
            && !t.contains("default")
            && !t.chars().all(|c| c == '0' || c == '-' || c == 'f')
    });
    out
}

/// Tous les composants, dans l'ordre, vides compris. (v425) Lus une seule fois par
/// lancement, puis gardés : sous Windows, PowerShell y met plusieurs secondes (plus de 4 s
/// chez Viendax, 30 novembre), et le jeu en avait besoin trois fois de suite au démarrage
/// (clé des fichiers de connexion, relais de ce PC, connexion au compte). Les mêmes valeurs.
fn raw() -> Vec<Vec<u8>> {
    static RAW: std::sync::OnceLock<Vec<Vec<u8>>> = std::sync::OnceLock::new();
    RAW.get_or_init(read).clone()
}

/// (v425) Combien de fois la machine a été lue (essais : une seule par programme).
#[cfg(test)]
static READS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Lit les composants de la machine (voir `raw`).
fn read() -> Vec<Vec<u8>> {
    #[cfg(test)]
    READS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let mut out: Vec<Vec<u8>> = Vec::new();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const NO_WINDOW: u32 = 0x0800_0000;
        // (Le script ne change pas : les mêmes valeurs, donc la même clé des fichiers de
        // connexion et les mêmes empreintes pour les relais.)
        let script = "$ErrorActionPreference='SilentlyContinue';\
            (Get-ItemProperty 'HKLM:\\SOFTWARE\\Microsoft\\Cryptography').MachineGuid;\
            '|';(Get-CimInstance Win32_ComputerSystemProduct).UUID;\
            '|';(Get-CimInstance Win32_BIOS).SerialNumber;\
            '|';(Get-CimInstance Win32_BaseBoard).SerialNumber;\
            '|';(Get-CimInstance Win32_Processor).ProcessorId;\
            '|';(Get-PhysicalDisk | Select-Object -First 1).SerialNumber;\
            '|';(Get-CimInstance Win32_LogicalDisk -Filter \"DeviceID='C:'\").VolumeSerialNumber;\
            '|';(Get-CimInstance Win32_NetworkAdapter -Filter 'PhysicalAdapter=True' | \
                 Where-Object MACAddress | Select-Object -First 1).MACAddress";
        let t0 = std::time::Instant::now();
        let text = std::process::Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", script])
            .creation_flags(NO_WINDOW)
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        out.extend(text.split('|').map(|p| p.trim().as_bytes().to_vec()));
        // (v425) Au journal : ce que coûte cette lecture sur ce PC.
        log::info!(
            "empreinte du PC lue en {:.2} s (PowerShell, une fois pour tout le lancement)",
            t0.elapsed().as_secs_f32()
        );
    }
    // (v463) Mac : les fichiers de Linux n'y existent pas. Sans ce qui suit, aucun composant :
    // ni ban de machine, ni clé de fichiers de connexion liée au Mac (moins sûr qu'ailleurs).
    // `ioreg` est sur tous les Mac ; les trois premiers composants sont ceux de `stable`.
    #[cfg(target_os = "macos")]
    {
        let t0 = std::time::Instant::now();
        let text = std::process::Command::new("/usr/sbin/ioreg")
            .args(["-rd1", "-c", "IOPlatformExpertDevice"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).to_string())
            .unwrap_or_default();
        for key in ["IOPlatformUUID", "IOPlatformSerialNumber", "model"] {
            out.push(ioreg_value(&text, key));
        }
        log::info!(
            "empreinte du Mac lue en {:.2} s (ioreg, une fois pour tout le lancement)",
            t0.elapsed().as_secs_f32()
        );
    }
    // (v463) Téléphone : un seul composant, l'empreinte d'appareil posée par le lancement
    // (`identifierForVendor` sur iPhone, `ANDROID_ID` sur Android). Le bac à sable interdit
    // /etc/machine-id et /sys (bloc Linux ci-dessous). `same_machine` sait tenir à un seul
    // composant, et `stable` le garde (il lie les fichiers de connexion à l'appareil).
    #[cfg(any(target_os = "ios", target_os = "android"))]
    {
        out.push(DEVICE_ID.get().cloned().unwrap_or_default());
    }
    #[cfg(all(
        not(windows),
        not(target_os = "macos"),
        not(target_os = "ios"),
        not(target_os = "android")
    ))]
    {
        out.push(std::fs::read("/etc/machine-id").unwrap_or_default());
        out.push(std::fs::read("/sys/class/dmi/id/product_uuid").unwrap_or_default());
        out.push(std::fs::read("/sys/class/dmi/id/board_serial").unwrap_or_default());
    }
    out
}

/// (v463) Valeur d'une clé dans la sortie de `ioreg -rd1 -c IOPlatformExpertDevice` : la
/// ligne `"clé" = "valeur"` ou `"clé" = <"valeur">`, sans guillemets ni chevrons. Vide si
/// la clé manque.
#[cfg(any(target_os = "macos", test))]
fn ioreg_value(text: &str, key: &str) -> Vec<u8> {
    let quoted = format!("\"{key}\"");
    text.lines()
        .find_map(|l| {
            let rest = l
                .trim()
                .strip_prefix(&quoted)?
                .trim_start()
                .strip_prefix('=')?;
            Some(
                rest.trim()
                    .trim_start_matches('<')
                    .trim_end_matches('>')
                    .trim_matches('"')
                    .trim()
                    .as_bytes()
                    .to_vec(),
            )
        })
        .unwrap_or_default()
}

/// Empreintes de cette machine pour le relais de clé `relay` (une par composant).
pub fn fingerprints_for(relay: &[u8; 32]) -> Vec<[u8; 32]> {
    components()
        .iter()
        .enumerate()
        .map(|(i, c)| salted(relay, i as u8, c))
        .collect()
}

pub fn salted(relay: &[u8; 32], kind: u8, raw: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/materiel/v2");
    h.update(relay);
    h.update([kind]);
    h.update(raw);
    h.finalize().into()
}

/// Deux empreintes désignent la même machine : au moins deux composants en commun (un
/// seul si l'une n'en a qu'un).
pub fn same_machine(a: &[[u8; 32]], b: &[[u8; 32]]) -> bool {
    let common = a.iter().filter(|x| b.contains(x)).count();
    let need = if a.len().min(b.len()) <= 1 { 1 } else { 2 };
    common >= need
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_changed_component_is_still_the_same_machine() {
        let r = [1u8; 32];
        let m: Vec<[u8; 32]> = (0..5).map(|i| salted(&r, i, b"composant")).collect();
        let mut new_disk = m.clone();
        new_disk[2] = salted(&r, 2, b"autre disque");
        assert!(same_machine(&m, &new_disk));
        let other: Vec<[u8; 32]> = (0..5).map(|i| salted(&r, i, b"autre pc")).collect();
        assert!(!same_machine(&m, &other));
        assert_ne!(
            salted(&[1; 32], 0, b"x"),
            salted(&[2; 32], 0, b"x"),
            "salé par relais"
        );
    }

    /// (v463) Ce que `ioreg` dit d'un Mac (sortie réelle, numéros changés).
    #[test]
    fn reads_the_mac_identifiers() {
        let text = r##"+-o Mac14,2  <class IOPlatformExpertDevice, id 0x100000234, registered, matched, active, busy 0 (2 ms), retain 34>
    {
      "IOPolledInterface" = "AppleARMWatchdogTimerHibernateHandler is not serializable"
      "#address-cells" = <02000000>
      "model-number" = <4d4c584833000000>
      "IOPlatformSerialNumber" = "C02ABCDEFGH1"
      "model" = <"Mac14,2">
      "IOPlatformUUID" = "1C5E7B8A-0D3F-5A4B-9C2E-7F6A5B4C3D2E"
    }"##;
        assert_eq!(
            ioreg_value(text, "IOPlatformUUID"),
            b"1C5E7B8A-0D3F-5A4B-9C2E-7F6A5B4C3D2E"
        );
        assert_eq!(ioreg_value(text, "IOPlatformSerialNumber"), b"C02ABCDEFGH1");
        assert_eq!(ioreg_value(text, "model"), b"Mac14,2");
        assert!(ioreg_value(text, "absent").is_empty());
        // Les trois gardés (aucun n'est vide ni générique).
        let raw: Vec<Vec<u8>> = ["IOPlatformUUID", "IOPlatformSerialNumber", "model"]
            .iter()
            .map(|k| ioreg_value(text, k))
            .collect();
        assert_eq!(kept(raw).len(), 3);
    }

    /// (v425) La machine n'est lue qu'une fois par programme, et tout le reste reprend ces
    /// valeurs : les mêmes à chaque appel.
    #[test]
    fn the_machine_is_read_once_per_launch() {
        let stable_first = stable();
        let all = components();
        let fingerprints = fingerprints_for(&[7; 32]);
        assert_eq!(stable(), stable_first);
        assert_eq!(components(), all);
        assert_eq!(fingerprints_for(&[7; 32]), fingerprints);
        assert_eq!(READS.load(std::sync::atomic::Ordering::Relaxed), 1);
    }
}
