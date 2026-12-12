//! Garant pendant qu'on joue : une deuxième connexion du compte au même relais, dans son
//! propre fil, sert (ou vérifie) la partie FPS d'autres joueurs pendant que ce joueur joue
//! la sienne. Le relais le choisit de préférence quand sa partie vient de commencer (il a
//! tout intérêt à rester en jeu) et le fait relever par un autre garant avant qu'elle ne
//! se termine. Rien ne passe par le fil du jeu : les images du joueur ne ralentissent pas.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use minelib_net::client::{Client, Cmd, Event};
use minelib_net::guard;
use minelib_net::proto::Response;

use crate::garant::Garant;

/// De quoi ouvrir la connexion de garant (voir `Accounts::garant_login`).
#[derive(Clone)]
pub struct Login {
    pub addr: String,
    pub key: [u8; 32],
    pub pseudo: String,
    pub password: String,
    pub device: Option<[u8; 32]>,
    /// Dossier du nœud iroh du jeu (relais de région joignable de partout).
    pub node_dir: Option<PathBuf>,
    /// Fichier des votes de témoin de ce jeu (voir `VoteBook`).
    pub votes: Option<PathBuf>,
    /// Le monde du joueur a été repris par un relais de secours (sans comptes) : la
    /// connexion de garant y entre avec le certificat de la clé du compte (voir
    /// `Request::GarantLogin`), à l'adresse du relais repris.
    pub takeover: Option<CertLogin>,
}

/// Entrée par certificat chez le relais d'un monde repris.
#[derive(Clone)]
pub struct CertLogin {
    pub at: minelib_net::proto::StandbyAt,
    pub cert: minelib_net::sovereign::Cert,
    pub key: minelib_net::ed25519_dalek::SigningKey,
}

pub struct GarantWorker {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Ce jeu tient le relais d'un monde repris (son relais de secours a repris le monde).
    hosting: Arc<AtomicBool>,
    /// (v148) Il tient quelque chose (relais de province, de région, de secours, partie
    /// arbitrée…) : on ne le déplace pas.
    busy: Arc<AtomicBool>,
}

