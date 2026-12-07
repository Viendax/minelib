//! (v485) La voie iroh d'une partie FPS, vue du jeu (le transport : `minelib_p2p::voie`).
//!
//! Les positions et états que l'hôte envoie à un invité, et les entrées de l'invité, partent
//! en datagrammes dans la connexion iroh que le tunnel de l'invité vers le relais du PC de
//! l'hôte a déjà ouverte : par les serveurs relais d'iroh, environ 30 octets de moins par
//! mise à jour que par le canal du relais (ni son chiffrement en plus de celui de la
//! connexion, ni les en-têtes du flux), et un paquet perdu ne retient pas les suivants. Les
//! messages sont ceux de la voie rapide des passeurs (différences sur une base que l'invité
//! a confirmée), et l'hôte s'en sert de la même façon : un état complet de temps en temps
//! part aussi par le relais, qui reste la référence.
//!
//! Qui est qui : l'hôte donne à chaque invité, par le canal du relais (`ToPeer::Way`), les
//! nœuds de son PC et un secret tiré au hasard. L'invité renvoie ce secret dans un
//! datagramme, depuis son nœud, à l'un de ces nœuds : l'hôte lie alors cet invité au nœud
//! d'où le secret est venu (la connexion prouve le nœud). Seul cet invité connaît son secret,
//! et il ne le donne qu'aux nœuds que l'hôte lui a nommés ; il ne croit que ce qui vient de
//! ce nœud-là. Les datagrammes sont chiffrés de bout en bout par la connexion (TLS 1.3 entre
//! les clés des deux nœuds) : les serveurs relais d'iroh n'en voient que des paquets
//! scellés, comme avant. Aucune connexion de plus, aucune adresse de plus.

use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// Premier octet d'un datagramme de la voie : l'invité donne son secret à l'hôte.
pub const HELLO: u8 = 0xD1;
/// Un datagramme de jeu : les 3 bits du haut de son premier octet. Puis `HEARS` : celui qui
/// écrit a reçu un datagramme de l'autre depuis moins de `FRESH` ; `CARRY` : des messages
/// sûrs suivent (de l'hôte : `HostWays::queue`), ou l'accusé de ceux reçus (de l'invité) ;
/// dans les 3 bits du bas, le premier octet du message de jeu s'il est petit (moins de
/// `WHOLE` : un octet de gagné à chaque mise à jour), sinon `WHOLE` et le message entier.
/// Sans message : seulement de quoi se savoir vivants (et les messages sûrs).
pub const GAME: u8 = 0xE0;
const HEARS: u8 = 0x10;
const CARRY: u8 = 0x08;
const WHOLE: u8 = 0x07;

fn is_game(d: &[u8]) -> bool {
    d.first().is_some_and(|&b| b & 0xE0 == GAME)
}

/// Un message sûr qui n'est pas accusé est redit au bout de… (au moins ; voir `PeerWay::srtt`).
const RETRY_MIN: Duration = Duration::from_millis(60);
/// Encore sans accusé au bout de… : il part par le relais (`HostWays::overdue`).
const GIVE_UP: Duration = Duration::from_secs(1);
/// Un message sûr attend au plus… un datagramme qui parte de toute façon (une mise à jour).
const RIDE: Duration = Duration::from_millis(10);
/// Octets de messages sûrs dans un datagramme, au plus.
const CARRY_MAX: usize = 700;

fn put_var(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn get_var(inp: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = inp.split_first()?;
        *inp = rest;
        v |= u64::from(b & 0x7F) << shift;
        if b < 0x80 {
            return Some(v);
        }
    }
    None
}

