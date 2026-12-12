//! Jouer en ligne sans serveur à soi et sans ouvrir de port.
//!
//! - **Connexions** : [iroh](https://iroh.computer) (MIT / Apache-2.0) relie deux jeux par
//!   leur identifiant (une clé publique), en perçant les box (QUIC) ; quand c'est
//!   impossible, le trafic passe par les relais publics gratuits de l'équipe d'iroh. Le
//!   relais Minelib d'un joueur devient ainsi joignable de partout : le jeu ouvre un
//!   tunnel (port local → nœud distant) et le protocole Minelib, chiffré de bout en bout
//!   par Noise, passe dedans tel quel.
//! - **Rendez-vous** : le DHT de BitTorrent (« Mainline », des millions de nœuds,
//!   bibliothèque `mainline`, MIT) garde sous une clé connue de tous la liste des relais
//!   Minelib en ligne (identifiant iroh, clé Noise). Un jeu sans relais configuré y prend
//!   le plus ancien encore en ligne ; s'il n'y en a aucun, il devient lui-même le relais et
//!   s'y inscrit. Un relais allumé en permanence (`minelib-relay`) devient donc
//!   naturellement le relais de tout le monde.

use std::net::SocketAddr;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub mod cartes;
mod debit;
pub mod passeur;
pub mod portmap;
pub mod rendezvous;
pub mod turn;
pub mod voie;
pub mod voix;

use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Protocole annoncé dans les connexions iroh.
pub const ALPN: &[u8] = b"minelib/relais/1";
/// (v508) Le « dépôt » : une machine que n'importe qui installe pour garder des objets scellés
/// du jeu (`minelib_relay::depot_serveur`), joignable seulement ainsi, par les serveurs relais
/// d'iroh : ni son adresse IP ni celle de qui s'y connecte n'est visible de l'autre bout.
pub const DEPOT_ALPN: &[u8] = b"minelib/depot/1";
/// Sel de la valeur du DHT (version du format).
const SALT: &[u8] = b"minelib/relais/v1";
/// Un relais qui ne s'est pas réinscrit depuis ce temps est oublié.
const STALE_S: u64 = 30 * 60;
/// Réinscription toutes les…
const REFRESH: Duration = Duration::from_secs(10 * 60);
/// Relais gardés dans la liste (la valeur du DHT fait au plus 1000 octets).
const MAX_ADS: usize = 6;

/// Un relais Minelib en ligne.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Ad {
    /// Identifiant iroh du nœud (clé publique).
    pub node: [u8; 32],
    /// Clé du canal chiffré du relais (à retenir).
    pub noise: [u8; 32],
    pub name: String,
    /// En ligne depuis (s, époque Unix) : le plus ancien est choisi.
    pub since: u64,
    /// Dernière inscription.
    pub seen: u64,
}

pub fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Clé de la liste dans le DHT : connue de tous (n'importe quel relais peut s'y inscrire ;
/// un jeu vérifie chaque relais en s'y connectant, avec sa clé Noise).
fn shared_key() -> mainline::SigningKey {
    let seed: [u8; 32] = Sha256::digest(b"minelib/rendez-vous/v1").into();
    mainline::SigningKey::from_bytes(&seed)
}

/// Relais en ligne, du plus ancien au plus récent.
pub fn decode_ads(bytes: &[u8]) -> Vec<Ad> {
    let mut v: Vec<Ad> = postcard::from_bytes(bytes).unwrap_or_default();
    let t = now();
    v.retain(|a| a.seen + STALE_S > t);
    v.sort_by_key(|a| a.since);
    v
}

/// (v326) Liste mise à jour avec ce relais : les plus anciens d'abord, `MAX_ADS` au plus.
pub fn updated(mut list: Vec<Ad>, me: Ad) -> Vec<Ad> {
    list.retain(|a| a.node != me.node);
    list.push(me);
    list.sort_by_key(|a| a.since);
    list.truncate(MAX_ADS);
    list
}

/// Liste mise à jour avec ce relais.
pub fn upsert(mut list: Vec<Ad>, me: Ad) -> Vec<u8> {
    list.retain(|a| a.node != me.node);
    list.push(me);
    list.sort_by_key(|a| a.since);
    // Les plus anciens d'abord ; on retire les plus récents en trop.
    while list.len() > MAX_ADS {
        list.pop();
    }
    loop {
        let bytes = postcard::to_allocvec(&list).unwrap_or_default();
        if bytes.len() <= 1000 || list.len() <= 1 {
            return bytes;
        }
        list.pop();
    }
}

/// (v279) Relais officiels : la liste compilée dans le jeu (`relais_officiels.txt`, à la
/// racine du dépôt). La liste du DHT est ouverte à tous (sa clé se déduit d'un texte
/// public : n'importe qui peut la réécrire, la remplir de faux relais ou la bloquer avec
/// un numéro de version énorme) ; celle-ci ne change qu'avec une version publiée du jeu.
pub fn official() -> Vec<Ad> {
    parse_relays(include_str!("../../../relais_officiels.txt"))
}

/// Relais écrits un par ligne : nœud iroh et clé du canal chiffré en hexadécimal, puis le
/// nom (voir `relais_officiels.txt` ; même format pour les relais retenus par le jeu).
pub fn parse_relays(text: &str) -> Vec<Ad> {
    fn key(hex: &str) -> Option<[u8; 32]> {
        if hex.len() != 64 || !hex.is_ascii() {
            return None;
        }
        let mut out = [0u8; 32];
        for (i, b) in out.iter_mut().enumerate() {
            *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        }
        Some(out)
    }
    text.lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(|l| {
            let mut parts = l.splitn(3, char::is_whitespace);
            let node = key(parts.next()?)?;
            let noise = key(parts.next()?)?;
            let name: String = parts.next().unwrap_or("").trim().chars().take(40).collect();
            Some(Ad {
                node,
                noise,
                name,
                since: 0,
                seen: now(),
            })
        })
        .collect()
}

/// Ces relais écrits au format de `parse_relays`.
pub fn format_relays(list: &[Ad]) -> String {
    let hex = |k: &[u8; 32]| k.iter().map(|b| format!("{b:02x}")).collect::<String>();
    list.iter()
        .map(|a| format!("{} {} {}\n", hex(&a.node), hex(&a.noise), a.name.replace('\n', " ")))
        .collect()
}

/// (v345) Invitation de passeurs : le secret donné par le relais (16 octets en
/// hexadécimal), puis la ligne de ce relais (format de `parse_relays`). C'est ce que
/// l'hébergeur d'un passeur sans joueur met dans sa commande d'installation
/// (`minelib-relay --passeur --invitation "…"`).
pub fn invitation(secret: &[u8; 16], relay: &Ad) -> String {
    let hex: String = secret.iter().map(|b| format!("{b:02x}")).collect();
    format!(
        "{hex} {}",
        format_relays(std::slice::from_ref(relay)).trim_end()
    )
}

/// (v345) Le secret et le relais d'une invitation de passeurs (`invitation`).
pub fn parse_invitation(text: &str) -> Option<([u8; 16], Ad)> {
    let (hex, rest) = text.trim().split_once(char::is_whitespace)?;
    if hex.len() != 32 || !hex.is_ascii() {
        return None;
    }
    let mut secret = [0u8; 16];
    for (i, b) in secret.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    let ad = parse_relays(rest).into_iter().next()?;
    Some((secret, ad))
}

/// Client du DHT, créé une fois et gardé (le rejoindre prend une à deux secondes).
fn dht() -> Result<mainline::Dht> {
    static DHT: std::sync::Mutex<Option<mainline::Dht>> = std::sync::Mutex::new(None);
    let mut g = DHT.lock().unwrap();
    if g.is_none() {
        // Pas de réseau au lancement : on réessaiera à la prochaine demande.
        *g = Some(mainline::Dht::client().map_err(|e| anyhow!("DHT : {e}"))?);
    }
    Ok(g.clone().expect("DHT"))
}

/// (v327) Nos serveurs relais d'iroh (`relais_iroh.txt`, compilé dans le jeu ; la variable
/// `MINELIB_RELAIS_IROH`, des adresses séparées par des virgules, les remplace) : le chemin
/// de secours des connexions, à la place de ceux de l'équipe d'iroh, limités en débit.
pub fn own_relay_urls() -> Vec<String> {
    match std::env::var("MINELIB_RELAIS_IROH") {
        Ok(v) => parse_relay_urls(&v.replace(',', "\n")),
        Err(_) => parse_relay_urls(include_str!("../../../relais_iroh.txt")),
    }
}

/// Une adresse `http(s)://…` par ligne ; lignes vides et « # » ignorées.
pub fn parse_relay_urls(text: &str) -> Vec<String> {
    text.lines()
        .map(str::trim)
        .filter(|l| l.starts_with("https://") || l.starts_with("http://"))
        .map(|l| l.trim_end_matches('/').to_string())
        .collect()
}

/// Ceux de `urls` qui répondent maintenant (`/ping`, `wait` au plus, tous en même temps).
pub fn reachable_relays(urls: &[String], wait: Duration) -> Vec<String> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_global(Some(wait))
        .build()
        .into();
    let checks: Vec<_> = urls
        .iter()
        .map(|u| {
            let (agent, u) = (agent.clone(), u.clone());
            std::thread::spawn(move || {
                let ok = agent
                    .get(&format!("{u}/ping"))
                    .call()
                    .is_ok_and(|r| r.status().is_success());
                (u, ok)
            })
        })
        .collect();
    checks
        .into_iter()
        .filter_map(|c| c.join().ok())
        .filter(|(_, ok)| *ok)
        .map(|(u, _)| u)
        .collect()
}

/// (v327) Nos serveurs relais qui répondent, vérifiés au plus toutes les 10 minutes (chaque
/// nœud du jeu ne les réinterroge pas).
fn own_relays_up() -> Vec<iroh::RelayUrl> {
    static UP: std::sync::Mutex<Option<(std::time::Instant, Vec<iroh::RelayUrl>)>> =
        std::sync::Mutex::new(None);
    let mut g = UP.lock().unwrap();
    if let Some((t, v)) = g.as_ref() {
        if t.elapsed() < Duration::from_secs(600) {
            return v.clone();
        }
    }
    let urls = own_relay_urls();
    let up: Vec<iroh::RelayUrl> = if urls.is_empty() {
        Vec::new()
    } else {
        reachable_relays(&urls, Duration::from_secs(2))
            .into_iter()
            .filter_map(|u| u.parse().ok())
            .collect()
    };
    if !urls.is_empty() {
        log::info!(
            "serveurs relais d'iroh à nous : {} sur {} répondent{}",
            up.len(),
            urls.len(),
            if up.is_empty() { " (ceux de l'équipe d'iroh à la place)" } else { "" }
        );
    }
    *g = Some((std::time::Instant::now(), up.clone()));
    up
}

/// (v327) Le dernier nœud créé passe-t-il par nos serveurs relais (rapides, sans limite d'un
/// tiers) plutôt que par ceux de l'équipe d'iroh ?
static OWN_IN_USE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v465) « Moins d'accusés de réception dans les tunnels » (Viendax, 6 décembre : « ça oui
/// fais-le »). Ils pesaient 13 % de ce que l'hôte d'une partie envoie à un invité par les
/// serveurs relais d'iroh (2,4 Ko/s sur 18,7 à 128 mises à jour par seconde) : un paquet à
/// part toutes les deux entrées de l'invité. QUIC (`noq`, sous iroh) n'accuse réception que
/// quand il le doit (seuil de paquets reçus, délai écoulé, désordre), dans un paquet à lui le
/// plus souvent. Chaque bout d'une connexion demande maintenant à l'autre (l'extension de QUIC
/// sur la fréquence des accusés, que comprennent tous les jeux depuis iroh 1.4) de n'accuser
/// réception qu'après `ACK_AFTER` paquets reçus de plus, ou au bout de `ACK_DELAY` (QUIC le
/// ramène à l'aller-retour du chemin s'il est plus court, 25 ms au moins) : par les serveurs
/// d'iroh (60 ms d'aller-retour), un accusé pour trois ou quatre entrées. Un paquet reçu dans le
/// désordre (un autre est perdu) est accusé sans attendre, comme avant : une perte se voit
/// aussi vite.
/// (v485) Un accusé par aller-retour au plus (QUIC ne laisse pas attendre plus) : 24 paquets
/// ou 250 ms, ramenés à l'aller-retour. Les invités envoient leurs entrées 128 fois par
/// seconde par la voie iroh : à 8 paquets, un accusé de l'hôte toutes les 62 ms à chacun, plus
/// qu'il n'en faut par des serveurs relais à 80 ms d'aller-retour ; chacun coûte 67 octets de
/// ce que ces serveurs laissent à l'hôte.
const ACK_AFTER: u32 = 24;
const ACK_DELAY: Duration = Duration::from_millis(250);

/// (Essais) Les accusés de réception de la v465 (8 paquets, 50 ms) : la mesure « avant »
/// (`MINELIB_ESSAI_ACCUSES=v465`), pour les nœuds lancés ensuite.
#[doc(hidden)]
pub static ACKS_V465: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (Essais) Les accusés de réception comme avant la v465 (la mesure « avant » :
/// `MINELIB_ESSAI_ACCUSES=avant`), pour les nœuds lancés ensuite.
#[doc(hidden)]
pub static ACKS_AS_BEFORE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v465) Le réglage de QUIC des nœuds du jeu : celui d'iroh, avec moins d'accusés de
/// réception (`ACK_AFTER`).
/// (v504) « Mettre les accusés de réception de l'hôte dans ses mises à jour » (Viendax, 12
/// décembre 2026, point 11) : un accusé de réception que QUIC enverrait à la fin de son délai
/// (`ACK_DELAY` ramené à l'aller-retour) devient dû un peu plus tôt et attend jusqu'à cette même
/// fin un paquet qui part de toute façon (une mise à jour), pour partir dedans au lieu de
/// partir seul dans un paquet à lui (`vendor/noq-proto/MINELIB.md`). Jamais plus tard qu'avant.
/// « Un peu plus tôt » : au moins ce temps (16 ms : une mise à jour à 64 par seconde), un
/// quart de plus que l'écart habituel entre deux paquets de la connexion (à 32 mises à jour
/// par seconde : 39 ms). Ce que QUIC envoie tout de suite (le nombre de paquets atteint : un
/// téléchargement ; une perte possible ; une demande) part toujours tout de suite. Pour tout
/// le programme.
pub(crate) const ACK_HOLD: Duration = Duration::from_millis(16);
/// (v504, essais) Les accusés de réception partent seuls, comme avant la v504.
#[doc(hidden)]
pub static ACK_HOLD_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v504) Règle `ACK_HOLD` pour tout le programme (`ACK_HOLD_OFF` : pas de retenue).
fn set_ack_hold() {
    let off = ACK_HOLD_OFF.load(std::sync::atomic::Ordering::Relaxed);
    noq_proto::set_ack_hold(if off { Duration::ZERO } else { ACK_HOLD });
}

/// (v504, essais) Sans retenue des accusés de réception (`off`), ou avec : tout de suite, pour
/// toutes les connexions du programme.
#[doc(hidden)]
pub fn ack_hold_off(off: bool) {
    ACK_HOLD_OFF.store(off, std::sync::atomic::Ordering::Relaxed);
    set_ack_hold();
}

fn transport() -> iroh::endpoint::QuicTransportConfig {
    set_ack_hold();
    let b = iroh::endpoint::QuicTransportConfig::builder();
    if ACKS_AS_BEFORE.load(std::sync::atomic::Ordering::Relaxed) {
        return b.build();
    }
    let mut ack = iroh::endpoint::AckFrequencyConfig::default();
    let (after, delay) = if ACKS_V465.load(std::sync::atomic::Ordering::Relaxed) {
        (8, Duration::from_millis(50))
    } else {
        (ACK_AFTER, ACK_DELAY)
    };
    ack.ack_eliciting_threshold(iroh::endpoint::VarInt::from_u32(after))
        .max_ack_delay(Some(delay));
    b.ack_frequency_config(Some(ack)).build()
}

pub fn own_relays_in_use() -> bool {
    OWN_IN_USE.load(std::sync::atomic::Ordering::Relaxed)
}

/// (v508) Le nœud anonyme d'où ce programme joint les dépôts (lancé au premier besoin), et
/// ses tunnels ouverts, par dépôt.
type DepotTunnels =
    std::collections::HashMap<[u8; 32], (SocketAddr, Arc<std::sync::atomic::AtomicBool>)>;
static DEPOT_CLIENT: Mutex<Option<(Arc<Node>, DepotTunnels)>> = Mutex::new(None);

/// (v508) Une adresse de cette machine où joindre le dépôt du nœud `remote` (en TCP : il parle
/// comme un relais Nostr, en WebSocket), par un nœud anonyme à part, lancé au premier besoin :
/// le dépôt ne voit pas l'adresse de ce PC, ni ce PC celle du dépôt. Le même tunnel sert tant
/// qu'il tient.
pub fn depot_tunnel(remote: [u8; 32], wait: Duration) -> Result<SocketAddr> {
    let node = {
        let mut g = DEPOT_CLIENT.lock().unwrap();
        if g.is_none() {
            *g = Some((Arc::new(Node::start_private()?), DepotTunnels::new()));
        }
        let (node, tunnels) = g.as_mut().expect("lancé");
        if let Some((at, alive)) = tunnels.get(&remote) {
            if alive.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(*at);
            }
        }
        node.clone()
    };
    let (at, alive) = node.tunnel_depot_alive(remote, wait)?;
    if let Some((_, tunnels)) = DEPOT_CLIENT.lock().unwrap().as_mut() {
        tunnels.insert(remote, (at, alive));
    }
    Ok(at)
}

/// (v508, essais) Les dépôts sont joints depuis ce nœud (un nœud d'un `LocalNet`).
#[doc(hidden)]
pub fn set_depot_client(node: Node) {
    *DEPOT_CLIENT.lock().unwrap() = Some((Arc::new(node), DepotTunnels::new()));
}

