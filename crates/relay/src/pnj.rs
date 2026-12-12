//! (v435) PNJ connectés : les PNJ de la foule d'essai d'un OP passent par le vrai chemin des
//! positions de ce relais (`/npc reseau` dans le jeu).
//!
//! La foule d'essai (`/npc stresstest`) montre ce que coûtent des milliers de joueurs à
//! l'image ; ses paquets compacts (`BuildMsg::Crowd`) ne disent rien du réseau. Ici, ses
//! premiers PNJ (`game::CROWD_LINK_MAX` au plus) envoient leurs positions comme de vrais jeux :
//! chacun à la cadence qu'aurait son jeu (positions rapprochées comprises), par une ligne imitée
//! (retard, gigue, pertes rendues par paquets, comme sur TCP ou QUIC). Le jeu de l'OP les
//! regroupe dans `BuildMsg::CrowdLink` ; ce relais les traite une à une comme celles de vrais
//! joueurs (`zones::Build::pos_due`, `nearby` et `pos_fits`, `closest`). Elles vont à l'OP, qui
//! les voit arriver comme de vrais joueurs (cadence, lissage, liste des joueurs), et aux autres
//! PNJ. Chaque PNJ a sa file, servie par un fil à part comme la connexion d'un vrai joueur :
//! regroupée (`transport::Grouper`), chiffrée, comptée, jamais envoyée. D'où, au journal toutes
//! les 10 s, ce que le PC qui tient le relais aurait à envoyer si ces PNJ étaient de vrais
//! joueurs, ce que chacun recevrait, et le temps de calcul que ça coûte.
//!
//! Sécurité : des faux joueurs ne doivent jamais passer à côté des protections du relais.
//! - Aucun PNJ n'est une connexion ni un compte : rien n'est inscrit, rien n'est demandé aux
//!   relais fédérés, rien ne compte dans les plafonds de connexions ni d'inscriptions.
//! - Seulement d'un OP du monde dont la connexion vient de ce PC, sans tunnel (`Conn::local`,
//!   sans nœud iroh) : jamais de l'extérieur, même d'un OP.
//! - Rien ne sort du PC : les positions des PNJ ne vont qu'à l'OP qui les mène et aux files
//!   des autres PNJ, jamais aux autres joueurs (ni TURN gratuits, ni serveurs relais d'iroh,
//!   ni gardiens du dépôt) ; ils ne sont jamais dans les paires de la voie directe (elles ne
//!   prennent que des connexions par TURN, voir `passeurs::near_upkeep`).
//! - Ils ne sont pas dans les `positions` du monde (régions, fréquentation, modifications à
//!   remettre, provinces), seulement dans l'index à part de `zones::Build`.
//! - Leurs numéros sont hors de ceux des connexions (`BIT`) ; leurs noms sont donnés ici
//!   (« PNJ 12 » : l'espace n'est jamais dans un pseudo valable, aucun skin n'est demandé).
//! - Plafonnés (nombre, messages, positions, taille, file), vérifiés (places, distance à
//!   l'OP), partis après `GONE` sans nouvelles, et tous quand l'OP quitte le monde.
//! - Leurs positions écartées sont comptées ici, pas dans la santé du relais (ses alertes).

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, TrySendError};
use std::sync::Arc;
use std::time::{Duration, Instant};

use minelib_net::game;
use minelib_net::poses::Pose;
use minelib_net::proto;
use minelib_net::transport::{self, Grouper, PoseOf};

use super::State;

/// Bit des numéros de PNJ connectés : jamais celui d'une connexion (`State::next_id` part de
/// 1), ni d'un joueur d'un relais de région (`shard`, 40 bits de plus au plus).
pub(crate) const BIT: u64 = game::CROWD_LINK_BIT;
/// Bits du numéro du PNJ dans la foule de son OP (au-dessus : le numéro de l'OP).
const NPC_BITS: u32 = 9;
/// `CrowdLink` acceptés par seconde d'un OP (le jeu en envoie 256 au plus).
const RATE: u32 = 300;
/// Positions acceptées par seconde d'un OP, les deux sortes ensemble (`CROWD_LINK_MAX` PNJ à
/// `zones::POS_MAX_HZ` ; au-delà, elles ne sont pas lues).
const POSES_RATE: u32 = (game::CROWD_LINK_MAX as f32 * crate::zones::POS_MAX_HZ) as u32;
/// Un PNJ dont rien n'est venu depuis ce temps est parti.
const GONE: Duration = Duration::from_secs(5);
/// Messages en attente dans les files des PNJ, au plus (au-delà : perdus, comptés).
const QUEUE: usize = 1 << 18;
/// Une ligne au journal toutes les…
const LOG_EVERY: Duration = Duration::from_secs(10);
/// Sans PNJ depuis ce temps, le fil des files s'arrête ; une file où rien n'est venu depuis
/// ce temps est oubliée (son départ perdu, file pleine).
const IDLE: Duration = Duration::from_secs(30);
/// Refus redits à une même connexion au plus une fois par…
const DENY_EVERY: Duration = Duration::from_secs(1);

