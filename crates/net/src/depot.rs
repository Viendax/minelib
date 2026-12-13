//! Dépôt : garder les données du jeu chez d'autres, sans qu'ils puissent les lire, et savoir
//! à qui se fier. La méthode complète est dans `claude/fiabilite-stockage.md`.
//!
//! Ce module ne parle à personne : il dit **quoi** poser (une fiche signée puis scellée),
//! **sous quelle adresse**, et **chez qui** (catalogue, jauges, règle des copies). C'est le
//! relais qui pose et relit (`minelib_relay::depot`) : le jeu ne se connecte jamais lui-même
//! à un service tenu par un inconnu (`Service::direct`).
//!
//! Les règles, reprises de `fiabilite` (relais) et adaptées à une donnée qui doit durer :
//!
//! 1. **Deux portes avant toute mesure.** *Scellé* : ce qui sort est signé par son auteur
//!    puis chiffré, et ramené à une taille ronde ; celui qui garde ne voit qu'une adresse et
//!    du bruit, et ne peut rien forger. *Permis* : le service accepte cet usage sans compte.
//!    Une troisième pour ce qui touche une personne : *Effaçable*.
//! 2. **Un dépôt est suivi dans le temps.** Accepté et relu aussitôt, puis encore là à des
//!    échéances fixées d'avance (`ECHEANCES`). Chaque étape est un essai à deux issues.
//! 3. **Une proportion a un intervalle** (Wilson, 95 %), et on classe sur sa borne basse.
//! 4. **Une préférence demande une preuve** : intervalles disjoints à la même échéance.
//! 5. **Le nombre de copies se calcule** : assez pour que la chance de tout perdre entre deux
//!    redépôts passe sous `PERTE_TOLEREE`, en ne comptant que des gardiens indépendants
//!    (pas le même hébergeur, pas plus de la moitié dans un même pays).
//! 6. **Les vieux essais s'effacent** (`DEMI_VIE`).

use std::cmp::Ordering;

use anyhow::{anyhow, Result};
use base64::Engine as _;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{crypto, nostr};

// ───────────────────────────── Ce qu'on pose ─────────────────────────────

/// Dernier skin d'un joueur. Lisible par qui connaît la clé publique du joueur.
pub const SKIN: u8 = 1;
/// Ce qui suit un joueur d'un relais à l'autre (ses amis). Même lecture.
pub const FICHE: u8 = 2;
// (3 : la sauvegarde gardée par le mot de passe, jamais publiée, remplacée par `SECOURS`.)
/// Droits donnés par le propriétaire du jeu (qui peut certifier une carte), signés par une
/// de ses clés (`proto::OWNER_KEYS`).
pub const DROITS: u8 = 4;
/// Minutes de jeu sur cartes certifiées d'un joueur, attestées par un relais.
pub const TEMPS: u8 = 5;
/// Sauvegarde de secours d'un compte (son pseudo et sa clé), sous une adresse et une clé
/// tirées de sa clé de secours (`secours`) : sans elle, on ne la trouve ni ne l'ouvre.
pub const SECOURS: u8 = 6;
/// (v432) Tête d'une version d'un monde public endormi : ses morceaux, sa version et celle
/// d'avant, le relais qui l'a servie. Lisible par qui connaît le relais du monde et sa clé.
pub const MONDE: u8 = 7;
/// (v432) Un morceau d'une copie de monde (30 Kio au plus).
pub const MORCEAU: u8 = 8;
/// (v432) Bail d'un monde ouvert : « ce monde est ouvert sur ce relais jusqu'à telle heure ».
pub const PRIS: u8 = 9;
/// (v442) Les cartes FPS certifiées par un compte qui en a le droit (leur signature et leur
/// nom), signées par la clé de ce compte : tout relais les retrouve, même quand le PC de
/// celui qui certifie est éteint. Lisible par qui connaît sa clé publique.
pub const CERTIFS: u8 = 10;
/// (v442) Tête de la copie d'une carte FPS certifiée : ses morceaux (`MORCEAU`). Lisible par
/// qui connaît la signature de la carte ; la carte ne compte que si ses octets ont cette
/// signature, quel que soit le relais qui l'a posée.
pub const CARTE: u8 = 11;
/// (v442) Les mondes publics d'un relais (leur clé, leur nom, leur créateur), signés par ce
/// relais : ils restent dans la liste des autres joueurs quand il est éteint, même si leurs
/// PC n'ont jamais été allumés en même temps. Lisible par qui connaît la clé du relais.
pub const ANNUAIRE: u8 = 12;
/// (v446) Une partie FPS qui attend des joueurs sur un relais (« la file commune ») : la carte,
/// combien attendent, depuis quand, et le relais où la rejoindre. Signé par ce relais, à une
/// adresse tirée de la signature de la carte : tout relais dont un joueur cherche une partie
/// sur cette carte le lit, sans connaître les autres relais. Lisible par qui connaît la
/// signature de la carte. Il vit peu (`ATTENTE_VIE_S`) et il est refait tant que la partie
/// attend. Rien sur les joueurs : ni pseudo, ni adresse.
pub const ATTENTE: u8 = 13;
/// (v446) Durée de vie d'un avis d'attente (secondes), et tous les combien il est refait.
pub const ATTENTE_VIE_S: u64 = 300;
pub const ATTENTE_REFAIRE_S: u64 = 120;
/// (v522) La double authentification d'un compte (`Double`) : allumée ou non, depuis quand, et
/// l'empreinte de son secret (`double_empreinte`, jamais le secret), signées par le compte.
/// Lisible par qui connaît sa clé publique : tout relais qui garde une copie du compte sait
/// qu'elle doit y être, et reconnaît le secret qu'on lui apporte. Posé chez des gardiens que
/// tous choisissent de la même façon (`double_gardiens`), où chaque relais le relit.
pub const DOUBLE: u8 = 14;
/// (v522) Le secret de la double authentification d'un compte (`SecretDouble`), sous une
/// adresse et une clé tirées de la clé privée du compte (`double_secret_sujet`) : seuls les
/// appareils qui ouvrent son coffre le retrouvent, pour l'apporter à un relais qui ne l'a pas.
pub const DOUBLE_SECRET: u8 = 15;

/// Ce genre touche une personne : il doit pouvoir s'effacer.
pub fn personnel(genre: u8) -> bool {
    matches!(genre, SKIN | FICHE | TEMPS | SECOURS | DOUBLE | DOUBLE_SECRET)
}

/// Tailles rondes d'un objet scellé : celui qui garde ne peut pas deviner le genre à la
/// taille. La plus grande tient, en base64, dans un événement que 401 relais Nostr publics
/// sur 421 ont accepté le 28 novembre 2026.
pub const TAILLES: [usize; 7] = [512, 1024, 2048, 4096, 8192, 16384, 32768];
/// Nonce (24) et sceau (16) du chiffrement, longueur (4).
const ENVELOPPE: usize = 24 + 16 + 4;
/// Durée de vie la plus longue d'un objet (400 jours) : au-delà il s'efface seul chez ceux
/// qui suivent cette règle. Un compte qui ne revient pas pendant treize mois ne laisse rien.
pub const VIE_MAX_S: u64 = 400 * 86_400;
/// Un objet vivant est redéposé tous les sept jours.
pub const REFAIRE_S: u64 = 7 * 86_400;

/// Adresse d'un objet : ce que voit celui qui garde.
pub fn adresse(genre: u8, sujet: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/depot/adresse/v1");
    h.update([genre]);
    h.update(sujet);
    h.finalize().into()
}

/// Clé qui scelle un objet.
pub fn cle(genre: u8, secret: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/depot/cle/v1");
    h.update([genre]);
    h.update(secret);
    h.finalize().into()
}

/// Clé de signature des événements Nostr d'un déposant, pour un genre : tirée d'un secret
/// que lui seul a (la clé privée du compte, du relais ou du propriétaire). Personne d'autre
/// ne peut remplacer ni effacer son objet chez un relais Nostr.
pub fn cle_nostr(genre: u8, secret: &[u8]) -> nostr::Key {
    nostr::Key::derived(&[b"minelib/depot/nostr/v1".as_slice(), &[genre], secret].concat())
}

