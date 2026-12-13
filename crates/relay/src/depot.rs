//! (Dépôt) Le relais garde les objets scellés des joueurs, et va les poser pour eux chez des
//! gardiens du dehors (des relais Nostr publics), choisis par la preuve (`minelib_net::depot`).
//!
//! Ce que voit le relais : une adresse, un bloc scellé de taille ronde, une date de fin. Pour
//! les objets qu'un compte range à ses adresses publiques (son skin, sa fiche), le relais sait
//! les ouvrir (la clé de lecture se tire de la clé publique du compte) et vérifie qu'ils sont
//! bien signés par ce compte avant de les garder. Les autres (une sauvegarde de compte) lui
//! restent fermés.
//!
//! Le jeu d'un joueur ne parle qu'à son relais (`Request::DepotPut`, `Request::DepotGet`).
//! C'est le fil « relais : dépôt » qui va dehors, jamais verrou tenu : il pose chaque objet
//! chez quelques gardiens indépendants, le relit aussitôt, revient le voir aux échéances
//! (`depot::ECHEANCES`), le redépose tous les sept jours, et va chercher dehors ce qu'on lui
//! demande et qu'il n'a pas. Chaque étape est un essai compté dans la jauge du gardien.
//!
//! La place : `PAR_COMPTE` objets et `OCTETS_PAR_COMPTE` par compte, `PLACE` en tout. Un objet
//! redéposé remplace l'ancien (l'ancien skin ne reste pas). Un objet périmé est effacé au
//! passage suivant (`sweep`).
//!
//! (Secours) Un déposant peut aussi faire effacer son objet dehors (`Store::efface`) : sa
//! demande d'effacement, signée par la même clé que l'objet, part chez les gardiens. Un
//! gardien sur dix environ ne la suit pas : la demande est gardée avec l'objet chez eux, et
//! un relais qui va chercher l'objet la trouve avec lui (`nostr::filter_d`) et ne le reprend
//! pas. Un relais qui a vu passer l'effacement le retient (`effaces.bin`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use minelib_net::depot::{self, Point, Tenue};
use minelib_net::{crypto, nostr};
use serde::{Deserialize, Serialize};

use crate::ws;

/// Objets qu'un compte peut ranger sur ce relais, et leur poids en tout.
pub const PAR_COMPTE: usize = 8;
pub const OCTETS_PAR_COMPTE: usize = 128 * 1024;
/// Place du dépôt sur ce relais.
pub const PLACE: u64 = 64 << 20;
/// Versions gardées pour une même adresse (une par déposant) : un inconnu qui pose du bruit
/// à l'adresse d'un autre ne cache pas le vrai objet.
pub const PAR_ADRESSE: usize = 4;
/// Le « compte » des objets que le relais range lui-même (`Store::pose_relais`) : aucun
/// pseudo ne peut s'écrire ainsi.
const DU_RELAIS: &str = "\u{0}relais";
/// (v511) Le « compte » des objets que le relais range pour tous les relais
/// (`Store::pose_pour_tous` : la liste de ses mondes publics, les copies des cartes
/// certifiées) : posés chez `stockes::COPIES_LISTES` gardiens au lieu de `depot::copies`,
/// revus et recopiés comme les objets des comptes. « Fais la même règle que pour les joueurs »
/// (Viendax, 12 décembre 2026).
const DU_RELAIS_POUR_TOUS: &str = "\u{0}relais-tous";
/// Une adresse qu'on n'a pas n'est cherchée dehors qu'une fois par dix minutes.
const RECHERCHE_S: u64 = 600;
/// Dépôts par heure chez un même gardien, au plus : on reste un invité discret.
const DEBIT_PAR_HEURE: u32 = 240;
/// Suivis en cours au plus (au-delà, les nouveaux dépôts ne sont plus suivis : la jauge est
/// un sondage, pas un inventaire).
const SUIVIS_MAX: usize = 4000;
/// Attente d'un gardien, par étape.
const ATTENTE: Duration = Duration::from_secs(6);
/// Effacements retenus au plus (les plus anciens partent), et combien de temps : plus que la
/// vie d'un objet.
const EFFACES_MAX: usize = 8192;
const EFFACES_S: u64 = depot::VIE_MAX_S + 30 * 86_400;

/// Un objet effacé par son déposant : rien de lui, jusqu'à cette version, n'est repris.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Efface {
    adresse: [u8; 32],
    auteur: String,
    /// Heure de la demande : les versions de l'objet jusque-là sont effacées.
    jusqua: u64,
}

#[derive(Serialize, Deserialize, Clone)]
struct Garde {
    /// Pseudo (en minuscules) de celui qui l'a rangé ici ; vide : venu du dehors.
    compte: String,
    /// Marque du contenu, donnée par le déposant (illisible pour nous) : même marque, même
    /// contenu, rien à refaire.
    marque: [u8; 8],
    /// Dernier dépôt dehors réussi (secondes) ; 0 : pas encore.
    pose: u64,
    evenement: String,
}

struct Meta {
    compte: String,
    marque: [u8; 8],
    pose: u64,
    serie: u64,
    expire: u64,
    id: String,
    auteur: String,
    taille: usize,
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
struct Suivi {
    adresse: [u8; 32],
    id: String,
    url: String,
    pose: u64,
    echeance: u8,
}

#[derive(Serialize, Deserialize, Default)]
struct Carnet {
    jauges: Vec<(String, Tenue)>,
    suivis: Vec<Suivi>,
}

/// Ce que le fil du dépôt doit faire dehors.
#[derive(Debug, Clone, PartialEq)]
pub enum Tache {
    Poser { adresse: [u8; 32], id: String, evenement: String, urls: Vec<String> },
    Revoir { adresse: [u8; 32], id: String, url: String, echeance: u8 },
    Chercher { adresse: [u8; 32], urls: Vec<String> },
    /// Porter une demande d'effacement (signée par le déposant) chez ces gardiens.
    Effacer { evenement: String, urls: Vec<String> },
    /// (v493) La veille : redemander à ce gardien ce qu'on lui a confié (adresse, identifiant),
    /// sur une seule connexion.
    Veiller {
        url: String,
        objets: Vec<([u8; 32], String)>,
    },
}

/// Ce qu'il en rapporte.
#[derive(Debug, Clone, PartialEq)]
pub enum Rendu {
    Pose { adresse: [u8; 32], id: String, url: String, reussi: bool },
    /// `la` : `Some(vrai)` encore servi, `Some(faux)` perdu, `None` gardien injoignable
    /// (compté comme perdu).
    Revu { adresse: [u8; 32], id: String, url: String, echeance: u8, la: Option<bool> },
    Trouve { adresse: [u8; 32], evenements: Vec<String> },
    /// (v493) Ce que la veille a vu chez ce gardien : pour chaque objet, s'il le rend encore ;
    /// `joint` : il a répondu (sinon on ne sait pas).
    Veille {
        url: String,
        objets: Vec<([u8; 32], String, bool)>,
        joint: bool,
    },
}

/// (v493) Une veille ratée (gardien injoignable) est refaite au bout de ce temps ; au bout de
/// `MUET_MAX` de suite, ce qu'on lui avait confié est recopié ailleurs.
const VEILLE_REESSAI_S: u64 = 3_600;
const MUET_MAX: u32 = 3;
/// (v493) Un gardien qui vient de perdre un objet ne le reprend pas avant ce temps.
const PERDU_S: u64 = 86_400;
/// (v493) Objets redemandés à un gardien par veille, au plus.
const VEILLE_LOT: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub enum Pose {
    Garde,
    /// Même contenu qu'avant, posé il y a moins de sept jours : rien n'a été refait.
    Inchange,
}

pub struct Store {
    dir: PathBuf,
    objets: HashMap<[u8; 32], Vec<Meta>>,
    octets: u64,
    a_poser: VecDeque<[u8; 32]>,
    a_chercher: VecDeque<[u8; 32]>,
    cherches: HashMap<[u8; 32], u64>,
    jauges: HashMap<String, Tenue>,
    suivis: Vec<Suivi>,
    debit: HashMap<String, (u64, u32)>,
    /// Gardiens du dehors connus de ce relais.
    points: Vec<Point>,
    /// Le relais va dehors (réglé par celui qui le lance ; jamais dans les essais sans faux
    /// gardien).
    dehors: bool,
    sale: bool,
    /// (Secours) Objets effacés par leur déposant (`effaces.bin`).
    effaces: Vec<Efface>,
    /// Demandes d'effacement à porter dehors, et chez qui.
    a_effacer: VecDeque<(String, Vec<String>)>,
    /// (v493) La veille : quand chaque copie (adresse, gardien) a été vue pour la dernière
    /// fois (en mémoire : au lancement, tout est revu) ; gardiens restés muets (combien de
    /// veilles de suite) ; copies perdues (adresse, gardien → quand).
    veilles: HashMap<([u8; 32], String), u64>,
    muets: HashMap<String, u32>,
    perdus: HashMap<([u8; 32], String), u64>,
    /// (v522) Adresses d'avis de double authentification (`depot::DOUBLE`) : posés chez les
    /// gardiens que tous choisissent de la même façon (`depot::double_gardiens_parmi`), où chaque
    /// relais les relit (`fixes.bin`).
    fixes: HashSet<[u8; 32]>,
}

fn fichier(dir: &Path, adresse: &[u8; 32], auteur: &str) -> PathBuf {
    let court: String = auteur.chars().filter(char::is_ascii_hexdigit).take(16).collect();
    dir.join(format!("{}-{court}.obj", crypto::hex(adresse)))
}

impl Store {
    /// Ouvre le dépôt de ce relais (les objets illisibles ou d'une autre forme sont ignorés).
    pub fn open(dir: PathBuf) -> Store {
        let _ = std::fs::create_dir_all(&dir);
        let mut s = Store {
            dir,
            objets: HashMap::new(),
            octets: 0,
            a_poser: VecDeque::new(),
            a_chercher: VecDeque::new(),
            cherches: HashMap::new(),
            jauges: HashMap::new(),
            suivis: Vec::new(),
            debit: HashMap::new(),
            // (v508) Les relais Nostr publics, et les dépôts connus d'avance (`depots.txt`).
            points: depot::points_tous(),
            dehors: false,
            sale: false,
            effaces: Vec::new(),
            a_effacer: VecDeque::new(),
            veilles: HashMap::new(),
            muets: HashMap::new(),
            perdus: HashMap::new(),
            fixes: HashSet::new(),
        };
        for f in std::fs::read_dir(&s.dir).into_iter().flatten().flatten() {
            if f.path().extension().is_some_and(|e| e == "obj") {
                if let Some(g) = std::fs::read(f.path()).ok().and_then(|b| postcard::from_bytes::<Garde>(&b).ok()) {
                    s.range(g);
                }
            }
        }
        if let Some(c) = std::fs::read(s.dir.join("jauges.bin")).ok().and_then(|b| postcard::from_bytes::<Carnet>(&b).ok()) {
            s.jauges = c.jauges.into_iter().collect();
            s.suivis = c.suivis;
        }
        if let Some(e) = std::fs::read(s.dir.join("effaces.bin")).ok().and_then(|b| postcard::from_bytes::<Vec<Efface>>(&b).ok()) {
            s.effaces = e;
        }
        if let Some(f) = std::fs::read(s.dir.join("fixes.bin")).ok().and_then(|b| postcard::from_bytes::<Vec<[u8; 32]>>(&b).ok()) {
            s.fixes = f.into_iter().filter(|a| s.objets.contains_key(a)).collect();
        }
        s
    }

    /// (v522) Retient les adresses des avis de double authentification gardés ici.
    fn sauve_fixes(&self) {
        let v: Vec<[u8; 32]> = self.fixes.iter().copied().collect();
        if let Ok(b) = postcard::to_allocvec(&v) {
            let _ = crate::accounts::write_atomic(&self.dir.join("fixes.bin"), &b);
        }
    }

    fn sauve_effaces(&self) {
        if let Ok(b) = postcard::to_allocvec(&self.effaces) {
            let _ = crate::accounts::write_atomic(&self.dir.join("effaces.bin"), &b);
        }
    }

    /// Cet objet (adresse, auteur, version) a-t-il été effacé par son déposant ?
    fn efface_deja(&self, adresse: &[u8; 32], auteur: &str, serie: u64) -> bool {
        self.effaces.iter().any(|e| e.adresse == *adresse && e.auteur == auteur && serie <= e.jusqua)
    }

    /// Retient un effacement, et efface d'ici les versions qu'il vise.
    fn retient(&mut self, adresse: [u8; 32], auteur: String, jusqua: u64, now: u64) {
        if self.efface_deja(&adresse, &auteur, jusqua) {
            return;
        }
        self.effaces.retain(|e| now.saturating_sub(e.jusqua) < EFFACES_S && !(e.adresse == adresse && e.auteur == auteur));
        if self.effaces.len() >= EFFACES_MAX {
            self.effaces.remove(0);
        }
        self.effaces.push(Efface { adresse, auteur: auteur.clone(), jusqua });
        self.sauve_effaces();
        let vises: Vec<(String, String)> = self
            .objets
            .get(&adresse)
            .into_iter()
            .flatten()
            .filter(|m| m.auteur == auteur && m.serie <= jusqua)
            .map(|m| (m.id.clone(), m.auteur.clone()))
            .collect();
        for (id, a) in vises {
            if let Some(v) = self.objets.get_mut(&adresse) {
                if let Some(i) = v.iter().position(|m| m.id == id) {
                    let m = v.remove(i);
                    self.octets -= m.taille as u64;
                    let _ = std::fs::remove_file(fichier(&self.dir, &adresse, &a));
                }
                if v.is_empty() {
                    self.objets.remove(&adresse);
                }
            }
            self.suivis.retain(|s| s.id != id);
        }
    }

