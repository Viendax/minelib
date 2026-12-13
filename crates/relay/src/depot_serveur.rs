//! (v508) Le « dépôt » : une machine Linux que n'importe qui installe (`minelib-relay --depot`,
//! `deploiement/depot-linux`) pour garder des objets du jeu, comme un gardien du dehors (un
//! relais Nostr public, `depot.rs`), mais pour Minelib seulement. « Pas plus de confiance
//! qu'un joueur » (Viendax, 12 décembre 2026) : il ne voit ni compte, ni mot de passe, ni
//! adresse IP, et ne peut ni ouvrir ni changer ce qu'il garde.
//!
//! **Ce qu'il garde** : les événements de l'application (`nostr::KIND_APP`, remplaçables par
//! auteur et étiquette `d` : la dernière version seule) et les demandes d'effacement
//! (`nostr::KIND_DELETE`), signés (vérifiés à l'arrivée), avec une date de fin, d'une adresse du
//! dépôt du jeu (étiquette `d` : 64 caractères hexadécimaux). Rien d'autre : ni un autre genre,
//! ni une autre forme d'adresse, ni un objet sans date de fin ou trop gros. Ce que le jeu y pose
//! est scellé (illisible ici) ; ce qu'un relais lit, il le vérifie et le compare avec l'autre
//! gardien qui a la même chose (`stockes`, `depot`).
//!
//! **Comment on le joint** : par iroh (`minelib_p2p::DEPOT_ALPN`), depuis un nœud anonyme vers
//! le sien, anonyme aussi : par les serveurs relais d'iroh seulement, ni son adresse IP ni celle
//! de qui s'y connecte n'est visible de l'autre bout. Et, si on le règle (`facade`), en WebSocket
//! sur cette machine derrière une façade (Cloudflare : `deploiement/depot-cloudflare`). Il parle
//! comme un relais Nostr : `["EVENT", …]` → `["OK", …]`, `["REQ", s, {"#d": […]}]` → les
//! événements, puis `["EOSE", s]`.
//!
//! **Sa place** : `place` Go (5 par défaut), réglable dans `depot.txt`, dans son dossier. Plein,
//! il refuse (« blocked: full ») et les relais en prennent un autre. Une version remplacée,
//! effacée ou finie libère sa place. **Ses limites**, par nœud qui s'y connecte : poses, lectures
//! et octets par heure (`Seaux`) ; au-delà, il refuse sans rien perdre.
//!
//! **Où dorment les objets** (`Stock`) : des fichiers dans son dossier (`objets/ab/<empreinte>.json`),
//! ou, (v523) quand `MINELIB_DEPOT_BASE` est réglée, une base MySQL ou MariaDB (`depot_base` ;
//! programme compilé avec la fonction `depot-mysql`, comme celui des Releases pour Linux). Passé
//! à une base, il y reprend au démarrage les fichiers qu'il gardait, puis les efface. Les mêmes
//! règles décident de ce qui est gardé, et l'index est en mémoire, dans les deux cas.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use minelib_net::nostr::{self, Event};
use sha1::{Digest, Sha1};

/// La place par défaut (Go).
pub const PLACE_DEFAUT_GO: u64 = 5;
/// Le fichier des réglages, dans le dossier du dépôt.
pub const REGLAGES: &str = "depot.txt";
/// Le plus gros événement gardé (JSON) : un objet scellé de 32 Kio en base64 en fait 45.
const EVENEMENT_MAX: usize = 64 * 1024;
/// Le plus gros message reçu.
const MESSAGE_MAX: usize = 128 * 1024;
/// Au plus tant d'adresses par demande de lecture, et d'événements rendus.
const LECTURE_ADRESSES_MAX: usize = 256;
const LECTURE_MAX: usize = 1024;
/// (v523) Lus par lots de tant (une requête à la base par lot).
const LECTURE_LOT: usize = 32;
/// Une date de fin au plus si loin (la vie d'un objet du jeu, et une marge).
const VIE_MAX_S: u64 = minelib_net::depot::VIE_MAX_S + 30 * 86_400;
/// Un événement daté de plus loin dans le futur est refusé.
const AVANCE_MAX_S: u64 = 600;
/// Par nœud : poses, lectures et octets posés par heure, et ce qu'il peut faire d'un coup.
const POSES_HEURE: f64 = 1200.0;
const POSES_RAFALE: f64 = 300.0;
const LECTURES_HEURE: f64 = 7200.0;
const LECTURES_RAFALE: f64 = 600.0;
const OCTETS_HEURE: f64 = 200e6;
const OCTETS_RAFALE: f64 = 20e6;
const LUS_HEURE: f64 = 1e9;
const LUS_RAFALE: f64 = 100e6;
/// Pour toute la machine (des nœuds, il s'en crée autant qu'on veut) : octets posés et lus par
/// heure, et d'un coup.
const TOUS_OCTETS_HEURE: f64 = 2e9;
const TOUS_OCTETS_RAFALE: f64 = 200e6;
const TOUS_LUS_HEURE: f64 = 10e9;
const TOUS_LUS_RAFALE: f64 = 1e9;
/// Derrière la façade, on ne distingue pas qui se connecte (on n'en lit pas l'adresse) : un
/// seul compte pour tous, qui a tant de fois les limites d'un nœud.
const FACADE: &str = "facade";
const FACADE_FOIS: f64 = 16.0;
/// Le compte de toute la machine.
const TOUS: &str = "*";
/// Connexions en même temps, en tout et par nœud.
const CONNEXIONS_MAX: usize = 256;
const CONNEXIONS_NOEUD_MAX: usize = 16;
/// Une connexion muette si longtemps est refermée.
const SILENCE: Duration = Duration::from_secs(120);
/// Le ménage (les objets finis) tous les…
const MENAGE: Duration = Duration::from_secs(600);

fn maintenant() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// Les réglages du dépôt (`depot.txt`).
#[derive(Clone, Debug, PartialEq)]
pub struct Reglages {
    /// La place pour les objets (octets).
    pub place: u64,
    /// (Facultatif) Écoute WebSocket sur cette machine, pour une façade.
    pub facade: Option<SocketAddr>,
}

impl Default for Reglages {
    fn default() -> Self {
        Reglages { place: PLACE_DEFAUT_GO << 30, facade: None }
    }
}

const REGLAGES_DEPART: &str = "\
# Le dépôt Minelib : ses réglages, relus à chaque démarrage (systemctl restart minelib-depot).
#
# La place gardée pour les objets du jeu, en Go (5 par défaut). Plein, il refuse les nouveaux
# objets et les relais en prennent un autre ; rien n'est perdu.
place = 5
#
# (Facultatif) Écouter aussi en WebSocket sur cette machine, pour une façade (Cloudflare) :
# une adresse et un port de cette machine. Sans cette ligne, on ne le joint que par iroh.
# facade = 127.0.0.1:27660
";

/// Lit `depot.txt` dans `dossier` ; l'écrit avec les valeurs de départ s'il n'y est pas.
/// Une ligne illisible est ignorée (la valeur de départ reste).
pub fn lire_reglages(dossier: &Path) -> Reglages {
    let chemin = dossier.join(REGLAGES);
    let texte = match std::fs::read_to_string(&chemin) {
        Ok(t) => t,
        Err(_) => {
            let _ = std::fs::create_dir_all(dossier);
            let _ = std::fs::write(&chemin, REGLAGES_DEPART);
            REGLAGES_DEPART.to_string()
        }
    };
    reglages_de(&texte)
}

fn reglages_de(texte: &str) -> Reglages {
    let mut r = Reglages::default();
    for l in texte.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let Some((cle, valeur)) = l.split_once('=') else { continue };
        let valeur = valeur.trim();
        match cle.trim() {
            "place" => {
                let chiffres = valeur.trim_end_matches(|c: char| !c.is_ascii_digit() && c != '.');
                if let Ok(go) = chiffres.trim().replace(',', ".").parse::<f64>() {
                    if go > 0.0 && go < 1e6 {
                        r.place = (go * (1u64 << 30) as f64) as u64;
                    }
                }
            }
            "facade" => r.facade = valeur.parse().ok(),
            _ => {}
        }
    }
    r
}

