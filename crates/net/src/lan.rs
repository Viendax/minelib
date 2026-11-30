//! Réseau local : un relais intégré s'annonce sur le réseau de la maison (diffusion UDP),
//! et un jeu qui n'a pas de relais trouve celui d'un autre PC tout seul, sans réglage.
//!
//! (v427) Seulement en mode « local » (Paramètres avancés, `reseau_local=true`). Par défaut
//! le jeu passe par le réseau, même entre les PC d'une même maison : rien n'est annoncé ni
//! écouté ici, et aucun PC n'y montre son adresse IP aux autres (voir `set_enabled`).

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Port des annonces.
pub const PORT: u16 = 27651;
const MAGIC: &[u8; 8] = b"MINELIB1";

/// (v427) Mode local choisi (`reseau_local=true`) ?
static ENABLED: AtomicBool = AtomicBool::new(false);

/// (v427) Mode local : les relais s'annoncent sur le réseau de la maison, et les jeux les y
/// trouvent et les joignent en direct (les PC de la maison voient alors leurs adresses IP
/// locales). Sans lui, par défaut : rien ne part ni n'est écouté sur le réseau local, tout
/// passe par le réseau comme pour un joueur du dehors. Pris en compte tout de suite.
pub fn set_enabled(on: bool) {
    ENABLED.store(on, Ordering::Relaxed);
}

/// (v427) Le mode local est-il choisi ?
pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

/// Message d'annonce : port du relais et clé publique.
pub fn announcement(port: u16, key: &[u8; 32]) -> Vec<u8> {
    let mut v = MAGIC.to_vec();
    v.extend_from_slice(&port.to_le_bytes());
    v.extend_from_slice(key);
    v
}

pub fn parse(msg: &[u8], from: IpAddr) -> Option<(SocketAddr, [u8; 32])> {
    if msg.len() != 42 || &msg[..8] != MAGIC {
        return None;
    }
    let port = u16::from_le_bytes([msg[8], msg[9]]);
    let key: [u8; 32] = msg[10..42].try_into().ok()?;
    Some((SocketAddr::new(from, port), key))
}

/// Annonce le relais toutes les 2 secondes (fil de fond). (v427) Seulement pendant que le
/// mode local est choisi : en mode réseau, rien ne part (l'annonce reprend s'il est choisi).
pub fn announce(port: u16, key: [u8; 32]) {
    let _ = std::thread::Builder::new()
        .name("relais : annonce".into())
        .spawn(move || {
            let mut sock: Option<UdpSocket> = None;
            let msg = announcement(port, &key);
            loop {
                if enabled() {
                    if sock.is_none() {
                        sock = UdpSocket::bind("0.0.0.0:0").ok();
                        if let Some(s) = &sock {
                            let _ = s.set_broadcast(true);
                        }
                    }
                    if let Some(s) = &sock {
                        let _ = s.send_to(&msg, ("255.255.255.255", PORT));
                    }
                }
                std::thread::sleep(Duration::from_secs(2));
            }
        });
}

/// Écoute les annonces pendant `wait` : premier relais trouvé (adresse, clé). (v427) Rien en
/// mode réseau.
pub fn discover(wait: Duration) -> Option<(SocketAddr, [u8; 32])> {
    if !enabled() {
        return None;
    }
    let sock = UdpSocket::bind(("0.0.0.0", PORT)).ok()?;
    let end = Instant::now() + wait;
    let mut buf = [0u8; 64];
    while Instant::now() < end {
        let left = end
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        sock.set_read_timeout(Some(left)).ok()?;
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some(found) = parse(&buf[..n], from.ip()) {
                return Some(found);
            }
        }
    }
    None
}

/// (v427) Tous les relais du réseau local entendus pendant `wait` (un par clé, dans l'ordre
/// où ils ont été entendus), sauf ceux de `skip` (celui de ce PC, celui où l'on est déjà).
/// Les annonces partent toutes les 2 s : 2,3 s les entendent toutes. Rien en mode réseau.
pub fn discover_all(wait: Duration, skip: &[[u8; 32]]) -> Vec<(SocketAddr, [u8; 32])> {
    if !enabled() {
        return Vec::new();
    }
    match UdpSocket::bind(("0.0.0.0", PORT)) {
        Ok(sock) => collect(&sock, wait, skip),
        Err(_) => Vec::new(),
    }
}

/// Annonces reçues sur `sock` pendant `wait` (voir `discover_all`).
fn collect(sock: &UdpSocket, wait: Duration, skip: &[[u8; 32]]) -> Vec<(SocketAddr, [u8; 32])> {
    let end = Instant::now() + wait;
    let mut buf = [0u8; 64];
    let mut found: Vec<(SocketAddr, [u8; 32])> = Vec::new();
    while Instant::now() < end {
        let left = end
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        if sock.set_read_timeout(Some(left)).is_err() {
            break;
        }
        if let Ok((n, from)) = sock.recv_from(&mut buf) {
            if let Some((addr, key)) = parse(&buf[..n], from.ip()) {
                if !skip.contains(&key) && !found.iter().any(|f| f.1 == key) {
                    found.push((addr, key));
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn announcements_round_trip() {
        let m = announcement(27650, &[7; 32]);
        let (addr, key) = parse(&m, "192.168.1.20".parse().unwrap()).unwrap();
        assert_eq!(addr.to_string(), "192.168.1.20:27650");
        assert_eq!(key, [7; 32]);
        assert!(parse(b"autre chose", "1.2.3.4".parse().unwrap()).is_none());
    }

    /// (v427) En mode réseau (par défaut), rien n'est écouté sur le réseau local : aucun
    /// relais n'y est trouvé, même s'il s'y annonce.
    #[test]
    fn nothing_is_heard_on_the_local_network_in_network_mode() {
        assert!(!enabled(), "le mode réseau est celui par défaut");
        assert_eq!(discover(Duration::from_millis(50)), None);
        assert!(discover_all(Duration::from_millis(50), &[]).is_empty());
    }

    /// (v427) Tous les relais entendus, chacun une fois, sauf ceux à écarter (celui de ce PC).
    #[test]
    fn every_relay_heard_once_except_the_skipped_ones() {
        let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
        let to = sock.local_addr().unwrap();
        let send = UdpSocket::bind("127.0.0.1:0").unwrap();
        for (port, key) in [(27650u16, [1u8; 32]), (27650, [2; 32]), (40000, [1; 32]), (27650, [3; 32])] {
            send.send_to(&announcement(port, &key), to).unwrap();
        }
        send.send_to(b"pas une annonce", to).unwrap();
        let found = collect(&sock, Duration::from_millis(300), &[[3; 32]]);
        let keys: Vec<[u8; 32]> = found.iter().map(|f| f.1).collect();
        assert_eq!(keys, vec![[1; 32], [2; 32]]);
        assert_eq!(found[0].0.to_string(), "127.0.0.1:27650");
    }
}