/// Le message de jeu d'un datagramme, après sa partie sûre (`rest`) : son premier octet était
/// peut-être dans celui du datagramme.
fn game_message(head: u8, rest: &[u8]) -> Vec<u8> {
    match head & WHOLE {
        WHOLE => rest.to_vec(),
        x => {
            let mut v = Vec::with_capacity(rest.len() + 1);
            v.push(x);
            v.extend_from_slice(rest);
            v
        }
    }
}
/// Un bout est tenu pour vivant s'il a écrit depuis moins de…
pub const FRESH: Duration = Duration::from_millis(400);
/// L'invité redit son secret, tant que l'hôte ne lui écrit pas, toutes les…
const HELLO_EVERY: Duration = Duration::from_millis(250);
/// …pendant au plus (ensuite : par le relais seulement, comme avant).
const HELLO_FOR: Duration = Duration::from_secs(20);
/// Sans rien d'autre à dire, chaque bout écrit tout de même au moins toutes les…
const KEEP_EVERY: Duration = Duration::from_millis(100);
/// Juste après la liaison, l'hôte écrit par la voie sans attendre que l'invité dise
/// l'entendre (il ne peut le dire qu'après avoir reçu), pendant…
const START_GRACE: Duration = Duration::from_millis(600);
/// Voie liée mais qui ne porte plus (l'invité ne nous entend plus) : un message par elle quand
/// même, au plus toutes les… (il part aussi par le relais), pour savoir quand elle repasse.
const PROBE_EVERY: Duration = Duration::from_millis(250);

/// Le transport de la voie : `Iroh` dans le jeu, un autre dans les essais.
pub trait Link: Send + Sync {
    /// Les nœuds de ce programme qui servent un relais.
    fn serving(&self) -> Vec<[u8; 32]>;
    /// Une connexion est-elle ouverte avec le nœud `node` ?
    fn open(&self, node: [u8; 32]) -> bool;
    /// Envoie un datagramme au nœud `node` (faux : pas parti).
    fn send(&self, node: [u8; 32], data: &[u8]) -> bool;
    /// Prend les datagrammes arrivés que `want` choisit : (nœud qui l'envoie, octets).
    fn take(&self, want: &dyn Fn(&[u8; 32], &[u8]) -> bool) -> Vec<([u8; 32], Vec<u8>)>;
}

/// La voie par les connexions iroh de ce programme.
pub struct Iroh;

impl Link for Iroh {
    fn serving(&self) -> Vec<[u8; 32]> {
        minelib_p2p::voie::serving_nodes()
    }
    fn open(&self, node: [u8; 32]) -> bool {
        minelib_p2p::voie::open(node)
    }
    fn send(&self, node: [u8; 32], data: &[u8]) -> bool {
        minelib_p2p::voie::send(node, data)
    }
    fn take(&self, want: &dyn Fn(&[u8; 32], &[u8]) -> bool) -> Vec<([u8; 32], Vec<u8>)> {
        minelib_p2p::voie::take(&|_, r, d| want(r, d))
    }
}

fn fresh(t: Option<Instant>, now: Instant) -> bool {
    t.is_some_and(|t| now.duration_since(t) < FRESH)
}

fn frame(hears: bool, carry: &[u8], msg: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(msg.len() + carry.len() + 1);
    let mut head = GAME;
    if hears {
        head |= HEARS;
    }
    if !carry.is_empty() {
        head |= CARRY;
    }
    let body = match msg.first() {
        Some(&x) if x < WHOLE => {
            head |= x;
            &msg[1..]
        }
        _ => {
            head |= WHOLE;
            msg
        }
    };
    v.push(head);
    v.extend_from_slice(carry);
    v.extend_from_slice(body);
    v
}

/// Côté hôte : chaque invité, son secret et son nœud.
#[derive(Default)]
pub struct HostWays {
    peers: HashMap<u64, PeerWay>,
}

struct PeerWay {
    token: [u8; 16],
    node: Option<[u8; 32]>,
    bound_at: Option<Instant>,
    /// Son dernier datagramme ; le dernier où il disait nous entendre.
    heard: Option<Instant>,
    hears: Option<Instant>,
    sent: Option<Instant>,
    probed: Option<Instant>,
    /// Messages sûrs : le numéro du prochain ; ceux qui attendent son accusé (numéro,
    /// message, mis en file, dernier envoi) ; le temps que met un accusé, lissé.
    rel_next: u32,
    rel_out: VecDeque<(u32, Vec<u8>, Instant, Option<Instant>)>,
    srtt: Option<Duration>,
}