/// Une version gardée.
#[derive(Clone, Debug)]
struct Garde {
    id: String,
    cree: u64,
    fin: u64,
    taille: u64,
}

/// Une demande d'effacement gardée.
#[derive(Clone, Debug)]
struct Effacement {
    auteur: String,
    adresses: Vec<String>,
    cree: u64,
    fin: u64,
    taille: u64,
}

/// (v523) Où dorment les objets du dépôt.
#[derive(Clone)]
enum Stock {
    /// Un fichier par objet : `ab/<empreinte>.json` dans ce dossier (`objets`).
    Fichiers(PathBuf),
    /// Une base MySQL (`MINELIB_DEPOT_BASE`).
    #[cfg(feature = "depot-mysql")]
    Base(Arc<crate::depot_base::Base>),
}

impl Stock {
    fn chemin(dossier: &Path, id: &str) -> PathBuf {
        dossier.join(&id[..2]).join(format!("{id}.json"))
    }

    /// Garde l'objet `id` (`json`, qui finit à `fin`).
    fn ecrire(&self, id: &str, fin: u64, json: &str) -> Result<(), String> {
        let r = match self {
            Stock::Fichiers(dossier) => {
                let _ = fin;
                let chemin = Stock::chemin(dossier, id);
                let dir = chemin.parent().expect("sous-dossier");
                let tmp = dir.join(format!("{id}.tmp"));
                std::fs::create_dir_all(dir)
                    .and_then(|_| std::fs::write(&tmp, json))
                    .and_then(|_| std::fs::rename(&tmp, &chemin))
                    .map_err(|e| {
                        let _ = std::fs::remove_file(&tmp);
                        e.to_string()
                    })
            }
            #[cfg(feature = "depot-mysql")]
            Stock::Base(b) => b.ecrire(id, fin, json),
        };
        r.map_err(|e| {
            log::warn!("dépôt : écriture impossible ({e})");
            "error: storage".to_string()
        })
    }

    /// Oublie l'objet `id`. (La base ne répond pas : il sera effacé au prochain démarrage, comme
    /// tout ce qui n'est plus gardé.)
    fn oublier(&self, id: &str) {
        match self {
            Stock::Fichiers(dossier) => {
                let _ = std::fs::remove_file(Stock::chemin(dossier, id));
            }
            #[cfg(feature = "depot-mysql")]
            Stock::Base(b) => {
                if let Err(e) = b.oublier(&[id.to_string()]) {
                    log::warn!("dépôt : effacement impossible ({e}) : au prochain démarrage");
                }
            }
        }
    }

    /// Les objets de ces empreintes, dans cet ordre (ceux qui n'y sont plus manquent).
    fn lire(&self, ids: &[String]) -> Result<Vec<Event>, String> {
        match self {
            Stock::Fichiers(dossier) => Ok(ids
                .iter()
                .filter_map(|id| std::fs::read(Stock::chemin(dossier, id)).ok())
                .filter_map(|b| serde_json::from_slice::<Event>(&b).ok())
                .collect()),
            #[cfg(feature = "depot-mysql")]
            Stock::Base(b) => {
                let mut lus: HashMap<String, Vec<u8>> = b
                    .lire(ids)
                    .map_err(|e| {
                        log::warn!("dépôt : lecture impossible ({e})");
                        "error: storage".to_string()
                    })?
                    .into_iter()
                    .collect();
                Ok(ids
                    .iter()
                    .filter_map(|id| lus.remove(id))
                    .filter_map(|b| serde_json::from_slice::<Event>(&b).ok())
                    .collect())
            }
        }
    }
}

/// Ce que le dépôt garde (`Stock`) et son index.
pub struct Magasin {
    stock: Stock,
    place: u64,
    pris: u64,
    /// (auteur, adresse) → la dernière version.
    objets: HashMap<(String, String), Garde>,
    /// adresse → les auteurs qui y ont une version.
    par_adresse: HashMap<String, Vec<String>>,
    /// empreinte → demande d'effacement.
    effacements: HashMap<String, Effacement>,
    /// adresse → les demandes d'effacement qui la visent.
    eff_par_adresse: HashMap<String, Vec<String>>,
    /// (auteur, adresse) → la date de sa dernière demande d'effacement : rien de lui jusque-là
    /// n'est repris.
    efface_jusqua: HashMap<(String, String), u64>,
}

fn est_adresse(d: &str) -> bool {
    d.len() == 64 && d.bytes().all(|b| b.is_ascii_hexdigit())
}

