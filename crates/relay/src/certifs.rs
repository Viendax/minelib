//! (v442) Les cartes FPS certifiées, d'un relais à l'autre : « sur mon compte Foxy je ne vois pas
//! les cartes certifiées » (Viendax, 5 décembre). Depuis la v427 chaque PC est son propre
//! relais, et la certification n'était gardée que par le relais où elle avait été faite
//! (`certifiees.bin`) : celles de Fox n'existaient que sur son PC.
//!
//! **La liste signée.** Le jeu de celui qui certifie range au dépôt la liste des cartes qu'il
//! certifie (`depot::CERTIFS` : leur signature et leur nom), signée par la clé de son compte
//! (elle ne quitte pas son jeu), ou par la clé du propriétaire pour ses actes. Chaque relais la
//! relit chez les gardiens : au lancement, puis toutes les demi-heures, et quand un joueur
//! regarde la liste des cartes (au plus toutes les cinq minutes).
//!
//! **Qui est cru.** Les mêmes que `may_certify` : une clé du propriétaire (`proto::owner_keys`) ;
//! tant qu'aucune n'est inscrite, la clé du compte `proto::CERTIFIER` telle que ce relais la
//! connaît (son registre, sinon les relais fédérés, la même chez tous) ; et les comptes à qui
//! l'un d'eux a donné le droit de certifier (`depot::DROITS`). Une liste signée par un autre
//! n'est pas lue.
//!
//! **Les cartes elles-mêmes.** Un relais qui a une carte certifiée en pose une copie au dépôt :
//! une tête (`depot::CARTE` : ses morceaux) et ses morceaux de 30 Kio (`depot::MORCEAU`), le
//! tout rangé sous la signature de la carte. Un relais qui ne l'a pas la prend là : elle ne
//! compte que si ses octets ont bien cette signature (`maps::check`), quel que soit celui qui
//! l'a posée. Elle entre alors dans la liste FPS de ce relais, certifiée, téléchargeable comme
//! les autres, même quand le PC de celui qui l'a certifiée est éteint.
//!
//! **Pour les bénévoles.** Une carte certifiée fait 1 à 6 morceaux (25 à 170 Ko en écriture
//! compacte), posés chez `stockes::COPIES_LISTES` gardiens, dans leur débit de l'heure ; une carte de
//! plus d'un Mio comprimée n'est pas posée. Une copie n'est reposée que si le dépôt n'en a pas
//! de plus récente que vingt jours. (v511) Elle passe par le dépôt de ce relais
//! (`depot::Store::pose_pour_tous`) : revue et recopiée dès qu'un gardien en perd un morceau.
//!
//! **Ce que ça ne fait pas.** Retirer sa certification à une carte la retire de la liste
//! signée ; les relais l'apprennent à leur lecture suivante. La carte elle-même reste là où
//! elle a été prise (une carte FPS comme les autres), et sa copie au dépôt s'éteint seule.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use ed25519_dalek::SigningKey;
use minelib_net::depot as d;
use minelib_net::{crypto, nostr, proto};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{maps, partage, stockes, unix_now, State};

/// Tous les combien ce fil regarde s'il y a à faire.
const TOUR: Duration = Duration::from_millis(if cfg!(test) { 300 } else { 5000 });
/// Tous les combien les listes sont relues chez les gardiens ; et au plus tôt, quand un joueur
/// regarde la liste des cartes.
pub const RELIRE_S: u64 = if cfg!(test) { 3 } else { 1800 };
pub const RELIRE_VITE_S: u64 = if cfg!(test) { 1 } else { 300 };
/// Après une lecture où aucun gardien n'a répondu : pas avant.
const REESSAI_S: u64 = if cfg!(test) { 1 } else { 60 };
/// Une copie de carte plus grosse, une fois comprimée, n'est pas posée.
pub const CARTE_MAX: usize = 1 << 20;
/// La copie d'une carte n'est reposée que si le dépôt n'en a pas d'aussi récente.
pub const REPOSER_S: u64 = 20 * 86_400;
/// Têtes essayées pour une carte (la plus récente d'abord) : une tête fausse coûte ses
/// morceaux, pas plus.
const TETES: usize = 3;
/// Une carte qu'on n'a pas pu prendre : réessayée après ce délai, doublé à chaque échec
/// (une heure au plus).
const MANQUE_S: u64 = if cfg!(test) { 1 } else { 60 };