    /// (Propriétaire) La version (`serie`) gardée ici de l'objet de cet auteur (clé Nostr, en
    /// hexadécimal) à cette adresse.
    pub fn serie_de(&self, adresse: &[u8; 32], auteur: &str) -> Option<u64> {
        self.objets.get(adresse)?.iter().find(|m| m.auteur == auteur).map(|m| m.serie)
    }

    /// Le relais va (ou non) poser et chercher chez les gardiens du dehors.
    pub fn set_dehors(&mut self, oui: bool) {
        self.dehors = oui;
    }

    /// (Essais, réglages) Remplace la liste des gardiens.
    pub fn set_points(&mut self, points: Vec<Point>) {
        self.points = points;
    }

    /// (v522) Les gardiens du dehors connus de ce relais.
    pub fn points(&self) -> &[Point] {
        &self.points
    }

    /// (v432) Le relais va-t-il chez les gardiens du dehors ?
    pub fn va_dehors(&self) -> bool {
        self.dehors
    }

    /// (v432) `n` objets posés chez ces gardiens cette heure-ci (des baux : posés même au-delà
    /// du débit, ils sont petits), comptés dans leur débit.
    pub fn compte_debit(&mut self, urls: &[String], n: u32, now: u64) {
        let heure = now / 3600;
        for u in urls {
            let d = self.debit.entry(u.clone()).or_insert((heure, 0));
            if d.0 != heure {
                *d = (heure, 0);
            }
            d.1 = d.1.saturating_add(n);
        }
    }

    /// (v432) Parmi `urls` (dans l'ordre), les `k` premiers gardiens qui peuvent encore
    /// prendre `n` objets cette heure-ci (`DEBIT_PAR_HEURE`, comme pour le reste du dépôt) :
    /// ils leur sont comptés.
    pub fn debit_pour(&mut self, urls: &[String], n: u32, k: usize, now: u64) -> Vec<String> {
        self.debit_pour_au_plus(urls, n, k, now, DEBIT_PAR_HEURE)
    }

    fn debit_pour_au_plus(&mut self, urls: &[String], n: u32, k: usize, now: u64, plafond: u32) -> Vec<String> {
        let heure = now / 3600;
        let mut pris = Vec::new();
        for u in urls {
            if pris.len() >= k {
                break;
            }
            let d = self.debit.entry(u.clone()).or_insert((heure, 0));
            if d.0 != heure {
                *d = (heure, 0);
            }
            if d.1 + n <= plafond {
                d.1 += n;
                pris.push(u.clone());
            }
        }
        pris
    }

    /// (v493) Ce gardien peut-il encore prendre `n` objets cette heure-ci, sous `plafond` ? Si
    /// oui, ils sont comptés dans son débit (`moitie` : la moitié du débit de l'heure au plus,
    /// comme `debit_pour_moitie` ; `force` : comptés même au-delà, comme à la fermeture du jeu).
    pub fn debit_un(&mut self, url: &str, n: u32, now: u64, moitie: bool, force: bool) -> bool {
        let heure = now / 3600;
        let plafond = if moitie {
            DEBIT_PAR_HEURE / 2
        } else {
            DEBIT_PAR_HEURE
        };
        let d = self.debit.entry(url.to_string()).or_insert((heure, 0));
        if d.0 != heure {
            *d = (heure, 0);
        }
        if force || d.1 + n <= plafond {
            d.1 += n;
            true
        } else {
            false
        }
    }

    /// (v493) L'hébergeur et le pays d'un gardien : deux gardiens du même hébergeur tombent
    /// ensemble. Vides : inconnus.
    pub fn lieu_de(&self, url: &str) -> (String, String) {
        self.points
            .iter()
            .find(|p| p.url == url)
            .map_or((String::new(), String::new()), |p| {
                (p.groupe.to_string(), p.pays.to_string())
            })
    }

    /// (v432) Tous les gardiens (adresses), les mieux prouvés d'abord : pour lire (une demande
    /// à chacun), sans dépendre de ceux qu'un autre relais a choisis pour poser.
    pub fn tous(&self) -> Vec<String> {
        let mut v = self.meilleurs(self.points.len());
        // (v508) Pour lire : aussi les dépôts que `choisir` ne prend pas ensemble.
        for p in &self.points {
            if !v.iter().any(|u| u == p.url) {
                v.push(p.url.to_string());
            }
        }
        v
    }

    /// (v432) Les `n` gardiens les mieux prouvés (adresses), pour lire ou poser soi-même ce qui
    /// ne peut pas attendre le fil du dépôt (les copies des mondes et leurs baux).
    pub fn meilleurs(&self, n: usize) -> Vec<String> {
        let mut tries: Vec<&Point> = self.points.iter().collect();
        tries.sort_by(|a, b| depot::par_preuve(&self.jauge(a.url), &self.jauge(b.url)));
        depot::choisir(&tries, n).iter().map(|p| p.url.to_string()).collect()
    }

    /// Range en mémoire un objet lu ou reçu (sans écrire). Rend son adresse.
    fn range(&mut self, g: Garde) -> Option<[u8; 32]> {
        let ev: nostr::Event = serde_json::from_str(&g.evenement).ok()?;
        let c = depot::colis(&ev)?;
        let m = Meta {
            compte: g.compte,
            marque: g.marque,
            pose: g.pose,
            serie: c.serie,
            expire: c.expire,
            id: ev.id,
            auteur: ev.pubkey,
            taille: g.evenement.len(),
        };
        let v = self.objets.entry(c.adresse).or_default();
        if let Some(i) = v.iter().position(|x| x.auteur == m.auteur) {
            self.octets -= v[i].taille as u64;
            v.remove(i);
        }
        self.octets += m.taille as u64;
        v.push(m);
        v.sort_by(|a, b| b.serie.cmp(&a.serie));
        Some(c.adresse)
    }

    fn ecrit(&self, adresse: &[u8; 32], m: &Meta, evenement: &str) -> bool {
        let g = Garde { compte: m.compte.clone(), marque: m.marque, pose: m.pose, evenement: evenement.to_string() };
        postcard::to_allocvec(&g)
            .ok()
            .is_some_and(|b| crate::accounts::write_atomic(&fichier(&self.dir, adresse, &m.auteur), &b).is_ok())
    }

    fn lit(&self, adresse: &[u8; 32], auteur: &str) -> Option<Garde> {
        postcard::from_bytes(&std::fs::read(fichier(&self.dir, adresse, auteur)).ok()?).ok()
    }

    fn du_compte(&self, compte: &str) -> (usize, usize) {
        let mut n = (0, 0);
        for m in self.objets.values().flatten().filter(|m| m.compte == compte) {
            n = (n.0 + 1, n.1 + m.taille);
        }
        n
    }

    /// Un compte range un objet. À ses adresses publiques (son skin, sa fiche, les droits
    /// qu'il donne), dont la clé de lecture se tire de sa clé publique `cle_compte`, ce qu'il
    /// pose doit s'ouvrir et être signé par lui.
    pub fn put(
        &mut self,
        compte: &str,
        cle_compte: &[u8; 32],
        evenement: &str,
        marque: [u8; 8],
        now: u64,
    ) -> Result<Pose, &'static str> {
        let compte = compte.to_lowercase();
        let ev: nostr::Event = serde_json::from_str(evenement).map_err(|_| "Dépôt refusé : objet illisible.")?;
        let c = depot::colis(&ev).ok_or("Dépôt refusé : ce n'est pas un objet scellé du jeu.")?;
        if c.expire <= now || c.expire > now + depot::VIE_MAX_S + 86_400 || c.serie > now + 600 {
            return Err("Dépôt refusé : dates hors des bornes.");
        }
        // (Propriétaire) Ses adresses ne prennent que ses actes (`Request::Owner`).
        if minelib_net::proto::owner_keys().iter().any(|k| c.adresse == depot::adresse(depot::DROITS, k)) {
            return Err("Dépôt refusé : cette place est au propriétaire du jeu.");
        }
        if self.efface_deja(&c.adresse, &ev.pubkey, c.serie) {
            return Err("Dépôt refusé : cet objet a été effacé par son déposant.");
        }
        // (v442) Et la liste des cartes qu'il certifie (`CERTIFS`).
        for genre in [depot::SKIN, depot::FICHE, depot::DROITS, depot::CERTIFS, depot::DOUBLE] {
            if c.adresse == depot::adresse(genre, cle_compte) {
                let f = depot::ouvrir(&depot::cle(genre, cle_compte), &c.scelle)
                    .map_err(|_| "Dépôt refusé : cet objet ne s'ouvre pas avec la clé de ce compte.")?;
                if f.auteur != *cle_compte || f.genre != genre || f.expire != c.expire || f.serie != c.serie {
                    return Err("Dépôt refusé : cet objet n'est pas signé par ce compte.");
                }
            }
        }
        let ancien = self.objets.get(&c.adresse).and_then(|v| v.iter().find(|m| m.auteur == ev.pubkey));
        if let Some(a) = ancien {
            // (v522) Une copie trouvée dehors (d'aucun compte d'ici) se remplace par son auteur :
            // l'événement est signé par la même clé (`colis` l'a vérifié).
            if !a.compte.is_empty() && a.compte != compte {
                return Err("Dépôt refusé : cette place est à un autre.");
            }
            if c.serie <= a.serie {
                return Err("Dépôt refusé : une version plus récente est déjà gardée.");
            }
            if a.marque == marque && a.pose != 0 && now.saturating_sub(a.pose) < depot::REFAIRE_S {
                return Ok(Pose::Inchange);
            }
        }
        // (v522) Une copie trouvée dehors n'est pas dans la part du compte : elle y entre.
        let a_lui = ancien.filter(|a| a.compte == compte);
        if a_lui.is_none() {
            let (n, _) = self.du_compte(&compte);
            if n >= PAR_COMPTE {
                return Err("Dépôt refusé : ce compte a déjà rangé tout ce qu'il peut ici.");
            }
        }
        let avant = a_lui.map_or(0, |a| a.taille);
        if self.du_compte(&compte).1.saturating_sub(avant) + evenement.len() > OCTETS_PAR_COMPTE {
            return Err("Dépôt refusé : ce compte a déjà rangé tout ce qu'il peut ici.");
        }
        if self.octets + evenement.len() as u64 > PLACE {
            self.sweep(now);
            if self.octets + evenement.len() as u64 > PLACE {
                return Err("Dépôt refusé : le dépôt de ce relais est plein.");
            }
        }
        let g = Garde { compte, marque, pose: 0, evenement: evenement.to_string() };
        let adresse = self.range(g).ok_or("Dépôt refusé : objet illisible.")?;
        let m = self.objets[&adresse].iter().find(|m| m.auteur == ev.pubkey).expect("rangé");
        if !self.ecrit(&adresse, m, evenement) {
            return Err("Dépôt refusé : le relais n'a pas pu l'écrire.");
        }
        // (v522) L'avis de double authentification du compte : chez les gardiens de tous.
        if adresse == depot::adresse(depot::DOUBLE, cle_compte) && self.fixes.insert(adresse) {
            self.sauve_fixes();
        }
        if !self.a_poser.contains(&adresse) {
            self.a_poser.push_back(adresse);
        }
        Ok(Pose::Garde)
    }

    /// Les objets gardés à cette adresse, du plus récent au plus ancien (un par déposant). S'il
    /// n'y en a pas et que le relais va dehors, la recherche est lancée : redemander plus tard.
    pub fn get(&mut self, adresse: &[u8; 32], now: u64) -> Vec<String> {
        let trouves: Vec<String> = self
            .objets
            .get(adresse)
            .into_iter()
            .flatten()
            .filter(|m| m.expire > now)
            .filter_map(|m| self.lit(adresse, &m.auteur).map(|g| g.evenement))
            .collect();
        if trouves.is_empty() && self.dehors && self.cherches.get(adresse).is_none_or(|t| now >= t + RECHERCHE_S) {
            if self.cherches.len() > 10_000 {
                self.cherches.clear();
            }
            self.cherches.insert(*adresse, now);
            if self.a_chercher.len() < 256 {
                self.a_chercher.push_back(*adresse);
            }
        }
        trouves
    }

    /// Le premier objet de cette adresse publique d'un compte qui s'ouvre, signé par lui, pas
    /// périmé : son contenu.
    pub fn lire(&mut self, genre: u8, cle_compte: &[u8; 32], now: u64) -> Option<Vec<u8>> {
        let adresse = depot::adresse(genre, cle_compte);
        let cle = depot::cle(genre, cle_compte);
        self.get(&adresse, now).iter().find_map(|e| {
            let ev: nostr::Event = serde_json::from_str(e).ok()?;
            let f = depot::ouvrir(&cle, &depot::colis(&ev)?.scelle).ok()?;
            (f.auteur == *cle_compte && f.genre == genre && f.expire > now).then_some(f.corps)
        })
    }

