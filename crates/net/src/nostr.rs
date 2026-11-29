//! Objets signés au format de Nostr (NIP-01), pour le dépôt (`depot`).
//!
//! Un relais Nostr garde de petits objets signés (« événements ») et les rend à qui les
//! demande. Le jeu ne s'en sert que comme d'une étagère : ce qu'il y pose est déjà scellé
//! (`depot::sceller`), le relais Nostr n'y lit rien. Ici, seulement la forme : l'empreinte
//! d'un événement, sa signature (BIP-340, sur secp256k1 : ce n'est pas la courbe des clés
//! de compte), et les quelques messages échangés avec un relais.
//!
//! Vérifié contre de vrais événements signés par `nostr-tools` (voir les essais), et le
//! 28 novembre 2026 sur 421 relais publics (`claude/stockage-essais-resultats.md`).

use k256::schnorr::{Signature, SigningKey, VerifyingKey};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::crypto::{hex, unhex};

/// Données d'une application, remplaçables : un seul objet par (auteur, étiquette `d`).
pub const KIND_APP: u32 = 30078;
/// Demande d'effacement (NIP-09).
pub const KIND_DELETE: u32 = 5;

/// Un événement, tel qu'il voyage.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Event {
    pub id: String,
    pub pubkey: String,
    pub created_at: u64,
    pub kind: u32,
    pub tags: Vec<Vec<String>>,
    pub content: String,
    pub sig: String,
}

/// Empreinte d'un événement : SHA-256 de `[0, auteur, date, genre, étiquettes, contenu]`
/// écrit en JSON sans espace (les échappements sont ceux de `JSON.stringify`, que suivent
/// les relais ; nos événements n'ont de toute façon que des chiffres, de l'hexadécimal et
/// du base64).
pub fn id_of(pubkey: &str, created_at: u64, kind: u32, tags: &[Vec<String>], content: &str) -> [u8; 32] {
    let text = serde_json::to_string(&(0u8, pubkey, created_at, kind, tags, content))
        .expect("écriture JSON");
    Sha256::digest(text.as_bytes()).into()
}

/// Clé de signature d'événements.
pub struct Key(SigningKey);

impl Key {
    /// Clé tirée d'une graine : toujours la même pour la même graine. (Une graine sur 2^128
    /// ne donne pas une clé valide : on la hache encore.)
    pub fn derived(seed: &[u8]) -> Key {
        let mut h: [u8; 32] = Sha256::digest(seed).into();
        loop {
            if let Ok(k) = SigningKey::from_bytes(&h) {
                return Key(k);
            }
            h = Sha256::digest(h).into();
        }
    }

    /// Clé publique (32 octets en hexadécimal) : l'auteur des événements.
    pub fn public(&self) -> String {
        hex(&self.0.verifying_key().to_bytes())
    }

    /// Signe un événement.
    pub fn sign(&self, created_at: u64, kind: u32, tags: Vec<Vec<String>>, content: String) -> Event {
        let pubkey = self.public();
        let id = id_of(&pubkey, created_at, kind, &tags, &content);
        let mut aux = [0u8; 32];
        rand::rngs::OsRng.fill_bytes(&mut aux);
        let sig = self.0.sign_raw(&id, &aux).expect("signature");
        Event {
            id: hex(&id),
            pubkey,
            created_at,
            kind,
            tags,
            content,
            sig: hex(&sig.to_bytes()),
        }
    }
}

/// L'événement est bien celui que dit son empreinte, signé par son auteur.
pub fn verify(ev: &Event) -> bool {
    let id = id_of(&ev.pubkey, ev.created_at, ev.kind, &ev.tags, &ev.content);
    if hex(&id) != ev.id {
        return false;
    }
    let (Some(pk), Some(sig)) = (unhex(&ev.pubkey), unhex(&ev.sig)) else {
        return false;
    };
    let (Ok(pk), Ok(sig)) = (VerifyingKey::from_bytes(&pk), Signature::try_from(sig.as_slice()))
    else {
        return false;
    };
    pk.verify_raw(&id, &sig).is_ok()
}

/// Première valeur d'une étiquette.
pub fn tag<'a>(ev: &'a Event, name: &str) -> Option<&'a str> {
    ev.tags
        .iter()
        .find(|t| t.first().map(String::as_str) == Some(name))
        .and_then(|t| t.get(1))
        .map(String::as_str)
}