/// Le contenu signé d'un objet.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Fiche {
    pub genre: u8,
    /// Clé publique (Ed25519) de celui qui signe : le compte, ou le relais pour `TEMPS`.
    pub auteur: [u8; 32],
    /// Numéro de version : les secondes depuis 1970 au moment d'écrire, toujours plus grand
    /// que le précédent. Le plus grand gagne.
    pub serie: u64,
    /// Fin de vie (secondes depuis 1970).
    pub expire: u64,
    pub corps: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct Signee {
    fiche: Fiche,
    signature: Vec<u8>,
}

fn a_signer(f: &Fiche) -> Vec<u8> {
    let mut m = b"minelib/depot/signe/v1".to_vec();
    m.extend(postcard::to_allocvec(f).expect("écriture"));
    m
}

/// Signe une fiche puis la scelle. `None` si elle est trop grosse.
pub fn sceller(cle: &[u8; 32], auteur: &SigningKey, genre: u8, serie: u64, expire: u64, corps: Vec<u8>) -> Option<Vec<u8>> {
    let fiche = Fiche { genre, auteur: auteur.verifying_key().to_bytes(), serie, expire, corps };
    let signature = auteur.sign(&a_signer(&fiche)).to_bytes().to_vec();
    let clair = postcard::to_allocvec(&Signee { fiche, signature }).ok()?;
    let taille = *TAILLES.iter().find(|t| **t >= clair.len() + ENVELOPPE)?;
    let mut plein = (clair.len() as u32).to_le_bytes().to_vec();
    plein.extend(&clair);
    plein.resize(taille - 24 - 16, 0);
    Some(crypto::seal(cle, &plein))
}

/// Ouvre un objet scellé et vérifie la signature de son auteur. Qui est cet auteur, et si
/// c'est le bon genre, reste à vérifier par celui qui lit (`Fiche::auteur`, `Fiche::genre`).
pub fn ouvrir(cle: &[u8; 32], scelle: &[u8]) -> Result<Fiche> {
    if !TAILLES.contains(&scelle.len()) {
        return Err(anyhow!("taille inattendue"));
    }
    let plein = crypto::open(cle, scelle)?;
    let n = u32::from_le_bytes(plein.get(..4).ok_or_else(|| anyhow!("vide"))?.try_into()?) as usize;
    let clair = plein.get(4..4 + n).ok_or_else(|| anyhow!("longueur fausse"))?;
    let s: Signee = postcard::from_bytes(clair).map_err(|_| anyhow!("fiche illisible"))?;
    let key = VerifyingKey::from_bytes(&s.fiche.auteur).map_err(|_| anyhow!("auteur illisible"))?;
    let sig = Signature::from_slice(&s.signature).map_err(|_| anyhow!("signature illisible"))?;
    key.verify(&a_signer(&s.fiche), &sig).map_err(|_| anyhow!("signature fausse"))?;
    Ok(s.fiche)
}

/// L'objet scellé, emballé pour voyager et être gardé : un événement Nostr remplaçable
/// (un seul par adresse et par déposant), qui s'efface seul à `expire`.
pub fn evenement(key: &nostr::Key, adresse: &[u8; 32], scelle: &[u8], serie: u64, expire: u64) -> nostr::Event {
    key.sign(
        serie,
        nostr::KIND_APP,
        vec![
            vec!["d".to_string(), crypto::hex(adresse)],
            vec!["expiration".to_string(), expire.to_string()],
        ],
        base64::engine::general_purpose::STANDARD.encode(scelle),
    )
}

/// Ce qu'un événement de dépôt porte, s'il en a la forme : adresse, objet scellé, série,
/// fin de vie. La signature de l'événement est vérifiée.
pub struct Colis {
    pub adresse: [u8; 32],
    pub scelle: Vec<u8>,
    pub serie: u64,
    pub expire: u64,
}

pub fn colis(ev: &nostr::Event) -> Option<Colis> {
    if ev.kind != nostr::KIND_APP || ev.tags.len() > 4 {
        return None;
    }
    let adresse: [u8; 32] = crypto::unhex(nostr::tag(ev, "d")?)?.try_into().ok()?;
    let expire: u64 = nostr::tag(ev, "expiration")?.parse().ok()?;
    if ev.content.len() > TAILLES[TAILLES.len() - 1] * 4 / 3 + 4 {
        return None;
    }
    let scelle = base64::engine::general_purpose::STANDARD.decode(&ev.content).ok()?;
    if !TAILLES.contains(&scelle.len()) || !nostr::verify(ev) {
        return None;
    }
    Some(Colis { adresse, scelle, serie: ev.created_at, expire })
}

/// (v442) Au plus tant de cartes dans la liste d'un compte qui certifie (`CERTIFS`).
pub const CERTIFS_MAX: usize = 64;

/// (v442) Une liste signée lue : sa série, et ses lignes (une clé ou une signature, et un nom).
pub type ListeSignee = (u64, Vec<([u8; 32], String)>);

/// (v442) La liste (des clés ou des signatures, chacune avec un nom) que `qui` a signée et
/// rangée à son adresse publique de ce genre (`DROITS` : les comptes à qui il donne le droit de
/// certifier ; `CERTIFS` : les cartes qu'il certifie), parmi ces événements : la plus récente
/// (la série la plus haute) qui s'ouvre, signée par lui, pas périmée à `now`. Rend sa série et
/// la liste.
pub fn liste_signee<'a>(
    genre: u8,
    qui: &[u8; 32],
    now: u64,
    evenements: impl Iterator<Item = &'a nostr::Event>,
) -> Option<ListeSignee> {
    let (adresse, cle) = (adresse(genre, qui), cle(genre, qui));
    evenements
        .filter_map(|ev| {
            let c = colis(ev)?;
            if c.adresse != adresse || c.expire <= now {
                return None;
            }
            let f = ouvrir(&cle, &c.scelle).ok()?;
            if f.auteur != *qui || f.genre != genre || f.serie != c.serie || f.expire != c.expire {
                return None;
            }
            let mut l: Vec<([u8; 32], String)> = postcard::from_bytes(&f.corps).ok()?;
            l.truncate(CERTIFS_MAX);
            for (_, nom) in &mut l {
                *nom = nom.chars().filter(|c| !c.is_control()).take(48).collect();
            }
            Some((f.serie, l))
        })
        .max_by_key(|(serie, _)| *serie)
}

/// (v442) La liste des cartes certifiées par `qui` (signature et nom de chacune) parmi ces
/// événements (JSON, tels que les rend `Response::Depot`) : voir `liste_signee`.
pub fn certifs_lues<'a>(
    qui: &[u8; 32],
    now: u64,
    evenements: impl Iterator<Item = &'a str>,
) -> Option<ListeSignee> {
    let evs: Vec<nostr::Event> = evenements.filter_map(|e| serde_json::from_str(e).ok()).collect();
    liste_signee(CERTIFS, qui, now, evs.iter())
}

// ───────────────── (v522) La double authentification d'un compte, partout ─────────────────

/// (v522) Ce qu'un compte dit de sa double authentification (`DOUBLE`) : « je dois pas pouvoir
/// finir sur une map sans jamais avoir rentré le 2fa du compte s'il en a un » (Viendax, 13
/// décembre 2026). Chaque relais garde sa propre copie d'un compte ; cet avis dit à tous ceux
/// qui en ont une sans la double authentification qu'elle y manque.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Double {
    /// Allumée.
    pub on: bool,
    /// Depuis quand (secondes depuis 1970) : allumée, ou retirée.
    pub depuis: u64,
    /// L'empreinte de son secret (`double_empreinte`) ; des zéros quand elle est retirée.
    pub empreinte: [u8; 32],
}

