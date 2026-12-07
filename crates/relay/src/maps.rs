//! Cartes FPS partagées : le relais garde chaque carte entière (vérifiée par sa
//! signature) pour que tout le monde puisse la télécharger avant de jouer.
//!
//! Seules les cartes déjà lancées en partie FPS en ligne sont proposées à tous (`fps`) :
//! un monde ouvert en construction passe aussi par le relais, mais il n'apparaît pas dans
//! la liste des cartes. Les joueurs qui ont une carte proposée la renvoient au relais s'il
//! ne l'a pas (un relais qui change, un PC-relais éteint) : elle reste disponible tant
//! que quelqu'un l'a.
//!
//! (Cartes compactes) Chaque carte est gardée deux fois : ses octets d'origine (`file`,
//! ceux de sa signature, donnés aux jeux d'avant par `Request::MapGet`) et, à côté, son
//! écriture compacte (`packed_file`, `minelib_net::compact` : 13 à 20 fois plus petite pour
//! une carte importée), donnée aux jeux qui savent la lire (`Request::MapGetPacked`) et
//! servie par le nœud du relais. Un jeu à jour l'envoie déjà ainsi ; le relais écrit celle
//! des cartes reçues autrement (`pack_stored`, en tâche de fond).
//!
//! (Place) Une carte FPS que personne n'a lancée depuis `place::IDLE_MIN_DAYS` jours (le délai
//! d'un monde de construction abandonné) quitte la liste et son fichier est effacé
//! (`Store::sweep_idle`) : sauf si elle est certifiée, ou qu'une partie l'attend ou la joue.
//! L'heure de sa dernière partie est dans `actives.bin` ; une carte d'avant ce fichier compte
//! comme lancée au moment où le relais l'ouvre (elle a ses trente jours).

use std::collections::HashMap;
use std::path::PathBuf;

use anyhow::Result;
use minelib_net::crypto;
use minelib_net::game;
use minelib_net::proto::{MapEntry, MAP_MAX, MAP_PART};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Meta {
    pub sig: [u8; 32],
    pub name: String,
    pub author: String,
    pub size: u64,
    pub plays: u32,
    /// Joueurs d'une partie sur cette carte (10 : 5 contre 5).
    pub players: u8,
}

/// (v307) Ce que le relais sait d'une carte en plus de son nombre de parties : les
/// comptes différents qui y ont fini une partie, et ceux qui l'ont signalée (numéros
/// tirés des pseudos, pas les pseudos). `legacy` : carte déjà très jouée avant que ces
/// comptes soient tenus.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct Note {
    players: Vec<u64>,
    reports: Vec<u64>,
    legacy: bool,
}

/// (v307) Une carte ne compte pour le classement qu'une fois jouée par autant de comptes
/// différents : plus qu'un salon complet, pour qu'un groupe ne puisse pas, à lui seul, y
/// faire entrer une carte faite pour gonfler son classement (ou qui n'a rien d'une carte
/// FPS). Sur un relais qui connaît peu de joueurs, la moitié d'entre eux suffit, et jamais
/// moins de `RANK_PLAYERS_MIN` (un salon complet) : voir `Store::needed`. Et elle n'y
/// compte plus si un quart de ceux qui y ont joué l'ont signalée (`/reportmap`, pendant
/// une partie sur cette carte).
pub const RANK_PLAYERS: usize = 20;
pub const RANK_PLAYERS_MIN: usize = 10;
const REPORT_SHARE: usize = 4;
/// Parties qu'avait une carte avant la v307 pour rester comptée d'office.
const LEGACY_PLAYS: u32 = 30;

/// Numéro d'un compte (stable d'un lancement à l'autre ; FNV-1a sur le pseudo en
/// minuscules).
fn who(pseudo: &str) -> u64 {
    pseudo
        .to_lowercase()
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
            (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
        })
}

/// Envoi en cours : (expéditeur, nom, taille annoncée, octets reçus).
type Upload = (u64, String, u64, Vec<u8>);

pub struct Store {
    dir: PathBuf,
    pub index: HashMap<[u8; 32], Meta>,
    uploads: HashMap<[u8; 32], Upload>,
    /// Cartes déjà lancées en partie FPS en ligne (proposées à tous).
    fps: std::collections::HashSet<[u8; 32]>,
    /// (v307) Voir `Note`.
    notes: HashMap<[u8; 32], Note>,
    /// (v340) Cartes certifiées par le compte `proto::CERTIFIER` : en tête de la liste
    /// (fichier `certifiees.bin`).
    certified: std::collections::HashSet<[u8; 32]>,
    /// (v442) Cartes certifiées ailleurs : celles des listes signées par les comptes qui en
    /// ont le droit, lues au dépôt (`crate::certifs`). Pas gardé ici : redonné par `certifs` à
    /// chaque lancement (`set_certified_far`).
    certified_far: std::collections::HashSet<[u8; 32]>,
    /// Cartes gardées aussi en écriture compacte (`packed_file`) : taille de ce fichier.
    packed: HashMap<[u8; 32], u64>,
    /// (Place) Dernière fois qu'une carte de la liste FPS a été lancée ou jouée en ligne
    /// (secondes ; fichier `actives.bin`).
    last: HashMap<[u8; 32], u64>,
}

