//! (v486) Le rythme des paquets de positions et de blocs vers les joueurs d'un monde joints
//! par les serveurs relais de l'équipe d'iroh.
//!
//! Ces serveurs limitent ce que chaque nœud leur envoie (`minelib_p2p::IROH_LIMIT`, 123 Ko/s,
//! enveloppes comprises) : tout ce que ce relais envoie à ses joueurs joints par eux passe par
//! la même connexion. Avant, rien ne le tenait : un joueur dont le lien vers le relais passe
//! par eux bridait lui-même ses positions à 60 par seconde (`pos_every` dans
//! crates/app/src/buildnet.rs), et un joueur au lien direct envoyait les siennes à 256, que ce
//! relais remettait à chacun de ses voisins, paquet par paquet (`transport::FAST_LINGER`).
//! Une dizaine de joueurs au même endroit par ces serveurs suffisait à dépasser leur limite.
//!
//! Maintenant ce relais règle, chaque seconde, l'attente la plus courte entre deux paquets
//! (`transport::Grouper::set_floor`) vers chaque joueur d'un monde joint par eux, avec le plan
//! de l'hôte des parties FPS (`minelib_p2p::IrohPlan`) : « utilise bien jusqu'au 115 quand
//! dispo […], tous les joueurs, s'ils demandent tous autant, le réseau leur donnera autant ;
//! 128 minimum pour tout le monde, et peut monter à 256 » (Viendax, 8 décembre 2026). Le
//! paquet emporte la dernière position de chacun de ses voisins : à 128 paquets par seconde,
//! il voit chacun d'eux 128 fois par seconde. Les joueurs des parties FPS n'en sont pas
//! (l'hôte de la partie a son plan), ni ceux qui viennent par un autre chemin.
//!
//! (v497) « Peu importe le relais utilisé, le jeu doit s'adapter automatiquement à la limite
//! du relais et faire le même exercice » (Viendax, 12 décembre 2026) : le plan partage ce que
//! le serveur relais de ce PC laisse passer, appris en jouant (`minelib_p2p::IrohLoad::usable`),
//! plus une limite écrite dans le jeu ; un serveur relais à nous compte comme les autres. Et
//! une foule : quand 16 paquets par seconde à chacun ne tiennent pas (le plan ne descendait
//! pas plus bas : au-delà d'une centaine de joueurs par ces serveurs, leur limite était
//! dépassée et tout le monde prenait du retard), tous sont espacés du même facteur, réglé
//! chaque seconde sur ce qui part vraiment (`Rythme::stretch`).

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use minelib_p2p::{IrohGuest, IrohLoad, IrohPlan, CADENCE_FULL, CADENCE_SLOWEST};

use crate::State;

/// Une mesure par seconde, comme le plan de l'hôte des parties FPS ; un nouveau venu est
/// regardé plus souvent (il entre dans le plan dès que son chemin est connu).
const MEASURE_EVERY: Duration = Duration::from_secs(1);
const ARRIVAL_EVERY: Duration = Duration::from_millis(250);