/// Demande d'effacement de nos objets sous les étiquettes `d` données (NIP-09 : étiquettes
/// `a`). Elle porte aussi ces étiquettes `d` : qui cherche ces objets (`filter_d`) trouve la
/// demande avec eux, même chez un gardien qui ne l'a pas suivie.
pub fn deletion(key: &Key, now_s: u64, d: &[String]) -> Event {
    let author = key.public();
    let mut tags: Vec<Vec<String>> = d
        .iter()
        .map(|d| vec!["a".to_string(), format!("{KIND_APP}:{author}:{d}")])
        .collect();
    tags.extend(d.iter().map(|d| vec!["d".to_string(), d.clone()]));
    tags.push(vec!["k".to_string(), KIND_APP.to_string()]);
    key.sign(now_s, KIND_DELETE, tags, String::new())
}

/// Cette demande d'effacement (vérifiée) vise-t-elle l'objet `d` de son propre auteur ?
pub fn deletes(ev: &Event, d: &str) -> bool {
    let want = format!("{KIND_APP}:{}:{d}", ev.pubkey);
    ev.kind == KIND_DELETE
        && ev.tags.iter().any(|t| t.first().map(String::as_str) == Some("a") && t.get(1) == Some(&want))
        && verify(ev)
}

// ───────────────────────────── Messages échangés avec un relais ─────────────────────────────

/// `["EVENT", …]` : dépose un événement.
pub fn frame_event(ev: &Event) -> String {
    serde_json::to_string(&("EVENT", ev)).expect("écriture JSON")
}

/// `["REQ", abonnement, filtre]` : demande les événements gardés qui passent le filtre.
pub fn frame_req(sub: &str, filter: &serde_json::Value) -> String {
    serde_json::to_string(&("REQ", sub, filter)).expect("écriture JSON")
}

/// `["CLOSE", abonnement]`.
pub fn frame_close(sub: &str) -> String {
    serde_json::to_string(&("CLOSE", sub)).expect("écriture JSON")
}

/// Filtre : les objets d'application rangés sous ces étiquettes `d`, quel qu'en soit l'auteur,
/// et les demandes d'effacement qui les visent (`deletion`).
pub fn filter_d(d: &[String]) -> serde_json::Value {
    serde_json::json!({ "kinds": [KIND_APP, KIND_DELETE], "#d": d, "limit": 16 * d.len().max(1) })
}

/// Ce que dit un relais.
#[derive(Debug, PartialEq, Eq)]
pub enum Message {
    /// Un événement gardé, pour l'abonnement nommé.
    Event(String, Box<Event>),
    /// Réponse à un dépôt : empreinte, accepté ou non, raison.
    Ok(String, bool, String),
    /// Fin des événements gardés pour cet abonnement.
    Eose(String),
    /// Abonnement refermé par le relais, avec sa raison.
    Closed(String, String),
    Notice(String),
    /// Le relais demande une authentification (NIP-42) : on ne la fait pas.
    Auth(String),
    Other,
}