    /// (v442) L'objet de ce genre que `auteur` a signé et rangé à son adresse publique, tel que
    /// ce relais le garde (sans le chercher dehors) : sa série et son contenu, le plus récent.
    pub fn lire_ici(&self, genre: u8, auteur: &[u8; 32], now: u64) -> Option<(u64, Vec<u8>)> {
        let adresse = depot::adresse(genre, auteur);
        let cle = depot::cle(genre, auteur);
        self.objets
            .get(&adresse)
            .into_iter()
            .flatten()
            .filter(|m| m.expire > now)
            .filter_map(|m| {
                let g = self.lit(&adresse, &m.auteur)?;
                let ev: nostr::Event = serde_json::from_str(&g.evenement).ok()?;
                let f = depot::ouvrir(&cle, &depot::colis(&ev)?.scelle).ok()?;
                (f.auteur == *auteur && f.genre == genre && f.expire > now).then_some((f.serie, f.corps))
            })
            .max_by_key(|(serie, _)| *serie)
    }

    /// Le relais range un objet à lui (le temps de jeu qu'il a compté à un compte), signé par
    /// sa propre clé : hors des parts des comptes, dans la place du dépôt. Posé dehors comme
    /// les autres.
    pub fn pose_relais(&mut self, evenement: &str, now: u64) -> bool {
        self.pose_du_relais(DU_RELAIS, evenement, now)
    }

    /// (v511) Le relais range un objet pour tous les relais (la liste de ses mondes publics, la
    /// copie d'une carte certifiée), signé par sa propre clé : posé chez
    /// `stockes::COPIES_LISTES` gardiens (cinq : tous les relais les lisent, ils doivent rester
    /// disponibles), revu et recopié dès qu'un gardien le perd, comme les objets des comptes ;
    /// la version suivante (même adresse, même auteur) le remplace. Hors des parts des comptes.
    pub fn pose_pour_tous(&mut self, evenement: &str, now: u64) -> bool {
        self.pose_du_relais(DU_RELAIS_POUR_TOUS, evenement, now)
    }

    /// (v511) Combien de copies pour l'objet `id` rangé à cette adresse.
    fn copies_de(&self, adresse: &[u8; 32], id: &str, prouves: &[f32]) -> usize {
        if self.fixes.contains(adresse) {
            return depot::DOUBLE_COPIES;
        }
        let pour_tous = self
            .objets
            .get(adresse)
            .is_some_and(|v| v.iter().any(|m| m.id == id && m.compte == DU_RELAIS_POUR_TOUS));
        if pour_tous {
            crate::stockes::COPIES_LISTES
        } else {
            depot::copies(prouves)
        }
    }

    fn pose_du_relais(&mut self, compte: &str, evenement: &str, now: u64) -> bool {
        let Ok(ev) = serde_json::from_str::<nostr::Event>(evenement) else {
            return false;
        };
        if self.octets + evenement.len() as u64 > PLACE {
            self.sweep(now);
            if self.octets + evenement.len() as u64 > PLACE {
                return false;
            }
        }
        let g = Garde { compte: compte.to_string(), marque: [0; 8], pose: 0, evenement: evenement.to_string() };
        let Some(adresse) = self.range(g) else {
            return false;
        };
        let Some(m) = self.objets[&adresse].iter().find(|m| m.auteur == ev.pubkey) else {
            return false;
        };
        if !self.ecrit(&adresse, m, evenement) {
            return false;
        }
        if !self.a_poser.contains(&adresse) {
            self.a_poser.push_back(adresse);
        }
        true
    }

    /// Le contenu de l'objet de ce genre rangé au sujet `sujet` et signé par `auteur` (le
    /// relais lui-même, pour le temps de jeu), pas périmé. `chercher` : s'il n'est pas ici,
    /// le demander aux gardiens du dehors (redemander plus tard).
    pub fn lire_de(&mut self, genre: u8, sujet: &[u8; 32], auteur: &[u8; 32], now: u64, chercher: bool) -> Option<Vec<u8>> {
        let adresse = depot::adresse(genre, sujet);
        let cle = depot::cle(genre, sujet);
        let ici: Vec<String> = if chercher {
            self.get(&adresse, now)
        } else {
            let v = self.objets.get(&adresse).into_iter().flatten().filter(|m| m.expire > now);
            v.filter_map(|m| self.lit(&adresse, &m.auteur).map(|g| g.evenement)).collect()
        };
        ici.iter().find_map(|e| {
            let ev: nostr::Event = serde_json::from_str(e).ok()?;
            let f = depot::ouvrir(&cle, &depot::colis(&ev)?.scelle).ok()?;
            (f.auteur == *auteur && f.genre == genre && f.expire > now).then_some(f.corps)
        })
    }

    /// (Secours) Efface ce qu'un compte a rangé à cette adresse, ici et dehors : `effacement`
    /// est sa demande d'effacement (`nostr::deletion`), signée par la clé qui a signé l'objet.
    /// Elle part chez les gardiens où l'objet a été posé (et les meilleurs du moment), et ce
    /// relais ne reprend plus l'objet du dehors. Une demande vide ou fausse : effacé d'ici
    /// seulement (dehors, il finit à sa date de fin).
    pub fn efface(&mut self, compte: &str, adresse: &[u8; 32], effacement: &str, now: u64) -> bool {
        let compte = compte.to_lowercase();
        let Some(m) = self.objets.get(adresse).and_then(|v| v.iter().find(|m| m.compte == compte)) else {
            return false;
        };
        let (auteur, id) = (m.auteur.clone(), m.id.clone());
        let demande = serde_json::from_str::<nostr::Event>(effacement)
            .ok()
            .filter(|e| e.pubkey == auteur && e.created_at <= now + 600 && nostr::deletes(e, &crypto::hex(adresse)));
        let mut urls: Vec<String> = self.suivis.iter().filter(|s| s.id == id).map(|s| s.url.clone()).collect();
        self.forget(&compte, adresse);
        let Some(d) = demande else {
            return true;
        };
        self.retient(*adresse, auteur, d.created_at, now);
        if self.dehors {
            // (Les meilleurs du moment : quatre, comme avant la v493 en moyenne.)
            let meilleurs = self.meilleurs(4);
            self.compte_debit(&meilleurs, 1, now);
            for u in meilleurs {
                if !urls.contains(&u) {
                    urls.push(u);
                }
            }
            if let Ok(texte) = serde_json::to_string(&d) {
                if self.a_effacer.len() < 256 {
                    self.a_effacer.push_back((texte, urls));
                }
            }
        }
        true
    }

    /// Efface ce qu'un compte a rangé à cette adresse. (Chez les gardiens du dehors, l'objet
    /// s'efface à sa date de fin, ou quand son déposant y envoie une demande d'effacement :
    /// `efface`.)
    pub fn forget(&mut self, compte: &str, adresse: &[u8; 32]) -> bool {
        let compte = compte.to_lowercase();
        let Some(v) = self.objets.get_mut(adresse) else { return false };
        let Some(i) = v.iter().position(|m| m.compte == compte) else { return false };
        let m = v.remove(i);
        self.octets -= m.taille as u64;
        let _ = std::fs::remove_file(fichier(&self.dir, adresse, &m.auteur));
        if v.is_empty() {
            self.objets.remove(adresse);
        }
        self.suivis.retain(|s| s.id != m.id);
        true
    }

    /// Efface les objets périmés. Rend combien.
    pub fn sweep(&mut self, now: u64) -> usize {
        let mut n = 0;
        let dir = self.dir.clone();
        let mut liberes = 0u64;
        self.objets.retain(|adresse, v| {
            v.retain(|m| {
                if m.expire > now {
                    return true;
                }
                let _ = std::fs::remove_file(fichier(&dir, adresse, &m.auteur));
                liberes += m.taille as u64;
                n += 1;
                false
            });
            !v.is_empty()
        });
        self.octets -= liberes;
        n
    }

    /// (objets, octets) gardés.
    pub fn place(&self) -> (usize, u64) {
        (self.objets.values().map(Vec::len).sum(), self.octets)
    }

    /// Jauge d'un gardien.
    pub fn jauge(&self, url: &str) -> Tenue {
        self.jauges.get(url).copied().unwrap_or_default()
    }

    /// Les gardiens où poser maintenant l'objet `id` rangé à cette adresse : `depot::copies`
    /// (deux), indépendants (`depot::choisir` : ni le même hébergeur, ni le même pays), et pas
    /// au-delà de leur débit. (v493) D'abord ceux qui gardent déjà ce qui est à cette adresse
    /// (cette version, ou celle d'avant, qu'elle y remplace) : un objet ne s'étale pas sur de
    /// nouveaux gardiens à chaque redépôt. Puis les mieux prouvés, les rapides d'abord
    /// (`lent`), et en dernier celui qui vient de le perdre. Ne sont rendus que ceux à qui il
    /// faut l'envoyer : pas celui qui a déjà cet objet-là depuis moins de `REFAIRE_S` (après
    /// une perte, seul le nouveau gardien le reçoit).
    fn gardiens_pour(&mut self, adresse: &[u8; 32], id: &str, now: u64) -> Vec<String> {
        let heure = now / 3600;
        let libre = |p: &&Point| {
            self.debit
                .get(p.url)
                .is_none_or(|(h, n)| *h != heure || *n < DEBIT_PAR_HEURE)
        };
        let perdu = |u: &str| {
            self.perdus
                .get(&(*adresse, u.to_string()))
                .is_some_and(|t| now.saturating_sub(*t) < PERDU_S)
        };
        // (Pas celui chez qui un dépôt de cet objet vient de rater : il passe en dernier.)
        let mut ont: Vec<(u64, &str)> = self
            .suivis
            .iter()
            .filter(|s| s.adresse == *adresse && !perdu(&s.url))
            .map(|s| (s.pose, s.url.as_str()))
            .collect();
        ont.sort_by_key(|a| std::cmp::Reverse(a.0));
        let mut tries: Vec<&Point> = Vec::new();
        // (v522) Un avis de double authentification : d'abord ses gardiens, les mêmes pour tous
        // (ceux qui le relisent regardent là).
        if self.fixes.contains(adresse) {
            for f in depot::double_gardiens_parmi(&self.points, adresse) {
                if let Some(p) = self.points.iter().find(|p| p.url == f.url).filter(libre) {
                    tries.push(p);
                }
            }
        }
        for (_, u) in &ont {
            if let Some(p) = self.points.iter().find(|p| p.url == *u).filter(libre) {
                if !tries.iter().any(|q| q.url == p.url) {
                    tries.push(p);
                }
            }
        }
        let tous: Vec<String> = self.points.iter().map(|p| p.url.to_string()).collect();
        let mut autres: Vec<&Point> = self
            .points
            .iter()
            .filter(|p| !tries.iter().any(|q| q.url == p.url))
            .filter(libre)
            .collect();
        autres.sort_by(|a, b| depot::par_preuve(&self.jauge(a.url), &self.jauge(b.url)));
        autres.sort_by_key(|p| (perdu(p.url), lent(p.url, &tous)));
        tries.extend(autres);
        let prouves: Vec<f32> = tries.iter().map(|p| self.jauge(p.url).prouve()).collect();
        let k = self.copies_de(adresse, id, &prouves);
        let urls: Vec<String> = depot::choisir(&tries, k)
            .iter()
            .map(|p| p.url.to_string())
            .filter(|u| {
                !self.suivis.iter().any(|s| {
                    s.adresse == *adresse
                        && s.id == id
                        && s.url == *u
                        && now.saturating_sub(s.pose) < depot::REFAIRE_S
                })
            })
            .collect();
        for u in &urls {
            let d = self.debit.entry(u.clone()).or_insert((heure, 0));
            if d.0 != heure {
                *d = (heure, 0);
            }
            d.1 += 1;
        }
        urls
    }

    /// (v493) Ce gardien ne rend plus l'objet `id` qu'on lui avait confié à cette adresse
    /// (une veille, une échéance) : « si une sauvegarde tombe tu recopies sur un autre serveur
    /// directement » (Viendax, 12 décembre 2026). Sa tenue le note ; il n'est plus compté
    /// parmi ceux qui l'ont ; l'objet repart tout de suite chez un autre (`a_poser`), pas chez
    /// lui avant `PERDU_S`.
    fn perte(&mut self, adresse: [u8; 32], id: &str, url: &str, now: u64) {
        let Some(i) = self
            .suivis
            .iter()
            .position(|s| s.adresse == adresse && s.id == id && s.url == url)
        else {
            return;
        };
        let echeance = self.suivis[i].echeance;
        self.suivis.remove(i);
        self.veilles.remove(&(adresse, url.to_string()));
        self.sale = true;
        // Remplacé depuis par une version plus récente, ou effacé d'ici : le gardien n'a plus
        // à l'avoir, ce n'est pas une perte.
        let vivant = self
            .objets
            .get(&adresse)
            .is_some_and(|v| v.iter().any(|m| m.id == id));
        if !vivant {
            return;
        }
        self.jauges
            .entry(url.to_string())
            .or_default()
            .revu(echeance as usize, false);
        self.perdus.insert((adresse, url.to_string()), now);
        log::info!(
            "dépôt : {} ne rend plus un objet qu'il gardait : recopié chez un autre gardien",
            url.trim_start_matches("wss://")
        );
        if !self.a_poser.contains(&adresse) {
            self.a_poser.push_front(adresse);
        }
    }