/// (v522) L'empreinte du secret de la double authentification de ce compte : ce qu'un relais
/// compare au secret qu'on lui apporte. Le secret (20 octets tirés au hasard) ne s'en retrouve
/// pas.
pub fn double_empreinte(compte: &[u8; 32], secret: &[u8]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/depot/double/v1");
    h.update(compte);
    h.update(secret);
    h.finalize().into()
}

/// (v522) L'avis le plus récent (la série la plus haute) que `compte` a signé et rangé à son
/// adresse `DOUBLE`, parmi ces événements (JSON) : sa série et ce qu'il dit. Pas périmé à `now`.
pub fn double_lu<'a>(compte: &[u8; 32], now: u64, evenements: impl Iterator<Item = &'a str>) -> Option<(u64, Double)> {
    let (adresse, cle) = (adresse(DOUBLE, compte), cle(DOUBLE, compte));
    evenements
        .filter_map(|e| {
            let ev: nostr::Event = serde_json::from_str(e).ok()?;
            let c = colis(&ev)?;
            if c.adresse != adresse || c.expire <= now {
                return None;
            }
            let f = ouvrir(&cle, &c.scelle).ok()?;
            if f.auteur != *compte || f.genre != DOUBLE || f.serie != c.serie || f.expire != c.expire {
                return None;
            }
            Some((f.serie, postcard::from_bytes::<Double>(&f.corps).ok()?))
        })
        .max_by_key(|(serie, _)| *serie)
}

/// (v522) Combien de gardiens gardent l'avis `DOUBLE` d'un compte (`double_gardiens`).
pub const DOUBLE_COPIES: usize = 5;

/// (v522) Les gardiens de l'avis `DOUBLE` rangé à cette adresse, les mêmes pour tous : le relais
/// qui le pose et ceux qui le relisent à la connexion du compte. Les gardiens connus d'avance
/// (`points_tous`), rangés par une empreinte de l'adresse et de leur URL, puis `choisir` : des
/// indépendants (jamais deux dépôts). Ailleurs, chaque relais choisit selon ses propres
/// mesures : deux relais ne regardent pas forcément au même endroit.
pub fn double_gardiens(adresse: &[u8; 32]) -> Vec<Point> {
    double_gardiens_parmi(&points_tous(), adresse)
}

/// (v522) `double_gardiens` parmi ces gardiens-là (ceux d'un relais : les connus d'avance, sauf
/// réglage ou essai).
pub fn double_gardiens_parmi(points: &[Point], adresse: &[u8; 32]) -> Vec<Point> {
    let mut ranges: Vec<([u8; 32], &Point)> = points
        .iter()
        .map(|p| {
            let mut h = Sha256::new();
            h.update(b"minelib/depot/double-gardiens/v1");
            h.update(adresse);
            h.update(p.url.as_bytes());
            (h.finalize().into(), p)
        })
        .collect();
    ranges.sort_by_key(|a| a.0);
    let ordre: Vec<&Point> = ranges.into_iter().map(|(_, p)| p).collect();
    choisir(&ordre, DOUBLE_COPIES).into_iter().copied().collect()
}

/// (v522) Ce que garde l'objet `DOUBLE_SECRET` d'un compte.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct SecretDouble {
    pub secret: Vec<u8>,
    /// Depuis quand ce secret est celui du compte.
    pub depuis: u64,
}

/// (v522) Le sujet de l'objet `DOUBLE_SECRET` d'un compte, tiré de sa clé privée : son adresse
/// et sa clé s'en tirent (`adresse`, `cle`), et personne d'autre ne les connaît.
pub fn double_secret_sujet(cle_privee: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/depot/double-secret/v1");
    h.update(cle_privee);
    h.finalize().into()
}

/// (v522) Le secret le plus récent que `compte` a rangé sous ce sujet (`double_secret_sujet`),
/// parmi ces événements (JSON), signé par lui, pas périmé à `now`.
pub fn double_secret_lu<'a>(
    compte: &[u8; 32],
    sujet: &[u8; 32],
    now: u64,
    evenements: impl Iterator<Item = &'a str>,
) -> Option<SecretDouble> {
    let (adresse, cle) = (adresse(DOUBLE_SECRET, sujet), cle(DOUBLE_SECRET, sujet));
    evenements
        .filter_map(|e| {
            let ev: nostr::Event = serde_json::from_str(e).ok()?;
            let c = colis(&ev)?;
            if c.adresse != adresse || c.expire <= now {
                return None;
            }
            let f = ouvrir(&cle, &c.scelle).ok()?;
            if f.auteur != *compte || f.genre != DOUBLE_SECRET || f.serie != c.serie || f.expire != c.expire {
                return None;
            }
            Some((f.serie, postcard::from_bytes::<SecretDouble>(&f.corps).ok()?))
        })
        .max_by_key(|(serie, _)| *serie)
        .map(|(_, s)| s)
}

/// (v446) Avis d'attente d'une partie FPS (`ATTENTE`) : ce que le relais `home` (sa clé de
/// canal ; `node`, son nœud, pour le joindre par un tunnel) dit de sa partie `room` qui attend
/// des joueurs sur une carte. `created` : l'heure d'ouverture de la partie (secondes), qui
/// décide laquelle garde sa place quand deux relais attendent sur la même carte (la plus
/// ancienne). `waiting` à zéro : la partie n'attend plus (commencée, fermée). `locked` : un
/// lobby y joue ensemble, elle ne se déplace pas.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Avis {
    pub home: [u8; 32],
    pub node: [u8; 32],
    pub name: String,
    pub room: u64,
    pub map: String,
    pub players: u8,
    pub waiting: u8,
    pub version: u32,
    pub created: u64,
    pub locked: bool,
    /// (v505) La famille de la partie (`proto::FAMILLE_*`) : on n'y envoie que ceux de cette
    /// famille. À la fin : un relais d'avant lit l'avis d'un relais de la v505 sans la voir ;
    /// l'avis d'un relais d'avant ne se lit pas ici (sa partie mélange les familles : on n'y
    /// envoie personne).
    pub famille: u8,
}

impl Avis {
    /// Laquelle de deux parties en attente garde sa place : celle où un lobby joue ensemble,
    /// puis la plus ancienne, puis la plus petite clé de relais, puis le plus petit numéro.
    /// L'ordre ne dépend que de ce que les avis disent : deux relais qui lisent les mêmes avis
    /// décident pareil, et il ne change pas pendant que des joueurs se déplacent.
    pub fn rang(&self) -> (bool, u64, [u8; 32], u64) {
        (!self.locked, self.created, self.home, self.room)
    }
}

/// (v446) Adresse des avis d'attente d'une carte.
pub fn avis_adresse(map_sig: &[u8; 32]) -> [u8; 32] {
    adresse(ATTENTE, map_sig)
}

/// (v446) L'avis signé par le relais (`signer`, sa clé de signature ; `seed`, son secret, pour
/// sa clé Nostr), prêt à poser : l'événement.
pub fn avis_evenement(signer: &SigningKey, seed: &[u8; 32], map_sig: &[u8; 32], a: &Avis, now: u64) -> Option<nostr::Event> {
    let expire = now + ATTENTE_VIE_S;
    let scelle = sceller(&cle(ATTENTE, map_sig), signer, ATTENTE, now, expire, postcard::to_allocvec(a).ok()?)?;
    Some(evenement(&cle_nostr(ATTENTE, seed), &avis_adresse(map_sig), &scelle, now, expire))
}

