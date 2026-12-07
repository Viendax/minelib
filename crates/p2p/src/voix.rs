//! (v476) La voix entre coéquipiers d'une partie FPS, de joueur à joueur.
//!
//! Décision de Viendax (7 décembre 2026) : « la voix va directement de joueur à joueur (par
//! iroh, sans adresse IP), avec un son plus léger : plus rien sur la connexion de l'hôte ».
//!
//! Chaque joueur a son nœud de voix : anonyme (seulement les serveurs relais d'iroh : ni
//! adresse IP, ni passeur), d'identité tirée au hasard à chaque partie et gardée nulle part.
//! Il ne prend que les nœuds de voix de ses coéquipiers (`set_peers`, appris par la partie) ;
//! toute autre connexion est refermée avant le premier paquet. Les paquets de voix, déjà
//! chiffrés de bout en bout par `minelib_net::voice`, partent en datagrammes : un paquet
//! perdu ou en retard n'en retient aucun autre. Un seul lien par paire de coéquipiers : le
//! nœud dont l'identifiant est le plus petit appelle l'autre, et rappelle tant qu'ils sont
//! coéquipiers.
//!
//! Chaque nœud a sa propre connexion aux serveurs relais d'iroh : la voix ne passe plus par
//! celle du PC qui sert la partie (celle que se partagent les mises à jour de tous ses
//! invités, `debit`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{anyhow, Result};

/// Protocole des liens de voix.
pub const ALPN: &[u8] = b"minelib/voix/1";
/// Paquets reçus en attente d'être lus, au plus (au-delà, les plus vieux sont jetés : une
/// voix en retard ne sert plus).
const INBOX: usize = 256;
/// Un appel qui n'aboutit pas, ou un lien qui tombe, est refait au bout de…
const REDIAL: Duration = Duration::from_secs(2);
/// Délai pour qu'un appel aboutisse.
const DIAL_WAIT: Duration = Duration::from_secs(10);
/// Taille d'un paquet de voix, au plus (un paquet du jeu en fait moins de 400).
pub const MAX_PACKET: usize = 1000;

#[derive(Default)]
struct Inner {
    /// Les nœuds de voix des coéquipiers : seuls ceux-là sont pris.
    allowed: HashSet<[u8; 32]>,
    conns: HashMap<[u8; 32], iroh::endpoint::Connection>,
    dialing: HashSet<[u8; 32]>,
    inbox: VecDeque<([u8; 32], Vec<u8>)>,
}

/// Le nœud de voix d'un joueur (voir le module).
pub struct VoiceNode {
    rt: Option<tokio::runtime::Runtime>,
    ep: iroh::Endpoint,
    inner: Arc<Mutex<Inner>>,
}

impl VoiceNode {
    /// Un nœud de voix : joignable seulement par les serveurs relais d'iroh (ceux de ce jeu
    /// s'ils répondent, comme les autres nœuds du jeu), jamais en direct.
    pub fn start() -> Result<Self> {
        let ours = crate::own_relays_up();
        let rt = runtime()?;
        let ep = rt
            .block_on(async {
                let b = if ours.is_empty() {
                    iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                } else {
                    iroh::Endpoint::builder(iroh::endpoint::presets::N0)
                        .relay_mode(iroh::RelayMode::Custom(ours.iter().cloned().collect()))
                };
                b.transport_config(crate::transport())
                    .alpns(vec![ALPN.to_vec()])
                    .clear_ip_transports()
                    .bind()
                    .await
                    .map_err(|e| anyhow!("{e}"))
            })
            .map_err(|e| anyhow!("iroh (voix) : {e}"))?;
        Ok(Self::with(rt, ep))
    }

    /// Essais : un nœud de voix sur cette machine seulement (127.0.0.1, sans serveur d'iroh),
    /// trouvé par les autres nœuds du même `LocalNet`.
    #[doc(hidden)]
    pub fn start_local(net: &crate::LocalNet) -> Result<Self> {
        let lookup = net.0.clone();
        let rt = runtime()?;
        let ep = rt
            .block_on(async {
                iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
                    .relay_mode(iroh::RelayMode::Disabled)
                    .clear_address_lookup()
                    .address_lookup(lookup.clone())
                    .transport_config(crate::transport())
                    .alpns(vec![ALPN.to_vec()])
                    .bind_addr("127.0.0.1:0")
                    .map_err(|e| anyhow!("{e}"))?
                    .bind()
                    .await
                    .map_err(|e| anyhow!("{e}"))
            })
            .map_err(|e| anyhow!("iroh (voix) : {e}"))?;
        let at = ep
            .bound_sockets()
            .into_iter()
            .find(|a| a.is_ipv4())
            .ok_or_else(|| anyhow!("pas d'adresse locale"))?;
        lookup.add_endpoint_info(iroh::EndpointAddr::new(ep.id()).with_ip_addr(at));
        Ok(Self::with(rt, ep))
    }