    /// Ce qu'il y a à faire dehors maintenant (quelques tâches à la fois).
    pub fn travail(&mut self, now: u64) -> Vec<Tache> {
        if !self.dehors {
            return Vec::new();
        }
        let mut taches = Vec::new();
        // À redéposer : posés il y a plus de sept jours (ou jamais, après un redémarrage).
        if self.a_poser.is_empty() {
            let vieux: Vec<[u8; 32]> = self
                .objets
                .iter()
                .filter(|(_, v)| {
                    v.iter().any(|m| !m.compte.is_empty() && m.expire > now && now.saturating_sub(m.pose) >= depot::REFAIRE_S)
                })
                .map(|(a, _)| *a)
                .take(4)
                .collect();
            self.a_poser.extend(vieux);
        }
        for _ in 0..2 {
            let Some(adresse) = self.a_poser.pop_front() else { break };
            let a_nous: Vec<(String, String)> = self
                .objets
                .get(&adresse)
                .into_iter()
                .flatten()
                .filter(|m| !m.compte.is_empty() && m.expire > now)
                .map(|m| (m.id.clone(), m.auteur.clone()))
                .collect();
            for (id, auteur) in a_nous {
                let Some(g) = self.lit(&adresse, &auteur) else { continue };
                let urls = self.gardiens_pour(&adresse, &id, now);
                if !urls.is_empty() {
                    taches.push(Tache::Poser { adresse, id, evenement: g.evenement, urls });
                }
            }
        }
        // Échéances atteintes.
        let mut dus = 0;
        for s in &self.suivis {
            if dus >= 6 {
                break;
            }
            if now >= s.pose + depot::ECHEANCES[s.echeance as usize % 4] {
                taches.push(Tache::Revoir { adresse: s.adresse, id: s.id.clone(), url: s.url.clone(), echeance: s.echeance });
                dus += 1;
            }
        }
        // (v493) La veille : un gardien à la fois, celui dont une copie attend depuis le plus
        // longtemps ; tout ce qu'il garde pour ce relais et qui n'a pas été vu depuis
        // `VEILLE_S` lui est redemandé d'un coup.
        let vue = |s: &Suivi| {
            self.veilles
                .get(&(s.adresse, s.url.clone()))
                .copied()
                .unwrap_or(0)
        };
        if let Some(url) = self
            .suivis
            .iter()
            .filter(|s| now >= vue(s) + depot::VEILLE_S)
            .min_by_key(|s| vue(s))
            .map(|s| s.url.clone())
        {
            let objets: Vec<([u8; 32], String)> = self
                .suivis
                .iter()
                .filter(|s| s.url == url && now >= vue(s) + depot::VEILLE_S)
                .take(VEILLE_LOT)
                .map(|s| (s.adresse, s.id.clone()))
                .collect();
            // (Pas redemandés au tour suivant, pendant que la réponse arrive.)
            for (a, _) in &objets {
                self.veilles.insert(
                    (*a, url.clone()),
                    now.saturating_sub(depot::VEILLE_S) + VEILLE_REESSAI_S,
                );
            }
            taches.push(Tache::Veiller { url, objets });
        }
        // Les demandes d'effacement à porter.
        if let Some((evenement, urls)) = self.a_effacer.pop_front() {
            taches.push(Tache::Effacer { evenement, urls });
        }
        // Ce qu'on nous a demandé et qu'on n'a pas. (v493) Chez tous les gardiens, les mieux
        // prouvés d'abord (`fais` : les `CHERCHER_CHEZ` premiers, puis les autres s'il n'y
        // est pas) : il n'y en a plus que deux copies, chez les meilleurs du relais qui l'a
        // posé, pas forcément ceux de ce relais-ci.
        if let Some(adresse) = self.a_chercher.pop_front() {
            taches.push(Tache::Chercher {
                adresse,
                urls: self.tous(),
            });
        }
        taches
    }

    /// Range ce que le fil du dépôt rapporte du dehors.
    pub fn rendu(&mut self, now: u64, r: Rendu) {
        self.sale = true;
        match r {
            Rendu::Pose { adresse, id, url, reussi } => {
                self.jauges.entry(url.clone()).or_default().depose(reussi);
                if !reussi {
                    // (v493) Peu de copies : un dépôt raté est refait chez un autre gardien, tant
                    // qu'il en reste un chez qui il n'a pas raté depuis `PERDU_S` (sinon : au
                    // prochain redépôt). (v511) Autant qu'il en faut à cet objet.
                    self.perdus.insert((adresse, url), now);
                    let tenus = self
                        .suivis
                        .iter()
                        .filter(|s| s.adresse == adresse && s.id == id)
                        .count();
                    let reste = self.points.iter().any(|p| {
                        !self
                            .suivis
                            .iter()
                            .any(|s| s.adresse == adresse && s.id == id && s.url == p.url)
                            && self
                                .perdus
                                .get(&(adresse, p.url.to_string()))
                                .is_none_or(|t| now.saturating_sub(*t) >= PERDU_S)
                    });
                    let vivant = self
                        .objets
                        .get(&adresse)
                        .is_some_and(|v| v.iter().any(|m| m.id == id));
                    let voulues = self.copies_de(&adresse, &id, &[]);
                    if vivant
                        && reste
                        && tenus < voulues
                        && !self.a_poser.contains(&adresse)
                    {
                        self.a_poser.push_back(adresse);
                    }
                    return;
                }
                let mut a_ecrire = None;
                if let Some(m) = self.objets.get_mut(&adresse).and_then(|v| v.iter_mut().find(|m| m.id == id)) {
                    m.pose = now;
                    a_ecrire = Some(m.auteur.clone());
                }
                if let Some(auteur) = a_ecrire {
                    if let Some(g) = self.lit(&adresse, &auteur) {
                        let m = self.objets[&adresse].iter().find(|m| m.id == id).expect("là");
                        self.ecrit(&adresse, m, &g.evenement);
                    }
                }
                self.suivis.retain(|s| !(s.adresse == adresse && s.url == url));
                // (v493) Posé et relu à l'instant : vu ; il ne l'a plus perdu.
                self.veilles.insert((adresse, url.clone()), now);
                self.perdus.remove(&(adresse, url.clone()));
                if self.suivis.len() < SUIVIS_MAX {
                    self.suivis.push(Suivi { adresse, id, url, pose: now, echeance: 0 });
                }
            }
            Rendu::Revu { adresse, id, url, echeance, la } => {
                let Some(i) = self.suivis.iter().position(|s| s.adresse == adresse && s.id == id && s.url == url) else {
                    return;
                };
                // Remplacé depuis par une version plus récente, ou effacé d'ici : le gardien n'a
                // plus à l'avoir, ce n'est pas une perte.
                let vivant = self.objets.get(&adresse).is_some_and(|v| v.iter().any(|m| m.id == id));
                if !vivant {
                    self.suivis.remove(i);
                    return;
                }
                let la = la.unwrap_or(false);
                if !la {
                    // (v493) Perdu (ou gardien injoignable à l'échéance) : recopié ailleurs.
                    self.perte(adresse, &id, &url, now);
                    return;
                }
                self.veilles.insert((adresse, url.clone()), now);
                self.jauges
                    .entry(url)
                    .or_default()
                    .revu(echeance as usize, true);
                if (echeance as usize) + 1 < depot::ECHEANCES.len() {
                    self.suivis[i].echeance = echeance + 1;
                } else {
                    self.suivis.remove(i);
                }
            }
            Rendu::Veille { url, objets, joint } => {
                if !joint {
                    // Injoignable : on ne sait pas. Redemandé dans `VEILLE_REESSAI_S` ; muet
                    // `MUET_MAX` veilles de suite, ce qu'il gardait est recopié ailleurs.
                    let n = self.muets.entry(url.clone()).or_default();
                    *n += 1;
                    if *n >= MUET_MAX {
                        self.muets.remove(&url);
                        for (adresse, id, _) in objets {
                            self.perte(adresse, &id, &url, now);
                        }
                    }
                    return;
                }
                self.muets.remove(&url);
                for (adresse, id, la) in objets {
                    if la {
                        self.veilles.insert((adresse, url.clone()), now);
                    } else {
                        self.perte(adresse, &id, &url, now);
                    }
                }
            }
            Rendu::Trouve { adresse, evenements } => {
                // (Secours) D'abord les demandes d'effacement trouvées avec l'objet : un
                // gardien qui ne les a pas suivies les garde à côté de lui.
                let hex = crypto::hex(&adresse);
                for e in &evenements {
                    if let Ok(ev) = serde_json::from_str::<nostr::Event>(e) {
                        if ev.kind == nostr::KIND_DELETE && ev.created_at <= now + 600 && nostr::deletes(&ev, &hex) {
                            self.retient(adresse, ev.pubkey.clone(), ev.created_at, now);
                        }
                    }
                }
                for e in evenements.into_iter().take(PAR_ADRESSE * 2) {
                    let Ok(ev) = serde_json::from_str::<nostr::Event>(&e) else { continue };
                    let Some(c) = depot::colis(&ev) else { continue };
                    if c.adresse != adresse || c.expire <= now || self.octets + e.len() as u64 > PLACE {
                        continue;
                    }
                    if self.efface_deja(&adresse, &ev.pubkey, c.serie) {
                        continue;
                    }
                    let v = self.objets.entry(adresse).or_default();
                    // Jamais par-dessus ce qu'un compte a rangé ici, ni par-dessus plus récent.
                    if v.iter().any(|m| m.auteur == ev.pubkey && (!m.compte.is_empty() || m.serie >= c.serie)) {
                        continue;
                    }
                    if v.len() >= PAR_ADRESSE && !v.iter().any(|m| m.auteur == ev.pubkey) {
                        continue;
                    }
                    let g = Garde { compte: String::new(), marque: [0; 8], pose: now, evenement: e.clone() };
                    if self.range(g).is_some() {
                        if let Some(m) = self.objets[&adresse].iter().find(|m| m.auteur == ev.pubkey) {
                            self.ecrit(&adresse, m, &e);
                        }
                    }
                }
            }
        }
    }

    /// Écrit le carnet (jauges, suivis) s'il a changé.
    pub fn sauve(&mut self) {
        if !std::mem::take(&mut self.sale) {
            return;
        }
        let c = Carnet { jauges: self.jauges.iter().map(|(u, t)| (u.clone(), *t)).collect(), suivis: self.suivis.clone() };
        if let Ok(b) = postcard::to_allocvec(&c) {
            let _ = crate::accounts::write_atomic(&self.dir.join("jauges.bin"), &b);
        }
    }

    /// Une ligne pour le journal : où en sont les gardiens.
    pub fn etat(&self) -> String {
        let (n, o) = self.place();
        let mut g: Vec<(&String, &Tenue)> = self.jauges.iter().collect();
        g.sort_by(|a, b| depot::par_preuve(a.1, b.1));
        let meilleurs: Vec<String> = g
            .iter()
            .take(3)
            .map(|(u, t)| format!("{} prouvé à {:.0} % ({:.0} dépôts)", u.trim_start_matches("wss://"), t.prouve() * 100.0, t.depot.essais()))
            .collect();
        // (v493) Leur rapidité : les trois plus rapides mesurés depuis le lancement, et le
        // plus lent.
        let mut v: Vec<(String, f32)> = self
            .points
            .iter()
            .filter_map(|p| rapidite(p.url, Mesure::Petit).map(|r| (p.url.to_string(), r)))
            .collect();
        v.sort_by(|a, b| a.1.total_cmp(&b.1));
        let court = |u: &str| {
            u.trim_start_matches("wss://")
                .trim_start_matches("ws://")
                .to_string()
        };
        let mut vite: Vec<String> = v
            .iter()
            .take(3)
            .map(|(u, r)| format!("{} {r:.2} s", court(u)))
            .collect();
        if v.len() > 3 {
            if let Some((u, r)) = v.last() {
                vite.push(format!("le plus lent : {} {r:.2} s", court(u)));
            }
        }
        let vite = if vite.is_empty() {
            String::new()
        } else {
            format!(
                " ; rapidité (temps pour y poser un petit objet) : {}",
                vite.join(", ")
            )
        };
        format!(
            "dépôt : {n} objets, {} Ko, {} suivis ; {}{vite}",
            o / 1024,
            self.suivis.len(),
            meilleurs.join(", ")
        )
    }
}

// ───────────────────────────── Dehors (jamais verrou tenu) ─────────────────────────────

/// Les événements gardés par ce gardien sous cette adresse.
fn demande(ws: &mut ws::Ws, adresse: &[u8; 32]) -> std::io::Result<Vec<nostr::Event>> {
    ws.send(&nostr::frame_req("d", &nostr::filter_d(&[crypto::hex(adresse)])))?;
    let fin = Instant::now() + ATTENTE;
    let mut trouves = Vec::new();
    loop {
        match ws.recv(fin)?.as_deref().map(nostr::parse) {
            Some(nostr::Message::Event(_, ev)) => {
                if trouves.len() < 64 {
                    trouves.push(*ev);
                }
            }
            Some(nostr::Message::Eose(_)) => return Ok(trouves),
            Some(nostr::Message::Closed(_, raison)) => return Err(std::io::Error::other(raison)),
            Some(_) => {}
            None => return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "pas de réponse")),
        }
    }
}

