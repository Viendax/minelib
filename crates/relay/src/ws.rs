//! (Dépôt) Un client WebSocket tout simple, bloquant, pour parler aux relais Nostr : une
//! connexion, quelques messages de texte, puis on raccroche. `ws://` et `wss://` (TLS par
//! rustls, autorités de `webpki-roots` : les mêmes sur un PC et sur un serveur nu).
//!
//! Seul le relais s'en sert, depuis son fil du dépôt : jamais le jeu d'un joueur, et jamais
//! verrou tenu.

use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::Arc;
use std::time::{Duration, Instant};

use base64::Engine as _;
use rand::RngCore;
use sha1::{Digest, Sha1};

/// Plus gros message accepté d'un relais (un événement de 32 Kio en base64 en fait 45).
const MESSAGE_MAX: usize = 256 * 1024;

trait Flux: Read + Write + Send {}
impl<T: Read + Write + Send> Flux for T {}

pub struct Ws {
    flux: Box<dyn Flux>,
    sock: TcpStream,
    /// Octets reçus pas encore lus comme messages.
    recu: Vec<u8>,
    /// Message en plusieurs morceaux, en cours.
    morceaux: Vec<u8>,
}

fn autre(texte: impl Into<String>) -> io::Error {
    io::Error::other(texte.into())
}

/// (schéma chiffré ?, hôte, port, chemin)
fn decoupe(url: &str) -> io::Result<(bool, String, u16, String)> {
    let (tls, reste) = if let Some(r) = url.strip_prefix("wss://") {
        (true, r)
    } else if let Some(r) = url.strip_prefix("ws://") {
        (false, r)
    } else {
        return Err(autre("adresse ni ws:// ni wss://"));
    };
    let (qui, chemin) = match reste.find('/') {
        Some(i) => (&reste[..i], &reste[i..]),
        None => (reste, "/"),
    };
    let (hote, port) = match qui.rsplit_once(':') {
        Some((h, p)) if !h.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h, p.parse().map_err(|_| autre("port illisible"))?)
        }
        _ => (qui, if tls { 443 } else { 80 }),
    };
    if hote.is_empty() || hote.len() > 253 || !hote.chars().all(|c| c.is_ascii_alphanumeric() || ".-".contains(c)) {
        return Err(autre("hôte illisible"));
    }
    Ok((tls, hote.to_string(), port, chemin.to_string()))
}

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: std::sync::OnceLock<Arc<rustls::ClientConfig>> = std::sync::OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut racines = rustls::RootCertStore::empty();
            racines.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            let config = rustls::ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
                .with_safe_default_protocol_versions()
                .expect("versions de TLS")
                .with_root_certificates(racines)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// Ouvre la connexion (résolution, TCP, TLS, passage en WebSocket), en `attente` au plus.
