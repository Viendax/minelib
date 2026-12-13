//! Mise à jour automatique depuis les versions publiées sur GitHub (« Releases » de
//! `Viendax/minelib`, étiquette `vNN`, avec l'exécutable du jeu en pièce jointe).
//!
//! - Au lancement : s'il existe une version plus récente, le jeu la télécharge, prend sa
//!   place et redémarre dessus avant même qu'on ait joué.
//! - Pendant le jeu : vérification toutes les 10 minutes ; une version trouvée fait
//!   apparaître le bouton « Mettre à jour » sur l'accueil.
//!
//! Remplacement sous Windows : l'exécutable en cours est renommé (`….old`, ou `….old1`,
//! `….old2`… si un `….old` ne s'efface pas), le nouveau prend son nom, il est lancé, et
//! l'ancien est effacé au démarrage suivant.
//!
//! (v386) Une version posée à la place de celle qui tourne (par le lanceur, ou installée à la
//! main pendant qu'on joue) est proposée telle quelle : « Mettre à jour » relance le jeu
//! dessus, sans rien télécharger, et une version publiée plus ancienne qu'elle n'est jamais
//! installée par-dessus.
//!
//! (v463) Sur Mac aussi : la Release porte un jeu par processeur, `minelib_vNN_macos-aarch64`
//! (puce Apple) et `minelib_vNN_macos-x86_64` (Intel), avec leur `.sha256` et leur `.zst`
//! (voir `game_asset_for`). Le nouveau jeu est rendu exécutable avant de prendre la place de
//! l'ancien.
//! `MINELIB_NO_UPDATE=1` désactive tout.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};
use sha2::{Digest, Sha256};

/// Orange des messages « mise à jour disponible ».
pub const ORANGE: [f32; 4] = [1.0, 0.55, 0.1, 1.0];

/// Fichier tenu pendant une partie FPS en ligne (dans le dossier du jeu) : version et
/// début. Le jeu ne se met pas à jour tant qu'il est là, le lanceur non plus (une partie
/// commencée dans une version se finit dans cette version).
pub const MATCH_LOCK: &str = "partie_en_cours.txt";
/// Au-delà, le fichier est oublié (partie abandonnée).
pub const MATCH_LOCK_TTL: u64 = 3 * 3600;

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Partie en cours notée dans `root` : sa version.
pub fn match_lock(root: &std::path::Path) -> Option<u32> {
    let text = std::fs::read_to_string(root.join(MATCH_LOCK)).ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    let (v, t) = (get("version")?, get("debut")?);
    (unix_now().saturating_sub(t) < MATCH_LOCK_TTL).then_some(v as u32)
}

pub fn write_match_lock(root: &std::path::Path) {
    let _ = std::fs::write(
        root.join(MATCH_LOCK),
        format!("version={VERSION}\ndebut={}\n", unix_now()),
    );
}

pub fn clear_match_lock(root: &std::path::Path) {
    let _ = std::fs::remove_file(root.join(MATCH_LOCK));
}

/// Numéro de cette version (l'étiquette GitHub est `v` suivi de ce nombre).
pub const VERSION: u32 = 523;
const REPO: &str = "https://api.github.com/repos/Viendax/minelib/releases";
const EVERY: Duration = Duration::from_secs(120);

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: u32,
    /// Vide : version déjà posée sur le disque à la place de celle qui tourne (`on_disk`).
    pub url: String,
    pub size: u64,
    /// Empreinte SHA-256 publiée avec l'exécutable (fichier `.sha256`), si elle existe.
    pub sha256_url: Option<String>,
}

impl Release {
    /// (v386) La version `version`, déjà posée à la place de celle qui tourne : il n'y a qu'à
    /// relancer le jeu.
    fn installed(version: u32) -> Self {
        Self {
            version,
            url: String::new(),
            size: 0,
            sha256_url: None,
        }
    }

    pub fn on_disk(&self) -> bool {
        self.url.is_empty()
    }
}

/// Client HTTPS : certificats du système (Windows), pour passer aussi derrière un
/// antivirus ou un réseau d'entreprise qui inspecte les connexions (sinon « certificat
/// inconnu » et le téléchargement échoue).
pub(crate) fn http() -> ureq::Agent {
    use ureq::tls::{RootCerts, TlsConfig};
    ureq::Agent::config_builder()
        .tls_config(
            TlsConfig::builder()
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .into()
}

/// Version annoncée par une étiquette (`v63`, `v63.0`, `63`).
pub fn parse_tag(tag: &str) -> Option<u32> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    t.split(['.', '-']).next()?.parse().ok()
}