/// (v446) L'avis d'attente que porte cet événement pour cette carte, s'il en porte un qui
/// tient debout et qui n'est pas périmé à `now` : l'avis, la clé de signature qui l'a signé,
/// et sa série (l'heure où il a été écrit).
pub fn avis_lu(map_sig: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<(Avis, [u8; 32], u64)> {
    let c = colis(ev)?;
    if c.adresse != avis_adresse(map_sig) || c.expire <= now || c.expire > now + 2 * ATTENTE_VIE_S {
        return None;
    }
    let f = ouvrir(&cle(ATTENTE, map_sig), &c.scelle).ok()?;
    if f.genre != ATTENTE || f.serie != c.serie || f.expire != c.expire || f.serie > now + 120 {
        return None;
    }
    let mut a: Avis = postcard::from_bytes(&f.corps).ok()?;
    // Une heure d'ouverture dans le futur, ou plus de joueurs que de places : pas un avis.
    if a.created > now + 120 || a.waiting > a.players || u16::from(a.players) > crate::proto::FPS_MAX_PLAYERS {
        return None;
    }
    a.name.truncate(a.name.char_indices().nth(48).map_or(a.name.len(), |(i, _)| i));
    a.map.truncate(a.map.char_indices().nth(48).map_or(a.map.len(), |(i, _)| i));
    Some((a, f.auteur, f.serie))
}

// ───────────────────────────── Mesurer : tenue d'un gardien ─────────────────────────────

/// Échéances auxquelles on revient voir un dépôt : une heure, un jour, sept jours (le temps
/// entre deux redépôts : celle qui compte), trente jours (pour savoir).
pub const ECHEANCES: [u64; 4] = [3_600, 86_400, 7 * 86_400, 30 * 86_400];
/// L'échéance qui décide : celle du redépôt.
pub const DECIDE: usize = 2;
/// En dessous, une part ne décide de rien.
pub const MIN_ESSAIS: f32 = 10.0;
/// Essais après lesquels un essai ne pèse plus que moitié.
pub const DEMI_VIE: f32 = 200.0;
/// Chance tolérée de perdre toutes les copies d'un objet entre deux redépôts.
pub const PERTE_TOLEREE: f32 = 1e-3;
/// (v493) Peu de copies (trois à six avant, selon la tenue des gardiens) : « pense aussi à ne
/// pas sauvegarder sur 1000 serveurs la même information, 2 suffit (pour les joueurs aussi) ; si
/// une sauvegarde tombe tu recopies sur un autre serveur directement (regarde que les deux
/// serveurs ne soient pas situés dans le même datacenter en priorité) » (Viendax, 12 décembre
/// 2026). (v511) Trois, ni plus ni moins : « si t'es sûr que 2 suffit ok, mets 3 au cas où »
/// (Viendax, 12 décembre 2026, 22 h 02) : un gardien du dehors peut s'éteindre pendant que le PC
/// qui a posé (le seul qui recopie) est éteint lui aussi. Ce qui tient la promesse : le relais
/// revoit ses copies toutes les `VEILLE_S`, et recopie aussitôt ailleurs celle qu'un gardien ne
/// rend plus.
pub const COPIES_MIN: usize = 3;
pub const COPIES_MAX: usize = 3;
/// (v493) Tous les combien un relais redemande à chaque gardien ce qu'il lui a confié.
pub const VEILLE_S: u64 = 6 * 3_600;
/// (v493) Chez combien de gardiens, les mieux prouvés d'abord, un relais cherche d'abord un
/// objet qu'il n'a pas (puis chez tous les autres s'il n'y est pas : (v511) trois copies
/// seulement, posées par un autre relais chez ses meilleurs à lui).
pub const CHERCHER_CHEZ: usize = 8;
/// Ce qu'on suppose d'un gardien dont on ne sait rien.
pub const A_PRIORI: f32 = 0.5;
const Z: f32 = 1.96;

/// Une part d'essais réussis, avec son intervalle.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    ok: f32,
    n: f32,
}

impl Part {
    pub fn essai(&mut self, reussi: bool) {
        let garde = 0.5f32.powf(1.0 / DEMI_VIE);
        self.ok = self.ok * garde + if reussi { 1.0 } else { 0.0 };
        self.n = self.n * garde + 1.0;
    }

    pub fn essais(&self) -> f32 {
        self.n
    }

    /// Intervalle de confiance à 95 % (Wilson). Sans essai : (0, 1).
    pub fn bornes(&self) -> (f32, f32) {
        if self.n <= 0.0 {
            return (0.0, 1.0);
        }
        let n = self.n;
        let p = (self.ok / n).clamp(0.0, 1.0);
        let z2 = Z * Z;
        let mid = p + z2 / (2.0 * n);
        let half = Z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt();
        let den = 1.0 + z2 / n;
        (((mid - half) / den).clamp(0.0, 1.0), ((mid + half) / den).clamp(0.0, 1.0))
    }
}

/// Ce qu'on a mesuré d'un gardien.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq)]
pub struct Tenue {
    /// Dépôts acceptés et relus aussitôt, identiques.
    pub depot: Part,
    /// Dépôts encore servis, identiques, à chaque échéance.
    pub tenu: [Part; 4],
}

impl Tenue {
    pub fn depose(&mut self, reussi: bool) {
        self.depot.essai(reussi);
    }

    pub fn revu(&mut self, echeance: usize, encore_la: bool) {
        if let Some(p) = self.tenu.get_mut(echeance) {
            p.essai(encore_la);
        }
    }

    /// L'échéance la plus longue, jusqu'à celle qui décide, où il y a assez d'essais.
    pub fn echeance_prouvee(&self) -> Option<usize> {
        (0..=DECIDE).rev().find(|i| self.tenu[*i].n >= MIN_ESSAIS)
    }

    /// Ce qui est prouvé : la chance qu'un objet confié soit encore là au prochain redépôt,
    /// borne basse. Dépôt réussi **et** tenu jusqu'à l'échéance. Tant que la tenue à sept
    /// jours n'a pas assez d'essais, on prend la plus longue échéance mesurée, sans dépasser
    /// l'a priori : une heure de tenue ne prouve pas une semaine.
    pub fn prouve(&self) -> f32 {
        // Peu de dépôts et aucun raté : rien ne le distingue encore d'un inconnu.
        let d = if self.depot.n < MIN_ESSAIS && self.depot.ok + 1e-3 >= self.depot.n {
            1.0
        } else {
            self.depot.bornes().0
        };
        let t = match self.echeance_prouvee() {
            Some(DECIDE) => self.tenu[DECIDE].bornes().0,
            Some(i) => self.tenu[i].bornes().0.min(A_PRIORI),
            None => A_PRIORI,
        };
        d * t
    }
}

/// `a` est prouvé meilleur gardien que `b` : intervalles disjoints à la plus longue échéance
/// que les deux ont assez mesurée ; à défaut, sur le dépôt lui-même.
pub fn prouve_meilleur(a: &Tenue, b: &Tenue) -> bool {
    for i in (0..=DECIDE).rev() {
        if a.tenu[i].n >= MIN_ESSAIS && b.tenu[i].n >= MIN_ESSAIS {
            return a.tenu[i].bornes().0 > b.tenu[i].bornes().1;
        }
    }
    a.depot.n >= MIN_ESSAIS && b.depot.n >= MIN_ESSAIS && a.depot.bornes().0 > b.depot.bornes().1
}

/// Ordre de passage : le mieux prouvé d'abord.
pub fn par_preuve(a: &Tenue, b: &Tenue) -> Ordering {
    b.prouve().partial_cmp(&a.prouve()).unwrap_or(Ordering::Equal)
}

/// Combien de copies il faut, les gardiens étant donnés du mieux prouvé au moins bien : le
/// plus petit nombre qui fait passer la chance de tout perdre sous `PERTE_TOLEREE`, entre
/// `COPIES_MIN` et `COPIES_MAX`.
pub fn copies(prouves: &[f32]) -> usize {
    let mut perte = 1.0f32;
    for (i, p) in prouves.iter().enumerate().take(COPIES_MAX) {
        perte *= 1.0 - p.clamp(0.0, 1.0);
        if i + 1 >= COPIES_MIN && perte <= PERTE_TOLEREE * 1.001 {
            return i + 1;
        }
    }
    COPIES_MAX.min(prouves.len().max(COPIES_MIN))
}

// ───────────────────────────── Catalogue : l'ordre avant toute mesure ─────────────────────────────