/// Une liste lue : sa série et ses cartes (signature, nom).
pub type Liste = (u64, Vec<([u8; 32], String)>);

/// La tête de la copie d'une carte au dépôt.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tete {
    pub sig: [u8; 32],
    pub name: String,
    pub author: String,
    /// Quand elle a été posée (secondes depuis 1970).
    pub saved: u64,
    /// Taille de la copie comprimée, et les empreintes de ses morceaux, dans l'ordre.
    pub size: u64,
    pub pieces: Vec<[u8; 32]>,
}

/// Le sujet d'une carte au dépôt : d'où se tirent ses adresses et ses clés. Qui connaît la
/// signature de la carte (elle est dans la liste signée) sait la lire.
pub fn sujet(sig: &[u8; 32]) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(b"minelib/carte/v1");
    h.update(sig);
    h.finalize().into()
}

pub fn adresse_tete(s: &[u8; 32]) -> [u8; 32] {
    d::adresse(d::CARTE, s)
}

/// Les octets d'une carte (tels que le relais les garde), comprimés et coupés en morceaux,
/// avec leurs empreintes ; `None` : trop gros pour le dépôt.
pub fn decouper(bytes: &[u8]) -> Option<stockes::Decoupe> {
    use std::io::Write;
    let mut z = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
    z.write_all(bytes).ok()?;
    let b = z.finish().ok()?;
    if b.is_empty() || b.len() > CARTE_MAX {
        return None;
    }
    let morceaux: Vec<Vec<u8>> = b.chunks(stockes::PIECE).map(<[u8]>::to_vec).collect();
    let hashes = morceaux.iter().map(|m| Sha256::digest(m).into()).collect();
    Some((morceaux, hashes, b.len() as u64))
}

/// Les morceaux remis ensemble, dans l'ordre de la tête : les octets de la carte.
pub fn recoller(tete: &Tete, morceaux: &HashMap<[u8; 32], Vec<u8>>) -> Option<Vec<u8>> {
    let mut b = Vec::with_capacity(tete.size as usize);
    for h in &tete.pieces {
        b.extend_from_slice(morceaux.get(h)?);
    }
    if b.len() as u64 != tete.size {
        return None;
    }
    use std::io::Read;
    let max = proto::MAP_MAX;
    let mut brut = Vec::new();
    flate2::read::DeflateDecoder::new(&b[..]).take(max + 1).read_to_end(&mut brut).ok()?;
    (brut.len() as u64 <= max).then_some(brut)
}

/// Une tête de cette carte, si c'en est une de la bonne forme (qui l'a signée n'importe pas :
/// la carte se vérifie par sa signature).
pub fn ouvrir_tete(sig: &[u8; 32], ev: &nostr::Event, now: u64) -> Option<Tete> {
    let s = sujet(sig);
    let c = d::colis(ev)?;
    if c.adresse != adresse_tete(&s) || c.expire <= now {
        return None;
    }
    let f = d::ouvrir(&d::cle(d::CARTE, &s), &c.scelle).ok()?;
    if f.genre != d::CARTE || f.serie != c.serie || f.expire != c.expire {
        return None;
    }
    let t: Tete = postcard::from_bytes(&f.corps).ok()?;
    let max = CARTE_MAX.div_ceil(stockes::PIECE);
    (t.sig == *sig && !t.pieces.is_empty() && t.pieces.len() <= max && t.size as usize <= CARTE_MAX && t.saved <= now + 600)
        .then_some(t)
}

/// Les objets de la copie d'une carte : ses morceaux, puis sa tête, signés par ce relais.
pub fn sceller(signer: &SigningKey, seed: &[u8; 32], tete: &Tete, morceaux: &[Vec<u8>], now: u64) -> Option<Vec<stockes::Objet>> {
    let s = sujet(&tete.sig);
    let mut out = Vec::new();
    for (m, h) in morceaux.iter().zip(&tete.pieces) {
        out.push(stockes::objet(d::MORCEAU, &s, stockes::adresse_morceau(&s, h), signer, seed, m.clone(), now)?);
    }
    out.push(stockes::objet(d::CARTE, &s, adresse_tete(&s), signer, seed, postcard::to_allocvec(tete).ok()?, now)?);
    Some(out)
}