/// Ce numéro est-il celui d'un PNJ connecté ?
pub(crate) fn is_bot(id: u64) -> bool {
    id & BIT != 0
}

/// Le numéro du PNJ `npc` de l'OP `owner` (sa connexion).
fn bot_id(owner: u64, npc: u16) -> u64 {
    BIT | owner << NPC_BITS | u64::from(npc)
}

/// Le nom du PNJ `npc`, tel que les autres le voient.
fn bot_name(npc: u16) -> String {
    format!("PNJ {npc}")
}

/// Les PNJ connectés de ce relais.
#[derive(Default)]
pub(crate) struct Pnj {
    /// Par monde (sa salle) : l'OP qui y mène des PNJ connectés.
    rooms: HashMap<u64, Lead>,
    /// Les files des PNJ (un fil à part), ouvertes au premier PNJ.
    links: Option<Links>,
    /// Dernier refus dit à chaque connexion.
    denied: HashMap<u64, Instant>,
    upkeep_at: Option<Instant>,
    /// Dernière fois qu'il y avait des PNJ (le fil s'arrête `IDLE` après).
    busy_at: Option<Instant>,
}

/// Un OP qui mène des PNJ connectés dans un monde.
struct Lead {
    owner: u64,
    rate: (Instant, u32),
    poses: (Instant, u32),
    /// Ses PNJ : dernière position reçue, et leur nom.
    bots: HashMap<u16, (Instant, String)>,
}

/// Le fil qui sert les files des PNJ, et ce que ce relais et lui comptent.
struct Links {
    tx: SyncSender<ToLinks>,
    counts: Arc<Counts>,
}

enum ToLinks {
    /// Une position à remettre au PNJ (déposée à cet instant).
    Pose(u64, Arc<PoseOf>, Instant),
    /// Ce PNJ est parti : sa file avec lui.
    Gone(u64),
}

/// Ce qui est compté depuis la dernière ligne du journal (remis à zéro par elle).
#[derive(Default)]
struct Counts {
    /// PNJ menés en ce moment (tous les OP).
    bots: AtomicU64,
    /// Côté relais : `CrowdLink` reçus, positions lues (et dont rapprochées), écartées par la
    /// cadence (`pos_due`, `pos_fits` : comme pour un vrai joueur), écartées faute de place
    /// (`POSES_RATE`, `RATE`), refusées (illisibles, hors de portée de l'OP, numéro trop
    /// grand).
    messages: AtomicU64,
    poses: AtomicU64,
    close: AtomicU64,
    cadence: AtomicU64,
    rate: AtomicU64,
    refused: AtomicU64,
    /// Remises : à l'OP (une vraie connexion), aux files des PNJ ; positions de vrais joueurs
    /// remises aux files des PNJ ; perdues (file pleine).
    to_lead: AtomicU64,
    to_bots: AtomicU64,
    from_players: AtomicU64,
    full: AtomicU64,
    /// Temps de calcul (ns) : sous le verrou du relais, et dans le fil des files.
    lock_ns: AtomicU64,
    thread_ns: AtomicU64,
    /// Ce que les files des PNJ auraient envoyé : octets (chiffrés, avec leur longueur),
    /// paquets.
    bytes: AtomicU64,
    packets: AtomicU64,
}

fn add(c: &AtomicU64, n: u64) {
    c.fetch_add(n, Ordering::Relaxed);
}

fn take(c: &AtomicU64) -> u64 {
    c.swap(0, Ordering::Relaxed)
}

impl Pnj {
    /// Une position de vrai joueur pour `m`, si c'est un PNJ connecté (sinon rien) : dans
    /// sa file, comme chez un vrai joueur.
    pub(crate) fn to_bot(&self, m: u64, pose: &Arc<PoseOf>) {
        if !is_bot(m) {
            return;
        }
        if let Some(l) = &self.links {
            if l.send(m, pose) {
                add(&l.counts.from_players, 1);
            }
        }
    }
}

impl Links {
    fn start() -> Option<Self> {
        let (tx, rx) = std::sync::mpsc::sync_channel(QUEUE);
        let counts = Arc::new(Counts::default());
        let c = counts.clone();
        std::thread::Builder::new()
            .name("relais : PNJ connectés".into())
            .spawn(move || serve(rx, c))
            .ok()?;
        Some(Self { tx, counts })
    }

    /// Dépose une position dans la file du PNJ `m` ; faux si elle est pleine.
    fn send(&self, m: u64, pose: &Arc<PoseOf>) -> bool {
        match self
            .tx
            .try_send(ToLinks::Pose(m, pose.clone(), Instant::now()))
        {
            Ok(()) => true,
            Err(TrySendError::Full(_)) | Err(TrySendError::Disconnected(_)) => {
                add(&self.counts.full, 1);
                false
            }
        }
    }
}