#[derive(Default)]
pub(crate) struct Rythme {
    plan: IrohPlan,
    measured: Option<Instant>,
    looked: Option<Instant>,
    /// Le numéro de chaque nœud dans le plan (un joueur, quel que soit le nombre de ses
    /// connexions à ce relais).
    ids: HashMap<[u8; 32], u64>,
    next: u64,
    /// Les cadences dites au journal la dernière fois (des plus rapides aux plus lentes), et
    /// ce que ce relais envoyait par ces serveurs à la dernière mesure.
    said: Vec<u8>,
    total: f64,
    /// (v497) Foule : par combien l'attente de ceux qui sont à la cadence la plus lente (16
    /// paquets par seconde) est multipliée pour que tout tienne (0 ou 1 : pas étirée) ; celui
    /// dit au journal la dernière fois ; la limite du serveur relais à la dernière mesure, et
    /// le nœud d'ici qui sert ces joueurs.
    stretch: f64,
    said_stretch: f64,
    limit: f64,
    local: Option<[u8; 32]>,
    /// (v497) Ce qui est appris des serveurs relais, tel que gardé dans le fichier la
    /// dernière fois (`keep`), et quand on y a regardé.
    kept: Vec<(u64, f64, u32)>,
    kept_at: Option<Instant>,
    /// (Essais) Le même plancher pour tous les joueurs d'un monde, sans plan
    /// (`Handle::force_pace`).
    pub(crate) forced: Option<u32>,
    /// (v528) Les nœuds distants joints par un serveur relais à la dernière lecture, avec ce que
    /// laisse passer le serveur du nœud d'ici qui les joint (octets par seconde) : pour le débit
    /// de la copie d'un relais de secours (`crate::drain_replicas`).
    relayed: Vec<([u8; 32], f64)>,
}

/// Le plancher d'attente d'une cadence `k` (`16 k` paquets par seconde), en microsecondes.
pub(crate) fn pace_of(k: u8) -> u32 {
    1_000_000 / (16 * u32::from(k.clamp(1, CADENCE_FULL)))
}

/// (v497) Une foule n'est jamais espacée de plus que ça (un paquet toutes les 4 secondes).
const STRETCH_MAX: f64 = 64.0;

/// (v497) Ce qui est appris de chaque serveur relais (`minelib_p2p::iroh_learned`), gardé d'un
/// lancement à l'autre dans le dossier du relais : une ligne par serveur, l'empreinte de son
/// adresse (jamais l'adresse), sa limite en octets par seconde, l'attente entre deux sondes
/// en secondes. Relu au lancement (`recall`), récrit quand ça change (`keep`, toutes les
/// 30 secondes au plus).
const LEARNED_FILE: &str = "serveurs_relais.txt";
const LEARNED_EVERY: Duration = Duration::from_secs(30);

/// (v497) Les lignes du fichier.
pub(crate) fn learned_lines(known: &[(u64, f64, u32)]) -> String {
    let mut out = String::from(
        "# Ce que chaque serveur relais laisse passer à ce PC, appris en jouant (empreinte de \
         son adresse, octets par seconde, secondes entre deux sondes). Récrit par le jeu.\n",
    );
    for (key, limit, wait) in known {
        out.push_str(&format!("{key:016x} {limit:.0} {wait}\n"));
    }
    out
}

/// (v497) Ce que disent ces lignes (une ligne illisible est ignorée).
pub(crate) fn learned_of(text: &str) -> Vec<(u64, f64, u32)> {
    text.lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let key = u64::from_str_radix(w.next()?, 16).ok()?;
            let limit: f64 = w.next()?.parse().ok()?;
            let wait: u32 = w.next()?.parse().ok()?;
            (limit.is_finite() && limit > 0.0).then_some((key, limit, wait))
        })
        .collect()
}

/// (v497) Au lancement du relais : ce qui était appris au lancement d'avant.
pub(crate) fn recall(dir: &std::path::Path) {
    if let Ok(text) = std::fs::read_to_string(dir.join(LEARNED_FILE)) {
        let known = learned_of(&text);
        if !known.is_empty() {
            minelib_p2p::iroh_recall(&known);
        }
    }
}

/// (v497) Ce qui est appris a-t-il assez changé pour être récrit (un serveur de plus, une
/// limite à plus de 2 % de celle gardée) ?
fn learned_moved(saved: &[(u64, f64, u32)], now: &[(u64, f64, u32)]) -> bool {
    now.iter().any(|(k, limit, wait)| {
        match saved.iter().find(|s| s.0 == *k) {
            Some((_, l, w)) => (limit - l).abs() > 0.02 * l || wait != w,
            None => true,
        }
    })
}

