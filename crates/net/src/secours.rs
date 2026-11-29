//! (Secours) La clé de secours d'un compte : donnée par le jeu quand le joueur active la
//! double authentification, et de nouveau quand il en demande une autre (code de la double
//! authentification à l'appui) : la nouvelle remplace l'ancienne.
//!
//! Elle sert à deux choses :
//!
//! 1. **Retrouver son compte partout.** Elle ouvre sa sauvegarde de secours, rangée au dépôt
//!    (`depot::SECOURS`) : son pseudo et la clé de son compte. Sur un relais qui ne connaît
//!    pas le compte, le jeu l'y inscrit avec cette clé et un nouveau mot de passe.
//! 2. **Un mot de passe oublié, un téléphone perdu.** Sur un relais qui connaît le compte et
//!    sa clé de secours (`Request::RecoverySet`), elle donne un nouveau mot de passe, et retire
//!    la double authentification (`Request::AccountRecover`). Elle ne sert qu'une fois.
//!
//! 120 bits tirés au hasard : sans elle, on ne trouve ni n'ouvre la sauvegarde, et aucun
//! essai de mot de passe n'y mène (la sauvegarde d'avant, gardée par le mot de passe, était
//! devinable hors ligne). Le relais ne la voit jamais : seulement la clé publique qu'on en
//! tire (`signature`), et l'adresse de la sauvegarde.

use ed25519_dalek::SigningKey;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::depot;

/// Octets tirés au hasard (120 bits : 24 signes).
pub const OCTETS: usize = 15;
/// Signes écrits (Crockford : ni I, ni L, ni O, ni U, qui se confondent).
const SIGNES: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// Une clé de secours.
#[derive(Clone, PartialEq, Eq)]
pub struct Secours([u8; OCTETS]);

impl std::fmt::Debug for Secours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // (Jamais écrite dans un journal.)
        f.write_str("Secours(…)")
    }
}

/// Ce que contient la sauvegarde de secours.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct Sauvegarde {
    pub pseudo: String,
    /// La clé privée du compte (sa graine Ed25519).
    pub graine: [u8; 32],
}

impl Secours {
    /// Une nouvelle clé, tirée au hasard.
    pub fn nouvelle() -> Self {
        use rand::RngCore;
        let mut b = [0u8; OCTETS];
        rand::rngs::OsRng.fill_bytes(&mut b);
        Self(b)
    }

    /// (Essais.)
    #[doc(hidden)]
    pub fn de(b: [u8; OCTETS]) -> Self {
        Self(b)
    }

    /// Lit une clé tapée : majuscules ou minuscules, avec ou sans tirets ni espaces ; I et L
    /// pour 1, O pour 0. `None` si elle n'a pas ses 24 signes.
    pub fn lire(texte: &str) -> Option<Self> {
        let mut bits: u32 = 0;
        let mut n = 0u32;
        let mut out = Vec::with_capacity(OCTETS);
        let mut signes = 0;
        for c in texte.chars() {
            if c.is_whitespace() || c == '-' || c == '.' {
                continue;
            }
            let c = match c.to_ascii_uppercase() {
                'I' | 'L' => '1',
                'O' => '0',
                c => c,
            };
            let v = SIGNES.iter().position(|&s| s as char == c)? as u32;
            bits = (bits << 5) | v;
            n += 5;
            signes += 1;
            if n >= 8 {
                n -= 8;
                out.push((bits >> n) as u8);
                bits &= (1 << n) - 1;
            }
        }
        if signes != OCTETS * 8 / 5 {
            return None;
        }
        out.try_into().ok().map(Self)
    }

    /// La clé à écrire : six groupes de quatre signes.
    pub fn texte(&self) -> String {
        let mut s = String::new();
        let (mut bits, mut n) = (0u32, 0u32);
        for &b in &self.0 {
            bits = (bits << 8) | u32::from(b);
            n += 8;
            while n >= 5 {
                n -= 5;
                s.push(SIGNES[((bits >> n) & 31) as usize] as char);
            }
            bits &= (1 << n) - 1;
        }
        s.as_bytes()
            .chunks(4)
            .map(|g| String::from_utf8_lossy(g).into_owned())
            .collect::<Vec<_>>()
            .join("-")
    }

    fn secret(&self) -> [u8; 32] {
        let mut h = Sha256::new();
        h.update(b"minelib/secours/v1");
        h.update(self.0);
        h.finalize().into()
    }

    /// L'adresse de la sauvegarde de secours au dépôt.
    pub fn adresse(&self) -> [u8; 32] {
        depot::adresse(depot::SECOURS, &self.secret())
    }

    /// La clé qui la scelle.
    pub fn cle(&self) -> [u8; 32] {
        depot::cle(depot::SECOURS, &self.secret())
    }

    /// La clé qui signe pour elle auprès d'un relais (`Request::AccountRecover`) : le relais
    /// n'en garde que la clé publique.
    pub fn signature(&self) -> SigningKey {
        let mut h = Sha256::new();
        h.update(b"minelib/secours/signe/v1");
        h.update(self.secret());
        SigningKey::from_bytes(&h.finalize().into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une clé se relit telle qu'elle s'écrit, aussi tapée en minuscules, sans tirets, avec
    /// un O pour un 0 ou un l pour un 1 ; une clé à qui il manque un signe ne se lit pas.
    #[test]
    fn a_recovery_key_reads_back_as_written_even_typed_loosely() {
        for _ in 0..50 {
            let k = Secours::nouvelle();
            let t = k.texte();
            assert_eq!(t.len(), 24 + 5, "{t}");
            assert_eq!(Secours::lire(&t), Some(k.clone()));
            let loose = t.replace('-', " ").to_lowercase().replace('0', "o").replace('1', "l");
            assert_eq!(Secours::lire(&loose), Some(k.clone()));
            assert_eq!(Secours::lire(&t[..t.len() - 1]), None);
            assert_eq!(Secours::lire(&format!("{t}A")), None);
        }
        assert_eq!(Secours::lire("UUUU-UUUU-UUUU-UUUU-UUUU-UUUU"), None, "U n'est pas un signe");
        let k = Secours::de([0xA5; OCTETS]);
        // Adresse, clé et signature : tirées de la clé, et différentes entre elles.
        assert_ne!(k.adresse(), k.cle());
        assert_eq!(k.adresse(), Secours::de([0xA5; OCTETS]).adresse());
        assert_ne!(k.adresse(), Secours::de([0xA4; OCTETS]).adresse());
        assert_eq!(format!("{k:?}"), "Secours(…)");
    }
}