/// Un `CrowdLink` de la connexion `id` (`pseudo` : celui de sa session), arrivé dans sa salle
/// `rid` avec ses positions.
pub(crate) fn request(
    st: &mut State,
    rid: Option<u64>,
    id: u64,
    pseudo: &str,
    normal: Vec<u8>,
    close: Vec<u8>,
) {
    let t0 = Instant::now();
    if let Err(why) = admit(st, rid, id, pseudo) {
        deny(st, rid, id, why);
        return;
    }
    let Some(rid) = rid else {
        return;
    };
    let now = Instant::now();
    // La place de l'OP telle que ce relais la tient (pas ce qu'il dit) : ses PNJ restent à
    // `CROWD_CHUNKS` chunks de lui au plus, comme sa foule. Pas encore connue (il vient
    // d'entrer) : rien pour l'instant.
    let Some(center) = st
        .rooms
        .get(&rid)
        .and_then(|r| r.build.positions.get(&id).copied())
    else {
        return;
    };
    if st.pnj.links.is_none() {
        st.pnj.links = Links::start();
    }
    let Some(counts) = st.pnj.links.as_ref().map(|l| l.counts.clone()) else {
        return;
    };
    // (Ceux d'un OP parti, que l'entretien n'a pas encore vus partir.)
    if st.pnj.rooms.get(&rid).is_some_and(|l| l.owner != id) {
        drop_lead(st, rid);
    }
    let lead = st.pnj.rooms.entry(rid).or_insert_with(|| Lead {
        owner: id,
        rate: (now, 0),
        poses: (now, 0),
        bots: HashMap::new(),
    });
    add(&counts.messages, 1);
    let sized = normal.len() + close.len() <= game::CROWD_LINK_MAX_BYTES;
    if !sized || !super::within_rate(&mut lead.rate, RATE) {
        add(&counts.rate, 1);
        return;
    }
    let (Some(normal), Some(close)) = (
        minelib_net::poses::unpack_poses(&normal),
        minelib_net::poses::unpack_poses(&close),
    ) else {
        add(&counts.refused, 1);
        return;
    };
    // (Les positions pour tous d'abord : elles vont le plus loin.)
    let all = normal
        .into_iter()
        .map(|e| (e, false))
        .chain(close.into_iter().map(|e| (e, true)));
    let mut todo: Vec<(u16, Pose, bool)> = Vec::new();
    for ((npc, _, pose), is_close) in all {
        if !super::within_rate(&mut lead.poses, POSES_RATE) {
            add(&counts.rate, 1);
            continue;
        }
        let near = proto::chunks_within(
            proto::chunk_at(pose.pos[0], pose.pos[2]),
            center,
            game::CROWD_CHUNKS,
        );
        let Some(npc) = u16::try_from(npc)
            .ok()
            .filter(|&n| usize::from(n) < game::CROWD_LINK_MAX && near)
        else {
            add(&counts.refused, 1);
            continue;
        };
        let fresh = !lead.bots.contains_key(&npc);
        lead.bots
            .entry(npc)
            .and_modify(|b| b.0 = now)
            .or_insert_with(|| (now, bot_name(npc)));
        if fresh {
            add(&counts.bots, 1);
        }
        todo.push((npc, pose, is_close));
        add(&counts.poses, 1);
        if is_close {
            add(&counts.close, 1);
        }
    }
    st.pnj.busy_at = Some(now);
    for (npc, pose, is_close) in todo {
        diffuse(st, rid, id, npc, pose, is_close, &counts);
    }
    add(&counts.lock_ns, t0.elapsed().as_nanos() as u64);
}

/// Pourquoi la connexion `id` ne peut pas mener de PNJ connectés dans sa salle `rid` (rien :
/// elle peut).
fn admit(st: &State, rid: Option<u64>, id: u64, pseudo: &str) -> Result<(), u8> {
    let room = rid
        .and_then(|r| st.rooms.get(&r))
        .filter(|r| r.kind == 1 && r.province.is_none())
        .ok_or(game::CROWD_LINK_NOT_HERE)?;
    if !st.servers.is_op(&room.server, &room.creator, pseudo) {
        return Err(game::CROWD_LINK_NOT_OP);
    }
    // Venue de ce PC, et pas par le tunnel (un nœud iroh sur ce PC compte pour l'extérieur).
    let here = st
        .conns
        .get(&id)
        .is_some_and(|c| c.local && c.tunnel_node.is_none() && c.room == rid);
    if !here {
        return Err(game::CROWD_LINK_NOT_LOCAL);
    }
    if id >= 1 << (62 - NPC_BITS) {
        return Err(game::CROWD_LINK_NOT_HERE);
    }
    // Un autre OP les mène déjà dans ce monde (et il est encore là).
    let taken = rid
        .and_then(|r| st.pnj.rooms.get(&r))
        .is_some_and(|l| l.owner != id && st.conns.contains_key(&l.owner));
    if taken {
        return Err(game::CROWD_LINK_TAKEN);
    }
    Ok(())
}