/// (v463) Le jeu publié pour le système `os` et le processeur `arch` (les noms de
/// `std::env::consts`), d'après le nom d'une pièce jointe (en minuscules) :
/// `minelib_vNN.exe` sous Windows (ni le relais, ni le lanceur), `minelib_vNN_<os>-<arch>`
/// ailleurs (`minelib_v460_macos-aarch64`). Ses `.sha256` et `.zst` n'en sont pas.
pub fn game_asset_for(name: &str, os: &str, arch: &str) -> bool {
    if os == "windows" {
        return name.ends_with(".exe")
            && name.contains("minelib")
            && !name.contains("relay")
            && !name.contains("launcher");
    }
    name.strip_prefix("minelib_v")
        .and_then(|rest| rest.strip_suffix(&format!("_{os}-{arch}")))
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// Lit la réponse de l'API GitHub : version et exécutable du jeu (pas celui du relais),
/// avec son empreinte si elle est publiée.
pub fn parse_release(json: &str) -> Option<Release> {
    parse_release_for(json, std::env::consts::OS, std::env::consts::ARCH)
}

/// (v463) `parse_release` pour un autre système (essais).
fn parse_release_for(json: &str, os: &str, arch: &str) -> Option<Release> {
    let v: serde_json::Value = serde_json::from_str(json).ok()?;
    let version = parse_tag(v.get("tag_name")?.as_str()?)?;
    let assets = v.get("assets")?.as_array()?;
    let name_of = |a: &serde_json::Value| {
        a.get("name")
            .and_then(|n| n.as_str())
            .unwrap_or("")
            .to_lowercase()
    };
    let asset = assets
        .iter()
        .find(|a| game_asset_for(&name_of(a), os, arch))?;
    let exe_name = name_of(asset);
    let sha256_url = assets
        .iter()
        .find(|a| name_of(a) == format!("{exe_name}.sha256"))
        .and_then(|a| a.get("browser_download_url")?.as_str())
        .map(str::to_string);
    Some(Release {
        version,
        url: asset.get("browser_download_url")?.as_str()?.to_string(),
        size: asset.get("size").and_then(|s| s.as_u64()).unwrap_or(0),
        sha256_url,
    })
}

/// Ce que dit GitHub de la dernière version.
enum Latest {
    Newer(Release),
    UpToDate,
    /// Aucune version publiée (le dépôt n'a pas encore de Release).
    NoRelease,
}

fn get(url: &str) -> std::result::Result<String, ureq::Error> {
    let mut resp = http()
        .get(url)
        .header("User-Agent", "minelib-updater")
        .header("Accept", "application/vnd.github+json")
        .call()?;
    resp.body_mut().read_to_string()
}

fn fetch_latest() -> Result<Latest> {
    match get(&format!("{REPO}/latest")) {
        Ok(text) => Ok(match parse_release(&text) {
            Some(r) if r.version > VERSION => Latest::Newer(r),
            _ => Latest::UpToDate,
        }),
        Err(ureq::Error::StatusCode(404)) => Ok(Latest::NoRelease),
        Err(ureq::Error::StatusCode(403)) => {
            Err(anyhow!("GitHub limite les demandes, réessai plus tard"))
        }
        Err(e) => Err(anyhow!(e)).context("GitHub injoignable"),
    }
}

/// Empreinte SHA-256 publiée (64 chiffres hexadécimaux au début du fichier).
fn fetch_sha256(url: &str) -> Result<[u8; 32]> {
    let text = get(url).context("empreinte")?;
    parse_sha256(&text).ok_or_else(|| anyhow!("empreinte illisible"))
}

pub fn parse_sha256(text: &str) -> Option<[u8; 32]> {
    let hex = text.split_whitespace().next()?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(hex.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Télécharge l'exécutable en comptant les octets reçus (`done`), puis le vérifie : un
/// exécutable Windows, de la taille annoncée, et de l'empreinte publiée quand il y en a une.
fn download(r: &Release, done: &AtomicU64) -> Result<Vec<u8>> {
    use std::io::Read;
    let expected = match &r.sha256_url {
        Some(u) => Some(fetch_sha256(u)?),
        None => None,
    };
    let mut resp = http()
        .get(&r.url)
        .header("User-Agent", "minelib-updater")
        .call()
        .context("téléchargement")?;
    let mut reader = resp
        .body_mut()
        .with_config()
        .limit(512 * 1024 * 1024)
        .reader();
    let mut bytes = Vec::with_capacity(r.size as usize);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf).context("téléchargement interrompu")?;
        if n == 0 {
            break;
        }
        bytes.extend_from_slice(&buf[..n]);
        done.store(bytes.len() as u64, Ordering::Relaxed);
    }
    if !looks_like_game(&bytes, std::env::consts::OS)
        || (r.size > 0 && bytes.len() as u64 != r.size)
    {
        return Err(anyhow!("fichier reçu invalide"));
    }
    if let Some(want) = expected {
        let got: [u8; 32] = Sha256::digest(&bytes).into();
        if got != want {
            return Err(anyhow!(
                "empreinte différente de celle publiée : fichier refusé"
            ));
        }
    }
    Ok(bytes)
}

/// Un programme pour le système `os`, d'après ses premiers octets : `MZ` (Windows), Mach-O
/// 64 bits ou universel (Mac), ELF (Linux). Plus petit qu'1 Ko : ce n'est pas le jeu.
fn looks_like_game(bytes: &[u8], os: &str) -> bool {
    if bytes.len() < 1024 {
        return false;
    }
    match os {
        "windows" => bytes.starts_with(b"MZ"),
        // 0xFEEDFACF écrit en petit-boutiste (arm64, x86_64) ; 0xCAFEBABE : plusieurs
        // processeurs dans le même fichier.
        "macos" => {
            bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe])
                || bytes.starts_with(&[0xca, 0xfe, 0xba, 0xbe])
        }
        _ => bytes.starts_with(b"\x7fELF"),
    }
}

/// (v386) Le jeu installé par le lanceur (`minelib.exe`, avec `version.txt` à côté) ? Une
/// copie gardée à côté (`minelib_v380.exe`) ou un exécutable téléchargé à la main n'en est
/// pas un : `version.txt` ne parle pas d'eux.
fn is_installed_game(exe: &Path) -> bool {
    exe.file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case("minelib.exe") || n == "minelib")
}

/// (v386) Version du jeu installé, d'après `version.txt` (voir `is_installed_game`).
fn installed_version(exe: &Path) -> Option<u32> {
    if !is_installed_game(exe) {
        return None;
    }
    std::fs::read_to_string(exe.with_file_name("version.txt"))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// (v386) Taille et date de l'exécutable du jeu, notées au lancement : un exécutable posé à
/// sa place pendant que le jeu tourne les change.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ExeStamp {
    len: u64,
    modified: Option<std::time::SystemTime>,
}

fn exe_stamp(exe: &Path) -> Option<ExeStamp> {
    let m = std::fs::metadata(exe).ok()?;
    Some(ExeStamp {
        len: m.len(),
        modified: m.modified().ok(),
    })
}

/// (v386) Version posée à la place de celle qui tourne, plus récente qu'elle : l'exécutable
/// du jeu installé a changé depuis le lancement (`started`), et `version.txt` dit plus que
/// `VERSION`. Rien tant que le fichier n'a pas changé : un `version.txt` en avance sur
/// l'exécutable lui-même ne fait pas relancer le jeu en boucle.
fn replaced_by_newer(exe: &Path, started: Option<ExeStamp>) -> Option<u32> {
    let now = exe_stamp(exe)?;
    if started.is_none() || Some(now) == started {
        return None;
    }
    installed_version(exe).filter(|&v| v > VERSION)
}

/// (v386) Que proposer, d'après GitHub et ce qui est posé sur le disque (`on_disk`, voir
/// `replaced_by_newer`) : une version publiée plus récente que tout, sinon la version posée
/// sur le disque (relancer, rien à télécharger). Jamais une version publiée plus ancienne
/// que celle posée sur le disque : elle la remplacerait.
fn offer(latest: Result<Latest>, on_disk: Option<u32>) -> Msg {
    match (latest, on_disk) {
        (Ok(Latest::Newer(r)), Some(v)) if r.version > v => Msg::Found(r),
        (_, Some(v)) => Msg::Found(Release::installed(v)),
        (Ok(Latest::Newer(r)), None) => Msg::Found(r),
        (Ok(Latest::UpToDate), None) => Msg::UpToDate,
        (Ok(Latest::NoRelease), None) => Msg::NoRelease,
        (Err(e), None) => Msg::Failed(format!("{e:#}")),
    }
}

