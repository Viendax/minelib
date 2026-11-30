//! (v420) Cache disque des shaders compilés pour DirectX 12, d'un lancement à l'autre.
//!
//! Viendax, 29 novembre 2026 : « raccourcir l'attente elle-même, en passant au compilateur plus
//! récent de Microsoft (DXC) ou en gardant les shaders compilés d'un lancement à l'autre. Fais
//! les deux » (23 h 12) ; « que ce soit le plus invisible possible pour la compilation et pour
//! les déjà compilés » (23 h 18) ; « tu gratteras autant qu'on peut gratter, tant que ça en vaut
//! la peine, sur la rapidité de lancement » (23 h 30).
//!
//! wgpu 25 ne garde rien d'un lancement à l'autre sous DirectX 12 : chaque pipeline traduit ses
//! shaders en HLSL (naga) puis les compile (FXC, ou DXC), à chaque lancement, et autant de fois
//! qu'un même point d'entrée sert à des pipelines différents. `vendor/wgpu-hal` (wgpu-hal
//! 25.0.2, voir `vendor/wgpu-hal/MINELIB.md`) demande ici le code déjà compilé pour la même
//! source HLSL, le même point d'entrée, la même cible et le même compilateur (`key`) avant de
//! compiler, et y range ce qu'il vient de compiler.
//!
//! Le dossier et la version du compilateur : `configure`, appelé par le jeu avant de créer le
//! rendu ; sans lui (essais, Linux), pas de cache. Un fichier par compilation : `<clé>.bin`, le
//! code suivi de son empreinte BLAKE3, vérifiée à la lecture (un fichier abîmé est ignoré : le
//! shader est recompilé). Écrit à côté puis renommé : jamais un fichier à moitié écrit sous son
//! nom. `sweep` retire ce qui ne sert plus.
//!
//! Aussi : le premier refus de DXC (`note_failure`), gardé dans `echec_dxc.txt` du dossier avec
//! la version du jeu, pour qu'il repasse à FXC aux lancements suivants de cette version ; et les
//! places de compilation (`compile_slot`), qui bornent celles qui tournent en même temps.

use std::cell::Cell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

/// Début de chaque fichier (le format).
const MAGIC: &[u8; 8] = b"MLSHC01\0";
/// Longueur de l'empreinte à la fin d'un fichier.
const SUM: usize = 32;
/// Fichier du dossier du cache où est gardé le premier refus d'un compilateur (`note_failure`).
pub const FAILURE_FILE: &str = "echec_dxc.txt";

/// Compilations trouvées dans le cache, et faites (pour le journal du jeu).
static HITS: AtomicU64 = AtomicU64::new(0);
static MISSES: AtomicU64 = AtomicU64::new(0);

/// Ce que donne le jeu (`configure`).
struct Config {
    dir: PathBuf,
    /// Ce qui distingue la version du compilateur (dans chaque clé).
    tag: String,
    /// La version du jeu (avec un refus du compilateur, `note_failure`).
    game: String,
}

static CONFIG: OnceLock<Config> = OnceLock::new();

/// Le cache dans `dir` (créé au besoin), `tag` distinguant la version du compilateur (dans
/// chaque clé), `game` la version du jeu (gardée avec un refus du compilateur). Une fois par
/// lancement, avant de créer le rendu ; faux si le dossier ne peut pas être créé (pas de
/// cache) ou si c'est déjà fait.
pub fn configure(dir: PathBuf, tag: &str, game: &str) -> bool {
    if std::fs::create_dir_all(&dir).is_err() {
        return false;
    }
    CONFIG
        .set(Config {
            dir,
            tag: tag.to_string(),
            game: game.to_string(),
        })
        .is_ok()
}

/// Le dossier du cache ; `None` : pas de cache (`configure` pas appelé).
pub fn dir() -> Option<&'static Path> {
    CONFIG.get().map(|c| c.dir.as_path())
}

/// Ce qui distingue la version du compilateur (`configure`).
pub fn tag() -> &'static str {
    CONFIG.get().map_or("", |c| c.tag.as_str())
}

/// L'empreinte BLAKE3 de `data`, en hexadécimal (64 caractères).
pub fn fingerprint(data: &[u8]) -> String {
    blake3::hash(data).to_hex().to_string()
}

/// La clé d'une compilation : l'empreinte de tout ce qui en change le résultat (le compilateur,
/// ses réglages, la source, le point d'entrée, la cible), chaque morceau précédé de sa
/// longueur (deux découpes différentes ne donnent jamais la même clé).
pub fn key(parts: &[&[u8]]) -> String {
    let mut h = blake3::Hasher::new();
    for p in parts {
        h.update(&(p.len() as u64).to_le_bytes());
        h.update(p);
    }
    h.finalize().to_hex()[..40].to_string()
}