/// (v497) Toutes les 30 secondes au plus : ce qui est appris est récrit s'il a changé (ce
/// que le fichier disait d'autres serveurs est gardé).
fn keep(st: &mut State, now: Instant) {
    if st
        .rythme
        .kept_at
        .is_some_and(|t| now.duration_since(t) < LEARNED_EVERY)
    {
        return;
    }
    st.rythme.kept_at = Some(now);
    let learned = minelib_p2p::iroh_learned();
    if learned.is_empty() || !learned_moved(&st.rythme.kept, &learned) {
        return;
    }
    let path = st.cfg.dir.join(LEARNED_FILE);
    let mut all = learned.clone();
    if let Ok(text) = std::fs::read_to_string(&path) {
        for old in learned_of(&text) {
            if !all.iter().any(|a| a.0 == old.0) {
                all.push(old);
            }
        }
    }
    all.truncate(64);
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, learned_lines(&all)).is_ok() && std::fs::rename(&tmp, &path).is_ok() {
        st.rythme.kept = learned;
    }
}

impl Rythme {
    /// (v528) Ce que laisse passer le serveur relais par où passe le lien vers `node` (octets
    /// par seconde), s'il passe par un serveur relais (à la dernière lecture).
    pub(crate) fn relayed_usable(&self, node: &[u8; 32]) -> Option<f64> {
        self.relayed
            .iter()
            .find(|(n, _)| n == node)
            .map(|(_, u)| *u)
    }

    /// Une mesure (`measured`) ou un regard sur les arrivées. `loads` : le compte de chaque
    /// nœud de ce programme (`minelib_p2p::iroh_load`) ; `build` : les connexions des joueurs
    /// d'un monde, et leur nœud. Rend le plancher de chacune (microsecondes, 0 : aucun), et
    /// vrai si une cadence a changé.
    pub(crate) fn step(
        &mut self,
        loads: &[IrohLoad],
        build: &[(u64, [u8; 32])],
        measured: bool,
    ) -> (Vec<(u64, u32)>, bool) {
        let had = !self.ids.is_empty();
        // Le nœud de ce relais : celui dont les nœuds distants sont le plus de ses joueurs.
        let on = |l: &IrohLoad, n: &[u8; 32]| l.nodes.iter().any(|(x, _)| x == n);
        let load = loads
            .iter()
            .map(|l| (build.iter().filter(|(_, n)| on(l, n)).count(), l))
            .filter(|(n, _)| *n > 0)
            .max_by_key(|(n, _)| *n)
            .map(|(_, l)| l);
        let mut guests: Vec<IrohGuest> = Vec::new();
        let mut total = 0.0;
        // (v497) Ce que leurs liens ont vraiment coûté ; pour le plan, un lien étiré compte
        // pour ce qu'il coûterait à 16 paquets par seconde (le plan ne connaît pas plus lent).
        let stretch = self.stretch.max(1.0);
        let mut real = 0.0;
        if let Some(l) = load {
            total = l.total;
            self.plan.set_usable(l.usable);
            self.limit = l.limit;
            self.local = Some(l.local);
            for (_, node) in build {
                let Some(rate) = l.nodes.iter().find(|(x, _)| x == node).map(|(_, r)| *r) else {
                    continue;
                };
                let next = &mut self.next;
                let id = *self.ids.entry(*node).or_insert_with(|| {
                    *next += 1;
                    *next
                });
                if guests.iter().any(|g| g.id == id) {
                    continue;
                }
                let served = self.plan.cadence(id);
                real += rate;
                guests.push(IrohGuest {
                    id,
                    rate: if served == CADENCE_SLOWEST { rate * stretch } else { rate },
                    asked: CADENCE_FULL,
                    served,
                    fine: true,
                    light: true,
                });
            }
        }
        let ids: Vec<u64> = guests.iter().map(|g| g.id).collect();
        self.ids.retain(|_, id| ids.contains(id));
        let arrived = guests.iter().any(|g| !self.plan.knows(g.id));
        if measured {
            self.total = total;
        }
        let mut changed = if guests.is_empty() {
            self.plan.clear();
            self.stretch = 0.0;
            self.local = None;
            had
        } else if measured || arrived {
            let counted: f64 = guests.iter().map(|g| g.rate).sum();
            self.plan.step(total - real + counted, &guests, measured)
        } else {
            false
        };
        // (v497) Foule : tous à 16 paquets par seconde et ça ne tient pas : tous espacés du
        // même facteur, réglé sur ce qui est vraiment parti ; dès que le plan relève
        // quelqu'un, il n'y a plus à étirer (son compte tient déjà).
        if measured && !guests.is_empty() {
            let slowest = guests
                .iter()
                .all(|g| self.plan.cadence(g.id) == CADENCE_SLOWEST);
            let avail = (self.plan.usable() - self.plan.other()).max(1000.0);
            let was = self.stretch.max(1.0);
            self.stretch = if !slowest || real <= 0.0 {
                0.0
            } else if real > avail {
                (was * real / avail).min(STRETCH_MAX)
            } else if was > 1.0 && real < 0.9 * avail {
                // (Il y a de la place : moins espacés, d'un cinquième au plus par mesure.)
                (was * (real / (0.95 * avail)).max(0.8)).max(1.0)
            } else {
                was
            };
            let now = self.stretch.max(1.0);
            if (now - self.said_stretch.max(1.0)).abs() > 0.1 * self.said_stretch.max(1.0) {
                changed = true;
            }
        }
        // (v497) Quelqu'un a moins que 256 faute de place : la limite du serveur relais peut
        // être sondée plus haut.
        if measured && (self.plan.wants_more() || self.stretch > 1.0) {
            if let Some(local) = self.local {
                minelib_p2p::iroh_want(local);
            }
        }
        let stretch = self.stretch.max(1.0);
        let paces = build
            .iter()
            .map(|(conn, node)| {
                let pace = match self.ids.get(node) {
                    Some(id) if self.plan.knows(*id) => {
                        let k = self.plan.cadence(*id);
                        let pace = pace_of(k);
                        if k == CADENCE_SLOWEST {
                            (f64::from(pace) * stretch) as u32
                        } else {
                            pace
                        }
                    }
                    _ => 0,
                };
                (*conn, pace)
            })
            .collect();
        (paces, changed)
    }