/// Lit un message de relais. Tout ce qui n'a pas la forme attendue est `Other`.
pub fn parse(text: &str) -> Message {
    let Ok(serde_json::Value::Array(a)) = serde_json::from_str::<serde_json::Value>(text) else {
        return Message::Other;
    };
    let s = |i: usize| a.get(i).and_then(|v| v.as_str()).unwrap_or("").to_string();
    match a.first().and_then(|v| v.as_str()) {
        Some("EVENT") => match a.get(2).cloned().map(serde_json::from_value::<Event>) {
            Some(Ok(ev)) => Message::Event(s(1), Box::new(ev)),
            _ => Message::Other,
        },
        Some("OK") => Message::Ok(s(1), a.get(2).and_then(|v| v.as_bool()).unwrap_or(false), s(3)),
        Some("EOSE") => Message::Eose(s(1)),
        Some("CLOSED") => Message::Closed(s(1), s(2)),
        Some("NOTICE") => Message::Notice(s(1)),
        Some("AUTH") => Message::Auth(s(1)),
        _ => Message::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Clé 3 : la première des clés d'essai de BIP-340.
    fn key3() -> Key {
        let mut b = [0u8; 32];
        b[31] = 3;
        Key(SigningKey::from_bytes(&b).unwrap())
    }

    const VRAI: &str = r#"{"kind":30078,"created_at":1795880000,"tags":[["d","00ff"],["expiration","1795890000"]],"content":"bWluZWxpYg==","pubkey":"f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9","id":"ac9440cb0e844a6ae0885dbcbf3b3a6be1ccbaf3e412284765a5c789a394007f","sig":"bf624dbf41c47c496af34cf22d20aa404522ae80cbfd27741b3d7efdbe1af13553bff916ff2fb8c384994d8b7d1856357b960dae7f2280d70d88a9cd1a2bab85"}"#;

    /// Un événement signé par `nostr-tools` (le client de référence en JavaScript) a chez
    /// nous la même empreinte, et sa signature passe : c'est la même écriture que les relais.
    #[test]
    fn a_real_event_has_the_same_id_and_a_valid_signature() {
        let ev: Event = serde_json::from_str(VRAI).unwrap();
        assert_eq!(key3().public(), ev.pubkey);
        assert_eq!(hex(&id_of(&ev.pubkey, ev.created_at, ev.kind, &ev.tags, &ev.content)), ev.id);
        assert!(verify(&ev));
        // Un octet changé : refusé.
        let mut bad = ev.clone();
        bad.content.push('A');
        assert!(!verify(&bad));
        let mut bad = ev.clone();
        bad.sig.replace_range(0..2, "00");
        assert!(!verify(&bad));
    }

    /// Guillemets, antislash, retours à la ligne, caractères de contrôle, accents : même
    /// empreinte que `JSON.stringify`.
    #[test]
    fn special_characters_are_written_like_the_reference_client() {
        let tags = vec![
            vec!["t".to_string(), "a\"b\\c".to_string()],
            vec!["x".to_string(), "ligne\n2\t\u{1}é😀".to_string()],
        ];
        let content = "guillemet \" antislash \\ retour\r\n tab\t ctrl\u{7} é 😀 \u{2028} fin";
        let id = id_of(&key3().public(), 1_700_000_000, 1, &tags, content);
        assert_eq!(hex(&id), "c7a9654979c4a77c24f9bdad2fa2552558899df651a4cc9940217a58ea273a18");
    }

    #[test]
    fn what_we_sign_is_accepted_and_a_derived_key_is_stable() {
        let k = Key::derived(b"graine");
        assert_eq!(k.public(), Key::derived(b"graine").public());
        assert_ne!(k.public(), Key::derived(b"autre").public());
        let ev = k.sign(1_795_880_000, KIND_APP, vec![vec!["d".into(), "ab".into()]], "Zm9v".into());
        assert!(verify(&ev));
        assert_eq!(tag(&ev, "d"), Some("ab"));
        assert_eq!(tag(&ev, "e"), None);
        let del = deletion(&k, 1_795_880_100, &["ab".to_string()]);
        assert!(verify(&del));
        assert_eq!(tag(&del, "a"), Some(format!("30078:{}:ab", k.public()).as_str()));
    }

    #[test]
    fn relay_messages_are_read() {
        let ev: Event = serde_json::from_str(VRAI).unwrap();
        assert_eq!(parse(&format!(r#"["EVENT","s",{VRAI}]"#)), Message::Event("s".into(), Box::new(ev.clone())));
        assert_eq!(
            parse(r#"["OK","ab",false,"blocked: not on white-list"]"#),
            Message::Ok("ab".into(), false, "blocked: not on white-list".into())
        );
        assert_eq!(parse(r#"["EOSE","s"]"#), Message::Eose("s".into()));
        assert_eq!(parse(r#"["CLOSED","s","auth-required: x"]"#), Message::Closed("s".into(), "auth-required: x".into()));
        assert_eq!(parse(r#"["AUTH","defi"]"#), Message::Auth("defi".into()));
        assert_eq!(parse("pas du json"), Message::Other);
        assert_eq!(parse(r#"["EVENT","s",{"id":3}]"#), Message::Other);
        // Ce qu'on envoie se relit.
        let f = frame_event(&ev);
        assert!(f.starts_with(r#"["EVENT",{"#));
        let req = frame_req("s", &filter_d(&["00ff".to_string()]));
        assert!(req.contains(r##""#d":["00ff"]"##) && req.contains("30078"));
        assert_eq!(frame_close("s"), r#"["CLOSE","s"]"#);
    }
}