/// Sous quelle forme un service garde.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Forme {
    /// Nos relais.
    Relais,
    /// Petit objet signé et remplaçable (relais Nostr).
    Evenement,
    /// Fichier sous son empreinte (serveurs Blossom).
    Bloc,
    /// 1000 octets qui s'effacent seuls (relais pkarr, DHT de BitTorrent).
    Pointeur,
    /// Stockage d'objets avec un compte (Cloudflare R2).
    Objet,
    /// Écrit pour toujours (Arweave).
    Definitif,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Etat {
    /// Le jeu s'en sert.
    DansLeJeu,
    /// Écrit et essayé dans le projet, pas encore servi sur le vrai réseau par le jeu.
    Branche,
    /// Rangé et classé : il lui faut un transport à écrire, ou un compte.
    Classe,
}

/// Un service de stockage, noté une fois, avant toute mesure.
#[derive(Clone, Copy, Debug)]
pub struct Service {
    pub nom: &'static str,
    pub forme: Forme,
    /// Porte : il garde nos objets scellés tels quels (il ne réclame ni image ni texte lisible).
    pub scelle: bool,
    /// Porte : cet usage est dans ses règles.
    pub permis: bool,
    /// Porte pour ce qui touche une personne : on peut y effacer.
    pub efface: bool,
    /// Machines ou compte à nous.
    pub a_nous: bool,
    /// Engagement écrit de garder.
    pub engage: bool,
    /// Essayé par nous sur le vrai réseau (dépôt, relecture).
    pub essaye: bool,
    pub sans_compte: bool,
    /// Plus gros objet scellé qu'il prend (octets).
    pub taille_max: u32,
    pub etat: Etat,
}

impl Service {
    /// Les deux portes.
    pub fn admis(&self) -> bool {
        self.scelle && self.permis
    }

    /// Admis pour ce genre d'objet, de cette taille.
    pub fn admis_pour(&self, genre: u8, taille: usize) -> bool {
        self.admis() && (self.efface || !personnel(genre)) && taille as u64 <= self.taille_max as u64
    }

    /// Le jeu d'un joueur peut s'y connecter lui-même. Sinon c'est un relais Minelib qui y
    /// va pour lui : le gardien ne voit ni l'adresse du joueur, ni qui lit quoi.
    pub fn direct(&self) -> bool {
        self.a_nous
    }

    fn rang(&self) -> (bool, bool, bool, bool, bool) {
        (self.etat == Etat::Classe, !self.a_nous, !self.engage, !self.essaye, !self.sans_compte)
    }
}

const fn s(nom: &'static str, forme: Forme, portes: (bool, bool, bool), a_nous: bool, engage: bool, essaye: bool, sans_compte: bool, taille_max: u32, etat: Etat) -> Service {
    Service { nom, forme, scelle: portes.0, permis: portes.1, efface: portes.2, a_nous, engage, essaye, sans_compte, taille_max, etat }
}

/// Les services retenus par `claude/stockage-elimination.md`, dans l'ordre du document.
pub const KNOWN: &[Service] = &[
    s("Relais Minelib", Forme::Relais, (true, true, true), true, false, true, true, 32_768, Etat::DansLeJeu),
    s("Cloudflare R2 derrière le Worker du jeu", Forme::Objet, (true, true, true), true, true, false, false, 32_768, Etat::Classe),
    s("Relais Nostr", Forme::Evenement, (true, true, true), false, false, true, true, 32_768, Etat::Branche),
    s("Serveurs Blossom", Forme::Bloc, (true, true, true), false, false, true, true, 1 << 20, Etat::Classe),
    s("Relais pkarr", Forme::Pointeur, (true, true, false), false, false, true, true, 700, Etat::DansLeJeu),
    s("DHT de BitTorrent (BEP 44)", Forme::Pointeur, (true, true, false), false, false, true, true, 996, Etat::Classe),
    s("Arweave par Turbo", Forme::Definitif, (true, true, false), false, true, true, true, 107_520, Etat::Classe),
    s("Veilid", Forme::Evenement, (true, true, true), false, false, false, true, 32_768, Etat::Classe),
    s("Cloudflare KV", Forme::Objet, (true, true, true), true, true, false, false, 32_768, Etat::Classe),
    s("Backblaze B2", Forme::Objet, (true, true, true), true, true, false, false, 32_768, Etat::Classe),
    s("Epic Online Services", Forme::Objet, (true, true, true), false, true, false, false, 32_768, Etat::Classe),
    // Écartés à une porte : ils réclament un contenu lisible, ou cet usage les détourne.
    s("Hébergeurs de fichiers (0x0.st, catbox…)", Forme::Bloc, (true, false, true), false, false, false, true, 1 << 20, Etat::Classe),
];

/// Les services admis, dans l'ordre où on s'y fie avant d'avoir mesuré : ceux que le jeu sait
/// déjà joindre, puis à nous, engagé par écrit, essayé par nous, sans compte.
pub fn prior_order() -> Vec<&'static Service> {
    let mut v: Vec<&Service> = KNOWN.iter().filter(|s| s.admis()).collect();
    v.sort_by_key(|s| s.rang());
    v
}

/// Un gardien précis : ici un relais Nostr public.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Point {
    pub url: &'static str,
    /// Pays de la machine ; vide derrière une façade.
    pub pays: &'static str,
    /// Hébergeur : deux points du même hébergeur tombent ensemble.
    pub groupe: &'static str,
}

/// Relais Nostr de départ : ceux qui, le 28 novembre 2026, ont pris et rendu 700 octets et
/// 45 Ko d'une clé inconnue, sans compte ni paiement, ont effacé à la demande, et gardent des
/// données d'application de plus de trois ans. Un par exploitant. Ce n'est qu'un point de
/// départ : chaque relais Minelib les mesure lui-même et les reclasse (`Tenue`).
pub const POINTS: &[Point] = &[
    Point { url: "wss://nostr-relay.xbytez.io", pays: "FR", groupe: "OVH" },
    Point { url: "wss://relay.circum.space", pays: "DE", groupe: "rh-tec" },
    Point { url: "wss://nostr.hifish.org", pays: "CH", groupe: "Init7" },
    Point { url: "wss://nostr.rtvslawenia.com", pays: "DE", groupe: "Hetzner" },
    Point { url: "wss://nrl.ceskar.xyz", pays: "CZ", groupe: "Zizka" },
    Point { url: "wss://nostr.cypherpunk.today", pays: "FI", groupe: "Hetzner" },
    Point { url: "wss://relay.primal.net", pays: "", groupe: "Cloudflare" },
    Point { url: "wss://relay.nostr.net", pays: "", groupe: "Cloudflare" },
    Point { url: "wss://relay.nostr.channel", pays: "CA", groupe: "Rica" },
    Point { url: "wss://relay.paywithflash.com", pays: "GB", groupe: "DigitalOcean" },
    Point { url: "wss://nostr-relay.corb.net", pays: "US", groupe: "Ting" },
    Point { url: "wss://relay.satlantis.io", pays: "US", groupe: "Amazon" },
    Point { url: "wss://relay.lovelana.org", pays: "SG", groupe: "Constant" },
    Point { url: "wss://nostr.christiansass.de", pays: "DE", groupe: "ecotel" },
    Point { url: "wss://relay.minibolt.info", pays: "", groupe: "Cloudflare" },
    Point { url: "wss://nostr.woodpeckersnest.space", pays: "DE", groupe: "Contabo" },
];

/// (v508) Le groupe d'un dépôt (`depots.txt`) commence ainsi, suivi de son nom.
pub const GROUPE_DEPOT: &str = "dépôt ";

/// (v508) Ce groupe est-il celui d'un dépôt (une machine que n'importe qui installe) ?
pub fn est_depot(groupe: &str) -> bool {
    groupe.starts_with(GROUPE_DEPOT)
}