/// Refus, à la connexion `id` seule (au plus une fois par `DENY_EVERY`) ; les PNJ qu'elle
/// menait dans sa salle partent.
fn deny(st: &mut State, rid: Option<u64>, id: u64, why: u8) {
    if let Some(r) = rid {
        if st.pnj.rooms.get(&r).is_some_and(|l| l.owner == id) {
            drop_lead(st, r);
        }
    }
    let now = Instant::now();
    if st
        .pnj
        .denied
        .get(&id)
        .is_some_and(|t| now.duration_since(*t) < DENY_EVERY)
    {
        return;
    }
    if st.pnj.denied.len() > st.conns.len() + 64 {
        let conns = &st.conns;
        st.pnj.denied.retain(|k, _| conns.contains_key(k));
    }
    // (Au journal la première fois seulement : un jeu modifié qui insiste ne le remplit pas.)
    if st.pnj.denied.insert(id, now).is_none() {
        log::info!("PNJ connectés de la connexion {id} refusés ({why})");
    }
    if let Some(c) = st.conns.get(&id) {
        super::push_zone(
            &c.tx,
            [0, 0],
            game::encode(&game::BuildMsg::CrowdLinkDenied { why }),
        );
    }
}

/// La position d'un PNJ, comme celle d'un vrai joueur (`Request::Nearby` pour tous,
/// `Request::NearbyClose` pour les plus proches) : à l'OP s'il est parmi ceux qui la
/// reçoivent, et aux files des PNJ parmi eux. Jamais aux autres joueurs.
fn diffuse(
    st: &mut State,
    rid: u64,
    owner: u64,
    npc: u16,
    pose: Pose,
    close: bool,
    counts: &Counts,
) {
    let bot = bot_id(owner, npc);
    let (Some(room), Some(links)) = (st.rooms.get_mut(&rid), st.pnj.links.as_ref()) else {
        return;
    };
    if !room.build.pos_due(bot) {
        add(&counts.cadence, 1);
        return;
    }
    let chunk = proto::chunk_at(pose.pos[0], pose.pos[2]);
    room.build.bot_place(bot, Some(chunk));
    let to = if close {
        room.build.closest(bot, chunk, |_| true)
    } else {
        let near = room.build.nearby(bot, chunk, 1);
        if !room.build.pos_fits(bot, near.len()) {
            add(&counts.cadence, 1);
            return;
        }
        near
    };
    let Some(name) = st
        .pnj
        .rooms
        .get(&rid)
        .and_then(|l| l.bots.get(&npc))
        .map(|b| b.1.clone())
    else {
        return;
    };
    let p = Arc::new(PoseOf {
        id: bot,
        name,
        pose,
        close,
        star: false,
    });
    for m in to {
        if is_bot(m) {
            if links.send(m, &p) {
                add(&counts.to_bots, 1);
            }
        } else if m == owner {
            if let Some(c) = st.conns.get(&m) {
                transport::push_pose(&c.tx, &p);
                add(&counts.to_lead, 1);
            }
        }
    }
}

/// Le PNJ `npc` de l'OP de la salle `rid` part (sa place, ses comptes, sa file).
fn drop_bot(st: &mut State, rid: u64, owner: u64, npc: u16) {
    let bot = bot_id(owner, npc);
    if let Some(r) = st.rooms.get_mut(&rid) {
        r.build.bot_place(bot, None);
    }
    if let Some(l) = &st.pnj.links {
        let _ = l.tx.try_send(ToLinks::Gone(bot));
        // (v459) Un de moins, sans passer sous zéro. Avant : `fetch_update`, que les Rust
        // récents disent remplacée (`try_update`) à chaque compilation (Docker, 6 décembre).
        // Une boucle simple fait pareil avec tous les Rust.
        let bots = &l.counts.bots;
        let mut n = bots.load(Ordering::Relaxed);
        while n > 0 {
            match bots.compare_exchange_weak(n, n - 1, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(_) => break,
                Err(v) => n = v,
            }
        }
    }
}

/// Tous les PNJ de l'OP de la salle `rid` partent.
fn drop_lead(st: &mut State, rid: u64) {
    let Some(lead) = st.pnj.rooms.remove(&rid) else {
        return;
    };
    for npc in lead.bots.keys() {
        drop_bot(st, rid, lead.owner, *npc);
    }
}