/// (v386) Où mettre de côté l'exécutable en cours : `….old`, ou, s'il ne s'efface pas,
/// `….old1`, `….old2`… Un `….old` ne s'efface pas quand une version d'avant tourne encore
/// dessus : mise de côté pendant qu'elle tournait (version posée à sa place par le lanceur ou
/// à la main), elle n'a pas été fermée depuis. Avant, la mise à jour s'arrêtait là (« mise de
/// côté de l'ancienne version : accès refusé », 29 novembre).
fn aside_name(exe: &Path) -> PathBuf {
    for i in 0..10 {
        let p = old_name(exe, i);
        let _ = std::fs::remove_file(&p);
        if std::fs::symlink_metadata(&p).is_err() {
            return p;
        }
    }
    exe.with_extension(format!("old{}", unix_now()))
}

/// `….old` (0), `….old1`, `….old2`…
fn old_name(exe: &Path, i: u32) -> PathBuf {
    if i == 0 {
        exe.with_extension("old")
    } else {
        exe.with_extension(format!("old{i}"))
    }
}

/// Remplace l'exécutable en cours par `bytes` et lance la nouvelle version.
fn install_and_restart(bytes: &[u8], version: u32) -> Result<()> {
    let exe = std::env::current_exe()?;
    let new = exe.with_extension("new");
    std::fs::write(&new, bytes).context("écriture de la nouvelle version")?;
    // (v463) Mac (et Linux) : un fichier écrit n'est pas exécutable. Sans ça, le redémarrage
    // sur la nouvelle version échoue (« permission refusée ») après avoir mis l'ancienne de côté.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755))
            .context("nouvelle version rendue exécutable")?;
    }
    let old = aside_name(&exe);
    std::fs::rename(&exe, &old).context("mise de côté de l'ancienne version")?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e).context("mise en place de la nouvelle version");
    }
    // Jeu installé par le lanceur : il lit la version dans `version.txt`, à côté. (v386) Pas
    // pour une copie gardée à côté : `version.txt` ne parle pas d'elle.
    if let Some(v) = Some(exe.with_file_name("version.txt"))
        .filter(|v| is_installed_game(&exe) && v.exists())
    {
        let _ = std::fs::write(v, version.to_string());
    }
    restart()
}

/// Lance l'exécutable du jeu (la version qui vient d'être posée) et ferme celui-ci.
fn restart() -> Result<()> {
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    // (v344) La nouvelle version prend la place de celle-ci : elle doit pouvoir prendre le
    // verrou du jeu (`hold_instance_lock`).
    release_instance_lock();
    relaunch_command(&exe, args)
        .spawn()
        .context("lancement de la nouvelle version")?;
    log::info!("mise à jour installée, redémarrage");
    std::process::exit(0);
}

/// (v495) Le jeu redémarre, à la demande du joueur (le bouton ↻ d'une option qui ne compte
/// qu'au prochain lancement, comme la carte graphique) : le même exécutable, relancé avec les
/// mêmes arguments, prend le verrou du jeu ; celui-ci s'arrête. Après la fermeture habituelle
/// (`Closing` : la partie enregistrée, les mondes rangés). Rend une erreur si le lancement
/// échoue (le jeu reste alors ouvert).
pub fn relaunch() -> Result<()> {
    let exe = std::env::current_exe()?;
    let args: Vec<String> = std::env::args().skip(1).collect();
    release_instance_lock();
    if let Err(e) = relaunch_command(&exe, args).spawn() {
        // (Le verrou repris : ce jeu reste ouvert, seul sur son dossier.)
        if let Some(root) = INSTANCE_ROOT.lock().unwrap().clone() {
            hold_instance_lock(&root);
        }
        return Err(e).context("relance du jeu");
    }
    log::info!("redémarrage du jeu demandé par le joueur");
    std::process::exit(0);
}

/// (v498) La commande qui relance le jeu (`exe`, avec `args`) : « quand le jeu se relance tout
/// seul, s'il n'était pas en focus, ne le fais pas passer devant ; si tu ne peux pas le remettre
/// où il était, derrière, démarre-le réduit » (Viendax, 12 décembre) : sans la main, le jeu
/// relancé s'ouvre sans prendre la main (`minelib_platform::BACKGROUND_ENV`) ; (v503) sous
/// Windows, là où était sa fenêtre, derrière les mêmes fenêtres (réduit seulement si elle
/// l'était, ou si la fenêtre de devant n'est plus là) : `relaunch_background`.
fn relaunch_command(exe: &Path, args: Vec<String>) -> std::process::Command {
    let mut cmd = std::process::Command::new(exe);
    cmd.args(args);
    match minelib_platform::relaunch_background() {
        None => {
            cmd.env_remove(minelib_platform::BACKGROUND_ENV);
        }
        Some(place) => {
            log::info!("le jeu n'a pas la main : relancé sans passer devant ({place})");
            cmd.env(minelib_platform::BACKGROUND_ENV, place);
        }
    }
    cmd
}

/// (v495) Le dossier du jeu dont ce jeu tient le verrou (pour le reprendre si une relance
/// échoue).
static INSTANCE_ROOT: std::sync::Mutex<Option<std::path::PathBuf>> = std::sync::Mutex::new(None);

/// (v344) Verrou du jeu (`<dossier du jeu>/jeu.lock`), tenu tant que le jeu tourne.
static INSTANCE_LOCK: std::sync::Mutex<Option<std::fs::File>> = std::sync::Mutex::new(None);

/// (v344) Un seul jeu à la fois sur un même dossier du jeu. Deux jeux ouverts (l'autre PC de
/// Viendax, 26 novembre : relancé à la main pendant qu'une mise à jour redémarrait) se
/// partagent ses fichiers, son relais, ses comptes. Rend faux si un autre jeu tient déjà
/// le verrou (le système le rend si ce jeu-là s'arrête, même en plantant).
pub fn hold_instance_lock(root: &std::path::Path) -> bool {
    let Ok(f) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(root.join("jeu.lock"))
    else {
        // (Dossier en lecture seule, par exemple : on n'empêche rien.)
        return true;
    };
    match f.try_lock() {
        Ok(()) => {
            *INSTANCE_LOCK.lock().unwrap() = Some(f);
            *INSTANCE_ROOT.lock().unwrap() = Some(root.to_path_buf());
            true
        }
        Err(std::fs::TryLockError::WouldBlock) => false,
        Err(_) => true,
    }
}