impl PeerWay {
    /// Les messages sûrs à (re)dire dans le prochain datagramme : jamais envoyés, ou sans
    /// accusé depuis `retry` ; marqués envoyés. Rien : rien à dire.
    fn carry(&mut self, now: Instant) -> Vec<u8> {
        let retry = self
            .srtt
            .map_or(Duration::from_millis(250), |s| {
                s * 3 / 2 + Duration::from_millis(20)
            })
            .max(RETRY_MIN);
        let mut picked = Vec::new();
        let mut size = 0;
        for e in self.rel_out.iter_mut() {
            if e.3.is_some_and(|t| now.duration_since(t) < retry) {
                continue;
            }
            if size + e.1.len() > CARRY_MAX && !picked.is_empty() {
                break;
            }
            size += e.1.len();
            e.3 = Some(now);
            picked.push((e.0, e.1.clone()));
        }
        if picked.is_empty() {
            return Vec::new();
        }
        let mut out = Vec::with_capacity(size + 4 * picked.len() + 2);
        put_var(&mut out, picked.len() as u64);
        let mut prev = 0u32;
        for (seq, m) in picked {
            put_var(&mut out, u64::from(seq.wrapping_sub(prev)));
            prev = seq;
            put_var(&mut out, m.len() as u64);
            out.extend_from_slice(&m);
        }
        out
    }

    /// L'invité a reçu tous les messages sûrs jusqu'à `ack` compris.
    fn acked(&mut self, ack: u32, now: Instant) {
        while let Some(e) = self.rel_out.front() {
            if e.0.wrapping_sub(ack) as i32 > 0 {
                break;
            }
            if let Some(sent) = e.3 {
                let x = now.duration_since(sent);
                self.srtt = Some(self.srtt.map_or(x, |s| (s * 7 + x) / 8));
            }
            self.rel_out.pop_front();
        }
    }
}

impl HostWays {
    /// Un secret pour `peer` (à lui dire par le relais, avec les nœuds de ce PC).
    pub fn invite(&mut self, peer: u64) -> [u8; 16] {
        let token: [u8; 16] = rand::random();
        self.peers.insert(
            peer,
            PeerWay {
                token,
                node: None,
                bound_at: None,
                heard: None,
                hears: None,
                sent: None,
                probed: None,
                rel_next: 1,
                rel_out: VecDeque::new(),
                srtt: None,
            },
        );
        token
    }

    /// Le numéro du premier message sûr que `peer` n'a pas encore (à lui dire avec la voie :
    /// une voie refaite chez lui reprend là).
    pub fn first(&self, peer: u64) -> u32 {
        self.peers
            .get(&peer)
            .map_or(1, |w| w.rel_out.front().map_or(w.rel_next, |e| e.0))
    }

    /// Un message sûr pour `peer` : il partira dans les prochains datagrammes de la voie,
    /// redit tant qu'il n'est pas accusé (et par le relais s'il tarde trop : `overdue`). Faux :
    /// la voie ne porte pas (à envoyer par le relais).
    pub fn queue(&mut self, peer: u64, msg: Vec<u8>) -> bool {
        if !self.open(peer) {
            return false;
        }
        let Some(w) = self.peers.get_mut(&peer) else {
            return false;
        };
        let seq = w.rel_next;
        w.rel_next = w.rel_next.wrapping_add(1);
        w.rel_out.push_back((seq, msg, Instant::now(), None));
        true
    }

    /// Les messages sûrs qui doivent partir par le relais : ceux d'un joueur vers qui la voie
    /// ne porte plus, ou dont le plus ancien attend depuis `GIVE_UP` : (joueur, premier
    /// numéro, messages à la suite).
    pub fn overdue(&mut self) -> Vec<(u64, u32, Vec<Vec<u8>>)> {
        let now = Instant::now();
        let open: Vec<u64> = self
            .peers
            .keys()
            .copied()
            .filter(|&p| self.open(p))
            .collect();
        let mut out = Vec::new();
        for (&peer, w) in self.peers.iter_mut() {
            let Some(front) = w.rel_out.front() else {
                continue;
            };
            if open.contains(&peer) && now.duration_since(front.2) < GIVE_UP {
                continue;
            }
            let first = front.0;
            let msgs = w.rel_out.drain(..).map(|e| e.1).collect();
            out.push((peer, first, msgs));
        }
        out
    }