// ───────────────────────────── Ce que garde le relais ─────────────────────────────

#[derive(Default)]
pub struct Certifs {
    path: PathBuf,
    /// Les listes lues et vérifiées, par compte qui certifie (sa clé).
    pub listes: HashMap<[u8; 32], Liste>,
    /// La clé du compte `proto::CERTIFIER` telle que ce relais l'a connue la dernière fois
    /// (son registre, ou les relais fédérés) : de quoi relire sa liste quand personne ne
    /// répond.
    pub certifieur: Option<[u8; 32]>,
    /// Quand ce relais a posé la copie de chaque carte au dépôt, ou l'y a vue (secondes).
    pub posees: HashMap<[u8; 32], u64>,
    /// (Pas gardé.) Dernière lecture où un gardien a répondu, dernière lecture essayée, une
    /// lecture demandée (par un joueur : pas avant `RELIRE_VITE_S` ; tout de suite : une liste
    /// vient d'être rangée ici).
    pub lu: u64,
    essaye: u64,
    voulu: bool,
    presse: bool,
    /// Cartes qu'on n'a pas pu prendre ou poser : essais, et pas avant.
    attente: HashMap<[u8; 32], (u32, u64)>,
}

#[derive(Serialize, Deserialize, Default)]
struct Fichier {
    listes: Vec<([u8; 32], Liste)>,
    certifieur: Option<[u8; 32]>,
    posees: Vec<([u8; 32], u64)>,
}

impl Certifs {
    pub fn open(path: PathBuf) -> Self {
        let f: Fichier = std::fs::read(&path).ok().and_then(|b| postcard::from_bytes(&b).ok()).unwrap_or_default();
        Self {
            path,
            listes: f.listes.into_iter().collect(),
            certifieur: f.certifieur,
            posees: f.posees.into_iter().collect(),
            ..Default::default()
        }
    }

    pub fn save(&self) {
        let f = Fichier {
            listes: self.listes.iter().map(|(k, v)| (*k, v.clone())).collect(),
            certifieur: self.certifieur,
            posees: self.posees.iter().map(|(k, v)| (*k, *v)).collect(),
        };
        if let Ok(b) = postcard::to_allocvec(&f) {
            let _ = crate::accounts::write_atomic(&self.path, &b);
        }
    }

    /// Toutes les cartes de ces listes (leur signature).
    pub fn cartes(&self) -> HashSet<[u8; 32]> {
        self.listes.values().flat_map(|(_, l)| l.iter().map(|(s, _)| *s)).collect()
    }

    /// Le nom donné à cette carte par celui qui l'a certifiée.
    pub fn nom(&self, sig: &[u8; 32]) -> Option<&str> {
        self.listes.values().flat_map(|(_, l)| l.iter()).find(|(s, n)| s == sig && !n.is_empty()).map(|(_, n)| n.as_str())
    }

    /// Un joueur regarde la liste des cartes : relue bientôt (pas plus souvent que
    /// `RELIRE_VITE_S`).
    pub fn regarde(&mut self) {
        self.voulu = true;
    }

    /// Une liste vient d'être rangée sur ce relais : relue tout de suite.
    pub fn relire(&mut self) {
        self.presse = true;
    }

    fn du(&self, now: u64) -> bool {
        if now.saturating_sub(self.essaye) < REESSAI_S && !self.presse {
            return false;
        }
        self.presse || now.saturating_sub(self.lu) >= RELIRE_S || (self.voulu && now.saturating_sub(self.lu) >= RELIRE_VITE_S)
    }

    fn pas_avant(&self, sig: &[u8; 32], now: u64) -> bool {
        self.attente.get(sig).is_some_and(|(_, t)| now < *t)
    }

    fn rate(&mut self, sig: [u8; 32], now: u64) {
        let e = self.attente.entry(sig).or_insert((0, 0));
        e.0 = (e.0 + 1).min(6);
        e.1 = now + (MANQUE_S << e.0).min(3600);
    }
}

