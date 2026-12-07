//! (v485) La voie iroh des parties FPS : les messages qui se périment en quelques
//! millisecondes (positions et états que l'hôte envoie, entrées d'un invité) en datagrammes
//! QUIC, dans la connexion iroh que le tunnel d'un joueur vers le relais d'un PC a déjà
//! ouverte.
//!
//! Demande de Viendax (7 décembre 2026) : 9 invités qui n'ont que les serveurs relais d'iroh
//! à de vrais 128 (« le 128 tick doit rester parfaitement réel », « 64 aussi » : une mise à
//! jour, un paquet, parti à son pas), « jusqu'à ce qu'on ne puisse plus gratter
//! physiquement ».
//!
//! Par ces serveurs, chaque paquet coûte à qui l'envoie 34 octets comptés par le serveur et
//! une trentaine pour QUIC (en-tête, numéro, sceau). Par le canal du relais, un message y
//! ajoutait le chiffrement du canal (18 octets, alors que la connexion iroh chiffre déjà de
//! bout en bout), l'enveloppe du relais et les en-têtes du flux. Ici, un message part seul
//! dans un datagramme, avec deux octets devant : environ 30 octets de moins par mise à jour.
//! Et un datagramme perdu ne retient pas les suivants (le suivant le remplace), comme par la
//! voie rapide des passeurs.
//!
//! Qui parle à qui : les deux bouts d'une connexion iroh sont les nœuds des deux jeux,
//! authentifiés par leurs clés (TLS 1.3), et tout est chiffré de bout en bout ; les serveurs
//! relais d'iroh ne voient que des paquets scellés, comme avant. Aucune connexion de plus,
//! aucune adresse de plus : seulement celles que les tunnels ont déjà. Ce module ne fait que
//! porter des octets d'un nœud à l'autre : c'est le jeu qui lie un joueur à un nœud (par un
//! secret passé par le canal du relais) et décide de ce qu'il croit.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Taille d'un datagramme de la voie, au plus : un message plus long passe par le relais
/// (un datagramme ne se découpe pas, et les serveurs d'iroh n'en portent pas de plus grands).
pub const MAX: usize = 1100;
/// Datagrammes reçus en attente d'être lus, au plus : au-delà, les plus vieux sont jetés.
const INBOX: usize = 4096;
/// Un datagramme que personne n'a pris depuis ce temps est jeté : il ne sert plus.
const STALE: Duration = Duration::from_secs(2);

/// Les connexions du relais (tunnels ouverts par ce programme, et connexions reçues par un
/// nœud qui sert un relais) : (nœud d'ici, nœud distant, connexion).
static CONNS: Mutex<Vec<Conn>> = Mutex::new(Vec::new());

/// Une connexion du relais : (nœud d'ici, nœud distant, connexion).
type Conn = ([u8; 32], [u8; 32], iroh::endpoint::Connection);

/// Ce que `take` choisit : (nœud d'ici, nœud distant, octets) → le prendre.
pub type Pick<'a> = dyn Fn(&[u8; 32], &[u8; 32], &[u8]) -> bool + 'a;
/// Ce qui est arrivé : (quand, nœud d'ici, nœud distant, octets).
type Arrived = (Instant, [u8; 32], [u8; 32], Vec<u8>);
static INBOX_Q: Mutex<VecDeque<Arrived>> = Mutex::new(VecDeque::new());
/// Les nœuds de ce programme qui servent un relais (`Node::serve`).
static SERVING: Mutex<Vec<[u8; 32]>> = Mutex::new(Vec::new());

/// (Essais) Ce qu'ont envoyé les connexions de ce nœud (`local`), en tout : paquets QUIC,
/// accusés de réception, datagrammes, morceaux de flux.
#[cfg(test)]
pub(crate) fn sent_by(local: [u8; 32]) -> (u64, u64, u64, u64) {
    let conns = CONNS.lock().unwrap();
    let mut t = (0, 0, 0, 0);
    for (l, _, c) in conns.iter().filter(|(l, _, _)| *l == local) {
        let _ = l;
        let s = c.stats();
        t.0 += s.sent_packets;
        t.1 += s.frame_tx.acks + s.frame_tx.path_acks;
        t.2 += s.frame_tx.datagram;
        t.3 += s.frame_tx.stream;
    }
    t
}

