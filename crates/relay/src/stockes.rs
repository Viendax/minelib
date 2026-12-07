//! (v432) Les mondes publics gardés chez les gardiens du dépôt : « les mondes sont aussi
//! censés être sur les serveurs de stockage et accessibles à n'importe quel moment »,
//! « même si Foxy est plus connecté je dois pouvoir voir son monde dans la liste et lui le
//! mien » (Viendax, 30 novembre). Décidé ce jour-là : seulement les mondes publics (sans liste
//! d'invités), et tout joueur qui a le droit d'y entrer peut les réveiller ; « ça ne doit
//! jamais poser de problème ».
//!
//! **Ce qui est posé.** Quand un monde public s'endort, le relais qui le servait pose chez les
//! gardiens du dépôt une copie de ce qu'il faut pour le rouvrir ailleurs (`Paquet` : sa copie
//! gardée, sa carte, ses réglages, sa graine, les sacs de survie), coupée en morceaux de
//! 30 Kio (`MORCEAU`), et une tête (`MONDE`) qui dit sa version, les empreintes de ses
//! morceaux et le relais qui l'a servie. Tout est signé par ce relais et scellé pour qui
//! connaît le monde (le relais qui le garde et sa clé, ce que donne la liste des mondes) :
//! un gardien ne voit que des adresses et du bruit. Chaque relais ne garde à l'adresse de la
//! tête que sa dernière version ; il la repose toutes les semaines.
//!
//! **Qui peut la poser.** Ne compte qu'une tête signée par le relais du monde ou par un
//! relais dont ce relais connaît la clé de signature, apprise en lui parlant
//! (`Request::RelaySign`, relais fédérés) : un inconnu qui pose une fausse tête n'est pas lu.
//! La plus haute version gagne ; à version égale (deux relais l'ont servi en même temps, ce
//! que les baux empêchent), la plus récente, puis le relais de plus petite clé. La copie qui
//! perd n'est pas effacée : gardée à côté (`gardes::Store::backup`).
//!
//! **Jamais deux relais à la fois : les baux.** Avant de rouvrir un monde qui a une copie au
//! dépôt, un relais lit les baux (`PRIS`) : si un autre relais le sert, il ne l'ouvre pas.
//! Sinon il pose le sien, attend quelques secondes, relit : le bail le plus ancien gagne (puis
//! la plus petite clé). Le bail est refait toutes les 200 s tant que le monde est ouvert, et
//! rendu quand il s'endort, après la nouvelle version. (v459) Il est aussi refait tant que la
//! nouvelle version attend d'être posée (débit de l'heure, gardiens injoignables) : ce relais
//! vit, il a la dernière version, personne ne la croit perdue. Et le jeu qui tient le relais
//! ne se ferme plus avant d'avoir posé ses versions et rendu ses baux
//! (`Handle::put_away_worlds`) ; un bail perdu, maintenant, c'est un PC arrêté net. Le relais
//! du monde lui-même fait de même avant de rouvrir ses propres mondes : revenu, il prend la
//! version la plus récente, jouée ailleurs pendant son absence, au lieu de repartir de la
//! sienne. Sans gardien joignable, il les rouvre quand même (rien ne l'en empêche, et
//! personne d'autre n'aurait pu la lire non plus).
//!
//! **Retiré du dépôt.** Un monde supprimé par son créateur, ou qui n'est plus public (liste
//! blanche), a une dernière tête sans morceaux qui le dit (`supprime`, `prive`) : personne ne
//! le rouvre ailleurs, et un relais qui en gardait une copie l'efface. Seul son relais peut
//! le retirer (une telle tête ne compte que signée par lui) ; sur un autre relais, sa liste
//! blanche et sa suppression sont refusées. La copie d'un monde d'un autre relais ne se
//! rouvre que vérifiée au dépôt (sans gardien joignable, sans bail, ou s'il n'y est plus :
//! non), et elle n'est reposée que si le dépôt a encore cette version : rien ne revient de
//! lui-même.
//!
//! **Ce que ça ne fait pas.** Un relais qui sert un monde en est le point de confiance (déjà
//! dit dans `securite.md`) : un relais connu qui ment peut poser une version fausse d'un
//! monde qu'il a servi. Un monde trop gros (`PAQUET_MAX`) n'est pas posé.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::Duration;

use ed25519_dalek::SigningKey;
use minelib_net::depot as d;
use minelib_net::{nostr, proto};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::zones::Entry;
use crate::{bags, gardes};

/// Taille d'un morceau (il tient, scellé, dans le plus grand objet du dépôt).
pub const PIECE: usize = 30 * 1024;
/// Un paquet plus gros, une fois comprimé, n'est pas posé (le monde reste gardé par son
/// relais seulement) : les gardiens sont des bénévoles.
pub const PAQUET_MAX: usize = 4 << 20;
/// Taille d'un paquet décomprimé, au plus (un paquet piégé ne remplit pas la mémoire).
pub const BRUT_MAX: usize = 96 << 20;
/// Chez combien de gardiens une version est posée (on lit chez `LECTEURS`).
pub const COPIES: usize = 5;
/// Durée d'un bail, et tous les combien il est refait tant que le monde est ouvert.
pub const BAIL_S: u64 = if cfg!(test) { 6 } else { 600 };
pub const BAIL_REFAIT_S: u64 = if cfg!(test) { 2 } else { 200 };
/// Un relais s'est éteint en servant un monde (son bail n'a pas été rendu, et il n'a pas
/// posé de version depuis) : les autres ne le rouvrent pas (sa dernière version n'est que
/// chez lui) ; le relais du monde attend un jour avant de le rouvrir sans elle.
pub const PERDU_ATTENTE_S: u64 = if cfg!(test) { 8 } else { 86_400 };
/// Attente entre la pose de son bail et sa relecture (le temps que les gardiens le
/// montrent à tous).
pub const ATTENTE_BAIL: Duration = Duration::from_secs(4);
/// Vie d'une copie chez les gardiens ; reposée toutes les semaines tant que le monde existe
/// et reste public.
pub const VIE_S: u64 = 60 * 86_400;
pub const RAFRAICHIR_S: u64 = 7 * 86_400;
/// (v470) « Stocke les changements plus vite » (Viendax, 7 décembre 2026, 2 h 20). Pendant qu'un
/// monde public est ouvert sur ce relais, sous son bail, une nouvelle version part au dépôt : la
/// première dès que le bail est posé, puis au plus tard tant de secondes après chaque
/// changement (et pas plus souvent). Si le PC s'arrête net, son bail est couvert par la
/// dernière (`bail_perdu`) : le monde se rouvre ailleurs dès que ce bail a expiré, avec tout
/// sauf les dernières secondes, sans attendre que ce PC revienne.
pub const INSTANTANE_S: u64 = if cfg!(test) { 2 } else { 30 };
/// (v470) Le fichier des baux tenus pour le relais de secours de ce jeu (`Stockes::tenus`).
const TENUS_FICHIER: &str = "mondes_tenus.bin";
/// Gardiens parmi lesquels on choisit où poser (les mieux prouvés, puis selon leur débit de
/// l'heure). On lit chez tous.
pub const LECTEURS: usize = 8;
/// Une vérification récente (secondes) : pas de nouvelle tant qu'elle vaut.
pub const VERIFIE_S: u64 = 30;
/// Le travail d'un réveil abandonne au bout de…
pub const TRAVAIL_MAX: Duration = Duration::from_secs(120);

