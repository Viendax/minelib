//! Compte du joueur : écrans d'accueil (se connecter, créer un compte, jouer hors ligne),
//! profil et double authentification. Le dialogue avec le relais se fait dans un fil de
//! fond (`minelib_net::client`) : l'interface ne se fige jamais.
//!
//! Si le relais configuré est sur ce PC (127.0.0.1) et ne répond pas, le jeu en lance un
//! lui-même, avec ses données dans `.minelib/relay`.

use std::collections::{HashMap, HashSet};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::path::PathBuf;
use std::time::Duration;

use minelib_net::client::{Client, Cmd, Event};
use minelib_net::guard;
use minelib_net::proto::{self, ServerEntry};
use minelib_net::{crypto, totp};
use minelib_platform::{Input, KeyCode};
use minelib_render::Ui;

use crate::menu::{self, Ctx, GOLD, GREY, RED, WHITE};

/// Le relais de secours n'a pas repris le monde après ce temps : abandon.
const TAKEOVER_GIVE_UP: Duration = Duration::from_secs(60);

/// (v320) Seconde connexion du compte, qui entre au relais du monde par des passeurs (voir
/// `Accounts::tend_move`) : ce qu'elle a dit jusqu'ici (rejoué quand elle remplace la
/// première), depuis quand, quand elle est entrée, et le nœud iroh à part qui porte son
/// tunnel (avec l'adresse locale de celui-ci), déposé par son fil une fois le tunnel ouvert.
struct Moving {
    client: Client,
    said: Vec<Event>,
    since: std::time::Instant,
    ready: Option<std::time::Instant>,
    relay: [u8; 32],
    slot: std::sync::Arc<std::sync::Mutex<Option<(minelib_p2p::Node, String)>>>,
    /// (v449) La route est une liaison directe avec cet ami (le propriétaire du relais), pas
    /// des passeurs.
    direct: Option<String>,
    /// (v450) Pour une liaison directe : par où repasser quand elle se fermera (l'adresse du
    /// lien d'avant, la clé du relais, et comment il avait été joint).
    after: Option<(String, [u8; 32], Avant)>,
}

/// (v449) Liaison directe ami par ami : un nœud à part (`minelib_p2p::Node::start_friends`)
/// en train d'être créé sur un fil (il attend le réseau), avec ceux qu'il accepte.
type FriendsSlot =
    std::sync::Arc<std::sync::Mutex<Option<anyhow::Result<(minelib_p2p::Node, minelib_p2p::Friends)>>>>;

/// (v449) Essai de liaison directe avec le propriétaire du relais où l'on est : le nœud à
/// part de cet essai se crée ; puis il est dit au relais, dont on attend le nœud de l'ami.
enum DirectTry {
    Making(FriendsSlot, std::time::Instant),
    Asked(minelib_p2p::Node, std::time::Instant),
}

/// (v450) Le lien direct ouvert avec un ami, côté invité (`Accounts::tend_direct_link`).
struct DirectLink {
    /// Le nœud à part qui le porte. Il ne survit pas au lien : fermé dès que le lien l'est
    /// (par l'ami, par son relais quand notre dernière connexion le quitte, ou par nous).
    node: Option<minelib_p2p::Node>,
    /// L'adresse locale de son tunnel : celle que dit la connexion tant qu'elle passe par lui.
    addr: String,
    /// Celle du lien d'avant, la clé du relais, et comment il avait été joint : par où
    /// repasser quand il se ferme (`Accounts::client_after_direct`).
    back: String,
    key: [u8; 32],
    avant: Avant,
    /// Ouvert depuis quand (un lien qui a tenu n'est pas un essai raté : `direct_fell`).
    since: std::time::Instant,
    /// Dernière fois qu'on a regardé s'il est encore ouvert (vingt fois par seconde
    /// suffisent : pas à chaque image d'une partie).
    checked: std::time::Instant,
}

/// (v450) Un lien direct qui a tenu ce temps était un bon lien : s'il tombe, le nouvel essai
/// n'attend que `DIRECT_AGAIN`. Tombé plus tôt, coup sur coup : 1, 2, 4… minutes.
const DIRECT_HELD: Duration = Duration::from_secs(60);
const DIRECT_AGAIN: Duration = Duration::from_secs(5);

/// (v450) Ferme un nœud à part proprement (`minelib_p2p::Node::close` : l'autre bout
/// l'apprend tout de suite), sur un fil : la fermeture attend le réseau.
fn close_node(n: minelib_p2p::Node) {
    let _ = std::thread::Builder::new()
        .name("liaison directe".into())
        .spawn(move || n.close());
}

/// (v450) Par où le relais où l'on est avait été joint, avant le lien direct : de quoi le
/// rejoindre de la même façon si le lien d'avant ne tient plus.
#[derive(Clone)]
enum Avant {
    /// Le relais d'un autre PC (`go_elsewhere`) : son adresse sur le réseau local, son nœud.
    Ailleurs(String, [u8; 32]),
    /// Le relais trouvé tout seul (`auto_relay`).
    Auto,
    /// Une adresse réglée à la main.
    Fixe,
}

/// (v450) Joint le relais d'un autre PC (`go_elsewhere`) : directement s'il donne une adresse
/// joignable (un relais du réseau local, en mode local seulement), sinon par un tunnel neuf
/// vers son nœud.
fn reach_elsewhere(
    dir: &std::path::Path,
    addr: &str,
    key: [u8; 32],
    node: [u8; 32],
    lan: bool,
) -> anyhow::Result<(String, Option<[u8; 32]>)> {
    if let Some(a) = addr.parse::<SocketAddr>().ok().filter(|_| lan) {
        if TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok() {
            return Ok((addr.to_string(), Some(key)));
        }
    }
    if node == [0; 32] {
        anyhow::bail!("relais du réseau local injoignable");
    }
    let n = p2p_node(dir).ok_or_else(|| anyhow::anyhow!("relais injoignable"))?;
    Ok((n.tunnel(node)?.to_string(), Some(key)))
}

/// (v450) Par où entre la connexion ouverte pour un lien direct, chaque fois qu'elle doit
/// joindre le relais (`state` : 0 au départ). D'abord le lien direct (`direct`) ; s'il ne
/// s'ouvre pas, rien : la première connexion reste. Ouvert puis fermé (tombé, ou coupé par
/// l'ami) : le lien d'avant (`back`), une fois ; s'il ne tient plus, comme la première
/// connexion avait joint ce relais (`again`), autant de fois qu'il le faut. Le jeu ne reste
/// jamais sur une adresse morte.
fn direct_route(
    state: &mut u8,
    direct: impl FnOnce() -> anyhow::Result<String>,
    back: &str,
    key: [u8; 32],
    again: impl FnOnce() -> anyhow::Result<(String, Option<[u8; 32]>)>,
) -> anyhow::Result<(String, Option<[u8; 32]>)> {
    match *state {
        0 => {
            *state = 2;
            let addr = direct()?;
            *state = 1;
            Ok((addr, Some(key)))
        }
        1 => {
            *state = 3;
            Ok((back.to_string(), Some(key)))
        }
        3 => again(),
        _ => Err(anyhow::anyhow!("pas de liaison directe")),
    }
}

/// (v449) Une entrée dans un monde attend la liaison directe au plus ce temps (elle sert
/// d'abord à recevoir le monde) ; sans elle, l'entrée se fait par le lien d'avant.
const DIRECT_HOLD: Duration = Duration::from_secs(6);

/// (v449) Passé ce temps de plus, l'essai en cours est abandonné : l'entrée ne l'attend plus.
const DIRECT_HOLD_STOP: Duration = Duration::from_secs(4);

/// (v449) Le temps laissé à iroh pour percer jusqu'au nœud à part de l'ami.
const DIRECT_PUNCH: Duration = Duration::from_secs(4);

/// (v449) Réseau d'essai des nœuds à part (sans lui, aucun n'est créé dans les essais).
#[cfg(test)]
static TEST_NET: std::sync::Mutex<Option<minelib_p2p::LocalNet>> = std::sync::Mutex::new(None);

fn friends_node(f: &minelib_p2p::Friends) -> anyhow::Result<minelib_p2p::Node> {
    #[cfg(test)]
    {
        match TEST_NET.lock().unwrap().as_ref() {
            Some(net) => minelib_p2p::Node::start_local_friends(net, f),
            None => Err(anyhow::anyhow!("pas de réseau d'essai")),
        }
    }
    #[cfg(not(test))]
    minelib_p2p::Node::start_friends(f)
}

/// (v449) Crée un nœud à part sur un fil : le résultat est déposé dans ce qui est rendu.
fn make_friends_node() -> FriendsSlot {
    let slot: FriendsSlot = std::sync::Arc::default();
    let put = slot.clone();
    let made = std::thread::Builder::new()
        .name("liaison directe".into())
        .spawn(move || {
            let f = minelib_p2p::Friends::new();
            let r = friends_node(&f).map(|n| (n, f));
            *put.lock().unwrap() = Some(r);
        });
    if let Err(e) = made {
        *slot.lock().unwrap() = Some(Err(anyhow::anyhow!("{e}")));
    }
    slot
}

/// (v449) Les « oui » de liaison directe gardés dans ce fichier : par ligne, un pseudo (en
/// minuscules) et la clé du relais concerné (en hexadécimal). Ni clé secrète ni adresse.
fn read_liens(path: &std::path::Path) -> Vec<(String, [u8; 32])> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut it = l.split_whitespace();
            let p = it.next()?.to_ascii_lowercase();
            let k = it.next()?;
            if k.len() != 64 || !k.is_ascii() {
                return None;
            }
            let mut key = [0u8; 32];
            for (i, b) in key.iter_mut().enumerate() {
                *b = u8::from_str_radix(&k[i * 2..i * 2 + 2], 16).ok()?;
            }
            Some((p, key))
        })
        .take(400)
        .collect()
}

/// (v320) Essais ratés de lien par des passeurs : nouvel essai au bout de 1, 2, 4… minutes,
/// 30 au plus.
fn move_wait(fails: u8) -> Duration {
    Duration::from_secs(60u64 << fails.saturating_sub(1).min(5)).min(Duration::from_secs(1800))
}

/// (v320) Le lien avec le relais du monde passe-t-il par les serveurs relais d'iroh (débit
/// limité par un tiers) ? Faux s'il passe par des passeurs ou en direct, ou si ce n'est pas
/// un tunnel (relais de ce PC, du réseau local).
pub(crate) fn world_link_slow() -> bool {
    let Some(ad) = CHOSEN.lock().unwrap().clone() else {
        return false;
    };
    // (v327) Par nos serveurs relais d'iroh : rapide (pas la limite de ceux de l'équipe
    // d'iroh).
    minelib_p2p::node_direct(ad.node) == Some(false) && !minelib_p2p::own_relays_in_use()
}

/// (v486) Le niveau du relais choisi (`proto::RELAY_LEVEL` qu'il a dit ; 0 : rien dit).
static WORLD_RELAY_LEVEL: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// (v486) Le relais du monde règle lui-même ce qu'il envoie à chacun par les serveurs relais
/// d'iroh (`proto::POSES_PLANNED_LEVEL`) : nos positions n'ont plus à s'y brider.
pub(crate) fn world_relay_plans() -> bool {
    WORLD_RELAY_LEVEL.load(std::sync::atomic::Ordering::Relaxed) >= proto::POSES_PLANNED_LEVEL
}

/// (v497) Le relais du monde fait voir les joueurs de sa partie FPS à tous ceux qui la
/// regardent, au rythme de la partie (`proto::MATCH_WATCH_LEVEL`) : un joueur de la partie lui
/// envoie sa position 128 fois par seconde.
pub(crate) fn world_relay_watches() -> bool {
    WORLD_RELAY_LEVEL.load(std::sync::atomic::Ordering::Relaxed) >= proto::MATCH_WATCH_LEVEL
}

/// Aller-retour avec le relais du monde (ms), mesuré par le fil réseau du jeu (`Event::Rtt`,
/// toutes les deux secondes) : rien du temps d'une image n'y entre. 0 : pas encore mesuré.
static WORLD_RTT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

pub(crate) fn set_world_rtt(ms: u16) {
    WORLD_RTT.store(u32::from(ms.max(1)), std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn world_rtt() -> Option<f32> {
    match WORLD_RTT.load(std::sync::atomic::Ordering::Relaxed) {
        0 => None,
        ms => Some(ms as f32),
    }
}

/// L'empreinte du matériel de ce PC, une fois lue (`machine_digest`).
static MACHINE: std::sync::OnceLock<[u8; 32]> = std::sync::OnceLock::new();

/// Empreinte du matériel de ce PC (`minelib_net::hw::stable` : carte mère, BIOS, processeur,
/// installation de Windows), lue une fois. Sous Windows la lecture passe par PowerShell (une
/// seconde environ pensait-on ; 3 à 4,7 s chez Viendax) : `warm_machine` la fait d'avance,
/// hors du fil des images, et (v425) la connexion automatique ne l'attend plus sur ce fil
/// (`Accounts::auto_login_soon`).
fn machine_digest() -> &'static [u8; 32] {
    MACHINE.get_or_init(|| {
        use sha2::{Digest, Sha256};
        let mut h = Sha256::new();
        h.update(b"minelib/machine/v1");
        for c in minelib_net::hw::stable() {
            h.update((c.len() as u32).to_le_bytes());
            h.update(&c);
        }
        h.finalize().into()
    })
}

/// (v424) L'empreinte du matériel est-elle déjà lue (sans l'attendre) ?
fn machine_ready() -> bool {
    MACHINE.get().is_some()
}

/// (v487) « iOS/Android : pas de connexion IP directe pour les mineurs, ni bouton ni
/// proposition à ce sujet » (Viendax). La liaison directe entre deux amis montre l'adresse IP
/// de chacun à l'autre : sur un téléphone ou une tablette dont le contenu est réglé en dessous
/// de 18 ans, elle n'existe pas (ni ligne dans le menu d'un ami, ni question, ni lien, même
/// accepté avant de baisser le réglage).
pub(crate) fn direct_allowed() -> bool {
    direct_allowed_on(
        cfg!(any(target_os = "android", target_os = "ios")),
        crate::parental::effectif(),
    )
}

fn direct_allowed_on(mobile: bool, palier: crate::parental::Palier) -> bool {
    !mobile || palier >= crate::parental::Palier::DixHuit
}

/// Lit le matériel d'avance (au lancement, pendant que le jeu cherche son relais).
#[cfg(not(test))]
fn warm_machine() {
    let _ = std::thread::Builder::new()
        .name("empreinte du PC".into())
        .spawn(|| {
            machine_digest();
        });
}

/// (Propriétaire) Le dossier du relais de ce PC (`comptes` est à côté), su au lancement.
static RELAY_DIR: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);
/// (Propriétaire) La clé du propriétaire lue sur ce PC (`None` : pas encore lue).
static OWNER: std::sync::Mutex<Option<Option<minelib_net::ed25519_dalek::SigningKey>>> =
    std::sync::Mutex::new(None);

/// (Propriétaire) Fichier de la clé du propriétaire de ce PC, et la clé qui le scelle : celle
/// des fichiers de connexion (liée au matériel de ce PC), à part.
fn owner_file() -> Option<(PathBuf, [u8; 32])> {
    use sha2::{Digest, Sha256};
    let dir = RELAY_DIR.lock().ok()?.clone()?;
    let mut h = Sha256::new();
    h.update(b"minelib/proprietaire/fichier/v1");
    h.update(session_key_of(&dir, Some(machine_digest())));
    Some((dir.with_file_name("comptes").join("proprietaire.cle"), h.finalize().into()))
}

/// (Propriétaire) La clé du propriétaire gardée sur ce PC (lue une fois), reconnue ou non par
/// le jeu.
pub(crate) fn owner_key() -> Option<minelib_net::ed25519_dalek::SigningKey> {
    // (Dossier pas encore su : rien n'est retenu, on relira.)
    let (path, key) = owner_file()?;
    let mut cache = OWNER.lock().ok()?;
    if let Some(k) = cache.as_ref() {
        return k.clone();
    }
    let k = std::fs::read(path)
        .ok()
        .and_then(|sealed| crypto::open(&key, &sealed).ok())
        .and_then(|plain| <[u8; 32]>::try_from(plain.as_slice()).ok())
        .map(|seed| minelib_net::ed25519_dalek::SigningKey::from_bytes(&seed));
    *cache = Some(k.clone());
    k
}

/// (Propriétaire) La clé du propriétaire de ce PC, si le jeu la reconnaît (`OWNER_KEYS`) : ses
/// actes partent signés par elle (`Cmd::Owner`).
pub(crate) fn owner_ready() -> Option<minelib_net::ed25519_dalek::SigningKey> {
    owner_key().filter(|k| proto::is_owner_key(&k.verifying_key().to_bytes()))
}

/// (v464) Le fichier où le jeu écrit la clé publique du propriétaire de ce PC, à côté de lui.
pub(crate) const OWNER_PUBLIC_FILE: &str = "cle-proprietaire.txt";

/// (v464) Ce qu'il y écrit : la clé publique (pas secrète : elle ne donne aucun droit à qui la
/// lit), et si le jeu la reconnaît déjà.
fn owner_public_text(pk: &[u8; 32]) -> String {
    format!(
        "# Clé publique du propriétaire de ce PC (Ed25519). Elle n'est pas secrète : elle ne \
         donne aucun droit à qui la lit.\n# {}\n{}\n",
        if proto::is_owner_key(pk) {
            "Inscrite dans le jeu : les actes du propriétaire partent signés par elle."
        } else {
            "Pas encore inscrite dans le jeu (proto::OWNER_KEYS) : rien ne change d'ici là."
        },
        crypto::hex(pk)
    )
}

/// (v464) Écrit la clé publique du propriétaire de ce PC dans `dir` (le dossier du jeu), si
/// elle n'y est pas déjà telle quelle.
fn write_owner_public(dir: &std::path::Path, pk: &[u8; 32]) {
    let path = dir.join(OWNER_PUBLIC_FILE);
    let text = owner_public_text(pk);
    if std::fs::read_to_string(&path).ok().as_deref() == Some(text.as_str()) {
        return;
    }
    match std::fs::write(&path, &text) {
        Ok(()) => log::info!("propriétaire : clé publique écrite dans {}", path.display()),
        Err(e) => log::warn!("propriétaire : clé publique pas écrite dans {} ({e})", path.display()),
    }
}

/// (Propriétaire) Crée la clé du propriétaire sur ce PC (`/fps proprio`), si elle n'y est pas
/// déjà. Rend la clé, et si elle vient d'être créée.
pub(crate) fn owner_create() -> anyhow::Result<(minelib_net::ed25519_dalek::SigningKey, bool)> {
    if let Some(k) = owner_key() {
        return Ok((k, false));
    }
    let (path, key) = owner_file().ok_or_else(|| anyhow::anyhow!("dossier des comptes inconnu"))?;
    if path.exists() {
        anyhow::bail!(
            "le fichier de la clé de propriétaire de ce PC ne s'ouvre pas (copié d'une autre \
             machine ?) : rien n'a été remplacé"
        );
    }
    let k = minelib_net::ed25519_dalek::SigningKey::generate(&mut rand::rngs::OsRng);
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(&path, crypto::seal(&key, &k.to_bytes()))?;
    if let Ok(mut c) = OWNER.lock() {
        *c = Some(Some(k.clone()));
    }
    Ok((k, true))
}

/// Clé des fichiers de connexion gardés dans `comptes` à côté de `relay_dir`. `machine` :
/// l'empreinte du matériel (`None` : la clé d'avant, des seuls noms de la session Windows,
/// que quiconque connaît ces noms pouvait refaire sur un autre PC).
fn session_key_of(relay_dir: &std::path::Path, machine: Option<&[u8; 32]>) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut h = Sha256::new();
    h.update(match machine {
        Some(_) => b"minelib/session/v2".as_slice(),
        None => b"minelib/session/v1".as_slice(),
    });
    for var in ["COMPUTERNAME", "USERNAME", "USERDOMAIN", "HOSTNAME", "USER"] {
        h.update(std::env::var(var).unwrap_or_default().as_bytes());
        h.update([0]);
    }
    h.update(relay_dir.to_string_lossy().as_bytes());
    if let Some(m) = machine {
        h.update(m);
    }
    h.finalize().into()
}

// (v425) Les fichiers de connexion de ce PC, lus et écrits comme avant (mêmes chemins, même
// clé), mais aussi hors d'`Accounts` : la connexion automatique les ouvre sur son propre fil
// (`Accounts::auto_login_soon`).

/// Compte gardé sur ce PC pour la connexion automatique, à côté de `relay_dir` (chiffré avec
/// une clé propre à ce PC et à cette session Windows : le fichier copié sur un autre PC ne
/// s'ouvre pas).
fn session_file(relay_dir: &std::path::Path) -> PathBuf {
    relay_dir.with_file_name("comptes").join("session")
}

/// Jeton d'appareil de confiance d'un compte (2FA déjà faite sur ce PC), chiffré comme la
/// session.
fn device_file(relay_dir: &std::path::Path, pseudo: &str) -> PathBuf {
    relay_dir
        .with_file_name("comptes")
        .join(format!("{}.appareil", pseudo.to_lowercase()))
}

/// Coffre du compte gardé sur ce PC (chiffré par le mot de passe).
fn backup_file(relay_dir: &std::path::Path, pseudo: &str) -> PathBuf {
    relay_dir
        .with_file_name("comptes")
        .join(format!("{}.coffre", pseudo.to_lowercase()))
}

/// (v345) Relais officiels (leurs clés) où ce compte a déjà déménagé avec sa double
/// authentification, ou où il l'avait déjà : rien à y refaire.
fn moved_file(relay_dir: &std::path::Path, pseudo: &str) -> PathBuf {
    relay_dir
        .with_file_name("comptes")
        .join(format!("{}.demenage", pseudo.to_lowercase()))
}

/// La clé des fichiers de connexion de ce PC (`session`, `<pseudo>.appareil`) : tirée du
/// matériel de cette machine (`machine_digest`, qui l'attend s'il n'est pas encore lu), des
/// noms de la session Windows et du dossier du jeu. Copiés sur un autre PC, même avec les
/// mêmes noms d'utilisateur et de machine, ces fichiers ne s'ouvrent pas.
fn session_key_in(relay_dir: &std::path::Path) -> [u8; 32] {
    session_key_of(relay_dir, Some(machine_digest()))
}

/// Ouvre un fichier de connexion. Un fichier d'avant (clé sans le matériel) s'ouvre encore
/// une fois : `true`, à réécrire avec la clé d'aujourd'hui.
fn open_login_file(relay_dir: &std::path::Path, sealed: &[u8]) -> Option<(Vec<u8>, bool)> {
    if let Ok(plain) = crypto::open(&session_key_in(relay_dir), sealed) {
        return Some((plain, false));
    }
    let plain = crypto::open(&session_key_of(relay_dir, None), sealed).ok()?;
    Some((plain, true))
}

fn remember_in(relay_dir: &std::path::Path, pseudo: &str, password: &str) {
    let p = session_file(relay_dir);
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let plain = format!("{pseudo}\n{password}");
    let _ = std::fs::write(p, crypto::seal(&session_key_in(relay_dir), plain.as_bytes()));
}

fn remembered_in(relay_dir: &std::path::Path) -> Option<(String, String)> {
    let sealed = std::fs::read(session_file(relay_dir)).ok()?;
    let (plain, old) = open_login_file(relay_dir, &sealed)?;
    let text = String::from_utf8(plain).ok()?;
    let (pseudo, password) = text.split_once('\n')?;
    if old {
        remember_in(relay_dir, pseudo, password);
    }
    Some((pseudo.to_string(), password.to_string()))
}

fn device_in(relay_dir: &std::path::Path, pseudo: &str) -> Option<[u8; 32]> {
    device_for(relay_dir, pseudo, None)
}

/// (v478) Jeton d'appareil de confiance d'un compte pour le relais d'un autre PC (`key`), où le
/// jeu passe pour y rejoindre un monde (`Accounts::go_elsewhere`) : un fichier par relais, à
/// côté de celui du relais du compte (`device_file`). Avant, il n'y en avait qu'un : le code
/// donné chez un ami remplaçait le jeton du relais du compte (le code était redemandé en
/// rentrant, puis de nouveau chez l'ami), et le jeton du relais du compte partait chez l'ami.
fn device_file_for(relay_dir: &std::path::Path, pseudo: &str, key: &[u8; 32]) -> PathBuf {
    relay_dir.with_file_name("comptes").join(format!(
        "{}.appareil-{}",
        pseudo.to_lowercase(),
        crypto::hex(&key[..16])
    ))
}

/// Le jeton d'appareil de confiance gardé sur ce PC pour le relais du compte (`key` : `None`),
/// ou (v478) pour le relais d'un autre PC : seulement le sien, jamais celui du relais du compte.
fn device_for(relay_dir: &std::path::Path, pseudo: &str, key: Option<&[u8; 32]>) -> Option<[u8; 32]> {
    let path = match key {
        Some(k) => device_file_for(relay_dir, pseudo, k),
        None => device_file(relay_dir, pseudo),
    };
    let sealed = std::fs::read(&path).ok()?;
    let (plain, old) = open_login_file(relay_dir, &sealed)?;
    if old {
        if let Ok(token) = <[u8; 32]>::try_from(plain.as_slice()) {
            keep_device_for(relay_dir, pseudo, key, &token);
        }
    }
    plain.try_into().ok()
}

fn keep_device_for(relay_dir: &std::path::Path, pseudo: &str, key: Option<&[u8; 32]>, token: &[u8; 32]) {
    let p = match key {
        Some(k) => device_file_for(relay_dir, pseudo, k),
        None => device_file(relay_dir, pseudo),
    };
    if let Some(d) = p.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let _ = std::fs::write(p, crypto::seal(&session_key_in(relay_dir), token));
}

/// (v345) Ce que le relais de ce PC garde de ce compte, pour qu'il déménage entier (2FA
/// comprise) vers un relais officiel où il n'a pas déjà déménagé. (v522) Et vers tout relais où
/// il est recopié, ou qui n'a pas sa double authentification : le client la lui apporte
/// (`minelib_net::client::MoveHome`). Seulement si ce PC tient le compte avec sa double
/// authentification.
fn move_home_in(relay_dir: &std::path::Path, pseudo: &str) -> Option<minelib_net::client::MoveHome> {
    let done = std::fs::read_to_string(moved_file(relay_dir, pseudo)).unwrap_or_default();
    let official: Vec<[u8; 32]> = minelib_p2p::official()
        .iter()
        .map(|a| a.noise)
        .filter(|k| !done.lines().any(|l| l.trim() == crypto::hex(k)))
        .collect();
    let export = minelib_relay::export_account(relay_dir, pseudo)?;
    Some(minelib_net::client::MoveHome {
        totp: export.totp?,
        devices: export.devices,
        official,
        relay: minelib_relay::public_key(relay_dir)?,
    })
}

/// (v425) Ce qu'il faut pour la connexion automatique, lu sur ce PC : ce que lisait
/// `Accounts::auto_login` sur le fil des images (compte gardé, coffre, jeton d'appareil,
/// déménagement), désormais lisible sur un autre fil.
struct AutoLogin {
    pseudo: String,
    password: String,
    backup: Option<Vec<u8>>,
    device: Option<[u8; 32]>,
    home: Option<minelib_net::client::MoveHome>,
}

impl AutoLogin {
    /// Attend l'empreinte du PC si elle n'est pas encore lue. `None` : rien de gardé, ou un
    /// fichier qui ne s'ouvre pas sur ce PC.
    fn read(relay_dir: &std::path::Path) -> Option<Self> {
        let (pseudo, password) = remembered_in(relay_dir)?;
        Some(Self {
            backup: std::fs::read(backup_file(relay_dir, &pseudo)).ok(),
            device: device_in(relay_dir, &pseudo),
            home: move_home_in(relay_dir, &pseudo),
            pseudo,
            password,
        })
    }

    /// La demande de connexion, la même que celle d'`Accounts::auto_login`.
    fn login(&self) -> Cmd {
        Cmd::Login {
            pseudo: self.pseudo.clone(),
            password: self.password.clone(),
            totp: None,
            backup: self.backup.clone(),
            device: self.device,
        }
    }
}

/// (v341) Le lien avec le relais du monde passe-t-il par TURN ? Faux sans tunnel (relais
/// de ce PC, du réseau local).
pub(crate) fn world_link_turn() -> bool {
    let Some(ad) = CHOSEN.lock().unwrap().clone() else {
        return false;
    };
    minelib_p2p::node_on_turn(ad.node) == Some(true)
}

/// Nœud iroh du jeu (un seul, gardé pour la durée du jeu). Son identité est gardée à côté
/// du dossier du relais (`noeud.key`) : la même à chaque lancement.
fn node(dir: &std::path::Path) -> Option<&'static minelib_p2p::Node> {
    p2p_node(dir)
}

/// Nœud iroh du jeu (voir `node`), pour les relais de région.
pub(crate) fn p2p_node(dir: &std::path::Path) -> Option<&'static minelib_p2p::Node> {
    static NODE: std::sync::OnceLock<Option<minelib_p2p::Node>> = std::sync::OnceLock::new();
    NODE.get_or_init(|| {
        let path = dir.with_file_name("noeud.key");
        let secret: [u8; 32] = std::fs::read(&path)
            .ok()
            .and_then(|b| b.try_into().ok())
            .unwrap_or_else(|| {
                let k: [u8; 32] = minelib_net::transport::generate_static().0;
                let _ = std::fs::write(&path, k);
                k
            });
        // (v313) Anonyme : plus de lien direct, donc plus d'adresse IP montrée à l'hôte d'un
        // relais ni aux joueurs qu'on sert (sauf `hote_direct=true`).
        match minelib_p2p::Node::start_game(secret) {
            Ok(n) => {
                // (v352) Les cartes qu'il a, servies aux autres joueurs ; celles qu'il
                // demande, prises à tous ceux qui les ont.
                let limits = minelib_p2p::cartes::game_limits();
                if limits.place > 0 {
                    match n.share_maps(&dir.with_file_name("cartes_partagees"), limits) {
                        Ok(c) => minelib_net::cartes::set(Some(c)),
                        Err(e) => log::warn!("cartes partagées : {e:#}"),
                    }
                }
                Some(n)
            }
            Err(e) => {
                log::warn!("iroh : {e:#}");
                None
            }
        }
    })
    .as_ref()
}

/// (v279) Relais retenus au plus sur ce PC (`relais_connus`, à côté de `relais_connu`).
const KNOWN_MAX: usize = 8;

/// (v279) Relais où ce PC a déjà ouvert un compte ou s'y est connecté, le dernier d'abord.
/// Ils sont joints directement à chaque lancement (leur nœud iroh et leur clé suffisent),
/// avant la liste du DHT et quoi qu'elle dise : la fausser ou la bloquer ne coupe plus un
/// joueur de son relais.
fn known_relays(dir: &std::path::Path) -> Vec<minelib_p2p::Ad> {
    std::fs::read_to_string(dir.with_file_name("relais_connus"))
        .map(|t| minelib_p2p::parse_relays(&t))
        .unwrap_or_default()
}

/// (v426) Au bout de ce temps sans réponse, un relais déjà utilisé n'est plus attendu au
/// lancement : il est toujours essayé, sans l'attendre, et redevient attendu dès qu'il répond
/// (« oublier les relais morts », Viendax, 30 novembre ; chez lui, deux relais déjà utilisés
/// éteints faisaient attendre 4 à 6,7 s à chaque lancement).
const SILENT_FORGET_S: u64 = 3 * 24 * 3600;

/// (v426) Relais déjà utilisés qui ne répondent plus (`relais_connus_muets`, à côté de
/// `relais_connus`) : leur nœud iroh, et depuis quand (s, époque Unix). Un relais en sort dès
/// qu'il répond.
fn silent_relays(dir: &std::path::Path) -> Vec<([u8; 32], u64)> {
    std::fs::read_to_string(dir.with_file_name("relais_connus_muets"))
        .map(|t| {
            t.lines()
                .filter_map(|l| {
                    let (node, since) = l.trim().split_once(' ')?;
                    let node: [u8; 32] = crypto::unhex(node)?.try_into().ok()?;
                    Some((node, since.trim().parse().ok()?))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// (v426) Les relais déjà utilisés qui ne répondent plus depuis `SILENT_FORGET_S`, au moment
/// `now`.
fn long_silent(dir: &std::path::Path, now: u64) -> Vec<[u8; 32]> {
    silent_relays(dir)
        .into_iter()
        .filter(|&(_, since)| now.saturating_sub(since) >= SILENT_FORGET_S)
        .map(|(node, _)| node)
        .collect()
}

/// (v426) Un seul fil à la fois écrit `relais_connus_muets` (chaque relais essayé a le sien).
static SILENT_FILE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// (v426) Le relais `node` a répondu (`answered`) ou non, au moment `now` : retenu pour
/// `silent_relays`, seulement s'il fait partie des relais déjà utilisés. Le premier silence
/// compte (un relais muet depuis trois jours le reste, même essayé chaque jour).
fn note_relay_answer(dir: &std::path::Path, node: [u8; 32], answered: bool, now: u64) {
    let _one = SILENT_FILE.lock().unwrap_or_else(|e| e.into_inner());
    let known: Vec<[u8; 32]> = known_relays(dir).iter().map(|a| a.node).collect();
    let mut list = silent_relays(dir);
    let before = list.clone();
    list.retain(|(n, _)| known.contains(n) && !(answered && *n == node));
    if !answered && known.contains(&node) && !list.iter().any(|(n, _)| *n == node) {
        list.push((node, now));
    }
    if list == before {
        return;
    }
    let text: String = list
        .iter()
        .map(|(n, since)| format!("{} {since}\n", crypto::hex(n)))
        .collect();
    let _ = std::fs::write(dir.with_file_name("relais_connus_muets"), text);
}

/// Le relais joint par le tunnel iroh à ce lancement (pour le retenir si le compte s'y
/// connecte : voir `remember_relay`).
static CHOSEN: std::sync::Mutex<Option<minelib_p2p::Ad>> = std::sync::Mutex::new(None);

/// (v298) Le relais que ce PC est devenu, faute d'en trouver un (pour l'invitation).
static OWN: std::sync::Mutex<Option<minelib_p2p::Ad>> = std::sync::Mutex::new(None);

/// (v298) Relais des invitations reçues (`invitation=` dans `options.txt`).
static INVITED: std::sync::Mutex<Vec<minelib_p2p::Ad>> = std::sync::Mutex::new(Vec::new());

/// (v298) Invitation reçue d'un ami : la ligne de son fichier `invitation.txt` (nœud et clé
/// de son relais, puis son nom). Ce relais est joint directement à chaque lancement, avant
/// les relais déjà utilisés et sans la liste du DHT : un joueur tout neuf, qui n'a encore
/// joué nulle part, ne dépend plus de cette liste ouverte à tous, que n'importe qui peut
/// fausser.
pub fn set_invitation(text: &str) {
    *INVITED.lock().unwrap() = minelib_p2p::parse_relays(text);
}

/// (v298) Écrit `invitation.txt` à côté des options : la ligne à donner à un ami pour qu'il
/// rejoigne le relais où ce compte vient de se connecter (celui de ce PC s'il en est un).
fn write_invitation(dir: &std::path::Path) {
    let ad = CHOSEN
        .lock()
        .unwrap()
        .clone()
        .or_else(|| OWN.lock().unwrap().clone());
    let Some(ad) = ad else {
        return;
    };
    let text = format!(
        "# Invitation Minelib : pour qu'un ami rejoigne ton relais sans passer par la liste\n\
         # publique des relais (ouverte à tous, donc falsifiable).\n\
         # Il ajoute cette ligne à son fichier options.txt :\n\
         invitation={}",
        minelib_p2p::format_relays(&[ad])
    );
    let path = dir.with_file_name("invitation.txt");
    if std::fs::read_to_string(&path).ok().as_deref() != Some(text.as_str()) {
        let _ = std::fs::write(path, text);
    }
}

/// (v279) Le compte vient de se connecter au relais choisi à ce lancement : il est retenu,
/// en tête. Seulement à ce moment-là : pour connecter un compte il faut rendre son coffre,
/// que seul son vrai relais détient ; un faux relais glissé dans la liste du DHT qui se
/// contente de répondre n'entre donc jamais ici.
fn remember_relay(dir: &std::path::Path) {
    let Some(ad) = CHOSEN.lock().unwrap().clone() else {
        return;
    };
    let mut list = known_relays(dir);
    if list.first().is_some_and(|a| a.node == ad.node && a.noise == ad.noise) {
        return;
    }
    list.retain(|a| a.node != ad.node);
    list.insert(0, ad);
    list.truncate(KNOWN_MAX);
    let _ = std::fs::write(
        dir.with_file_name("relais_connus"),
        minelib_p2p::format_relays(&list),
    );
}

/// (v279) Relais à joindre sans le DHT : les officiels (compilés dans le jeu), puis ceux
/// déjà utilisés ; ni soi-même, ni ceux déjà essayés sans succès à ce lancement.
fn pinned_relays(
    dir: &std::path::Path,
    me: [u8; 32],
    mine: Option<[u8; 32]>,
    failed: &[[u8; 32]],
) -> Vec<minelib_p2p::Ad> {
    let mut list = minelib_p2p::official();
    // (v298) Puis les invitations reçues, puis les relais déjà utilisés.
    let invited = INVITED.lock().unwrap().clone();
    for a in invited.into_iter().chain(known_relays(dir)) {
        if !list.iter().any(|o| o.node == a.node) {
            list.push(a);
        }
    }
    list.retain(|a| a.node != me && Some(a.noise) != mine && !failed.contains(&a.node));
    list
}

/// Relais du DHT qui répond vraiment : chaque candidat est essayé en même temps (tunnel
/// iroh, puis poignée de main chiffrée avec la clé annoncée), le premier qui répond est
/// pris, le relais déjà connu d'abord s'il répond aussi vite. Un relais éteint dont
/// l'annonce traîne encore est écarté en quelques secondes, sans erreur pour le joueur.
/// (v426) Ce que chacun a fait (répondu ou non) est retenu pour les relais déjà utilisés
/// (`note_relay_answer`, dans `dir`), même s'il répond après que le jeu a choisi.
fn reachable_relay(
    node: &'static minelib_p2p::Node,
    ads: Vec<minelib_p2p::Ad>,
    known: Option<[u8; 32]>,
    dir: &std::path::Path,
) -> Option<(SocketAddr, minelib_p2p::Ad)> {
    const WAIT: Duration = Duration::from_secs(4);
    if ads.is_empty() {
        return None;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let n = ads.len();
    for ad in ads {
        let tx = tx.clone();
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            // (v314) Il doit aussi parler le protocole de ce jeu : un relais resté dans une
            // autre version est écarté ici, pas découvert après coup.
            let mut other_version = false;
            let found = node.tunnel_checked(ad.node, WAIT).ok().filter(|addr| {
                match minelib_net::client::probe(&addr.to_string(), WAIT) {
                    Ok((key, same)) if key == ad.noise => {
                        other_version = !same;
                        same
                    }
                    _ => false,
                }
            });
            if other_version {
                log::info!(
                    "relais « {} » (nœud {}) d'une autre version du jeu : écarté",
                    ad.name,
                    crypto::hex(&ad.node[..8])
                );
            } else if found.is_none() {
                log::info!(
                    "relais « {} » de la liste injoignable (nœud {}) : écarté",
                    ad.name,
                    crypto::hex(&ad.node[..8])
                );
            }
            // (Une autre version du jeu répond : il n'est pas muet.)
            note_relay_answer(
                &dir,
                ad.node,
                found.is_some() || other_version,
                minelib_p2p::now(),
            );
            let _ = tx.send(found.map(|a| (a, ad)));
        });
    }
    drop(tx);
    let end = std::time::Instant::now() + WAIT + WAIT + Duration::from_secs(1);
    let mut first: Option<(SocketAddr, minelib_p2p::Ad)> = None;
    let mut first_at = std::time::Instant::now();
    for _ in 0..n {
        // Un relais a répondu : on laisse 300 ms au relais connu pour répondre aussi.
        let limit = match &first {
            Some(_) => first_at + Duration::from_millis(300),
            None => end,
        };
        let left = limit.saturating_duration_since(std::time::Instant::now());
        match rx.recv_timeout(left) {
            Ok(Some(r)) => {
                if Some(r.1.noise) == known {
                    return Some(r);
                }
                if first.is_none() {
                    first_at = std::time::Instant::now();
                    first = Some(r);
                }
            }
            Ok(None) => {}
            Err(_) => break,
        }
    }
    first
}

/// Relais de la liste du DHT à essayer : ni un relais déjà essayé sans succès (`failed`), ni
/// soi-même (ce nœud, ou une ancienne annonce de ce PC, reconnue à la clé `mine` de son
/// propre relais), ni (v426) un relais déjà joint directement (`pinned`) ; quatre au plus.
fn listed_candidates(
    list: Vec<minelib_p2p::Ad>,
    failed: &[[u8; 32]],
    me: [u8; 32],
    mine: Option<[u8; 32]>,
    pinned: &[[u8; 32]],
) -> Vec<minelib_p2p::Ad> {
    list.into_iter()
        .filter(|a| {
            !failed.contains(&a.node)
                && a.node != me
                && Some(a.noise) != mine
                && !pinned.contains(&a.node)
        })
        .take(4)
        .collect()
}

/// (v409) Attente d'un relais sur ce PC (voir `auto_relay`).
const LOCAL_RELAY_WAIT: Duration = Duration::from_millis(100);

/// Trouve un relais sans réglage : sur ce PC, sur le réseau local, puis dans le DHT de
/// BitTorrent (par un tunnel iroh) ; sinon ce PC devient le relais (visible du réseau
/// local et inscrit dans le DHT). Le réseau local et le DHT sont interrogés en même
/// temps, et un relais n'est retenu que s'il répond : jamais d'erreur « relais
/// injoignable » à cause d'une vieille annonce.
///
/// (v427) **Un PC dont le relais garde des mondes le redevient**, sans chercher d'autre
/// relais : avant, celui qui se lançait après un autre PC de la maison rejoignait le relais
/// de cet autre PC, et ses propres mondes, gardés par son relais à lui, n'étaient plus servis
/// par personne (« je vois plus mon monde en multi », Viendax, 30 novembre). Les mondes des
/// autres relais restent dans la liste (relais fédérés, et en mode local ceux du réseau
/// local). Le réseau local n'est écouté qu'en mode local (`minelib_net::lan::enabled`).
fn auto_relay(
    dir: &std::path::Path,
    failed: &mut Vec<[u8; 32]>,
) -> anyhow::Result<(String, Option<[u8; 32]>)> {
    let t0 = std::time::Instant::now();
    *CHOSEN.lock().unwrap() = None;
    let port = minelib_net::DEFAULT_PORT;
    let local = SocketAddr::from(([127, 0, 0, 1], port));
    // (v427) Mondes gardés par le relais de ce PC (lu dans son dossier, sans le lancer).
    let home = minelib_relay::kept_worlds(dir);
    // (v409) L'écoute du réseau local (elle ne fait qu'écouter les annonces) part avant
    // l'essai sur ce PC : ses 1,2 s courent pendant ce temps. (v427) Seulement en mode local,
    // et pas pour un PC qui redevient son relais.
    let (lan_tx, lan_rx) = std::sync::mpsc::channel();
    if home == 0 && minelib_net::lan::enabled() {
        std::thread::spawn(move || {
            let _ = lan_tx.send(minelib_net::lan::discover(Duration::from_millis(1200)));
        });
    } else {
        drop(lan_tx);
    }
    // Un relais qui écoute sur ce PC accepte la connexion tout de suite ; quand il n'y en a
    // pas, Windows met une à deux secondes à le dire : 100 ms suffisent (300 avant, perdues
    // à chaque lancement sans relais sur ce PC).
    if TcpStream::connect_timeout(&local, LOCAL_RELAY_WAIT).is_ok() {
        return Ok((local.to_string(), None));
    }
    if home > 0 {
        log::info!(
            "le relais de ce PC garde {home} monde{} : ce PC le redevient, sans en chercher un \
             autre",
            if home > 1 { "s" } else { "" }
        );
        return become_relay(dir, t0);
    }
    // Réseau local et DHT en même temps.
    let (dht_tx, dht_rx) = std::sync::mpsc::channel();
    let dir2 = dir.to_path_buf();
    std::thread::spawn(move || {
        let node = node(&dir2);
        let list = minelib_p2p::find_relays();
        let _ = dht_tx.send((node, list));
    });
    // (v279) En même temps, sans attendre le DHT : les relais officiels et ceux où l'on a
    // déjà joué, joints directement.
    let (pin_tx, pin_rx) = std::sync::mpsc::channel();
    let (dir2, tried) = (dir.to_path_buf(), failed.clone());
    std::thread::spawn(move || {
        let hit = node(&dir2).and_then(|n| {
            let mine = minelib_relay::public_key(&dir2);
            let pinned = pinned_relays(&dir2, n.id(), mine, &tried);
            reachable_relay(n, pinned, None, &dir2)
        });
        let _ = pin_tx.send(hit);
    });
    // (v426) Les relais joints directement qu'on attend : pas les relais déjà utilisés qui ne
    // répondent plus depuis trois jours (`long_silent`). Ceux-là sont quand même essayés
    // (ci-dessus), à chaque lancement, et redeviennent attendus dès qu'ils répondent ; la
    // liste du DHT, elle, ne les attend pas.
    let silent = long_silent(dir, minelib_p2p::now());
    let mut wait_pinned = pinned_relays(dir, [0; 32], minelib_relay::public_key(dir), failed)
        .iter()
        .any(|a| !silent.contains(&a.node));
    if let Ok(Some((lan, key))) = lan_rx.recv() {
        // (v314) Sauf s'il est d'une autre version du jeu (il répond, mais pas à notre
        // bonjour) : on cherche plus loin.
        let other = matches!(
            minelib_net::client::probe(&lan.to_string(), Duration::from_secs(2)),
            Ok((_, false))
        );
        if other {
            log::info!("relais du réseau local ({lan}) d'une autre version du jeu : écarté");
        } else {
            log::info!("relais trouvé sur le réseau local : {lan}");
            return Ok((lan.to_string(), Some(key)));
        }
    }
    // Un relais officiel ou déjà utilisé a 2,5 s pour répondre (le temps que met le DHT) :
    // s'il répond, la liste du DHT ne sert pas.
    let pinned = |wait: Duration| -> Option<(String, Option<[u8; 32]>)> {
        let (addr, ad) = pin_rx.recv_timeout(wait).ok().flatten()?;
        log::info!(
            "relais « {} » déjà connu joint directement (nœud {}), en {:.1} s",
            ad.name,
            crypto::hex(&ad.node[..8]),
            t0.elapsed().as_secs_f32()
        );
        let key = ad.noise;
        *CHOSEN.lock().unwrap() = Some(ad);
        Some((addr.to_string(), Some(key)))
    };
    let first_wait = if wait_pinned {
        Duration::from_millis(2500).saturating_sub(t0.elapsed())
    } else {
        Duration::ZERO
    };
    if let Some(found) = pinned(first_wait) {
        return Ok(found);
    }
    // Le DHT répond en 2 à 3 secondes ; au-delà (réseau filtré), on fait sans.
    let left = Duration::from_secs(6).saturating_sub(t0.elapsed());
    let (found, list) = match dht_rx.recv_timeout(left) {
        Ok((n, Ok(list))) => (n, list),
        Ok((n, Err(e))) => {
            log::warn!("liste des relais : {e:#}");
            (n, Vec::new())
        }
        Err(_) => {
            log::warn!("liste des relais : pas de réponse à temps");
            (None, Vec::new())
        }
    };
    if let Some(node) = found {
        // Le relais où l'on jouait déjà passe avant les autres : la date d'un relais n'est
        // que ce qu'il annonce, un faux relais pourrait se dire plus vieux que tous pour
        // attirer les joueurs.
        let known_path = dir.with_file_name("relais_connu");
        let known: Option<[u8; 32]> = std::fs::read_to_string(&known_path)
            .ok()
            .and_then(|t| crypto::unhex(t.trim()))
            .and_then(|v| v.try_into().ok());
        // Ni un relais déjà essayé sans succès, ni soi-même : ce nœud, ou une ancienne
        // annonce de ce PC (reconnue à la clé de son propre relais).
        let mine = minelib_relay::public_key(dir);
        // (v426) Ni un relais que le fil des relais connus essaie déjà (ci-dessus) : il n'est
        // pas essayé une seconde fois par la liste (chez Viendax, le même relais éteint faisait
        // attendre 4 s de plus). Annoncé dans la liste (il y était il y a moins d'une
        // demi-heure), il est attendu, même muet depuis longtemps.
        let pinned_nodes: Vec<[u8; 32]> = pinned_relays(dir, node.id(), mine, failed)
            .iter()
            .map(|a| a.node)
            .collect();
        wait_pinned |= list.iter().any(|a| pinned_nodes.contains(&a.node));
        let ads = listed_candidates(list, failed, node.id(), mine, &pinned_nodes);
        for a in &ads {
            failed.push(a.node);
        }
        // (v279) Un relais officiel ou déjà utilisé qui répond pendant qu'on essaie ceux
        // de la liste passe avant eux.
        let listed = reachable_relay(node, ads, known, dir);
        let last_wait = if wait_pinned {
            Duration::from_millis(1500)
        } else {
            Duration::ZERO
        };
        if let Some(found) = pinned(last_wait) {
            return Ok(found);
        }
        if let Some((addr, ad)) = listed {
            log::info!(
                "relais « {} » trouvé dans la liste des relais (nœud {}), en {:.1} s",
                ad.name,
                crypto::hex(&ad.node[..8]),
                t0.elapsed().as_secs_f32()
            );
            if known.is_none() {
                let _ = std::fs::write(&known_path, crypto::hex(&ad.noise));
            }
            let key = ad.noise;
            *CHOSEN.lock().unwrap() = Some(ad);
            return Ok((addr.to_string(), Some(key)));
        }
    }
    // Personne : ce PC devient le relais.
    become_relay(dir, t0)
}

/// (v427) Le relais que ce jeu est devenu (adresse locale, clé) : un nouvel appel de
/// `auto_relay` (connexion perdue puis refaite) le retrouve au lieu d'en lancer un second sur
/// le même dossier. Un PC qui redevient son relais à chaque fois rendait ce cas courant.
static BECAME: std::sync::Mutex<Option<(SocketAddr, [u8; 32])>> = std::sync::Mutex::new(None);

/// (v450) Le relais que ce jeu a lancé en devenant le relais de ce PC (`become_relay` : le
/// mode « auto », celui de tout le monde). Le jeu lui parle sans passer par une connexion :
/// c'est à lui qu'il dit pour quels amis le joueur accepte une liaison directe. (Avant, seul
/// le relais « intégré » — adresse du relais réglée à la main — était gardé en main.)
static BECAME_RELAY: std::sync::Mutex<Option<std::sync::Arc<minelib_relay::Handle>>> =
    std::sync::Mutex::new(None);

/// Ce PC devient le relais (`auto_relay`), visible du réseau local en mode local et inscrit
/// dans le DHT ; renvoie de quoi s'y connecter.
fn become_relay(
    dir: &std::path::Path,
    t0: std::time::Instant,
) -> anyhow::Result<(String, Option<[u8; 32]>)> {
    let running = *BECAME.lock().unwrap();
    if let Some((addr, key)) = running {
        if TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok() {
            return Ok((addr.to_string(), Some(key)));
        }
    }
    let port = minelib_net::DEFAULT_PORT;
    // (v429) En mode réseau, le relais n'écoute que sur ce PC (127.0.0.1) : le jeu de ce PC
    // le joint en local, tous les autres par le nœud du jeu (tunnels, sans adresse IP). Avant,
    // il écoutait sur toutes les cartes réseau du PC : un appareil de la maison qui
    // connaissait son adresse pouvait le joindre en direct, même sans annonce. En mode local,
    // comme avant (les PC de la maison le joignent en direct).
    let lan = minelib_net::lan::enabled();
    let host = if lan { "0.0.0.0" } else { "127.0.0.1" };
    let h = minelib_relay::start(minelib_relay::Config {
        dir: dir.to_path_buf(),
        bind: format!("{host}:{port}"),
        pow_bits: 20,
        name: "Relais d'un joueur".into(),
    })
    .or_else(|_| {
        minelib_relay::start(minelib_relay::Config {
            dir: dir.to_path_buf(),
            bind: format!("{host}:0"),
            pow_bits: 20,
            name: "Relais d'un joueur".into(),
        })
    })?;
    log::info!(
        "ce PC devient le relais ({}), après {:.1} s de recherche",
        h.addr,
        t0.elapsed().as_secs_f32()
    );
    let h = std::sync::Arc::new(h);
    *BECAME_RELAY.lock().unwrap() = Some(h.clone());
    // (v427) L'annonce ne part qu'en mode local (`minelib_net::lan::announce`). (v429) Et
    // seulement pour un relais joignable du réseau local (mode local choisi au lancement).
    if lan {
        minelib_net::lan::announce(h.addr.port(), h.public);
    }
    let mine = SocketAddr::from(([127, 0, 0, 1], h.addr.port()));
    let public = h.public;
    *BECAME.lock().unwrap() = Some((mine, public));
    // Joignable de partout (tunnel iroh) et inscrit dans le DHT : en tâche de fond, le
    // joueur est connecté à son relais sans attendre.
    let dir = dir.to_path_buf();
    std::thread::spawn(move || {
        let Some(node) = node(&dir) else { return };
        node.serve(mine);
        // (v320) Ses joueurs y viennent ensuite par des passeurs.
        h.set_own_node(node.id());
        // (v352) Le nœud du jeu sert aussi les cartes de son relais.
        if let Some(c) = node.cartes() {
            h.share_maps(c);
        }
        // Pseudos uniques avec les autres relais du DHT. (v427) Et avec ceux que ce PC
        // connaît sans la liste du DHT (officiels, invitations, relais où l'on a joué : l'autre
        // PC de la maison) : leurs mondes sont dans la liste, même quand le DHT ne les donne
        // pas.
        let mut extra = pinned_relays(&dir, node.id(), Some(public), &[]);
        extra.extend(far_relays(&dir));
        h.set_whois(minelib_relay::federated_whois_with(
            node,
            public,
            extra.clone(),
        ));
        h.set_peer_servers(minelib_relay::federated_servers_with(node, public, extra));
        // (v434) Et les mondes à liste d'invités des autres relais, pour qui y est invité.
        h.set_peer_guests(minelib_relay::federated_guests(public));
        // (v446) File commune des parties FPS : avant d'envoyer son joueur dans la partie en
        // attente d'un autre relais, ce relais lui demande, par un tunnel, si elle attend
        // toujours.
        h.set_waiting(minelib_relay::federated_waiting(node));
        let ad = minelib_p2p::Ad {
            node: node.id(),
            noise: public,
            name: "Relais d'un joueur".into(),
            since: minelib_p2p::now(),
            seen: minelib_p2p::now(),
        };
        *OWN.lock().unwrap() = Some(ad.clone());
        minelib_p2p::publish(ad);
    });
    Ok((mine.to_string(), Some(public)))
}

/// (v446) Visite en cours sur le relais d'une partie de la file commune (`Accounts::visit`).
struct Visit {
    relay_key: [u8; 32],
    relay_name: String,
    /// Entré dans la partie (sinon : en train d'y entrer).
    joined: bool,
    /// Le skin du joueur est à donner au relais visité (une fois, dès qu'il est entré) :
    /// `take_visit_skin`.
    skin_due: bool,
}

/// (v446) Ce qu'un visiteur dit au relais de sa partie : de quoi la jouer, et rien d'autre
/// (le relais refuse le reste : `Request::VisitorLogin`).
fn visitor_cmd(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::Leave
            | Cmd::Famille(_)
            | Cmd::RoomStarted(_)
            | Cmd::RoomPaused(_)
            | Cmd::Report(_)
            | Cmd::Unreport(_)
            | Cmd::MapReport
            | Cmd::Vote { .. }
            | Cmd::MatchResult(_)
            | Cmd::FastWant(_)
            | Cmd::SkinGet(_)
            | Cmd::SkinPut(_)
            | Cmd::DownloadMap(_)
            | Cmd::Patience(_)
    )
}

/// (v446) Les joueurs signalés gardés dans ce fichier (un pseudo par ligne, en minuscules).
fn read_avoids(path: &std::path::Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_ascii_lowercase())
        .filter(|l| !l.is_empty())
        .collect();
    v.dedup();
    let trop = v.len().saturating_sub(minelib_net::proto::AVOIDS_MAX);
    v.drain(..trop);
    v
}

/// Compte connecté.
#[derive(Clone, Debug)]
pub struct Account {
    pub pseudo: String,
    /// Empreinte de la clé du compte (vérifier qu'on parle du même compte).
    pub fingerprint: String,
    pub totp: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    /// Accueil : se connecter, créer un compte ou jouer hors ligne.
    Welcome,
    Login,
    Register,
    /// Compte connecté : double authentification, déconnexion.
    Profile,
    TotpSetup,
    TotpDisable,
    /// (Secours) La clé de secours qui vient d'être donnée (montrée une fois).
    Recovery,
    /// (Secours) En demander une nouvelle (code de la double authentification).
    RecoveryNew,
    /// (Secours) Retrouver son compte avec sa clé de secours.
    Recover,
}

/// Ce que l'écran demande au jeu.
pub enum Outcome {
    None,
    Goto(Page),
    /// Connecté (ou hors ligne) : on quitte les écrans de compte.
    Leave,
}

/// (v325) Ses propres mondes (ceux que `me` a créés) en tête de la liste des serveurs, le
/// plus récemment actif d'abord ; les autres gardent l'ordre du relais (le relais d'ici
/// le fait déjà pour les siens : ici, ceux des relais fédérés aussi).
pub fn own_first(list: &mut [ServerEntry], me: &str) {
    let mine = |e: &ServerEntry| !me.is_empty() && e.creator.eq_ignore_ascii_case(me);
    list.sort_by(|a, b| match (mine(a), mine(b)) {
        (true, true) => b.active.cmp(&a.active),
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (false, false) => std::cmp::Ordering::Equal,
    });
}

/// (v427) Mode local : les parties (`kind` 0) ou les mondes (1) des relais entendus sur le
/// réseau local, sauf ceux de `skip`, demandés à chacun en même temps et en direct.
/// (v525) `relay_dir` : le dossier du relais de ce jeu, au nom duquel les clés de signature sont
/// échangées avec chaque relais qui répond (`cles_relais`, une fois par lancement).
fn lan_servers(kind: u8, skip: &[[u8; 32]], relay_dir: PathBuf) -> Vec<ServerEntry> {
    let found = minelib_net::lan::discover_all(Duration::from_millis(2300), skip);
    let (tx, rx) = std::sync::mpsc::channel();
    let n = found.len();
    for (addr, key) in found {
        let tx = tx.clone();
        let relay_dir = relay_dir.clone();
        std::thread::spawn(move || {
            let lue = minelib_net::client::peer_servers(&addr.to_string(), key, kind);
            let repond = lue.is_ok();
            let _ = tx.send(mark_lan(lue.unwrap_or_default(), addr, key));
            // (Après sa liste : la liste n'attend pas l'échange des clés.)
            if repond {
                crate::cles_relais::demander_ici(&relay_dir, None, &addr.to_string(), key);
            }
        });
    }
    drop(tx);
    let end = std::time::Instant::now() + Duration::from_secs(8);
    let mut all = Vec::new();
    for _ in 0..n {
        match rx.recv_timeout(end.saturating_duration_since(std::time::Instant::now())) {
            Ok(list) => all.extend(list),
            Err(_) => break,
        }
    }
    all
}

/// (v427) Les parties et mondes d'un relais du réseau local, avec de quoi le joindre en
/// direct : son adresse locale et sa clé (pas de nœud : on n'y passe pas par le réseau).
fn mark_lan(list: Vec<ServerEntry>, addr: SocketAddr, key: [u8; 32]) -> Vec<ServerEntry> {
    list.into_iter()
        .map(|mut e| {
            e.relay_node = [0; 32];
            e.relay_key = key;
            e.relay_addr = addr.to_string();
            e
        })
        .collect()
}

/// (v427) Ajoute à la liste du relais celles des relais du réseau local (`lan`) : celles d'un
/// même relais arrivées aussi par le réseau (relais fédérés) sont remplacées par celles-ci,
/// jointes en direct. (Seules les entrées du réseau local ont une adresse : le relais n'en
/// donne jamais.)
fn merge_lan(list: &mut Vec<ServerEntry>, lan: &[ServerEntry]) {
    let keys: Vec<[u8; 32]> = lan.iter().map(|e| e.relay_key).collect();
    // (Le nœud d'un relais connu aussi par le réseau reste : s'il ne répond pas en direct, on
    // le joint par le réseau.)
    let nodes: std::collections::HashMap<[u8; 32], [u8; 32]> = list
        .iter()
        .filter(|e| e.elsewhere() && e.relay_node != [0; 32])
        .map(|e| (e.relay_key, e.relay_node))
        .collect();
    list.retain(|e| !e.elsewhere() || (e.relay_addr.is_empty() && !keys.contains(&e.relay_key)));
    list.extend(lan.iter().cloned().map(|mut e| {
        if let Some(n) = nodes.get(&e.relay_key) {
            e.relay_node = *n;
        }
        e
    }));
}

/// (v427) Mondes d'un autre relais vus dans la liste, gardés sur ce PC (`mondes_ailleurs.json`) :
/// quand ce relais ne répond plus (l'autre PC de la maison éteint, ou son jeu fermé), ses
/// mondes restent dans la liste, marqués injoignables, au lieu de disparaître (« même si
/// Foxy est plus connecté je dois pouvoir voir son monde dans la liste », Viendax).
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub(crate) struct FarRelay {
    key: [u8; 32],
    /// Dernière fois qu'il était dans la liste (secondes depuis 1970).
    seen: u64,
    worlds: Vec<ServerEntry>,
    /// (v434) Ceux de ses mondes qui sont à liste d'invités (leur clé) : ils ne s'ouvrent que
    /// sur ce relais, jamais depuis le dépôt.
    #[serde(default)]
    guests: Vec<String>,
    /// (v442) L'heure de la liste de ses mondes publics lue au dépôt et déjà prise en compte
    /// (`merge_stored` ; 0 : aucune).
    #[serde(default)]
    listed: u64,
}

/// (v427) Les relais dont ce PC a déjà vu les mondes (`FarRelay`, par le réseau) : le relais
/// de ce PC les interroge aussi pour la liste, même quand la liste du DHT ne les donne pas.
/// (Ceux du réseau local seulement n'ont pas de nœud : pas ici.)
fn far_relays(dir: &std::path::Path) -> Vec<minelib_p2p::Ad> {
    let far: Vec<FarRelay> = std::fs::read(dir.with_file_name("mondes_ailleurs.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    far.into_iter()
        .filter_map(|f| {
            let e = f.worlds.iter().find(|e| e.relay_node != [0; 32])?;
            Some(minelib_p2p::Ad {
                node: e.relay_node,
                noise: f.key,
                name: e.region.clone(),
                since: 0,
                seen: f.seen,
            })
        })
        .collect()
}

/// (v427) Relais retenus au plus, et jours sans nouvelles au bout desquels un relais est
/// oublié.
const FAR_MAX: usize = 16;
const FAR_DAYS: u64 = 30;

/// (v427) Retient les mondes des autres relais présents dans `list`, puis y ajoute ceux des
/// relais retenus qui n'y sont pas (sauf `here`, celui où l'on est), endormis : rend s'il faut
/// réécrire le fichier, et ces relais injoignables.
fn note_far(
    far: &mut Vec<FarRelay>,
    list: &mut Vec<ServerEntry>,
    here: Option<[u8; 32]>,
    now: u64,
    guests: &HashSet<([u8; 32], String)>,
) -> (bool, HashSet<[u8; 32]>) {
    let sum = |v: &[ServerEntry]| -> Vec<(String, String, bool, u64, u32)> {
        v.iter()
            .map(|e| (e.world.clone(), e.name.clone(), e.asleep, e.active, e.peak))
            .collect()
    };
    let mut live: Vec<[u8; 32]> = Vec::new();
    for e in list.iter().filter(|e| e.elsewhere()) {
        if !live.contains(&e.relay_key) {
            live.push(e.relay_key);
        }
    }
    let mut changed = false;
    for key in &live {
        let worlds: Vec<ServerEntry> = list
            .iter()
            .filter(|e| e.relay_key == *key)
            .cloned()
            .collect();
        let mut theirs: Vec<String> = worlds
            .iter()
            .filter(|w| guests.contains(&(*key, w.world.clone())))
            .map(|w| w.world.clone())
            .collect();
        theirs.sort();
        match far.iter_mut().find(|f| f.key == *key) {
            Some(f) => {
                // (Réécrit seulement si ses mondes ont changé, ou toutes les heures.)
                if sum(&f.worlds) != sum(&worlds) || f.guests != theirs || now.saturating_sub(f.seen) > 3600 {
                    changed = true;
                }
                f.worlds = worlds;
                f.guests = theirs;
                f.seen = now;
            }
            None => {
                far.push(FarRelay {
                    key: *key,
                    seen: now,
                    worlds,
                    guests: theirs,
                    listed: 0,
                });
                changed = true;
            }
        }
    }
    let before = far.len();
    far.retain(|f| now.saturating_sub(f.seen) < FAR_DAYS * 86_400);
    far.sort_by_key(|f| std::cmp::Reverse(f.seen));
    far.truncate(FAR_MAX);
    changed |= far.len() != before;
    let mut off = HashSet::new();
    // (v432) Un monde qu'on voit ailleurs en ce moment (rouvert depuis le dépôt sur un autre
    // relais, ou ici) : pas en double.
    let live_worlds: HashSet<String> = list
        .iter()
        .filter(|e| !e.world.is_empty())
        .map(|e| e.world.clone())
        .collect();
    for f in far.iter() {
        if live.contains(&f.key) || Some(f.key) == here {
            continue;
        }
        off.insert(f.key);
        for w in f.worlds.iter().filter(|w| w.world.is_empty() || !live_worlds.contains(&w.world)) {
            let mut e = w.clone();
            e.id = 0;
            e.players = 0;
            e.asleep = true;
            list.push(e);
        }
    }
    (changed, off)
}

/// (v442) Les mondes publics des relais qui ne répondent pas, tels que notre relais les a lus
/// au dépôt (`Cmd::StoredServers` : la liste que chaque relais y pose, signée par lui), entrent
/// dans ce que ce PC sait des autres relais : ils se montrent même si ce PC n'a jamais vu ce
/// relais allumé (« même si Foxy est plus connecté je dois pouvoir voir son monde »). Dans
/// `stored`, `id` est l'heure de la liste de ce relais ; une fiche sans monde dit une liste
/// vide. Pour un relais déjà connu, sa liste remplace ses mondes publics, sauf ceux que ce PC
/// a vus de ses yeux depuis qu'elle a été faite ; ses mondes à liste d'invités restent. Un
/// relais qui répond en ce moment (`live`) ou celui où l'on est (`here`) : rien à prendre.
/// Rend s'il faut réécrire le fichier.
fn merge_stored(far: &mut Vec<FarRelay>, stored: &[ServerEntry], live: &[[u8; 32]], here: Option<[u8; 32]>) -> bool {
    let mut keys: Vec<[u8; 32]> = Vec::new();
    for e in stored.iter().filter(|e| e.elsewhere()) {
        if !keys.contains(&e.relay_key) {
            keys.push(e.relay_key);
        }
    }
    let mut changed = false;
    for key in keys {
        if live.contains(&key) || Some(key) == here {
            continue;
        }
        let of_key = || stored.iter().filter(move |e| e.relay_key == key);
        let saved = of_key().map(|e| e.id).max().unwrap_or(0);
        let mut theirs: Vec<ServerEntry> = of_key()
            .filter(|e| !e.world.is_empty())
            .cloned()
            .map(|mut e| {
                e.id = 0;
                e.players = 0;
                e.asleep = true;
                e
            })
            .collect();
        match far.iter_mut().find(|f| f.key == key) {
            Some(f) => {
                if saved <= f.listed {
                    continue;
                }
                // Le nœud du relais, si sa liste ne le dit pas.
                let node = f.worlds.iter().map(|w| w.relay_node).find(|n| *n != [0; 32]);
                for t in theirs.iter_mut().filter(|t| t.relay_node == [0; 32]) {
                    t.relay_node = node.unwrap_or([0; 32]);
                }
                let keep: Vec<ServerEntry> = f
                    .worlds
                    .iter()
                    .filter(|w| !theirs.iter().any(|t| t.world == w.world))
                    .filter(|w| f.guests.contains(&w.world) || f.seen > saved)
                    .cloned()
                    .collect();
                theirs.extend(keep);
                f.worlds = theirs;
                f.listed = saved;
                f.seen = f.seen.max(saved);
                changed = true;
            }
            None if !theirs.is_empty() => {
                far.push(FarRelay {
                    key,
                    seen: saved,
                    worlds: theirs,
                    guests: Vec::new(),
                    listed: saved,
                });
                changed = true;
            }
            None => {}
        }
    }
    changed
}

/// (v432) Un réveil par le dépôt en cours : le monde, son relais, son nom, jusqu'à quand on
/// attend, quand redemander, et les morceaux déjà lus.
struct StoredWake {
    home: [u8; 32],
    world: String,
    name: String,
    until: std::time::Instant,
    next: Option<std::time::Instant>,
    seen: (u32, u32),
}

/// (v478) Le réveil par le dépôt dit le monde ouvert sur le relais d'un autre PC (celui de son
/// créateur, rallumé) : le jeu l'y cherche dans la liste pour l'y rejoindre (`seek_upkeep`).
/// Le monde, son nom, le refus du relais (dit au joueur s'il n'est pas trouvé à temps), jusqu'à
/// quand, la prochaine relecture de la liste et le prochain réveil redemandé (il vient
/// peut-être d'y être fermé, sa dernière version en route pour le dépôt).
struct Seek {
    world: String,
    name: String,
    home: [u8; 32],
    refusal: String,
    until: std::time::Instant,
    list_at: std::time::Instant,
    wake_at: std::time::Instant,
}

/// (v478) Recherche d'un monde ouvert sur le relais d'un autre PC (`Seek`) : jusqu'à… ; la liste
/// relue toutes les… ; le réveil par le dépôt redemandé toutes les….
const SEEK_FOR: Duration = Duration::from_secs(30);
const SEEK_LIST_EVERY: Duration = Duration::from_secs(2);
const SEEK_WAKE_EVERY: Duration = Duration::from_secs(6);

/// (v478) Le début du refus d'un réveil par le dépôt quand le monde est ouvert ailleurs
/// (`minelib_relay`, `stockes_job`).
const OPEN_ELSEWHERE: &str = "Ce monde est ouvert sur le relais d'un autre PC";

/// (v481) Une demande qui n'a pas pu partir faute de compte sur la connexion : refusée par le
/// relais (« Session expirée : reconnecte-toi. », la connexion n'y a pas de compte connecté),
/// ou par la connexion elle-même (`NOT_OPEN` : elle n'est plus ouverte).
fn no_account_here(m: &str) -> bool {
    m == minelib_net::client::error_text(proto::ErrorCode::NotLoggedIn, "") || m == NOT_OPEN
}

/// (v481) Ce que dit `minelib_net::client` d'une demande faite sur une connexion qui n'est pas
/// (ou plus) ouverte (seuls `Cmd::Login`, `Cmd::Register` et `Cmd::Warm` l'ouvrent).
const NOT_OPEN: &str = "pas connecté";

/// (v481) Retour au relais du compte faute de compte sur la connexion (`Accounts::heal_due`) :
/// pas plus d'une fois par….
const HEAL_EVERY: Duration = Duration::from_secs(20);

/// (v481) Au menu sans rien en cours depuis… (`Accounts::rest_upkeep`) : le compte revient
/// sur son relais (il était resté sur celui d'un autre PC, ou sa connexion était tombée
/// pendant une partie).
const REST_HOME: Duration = Duration::from_secs(3);

/// (v478) Le passage en cours sur le relais d'un autre PC (`go_elsewhere`), tant que le compte
/// n'y est pas connecté : sa clé, son nom, et le code de double authentification qu'il
/// demande, tapé sur l'écran de chargement (`send_join_code`).
struct Going {
    key: [u8; 32],
    name: String,
    code: JoinCode,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum JoinCode {
    /// Rien de demandé.
    No,
    /// Demandé ; `wrong` : le dernier code donné était faux.
    Ask { wrong: bool },
    /// Donné, en vérification.
    Sent,
}

/// (v478) Ce que l'écran de chargement d'un monde montre de son entrée sur le relais d'un
/// autre PC (`Accounts::take_join_notes`).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum JoinNote {
    /// Le monde est ouvert sur le relais d'un autre PC : il y est cherché.
    Seeking,
    /// Trouvé : le jeu passe sur ce relais.
    Found,
    /// Ce relais demande le code de double authentification (`wrong` : le dernier était faux).
    CodeAsked { wrong: bool },
    /// Le code part, en vérification.
    CodeSent,
    /// Le code est bon : connecté à ce relais, l'entrée suit.
    CodeOk,
}

pub struct Accounts {
    client: Option<Client>,
    /// (v505) La famille de ce jeu pour le FPS en ligne (`familles::Familles::recherche`,
    /// donnée à chaque image par `set_famille`), et la dernière dite au relais (quand).
    famille: u8,
    famille_dite: Option<(u8, std::time::Instant)>,
    /// (v505) La famille de la partie FPS où l'on est (partie, famille, raison, jusqu'à quand :
    /// `Event::RoomFamily`), et celle de sa dernière recherche (elle vaut au relais d'une
    /// partie de la file commune où l'on entre en visiteur).
    pub famille_partie: Option<(u64, u8, u8, u64)>,
    famille_recherche: u8,
    relay_addr: String,
    relay_key: Option<[u8; 32]>,
    relay_dir: PathBuf,
    embedded: Option<minelib_relay::Handle>,
    pub account: Option<Account>,
    pseudo: String,
    password: String,
    confirm: String,
    code: String,
    focus: usize,
    busy: Option<String>,
    error: Option<String>,
    info: Option<String>,
    need_totp: bool,
    /// Secret 2FA en cours d'activation et son adresse `otpauth://`.
    totp_setup: Option<(Vec<u8>, String)>,
    /// (Secours) La clé de secours qui vient d'être donnée, le temps de la montrer (jamais
    /// écrite nulle part) ; la clé tapée pour retrouver un compte.
    recovery_key: Option<String>,
    recover_key: String,
    /// Clé de relais nouvellement retenue (à enregistrer dans les options).
    pub new_relay_key: Option<String>,
    /// Pseudo à enregistrer dans les options après une connexion réussie.
    pub new_pseudo: Option<String>,
    pub servers: Vec<ServerEntry>,
    /// File pour envoyer des données de jeu au relais sans attendre.
    pub link: Option<std::sync::mpsc::Sender<minelib_net::transport::Inbound>>,
    /// Clé du compte, une fois connecté : elle signe ses modifications dans une région
    /// souveraine (voir `minelib_net::sovereign`).
    pub identity: Option<minelib_net::ed25519_dalek::SigningKey>,
    /// Relais joint (adresse, clé) et identifiants de la session : une deuxième connexion
    /// du compte peut y servir de garant pendant qu'on joue.
    relay_at: Option<(String, [u8; 32])>,
    /// (v350) Ce que sait faire le relais connecté (`proto::RELAY_LEVEL` ; 0 : un relais
    /// d'avant, ou qui ne l'a pas encore dit).
    relay_level: u32,
    login_secret: Option<(String, String)>,
    /// Événements de partie (hôte, invité) à transmettre au jeu.
    pub game_events: Vec<Event>,
    /// Classement reçu : (amis ?, lignes, sa propre ligne).
    pub leaderboard: Option<(bool, Vec<proto::RankEntry>, Option<proto::RankEntry>)>,
    /// (v315) Nombre de lignes du classement mondial à partir duquel la suite a déjà été
    /// demandée (0 : pas encore).
    rank_asked: usize,
    /// Amis et s'ils sont en ligne.
    pub friends: Vec<(String, bool)>,
    /// (v231) Où ils sont (même ordre), invitations reçues dans le monde d'un ami (la plus
    /// récente d'abord), statut invisible voulu (redit au relais à chaque connexion).
    pub friend_places: Vec<proto::FriendPlace>,
    /// (Même ordre.) Ami confirmé sur un autre relais, pas encore sur celui-ci : voir
    /// `note_friends`.
    pub friend_elsewhere: Vec<bool>,
    pub world_invites: Vec<crate::friends::WorldInvite>,
    pub invisible: bool,
    /// (v231) Demandes d'ami reçues (dernière liste, et poussées depuis), celles pas encore
    /// annoncées (notification), et toutes celles déjà vues depuis le lancement (en
    /// minuscules : une reconnexion ne les annonce pas de nouveau).
    pub friend_requests: Vec<String>,
    pub new_requests: Vec<String>,
    requests_seen: HashSet<String>,
    /// (v240) Clés d'accès du compte (page Compte, demandées en l'ouvrant), l'opération en
    /// cours avec Windows (fil de fond), une connexion par clé voulue (en attente du défi),
    /// et la clé du coffre de la clé donnée.
    pub passkeys: Vec<proto::PasskeyInfo>,
    passkeys_asked: bool,
    /// (v510) Sur téléphone : le bas de la page de compte de cette image (pixels de la toile),
    /// quand elle est rangée pour lui ; la ligne d'état et le relais vont dessous.
    bas_page: Option<f32>,
    passkey_job: Option<std::sync::mpsc::Receiver<crate::passkeys::Done>>,
    passkey_login: bool,
    passkey_key: Option<[u8; 32]>,
    /// Lobby : n° (0 : seul) et membres (l'hôte d'abord) ; invitations reçues.
    pub party: (u64, Vec<String>),
    pub invites: Vec<String>,
    /// Numéro de la dernière liste des cartes reçue du relais.
    pub maps_rev: u64,
    pub maps: Vec<proto::MapEntry>,
    /// Relais d'un autre PC du réseau local (sa clé n'est pas retenue).
    lan_relay: bool,
    /// Connexion en cours (pseudo, mot de passe) : gardée sur ce PC si elle réussit.
    sent: Option<(String, String)>,
    /// Partie à rejoindre dès la connexion à son relais (voir `join_elsewhere`).
    join_after_login: Option<u64>,
    /// (v427) Monde endormi d'un autre relais à réveiller dès la connexion à ce relais (voir
    /// `wake_elsewhere`).
    wake_after_login: Option<String>,
    /// (v427) Genre de la dernière liste demandée (0 : parties FPS, 1 : mondes), et numéro de
    /// la liste reçue (le jeu y retrouve ce que le joueur avait choisi).
    servers_kind: u8,
    pub servers_rev: u64,
    /// (v427) Mode local : la lecture en cours des relais du réseau local (par ce jeu
    /// lui-même, en direct), et la dernière lue (genre de liste, parties ou mondes).
    lan_list: Option<std::sync::mpsc::Receiver<(u8, Vec<ServerEntry>)>>,
    lan_found: (u8, Vec<ServerEntry>),
    /// (v434) Les mondes à liste d'invités des autres relais où ce compte peut entrer
    /// (`Cmd::GuestServers`, pour ce genre de liste), et ceux de la liste affichée qui le sont
    /// (relais, monde), venus de là ou de ce que ce PC en a déjà vu.
    guest_found: (u8, Vec<ServerEntry>),
    guest_keys: HashSet<([u8; 32], String)>,
    /// (v442) L'état de ses propres mondes sur ce relais (`Cmd::WorldStates` : fermé ou public,
    /// gardé au dépôt ou non), les mondes publics des relais éteints lus au dépôt par notre
    /// relais (`Cmd::StoredServers`), et si les cartes certifiées sur le relais de ce PC ont
    /// déjà été portées dans la liste signée de ce compte depuis sa connexion (`Cmd::CertifSync`).
    world_states: HashMap<String, u8>,
    stored_found: Vec<ServerEntry>,
    certifs_synced: bool,
    /// (v442) Ce compte a reçu le droit de certifier les cartes (`Event::CertifRight`).
    certif_right: bool,
    /// (v464) La clé du propriétaire a été vue depuis la connexion (`tend_owner`).
    owner_tended: bool,
    /// (v446) File commune des parties FPS : le relais où ce jeu est entré en visiteur (une
    /// partie y attendait des joueurs), s'il y est ; entré dans la partie ou pas encore.
    visiting: Option<Visit>,
    /// (v446) À faire au prochain tour : revenir au relais de ce compte (la visite est finie).
    visit_over: bool,
    /// (v446) La visite a raté (partie pleine, relais éteint, pas pour nous) : la recherche
    /// reprend sur le relais du compte dès qu'on y est reconnecté (`take_search_again`).
    search_again: bool,
    /// (v446) Le relais de la visite qui vient de rater, à dire au relais du compte dès qu'on
    /// y est reconnecté (`Cmd::VisitFailed`).
    visit_failed: Option<[u8; 32]>,
    /// (v446) Les joueurs que ce compte a signalés (en minuscules), gardés sur ce PC
    /// (`comptes/<pseudo>.signales`) : un signalement fait sur un autre relais n'est connu
    /// que de ce relais-là, c'est le jeu qui le porte de l'un à l'autre (`Cmd::Avoids`).
    avoids: Vec<String>,
    /// (v427) La liste telle que le relais l'a donnée (`servers` y ajoute celles du réseau
    /// local et celles des relais injoignables), les mondes des autres relais déjà vus
    /// (`FarRelay`, gardés sur ce PC, lus au premier besoin), et les relais injoignables de
    /// la liste affichée.
    servers_base: Vec<ServerEntry>,
    far: Option<Vec<FarRelay>>,
    far_off: HashSet<[u8; 32]>,
    /// (v432) Réveil en cours par le dépôt (`wake_stored`) : le relais répond « pas encore »
    /// (`Event::Fetching`) et le jeu redemande ; ce qu'il en dit au joueur (`take_fetch_note`).
    stored_wake: Option<StoredWake>,
    fetch_note: Option<String>,
    /// (v432) Le dernier réveil par le relais de ce monde a échoué faute de copie au relais : un
    /// second clic prend celle du PC (`stored_failed`).
    stored_failed: Option<(String, std::time::Instant)>,
    /// (v344) Compte copié sur ce relais (il ne l'avait pas) alors qu'il a la double
    /// authentification ailleurs : le nom du relais, dit au joueur à l'entrée.
    copied_without_totp: Option<String>,
    lan_before: bool,
    /// La connexion automatique du lancement a été tentée.
    auto_tried: bool,
    /// Connexion automatique en cours ; essais ratés faute de relais joignable, et moment
    /// du prochain essai (silencieux : le joueur n'a rien fait de mal).
    auto_pending: bool,
    auto_fails: u8,
    auto_next: Option<std::time::Instant>,
    /// (v425) Connexion automatique préparée sur son fil (`auto_login_soon`) : ce qu'il a lu
    /// des fichiers de connexion (pseudo, mot de passe ; `None` : rien de lisible).
    auto_files: Option<std::sync::mpsc::Receiver<Option<(String, String)>>>,
    /// Monde de construction en ligne : où est son relais de secours, et le certificat de
    /// la clé du compte pour y entrer si le relais du monde tombe.
    standby: Option<proto::StandbyAt>,
    cert: Option<minelib_net::sovereign::Cert>,
    /// Reprise par le relais de secours en cours : depuis quand, prochain essai.
    taking_over: Option<(std::time::Instant, std::time::Instant)>,
    /// Monde en pause (son relais n'entend plus assez de gardiens), dernier message du
    /// relais du monde : on cherche alors son relais de secours sans quitter le relais du
    /// monde (connexion d'essai, prochain essai).
    world_paused: bool,
    last_heard: std::time::Instant,
    probe: Option<Client>,
    probe_next: Option<std::time::Instant>,
    /// Le monde a été repris : le relais qui le sert désormais (la connexion de garant y
    /// entre avec le certificat de la clé du compte).
    world_at: Option<proto::StandbyAt>,
    /// (v146) Veille : au fond d'un pays, la connexion au relais du monde est fermée (monde
    /// `room`) ; les commandes pour lui attendent qu'on y revienne. Demande envoyée ; retour
    /// en cours (depuis quand) et retours ratés.
    dozing: Option<u64>,
    doze_sent: bool,
    doze_queue: Vec<Cmd>,
    waking: Option<std::time::Instant>,
    wake_next: Option<std::time::Instant>,
    wake_fails: u8,
    /// (v320) Lien avec le relais du monde par des passeurs (voir `tend_move`) : le nœud iroh
    /// à part qui le porte, son adresse locale et le nœud du relais ; la seconde connexion en
    /// train d'entrer ; prochain essai et essais ratés. `link_auto` : la connexion est celle
    /// du relais trouvé tout seul (seul cas où l'on sait quel nœud la sert). `idle` (dit
    /// par le jeu à chaque image) : au menu, sans partie ni recherche, le seul moment où
    /// changer de connexion ne coupe rien. `link_moved` : c'est fait (le jeu redit alors à
    /// la nouvelle connexion ce qu'il avait dit à l'ancienne). `room_at` : dernière demande
    /// d'entrer dans une partie.
    link_node: Option<minelib_p2p::Node>,
    passeur_link: Option<(String, [u8; 32])>,
    moving: Option<Moving>,
    move_next: Option<std::time::Instant>,
    move_fails: u8,
    link_auto: bool,
    idle: bool,
    link_moved: bool,
    room_at: Option<std::time::Instant>,
    /// (v449) Liaison directe ami par ami (`tend_direct`). `direct_yes` : les oui de ce
    /// compte (pseudo, clé du relais concerné), gardés dans `comptes/<pseudo>.liens`.
    /// Propriétaire (on joue sur le relais de ce PC) : le nœud à part de ce jeu avec ceux
    /// qu'il accepte, en train d'être créé, à refaire avec une autre identité dès que plus
    /// personne ne s'en sert (un ami a été coupé), et ce qui a été dit au relais. Invité
    /// (sur le relais d'un ami) : son propriétaire et s'il l'accepte avec nous, l'essai en
    /// cours, le lien en service est direct, l'entrée dans un monde qui l'attend, prochain
    /// essai et essais ratés. `direct_ask` : la question est à poser pour cet ami.
    direct_yes: Vec<(String, [u8; 32])>,
    friends_node: Option<(minelib_p2p::Node, minelib_p2p::Friends)>,
    friends_making: Option<FriendsSlot>,
    friends_stale: bool,
    friends_next: Option<std::time::Instant>,
    direct_told: Option<(String, Vec<String>, Option<[u8; 32]>)>,
    direct_owner: Option<(String, bool)>,
    direct_try: Option<DirectTry>,
    direct_on: bool,
    direct_entered: bool,
    direct_hold: Option<std::time::Instant>,
    direct_next: Option<std::time::Instant>,
    direct_fails: u8,
    direct_ask: Option<String>,
    /// Nos demandes au relais dont la réponse n'est pas encore lue (ce qu'il dit d'autre,
    /// il le dit de lui-même : l'ami vient de changer d'avis).
    direct_waiting: u8,
    /// Le lien direct vient de tomber et le jeu rentre par le lien d'avant : ce que la
    /// connexion perdue dit encore (déconnecté, erreur) n'est pas à montrer. (v450) Jusqu'à
    /// ce que la nouvelle connexion commence (`Event::Progress`) : des demandes parties
    /// juste avant la coupure peuvent encore répondre « pas connecté », en nombre quelconque.
    direct_back: bool,
    /// (v450) Le relais de ce PC lancé par ce jeu en mode « auto » (`BECAME_RELAY`), et la
    /// clé du relais de ce PC, lue dans son dossier à chaque connexion à un relais
    /// (`on_own_relay`). Propriétaire : dernier passage de `tend_direct_owner` (quelques
    /// fois par seconde suffisent), et les amis dont le lien direct est ouvert, relus alors.
    became: Option<std::sync::Arc<minelib_relay::Handle>>,
    own_key: Option<[u8; 32]>,
    owner_at: Option<std::time::Instant>,
    direct_open: Vec<String>,
    /// (v450) Invité : le lien direct ouvert avec un ami (`tend_direct_link`) ; et par où le
    /// relais d'un autre PC a été joint (`go_elsewhere` : adresse, clé, nœud), pour le
    /// rejoindre de la même façon si le lien d'avant ne tient plus (`direct_route`).
    direct_link: Option<DirectLink>,
    elsewhere: Option<(String, [u8; 32], [u8; 32])>,
    /// (v452) Hôte d'une partie servie par ce PC : ce que ce PC envoie par les serveurs
    /// relais d'iroh (le total, et la part de chaque joueur joint par ce chemin), relu une
    /// fois par seconde au relais de ce PC (`tend_iroh`) ; quand ; et un numéro qui change à
    /// chaque mesure.
    iroh: Option<minelib_relay::IrohPlayers>,
    iroh_at: Option<std::time::Instant>,
    iroh_stamp: u32,
    /// (v497) Avec la limite du serveur relais de ce PC, apprise en jouant (`iroh_limit`).
    iroh_limit: Option<minelib_relay::IrohLimit>,
    /// (v478) Rejoindre un monde ouvert sur le PC d'un ami (Viendax, 7 décembre : « j'aurais dû
    /// rejoindre le monde directement »). `going` : le relais d'un autre PC où le jeu passe,
    /// tant que le compte n'y est pas connecté ; `away` : celui où il l'est (ses jetons
    /// d'appareil de confiance sont les siens : `device_here`). `seek` : un monde que le réveil
    /// par le dépôt dit ouvert sur le relais d'un autre PC, cherché dans la liste. `join_notes` :
    /// ce que l'écran de chargement en montre.
    going: Option<Going>,
    away: Option<[u8; 32]>,
    seek: Option<Seek>,
    join_notes: Vec<JoinNote>,
    /// (v481) Le relais du compte (retenu à sa connexion, `Event::LoggedIn`) : y revenir par la
    /// liste ne demande pas de code (son jeton à lui, `token_key`). Et le dernier retour au
    /// relais du compte fait parce que la connexion n'avait plus de compte (« Session
    /// expirée » au menu : `heal_due`).
    home_key: Option<[u8; 32]>,
    healed_at: Option<std::time::Instant>,
    /// (v481) L'écran de chargement d'un monde est affiché (dit par le jeu à chaque image,
    /// `set_loading`) ; depuis quand le jeu est au menu sans rien en cours (`rest_upkeep`) ;
    /// et la connexion du compte est tombée pendant une partie : de retour au menu, il se
    /// reconnecte.
    loading: bool,
    rest_since: Option<std::time::Instant>,
    relogin_at_rest: bool,
}

/// (v146) Retour au relais du monde après la veille : nouvel essai au bout de… ; au-delà de
/// tant d'essais ratés, on quitte le monde.
const WAKE_RETRY: Duration = Duration::from_secs(3);
const WAKE_GIVE_UP: u8 = 4;

impl Accounts {
    /// (v353) Les amis dans les deux sens (chacun a ajouté l'autre) ; pas ceux qui ne nous
    /// ont pas encore ajoutés (`FRIEND_PENDING`). Ils se servent de nos écrans, et nous des
    /// leurs.
    pub fn amis_mutuels(&self) -> impl Iterator<Item = String> + '_ {
        self.friends
            .iter()
            .enumerate()
            .filter(|(i, _)| {
                self.friend_places
                    .get(*i)
                    .is_none_or(|p| p.kind != proto::FRIEND_PENDING)
            })
            .map(|(_, f)| f.0.clone())
    }

    pub fn new(relay_addr: String, relay_key: &str, relay_dir: PathBuf, pseudo: String) -> Self {
        let relay_key = crypto::unhex(relay_key).and_then(|v| v.try_into().ok());
        // (Les fichiers de connexion sont liés au matériel de ce PC : lu d'avance.)
        #[cfg(not(test))]
        warm_machine();
        if let Ok(mut d) = RELAY_DIR.lock() {
            *d = Some(relay_dir.clone());
        }
        // (v525) Les clés de signature des relais que ce jeu a déjà vus : au relais de ce
        // programme, avant qu'il ne démarre (`cles_relais`).
        crate::cles_relais::charger(&relay_dir);
        Self {
            client: None,
            famille: 0,
            famille_dite: None,
            famille_partie: None,
            famille_recherche: 0,
            relay_addr,
            relay_key,
            relay_dir,
            embedded: None,
            account: None,
            pseudo,
            password: String::new(),
            confirm: String::new(),
            code: String::new(),
            focus: 0,
            busy: None,
            error: None,
            info: None,
            need_totp: false,
            totp_setup: None,
            recovery_key: None,
            recover_key: String::new(),
            new_relay_key: None,
            new_pseudo: None,
            servers: Vec::new(),
            link: None,
            identity: None,
            relay_at: None,
            relay_level: 0,
            login_secret: None,
            game_events: Vec::new(),
            leaderboard: None,
            rank_asked: 0,
            friends: Vec::new(),
            friend_places: Vec::new(),
            friend_elsewhere: Vec::new(),
            world_invites: Vec::new(),
            invisible: false,
            friend_requests: Vec::new(),
            new_requests: Vec::new(),
            requests_seen: HashSet::new(),
            passkeys: Vec::new(),
            passkeys_asked: false,
            bas_page: None,
            passkey_job: None,
            passkey_login: false,
            passkey_key: None,
            party: (0, Vec::new()),
            invites: Vec::new(),
            maps_rev: 0,
            maps: Vec::new(),
            lan_relay: false,
            join_after_login: None,
            wake_after_login: None,
            servers_kind: 1,
            servers_rev: 0,
            lan_list: None,
            lan_found: (1, Vec::new()),
            guest_found: (1, Vec::new()),
            world_states: HashMap::new(),
            stored_found: Vec::new(),
            certifs_synced: false,
            certif_right: false,
            owner_tended: false,
            visiting: None,
            visit_over: false,
            search_again: false,
            visit_failed: None,
            avoids: Vec::new(),
            guest_keys: HashSet::new(),
            servers_base: Vec::new(),
            far: None,
            far_off: HashSet::new(),
            stored_wake: None,
            fetch_note: None,
            stored_failed: None,
            copied_without_totp: None,
            lan_before: false,
            sent: None,
            auto_tried: false,
            auto_pending: false,
            auto_fails: 0,
            auto_next: None,
            auto_files: None,
            standby: None,
            cert: None,
            taking_over: None,
            world_paused: false,
            last_heard: std::time::Instant::now(),
            probe: None,
            probe_next: None,
            world_at: None,
            dozing: None,
            doze_sent: false,
            doze_queue: Vec::new(),
            waking: None,
            wake_next: None,
            wake_fails: 0,
            link_node: None,
            passeur_link: None,
            moving: None,
            move_next: None,
            move_fails: 0,
            direct_yes: Vec::new(),
            friends_node: None,
            friends_making: None,
            friends_stale: false,
            friends_next: None,
            direct_told: None,
            direct_owner: None,
            direct_try: None,
            direct_on: false,
            direct_entered: false,
            direct_hold: None,
            direct_next: None,
            direct_fails: 0,
            direct_ask: None,
            direct_waiting: 0,
            direct_back: false,
            became: None,
            own_key: None,
            owner_at: None,
            direct_open: Vec::new(),
            direct_link: None,
            elsewhere: None,
            iroh: None,
            iroh_at: None,
            iroh_stamp: 0,
            iroh_limit: None,
            link_auto: false,
            idle: false,
            link_moved: false,
            room_at: None,
            going: None,
            away: None,
            seek: None,
            join_notes: Vec::new(),
            home_key: None,
            healed_at: None,
            loading: false,
            rest_since: None,
            relogin_at_rest: false,
        }
    }

    /// Compte gardé sur ce PC pour la connexion automatique (voir `session_file`).
    fn session_path(&self) -> PathBuf {
        session_file(&self.relay_dir)
    }

    /// La clé des fichiers de connexion de ce PC (voir `session_key_in`).
    fn session_key(&self) -> [u8; 32] {
        session_key_in(&self.relay_dir)
    }

    fn remember(&self, pseudo: &str, password: &str) {
        remember_in(&self.relay_dir, pseudo, password);
    }

    fn remembered(&self) -> Option<(String, String)> {
        remembered_in(&self.relay_dir)
    }

    /// Jeton d'appareil de confiance d'un compte pour le relais du compte (voir `device_in`).
    fn device(&self, pseudo: &str) -> Option<[u8; 32]> {
        device_in(&self.relay_dir, pseudo)
    }

    /// (v478) Le relais d'un autre PC où le jeu passe, ou où il est connecté (`go_elsewhere`) ;
    /// `None` : le relais du compte. (v481) Y compris quand c'est par la liste que le jeu y
    /// revient (`token_key`).
    fn away_key(&self) -> Option<[u8; 32]> {
        self.going
            .as_ref()
            .map(|g| g.key)
            .or(self.away)
            .and_then(|k| self.token_key(k))
    }

    /// (v481) La clé sous laquelle ce PC garde le jeton d'appareil de confiance du relais `key` :
    /// aucune pour le relais du compte (`device_file`), la sienne pour un autre. Revenir sur le
    /// relais du compte par la liste (le monde d'un de ses propres mondes, vu depuis le relais
    /// d'un ami) ne redemande donc pas le code.
    fn token_key(&self, key: [u8; 32]) -> Option<[u8; 32]> {
        (self.home_key != Some(key)).then_some(key)
    }

    /// (v478) Jeton d'appareil de confiance d'un compte pour le relais où l'on est, ou où l'on
    /// passe : celui du relais d'un autre PC a le sien (`device_file_for`).
    fn device_here(&self, pseudo: &str) -> Option<[u8; 32]> {
        device_for(&self.relay_dir, pseudo, self.away_key().as_ref())
    }

    fn keep_device_here(&self, pseudo: &str, token: &[u8; 32]) {
        keep_device_for(&self.relay_dir, pseudo, self.away_key().as_ref(), token);
    }

    /// Au lancement : reconnecte le compte gardé sur ce PC, s'il y en a un.
    fn auto_login(&mut self) {
        // (v425) Une connexion automatique déjà en préparation (`auto_login_soon`) : la
        // sienne suffit.
        if self.auto_files.is_some() {
            return;
        }
        // (v425) Rien de gardé sur ce PC : pas besoin de l'empreinte du PC pour le savoir.
        if !self.session_path().exists() {
            return;
        }
        // (v425) L'empreinte du PC pas encore lue : elle ne s'attend plus ici (voir
        // `auto_login_soon`).
        if !machine_ready() {
            self.auto_login_soon();
            return;
        }
        let Some((pseudo, password)) = self.remembered() else {
            return;
        };
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        self.auto_pending = true;
        self.sent = Some((pseudo.clone(), password.clone()));
        self.pseudo = pseudo.clone();
        let device = self.device(&pseudo);
        self.send(Cmd::Login {
            pseudo,
            password,
            totp: None,
            backup,
            device,
        });
        self.busy = None;
    }

    /// (v425) Connexion automatique sans attendre l'empreinte du PC sur le fil des images.
    /// Elle passe par PowerShell sous Windows : plus de 4 s chez Viendax, pendant lesquelles
    /// rien ne démarrait (ni la fenêtre, ni la carte graphique, ni la recherche du relais),
    /// et la connexion au compte ne partait qu'après. Maintenant le relais est cherché tout
    /// de suite (`Cmd::Warm`), et un fil attend l'empreinte, ouvre les fichiers de connexion
    /// (les mêmes, avec la même clé) et demande la connexion au compte aussitôt, sans
    /// attendre une image : pendant la préparation du rendu, le fil des images ne tourne pas.
    /// `poll` reprend ce qu'il a lu (`auto_files`) avant toute réponse du relais à sa demande.
    fn auto_login_soon(&mut self) {
        self.read_auto_with(|dir| AutoLogin::read(&dir));
    }

    /// (v425) `auto_login_soon`, avec `read` pour lire les fichiers de connexion (essais : une
    /// lecture lente).
    fn read_auto_with(
        &mut self,
        read: impl FnOnce(PathBuf) -> Option<AutoLogin> + Send + 'static,
    ) {
        // (Comme `send` pour une connexion : plus d'ancien message ; et rien à cliquer en
        // attendant, comme pendant la connexion elle-même.)
        self.error = None;
        self.info = None;
        self.busy = Some("Connexion au compte…".into());
        let client = self.client();
        client.send(Cmd::Warm);
        let cmds = client.sender();
        let dir = self.relay_dir.clone();
        let (tx, rx) = std::sync::mpsc::channel();
        let spawned = std::thread::Builder::new()
            .name("connexion automatique".into())
            .spawn(move || {
                let auto = read(dir);
                log::info!(
                    "connexion automatique : fichiers de connexion {} à {:.2} s depuis le début du processus",
                    if auto.is_some() { "lus" } else { "illisibles" },
                    crate::boot_s()
                );
                // Ce qui a été lu part d'abord au jeu, puis la demande au relais : le jeu le
                // sait avant d'en lire la réponse.
                let cmd = auto.as_ref().map(|a| a.login());
                let home = auto.as_ref().and_then(|a| a.home.clone());
                let _ = tx.send(auto.map(|a| (a.pseudo, a.password)));
                if let Some(cmd) = cmd {
                    let _ = cmds.send(Cmd::MoveHome(home));
                    let _ = cmds.send(cmd);
                }
            });
        match spawned {
            Ok(_) => self.auto_files = Some(rx),
            // (Pas de fil : comme avant, sur ce fil.)
            Err(_) => {
                self.busy = None;
                if let Some(auto) = AutoLogin::read(&self.relay_dir) {
                    self.take_auto(Some((auto.pseudo.clone(), auto.password.clone())));
                    self.client().send(Cmd::MoveHome(auto.home.clone()));
                    self.client().send(auto.login());
                }
            }
        }
    }

    /// (v425) Ce que le fil de la connexion automatique a lu : la connexion en cours, comme
    /// celle que lançait `auto_login` (gardée sur ce PC si elle réussit).
    fn take_auto(&mut self, read: Option<(String, String)>) {
        self.auto_files = None;
        self.busy = None;
        if let Some((pseudo, password)) = read {
            self.auto_pending = true;
            self.pseudo = pseudo.clone();
            self.sent = Some((pseudo, password));
        }
    }

    /// Les amitiés confirmées de ce compte, relais par relais, gardées sur ce PC (scellées
    /// comme la session). Chaque relais a ses propres listes d'amis : sur un relais où un ami
    /// ne nous a pas ajouté (le relais de ce PC, pris parce que l'habituel ne répondait pas),
    /// le jeu sait ainsi que l'amitié existe ailleurs, et ne la montre plus comme une
    /// « demande envoyée ».
    fn friends_path(&self, pseudo: &str) -> PathBuf {
        self.relay_dir
            .with_file_name("comptes")
            .join(format!("{}.amis", pseudo.to_lowercase()))
    }

    /// La liste d'amis vient d'arriver du relais : ce qu'il confirme est retenu, et ce qu'il
    /// donne en attente est comparé à ce qu'on sait des autres relais.
    fn note_friends(&mut self) {
        let Some(me) = self.account.as_ref().map(|a| a.pseudo.clone()) else {
            self.friend_elsewhere.clear();
            return;
        };
        let path = self.friends_path(&me);
        let mut known: crate::friends::KnownFriends = std::fs::read(&path)
            .ok()
            .and_then(|sealed| crypto::open(&self.session_key(), &sealed).ok())
            .and_then(|plain| String::from_utf8(plain).ok())
            .map(|text| {
                text.lines()
                    .filter_map(|l| {
                        let (p, k) = l.split_once('\t')?;
                        Some((p.to_string(), crypto::unhex(k)?.try_into().ok()?))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let before = known.clone();
        self.friend_elsewhere = crate::friends::known_friends(
            &mut known,
            self.relay_key.unwrap_or([0; 32]),
            &self.friends,
            &self.friend_places,
        );
        if known != before {
            let plain: String = known
                .iter()
                .map(|(p, k)| format!("{p}\t{}\n", crypto::hex(k)))
                .collect();
            if let Some(d) = path.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(path, crypto::seal(&self.session_key(), plain.as_bytes()));
        }
    }

    /// Coffre du compte gardé sur ce PC (voir `backup_file`).
    fn backup_path(&self, pseudo: &str) -> PathBuf {
        backup_file(&self.relay_dir, pseudo)
    }

    /// (v344) Marque de ce PC : ce compte a la double authentification (sur un relais).
    fn totp_path(&self, pseudo: &str) -> PathBuf {
        self.relay_dir
            .with_file_name("comptes")
            .join(format!("{}.2fa", pseudo.to_lowercase()))
    }

    fn note_totp(&self, pseudo: &str, on: bool) {
        let p = self.totp_path(pseudo);
        if on {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            let _ = std::fs::write(p, b"1");
        } else {
            let _ = std::fs::remove_file(p);
        }
    }

    fn had_totp(&self, pseudo: &str) -> bool {
        self.totp_path(pseudo).exists()
    }

    /// (v345) Relais officiels où ce compte a déjà déménagé (voir `moved_file`).
    fn moved_path(&self, pseudo: &str) -> PathBuf {
        moved_file(&self.relay_dir, pseudo)
    }

    /// (v345) De quoi faire déménager le compte vers un relais officiel (voir `move_home_in`).
    fn move_home_for(&self, pseudo: &str) -> Option<minelib_net::client::MoveHome> {
        move_home_in(&self.relay_dir, pseudo)
    }

    pub fn logged_in(&self) -> bool {
        self.account.is_some()
    }

    /// (v505) La famille de ce jeu pour le FPS en ligne (à chaque image) : dite au relais quand
    /// elle change, et redite toutes les dix secondes (une connexion neuve la connaît vite ; un
    /// joueur d'un lobby n'envoie pas de recherche lui-même : c'est par elle que le relais
    /// connaît sa famille).
    pub fn set_famille(&mut self, f: u8) {
        self.famille = f;
        if f == 0 || !self.logged_in() || self.visiting.is_some() {
            return;
        }
        let due = self
            .famille_dite
            .is_none_or(|(g, t)| g != f || t.elapsed() >= std::time::Duration::from_secs(10));
        if due {
            if let Some(c) = &self.client {
                c.send(Cmd::Famille(f));
                self.famille_dite = Some((f, std::time::Instant::now()));
            }
        }
    }

    /// La connexion automatique du lancement est-elle finie (connecté, code 2FA demandé,
    /// refusée, ou pas de compte gardé) ?
    pub fn auto_settled(&self) -> bool {
        self.auto_tried
            && self.auto_files.is_none()
            && (self.account.is_some() || self.need_totp || self.sent.is_none())
    }

    fn local_relay(&self) -> Option<SocketAddr> {
        let addr = self.relay_addr.to_socket_addrs().ok()?.next()?;
        addr.ip().is_loopback().then_some(addr)
    }

    /// Fil du relais (créé au premier besoin) ; lance le relais intégré si le relais
    /// configuré est local et ne répond pas.
    fn client(&mut self) -> &Client {
        // « auto » (par défaut) : relais trouvé tout seul (réseau local, DHT), ou ce PC le
        // devient. L'ancienne valeur par défaut (127.0.0.1:27650) compte comme « auto ».
        let auto = self.relay_addr == "auto" || self.relay_addr == "127.0.0.1:27650";
        // (v478) Une connexion neuve, ici, va au relais du compte : plus sur celui d'un autre PC.
        if self.client.is_none() {
            self.going = None;
            self.away = None;
        }
        if self.client.is_none() && auto {
            let dir = self.relay_dir.clone();
            let mut failed: Vec<[u8; 32]> = Vec::new();
            self.lan_relay = true;
            self.client = Some(Client::spawn_resolved(Box::new(move || {
                auto_relay(&dir, &mut failed)
            })));
            self.link_auto = true;
        }
        if self.client.is_none() {
            let mut addr_str = self.relay_addr.clone();
            let mut key = self.relay_key;
            if let Some(addr) = self.local_relay() {
                let up = TcpStream::connect_timeout(&addr, Duration::from_millis(300)).is_ok();
                if !up && self.embedded.is_none() {
                    // Un autre PC de la maison a déjà un relais : on le rejoint.
                    if let Some((lan, lan_key)) =
                        minelib_net::lan::discover(Duration::from_millis(2500))
                    {
                        log::info!("relais trouvé sur le réseau local : {lan}");
                        addr_str = lan.to_string();
                        key = Some(lan_key);
                        self.lan_relay = true;
                    } else {
                        // Sinon ce PC en devient un, visible du réseau local. (v429) En mode
                        // local seulement : en mode réseau, il n'écoute que sur ce PC.
                        let lan = minelib_net::lan::enabled();
                        let cfg = minelib_relay::Config {
                            dir: self.relay_dir.clone(),
                            bind: format!(
                                "{}:{}",
                                if lan { "0.0.0.0" } else { "127.0.0.1" },
                                addr.port()
                            ),
                            pow_bits: 20,
                            name: "Relais local".into(),
                        };
                        match minelib_relay::start(cfg) {
                            Ok(h) => {
                                log::info!("relais intégré lancé sur {}", h.addr);
                                if lan {
                                    minelib_net::lan::announce(h.addr.port(), h.public);
                                }
                                self.embedded = Some(h);
                            }
                            Err(e) => log::warn!("relais intégré : {e:#}"),
                        }
                    }
                }
            }
            self.client = Some(Client::spawn(addr_str, key));
            self.link_auto = false;
        }
        self.client.as_ref().expect("client")
    }

    fn send(&mut self, cmd: Cmd) {
        self.error = None;
        self.info = None;
        // (v481) Une connexion demandée : plus de reconnexion à faire au menu.
        self.relogin_at_rest = false;
        self.busy = Some("Connexion au relais…".into());
        // (v345) Avant chaque connexion : de quoi faire déménager le compte, 2FA comprise,
        // si le relais joint est officiel et ne l'a pas encore entier (sinon rien).
        if let Cmd::Login { pseudo, .. } = &cmd {
            let home = self.move_home_for(pseudo);
            self.client().send(Cmd::MoveHome(home));
        }
        self.client().send(cmd);
    }

    /// Lit les réponses du relais (à chaque image, quel que soit l'écran).
    /// Un relais de région a redit le battement du relais du monde : il est en vie (v136 :
    /// il ne l'envoie plus lui-même aux joueurs servis par un relais de région ; une pause,
    /// elle, arrive toujours directement de lui).
    pub fn relayed_beat(&mut self) {
        self.last_heard = std::time::Instant::now();
    }

    pub fn poll(&mut self) {
        self.passkey_upkeep();
        self.lan_upkeep();
        self.stored_upkeep();
        self.seek_upkeep();
        if !self.auto_tried {
            self.auto_tried = true;
            // (v425) La connexion gardée sur ce PC s'ouvre avec la clé liée à son matériel, lu
            // par PowerShell (3 à 4,7 s chez Viendax) : elle ne l'attend plus ici, ni ne
            // l'attend d'image en image (pendant la préparation du rendu, il n'y a pas
            // d'image) ; voir `auto_login_soon`. La fenêtre attend toujours la connexion
            // (`auto_settled`).
            if self.account.is_none() && self.client.is_none() {
                self.auto_login();
            }
            // Essais : `MINELIB_TEST_ACCOUNT=pseudo:motdepasse` crée ce compte au premier
            // lancement (il est ensuite gardé, comme après une inscription à la main).
            if let Some((p, w)) = std::env::var("MINELIB_TEST_ACCOUNT")
                .ok()
                .as_deref()
                .and_then(|v| v.split_once(':'))
                .filter(|_| self.sent.is_none() && self.auto_files.is_none())
            {
                self.sent = Some((p.to_string(), w.to_string()));
                self.send(Cmd::Register {
                    pseudo: p.to_string(),
                    password: w.to_string(),
                });
            }
        }
        // Connexion automatique ratée faute de relais joignable : nouvel essai, en silence.
        if self
            .auto_next
            .is_some_and(|t| std::time::Instant::now() >= t)
        {
            self.auto_next = None;
            if self.account.is_none() && !self.need_totp {
                self.auto_login();
            }
        }
        // Reprise par le relais de secours : il n'a pas encore repris le monde (il attend
        // d'être sûr que le relais du monde est tombé) ; nouvel essai.
        if let Some((since, next)) = self.taking_over {
            let now = std::time::Instant::now();
            if since.elapsed() > TAKEOVER_GIVE_UP {
                self.taking_over = None;
                self.standby = None;
                let m = "Le relais du monde ne répond plus, et son relais de secours non plus."
                    .to_string();
                self.error = Some(m.clone());
                self.game_events.push(Event::Error(m));
            } else if now >= next {
                self.taking_over = Some((since, now + Duration::from_secs(60)));
                self.start_takeover();
            }
        }
        // Monde en pause, ou relais du monde muet : on cherche son relais de secours, sans
        // quitter le relais du monde (il peut repartir). Dès que le relais de secours a
        // repris le monde, la partie continue chez lui.
        let now = std::time::Instant::now();
        let silent = self.standby.is_some()
            && self.last_heard.elapsed() > Duration::from_millis(guard::SILENT_MS);
        // (En veille, le relais du monde ne nous dit plus rien : ce n'est pas un silence.)
        let want_probe = (self.world_paused || silent)
            && self.taking_over.is_none()
            && self.can_take_over()
            && self.dozing.is_none();
        if !want_probe {
            self.probe = None;
            self.probe_next = None;
        } else if self.probe.is_none() && self.probe_next.is_none_or(|t| now >= t) {
            self.probe = self.takeover_client();
            self.probe_next = Some(now + Duration::from_millis(guard::PROBE_MS));
        }
        let mut events = Vec::new();
        if let Some(p) = &self.probe {
            let mut got = Vec::new();
            while let Some(e) = p.poll() {
                got.push(e);
            }
            if got.iter().any(|e| matches!(e, Event::TakenOver { .. })) {
                log::info!("relais de secours : il a repris le monde, la partie continue chez lui");
                self.client = self.probe.take();
                self.link_auto = false;
                self.world_paused = false;
                self.probe_next = None;
                self.last_heard = now;
                events = got;
            } else if got.iter().any(|e| {
                matches!(
                    e,
                    Event::Error(_) | Event::Offline(_) | Event::Lost | Event::LoggedOut
                )
            }) {
                // (Il n'a pas encore repris le monde, ou ne répond pas : nouvel essai.)
                self.probe = None;
            }
        }
        // (v320) Lien par des passeurs : la seconde connexion entre ; entrée, elle remplace la
        // première, et ce qu'elle a dit est lu comme ce que dit la connexion.
        // (v449) Liaison directe ami par ami : le nœud à part, les essais.
        self.tend_iroh(now);
        // (v450) Le lien direct par où passait la connexion du compte vient de se fermer : une
        // connexion neuve a pris sa place, et la perte est lue ici comme si l'ancienne l'avait
        // dite (elle peut mettre dix secondes à le faire, retenue par une demande en cours).
        if self.tend_direct(now, events.is_empty()) {
            events = vec![
                Event::Lost,
                Event::LoggedOut,
                Event::Error("Connexion au relais perdue.".into()),
            ];
        }
        if events.is_empty() {
            if let Some(replay) = self.tend_move(now) {
                events = replay;
                self.last_heard = now;
            }
        }
        let Some(client) = &self.client else { return };
        if events.is_empty() {
            while let Some(e) = client.poll() {
                events.push(e);
            }
            if !events.is_empty() {
                self.last_heard = now;
            }
        }
        // (v425) Ce que le fil de la connexion automatique a lu (`auto_login_soon`), repris
        // après les réponses du relais déjà arrivées et avant de les lire : il l'envoie au jeu
        // avant sa demande au relais, donc une réponse à cette demande ne passe jamais avant.
        if let Some(rx) = &self.auto_files {
            match rx.try_recv() {
                Ok(read) => self.take_auto(read),
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => self.take_auto(None),
            }
        }
        // L'autre relais (partie d'un relais fédéré) n'a pas voulu de nous : retour au
        // relais d'origine.
        let mut go_home = false;
        for e in events {
            // (v446) File commune : la partie visitée nous a pris.
            if let (Event::Joined { room, .. }, Some(v)) = (&e, &mut self.visiting) {
                if !v.joined {
                    v.joined = true;
                    log::info!(
                        "file commune : entré dans la partie {room} du relais « {} »",
                        v.relay_name
                    );
                }
            }
            // (v450) La connexion du compte passait par le lien direct avec un ami, et elle
            // vient de tomber : il n'est plus tenu pour ouvert, quoi que le jeu fasse ensuite
            // de cette perte (relais de secours, retour de veille, sortie de la partie).
            let fell = matches!(e, Event::Lost) && self.direct_on;
            if fell {
                self.direct_fell();
            }
            match e {
                // (v446) File commune : entré en visiteur sur le relais d'une partie en
                // attente. Ce relais ne tient pas le compte : rien n'y est retenu ni demandé.
                Event::LoggedIn {
                    pseudo,
                    fingerprint,
                    totp,
                } if self.visiting.is_some() => {
                    self.busy = None;
                    self.account = Some(Account {
                        pseudo,
                        fingerprint,
                        totp,
                    });
                }
                // (v446) La partie ne nous a pas pris, ou son relais ne répond pas : retour au
                // relais du compte, où la recherche reprend (`take_search_again`).
                Event::Error(m) | Event::Offline(m)
                    if self.visiting.as_ref().is_some_and(|v| !v.joined) =>
                {
                    let relais = self.visiting.as_ref().map_or_else(String::new, |v| v.relay_name.clone());
                    log::info!(
                        "file commune : pas entré dans la partie du relais « {relais} » ({m}) ; retour à notre relais, la recherche y reprend"
                    );
                    // (À dire à notre relais dès qu'on y est revenu : il ne nous proposera
                    // plus ce relais-là pendant un moment.)
                    self.visit_failed = self.visiting.as_ref().map(|v| v.relay_key);
                    self.visit_over = true;
                    self.search_again = true;
                }
                // (v446) La connexion au relais visité est tombée : retour au relais du compte.
                Event::Lost | Event::LoggedOut if self.visiting.is_some() => {
                    let entre = self.visiting.as_ref().is_some_and(|v| v.joined);
                    log::info!("file commune : connexion au relais visité perdue ; retour à notre relais");
                    self.visit_over = true;
                    self.search_again = !entre;
                    if entre {
                        self.game_events.push(Event::RoomClosed);
                    }
                }
                // (v446) Une partie plus ancienne attend sur un autre relais : au jeu de quitter
                // la sienne et d'y aller (`visit`).
                Event::SearchElsewhere { .. } => self.game_events.push(e),
                // (v505) La famille de sa recherche (`room` 0) ou de la partie où l'on entre.
                Event::RoomFamily {
                    room,
                    famille,
                    raison,
                    jusqu_a,
                } => {
                    if room == 0 {
                        self.famille_recherche = famille;
                    } else {
                        self.famille_partie = Some((room, famille, raison, jusqu_a));
                    }
                    self.game_events.push(e);
                }
                // (v446) Tous les joueurs que ce compte a signalés, ceux que le relais
                // connaissait compris : gardés sur ce PC.
                // (v449) Liaison directe ami par ami : ce que dit le relais où l'on est.
                Event::DirectLink {
                    owner,
                    wanted,
                    node,
                } => self.direct_heard(owner, wanted, node),
                Event::Avoids(list) => {
                    let avant = self.avoids.len();
                    for p in list {
                        let low = p.to_ascii_lowercase();
                        if !low.is_empty() && !self.avoids.contains(&low) {
                            self.avoids.push(low);
                        }
                    }
                    let trop = self.avoids.len().saturating_sub(minelib_net::proto::AVOIDS_MAX);
                    self.avoids.drain(..trop);
                    if self.avoids.len() != avant {
                        self.save_avoids();
                    }
                }
                // (v146) Veille : la connexion au relais du monde est fermée, la partie
                // continue par les provinces.
                Event::Dozed { room } => {
                    log::info!("monde {room} : veille (au fond d'un pays)");
                    self.dozing = Some(room);
                    self.doze_sent = false;
                    self.client = None;
                    self.link = None;
                    self.probe = None;
                    self.probe_next = None;
                    self.game_events.push(Event::Dozed { room });
                    break;
                }
                // (v146) De retour au relais du monde (le même) : ce qui attendait part.
                Event::TakenOver { .. } if self.waking.is_some() => {
                    log::info!("veille finie : de retour au relais du monde");
                    self.waking = None;
                    self.wake_next = None;
                    self.wake_fails = 0;
                    self.dozing = None;
                    self.last_heard = now;
                    if let Some(c) = &self.client {
                        for cmd in self.doze_queue.drain(..) {
                            c.send(cmd);
                        }
                    }
                    self.game_events.push(e);
                }
                Event::Error(m) | Event::Offline(m) if self.waking.is_some() => {
                    self.wake_failed(&m);
                    break;
                }
                Event::Lost | Event::LoggedOut if self.waking.is_some() => {
                    self.wake_failed("connexion perdue");
                    break;
                }
                // (Veille refusée par le relais du monde : on n'insiste pas dans ce monde.)
                Event::Error(m) if self.doze_sent && self.dozing.is_none() => {
                    log::info!("veille refusée : {m}");
                }
                Event::Pinned(k) => {
                    if !self.lan_relay {
                        self.relay_key = Some(k);
                        self.new_relay_key = Some(crypto::hex(&k));
                    }
                }
                Event::Progress(p) => {
                    // (v450) La nouvelle connexion commence : ce qu'elle dira compte.
                    self.direct_back = false;
                    self.busy = Some(p.into());
                }
                Event::Identity(key) => self.identity = Some(key),
                Event::LoggedIn {
                    pseudo,
                    fingerprint,
                    totp,
                } => {
                    // (v481) Connecté sans passer par le relais d'un autre PC : c'est le relais
                    // du compte (y revenir plus tard par la liste ne demandera pas de code).
                    if self.going.is_none() && self.away.is_none() {
                        self.home_key = self.relay_at.as_ref().map(|r| r.1);
                    }
                    // (v478) Connecté au relais d'un autre PC où le jeu passait : il y est
                    // désormais (ses jetons d'appareil de confiance sont les siens).
                    if let Some(g) = self.going.take() {
                        if g.code == JoinCode::Sent {
                            log::info!(
                                "relais « {} » : code de double authentification accepté",
                                g.name
                            );
                            self.join_notes.push(JoinNote::CodeOk);
                        }
                        // (v481) Revenu par la liste sur le relais du compte : chez soi.
                        self.away = self.token_key(g.key);
                    }
                    self.busy = None;
                    self.need_totp = false;
                    self.auto_pending = false;
                    self.auto_fails = 0;
                    self.relogin_at_rest = false;
                    // (v279) Ce relais détient bien le compte : il sera joint directement
                    // aux prochains lancements, quoi que dise la liste du DHT.
                    remember_relay(&self.relay_dir);
                    // (v298) Et la ligne à donner à un ami pour qu'il le rejoigne.
                    write_invitation(&self.relay_dir);
                    // Compte gardé sur ce PC : connexion automatique au prochain lancement.
                    if let Some((p, w)) = self.sent.take() {
                        self.login_secret = Some((p.clone(), w.clone()));
                        self.remember(&p, &w);
                    }
                    self.password.clear();
                    self.confirm.clear();
                    self.code.clear();
                    self.new_pseudo = Some(pseudo.clone());
                    // (Dépôt) Ce compte a-t-il reçu le droit de certifier les cartes
                    // (`/fps certifplayer`) ? La réponse règle ce que montre l'aide de /fps.
                    self.client().send(Cmd::CertifRight);
                    // (v446) File commune : les joueurs que ce compte a signalés, gardés sur ce
                    // PC, sont dits à ce relais (un signalement fait ailleurs lui est inconnu) ;
                    // il répond avec ceux qu'il connaissait.
                    self.avoids = read_avoids(&self.avoids_path(&pseudo));
                    // (v449) Liaison directe ami par ami : les oui de ce compte, gardés sur
                    // ce PC.
                    self.direct_yes = read_liens(&self.liens_path(&pseudo));
                    let signales = self.avoids.clone();
                    self.client().send(Cmd::Avoids(signales));
                    // (v446) Revenu d'une partie d'un autre relais qui ne nous a pas pris : ce
                    // relais l'apprend avant que la recherche reprenne.
                    if let Some(relais) = self.visit_failed.take() {
                        self.client().send(Cmd::VisitFailed(relais));
                    }
                    // (v442) Un autre compte, ou un autre relais : rien de ce qu'on savait de
                    // ses mondes ne vaut plus.
                    self.world_states.clear();
                    self.certifs_synced = false;
                    self.certif_right = false;
                    self.owner_tended = false;
                    // (v442) Sur le relais de ce PC, les cartes sont demandées dès la
                    // connexion : celles qui y sont certifiées par ce compte partent alors
                    // dans sa liste signée (`sync_certifs`), sans attendre qu'il ouvre le menu
                    // des cartes FPS.
                    if self.on_own_relay() {
                        self.client().send(Cmd::Maps);
                    }
                    // (v344) Ce PC retient qui a la double authentification : copié sur un
                    // relais qui ne l'avait pas, le compte l'y perd (`AccountCopied`).
                    if totp {
                        self.note_totp(&pseudo, true);
                    }
                    if let Some(relay) = self.copied_without_totp.take().filter(|_| !totp) {
                        // (v522) Pas « réactive-la » : un second secret remplacerait le premier
                        // partout. Ce relais la demandera dès qu'il saura (par l'avis du compte
                        // au dépôt) que le compte en a une.
                        self.info = Some(format!(
                            "Ton compte vient d'être copié sur le relais « {relay} », qui ne \
                             l'avait pas, sans sa double authentification : ce relais ne sait pas \
                             encore que ton compte en a une. Ouvre ton compte une fois sur le PC \
                             où tu l'as activée : elle sera notée au dépôt, et ce relais la \
                             demandera ensuite."
                        ));
                    }
                    self.account = Some(Account {
                        pseudo,
                        fingerprint,
                        totp,
                    });
                    // (v449) Liaison directe ami par ami. Sur le relais d'un autre : on lui
                    // demande qui est son propriétaire et s'il l'accepte avec nous. Si on a
                    // dit oui pour ce relais, l'entrée dans un monde attend un peu le lien
                    // direct (il sert d'abord à recevoir le monde) ; sinon elle part tout de
                    // suite, comme avant.
                    self.direct_owner = None;
                    self.direct_try = None;
                    self.direct_back = false;
                    self.direct_on =
                        std::mem::take(&mut self.direct_entered) || self.direct_through();
                    let ailleurs = !self.on_own_relay()
                        && self.relay_level >= proto::DIRECT_FRIENDS_LEVEL;
                    self.direct_waiting = 0;
                    if ailleurs {
                        self.direct_say(String::new(), None);
                    }
                    let attend = ailleurs
                        && !self.direct_on
                        && (self.join_after_login.is_some() || self.wake_after_login.is_some())
                        && self.direct_yes_here();
                    if attend {
                        log::info!(
                            "liaison directe : l'entrée attend le lien direct avec l'ami ({} s au \
                             plus)",
                            DIRECT_HOLD.as_secs()
                        );
                        self.direct_hold = Some(std::time::Instant::now() + DIRECT_HOLD);
                    } else {
                        self.after_login_joins();
                    }
                    // (v231) Invisible pour ses amis : le relais l'apprend à chaque connexion.
                    // Liste d'amis demandée tout de suite : les demandes d'ami reçues hors
                    // ligne sont annoncées.
                    if let Some(c) = &self.client {
                        if self.invisible {
                            c.send(Cmd::Presence(true));
                        }
                        c.send(Cmd::Friend {
                            pseudo: String::new(),
                            add: false,
                        });
                    }
                }
                // Code 2FA juste : ce PC est de confiance, la 2FA ne sera plus demandée ici.
                // (v478) Sur le relais d'un autre PC, son jeton est gardé à part : celui du
                // relais du compte reste.
                Event::DeviceTrusted { pseudo, token } => self.keep_device_here(&pseudo, &token),
                // (v478) Le relais d'un autre PC où le jeu passe pour un monde demande le code
                // de double authentification (ce PC n'y est pas encore de confiance) : l'écran
                // de chargement le demande (`send_join_code`). Avant, rien ne le disait, et le
                // joueur attendait devant le chargement (Viendax, 7 décembre).
                Event::NeedTotp if self.going.is_some() => {
                    self.busy = None;
                    if let Some(g) = &mut self.going {
                        g.code = JoinCode::Ask { wrong: false };
                        log::info!(
                            "relais « {} » : code de double authentification demandé (sur l'écran de chargement)",
                            g.name
                        );
                    }
                    self.join_notes.push(JoinNote::CodeAsked { wrong: false });
                }
                Event::NeedTotp => {
                    self.busy = None;
                    self.auto_pending = false;
                    self.need_totp = true;
                    self.code.clear();
                    self.focus = 2;
                    self.info =
                        Some("Entre le code de ton appli de double authentification.".into());
                }
                Event::TotpSecret { secret, uri } => {
                    self.busy = None;
                    self.totp_setup = Some((secret, uri));
                }
                Event::TotpOn => {
                    self.busy = None;
                    self.totp_setup = None;
                    self.code.clear();
                    if let Some(a) = &mut self.account {
                        a.totp = true;
                        let p = a.pseudo.clone();
                        self.note_totp(&p, true);
                    }
                    self.info = Some("Double authentification activée.".into());
                }
                // (Secours) À montrer une fois (`Page::Recovery`).
                Event::RecoveryKey(k) => {
                    self.busy = None;
                    self.code.clear();
                    self.recovery_key = Some(k.0);
                }
                // (Secours) Compte retrouvé : la connexion suit avec ce mot de passe.
                Event::Recovered { pseudo, reset } => {
                    self.pseudo = pseudo.clone();
                    self.sent = Some((pseudo, self.password.clone()));
                    self.recover_key.clear();
                    self.info = Some(if reset {
                        "Compte retrouvé : nouveau mot de passe. Sa double authentification est \
                         retirée sur ce relais : réactive-la (une nouvelle clé de secours vient \
                         avec)."
                            .into()
                    } else {
                        "Compte retrouvé et inscrit sur ce relais, qui ne le connaissait pas.".into()
                    });
                }
                Event::TotpOff => {
                    self.busy = None;
                    self.code.clear();
                    if let Some(a) = &mut self.account {
                        a.totp = false;
                        let p = a.pseudo.clone();
                        self.note_totp(&p, false);
                    }
                    self.info = Some("Double authentification désactivée.".into());
                }
                // (v344) Le compte vient d'être copié sur ce relais (il ne l'avait pas), sans
                // sa double authentification : elle ne se copie pas d'un relais à l'autre. Si
                // ce PC la lui connaît, le joueur le sait tout de suite.
                // (v345) Le compte est entier sur ce relais officiel : plus rien à y faire
                // déménager depuis ce PC.
                Event::AccountMoved { pseudo, relay, key } => {
                    let path = self.moved_path(&pseudo);
                    let mut done = std::fs::read_to_string(&path).unwrap_or_default();
                    let hex = crypto::hex(&key);
                    if !done.lines().any(|l| l.trim() == hex) {
                        done.push_str(&hex);
                        done.push('\n');
                        if let Some(d) = path.parent() {
                            let _ = std::fs::create_dir_all(d);
                        }
                        let _ = std::fs::write(&path, done);
                    }
                    self.copied_without_totp = None;
                    self.info = Some(format!(
                        "Ton compte est sur le relais officiel « {relay} », avec sa double \
                         authentification : il y sera trouvé depuis n'importe quel PC."
                    ));
                }
                Event::AccountCopied { pseudo, relay } => {
                    if self.had_totp(&pseudo) {
                        log::warn!(
                            "compte copié sur le relais « {relay} » sans sa double authentification"
                        );
                        self.copied_without_totp = Some(relay);
                    }
                }
                Event::Servers(list) => {
                    self.busy = None;
                    self.servers_base = list;
                    self.compose_servers();
                }
                // (v434) Les mondes à liste d'invités des autres relais où l'on peut entrer.
                Event::GuestServers { kind, list } => {
                    self.guest_found = (kind, list);
                    if kind == self.servers_kind {
                        self.compose_servers();
                    }
                }
                // (v442) L'état de ses mondes sur ce relais, et les mondes publics des relais
                // éteints lus au dépôt.
                Event::WorldStates(list) => {
                    let states: HashMap<String, u8> = list.into_iter().collect();
                    if states != self.world_states {
                        self.world_states = states;
                        self.servers_rev += 1;
                    }
                }
                Event::StoredServers(list) => {
                    self.stored_found = list;
                    if self.servers_kind == 1 {
                        self.compose_servers();
                    }
                }
                Event::CertifsPosted(n) => {
                    log::info!("cartes certifiées : la liste signée de ce compte est au dépôt ({n} carte(s)), lue par tous les relais");
                }
                Event::OwnerAdopted { rights, maps, failed } => {
                    log::info!(
                        "propriétaire : ce que ce compte faisait en son nom est repris par sa clé ({rights} \
                         joueur(s) qui certifient, {maps} carte(s) certifiée(s), {failed} pas repris)"
                    );
                }
                // (v442) Le droit de certifier, retenu ici aussi (le jeu règle son aide avec) :
                // un compte qui l'a reçu porte ses cartes dans sa liste signée.
                Event::CertifRight(ok) => {
                    self.certif_right = ok;
                    self.game_events.push(Event::CertifRight(ok));
                    if ok {
                        self.sync_certifs();
                    }
                }
                // (v240) Clés d'accès : défi reçu (connexion), clé vérifiée par le relais
                // (on se connecte avec les clés du compte de son coffre), clés du compte.
                Event::PasskeyChallenge(challenge) => {
                    if self.passkey_login {
                        self.passkey_login = false;
                        self.busy = Some("Clé d'accès : réponds à la fenêtre de Windows…".into());
                        self.passkey_job = Some(crate::passkeys::start_get(challenge));
                    }
                }
                Event::PasskeyOk {
                    pseudo,
                    vault,
                    device,
                } => self.passkey_verified(pseudo, &vault, device),
                Event::Passkeys(list) => {
                    if self.busy.is_some() && list.len() > self.passkeys.len() {
                        self.info = Some(
                            "Clé d'accès ajoutée : « Se connecter » → « Avec une clé d'accès »."
                                .into(),
                        );
                    }
                    self.busy = None;
                    self.passkeys = list;
                }
                // (v449) Le lien direct vient de tomber et le compte rentre déjà par le lien
                // d'avant (`direct_reenter`, au menu seulement) : ce que la connexion perdue
                // dit encore n'est pas montré au joueur.
                Event::LoggedOut | Event::Error(_) if self.direct_back => {}
                Event::LoggedOut => {
                    self.busy = None;
                    self.account = None;
                    self.party = (0, Vec::new());
                    self.invites.clear();
                    self.forget_friends();
                }
                // Le relais du monde est tombé pendant qu'on joue dans un monde qui a un
                // relais de secours : on y reprend la partie, sans la quitter (la suite de
                // ce que dit l'ancienne connexion ne compte plus).
                Event::Lost if self.can_take_over() && self.taking_over.is_none() => {
                    log::info!("relais du monde perdu : reprise par le relais de secours");
                    self.game_events.push(Event::Error(
                        "Le relais du monde ne répond plus : reprise par son relais de secours…"
                            .into(),
                    ));
                    let now = std::time::Instant::now();
                    self.taking_over = Some((now, now));
                    self.probe = None;
                    break;
                }
                // Le relais de secours n'a pas encore repris le monde, ou ne répond pas :
                // nouvel essai bientôt.
                Event::Offline(m) | Event::Error(m) if self.taking_over.is_some() => {
                    log::debug!("relais de secours : {m} ; nouvel essai");
                    let now = std::time::Instant::now();
                    if let Some(t) = &mut self.taking_over {
                        t.1 = now + Duration::from_millis(guard::PROBE_MS);
                    }
                }
                // (v449) Le lien direct avec un ami est tombé, ou l'ami l'a coupé : au menu, le
                // jeu rentre de nouveau par le lien d'avant, sans rien demander (ce que la
                // connexion dit ensuite de sa perte n'est pas montré au joueur). (v450) En
                // partie ou dans un monde, la perte est dite comme toute perte de connexion :
                // le jeu doit en sortir proprement.
                Event::Lost if fell && self.direct_reenter() => {}
                // (v481) Au menu, la connexion du compte vient de tomber (relais relancé ou
                // arrêté) : le compte n'y est plus connecté. Retour au relais du compte, qui le
                // reconnecte, sans attendre que les listes restent vides (`heal`). La perte est
                // dite comme avant (« Connexion au relais perdue. », qui suit).
                Event::Lost
                    if self.account.is_some()
                        && self.idle
                        && self.going.is_none()
                        && !self.direct_back
                        && self.heal_due() =>
                {
                    self.heal("connexion perdue", false);
                    go_home = true;
                }
                // (v481) Tombée pendant une partie (ou trop tôt après un premier retour) : la
                // perte est dite comme avant, et le compte se reconnecte une fois revenu au
                // menu (`rest_upkeep`), au lieu d'y laisser les listes vides.
                Event::Lost => {
                    if self.account.is_some() {
                        self.relogin_at_rest = true;
                    }
                }
                // Monde en pause, ou qui repart (le jeu garde les modifications du joueur
                // en attendant).
                Event::Paused(p) => {
                    self.world_paused = p;
                    self.game_events.push(e);
                }
                // (Pour les connexions de garant : gardiens des mondes, surveillance
                // mutuelle, relais de région.)
                Event::Beat { .. }
                | Event::WitnessTask { .. }
                | Event::Committee(_)
                | Event::Released { .. }
                | Event::Audit { .. }
                | Event::WorldBeat { .. } => {}
                Event::Standby(at) => {
                    self.standby = at;
                    self.last_heard = std::time::Instant::now();
                }
                Event::StandbyTask { .. } | Event::Replica(_) => {}
                // Le monde est repris : le relais de secours est désormais le relais du
                // monde (il n'a pas lui-même de relais de secours : plus rien à chercher).
                Event::TakenOver { .. } => {
                    self.taking_over = None;
                    self.world_at = self.standby.take();
                    self.world_paused = false;
                    self.probe = None;
                    self.probe_next = None;
                    self.game_events.push(e);
                }
                Event::ShardTicket { ref cert, .. } => {
                    if cert.is_some() {
                        self.cert = cert.clone();
                    }
                    self.game_events.push(e);
                }
                // (v481) Une demande refusée faute de compte pendant le passage sur le relais d'un
                // autre PC, où le compte n'est pas encore connecté (partie entre-temps) : rien à
                // en dire, le passage continue.
                Event::Error(m) if self.going.is_some() && no_account_here(&m) => {
                    log::debug!("relais : « {m} » pendant le passage sur un autre relais (pas encore connecté)");
                }
                // (v481) Le retour au relais du compte est déjà décidé (plus bas) : les autres
                // demandes refusées de la même connexion n'ont rien à dire.
                Event::Error(m) if go_home && no_account_here(&m) => {}
                // (v481) Une demande refusée faute de compte (« Session expirée », connexion
                // fermée) alors que le jeu se croit connecté : la connexion n'a plus le compte
                // (relais relancé, connexion restée sans compte…). Au menu, le jeu revient au
                // relais du compte, qui le reconnecte (`heal`), au lieu de laisser les listes
                // vides jusqu'au relancement (Viendax, 7 décembre : « que le problème
                // n'apparaisse pas ailleurs plus tard »).
                Event::Error(m)
                    if no_account_here(&m)
                        && self.account.is_some()
                        && self.idle
                        && self.heal_due() =>
                {
                    self.heal(&m, true);
                    go_home = true;
                }
                // (v478) Le réveil par le dépôt : ce monde est ouvert sur le relais d'un autre PC
                // (celui de son créateur, rallumé). Ce n'est pas un échec : le jeu l'y rejoint
                // dès qu'il est dans la liste (`seek_upkeep`). Avant, le joueur voyait ce refus,
                // et devait recliquer sur le monde quand la liste le montrait.
                Event::Error(m) if self.stored_wake.is_some() && m.starts_with(OPEN_ELSEWHERE) => {
                    self.seek_open(m);
                }
                // (v478) Le code tapé sur l'écran de chargement pour le relais d'un autre PC est
                // faux : il est redemandé, sans quitter l'écran.
                Event::Error(m)
                    if self.going.as_ref().is_some_and(|g| g.code == JoinCode::Sent)
                        && m == minelib_net::client::error_text(proto::ErrorCode::WrongTotp, "") =>
                {
                    if let Some(g) = &mut self.going {
                        g.code = JoinCode::Ask { wrong: true };
                        log::info!(
                            "relais « {} » : code de double authentification incorrect, redemandé",
                            g.name
                        );
                    }
                    self.join_notes.push(JoinNote::CodeAsked { wrong: true });
                }
                Event::Error(m) => {
                    // (v432) Le réveil par le dépôt s'arrête là ; sans copie au relais, un second
                    // clic prendra celle du PC.
                    if let Some(w) = self.stored_wake.take() {
                        if m.contains("n'a pas gardé ce monde") {
                            self.stored_failed = Some((w.world, std::time::Instant::now()));
                        }
                    }
                    self.seek = None;
                    // (v478) Pas entré sur le relais d'un autre PC (refusé, injoignable, trop
                    // d'essais du code) : retour au relais du compte.
                    go_home |= self.join_after_login.take().is_some()
                        | self.wake_after_login.take().is_some()
                        | self.going.is_some();
                    self.passkey_login = false;
                    self.passkey_key = None;
                    self.busy = None;
                    self.sent = None;
                    self.auto_pending = false;
                    self.error = Some(m.clone());
                    self.game_events.push(Event::Error(m));
                }
                // Pas de relais joignable pendant la connexion automatique : ce n'est pas
                // une erreur du joueur. On réessaie tout seul (5 fois, de plus en plus
                // espacées), sans message ; le jeu s'ouvre en attendant.
                Event::Offline(m) if self.auto_pending && self.auto_fails < 5 => {
                    self.busy = None;
                    self.sent = None;
                    self.auto_pending = false;
                    self.auto_fails += 1;
                    let wait = Duration::from_secs(2 * self.auto_fails as u64);
                    self.auto_next = Some(std::time::Instant::now() + wait);
                    log::info!(
                        "connexion automatique : {m} — nouvel essai dans {} s ({}/5)",
                        wait.as_secs(),
                        self.auto_fails
                    );
                }
                Event::Offline(m) => {
                    go_home |= self.join_after_login.take().is_some()
                        | self.wake_after_login.take().is_some()
                        | self.going.is_some();
                    self.busy = None;
                    self.sent = None;
                    self.auto_pending = false;
                    self.error = Some(m.clone());
                    self.game_events.push(Event::Error(m));
                }
                Event::Link(l) => self.link = Some(l),
                Event::Relay { addr, key } => {
                    self.relay_at = Some((addr, key));
                    self.relay_level = 0;
                    WORLD_RELAY_LEVEL.store(0, std::sync::atomic::Ordering::Relaxed);
                    // (v450) Est-ce le relais de ce PC (`on_own_relay`) ? Sa clé est lue dans
                    // son dossier (il vient peut-être d'être créé) ; et si c'est ce jeu qui l'a
                    // lancé en mode « auto », il est pris en main.
                    self.own_key = minelib_relay::public_key(&self.relay_dir);
                    let became = BECAME_RELAY
                        .lock()
                        .unwrap()
                        .clone()
                        .filter(|h| Some(h.public) == self.own_key);
                    let same = match (&became, &self.became) {
                        (Some(a), Some(b)) => std::sync::Arc::ptr_eq(a, b),
                        (None, None) => true,
                        _ => false,
                    };
                    if !same {
                        // (Un autre relais que celui qu'on avait en main — relancé, par
                        // exemple : tout lui est redit, et le nœud à part, qui servait
                        // l'ancien, est refait dès que plus personne ne s'en sert.)
                        self.became = became;
                        self.direct_told = None;
                        self.friends_stale |= self.friends_node.is_some();
                        self.owner_at = None;
                    }
                    // (v525) Le relais d'un autre appareil : sa clé de signature, pour que le
                    // relais de ce jeu rouvre ses mondes depuis le dépôt quand il sera éteint.
                    if let Some((addr, key)) = self.relay_at.clone() {
                        crate::cles_relais::demander(&self.relay_dir, self.own_key, addr, key);
                    }
                }
                Event::Joined { .. } => {
                    self.stored_wake = None;
                    self.seek = None;
                    self.game_events.push(e);
                }
                Event::RelayLevel(level) => {
                    self.relay_level = level;
                    // (v486) Pour les positions de la construction (`world_relay_plans`).
                    WORLD_RELAY_LEVEL.store(level, std::sync::atomic::Ordering::Relaxed);
                }
                // (v432) Le monde n'est pas encore prêt : on redemande dans une seconde.
                Event::Fetching { done, total } => {
                    // (v478) Il se rouvre par le dépôt : il n'est plus ouvert ailleurs (il
                    // venait d'y être fermé), il n'y est plus cherché.
                    if let Some(s) = self.seek.take() {
                        log::info!(
                            "« {} » : plus ouvert ailleurs, il se rouvre depuis le dépôt",
                            s.name
                        );
                    }
                    if let Some(w) = &mut self.stored_wake {
                        w.next = Some(std::time::Instant::now() + Duration::from_secs(1));
                        if (done, total) != w.seen && total > 0 {
                            w.seen = (done, total);
                            self.fetch_note = Some(format!(
                                "« {} » : sa copie se lit chez les gardiens du dépôt ({done}/{total})…",
                                w.name
                            ));
                        }
                    }
                }
                Event::AccountBackup { pseudo, vault } => {
                    let p = self.backup_path(&pseudo);
                    if let Some(d) = p.parent() {
                        let _ = std::fs::create_dir_all(d);
                    }
                    let _ = std::fs::write(p, vault);
                }
                Event::Leaderboard { friends, list, me } => {
                    self.busy = None;
                    self.leaderboard = Some((friends, list, me));
                    self.rank_asked = 0;
                }
                // (v315) La suite du classement mondial : ajoutée si elle fait bien suite
                // à ce qu'on a (le classement a pu être redemandé entre-temps).
                Event::LeaderboardMore { from, list } => {
                    self.busy = None;
                    if let Some((false, have, _)) = &mut self.leaderboard {
                        if have.len() == from as usize {
                            have.extend(list);
                        }
                    }
                }
                // (v231) Liste d'amis : passée au jeu avec ce qui la suit (où ils sont, demandes).
                Event::Friends(list) => {
                    self.busy = None;
                    self.friends = list;
                }
                Event::FriendInfo {
                    places,
                    requests,
                    invites,
                } => {
                    self.friend_places = places;
                    self.note_friends();
                    // (v242) Le relais garde les invitations jusqu'à la réponse : sa liste fait
                    // foi.
                    self.world_invites = invites;
                    for r in &requests {
                        if self.requests_seen.insert(r.to_lowercase()) {
                            self.new_requests.push(r.clone());
                        }
                    }
                    self.friend_requests = requests;
                    self.game_events.push(Event::Friends(self.friends.clone()));
                }
                // Demande d'ami poussée (annoncée), ou « vous êtes amis » (au jeu).
                Event::FriendAdded { from, mutual } => {
                    if mutual {
                        // Il est maintenant en ligne pour nous, et l'on sait où : liste à jour.
                        if let Some(c) = &self.client {
                            c.send(Cmd::Friend {
                                pseudo: String::new(),
                                add: false,
                            });
                        }
                        self.game_events.push(Event::FriendAdded { from, mutual });
                    } else {
                        if !self
                            .friend_requests
                            .iter()
                            .any(|r| r.eq_ignore_ascii_case(&from))
                        {
                            self.friend_requests.insert(0, from.clone());
                        }
                        // Poussée : il vient de nous ajouter (encore, après un refus) : annoncée.
                        self.requests_seen.insert(from.to_lowercase());
                        self.new_requests.push(from);
                    }
                }
                Event::Invited { from, room, name } => {
                    self.world_invites.retain(|i| !i.from.eq_ignore_ascii_case(&from));
                    self.world_invites.insert(
                        0,
                        crate::friends::WorldInvite {
                            from: from.clone(),
                            room,
                            name: name.clone(),
                            open: room != 0,
                        },
                    );
                    self.game_events.push(Event::Invited { from, room, name });
                }
                e @ (Event::InviteSent(_) | Event::InviteDeclined { .. }) => {
                    self.game_events.push(e)
                }
                Event::Maps(list) => {
                    self.busy = None;
                    self.maps = list;
                    self.maps_rev += 1;
                    // (v442) Les cartes certifiées sur le relais de ce PC avant que les listes
                    // signées existent : portées une fois dans celle de ce compte, s'il a le
                    // droit de certifier, pour que les autres relais les voient certifiées.
                    self.sync_certifs();
                    // (v464) Et la clé du propriétaire, sur son PC.
                    self.tend_owner();
                }
                Event::Party { id, members } => {
                    // Dans un lobby : ses invitations deviennent sans objet.
                    if id != 0 {
                        self.invites.retain(|p| !members.contains(p));
                    }
                    self.party = (id, members);
                }
                Event::PartyInvite(from) => {
                    self.invites.retain(|p| !p.eq_ignore_ascii_case(&from));
                    self.invites.insert(0, from.clone());
                    self.invites.truncate(4);
                    self.game_events.push(Event::PartyInvite(from));
                }
                e @ (Event::Hosted(_)
                | Event::World(_)
                | Event::WorldTerrain(_)
                | Event::HostRefused(_)
                | Event::WorldLimit { .. }
                | Event::Reported(_)
                | Event::Unreported(_)
                | Event::BanDone(_)
                | Event::ServerAdmin(_)
                | Event::Arbitrate { .. }
                | Event::Evidence { .. }
                | Event::Kicked(_)
                | Event::DeleteWorldCode
                | Event::Slain(_)
                | Event::SetGamemode { .. }
                | Event::BulkDone { .. }
                | Event::SetTime { .. }
                | Event::SetWeather { .. }
                | Event::SeedLock { .. }
                | Event::Ops(_)
                | Event::Zeus { .. }
                | Event::BuildSpawn { .. }
                | Event::RespawnReply { .. }
                | Event::PasseurInvitation(_)
                | Event::WorldsForgotten(_)
                | Event::MapProgress(..)
                | Event::MapUploaded(_)
                | Event::MapCertified { .. }
                | Event::CertifPlayer { .. }
                | Event::MapDownloaded { .. }
                | Event::MapFailed(..)
                | Event::Zones { .. }
                | Event::FromZone { .. }
                | Event::PartyGo { .. }
                | Event::Skin { .. }
                | Event::SkinChanged(_)
                | Event::Left
                | Event::PeerJoined { .. }
                | Event::PeerLeft(_)
                | Event::RoomClosed
                | Event::Promoted { .. }
                | Event::GarantTask { .. }
                | Event::BackupIs(_)
                | Event::BuildGarant(_)
                | Event::ShardTask { .. }
                | Event::ShardPeers { .. }
                | Event::RootEdits { .. }
                | Event::Shards(_)
                | Event::Province(_)
                | Event::Provinces(_)
                | Event::Judge { .. }
                | Event::Voice { .. }
                | Event::VoiceFrom { .. }
                | Event::HostChanged(_)
                | Event::FromPeer { .. }
                | Event::Witness { .. }
                | Event::Rtt(_)
                | Event::BuildMatch { .. }
                | Event::MatchPeer { .. }
                | Event::Fast(_)
                | Event::Near(_)
                | Event::NearPos { .. }
                | Event::FromHost(_)) => self.game_events.push(e),
            }
        }
        // (v446) La visite est finie (partie quittée, refusée, relais perdu) : retour au
        // relais du compte.
        if std::mem::take(&mut self.visit_over) && self.visiting.take().is_some() {
            self.relay_at = None;
            // (Ce que le jeu a dit une fois pour toutes à l'ancienne connexion, garant
            // disponible ou non, est à redire à celle du relais du compte.)
            self.link_moved = true;
            go_home = true;
        }
        // (v481) Au menu sans rien en cours : le compte est sur son relais (`rest_upkeep`).
        if !go_home && self.rest_upkeep(std::time::Instant::now()) {
            go_home = true;
        }
        if go_home {
            self.back_home();
        }
    }

    /// (v481) Au menu, rien en cours depuis `REST_HOME` : le compte est sur son relais. Resté
    /// sur celui d'un autre PC (un monde d'ami quitté, une entrée ratée après y être passé),
    /// il y revient : sur le relais d'un autre, la liste ne montre pas ses mondes fermés, et
    /// ses amis sont ceux de ce relais-là (Viendax, 7 décembre : « que le problème
    /// n'apparaisse pas ailleurs plus tard »). Sa connexion tombée pendant une partie
    /// (`relogin_at_rest`) : il se reconnecte, au lieu de laisser les listes vides. Vrai :
    /// retour au relais du compte (`back_home`, fait par `poll`).
    fn rest_upkeep(&mut self, now: std::time::Instant) -> bool {
        let away = self.account.is_some() && self.away.is_some();
        let lost = self.account.is_none() && self.relogin_at_rest && self.heal_due();
        if !(away || lost) || !self.at_rest() {
            self.rest_since = None;
            return false;
        }
        let since = *self.rest_since.get_or_insert(now);
        if now.saturating_duration_since(since) < REST_HOME {
            return false;
        }
        self.rest_since = None;
        if lost {
            self.relogin_at_rest = false;
            self.healed_at = Some(now);
            log::info!(
                "au menu : la connexion du compte était tombée pendant la partie ; retour au relais du compte, qui le reconnecte"
            );
        } else {
            log::info!(
                "au menu, sur le relais d'un autre PC sans rien y faire : retour au relais du compte"
            );
        }
        true
    }

    /// (v481) Le jeu est-il au menu sans rien en cours : ni partie, ni écran de chargement, ni
    /// entrée dans un monde, passage, réveil, lobby, changement de connexion ou connexion au
    /// compte (code à taper compris) ?
    fn at_rest(&self) -> bool {
        self.idle
            && !self.loading
            && !self.join_in_progress()
            && self.visiting.is_none()
            && self.dozing.is_none()
            && self.waking.is_none()
            && self.taking_over.is_none()
            && self.probe.is_none()
            && self.world_at.is_none()
            && self.standby.is_none()
            && self.party.0 == 0
            && self.moving.is_none()
            && self.direct_try.is_none()
            && self.direct_hold.is_none()
            && self.busy.is_none()
            && self.sent.is_none()
            && !self.auto_pending
            && self.auto_files.is_none()
            && self.auto_next.is_none()
            && !self.need_totp
            && !self.passkey_login
            && self.passkey_job.is_none()
    }

    /// (v481) Le jeu dit à chaque image si l'écran de chargement d'un monde est affiché (le
    /// monde se lit, se télécharge ou s'ouvre) : le compte ne change pas de relais pendant ce
    /// temps (`at_rest`).
    pub fn set_loading(&mut self, loading: bool) {
        self.loading = loading;
    }

    /// Retour au relais du compte : la connexion à l'autre relais est fermée, et le compte s'y
    /// reconnecte tout seul (`auto_login`). (v478) Sorti de `poll` : aussi quand le joueur
    /// renonce à un monde d'un autre PC avant d'être connecté à son relais
    /// (`cancel_world_join`).
    fn back_home(&mut self) {
        self.client = None;
        self.account = None;
        self.link = None;
        self.identity = None;
        self.lan_relay = self.lan_before;
        self.going = None;
        self.away = None;
        self.auto_login();
    }

    /// Commande de partie (héberger, rejoindre, quitter).
    /// (v315) Le classement mondial n'est plus coupé : quand la liste affichée (défilée
    /// jusqu'à `scroll`) approche de la fin de ce qu'on a, et que la dernière page reçue
    /// était pleine, la suivante est demandée (une fois).
    pub fn leaderboard_more(&mut self, scroll: usize) {
        let Some((false, list, _)) = &self.leaderboard else {
            return;
        };
        let n = list.len();
        if rank_more(n, scroll, self.rank_asked) {
            self.rank_asked = n;
            self.room(Cmd::LeaderboardMore { from: n as u32 });
        }
    }

    pub fn room(&mut self, cmd: Cmd) {
        // (v146) En veille : quitter le monde n'a rien à dire au relais du monde ; le reste
        // attend qu'on y revienne.
        if self.dozing.is_some() {
            if matches!(cmd, Cmd::Leave) {
                self.end_doze();
            } else {
                if self.doze_queue.len() < 64 {
                    self.doze_queue.push(cmd);
                }
                self.wake();
            }
            return;
        }
        // (v446) File commune : les joueurs signalés sont gardés sur ce PC (ils suivent le
        // compte d'un relais à l'autre) ; et quitter la partie d'un relais visité, c'est
        // revenir au sien.
        match &cmd {
            Cmd::Report(p) => self.note_avoid(&p.clone(), true),
            Cmd::Unreport(p) => self.note_avoid(&p.clone(), false),
            Cmd::Leave if self.visiting.is_some() => {
                self.visit_over = true;
                self.famille_partie = None;
            }
            // (v505) Plus de partie : plus de famille de partie (la suivante redit la sienne).
            Cmd::Leave | Cmd::Join(_) | Cmd::Host { .. } | Cmd::Search { .. } => {
                self.famille_partie = None;
            }
            _ => {}
        }
        // (v446) En visiteur, seul ce qui sert à jouer la partie part au relais visité : le
        // reste (amis, classement, lobby, mondes, garant) est pour le relais du compte, et
        // attendra qu'on y soit revenu.
        if self.visiting.is_some() && !visitor_cmd(&cmd) {
            return;
        }
        if self.logged_in() {
            // (v505) Une recherche : la famille d'abord (le relais met ensemble ceux de la même
            // famille).
            if matches!(cmd, Cmd::Search { .. }) && self.famille != 0 {
                self.famille_recherche = 0;
                let famille = self.famille;
                self.client().send(Cmd::Famille(famille));
                self.famille_dite = Some((self.famille, std::time::Instant::now()));
            }
            // (v320) Une partie s'ouvre peut-être : pas de changement de connexion pendant ce
            // temps (elle s'ouvre sur celle-ci).
            // (v481) Une invitation acceptée aussi : le relais y fait entrer.
            if matches!(
                cmd,
                Cmd::Join(_) | Cmd::Host { .. } | Cmd::Search { .. } | Cmd::Party { .. }
            ) || matches!(cmd, Cmd::InviteReply { reply, .. } if reply == proto::INVITE_ACCEPT)
            {
                self.room_at = Some(std::time::Instant::now());
            }
            self.client().send(cmd);
        }
    }

    /// (v320) Le jeu dit à chaque image s'il est au menu, sans partie ni recherche en cours.
    pub fn set_idle(&mut self, idle: bool) {
        self.idle = idle;
    }

    /// (v320) La connexion au relais vient de changer (elle passe par des passeurs) : vrai
    /// une fois. Ce que le jeu a dit à l'ancienne une fois pour toutes (garant, passeur)
    /// est à redire à la nouvelle.
    pub fn take_link_moved(&mut self) -> bool {
        std::mem::take(&mut self.link_moved)
    }

    /// (v320) Lien avec le relais du monde par des passeurs. Le joueur y entre d'abord par
    /// les serveurs relais d'iroh (un tiers au débit limité : 45 Ko/s mesurés, de quoi se
    /// connecter et discuter, pas de recevoir un monde ni de jouer en FPS à 256 tick).
    /// Au menu, si ce relais a des passeurs, une seconde connexion du compte s'ouvre par
    /// une route qu'il donne (`Node::tunnel_by_passeurs`, depuis un nœud iroh à part : iroh
    /// ferait partir une connexion de plus par le chemin déjà choisi), et entre comme la
    /// première (mot de passe de la session, appareil de confiance : rien à redemander).
    /// Entrée, elle remplace la première, qui se ferme. Ratée, la première reste, et un
    /// nouvel essai a lieu plus tard. Rien ne change pour le joueur, sinon le débit.
    fn tend_move(&mut self, now: std::time::Instant) -> Option<Vec<Event>> {
        if let Some(m) = &mut self.moving {
            // (Le joueur ouvre une partie, ou fait autre chose : on laisse tomber.)
            // (v449) Une liaison directe qu'une entrée dans un monde attend : le jeu n'est
            // plus au menu, mais rien n'a encore commencé.
            let held = m.direct.is_some() && self.direct_hold.is_some();
            let mut failed: Option<String> =
                (!self.idle && !held).then(|| "partie en cours".into());
            // (Un lobby rejoint entre-temps : changer de connexion l'en sortirait.)
            if m.direct.is_some() && self.party.0 != 0 {
                failed = Some("lobby rejoint entre-temps".into());
            }
            while failed.is_none() {
                let Some(e) = m.client.poll() else { break };
                match &e {
                    Event::LoggedIn { .. } => m.ready = Some(now),
                    Event::NeedTotp => failed = Some("code 2FA demandé".into()),
                    Event::Error(t) | Event::Offline(t) => failed = Some(t.clone()),
                    Event::Lost | Event::LoggedOut => failed = Some("connexion perdue".into()),
                    _ => {}
                }
                m.said.push(e);
            }
            if failed.is_none() && m.ready.is_none() && m.since.elapsed() > Duration::from_secs(30)
            {
                failed = Some("délai dépassé".into());
            }
            // (Entrée, mais la première attend toujours une réponse : la remplacer la
            // perdrait. Elle reste.)
            if failed.is_none() && m.ready.is_some_and(|t| t.elapsed() > Duration::from_secs(10)) {
                failed = Some("une demande en cours sur la première connexion".into());
            }
            if let Some(why) = failed {
                let direct = m.direct.is_some();
                self.moving = None;
                if direct {
                    self.direct_failed(&why);
                    return None;
                }
                self.move_fails = self.move_fails.saturating_add(1);
                let wait = move_wait(self.move_fails);
                self.move_next = Some(now + wait);
                log::info!(
                    "lien vers le relais : pas par des passeurs ({why}) — nouvel essai dans {} min",
                    wait.as_secs() / 60
                );
                return None;
            }
            // Entrée : elle remplace la première quand celle-ci n'attend plus de réponse.
            if m.ready.is_none() || self.busy.is_some() {
                return None;
            }
            let m = self.moving.take()?;
            if let Some((node, addr)) = m.slot.lock().unwrap().take() {
                if let Some((back, key, avant)) = m.after.clone() {
                    // (v450) Le nœud à part du lien direct est gardé à part : celui du lien
                    // d'avant (par des passeurs) reste, pour y repasser.
                    if let Some(n) = self.direct_link.take().and_then(|l| l.node) {
                        close_node(n);
                    }
                    self.direct_link = Some(DirectLink {
                        node: Some(node),
                        addr,
                        back,
                        key,
                        avant,
                        since: now,
                        checked: now,
                    });
                } else {
                    self.link_node = Some(node);
                    self.passeur_link = Some((addr, m.relay));
                }
            }
            self.client = Some(m.client);
            self.link_moved = true;
            match &m.direct {
                Some(owner) => {
                    self.direct_entered = true;
                    // (v450) Les essais ratés d'avant ne sont oubliés que si ce lien tient
                    // (`direct_fell`).
                    self.direct_next = None;
                    log::info!(
                        "lien vers le relais : il passe maintenant par la liaison directe avec \
                         « {owner} » ({:.1} s après le début de l'essai)",
                        m.since.elapsed().as_secs_f32()
                    );
                }
                None => {
                    self.move_fails = 0;
                    self.move_next = None;
                    log::info!("lien vers le relais : il passe maintenant par des passeurs");
                }
            }
            return Some(m.said);
        }
        let (node, key) = self.move_wanted(now)?;
        let (pseudo, password) = self.login_secret.clone().or_else(|| self.remembered())?;
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        let device = self.device_here(&pseudo);
        let slot: std::sync::Arc<std::sync::Mutex<Option<(minelib_p2p::Node, String)>>> =
            std::sync::Arc::default();
        let put = slot.clone();
        let dir = self.relay_dir.clone();
        let mut failed: Vec<[u8; 32]> = Vec::new();
        // 0 : à ouvrir ; 1 : ouvert (une reconnexion plus tard fait comme le jeu d'habitude) ;
        // 2 : raté (la seconde connexion ne cherche pas d'autre chemin : la première reste).
        let mut state = 0u8;
        let client = Client::spawn_by_passeurs(Box::new(move || match state {
            0 => {
                state = 2;
                // (Essais : sans serveur d'iroh.)
                let n = if cfg!(test) {
                    minelib_p2p::Node::start_offline()?
                } else {
                    minelib_p2p::Node::start_private()?
                };
                let addr = n.tunnel_by_passeurs(node, Duration::from_secs(6))?.to_string();
                *put.lock().unwrap() = Some((n, addr.clone()));
                state = 1;
                Ok((addr, Some(key)))
            }
            1 => auto_relay(&dir, &mut failed),
            _ => Err(anyhow::anyhow!("pas de route par des passeurs")),
        }));
        client.send(Cmd::Login {
            pseudo,
            password,
            totp: None,
            backup,
            device,
        });
        log::info!("lien vers le relais : essai par des passeurs");
        self.moving = Some(Moving {
            client,
            said: Vec::new(),
            since: now,
            ready: None,
            relay: node,
            slot,
            direct: None,
            after: None,
        });
        None
    }

    /// (v320) Faut-il essayer de passer par des passeurs, et vers quel relais (nœud, clé) ?
    fn move_wanted(&self, now: std::time::Instant) -> Option<([u8; 32], [u8; 32])> {
        if !self.idle || !self.link_auto || self.busy.is_some() || self.client.is_none() {
            return None;
        }
        // (v449) Une liaison directe avec un ami est en service ou en cours d'essai.
        if self.direct_on || self.direct_try.is_some() {
            return None;
        }
        let a = self.account.as_ref()?;
        if self.dozing.is_some()
            || self.waking.is_some()
            || self.taking_over.is_some()
            || self.probe.is_some()
            || self.world_at.is_some()
            || self.standby.is_some()
            || self.party.0 != 0
            || self.join_after_login.is_some()
            || self.wake_after_login.is_some()
            || self.room_at.is_some_and(|t| t.elapsed() < Duration::from_secs(20))
            || self.move_next.is_some_and(|t| now < t)
            || !minelib_net::fast::passeurs_known()
            // (v327) Par nos serveurs relais d'iroh, le lien est déjà rapide, et aucun joueur
            // n'y voit l'adresse de personne : pas de passeur (un joueur volontaire, qui verrait
            // la sienne) pour ce lien.
            || minelib_p2p::own_relays_in_use()
        {
            return None;
        }
        let ad = CHOSEN.lock().unwrap().clone()?;
        // Déjà rapide : par des passeurs (et toujours : iroh ne l'a pas fait passer par ses
        // serveurs), ou en direct (`hote_direct=true` des deux côtés).
        if minelib_p2p::node_direct(ad.node) == Some(true) {
            return None;
        }
        // Entrer de nouveau sans rien demander au joueur : le mot de passe de la session, et
        // l'appareil de confiance si le compte a la double authentification.
        let (pseudo, _) = self.login_secret.clone().or_else(|| self.remembered())?;
        if !pseudo.eq_ignore_ascii_case(&a.pseudo) || (a.totp && self.device_here(&pseudo).is_none()) {
            return None;
        }
        Some((ad.node, ad.noise))
    }

    /// (v146) Peut-on se mettre en veille (et revenir) : connecté au relais du monde, avec
    /// le certificat et la clé du compte, sans reprise ni pause en cours.
    pub fn can_doze(&self) -> bool {
        self.dozing.is_none()
            && !self.doze_sent
            && self.client.is_some()
            && self.logged_in()
            && self.cert.is_some()
            && self.identity.is_some()
            && self.relay_at.is_some()
            && self.taking_over.is_none()
            && self.probe.is_none()
            && !self.world_paused
    }

    /// (v146) Au fond d'un pays : veille (le relais du monde n'a plus rien à nous dire).
    pub fn doze(&mut self, room: u64) {
        if !self.can_doze() {
            return;
        }
        self.doze_sent = true;
        if let Some(c) = &self.client {
            c.send(Cmd::Doze { room });
        }
    }

    pub fn dozing(&self) -> bool {
        self.dozing.is_some()
    }

    /// (v146) Retour au relais du monde après la veille : connexion neuve, avec le
    /// certificat de la clé du compte (ni mot de passe ni code à redemander).
    pub fn wake(&mut self) {
        let Some(room) = self.dozing else {
            return;
        };
        let now = std::time::Instant::now();
        if self.waking.is_some() || self.wake_next.is_some_and(|t| now < t) {
            return;
        }
        let (Some(cert), Some(key), Some((addr, rkey))) = (
            self.cert.clone(),
            self.identity.clone(),
            self.relay_at.clone(),
        ) else {
            return;
        };
        let client = Client::spawn(addr, Some(rkey));
        client.send(Cmd::Wake { room, cert, key });
        self.client = Some(client);
        self.link_auto = false;
        self.waking = Some(now);
    }

    /// Retour raté : nouvel essai bientôt ; au bout de quelques-uns, on quitte le monde.
    fn wake_failed(&mut self, why: &str) {
        log::warn!("retour au relais du monde raté : {why}");
        self.client = None;
        self.link = None;
        self.waking = None;
        self.wake_fails += 1;
        if self.wake_fails >= WAKE_GIVE_UP {
            self.end_doze();
            self.game_events.push(Event::RoomClosed);
            return;
        }
        self.wake_next = Some(std::time::Instant::now() + WAKE_RETRY);
    }

    /// (v146) Fin de la veille sans revenir dans le monde (on le quitte) : la session du
    /// compte se rouvre.
    fn end_doze(&mut self) {
        if self.dozing.take().is_none() {
            return;
        }
        self.doze_queue.clear();
        self.waking = None;
        self.wake_next = None;
        self.wake_fails = 0;
        self.client = None;
        self.link = None;
        if self.remembered().is_some() {
            self.auto_login();
        } else {
            self.account = None;
        }
    }

    /// (v240) Connexion par une clé d'accès : un défi du relais d'abord (suite :
    /// `Event::PasskeyChallenge`, puis la fenêtre de Windows dans un fil de fond).
    fn passkey_login_start(&mut self) {
        self.passkey_login = true;
        self.passkey_key = None;
        self.send(Cmd::PasskeyChallenge);
    }

    /// (v240) Nouvelle clé d'accès pour le compte connecté (fenêtre de Windows, dans un fil
    /// de fond ; suite dans `passkey_upkeep`).
    fn passkey_add_start(&mut self) {
        let (Some(a), Some((_, password))) = (self.account.clone(), self.login_secret.clone())
        else {
            self.error = Some("Reconnecte-toi avec ton mot de passe d'abord.".into());
            return;
        };
        self.error = None;
        self.info = None;
        self.busy = Some("Clé d'accès : réponds à la fenêtre de Windows…".into());
        self.passkey_job = Some(crate::passkeys::start_create(a.pseudo, password));
    }

    /// (v240) Réponse de la fenêtre de Windows (fil de fond).
    fn passkey_upkeep(&mut self) {
        let Some(rx) = &self.passkey_job else {
            return;
        };
        let done = match rx.try_recv() {
            Ok(d) => d,
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.passkey_job = None;
                self.busy = None;
                return;
            }
        };
        self.passkey_job = None;
        match done {
            crate::passkeys::Done::Created {
                result: Ok(c),
                key,
                keys,
            } => {
                self.busy = Some("Enregistrement de la clé d'accès…".into());
                self.client().send(Cmd::PasskeyAdd {
                    id: c.id,
                    authenticator_data: c.authenticator_data,
                    vault: crypto::seal(&key, &keys),
                    name: crate::passkeys::new_name(),
                });
            }
            crate::passkeys::Done::Got(Ok(a)) => {
                match minelib_net::passkey::parse_user_handle(&a.user_handle) {
                    Some((key, pseudo)) => {
                        self.passkey_key = Some(key);
                        self.pseudo = pseudo.clone();
                        self.busy = Some("Vérification de la clé d'accès…".into());
                        self.client().send(Cmd::PasskeyLogin {
                            pseudo,
                            id: a.id,
                            authenticator_data: a.authenticator_data,
                            signature: a.signature,
                        });
                    }
                    None => {
                        self.busy = None;
                        self.error = Some("Cette clé d'accès n'est pas une clé de Minelib.".into());
                    }
                }
            }
            crate::passkeys::Done::Created { result: Err(e), .. }
            | crate::passkeys::Done::Got(Err(e)) => {
                self.busy = None;
                self.error = Some(e);
            }
        }
    }

    /// (v240) Clé d'accès vérifiée par le relais : son coffre donne les clés du compte, avec
    /// lesquelles on se connecte (comme avec le mot de passe, gardées pour la suite) ; ce PC
    /// est de confiance (pas de 2FA).
    fn passkey_verified(&mut self, pseudo: String, vault: &[u8], device: [u8; 32]) {
        let keys = self
            .passkey_key
            .take()
            .and_then(|k| crypto::open(&k, vault).ok())
            .and_then(|raw| crypto::keys_from_bytes(&raw));
        let Some(keys) = keys else {
            self.busy = None;
            self.error = Some("Coffre de la clé d'accès illisible.".into());
            return;
        };
        self.keep_device_here(&pseudo, &device);
        let password = crypto::keys_as_password(&keys);
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        self.sent = Some((pseudo.clone(), password.clone()));
        self.pseudo = pseudo.clone();
        self.send(Cmd::Login {
            pseudo,
            password,
            totp: None,
            backup,
            device: Some(device),
        });
    }

    /// (v231) Déconnexion voulue : rien des amis de ce compte ne reste (un autre compte peut se
    /// connecter ensuite).
    fn forget_friends(&mut self) {
        self.passkeys.clear();
        self.passkeys_asked = false;
        self.friends.clear();
        self.friend_places.clear();
        self.world_invites.clear();
        self.friend_requests.clear();
        self.new_requests.clear();
        self.requests_seen.clear();
    }

    /// Dossier du relais (le nœud iroh du jeu est gardé à côté).
    /// Peut-on reprendre la partie sur le relais de secours de son monde ?
    fn can_take_over(&self) -> bool {
        self.standby.is_some() && self.cert.is_some() && self.identity.is_some()
    }

    /// Le relais du monde est tombé : nouvelle connexion, au relais de secours du monde
    /// (directement, sinon par un tunnel iroh vers son hôte), avec le certificat de la clé
    /// du compte.
    fn start_takeover(&mut self) {
        if let Some(c) = self.takeover_client() {
            self.client = Some(c);
            self.link_auto = false;
        }
    }

    /// Connexion au relais de secours du monde, qui demande à y reprendre la partie.
    fn takeover_client(&self) -> Option<Client> {
        let (Some(at), Some(cert), Some(key)) = (
            self.standby.clone(),
            self.cert.clone(),
            self.identity.clone(),
        ) else {
            return None;
        };
        let dir = self.relay_dir();
        let expect = at.clone();
        let client = Client::spawn_resolved(Box::new(move || {
            if let Ok(a) = at.addr.parse::<SocketAddr>() {
                if TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok() {
                    return Ok((at.addr.clone(), Some(at.key)));
                }
            }
            let n =
                p2p_node(&dir).ok_or_else(|| anyhow::anyhow!("relais de secours injoignable"))?;
            Ok((n.tunnel(at.node)?.to_string(), Some(at.key)))
        }));
        client.send(Cmd::Takeover {
            cert,
            key,
            expect: Some(expect),
        });
        Some(client)
    }

    /// Quitter un monde : plus de relais de secours à rejoindre.
    pub fn forget_standby(&mut self) {
        self.doze_sent = false;
        self.end_doze();
        self.standby = None;
        self.world_at = None;
        self.taking_over = None;
        self.world_paused = false;
        self.probe = None;
        self.probe_next = None;
    }

    /// Le jeu se ferme : si ce PC tient un relais, les mondes qui ont un relais de secours
    /// lui sont confiés tout de suite (sans attendre que les gardiens remarquent son
    /// silence).
    ///
    /// (v452) Aussi pour le relais que ce jeu a lancé en mode « auto » (le réglage de tout
    /// le monde), décision de Viendax du 5 décembre : avant, seul le relais « intégré »
    /// (adresse du relais réglée à la main) confiait ses mondes ; en « auto », ça ne s'était
    /// jamais fait.
    pub fn release_relay(&self) {
        let handed = self.with_launched_relay(|h| h.release());
        if let Some(n) = handed.filter(|n| *n > 0) {
            log::info!("relais de ce PC : {n} monde(s) confié(s) à leur relais de secours");
            // Le temps que les messages partent.
            std::thread::sleep(Duration::from_millis(300));
        }
    }

    /// (v459) Le jeu se ferme : le relais de ce PC range ses mondes (`Handle::put_away_worlds`) :
    /// ceux qui ont un relais de secours lui sont confiés, les autres s'endorment, et la
    /// nouvelle version de chaque monde public part au dépôt, son bail rendu ensuite. Le jeu
    /// attend que `relay_worlds_out` tombe à zéro. Sans relais lancé par ce jeu : rien.
    pub fn put_away_relay(&self) -> minelib_relay::PutAway {
        self.with_launched_relay(|h| h.put_away_worlds()).unwrap_or_default()
    }

    /// (v466) Un monde public repris par le relais de secours de ce jeu, qui s'est arrêté sans
    /// le confier à un autre (`garant_worker::take_repris`) : au relais de ce PC, qui en pose la
    /// suite au dépôt (`minelib_relay::Handle::adopt_taken`).
    /// (v470) Le relais de secours de ce jeu sert le monde public `world` (de `home`), repris
    /// après l'arrêt net du PC qui le servait (`on`), ou plus : le relais de ce PC en tient le
    /// bail au dépôt pendant ce temps (`minelib_relay::Handle::hold_for_standby`).
    pub fn hold_for_standby(&self, home: [u8; 32], world: &str, on: bool) {
        if self.with_launched_relay(|h| h.hold_for_standby(home, world, on)).is_none() && on {
            log::warn!(
                "monde {world} repris par le relais de secours de ce jeu : ce jeu ne tient pas le \
                 relais de ce PC, son bail n'est pas tenu au dépôt"
            );
        }
    }

    pub fn adopt_taken(&self, r: minelib_relay::Repris) {
        let name = r.name().to_string();
        match self.with_launched_relay(|h| h.adopt_taken(r)) {
            Some(true) => log::info!(
                "monde « {name} » repris par le relais de secours de ce jeu : le relais de ce PC en \
                 pose la suite au dépôt"
            ),
            // (Le relais dit pourquoi dans le journal.)
            Some(false) => {}
            None => log::warn!(
                "monde « {name} » repris par le relais de secours de ce jeu : ce jeu ne tient pas le \
                 relais de ce PC, sa suite n'est pas posée au dépôt"
            ),
        }
    }

    /// (v459) Mondes que le relais de ce PC doit encore poser au dépôt avant que le jeu ne se
    /// ferme (voir `put_away_relay`).
    pub fn relay_worlds_out(&self) -> usize {
        self.with_launched_relay(|h| h.worlds_out()).unwrap_or(0)
    }

    /// (v459) Le jeu ne se ferme plus (mise à jour impossible) : son relais repart comme avant.
    pub fn cancel_put_away(&self) {
        self.with_launched_relay(|h| h.cancel_put_away());
    }

    /// (v452) Le relais que ce jeu a lancé, intégré ou devenu le relais en mode « auto »,
    /// que le compte y soit connecté ou non (`relay_handle` ne le connaît qu'une fois le
    /// compte passé par lui).
    fn with_launched_relay<R>(&self, f: impl FnOnce(&minelib_relay::Handle) -> R) -> Option<R> {
        let became = BECAME_RELAY.lock().unwrap().clone();
        self.embedded.as_ref().or(became.as_deref()).map(f)
    }

    pub fn relay_dir(&self) -> PathBuf {
        self.relay_dir.clone()
    }

    /// (v325) Le relais du monde où l'on est (le relais de secours qui l'a repris, sinon
    /// celui du compte), en hexadécimal : avec la clé du monde, ce qui désigne une copie en
    /// ligne (`online_copies`). Vide s'il n'est pas connu.
    /// (v350) Le relais connecté garde-t-il les mondes endormis (`Cmd::WakeKept`) ?
    pub fn relay_keeps_worlds(&self) -> bool {
        self.relay_level >= minelib_net::proto::RELAY_KEEPS_WORLDS
    }

    /// (v432) Le relais connecté garde ses mondes publics au dépôt, et rouvre ceux d'un relais
    /// éteint depuis leur copie (`Cmd::WakeStored`) ?
    pub fn relay_stores_worlds(&self) -> bool {
        self.relay_level >= minelib_net::proto::WORLDS_STORED_LEVEL
    }

    /// (v432) Réveille le monde endormi `world` par le relais connecté, au besoin depuis sa
    /// copie au dépôt : `home`, le relais du monde (zéro : celui-ci). Le jeu redemande tant que
    /// le relais répond « pas encore » (deux minutes au plus).
    pub fn wake_stored(&mut self, home: [u8; 32], world: &str, name: &str) {
        self.stored_failed = None;
        self.stored_wake = Some(StoredWake {
            home,
            world: world.to_string(),
            name: name.to_string(),
            until: std::time::Instant::now() + Duration::from_secs(120),
            next: None,
            seen: (0, 0),
        });
        log::info!("réveil du monde {world} par le relais (copie au dépôt au besoin)");
        self.room(Cmd::WakeStored {
            home,
            world: world.to_string(),
        });
    }

    /// (v432) Le dernier réveil de ce monde par le relais a-t-il échoué faute de copie au
    /// relais, il y a moins de dix secondes ? (Un second clic prend alors la copie du PC.)
    pub fn stored_failed(&self, world: &str) -> bool {
        self.stored_failed
            .as_ref()
            .is_some_and(|(w, t)| w == world && t.elapsed() < Duration::from_secs(10))
    }

    /// (v432) Ce que le réveil par le dépôt a à dire au joueur (une fois).
    pub fn take_fetch_note(&mut self) -> Option<String> {
        self.fetch_note.take()
    }

    /// (v432) Redemande le monde quand il est temps, ou abandonne passé le délai.
    fn stored_upkeep(&mut self) {
        let now = std::time::Instant::now();
        let Some(w) = &mut self.stored_wake else {
            return;
        };
        if now >= w.until {
            let name = w.name.clone();
            self.stored_wake = None;
            let m = format!("« {name} » ne s'est pas ouvert à temps : réessaie dans un moment.");
            self.error = Some(m.clone());
            self.game_events.push(Event::Error(m));
            return;
        }
        if w.next.is_some_and(|t| now >= t) {
            w.next = None;
            let (home, world) = (w.home, w.world.clone());
            self.room(Cmd::WakeStored { home, world });
        }
    }

    pub fn relay_hex(&self) -> String {
        self.world_at
            .as_ref()
            .map(|a| a.key)
            .or(self.relay_at.as_ref().map(|r| r.1))
            .or(self.relay_key)
            .map_or_else(String::new, |k| crypto::hex(&k))
    }

    /// De quoi ouvrir une deuxième connexion du compte, de garant : relais joint,
    /// identifiants de la session, appareil de confiance (pas de 2FA à redemander).
    pub fn garant_login(&self) -> Option<crate::garant_worker::Login> {
        // (v446) En visiteur sur le relais d'une partie de la file commune : pas de deuxième
        // connexion. Elle entrerait avec le mot de passe de la session, que ce relais-là
        // (choisi par la file, pas par le joueur) ne doit jamais recevoir.
        if self.visiting.is_some() {
            return None;
        }
        let votes = Some(self.relay_dir.with_file_name("votes_temoin.txt"));
        // Monde repris : chez le relais qui le sert, par le certificat de la clé du compte.
        if let Some(at) = self.world_at.clone() {
            let (Some(cert), Some(key)) = (self.cert.clone(), self.identity.clone()) else {
                return None;
            };
            return Some(crate::garant_worker::Login {
                addr: at.addr.clone(),
                key: at.key,
                pseudo: cert.pseudo.clone(),
                password: String::new(),
                device: None,
                node_dir: Some(self.relay_dir.clone()),
                votes,
                takeover: Some(crate::garant_worker::CertLogin { at, cert, key }),
            });
        }
        let (addr, key) = self.relay_at.clone()?;
        let (pseudo, password) = self.login_secret.clone().or_else(|| self.remembered())?;
        if !self.logged_in() || !pseudo.eq_ignore_ascii_case(&self.pseudo()) {
            return None;
        }
        let device = self.device_here(&pseudo);
        Some(crate::garant_worker::Login {
            addr,
            key,
            pseudo,
            password,
            device,
            node_dir: Some(self.relay_dir.clone()),
            votes,
            takeover: None,
        })
    }

    /// (v147) De quoi prêter sa connexion de garant à son pays, qui l'appelle (il choisit
    /// lui-même les hôtes de ses provinces) : par le certificat de la clé du compte, à
    /// l'adresse du relais du pays.
    pub fn pays_garant_login(
        &self,
        call: &proto::GarantCall,
    ) -> Option<crate::garant_worker::Login> {
        let (Some(cert), Some(key)) = (self.cert.clone(), self.identity.clone()) else {
            return None;
        };
        let at = proto::StandbyAt {
            node: call.at.node,
            addr: call.at.addr.clone(),
            key: call.at.key,
            room: 0,
            pseudo: String::new(),
            root: [0; 32],
        };
        Some(crate::garant_worker::Login {
            addr: call.at.addr.clone(),
            key: call.at.key,
            pseudo: cert.pseudo.clone(),
            password: String::new(),
            device: None,
            node_dir: Some(self.relay_dir.clone()),
            votes: Some(self.relay_dir.with_file_name("votes_temoin.txt")),
            takeover: Some(crate::garant_worker::CertLogin { at, cert, key }),
        })
    }

    pub fn pseudo(&self) -> String {
        self.account
            .as_ref()
            .map_or(String::new(), |a| a.pseudo.clone())
    }

    /// (v446) File commune : une partie FPS attend des joueurs sur un autre relais (son avis au
    /// dépôt, envoyé par notre relais : `Event::SearchElsewhere`). Le jeu y entre en
    /// **visiteur**, par la clé du compte : ni mot de passe, ni preuve de mot de passe, ni
    /// coffre ne partent vers ce relais (à la différence de `join_elsewhere`, où le joueur a
    /// choisi le relais lui-même). Faux si ce n'est pas possible (pas connecté).
    pub fn visit(&mut self, relay_key: [u8; 32], relay_node: [u8; 32], relay_name: &str, room: u64, map_sig: [u8; 32]) -> bool {
        if relay_node == [0; 32] {
            return false;
        }
        // Toujours par un tunnel vers son nœud (aucune adresse IP d'un côté ni de l'autre),
        // même s'il est sur le réseau de la maison ; sa clé est celle que l'avis a dite, et le
        // canal chiffré la vérifie.
        let dir = self.relay_dir.clone();
        self.visit_by(
            Box::new(move || {
                let n = p2p_node(&dir).ok_or_else(|| anyhow::anyhow!("relais injoignable"))?;
                Ok((n.tunnel(relay_node)?.to_string(), Some(relay_key)))
            }),
            relay_key,
            relay_name,
            room,
            map_sig,
        )
    }

    /// (v446) `visit`, le relais étant joint par `resolve` (essais : en direct).
    fn visit_by(
        &mut self,
        resolve: minelib_net::client::Resolver,
        relay_key: [u8; 32],
        relay_name: &str,
        room: u64,
        map_sig: [u8; 32],
    ) -> bool {
        let (Some(key), true) = (self.identity.clone(), self.logged_in()) else {
            return false;
        };
        if self.visiting.is_some() {
            return false;
        }
        let pseudo = self.pseudo();
        log::info!(
            "file commune : la partie {room} attend des joueurs sur le relais « {relay_name} » : on y entre en visiteur (par le réseau, sans mot de passe ni coffre)"
        );
        // (Une seconde connexion au relais du compte était peut-être en train de s'ouvrir par
        // des passeurs : elle n'a plus lieu d'être, et ne doit pas remplacer celle-ci.)
        self.moving = None;
        self.link_auto = false;
        self.client = Some(Client::spawn_resolved(resolve));
        // (La clé du relais d'origine reste celle des options, comme pour `go_elsewhere`.)
        self.lan_before = self.lan_relay;
        self.lan_relay = true;
        self.link = None;
        self.relay_at = None;
        self.servers.clear();
        self.servers_base.clear();
        self.far_off.clear();
        self.servers_rev += 1;
        self.party = (0, Vec::new());
        self.join_after_login = None;
        self.wake_after_login = None;
        self.visiting = Some(Visit {
            relay_key,
            relay_name: relay_name.to_string(),
            joined: false,
            skin_due: true,
        });
        self.visit_over = false;
        self.search_again = false;
        if let Some(c) = &self.client {
            // (v505) La famille de sa recherche (celle que son relais lui a dite), avant
            // d'entrer : une partie d'une autre famille ne le prendrait pas.
            let famille = if self.famille_recherche != 0 {
                self.famille_recherche
            } else {
                self.famille
            };
            if famille != 0 {
                c.send(Cmd::Famille(famille));
            }
            c.send(Cmd::Visit {
                pseudo,
                key,
                room,
                map_sig,
                avoid: self.avoids.clone(),
            });
        }
        true
    }

    /// (v446) Ce jeu est-il en visiteur sur le relais d'une partie de la file commune ?
    pub fn visiting(&self) -> bool {
        self.visiting.is_some()
    }

    /// (v446) Vrai une fois, dès que le jeu est entré dans la partie d'un relais visité : son
    /// skin est à y envoyer (ce relais ne le connaît pas ; il le garde en mémoire le temps de
    /// la visite, pour ceux qui jouent avec lui).
    pub fn take_visit_skin(&mut self) -> bool {
        match &mut self.visiting {
            Some(v) if v.joined && v.skin_due => {
                v.skin_due = false;
                true
            }
            _ => false,
        }
    }

    /// (v446) Le joueur ne veut plus de cette partie (recherche annulée avant d'y entrer) :
    /// retour au relais du compte, sans relancer la recherche.
    pub fn end_visit(&mut self) {
        if self.visiting.is_some() {
            self.visit_over = true;
            self.search_again = false;
        }
    }

    /// (v446) Vrai une fois : la visite a raté et le jeu est revenu sur le relais du compte ;
    /// la recherche d'une partie est à relancer ici.
    pub fn take_search_again(&mut self) -> bool {
        if self.search_again && self.visiting.is_none() && self.logged_in() {
            self.search_again = false;
            return true;
        }
        false
    }

    /// (v446) Le fichier des joueurs que ce compte a signalés.
    /// (v449) Liaison directe ami par ami : les entrées qui suivent la connexion à un relais
    /// (rejoindre une partie, réveiller un monde gardé).
    fn after_login_joins(&mut self) {
        if let Some(t) = self.direct_hold.take() {
            let left = t.saturating_duration_since(std::time::Instant::now());
            log::info!(
                "liaison directe : l'entrée part {:.1} s après la connexion, {}",
                DIRECT_HOLD.saturating_sub(left).as_secs_f32()
                    + std::time::Instant::now()
                        .saturating_duration_since(t)
                        .as_secs_f32(),
                if self.direct_on {
                    "par le lien direct"
                } else {
                    "par le lien d'avant"
                }
            );
        }
        if let (Some(room), Some(c)) = (self.join_after_login.take(), &self.client) {
            c.send(Cmd::Join(room));
            // (v481) Une demande d'entrée, comme celles de `room` : pas de changement de
            // connexion pendant ce temps, et elle compte comme une entrée en cours.
            self.room_at = Some(std::time::Instant::now());
        }
        // (v427) Un monde endormi de ce relais, choisi depuis un autre : réveillé
        // ici, depuis la copie que ce relais en garde (comme `wake_world`).
        if let (Some(world), Some(c)) = (self.wake_after_login.take(), &self.client) {
            log::info!("réveil du monde {world} depuis la copie de son relais");
            c.send(Cmd::WakeKept(world));
            self.room_at = Some(std::time::Instant::now());
        }
    }

    /// (v449) L'entrée qui attendait la liaison directe part par le lien en service.
    fn direct_release(&mut self) {
        if self.direct_hold.is_some() {
            self.after_login_joins();
        }
    }

    /// (v449) La clé du relais où l'on est.
    fn here_key(&self) -> Option<[u8; 32]> {
        self.relay_at.as_ref().map(|r| r.1).or(self.relay_key)
    }

    /// (v449) A-t-on dit oui pour cet ami sur le relais où l'on est ? (v487) Jamais sur un
    /// téléphone réglé pour un mineur (`direct_allowed`).
    fn direct_mine_for(&self, friend: &str) -> bool {
        direct_allowed() && self.here_key().is_some_and(|k| {
            self.direct_yes
                .iter()
                .any(|(p, key)| *key == k && p.eq_ignore_ascii_case(friend))
        })
    }

    /// (v449) A-t-on dit oui pour quelqu'un sur le relais où l'on est ?
    fn direct_yes_here(&self) -> bool {
        direct_allowed()
            && self
                .here_key()
                .is_some_and(|k| self.direct_yes.iter().any(|(_, key)| *key == k))
    }

    fn liens_path(&self, pseudo: &str) -> PathBuf {
        self.relay_dir
            .with_file_name("comptes")
            .join(format!("{}.liens", pseudo.to_lowercase()))
    }

    fn save_liens(&self) {
        let pseudo = self.pseudo();
        if pseudo.is_empty() {
            return;
        }
        let path = self.liens_path(&pseudo);
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let text: Vec<String> = self
            .direct_yes
            .iter()
            .map(|(p, k)| {
                let hex: String = k.iter().map(|b| format!("{b:02x}")).collect();
                format!("{p} {hex}")
            })
            .collect();
        let _ = std::fs::write(path, text.join("\n"));
    }

    /// (v449) Liaison directe ami par ami : peut-elle se régler avec cet ami, ici ? Rend
    /// alors notre choix. Sur le relais de ce PC (on en est le propriétaire) : avec tout ami.
    /// Sur le relais d'un autre : seulement avec son propriétaire, s'il sait le faire.
    pub fn direct_choice(&self, friend: &str) -> Option<bool> {
        if !self.logged_in() || self.visiting.is_some() || friend.is_empty() {
            return None;
        }
        // (v487) Téléphone réglé pour un mineur : ni bouton, ni question.
        if !direct_allowed() {
            return None;
        }
        let ici = self.own_relay().is_some()
            || self
                .direct_owner
                .as_ref()
                .is_some_and(|(o, _)| o.eq_ignore_ascii_case(friend));
        ici.then(|| self.direct_mine_for(friend))
    }

    /// (v449) Sur le relais d'un ami : lui, l'a-t-il acceptée avec nous ?
    pub fn direct_friend_wants(&self, friend: &str) -> bool {
        self.direct_owner
            .as_ref()
            .is_some_and(|(o, w)| *w && o.eq_ignore_ascii_case(friend))
    }

    /// (v449) Le lien direct avec cet ami est-il ouvert en ce moment ?
    pub fn direct_linked(&self, friend: &str) -> bool {
        if self.on_own_relay() {
            self.direct_open.contains(&friend.to_ascii_lowercase())
        } else {
            self.direct_on && self.direct_friend_wants(friend)
        }
    }

    /// (v449) Les amis dont le lien direct avec ce PC est ouvert (en minuscules) : pour la
    /// règle d'équité d'une partie servie par ce PC.
    ///
    /// (v450) Relus au relais quelques fois par seconde (`tend_direct_owner`), pas à chaque
    /// image : cette fonction est appelée à chaque image d'une partie servie par ce PC.
    pub fn direct_guests(&self) -> Vec<String> {
        if self.on_own_relay() {
            self.direct_open.clone()
        } else {
            Vec::new()
        }
    }

    /// (v449) Le joueur accepte (ou coupe) la liaison directe avec cet ami, pour le relais où
    /// l'on est. Gardé sur ce PC. Coupée : chez soi, le nœud à part changera d'identité dès
    /// que plus personne ne s'en sert ; chez l'ami, notre nœud lui est retiré.
    pub fn set_direct_choice(&mut self, friend: &str, on: bool) {
        let (Some(k), false) = (self.here_key(), friend.is_empty()) else {
            return;
        };
        if on && !direct_allowed() {
            return;
        }
        let low = friend.to_ascii_lowercase();
        let had = self.direct_mine_for(&low);
        self.direct_yes.retain(|(p, key)| !(*key == k && *p == low));
        if on {
            self.direct_yes.push((low, k));
        }
        if had == on {
            return;
        }
        self.save_liens();
        log::info!(
            "liaison directe avec « {friend} » : {}",
            if on { "acceptée" } else { "coupée" }
        );
        if self.on_own_relay() {
            self.friends_stale |= !on;
            // (v450) Dit au relais au prochain passage, sans attendre.
            self.owner_at = None;
        } else if on {
            self.direct_next = None;
            self.direct_fails = 0;
        } else {
            self.direct_try = None;
            // (v450) Coupée de ce côté tout de suite, sans attendre que le relais de l'ami le
            // fasse : un essai en cours est abandonné, et le lien ouvert est fermé (son nœud
            // à part n'existe plus). Si la connexion du compte y passait, le relais de l'ami
            // l'apprend en la voyant partir, et le jeu rentre par le lien d'avant
            // (`direct_reenter`) ; sinon il faut le lui dire.
            if self.moving.as_ref().is_some_and(|m| m.direct.is_some()) {
                if let Some(m) = self.moving.take() {
                    if let Some((n, _)) = m.slot.lock().unwrap().take() {
                        close_node(n);
                    }
                }
            }
            let closed = self.direct_link.as_mut().and_then(|l| l.node.take());
            let through = closed.is_some() && self.direct_on;
            if let Some(n) = closed {
                close_node(n);
            }
            if !through {
                if let Some((owner, _)) = self.direct_owner.clone() {
                    self.direct_say(owner, None);
                }
            }
        }
    }

    /// (v449) Dit au relais où l'on est ce qu'on accepte (`Cmd::DirectLink`) ; sa réponse
    /// sera lue comme telle.
    fn direct_say(&mut self, owner: String, node: Option<[u8; 32]>) {
        if self.relay_level < proto::DIRECT_FRIENDS_LEVEL || !self.logged_in() {
            return;
        }
        if let Some(c) = &self.client {
            c.send(Cmd::DirectLink { owner, node });
            self.direct_waiting = self.direct_waiting.saturating_add(1);
        }
    }

    /// (v449) Une amitié vient de se faire avec ce joueur : si la liaison directe peut se
    /// régler avec lui ici et qu'elle n'est pas acceptée, la question est à poser.
    pub fn note_friend_accepted(&mut self, friend: &str) {
        if self.direct_choice(friend) == Some(false) {
            self.direct_ask = Some(friend.to_string());
        }
    }

    /// (v449) L'ami pour qui la question de la liaison directe est à poser (une fois).
    pub fn take_direct_ask(&mut self) -> Option<String> {
        self.direct_ask.take()
    }

    /// (v449) Ce que dit le relais où l'on est de la liaison directe avec son propriétaire.
    fn direct_heard(&mut self, owner: String, wanted: bool, node: Option<[u8; 32]>) {
        if self.on_own_relay() || self.visiting.is_some() {
            return;
        }
        // Une réponse à notre demande, ou le relais qui parle de lui-même : l'ami vient de
        // changer d'avis.
        let answer = self.direct_waiting > 0;
        self.direct_waiting = self.direct_waiting.saturating_sub(1);
        let mine = self.direct_mine_for(&owner);
        // (v450) L'ami vient de l'accepter (le relais le dit de lui-même) : l'essai n'attend
        // pas le délai d'un essai raté ou d'un lien tombé d'avant.
        if !answer && wanted && !self.direct_friend_wants(&owner) {
            self.direct_next = None;
            self.direct_fails = 0;
        }
        self.direct_owner = (!owner.is_empty()).then(|| (owner.clone(), wanted));
        // L'ami vient de l'accepter avec nous, et nous pas encore : la question se pose.
        if !answer && wanted && !mine && !owner.is_empty() && direct_allowed() {
            self.direct_ask = Some(owner.clone());
        }
        match (node, self.direct_try.take()) {
            (Some(x), Some(DirectTry::Asked(n, _))) if mine && wanted => {
                self.start_direct_move(n, x, owner)
            }
            (_, Some(t @ DirectTry::Making(..))) if mine && wanted => self.direct_try = Some(t),
            (_, Some(DirectTry::Asked(..))) => self.direct_failed("le relais ne l'ouvre pas"),
            _ => {
                if !(mine && wanted) {
                    self.direct_release();
                }
            }
        }
    }

    /// (v450) La connexion du compte passe-t-elle par le lien direct ? (Elle dit l'adresse
    /// par où elle est entrée : celle du tunnel du lien direct, tant qu'il est ouvert.)
    fn direct_through(&self) -> bool {
        self.direct_link.as_ref().is_some_and(|l| {
            l.node.is_some() && self.relay_at.as_ref().is_some_and(|r| r.0 == l.addr)
        })
    }

    /// (v450) La connexion du compte, qui passait par le lien direct, est perdue (l'ami l'a
    /// coupé, son jeu s'est fermé, le réseau est tombé) : le lien n'est plus tenu pour ouvert,
    /// et un nouvel essai attendra un peu.
    ///
    /// Un lien qui avait tenu (`DIRECT_HELD`) n'était pas un essai raté : le premier nouvel
    /// essai n'attend que quelques secondes (`DIRECT_AGAIN`) — si l'ami l'a coupé, il n'aura
    /// pas lieu ; s'il l'accepte de nouveau, il n'attendra pas. Des liens qui tombent coup
    /// sur coup espacent les essais.
    fn direct_fell(&mut self) {
        self.direct_on = false;
        if self.direct_link.as_ref().is_some_and(|l| l.since.elapsed() >= DIRECT_HELD) {
            self.direct_fails = 0;
        }
        self.direct_fails = self.direct_fails.saturating_add(1);
        let wait = if self.direct_fails == 1 {
            DIRECT_AGAIN
        } else {
            move_wait(self.direct_fails - 1)
        };
        self.direct_next = Some(std::time::Instant::now() + wait);
        log::info!(
            "liaison directe : le lien direct est fermé (coupé par l'ami, ou tombé) — nouvel \
             essai possible dans {} s",
            wait.as_secs()
        );
    }

    /// (v449) Le lien direct en service vient de tomber. Au menu, le compte rentre de
    /// nouveau sans rien demander, par la même connexion (elle repasse par le lien d'avant,
    /// ou rejoint le relais comme la première fois : `direct_route`), avec le mot de passe de
    /// la session ; ce que la connexion perdue dit encore n'est pas montré. Faux : la perte
    /// est dite comme d'habitude.
    ///
    /// (v450) Seulement au menu, quand rien n'est en cours : en partie ou dans un monde, dans
    /// un lobby, ou pendant une entrée dans une partie, la perte est dite comme toute perte
    /// de connexion (le jeu doit en sortir proprement, et le joueur doit le savoir). Et le
    /// compte n'est plus tenu pour connecté tant qu'il n'est pas rentré : si c'est le PC de
    /// l'ami qui s'est arrêté, le jeu se retrouve bien déconnecté, avec l'erreur du relais
    /// injoignable.
    fn direct_reenter(&mut self) -> bool {
        if !self.idle
            || self.party.0 != 0
            || self.join_after_login.is_some()
            || self.wake_after_login.is_some()
            || self.room_at.is_some_and(|t| t.elapsed() < Duration::from_secs(20))
        {
            return false;
        }
        let (Some(a), Some((pseudo, password))) = (
            &self.account,
            self.login_secret.clone().or_else(|| self.remembered()),
        ) else {
            return false;
        };
        let device = self.device_here(&pseudo);
        if !pseudo.eq_ignore_ascii_case(&a.pseudo)
            || (a.totp && device.is_none())
            || self.client.is_none()
        {
            return false;
        }
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        log::info!("liaison directe : le compte rentre de nouveau, par le lien d'avant");
        // (Comme à toute connexion : une erreur affichée juste avant — une demande partie
        // pendant que le lien se fermait — n'a plus lieu d'être.)
        self.error = None;
        self.direct_back = true;
        self.link_moved = true;
        self.client().send(Cmd::Login {
            pseudo,
            password,
            totp: None,
            backup,
            device,
        });
        // (Comme à toute déconnexion : ce que le relais tenait pour cette connexion est perdu
        // avec elle, et le compte n'est connecté de nouveau qu'une fois rentré.)
        self.busy = None;
        self.account = None;
        self.party = (0, Vec::new());
        self.invites.clear();
        self.forget_friends();
        true
    }

    /// (v449) L'essai de liaison directe n'a pas abouti : le lien d'avant reste, l'entrée qui
    /// attendait part, et un nouvel essai a lieu plus tard (1, 2, 4… minutes).
    fn direct_failed(&mut self, why: &str) {
        self.direct_try = None;
        self.direct_fails = self.direct_fails.saturating_add(1);
        let wait = move_wait(self.direct_fails);
        self.direct_next = Some(std::time::Instant::now() + wait);
        log::info!(
            "liaison directe : pas ouverte ({why}) — le lien d'avant reste ; nouvel essai dans \
             {} min",
            wait.as_secs() / 60
        );
        self.direct_release();
    }

    /// (v449) Faut-il essayer la liaison directe avec le propriétaire du relais où l'on est ?
    /// Les deux ont dit oui, et c'est un moment où changer de connexion ne coupe rien : au
    /// menu, ou juste avant une entrée qui l'attend.
    fn direct_due(&self, now: std::time::Instant) -> bool {
        if self.direct_on
            || self.moving.is_some()
            || self.busy.is_some()
            || self.client.is_none()
            || !self.logged_in()
            || self.on_own_relay()
            || self.visiting.is_some()
            || self.relay_level < proto::DIRECT_FRIENDS_LEVEL
        {
            return false;
        }
        let pending = self.direct_hold.is_some()
            && (self.join_after_login.is_some() || self.wake_after_login.is_some());
        if !(self.idle || pending)
            || self.dozing.is_some()
            || self.waking.is_some()
            || self.taking_over.is_some()
            || self.probe.is_some()
            || self.standby.is_some()
            || self.party.0 != 0
            || self.direct_next.is_some_and(|t| now < t)
        {
            return false;
        }
        if !pending
            && (self.world_at.is_some()
                || self.room_at.is_some_and(|t| t.elapsed() < Duration::from_secs(20)))
        {
            return false;
        }
        let Some((owner, true)) = &self.direct_owner else {
            return false;
        };
        if !self.direct_mine_for(owner) {
            return false;
        }
        // Entrer de nouveau sans rien demander au joueur, comme pour les passeurs.
        let (Some(a), Some((pseudo, _))) = (
            &self.account,
            self.login_secret.clone().or_else(|| self.remembered()),
        ) else {
            return false;
        };
        pseudo.eq_ignore_ascii_case(&a.pseudo) && !(a.totp && self.device_here(&pseudo).is_none())
    }

    /// (v449) Liaison directe ami par ami, à chaque passage.
    ///
    /// Propriétaire (on joue sur le relais de ce PC) : tant qu'on a dit oui à un ami, le nœud
    /// à part de ce jeu existe et sert le relais ; le relais sait pour qui on a dit oui. Un
    /// ami coupé : le relais ferme son lien, et le nœud prend une autre identité dès que
    /// plus personne ne s'en sert.
    ///
    /// Invité (sur le relais d'un ami, les deux ayant dit oui) : un nœud à part est créé
    /// pour l'essai, dit au relais, qui répond avec celui de l'ami ; une seconde connexion
    /// entre par le lien direct et remplace la première (`tend_move`).
    ///
    /// (v450) Vrai : le lien direct par où passait la connexion du compte vient de se fermer,
    /// et une connexion neuve a pris sa place (`tend_direct_link`) ; la perte est à lire.
    /// `quiet` : ce passage n'a encore rien à lire d'autre.
    fn tend_direct(&mut self, now: std::time::Instant, quiet: bool) -> bool {
        self.tend_direct_owner(now);
        if self.tend_direct_link(quiet) {
            return true;
        }
        if let Some(t) = self.direct_hold.filter(|t| now >= *t) {
            let trying = self.direct_try.is_some()
                || self.moving.as_ref().is_some_and(|m| m.direct.is_some());
            if !trying {
                self.direct_release();
            } else if now >= t + DIRECT_HOLD_STOP {
                // Trop long : l'essai en cours est abandonné, l'entrée part.
                if self.moving.as_ref().is_some_and(|m| m.direct.is_some()) {
                    self.moving = None;
                }
                self.direct_failed("trop long pour l'entrée qui attend");
            }
        }
        match self.direct_try.take() {
            Some(DirectTry::Making(slot, since)) => {
                let got = slot.lock().unwrap().take();
                match got {
                    None if since.elapsed() > Duration::from_secs(10) => {
                        self.direct_failed("nœud à part pas prêt à temps")
                    }
                    None => self.direct_try = Some(DirectTry::Making(slot, since)),
                    Some(Err(e)) => self.direct_failed(&format!("{e:#}")),
                    Some(Ok((node, _))) => match (&self.direct_owner, &self.client) {
                        (Some((owner, true)), Some(_)) => {
                            self.direct_say(owner.clone(), Some(node.id()));
                            self.direct_try = Some(DirectTry::Asked(node, now));
                        }
                        _ => self.direct_failed("l'ami ne l'accepte plus"),
                    },
                }
            }
            Some(DirectTry::Asked(node, since)) => {
                if since.elapsed() > Duration::from_secs(6) {
                    self.direct_failed("le relais ne répond pas");
                } else {
                    self.direct_try = Some(DirectTry::Asked(node, since));
                }
            }
            None => {
                if self.direct_due(now) {
                    log::info!("liaison directe : les deux ont dit oui, création du nœud à part");
                    self.direct_try = Some(DirectTry::Making(make_friends_node(), now));
                }
            }
        }
        false
    }

    /// (v452) La vraie limite des serveurs relais d'iroh : quand le compte joue sur le relais
    /// de ce PC et que le jeu n'est pas au menu (une partie, une recherche), ce que ce PC
    /// envoie par ces serveurs est relu une fois par seconde à son relais. L'hôte d'une
    /// partie s'en sert pour régler d'avance la cadence de ses invités
    /// (`NetGame::set_iroh_load`). Sinon : rien à savoir.
    fn tend_iroh(&mut self, now: std::time::Instant) {
        if self.idle || !self.on_own_relay() {
            self.iroh_limit = None;
            if self.iroh.take().is_some() {
                self.iroh_stamp = self.iroh_stamp.wrapping_add(1);
            }
            return;
        }
        if self
            .iroh_at
            .is_some_and(|t| now.saturating_duration_since(t) < Duration::from_secs(1))
        {
            return;
        }
        self.iroh_at = Some(now);
        // (v497) Avec la limite du serveur relais de ce PC, apprise en jouant.
        let read = self.relay_handle().map(|h| h.iroh_players_limit());
        self.iroh_limit = read.as_ref().and_then(|r| r.1);
        self.iroh = read.map(|r| r.0);
        self.iroh_stamp = self.iroh_stamp.wrapping_add(1);
    }

    /// (v497) La limite du serveur relais de ce PC à la dernière mesure (`tend_iroh`) : le
    /// nœud d'ici qui sert ses joueurs, ce qu'il peut envoyer, la limite.
    pub fn iroh_limit(&self) -> Option<minelib_relay::IrohLimit> {
        self.iroh.as_ref().and(self.iroh_limit)
    }

    /// (v452) La dernière mesure (`tend_iroh`), et son numéro (il change à chaque mesure).
    pub fn iroh_load(&self) -> (u32, Option<&minelib_relay::IrohPlayers>) {
        (self.iroh_stamp, self.iroh.as_ref())
    }

    /// (v450) Invité : le lien direct ouvert avec un ami, à chaque passage. Son nœud à part
    /// ne lui survit pas : le lien fermé (par l'ami ; par son relais quand notre dernière
    /// connexion le quitte — une veille, un départ ; par nous ; ou tombé), le nœud l'est
    /// aussi. `direct_on` ne reste vrai que tant que la connexion du compte passe par lui.
    ///
    /// Fermé alors que la connexion du compte y passait : elle est perdue avec lui. Le jeu
    /// n'attend pas qu'elle le dise (retenue par une demande en cours, elle peut y mettre dix
    /// secondes) : une connexion neuve prend sa place, qui repassera par le lien d'avant
    /// (`client_after_direct`), et la fonction rend vrai — la perte est alors lue comme si
    /// l'ancienne connexion l'avait dite (`poll`). `quiet` faux (ce passage lit déjà autre
    /// chose) : au passage suivant.
    ///
    /// Fermé sans que rien n'y passe (une veille : notre connexion était partie) : ce qui
    /// gardait son adresse (le retour de veille, la seconde connexion de garant) repart par
    /// le lien d'avant.
    fn tend_direct_link(&mut self, quiet: bool) -> bool {
        let Some(l) = &mut self.direct_link else {
            self.direct_on = false;
            return false;
        };
        if l.node.is_some() && l.checked.elapsed() >= Duration::from_millis(50) {
            l.checked = std::time::Instant::now();
            if !minelib_p2p::link_open(&l.addr) {
                if let Some(n) = l.node.take() {
                    close_node(n);
                }
                log::info!("liaison directe : le lien est fermé, son nœud à part aussi");
            }
        }
        let open = l.node.is_some();
        let here = self.relay_at.as_ref().is_some_and(|r| r.0 == l.addr);
        // La connexion du compte passe-t-elle par lui ? (En veille, elle y reviendra.)
        let through =
            here && self.account.is_some() && (self.client.is_some() || self.dozing.is_some());
        if !through {
            self.direct_on = false;
        }
        if open {
            return false;
        }
        if self.direct_on && self.client.is_some() {
            if !quiet {
                return false;
            }
            let fresh = Self::client_after_direct(&self.relay_dir, l);
            self.client = Some(fresh);
            return true;
        }
        if here {
            let back = l.back.clone();
            if let Some(r) = &mut self.relay_at {
                r.0 = back;
            }
        }
        self.direct_on = false;
        self.direct_link = None;
        false
    }

    /// (v450) La connexion qui prend la place de celle d'un lien direct fermé : elle joint le
    /// relais par le lien d'avant, puis, s'il ne tient plus, comme il avait été joint la
    /// première fois (`direct_route`, sans le lien direct).
    fn client_after_direct(dir: &std::path::Path, l: &DirectLink) -> Client {
        let (back, key, avant) = (l.back.clone(), l.key, l.avant.clone());
        let dir = dir.to_path_buf();
        let lan = minelib_net::lan::enabled();
        let mut failed: Vec<[u8; 32]> = Vec::new();
        let mut state = 1u8;
        Client::spawn_resolved(Box::new(move || {
            direct_route(
                &mut state,
                || Err(anyhow::anyhow!("liaison directe fermée")),
                &back,
                key,
                || match &avant {
                    Avant::Ailleurs(addr, n) => reach_elsewhere(&dir, addr, key, *n, lan),
                    Avant::Auto => auto_relay(&dir, &mut failed),
                    Avant::Fixe => Ok((back.clone(), Some(key))),
                },
            )
        }))
    }

    /// (v449) Propriétaire : le nœud à part de ce jeu, et ce que le relais de ce PC en sait.
    ///
    /// (v450) Le relais est celui que ce jeu a lancé, intégré ou en mode « auto »
    /// (`relay_handle`). Quelques fois par seconde suffisent. Et quand le joueur coupe un
    /// ami, le relais est prévenu **avant** que le nœud à part s'en aille : c'est lui qui
    /// ferme le lien, et l'ami l'apprend tout de suite (un nœud lâché d'abord ne dit rien :
    /// l'ami restait 20 à 35 s sans réponse).
    fn tend_direct_owner(&mut self, now: std::time::Instant) {
        let due = self
            .owner_at
            .is_none_or(|t| now.saturating_duration_since(t) >= Duration::from_millis(200));
        if !due && self.friends_making.is_none() {
            return;
        }
        self.owner_at = Some(now);
        let Some((mine, port)) = self.relay_handle().map(|h| (h.public, h.addr.port())) else {
            return;
        };
        // (Le relais écoute peut-être sur toutes les cartes réseau du PC, en mode local :
        // sur ce PC, il se joint par 127.0.0.1.)
        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let owner = if self.on_own_relay() && self.logged_in() && self.visiting.is_none() {
            self.pseudo()
        } else {
            String::new()
        };
        let mut yes: Vec<String> = if owner.is_empty() {
            Vec::new()
        } else {
            self.direct_yes
                .iter()
                .filter(|(_, k)| *k == mine)
                .map(|(p, _)| p.clone())
                .collect()
        };
        yes.sort();
        yes.dedup();
        if let Some(got) = self
            .friends_making
            .as_ref()
            .and_then(|s| s.lock().unwrap().take())
        {
            self.friends_making = None;
            match got {
                Ok((node, friends)) => {
                    node.serve(addr);
                    self.friends_node = Some((node, friends));
                    self.friends_stale = false;
                    log::info!(
                        "liaison directe : nœud à part prêt (identité tirée au hasard, gardée \
                         nulle part ; il n'accepte que les amis qui ont dit oui)"
                    );
                }
                Err(e) => {
                    self.friends_next = Some(now + Duration::from_secs(60));
                    log::warn!("liaison directe : nœud à part pas créé ({e:#})");
                }
            }
        }
        if yes.is_empty() {
            // (v450) Le relais d'abord (plus bas) : il ferme lui-même les liens ouverts. Le
            // nœud à part s'en va au passage suivant, quand plus personne ne s'en sert.
            let dit = self.direct_told.as_ref().is_some_and(|t| t.1.is_empty());
            if dit && self.friends_node.as_ref().is_some_and(|(_, f)| f.live() == 0) {
                if let Some((n, _)) = self.friends_node.take() {
                    close_node(n);
                }
                log::info!("liaison directe : plus aucun ami accepté, le nœud à part est fermé");
            }
        } else if self.friends_node.is_none() {
            if self.friends_making.is_none() && !self.friends_next.is_some_and(|t| now < t) {
                self.friends_making = Some(make_friends_node());
            }
        } else if self.friends_stale
            && self.friends_node.as_ref().is_some_and(|(_, f)| f.live() == 0)
        {
            // Un ami a été coupé : il connaissait l'identité du nœud. Plus personne ne s'en
            // sert : il est refait avec une autre.
            if let Some((n, _)) = self.friends_node.take() {
                close_node(n);
            }
            log::info!("liaison directe : le nœud à part change d'identité (un ami a été coupé)");
        }
        let node = self.friends_node.as_ref().map(|(n, f)| (n.id(), f.clone()));
        // (v450) Tant que le nœud à part n'est pas prêt, les oui ne sont pas dits au relais :
        // un ami prévenu trop tôt essaierait pour rien, puis attendrait le délai d'un essai
        // raté.
        if node.is_none() {
            yes.clear();
        }
        let told = (owner, yes, node.as_ref().map(|n| n.0));
        if self.direct_told.as_ref() != Some(&told) {
            if let Some(h) = self.relay_handle() {
                h.set_direct(&told.0, &told.1, node);
            }
            self.direct_told = Some(told);
        }
        // (v450) Les amis dont le lien direct est ouvert, pour l'affichage et la règle
        // d'équité (`direct_guests`) : relus ici, pas à chaque image.
        self.direct_open = match self.relay_handle() {
            Some(h) if self.friends_node.is_some() => h.direct_guests(),
            _ => Vec::new(),
        };
    }

    /// (v449) Le relais a donné le nœud à part de l'ami : une seconde connexion du compte
    /// entre par le lien direct (ouvert depuis notre nœud à part), comme par des passeurs
    /// (`tend_move`). Pas de chemin direct (box qui ne laisse pas passer) : rien d'ouvert.
    fn start_direct_move(&mut self, node: minelib_p2p::Node, friend: [u8; 32], owner: String) {
        let (Some((back, key)), Some((pseudo, password))) = (
            self.relay_at.clone(),
            self.login_secret.clone().or_else(|| self.remembered()),
        ) else {
            self.direct_failed("relais ou session inconnus");
            return;
        };
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        let device = self.device_here(&pseudo);
        let slot: std::sync::Arc<std::sync::Mutex<Option<(minelib_p2p::Node, String)>>> =
            std::sync::Arc::default();
        let put = slot.clone();
        let mut node = Some(node);
        // (v450) Par où ce relais avait été joint : si le lien direct se ferme et que le lien
        // d'avant ne tient plus, la connexion le rejoint de la même façon (`direct_route`).
        let avant = match &self.elsewhere {
            Some((addr, k, n)) if *k == key => Avant::Ailleurs(addr.clone(), *n),
            _ if self.link_auto => Avant::Auto,
            _ => Avant::Fixe,
        };
        let (back2, avant2) = (back.clone(), avant.clone());
        let dir = self.relay_dir.clone();
        let lan = minelib_net::lan::enabled();
        let mut failed: Vec<[u8; 32]> = Vec::new();
        let mut state = 0u8;
        let client = Client::spawn_by_passeurs(Box::new(move || {
            direct_route(
                &mut state,
                || {
                    let n = node
                        .take()
                        .ok_or_else(|| anyhow::anyhow!("nœud à part déjà pris"))?;
                    let addr = n.tunnel_direct(friend, DIRECT_PUNCH)?.to_string();
                    *put.lock().unwrap() = Some((n, addr.clone()));
                    Ok(addr)
                },
                &back,
                key,
                || match &avant {
                    Avant::Ailleurs(addr, n) => reach_elsewhere(&dir, addr, key, *n, lan),
                    Avant::Auto => auto_relay(&dir, &mut failed),
                    Avant::Fixe => Ok((back.clone(), Some(key))),
                },
            )
        }));
        client.send(Cmd::Login {
            pseudo,
            password,
            totp: None,
            backup,
            device,
        });
        log::info!("liaison directe : essai avec « {owner} »");
        self.moving = Some(Moving {
            client,
            said: Vec::new(),
            since: std::time::Instant::now(),
            ready: None,
            relay: friend,
            slot,
            direct: Some(owner),
            after: Some((back2, key, avant2)),
        });
    }

    /// (v505) Le fichier des familles du compte connecté (`comptes/<pseudo>.familles` : ses
    /// changements de façon de jouer en pleine partie, et jusqu'à quand il cherche avec les
    /// clavier-souris).
    pub fn familles_path(&self) -> Option<PathBuf> {
        let pseudo = self.pseudo();
        (!pseudo.is_empty()).then(|| {
            self.relay_dir
                .with_file_name("comptes")
                .join(format!("{}.familles", pseudo.to_lowercase()))
        })
    }

    fn avoids_path(&self, pseudo: &str) -> PathBuf {
        self.relay_dir
            .with_file_name("comptes")
            .join(format!("{}.signales", pseudo.to_lowercase()))
    }

    /// (v446) Ajoute ou retire un joueur signalé, et garde la liste sur ce PC.
    fn note_avoid(&mut self, who: &str, on: bool) {
        let low = who.to_ascii_lowercase();
        let had = self.avoids.contains(&low);
        if on == had || low.is_empty() {
            return;
        }
        if on {
            self.avoids.push(low);
            if self.avoids.len() > minelib_net::proto::AVOIDS_MAX {
                self.avoids.remove(0);
            }
        } else {
            self.avoids.retain(|p| *p != low);
        }
        self.save_avoids();
    }

    fn save_avoids(&self) {
        let pseudo = self.pseudo();
        if pseudo.is_empty() {
            return;
        }
        let path = self.avoids_path(&pseudo);
        if let Some(d) = path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(path, self.avoids.join("\n"));
    }

    /// Rejoint une partie d'un autre relais (relais fédérés) : le jeu passe sur ce relais
    /// avec le même compte (il y est inscrit avec le coffre gardé sur ce PC s'il n'y est
    /// pas connu), puis entre dans la partie. (v445) Faux : rien n'est fait (`error_text`
    /// dit pourquoi).
    pub fn join_elsewhere(&mut self, e: &ServerEntry) -> bool {
        let go = self.go_elsewhere(e);
        if go {
            self.join_after_login = Some(e.id);
        }
        go
    }

    /// (v427) Réveille un monde endormi d'un autre relais : le jeu passe sur ce relais avec
    /// le même compte (comme `join_elsewhere`), puis le réveille depuis la copie que ce relais
    /// en garde. Avant, il fallait être déjà connecté à ce relais-là (« Ce monde dort sur un
    /// autre relais : réveille-le depuis ce relais. »), ce qui n'arrive plus quand chaque PC
    /// est son propre relais.
    pub fn wake_elsewhere(&mut self, e: &ServerEntry) -> bool {
        let go = self.go_elsewhere(e);
        if go {
            self.wake_after_login = Some(e.world.clone());
        }
        go
    }

    /// (v445) La dernière erreur à dire au joueur (aussi montrée dans les pages du compte).
    pub fn error_text(&self) -> Option<String> {
        self.error.clone()
    }

    /// (v445) Le joueur renonce au monde qu'il rejoignait (Échap sur l'écran de chargement) :
    /// plus de réveil redemandé, rien à rejoindre ni à réveiller une fois connecté à un autre
    /// relais.
    pub fn cancel_world_join(&mut self) {
        if let Some(w) = self.stored_wake.take() {
            log::info!("réveil du monde {} : abandonné par le joueur", w.world);
        }
        self.seek = None;
        self.join_after_login = None;
        self.wake_after_login = None;
        // (v478) Le jeu passait sur le relais d'un autre PC sans y être encore connecté (code de
        // double authentification demandé, ou connexion en cours) : retour au relais du compte.
        // Avant, il restait sur ce relais sans y être connecté : chaque demande y était refusée
        // (« Session expirée »), et la liste des mondes restait vide jusqu'à relancer le jeu
        // (Viendax, 7 décembre).
        if let Some(g) = &self.going {
            log::info!(
                "passage sur le relais « {} » abandonné : retour au relais du compte",
                g.name
            );
            self.back_home();
        } else if self.away.is_some() {
            // (v481) Et déjà connecté là-bas (le monde pas encore ouvert) : de même. Le joueur
            // retrouve sa liste, chez lui, quelle que soit l'étape où il renonce.
            log::info!(
                "monde d'un autre relais abandonné avant d'y entrer : retour au relais du compte"
            );
            self.back_home();
        }
    }

    /// (v481) Un retour au relais du compte faute de compte sur la connexion est-il permis
    /// (pas plus d'un par `HEAL_EVERY` : jamais de boucle) ?
    fn heal_due(&self) -> bool {
        self.healed_at.is_none_or(|t| t.elapsed() >= HEAL_EVERY)
    }

    /// (v481) Au menu, la connexion n'a plus le compte (`why`) : le jeu revient au relais du
    /// compte, qui le reconnecte (`back_home`, fait par `poll` à la fin de sa lecture). Un
    /// monde qu'on rejoignait est dit abandonné (`say` : sauf si la connexion le dit déjà,
    /// comme pour sa perte) ; sinon, rien à dire au joueur.
    fn heal(&mut self, why: &str, say: bool) {
        log::info!(
            "relais : « {why} » alors que le compte s'y croyait connecté ; retour au relais du compte, qui le reconnecte"
        );
        self.healed_at = Some(std::time::Instant::now());
        if say && self.join_in_progress() {
            let msg = "La connexion au relais n'avait plus ton compte : retour à ton relais. \
                       Réessaie."
                .to_string();
            self.error = Some(msg.clone());
            self.game_events.push(Event::Error(msg));
        }
        self.stored_wake = None;
        self.seek = None;
        self.join_after_login = None;
        self.wake_after_login = None;
    }

    /// (v481) Le jeu est-il en train d'entrer dans un monde ou une partie (passage sur un autre
    /// relais, réveil par le dépôt, recherche du monde, demande d'entrée récente) ?
    fn join_in_progress(&self) -> bool {
        self.going.is_some()
            || self.stored_wake.is_some()
            || self.seek.is_some()
            || self.join_after_login.is_some()
            || self.wake_after_login.is_some()
            || self.room_at.is_some_and(|t| t.elapsed() < Duration::from_secs(30))
    }

    /// (v481) L'entrée en cours attend-elle quelque chose qui a son propre délai (le code tapé
    /// par le joueur, le réveil par le dépôt, la recherche du monde sur son relais) ? L'écran
    /// de chargement ne compte alors pas ce temps comme une attente sans rien qui avance.
    pub fn join_waits_on_its_own(&self) -> bool {
        self.join_code_asked().is_some() || self.stored_wake.is_some() || self.seek.is_some()
    }

    /// (v478) Le réveil par le dépôt dit ce monde ouvert sur le relais d'un autre PC : il y est
    /// cherché dans la liste (`seek_upkeep`). Un réveil redemandé qui est refusé de même ne fait
    /// que remplacer le refus.
    fn seek_open(&mut self, refusal: String) {
        if let Some(s) = &mut self.seek {
            s.refusal = refusal;
            return;
        }
        let Some(w) = &self.stored_wake else {
            return;
        };
        log::info!(
            "réveil du monde {} : ouvert sur le relais d'un autre PC ; le jeu l'y cherche pour le \
             rejoindre ({} s au plus)",
            w.world,
            SEEK_FOR.as_secs()
        );
        let now = std::time::Instant::now();
        self.seek = Some(Seek {
            world: w.world.clone(),
            name: w.name.clone(),
            home: w.home,
            refusal,
            until: now + SEEK_FOR,
            list_at: now,
            wake_at: now + SEEK_WAKE_EVERY,
        });
        self.join_notes.push(JoinNote::Seeking);
    }

    /// (v478) Le monde cherché (`seek_open`) : dans la liste, ouvert sur le relais d'un autre PC
    /// qui répond, le jeu y passe et l'y rejoint ; sinon la liste est relue, et le réveil par le
    /// dépôt redemandé (il venait peut-être d'y être fermé). Pas trouvé à temps : le refus du
    /// relais est dit au joueur, comme avant.
    fn seek_upkeep(&mut self) {
        let Some(s) = &self.seek else {
            return;
        };
        let found = self
            .servers
            .iter()
            .find(|e| e.world == s.world && e.elsewhere() && !e.asleep && !self.relay_off(e))
            .cloned();
        let now = std::time::Instant::now();
        if let Some(e) = found {
            let name = s.name.clone();
            self.seek = None;
            self.stored_wake = None;
            log::info!("« {name} » : ouvert sur le relais « {} », le jeu l'y rejoint", e.region);
            if self.join_elsewhere(&e) {
                self.join_notes.push(JoinNote::Found);
            } else {
                let m = self.error.clone().unwrap_or_default();
                self.game_events.push(Event::Error(m));
            }
            return;
        }
        if now >= s.until {
            let (name, m) = (s.name.clone(), s.refusal.clone());
            self.seek = None;
            self.stored_wake = None;
            log::info!(
                "« {name} » : pas trouvé ouvert sur un autre relais en {} s",
                SEEK_FOR.as_secs()
            );
            self.error = Some(m.clone());
            self.game_events.push(Event::Error(m));
            return;
        }
        let (list, wake) = (now >= s.list_at, now >= s.wake_at);
        let (home, world) = (s.home, s.world.clone());
        if let Some(s) = &mut self.seek {
            if list {
                s.list_at = now + SEEK_LIST_EVERY;
            }
            if wake {
                s.wake_at = now + SEEK_WAKE_EVERY;
            }
        }
        if list {
            self.refresh_servers(1);
        }
        if wake {
            self.room(Cmd::WakeStored { home, world });
        }
    }

    /// (v478) Ce que l'écran de chargement du monde qu'on rejoint doit montrer depuis la dernière
    /// fois (monde cherché, code de double authentification…).
    pub fn take_join_notes(&mut self) -> Vec<JoinNote> {
        std::mem::take(&mut self.join_notes)
    }

    /// (v478) Le relais d'un autre PC où le jeu passe pour un monde attend-il le code de double
    /// authentification ? `Some(true)` : le dernier code donné était faux.
    pub fn join_code_asked(&self) -> Option<bool> {
        match self.going.as_ref()?.code {
            JoinCode::Ask { wrong } => Some(wrong),
            _ => None,
        }
    }

    /// (v478) Le code de double authentification tapé sur l'écran de chargement : la connexion à
    /// ce relais est redemandée avec lui (il ne part que là, comme depuis la page Compte). Faux :
    /// rien n'était demandé.
    pub fn send_join_code(&mut self, code: u32) -> bool {
        let Some(key) = self
            .going
            .as_ref()
            .filter(|g| matches!(g.code, JoinCode::Ask { .. }))
            .map(|g| g.key)
        else {
            return false;
        };
        let Some((pseudo, password)) = self.sent.clone() else {
            return false;
        };
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        let device = device_for(&self.relay_dir, &pseudo, self.token_key(key).as_ref());
        if let Some(g) = &mut self.going {
            g.code = JoinCode::Sent;
            log::info!("relais « {} » : code de double authentification donné", g.name);
        }
        self.join_notes.push(JoinNote::CodeSent);
        if let Some(c) = &self.client {
            c.send(Cmd::Login {
                pseudo,
                password,
                totp: Some(code),
                backup,
                device,
            });
        }
        true
    }

    /// (v445) Le réveil par le dépôt en cours : morceaux de sa copie lus, sur combien (dits
    /// par le relais, `Event::Fetching`).
    pub fn fetch_progress(&self) -> Option<(u32, u32)> {
        self.stored_wake
            .as_ref()
            .map(|w| w.seen)
            .filter(|(_, total)| *total > 0)
    }

    /// Passe sur le relais de `e` avec le même compte (voir `join_elsewhere`) : faux si le
    /// compte n'est pas gardé sur ce PC (rien n'est fait).
    fn go_elsewhere(&mut self, e: &ServerEntry) -> bool {
        let (addr, key, node) = (e.relay_addr.clone(), e.relay_key, e.relay_node);
        let dir = self.relay_dir.clone();
        // Directement s'il donne une adresse joignable (un relais du réseau local, en mode
        // local seulement), sinon par un tunnel vers son nœud.
        let direct = minelib_net::lan::enabled();
        self.go_elsewhere_by(
            e,
            Box::new(move || reach_elsewhere(&dir, &addr, key, node, direct)),
        )
    }

    /// (v478) `go_elsewhere`, le relais de `e` étant joint par `resolve` (essais : en direct).
    fn go_elsewhere_by(&mut self, e: &ServerEntry, resolve: minelib_net::client::Resolver) -> bool {
        let Some((pseudo, password)) = self.login_secret.clone().or_else(|| self.remembered())
        else {
            self.error = Some("Reconnecte-toi pour rejoindre une partie d'un autre relais.".into());
            return false;
        };
        let backup = std::fs::read(self.backup_path(&pseudo)).ok();
        // (v478) Le jeton d'appareil de confiance que ce relais-là a donné à ce PC, s'il en a
        // donné un ; jamais celui du relais du compte (avant, il partait chez l'ami). (v481)
        // Sauf si c'est le relais du compte lui-même (un de ses mondes, vu depuis le relais
        // d'un ami) : le sien.
        let device = device_for(&self.relay_dir, &pseudo, self.token_key(e.relay_key).as_ref());
        let (addr, key, node) = (e.relay_addr.clone(), e.relay_key, e.relay_node);
        log::info!(
            "« {} » sur le relais « {} » : on y passe ({})",
            e.name,
            e.region,
            if addr.is_empty() {
                "par le réseau"
            } else {
                "en direct, réseau local"
            }
        );
        self.link_auto = false;
        // (v450) Retenu : une connexion ouverte plus tard pour un lien direct avec le
        // propriétaire de ce relais saura le rejoindre de la même façon (`direct_route`).
        self.elsewhere = Some((addr, key, node));
        self.client = Some(Client::spawn_resolved(resolve));
        // (v478) Pas encore connecté à ce relais : ce qu'il demande (code de double
        // authentification) est pour lui, et y renoncer ramène au relais du compte.
        self.going = Some(Going {
            key,
            name: e.region.clone(),
            code: JoinCode::No,
        });
        self.away = None;
        // (La clé du relais d'origine reste celle des options.)
        self.lan_before = self.lan_relay;
        self.lan_relay = true;
        self.link = None;
        self.relay_at = None;
        self.servers.clear();
        self.servers_base.clear();
        self.far_off.clear();
        self.servers_rev += 1;
        self.party = (0, Vec::new());
        self.join_after_login = None;
        self.wake_after_login = None;
        self.sent = Some((pseudo.clone(), password.clone()));
        self.busy = Some(format!("Passage sur le relais « {} »…", e.region));
        // (v522) Comme toute connexion : la double authentification que garde le relais de ce PC
        // part avec le compte, si ce relais-là ne l'a pas (même sans réponse du dépôt).
        let home = self.move_home_for(&pseudo);
        if let Some(c) = &self.client {
            c.send(Cmd::MoveHome(home));
            c.send(Cmd::Login {
                pseudo,
                password,
                totp: None,
                backup,
                device,
            });
        }
        true
    }

    pub fn refresh_servers(&mut self, kind: u8) {
        if self.logged_in() {
            self.servers_kind = kind;
            self.client().send(Cmd::Servers(kind));
            // (v434) Et les mondes à liste d'invités des autres relais où l'on peut entrer.
            if kind == 1 && self.relay_level >= minelib_net::proto::GUEST_LISTS_LEVEL {
                self.client().send(Cmd::GuestServers(kind));
            }
            // (v442) L'état de ses propres mondes (fermé ou public), et les mondes publics des
            // relais éteints, lus au dépôt par notre relais.
            if kind == 1 && self.relay_level >= minelib_net::proto::WORLD_LISTS_LEVEL {
                self.client().send(Cmd::WorldStates);
                self.client().send(Cmd::StoredServers);
            }
            self.look_on_lan(kind);
        }
    }

    /// (v427) Mode local : ce jeu demande lui-même leurs parties et leurs mondes aux relais des
    /// autres PC du réseau local, en direct (rien ne sort de la maison), sauf à celui de ce
    /// PC et à celui où il est déjà (leur liste est celle du relais). Une lecture à la fois ;
    /// en mode réseau, rien.
    fn look_on_lan(&mut self, kind: u8) {
        if !minelib_net::lan::enabled() {
            self.lan_list = None;
            self.lan_found = (kind, Vec::new());
            return;
        }
        if self.lan_list.is_some() {
            return;
        }
        let mut skip: Vec<[u8; 32]> = minelib_relay::public_key(&self.relay_dir)
            .into_iter()
            .collect();
        skip.extend(self.relay_at.as_ref().map(|r| r.1).or(self.relay_key));
        let (tx, rx) = std::sync::mpsc::channel();
        let relay_dir = self.relay_dir.clone();
        std::thread::spawn(move || {
            let _ = tx.send((kind, lan_servers(kind, &skip, relay_dir)));
        });
        self.lan_list = Some(rx);
    }

    /// (v427) La liste affichée : celle du relais, avec (mode local) celles des relais du
    /// réseau local, et (mondes) ceux des autres relais déjà vus qui n'y sont plus, marqués
    /// injoignables (`relay_off`).
    fn compose_servers(&mut self) {
        let mut list = self.servers_base.clone();
        if self.lan_found.0 == self.servers_kind && minelib_net::lan::enabled() {
            merge_lan(&mut list, &self.lan_found.1);
        }
        // (v434) Les mondes à liste d'invités des autres relais où l'on peut entrer (pas en
        // double s'ils y sont déjà).
        self.guest_keys.clear();
        if self.guest_found.0 == self.servers_kind {
            for g in &self.guest_found.1 {
                if g.world.is_empty() {
                    continue;
                }
                self.guest_keys.insert((g.relay_key, g.world.clone()));
                if !list.iter().any(|e| e.relay_key == g.relay_key && e.world == g.world) {
                    list.push(g.clone());
                }
            }
        }
        // (v432) Un monde ouvert en ce moment sur un autre relais (rouvert depuis le dépôt) :
        // sa fiche endormie d'ici n'apparaît pas en double.
        let ouverts: HashSet<String> = list
            .iter()
            .filter(|e| e.elsewhere() && !e.asleep && !e.world.is_empty())
            .map(|e| e.world.clone())
            .collect();
        list.retain(|e| e.elsewhere() || !e.asleep || !ouverts.contains(&e.world));
        self.far_off.clear();
        if self.servers_kind == 1 && self.logged_in() {
            let path = self.relay_dir.with_file_name("mondes_ailleurs.json");
            let far = self.far.get_or_insert_with(|| {
                std::fs::read(&path)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok())
                    .unwrap_or_default()
            });
            let here = self.relay_at.as_ref().map(|r| r.1).or(self.relay_key);
            // (v442) Ce que notre relais a lu au dépôt des relais qui ne répondent pas.
            let live: Vec<[u8; 32]> = list.iter().filter(|e| e.elsewhere()).map(|e| e.relay_key).collect();
            let merged = merge_stored(far, &self.stored_found, &live, here);
            let (changed, off) = note_far(far, &mut list, here, crate::save::now(), &self.guest_keys);
            if changed || merged {
                if let Ok(b) = serde_json::to_vec(far) {
                    let _ = std::fs::write(&path, b);
                }
            }
            // (Ceux d'un relais injoignable, d'après ce que ce PC en a vu.)
            for f in far.iter().filter(|f| off.contains(&f.key)) {
                for w in &f.guests {
                    self.guest_keys.insert((f.key, w.clone()));
                }
            }
            self.far_off = off;
        }
        own_first(&mut list, &self.pseudo());
        self.servers = list;
        self.servers_rev += 1;
    }

    /// (v427) Ce monde est-il sur un relais injoignable (l'autre PC éteint, ou son jeu fermé) ?
    /// Il est dans la liste parce que ce PC l'y a déjà vu ; on n'y entre pas.
    pub fn relay_off(&self, e: &ServerEntry) -> bool {
        e.elsewhere() && self.far_off.contains(&e.relay_key)
    }

    /// (v434) Ce monde est-il à liste d'invités, sur un autre relais (on y est invité, OP ou
    /// créateur) ? Il ne s'ouvre que sur son relais, jamais depuis le dépôt.
    pub fn is_guest(&self, e: &ServerEntry) -> bool {
        e.elsewhere() && self.guest_keys.contains(&(e.relay_key, e.world.clone()))
    }

    /// (v442) L'état de ce monde s'il est à ce joueur sur le relais où il est (créateur ou OP) :
    /// fermé ou public, gardé au dépôt ou non (`proto::WORLD_CLOSED`…).
    pub fn world_state(&self, e: &ServerEntry) -> Option<u8> {
        (!e.elsewhere() && !e.world.is_empty())
            .then(|| self.world_states.get(&e.world).copied())
            .flatten()
    }

    /// (v442) Le relais où l'on est connecté est-il celui de ce PC ?
    ///
    /// (v450) Reconnu à sa clé (celle du dossier du relais de ce PC, relue à chaque
    /// connexion : `own_key`), que ce jeu l'ait lancé « intégré » ou en devenant le relais
    /// en mode « auto ». Avant, seul le relais intégré comptait : en mode « auto » — le
    /// réglage de tout le monde — la réponse était toujours non, et ni le rattrapage des
    /// cartes certifiées (v442) ni le côté propriétaire de la liaison directe (v449) ne se
    /// faisaient.
    fn on_own_relay(&self) -> bool {
        let here = self.relay_at.as_ref().map(|r| r.1).or(self.relay_key);
        here.is_some() && here == self.own_key
    }

    /// (v450) Le relais de ce PC, quand c'est ce jeu qui l'a lancé (intégré, ou devenu le
    /// relais en mode « auto ») : de quoi lui parler sans passer par une connexion.
    fn relay_handle(&self) -> Option<&minelib_relay::Handle> {
        self.embedded.as_ref().or(self.became.as_deref())
    }

    /// (v450) De même, quand le compte y est connecté : il en est le propriétaire.
    fn own_relay(&self) -> Option<&minelib_relay::Handle> {
        self.relay_handle().filter(|_| self.on_own_relay())
    }

    /// (v464) « Les joueurs ni moi ne doivent rien avoir à faire de plus […] tout doit se faire
    /// automatiquement, pas de commande en plus » (Viendax, 6 décembre, pour la clé du
    /// propriétaire). Une fois par connexion, sur le relais de ce PC, pour le compte du
    /// propriétaire (`proto::CERTIFIER`) : la clé du propriétaire est créée sur ce PC si elle
    /// n'y est pas (gardée dans `comptes`, liée à la machine ; avant, il fallait taper
    /// `/fps proprio`), et sa clé publique (pas secrète) est écrite à côté du jeu, pour être
    /// inscrite dans le jeu (`proto::OWNER_KEYS`). Une fois inscrite, ce que le compte faisait
    /// en son nom (les joueurs qui certifient, les cartes certifiées) est repris par elle
    /// (`Cmd::OwnerAdopt`), sans rien dire au joueur.
    fn tend_owner(&mut self) {
        if self.owner_tended
            || !self.on_own_relay()
            || !self.pseudo().eq_ignore_ascii_case(proto::CERTIFIER)
        {
            return;
        }
        self.owner_tended = true;
        let key = match owner_create() {
            Ok((key, created)) => {
                if created {
                    log::info!("propriétaire : clé créée sur ce PC (dans le dossier comptes, liée à cette machine)");
                }
                key
            }
            Err(e) => {
                log::warn!("propriétaire : pas de clé sur ce PC ({e:#})");
                return;
            }
        };
        let pk = key.verifying_key().to_bytes();
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf)) {
            write_owner_public(&dir, &pk);
        }
        if proto::is_owner_key(&pk) && self.relay_level >= proto::DEPOT_LEVEL {
            self.client().send(Cmd::OwnerAdopt { key });
        }
    }

    /// (v442) Une fois par connexion, sur le relais de ce PC seulement, pour un compte qui a le
    /// droit de certifier : les cartes que ce relais dit certifiées entrent dans la liste
    /// signée de ce compte, rangée au dépôt (`Cmd::CertifSync`). Sur le relais d'un autre, rien :
    /// ce compte ne signe que ce qu'il a certifié lui-même.
    fn sync_certifs(&mut self) {
        let droit = proto::can_certify(&self.pseudo()) || self.certif_right;
        if self.certifs_synced
            || !droit
            || self.relay_level < proto::WORLD_LISTS_LEVEL
            || !self.maps.iter().any(|m| m.certified && m.stored)
            || !self.on_own_relay()
        {
            return;
        }
        self.certifs_synced = true;
        self.client().send(Cmd::CertifSync);
    }

    /// (v427) La lecture des relais du réseau local est finie : ajoutée à la liste affichée.
    fn lan_upkeep(&mut self) {
        let Some(rx) = &self.lan_list else {
            return;
        };
        match rx.try_recv() {
            Ok(found) => {
                self.lan_list = None;
                self.lan_found = found;
                if self.lan_found.0 == self.servers_kind {
                    self.compose_servers();
                }
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
            Err(std::sync::mpsc::TryRecvError::Disconnected) => self.lan_list = None,
        }
    }

    /// Préparation en entrant sur une page.
    pub fn enter(&mut self, page: Page) {
        self.error = None;
        if page != Page::Profile {
            self.info = None;
        }
        self.focus = if page == Page::Login && !self.pseudo.is_empty() {
            1
        } else {
            0
        };
        self.code.clear();
        if page != Page::Login {
            self.need_totp = false;
        }
        if page == Page::TotpSetup {
            self.totp_setup = None;
            self.send(Cmd::TotpBegin);
            self.busy = Some("Création du secret…".into());
        }
        if page == Page::Recover {
            self.password.clear();
            self.confirm.clear();
        }
    }

    /// Champs de la page : (titre, valeur, masqué, chiffres seulement).
    fn fields(&mut self, page: Page) -> Vec<(&'static str, &mut String, bool, bool)> {
        match page {
            Page::Login => {
                let mut v = vec![
                    ("Pseudo", &mut self.pseudo, false, false),
                    ("Mot de passe", &mut self.password, true, false),
                ];
                if self.need_totp {
                    v.push((
                        "Code de double authentification",
                        &mut self.code,
                        false,
                        true,
                    ));
                }
                v
            }
            Page::Register => vec![
                ("Pseudo", &mut self.pseudo, false, false),
                (
                    "Mot de passe (8 caractères minimum)",
                    &mut self.password,
                    true,
                    false,
                ),
                ("Confirmer le mot de passe", &mut self.confirm, true, false),
            ],
            Page::TotpSetup | Page::TotpDisable | Page::RecoveryNew => {
                vec![("Code à 6 chiffres", &mut self.code, false, true)]
            }
            Page::Recover => vec![
                ("Clé de secours", &mut self.recover_key, false, false),
                (
                    "Nouveau mot de passe (8 caractères minimum)",
                    &mut self.password,
                    true,
                    false,
                ),
                ("Confirmer le mot de passe", &mut self.confirm, true, false),
            ],
            _ => Vec::new(),
        }
    }

    pub fn screen(&mut self, c: &mut Ctx, input: &Input, page: Page, time: f32) -> Outcome {
        // Saisie du champ actif, Tab pour passer au suivant.
        let n = self.fields(page).len();
        if n > 0 {
            self.focus = self.focus.min(n - 1);
            if input.pressed(KeyCode::Tab) {
                self.focus = (self.focus + 1) % n;
            }
            let focus = self.focus;
            if let Some((_, value, _, digits)) = self.fields(page).into_iter().nth(focus) {
                let max = if digits {
                    6
                } else if focus == 0 && page == Page::Recover {
                    // (Secours) 24 signes, avec tirets ou espaces.
                    40
                } else if focus == 0 {
                    16
                } else {
                    128
                };
                menu::edit_text(value, input, max);
                if digits {
                    value.retain(|ch| ch.is_ascii_digit());
                }
            }
        }
        c.background();
        let s = c.s;
        let cx = c.w / 2.0;
        self.bas_page = None;
        let out = match page {
            Page::Welcome => self.welcome(c),
            Page::Login | Page::Register => self.form(c, input, page, time),
            Page::Profile => self.profile(c),
            Page::TotpSetup | Page::TotpDisable => self.totp_page(c, input, page, time),
            Page::Recovery => self.recovery_page(c, input),
            Page::RecoveryNew => self.recovery_new_page(c, input, time),
            Page::Recover => self.recover_page(c, input, time),
        };
        // (Secours) Une clé de secours vient d'être donnée : elle est montrée tout de suite.
        if self.recovery_key.is_some() && page != Page::Recovery {
            return Outcome::Goto(Page::Recovery);
        }
        // Ligne d'état : en cours, erreur ou information.
        let (msg, color) = if let Some(b) = &self.busy {
            (b.clone(), GOLD)
        } else if let Some(e) = &self.error {
            (e.clone(), RED)
        } else if let Some(i) = &self.info {
            (i.clone(), GREY)
        } else {
            (String::new(), WHITE)
        };
        // (v510) Sur téléphone, sous la page (rangée pour lui) : la ligne d'état coupée en
        // lignes, puis le relais.
        if let Some(mut y) = self.bas_page.take() {
            let ds = c.ds();
            if !msg.is_empty() {
                y += c.text_center_wrapped(&msg, y, s, 11.0 * s, color) as f32 * 11.0 * s;
                y += 4.0 * s;
            }
            let relay = format!("Relais : {}", self.relay_addr);
            y += c.text_center_wrapped(&relay, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds;
            c.contenu(y);
            return out;
        }
        if !msg.is_empty() {
            let ds = (s / 2.0).floor().max(1.0);
            let scale = if Ui::text_width(&msg, s) < c.w * 0.9 {
                s
            } else {
                ds
            };
            let tw = Ui::text_width(&msg, scale);
            c.ui.text(cx - tw / 2.0, c.h - 74.0 * s, scale, color, msg);
        }
        let ds = (s / 2.0).floor().max(1.0);
        let relay = format!("Relais : {}", self.relay_addr);
        c.ui.text(4.0 * s, c.h - 10.0 * ds - 2.0 * s, ds, GREY, relay);
        out
    }

    fn welcome(&mut self, c: &mut Ctx) -> Outcome {
        let s = c.s;
        // (v510) Sur téléphone : plus haut et plus serré, les trois boutons se voient sans
        // défiler.
        let tel = menu::telephone();
        let (logo_y, logo) = if tel {
            (8.0 * s, s * 3.0)
        } else {
            (c.h * 0.16, s * 4.0)
        };
        // (v414) Le nom aux couleurs du logo, comme dans le lanceur.
        c.logo_title("MINELIB", c.w / 2.0, logo_y, logo);
        c.text_center("Compte", logo_y + logo * 9.0, s, GREY);
        let cx = c.w / 2.0;
        let top = if tel { 64.0 * s } else { c.h * 0.42 };
        let mut y = top;
        let step = 24.0 * s;
        let bw = if tel {
            (c.w / s - 16.0).min(220.0)
        } else {
            200.0
        };
        let login = c.button("Se connecter", cx, y, bw, true);
        y += step;
        let register = c.button("Créer un compte", cx, y, bw, true);
        y += step * 1.5;
        let offline = c.button("Jouer hors ligne (solo)", cx, y, bw, true);
        // Compte gardé sur ce PC : la connexion se fait toute seule.
        if self.account.is_some() {
            return Outcome::Leave;
        }
        if let Some((p, _)) = &self.sent {
            let dy = if tel { 14.0 * s } else { 20.0 * s };
            c.text_center(&format!("Connexion de {p}…"), top - dy, s, WHITE);
        }
        let ds = c.ds();
        let note = "Un pseudo et un mot de passe suffisent : ni e-mail, ni numéro.";
        if tel {
            y += 26.0 * s;
            y += c.text_center_wrapped(note, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds;
            self.bas_page = Some(y + 4.0 * s);
        } else {
            c.text_center(note, y + 28.0 * s, ds, GREY);
        }
        if login {
            Outcome::Goto(Page::Login)
        } else if register {
            Outcome::Goto(Page::Register)
        } else if offline {
            Outcome::Leave
        } else {
            Outcome::None
        }
    }

    fn draw_fields(&mut self, c: &mut Ctx, page: Page, mut y: f32, time: f32) -> f32 {
        let s = c.s;
        let cx = c.w / 2.0;
        let focus = self.focus;
        let mut clicked = None;
        for (i, (label, value, masked, _)) in self.fields(page).into_iter().enumerate() {
            let shown = if masked {
                "*".repeat(value.chars().count())
            } else {
                value.clone()
            };
            if c.text_field(label, &shown, "", cx, y, 220.0, focus == i, time) {
                clicked = Some(i);
            }
            y += 38.0 * s;
        }
        if let Some(i) = clicked {
            self.focus = i;
        }
        y
    }

    fn form(&mut self, c: &mut Ctx, input: &Input, page: Page, time: f32) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        let title = if page == Page::Login {
            "Se connecter"
        } else {
            "Créer un compte"
        };
        // (v510) Sur téléphone : le bouton juste sous les champs (le clavier à l'écran cache le
        // bas), le reste en dessous.
        let tel = menu::telephone();
        c.text_center(title, if tel { 8.0 * s } else { 14.0 * s }, s * 2.0, WHITE);
        let y = self.draw_fields(c, page, if tel { 42.0 * s } else { c.h * 0.2 }, time);
        let ds = c.ds();
        if tel {
            return self.form_telephone(c, input, page, y);
        }
        if page == Page::Register {
            c.text_center(
                "Pseudo : 3 à 16 lettres, chiffres ou _. Sans e-mail, un mot de passe",
                y - 6.0 * s,
                ds,
                GREY,
            );
            c.text_center(
                "oublié ne se récupère pas : note-le dans un endroit sûr.",
                y + 4.0 * s,
                ds,
                GREY,
            );
        }
        let idle = self.busy.is_none();
        let ok = idle
            && match page {
                Page::Login => {
                    !self.pseudo.is_empty()
                        && !self.password.is_empty()
                        && (!self.need_totp || self.code.len() == 6)
                }
                _ => {
                    proto::valid_pseudo(&self.pseudo)
                        && proto::valid_password(&self.password)
                        && self.password == self.confirm
                }
            };
        if page == Page::Register
            && !self.confirm.is_empty()
            && self.password != self.confirm
            && idle
        {
            c.text_center(
                "Les deux mots de passe sont différents.",
                y + 16.0 * s,
                ds,
                RED,
            );
        }
        let by = c.h - 48.0 * s;
        let label = if page == Page::Login {
            "Se connecter"
        } else {
            "Créer le compte"
        };
        let go = c.button(label, cx - 80.0 * s, by, 150.0, ok);
        // (v240) Connexion par une clé d'accès (pas de pseudo ni de mot de passe à taper).
        if page == Page::Login
            && crate::passkeys::available()
            && c.button("Avec une clé d'accès", cx, y + 18.0 * s, 310.0, idle)
        {
            self.passkey_login_start();
        }
        // (Secours) Mot de passe oublié, téléphone perdu, relais qui ne connaît pas le compte.
        let recover = page == Page::Login
            && c.button(
                "Retrouver mon compte (clé de secours)",
                cx,
                y + if crate::passkeys::available() { 44.0 } else { 18.0 } * s,
                310.0,
                idle,
            );
        if recover {
            return Outcome::Goto(Page::Recover);
        }
        let back = c.button("Retour", cx + 80.0 * s, by, 150.0, true);
        if go || (ok && input.pressed(KeyCode::Enter)) {
            let pseudo = self.pseudo.trim().to_string();
            let password = self.password.clone();
            if page == Page::Login {
                let totp = self.need_totp.then(|| self.code.parse().unwrap_or(0));
                let backup = std::fs::read(self.backup_path(&pseudo)).ok();
                self.sent = Some((pseudo.clone(), password.clone()));
                let device = self.device_here(&pseudo);
                self.send(Cmd::Login {
                    pseudo,
                    password,
                    totp,
                    backup,
                    device,
                });
            } else {
                self.sent = Some((pseudo.clone(), password.clone()));
                self.send(Cmd::Register { pseudo, password });
            }
        }
        if self.account.is_some() {
            return Outcome::Leave;
        }
        if back || input.pressed(KeyCode::Escape) {
            self.password.clear();
            self.confirm.clear();
            return Outcome::Goto(Page::Welcome);
        }
        Outcome::None
    }

    /// (v510) La suite du formulaire de connexion ou de création sur téléphone, sous ses champs
    /// (le bas du dernier en `y`) : le bouton qui envoie, ce qu'il faut savoir, la clé d'accès,
    /// la clé de secours, « Retour ».
    fn form_telephone(&mut self, c: &mut Ctx, input: &Input, page: Page, mut y: f32) -> Outcome {
        let s = c.s;
        let ds = c.ds();
        let cx = c.w / 2.0;
        let bw = (c.w / s - 16.0).min(220.0);
        let idle = self.busy.is_none();
        let ok = idle
            && match page {
                Page::Login => {
                    !self.pseudo.is_empty()
                        && !self.password.is_empty()
                        && (!self.need_totp || self.code.len() == 6)
                }
                _ => {
                    proto::valid_pseudo(&self.pseudo)
                        && proto::valid_password(&self.password)
                        && self.password == self.confirm
                }
            };
        y -= 14.0 * s;
        let label = if page == Page::Login {
            "Se connecter"
        } else {
            "Créer le compte"
        };
        let go = c.button(label, cx, y, bw, ok);
        y += 26.0 * s;
        if page == Page::Register {
            if !self.confirm.is_empty() && self.password != self.confirm && idle {
                y += c.text_center_wrapped(
                    "Les deux mots de passe sont différents.",
                    y,
                    ds,
                    10.0 * ds,
                    RED,
                ) as f32
                    * 10.0
                    * ds;
            }
            y += c.text_center_wrapped(
                "Pseudo : 3 à 16 lettres, chiffres ou _. Sans e-mail, un mot de passe oublié ne se \
                 récupère pas : note-le dans un endroit sûr.",
                y,
                ds,
                10.0 * ds,
                GREY,
            ) as f32
                * 10.0
                * ds;
            y += 6.0 * s;
        }
        // (v240) Connexion par une clé d'accès.
        if page == Page::Login && crate::passkeys::available() {
            if c.button("Avec une clé d'accès", cx, y, bw, idle) {
                self.passkey_login_start();
            }
            y += 24.0 * s;
        }
        // (Secours) Mot de passe oublié, téléphone perdu, relais qui ne connaît pas le compte.
        let recover = page == Page::Login && {
            let r = c.button("Retrouver mon compte (clé de secours)", cx, y, bw, idle);
            y += 24.0 * s;
            r
        };
        y += 4.0 * s;
        let back = c.button("Retour", cx, y, bw, true);
        self.bas_page = Some(y + 28.0 * s);
        if recover {
            return Outcome::Goto(Page::Recover);
        }
        if go || (ok && input.pressed(KeyCode::Enter)) {
            let pseudo = self.pseudo.trim().to_string();
            let password = self.password.clone();
            if page == Page::Login {
                let totp = self.need_totp.then(|| self.code.parse().unwrap_or(0));
                let backup = std::fs::read(self.backup_path(&pseudo)).ok();
                self.sent = Some((pseudo.clone(), password.clone()));
                let device = self.device_here(&pseudo);
                self.send(Cmd::Login {
                    pseudo,
                    password,
                    totp,
                    backup,
                    device,
                });
            } else {
                self.sent = Some((pseudo.clone(), password.clone()));
                self.send(Cmd::Register { pseudo, password });
            }
        }
        if self.account.is_some() {
            return Outcome::Leave;
        }
        if back || input.pressed(KeyCode::Escape) {
            self.password.clear();
            self.confirm.clear();
            return Outcome::Goto(Page::Welcome);
        }
        Outcome::None
    }

    fn profile(&mut self, c: &mut Ctx) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        // (v510) Sur téléphone : une colonne qui défile, toutes les clés d'accès, « Retour » en
        // dessous.
        let tel = menu::telephone();
        c.text_center(
            "Compte",
            if tel { 8.0 * s } else { 14.0 * s },
            s * 2.0,
            WHITE,
        );
        let Some(a) = self.account.clone() else {
            return Outcome::Goto(Page::Welcome);
        };
        let bw = if tel {
            (c.w / s - 16.0).min(310.0)
        } else {
            310.0
        };
        let mut y = if tel { 34.0 * s } else { c.h * 0.24 };
        c.text_center(&a.pseudo, y, s * 2.0, GOLD);
        y += 24.0 * s;
        c.text_center(
            &format!("Empreinte du compte : {}", a.fingerprint),
            y,
            s,
            GREY,
        );
        y += 14.0 * s;
        let state = if a.totp {
            "Double authentification : activée"
        } else {
            "Double authentification : désactivée"
        };
        c.text_center(state, y, s, if a.totp { WHITE } else { GREY });
        y += 24.0 * s;
        let toggle_label = if a.totp {
            "Désactiver la double authentification"
        } else {
            "Activer la double authentification"
        };
        let idle = self.busy.is_none();
        let toggle = c.button(toggle_label, cx, y, bw, idle);
        // (Secours) Une nouvelle clé de secours (l'ancienne ne vaut plus), avec un code de la
        // double authentification.
        let renew = a.totp && {
            y += 24.0 * s;
            c.button(
                "Nouvelle clé de secours",
                cx,
                y,
                bw,
                idle && self.relay_level >= proto::DEPOT_LEVEL,
            )
        };
        y += 24.0 * s;
        let logout = c.button("Se déconnecter", cx, y, bw, idle);
        // (v240) Clés d'accès : les voir, en ajouter, en retirer.
        if !self.passkeys_asked {
            self.passkeys_asked = true;
            self.client().send(Cmd::PasskeyList);
        }
        y += 34.0 * s;
        let ds = c.ds();
        let n = self.passkeys.len();
        let state = match n {
            0 => "Clés d'accès : aucune".to_string(),
            1 => "Clés d'accès : 1".to_string(),
            n => format!("Clés d'accès : {n}"),
        };
        c.text_center(&state, y, s, if n > 0 { WHITE } else { GREY });
        y += 14.0 * s;
        let usable = crate::passkeys::available();
        let can_add = usable && idle && self.login_secret.is_some();
        let add = c.button("Ajouter une clé d'accès", cx, y, bw, can_add);
        let explication = if !usable {
            Some("Clés d'accès : Windows 10 (1903) ou plus récent.")
        } else if n == 0 {
            Some("Windows Hello (visage, empreinte, code PIN), une clé de sécurité ou ton téléphone.")
        } else {
            None
        };
        if let Some(t) = explication {
            if tel {
                y += 22.0 * s;
                y += c.text_center_wrapped(t, y, ds, 10.0 * ds, GREY) as f32 * 10.0 * ds - 22.0 * s;
            } else {
                c.text_center(t, y + 22.0 * s, ds, GREY);
            }
        }
        y += 32.0 * s;
        let mut remove = None;
        let w = bw * s;
        for (i, k) in self.passkeys.iter().enumerate() {
            // Autant qu'il en tient au-dessus de « Retour » (sur téléphone : toutes, la page
            // défile).
            if !tel && y + 22.0 * s > c.h - 52.0 * s {
                break;
            }
            let used = if k.used > 0 {
                format!(" - dernière connexion le {}", crate::save::format_date(k.used))
            } else {
                String::new()
            };
            let t = crate::menu::fit(&format!("{}{used}", k.name), w - 30.0 * s, ds);
            c.ui.text(cx - w / 2.0, y + 6.0 * s, ds, GREY, t);
            if c.button("x", cx + w / 2.0 - 10.0 * s, y, 20.0, idle) {
                remove = Some(i);
            }
            y += 22.0 * s;
        }
        let back = if tel {
            y += 6.0 * s;
            let b = c.button("Retour", cx, y, bw.min(220.0), true);
            self.bas_page = Some(y + 28.0 * s);
            b
        } else {
            c.button("Retour", cx, c.h - 48.0 * s, 200.0, true)
        };
        if add {
            self.passkey_add_start();
        }
        if let Some(id) = remove.and_then(|i| self.passkeys.get(i)).map(|k| k.id.clone()) {
            self.busy = Some("Clé d'accès retirée…".into());
            self.client().send(Cmd::PasskeyRemove(id));
        }
        if toggle {
            return Outcome::Goto(if a.totp {
                Page::TotpDisable
            } else {
                Page::TotpSetup
            });
        }
        if renew {
            return Outcome::Goto(Page::RecoveryNew);
        }
        if logout {
            self.login_secret = None;
            self.relogin_at_rest = false;
            self.client().send(Cmd::Logout);
            self.account = None;
            self.forget_friends();
            // Déconnexion voulue : le compte n'est plus gardé sur ce PC.
            let _ = std::fs::remove_file(self.session_path());
            return Outcome::Goto(Page::Welcome);
        }
        if back {
            return Outcome::Leave;
        }
        Outcome::None
    }

    fn totp_page(&mut self, c: &mut Ctx, input: &Input, page: Page, time: f32) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        let ds = (s / 2.0).floor().max(1.0);
        let mut y;
        if page == Page::TotpSetup {
            c.text_center("Double authentification", 10.0 * s, s * 2.0, WHITE);
            c.text_center(
                "Scanne ce code avec Authy, Aegis, Google Authenticator, 2FAS ou Bitwarden,",
                30.0 * s,
                ds,
                GREY,
            );
            c.text_center(
                "puis entre le code à 6 chiffres affiché par l'appli.",
                38.0 * s,
                ds,
                GREY,
            );
            y = 48.0 * s;
            if let Some((secret, uri)) = self.totp_setup.clone() {
                let side = (c.h * 0.36).min(c.w * 0.5);
                draw_qr(c.ui, &uri, cx - side / 2.0, y, side);
                y += side + 6.0 * s;
                let key = totp::base32(&secret);
                let grouped: Vec<String> = key
                    .as_bytes()
                    .chunks(4)
                    .map(|g| String::from_utf8_lossy(g).into_owned())
                    .collect();
                c.text_center(&format!("Clé : {}", grouped.join(" ")), y, ds, WHITE);
                y += 16.0 * s;
            }
        } else {
            c.text_center(
                "Désactiver la double authentification",
                14.0 * s,
                s * 2.0,
                WHITE,
            );
            c.text_center(
                "Entre un code de ton appli pour confirmer.",
                40.0 * s,
                ds,
                GREY,
            );
            y = c.h * 0.32;
        }
        let y = y + 11.0 * s;
        self.draw_fields(c, page, y, time);
        let ok = self.busy.is_none()
            && self.code.len() == 6
            && (page == Page::TotpDisable || self.totp_setup.is_some());
        let by = c.h - 48.0 * s;
        let go = c.button("Valider", cx - 80.0 * s, by, 150.0, ok);
        let back = c.button("Annuler", cx + 80.0 * s, by, 150.0, true);
        if go || (ok && input.pressed(KeyCode::Enter)) {
            let code = self.code.parse().unwrap_or(0);
            self.send(if page == Page::TotpSetup {
                Cmd::TotpConfirm(code)
            } else {
                Cmd::TotpDisable(code)
            });
        }
        let done = self
            .account
            .as_ref()
            .is_some_and(|a| a.totp == (page == Page::TotpSetup));
        if done || back || input.pressed(KeyCode::Escape) {
            return Outcome::Goto(Page::Profile);
        }
        Outcome::None
    }
}

impl Accounts {
    /// (Secours) La clé de secours, montrée une fois : à noter.
    fn recovery_page(&mut self, c: &mut Ctx, input: &Input) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        let ds = (s / 2.0).floor().max(1.0);
        c.text_center("Ta clé de secours", 14.0 * s, s * 2.0, WHITE);
        let Some(key) = self.recovery_key.clone() else {
            return Outcome::Goto(Page::Profile);
        };
        let mut y = c.h * 0.26;
        let big = if Ui::text_width(&key, s * 2.0) < c.w * 0.9 { s * 2.0 } else { s };
        c.text_center(&key, y, big, GOLD);
        y += 30.0 * s;
        for (line, color) in [
            ("Note-la sur papier ou dans un gestionnaire de mots de passe : elle ne sera plus montrée.", WHITE),
            ("Mot de passe oublié, téléphone perdu, relais qui ne connaît pas ton compte : elle te le rend.", GREY),
            ("Ne la donne à personne : elle ouvre ton compte. Une nouvelle (page Compte) remplace celle-ci.", GREY),
        ] {
            c.text_center(line, y, ds, color);
            y += 12.0 * s;
        }
        let by = c.h - 48.0 * s;
        if c.button("Copier", cx - 80.0 * s, by, 150.0, true) {
            crate::chat::copy_text(&key);
            self.info = Some("Clé de secours copiée.".into());
        }
        if c.button("J'ai noté ma clé", cx + 80.0 * s, by, 150.0, true)
            || input.pressed(KeyCode::Enter)
        {
            self.recovery_key = None;
            return Outcome::Goto(Page::Profile);
        }
        Outcome::None
    }

    /// (Secours) Demander une nouvelle clé de secours : un code de la double authentification.
    fn recovery_new_page(&mut self, c: &mut Ctx, input: &Input, time: f32) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        let ds = (s / 2.0).floor().max(1.0);
        c.text_center("Nouvelle clé de secours", 14.0 * s, s * 2.0, WHITE);
        c.text_center(
            "Entre un code de ton appli de double authentification : une nouvelle clé de secours",
            40.0 * s,
            ds,
            GREY,
        );
        c.text_center(
            "te sera donnée, et l'ancienne ne marchera plus (sa sauvegarde est effacée).",
            48.0 * s,
            ds,
            GREY,
        );
        self.draw_fields(c, Page::RecoveryNew, c.h * 0.32, time);
        let ok = self.busy.is_none() && self.code.len() == 6;
        let by = c.h - 48.0 * s;
        let go = c.button("Valider", cx - 80.0 * s, by, 150.0, ok);
        let back = c.button("Annuler", cx + 80.0 * s, by, 150.0, true);
        if go || (ok && input.pressed(KeyCode::Enter)) {
            let code = self.code.parse().unwrap_or(0);
            self.code.clear();
            self.error = None;
            self.busy = Some("Création de la clé de secours…".into());
            self.client().send(Cmd::RecoveryNew { code: Some(code) });
        }
        if back || input.pressed(KeyCode::Escape) {
            return Outcome::Goto(Page::Profile);
        }
        Outcome::None
    }

    /// (Secours) Retrouver son compte : sa clé de secours et un nouveau mot de passe.
    fn recover_page(&mut self, c: &mut Ctx, input: &Input, time: f32) -> Outcome {
        let s = c.s;
        let cx = c.w / 2.0;
        let ds = (s / 2.0).floor().max(1.0);
        c.text_center("Retrouver mon compte", 14.0 * s, s * 2.0, WHITE);
        let y = self.draw_fields(c, Page::Recover, c.h * 0.2, time);
        c.text_center(
            "La clé de secours donnée quand tu as activé la double authentification. Ton compte",
            y - 6.0 * s,
            ds,
            GREY,
        );
        c.text_center(
            "prend ce nouveau mot de passe ; sur ce relais, sa double authentification est retirée.",
            y + 4.0 * s,
            ds,
            GREY,
        );
        let idle = self.busy.is_none();
        let key_ok = minelib_net::secours::Secours::lire(&self.recover_key).is_some();
        let ok = idle && key_ok && proto::valid_password(&self.password) && self.password == self.confirm;
        if !self.recover_key.is_empty() && !key_ok && idle && self.recover_key.len() >= 24 {
            c.text_center("Clé illisible : 24 signes, six groupes de quatre.", y + 16.0 * s, ds, RED);
        } else if !self.confirm.is_empty() && self.password != self.confirm && idle {
            c.text_center("Les deux mots de passe sont différents.", y + 16.0 * s, ds, RED);
        }
        let by = c.h - 48.0 * s;
        let go = c.button("Retrouver", cx - 80.0 * s, by, 150.0, ok);
        let back = c.button("Retour", cx + 80.0 * s, by, 150.0, true);
        if go || (ok && input.pressed(KeyCode::Enter)) {
            self.send(Cmd::Recover {
                key: minelib_net::client::Secret(self.recover_key.trim().to_string()),
                password: minelib_net::client::Secret(self.password.clone()),
            });
        }
        if self.account.is_some() {
            self.password.clear();
            self.confirm.clear();
            return Outcome::Leave;
        }
        if back || input.pressed(KeyCode::Escape) {
            self.password.clear();
            self.confirm.clear();
            return Outcome::Goto(Page::Login);
        }
        Outcome::None
    }
}

/// QR code noir sur blanc (marge comprise) dans un carré de `side` pixels.
fn draw_qr(ui: &mut Ui, data: &str, x: f32, y: f32, side: f32) {
    let Ok(code) = qrcode::QrCode::with_error_correction_level(data, qrcode::EcLevel::M) else {
        return;
    };
    let w = code.width();
    let colors = code.to_colors();
    let quiet = 2;
    let m = (side / (w + quiet * 2) as f32).floor().max(1.0);
    let full = m * (w + quiet * 2) as f32;
    let (x, y) = (x + (side - full) / 2.0, y + (side - full) / 2.0);
    ui.rect(x, y, full, full, WHITE);
    for (i, c) in colors.iter().enumerate() {
        if *c == qrcode::Color::Dark {
            let (cx, cy) = ((i % w + quiet) as f32, (i / w + quiet) as f32);
            ui.rect(x + cx * m, y + cy * m, m, m, [0.0, 0.0, 0.0, 1.0]);
        }
    }
}

#[cfg(test)]
mod relay_tests {
    use super::*;

    /// (v320) Les essais qui touchent au relais choisi (`CHOSEN`) passent l'un après l'autre.
    static CHOSEN_TESTS: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn chosen_lock() -> std::sync::MutexGuard<'static, ()> {
        CHOSEN_TESTS.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// (v320) Au menu, connecté au relais du monde sans passeurs (ici en direct ; dans le
    /// jeu, par les serveurs d'iroh), le jeu ouvre une seconde connexion du compte par une
    /// route de passeurs ; entrée, elle remplace la première sans que rien ne change pour le
    /// joueur (toujours connecté, mêmes demandes), et le jeu ne recommence pas.
    #[test]
    fn at_the_menu_the_link_to_the_relay_moves_to_passeurs() {
        let _lock = chosen_lock();
        let root = std::env::temp_dir().join(format!("minelib-menu-lien-{}", rand::random::<u32>()));
        let h = minelib_relay::start(minelib_relay::Config {
            dir: root.join("relais"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "essai".into(),
        })
        .unwrap();
        let node = minelib_p2p::Node::start_offline().unwrap();
        node.serve(h.addr);
        h.set_own_node(node.id());
        let wait = |c: &Client, pred: &dyn Fn(&Event) -> bool| {
            let t = std::time::Instant::now();
            loop {
                if let Some(e) = c.poll() {
                    if pred(&e) {
                        return;
                    }
                }
                assert!(t.elapsed() < Duration::from_secs(30), "délai dépassé");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let mut pas = Vec::new();
        for i in 0..4 {
            let c = Client::spawn(h.addr.to_string(), Some(h.public));
            c.send(Cmd::Register {
                pseudo: format!("PasMenu{i}"),
                password: "motdepasse".into(),
            });
            wait(&c, &|e| matches!(e, Event::LoggedIn { .. }));
            c.send(Cmd::Passeur(true));
            pas.push(c);
        }
        minelib_net::fast::tunnel_asker("MoiMenu");
        let mut acc = Accounts::new(
            h.addr.to_string(),
            &crypto::hex(&h.public),
            root.join("joueur").join("relais"),
            String::new(),
        );
        acc.sent = Some(("MoiMenu".into(), "motdepasse".into()));
        acc.send(Cmd::Register {
            pseudo: "MoiMenu".into(),
            password: "motdepasse".into(),
        });
        // (Le relais trouvé tout seul, joint par un tunnel vers ce nœud : ce que le jeu fait
        // d'habitude.)
        acc.link_auto = true;
        *CHOSEN.lock().unwrap() = Some(minelib_p2p::Ad {
            node: node.id(),
            noise: h.public,
            name: "essai".into(),
            since: 0,
            seen: 0,
        });
        acc.set_idle(true);
        let t = std::time::Instant::now();
        while !acc.take_link_moved() {
            acc.poll();
            assert!(t.elapsed() < Duration::from_secs(60), "le lien n'a pas changé");
            std::thread::sleep(Duration::from_millis(5));
        }
        println!("MENU : lien passé par des passeurs en {:?}", t.elapsed());
        let (addr, relay) = acc.passeur_link.clone().expect("lien par des passeurs");
        assert_eq!(relay, node.id());
        // Les derniers mots de la seconde connexion sont lus : c'est elle que le jeu emploie.
        for _ in 0..50 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.logged_in());
        assert_eq!(acc.relay_at.as_ref().map(|(a, _)| a.clone()), Some(addr));
        assert_eq!(minelib_p2p::node_direct(node.id()), Some(true));
        assert!(!world_link_slow());
        // Toujours connecté : une demande, sa réponse.
        acc.client().send(Cmd::Leaderboard { friends: false });
        let t = std::time::Instant::now();
        while acc.leaderboard.is_none() {
            acc.poll();
            assert!(t.elapsed() < Duration::from_secs(20), "pas de réponse");
            std::thread::sleep(Duration::from_millis(5));
        }
        // Et pas de nouvel essai.
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.moving.is_none() && !acc.take_link_moved());
        *CHOSEN.lock().unwrap() = None;
        drop(pas);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v449) Liaison directe ami par ami. Un joueur connecté au relais d'un ami (comme du
    /// dehors : par un tunnel), les deux ayant dit oui et étant amis dans les deux sens : au
    /// menu, son jeu crée un nœud à part, le dit au relais, reçoit celui de l'ami, et une
    /// seconde connexion du compte entre par le lien direct et remplace la première. Tant
    /// qu'un seul a dit oui, rien ne bouge. L'ami coupe : le lien direct est fermé, et le jeu
    /// repasse par le lien d'avant sans rien demander.
    #[test]
    fn two_friends_who_both_said_yes_get_a_direct_link_and_cutting_closes_it() {
        let _lock = chosen_lock();
        let root = std::env::temp_dir().join(format!("minelib-lien-ami-{}", rand::random::<u32>()));
        let h = minelib_relay::start(minelib_relay::Config {
            dir: root.join("relais"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "essai".into(),
        })
        .unwrap();
        // (Les jeux des essais n'ont pas de version.)
        h.direct_friends_since(0);
        // Le nœud à part de l'hôte, sur un réseau d'essai (cette machine seulement).
        let net = minelib_p2p::LocalNet::new();
        *TEST_NET.lock().unwrap() = Some(net.clone());
        let attendus = minelib_p2p::Friends::new();
        let hote_node = minelib_p2p::Node::start_local_friends(&net, &attendus).unwrap();
        hote_node.serve(h.addr);
        // L'invité joint le relais comme du dehors : par un tunnel, qui dit une adresse qui
        // n'est pas celle de ce PC.
        let dehors = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let par_tunnel = dehors.local_addr().unwrap().to_string();
        let relais = h.addr;
        std::thread::spawn(move || {
            use std::io::Write;
            for c in dehors.incoming().flatten() {
                let Ok(mut r) = TcpStream::connect(relais) else {
                    continue;
                };
                if r.write_all(&minelib_p2p::preamble("203.0.113.9")).is_err() {
                    continue;
                }
                let (mut c2, mut r2) = (c.try_clone().unwrap(), r.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c2, &mut r2);
                    let _ = r2.shutdown(std::net::Shutdown::Both);
                });
                let mut c = c;
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut r, &mut c);
                    let _ = c.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        let wait = |c: &Client, pred: &dyn Fn(&Event) -> bool| {
            let t = std::time::Instant::now();
            loop {
                if let Some(e) = c.poll() {
                    if pred(&e) {
                        return;
                    }
                }
                assert!(t.elapsed() < Duration::from_secs(30), "délai dépassé");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        // L'hôte : le compte qui joue sur le PC du relais.
        let hote = Client::spawn(h.addr.to_string(), Some(h.public));
        hote.send(Cmd::Register {
            pseudo: "HoteLien".into(),
            password: "motdepasse".into(),
        });
        wait(&hote, &|e| matches!(e, Event::LoggedIn { .. }));
        let mut acc = Accounts::new(
            par_tunnel.clone(),
            &crypto::hex(&h.public),
            root.join("joueur").join("relais"),
            String::new(),
        );
        acc.sent = Some(("AmiLien".into(), "motdepasse".into()));
        acc.send(Cmd::Register {
            pseudo: "AmiLien".into(),
            password: "motdepasse".into(),
        });
        let until = |acc: &mut Accounts, quoi: &str, f: &dyn Fn(&mut Accounts) -> bool| {
            let t = std::time::Instant::now();
            while !f(acc) {
                acc.poll();
                assert!(t.elapsed() < Duration::from_secs(40), "{quoi} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        until(&mut acc, "connexion", &|a| a.logged_in() && a.relay_level > 0);
        acc.set_idle(true);
        // Amis dans les deux sens.
        hote.send(Cmd::Friend {
            pseudo: "AmiLien".into(),
            add: true,
        });
        wait(&hote, &|e| matches!(e, Event::Friends(_)));
        acc.client().send(Cmd::Friend {
            pseudo: "HoteLien".into(),
            add: true,
        });
        // L'invité dit oui ; l'hôte pas encore : rien ne bouge.
        until(&mut acc, "le relais dit son propriétaire", &|a| a.relay_at.is_some());
        acc.set_direct_choice("HoteLien", true);
        assert_eq!(
            read_liens(&acc.liens_path("AmiLien")),
            vec![("hotelien".to_string(), h.public)]
        );
        h.set_direct("HoteLien", &[], Some((hote_node.id(), attendus.clone())));
        for _ in 0..200 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.moving.is_none() && acc.direct_try.is_none() && !acc.direct_on);
        // (Tant que l'hôte n'a pas dit oui, le relais ne dit même pas chez qui on est.)
        assert_eq!(acc.direct_choice("HoteLien"), None);
        assert!(!acc.direct_friend_wants("HoteLien") && acc.take_direct_ask().is_none());
        assert_eq!(attendus.live(), 0);
        // L'hôte dit oui aussi : le lien direct s'ouvre, la seconde connexion remplace la
        // première.
        h.set_direct(
            "HoteLien",
            &["amilien".to_string()],
            Some((hote_node.id(), attendus.clone())),
        );
        let t = std::time::Instant::now();
        until(&mut acc, "le lien direct", &|a| a.take_link_moved());
        println!("LIAISON DIRECTE : lien passé en direct en {:?}", t.elapsed());
        until(&mut acc, "l'entrée par le lien direct", &|a| a.direct_on && a.logged_in());
        assert_ne!(acc.relay_at.as_ref().map(|(a, _)| a.clone()), Some(par_tunnel.clone()));
        assert_eq!(h.direct_guests(), vec!["amilien".to_string()]);
        until(&mut acc, "le relais redit son propriétaire", &|a| a.direct_linked("HoteLien"));
        assert_eq!(attendus.live(), 1);
        // Toujours connecté : une demande, sa réponse.
        acc.client().send(Cmd::Leaderboard { friends: false });
        until(&mut acc, "une réponse", &|a| a.leaderboard.is_some());
        // Et pas de nouvel essai.
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.moving.is_none() && acc.direct_try.is_none() && !acc.take_link_moved());
        // L'hôte coupe : le lien direct est fermé, le jeu repasse par le lien d'avant.
        h.set_direct("HoteLien", &[], Some((hote_node.id(), attendus.clone())));
        assert_eq!(attendus.live(), 0);
        until(&mut acc, "le retour au lien d'avant", &|a| !a.direct_on && a.logged_in());
        assert!(h.direct_guests().is_empty());
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!acc.direct_friend_wants("HoteLien") && acc.direct_try.is_none());
        // L'invité coupe de son côté : son oui n'est plus gardé. L'hôte le repropose alors
        // (il dit oui de nouveau) : la question se pose à l'invité, et rien ne s'ouvre.
        acc.set_direct_choice("HoteLien", false);
        assert!(read_liens(&acc.liens_path("AmiLien")).is_empty());
        h.set_direct(
            "HoteLien",
            &["amilien".to_string()],
            Some((hote_node.id(), attendus.clone())),
        );
        until(&mut acc, "la question", &|a| a.direct_friend_wants("HoteLien"));
        assert_eq!(acc.take_direct_ask().as_deref(), Some("HoteLien"));
        assert_eq!(acc.direct_choice("HoteLien"), Some(false));
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.moving.is_none() && acc.direct_try.is_none() && attendus.live() == 0);
        // (v450) Il dit oui de nouveau : le lien direct se rouvre. En partie (plus au menu),
        // l'hôte coupe : la perte est dite comme toute perte de connexion, et le compte
        // n'est plus tenu pour connecté.
        acc.set_direct_choice("HoteLien", true);
        until(&mut acc, "le lien direct, de nouveau", &|a| a.take_link_moved());
        until(&mut acc, "l'entrée par le lien direct", &|a| a.direct_on && a.logged_in());
        acc.set_idle(false);
        acc.error = None;
        h.set_direct("HoteLien", &[], Some((hote_node.id(), attendus.clone())));
        until(&mut acc, "la perte dite au joueur", &|a| !a.logged_in() && a.error.is_some());
        assert!(!acc.direct_on && !acc.direct_back);
        *TEST_NET.lock().unwrap() = None;
        drop(hote);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v450) La connexion ouverte pour un lien direct ne reste jamais sur une adresse morte :
    /// le lien direct d'abord ; fermé, le lien d'avant, une fois ; puis comme la première
    /// connexion avait joint le relais, autant de fois qu'il le faut. Un lien direct qui ne
    /// s'ouvre pas : rien, jamais (la première connexion reste).
    #[test]
    fn a_direct_connection_falls_back_on_the_previous_link_then_joins_like_the_first_time() {
        let key = [7u8; 32];
        let again = || Ok(("neuf".to_string(), Some([7u8; 32])));
        let no = || -> anyhow::Result<String> { panic!("le lien direct ne se rouvre pas seul") };
        let mut state = 0u8;
        let got = direct_route(&mut state, || Ok("direct".into()), "avant", key, again).unwrap();
        assert_eq!(got, ("direct".to_string(), Some(key)));
        assert_eq!(direct_route(&mut state, no, "avant", key, again).unwrap().0, "avant");
        assert_eq!(direct_route(&mut state, no, "avant", key, again).unwrap().0, "neuf");
        assert_eq!(direct_route(&mut state, no, "avant", key, again).unwrap().0, "neuf");
        let mut state = 0u8;
        let raté = || Err(anyhow::anyhow!("pas de chemin direct"));
        assert!(direct_route(&mut state, raté, "avant", key, again).is_err());
        assert!(direct_route(&mut state, no, "avant", key, again).is_err());
        assert!(direct_route(&mut state, no, "avant", key, again).is_err());
    }

    /// (v450) La liaison directe, des deux côtés par le jeu. Le propriétaire joue sur le
    /// relais de son PC, lancé par son jeu comme en mode « auto » (pas « intégré ») : son jeu
    /// le reconnaît à sa clé et l'a en main. Il accepte un ami ; l'ami, prévenu, accepte : le
    /// lien s'ouvre. Le propriétaire coupe son seul ami : l'ami l'apprend tout de suite (son
    /// jeu rentre par le lien d'avant en quelques secondes, pas après un long silence), puis
    /// le nœud à part du propriétaire est fermé. Il accepte de nouveau : le lien se rouvre
    /// sans attendre. L'ami coupe de son côté : son nœud à part est fermé sur-le-champ, son
    /// jeu rentre par le lien d'avant. Enfin une veille dans un monde : le relais ferme le
    /// lien quand la connexion de l'ami s'en va, et le retour de veille est préparé par le
    /// lien d'avant.
    #[test]
    fn the_owner_in_auto_mode_and_a_friend_link_directly_and_every_cut_is_told_at_once() {
        let _lock = chosen_lock();
        let root =
            std::env::temp_dir().join(format!("minelib-lien-auto-{}", rand::random::<u32>()));
        let dir_hote = root.join("hote").join("relais");
        let h = std::sync::Arc::new(
            minelib_relay::start(minelib_relay::Config {
                dir: dir_hote.clone(),
                bind: "127.0.0.1:0".into(),
                pow_bits: 4,
                name: "essai".into(),
            })
            .unwrap(),
        );
        // (Les jeux des essais n'ont pas de version.)
        h.direct_friends_since(0);
        let net = minelib_p2p::LocalNet::new();
        *TEST_NET.lock().unwrap() = Some(net.clone());
        // Comme `become_relay` : le relais lancé par ce jeu est gardé en main.
        *BECAME_RELAY.lock().unwrap() = Some(h.clone());
        // L'ami joint le relais comme du dehors : par un tunnel, qui dit une adresse qui
        // n'est pas celle de ce PC.
        let dehors = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let par_tunnel = dehors.local_addr().unwrap().to_string();
        let relais = h.addr;
        std::thread::spawn(move || {
            use std::io::Write;
            for c in dehors.incoming().flatten() {
                let Ok(mut r) = TcpStream::connect(relais) else {
                    continue;
                };
                if r.write_all(&minelib_p2p::preamble("203.0.113.9")).is_err() {
                    continue;
                }
                let (mut c2, mut r2) = (c.try_clone().unwrap(), r.try_clone().unwrap());
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut c2, &mut r2);
                    let _ = r2.shutdown(std::net::Shutdown::Both);
                });
                let mut c = c;
                std::thread::spawn(move || {
                    let _ = std::io::copy(&mut r, &mut c);
                    let _ = c.shutdown(std::net::Shutdown::Both);
                });
            }
        });
        fn both(
            hote: &mut Accounts,
            ami: &mut Accounts,
            quoi: &str,
            f: &dyn Fn(&mut Accounts, &mut Accounts) -> bool,
        ) {
            let t = std::time::Instant::now();
            loop {
                hote.poll();
                ami.poll();
                if f(hote, ami) {
                    if t.elapsed() > Duration::from_secs(2) {
                        println!("LIAISON DIRECTE (lent) : {quoi} — {:?}", t.elapsed());
                    }
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{quoi} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        // Le propriétaire : son jeu joint le relais de ce PC, qui n'est pas « intégré ».
        let mut hote = Accounts::new(
            h.addr.to_string(),
            &crypto::hex(&h.public),
            dir_hote.clone(),
            String::new(),
        );
        hote.sent = Some(("HoteAuto".into(), "motdepasse".into()));
        hote.send(Cmd::Register {
            pseudo: "HoteAuto".into(),
            password: "motdepasse".into(),
        });
        let mut acc = Accounts::new(
            par_tunnel.clone(),
            &crypto::hex(&h.public),
            root.join("joueur").join("relais"),
            String::new(),
        );
        acc.sent = Some(("AmiAuto".into(), "motdepasse".into()));
        acc.send(Cmd::Register {
            pseudo: "AmiAuto".into(),
            password: "motdepasse".into(),
        });
        both(&mut hote, &mut acc, "les deux connexions", &|h, a| {
            h.logged_in() && h.relay_level > 0 && a.logged_in() && a.relay_level > 0
        });
        assert!(hote.embedded.is_none(), "pas de relais intégré : comme en mode « auto »");
        assert!(hote.on_own_relay() && hote.own_relay().is_some());
        assert!(!acc.on_own_relay() && acc.own_relay().is_none());
        acc.set_idle(true);
        // Amis dans les deux sens.
        hote.client().send(Cmd::Friend {
            pseudo: "AmiAuto".into(),
            add: true,
        });
        acc.client().send(Cmd::Friend {
            pseudo: "HoteAuto".into(),
            add: true,
        });
        both(&mut hote, &mut acc, "les amis", &|h, a| {
            h.friends.iter().any(|f| f.0 == "AmiAuto") && a.friends.iter().any(|f| f.0 == "HoteAuto")
        });
        // Chez le propriétaire, la liaison se règle avec tout ami ; rien n'est encore accepté,
        // et l'ami ne sait même pas chez qui il est.
        assert_eq!(hote.direct_choice("AmiAuto"), Some(false));
        assert_eq!(acc.direct_choice("HoteAuto"), None);
        hote.note_friend_accepted("AmiAuto");
        assert_eq!(hote.take_direct_ask().as_deref(), Some("AmiAuto"));
        hote.set_direct_choice("AmiAuto", true);
        // L'ami est prévenu par le relais : la question se pose chez lui.
        both(&mut hote, &mut acc, "la question chez l'ami", &|_, a| {
            a.direct_friend_wants("HoteAuto")
        });
        assert_eq!(acc.take_direct_ask().as_deref(), Some("HoteAuto"));
        assert!(hote.friends_node.is_some() && !acc.direct_on);
        acc.set_direct_choice("HoteAuto", true);
        both(&mut hote, &mut acc, "le lien direct", &|h, a| {
            a.direct_on && a.logged_in() && a.direct_linked("HoteAuto") && h.direct_linked("AmiAuto")
        });
        assert!(acc.take_link_moved());
        assert_eq!(hote.direct_guests(), vec!["amiauto".to_string()]);
        assert!(acc
            .direct_link
            .as_ref()
            .is_some_and(|l| l.node.is_some() && l.back == par_tunnel));
        // Le propriétaire coupe son seul ami : l'ami l'apprend tout de suite, et son jeu
        // rentre par le lien d'avant sans rien demander.
        let t = std::time::Instant::now();
        hote.set_direct_choice("AmiAuto", false);
        both(&mut hote, &mut acc, "le retour de l'ami au lien d'avant", &|_, a| {
            !a.direct_on && a.logged_in() && a.direct_link.is_none()
        });
        let pris = t.elapsed();
        println!("LIAISON DIRECTE : coupée par le propriétaire, l'ami est rentré en {pris:?}");
        assert!(pris < Duration::from_secs(8), "l'ami a attendu {pris:?}");
        assert_eq!(acc.relay_at.as_ref().map(|r| r.0.clone()), Some(par_tunnel.clone()));
        assert!(acc.error.is_none(), "rien n'est montré au joueur : {:?}", acc.error);
        both(&mut hote, &mut acc, "le nœud à part du propriétaire fermé", &|h, _| {
            h.friends_node.is_none() && h.direct_guests().is_empty()
        });
        // Il accepte de nouveau : le lien se rouvre sans attendre le délai d'un lien tombé.
        hote.set_direct_choice("AmiAuto", true);
        both(&mut hote, &mut acc, "le lien direct, de nouveau", &|h, a| {
            a.direct_on && a.logged_in() && h.direct_linked("AmiAuto")
        });
        // L'ami coupe de son côté : son nœud à part est fermé sur-le-champ, sans attendre le
        // relais ; son jeu rentre par le lien d'avant.
        acc.set_direct_choice("HoteAuto", false);
        assert!(acc.direct_link.as_ref().is_none_or(|l| l.node.is_none()));
        both(&mut hote, &mut acc, "le retour de l'ami, coupé par lui", &|h, a| {
            !a.direct_on && a.logged_in() && a.direct_link.is_none() && !h.direct_linked("AmiAuto")
        });
        both(&mut hote, &mut acc, "le relais redit son propriétaire", &|_, a| {
            a.direct_choice("HoteAuto") == Some(false)
        });
        let (ask, err) = (acc.take_direct_ask(), acc.error.clone());
        assert!(ask.is_none() && err.is_none(), "question : {ask:?} ; erreur : {err:?}");
        // Il accepte de nouveau, le lien se rouvre ; puis une veille dans un monde : sa
        // connexion s'en va, le relais ferme le lien (c'était la dernière de l'ami). Personne
        // ne dira « connexion perdue » : le retour de veille est préparé par le lien d'avant.
        acc.set_direct_choice("HoteAuto", true);
        both(&mut hote, &mut acc, "le lien direct, une troisième fois", &|h, a| {
            a.direct_on && a.logged_in() && h.direct_linked("AmiAuto")
        });
        assert_ne!(acc.relay_at.as_ref().map(|r| r.0.clone()), Some(par_tunnel.clone()));
        acc.dozing = Some(7);
        acc.client = None;
        both(&mut hote, &mut acc, "le retour de veille par le lien d'avant", &|h, a| {
            a.direct_link.is_none()
                && !a.direct_on
                && a.relay_at.as_ref().map(|r| r.0.clone()) == Some(par_tunnel.clone())
                && !h.direct_linked("AmiAuto")
        });
        acc.dozing = None;
        // (v452) L'hôte joue sur le relais de son PC : le vrai compte de ce que ce PC envoie
        // par les serveurs relais d'iroh lui est relevé une fois par seconde (ici rien ne
        // passe par eux : tout est local). L'ami, lui, n'est pas chez lui : rien. Au menu :
        // plus de relevé.
        hote.set_idle(false);
        let before = hote.iroh_load().0;
        both(&mut hote, &mut acc, "le compte des serveurs d'iroh, relevé", &|h, _| {
            let (stamp, load) = h.iroh_load();
            stamp != before && load == Some(&(0.0, Vec::new()))
        });
        assert_eq!(acc.iroh_load().1, None, "l'ami n'est pas sur le relais de son PC");
        hote.set_idle(true);
        both(&mut hote, &mut acc, "au menu, plus de relevé", &|h, _| h.iroh_load().1.is_none());
        // (v452) À la fermeture du jeu, c'est bien ce relais-là (lancé comme en « auto »,
        // pas « intégré ») qui confie ses mondes ; un jeu qui n'en a lancé aucun : rien.
        assert_eq!(hote.with_launched_relay(|r| r.public), Some(h.public));
        hote.release_relay();
        // (v459) Et il range ses mondes avant que le jeu ne se ferme (ici, rien ne va au dépôt :
        // rien à attendre).
        assert_eq!(hote.put_away_relay().left, 0);
        assert_eq!(hote.relay_worlds_out(), 0);
        *TEST_NET.lock().unwrap() = None;
        *BECAME_RELAY.lock().unwrap() = None;
        assert_eq!(hote.with_launched_relay(|r| r.public), None);
        drop(acc);
        drop(hote);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v279) Les relais où le compte s'est connecté sont retenus, le dernier d'abord, sans
    /// doublon et pas plus de `KNOWN_MAX` ; ni ce PC ni un relais déjà essayé sans succès ne
    /// sont rejoints.
    #[test]
    fn relays_used_before_are_kept_and_tried_first() {
        let _lock = chosen_lock();
        let root = std::env::temp_dir().join(format!("minelib-connus-{}", std::process::id()));
        let dir = root.join("relais");
        std::fs::create_dir_all(&dir).unwrap();
        let ad = |n: u8| minelib_p2p::Ad {
            node: [n; 32],
            noise: [n.wrapping_add(100); 32],
            name: format!("Relais {n}"),
            since: 0,
            seen: 0,
        };
        // Rien de choisi à ce lancement : rien n'est retenu.
        *CHOSEN.lock().unwrap() = None;
        remember_relay(&dir);
        assert!(known_relays(&dir).is_empty());
        for n in [1u8, 2, 1, 3] {
            *CHOSEN.lock().unwrap() = Some(ad(n));
            remember_relay(&dir);
        }
        let nodes = |l: Vec<minelib_p2p::Ad>| l.iter().map(|a| a.node[0]).collect::<Vec<u8>>();
        assert_eq!(nodes(known_relays(&dir)), vec![3, 1, 2]);
        assert_eq!(known_relays(&dir)[0].noise, [103; 32]);
        for n in 10..30u8 {
            *CHOSEN.lock().unwrap() = Some(ad(n));
            remember_relay(&dir);
        }
        assert_eq!(known_relays(&dir).len(), KNOWN_MAX);
        assert_eq!(known_relays(&dir)[0].node, [29; 32]);
        // Ni soi-même (nœud ou clé de son propre relais), ni un relais déjà essayé.
        let pinned = pinned_relays(&dir, [29; 32], Some([128; 32]), &[[27; 32]]);
        assert_eq!(nodes(pinned), vec![26, 25, 24, 23, 22]);
        // (v298) Une invitation reçue passe avant les relais déjà utilisés ; et le relais
        // où le compte se connecte est écrit dans `invitation.txt`, relisible tel quel par
        // l'ami qui colle la ligne dans ses options.
        set_invitation(&minelib_p2p::format_relays(&[ad(77)]));
        let pinned = pinned_relays(&dir, [29; 32], Some([128; 32]), &[[27; 32]]);
        assert_eq!(nodes(pinned), vec![77, 26, 25, 24, 23, 22]);
        set_invitation("");
        *CHOSEN.lock().unwrap() = Some(ad(5));
        write_invitation(&dir);
        let text = std::fs::read_to_string(dir.with_file_name("invitation.txt")).unwrap();
        let line = text.lines().find_map(|l| l.strip_prefix("invitation=")).expect("la ligne");
        let back = minelib_p2p::parse_relays(line);
        assert_eq!((back.len(), back[0].node, back[0].noise), (1, [5; 32], [105; 32]));
        *CHOSEN.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v426) Un relais déjà utilisé qui ne répond plus est retenu depuis son premier silence ;
    /// au bout de trois jours il n'est plus attendu, et il le redevient dès qu'il répond. Un
    /// relais qu'on n'a jamais utilisé n'est pas retenu, ni un relais oublié de `relais_connus`.
    #[test]
    fn a_known_relay_silent_for_three_days_is_no_longer_waited_for() {
        let root = std::env::temp_dir().join(format!("minelib-muets-{}", rand::random::<u32>()));
        let dir = root.join("relais");
        std::fs::create_dir_all(&dir).unwrap();
        let ad = |n: u8| minelib_p2p::Ad {
            node: [n; 32],
            noise: [n.wrapping_add(100); 32],
            name: format!("Relais {n}"),
            since: 0,
            seen: 0,
        };
        let write_known = |l: &[minelib_p2p::Ad]| {
            std::fs::write(dir.with_file_name("relais_connus"), minelib_p2p::format_relays(l))
                .unwrap()
        };
        write_known(&[ad(1), ad(2)]);
        let t0 = 1_800_000_000u64;
        let day = 24 * 3600;
        note_relay_answer(&dir, [1; 32], false, t0);
        note_relay_answer(&dir, [1; 32], false, t0 + day);
        note_relay_answer(&dir, [9; 32], false, t0);
        assert_eq!(silent_relays(&dir), vec![([1; 32], t0)], "depuis le premier silence");
        assert!(long_silent(&dir, t0 + 3 * day - 1).is_empty());
        assert_eq!(long_silent(&dir, t0 + 3 * day), vec![[1; 32]]);
        // Il répond : de nouveau attendu.
        note_relay_answer(&dir, [1; 32], true, t0 + 4 * day);
        assert!(silent_relays(&dir).is_empty());
        // Muet puis oublié de `relais_connus` : sa ligne part aussi.
        note_relay_answer(&dir, [2; 32], false, t0);
        write_known(&[ad(1)]);
        note_relay_answer(&dir, [1; 32], true, t0);
        assert!(silent_relays(&dir).is_empty());
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v426) Un relais déjà joint directement (relais déjà utilisés, invitations, officiels)
    /// n'est pas essayé une seconde fois par la liste du DHT ; le reste ne change pas (ni un
    /// relais déjà essayé, ni soi-même, quatre au plus).
    #[test]
    fn a_relay_tried_directly_is_not_tried_again_from_the_list() {
        let ad = |n: u8| minelib_p2p::Ad {
            node: [n; 32],
            noise: [n.wrapping_add(100); 32],
            name: format!("Relais {n}"),
            since: 0,
            seen: 0,
        };
        let list: Vec<minelib_p2p::Ad> = (1..=8).map(ad).collect();
        let nodes = |l: Vec<minelib_p2p::Ad>| l.iter().map(|a| a.node[0]).collect::<Vec<u8>>();
        let picked = listed_candidates(list.clone(), &[[2; 32]], [3; 32], Some([104; 32]), &[[5; 32]]);
        assert_eq!(nodes(picked), vec![1, 6, 7, 8]);
        assert_eq!(nodes(listed_candidates(list, &[], [0; 32], None, &[])), vec![1, 2, 3, 4]);
        // Et `auto_relay` n'attend les relais joints directement que s'il y en a un à attendre.
        let src = include_str!("account.rs");
        let f = &src[src.find("\nfn auto_relay(").unwrap()..];
        let f = &f[..f.find("\n}\n").unwrap()];
        assert!(f.contains("pinned(first_wait)") && f.contains("pinned(last_wait)"), "{f}");
        assert!(f.contains("listed_candidates(list, failed, node.id(), mine, &pinned_nodes)"));
    }
}

/// (v315) Faut-il demander la suite du classement ? `have` lignes reçues, liste défilée
/// jusqu'à `scroll`, suite déjà demandée quand on en avait `asked`.
fn rank_more(have: usize, scroll: usize, asked: usize) -> bool {
    have > 0 && have.is_multiple_of(proto::RANK_PAGE) && asked != have && scroll + 60 >= have
}

#[cfg(test)]
mod move_tests {
    /// (v345) Avant chaque connexion, le jeu donne au client de quoi faire déménager le
    /// compte (2FA comprise) vers un relais officiel, ou rien (`MoveHome(None)`, par exemple
    /// sans relais officiel) : jamais le reste d'une demande d'avant. Le compte déménagé, ce
    /// PC le retient (`AccountMoved`).
    #[test]
    fn every_login_says_first_what_the_account_takes_if_it_moves() {
        let src = include_str!("account.rs");
        let f = &src[src.find("    fn send(&mut self, cmd: Cmd) {").unwrap()..];
        let f = &f[..f.find("\n    }\n").unwrap()];
        let (home, send) = (
            f.find("Cmd::MoveHome(home)").unwrap(),
            f.rfind("self.client().send(cmd)").unwrap(),
        );
        assert!(home < send, "{f}");
        assert!(f.contains("if let Cmd::Login { pseudo, .. } = &cmd"));
        let moved = &src[src
            .find("Event::AccountMoved { pseudo, relay, key } => {")
            .unwrap()..];
        let moved = &moved[..moved.find("Event::AccountCopied").unwrap()];
        assert!(moved.contains("self.moved_path(&pseudo)") && moved.contains("crypto::hex(&key)"));
        // (v425) Ce que calculait `move_home_for` est dans `move_home_in` (aussi pour le fil
        // de la connexion automatique).
        let f = &src[src.find("    fn move_home_for(").unwrap()..];
        let f = &f[..f.find("\n    }\n").unwrap()];
        assert!(f.contains("move_home_in(&self.relay_dir, pseudo)"), "{f}");
        let f = &src[src.find("\nfn move_home_in(").unwrap()..];
        let f = &f[..f.find("\n}\n").unwrap()];
        assert!(
            f.contains("minelib_p2p::official()") && f.contains("export.totp?"),
            "{f}"
        );
        // (v425) La connexion automatique lancée par son fil : de quoi déménager d'abord, puis
        // la connexion.
        let f = &src[src.find("    fn read_auto_with(").unwrap()..];
        let f = &f[..f.find("\n    }\n").unwrap()];
        let (home, login) = (
            f.find("cmds.send(Cmd::MoveHome(home))").unwrap(),
            f.find("cmds.send(cmd)").unwrap(),
        );
        assert!(home < login, "{f}");
    }
}

#[cfg(test)]
mod direct_minor_tests {
    use super::direct_allowed_on;
    use crate::parental::Palier;

    /// (v487) Sur un téléphone, la liaison directe n'existe qu'à 18 ans et plus ; sur un PC,
    /// rien ne change.
    #[test]
    fn no_direct_link_on_a_phone_set_for_a_minor() {
        assert!(!direct_allowed_on(true, Palier::ToutPublic));
        assert!(!direct_allowed_on(true, Palier::Douze));
        assert!(direct_allowed_on(true, Palier::DixHuit));
        for p in [Palier::ToutPublic, Palier::Douze, Palier::DixHuit] {
            assert!(direct_allowed_on(false, p));
        }
    }
}

#[cfg(test)]
mod rank_tests {
    use super::*;

    /// (v315) La suite du classement est demandée quand on approche de la fin d'une page
    /// pleine, une seule fois ; jamais quand la dernière page n'était pas pleine (c'est la
    /// fin du classement).
    #[test]
    fn the_next_ranking_page_is_asked_once_near_the_end_of_a_full_page() {
        let page = proto::RANK_PAGE;
        assert!(!rank_more(page, 0, 0), "en haut de la liste : pas encore");
        assert!(rank_more(page, page - 40, 0));
        assert!(!rank_more(page, page - 40, page), "déjà demandée");
        assert!(rank_more(2 * page, 2 * page - 10, page));
        assert!(!rank_more(page + 37, page + 30, page), "fin du classement");
        assert!(!rank_more(0, 0, 0));
    }
}

#[cfg(test)]
mod list_tests {
    use super::*;

    fn entry(name: &str, creator: &str, active: u64) -> ServerEntry {
        ServerEntry {
            id: 1,
            host: creator.into(),
            name: name.into(),
            map: name.into(),
            players: 0,
            max_players: 0,
            region: String::new(),
            relay_node: [0; 32],
            relay_key: [0; 32],
            relay_addr: String::new(),
            peak: 0,
            active,
            opened: 0,
            asleep: false,
            keeper: String::new(),
            world: String::new(),
            creator: creator.into(),
        }
    }

    /// (v325) Ses propres mondes en tête de la liste, le plus récemment actif d'abord ; les
    /// autres dans l'ordre du relais.
    #[test]
    fn own_worlds_come_first_most_recently_active_first() {
        let mut l = vec![
            entry("a", "Zoe", 50),
            entry("vieux", "Ana", 10),
            entry("b", "Bob", 90),
            entry("neuf", "ana", 30),
            entry("c", "Zed", 70),
        ];
        own_first(&mut l, "ANA");
        let names: Vec<&str> = l.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["neuf", "vieux", "a", "b", "c"]);
        own_first(&mut l, "");
        assert_eq!(l[2].name, "a", "sans compte : rien ne bouge");
    }

    fn far_entry(name: &str, relay: u8) -> ServerEntry {
        let mut e = entry(name, "Foxy", 10);
        e.relay_key = [relay; 32];
        e.relay_node = [relay + 100; 32];
        e.world = format!("foxy/{name}");
        e
    }

    /// (v427) Mode local : les mondes d'un relais du réseau local s'ajoutent à la liste avec
    /// son adresse (joint en direct) ; ceux du même relais arrivés aussi par le réseau partent
    /// (une seule fois chacun) ; ceux d'ici et des autres relais restent.
    #[test]
    fn worlds_of_the_local_network_are_added_once_and_joined_directly() {
        let mut list = vec![
            entry("ici", "Fox", 50),
            far_entry("par le réseau", 7),
            far_entry("ailleurs", 8),
        ];
        let lan = mark_lan(
            vec![entry("par le réseau", "Foxy", 10), entry("autre", "Foxy", 5)],
            "192.168.1.30:27650".parse().unwrap(),
            [7; 32],
        );
        assert!(lan.iter().all(|e| e.elsewhere() && e.relay_node == [0; 32]));
        merge_lan(&mut list, &lan);
        let got: Vec<(&str, &str)> = list
            .iter()
            .map(|e| (e.name.as_str(), e.relay_addr.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("ici", ""),
                ("ailleurs", ""),
                ("par le réseau", "192.168.1.30:27650"),
                ("autre", "192.168.1.30:27650"),
            ]
        );
        // Ce relais est connu aussi par le réseau : son nœud reste (s'il ne répond pas en
        // direct, on le joint par le réseau).
        assert!(list[2..].iter().all(|e| e.relay_node == [107; 32]));
    }

    /// (v427) Les mondes d'un autre relais déjà vus restent dans la liste quand il ne répond
    /// plus (endormis, ce relais marqué injoignable), jamais ceux du relais où l'on est ; ils
    /// reprennent leur état dès qu'il revient, et sont oubliés au bout de 30 jours.
    #[test]
    fn the_worlds_of_a_relay_that_stops_answering_stay_in_the_list() {
        let mut far = Vec::new();
        let now = 1_000_000;
        let mut open = far_entry("ile", 7);
        open.players = 2;
        open.id = 42;
        let mut list = vec![entry("ici", "Fox", 50), open.clone(), far_entry("mer", 8)];
        // (v434) « mer » est à liste d'invités, sur le relais 8 : retenu comme tel.
        let mer_key = list[2].world.clone();
        let guests: HashSet<([u8; 32], String)> = [([8; 32], mer_key.clone())].into_iter().collect();
        let none = HashSet::new();
        let (changed, off) = note_far(&mut far, &mut list, None, now, &guests);
        assert!(changed && off.is_empty());
        assert_eq!(list.len(), 3, "tous joignables : rien d'ajouté");
        assert_eq!(far.iter().find(|f| f.key == [8; 32]).unwrap().guests, vec![mer_key]);
        assert!(far.iter().find(|f| f.key == [7; 32]).unwrap().guests.is_empty());
        // Le relais 7 ne répond plus : ses mondes restent, endormis ; pas ceux du relais 8,
        // qui est celui où l'on est maintenant.
        let mut list = vec![entry("ici", "Fox", 50)];
        let (_, off) = note_far(&mut far, &mut list, Some([8; 32]), now + 60, &none);
        assert_eq!(off.into_iter().collect::<Vec<_>>(), vec![[7; 32]]);
        let ile = list.iter().find(|e| e.name == "ile").expect("gardé dans la liste");
        assert!(ile.asleep && ile.players == 0 && ile.id == 0 && ile.elsewhere());
        assert!(!list.iter().any(|e| e.name == "mer"));
        // Il revient : ses mondes tels qu'il les donne. Le relais 8, qui n'est plus celui où
        // l'on est et n'est pas dans la liste, est injoignable à son tour.
        let mut list = vec![open.clone()];
        let (_, off) = note_far(&mut far, &mut list, None, now + 120, &guests);
        assert_eq!(off.into_iter().collect::<Vec<_>>(), vec![[8; 32]]);
        assert_eq!(list.len(), 2);
        assert!(list[0].players == 2 && !list[0].asleep);
        assert!(list[1].name == "mer" && list[1].asleep);
        // (Toujours retenu à liste d'invités : le relais 8 ne répond pas, rien n'a changé.)
        assert_eq!(far.iter().find(|f| f.key == [8; 32]).unwrap().guests.len(), 1);
        // 30 jours sans nouvelles : oubliés.
        let mut list = Vec::new();
        let (changed, off) = note_far(&mut far, &mut list, None, now + 31 * 86_400, &none);
        assert!(changed && off.is_empty() && list.is_empty() && far.is_empty());
    }

    /// (v442) Les mondes publics d'un relais éteint, lus au dépôt par notre relais, se montrent
    /// même si ce PC n'a jamais vu ce relais allumé ; pour un relais déjà vu, sa liste au dépôt
    /// remplace ses mondes publics (ceux qu'elle n'a plus s'en vont, ceux à liste d'invités
    /// restent, ceux vus de nos yeux depuis aussi) ; rien pour un relais qui répond.
    #[test]
    fn the_public_worlds_of_a_relay_never_seen_show_from_the_list_it_left_at_the_depot() {
        let now = 1_000_000;
        // Ce que rend `Cmd::StoredServers` : `id` est l'heure de la liste du relais.
        let stored = |name: &str, relay: u8, saved: u64| {
            let mut e = far_entry(name, relay);
            e.id = saved;
            e.asleep = true;
            e
        };
        let none = HashSet::new();
        // Jamais vu : il entre dans ce que ce PC sait, et dans la liste, injoignable.
        let mut far = Vec::new();
        let lus = vec![stored("ile", 7, now - 500)];
        assert!(merge_stored(&mut far, &lus, &[], None));
        assert!(!merge_stored(&mut far, &lus, &[], None), "la même liste : rien à refaire");
        let mut list = vec![entry("ici", "Fox", 50)];
        let (_, off) = note_far(&mut far, &mut list, None, now, &none);
        assert_eq!(off.into_iter().collect::<Vec<_>>(), vec![[7; 32]]);
        let ile = list.iter().find(|e| e.name == "ile").expect("dans la liste");
        assert!(ile.asleep && ile.id == 0 && ile.relay_key == [7; 32] && ile.relay_node == [107; 32]);
        // Un relais déjà vu (8), avec un monde public « mer », un monde à liste d'invités
        // « cave », vus il y a une heure. Sa liste au dépôt, plus récente, n'a plus que « lac ».
        let cave = far_entry("cave", 8).world;
        far.push(FarRelay {
            key: [8; 32],
            seen: now - 3600,
            worlds: vec![far_entry("mer", 8), far_entry("cave", 8)],
            guests: vec![cave],
            listed: 0,
        });
        let mut lac = stored("lac", 8, now - 60);
        lac.relay_node = [0; 32];
        assert!(merge_stored(&mut far, &[lac], &[], None));
        let f = far.iter().find(|f| f.key == [8; 32]).unwrap();
        let mut noms: Vec<&str> = f.worlds.iter().map(|w| w.name.as_str()).collect();
        noms.sort();
        assert_eq!(noms, ["cave", "lac"], "« mer » n'est plus public : parti");
        assert!(f.worlds.iter().all(|w| w.relay_node == [108; 32]), "son nœud est gardé");
        // Une liste plus ancienne que ce que ce PC a vu de ses yeux : ses mondes vus restent.
        let mut far2 = vec![FarRelay {
            key: [9; 32],
            seen: now,
            worlds: vec![far_entry("mer", 9)],
            guests: Vec::new(),
            listed: 0,
        }];
        assert!(merge_stored(&mut far2, &[stored("lac", 9, now - 600)], &[], None));
        assert_eq!(far2[0].worlds.len(), 2);
        // Une liste vide (une fiche sans monde) : ses mondes publics s'en vont.
        let mut vide = stored("", 8, now);
        vide.world = String::new();
        assert!(merge_stored(&mut far, &[vide], &[], None));
        let f = far.iter().find(|f| f.key == [8; 32]).unwrap();
        assert_eq!(f.worlds.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(), ["cave"]);
        // Un relais qui répond en ce moment, ou celui où l'on est : rien à prendre du dépôt.
        let mut far3 = Vec::new();
        assert!(!merge_stored(&mut far3, &lus, &[[7; 32]], None));
        assert!(!merge_stored(&mut far3, &lus, &[], Some([7; 32])));
        assert!(far3.is_empty());
    }
}

#[cfg(test)]
mod login_file_tests {
    use super::*;

    /// Les fichiers de connexion (compte gardé, jeton d'appareil) sont liés au matériel : la
    /// même session Windows, le même dossier, sur une autre machine, ne donnent pas la clé.
    #[test]
    fn a_login_file_copied_to_another_machine_does_not_open() {
        let dir = std::path::Path::new("C:/Users/x/AppData/Roaming/.minelib/relay");
        let (here, there) = ([7u8; 32], [8u8; 32]);
        let key = session_key_of(dir, Some(&here));
        let sealed = crypto::seal(&key, b"Fox\nmot de passe");
        assert!(crypto::open(&session_key_of(dir, Some(&here)), &sealed).is_ok());
        assert!(crypto::open(&session_key_of(dir, Some(&there)), &sealed).is_err());
        // La clé d'avant (sans le matériel) ne l'ouvre pas non plus.
        assert!(crypto::open(&session_key_of(dir, None), &sealed).is_err());
    }

    /// (Les essais qui changent le dossier des comptes de ce programme, un à la fois.)
    static DOSSIER: std::sync::Mutex<()> = std::sync::Mutex::new(());

    /// (Propriétaire) La clé du propriétaire est créée une fois sur ce PC, relue telle quelle,
    /// jamais remplacée par une autre ; un fichier qui ne s'ouvre pas (venu d'une autre
    /// machine) n'est pas écrasé. Le jeu ne la reconnaît que si elle est inscrite.
    #[test]
    fn the_owner_key_is_made_once_on_this_pc_and_never_replaced() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-proprio-{}", std::process::id()));
        let relay_dir = tmp.join("relay");
        let _a = Accounts::new("127.0.0.1:1".into(), "", relay_dir.clone(), String::new());
        *OWNER.lock().unwrap() = None;
        let (k, created) = owner_create().unwrap();
        assert!(created);
        let (again, created) = owner_create().unwrap();
        assert!(!created && again.to_bytes() == k.to_bytes());
        *OWNER.lock().unwrap() = None;
        assert_eq!(owner_key().map(|k| k.to_bytes()), Some(k.to_bytes()), "relue du fichier");
        assert!(owner_ready().is_none() || proto::is_owner_key(&k.verifying_key().to_bytes()));
        // Un fichier d'une autre machine : il ne s'ouvre pas, et il n'est pas remplacé.
        let path = tmp.join("comptes").join("proprietaire.cle");
        let ailleurs = crypto::seal(&[9; 32], &[1; 32]);
        std::fs::write(&path, &ailleurs).unwrap();
        *OWNER.lock().unwrap() = None;
        assert!(owner_key().is_none());
        assert!(owner_create().is_err());
        assert_eq!(std::fs::read(&path).unwrap(), ailleurs);
        *OWNER.lock().unwrap() = None;
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// Un fichier d'avant s'ouvre encore une fois, et il est réécrit lié à ce PC.
    #[test]
    fn a_login_file_from_before_is_read_once_then_bound_to_this_machine() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-session-{}", std::process::id()));
        let relay_dir = tmp.join("relay");
        std::fs::create_dir_all(tmp.join("comptes")).unwrap();
        let a = Accounts::new("127.0.0.1:1".into(), "", relay_dir.clone(), String::new());
        let old = crypto::seal(&session_key_of(&relay_dir, None), b"Fox\nsecret");
        std::fs::write(a.session_path(), &old).unwrap();
        assert_eq!(a.remembered(), Some(("Fox".into(), "secret".into())));
        let now = std::fs::read(a.session_path()).unwrap();
        assert!(crypto::open(&session_key_of(&relay_dir, None), &now).is_err());
        assert!(crypto::open(&a.session_key(), &now).is_ok());
        assert_eq!(a.remembered(), Some(("Fox".into(), "secret".into())));
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// (v425) Un relais local où `pseudo` est inscrit, et le joueur de ce PC (`Accounts`) qui
    /// le garde pour la connexion automatique (`session` : le fichier de connexion écrit).
    fn auto_setup(
        tag: &str,
        pseudo: &str,
        session: bool,
    ) -> (std::path::PathBuf, minelib_relay::Handle, Accounts) {
        let root = std::env::temp_dir().join(format!("minelib-{tag}-{}", rand::random::<u32>()));
        let h = minelib_relay::start(minelib_relay::Config {
            dir: root.join("relais"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "essai".into(),
        })
        .unwrap();
        let c = Client::spawn(h.addr.to_string(), Some(h.public));
        c.send(Cmd::Register {
            pseudo: pseudo.into(),
            password: "motdepasse".into(),
        });
        let t = std::time::Instant::now();
        loop {
            match c.poll() {
                Some(Event::LoggedIn { .. }) => break,
                Some(Event::Error(m) | Event::Offline(m)) => panic!("inscription : {m}"),
                _ => {}
            }
            assert!(t.elapsed() < Duration::from_secs(30), "inscription trop longue");
            std::thread::sleep(Duration::from_millis(2));
        }
        let relay_dir = root.join("joueur").join("relais");
        if session {
            remember_in(&relay_dir, pseudo, "motdepasse");
        }
        let mut acc = Accounts::new(
            h.addr.to_string(),
            &crypto::hex(&h.public),
            relay_dir,
            String::new(),
        );
        // (La connexion automatique du lancement : c'est elle qu'on lance à la main.)
        acc.auto_tried = true;
        (root, h, acc)
    }

    /// (v425) La connexion automatique ne fait pas attendre le fil des images : le relais est
    /// joint pendant que les fichiers de connexion se lisent (ici lentement, comme l'empreinte
    /// du PC par PowerShell chez Viendax), et la connexion au compte part dès qu'ils sont lus,
    /// sans qu'une seule image passe (`poll` n'est jamais appelé : pendant la préparation du
    /// rendu, le fil des images ne tourne pas).
    #[test]
    fn the_automatic_login_goes_on_without_the_frame_thread() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, h, mut acc) = auto_setup("auto-sans-image", "Lent", true);
        let read = std::sync::Arc::new(AtomicBool::new(false));
        let r = read.clone();
        let t = std::time::Instant::now();
        acc.read_auto_with(move |dir| {
            std::thread::sleep(Duration::from_millis(1500));
            let got = AutoLogin::read(&dir);
            r.store(true, Ordering::SeqCst);
            got
        });
        assert!(t.elapsed() < Duration::from_millis(500), "le fil des images a attendu");
        assert!(!acc.auto_settled(), "connexion automatique pas encore finie");
        assert!(acc.busy.is_some(), "rien à cliquer en attendant");
        // Ce que dit le fil du relais, lu directement (sans `poll`).
        let (mut joined_early, mut logged) = (false, false);
        while !logged {
            while let Some(e) = acc.client.as_ref().unwrap().poll() {
                match e {
                    Event::Relay { .. } => joined_early |= !read.load(Ordering::SeqCst),
                    Event::LoggedIn { pseudo, .. } => {
                        assert_eq!(pseudo, "Lent");
                        logged = true;
                    }
                    Event::Error(m) | Event::Offline(m) => panic!("connexion : {m}"),
                    _ => {}
                }
            }
            assert!(t.elapsed() < Duration::from_secs(30), "pas connecté");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(joined_early, "relais pas joint pendant la lecture des fichiers");
        drop(acc);
        drop(h);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v425) Ce que le fil a lu devient la connexion en cours, comme avant : une fois
    /// connecté, la connexion automatique est finie, et le compte reste gardé sur ce PC (le
    /// même fichier, qui s'ouvre toujours avec la clé de ce PC).
    #[test]
    fn the_automatic_login_read_on_its_thread_ends_like_before() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, h, mut acc) = auto_setup("auto-comme-avant", "Matinal", true);
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        assert!(!acc.auto_settled());
        let t = std::time::Instant::now();
        while !acc.logged_in() {
            acc.poll();
            assert!(t.elapsed() < Duration::from_secs(30), "pas connecté");
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(acc.auto_settled());
        assert!(acc.error.is_none() && acc.busy.is_none());
        assert_eq!(acc.login_secret, Some(("Matinal".into(), "motdepasse".into())));
        assert_eq!(acc.pseudo, "Matinal");
        assert_eq!(acc.remembered(), Some(("Matinal".into(), "motdepasse".into())));
        drop(acc);
        drop(h);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v425) Un compte gardé qui ne s'ouvre pas sur ce PC (fichier venu d'ailleurs) : la
    /// connexion automatique finit sans connexion ni message, et rien ne reste affiché (le
    /// relais joint d'avance n'annonce rien).
    #[test]
    fn an_unreadable_saved_login_ends_quietly() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, h, mut acc) = auto_setup("auto-illisible", "Ailleurs", false);
        let file = acc.session_path();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, crypto::seal(&[9; 32], b"Ailleurs\nmotdepasse")).unwrap();
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        let t = std::time::Instant::now();
        while !acc.auto_settled() {
            acc.poll();
            assert!(t.elapsed() < Duration::from_secs(30), "jamais finie");
            std::thread::sleep(Duration::from_millis(5));
        }
        // (Le temps que le relais joint d'avance ait tout dit.)
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!acc.logged_in());
        assert!(acc.error.is_none() && acc.busy.is_none());
        assert!(acc.sent.is_none());
        drop(acc);
        drop(h);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v446) File commune : le jeu entre en visiteur dans la partie d'un autre relais par la
    /// clé du compte, y joue, puis revient au relais du compte. Tant qu'il y est : pas de
    /// seconde connexion (elle porterait le mot de passe de la session), et rien de ce qui
    /// est pour le relais du compte (amis, classement, garant) ne part vers le relais visité.
    /// Une partie qui ne le prend pas : retour chez soi, la recherche est à relancer. Ce
    /// relais-là n'a reçu ni mot de passe ni coffre : le compte n'y existe pas.
    #[test]
    fn a_visit_plays_elsewhere_by_the_account_key_and_comes_back_home() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        minelib_relay::ONE_FPS_PER_MACHINE.store(false, std::sync::atomic::Ordering::Relaxed);
        let (root, home, mut acc) = auto_setup("visite", "Zoe", true);
        fn tick(acc: &mut Accounts, what: &str, f: &dyn Fn(&Accounts) -> bool) {
            let t = std::time::Instant::now();
            loop {
                acc.poll();
                if f(acc) {
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(30), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        tick(&mut acc, "connecté chez soi", &|a| a.logged_in() && a.identity.is_some() && a.relay_at.is_some());
        assert!(acc.garant_login().is_some(), "chez soi, la seconde connexion est permise");
        // Un autre relais, où un joueur attend une partie.
        let autre = minelib_relay::start(minelib_relay::Config {
            dir: root.join("autre"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "Autre".into(),
        })
        .unwrap();
        let attend = |c: &Client, what: &str, f: &dyn Fn(&Event) -> bool| -> Event {
            let t = std::time::Instant::now();
            loop {
                match c.poll() {
                    Some(e) if f(&e) => return e,
                    Some(Event::Error(m) | Event::Offline(m)) => panic!("{what} : {m}"),
                    _ => {}
                }
                assert!(t.elapsed() < Duration::from_secs(30), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let hote = Client::spawn(autre.addr.to_string(), Some(autre.public));
        hote.send(Cmd::Register {
            pseudo: "Hote".into(),
            password: "motdepasse".into(),
        });
        attend(&hote, "inscription de l'hôte", &|e| matches!(e, Event::LoggedIn { .. }));
        let sig = [5u8; 32];
        hote.send(Cmd::Search {
            map_sig: sig,
            map: "Entrepôt".into(),
            players: 10,
        });
        let Event::Hosted(room) = attend(&hote, "partie de l'hôte", &|e| matches!(e, Event::Hosted(_))) else {
            unreachable!()
        };
        let (addr, key) = (autre.addr.to_string(), autre.public);
        let chez = move || -> minelib_net::client::Resolver {
            let addr = addr.clone();
            Box::new(move || Ok((addr.clone(), Some(key))))
        };
        // 0. Un relais injoignable : retour chez soi, la recherche est à relancer.
        assert!(acc.visit_by(
            Box::new(|| Err(anyhow::anyhow!("relais injoignable"))),
            [9; 32],
            "Éteint",
            1,
            sig
        ));
        assert!(acc.visiting());
        tick(&mut acc, "revenu chez soi, le relais ne répondait pas", &|a| !a.visiting() && a.logged_in() && a.search_again);
        assert!(acc.take_search_again());
        // 1. Une partie qui n'attend pas : refusé, retour chez soi, la recherche est à relancer
        // (une fois).
        assert!(acc.visit_by(chez(), autre.public, "Autre", room + 1000, sig));
        assert!(acc.visiting() && acc.garant_login().is_none());
        tick(&mut acc, "revenu chez soi après le refus", &|a| !a.visiting() && a.logged_in() && a.search_again);
        assert!(acc.take_search_again() && !acc.take_search_again());
        assert!(acc.visit_failed.is_none(), "dit à notre relais dès le retour");
        assert!(!acc.game_events.iter().any(|e| matches!(e, Event::Joined { .. })));
        // 2. La partie qui attend : il y entre.
        assert!(acc.visit_by(chez(), autre.public, "Autre", room, sig));
        tick(&mut acc, "entré dans la partie", &|a| a.game_events.iter().any(|e| matches!(e, Event::Joined { .. })));
        assert!(acc.visiting() && acc.logged_in());
        assert!(acc.garant_login().is_none(), "pas de seconde connexion chez un relais visité");
        match attend(&hote, "l'hôte le voit arriver", &|e| matches!(e, Event::PeerJoined { .. })) {
            Event::PeerJoined { pseudo, .. } => assert_eq!(pseudo, "Zoe"),
            _ => unreachable!(),
        }
        // Ce qui est pour le relais du compte ne part pas (le relais visité le refuserait : une
        // erreur reviendrait). Un signalement, lui, part, et il est gardé sur ce PC.
        acc.game_events.clear();
        acc.room(Cmd::Friend {
            pseudo: "Hote".into(),
            add: true,
        });
        acc.room(Cmd::Leaderboard { friends: false });
        acc.room(Cmd::Maps);
        acc.room(Cmd::Report("Hote".into()));
        assert_eq!(acc.avoids, vec!["hote".to_string()]);
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!acc.game_events.iter().any(|e| matches!(e, Event::Error(_))), "{:?}", acc.error);
        assert!(acc.error.is_none());
        // 3. Il quitte la partie : retour au relais du compte, sans recherche à relancer.
        acc.room(Cmd::Leave);
        tick(&mut acc, "revenu chez soi", &|a| !a.visiting() && a.logged_in() && a.relay_at.is_some());
        assert!(!acc.search_again && acc.garant_login().is_some());
        attend(&hote, "l'hôte le voit partir", &|e| matches!(e, Event::PeerLeft(_)));
        // Son signalement est resté sur ce PC, et son relais l'a appris.
        assert_eq!(read_avoids(&acc.avoids_path("Zoe")), vec!["hote".to_string()]);
        // L'autre relais n'a jamais eu ce compte : s'y connecter avec le mot de passe échoue.
        let la_bas = Client::spawn(autre.addr.to_string(), Some(autre.public));
        la_bas.send(Cmd::Login {
            pseudo: "Zoe".into(),
            password: "motdepasse".into(),
            totp: None,
            backup: None,
            device: None,
        });
        let t = std::time::Instant::now();
        loop {
            match la_bas.poll() {
                Some(Event::Error(_)) => break,
                Some(Event::LoggedIn { .. }) => panic!("le relais visité a gardé un compte"),
                _ => {}
            }
            assert!(t.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        drop((acc, hote, la_bas));
        drop((home, autre));
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v478) Chaque relais a son jeton d'appareil de confiance sur ce PC : celui du relais du
    /// compte (`<pseudo>.appareil`) et celui du relais d'un autre PC (`<pseudo>.appareil-<clé>`)
    /// ne se remplacent pas, et le relais d'un autre PC n'a jamais celui du relais du compte.
    #[test]
    fn each_relay_keeps_its_own_trusted_device_token() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-jetons-{}", rand::random::<u32>()));
        let relay_dir = tmp.join("relay");
        let mut a = Accounts::new("127.0.0.1:1".into(), "", relay_dir.clone(), String::new());
        let (ami, autre) = ([3u8; 32], [4u8; 32]);
        a.keep_device_here("Foxy", &[1; 32]);
        assert_eq!(a.device("Foxy"), Some([1; 32]));
        assert_eq!(a.device_here("foxy"), Some([1; 32]));
        assert_eq!(device_for(&relay_dir, "Foxy", Some(&ami)), None, "jamais celui du compte");
        // Le relais de l'ami donne le sien (code juste) pendant que le jeu y passe.
        a.going = Some(Going {
            key: ami,
            name: "Relais de Fox".into(),
            code: JoinCode::Sent,
        });
        assert_eq!(a.device_here("Foxy"), None);
        a.keep_device_here("Foxy", &[2; 32]);
        assert_eq!(a.device_here("Foxy"), Some([2; 32]));
        assert_eq!(a.device("Foxy"), Some([1; 32]), "celui du relais du compte reste");
        a.going = None;
        a.away = Some(ami);
        assert_eq!(a.device_here("Foxy"), Some([2; 32]));
        a.away = Some(autre);
        assert_eq!(a.device_here("Foxy"), None);
        // À côté de celui du relais du compte, scellé comme lui (il ne s'ouvre que sur ce PC).
        let f = device_file_for(&relay_dir, "Foxy", &ami);
        assert_eq!(f.parent(), device_file(&relay_dir, "Foxy").parent());
        assert!(crypto::open(&a.session_key(), &std::fs::read(&f).unwrap()).is_ok());
        // De retour au relais du compte : son jeton à lui.
        a.back_home();
        assert!(a.going.is_none() && a.away.is_none());
        assert_eq!(a.device_here("Foxy"), Some([1; 32]));
        let _ = std::fs::remove_dir_all(tmp);
    }

    fn open_world(world: &str, key: [u8; 32], id: u64, asleep: bool) -> ServerEntry {
        ServerEntry {
            id,
            host: "Fox".into(),
            name: "Nouveau monde 18 (Fox)".into(),
            map: "monde".into(),
            players: 1,
            max_players: 0,
            region: "Relais de Fox".into(),
            relay_node: [0; 32],
            relay_key: key,
            relay_addr: String::new(),
            peak: 1,
            active: 0,
            opened: 0,
            asleep,
            keeper: String::new(),
            world: world.into(),
            creator: "Fox".into(),
        }
    }

    fn stored_wake(world: &str) -> StoredWake {
        StoredWake {
            home: [0; 32],
            world: world.into(),
            name: "Nouveau monde 18 (Fox)".into(),
            until: std::time::Instant::now() + Duration::from_secs(120),
            next: None,
            seen: (0, 0),
        }
    }

    /// (v478) Le réveil par le dépôt dit le monde ouvert sur le relais d'un autre PC (Viendax,
    /// 7 décembre : le PC de Fox venait d'être rallumé, la liste de Foxy le montrait encore
    /// endormi) : ce n'est plus une erreur montrée au joueur. Le jeu l'y cherche, et dès que la
    /// liste le montre ouvert sur un relais qui répond, il y passe pour l'y rejoindre. Pas
    /// trouvé à temps : le refus du relais est dit, comme avant.
    #[test]
    fn a_world_open_on_another_pc_is_looked_for_then_joined_there() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-cherche-{}", rand::random::<u32>()));
        let mut a = Accounts::new("127.0.0.1:1".into(), "", tmp.join("relay"), String::new());
        a.login_secret = Some(("Foxy".into(), "motdepasse".into()));
        let world = "fox/Nouveau monde 18";
        let refus = format!(
            "{OPEN_ELSEWHERE}, ou vient d'y être fermé et sa dernière version part au dépôt : \
             rejoins-le depuis la liste s'il y est (marqué « autre relais »), sinon réessaie dans \
             un moment."
        );
        a.stored_wake = Some(stored_wake(world));
        a.seek_open(refus.clone());
        assert!(a.seek.is_some() && a.stored_wake.is_some());
        assert_eq!(a.take_join_notes(), vec![JoinNote::Seeking]);
        // Un second refus (réveil redemandé) ne recommence rien.
        a.seek_open(refus.clone());
        assert!(a.take_join_notes().is_empty());
        // Pas encore dans la liste ; endormi, ou sur un relais qui ne répond pas : rien.
        a.seek_upkeep();
        a.servers = vec![
            open_world(world, [5; 32], 41, true),
            open_world(world, [6; 32], 43, false),
            open_world("fox/Autre", [5; 32], 44, false),
        ];
        a.far_off.insert([6; 32]);
        a.seek_upkeep();
        assert!(a.seek.is_some() && a.going.is_none());
        assert!(a.game_events.is_empty() && a.error.is_none(), "pas d'erreur montrée");
        // Ouvert sur le relais de son PC, qui répond : le jeu y passe.
        a.servers.push(open_world(world, [5; 32], 42, false));
        a.seek_upkeep();
        assert!(a.seek.is_none() && a.stored_wake.is_none());
        assert_eq!(a.going.as_ref().map(|g| g.key), Some([5; 32]));
        assert_eq!(a.join_after_login, Some(42));
        assert_eq!(a.take_join_notes(), vec![JoinNote::Found]);
        assert!(a.game_events.is_empty());
        // Jamais trouvé : le refus du relais, au bout du délai.
        let mut b = Accounts::new("127.0.0.1:1".into(), "", tmp.join("relay2"), String::new());
        b.stored_wake = Some(stored_wake(world));
        b.seek_open(refus.clone());
        if let Some(s) = &mut b.seek {
            s.until = std::time::Instant::now();
        }
        b.seek_upkeep();
        assert!(b.seek.is_none() && b.stored_wake.is_none());
        assert_eq!(b.error.as_deref(), Some(refus.as_str()));
        assert!(matches!(b.game_events.as_slice(), [Event::Error(m)] if *m == refus));
        // Renoncer (Échap) : plus rien n'est cherché.
        let mut c = Accounts::new("127.0.0.1:1".into(), "", tmp.join("relay3"), String::new());
        c.stored_wake = Some(stored_wake(world));
        c.seek_open(refus);
        c.cancel_world_join();
        assert!(c.seek.is_none() && c.stored_wake.is_none());
        // Le refus est bien pris avant l'erreur ordinaire, et le code faux aussi.
        let src = include_str!("account.rs");
        let poll = &src[src.find("    pub fn poll(&mut self) {").unwrap()..];
        let poll = &poll[..poll.find("\n    }\n").unwrap()];
        let ordinaire = poll.find("                Event::Error(m) => {").unwrap();
        for arm in [
            "Event::Error(m) if self.stored_wake.is_some() && m.starts_with(OPEN_ELSEWHERE) =>",
            "if self.going.as_ref().is_some_and(|g| g.code == JoinCode::Sent)",
            "Event::NeedTotp if self.going.is_some() =>",
        ] {
            assert!(poll.find(arm).is_some_and(|at| at < ordinaire), "{arm}");
        }
        assert!(poll.find("Event::NeedTotp if self.going.is_some() =>") < poll.find("                Event::NeedTotp => {"));
        drop((a, b, c));
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// (v478) Échap pendant le passage sur le relais d'un autre PC, avant d'y être connecté (son
    /// code de double authentification demandé) : retour au relais du compte. Avant, le jeu
    /// restait sur ce relais sans y être connecté (« Session expirée », liste vide). Déjà
    /// connecté là-bas, il y reste, comme avant.
    #[test]
    fn giving_up_before_being_let_in_elsewhere_goes_back_home() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-renonce-{}", rand::random::<u32>()));
        let mut a = Accounts::new("127.0.0.1:1".into(), "", tmp.join("relay"), String::new());
        let compte = || Account {
            pseudo: "Foxy".into(),
            fingerprint: String::new(),
            totp: true,
        };
        a.account = Some(compte());
        a.going = Some(Going {
            key: [5; 32],
            name: "Relais de Fox".into(),
            code: JoinCode::Ask { wrong: false },
        });
        a.join_after_login = Some(42);
        assert_eq!(a.join_code_asked(), Some(false));
        a.cancel_world_join();
        assert!(a.going.is_none() && a.join_after_login.is_none());
        assert!(a.account.is_none() && a.client.is_none(), "reconnexion au relais du compte");
        assert_eq!(a.join_code_asked(), None);
        assert!(!a.send_join_code(123_456), "plus rien n'est demandé");
        // (v481) Déjà connecté au relais de l'ami, le monde pas encore ouvert : de même, retour
        // au relais du compte (avant, il y restait).
        a.account = Some(compte());
        a.away = Some([5; 32]);
        a.room_at = Some(std::time::Instant::now());
        assert!(a.join_in_progress());
        a.cancel_world_join();
        assert!(a.account.is_none() && a.away.is_none() && a.going.is_none());
        // Chez soi, renoncer ne déconnecte rien.
        a.account = Some(compte());
        a.cancel_world_join();
        assert!(a.account.is_some());
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// (v481) Le relais du compte est retenu à sa connexion : y revenir par la liste (un de ses
    /// mondes, vu depuis le relais d'un ami) prend son jeton à lui, jamais celui d'un autre
    /// relais, et ne compte pas comme un autre relais une fois connecté.
    #[test]
    fn coming_back_to_the_account_relay_takes_its_own_token() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = std::env::temp_dir().join(format!("minelib-chez-soi-{}", rand::random::<u32>()));
        let relay_dir = tmp.join("relay");
        let mut a = Accounts::new("127.0.0.1:1".into(), "", relay_dir.clone(), String::new());
        let (chez_soi, ami) = ([7u8; 32], [8u8; 32]);
        keep_device_for(&relay_dir, "Foxy", None, &[1; 32]);
        keep_device_for(&relay_dir, "Foxy", Some(&ami), &[2; 32]);
        a.home_key = Some(chez_soi);
        assert_eq!(a.token_key(chez_soi), None);
        assert_eq!(a.token_key(ami), Some(ami));
        let passe = |key: [u8; 32]| Going {
            key,
            name: String::new(),
            code: JoinCode::No,
        };
        a.going = Some(passe(chez_soi));
        assert_eq!(a.device_here("Foxy"), Some([1; 32]), "le jeton du relais du compte");
        a.going = Some(passe(ami));
        assert_eq!(a.device_here("Foxy"), Some([2; 32]));
        a.going = None;
        a.away = Some(chez_soi);
        assert_eq!(a.away_key(), None);
        a.away = Some(ami);
        assert_eq!(a.away_key(), Some(ami));
        let _ = std::fs::remove_dir_all(tmp);
    }

    /// (v481) Au menu, une connexion qui n'a plus le compte (« Session expirée » : relais
    /// relancé, connexion restée sans compte…) ramène tout seul au relais du compte, qui le
    /// reconnecte ; les listes répondent de nouveau, sans erreur montrée (Viendax, 7 décembre :
    /// « que le problème n'apparaisse pas ailleurs plus tard »). Pas de boucle : une fois toutes
    /// les 20 s au plus ; en partie, rien ne change (l'erreur est dite, comme avant).
    #[test]
    fn a_connection_that_lost_the_account_at_the_menu_comes_back_home() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, home, mut acc) = auto_setup("session-perdue", "Remi", true);
        fn tick(acc: &mut Accounts, what: &str, f: &dyn Fn(&Accounts) -> bool) {
            let t = std::time::Instant::now();
            loop {
                acc.poll();
                if f(acc) {
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        tick(&mut acc, "connecté", &|a| a.logged_in() && a.relay_at.is_some());
        assert_eq!(acc.home_key, Some(home.public), "relais du compte retenu");
        let erreur = |a: &Accounts| a.game_events.iter().any(|e| matches!(e, Event::Error(_)));
        // La connexion n'a plus le compte (une connexion neuve, ouverte au relais mais où le
        // compte n'est pas connecté : le relais refuse, « Session expirée ») ; le jeu se croit
        // toujours connecté.
        acc.set_idle(true);
        acc.game_events.clear();
        let neuve = Client::spawn(home.addr.to_string(), Some(home.public));
        neuve.send(Cmd::Warm);
        neuve.send(Cmd::Servers(1));
        let t = std::time::Instant::now();
        let refus = loop {
            if let Some(Event::Error(m)) = neuve.poll() {
                break m;
            }
            assert!(t.elapsed() < Duration::from_secs(20), "le refus du relais");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(refus, "Session expirée : reconnecte-toi.");
        acc.client = Some(neuve);
        acc.refresh_servers(1);
        tick(&mut acc, "retour au relais du compte", &|a| a.healed_at.is_some());
        tick(&mut acc, "reconnecté", &|a| a.logged_in());
        assert!(!erreur(&acc) && acc.error.is_none(), "{:?}", acc.error);
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes", &|a| a.servers_rev != rev);
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!erreur(&acc) && acc.error.is_none(), "{:?}", acc.error);
        // Une seconde fois dans les 20 s, une connexion qui n'est plus ouverte (« pas
        // connecté ») : pas de nouveau retour (l'erreur est dite).
        acc.client = Some(Client::spawn(home.addr.to_string(), Some(home.public)));
        acc.refresh_servers(1);
        tick(&mut acc, "l'erreur dite", &|a| a.error.is_some());
        assert!(acc.logged_in(), "pas de boucle de reconnexions");
        // En partie (pas au menu) : comme avant.
        acc.healed_at = None;
        acc.error = None;
        acc.set_idle(false);
        acc.room(Cmd::Leaderboard { friends: false });
        tick(&mut acc, "l'erreur dite en partie", &|a| a.error.is_some());
        assert!(acc.logged_in() && acc.healed_at.is_none());
        // De retour au menu, plus tard : la connexion qui n'est plus ouverte ramène au relais
        // du compte, comme le refus du relais.
        acc.error = None;
        acc.game_events.clear();
        acc.set_idle(true);
        acc.refresh_servers(1);
        tick(&mut acc, "retour au relais du compte (connexion fermée)", &|a| {
            a.healed_at.is_some()
        });
        tick(&mut acc, "reconnecté (connexion fermée)", &|a| a.logged_in());
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes (connexion fermée)", &|a| a.servers_rev != rev);
        assert!(!erreur(&acc) && acc.error.is_none(), "{:?}", acc.error);
        drop(acc);
        drop(home);
        let _ = std::fs::remove_dir_all(root);
        // Les deux refus reconnus sont bien ceux du client : « Session expirée » du relais, et
        // la connexion pas (ou plus) ouverte. Et une connexion qui tombe au menu fait de même.
        assert_eq!(
            minelib_net::client::error_text(proto::ErrorCode::NotLoggedIn, ""),
            "Session expirée : reconnecte-toi."
        );
        let client = include_str!("../../net/src/client.rs");
        assert!(client.contains(&format!("anyhow!(\"{NOT_OPEN}\")")));
        let src = include_str!("account.rs");
        let poll = &src[src.find("    pub fn poll(&mut self) {").unwrap()..];
        let poll = &poll[..poll.find("\n    }\n").unwrap()];
        let perte = poll.find("                Event::Lost\n                    if self.account.is_some()").unwrap();
        let sinon = poll.find("                Event::Lost => {\n").unwrap();
        assert!(perte < sinon);
        assert!(poll[perte..sinon].contains("self.heal(\"connexion perdue\", false);"));
        assert!(poll[sinon..].starts_with(
            "                Event::Lost => {\n                    if self.account.is_some() {\n                        self.relogin_at_rest = true;"
        ));
    }

    /// (v481) Au menu, la connexion du compte tombe pour de vrai (relais relancé, réseau coupé
    /// un instant ; ici, un passe-plat entre le jeu et le relais qui coupe ses connexions) :
    /// la perte est dite comme avant, et le jeu revient tout seul au relais du compte, qui le
    /// reconnecte ; la liste des mondes répond de nouveau, sans relancer le jeu. En partie,
    /// rien ne change : la perte est dite, sans reconnexion (le jeu sort du monde).
    #[test]
    fn a_connection_lost_at_the_menu_comes_back_by_itself() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, home, premier) = auto_setup("perte-au-menu", "Remi", true);
        drop(premier);
        type Ouvertes = std::sync::Arc<std::sync::Mutex<Vec<std::net::TcpStream>>>;
        let ouvertes: Ouvertes = Default::default();
        let porte = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let passe_plat = porte.local_addr().unwrap();
        {
            let ouvertes = ouvertes.clone();
            let relais = home.addr;
            std::thread::spawn(move || {
                for jeu in porte.incoming() {
                    let (Ok(jeu), Ok(rel)) = (jeu, std::net::TcpStream::connect(relais)) else {
                        continue;
                    };
                    {
                        let mut o = ouvertes.lock().unwrap();
                        o.push(jeu.try_clone().unwrap());
                        o.push(rel.try_clone().unwrap());
                    }
                    let aller = (jeu.try_clone().unwrap(), rel.try_clone().unwrap());
                    for (mut de, mut vers) in [aller, (rel, jeu)] {
                        std::thread::spawn(move || {
                            let _ = std::io::copy(&mut de, &mut vers);
                            let _ = vers.shutdown(std::net::Shutdown::Both);
                        });
                    }
                }
            });
        }
        let couper = || {
            for s in ouvertes.lock().unwrap().drain(..) {
                let _ = s.shutdown(std::net::Shutdown::Both);
            }
        };
        let mut acc = Accounts::new(
            passe_plat.to_string(),
            &crypto::hex(&home.public),
            root.join("joueur").join("relais"),
            String::new(),
        );
        acc.auto_tried = true;
        fn tick(acc: &mut Accounts, what: &str, f: &dyn Fn(&Accounts) -> bool) {
            let t = std::time::Instant::now();
            loop {
                acc.poll();
                if f(acc) {
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let dites = |a: &Accounts| -> Vec<String> {
            a.game_events
                .iter()
                .filter_map(|e| match e {
                    Event::Error(m) => Some(m.clone()),
                    _ => None,
                })
                .collect()
        };
        // (Les demandes parties juste avant répondues : une coupure en pleine demande fait dire
        // aussi son erreur, comme avant.)
        fn settle(acc: &mut Accounts) {
            for _ in 0..60 {
                acc.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        tick(&mut acc, "connecté", &|a| a.logged_in());
        settle(&mut acc);
        // Au menu : la connexion tombe.
        acc.set_idle(true);
        acc.game_events.clear();
        couper();
        tick(&mut acc, "retour au relais du compte", &|a| a.healed_at.is_some());
        tick(&mut acc, "reconnecté", &|a| a.logged_in());
        assert_eq!(dites(&acc), ["Connexion au relais perdue."], "la perte est dite, rien d'autre");
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes", &|a| a.servers_rev != rev);
        assert_eq!(dites(&acc), ["Connexion au relais perdue."]);
        // En partie : comme avant.
        settle(&mut acc);
        acc.healed_at = None;
        acc.set_idle(false);
        acc.game_events.clear();
        couper();
        tick(&mut acc, "la perte dite en partie", &|a| !a.logged_in());
        settle(&mut acc);
        assert!(acc.healed_at.is_none() && !acc.logged_in());
        let d = dites(&acc);
        assert_eq!(d.last().map(String::as_str), Some("Connexion au relais perdue."), "{d:?}");
        assert!(!d.iter().any(|m| m.contains("n'avait plus ton compte")), "{d:?}");
        // De retour au menu : il se reconnecte (pas pendant l'écran de chargement d'un monde).
        assert!(acc.relogin_at_rest);
        acc.set_idle(true);
        acc.set_loading(true);
        let t = std::time::Instant::now();
        while t.elapsed() < REST_HOME + Duration::from_millis(500) {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!acc.logged_in() && acc.relogin_at_rest, "pas pendant le chargement");
        acc.set_loading(false);
        acc.game_events.clear();
        let t = std::time::Instant::now();
        tick(&mut acc, "reconnecté au menu", &|a| a.logged_in());
        assert!(t.elapsed() >= REST_HOME, "au bout de {:?}", t.elapsed());
        assert!(!acc.relogin_at_rest && acc.healed_at.is_some());
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes, de retour au menu", &|a| a.servers_rev != rev);
        assert_eq!(dites(&acc), Vec::<String>::new());
        drop(acc);
        drop(home);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v481) Au menu, sans rien en cours, le compte resté sur le relais d'un autre PC (un
    /// monde d'ami quitté, une entrée ratée après y être passé) revient sur le sien au bout de
    /// quelques secondes, et s'y reconnecte : sa liste y montre tous ses mondes. Pas pendant le
    /// chargement d'un monde, une entrée demandée ou une invitation acceptée, ni dans un lobby.
    #[test]
    fn the_account_comes_back_to_its_relay_at_rest() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, home, mut acc) = auto_setup("au-repos", "Remi", true);
        fn tick(acc: &mut Accounts, what: &str, f: &dyn Fn(&Accounts) -> bool) {
            let t = std::time::Instant::now();
            loop {
                acc.poll();
                if f(acc) {
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        fn attendre(acc: &mut Accounts) {
            let t = std::time::Instant::now();
            while t.elapsed() < REST_HOME + Duration::from_millis(500) {
                acc.poll();
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        tick(&mut acc, "connecté", &|a| a.logged_in());
        assert_eq!(acc.home_key, Some(home.public));
        // Chez lui, au menu : rien ne bouge.
        acc.set_idle(true);
        attendre(&mut acc);
        assert!(acc.logged_in() && acc.away.is_none() && acc.healed_at.is_none());
        // (Comme s'il était resté sur le relais d'un ami après y avoir joué.)
        let ami = [9u8; 32];
        acc.away = Some(ami);
        // En partie, pendant le chargement d'un monde, une entrée demandée, une invitation
        // acceptée, un lobby : il reste.
        acc.set_idle(false);
        attendre(&mut acc);
        assert_eq!(acc.away, Some(ami), "en partie");
        acc.set_idle(true);
        acc.set_loading(true);
        attendre(&mut acc);
        assert_eq!(acc.away, Some(ami), "pendant le chargement");
        acc.set_loading(false);
        acc.room(Cmd::Join(1));
        attendre(&mut acc);
        assert_eq!(acc.away, Some(ami), "une entrée demandée");
        acc.room_at = None;
        acc.room(Cmd::InviteReply {
            from: "Ami".into(),
            reply: proto::INVITE_ACCEPT,
        });
        attendre(&mut acc);
        assert_eq!(acc.away, Some(ami), "une invitation acceptée");
        acc.room_at = None;
        acc.party.0 = 7;
        attendre(&mut acc);
        assert_eq!(acc.away, Some(ami), "dans un lobby");
        acc.party.0 = 0;
        // Au menu sans rien en cours : il revient sur son relais, et s'y reconnecte.
        acc.error = None;
        acc.game_events.clear();
        let t = std::time::Instant::now();
        tick(&mut acc, "retour au relais du compte", &|a| a.away.is_none());
        assert!(t.elapsed() >= REST_HOME, "au bout de {:?}", t.elapsed());
        tick(&mut acc, "reconnecté", &|a| a.logged_in());
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes", &|a| a.servers_rev != rev);
        attendre(&mut acc);
        assert!(acc.logged_in() && acc.away.is_none(), "une seule fois");
        assert!(
            acc.error.is_none() && !acc.game_events.iter().any(|e| matches!(e, Event::Error(_))),
            "{:?}",
            acc.error
        );
        drop(acc);
        drop(home);
        let _ = std::fs::remove_dir_all(root);
    }

    /// (v478) Rejoindre le monde d'un ami ouvert sur son PC, avec la double authentification
    /// (Viendax, 7 décembre : Foxy attendait devant le chargement, puis Échap le laissait sur
    /// le relais de Fox sans y être connecté). Le relais de l'ami demande le code : l'écran de
    /// chargement le demande (rien sur la page Compte, rien d'autre ne part) ; Échap ramène au
    /// relais du compte, connecté, la liste répond ; un code faux est redemandé ; le bon fait
    /// entrer dans le monde. Chaque relais garde son jeton d'appareil de confiance : de retour
    /// chez lui, le compte entre sans code, et chez l'ami aussi la fois suivante.
    #[test]
    fn joining_a_friends_world_asks_its_relay_code_once_on_the_loading_screen() {
        let _seul = DOSSIER.lock().unwrap_or_else(|e| e.into_inner());
        let (root, home, mut acc) = auto_setup("ami-2fa", "Foxy", true);
        let pw = || "motdepasse".to_string();
        fn tick(acc: &mut Accounts, what: &str, f: &dyn Fn(&Accounts) -> bool) {
            let t = std::time::Instant::now();
            loop {
                acc.poll();
                if f(acc) {
                    return;
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let attend = |c: &Client, what: &str, f: &dyn Fn(&Event) -> bool| -> Event {
            let t = std::time::Instant::now();
            loop {
                match c.poll() {
                    Some(e) if f(&e) => return e,
                    Some(Event::Error(m) | Event::Offline(m)) => panic!("{what} : {m}"),
                    _ => {}
                }
                assert!(t.elapsed() < Duration::from_secs(40), "{what} : délai dépassé");
                std::thread::sleep(Duration::from_millis(2));
            }
        };
        let login = |c: &Client, totp: Option<u32>, backup: Option<Vec<u8>>| {
            c.send(Cmd::Login {
                pseudo: "Foxy".into(),
                password: pw(),
                totp,
                backup,
                device: None,
            });
        };
        let activate = |c: &Client, what: &str| -> (Vec<u8>, u64) {
            c.send(Cmd::TotpBegin);
            let Event::TotpSecret { secret, .. } =
                attend(c, what, &|e| matches!(e, Event::TotpSecret { .. }))
            else {
                unreachable!()
            };
            let now = totp::now_step();
            c.send(Cmd::TotpConfirm(totp::code(&secret, now)));
            attend(c, what, &|e| matches!(e, Event::TotpOn));
            (secret, now)
        };
        // Le compte a la double authentification sur son relais, et ce PC y est de confiance.
        let c = Client::spawn(home.addr.to_string(), Some(home.public));
        login(&c, None, None);
        attend(&c, "connexion", &|e| matches!(e, Event::LoggedIn { .. }));
        let (secret_h, nh) = activate(&c, "double authentification chez soi");
        let c2 = Client::spawn(home.addr.to_string(), Some(home.public));
        login(&c2, Some(totp::code(&secret_h, nh + 1)), None);
        let Event::DeviceTrusted { token: token_h, .. } =
            attend(&c2, "appareil de confiance", &|e| matches!(e, Event::DeviceTrusted { .. }))
        else {
            unreachable!()
        };
        attend(&c2, "connecté avec le code", &|e| matches!(e, Event::LoggedIn { .. }));
        drop((c, c2));
        keep_device_for(&acc.relay_dir, "Foxy", None, &token_h);
        acc.read_auto_with(|dir| AutoLogin::read(&dir));
        tick(&mut acc, "connecté chez soi", &|a| a.logged_in() || a.need_totp);
        assert!(acc.logged_in() && !acc.need_totp, "ce PC est de confiance chez lui");
        // Le PC de l'ami : son relais, son monde ouvert, et le compte de Foxy recopié là-bas
        // avec la double authentification.
        let ami = minelib_relay::start(minelib_relay::Config {
            dir: root.join("ami"),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "Relais de Fox".into(),
        })
        .unwrap();
        let fox = Client::spawn(ami.addr.to_string(), Some(ami.public));
        fox.send(Cmd::Register {
            pseudo: "Fox".into(),
            password: pw(),
        });
        attend(&fox, "inscription de Fox", &|e| matches!(e, Event::LoggedIn { .. }));
        fox.send(Cmd::Host {
            kind: 1,
            name: "Nouveau monde 18 (Fox)".into(),
            map: "monde".into(),
            map_sig: [8; 32],
            max_players: 0,
            seed: 0,
            terrain: 0,
        });
        let Event::Hosted(room) = attend(&fox, "monde de Fox", &|e| matches!(e, Event::Hosted(_)))
        else {
            unreachable!()
        };
        let coffre = std::fs::read(acc.backup_path("Foxy")).unwrap();
        let cf = Client::spawn(ami.addr.to_string(), Some(ami.public));
        login(&cf, None, Some(coffre));
        attend(&cf, "compte recopié chez l'ami", &|e| matches!(e, Event::LoggedIn { .. }));
        let (secret_f, nf) = activate(&cf, "double authentification chez l'ami");
        drop(cf);
        let mut entree = open_world("fox/Nouveau monde 18", ami.public, room, false);
        entree.relay_addr = ami.addr.to_string();
        let (addr, key) = (ami.addr.to_string(), ami.public);
        let rejoindre = |acc: &mut Accounts| {
            let addr = addr.clone();
            assert!(acc.go_elsewhere_by(&entree, Box::new(move || Ok((addr.clone(), Some(key))))));
            acc.join_after_login = Some(entree.id);
        };
        let entre = |a: &Accounts| a.game_events.iter().any(|e| matches!(e, Event::Joined { .. }));
        let erreur = |a: &Accounts| a.game_events.iter().any(|e| matches!(e, Event::Error(_)));
        // 1. Son relais demande le code : sur l'écran de chargement. Échap : retour chez soi.
        acc.game_events.clear();
        rejoindre(&mut acc);
        tick(&mut acc, "code demandé par le relais de l'ami", &|a| a.join_code_asked().is_some());
        assert_eq!(acc.join_code_asked(), Some(false));
        assert!(!acc.need_totp, "rien sur la page Compte");
        assert_eq!(acc.take_join_notes(), vec![JoinNote::CodeAsked { wrong: false }]);
        assert!(!erreur(&acc) && acc.busy.is_none());
        acc.cancel_world_join();
        assert!(acc.going.is_none() && !acc.logged_in());
        tick(&mut acc, "de retour chez soi", &|a| a.logged_in() || a.need_totp);
        assert!(acc.logged_in() && !acc.need_totp);
        assert_eq!(acc.relay_at.as_ref().map(|r| r.1), Some(home.public));
        let rev = acc.servers_rev;
        acc.refresh_servers(1);
        tick(&mut acc, "la liste des mondes", &|a| a.servers_rev != rev);
        for _ in 0..100 {
            acc.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!erreur(&acc) && acc.error.is_none(), "{:?}", acc.error);
        // 2. Un code faux est redemandé sur place ; le bon fait entrer dans le monde.
        rejoindre(&mut acc);
        tick(&mut acc, "code demandé de nouveau", &|a| a.join_code_asked().is_some());
        assert!(acc.send_join_code(totp::code(&secret_f, nf)), "déjà servi : refusé");
        assert_eq!(acc.join_code_asked(), None, "en vérification");
        tick(&mut acc, "code redemandé", &|a| a.join_code_asked() == Some(true));
        assert!(!erreur(&acc), "pas d'erreur montrée");
        assert!(acc.send_join_code(totp::code(&secret_f, nf + 1)));
        tick(&mut acc, "entré dans le monde de l'ami", &|a| entre(a) || erreur(a));
        assert!(entre(&acc) && !erreur(&acc), "{:?}", acc.error);
        assert_eq!(acc.away, Some(ami.public));
        assert_eq!(
            acc.take_join_notes(),
            vec![
                JoinNote::CodeAsked { wrong: false },
                JoinNote::CodeSent,
                JoinNote::CodeAsked { wrong: true },
                JoinNote::CodeSent,
                JoinNote::CodeOk,
            ]
        );
        let token_f = device_for(&acc.relay_dir, "Foxy", Some(&ami.public)).expect("jeton de l'ami");
        assert_ne!(token_f, token_h);
        assert_eq!(acc.device("Foxy"), Some(token_h), "celui du relais du compte reste");
        // 3. De retour chez soi : pas de code.
        acc.back_home();
        tick(&mut acc, "de retour chez soi", &|a| a.logged_in() || a.need_totp);
        assert!(acc.logged_in() && !acc.need_totp, "le code n'est pas redemandé chez soi");
        // 4. Chez l'ami de nouveau : pas de code non plus.
        acc.game_events.clear();
        rejoindre(&mut acc);
        tick(&mut acc, "entré directement", &|a| entre(a) || erreur(a) || a.join_code_asked().is_some());
        assert!(entre(&acc), "code : {:?}, erreur : {:?}", acc.join_code_asked(), acc.error);
        assert!(acc.take_join_notes().is_empty());
        drop((acc, fox));
        drop((home, ami));
        let _ = std::fs::remove_dir_all(root);
    }
}

#[cfg(test)]
mod owner_key_tests {
    use super::*;

    /// (v464) La clé publique du propriétaire de ce PC, écrite à côté du jeu sans rien lui
    /// demander : ce qu'en dit le fichier (pas secrète, inscrite ou non), réécrit seulement
    /// quand ça change. Le compte du propriétaire la fait venir, sur le relais de son PC.
    #[test]
    fn the_owner_public_key_is_written_beside_the_game() {
        let dir = std::env::temp_dir().join(format!("minelib-cle-proprio-{}", rand::random::<u32>()));
        std::fs::create_dir_all(&dir).unwrap();
        let pk = [0xab; 32];
        write_owner_public(&dir, &pk);
        let path = dir.join(OWNER_PUBLIC_FILE);
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains(&"ab".repeat(32)) && text.contains("pas secrète") && text.contains("Pas encore inscrite"), "{text}");
        assert_eq!(text.lines().filter(|l| !l.starts_with('#')).count(), 1, "une seule ligne de clé");
        // Déjà là telle quelle : pas réécrite.
        let before = std::fs::metadata(&path).unwrap().modified().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_owner_public(&dir, &pk);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), before);
        let _ = std::fs::remove_dir_all(&dir);
        let src = include_str!("account.rs");
        let tend = &src[src.find("    fn tend_owner(&mut self) {").unwrap()..];
        let tend = &tend[..tend.find("\n    }\n").unwrap()];
        assert!(tend.contains("proto::CERTIFIER") && tend.contains("self.on_own_relay()"));
        assert!(tend.contains("owner_create()") && tend.contains("Cmd::OwnerAdopt { key }"));
        let maps = &src[src.find("Event::Maps(list) => {").unwrap()..];
        assert!(maps[..maps.find("\n                }\n").unwrap()].contains("self.tend_owner();"));
    }
}