/// (v508) Lit une liste de dépôts (`depots.txt`) : `<adresse> <nom> [pays]` par ligne.
pub fn lire_depots(texte: &str) -> Vec<Point> {
    let mut v: Vec<Point> = Vec::new();
    for l in texte.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
        let mut parts = l.split_whitespace();
        let (Some(url), Some(nom)) = (parts.next(), parts.next()) else { continue };
        let pays = parts.next().unwrap_or("");
        let bon_iroh = url
            .strip_prefix("iroh:")
            .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()));
        if !(bon_iroh || url.starts_with("wss://")) || v.iter().any(|p| p.url == url) {
            continue;
        }
        let garde = |s: String| -> &'static str { Box::leak(s.into_boxed_str()) };
        v.push(Point {
            url: garde(url.to_string()),
            pays: garde(pays.chars().take(2).collect()),
            groupe: garde(format!("{GROUPE_DEPOT}{}", nom.chars().take(40).collect::<String>())),
        });
    }
    v
}

/// (v508) Les dépôts connus d'avance (`depots.txt`, compilé dans le jeu).
pub fn depots_connus() -> &'static [Point] {
    static D: std::sync::OnceLock<Vec<Point>> = std::sync::OnceLock::new();
    D.get_or_init(|| lire_depots(include_str!("../../../depots.txt")))
}

/// (v508) Tous les gardiens connus d'avance : les relais Nostr publics, puis les dépôts.
pub fn points_tous() -> Vec<Point> {
    let mut v = POINTS.to_vec();
    v.extend(depots_connus().iter().copied());
    v
}

