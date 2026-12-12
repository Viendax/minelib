//! (v420) DXC, le compilateur de shaders récent de Microsoft, pour DirectX 12, et le cache
//! disque des shaders compilés (`minelib_render::shadercache`).
//!
//! Viendax, 29 novembre 2026 : « raccourcir l'attente elle-même, en passant au compilateur plus
//! récent de Microsoft (DXC) ou en gardant les shaders compilés d'un lancement à l'autre. Fais
//! les deux » (23 h 12) ; « chargement des shaders dès que le jeu peut commencer à le faire sans
//! risquer un crash » (23 h 18). Avec FXC, le compilateur de Windows : 25 s avant d'ouvrir la
//! fenêtre chez lui, puis 70 à 100 s de compilations en tâche de fond.
//!
//! dxcompiler.dll (DirectX Shader Compiler 1.9.2609.5, paquet NuGet `Microsoft.Direct3D.DXC`,
//! licence LLVM : `assets/CREDITS_DXC.txt`) est dans le jeu, compressé (zstd : 7,4 Mo pour
//! 22,3 Mo). Au premier lancement, il est écrit tel quel (signé par Microsoft) dans
//! `.minelib\dxc\`, puis vérifié (taille, empreinte BLAKE3) à chaque lancement avant d'être
//! donné au rendu (`minelib_render::set_dxc`), sur un fil lancé dès le début du jeu (`start`).
//!
//! Sans crash : DXC refuse-t-il un shader (ou le pilote son code), le refus est gardé
//! (`shadercache::note_failure`) et les lancements suivants de cette version reprennent FXC ;
//! le jeu s'arrête-t-il pendant les compilations de DXC du démarrage (le témoin `en_cours.txt`
//! est encore là au lancement suivant), de même. Une nouvelle version du jeu réessaie DXC.

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use minelib_render::shadercache;

/// Version de DXC dans le jeu.
pub const VERSION: &str = "1.9.2609.5";
/// Taille de dxcompiler.dll.
#[cfg(any(windows, test))]
const SIZE: usize = 22_274_872;
/// Empreinte BLAKE3 de dxcompiler.dll.
const SUM: &str = "ec15e00ce19a1aa81026cb7b3c1946eeedce61910a2a37941383267e8f74882a";
/// dxcompiler.dll compressé (zstd -19).
#[cfg(any(windows, test))]
const PACKED: &[u8] = include_bytes!("../../../assets/dxc/dxcompiler-1.9.2609.5.dll.zst");
/// Sa licence, écrite à côté de lui.
#[cfg(windows)]
const LICENSE: &str = include_str!("../../../assets/dxc/LICENSE-LLVM.txt");
/// Jours sans servir après lesquels un shader du cache est retiré (`shadercache::sweep`).
const CACHE_DAYS: u64 = 30;

/// Le dossier de DXC (`.minelib\dxc`).
fn dxc_dir(data: &Path) -> PathBuf {
    data.join("dxc")
}

/// Le dossier du cache des shaders (`.minelib\shaders`).
fn cache_dir(data: &Path) -> PathBuf {
    data.join("shaders")
}

/// Le témoin des compilations de DXC du démarrage (voir `compiling`).
fn witness(data: &Path) -> PathBuf {
    dxc_dir(data).join("en_cours.txt")
}

/// La version du jeu, telle que gardée avec un refus de DXC et dans le témoin.
fn game() -> String {
    format!("v{}", crate::update::VERSION)
}

/// Ce qui distingue le compilateur dans les clés du cache (sa version et son empreinte ; FXC,
/// celui de Windows, est distingué par wgpu-hal).
fn cache_tag() -> String {
    format!("dxcompiler {VERSION} {}", &SUM[..16])
}

/// La préparation lancée par `start`.
static JOB: Mutex<Option<std::thread::JoinHandle<Option<PathBuf>>>> = Mutex::new(None);