    /// Le secret de `peer` : le sien s'il en a déjà un (un « bonjour » redit ne le change pas),
    /// sinon un neuf (`invite`).
    pub fn token(&mut self, peer: u64) -> [u8; 16] {
        match self.peers.get(&peer) {
            Some(w) => w.token,
            None => self.invite(peer),
        }
    }

    pub fn forget(&mut self, peer: u64) {
        self.peers.remove(&peer);
    }

    /// Voie liée vers `peer` qui ne porte plus, et pas de sonde depuis `PROBE_EVERY` : le
    /// prochain message pour lui part aussi par elle (`probe`).
    pub fn wants_probe(&self, peer: u64) -> bool {
        let now = Instant::now();
        !self.open(peer)
            && self.peers.get(&peer).is_some_and(|w| {
                w.node.is_some()
                    && w.probed
                        .is_none_or(|t| now.duration_since(t) >= PROBE_EVERY)
            })
    }

    /// Ce qui est arrivé par la voie : les secrets (l'invité lié à son nœud), et les messages
    /// de jeu des invités liés : (invité, message).
    pub fn poll(&mut self, link: &dyn Link) -> Vec<(u64, Vec<u8>)> {
        let bound: HashMap<[u8; 32], u64> = self
            .peers
            .iter()
            .filter_map(|(&p, w)| w.node.map(|n| (n, p)))
            .collect();
        // (Seulement les secrets de nos invités : un autre jeu de partie dans ce programme, le
        // garant par exemple, prend les siens.)
        let tokens: Vec<[u8; 16]> = self.peers.values().map(|w| w.token).collect();
        let got = link.take(&|node, d| match d.first() {
            Some(&HELLO) => d.len() == 17 && tokens.iter().any(|t| t[..] == d[1..17]),
            _ => is_game(d) && bound.contains_key(node),
        });
        let now = Instant::now();
        let mut out = Vec::new();
        for (node, d) in got {
            if d[0] == HELLO {
                let Some((_, w)) = self.peers.iter_mut().find(|(_, w)| w.token[..] == d[1..17])
                else {
                    continue;
                };
                if w.node != Some(node) {
                    w.node = Some(node);
                    w.bound_at = Some(now);
                    w.hears = None;
                }
                w.heard = Some(now);
                continue;
            }
            let Some(&peer) = bound.get(&node) else {
                continue;
            };
            let Some(w) = self.peers.get_mut(&peer) else {
                continue;
            };
            w.heard = Some(now);
            if d[0] & HEARS != 0 {
                w.hears = Some(now);
            }
            let mut rest = &d[1..];
            if d[0] & CARRY != 0 {
                let Some(ack) = get_var(&mut rest).and_then(|a| u32::try_from(a).ok()) else {
                    continue;
                };
                w.acked(ack, now);
            }
            if d[0] & WHOLE != WHOLE || !rest.is_empty() {
                out.push((peer, game_message(d[0], rest)));
            }
        }
        out
    }

    /// La voie vers `peer` porte-t-elle ? Liée, il nous écrit, et il nous entend (ou la
    /// liaison vient de se faire).
    pub fn open(&self, peer: u64) -> bool {
        let now = Instant::now();
        self.peers.get(&peer).is_some_and(|w| {
            w.node.is_some()
                && fresh(w.heard, now)
                && (fresh(w.hears, now)
                    || w.bound_at
                        .is_some_and(|t| now.duration_since(t) < START_GRACE))
        })
    }

    /// Envoie un message de jeu à `peer` par la voie. Faux : elle ne porte pas, ou il n'est
    /// pas parti (à envoyer par le relais).
    pub fn send(&mut self, link: &dyn Link, peer: u64, msg: &[u8]) -> bool {
        if !self.open(peer) {
            return false;
        }
        let now = Instant::now();
        let Some(w) = self.peers.get_mut(&peer) else {
            return false;
        };
        let Some(node) = w.node else { return false };
        let carry = w.carry(now);
        let ok = link.send(node, &frame(fresh(w.heard, now), &carry, msg));
        if ok {
            w.sent = Some(now);
        }
        ok
    }