// ───────────────────────────── Le fil (jamais verrou tenu dehors) ─────────────────────────────

/// Le fil « cartes certifiées » : relit les listes signées, prend les cartes qui manquent, pose
/// la copie de celles que ce relais a. (v442) Et les listes de mondes des relais (`annuaire`).
pub(crate) fn fil(state: Weak<Mutex<State>>, coupe: Arc<AtomicBool>) {
    loop {
        std::thread::sleep(TOUR);
        if coupe.load(Ordering::Relaxed) {
            return;
        }
        let Some(state) = state.upgrade() else {
            return;
        };
        if !state.lock().unwrap().depot.va_dehors() {
            continue;
        }
        lecture(&state);
        prise(&state);
        pose(&state);
        crate::annuaire::tour(&state);
    }
}

/// Ce qu'il faut pour lire : les gardiens, les clés qu'on croit d'office (`racines`), ce que
/// ce relais garde déjà d'elles, et de quoi demander la clé du compte `CERTIFIER` aux relais
/// fédérés si ce relais ne la connaît pas.
struct Plan {
    urls: Vec<String>,
    racines: Vec<[u8; 32]>,
    whois: Option<crate::WhoisFn>,
}

/// (v464) Les clés qu'un relais croit d'office : celles du propriétaire (`owner`) ; tant
/// qu'aucune n'est inscrite dans le jeu (`by_pseudo`), la clé du compte `CERTIFIER` telle que
/// ce relais la connaît (`certifieur`). Une fois ses clés inscrites, cette clé-là, si ce relais
/// la connaissait déjà, compte encore tant qu'il n'a lu aucune liste d'une clé du propriétaire
/// (`repris`) : les cartes certifiées et les joueurs qui certifient ne disparaissent pas entre
/// la version qui inscrit sa clé et le moment où son jeu les reprend (`Cmd::OwnerAdopt`). Le
/// relais n'en apprend plus aucune (ni de son registre, ni des relais fédérés).
fn racines(owner: &[[u8; 32]], by_pseudo: bool, certifieur: Option<[u8; 32]>, repris: bool) -> Vec<[u8; 32]> {
    let mut v = owner.to_vec();
    if by_pseudo || !repris {
        v.extend(certifieur.filter(|k| !v.contains(k)));
    }
    v
}

fn plan(st: &mut State, now: u64) -> Plan {
    let mut whois = None;
    if proto::owner_by_pseudo() {
        match st.registry.lookup(proto::CERTIFIER).map(|r| r.1) {
            Some(k) => {
                if st.certifs.certifieur != Some(k) {
                    st.certifs.certifieur = Some(k);
                    st.certifs.save();
                }
            }
            None if st.certifs.certifieur.is_none() => whois = st.whois.lock().unwrap().clone(),
            None => {}
        }
    }
    let owner = proto::owner_keys();
    let repris = owner.iter().any(|k| st.certifs.listes.contains_key(k));
    let racines = racines(&owner, proto::owner_by_pseudo(), st.certifs.certifieur, repris);
    st.certifs.essaye = now;
    st.certifs.voulu = false;
    st.certifs.presse = false;
    Plan {
        urls: st.depot.meilleurs(stockes::LECTEURS),
        racines,
        whois,
    }
}

