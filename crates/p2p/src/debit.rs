//! (v347) Ce qui part par les serveurs relais de l'équipe d'iroh, comparé à la limite connue
//! de leur débit.
//!
//! Ces serveurs limitent ce que chaque nœud leur envoie, en-têtes compris : environ 120 Ko/s
//! mesurés en v336 (2 Mo en 16,4 s), et en v337, 950 messages de 74 octets par seconde
//! (70 Ko/s) les saturaient déjà, soit environ 55 octets d'en-têtes par paquet. Au-delà, ils
//! brident la connexion. Ce que les tunnels de ce programme envoient par eux est compté,
//! en-têtes estimés compris. Quand c'est plus que `PER_S`, une ligne du journal le dit
//! (toutes les 10 secondes au plus), avec ce que ces liens envoyaient, par genre de message
//! (`minelib_net::traffic`) : de quoi savoir quoi alléger.
//!
//! (v452) Et le vrai compte (`Sent`) : ce que chaque connexion iroh de ce programme envoie par
//! ces serveurs, lu dans les compteurs d'iroh lui-même (tous ses paquets, accusés de réception
//! compris), plus les 34 octets que le serveur compte en plus par paquet. L'hôte d'une partie
//! s'en sert pour régler d'avance la cadence de ses invités (`minelib_p2p::iroh_load`).
//! Vérifié sur le vrai réseau le 5 décembre (un hôte, 9 invités, serveur de Nuremberg) : à
//! 110 et 118 Ko/s de ce compte tout passe, à 126 demandés l'hôte plafonne à 122 et le retard
//! grandit d'une seconde à l'autre. Le compte estimé d'avant était trop bas d'un quart (15,0
//! Ko/s pour un invité à 128 mises à jour de 62 octets, 18,7 en vrai) : il ne voyait ni les
//! accusés de réception ni toute l'enveloppe.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use minelib_net::traffic::Key;

/// (v452) La limite des serveurs relais d'iroh, mesurée au labo du 5 décembre : 123 Ko/s
/// par connexion, enveloppes comprises (avant : « environ 120 », et le jeu comptait 100).
pub const LIMIT: f64 = 123_000.0;
/// Ce que le compte estimé (`note`) ne voit pas et qui passe quand même par eux : les
/// accusés de réception du tunnel (mesurés : 2,4 Ko/s par joueur qui envoie ses entrées), le
/// maintien des connexions.
const RESERVE: f64 = 20_000.0;
/// Octets par seconde envoyés par les serveurs relais d'iroh (enveloppes estimées comprises)
/// au-delà desquels le journal le dit : la limite moins la réserve.
pub const PER_S: f64 = LIMIT - RESERVE;
/// (v452) Ce que le serveur relais d'iroh compte en plus du contenu de chaque paquet (mesuré
/// au labo).
pub(crate) const FRAME: f64 = 34.0;
/// (v452) Du vrai compte (`Sent`), ce que ce programme peut envoyer par ces serveurs sans
/// arriver à la limite : la limite moins une marge (la mesure de la limite, les messages
/// d'entretien avec le serveur, la seconde que met une mesure à arriver). Sur le vrai
/// réseau : à 113 Ko/s (trois invités à 256) le retard reste celui du chemin (43 ms, 95 %
/// sous 50 à 57) ; à 118, il passe encore mais un retard pris met des secondes à se résorber.
pub const USABLE: f64 = LIMIT - 8_000.0;
/// D'un coup, après un moment sans rien envoyer, sans compter comme trop.
const BURST: f64 = 32_000.0;
/// (v452) L'enveloppe d'un paquet pour le compte estimé, d'après les mesures du 5 décembre
/// sur le vrai réseau : 66 octets (34 comptés en plus par le serveur relais d'iroh, une
/// trentaine par le tunnel ; avant : 60, estimés). Et données par paquet au plus.
const HEADER: usize = 66;
const PACKET: usize = 1150;
/// Une ligne du journal au plus par période.
const REPORT_EVERY: Duration = Duration::from_secs(10);

/// Ce que coûte l'envoi de `n` octets, en-têtes estimés compris.
pub(crate) fn cost(n: usize) -> f64 {
    (n + HEADER * n.div_ceil(PACKET).max(1)) as f64
}

/// Le compte partagé (un seau de jetons), et ce qui a dépassé depuis la dernière ligne du
/// journal.
pub(crate) struct Bucket {
    left: f64,
    at: Instant,
    since: Instant,
    offered: f64,
    over: f64,
    over_n: u32,
    /// Seconde en cours : son début et ce qui y est parti ; le plus fort débit d'une seconde.
    second: (Instant, f64),
    peak: f64,
    keys: Vec<Key>,
}

/// Ce qui a dépassé pendant une période.
#[derive(Debug)]
pub(crate) struct Report {
    secs: f64,
    offered: f64,
    over: f64,
    over_n: u32,
    peak: f64,
    pub(crate) keys: Vec<Key>,
}

impl Bucket {
    pub(crate) fn new(now: Instant) -> Self {
        Self {
            left: BURST,
            at: now,
            since: now,
            offered: 0.0,
            over: 0.0,
            over_n: 0,
            second: (now, 0.0),
            peak: 0.0,
            keys: Vec::new(),
        }
    }

    /// Compte l'envoi de `n` octets (de la connexion TCP `key`) : vrai s'il dépasse ce que
    /// `PER_S` permet.
    pub(crate) fn note(&mut self, n: usize, key: Option<Key>, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.at).as_secs_f64();
        self.left = (self.left + dt * PER_S).min(BURST);
        self.at = self.at.max(now);
        let c = cost(n);
        self.offered += c;
        let (start, sent) = self.second;
        let span = now.saturating_duration_since(start);
        if span >= Duration::from_secs(1) {
            self.peak = self.peak.max(sent / span.as_secs_f64());
            self.second = (now, 0.0);
        }
        self.second.1 += c;
        if self.left >= c {
            self.left -= c;
            return false;
        }
        self.over += c - self.left;
        self.left = 0.0;
        self.over_n += 1;
        if let Some(k) = key {
            if self.keys.len() < 64 && !self.keys.contains(&k) {
                self.keys.push(k);
            }
        }
        true
    }

    /// Une fois par période au plus : ce qui a dépassé (rien si rien n'a dépassé), puis une
    /// nouvelle période.
    pub(crate) fn report(&mut self, now: Instant) -> Option<Report> {
        let span = now.saturating_duration_since(self.since);
        if span < REPORT_EVERY {
            return None;
        }
        let (start, sent) = self.second;
        let last = now.saturating_duration_since(start).as_secs_f64().max(1.0);
        let r = (self.over_n > 0).then(|| Report {
            secs: span.as_secs_f64(),
            offered: self.offered,
            over: self.over,
            over_n: self.over_n,
            peak: self.peak.max(sent / last),
            keys: std::mem::take(&mut self.keys),
        });
        self.since = now;
        self.offered = 0.0;
        self.over = 0.0;
        self.over_n = 0;
        self.second = (now, 0.0);
        self.peak = 0.0;
        self.keys.clear();
        r
    }
}

impl Report {
    /// La ligne du journal (« tunnel : … », partagée avec le journal réseau : ni pseudo, ni
    /// adresse, ni nœud). `kinds` : ce que ces liens envoyaient (genre, octets et messages par
    /// seconde), du plus lourd au plus léger.
    pub(crate) fn line(&self, kinds: &[(&str, f32, f32)]) -> String {
        let mut line = format!(
            "tunnel : serveurs relais d'iroh, au-delà de {:.0} Ko/s (limite mesurée : {:.0} \
             Ko/s) : {:.0} Ko de trop en {:.0} s ({} envois), jusqu'à {:.0} Ko/s sur une \
             seconde, {:.0} Ko/s en moyenne, en-têtes compris",
            PER_S / 1000.0,
            LIMIT / 1000.0,
            self.over / 1000.0,
            self.secs,
            self.over_n,
            self.peak / 1000.0,
            self.offered / self.secs.max(0.001) / 1000.0,
        );
        if !kinds.is_empty() {
            line.push_str(" ; ces liens envoyaient :");
            for (i, (name, bytes, msgs)) in kinds.iter().take(6).enumerate() {
                line.push_str(&format!(
                    "{} {name} {:.1} Ko/s ({:.0}/s)",
                    if i == 0 { "" } else { "," },
                    bytes / 1000.0,
                    msgs
                ));
            }
        }
        line
    }
}

static BUCKET: Mutex<Option<Bucket>> = Mutex::new(None);

/// (v452) Les compteurs d'une connexion, d'un relevé au suivant : par chemin passant par les
/// serveurs relais d'iroh (`K` : son numéro), les octets et les paquets déjà vus.
pub(crate) struct Counted<K>(Vec<(K, u64, u64)>);

impl<K: PartialEq + Copy> Counted<K> {
    pub(crate) fn new() -> Self {
        Self(Vec::new())
    }

    /// Les octets partis par ces chemins depuis le relevé d'avant, les 34 octets du serveur
    /// par paquet compris. `paths` : (chemin, octets, paquets) lus à l'instant. Un chemin vu
    /// pour la première fois ne compte pas encore (son passé n'est pas de cette seconde).
    pub(crate) fn step(&mut self, paths: Vec<(K, u64, u64)>) -> f64 {
        let mut sum = 0.0;
        for (id, bytes, n) in &paths {
            if let Some((_, b0, n0)) = self.0.iter().find(|(i, _, _)| i == id) {
                sum += bytes.saturating_sub(*b0) as f64 + FRAME * n.saturating_sub(*n0) as f64;
            }
        }
        self.0 = paths;
        sum
    }
}

/// (v452) Le vrai compte : ce que les connexions iroh de ce programme envoient par les
/// serveurs relais d'iroh, relevé à la demande (`Sent::rates`, pas plus d'une fois par
/// `SENT_EVERY`). `C` : une connexion, ou de quoi la retrouver.
pub(crate) struct Sent<C, K> {
    at: Option<Instant>,
    list: Vec<Watched<C, K>>,
    /// (v497) Ce qui est appris de la limite, par nœud d'ici et par serveur relais ; ce qui
    /// en est connu d'avant (gardé d'un lancement à l'autre, `known`) ; les nœuds d'ici dont
    /// un plan a dit qu'il prendrait plus (`want`), et quand.
    learners: Vec<([u8; 32], u64, Learner)>,
    known: Vec<(u64, Learner)>,
    wanted: Vec<([u8; 32], Instant)>,
    /// Ce qui a changé depuis la dernière fois (`take_news`) : serveur, limite d'avant,
    /// limite, comment elle a été apprise, et la mesure qui l'a appris.
    news: Vec<(u64, f64, f64, &'static str, Seen)>,
    /// (Essais) La dernière mesure de chaque nœud d'ici.
    #[cfg(test)]
    last: Vec<([u8; 32], Seen)>,
    /// (Essais sur le vrai réseau) Une limite supposée pour tout serveur vu pour la première
    /// fois, à vérifier après tant de mesures (`suppose`).
    supposed: Option<(f64, u32)>,
    /// La dernière mesure donnée à l'apprentissage (une par `LEARN_EVERY` au plus, même si
    /// le compte est relu plus souvent : le relais et le jeu le relisent chacun une fois par
    /// seconde).
    learned_at: Option<Instant>,
}

struct Watched<C, K> {
    /// Le nœud d'ici (chaque nœud a sa propre connexion au serveur, donc sa propre limite),
    /// et celui de l'autre bout.
    local: [u8; 32],
    node: [u8; 32],
    conn: C,
    counted: Counted<K>,
    /// Octets par seconde au dernier relevé ; et le chemin choisi passait-il par ces
    /// serveurs ?
    rate: f64,
    on: bool,
    /// (v497) Son retard au dernier relevé (secondes) ; le plus court vu pendant la fenêtre
    /// en cours et pendant celle d'avant (`BASE_WINDOW`) ; depuis combien de relevés de
    /// suite son chemin choisi passe par un serveur relais ; ce serveur.
    rtt: Option<f64>,
    base: [f64; 2],
    base_at: Option<Instant>,
    age: u32,
    relay: (u64, bool),
}

/// (v452) Ce qu'un nœud de ce programme envoie par les serveurs relais d'iroh : le total
/// (octets par seconde, tout compris), et la part de chaque nœud distant dont le lien passe
/// par eux.
///
/// (v497) Et ce que le serveur relais lui laisse passer, appris en jouant (`Learner`) :
/// `limit`, et ce qu'on peut y envoyer en ce moment sans y arriver (`usable` : la limite moins
/// sa marge ; un peu plus pendant une sonde, un peu moins juste après une saturation).
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub local: [u8; 32],
    pub total: f64,
    pub nodes: Vec<([u8; 32], f64)>,
    pub limit: f64,
    pub usable: f64,
}

/// (v497) Une connexion lue à l'instant (`Sent::rates`) : ses chemins par un serveur relais
/// (chemin, octets, paquets) ; le chemin choisi en est-il ; et alors le retard de ce chemin
/// (l'aller-retour que QUIC mesure), le serveur (l'empreinte de son adresse, `relay_key`), et
/// si c'est un serveur de l'équipe d'iroh (limite connue : `LIMIT`).
#[derive(Clone, Debug)]
pub(crate) struct Link<K> {
    pub(crate) paths: Vec<(K, u64, u64)>,
    pub(crate) on: bool,
    pub(crate) rtt: Option<Duration>,
    pub(crate) relay: u64,
    pub(crate) n0: bool,
}

impl<K> Link<K> {
    /// (Essais) Sans retard connu, par un serveur de l'équipe d'iroh.
    #[cfg(test)]
    pub(crate) fn new(paths: Vec<(K, u64, u64)>, on: bool) -> Self {
        Self {
            paths,
            on,
            rtt: None,
            relay: 0,
            n0: true,
        }
    }
}