/// Ce qu'il faut pour rouvrir un monde ailleurs.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Paquet {
    pub info: gardes::Info,
    pub entries: Vec<Entry>,
    /// Sa carte, telle que le relais la garde (écriture compacte si elle l'a).
    pub map: Vec<u8>,
    pub settings: proto::ProvinceSettings,
    pub seed: u64,
    pub terrain: u64,
    pub bags: Vec<(String, bags::Bag)>,
    pub modes: Vec<(String, String)>,
    pub keeper: String,
    pub peak: u32,
    pub opened: u64,
    pub active: u64,
    /// (v460) Ce que le relais tient du monde en plus : écrit après le paquet, dans les mêmes
    /// octets (`decouper`, `recoller`), pas dans le paquet lui-même : un relais d'avant lit le
    /// paquet et s'arrête là (`postcard::from_bytes` ne regarde pas plus loin) ; une copie
    /// d'avant n'a pas de suite (vide).
    #[serde(skip)]
    pub suite: Suite,
}

/// (v460) La suite d'une copie au dépôt : des sections numérotées (`SECTION_…`), chacune ses
/// octets. Un relais saute celles qu'il ne connaît pas : on peut en ajouter sans que les
/// relais d'avant se trompent.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Suite {
    pub sections: Vec<(u16, Vec<u8>)>,
}

/// (v460) L'état du monde que tient son relais : heure, météo imposée, point d'apparition,
/// places des joueurs, Foudre (`servers::WorldState`).
pub const SECTION_ETAT: u16 = 1;
/// (v462) Les Évidés au repos du monde (`servers::Store::resting` :
/// `Vec<minelib_net::evide::Repos>`).
pub const SECTION_EVIDES: u16 = 2;

impl Suite {
    /// Met la section `tag` (remplace celle qui y était).
    pub fn put<T: Serialize>(&mut self, tag: u16, v: &T) {
        let Ok(b) = postcard::to_allocvec(v) else {
            return;
        };
        self.sections.retain(|(t, _)| *t != tag);
        self.sections.push((tag, b));
        self.sections.sort_by_key(|(t, _)| *t);
    }

    /// La section `tag`, si elle y est et se lit.
    pub fn get<T: serde::de::DeserializeOwned>(&self, tag: u16) -> Option<T> {
        let (_, b) = self.sections.iter().find(|(t, _)| *t == tag)?;
        postcard::from_bytes(b).ok()
    }
}

/// La tête d'une version.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tete {
    /// Le relais du monde (sa clé de canal, celle de la liste) et la clé du monde.
    pub home: [u8; 32],
    pub world: String,
    pub version: u64,
    /// Empreinte de la tête d'où celle-ci repart (zéro : la première).
    pub parent: [u8; 32],
    /// Le relais qui l'a servie (clé de canal), et son nœud.
    pub relay: [u8; 32],
    pub node: [u8; 32],
    /// Quand elle a été faite (secondes depuis 1970).
    pub saved: u64,
    pub size: u64,
    pub pieces: Vec<[u8; 32]>,
    pub name: String,
    pub creator: String,
    /// Le monde a été supprimé par son créateur (cette tête n'a pas de morceaux) : ceux qui en
    /// gardent une copie l'effacent, et personne ne le rouvre.
    pub supprime: bool,
    /// Le monde n'est plus public (liste blanche mise par son créateur ou un OP ; pas de
    /// morceaux non plus) : même chose, il ne se rouvre plus que sur son relais.
    pub prive: bool,
    /// Le monde est devenu trop gros pour le dépôt (`PAQUET_MAX`) : même chose.
    pub gros: bool,
}

impl Tete {
    /// Une tête qui retire le monde du dépôt (supprimé, plus public, trop gros).
    pub fn retire(&self) -> bool {
        self.supprime || self.prive || self.gros
    }
}

/// Pourquoi un monde est retiré du dépôt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Retrait {
    Supprime,
    Prive,
    Gros,
}

/// L'empreinte d'une tête (celle que donne sa lecture).
pub fn empreinte_tete(t: &Tete) -> [u8; 32] {
    empreinte(&postcard::to_allocvec(t).unwrap_or_default())
}

/// Une tête lue et vérifiée : son contenu, son empreinte, la clé qui l'a signée.
#[derive(Clone, Debug)]
pub struct Lue {
    pub tete: Tete,
    pub empreinte: [u8; 32],
    pub signe: [u8; 32],
}

/// Un bail : ce monde est ouvert sur ce relais jusqu'à `until` ; ou rendu (`rendu`) :
/// il s'y est endormi, et sa nouvelle version est posée. Un bail ni rendu ni refait (passé
/// `until`) : ce relais s'est éteint en le servant.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Bail {
    pub home: [u8; 32],
    pub world: String,
    pub relay: [u8; 32],
    pub node: [u8; 32],
    pub since: u64,
    pub until: u64,
    pub version: u64,
    pub rendu: bool,
}

/// Le sujet d'un monde au dépôt : d'où se tirent ses adresses et ses clés.
pub fn sujet(home: &[u8; 32], world: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/monde/v1");
    h.update(home);
    h.update(world.as_bytes());
    h.finalize().into()
}

pub fn adresse_tete(s: &[u8; 32]) -> [u8; 32] {
    d::adresse(d::MONDE, s)
}

pub fn adresse_bail(s: &[u8; 32]) -> [u8; 32] {
    d::adresse(d::PRIS, s)
}

pub fn adresse_morceau(s: &[u8; 32], h: &[u8; 32]) -> [u8; 32] {
    d::adresse(d::MORCEAU, &[s.as_slice(), h.as_slice()].concat())
}

fn empreinte(b: &[u8]) -> [u8; 32] {
    Sha256::digest(b).into()
}

/// Un paquet coupé : ses morceaux, leurs empreintes, sa taille (comprimé).
pub type Decoupe = (Vec<Vec<u8>>, Vec<[u8; 32]>, u64);