fn est_empreinte(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// L'adresse visée par une étiquette `a` d'une demande d'effacement de `auteur`.
fn adresse_visee(t: &[String], auteur: &str) -> Option<String> {
    if t.first().map(String::as_str) != Some("a") {
        return None;
    }
    let mut parts = t.get(1)?.splitn(3, ':');
    let genre = parts.next()?;
    let qui = parts.next()?;
    let d = parts.next()?;
    (genre == nostr::KIND_APP.to_string() && qui == auteur && est_adresse(d)).then(|| d.to_string())
}

/// Les fichiers d'un dossier `objets` (dans ses sous-dossiers `ab`).
fn fichiers_de(objets: &Path) -> Vec<PathBuf> {
    let sous: Vec<PathBuf> = std::fs::read_dir(objets).into_iter().flatten().flatten().map(|e| e.path()).collect();
    sous.iter()
        .flat_map(|s| std::fs::read_dir(s).into_iter().flatten().flatten().map(|f| f.path()))
        .collect()
}

impl Magasin {
    /// Ouvre le magasin de `dossier` (relit ce qui y est, un fichier à la fois : jamais tout en
    /// mémoire ; ce qui est illisible, fini, remplacé ou d'une autre forme est effacé). L'ordre
    /// de lecture ne change rien : le même état qu'à l'arrivée.
    pub fn ouvrir(dossier: &Path, place: u64, now: u64) -> Magasin {
        let dossier = dossier.join("objets");
        let _ = std::fs::create_dir_all(&dossier);
        let mut m = Magasin::vide(Stock::Fichiers(dossier.clone()), place);
        for p in fichiers_de(&dossier) {
            let ev = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Event>(&b).ok());
            let garde = match ev {
                Some(ev) if est_empreinte(&ev.id) && p == Stock::chemin(&dossier, &ev.id) => {
                    m.ranger(&ev, now, false).is_ok()
                }
                _ => false,
            };
            if !garde {
                let _ = std::fs::remove_file(&p);
            }
        }
        m
    }

    fn vide(stock: Stock, place: u64) -> Magasin {
        Magasin {
            stock,
            place,
            pris: 0,
            objets: HashMap::new(),
            par_adresse: HashMap::new(),
            effacements: HashMap::new(),
            eff_par_adresse: HashMap::new(),
            efface_jusqua: HashMap::new(),
        }
    }

    /// (v523) Ouvre le magasin dans la base de `adresse` (`MINELIB_DEPOT_BASE`) : relit ce
    /// qu'elle garde, une page à la fois (ce qui est illisible, fini, remplacé ou d'une autre
    /// forme est effacé, comme avec les fichiers), puis y reprend les fichiers que `dossier` garde
    /// encore (un dépôt qui passait par des fichiers) et les efface une fois dans la base.
    #[cfg(feature = "depot-mysql")]
    pub fn ouvrir_base(dossier: &Path, adresse: &str, place: u64, now: u64) -> Result<Magasin, String> {
        let base = Arc::new(crate::depot_base::Base::ouvrir(adresse)?);
        let mut m = Magasin::vide(Stock::Base(base.clone()), place);
        let (mut apres, mut de_trop) = (String::new(), Vec::new());
        loop {
            let page = base.page(&apres, 200)?;
            let Some((dernier, _)) = page.last() else { break };
            apres = dernier.clone();
            for (id, json) in page {
                let ev = serde_json::from_slice::<Event>(&json).ok();
                let garde = match ev {
                    Some(ev) if est_empreinte(&ev.id) && ev.id == id => m.ranger(&ev, now, false).is_ok(),
                    _ => false,
                };
                if !garde {
                    de_trop.push(id);
                }
            }
        }
        if !de_trop.is_empty() {
            base.oublier(&de_trop)?;
            log::info!("dépôt : {} objet(s) qui n'étaient plus gardés, effacés de la base", de_trop.len());
        }
        let (repris, restes) = m.reprendre_fichiers(&dossier.join("objets"), now);
        if repris + restes > 0 {
            log::info!(
                "dépôt : {repris} fichier(s) repris dans la base{}",
                if restes > 0 { format!(" ; {restes} gardé(s), la base ne les prend pas encore") } else { String::new() }
            );
        }
        Ok(m)
    }

    /// (v523) Les fichiers d'un dépôt qui passait par des fichiers (`objets`), dans la base : ce
    /// qui y est gardé (par les mêmes règles) y est écrit, puis son fichier est effacé ; ce qui
    /// ne l'est pas (fini, remplacé, illisible) est effacé ; si la base n'écrit pas, le fichier
    /// reste (repris au prochain démarrage). Le dossier vide est retiré. Rend (repris, restés).
    #[cfg(feature = "depot-mysql")]
    fn reprendre_fichiers(&mut self, objets: &Path, now: u64) -> (usize, usize) {
        let (mut repris, mut restes) = (0, 0);
        for p in fichiers_de(objets) {
            let ev = std::fs::read(&p).ok().and_then(|b| serde_json::from_slice::<Event>(&b).ok());
            let r = match ev {
                Some(ev) if est_empreinte(&ev.id) && p == Stock::chemin(objets, &ev.id) => self.ranger(&ev, now, true),
                _ => Err("invalid".into()),
            };
            if matches!(&r, Err(e) if e == "error: storage") {
                restes += 1;
                continue;
            }
            if r.is_ok() {
                repris += 1;
            }
            let _ = std::fs::remove_file(&p);
        }
        if restes == 0 {
            for sous in std::fs::read_dir(objets).into_iter().flatten().flatten() {
                let _ = std::fs::remove_dir(sous.path());
            }
            let _ = std::fs::remove_dir(objets);
        }
        (repris, restes)
    }

    /// Les octets pris.
    pub fn pris(&self) -> u64 {
        self.pris
    }

    /// Les objets gardés (dernières versions).
    pub fn nombre(&self) -> usize {
        self.objets.len()
    }

    /// Pose un événement reçu : vérifié, puis gardé (ou refusé, avec la raison, à la manière
    /// des relais Nostr). Une version plus ancienne que celle qu'on a est acceptée sans rien
    /// changer.
    pub fn poser(&mut self, ev: &Event, now: u64) -> Result<(), String> {
        if !nostr::verify(ev) {
            return Err("invalid: bad signature".into());
        }
        self.ranger(ev, now, true)
    }

    /// Vérifie la forme de `ev` (pas sa signature) et le range ; `ecrire` : l'écrit là où
    /// dorment les objets (sinon il y est déjà).
    fn ranger(&mut self, ev: &Event, now: u64, ecrire: bool) -> Result<(), String> {
        if !est_empreinte(&ev.id) {
            return Err("invalid: id".into());
        }
        if ev.created_at > now + AVANCE_MAX_S {
            return Err("invalid: created_at in the future".into());
        }
        let json = serde_json::to_string(ev).map_err(|_| "invalid: json".to_string())?;
        if json.len() > EVENEMENT_MAX {
            return Err("invalid: too large".into());
        }
        let taille = json.len() as u64;
        match ev.kind {
            nostr::KIND_APP => {
                let d = nostr::tag(ev, "d").unwrap_or("");
                if !est_adresse(d) || ev.tags.iter().filter(|t| t.first().map(String::as_str) == Some("d")).count() != 1 {
                    return Err("blocked: not a Minelib object".into());
                }
                let fin: u64 = nostr::tag(ev, "expiration")
                    .and_then(|v| v.parse().ok())
                    .ok_or_else(|| "blocked: no expiration".to_string())?;
                if fin <= now {
                    return Err("invalid: expired".into());
                }
                if fin > now + VIE_MAX_S {
                    return Err("blocked: expiration too far".into());
                }
                let cle = (ev.pubkey.clone(), d.to_string());
                if self.efface_jusqua.get(&cle).is_some_and(|&t| ev.created_at <= t) {
                    return Err("blocked: deleted".into());
                }
                let ancien = self.objets.get(&cle).cloned();
                if let Some(a) = &ancien {
                    // La plus récente reste, et du même instant la plus petite empreinte (comme
                    // les relais Nostr) : le même choix quel que soit l'ordre d'arrivée.
                    if a.id == ev.id || a.cree > ev.created_at || (a.cree == ev.created_at && a.id < ev.id) {
                        // Déjà là, ou une version qui reste : rien à faire. Au chargement, la
                        // version qui ne reste pas est de trop sur le disque.
                        return if ecrire || a.id == ev.id { Ok(()) } else { Err("duplicate: replaced".into()) };
                    }
                }
                let libere = ancien.as_ref().map_or(0, |a| a.taille);
                if self.pris - libere + taille > self.place {
                    return Err("blocked: full".into());
                }
                if ecrire {
                    self.stock.ecrire(&ev.id, fin, &json)?;
                }
                if let Some(a) = ancien {
                    self.stock.oublier(&a.id);
                    self.pris -= a.taille;
                } else {
                    self.par_adresse.entry(cle.1.clone()).or_default().push(cle.0.clone());
                }
                self.pris += taille;
                self.objets.insert(cle, Garde { id: ev.id.clone(), cree: ev.created_at, fin, taille });
                Ok(())
            }
            nostr::KIND_DELETE => {
                let adresses: Vec<String> = ev.tags.iter().filter_map(|t| adresse_visee(t, &ev.pubkey)).collect();
                if adresses.is_empty() || adresses.len() > 64 {
                    return Err("blocked: not a Minelib deletion".into());
                }
                if self.effacements.contains_key(&ev.id) {
                    return Ok(());
                }
                let fin = ev.created_at + VIE_MAX_S;
                if fin <= now {
                    return Err("invalid: expired".into());
                }
                if self.pris + taille > self.place {
                    return Err("blocked: full".into());
                }
                if ecrire {
                    self.stock.ecrire(&ev.id, fin, &json)?;
                }
                for d in &adresses {
                    let cle = (ev.pubkey.clone(), d.clone());
                    let t = self.efface_jusqua.entry(cle.clone()).or_insert(0);
                    *t = (*t).max(ev.created_at);
                    if self.objets.get(&cle).is_some_and(|g| g.cree <= ev.created_at) {
                        self.retirer_objet(&cle);
                    }
                    self.eff_par_adresse.entry(d.clone()).or_default().push(ev.id.clone());
                }
                self.pris += taille;
                self.effacements.insert(
                    ev.id.clone(),
                    Effacement { auteur: ev.pubkey.clone(), adresses, cree: ev.created_at, fin, taille },
                );
                Ok(())
            }
            _ => Err("blocked: kind".into()),
        }
    }

    fn retirer_objet(&mut self, cle: &(String, String)) {
        if let Some(g) = self.objets.remove(cle) {
            self.stock.oublier(&g.id);
            self.pris -= g.taille;
            if let Some(v) = self.par_adresse.get_mut(&cle.1) {
                v.retain(|a| *a != cle.0);
                if v.is_empty() {
                    self.par_adresse.remove(&cle.1);
                }
            }
        }
    }

    /// Ce qui est gardé à ces adresses (les dernières versions de chaque auteur, et les
    /// demandes d'effacement qui les visent), lu là où dorment les objets ; au plus `max`.
    pub fn lire(&self, adresses: &[String], now: u64, max: usize) -> Vec<Event> {
        self.stock.lire(&self.chercher(adresses, now, max)).unwrap_or_default()
    }

    /// Les empreintes de ce qui est gardé à ces adresses (sans les lire : on les lit après,
    /// verrou rendu, par lots).
    fn chercher(&self, adresses: &[String], now: u64, max: usize) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for d in adresses.iter().take(LECTURE_ADRESSES_MAX) {
            for auteur in self.par_adresse.get(d).into_iter().flatten() {
                if let Some(g) = self.objets.get(&(auteur.clone(), d.clone())) {
                    if g.fin > now && !ids.contains(&g.id) {
                        ids.push(g.id.clone());
                    }
                }
            }
            for id in self.eff_par_adresse.get(d).into_iter().flatten() {
                if self.effacements.get(id).is_some_and(|e| e.fin > now) && !ids.contains(id) {
                    ids.push(id.clone());
                }
            }
        }
        ids.truncate(max);
        ids
    }

    /// Efface ce qui est fini ; rend combien.
    pub fn balayer(&mut self, now: u64) -> usize {
        let finis: Vec<(String, String)> =
            self.objets.iter().filter(|(_, g)| g.fin <= now).map(|(k, _)| k.clone()).collect();
        let n = finis.len();
        for k in finis {
            self.retirer_objet(&k);
        }
        let eff: Vec<String> =
            self.effacements.iter().filter(|(_, e)| e.fin <= now).map(|(k, _)| k.clone()).collect();
        for id in &eff {
            if let Some(e) = self.effacements.remove(id) {
                self.stock.oublier(id);
                self.pris -= e.taille;
                for d in &e.adresses {
                    if let Some(v) = self.eff_par_adresse.get_mut(d) {
                        v.retain(|x| x != id);
                        if v.is_empty() {
                            self.eff_par_adresse.remove(d);
                        }
                    }
                    let cle = (e.auteur.clone(), d.clone());
                    if self.efface_jusqua.get(&cle).is_some_and(|&t| t <= e.cree) {
                        self.efface_jusqua.remove(&cle);
                    }
                }
            }
        }
        n + eff.len()
    }
}