/// (Place) Fichier des heures de dernière partie des cartes FPS.
const ACTIVE_FILE: &str = "actives.bin";

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Une carte reçue en entier et vérifiée (`check`).
pub struct Checked {
    sig: [u8; 32],
    /// Ses octets d'origine (ceux de sa signature).
    map: Vec<u8>,
    /// Les octets reçus, s'ils étaient en écriture compacte.
    packed: Option<Vec<u8>>,
    players: u8,
}

/// Vérifie une carte reçue en entier, écrite en compact ou non : que c'est une carte, et
/// celle de cette signature. Lire une grande carte compacte prend du temps (jusqu'à une
/// seconde ou deux) : à faire sans tenir l'état du relais (`crate::prepare`).
pub fn check(sig: [u8; 32], bytes: Vec<u8>) -> Option<Checked> {
    let (map, packed) = if minelib_net::compact::is_packed(&bytes) {
        (minelib_net::compact::unpack_map(&bytes, MAP_MAX)?, Some(bytes))
    } else {
        (bytes, None)
    };
    if game::signature(&map) != sig {
        return None;
    }
    let package = postcard::from_bytes::<game::MapPackage>(&map).ok()?;
    Some(Checked {
        sig,
        map,
        packed,
        players: package.fps.players(),
    })
}

pub enum Put {
    /// Reçu jusque-là.
    Partial(u64),
    Complete,
    Refused(&'static str),
}

impl Store {
    pub fn open(dir: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(&dir)?;
        let index: HashMap<[u8; 32], Meta> = std::fs::read(dir.join("index.bin"))
            .ok()
            .and_then(|b| postcard::from_bytes::<Vec<Meta>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .filter(|m| dir.join(file(&m.sig)).exists())
            .map(|m| (m.sig, m))
            .collect();
        // (v463) Type écrit : sur Mac, d'autres bibliothèques (celles d'Apple) ajoutent des
        // façons de parcourir une référence, et le compilateur ne le devinait plus
        // (`for sig in &fps` plus bas : « overflow evaluating the requirement »).
        let fps: std::collections::HashSet<[u8; 32]> = match std::fs::read(dir.join("fps.bin")) {
            Ok(b) => postcard::from_bytes::<Vec<[u8; 32]>>(&b)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            // Relais d'avant cette liste : les cartes déjà jouées en FPS y entrent.
            Err(_) => index
                .values()
                .filter(|m: &&Meta| m.plays > 0)
                .map(|m| m.sig)
                .collect(),
        };
        // (v307) Relais d'avant ces comptes : les cartes déjà très jouées restent comptées.
        let notes: HashMap<[u8; 32], Note> = match std::fs::read(dir.join("notes.bin")) {
            Ok(b) => postcard::from_bytes::<Vec<([u8; 32], Note)>>(&b)
                .unwrap_or_default()
                .into_iter()
                .collect(),
            Err(_) => index
                .values()
                .filter(|m| m.plays >= LEGACY_PLAYS)
                .map(|m| {
                    let note = Note {
                        legacy: true,
                        ..Note::default()
                    };
                    (m.sig, note)
                })
                .collect(),
        };
        let certified = std::fs::read(dir.join(CERTIFIED_FILE))
            .ok()
            .and_then(|b| postcard::from_bytes::<Vec<[u8; 32]>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        let packed = index
            .keys()
            .filter_map(|sig| {
                let len = std::fs::metadata(dir.join(packed_file(sig))).ok()?.len();
                (len > 0).then_some((*sig, len))
            })
            .collect();
        let mut last: HashMap<[u8; 32], u64> = std::fs::read(dir.join(ACTIVE_FILE))
            .ok()
            .and_then(|b| postcard::from_bytes::<Vec<([u8; 32], u64)>>(&b).ok())
            .unwrap_or_default()
            .into_iter()
            .collect();
        // Une carte de la liste sans heure (relais d'avant ce fichier) : comme lancée
        // maintenant. Elle a ses trente jours, rien n'est effacé d'un coup à la mise à jour.
        let now = unix_now();
        let mut fresh = false;
        for sig in &fps {
            if !last.contains_key(sig) {
                last.insert(*sig, now);
                fresh = true;
            }
        }
        let s = Self {
            dir,
            index,
            uploads: HashMap::new(),
            fps,
            notes,
            certified,
            certified_far: Default::default(),
            packed,
            last,
        };
        if fresh {
            s.save_last();
        }
        Ok(s)
    }

    fn save_last(&self) {
        let v: Vec<(&[u8; 32], &u64)> = self.last.iter().collect();
        if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&self.dir.join(ACTIVE_FILE), &b);
        }
    }

