//! Chat vocal chiffré de bout en bout.
//!
//! Chaque joueur a une paire de clés X25519 pour la session et chiffre sa voix avec une clé
//! à lui (ChaCha20-Poly1305), qu'il ne donne qu'à ceux qui doivent l'entendre (coéquipiers
//! en FPS, joueurs proches en construction), scellée pour chacun avec sa clé publique. Le
//! relais, l'hôte et les garants ne transportent que des octets illisibles. Quand un
//! auditeur ne doit plus entendre (changement d'équipe, il s'éloigne), la clé change.
//!
//! Le son : 16 000 échantillons par seconde, mono, paquets de 20 ms compressés en ADPCM
//! IMA (4 bits par échantillon, codec écrit ici).

use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use hkdf::Hkdf;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::Sha256;
use x25519_dalek::{EphemeralSecret, PublicKey, StaticSecret};

pub const RATE: u32 = 16_000;
/// Échantillons par paquet (20 ms).
pub const FRAME: usize = 320;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum VoiceMsg {
    /// Ma clé publique de session.
    Hello { pubkey: [u8; 32] },
    /// Ma clé de voix (époque `epoch`), scellée pour le destinataire.
    Key { epoch: u32, sealed: Vec<u8> },
    /// Un paquet de voix chiffré.
    Frame { epoch: u32, seq: u32, ct: Vec<u8> },
    /// Construction (v137) : ma clé publique de session, signée par la clé de mon compte,
    /// avec le certificat de cette clé (signé par le relais du monde). Un relais qui
    /// transmet (relais de région, tenu par un joueur) ne peut pas y mettre la sienne pour
    /// écouter.
    Signed {
        pubkey: [u8; 32],
        cert: crate::sovereign::Cert,
        sig: Vec<u8>,
    },
    /// (v137) Redonne-moi ton bonjour, et ta clé de voix si tu parles : un message s'est
    /// perdu en route (je reçois tes paquets sans pouvoir les lire, ou je dois te parler sans
    /// avoir ta clé publique).
    Ask,
    /// (v388) Mon micro (l'objet, en construction) : en main ou non, allumé ou non, et son
    /// volume (0 à `MIC_STEPS`). Allumé, les haut-parleurs proches de moi diffusent ma voix ;
    /// les autres voient le micro dans ma main, son voyant vert ou rouge. Redit tant que je le
    /// tiens (un jeu d'avant ne lit pas ce message : il l'ignore, et m'entend comme avant).
    Mic { held: bool, on: bool, step: u8 },
    /// (v476) FPS : mon nœud de voix (`minelib_p2p::voix`, anonyme : seulement les serveurs
    /// relais d'iroh), dit à mes coéquipiers par le relais. Ma voix leur part de là, de joueur
    /// à joueur, plus par la connexion de l'hôte. Qui l'a dit comprend aussi `Light`. Un jeu
    /// d'avant ne lit pas ce message : il m'entend comme avant, par le relais.
    Node { id: [u8; 32] },
    /// (v476) Un paquet de voix plus léger, chiffré comme `Frame` : 40 ms de son à 8 000
    /// échantillons par seconde (`encode_light`), deux fois moins d'octets et de paquets.
    /// Seulement à qui a dit `Node`.
    Light { epoch: u32, seq: u32, ct: Vec<u8> },
}

/// (v388) Crans du volume d'un micro (`VoiceMsg::Mic::step`) : 10 % chacun.
pub const MIC_STEPS: u8 = 10;

fn hello_bytes(room: u64, pubkey: &[u8; 32]) -> Vec<u8> {
    let mut m = b"minelib/voix/bonjour/v1".to_vec();
    m.extend(room.to_le_bytes());
    m.extend(pubkey);
    m
}

/// Bonjour signé par la clé du compte `key`, dont `cert` est le certificat dans le monde
/// `room`.
pub fn signed_hello(
    key: &ed25519_dalek::SigningKey,
    cert: crate::sovereign::Cert,
    room: u64,
    pubkey: [u8; 32],
) -> VoiceMsg {
    use ed25519_dalek::Signer;
    let sig = key.sign(&hello_bytes(room, &pubkey)).to_bytes().to_vec();
    VoiceMsg::Signed { pubkey, cert, sig }
}