/// (v344) Rend le verrou du jeu (juste avant de lancer la version qui le remplace).
pub fn release_instance_lock() {
    INSTANCE_LOCK.lock().unwrap().take();
}

/// (v460) Le jeu se ferme et ses mondes partent au dépôt (`Closing`, dans `main.rs`), fenêtre
/// ouverte ou déjà cachée : un jeu lancé pendant ce temps l'attend au lieu de dire « Minelib
/// est déjà ouvert » (`hold_instance_lock_waiting`). Un fichier à côté du verrou (le verrou,
/// lui, ne se lit pas sous Windows tant qu'il est tenu).
const CLOSING_MARK: &str = "jeu.fermeture";

/// (v460) Ce jeu commence à se fermer.
pub fn note_closing(root: &std::path::Path) {
    let _ = std::fs::write(root.join(CLOSING_MARK), b"fermeture en cours\n");
}

/// (v460) Ce jeu a fini de se fermer.
pub fn closing_done(root: &std::path::Path) {
    let _ = std::fs::remove_file(root.join(CLOSING_MARK));
}

/// (v460) Prend le verrou du jeu (`hold_instance_lock`). Tenu par un jeu qui se ferme (il finit
/// de poser ses mondes au dépôt) : l'attend, `max` au plus. Rend faux si un autre jeu le tient
/// encore (ouvert pour de bon, ou trop long à se fermer).
pub fn hold_instance_lock_waiting(root: &std::path::Path, max: Duration) -> bool {
    let mark = root.join(CLOSING_MARK);
    if hold_instance_lock(root) {
        // (Celui d'un jeu arrêté net pendant sa fermeture : plus rien à attendre.)
        let _ = std::fs::remove_file(&mark);
        return true;
    }
    if !mark.exists() {
        return false;
    }
    log::info!(
        "le jeu d'avant finit de se fermer (ses mondes partent au dépôt) : ce lancement l'attend \
         ({} s au plus)",
        max.as_secs()
    );
    let t = Instant::now();
    while t.elapsed() < max {
        std::thread::sleep(Duration::from_millis(200));
        if hold_instance_lock(root) {
            log::info!("le jeu d'avant s'est fermé : attendu {:.1} s", t.elapsed().as_secs_f32());
            let _ = std::fs::remove_file(&mark);
            return true;
        }
    }
    false
}

/// Efface l'ancienne version laissée par une mise à jour (`….old`, `….old1`… : voir
/// `aside_name`) et un téléchargement resté en plan (`….new`).
pub fn cleanup() {
    if let Ok(exe) = std::env::current_exe() {
        cleanup_beside(&exe);
    }
}

fn cleanup_beside(exe: &Path) {
    for i in 0..10 {
        let _ = std::fs::remove_file(old_name(exe, i));
    }
    let _ = std::fs::remove_file(exe.with_extension("new"));
}

/// L'exécutable en cours est-il celui publié pour cette version ? Une vérification
/// honnête : elle repère un fichier abîmé ou modifié, elle n'empêche pas un tricheur
/// décidé de mentir (c'est le rôle des garants, qui rejouent les parties).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Integrity {
    Unknown,
    /// Identique à la version officielle.
    Official,
    /// Différent de la version officielle (modifié, abîmé, ou compilé soi-même).
    Modified,
    /// Pas d'empreinte publiée pour cette version.
    Unpublished,
}

fn self_check() -> Integrity {
    let Ok(exe) = std::env::current_exe() else {
        return Integrity::Unknown;
    };
    let Ok(bytes) = std::fs::read(&exe) else {
        return Integrity::Unknown;
    };
    let mine: [u8; 32] = Sha256::digest(&bytes).into();
    let Ok(text) = get(&format!("{REPO}/tags/v{VERSION}")) else {
        return Integrity::Unpublished;
    };
    let Some(url) = parse_release(&text).and_then(|r| r.sha256_url) else {
        return Integrity::Unpublished;
    };
    match fetch_sha256(&url) {
        Ok(h) if h == mine => Integrity::Official,
        Ok(_) => Integrity::Modified,
        Err(_) => Integrity::Unknown,
    }
}

enum Msg {
    Found(Release),
    UpToDate,
    NoRelease,
    Downloaded(Vec<u8>),
    Failed(String),
    Integrity(Integrity),
}

/// État de la mise à jour, interrogé à chaque image.
pub struct Updater {
    enabled: bool,
    rx: Option<Receiver<Msg>>,
    /// Vérification de l'exécutable (fil à part).
    integrity_rx: Option<Receiver<Msg>>,
    next_check: Instant,
    pub available: Option<Release>,
    /// Message à afficher (téléchargement, erreur).
    pub status: Option<String>,
    downloading: bool,
    /// Octets reçus du téléchargement en cours.
    done: Arc<AtomicU64>,
    /// Résultat de la dernière vérification.
    pub check: Check,
    pub integrity: Integrity,
    /// Partie FPS en ligne en cours dans cette version : pas de mise à jour avant sa fin.
    pub hold: Option<u32>,
    /// (v344) Téléchargée, installée dans un instant : le temps d'afficher ce qui se passe.
    /// (v386) Sans octets : version déjà posée sur le disque, le jeu n'a qu'à redémarrer.
    installing: Option<(Vec<u8>, u32, Instant)>,
    /// (v386) L'exécutable du jeu au lancement (voir `replaced_by_newer`).
    started: Option<ExeStamp>,
    /// (v487) La version déjà lancée sans clic sur l'accueil (`auto_due`) ; 0 : aucune.
    auto_tried: u32,
}

/// (v344) Le message du redémarrage reste affiché ce temps avant que la fenêtre se ferme.
const RESTART_SAY_S: f32 = 2.0;

/// (v344) Ce qu'on voit juste avant le redémarrage : la fenêtre se ferme, et celle de la
/// nouvelle version met jusqu'à une minute à s'ouvrir (préparation des shaders). Avant, rien
/// n'était dit : sur l'autre PC de Viendax (26 novembre, 02:36), le jeu semblait planté, et
/// il a été relancé à la main pendant que la nouvelle version démarrait (deux jeux ouverts).
pub fn restart_note(version: u32) -> String {
    format!(
        "Version {version} installée : le jeu redémarre. Sa fenêtre revient d'elle-même en \
         moins d'une minute, ne le relance pas."
    )
}

