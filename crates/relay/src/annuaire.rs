//! (v442) La liste des mondes publics d'un relais, au dépôt : « même si Foxy est plus connecté je
//! dois pouvoir voir son monde dans la liste et lui le mien » (Viendax, 30 novembre). Depuis la
//! v432 un monde public endormi a sa copie chez les gardiens, et tout relais sait le rouvrir.
//! Mais pour le montrer dans sa liste, un PC devait avoir vu la liste de l'autre au moins une
//! fois, les deux jeux allumés en même temps : deux PC qui ne servent jamais ensemble ne se
//! voyaient pas.
//!
//! **Ce qui est posé.** Chaque relais pose au dépôt la liste de ses mondes publics qui y ont
//! une copie (`depot::ANNUAIRE` : pour chacun sa clé, son nom, son créateur, sa carte, son
//! record et sa dernière activité ; et le nœud du relais, pour le joindre quand il revient),
//! signée par sa clé de signature, scellée pour qui connaît sa clé de canal (celle de la liste
//! des relais). Elle est reposée quand elle change, et toutes les semaines.
//!
//! **Qui la lit.** Un relais lit celle des relais dont il connaît la clé de signature (apprise
//! en leur parlant, relais fédérés, et gardée) : au lancement, toutes les demi-heures, et quand
//! un joueur regarde la liste des mondes (au plus toutes les cinq minutes). Une liste ne compte
//! que signée par le relais qu'elle nomme. Le jeu montre ces mondes endormis, « relais éteint,
//! réveil par le dépôt », pour les relais qui ne répondent pas (`Request::StoredServers`).
//!
//! **Ce qui n'y est pas.** Les mondes fermés (liste d'invités), ni rien sur les joueurs : ce
//! que la liste publique d'un relais dit déjà à n'importe quel autre relais. Les gardiens n'y
//! voient qu'une adresse et du bruit.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

use ed25519_dalek::SigningKey;
use minelib_net::depot as d;
use minelib_net::{nostr, proto};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{stockes, unix_now, State};

/// Au plus tant de mondes dans la liste (les plus récemment actifs).
pub const MONDES_MAX: usize = 100;
/// Tous les combien les listes des autres relais sont relues ; au plus tôt, quand un joueur
/// regarde la liste des mondes.
const RELIRE_S: u64 = if cfg!(test) { 3 } else { 1800 };
const RELIRE_VITE_S: u64 = if cfg!(test) { 1 } else { 300 };
const REESSAI_S: u64 = if cfg!(test) { 1 } else { 60 };
/// La sienne, inchangée, est reposée toutes les semaines.
const REPOSER_S: u64 = 7 * 86_400;
/// Au plus tant de relais dont on lit la liste (les derniers appris d'abord n'importe pas :
/// un PC en connaît quelques-uns).
const RELAIS_MAX: usize = 32;

/// Un monde public d'un relais.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Fiche {
    pub world: String,
    pub name: String,
    pub creator: String,
    pub map: String,
    pub peak: u32,
    pub active: u64,
    pub opened: u64,
    pub keeper: String,
}

/// La liste d'un relais.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Annuaire {
    /// Sa clé de canal (celle de la liste des relais), son nœud, son nom.
    pub home: [u8; 32],
    pub node: [u8; 32],
    pub name: String,
    /// Quand elle a été faite (secondes depuis 1970).
    pub saved: u64,
    pub mondes: Vec<Fiche>,
}

pub fn adresse(home: &[u8; 32]) -> [u8; 32] {
    d::adresse(d::ANNUAIRE, home)
}

/// La liste scellée, signée par le relais qui la pose.
pub fn sceller(signer: &SigningKey, seed: &[u8; 32], a: &Annuaire, now: u64) -> Option<stockes::Objet> {
    stockes::objet(d::ANNUAIRE, &a.home, adresse(&a.home), signer, seed, postcard::to_allocvec(a).ok()?, now)
}