/// Un paquet en octets, comprimé, coupé en morceaux, avec leurs empreintes.
pub fn decouper(p: &Paquet) -> Option<Decoupe> {
    use std::io::Write;
    let mut brut = postcard::to_allocvec(p).ok()?;
    // (v460) Sa suite, juste après (rien pour une suite vide : les mêmes octets qu'avant).
    if !p.suite.sections.is_empty() {
        brut.extend(postcard::to_allocvec(&p.suite).ok()?);
    }
    if brut.len() > BRUT_MAX {
        return None;
    }
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(&brut).ok()?;
    let b = z.finish().ok()?;
    if b.len() > PAQUET_MAX {
        return None;
    }
    let morceaux: Vec<Vec<u8>> = b.chunks(PIECE).map(<[u8]>::to_vec).collect();
    let hashes = morceaux.iter().map(|m| empreinte(m)).collect();
    Some((morceaux, hashes, b.len() as u64))
}

/// Les morceaux remis ensemble (dans l'ordre de la tête) : le paquet.
pub fn recoller(tete: &Tete, morceaux: &HashMap<[u8; 32], Vec<u8>>) -> Option<Paquet> {
    let mut b = Vec::with_capacity(tete.size as usize);
    for h in &tete.pieces {
        b.extend_from_slice(morceaux.get(h)?);
    }
    if b.len() as u64 != tete.size {
        return None;
    }
    use std::io::Read;
    let mut brut = Vec::new();
    flate2::read::DeflateDecoder::new(&b[..])
        .take(BRUT_MAX as u64 + 1)
        .read_to_end(&mut brut)
        .ok()?;
    if brut.len() > BRUT_MAX {
        return None;
    }
    let (mut p, reste): (Paquet, &[u8]) = postcard::take_from_bytes(&brut).ok()?;
    // (v460) Sa suite, s'il y en a une (une copie d'avant n'en a pas ; une suite illisible
    // compte pour rien, le paquet reste bon).
    if !reste.is_empty() {
        p.suite = postcard::from_bytes(reste).unwrap_or_default();
    }
    Some(p)
}

/// Un objet du dépôt prêt à poser : (adresse, identifiant de l'événement, JSON).
pub type Objet = ([u8; 32], String, String);

pub(crate) fn objet(genre: u8, cle_sujet: &[u8; 32], adresse: [u8; 32], signer: &SigningKey, seed: &[u8; 32], corps: Vec<u8>, now: u64) -> Option<Objet> {
    let expire = now + VIE_S;
    let scelle = d::sceller(&d::cle(genre, cle_sujet), signer, genre, now, expire, corps)?;
    let ev = d::evenement(&d::cle_nostr(genre, seed), &adresse, &scelle, now, expire);
    Some((adresse, ev.id.clone(), serde_json::to_string(&ev).ok()?))
}

/// Les objets d'une version : ses morceaux (ceux de `morceaux`, dans l'ordre de la tête), puis
/// sa tête. Signés par le relais qui les pose (`signer` ; `seed`, son secret, pour ses clés
/// Nostr).
pub fn sceller_version(signer: &SigningKey, seed: &[u8; 32], tete: &Tete, morceaux: &[(usize, Vec<u8>)], now: u64) -> Option<Vec<Objet>> {
    let s = sujet(&tete.home, &tete.world);
    let mut out = Vec::new();
    for (i, m) in morceaux {
        let h = tete.pieces.get(*i)?;
        out.push(objet(d::MORCEAU, &s, adresse_morceau(&s, h), signer, seed, m.clone(), now)?);
    }
    out.push(objet(d::MONDE, &s, adresse_tete(&s), signer, seed, postcard::to_allocvec(tete).ok()?, now)?);
    Some(out)
}

/// Le bail de ce relais pour ce monde (signé par lui).
pub fn sceller_bail(signer: &SigningKey, seed: &[u8; 32], b: &Bail, now: u64) -> Option<Objet> {
    let s = sujet(&b.home, &b.world);
    // (Il vit longtemps chez les gardiens, rendu ou non : qu'on sache qu'il est rendu, ou que
    // ce relais s'est éteint en le servant. Chacun n'en a qu'un par monde : le dernier.)
    let corps = postcard::to_allocvec(b).ok()?;
    let expire = now + VIE_S;
    let scelle = d::sceller(&d::cle(d::PRIS, &s), signer, d::PRIS, now, expire, corps)?;
    let ev = d::evenement(&d::cle_nostr(d::PRIS, seed), &adresse_bail(&s), &scelle, now, expire);
    Some((adresse_bail(&s), ev.id.clone(), serde_json::to_string(&ev).ok()?))
}