/// Ce que l'on sait de la version : pas encore vérifiée, à jour, ou impossible à vérifier.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Check {
    Pending,
    UpToDate,
    Unreachable,
    /// Aucune version publiée sur GitHub.
    NoRelease,
    /// Mises à jour coupées (`MINELIB_NO_UPDATE`, ou ni Windows ni Mac).
    Off,
    /// Lancé par le lanceur, qui l'a mis à jour juste avant.
    Launcher,
}

impl Updater {
    pub fn new() -> Self {
        // Lancé par le lanceur : c'est lui qui tient le jeu à jour depuis GitHub.
        let by_launcher = std::env::var_os("MINELIB_LAUNCHER").is_some();
        // Le lanceur met le jeu à jour avant de le lancer ; ensuite, comme sans lanceur, le
        // jeu vérifie toutes les 10 minutes et propose « Mettre à jour » sur l'accueil.
        // (v463) Et sur Mac, où la Release porte le jeu pour la puce Apple et pour Intel.
        let enabled = cfg!(any(windows, target_os = "macos"))
            && std::env::var_os("MINELIB_NO_UPDATE").is_none();
        let started = std::env::current_exe().ok().and_then(|e| exe_stamp(&e));
        let mut integrity_rx = None;
        if enabled {
            cleanup();
            let (tx, rx) = channel();
            integrity_rx = Some(rx);
            let _ = std::thread::Builder::new()
                .name("vérification".into())
                .spawn(move || {
                    let _ = tx.send(Msg::Integrity(self_check()));
                });
        }
        Self {
            enabled,
            rx: None,
            integrity_rx,
            // Tout juste mis à jour par le lanceur : première vérification un peu plus tard.
            next_check: Instant::now()
                + if by_launcher {
                    Duration::from_secs(60)
                } else {
                    Duration::ZERO
                },
            available: None,
            status: None,
            downloading: false,
            done: Arc::new(AtomicU64::new(0)),
            check: if by_launcher {
                Check::Launcher
            } else if enabled {
                Check::Pending
            } else {
                Check::Off
            },
            integrity: Integrity::Unknown,
            hold: None,
            installing: None,
            started,
            auto_tried: 0,
        }
    }

    fn spawn(&mut self, f: impl FnOnce() -> Msg + Send + 'static) {
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let _ = std::thread::Builder::new()
            .name("mise à jour".into())
            .spawn(move || {
                let _ = tx.send(f());
            });
    }

    /// (v459) Une version téléchargée attend de redémarrer le jeu (le message du redémarrage a
    /// eu le temps d'être vu) : le jeu range d'abord les mondes du relais de ce PC, puis laisse
    /// `poll` redémarrer (`may_restart`).
    pub fn restart_due(&self) -> bool {
        self.enabled
            && self
                .installing
                .as_ref()
                .is_some_and(|(_, _, t)| t.elapsed().as_secs_f32() >= RESTART_SAY_S)
    }

    /// À chaque image. `fresh` : le joueur n'a encore rien lancé (mise à jour immédiate).
    /// `may_restart` (v459) : le jeu peut redémarrer maintenant (voir `restart_due`).
    pub fn poll(&mut self, fresh: bool, may_restart: bool) {
        if !self.enabled {
            return;
        }
        if may_restart && self.restart_due() {
            if let Some((bytes, version, _)) = self.installing.take() {
                let done = if bytes.is_empty() {
                    restart()
                } else {
                    install_and_restart(&bytes, version)
                };
                if let Err(e) = done {
                    self.downloading = false;
                    // (v386) Dit aussi dans le journal (avant : à l'écran seulement).
                    log::warn!("mise à jour vers la version {version} impossible : {e:#}");
                    self.status = Some(format!("Mise à jour impossible : {e:#}"));
                }
            }
        }
        if let Some(rx) = &self.integrity_rx {
            if let Ok(Msg::Integrity(i)) = rx.try_recv() {
                self.integrity = i;
                self.integrity_rx = None;
                if i == Integrity::Modified {
                    log::warn!("cet exécutable n'est pas celui publié pour la version {VERSION}");
                }
            }
        }
        if self.rx.is_none() && !self.downloading && Instant::now() >= self.next_check {
            self.next_check = Instant::now() + EVERY;
            let started = self.started;
            self.spawn(move || {
                let on_disk = std::env::current_exe()
                    .ok()
                    .and_then(|exe| replaced_by_newer(&exe, started));
                offer(fetch_latest(), on_disk)
            });
        }
        let Some(rx) = &self.rx else { return };
        let Ok(msg) = rx.try_recv() else { return };
        self.rx = None;
        match msg {
            Msg::Found(r) => {
                if r.on_disk() {
                    log::info!(
                        "version {} posée à la place de celle-ci (ici {VERSION}) : à relancer",
                        r.version
                    );
                } else {
                    log::info!("version {} disponible (ici {VERSION})", r.version);
                }
                self.available = Some(r);
                if fresh && self.hold.is_none() {
                    self.start();
                }
            }
            Msg::UpToDate => {
                static SAID: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !SAID.swap(true, Ordering::Relaxed) {
                    log::info!("mises à jour : version {VERSION} à jour");
                }
                if self.check != Check::Launcher {
                    self.check = Check::UpToDate;
                }
            }
            Msg::NoRelease => self.check = Check::NoRelease,
            // (v344) Installée un peu après : le message du redémarrage a le temps d'être vu.
            Msg::Downloaded(bytes) => {
                let version = self.available.as_ref().map_or(VERSION, |r| r.version);
                log::info!("version {version} téléchargée et vérifiée : installation");
                self.status = Some(restart_note(version));
                self.installing = Some((bytes, version, Instant::now()));
            }
            Msg::Failed(e) => {
                if !self.downloading && self.available.is_none() && self.check != Check::Launcher {
                    self.check = Check::Unreachable;
                }
                let was_downloading = self.downloading;
                self.downloading = false;
                log::info!("mise à jour : {e}");
                if was_downloading || self.available.is_some() {
                    self.status = Some(format!("Mise à jour impossible : {e}"));
                }
            }
            Msg::Integrity(_) => {}
        }
    }

