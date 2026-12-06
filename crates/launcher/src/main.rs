//! Lanceur de Minelib. Il ne contient pas le jeu : il demande à GitHub la dernière version
//! publiée (Releases de `Viendax/minelib`), la télécharge avec une barre de progression si
//! elle est plus récente que celle installée, vérifie son empreinte SHA-256 publiée, puis
//! lance le jeu et se ferme.
//!
//! (v409) Au plus vite :
//! - la version installée démarre dès l'ouverture du lanceur, pendant que GitHub répond (elle
//!   se charge fenêtre cachée) ; elle n'est arrêtée que si GitHub en annonce une plus récente
//!   avant qu'elle soit prête ;
//! - GitHub est demandé avant même que la fenêtre du lanceur s'ouvre, avec les certificats
//!   intégrés (rien à demander à Windows) et des délais bornés ;
//! - le téléchargement prend le jeu compressé (`.zst`, deux fois moins lourd) s'il est publié,
//!   et le décompresse, en calcule l'empreinte et l'écrit au fil de la réception.
//!
//! Le jeu est rangé dans `%APPDATA%\.minelib\bin` (`MINELIB_HOME` pour un autre dossier),
//! avec `version.txt`. GitHub injoignable : la version déjà installée est lancée. Les durées
//! des derniers lancements sont dans `bin\lanceur.txt`.
//!
//! (v463) Sur Mac, le lanceur est l'appli « Minelib Launcher » (`macos/`, faite par la
//! publication) ; le jeu est rangé dans `~/.minelib/bin/Minelib.app` (`prepare_game_app`),
//! celui de la puce Apple ou celui d'Intel selon le Mac (`game_asset_for`). Ce qu'il
//! télécharge n'est pas mis en quarantaine : macOS ne redemande rien à chaque mise à jour.

#![cfg_attr(windows, windows_subsystem = "windows")]

use std::io::{BufWriter, Read, Write};
use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use sha2::{Digest, Sha256};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const API: &str = "https://api.github.com/repos/Viendax/minelib/releases/latest";
const PAGE: &str = "https://github.com/Viendax/minelib/releases";

/// (v409) La réponse de GitHub est attendue au plus ce temps. Au-delà : la version installée
/// (déjà en train de se charger), ou « GitHub injoignable » s'il n'y en a pas.
const API_WAIT: Duration = Duration::from_secs(10);
/// Trouver l'adresse d'un serveur, s'y connecter (ses adresses se partagent ce temps) : sans
/// limite, une adresse IPv6 qui ne répond pas faisait attendre une vingtaine de secondes.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// Téléchargement : au plus ce temps sans rien recevoir.
const STALL: Duration = Duration::from_secs(20);
/// Taille maximale d'un jeu reçu.
const MAX_GAME: u64 = 1 << 30;
/// Morceaux du téléchargement passés du fil qui reçoit à celui qui écrit, et combien
/// peuvent attendre (8 Mo au plus).
const CHUNK: usize = 128 * 1024;
const CHUNKS_WAITING: usize = 64;
/// Lancements gardés dans `lanceur.txt`.
const KEEP_RUNS: usize = 20;

/// (v407) Le logo, fond transparent (`assets/logo/minelib_lanceur.png`, 512 × 512).
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo/minelib_lanceur.png");
/// Couleurs du logo, cyan à gauche et magenta à droite : nom du jeu, barre de progression.
const CYAN: u32 = 0x46e1ff;
const MAGENTA: u32 = 0xeb46ff;

/// Une version publiée : numéro, exécutable du jeu, sa taille et son empreinte.
#[derive(Clone, Debug, PartialEq)]
struct Release {
    version: u32,
    url: String,
    size: u64,
    sha256_url: Option<String>,
    /// (v409) Le même exécutable compressé en zstd (`<exe>.zst`) : adresse et taille.
    /// L'empreinte publiée est celle de l'exécutable, vérifiée après décompression.
    packed: Option<(String, u64)>,
}

// ---------------------------------------------------------------------------------------
// HTTPS
// ---------------------------------------------------------------------------------------

/// (v409) Un certificat a été refusé avec les racines intégrées : celles du système servent
/// pour tout le reste du lancement.
static SYSTEM_ROOTS: AtomicBool = AtomicBool::new(false);

/// Clients HTTPS, faits une fois : leurs connexions resservent d'une demande à l'autre.
///
/// D'abord les certificats racines intégrés au lanceur (ceux de Mozilla) : rien à demander à
/// Windows, et pas de vérification de révocation par le réseau (celle de Windows peut attendre
/// jusqu'à 10 s quand elle n'aboutit pas). Puis, si un certificat est refusé, ceux du système
/// (`system`), pour passer aussi derrière un antivirus ou un réseau d'entreprise qui inspecte
/// les connexions avec sa propre racine (sinon « certificat inconnu » et le téléchargement
/// échoue).
fn agent(system: bool) -> &'static ureq::Agent {
    static BUILT_IN: OnceLock<ureq::Agent> = OnceLock::new();
    static SYSTEM: OnceLock<ureq::Agent> = OnceLock::new();
    let cell = if system { &SYSTEM } else { &BUILT_IN };
    cell.get_or_init(|| {
        use ureq::tls::{RootCerts, TlsConfig};
        let roots = if system {
            RootCerts::PlatformVerifier
        } else {
            RootCerts::WebPki
        };
        ureq::Agent::config_builder()
            .tls_config(TlsConfig::builder().root_certs(roots).build())
            .timeout_resolve(Some(CONNECT_WAIT))
            .timeout_connect(Some(CONNECT_WAIT))
            .timeout_per_read(Some(STALL))
            .build()
            .into()
    })
}

/// Le refus vient-il du certificat (ou de la négociation chiffrée) ?
fn refused_certificate(e: &ureq::Error) -> bool {
    match e {
        ureq::Error::Rustls(_) | ureq::Error::Tls(_) => true,
        ureq::Error::Io(io) => {
            let s = io.to_string().to_lowercase();
            s.contains("certificate") || s.contains("tls") || s.contains("handshake")
        }
        _ => false,
    }
}

/// Une demande GET (`json` : à l'API de GitHub ; `wait` : délai pour toute la réponse).
fn call(
    url: &str,
    json: bool,
    wait: Option<Duration>,
) -> std::result::Result<ureq::http::Response<ureq::Body>, ureq::Error> {
    loop {
        let system = SYSTEM_ROOTS.load(Ordering::Relaxed);
        let mut req = agent(system)
            .get(url)
            .header("User-Agent", "minelib-launcher");
        if json {
            req = req.header("Accept", "application/vnd.github+json");
        }
        let res = match wait {
            Some(w) => req.config().timeout_global(Some(w)).build().call(),
            None => req.call(),
        };
        match res {
            Err(e) if !system && refused_certificate(&e) => {
                SYSTEM_ROOTS.store(true, Ordering::Relaxed);
            }
            r => return r,
        }
    }
}

fn get_text(url: &str) -> std::result::Result<String, ureq::Error> {
    call(url, false, Some(API_WAIT))?.body_mut().read_to_string()
}

fn parse_tag(tag: &str) -> Option<u32> {
    let t = tag.trim().trim_start_matches(['v', 'V']);
    t.split(['.', '-']).next()?.parse().ok()
}