/// Lance, sur un fil, dès le début du jeu : le cache des shaders (son dossier, son ménage), et
/// DXC (écrit ou vérifié), sauf s'il vaut mieux le laisser de côté. `ready` en donne la fin.
pub fn start() {
    let job = std::thread::Builder::new()
        .name("DXC et cache des shaders".into())
        .spawn(|| {
            let t0 = std::time::Instant::now();
            let data = minelib_assets::data_dir();
            let cache = cache_dir(&data);
            if !shadercache::configure(cache.clone(), &cache_tag(), &game()) {
                log::warn!("cache des shaders impossible dans {}", cache.display());
            }
            let gone =
                shadercache::sweep(&cache, std::time::Duration::from_secs(CACHE_DAYS * 86_400));
            if gone > 0 {
                log::info!("cache des shaders : {gone} shader(s) qui ne servaient plus retirés");
            }
            let dll = prepare(&data);
            log::info!(
                "shaders : {} ({:.0} ms)",
                match &dll {
                    Some(_) => format!("DXC {VERSION}, cache dans {}", cache.display()),
                    None => format!("FXC (celui de Windows), cache dans {}", cache.display()),
                },
                t0.elapsed().as_secs_f32() * 1000.0
            );
            dll
        });
    match job {
        Ok(j) => *JOB.lock().unwrap_or_else(|e| e.into_inner()) = Some(j),
        Err(e) => log::warn!("DXC : fil de préparation refusé ({e}) : FXC"),
    }
}

/// dxcompiler.dll prêt sur le disque (attend `start`) ; `None` : FXC.
pub fn ready() -> Option<PathBuf> {
    let job = JOB.lock().unwrap_or_else(|e| e.into_inner()).take()?;
    job.join().ok().flatten()
}

/// DXC pour ce lancement ? Puis écrit ou vérifié.
fn prepare(data: &Path) -> Option<PathBuf> {
    if !cfg!(windows) {
        return None;
    }
    // Essais : MINELIB_DXC=0, FXC comme avant la v420.
    if std::env::var("MINELIB_DXC").is_ok_and(|v| v.trim() == "0") {
        log::info!("DXC coupé (MINELIB_DXC=0)");
        return None;
    }
    if !usable(data) {
        return None;
    }
    install(data)
}

/// Faut-il essayer DXC à ce lancement ? Non s'il a refusé un shader dans cette version du jeu,
/// ou si le jeu s'est arrêté pendant ses compilations du démarrage (le refus est alors gardé).
fn usable(data: &Path) -> bool {
    let cache = cache_dir(data);
    let game = game();
    if let Some(f) = shadercache::failure_in(&cache) {
        if f.compiler == "dxc" && f.game == game {
            log::warn!(
                "DXC laissé de côté pour cette version ({game}), FXC à la place : {}",
                f.message
            );
            return false;
        }
        // Une version d'avant : on réessaie.
        let _ = std::fs::remove_file(cache.join(shadercache::FAILURE_FILE));
    }
    let witness = witness(data);
    if let Ok(text) = std::fs::read_to_string(&witness) {
        let _ = std::fs::remove_file(&witness);
        if text.trim() == game {
            let message = "le jeu s'est arrêté pendant les compilations de DXC du démarrage";
            log::warn!(
                "DXC laissé de côté pour cette version ({game}), FXC à la place : {message}"
            );
            let _ = std::fs::create_dir_all(&cache);
            shadercache::write_failure(
                &cache,
                &shadercache::Failure {
                    compiler: "dxc".into(),
                    tag: cache_tag(),
                    game,
                    message: message.into(),
                },
            );
            return false;
        }
    }
    true
}

/// dxcompiler.dll intact dans `.minelib\dxc` (écrit s'il manque ou ne l'est pas).
#[cfg(windows)]
fn install(data: &Path) -> Option<PathBuf> {
    use std::io::Read;
    let dir = dxc_dir(data);
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("DXC : dossier {} impossible ({e}) : FXC", dir.display());
        return None;
    }
    let path = dir.join(format!("dxcompiler-{VERSION}.dll"));
    let license = dir.join("LICENSE-LLVM.txt");
    if !license.exists() {
        let _ = std::fs::write(&license, LICENSE);
    }
    if intact(&path) {
        return Some(path);
    }
    let mut dll = Vec::with_capacity(SIZE);
    let unpacked = ruzstd::decoding::StreamingDecoder::new(PACKED)
        .map_err(|e| e.to_string())
        .and_then(|mut d| d.read_to_end(&mut dll).map_err(|e| e.to_string()));
    if let Err(e) = unpacked {
        log::error!("DXC : décompression impossible ({e}) : FXC");
        return None;
    }
    if dll.len() != SIZE || shadercache::fingerprint(&dll) != SUM {
        log::error!("DXC : dxcompiler.dll décompressé n'est pas le bon : FXC");
        return None;
    }
    // Écrit à côté puis renommé : jamais une DLL à moitié écrite sous son nom.
    let tmp = dir.join(format!("dxcompiler-{VERSION}.{}.tmp", std::process::id()));
    let written = std::fs::write(&tmp, &dll).and_then(|()| std::fs::rename(&tmp, &path));
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        log::warn!(
            "DXC : écriture de {} impossible ({e}) : FXC",
            path.display()
        );
        return None;
    }
    log::info!("DXC {VERSION} écrit dans {}", path.display());
    Some(path)
}