impl GarantWorker {
    /// Lance le fil. `maps` : cartes de ce PC (signature, dossier) ; `maps_root` : où
    /// ranger une carte téléchargée.
    pub fn start(login: Login, maps: Vec<([u8; 32], PathBuf)>, maps_root: PathBuf) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let hosting = Arc::new(AtomicBool::new(false));
        let busy = Arc::new(AtomicBool::new(false));
        let (flag, host_flag, busy_flag) = (stop.clone(), hosting.clone(), busy.clone());
        let thread = std::thread::Builder::new()
            .name("garant".into())
            .spawn(move || run(login, maps, maps_root, flag, host_flag, busy_flag))
            .ok();
        Self {
            stop,
            thread,
            hosting,
            busy,
        }
    }

    /// (v148) Il tient quelque chose : on ne le déplace pas d'un pays à l'autre.
    pub fn busy(&self) -> bool {
        self.busy.load(Ordering::Relaxed)
    }

    /// Le fil tourne encore.
    pub fn alive(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    /// Ce jeu tient le relais d'un monde repris : arrêter ce fil arrêterait le monde (il
    /// le confierait d'abord à son relais de secours).
    pub fn hosting(&self) -> bool {
        self.hosting.load(Ordering::Relaxed)
    }

    /// Fermeture du jeu : le fil s'arrête proprement (un monde repris ici est confié à son
    /// relais de secours) ; on l'attend une seconde au plus.
    pub fn finish(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let start = Instant::now();
            while !t.is_finished() && start.elapsed() < Duration::from_secs(1) {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

impl Drop for GarantWorker {
    /// Fin de sa propre partie : il rend la partie servie (le garant en attente reprend) et
    /// ferme sa connexion de garant.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Relais d'une région d'un monde de construction, hébergé par ce jeu pour d'autres
/// joueurs (voir `minelib_relay::shard`). Il leur transmet ce que publie le relais du monde.
pub struct ShardHost {
    pub room: u64,
    pub region: [i32; 2],
    handle: minelib_relay::shard::ShardHandle,
    /// Connexion de garant (au relais du monde) : lots publiés, confirmations,
    /// accusations et passations d'une région souveraine.
    link: std::sync::mpsc::Sender<minelib_net::transport::Inbound>,
    /// Nœud iroh propre à ce relais (joignable de partout, sans gêner celui du jeu).
    _node: Option<Arc<minelib_p2p::Node>>,
}

impl Drop for ShardHost {
    /// Ce que le relais n'a pas encore dit au relais du monde (lots regroupés, confirmation)
    /// part avant qu'il s'arrête.
    fn drop(&mut self) {
        self.handle.flush_root();
        for req in self.handle.take_outbox() {
            minelib_net::transport::push(&self.link, &req);
        }
    }
}

/// (v466) Les mondes publics repris par un relais de secours de ce jeu, qui s'est arrêté sans
/// les confier à un autre (son joueur quitte le monde ou ferme le jeu) : le jeu les passe au
/// relais de ce PC (`Accounts::adopt_taken`), qui en pose la suite au dépôt. Rempli par le fil
/// de garant, vidé par le jeu (`take_repris`).
static REPRIS: std::sync::Mutex<Vec<minelib_relay::Repris>> = std::sync::Mutex::new(Vec::new());

/// (v466) Les mondes repris à passer au relais de ce PC (voir `REPRIS`).
pub fn take_repris() -> Vec<minelib_relay::Repris> {
    std::mem::take(&mut *REPRIS.lock().unwrap())
}

/// (v470) Le monde public au dépôt que le relais de secours de ce jeu sert, repris après
/// l'arrêt net du PC qui le servait : (relais du monde, clé du monde, oui ou plus). Le relais de
/// ce PC en tient le bail au dépôt pendant ce temps (`Accounts::hold_for_standby`), pour que
/// personne ne le rouvre ailleurs depuis une version d'avant. Rempli par le fil de garant,
/// vidé par le jeu (`take_tenus`).
type Tenu = ([u8; 32], String);
static TENUS: std::sync::Mutex<Vec<([u8; 32], String, bool)>> = std::sync::Mutex::new(Vec::new());

/// (v470) Voir `TENUS`.
pub fn take_tenus() -> Vec<([u8; 32], String, bool)> {
    std::mem::take(&mut *TENUS.lock().unwrap())
}

/// (v470) Ce qui change entre le monde tenu jusqu'ici et celui d'à présent : le premier n'est
/// plus tenu, le second l'est.
fn tenus_changes(avant: &Option<Tenu>, apres: &Option<Tenu>) -> Vec<([u8; 32], String, bool)> {
    if avant == apres {
        return Vec::new();
    }
    let mut v = Vec::new();
    if let Some((h, w)) = avant {
        v.push((*h, w.clone(), false));
    }
    if let Some((h, w)) = apres {
        v.push((*h, w.clone(), true));
    }
    v
}

/// Relais de secours d'un monde de construction, tenu par ce jeu pour les joueurs de ce
/// monde : il en garde une copie (historique, sacs de survie) et le reprend quand une
/// majorité des gardiens du monde n'entend plus le relais du monde, ou quand celui-ci
/// s'arrête proprement (voir `minelib_net::guard`). Il reste lancé tant que ce jeu le tient
/// (v344 : lâché, il s'arrête).
pub struct StandbyHost {
    pub room: u64,
    handle: minelib_relay::Handle,
    _node: Option<Arc<minelib_p2p::Node>>,
    pub taken: bool,
}

/// (v344) Un relais de secours qui n'est plus tenu (remplacé par un autre, monde quitté,
/// jeu fermé) s'arrête pour de bon : avant, chacun restait ouvert jusqu'à la fin du jeu
/// (8 à la fois le 26 novembre, chacun avec ses fils, son port et son nœud).
impl Drop for StandbyHost {
    fn drop(&mut self) {
        self.handle.stop();
    }
}

impl StandbyHost {
    /// Lance le relais de secours (tenu par le joueur `me`) et annonce au relais du monde
    /// où le joindre.
    pub fn start(
        room: u64,
        root: [u8; 32],
        info: minelib_net::proto::StandbyInfo,
        link: &std::sync::mpsc::Sender<minelib_net::transport::Inbound>,
        p2p: bool,
        me: &str,
    ) -> Option<Self> {
        // (Un dossier à lui : un autre relais de secours de ce jeu, d'avant ou d'un autre
        // relais du monde au même numéro de monde, ne s'y mélange pas.)
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("minelib-secours-{}-{room}-{n}", std::process::id()));
        let handle = minelib_relay::start(minelib_relay::Config {
            dir,
            bind: "0.0.0.0:0".into(),
            pow_bits: 20,
            name: "Relais de secours".into(),
        })
        .map_err(|e| log::warn!("relais de secours : {e:#}"))
        .ok()?;
        handle.standby_begin(room, root, info, me);
        // (Essais : tout le monde est sur cette machine ; le prochain relais de secours du
        // monde repris aussi.)
        handle.set_standby_local(cfg!(test));
        let port = handle.addr.port();
        // Joignable de partout par iroh (sans donner d'adresse IP), sinon sur le réseau
        // local.
        let node = if p2p {
            minelib_p2p::Node::start_host(minelib_net::fast::probed_recently())
                .ok()
                .map(Arc::new)
        } else {
            None
        };
        if let Some(n) = &node {
            n.serve(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
        }
        minelib_net::transport::push(
            link,
            &minelib_net::proto::Request::StandbyReady {
                node: node.as_ref().map_or([0; 32], |n| n.id()),
                addr: if node.is_some() {
                    String::new()
                } else {
                    format!("{}:{port}", lan_ip())
                },
                key: handle.public,
            },
        );
        Some(Self {
            room,
            handle,
            _node: node,
            taken: false,
        })
    }

    /// Battement du relais du monde : le bail à lui répondre (aucun : ce relais de
    /// secours a voté pour la reprise, il ne le soutient plus).
    pub fn beat(
        &self,
        t: u64,
        committee: &guard::Committee,
        paused: bool,
    ) -> Option<minelib_net::proto::Request> {
        let version = self.handle.standby_beat(committee, paused)?;
        Some(minelib_net::proto::Request::Lease {
            room: self.room,
            version,
            t,
        })
    }

    /// Le relais du monde s'arrête proprement et lui confie le monde (arrêt signé).
    pub fn released(&mut self, room: u64, sig: &[u8]) -> bool {
        if room == self.room && self.handle.standby_released(room, sig) {
            self.taken = true;
        }
        self.taken
    }

    /// (v470) Le monde public au dépôt repris et servi ici (son relais, sa clé) : le relais de
    /// ce PC en tient le bail (`TENUS`).
    pub fn depot_world(&self) -> Option<([u8; 32], String)> {
        self.handle.standby_depot_world()
    }

    /// Une liste plus récente nomme un autre relais de secours : il n'a plus rien à faire.
    pub fn replaced(&mut self) -> bool {
        !self.taken && self.handle.standby_replaced()
    }

    /// Arrêt propre du monde repris ici : confié à son propre relais de secours, s'il en a
    /// un (voir `minelib_relay::Handle::release`).
    pub fn release(&self) -> usize {
        if self.taken {
            self.handle.release()
        } else {
            0
        }
    }

    /// (v466) Arrêt propre du monde repris ici, sans relais de secours à qui le confier : sa
    /// suite, si c'est un monde public gardé au dépôt (voir
    /// `minelib_relay::Handle::standby_export`).
    pub fn export(&self) -> Option<minelib_relay::Repris> {
        if self.taken {
            self.handle.standby_export()
        } else {
            None
        }
    }

    /// Le monde repris ici (son numéro), une fois qu'un joueur y est entré.
    #[cfg(test)]
    pub fn resumed(&self) -> Option<u64> {
        self.handle.resumed()
    }

    /// Essais : le relais lui-même (sa chute, ses gardiens).
    #[cfg(test)]
    pub fn relay(&self) -> &minelib_relay::Handle {
        &self.handle
    }

    /// Ce que le relais du monde envoie de son monde.
    pub fn feed(&self, msg: &minelib_net::proto::Response) {
        self.handle.standby_feed(msg);
    }

    /// À appeler régulièrement : vote quand le relais du monde se tait, reprend le monde
    /// avec une majorité des gardiens. Vrai au moment de la reprise.
    pub fn tick(&mut self) -> bool {
        if self.taken {
            return false;
        }
        self.taken = self.handle.standby_tick();
        self.taken
    }
}

/// Témoin d'un monde de construction (voir `minelib_net::guard`) : il répond aux
/// battements du relais du monde tant qu'il l'entend, et dit au relais de secours, quatre
/// fois par seconde, sa liste des gardiens et son vote. Il ne garde rien du monde ; il
/// peut l'être de plusieurs mondes à la fois.
pub struct WitnessRole {
    pub room: u64,
    keeper: guard::Keeper,
    cert: minelib_net::sovereign::Cert,
    /// Où joindre le relais de secours (dernier battement).
    at: Option<minelib_net::proto::StandbyAt>,
    /// Connexion au relais de secours, et sa file d'envoi une fois entré.
    client: Option<Client>,
    link: Option<std::sync::mpsc::Sender<minelib_net::transport::Inbound>>,
    next_try: Instant,
    last_report: Instant,
    /// Dossier du nœud iroh du jeu (relais de secours joint par un tunnel).
    node_dir: Option<PathBuf>,
    /// Dernier battement entendu (ou début du rôle) : un monde dont on n'entend plus
    /// parler depuis `WITNESS_GIVE_UP` (fermé, ou repris depuis longtemps) n'a plus besoin
    /// de ce témoin.
    heard: Instant,
}

/// Un témoin sans nouvelles du monde depuis ce temps s'arrête (son vote, s'il en a fait
/// un, reste : il ne redevient jamais gardien de ce monde).
const WITNESS_GIVE_UP: Duration = Duration::from_secs(120);

impl WitnessRole {
    pub fn new(
        room: u64,
        me: &str,
        root: [u8; 32],
        cert: minelib_net::sovereign::Cert,
        node_dir: Option<PathBuf>,
    ) -> Option<Self> {
        Some(Self {
            room,
            keeper: guard::Keeper::new(room, me, root)?,
            cert,
            at: None,
            client: None,
            link: None,
            next_try: Instant::now(),
            last_report: Instant::now(),
            node_dir,
            heard: Instant::now(),
        })
    }

    /// Battement du relais du monde : le bail à lui répondre (aucun : il a voté).
    pub fn beat(
        &mut self,
        t: u64,
        committee: &guard::Committee,
        at: Option<minelib_net::proto::StandbyAt>,
    ) -> Option<minelib_net::proto::Request> {
        if at.is_some() && at != self.at {
            // Nouveau relais de secours : on va lui parler.
            self.at = at;
            self.client = None;
            self.link = None;
            self.next_try = Instant::now();
        }
        self.heard = Instant::now();
        let version = self.keeper.beat(committee, guard::clock())?;
        Some(minelib_net::proto::Request::Lease {
            room: self.room,
            version,
            t,
        })
    }

    /// A-t-il voté pour la reprise ?
    pub fn voted(&self) -> bool {
        self.keeper.voted().is_some()
    }

    /// Clé des listes du relais du monde de ce monde.
    pub fn root(&self) -> [u8; 32] {
        self.keeper.root().to_bytes()
    }

    /// À appeler régulièrement, avec la clé du compte (pour entrer chez le relais de
    /// secours). Faux quand il n'est plus témoin de ce monde.
    pub fn pump(&mut self, key: Option<&minelib_net::ed25519_dalek::SigningKey>) -> bool {
        let now = guard::clock();
        if self.keeper.tick(now) {
            log::warn!(
                "témoin du monde {} : le relais du monde se tait depuis {} ms, vote pour la \
                 reprise",
                self.room,
                guard::VOTE_MS
            );
        }
        // Plus nommé dans la liste (sans vote en cours), ou plus de nouvelles du monde
        // depuis longtemps : fini.
        if (self.keeper.committee.is_some() && !self.keeper.member() && !self.voted())
            || self.heard.elapsed() > WITNESS_GIVE_UP
        {
            return false;
        }
        let mut broken = false;
        if let Some(c) = &self.client {
            while let Some(e) = c.poll() {
                match e {
                    Event::Link(l) => self.link = Some(l),
                    Event::Committee(c) => {
                        self.keeper.learn(&c, now);
                    }
                    Event::Error(_) | Event::Offline(_) | Event::Lost | Event::LoggedOut => {
                        broken = true;
                    }
                    _ => {}
                }
            }
        }
        if broken {
            self.client = None;
            self.link = None;
            self.next_try = Instant::now() + Duration::from_millis(guard::PROBE_MS * 4);
        }
        if self.client.is_none() && Instant::now() >= self.next_try {
            if let (Some(at), Some(key)) = (self.at.clone(), key) {
                let node = self.node_dir.clone();
                let c = Client::spawn_resolved(Box::new(move || {
                    if let Ok(a) = at.addr.parse::<std::net::SocketAddr>() {
                        if std::net::TcpStream::connect_timeout(&a, Duration::from_millis(800))
                            .is_ok()
                        {
                            return Ok((at.addr.clone(), Some(at.key)));
                        }
                    }
                    let n = node
                        .as_deref()
                        .and_then(crate::account::p2p_node)
                        .ok_or_else(|| anyhow::anyhow!("relais de secours injoignable"))?;
                    Ok((n.tunnel(at.node)?.to_string(), Some(at.key)))
                }));
                c.send(Cmd::WitnessLogin {
                    cert: self.cert.clone(),
                    key: key.clone(),
                });
                self.client = Some(c);
                self.next_try = Instant::now() + Duration::from_millis(guard::PROBE_MS * 4);
            }
        }
        if self.last_report.elapsed() >= Duration::from_millis(guard::PROBE_MS) {
            self.last_report = Instant::now();
            if let (Some(l), Some(c), Some(key)) = (&self.link, &self.keeper.committee, key) {
                // (Le vote, signé de la clé du compte, avec la liste pour laquelle il vaut :
                // le relais de secours le montrera aux joueurs.)
                let vote = self.keeper.vote_committee().map(|vc| {
                    (
                        vc.clone(),
                        guard::Vote::sign(key, self.room, vc.version, &self.keeper.me),
                    )
                });
                minelib_net::transport::push(
                    l,
                    &minelib_net::proto::Request::WitnessBeat {
                        committee: c.clone(),
                        vote,
                    },
                );
            }
        }
        true
    }
}

/// Mondes où ce jeu a voté la reprise comme témoin (clé du relais du monde, numéro du
/// monde chez lui). Un vote est pour toujours : il ne redevient jamais témoin d'un de ces
/// mondes, même après un redémarrage (une ligne par vote dans `path`, gardée une semaine).
pub struct VoteBook {
    path: Option<PathBuf>,
    set: std::collections::HashSet<([u8; 32], u64)>,
}

/// Un vote noté il y a plus longtemps que cela est oublié (secondes) : le relais du monde
/// a redémarré depuis longtemps (ses numéros de monde aussi).
const VOTE_KEEP_SECS: u64 = 7 * 24 * 3600;

impl VoteBook {
    pub fn open(path: Option<PathBuf>) -> Self {
        let now = unix_secs();
        let mut set = std::collections::HashSet::new();
        if let Some(text) = path.as_ref().and_then(|p| std::fs::read_to_string(p).ok()) {
            for line in text.lines() {
                let mut it = line.split_whitespace();
                let (Some(root), Some(room), Some(t)) = (it.next(), it.next(), it.next()) else {
                    continue;
                };
                let root = minelib_net::crypto::unhex(root).and_then(|v| v.try_into().ok());
                let (Some(root), Ok(room), Ok(t)) = (root, room.parse(), t.parse::<u64>()) else {
                    continue;
                };
                if now.saturating_sub(t) < VOTE_KEEP_SECS {
                    set.insert((root, room));
                }
            }
        }
        Self { path, set }
    }

    pub fn contains(&self, root: &[u8; 32], room: u64) -> bool {
        self.set.contains(&(*root, room))
    }

    /// Note un vote (une fois), sur le disque aussi.
    pub fn add(&mut self, root: [u8; 32], room: u64) {
        if !self.set.insert((root, room)) {
            return;
        }
        let Some(p) = &self.path else {
            return;
        };
        use std::io::Write;
        let line = format!(
            "{} {room} {}\n",
            minelib_net::crypto::hex(&root),
            unix_secs()
        );
        let written = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(p)
            .and_then(|mut f| f.write_all(line.as_bytes()));
        if let Err(e) = written {
            log::warn!("votes de témoin : {} : {e}", p.display());
        }
    }
}

fn unix_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Adresse de ce PC sur le réseau local (sans rien envoyer), sinon la boucle locale.
pub(crate) fn lan_ip() -> std::net::IpAddr {
    std::net::UdpSocket::bind("0.0.0.0:0")
        .and_then(|s| {
            s.connect("192.0.2.1:9")?;
            s.local_addr()
        })
        .map(|a| a.ip())
        .ok()
        .filter(|ip| !ip.is_unspecified())
        .unwrap_or(std::net::IpAddr::from([127, 0, 0, 1]))
}

impl ShardHost {
    /// Lance le relais de la région et annonce au relais du monde qu'il est prêt.
    #[allow(clippy::too_many_arguments)]
    pub fn start(
        room: u64,
        region: [i32; 2],
        peer: (Vec<u8>, u64),
        link: std::sync::mpsc::Sender<minelib_net::transport::Inbound>,
        p2p: bool,
        slot: u16,
        root: [u8; 32],
        signer: Option<minelib_net::ed25519_dalek::SigningKey>,
    ) -> Option<Self> {
        let handle = minelib_relay::shard::start("0.0.0.0:0", room, region, peer, slot, root)
            .map_err(|e| log::warn!("relais de région : {e:#}"))
            .ok()?;
        if let Some(k) = signer {
            handle.set_signer(k);
        }
        let port = handle.addr.port();
        // Hôte anonyme : joignable seulement par les relais d'iroh (pas d'adresse IP
        // donnée aux joueurs de la région, ni directe ni de réseau local).
        let node = if p2p {
            minelib_p2p::Node::start_host(minelib_net::fast::probed_recently())
                .ok()
                .map(Arc::new)
        } else {
            None
        };
        if let Some(n) = &node {
            n.serve(std::net::SocketAddr::from(([127, 0, 0, 1], port)));
            // Les autres relais de la région se joignent comme les joueurs : directement
            // s'ils donnent une adresse (réseau local), sinon par un tunnel vers leur nœud.
            let n = n.clone();
            handle.set_dial(Arc::new(move |info: &minelib_net::proto::ShardInfo| {
                let (addr, key, remote, n) = (info.addr.clone(), info.key, info.node, n.clone());
                Box::new(move || {
                    if let Ok(a) = addr.parse::<std::net::SocketAddr>() {
                        if std::net::TcpStream::connect_timeout(&a, Duration::from_millis(800))
                            .is_ok()
                        {
                            return Ok((addr.clone(), Some(key)));
                        }
                    }
                    Ok((n.tunnel(remote)?.to_string(), Some(key)))
                })
            }));
        }
        minelib_net::transport::push(
            &link,
            &minelib_net::proto::Request::ShardReady {
                region,
                node: node.as_ref().map_or([0; 32], |n| n.id()),
                addr: if node.is_some() {
                    String::new()
                } else {
                    format!("{}:{port}", lan_ip())
                },
                key: handle.public,
            },
        );
        Some(Self {
            room,
            region,
            handle,
            link,
            _node: node,
        })
    }

    /// Du relais du monde : le monde est servi (ou en pause), à redire aux joueurs.
    pub fn world_beat(&self, paused: bool) {
        self.handle.world_beat(paused);
    }

    /// Du relais du monde : l'historique de la région, puis chaque modification publiée.
    pub fn seed(&self, data: &[u8]) {
        self.handle.seed(data);
    }

    /// Relais prêts de la région (liste du relais du monde), et son époque si elle est
    /// souveraine.
    pub fn set_peers(
        &self,
        list: &[minelib_net::proto::ShardInfo],
        sov: Option<minelib_net::proto::Sov>,
    ) {
        self.handle.set_peers(list, sov);
    }

    /// Hôte principal d'une région souveraine : modifications signées par le relais du
    /// monde à la place de leurs auteurs.
    pub fn root_edits(
        &self,
        edits: Vec<minelib_net::sovereign::Edit>,
        certs: Vec<minelib_net::sovereign::Cert>,
    ) {
        self.handle.root_edits(edits, certs);
    }

    /// Clé du compte de l'hôte (arrivée après le lancement du relais).
    pub fn set_signer(&self, key: minelib_net::ed25519_dalek::SigningKey) {
        self.handle.set_signer(key);
    }

    /// Messages de voix remis par ce relais.
    #[cfg(test)]
    pub fn voice_sent(&self) -> usize {
        self.handle.voice_sent()
    }

    /// Région souveraine : ce relais en est l'hôte principal.
    #[cfg(test)]
    pub fn is_primary(&self) -> bool {
        self.handle.is_primary()
    }

    /// Région souveraine : modifications mises en ordre dans l'époque en cours.
    #[cfg(test)]
    pub fn ordered(&self) -> u64 {
        self.handle.ordered()
    }

    /// Essais : comme hôte principal, le prochain lot contiendra une modification
    /// inventée.
    #[cfg(test)]
    pub fn forge_once(&self) {
        self.handle.forge_once();
    }

    /// Relié à ce nombre d'autres relais de la région.
    #[cfg(test)]
    pub fn linked(&self) -> usize {
        self.handle.linked()
    }

    /// Joueurs entrés dans ce relais.
    #[cfg(test)]
    pub fn players(&self) -> usize {
        self.handle.players()
    }

    /// À appeler régulièrement : liens vers les autres relais de la région, et ce que le
    /// relais doit dire au relais du monde (par la connexion de garant).
    pub fn pump(&self) {
        self.handle.tick();
        for req in self.handle.take_outbox() {
            minelib_net::transport::push(&self.link, &req);
        }
    }
}

/// Surveillance mutuelle : un lot d'une autre région que le relais du monde confie à ce
/// jeu (`Event::Audit`), vérifié comme il le ferait lui-même ; la réponse à lui renvoyer.
pub fn audit_reply(e: &Event) -> Option<minelib_net::proto::Request> {
    let Event::Audit {
        id,
        room,
        region,
        epoch,
        key,
        root,
        floor_t,
        batch,
    } = e
    else {
        return None;
    };
    let rules = minelib_net::sovereign::Rules {
        room: *room,
        region: *region,
        root: *root,
        floor_t: *floor_t,
    };
    let fault = match minelib_net::ed25519_dalek::VerifyingKey::from_bytes(key) {
        Ok(k) => batch.audit(&rules, *epoch, &k),
        Err(_) => Some("clé de l'hôte principal illisible".into()),
    };
    if let Some(why) = &fault {
        log::warn!("garant : lot de la région {region:?} du monde {room} vérifié ici : {why}");
    }
    Some(minelib_net::proto::Request::Audited { id: *id, fault })
}

fn local_dir(
    maps: &[([u8; 32], PathBuf)],
    root: &std::path::Path,
    sig: &[u8; 32],
) -> Option<PathBuf> {
    if let Some((_, d)) = maps.iter().find(|(s, _)| s == sig) {
        return Some(d.clone());
    }
    let dir = crate::fpsmap::downloaded_dir(root, sig);
    dir.join("level.txt").exists().then_some(dir)
}

fn run(
    login: Login,
    maps: Vec<([u8; 32], PathBuf)>,
    root: PathBuf,
    stop: Arc<AtomicBool>,
    hosting: Arc<AtomicBool>,
    busy: Arc<AtomicBool>,
) {
    let client = match &login.takeover {
        // Chez le relais d'un monde repris : par le certificat (directement, sinon par un
        // tunnel iroh vers son hôte).
        Some(t) => {
            let (at, node) = (t.at.clone(), login.node_dir.clone());
            let c = Client::spawn_garant_resolved(Box::new(move || {
                if let Ok(a) = at.addr.parse::<std::net::SocketAddr>() {
                    if std::net::TcpStream::connect_timeout(&a, Duration::from_millis(800)).is_ok()
                    {
                        return Ok((at.addr.clone(), Some(at.key)));
                    }
                }
                let n = node
                    .as_deref()
                    .and_then(crate::account::p2p_node)
                    .ok_or_else(|| anyhow::anyhow!("relais du monde repris injoignable"))?;
                Ok((n.tunnel(at.node)?.to_string(), Some(at.key)))
            }));
            c.send(Cmd::GarantLogin {
                cert: t.cert.clone(),
                key: t.key.clone(),
            });
            c
        }
        None => {
            let c = Client::spawn_garant(login.addr.clone(), login.key);
            c.send(Cmd::Login {
                pseudo: login.pseudo.clone(),
                password: login.password.clone(),
                totp: None,
                backup: None,
                device: login.device,
            });
            c
        }
    };
    let mut logged = false;
    let mut link = None;
    // Clé du compte : signe ce que publie le relais de région quand il est hôte principal.
    let mut identity: Option<minelib_net::ed25519_dalek::SigningKey> = None;
    let mut garant: Option<Garant> = None;
    // Garant extérieur d'un monde de construction : il valide les modifications de ses
    // zones (sans avoir besoin du monde lui-même).
    let mut build: Option<(crate::buildnet::BuildNet, minelib_world::World)> = None;
    // Relais d'une région d'un monde de construction (rattaché au relais de sa province,
    // v138 : la connexion à ce relais).
    let mut shard: Option<ShardHost> = None;
    let mut attach: Option<crate::province_host::RegionAttach> = None;
    // Relais d'une province d'un monde de construction (v138).
    let mut province: Option<crate::province_host::ProvinceHost> = None;
    // Relais de secours d'un monde de construction, et témoin de mondes.
    let mut standby: Option<StandbyHost> = None;
    // (v470) Le monde public au dépôt que ce relais de secours sert (son bail tenu par le
    // relais de ce PC, voir `TENUS`).
    let mut tenu: Option<Tenu> = None;
    let mut witnesses: HashMap<u64, WitnessRole> = HashMap::new();
    // Mondes pour lesquels ce jeu a voté la reprise comme témoin : un vote est pour
    // toujours, il n'y redevient jamais témoin (un nouveau rôle l'oublierait), même après
    // un redémarrage (gardés sur le disque).
    let mut voted = VoteBook::open(login.votes.clone());
    let mut last = Instant::now();
    let started = Instant::now();
    let mut wiped = Instant::now();
    log::info!("garant en jeu : connexion de garant ouverte");
    loop {
        busy.store(
            province.is_some()
                || shard.is_some()
                || attach.is_some()
                || standby.is_some()
                || garant.is_some()
                || build.is_some()
                || !witnesses.is_empty(),
            Ordering::Relaxed,
        );
        {
            let a_present = standby.as_ref().filter(|s| s.taken).and_then(|s| s.depot_world());
            let c = tenus_changes(&tenu, &a_present);
            if !c.is_empty() {
                TENUS.lock().unwrap().extend(c);
                tenu = a_present;
            }
        }
        if stop.load(Ordering::Relaxed) {
            // Province tenue ici : rendue au relais du monde (tout ce qu'elle a publié part
            // avant).
            if let (Some(p), Some(l)) = (province.as_mut(), &link) {
                for r in p.release() {
                    minelib_net::transport::push(l, &r);
                }
            }
            // Monde repris ici : confié à son propre relais de secours, s'il en a un ; (v466)
            // sinon, un monde public gardé au dépôt passe au relais de ce PC, qui en pose la suite
            // au dépôt (avant, elle était perdue).
            if let Some(s) = &standby {
                if s.release() > 0 {
                    log::info!("garant en jeu : monde repris confié à son relais de secours");
                } else if let Some(r) = s.export() {
                    log::info!(
                        "garant en jeu : monde repris « {} » passé au relais de ce PC, pour le dépôt",
                        r.name()
                    );
                    REPRIS.lock().unwrap().push(r);
                    // (v470) Son bail, tenu par le relais de ce PC, part avec sa suite.
                    tenu = None;
                }
            }
            // (v470) Confié à un autre relais de secours, ou rien à poser : plus tenu ici.
            if let Some((h, w)) = tenu.take() {
                TENUS.lock().unwrap().push((h, w, false));
            }
            // Gardien qui s'en va sans avoir voté : il le promet, il est remplacé tout de
            // suite.
            if let Some(l) = &link {
                let rooms = standby
                    .iter()
                    .filter(|s| !s.taken)
                    .map(|s| s.room)
                    .chain(witnesses.values().filter(|w| !w.voted()).map(|w| w.room));
                for room in rooms {
                    minelib_net::transport::push(l, &minelib_net::proto::Request::Resign { room });
                }
            }
            if garant.is_some() || build.is_some() || shard.is_some() || province.is_some() {
                client.send(Cmd::Leave);
            }
            client.send(Cmd::GarantAvailable(false));
            client.send(Cmd::Logout);
            // Le temps que ces messages partent.
            std::thread::sleep(Duration::from_millis(300));
            log::info!("garant en jeu : connexion de garant fermée");
            return;
        }
        if let Some(s) = &mut standby {
            if s.tick() {
                log::info!(
                    "garant en jeu : le relais de secours reprend le monde {}",
                    s.room
                );
            }
            hosting.store(s.taken, Ordering::Relaxed);
            if s.replaced() {
                log::info!(
                    "garant en jeu : relais de secours du monde {} remplacé",
                    s.room
                );
                standby = None;
            }
        }
        witnesses.retain(|_, w| w.pump(identity.as_ref()));
        for w in witnesses.values().filter(|w| w.voted()) {
            voted.add(w.root(), w.room);
        }
        while let Some(e) = client.poll() {
            match e {
                Event::LoggedIn { .. } => {
                    logged = true;
                    client.send(Cmd::GarantAvailable(true));
                }
                Event::Link(l) => link = Some(l),
                Event::NeedTotp | Event::Offline(_) if !logged => {
                    log::info!("garant en jeu : connexion impossible, abandon");
                    return;
                }
                Event::GarantTask {
                    room,
                    map_sig,
                    map,
                    members,
                    standby,
                } => {
                    let Some(l) = link.clone() else {
                        client.send(Cmd::Leave);
                        continue;
                    };
                    let dir = local_dir(&maps, &root, &map_sig);
                    if dir.is_none() {
                        client.send(Cmd::DownloadMap(map_sig));
                    }
                    garant = Some(Garant::new(
                        room,
                        map_sig,
                        map,
                        members,
                        standby,
                        l,
                        login.pseudo.clone(),
                        dir,
                    ));
                }
                Event::Arbitrate { case, map_sig, map } if garant.is_none() => {
                    if let Some(l) = link.clone() {
                        let dir = local_dir(&maps, &root, &map_sig);
                        if dir.is_none() {
                            client.send(Cmd::DownloadMap(map_sig));
                        }
                        garant = Some(Garant::arbiter(case, map_sig, map, l, dir));
                    }
                }
                Event::Evidence {
                    case,
                    part,
                    of,
                    ref data,
                } => {
                    if let Some(g) = &mut garant {
                        g.evidence(case, part, of, data);
                    }
                }
                Event::MapDownloaded { sig, ref bytes } => {
                    if let Some(g) = garant.as_mut().filter(|g| g.needs_map() && g.sig == sig) {
                        match crate::fpsmap::unpack(&root, &g.map, bytes) {
                            Ok(dir) => g.set_dir(dir),
                            Err(e) => log::warn!("garant en jeu : carte : {e:#}"),
                        }
                    }
                }
                // (Jamais gardien d'un monde où il a voté ; et un relais de secours qui sert un
                // monde repris, ou qui a voté, garde sa place.)
                Event::StandbyTask { .. } if standby.as_ref().is_some_and(|s| s.taken) => {
                    client.send(Cmd::Leave);
                }
                Event::StandbyTask { room, root, info } => {
                    if let Some(l) = &link {
                        log::info!("garant en jeu : relais de secours du monde {room}");
                        standby = StandbyHost::start(
                            room,
                            root,
                            info,
                            l,
                            login.node_dir.is_some(),
                            &login.pseudo,
                        );
                        if standby.is_none() {
                            client.send(Cmd::Leave);
                        }
                    }
                }
                // Gardien d'un monde : battement du relais du monde, auquel on répond par
                // un bail tant qu'on l'entend.
                Event::Beat {
                    t,
                    ref committee,
                    standby: ref at,
                    paused,
                } => {
                    let room = committee.room;
                    let mut leases = Vec::new();
                    if let Some(s) = standby.as_ref().filter(|s| s.room == room) {
                        leases.extend(s.beat(t, committee, paused));
                    }
                    if let Some(w) = witnesses.get_mut(&room) {
                        leases.extend(w.beat(t, committee, at.clone()));
                    }
                    if let Some(l) = &link {
                        for r in leases {
                            minelib_net::transport::push(l, &r);
                        }
                    }
                }
                // (Déjà témoin de ce monde, ou il y a voté : on garde ce qu'on a.)
                Event::WitnessTask { room, root, .. }
                    if voted.contains(&root, room) || witnesses.contains_key(&room) => {}
                Event::WitnessTask { room, root, cert } => {
                    log::info!("garant en jeu : témoin du monde {room}");
                    if let Some(w) =
                        WitnessRole::new(room, &login.pseudo, root, cert, login.node_dir.clone())
                    {
                        witnesses.insert(room, w);
                    }
                }
                Event::Released { room, ref sig } => {
                    if let Some(s) = &mut standby {
                        if s.released(room, sig) {
                            log::info!(
                                "garant en jeu : le relais du monde s'arrête, le relais de secours \
                                 reprend le monde {room}"
                            );
                        }
                    }
                }
                Event::Replica(ref r) => {
                    if let Some(s) = &standby {
                        s.feed(r);
                    }
                }
                // Le relais du monde ne répond plus : le relais de secours (s'il y en a un)
                // le reprendra avec les votes des gardiens (plus de battements) ; le relais de
                // région, lui, n'a plus rien à transmettre.
                Event::Lost if logged => {
                    if attach.is_none() {
                        shard = None;
                    }
                    // (Plus de bail possible : le relais du monde la reprendra.)
                    province = None;
                }
                Event::RoomClosed => {
                    // (Le monde fermé par son relais, ou ce relais de secours rendu : plus
                    // rien à garder ; repris, ou s'il a voté pour la reprise, il reste.)
                    if standby.as_ref().is_some_and(|s| !s.taken) {
                        standby = None;
                    }
                    garant = None;
                    build = None;
                    if let Some(s) = shard.take() {
                        s.pump();
                    }
                    attach = None;
                }
                // (Un relais de région rattaché à sa province ne suit que ce qu'elle dit.)
                Event::ShardPeers {
                    region,
                    ref list,
                    ref sov,
                } if attach.is_none() => {
                    if let Some(s) = shard.as_ref().filter(|s| s.region == region) {
                        s.set_peers(list, sov.clone());
                    }
                }
                Event::RootEdits {
                    region,
                    ref edits,
                    ref certs,
                } if attach.is_none() => {
                    if let Some(s) = shard.as_ref().filter(|s| s.region == region) {
                        s.root_edits(edits.clone(), certs.clone());
                    }
                }
                // Surveillance mutuelle : un lot d'une autre région, vérifié ici comme le
                // ferait le relais du monde (il ne revérifie que ce qu'on lui signale).
                Event::Audit { .. } => {
                    if let (Some(r), Some(l)) = (audit_reply(&e), &link) {
                        minelib_net::transport::push(l, &r);
                    }
                }
                // Le monde est servi (ou en pause) : redit aux joueurs du relais de région,
                // à la place du relais du monde.
                Event::WorldBeat { room, paused } if attach.is_none() => {
                    if let Some(s) = shard.as_ref().filter(|s| s.room == room) {
                        s.world_beat(paused);
                    }
                }
                // Provinces (v138) : tenir le relais d'une province, son historique, ses
                // baux, son arrêt ; ou l'arrêt de la province d'un relais de région.
                Event::Province(Response::ProvinceTask {
                    room,
                    province: p,
                    size,
                    epoch,
                    secret,
                    root,
                    ref info,
                    ref settings,
                    ref follow,
                    ref parent,
                    nest,
                    ref deeper,
                }) => {
                    if let Some(l) = &link {
                        if province.is_none() {
                            let signer = identity
                                .as_ref()
                                .map_or([0; 32], |k| k.verifying_key().to_bytes());
                            province = match follow {
                                // (v141) Relais de secours de la province.
                                Some(at) => crate::province_host::ProvinceHost::standby(
                                    room,
                                    p,
                                    size,
                                    epoch,
                                    secret,
                                    root,
                                    info.clone(),
                                    settings.clone(),
                                    (**at).clone(),
                                    &login.pseudo,
                                    signer,
                                    login.node_dir.clone(),
                                    login.node_dir.is_some(),
                                    parent.as_deref().cloned(),
                                    (nest, deeper.clone()),
                                ),
                                None => crate::province_host::ProvinceHost::start(
                                    room,
                                    p,
                                    size,
                                    epoch,
                                    secret,
                                    root,
                                    info.clone(),
                                    settings.clone(),
                                    l,
                                    login.node_dir.is_some(),
                                    (nest, deeper.clone()),
                                    parent.as_deref().map(|at| crate::province_host::Up {
                                        at: at.clone(),
                                        pseudo: login.pseudo.clone(),
                                        signer,
                                        node_dir: login.node_dir.clone(),
                                    }),
                                ),
                            };
                            // (v143) Province d'un pays qui n'a pas démarré : le garant est
                            // libre (le relais du monde ne l'apprendrait pas autrement).
                            if province.is_none() && parent.is_some() {
                                client.send(Cmd::Leave);
                            }
                        }
                    }
                }
                Event::Province(ref r) => {
                    if let Response::ProvinceStop {
                        room, province: p, ..
                    } = r
                    {
                        if attach
                            .as_ref()
                            .is_some_and(|a| a.room == *room && a.province == *p)
                        {
                            attach = None;
                            shard = None;
                        }
                    }
                    if let (Some(h), Some(l)) = (province.as_mut(), &link) {
                        for req in h.event(r) {
                            minelib_net::transport::push(l, &req);
                        }
                    }
                }
                Event::Identity(ref key) => {
                    identity = Some(key.clone());
                    if let Some(s) = &shard {
                        s.set_signer(key.clone());
                    }
                }
                // Région d'une province servie par un relais de province : le relais de région
                // s'y rattache (il démarre quand la connexion est prête).
                Event::ShardTask {
                    room,
                    region,
                    peer,
                    peer_expires,
                    slot,
                    root,
                    province: Some(at),
                } => {
                    shard = None;
                    let signer = identity
                        .as_ref()
                        .map_or([0; 32], |k| k.verifying_key().to_bytes());
                    log::info!(
                        "garant en jeu : relais de la région {region:?} du monde {room} \
                         (province {:?})",
                        at.info.province
                    );
                    attach = Some(crate::province_host::RegionAttach::connect(
                        room,
                        region,
                        (peer, peer_expires),
                        slot,
                        root,
                        at,
                        &login.pseudo,
                        signer,
                        login.node_dir.clone(),
                    ));
                }
                Event::ShardTask {
                    room,
                    region,
                    peer,
                    peer_expires,
                    slot,
                    root,
                    province: None,
                } => {
                    attach = None;
                    if let Some(l) = link.clone() {
                        log::info!(
                            "garant en jeu : relais de la région {region:?} du monde {room}"
                        );
                        shard = ShardHost::start(
                            room,
                            region,
                            (peer, peer_expires),
                            l,
                            login.node_dir.is_some(),
                            slot,
                            root,
                            identity.clone(),
                        );
                        if shard.is_none() {
                            client.send(Cmd::Leave);
                        }
                    }
                }
                Event::BuildGarant(room) => {
                    if let Some(l) = link.clone() {
                        log::info!("garant en jeu : zones du monde {room}");
                        let net = crate::buildnet::BuildNet::new(l, login.pseudo.clone(), false);
                        build = Some((net, minelib_world::World::new(0)));
                    }
                }
                Event::Zones {
                    ref gained,
                    ref lost,
                } => {
                    if let Some((b, _)) = &mut build {
                        b.zones_changed(gained, lost);
                    }
                }
                Event::FromZone {
                    peer,
                    chunk,
                    ref data,
                } => {
                    if let Some((b, w)) = &mut build {
                        b.receive(peer, chunk, data, w);
                    }
                    // (Rattaché à sa province : c'est d'elle que viennent ses blocs.)
                    if let (Some(s), None) = (&shard, &attach) {
                        s.seed(data);
                    }
                }
                Event::PeerJoined { .. }
                | Event::PeerLeft(_)
                | Event::FromPeer { .. }
                | Event::Witness { .. }
                | Event::FromHost(_)
                | Event::Fast(_)
                | Event::Promoted { .. }
                | Event::HostChanged(_)
                | Event::BackupIs(_)
                | Event::RoomFamily { .. } => {
                    if let Some(g) = &mut garant {
                        g.event(&e);
                    }
                }
                _ => {}
            }
        }
        // Pas de réponse du relais : on n'insiste pas.
        if !logged && started.elapsed() > Duration::from_secs(30) {
            log::info!("garant en jeu : pas de session, abandon");
            return;
        }
        // Le monde du garant extérieur ne sert à rien (il ne fait que valider) : on vide
        // de temps en temps les modifications qu'il a gardées.
        if let Some((_, w)) = &mut build {
            if wiped.elapsed() > Duration::from_secs(600) {
                wiped = Instant::now();
                *w = minelib_world::World::new(0);
            }
        }
        // Relais de région rattaché à sa province : ce qu'elle lui dit.
        let mut closed = false;
        if let Some(a) = attach.as_mut() {
            while let Some(e) = a.client.poll() {
                if crate::province_host::attach_event(
                    a,
                    &mut shard,
                    e,
                    identity.as_ref(),
                    login.node_dir.is_some(),
                ) {
                    closed = true;
                    break;
                }
            }
        }
        if closed {
            log::info!("garant en jeu : relais de région rattaché à une province, fermé");
            attach = None;
            shard = None;
            // (Le relais du monde le saura : la région aura un autre relais.)
            client.send(Cmd::Leave);
        }
        // Province tenue ici : bail, copie de ce qu'elle publie.
        if let (Some(p), Some(l)) = (province.as_mut(), &link) {
            for r in p.tick() {
                minelib_net::transport::push(l, &r);
            }
        }
        if province.as_ref().is_some_and(|p| p.stopped) {
            // (v143) Province d'un pays : arrêtée par le pays, le relais du monde ne le sait
            // pas ; le garant redevient libre.
            if province.as_ref().is_some_and(|p| p.is_child()) {
                client.send(Cmd::Leave);
            }
            province = None;
        }
        if let Some(s) = &shard {
            s.pump();
        }
        let dt = last.elapsed().as_secs_f32().min(0.1);
        last = Instant::now();
        if let Some(g) = &mut garant {
            for cmd in g.update(dt) {
                client.send(cmd);
            }
            if g.done {
                garant = None;
            }
        }
        let busy = garant.is_some() || shard.is_some() || province.is_some() || attach.is_some();
        std::thread::sleep(Duration::from_millis(if busy { 2 } else { 20 }));
    }
}

#[cfg(test)]
mod tests {
    use super::VoteBook;

    /// (v470) Le monde public au dépôt que sert le relais de secours de ce jeu : annoncé au
    /// relais de ce PC (qui en tient le bail), puis lâché quand il ne le sert plus, ou qu'il en
    /// sert un autre.
    #[test]
    fn a_world_held_for_the_standby_is_announced_then_let_go() {
        use super::tenus_changes;
        let a = Some(([1; 32], "fox/monde".to_string()));
        let b = Some(([1; 32], "fox/autre".to_string()));
        assert!(tenus_changes(&None, &None).is_empty());
        assert!(tenus_changes(&a, &a).is_empty());
        assert_eq!(tenus_changes(&None, &a), vec![([1; 32], "fox/monde".to_string(), true)]);
        assert_eq!(tenus_changes(&a, &None), vec![([1; 32], "fox/monde".to_string(), false)]);
        assert_eq!(
            tenus_changes(&a, &b),
            vec![([1; 32], "fox/monde".to_string(), false), ([1; 32], "fox/autre".to_string(), true)]
        );
    }

    /// Un témoin qui a voté pour un monde s'en souvient après un redémarrage du jeu (il ne
    /// redevient pas témoin de ce monde) ; un vote noté il y a plus d'une semaine est
    /// oublié ; un fichier abîmé ne gêne pas.
    #[test]
    fn a_witness_remembers_its_votes_across_restarts() {
        let path = std::env::temp_dir().join(format!("minelib-votes-{}.txt", rand_u32()));
        let mut book = VoteBook::open(Some(path.clone()));
        assert!(!book.contains(&[1; 32], 7));
        book.add([1; 32], 7);
        book.add([1; 32], 7);
        assert!(book.contains(&[1; 32], 7));
        let mut text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 1, "noté une fois");
        // Un vieux vote, et une ligne abîmée.
        text.push_str(&format!("{} 9 1000\n", minelib_net::crypto::hex(&[2; 32])));
        text.push_str("n'importe quoi\n");
        std::fs::write(&path, text).unwrap();
        let book = VoteBook::open(Some(path.clone()));
        assert!(book.contains(&[1; 32], 7));
        assert!(!book.contains(&[1; 32], 8));
        assert!(!book.contains(&[2; 32], 9), "trop vieux");
        let _ = std::fs::remove_file(path);
    }

    fn rand_u32() -> u32 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(7, |d| d.subsec_nanos())
    }
}