    /// Voie liée qui ne porte plus : le message part aussi par elle, au plus toutes les
    /// `PROBE_EVERY` (il est parti par le relais) : l'invité dira quand il l'entend de
    /// nouveau.
    pub fn probe(&mut self, link: &dyn Link, peer: u64, msg: &[u8]) {
        let now = Instant::now();
        let Some(w) = self.peers.get_mut(&peer) else {
            return;
        };
        let Some(node) = w.node else { return };
        if w.probed
            .is_some_and(|t| now.duration_since(t) < PROBE_EVERY)
        {
            return;
        }
        w.probed = Some(now);
        if link.send(node, &frame(fresh(w.heard, now), &[], msg)) {
            w.sent = Some(now);
        }
    }

    /// À chaque image : vers chaque invité lié et vivant à qui rien n'est parti depuis
    /// `KEEP_EVERY`, un datagramme sans message (il sait que la voie porte) ; et à qui un
    /// message sûr attend depuis `RIDE` sans être parti (pas de mise à jour pour lui entre-
    /// temps), un datagramme pour lui.
    pub fn keep(&mut self, link: &dyn Link) {
        let now = Instant::now();
        for w in self.peers.values_mut() {
            let Some(node) = w.node else { continue };
            let idle = w.sent.is_none_or(|t| now.duration_since(t) >= KEEP_EVERY);
            let waiting = w
                .rel_out
                .iter()
                .any(|e| e.3.is_none() && now.duration_since(e.2) >= RIDE);
            if !fresh(w.heard, now) || !(idle || waiting) {
                continue;
            }
            let carry = w.carry(now);
            if link.send(node, &frame(true, &carry, &[])) {
                w.sent = Some(now);
            }
        }
    }

    /// Les invités vers qui la voie porte.
    pub fn count(&self) -> usize {
        self.peers.keys().filter(|&&p| self.open(p)).count()
    }
}

/// Côté invité : le nœud de l'hôte, et le secret à lui redire.
pub struct GuestWay {
    node: [u8; 32],
    token: [u8; 16],
    since: Instant,
    hello_at: Option<Instant>,
    heard: Option<Instant>,
    hears: Option<Instant>,
    sent: Option<Instant>,
    /// Messages sûrs : le numéro du prochain attendu ; ceux arrivés en avance ; ceux à donner
    /// au jeu, dans l'ordre.
    rel_next: u32,
    rel_held: std::collections::BTreeMap<u32, Vec<u8>>,
    rel_ready: Vec<Vec<u8>>,
}

/// Messages sûrs gardés en avance, au plus (contre un hôte qui en enverrait trop).
const HELD_MAX: usize = 1024;

impl GuestWay {
    /// La voie vers l'un des nœuds `nodes` de l'hôte, celui avec qui ce programme a une
    /// connexion ouverte (rien : aucun ; tout passe par le relais, comme avant). `first` : le
    /// numéro du premier message sûr attendu.
    pub fn new(link: &dyn Link, nodes: &[[u8; 32]], token: [u8; 16], first: u32) -> Option<Self> {
        let node = *nodes.iter().find(|n| link.open(**n))?;
        Some(GuestWay {
            node,
            token,
            since: Instant::now(),
            hello_at: None,
            heard: None,
            hears: None,
            sent: None,
            rel_next: first,
            rel_held: std::collections::BTreeMap::new(),
            rel_ready: Vec::new(),
        })
    }

    /// Des messages sûrs, numérotés à partir de `first` (par la voie, ou par le relais quand
    /// ils y tardaient : `HostWays::overdue`) : chacun une fois, dans l'ordre.
    pub fn deliver(&mut self, first: u32, msgs: Vec<Vec<u8>>) {
        for (k, m) in msgs.into_iter().enumerate() {
            let seq = first.wrapping_add(k as u32);
            if seq.wrapping_sub(self.rel_next) as i32 >= 0 && self.rel_held.len() < HELD_MAX {
                self.rel_held.entry(seq).or_insert(m);
            }
        }
        while let Some(m) = self.rel_held.remove(&self.rel_next) {
            self.rel_ready.push(m);
            self.rel_next = self.rel_next.wrapping_add(1);
        }
    }