/// Clé publique de session annoncée par `who` dans un bonjour signé, si le certificat est
/// celui de `who` dans le monde `room` (signé par le relais du monde `root`, pas périmé) et
/// la signature celle de sa clé ; sinon `None` (un bonjour non signé aussi).
pub fn check_hello(msg: &VoiceMsg, who: &str, root: &[u8; 32], room: u64) -> Option<[u8; 32]> {
    use ed25519_dalek::Verifier;
    let VoiceMsg::Signed { pubkey, cert, sig } = msg else {
        return None;
    };
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let root = ed25519_dalek::VerifyingKey::from_bytes(root).ok()?;
    if !cert.pseudo.eq_ignore_ascii_case(who) || cert.expires < now || !cert.valid(&root, room) {
        return None;
    }
    let key = ed25519_dalek::VerifyingKey::from_bytes(&cert.key).ok()?;
    let sig = ed25519_dalek::Signature::from_slice(sig).ok()?;
    key.verify(&hello_bytes(room, pubkey), &sig).ok()?;
    Some(*pubkey)
}

/// Clés de session d'un joueur.
pub struct Identity {
    secret: StaticSecret,
    pub public: [u8; 32],
}

impl Default for Identity {
    fn default() -> Self {
        Self::new()
    }
}

impl Identity {
    pub fn new() -> Self {
        let secret = StaticSecret::random_from_rng(rand::rngs::OsRng);
        let public = PublicKey::from(&secret).to_bytes();
        Self { secret, public }
    }

    /// Ouvre une clé de voix scellée pour soi.
    pub fn open(&self, sealed: &[u8]) -> Option<[u8; 32]> {
        if sealed.len() < 32 {
            return None;
        }
        let eph: [u8; 32] = sealed[..32].try_into().ok()?;
        let shared = self.secret.diffie_hellman(&PublicKey::from(eph));
        let key = seal_key(shared.as_bytes(), &eph, &self.public);
        let c = ChaCha20Poly1305::new(Key::from_slice(&key));
        let out = c.decrypt(Nonce::from_slice(&[0; 12]), &sealed[32..]).ok()?;
        out.try_into().ok()
    }
}

fn seal_key(shared: &[u8], eph: &[u8; 32], to: &[u8; 32]) -> [u8; 32] {
    let h = Hkdf::<Sha256>::new(Some(b"minelib/voix/scelle"), shared);
    let mut info = eph.to_vec();
    info.extend_from_slice(to);
    let mut k = [0u8; 32];
    h.expand(&info, &mut k).expect("hkdf");
    k
}

/// Scelle `voice_key` pour la clé publique `to` (seul son détenteur peut l'ouvrir).
pub fn seal(to: &[u8; 32], voice_key: &[u8; 32]) -> Vec<u8> {
    let eph = EphemeralSecret::random_from_rng(rand::rngs::OsRng);
    let eph_pub = PublicKey::from(&eph).to_bytes();
    let shared = eph.diffie_hellman(&PublicKey::from(*to));
    let key = seal_key(shared.as_bytes(), &eph_pub, to);
    let c = ChaCha20Poly1305::new(Key::from_slice(&key));
    let ct = c
        .encrypt(Nonce::from_slice(&[0; 12]), voice_key.as_slice())
        .expect("chiffrement");
    let mut out = eph_pub.to_vec();
    out.extend(ct);
    out
}

pub fn new_voice_key() -> [u8; 32] {
    let mut k = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut k);
    k
}

fn nonce(epoch: u32, seq: u32) -> [u8; 12] {
    let mut n = [0u8; 12];
    n[..4].copy_from_slice(&epoch.to_le_bytes());
    n[4..8].copy_from_slice(&seq.to_le_bytes());
    n
}

pub fn encrypt(key: &[u8; 32], epoch: u32, seq: u32, plain: &[u8]) -> Vec<u8> {
    ChaCha20Poly1305::new(Key::from_slice(key))
        .encrypt(Nonce::from_slice(&nonce(epoch, seq)), plain)
        .unwrap_or_default()
}

pub fn decrypt(key: &[u8; 32], epoch: u32, seq: u32, ct: &[u8]) -> Option<Vec<u8>> {
    ChaCha20Poly1305::new(Key::from_slice(key))
        .decrypt(Nonce::from_slice(&nonce(epoch, seq)), ct)
        .ok()
}