/// Entretien (appelé souvent, travaille au plus quatre fois par seconde) : les PNJ sans
/// nouvelles depuis `GONE` partent ; tous ceux d'un OP qui n'est plus là (déconnecté, sorti du
/// monde, plus OP, monde fermé) aussi ; sans PNJ depuis `IDLE`, le fil des files s'arrête.
pub(crate) fn upkeep(st: &mut State) {
    let now = Instant::now();
    if st
        .pnj
        .upkeep_at
        .is_some_and(|t| now.duration_since(t) < Duration::from_millis(250))
    {
        return;
    }
    st.pnj.upkeep_at = Some(now);
    let rids: Vec<u64> = st.pnj.rooms.keys().copied().collect();
    for rid in rids {
        let Some(owner) = st.pnj.rooms.get(&rid).map(|l| l.owner) else {
            continue;
        };
        let pseudo = st.conns.get(&owner).and_then(|c| c.pseudo.clone());
        let stays = pseudo.is_some_and(|p| admit(st, Some(rid), owner, &p).is_ok());
        if !stays {
            drop_lead(st, rid);
            continue;
        }
        let old: Vec<u16> = st.pnj.rooms.get(&rid).map_or_else(Vec::new, |l| {
            l.bots
                .iter()
                .filter(|(_, b)| now.duration_since(b.0) >= GONE)
                .map(|(n, _)| *n)
                .collect()
        });
        for npc in old {
            if let Some(l) = st.pnj.rooms.get_mut(&rid) {
                l.bots.remove(&npc);
            }
            drop_bot(st, rid, owner, npc);
        }
        if st.pnj.rooms.get(&rid).is_some_and(|l| l.bots.is_empty()) {
            st.pnj.rooms.remove(&rid);
        }
    }
    if !st.pnj.rooms.is_empty() {
        st.pnj.busy_at = Some(now);
    } else if st.pnj.busy_at.is_none_or(|t| now.duration_since(t) >= IDLE) {
        // (Le fil voit sa file fermée : il écrit sa dernière ligne et s'arrête.)
        st.pnj.links = None;
    }
}

/// Le fil des files des PNJ : chaque PNJ a la sienne, servie comme celle d'un vrai joueur
/// (`tasks::Link::recv_any`) : positions regroupées, paquet dû envoyé (ici chiffré et compté
/// seulement).
fn serve(rx: Receiver<ToLinks>, counts: Arc<Counts>) {
    // Par PNJ : sa file, les octets qu'elle a envoyés depuis la dernière ligne, la dernière
    // fois que quelque chose y est venu.
    let mut links: HashMap<u64, (Grouper, u64, Instant)> = HashMap::new();
    let mut noise = cipher();
    let mut frame = vec![0u8; transport::MAX];
    let mut waiting = false;
    let mut scan_at = Instant::now();
    let mut log_at = Instant::now() + LOG_EVERY;
    let mut since = Instant::now();
    loop {
        let now = Instant::now();
        let wait = if waiting {
            scan_at.saturating_duration_since(now)
        } else {
            Duration::from_millis(100)
        }
        .min(log_at.saturating_duration_since(now));
        let first = match rx.recv_timeout(wait) {
            Ok(m) => Some(m),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => {
                report(&counts, &mut links, since.elapsed());
                return;
            }
        };
        let t0 = Instant::now();
        // Ce qui est arrivé entre-temps, d'un coup (comme une connexion vide sa file).
        let mut next = first;
        let mut n = 0;
        while let Some(m) = next.take() {
            match m {
                ToLinks::Pose(id, p, at) => {
                    let l = links.entry(id).or_insert_with(|| (Grouper::new(), 0, at));
                    l.2 = at;
                    if l.0.add_pose(p, at) {
                        l.0.pack(|| None);
                        l.1 += drain(&mut l.0, &mut noise, &mut frame, &counts);
                    }
                    waiting = true;
                }
                ToLinks::Gone(id) => {
                    links.remove(&id);
                }
            }
            n += 1;
            if n < 4096 {
                next = rx.try_recv().ok();
            }
        }
        let now = Instant::now();
        if waiting && now >= scan_at {
            waiting = false;
            for l in links.values_mut() {
                if l.0.due().is_some_and(|d| now >= d) {
                    l.0.pack(|| None);
                    l.1 += drain(&mut l.0, &mut noise, &mut frame, &counts);
                }
                waiting |= l.0.waiting();
            }
            scan_at = now + Duration::from_millis(1);
        }
        add(&counts.thread_ns, t0.elapsed().as_nanos() as u64);
        if now >= log_at {
            report(&counts, &mut links, since.elapsed());
            links.retain(|_, l| now.duration_since(l.2) < IDLE);
            since = now;
            log_at = now + LOG_EVERY;
        }
    }
}

/// Les paquets prêts d'une file : chiffrés comme sur une vraie connexion, comptés (avec leur
/// longueur), jamais envoyés. Renvoie leurs octets.
fn drain(
    g: &mut Grouper,
    noise: &mut Option<snow::TransportState>,
    frame: &mut [u8],
    counts: &Counts,
) -> u64 {
    let mut bytes = 0;
    while let Some(plain) = g.next_ready() {
        let sealed = match noise.as_mut() {
            Some(s) if plain.len() + 16 <= frame.len() => s.write_message(&plain, frame).ok(),
            _ => None,
        };
        bytes += sealed.unwrap_or(plain.len() + 16) as u64 + 2;
        add(&counts.packets, 1);
    }
    add(&counts.bytes, bytes);
    bytes
}

