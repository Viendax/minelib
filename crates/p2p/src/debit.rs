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
}

/// (v452) Ce qu'un nœud de ce programme envoie par les serveurs relais d'iroh : le total
/// (octets par seconde, tout compris), et la part de chaque nœud distant dont le lien passe
/// par eux.
#[derive(Clone, Debug, PartialEq)]
pub struct Load {
    pub local: [u8; 32],
    pub total: f64,
    pub nodes: Vec<([u8; 32], f64)>,
}

const SENT_EVERY: Duration = Duration::from_millis(500);
/// Deux relevés plus espacés que ça : le premier ne donne pas de débit (personne ne lisait).
const SENT_GAP: Duration = Duration::from_secs(5);

impl<C, K: PartialEq + Copy> Sent<C, K> {
    pub(crate) const fn new() -> Self {
        Self {
            at: None,
            list: Vec::new(),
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
    pub(crate) fn rates(
        &mut self,
        now: Instant,
        read: impl Fn(&C) -> Option<(Vec<(K, u64, u64)>, bool)>,
    ) -> Vec<Load> {
        let since = self.at.map(|t| now.saturating_duration_since(t));
        if since.is_none_or(|d| d >= SENT_EVERY) {
            self.at = Some(now);
            self.list.retain_mut(|w| {
                let Some((paths, on)) = read(&w.conn) else {
                    return false;
                };
                let sum = w.counted.step(paths);
                w.on = on;
                w.rate = match since {
                    Some(d) if d < SENT_GAP => sum / d.as_secs_f64(),
                    _ => 0.0,
                };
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
        loads
    }
}

/// (v452) Le plan de l'hôte d'une partie pour ses invités joints par les serveurs relais
/// d'iroh : la cadence de chacun (une mise à jour tous les tant de pas : 1 → 256 par seconde,
/// 2 → 128, 4 → 64, 8 → 32, 16 → 16) pour que tout ce que ce PC envoie par ces serveurs
/// tienne dans `USABLE`. Décision de Viendax du 5 décembre : « juste la vraie limite d'iroh
/// dans le jeu, simple pour les joueurs ».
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
#[derive(Default)]
pub struct Plan {
    /// Par invité : ce que coûterait son lien à 256 mises à jour par seconde (octets par
    /// seconde, tout compris), d'après ce qu'il coûte à sa cadence du moment.
    cost: HashMap<u64, f64>,
    /// La cadence plancher de ceux que le plan ralentit.
    every: HashMap<u64, u8>,
    /// Ce que ce PC envoie d'autre par ces serveurs (monte tout de suite, redescend lissé).
    other: f64,
    /// Mesures à attendre avant de relever une cadence.
    hold: u8,
    /// Ceux dont la cadence a changé entre deux mesures : leur prochaine mesure, à cheval
    /// sur deux cadences, ne dit pas ce que coûte leur lien.
    skip: Vec<u64>,
}

/// (v452) Un invité joint par les serveurs relais d'iroh, à une mesure.
#[derive(Clone, Copy, Debug)]
pub struct PlanGuest {
    pub id: u64,
    /// Ce que son lien a coûté à ce PC pendant la seconde mesurée (octets par seconde).
    pub rate: f64,
    /// La cadence qu'il demande lui-même, et celle qu'il a eue pendant cette seconde.
    pub asked: u8,
    pub served: u8,
}

/// La cadence la plus lente.
pub const SLOWEST: u8 = 16;
/// Pour relever une cadence, il faut tenir dans cette part de ce qui est disponible (pas
/// d'aller-retour au bord de la limite), et attendre `PLAN_HOLD` mesures (une par seconde)
/// après un ralentissement ou une arrivée, `PLAN_HOLD_UP` après avoir relevé (si c'était
/// trop, la mesure suivante le dit et on ralentit tout de suite).
const PLAN_RAISE: f64 = 0.9;
const PLAN_HOLD: u8 = 10;
const PLAN_HOLD_UP: u8 = 3;
/// Quand la mesure dépasse ce qu'on peut envoyer, le plan vise plus bas que le dépassement,
/// de cette part en plus : ralentir un lien ne rend que ce qui dépend de sa cadence, pas ce
/// qui lui part d'autre (la voix). Mesuré sur le vrai réseau : sans ça, quand quelqu'un se
/// met à parler à neuf invités, le plan mettait plus de six secondes à s'y faire.
const PLAN_OVERSHOOT: f64 = 0.67;
/// Ce que coûte un lien à 256 mises à jour par seconde tant que rien n'est mesuré (deux fois
/// les 18,7 Ko/s mesurés à 128).
pub const COST_DEFAULT: f64 = 37_400.0;

/// (v452) La cadence de chaque invité pour que le total tienne dans `avail` (octets par
/// seconde). `guests` : son numéro, ce que coûte son lien à 256 mises à jour par seconde, la
/// cadence qu'il demande et celle qu'il a. Tant que ça ne tient pas, le plus rapide ralentit
/// d'un palier : tous passent à 128 avant qu'un seul passe à 64. Entre deux aussi rapides :
/// d'abord celui qui est déjà plus lent que ça (rien ne change pour lui), puis le dernier
/// arrivé (le choix ne change pas d'une mesure à l'autre).
pub fn fit(guests: &[(u64, f64, u8, u8)], avail: f64) -> Vec<(u64, u8)> {
    let mut plan: Vec<(u64, f64, u8, u8)> =
        guests.iter().map(|g| (g.0, g.1, g.2.max(1), g.3)).collect();
    loop {
        let sum: f64 = plan.iter().map(|g| g.1 / f64::from(g.2)).sum();
        if sum <= avail {
            break;
        }
        let next = plan.iter_mut().filter(|g| g.2 < SLOWEST).min_by(|a, b| {
            a.2.cmp(&b.2)
                .then((b.3 > b.2).cmp(&(a.3 > a.2)))
                .then(b.0.cmp(&a.0))
        });
        match next {
            Some(g) => g.2 *= 2,
            None => break,
        }
    }
    plan.into_iter().map(|g| (g.0, g.2)).collect()
}

impl Plan {
    /// La cadence plancher de cet invité (1 : le plan ne le ralentit pas).
    pub fn every(&self, id: u64) -> u8 {
        self.every.get(&id).copied().unwrap_or(1)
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
        *self = Self::default();
    }

    /// Une mesure (`measured` ; `total` : tout ce que ce PC envoie par ces serveurs ;
    /// `guests` : ceux de la partie qui y passent, et ce que leur lien a coûté), ou, entre deux
    /// mesures, un invité de plus (les mêmes chiffres qu'à la dernière mesure). Un nouveau
    /// venu a sa cadence tout de suite, d'après ce que coûtent les autres. Pour les autres,
    /// un palier à la fois : ralentir se fait tout de suite ; relever attend une mesure qui
    /// tienne avec de la marge, et `PLAN_HOLD` mesures sans ralentissement. Vrai si une
    /// cadence a changé.
    pub fn step(&mut self, total: f64, guests: &[PlanGuest], measured: bool) -> bool {
        let here = |id: &u64| guests.iter().any(|g| g.id == *id);
        self.cost.retain(|id, _| here(id));
        self.every.retain(|id, _| here(id));
        if guests.is_empty() {
            self.clear();
            return false;
        }
        // Ce que coûterait chaque lien à 256, d'après ce qu'il a coûté à sa cadence pendant
        // la seconde mesurée : plus que prévu, c'est pris tout de suite ; moins, lissé. Un
        // nouveau venu : ce que coûte le plus cher des autres, ou le coût de départ.
        let prior = self
            .cost
            .values()
            .copied()
            .reduce(f64::max)
            .unwrap_or(COST_DEFAULT);
        let mut new = Vec::new();
        for g in guests {
            match self.cost.get_mut(&g.id) {
                Some(cost) if measured && g.rate > 500.0 && !self.skip.contains(&g.id) => {
                    let x = g.rate * f64::from(g.served.max(1));
                    *cost = x.max(0.5 * *cost + 0.5 * x);
                }
                Some(_) => {}
                None => {
                    self.cost.insert(g.id, prior);
                    new.push(g.id);
                }
            }
        }
        // Ce qui reste pour eux : ce qu'on peut envoyer, moins ce que ce PC envoie d'autre
        // par ces serveurs (les messages des invités sur la voie rapide, des cartes…).
        let mut avail = USABLE - self.other;
        if measured {
            self.skip.clear();
            let ours: f64 = guests.iter().map(|g| g.rate).sum();
            let other = (total - ours).max(0.0);
            self.other = other.max(0.5 * self.other + 0.5 * other);
            avail = USABLE - self.other - PLAN_OVERSHOOT * (total - USABLE).max(0.0);
        }
        let avail = avail.max(0.0);
        // (Un nouveau venu compte comme le plus lent : il ralentit avant ceux qui sont là.)
        let mut costs: Vec<(u64, f64, u8, u8)> = guests
            .iter()
            .map(|g| {
                let asked = g.asked.max(1);
                let has = if new.contains(&g.id) {
                    SLOWEST
                } else {
                    asked.max(self.every(g.id))
                };
                (g.id, self.cost[&g.id], asked, has)
            })
            .collect();
        costs.sort_by_key(|c| c.0);
        let tight = fit(&costs, avail);
        let loose = fit(&costs, avail * PLAN_RAISE);
        let (mut slowed, mut raised) = (false, false);
        for ((c, (_, must)), (_, may)) in costs.iter().zip(&tight).zip(&loose) {
            let (id, asked, now) = (c.0, c.2, c.3);
            let next = if new.contains(&id) {
                *must
            } else if now < *must {
                slowed = true;
                now * 2
            } else if measured && now > *may && self.hold == 0 {
                raised = true;
                now / 2
            } else {
                now
            };
            if !measured && (next != now || new.contains(&id)) {
                self.skip.push(id);
            }
            if next > asked {
                self.every.insert(id, next);
            } else {
                self.every.remove(&id);
            }
        }
        if slowed || !new.is_empty() {
            self.hold = PLAN_HOLD;
        } else if raised {
            self.hold = PLAN_HOLD_UP;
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
        let read = |c: &u8| world.borrow().get(c).cloned();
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
                nodes: vec![(b, 11_700.0)]
            }
        );
    }

    /// (v452) Le calcul du plan : tous à 128 avant qu'un seul passe à 64 ; qui demande moins
    /// garde sa demande ; qui est déjà ralenti le reste plutôt qu'un autre.
    #[test]
    fn the_plan_slows_everyone_to_128_before_anyone_to_64() {
        let fresh = |n: u64| -> Vec<(u64, f64, u8, u8)> {
            (1..=n).map(|i| (i, COST_DEFAULT, 1, 1)).collect()
        };
        let tiers = |plan: &[(u64, u8)]| -> Vec<u8> { plan.iter().map(|g| g.1).collect() };
        // D'après le coût de départ (mesuré sur le vrai réseau) : 3 invités tiennent à 256,
        // 6 à 128 ; 4 : deux à 256 et deux à 128 ; 9 : 3 à 128 et 6 à 64 (les derniers
        // arrivés ralentissent).
        assert_eq!(tiers(&fit(&fresh(3), USABLE)), vec![1, 1, 1]);
        assert_eq!(tiers(&fit(&fresh(4), USABLE)), vec![1, 1, 2, 2]);
        assert_eq!(tiers(&fit(&fresh(6), USABLE)), vec![2; 6]);
        let nine = fit(&fresh(9), USABLE);
        assert_eq!(tiers(&nine), vec![2, 2, 2, 4, 4, 4, 4, 4, 4]);
        let sum: f64 = nine.iter().map(|g| COST_DEFAULT / f64::from(g.1)).sum();
        assert!(sum <= USABLE && sum > USABLE * 0.9, "{sum}");
        // Qui demande moins garde sa demande, et laisse sa place aux autres.
        let mut asked = fresh(9);
        for g in &mut asked[..3] {
            g.2 = 8;
        }
        assert_eq!(tiers(&fit(&asked, USABLE)), vec![8, 8, 8, 2, 2, 2, 2, 4, 4]);
        // Qui est déjà ralenti le reste, plutôt qu'un autre : le plan ne tourne pas.
        let mut slowed = fresh(4);
        slowed[1].3 = 2;
        assert_eq!(tiers(&fit(&slowed, USABLE)), vec![1, 2, 1, 2]);
        // Rien de disponible : au plus lent, sans tourner sans fin.
        assert!(fit(&fresh(9), 0.0).iter().all(|g| g.1 == SLOWEST));
        assert!(fit(&[], 0.0).is_empty());
    }

    /// (v452) Le plan au fil des mesures. Les invités qui arrivent ont leur cadence tout de
    /// suite, sans passer par 256 ; il se relève quand les mesures montrent que ça tient avec
    /// de la marge, pas avant dix mesures, d'un palier ; il se resserre tout de suite quand
    /// la mesure dépasse, et vise plus bas que le dépassement ; un invité de plus entre deux
    /// mesures prend sa place d'après ce que coûtent les autres ; un invité parti est oublié.
    #[test]
    fn the_plan_follows_what_is_measured() {
        let mut plan = Plan::default();
        let tiers = |plan: &Plan, n: u64| -> Vec<u8> { (1..=n).map(|i| plan.every(i)).collect() };
        // Ce que chaque lien coûte vraiment : 50 octets par mise à jour et `fixed` octets par
        // seconde qui ne dépendent pas de la cadence (avec 1 Ko/s : 13,8 Ko/s à 256, 7,4 à
        // 128, 4,2 à 64).
        let measure = |plan: &Plan, n: u64, fixed: f64, asked: &[(u64, u8)]| {
            let guests: Vec<PlanGuest> = (1..=n)
                .map(|id| {
                    let asked = asked.iter().find(|a| a.0 == id).map_or(1, |a| a.1);
                    let served = asked.max(plan.every(id));
                    PlanGuest {
                        id,
                        rate: 256.0 * 50.0 / f64::from(served) + fixed,
                        asked,
                        served,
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
                asked: 1,
                served: 1,
            })
            .collect();
        assert!(plan.step(900.0, &arriving, true));
        assert!(plan.knows(9) && !plan.knows(10));
        assert_eq!(tiers(&plan, 9), vec![2, 2, 2, 4, 4, 4, 4, 4, 4]);
        // Les mesures arrivent : les liens coûtent bien moins que le coût de départ (trois à
        // 256 et six à 128 tiendraient avec de la marge : 86 Ko/s). Rien ne se relève avant
        // dix mesures, puis d'un palier pour chacun.
        let mut raised = None;
        for n in 1..=16 {
            let (total, guests) = measure(&plan, 9, 1000.0, &[]);
            if plan.step(total, &guests, true) {
                raised = Some(n);
                break;
            }
            assert_eq!(tiers(&plan, 9), vec![2, 2, 2, 4, 4, 4, 4, 4, 4], "mesure {n}");
        }
        assert!(raised.is_some_and(|n| n > 10), "{raised:?}");
        assert_eq!(tiers(&plan, 9), vec![1, 1, 1, 2, 2, 2, 2, 2, 2]);
        // Quelqu'un se met à parler : 6 Ko/s de plus pour chacun, qui ne dépendent pas de la
        // cadence (140 Ko/s en tout). Le plan se resserre à la mesure suivante, d'un palier,
        // et vise plus bas que le dépassement : en deux mesures, ça tient.
        let (total, guests) = measure(&plan, 9, 7000.0, &[]);
        assert!(total > LIMIT, "{total}");
        assert!(plan.step(total, &guests, true));
        assert_eq!(tiers(&plan, 9), vec![2, 2, 2, 2, 2, 2, 2, 4, 4]);
        let (total, guests) = measure(&plan, 9, 7000.0, &[]);
        assert!(total > USABLE * 0.9 && total <= USABLE, "après une mesure : {total}");
        assert!(!plan.step(total, &guests, true), "ça tient : plus rien ne bouge");
        // Il se tait : rien ne se relève avant dix mesures depuis le ralentissement (une de
        // faite) ; puis un palier pour ceux qui peuvent, un autre quatre mesures après (si
        // c'était trop, la mesure le dirait et on ralentirait tout de suite), et plus rien :
        // le reste ne tiendrait pas avec de la marge.
        let mut steps = Vec::new();
        for n in 1..=24 {
            let (total, guests) = measure(&plan, 9, 1000.0, &[]);
            if plan.step(total, &guests, true) {
                steps.push(n);
            }
            assert!(total <= USABLE, "mesure {n} : {total}");
        }
        assert_eq!(steps, vec![10, 14], "{:?}", tiers(&plan, 9));
        assert_eq!(tiers(&plan, 9), vec![1, 1, 1, 1, 1, 2, 2, 2, 2]);
        // L'invité 3 demande 64 de lui-même : sa demande suffit, le plan ne lui impose rien.
        let (total, guests) = measure(&plan, 9, 1000.0, &[(3, 4)]);
        plan.step(total, &guests, true);
        assert_eq!(plan.every(3), 1);
        // Un dixième arrive entre deux mesures : sa cadence tout de suite, d'après ce que
        // coûte le plus cher des autres (pas le coût de départ) ; les autres ne bougent pas.
        let (total, mut guests) = measure(&plan, 9, 1000.0, &[(3, 4)]);
        guests.push(PlanGuest {
            id: 10,
            rate: 0.0,
            asked: 1,
            served: 1,
        });
        let before = tiers(&plan, 9);
        assert!(plan.step(total, &guests, false));
        assert_eq!(plan.every(10), 2, "pas 256 : ça ne tiendrait pas");
        assert_eq!(tiers(&plan, 9), before);
        // Sa première mesure, à cheval sur son arrivée, ne dit pas ce que coûte son lien.
        let before = plan.cost[&10];
        guests[9].rate = 900.0;
        guests[9].served = 2;
        plan.step(total + 900.0, &guests, true);
        assert_eq!(plan.cost[&10], before);
        // Les invités 1 à 8 partent : oubliés ; plus personne : plus de plan.
        let left: Vec<PlanGuest> = guests.iter().filter(|g| g.id > 8).copied().collect();
        plan.step(20_000.0, &left, true);
        assert!(!plan.knows(1) && plan.every(1) == 1 && plan.knows(9));
        assert!(!plan.step(0.0, &[], true));
        assert!(!plan.knows(9) && plan.every(9) == 1 && plan.other() == 0.0);
    }
}