#[cfg(not(windows))]
fn install(_data: &Path) -> Option<PathBuf> {
    None
}

/// Le fichier est-il dxcompiler.dll de cette version, intact ?
#[cfg(any(windows, test))]
fn intact(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() == SIZE as u64)
        && std::fs::read(path).is_ok_and(|d| shadercache::fingerprint(&d) == SUM)
}

/// Les compilations de DXC du démarrage commencent (juste avant de créer le rendu avec lui) :
/// le témoin est posé. Encore là au lancement suivant (le jeu s'est arrêté avant `finished`, ou
/// sans fermeture normale) : FXC pour cette version (`usable`).
pub fn compiling() {
    let data = minelib_assets::data_dir();
    let _ = std::fs::create_dir_all(dxc_dir(&data));
    let _ = std::fs::write(witness(&data), game());
}

/// Les shaders du démarrage sont prêts (ou DXC n'a pas servi, ou le jeu se ferme normalement) :
/// le témoin est retiré.
pub fn finished() {
    let _ = std::fs::remove_file(witness(&minelib_assets::data_dir()));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minelib_dxc_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    /// (v420) DXC est essayé, sauf après un refus dans cette version du jeu ou un arrêt pendant
    /// ses compilations du démarrage (alors gardé comme un refus) ; une nouvelle version le
    /// réessaie.
    #[test]
    fn dxc_is_left_aside_after_a_failure_in_this_version_only() {
        let d = temp("refus");
        assert!(usable(&d), "rien de noté : DXC");
        // Un refus de cette version : FXC, et encore au lancement suivant.
        let cache = cache_dir(&d);
        std::fs::create_dir_all(&cache).unwrap();
        let refusal = |g: &str| shadercache::Failure {
            compiler: "dxc".into(),
            tag: cache_tag(),
            game: g.into(),
            message: "DXC compile error".into(),
        };
        shadercache::write_failure(&cache, &refusal(&game()));
        assert!(!usable(&d) && !usable(&d));
        // Un refus d'une version d'avant : réessayé (et oublié).
        shadercache::write_failure(&cache, &refusal("v1"));
        assert!(usable(&d));
        assert!(shadercache::failure_in(&cache).is_none());
        // Arrêté pendant les compilations : FXC pour cette version, gardé comme un refus.
        std::fs::create_dir_all(dxc_dir(&d)).unwrap();
        std::fs::write(witness(&d), game()).unwrap();
        assert!(!usable(&d));
        assert!(!witness(&d).exists());
        assert!(!usable(&d), "le refus reste pour cette version");
        // Le témoin d'une version d'avant : ignoré.
        let _ = std::fs::remove_file(cache.join(shadercache::FAILURE_FILE));
        std::fs::write(witness(&d), "v1").unwrap();
        assert!(usable(&d));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// (v420) Seul le bon dxcompiler.dll est donné au rendu : une autre taille ou un autre
    /// contenu (fichier abîmé, autre version) ne l'est pas.
    #[test]
    fn only_the_right_dll_is_used() {
        let d = temp("dll");
        let p = d.join("dxcompiler.dll");
        assert!(!intact(&p), "absent");
        std::fs::write(&p, vec![0u8; SIZE]).unwrap();
        assert!(!intact(&p), "bonne taille, autre contenu");
        std::fs::write(&p, b"MZ").unwrap();
        assert!(!intact(&p), "autre taille");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// (v420) Le DXC compressé dans le jeu redonne exactement dxcompiler.dll 1.9.2609.5 (sa
    /// taille et son empreinte).
    #[test]
    fn the_packed_dll_unpacks_to_the_right_one() {
        use std::io::Read;
        let mut dll = Vec::new();
        ruzstd::decoding::StreamingDecoder::new(PACKED)
            .unwrap()
            .read_to_end(&mut dll)
            .unwrap();
        assert_eq!(dll.len(), SIZE);
        assert_eq!(shadercache::fingerprint(&dll), SUM);
    }
}