/// Relit les listes signées, chez les gardiens et dans le dépôt de ce relais.
fn lecture(state: &Mutex<State>) {
    let now = unix_now();
    let mut p = {
        let mut st = state.lock().unwrap();
        if !st.certifs.du(now) {
            return;
        }
        plan(&mut st, now)
    };
    // La clé du compte `CERTIFIER`, que ce relais n'a jamais vue : demandée aux relais fédérés
    // (la même chez tous ceux qui la connaissent, sinon aucune).
    let mut appris = None;
    if let Some(f) = p.whois.take() {
        let keys = f(proto::CERTIFIER);
        appris = keys.first().copied().filter(|k0| keys.iter().all(|k| k == k0));
        p.racines.extend(appris);
    }
    // Personne à croire pour l'instant (aucune clé du propriétaire, et le compte `CERTIFIER`
    // inconnu d'ici comme des relais fédérés) : revu à la lecture suivante, pas avant (la
    // question aux relais fédérés passe par leurs tunnels).
    if p.racines.is_empty() {
        state.lock().unwrap().certifs.lu = now;
        return;
    }
    // Premier tour : les droits donnés par ces clés, et leurs propres listes de cartes.
    let adresses: Vec<[u8; 32]> = p.racines.iter().flat_map(|k| [d::adresse(d::DROITS, k), d::adresse(d::CERTIFS, k)]).collect();
    let lus = crate::depot::lire_chez_par(&p.urls, &adresses);
    let mut joint = lus.iter().any(|(_, _, fini)| *fini);
    let evs: Vec<&nostr::Event> = lus.iter().flat_map(|(_, e, _)| e.iter()).collect();
    let mut dehors: HashMap<[u8; 32], Liste> = HashMap::new();
    let mut droits: HashMap<[u8; 32], Liste> = HashMap::new();
    for k in &p.racines {
        if let Some(l) = d::liste_signee(d::CERTIFS, k, now, evs.iter().copied()) {
            dehors.insert(*k, l);
        }
        if let Some(l) = d::liste_signee(d::DROITS, k, now, evs.iter().copied()) {
            droits.insert(*k, l);
        }
    }
    // Ce que ce relais garde lui-même de ces droits (rangés ici par celui qui les donne).
    let delegues: Vec<[u8; 32]> = {
        let st = state.lock().unwrap();
        let mut v: Vec<[u8; 32]> = Vec::new();
        for k in &p.racines {
            let ici = st.depot.lire_ici(d::DROITS, k, now).and_then(|(s, c)| Some((s, postcard::from_bytes::<Vec<([u8; 32], String)>>(&c).ok()?)));
            let l = match (ici, droits.remove(k)) {
                (Some(a), Some(b)) => Some(if a.0 >= b.0 { a } else { b }),
                (a, b) => a.or(b),
            };
            for (cle, _) in l.map(|l| l.1).unwrap_or_default() {
                if !v.contains(&cle) && !p.racines.contains(&cle) && v.len() < d::CERTIFS_MAX {
                    v.push(cle);
                }
            }
        }
        v
    };
    // Second tour : les listes de ceux qui ont reçu le droit de certifier.
    if !delegues.is_empty() {
        let adresses: Vec<[u8; 32]> = delegues.iter().map(|k| d::adresse(d::CERTIFS, k)).collect();
        let lus = crate::depot::lire_chez_par(&p.urls, &adresses);
        joint &= lus.iter().any(|(_, _, fini)| *fini);
        let evs: Vec<&nostr::Event> = lus.iter().flat_map(|(_, e, _)| e.iter()).collect();
        for k in &delegues {
            if let Some(l) = d::liste_signee(d::CERTIFS, k, now, evs.iter().copied()) {
                dehors.insert(*k, l);
            }
        }
    }
    // Rangé : pour chaque compte cru, la liste la plus récente entre celle d'avant, celle des
    // gardiens et celle que ce relais garde lui-même. Un compte qui n'est plus cru (droit
    // retiré) : sa liste s'en va, seulement si les gardiens ont répondu.
    let mut st = state.lock().unwrap();
    let st = &mut *st;
    let crus: Vec<[u8; 32]> = p.racines.iter().chain(&delegues).copied().collect();
    let avant = st.certifs.cartes();
    let mut change = false;
    if let Some(k) = appris {
        st.certifs.certifieur = Some(k);
        change = true;
    }
    for k in &crus {
        let ici = st.depot.lire_ici(d::CERTIFS, k, now).and_then(|(s, c)| Some((s, postcard::from_bytes::<Vec<([u8; 32], String)>>(&c).ok()?)));
        let mut mieux = st.certifs.listes.get(k).cloned();
        for l in [ici, dehors.remove(k)].into_iter().flatten() {
            if mieux.as_ref().is_none_or(|m| l.0 > m.0) {
                mieux = Some(l);
            }
        }
        if let Some(m) = mieux {
            if st.certifs.listes.get(k) != Some(&m) {
                st.certifs.listes.insert(*k, m);
                change = true;
            }
        }
    }
    if joint {
        let n = st.certifs.listes.len();
        st.certifs.listes.retain(|k, _| crus.contains(k));
        change |= st.certifs.listes.len() != n;
        st.certifs.lu = now;
    }
    if change {
        st.certifs.save();
    }
    let cartes = st.certifs.cartes();
    if st.maps.set_certified_far(cartes.clone()) || cartes != avant {
        let ici = cartes.iter().filter(|s| st.maps.has(s)).count();
        log::info!(
            "cartes certifiées : {} dans les listes signées lues au dépôt ({} compte(s) qui certifient), dont {} sur ce relais",
            cartes.len(),
            st.certifs.listes.len(),
            ici
        );
    }
}