pub fn connect(url: &str, attente: Duration) -> io::Result<Ws> {
    let fin = Instant::now() + attente;
    // (v508) Un dépôt joint par iroh (`iroh:` et son nœud en hexadécimal, `depot_serveur`) :
    // par un tunnel de cette machine, depuis un nœud anonyme (`minelib_p2p::depot_tunnel`) ;
    // ni lui ni ce relais ne voient l'adresse IP de l'autre.
    if let Some(hex) = url.strip_prefix("iroh:") {
        let mut noeud = [0u8; 32];
        let lu = hex.len() == 64
            && hex.is_ascii()
            && noeud
                .iter_mut()
                .enumerate()
                .all(|(i, b)| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).map(|v| *b = v).is_ok());
        if !lu {
            return Err(autre("nœud de dépôt illisible"));
        }
        let at = minelib_p2p::depot_tunnel(noeud, attente).map_err(|e| autre(e.to_string()))?;
        let reste = fin.saturating_duration_since(Instant::now()).max(Duration::from_millis(500));
        return connect(&format!("ws://{at}"), reste);
    }
    let (tls, hote, port, chemin) = decoupe(url)?;
    let adresse = (hote.as_str(), port)
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| autre("hôte introuvable"))?;
    let reste = |fin: Instant| fin.saturating_duration_since(Instant::now()).max(Duration::from_millis(50));
    let sock = TcpStream::connect_timeout(&adresse, reste(fin))?;
    sock.set_nodelay(true)?;
    sock.set_read_timeout(Some(reste(fin)))?;
    sock.set_write_timeout(Some(attente))?;
    let flux: Box<dyn Flux> = if tls {
        let nom = rustls::pki_types::ServerName::try_from(hote.clone()).map_err(|_| autre("nom d'hôte refusé"))?;
        let client = rustls::ClientConnection::new(tls_config(), nom).map_err(|e| autre(e.to_string()))?;
        Box::new(rustls::StreamOwned::new(client, sock.try_clone()?))
    } else {
        Box::new(sock.try_clone()?)
    };
    let mut ws = Ws { flux, sock, recu: Vec::new(), morceaux: Vec::new() };
    let mut cle = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut cle);
    let cle = base64::engine::general_purpose::STANDARD.encode(cle);
    let qui = if port == 443 || port == 80 { hote.clone() } else { format!("{hote}:{port}") };
    write!(
        ws.flux,
        "GET {chemin} HTTP/1.1\r\nHost: {qui}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {cle}\r\nSec-WebSocket-Version: 13\r\nUser-Agent: minelib-relais\r\n\r\n"
    )?;
    ws.flux.flush()?;
    // Réponse : « 101 », et la preuve que le serveur a bien lu notre clé.
    let entete = loop {
        if let Some(i) = ws.recu.windows(4).position(|w| w == b"\r\n\r\n") {
            let e = String::from_utf8_lossy(&ws.recu[..i]).to_string();
            ws.recu.drain(..i + 4);
            break e;
        }
        if ws.recu.len() > 16 * 1024 || Instant::now() >= fin {
            return Err(autre("pas de réponse WebSocket"));
        }
        ws.lit()?;
    };
    let mut lignes = entete.split("\r\n");
    if !lignes.next().is_some_and(|l| l.split(' ').nth(1) == Some("101")) {
        return Err(autre(format!("refus : {}", entete.lines().next().unwrap_or("").chars().take(60).collect::<String>())));
    }
    let attendu = base64::engine::general_purpose::STANDARD
        .encode(Sha1::digest(format!("{cle}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
    if !lignes.any(|l| {
        l.split_once(':')
            .is_some_and(|(n, v)| n.eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == attendu)
    }) {
        return Err(autre("réponse WebSocket fausse"));
    }
    Ok(ws)
}

impl Ws {
    fn lit(&mut self) -> io::Result<()> {
        let mut tampon = [0u8; 8192];
        let n = self.flux.read(&mut tampon)?;
        if n == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "connexion fermée"));
        }
        self.recu.extend_from_slice(&tampon[..n]);
        Ok(())
    }

    fn trame(&mut self, code: u8, donnees: &[u8]) -> io::Result<()> {
        let mut t = vec![0x80 | code];
        match donnees.len() {
            n if n < 126 => t.push(0x80 | n as u8),
            n if n < 65536 => {
                t.push(0x80 | 126);
                t.extend((n as u16).to_be_bytes());
            }
            n => {
                t.push(0x80 | 127);
                t.extend((n as u64).to_be_bytes());
            }
        }
        // Un client masque toujours ce qu'il envoie.
        let mut masque = [0u8; 4];
        rand::rngs::OsRng.fill_bytes(&mut masque);
        t.extend(masque);
        t.extend(donnees.iter().enumerate().map(|(i, b)| b ^ masque[i % 4]));
        self.flux.write_all(&t)?;
        self.flux.flush()
    }

    /// Envoie un message de texte.
    pub fn send(&mut self, texte: &str) -> io::Result<()> {
        self.trame(1, texte.as_bytes())
    }

    /// Une trame complète du tampon : (fin de message ?, code, données).
    fn prend(&mut self) -> io::Result<Option<(bool, u8, Vec<u8>)>> {
        if self.recu.len() < 2 {
            return Ok(None);
        }
        let (b0, b1) = (self.recu[0], self.recu[1]);
        let masque = b1 & 0x80 != 0;
        let (mut debut, taille) = match b1 & 0x7f {
            126 => {
                if self.recu.len() < 4 {
                    return Ok(None);
                }
                (4, u16::from_be_bytes([self.recu[2], self.recu[3]]) as usize)
            }
            127 => {
                if self.recu.len() < 10 {
                    return Ok(None);
                }
                let n = u64::from_be_bytes(self.recu[2..10].try_into().unwrap());
                (10, usize::try_from(n).unwrap_or(usize::MAX))
            }
            n => (2, n as usize),
        };
        if taille > MESSAGE_MAX {
            return Err(autre("message trop gros"));
        }
        let cle = if masque {
            if self.recu.len() < debut + 4 {
                return Ok(None);
            }
            let k = [self.recu[debut], self.recu[debut + 1], self.recu[debut + 2], self.recu[debut + 3]];
            debut += 4;
            Some(k)
        } else {
            None
        };
        if self.recu.len() < debut + taille {
            return Ok(None);
        }
        let mut donnees: Vec<u8> = self.recu[debut..debut + taille].to_vec();
        if let Some(k) = cle {
            for (i, b) in donnees.iter_mut().enumerate() {
                *b ^= k[i % 4];
            }
        }
        self.recu.drain(..debut + taille);
        Ok(Some((b0 & 0x80 != 0, b0 & 0x0f, donnees)))
    }

    /// Le prochain message de texte, ou `None` si rien n'est venu avant `fin`.
    pub fn recv(&mut self, fin: Instant) -> io::Result<Option<String>> {
        loop {
            while let Some((dernier, code, donnees)) = self.prend()? {
                match code {
                    8 => return Err(io::Error::new(io::ErrorKind::ConnectionAborted, "fermé par le relais")),
                    9 => self.trame(10, &donnees)?,
                    10 => {}
                    0 | 1 | 2 => {
                        if self.morceaux.len() + donnees.len() > MESSAGE_MAX {
                            return Err(autre("message trop gros"));
                        }
                        self.morceaux.extend(donnees);
                        if dernier {
                            let m = std::mem::take(&mut self.morceaux);
                            if let Ok(t) = String::from_utf8(m) {
                                return Ok(Some(t));
                            }
                        }
                    }
                    _ => return Err(autre("trame inconnue")),
                }
            }
            let reste = fin.saturating_duration_since(Instant::now());
            if reste.is_zero() {
                return Ok(None);
            }
            self.sock.set_read_timeout(Some(reste.max(Duration::from_millis(10))))?;
            match self.lit() {
                Ok(()) => {}
                Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => return Ok(None),
                Err(e) => return Err(e),
            }
        }
    }

    /// Raccroche proprement (sans attendre la réponse).
    pub fn close(mut self) {
        let _ = self.trame(8, &1000u16.to_be_bytes());
        let _ = self.sock.shutdown(std::net::Shutdown::Both);
    }
}