    /// Les messages sûrs arrivés, à donner au jeu, dans l'ordre.
    pub fn take_reliable(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.rel_ready)
    }

    /// À chaque image : le secret redit tant que l'hôte ne nous a pas écrit (`HELLO_FOR` au
    /// plus) ; ensuite, un datagramme sans message si rien n'est parti depuis `KEEP_EVERY`.
    pub fn tick(&mut self, link: &dyn Link) {
        let now = Instant::now();
        if self.heard.is_none() {
            if now.duration_since(self.since) < HELLO_FOR
                && self
                    .hello_at
                    .is_none_or(|t| now.duration_since(t) >= HELLO_EVERY)
            {
                self.hello_at = Some(now);
                let mut d = Vec::with_capacity(17);
                d.push(HELLO);
                d.extend_from_slice(&self.token);
                link.send(self.node, &d);
            }
            return;
        }
        if self
            .sent
            .is_none_or(|t| now.duration_since(t) >= KEEP_EVERY)
        {
            self.send(link, &[]);
        }
    }

    /// Les messages de jeu arrivés de l'hôte par la voie (les messages sûrs : `take_reliable`).
    pub fn poll(&mut self, link: &dyn Link) -> Vec<Vec<u8>> {
        let node = self.node;
        let got = link.take(&|n, d| *n == node && is_game(d));
        let now = Instant::now();
        let mut out = Vec::new();
        for (_, d) in got {
            let mut rest = &d[1..];
            if d[0] & CARRY != 0 {
                let Some(msgs) = read_carry(&mut rest) else {
                    continue;
                };
                for (seq, m) in msgs {
                    self.deliver(seq, vec![m]);
                }
            }
            self.heard = Some(now);
            if d[0] & HEARS != 0 {
                self.hears = Some(now);
            }
            if d[0] & WHOLE != WHOLE || !rest.is_empty() {
                out.push(game_message(d[0], rest));
            }
        }
        out
    }

    /// La voie porte-t-elle ? L'hôte nous écrit, et il nous entend.
    pub fn open(&self) -> bool {
        let now = Instant::now();
        fresh(self.heard, now) && fresh(self.hears, now)
    }

    /// Envoie un message de jeu à l'hôte par la voie (faux : pas parti), avec l'accusé des
    /// messages sûrs reçus.
    pub fn send(&mut self, link: &dyn Link, msg: &[u8]) -> bool {
        let now = Instant::now();
        let mut ack = Vec::with_capacity(5);
        put_var(&mut ack, u64::from(self.rel_next.wrapping_sub(1)));
        let ok = link.send(self.node, &frame(fresh(self.heard, now), &ack, msg));
        if ok {
            self.sent = Some(now);
        }
        ok
    }
}