/// Une tête de ce monde, si c'en est une (signature vérifiée).
pub fn ouvrir_tete(s: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<Lue> {
    let c = d::colis(ev)?;
    if c.adresse != adresse_tete(s) || c.expire <= now {
        return None;
    }
    let f = d::ouvrir(&d::cle(d::MONDE, s), &c.scelle).ok()?;
    if f.genre != d::MONDE || f.serie != c.serie || f.expire != c.expire {
        return None;
    }
    let tete: Tete = postcard::from_bytes(&f.corps).ok()?;
    if sujet(&tete.home, &tete.world) != *s || tete.saved > now + 600 || tete.version == 0 {
        return None;
    }
    Some(Lue { empreinte: empreinte(&f.corps), signe: f.auteur, tete })
}

/// Un morceau de ce monde, s'il a bien cette empreinte.
pub fn ouvrir_morceau(s: &[u8; 32], h: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<Vec<u8>> {
    let c = d::colis(ev)?;
    if c.adresse != adresse_morceau(s, h) || c.expire <= now {
        return None;
    }
    let f = d::ouvrir(&d::cle(d::MORCEAU, s), &c.scelle).ok()?;
    (f.genre == d::MORCEAU && empreinte(&f.corps) == *h).then_some(f.corps)
}

/// Un bail de ce monde, et la clé qui l'a signé.
pub fn ouvrir_bail(s: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<(Bail, [u8; 32])> {
    let c = d::colis(ev)?;
    if c.adresse != adresse_bail(s) || c.expire <= now {
        return None;
    }
    let f = d::ouvrir(&d::cle(d::PRIS, s), &c.scelle).ok()?;
    if f.genre != d::PRIS {
        return None;
    }
    let b: Bail = postcard::from_bytes(&f.corps).ok()?;
    (sujet(&b.home, &b.world) == *s).then_some((b, f.auteur))
}

/// À qui l'on se fie pour un monde : son relais (`home`, signé `racine`) et les relais dont on
/// connaît la clé de signature (clé de canal → clé de signature).
#[derive(Clone, Debug, Default)]
pub struct Confiance {
    pub home: [u8; 32],
    pub racine: [u8; 32],
    pub cles: HashMap<[u8; 32], [u8; 32]>,
}

impl Confiance {
    /// Signé par ce relais-là (celui que l'objet nomme) : son relais à lui, ou un relais connu.
    /// Un relais connu ne parle pas à la place d'un autre.
    pub(crate) fn compte(&self, signe: &[u8; 32], relay: &[u8; 32]) -> bool {
        if *relay == self.home {
            *signe == self.racine
        } else {
            self.cles.get(relay) == Some(signe)
        }
    }
}

/// L'ordre des têtes : la plus haute version, puis la plus récente, puis le relais de plus
/// petite clé (la première de l'ordre gagne).
fn devant(a: &Tete, b: &Tete) -> std::cmp::Ordering {
    b.version
        .cmp(&a.version)
        .then(b.saved.cmp(&a.saved))
        .then(a.relay.cmp(&b.relay))
}

/// La version à prendre parmi les têtes lues : celle qui gagne parmi celles qui comptent. Une
/// tête qui retire le monde (supprimé, plus public) ne compte que signée par le relais du
/// monde : un autre relais ne peut pas le faire disparaître.
pub fn choisir<'a>(lues: &'a [Lue], c: &Confiance) -> Option<&'a Lue> {
    lues.iter()
        .filter(|l| c.compte(&l.signe, &l.tete.relay) && (!l.tete.retire() || l.tete.relay == c.home))
        .min_by(|a, b| devant(&a.tete, &b.tete))
}

/// Cette tête passe-t-elle devant la version qu'on a (`version`, `empreinte`) ?
pub fn plus_recente(l: &Lue, ici: Option<(u64, [u8; 32], u64, [u8; 32])>) -> bool {
    match ici {
        None => true,
        Some((v, e, saved, relay)) => {
            if l.empreinte == e {
                return false;
            }
            let moi = Tete {
                home: [0; 32],
                world: String::new(),
                version: v,
                parent: [0; 32],
                relay,
                node: [0; 32],
                saved,
                size: 0,
                pieces: Vec::new(),
                name: String::new(),
                creator: String::new(),
                supprime: false,
                prive: false,
                gros: false,
            };
            devant(&l.tete, &moi) == std::cmp::Ordering::Less
        }
    }
}

/// Le bail qui compte parmi ceux qui valent encore : celui du relais du monde (il ouvre ses
/// mondes sans attendre), sinon le plus ancien, puis la plus petite clé de relais. Ne
/// comptent que ceux signés par le relais qu'ils nomment (le relais du monde ou un connu).
pub fn bail_gagnant<'a>(baux: &'a [(Bail, [u8; 32])], c: &Confiance, now: u64) -> Option<&'a Bail> {
    baux.iter()
        .filter(|(b, signe)| {
            c.compte(signe, &b.relay) && !b.rendu && b.until > now && b.until <= now + BAIL_S * 2 && b.since <= now + 60
        })
        .map(|(b, _)| b)
        .min_by(|a, b| {
            (a.relay != c.home)
                .cmp(&(b.relay != c.home))
                .then(a.since.cmp(&b.since))
                .then(a.relay.cmp(&b.relay))
        })
}

/// Un bail perdu : un relais (autre que `moi`) s'est éteint en servant ce monde (son bail
/// n'est ni rendu ni refait), et aucune version posée depuis ne le couvre (de lui, faite
/// après le début de son bail ; d'un autre, faite après sa fin ; ou, v466, d'un autre, faite
/// depuis le début de son bail et plus haute que la version d'où ce relais repartait : la
/// suite du monde repris par son relais de secours, posée par le relais du PC qui le tenait).
/// Sa dernière version n'est alors que chez lui.
pub fn bail_perdu<'a>(baux: &'a [(Bail, [u8; 32])], tetes: &[Lue], c: &Confiance, moi: &[u8; 32], now: u64) -> Option<&'a Bail> {
    baux.iter()
        .filter(|(b, signe)| c.compte(signe, &b.relay) && !b.rendu && b.until <= now && b.relay != *moi && b.since <= now + 60)
        .map(|(b, _)| b)
        .filter(|b| {
            !tetes.iter().any(|t| {
                c.compte(&t.signe, &t.tete.relay)
                    && ((t.tete.relay == b.relay && t.tete.saved >= b.since)
                        || t.tete.saved > b.until
                        || (t.tete.version > b.version && t.tete.saved >= b.since))
            })
        })
        .max_by_key(|b| b.until)
}

// ───────────────────────────── Ce que garde le relais ─────────────────────────────

/// Un monde dont ce relais a posé une version, ou qu'il a pris au dépôt.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Suivi {
    pub home: [u8; 32],
    pub version: u64,
    pub empreinte: [u8; 32],
    /// Quand cette version a été faite, et par quel relais (pour l'ordre des versions).
    pub saved: u64,
    pub relay: [u8; 32],
    /// Quand ce relais l'a posée (0 : pas lui), et l'heure de sa copie gardée à ce moment.
    pub posee: u64,
    pub copie: u64,
    /// Les morceaux de cette version (empreintes).
    pub pieces: Vec<[u8; 32]>,
    /// La tête de cette version (pour la reposer telle quelle).
    pub tete: Option<Tete>,
}

/// Le travail d'un réveil (aller chercher, ou vérifier qu'il n'est pas ouvert ailleurs).
#[derive(Clone, Debug, PartialEq)]
pub enum Travail {
    EnCours { done: u32, total: u32, depuis: u64 },
    Pret,
    Refus(String),
}

#[derive(Default)]
pub struct Stockes {
    path: PathBuf,
    pub mondes: HashMap<String, Suivi>,
    /// Clés de signature des autres relais (clé de canal → clé de signature).
    pub signes: HashMap<[u8; 32], [u8; 32]>,
    pub travaux: HashMap<String, Travail>,
    /// Vérifiés récemment (clé → quand, secondes).
    pub verifies: HashMap<String, u64>,
    /// Baux de ce relais (clé → (depuis, dernier envoi)).
    pub baux: HashMap<String, (u64, u64)>,
    /// À poser (mondes qui viennent de s'endormir), et en cours de pose.
    pub a_poser: HashSet<String>,
    pub en_pose: HashSet<String>,
    /// Baux en cours d'envoi (un à la fois par monde).
    pub en_bail: HashSet<String>,
    /// (v459) Le jeu qui tient ce relais se ferme (`Handle::put_away_worlds`) : les versions
    /// sont posées tout de suite, au-delà du débit de l'heure (une fois, à la fermeture), et les
    /// baux des mondes endormis ne sont plus refaits mais rendus. `a_finir` : les mondes à
    /// poser et à rendre avant que le jeu ne se ferme.
    pub fermeture: bool,
    pub a_finir: HashSet<String>,
    /// (v466) Mondes repris par le relais de secours du jeu de ce PC, en route vers le dépôt
    /// par ce relais (`Handle::adopt_taken`) : la version d'où ils repartaient est lue chez
    /// les gardiens, puis leur suite est posée. La fermeture du jeu les attend aussi.
    pub repris: HashSet<String>,
    /// (v470) Les versions posées pendant qu'un monde est ouvert ici (`INSTANTANE_S`).
    pub instantanes: HashMap<String, Instantane>,
    /// (v470) Mondes publics repris après un plantage par le relais de secours du jeu de ce PC,
    /// qu'il sert en ce moment : ce relais en tient le bail au dépôt (clé → relais du monde),
    /// pour que personne ne les rouvre ailleurs depuis une version d'avant
    /// (`Handle::hold_for_standby`). Gardés dans un fichier (`mondes_tenus.bin`).
    pub tenus: HashMap<String, [u8; 32]>,
    /// (v470) Ceux que ce relais tenait quand il s'est arrêté (son jeu aussi, et le relais de
    /// secours avec lui) : leurs baux sont rendus au prochain tour du fil des mondes au dépôt.
    pub a_rendre: Vec<(String, [u8; 32])>,
}