    fn with(rt: tokio::runtime::Runtime, ep: iroh::Endpoint) -> Self {
        let inner: Arc<Mutex<Inner>> = Arc::default();
        rt.spawn(accept(ep.clone(), Arc::clone(&inner)));
        Self {
            rt: Some(rt),
            ep,
            inner,
        }
    }

    /// L'identifiant de ce nœud (à dire aux coéquipiers, par la partie).
    pub fn id(&self) -> [u8; 32] {
        *self.ep.id().as_bytes()
    }

    /// Les nœuds de voix des coéquipiers d'en ce moment : eux seuls sont pris, et appelés
    /// (par celui des deux dont l'identifiant est le plus petit). Les liens avec les autres
    /// sont refermés, et ce qu'ils avaient envoyé est jeté.
    pub fn set_peers(&self, ids: &[[u8; 32]]) {
        let here = self.id();
        let new: HashSet<[u8; 32]> = ids
            .iter()
            .copied()
            .filter(|id| *id != here && iroh::EndpointId::from_bytes(id).is_ok())
            .collect();
        let mut g = self.inner.lock().unwrap();
        if g.allowed == new {
            return;
        }
        g.conns.retain(|id, c| {
            let keep = new.contains(id);
            if !keep {
                c.close(0u32.into(), b"plus coequipier");
            }
            keep
        });
        g.inbox.retain(|(id, _)| new.contains(id));
        let dial: Vec<[u8; 32]> = new
            .iter()
            .filter(|id| here < **id && !g.dialing.contains(*id) && !g.conns.contains_key(*id))
            .copied()
            .collect();
        g.allowed = new;
        g.dialing.extend(dial.iter().copied());
        drop(g);
        if let Some(rt) = &self.rt {
            for id in dial {
                rt.spawn(call(self.ep.clone(), Arc::clone(&self.inner), id));
            }
        }
    }

    /// Envoie un paquet de voix à ce nœud de voix : faux s'il n'y a pas (encore) de lien.
    pub fn send(&self, to: [u8; 32], data: &[u8]) -> bool {
        if data.len() > MAX_PACKET {
            return false;
        }
        let conn = self.inner.lock().unwrap().conns.get(&to).cloned();
        conn.is_some_and(|c| {
            c.close_reason().is_none() && c.send_datagram(data.to_vec().into()).is_ok()
        })
    }

    /// Les paquets reçus depuis la dernière fois : (nœud de voix qui l'a envoyé, paquet).
    pub fn take(&self) -> Vec<([u8; 32], Vec<u8>)> {
        self.inner.lock().unwrap().inbox.drain(..).collect()
    }

    /// Les nœuds de voix avec qui un lien est ouvert en ce moment.
    pub fn linked(&self) -> Vec<[u8; 32]> {
        let mut g = self.inner.lock().unwrap();
        g.conns.retain(|_, c| c.close_reason().is_none());
        g.conns.keys().copied().collect()
    }

    /// Essais : le lien avec ce nœud passe-t-il par un serveur relais d'iroh, sans aucun chemin
    /// par une adresse IP ? (Rien : pas de lien.)
    #[doc(hidden)]
    pub fn relay_only(&self, to: [u8; 32]) -> Option<bool> {
        let c = self.inner.lock().unwrap().conns.get(&to).cloned()?;
        let paths = c.paths();
        let selected = paths.iter().find(|p| p.is_selected())?.is_relay();
        let ip = paths
            .iter()
            .any(|p| matches!(p.remote_addr(), iroh::TransportAddr::Ip(_)));
        Some(selected && !ip)
    }
}

/// Le nœud s'en va : ses liens sont refermés (les coéquipiers l'apprennent tout de suite),
/// sur un fil à part (le fil des images n'attend pas).
impl Drop for VoiceNode {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            let ep = self.ep.clone();
            std::thread::spawn(move || {
                let _ = rt.block_on(async move {
                    tokio::time::timeout(Duration::from_millis(500), ep.close()).await
                });
            });
        }
    }
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .thread_name("iroh-voix")
        .enable_all()
        .build()?)
}

/// Les liens qui arrivent : seulement ceux des coéquipiers attendus, pour la voix.
async fn accept(ep: iroh::Endpoint, inner: Arc<Mutex<Inner>>) {
    let here = *ep.id().as_bytes();
    while let Some(incoming) = ep.accept().await {
        let inner = Arc::clone(&inner);
        tokio::spawn(async move {
            let Ok(conn) = incoming.await else { return };
            let id = *conn.remote_id().as_bytes();
            let expected = inner.lock().unwrap().allowed.contains(&id);
            if conn.alpn() != ALPN || !expected {
                conn.close(0u32.into(), b"pas attendu");
                return;
            }
            crate::watch_sent(here, id, &conn);
            serve(inner, id, conn).await;
        });
    }
}