/// La partie sûre d'un datagramme de l'hôte : (numéro, message) de chacun.
fn read_carry(inp: &mut &[u8]) -> Option<Vec<(u32, Vec<u8>)>> {
    let n = usize::try_from(get_var(inp)?).ok()?;
    if n == 0 || n > CARRY_MAX {
        return None;
    }
    let mut out = Vec::with_capacity(n);
    let mut seq = 0u32;
    for _ in 0..n {
        seq = seq.wrapping_add(u32::try_from(get_var(inp)?).ok()?);
        let len = usize::try_from(get_var(inp)?).ok()?;
        if inp.len() < len {
            return None;
        }
        let (m, rest) = inp.split_at(len);
        *inp = rest;
        out.push((seq, m.to_vec()));
    }
    Some(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::Mutex;

    /// Une voie en mémoire : des nœuds, et ce que chacun a reçu (de qui, quoi).
    #[derive(Default)]
    pub struct Memory {
        pub inner: Mutex<MemoryInner>,
    }

    #[derive(Default)]
    pub struct MemoryInner {
        /// Les nœuds qui servent un relais, et les paires reliées (nœud, nœud).
        pub serving: Vec<[u8; 32]>,
        pub links: Vec<([u8; 32], [u8; 32])>,
        /// Datagrammes en route : (pour, de, octets).
        pub queue: VecDeque<([u8; 32], [u8; 32], Vec<u8>)>,
        /// Chaque datagramme qui part sur quatre est perdu (0 : aucun).
        pub lose_one_in: u32,
        pub sent: u32,
        pub bytes: u64,
        /// Datagrammes et octets partis, par nœud qui les envoie.
        pub by: std::collections::HashMap<[u8; 32], (u32, u64)>,
    }

    /// Le bout d'un nœud sur la voie en mémoire.
    pub struct End {
        pub me: [u8; 32],
        pub net: std::sync::Arc<Memory>,
    }

    impl Link for End {
        fn serving(&self) -> Vec<[u8; 32]> {
            let m = self.net.inner.lock().unwrap();
            m.serving
                .iter()
                .copied()
                .filter(|n| *n == self.me)
                .collect()
        }
        fn open(&self, node: [u8; 32]) -> bool {
            let m = self.net.inner.lock().unwrap();
            m.links
                .iter()
                .any(|&(a, b)| (a, b) == (self.me, node) || (a, b) == (node, self.me))
        }
        fn send(&self, node: [u8; 32], data: &[u8]) -> bool {
            if !self.open(node) {
                return false;
            }
            let mut m = self.net.inner.lock().unwrap();
            m.sent += 1;
            m.bytes += data.len() as u64;
            let e = m.by.entry(self.me).or_default();
            e.0 += 1;
            e.1 += data.len() as u64;
            if m.lose_one_in > 0 && m.sent.is_multiple_of(m.lose_one_in) {
                return true;
            }
            m.queue.push_back((node, self.me, data.to_vec()));
            true
        }
        fn take(&self, want: &dyn Fn(&[u8; 32], &[u8]) -> bool) -> Vec<([u8; 32], Vec<u8>)> {
            let mut m = self.net.inner.lock().unwrap();
            let mut out = Vec::new();
            let mut keep = VecDeque::new();
            for (to, from, d) in m.queue.drain(..) {
                if to == self.me && want(&from, &d) {
                    out.push((from, d));
                } else {
                    keep.push_back((to, from, d));
                }
            }
            m.queue = keep;
            out
        }
    }

    /// L'invité se lie par son secret, depuis son nœud ; un autre nœud qui le connaîtrait
    /// pas ne prend pas sa place ; chacun ne croit que ce qui vient de l'autre bout lié.
    #[test]
    fn a_guest_binds_its_node_by_its_secret_and_nothing_else_gets_in() {
        let net = std::sync::Arc::new(Memory::default());
        let (h, g, x) = ([1; 32], [2; 32], [3; 32]);
        {
            let mut m = net.inner.lock().unwrap();
            m.serving = vec![h];
            m.links = vec![(g, h), (x, h), (x, g)];
        }
        let host = End {
            me: h,
            net: net.clone(),
        };
        let guest = End {
            me: g,
            net: net.clone(),
        };
        let other = End {
            me: x,
            net: net.clone(),
        };
        let mut ways = HostWays::default();
        let token = ways.invite(7);
        assert!(!ways.open(7), "pas encore lié");
        // Un nœud qui n'a pas le secret ne se lie à personne ; un message de lui est ignoré.
        other.send(h, &[HELLO; 17]);
        other.send(h, &frame(true, &[], b"faux"));
        assert!(ways.poll(&host).is_empty());
        assert!(!ways.open(7));
        // Le vrai secret, depuis le nœud de l'invité.
        let mut way = GuestWay::new(&guest, &host.serving(), token, 1).expect("relié à l'hôte");
        way.tick(&guest);
        assert!(ways.poll(&host).is_empty());
        assert!(ways.open(7), "lié, et tout juste lié");
        assert!(ways.send(&host, 7, b"etat"));
        // L'invité ne prend que ce qui vient du nœud de l'hôte.
        other.send(g, &frame(true, &[], b"pas l'hote"));
        assert_eq!(way.poll(&guest), vec![b"etat".to_vec()]);
        assert!(way.open(), "l'hôte nous écrit et nous entend");
        // Ses messages arrivent à l'hôte sous son nom ; ceux d'un autre nœud non.
        assert!(way.send(&guest, b"entrees"));
        other.send(h, &frame(true, &[], b"entrees d'un autre"));
        assert_eq!(ways.poll(&host), vec![(7, b"entrees".to_vec())]);
        assert_eq!(ways.count(), 1);
        // Oublié (parti) : plus rien vers lui.
        ways.forget(7);
        assert!(!ways.send(&host, 7, b"etat"));
    }

    /// Les messages sûrs : ils partent dans les datagrammes suivants, arrivent une fois et dans
    /// l'ordre (même redits, ou arrivés par le relais après coup), sont redits s'ils se
    /// perdent, et partent par le relais si la voie ne porte plus.
    #[test]
    fn reliable_messages_arrive_once_and_in_order() {
        let net = std::sync::Arc::new(Memory::default());
        let (h, g) = ([1; 32], [2; 32]);
        {
            let mut m = net.inner.lock().unwrap();
            m.serving = vec![h];
            m.links = vec![(g, h)];
        }
        let host = End {
            me: h,
            net: net.clone(),
        };
        let guest = End {
            me: g,
            net: net.clone(),
        };
        let mut ways = HostWays::default();
        let token = ways.invite(7);
        assert!(
            !ways.queue(7, b"trop tot".to_vec()),
            "pas de voie : par le relais"
        );
        let mut way = GuestWay::new(&guest, &host.serving(), token, ways.first(7)).unwrap();
        way.tick(&guest);
        ways.poll(&host);
        assert!(ways.queue(7, b"un".to_vec()) && ways.queue(7, b"deux".to_vec()));
        // Avec la prochaine mise à jour (son premier octet, petit, tient dans l'en-tête).
        assert!(ways.send(&host, 7, &[1, 9, 9]));
        assert_eq!(way.poll(&guest), vec![vec![1, 9, 9]]);
        assert_eq!(way.take_reliable(), vec![b"un".to_vec(), b"deux".to_vec()]);
        // Pas encore accusé : pas redit tout de suite ; l'accusé les retire.
        assert!(ways.send(&host, 7, &[2]));
        assert_eq!(way.poll(&guest), vec![vec![2]]);
        assert!(way.take_reliable().is_empty());
        assert!(way.send(&guest, b"entrees"));
        assert_eq!(ways.poll(&host), vec![(7, b"entrees".to_vec())]);
        assert_eq!(ways.first(7), 3);
        // Un datagramme perdu : redit plus tard, reçu une fois.
        net.inner.lock().unwrap().lose_one_in = 1;
        assert!(ways.queue(7, b"trois".to_vec()));
        assert!(ways.send(&host, 7, &[1]));
        net.inner.lock().unwrap().lose_one_in = 0;
        std::thread::sleep(Duration::from_millis(300));
        assert!(ways.send(&host, 7, &[1]));
        assert!(ways.send(&host, 7, &[1]));
        assert_eq!(way.poll(&guest).len(), 2);
        assert_eq!(way.take_reliable(), vec![b"trois".to_vec()]);
        // Arrivés aussi par le relais, après coup : rien de plus.
        way.deliver(1, vec![b"un".to_vec(), b"deux".to_vec(), b"trois".to_vec()]);
        assert!(way.take_reliable().is_empty());
        // Dans le désordre : rendus dans l'ordre.
        way.deliver(5, vec![b"cinq".to_vec()]);
        assert!(way.take_reliable().is_empty());
        way.deliver(4, vec![b"quatre".to_vec()]);
        assert_eq!(
            way.take_reliable(),
            vec![b"quatre".to_vec(), b"cinq".to_vec()]
        );
        // La voie ne porte plus : ce qui attend part par le relais, numéroté.
        assert!(way.send(&guest, &[]));
        ways.poll(&host);
        assert!(ways.queue(7, b"six".to_vec()));
        assert!(ways.overdue().is_empty(), "elle porte encore");
        std::thread::sleep(FRESH + Duration::from_millis(50));
        assert_eq!(ways.overdue(), vec![(7, 4, vec![b"six".to_vec()])]);
        assert!(ways.overdue().is_empty());
    }
}