// ------------------------------------------------------------------ ADPCM IMA

const STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

fn step(code: u8, pred: &mut i32, index: &mut i32) {
    let s = STEPS[*index as usize];
    let mut diff = s >> 3;
    if code & 4 != 0 {
        diff += s;
    }
    if code & 2 != 0 {
        diff += s >> 1;
    }
    if code & 1 != 0 {
        diff += s >> 2;
    }
    if code & 8 != 0 {
        *pred -= diff;
    } else {
        *pred += diff;
    }
    *pred = (*pred).clamp(-32768, 32767);
    *index = (*index + INDEX[code as usize]).clamp(0, 88);
}

/// Compresse un paquet (en-tête : prédiction et pas de départ, puis 4 bits par échantillon).
pub fn encode(samples: &[i16]) -> Vec<u8> {
    let mut pred = samples.first().copied().unwrap_or(0) as i32;
    let mut index = 0i32;
    // Pas de départ adapté à la première différence.
    if samples.len() > 1 {
        let d = (samples[1] as i32 - pred).abs();
        while index < 88 && STEPS[index as usize] < d {
            index += 1;
        }
    }
    let mut out = Vec::with_capacity(3 + samples.len() / 2);
    out.extend_from_slice(&(pred as i16).to_le_bytes());
    out.push(index as u8);
    let mut byte = 0u8;
    for (i, &s) in samples.iter().enumerate() {
        let st = STEPS[index as usize];
        let mut diff = s as i32 - pred;
        let mut code = 0u8;
        if diff < 0 {
            code = 8;
            diff = -diff;
        }
        if diff >= st {
            code |= 4;
            diff -= st;
        }
        if diff >= st >> 1 {
            code |= 2;
            diff -= st >> 1;
        }
        if diff >= st >> 2 {
            code |= 1;
        }
        step(code, &mut pred, &mut index);
        if i % 2 == 0 {
            byte = code;
        } else {
            out.push(byte | (code << 4));
        }
    }
    if samples.len() % 2 == 1 {
        out.push(byte);
    }
    out
}

pub fn decode(data: &[u8], count: usize) -> Vec<i16> {
    if data.len() < 3 {
        return Vec::new();
    }
    let mut pred = i16::from_le_bytes([data[0], data[1]]) as i32;
    let mut index = (data[2] as i32).clamp(0, 88);
    let mut out = Vec::with_capacity(count);
    for &b in &data[3..] {
        for code in [b & 0x0f, b >> 4] {
            if out.len() >= count {
                break;
            }
            step(code, &mut pred, &mut index);
            out.push(pred as i16);
        }
    }
    out
}

// ------------------------------------------------------------------ (v476) Son plus léger

/// Échantillons (à `RATE`) d'un paquet léger : 40 ms.
pub const LIGHT: usize = 640;

/// (v476) Un paquet léger : `LIGHT` échantillons à 16 kHz (moins : complété de silence),
/// ramenés à 8 kHz (passe-bas en demi-bande, puis un sur deux) et compressés en ADPCM : 163
/// octets pour 40 ms (le son d'un téléphone : la voix reste claire, les aigus partent).
pub fn encode_light(samples: &[i16]) -> Vec<u8> {
    let at = |i: isize| -> i32 {
        if i < 0 {
            0
        } else {
            samples.get(i as usize).copied().map_or(0, i32::from)
        }
    };
    // Passe-bas [-1, 0, 9, 16, 9, 0, -1] / 32 : la moitié à 4 kHz, presque rien au-delà de
    // 6 (pas de repliement), presque tout en dessous de 3,4.
    let half: Vec<i16> = (0..LIGHT as isize / 2)
        .map(|j| {
            let i = 2 * j;
            let v = 16 * at(i) + 9 * (at(i - 1) + at(i + 1)) - (at(i - 3) + at(i + 3));
            (v / 32).clamp(-32768, 32767) as i16
        })
        .collect();
    encode(&half)
}