    /// Bouton « Mettre à jour » (ou lancement) : télécharge puis redémarre.
    pub fn start(&mut self) {
        let Some(r) = self.available.clone() else {
            return;
        };
        if self.downloading {
            return;
        }
        if let Some(v) = self.hold {
            self.status = Some(format!(
                "Partie en cours en version {v} : mise à jour après la fin de la partie."
            ));
            return;
        }
        self.downloading = true;
        // (v386) Déjà posée sur le disque : rien à télécharger, le jeu redémarre dessus.
        if r.on_disk() {
            log::info!("redémarrage sur la version {} posée sur le disque", r.version);
            self.status = Some(restart_note(r.version));
            self.installing = Some((Vec::new(), r.version, Instant::now()));
            return;
        }
        self.done.store(0, Ordering::Relaxed);
        self.status = Some(format!("Mise à jour vers la version {}…", r.version));
        let done = self.done.clone();
        self.spawn(move || match download(&r, &done) {
            Ok(b) => Msg::Downloaded(b),
            Err(e) => Msg::Failed(format!("{e:#}")),
        });
    }

    pub fn busy(&self) -> bool {
        self.downloading
    }

    /// (v487) Une version attend (publiée, ou posée sur le disque), le joueur est sur
    /// l'accueil (`idle`) et rien n'est en route : la version à installer sans clic. Une seule
    /// fois par version (si elle échoue, le bouton « Mettre à jour » reste).
    pub fn auto_due(&mut self, idle: bool) -> Option<u32> {
        if !self.enabled || !idle || self.downloading || self.installing.is_some() {
            return None;
        }
        if self.hold.is_some() {
            return None;
        }
        let v = self.available.as_ref()?.version;
        if self.auto_tried == v {
            return None;
        }
        self.auto_tried = v;
        Some(v)
    }