/// Prend au dépôt une carte certifiée que ce relais n'a pas (une par tour).
fn prise(state: &Mutex<State>) {
    let now = unix_now();
    let (sig, urls) = {
        let st = state.lock().unwrap();
        let mut manque: Vec<[u8; 32]> = st.certifs.cartes().into_iter().filter(|s| !st.maps.has(s) && !st.certifs.pas_avant(s, now)).collect();
        manque.sort_unstable();
        let Some(sig) = manque.first().copied() else {
            return;
        };
        (sig, st.depot.meilleurs(stockes::LECTEURS))
    };
    let s = sujet(&sig);
    let lus = crate::depot::lire_chez_par(&urls, &[adresse_tete(&s)]);
    let mut tetes: Vec<(Tete, Vec<String>)> = Vec::new();
    for (url, evs, _) in &lus {
        for t in evs.iter().filter_map(|e| ouvrir_tete(&sig, e, now)) {
            match tetes.iter_mut().find(|(x, _)| x.pieces == t.pieces) {
                Some((x, chez)) => {
                    x.saved = x.saved.max(t.saved);
                    chez.push(url.clone());
                }
                None => tetes.push((t, vec![url.clone()])),
            }
        }
    }
    tetes.sort_by_key(|(t, _)| std::cmp::Reverse(t.saved));
    let mut prise = None;
    for (t, chez) in tetes.into_iter().take(TETES) {
        // D'abord chez les gardiens qui ont rendu cette tête, puis chez les autres.
        let mut ou = chez.clone();
        ou.extend(urls.iter().filter(|u| !chez.contains(u)).cloned());
        let Some(m) = stockes::lire_morceaux_de(&ou, &s, &t.pieces, now, &mut |_, _| {}) else {
            continue;
        };
        if let Some(c) = recoller(&t, &m).and_then(|b| maps::check(sig, b)) {
            prise = Some((t, c));
            break;
        }
        log::warn!("carte certifiée {} : une copie du dépôt n'a pas sa signature, écartée", crypto::hex(&sig[..6]));
    }
    let mut st = state.lock().unwrap();
    let st = &mut *st;
    let Some((t, c)) = prise else {
        st.certifs.rate(sig, now);
        return;
    };
    let nom = st.certifs.nom(&sig).unwrap_or(&t.name).to_string();
    let nom = if nom.is_empty() { "Carte".to_string() } else { nom };
    if st.maps.put_checked(&t.author, &nom, c) {
        st.maps.mark_fps(sig);
        st.certifs.attente.remove(&sig);
        st.certifs.posees.insert(sig, t.saved);
        st.certifs.save();
        partage::maps_changed(st, vec![sig]);
        log::info!("carte certifiée « {nom} » ({}) prise au dépôt : dans la liste FPS de ce relais", crypto::hex(&sig[..6]));
    } else {
        st.certifs.rate(sig, now);
    }
}