/// (v470) Les versions d'un monde ouvert ici, posées au dépôt pendant qu'on y joue : sa
/// session (le début du bail de ce relais pour lui), le dernier essai, ce qu'il avait à la
/// dernière version posée (`contenu`), combien de versions ainsi posées.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Instantane {
    pub session: u64,
    pub essai: u64,
    pub contenu: [u8; 32],
    pub posees: u32,
}

#[derive(Serialize, Deserialize, Default)]
struct Fichier {
    mondes: Vec<(String, Suivi)>,
    signes: Vec<([u8; 32], [u8; 32])>,
}

impl Stockes {
    pub fn open(path: PathBuf) -> Self {
        let f: Fichier = std::fs::read(&path)
            .ok()
            .and_then(|b| postcard::from_bytes(&b).ok())
            .unwrap_or_default();
        let a_rendre: Vec<(String, [u8; 32])> = std::fs::read(path.with_file_name(TENUS_FICHIER))
            .ok()
            .and_then(|b| postcard::from_bytes(&b).ok())
            .unwrap_or_default();
        let s = Self {
            path,
            mondes: f.mondes.into_iter().collect(),
            signes: f.signes.into_iter().collect(),
            a_rendre,
            ..Default::default()
        };
        // Ce qu'on savait d'autres relais vaut pour tout ce programme.
        let mut all = crate::SIGNES.lock().unwrap();
        for (k, v) in &s.signes {
            all.entry(*k).or_insert(*v);
        }
        s
    }

    /// (v470) Les baux tenus pour le relais de secours de ce jeu, et ceux encore à rendre,
    /// dans leur fichier.
    pub fn save_tenus(&self) {
        let mut v: Vec<(String, [u8; 32])> = self.tenus.iter().map(|(k, h)| (k.clone(), *h)).collect();
        v.extend(self.a_rendre.iter().cloned());
        let p = self.path.with_file_name(TENUS_FICHIER);
        if v.is_empty() {
            let _ = std::fs::remove_file(p);
        } else if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&p, &b);
        }
    }

    /// (v470) Le relais d'un monde dont ce relais tient le bail pour le relais de secours de
    /// ce jeu, ou dont il doit le rendre.
    pub fn home_tenu(&self, key: &str) -> Option<[u8; 32]> {
        self.tenus
            .get(key)
            .copied()
            .or_else(|| self.a_rendre.iter().find(|(k, _)| k == key).map(|(_, h)| *h))
    }

    pub fn save(&self) {
        let f = Fichier {
            mondes: self.mondes.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
            signes: self.signes.iter().map(|(k, v)| (*k, *v)).collect(),
        };
        if let Ok(b) = postcard::to_allocvec(&f) {
            let _ = crate::accounts::write_atomic(&self.path, &b);
        }
    }

    /// Les clés apprises par les relais fédérés depuis le dernier passage : retenues.
    pub fn apprendre(&mut self) -> bool {
        let all = crate::SIGNES.lock().unwrap().clone();
        let mut neuf = false;
        for (k, v) in all {
            if self.signes.insert(k, v) != Some(v) {
                neuf = true;
            }
        }
        neuf
    }

    /// À qui se fier pour un monde de `home` (signé `racine`).
    pub fn confiance(&self, home: [u8; 32], racine: [u8; 32]) -> Confiance {
        Confiance { home, racine, cles: self.signes.clone() }
    }

    /// Ce monde a-t-il une copie au dépôt (posée ici, ou prise au dépôt) ?
    pub fn au_depot(&self, key: &str) -> bool {
        self.mondes.contains_key(key)
    }

    /// Le relais du monde, pour un monde pris au dépôt (sinon : aucun).
    pub fn home_of(&self, key: &str) -> Option<[u8; 32]> {
        self.mondes.get(key).map(|s| s.home)
    }

    /// La dernière tête de ce monde posée par ce relais le retire du dépôt (plus public).
    pub fn retire(&self, key: &str) -> bool {
        self.mondes.get(key).and_then(|s| s.tete.as_ref()).is_some_and(|t| t.retire())
    }

    pub fn verifie(&self, key: &str, now: u64) -> bool {
        self.verifies.get(key).is_some_and(|t| now.saturating_sub(*t) < VERIFIE_S)
    }

    /// La version qu'on a de ce monde, pour comparer (version, empreinte, faite à, par).
    pub fn ici(&self, key: &str) -> Option<(u64, [u8; 32], u64, [u8; 32])> {
        self.mondes.get(key).map(|s| (s.version, s.empreinte, s.saved, s.relay))
    }
}

// ───────────────────────────── Dehors (jamais verrou tenu) ─────────────────────────────

/// Ce que donne la lecture d'un monde chez les gardiens : les têtes et les baux.
pub struct Lecture {
    pub tetes: Vec<Lue>,
    pub baux: Vec<(Bail, [u8; 32])>,
    /// Au moins un gardien a répondu.
    pub joint: bool,
    /// Les gardiens qui ont répondu, et les têtes (empreintes) que chacun a rendues.
    pub par: Vec<(String, HashSet<[u8; 32]>)>,
}

impl Lecture {
    /// Où lire les morceaux de cette tête : d'abord chez les gardiens qui l'ont rendue, puis
    /// chez les autres qui ont répondu.
    pub fn chez(&self, empreinte: &[u8; 32]) -> Vec<String> {
        let mut v: Vec<String> = self.par.iter().filter(|(_, e)| e.contains(empreinte)).map(|(u, _)| u.clone()).collect();
        v.extend(self.par.iter().filter(|(_, e)| !e.contains(empreinte)).map(|(u, _)| u.clone()));
        v
    }
}