/// Choisit `k` gardiens indépendants parmi `points`, donnés du préféré au moins bon : jamais
/// deux du même hébergeur, jamais plus de la moitié dans un même pays (les façades comptent
/// pour un pays). S'il n'y a pas assez d'indépendants, on complète avec les suivants plutôt
/// que de poser moins de copies. (v508) Jamais deux dépôts (`est_depot`) : « pas plus de
/// confiance qu'un joueur » (Viendax, 12 décembre 2026) ; une machine que n'importe qui
/// installe ne garde jamais seule, avec une autre du même genre, ce qu'on y pose.
pub fn choisir<'a>(points: &[&'a Point], k: usize) -> Vec<&'a Point> {
    let mut pris: Vec<&Point> = Vec::new();
    let plafond = k.div_ceil(2).max(1);
    let deux_depots = |pris: &Vec<&Point>, p: &Point| est_depot(p.groupe) && pris.iter().any(|q| est_depot(q.groupe));
    for p in points {
        if pris.len() >= k {
            break;
        }
        let meme_groupe = pris.iter().any(|q| q.groupe == p.groupe);
        let meme_pays = pris.iter().filter(|q| q.pays == p.pays).count();
        if !meme_groupe && meme_pays < plafond && !deux_depots(&pris, p) {
            pris.push(p);
        }
    }
    for p in points {
        if pris.len() >= k {
            break;
        }
        if !pris.iter().any(|q| q.url == p.url) && !deux_depots(&pris, p) {
            pris.push(p);
        }
    }
    pris
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v446) Un avis d'attente se lit par qui connaît la signature de la carte, signé par le
    /// relais qui le pose ; pas sous une autre carte, pas périmé, pas avec une heure d'ouverture
    /// dans le futur. Et l'ordre des parties ne dépend que de ce que disent les avis.
    #[test]
    fn a_waiting_notice_opens_for_its_map_and_orders_the_rooms() {
        let relais = SigningKey::from_bytes(&[7; 32]);
        let (carte, autre) = ([3u8; 32], [4u8; 32]);
        let now = 1_800_000_000;
        let a = Avis {
            home: [1; 32],
            node: [2; 32],
            name: "Relais d'un joueur".into(),
            room: 12,
            map: "Entrepôt".into(),
            players: 10,
            waiting: 1,
            version: 443,
            created: now - 40,
            locked: false,
            famille: crate::proto::FAMILLE_MANETTE,
        };
        let ev = avis_evenement(&relais, &[7; 32], &carte, &a, now).unwrap();
        let (lu, par, serie) = avis_lu(&carte, &ev, now + 5).unwrap();
        assert_eq!((lu.clone(), par, serie), (a.clone(), relais.verifying_key().to_bytes(), now));
        // Celui qui garde ne voit ni la carte, ni le relais, ni le nom.
        let json = serde_json::to_string(&ev).unwrap();
        assert!(!json.contains("Entrep") && !json.contains(&crypto::hex(&carte)) && !json.contains(&crypto::hex(&a.home)));
        // Sous une autre carte, périmé, ou écrit dans le futur : rien.
        assert!(avis_lu(&autre, &ev, now + 5).is_none());
        assert!(avis_lu(&carte, &ev, now + ATTENTE_VIE_S).is_none());
        assert!(avis_lu(&carte, &ev, now - 600).is_none());
        let futur = Avis { created: now + 3600, ..a.clone() };
        assert!(avis_lu(&carte, &avis_evenement(&relais, &[7; 32], &carte, &futur, now).unwrap(), now).is_none());
        let trop = Avis { waiting: 11, ..a.clone() };
        assert!(avis_lu(&carte, &avis_evenement(&relais, &[7; 32], &carte, &trop, now).unwrap(), now).is_none());
        // L'ordre : un lobby d'abord, puis la plus ancienne, puis la plus petite clé de relais.
        let jeune = Avis { home: [0; 32], created: now - 10, ..a.clone() };
        let lobby = Avis { locked: true, created: now, ..a.clone() };
        let jumelle = Avis { home: [0; 32], ..a.clone() };
        assert!(a.rang() < jeune.rang() && lobby.rang() < a.rang() && jumelle.rang() < a.rang());
    }

    fn compte(n: u8) -> SigningKey {
        SigningKey::from_bytes(&[n; 32])
    }

    #[test]
    fn a_sealed_record_is_round_and_only_opens_with_its_key() {
        let moi = compte(7);
        let pk = moi.verifying_key().to_bytes();
        let k = cle(SKIN, &pk);
        let skin = vec![9u8; 700];
        let scelle = sceller(&k, &moi, SKIN, 1_795_000_000, 1_800_000_000, skin.clone()).unwrap();
        // Une taille ronde : un skin et une liste d'amis de même classe ne se distinguent pas.
        assert_eq!(scelle.len(), 1024);
        let amis = sceller(&cle(FICHE, &pk), &moi, FICHE, 1, 2, vec![1u8; 650]).unwrap();
        assert_eq!(amis.len(), 1024);
        // Deux scellés du même contenu n'ont rien de commun (nonce au hasard).
        let encore = sceller(&k, &moi, SKIN, 1_795_000_000, 1_800_000_000, skin.clone()).unwrap();
        assert_ne!(scelle[..64], encore[..64]);
        let f = ouvrir(&k, &scelle).unwrap();
        assert_eq!((f.genre, f.auteur, f.serie, f.expire), (SKIN, pk, 1_795_000_000, 1_800_000_000));
        assert_eq!(f.corps, skin);
        // Mauvaise clé, octet changé, taille changée : rien ne s'ouvre.
        assert!(ouvrir(&cle(FICHE, &pk), &scelle).is_err());
        let mut abime = scelle.clone();
        abime[500] ^= 1;
        assert!(ouvrir(&k, &abime).is_err());
        assert!(ouvrir(&k, &scelle[..1000]).is_err());
        // Trop gros : refusé plutôt que coupé.
        assert!(sceller(&k, &moi, SKIN, 1, 2, vec![0u8; 40_000]).is_none());
        assert_eq!(sceller(&k, &moi, SKIN, 1, 2, vec![0u8; 30_000]).unwrap().len(), 32_768);
    }

    /// Celui qui garde (ou n'importe qui connaissant la clé de lecture) ne peut pas fabriquer
    /// une fiche au nom d'un autre : la signature de l'auteur est dedans.
    #[test]
    fn a_record_cannot_be_forged_for_someone_else() {
        let (moi, voleur) = (compte(1), compte(2));
        let pk = moi.verifying_key().to_bytes();
        let k = cle(SKIN, &pk);
        let faux = sceller(&k, &voleur, SKIN, 9, 99, vec![1, 2, 3]).unwrap();
        let f = ouvrir(&k, &faux).unwrap();
        // Il s'ouvre (le voleur connaît la clé de lecture), mais l'auteur n'est pas moi.
        assert_ne!(f.auteur, pk);
        assert_eq!(f.auteur, voleur.verifying_key().to_bytes());
    }

    /// (Secours) La sauvegarde de secours se trouve et s'ouvre avec la clé de secours seule :
    /// une autre clé ne trouve pas son adresse et ne l'ouvre pas. Et ce qu'on y range tient
    /// dans la plus petite taille ronde.
    #[test]
    fn a_recovery_backup_is_found_and_opened_with_its_recovery_key_only() {
        use crate::secours::{Sauvegarde, Secours};
        let (k, autre) = (Secours::de([1; 15]), Secours::de([2; 15]));
        let moi = compte(5);
        let corps = postcard::to_allocvec(&Sauvegarde { pseudo: "Fox".into(), graine: moi.to_bytes() }).unwrap();
        let scelle = sceller(&k.cle(), &moi, SECOURS, 1, 2, corps).unwrap();
        assert_eq!(scelle.len(), TAILLES[0]);
        assert_ne!(k.adresse(), autre.adresse());
        assert!(ouvrir(&autre.cle(), &scelle).is_err());
        let f = ouvrir(&k.cle(), &scelle).unwrap();
        let s: Sauvegarde = postcard::from_bytes(&f.corps).unwrap();
        assert_eq!((s.pseudo.as_str(), f.auteur), ("Fox", moi.verifying_key().to_bytes()));
        // Ni l'adresse ni la clé ne disent la clé de signature qu'on en tire pour le relais.
        let pk = k.signature().verifying_key().to_bytes();
        assert!(pk != k.adresse() && pk != k.cle());
    }

    #[test]
    fn a_parcel_travels_as_an_event_and_comes_back() {
        let moi = compte(3);
        let pk = moi.verifying_key().to_bytes();
        let lieu = adresse(SKIN, &pk);
        let scelle = sceller(&cle(SKIN, &pk), &moi, SKIN, 1_795_000_000, 1_800_000_000, vec![5; 100]).unwrap();
        let key = cle_nostr(SKIN, &moi.to_bytes());
        let ev = evenement(&key, &lieu, &scelle, 1_795_000_000, 1_800_000_000);
        assert!(nostr::verify(&ev));
        let c = colis(&ev).unwrap();
        assert_eq!((c.adresse, c.serie, c.expire), (lieu, 1_795_000_000, 1_800_000_000));
        assert_eq!(c.scelle, scelle);
        // Un événement d'une autre forme, ou retouché, n'est pas un colis.
        let mut autre = ev.clone();
        autre.kind = 1;
        assert!(colis(&autre).is_none());
        let mut retouche = ev.clone();
        retouche.tags[1][1] = "9999999999".into();
        assert!(colis(&retouche).is_none());
        let texte = key.sign(1, nostr::KIND_APP, ev.tags.clone(), "bonjour".into());
        assert!(colis(&texte).is_none());
        // Le déposant d'un autre compte n'a pas la même clé Nostr : il ne peut pas remplacer.
        assert_ne!(key.public(), cle_nostr(SKIN, &compte(4).to_bytes()).public());
        assert_ne!(key.public(), cle_nostr(FICHE, &moi.to_bytes()).public());
    }

    #[test]
    fn what_is_proven_grows_with_trials_and_never_beyond_what_was_measured() {
        let mut t = Tenue::default();
        // Rien mesuré : l'a priori.
        assert_eq!(t.prouve(), A_PRIORI);
        for _ in 0..30 {
            t.depose(true);
        }
        // Trente dépôts réussis, aucune tenue mesurée : pas mieux que l'a priori.
        assert!(t.prouve() < A_PRIORI && t.prouve() > 0.4);
        for _ in 0..30 {
            t.revu(0, true);
        }
        // Une heure de tenue ne prouve pas une semaine.
        assert!(t.prouve() <= A_PRIORI);
        assert_eq!(t.echeance_prouvee(), Some(0));
        for _ in 0..60 {
            t.revu(DECIDE, true);
        }
        assert_eq!(t.echeance_prouvee(), Some(DECIDE));
        assert!(t.prouve() > 0.8, "{}", t.prouve());
        // Sans raté, la borne basse vaut n / (n + 3,84) (ici un peu moins : les essais vieillissent).
        let (bas, haut) = t.tenu[DECIDE].bornes();
        assert!(bas > 0.92 && bas < 60.0 / 63.84 && haut > 0.999, "{bas} {haut}");
        // Un gardien qui perd un dépôt sur deux tombe sous un gardien sûr, preuve à l'appui.
        let mut mauvais = Tenue::default();
        for i in 0..60 {
            mauvais.depose(true);
            mauvais.revu(DECIDE, i % 2 == 0);
        }
        assert!(prouve_meilleur(&t, &mauvais) && !prouve_meilleur(&mauvais, &t));
        assert_eq!(par_preuve(&t, &mauvais), Ordering::Less);
        // Peu d'essais : pas de préférence.
        let mut neuf = Tenue::default();
        for _ in 0..5 {
            neuf.depose(true);
            neuf.revu(DECIDE, false);
        }
        assert!(!prouve_meilleur(&t, &neuf));
    }

    /// (v493) Peu de copies, quoi qu'on sache des gardiens : ce n'est plus leur nombre qui
    /// protège un objet, mais la veille (`VEILLE_S`) et la recopie de celle qui tombe. (v511)
    /// Trois (« mets 3 au cas où », Viendax, 12 décembre 2026).
    #[test]
    fn three_copies_whatever_is_proven() {
        assert_eq!((COPIES_MIN, COPIES_MAX), (3, 3));
        for prouves in [[A_PRIORI; 16], [0.9; 16], [0.8; 16], [1.0; 16]] {
            assert_eq!(copies(&prouves), 3);
        }
        assert_eq!(copies(&[0.99, 0.99, 0.99]), 3);
        assert_eq!(copies(&[0.99, 0.99]), 3, "deux gardiens connus : on en prend quand même trois");
        // Trois gardiens choisis : trois hébergeurs, pas tous du même pays.
        let tous: Vec<&Point> = POINTS.iter().collect();
        let trois = choisir(&tous, copies(&[A_PRIORI; 16]));
        assert_eq!(trois.len(), 3);
        assert!(trois[0].groupe != trois[1].groupe && trois[1].groupe != trois[2].groupe && trois[0].groupe != trois[2].groupe);
        assert!(!(trois[0].pays == trois[1].pays && trois[1].pays == trois[2].pays));
    }

    /// (v508) La liste compilée : le dépôt du serveur de Viendax, par iroh et par sa façade
    /// Cloudflare, compte pour une seule machine.
    #[test]
    fn the_compiled_depot_list_has_the_server_depot_both_ways() {
        let urls: Vec<&str> =
            depots_connus().iter().filter(|p| p.groupe == "dépôt countercraft").map(|p| p.url).collect();
        assert_eq!(urls.len(), 2, "{urls:?}");
        assert!(urls.iter().any(|u| u.starts_with("iroh:")) && urls.contains(&"wss://depot.countercraft.workers.dev"));
    }

    /// (v508) Les dépôts connus d'avance se lisent de `depots.txt` (adresse iroh ou `wss://`,
    /// nom, pays ; le reste est ignoré) ; deux dépôts ne sont jamais choisis ensemble, même
    /// quand ils sont devant tous les autres, ni deux adresses d'une même machine.
    #[test]
    fn two_depots_are_never_chosen_together() {
        let h = "ab".repeat(32);
        let lus = lire_depots(&format!(
            "# rien\niroh:{h} vps FR\nwss://depot.exemple.workers.dev vps\nhttp://x autre\niroh:12 court\n\niroh:{} autre DE\n",
            "cd".repeat(32)
        ));
        assert_eq!(lus.len(), 3);
        assert_eq!((lus[0].pays, lus[0].groupe), ("FR", "dépôt vps"));
        assert_eq!((lus[1].pays, lus[1].groupe), ("", "dépôt vps"));
        assert!(lus.iter().all(|p| est_depot(p.groupe)));
        assert!(depots_connus().iter().all(|p| est_depot(p.groupe)));
        assert_eq!(points_tous().len(), POINTS.len() + depots_connus().len());
        // Les dépôts devant : un seul est pris, puis des gardiens du dehors.
        let mut tous: Vec<&Point> = lus.iter().collect();
        tous.extend(POINTS.iter());
        for k in [2, 5, 20] {
            let pris = choisir(&tous, k);
            assert_eq!(pris.iter().filter(|p| est_depot(p.groupe)).count(), 1, "{k}");
            assert_eq!(pris.len(), k.min(POINTS.len() + 1));
        }
        // Rien que des dépôts : un seul.
        let seuls: Vec<&Point> = lus.iter().collect();
        assert_eq!(choisir(&seuls, 2).len(), 1);
    }

    #[test]
    fn chosen_keepers_are_independent() {
        let tous: Vec<&Point> = POINTS.iter().collect();
        let pris = choisir(&tous, 6);
        assert_eq!(pris.len(), 6);
        for (i, a) in pris.iter().enumerate() {
            for b in &pris[i + 1..] {
                assert_ne!(a.groupe, b.groupe, "{} et {}", a.url, b.url);
            }
        }
        for pays in ["DE", "US", ""] {
            assert!(pris.iter().filter(|p| p.pays == pays).count() <= 3);
        }
        // Pas assez d'indépendants : on complète plutôt que de poser moins de copies.
        let peu: Vec<&Point> = POINTS.iter().filter(|p| p.groupe == "Cloudflare").collect();
        assert_eq!(choisir(&peu, 3).len(), 3);
        // Les adresses du catalogue sont toutes différentes.
        for (i, a) in POINTS.iter().enumerate() {
            assert!(POINTS[i + 1..].iter().all(|b| b.url != a.url));
        }
    }

    #[test]
    fn the_catalogue_applies_the_gates() {
        let ordre = prior_order();
        assert_eq!(ordre[0].nom, "Relais Minelib");
        // Le jeu ne se connecte lui-même qu'à ce qui est à nous.
        for s in KNOWN {
            assert_eq!(s.direct(), s.a_nous, "{}", s.nom);
        }
        let de = |nom: &str| KNOWN.iter().find(|s| s.nom.starts_with(nom)).unwrap();
        assert!(!de("Relais Nostr").direct() && de("Relais Nostr").admis_pour(SKIN, 1024));
        // Arweave n'efface pas : jamais pour ce qui touche une personne.
        assert!(!de("Arweave").admis_pour(SECOURS, 1024) && !de("Arweave").admis_pour(SKIN, 1024));
        assert!(de("Arweave").admis_pour(DROITS, 1024));
        // Un pointeur de 1000 octets ne prend pas un skin scellé.
        assert!(!de("Relais pkarr").admis_pour(DROITS, 1024));
        // Les écartés ne sont pas dans l'ordre.
        assert!(ordre.iter().all(|s| !s.nom.starts_with("Hébergeurs")));
    }

    /// (v522) L'avis de double authentification d'un compte se lit par qui connaît sa clé
    /// publique, signé par lui seul : le plus récent gagne ; celui d'une autre clé, d'une autre
    /// adresse ou périmé ne compte pas. Son secret, lui, ne se lit qu'avec la clé privée du
    /// compte ; l'empreinte ne le dit pas, et dépend du compte.
    #[test]
    fn a_two_factor_notice_is_read_by_all_and_its_secret_by_the_account_alone() {
        let moi = SigningKey::from_bytes(&[5; 32]);
        let autre = SigningKey::from_bytes(&[6; 32]);
        let pk = moi.verifying_key().to_bytes();
        let now = 1_800_000_000;
        let pose = |qui: &SigningKey, pour: &[u8; 32], serie: u64, d: &Double| -> String {
            let scelle = sceller(&cle(DOUBLE, pour), qui, DOUBLE, serie, serie + 3600, postcard::to_allocvec(d).unwrap()).unwrap();
            let ev = evenement(&cle_nostr(DOUBLE, &qui.to_bytes()), &adresse(DOUBLE, pour), &scelle, serie, serie + 3600);
            serde_json::to_string(&ev).unwrap()
        };
        let secret = [7u8; 20];
        let allumee = Double { on: true, depuis: now - 50, empreinte: double_empreinte(&pk, &secret) };
        let retiree = Double { on: false, depuis: now - 10, empreinte: [0; 32] };
        let a = pose(&moi, &pk, now - 50, &allumee);
        let b = pose(&moi, &pk, now - 10, &retiree);
        assert_eq!(double_lu(&pk, now, [a.as_str()].into_iter()), Some((now - 50, allumee)));
        assert_eq!(double_lu(&pk, now, [a.as_str(), b.as_str()].into_iter()), Some((now - 10, retiree)));
        // Signé par une autre clé à l'adresse du compte : rien.
        let faux = pose(&autre, &pk, now, &retiree);
        assert_eq!(double_lu(&pk, now, [a.as_str(), faux.as_str()].into_iter()), Some((now - 50, allumee)));
        // Périmé : rien.
        assert_eq!(double_lu(&pk, now + 4000, [a.as_str()].into_iter()), None);
        // L'empreinte dépend du compte et du secret.
        assert_ne!(double_empreinte(&pk, &secret), double_empreinte(&autre.verifying_key().to_bytes(), &secret));
        assert_ne!(double_empreinte(&pk, &secret), double_empreinte(&pk, &[8u8; 20]));
        // Le secret : sous une adresse et une clé tirées de la clé privée.
        let sujet = double_secret_sujet(&moi.to_bytes());
        assert_ne!(sujet, double_secret_sujet(&autre.to_bytes()));
        let s = SecretDouble { secret: secret.to_vec(), depuis: now - 50 };
        let scelle = sceller(&cle(DOUBLE_SECRET, &sujet), &moi, DOUBLE_SECRET, now - 50, now + 3600, postcard::to_allocvec(&s).unwrap()).unwrap();
        let ev = evenement(&cle_nostr(DOUBLE_SECRET, &moi.to_bytes()), &adresse(DOUBLE_SECRET, &sujet), &scelle, now - 50, now + 3600);
        let e = serde_json::to_string(&ev).unwrap();
        assert_eq!(double_secret_lu(&pk, &sujet, now, [e.as_str()].into_iter()), Some(s));
        assert!(ouvrir(&cle(DOUBLE_SECRET, &pk), &scelle).is_err(), "pas avec la clé publique");
        assert_eq!(double_secret_lu(&pk, &double_secret_sujet(&autre.to_bytes()), now, [e.as_str()].into_iter()), None);
        assert!(personnel(DOUBLE) && personnel(DOUBLE_SECRET));
    }

    /// (v522) Les gardiens d'un avis de double authentification sont les mêmes pour tous et pour
    /// chaque adresse : `DOUBLE_COPIES`, indépendants, jamais deux dépôts ; d'une adresse à
    /// l'autre, ils changent (la charge se répartit).
    #[test]
    fn the_keepers_of_a_two_factor_notice_are_the_same_for_everyone() {
        let a = adresse(DOUBLE, &[1; 32]);
        let g = double_gardiens(&a);
        assert_eq!(g.len(), DOUBLE_COPIES);
        assert_eq!(g, double_gardiens(&a));
        assert!(g.iter().filter(|p| est_depot(p.groupe)).count() <= 1);
        for (i, p) in g.iter().enumerate() {
            assert!(g[i + 1..].iter().all(|q| q.groupe != p.groupe || est_depot(p.groupe)), "{}", p.url);
        }
        let autres: Vec<Vec<Point>> = (2..12u8).map(|i| double_gardiens(&adresse(DOUBLE, &[i; 32]))).collect();
        assert!(autres.iter().any(|o| *o != g));
    }
}