/// (v497) L'empreinte de l'adresse d'un serveur relais (FNV-1a, la même d'un lancement à
/// l'autre) : ce qui est appris d'un serveur est gardé sous elle, jamais sous son adresse.
pub fn relay_key(url: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in url.trim_end_matches('/').bytes() {
        h ^= u64::from(b.to_ascii_lowercase());
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

const SENT_EVERY: Duration = Duration::from_millis(500);
/// Deux relevés plus espacés que ça : le premier ne donne pas de débit (personne ne lisait).
const SENT_GAP: Duration = Duration::from_secs(5);

impl<C, K: PartialEq + Copy> Sent<C, K> {
    pub(crate) const fn new() -> Self {
        Self {
            at: None,
            list: Vec::new(),
            learners: Vec::new(),
            known: Vec::new(),
            wanted: Vec::new(),
            news: Vec::new(),
            #[cfg(test)]
            last: Vec::new(),
            supposed: None,
            learned_at: None,
        }
    }

    /// (Essais) La dernière mesure donnée à l'apprentissage pour ce nœud d'ici.
    #[cfg(test)]
    pub(crate) fn last_seen(&self, local: [u8; 32]) -> Option<Seen> {
        self.last.iter().find(|(l, _)| *l == local).map(|(_, m)| *m)
    }

    /// (Essais sur le vrai réseau) Tout serveur relais vu pour la première fois part de
    /// cette limite supposée, à vérifier après tant de mesures (`Learner::supposed`).
    #[cfg(test)]
    pub(crate) fn suppose(&mut self, limit: Option<(f64, u32)>) {
        self.supposed = limit;
        self.learners.clear();
        self.known.clear();
    }

    /// (v497) Un plan de ce nœud d'ici prendrait plus s'il y en avait (une cadence sous ce
    /// qui est demandé) : de quoi sonder plus haut. À redire à chaque mesure.
    pub(crate) fn want(&mut self, local: [u8; 32], now: Instant) {
        self.wanted.retain(|(l, _)| *l != local);
        self.wanted.push((local, now));
    }

    /// (v497) Ce qui a été appris depuis la dernière fois (pour le journal).
    pub(crate) fn take_news(&mut self) -> Vec<(u64, f64, f64, &'static str, Seen)> {
        std::mem::take(&mut self.news)
    }

    /// (v497) Ce qui est appris de chaque serveur relais (son empreinte), à garder d'un
    /// lancement à l'autre : la limite, et l'attente entre deux sondes.
    pub(crate) fn learned(&self) -> Vec<(u64, f64, u32)> {
        let mut out: Vec<(u64, f64, u32)> = Vec::new();
        let all = self
            .learners
            .iter()
            .map(|(_, k, l)| (*k, l))
            .chain(self.known.iter().map(|(k, l)| (*k, l)));
        for (k, l) in all {
            if l.measured && l.limit < UNKNOWN && !out.iter().any(|o| o.0 == k) {
                out.push((k, l.limit, l.backoff));
            }
        }
        out
    }

    /// (v497) Ce qui était appris au lancement d'avant (`learned`) : le point de départ de
    /// chaque serveur relais revu.
    pub(crate) fn recall(&mut self, known: &[(u64, f64, u32)]) {
        for (k, limit, backoff) in known {
            if limit.is_finite() && *limit >= LIMIT_MIN && !self.known.iter().any(|o| o.0 == *k) {
                self.known.push((*k, Learner::known(*limit, *backoff)));
            }
        }
    }

    /// Une connexion de plus à suivre, du nœud d'ici `local` vers `node`. `alive` : les
    /// autres sont-elles encore là ? (Celles qui ne le sont plus sont oubliées.)
    pub(crate) fn watch(
        &mut self,
        local: [u8; 32],
        node: [u8; 32],
        conn: C,
        alive: impl Fn(&C) -> bool,
    ) {
        self.list.retain(|w| alive(&w.conn));
        self.list.push(Watched {
            local,
            node,
            conn,
            counted: Counted::new(),
            rate: 0.0,
            on: false,
            rtt: None,
            base: [f64::INFINITY; 2],
            base_at: None,
            age: 0,
            relay: (0, true),
        });
    }

    /// (Essais) Les connexions suivies, et le nœud de leur autre bout.
    #[cfg(test)]
    pub(crate) fn conns(&self) -> Vec<([u8; 32], &C)> {
        self.list.iter().map(|w| (w.node, &w.conn)).collect()
    }

    /// Par nœud d'ici : son total, et la part de chaque nœud distant dont le chemin choisi
    /// passe par ces serveurs. `read` : pour une connexion encore ouverte, ses chemins par
    /// ces serveurs (chemin, octets, paquets), et si le chemin choisi en est ; rien : elle
    /// est fermée (oubliée).
    ///
    /// (v497) Et la limite de chaque nœud d'ici (`Load::limit`, `Load::usable`), apprise :
    /// à chaque relevé qui donne un débit, le retard de ses liens et son total font avancer
    /// `Learner`.
    pub(crate) fn rates(&mut self, now: Instant, read: impl Fn(&C) -> Option<Link<K>>) -> Vec<Load> {
        let since = self.at.map(|t| now.saturating_duration_since(t));
        let fresh = since.is_none_or(|d| d >= SENT_EVERY);
        // (Un relevé qui donne un débit : c'est une mesure pour l'apprentissage, une par
        // seconde au plus : ses attentes se comptent en mesures.)
        let measure = fresh
            && since.is_some_and(|d| d < SENT_GAP)
            && self
                .learned_at
                .is_none_or(|t| now.saturating_duration_since(t) >= LEARN_EVERY);
        let learn_dt = self
            .learned_at
            .map_or(1.0, |t| now.saturating_duration_since(t).as_secs_f64());
        if measure {
            self.learned_at = Some(now);
        }
        if fresh {
            self.at = Some(now);
            self.list.retain_mut(|w| {
                let Some(link) = read(&w.conn) else {
                    return false;
                };
                let sum = w.counted.step(link.paths);
                w.on = link.on;
                w.rate = match since {
                    Some(d) if d < SENT_GAP => sum / d.as_secs_f64(),
                    _ => 0.0,
                };
                // Son retard, et le plus court vu : deux fenêtres qui se relaient, pour
                // qu'un chemin qui change (plus long) finisse par compter pour ce qu'il est.
                match link.rtt.filter(|_| link.on) {
                    Some(rtt) => {
                        let rtt = rtt.as_secs_f64();
                        if w.relay.0 != link.relay || w.rtt.is_none() {
                            w.base = [rtt, f64::INFINITY];
                            w.base_at = Some(now);
                            w.age = 0;
                        } else if w.base_at.is_none_or(|t| now.saturating_duration_since(t) >= BASE_WINDOW)
                        {
                            w.base = [rtt, w.base[0]];
                            w.base_at = Some(now);
                        } else {
                            w.base[0] = w.base[0].min(rtt);
                        }
                        w.rtt = Some(rtt);
                        w.age = w.age.saturating_add(1);
                        w.relay = (link.relay, link.n0);
                    }
                    None => {
                        w.rtt = None;
                        w.age = 0;
                    }
                }
                true
            });
        }
        let mut loads: Vec<Load> = Vec::new();
        for w in &self.list {
            let i = match loads.iter().position(|l| l.local == w.local) {
                Some(i) => i,
                None => {
                    loads.push(Load {
                        local: w.local,
                        total: 0.0,
                        nodes: Vec::new(),
                        limit: LIMIT,
                        usable: USABLE,
                    });
                    loads.len() - 1
                }
            };
            let l = &mut loads[i];
            l.total += w.rate;
            if w.on {
                match l.nodes.iter_mut().find(|(n, _)| *n == w.node) {
                    Some((_, r)) => *r += w.rate,
                    None => l.nodes.push((w.node, w.rate)),
                }
            }
        }
        // (v497) La limite de chaque nœud d'ici : celle du serveur relais par où passent le
        // plus de ses liens.
        self.wanted
            .retain(|(_, t)| now.saturating_duration_since(*t) < WANT_LASTS);
        // (Un nœud d'ici qui n'a plus de connexion : ce qu'il a appris de son serveur reste.)
        let (kept, gone): (Vec<_>, Vec<_>) = std::mem::take(&mut self.learners)
            .into_iter()
            .partition(|(local, _, _)| loads.iter().any(|l| l.local == *local));
        self.learners = kept;
        for (_, k, mut le) in gone {
            le.rest();
            self.known.retain(|(x, _)| *x != k);
            self.known.push((k, le));
        }
        for l in &mut loads {
            let mine = || self.list.iter().filter(|w| w.local == l.local && w.on && w.rtt.is_some());
            let mut relays: Vec<((u64, bool), usize)> = Vec::new();
            for w in mine() {
                match relays.iter_mut().find(|(r, _)| *r == w.relay) {
                    Some((_, n)) => *n += 1,
                    None => relays.push((w.relay, 1)),
                }
            }
            // (À égalité : la plus petite empreinte, pour que le choix ne tourne pas.)
            let Some(((key, n0), _)) = relays
                .into_iter()
                .max_by(|a, b| a.1.cmp(&b.1).then(b.0 .0.cmp(&a.0 .0)))
            else {
                // Plus aucun lien par un serveur relais : ce qui était appris reste (`known`).
                if let Some(i) = self.learners.iter().position(|(x, _, _)| *x == l.local) {
                    let (_, k, mut le) = self.learners.remove(i);
                    le.rest();
                    self.known.retain(|(x, _)| *x != k);
                    self.known.push((k, le));
                }
                continue;
            };
            let i = match self.learners.iter().position(|(x, _, _)| *x == l.local) {
                Some(i) if self.learners[i].1 == key => i,
                other => {
                    // Un autre serveur (ou le premier) : ce qu'on sait de lui, sinon ce
                    // qu'on en suppose.
                    if let Some(i) = other {
                        let (_, k, mut le) = self.learners.remove(i);
                        le.rest();
                        self.known.retain(|(x, _)| *x != k);
                        self.known.push((k, le));
                    }
                    let le = self
                        .known
                        .iter()
                        .find(|(k, _)| *k == key)
                        .map(|(_, le)| le.clone())
                        .or_else(|| {
                            self.learners
                                .iter()
                                .find(|(_, k, _)| *k == key)
                                .map(|(_, _, le)| {
                                    let mut le = le.clone();
                                    le.rest();
                                    le
                                })
                        })
                        .unwrap_or_else(|| match self.supposed {
                            Some((limit, wait)) => {
                                let mut le = Learner::supposed(limit);
                                le.wait = wait;
                                le
                            }
                            None => Learner::new(n0),
                        });
                    self.learners.push((l.local, key, le));
                    self.learners.len() - 1
                }
            };
            let le = &mut self.learners[i].2;
            if measure {
                // Les liens qu'on peut juger : suivis depuis assez de relevés sur ce serveur.
                let (mut links, mut late, mut soft) = (0, 0, 0);
                let (mut excess, mut bases) = (0.0, 0.0);
                for w in mine().filter(|w| w.relay.0 == key && w.age >= LINK_AGE) {
                    let (rtt, base) = (w.rtt.unwrap_or(0.0), w.base[0].min(w.base[1]));
                    links += 1;
                    excess += (rtt - base).max(0.0);
                    bases += base;
                    if rtt >= base + LATE_HARD.max(1.5 * base) {
                        late += 1;
                    }
                    if rtt >= base + LATE_SOFT.max(0.5 * base) {
                        soft += 1;
                    }
                }
                let wanted = self.wanted.iter().any(|(x, _)| *x == l.local);
                let before = le.limit;
                let seen = Seen {
                    total: l.total,
                    links,
                    late,
                    soft,
                    wanted,
                    excess: if links > 0 { excess / links as f64 } else { 0.0 },
                    dt: learn_dt,
                    base: if links > 0 { bases / links as f64 } else { 0.0 },
                };
                #[cfg(test)]
                {
                    self.last.retain(|(x, _)| *x != l.local);
                    self.last.push((l.local, seen));
                }
                if let Some(how) = le.step(&seen) {
                    self.news.push((key, before, le.limit, how, seen));
                }
            }
            l.limit = le.limit;
            l.usable = le.usable();
        }
        loads
    }
}

/// (v497) Le plus court retard d'un lien est celui de la fenêtre en cours et de celle d'avant.
const BASE_WINDOW: Duration = Duration::from_secs(150);
/// (v497) Relevés de suite par le même serveur avant qu'un lien compte pour juger du retard
/// (ses premières mesures sont celles de l'ouverture de la connexion).
const LINK_AGE: u32 = 3;
/// (v497) Un lien est en retard quand son aller-retour dépasse le plus court vu d'autant
/// (secondes), ou de la moitié de lui-même si c'est plus : un peu (`LATE_SOFT` : une sonde
/// s'arrête là), ou franchement (`LATE_HARD`, ou une fois et demie lui-même : le serveur
/// retient). Sur le vrai réseau, sous la limite : 41 à 50 ms de médiane, 95 % sous 49 à 60 ;
/// au-dessus : 346 ms après quelques secondes, et ça grandit.
const LATE_SOFT: f64 = 0.025;
const LATE_HARD: f64 = 0.080;
/// (v497) Un plan qui a dit prendre plus est cru pendant ce temps.
const WANT_LASTS: Duration = Duration::from_millis(2500);
/// (v497) Une mesure pour l'apprentissage par ce temps au plus.
const LEARN_EVERY: Duration = Duration::from_millis(900);

/// (v497) Pas de limite connue : un serveur relais à nous, tant qu'on ne l'a pas vu retenir.
pub const UNKNOWN: f64 = 1.0e9;
/// (v497) Jamais appris plus bas que ça (octets par seconde) : en dessous, ce n'est plus une
/// limite de débit, c'est une panne.
pub const LIMIT_MIN: f64 = 16_000.0;
/// (v497) En dessous de ce total, des liens en retard ne disent rien du serveur (rien ne
/// passait : une coupure, pas une limite).
const BUSY: f64 = 12_000.0;
/// (v497) Une limite ne baisse jamais de plus que ça d'un coup (un hoquet du réseau ne la
/// divise pas par deux ; une vraie limite plus basse est retrouvée deux mesures plus tard).
const DROP_MAX: f64 = 0.7;
/// (v497) Après une saturation : le retard ne compte pas comme une saturation de plus pendant
/// `GRACE` mesures (le temps que le plan ralentisse et qu'une mesure le voie) ; après une
/// sonde arrêtée : `GRACE_PROBE`. Ensuite, c'est le retard qui baisse qui dit que la file se
/// vide (`DRAINS`). (Pas de débit réduit en plus pour la vider : le plan vise déjà plus bas
/// que le dépassement, `PLAN_OVERSHOOT` ; sur le vrai réseau, avec un débit réduit en plus,
/// neuf invités retombaient à 96 mises à jour par seconde pendant dix secondes.)
const GRACE: u8 = 2;
const GRACE_PROBE: u8 = 2;
/// (v497) Une file qui se vide : le retard moyen baisse d'au moins ça d'une mesure à l'autre
/// (secondes), ou d'un dixième. Ce retard-là ne compte pas comme une saturation de plus.
const DRAINS: f64 = 0.020;
/// (v497) La file qui s'allonge ne retire jamais plus que ça de ce qui est parti (une demie :
/// ce qui passe est au moins les deux tiers de ce qui part).
const GROWTH_MAX: f64 = 0.5;
/// (v497) Une sonde monte de ça par mesure (2 % de ce qu'on peut envoyer, 1 Ko/s au moins ;
/// 0,5 % une fois près de la limite crue, `PROBE_NEAR`) ;
/// entre deux sondes, au moins `PROBE_WAIT` mesures (une par seconde) après une limite vue
/// pour la première fois, le double chaque fois qu'une sonde retrouve la même limite (à 4 %
/// près), `PROBE_WAIT_MAX` au plus ; `PROBE_WAIT_KNOWN` au départ pour une limite déjà connue
/// (celle des serveurs de l'équipe d'iroh, ou gardée du lancement d'avant).
const PROBE_STEP: f64 = 0.02;
const PROBE_STEP_MIN: f64 = 1_000.0;
/// (v497) Au-delà de cette part de la limite crue, la sonde monte de `PROBE_STEP_NEAR` par
/// mesure (`Learner::probe_step`).
const PROBE_NEAR: f64 = 0.97;
const PROBE_STEP_NEAR: f64 = 0.005;
const PROBE_WAIT: u32 = 60;
const PROBE_WAIT_KNOWN: u32 = 600;
const PROBE_WAIT_MAX: u32 = 3600;
const PROBE_SAME: f64 = 0.04;
/// (v497) Une sonde s'arrête dès que le retard moyen des liens dépasse ça (secondes), ou un
/// huitième de leur plus court aller-retour, ou deux fois ce qu'il est au calme sur ce chemin
/// (`Learner::calm`), deux mesures de suite ; ou le double, une fois. Au calme, sur le vrai
/// réseau : de 0 à 9 ms le plus souvent, parfois 12 à 14.
const PROBE_EXCESS: f64 = 0.010;

/// (v497) Ce qu'on peut envoyer par un serveur relais dont la limite est `limit` sans y
/// arriver : la limite moins sa marge (8 Ko/s pour 123 : la mesure de la limite, les messages
/// d'entretien, la seconde que met une mesure à arriver ; 3 Ko/s au moins).
pub fn usable_of(limit: f64) -> f64 {
    if limit >= UNKNOWN {
        return UNKNOWN;
    }
    limit - (limit * (LIMIT - USABLE) / LIMIT).max(3_000.0)
}

/// (v497) Une mesure pour `Learner` : ce que ce nœud d'ici a envoyé par le serveur relais
/// pendant la seconde (octets, tout compris) ; ses liens qu'on peut juger, ceux qui sont
/// franchement en retard (`late`), un peu ou franchement (`soft`) ; un plan prendrait plus ;
/// leur retard moyen.
#[derive(Clone, Copy, Debug, Default)]
pub struct Seen {
    pub total: f64,
    pub links: usize,
    pub late: usize,
    pub soft: usize,
    pub wanted: bool,
    /// Le retard moyen de ces liens au-dessus de leur plus court (secondes) : une file qui
    /// se vide (il baisse d'une mesure à l'autre) n'est pas un serveur qui retient.
    pub excess: f64,
    /// Le temps depuis la mesure d'avant (secondes ; 0 : une seconde).
    pub dt: f64,
    /// Le plus court aller-retour de ces liens, en moyenne (secondes ; 0 : pas connu) : un
    /// chemin long a un retard qui bouge davantage.
    pub base: f64,
}

/// (v497) « Peu importe le relais utilisé, le jeu doit s'adapter automatiquement à la limite
/// du relais et faire le même exercice » (Viendax, 12 décembre 2026).
///
/// Avant, la limite était écrite dans le jeu : 123 Ko/s, mesurée le 5 décembre sur les
/// serveurs relais de l'équipe d'iroh (`LIMIT`) ; un serveur relais à nous n'en avait aucune
/// (rien n'était compté). Mais ces serveurs ont déjà changé la leur (45 Ko/s en v327), un
/// serveur à nous a celle de sa machine, et la ligne du PC qui sert peut être plus étroite que
/// tout ça. Maintenant la limite de chaque serveur est apprise en jouant, et le plan
/// (`Plan`) fait le même partage avec elle : 128 pour chacun d'abord, la place à parts
/// égales jusqu'à 256.
///
/// Ce qui se voit d'ici quand un serveur retient : il lit moins vite ce qu'on lui envoie, la
/// file s'allonge, et l'aller-retour de **tous** les liens qui passent par lui grandit
/// ensemble (346 ms au lieu de 41 sur le vrai réseau, à 3 % au-dessus de la limite), pendant
/// que le vrai compte plafonne à la limite (122 Ko/s pour 126 demandés).
///
/// - **Vers le bas** (`late`) : deux mesures de suite où la plupart des liens (3 sur 5 au
///   moins, deux liens au moins) sont franchement en retard pendant que ça débite : la
///   limite devient ce qui est passé pendant ces mesures (la plus basse des deux, moins ce
///   qui s'est ajouté à la file du serveur : le retard qui monte de 100 ms en une seconde,
///   c'est un dixième de ce qui part qui ne passe pas), jamais moins de 70 % de ce qu'elle
///   était d'un coup. Un lien seul en retard ne dit rien du
///   serveur (c'est sa ligne à lui), sauf si on envoie déjà presque tout ce qu'on croit
///   pouvoir.
/// - **Vers le haut** (une sonde) : seulement quand un plan a dit qu'il prendrait plus
///   (`Seen::wanted`), et pas avant un moment (`PROBE_WAIT`…) : ce qu'on peut envoyer monte de
///   2 % par seconde jusqu'à ce qu'on sait tenir, de 0,5 % au-delà, tant que rien n'est en
///   retard et que le plan suit. Au tout premier signe
///   d'une file (le retard moyen des liens monte de 10 ms, deux mesures de suite : bien avant
///   qu'un joueur le voie), la sonde s'arrête, et ce qui est passé sans retard est acquis : la
///   limite monte jusque-là, ou reste ce qu'elle était. Une sonde ne baisse jamais la limite.
/// - Un serveur à nous part sans limite (`UNKNOWN`) : tout le monde à 256, comme avant,
///   jusqu'au jour où il retient.
#[derive(Clone, Debug, PartialEq)]
pub struct Learner {
    limit: f64,
    /// La limite a été vue (une saturation, une sonde arrêtée, ou connue d'avant) ; sinon
    /// elle est supposée.
    measured: bool,
    /// Sonde en cours : ce qui est donné en plus de ce qu'on peut envoyer.
    boost: f64,
    /// Pendant cette sonde : le plus fort total passé sans aucun retard, sans compter les
    /// deux dernières mesures (`recent` : le retard met une à deux mesures à se voir dans
    /// l'aller-retour de QUIC) ; mesures de suite où le retard commence à monter.
    clear: f64,
    recent: [f64; 2],
    rising: u8,
    /// Mesures avant la prochaine sonde ; l'attente qui suivra la prochaine sonde arrêtée.
    wait: u32,
    backoff: u32,
    /// Mesures franchement en retard de suite, et le plus bas de leurs totaux ; le retard
    /// moyen à la mesure d'avant ; et le retard moyen au calme (hors sonde, sans lien en
    /// retard), lissé : le bruit de ce chemin, pour ne pas le prendre pour une file.
    sat: (u8, f64),
    excess: f64,
    calm: f64,
    grace: u8,
}

impl Learner {
    /// Au départ : un serveur de l'équipe d'iroh (`n0` : la limite mesurée au labo), ou un
    /// serveur à nous (aucune limite connue).
    pub fn new(n0: bool) -> Self {
        Self {
            limit: if n0 { LIMIT } else { UNKNOWN },
            measured: n0,
            boost: 0.0,
            clear: 0.0,
            recent: [0.0; 2],
            rising: 0,
            wait: PROBE_WAIT_KNOWN,
            backoff: PROBE_WAIT_KNOWN,
            sat: (0, 0.0),
            excess: 0.0,
            calm: 0.0,
            grace: 0,
        }
    }

    /// Une limite déjà vue (gardée du lancement d'avant), et l'attente entre deux sondes.
    pub fn known(limit: f64, backoff: u32) -> Self {
        let backoff = backoff.clamp(PROBE_WAIT, PROBE_WAIT_MAX);
        Self {
            limit: limit.max(LIMIT_MIN),
            measured: true,
            wait: backoff.max(PROBE_WAIT_KNOWN),
            backoff,
            ..Self::new(false)
        }
    }

    /// (Essais) Une limite supposée, à vérifier tout de suite.
    pub fn supposed(limit: f64) -> Self {
        Self {
            limit,
            measured: false,
            wait: 0,
            backoff: PROBE_WAIT,
            ..Self::new(false)
        }
    }

    pub fn limit(&self) -> f64 {
        self.limit
    }

    /// Ce qu'on peut envoyer en ce moment : la limite moins sa marge, plus la sonde en cours.
    pub fn usable(&self) -> f64 {
        let u = usable_of(self.limit);
        if u >= UNKNOWN {
            u
        } else {
            u + self.boost
        }
    }

    /// Plus aucun lien par ce serveur : la sonde en cours s'arrête là, le reste est gardé.
    fn rest(&mut self) {
        self.end_probe();
        self.sat = (0, 0.0);
        self.grace = 0;
    }

    /// La sonde s'arrête sans retard : ce qui est passé est acquis.
    fn end_probe(&mut self) {
        if self.boost > 0.0 && self.clear > self.limit {
            self.limit = self.clear;
            self.measured = true;
        }
        self.boost = 0.0;
        self.clear = 0.0;
        self.recent = [0.0; 2];
        self.rising = 0;
    }

    /// Une mesure. Rend comment la limite vient de changer, si elle a changé.
    pub fn step(&mut self, m: &Seen) -> Option<&'static str> {
        let most = |n: usize| m.links >= 2 && 5 * n >= 3 * m.links;
        // (Un lien seul : sa ligne à lui, sauf si on envoie presque tout ce qu'on croit
        // pouvoir.)
        let alone = m.links == 1 && m.total >= 0.9 * self.usable();
        // (Une file qui se vide : le retard baisse nettement d'une mesure à l'autre. Ce
        // retard-là est celui d'avant, pas un serveur qui retient ce qu'on lui envoie
        // maintenant.)
        let draining = m.excess < self.excess - DRAINS || m.excess < 0.9 * self.excess;
        // De combien la file s'allonge par seconde (secondes de retard par seconde) : c'est
        // la part de ce qu'on envoie qui ne passe pas.
        let dt = if m.dt > 0.0 { m.dt.clamp(0.5, 3.0) } else { 1.0 };
        let growth = ((m.excess - self.excess) / dt).clamp(0.0, GROWTH_MAX);
        self.excess = m.excess;
        let late = m.total >= BUSY && (most(m.late) || (alone && m.late == 1));
        let hard = late && !draining;
        let soft = late || (m.total >= BUSY && (most(m.soft) || (alone && m.soft == 1)));
        if self.grace > 0 {
            // (La file se vide encore : ce retard-là est celui d'avant.)
            self.grace -= 1;
            self.sat = (0, 0.0);
            self.wait = self.wait.saturating_sub(1);
            return None;
        }
        // Une sonde en cours.
        if self.boost > 0.0 {
            // Elle s'arrête au tout premier signe d'une file : le retard moyen qui commence
            // à monter (10 ms, ou un huitième du plus court aller-retour, ou deux fois ce
            // qu'il est au calme sur ce chemin, deux mesures de suite ; le double, une
            // fois), bien avant qu'un joueur le voie. Sur le vrai
            // réseau (12 décembre), à 2 % de plus par seconde : +10 puis +13 ms à 122 et
            // 124 Ko/s partis (la limite est à 123) ; deux secondes plus tard, +64 ms, et les
            // mises à jour arrivaient avec 160 ms de retard.
            let hint = PROBE_EXCESS.max(m.base / 8.0).max(2.0 * self.calm);
            self.rising = if m.excess >= hint { self.rising + 1 } else { 0 };
            let queue = soft || m.excess >= 2.0 * hint;
            if queue || self.rising >= 2 {
                // Ce qui est passé sans retard est acquis. Une sonde ne baisse jamais la
                // limite (un retard d'un instant, qui ne doit rien au serveur, l'arrête
                // seulement plus tôt) : c'est un serveur qui retient pour de bon, hors
                // sonde, qui la baisse.
                let before = self.limit;
                self.limit = self.clear.max(before);
                self.measured = true;
                self.boost = 0.0;
                self.clear = 0.0;
                self.recent = [0.0; 2];
                self.rising = 0;
                self.sat = (0, 0.0);
                let same = self.limit <= before * (1.0 + PROBE_SAME);
                self.backoff = if same {
                    (self.backoff * 2).min(PROBE_WAIT_MAX)
                } else {
                    PROBE_WAIT
                };
                self.wait = self.backoff;
                self.grace = GRACE_PROBE;
                return (!same).then_some("plus est passé sans retard");
            }
            if m.excess < hint {
                self.clear = self.clear.max(self.recent[0]);
                self.recent = [self.recent[1], m.total];
            }
            if !m.wanted {
                // Plus personne n'en veut : ce qui est passé est acquis.
                let before = self.limit;
                self.end_probe();
                self.wait = PROBE_WAIT;
                return (self.limit > before * (1.0 + PROBE_SAME))
                    .then_some("plus est passé sans retard");
            }
            // Le plan suit-il ? (Sinon on attend qu'il prenne ce qui est donné.)
            if m.total >= 0.9 * self.usable() && self.rising == 0 {
                self.boost += self.probe_step();
            }
            return None;
        }
        // Hors sonde : le serveur retient-il ?
        if hard {
            let low = if self.sat.0 == 0 { m.total } else { self.sat.1.min(m.total) };
            self.sat = (self.sat.0 + 1, low);
            if self.sat.0 >= 2 {
                let before = self.limit;
                let floor = if before >= UNKNOWN { 0.0 } else { DROP_MAX * before };
                // Ce qu'il laisse passer : ce qui est parti, moins ce qui s'est ajouté à sa
                // file pendant ce temps (les tampons en avalent une part quelques secondes
                // avant que ce qui part plafonne : sur le vrai réseau, 139 puis 134 Ko/s
                // partis pour 123 qui passent, et le retard qui monte de 98 ms en une
                // seconde ; 134 / 1,098 = 122). (Jamais vers le haut : ce qui part pendant
                // qu'il retient n'est pas plus que ce qu'il laisse passer.)
                let passed = low.min(m.total / (1.0 + growth));
                self.limit = passed.max(floor).max(LIMIT_MIN).min(before);
                self.measured = true;
                self.sat = (0, 0.0);
                self.grace = GRACE;
                self.backoff = PROBE_WAIT;
                self.wait = self.backoff;
                return (self.limit < before).then_some("ses liens ont pris du retard");
            }
            return None;
        }
        if !late {
            self.sat = (0, 0.0);
        }
        if !soft && m.links > 0 {
            self.calm += 0.1 * (m.excess - self.calm);
        }
        self.wait = self.wait.saturating_sub(1);
        // Une sonde : quelqu'un prendrait plus, rien n'est en retard, on envoie déjà ce
        // qu'on peut.
        if m.wanted
            && !soft
            && self.wait == 0
            && self.limit < UNKNOWN
            && m.links >= 1
            && m.total >= 0.9 * self.usable()
        {
            self.clear = m.total.min(usable_of(self.limit));
            self.recent = [self.clear; 2];
            self.rising = 0;
            self.boost = self.probe_step();
        }
        None
    }

    /// De combien la sonde monte à cette mesure : 2 % tant qu'on est sous ce qu'on sait
    /// tenir (97 % de la limite crue), 0,5 % au-delà. Le retard d'une file met deux à trois
    /// mesures à se voir : à 2 % par seconde, la sonde était alors 9 % au-dessus de la limite
    /// et les mises à jour arrivaient avec 130 à 160 ms de retard (vrai réseau, 12
    /// décembre) ; à 0,5 %, elle n'est que 1,5 % au-dessus (une vingtaine de millisecondes).
    fn probe_step(&self) -> f64 {
        let near = self.usable() >= PROBE_NEAR * self.limit;
        let step = if near { PROBE_STEP_NEAR } else { PROBE_STEP };
        (step * self.usable()).max(if near { PROBE_STEP_MIN / 4.0 } else { PROBE_STEP_MIN })
    }
}

/// (v475) Une cadence : `k` mises à jour tous les 16 pas (le jeu fait 256 pas par seconde :
/// `16 k` mises à jour par seconde). De 256 à 128 (`k` de 16 à 8), par paliers de 16 mises à
/// jour par seconde : « un tick variable, jamais en dessous de 128, jusqu'à 256, par 1, 2, 4,
/// 8 ou 16 ticks, le meilleur pour nos besoins » (Viendax, 7 décembre 2026). Un palier de 16
/// coûte environ 2 Ko/s par joueur : assez fin pour prendre la place qu'il y a, sans changer
/// sans cesse. En dessous de 128, la moitié à chaque palier (64, 32, 16), comme avant. Un jeu
/// d'avant ne connaît que 256, 128, 64, 32 et 16 (`coarse`).
///
/// (v486) Le plan descend aussi sous 128 par paliers de 16, pour qui les connaît (112, 96,
/// 80…) : dans une partie à plus de 10 joueurs par les seuls serveurs d'iroh, tous à 96
/// plutôt que quelques-uns à 128 et les autres à 64 (`slower`, `faster`).
pub const FULL: u8 = 16;
/// La cadence la plus lente (16 mises à jour par seconde).
pub const SLOWEST: u8 = 1;
/// 128 mises à jour par seconde.
pub const HALF: u8 = 8;

/// (v475) Le palier du dessous (`fine` : le jeu en face connaît les paliers de 16 ; (v486)
/// sous 128 aussi).
pub fn slower(k: u8, fine: bool) -> u8 {
    if fine {
        k.saturating_sub(1).max(SLOWEST)
    } else if k > HALF {
        HALF
    } else {
        (k / 2).max(SLOWEST)
    }
}

/// (v475) Le palier du dessus.
pub fn faster(k: u8, fine: bool) -> u8 {
    if fine {
        (k + 1).min(FULL)
    } else if k >= HALF {
        FULL
    } else {
        (k * 2).min(HALF)
    }
}

/// (v475) Le palier le plus proche en dessous que connaît un jeu d'avant (16, 8, 4, 2, 1).
pub fn coarse(k: u8) -> u8 {
    let k = k.clamp(SLOWEST, FULL);
    1 << (7 - k.leading_zeros())
}

/// (v475) Une mise à jour part-elle au pas `t`, à la cadence `k`, une sur `per` ? Les pas où
/// elle part sont répartis aussi également que possible (un ou deux pas d'écart à 192 par
/// seconde). Aux cadences d'avant (16, 8, 4, 2, 1), exactement les mêmes pas qu'avant : `t`
/// multiple de `16 / k` (de `per · 16 / k` une sur `per`).
pub fn cadence_due(t: u32, k: u8, per: u32) -> bool {
    let (k, d) = (u64::from(k.clamp(SLOWEST, FULL)), 16 * u64::from(per.max(1)));
    let t = u64::from(t);
    t == 0 || t * k / d != (t - 1) * k / d
}

/// (v475) Le pas de la mise à jour qui précède celle qui part au pas `t` (cadence `k`, une sur
/// `per`) ; 0 s'il n'y en a pas.
pub fn cadence_prev(t: u32, k: u8, per: u32) -> u32 {
    let (k, d) = (u64::from(k.clamp(SLOWEST, FULL)), 16 * u64::from(per.max(1)));
    let j = u64::from(t) * k / d;
    if j == 0 {
        return 0;
    }
    ((j - 1) * d).div_ceil(k) as u32
}

/// (v475) Combien de mises à jour partent du pas `a` au pas `b` compris (cadence `k`, une sur
/// `per`).
pub fn cadence_count(a: u32, b: u32, k: u8, per: u32) -> u32 {
    if b < a {
        return 0;
    }
    let (k, d) = (u64::from(k.clamp(SLOWEST, FULL)), 16 * u64::from(per.max(1)));
    // (Celles des pas 1 à `t`.)
    let upto = |t: u64| t * k / d;
    let n = match a {
        0 => upto(u64::from(b)) + 1,
        _ => upto(u64::from(b)) - upto(u64::from(a) - 1),
    };
    n as u32
}

/// (v452) Le plan de l'hôte d'une partie pour ses invités joints par les serveurs relais
/// d'iroh : la cadence de chacun pour que tout ce que ce PC envoie par ces serveurs tienne
/// dans `USABLE`. Décision de Viendax du 5 décembre : « juste la vraie limite d'iroh dans le
/// jeu, simple pour les joueurs ». (v475) Par paliers de 16 mises à jour par seconde entre 256
/// et 128 (`FULL`, `slower`, `faster`).
///
/// Avant, chaque invité partait à 256 mises à jour par seconde et ne descendait qu'en voyant
/// son retard monter, puis réessayait plus haut toutes les minutes. Maintenant l'hôte reçoit
/// chaque seconde le vrai compte (`Sent`) et règle la cadence d'avance : un invité qui arrive
/// a la sienne dès sa première mise à jour. Sa propre demande garde le dernier mot vers le
/// bas.
///
/// Mesuré sur le vrai réseau le 5 décembre (mises à jour de 62 octets, celles d'une partie à
/// 10) : un invité coûte à ce PC 37,7 Ko/s à 256, 18,7 à 128 (21,2 si ses entrées partent
/// image par image), 10,3 à 64. Soit, par ce seul chemin : 3 invités à 256 (de justesse), 6
/// à 128, ou 9 dont 2 à 128 et 7 à 64. Le plan lui-même, essayé sur le vrai réseau avec 9
/// invités : 105 Ko/s, retard médian 50 ms, 95 % sous 60 ; quelqu'un se met à parler (50 Ko/s
/// de plus) : trois secondes pour s'y faire.
///
/// (v486) « Utilise bien jusqu'au 115 quand dispo, fait une moyenne maximale de ce que les
/// joueurs peuvent envoyer avec ça au maximum : tous les joueurs, s'ils demandent tous autant
/// au réseau, le réseau leur donnera autant ; et si la demande est disproportionnée, 128
/// minimum pour tout le monde en 5v5 en tout cas, et peut monter à 256 » (Viendax, 8 décembre
/// 2026). Le plan monte maintenant jusqu'à `USABLE` (avant : 90 %), partage la place à parts
/// égales en octets au-dessus de 128 (`fit`), descend sous 128 par paliers de 16 quand il le
/// faut, et prend un invité de la voie iroh à son coût (`COST_DEFAULT_WAY`).
#[derive(Default)]
pub struct Plan {
    /// Par invité : ce que coûterait son lien à 256 mises à jour par seconde (octets par
    /// seconde, tout compris), d'après ce qu'il coûte à sa cadence du moment.
    cost: HashMap<u64, f64>,
    /// La cadence plafond de ceux que le plan ralentit.
    cadence: HashMap<u64, u8>,
    /// Ce que ce PC envoie d'autre par ces serveurs (monte tout de suite, redescend lissé).
    other: f64,
    /// Mesures à attendre avant de relever une cadence.
    hold: u8,
    /// Ceux dont la cadence a changé entre deux mesures : leur prochaine mesure, à cheval
    /// sur deux cadences, ne dit pas ce que coûte leur lien.
    skip: Vec<u64>,
    /// (v497) Ce qu'on peut envoyer par le serveur relais de ce PC, appris (`Learner`,
    /// `Load::usable`) ; rien : `USABLE`, la limite connue des serveurs de l'équipe d'iroh.
    usable: Option<f64>,
    /// (v497) À la dernière mesure, quelqu'un avait moins que ce qu'il demande : le plan
    /// prendrait plus s'il y en avait (`wants_more`).
    capped: bool,
}

/// (v452) Un invité joint par les serveurs relais d'iroh, à une mesure.
#[derive(Clone, Copy, Debug)]
pub struct PlanGuest {
    pub id: u64,
    /// Ce que son lien a coûté à ce PC pendant la seconde mesurée (octets par seconde).
    pub rate: f64,
    /// (v475) La cadence qu'il demande lui-même (au plus), et celle qu'il a eue pendant cette
    /// seconde (`k`, voir `FULL`).
    pub asked: u8,
    pub served: u8,
    /// (v475) Son jeu connaît les paliers de 16 (sinon : 256, 128, 64, 32, 16).
    pub fine: bool,
    /// (v486) Ses mises à jour prennent la voie iroh (v485, plus légères) : tant que rien
    /// n'est mesuré, il coûte `COST_DEFAULT_WAY`, pas `COST_DEFAULT`.
    pub light: bool,
}

/// Pour relever une cadence, il faut que tout tienne dans ce qui est disponible (v486 :
/// jusqu'à `USABLE` ; avant, 90 %), d'après ce que coûtent les liens, et attendre
/// `PLAN_HOLD` mesures (une par seconde) après un ralentissement, (v486) `PLAN_HOLD_ARRIVAL`
/// après une arrivée (le temps de mesurer le nouveau venu : sa première seconde, à cheval
/// sur son arrivée, ne compte pas), `PLAN_HOLD_UP` après avoir relevé d'un palier de 16
/// (`PLAN_HOLD_UP_COARSE` d'un palier d'avant, qui double la cadence ; si c'était trop, la
/// mesure suivante le dit et on ralentit tout de suite).
const PLAN_HOLD: u8 = 10;
const PLAN_HOLD_ARRIVAL: u8 = 3;
const PLAN_HOLD_UP: u8 = 1;
const PLAN_HOLD_UP_COARSE: u8 = 3;
/// (v486) Ce qu'une seconde peut coûter de plus que prévu sans que personne ralentisse : le
/// plan monte jusqu'à `USABLE` d'après les coûts, et une seconde n'est jamais tout à fait la
/// même que la précédente (mesuré sur le vrai réseau : de 2 à 3 Ko/s d'une seconde à
/// l'autre à 9 invités). Au-delà, il ralentit. À 118 Ko/s, tout passe encore (`USABLE`).
const PLAN_TOLERANCE: f64 = 2_500.0;
/// Quand la mesure dépasse ce qu'on peut envoyer, le plan vise plus bas que le dépassement,
/// de cette part en plus : ralentir un lien ne rend que ce qui dépend de sa cadence, pas ce
/// qui lui part d'autre (la voix). Mesuré sur le vrai réseau : sans ça, quand quelqu'un se
/// met à parler à neuf invités, le plan mettait plus de six secondes à s'y faire.
const PLAN_OVERSHOOT: f64 = 0.67;
/// Ce que coûte un lien à 256 mises à jour par seconde tant que rien n'est mesuré (deux fois
/// les 18,7 Ko/s mesurés à 128).
pub const COST_DEFAULT: f64 = 37_400.0;
/// (v486) Le même, pour un invité dont les mises à jour prennent la voie iroh (v485) : deux
/// fois les 10,5 à 11 Ko/s mesurés à 128 sur le vrai réseau (7 décembre, 9 invités, tout
/// compris), arrondi au-dessus. Avec `COST_DEFAULT`, neuf invités arrivés ensemble passaient
/// leurs dix premières secondes à 3 × 128 et 6 × 64.
/// (v504) Les accusés de réception de l'hôte partent dans ses mises à jour : 10,4 Ko/s à 128
/// (11,0 sans ; vrai réseau, 12 décembre, 9 invités), deux fois, arrondi au-dessus.
pub const COST_DEFAULT_WAY: f64 = 21_000.0;

/// (v452) La cadence de chaque invité pour que le total tienne dans `avail` (octets par
/// seconde). `guests` : son numéro, ce que coûte son lien à 256 mises à jour par seconde, la
/// cadence qu'il demande (au plus), celle qu'il a, et (v475) s'il connaît les paliers de 16.
///
/// (v486) Le partage voulu par Viendax (voir `Plan`) : d'abord 128 pour chacun (`HALF`, ou
/// sa demande si elle est plus basse) ; puis la place qui reste, palier par palier, à celui
/// qui en prendrait le moins en octets (`raise`) : la même part à chacun, jusqu'à 256 (sa
/// demande) ; un lien qui coûte plus cher (des mises à jour plus grosses) monte moins haut,
/// jamais sous 128. Ce qu'un palier trop cher pour l'un laisse va à un autre : toute la place
/// est prise, à moins d'un palier près.
///
/// Quand 128 ne tient pas pour tous : le plus rapide ralentit d'un palier tant que ça ne tient
/// pas (v486 : de 16 par seconde sous 128 aussi, pour qui connaît les paliers de 16) : tous à
/// la même cadence, à un palier près. Entre deux aussi rapides : d'abord celui qui a déjà
/// moins que ça (rien ne change pour lui), puis le dernier arrivé (le choix ne change pas
/// d'une mesure à l'autre).
pub fn fit(guests: &[(u64, f64, u8, u8, bool)], avail: f64) -> Vec<(u64, u8)> {
    let cap = |g: &(u64, f64, u8, u8, bool)| {
        let cap = g.2.clamp(SLOWEST, FULL);
        if g.4 {
            cap
        } else {
            coarse(cap)
        }
    };
    let start: Vec<u8> = guests.iter().map(|g| cap(g).min(HALF)).collect();
    let bytes = |g: &(u64, f64, u8, u8, bool), k: u8| g.1 * f64::from(k) / f64::from(FULL);
    let sum: f64 = guests.iter().zip(&start).map(|(g, k)| bytes(g, *k)).sum();
    if sum <= avail {
        return raise(guests, &start, avail);
    }
    let mut plan: Vec<(u64, f64, u8, u8, bool)> = guests
        .iter()
        .zip(&start)
        .map(|(g, k)| (g.0, g.1, *k, g.3, g.4))
        .collect();
    loop {
        let sum: f64 = plan.iter().map(|g| bytes(g, g.2)).sum();
        if sum <= avail {
            break;
        }
        let next = plan.iter_mut().filter(|g| g.2 > SLOWEST).max_by(|a, b| {
            a.2.cmp(&b.2)
                .then((a.3 < a.2).cmp(&(b.3 < b.2)))
                .then(a.0.cmp(&b.0))
        });
        match next {
            Some(g) => g.2 = slower(g.2, g.4),
            None => break,
        }
    }
    plan.into_iter().map(|g| (g.0, g.2)).collect()
}

/// (v486) Depuis les cadences `from` (une par invité de `guests`, comme dans `fit`), sans en
/// baisser aucune : la place qui reste dans `avail`, palier par palier, à celui qui en
/// prendrait le moins en octets avec ce palier (un jeu d'avant passe de 128 à 256 d'un coup :
/// il attend que les autres en soient près), jusqu'à sa demande, tant qu'un palier de
/// quelqu'un tient. Entre deux qui en prendraient autant : le plus lent, puis celui qui a
/// déjà ce palier (le plan ne tourne pas d'une mesure à l'autre), puis le premier arrivé.
pub fn raise(guests: &[(u64, f64, u8, u8, bool)], from: &[u8], avail: f64) -> Vec<(u64, u8)> {
    let cap = |g: &(u64, f64, u8, u8, bool)| {
        let cap = g.2.clamp(SLOWEST, FULL);
        if g.4 {
            cap
        } else {
            coarse(cap)
        }
    };
    let bytes = |g: &(u64, f64, u8, u8, bool), k: u8| g.1 * f64::from(k) / f64::from(FULL);
    let mut k: Vec<u8> = from.to_vec();
    let mut sum: f64 = guests.iter().zip(&k).map(|(g, k)| bytes(g, *k)).sum();
    loop {
        let mut best: Option<(usize, u8, f64)> = None;
        for (i, g) in guests.iter().enumerate() {
            if k[i] >= cap(g) {
                continue;
            }
            let up = faster(k[i], g.4).min(cap(g));
            let add = bytes(g, up) - bytes(g, k[i]);
            if sum + add > avail {
                continue;
            }
            let key = |i: usize, up: u8| {
                let g = &guests[i];
                (bytes(g, up), k[i], g.3 < up, g.0)
            };
            let better = match best {
                None => true,
                Some((j, up_j, _)) => {
                    let (a, b) = (key(i, up), key(j, up_j));
                    a.0 < b.0 || (a.0 == b.0 && (a.1, a.2, a.3) < (b.1, b.2, b.3))
                }
            };
            if better {
                best = Some((i, up, add));
            }
        }
        match best {
            Some((i, up, add)) => {
                k[i] = up;
                sum += add;
            }
            None => break,
        }
    }
    guests.iter().zip(k).map(|(g, k)| (g.0, k)).collect()
}

impl Plan {
    /// (v475) La cadence plafond de cet invité (`FULL` : le plan ne le ralentit pas).
    pub fn cadence(&self, id: u64) -> u8 {
        self.cadence.get(&id).copied().unwrap_or(FULL)
    }

    /// Ce que ce PC envoie d'autre par ces serveurs, d'après les dernières mesures.
    pub fn other(&self) -> f64 {
        self.other
    }

    /// Cet invité est-il déjà dans le plan ?
    pub fn knows(&self, id: u64) -> bool {
        self.cost.contains_key(&id)
    }

    /// Plus personne par ces serveurs (ou la partie n'est plus servie par ce PC).
    pub fn clear(&mut self) {
        *self = Self {
            usable: self.usable,
            ..Self::default()
        };
    }

    /// (v497) Ce qu'on peut envoyer par le serveur relais de ce PC (`Load::usable`) : le
    /// plan partage ça, plus `USABLE`. À redire à chaque mesure, avant `step`.
    pub fn set_usable(&mut self, usable: f64) {
        self.usable = Some(usable.max(0.0));
    }

    /// (v497) Ce que le plan partage.
    pub fn usable(&self) -> f64 {
        self.usable.unwrap_or(USABLE)
    }

    /// (v497) Quelqu'un a moins que ce qu'il demande parce que la place manque : le plan
    /// prendrait plus (de quoi sonder la limite plus haut, `iroh_want`).
    pub fn wants_more(&self) -> bool {
        self.capped
    }

    /// Une mesure (`measured` ; `total` : tout ce que ce PC envoie par ces serveurs ;
    /// `guests` : ceux de la partie qui y passent, et ce que leur lien a coûté), ou, entre deux
    /// mesures, un invité de plus (les mêmes chiffres qu'à la dernière mesure). Un nouveau
    /// venu a sa cadence tout de suite, d'après ce que coûtent les autres. Pour les autres :
    /// ralentir se fait tout de suite, jusqu'à ce qui tient (v475 : d'un coup, plusieurs
    /// paliers s'il le faut ; (v486) vers leur part, `fit`) ; relever, d'un palier, attend une
    /// mesure où ça tient, et `PLAN_HOLD` mesures sans ralentissement (`PLAN_HOLD_ARRIVAL`
    /// après une arrivée). Vrai si une cadence a changé.
    pub fn step(&mut self, total: f64, guests: &[PlanGuest], measured: bool) -> bool {
        let here = |id: &u64| guests.iter().any(|g| g.id == *id);
        self.cost.retain(|id, _| here(id));
        self.cadence.retain(|id, _| here(id));
        if guests.is_empty() {
            self.clear();
            return false;
        }
        let usable = self.usable();
        // Ce que coûterait chaque lien à 256, d'après ce qu'il a coûté à sa cadence pendant
        // la seconde mesurée : plus que prévu, c'est pris tout de suite ; moins, lissé. Un
        // nouveau venu : ce que coûte le plus cher des autres, ou le coût de départ ((v486)
        // celui de la voie iroh si ses mises à jour la prennent).
        let known = self.cost.values().copied().reduce(f64::max);
        let mut new = Vec::new();
        for g in guests {
            match self.cost.get_mut(&g.id) {
                Some(cost) if measured && g.rate > 500.0 && !self.skip.contains(&g.id) => {
                    let x = g.rate * f64::from(FULL) / f64::from(g.served.clamp(SLOWEST, FULL));
                    *cost = x.max(0.5 * *cost + 0.5 * x);
                }
                Some(_) => {}
                None => {
                    let start = if g.light {
                        COST_DEFAULT_WAY
                    } else {
                        COST_DEFAULT
                    };
                    self.cost.insert(g.id, known.unwrap_or(start));
                    new.push(g.id);
                }
            }
        }
        // Ce qui reste pour eux : ce qu'on peut envoyer, moins ce que ce PC envoie d'autre
        // par ces serveurs (les messages des invités sur la voie rapide, des cartes…). Une
        // mesure qui a dépassé : plus bas que le dépassement (`PLAN_OVERSHOOT`).
        let mut avail = usable - self.other;
        if measured {
            self.skip.clear();
            let ours: f64 = guests.iter().map(|g| g.rate).sum();
            let other = (total - ours).max(0.0);
            self.other = other.max(0.5 * self.other + 0.5 * other);
            avail = usable - self.other;
            if total > usable + PLAN_TOLERANCE {
                avail -= PLAN_OVERSHOOT * (total - usable);
            }
        }
        let avail = avail.max(0.0);
        // (Un nouveau venu compte comme le plus lent : il ralentit avant ceux qui sont là.)
        let mut costs: Vec<(u64, f64, u8, u8, bool)> = guests
            .iter()
            .map(|g| {
                let asked = g.asked.clamp(SLOWEST, FULL);
                let has = if new.contains(&g.id) {
                    SLOWEST
                } else {
                    asked.min(self.cadence(g.id))
                };
                (g.id, self.cost[&g.id], asked, has, g.fine)
            })
            .collect();
        costs.sort_by_key(|c| c.0);
        // La part de chacun (`fit`) ; les nouveaux venus en prennent tout de suite 128 au plus.
        // Les autres n'y descendent que si ce qui part alors ne tiendrait pas (à
        // `PLAN_TOLERANCE` près) : dans ce qui tient, personne n'est ralenti pour en relever
        // un autre.
        let fair = fit(&costs, avail);
        // (Un nouveau venu part de 128 au plus, sa part s'il n'y a pas de quoi : on ne sait pas
        // encore ce qu'il coûte, et neuf liens qui partent ensemble au plus haut font attendre
        // leurs premières mises à jour quelques secondes (mesuré sur le vrai réseau : 4 s
        // au-dessus de 100 ms à 110 Ko/s, 2 s à 97). Il monte avec les autres, une fois mesuré.)
        let mut next: Vec<u8> = costs
            .iter()
            .zip(&fair)
            .map(|(c, f)| {
                if new.contains(&c.0) {
                    f.1.min(HALF)
                } else {
                    c.3
                }
            })
            .collect();
        let bytes = |c: &(u64, f64, u8, u8, bool), k: u8| c.1 * f64::from(k) / f64::from(FULL);
        let sum: f64 = costs.iter().zip(&next).map(|(c, k)| bytes(c, *k)).sum();
        let (mut slowed, mut raised, mut coarse_up) = (false, false, false);
        if sum > avail + PLAN_TOLERANCE {
            for (f, k) in fair.iter().zip(next.iter_mut()) {
                if *k > f.1 {
                    *k = f.1;
                    slowed = true;
                }
            }
        } else if measured && self.hold == 0 && new.is_empty() {
            // Relever : vers ce que la place laisse depuis les cadences d'aujourd'hui, d'un
            // palier à la fois.
            let may = raise(&costs, &next, avail);
            for ((c, m), k) in costs.iter().zip(&may).zip(next.iter_mut()) {
                if m.1 > *k {
                    *k = faster(*k, c.4).min(m.1);
                    raised = true;
                    coarse_up |= !c.4;
                }
            }
        }
        // (v497) Quelqu'un reste sous ce qu'il demande : le plan prendrait plus.
        self.capped = costs.iter().zip(&next).any(|(c, k)| {
            let cap = if c.4 { c.2 } else { coarse(c.2) };
            *k < cap
        });
        for (c, k) in costs.iter().zip(&next) {
            let (id, asked, now) = (c.0, c.2, c.3);
            if !measured && (*k != now || new.contains(&id)) {
                self.skip.push(id);
            }
            if *k < asked {
                self.cadence.insert(id, *k);
            } else {
                self.cadence.remove(&id);
            }
        }
        if slowed {
            self.hold = PLAN_HOLD;
        } else if !new.is_empty() {
            self.hold = self.hold.max(PLAN_HOLD_ARRIVAL);
        } else if raised {
            self.hold = if coarse_up { PLAN_HOLD_UP_COARSE } else { PLAN_HOLD_UP };
        } else if measured {
            self.hold = self.hold.saturating_sub(1);
        }
        slowed || raised || !new.is_empty()
    }
}

/// Compte l'envoi de `n` octets par les serveurs relais d'iroh ; écrit la ligne du journal
/// quand c'est le moment.
pub(crate) fn note(n: usize, key: Option<Key>) {
    let now = Instant::now();
    let report = {
        let mut g = BUCKET.lock().unwrap();
        let b = g.get_or_insert_with(|| Bucket::new(now));
        b.note(n, key, now);
        b.report(now)
    };
    if let Some(r) = report {
        let kinds = minelib_net::traffic::recent(&r.keys);
        log::warn!("{}", r.line(&kinds));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ce qui dépasse `PER_S` (après la réserve) est compté, et la ligne du journal dit
    /// combien, le plus fort débit d'une seconde et ce que ces liens envoyaient.
    #[test]
    fn going_beyond_iroh_servers_known_limit_is_logged() {
        let t0 = Instant::now();
        let mut b = Bucket::new(t0);
        // 25 Ko d'un coup : sous la réserve.
        assert!(!b.note(25_000, None, t0));
        // Puis 2 Mo d'un coup : de trop, sauf ce qui restait de la réserve.
        let a: std::net::SocketAddr = "127.0.0.1:50001".parse().unwrap();
        let c: std::net::SocketAddr = "127.0.0.1:50002".parse().unwrap();
        let k = minelib_net::traffic::key(a, c);
        for _ in 0..125 {
            assert!(b.note(16_000, k, t0));
        }
        let over = cost(25_000) + 125.0 * cost(16_000) - BURST;
        // Ensuite, sous le rythme permis (9 Ko tous les dixièmes de seconde) : plus rien de trop.
        for i in 11..=50u64 {
            assert!(!b.note(9_000, None, t0 + Duration::from_millis(100 * i)));
        }
        assert!(b.report(t0 + Duration::from_secs(5)).is_none());
        let r = b
            .report(t0 + Duration::from_secs(25))
            .expect("quelque chose a dépassé");
        assert_eq!(r.over_n, 125, "{r:?}");
        assert!((r.over - over).abs() < 1.0, "{r:?}");
        assert!(r.peak > 1_000_000.0, "{r:?}");
        assert_eq!(r.keys.len(), 1);
        let line = r.line(&[("Position", 61_000.0, 256.0), ("Skin", 18_000.0, 1.0)]);
        assert!(
            line.starts_with(
                "tunnel : serveurs relais d'iroh, au-delà de 103 Ko/s (limite mesurée : 123 Ko/s)"
            ),
            "{line}"
        );
        assert!(
            line.contains(
                "ces liens envoyaient : Position 61.0 Ko/s (256/s), Skin 18.0 Ko/s (1/s)"
            ),
            "{line}"
        );
        // Rien de trop pendant la période suivante : pas de ligne.
        assert!(!b.note(1_000, None, t0 + Duration::from_secs(30)));
        assert!(b.report(t0 + Duration::from_secs(40)).is_none());
        // Les petits messages coûtent leurs en-têtes.
        assert_eq!(cost(74), 140.0);
        assert_eq!(cost(2300), 2432.0);
    }

    /// (v452) Le vrai compte : le débit de chaque nœud d'après les compteurs de ses chemins
    /// par les serveurs relais d'iroh, 34 octets par paquet en plus ; un chemin neuf ne
    /// compte pas son passé ; une connexion fermée est oubliée ; seuls les nœuds dont le
    /// chemin choisi passe par ces serveurs sont donnés, mais tout compte dans le total ;
    /// chaque nœud d'ici a son compte à lui.
    #[test]
    fn what_really_goes_through_iroh_servers_is_read_from_the_path_counters() {
        use std::cell::RefCell;
        use std::collections::HashMap;
        let t0 = Instant::now();
        let at = |ms: u64| t0 + Duration::from_millis(ms);
        // Par connexion (son numéro) : ses chemins, et si le chemin choisi passe par eux.
        type Paths = (Vec<(u32, u64, u64)>, bool);
        let world: RefCell<HashMap<u8, Paths>> = RefCell::new(HashMap::new());
        let read = |c: &u8| world.borrow().get(c).cloned().map(|(p, on)| Link::new(p, on));
        let set = |c: u8, paths: Vec<(u32, u64, u64)>, on: bool| {
            world.borrow_mut().insert(c, (paths, on));
        };
        let mut s: Sent<u8, u32> = Sent::new();
        let (here, other) = ([8u8; 32], [9u8; 32]);
        let (a, b) = ([1u8; 32], [2u8; 32]);
        let load = |total: f64, nodes: Vec<([u8; 32], f64)>| Load {
            local: here,
            total,
            nodes,
            limit: LIMIT,
            usable: USABLE,
        };
        // Deux connexions du nœud `a` (l'une par ces serveurs, l'autre en direct avec un
        // chemin de secours par eux), une du nœud `b`.
        set(1, vec![(0, 10_000, 100)], true);
        set(2, vec![(0, 500, 5)], false);
        set(3, vec![(0, 0, 0)], true);
        s.watch(here, a, 1, |_| true);
        s.watch(here, a, 2, |_| true);
        s.watch(here, b, 3, |_| true);
        // Premier relevé : rien encore (pas de passé).
        assert_eq!(s.rates(at(0), read), vec![load(0.0, vec![(a, 0.0), (b, 0.0)])]);
        // Une seconde plus tard : 128 paquets de 83 octets pour `a`, 64 pour `b`, et 10
        // petits paquets par le chemin de secours de l'autre connexion de `a`.
        set(1, vec![(0, 10_000 + 128 * 83, 228)], true);
        set(2, vec![(0, 500 + 10 * 40, 15)], false);
        set(3, vec![(0, 64 * 83, 64)], true);
        let (ra, rb) = (128.0 * 117.0, 64.0 * 117.0);
        let total = ra + rb + 10.0 * 74.0;
        assert_eq!(s.rates(at(1000), read), vec![load(total, vec![(a, ra), (b, rb)])]);
        // Relu tout de suite : le même relevé (pas de débit sur un instant).
        assert_eq!(s.rates(at(1100), read)[0].total, total);
        // Le chemin de `b` change (le numéro aussi) : son passé ne compte pas ; puis il
        // compte.
        set(3, vec![(1, 900_000, 9_000)], true);
        assert_eq!(s.rates(at(2000), read)[0].nodes, vec![(a, 0.0), (b, 0.0)]);
        set(3, vec![(1, 900_000 + 830, 9_010)], true);
        assert_eq!(s.rates(at(2500), read)[0].nodes[1], (b, 2.0 * 10.0 * 117.0));
        // La connexion de `b` se ferme : oubliée. Celle de `a` passe en direct : son nœud
        // n'est plus donné.
        world.borrow_mut().remove(&3);
        set(1, vec![], false);
        assert_eq!(s.rates(at(3500), read), vec![load(0.0, vec![])]);
        // Personne n'a lu pendant longtemps : pas de débit au premier relevé.
        set(1, vec![(0, 0, 0)], true);
        s.rates(at(4500), read);
        set(1, vec![(0, 5_000_000, 5_000)], true);
        assert_eq!(s.rates(at(60_000), read)[0].total, 0.0);
        set(1, vec![(0, 5_000_000 + 830, 5_010)], true);
        assert_eq!(s.rates(at(61_000), read)[0].total, 1170.0);
        // Un autre nœud d'ici (il a sa propre connexion au serveur) : son compte à part.
        set(4, vec![(0, 0, 0)], true);
        s.watch(other, b, 4, |c| *c != 2);
        assert_eq!(s.list.len(), 2, "la connexion qui n'est plus là est oubliée");
        s.rates(at(62_000), read);
        set(4, vec![(0, 8_300, 100)], true);
        let loads = s.rates(at(63_000), read);
        assert_eq!(loads.len(), 2);
        assert_eq!(loads[0], load(0.0, vec![(a, 0.0)]));
        assert_eq!(
            loads[1],
            Load {
                local: other,
                total: 11_700.0,
                nodes: vec![(b, 11_700.0)],
                limit: LIMIT,
                usable: USABLE,
            }
        );
    }

    /// (v452, v475, v486) Le calcul du plan : tous à 128 avant qu'un seul passe en dessous ;
    /// au-dessus, la place à parts égales en octets, jusqu'à 256, par paliers de 16, et toute
    /// la place prise ; un lien plus cher monte moins haut, jamais sous 128 ; sous 128 (quand
    /// 128 ne tient pas pour tous), tous à la même cadence, par paliers de 16 ; qui demande
    /// moins garde sa demande ; qui a déjà un palier le garde plutôt qu'un autre ; un jeu
    /// d'avant n'a que 256, 128, 64, 32 et 16.
    #[test]
    fn the_plan_slows_everyone_to_128_before_anyone_to_64() {
        let fresh = |n: u64| -> Vec<(u64, f64, u8, u8, bool)> {
            (1..=n).map(|i| (i, COST_DEFAULT, FULL, FULL, true)).collect()
        };
        let tiers = |plan: &[(u64, u8)]| -> Vec<u8> { plan.iter().map(|g| g.1).collect() };
        let sum_of = |guests: &[(u64, f64, u8, u8, bool)], plan: &[(u64, u8)]| -> f64 {
            guests
                .iter()
                .zip(plan)
                .map(|(g, p)| g.1 * f64::from(p.1) / f64::from(FULL))
                .sum()
        };
        // D'après le coût de départ d'avant la voie iroh (mesuré sur le vrai réseau) : 3
        // invités tiennent à 256 ; 4 : un à 208 et trois à 192 ; 6 : un à 144 et cinq à 128.
        // Toute la place est prise, à moins d'un palier près.
        assert_eq!(tiers(&fit(&fresh(3), USABLE)), vec![16, 16, 16]);
        assert_eq!(tiers(&fit(&fresh(4), USABLE)), vec![13, 12, 12, 12]);
        assert_eq!(tiers(&fit(&fresh(6), USABLE)), vec![9, 8, 8, 8, 8, 8]);
        for n in [4, 6] {
            let s = sum_of(&fresh(n), &fit(&fresh(n), USABLE));
            assert!(s <= USABLE && s > USABLE - COST_DEFAULT / f64::from(FULL), "{n} : {s}");
        }
        // (v486) 9 : 128 ne tient pas pour tous ; tous à 96 ou 80 (avant : 3 à 128 et 6 à 64,
        // les derniers arrivés ralentis), et toujours presque toute la place.
        let nine = fit(&fresh(9), USABLE);
        assert_eq!(tiers(&nine), vec![6, 6, 6, 6, 5, 5, 5, 5, 5]);
        let s = sum_of(&fresh(9), &nine);
        assert!(
            s <= USABLE && s > USABLE - COST_DEFAULT / f64::from(FULL),
            "{s}"
        );
        // (v486) Avec la voie iroh : 9 tiennent à 128 et au-delà, la même cadence pour tous à
        // un palier près, jusqu'à 115 Ko/s.
        let way: Vec<_> = (1..=9u64)
            .map(|i| (i, COST_DEFAULT_WAY, FULL, FULL, true))
            .collect();
        let nine = fit(&way, USABLE);
        let (lo, hi) = (
            nine.iter().map(|g| g.1).min().unwrap(),
            nine.iter().map(|g| g.1).max().unwrap(),
        );
        assert!(lo > HALF && hi - lo <= 1, "{:?}", tiers(&nine));
        let s = sum_of(&way, &nine);
        assert!(
            s <= USABLE && s > USABLE - COST_DEFAULT_WAY / f64::from(FULL),
            "{s}"
        );
        // (v486) Une demande disproportionnée : sur cinq invités, un dont le lien coûte trois
        // fois plus (des mises à jour bien plus grosses). Il garde 128 ; les autres montent
        // au-delà (pas plus haut que sa part en octets), et toute la place est prise.
        let mut heavy = way[..5].to_vec();
        heavy[2].1 = 3.0 * COST_DEFAULT_WAY;
        let plan = fit(&heavy, USABLE);
        assert_eq!(plan[2].1, HALF, "{:?}", tiers(&plan));
        let others = plan.iter().enumerate().filter(|(i, _)| *i != 2);
        assert!(
            others.clone().all(|(_, g)| g.1 > HALF + 4),
            "{:?}",
            tiers(&plan)
        );
        let (lo, hi) = (
            others.clone().map(|g| g.1 .1).min(),
            others.map(|g| g.1 .1).max(),
        );
        assert!(hi.unwrap() - lo.unwrap() <= 1, "{:?}", tiers(&plan));
        let s = sum_of(&heavy, &plan);
        assert!(
            s <= USABLE && s > USABLE - 3.0 * COST_DEFAULT_WAY / f64::from(FULL),
            "{s}"
        );
        // Avec plus de place, il monte aussi ; les autres, à 256 (leur demande), ne lui en
        // prennent plus.
        let plan = fit(&heavy[1..4], 90_000.0);
        assert_eq!((plan[0].1, plan[2].1), (FULL, FULL), "{:?}", tiers(&plan));
        assert!(plan[1].1 > HALF && plan[1].1 < FULL, "{:?}", tiers(&plan));
        // Qui demande moins garde sa demande, et laisse sa place aux autres.
        let mut asked = fresh(9);
        for g in &mut asked[..3] {
            g.2 = 2;
        }
        assert_eq!(tiers(&fit(&asked, USABLE)), vec![2, 2, 2, 8, 7, 7, 7, 7, 7]);
        // Qui a déjà un palier le garde, plutôt qu'un autre : le plan ne tourne pas.
        let just = COST_DEFAULT * 63.0 / f64::from(FULL);
        assert_eq!(tiers(&fit(&fresh(4), just)), vec![16, 16, 16, 15]);
        let mut slowed = fresh(4);
        slowed[1].3 = 8;
        assert_eq!(tiers(&fit(&slowed, just)), vec![16, 15, 16, 16]);
        // Un jeu d'avant (le troisième) : 128 plutôt qu'un palier de 16 ; les autres prennent
        // la place qui reste, par paliers de 16.
        let mut old = fresh(4);
        old[2].4 = false;
        assert_eq!(tiers(&fit(&old, USABLE)), vec![14, 14, 8, 13]);
        // Rien de disponible : au plus lent, sans tourner sans fin.
        assert!(fit(&fresh(9), 0.0).iter().all(|g| g.1 == SLOWEST));
        assert!(fit(&[], 0.0).is_empty());
        // (v486) `raise` ne baisse personne, et prend la place qui reste.
        let from = [16u8, 8, 8, 8];
        let up = raise(&fresh(4), &from, USABLE);
        assert_eq!(tiers(&up), vec![16, 11, 11, 11]);
        let up = raise(&fresh(4), &from, 0.0);
        assert_eq!(tiers(&up), vec![16, 8, 8, 8]);
    }

    /// (v486) Neuf invités de la voie iroh arrivent ensemble : tous à 128 au moins tout de
    /// suite ; puis le plan prend la place jusqu'à `USABLE`, la même cadence pour tous à un
    /// palier près, et y reste sans rebondir quand chaque seconde coûte un peu plus ou un peu
    /// moins (±3 %, comme sur le vrai réseau) ; un invité dont les mises à jour grossissent
    /// (il voit toute la partie) garde 128 et laisse la place aux autres.
    #[test]
    fn the_plan_takes_the_room_up_to_115_without_bouncing() {
        let mut plan = Plan::default();
        let ids = 1..=9u64;
        let arriving: Vec<PlanGuest> = ids
            .clone()
            .map(|id| PlanGuest {
                id,
                rate: 0.0,
                asked: FULL,
                served: FULL,
                fine: true,
                light: true,
            })
            .collect();
        assert!(plan.step(0.0, &arriving, true));
        let tiers = |plan: &Plan| -> Vec<u8> { (1..=9).map(|i| plan.cadence(i)).collect() };
        assert!(
            tiers(&plan).iter().all(|k| *k >= HALF),
            "{:?}",
            tiers(&plan)
        );
        // Chaque lien : 70 octets par mise à jour (57 d'enveloppe, 13 de contenu) et 500 par
        // seconde qui ne dépendent pas de la cadence (le relais) ; `per` : ce que coûte en plus
        // l'invité 5 par mise à jour.
        let mut seed = 7u64;
        let mut noise = move || {
            seed = seed
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            1.0 + ((seed >> 33) as f64 / f64::from(1u32 << 31) - 0.5) * 0.06
        };
        let mut measure = |plan: &Plan, per: f64| {
            let guests: Vec<PlanGuest> = (1..=9u64)
                .map(|id| {
                    let k = plan.cadence(id);
                    let size = 70.0 + if id == 5 { per } else { 0.0 };
                    PlanGuest {
                        id,
                        rate: (16.0 * size * f64::from(k) + 500.0) * noise(),
                        asked: FULL,
                        served: k,
                        fine: true,
                        light: true,
                    }
                })
                .collect();
            (guests.iter().map(|g| g.rate).sum::<f64>(), guests)
        };
        let mut changes = Vec::new();
        let mut totals = Vec::new();
        for n in 1..=120 {
            let (total, guests) = measure(&plan, 0.0);
            assert!(
                total <= USABLE + PLAN_TOLERANCE + 1000.0,
                "mesure {n} : {total}"
            );
            totals.push(total);
            if plan.step(total, &guests, true) {
                changes.push(n);
            }
        }
        let now = tiers(&plan);
        let (lo, hi) = (*now.iter().min().unwrap(), *now.iter().max().unwrap());
        assert!(lo > HALF && hi - lo <= 1, "{now:?}");
        // Les 60 dernières secondes : près de 115, et presque plus de changements.
        let last: Vec<f64> = totals[60..].to_vec();
        let mean = last.iter().sum::<f64>() / last.len() as f64;
        assert!(
            mean > USABLE - 6000.0 && mean <= USABLE,
            "moyenne {mean} ({now:?})"
        );
        let late = changes.iter().filter(|n| **n > 60).count();
        eprintln!(
            "PLAN dernière minute : {:.1} Ko/s en moyenne ({:.1} à {:.1}), cadences {:?}, \
             changements aux mesures {changes:?}",
            mean / 1000.0,
            last.iter().copied().fold(f64::MAX, f64::min) / 1000.0,
            last.iter().copied().fold(0.0, f64::max) / 1000.0,
            now.iter().map(|k| 16 * u32::from(*k)).collect::<Vec<_>>()
        );
        assert!(
            late <= 6,
            "{late} changements dans la dernière minute : {changes:?}"
        );
        // L'invité 5 se met à voir toute la partie : ses mises à jour font 50 octets de plus.
        // Il garde 128 ; les autres, plus haut que lui ; tout tient.
        for n in 1..=40 {
            let (total, guests) = measure(&plan, 50.0);
            assert!(
                n < 3 || total <= USABLE + PLAN_TOLERANCE + 1000.0,
                "mesure {n} : {total}"
            );
            plan.step(total, &guests, true);
        }
        let now = tiers(&plan);
        eprintln!(
            "PLAN un invité aux mises à jour plus grosses (le 5e) : {:?}",
            now.iter().map(|k| 16 * u32::from(*k)).collect::<Vec<_>>()
        );
        assert!(now[4] >= HALF, "{now:?}");
        assert!(
            now.iter().enumerate().all(|(i, k)| i == 4 || *k >= now[4]),
            "{now:?}"
        );
    }

    /// (v475) Les pas où partent les mises à jour : aux cadences d'avant, exactement les mêmes
    /// qu'avant ; entre deux, répartis (un ou deux pas d'écart), un état complet sur deux.
    /// Et les paliers.
    #[test]
    fn updates_go_out_on_evenly_spread_steps() {
        for k in [16u8, 8, 4, 2, 1] {
            let every = u32::from(FULL / k);
            for t in 1..2000u32 {
                assert_eq!(cadence_due(t, k, 1), t % every == 0, "k {k} t {t}");
                assert_eq!(cadence_due(t, k, 2), t % (2 * every) == 0, "k {k} t {t}");
            }
        }
        for k in HALF..=FULL {
            let due: Vec<u32> = (1..=1600).filter(|t| cadence_due(*t, k, 1)).collect();
            assert_eq!(due.len() as u32, 100 * u32::from(k), "k {k}");
            assert!(due.windows(2).all(|w| w[1] - w[0] <= 2), "k {k}");
            let full: Vec<u32> = (1..=1600).filter(|t| cadence_due(*t, k, 2)).collect();
            assert_eq!(full.len() as u32, 50 * u32::from(k), "k {k}");
            assert!(full.iter().all(|t| cadence_due(*t, k, 1)), "k {k}");
        }
        // La mise à jour d'avant, et combien partent entre deux pas.
        for k in [16u8, 15, 12, 9, 8, 4, 2, 1] {
            for per in [1u32, 2] {
                let due: Vec<u32> = (0..3000).filter(|t| cadence_due(*t, k, per)).collect();
                for w in due.windows(2) {
                    assert_eq!(cadence_prev(w[1], k, per), w[0], "k {k} per {per}");
                }
                for (a, b) in [(1u32, 255u32), (37, 1000), (0, 63), (512, 512), (9, 8)] {
                    let n = (a..=b).filter(|t| cadence_due(*t, k, per)).count() as u32;
                    assert_eq!(cadence_count(a, b, k, per), n, "k {k} per {per} [{a}, {b}]");
                }
            }
        }
        // (v486) De 16 en 16 sous 128 aussi, pour qui connaît les paliers de 16.
        assert_eq!(
            [slower(16, true), slower(9, true), slower(8, true), slower(4, true), slower(1, true)],
            [15, 8, 7, 3, 1]
        );
        assert_eq!(
            [slower(16, false), slower(12, false), slower(8, false)],
            [8, 8, 4]
        );
        assert_eq!(
            [
                faster(8, true),
                faster(15, true),
                faster(16, true),
                faster(4, true)
            ],
            [9, 16, 16, 5]
        );
        assert_eq!([faster(8, false), faster(2, false)], [16, 4]);
        assert_eq!(
            [coarse(16), coarse(15), coarse(9), coarse(8), coarse(5), coarse(3), coarse(1), coarse(0)],
            [16, 8, 8, 8, 4, 2, 1, 1]
        );
    }

    /// (v452, v475, v486) Le plan au fil des mesures. Les invités qui arrivent ont leur
    /// cadence tout de suite, sans passer par 256 ; il se relève quand les mesures montrent
    /// que ça tient, (v486) jusqu'à `USABLE`, pas avant trois mesures après une arrivée, d'un
    /// palier de 16 à la fois ; il se resserre tout de suite quand la mesure dépasse, d'un
    /// coup jusqu'à ce qui tient, et vise plus bas que le dépassement, puis ne se relève pas
    /// avant dix mesures ; un invité de plus entre deux mesures prend sa place d'après ce que
    /// coûtent les autres ; un invité parti est oublié.
    #[test]
    fn the_plan_follows_what_is_measured() {
        let mut plan = Plan::default();
        let tiers = |plan: &Plan, n: u64| -> Vec<u8> { (1..=n).map(|i| plan.cadence(i)).collect() };
        // Ce que chaque lien coûte vraiment : 50 octets par mise à jour et `fixed` octets par
        // seconde qui ne dépendent pas de la cadence (avec 1 Ko/s : 13,8 Ko/s à 256, 7,4 à
        // 128, 4,2 à 64).
        let measure = |plan: &Plan, n: u64, fixed: f64, asked: &[(u64, u8)]| {
            let guests: Vec<PlanGuest> = (1..=n)
                .map(|id| {
                    let asked = asked.iter().find(|a| a.0 == id).map_or(FULL, |a| a.1);
                    let served = asked.min(plan.cadence(id));
                    PlanGuest {
                        id,
                        rate: 16.0 * 50.0 * f64::from(served) + fixed,
                        asked,
                        served,
                        fine: true,
                        light: false,
                    }
                })
                .collect();
            (guests.iter().map(|g| g.rate).sum::<f64>(), guests)
        };
        // Neuf invités entrent, pas encore mesurés : leur cadence tout de suite, d'après le
        // coût de départ.
        let arriving: Vec<PlanGuest> = (1..=9)
            .map(|id| PlanGuest {
                id,
                rate: 100.0,
                asked: FULL,
                served: FULL,
                fine: true,
                light: false,
            })
            .collect();
        assert!(plan.step(900.0, &arriving, true));
        assert!(plan.knows(9) && !plan.knows(10));
        let start = vec![6, 6, 6, 6, 5, 5, 5, 5, 5];
        assert_eq!(tiers(&plan, 9), start);
        // Les mesures arrivent : les liens coûtent bien moins que le coût de départ. Rien ne
        // se relève avant trois mesures ; puis d'un palier à la fois (de 16), une mesure sur
        // deux, jusqu'à prendre la place qu'il y a, sans jamais dépasser.
        let mut raised = Vec::new();
        let mut before = tiers(&plan, 9);
        for n in 1..=60 {
            let (total, guests) = measure(&plan, 9, 1000.0, &[]);
            assert!(total <= USABLE, "mesure {n} : {total}");
            if plan.step(total, &guests, true) {
                raised.push(n);
                let now = tiers(&plan, 9);
                for (b, a) in before.iter().zip(&now) {
                    assert!(*a == *b || *a == faster(*b, true), "mesure {n} : {before:?} → {now:?}");
                }
                before = now;
            }
        }
        assert!(raised.first().is_some_and(|n| *n > 3), "{raised:?}");
        assert!(raised.windows(2).all(|w| w[1] - w[0] >= 2), "{raised:?}");
        let settled = tiers(&plan, 9);
        assert!(settled.iter().all(|k| *k > HALF), "{settled:?}");
        let (total, _) = measure(&plan, 9, 1000.0, &[]);
        assert!(
            total > USABLE - 2.0 * 800.0,
            "la place est prise : {total} ({settled:?})"
        );
        // Quelqu'un se met à parler : 6 Ko/s de plus pour chacun, qui ne dépendent pas de la
        // cadence. Le plan se resserre à la mesure suivante, d'un coup, et vise plus bas que le
        // dépassement : la mesure d'après tient.
        let (total, guests) = measure(&plan, 9, 7000.0, &[]);
        assert!(total > LIMIT, "{total}");
        assert!(plan.step(total, &guests, true));
        let (total, guests) = measure(&plan, 9, 7000.0, &[]);
        assert!(total <= USABLE, "après une mesure : {total} ({:?})", tiers(&plan, 9));
        assert!(!plan.step(total, &guests, true), "ça tient : plus rien ne bouge");
        // Il se tait : rien ne se relève avant dix mesures depuis le ralentissement.
        let squeezed = tiers(&plan, 9);
        for n in 1..=9 {
            let (total, guests) = measure(&plan, 9, 1000.0, &[]);
            assert!(!plan.step(total, &guests, true), "mesure {n}");
        }
        assert_eq!(tiers(&plan, 9), squeezed);
        // L'invité 3 demande 64 de lui-même : sa demande suffit, le plan ne lui impose rien.
        let (total, guests) = measure(&plan, 9, 1000.0, &[(3, 4)]);
        plan.step(total, &guests, true);
        assert_eq!(plan.cadence(3), FULL);
        // Un dixième arrive entre deux mesures : sa cadence tout de suite, d'après ce que
        // coûte le plus cher des autres (pas le coût de départ) ; les autres ne bougent pas.
        let (total, mut guests) = measure(&plan, 9, 1000.0, &[(3, 4)]);
        guests.push(PlanGuest {
            id: 10,
            rate: 0.0,
            asked: FULL,
            served: FULL,
            fine: true,
            light: false,
        });
        let before = tiers(&plan, 9);
        assert!(plan.step(total, &guests, false));
        assert!(plan.cadence(10) < FULL, "pas 256 : ça ne tiendrait pas ({})", plan.cadence(10));
        assert_eq!(tiers(&plan, 9), before);
        // Sa première mesure, à cheval sur son arrivée, ne dit pas ce que coûte son lien.
        let before = plan.cost[&10];
        guests[9].rate = 900.0;
        guests[9].served = HALF;
        plan.step(total + 900.0, &guests, true);
        assert_eq!(plan.cost[&10], before);
        // Les invités 1 à 8 partent : oubliés ; plus personne : plus de plan.
        let left: Vec<PlanGuest> = guests.iter().filter(|g| g.id > 8).copied().collect();
        plan.step(20_000.0, &left, true);
        assert!(!plan.knows(1) && plan.cadence(1) == FULL && plan.knows(9));
        assert!(!plan.step(0.0, &[], true));
        assert!(!plan.knows(9) && plan.cadence(9) == FULL && plan.other() == 0.0);
    }
    /// (v497) La limite d'un serveur relais s'apprend vers le bas : deux mesures de suite où
    /// la plupart des liens sont franchement en retard pendant que ça débite, et elle devient
    /// ce qui est passé (jamais moins de 70 % d'un coup) ; ce qu'on peut envoyer est réduit
    /// un moment de plus (la file se vide), et ce retard-là ne compte pas deux fois. Un lien
    /// seul en retard, ou des liens en retard quand rien ne passe (une coupure), ne disent
    /// rien du serveur. Un serveur à nous n'a pas de limite tant qu'il ne retient pas.
    #[test]
    fn the_limit_of_a_relay_is_learned_when_its_links_fall_behind() {
        // (Le retard moyen : 300 ms dès qu'un lien est franchement en retard ; il ne monte
        // pas d'une mesure à l'autre : ce qui part plafonne déjà.)
        let seen = |total: f64, links: usize, late: usize| Seen {
            total,
            links,
            late,
            soft: late,
            wanted: false,
            excess: if late > 0 { 0.3 } else { 0.0 },
            dt: 1.0,
            base: 0.0,
        };
        // La marge : 8 Ko/s pour 123, la même part pour une autre limite, 3 Ko/s au moins.
        assert_eq!(usable_of(LIMIT), USABLE);
        assert!((usable_of(246_000.0) - 230_000.0).abs() < 1.0);
        assert_eq!(usable_of(30_000.0), 27_000.0);
        assert_eq!(usable_of(UNKNOWN), UNKNOWN);
        let mut l = Learner::new(true);
        assert_eq!((l.limit(), l.usable()), (LIMIT, USABLE));
        // Tout va bien ; un seul lien en retard sur neuf ; une coupure (tous en retard, rien
        // ne passe) ; une seule mesure en retard : rien ne change.
        for m in [
            seen(110_000.0, 9, 0),
            seen(110_000.0, 9, 1),
            seen(2_000.0, 9, 9),
            seen(3_000.0, 9, 9),
            seen(100_000.0, 9, 6),
            seen(100_000.0, 9, 0),
        ] {
            assert_eq!(l.step(&m), None, "{m:?}");
            assert_eq!(l.limit(), LIMIT, "{m:?}");
        }
        // Deux mesures de suite, six liens sur neuf en retard : la limite est ce qui est
        // passé (la plus basse des deux).
        assert_eq!(l.step(&seen(96_000.0, 9, 6)), None);
        assert!(l.step(&seen(92_000.0, 9, 7)).is_some());
        assert_eq!(l.limit(), 92_000.0);
        // Ce qu'on peut envoyer : la limite moins sa marge. Le retard qui reste ensuite (la
        // file se vide) ne la baisse pas une seconde fois.
        assert_eq!(l.usable(), usable_of(92_000.0));
        for n in 0..GRACE {
            assert_eq!(l.step(&seen(70_000.0, 9, 9)), None, "mesure {n}");
        }
        // Puis la file se vide : encore en retard, mais de moins en moins. Rien ne baisse.
        for (n, ms) in [250.0, 180.0, 110.0, 40.0f64].into_iter().enumerate() {
            let m = Seen {
                excess: ms / 1000.0,
                ..seen(70_000.0, 9, if ms > 100.0 { 9 } else { 0 })
            };
            assert_eq!(l.step(&m), None, "mesure {n}");
        }
        assert_eq!(l.limit(), 92_000.0);
        assert_eq!(l.usable(), usable_of(92_000.0));
        // Ce qui part ne plafonne pas encore (les tampons avalent le surplus) et le retard
        // monte : ce qui passe est ce qui part moins ce qui s'ajoute à la file. Les chiffres
        // du vrai réseau (12 décembre) : 139,2 puis 134,4 Ko/s partis, le retard de 179 à
        // 277 ms : 122 Ko/s passent (la limite mesurée au labo : 123).
        let mut l = Learner::supposed(150_000.0);
        l.wait = 600;
        let rising = |total: f64, ms: f64| Seen {
            excess: ms / 1000.0,
            ..seen(total, 9, 9)
        };
        // (Un seul lien franchement en retard d'abord, puis tous, deux mesures de suite.)
        let first = Seen {
            late: 1,
            ..rising(133_400.0, 97.0)
        };
        assert_eq!(l.step(&first), None);
        assert_eq!(l.step(&rising(139_200.0, 179.0)), None);
        assert!(l.step(&rising(134_400.0, 277.0)).is_some());
        assert!((l.limit() - 122_400.0).abs() < 500.0, "{}", l.limit());
        // Une limite bien plus basse que crue (40 Ko/s) : retrouvée en trois fois, jamais
        // plus de 30 % d'un coup.
        let mut l = Learner::new(true);
        let mut limits = Vec::new();
        for _ in 0..40 {
            if l.step(&seen(40_000.0, 6, 6)).is_some() {
                limits.push(l.limit());
            }
        }
        assert_eq!(limits.len(), 4, "{limits:?}");
        assert!((limits[0] - 0.7 * LIMIT).abs() < 1.0 && limits[3] == 40_000.0, "{limits:?}");
        assert!(limits.windows(2).all(|w| w[1] >= 0.7 * w[0] - 1.0), "{limits:?}");
        // Jamais vers le haut par là : en retard alors qu'il passe plus que la limite crue.
        let mut l = Learner::known(60_000.0, 60);
        l.step(&seen(90_000.0, 4, 4));
        l.step(&seen(90_000.0, 4, 4));
        assert_eq!(l.limit(), 60_000.0);
        // Un lien seul en retard : sa ligne à lui, sauf si on envoie déjà presque tout ce
        // qu'on croit pouvoir.
        let mut l = Learner::new(true);
        for _ in 0..4 {
            l.step(&seen(30_000.0, 1, 1));
        }
        assert_eq!(l.limit(), LIMIT);
        l.step(&seen(110_000.0, 1, 1));
        l.step(&seen(108_000.0, 1, 1));
        assert_eq!(l.limit(), 108_000.0);
        // Un serveur à nous : aucune limite, jusqu'à ce qu'il retienne ; alors ce qui est
        // passé, d'un coup.
        let mut l = Learner::new(false);
        assert_eq!((l.limit(), l.usable()), (UNKNOWN, UNKNOWN));
        l.step(&seen(400_000.0, 8, 0));
        assert_eq!(l.limit(), UNKNOWN);
        l.step(&seen(310_000.0, 8, 8));
        l.step(&seen(300_000.0, 8, 8));
        assert_eq!(l.limit(), 300_000.0);
    }

    /// (v497) Vers le haut : une sonde, seulement quand un plan prendrait plus et après
    /// l'attente ; ce qu'on peut envoyer monte de 2 % par mesure tant que rien n'est en
    /// retard et que le plan suit ; au premier retard (le seuil bas) elle s'arrête, et la
    /// limite est ce qui est passé sans retard ; la même limite retrouvée : l'attente double.
    /// Une sonde ne baisse jamais la limite. Si plus personne n'en veut, ce qui est passé est
    /// acquis.
    #[test]
    fn a_probe_finds_more_room_gently_and_stops_at_the_first_delay() {
        // Le serveur laisse passer 123 Ko/s ; on le croit à 80. Le plan suit ce qu'on lui
        // donne ; un peu de retard dès que ça dépasse.
        let real = 123_000.0;
        let mut l = Learner::supposed(80_000.0);
        let mut steps = Vec::new();
        let mut total = l.usable();
        let mut news = None;
        for n in 0..200 {
            let over = total > real;
            let before = l.usable();
            let how = l.step(&Seen {
                total,
                links: 6,
                late: 0,
                soft: if over { 5 } else { 0 },
                wanted: true,
                excess: if over { 0.04 } else { 0.0 },
                dt: 1.0,
                base: 0.0,
            });
            if how.is_some() {
                news = Some((n, l.limit()));
                break;
            }
            let now = l.usable();
            if now > before {
                steps.push(now / before);
            }
            total = now;
        }
        let (n, limit) = news.expect("la sonde s'arrête");
        assert!(n < 110, "{n}");
        // (2 % par mesure sous ce qu'on croyait tenir, un demi pour cent au-delà.)
        assert!(steps.iter().all(|r| *r <= 1.021), "{steps:?}");
        assert!(steps.iter().skip(3).all(|r| *r <= 1.0051), "{steps:?}");
        // Ce qui passait deux mesures avant le premier retard (il met ce temps à se voir) :
        // sous la vraie limite, de 6 % au plus.
        assert!(limit <= real && limit > 0.94 * real, "{limit}");
        // Ensuite : la limite moins sa marge (après le temps que la file se vide), et pas de
        // nouvelle sonde avant l'attente.
        let mut probed_at = None;
        for n in 0..(PROBE_WAIT + GRACE_PROBE as u32 + 10) {
            l.step(&Seen {
                total: l.usable(),
                links: 6,
                late: 0,
                soft: 0,
                wanted: true,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
            });
            if l.usable() > usable_of(limit) {
                probed_at = Some(n);
                break;
            }
        }
        assert!(probed_at.is_some_and(|n| n + 1 >= PROBE_WAIT), "{probed_at:?}");
        // La sonde suivante retrouve la même limite : rien à dire, et l'attente double.
        let mut total = l.usable();
        let mut stopped = false;
        for _ in 0..60 {
            let over = total > real;
            let boosted = l.usable() > usable_of(l.limit());
            let how = l.step(&Seen {
                total,
                links: 6,
                late: 0,
                soft: if over { 5 } else { 0 },
                wanted: true,
                excess: if over { 0.04 } else { 0.0 },
                dt: 1.0,
                base: 0.0,
            });
            assert_eq!(how, None);
            if boosted && l.usable() <= usable_of(l.limit()) {
                stopped = true;
                break;
            }
            total = l.usable();
        }
        assert!(stopped);
        assert!(l.limit() >= limit && l.limit() <= (1.0 + PROBE_SAME) * limit, "{} {limit}", l.limit());
        assert_eq!(l.backoff, 2 * PROBE_WAIT);
        // Un retard d'un instant dès le début d'une sonde (rien à voir avec le serveur) : elle
        // s'arrête, la limite ne baisse pas.
        let mut l = Learner::supposed(100_000.0);
        let total = l.usable();
        let calm = Seen {
            total,
            links: 6,
            late: 0,
            soft: 0,
            wanted: true,
            excess: 0.0,
            dt: 1.0,
            base: 0.0,
        };
        l.step(&calm);
        assert!(l.usable() > total, "la sonde est partie");
        assert_eq!(
            l.step(&Seen {
                soft: 5,
                excess: 0.03,
                ..calm
            }),
            None
        );
        assert_eq!(l.limit(), 100_000.0);
        assert_eq!(l.usable(), usable_of(100_000.0));
        // Personne n'en veut : pas de sonde, même après l'attente.
        let mut l = Learner::supposed(80_000.0);
        for _ in 0..20 {
            l.step(&Seen {
                total: l.usable(),
                links: 6,
                late: 0,
                soft: 0,
                wanted: false,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
            });
        }
        assert_eq!(l.usable(), usable_of(80_000.0));
        // Une sonde en cours, puis plus personne n'en veut : ce qui est passé sans retard
        // est acquis.
        let mut l = Learner::supposed(80_000.0);
        let mut total = l.usable();
        for _ in 0..40 {
            l.step(&Seen {
                total,
                links: 6,
                late: 0,
                soft: 0,
                wanted: true,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
            });
            total = l.usable();
        }
        assert!(total > 88_000.0, "{total}");
        let how = l.step(&Seen {
            total,
            links: 6,
            late: 0,
            soft: 0,
            wanted: false,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
        });
        assert!(how.is_some());
        assert!(l.limit() > 88_000.0 && l.usable() == usable_of(l.limit()), "{}", l.limit());
        // Une limite connue (celle des serveurs de l'équipe d'iroh) : pas de sonde avant dix
        // minutes.
        let mut l = Learner::new(true);
        for _ in 0..PROBE_WAIT_KNOWN - 1 {
            l.step(&Seen {
                total: USABLE,
                links: 6,
                late: 0,
                soft: 0,
                wanted: true,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
            });
        }
        assert_eq!(l.usable(), USABLE);
        // Un serveur sans limite connue n'est jamais sondé.
        let mut l = Learner::new(false);
        for _ in 0..PROBE_WAIT_KNOWN + 5 {
            l.step(&Seen {
                total: 500_000.0,
                links: 6,
                late: 0,
                soft: 0,
                wanted: true,
                excess: 0.0,
                dt: 1.0,
                base: 0.0,
            });
        }
        assert_eq!(l.usable(), UNKNOWN);
    }

    /// (v497) De bout en bout, en mémoire : un serveur relais qui laisse passer `real` octets
    /// par seconde (ce qui dépasse attend dans sa file, et tous les liens prennent ce retard),
    /// neuf invités dont le plan règle la cadence avec la limite apprise. Rend, par seconde :
    /// ce que le PC envoie, le retard de la file (secondes), la limite crue.
    fn learn_loop(real: f64, mut l: Learner, secs: usize) -> Vec<(f64, f64, f64)> {
        let mut plan = Plan::default();
        let mut queue = 0.0f64;
        let mut out = Vec::new();
        // Chaque lien : 62 octets et 84 d'enveloppe par mise à jour, 600 octets par seconde
        // qui ne dépendent pas de la cadence (18,7 Ko/s à 128 : la mesure du 5 décembre).
        let cost = |k: u8| 16.0 * 141.0 * f64::from(k) + 600.0;
        for n in 0..secs {
            let guests: Vec<PlanGuest> = (1..=9u64)
                .map(|id| {
                    let served = plan.cadence(id);
                    PlanGuest {
                        id,
                        rate: if n == 0 { 0.0 } else { cost(served) },
                        asked: FULL,
                        served,
                        fine: true,
                        light: false,
                    }
                })
                .collect();
            let offered: f64 = guests.iter().map(|g| g.rate).sum::<f64>() + 2000.0;
            // La file devant le serveur (les tampons de la connexion) : ce qui dépasse s'y
            // ajoute, ce qui manque la vide ; elle tient 0,4 s de ce qu'il laisse passer.
            // Pleine, ce qui part plafonne à ce qu'il laisse passer (le reste attend dans
            // QUIC, hors du compte et hors de l'aller-retour mesuré).
            let room = (0.4 * real - queue).max(0.0);
            let total = offered.min(real + room);
            queue = (queue + total - real).clamp(0.0, 0.4 * real);
            let delay = queue / real;
            let late = |over: f64| if delay >= over.max(0.5 * 0.04) { 9 } else { 0 };
            l.step(&Seen {
                total,
                links: 9,
                late: if delay >= LATE_HARD.max(1.5 * 0.04) { 9 } else { 0 },
                soft: late(LATE_SOFT),
                wanted: plan.wants_more(),
                excess: delay,
                dt: 1.0,
                base: 0.0,
            });
            plan.set_usable(l.usable());
            plan.step(total, &guests, true);
            out.push((total, delay, l.limit()));
        }
        out
    }

    /// (v497) « Peu importe le relais utilisé, le jeu doit s'adapter automatiquement à la
    /// limite du relais et faire le même exercice » : la même boucle avec trois serveurs.
    #[test]
    fn whatever_the_relay_the_plan_settles_under_its_limit() {
        // 1. Les serveurs de l'équipe d'iroh, limite connue : rien ne change (115 au plus,
        //    aucun retard, la limite reste 123).
        let run = learn_loop(LIMIT, Learner::new(true), 120);
        assert!(run.iter().all(|r| r.1 < 0.02 && r.2 == LIMIT), "{:?}", &run[..20]);
        let last = run.last().unwrap();
        assert!(last.0 <= USABLE + PLAN_TOLERANCE && last.0 > USABLE - 6000.0, "{last:?}");
        // 2. Un serveur qui laisse passer moitié moins (60 Ko/s) qu'on ne croit : du retard
        //    quelques secondes, la limite apprise, puis plus de retard, et la place prise
        //    jusqu'à sa marge.
        let run = learn_loop(60_000.0, Learner::new(true), 120);
        let learned = run.iter().position(|r| r.2 < 70_000.0).expect("apprise");
        assert!(learned <= 8, "{learned} : {:?}", &run[..25]);
        let calm = &run[learned + 12..];
        let brief = |run: &[(f64, f64, f64)]| -> Vec<String> {
            run.iter()
                .map(|r| format!("{:.0}k/{:.0}ms/{:.0}k", r.0 / 1000.0, r.1 * 1000.0, r.2 / 1000.0))
                .collect()
        };
        // (Ensuite, seulement les sondes : un peu de retard, jamais 80 ms, quelques secondes
        // sur cent.)
        assert!(calm.iter().all(|r| r.1 < 0.08), "{:?}", brief(&run[..60]));
        assert!(calm.iter().filter(|r| r.1 > 0.02).count() <= 8, "{:?}", brief(calm));
        let last = run.last().unwrap();
        assert!(last.2 <= 61_000.0 && last.2 > 50_000.0, "{last:?}");
        assert!(
            last.0 <= usable_of(60_000.0) + PLAN_TOLERANCE && last.0 > 0.8 * usable_of(60_000.0),
            "{last:?}"
        );
        // 3. Un serveur qui laisse passer plus (200 Ko/s) : la sonde monte tant que quelqu'un
        //    a moins que 256, le retard ne dépasse jamais 80 ms, et la limite est trouvée à
        //    quelques pour cent près.
        let run = learn_loop(200_000.0, Learner::supposed(LIMIT), 240);
        assert!(run.iter().all(|r| r.1 < 0.08), "{:?}", run.iter().map(|r| r.1).fold(0.0, f64::max));
        let last = run.last().unwrap();
        // (Ce qui dépasse de moins de 2,5 % ne fait pas 25 ms de file en une seconde : la
        // limite trouvée peut être de ça au-dessus ; sa marge est de 6,5 %.)
        assert!(last.2 <= 205_000.0 && last.2 > 185_000.0, "{last:?}");
        // (Après chaque sonde, le plan redescend d'un cran une dizaine de secondes : la
        // médiane de la fin dit ce qui est pris.)
        let mut end: Vec<f64> = run[140..].iter().map(|r| r.0).collect();
        end.sort_by(f64::total_cmp);
        let median = end[end.len() / 2];
        assert!(
            median <= usable_of(200_000.0) + PLAN_TOLERANCE && median > 165_000.0,
            "{median} {last:?}"
        );
        // 4. Un serveur à nous, sans limite connue, qui en a une (90 Ko/s) : tout le monde à
        //    256 d'abord (comme avant), puis la limite apprise au premier retard.
        let run = learn_loop(90_000.0, Learner::new(false), 120);
        assert_eq!(run[1].2, UNKNOWN);
        let last = run.last().unwrap();
        assert!(last.2 <= 92_500.0 && last.2 > 75_000.0, "{last:?}");
        assert!(last.0 <= 90_000.0, "{last:?}");
        assert!(run[40..].iter().all(|r| r.1 < 0.08), "{:?}", &run[40..60]);
    }

    /// (v497) Du compte à l'apprentissage : le retard des liens d'un nœud d'ici (l'aller-retour
    /// que QUIC mesure sur le chemin choisi) lui apprend la limite de son serveur relais ;
    /// elle est donnée avec son compte (`Load::limit`, `Load::usable`) ; un autre nœud d'ici
    /// par le même serveur part de ce qui est appris ; c'est gardé pour le lancement suivant
    /// (`learned`, `recall`) ; un serveur de l'équipe d'iroh part de la limite connue.
    #[test]
    fn the_delay_of_its_links_teaches_a_node_the_limit_of_its_relay() {
        use std::cell::RefCell;
        let t0 = Instant::now();
        let at = |s: u64| t0 + Duration::from_secs(s);
        // Par connexion : octets et paquets partis, retard, serveur (son empreinte, de
        // l'équipe d'iroh ou non).
        struct Conn {
            bytes: u64,
            n: u64,
            rtt: f64,
            relay: u64,
            n0: bool,
        }
        let world: RefCell<Vec<Conn>> = RefCell::new(Vec::new());
        let read = |c: &usize| {
            let w = world.borrow();
            let x = w.get(*c)?;
            Some(Link {
                paths: vec![(0u32, x.bytes, x.n)],
                on: true,
                rtt: Some(Duration::from_secs_f64(x.rtt)),
                relay: x.relay,
                n0: x.n0,
            })
        };
        // Une seconde de plus : chaque connexion envoie `rate` octets (tout compris, en 100
        // paquets), avec ce retard.
        let second = |rate: u64, rtt: f64| {
            for x in world.borrow_mut().iter_mut() {
                x.bytes += rate - 34 * 100;
                x.n += 100;
                x.rtt = rtt;
            }
        };
        let (here, there) = ([8u8; 32], [9u8; 32]);
        let mut s: Sent<usize, u32> = Sent::new();
        // Quatre liens du nœud `here` par un serveur à nous (empreinte 7).
        for c in 0..4usize {
            world.borrow_mut().push(Conn {
                bytes: 0,
                n: 0,
                rtt: 0.040,
                relay: 7,
                n0: false,
            });
            s.watch(here, [c as u8 + 1; 32], c, |_| true);
        }
        // Six secondes à 80 Ko/s en tout, 40 ms d'aller-retour : aucune limite connue.
        let mut load = None;
        for sec in 0..6 {
            second(20_000, 0.040);
            load = s.rates(at(sec), read).into_iter().next();
        }
        let l = load.unwrap();
        assert_eq!((l.total, l.limit, l.usable), (80_000.0, UNKNOWN, UNKNOWN));
        assert!(s.learned().is_empty());
        // Un seul lien prend du retard : sa ligne à lui, rien n'est appris.
        world.borrow_mut()[0].rtt = 0.5;
        world.borrow_mut().iter_mut().for_each(|x| {
            x.bytes += 20_000 - 3400;
            x.n += 100;
        });
        assert_eq!(s.rates(at(6), read)[0].limit, UNKNOWN);
        // Les quatre prennent du retard ensemble, deux secondes de suite : le serveur retient.
        // Sa limite : ce qui est passé (76 Ko/s partis à la plus basse des deux mesures,
        // moins ce qui s'est ajouté à sa file : le retard a monté de 70 ms en une seconde).
        second(20_000, 0.350);
        assert_eq!(s.rates(at(7), read)[0].limit, UNKNOWN, "une seule mesure");
        second(19_000, 0.420);
        let l = s.rates(at(8), read).remove(0);
        let learned = 76_000.0 / 1.07;
        assert!((l.limit - learned).abs() < 1.0, "{}", l.limit);
        assert_eq!(l.usable, usable_of(l.limit));
        assert_eq!(s.take_news().len(), 1);
        assert_eq!(s.learned(), vec![(7, l.limit, PROBE_WAIT)]);
        // Un autre nœud d'ici par le même serveur : il part de ce qui est appris.
        world.borrow_mut().push(Conn {
            bytes: 0,
            n: 0,
            rtt: 0.040,
            relay: 7,
            n0: false,
        });
        s.watch(there, [1; 32], 4, |_| true);
        second(15_000, 0.040);
        let loads = s.rates(at(9), read);
        assert_eq!(loads.len(), 2);
        assert_eq!((loads[1].local, loads[1].limit), (there, l.limit));
        // Au lancement suivant : ce qui était gardé est le point de départ ; un serveur de
        // l'équipe d'iroh jamais vu part de la limite connue.
        let kept = s.learned();
        let mut s: Sent<usize, u32> = Sent::new();
        s.recall(&kept);
        world.borrow_mut().clear();
        for (c, (relay, n0)) in [(7u64, false), (12, true)].into_iter().enumerate() {
            world.borrow_mut().push(Conn {
                bytes: 0,
                n: 0,
                rtt: 0.040,
                relay,
                n0,
            });
            s.watch([20 + c as u8; 32], [1; 32], c, |_| true);
        }
        let mut loads = Vec::new();
        for sec in 20..23 {
            second(10_000, 0.040);
            loads = s.rates(at(sec), read);
        }
        assert_eq!(loads[0].limit, l.limit);
        assert_eq!((loads[1].limit, loads[1].usable), (LIMIT, USABLE));
    }

    /// (v497) L'empreinte de l'adresse d'un serveur relais : la même quelle que soit
    /// l'écriture de l'adresse, d'un lancement à l'autre ; jamais l'adresse elle-même.
    #[test]
    fn a_relay_is_remembered_by_the_print_of_its_address() {
        let a = relay_key("https://euc1-1.relay.n0.iroh.link./");
        assert_eq!(a, relay_key("https://EUC1-1.relay.n0.iroh.link."));
        assert_ne!(a, relay_key("https://use1-1.relay.n0.iroh.link./"));
        assert_eq!(relay_key("https://a"), 0x8dc2_b015_d78a_b66d);
    }
}