/// La liste du relais `home`, si c'en est une : son contenu et la clé qui l'a signée.
pub fn ouvrir(home: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<(Annuaire, [u8; 32])> {
    let c = d::colis(ev)?;
    if c.adresse != adresse(home) || c.expire <= now {
        return None;
    }
    let f = d::ouvrir(&d::cle(d::ANNUAIRE, home), &c.scelle).ok()?;
    if f.genre != d::ANNUAIRE || f.serie != c.serie || f.expire != c.expire {
        return None;
    }
    let mut a: Annuaire = postcard::from_bytes(&f.corps).ok()?;
    if a.home != *home || a.saved > now + 600 {
        return None;
    }
    a.mondes.truncate(MONDES_MAX);
    Some((a, f.auteur))
}

/// Ce qui compte dans une liste pour savoir s'il faut la reposer : son relais, et pour chaque
/// monde sa clé, son nom, son créateur, sa carte et la version de sa copie au dépôt
/// (`versions`, dans l'ordre des mondes). Pas son heure, ni le record ni la dernière activité
/// de ses mondes : ils bougent chaque minute tant qu'un monde est ouvert, et partent avec la
/// liste quand le monde se rendort (sa version change alors).
fn empreinte(a: &Annuaire, versions: &[u64]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(a.home);
    h.update(a.node);
    h.update(a.name.as_bytes());
    for (i, f) in a.mondes.iter().enumerate() {
        for t in [&f.world, &f.name, &f.creator, &f.map] {
            h.update((t.len() as u32).to_le_bytes());
            h.update(t.as_bytes());
        }
        h.update(versions.get(i).copied().unwrap_or(0).to_le_bytes());
    }
    h.finalize().into()
}

#[derive(Default)]
pub struct Annuaires {
    path: PathBuf,
    /// Les listes des autres relais, lues et vérifiées (par clé de canal).
    pub lus: HashMap<[u8; 32], Annuaire>,
    /// La sienne : l'empreinte de la dernière posée, et quand.
    posee: ([u8; 32], u64),
    /// (Pas gardé.) Dernière lecture où un gardien a répondu, dernière essayée, lecture
    /// demandée par un joueur, pose en cours, et pas de pose avant.
    lu: u64,
    essaye: u64,
    voulu: bool,
    en_pose: bool,
    pose_pas_avant: u64,
}

#[derive(Serialize, Deserialize, Default)]
struct Fichier {
    lus: Vec<Annuaire>,
    posee: ([u8; 32], u64),
}

impl Annuaires {
    pub fn open(path: PathBuf) -> Self {
        let f: Fichier = std::fs::read(&path).ok().and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        Self {
            path,
            lus: f.lus.into_iter().map(|a| (a.home, a)).collect(),
            posee: f.posee,
            ..Default::default()
        }
    }

    pub fn save(&self) {
        let f = Fichier {
            lus: self.lus.values().cloned().collect(),
            posee: self.posee,
        };
        if let Ok(b) = postcard::to_allocvec(&f) {
            let _ = crate::accounts::write_atomic(&self.path, &b);
        }
    }

    /// Un joueur regarde la liste des mondes : relues bientôt.
    pub fn regarde(&mut self) {
        self.voulu = true;
    }

    /// Les mondes de ces listes, comme les donne la liste des serveurs : endormis, avec de quoi
    /// retrouver leur relais ; `id` : quand ce relais a fait sa liste (le jeu s'en sert pour
    /// savoir laquelle est la plus récente, puis le remet à zéro). Une liste vide donne une
    /// fiche sans monde (`world` vide) : le jeu apprend ainsi que ce relais n'a plus de monde
    /// public.
    pub fn entrees(&self, moi: &[u8; 32]) -> Vec<proto::ServerEntry> {
        let mut v = Vec::new();
        let vide = Fiche {
            world: String::new(),
            name: String::new(),
            creator: String::new(),
            map: String::new(),
            peak: 0,
            active: 0,
            opened: 0,
            keeper: String::new(),
        };
        let mut listes: Vec<&Annuaire> = self.lus.values().filter(|a| a.home != *moi).collect();
        listes.sort_by_key(|a| a.home);
        for a in listes {
            let une = [vide.clone()];
            let mondes: &[Fiche] = if a.mondes.is_empty() { &une } else { &a.mondes };
            for f in mondes {
                v.push(proto::ServerEntry {
                    id: a.saved,
                    host: f.creator.clone(),
                    name: f.name.clone(),
                    map: f.map.clone(),
                    players: 0,
                    max_players: 0,
                    region: a.name.clone(),
                    relay_node: a.node,
                    relay_key: a.home,
                    relay_addr: String::new(),
                    peak: f.peak,
                    active: f.active,
                    opened: f.opened,
                    asleep: true,
                    keeper: f.keeper.clone(),
                    world: f.world.clone(),
                    creator: f.creator.clone(),
                });
            }
        }
        v.truncate(400);
        v
    }
}

/// La liste de ce relais telle qu'elle doit être au dépôt : ses mondes publics qui y ont une
/// copie (pas ceux d'un autre relais rouverts ici), et son empreinte.
fn la_mienne(st: &State, now: u64) -> (Annuaire, [u8; 32]) {
    let own = st.id.noise_public;
    let mut mondes: Vec<Fiche> = crate::local_servers(st, 1, None)
        .into_iter()
        .filter(|e| !e.world.is_empty())
        .filter(|e| st.stockes.home_of(&e.world).is_none_or(|h| h == own))
        .filter(|e| st.stockes.au_depot(&e.world) && !st.stockes.retire(&e.world))
        .map(|e| Fiche {
            world: e.world,
            name: e.name,
            creator: e.creator,
            map: e.map,
            peak: e.peak,
            active: e.active,
            opened: e.opened,
            keeper: e.keeper,
        })
        .collect();
    // (Les plus récemment actifs si la liste déborde ; puis rangés par clé : l'ordre ne change
    // pas quand on y joue.)
    mondes.sort_by(|a, b| b.active.cmp(&a.active).then(a.world.cmp(&b.world)));
    mondes.truncate(MONDES_MAX);
    mondes.sort_by(|a, b| a.world.cmp(&b.world));
    let versions: Vec<u64> = mondes.iter().map(|f| st.stockes.mondes.get(&f.world).map_or(0, |m| m.version)).collect();
    let a = Annuaire {
        home: own,
        node: st.fast.own_node().unwrap_or([0; 32]),
        name: st.cfg.name.clone(),
        saved: now,
        mondes,
    };
    let e = empreinte(&a, &versions);
    (a, e)
}

/// Un tour du fil (appelé par celui des cartes certifiées) : pose la liste de ce relais si
/// elle a changé, relit celles des autres s'il est temps. Jamais verrou tenu dehors.
pub(crate) fn tour(state: &Mutex<State>) {
    pose(state);
    lecture(state);
}

fn pose(state: &Mutex<State>) {
    let now = unix_now();
    let (objet, urls, e, n) = {
        let mut st = state.lock().unwrap();
        if st.annuaires.en_pose || now < st.annuaires.pose_pas_avant {
            return;
        }
        let (a, e) = la_mienne(&st, now);
        let (avant, quand) = st.annuaires.posee;
        // Rien à dire tant qu'aucun monde public n'a été posé (un relais sans monde public ne
        // pose pas de liste) ; une liste qui se vide, elle, est posée (ses mondes s'en vont
        // des listes des autres).
        if (avant == [0; 32] && a.mondes.is_empty()) || (avant == e && now.saturating_sub(quand) < REPOSER_S) {
            return;
        }
        let seed = st.id.sign_seed;
        let Some(objet) = sceller(&SigningKey::from_bytes(&seed), &seed, &a, now) else {
            return;
        };
        let tous = st.depot.meilleurs(stockes::LECTEURS);
        let urls = st.depot.debit_pour(&tous, 1, stockes::COPIES_LISTES, now);
        if urls.is_empty() {
            return;
        }
        st.annuaires.en_pose = true;
        (objet, urls, e, a.mondes.len())
    };
    let chez = crate::depot::poser_chez(&urls, &[objet]);
    let mut st = state.lock().unwrap();
    st.annuaires.en_pose = false;
    if chez == 0 {
        st.annuaires.pose_pas_avant = now + REESSAI_S * 5;
        log::warn!("liste des mondes publics : pas posée au dépôt (aucun gardien ne l'a prise), réessayée plus tard");
        return;
    }
    st.annuaires.posee = (e, now);
    // (Jamais plus d'une pose par minute, quoi qu'il change.)
    st.annuaires.pose_pas_avant = now + REESSAI_S;
    st.annuaires.save();
    log::info!("liste des mondes publics posée au dépôt : {n} monde(s), gardée par {chez} gardien(s)");
}

fn lecture(state: &Mutex<State>) {
    let now = unix_now();
    let (urls, relais) = {
        let mut st = state.lock().unwrap();
        let a = &st.annuaires;
        if now.saturating_sub(a.essaye) < REESSAI_S {
            return;
        }
        let du = now.saturating_sub(a.lu) >= RELIRE_S || (a.voulu && now.saturating_sub(a.lu) >= RELIRE_VITE_S);
        if !du {
            return;
        }
        st.annuaires.essaye = now;
        st.annuaires.voulu = false;
        let own = st.id.noise_public;
        let mut relais: Vec<([u8; 32], [u8; 32])> = st.stockes.signes.iter().filter(|(k, _)| **k != own).map(|(k, v)| (*k, *v)).collect();
        relais.sort_unstable();
        relais.truncate(RELAIS_MAX);
        (st.depot.meilleurs(stockes::LECTEURS), relais)
    };
    // (Aucun relais connu pour l'instant : revu dans une minute, sans rien demander dehors.)
    if relais.is_empty() {
        return;
    }
    let adresses: Vec<[u8; 32]> = relais.iter().map(|(k, _)| adresse(k)).collect();
    let lus = crate::depot::lire_chez_par(&urls, &adresses);
    let joint = lus.iter().any(|(_, _, fini)| *fini);
    let mut trouves: HashMap<[u8; 32], Annuaire> = HashMap::new();
    for e in lus.iter().flat_map(|(_, e, _)| e.iter()) {
        for (home, signe) in &relais {
            // Signée par ce relais-là, et par personne d'autre.
            let Some((a, par)) = ouvrir(home, e, now) else {
                continue;
            };
            if par != *signe {
                continue;
            }
            if trouves.get(home).is_none_or(|x| a.saved > x.saved) {
                trouves.insert(*home, a);
            }
        }
    }
    let mut st = state.lock().unwrap();
    if !joint {
        return;
    }
    st.annuaires.lu = now;
    let mut change = false;
    for (home, a) in trouves {
        if st.annuaires.lus.get(&home).is_none_or(|x| a.saved > x.saved) {
            log::info!(
                "liste des mondes publics du relais « {} » lue au dépôt : {} monde(s)",
                a.name,
                a.mondes.len()
            );
            st.annuaires.lus.insert(home, a);
            change = true;
        }
    }
    // Un relais dont on ne connaît plus la clé de signature, ou une liste plus vieille que ce
    // que les gardiens gardent (les copies de ses mondes s'y sont éteintes aussi) : elle ne
    // sert plus.
    let connus: Vec<[u8; 32]> = relais.iter().map(|(k, _)| *k).collect();
    let n = st.annuaires.lus.len();
    st.annuaires.lus.retain(|k, a| connus.contains(k) && now.saturating_sub(a.saved) < stockes::VIE_S);
    if change || st.annuaires.lus.len() != n {
        st.annuaires.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une liste ne s'ouvre que pour son relais, signée par qui l'a posée (à celui qui lit de
    /// vérifier que c'est bien lui) ; son empreinte ne dépend pas de son heure.
    #[test]
    fn a_world_list_opens_only_for_its_relay() {
        let seed = [3u8; 32];
        let signer = SigningKey::from_bytes(&seed);
        let mut a = Annuaire {
            home: [5; 32],
            node: [6; 32],
            name: "PC de Fox".into(),
            saved: 1000,
            mondes: vec![Fiche {
                world: "fox/ile".into(),
                name: "Île".into(),
                creator: "Fox".into(),
                map: "monde".into(),
                peak: 3,
                active: 900,
                opened: 100,
                keeper: String::new(),
            }],
        };
        let (_, _, json) = sceller(&signer, &seed, &a, 1000).unwrap();
        let ev: nostr::Event = serde_json::from_str(&json).unwrap();
        let (lu, par) = ouvrir(&[5; 32], &ev, 1001).unwrap();
        assert_eq!(lu, a);
        assert_eq!(par, signer.verifying_key().to_bytes());
        assert!(ouvrir(&[4; 32], &ev, 1001).is_none(), "pas celle d'un autre relais");
        assert!(ouvrir(&[5; 32], &ev, 1000 + stockes::VIE_S + 1).is_none(), "périmée");
        // Une liste qui en nomme un autre que celui de son adresse : écartée.
        let mut faux = a.clone();
        faux.home = [4; 32];
        let corps = postcard::to_allocvec(&faux).unwrap();
        let (_, _, json) = stockes::objet(d::ANNUAIRE, &[5; 32], adresse(&[5; 32]), &signer, &seed, corps, 1000).unwrap();
        let ev: nostr::Event = serde_json::from_str(&json).unwrap();
        assert!(ouvrir(&[5; 32], &ev, 1001).is_none());
        // Son empreinte : ni son heure, ni le record ou l'activité d'un monde (ils bougent
        // chaque minute quand on y joue) ne la changent ; un nom, ou la version de la copie
        // d'un monde au dépôt, oui.
        let e = empreinte(&a, &[1]);
        a.saved = 2000;
        a.mondes[0].peak = 4;
        a.mondes[0].active = 950;
        assert_eq!(empreinte(&a, &[1]), e);
        assert_ne!(empreinte(&a, &[2]), e);
        let mut autre = a.clone();
        autre.mondes[0].name = "Îlot".into();
        assert_ne!(empreinte(&autre, &[1]), e);
        // Ce que le jeu en reçoit : endormi, avec son relais, et l'heure de la liste.
        let mut s = Annuaires::default();
        s.lus.insert(a.home, a.clone());
        let l = s.entrees(&[9; 32]);
        assert_eq!(l.len(), 1);
        assert!(l[0].asleep && l[0].relay_key == [5; 32] && l[0].relay_node == [6; 32] && l[0].id == 2000);
        assert!(s.entrees(&[5; 32]).is_empty(), "jamais la sienne");
        // Une liste vide : une fiche sans monde, pour que le jeu l'apprenne.
        a.mondes.clear();
        a.saved = 3000;
        s.lus.insert(a.home, a);
        let l = s.entrees(&[9; 32]);
        assert!(l.len() == 1 && l[0].world.is_empty() && l[0].id == 3000 && l[0].relay_key == [5; 32]);
    }
}