/// Ce qu'un nœud peut encore faire : un seau par sorte, qui se remplit avec le temps.
#[derive(Clone)]
struct Seau {
    niveau: f64,
    vu: Instant,
}

impl Seau {
    fn prendre(&mut self, n: f64, par_heure: f64, rafale: f64) -> bool {
        let dt = self.vu.elapsed().as_secs_f64();
        self.vu = Instant::now();
        self.niveau = (self.niveau + dt * par_heure / 3600.0).min(rafale);
        if self.niveau >= n {
            self.niveau -= n;
            true
        } else {
            false
        }
    }
}

#[derive(Default)]
struct Seaux {
    poses: HashMap<String, Seau>,
    lectures: HashMap<String, Seau>,
    octets: HashMap<String, Seau>,
    lus: HashMap<String, Seau>,
    connexions: HashMap<String, usize>,
    total: usize,
}

fn seau<'a>(m: &'a mut HashMap<String, Seau>, qui: &str, rafale: f64) -> &'a mut Seau {
    if m.len() > 10_000 {
        m.retain(|_, s| s.vu.elapsed() < Duration::from_secs(3600));
    }
    m.entry(qui.to_string()).or_insert_with(|| Seau { niveau: rafale, vu: Instant::now() })
}

/// Combien de fois les limites d'un nœud pour `qui`.
fn fois(qui: &str) -> f64 {
    if qui == FACADE {
        FACADE_FOIS
    } else {
        1.0
    }
}

impl Seaux {
    /// Prend `n` dans le seau de `qui` (sa limite : `heure` et `rafale`, fois `fois(qui)`) et,
    /// s'il y en a un (`tous`), dans celui de toute la machine : dans les deux, ou dans aucun.
    fn prendre(
        m: &mut HashMap<String, Seau>,
        qui: &str,
        n: f64,
        (heure, rafale): (f64, f64),
        tous: Option<(f64, f64)>,
    ) -> bool {
        let f = fois(qui);
        let mut lui = seau(m, qui, rafale * f).clone();
        if !lui.prendre(n, heure * f, rafale * f) {
            return false;
        }
        if let Some((heure, rafale)) = tous {
            if !seau(m, TOUS, rafale).prendre(n, heure, rafale) {
                return false;
            }
        }
        m.insert(qui.to_string(), lui);
        true
    }
}

/// L'état partagé du serveur.
pub struct Etat {
    magasin: Mutex<Magasin>,
    seaux: Mutex<Seaux>,
}

/// Le dépôt lancé : où le joindre sur cette machine.
pub struct Depot {
    /// Pour le nœud iroh du dépôt (`Node::serve_depot`) : chaque flux commence par les 32
    /// octets du nœud qui se connecte.
    pub iroh: SocketAddr,
    /// La façade (WebSocket sans préambule), si réglée.
    pub facade: Option<SocketAddr>,
    pub etat: Arc<Etat>,
}

impl Depot {
    /// Les octets pris et la place (pour le journal).
    pub fn place(&self) -> (u64, u64, usize) {
        let m = self.etat.magasin.lock().unwrap();
        (m.pris, m.place, m.objets.len())
    }
}

/// Lance le dépôt de `dossier` (réglages `depot.txt`) : son magasin, son écoute pour le nœud
/// iroh (sur cette machine seulement) et sa façade si elle est réglée, et son ménage.
pub fn lancer(dossier: &Path) -> io::Result<Depot> {
    let r = lire_reglages(dossier);
    lancer_avec(dossier, &r)
}

/// (v523) La variable d'environnement qui donne la base MySQL du dépôt
/// (`mysql://utilisateur:mot de passe@machine:3306/base`) ; sans elle, des fichiers.
pub const BASE: &str = "MINELIB_DEPOT_BASE";

/// (v523) Le magasin du dépôt de `dossier` : dans la base de `MINELIB_DEPOT_BASE` si elle est
/// réglée (jamais des fichiers à sa place : si ce programme ne sait pas parler à une base, ou que
/// la base ne répond pas, il ne démarre pas), sinon dans des fichiers.
pub fn ouvrir_magasin(dossier: &Path, place: u64) -> io::Result<Magasin> {
    let m = match std::env::var(BASE).ok().filter(|a| !a.trim().is_empty()) {
        #[cfg(feature = "depot-mysql")]
        Some(adresse) => {
            log::info!("dépôt : ses objets sont dans une base MySQL ({BASE})");
            Magasin::ouvrir_base(dossier, &adresse, place, maintenant()).map_err(io::Error::other)?
        }
        #[cfg(not(feature = "depot-mysql"))]
        Some(_) => {
            return Err(io::Error::other(format!(
                "{BASE} est réglée, mais ce programme ne sait pas parler à une base MySQL (compilé sans \
                 la fonction depot-mysql) : prendre celui des Releases pour Linux"
            )))
        }
        None => Magasin::ouvrir(dossier, place, maintenant()),
    };
    log::info!(
        "dépôt : {} objet(s), {:.1} Mo pris sur {:.1} Go",
        m.nombre(),
        m.pris() as f64 / 1e6,
        place as f64 / (1u64 << 30) as f64
    );
    Ok(m)
}

pub fn lancer_avec(dossier: &Path, r: &Reglages) -> io::Result<Depot> {
    let magasin = ouvrir_magasin(dossier, r.place)?;
    let etat = Arc::new(Etat { magasin: Mutex::new(magasin), seaux: Mutex::new(Seaux::default()) });
    let l = TcpListener::bind("127.0.0.1:0")?;
    let iroh = l.local_addr()?;
    ecouter(l, etat.clone(), true);
    let facade = match r.facade {
        Some(a) => {
            let l = TcpListener::bind(a)?;
            let at = l.local_addr()?;
            ecouter(l, etat.clone(), false);
            log::info!("dépôt : façade WebSocket sur {at}");
            Some(at)
        }
        None => None,
    };
    let e = etat.clone();
    std::thread::Builder::new().name("depot-menage".into()).spawn(move || loop {
        std::thread::sleep(MENAGE);
        let n = e.magasin.lock().unwrap().balayer(maintenant());
        if n > 0 {
            log::info!("dépôt : {n} objet(s) fini(s) effacé(s)");
        }
    })?;
    Ok(Depot { iroh, facade, etat })
}

fn ecouter(l: TcpListener, etat: Arc<Etat>, preambule: bool) {
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let e = etat.clone();
            std::thread::spawn(move || {
                let _ = servir(s, e, preambule);
            });
        }
    });
}