/// (v463) Le jeu publié pour le système `os` et le processeur `arch` (les noms de
/// `std::env::consts`), d'après le nom d'une pièce jointe (en minuscules) :
/// `minelib_vNN.exe` sous Windows (ni le relais, ni ce lanceur), `minelib_vNN_<os>-<arch>`
/// ailleurs (`minelib_v460_macos-aarch64`). Ses `.sha256` et `.zst` n'en sont pas. (Même
/// règle que `update::game_asset_for` du jeu.)
fn game_asset_for(name: &str, os: &str, arch: &str) -> bool {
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

/// L'exécutable du jeu dans une Release (ni le relais, ni ce lanceur) et son empreinte.
fn parse_release(json: &str) -> Option<Release> {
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
    let game = assets
        .iter()
        .find(|a| game_asset_for(&name_of(a), os, arch))?;
    let exe = name_of(game);
    let size_of = |a: &serde_json::Value| a.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
    let asset = |name: String| {
        let a = assets.iter().find(|a| name_of(a) == name)?;
        Some((a.get("browser_download_url")?.as_str()?.to_string(), size_of(a)))
    };
    Some(Release {
        version,
        url: game.get("browser_download_url")?.as_str()?.to_string(),
        size: size_of(game),
        sha256_url: asset(format!("{exe}.sha256")).map(|(u, _)| u),
        packed: asset(format!("{exe}.zst")),
    })
}

fn parse_sha256(text: &str) -> Option<[u8; 32]> {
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

/// Ce que dit GitHub.
enum Latest {
    Found(Release),
    /// Aucune version publiée.
    None,
}

/// Que faire, selon la version installée et la réponse de GitHub.
#[derive(Debug, PartialEq)]
enum Plan {
    Download(Release),
    Launch,
    Fail(String),
}

fn plan(installed: Option<u32>, latest: std::result::Result<Latest, String>) -> Plan {
    match (installed, latest) {
        (Some(v), Ok(Latest::Found(r))) if r.version <= v => Plan::Launch,
        (_, Ok(Latest::Found(r))) => Plan::Download(r),
        (Some(_), _) => Plan::Launch,
        (None, Ok(Latest::None)) => {
            Plan::Fail("Aucune version du jeu n'est encore publiée sur GitHub.".into())
        }
        (None, Err(e)) => Plan::Fail(format!("GitHub injoignable : {e}")),
    }
}

fn fetch_latest(api: &str) -> std::result::Result<Latest, String> {
    match call(api, true, Some(API_WAIT)).and_then(|mut r| r.body_mut().read_to_string()) {
        Ok(text) => parse_release(&text)
            .map(Latest::Found)
            .ok_or_else(|| "réponse de GitHub illisible".to_string()),
        Err(ureq::Error::StatusCode(404)) => Ok(Latest::None),
        Err(ureq::Error::StatusCode(403)) => {
            Err("trop de demandes, réessaie dans un moment".into())
        }
        Err(e) => Err(e.to_string()),
    }
}

// ---------------------------------------------------------------------------------------
// Le jeu installé
// ---------------------------------------------------------------------------------------

/// Dossier du jeu installé.
fn bin_dir() -> PathBuf {
    let home = std::env::var_os("MINELIB_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join(".minelib")))
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".minelib")))
        .unwrap_or_else(|| PathBuf::from(".minelib"));
    home.join("bin")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Version d'une partie FPS en ligne en cours (fichier du jeu `partie_en_cours.txt`, à
/// côté du dossier `bin`), si elle date de moins de 3 heures.
fn match_lock(bin: &Path) -> Option<u32> {
    let text = std::fs::read_to_string(bin.parent()?.join("partie_en_cours.txt")).ok()?;
    let get = |k: &str| {
        text.lines()
            .find_map(|l| l.strip_prefix(k)?.strip_prefix('='))
            .and_then(|v| v.trim().parse::<u64>().ok())
    };
    let (v, t) = (get("version")?, get("debut")?);
    (now_secs().saturating_sub(t) < 3 * 3600).then_some(v as u32)
}

fn game_path(dir: &Path) -> PathBuf {
    // (v463) Sur Mac, le jeu est dans une appli à lui (`Minelib.app`, faite par
    // `prepare_game_app`) : son nom et son icône dans le Dock, et la phrase qui demande le micro.
    if cfg!(target_os = "macos") {
        return dir
            .join(GAME_APP)
            .join("Contents")
            .join("MacOS")
            .join("minelib");
    }
    dir.join(if cfg!(windows) {
        "minelib.exe"
    } else {
        "minelib"
    })
}

/// (v463) `version.txt`, à côté du jeu (`bin` sous Windows et Linux, dans l'appli sur Mac) :
/// là où le jeu l'écrit lui-même après une mise à jour.
fn version_path(dir: &Path) -> PathBuf {
    game_path(dir).with_file_name("version.txt")
}

fn installed(dir: &Path) -> Option<u32> {
    if !game_path(dir).exists() {
        return None;
    }
    std::fs::read_to_string(version_path(dir))
        .ok()?
        .trim()
        .parse()
        .ok()
}

/// (v463) Nom de l'appli du jeu sur Mac, dans `bin`.
const GAME_APP: &str = "Minelib.app";

/// (v463) Mac : l'icône des applis (`assets/logo/minelib.icns`, faite par `icone.py`).
#[cfg(target_os = "macos")]
const GAME_ICNS: &[u8] = include_bytes!("../../../assets/logo/minelib.icns");

/// (v463) Mac : la fiche de l'appli du jeu (`Info.plist`), pour la version `v`. Le micro (chat
/// vocal) est demandé avec cette phrase ; « jeux d'action » allume le mode Jeu du Mac en plein
/// écran.
fn game_info_plist(v: u32) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>CFBundleDevelopmentRegion</key>
	<string>fr</string>
	<key>CFBundleDisplayName</key>
	<string>Minelib</string>
	<key>CFBundleExecutable</key>
	<string>minelib</string>
	<key>CFBundleIconFile</key>
	<string>minelib</string>
	<key>CFBundleIdentifier</key>
	<string>io.github.viendax.minelib</string>
	<key>CFBundleInfoDictionaryVersion</key>
	<string>6.0</string>
	<key>CFBundleName</key>
	<string>Minelib</string>
	<key>CFBundlePackageType</key>
	<string>APPL</string>
	<key>CFBundleShortVersionString</key>
	<string>{v}</string>
	<key>CFBundleVersion</key>
	<string>{v}</string>
	<key>LSApplicationCategoryType</key>
	<string>public.app-category.action-games</string>
	<key>LSMinimumSystemVersion</key>
	<string>11.0</string>
	<key>NSHighResolutionCapable</key>
	<true/>
	<key>NSMicrophoneUsageDescription</key>
	<string>Minelib utilise le micro pour parler aux autres joueurs pendant la partie.</string>
	<key>NSSupportsAutomaticGraphicsSwitching</key>
	<true/>
</dict>
</plist>
"#
    )
}

/// (v463) Mac : l'appli du jeu autour de son exécutable (`bin/Minelib.app` : fiche et icône),
/// refaite à chaque installation et à chaque lancement (le lanceur peut en avoir une plus
/// récente). Rien ailleurs.
fn prepare_game_app(dir: &Path, v: u32) -> Result<()> {
    if !cfg!(target_os = "macos") {
        return Ok(());
    }
    let contents = dir.join(GAME_APP).join("Contents");
    std::fs::create_dir_all(contents.join("MacOS")).context("appli du jeu")?;
    write_if_changed(&contents.join("Info.plist"), game_info_plist(v).as_bytes())?;
    #[cfg(target_os = "macos")]
    {
        std::fs::create_dir_all(contents.join("Resources")).context("appli du jeu")?;
        write_if_changed(&contents.join("Resources").join("minelib.icns"), GAME_ICNS)?;
    }
    Ok(())
}

/// Écrit `bytes` dans `path` s'il ne les contient pas déjà.
fn write_if_changed(path: &Path, bytes: &[u8]) -> Result<()> {
    if std::fs::read(path).is_ok_and(|b| b == bytes) {
        return Ok(());
    }
    std::fs::write(path, bytes).with_context(|| format!("écriture de {}", path.display()))
}

/// Fichier que le jeu écrit quand sa fenêtre apparaît, entièrement chargée. (v409) Il y
/// met aussi ses propres durées (rendu prêt, compte connecté, fenêtre montrée).
fn ready_path(dir: &Path) -> PathBuf {
    dir.join("pret")
}

// ---------------------------------------------------------------------------------------
// Téléchargement
// ---------------------------------------------------------------------------------------

/// Morceaux reçus par le fil qui télécharge, lus comme un flux.
struct Chunks {
    rx: Receiver<std::io::Result<Vec<u8>>>,
    cur: Vec<u8>,
    pos: usize,
    end: bool,
}