fn file(dir: &Path, key: &str) -> PathBuf {
    dir.join(format!("{key}.bin"))
}

/// Le code gardé pour `key` dans `dir`, s'il y est et intact.
pub fn load_from(dir: &Path, key: &str) -> Option<Vec<u8>> {
    let path = file(dir, key);
    let data = std::fs::read(&path).ok()?;
    let body = data.strip_prefix(MAGIC.as_slice())?;
    if body.len() <= SUM {
        return None;
    }
    let (code, sum) = body.split_at(body.len() - SUM);
    if blake3::hash(code).as_bytes() != sum {
        log::warn!("shader en cache abîmé, recompilé : {}", path.display());
        return None;
    }
    touch(&path);
    Some(code.to_vec())
}

/// Garde `code` pour `key` dans `dir` (rien si l'écriture échoue : il sera recompilé).
pub fn store_in(dir: &Path, key: &str, code: &[u8]) {
    if code.is_empty() {
        return;
    }
    static N: AtomicU64 = AtomicU64::new(0);
    let mut out = Vec::with_capacity(MAGIC.len() + code.len() + SUM);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(code);
    out.extend_from_slice(blake3::hash(code).as_bytes());
    let tmp = dir.join(format!(
        "{key}.{}-{}.tmp",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    if std::fs::write(&tmp, &out).is_err() || std::fs::rename(&tmp, file(dir, key)).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Le code gardé pour `key` (dossier `dir()`), compté pour le journal.
pub fn load(key: &str) -> Option<Vec<u8>> {
    let code = load_from(dir()?, key);
    let n = if code.is_some() { &HITS } else { &MISSES };
    n.fetch_add(1, Ordering::Relaxed);
    code
}

/// Garde `code` pour `key` (dossier `dir()`).
pub fn store(key: &str, code: &[u8]) {
    if let Some(d) = dir() {
        store_in(d, key, code);
    }
}

/// Compilations trouvées dans le cache et faites depuis le lancement.
pub fn counts() -> (u64, u64) {
    (HITS.load(Ordering::Relaxed), MISSES.load(Ordering::Relaxed))
}

/// Un refus du compilateur `compiler` (DXC : `"dxc"`), vu par wgpu-hal : le premier est gardé
/// dans `FAILURE_FILE` du dossier du cache (`write_failure`), pour que le jeu sache, au lancement
/// suivant, qu'il vaut mieux le laisser de côté.
pub fn note_failure(compiler: &str, message: &str) {
    static NOTED: AtomicBool = AtomicBool::new(false);
    if NOTED.swap(true, Ordering::Relaxed) {
        return;
    }
    log::error!("{compiler} a refusé un shader : {message}");
    if let Some(c) = CONFIG.get() {
        write_failure(
            &c.dir,
            &Failure {
                compiler: compiler.to_string(),
                tag: c.tag.clone(),
                game: c.game.clone(),
                message: message.to_string(),
            },
        );
    }
}

/// Un refus d'un compilateur, gardé d'un lancement à l'autre (`FAILURE_FILE`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Le compilateur (`"dxc"`).
    pub compiler: String,
    /// Sa version (`configure`).
    pub tag: String,
    /// La version du jeu (`configure`).
    pub game: String,
    /// Ce qui a été refusé, et pourquoi.
    pub message: String,
}

/// Garde `f` dans `FAILURE_FILE` de `dir` (écrit à côté puis renommé).
pub fn write_failure(dir: &Path, f: &Failure) {
    let first: String = f.message.chars().take(2000).collect();
    let text = format!("{}\n{}\n{}\n{first}\n", f.compiler, f.tag, f.game);
    let tmp = dir.join(format!("{FAILURE_FILE}.{}.tmp", std::process::id()));
    if std::fs::write(&tmp, text).is_err() || std::fs::rename(&tmp, dir.join(FAILURE_FILE)).is_err()
    {
        let _ = std::fs::remove_file(&tmp);
    }
}

/// Le refus gardé dans `dir` (`write_failure`), s'il y en a un.
pub fn failure_in(dir: &Path) -> Option<Failure> {
    let text = std::fs::read_to_string(dir.join(FAILURE_FILE)).ok()?;
    let mut lines = text.splitn(4, '\n');
    Some(Failure {
        compiler: lines.next()?.trim().to_string(),
        tag: lines.next()?.trim().to_string(),
        game: lines.next()?.trim().to_string(),
        message: lines.next().unwrap_or("").trim().to_string(),
    })
}

thread_local! {
    /// Les compilations de ce fil passent sans attendre de place (`set_urgent`).
    static URGENT: Cell<bool> = const { Cell::new(false) };
}

/// Compilations en tâche de fond qui tournent (`compile_slot`).
static BUSY: Mutex<usize> = Mutex::new(0);
static FREED: Condvar = Condvar::new();

/// (v420) Les compilations de ce fil passent sans attendre de place (`compile_slot`) : le fil
/// principal du jeu et ceux qui préparent ce qu'il faut pour ouvrir sa fenêtre.
pub fn set_urgent(on: bool) {
    URGENT.with(|u| u.set(on));
}

/// Places de compilation en tâche de fond : les cœurs moins deux (pour le jeu et son rendu), de
/// 2 à 8.
pub fn slots() -> usize {
    static N: OnceLock<usize> = OnceLock::new();
    *N.get_or_init(|| {
        std::thread::available_parallelism()
            .map_or(4, |n| n.get())
            .saturating_sub(2)
            .clamp(2, 8)
    })
}

/// Une place de compilation, rendue quand elle est lâchée.
pub struct Slot {
    taken: bool,
}

impl Drop for Slot {
    fn drop(&mut self) {
        if self.taken {
            let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
            *busy -= 1;
            FREED.notify_one();
        }
    }
}

/// (v420) Une place pour compiler un shader (wgpu-hal la prend avant chaque compilation qui
/// n'est pas dans le cache) : au plus `slots` compilations en tâche de fond en même temps. Avec
/// DXC, chacune peut prendre une ou deux centaines de Mo sur les gros shaders du monde, et le jeu
/// en lance une quarantaine à la fois au démarrage (anticrénelage, miroirs, lumières…) : la
/// mémoire et les cœurs pris restent bornés, sans rien de plus lent (les autres attendent leur
/// tour au lieu de se partager les cœurs). Les fils urgents (`set_urgent`) passent tout de suite.
pub fn compile_slot() -> Slot {
    if URGENT.with(Cell::get) {
        return Slot { taken: false };
    }
    let mut busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    while *busy >= slots() {
        busy = FREED.wait(busy).unwrap_or_else(|e| e.into_inner());
    }
    *busy += 1;
    Slot { taken: true }
}

/// Un fichier qui sert : sa date est remise à aujourd'hui s'il n'a pas servi depuis un jour (le
/// ménage, `sweep`, retire ceux qui ne servent plus).
fn touch(path: &Path) {
    let old = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age > Duration::from_secs(86_400));
    if old {
        if let Ok(f) = std::fs::File::options().write(true).open(path) {
            let _ = f.set_modified(SystemTime::now());
        }
    }
}

/// Ménage de `dir` : retire les fichiers qui n'ont pas servi depuis `max_age` (des shaders
/// d'anciennes versions du jeu) et les écritures abandonnées de plus d'une heure. Renvoie le
/// nombre de fichiers retirés.
pub fn sweep(dir: &Path, max_age: Duration) -> usize {
    let Ok(list) = std::fs::read_dir(dir) else {
        return 0;
    };
    let now = SystemTime::now();
    let mut gone = 0;
    for e in list.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        let limit = if name.ends_with(".tmp") {
            Duration::from_secs(3600)
        } else if name.ends_with(".bin") {
            max_age
        } else {
            continue;
        };
        let age = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| now.duration_since(t).ok());
        if age.is_some_and(|a| a > limit) && std::fs::remove_file(e.path()).is_ok() {
            gone += 1;
        }
    }
    gone
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minelib_shc_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// Un shader compilé revient tel quel au lancement suivant ; une autre source, un autre
    /// point d'entrée, une autre cible ou un autre compilateur : une autre clé.
    #[test]
    fn a_compiled_shader_comes_back_at_the_next_launch() {
        let d = temp("aller_retour");
        let k = key(&[b"dxc", b"1.9", b"float4 main()", b"ps_main", b"ps_6_5"]);
        assert_eq!(load_from(&d, &k), None);
        let code: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        store_in(&d, &k, &code);
        assert_eq!(load_from(&d, &k), Some(code));
        assert_ne!(
            k,
            key(&[b"dxc", b"1.9", b"float4 main() ", b"ps_main", b"ps_6_5"])
        );
        assert_ne!(
            k,
            key(&[b"dxc", b"1.9", b"float4 main()", b"ps_other", b"ps_6_5"])
        );
        assert_ne!(
            k,
            key(&[b"dxc", b"1.9", b"float4 main()", b"ps_main", b"ps_5_1"])
        );
        assert_ne!(
            k,
            key(&[b"fxc", b"1.9", b"float4 main()", b"ps_main", b"ps_6_5"])
        );
        // Les morceaux comptent avec leur longueur : « ab » + « c » n'est pas « a » + « bc ».
        assert_ne!(key(&[b"ab", b"c"]), key(&[b"a", b"bc"]));
        // Pas de fichier temporaire laissé.
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
        assert_eq!(left.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Un fichier abîmé (coupé, un octet changé, un autre format) est ignoré : le shader sera
    /// recompilé, jamais un code faux donné à la carte graphique.
    #[test]
    fn a_damaged_file_is_never_used() {
        let d = temp("abime");
        let k = key(&[b"x"]);
        store_in(&d, &k, b"DXBC code compile");
        let path = d.join(format!("{k}.bin"));
        let good = std::fs::read(&path).unwrap();
        let mut bad = good.clone();
        bad[10] ^= 1;
        std::fs::write(&path, &bad).unwrap();
        assert_eq!(load_from(&d, &k), None);
        std::fs::write(&path, &good[..good.len() - 3]).unwrap();
        assert_eq!(load_from(&d, &k), None);
        std::fs::write(&path, b"MLSHC00\0rien").unwrap();
        assert_eq!(load_from(&d, &k), None);
        std::fs::write(&path, &good).unwrap();
        assert_eq!(
            load_from(&d, &k).as_deref(),
            Some(&b"DXBC code compile"[..])
        );
        // Rien de vide n'est gardé.
        store_in(&d, &key(&[b"vide"]), &[]);
        assert_eq!(load_from(&d, &key(&[b"vide"])), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le ménage retire ce qui n'a pas servi depuis longtemps et les écritures abandonnées,
    /// garde le reste et les autres fichiers.
    #[test]
    fn the_sweep_keeps_what_is_used() {
        let d = temp("menage");
        let old = SystemTime::now() - Duration::from_secs(40 * 86_400);
        let k_old = key(&[b"ancien"]);
        let k_new = key(&[b"neuf"]);
        store_in(&d, &k_old, b"code ancien");
        store_in(&d, &k_new, b"code neuf");
        let f = std::fs::File::options()
            .write(true)
            .open(d.join(format!("{k_old}.bin")))
            .unwrap();
        f.set_modified(old).unwrap();
        drop(f);
        std::fs::write(d.join("x.1-2.tmp"), b"reste").unwrap();
        let f = std::fs::File::options()
            .write(true)
            .open(d.join("x.1-2.tmp"))
            .unwrap();
        f.set_modified(SystemTime::now() - Duration::from_secs(7200))
            .unwrap();
        drop(f);
        std::fs::write(d.join("autre.txt"), b"pas a nous").unwrap();
        assert_eq!(sweep(&d, Duration::from_secs(30 * 86_400)), 2);
        assert!(load_from(&d, &k_new).is_some() && load_from(&d, &k_old).is_none());
        assert!(d.join("autre.txt").exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    /// (v420) Jamais plus de `slots` compilations en tâche de fond en même temps ; celles d'un
    /// fil urgent passent sans attendre.
    #[test]
    fn background_compiles_wait_for_a_slot_urgent_ones_do_not() {
        use std::sync::atomic::AtomicUsize;
        let now = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        std::thread::scope(|sc| {
            for _ in 0..(slots() * 3) {
                sc.spawn(|| {
                    let _slot = compile_slot();
                    let n = now.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(n, Ordering::SeqCst);
                    std::thread::sleep(Duration::from_millis(20));
                    now.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        assert_eq!(most.load(Ordering::SeqCst), slots());
        // Toutes les places prises : un fil urgent passe quand même.
        let held: Vec<Slot> = (0..slots()).map(|_| compile_slot()).collect();
        set_urgent(true);
        let urgent = compile_slot();
        assert!(!urgent.taken);
        set_urgent(false);
        drop(held);
        assert_eq!(*BUSY.lock().unwrap(), 0);
    }

    /// (v420) Un refus de DXC est gardé avec la version du compilateur et celle du jeu ; sans
    /// cache configuré, `note_failure` n'écrit rien (et ne plante pas).
    #[test]
    fn a_failure_is_kept_for_the_next_launch() {
        let d = temp("echec");
        assert_eq!(failure_in(&d), None);
        let f = Failure {
            compiler: "dxc".into(),
            tag: "dxcompiler 1.9.2609.5 ec15e00c".into(),
            game: "v420".into(),
            message: "DXC compile error: x\ny".into(),
        };
        write_failure(&d, &f);
        assert_eq!(failure_in(&d), Some(f));
        let left: Vec<_> = std::fs::read_dir(&d).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "pas de fichier temporaire laissé");
        note_failure("dxc", "essai");
        assert!(fingerprint(b"abc").starts_with("6437b3ac38465133"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