    /// Les cadences du plan, des plus rapides aux plus lentes, si elles ont changé depuis la
    /// dernière fois.
    fn news(&mut self) -> Option<Vec<u8>> {
        let mut now: Vec<u8> = self.ids.values().map(|id| self.plan.cadence(*id)).collect();
        now.sort_unstable_by(|a, b| b.cmp(a));
        let stretch = self.stretch.max(1.0);
        let stretched = (stretch - self.said_stretch.max(1.0)).abs() > 0.1 * self.said_stretch.max(1.0);
        (now != self.said || stretched).then(|| {
            self.said = now.clone();
            self.said_stretch = stretch;
            now
        })
    }
}

/// Appelé dans la boucle des 50 ms du relais : une mesure par seconde, un regard sur les
/// arrivées tous les quarts de seconde ; le plancher de chaque connexion d'un joueur d'un
/// monde (celles des autres n'en ont pas).
pub(crate) fn upkeep(st: &mut State) {
    let now = Instant::now();
    keep(st, now);
    let measured = st
        .rythme
        .measured
        .is_none_or(|t| now.duration_since(t) >= MEASURE_EVERY);
    let look = st
        .rythme
        .looked
        .is_none_or(|t| now.duration_since(t) >= ARRIVAL_EVERY);
    if !measured && !look {
        return;
    }
    st.rythme.looked = Some(now);
    if measured {
        st.rythme.measured = Some(now);
    }
    if let Some(pace) = st.rythme.forced {
        for c in st.conns.values() {
            let world = c
                .room
                .and_then(|r| st.rooms.get(&r))
                .is_some_and(|r| r.kind != 0);
            c.pace
                .store(if world { pace } else { 0 }, Ordering::Relaxed);
        }
        return;
    }
    if st.rythme.ids.is_empty()
        && !st.conns.values().any(|c| in_world(st, c).is_some())
        && !crate::copie_par_tunnel(st)
    {
        // (Personne, ni maintenant ni à la dernière mesure : aucun plancher, rien à lire. (v528)
        // Ni copie d'un relais de secours qui part par le tunnel : son débit en dépend.)
        st.rythme.relayed.clear();
        return;
    }
    let loads = minelib_p2p::iroh_load();
    apply(st, &loads, measured);
}