/// Appelle le nœud de voix `id` et garde le lien tant qu'il est attendu ; rappelle s'il
/// tombe.
async fn call(ep: iroh::Endpoint, inner: Arc<Mutex<Inner>>, id: [u8; 32]) {
    let here = *ep.id().as_bytes();
    loop {
        {
            let g = inner.lock().unwrap();
            if !g.allowed.contains(&id) || g.conns.contains_key(&id) {
                break;
            }
        }
        let Ok(to) = iroh::EndpointId::from_bytes(&id) else {
            break;
        };
        match tokio::time::timeout(DIAL_WAIT, ep.connect(to, ALPN)).await {
            Ok(Ok(conn)) => {
                crate::watch_sent(here, id, &conn);
                serve(Arc::clone(&inner), id, conn).await;
            }
            Ok(Err(e)) => log::debug!("voix : appel d'un coéquipier : {e}"),
            Err(_) => log::debug!("voix : appel d'un coéquipier : délai dépassé"),
        }
        tokio::time::sleep(REDIAL).await;
    }
    inner.lock().unwrap().dialing.remove(&id);
}

/// Un lien de voix ouvert : ses paquets vont dans la boîte, tant qu'il est attendu.
async fn serve(inner: Arc<Mutex<Inner>>, id: [u8; 32], conn: iroh::endpoint::Connection) {
    {
        let mut g = inner.lock().unwrap();
        if !g.allowed.contains(&id) {
            conn.close(0u32.into(), b"plus coequipier");
            return;
        }
        if let Some(old) = g.conns.insert(id, conn.clone()) {
            if old.stable_id() != conn.stable_id() {
                old.close(0u32.into(), b"remplace");
            }
        }
    }
    while let Ok(d) = conn.read_datagram().await {
        let mut g = inner.lock().unwrap();
        if !g.allowed.contains(&id) {
            break;
        }
        if d.len() > MAX_PACKET {
            continue;
        }
        if g.inbox.len() >= INBOX {
            g.inbox.pop_front();
        }
        g.inbox.push_back((id, d.to_vec()));
    }
    let mut g = inner.lock().unwrap();
    if g.conns
        .get(&id)
        .is_some_and(|c| c.stable_id() == conn.stable_id())
    {
        g.conns.remove(&id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait_for(what: &str, mut ok: impl FnMut() -> bool) {
        let t = std::time::Instant::now();
        while !ok() {
            assert!(t.elapsed() < Duration::from_secs(20), "{what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// Deux coéquipiers se lient (un seul lien, appelé par le plus petit identifiant) et
    /// s'envoient leurs paquets ; un nœud qui n'est pas attendu est refermé avant d'avoir pu
    /// envoyer quoi que ce soit ; un coéquipier qui ne l'est plus est coupé.
    #[test]
    fn teammates_link_their_voice_nodes_and_nobody_else_gets_in() {
        let net = crate::LocalNet::new();
        let a = VoiceNode::start_local(&net).unwrap();
        let b = VoiceNode::start_local(&net).unwrap();
        let eve = VoiceNode::start_local(&net).unwrap();
        let (ia, ib, ie) = (a.id(), b.id(), eve.id());
        // A seul attend B : rien tant que B n'attend pas A (celui qui appelle est refusé,
        // et rappelle).
        a.set_peers(&[ib]);
        std::thread::sleep(Duration::from_millis(300));
        b.set_peers(&[ia]);
        wait_for("lien A–B", || {
            a.linked() == vec![ib] && b.linked() == vec![ia]
        });
        for i in 0..20u8 {
            assert!(a.send(ib, &[i; 190]));
            assert!(b.send(ia, &[100 + i; 190]));
        }
        let mut got_b = Vec::new();
        let mut got_a = Vec::new();
        wait_for("paquets", || {
            got_b.extend(b.take());
            got_a.extend(a.take());
            got_b.len() >= 20 && got_a.len() >= 20
        });
        assert!(got_b.iter().all(|(from, p)| *from == ia && p.len() == 190));
        assert!(got_a.iter().all(|(from, p)| *from == ib && p[0] >= 100));
        // Eve n'est attendue par personne : son appel est refermé, rien n'arrive d'elle.
        eve.set_peers(&[ia, ib]);
        std::thread::sleep(Duration::from_secs(1));
        assert!(eve.linked().is_empty(), "{:?}", eve.linked().len());
        assert!(!eve.send(ia, b"bonjour") && !eve.send(ib, b"bonjour"));
        assert!(a.take().is_empty() && b.take().is_empty());
        assert!(!a.linked().contains(&ie) && !b.linked().contains(&ie));
        // Trop gros : pas envoyé.
        assert!(!a.send(ib, &[0; MAX_PACKET + 1]));
        // B n'est plus coéquipier de A : le lien est coupé des deux côtés.
        a.set_peers(&[]);
        wait_for("coupé", || a.linked().is_empty() && b.linked().is_empty());
        assert!(!a.send(ib, b"x"));
    }

    /// Sur le vrai réseau (serveurs relais et DNS d'iroh) : deux nœuds de voix se lient sans
    /// adresse IP, et A parle à B : 25 paquets de voix légers par seconde (186 octets, comme le
    /// jeu) pendant `MINELIB_ESSAI_SECONDES` (10 sans la variable, 30 au plus) : combien
    /// arrivent, avec quel retard, et ce qu'un auditeur coûte à celui qui parle par ces
    /// serveurs (le vrai compte d'iroh).
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_voice_nodes_link_through_iroh_servers_only() {
        let secs: u32 = std::env::var("MINELIB_ESSAI_SECONDES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(10)
            .clamp(4, 30);
        let t0 = std::time::Instant::now();
        let a = VoiceNode::start().unwrap();
        let b = VoiceNode::start().unwrap();
        let (ia, ib) = (a.id(), b.id());
        a.set_peers(&[ib]);
        b.set_peers(&[ia]);
        let t = std::time::Instant::now();
        while a.linked().is_empty() || b.linked().is_empty() {
            assert!(t.elapsed() < Duration::from_secs(40), "pas de lien");
            std::thread::sleep(Duration::from_millis(20));
        }
        eprintln!("RESEAU voix : liés en {:.1} s", t.elapsed().as_secs_f32());
        // (Le temps que le chemin se fixe.)
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(
            a.relay_only(ib),
            Some(true),
            "par un serveur d'iroh, sans adresse IP"
        );
        assert_eq!(b.relay_only(ia), Some(true));
        let start = std::time::Instant::now();
        let mut late: Vec<Duration> = Vec::new();
        let (mut sent, mut got) = (0u32, 0u32);
        let mut costs: Vec<f64> = Vec::new();
        let mut next_load = start + Duration::from_secs(1);
        // (Ce qui arrive est relevé toutes les 2 ms : le retard à 2 ms près.)
        let receive = |late: &mut Vec<Duration>, got: &mut u32| {
            for (_, d) in b.take() {
                let at = u64::from_le_bytes(d[..8].try_into().unwrap());
                late.push(Duration::from_micros(
                    (t0.elapsed().as_micros() as u64).saturating_sub(at),
                ));
                *got += 1;
            }
        };
        for n in 0..25 * secs {
            let due = start + Duration::from_millis(40 * u64::from(n));
            while std::time::Instant::now() < due {
                receive(&mut late, &mut got);
                std::thread::sleep(Duration::from_millis(2));
            }
            let mut p = vec![0u8; 186];
            p[..8].copy_from_slice(&(t0.elapsed().as_micros() as u64).to_le_bytes());
            if a.send(ib, &p) {
                sent += 1;
            }
            if std::time::Instant::now() >= next_load {
                next_load += Duration::from_secs(1);
                if let Some(l) = crate::iroh_load().into_iter().find(|l| l.local == ia) {
                    costs.push(l.total);
                }
            }
        }
        let end = std::time::Instant::now() + Duration::from_millis(500);
        while std::time::Instant::now() < end {
            receive(&mut late, &mut got);
            std::thread::sleep(Duration::from_millis(2));
        }
        late.sort();
        let q = |f: f64| {
            late.get(((late.len() as f64 - 1.0) * f) as usize)
                .copied()
                .unwrap_or_default()
        };
        let cost = costs.iter().skip(1).sum::<f64>() / costs.len().saturating_sub(1).max(1) as f64;
        eprintln!(
            "RESEAU voix : {got} paquets reçus sur {sent} envoyés en {secs} s ; retard médian \
             {:?}, 95 % sous {:?}, pire {:?} ; un auditeur coûte à celui qui parle {:.1} Ko/s par \
             les serveurs d'iroh (relevés : {:?})",
            q(0.5),
            q(0.95),
            q(1.0),
            cost / 1000.0,
            costs
                .iter()
                .map(|c| (c / 100.0).round() / 10.0)
                .collect::<Vec<_>>(),
        );
        assert!(got * 100 >= sent * 95, "{got} sur {sent}");
    }
}