/// Suit la connexion `conn` (du nœud `local` au nœud `remote`) : ses datagrammes vont dans la
/// boîte, et `send` peut s'en servir. À appeler dans le contexte d'un runtime tokio.
pub(crate) fn watch(
    rt: &tokio::runtime::Handle,
    local: [u8; 32],
    remote: [u8; 32],
    conn: &iroh::endpoint::Connection,
) {
    {
        let mut c = CONNS.lock().unwrap();
        c.retain(|(_, _, x)| x.close_reason().is_none());
        c.push((local, remote, conn.clone()));
    }
    let conn = conn.clone();
    rt.spawn(async move {
        while let Ok(d) = conn.read_datagram().await {
            if d.len() > MAX {
                continue;
            }
            let mut q = INBOX_Q.lock().unwrap();
            let now = Instant::now();
            while q
                .front()
                .is_some_and(|(t, _, _, _)| now.duration_since(*t) > STALE)
            {
                q.pop_front();
            }
            if q.len() >= INBOX {
                q.pop_front();
            }
            q.push_back((now, local, remote, d.to_vec()));
        }
        CONNS
            .lock()
            .unwrap()
            .retain(|(_, _, x)| x.stable_id() != conn.stable_id());
    });
}

/// Le nœud `id` sert un relais (ses joueurs y viennent par leurs tunnels).
pub(crate) fn serving(id: [u8; 32]) {
    let mut s = SERVING.lock().unwrap();
    if !s.contains(&id) {
        s.push(id);
    }
}

/// Les nœuds de ce programme qui servent un relais : ceux que l'hôte d'une partie donne à ses
/// invités pour la voie (ils y sont joints par leurs tunnels).
pub fn serving_nodes() -> Vec<[u8; 32]> {
    SERVING.lock().unwrap().clone()
}

/// Une connexion du relais est-elle ouverte avec le nœud `remote` ?
pub fn open(remote: [u8; 32]) -> bool {
    CONNS
        .lock()
        .unwrap()
        .iter()
        .any(|(_, r, c)| *r == remote && c.close_reason().is_none())
}

/// Envoie `data` au nœud `remote`, en un datagramme, par la plus récente connexion du relais
/// ouverte avec lui. Faux : pas de connexion, message trop long, ou datagramme refusé.
pub fn send(remote: [u8; 32], data: &[u8]) -> bool {
    send_by(None, remote, data)
}

/// Comme `send`, depuis le nœud `local` de ce programme (quand il en a plusieurs reliés au
/// même nœud distant).
pub fn send_from(local: [u8; 32], remote: [u8; 32], data: &[u8]) -> bool {
    send_by(Some(local), remote, data)
}

fn send_by(local: Option<[u8; 32]>, remote: [u8; 32], data: &[u8]) -> bool {
    if data.len() > MAX {
        return false;
    }
    let conn = CONNS
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(l, r, c)| {
            *r == remote && local.is_none_or(|x| x == *l) && c.close_reason().is_none()
        })
        .map(|(_, _, c)| c.clone());
    conn.is_some_and(|c| c.send_datagram(data.to_vec().into()).is_ok())
}

/// Prend dans la boîte les datagrammes que `want` choisit (nœud d'ici, nœud distant,
/// octets) ; les autres y restent (jusqu'à `STALE`). Rend (nœud distant, octets).
pub fn take(want: &Pick<'_>) -> Vec<([u8; 32], Vec<u8>)> {
    let mut q = INBOX_Q.lock().unwrap();
    let now = Instant::now();
    let mut out = Vec::new();
    let mut keep = VecDeque::with_capacity(q.len());
    for (t, l, r, d) in q.drain(..) {
        if now.duration_since(t) > STALE {
            continue;
        }
        if want(&l, &r, &d) {
            out.push((r, d));
        } else {
            keep.push_back((t, l, r, d));
        }
    }
    *q = keep;
    out
}