pub fn lire(urls: &[String], home: &[u8; 32], world: &str, now: u64) -> Lecture {
    let s = sujet(home, world);
    let mut l = Lecture { tetes: Vec::new(), baux: Vec::new(), joint: false, par: Vec::new() };
    let mut vus = HashSet::new();
    for (url, evs, fini) in crate::depot::lire_chez_par(urls, &[adresse_tete(&s), adresse_bail(&s)]) {
        l.joint |= fini;
        let mut rendues = HashSet::new();
        for e in &evs {
            if let Some(t) = ouvrir_tete(&s, e, now) {
                rendues.insert(t.empreinte);
                if vus.insert(e.id.clone()) {
                    l.tetes.push(t);
                }
            } else if let Some(b) = ouvrir_bail(&s, e, now) {
                if vus.insert(e.id.clone()) {
                    l.baux.push(b);
                }
            }
        }
        if fini {
            l.par.push((url, rendues));
        }
    }
    // Un relais n'a qu'un bail par monde : le dernier (le plus récent début, puis rendu, puis
    // la plus tardive fin), même si des gardiens en gardent un plus ancien.
    l.baux.sort_by(|a, b| (a.1, a.0.since, a.0.rendu, a.0.until).cmp(&(b.1, b.0.since, b.0.rendu, b.0.until)).reverse());
    l.baux.dedup_by(|b, a| a.1 == b.1 && a.0.relay == b.0.relay);
    l
}

/// Les morceaux de cette tête, par lots ; `progres` est appelé à chaque lot (reçus, total).
pub fn lire_morceaux(urls: &[String], tete: &Tete, now: u64, progres: &mut dyn FnMut(u32, u32)) -> Option<HashMap<[u8; 32], Vec<u8>>> {
    lire_morceaux_de(urls, &sujet(&tete.home, &tete.world), &tete.pieces, now, progres)
}