    /// Ligne « version » à afficher (accueil, pause) et sa couleur.
    pub fn line(&self) -> (String, [f32; 4]) {
        // (v495) Seulement quand une version plus récente attend la fin de la partie : « bonne
        // version pour finir ma partie en cours n'a pas besoin de s'afficher si on n'a pas
        // changé de version » (Viendax). Sinon, la ligne de toujours (« à jour »…).
        if let Some(v) = self
            .hold
            .filter(|&v| v == VERSION && self.available.as_ref().is_some_and(|r| r.version > v))
        {
            return (
                format!("Minelib v{v} - bonne version pour finir ta partie en cours"),
                [0.4, 1.0, 0.4, 1.0],
            );
        }
        let (state, color) = match (&self.available, self.check) {
            (Some(r), _) if r.on_disk() => (
                format!("version {} installée : relance le jeu", r.version),
                ORANGE,
            ),
            (Some(r), _) => (
                format!("mise à jour disponible : version {}", r.version),
                ORANGE,
            ),
            (None, Check::UpToDate) => ("à jour".to_string(), [0.5, 1.0, 0.5, 1.0]),
            (None, Check::Pending) => ("vérification…".to_string(), [0.7, 0.7, 0.7, 1.0]),
            (None, Check::Unreachable) => (
                "version non vérifiée (GitHub injoignable)".to_string(),
                [1.0, 0.55, 0.4, 1.0],
            ),
            (None, Check::NoRelease) => (
                "aucune version publiée sur GitHub".to_string(),
                [0.8, 0.8, 0.6, 1.0],
            ),
            (None, Check::Off) => ("mises à jour désactivées".to_string(), [0.7, 0.7, 0.7, 1.0]),
            (None, Check::Launcher) => ("à jour (lanceur)".to_string(), [0.5, 1.0, 0.5, 1.0]),
        };
        let files = match self.integrity {
            Integrity::Official => " - fichiers vérifiés",
            Integrity::Modified => " - exécutable non officiel",
            Integrity::Unknown | Integrity::Unpublished => "",
        };
        let color = if self.integrity == Integrity::Modified {
            [1.0, 0.55, 0.4, 1.0]
        } else {
            color
        };
        (format!("Minelib v{VERSION} - {state}{files}"), color)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v344) Un seul jeu à la fois sur un dossier du jeu : un second lancement trouve le
    /// verrou pris ; rendu (redémarrage de mise à jour), la nouvelle version le prend.
    #[test]
    fn a_second_game_finds_the_lock_taken_until_it_is_released() {
        let dir = std::env::temp_dir().join(format!("minelib-verrou-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert!(hold_instance_lock(&dir));
        assert!(!hold_instance_lock(&dir), "déjà lancé");
        release_instance_lock();
        assert!(hold_instance_lock(&dir), "après le redémarrage");
        // (v460) Tenu par un jeu ouvert : pas d'attente. Tenu par un jeu qui se ferme : le
        // suivant l'attend, puis le prend (et efface la marque).
        let t = Instant::now();
        assert!(!hold_instance_lock_waiting(&dir, Duration::from_secs(5)), "ouvert pour de bon");
        assert!(t.elapsed() < Duration::from_secs(1));
        note_closing(&dir);
        let rend = std::thread::spawn(|| {
            std::thread::sleep(Duration::from_millis(400));
            release_instance_lock();
        });
        assert!(hold_instance_lock_waiting(&dir, Duration::from_secs(5)), "attendu");
        assert!(t.elapsed() >= Duration::from_millis(400));
        assert!(!dir.join(CLOSING_MARK).exists());
        rend.join().unwrap();
        release_instance_lock();
        // Une marque laissée par un jeu arrêté net : le verrou est libre, elle s'efface.
        note_closing(&dir);
        assert!(hold_instance_lock_waiting(&dir, Duration::from_secs(5)));
        assert!(!dir.join(CLOSING_MARK).exists());
        release_instance_lock();
        let note = restart_note(345);
        assert!(note.contains("345") && note.contains("ne le relance pas"));
        assert!((1.0..=4.0).contains(&RESTART_SAY_S));
        let src = include_str!("update.rs");
        let restart = &src[src.find("fn restart(").unwrap()..];
        let restart = &restart[..restart.find("\n}\n").unwrap()];
        assert!(
            restart.find("release_instance_lock()").unwrap() < restart.find(".spawn()").unwrap()
        );
        let install = &src[src.find("fn install_and_restart(").unwrap()..];
        let install = &install[..install.find("\n}\n").unwrap()];
        assert!(install.trim_end().ends_with("restart()"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// (v498) « Quand le jeu se relance tout seul, s'il n'était pas en focus, ne le fais pas
    /// passer devant » : sans la main (pas de fenêtre ici), la commande de relance porte
    /// `BACKGROUND_ENV` (le jeu relancé s'ouvre réduit), avec les arguments de celui-ci.
    #[test]
    fn a_game_relaunched_without_focus_opens_minimized() {
        assert!(!minelib_platform::window_focused());
        let cmd = relaunch_command(Path::new("minelib"), vec!["--essai".into()]);
        let envs: Vec<_> = cmd.get_envs().collect();
        assert!(envs.iter().any(|(k, v)| {
            *k == std::ffi::OsStr::new(minelib_platform::BACKGROUND_ENV) && v.is_some()
        }));
        assert_eq!(cmd.get_args().collect::<Vec<_>>(), vec!["--essai"]);
        let src = include_str!("update.rs");
        // (v503) Ce que dit la variable : `relaunch_background` (où était la fenêtre).
        assert!(src.contains("match minelib_platform::relaunch_background() {"));
        for f in [
            "fn restart() -> Result<()> {",
            "pub fn relaunch() -> Result<()> {",
        ] {
            let body = &src[src.find(f).unwrap()..];
            let body = &body[..body.find("\n}\n").unwrap()];
            assert!(body.contains("relaunch_command(&exe, args)"), "{f}");
        }
    }

    /// (v386) « Une erreur pendant la dernière mise à jour du jeu par le jeu » (Viendax, 29
    /// novembre). Le jeu ouvert (v380) tournait sur un `minelib.old` : son exécutable avait été
    /// mis de côté pendant qu'il tournait, une version plus récente (v384) posée à sa place.
    /// « Mettre à jour (v382) » (GitHub) n'a pas pu mettre de côté `minelib.exe` sur ce
    /// `minelib.old` qui ne s'effaçait pas ; et sans cette erreur, la v382 aurait remplacé la
    /// v384. Maintenant : un autre nom quand `….old` ne s'efface pas, et une version posée à la
    /// place de celle qui tourne est proposée telle quelle (relancer), jamais remplacée par une
    /// version publiée plus ancienne.
    #[test]
    fn an_update_never_stops_on_an_old_file_nor_replaces_a_newer_version() {
        let dir = std::env::temp_dir().join(format!("minelib-maj-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("minelib.exe");
        std::fs::write(&exe, b"MZ celle qui tourne").unwrap();

        // Mise de côté : `minelib.old`, ou le premier nom libre quand il ne s'efface pas (ici
        // des dossiers ; sous Windows, une version qui tourne encore sur le fichier).
        assert_eq!(aside_name(&exe), dir.join("minelib.old"));
        std::fs::write(dir.join("minelib.old"), b"x").unwrap();
        assert_eq!(aside_name(&exe), dir.join("minelib.old"), "un fichier qui s'efface");
        assert!(!dir.join("minelib.old").exists());
        std::fs::create_dir(dir.join("minelib.old")).unwrap();
        std::fs::create_dir(dir.join("minelib.old1")).unwrap();
        assert_eq!(aside_name(&exe), dir.join("minelib.old2"));
        // Au lancement suivant, tout ce qui reste est effacé.
        for n in ["minelib.old3", "minelib.old9", "minelib.new"] {
            std::fs::write(dir.join(n), b"x").unwrap();
        }
        cleanup_beside(&exe);
        for n in ["minelib.old3", "minelib.old9", "minelib.new"] {
            assert!(!dir.join(n).exists(), "{n}");
        }
        assert!(exe.exists());

        // La version du jeu installé (`version.txt`) ; pas pour une copie gardée à côté.
        std::fs::write(dir.join("version.txt"), format!("{}\n", VERSION + 2)).unwrap();
        assert_eq!(installed_version(&exe), Some(VERSION + 2));
        assert_eq!(installed_version(&dir.join("minelib_v380.exe")), None);
        // Rien tant que l'exécutable n'a pas changé depuis le lancement (pas de relance en
        // boucle sur un `version.txt` en avance) ; posé à sa place pendant qu'il tourne : sa
        // version, si elle est plus récente.
        let started = exe_stamp(&exe);
        assert_eq!(replaced_by_newer(&exe, started), None);
        assert_eq!(replaced_by_newer(&exe, None), None);
        std::fs::write(&exe, b"MZ la version posee a sa place").unwrap();
        assert_eq!(replaced_by_newer(&exe, started), Some(VERSION + 2));
        std::fs::write(dir.join("version.txt"), VERSION.to_string()).unwrap();
        assert_eq!(replaced_by_newer(&exe, started), None, "pas plus récente");

        // Que proposer.
        let rel = |v: u32| Release {
            version: v,
            url: format!("https://x/minelib_v{v}.exe"),
            size: 1,
            sha256_url: None,
        };
        let found = |m: Msg| match m {
            Msg::Found(r) => Some(r),
            _ => None,
        };
        let posed = Some(VERSION + 2);
        // Publiée, mais plus ancienne que celle posée sur le disque : relancer, rien à
        // télécharger.
        let r = found(offer(Ok(Latest::Newer(rel(VERSION + 1))), posed)).unwrap();
        assert!(r.on_disk() && r.version == VERSION + 2);
        let r = found(offer(Ok(Latest::Newer(rel(VERSION + 2))), posed)).unwrap();
        assert!(r.on_disk());
        // Plus récente que tout : téléchargée.
        let r = found(offer(Ok(Latest::Newer(rel(VERSION + 3))), posed)).unwrap();
        assert!(!r.on_disk() && r.version == VERSION + 3);
        // GitHub injoignable, à jour ou sans version publiée : celle posée sur le disque.
        for latest in [Err(anyhow!("injoignable")), Ok(Latest::UpToDate), Ok(Latest::NoRelease)] {
            assert!(found(offer(latest, posed)).is_some_and(|r| r.on_disk()));
        }
        // Rien de posé : comme avant.
        assert!(matches!(offer(Ok(Latest::UpToDate), None), Msg::UpToDate));
        assert!(matches!(offer(Ok(Latest::NoRelease), None), Msg::NoRelease));
        assert!(matches!(offer(Err(anyhow!("injoignable")), None), Msg::Failed(_)));
        assert!(found(offer(Ok(Latest::Newer(rel(VERSION + 1))), None))
            .is_some_and(|r| !r.on_disk()));

        // « Mettre à jour » sur une version posée sur le disque : redémarrer dessus, sans rien
        // télécharger.
        let mut u = Updater::new();
        u.available = Some(Release::installed(VERSION + 2));
        assert!(u.line().0.contains(&format!("version {} installée", VERSION + 2)));
        u.start();
        assert!(u.busy() && u.rx.is_none(), "rien à télécharger");
        assert!(u
            .installing
            .as_ref()
            .is_some_and(|(b, v, _)| b.is_empty() && *v == VERSION + 2));
        assert!(u.status.as_deref().is_some_and(|s| s.contains("redémarre")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_the_github_release() {
        assert_eq!(parse_tag("v63"), Some(63));
        assert_eq!(parse_tag("V70.1"), Some(70));
        let json = r#"{"tag_name":"v63","assets":[
            {"name":"minelib-relay.exe","browser_download_url":"https://x/relay.exe","size":10},
            {"name":"minelib_v63.exe","browser_download_url":"https://x/game.exe","size":2048}]}"#;
        let r = parse_release_for(json, "windows", "x86_64").unwrap();
        assert_eq!(r.version, 63);
        assert_eq!(r.url, "https://x/game.exe");
        assert_eq!(r.size, 2048);
        assert_eq!(r.sha256_url, None);
        // Avec son empreinte publiée.
        let json = r#"{"tag_name":"v64","assets":[
            {"name":"minelib_v64.exe","browser_download_url":"https://x/g.exe","size":4096},
            {"name":"minelib_v64.exe.sha256","browser_download_url":"https://x/g.sha","size":65}]}"#;
        let r = parse_release_for(json, "windows", "x86_64").unwrap();
        assert_eq!(r.sha256_url.as_deref(), Some("https://x/g.sha"));
        // (v463) Pas de jeu pour Mac dans cette Release : rien à proposer à un Mac.
        assert_eq!(parse_release_for(json, "macos", "aarch64"), None);
        let hex = "00".repeat(31) + "ff";
        assert_eq!(
            parse_sha256(&format!("{hex}  minelib.exe\n")).unwrap()[31],
            0xff
        );
        assert!(parse_sha256("pas une empreinte").is_none());
        assert!(parse_sha256(&"zz".repeat(32)).is_none());
    }

    /// (v487) Sur l'accueil, une version qui attend s'installe sans clic, une seule fois par
    /// version ; jamais pendant une partie, ni quand une partie FPS en cours la retient.
    #[test]
    fn on_the_title_screen_an_update_starts_by_itself_once() {
        let mut u = Updater {
            enabled: true,
            rx: None,
            integrity_rx: None,
            next_check: Instant::now() + Duration::from_secs(3600),
            available: None,
            status: None,
            downloading: false,
            done: Arc::new(AtomicU64::new(0)),
            check: Check::UpToDate,
            integrity: Integrity::Unknown,
            hold: None,
            installing: None,
            started: None,
            auto_tried: 0,
        };
        assert_eq!(u.auto_due(true), None, "rien n'attend");
        u.available = Some(Release::installed(VERSION + 1));
        assert_eq!(u.auto_due(false), None, "en partie : pas sans clic");
        u.hold = Some(VERSION);
        assert_eq!(
            u.auto_due(true),
            None,
            "partie FPS en cours dans cette version"
        );
        u.hold = None;
        assert_eq!(u.auto_due(true), Some(VERSION + 1));
        assert_eq!(u.auto_due(true), None, "une seule fois par version");
        u.available = Some(Release::installed(VERSION + 2));
        u.downloading = true;
        assert_eq!(u.auto_due(true), None, "déjà en route");
        u.downloading = false;
        assert_eq!(u.auto_due(true), Some(VERSION + 2));
        u.enabled = false;
        u.available = Some(Release::installed(VERSION + 3));
        assert_eq!(u.auto_due(true), None, "mises à jour coupées");
    }

    /// (v463) Une Release qui porte aussi le jeu pour Mac : chaque Mac prend celui de son
    /// processeur, avec son empreinte ; Windows garde son `.exe`.
    #[test]
    fn each_mac_takes_the_game_for_its_processor() {
        let json = r#"{"tag_name":"v460","assets":[
            {"name":"minelib-launcher.exe","browser_download_url":"https://x/l.exe","size":1},
            {"name":"Minelib-Launcher-macOS.zip","browser_download_url":"https://x/l.zip","size":1},
            {"name":"minelib_v460.exe","browser_download_url":"https://x/w.exe","size":9},
            {"name":"minelib_v460_macos-aarch64.zst","browser_download_url":"https://x/a.zst","size":3},
            {"name":"minelib_v460_macos-aarch64.sha256","browser_download_url":"https://x/a.sha","size":65},
            {"name":"minelib_v460_macos-aarch64","browser_download_url":"https://x/a","size":7},
            {"name":"minelib_v460_macos-x86_64","browser_download_url":"https://x/i","size":8},
            {"name":"minelib-relay_v460_linux-x86_64","browser_download_url":"https://x/r","size":5}]}"#;
        let mac = parse_release_for(json, "macos", "aarch64").unwrap();
        assert_eq!(
            (mac.version, mac.url.as_str(), mac.size),
            (460, "https://x/a", 7)
        );
        assert_eq!(mac.sha256_url.as_deref(), Some("https://x/a.sha"));
        let intel = parse_release_for(json, "macos", "x86_64").unwrap();
        assert_eq!(
            (intel.url.as_str(), intel.sha256_url),
            ("https://x/i", None)
        );
        let win = parse_release_for(json, "windows", "x86_64").unwrap();
        assert_eq!(win.url, "https://x/w.exe");
        // Le relais pour Linux n'est pas un jeu.
        assert_eq!(parse_release_for(json, "linux", "x86_64"), None);
        assert!(!game_asset_for(
            "minelib_v_macos-aarch64",
            "macos",
            "aarch64"
        ));
        assert!(!game_asset_for(
            "minelib_v12x_macos-aarch64",
            "macos",
            "aarch64"
        ));

        // Le fichier reçu est bien un programme pour ce système.
        let mut macho = vec![0u8; 2048];
        macho[..4].copy_from_slice(&[0xcf, 0xfa, 0xed, 0xfe]);
        let mut fat = vec![0u8; 2048];
        fat[..4].copy_from_slice(&[0xca, 0xfe, 0xba, 0xbe]);
        let mut pe = vec![0u8; 2048];
        pe[..2].copy_from_slice(b"MZ");
        assert!(looks_like_game(&macho, "macos") && looks_like_game(&fat, "macos"));
        assert!(!looks_like_game(&pe, "macos") && !looks_like_game(&macho, "windows"));
        assert!(looks_like_game(&pe, "windows"));
        assert!(!looks_like_game(&macho[..512], "macos"), "trop petit");
    }
}