    fn save_fps(&self) {
        let v: Vec<[u8; 32]> = self.fps.iter().copied().collect();
        if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&self.dir.join("fps.bin"), &b);
        }
    }

    /// (Place) Cette carte vient d'être lancée ou jouée en ligne. (Écrit au plus une fois par
    /// heure et par carte : c'est un compte en jours.)
    fn touch(&mut self, sig: &[u8; 32], now: u64) {
        let before = self.last.insert(*sig, now);
        if before.is_none_or(|t| now.saturating_sub(t) >= 3600) {
            self.save_last();
        }
    }

    /// (Place) Retire de la liste FPS et efface les cartes que personne n'a lancées depuis
    /// `days` jours : ni certifiées, ni dans `keep` (une partie l'attend ou la joue, un monde
    /// gardé s'en sert), ni en train d'arriver. Rend leurs signatures et les octets libérés.
    pub fn sweep_idle(
        &mut self,
        now: u64,
        days: u64,
        keep: &std::collections::HashSet<[u8; 32]>,
    ) -> (Vec<[u8; 32]>, u64) {
        let idle = |s: &[u8; 32]| {
            now.saturating_sub(self.last.get(s).copied().unwrap_or(now)) >= days * 86_400
        };
        let gone: Vec<[u8; 32]> = self
            .fps
            .iter()
            .filter(|s| !self.is_certified(s) && !keep.contains(*s))
            .filter(|s| !self.uploads.contains_key(*s) && idle(s))
            .copied()
            .collect();
        if gone.is_empty() {
            return (gone, 0);
        }
        let mut bytes = 0;
        for sig in &gone {
            self.fps.remove(sig);
            self.last.remove(sig);
            self.notes.remove(sig);
            if let Some(m) = self.index.remove(sig) {
                bytes += m.size + self.packed.remove(sig).unwrap_or(0);
            }
            let _ = std::fs::remove_file(self.dir.join(file(sig)));
            let _ = std::fs::remove_file(self.dir.join(packed_file(sig)));
        }
        self.save_fps();
        self.save_last();
        self.save_notes();
        self.save_index();
        (gone, bytes)
    }

    /// (v340) Cette carte est-elle dans la liste FPS (proposée à tous, entière sur le relais) ?
    pub fn listed(&self, sig: &[u8; 32]) -> bool {
        self.fps.contains(sig) && self.index.contains_key(sig)
    }

    /// (v340) Carte certifiée (`proto::CERTIFIER`) : en tête de la liste.
    pub fn is_certified(&self, sig: &[u8; 32]) -> bool {
        self.certified.contains(sig) || self.certified_far.contains(sig)
    }

    /// (v442) Certifiée sur ce relais même (par un compte qui en avait le droit ici).
    pub fn certified_here(&self) -> impl Iterator<Item = &[u8; 32]> {
        self.certified.iter()
    }

    /// (v442) Les cartes certifiées ailleurs (listes signées lues au dépôt). Vrai si cela
    /// change.
    pub fn set_certified_far(&mut self, far: std::collections::HashSet<[u8; 32]>) -> bool {
        if self.certified_far == far {
            return false;
        }
        self.certified_far = far;
        true
    }

    /// (v340) Certifie une carte, ou lui retire sa certification. Vrai si cela change.
    pub fn certify(&mut self, sig: [u8; 32], on: bool) -> bool {
        let changed = if on {
            self.certified.insert(sig)
        } else {
            self.certified.remove(&sig)
        };
        if changed {
            let v: Vec<[u8; 32]> = self.certified.iter().copied().collect();
            if let Ok(b) = postcard::to_allocvec(&v) {
                let _ = crate::accounts::write_atomic(&self.dir.join(CERTIFIED_FILE), &b);
            }
        }
        changed
    }

    fn save_notes(&self) {
        let v: Vec<(&[u8; 32], &Note)> = self.notes.iter().collect();
        if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&self.dir.join("notes.bin"), &b);
        }
    }

    /// (v307) Comptes différents qu'il faut à une carte pour compter : la moitié de ceux
    /// que ce relais a vus jouer en FPS, entre `RANK_PLAYERS_MIN` et `RANK_PLAYERS`.
    pub fn needed(&self) -> usize {
        let mut all: Vec<u64> = self
            .notes
            .values()
            .flat_map(|n| n.players.iter().copied())
            .collect();
        all.sort_unstable();
        all.dedup();
        (all.len() / 2).clamp(RANK_PLAYERS_MIN, RANK_PLAYERS)
    }

    /// (v307) Cette carte peut-elle compter pour le classement ? Voir `RANK_PLAYERS`.
    pub fn rankable(&self, sig: &[u8; 32]) -> bool {
        let Some(n) = self.notes.get(sig) else {
            return false;
        };
        let known = n.players.len().max(if n.legacy { RANK_PLAYERS } else { 0 });
        known >= self.needed() && n.reports.len() * REPORT_SHARE < known
    }

    /// (v307) Ces comptes ont joué une partie sur cette carte (dit avant de savoir si
    /// elle compte : la partie qui finit compte pour sa propre carte).
    pub fn seen(&mut self, sig: &[u8; 32], players: &[String]) {
        let n = self.notes.entry(*sig).or_default();
        let before = n.players.len();
        for p in players.iter().filter(|p| !p.starts_with("BOT ")) {
            let id = who(p);
            if !n.players.contains(&id) {
                n.players.push(id);
            }
        }
        if n.players.len() != before {
            self.save_notes();
        }
    }

    /// Essais : cette carte compte d'office, comme une carte déjà très jouée.
    #[cfg(test)]
    pub fn grandfather(&mut self, sig: [u8; 32]) {
        self.notes.entry(sig).or_default().legacy = true;
    }

    /// (v307) Le compte `pseudo` signale la carte (il est en partie dessus : vérifié par
    /// le relais). Une fois par compte. Vrai si le signalement est nouveau.
    pub fn report(&mut self, sig: &[u8; 32], pseudo: &str) -> bool {
        if !self.notes.contains_key(sig) && !self.index.contains_key(sig) {
            return false;
        }
        let n = self.notes.entry(*sig).or_default();
        let id = who(pseudo);
        if n.reports.contains(&id) {
            return false;
        }
        n.reports.push(id);
        self.save_notes();
        true
    }

    /// Cette carte a été lancée en partie FPS en ligne : proposée à tous désormais. (Place)
    /// Et elle compte comme jouée aujourd'hui.
    pub fn mark_fps(&mut self, sig: [u8; 32]) {
        if self.fps.insert(sig) {
            self.save_fps();
        }
        self.touch(&sig, unix_now());
    }

    fn save_index(&self) {
        let v: Vec<&Meta> = self.index.values().collect();
        if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&self.dir.join("index.bin"), &b);
        }
    }

    /// (v352) Dossier des cartes (une par fichier, `file`).
    pub fn dir(&self) -> &std::path::Path {
        &self.dir
    }

    pub fn has(&self, sig: &[u8; 32]) -> bool {
        self.index.contains_key(sig)
    }

    /// Cette carte est-elle parmi les `n` cartes 5 contre 5 les plus jouées ? Le classement
    /// ne compte que celles-là (pas de classement gonflé sur une carte faite pour ça).
    /// (v307) Et seulement si elle peut compter (`rankable`) ; les cartes qui ne le
    /// peuvent pas ne prennent pas de place parmi les `n`.
    pub fn among_top(&self, sig: &[u8; 32], n: usize) -> bool {
        if !self.rankable(sig) {
            return false;
        }
        let mine = self.index.get(sig).map_or(0, |m| m.plays);
        let ahead = self
            .index
            .iter()
            .filter(|(s, m)| *s != sig && m.players == 10 && m.plays > mine && self.rankable(s))
            .count();
        ahead < n
    }

    /// Une partie vient de finir sur cette carte, jouée par ces comptes.
    pub fn played(&mut self, sig: &[u8; 32], players: &[String]) {
        if let Some(m) = self.index.get_mut(sig) {
            m.plays += 1;
            self.save_index();
        }
        if self.fps.contains(sig) {
            self.touch(sig, unix_now());
        }
        self.seen(sig, players);
    }

    /// Ce morceau (`len` octets à `offset`) finit-il un envoi en cours ? Alors tout ce qui
    /// est déjà reçu, pour le vérifier d'avance sans tenir l'état du relais (`check`).
    pub fn pending(&self, sig: &[u8; 32], offset: u64, total: u64, len: usize) -> Option<Vec<u8>> {
        if self.has(sig) || offset.checked_add(len as u64) != Some(total) {
            return None;
        }
        // Une carte qui tient en un seul morceau (la plupart, en écriture compacte).
        if offset == 0 {
            return Some(Vec::new());
        }
        let up = self.uploads.get(sig)?;
        (up.2 == total && offset == up.3.len() as u64).then(|| up.3.clone())
    }

    /// Abandonne l'envoi en cours de cette carte par `from` (elle s'est révélée fausse).
    pub fn cancel(&mut self, sig: &[u8; 32], from: u64) {
        if self.uploads.get(sig).is_some_and(|u| u.0 == from) {
            self.uploads.remove(sig);
        }
    }

    /// `checked` : la carte déjà vérifiée par `check`, si ce morceau la finit (sinon elle
    /// l'est ici).
    #[allow(clippy::too_many_arguments)]
    pub fn put(
        &mut self,
        from: u64,
        author: &str,
        sig: [u8; 32],
        name: &str,
        offset: u64,
        total: u64,
        data: &[u8],
        checked: Option<Checked>,
    ) -> Put {
        if self.has(&sig) {
            return Put::Complete;
        }
        if total == 0 || total > MAP_MAX || data.len() > MAP_PART {
            return Put::Refused("carte trop grande");
        }
        if offset == 0 {
            self.uploads.insert(
                sig,
                (from, name.chars().take(40).collect(), total, Vec::new()),
            );
        }
        let Some(up) = self.uploads.get_mut(&sig) else {
            return Put::Partial(0);
        };
        if up.0 != from || up.2 != total || offset != up.3.len() as u64 {
            return Put::Partial(up.3.len() as u64);
        }
        up.3.extend_from_slice(data);
        if (up.3.len() as u64) < total {
            return Put::Partial(up.3.len() as u64);
        }
        let (_, name, _, bytes) = self.uploads.remove(&sig).expect("envoi");
        // Vérifiée d'avance si ce sont bien ces octets-là, sinon ici.
        let checked = checked
            .filter(|c| c.sig == sig && *c.packed.as_ref().unwrap_or(&c.map) == bytes)
            .or_else(|| check(sig, bytes));
        let Some(c) = checked else {
            return Put::Refused("signature de la carte fausse");
        };
        if crate::accounts::write_atomic(&self.dir.join(file(&sig)), &c.map).is_err() {
            return Put::Refused("écriture impossible");
        }
        // Reçue en écriture compacte : gardée aussi ainsi, telle quelle (la même empreinte
        // que chez le jeu qui l'a envoyée).
        if let Some(p) = &c.packed {
            if crate::accounts::write_atomic(&self.dir.join(packed_file(&sig)), p).is_ok() {
                self.packed.insert(sig, p.len() as u64);
            }
        }
        self.index.insert(
            sig,
            Meta {
                sig,
                name,
                author: author.to_string(),
                size: c.map.len() as u64,
                plays: 0,
                players: c.players,
            },
        );
        self.save_index();
        log::info!(
            "carte {} reçue de « {author} » ({} octets{})",
            crypto::hex(&sig[..6]),
            c.map.len(),
            c.packed
                .as_ref()
                .map_or(String::new(), |p| format!(", {} en écriture compacte", p.len()))
        );
        Put::Complete
    }

    /// Morceau d'une carte telle qu'on la donne aux jeux qui lisent l'écriture compacte :
    /// son fichier compact s'il est là, sinon ses octets d'origine. (Taille totale, octets.)
    pub fn get_packed(&self, sig: &[u8; 32], offset: u64) -> Option<(u64, Vec<u8>)> {
        let Some(&size) = self.packed.get(sig).filter(|_| self.index.contains_key(sig)) else {
            return self.get(sig, offset);
        };
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(self.dir.join(packed_file(sig))).ok()?;
        f.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; MAP_PART.min(size.saturating_sub(offset) as usize)];
        f.read_exact(&mut buf).ok()?;
        Some((size, buf))
    }

    /// (v432) Les octets de cette carte tels qu'on les garde (le compact s'il est là), pour une
    /// copie de monde au dépôt.
    /// (v470) Le fichier de la carte `sig`, si elle est ici : à lire sans tenir le verrou du
    /// relais.
    pub fn served_path(&self, sig: &[u8; 32]) -> Option<std::path::PathBuf> {
        self.has(sig).then(|| self.served_file(sig))
    }

    pub fn bytes(&self, sig: &[u8; 32]) -> Option<Vec<u8>> {
        self.has(sig).then(|| std::fs::read(self.served_file(sig)).ok()).flatten()
    }

    /// (v432) Une carte venue d'une copie de monde au dépôt, d'un coup : vérifiée par sa
    /// signature comme une carte envoyée par un jeu. Vrai si elle est ici (déjà, ou rangée).
    pub fn put_whole(&mut self, author: &str, sig: [u8; 32], name: &str, bytes: Vec<u8>) -> bool {
        if self.has(&sig) {
            return true;
        }
        if bytes.is_empty() || bytes.len() as u64 > MAP_MAX {
            return false;
        }
        let total = bytes.len() as u64;
        let mut offset = 0u64;
        for part in bytes.chunks(MAP_PART) {
            match self.put(0, author, sig, name, offset, total, part, None) {
                Put::Complete => return true,
                Put::Partial(_) => offset += part.len() as u64,
                Put::Refused(_) => return false,
            }
        }
        self.has(&sig)
    }

    /// (v442) Une carte déjà vérifiée (`check`, sans tenir l'état du relais), rangée d'un coup :
    /// une carte certifiée prise au dépôt. Vrai si elle est ici (déjà, ou rangée).
    pub fn put_checked(&mut self, author: &str, name: &str, c: Checked) -> bool {
        let sig = c.sig;
        if self.has(&sig) {
            return true;
        }
        let bytes = c.packed.clone().unwrap_or_else(|| c.map.clone());
        let total = bytes.len() as u64;
        if total == 0 || total > MAP_MAX {
            return false;
        }
        let parts = bytes.chunks(MAP_PART).count();
        let mut c = Some(c);
        let mut offset = 0u64;
        for (i, part) in bytes.chunks(MAP_PART).enumerate() {
            let checked = if i + 1 == parts { c.take() } else { None };
            match self.put(0, author, sig, name, offset, total, part, checked) {
                Put::Complete => return true,
                Put::Partial(_) => offset += part.len() as u64,
                Put::Refused(_) => return false,
            }
        }
        self.has(&sig)
    }

    /// (v442) Le nom et l'auteur de cette carte, tels que ce relais les garde.
    pub fn name_of(&self, sig: &[u8; 32]) -> Option<(&str, &str)> {
        self.index.get(sig).map(|m| (m.name.as_str(), m.author.as_str()))
    }

    /// Le fichier de cette carte à servir par le nœud du relais : le compact s'il est là.
    pub fn served_file(&self, sig: &[u8; 32]) -> PathBuf {
        if self.packed.contains_key(sig) {
            self.dir.join(packed_file(sig))
        } else {
            self.dir.join(file(sig))
        }
    }

    /// Les cartes qui n'ont pas encore leur écriture compacte.
    pub fn unpacked(&self) -> Vec<[u8; 32]> {
        let mut v: Vec<[u8; 32]> = self
            .index
            .keys()
            .filter(|s| !self.packed.contains_key(*s))
            .copied()
            .collect();
        v.sort_unstable();
        v
    }

    /// L'écriture compacte de cette carte vient d'être posée à côté d'elle (`pack_stored`).
    /// Faux si la carte n'est plus là.
    pub fn note_packed(&mut self, sig: [u8; 32], size: u64) -> bool {
        if !self.index.contains_key(&sig) {
            let _ = std::fs::remove_file(self.dir.join(packed_file(&sig)));
            return false;
        }
        self.packed.insert(sig, size);
        true
    }

    /// Taille de l'écriture compacte de cette carte (0 : pas encore écrite).
    pub fn packed_size(&self, sig: &[u8; 32]) -> u64 {
        self.packed.get(sig).copied().unwrap_or(0)
    }

    /// Morceau d'une carte : (taille totale, octets).
    pub fn get(&self, sig: &[u8; 32], offset: u64) -> Option<(u64, Vec<u8>)> {
        let m = self.index.get(sig)?;
        use std::io::{Read, Seek, SeekFrom};
        let mut f = std::fs::File::open(self.dir.join(file(sig))).ok()?;
        f.seek(SeekFrom::Start(offset)).ok()?;
        let mut buf = vec![0u8; MAP_PART.min(m.size.saturating_sub(offset) as usize)];
        f.read_exact(&mut buf).ok()?;
        Some((m.size, buf))
    }

    pub fn entries(&self) -> Vec<MapEntry> {
        self.index
            .values()
            .filter(|m| self.fps.contains(&m.sig))
            .map(|m| MapEntry {
                sig: m.sig,
                name: m.name.clone(),
                author: m.author.clone(),
                size: m.size,
                plays: m.plays,
                waiting: 0,
                stored: true,
                players: m.players,
                certified: self.is_certified(&m.sig),
            })
            .collect()
    }

    /// (v350) Taille de cette carte sur le disque (0 : pas ici) : ses octets d'origine et
    /// son écriture compacte.
    pub fn size_of(&self, sig: &[u8; 32]) -> u64 {
        self.index
            .get(sig)
            .map_or(0, |m| m.size + self.packed_size(sig))
    }

    /// (v350) Les cartes qui ne servent plus : ni carte FPS, ni carte d'une partie ou d'un
    /// monde ouverts, ni celle d'un monde gardé (`keep`), et reçues il y a plus de `age`. Ce
    /// sont les cartes d'avant des mondes de construction : chaque ouverture en envoie une
    /// nouvelle. Supprimées ; rend combien et leurs octets.
    pub fn sweep(
        &mut self,
        keep: &std::collections::HashSet<[u8; 32]>,
        age: std::time::Duration,
    ) -> (usize, u64) {
        let old = |sig: &[u8; 32]| {
            std::fs::metadata(self.dir.join(file(sig)))
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|e| e >= age)
        };
        let gone: Vec<[u8; 32]> = self
            .index
            .keys()
            .filter(|s| {
                !self.fps.contains(*s) && !keep.contains(*s) && !self.uploads.contains_key(*s)
            })
            .filter(|s| old(s))
            .copied()
            .collect();
        let mut bytes = 0;
        for sig in &gone {
            if let Some(m) = self.index.remove(sig) {
                bytes += m.size + self.packed.remove(sig).unwrap_or(0);
            }
            let _ = std::fs::remove_file(self.dir.join(file(sig)));
            let _ = std::fs::remove_file(self.dir.join(packed_file(sig)));
            self.notes.remove(sig);
        }
        if !gone.is_empty() {
            self.save_index();
        }
        (gone.len(), bytes)
    }

    /// Un jeu se déconnecte : ses envois en cours sont abandonnés.
    pub fn forget(&mut self, from: u64) {
        self.uploads.retain(|_, u| u.0 != from);
    }
}