/// Un chiffrement de connexion comme celui du relais (`transport::PATTERN`), pour que les
/// files des PNJ coûtent ce que coûte une vraie connexion. Poignée de main faite ici, entre
/// deux bouts en mémoire.
fn cipher() -> Option<snow::TransportState> {
    let params: snow::params::NoiseParams = transport::PATTERN.parse().ok()?;
    let (a_key, _) = transport::generate_static();
    let (b_key, _) = transport::generate_static();
    let mut a = snow::Builder::new(params.clone())
        .local_private_key(&a_key)
        .build_initiator()
        .ok()?;
    let mut b = snow::Builder::new(params)
        .local_private_key(&b_key)
        .build_responder()
        .ok()?;
    let (mut msg, mut out) = (vec![0u8; 1024], vec![0u8; 1024]);
    let n = a.write_message(&[], &mut msg).ok()?;
    b.read_message(&msg[..n], &mut out).ok()?;
    let n = b.write_message(&[], &mut msg).ok()?;
    a.read_message(&msg[..n], &mut out).ok()?;
    let n = a.write_message(&[], &mut msg).ok()?;
    b.read_message(&msg[..n], &mut out).ok()?;
    b.into_transport_mode().ok()
}

/// Une ligne au journal : ce qui s'est passé depuis la dernière (`secs`).
fn report(counts: &Counts, links: &mut HashMap<u64, (Grouper, u64, Instant)>, secs: Duration) {
    let s = secs.as_secs_f64().max(0.001);
    let per = |c: &AtomicU64| take(c) as f64 / s;
    let bots = counts.bots.load(Ordering::Relaxed);
    let (messages, poses, close) = (
        per(&counts.messages),
        per(&counts.poses),
        per(&counts.close),
    );
    let (cadence, rate, refused) = (
        per(&counts.cadence),
        per(&counts.rate),
        per(&counts.refused),
    );
    let (to_lead, to_bots) = (per(&counts.to_lead), per(&counts.to_bots));
    let (from_players, full) = (per(&counts.from_players), per(&counts.full));
    let lock_ms = take(&counts.lock_ns) as f64 / 1e6 / s;
    let thread_ms = take(&counts.thread_ns) as f64 / 1e6 / s;
    let mbits = take(&counts.bytes) as f64 * 8.0 / 1e6 / s;
    let packets = per(&counts.packets);
    // Par PNJ : ce que sa file a envoyé (ceux qui ont reçu quelque chose).
    let per_bot: Vec<f64> = links
        .values_mut()
        .map(|l| std::mem::take(&mut l.1) as f64 * 8.0 / 1e3 / s)
        .filter(|&k| k > 0.0)
        .collect();
    let avg = if per_bot.is_empty() {
        0.0
    } else {
        per_bot.iter().sum::<f64>() / per_bot.len() as f64
    };
    let max = per_bot.iter().fold(0.0f64, |m, &k| m.max(k));
    if bots == 0 && poses == 0.0 && to_bots == 0.0 && mbits == 0.0 {
        return;
    }
    log::info!(
        "PNJ connectés ({s:.0} s) : {bots} PNJ ; reçus de l'OP {poses:.0} positions par seconde \
         (dont {close:.0} rapprochées) en {messages:.0} messages ; écartées {cadence:.0}/s par \
         la cadence (comme pour un vrai joueur), {rate:.0}/s au-delà des limites, {refused:.0}/s \
         refusées ; remises {to_lead:.0}/s à l'OP, {to_bots:.0}/s aux PNJ, {from_players:.0}/s des \
         vrais joueurs aux PNJ ; ce que les PNJ recevraient : {mbits:.2} Mbit/s en {packets:.0} \
         paquets par seconde, {avg:.0} kbit/s par PNJ en moyenne, {max:.0} au plus ; calcul : \
         {lock_ms:.1} ms par seconde sous le verrou du relais, {thread_ms:.1} ms pour les files \
         des PNJ ; perdues (file pleine) {full:.0}/s"
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{start, Config};
    use minelib_net::client::{Client, Cmd, Event};
    use minelib_net::proto::Request;
    use std::net::{SocketAddr, TcpListener, TcpStream};

    type Link = std::sync::mpsc::Sender<transport::Inbound>;

    fn wait(c: &Client, pred: impl Fn(&Event) -> bool) -> Event {
        let t = Instant::now();
        loop {
            if let Some(e) = c.poll() {
                if pred(&e) {
                    return e;
                }
                if let Event::Error(m) = &e {
                    panic!("erreur : {m}");
                }
            }
            assert!(t.elapsed() < Duration::from_secs(30), "délai dépassé");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// Ce qu'un joueur reçoit pendant `ms` : les positions de PNJ connectés (numéro, nom s'il
    /// est dit) et les refus.
    fn heard(c: &Client, ms: u64) -> (Vec<(u64, Option<String>)>, Vec<u8>) {
        let (mut bots, mut denied) = (Vec::new(), Vec::new());
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            match c.poll() {
                Some(Event::FromZone { data, .. }) => match game::decode::<game::BuildMsg>(&data) {
                    Some(game::BuildMsg::Poses(p)) => {
                        for (id, name, _) in minelib_net::poses::unpack_poses(&p).unwrap() {
                            if is_bot(id) {
                                bots.push((id, name));
                            }
                        }
                    }
                    Some(game::BuildMsg::CrowdLinkDenied { why }) => denied.push(why),
                    _ => {}
                },
                Some(_) => {}
                None => std::thread::sleep(Duration::from_millis(2)),
            }
        }
        (bots, denied)
    }

    fn pose_at(x: f64, z: f64) -> Pose {
        Pose {
            pos: [x, 70.0, z],
            yaw: 0.0,
            pitch: 0.0,
            crouch: 0.0,
            speed: 4.0,
            ping: None,
            held: 0,
        }
    }

    fn link(normal: &[(u64, Pose)], close: &[(u64, Pose)]) -> Request {
        let pack = |v: &[(u64, Pose)]| {
            let mut e: Vec<(u64, Option<&str>, Pose)> =
                v.iter().map(|(i, p)| (*i, None, *p)).collect();
            minelib_net::poses::pack_poses(&mut e)
        };
        Request::Nearby {
            chunk: [0, 0],
            data: game::encode(&game::BuildMsg::CrowdLink {
                normal: pack(normal),
                close: pack(close),
            }),
        }
    }

    /// Le tunnel en court : une porte locale qui donne `preamble` au relais, puis laisse tout
    /// passer dans les deux sens.
    fn door(relay: SocketAddr, preamble: Vec<u8>) -> SocketAddr {
        use std::io::{Read, Write};
        fn pass(mut from: TcpStream, mut to: TcpStream) {
            let mut buf = [0u8; 16 * 1024];
            loop {
                match from.read(&mut buf) {
                    Ok(0) | Err(_) => {
                        let _ = to.shutdown(std::net::Shutdown::Both);
                        return;
                    }
                    Ok(n) => {
                        if to.write_all(&buf[..n]).is_err() {
                            return;
                        }
                    }
                }
            }
        }
        let door = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = door.local_addr().unwrap();
        std::thread::spawn(move || {
            for c in door.incoming().flatten() {
                let Ok(mut up) = TcpStream::connect(relay) else {
                    continue;
                };
                up.write_all(&preamble).unwrap();
                let (c2, up2) = (c.try_clone().unwrap(), up.try_clone().unwrap());
                std::thread::spawn(move || pass(c2, up2));
                std::thread::spawn(move || pass(up, c));
            }
        });
        addr
    }

    struct World {
        h: crate::Handle,
        dir: std::path::PathBuf,
        room: u64,
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn world() -> (World, Client, Link) {
        let dir = std::env::temp_dir().join(format!("minelib-pnj-{}", rand::random::<u32>()));
        let h = start(Config {
            dir: dir.clone(),
            bind: "127.0.0.1:0".into(),
            pow_bits: 4,
            name: "essai".into(),
        })
        .unwrap();
        let (c, l) = login(&h.addr.to_string(), &h, "Createur");
        c.send(Cmd::Host {
            kind: 1,
            name: "Monde".into(),
            map: "monde".into(),
            map_sig: [6; 32],
            max_players: 0,
            seed: 0,
            terrain: 0,
        });
        let room = match wait(&c, |e| matches!(e, Event::Hosted(_))) {
            Event::Hosted(r) => r,
            _ => unreachable!(),
        };
        transport::push(&l, &Request::Position { chunk: [0, 0] });
        (World { h, dir, room }, c, l)
    }

    fn login(addr: &str, h: &crate::Handle, pseudo: &str) -> (Client, Link) {
        let c = Client::spawn(addr.to_string(), Some(h.public));
        c.send(Cmd::Register {
            pseudo: pseudo.into(),
            password: "motdepasse".into(),
        });
        let l = match wait(&c, |e| matches!(e, Event::Link(_))) {
            Event::Link(l) => l,
            _ => unreachable!(),
        };
        wait(&c, |e| matches!(e, Event::LoggedIn { .. }));
        (c, l)
    }

    /// Les PNJ connectés d'un OP de ce PC : leurs positions lui reviennent comme celles de
    /// vrais joueurs (numéros à part, noms donnés par le relais), et vont aux files des autres
    /// PNJ ; un autre joueur n'en reçoit rien, mais ses positions vont aux PNJ. L'OP parti,
    /// ils partent tous.
    #[test]
    fn connected_npcs_reach_their_op_and_each_other_and_never_another_player() {
        let (w, op, oplink) = world();
        let (eve, elink) = login(&w.h.addr.to_string(), &w.h, "Eve");
        eve.send(Cmd::Join(w.room));
        wait(&eve, |e| matches!(e, Event::Joined { .. }));
        transport::push(&elink, &Request::Position { chunk: [0, 0] });
        std::thread::sleep(Duration::from_millis(100));
        let normal: Vec<(u64, Pose)> = (0..4).map(|i| (i, pose_at(4.0 + i as f64, 8.0))).collect();
        transport::push(&oplink, &link(&normal, &[(0, pose_at(4.5, 8.0))]));
        let (bots, denied) = heard(&op, 400);
        assert!(denied.is_empty(), "{denied:?}");
        let mut ids: Vec<u64> = bots.iter().map(|b| b.0).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 4, "{bots:?}");
        assert!(
            bots.iter().any(|b| b.1.as_deref() == Some("PNJ 3")),
            "{bots:?}"
        );
        for (_, name) in &bots {
            if let Some(n) = name {
                assert!(!minelib_net::proto::valid_pseudo(n), "{n}");
            }
        }
        // Eve, tout près, n'en reçoit rien.
        let (seen, _) = heard(&eve, 300);
        assert!(seen.is_empty(), "{seen:?}");
        // Ses positions vont aux PNJ (leurs files) ; celles des PNJ aussi.
        transport::push(
            &elink,
            &Request::Nearby {
                chunk: [0, 0],
                data: game::encode(&game::BuildMsg::Player {
                    pseudo: String::new(),
                    pos: [6.0, 70.0, 6.0],
                    yaw: 0.0,
                    pitch: 0.0,
                    crouch: 0.0,
                    speed: 0.0,
                    ping: 0,
                    held: 0,
                }),
            },
        );
        std::thread::sleep(Duration::from_millis(200));
        {
            let st = w.h.state.lock().unwrap();
            let lead = st.pnj.rooms.get(&w.room).expect("menés");
            assert_eq!(lead.bots.len(), 4);
            assert_eq!(st.rooms[&w.room].build.bot_count(), 4);
            // (Pas dans les positions du monde : régions, fréquentation, modifications.)
            assert_eq!(st.rooms[&w.room].build.positions.len(), 2);
            let c = &st.pnj.links.as_ref().unwrap().counts;
            assert!(c.to_bots.load(Ordering::Relaxed) > 0);
            assert!(c.from_players.load(Ordering::Relaxed) > 0);
            assert!(c.to_lead.load(Ordering::Relaxed) >= 4);
        }
        // L'OP s'en va : ses PNJ avec lui.
        drop(op);
        drop(oplink);
        let t = Instant::now();
        loop {
            {
                let st = w.h.state.lock().unwrap();
                if st.pnj.rooms.is_empty()
                    && st
                        .rooms
                        .get(&w.room)
                        .is_none_or(|r| r.build.bot_count() == 0)
                {
                    break;
                }
            }
            assert!(t.elapsed() < Duration::from_secs(10), "PNJ restés");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Refusés : à un joueur qui n'est pas OP ; à un OP venu par le tunnel (d'une autre
    /// adresse, ou d'un nœud iroh sur ce PC) ; des positions loin de l'OP, un numéro trop
    /// grand. Rien n'en sort.
    #[test]
    fn connected_npcs_are_refused_from_outside_and_to_non_ops() {
        let (w, op, oplink) = world();
        let (eve, elink) = login(&w.h.addr.to_string(), &w.h, "Eve");
        eve.send(Cmd::Join(w.room));
        wait(&eve, |e| matches!(e, Event::Joined { .. }));
        transport::push(&elink, &Request::Position { chunk: [0, 0] });
        std::thread::sleep(Duration::from_millis(100));
        transport::push(&elink, &link(&[(0, pose_at(4.0, 4.0))], &[]));
        let (seen, denied) = heard(&eve, 300);
        assert!(seen.is_empty());
        assert_eq!(denied, vec![game::CROWD_LINK_NOT_OP]);
        // Loin de l'OP (30 chunks), numéro trop grand : rien.
        let far = (16.0 * 30.0) + 8.0;
        transport::push(
            &oplink,
            &link(
                &[
                    (1, pose_at(far, 8.0)),
                    (game::CROWD_LINK_MAX as u64, pose_at(8.0, 8.0)),
                ],
                &[],
            ),
        );
        let (seen, denied) = heard(&op, 300);
        assert!(seen.is_empty() && denied.is_empty(), "{seen:?} {denied:?}");
        assert!(w
            .h
            .state
            .lock()
            .unwrap()
            .pnj
            .rooms
            .get(&w.room)
            .is_none_or(|l| l.bots.is_empty()));
        // Par le tunnel : d'une autre adresse, et d'un nœud iroh de ce PC.
        for (pseudo, preamble) in [
            ("Dehors", minelib_p2p::preamble("203.0.113.7")),
            ("Noeud", minelib_p2p::preamble_from("127.0.0.1", &[9; 32])),
        ] {
            let addr = door(w.h.addr, preamble);
            let (c, l) = login(&addr.to_string(), &w.h, pseudo);
            c.send(Cmd::Host {
                kind: 1,
                name: format!("Monde de {pseudo}"),
                map: "monde".into(),
                map_sig: [7; 32],
                max_players: 0,
                seed: 0,
                terrain: 0,
            });
            wait(&c, |e| matches!(e, Event::Hosted(_)));
            transport::push(&l, &Request::Position { chunk: [0, 0] });
            std::thread::sleep(Duration::from_millis(100));
            transport::push(&l, &link(&[(0, pose_at(4.0, 4.0))], &[]));
            let (seen, denied) = heard(&c, 300);
            assert!(seen.is_empty(), "{pseudo} : {seen:?}");
            assert_eq!(denied, vec![game::CROWD_LINK_NOT_LOCAL], "{pseudo}");
        }
        let st = w.h.state.lock().unwrap();
        assert!(st.pnj.rooms.values().all(|l| l.bots.is_empty()));
        assert!(st.rooms.values().all(|r| r.build.bot_count() == 0));
    }
}