/// Pose au dépôt la copie d'une carte certifiée que ce relais a (une par tour), si le dépôt
/// n'en a pas d'assez récente.
fn pose(state: &Mutex<State>) {
    let now = unix_now();
    let (sig, bytes, nom, auteur, urls, seed) = {
        let st = state.lock().unwrap();
        let mut a_poser: Vec<[u8; 32]> = st
            .certifs
            .cartes()
            .into_iter()
            .chain(st.maps.certified_here().copied())
            .filter(|s| st.maps.listed(s) && !st.certifs.pas_avant(s, now))
            .filter(|s| st.certifs.posees.get(s).is_none_or(|t| now.saturating_sub(*t) >= REPOSER_S + decalage(&st.id.noise_public, s)))
            .collect();
        a_poser.sort_unstable();
        a_poser.dedup();
        let Some(sig) = a_poser.first().copied() else {
            return;
        };
        let Some(bytes) = st.maps.bytes(&sig) else {
            return;
        };
        let (nom, auteur) = st.maps.name_of(&sig).map_or_else(Default::default, |(n, a)| (n.to_string(), a.to_string()));
        (sig, bytes, nom, auteur, st.depot.meilleurs(stockes::LECTEURS), st.id.sign_seed)
    };
    let Some((morceaux, pieces, size)) = decouper(&bytes) else {
        // (Pas encore en écriture compacte, ou trop grosse : revue plus tard.)
        let mut st = state.lock().unwrap();
        st.certifs.rate(sig, now);
        if st.certifs.attente.get(&sig).is_some_and(|a| a.0 == 1) {
            log::warn!("carte certifiée « {nom} » : trop grosse pour le dépôt, pas posée (les autres relais ne l'auront que par les joueurs)");
        }
        return;
    };
    // Le dépôt en a-t-il déjà une copie récente, la même ? Alors rien à poser.
    let s = sujet(&sig);
    let lus = crate::depot::lire_chez_par(&urls, &[adresse_tete(&s)]);
    let joint = lus.iter().any(|(_, _, fini)| *fini);
    let recente = lus
        .iter()
        .flat_map(|(_, e, _)| e.iter())
        .filter_map(|e| ouvrir_tete(&sig, e, now))
        .filter(|t| t.pieces == pieces)
        .map(|t| t.saved)
        .max()
        .filter(|t| now.saturating_sub(*t) < REPOSER_S);
    if !joint {
        state.lock().unwrap().certifs.rate(sig, now);
        return;
    }
    if let Some(t) = recente {
        let mut st = state.lock().unwrap();
        st.certifs.posees.insert(sig, t);
        st.certifs.save();
        return;
    }
    let tete = Tete {
        sig,
        name: nom.clone(),
        author: auteur,
        saved: now,
        size,
        pieces,
    };
    let Some(objets) = sceller(&SigningKey::from_bytes(&seed), &seed, &tete, &morceaux, now) else {
        return;
    };
    // (v511) Rangée dans le dépôt de ce relais (`depot::Store::pose_pour_tous`) : son fil la
    // pose chez `stockes::COPIES_LISTES` gardiens, la revoit et la recopie dès qu'un gardien en
    // perd un morceau, comme les objets des comptes. Avant, elle n'était posée qu'une fois.
    let mut st = state.lock().unwrap();
    let ranges = objets.iter().filter(|(_, _, ev)| st.depot.pose_pour_tous(ev, now)).count();
    if ranges < objets.len() {
        st.certifs.rate(sig, now);
        log::warn!("carte certifiée « {nom} » : copie pas rangée dans le dépôt de ce relais (plein ?), réessayée plus tard");
        return;
    }
    st.certifs.attente.remove(&sig);
    st.certifs.posees.insert(sig, now);
    st.certifs.save();
    log::info!(
        "carte certifiée « {nom} » ({}) confiée au dépôt : {} morceau(x), {} octets comprimés, posée chez {} gardiens, revue et recopiée si l'un d'eux la perd",
        crypto::hex(&sig[..6]),
        tete.pieces.len(),
        tete.size,
        stockes::COPIES_LISTES
    );
}