/// (Essais) Un faux relais Nostr, en `ws://` sur cette machine : il garde les événements
/// remplaçables (un par auteur et par étiquette `d`), les rend à qui les demande par `#d`, et
/// peut refuser d'écrire ou tout oublier. (Compilé toujours : les essais de bout en bout, dans
/// `tests/`, s'en servent aussi.)
#[doc(hidden)]
pub mod faux {
    use super::*;
    use minelib_net::nostr::{self, Event};
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::Mutex;

    #[derive(Default)]
    pub struct Etat {
        pub gardes: HashMap<(String, String), Event>,
        /// Refuse les dépôts avec cette raison.
        pub refuse: Option<String>,
        /// Dépôts et lectures vus.
        pub depots: usize,
        pub lectures: usize,
        /// Ne suit pas les demandes d'effacement : les garde comme des objets (comme un
        /// gardien sur dix, au vrai).
        pub sourd: bool,
        /// (v493) Met ce temps (ms) à répondre à chaque dépôt et à chaque demande : un
        /// gardien lent.
        pub lent_ms: u64,
    }

    pub struct Faux {
        pub url: String,
        pub etat: Arc<Mutex<Etat>>,
    }

    fn lit_trame(s: &mut TcpStream) -> io::Result<(u8, Vec<u8>)> {
        let mut h = [0u8; 2];
        s.read_exact(&mut h)?;
        let mut n = (h[1] & 0x7f) as usize;
        if n == 126 {
            let mut b = [0u8; 2];
            s.read_exact(&mut b)?;
            n = u16::from_be_bytes(b) as usize;
        } else if n == 127 {
            let mut b = [0u8; 8];
            s.read_exact(&mut b)?;
            n = u64::from_be_bytes(b) as usize;
        }
        let mut k = [0u8; 4];
        s.read_exact(&mut k)?;
        let mut d = vec![0u8; n];
        s.read_exact(&mut d)?;
        for (i, b) in d.iter_mut().enumerate() {
            *b ^= k[i % 4];
        }
        Ok((h[0] & 0x0f, d))
    }