/// Une connexion : (iroh) le nœud qui se connecte, puis WebSocket.
fn servir(mut s: TcpStream, etat: Arc<Etat>, preambule: bool) -> io::Result<()> {
    s.set_read_timeout(Some(SILENCE))?;
    s.set_write_timeout(Some(SILENCE))?;
    let qui = if preambule {
        let mut n = [0u8; 32];
        s.read_exact(&mut n)?;
        minelib_net::crypto::hex(&n)
    } else {
        // Derrière une façade, ceux qui se connectent ne se distinguent pas (on n'en lit pas
        // l'adresse) : un seul compte pour tous.
        FACADE.to_string()
    };
    {
        let mut sx = etat.seaux.lock().unwrap();
        let par_noeud = sx.connexions.get(&qui).copied().unwrap_or(0);
        let limite = if preambule { CONNEXIONS_NOEUD_MAX } else { CONNEXIONS_MAX };
        if sx.total >= CONNEXIONS_MAX || par_noeud >= limite {
            return Ok(());
        }
        sx.total += 1;
        *sx.connexions.entry(qui.clone()).or_insert(0) += 1;
    }
    let r = converser(&mut s, &etat, &qui);
    let mut sx = etat.seaux.lock().unwrap();
    sx.total -= 1;
    if let Some(n) = sx.connexions.get_mut(&qui) {
        *n -= 1;
        if *n == 0 {
            sx.connexions.remove(&qui);
        }
    }
    r
}

fn poignee(s: &mut TcpStream) -> io::Result<()> {
    let mut entete = Vec::new();
    let mut b = [0u8; 1];
    while !entete.ends_with(b"\r\n\r\n") {
        if entete.len() > 16 * 1024 {
            return Err(io::Error::other("en-tête trop long"));
        }
        s.read_exact(&mut b)?;
        entete.push(b[0]);
    }
    let texte = String::from_utf8_lossy(&entete).to_string();
    let cle = texte
        .lines()
        .find_map(|l| {
            l.split_once(':').filter(|(n, _)| n.trim().eq_ignore_ascii_case("sec-websocket-key")).map(|(_, v)| v.trim().to_string())
        })
        .ok_or_else(|| io::Error::other("pas une demande WebSocket"))?;
    let accepte = base64::engine::general_purpose::STANDARD
        .encode(Sha1::digest(format!("{cle}258EAFA5-E914-47DA-95CA-C5AB0DC85B11").as_bytes()));
    write!(
        s,
        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accepte}\r\n\r\n"
    )
}

/// Lit une trame : (code, fin du message, données démasquées).
fn lire_trame(s: &mut TcpStream) -> io::Result<(u8, bool, Vec<u8>)> {
    let mut h = [0u8; 2];
    s.read_exact(&mut h)?;
    let masque = h[1] & 0x80 != 0;
    let mut n = (h[1] & 0x7f) as usize;
    if n == 126 {
        let mut b = [0u8; 2];
        s.read_exact(&mut b)?;
        n = u16::from_be_bytes(b) as usize;
    } else if n == 127 {
        let mut b = [0u8; 8];
        s.read_exact(&mut b)?;
        n = usize::try_from(u64::from_be_bytes(b)).unwrap_or(usize::MAX);
    }
    if n > MESSAGE_MAX {
        return Err(io::Error::other("trame trop grosse"));
    }
    let mut k = [0u8; 4];
    if masque {
        s.read_exact(&mut k)?;
    }
    let mut d = vec![0u8; n];
    s.read_exact(&mut d)?;
    if masque {
        for (i, b) in d.iter_mut().enumerate() {
            *b ^= k[i % 4];
        }
    }
    Ok((h[0] & 0x0f, h[0] & 0x80 != 0, d))
}

