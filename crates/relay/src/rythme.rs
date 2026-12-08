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

use std::collections::HashMap;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use minelib_p2p::{IrohGuest, IrohLoad, IrohPlan, CADENCE_FULL};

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
    /// (Essais) Le même plancher pour tous les joueurs d'un monde, sans plan
    /// (`Handle::force_pace`).
    pub(crate) forced: Option<u32>,
}

/// Le plancher d'attente d'une cadence `k` (`16 k` paquets par seconde), en microsecondes.
pub(crate) fn pace_of(k: u8) -> u32 {
    1_000_000 / (16 * u32::from(k.clamp(1, CADENCE_FULL)))
}

impl Rythme {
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
        if let Some(l) = load {
            total = l.total;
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
                guests.push(IrohGuest {
                    id,
                    rate,
                    asked: CADENCE_FULL,
                    served: self.plan.cadence(id),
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
        let changed = if guests.is_empty() {
            self.plan.clear();
            had
        } else if measured || arrived {
            self.plan.step(total, &guests, measured)
        } else {
            false
        };
        let paces = build
            .iter()
            .map(|(conn, node)| {
                let pace = match self.ids.get(node) {
                    Some(id) if self.plan.knows(*id) => pace_of(self.plan.cadence(*id)),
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
        (now != self.said).then(|| {
            self.said = now.clone();
            now
        })
    }
}

/// Appelé dans la boucle des 50 ms du relais : une mesure par seconde, un regard sur les
/// arrivées tous les quarts de seconde ; le plancher de chaque connexion d'un joueur d'un
/// monde (celles des autres n'en ont pas).
pub(crate) fn upkeep(st: &mut State) {
    let now = Instant::now();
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
    if st.rythme.ids.is_empty() && !st.conns.values().any(|c| in_world(st, c).is_some()) {
        // (Personne, ni maintenant ni à la dernière mesure : aucun plancher, rien à lire.)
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
    let line: Vec<String> = groups
        .iter()
        .map(|(k, n)| format!("{} ×{n}", 16 * u32::from(*k)))
        .collect();
    log::info!(
        "réseau (construction) : serveurs relais d'iroh — {} joueur(s) d'un monde par ce chemin, \
         en paquets de positions par seconde au plus : {} (ce relais y envoie {:.0} Ko/s en \
         tout, dont {:.0} hors de leurs liens ; limite {:.0} Ko/s)",
        said.len(),
        line.join(", "),
        st.rythme.total / 1000.0,
        st.rythme.plan.other() / 1000.0,
        minelib_p2p::IROH_LIMIT / 1000.0,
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
}