pub(crate) fn file(sig: &[u8; 32]) -> String {
    format!("{}.map", crypto::hex(sig))
}

/// Fichier de l'écriture compacte d'une carte, à côté de `file`.
pub(crate) fn packed_file(sig: &[u8; 32]) -> String {
    format!("{}.mcp", crypto::hex(sig))
}

/// Écrit en compact les cartes du dossier `dir` qui ne le sont pas encore (`sigs`), une par
/// une, sans tenir l'état du relais ; `done` est appelé pour chacune (signature, taille du
/// fichier compact). À lancer dans un fil à part : une grande carte prend une seconde.
pub(crate) fn pack_stored(dir: &std::path::Path, sigs: &[[u8; 32]], mut done: impl FnMut([u8; 32], u64)) {
    for sig in sigs {
        let Ok(map) = std::fs::read(dir.join(file(sig))) else {
            continue;
        };
        if game::signature(&map) != *sig {
            continue;
        }
        let packed = minelib_net::compact::pack_map(&map);
        if crate::accounts::write_atomic(&dir.join(packed_file(sig)), &packed).is_ok() {
            done(*sig, packed.len() as u64);
        }
        // (Le relais sert d'abord ses joueurs.)
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
}

/// (v340) Fichier des cartes certifiées.
const CERTIFIED_FILE: &str = "certifiees.bin";

#[cfg(test)]
mod tests {
    use super::*;

    fn store(maps: &[(u8, u32)]) -> Store {
        let dir = std::env::temp_dir().join(format!("minelib-cartes-{}", rand::random::<u32>()));
        let mut s = Store::open(dir).unwrap();
        for &(n, plays) in maps {
            let meta = Meta {
                sig: [n; 32],
                name: format!("carte {n}"),
                author: "essai".into(),
                size: 1,
                plays,
                players: 10,
            };
            s.index.insert([n; 32], meta);
        }
        s
    }

    fn names(from: usize, n: usize) -> Vec<String> {
        (from..from + n).map(|i| format!("Joueur{i}")).collect()
    }

    /// (v307) Une carte ne compte pour le classement qu'une fois jouée par 20 comptes
    /// différents : un même salon qui la rejoue cent fois n'y suffit pas, les bots ne
    /// comptent pas. Et elle n'y compte plus quand un quart de ses joueurs l'ont signalée.
    #[test]
    fn a_map_counts_for_the_ranking_only_with_enough_different_players_and_few_reports() {
        // Sur un relais qui connaît peu de joueurs, un salon complet suffit (pas 9).
        let mut small = store(&[(1, 0)]);
        small.seen(&[1; 32], &names(0, 9));
        assert!(!small.rankable(&[1; 32]));
        small.seen(&[1; 32], &names(9, 1));
        assert!(small.rankable(&[1; 32]) && small.needed() == RANK_PLAYERS_MIN);
        // Un relais qui a vu jouer 50 comptes : il en faut 20.
        let mut s = store(&[(1, 0), (2, 0), (3, 0)]);
        s.seen(&[3; 32], &names(100, 40));
        let lobby = names(0, 10);
        for _ in 0..100 {
            s.played(&[1; 32], &lobby);
        }
        assert_eq!(s.index[&[1; 32]].plays, 100);
        assert!(!s.rankable(&[1; 32]) && !s.among_top(&[1; 32], 10));
        s.played(&[1; 32], &["BOT Albert".into(), "BOT Fox".into()]);
        s.played(&[1; 32], &names(10, 9));
        assert!(!s.rankable(&[1; 32]), "19 comptes");
        s.played(&[1; 32], &names(19, 1));
        assert!(s.rankable(&[1; 32]) && s.among_top(&[1; 32], 10));
        assert_eq!(s.needed(), RANK_PLAYERS);
        // Une carte qui ne peut pas compter ne prend pas de place devant les autres.
        for _ in 0..500 {
            s.played(&[2; 32], &lobby);
        }
        assert!(!s.rankable(&[2; 32]) && s.among_top(&[1; 32], 1));
        // Signalements : un par compte ; au quart des joueurs, la carte ne compte plus.
        for p in names(0, 4) {
            assert!(s.report(&[1; 32], &p));
            assert!(
                !s.report(&[1; 32], &p.to_uppercase()),
                "une fois par compte"
            );
        }
        assert!(s.rankable(&[1; 32]), "4 sur 20");
        assert!(s.report(&[1; 32], "Joueur4"));
        assert!(!s.rankable(&[1; 32]) && !s.among_top(&[1; 32], 10));
        assert!(!s.report(&[9; 32], "Joueur1"), "carte inconnue");
        // Tout cela se relit après un redémarrage du relais.
        let dir = s.dir.clone();
        std::fs::write(dir.join(file(&[1; 32])), b"x").unwrap();
        s.save_index();
        let again = Store::open(dir).unwrap();
        assert!(again.index.contains_key(&[1; 32]) && !again.rankable(&[1; 32]));
        assert_eq!(again.notes[&[1; 32]].players.len(), 20);
    }

    /// Une carte déjà très jouée avant la v307 reste comptée ; une carte peu jouée devra
    /// trouver ses 20 joueurs.
    #[test]
    fn maps_already_much_played_stay_ranked() {
        let s = store(&[(1, 40), (2, 5)]);
        let dir = s.dir.clone();
        for n in [1u8, 2] {
            std::fs::write(dir.join(file(&[n; 32])), b"x").unwrap();
        }
        s.save_index();
        let again = Store::open(dir).unwrap();
        assert!(again.rankable(&[1; 32]) && !again.rankable(&[2; 32]));
    }

    /// (Place) Une carte FPS que personne n'a lancée depuis trente jours quitte la liste et
    /// son fichier est effacé ; une carte certifiée reste, comme une carte qu'une partie
    /// attend, ou une carte lancée depuis. Une carte d'avant le fichier des heures a ses
    /// trente jours à partir de la mise à jour.
    #[test]
    fn a_map_nobody_launched_for_thirty_days_goes_but_certified_maps_stay() {
        const DAY: u64 = 86_400;
        let s = store(&[(1, 3), (2, 3), (3, 3), (4, 3), (5, 3)]);
        let dir = s.dir.clone();
        for n in 1u8..=5 {
            std::fs::write(dir.join(file(&[n; 32])), b"carte").unwrap();
            std::fs::write(dir.join(packed_file(&[n; 32])), b"c").unwrap();
        }
        s.save_index();
        // Relais d'avant `actives.bin` : la liste FPS existe, sans heures.
        let v: Vec<[u8; 32]> = (1u8..=5).map(|n| [n; 32]).collect();
        std::fs::write(dir.join("fps.bin"), postcard::to_allocvec(&v).unwrap()).unwrap();
        let mut s = Store::open(dir.clone()).unwrap();
        let t0 = unix_now();
        let none = std::collections::HashSet::new();
        // À la mise à jour, rien ne part, même trente jours plus tard moins une heure.
        assert!(s.sweep_idle(t0 + 30 * DAY - 3600, 30, &none).0.is_empty());
        assert!(s.certify([2; 32], true));
        s.last.insert([3; 32], t0 + 10 * DAY);
        let waiting: std::collections::HashSet<[u8; 32]> = [[4; 32]].into_iter().collect();
        let (mut gone, bytes) = s.sweep_idle(t0 + 30 * DAY, 30, &waiting);
        gone.sort();
        assert_eq!(gone, vec![[1; 32], [5; 32]]);
        assert_eq!(bytes, 2 * (1 + 1));
        for n in [1u8, 5] {
            assert!(!s.listed(&[n; 32]) && !s.has(&[n; 32]));
            assert!(!dir.join(file(&[n; 32])).exists() && !dir.join(packed_file(&[n; 32])).exists());
        }
        // Certifiée, attendue, lancée depuis : là.
        for n in [2u8, 3, 4] {
            assert!(s.listed(&[n; 32]), "carte {n}");
        }
        // Après un redémarrage : les heures sont relues, les cartes effacées ne reviennent pas.
        let mut again = Store::open(dir.clone()).unwrap();
        assert!(!again.listed(&[1; 32]) && again.listed(&[3; 32]));
        assert_eq!(again.last[&[3; 32]], t0 + 10 * DAY);
        // La carte 3 a été jouée au jour 10 : elle part au jour 40, pas avant. La carte 4
        // reste tant qu'une partie l'attend.
        assert!(again.sweep_idle(t0 + 40 * DAY - 1, 30, &waiting).0.is_empty());
        assert_eq!(again.sweep_idle(t0 + 40 * DAY, 30, &waiting).0, vec![[3; 32]]);
        assert!(again.listed(&[2; 32]), "certifiée : toujours là");
        assert!(again.listed(&[4; 32]), "attendue : toujours là");
        // Lancée en ligne : la carte compte comme jouée ce jour-là.
        again.mark_fps([4; 32]);
        assert!(again.sweep_idle(unix_now() + 30 * DAY - 60, 30, &none).0.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (v340) Une certification reste après un redémarrage du relais, et se retire.
    #[test]
    fn a_certification_is_kept_on_disk() {
        let dir =
            std::env::temp_dir().join(format!("minelib-certifiees-{}", rand::random::<u32>()));
        let mut s = Store::open(dir.clone()).unwrap();
        assert!(!s.is_certified(&[7; 32]));
        assert!(s.certify([7; 32], true));
        assert!(!s.certify([7; 32], true), "déjà certifiée");
        let mut again = Store::open(dir.clone()).unwrap();
        assert!(again.is_certified(&[7; 32]));
        assert!(again.certify([7; 32], false));
        assert!(!Store::open(dir.clone()).unwrap().is_certified(&[7; 32]));
        let _ = std::fs::remove_dir_all(dir);
    }
}