fn ecrire_trame(s: &mut TcpStream, code: u8, d: &[u8]) -> io::Result<()> {
    let mut t = vec![0x80 | code];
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

fn ecrire_texte(s: &mut TcpStream, texte: &str) -> io::Result<()> {
    ecrire_trame(s, 1, texte.as_bytes())
}

fn converser(s: &mut TcpStream, etat: &Arc<Etat>, qui: &str) -> io::Result<()> {
    poignee(s)?;
    let mut message: Vec<u8> = Vec::new();
    loop {
        let (code, fin, d) = lire_trame(s)?;
        match code {
            8 => {
                let _ = ecrire_trame(s, 8, &[]);
                return Ok(());
            }
            9 => {
                ecrire_trame(s, 10, &d)?;
                continue;
            }
            10 => continue,
            0..=2 => {
                if message.len() + d.len() > MESSAGE_MAX {
                    return Err(io::Error::other("message trop gros"));
                }
                message.extend_from_slice(&d);
                if !fin {
                    continue;
                }
            }
            _ => continue,
        }
        let texte = std::mem::take(&mut message);
        let Ok(serde_json::Value::Array(a)) = serde_json::from_slice::<serde_json::Value>(&texte) else {
            continue;
        };
        match a.first().and_then(|v| v.as_str()) {
            Some("EVENT") => {
                let Some(ev) = a.get(1).cloned().and_then(|v| serde_json::from_value::<Event>(v).ok()) else {
                    ecrire_texte(s, &serde_json::to_string(&("NOTICE", "invalid: event")).unwrap())?;
                    continue;
                };
                let permis = {
                    let mut sx = etat.seaux.lock().unwrap();
                    Seaux::prendre(&mut sx.poses, qui, 1.0, (POSES_HEURE, POSES_RAFALE), None)
                        && Seaux::prendre(
                            &mut sx.octets,
                            qui,
                            texte.len() as f64,
                            (OCTETS_HEURE, OCTETS_RAFALE),
                            Some((TOUS_OCTETS_HEURE, TOUS_OCTETS_RAFALE)),
                        )
                };
                let rep = if permis {
                    etat.magasin.lock().unwrap().poser(&ev, maintenant())
                } else {
                    Err("rate-limited: slow down".to_string())
                };
                let (ok, raison) = match rep {
                    Ok(()) => (true, String::new()),
                    Err(r) => (false, r),
                };
                ecrire_texte(s, &serde_json::to_string(&("OK", &ev.id, ok, raison)).unwrap())?;
            }
            Some("REQ") => {
                let sub = a.get(1).and_then(|v| v.as_str()).unwrap_or("").chars().take(64).collect::<String>();
                let permis = {
                    let mut sx = etat.seaux.lock().unwrap();
                    Seaux::prendre(&mut sx.lectures, qui, 1.0, (LECTURES_HEURE, LECTURES_RAFALE), None)
                };
                if !permis {
                    ecrire_texte(s, &serde_json::to_string(&("CLOSED", &sub, "rate-limited: slow down")).unwrap())?;
                    continue;
                }
                // Les adresses demandées par `#d`, de tous les filtres de la demande.
                let mut adresses: Vec<String> = Vec::new();
                for f in a.iter().skip(2) {
                    for d in f["#d"].as_array().into_iter().flatten().filter_map(|x| x.as_str()) {
                        if est_adresse(d) && !adresses.iter().any(|x| x == d) {
                            adresses.push(d.to_string());
                        }
                    }
                }
                let (stock, ids) = {
                    let m = etat.magasin.lock().unwrap();
                    (m.stock.clone(), m.chercher(&adresses, maintenant(), LECTURE_MAX))
                };
                // Par lots, verrou rendu ; au-delà de ce qu'il peut encore lire, la demande se
                // ferme (il redemandera plus tard). (v523) Ce que le stock ne rend pas (la base ne
                // répond pas) la ferme aussi : rien ne passe pour « il n'y a rien ».
                let mut coupe = None;
                'lots: for lot in ids.chunks(LECTURE_LOT) {
                    let evs = match stock.lire(lot) {
                        Ok(evs) => evs,
                        Err(e) => {
                            coupe = Some(e);
                            break;
                        }
                    };
                    for ev in evs {
                        let t = serde_json::to_string(&("EVENT", &sub, &ev)).unwrap();
                        let permis = {
                            let mut sx = etat.seaux.lock().unwrap();
                            Seaux::prendre(
                                &mut sx.lus,
                                qui,
                                t.len() as f64,
                                (LUS_HEURE, LUS_RAFALE),
                                Some((TOUS_LUS_HEURE, TOUS_LUS_RAFALE)),
                            )
                        };
                        if !permis {
                            coupe = Some("rate-limited: slow down".into());
                            break 'lots;
                        }
                        ecrire_texte(s, &t)?;
                    }
                }
                match coupe {
                    Some(raison) => ecrire_texte(s, &serde_json::to_string(&("CLOSED", &sub, raison)).unwrap())?,
                    None => ecrire_texte(s, &serde_json::to_string(&("EOSE", &sub)).unwrap())?,
                }
            }
            Some("CLOSE") => {}
            _ => {
                ecrire_texte(s, &serde_json::to_string(&("NOTICE", "unsupported")).unwrap())?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use minelib_net::nostr::Key;

    fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minelib-depot-{nom}-{}", rand::random::<u32>()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn adresse(n: u8) -> String {
        format!("{n:02x}").repeat(32)
    }

    fn objet(k: &Key, d: &str, cree: u64, fin: u64, contenu: &str) -> Event {
        k.sign(
            cree,
            nostr::KIND_APP,
            vec![vec!["d".into(), d.into()], vec!["expiration".into(), fin.to_string()]],
            contenu.into(),
        )
    }

    /// Les réglages : la place en Go (5 par défaut), la façade ; une ligne illisible garde la
    /// valeur de départ ; sans fichier, il est écrit.
    #[test]
    fn the_depot_settings_read_the_room_and_the_facade() {
        assert_eq!(reglages_de("").place, 5 << 30);
        assert_eq!(reglages_de("place = 20").place, 20 << 30);
        assert_eq!(reglages_de("place = 2,5 Go").place, (2.5 * (1u64 << 30) as f64) as u64);
        assert_eq!(reglages_de("place = beaucoup").place, 5 << 30);
        assert_eq!(reglages_de("# facade = 127.0.0.1:1").facade, None);
        assert_eq!(reglages_de("facade = 127.0.0.1:27660").facade, Some("127.0.0.1:27660".parse().unwrap()));
        let d = dossier("reglages");
        assert_eq!(lire_reglages(&d), Reglages::default());
        assert!(std::fs::read_to_string(d.join(REGLAGES)).unwrap().contains("place = 5"));
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Le magasin : une version plus récente remplace l'ancienne (sa place est rendue), une plus
    /// ancienne ne change rien ; il refuse ce qui n'est pas un objet du jeu (genre, adresse, sans
    /// date de fin, fini, trop loin, trop gros, mal signé) ; plein, il refuse ; une demande
    /// d'effacement retire l'objet et empêche de reposer une version d'avant elle, mais pas une
    /// d'après ; tout se relit du disque ; le ménage efface ce qui est fini.
    #[test]
    fn the_depot_keeps_only_game_objects_in_its_room() {
        let d = dossier("magasin");
        seulement_les_objets_du_jeu(&|| Magasin::ouvrir(&d, 1 << 20, MAINTENANT));
        let _ = std::fs::remove_dir_all(&d);
    }

    const MAINTENANT: u64 = 1_800_000_000;

    /// Ce que garde un magasin (`ouvre` : le même, rouvert), et ce qu'il refuse.
    fn seulement_les_objets_du_jeu(ouvre: &dyn Fn() -> Magasin) {
        let now = MAINTENANT;
        let k = Key::derived(b"auteur");
        let autre = Key::derived(b"autre");
        let mut m = ouvre();
        let v1 = objet(&k, &adresse(1), now - 10, now + 3600, "version 1");
        let v2 = objet(&k, &adresse(1), now - 5, now + 3600, "version 2, un peu plus longue");
        assert_eq!(m.poser(&v1, now), Ok(()));
        assert_eq!(m.poser(&v2, now), Ok(()));
        assert_eq!(m.poser(&v1, now), Ok(()), "plus ancienne : acceptée, rien ne change");
        assert_eq!(m.lire(&[adresse(1)], now, 10), vec![v2.clone()]);
        assert_eq!(m.pris(), serde_json::to_string(&v2).unwrap().len() as u64);
        // Un autre auteur à la même adresse : les deux sont gardés.
        let w = objet(&autre, &adresse(1), now - 1, now + 60, "autre");
        assert_eq!(m.poser(&w, now), Ok(()));
        assert_eq!(m.lire(&[adresse(1)], now, 10).len(), 2);
        // Refusés.
        let mut faux = v2.clone();
        faux.content = "changé".into();
        assert_eq!(m.poser(&faux, now), Err("invalid: bad signature".into()));
        let note = k.sign(now, 1, vec![], "bonjour".into());
        assert_eq!(m.poser(&note, now), Err("blocked: kind".into()));
        let pas_adresse = objet(&k, "monde", now, now + 60, "x");
        assert_eq!(m.poser(&pas_adresse, now), Err("blocked: not a Minelib object".into()));
        let sans_fin = k.sign(now, nostr::KIND_APP, vec![vec!["d".into(), adresse(2)]], "x".into());
        assert_eq!(m.poser(&sans_fin, now), Err("blocked: no expiration".into()));
        assert_eq!(m.poser(&objet(&k, &adresse(2), now - 9, now - 1, "x"), now), Err("invalid: expired".into()));
        assert_eq!(
            m.poser(&objet(&k, &adresse(2), now, now + VIE_MAX_S + 1, "x"), now),
            Err("blocked: expiration too far".into())
        );
        assert_eq!(m.poser(&objet(&k, &adresse(2), now + 3600, now + 7200, "x"), now), Err("invalid: created_at in the future".into()));
        assert_eq!(m.poser(&objet(&k, &adresse(2), now, now + 60, &"x".repeat(EVENEMENT_MAX)), now), Err("invalid: too large".into()));
        // Plein.
        let gros = "y".repeat(40_000);
        let mut n = 0;
        loop {
            match m.poser(&objet(&k, &adresse(10 + n), now, now + 60, &gros), now) {
                Ok(()) => n += 1,
                Err(e) => {
                    assert_eq!(e, "blocked: full");
                    break;
                }
            }
        }
        assert!(n >= 20 && m.pris() <= 1 << 20, "{n} : {}", m.pris());
        // Effacement : l'objet part, une version d'avant l'effacement est refusée, une d'après
        // est reprise ; l'effacement se lit à l'adresse.
        let eff = nostr::deletion(&k, now - 2, &[adresse(1)]);
        assert_eq!(m.poser(&eff, now), Ok(()));
        let lus = m.lire(&[adresse(1)], now, 10);
        assert!(lus.contains(&eff) && lus.contains(&w) && !lus.contains(&v2), "{lus:?}");
        assert_eq!(m.poser(&v2, now), Err("blocked: deleted".into()));
        let v3 = objet(&k, &adresse(1), now - 1, now + 3600, "version 3");
        assert_eq!(m.poser(&v3, now), Ok(()));
        // Un effacement d'un objet d'un autre auteur ne vaut rien.
        let mut vole = nostr::deletion(&autre, now, &[adresse(1)]);
        vole.tags[0][1] = format!("{}:{}:{}", nostr::KIND_APP, k.public(), adresse(1));
        let vole = autre.sign(vole.created_at, vole.kind, vole.tags, vole.content);
        assert_eq!(m.poser(&vole, now), Err("blocked: not a Minelib deletion".into()));
        // Tout se relit à l'identique.
        let pris = m.pris();
        let avant: Vec<Event> = m.lire(&[adresse(1)], now, 10);
        drop(m);
        let m2 = ouvre();
        assert_eq!(m2.pris(), pris);
        let mut apres = m2.lire(&[adresse(1)], now, 10);
        let mut avant = avant;
        avant.sort_by(|a, b| a.id.cmp(&b.id));
        apres.sort_by(|a, b| a.id.cmp(&b.id));
        assert_eq!(apres, avant);
        // Le ménage : ce qui finit dans l'heure part une heure plus tard.
        let mut m = m2;
        assert!(m.balayer(now + 3601) > 0);
        assert!(m.lire(&[adresse(1)], now + 3601, 10).iter().all(|e| e.kind == nostr::KIND_DELETE));
        // Et le ménage est fait là où dorment les objets : rouvert, le même.
        let pris = m.pris();
        drop(m);
        assert_eq!(ouvre().pris(), pris);
    }

    /// Au chargement, un fichier à la fois et dans n'importe quel ordre : ce qui reste est ce qui
    /// restait à l'arrivée (la version la plus récente ; du même instant, la plus petite
    /// empreinte, dans les deux ordres), et les fichiers de trop (une version remplacée, un objet
    /// effacé, un fichier illisible ou mal rangé) sont effacés du disque.
    #[test]
    fn the_depot_reopens_the_same_whatever_the_order_of_its_files() {
        let now = 1_800_000_000;
        let k = Key::derived(b"auteur");
        let a = objet(&k, &adresse(3), now - 5, now + 3600, "a");
        let b = objet(&k, &adresse(3), now - 5, now + 3600, "b");
        let (petite, grande) = if a.id < b.id { (a, b) } else { (b, a) };
        let v1 = objet(&k, &adresse(4), now - 10, now + 3600, "v1");
        let v2 = objet(&k, &adresse(4), now - 5, now + 3600, "v2");
        let mut dossiers = Vec::new();
        for (premier, second) in [(&petite, &grande), (&grande, &petite)] {
            let d = dossier("ordre");
            let mut m = Magasin::ouvrir(&d, 1 << 20, now);
            assert_eq!(m.poser(premier, now), Ok(()));
            assert_eq!(m.poser(second, now), Ok(()));
            assert_eq!(m.lire(&[adresse(3)], now, 10), vec![petite.clone()]);
            dossiers.push(d);
        }
        // Au chargement, l'ancienne lue après la nouvelle est de trop (son fichier sera effacé).
        let d = dossier("ordre");
        let mut m = Magasin::ouvrir(&d, 1 << 20, now);
        assert_eq!(m.ranger(&v2, now, false), Ok(()));
        assert!(m.ranger(&v1, now, false).is_err());
        assert_eq!(m.ranger(&v2, now, false), Ok(()));
        dossiers.push(d);
        // Sur le disque, posés à la main : une ancienne version et la nouvelle, un objet et son
        // effacement, un fichier illisible, un mal rangé.
        let d = dossier("relire");
        let m = Magasin::ouvrir(&d, 1 << 20, now);
        let x = objet(&k, &adresse(5), now - 10, now + 3600, "x");
        let eff = nostr::deletion(&k, now - 8, &[adresse(5)]);
        for ev in [&v1, &v2, &x, &eff] {
            m.stock.ecrire(&ev.id, 0, &serde_json::to_string(ev).unwrap()).unwrap();
        }
        let objets = d.join("objets");
        let illisible = Stock::chemin(&objets, &"ab".repeat(32));
        std::fs::create_dir_all(illisible.parent().unwrap()).unwrap();
        std::fs::write(&illisible, "pas du json").unwrap();
        let mal_range = d.join("objets").join("zz").join(format!("{}.json", v2.id));
        std::fs::create_dir_all(mal_range.parent().unwrap()).unwrap();
        std::fs::write(&mal_range, serde_json::to_string(&v2).unwrap()).unwrap();
        let m = Magasin::ouvrir(&d, 1 << 20, now);
        assert_eq!(m.lire(&[adresse(4)], now, 10), vec![v2.clone()]);
        assert_eq!(m.lire(&[adresse(5)], now, 10), vec![eff.clone()]);
        let la = [
            (Stock::chemin(&objets, &v1.id), false),
            (Stock::chemin(&objets, &v2.id), true),
            (Stock::chemin(&objets, &x.id), false),
            (Stock::chemin(&objets, &eff.id), true),
            (illisible, false),
            (mal_range, false),
        ];
        for (f, garde) in la {
            assert_eq!(f.exists(), garde, "{f:?}");
        }
        let taille = |ev: &Event| serde_json::to_string(ev).unwrap().len() as u64;
        assert_eq!(m.pris(), taille(&v2) + taille(&eff));
        dossiers.push(d);
        for d in dossiers {
            let _ = std::fs::remove_dir_all(&d);
        }
    }

    /// Les limites : un nœud au-delà de ce qu'il peut faire d'un coup est refusé ; la façade
    /// (tous ceux qui passent par elle) a seize fois plus ; la limite de toute la machine refuse
    /// aussi, sans rien prendre au nœud.
    #[test]
    fn the_depot_limits_each_node_the_facade_and_the_whole_machine() {
        let mut m: HashMap<String, Seau> = HashMap::new();
        assert!(Seaux::prendre(&mut m, "n1", 10.0, (0.0, 10.0), None));
        assert!(!Seaux::prendre(&mut m, "n1", 1.0, (0.0, 10.0), None));
        assert!(Seaux::prendre(&mut m, FACADE, 160.0, (0.0, 10.0), None));
        assert!(!Seaux::prendre(&mut m, FACADE, 1.0, (0.0, 10.0), None));
        // Toute la machine : 15. n2 en prend 10 ; n3 n'a plus que 5, et ne perd rien au refus.
        assert!(Seaux::prendre(&mut m, "n2", 10.0, (0.0, 10.0), Some((0.0, 15.0))));
        assert!(!Seaux::prendre(&mut m, "n3", 10.0, (0.0, 10.0), Some((0.0, 15.0))));
        assert!(Seaux::prendre(&mut m, "n3", 5.0, (0.0, 10.0), Some((0.0, 15.0))));
        assert!((m["n3"].niveau - 5.0).abs() < 1e-6, "{}", m["n3"].niveau);
        assert!(!Seaux::prendre(&mut m, "n4", 1.0, (0.0, 10.0), Some((0.0, 15.0))));
    }

    /// Un dépôt joint par sa façade (WebSocket sur cette machine), avec le client de dépôt des
    /// relais (`ws`) : ce qui est posé se relit, un objet d'une autre forme est refusé avec sa
    /// raison ; la lecture rend aussi l'effacement.
    #[test]
    fn a_relay_stores_and_reads_back_through_the_depot_facade() {
        let d = dossier("facade");
        let r = Reglages { place: 1 << 20, facade: Some("127.0.0.1:0".parse().unwrap()) };
        let depot = lancer_avec(&d, &r).unwrap();
        let url = format!("ws://{}", depot.facade.unwrap());
        let now = maintenant();
        let k = Key::derived(b"relais");
        let ev = objet(&k, &adresse(7), now, now + 3600, "monde scellé");
        let mut ws = crate::ws::connect(&url, Duration::from_secs(5)).unwrap();
        ws.send(&nostr::frame_event(&ev)).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Ok(ev.id.clone(), true, String::new()));
        let mauvais = objet(&k, "pas-une-adresse", now, now + 60, "x");
        ws.send(&nostr::frame_event(&mauvais)).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(
            nostr::parse(&rep),
            nostr::Message::Ok(mauvais.id.clone(), false, "blocked: not a Minelib object".into())
        );
        ws.send(&nostr::frame_req("s", &nostr::filter_d(&[adresse(7)]))).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Event("s".into(), Box::new(ev.clone())));
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Eose("s".into()));
        assert_eq!(depot.place().2, 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// Sur le vrai réseau : un dépôt lancé à part (`minelib-relay --depot`), joint par iroh
    /// depuis un nœud anonyme (par les serveurs relais d'iroh) avec le client de dépôt des
    /// relais. `MINELIB_ESSAI_DEPOT` : `iroh:<nœud>` (sa ligne de `depots.txt`). Pose un petit
    /// objet et un de 32 Kio (scellés comme ceux du jeu), les relit, les efface ; dit les temps.
    #[test]
    #[ignore = "réseau"]
    fn on_the_real_network_a_relay_reaches_a_depot_through_iroh_servers() {
        let url = std::env::var("MINELIB_ESSAI_DEPOT").expect("MINELIB_ESSAI_DEPOT=iroh:<nœud>");
        let t0 = Instant::now();
        let mut ws = crate::ws::connect(&url, Duration::from_secs(30)).unwrap();
        eprintln!("DEPOT connexion : {:?}", t0.elapsed());
        let k = Key::derived(&rand::random::<[u8; 32]>());
        let now = maintenant();
        let petit = objet(&k, &adresse(0x51), now, now + 600, "petit objet d'essai");
        let gros = objet(
            &k,
            &adresse(0x52),
            now,
            now + 600,
            &base64::engine::general_purpose::STANDARD.encode(vec![7u8; 32 * 1024]),
        );
        for ev in [&petit, &gros] {
            let t = Instant::now();
            ws.send(&nostr::frame_event(ev)).unwrap();
            let rep = ws.recv(Instant::now() + Duration::from_secs(20)).unwrap().unwrap();
            eprintln!("DEPOT pose de {} octets : {:?} ({rep})", ev.content.len(), t.elapsed());
            assert_eq!(nostr::parse(&rep), nostr::Message::Ok(ev.id.clone(), true, String::new()));
        }
        let t = Instant::now();
        ws.send(&nostr::frame_req("e", &nostr::filter_d(&[adresse(0x51), adresse(0x52)]))).unwrap();
        let mut lus = Vec::new();
        loop {
            let rep = ws.recv(Instant::now() + Duration::from_secs(20)).unwrap().unwrap();
            match nostr::parse(&rep) {
                nostr::Message::Event(_, ev) => lus.push(*ev),
                nostr::Message::Eose(_) => break,
                autre => panic!("{autre:?}"),
            }
        }
        eprintln!("DEPOT lecture des deux : {:?}", t.elapsed());
        assert!(lus.contains(&petit) && lus.contains(&gros));
        let eff = nostr::deletion(&k, now, &[adresse(0x51), adresse(0x52)]);
        ws.send(&nostr::frame_event(&eff)).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(20)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Ok(eff.id.clone(), true, String::new()));
        eprintln!("DEPOT effacé ; en tout {:?}", t0.elapsed());
    }

    /// Un dépôt joint par iroh (`iroh:<nœud>`), depuis un nœud anonyme, par le client de dépôt
    /// des relais : posé, relu ; le dépôt ne reçoit que le nœud qui se connecte (32 octets), pas
    /// son adresse.
    #[test]
    fn a_relay_reaches_a_depot_through_iroh() {
        let d = dossier("iroh");
        let r = Reglages { place: 1 << 20, facade: None };
        let depot = lancer_avec(&d, &r).unwrap();
        let net = minelib_p2p::LocalNet::new();
        let noeud = minelib_p2p::Node::start_local(&net).unwrap();
        noeud.serve_depot(depot.iroh);
        let client = minelib_p2p::Node::start_local(&net).unwrap();
        let client_id = client.id();
        minelib_p2p::set_depot_client(client);
        let url = format!("iroh:{}", minelib_net::crypto::hex(&noeud.id()));
        let now = maintenant();
        let k = Key::derived(b"relais iroh");
        let ev = objet(&k, &adresse(9), now, now + 3600, "monde scellé, par iroh");
        let mut ws = crate::ws::connect(&url, Duration::from_secs(10)).unwrap();
        ws.send(&nostr::frame_event(&ev)).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Ok(ev.id.clone(), true, String::new()));
        // Une deuxième connexion passe par le même tunnel.
        let mut ws = crate::ws::connect(&url, Duration::from_secs(10)).unwrap();
        ws.send(&nostr::frame_req("t", &nostr::filter_d(&[adresse(9)]))).unwrap();
        let rep = ws.recv(Instant::now() + Duration::from_secs(5)).unwrap().unwrap();
        assert_eq!(nostr::parse(&rep), nostr::Message::Event("t".into(), Box::new(ev.clone())));
        // Ce que le dépôt a compté : le nœud qui se connecte, rien d'autre.
        let sx = depot.etat.seaux.lock().unwrap();
        assert!(sx.poses.contains_key(&minelib_net::crypto::hex(&client_id)), "{:?}", sx.poses.keys().collect::<Vec<_>>());
        drop(sx);
        let _ = std::fs::remove_dir_all(&d);
    }

    /// (v523) La base d'essai (MySQL ou MariaDB, vidée par chaque essai) :
    /// `MINELIB_DEPOT_BASE_ESSAI` ; ces essais attendent leur tour.
    #[cfg(feature = "depot-mysql")]
    fn base_essai() -> (String, std::sync::MutexGuard<'static, ()>) {
        static UNE_A_LA_FOIS: Mutex<()> = Mutex::new(());
        let tour = UNE_A_LA_FOIS.lock().unwrap_or_else(|e| e.into_inner());
        let adresse = std::env::var("MINELIB_DEPOT_BASE_ESSAI").expect("MINELIB_DEPOT_BASE_ESSAI : la base d'essai");
        crate::depot_base::Base::ouvrir(&adresse).unwrap().vider().unwrap();
        (adresse, tour)
    }

    /// (v523) Le même magasin dans une base MySQL : il garde et refuse la même chose, relit la
    /// même chose, et rien n'est écrit dans son dossier.
    #[cfg(feature = "depot-mysql")]
    #[test]
    #[ignore = "il faut une base MySQL d'essai : MINELIB_DEPOT_BASE_ESSAI"]
    fn the_depot_keeps_only_game_objects_in_a_mysql_base() {
        let (base_url, _tour) = base_essai();
        let d = dossier("base");
        seulement_les_objets_du_jeu(&|| Magasin::ouvrir_base(&d, &base_url, 1 << 20, MAINTENANT).unwrap());
        assert!(fichiers_de(&d.join("objets")).is_empty());
        let base = crate::depot_base::Base::ouvrir(&base_url).unwrap();
        let m = Magasin::ouvrir_base(&d, &base_url, 1 << 20, MAINTENANT).unwrap();
        assert_eq!(base.nombre().unwrap() as usize, m.nombre() + m.effacements.len());
        base.vider().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }

    /// (v523) Un dépôt qui gardait ses objets dans des fichiers, passé à une base : tout y est
    /// repris (ce qui était gardé, rien d'autre), les fichiers sont effacés et leur dossier
    /// retiré ; rouvert, le même. Une ancienne version et un fichier illisible n'y entrent pas.
    #[cfg(feature = "depot-mysql")]
    #[test]
    #[ignore = "il faut une base MySQL d'essai : MINELIB_DEPOT_BASE_ESSAI"]
    fn a_depot_that_kept_files_moves_them_into_its_base() {
        let (base_url, _tour) = base_essai();
        let now = MAINTENANT;
        let (k, autre) = (Key::derived(b"auteur"), Key::derived(b"autre"));
        let d = dossier("vers-la-base");
        let mut f = Magasin::ouvrir(&d, 1 << 20, now);
        let v1 = objet(&k, &adresse(1), now - 10, now + 3600, "v1");
        let v2 = objet(&k, &adresse(1), now - 5, now + 3600, "v2");
        let w = objet(&autre, &adresse(1), now - 4, now + 3600, "w");
        let x = objet(&k, &adresse(2), now - 9, now + 3600, "x");
        let eff = nostr::deletion(&k, now - 8, &[adresse(2)]);
        for ev in [&v1, &v2, &w, &x, &eff] {
            assert_eq!(f.poser(ev, now), Ok(()));
        }
        let objets = d.join("objets");
        // Une ancienne version restée sur le disque, et un fichier illisible.
        f.stock.ecrire(&v1.id, 0, &serde_json::to_string(&v1).unwrap()).unwrap();
        let illisible = Stock::chemin(&objets, &"cd".repeat(32));
        std::fs::create_dir_all(illisible.parent().unwrap()).unwrap();
        std::fs::write(&illisible, "pas du json").unwrap();
        let trie = |mut v: Vec<Event>| {
            v.sort_by(|a, b| a.id.cmp(&b.id));
            v
        };
        let lus = |m: &Magasin| trie(m.lire(&[adresse(1), adresse(2)], now, 100));
        let (pris, avant) = (f.pris(), lus(&f));
        assert_eq!(avant, trie(vec![v2.clone(), w.clone(), eff.clone()]));
        drop(f);
        let m = Magasin::ouvrir_base(&d, &base_url, 1 << 20, now).unwrap();
        assert_eq!((m.pris(), lus(&m)), (pris, avant.clone()));
        assert!(!objets.exists(), "le dossier des fichiers est retiré");
        let base = crate::depot_base::Base::ouvrir(&base_url).unwrap();
        assert_eq!(base.nombre().unwrap(), 3, "v2, w et l'effacement");
        drop(m);
        let m = Magasin::ouvrir_base(&d, &base_url, 1 << 20, now).unwrap();
        assert_eq!((m.pris(), lus(&m)), (pris, avant));
        base.vider().unwrap();
        let _ = std::fs::remove_dir_all(&d);
    }
}