// ───────────────────────────── La rapidité d'un gardien ─────────────────────────────

/// (v493) « Un score pour la rapidité des stockages : si un monde est sur 2 stockages lents
/// il doit se copier sur un plus rapide quand possible » (Viendax, 12 décembre 2026). Le
/// score d'un gardien : le temps qu'il met, en secondes, mesuré à chaque échange avec lui par
/// tout ce relais, et lissé (chaque mesure compte pour un quart). Trois mesures, tenues à
/// part, parce qu'on ne compare que ce qui se ressemble : une lecture (se connecter, une
/// demande, sa réponse : faite à tous les gardiens à la fois) ; un petit objet posé (se
/// connecter, le poser, le relire : un bail, posé chez tous) ; un morceau de monde posé dans
/// un lot (le poser, le relire, sans la connexion). En mémoire seulement : la route et l'heure
/// changent, c'est remesuré à chaque lancement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mesure {
    Lecture = 0,
    Petit = 1,
    Morceau = 2,
}

/// (Par gardien et par sorte : le temps lissé, et le nombre de mesures.)
type Rapidites = HashMap<String, [Option<(f32, u32)>; 3]>;

fn rapidites() -> &'static std::sync::Mutex<Rapidites> {
    static T: std::sync::OnceLock<std::sync::Mutex<Rapidites>> = std::sync::OnceLock::new();
    T.get_or_init(Default::default)
}

/// (v493) Un échange de cette sorte avec ce gardien a pris ce temps (secondes). Une mesure ne
/// compte jamais pour plus de trois fois le temps lissé : un raté isolé ne fait pas d'un
/// gardien rapide un gardien lent ; cinq de suite, si.
pub fn mesure(url: &str, sorte: Mesure, secondes: f32) {
    if let Ok(mut t) = rapidites().lock() {
        let v = &mut t.entry(url.to_string()).or_default()[sorte as usize];
        *v = Some(match *v {
            None => (secondes, 1),
            Some((x, n)) => (x + (secondes.min(x * 3.0) - x) * 0.25, n.saturating_add(1)),
        });
    }
}

/// (v493) Ce gardien n'a pas répondu, ou a refusé : compté comme un échange de `ATTENTE` (il
/// passe derrière ceux qui répondent).
pub fn mesure_rate(url: &str, sorte: Mesure) {
    mesure(url, sorte, ATTENTE.as_secs_f32());
}

/// (v493) Le score de rapidité de ce gardien pour cette sorte d'échange : des secondes (plus
/// petit : plus rapide) ; rien tant qu'il n'a pas été mesuré.
pub fn rapidite(url: &str, sorte: Mesure) -> Option<f32> {
    rapidites()
        .lock()
        .ok()
        .and_then(|t| t.get(url).and_then(|v| v[sorte as usize]).map(|v| v.0))
}

/// (v493) En dessous, un gardien n'est jamais dit lent : une demi-seconde pour une lecture,
/// 0,6 s pour un petit objet posé (connexion comprise), 0,2 s par morceau posé. Mesuré sur
/// le vrai réseau le 12 décembre 2026, depuis le portable de Viendax : un petit objet posé
/// en 0,12 à 0,21 s chez les trois plus rapides, 0,43 s chez un autre, 0,82 s chez le plus
/// lent ; un morceau en 0,05 s chez l'un des deux gardiens du monde d'essai, 0,39 s chez
/// l'autre (qui n'a pas fini dans le temps laissé à la fermeture du jeu).
pub const LENT_S: [f32; 3] = [0.5, 0.6, 0.2];
/// (v493) Et jamais sur moins de trois mesures.
pub const LENT_MESURES: u32 = 3;

/// (v493) Ce gardien est-il lent parmi ceux-là ? Oui si, pour une sorte d'échange au moins, il
/// a été mesuré (`LENT_MESURES` fois au moins) au-dessus de `LENT_S` et à plus de deux fois
/// le temps du plus rapide mesuré d'entre eux pour la même sorte. Jamais sur un temps seul :
/// une ligne lente (celle de ce PC) les ralentit tous, et aucun n'est alors plus lent qu'un
/// autre. Un gardien jamais mesuré n'est pas dit lent.
pub fn lent(url: &str, parmi: &[String]) -> bool {
    let Ok(t) = rapidites().lock() else {
        return false;
    };
    let Some(lui) = t.get(url) else { return false };
    (0..3).any(|s| {
        let Some((v, n)) = lui[s] else { return false };
        let meilleur = parmi
            .iter()
            .filter_map(|u| t.get(u).and_then(|x| x[s]))
            .map(|x| x.0)
            .fold(v, f32::min);
        n >= LENT_MESURES && v > LENT_S[s] && v > 2.0 * meilleur
    })
}

/// (Essais : ce gardien est mesuré à ce temps pour cette sorte d'échange, `n` fois.)
#[cfg(test)]
pub fn impose_rapidite(url: &str, sorte: Mesure, secondes: f32, n: u32) {
    if let Ok(mut t) = rapidites().lock() {
        t.entry(url.to_string()).or_default()[sorte as usize] = Some((secondes, n));
    }
}

/// (v493) En dessous de cette taille (son JSON), un objet posé seul compte pour un petit
/// objet (`Mesure::Petit`) ; un lot dont les objets font plus en moyenne compte pour des
/// morceaux (`Mesure::Morceau`).
const PETIT_OBJET: usize = 4096;

/// (v432) Chez un seul gardien, sur une seule connexion : ce qu'il a à ces adresses, par lots
/// de 8 ; `lot` reçoit ce que rend chaque lot. S'arrête au premier lot sans réponse.
pub fn lire_lots_chez(url: &str, adresses: &[[u8; 32]], lot: &mut dyn FnMut(&[nostr::Event])) {
    let Ok(mut ws) = ws::connect(url, ATTENTE) else { return };
    for l in adresses.chunks(8) {
        let d: Vec<String> = l.iter().map(|a| crypto::hex(a)).collect();
        if ws.send(&nostr::frame_req("m", &nostr::filter_d(&d))).is_err() {
            break;
        }
        let fin = Instant::now() + ATTENTE;
        let mut trouves = Vec::new();
        let mut fini = false;
        while let Ok(Some(m)) = ws.recv(fin) {
            match nostr::parse(&m) {
                nostr::Message::Event(_, ev) if trouves.len() < 16 * d.len() => trouves.push(*ev),
                nostr::Message::Eose(_) => {
                    fini = true;
                    break;
                }
                nostr::Message::Closed(..) => break,
                _ => {}
            }
        }
        let _ = ws.send(&nostr::frame_close("m"));
        lot(&trouves);
        if !fini {
            break;
        }
    }
    ws.close();
}