/// (v326) Le DHT de BitTorrent est-il permis à ce programme ? Seulement à une machine sans
/// joueur (`minelib-relay`, relais ou passeur seul : `allow_dht`). Un jeu n'y parle jamais
/// lui-même : les nœuds du DHT verraient l'adresse IP du joueur.
static DHT_ALLOWED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v326) Permet le DHT de BitTorrent, en plus des relais pkarr : pour `minelib-relay`.
pub fn allow_dht() {
    DHT_ALLOWED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// (v329) Les nœuds de ce programme prennent-ils une adresse chez un serveur TURN
/// (`relais_turn.txt`) ? Le jeu et le relais officiel oui (`enable_turn`) ; un passeur
/// sans joueur n'en a pas besoin, et les essais choisissent eux-mêmes.
static TURN_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn enable_turn() {
    TURN_ON.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn turn_enabled() -> bool {
    TURN_ON.load(std::sync::atomic::Ordering::Relaxed)
}

fn dht_allowed() -> bool {
    DHT_ALLOWED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Lit la liste des relais (quelques secondes). (v326) Par les relais pkarr (HTTPS) : le DHT
/// de BitTorrent n'est lu directement que par une machine sans joueur (`allow_dht`), quand
/// ils ne répondent pas.
pub fn find_relays() -> Result<Vec<Ad>> {
    match rendezvous::fetch() {
        Ok(list) => Ok(list),
        Err(e) if dht_allowed() => {
            log::info!("rendez-vous : {e:#} ; lu dans le DHT de BitTorrent");
            find_relays_dht()
        }
        Err(e) => Err(e),
    }
}

/// La liste des relais lue directement dans le DHT de BitTorrent (ancien format, toujours
/// tenu par les machines sans joueur).
#[allow(deprecated)]
fn find_relays_dht() -> Result<Vec<Ad>> {
    let dht = dht()?;
    let key = shared_key();
    let item = dht.get_mutable_most_recent(key.verifying_key().as_bytes(), Some(SALT));
    Ok(item.map(|i| decode_ads(i.value())).unwrap_or_default())
}

/// Inscrit ce relais dans la liste, puis toutes les 10 minutes (fil de fond). (v326) Chez
/// les relais pkarr ; dans le DHT de BitTorrent aussi pour une machine sans joueur
/// (`allow_dht`), jamais pour le relais d'un joueur.
pub fn publish(me: Ad) {
    let _ = std::thread::Builder::new()
        .name("rendez-vous".into())
        .spawn(move || {
            let pkarr = |me: &Ad| -> Result<()> {
                let list = rendezvous::fetch()?;
                let mut ad = me.clone();
                ad.seen = now();
                rendezvous::put(&updated(list, ad))
            };
            #[allow(deprecated)]
            let run = |me: &Ad| -> Result<()> {
                let dht = dht()?;
                let key = shared_key();
                let current =
                    dht.get_mutable_most_recent(key.verifying_key().as_bytes(), Some(SALT));
                let list = current.map(|i| decode_ads(i.value())).unwrap_or_default();
                let mut ad = me.clone();
                ad.seen = now();
                let bytes = upsert(list, ad);
                let item = mainline::MutableItem::new(key, &bytes, now() as i64, Some(SALT));
                dht.put_mutable(item, None).map_err(|e| anyhow!("{e:?}"))?;
                Ok(())
            };
            loop {
                match pkarr(&me) {
                    Ok(()) => log::info!("relais inscrit chez les relais pkarr"),
                    Err(e) => log::warn!("inscription chez les relais pkarr : {e:#}"),
                }
                if dht_allowed() {
                    match run(&me) {
                        Ok(()) => log::info!("relais inscrit dans le DHT"),
                        Err(e) => log::warn!("inscription dans le DHT : {e:#}"),
                    }
                }
                std::thread::sleep(REFRESH);
            }
        });
}

/// Début d'une connexion passée par le tunnel : « MLPX », une longueur, puis qui est
/// le joueur distant (son adresse IP, ou à défaut son identifiant iroh).
pub const PREAMBLE: &[u8; 4] = b"MLPX";

/// (v352) Le préambule avec le nœud iroh au bout de la connexion (authentifié par iroh) :
/// le relais sait ainsi quel nœud sert les cartes d'un joueur, par quelque chemin qu'il
/// vienne (`split_node`).
pub fn preamble_from(who: &str, node: &[u8; 32]) -> Vec<u8> {
    preamble(&format!("{who} {}", minelib_net::crypto::hex(node)))
}

/// (v352) Ce que dit un préambule : qui (adresse IP, ou « iroh:… »), et le nœud s'il y est.
pub fn split_node(who: &str) -> (&str, Option<[u8; 32]>) {
    match who.rsplit_once(' ') {
        Some((w, hex)) => match minelib_net::crypto::unhex(hex).and_then(|b| b.try_into().ok()) {
            Some(node) => (w, Some(node)),
            None => (who, None),
        },
        None => (who, None),
    }
}

pub fn preamble(who: &str) -> Vec<u8> {
    let who = &who.as_bytes()[..who.len().min(255)];
    let mut v = PREAMBLE.to_vec();
    v.push(who.len() as u8);
    v.extend_from_slice(who);
    v
}

/// Qui est au bout de `conn` : son IP quand on la connaît (connexion directe), sinon
/// son identifiant iroh (la connexion passe alors par un serveur relais d'iroh).
fn remote_key(conn: &iroh::endpoint::Connection, first: Option<std::net::IpAddr>) -> String {
    let direct = conn.paths().iter().find_map(|p| match p.remote_addr() {
        iroh::TransportAddr::Ip(a) => Some(a.ip()),
        _ => None,
    });
    match direct.or(first) {
        Some(ip) => ip.to_canonical().to_string(),
        None => iroh_name(conn.remote_id().as_bytes()),
    }
}

/// Le nom d'un nœud pour le relais, quand il n'a pas à connaître son adresse IP.
fn iroh_name(node: &[u8; 32]) -> String {
    let hex: String = node[..8].iter().map(|b| format!("{b:02x}")).collect();
    format!("iroh:{hex}")
}

/// Les relais de région, de province et de secours hébergés par ce jeu sont-ils joignables
/// en direct ? (v280 : `hote_direct=true` dans `options.txt`.) (v297) Trois réglages :
/// 1 toujours, 2 jamais, 0 automatique (sans la ligne). (v301) En automatique, plus jamais
/// de lui-même : voir `host_direct`.
static HOSTS_DIRECT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_hosts_direct(choice: Option<bool>) {
    let v = match choice {
        None => 0,
        Some(true) => 1,
        Some(false) => 2,
    };
    HOSTS_DIRECT.store(v, std::sync::atomic::Ordering::Relaxed);
}

/// (v297) Un relais hébergé par ce jeu doit-il être joignable en direct ? `open_box` : ce
/// PC est un passeur vérifié en ce moment.
///
/// En direct, les joueurs servis voient l'adresse IP de l'hôte, et savent que c'est lui
/// qui héberge. (v301) Ce n'est plus fait que sur demande (`hote_direct=true`) : un hôte
/// anonyme est maintenant joint par des passeurs (`passeur`), sans le débit limité des
/// serveurs relais d'iroh. (v308) Toujours deux, en chaîne ; son propre jeu ne porte plus
/// jamais ses tunnels (il verrait l'adresse de ses joueurs). La v297 le mettait en direct
/// de lui-même quand sa box était ouverte.
///
/// (v449) Plus jamais : l'option « Liens directs » est retirée. La liaison directe se règle
/// ami par ami, par un nœud à part (`Node::start_friends`) ; les nœuds du jeu et des relais
/// qu'il héberge restent anonymes quoi que dise `hote_direct`.
pub fn host_direct(_open_box: bool) -> bool {
    false
}

/// (v320) Une adresse joignable de partout : ni réseau local, ni boucle locale, ni la plage
/// que les opérateurs partagent entre leurs abonnés (100.64.0.0/10).
fn is_public_v4(ip: std::net::Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || (o[0] == 100 && (64..128).contains(&o[1])))
}

/// (v285) Connexions iroh ouvertes par les tunnels de ce jeu, par nœud distant.
static TUNNELS: std::sync::Mutex<Vec<([u8; 32], iroh::endpoint::Connection)>> =
    std::sync::Mutex::new(Vec::new());

fn remember_tunnel(
    rt: &tokio::runtime::Handle,
    local: [u8; 32],
    remote: [u8; 32],
    conn: &iroh::endpoint::Connection,
) {
    watch_sent(local, remote, conn);
    // (v485) Et la voie iroh des parties FPS : ses datagrammes, dans la même connexion.
    voie::watch(rt, local, remote, conn);
    let mut t = TUNNELS.lock().unwrap();
    t.retain(|(_, c)| c.close_reason().is_none());
    t.push((remote, conn.clone()));
}

/// (v333) Tunnels de ce jeu, par l'adresse locale où l'on s'y connecte (celle que la
/// connexion au relais a en main) : de quoi dire si le lien passe en ce moment par TURN.
type LocalLinks = Vec<(
    SocketAddr,
    iroh::endpoint::Connection,
    passeur::PasseurTransport,
)>;
static LOCAL_LINKS: std::sync::Mutex<LocalLinks> = std::sync::Mutex::new(Vec::new());

fn remember_link(
    local: SocketAddr,
    conn: &iroh::endpoint::Connection,
    passeurs: &passeur::PasseurTransport,
) {
    let mut l = LOCAL_LINKS.lock().unwrap();
    l.retain(|(a, c, _)| *a != local && c.close_reason().is_none());
    l.push((local, conn.clone(), passeurs.clone()));
}

/// (v333) Le tunnel joint à l'adresse locale `addr` passe-t-il en ce moment par TURN ? (Le
/// chemin qu'iroh a choisi est-il une route de passeurs, et son saut en cours le saut
/// TURN ?) Rien : ce n'est pas un tunnel de ce jeu.
fn link_probe(addr: &str) -> Option<bool> {
    let a: SocketAddr = addr.parse().ok()?;
    let (conn, passeurs) = {
        let l = LOCAL_LINKS.lock().unwrap();
        let (_, c, p) = l
            .iter()
            .find(|(x, c, _)| *x == a && c.close_reason().is_none())?;
        (c.clone(), p.clone())
    };
    let paths = conn.paths();
    let selected = paths.iter().find(|p| p.is_selected())?;
    Some(match selected.remote_addr() {
        iroh::TransportAddr::Custom(c) => {
            passeur::route_of(c).is_some_and(|r| passeurs.via_turn(r))
        }
        _ => false,
    })
}

/// (v450) Le tunnel de ce jeu joint à l'adresse locale `addr` est-il encore ouvert ? Faux :
/// sa connexion est fermée (par l'autre bout, ou tombée), ou ce n'est pas un tunnel de ce jeu.
pub fn link_open(addr: &str) -> bool {
    let Ok(a) = addr.parse::<SocketAddr>() else {
        return false;
    };
    LOCAL_LINKS
        .lock()
        .unwrap()
        .iter()
        .any(|(x, c, _)| *x == a && c.close_reason().is_none())
}

/// (v452) Ce que les serveurs relais de l'équipe d'iroh laissent passer à ce programme, pour
/// tous ses liens ensemble (octets par seconde, enveloppes comprises) : la limite mesurée, et
/// ce qu'il peut y envoyer sans y arriver (la limite moins une marge).
pub const IROH_LIMIT: f64 = debit::LIMIT;
pub const IROH_USABLE: f64 = debit::USABLE;
/// (v497) La limite d'un serveur relais dont on ne sait rien encore (un des nôtres) : aucune.
pub const IROH_UNKNOWN: f64 = debit::UNKNOWN;

/// (v452) Les connexions iroh de ce programme (tunnels ouverts ou reçus, cartes), suivies
/// pour savoir ce qu'elles envoient vraiment par les serveurs relais d'iroh.
type SentWatch = debit::Sent<iroh::endpoint::WeakConnectionHandle, iroh::endpoint::PathId>;
static SENT: std::sync::Mutex<SentWatch> = std::sync::Mutex::new(debit::Sent::new());

pub use debit::Load as IrohLoad;
pub use debit::{usable_of as iroh_usable_of, Learner as IrohLearner, Seen as IrohSeen};
pub use debit::{Plan as IrohPlan, PlanGuest as IrohGuest};
/// (v475) Les cadences des mises à jour d'une partie FPS (`k` tous les 16 pas, de 1 à 16 :
/// `debit::FULL`), leurs paliers et les pas où elles partent.
pub use debit::{
    cadence_count, cadence_due, cadence_prev, coarse as coarse_cadence, FULL as CADENCE_FULL,
    HALF as CADENCE_HALF, SLOWEST as CADENCE_SLOWEST,
};

/// (v452) Une connexion iroh de plus à suivre (`iroh_load`), du nœud d'ici `local` ; `node` :
/// le nœud de l'autre bout, tel que le relais d'ici le connaît. (Une poignée faible : la
/// suivre ne la garde pas ouverte.)
pub(crate) fn watch_sent(local: [u8; 32], node: [u8; 32], conn: &iroh::endpoint::Connection) {
    SENT.lock()
        .unwrap()
        .watch(local, node, conn.weak_handle(), |c| c.upgrade().is_some());
}

/// (v452) Ce que chaque nœud de ce programme envoie en ce moment par les serveurs relais de
/// l'équipe d'iroh (octets par seconde) : son total, et la part de chaque nœud distant dont
/// le lien passe par eux. Chaque nœud d'ici a sa propre connexion au serveur, donc sa propre
/// limite (`IROH_LIMIT`). C'est le vrai compte : tous les paquets que chaque connexion a
/// envoyés par ces serveurs d'après iroh lui-même (accusés de réception et entretien
/// compris), plus les 34 octets que le serveur compte en plus par paquet. Relevé à la
/// demande, deux fois par seconde au plus : à appeler régulièrement (une fois par seconde).
///
/// (v497) Par un serveur relais quel qu'il soit, ceux de l'équipe d'iroh comme les nôtres
/// (`relais_iroh.txt`) : chacun a sa limite, apprise en jouant (`IrohLoad::limit`,
/// `IrohLoad::usable` ; `debit::Learner`).
pub fn iroh_load() -> Vec<IrohLoad> {
    let (loads, news) = {
        let mut sent = SENT.lock().unwrap();
        let loads = sent.rates(std::time::Instant::now(), |weak| {
            let conn = weak.upgrade()?;
            if conn.close_reason().is_some() {
                return None;
            }
            let paths = conn.paths();
            let counted = paths
                .iter()
                .filter(|p| relay_server(p.remote_addr()).is_some())
                .map(|p| {
                    let sent = p.stats().udp_tx;
                    (p.id(), sent.bytes, sent.datagrams)
                })
                .collect();
            // Le chemin choisi : par un serveur relais ? Lequel, et son retard.
            let chosen = match paths.iter().find(|p| p.is_selected()) {
                Some(p) => relay_server(p.remote_addr()).map(|r| (r, Some(p.stats().rtt))),
                None if !paths.is_empty() => {
                    let all: Vec<_> = paths.iter().map(|p| relay_server(p.remote_addr())).collect();
                    all.iter()
                        .all(Option::is_some)
                        .then(|| all[0].map(|r| (r, None)))
                        .flatten()
                }
                None => None,
            };
            Some(debit::Link {
                paths: counted,
                on: chosen.is_some(),
                rtt: chosen.and_then(|c| c.1),
                relay: chosen.map_or(0, |c| c.0 .0),
                n0: chosen.is_none_or(|c| c.0 .1),
            })
        });
        (loads, sent.take_news())
    };
    for (key, before, limit, how, seen) in news {
        let said = |l: f64| {
            if l >= debit::UNKNOWN {
                "aucune limite connue".to_string()
            } else {
                format!("{:.0} Ko/s", l / 1000.0)
            }
        };
        log::info!(
            "réseau : serveur relais {key:016x} — ce qu'il laisse passer à ce PC : {} (avant : \
             {} ; {how} : {:.0} Ko/s partaient par {} lien(s), dont {} en retard, {:.0} ms de \
             retard en moyenne)",
            said(limit),
            said(before),
            seen.total / 1000.0,
            seen.links,
            seen.late.max(seen.soft),
            seen.excess * 1000.0,
        );
    }
    loads
}

/// (v497) Un plan du nœud d'ici `local` (`IrohLoad::local`) prendrait plus s'il y en avait
/// (`IrohPlan::wants_more`) : la limite de son serveur relais sera sondée plus haut, en
/// douceur, quand ce sera le moment. À redire à chaque mesure.
pub fn iroh_want(local: [u8; 32]) {
    SENT.lock().unwrap().want(local, std::time::Instant::now());
}

/// (v497) Ce qui est appris de chaque serveur relais, à garder d'un lancement à l'autre :
/// l'empreinte de son adresse (jamais l'adresse), sa limite (octets par seconde), l'attente
/// entre deux sondes (secondes).
pub fn iroh_learned() -> Vec<(u64, f64, u32)> {
    SENT.lock().unwrap().learned()
}

/// (v497) Ce qui était appris au lancement d'avant (`iroh_learned`).
pub fn iroh_recall(known: &[(u64, f64, u32)]) {
    SENT.lock().unwrap().recall(known);
}

/// (v497) Cette adresse est-elle un serveur relais ? Son empreinte (`debit::relay_key`), et
/// s'il est de l'équipe d'iroh (pas l'un des nôtres : sa limite est connue).
fn relay_server(a: &iroh::TransportAddr) -> Option<(u64, bool)> {
    match a {
        iroh::TransportAddr::Relay(u) => Some((debit::relay_key(u.as_str()), iroh_server(a))),
        _ => None,
    }
}

/// (v341) Le tunnel de ce jeu vers le nœud `remote` passe-t-il en ce moment par TURN (le
/// chemin choisi par iroh est une route de passeurs, et son saut en cours le saut TURN) ?
/// `None` s'il n'y a pas de tunnel vers lui (réseau local, même machine).
pub fn node_on_turn(remote: [u8; 32]) -> Option<bool> {
    let links: Vec<(iroh::endpoint::Connection, passeur::PasseurTransport)> = {
        let l = LOCAL_LINKS.lock().unwrap();
        l.iter()
            .filter(|(_, c, _)| c.close_reason().is_none() && *c.remote_id().as_bytes() == remote)
            .map(|(_, c, p)| (c.clone(), p.clone()))
            .collect()
    };
    let mut any = None;
    for (conn, passeurs) in links {
        let paths = conn.paths();
        let on = paths
            .iter()
            .find(|p| p.is_selected())
            .is_some_and(|p| match p.remote_addr() {
                iroh::TransportAddr::Custom(c) => {
                    passeur::route_of(c).is_some_and(|r| passeurs.via_turn(r))
                }
                _ => false,
            });
        any = Some(any.unwrap_or(false) || on);
    }
    any
}

/// (v285) Ce jeu joint-il le nœud `remote` en direct ? `None` s'il n'y a pas de tunnel
/// vers lui (réseau local, même machine) ; `Some(false)` tant que tout passe par un
/// serveur relais d'iroh (hôte anonyme, ou box qui ne laisse pas faire) : ces serveurs
/// limitent le débit, le jeu n'y envoie pas ses positions 256 fois par seconde.
pub fn node_direct(remote: [u8; 32]) -> Option<bool> {
    let t = TUNNELS.lock().unwrap();
    let mut any = None;
    for (_, c) in t.iter().filter(|(n, c)| *n == remote && c.close_reason().is_none()) {
        // (v301) Par un passeur, le débit n'est pas limité non plus ; et c'est le chemin
        // qui sert en ce moment qui compte, pas un chemin direct ouvert à côté.
        let paths = c.paths();
        let direct = match paths.iter().find(|p| p.is_selected()) {
            Some(p) => !p.is_relay(),
            None => paths.iter().any(|p| !p.is_relay()),
        };
        any = Some(any.unwrap_or(false) || direct);
    }
    any
}

/// Nœud iroh de ce jeu (un par processus).
/// (v449) Liaison directe ami par ami : ce que le nœud à part d'un joueur accepte
/// (`Node::start_friends`). Ce nœud a un transport IP : qui s'y connecte voit l'adresse du
/// joueur, et montre la sienne. Il ne prend donc que les identifiants que des amis
/// consentis viennent de donner (`allow`) ; tout autre est refermé avant le premier octet
/// pour le relais. Son propre identifiant est un secret partagé avec ces seuls amis : il
/// est tiré au hasard à chaque nœud et n'est gardé nulle part.
#[derive(Clone, Default)]
pub struct Friends(Arc<Mutex<FriendsIn>>);

#[derive(Default)]
struct FriendsIn {
    /// Identifiant attendu → le nœud à dire au relais pour lui (`allow_as`).
    allowed: std::collections::HashMap<[u8; 32], [u8; 32]>,
    conns: Vec<([u8; 32], iroh::endpoint::Connection)>,
}

impl Friends {
    pub fn new() -> Self {
        Self::default()
    }

    /// Cet identifiant est attendu : un ami consenti vient de le donner.
    pub fn allow(&self, id: [u8; 32]) {
        self.allow_as(id, id);
    }

    /// De même ; le relais servi verra ses connexions comme venant du nœud `node` : le nœud
    /// du jeu de cet ami, celui de son lien d'avant (mêmes limites, mêmes cartes servies :
    /// pour le relais, c'est le même joueur).
    pub fn allow_as(&self, id: [u8; 32], node: [u8; 32]) {
        self.0.lock().unwrap().allowed.insert(id, node);
    }

    /// Il ne l'est plus : ses connexions sont fermées.
    pub fn forget(&self, id: [u8; 32]) {
        let mut f = self.0.lock().unwrap();
        f.allowed.remove(&id);
        f.conns.retain(|(n, c)| {
            if *n == id {
                c.close(0u32.into(), b"liaison directe coupee");
            }
            *n != id && c.close_reason().is_none()
        });
    }

    /// Plus personne n'est attendu, et toutes les connexions sont fermées.
    pub fn clear(&self) {
        let mut f = self.0.lock().unwrap();
        f.allowed.clear();
        for (_, c) in f.conns.drain(..) {
            c.close(0u32.into(), b"liaison directe coupee");
        }
    }

    pub fn allowed(&self, id: [u8; 32]) -> bool {
        self.0.lock().unwrap().allowed.contains_key(&id)
    }

    /// Connexions directes ouvertes en ce moment.
    pub fn live(&self) -> usize {
        let mut f = self.0.lock().unwrap();
        f.conns.retain(|(_, c)| c.close_reason().is_none());
        f.conns.len()
    }

    /// Les identifiants dont une connexion directe est ouverte en ce moment.
    pub fn linked(&self) -> Vec<[u8; 32]> {
        let mut f = self.0.lock().unwrap();
        f.conns.retain(|(_, c)| c.close_reason().is_none());
        f.conns.iter().map(|(n, _)| *n).collect()
    }

    /// Une connexion arrive : gardée si son bout est attendu. Rend le nœud à dire au relais.
    fn admit(&self, conn: &iroh::endpoint::Connection) -> Option<[u8; 32]> {
        let id = *conn.remote_id().as_bytes();
        let mut f = self.0.lock().unwrap();
        let node = *f.allowed.get(&id)?;
        f.conns.retain(|(_, c)| c.close_reason().is_none());
        f.conns.push((id, conn.clone()));
        Some(node)
    }
}

/// (v352) Réseau d'essai : les nœuds `Node::start_local` qui s'y trouvent entre eux.
#[doc(hidden)]
#[derive(Clone, Debug, Default)]
pub struct LocalNet(iroh::address_lookup::MemoryLookup);

impl LocalNet {
    pub fn new() -> Self {
        Self::default()
    }
}

pub struct Node {
    rt: tokio::runtime::Runtime,
    ep: iroh::Endpoint,
    /// (v301) Ses routes par les passeurs (voir `passeur`).
    passeurs: passeur::PasseurTransport,
    /// (v352) Le relais local servi par ce nœud (`serve`).
    local: Arc<Mutex<Option<SocketAddr>>>,
    /// (v352) Les cartes qu'il garde et sert (`share_maps`).
    maps: Arc<OnceLock<Arc<cartes::Cartes>>>,
    /// (v508) Le dépôt servi par ce nœud (`serve_depot`).
    depot: Arc<Mutex<Option<SocketAddr>>>,
}

/// (v352) Toutes les connexions qui arrivent à ce nœud : celles du relais (`ALPN`) vont au
/// relais local s'il en sert un (`Node::serve`), celles des cartes (`cartes::ALPN`) à ses
/// cartes s'il en partage (`Node::share_maps`). Les autres sont refermées.
async fn accept_all(
    ep: iroh::Endpoint,
    local: Arc<Mutex<Option<SocketAddr>>>,
    maps: Arc<OnceLock<Arc<cartes::Cartes>>>,
    depot: Arc<Mutex<Option<SocketAddr>>>,
    friends: Option<Friends>,
) {
    let here = *ep.id().as_bytes();
    while let Some(incoming) = ep.accept().await {
        let (local, maps, depot, friends) =
            (local.clone(), maps.clone(), depot.clone(), friends.clone());
        tokio::spawn(async move {
            let first = match incoming.remote_addr() {
                iroh::endpoint::IncomingAddr::Ip(a) => Some(a.ip()),
                _ => None,
            };
            let Ok(conn) = incoming.await else { return };
            // (v449) Le nœud à part d'une liaison directe : seulement les amis attendus, et
            // seulement le relais (pas les cartes).
            let mut told = None;
            if let Some(f) = &friends {
                told = (conn.alpn() == ALPN).then(|| f.admit(&conn)).flatten();
                if told.is_none() {
                    conn.close(0u32.into(), b"pas attendu");
                    return;
                }
            }
            // (v452) Suivie pour le vrai compte de ce qui part par les serveurs relais d'iroh,
            // sous le nœud que le relais d'ici lui connaît (le même que plus bas).
            watch_sent(here, told.unwrap_or(*conn.remote_id().as_bytes()), &conn);
            if conn.alpn() == cartes::ALPN {
                match maps.get().cloned() {
                    Some(c) => c.accept(conn).await,
                    None => conn.close(0u32.into(), b"pas de cartes ici"),
                }
                return;
            }
            // (v508) Le dépôt : chaque flux va au serveur du dépôt d'ici, précédé du nœud de qui
            // s'y connecte (32 octets, celui que la connexion prouve : de quoi compter ce qu'il
            // pose), jamais de son adresse.
            if conn.alpn() == DEPOT_ALPN {
                let Some(at) = *depot.lock().unwrap() else {
                    conn.close(0u32.into(), b"pas de depot ici");
                    return;
                };
                let node = *conn.remote_id().as_bytes();
                while let Ok((send, recv)) = conn.accept_bi().await {
                    let conn = conn.clone();
                    tokio::spawn(async move {
                        if let Ok(mut tcp) = tokio::net::TcpStream::connect(at).await {
                            use tokio::io::AsyncWriteExt;
                            if tcp.write_all(&node).await.is_ok() {
                                pipe(tcp, send, recv, conn).await
                            }
                        }
                    });
                }
                return;
            }
            let target = *local.lock().unwrap();
            let Some(local) = target.filter(|_| conn.alpn() == ALPN) else {
                conn.close(0u32.into(), b"pas de relais ici");
                return;
            };
            // (v485) La voie iroh des parties FPS : les datagrammes de ce joueur, dans la même
            // connexion (sous son nœud, celui que la connexion prouve).
            voie::watch(
                &tokio::runtime::Handle::current(),
                here,
                *conn.remote_id().as_bytes(),
                &conn,
            );
            while let Ok((send, recv)) = conn.accept_bi().await {
                // (v449) Par une liaison directe, le relais ne reçoit pas l'adresse IP de l'ami
                // (elle n'a pas à servir de clé ni à paraître dans un journal) : son nœud,
                // comme par les serveurs d'iroh — celui de son lien d'avant.
                let (who, node) = match told {
                    Some(n) => (iroh_name(&n), n),
                    None => (remote_key(&conn, first), *conn.remote_id().as_bytes()),
                };
                let conn = conn.clone();
                tokio::spawn(async move {
                    match tokio::net::TcpStream::connect(local).await {
                        Ok(mut tcp) => {
                            use tokio::io::AsyncWriteExt;
                            if tcp.write_all(&preamble_from(&who, &node)).await.is_ok() {
                                pipe(tcp, send, recv, conn).await
                            }
                        }
                        Err(e) => log::warn!("tunnel vers le relais local : {e}"),
                    }
                });
            }
        });
    }
}

async fn pipe(
    tcp: tokio::net::TcpStream,
    mut send: iroh::endpoint::SendStream,
    mut recv: iroh::endpoint::RecvStream,
    conn: iroh::endpoint::Connection,
) {
    // (v347) La connexion TCP du jeu ou du relais, reconnue par `minelib_net::traffic`.
    let key = match (tcp.local_addr(), tcp.peer_addr()) {
        (Ok(a), Ok(b)) => minelib_net::traffic::key(a, b),
        _ => None,
    };
    let (mut r, mut w) = tcp.into_split();
    let up = async {
        let _ = copy_up(
            &mut r,
            &mut send,
            || on_iroh_servers(&conn),
            |n| debit::note(n, key),
        )
        .await;
        let _ = send.finish();
    };
    let down = async {
        let _ = tokio::io::copy(&mut recv, &mut w).await;
        // (v450) Ce sens est fini (l'autre bout a fermé sa connexion TCP, ou le flux est
        // rompu) : le bout TCP d'ici l'apprend tout de suite, comme s'ils étaient reliés
        // directement. Avant, il ne l'apprenait pas : un relais gardait une vingtaine de
        // secondes la connexion d'un joueur parti (ou passé sur un autre lien), jusqu'à se
        // lasser de son silence.
        let _ = tokio::io::AsyncWriteExt::shutdown(&mut w).await;
    };
    // (v450) La connexion du tunnel fermée (coupée par l'autre bout, ou tombée), plus rien ne
    // passera dans aucun sens : la connexion TCP est refermée tout de suite. Avant, elle
    // restait ouverte tant que son bout n'écrivait pas (le sens qui lit le TCP attendait) :
    // un relais gardait ainsi une connexion morte une vingtaine de secondes, et pouvait lui
    // envoyer ce qui était pour le joueur revenu par un autre lien.
    tokio::select! {
        _ = async { tokio::join!(up, down) } => {}
        _ = conn.closed() => {}
    }
}

/// (v347) Combien de temps le chemin d'une connexion reste tenu pour sûr (`on_iroh_servers`).
const PATH_CHECK: Duration = Duration::from_millis(250);

/// (v347) Ce que le jeu ou le relais écrit dans le tunnel, vers le nœud distant ; ce qui passe
/// par les serveurs relais de l'équipe d'iroh (`slow`) est compté (`note`, voir `debit`).
async fn copy_up<R, W>(
    mut r: R,
    mut w: W,
    mut slow: impl FnMut() -> bool,
    note: impl Fn(usize),
) -> std::io::Result<()>
where
    R: tokio::io::AsyncRead + Unpin,
    W: tokio::io::AsyncWrite + Unpin,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut buf = vec![0u8; 16 * 1024];
    let mut checked: Option<std::time::Instant> = None;
    let mut on = false;
    loop {
        let n = r.read(&mut buf).await?;
        if n == 0 {
            return w.flush().await;
        }
        if checked.is_none_or(|t| t.elapsed() >= PATH_CHECK) {
            on = slow();
            checked = Some(std::time::Instant::now());
        }
        if on {
            note(n);
        }
        w.write_all(&buf[..n]).await?;
    }
}

/// (v347) La connexion passe-t-elle en ce moment par un serveur relais de l'équipe d'iroh
/// (pas par l'un des nôtres, `relais_iroh.txt`) ?
fn on_iroh_servers(conn: &iroh::endpoint::Connection) -> bool {
    let paths = conn.paths();
    match paths.iter().find(|p| p.is_selected()) {
        Some(p) => iroh_server(p.remote_addr()),
        None => !paths.is_empty() && paths.iter().all(|p| iroh_server(p.remote_addr())),
    }
}

/// Cette adresse est-elle un serveur relais de l'équipe d'iroh (pas l'un des nôtres) ?
fn iroh_server(a: &iroh::TransportAddr) -> bool {
    static OURS: std::sync::OnceLock<Vec<iroh::RelayUrl>> = std::sync::OnceLock::new();
    let ours = OURS.get_or_init(|| {
        own_relay_urls()
            .iter()
            .filter_map(|u| u.parse().ok())
            .collect()
    });
    match a {
        iroh::TransportAddr::Relay(u) => !ours.contains(u),
        _ => false,
    }
}

/// (v329) Le nœud s'en va : son client TURN aussi (l'adresse relayée n'est plus dite aux
/// relais), même si iroh garde encore un moment de quoi joindre son transport.
impl Drop for Node {
    fn drop(&mut self) {
        self.passeurs.stop_turn();
    }
}

impl Node {
    pub fn start() -> Result<Self> {
        Self::start_with(None)
    }

    /// Nœud d'identité fixe (`secret`, 32 octets gardés sur le disque) : d'un lancement à
    /// l'autre il garde le même identifiant, et reconnaît donc ses propres annonces dans
    /// le DHT au lieu de les prendre pour le relais de quelqu'un d'autre.
    pub fn start_with(secret: Option<[u8; 32]>) -> Result<Self> {
        Self::build(secret, false)
    }

    /// Nœud anonyme : joignable seulement par les serveurs relais d'iroh, jamais en direct.
    /// Ceux qui s'y connectent ne voient pas son adresse IP (hôte d'une région d'un monde :
    /// un joueur d'une autre partie qui doit rester anonyme pour les joueurs servis).
    pub fn start_private() -> Result<Self> {
        Self::build(None, true)
    }

    /// (v297) Nœud d'un relais hébergé par ce jeu (région, province, secours) : anonyme
    /// (joint par des passeurs, sinon par les serveurs relais d'iroh), ou joignable en
    /// direct si le joueur l'a demandé (`host_direct`).
    pub fn start_host(open_box: bool) -> Result<Self> {
        Self::build(None, !host_direct(open_box))
    }

    /// (v508) Nœud d'un « dépôt » (identité fixe `secret`, gardée par le dépôt) : anonyme, sans
    /// transport IP, joint seulement par les serveurs relais d'iroh. Ni lui ni ceux qui s'y
    /// connectent ne voient l'adresse de l'autre.
    pub fn start_depot(secret: [u8; 32]) -> Result<Self> {
        Self::build(Some(secret), true)
    }

    /// (v313) Nœud du jeu lui-même (identité fixe `secret`) : anonyme lui aussi. Il n'a pas
    /// de transport IP : il ne joint les relais, et n'est joint quand il en devient un, que
    /// par des passeurs ou par les serveurs relais d'iroh. Avant, il ouvrait des liens
    /// directs dès que les box le permettaient : l'hôte d'un relais voyait l'adresse IP de
    /// chaque joueur (elle servait même de clé à ses limites), et chaque joueur la sienne.
    /// Sauf si le joueur a demandé les liens directs (`hote_direct=true`) : son adresse est
    /// alors visible de ceux qui l'ont demandé aussi, et d'eux seulement (un lien direct
    /// demande un transport IP aux deux bouts).
    pub fn start_game(secret: [u8; 32]) -> Result<Self> {
        Self::build(Some(secret), !host_direct(false))
    }

    /// (v449) Le nœud à part d'une liaison directe ami par ami. C'est le seul nœud du jeu
    /// qui a un transport IP : il n'existe que si le joueur a dit oui à un ami. Identité
    /// tirée au hasard (jamais gardée) ; il ne reçoit que les amis attendus (`friends`), et
    /// c'est aussi de lui que part le lien direct vers le nœud à part d'un ami
    /// (`tunnel_direct`).
    pub fn start_friends(friends: &Friends) -> Result<Self> {
        Self::build_with(None, false, false, Some(friends))
    }

    /// (v301) Nœud sans serveur d'iroh ni adresse directe : il n'est joignable, et ne
    /// joint les autres, que par des passeurs (essais sans réseau).
    #[doc(hidden)]
    pub fn start_offline() -> Result<Self> {
        Self::build_with(None, true, true, None)
    }

    /// (v352) Nœud d'essai sur cette machine seulement (127.0.0.1, sans serveur d'iroh) :
    /// les nœuds d'un même `LocalNet` se trouvent entre eux.
    #[doc(hidden)]
    pub fn start_local(net: &LocalNet) -> Result<Self> {
        Self::start_local_with(net, None)
    }

    /// (v449) De même, en nœud à part d'une liaison directe (`start_friends`).
    #[doc(hidden)]
    pub fn start_local_friends(net: &LocalNet, friends: &Friends) -> Result<Self> {
        Self::start_local_with(net, Some(friends))
    }

    fn start_local_with(net: &LocalNet, friends: Option<&Friends>) -> Result<Self> {
        let lookup = net.0.clone();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("iroh")
            .enable_all()
            .build()?;
        let (ep, passeurs) = rt
            .block_on(async {
                let passeurs = passeur::PasseurTransport::bind()?;
                let ep = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                    .relay_mode(iroh::RelayMode::Disabled)
                    .clear_address_lookup()
                    .address_lookup(lookup.clone())
                    .transport_config(transport())
                    .alpns(vec![ALPN.to_vec(), cartes::ALPN.to_vec(), DEPOT_ALPN.to_vec()])
                    .bind_addr("127.0.0.1:0")
                    .map_err(|e| anyhow!("{e}"))?
                    .bind()
                    .await
                    .map_err(|e| anyhow!("{e}"))?;
                anyhow::Ok((ep, passeurs))
            })
            .map_err(|e| anyhow!("iroh : {e}"))?;
        let at = ep
            .bound_sockets()
            .into_iter()
            .find(|a| a.is_ipv4())
            .ok_or_else(|| anyhow!("pas d'adresse locale"))?;
        lookup.add_endpoint_info(iroh::EndpointAddr::new(ep.id()).with_ip_addr(at));
        let (local, maps, depot) = (Arc::default(), Arc::default(), Arc::default());
        rt.spawn(accept_all(
            ep.clone(),
            Arc::clone(&local),
            Arc::clone(&maps),
            Arc::clone(&depot),
            friends.cloned(),
        ));
        Ok(Self {
            rt,
            ep,
            passeurs,
            local,
            maps,
            depot,
        })
    }

    fn build(secret: Option<[u8; 32]>, private: bool) -> Result<Self> {
        Self::build_with(secret, private, false, None)
    }

    fn build_with(
        secret: Option<[u8; 32]>,
        private: bool,
        offline: bool,
        friends: Option<&Friends>,
    ) -> Result<Self> {
        // (v327) Nos serveurs relais, s'ils répondent : à la place de ceux de l'équipe d'iroh.
        let ours = if offline { Vec::new() } else { own_relays_up() };
        if !offline {
            OWN_IN_USE.store(!ours.is_empty(), std::sync::atomic::Ordering::Relaxed);
        }
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("iroh")
            .enable_all()
            .build()?;
        let (ep, passeurs) = rt
            .block_on(async {
                // (v301) Trois chemins pour un même nœud : le direct (sauf nœud anonyme),
                // les passeurs, et les serveurs relais d'iroh en dernier recours.
                let passeurs = passeur::PasseurTransport::bind()?;
                let b = if offline {
                    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                        .relay_mode(iroh::RelayMode::Disabled)
                        .clear_address_lookup()
                } else if ours.is_empty() {
                    iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                } else {
                    iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                        .relay_mode(iroh::RelayMode::Custom(ours.iter().cloned().collect()))
                };
                let mut b = b
                    .transport_config(transport())
                    .alpns(vec![ALPN.to_vec(), cartes::ALPN.to_vec(), DEPOT_ALPN.to_vec()])
                    .add_custom_transport(std::sync::Arc::new(passeurs.clone()));
                if let Some(s) = secret {
                    b = b.secret_key(iroh::SecretKey::from_bytes(&s));
                }
                if private {
                    b = b.clear_ip_transports();
                }
                let ep = b.bind().await.map_err(|e| anyhow!("{e}"))?;
                anyhow::Ok((ep, passeurs))
            })
            .map_err(|e| anyhow!("iroh : {e}"))?;
        passeurs.register(*ep.id().as_bytes());
        let (local, maps, depot) = (Arc::default(), Arc::default(), Arc::default());
        rt.spawn(accept_all(
            ep.clone(),
            Arc::clone(&local),
            Arc::clone(&maps),
            Arc::clone(&depot),
            friends.cloned(),
        ));
        Ok(Self {
            rt,
            ep,
            passeurs,
            local,
            maps,
            depot,
        })
    }

    /// (v352) Ce nœud garde et sert des cartes (`cartes`), dans le dossier `dir` (le sien :
    /// un seul nœud par dossier). Une deuxième fois : les mêmes, avec ces limites.
    pub fn share_maps(
        &self,
        dir: &std::path::Path,
        limits: cartes::Limits,
    ) -> Result<Arc<cartes::Cartes>> {
        if let Some(c) = self.maps.get() {
            c.set_limits(limits);
            return Ok(c.clone());
        }
        let c = cartes::Cartes::open(dir, self.ep.clone(), self.rt.handle().clone(), limits)?;
        Ok(self.maps.get_or_init(|| c).clone())
    }

    /// (v352) Les cartes de ce nœud, s'il en partage.
    pub fn cartes(&self) -> Option<Arc<cartes::Cartes>> {
        self.maps.get().cloned()
    }

    /// (v301) Ses routes par les passeurs (essais, journal).
    pub fn passeurs(&self) -> &passeur::PasseurTransport {
        &self.passeurs
    }

    /// Comme [`Node::tunnel`], mais attend que le nœud distant réponde (au plus `wait`) :
    /// un relais éteint dont l'annonce traîne encore dans le DHT est écarté tout de suite,
    /// au lieu de faire échouer la connexion dix secondes plus tard.
    pub fn tunnel_checked(&self, remote: [u8; 32], wait: Duration) -> Result<SocketAddr> {
        let id = iroh::EndpointId::from_bytes(&remote).map_err(|e| anyhow!("{e}"))?;
        let addr: iroh::EndpointAddr = id.into();
        let ep = self.ep.clone();
        let (conn, listener) = self.rt.block_on(async move {
            let conn = tokio::time::timeout(wait, ep.connect(addr, ALPN))
                .await
                .map_err(|_| anyhow!("le relais distant ne répond pas"))?
                .map_err(|e| anyhow!("relais distant : {e}"))?;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            anyhow::Ok((conn, listener))
        })?;
        remember_tunnel(self.rt.handle(), self.id(), remote, &conn);
        let local = listener.local_addr()?;
        remember_link(local, &conn, &self.passeurs);
        self.rt.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok((send, recv)) = conn.open_bi().await else {
                    break;
                };
                tokio::spawn(pipe(tcp, send, recv, conn.clone()));
            }
        });
        Ok(local)
    }

    pub fn id(&self) -> [u8; 32] {
        *self.ep.id().as_bytes()
    }

    /// (v450) Ferme ce nœud proprement : ses connexions sont refermées, l'autre bout l'apprend
    /// tout de suite (un nœud simplement lâché ne dit rien : l'autre bout attend un délai).
    /// Puis il s'en va. Attend une demi-seconde au plus : à appeler hors du fil des images.
    pub fn close(self) {
        let ep = self.ep.clone();
        let _ = self.rt.block_on(async move {
            tokio::time::timeout(Duration::from_millis(500), ep.close()).await
        });
    }

    /// (v320) Adresse IPv4 publique de ce nœud, telle que la voient les serveurs d'iroh
    /// (nœud avec transport IP seulement), attendue `wait` au plus : de quoi annoncer un
    /// passeur sans joueur depuis un serveur, qui n'a pas de box à interroger.
    pub fn public_ipv4(&self, wait: Duration) -> Option<std::net::Ipv4Addr> {
        let start = std::time::Instant::now();
        loop {
            let found = self.ep.addr().addrs.iter().find_map(|a| match a {
                iroh::TransportAddr::Ip(SocketAddr::V4(s)) if is_public_v4(*s.ip()) => {
                    Some(*s.ip())
                }
                _ => None,
            });
            if found.is_some() || start.elapsed() >= wait {
                return found;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    /// Rend le relais local `local` joignable par ce nœud. Chaque connexion commence
    /// par un préambule ([`preamble`]) qui donne au relais la vraie adresse du joueur
    /// distant : sans lui, tout le monde arriverait de 127.0.0.1.
    pub fn serve(&self, local: SocketAddr) {
        // (v352) Les connexions sont reçues par `accept_all`.
        *self.local.lock().unwrap() = Some(local);
        // (v485) Ses joueurs peuvent y prendre la voie iroh (`voie`).
        voie::serving(self.id());
    }

    /// (v508) Rend le serveur du dépôt `local` (TCP, sur cette machine) joignable par ce nœud
    /// (`DEPOT_ALPN`) : chaque flux y arrive précédé des 32 octets du nœud de qui se connecte.
    pub fn serve_depot(&self, local: SocketAddr) {
        *self.depot.lock().unwrap() = Some(local);
    }

    /// (v508) Tunnel vers le dépôt du nœud `remote` (`DEPOT_ALPN`), s'il répond dans `wait` :
    /// une adresse de cette machine où se connecter en TCP comme au dépôt lui-même (il parle
    /// comme un relais Nostr, en WebSocket). À ouvrir depuis un nœud anonyme : le dépôt ne
    /// voit alors pas l'adresse de qui s'y connecte (`depot_tunnel`).
    pub fn tunnel_depot(&self, remote: [u8; 32], wait: Duration) -> Result<SocketAddr> {
        Ok(self.tunnel_depot_alive(remote, wait)?.0)
    }

    /// (v508) Comme `tunnel_depot`, et vrai tant que le tunnel tient.
    fn tunnel_depot_alive(
        &self,
        remote: [u8; 32],
        wait: Duration,
    ) -> Result<(SocketAddr, Arc<std::sync::atomic::AtomicBool>)> {
        let id = iroh::EndpointId::from_bytes(&remote).map_err(|e| anyhow!("{e}"))?;
        let addr: iroh::EndpointAddr = id.into();
        let ep = self.ep.clone();
        let (conn, listener) = self.rt.block_on(async move {
            let conn = tokio::time::timeout(wait, ep.connect(addr, DEPOT_ALPN))
                .await
                .map_err(|_| anyhow!("le dépôt ne répond pas"))?
                .map_err(|e| anyhow!("dépôt : {e}"))?;
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            anyhow::Ok((conn, listener))
        })?;
        watch_sent(self.id(), remote, &conn);
        let local = listener.local_addr()?;
        let alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let up = alive.clone();
        self.rt.spawn(async move {
            loop {
                tokio::select! {
                    a = listener.accept() => {
                        let Ok((tcp, _)) = a else { break };
                        let Ok((send, recv)) = conn.open_bi().await else { break };
                        tokio::spawn(pipe(tcp, send, recv, conn.clone()));
                    }
                    _ = conn.closed() => break,
                }
            }
            up.store(false, std::sync::atomic::Ordering::Relaxed);
        });
        Ok((local, alive))
    }

    /// (v320) Tunnel vers le nœud `remote` qui ne s'ouvre que par une route de passeurs, et
    /// seulement si c'est elle qu'iroh choisit : le lien d'un joueur avec le relais du monde,
    /// une fois entré par les serveurs d'iroh (c'est par ce premier lien que la route est
    /// demandée). Rien d'ouvert sinon.
    ///
    /// À ouvrir depuis un nœud qui n'a encore aucune connexion vers `remote` : iroh fait
    /// partir une nouvelle connexion par le chemin déjà choisi vers ce nœud, et n'ajoute
    /// jamais celui des passeurs à une connexion ouverte.
    pub fn tunnel_by_passeurs(&self, remote: [u8; 32], wait: Duration) -> Result<SocketAddr> {
        let id = iroh::EndpointId::from_bytes(&remote).map_err(|e| anyhow!("{e}"))?;
        let ep = self.ep.clone();
        let passeurs = self.passeurs.clone();
        // (Une route d'un tunnel fermé, gardée d'avant, n'est plus bonne.)
        minelib_net::fast::forget_route(remote);
        let (conn, listener, route) = self.rt.block_on(async move {
            let route = passeur::ask(&passeurs, remote)
                .await
                .ok_or_else(|| anyhow!("pas de route par des passeurs"))?;
            let addr = iroh::EndpointAddr::from_parts(
                id,
                [iroh::TransportAddr::Custom(passeur::addr(route))],
            );
            let conn = match tokio::time::timeout(wait, ep.connect(addr, ALPN)).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => {
                    passeurs.drop_route(route);
                    return Err(anyhow!("par les passeurs : {e}"));
                }
                Err(_) => {
                    passeurs.drop_route(route);
                    return Err(anyhow!("par les passeurs : délai dépassé"));
                }
            };
            // Le chemin en service doit être celui des passeurs (ni un serveur d'iroh, ni un
            // lien direct).
            let start = std::time::Instant::now();
            loop {
                let on = {
                    let paths = conn.paths();
                    let selected = paths.iter().find(|p| p.is_selected()).map(|p| {
                        !p.is_relay() && !p.is_ip()
                    });
                    selected
                };
                match on {
                    Some(true) => break,
                    Some(false) => {
                        conn.close(0u32.into(), b"pas par les passeurs");
                        passeurs.drop_route(route);
                        return Err(anyhow!("iroh a choisi un autre chemin que les passeurs"));
                    }
                    None if start.elapsed() > Duration::from_secs(2) => {
                        conn.close(0u32.into(), b"pas par les passeurs");
                        passeurs.drop_route(route);
                        return Err(anyhow!("aucun chemin choisi"));
                    }
                    None => tokio::time::sleep(Duration::from_millis(20)).await,
                }
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            anyhow::Ok((conn, listener, route))
        })?;
        remember_tunnel(self.rt.handle(), self.id(), remote, &conn);
        log::info!("tunnel : lien vers le relais ouvert par des passeurs");
        let local = listener.local_addr()?;
        remember_link(local, &conn, &self.passeurs);
        self.rt
            .spawn(passeur::keep(self.passeurs.clone(), remote, route, conn.clone()));
        self.rt.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok((send, recv)) = conn.open_bi().await else {
                    break;
                };
                tokio::spawn(pipe(tcp, send, recv, conn.clone()));
            }
        });
        Ok(local)
    }

    /// (v449) Liaison directe ami par ami : tunnel vers le nœud à part `remote` d'un ami, qui
    /// ne s'ouvre que si le chemin choisi est direct (ni serveur relais d'iroh, ni
    /// passeur) dans le temps `wait`. Rien d'ouvert sinon : le lien d'avant reste.
    pub fn tunnel_direct(&self, remote: [u8; 32], wait: Duration) -> Result<SocketAddr> {
        let id = iroh::EndpointId::from_bytes(&remote).map_err(|e| anyhow!("{e}"))?;
        let ep = self.ep.clone();
        let (conn, listener) = self.rt.block_on(async move {
            let start = std::time::Instant::now();
            let conn = match tokio::time::timeout(wait, ep.connect(id, ALPN)).await {
                Ok(Ok(c)) => c,
                Ok(Err(e)) => return Err(anyhow!("liaison directe : {e}")),
                Err(_) => return Err(anyhow!("liaison directe : délai dépassé")),
            };
            // Le chemin en service doit être direct : iroh entre par son serveur relais,
            // puis perce. On lui laisse le temps qui reste.
            loop {
                let direct = conn
                    .paths()
                    .iter()
                    .find(|p| p.is_selected())
                    .is_some_and(|p| p.is_ip());
                // (Un nœud qui ne nous attend pas referme juste après l'entrée : on lui laisse
                // le temps de le dire avant de tenir le lien pour bon.)
                if conn.close_reason().is_some() {
                    return Err(anyhow!("liaison directe : refusée"));
                }
                if direct && start.elapsed() > Duration::from_millis(300) {
                    break;
                }
                if start.elapsed() > wait {
                    conn.close(0u32.into(), b"pas en direct");
                    return Err(anyhow!("liaison directe : pas de chemin direct"));
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
            anyhow::Ok((conn, listener))
        })?;
        remember_tunnel(self.rt.handle(), self.id(), remote, &conn);
        log::info!("tunnel : liaison directe ouverte avec un ami");
        let local = listener.local_addr()?;
        remember_link(local, &conn, &self.passeurs);
        self.rt.spawn(async move {
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok((send, recv)) = conn.open_bi().await else {
                    break;
                };
                tokio::spawn(pipe(tcp, send, recv, conn.clone()));
            }
        });
        Ok(local)
    }

    /// Tunnel vers le relais du nœud `remote` : renvoie une adresse locale où se
    /// connecter en TCP comme à un relais ordinaire.
    pub fn tunnel(&self, remote: [u8; 32]) -> Result<SocketAddr> {
        let id = iroh::EndpointId::from_bytes(&remote).map_err(|e| anyhow!("{e}"))?;
        self.tunnel_to(id.into(), remote)
    }

    fn tunnel_to(&self, id: iroh::EndpointAddr, remote: [u8; 32]) -> Result<SocketAddr> {
        let listener = self
            .rt
            .block_on(tokio::net::TcpListener::bind("127.0.0.1:0"))?;
        let addr = listener.local_addr()?;
        let ep = self.ep.clone();
        let passeurs = self.passeurs.clone();
        self.rt.spawn(async move {
            // (v301) Une route par des passeurs est demandée au relais du monde ; si elle
            // vient à temps, le tunnel y passe. Sinon, comme avant : en direct ou par les
            // serveurs relais d'iroh.
            let route = passeur::ask(&passeurs, remote).await;
            let id = match route {
                Some(r) => {
                    let mut addrs: Vec<iroh::TransportAddr> = id.addrs.iter().cloned().collect();
                    addrs.push(iroh::TransportAddr::Custom(passeur::addr(r)));
                    iroh::EndpointAddr::from_parts(id.id, addrs)
                }
                None => id,
            };
            let conn =
                match tokio::time::timeout(Duration::from_secs(20), ep.connect(id, ALPN)).await {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        log::warn!("connexion au relais distant : {e}");
                        return;
                    }
                    Err(_) => {
                        log::warn!("connexion au relais distant : délai dépassé");
                        return;
                    }
                };
            remember_tunnel(
                &tokio::runtime::Handle::current(),
                *ep.id().as_bytes(),
                remote,
                &conn,
            );
            remember_link(addr, &conn, &passeurs);
            // (Journal : ni adresse ni nœud, seulement par où passe le tunnel.)
            match route {
                Some(r) => {
                    log::info!("tunnel : ouvert, avec une route par des passeurs");
                    tokio::spawn(passeur::keep(passeurs, remote, r, conn.clone()));
                }
                None => log::info!(
                    "tunnel : ouvert sans passeur (en direct, ou par les serveurs relais d'iroh)"
                ),
            }
            while let Ok((tcp, _)) = listener.accept().await {
                let Ok((send, recv)) = conn.open_bi().await else {
                    break;
                };
                tokio::spawn(pipe(tcp, send, recv, conn.clone()));
            }
        });
        Ok(addr)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v352) Le préambule porte le nœud du bout ; le relais en retire qui il est (adresse
    /// ou « iroh:… ») tel qu'avant, et le nœud à part.
    #[test]
    fn the_preamble_carries_the_node_at_the_end() {
        let node = [0xab; 32];
        let p = preamble_from("203.0.113.7", &node);
        let who = String::from_utf8(p[5..].to_vec()).unwrap();
        assert_eq!(p[4] as usize, who.len());
        assert_eq!(split_node(&who), ("203.0.113.7", Some(node)));
        assert_eq!(
            split_node("iroh:0102030405060708"),
            ("iroh:0102030405060708", None)
        );
        assert_eq!(split_node("a b"), ("a b", None));
    }

    /// (v347) Ce que le tunnel écrit par les serveurs relais d'iroh est compté, tout et dans
    /// l'ordre ; par un autre chemin, rien n'est compté.
    #[test]
    fn the_tunnel_counts_what_goes_by_iroh_servers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| i as u8).collect();
        for slow in [false, true] {
            let t0 = std::time::Instant::now();
            let bucket = std::sync::Mutex::new(debit::Bucket::new(t0));
            let got = rt.block_on(async {
                let (mut game, tunnel_in) = tokio::io::duplex(1 << 20);
                let (tunnel_out, mut far) = tokio::io::duplex(1 << 20);
                let writer = async {
                    game.write_all(&data).await.unwrap();
                    drop(game);
                };
                let copier = copy_up(
                    tunnel_in,
                    tunnel_out,
                    || slow,
                    |n| {
                        bucket.lock().unwrap().note(n, None, t0);
                    },
                );
                let reader = async {
                    let mut got = Vec::new();
                    far.read_to_end(&mut got).await.unwrap();
                    got
                };
                let (_, copied, got) = tokio::join!(writer, copier, reader);
                copied.unwrap();
                got
            });
            assert!(got == data, "tout arrive, dans l'ordre");
            let report = bucket.lock().unwrap().report(t0 + Duration::from_secs(11));
            if slow {
                // 300 Ko d'un coup : bien au-delà de 100 Ko/s, sauf la réserve.
                let r = report.expect("compté");
                assert!(r.line(&[]).contains("Ko de trop"), "{r:?}");
            } else {
                assert!(report.is_none());
            }
        }
    }

    fn ad(n: u8, since: u64) -> Ad {
        Ad {
            node: [n; 32],
            noise: [n; 32],
            name: format!("relais {n}"),
            since,
            seen: now(),
        }
    }

    /// (v279) Les relais écrits un par ligne se relisent ; une ligne fausse est ignorée, et
    /// la liste officielle compilée dans le jeu se lit sans erreur.
    /// (v327) Nos serveurs relais : la liste compilée se lit (adresses seulement), et seuls
    /// ceux qui répondent à `/ping` sont gardés.
    #[test]
    fn our_relay_servers_are_kept_only_when_they_answer() {
        let urls = parse_relay_urls(
            "# commentaire\n\nhttps://a.example/\n  http://127.0.0.1:9  \npas une adresse\n",
        );
        assert_eq!(urls, vec!["https://a.example", "http://127.0.0.1:9"]);
        assert!(own_relay_urls().iter().all(|u| u.starts_with("http")));
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let up = format!("http://{}", l.local_addr().unwrap());
        std::thread::spawn(move || {
            use std::io::{BufRead, BufReader, Write};
            for c in l.incoming().flatten() {
                let mut r = BufReader::new(c.try_clone().unwrap());
                let mut line = String::new();
                let _ = r.read_line(&mut line);
                loop {
                    let mut h = String::new();
                    if r.read_line(&mut h).unwrap_or(0) == 0 || h.trim().is_empty() {
                        break;
                    }
                }
                let mut c = c;
                let status = if line.starts_with("GET /ping ") { "200 OK" } else { "404 Not Found" };
                let _ = write!(c, "HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
            }
        });
        let down = "http://127.0.0.1:1".to_string();
        let got = reachable_relays(&[down, up.clone()], Duration::from_secs(2));
        assert_eq!(got, vec![up]);
    }

    /// (v297, v301) Un hôte n'est jamais joint en direct de lui-même, même quand sa box est
    /// ouverte (il porte alors ses tunnels comme passeur). (v449) Ni sur demande : l'option
    /// « Liens directs » est retirée, la liaison directe se règle ami par ami.
    #[test]
    fn a_host_is_never_direct_whatever_the_old_option_says() {
        set_hosts_direct(None);
        assert!(!host_direct(false) && !host_direct(true));
        // (v449) Même demandé : l'option est retirée, la liaison directe est ami par ami.
        set_hosts_direct(Some(true));
        assert!(!host_direct(false) && !host_direct(true));
        set_hosts_direct(Some(false));
        assert!(!host_direct(false) && !host_direct(true));
        set_hosts_direct(None);
    }

    /// (v320) Seule une adresse joignable de partout sert à annoncer un passeur.
    #[test]
    fn only_a_public_ipv4_is_announced() {
        for (ip, public) in [
            ("203.0.113.7", false),
            ("192.168.1.10", false),
            ("10.0.0.1", false),
            ("100.72.1.1", false),
            ("127.0.0.1", false),
            ("169.254.0.1", false),
            ("82.65.10.3", true),
            ("141.147.20.9", true),
        ] {
            assert_eq!(is_public_v4(ip.parse().unwrap()), public, "{ip}");
        }
    }

    #[test]
    fn relays_written_one_per_line_read_back() {
        let ad = |n: u8, name: &str| Ad {
            node: [n; 32],
            noise: [n + 1; 32],
            name: name.into(),
            since: 0,
            seen: 0,
        };
        let text = format_relays(&[ad(1, "Relais de Paris"), ad(7, "")]);
        let extra = format!("# commentaire\n\n{text}trop court abc nom\n");
        let back = parse_relays(&extra);
        assert_eq!(back.len(), 2);
        assert_eq!((back[0].node, back[0].noise), ([1; 32], [2; 32]));
        assert_eq!(back[0].name, "Relais de Paris");
        assert_eq!((back[1].node, back[1].name.as_str()), ([7; 32], ""));
        for a in official() {
            assert_ne!(a.node, a.noise);
        }
    }

    /// (v345) Une invitation de passeurs se relit : le secret et le relais qui l'a donnée.
    #[test]
    fn a_passeur_invitation_reads_back() {
        let relay = Ad {
            node: [4; 32],
            noise: [9; 32],
            name: "Relais de Viendax".into(),
            since: 0,
            seen: 0,
        };
        let secret = [0xa5u8; 16];
        let text = invitation(&secret, &relay);
        assert_eq!(text.lines().count(), 1, "une seule ligne : {text}");
        let (s, ad) = parse_invitation(&format!("  {text}\n")).unwrap();
        assert_eq!(s, secret);
        assert_eq!((ad.node, ad.noise), ([4; 32], [9; 32]));
        assert_eq!(ad.name, "Relais de Viendax");
        assert!(parse_invitation("abc 0101").is_none());
        assert!(parse_invitation(&text[..40]).is_none(), "relais manquant");
    }

    #[test]
    fn the_oldest_relay_comes_first_and_the_list_fits_the_dht() {
        let mut list = Vec::new();
        for n in 0..10u8 {
            let bytes = upsert(list.clone(), ad(n, 1000 - n as u64));
            assert!(bytes.len() <= 1000);
            list = decode_ads(&bytes);
        }
        assert!(list.len() <= MAX_ADS);
        assert_eq!(list[0].node, [9; 32], "le plus ancien d'abord");
        // Un relais oublié depuis longtemps disparaît.
        let mut old = ad(42, 1);
        old.seen = 0;
        let bytes = postcard::to_allocvec(&vec![old]).unwrap();
        assert!(decode_ads(&bytes).is_empty());
    }

    /// Un petit relais TCP local qui renvoie ce qu'il reçoit (après le préambule du tunnel).
    fn echo() -> SocketAddr {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = server.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = server.accept() {
                std::thread::spawn(move || {
                    let mut head = [0u8; 5];
                    if s.read_exact(&mut head).is_err() {
                        return;
                    }
                    let mut who = vec![0u8; head[4] as usize];
                    let _ = s.read_exact(&mut who);
                    // (v337) `MINELIB_ESSAI_SENS=retour` : à chaque petite demande (5 octets),
                    // une réponse de `MINELIB_ESSAI_OCTETS` (l'hôte envoie beaucoup, reçoit
                    // peu : le relais du monde tenu par le jeu de l'hôte). Sinon, l'écho.
                    let back = std::env::var("MINELIB_ESSAI_SENS").is_ok_and(|v| v == "retour");
                    let size: usize = std::env::var("MINELIB_ESSAI_OCTETS")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5)
                        .clamp(5, 1200);
                    // Taille des demandes en sens « retour » (`MINELIB_ESSAI_DEMANDE`, 5 sans
                    // la variable) : les entrées des joueurs vers l'hôte.
                    let ask: usize = std::env::var("MINELIB_ESSAI_DEMANDE")
                        .ok()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(5)
                        .clamp(5, 1200);
                    let mut b = [0u8; 5];
                    // (Le premier, « debut », revient tel quel.)
                    let mut first = true;
                    let mut rest = vec![0u8; ask - 5];
                    while s.read_exact(&mut b).is_ok() {
                        let ok = if back && size > 5 && !std::mem::take(&mut first) {
                            if s.read_exact(&mut rest).is_err() {
                                break;
                            }
                            let mut m = vec![0u8; size];
                            m[..5].copy_from_slice(&b);
                            s.write_all(&m)
                        } else {
                            s.write_all(&b)
                        };
                        if ok.is_err() {
                            break;
                        }
                    }
                });
            }
        });
        local
    }

    fn said_back(c: &mut std::net::TcpStream, what: &[u8; 5]) -> bool {
        use std::io::{Read, Write};
        let mut back = [0u8; 5];
        c.write_all(what).is_ok() && c.read_exact(&mut back).is_ok() && &back == what
    }

    /// (v317) Les essais qui passent par l'état commun du réseau (passeurs connus, veille)
    /// vont l'un après l'autre.
    fn serial() -> std::sync::MutexGuard<'static, ()> {
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        SERIAL.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// (v465) Moins d'accusés de réception : un hôte pousse 128 mises à jour par seconde à un
    /// invité qui lui envoie 64 entrées par seconde (comme une partie). Avant, l'hôte accusait
    /// réception d'une entrée sur deux ; maintenant, bien moins. Toutes les mises à jour
    /// arrivent. (Compté en accusés, pas en paquets : sur une machine chargée, les mises à
    /// jour se regroupent dans moins de paquets.) (v504) Sans la retenue des accusés, qui les
    /// fait partir un peu plus tôt dans les mises à jour (plus d'accusés, presque aucun seul :
    /// `the_host_acks_ride_in_its_updates`) : ici, le réglage de QUIC seul.
    #[test]
    fn fewer_acks_go_out_on_their_own() {
        use std::io::{Read, Write};
        use std::sync::atomic::Ordering::Relaxed;
        let _serial = serial();
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                ACKS_AS_BEFORE.store(false, Relaxed);
                ack_hold_off(false);
            }
        }
        let _back = Back;
        ack_hold_off(true);
        let net = LocalNet::new();
        // Ce que l'hôte a envoyé jusqu'ici : paquets, et accusés de réception.
        let sent = |host: [u8; 32]| -> (u64, u64) {
            let (mut packets, mut acks) = (0, 0);
            for (node, weak) in SENT.lock().unwrap().conns() {
                let Some(conn) = weak.upgrade() else { continue };
                if node != host {
                    continue;
                }
                for p in conn.paths().iter() {
                    let st = p.stats();
                    packets += st.udp_tx.datagrams;
                    acks += st.frame_tx.acks + st.frame_tx.path_acks;
                }
            }
            (packets, acks)
        };
        // Pendant les 1,5 dernières secondes (la connexion ouverte et lancée) : paquets et
        // accusés envoyés par l'hôte ; et toutes les mises à jour reçues.
        let run = |avant: bool| -> (u64, u64, usize) {
            ACKS_AS_BEFORE.store(avant, Relaxed);
            ack_hold_off(true);
            let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let at = server.local_addr().unwrap();
            std::thread::spawn(move || {
                let Ok((mut s, _)) = server.accept() else { return };
                let mut head = [0u8; 5];
                if s.read_exact(&mut head).is_err() {
                    return;
                }
                let mut who = vec![0u8; head[4] as usize];
                let _ = s.read_exact(&mut who);
                let _ = s.set_nodelay(true);
                let mut inputs = s.try_clone().unwrap();
                std::thread::spawn(move || {
                    let mut b = [0u8; 4096];
                    while inputs.read(&mut b).is_ok_and(|n| n > 0) {}
                });
                let t = std::time::Instant::now();
                for n in 0..256u32 {
                    let due = Duration::from_secs_f64(f64::from(n) / 128.0);
                    if let Some(w) = due.checked_sub(t.elapsed()) {
                        std::thread::sleep(w);
                    }
                    if s.write_all(&[n as u8; 62]).is_err() {
                        return;
                    }
                }
            });
            let host = Node::start_local(&net).unwrap();
            host.serve(at);
            let guest = Node::start_local(&net).unwrap();
            let t = guest.tunnel(host.id()).unwrap();
            let mut c = std::net::TcpStream::connect(t).unwrap();
            c.set_nodelay(true).unwrap();
            c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
            let mut back = c.try_clone().unwrap();
            let reader = std::thread::spawn(move || {
                let mut b = [0u8; 62];
                let mut n = 0;
                while n < 256 && back.read_exact(&mut b).is_ok() {
                    n += 1;
                }
                n
            });
            let t0 = std::time::Instant::now();
            let mut from = (0, 0);
            for n in 0..128u32 {
                let due = Duration::from_secs_f64(f64::from(n) / 64.0);
                if let Some(w) = due.checked_sub(t0.elapsed()) {
                    std::thread::sleep(w);
                }
                if n == 32 {
                    from = sent(host.id());
                }
                c.write_all(&[7u8; 40]).unwrap();
            }
            let got = reader.join().unwrap();
            let to = sent(host.id());
            drop(c);
            (to.0 - from.0, to.1 - from.1, got)
        };
        let (p0, a0, got0) = run(true);
        let (p1, a1, got1) = run(false);
        assert_eq!((got0, got1), (256, 256), "toutes les mises à jour arrivent");
        eprintln!("accusés : avant {p0} paquets dont {a0} accusés ; maintenant {p1} dont {a1}");
        assert!(a0 >= 30, "avant, un accusé pour une ou deux entrées : {a0}");
        // (Ici, l'aller-retour est nul : le délai est ramené à 25 ms. Par les serveurs d'iroh,
        // moins encore.)
        assert!(a1 * 3 < a0 * 2, "avant {a0} accusés, maintenant {a1}");
    }

    /// (v485) La voie iroh : des datagrammes dans la connexion du tunnel d'un joueur vers le
    /// relais d'un PC, dans les deux sens, chacun sous le nœud qui l'envoie (celui que la
    /// connexion prouve) ; un message trop long ne part pas ; rien n'est pris qui n'est pas
    /// demandé.
    #[test]
    fn the_iroh_way_carries_datagrams_in_the_tunnel_connection() {
        use std::io::Read;
        let _serial = serial();
        let net = LocalNet::new();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = server.accept() {
                std::thread::spawn(move || {
                    let mut b = [0u8; 4096];
                    while s.read(&mut b).is_ok_and(|n| n > 0) {}
                });
            }
        });
        let host = Node::start_local(&net).unwrap();
        host.serve(at);
        assert!(voie::serving_nodes().contains(&host.id()));
        let guest = Node::start_local(&net).unwrap();
        let (h, g) = (host.id(), guest.id());
        assert!(!voie::open(h), "pas encore de connexion");
        let t = guest.tunnel_checked(h, Duration::from_secs(10)).unwrap();
        let _c = std::net::TcpStream::connect(t).unwrap();
        let until = |what: &str, f: &dyn Fn() -> bool| {
            let t0 = std::time::Instant::now();
            while !f() {
                assert!(t0.elapsed() < Duration::from_secs(10), "{what}");
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        until("les deux bouts ont la connexion", &|| {
            voie::open(h) && voie::open(g)
        });
        let got = |from: [u8; 32], tag: u8| -> Vec<Vec<u8>> {
            let t0 = std::time::Instant::now();
            loop {
                let v = voie::take(&|_, r, d| *r == from && d.first() == Some(&tag));
                if !v.is_empty() || t0.elapsed() > Duration::from_secs(5) {
                    return v.into_iter().map(|(_, d)| d).collect();
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        // De l'invité vers l'hôte, puis de l'hôte vers l'invité.
        assert!(voie::send(h, b"\xd1entrees"));
        assert_eq!(got(g, 0xd1), vec![b"\xd1entrees".to_vec()]);
        assert!(voie::send(g, b"\xd2etat"));
        assert_eq!(got(h, 0xd2), vec![b"\xd2etat".to_vec()]);
        // Ce qui n'est pas demandé reste dans la boîte ; un message trop long ne part pas.
        assert!(voie::send(h, b"\xd3autre"));
        std::thread::sleep(Duration::from_millis(300));
        assert!(voie::take(&|_, r, d| *r == g && d.first() == Some(&0xd4)).is_empty());
        assert_eq!(got(g, 0xd3).len(), 1);
        assert!(!voie::send(h, &vec![0u8; voie::MAX + 1]));
        assert!(!voie::send([9; 32], b"\xd1"), "personne");
    }

    /// (v504) Le QUIC d'iroh est notre copie (`vendor/noq-proto`, où les accusés de réception
    /// partent dans les mises à jour), et la seule : si iroh passait à une autre version de
    /// noq-proto, `set_ack_hold` réglerait une copie que plus personne n'utilise.
    #[test]
    fn the_quic_library_is_our_copy() {
        let lock = std::fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.lock"),
        )
        .unwrap();
        let copies: Vec<&str> = lock
            .split("[[package]]")
            .filter(|p| p.contains("\nname = \"noq-proto\"\n"))
            .collect();
        assert_eq!(copies.len(), 1, "une seule version de noq-proto : {copies:?}");
        assert!(
            !copies[0].contains("source ="),
            "celle de vendor/, pas celle de crates.io : {}",
            copies[0]
        );
    }

    /// (v504) Les accusés de réception de l'hôte partent dans ses mises à jour : un hôte
    /// envoie 128 mises à jour par seconde par la voie iroh à un invité qui lui envoie 64
    /// entrées par seconde (comme une partie). Sans la retenue (comme avant la v504), presque
    /// chaque accusé part dans un paquet à lui, des deux côtés ; avec, presque aucun. De même
    /// quand l'hôte n'envoie que 43 mises à jour par seconde (une toutes les 23 ms, plus que
    /// les 16 ms de `ACK_HOLD` : la retenue suit l'écart entre deux paquets). Toutes les mises
    /// à jour et toutes les entrées arrivent.
    #[test]
    fn the_host_acks_ride_in_its_updates() {
        use std::io::Read;
        let _serial = serial();
        struct Back;
        impl Drop for Back {
            fn drop(&mut self) {
                ack_hold_off(false);
            }
        }
        let _back = Back;
        let net = LocalNet::new();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let at = server.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = server.accept() {
                std::thread::spawn(move || {
                    let mut b = [0u8; 4096];
                    while s.read(&mut b).is_ok_and(|n| n > 0) {}
                });
            }
        });
        let host = Node::start_local(&net).unwrap();
        host.serve(at);
        let guest = Node::start_local(&net).unwrap();
        let (h, g) = (host.id(), guest.id());
        let t = guest.tunnel_checked(h, Duration::from_secs(10)).unwrap();
        let _c = std::net::TcpStream::connect(t).unwrap();
        let t0 = std::time::Instant::now();
        while !(voie::open(h) && voie::open(g)) {
            assert!(t0.elapsed() < Duration::from_secs(10), "les deux bouts ont la connexion");
            std::thread::sleep(Duration::from_millis(10));
        }
        // Les paquets partis sans datagramme ni morceau de flux (des accusés seuls).
        let alone = |a: (u64, u64, u64, u64), b: (u64, u64, u64, u64)| {
            (b.0 - a.0).saturating_sub((b.2 - a.2) + (b.3 - a.3))
        };
        // 2,5 s d'échanges, une mise à jour tous les `every` pas de 1/128 s ; pendant les 2
        // dernières : ces paquets de l'hôte et de l'invité ; et ce qui est arrivé de part et
        // d'autre.
        let run = |off: bool, every: u32| -> (u64, u64, usize, usize) {
            ack_hold_off(off);
            let start = std::time::Instant::now();
            let mut from = None;
            let (mut updates, mut inputs) = (0, 0);
            for tick in 0..320u32 {
                let due = Duration::from_secs_f64(f64::from(tick) / 128.0);
                if let Some(w) = due.checked_sub(start.elapsed()) {
                    std::thread::sleep(w);
                }
                // (Redit à chaque pas : un autre essai qui lance un nœud le règle aussi.)
                ack_hold_off(off);
                if tick == 64 {
                    from = Some((voie::sent_by(h), voie::sent_by(g)));
                }
                if tick % every == 0 {
                    assert!(voie::send_from(h, g, b"\xd5une mise a jour de quarante octets...."));
                }
                if tick % 2 == 0 {
                    assert!(voie::send_from(g, h, b"\xd6des entrees"));
                }
                // (Pris au fur et à mesure, comme le jeu : la boîte ne garde pas longtemps.)
                updates += voie::take(&|l, r, d| *l == g && *r == h && d[0] == 0xd5).len();
                inputs += voie::take(&|l, r, d| *l == h && *r == g && d[0] == 0xd6).len();
            }
            let (hb, gb) = (voie::sent_by(h), voie::sent_by(g));
            let end = std::time::Instant::now() + Duration::from_secs(2);
            let n = 320_usize.div_ceil(every as usize);
            while (updates < n || inputs < 160) && std::time::Instant::now() < end {
                updates += voie::take(&|l, r, d| *l == g && *r == h && d[0] == 0xd5).len();
                inputs += voie::take(&|l, r, d| *l == h && *r == g && d[0] == 0xd6).len();
                std::thread::sleep(Duration::from_millis(5));
            }
            let (ha, ga) = from.unwrap();
            (alone(ha, hb), alone(ga, gb), updates, inputs)
        };
        for every in [1, 3] {
            let (h0, g0, u0, i0) = run(true, every);
            let (h1, g1, u1, i1) = run(false, every);
            eprintln!(
                "{} mises à jour par seconde, accusés seuls en 2 s : l'hôte {h0}, l'invité {g0} \
                 sans la retenue ; {h1} et {g1} avec",
                (128.0 / f64::from(every)).round()
            );
            let n = 320_usize.div_ceil(every as usize);
            assert_eq!((u0, i0, u1, i1), (n, 160, n, 160), "tout arrive");
            // (Ici l'aller-retour est nul : un accusé dû toutes les 25 à 31 ms, des deux côtés.)
            assert!(h0 >= 30 && g0 >= 30, "sans la retenue : {h0} et {g0}");
            assert!(h1 * 4 < h0, "l'hôte : avant {h0}, maintenant {h1}");
            assert!(g1 * 4 < g0, "l'invité : avant {g0}, maintenant {g1}");
        }
    }

    /// (v317) Un jeu en veille au fond d'un pays n'a plus de lien avec le relais du monde.
    /// Un tunnel doit s'ouvrir (une région de plus en vue) : au lieu de prendre d'office
    /// les serveurs d'iroh, il demande au jeu de revenir au relais du monde, attend sa
    /// route et passe par le passeur. Hors veille, ou si ce relais n'avait pas de passeur,
    /// rien n'attend.
    #[test]
    fn a_tunnel_opened_while_dozing_brings_the_game_back_for_a_route() {
        use minelib_net::fast;
        assert!(passeur::wait_for_relay(true, true));
        assert!(!passeur::wait_for_relay(false, true), "hors veille : pas d'attente");
        assert!(!passeur::wait_for_relay(true, false), "relais sans passeur");
        let _serial = serial();
        let host = Node::start_offline().unwrap();
        host.serve(echo());
        let guest = Node::start_offline().unwrap();
        let (tx, _probes) = std::sync::mpsc::channel();
        let p = fast::Passeur::start(0, tx).unwrap();
        // Le relais du monde avait des passeurs ; puis le jeu s'est endormi.
        fast::note_passeurs();
        std::thread::sleep(Duration::from_millis(3100));
        assert!(!fast::passeurs_known() && fast::passeurs_lately());
        fast::set_dozing(true);
        // Le jeu : prié de revenir, il revient ; le relais du monde donne alors la route.
        let hid = host.id();
        let game = std::thread::spawn(move || {
            let t = std::time::Instant::now();
            while !fast::take_route_wanted() {
                assert!(t.elapsed() < Duration::from_secs(5), "retour jamais demandé");
                std::thread::sleep(Duration::from_millis(5));
            }
            std::thread::sleep(Duration::from_millis(300));
            give(hid, 0x53, &[&p]);
            p
        });
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        assert!(said_back(&mut c, b"salut"), "le tunnel ne passe pas");
        let p = game.join().unwrap();
        assert!(p.carried() > 0, "le tunnel n'est pas passé par le passeur");
        assert_eq!(node_direct(host.id()), Some(true));
        fast::set_dozing(false);
        assert!(!fast::take_route_wanted(), "la veille finie, plus rien n'attend");
        drop(c);
        drop(guest);
    }

    /// Une route par ces passeurs, donnée aux deux bouts comme le fait le relais du monde.
    fn give(node: [u8; 32], route: u64, passeurs: &[&minelib_net::fast::Passeur]) {
        use minelib_net::fast::{tunnel_given, TunnelRoute, Via};
        minelib_net::fast::note_passeurs();
        let vias: Vec<Via> = passeurs
            .iter()
            .map(|p| {
                let seal = [p.port() as u8; 32];
                p.set_lot(route, &[(route, seal)]);
                Via {
                    addr: SocketAddr::from(([127, 0, 0, 1], p.port())),
                    seal,
                }
            })
            .collect();
        for host in [true, false] {
            let r = TunnelRoute {
                node,
                route,
                host,
                vias: vias.clone(),
                turn: None,
            };
            tunnel_given(r, false);
        }
    }

    /// (v301) Sans aucun serveur d'iroh et sans adresse directe, un tunnel passe par un
    /// passeur : les deux nœuds ne se joignent que par lui, et le lien compte comme
    /// rapide (pas de débit limité par un tiers).
    #[test]
    fn a_tunnel_goes_through_a_passeur_without_any_server() {
        let _serial = serial();
        let host = Node::start_offline().unwrap();
        host.serve(echo());
        let guest = Node::start_offline().unwrap();
        let (tx, _probes) = std::sync::mpsc::channel();
        let p = minelib_net::fast::Passeur::start(0, tx).unwrap();
        give(host.id(), 0x51, &[&p]);
        assert_eq!(host.passeurs().routes(), 1, "la route de l'hôte est ouverte");
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        assert!(said_back(&mut c, b"salut"));
        // Un gros envoi : bien plus d'un paquet, dans les deux sens.
        for i in 0..2000u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
        assert!(p.carried() > 20, "le passeur a porté {} paquets", p.carried());
        assert_eq!(node_direct(host.id()), Some(true));
        // Les numéros de route ne sont pas des adresses du nœud : iroh, qui publie les
        // adresses d'un nœud, n'en sait rien.
        for n in [&host, &guest] {
            assert_eq!(n.passeurs().routes(), 1);
            let known = n.ep.addr();
            assert!(known
                .addrs
                .iter()
                .all(|a| !matches!(a, iroh::TransportAddr::Custom(_))));
        }
        // Le tunnel fermé, le joueur rend sa route.
        drop(c);
        drop(guest);
    }

    /// (v329) Une route par un serveur TURN, donnée aux deux bouts comme le fait le relais
    /// du monde : chacun reçoit l'adresse relayée de l'autre, après les passeurs `passeurs`.
    fn give_turn(host: &Node, guest: &Node, route: u64, passeurs: &[&minelib_net::fast::Passeur]) {
        use minelib_net::fast::{tunnel_given, TunnelRoute, Via};
        minelib_net::fast::note_passeurs();
        let vias: Vec<Via> = passeurs
            .iter()
            .map(|p| {
                let seal = [p.port() as u8; 32];
                p.set_lot(route, &[(route, seal)]);
                Via {
                    addr: SocketAddr::from(([127, 0, 0, 1], p.port())),
                    seal,
                }
            })
            .collect();
        let relayed = |n: &Node| Via {
            addr: SocketAddr::V4(n.passeurs().turn_addr().expect("adresse relayée")),
            seal: [0x77; 32],
        };
        // (L'hôte reçoit l'adresse du joueur, le joueur celle de l'hôte.)
        for (is_host, other) in [(true, guest), (false, host)] {
            let r = TunnelRoute {
                node: host.id(),
                route,
                host: is_host,
                vias: vias.clone(),
                turn: Some(relayed(other)),
            };
            tunnel_given(r, false);
        }
    }

    /// Deux nœuds sans serveur d'iroh ni adresse directe, chacun avec une adresse chez le
    /// serveur TURN `server`.
    fn turn_nodes(server: &turn::essai::MiniTurn) -> (Node, Node) {
        let host = Node::start_offline().unwrap();
        host.serve(echo());
        let guest = Node::start_offline().unwrap();
        for n in [&host, &guest] {
            n.passeurs().start_turn(vec![server.source()]);
        }
        let t = std::time::Instant::now();
        while host.passeurs().turn_addr().is_none() || guest.passeurs().turn_addr().is_none() {
            assert!(t.elapsed() < Duration::from_secs(10), "pas d'adresse relayée");
            std::thread::sleep(Duration::from_millis(10));
        }
        (host, guest)
    }

    /// (v329) Sans passeur, sans serveur d'iroh et sans adresse directe, un tunnel passe par
    /// un serveur TURN : chaque bout envoie à l'adresse relayée de l'autre par la sienne, et
    /// ni l'un ni l'autre ne voit l'adresse de l'autre. L'adresse relayée de chaque nœud est
    /// tenue prête pour le relais (`fast::turn_addr`), et oubliée quand le nœud s'en va.
    #[test]
    fn a_tunnel_goes_through_a_turn_server_without_any_passeur() {
        let _serial = serial();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let server = turn::essai::MiniTurn::start(rt.handle());
        let (host, guest) = turn_nodes(&server);
        assert_eq!(
            minelib_net::fast::turn_addr(host.id()),
            host.passeurs().turn_addr()
        );
        give_turn(&host, &guest, 0x61, &[]);
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        assert!(said_back(&mut c, b"salut"));
        for i in 0..1000u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
        assert!(guest.passeurs().via_turn(0x61));
        // (v341) Ce que la construction regarde pour passer à 128 positions par seconde.
        assert_eq!(node_on_turn(host.id()), Some(true));
        assert_eq!(node_on_turn([9; 32]), None, "pas de tunnel vers lui");
        let (sent, received) = guest.passeurs().turn_counts();
        assert!(sent > 20 && received > 20, "{sent} envoyés, {received} reçus");
        let carried = server.relayed.load(std::sync::atomic::Ordering::Relaxed);
        assert!(carried > 40, "le serveur TURN a porté {carried} paquets");
        assert_eq!(node_direct(host.id()), Some(true));
        drop(c);
        let gid = guest.id();
        drop(guest);
        assert_eq!(minelib_net::fast::turn_addr(gid), None);
    }

    /// (v329) Une route a un passeur et un saut TURN : elle passe par le passeur (le TURN de
    /// Cloudflare compte ce qu'il porte) ; le passeur tombe, le tunnel continue par TURN sans
    /// se refermer.
    #[test]
    fn a_tunnel_moves_to_turn_when_its_passeur_falls() {
        let _serial = serial();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let server = turn::essai::MiniTurn::start(rt.handle());
        let (host, guest) = turn_nodes(&server);
        let (tx, _probes) = std::sync::mpsc::channel();
        let p = minelib_net::fast::Passeur::start(0, tx).unwrap();
        give_turn(&host, &guest, 0x62, &[&p]);
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(25))).unwrap();
        assert!(said_back(&mut c, b"avant"));
        for i in 0..100u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
        assert!(!guest.passeurs().via_turn(0x62), "le passeur d'abord");
        assert!(p.carried() > 20);
        p.clear();
        let fell = std::time::Instant::now();
        assert!(said_back(&mut c, b"apres"), "le tunnel s'est refermé");
        eprintln!("TUNNEL : reprise par TURN en {:?}", fell.elapsed());
        assert!(fell.elapsed() < Duration::from_secs(12));
        assert!(guest.passeurs().via_turn(0x62));
        for i in 0..200u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
        // (v331) Le passeur porte de nouveau la route : on y revient, sans attendre que TURN
        // se taise (il compte dans le quota du mois).
        let seal = [p.port() as u8; 32];
        p.set_lot(0x62, &[(0x62, seal)]);
        let back = std::time::Instant::now();
        while guest.passeurs().via_turn(0x62) || host.passeurs().via_turn(0x62) {
            assert!(
                back.elapsed() < Duration::from_secs(15),
                "toujours par TURN"
            );
            assert!(said_back(&mut c, b"retou"));
            std::thread::sleep(Duration::from_millis(50));
        }
        eprintln!("TUNNEL : retour au passeur en {:?}", back.elapsed());
        let (sent, _) = guest.passeurs().turn_counts();
        for i in 0..200u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
        let (after, _) = guest.passeurs().turn_counts();
        assert!(
            after - sent < 30,
            "{} paquets encore par TURN",
            after - sent
        );
    }

    /// (v331) La voie rapide d'une partie FPS passe par les mêmes clients TURN que les
    /// tunnels des nœuds du jeu : chaque bout envoie par son adresse relayée à celle de
    /// l'autre, et ce qui revient est remis à la voie rapide ou au tunnel selon la route.
    #[test]
    fn the_fast_way_of_a_fps_game_shares_the_turn_clients_with_the_tunnels() {
        use minelib_net::fast::{Endpoint, TurnPair, Way, TO_GUEST, TO_HOST};
        let _serial = serial();
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let server = turn::essai::MiniTurn::start(rt.handle());
        let (host, guest) = turn_nodes(&server);
        give_turn(&host, &guest, 0x64, &[]);
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        assert!(said_back(&mut c, b"tunne"));
        let (ha, ga) = (
            host.passeurs().turn_addr().unwrap(),
            guest.passeurs().turn_addr().unwrap(),
        );
        let (gtx, grx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (htx, hrx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (gtx, htx) = (std::sync::Mutex::new(gtx), std::sync::Mutex::new(htx));
        let g_end = Endpoint::start(
            TO_HOST,
            Box::new(move |_, m| {
                let _ = gtx.lock().unwrap().send(m);
            }),
        )
        .unwrap();
        let h_end = Endpoint::start(
            TO_GUEST,
            Box::new(move |_, m| {
                let _ = htx.lock().unwrap().send(m);
            }),
        )
        .unwrap();
        let way = |peer, mine, other| Way {
            peer,
            route: 0x65,
            key: [9; 32],
            vias: Vec::new(),
            turn: Some(TurnPair { mine, peer: other }),
        };
        g_end.set_ways(vec![way(0, ga, ha)]);
        h_end.set_ways(vec![way(3, ha, ga)]);
        let start = std::time::Instant::now();
        while !(g_end.open(0) && h_end.open(3)) {
            assert!(
                start.elapsed() < Duration::from_secs(10),
                "voie rapide fermée"
            );
            g_end.send_all(0, b"bonjour");
            std::thread::sleep(Duration::from_millis(20));
        }
        while hrx.try_recv().is_ok() {}
        for i in 0..300u16 {
            assert!(h_end.send_one(3, &i.to_le_bytes()));
            assert!(g_end.send_all(0, &i.to_le_bytes()));
            if i % 50 == 0 {
                assert!(said_back(&mut c, &[i as u8; 5]), "le tunnel passe toujours");
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        let count = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| {
            let mut n = 0;
            while rx.recv_timeout(Duration::from_millis(500)).is_ok() {
                n += 1;
            }
            n
        };
        let (to_guest, to_host) = (count(&grx), count(&hrx));
        eprintln!("VOIE RAPIDE PAR TURN : {to_guest}/300 vers l'invité, {to_host}/300 vers l'hôte");
        assert!(to_guest >= 290 && to_host >= 290);
        assert!(h_end.paths(3)[0].rtt_ms.is_some(), "aller-retour mesuré");
        assert!(said_back(&mut c, b"fin!!"));
    }

    /// (v332) Essai réel, sur ton PC : `MINELIB_TURN_ESSAI` donne la source (l'adresse du
    /// Worker, ou `turn:hôte:port utilisateur motdepasse`). La voie rapide d'une partie FPS
    /// entre deux nœuds de ce PC, par le vrai serveur TURN : 256 positions par seconde dans
    /// un sens et 256 entrées dans l'autre pendant 5 secondes, à la taille d'une partie à
    /// 10 ; ce qui arrive, et l'aller-retour mesuré de bout en bout.
    #[test]
    #[ignore = "serveur TURN réel (MINELIB_TURN_ESSAI)"]
    fn a_fps_fast_way_through_a_real_turn_server() {
        use minelib_net::fast::{Endpoint, TurnPair, Way, TO_GUEST, TO_HOST};
        let src = std::env::var("MINELIB_TURN_ESSAI").expect("MINELIB_TURN_ESSAI");
        let sources = turn::parse_sources(&src);
        let _serial = serial();
        let (host, guest) = (
            Node::start_offline().unwrap(),
            Node::start_offline().unwrap(),
        );
        for n in [&host, &guest] {
            n.passeurs().start_turn(sources.clone());
        }
        let t = std::time::Instant::now();
        while host.passeurs().turn_addr().is_none() || guest.passeurs().turn_addr().is_none() {
            assert!(
                t.elapsed() < Duration::from_secs(30),
                "pas d'adresse relayée"
            );
            std::thread::sleep(Duration::from_millis(50));
        }
        let (ha, ga) = (
            host.passeurs().turn_addr().unwrap(),
            guest.passeurs().turn_addr().unwrap(),
        );
        eprintln!("TURN : adresses relayées {ha} (hôte) et {ga} (invité)");
        let (gtx, grx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (htx, hrx) = std::sync::mpsc::channel::<Vec<u8>>();
        let (gtx, htx) = (std::sync::Mutex::new(gtx), std::sync::Mutex::new(htx));
        let g_end = Endpoint::start(
            TO_HOST,
            Box::new(move |_, m| {
                let _ = gtx.lock().unwrap().send(m);
            }),
        )
        .unwrap();
        let h_end = Endpoint::start(
            TO_GUEST,
            Box::new(move |_, m| {
                let _ = htx.lock().unwrap().send(m);
            }),
        )
        .unwrap();
        let (route, key): (u64, [u8; 32]) = (rand::random(), rand::random());
        let way = |peer, mine, other| Way {
            peer,
            route,
            key,
            vias: Vec::new(),
            turn: Some(TurnPair { mine, peer: other }),
        };
        g_end.set_ways(vec![way(0, ga, ha)]);
        h_end.set_ways(vec![way(3, ha, ga)]);
        let t = std::time::Instant::now();
        while !(g_end.open(0) && h_end.open(3)) {
            assert!(t.elapsed() < Duration::from_secs(15), "voie rapide fermée");
            g_end.send_all(0, b"bonjour");
            std::thread::sleep(Duration::from_millis(20));
        }
        while grx.try_recv().is_ok() {}
        while hrx.try_recv().is_ok() {}
        // Positions (249 octets, comme pour 9 joueurs vus) et entrées (66 octets).
        let n = 256 * 5;
        let start = std::time::Instant::now();
        for i in 0..n {
            let mut pos = vec![0xEEu8; 249];
            pos[..4].copy_from_slice(&(i as u32).to_le_bytes());
            assert!(h_end.send_one(3, &pos) || !h_end.open(3));
            g_end.send_all(0, &[0xDDu8; 66]);
            let due = start + Duration::from_micros(3906 * (i + 1));
            if let Some(w) = due.checked_duration_since(std::time::Instant::now()) {
                std::thread::sleep(w);
            }
        }
        let count = |rx: &std::sync::mpsc::Receiver<Vec<u8>>| {
            let mut got = 0u64;
            while rx.recv_timeout(Duration::from_millis(500)).is_ok() {
                got += 1;
            }
            got
        };
        let (to_guest, to_host) = (count(&grx), count(&hrx));
        let rtt = h_end.paths(3)[0].rtt_ms.unwrap_or(f32::NAN);
        let (sent, received) = guest.passeurs().turn_counts();
        eprintln!(
            "TURN RÉEL (voie rapide FPS) : {to_guest}/{n} positions vers l'invité, \
             {to_host}/{n} entrées vers l'hôte, aller-retour {rtt:.1} ms ; client de l'invité : \
             {sent} paquets envoyés, {received} reçus"
        );
        assert!(to_guest * 100 >= n * 95 && to_host * 100 >= n * 95);
    }

    /// (v301) Le premier passeur d'un tunnel tombe : le tunnel continue par le second,
    /// sans se refermer.
    #[test]
    fn a_tunnel_moves_to_its_second_passeur_when_the_first_falls() {
        let _serial = serial();
        let host = Node::start_offline().unwrap();
        host.serve(echo());
        let guest = Node::start_offline().unwrap();
        let (tx, _probes) = std::sync::mpsc::channel();
        let first = minelib_net::fast::Passeur::start(0, tx.clone()).unwrap();
        let second = minelib_net::fast::Passeur::start(0, tx).unwrap();
        give(host.id(), 0x52, &[&first, &second]);
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(25))).unwrap();
        assert!(said_back(&mut c, b"avant"));
        let at = SocketAddr::from(([127, 0, 0, 1], first.port()));
        assert_eq!(guest.passeurs().via(0x52), Some(at));
        // Le premier ne porte plus rien.
        first.clear();
        let fell = std::time::Instant::now();
        assert!(said_back(&mut c, b"apres"), "le tunnel s'est refermé");
        let took = fell.elapsed();
        eprintln!("TUNNEL : reprise par le second passeur en {took:?}");
        assert!(took < Duration::from_secs(12), "reprise en {took:?}");
        let at = SocketAddr::from(([127, 0, 0, 1], second.port()));
        assert_eq!(guest.passeurs().via(0x52), Some(at));
        for i in 0..200u32 {
            assert!(said_back(&mut c, &[i as u8; 5]), "envoi {i}");
        }
    }

    /// Chemins de la connexion `i` de ce programme vers `remote` : (chemin employé par
    /// un serveur relais d'iroh ?, tous les chemins).
    fn paths_of(remote: [u8; 32], i: usize) -> (Option<bool>, Vec<String>) {
        let t = TUNNELS.lock().unwrap();
        let Some((_, c)) = t.iter().filter(|(n, _)| *n == remote).nth(i) else {
            return (None, Vec::new());
        };
        let paths = c.paths();
        let kinds = paths
            .iter()
            .map(|p| {
                let k = match p.remote_addr() {
                    iroh::TransportAddr::Ip(_) => "direct",
                    iroh::TransportAddr::Custom(_) => "passeur",
                    _ => "serveur d'iroh",
                };
                format!("{k}{}", if p.is_selected() { " (employé)" } else { "" })
            })
            .collect();
        (
            paths.iter().find(|p| p.is_selected()).map(|p| p.is_relay()),
            kinds,
        )
    }

    /// (v304) Sur le vrai réseau (serveurs relais et DNS d'iroh) : un hôte anonyme est
    /// joint par les serveurs d'iroh quand il n'y a pas de route ; avec une route par un
    /// passeur, le tunnel passe par le passeur et garde les serveurs d'iroh en secours ;
    /// le passeur tombé, le tunnel continue par eux sans se refermer.
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_a_passeur_route_is_taken_and_iroh_servers_stay_as_a_fallback() {
        let host = Node::start_private().unwrap();
        host.serve(echo());
        // (Le temps que l'hôte soit annoncé chez les serveurs d'iroh.)
        std::thread::sleep(Duration::from_secs(4));
        // 1. Sans route.
        let first = Node::start().unwrap();
        let at = std::time::Instant::now();
        let t = first.tunnel(host.id()).unwrap();
        let mut c1 = std::net::TcpStream::connect(t).unwrap();
        c1.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
        assert!(said_back(&mut c1, b"sans1"), "pas de tunnel par les serveurs d'iroh");
        eprintln!("RESEAU 1 : sans route, ouvert en {:?}", at.elapsed());
        std::thread::sleep(Duration::from_secs(2));
        let (relay, paths) = paths_of(host.id(), 0);
        eprintln!("RESEAU 1 : chemins {paths:?}");
        assert_eq!(relay, Some(true), "un hôte anonyme joint autrement que par un serveur");
        let at = std::time::Instant::now();
        for i in 0..200u32 {
            assert!(said_back(&mut c1, &[i as u8; 5]));
        }
        eprintln!("RESEAU 1 : 200 allers-retours en {:?}", at.elapsed());
        // 2. Avec une route par un passeur.
        let (tx, _probes) = std::sync::mpsc::channel();
        let p = minelib_net::fast::Passeur::start(0, tx).unwrap();
        give(host.id(), 0x91, &[&p]);
        let second = Node::start().unwrap();
        let at = std::time::Instant::now();
        let t = second.tunnel(host.id()).unwrap();
        let mut c2 = std::net::TcpStream::connect(t).unwrap();
        c2.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
        assert!(said_back(&mut c2, b"avec2"), "pas de tunnel avec une route");
        eprintln!("RESEAU 2 : avec une route, ouvert en {:?}", at.elapsed());
        let mut seen = (None, Vec::new());
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(500));
            assert!(said_back(&mut c2, b"encor"));
            seen = paths_of(host.id(), 1);
            if seen.0 == Some(false) && seen.1.len() >= 2 {
                break;
            }
        }
        eprintln!("RESEAU 2 : chemins {:?}", seen.1);
        assert_eq!(seen.0, Some(false), "le tunnel n'emploie pas le passeur");
        assert!(seen.1.iter().any(|k| k.starts_with("passeur (employé)")));
        let before = p.carried();
        let at = std::time::Instant::now();
        for i in 0..200u32 {
            assert!(said_back(&mut c2, &[i as u8; 5]));
        }
        eprintln!(
            "RESEAU 2 : 200 allers-retours en {:?}, {} paquets par le passeur",
            at.elapsed(),
            p.carried() - before
        );
        assert!(p.carried() - before >= 200);
        let backup = seen.1.iter().any(|k| k.starts_with("serveur d'iroh"));
        eprintln!("RESEAU 2 : serveurs d'iroh gardés en secours : {backup}");
        // 3. Le passeur tombe.
        p.clear();
        let at = std::time::Instant::now();
        assert!(said_back(&mut c2, b"apres"), "le tunnel s'est refermé");
        eprintln!("RESEAU 3 : passeur tombé, reprise en {:?}", at.elapsed());
        std::thread::sleep(Duration::from_secs(3));
        assert!(said_back(&mut c2, b"suite"));
        let (relay, paths) = paths_of(host.id(), 1);
        eprintln!("RESEAU 3 : chemins {paths:?}");
        assert_eq!(relay, Some(true));
    }

    /// (v317) Sur le vrai réseau : débit d'un transfert par les serveurs relais d'iroh, les
    /// deux bouts sans transport IP (le cas de tout lien sans passeurs depuis la v313) :
    /// 2 Mo envoyés à un relais qui les compte et répond quand il a tout. C'est ce que
    /// coûte l'envoi d'un monde ou d'une carte par ce chemin.
    /// `cargo test -p minelib-p2p --lib -- --ignored --nocapture one_way`
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_one_way_two_megabytes() {
        use std::io::{Read, Write};
        const TOTAL: usize = 2_000_000;
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = server.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = server.accept() {
                std::thread::spawn(move || {
                    let mut head = [0u8; 5];
                    if s.read_exact(&mut head).is_err() {
                        return;
                    }
                    let mut who = vec![0u8; head[4] as usize];
                    let _ = s.read_exact(&mut who);
                    let mut buf = vec![0u8; 64 * 1024];
                    let mut got = 0usize;
                    while got < TOTAL {
                        match s.read(&mut buf) {
                            Ok(0) | Err(_) => return,
                            Ok(n) => got += n,
                        }
                    }
                    let _ = s.write_all(b"fini!");
                });
            }
        });
        let host = Node::start_private().unwrap();
        host.serve(local);
        std::thread::sleep(Duration::from_secs(4));
        let guest = Node::start_private().unwrap();
        let t = guest.tunnel(host.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(150))).unwrap();
        let chunk = vec![7u8; 10_000];
        let t0 = std::time::Instant::now();
        let mut sent = 0;
        while sent < TOTAL {
            c.write_all(&chunk).unwrap();
            sent += chunk.len();
        }
        let mut done = [0u8; 5];
        c.read_exact(&mut done).unwrap();
        let took = t0.elapsed();
        println!(
            "RESEAU UN SENS : {sent} octets reçus par l'hôte en {:.1} s ({:.0} Ko/s)",
            took.as_secs_f32(),
            sent as f32 / 1024.0 / took.as_secs_f32()
        );
        assert_eq!(&done, b"fini!");
    }

    /// (v308) Sur le vrai réseau : 256 messages par seconde et par joueur pendant 20 s
    /// vers un hôte anonyme, par les serveurs relais d'iroh (le cas sans passeur). Combien
    /// reviennent, en combien de temps : c'est ce que ces serveurs laissent passer d'un
    /// jeu. `MINELIB_ESSAI_JOUEURS` : nombre de joueurs en même temps (1 sans la variable,
    /// 4 au plus : ces serveurs sont partagés par tout le monde, on ne les charge pas pour
    /// voir quand ils cèdent), chacun avec son propre nœud ; l'hôte, lui, n'a qu'une
    /// connexion à son serveur.
    /// (v336) `MINELIB_ESSAI_PAR_S` (16 à 512, 256 sans la variable) et
    /// `MINELIB_ESSAI_OCTETS` (5 à 1200, 5 sans la variable) : la cadence et la taille des
    /// messages, pour faire passer ce qu'envoie l'hôte d'une partie FPS (128 par seconde de
    /// 260 octets en moyenne, en-têtes compris).
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_256_messages_a_second_through_iroh_servers() {
        use std::io::{Read, Write};
        let env = |k: &str, d: usize, lo: usize, hi: usize| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
                .clamp(lo, hi)
        };
        let players = env("MINELIB_ESSAI_JOUEURS", 1, 1, 4);
        let rate = env("MINELIB_ESSAI_PAR_S", 256, 16, 2048) as u32;
        let size = env("MINELIB_ESSAI_OCTETS", 5, 5, 1200);
        // (v337) Sens « retour » : le joueur envoie 5 octets, l'hôte répond `size`.
        let back = std::env::var("MINELIB_ESSAI_SENS").is_ok_and(|v| v == "retour");
        let ask = env("MINELIB_ESSAI_DEMANDE", 5, 5, 1200);
        let (up, down) = if back { (ask, size) } else { (size, size) };
        let host = Node::start_private().unwrap();
        host.serve(echo());
        std::thread::sleep(Duration::from_secs(4));
        let n_msgs: u32 = rate * 20;
        let remote = host.id();
        let runs: Vec<_> = (0..players)
            .map(|_| {
                std::thread::spawn(move || {
                    // (v313) `MINELIB_ESSAI_ANONYME` : le joueur aussi est sans transport
                    // IP (le cas de tous les jeux depuis la v313).
                    let guest = if std::env::var("MINELIB_ESSAI_ANONYME").is_ok() {
                        Node::start_private().unwrap()
                    } else {
                        Node::start().unwrap()
                    };
                    let t = guest.tunnel(remote).unwrap();
                    let mut c = std::net::TcpStream::connect(t).unwrap();
                    c.set_nodelay(true).unwrap();
                    c.set_read_timeout(Some(Duration::from_secs(60))).unwrap();
                    assert!(said_back(&mut c, b"debut"));
                    let mut back = c.try_clone().unwrap();
                    let started = std::time::Instant::now();
                    let reader = std::thread::spawn(move || {
                        // Chaque message porte son numéro : son temps d'aller-retour.
                        let mut times = Vec::with_capacity(n_msgs as usize);
                        let mut b = vec![0u8; down];
                        for _ in 0..n_msgs {
                            if back.read_exact(&mut b).is_err() {
                                break;
                            }
                            let n = u32::from_le_bytes([b[0], b[1], b[2], b[3]]);
                            let sent = Duration::from_secs_f64(f64::from(n) / f64::from(rate));
                            times.push(started.elapsed().saturating_sub(sent));
                        }
                        times
                    });
                    for n in 0..n_msgs {
                        let due = Duration::from_secs_f64(f64::from(n) / f64::from(rate));
                        if let Some(wait) = due.checked_sub(started.elapsed()) {
                            std::thread::sleep(wait);
                        }
                        let mut m = vec![0u8; up];
                        m[..4].copy_from_slice(&n.to_le_bytes());
                        if c.write_all(&m).is_err() {
                            break;
                        }
                    }
                    let times = reader.join().unwrap();
                    drop(guest);
                    (times, started.elapsed())
                })
            })
            .collect();
        let mut times = Vec::new();
        let mut longest = Duration::ZERO;
        for r in runs {
            let (t, took) = r.join().unwrap();
            times.extend(t);
            longest = longest.max(took);
        }
        let got = times.len();
        times.sort();
        let at = |q: f64| times.get(((got as f64 - 1.0) * q) as usize).copied().unwrap_or_default();
        eprintln!(
            "RESEAU {rate}/s, {up} o vers l'hôte, {down} o en retour : {players} joueur(s), {} messages envoyés, {got} revenus, \
             en {longest:?} au plus ; aller-retour médian {:?}, 95 % sous {:?}, pire {:?}",
            n_msgs as usize * players,
            at(0.5),
            at(0.95),
            at(1.0)
        );
        let (relay, paths) = paths_of(remote, 0);
        eprintln!("RESEAU : chemins {paths:?}");
        assert_eq!(relay, Some(true));
        assert_eq!(
            got,
            n_msgs as usize * players,
            "des messages ne sont pas revenus"
        );
    }

    /// (v452) Sur le vrai réseau : ce que l'hôte d'une partie envoie vraiment par les serveurs
    /// relais d'iroh, comparé à ce que le jeu en estimait. Un hôte anonyme pousse à chaque
    /// invité des messages à sa cadence (`MINELIB_ESSAI_CADENCES`, une par invité, 9 au plus :
    /// « 128,128,64 »), de `MINELIB_ESSAI_OCTETS` octets (62 sans la variable : une mise à
    /// jour moyenne d'une partie à 10) ; chaque invité lui envoie ses entrées
    /// (`MINELIB_ESSAI_ENTREES`, « 64x40 » sans la variable : 64 messages de 40 octets par
    /// seconde). `MINELIB_ESSAI_SECONDES` : 12 sans la variable, 20 au plus (ces serveurs sont
    /// partagés par tout le monde). Chaque seconde : le vrai compte (`iroh_load`) de l'hôte
    /// et des invités ; à la fin : le retard des messages au début et à la fin (un retard qui
    /// grandit : le serveur retient, la limite est passée), et ce que l'hôte a envoyé, par
    /// genre de paquet.
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_what_a_host_really_sends_through_iroh_servers() {
        use std::io::{Read, Write};
        static T0: OnceLock<std::time::Instant> = OnceLock::new();
        let t0 = *T0.get_or_init(std::time::Instant::now);
        let var = |k: &str, d: &str| std::env::var(k).unwrap_or_else(|_| d.to_string());
        let rates: Vec<u32> = var("MINELIB_ESSAI_CADENCES", "128")
            .split(',')
            .filter_map(|r| r.trim().parse().ok())
            .map(|r: u32| r.clamp(1, 512))
            .take(9)
            .collect();
        let size: usize = var("MINELIB_ESSAI_OCTETS", "62").parse().unwrap_or(62).clamp(12, 1200);
        let secs: u32 = var("MINELIB_ESSAI_SECONDES", "12").parse().unwrap_or(12).clamp(4, 20);
        // (v465) `MINELIB_ESSAI_ACCUSES=avant` : les accusés de réception d'avant (la mesure
        // « avant »).
        let avant = var("MINELIB_ESSAI_ACCUSES", "") == "avant";
        ACKS_AS_BEFORE.store(avant, std::sync::atomic::Ordering::Relaxed);
        eprintln!("RESEAU accusés de réception : {}", if avant { "comme avant" } else { "moins (v465)" });
        let (up_rate, up_size) = {
            let v = var("MINELIB_ESSAI_ENTREES", "64x40");
            let (r, s) = v.split_once('x').unwrap_or(("64", "40"));
            (
                r.parse::<u32>().unwrap_or(64).clamp(1, 512),
                s.parse::<usize>().unwrap_or(40).clamp(8, 1200),
            )
        };
        // L'hôte : à chaque connexion, ce que l'invité demande (cadence), poussé à l'heure.
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = server.local_addr().unwrap();
        std::thread::spawn(move || {
            while let Ok((mut s, _)) = server.accept() {
                std::thread::spawn(move || {
                    let mut head = [0u8; 5];
                    if s.read_exact(&mut head).is_err() {
                        return;
                    }
                    let mut who = vec![0u8; head[4] as usize];
                    let _ = s.read_exact(&mut who);
                    let mut ask = [0u8; 4];
                    if s.read_exact(&mut ask).is_err() {
                        return;
                    }
                    let rate = u32::from_le_bytes(ask);
                    let _ = s.set_nodelay(true);
                    let mut back = s.try_clone().unwrap();
                    // Ses entrées : lues et jetées.
                    std::thread::spawn(move || {
                        let mut b = [0u8; 4096];
                        while back.read(&mut b).is_ok_and(|n| n > 0) {}
                    });
                    let started = std::time::Instant::now();
                    for n in 0..rate * secs {
                        let due = Duration::from_secs_f64(f64::from(n) / f64::from(rate));
                        if let Some(wait) = due.checked_sub(started.elapsed()) {
                            std::thread::sleep(wait);
                        }
                        // Chaque message porte l'heure où il devait partir.
                        let at = (started + due).saturating_duration_since(t0).as_micros() as u64;
                        let mut m = vec![0u8; size];
                        m[..8].copy_from_slice(&at.to_le_bytes());
                        m[8..12].copy_from_slice(&n.to_le_bytes());
                        if s.write_all(&m).is_err() {
                            break;
                        }
                    }
                });
            }
        });
        let host = Node::start_private().unwrap();
        host.serve(local);
        std::thread::sleep(Duration::from_secs(4));
        let remote = host.id();
        let guests: Vec<Node> = rates.iter().map(|_| Node::start_private().unwrap()).collect();
        let tunnels: Vec<SocketAddr> = guests.iter().map(|g| g.tunnel(remote).unwrap()).collect();
        // Tous les liens ouverts avant de commencer (un octet de rien ne part : on attend le
        // chemin).
        let t = std::time::Instant::now();
        while TUNNELS.lock().unwrap().iter().filter(|(n, _)| *n == remote).count() < rates.len() {
            assert!(t.elapsed() < Duration::from_secs(40), "les liens ne s'ouvrent pas");
            std::thread::sleep(Duration::from_millis(100));
        }
        let runs: Vec<_> = rates
            .iter()
            .zip(&tunnels)
            .map(|(&rate, &t)| {
                std::thread::spawn(move || {
                    let mut c = std::net::TcpStream::connect(t).unwrap();
                    c.set_nodelay(true).unwrap();
                    c.set_read_timeout(Some(Duration::from_secs(30))).unwrap();
                    c.write_all(&rate.to_le_bytes()).unwrap();
                    let mut back = c.try_clone().unwrap();
                    let reader = std::thread::spawn(move || {
                        // (Numéro, retard) de chaque message reçu.
                        let mut late = Vec::with_capacity((rate * secs) as usize);
                        let mut b = vec![0u8; size];
                        for _ in 0..rate * secs {
                            if back.read_exact(&mut b).is_err() {
                                break;
                            }
                            let at = u64::from_le_bytes(b[..8].try_into().unwrap());
                            let n = u32::from_le_bytes(b[8..12].try_into().unwrap());
                            let now = t0.elapsed().as_micros() as u64;
                            late.push((n, Duration::from_micros(now.saturating_sub(at))));
                        }
                        late
                    });
                    let started = std::time::Instant::now();
                    for n in 0..up_rate * secs {
                        let due = Duration::from_secs_f64(f64::from(n) / f64::from(up_rate));
                        if let Some(wait) = due.checked_sub(started.elapsed()) {
                            std::thread::sleep(wait);
                        }
                        if c.write_all(&vec![7u8; up_size]).is_err() {
                            break;
                        }
                    }
                    reader.join().unwrap()
                })
            })
            .collect();
        // Chaque seconde : le vrai compte, côté hôte (ses liens vers les invités) et côté
        // invités (leurs liens vers l'hôte).
        let msgs: u32 = rates.iter().sum();
        let estimate = f64::from(msgs) * debit::cost(size);
        let mut seen = Vec::new();
        for s in 0..secs + 2 {
            std::thread::sleep(Duration::from_secs(1));
            // (Un compte par nœud d'ici : celui de l'hôte, et un par invité.)
            let loads = iroh_load();
            let down = loads.iter().find(|l| l.local == remote).map_or(0.0, |l| l.total);
            let up: f64 = loads.iter().filter(|l| l.local != remote).map(|l| l.total).sum();
            eprintln!(
                "RESEAU seconde {s} : l'hôte envoie {:.1} Ko/s par les serveurs d'iroh (estimé \
                 avant : {:.1}), les invités {:.1} en tout ; {} nœuds, {} liens de l'hôte par \
                 ces serveurs",
                down / 1000.0,
                estimate / 1000.0,
                up / 1000.0,
                loads.len(),
                loads.iter().find(|l| l.local == remote).map_or(0, |l| l.nodes.len()),
            );
            if s >= 2 && s < secs {
                seen.push(down);
            }
        }
        let mut late: Vec<(u32, u32, Duration)> = Vec::new();
        for (r, &rate) in runs.into_iter().zip(&rates) {
            late.extend(r.join().unwrap().into_iter().map(|(n, d)| (rate, n, d)));
        }
        // Le retard au début (2e et 3e secondes) et à la fin (les deux dernières).
        let part = |from: u32, to: u32| {
            let mut v: Vec<Duration> = late
                .iter()
                .filter(|(rate, n, _)| (from * rate..to * rate).contains(n))
                .map(|x| x.2)
                .collect();
            v.sort();
            let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q) as usize).copied().unwrap_or_default();
            (v.len(), at(0.5), at(0.95), at(1.0))
        };
        let (early, end) = (part(1, 3), part(secs - 2, secs));
        seen.sort_by(f64::total_cmp);
        let median = seen.get(seen.len() / 2).copied().unwrap_or_default();
        eprintln!(
            "RESEAU {rates:?} messages de {size} o par seconde vers {} invité(s), entrées \
             {up_rate}x{up_size} o, {secs} s : reçus {} sur {} ; l'hôte envoie {:.1} Ko/s \
             (médiane ; estimé avant {:.1}) ; retard au début (médian, 95 %, pire) {:?} {:?} \
             {:?} sur {} messages ; à la fin {:?} {:?} {:?} sur {}",
            rates.len(),
            late.len(),
            msgs * secs,
            median / 1000.0,
            estimate / 1000.0,
            early.1,
            early.2,
            early.3,
            early.0,
            end.1,
            end.2,
            end.3,
            end.0,
        );
        // Ce que les liens ont envoyé par ces serveurs, par genre : côté hôte, côté invités.
        let mut sums = [[0u64; 7]; 2];
        for (node, weak) in SENT.lock().unwrap().conns() {
            let Some(conn) = weak.upgrade() else { continue };
            let side = usize::from(node == remote);
            for p in conn.paths().iter().filter(|p| iroh_server(p.remote_addr())) {
                let st = p.stats();
                let f = st.frame_tx;
                for (k, v) in [
                    st.udp_tx.datagrams,
                    st.udp_tx.bytes,
                    st.sent_packets,
                    f.stream,
                    f.acks + f.path_acks,
                    f.ping,
                    st.udp_rx.datagrams,
                ]
                .into_iter()
                .enumerate()
                {
                    sums[side][k] += v;
                }
            }
        }
        for (side, s) in ["l'hôte", "les invités"].iter().zip(sums) {
            eprintln!(
                "RESEAU {side} : {} paquets partis ({} octets, {:.0} en moyenne), {} paquets \
                 QUIC, {} trames de flux, {} d'accusés, {} pings ; {} paquets reçus",
                s[0],
                s[1],
                s[1] as f64 / s[0].max(1) as f64,
                s[2],
                s[3],
                s[4],
                s[5],
                s[6],
            );
        }
        let (relay, paths) = paths_of(remote, 0);
        eprintln!("RESEAU : chemins {paths:?}");
        assert_eq!(relay, Some(true));
        drop(guests);
    }

    /// (v452) Sur le vrai réseau : le plan de l'hôte (`IrohPlan`) tient-il ce PC sous ce que
    /// les serveurs relais d'iroh laissent passer, sans retard ? Un hôte anonyme pousse à
    /// `MINELIB_ESSAI_INVITES` invités (9 sans la variable, 9 au plus) des mises à jour de
    /// `MINELIB_ESSAI_OCTETS` octets (62 sans la variable), 256 pas par seconde, chacun à la
    /// cadence que le plan lui donne ; le plan est refait chaque seconde avec le vrai compte
    /// (`iroh_load`), comme dans le jeu. Chaque invité envoie ses entrées comme le jeu : image
    /// par image (144 par seconde) si l'hôte lui envoie tout, regroupées (64 par seconde)
    /// sinon. `MINELIB_ESSAI_AUTRE` : à mi-parcours, l'hôte se met à envoyer autre chose à
    /// ses invités pendant 6 secondes (tant d'octets par seconde en tout : quelqu'un parle).
    /// `MINELIB_ESSAI_SECONDES` : 20 sans la variable, 30 au plus (ces serveurs sont partagés
    /// par tout le monde). Chaque seconde : les cadences, le vrai compte, le retard des mises
    /// à jour parties pendant cette seconde.
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_the_plan_keeps_a_host_under_what_iroh_servers_carry() {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
        static T0: OnceLock<std::time::Instant> = OnceLock::new();
        let t0 = *T0.get_or_init(std::time::Instant::now);
        let var = |k: &str, d: usize, lo: usize, hi: usize| {
            std::env::var(k)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(d)
                .clamp(lo, hi)
        };
        let n = var("MINELIB_ESSAI_INVITES", 9, 1, 9);
        let size = var("MINELIB_ESSAI_OCTETS", 62, 12, 1200);
        let secs = var("MINELIB_ESSAI_SECONDES", 20, 6, 45) as u32;
        let extra = var("MINELIB_ESSAI_AUTRE", 0, 0, 60_000) as u32;
        // (v497) `MINELIB_ESSAI_LIMITE` : la limite supposée du serveur relais au départ
        // (octets par seconde), à vérifier tout de suite ; sans la variable : celle que le jeu
        // connaît (123 Ko/s pour les serveurs de l'équipe d'iroh, pas de sonde avant dix
        // minutes).
        let supposed = var("MINELIB_ESSAI_LIMITE", 0, 0, 2_000_000);
        // (`MINELIB_ESSAI_ATTENTE` : mesures avant la première sonde, 0 sans la variable.)
        let wait = var("MINELIB_ESSAI_ATTENTE", 0, 0, 600) as u32;
        SENT.lock()
            .unwrap()
            .suppose((supposed > 0).then_some((supposed as f64, wait)));
        eprintln!(
            "RESEAU limite du serveur relais au départ : {}",
            if supposed > 0 {
                format!("supposée {:.0} Ko/s, à vérifier", supposed as f64 / 1000.0)
            } else {
                "celle que le jeu connaît".to_string()
            }
        );
        // (v465) `MINELIB_ESSAI_ACCUSES=avant` : les accusés de réception d'avant. (v485)
        // `=v465` : ceux de la v465.
        let accuses = std::env::var("MINELIB_ESSAI_ACCUSES").unwrap_or_default();
        let avant = accuses == "avant";
        ACKS_AS_BEFORE.store(avant, Ordering::Relaxed);
        ACKS_V465.store(accuses == "v465", Ordering::Relaxed);
        eprintln!(
            "RESEAU accusés de réception : {}",
            match accuses.as_str() {
                "avant" => "comme avant",
                "v465" => "comme la v465",
                _ => "un par aller-retour",
            }
        );
        // (v485) `MINELIB_ESSAI_VOIE=1` : comme le jeu avec la voie iroh (`voie`). Les mises à
        // jour en datagrammes, chacune seule, à son pas : `MINELIB_ESSAI_OCTETS` (positions) et
        // `MINELIB_ESSAI_OCTETS_ETAT` (un état complet sur deux), en-tête de la voie compris. Par
        // le tunnel, ce que le relais envoie d'autre à chaque invité, mesuré dans une partie
        // d'essai à 10 : deux états complets par seconde (`..._RELAIS` octets), 9 messages par
        // seconde de 40 octets (tirs, pas, le reste), le tableau des scores (290 octets, 0,6
        // fois par seconde) ; et au premier invité la copie du garant (`..._COPIE` octets, une
        // par seconde). Les entrées de chaque invité : par la voie 128 fois par seconde (30
        // octets), par le tunnel 16 fois (40 octets).
        let voie_on = std::env::var("MINELIB_ESSAI_VOIE").is_ok_and(|v| v == "1");
        // (v504) `MINELIB_ESSAI_RETENUE=0` : les accusés de réception partent seuls, comme
        // avant la v504 (sans la variable : dans les mises à jour).
        let held = std::env::var("MINELIB_ESSAI_RETENUE").map_or(true, |v| v != "0");
        ack_hold_off(!held);
        eprintln!(
            "RESEAU accusés de réception : {}",
            if held {
                "retenus pour partir dans les mises à jour (v504)"
            } else {
                "partent seuls (comme avant la v504)"
            }
        );
        let snap_size = var("MINELIB_ESSAI_OCTETS_ETAT", size, 8, 1100);
        let relay_copy = var("MINELIB_ESSAI_OCTETS_RELAIS", 72, 16, 1200);
        let guarantor = var("MINELIB_ESSAI_OCTETS_COPIE", 1650, 16, 60_000);
        // (v485) Par le tunnel, par seconde et par invité : `MINELIB_ESSAI_ETATS_RELAIS` états
        // complets (2 par défaut), `MINELIB_ESSAI_MESSAGES` dixièmes de message de 40 octets
        // (90 par défaut : 9 par seconde ; avec les tirs, pas, touches et éliminations dans les
        // datagrammes de la voie, il en reste 1,5 dans la partie d'essai).
        let states_per_s = var("MINELIB_ESSAI_ETATS_RELAIS", 2, 0, 16) as u32;
        let events_tenths = var("MINELIB_ESSAI_MESSAGES", 90, 0, 1000) as u32;
        // (v485) `MINELIB_ESSAI_ENTREES` : entrées par seconde de chaque invité par la voie
        // (128 comme le jeu). Les invités de l'essai sont sur cette machine : ce qu'ils
        // envoient passe par la même connexion que l'hôte (dans le jeu, chacun la sienne).
        let inputs_gap =
            Duration::from_micros(1_000_000 / var("MINELIB_ESSAI_ENTREES", 128, 1, 256) as u64);
        eprintln!(
            "RESEAU mises à jour : {}",
            if voie_on {
                format!(
                    "voie iroh, {size} et {snap_size} octets ; par le tunnel, états {relay_copy} \
                     octets, copie du garant {guarantor}"
                )
            } else {
                format!("par le tunnel, {size} octets")
            }
        );
        // (v485) Les nœuds (hôte, invités), connus des fils une fois lancés.
        type Nodes = ([u8; 32], Vec<[u8; 32]>);
        let nodes: Arc<OnceLock<Nodes>> = Arc::new(OnceLock::new());
        // La cadence de chaque invité (v475 : `k` mises à jour tous les 16 pas), et ce que
        // l'hôte envoie d'autre à chacun (octets par seconde).
        let every: Arc<Vec<AtomicU8>> =
            Arc::new((0..n).map(|_| AtomicU8::new(CADENCE_FULL)).collect());
        let other = Arc::new(AtomicU32::new(0));
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = server.local_addr().unwrap();
        {
            let (every, other, nodes) = (every.clone(), other.clone(), nodes.clone());
            std::thread::spawn(move || {
                while let Ok((mut s, _)) = server.accept() {
                    let (every, other, nodes) = (every.clone(), other.clone(), nodes.clone());
                    std::thread::spawn(move || {
                        let mut head = [0u8; 5];
                        if s.read_exact(&mut head).is_err() {
                            return;
                        }
                        let mut who = vec![0u8; head[4] as usize];
                        let _ = s.read_exact(&mut who);
                        let mut ask = [0u8; 4];
                        if s.read_exact(&mut ask).is_err() {
                            return;
                        }
                        let i = u32::from_le_bytes(ask) as usize;
                        let _ = s.set_nodelay(true);
                        let mut back = s.try_clone().unwrap();
                        // Ses entrées : lues et jetées.
                        std::thread::spawn(move || {
                            let mut b = [0u8; 4096];
                            while back.read(&mut b).is_ok_and(|n| n > 0) {}
                        });
                        let started = std::time::Instant::now();
                        for tick in 0..256 * secs {
                            let due = Duration::from_secs_f64(f64::from(tick) / 256.0);
                            if let Some(wait) = due.checked_sub(started.elapsed()) {
                                std::thread::sleep(wait);
                            }
                            // Autre chose (la voix) : 50 messages par seconde, marqués d'un
                            // pas impossible pour que l'invité ne les compte pas.
                            let o = other.load(Ordering::Relaxed) as usize;
                            if o > 0 && tick % 5 == 0 {
                                let len = (o / 50).max(size).max(16);
                                let mut m = vec![0u8; len];
                                m[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
                                m[12..16].copy_from_slice(&(len as u32).to_le_bytes());
                                if s.write_all(&m).is_err() {
                                    break;
                                }
                            }
                            // (v485) Par le tunnel, ce que le relais envoie d'autre (voir plus
                            // haut), marqué d'un pas impossible.
                            if voie_on {
                                let mut sizes = Vec::new();
                                if states_per_s > 0
                                    && tick % (256 / states_per_s) == 64 % (256 / states_per_s)
                                {
                                    sizes.push(relay_copy);
                                }
                                // (Un message de 40 octets aux pas où leur compte passe un entier.)
                                if events_tenths > 0
                                    && (tick + 1) * events_tenths / 2560
                                        != tick * events_tenths / 2560
                                {
                                    sizes.push(40);
                                }
                                if tick % 427 == 11 {
                                    sizes.push(290);
                                }
                                if i == 0 && tick % 256 == 7 {
                                    sizes.push(guarantor);
                                }
                                for len in sizes {
                                    let len = len.max(16);
                                    let mut c = vec![0u8; len];
                                    c[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
                                    c[12..16].copy_from_slice(&(len as u32).to_le_bytes());
                                    if s.write_all(&c).is_err() {
                                        return;
                                    }
                                }
                            }
                            let k = every[i].load(Ordering::Relaxed);
                            if !cadence_due(tick, k, 1) {
                                continue;
                            }
                            let snap = cadence_due(tick, k, 2);
                            // Chaque mise à jour porte l'heure où elle devait partir.
                            let at =
                                (started + due).saturating_duration_since(t0).as_micros() as u64;
                            if voie_on {
                                // (Par la voie : l'heure en µs sur 4 octets, le pas sur 4.)
                                let len = if snap { snap_size } else { size }.max(8);
                                let mut m = vec![0u8; len];
                                m[..4].copy_from_slice(&(at as u32).to_le_bytes());
                                m[4..8].copy_from_slice(&tick.to_le_bytes());
                                let (h, ids) = nodes.get().unwrap();
                                let _ = voie::send_from(*h, ids[i], &m);
                                continue;
                            }
                            let len = size.max(16);
                            let mut m = vec![0u8; len];
                            m[..8].copy_from_slice(&at.to_le_bytes());
                            m[8..12].copy_from_slice(&tick.to_le_bytes());
                            m[12..16].copy_from_slice(&(len as u32).to_le_bytes());
                            if s.write_all(&m).is_err() {
                                break;
                            }
                        }
                    });
                }
            });
        }
        let host = Node::start_private().unwrap();
        host.serve(local);
        std::thread::sleep(Duration::from_secs(4));
        let remote = host.id();
        let guests: Vec<Node> = (0..n).map(|_| Node::start_private().unwrap()).collect();
        let ids: Vec<[u8; 32]> = guests.iter().map(|g| g.id()).collect();
        let _ = nodes.set((remote, ids.clone()));
        // (v485) Les entrées reçues par la voie : prises et jetées, comme l'hôte du jeu.
        if voie_on {
            std::thread::spawn(move || loop {
                let _ = voie::take(&|l, _, _| *l == remote);
                std::thread::sleep(Duration::from_millis(5));
            });
        }
        let tunnels: Vec<SocketAddr> = guests.iter().map(|g| g.tunnel(remote).unwrap()).collect();
        let t = std::time::Instant::now();
        while TUNNELS.lock().unwrap().iter().filter(|(x, _)| *x == remote).count() < n {
            assert!(t.elapsed() < Duration::from_secs(40), "les liens ne s'ouvrent pas");
            std::thread::sleep(Duration::from_millis(100));
        }
        // Le plan, comme dans le jeu : les invités ont leur cadence avant leur première mise
        // à jour.
        let mut plan = IrohPlan::default();
        let entering: Vec<IrohGuest> = (0..n)
            .map(|i| IrohGuest {
                id: i as u64 + 1,
                rate: 0.0,
                asked: CADENCE_FULL,
                served: CADENCE_FULL,
                fine: true,
                light: voie_on,
            })
            .collect();
        plan.step(0.0, &entering, true);
        // (v485) `MINELIB_ESSAI_CADENCE=k` : tous à `k` mises à jour tous les 16 pas, sans le
        // plan (8 : 128 par seconde).
        let forced = std::env::var("MINELIB_ESSAI_CADENCE")
            .ok()
            .and_then(|v| v.parse::<u8>().ok())
            .map(|k| k.clamp(1, CADENCE_FULL));
        let cadence =
            |plan: &IrohPlan, i: usize| forced.unwrap_or_else(|| plan.cadence(i as u64 + 1));
        for (i, e) in every.iter().enumerate() {
            e.store(cadence(&plan, i), Ordering::Relaxed);
        }
        let tiers = |every: &[AtomicU8]| -> Vec<u32> {
            every.iter().map(|e| 16 * u32::from(e.load(Ordering::Relaxed))).collect()
        };
        eprintln!("RESEAU départ : cadences {:?}", tiers(&every));
        let runs: Vec<_> = tunnels
            .iter()
            .enumerate()
            .map(|(i, &t)| {
                let every = every.clone();
                let me = ids[i];
                std::thread::spawn(move || {
                    let mut c = std::net::TcpStream::connect(t).unwrap();
                    c.set_nodelay(true).unwrap();
                    c.set_read_timeout(Some(Duration::from_secs(40))).unwrap();
                    c.write_all(&(i as u32).to_le_bytes()).unwrap();
                    let mut back = c.try_clone().unwrap();
                    // (v485) Par la voie : les mises à jour arrivent en datagrammes.
                    let datagrams = voie_on.then(|| {
                        std::thread::spawn(move || {
                            let mut late = Vec::new();
                            let end = t0.elapsed() + Duration::from_secs(u64::from(secs) + 8);
                            while t0.elapsed() < end {
                                let got = voie::take(&|l, r, _| *l == me && *r == remote);
                                let now = t0.elapsed().as_micros() as u64;
                                for (_, d) in got {
                                    if d.len() < 8 {
                                        continue;
                                    }
                                    let at = u32::from_le_bytes(d[..4].try_into().unwrap());
                                    let tick = u32::from_le_bytes(d[4..8].try_into().unwrap());
                                    let gap = (now as u32).wrapping_sub(at);
                                    late.push((tick, Duration::from_micros(u64::from(gap))));
                                }
                                if late.last().is_some_and(|(t, _)| t + 16 >= 256 * secs) {
                                    break;
                                }
                                std::thread::sleep(Duration::from_micros(500));
                            }
                            late
                        })
                    });
                    let reader = std::thread::spawn(move || {
                        // (Pas, retard) de chaque mise à jour reçue.
                        let mut late = Vec::new();
                        let mut head = [0u8; 16];
                        let mut rest = vec![0u8; 2048];
                        while back.read_exact(&mut head).is_ok() {
                            let at = u64::from_le_bytes(head[..8].try_into().unwrap());
                            let tick = u32::from_le_bytes(head[8..12].try_into().unwrap());
                            let len = u32::from_le_bytes(head[12..16].try_into().unwrap()) as usize;
                            if back.read_exact(&mut rest[..len.saturating_sub(16).min(2048)]).is_err() {
                                break;
                            }
                            if tick == u32::MAX {
                                continue;
                            }
                            let now = t0.elapsed().as_micros() as u64;
                            late.push((tick, Duration::from_micros(now.saturating_sub(at))));
                            if tick + 16 >= 256 * secs {
                                break;
                            }
                        }
                        late
                    });
                    // Ses entrées : image par image (144 par seconde) si l'hôte envoie tout,
                    // regroupées (64 par seconde) sinon.
                    let started = std::time::Instant::now();
                    let mut last = Duration::ZERO;
                    for frame in 0..144 * secs {
                        let due = Duration::from_secs_f64(f64::from(frame) / 144.0);
                        if let Some(wait) = due.checked_sub(started.elapsed()) {
                            std::thread::sleep(wait);
                        }
                        if voie_on {
                            // Par la voie, 128 par seconde au plus (comme le jeu) ; par le
                            // tunnel, 16 par seconde.
                            if frame % 9 == 0 && c.write_all(&[7u8; 40]).is_err() {
                                break;
                            }
                            if due.saturating_sub(last) >= inputs_gap {
                                last = due;
                                let _ = voie::send_from(me, remote, &[7u8; 30]);
                            }
                            continue;
                        }
                        let grouped = every[i].load(Ordering::Relaxed) < CADENCE_FULL;
                        if grouped && due.saturating_sub(last) < Duration::from_micros(15_625) {
                            continue;
                        }
                        last = due;
                        if c.write_all(&[7u8; 40]).is_err() {
                            break;
                        }
                    }
                    match datagrams {
                        Some(d) => {
                            let _ = c.shutdown(std::net::Shutdown::Both);
                            let _ = reader.join();
                            d.join().unwrap()
                        }
                        None => reader.join().unwrap(),
                    }
                })
            })
            .collect();
        // Chaque seconde, comme le jeu : le vrai compte, puis le plan.
        // (Par seconde : les cadences, le vrai compte, ce qui part d'autre, la limite crue, ce
        // qu'on peut envoyer, ce que l'apprentissage a vu.)
        type Second = (Vec<u32>, f64, f64, f64, f64, Option<debit::Seen>);
        let mut seen: Vec<Second> = Vec::new();
        // (v485) Ce que l'hôte envoie, paquet par paquet (depuis la deuxième seconde).
        let mut sent0 = None;
        for s in 0..secs {
            std::thread::sleep(Duration::from_secs(1));
            if s == 1 {
                sent0 = Some((std::time::Instant::now(), voie::sent_by(remote)));
            }
            if extra > 0 {
                let on = (secs / 2..secs / 2 + 6).contains(&(s + 1));
                other.store(if on { extra / n as u32 } else { 0 }, Ordering::Relaxed);
            }
            let loads = iroh_load();
            let Some(l) = loads.iter().find(|l| l.local == remote) else {
                continue;
            };
            let measured: Vec<IrohGuest> = ids
                .iter()
                .enumerate()
                .filter_map(|(i, id)| {
                    let rate = l.nodes.iter().find(|(x, _)| x == id)?.1;
                    Some(IrohGuest {
                        id: i as u64 + 1,
                        rate,
                        asked: CADENCE_FULL,
                        served: every[i].load(Ordering::Relaxed),
                        fine: true,
                        light: voie_on,
                    })
                })
                .collect();
            let before = tiers(&every);
            // (v497) Comme le jeu : ce que le serveur laisse passer, appris ; et si quelqu'un
            // a moins que ce qu'il demande, sa limite peut être sondée plus haut.
            plan.set_usable(l.usable);
            plan.step(l.total, &measured, true);
            if plan.wants_more() {
                iroh_want(remote);
            }
            for (i, e) in every.iter().enumerate() {
                e.store(cadence(&plan, i), Ordering::Relaxed);
            }
            let view = SENT.lock().unwrap().last_seen(remote);
            seen.push((before, l.total, plan.other(), l.limit, l.usable, view));
        }
        let mut late: Vec<(u32, Duration)> = Vec::new();
        for r in runs {
            late.extend(r.join().unwrap());
        }
        for (s, (tiers, total, other, limit, usable, view)) in seen.iter().enumerate() {
            let s = s as u32;
            let mut v: Vec<Duration> = late
                .iter()
                .filter(|(tick, _)| (s * 256..(s + 1) * 256).contains(tick))
                .map(|x| x.1)
                .collect();
            v.sort();
            let at = |q: f64| v.get(((v.len() as f64 - 1.0) * q) as usize).copied().unwrap_or_default();
            // (v497) Ce que l'apprentissage a vu : liens jugés, franchement en retard, un peu
            // ou franchement, leur retard moyen (l'aller-retour de QUIC au-dessus du plus
            // court vu), et si le plan en voulait plus.
            let view = view.map_or_else(String::new, |m| {
                format!(
                    " ; liens {} dont {} en retard ({} un peu), +{:.0} ms{}",
                    m.links,
                    m.late,
                    m.soft,
                    m.excess * 1000.0,
                    if m.wanted { ", en veut plus" } else { "" }
                )
            });
            eprintln!(
                "RESEAU seconde {s} : cadences {tiers:?} ; l'hôte envoie {:.1} Ko/s par les \
                 serveurs d'iroh (dont {:.1} d'autre chose) ; limite crue {:.1}, à envoyer au \
                 plus {:.1}{view} ; {} mises à jour reçues, retard médian {:?}, 95 % sous {:?}, \
                 pire {:?}",
                total / 1000.0,
                other / 1000.0,
                limit / 1000.0,
                usable / 1000.0,
                v.len(),
                at(0.5),
                at(0.95),
                at(1.0),
            );
        }
        if let Some((t, a)) = sent0 {
            let b = voie::sent_by(remote);
            let d = t.elapsed().as_secs_f64();
            let per = |x: u64, y: u64| (y - x) as f64 / d;
            // (v504) Les paquets qui ne portent ni datagramme ni morceau de flux : presque tous
            // un accusé de réception seul (un peu moins quand plusieurs datagrammes partent dans
            // le même paquet).
            let alone = (b.0 - a.0).saturating_sub((b.2 - a.2) + (b.3 - a.3));
            eprintln!(
                "RESEAU paquets de l'hôte : {:.0}/s ; trames d'accusés {:.0}/s, datagrammes {:.0}/s, \
                 morceaux de flux {:.0}/s ; sans datagramme ni flux (des accusés seuls) {:.0}/s",
                per(a.0, b.0),
                per(a.1, b.1),
                per(a.2, b.2),
                per(a.3, b.3),
                alone as f64 / d
            );
        }
        let (relay, paths) = paths_of(remote, 0);
        eprintln!("RESEAU : chemins {paths:?}");
        assert_eq!(relay, Some(true));
        drop(guests);
    }

    /// Deux nœuds iroh sur cette machine : un relais TCP local joint par le tunnel.
    #[test]
    #[ignore = "réseau"]
    fn a_tunnel_reaches_a_relay_behind_another_node() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let local = server.local_addr().unwrap();
        let (who_tx, who_rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut s, _) = server.accept().unwrap();
            // Préambule : « MLPX », longueur, qui est au bout.
            let mut head = [0u8; 5];
            s.read_exact(&mut head).unwrap();
            assert_eq!(&head[..4], PREAMBLE);
            let mut who = vec![0u8; head[4] as usize];
            s.read_exact(&mut who).unwrap();
            who_tx.send(String::from_utf8(who).unwrap()).unwrap();
            let mut b = [0u8; 5];
            s.read_exact(&mut b).unwrap();
            s.write_all(&b).unwrap();
        });
        let a = Node::start().unwrap();
        a.serve(local);
        let b = Node::start().unwrap();
        let t = b.tunnel_to(a.ep.addr(), a.id()).unwrap();
        let mut c = std::net::TcpStream::connect(t).unwrap();
        c.write_all(b"salut").unwrap();
        let mut back = [0u8; 5];
        c.read_exact(&mut back).unwrap();
        assert_eq!(&back, b"salut");
        let who = who_rx.recv().unwrap();
        assert!(
            !who.is_empty() && who != "127.0.0.1",
            "vraie adresse : {who}"
        );
    }

    /// (v449) Liaison directe ami par ami : le nœud à part ne prend que les identifiants
    /// attendus, le relais n'y reçoit pas l'adresse IP de l'ami (son identifiant, comme par
    /// les serveurs d'iroh), et couper referme le lien.
    #[test]
    fn the_friends_node_takes_only_expected_friends_and_hides_their_address() {
        use std::io::{Read, Write};
        let net = LocalNet::new();
        let friends = Friends::new();
        let host = Node::start_local_friends(&net, &friends).expect("nœud à part");
        // Le relais du PC : il note ce que dit le préambule de chaque connexion.
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        host.serve(l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        // (v450) Il ne dit jamais rien, et note quand une connexion se referme (« fin »).
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let mut head = [0u8; 5];
                    if c.read_exact(&mut head).is_err() {
                        return;
                    }
                    let mut who = vec![0u8; head[4] as usize];
                    if c.read_exact(&mut who).is_ok() {
                        let _ = tx.send(String::from_utf8_lossy(&who).into_owned());
                    }
                    let mut rest = [0u8; 16];
                    while matches!(c.read(&mut rest), Ok(n) if n > 0) {}
                    let _ = tx.send("fin".into());
                });
            }
        });
        let guest = Node::start_local(&net).expect("nœud de l'ami");
        // Pas attendu : refusé, et rien n'arrive au relais.
        assert!(guest.tunnel_direct(host.id(), Duration::from_secs(3)).is_err());
        assert_eq!(friends.live(), 0);
        assert!(rx.try_recv().is_err(), "rien ne doit arriver au relais");
        // Attendu : le lien s'ouvre, en direct.
        // (Le relais le verra comme le nœud de son jeu, celui de son lien d'avant.)
        let jeu = [0x5a; 32];
        friends.allow_as(guest.id(), jeu);
        let addr = guest
            .tunnel_direct(host.id(), Duration::from_secs(5))
            .expect("lien direct");
        let mut tcp = std::net::TcpStream::connect(addr).unwrap();
        tcp.write_all(b"x").unwrap();
        let who = rx.recv_timeout(Duration::from_secs(5)).expect("préambule");
        let (name, node) = split_node(&who);
        assert_eq!(name, "iroh:5a5a5a5a5a5a5a5a", "pas d'adresse IP pour le relais");
        assert_eq!(node, Some(jeu));
        assert_eq!(friends.live(), 1);
        assert_eq!(friends.linked(), vec![guest.id()]);
        assert_eq!(node_direct(host.id()), Some(true));
        // (v450) Le jeu de l'ami sait si son lien est encore ouvert, par son adresse locale.
        assert!(link_open(&addr.to_string()));
        assert!(!link_open("127.0.0.1:9") && !link_open("pas une adresse"));
        // (v452) Le lien est suivi aux deux bouts pour le vrai compte de ce qui part par les
        // serveurs relais d'iroh (`iroh_load`), chaque nœud d'ici ayant le sien. Ici rien ne
        // passe par eux (le lien est direct) : un total nul, aucun nœud distant donné.
        let loads = iroh_load();
        for me in [host.id(), guest.id()] {
            let l = loads.iter().find(|l| l.local == me).expect("lien suivi");
            assert!(l.total == 0.0 && l.nodes.is_empty(), "{l:?}");
        }
        // Coupé : la connexion est fermée, et il n'est plus attendu.
        friends.forget(guest.id());
        assert_eq!(friends.live(), 0);
        assert!(!friends.allowed(guest.id()));
        // (v450) L'ami l'apprend tout de suite (la fermeture lui est dite), sans attendre un
        // délai.
        let t = std::time::Instant::now();
        while link_open(&addr.to_string()) {
            assert!(t.elapsed() < Duration::from_secs(2), "coupure pas dite à l'ami");
            std::thread::sleep(Duration::from_millis(5));
        }
        // (v450) Et le relais aussi, bien qu'il n'ait rien écrit : sa connexion est refermée
        // (avant, elle restait ouverte jusqu'à ce qu'il écrive ou se lasse).
        let fin = rx.recv_timeout(Duration::from_secs(2));
        assert_eq!(fin.as_deref(), Ok("fin"), "le relais garde une connexion morte");
        assert!(guest.tunnel_direct(host.id(), Duration::from_secs(3)).is_err());
        // (v450) Le jeu de l'ami ferme sa connexion sans que le lien se ferme (il passe sur
        // une autre, ou se déconnecte) : le relais l'apprend tout de suite aussi.
        friends.allow_as(guest.id(), jeu);
        let addr = guest
            .tunnel_direct(host.id(), Duration::from_secs(5))
            .expect("lien direct, de nouveau");
        let mut tcp = std::net::TcpStream::connect(addr).unwrap();
        tcp.write_all(b"x").unwrap();
        rx.recv_timeout(Duration::from_secs(5)).expect("préambule");
        drop(tcp);
        let fin = rx.recv_timeout(Duration::from_secs(2));
        assert_eq!(fin.as_deref(), Ok("fin"), "le relais garde la connexion d'un joueur parti");
        assert_eq!(friends.live(), 1, "le lien, lui, reste ouvert");
        // (v450) Dans l'autre sens : l'ami ferme son nœud proprement (`Node::close`), et le
        // PC d'en face l'apprend tout de suite lui aussi.
        let (hid, gid) = (host.id(), guest.id());
        guest.close();
        let t = std::time::Instant::now();
        while friends.live() != 0 {
            assert!(t.elapsed() < Duration::from_secs(2), "fermeture pas dite au PC d'en face");
            std::thread::sleep(Duration::from_millis(5));
        }
        // (v452) Les liens fermés ne sont plus suivis.
        let t = std::time::Instant::now();
        while iroh_load().iter().any(|l| l.local == hid || l.local == gid) {
            assert!(t.elapsed() < Duration::from_secs(5), "des liens fermés encore suivis");
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    /// (v449) Vrai réseau (serveurs d'iroh) : deux nœuds à part se relient en direct ; un
    /// nœud pas attendu est refusé ; le relais reçoit l'identifiant de l'ami, pas son adresse ;
    /// couper referme le lien. À lancer à la main (`--ignored --nocapture`).
    #[test]
    #[ignore]
    fn real_network_two_friends_nodes_link_directly() {
        use std::io::{Read, Write};
        let friends = Friends::new();
        let host = Node::start_friends(&friends).expect("nœud à part de l'hôte");
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        host.serve(l.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel::<String>();
        // (v450) Il ne dit jamais rien, et note quand une connexion se referme (« fin »).
        std::thread::spawn(move || {
            for mut c in l.incoming().flatten() {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let mut head = [0u8; 5];
                    if c.read_exact(&mut head).is_err() {
                        return;
                    }
                    let mut who = vec![0u8; head[4] as usize];
                    if c.read_exact(&mut who).is_ok() {
                        let _ = tx.send(String::from_utf8_lossy(&who).into_owned());
                    }
                    let mut rest = [0u8; 16];
                    while matches!(c.read(&mut rest), Ok(n) if n > 0) {}
                    let _ = tx.send("fin".into());
                });
            }
        });
        let guest = Node::start_friends(&Friends::new()).expect("nœud à part de l'ami");
        // Le temps que l'hôte soit connu des serveurs d'iroh.
        std::thread::sleep(Duration::from_secs(3));
        let t = std::time::Instant::now();
        let no = guest.tunnel_direct(host.id(), Duration::from_secs(10));
        println!(
            "VRAI RÉSEAU : nœud pas attendu → {} (en {:?})",
            no.as_ref().err().map_or("ENTRÉ".to_string(), |e| e.to_string()),
            t.elapsed()
        );
        assert!(no.is_err());
        assert!(rx.try_recv().is_err());
        friends.allow(guest.id());
        let t = std::time::Instant::now();
        let mut addr = None;
        for essai in 1..=3 {
            match guest.tunnel_direct(host.id(), Duration::from_secs(10)) {
                Ok(a) => {
                    addr = Some(a);
                    break;
                }
                Err(e) => println!("VRAI RÉSEAU : essai {essai} : {e}"),
            }
        }
        let addr = addr.expect("lien direct");
        println!("VRAI RÉSEAU : lien direct ouvert en {:?}", t.elapsed());
        let mut tcp = std::net::TcpStream::connect(addr).unwrap();
        tcp.write_all(b"x").unwrap();
        let who = rx.recv_timeout(Duration::from_secs(10)).expect("préambule");
        let (name, node) = split_node(&who);
        println!("VRAI RÉSEAU : le relais reçoit « {name} » pour l'ami (pas d'adresse IP)");
        assert!(name.starts_with("iroh:"));
        assert_eq!(node, Some(guest.id()));
        assert_eq!(friends.live(), 1);
        assert_eq!(node_direct(host.id()), Some(true));
        // (v450) Coupé par l'hôte : l'ami et le relais l'apprennent tout de suite.
        assert!(link_open(&addr.to_string()));
        let t = std::time::Instant::now();
        friends.forget(guest.id());
        assert_eq!(friends.live(), 0);
        while link_open(&addr.to_string()) {
            assert!(t.elapsed() < Duration::from_secs(10), "coupure pas dite à l'ami");
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("VRAI RÉSEAU : coupé par l'hôte, l'ami le sait après {:?}", t.elapsed());
        let fin = rx.recv_timeout(Duration::from_secs(10));
        println!(
            "VRAI RÉSEAU : coupé par l'hôte, le relais voit la connexion fermée après {:?}",
            t.elapsed()
        );
        assert_eq!(fin.as_deref(), Ok("fin"));
        let t = std::time::Instant::now();
        let again = guest.tunnel_direct(host.id(), Duration::from_secs(10));
        println!(
            "VRAI RÉSEAU : après la coupure → {} (en {:?})",
            again.as_ref().err().map_or("ENTRÉ".to_string(), |e| e.to_string()),
            t.elapsed()
        );
        assert!(again.is_err());
        // (v450) Le jeu de l'ami ferme sa connexion, le lien reste : le relais l'apprend.
        friends.allow(guest.id());
        let addr = guest
            .tunnel_direct(host.id(), Duration::from_secs(10))
            .expect("lien direct, de nouveau");
        let mut tcp = std::net::TcpStream::connect(addr).unwrap();
        tcp.write_all(b"x").unwrap();
        rx.recv_timeout(Duration::from_secs(10)).expect("préambule");
        let t = std::time::Instant::now();
        drop(tcp);
        let fin = rx.recv_timeout(Duration::from_secs(10));
        println!(
            "VRAI RÉSEAU : connexion fermée par le jeu de l'ami, le relais le voit après {:?}",
            t.elapsed()
        );
        assert_eq!(fin.as_deref(), Ok("fin"));
        assert_eq!(friends.live(), 1);
        // (v450) L'ami ferme son nœud à part proprement : le PC d'en face l'apprend.
        let t = std::time::Instant::now();
        guest.close();
        while friends.live() != 0 {
            assert!(t.elapsed() < Duration::from_secs(10), "fermeture pas dite");
            std::thread::sleep(Duration::from_millis(2));
        }
        println!("VRAI RÉSEAU : nœud de l'ami fermé, l'hôte le sait après {:?}", t.elapsed());
    }
}