/// (v442) Les morceaux de ces empreintes rangés au sujet `s` (la copie d'un monde, ou celle
/// d'une carte certifiée), par lots ; `progres` est appelé à chaque lot (reçus, total).
pub fn lire_morceaux_de(urls: &[String], s: &[u8; 32], pieces: &[[u8; 32]], now: u64, progres: &mut dyn FnMut(u32, u32)) -> Option<HashMap<[u8; 32], Vec<u8>>> {
    let mut got: HashMap<[u8; 32], Vec<u8>> = HashMap::new();
    let total = pieces.len() as u32;
    let mut manque: Vec<[u8; 32]> = pieces.to_vec();
    manque.dedup();
    // Un gardien à la fois, sur une connexion (pas les mêmes octets demandés à tous) : ce qui
    // manque chez l'un est demandé au suivant.
    for _essai in 0..2 {
        for url in urls {
            let par_adresse: HashMap<[u8; 32], [u8; 32]> = manque.iter().map(|h| (adresse_morceau(s, h), *h)).collect();
            let adresses: Vec<[u8; 32]> = manque.iter().map(|h| adresse_morceau(s, h)).collect();
            crate::depot::lire_lots_chez(url, &adresses, &mut |evs| {
                for e in evs {
                    let Some(h) = d::colis(e).and_then(|c| par_adresse.get(&c.adresse).copied()) else {
                        continue;
                    };
                    if let std::collections::hash_map::Entry::Vacant(v) = got.entry(h) {
                        if let Some(m) = ouvrir_morceau(s, &h, e, now) {
                            v.insert(m);
                        }
                    }
                }
                progres(pieces.iter().filter(|h| got.contains_key(*h)).count() as u32, total);
            });
            manque.retain(|h| !got.contains_key(h));
            if manque.is_empty() {
                return Some(got);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Des octets qui ne se compriment pas (le paquet est comprimé avant d'être coupé).
    fn bruit(graine: u64, n: usize) -> Vec<u8> {
        let mut x = graine.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (0..n)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as u8
            })
            .collect()
    }

    fn paquet(n: usize) -> Paquet {
        Paquet {
            info: gardes::Info {
                name: "L'île".into(),
                map: "ile".into(),
                map_sig: [3; 32],
                max_players: 0,
                creator: "Foxy".into(),
                server: "foxy/ile".into(),
            },
            entries: (0..n).map(|i| ([i as i32, 0], i as u64, bruit(i as u64, 700))).collect(),
            map: vec![9; 5000],
            settings: proto::ProvinceSettings::default(),
            seed: 5,
            terrain: 7,
            bags: vec![("fox".into(), bags::Bag::default())],
            modes: Vec::new(),
            keeper: "Foxy".into(),
            peak: 2,
            opened: 10,
            active: 20,
            suite: Suite::default(),
        }
    }

    fn tete(p: &Paquet, home: [u8; 32], version: u64, relay: u8, saved: u64) -> (Tete, Vec<Vec<u8>>) {
        let (morceaux, pieces, size) = decouper(p).unwrap();
        (
            Tete {
                home,
                world: p.info.server.clone(),
                version,
                parent: [0; 32],
                relay: [relay; 32],
                node: [relay; 32],
                saved,
                size,
                pieces,
                name: p.info.name.clone(),
                creator: p.info.creator.clone(),
                supprime: false,
                prive: false,
                gros: false,
            },
            morceaux,
        )
    }

    fn evs(objets: &[Objet]) -> Vec<nostr::Event> {
        objets.iter().map(|o| serde_json::from_str(&o.2).unwrap()).collect()
    }

    /// (v460) La suite d'une copie (l'état du monde que tient son relais) est relue avec le
    /// paquet. Un relais d'avant lit le même paquet, sans elle ; une copie d'avant (sans suite)
    /// se relit avec une suite vide, et donne les mêmes morceaux qu'avant.
    #[test]
    fn a_package_carries_its_suite_and_older_relays_skip_it() {
        use crate::servers::WorldState;
        let etat = WorldState {
            time: Some((0.0, 1_000, true)),
            weather: Some((2, u64::MAX, true)),
            spawn: Some([1.0, 64.0, 2.0, 0.0, 0.0]),
            positions: vec![("fox".into(), [3.5, 65.0, -4.25, 90.0, 0.0])],
            legend: None,
        };
        let sans = paquet(20);
        let mut p = sans.clone();
        p.suite.put(SECTION_ETAT, &etat);
        let relire = |p: &Paquet| {
            let (t, morceaux) = tete(p, [1; 32], 1, 1, 100);
            let m: HashMap<[u8; 32], Vec<u8>> = t.pieces.iter().copied().zip(morceaux.iter().cloned()).collect();
            let mut b = Vec::new();
            for h in &t.pieces {
                b.extend_from_slice(&m[h]);
            }
            use std::io::Read;
            let mut brut = Vec::new();
            flate2::read::DeflateDecoder::new(&b[..]).read_to_end(&mut brut).unwrap();
            (recoller(&t, &m).unwrap(), brut, t.pieces)
        };
        let (relu, brut, pieces) = relire(&p);
        assert_eq!(relu, p);
        assert_eq!(relu.suite.get::<WorldState>(SECTION_ETAT), Some(etat));
        assert_eq!(relu.suite.get::<WorldState>(99), None, "une section inconnue : rien");
        // Un relais d'avant : `from_bytes` lit le paquet et s'arrête là.
        let ancien: Paquet = postcard::from_bytes(&brut).unwrap();
        assert_eq!(ancien, sans);
        // Une copie sans suite : relue avec une suite vide, des morceaux à elle.
        let (relu, brut_sans, pieces_sans) = relire(&sans);
        assert_eq!(relu, sans);
        assert_eq!(brut_sans, postcard::to_allocvec(&sans).unwrap(), "les octets d'avant");
        assert_ne!(pieces, pieces_sans);
    }

    /// Un paquet coupé en morceaux, scellé, puis relu morceau par morceau : le même paquet ;
    /// un morceau d'un autre monde ou abîmé ne s'ouvre pas, et rien ne se lit en clair.
    #[test]
    fn a_world_package_is_sealed_in_pieces_and_read_back_whole() {
        let p = paquet(200);
        let home = [1; 32];
        let (t, morceaux) = tete(&p, home, 1, 1, 100);
        assert!(t.pieces.len() >= 5, "{} morceaux", t.pieces.len());
        let signer = SigningKey::from_bytes(&[4; 32]);
        let tout: Vec<(usize, Vec<u8>)> = morceaux.iter().cloned().enumerate().collect();
        let objets = sceller_version(&signer, &[4; 32], &t, &tout, 1000).unwrap();
        assert_eq!(objets.len(), t.pieces.len() + 1);
        assert!(objets.iter().all(|o| o.2.len() < 48 * 1024));
        let s = sujet(&home, &t.world);
        let lus = evs(&objets);
        let lue = lus.iter().find_map(|e| ouvrir_tete(&s, e, 1001)).expect("tête");
        assert_eq!(lue.tete, t);
        assert_eq!(lue.signe, signer.verifying_key().to_bytes());
        let mut got = HashMap::new();
        for h in &t.pieces {
            let m = lus.iter().find_map(|e| ouvrir_morceau(&s, h, e, 1001)).expect("morceau");
            got.insert(*h, m);
        }
        assert_eq!(recoller(&t, &got).unwrap(), p);
        // Un autre monde ne lit rien ici.
        let autre = sujet(&[2; 32], &t.world);
        assert!(lus.iter().all(|e| ouvrir_tete(&autre, e, 1001).is_none()));
        // Périmé : plus rien.
        assert!(lus.iter().all(|e| ouvrir_tete(&s, e, 1000 + VIE_S).is_none()));
        // Rien en clair chez le gardien.
        assert!(objets.iter().all(|o| !o.2.contains("Foxy") && !o.2.contains("foxy/ile")));
        // Un morceau qui manque : le paquet ne se recolle pas.
        got.remove(&t.pieces[1]);
        assert!(recoller(&t, &got).is_none());
    }

    /// La version qui gagne : la plus haute parmi celles signées par le relais du monde ou un
    /// relais connu ; à version égale, la plus récente, puis la plus petite clé de relais. Une
    /// tête d'un inconnu ne compte pas, même plus haute.
    #[test]
    fn the_newest_version_from_a_known_relay_wins() {
        let p = paquet(3);
        let home = [1; 32];
        let (racine, connu, inconnu) = (SigningKey::from_bytes(&[10; 32]), SigningKey::from_bytes(&[11; 32]), SigningKey::from_bytes(&[12; 32]));
        let c = Confiance {
            home,
            racine: racine.verifying_key().to_bytes(),
            cles: [([2; 32], connu.verifying_key().to_bytes())].into_iter().collect(),
        };
        let s = sujet(&home, &p.info.server);
        let lue = |k: &SigningKey, v: u64, relay: u8, saved: u64| {
            let (t, _) = tete(&p, home, v, relay, saved);
            let o = sceller_version(k, &k.to_bytes(), &t, &[], 2000).unwrap();
            ouvrir_tete(&s, &evs(&o)[0], 2001).unwrap()
        };
        let lues = vec![lue(&racine, 1, 1, 100), lue(&connu, 2, 2, 200), lue(&inconnu, 9, 3, 300)];
        let g = choisir(&lues, &c).unwrap();
        assert_eq!((g.tete.version, g.tete.relay), (2, [2; 32]));
        // Un relais connu qui signe à la place d'un autre (ou du relais du monde) : pas lu.
        let lues = vec![lue(&racine, 1, 1, 100), lue(&connu, 5, 1, 500), lue(&connu, 6, 3, 600), lue(&racine, 7, 2, 700)];
        assert_eq!(choisir(&lues, &c).unwrap().tete.version, 1);
        // Deux relais l'ont servi en même temps : la plus récente, puis la plus petite clé.
        let lues = vec![lue(&racine, 3, 1, 400), lue(&connu, 3, 2, 300)];
        assert_eq!(choisir(&lues, &c).unwrap().tete.relay, [1; 32]);
        let lues = vec![lue(&racine, 3, 1, 300), lue(&connu, 3, 2, 400)];
        assert_eq!(choisir(&lues, &c).unwrap().tete.relay, [2; 32]);
        let lues = vec![lue(&racine, 3, 1, 400), lue(&connu, 3, 2, 400)];
        assert_eq!(choisir(&lues, &c).unwrap().tete.relay, [1; 32]);
        // Par rapport à ce qu'on a : la même (même empreinte) n'est pas plus récente ; une
        // plus haute l'est ; une plus basse non.
        let l = lue(&racine, 3, 1, 400);
        assert!(!plus_recente(&l, Some((3, l.empreinte, 400, [1; 32]))));
        assert!(plus_recente(&l, Some((2, [0; 32], 900, [1; 32]))));
        assert!(!plus_recente(&l, Some((4, [0; 32], 100, [1; 32]))));
        assert!(plus_recente(&l, None));
    }

    /// Une tête qui retire le monde (supprimé, plus public) ne compte que signée par le relais
    /// du monde : un relais connu qui en pose une, même plus haute, ne le fait pas disparaître ;
    /// celle de son relais passe devant la version d'un autre.
    #[test]
    fn only_the_world_relay_can_withdraw_it_from_the_depot() {
        let p = paquet(3);
        let home = [1; 32];
        let (racine, connu) = (SigningKey::from_bytes(&[10; 32]), SigningKey::from_bytes(&[11; 32]));
        let c = Confiance {
            home,
            racine: racine.verifying_key().to_bytes(),
            cles: [([2; 32], connu.verifying_key().to_bytes())].into_iter().collect(),
        };
        let s = sujet(&home, &p.info.server);
        let lue = |k: &SigningKey, v: u64, relay: u8, supprime: bool, prive: bool| {
            let (mut t, _) = tete(&p, home, v, relay, 100 + v);
            t.supprime = supprime;
            t.prive = prive;
            if t.retire() {
                t.pieces.clear();
            }
            let o = sceller_version(k, &k.to_bytes(), &t, &[], 2000).unwrap();
            ouvrir_tete(&s, &evs(&o)[0], 2001).unwrap()
        };
        // Un relais connu qui dit « supprimé » ou « plus public » : pas lu.
        let lues = vec![lue(&racine, 2, 1, false, false), lue(&connu, 5, 2, true, false), lue(&connu, 6, 2, false, true)];
        let g = choisir(&lues, &c).unwrap();
        assert_eq!(g.tete.version, 2);
        assert!(!g.tete.retire());
        // Son relais : lu, et devant la version d'un autre relais.
        let lues = vec![lue(&connu, 3, 2, false, false), lue(&racine, 4, 1, false, true)];
        let g = choisir(&lues, &c).unwrap();
        assert!(g.tete.prive && g.tete.pieces.is_empty());
        assert_eq!(g.empreinte, empreinte_tete(&g.tete));
        let lues = vec![lue(&connu, 3, 2, false, false), lue(&racine, 4, 1, true, false)];
        assert!(choisir(&lues, &c).unwrap().tete.supprime);
    }

    /// Le bail qui compte : le plus ancien encore valable, puis la plus petite clé ; un bail
    /// rendu, périmé, d'un inconnu ou daté de trop loin ne compte pas.
    #[test]
    fn the_oldest_valid_lease_from_a_known_relay_counts() {
        let racine = [10; 32];
        // (Le relais du monde : [2; 32] ; connu : [3; 32] et [4; 32].)
        let c = Confiance {
            home: [2; 32],
            racine,
            cles: [([3; 32], [11; 32]), ([4; 32], [13; 32]), ([5; 32], [14; 32])].into_iter().collect(),
        };
        let b = |relay: u8, since: u64, until: u64| Bail {
            home: [1; 32],
            world: "foxy/ile".into(),
            relay: [relay; 32],
            node: [relay; 32],
            since,
            until,
            version: 1,
            rendu: false,
        };
        let now = 1000;
        let baux = vec![
            (b(3, 950, now + BAIL_S - 1), [11; 32]),
            (Bail { rendu: true, ..b(2, 900, now + 2) }, racine), // rendu
            (b(1, 800, now + 3), [12; 32]),                        // inconnu
            (b(4, 950, now + BAIL_S), [13; 32]),
            (b(5, 960, now + BAIL_S * 3), [14; 32]), // trop loin
            (b(2, 700, now), racine),                // fini
            (b(4, 600, now + 3), [11; 32]),          // signé par un autre que lui
        ];
        assert_eq!(bail_gagnant(&baux, &c, now).unwrap().relay, [3; 32]);
        assert!(bail_gagnant(&baux[1..3], &c, now).is_none());
        // Le relais du monde passe devant, même arrivé après.
        let mut avec = baux.clone();
        avec.push((b(2, 990, now + 3), racine));
        assert_eq!(bail_gagnant(&avec, &c, now).unwrap().relay, [2; 32]);
    }

    /// Un bail perdu (ni rendu ni refait) bloque tant qu'aucune version ne le couvre : une de
    /// son relais faite après son début, ou d'un autre faite après sa fin ; (v466) ou d'un
    /// autre, plus haute que celle d'où il repartait, faite depuis son début (la suite du monde
    /// repris par son relais de secours). Le sien ne compte pas pour soi ; un bail rendu,
    /// encore valable, ou d'un inconnu non plus.
    #[test]
    fn a_relay_that_died_serving_a_world_holds_it_until_a_newer_version_covers_it() {
        let p = paquet(2);
        let home = [1; 32];
        let (racine, connu) = (SigningKey::from_bytes(&[10; 32]), SigningKey::from_bytes(&[11; 32]));
        let r = racine.verifying_key().to_bytes();
        let k = connu.verifying_key().to_bytes();
        let c = Confiance { home, racine: r, cles: [([3; 32], k)].into_iter().collect() };
        let s = sujet(&home, &p.info.server);
        let lue = |key: &SigningKey, v: u64, relay: u8, saved: u64| {
            let (t, _) = tete(&p, home, v, relay, saved);
            let o = sceller_version(key, &key.to_bytes(), &t, &[], 2000).unwrap();
            ouvrir_tete(&s, &evs(&o)[0], 2001).unwrap()
        };
        let bail = |relay: u8, since: u64, until: u64, rendu: bool| Bail {
            home,
            world: p.info.server.clone(),
            relay: [relay; 32],
            node: [relay; 32],
            since,
            until,
            version: 1,
            rendu,
        };
        let now = 2000;
        // B (le relais du monde, [1; 32]) s'est éteint en le servant (de 1500 à 1600).
        let baux = vec![(bail(1, 1500, 1600, false), r)];
        let vieille = vec![lue(&racine, 1, 1, 1400)];
        assert!(bail_perdu(&baux, &vieille, &c, &[9; 32], now).is_some());
        // Pour lui-même : pas perdu.
        assert!(bail_perdu(&baux, &vieille, &c, &[1; 32], now).is_none());
        // Il a posé une version après le début de son bail : couvert.
        let sienne = vec![lue(&racine, 2, 1, 1580)];
        assert!(bail_perdu(&baux, &sienne, &c, &[9; 32], now).is_none());
        // Un autre relais, une version faite pendant son bail, pas plus haute que celle d'où il
        // repartait : pas couvert ; après : couvert.
        let pendant = vec![lue(&connu, 1, 3, 1590)];
        assert!(bail_perdu(&baux, &pendant, &c, &[9; 32], now).is_some());
        let apres = vec![lue(&connu, 2, 3, 1700)];
        assert!(bail_perdu(&baux, &apres, &c, &[9; 32], now).is_none());
        // (v466) Plus haute, faite depuis le début de son bail (la suite du monde repris par son
        // relais de secours, posée par le relais du PC qui le tenait) : couvert. Faite avant son
        // début : non.
        let suite = vec![lue(&connu, 2, 3, 1590)];
        assert!(bail_perdu(&baux, &suite, &c, &[9; 32], now).is_none());
        let avant = vec![lue(&connu, 2, 3, 1450)];
        assert!(bail_perdu(&baux, &avant, &c, &[9; 32], now).is_some());
        // Rendu, encore valable, ou d'un inconnu : rien de perdu.
        let autres = vec![
            (bail(1, 1500, 1600, true), r),
            (bail(3, 1900, now + 5, false), k),
            (bail(5, 1500, 1600, false), [12; 32]),
        ];
        assert!(bail_perdu(&autres, &vieille, &c, &[9; 32], now).is_none());
    }
}