/// Le nœud d'une connexion d'un joueur d'un monde (pas d'une partie FPS), venue par le tunnel.
fn in_world(st: &State, c: &crate::Conn) -> Option<[u8; 32]> {
    if c.garant_only {
        return None;
    }
    let node = c.tunnel_node?;
    let room = st.rooms.get(&c.room?)?;
    (room.kind != 0).then_some(node)
}

/// Le plan d'après `loads` (une mesure si `measured`), le plancher de chaque connexion, et la
/// ligne du journal quand une cadence change.
pub(crate) fn apply(st: &mut State, loads: &[IrohLoad], measured: bool) {
    st.rythme.relayed = loads
        .iter()
        .flat_map(|l| l.nodes.iter().map(move |(n, _)| (*n, l.usable)))
        .collect();
    let build: Vec<(u64, [u8; 32])> = st
        .conns
        .iter()
        .filter_map(|(id, c)| in_world(st, c).map(|n| (*id, n)))
        .collect();
    let (paces, changed) = st.rythme.step(loads, &build, measured);
    for (id, c) in &st.conns {
        let pace = paces
            .iter()
            .find(|(conn, _)| conn == id)
            .map_or(0, |(_, p)| *p);
        c.pace.store(pace, Ordering::Relaxed);
    }
    if !changed {
        return;
    }
    let Some(said) = st.rythme.news() else {
        return;
    };
    if said.is_empty() {
        log::info!("réseau (construction) : plus personne par les serveurs relais d'iroh");
        return;
    }
    let mut groups: Vec<(u8, usize)> = Vec::new();
    for k in &said {
        match groups.last_mut() {
            Some((g, n)) if g == k => *n += 1,
            _ => groups.push((*k, 1)),
        }
    }
    // (v497) Une foule étirée : ceux à 16 paquets par seconde en ont moins.
    let stretch = st.rythme.stretch.max(1.0);
    let line: Vec<String> = groups
        .iter()
        .map(|(k, n)| {
            if *k == CADENCE_SLOWEST && stretch > 1.0 {
                format!("{:.1} ×{n}", 16.0 / stretch)
            } else {
                format!("{} ×{n}", 16 * u32::from(*k))
            }
        })
        .collect();
    let limit = if st.rythme.limit >= minelib_p2p::IROH_UNKNOWN {
        "aucune limite connue".to_string()
    } else {
        format!("limite apprise {:.0} Ko/s", st.rythme.limit / 1000.0)
    };
    log::info!(
        "réseau (construction) : serveur relais — {} joueur(s) d'un monde par ce chemin, en \
         paquets de positions par seconde au plus : {} (ce relais y envoie {:.0} Ko/s en tout, \
         dont {:.0} hors de leurs liens ; {limit})",
        said.len(),
        line.join(", "),
        st.rythme.total / 1000.0,
        st.rythme.plan.other() / 1000.0,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Des joueurs d'un monde joints par les serveurs d'iroh : chacun a son plancher, celui du
    /// plan (128 au moins, la place à parts égales, jusqu'à 115 Ko/s) ; un joueur venu par un
    /// autre chemin n'en a pas ; un joueur aux deux connexions n'est compté qu'une fois ; plus
    /// personne : plus de plancher.
    #[test]
    fn players_of_a_world_reached_through_iroh_servers_get_their_pace() {
        let node = |i: u8| [i; 32];
        // Neuf joueurs (connexions 1 à 9), le neuvième par un autre chemin ; le troisième a
        // deux connexions (3 et 10).
        let mut build: Vec<(u64, [u8; 32])> = (1..=9u8).map(|i| (u64::from(i), node(i))).collect();
        build.push((10, node(3)));
        let load = |rates: &[(u8, f64)], other: f64| IrohLoad {
            local: [0; 32],
            total: rates.iter().map(|r| r.1).sum::<f64>() + other,
            nodes: rates.iter().map(|(i, r)| (node(*i), *r)).collect(),
            limit: minelib_p2p::IROH_LIMIT,
            usable: minelib_p2p::IROH_USABLE,
        };
        let pace =
            |paces: &[(u64, u32)], c: u64| paces.iter().find(|p| p.0 == c).map_or(0, |p| p.1);
        let mut r = Rythme::default();
        // Ils arrivent, pas encore mesurés : 128 paquets par seconde au moins.
        let arriving: Vec<(u8, f64)> = (1..=8u8).map(|i| (i, 0.0)).collect();
        let (paces, changed) = r.step(&[load(&arriving, 0.0)], &build, true);
        assert!(changed);
        for c in [1u64, 2, 3, 4, 5, 6, 7, 8, 10] {
            let p = pace(&paces, c);
            assert!(p > 0 && p <= pace_of(8), "{c} : {paces:?}");
        }
        assert_eq!(pace(&paces, 3), pace(&paces, 10), "un seul joueur");
        assert_eq!(pace(&paces, 9), 0, "venu par un autre chemin");
        // Chaque paquet coûte 70 octets (57 d'enveloppe), plus 300 octets par seconde ; ce
        // relais envoie 2 Ko/s d'autre chose. À 256 chacun, il faudrait 148 Ko/s : la place
        // est prise jusqu'à 115 Ko/s, à parts égales.
        let cost = |k: u8| 16.0 * 70.0 * f64::from(k) + 300.0;
        let mut paces = paces;
        let mut totals = Vec::new();
        for _ in 0..40 {
            let rates: Vec<(u8, f64)> = (1..=8u8)
                .map(|i| (i, cost(r.plan.cadence(r.ids[&node(i)]))))
                .collect();
            let l = load(&rates, 2000.0);
            totals.push(l.total);
            paces = r.step(&[l], &build, true).0;
        }
        let ks: Vec<u8> = (1..=8u8).map(|i| r.plan.cadence(r.ids[&node(i)])).collect();
        let (lo, hi) = (*ks.iter().min().unwrap(), *ks.iter().max().unwrap());
        assert!(lo > 8 && hi - lo <= 1 && hi < CADENCE_FULL, "{ks:?}");
        let last = *totals.last().unwrap();
        assert!(
            last <= minelib_p2p::IROH_USABLE && last > minelib_p2p::IROH_USABLE - 6000.0,
            "{last} {ks:?}"
        );
        assert!(
            totals
                .iter()
                .all(|t| *t <= minelib_p2p::IROH_USABLE + 3000.0),
            "{totals:?}"
        );
        for (i, c) in [(1u8, 1u64), (3, 10), (8, 8)] {
            assert_eq!(pace(&paces, c), pace_of(ks[usize::from(i) - 1]), "{c}");
        }
        // Plus personne par ce chemin : plus de plancher.
        let (paces, changed) = r.step(&[load(&[], 0.0)], &build, true);
        assert!(changed);
        assert!(paces.iter().all(|p| p.1 == 0), "{paces:?}");
    }

    /// (v497) « Peu importe le relais utilisé, le jeu doit s'adapter automatiquement à la
    /// limite du relais et faire le même exercice » : le plan partage ce que le serveur relais
    /// laisse passer, appris (`IrohLoad::usable`), pas une limite écrite dans le jeu. Avec un
    /// serveur qui laisse passer moitié moins, les mêmes huit joueurs ont la même part, plus
    /// petite, et le total tient sous cette limite-là ; avec un serveur sans limite connue,
    /// tout le monde à 256.
    #[test]
    fn the_pace_follows_the_limit_learned_for_the_relay() {
        let node = |i: u8| [i; 32];
        let build: Vec<(u64, [u8; 32])> = (1..=8u8).map(|i| (u64::from(i), node(i))).collect();
        let cost = |k: u8| 16.0 * 70.0 * f64::from(k) + 300.0;
        let run = |limit: f64| -> (Vec<u8>, f64) {
            let usable = minelib_p2p::iroh_usable_of(limit);
            let mut r = Rythme::default();
            let load = |r: &Rythme, first: bool| {
                let rates: Vec<(u8, f64)> = (1..=8u8)
                    .map(|i| {
                        let k = r.ids.get(&node(i)).map_or(CADENCE_FULL, |id| r.plan.cadence(*id));
                        (i, if first { 0.0 } else { cost(k) })
                    })
                    .collect();
                IrohLoad {
                    local: [0; 32],
                    total: rates.iter().map(|x| x.1).sum::<f64>() + 2000.0,
                    nodes: rates.iter().map(|(i, x)| (node(*i), *x)).collect(),
                    limit,
                    usable,
                }
            };
            let l = load(&r, true);
            r.step(&[l], &build, true);
            let mut total = 0.0;
            for _ in 0..60 {
                let l = load(&r, false);
                total = l.total;
                r.step(&[l], &build, true);
            }
            ((1..=8u8).map(|i| r.plan.cadence(r.ids[&node(i)])).collect(), total)
        };
        // La limite connue des serveurs de l'équipe d'iroh : comme avant.
        let (ks, total) = run(minelib_p2p::IROH_LIMIT);
        assert!(ks.iter().all(|k| *k > 8 && *k < CADENCE_FULL), "{ks:?}");
        assert!(total <= minelib_p2p::IROH_USABLE + 2500.0, "{total}");
        // Un serveur qui laisse passer 60 Ko/s : 128 ne tient plus pour huit (8 × 9,3 Ko/s) ;
        // tous à la même cadence, à un palier près, sous sa limite.
        let (low, total) = run(60_000.0);
        let (lo, hi) = (*low.iter().min().unwrap(), *low.iter().max().unwrap());
        assert!(hi < 8 && hi - lo <= 1 && lo >= 4, "{low:?}");
        let usable = minelib_p2p::iroh_usable_of(60_000.0);
        assert!(total <= usable + 2500.0 && total > usable - 6000.0, "{total} {low:?}");
        // Un serveur à nous, sans limite connue : tout le monde à 256.
        let (free, _) = run(minelib_p2p::IROH_UNKNOWN);
        assert_eq!(free, vec![CADENCE_FULL; 8]);
    }

    /// (v497) Une foule par un serveur relais : 150 joueurs d'un monde. À 16 paquets par
    /// seconde chacun (le plus lent que le plan connaisse), il partirait 213 Ko/s pour 115 :
    /// avant, la limite était dépassée et tout le monde prenait du retard. Maintenant tous
    /// sont espacés du même facteur, réglé sur ce qui part vraiment, et le total tient ;
    /// quand la foule s'en va, ceux qui restent retrouvent leur cadence.
    #[test]
    fn a_crowd_through_a_relay_is_spaced_out_until_it_fits() {
        let node = |i: u16| {
            let mut n = [0u8; 32];
            n[..2].copy_from_slice(&i.to_le_bytes());
            n[31] = 1;
            n
        };
        let crowd = |n: u16| -> Vec<(u64, [u8; 32])> { (1..=n).map(|i| (u64::from(i), node(i))).collect() };
        let mut r = Rythme::default();
        // Ce que coûte un lien : 70 octets par paquet, et 300 octets par seconde qui ne
        // dépendent pas du rythme. `paces` : le plancher de chacun (microsecondes).
        let load = |paces: &[(u64, u32)], n: u16| {
            let rates: Vec<([u8; 32], f64)> = (1..=n)
                .map(|i| {
                    let pace = paces.iter().find(|p| p.0 == u64::from(i)).map_or(0, |p| p.1);
                    let per_s = if pace == 0 { 256.0 } else { 1_000_000.0 / f64::from(pace) };
                    (node(i), 70.0 * per_s + 300.0)
                })
                .collect();
            IrohLoad {
                local: [0; 32],
                total: rates.iter().map(|x| x.1).sum::<f64>() + 2000.0,
                nodes: rates,
                limit: minelib_p2p::IROH_LIMIT,
                usable: minelib_p2p::IROH_USABLE,
            }
        };
        let build = crowd(150);
        let arriving = IrohLoad {
            local: [0; 32],
            total: 2000.0,
            nodes: (1..=150).map(|i| (node(i), 0.0)).collect(),
            limit: minelib_p2p::IROH_LIMIT,
            usable: minelib_p2p::IROH_USABLE,
        };
        let (mut paces, _) = r.step(&[arriving], &build, true);
        let mut totals = Vec::new();
        for _ in 0..30 {
            let l = load(&paces, 150);
            totals.push(l.total);
            paces = r.step(&[l], &build, true).0;
        }
        // Tous au même plancher, plus long que celui de 16 paquets par seconde.
        let pace = paces[0].1;
        assert!(paces.iter().all(|p| p.1 == pace), "le même pour tous");
        assert!(pace > pace_of(1) && r.stretch > 1.5, "{pace} {}", r.stretch);
        // Le total tient, et la place est prise.
        let last = *totals.last().unwrap();
        assert!(
            last <= minelib_p2p::IROH_USABLE + 1000.0 && last > 0.85 * minelib_p2p::IROH_USABLE,
            "{last} ({totals:?})"
        );
        // (Dès la quatrième mesure, plus jamais au-dessus de la limite elle-même.)
        assert!(totals[4..].iter().all(|t| *t < minelib_p2p::IROH_LIMIT), "{totals:?}");
        // La foule s'en va, il en reste huit : plus d'étirement, et ils remontent.
        let build = crowd(8);
        for _ in 0..40 {
            let l = load(&paces, 8);
            paces = r.step(&[l], &build, true).0;
        }
        assert!(r.stretch <= 1.0, "{}", r.stretch);
        assert!(paces.iter().all(|p| p.1 > 0 && p.1 < pace_of(8)), "{paces:?}");
    }

    /// (v497) Ce qui est appris des serveurs relais se garde en lignes de texte : l'empreinte
    /// de l'adresse (jamais l'adresse), la limite, l'attente entre deux sondes ; une ligne
    /// illisible est ignorée ; ce n'est récrit que si ça a changé de plus de 2 %.
    #[test]
    fn what_is_learned_about_relays_is_kept_as_lines() {
        let known = vec![(0x8dc2_b015_d78a_b66du64, 98_400.0, 240u32), (7, 300_000.0, 60)];
        let text = learned_lines(&known);
        assert!(text.starts_with('#') && text.contains("8dc2b015d78ab66d 98400 240"), "{text}");
        assert!(!text.contains("http"), "{text}");
        assert_eq!(learned_of(&text), known);
        assert_eq!(learned_of("# rien\nzz 1 2\n10 -5 3\n0a 64000 120\n"), vec![(10, 64_000.0, 120)]);
        assert!(!learned_moved(&known, &known));
        assert!(!learned_moved(&known, &[(7, 303_000.0, 60)]));
        assert!(learned_moved(&known, &[(7, 320_000.0, 60)]));
        assert!(learned_moved(&known, &[(7, 300_000.0, 120)]));
        assert!(learned_moved(&known, &[(9, 100_000.0, 60)]));
    }
}