impl Chunks {
    /// Reçoit `body` sur un fil à part : la réception continue pendant qu'on décompresse,
    /// calcule l'empreinte et écrit. `got` : octets reçus.
    fn spawn(body: ureq::Body, got: Arc<AtomicU64>) -> Self {
        let (tx, rx) = sync_channel(CHUNKS_WAITING);
        std::thread::spawn(move || {
            let mut reader = body.into_with_config().limit(MAX_GAME).reader();
            loop {
                let mut buf = vec![0u8; CHUNK];
                let mut n = 0;
                let err = loop {
                    match reader.read(&mut buf[n..]) {
                        Ok(0) => break None,
                        Ok(k) => {
                            n += k;
                            got.fetch_add(k as u64, Ordering::Relaxed);
                            if n == buf.len() {
                                break None;
                            }
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(e) => break Some(e),
                    }
                };
                let last = n < buf.len();
                if n > 0 {
                    buf.truncate(n);
                    if tx.send(Ok(buf)).is_err() {
                        return;
                    }
                }
                if let Some(e) = err {
                    let _ = tx.send(Err(e));
                    return;
                }
                if last {
                    return;
                }
            }
        });
        Self::from(rx)
    }

    fn from(rx: Receiver<std::io::Result<Vec<u8>>>) -> Self {
        Self {
            rx,
            cur: Vec::new(),
            pos: 0,
            end: false,
        }
    }

    /// Passe au morceau suivant (`false` : tout est arrivé).
    fn next(&mut self) -> std::io::Result<bool> {
        if self.end {
            return Ok(false);
        }
        match self.rx.recv() {
            Ok(Ok(v)) => {
                self.cur = v;
                self.pos = 0;
                Ok(true)
            }
            Ok(Err(e)) => Err(e),
            Err(_) => {
                self.end = true;
                Ok(false)
            }
        }
    }

    /// Plus rien à lire ? (attend le morceau suivant s'il le faut)
    fn at_end(&mut self) -> std::io::Result<bool> {
        while self.pos >= self.cur.len() {
            if !self.next()? {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

impl Read for Chunks {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if out.is_empty() || self.at_end()? {
            return Ok(0);
        }
        let n = out.len().min(self.cur.len() - self.pos);
        out[..n].copy_from_slice(&self.cur[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

/// Où va le jeu reçu : le fichier, son empreinte et sa taille, faits au fil de l'eau.
struct Sink {
    file: BufWriter<std::fs::File>,
    hash: Sha256,
    len: u64,
    head: Vec<u8>,
}

impl Sink {
    fn create(path: &Path) -> Result<Self> {
        let file = std::fs::File::create(path).context("écriture du jeu")?;
        Ok(Self {
            file: BufWriter::with_capacity(1 << 20, file),
            hash: Sha256::new(),
            len: 0,
            head: Vec::new(),
        })
    }

    fn put(&mut self, b: &[u8]) -> Result<()> {
        if self.head.len() < 2 {
            let k = (2 - self.head.len()).min(b.len());
            self.head.extend_from_slice(&b[..k]);
        }
        self.hash.update(b);
        self.file.write_all(b).context("écriture du jeu")?;
        self.len += b.len() as u64;
        if self.len > MAX_GAME {
            bail!("fichier reçu invalide (trop gros)");
        }
        Ok(())
    }

    /// Fini : taille attendue (`size`, 0 si inconnue) et en-tête vérifiés, empreinte rendue.
    fn finish(mut self, size: u64) -> Result<[u8; 32]> {
        self.file.flush().context("écriture du jeu")?;
        // Un exécutable de Windows commence par « MZ ».
        let header_ok = !cfg!(windows) || self.head == b"MZ";
        if self.len < 1024 || !header_ok || (size > 0 && self.len != size) {
            bail!("fichier reçu invalide");
        }
        Ok(self.hash.finalize().into())
    }
}

/// Copie `src` dans `sink` ; `tick` après chaque morceau (progression, annulation).
fn pump(src: &mut impl Read, sink: &mut Sink, tick: &dyn Fn() -> Result<()>) -> Result<()> {
    let mut buf = vec![0u8; 256 * 1024];
    loop {
        let n = match src.read(&mut buf) {
            Ok(n) => n,
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(anyhow!("réception du jeu : {e}")),
        };
        if n == 0 {
            return Ok(());
        }
        sink.put(&buf[..n])?;
        tick()?;
    }
}

/// Reçoit `url` dans `out` (`packed` : compressé en zstd) : décompression, empreinte et
/// écriture pendant que la suite arrive. Rend l'empreinte SHA-256 du jeu.
fn receive(
    url: &str,
    net_size: u64,
    packed: bool,
    r: &Release,
    out: &Path,
    state: &Shared,
) -> Result<[u8; 32]> {
    let resp = call(url, false, None).map_err(|e| anyhow!("téléchargement : {e}"))?;
    let total = if net_size > 0 {
        net_size
    } else {
        resp.headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok()?.parse().ok())
            .unwrap_or(0)
    };
    let got = Arc::new(AtomicU64::new(0));
    let mut src = Chunks::spawn(resp.into_body(), got.clone());
    let mut sink = Sink::create(out)?;
    let tick = || -> Result<()> {
        let mut st = state.lock().unwrap();
        if st.cancelled {
            bail!("lancement annulé");
        }
        st.phase = Phase::Downloading {
            version: r.version,
            done: got.load(Ordering::Relaxed),
            total,
        };
        Ok(())
    };
    if packed {
        // Une ou plusieurs trames zstd à la suite.
        while !src.at_end().map_err(|e| anyhow!("téléchargement : {e}"))? {
            let mut dec = ruzstd::decoding::StreamingDecoder::new(&mut src)
                .map_err(|e| anyhow!("jeu compressé illisible : {e}"))?;
            pump(&mut dec, &mut sink, &tick)?;
        }
    } else {
        pump(&mut src, &mut sink, &tick)?;
    }
    sink.finish(r.size)
}

/// `….old` (0), `….old1`, `….old2`… : les noms que le jeu efface à son démarrage.
fn aside_name(exe: &Path) -> PathBuf {
    for i in 0..10 {
        let p = if i == 0 {
            exe.with_extension("old")
        } else {
            exe.with_extension(format!("old{i}"))
        };
        let _ = std::fs::remove_file(&p);
        if std::fs::symlink_metadata(&p).is_err() {
            return p;
        }
    }
    exe.with_extension(format!("old{}", now_secs()))
}

/// Met `new` à la place du jeu. L'ancien est d'abord mis de côté (un exécutable encore
/// ouvert, par le jeu qu'on vient d'arrêter ou par l'antivirus, se renomme mais ne s'efface
/// pas), puis effacé s'il le peut ; sinon le jeu l'efface à son prochain démarrage.
fn put_in_place(dir: &Path, new: &Path) -> Result<()> {
    let exe = game_path(dir);
    let aside = if exe.exists() {
        let p = aside_name(&exe);
        match std::fs::rename(&exe, &p) {
            Ok(()) => Some(p),
            Err(_) => {
                std::fs::remove_file(&exe).context("mise de côté de l'ancienne version")?;
                None
            }
        }
    } else {
        None
    };
    if let Err(e) = std::fs::rename(new, &exe) {
        if let Some(p) = &aside {
            let _ = std::fs::rename(p, &exe);
        }
        return Err(e).context("mise en place du jeu");
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755));
    }
    if let Some(p) = aside {
        let _ = std::fs::remove_file(p);
    }
    Ok(())
}

/// Télécharge la version `r` et la met en place (l'ancienne reste jusqu'au dernier moment :
/// un téléchargement raté ne casse rien). Le jeu compressé d'abord s'il est publié, sinon (ou
/// s'il échoue) l'exécutable ; l'empreinte publiée est demandée en même temps.
fn install(dir: &Path, r: &Release, state: &Shared, tl: &mut Timeline) -> Result<()> {
    let sha = r
        .sha256_url
        .clone()
        .map(|u| std::thread::spawn(move || get_text(&u)));
    std::fs::create_dir_all(dir).context("dossier du jeu")?;
    // (v463) Sur Mac, le jeu va dans son appli : elle est faite avant d'y écrire.
    prepare_game_app(dir, r.version)?;
    let new = game_path(dir).with_extension("new");
    let mut got = Err(anyhow!("rien à télécharger"));
    if let Some((url, size)) = &r.packed {
        got = receive(url, *size, true, r, &new, state);
        match &got {
            Ok(_) => tl.note(format!("jeu compressé reçu ({})", mo(*size))),
            Err(_) if cancelled(state) => {}
            Err(e) => tl.note(format!("jeu compressé : {e:#} ; on prend l'exécutable")),
        }
    }
    if got.is_err() && !cancelled(state) {
        got = receive(&r.url, r.size, false, r, &new, state);
        if got.is_ok() {
            tl.note(format!("exécutable reçu ({})", mo(r.size)));
        }
    }
    let got = match got {
        Ok(h) => h,
        Err(e) => {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
    };
    if let Some(job) = sha {
        let text = job
            .join()
            .map_err(|_| anyhow!("empreinte : erreur"))?
            .map_err(|e| anyhow!("empreinte : {e}"))?;
        let want = parse_sha256(&text).ok_or_else(|| anyhow!("empreinte publiée illisible"))?;
        if got != want {
            let _ = std::fs::remove_file(&new);
            bail!("l'empreinte ne correspond pas à celle publiée : fichier refusé");
        }
    }
    put_in_place(dir, &new)?;
    std::fs::write(version_path(dir), r.version.to_string()).context("version.txt")?;
    Ok(())
}

fn mo(b: u64) -> String {
    format!("{:.1} Mo", b as f64 / 1_048_576.0).replace('.', ",")
}

// ---------------------------------------------------------------------------------------
// Le travail du lanceur
// ---------------------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Phase {
    Checking,
    Downloading { version: u32, done: u64, total: u64 },
    Launching,
    Failed(String),
}

type Shared = Arc<Mutex<State>>;
/// Prévient la fenêtre que le travail est fini.
type Notify = Arc<dyn Fn() + Send + Sync>;

struct State {
    phase: Phase,
    done: bool,
    /// Le lanceur a été fermé : on n'installe ni ne lance plus rien.
    cancelled: bool,
    /// Jeu lancé, pas encore chargé (arrêté si le lanceur est fermé).
    child: Option<std::process::Child>,
}

fn new_state() -> Shared {
    Arc::new(Mutex::new(State {
        phase: Phase::Checking,
        done: false,
        cancelled: false,
        child: None,
    }))
}

fn cancelled(state: &Shared) -> bool {
    state.lock().unwrap().cancelled
}

fn set_phase(state: &Shared, phase: Phase) {
    state.lock().unwrap().phase = phase;
}

/// Où travaille le lanceur.
#[derive(Clone)]
struct Setup {
    /// Dossier du jeu.
    bin: PathBuf,
    /// Adresse de la dernière version publiée (essais : `MINELIB_RELEASES_API`).
    api: String,
    /// Début de ce lancement (durées de `lanceur.txt`).
    t0: Instant,
}

/// Ce qui s'est passé pendant un lancement, avec l'heure : `bin\lanceur.txt`.
struct Timeline {
    t0: Instant,
    when: u64,
    lines: Vec<String>,
}

fn secs(s: f32) -> String {
    format!("{s:.2}").replace('.', ",")
}

/// Date et heure (UTC) de `secs` secondes après 1970.
fn utc(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    // Jours → date (méthode de H. Hinnant, calendrier grégorien).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!(
        "{d:02}/{m:02}/{y} {:02}:{:02}:{:02} UTC",
        rem / 3600,
        rem % 3600 / 60,
        rem % 60
    )
}

impl Timeline {
    fn new(t0: Instant) -> Self {
        Self {
            t0,
            when: now_secs(),
            lines: Vec::new(),
        }
    }

    fn at(&self) -> f32 {
        self.t0.elapsed().as_secs_f32()
    }

    fn note(&mut self, what: impl AsRef<str>) {
        let line = format!("{:>7} s  {}", secs(self.at()), what.as_ref());
        self.lines.push(line);
    }

    /// Ce que le jeu a écrit dans `pret` en apparaissant (ses durées, depuis son démarrage
    /// à `started` s du lanceur).
    fn game(&mut self, text: &str, started: f32) {
        let mut said = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && *l != "ok")
            .peekable();
        if said.peek().is_some() {
            let head = format!(
                "           le jeu, compté depuis son démarrage (à {} s) :",
                secs(started)
            );
            let lines: Vec<String> = said.map(|l| format!("             {l}")).collect();
            self.lines.push(head);
            self.lines.extend(lines);
        }
    }

    fn text(&self) -> String {
        format!("{}\n{}", utc(self.when), self.lines.join("\n"))
    }

    /// Ajouté en tête de `lanceur.txt` (les `KEEP_RUNS` derniers lancements y restent).
    fn save(&self, dir: &Path) {
        const HEAD: &str = "Durées des derniers lancements (le plus récent en haut), comptées depuis l'ouverture du lanceur.";
        let path = dir.join("lanceur.txt");
        let old = std::fs::read_to_string(&path).unwrap_or_default();
        let new = self.text();
        let mut runs: Vec<&str> = old
            .split("\n\n")
            .map(str::trim)
            .filter(|r| !r.is_empty() && !r.starts_with(HEAD))
            .collect();
        runs.insert(0, &new);
        runs.truncate(KEEP_RUNS);
        let _ = std::fs::create_dir_all(dir);
        let _ = std::fs::write(&path, format!("{HEAD}\n\n{}\n", runs.join("\n\n")));
    }
}

/// Démarre le jeu installé (qui sait alors qu'il est tenu à jour par le lanceur) : sa fenêtre
/// reste cachée jusqu'à ce qu'il soit chargé. Gardé dans `state.child` : fermer le lanceur
/// d'ici là l'arrête.
fn start_game(dir: &Path, state: &Shared) -> Result<()> {
    let ready = ready_path(dir);
    let _ = std::fs::remove_file(&ready);
    if cancelled(state) {
        bail!("lancement annulé");
    }
    // (v463) Mac : la fiche et l'icône de l'appli du jeu, à jour (une erreur n'empêche pas de
    // jouer : l'appli d'avant reste).
    if let Some(v) = installed(dir) {
        let _ = prepare_game_app(dir, v);
    }
    let child = std::process::Command::new(game_path(dir))
        .current_dir(dir)
        .env("MINELIB_LAUNCHER", "1")
        .env("MINELIB_READY_FILE", &ready)
        .spawn()
        .context("lancement du jeu")?;
    state.lock().unwrap().child = Some(child);
    Ok(())
}

/// Où en est le jeu démarré.
#[derive(Debug, PartialEq)]
enum Game {
    Loading,
    /// Chargé et affiché ; ce qu'il a écrit dans `pret`.
    Ready(String),
    /// Fermé pendant son chargement.
    Exited(String),
    Cancelled,
}

fn poll_game(dir: &Path, state: &Shared) -> Game {
    let ready = ready_path(dir);
    let mut st = state.lock().unwrap();
    if st.cancelled {
        if let Some(mut c) = st.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        return Game::Cancelled;
    }
    if ready.exists() {
        let text = std::fs::read_to_string(&ready).unwrap_or_default();
        let _ = std::fs::remove_file(&ready);
        // Le jeu est à lui : on ne l'arrête plus.
        st.child = None;
        return Game::Ready(text);
    }
    match st.child.as_mut().map(|c| c.try_wait()) {
        Some(Ok(Some(status))) => {
            st.child = None;
            Game::Exited(status.to_string())
        }
        Some(Ok(None)) => Game::Loading,
        Some(Err(e)) => {
            st.child = None;
            Game::Exited(e.to_string())
        }
        None => Game::Exited("arrêté".into()),
    }
}

/// Arrête le jeu démarré (pas encore chargé).
fn stop_game(state: &Shared) {
    if let Some(mut c) = state.lock().unwrap().child.take() {
        let _ = c.kill();
        let _ = c.wait();
    }
}

/// Attend que le jeu démarré soit chargé.
fn wait_ready(dir: &Path, state: &Shared, tl: &mut Timeline, started: f32) -> std::result::Result<(), String> {
    let start = Instant::now();
    loop {
        match poll_game(dir, state) {
            Game::Ready(text) => {
                tl.note("jeu prêt : sa fenêtre est affichée");
                tl.game(&text, started);
                return Ok(());
            }
            Game::Exited(s) => {
                tl.note(format!("le jeu s'est fermé pendant son chargement ({s})"));
                return Err(format!(
                    "le jeu s'est fermé pendant son chargement ({s}) : voir minelib.log"
                ));
            }
            Game::Cancelled => return Err("lancement annulé".into()),
            Game::Loading => {}
        }
        // Très long : le jeu se montrera de lui-même, on n'attend plus.
        if start.elapsed().as_secs() > 120 {
            state.lock().unwrap().child = None;
            tl.note("jeu toujours pas prêt après 2 minutes : le lanceur se ferme");
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

/// Le travail du lanceur (fil à part). `Ok` : le jeu est chargé, le lanceur peut se fermer.
///
/// La version installée démarre tout de suite, pendant que GitHub répond. GitHub annonce une
/// version plus récente avant qu'elle soit prête : elle est arrêtée, la nouvelle est
/// téléchargée puis lancée. Elle est prête avant la réponse : on la garde (le jeu propose
/// lui-même la mise à jour, il vérifie aussi). Partie FPS en ligne commencée avec la version
/// installée : on la garde jusqu'à la fin de la partie (une partie se finit dans la version où
/// elle a commencé), sans demander à GitHub.
fn run(setup: &Setup, state: &Shared, tl: &mut Timeline) -> std::result::Result<(), String> {
    let dir = &setup.bin;
    let have = installed(dir);
    let held = have.is_some() && match_lock(dir) == have;
    let (tx, verdict) = channel();
    if held {
        tl.note("partie FPS en ligne en cours : cette version est gardée");
        let _ = tx.send(Err("partie en cours".to_string()));
    } else {
        let api = setup.api.clone();
        std::thread::spawn(move || {
            let _ = tx.send(fetch_latest(&api));
        });
    }
    let mut running = false;
    let mut started = 0.0;
    let mut exited = None;
    match have {
        Some(v) => match start_game(dir, state) {
            Ok(()) => {
                running = true;
                started = tl.at();
                set_phase(state, Phase::Launching);
                tl.note(format!("version {v} installée : démarrée sans attendre GitHub"));
            }
            Err(e) => {
                tl.note(format!("version {v} installée : {e:#}"));
                exited = Some(format!("{e:#}"));
            }
        },
        None => tl.note("aucune version installée"),
    }
    // La réponse de GitHub, ou le jeu prêt avant.
    let latest = loop {
        if running {
            match poll_game(dir, state) {
                Game::Ready(text) => {
                    tl.note("jeu prêt avant la réponse de GitHub : il est gardé");
                    tl.game(&text, started);
                    return Ok(());
                }
                Game::Exited(s) => {
                    running = false;
                    tl.note(format!("le jeu s'est fermé pendant son chargement ({s})"));
                    exited = Some(s);
                }
                Game::Cancelled => return Err("lancement annulé".into()),
                Game::Loading => {}
            }
        } else if cancelled(state) {
            return Err("lancement annulé".into());
        }
        match verdict.recv_timeout(Duration::from_millis(25)) {
            Ok(l) => break l,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break Err("pas de réponse".to_string()),
        }
    };
    match &latest {
        Ok(Latest::Found(r)) => tl.note(format!("GitHub : dernière version {}", r.version)),
        Ok(Latest::None) => tl.note("GitHub : aucune version publiée"),
        Err(e) if held => {
            let _ = e;
        }
        Err(e) => tl.note(format!("GitHub : {e}")),
    }
    match plan(have, latest) {
        Plan::Launch if running => wait_ready(dir, state, tl, started),
        // Fermé tout seul, et rien de plus récent : on le dit.
        Plan::Launch => Err(format!(
            "le jeu s'est fermé pendant son chargement ({}) : voir minelib.log",
            exited.unwrap_or_default()
        )),
        Plan::Download(r) => {
            if running {
                stop_game(state);
                tl.note("version installée arrêtée : une plus récente est publiée");
            }
            let total = r.packed.as_ref().map_or(r.size, |p| p.1);
            set_phase(
                state,
                Phase::Downloading {
                    version: r.version,
                    done: 0,
                    total,
                },
            );
            match install(dir, &r, state, tl) {
                Ok(()) => tl.note(format!("version {} installée", r.version)),
                Err(_) if cancelled(state) => return Err("lancement annulé".into()),
                // Raté mais une version est déjà là : on joue avec.
                Err(e) if have.is_some() => {
                    tl.note(format!("mise à jour ratée ({e:#}) : version installée lancée"))
                }
                Err(e) => return Err(format!("{e:#}")),
            }
            set_phase(state, Phase::Launching);
            start_game(dir, state).map_err(|e| format!("{e:#}"))?;
            let started = tl.at();
            tl.note("jeu démarré");
            wait_ready(dir, state, tl, started)
        }
        Plan::Fail(e) => Err(e),
    }
}

fn work(setup: Setup, state: Shared, notify: Notify) {
    let mut tl = Timeline::new(setup.t0);
    let result = run(&setup, &state, &mut tl);
    {
        let mut st = state.lock().unwrap();
        match result {
            Ok(()) => {
                st.done = true;
                st.phase = Phase::Launching;
            }
            Err(e) => {
                tl.note(format!("échec : {e}"));
                st.phase = Phase::Failed(e);
            }
        }
    }
    tl.save(&setup.bin);
    notify();
}

fn start_work(setup: Setup, state: Shared, notify: Notify) {
    std::thread::spawn(move || work(setup, state, notify));
}

// ---------------------------------------------------------------------------------------
// La fenêtre
// ---------------------------------------------------------------------------------------

struct App {
    setup: Setup,
    state: Shared,
    notify: Notify,
    window: Option<Arc<Window>>,
    surface: Option<softbuffer::Surface<Arc<Window>, Arc<Window>>>,
    started: Instant,
    /// Le logo tel qu'il est dans l'exécutable (lu sur un fil à part pendant que la fenêtre
    /// se crée), et ramené à la taille de la fenêtre.
    logo_job: Option<std::thread::JoinHandle<Option<Rgba>>>,
    logo: Option<Rgba>,
    logo_at: Option<Rgba>,
}

impl App {
    fn draw(&mut self) {
        let (Some(window), Some(surface)) = (&self.window, &mut self.surface) else {
            return;
        };
        let size = window.inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else {
            return;
        };
        if surface.resize(w, h).is_err() {
            return;
        }
        // Le logo à la taille de la fenêtre (refait seulement si elle change).
        let side = (size.height as usize / 2).min(size.width as usize * 2 / 3);
        if self.logo_at.as_ref().map(|l| l.w) != Some(side) {
            self.logo_at = self.logo.as_ref().map(|l| resize(l, side.max(1)));
        }
        let Ok(mut buf) = surface.buffer_mut() else {
            return;
        };
        let mut c = Canvas {
            px: &mut buf,
            w: size.width as usize,
            h: size.height as usize,
        };
        let scale = (size.height as usize / 100).max(1);
        c.fill(0, 0, c.w, c.h, 0x1d1e22);
        // Damier discret, comme le fond du jeu.
        let tile = 8 * scale;
        for ty in 0..c.h / tile + 1 {
            for tx in 0..c.w / tile + 1 {
                if (tx + ty) % 2 == 0 {
                    c.fill(tx * tile, ty * tile, tile, tile, 0x212227);
                }
            }
        }
        let cx = c.w / 2;
        // (v407) Le logo en haut, puis le nom du jeu aux couleurs du logo, l'étape en cours
        // et la barre de progression.
        if let Some(l) = &self.logo_at {
            c.blit(l, cx.saturating_sub(l.w / 2), c.h * 2 / 100);
        }
        let name = "MINELIB";
        let last = (name.chars().count() - 1) as f32;
        c.text_center_by(name, cx, c.h * 55 / 100, scale, &|i| {
            mix(CYAN, MAGENTA, i as f32 / last)
        });
        let phase = self.state.lock().unwrap().phase.clone();
        let (title, frac): (String, Option<f32>) = match &phase {
            Phase::Checking => ("Recherche de la dernière version…".into(), None),
            Phase::Downloading {
                version,
                done,
                total,
            } => {
                let f = if *total > 0 {
                    (*done as f32 / *total as f32).min(1.0)
                } else {
                    0.0
                };
                let mo = |b: u64| format!("{:.1}", b as f64 / 1_048_576.0).replace('.', ",");
                (
                    format!(
                        "Version {version} : {} % ({} / {} Mo)",
                        (f * 100.0).round(),
                        mo(*done),
                        mo(*total)
                    ),
                    Some(f),
                )
            }
            Phase::Launching => ("Chargement du jeu et connexion au compte…".into(), None),
            Phase::Failed(e) => (e.clone(), None),
        };
        let failed = matches!(phase, Phase::Failed(_));
        // Taille des textes : la plus grande où tient une ligne de 42 caractères (l'adresse
        // de la page des versions), comme avant dans la fenêtre moins haute.
        let ts = (c.w.saturating_sub(16) / (42 * 8)).max(1);
        let title = fit(&title, c.w.saturating_sub(16), ts);
        c.text_center(
            &title,
            cx,
            c.h * 67 / 100,
            ts,
            if failed { 0xff8a70 } else { 0xffffff },
        );
        let (bw, bh) = (c.w * 3 / 4, 5 * scale);
        let (bx, by) = (cx - bw / 2, c.h * 76 / 100);
        c.fill(
            bx.saturating_sub(1),
            by.saturating_sub(1),
            bw + 2,
            bh + 2,
            0x000000,
        );
        c.fill(bx, by, bw, bh, 0x2c2d33);
        match frac {
            Some(f) => c.gradient(bx, by, (bw as f32 * f) as usize, bh, 0, bw),
            None if !failed => {
                let t = (self.started.elapsed().as_secs_f32() * 1.5).sin() * 0.5 + 0.5;
                let seg = bw / 5;
                let from = ((bw - seg) as f32 * t) as usize;
                c.gradient(bx + from, by, seg, bh, from, bw);
            }
            None => {}
        }
        if failed {
            c.text_center("Clic : réessayer", cx, by + bh + 4 * scale, ts, 0xbbbbbb);
            c.text_center(PAGE, cx, c.h - 10 * ts, ts, 0x777788);
        }
        let _ = buf.present();
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        // (v445) « Quand on passe la souris sur le lanceur dans la barre des tâches, écrit
        // uniquement : Minelib - Launcher » (Viendax, 5 décembre).
        let attrs = Window::default_attributes()
            .with_title("Minelib - Launcher")
            .with_inner_size(LogicalSize::new(560.0, 340.0))
            .with_resizable(false)
            .with_visible(false);
        let Ok(window) = el.create_window(attrs) else {
            el.exit();
            return;
        };
        let window = Arc::new(window);
        // Au centre de l'écran, puis montrée.
        if let Some(m) = window.current_monitor().or_else(|| el.primary_monitor()) {
            let (mp, ms, ws) = (m.position(), m.size(), window.outer_size());
            let x = mp.x + (ms.width as i32 - ws.width as i32) / 2;
            let y = mp.y + (ms.height as i32 - ws.height as i32) / 2;
            window.set_outer_position(winit::dpi::PhysicalPosition::new(x.max(mp.x), y.max(mp.y)));
        }
        #[cfg(windows)]
        set_exe_icon(&window);
        // Le logo, lu pendant que la fenêtre se créait : là pour la première image.
        if let Some(job) = self.logo_job.take() {
            self.logo = job.join().ok().flatten();
        }
        window.set_visible(true);
        let surface = softbuffer::Context::new(window.clone())
            .and_then(|ctx| softbuffer::Surface::new(&ctx, window.clone()))
            .ok();
        self.window = Some(window);
        self.surface = surface;
    }

    fn user_event(&mut self, _el: &ActiveEventLoop, _e: ()) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            // Fermé avant que le jeu soit chargé : le lancement est annulé.
            WindowEvent::CloseRequested => {
                let mut st = self.state.lock().unwrap();
                st.cancelled = true;
                if let Some(mut c) = st.child.take() {
                    let _ = c.kill();
                    let _ = c.wait();
                }
                drop(st);
                el.exit();
            }
            WindowEvent::RedrawRequested => self.draw(),
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let failed = matches!(self.state.lock().unwrap().phase, Phase::Failed(_));
                if failed {
                    self.state.lock().unwrap().phase = Phase::Checking;
                    let setup = Setup {
                        t0: Instant::now(),
                        ..self.setup.clone()
                    };
                    start_work(setup, self.state.clone(), self.notify.clone());
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        // Jeu chargé et affiché : le lanceur se ferme.
        if self.state.lock().unwrap().done {
            el.exit();
            return;
        }
        if let Some(w) = &self.window {
            w.request_redraw();
        }
        el.set_control_flow(ControlFlow::WaitUntil(
            Instant::now() + std::time::Duration::from_millis(33),
        ));
    }
}

/// Image de la fenêtre, en 0x00RRGGBB.
struct Canvas<'a> {
    px: &'a mut [u32],
    w: usize,
    h: usize,
}

impl Canvas<'_> {
    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize, rgb: u32) {
        for yy in y.min(self.h)..(y + h).min(self.h) {
            let row = yy * self.w;
            for xx in x.min(self.w)..(x + w).min(self.w) {
                self.px[row + xx] = rgb;
            }
        }
    }

    /// Une image (alpha prémultiplié) posée en `x`, `y` par-dessus ce qui est dessiné.
    fn blit(&mut self, img: &Rgba, x: usize, y: usize) {
        for iy in 0..img.h {
            let yy = y + iy;
            if yy >= self.h {
                break;
            }
            for ix in 0..img.w {
                let xx = x + ix;
                if xx >= self.w {
                    break;
                }
                let [r, g, b, a] = img.px[iy * img.w + ix];
                if a == 0 {
                    continue;
                }
                let d = &mut self.px[yy * self.w + xx];
                let keep = 255 - a as u32;
                let over = |src: u8, shift: u32| {
                    let dst = (*d >> shift) & 0xff;
                    (src as u32 + (dst * keep + 127) / 255).min(255) << shift
                };
                *d = over(r, 16) | over(g, 8) | over(b, 0);
            }
        }
    }

    /// Rectangle aux couleurs du logo, de cyan à magenta sur une longueur `full` dont il
    /// commence à `from` (la barre de progression entière).
    fn gradient(&mut self, x: usize, y: usize, w: usize, h: usize, from: usize, full: usize) {
        for i in 0..w {
            let t = (from + i) as f32 / full.max(1) as f32;
            self.fill(x + i, y, 1, h, mix(CYAN, MAGENTA, t));
        }
    }

    /// Texte en police 8 × 8 (Latin-1), agrandi `s` fois, centré sur `cx`.
    fn text_center(&mut self, text: &str, cx: usize, y: usize, s: usize, rgb: u32) {
        self.text_center_by(text, cx, y, s, &|_| rgb);
    }

    /// Le même, chaque lettre de la couleur `color(rang de la lettre)`.
    fn text_center_by(&mut self, text: &str, cx: usize, y: usize, s: usize, color: &dyn Fn(usize) -> u32) {
        let width = text.chars().count() * 8 * s;
        let mut x = cx.saturating_sub(width / 2);
        for (i, ch) in text.chars().enumerate() {
            let rgb = color(i);
            let g = glyph(ch);
            for (row, bits) in g.iter().enumerate() {
                for col in 0..8 {
                    if bits >> col & 1 == 1 {
                        // Ombre puis lettre.
                        self.fill(
                            x + col * s + s / 2 + 1,
                            y + row * s + s / 2 + 1,
                            s,
                            s,
                            0x0a0a0c,
                        );
                        self.fill(x + col * s, y + row * s, s, s, rgb);
                    }
                }
            }
            x += 8 * s;
        }
    }
}

/// Mélange de deux couleurs 0x00RRGGBB (`t` = 0 : `a`, 1 : `b`).
fn mix(a: u32, b: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    let ch = |s: u32| {
        let (x, y) = (((a >> s) & 0xff) as f32, ((b >> s) & 0xff) as f32);
        ((x + (y - x) * t).round() as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

/// (v407) Une image RGBA, alpha prémultiplié.
struct Rgba {
    w: usize,
    h: usize,
    px: Vec<[u8; 4]>,
}

/// Le logo, lu dans l'exécutable (PNG RGBA 8 bits).
fn decode_logo() -> Option<Rgba> {
    let mut reader = png::Decoder::new(std::io::Cursor::new(LOGO_PNG))
        .read_info()
        .ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba || info.bit_depth != png::BitDepth::Eight {
        return None;
    }
    let (w, h) = (info.width as usize, info.height as usize);
    let px = buf
        .get(..w * h * 4)?
        .chunks_exact(4)
        .map(|p| {
            let a = p[3] as u32;
            let m = |c: u8| ((c as u32 * a + 127) / 255) as u8;
            [m(p[0]), m(p[1]), m(p[2]), p[3]]
        })
        .collect();
    Some(Rgba { w, h, px })
}

/// L'image ramenée à `side` × `side` : chaque pixel est la moyenne de ceux qu'il couvre
/// (réduction nette, sans crénelage) ; agrandie, le pixel le plus proche.
fn resize(src: &Rgba, side: usize) -> Rgba {
    let mut px = Vec::with_capacity(side * side);
    for y in 0..side {
        let (y0, y1) = span(y, side, src.h);
        for x in 0..side {
            let (x0, x1) = span(x, side, src.w);
            let mut acc = [0u32; 4];
            for sy in y0..y1 {
                for p in &src.px[sy * src.w + x0..sy * src.w + x1] {
                    for (a, &c) in acc.iter_mut().zip(p) {
                        *a += c as u32;
                    }
                }
            }
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            px.push(acc.map(|a| ((a + n / 2) / n) as u8));
        }
    }
    Rgba { w: side, h: side, px }
}

/// Pixels de la source (sur `src`) couverts par le pixel `i` sur `n` : au moins un.
fn span(i: usize, n: usize, src: usize) -> (usize, usize) {
    let a = (i * src / n).min(src - 1);
    let b = ((i + 1) * src / n).clamp(a + 1, src);
    (a, b)
}

/// (v407) Le logo sur la fenêtre : barre de titre, barre des tâches, Alt+Tab. C'est l'icône
/// de l'exécutable (ressource 1, `assets/logo/minelib.ico`) à la taille exacte pour
/// l'échelle de l'écran. (v445) La barre des tâches de Windows 11 montre ses icônes à 24 px
/// × l'échelle (30 px à 125 %) : l'icône lui est donnée à cette taille, que le `.ico` a
/// (avant : 32 × l'échelle, réduite par Windows, donc floue et plus petite).
#[cfg(windows)]
fn set_exe_icon(w: &Window) {
    use winit::platform::windows::{IconExtWindows, WindowExtWindows};
    let at = |base: f64| {
        let n = (base * w.scale_factor()).round().max(base) as u32;
        Some(winit::dpi::PhysicalSize::new(n, n))
    };
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(16.0)) {
        w.set_window_icon(Some(icon));
    }
    if let Ok(icon) = winit::window::Icon::from_resource(1, at(24.0)) {
        w.set_taskbar_icon(Some(icon));
    }
}

fn glyph(ch: char) -> [u8; 8] {
    use font8x8::legacy::{BASIC_LEGACY, LATIN_LEGACY};
    match ch {
        '…' => [0, 0, 0, 0, 0, 0, 0b0100_1001, 0],
        c if (c as u32) < 128 => BASIC_LEGACY[c as usize],
        c if (0xA0..0x100).contains(&(c as u32)) => LATIN_LEGACY[c as usize - 0xA0],
        _ => BASIC_LEGACY['?' as usize],
    }
}

/// Coupe un texte trop long pour la fenêtre.
fn fit(text: &str, max_px: usize, s: usize) -> String {
    let max = (max_px / (8 * s)).max(4);
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut t: String = text.chars().take(max - 1).collect();
    t.push('…');
    t
}

fn main() {
    // (v409) Tout part d'ici, en même temps : GitHub et la version installée (sur le fil du
    // travail), le logo (sur un autre fil), la fenêtre (ce fil).
    let t0 = Instant::now();
    let logo_job = std::thread::spawn(decode_logo);
    let Ok(event_loop) = EventLoop::<()>::with_user_event().build() else {
        return;
    };
    let proxy = event_loop.create_proxy();
    let notify: Notify = Arc::new(move || {
        let _ = proxy.send_event(());
    });
    let setup = Setup {
        bin: bin_dir(),
        // Essais : une autre adresse que GitHub (`MINELIB_RELEASES_API`).
        api: std::env::var("MINELIB_RELEASES_API").unwrap_or_else(|_| API.to_string()),
        t0,
    };
    let state = new_state();
    start_work(setup.clone(), state.clone(), notify.clone());
    let mut app = App {
        setup,
        state,
        notify,
        window: None,
        surface: None,
        started: t0,
        logo_job: Some(logo_job),
        logo: None,
        logo_at: None,
    };
    let _ = event_loop.run_app(&mut app);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rel(v: u32) -> Release {
        Release {
            version: v,
            url: "u".into(),
            size: 1,
            sha256_url: None,
            packed: None,
        }
    }

    #[test]
    fn the_logo_is_drawn_above_the_text() {
        let logo = decode_logo().expect("logo lisible dans l'exécutable");
        assert_eq!((logo.w, logo.h), (512, 512));
        // Coin transparent (les rayons s'effacent vers le bord), centre opaque (le cube).
        assert_eq!(logo.px[0][3], 0);
        assert_eq!(logo.px[256 * 512 + 256][3], 255);
        let small = resize(&logo, 170);
        assert_eq!((small.w, small.h, small.px.len()), (170, 170, 170 * 170));
        assert_eq!(small.px[85 * 170 + 85][3], 255);
        assert_eq!(resize(&logo, 600).px.len(), 600 * 600);
        // Posé sur un fond sombre : le coin garde le fond, le centre prend le logo.
        let mut px = vec![0x1d1e22u32; 200 * 200];
        let mut c = Canvas { px: &mut px, w: 200, h: 200 };
        c.blit(&small, 15, 4);
        assert_eq!(px[4 * 200 + 15], 0x1d1e22);
        let [r, g, b, _] = small.px[85 * 170 + 85];
        assert_eq!(px[(4 + 85) * 200 + 15 + 85], (r as u32) << 16 | (g as u32) << 8 | b as u32);
        // Nom et barre : de cyan à magenta.
        assert_eq!((mix(CYAN, MAGENTA, 0.0), mix(CYAN, MAGENTA, 1.0)), (CYAN, MAGENTA));
    }

    #[test]
    fn picks_the_game_not_the_relay_or_the_launcher() {
        let json = r#"{"tag_name":"v80","assets":[
            {"name":"minelib-launcher.exe","browser_download_url":"https://x/l.exe","size":1},
            {"name":"minelib-relay_v80.exe","browser_download_url":"https://x/r.exe","size":1},
            {"name":"minelib_v80.exe","browser_download_url":"https://x/g.exe","size":9},
            {"name":"minelib_v80.exe.sha256","browser_download_url":"https://x/g.sha","size":65}]}"#;
        let r = parse_release_for(json, "windows", "x86_64").unwrap();
        assert_eq!(
            (r.version, r.url.as_str(), r.size),
            (80, "https://x/g.exe", 9)
        );
        // (v463) Pas de jeu pour Mac dans cette Release.
        assert_eq!(parse_release_for(json, "macos", "aarch64"), None);
        assert_eq!(r.sha256_url.as_deref(), Some("https://x/g.sha"));
        assert_eq!(r.packed, None, "pas de jeu compressé publié : l'exécutable");
        assert!(parse_sha256(&"ab".repeat(32)).is_some());
        assert!(parse_sha256("court").is_none());
        // (v409) Le jeu compressé, publié à côté : pris avec sa taille.
        let json = r#"{"tag_name":"v409","assets":[
            {"name":"minelib_v409.exe","browser_download_url":"https://x/g.exe","size":64000000},
            {"name":"minelib_v409.exe.zst","browser_download_url":"https://x/g.zst","size":33000000},
            {"name":"minelib-relay_v409.exe.zst","browser_download_url":"https://x/r.zst","size":1},
            {"name":"minelib_v409.exe.sha256","browser_download_url":"https://x/g.sha","size":65}]}"#;
        let r = parse_release_for(json, "windows", "x86_64").unwrap();
        assert_eq!(r.packed, Some(("https://x/g.zst".to_string(), 33_000_000)));
        assert_eq!(r.size, 64_000_000);
    }

    /// (v463) Sur Mac : le jeu de son processeur, avec son `.zst` et son empreinte ; jamais
    /// le `.exe`, ni le lanceur pour Mac, ni celui de l'autre processeur.
    #[test]
    fn a_mac_takes_the_game_for_its_processor() {
        let json = r#"{"tag_name":"v460","assets":[
            {"name":"minelib-launcher.exe","browser_download_url":"https://x/l.exe","size":1},
            {"name":"Minelib-Launcher-macOS.zip","browser_download_url":"https://x/l.zip","size":1},
            {"name":"minelib_v460.exe","browser_download_url":"https://x/w.exe","size":9},
            {"name":"minelib_v460_macos-x86_64","browser_download_url":"https://x/i","size":8},
            {"name":"minelib_v460_macos-aarch64","browser_download_url":"https://x/a","size":70},
            {"name":"minelib_v460_macos-aarch64.zst","browser_download_url":"https://x/a.zst","size":30},
            {"name":"minelib_v460_macos-aarch64.sha256","browser_download_url":"https://x/a.sha","size":65}]}"#;
        let r = parse_release_for(json, "macos", "aarch64").unwrap();
        assert_eq!(
            (r.version, r.url.as_str(), r.size),
            (460, "https://x/a", 70)
        );
        assert_eq!(r.packed, Some(("https://x/a.zst".to_string(), 30)));
        assert_eq!(r.sha256_url.as_deref(), Some("https://x/a.sha"));
        let intel = parse_release_for(json, "macos", "x86_64").unwrap();
        assert_eq!((intel.url.as_str(), intel.packed), ("https://x/i", None));
        assert_eq!(
            parse_release_for(json, "windows", "x86_64").unwrap().url,
            "https://x/w.exe"
        );
    }

    /// (v463) La fiche de l'appli du jeu sur Mac : son exécutable, sa version, la phrase du
    /// micro ; un XML aux balises refermées.
    #[test]
    fn the_mac_game_app_says_what_it_is() {
        let p = game_info_plist(460);
        for key in [
            "<string>minelib</string>",
            "<string>460</string>",
            "NSMicrophoneUsageDescription",
            "<string>io.github.viendax.minelib</string>",
            "public.app-category.action-games",
        ] {
            assert!(p.contains(key), "{key}");
        }
        assert_eq!(p.matches("<key>").count(), p.matches("</key>").count());
        assert_eq!(p.matches("<dict>").count(), 1);
        assert!(p.trim_end().ends_with("</plist>"));
        // Ailleurs que sur Mac, rien n'est écrit.
        let d = scratch("appli");
        prepare_game_app(&d.join("bin"), 460).unwrap();
        assert_eq!(
            d.join("bin").join(GAME_APP).exists(),
            cfg!(target_os = "macos")
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn decides_what_to_do() {
        assert_eq!(
            plan(None, Ok(Latest::Found(rel(80)))),
            Plan::Download(rel(80))
        );
        assert_eq!(
            plan(Some(79), Ok(Latest::Found(rel(80)))),
            Plan::Download(rel(80))
        );
        assert_eq!(plan(Some(80), Ok(Latest::Found(rel(80)))), Plan::Launch);
        // GitHub injoignable ou rien de publié : on joue avec ce qu'on a.
        assert_eq!(plan(Some(80), Err("x".into())), Plan::Launch);
        assert_eq!(plan(Some(80), Ok(Latest::None)), Plan::Launch);
        assert!(matches!(plan(None, Ok(Latest::None)), Plan::Fail(_)));
        assert!(matches!(plan(None, Err("x".into())), Plan::Fail(_)));
    }

    #[test]
    fn long_texts_are_cut() {
        assert_eq!(fit("court", 800, 1), "court");
        assert!(fit(&"x".repeat(200), 160, 1).chars().count() <= 20);
    }

    #[test]
    fn dates_of_the_runs() {
        assert_eq!(utc(0), "01/01/1970 00:00:00 UTC");
        assert_eq!(utc(951_782_400), "29/02/2000 00:00:00 UTC");
        assert_eq!(utc(1_795_987_567), "29/11/2026 21:26:07 UTC");
        assert_eq!(utc(4_102_444_799), "31/12/2099 23:59:59 UTC");
    }

    /// Un dossier vide pour un essai.
    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minelib-lanceur-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("bin")).unwrap();
        d
    }

    /// Un faux GitHub : son adresse d'abord (l'API y nomme ses fichiers), ses réponses ensuite.
    fn bind() -> (std::net::TcpListener, String) {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        (l, base)
    }

    /// Un faux jeu (script) : prêt au bout de `ms`, il écrit sa version dans `pret`.
    #[cfg(unix)]
    fn fake_game(tag: &str, ms: u32) -> Vec<u8> {
        let mut s = format!(
            "#!/bin/sh\nsleep {}\nprintf 'ok\\nrendu prêt à 0,10 s\\nversion {tag}\\n' > \"$MINELIB_READY_FILE.tmp\"\nmv \"$MINELIB_READY_FILE.tmp\" \"$MINELIB_READY_FILE\"\n",
            ms as f32 / 1000.0
        )
        .into_bytes();
        // Plus de 1 Ko, comme un vrai jeu (un fichier reçu trop petit est refusé).
        s.extend(std::iter::repeat_n(b'#', 4096));
        s.push(b'\n');
        s
    }

    #[cfg(unix)]
    fn install_fake(bin: &Path, version: u32, game: &[u8]) {
        use std::os::unix::fs::PermissionsExt;
        std::fs::create_dir_all(game_path(bin).parent().unwrap()).unwrap();
        std::fs::write(game_path(bin), game).unwrap();
        std::fs::set_permissions(game_path(bin), std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(version_path(bin), version.to_string()).unwrap();
    }

    fn hex(h: &[u8]) -> String {
        h.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// (v463) Le nom du jeu publié pour le système des essais (`minelib_vNN.exe` sous Windows,
    /// `minelib_vNN_linux-x86_64` sous Linux…).
    fn game_name(v: u32) -> String {
        if cfg!(windows) {
            format!("minelib_v{v}.exe")
        } else {
            format!(
                "minelib_v{v}_{}-{}",
                std::env::consts::OS,
                std::env::consts::ARCH
            )
        }
    }

    fn release_json(base: &str, v: u32, exe: &[u8], packed: Option<usize>) -> Vec<u8> {
        let name = game_name(v);
        let mut assets = vec![
            format!(
                r#"{{"name":"{name}","browser_download_url":"{base}/jeu.exe","size":{}}}"#,
                exe.len()
            ),
            format!(
                r#"{{"name":"{name}.sha256","browser_download_url":"{base}/jeu.sha256","size":65}}"#
            ),
        ];
        if let Some(n) = packed {
            assets.push(format!(
                r#"{{"name":"{name}.zst","browser_download_url":"{base}/jeu.zst","size":{n}}}"#
            ));
        }
        format!(r#"{{"tag_name":"v{v}","assets":[{}]}}"#, assets.join(",")).into_bytes()
    }

    fn run_once(home: &Path, api: String) -> (std::result::Result<(), String>, Timeline, Shared) {
        let setup = Setup {
            bin: home.join("bin"),
            api,
            t0: Instant::now(),
        };
        let state = new_state();
        let mut tl = Timeline::new(setup.t0);
        let res = run(&setup, &state, &mut tl);
        (res, tl, state)
    }

    /// (v409) À jour : le jeu installé démarre avant la réponse de GitHub, qui ne le fait
    /// pas attendre.
    #[cfg(unix)]
    #[test]
    fn the_installed_game_starts_while_github_answers() {
        let home = scratch("a-jour");
        let bin = home.join("bin");
        install_fake(&bin, 409, &fake_game("409", 100));
        let (l, base) = bind();
        let asked = serve(l, vec![("/api", release_json(&base, 409, b"MZ", None))], Duration::from_millis(600));
        let t = Instant::now();
        let (res, tl, _) = run_once(&home, format!("{base}/api"));
        assert_eq!(res, Ok(()));
        // Prêt au bout de 0,1 s : il n'a pas attendu les 0,6 s de GitHub.
        assert!(t.elapsed() < Duration::from_millis(550), "{:?}\n{}", t.elapsed(), tl.text());
        let text = tl.text();
        assert!(text.contains("démarrée sans attendre GitHub"), "{text}");
        assert!(text.contains("jeu prêt avant la réponse de GitHub"), "{text}");
        assert!(text.contains("version 409"), "le jeu dit ce qu'il a fait : {text}");
        assert_eq!(asked.lock().unwrap().as_slice(), ["/api"]);
        // GitHub répond avant que le jeu soit prêt : même chose, on attend le jeu.
        install_fake(&bin, 409, &fake_game("409", 400));
        let (l, base) = bind();
        serve(l, vec![("/api", release_json(&base, 409, b"MZ", None))], Duration::ZERO);
        let (res, tl, _) = run_once(&home, format!("{base}/api"));
        assert_eq!(res, Ok(()));
        let text = tl.text();
        assert!(text.contains("GitHub : dernière version 409") && text.contains("jeu prêt : sa fenêtre est affichée"), "{text}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// (v409) Une version plus récente : la version installée, déjà démarrée, est arrêtée ;
    /// la nouvelle arrive compressée, est vérifiée, mise en place, puis lancée.
    #[cfg(unix)]
    #[test]
    fn a_newer_version_replaces_the_one_already_starting() {
        let home = scratch("nouvelle");
        let bin = home.join("bin");
        install_fake(&bin, 408, &fake_game("408", 2000));
        let new = fake_game("409", 50);
        let packed = ruzstd::encoding::compress_to_vec(&new[..], ruzstd::encoding::CompressionLevel::Fastest);
        assert!(packed.len() < new.len() / 2, "le script se compresse bien");
        let sha = hex(&Sha256::digest(&new));
        let (l, base) = bind();
        let routes = vec![
            ("/api", release_json(&base, 409, &new, Some(packed.len()))),
            ("/jeu.zst", packed.clone()),
            ("/jeu.exe", new.clone()),
            ("/jeu.sha256", format!("{sha}  minelib_v409.exe\n").into_bytes()),
        ];
        let asked = serve(l, routes, Duration::from_millis(150));
        let (res, tl, state) = run_once(&home, format!("{base}/api"));
        let text = tl.text();
        assert_eq!(res, Ok(()), "{text}");
        assert!(text.contains("version 408 installée : démarrée sans attendre GitHub"), "{text}");
        assert!(text.contains("version installée arrêtée"), "{text}");
        assert!(text.contains("jeu compressé reçu"), "{text}");
        assert!(text.contains("version 409 installée"), "{text}");
        assert!(text.contains("version 409"), "la nouvelle version a été lancée : {text}");
        assert_eq!(std::fs::read(game_path(&bin)).unwrap(), new);
        assert_eq!(std::fs::read_to_string(version_path(&bin)).unwrap(), "409");
        assert!(!bin.join("minelib.new").exists() && !bin.join("minelib.old").exists());
        assert!(state.lock().unwrap().child.is_none());
        let asked = asked.lock().unwrap().clone();
        assert!(asked.contains(&"/jeu.zst".to_string()) && !asked.contains(&"/jeu.exe".to_string()), "{asked:?}");
        let _ = std::fs::remove_dir_all(&home);
    }

    /// (v409) Le jeu compressé abîmé : l'exécutable est pris à la place ; une empreinte qui
    /// ne correspond pas : rien n'est installé, la version installée est lancée.
    #[cfg(unix)]
    #[test]
    fn a_broken_download_never_replaces_the_game() {
        let home = scratch("abime");
        let bin = home.join("bin");
        // Plus lent que GitHub : la réponse arrive avant qu'il soit prêt.
        let old = fake_game("408", 700);
        install_fake(&bin, 408, &old);
        let new = fake_game("409", 50);
        let sha = hex(&Sha256::digest(&new));
        let (l, base) = bind();
        let routes = vec![
            ("/api", release_json(&base, 409, &new, Some(190))),
            ("/jeu.zst", b"pas du zstd".repeat(19)),
            ("/jeu.exe", new.clone()),
            ("/jeu.sha256", format!("{sha}\n").into_bytes()),
        ];
        let asked = serve(l, routes, Duration::from_millis(100));
        let (res, tl, _) = run_once(&home, format!("{base}/api"));
        let text = tl.text();
        assert_eq!(res, Ok(()), "{text}");
        assert!(text.contains("on prend l'exécutable") && text.contains("exécutable reçu"), "{text}");
        assert_eq!(std::fs::read(game_path(&bin)).unwrap(), new);
        assert!(asked.lock().unwrap().contains(&"/jeu.exe".to_string()));
        // Mauvaise empreinte : refusé, l'ancienne version reste et se lance.
        install_fake(&bin, 408, &old);
        let (l, base) = bind();
        let routes = vec![
            ("/api", release_json(&base, 409, &new, None)),
            ("/jeu.exe", new.clone()),
            ("/jeu.sha256", format!("{}\n", "00".repeat(32)).into_bytes()),
        ];
        serve(l, routes, Duration::from_millis(100));
        let (res, tl, _) = run_once(&home, format!("{base}/api"));
        let text = tl.text();
        assert_eq!(res, Ok(()), "{text}");
        assert!(text.contains("mise à jour ratée") && text.contains("empreinte ne correspond pas"), "{text}");
        assert_eq!(std::fs::read(game_path(&bin)).unwrap(), old, "l'ancien jeu est intact");
        assert_eq!(std::fs::read_to_string(version_path(&bin)).unwrap(), "408");
        assert!(!bin.join("minelib.new").exists());
        let _ = std::fs::remove_dir_all(&home);
    }

    /// (v409) Un jeu installé qui se ferme tout seul pendant son chargement : la mise à jour
    /// annoncée ensuite par GitHub est quand même faite.
    #[cfg(unix)]
    #[test]
    fn a_game_that_closes_at_once_still_gets_updated() {
        let home = scratch("ferme");
        let bin = home.join("bin");
        let mut broken = b"#!/bin/sh\nexit 3\n".to_vec();
        broken.extend(std::iter::repeat_n(b'#', 2048));
        install_fake(&bin, 408, &broken);
        let new = fake_game("409", 50);
        let sha = hex(&Sha256::digest(&new));
        let (l, base) = bind();
        let routes = vec![
            ("/api", release_json(&base, 409, &new, None)),
            ("/jeu.exe", new.clone()),
            ("/jeu.sha256", format!("{sha}\n").into_bytes()),
        ];
        serve(l, routes, Duration::from_millis(300));
        let (res, tl, _) = run_once(&home, format!("{base}/api"));
        let text = tl.text();
        assert_eq!(res, Ok(()), "{text}");
        assert!(text.contains("s'est fermé pendant son chargement") && text.contains("version 409 installée"), "{text}");
        // À jour mais il se ferme : on le dit.
        install_fake(&bin, 409, &broken);
        let (l, base) = bind();
        serve(l, vec![("/api", release_json(&base, 409, b"MZ", None))], Duration::from_millis(200));
        let (res, _, _) = run_once(&home, format!("{base}/api"));
        assert!(res.unwrap_err().contains("fermé pendant son chargement"));
        let _ = std::fs::remove_dir_all(&home);
    }

    /// Le faux GitHub sur `listener` : chaque demande reçoit la réponse de son chemin, après
    /// `api_delay` pour `/api`. Rend les chemins demandés.
    fn serve(
        listener: std::net::TcpListener,
        routes: Vec<(&'static str, Vec<u8>)>,
        api_delay: Duration,
    ) -> Arc<Mutex<Vec<String>>> {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let seen = asked.clone();
        let routes = Arc::new(routes);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let (routes, seen) = (routes.clone(), seen.clone());
                std::thread::spawn(move || {
                    let mut req = Vec::new();
                    let mut b = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        match s.read(&mut b) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => req.extend_from_slice(&b[..n]),
                        }
                    }
                    let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                    let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                    seen.lock().unwrap().push(path.clone());
                    if path == "/api" {
                        std::thread::sleep(api_delay);
                    }
                    let body = routes.iter().find(|(p, _)| *p == path).map(|(_, b)| b.clone());
                    let head = match &body {
                        Some(b) => format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", b.len()),
                        None => "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
                    };
                    let _ = s.write_all(head.as_bytes());
                    if let Some(b) = body {
                        let _ = s.write_all(&b);
                    }
                });
            }
        });
        asked
    }

    /// (v409) Le flux de morceaux : lu d'un bout à l'autre, fin repérée, erreur transmise.
    #[test]
    fn chunks_read_as_one_stream() {
        let (tx, rx) = sync_channel(4);
        tx.send(Ok(b"abc".to_vec())).unwrap();
        tx.send(Ok(Vec::new())).unwrap();
        tx.send(Ok(b"defg".to_vec())).unwrap();
        drop(tx);
        let mut c = Chunks::from(rx);
        let mut all = Vec::new();
        c.read_to_end(&mut all).unwrap();
        assert_eq!(all, b"abcdefg");
        assert!(c.at_end().unwrap());
        let (tx, rx) = sync_channel(4);
        tx.send(Ok(b"ab".to_vec())).unwrap();
        tx.send(Err(std::io::Error::other("coupé"))).unwrap();
        let mut c = Chunks::from(rx);
        let mut all = Vec::new();
        assert!(c.read_to_end(&mut all).is_err());
        // Deux trames zstd à la suite se lisent bout à bout.
        let a = ruzstd::encoding::compress_to_vec(&b"premiere "[..], ruzstd::encoding::CompressionLevel::Fastest);
        let b = ruzstd::encoding::compress_to_vec(&b"seconde"[..], ruzstd::encoding::CompressionLevel::Fastest);
        let (tx, rx) = sync_channel(4);
        tx.send(Ok([a, b].concat())).unwrap();
        drop(tx);
        let mut src = Chunks::from(rx);
        let mut out = Vec::new();
        while !src.at_end().unwrap() {
            let mut d = ruzstd::decoding::StreamingDecoder::new(&mut src).unwrap();
            d.read_to_end(&mut out).unwrap();
        }
        assert_eq!(out, b"premiere seconde");
    }

    /// (v409) `lanceur.txt` : le plus récent en haut, 20 lancements au plus.
    #[test]
    fn the_runs_are_kept_newest_first() {
        let home = scratch("journal");
        let bin = home.join("bin");
        for i in 0..25 {
            let mut tl = Timeline::new(Instant::now());
            tl.note(format!("lancement {i}"));
            tl.game("ok\nrendu prêt à 1,00 s\n", 0.02);
            tl.save(&bin);
        }
        let text = std::fs::read_to_string(bin.join("lanceur.txt")).unwrap();
        assert!(text.starts_with("Durées des derniers lancements"));
        assert_eq!(text.matches("lancement ").count(), KEEP_RUNS);
        assert!(text.find("lancement 24").unwrap() < text.find("lancement 23").unwrap());
        assert!(!text.contains("lancement 4\n"));
        assert!(text.contains("le jeu, compté depuis son démarrage (à 0,02 s) :\n             rendu prêt à 1,00 s"));
        let _ = std::fs::remove_dir_all(&home);
    }
}