    fn ecrit(s: &mut TcpStream, texte: &str) -> io::Result<()> {
        let d = texte.as_bytes();
        let mut t = vec![0x81];
        if d.len() < 126 {
            t.push(d.len() as u8);
        } else if d.len() < 65536 {
            t.push(126);
            t.extend((d.len() as u16).to_be_bytes());
        } else {
            t.push(127);
            t.extend((d.len() as u64).to_be_bytes());
        }
        t.extend(d);
        s.write_all(&t)
    }

    fn sert(mut s: TcpStream, etat: Arc<Mutex<Etat>>) -> io::Result<()> {
        let mut entete = Vec::new();
        let mut b = [0u8; 1];
        while !entete.ends_with(b"\r\n\r\n") {
            s.read_exact(&mut b)?;
            entete.push(b[0]);
        }
        let texte = String::from_utf8_lossy(&entete).to_string();
        let cle = texte
            .lines()
            .find_map(|l| l.strip_prefix("Sec-WebSocket-Key: "))
            .unwrap_or("")
            .trim()
            .to_string();
        let accepte = base64::engine::general_purpose::STANDARD
            .encode(Sha1::digest(format!("{cle}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
        write!(s, "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accepte}\r\n\r\n")?;
        loop {
            let (code, d) = lit_trame(&mut s)?;
            if code == 8 {
                return Ok(());
            }
            let Ok(serde_json::Value::Array(a)) = serde_json::from_slice::<serde_json::Value>(&d) else {
                continue;
            };
            let lent = etat.lock().unwrap().lent_ms;
            if lent > 0 && matches!(a.first().and_then(|v| v.as_str()), Some("EVENT" | "REQ")) {
                std::thread::sleep(std::time::Duration::from_millis(lent));
            }
            match a.first().and_then(|v| v.as_str()) {
                Some("EVENT") => {
                    let Ok(ev) = serde_json::from_value::<Event>(a[1].clone()) else { continue };
                    let mut e = etat.lock().unwrap();
                    e.depots += 1;
                    let rep = if let Some(r) = e.refuse.clone() {
                        (false, r)
                    } else if !nostr::verify(&ev) {
                        (false, "invalid: bad signature".to_string())
                    } else if ev.kind == nostr::KIND_DELETE && e.sourd {
                        e.gardes.insert((ev.pubkey.clone(), format!("effacement {}", ev.id)), ev.clone());
                        (true, String::new())
                    } else if ev.kind == nostr::KIND_DELETE {
                        let auteur = ev.pubkey.clone();
                        for t in ev.tags.iter().filter(|t| t[0] == "a") {
                            if let Some(d) = t[1].rsplit(':').next() {
                                e.gardes.remove(&(auteur.clone(), d.to_string()));
                            }
                        }
                        (true, String::new())
                    } else {
                        let cle = (ev.pubkey.clone(), nostr::tag(&ev, "d").unwrap_or("").to_string());
                        if e.gardes.get(&cle).is_none_or(|v| v.created_at < ev.created_at) {
                            e.gardes.insert(cle, ev.clone());
                        }
                        (true, String::new())
                    };
                    drop(e);
                    ecrit(&mut s, &serde_json::to_string(&("OK", &ev.id, rep.0, rep.1)).unwrap())?;
                }
                Some("REQ") => {
                    let sub = a[1].as_str().unwrap_or("").to_string();
                    let voulus: Vec<String> = a[2]["#d"]
                        .as_array()
                        .map(|v| v.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                        .unwrap_or_default();
                    let trouves: Vec<Event> = {
                        let mut e = etat.lock().unwrap();
                        e.lectures += 1;
                        e.gardes
                            .values()
                            .filter(|v| v.tags.iter().any(|t| t.first().map(String::as_str) == Some("d") && t.get(1).is_some_and(|d| voulus.contains(d))))
                            .cloned()
                            .collect()
                    };
                    for ev in trouves {
                        ecrit(&mut s, &serde_json::to_string(&("EVENT", &sub, &ev)).unwrap())?;
                    }
                    ecrit(&mut s, &serde_json::to_string(&("EOSE", &sub)).unwrap())?;
                }
                _ => {}
            }
        }
    }

    pub fn lance() -> Faux {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("ws://{}", l.local_addr().unwrap());
        let etat = Arc::new(Mutex::new(Etat::default()));
        let e = etat.clone();
        std::thread::spawn(move || {
            for s in l.incoming().flatten() {
                let e = e.clone();
                std::thread::spawn(move || {
                    let _ = sert(s, e);
                });
            }
        });
        Faux { url, etat }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_net::nostr;

    #[test]
    fn addresses_are_split() {
        assert_eq!(decoupe("wss://relay.example.org").unwrap(), (true, "relay.example.org".into(), 443, "/".into()));
        assert_eq!(decoupe("ws://127.0.0.1:8080/relay").unwrap(), (false, "127.0.0.1".into(), 8080, "/relay".into()));
        assert!(decoupe("https://exemple.org").is_err());
        assert!(decoupe("wss://").is_err());
        assert!(decoupe("wss://a b/").is_err());
    }

    /// Une conversation entière avec un relais : dépôt, accusé, relecture par étiquette.
    #[test]
    fn a_relay_takes_an_event_and_gives_it_back() {
        let faux = faux::lance();
        let cle = nostr::Key::derived(b"essai ws");
        // Un contenu long : la trame dépasse 65 535 octets, tailles sur 8 octets dans les deux sens.
        let ev = cle.sign(1_795_000_000, nostr::KIND_APP, vec![vec!["d".into(), "ab".into()]], "A".repeat(70_000));
        let fin = Instant::now() + Duration::from_secs(5);
        let mut ws = connect(&faux.url, Duration::from_secs(5)).unwrap();
        ws.send(&nostr::frame_event(&ev)).unwrap();
        assert_eq!(nostr::parse(&ws.recv(fin).unwrap().unwrap()), nostr::Message::Ok(ev.id.clone(), true, String::new()));
        ws.send(&nostr::frame_req("s", &nostr::filter_d(&["ab".to_string()]))).unwrap();
        assert_eq!(nostr::parse(&ws.recv(fin).unwrap().unwrap()), nostr::Message::Event("s".into(), Box::new(ev.clone())));
        assert_eq!(nostr::parse(&ws.recv(fin).unwrap().unwrap()), nostr::Message::Eose("s".into()));
        // Plus rien : on rend la main à l'heure dite, sans erreur.
        let t = Instant::now();
        assert!(ws.recv(Instant::now() + Duration::from_millis(80)).unwrap().is_none());
        assert!(t.elapsed() < Duration::from_millis(600));
        ws.close();
        assert_eq!(faux.etat.lock().unwrap().depots, 1);
        // Personne au bout : une erreur, vite.
        assert!(connect("ws://127.0.0.1:1", Duration::from_millis(500)).is_err());
    }
}