/// (v476) Un paquet léger rendu à 16 kHz : `LIGHT` échantillons (vide si le paquet est
/// mauvais).
pub fn decode_light(data: &[u8]) -> Vec<i16> {
    let half = decode(data, LIGHT / 2);
    if half.len() < LIGHT / 2 {
        return Vec::new();
    }
    let mut out = Vec::with_capacity(LIGHT);
    for (i, &s) in half.iter().enumerate() {
        out.push(s);
        let next = half.get(i + 1).copied().unwrap_or(s);
        out.push(((i32::from(s) + i32::from(next)) / 2) as i16);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_intended_listener_opens_the_voice_key() {
        let alice = Identity::new();
        let eve = Identity::new();
        let k = new_voice_key();
        let sealed = seal(&alice.public, &k);
        assert_eq!(alice.open(&sealed), Some(k));
        assert_eq!(
            eve.open(&sealed),
            None,
            "le relais ou le garant ne peut pas l'ouvrir"
        );
        let ct = encrypt(&k, 3, 7, b"bonjour");
        assert_eq!(decrypt(&k, 3, 7, &ct).as_deref(), Some(&b"bonjour"[..]));
        assert!(decrypt(&k, 3, 8, &ct).is_none());
    }

    #[test]
    fn adpcm_keeps_a_voice_like_signal() {
        let s: Vec<i16> = (0..FRAME)
            .map(|i| {
                let t = i as f32 / RATE as f32;
                ((t * 440.0 * std::f32::consts::TAU).sin() * 8000.0
                    + (t * 1250.0 * std::f32::consts::TAU).sin() * 3000.0) as i16
            })
            .collect();
        let enc = encode(&s);
        assert_eq!(enc.len(), 3 + FRAME / 2, "4 bits par échantillon");
        let dec = decode(&enc, FRAME);
        let err: f64 = s
            .iter()
            .zip(&dec)
            .map(|(a, b)| (*a as f64 - *b as f64).powi(2))
            .sum::<f64>()
            / FRAME as f64;
        let sig: f64 = s.iter().map(|a| (*a as f64).powi(2)).sum::<f64>() / FRAME as f64;
        let snr = 10.0 * (sig / err.max(1.0)).log10();
        assert!(snr > 15.0, "rapport signal/bruit {snr:.1} dB");
    }

    /// (v476) Le son léger : 163 octets pour 40 ms (deux fois moins que deux paquets de 20 ms
    /// à 16 kHz : 326), une voix (440 et 1 250 Hz) gardée, un sifflement au-dessus de 6 kHz
    /// presque effacé (pas de repliement en un son grave), le silence reste le silence.
    #[test]
    fn the_light_sound_keeps_a_voice_in_half_the_bytes() {
        let tone = |f: &[(f32, f32)]| -> Vec<i16> {
            (0..LIGHT)
                .map(|i| {
                    let t = i as f32 / RATE as f32;
                    f.iter()
                        .map(|(hz, a)| (t * hz * std::f32::consts::TAU).sin() * a)
                        .sum::<f32>() as i16
                })
                .collect()
        };
        let power = |s: &[i16]| s.iter().map(|a| (*a as f64).powi(2)).sum::<f64>() / s.len() as f64;
        let voice = tone(&[(440.0, 8000.0), (1250.0, 3000.0)]);
        let enc = encode_light(&voice);
        assert_eq!(enc.len(), 163);
        let dec = decode_light(&enc);
        assert_eq!(dec.len(), LIGHT);
        // (Les bords du paquet mis à part : le filtre y voit du silence.)
        let err: Vec<i16> = voice[8..LIGHT - 8]
            .iter()
            .zip(&dec[8..LIGHT - 8])
            .map(|(a, b)| (i32::from(*a) - i32::from(*b)).clamp(-32768, 32767) as i16)
            .collect();
        let snr = 10.0 * (power(&voice[8..LIGHT - 8]) / power(&err).max(1.0)).log10();
        assert!(snr > 10.0, "rapport signal/bruit {snr:.1} dB");
        let hiss = tone(&[(7000.0, 8000.0)]);
        let left = power(&decode_light(&encode_light(&hiss))) / power(&hiss);
        assert!(left < 0.02, "sifflement gardé : {left:.3}");
        assert!(decode_light(&encode_light(&[0; LIGHT]))
            .iter()
            .all(|s| s.abs() < 64));
        // Court : complété de silence ; mauvais : rien.
        assert_eq!(decode_light(&encode_light(&voice[..100])).len(), LIGHT);
        assert!(decode_light(&[1, 2]).is_empty());
    }
}