/// Un décalage propre à ce relais et à cette carte (jusqu'à trois jours) : tous les relais qui
/// ont une carte ne la reposent pas le même jour.
fn decalage(relais: &[u8; 32], sig: &[u8; 32]) -> u64 {
    let mut h = Sha256::new();
    h.update(relais);
    h.update(sig);
    let b: [u8; 32] = h.finalize().into();
    u64::from(u16::from_le_bytes([b[0], b[1]])) * 3 * 86_400 / 65_536
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Une carte coupée puis recollée est la même ; une tête ne s'ouvre que pour sa carte, et
    /// une copie trop grosse n'est pas faite.
    #[test]
    fn a_map_copy_is_cut_sealed_and_put_back_together() {
        let seed = [7u8; 32];
        let signer = SigningKey::from_bytes(&seed);
        // Des octets qui se compriment mal : plusieurs morceaux.
        let mut x = 12345u64;
        let bytes: Vec<u8> = (0..100_000)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as u8
            })
            .collect();
        let (morceaux, pieces, size) = decouper(&bytes).unwrap();
        assert!(morceaux.len() >= 3 && morceaux.iter().all(|m| m.len() <= stockes::PIECE));
        let sig = [9u8; 32];
        let tete = Tete {
            sig,
            name: "Carte".into(),
            author: "Fox".into(),
            saved: 1000,
            size,
            pieces: pieces.clone(),
        };
        let objets = sceller(&signer, &seed, &tete, &morceaux, 1000).unwrap();
        assert_eq!(objets.len(), morceaux.len() + 1);
        let evs: Vec<nostr::Event> = objets.iter().map(|(_, _, j)| serde_json::from_str(j).unwrap()).collect();
        let lue = evs.iter().find_map(|e| ouvrir_tete(&sig, e, 1001)).unwrap();
        assert_eq!(lue, tete);
        // Pas la tête d'une autre carte, ni périmée.
        assert!(evs.iter().all(|e| ouvrir_tete(&[8u8; 32], e, 1001).is_none()));
        assert!(evs.iter().all(|e| ouvrir_tete(&sig, e, 1000 + stockes::VIE_S + 1).is_none()));
        let s = sujet(&sig);
        let mut m = HashMap::new();
        for h in &pieces {
            let got = evs.iter().find_map(|e| stockes::ouvrir_morceau(&s, h, e, 1001)).unwrap();
            m.insert(*h, got);
        }
        assert_eq!(recoller(&lue, &m).unwrap(), bytes);
        // Un morceau qui manque : rien.
        m.remove(&pieces[1]);
        assert!(recoller(&lue, &m).is_none());
        // Trop grosse (plus d'un Mio de bruit) : pas posée.
        let gros: Vec<u8> = (0..CARTE_MAX + 200_000)
            .map(|_| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                (x >> 33) as u8
            })
            .collect();
        assert!(decouper(&gros).is_none());
    }

    /// Les listes sont gardées d'un lancement à l'autre, avec la clé de celui qui certifie.
    #[test]
    fn lists_are_kept_across_restarts() {
        let path = std::env::temp_dir().join(format!("minelib-certifs-{}.bin", rand::random::<u32>()));
        let mut c = Certifs::open(path.clone());
        assert!(c.cartes().is_empty());
        c.listes.insert([1; 32], (5, vec![([2; 32], "Dust".into()), ([3; 32], String::new())]));
        c.certifieur = Some([1; 32]);
        c.posees.insert([2; 32], 77);
        c.save();
        let c = Certifs::open(path.clone());
        assert_eq!(c.cartes(), HashSet::from([[2; 32], [3; 32]]));
        assert_eq!(c.nom(&[2; 32]), Some("Dust"));
        assert_eq!(c.nom(&[3; 32]), None);
        assert_eq!((c.certifieur, c.posees.get(&[2; 32])), (Some([1; 32]), Some(&77)));
        let _ = std::fs::remove_file(path);
    }

    /// (v464) Les clés crues d'office : avant les clés du propriétaire, le compte qui certifie ;
    /// une fois ses clés inscrites, ce compte (s'il était déjà connu) tant que le propriétaire
    /// n'a pas repris ses listes ; ensuite, ses clés seules.
    #[test]
    fn the_owner_keys_take_over_without_a_gap() {
        let (fox, proprio) = ([1; 32], [2; 32]);
        assert_eq!(super::racines(&[], true, Some(fox), false), vec![fox]);
        assert_eq!(super::racines(&[], true, None, false), Vec::<[u8; 32]>::new());
        // Inscrite : le compte compte encore, jusqu'à la reprise ; jamais deux fois.
        assert_eq!(super::racines(&[proprio], false, Some(fox), false), vec![proprio, fox]);
        assert_eq!(super::racines(&[proprio], false, Some(proprio), false), vec![proprio]);
        assert_eq!(super::racines(&[proprio], false, Some(fox), true), vec![proprio]);
        assert_eq!(super::racines(&[proprio], false, None, false), vec![proprio]);
    }
}