/// (v432) Pose plusieurs objets chez un gardien sur une seule connexion : un à la fois (on
/// attend son accord avant le suivant), puis tout est relu. Vrai : tous y sont.
/// (v493) `temoins` : des adresses qu'il est censé garder déjà (des morceaux de la même
/// version, posés avant) lui sont redemandées ensuite ; s'il n'en rend pas une : faux.
fn pose_lot_chez(
    url: &str,
    evs: &[([u8; 32], String, String)],
    temoins: &[[u8; 32]],
) -> std::io::Result<bool> {
    let mut ws = ws::connect(url, ATTENTE)?;
    let debut = Instant::now();
    let tout = (|| -> std::io::Result<bool> {
        for (_, id, ev) in evs {
            ws.send(&format!(r#"["EVENT",{ev}]"#))?;
            let fin = Instant::now() + ATTENTE;
            let accepte = loop {
                match ws.recv(fin)?.as_deref().map(nostr::parse) {
                    Some(nostr::Message::Ok(i, ok, raison)) if i == *id => break ok || raison.starts_with("duplicate"),
                    Some(_) => {}
                    None => break false,
                }
            };
            if !accepte {
                return Ok(false);
            }
        }
        for lot in evs.chunks(16) {
            let d: Vec<String> = lot.iter().map(|(a, _, _)| crypto::hex(a)).collect();
            ws.send(&nostr::frame_req("v", &nostr::filter_d(&d)))?;
            let fin = Instant::now() + ATTENTE;
            let mut ids = std::collections::HashSet::new();
            loop {
                match ws.recv(fin)?.as_deref().map(nostr::parse) {
                    Some(nostr::Message::Event(_, ev)) => {
                        ids.insert(ev.id.clone());
                    }
                    Some(nostr::Message::Eose(_)) => break,
                    Some(nostr::Message::Closed(..)) | None => return Ok(false),
                    Some(_) => {}
                }
            }
            let _ = ws.send(&nostr::frame_close("v"));
            if !lot.iter().all(|(_, id, _)| ids.contains(id)) {
                return Ok(false);
            }
        }
        Ok(true)
    })();
    // (v493) Sa rapidité pour des morceaux : le temps du lot (dépôts et relecture, sans la
    // connexion), par objet.
    if !evs.is_empty() && evs.iter().map(|e| e.2.len()).sum::<usize>() / evs.len() >= PETIT_OBJET {
        match tout {
            Ok(true) => mesure(
                url,
                Mesure::Morceau,
                debut.elapsed().as_secs_f32() / evs.len() as f32,
            ),
            _ => mesure_rate(url, Mesure::Morceau),
        }
    }
    let tout = match tout {
        Ok(true) if !temoins.is_empty() => temoins_rendus(&mut ws, temoins),
        t => t,
    };
    ws.close();
    tout
}

/// (v493) Ce gardien rend-il quelque chose à chacune de ces adresses ?
fn temoins_rendus(ws: &mut ws::Ws, temoins: &[[u8; 32]]) -> std::io::Result<bool> {
    for lot in temoins.chunks(8) {
        let d: Vec<String> = lot.iter().map(|a| crypto::hex(a)).collect();
        ws.send(&nostr::frame_req("t", &nostr::filter_d(&d)))?;
        let fin = Instant::now() + ATTENTE;
        let mut rendus = std::collections::HashSet::new();
        loop {
            match ws.recv(fin)?.as_deref().map(nostr::parse) {
                Some(nostr::Message::Event(_, ev)) => {
                    if let Some(a) = nostr::tag(&ev, "d") {
                        rendus.insert(a.to_string());
                    }
                }
                Some(nostr::Message::Eose(_)) => break,
                Some(nostr::Message::Closed(..)) | None => return Ok(false),
                Some(_) => {}
            }
        }
        let _ = ws.send(&nostr::frame_close("t"));
        if !d.iter().all(|a| rendus.contains(a)) {
            return Ok(false);
        }
    }
    Ok(true)
}

fn pose_chez(url: &str, adresse: &[u8; 32], id: &str, evenement: &str) -> std::io::Result<bool> {
    let debut = Instant::now();
    let r = pose_chez_sans_mesure(url, adresse, id, evenement);
    // (v493) Sa rapidité pour un petit objet : se connecter, le poser, le relire.
    if evenement.len() < PETIT_OBJET {
        match r {
            Ok(true) => mesure(url, Mesure::Petit, debut.elapsed().as_secs_f32()),
            _ => mesure_rate(url, Mesure::Petit),
        }
    }
    r
}

fn pose_chez_sans_mesure(
    url: &str,
    adresse: &[u8; 32],
    id: &str,
    evenement: &str,
) -> std::io::Result<bool> {
    let mut ws = ws::connect(url, ATTENTE)?;
    ws.send(&format!(r#"["EVENT",{evenement}]"#))?;
    let fin = Instant::now() + ATTENTE;
    let accepte = loop {
        match ws.recv(fin)?.as_deref().map(nostr::parse) {
            // « duplicate » : il l'a déjà, c'est gardé.
            Some(nostr::Message::Ok(i, ok, raison)) if i == id => break ok || raison.starts_with("duplicate"),
            Some(_) => {}
            None => break false,
        }
    };
    // Relu aussitôt : accepté ne suffit pas.
    let relu = accepte && demande(&mut ws, adresse)?.iter().any(|e| e.id == id);
    ws.close();
    Ok(relu)
}

/// (v432) Ce qui est gardé sous ces adresses chez ces gardiens, gardien par gardien
/// (gardien, ce qu'il a rendu, il a fini de répondre). Jamais verrou tenu : quelques secondes
/// par gardien, tous en même temps.
pub fn lire_chez_par(urls: &[String], adresses: &[[u8; 32]]) -> Vec<(String, Vec<nostr::Event>, bool)> {
    if adresses.is_empty() {
        return Vec::new();
    }
    let d: Vec<String> = adresses.iter().map(|a| crypto::hex(a)).collect();
    let (tx, rx) = std::sync::mpsc::channel();
    for url in urls.iter().cloned() {
        let (tx, d) = (tx.clone(), d.clone());
        std::thread::spawn(move || {
            let debut = Instant::now();
            let Ok(mut ws) = ws::connect(&url, ATTENTE) else {
                mesure_rate(&url, Mesure::Lecture);
                return;
            };
            let mut trouves = Vec::new();
            let mut fini = false;
            if ws.send(&nostr::frame_req("d", &nostr::filter_d(&d))).is_ok() {
                let fin = Instant::now() + ATTENTE;
                while let Ok(Some(m)) = ws.recv(fin) {
                    match nostr::parse(&m) {
                        nostr::Message::Event(_, ev) if trouves.len() < 64 * d.len() => trouves.push(*ev),
                        nostr::Message::Eose(_) => {
                            fini = true;
                            break;
                        }
                        nostr::Message::Closed(..) => break,
                        _ => {}
                    }
                }
            }
            ws.close();
            // (v493) Sa rapidité pour une lecture : le temps de cette demande, connexion
            // comprise (la même demande part chez tous les gardiens à la fois).
            if fini {
                mesure(&url, Mesure::Lecture, debut.elapsed().as_secs_f32());
            } else {
                mesure_rate(&url, Mesure::Lecture);
            }
            let _ = tx.send((url, trouves, fini));
        });
    }
    drop(tx);
    // Tous, ou assez : cinq gardiens qui ont fini de répondre, puis une seconde de plus pour
    // les autres (un gardien lent ou muet ne fait pas attendre douze secondes).
    let assez = urls.len().min(5);
    let fin = Instant::now() + ATTENTE + ATTENTE;
    let mut grace: Option<Instant> = None;
    let mut out: Vec<(String, Vec<nostr::Event>, bool)> = Vec::new();
    loop {
        let limite = grace.map_or(fin, |g| g.min(fin));
        let Ok(r) = rx.recv_timeout(limite.saturating_duration_since(Instant::now())) else {
            break;
        };
        out.push(r);
        if grace.is_none() && out.iter().filter(|r| r.2).count() >= assez {
            grace = Some(Instant::now() + std::time::Duration::from_secs(1));
        }
    }
    out
}

/// (v522) Lecture pressée, pour la connexion d'un compte : ce qui est gardé à cette adresse chez
/// ces gardiens, tous en même temps, et combien ont fini de répondre. Rend dès qu'un gardien a
/// rendu quelque chose (et `grace` de plus pour les autres : le plus récent gagne), ou dès que
/// `assez` ont fini de répondre sans rien, et à `attente` au plus. Jamais verrou tenu.
pub fn lire_vite(urls: &[String], adresse: &[u8; 32], attente: Duration, assez: usize, grace: Duration) -> (Vec<nostr::Event>, usize) {
    let d = vec![crypto::hex(adresse)];
    let fin = Instant::now() + attente;
    let (tx, rx) = std::sync::mpsc::channel();
    for url in urls {
        let (url, tx, d) = (url.clone(), tx.clone(), d.clone());
        std::thread::spawn(move || {
            let Ok(mut ws) = ws::connect(&url, attente) else {
                let _ = tx.send((Vec::new(), false));
                return;
            };
            let mut trouves = Vec::new();
            let mut fini = false;
            if ws.send(&nostr::frame_req("v", &nostr::filter_d(&d))).is_ok() {
                while let Ok(Some(m)) = ws.recv(fin) {
                    match nostr::parse(&m) {
                        nostr::Message::Event(_, ev) if trouves.len() < 16 => trouves.push(*ev),
                        nostr::Message::Eose(_) => {
                            fini = true;
                            break;
                        }
                        nostr::Message::Closed(..) => break,
                        _ => {}
                    }
                }
            }
            ws.close();
            let _ = tx.send((trouves, fini));
        });
    }
    drop(tx);
    let mut evs: Vec<nostr::Event> = Vec::new();
    let mut finis = 0;
    let mut limite = fin;
    while let Ok((t, fini)) = rx.recv_timeout(limite.saturating_duration_since(Instant::now())) {
        finis += usize::from(fini);
        if !t.is_empty() {
            evs.extend(t);
            limite = limite.min(Instant::now() + grace);
        } else if evs.is_empty() && finis >= assez {
            break;
        }
    }
    (evs, finis)
}

/// (v432) Pose ces événements (adresse, identifiant, JSON) chez ces gardiens, tous ensemble, et
/// les y relit : combien de gardiens les ont tous gardés. Jamais verrou tenu.
pub fn poser_chez(urls: &[String], evenements: &[([u8; 32], String, String)]) -> usize {
    let (tx, rx) = std::sync::mpsc::channel();
    for url in urls {
        let (tx, evs, url) = (tx.clone(), evenements.to_vec(), url.clone());
        std::thread::spawn(move || {
            // (Plusieurs : sur une seule connexion, un à la fois, puis tout relu.)
            let tous = match evs.as_slice() {
                [(adresse, id, ev)] => pose_chez(&url, adresse, id, ev).unwrap_or(false),
                _ => pose_lot_chez(&url, &evs, &[]).unwrap_or(false),
            };
            let _ = tx.send(tous);
        });
    }
    drop(tx);
    let mut n = 0;
    let fin = Instant::now() + ATTENTE * (2 + evenements.len() as u32).min(40);
    while let Ok(ok) = rx.recv_timeout(fin.saturating_duration_since(Instant::now())) {
        n += ok as usize;
    }
    n
}

/// (v493) Ce qui part chez un gardien pour une version : son adresse, les objets à lui poser
/// (ceux qu'il n'a pas encore), et des adresses qu'il est censé garder déjà, à lui redemander
/// (`pose_lot_chez`).
pub type LotPose = (String, Vec<([u8; 32], String, String)>, Vec<[u8; 32]>);

/// (v493) Quand le jeu se ferme : une fois qu'un gardien a tout pris, les autres n'ont plus
/// que ce temps pour finir (« qu'on puisse quitter instantanément le jeu sans attendre »,
/// Viendax, 12 décembre 2026). Un gardien lent ou muet ne retient plus la fermeture ; ce qui
/// lui manque lui repart au lancement suivant (la ronde).
pub const GRACE_FERMETURE: Duration = Duration::from_millis(1500);

/// (v493) Comme `poser_chez`, avec pour chaque gardien ses propres événements : rend les
/// gardiens qui ont pris tous les leurs, les ont rendus à la relecture, et rendent aussi ce
/// qu'ils étaient censés garder déjà ; puis ceux qui ont raté. `presse` : une fois qu'un
/// gardien a réussi, les autres n'ont plus que ce temps (ceux qui n'ont pas fini ne sont ni
/// dans les uns ni dans les autres : on ne sait pas). Jamais verrou tenu.
pub fn poser_lots(lots: Vec<LotPose>, presse: Option<Duration>) -> (Vec<String>, Vec<String>) {
    let (tx, rx) = std::sync::mpsc::channel();
    let plus_long = lots
        .iter()
        .map(|(_, e, t)| e.len() + t.len())
        .max()
        .unwrap_or(0);
    for (url, evs, temoins) in lots {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let tous = match evs.as_slice() {
                [] => true,
                [(adresse, id, ev)] if temoins.is_empty() => {
                    pose_chez(&url, adresse, id, ev).unwrap_or(false)
                }
                _ => pose_lot_chez(&url, &evs, &temoins).unwrap_or(false),
            };
            let _ = tx.send((url, tous));
        });
    }
    drop(tx);
    let (mut pris, mut rates) = (Vec::new(), Vec::new());
    let fin = Instant::now() + ATTENTE * (2 + plus_long as u32).min(40);
    let mut premier: Option<Instant> = None;
    loop {
        let limite = match (presse, premier) {
            (Some(grace), Some(t)) => fin.min(t + grace),
            _ => fin,
        };
        let Ok((url, ok)) = rx.recv_timeout(limite.saturating_duration_since(Instant::now()))
        else {
            break;
        };
        if ok {
            pris.push(url);
            premier.get_or_insert_with(Instant::now);
        } else {
            rates.push(url);
        }
    }
    (pris, rates)
}

/// (v493) Comme `poser_chez`, sans attendre tout le monde : rend dès que `assez` gardiens les
/// ont gardés, ou `grace` après le premier (les autres finissent sans qu'on les attende).
/// Pour le bail rendu quand le jeu se ferme : chez un gardien, chaque relais n'a qu'un bail
/// par monde, le dernier ; qui lit chez tous voit qu'il est rendu dès qu'un seul le dit.
pub fn poser_chez_assez(
    urls: &[String],
    evenements: &[([u8; 32], String, String)],
    assez: usize,
    grace: Duration,
) -> usize {
    let (tx, rx) = std::sync::mpsc::channel();
    for url in urls {
        let (tx, evs, url) = (tx.clone(), evenements.to_vec(), url.clone());
        std::thread::spawn(move || {
            let tous = match evs.as_slice() {
                [(adresse, id, ev)] => pose_chez(&url, adresse, id, ev).unwrap_or(false),
                _ => pose_lot_chez(&url, &evs, &[]).unwrap_or(false),
            };
            let _ = tx.send(tous);
        });
    }
    drop(tx);
    let mut n = 0;
    let fin = Instant::now() + ATTENTE * (2 + evenements.len() as u32).min(40);
    let mut premier: Option<Instant> = None;
    while n < assez.max(1) {
        let limite = premier.map_or(fin, |t: Instant| fin.min(t + grace));
        let Ok(ok) = rx.recv_timeout(limite.saturating_duration_since(Instant::now())) else {
            break;
        };
        if ok {
            n += 1;
            premier.get_or_insert_with(Instant::now);
        }
    }
    n
}

/// Fait une tâche dehors. Peut prendre plusieurs secondes par gardien.
pub fn fais(t: Tache) -> Vec<Rendu> {
    match t {
        Tache::Poser { adresse, id, evenement, urls } => urls
            .into_iter()
            .map(|url| {
                let reussi = pose_chez(&url, &adresse, &id, &evenement).unwrap_or(false);
                Rendu::Pose { adresse, id: id.clone(), url, reussi }
            })
            .collect(),
        Tache::Revoir { adresse, id, url, echeance } => {
            let vus = ws::connect(&url, ATTENTE).and_then(|mut ws| {
                let v = demande(&mut ws, &adresse);
                ws.close();
                v
            });
            // Injoignable : on ne sait pas (compté comme perdu : un gardien qu'on ne peut pas
            // joindre ne rend rien).
            let la = vus.ok().map(|v| v.iter().any(|e| e.id == id));
            vec![Rendu::Revu { adresse, id, url, echeance, la }]
        }
        Tache::Effacer { evenement, urls } => {
            for url in urls {
                if let Ok(mut ws) = ws::connect(&url, ATTENTE) {
                    let _ = ws.send(&format!(r#"["EVENT",{evenement}]"#));
                    let fin = Instant::now() + ATTENTE;
                    while let Ok(Some(t)) = ws.recv(fin) {
                        if matches!(nostr::parse(&t), nostr::Message::Ok(..)) {
                            break;
                        }
                    }
                    ws.close();
                }
            }
            Vec::new()
        }
        Tache::Chercher { adresse, urls } => {
            // (v493) Tous ensemble (plus un par un) : d'abord chez les `CHERCHER_CHEZ`
            // premiers ; s'il n'y est pas, chez les autres.
            let mut vus: HashMap<String, String> = HashMap::new();
            for lot in urls.chunks(depot::CHERCHER_CHEZ) {
                for (_, evs, _) in lire_chez_par(lot, &[adresse]) {
                    for e in evs {
                        if let Ok(texte) = serde_json::to_string(&e) {
                            vus.entry(e.id.clone()).or_insert(texte);
                        }
                    }
                }
                if !vus.is_empty() {
                    break;
                }
            }
            vec![Rendu::Trouve { adresse, evenements: vus.into_values().collect() }]
        }
        Tache::Veiller { url, objets } => {
            let vus = (|| -> std::io::Result<Vec<([u8; 32], String, bool)>> {
                let mut ws = ws::connect(&url, ATTENTE)?;
                let mut out = Vec::new();
                for lot in objets.chunks(16) {
                    let d: Vec<String> = lot.iter().map(|(a, _)| crypto::hex(a)).collect();
                    ws.send(&nostr::frame_req("w", &nostr::filter_d(&d)))?;
                    let fin = Instant::now() + ATTENTE;
                    let mut ids = std::collections::HashSet::new();
                    loop {
                        match ws.recv(fin)?.as_deref().map(nostr::parse) {
                            Some(nostr::Message::Event(_, ev)) => {
                                ids.insert(ev.id.clone());
                            }
                            Some(nostr::Message::Eose(_)) => break,
                            Some(nostr::Message::Closed(..)) | None => {
                                return Err(std::io::Error::other("le gardien ne répond pas"));
                            }
                            Some(_) => {}
                        }
                    }
                    let _ = ws.send(&nostr::frame_close("w"));
                    out.extend(lot.iter().map(|(a, id)| (*a, id.clone(), ids.contains(id))));
                }
                ws.close();
                Ok(out)
            })();
            match vus {
                Ok(objets) => vec![Rendu::Veille {
                    url,
                    objets,
                    joint: true,
                }],
                Err(_) => {
                    let objets = objets.into_iter().map(|(a, id)| (a, id, false)).collect();
                    vec![Rendu::Veille {
                        url,
                        objets,
                        joint: false,
                    }]
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ed25519_dalek::SigningKey;

    const T0: u64 = 1_795_900_000;

    fn dossier(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("minelib-depot-{nom}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    /// L'événement de dépôt du skin d'un compte, comme le fait le jeu.
    fn skin_de(compte: &SigningKey, corps: &[u8], serie: u64) -> String {
        let pk = compte.verifying_key().to_bytes();
        let scelle = depot::sceller(&depot::cle(depot::SKIN, &pk), compte, depot::SKIN, serie, serie + 86_400 * 30, corps.to_vec()).unwrap();
        let ev = depot::evenement(&depot::cle_nostr(depot::SKIN, &compte.to_bytes()), &depot::adresse(depot::SKIN, &pk), &scelle, serie, serie + 86_400 * 30);
        serde_json::to_string(&ev).unwrap()
    }

    /// Le temps de jeu compté par un relais : rangé par lui, signé par lui, relu par lui. Ce
    /// qu'un compte range à la même adresse (pour s'en donner) n'est pas lu : il n'est pas
    /// signé par le relais.
    #[test]
    fn the_play_time_a_relay_counted_is_read_back_only_when_signed_by_that_relay() {
        let dir = dossier("temps");
        let relais = SigningKey::from_bytes(&[9; 32]);
        let fox = SigningKey::from_bytes(&[1; 32]);
        let (rk, pk) = (relais.verifying_key().to_bytes(), fox.verifying_key().to_bytes());
        let temps = |auteur: &SigningKey, ms: u64, serie: u64| {
            let corps = postcard::to_allocvec(&ms).unwrap();
            let scelle = depot::sceller(&depot::cle(depot::TEMPS, &pk), auteur, depot::TEMPS, serie, serie + 86_400, corps).unwrap();
            let ev = depot::evenement(&depot::cle_nostr(depot::TEMPS, &auteur.to_bytes()), &depot::adresse(depot::TEMPS, &pk), &scelle, serie, serie + 86_400);
            serde_json::to_string(&ev).unwrap()
        };
        let lu = |s: &mut Store, now: u64| {
            s.lire_de(depot::TEMPS, &pk, &rk, now, false).map(|c| postcard::from_bytes::<u64>(&c).unwrap())
        };
        let mut s = Store::open(dir.clone());
        assert_eq!(lu(&mut s, T0), None);
        assert!(s.pose_relais(&temps(&relais, 20 * 60_000, T0), T0));
        assert_eq!(lu(&mut s, T0), Some(20 * 60_000));
        // Le compte se range mille minutes à la même adresse : gardé (c'est sa part), jamais lu.
        assert_eq!(s.put("Fox", &pk, &temps(&fox, 1000 * 60_000, T0 + 1), [1; 8], T0 + 1), Ok(Pose::Garde));
        assert_eq!(lu(&mut s, T0 + 1), Some(20 * 60_000));
        // Une tranche de plus : l'objet du relais est remplacé, pas ajouté, et il ne compte
        // dans la part d'aucun compte.
        let (n, _) = s.place();
        assert!(s.pose_relais(&temps(&relais, 30 * 60_000, T0 + 2), T0 + 2));
        assert_eq!(s.place().0, n);
        assert_eq!(s.du_compte("fox").0, 1);
        // Rouvert (le relais redémarre) : toujours là, et il part chez les gardiens du dehors.
        let mut s = Store::open(dir.clone());
        assert_eq!(lu(&mut s, T0 + 3), Some(30 * 60_000));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn an_account_stores_its_skin_and_the_old_one_is_replaced() {
        let dir = dossier("skin");
        let fox = SigningKey::from_bytes(&[1; 32]);
        let pk = fox.verifying_key().to_bytes();
        let mut s = Store::open(dir.clone());
        assert_eq!(s.put("Fox", &pk, &skin_de(&fox, b"premier", T0), [1; 8], T0), Ok(Pose::Garde));
        assert_eq!(s.lire(depot::SKIN, &pk, T0).as_deref(), Some(b"premier".as_slice()));
        let (n, octets) = s.place();
        // Le nouveau skin prend la place de l'ancien : toujours un seul objet, pas plus gros.
        assert_eq!(s.put("fox", &pk, &skin_de(&fox, b"second", T0 + 5), [2; 8], T0 + 5), Ok(Pose::Garde));
        assert_eq!(s.place(), (n, octets));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        assert_eq!(s.lire(depot::SKIN, &pk, T0 + 5).as_deref(), Some(b"second".as_slice()));
        // Une version plus ancienne ne revient pas.
        assert!(s.put("Fox", &pk, &skin_de(&fox, b"premier", T0), [1; 8], T0 + 6).is_err());
        // Rouvert : tout est là.
        let mut s = Store::open(dir.clone());
        assert_eq!(s.lire(depot::SKIN, &pk, T0 + 6).as_deref(), Some(b"second".as_slice()));
        // Périmé : il n'est plus rendu, puis il est effacé du disque.
        let tard = T0 + 86_400 * 31;
        assert!(s.lire(depot::SKIN, &pk, tard).is_none());
        assert_eq!(s.sweep(tard), 1);
        assert_eq!(s.place(), (0, 0));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nobody_stores_at_someone_elses_place_nor_more_than_his_share() {
        let dir = dossier("places");
        let (fox, voleur) = (SigningKey::from_bytes(&[1; 32]), SigningKey::from_bytes(&[2; 32]));
        let (pk, pkv) = (fox.verifying_key().to_bytes(), voleur.verifying_key().to_bytes());
        let mut s = Store::open(dir.clone());
        s.put("Fox", &pk, &skin_de(&fox, b"vrai", T0), [0; 8], T0).unwrap();
        // Le voleur écrit un « skin de Fox » signé par lui, à l'adresse de Fox : le relais le
        // garde comme un objet quelconque du voleur (une autre place), et ne le rend jamais
        // comme le skin de Fox.
        let scelle = depot::sceller(&depot::cle(depot::SKIN, &pk), &voleur, depot::SKIN, T0 + 9, T0 + 9999, b"faux".to_vec()).unwrap();
        let ev = depot::evenement(&depot::cle_nostr(depot::SKIN, &voleur.to_bytes()), &depot::adresse(depot::SKIN, &pk), &scelle, T0 + 9, T0 + 9999);
        assert_eq!(s.put("Voleur", &pkv, &serde_json::to_string(&ev).unwrap(), [0; 8], T0 + 9), Ok(Pose::Garde));
        assert_eq!(s.lire(depot::SKIN, &pk, T0 + 10).as_deref(), Some(b"vrai".as_slice()));
        // À sa propre adresse publique, un compte ne pose que ce qu'il a signé lui-même.
        let scelle = depot::sceller(&depot::cle(depot::SKIN, &pkv), &fox, depot::SKIN, T0, T0 + 9999, b"x".to_vec()).unwrap();
        let ev = depot::evenement(&depot::cle_nostr(depot::SKIN, &voleur.to_bytes()), &depot::adresse(depot::SKIN, &pkv), &scelle, T0, T0 + 9999);
        assert!(s.put("Voleur", &pkv, &serde_json::to_string(&ev).unwrap(), [0; 8], T0).is_err());
        // Du texte, un événement d'une autre forme, des dates folles : refusés.
        assert!(s.put("Voleur", &pkv, "bonjour", [0; 8], T0).is_err());
        let loin = skin_de(&voleur, b"x", T0 + 86_400 * 800);
        assert!(s.put("Voleur", &pkv, &loin, [0; 8], T0).is_err());
        // Pas plus que sa part : au-delà de `PAR_COMPTE` objets, c'est non.
        for i in 0..PAR_COMPTE as u8 {
            let k = depot::cle(depot::SECOURS, &[i]);
            let scelle = depot::sceller(&k, &voleur, depot::SECOURS, T0, T0 + 9999, vec![i]).unwrap();
            let ev = depot::evenement(&depot::cle_nostr(depot::SECOURS, &[i]), &depot::adresse(depot::SECOURS, &[i]), &scelle, T0, T0 + 9999);
            let r = s.put("Voleur", &pkv, &serde_json::to_string(&ev).unwrap(), [0; 8], T0);
            assert_eq!(r.is_ok(), (i as usize) < PAR_COMPTE - 1, "{i}");
        }
        // Il efface ce qui est à lui, pas ce qui est à Fox.
        assert!(!s.forget("Voleur", &depot::adresse(depot::SKIN, &pkv)));
        assert!(s.forget("Voleur", &depot::adresse(depot::SKIN, &pk)));
        assert_eq!(s.lire(depot::SKIN, &pk, T0 + 10).as_deref(), Some(b"vrai".as_slice()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn point(url: &str, groupe: &'static str) -> Point {
        Point { url: Box::leak(url.to_string().into_boxed_str()), pays: "", groupe }
    }

    fn tourne(s: &mut Store, now: u64) -> usize {
        let taches = s.travail(now);
        let n = taches.len();
        for t in taches {
            for r in fais(t) {
                s.rendu(now, r);
            }
        }
        n
    }

    /// De bout en bout avec de faux gardiens : le skin posé sur un relais est déposé dehors,
    /// relu, suivi ; un second relais qui ne connaît rien le retrouve par ces gardiens ; un
    /// gardien qui perd ce qu'on lui confie est vu, et passe derrière.
    ///
    /// (v493) « 2 suffit (pour les joueurs aussi) ; si une sauvegarde tombe tu recopies sur un
    /// autre serveur directement » (Viendax, 12 décembre 2026) : deux copies, pas plus ; un
    /// gardien qui refuse, ou qui ne rend plus l'objet (à l'échéance, ou à la veille), est
    /// remplacé aussitôt par un autre ; celui qui l'a déjà ne le reçoit pas une seconde fois.
    #[test]
    fn a_skin_stored_on_one_relay_is_found_from_another_through_outside_keepers() {
        let (bon, oublieux, autre, ferme, secours) = (
            ws::faux::lance(),
            ws::faux::lance(),
            ws::faux::lance(),
            ws::faux::lance(),
            ws::faux::lance(),
        );
        ferme.etat.lock().unwrap().refuse = Some("blocked: not on white-list".into());
        let points = vec![
            point(&bon.url, "a"),
            point(&oublieux.url, "b"),
            point(&autre.url, "e"),
            point(&ferme.url, "c"),
            point(&secours.url, "d"),
        ];
        let fox = SigningKey::from_bytes(&[1; 32]);
        let pk = fox.verifying_key().to_bytes();
        let (d1, d2) = (dossier("relais1"), dossier("relais2"));
        let mut r1 = Store::open(d1.clone());
        r1.set_points(points.clone());
        // Sans permission d'aller dehors : rien ne sort.
        r1.put("Fox", &pk, &skin_de(&fox, b"mon skin", T0), [7; 8], T0).unwrap();
        assert_eq!(tourne(&mut r1, T0), 0);
        assert_eq!(bon.etat.lock().unwrap().depots, 0);
        r1.set_dehors(true);
        assert_eq!(tourne(&mut r1, T0 + 1), 1);
        // (v511) Posé et relu chez trois gardiens, pas plus : les autres n'ont rien reçu.
        for g in [&bon, &oublieux, &autre] {
            assert_eq!(g.etat.lock().unwrap().gardes.len(), 1);
        }
        assert_eq!(r1.jauge(&bon.url).depot.essais(), 1.0);
        assert_eq!(
            ferme.etat.lock().unwrap().depots + secours.etat.lock().unwrap().depots,
            0
        );
        assert_eq!(r1.suivis.len(), depot::COPIES_MIN);
        // Le même contenu redonné le lendemain : rien n'est refait (ni ici, ni dehors).
        assert_eq!(r1.put("Fox", &pk, &skin_de(&fox, b"mon skin", T0 + 86_400), [7; 8], T0 + 86_400), Ok(Pose::Inchange));
        assert_eq!(tourne(&mut r1, T0 + 100), 0);
        // Ce que voient les gardiens : une adresse, du base64 d'une taille ronde. Pas le skin.
        let vu = serde_json::to_string(&bon.etat.lock().unwrap().gardes.values().next().unwrap().clone()).unwrap();
        assert!(!vu.contains("mon skin") && !vu.contains("Fox") && !vu.contains(&crypto::hex(&pk)));

        // Un autre relais, vide, qui préfère d'autres gardiens (les copies sont chez ses
        // derniers) : on lui demande le skin de Fox (il connaît sa clé publique).
        let mut r2 = Store::open(d2.clone());
        r2.set_points(points.iter().rev().cloned().collect());
        r2.set_dehors(true);
        assert!(r2.lire(depot::SKIN, &pk, T0 + 200).is_none());
        // La recherche est partie ; la même demande aussitôt n'en relance pas une autre.
        assert!(r2.lire(depot::SKIN, &pk, T0 + 201).is_none());
        assert_eq!(tourne(&mut r2, T0 + 202), 1);
        assert_eq!(tourne(&mut r2, T0 + 203), 0);
        assert_eq!(r2.lire(depot::SKIN, &pk, T0 + 204).as_deref(), Some(b"mon skin".as_slice()));
        // Un inconnu a posé du bruit plus récent à la même adresse chez un gardien : le vrai
        // skin reste celui qu'on lit.
        let bruit = depot::evenement(&nostr::Key::derived(b"vandale"), &depot::adresse(depot::SKIN, &pk), &[0u8; 1024], T0 + 150, T0 + 99_999);
        bon.etat.lock().unwrap().gardes.insert((bruit.pubkey.clone(), crypto::hex(&depot::adresse(depot::SKIN, &pk))), bruit);
        let mut r3 = Store::open(dossier("relais3"));
        r3.set_points(points.clone());
        r3.set_dehors(true);
        r3.lire(depot::SKIN, &pk, T0 + 300);
        tourne(&mut r3, T0 + 301);
        assert_eq!(r3.lire(depot::SKIN, &pk, T0 + 302).as_deref(), Some(b"mon skin".as_slice()));

        // Une heure après : le relais revient voir chacun (leur échéance d'une heure). L'un a
        // tout oublié.
        oublieux.etat.lock().unwrap().gardes.clear();
        let apres = T0 + 1 + 3_600;
        assert_eq!(tourne(&mut r1, apres), 3);
        assert!(r1.jauge(&bon.url).tenu[0].bornes().1 > 0.99);
        assert!(r1.jauge(&oublieux.url).tenu[0].bornes().1 < 0.9);
        assert_eq!(r1.suivis.len(), 2);
        assert!(r1.suivis.iter().all(|s| s.echeance == 1));
        // (v493) Recopié aussitôt chez un autre : le premier essayé refuse (c'est compté), le
        // suivant le prend. Ceux qui l'ont toujours ne le reçoivent pas une seconde fois, et
        // celui qui vient de le perdre ne le reprend pas.
        let (depots_bon, depots_autre, depots_oublieux) = (
            bon.etat.lock().unwrap().depots,
            autre.etat.lock().unwrap().depots,
            oublieux.etat.lock().unwrap().depots,
        );
        assert_eq!(tourne(&mut r1, apres + 5), 1);
        assert!(r1.jauge(&ferme.url).depot.bornes().1 < 0.9);
        assert_eq!(r1.suivis.len(), 2, "refusé : toujours deux copies");
        assert_eq!(tourne(&mut r1, apres + 10), 1);
        assert_eq!(secours.etat.lock().unwrap().gardes.len(), 1);
        assert_eq!(r1.suivis.len(), 3);
        assert_eq!(bon.etat.lock().unwrap().depots, depots_bon);
        assert_eq!(autre.etat.lock().unwrap().depots, depots_autre);
        assert_eq!(oublieux.etat.lock().unwrap().depots, depots_oublieux);
        assert_eq!(
            tourne(&mut r1, apres + 15),
            0,
            "trois copies : plus rien à faire"
        );
        // La veille : six heures après, ce que garde chaque gardien lui est redemandé, un
        // gardien par tour (le nouveau est revu par son échéance d'une heure). Tout y est.
        let veille = apres + 10 + depot::VEILLE_S;
        let mut n = 0;
        for i in 0..6 {
            n += tourne(&mut r1, veille + 5 * i);
        }
        assert_eq!(n, 3, "l'échéance du nouveau (qui le revoit), et la veille des deux autres");
        assert_eq!(tourne(&mut r1, veille + 30), 0);
        assert_eq!(r1.suivis.len(), 3);
        // Un gardien injoignable à la veille : on ne sait pas, rien n'est refait ; trois
        // veilles de suite, ce qu'il gardait est recopié ailleurs.
        let muet = secours.url.clone();
        let objets: Vec<([u8; 32], String, bool)> = r1
            .suivis
            .iter()
            .filter(|s| s.url == muet)
            .map(|s| (s.adresse, s.id.clone(), false))
            .collect();
        for n in 1..=MUET_MAX {
            r1.rendu(
                veille + 40,
                Rendu::Veille {
                    url: muet.clone(),
                    objets: objets.clone(),
                    joint: false,
                },
            );
            assert_eq!(
                r1.suivis.iter().filter(|s| s.url == muet).count(),
                usize::from(n < MUET_MAX),
                "veille {n}"
            );
        }
        assert_eq!(r1.suivis.len(), 2);
        // (Recopié chez celui qui l'avait perdu il y a plus d'un jour, ou chez un autre : ici
        // tous les autres l'ont perdu ou refusé depuis peu ; le premier d'entre eux est repris.)
        assert_eq!(tourne(&mut r1, veille + 45), 1);
        // Sept jours après le dépôt : redéposé de lui-même, y compris chez celui qui avait perdu.
        r1.suivis.clear();
        r1.perdus.clear();
        assert!(tourne(&mut r1, veille + 50 + depot::REFAIRE_S) >= 1);
        assert_eq!(oublieux.etat.lock().unwrap().gardes.len(), 1);
        // Le carnet survit à un redémarrage.
        r1.sauve();
        let r1 = Store::open(d1.clone());
        assert!(r1.jauge(&bon.url).depot.essais() > 1.9);
        assert!(!r1.suivis.is_empty());
        for d in [d1, d2] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    /// (v511) La liste des mondes publics d'un relais et les copies des cartes certifiées
    /// (`Store::pose_pour_tous`) : cinq copies (`stockes::COPIES_LISTES`), revues et recopiées
    /// comme les objets des comptes ; la version suivante remplace la précédente chez les mêmes
    /// gardiens. Un objet d'un compte, lui, n'en a que trois.
    #[test]
    fn a_list_for_all_relays_keeps_five_copies_and_is_copied_again_when_one_is_lost() {
        let faux: Vec<ws::faux::Faux> = (0..7).map(|_| ws::faux::lance()).collect();
        let groupes = ["a", "b", "c", "d", "e", "f", "g"];
        let points: Vec<Point> = faux.iter().zip(groupes).map(|(f, g)| point(&f.url, g)).collect();
        let dir = dossier("pour-tous");
        let mut r = Store::open(dir.clone());
        r.set_points(points);
        r.set_dehors(true);
        let relais = SigningKey::from_bytes(&[5; 32]);
        let seed = relais.to_bytes();
        let liste = |n: u8, quand: u64| {
            let a = crate::annuaire::Annuaire {
                home: [9; 32],
                node: [8; 32],
                name: format!("Relais {n}"),
                saved: quand,
                mondes: Vec::new(),
            };
            crate::annuaire::sceller(&relais, &seed, &a, quand).unwrap()
        };
        let (adresse, _, v1) = liste(1, T0);
        assert!(r.pose_pour_tous(&v1, T0));
        assert_eq!(tourne(&mut r, T0), 1);
        let chez = |r: &Store| r.suivis.iter().filter(|s| s.adresse == adresse).count();
        assert_eq!(chez(&r), crate::stockes::COPIES_LISTES);
        assert_eq!(faux.iter().filter(|f| !f.etat.lock().unwrap().gardes.is_empty()).count(), 5);
        // Un gardien la perd : vu à son échéance, recopiée chez un autre (le sixième).
        let perdant = r.suivis.iter().find(|s| s.adresse == adresse).unwrap().url.clone();
        faux.iter().find(|f| f.url == perdant).unwrap().etat.lock().unwrap().gardes.clear();
        let apres = T0 + 3_600;
        assert_eq!(tourne(&mut r, apres), 5);
        assert_eq!(chez(&r), 4);
        assert_eq!(tourne(&mut r, apres + 5), 1);
        assert_eq!(chez(&r), 5);
        assert!(!r.suivis.iter().any(|s| s.adresse == adresse && s.url == perdant));
        assert_eq!(tourne(&mut r, apres + 10), 0);
        // La version suivante remplace la précédente, chez les mêmes gardiens (rien de plus).
        let (_, _, v2) = liste(2, apres + 20);
        let id2 = serde_json::from_str::<nostr::Event>(&v2).unwrap().id;
        assert!(r.pose_pour_tous(&v2, apres + 20));
        assert_eq!(tourne(&mut r, apres + 20), 1);
        assert_eq!(chez(&r), 5);
        let avec: Vec<&ws::faux::Faux> = faux.iter().filter(|f| !f.etat.lock().unwrap().gardes.is_empty()).collect();
        assert_eq!(avec.len(), 5, "les mêmes cinq : la v2 y remplace la v1");
        assert!(avec.iter().all(|f| f.etat.lock().unwrap().gardes.values().all(|e| e.id == id2)));
        // Un objet d'un compte, lui, en a trois.
        let fox = SigningKey::from_bytes(&[1; 32]);
        let pk = fox.verifying_key().to_bytes();
        r.put("Fox", &pk, &skin_de(&fox, b"skin", apres + 30), [1; 8], apres + 30).unwrap();
        assert_eq!(tourne(&mut r, apres + 30), 1);
        let skin = depot::adresse(depot::SKIN, &pk);
        assert_eq!(r.suivis.iter().filter(|s| s.adresse == skin).count(), depot::COPIES_MIN);
        let _ = std::fs::remove_dir_all(dir);
    }

    /// (Secours) Le déposant fait effacer son objet : sa demande part chez les gardiens. Celui
    /// qui la suit l'efface ; celui qui ne la suit pas la garde à côté de l'objet. Un autre
    /// relais qui va chercher l'objet trouve la demande avec lui, et ne le reprend pas. Une
    /// demande signée par un autre que le déposant n'efface rien dehors.
    #[test]
    fn an_object_its_depositor_deleted_is_not_taken_back_even_from_a_keeper_that_ignored_it() {
        let (suit, sourd) = (ws::faux::lance(), ws::faux::lance());
        sourd.etat.lock().unwrap().sourd = true;
        let points = vec![point(&suit.url, "a"), point(&sourd.url, "b")];
        let fox = SigningKey::from_bytes(&[3; 32]);
        let pk = fox.verifying_key().to_bytes();
        let secret = [5u8; 32];
        let adresse = depot::adresse(depot::SECOURS, &secret);
        let cle = depot::cle(depot::SECOURS, &secret);
        let nostr_fox = depot::cle_nostr(depot::SECOURS, &fox.to_bytes());
        let objet = |serie: u64| {
            let scelle = depot::sceller(&cle, &fox, depot::SECOURS, serie, serie + 86_400 * 30, b"sauvegarde".to_vec()).unwrap();
            serde_json::to_string(&depot::evenement(&nostr_fox, &adresse, &scelle, serie, serie + 86_400 * 30)).unwrap()
        };
        let (d1, d2, d3) = (dossier("efface1"), dossier("efface2"), dossier("efface3"));
        let mut r1 = Store::open(d1.clone());
        r1.set_points(points.clone());
        r1.set_dehors(true);
        r1.put("Fox", &pk, &objet(T0), [1; 8], T0).unwrap();
        tourne(&mut r1, T0 + 1);
        assert_eq!(suit.etat.lock().unwrap().gardes.len(), 1);
        assert_eq!(sourd.etat.lock().unwrap().gardes.len(), 1);
        // Une demande d'un autre (un vandale qui connaît l'adresse) : effacé d'ici, rien dehors.
        let mut r9 = Store::open(dossier("efface9"));
        r9.set_points(points.clone());
        r9.set_dehors(true);
        r9.put("Fox", &pk, &objet(T0), [1; 8], T0).unwrap();
        let faux = nostr::deletion(&nostr::Key::derived(b"vandale"), T0 + 5, &[crypto::hex(&adresse)]);
        assert!(r9.efface("Fox", &adresse, &serde_json::to_string(&faux).unwrap(), T0 + 5));
        assert!(r9.a_effacer.is_empty() && r9.effaces.is_empty());
        // La vraie demande, signée par la clé qui a signé l'objet.
        let vraie = nostr::deletion(&nostr_fox, T0 + 10, &[crypto::hex(&adresse)]);
        assert!(r1.efface("Fox", &adresse, &serde_json::to_string(&vraie).unwrap(), T0 + 10));
        assert!(r1.get(&adresse, T0 + 10).is_empty());
        tourne(&mut r1, T0 + 11);
        assert!(suit.etat.lock().unwrap().gardes.is_empty(), "le gardien qui suit l'a effacé");
        assert_eq!(sourd.etat.lock().unwrap().gardes.len(), 2, "l'autre garde l'objet et la demande");
        // Le relais qui l'a effacé ne le reprend plus, ni ne le reprend d'un compte.
        assert_eq!(r1.put("Fox", &pk, &objet(T0), [1; 8], T0 + 12), Err("Dépôt refusé : cet objet a été effacé par son déposant."));
        // Un autre relais qui n'a rien vu : il va chercher, trouve l'objet et la demande, et
        // ne garde rien.
        let mut r2 = Store::open(d2.clone());
        r2.set_points(points.clone());
        r2.set_dehors(true);
        assert!(r2.get(&adresse, T0 + 20).is_empty());
        tourne(&mut r2, T0 + 21);
        assert!(r2.get(&adresse, T0 + 22).is_empty(), "objet effacé : pas repris");
        assert_eq!(r2.effaces.len(), 1);
        // Une nouvelle version, après la demande, se range et se lit partout (rien n'est
        // bloqué pour de bon).
        r1.put("Fox", &pk, &objet(T0 + 30), [2; 8], T0 + 30).unwrap();
        tourne(&mut r1, T0 + 31);
        let mut r3 = Store::open(d3.clone());
        r3.set_points(points);
        r3.set_dehors(true);
        r3.get(&adresse, T0 + 40);
        tourne(&mut r3, T0 + 41);
        assert_eq!(r3.get(&adresse, T0 + 42).len(), 1);
        // Retenu après un redémarrage.
        assert_eq!(Store::open(d2.clone()).effaces.len(), 1);
        for d in [d1, d2, d3] {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}
