//! (v446) La file commune des parties FPS : « trouve la solution ultime pour ça, où tout le
//! monde se voit sans IP exposée, par nos méthodes de stockage » (Viendax, 5 décembre).
//!
//! Depuis la v427 chaque PC est son propre relais, et la recherche d'une partie
//! (`Request::Search`) ne regardait que les parties de ce relais : deux joueurs sur deux PC ne
//! tombaient jamais l'un sur l'autre.
//!
//! **Ce qui est posé.** Un relais dont une partie FPS attend des joueurs pose au dépôt un avis
//! (`depot::ATTENTE`) à une adresse tirée de la signature de la carte : sa clé, son nœud, la
//! partie, combien attendent, depuis quand. Signé par lui, il vit cinq minutes et il est refait
//! tant que la partie attend ; quand elle commence ou se ferme, un avis « plus personne
//! n'attend » le remplace. Rien sur les joueurs : ni pseudo, ni adresse.
//!
//! **Chez quels gardiens.** Les mêmes pour tous : ceux que désigne l'adresse de la carte
//! (`gardiens_de`), pas ceux que chaque relais préfère. Deux relais qui ne se connaissent pas
//! posent et lisent donc au même endroit.
//!
//! **Qui garde sa place.** Tous les relais lisent les mêmes avis et décident pareil
//! (`depot::Avis::rang`) : la partie où un lobby joue ensemble, puis la plus ancienne, garde
//! sa place. Les joueurs seuls des autres parties y sont envoyés (`Response::SearchElsewhere`,
//! poussé). L'ordre ne dépend que de ce que disent les avis et ne change pas pendant que des
//! joueurs se déplacent : personne ne tourne en rond.
//!
//! **Jamais sur la foi d'un avis seul.** N'importe qui peut écrire un avis chez les gardiens
//! (il suffit de connaître la carte). Avant d'envoyer un joueur, ce relais demande donc au
//! relais de l'avis, par un tunnel, si sa partie attend toujours (`Request::WaitingRoom`,
//! `sonde`). Pas de réponse, ou « non » : personne ne bouge, et ce relais-là n'est plus
//! demandé pendant un moment. Un faux avis ne fait donc perdre à aucun joueur sa place.
//!
//! **Comment on y entre.** Le jeu passe sur ce relais en visiteur (`Request::VisitorLogin`,
//! `VisitorProve`) : son compte se prouve par sa clé, liée au relais à qui il parle. Aucun mot
//! de passe, aucune preuve de mot de passe et aucun coffre ne partent vers un relais que la
//! file a choisi. Les joueurs qu'il a signalés le suivent sans que ce relais en ait la liste :
//! une empreinte courte chacun, tirée du défi de cette entrée (`proto::avoid_mark`). La partie
//! applique ses règles (personne qu'il a signalé ou qui l'a signalé, confiance proche, place
//! libre) ; refusé, il rentre chercher sur son relais et le lui dit (`Request::VisitFailed`) :
//! ce relais-là ne lui est plus proposé pendant dix minutes. Un visiteur ne peut que jouer sa
//! partie (`visitor_may`).
//!
//! **Ce que voient les autres.** Les gardiens : une adresse et du bruit. Les relais : la clé
//! et le nœud d'un relais qui attend sur une carte, ce que sa liste de parties dit déjà à tout
//! relais. Les joueurs : rien de plus, et jamais une adresse IP (tout passe par les tunnels,
//! comme pour les parties des autres relais).

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use ed25519_dalek::SigningKey;
use minelib_net::depot as d;
use minelib_net::proto::{self, Request, Response};
use minelib_net::{nostr, transport};

use crate::{unix_now, State};

/// Le fil regarde ce qu'il y a à faire tous les…
const TOUR: Duration = if cfg!(test) { Duration::from_millis(100) } else { Duration::from_millis(250) };
/// Tant qu'une partie attend ici, les avis des autres sont relus tous les… (puis moins
/// souvent quand elle attend depuis longtemps).
const LIRE_S: u64 = if cfg!(test) { 1 } else { 10 };
const LIRE_LENT_S: u64 = if cfg!(test) { 1 } else { 30 };
const LENT_APRES_S: u64 = 120;
/// Au plus un avis posé par carte toutes les… (une partie qui se remplit ne pose pas un avis
/// par joueur ; au pire 240 par heure et par gardien, le débit du reste du dépôt).
const POSER_ECART_S: u64 = if cfg!(test) { 1 } else { 15 };
/// Un avis est posé chez les `GARDIENS_POSE` premiers gardiens de son adresse (`gardiens_de`)
/// qui ont encore du débit, parmi les `GARDIENS_LUS` premiers ; il est lu chez ces
/// `GARDIENS_LUS`-là (pour la liste des cartes, où il ne s'agit que de montrer un nombre :
/// chez les `GARDIENS_LISTE` premiers).
const GARDIENS_POSE: usize = 4;
const GARDIENS_LUS: usize = 6;
const GARDIENS_LISTE: usize = 3;
/// Après un essai où aucun gardien n'a répondu (pas de réseau), le suivant attend… : sans
/// cela le tour suivant recommençait aussitôt, quatre fois par seconde.
const RATE_ECART_S: u64 = if cfg!(test) { 1 } else { 10 };
/// La lecture n'attend pas un gardien lent : dès que deux gardiens de chaque carte ont fini,
/// une demi-seconde de plus pour les autres ; et jamais plus de…
const LECTURE_MAX: Duration = Duration::from_secs(8);
const LECTURE_GRACE: Duration = Duration::from_millis(500);
/// Une partie d'ici ne redemande pas à d'autres relais si la leur attend avant… ; au plus
/// tant de relais demandés à la fois ; la réponse est attendue au plus…
const SONDE_ECART_S: u64 = if cfg!(test) { 1 } else { 5 };
const SONDES: usize = 4;
const SONDE_MAX: Duration = Duration::from_secs(8);
/// Un relais qui n'a pas répondu n'est plus demandé pendant… (doublé à chaque fois, jusqu'à
/// une heure).
const SOURD_S: u64 = if cfg!(test) { 2 } else { 120 };
const SOURD_MAX_S: u64 = 3600;
/// Tant qu'un joueur regarde la liste des cartes, les avis de toutes ses cartes sont relus
/// tous les… ; il ne la regarde plus quand il ne l'a pas redemandée depuis…
const REGARDE_S: u64 = if cfg!(test) { 1 } else { 30 };
const REGARDE_OUBLI_S: u64 = if cfg!(test) { 3 } else { 45 };
/// Au plus tant de cartes lues d'un coup.
const CARTES_MAX: usize = 64;
/// Le nombre de joueurs qui attendent ailleurs n'est montré que lu il y a moins de…
const MONTRE_S: u64 = 90;
/// Un avis lu il y a plus longtemps ne décide plus d'un départ.
const FRAIS_S: u64 = if cfg!(test) { 5 } else { 45 };
/// Un joueur à qui on vient de dire d'aller ailleurs n'est pas relancé avant…
const RELANCE_S: u64 = if cfg!(test) { 2 } else { 20 };
/// Un jeu peut dire « cette partie ne m'a pas pris » (`Request::VisitFailed`) au plus… après
/// y avoir été envoyé.
const REVENU_S: u64 = 300;
/// Ce relais-là ne lui est alors plus proposé pendant…
const REFUS_S: u64 = if cfg!(test) { 3 } else { 600 };
/// Au plus tant d'avis gardés par carte (les mieux placés).
const AVIS_MAX: usize = 32;
/// Un pseudo de visiteur demandé aux autres relais ne l'est pas de nouveau avant… ; un pseudo
/// qu'un autre relais porte avec une autre clé est refusé pendant…
const VISITEUR_CONNU_S: u64 = 3600;
const VISITEUR_PRIS_S: u64 = 86_400;

/// Un avis d'un autre relais, lu au dépôt.
#[derive(Clone, Debug)]
struct Vu {
    avis: d::Avis,
    /// Signé par la clé de signature que ce relais a donnée à celui-ci (relais fédérés).
    verifie: bool,
    serie: u64,
}

#[derive(Default)]
pub struct Attente {
    /// Parties FPS en attente ici : l'heure où elles ont été ouvertes (secondes).
    ouvertes: HashMap<u64, u64>,
    /// Avis posés : carte → (ce qu'il dit, quand).
    pub(crate) poses: HashMap<[u8; 32], (d::Avis, u64)>,
    /// Avis des autres relais : carte → (lus quand, les avis).
    vus: HashMap<[u8; 32], (u64, Vec<Vu>)>,
    lu: u64,
    en_cours: bool,
    /// Des avis sont en train d'être posés (sur leur fil : un gardien lent ne retient ni la
    /// lecture des avis des autres, ni un départ).
    pose_en_cours: bool,
    /// La dernière fois qu'aucun gardien n'a pris un avis, ou n'a fini de répondre à une
    /// lecture (pas de réseau, gardiens muets) : pas de nouvel essai avant `RATE_ECART_S`.
    pose_ratee: u64,
    lecture_ratee: u64,
    /// Une recherche vient d'ouvrir une partie ici : lire sans attendre.
    presse: bool,
    /// Les cartes qu'un joueur regarde (la liste des cartes FPS), quand il les a demandées, et
    /// quand leurs avis ont été relus pour lui.
    voulu: Vec<[u8; 32]>,
    voulu_quand: u64,
    lu_liste: u64,
    /// Joueurs envoyés ailleurs : pseudo → (relais, quand).
    pub(crate) envoyes: HashMap<String, ([u8; 32], u64)>,
    /// (pseudo, relais) → jusqu'à quand ce relais ne lui est plus proposé.
    pub(crate) refus: HashMap<(String, [u8; 32]), u64>,
    /// Visiteurs dont le pseudo a été demandé aux autres relais, sans qu'aucun le porte avec
    /// une autre clé : pseudo → (clé, quand).
    visiteurs: HashMap<String, ([u8; 32], u64)>,
    /// Visiteurs dont un autre relais porte le pseudo avec une autre clé : pseudo → (la clé
    /// refusée, quand).
    pris: HashMap<String, ([u8; 32], u64)>,
    /// Parties d'ici pour lesquelles on a demandé à d'autres relais si la leur attend : quand.
    sondes: HashMap<u64, u64>,
    /// Relais qui n'ont pas répondu, (clé, nœud) : jusqu'à quand on ne leur demande plus,
    /// combien de fois. Avec le nœud : un faux avis au nom d'un relais, avec un nœud inventé,
    /// ne fait pas taire le vrai.
    pub(crate) sourds: HashMap<([u8; 32], [u8; 32]), (u64, u32)>,
    /// Avis démentis par leur relais (« cette partie n'attend plus ») : (relais, partie) →
    /// série de l'avis. Un avis plus récent pour cette partie compte de nouveau.
    pub(crate) dementis: HashMap<([u8; 32], u64), u64>,
    /// (Essais) La version du jeu à partir de laquelle une partie entre dans la file, à la
    /// place de `proto::COMMON_QUEUE_SINCE` (les jeux des essais n'ont pas de version).
    pub(crate) depuis: Option<u32>,
}

impl Attente {
    /// La version du jeu à partir de laquelle une partie entre dans la file commune.
    fn depuis(&self) -> u32 {
        self.depuis.unwrap_or(proto::COMMON_QUEUE_SINCE)
    }

    /// Ce pseudo, avec cette clé, a-t-il été trouvé il y a peu chez un autre relais avec une
    /// autre clé (`verifie_pseudo`) ?
    pub(crate) fn pris(&self, pseudo: &str, key: &[u8; 32], now: u64) -> bool {
        self.pris
            .get(&pseudo.to_ascii_lowercase())
            .is_some_and(|(k, quand)| k == key && now.saturating_sub(*quand) < VISITEUR_PRIS_S)
    }

    /// Une partie FPS vient de s'ouvrir ici pour une recherche.
    pub(crate) fn ouverte(&mut self, room: u64, now: u64) {
        self.ouvertes.entry(room).or_insert(now);
        self.presse = true;
    }

    /// `pseudo` cherche une partie ici : les avis des autres relais sont relus sans attendre.
    /// (S'il revient d'une partie d'un autre relais où il a joué, ou qu'il a quittée de
    /// lui-même, rien n'est retenu contre ce relais : il peut y être envoyé de nouveau.)
    pub(crate) fn cherche(&mut self, pseudo: &str, _now: u64) {
        self.envoyes.remove(&pseudo.to_ascii_lowercase());
        self.presse = true;
    }

    /// Le jeu de `pseudo` dit que la partie du relais `relais`, où on venait de l'envoyer, ne
    /// l'a pas pris (`Request::VisitFailed`) : ce relais-là ne lui est plus proposé pendant un
    /// moment. Seulement si c'est bien là qu'on l'avait envoyé, il y a peu.
    pub(crate) fn rate(&mut self, pseudo: &str, relais: [u8; 32], now: u64) {
        let p = pseudo.to_ascii_lowercase();
        if self.envoyes.get(&p).is_some_and(|(r, quand)| *r == relais && now.saturating_sub(*quand) < REVENU_S) {
            self.envoyes.remove(&p);
            self.refus.insert((p, relais), now + REFUS_S);
        }
    }

    /// Un joueur regarde la liste des cartes FPS : les avis d'attente de ces cartes sont relus
    /// bientôt, et tant qu'il la regarde.
    pub(crate) fn regarde(&mut self, cartes: &[[u8; 32]], now: u64) {
        self.voulu = cartes.iter().copied().take(CARTES_MAX).collect();
        self.voulu_quand = now;
    }

    /// Combien de joueurs attendent sur cette carte chez les autres relais (avis lus il y a
    /// peu), pour la liste des cartes. Seulement les avis signés par une clé que leur relais
    /// nous a donnée lui-même : n'importe qui peut écrire un avis, et un nombre inventé ne
    /// doit pas s'afficher (pour envoyer un joueur, l'avis d'un inconnu sert aussi : son
    /// relais confirme avant).
    pub(crate) fn ailleurs(&self, map_sig: &[u8; 32], now: u64) -> u32 {
        self.vus.get(map_sig).filter(|(lu, _)| now.saturating_sub(*lu) < MONTRE_S).map_or(0, |(_, l)| {
            l.iter().filter(|v| v.verifie && v.avis.created <= now).map(|v| u32::from(v.avis.waiting)).sum()
        })
    }
}

/// (v446) Ce qu'un visiteur peut demander : jouer sa partie FPS (messages de la partie, voix,
/// voie rapide, signalements, résultat), prendre la carte et les skins, montrer le sien (gardé
/// en mémoire le temps de sa visite), partir. Rien d'un compte (ce relais n'en garde pas pour
/// lui), ni mondes, ni amis, ni lobby, ni autre partie.
pub(crate) fn visitor_may(req: &Request) -> bool {
    matches!(
        req,
        Request::Ping
            | Request::Leave
            | Request::Famille { .. }
            | Request::ToHost { .. }
            | Request::ToPeer { .. }
            | Request::Broadcast { .. }
            | Request::Voice { .. }
            | Request::VoiceTo { .. }
            | Request::Rtt { .. }
            | Request::Echo { .. }
            | Request::RoomStarted { .. }
            | Request::RoomPaused { .. }
            | Request::SetBackup { .. }
            | Request::MatchResult { .. }
            | Request::Vote { .. }
            | Request::Spot { .. }
            | Request::Report { .. }
            | Request::Unreport { .. }
            | Request::MapReport
            | Request::FastWant { .. }
            | Request::FastBad { .. }
            | Request::TunnelWant { .. }
            | Request::TunnelBad { .. }
            | Request::TurnAt { .. }
            | Request::LinkTurn { .. }
            | Request::NetLog { .. }
            | Request::Maps
            | Request::MapGet { .. }
            | Request::MapGetPacked { .. }
            | Request::MapWhere { .. }
            | Request::SkinGet { .. }
            | Request::SkinPut { .. }
            | Request::DepotGet { .. }
    )
}

/// (v446) Le pseudo d'un visiteur qui vient d'entrer est demandé aux autres relais, comme à une
/// inscription (les pseudos sont uniques entre relais), mais sans le faire attendre : la
/// question prend jusqu'à six secondes quand un relais ne répond pas, et il entrerait six
/// secondes plus tard à chaque partie. Si un relais porte ce pseudo avec une autre clé, il
/// sort de la partie, sa connexion est fermée, et ce pseudo avec cette clé n'est plus reçu
/// pendant un jour. Personne ne le porte autrement : pas redemandé avant une heure.
pub(crate) fn verifie_pseudo(st: &mut State, id: u64, pseudo: &str, key: [u8; 32]) {
    let low = pseudo.to_ascii_lowercase();
    let now = unix_now();
    if st.attente.visiteurs.get(&low).is_some_and(|(k, quand)| *k == key && now.saturating_sub(*quand) < VISITEUR_CONNU_S) {
        return;
    }
    let Some(demande) = st.whois.lock().unwrap().clone() else {
        return;
    };
    let (me, pseudo) = (st.me.clone(), pseudo.to_string());
    let _ = std::thread::Builder::new().name("relais : pseudo d'un visiteur".into()).spawn(move || {
        let cles = demande(&pseudo);
        let Some(state) = me.upgrade() else {
            return;
        };
        let mut st = state.lock().unwrap();
        let now = unix_now();
        if !cles.iter().any(|k| *k != key) {
            st.attente.visiteurs.insert(low, (key, now));
            return;
        }
        st.attente.pris.insert(low, (key, now));
        st.attente.pris.retain(|_, (_, quand)| now.saturating_sub(*quand) < VISITEUR_PRIS_S);
        log::warn!("file commune : le visiteur « {pseudo} » porte le pseudo d'un autre compte (un autre relais le connaît avec une autre clé) : il sort");
        let la = st.conns.get(&id).is_some_and(|c| c.visitor && c.pseudo.as_deref().is_some_and(|p| p.eq_ignore_ascii_case(&pseudo)));
        if la {
            crate::leave_room(&mut st, id);
            if let Some(c) = st.conns.get(&id) {
                use transport::Sink;
                transport::push(
                    &c.tx,
                    &Response::Kicked {
                        reason: "Ce pseudo est celui d'un autre compte, sur un autre relais.".into(),
                    },
                );
                c.tx.put(transport::Inbound::Closed);
            }
        }
    });
}

/// (v446) Ce que ce relais répond à un autre qui demande si sa partie attend toujours
/// (`Request::WaitingRoom`) : ce que son avis dit, à l'instant. Rien si elle n'attend plus,
/// n'est pas sur cette carte, ou est pleine.
pub(crate) fn etat(st: &mut State, room: u64, map_sig: &[u8; 32], now: u64) -> Option<proto::Waiting> {
    mes_avis(st, now)
        .into_iter()
        .find(|(sig, a)| sig == map_sig && a.room == room)
        .map(|(_, a)| proto::Waiting {
            players: a.players,
            waiting: a.waiting,
            version: a.version,
            created: a.created,
            locked: a.locked,
            famille: a.famille,
        })
}

/// Les gardiens d'une adresse, dans un ordre que tous les relais calculent pareil (il ne
/// dépend que de l'adresse et des gardiens) : chaque relais pose et lit chez les premiers.
/// Avec ceux que chacun préfère (les mieux prouvés chez lui), deux relais pouvaient ne jamais
/// lire là où l'autre pose. D'une carte à l'autre ce ne sont pas les mêmes : la charge se
/// répartit.
fn gardiens_de(tous: &[String], adresse: &[u8; 32]) -> Vec<String> {
    use sha2::Digest;
    let mut v: Vec<([u8; 32], &String)> = tous
        .iter()
        .map(|u| {
            let mut h = sha2::Sha256::new();
            h.update(b"minelib/attente/gardiens/v1\0");
            h.update(adresse);
            h.update(u.as_bytes());
            (h.finalize().into(), u)
        })
        .collect();
    v.sort();
    v.into_iter().map(|(_, u)| u.clone()).collect()
}

/// Lit ces adresses chez ces gardiens (gardien → ses adresses), tous en même temps, sans
/// attendre un gardien lent : dès que `assez` gardiens de chaque adresse ont fini de répondre,
/// une demi-seconde de plus pour les autres. Rend, par adresse, ce qui a été lu et combien de
/// ses gardiens ont fini.
fn lire(plan: HashMap<String, Vec<[u8; 32]>>, assez: usize) -> HashMap<[u8; 32], (Vec<nostr::Event>, usize)> {
    let mut out: HashMap<[u8; 32], (Vec<nostr::Event>, usize)> = HashMap::new();
    let mut voulus: HashMap<[u8; 32], usize> = HashMap::new();
    for a in plan.values().flatten() {
        *voulus.entry(*a).or_default() += 1;
        out.entry(*a).or_default();
    }
    if plan.is_empty() {
        return out;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let mut restent = plan.len();
    for (url, adresses) in plan {
        let tx = tx.clone();
        std::thread::spawn(move || {
            let r = crate::depot::lire_chez_par(std::slice::from_ref(&url), &adresses);
            let _ = tx.send((adresses, r));
        });
    }
    drop(tx);
    let fin = Instant::now() + LECTURE_MAX;
    let mut grace: Option<Instant> = None;
    while restent > 0 {
        let limite = grace.map_or(fin, |g| g.min(fin));
        let Ok((adresses, r)) = rx.recv_timeout(limite.saturating_duration_since(Instant::now())) else {
            break;
        };
        restent -= 1;
        for (_, evs, fini) in r {
            for a in &adresses {
                let hex = minelib_net::crypto::hex(a);
                let e = out.entry(*a).or_default();
                e.0.extend(evs.iter().filter(|ev| ev.tags.iter().any(|t| t.len() >= 2 && t[0] == "d" && t[1] == hex)).cloned());
                e.1 += usize::from(fini);
            }
        }
        if grace.is_none() && voulus.iter().all(|(a, n)| out.get(a).is_some_and(|(_, finis)| *finis >= assez.min(*n))) {
            grace = Some(Instant::now() + LECTURE_GRACE);
        }
    }
    out
}

/// Demande à ces relais si leur partie attend toujours, tous en même temps : pour chacun, ce
/// qu'il a répondu (`None` : pas de réponse à temps).
fn sonder(sonde: &crate::WaitingFn, quoi: &[([u8; 32], d::Avis)]) -> Vec<Option<Option<proto::Waiting>>> {
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, (sig, a)) in quoi.iter().enumerate() {
        let (tx, f, sig, a) = (tx.clone(), sonde.clone(), *sig, a.clone());
        std::thread::spawn(move || {
            let _ = tx.send((i, f(a.node, a.home, a.room, sig)));
        });
    }
    drop(tx);
    let mut out = vec![None; quoi.len()];
    let fin = Instant::now() + SONDE_MAX;
    for _ in 0..quoi.len() {
        let Ok((i, r)) = rx.recv_timeout(fin.saturating_duration_since(Instant::now())) else {
            break;
        };
        out[i] = r;
    }
    out
}


/// Fil de la file commune : jamais verrou tenu pendant qu'il parle aux gardiens ou à un
/// autre relais.
pub(crate) fn fil(state: Weak<Mutex<State>>, coupe: Arc<AtomicBool>) {
    loop {
        std::thread::sleep(TOUR);
        if coupe.load(Ordering::Relaxed) {
            return;
        }
        let Some(state) = state.upgrade() else {
            return;
        };
        tour(&state);
    }
}

/// Les parties FPS qui attendent des joueurs ici, telles que leur avis les dit (carte, avis),
/// une par carte : la mieux placée. Seulement celles dont tous les joueurs ont un jeu qui
/// connaît la file commune.
fn mes_avis(st: &mut State, now: u64) -> Vec<([u8; 32], d::Avis)> {
    let (home, node, name) = (st.id.noise_public, st.fast.own_node().unwrap_or([0; 32]), st.cfg.name.clone());
    let ouvertes: Vec<u64> = st.rooms.iter().filter(|(_, r)| r.kind == 0 && !r.started).map(|(&rid, _)| rid).collect();
    st.attente.ouvertes.retain(|rid, _| ouvertes.contains(rid));
    st.attente.sondes.retain(|rid, _| ouvertes.contains(rid));
    let mut out: Vec<([u8; 32], d::Avis)> = Vec::new();
    for rid in ouvertes {
        let Some(r) = st.rooms.get(&rid) else { continue };
        if r.version < st.attente.depuis() || r.max_players == 0 || r.max_players > 255 || node == [0; 32] {
            continue;
        }
        let joueurs: Vec<u64> = r.everyone().collect();
        let attendus = joueurs.len() + r.reserved_count();
        if joueurs.is_empty() || attendus >= r.max_players as usize {
            continue;
        }
        // Un lobby y joue ensemble (ou ses places sont gardées) : elle ne se déplace pas.
        let locked = r.reserved_count() > 0 || joueurs.iter().any(|&m| crate::party_of(st, m).len() > 1);
        let created = *st.attente.ouvertes.entry(rid).or_insert(now);
        let a = d::Avis {
            home,
            node,
            name: name.clone(),
            room: rid,
            map: r.map.clone(),
            players: r.max_players as u8,
            waiting: attendus as u8,
            version: r.version,
            created,
            locked,
            famille: r.famille,
        };
        match out.iter_mut().find(|(s, _)| *s == r.map_sig) {
            Some((_, x)) if a.rang() < x.rang() => *x = a,
            Some(_) => {}
            None => out.push((r.map_sig, a)),
        }
    }
    out
}

/// Un départ possible : les joueurs seuls de la partie `room` d'ici, vers une de ces parties
/// d'autres relais (les mieux placées d'abord), si leur relais confirme qu'elles attendent.
struct Depart {
    sig: [u8; 32],
    room: u64,
    cibles: Vec<d::Avis>,
}

/// Un tour : ce qui a changé ici part se poser (sur son fil), les avis des autres sont relus
/// s'il est temps, et les joueurs seuls d'une partie d'ici moins bien placée sont envoyés là
/// où on les attend, une fois que ce relais-là a confirmé.
pub(crate) fn tour(state: &Mutex<State>) {
    let now = unix_now();
    // 1. Verrou tenu : quoi poser, quoi lire, chez qui.
    let (plan, sigs, attend) = {
        let mut st = state.lock().unwrap();
        if !st.depot.va_dehors() || st.attente.en_cours {
            return;
        }
        let mes = mes_avis(&mut st, now);
        let seed = st.id.sign_seed;
        let signer = SigningKey::from_bytes(&seed);
        let tous = st.depot.tous();
        // Ce qu'il faut poser : un avis neuf ou changé (pas plus d'un par carte toutes les
        // `POSER_ECART_S`), un avis qui va périmer, et « plus personne n'attend » pour une
        // carte dont la partie a commencé ou s'est fermée.
        let mut avis: Vec<([u8; 32], d::Avis)> = Vec::new();
        // (Pas pendant que les précédents se posent : un seul envoi à la fois. Ni juste après
        // un essai qu'aucun gardien n'a pris.)
        let pose_permise = !st.attente.pose_en_cours && now.saturating_sub(st.attente.pose_ratee) >= RATE_ECART_S;
        let a_voir: &[([u8; 32], d::Avis)] = if pose_permise { &mes } else { &[] };
        for (sig, a) in a_voir {
            let du = match st.attente.poses.get(sig) {
                None => true,
                Some((avant, quand)) => {
                    let age = now.saturating_sub(*quand);
                    (avant != a && age >= POSER_ECART_S) || age >= d::ATTENTE_REFAIRE_S
                }
            };
            if du {
                avis.push((*sig, a.clone()));
            }
        }
        let finis: Vec<[u8; 32]> = if pose_permise {
            st.attente.poses.iter().filter(|(sig, (a, _))| a.waiting > 0 && !mes.iter().any(|(s, _)| s == *sig)).map(|(s, _)| *s).collect()
        } else {
            Vec::new()
        };
        for sig in finis {
            if let Some((a, _)) = st.attente.poses.get(&sig) {
                avis.push((sig, d::Avis { waiting: 0, ..a.clone() }));
            }
        }
        let mut a_poser: Vec<([u8; 32], d::Avis, crate::stockes::Objet, Vec<String>)> = Vec::new();
        for (sig, a) in avis {
            let adresse = d::avis_adresse(&sig);
            let Some(ev) = d::avis_evenement(&signer, &seed, &sig, &a, now) else { continue };
            let Ok(json) = serde_json::to_string(&ev) else { continue };
            // Parmi les gardiens de cette adresse (ceux que tous lisent), d'abord ceux qui
            // tiennent le mieux chez nous (`tous` est dans cet ordre) : un gardien qui ne
            // répond plus ne prend pas la place d'un autre.
            let mut premiers: Vec<String> = gardiens_de(&tous, &adresse).into_iter().take(GARDIENS_LUS).collect();
            premiers.sort_by_key(|u| tous.iter().position(|t| t == u).unwrap_or(usize::MAX));
            let urls = st.depot.debit_pour(&premiers, 1, GARDIENS_POSE, now);
            if !urls.is_empty() {
                a_poser.push((sig, a, (adresse, ev.id.clone(), json), urls));
            }
        }
        // Posés sur leur fil, sans attendre : un gardien qui ne répond pas retient six
        // secondes, et pendant ce temps la lecture des avis des autres et les départs
        // continuent (mesuré sur le vrai réseau : 6 s de moins avant de rejoindre une partie).
        if !a_poser.is_empty() {
            st.attente.pose_en_cours = true;
            let me = st.me.clone();
            let _ = std::thread::Builder::new().name("relais : avis d'attente".into()).spawn(move || {
                let chez: Vec<usize> = std::thread::scope(|s| {
                    let fils: Vec<_> = a_poser
                        .iter()
                        .map(|(_, _, objet, urls)| s.spawn(move || crate::depot::poser_chez(urls, std::slice::from_ref(objet))))
                        .collect();
                    fils.into_iter().map(|h| h.join().unwrap_or(0)).collect()
                });
                let Some(state) = me.upgrade() else {
                    return;
                };
                let mut st = state.lock().unwrap();
                st.attente.pose_en_cours = false;
                poses_rangees(&mut st, a_poser, chez, unix_now());
            });
        }
        // Lire : tant qu'une partie attend ici (ou qu'une recherche vient d'arriver), les avis
        // de sa carte ; tant qu'un joueur regarde la liste des cartes, ceux de ses cartes.
        let attend_depuis = mes.iter().map(|(_, a)| now.saturating_sub(a.created)).max();
        let ecart = if attend_depuis.is_some_and(|t| t >= LENT_APRES_S) { LIRE_LENT_S } else { LIRE_S };
        let lecture_permise = now.saturating_sub(st.attente.lecture_ratee) >= RATE_ECART_S;
        let attend = lecture_permise && !mes.is_empty() && (st.attente.presse || now.saturating_sub(st.attente.lu) >= ecart);
        let regarde = lecture_permise
            && !st.attente.voulu.is_empty()
            && now.saturating_sub(st.attente.voulu_quand) < REGARDE_OUBLI_S
            && now.saturating_sub(st.attente.lu_liste) >= REGARDE_S;
        if mes.is_empty() {
            // (Rien n'attend ici : pas de lecture pressée à garder pour plus tard.)
            st.attente.presse = false;
        }
        let mut plan: HashMap<String, Vec<[u8; 32]>> = HashMap::new();
        // (adresse → carte, pour ranger ce qui sera lu.)
        let mut sigs: HashMap<[u8; 32], [u8; 32]> = HashMap::new();
        let mut prevoir = |sig: &[u8; 32], n: usize| {
            let adresse = d::avis_adresse(sig);
            sigs.insert(adresse, *sig);
            for url in gardiens_de(&tous, &adresse).into_iter().take(n) {
                let v = plan.entry(url).or_default();
                if !v.contains(&adresse) {
                    v.push(adresse);
                }
            }
        };
        if attend {
            st.attente.presse = false;
            for (sig, _) in &mes {
                prevoir(sig, GARDIENS_LUS);
            }
        }
        if regarde {
            st.attente.lu_liste = now;
            for sig in st.attente.voulu.iter().take(CARTES_MAX) {
                prevoir(sig, GARDIENS_LISTE);
            }
        }
        if plan.is_empty() && !departs_possibles(&st, &mes, now) {
            return;
        }
        st.attente.en_cours = true;
        (plan, sigs, attend)
    };
    // 2. Dehors, sans le verrou : lire les avis des autres.
    let lus = lire(plan, 2);
    // 3. Verrou tenu : ranger, puis choisir à qui demander si sa partie attend toujours.
    let now = unix_now();
    let (departs, sonde) = {
        let mut st = state.lock().unwrap();
        let rangee = range(&mut st, &sigs, &lus, now);
        if rangee && attend {
            st.attente.lu = now;
        }
        // Aucun gardien n'a fini de répondre : la lecture pressée reste due, mais pas tout
        // de suite.
        if !rangee && !sigs.is_empty() {
            st.attente.lecture_ratee = now;
            if attend {
                st.attente.presse = true;
            }
        }
        let departs = departs(&mut st, now);
        (departs, st.sonde.clone())
    };
    // 4. Dehors, sans le verrou : la partie de l'autre relais attend-elle toujours ?
    let reponses: Vec<(Depart, Vec<Option<Option<proto::Waiting>>>)> = match &sonde {
        Some(f) => departs
            .into_iter()
            .map(|dep| {
                let quoi: Vec<([u8; 32], d::Avis)> = dep.cibles.iter().map(|a| (dep.sig, a.clone())).collect();
                let r = sonder(f, &quoi);
                (dep, r)
            })
            .collect(),
        // (Sans moyen de demander, personne ne part : un avis seul ne suffit pas.)
        None => Vec::new(),
    };
    // 5. Verrou tenu : ceux dont la partie est confirmée partent.
    let now = unix_now();
    let mut st = state.lock().unwrap();
    st.attente.en_cours = false;
    for (dep, reps) in reponses {
        partir(&mut st, dep, reps, now);
    }
}

/// Les avis viennent d'être posés (`chez` : par combien de gardiens chacun a été pris) : ce
/// relais retient ce qu'il a dit, et le dit au journal.
fn poses_rangees(st: &mut State, a_poser: Vec<([u8; 32], d::Avis, crate::stockes::Objet, Vec<String>)>, chez: Vec<usize>, now: u64) {
    for ((sig, a, _, _), chez) in a_poser.into_iter().zip(chez) {
        if chez == 0 {
            // (Dit une fois, pas à chaque essai.)
            if now.saturating_sub(st.attente.pose_ratee) > 6 * RATE_ECART_S {
                log::warn!(
                    "file commune : avis de la partie {} pas posé au dépôt (aucun gardien ne l'a pris) ; réessayé toutes les {RATE_ECART_S} s",
                    a.room
                );
            }
            st.attente.pose_ratee = now;
            continue;
        }
        if a.waiting == 0 {
            st.attente.poses.remove(&sig);
            log::info!("file commune : la partie {} n'attend plus de joueurs sur « {} », avis retiré du dépôt", a.room, a.map);
        } else {
            if st.attente.poses.get(&sig).is_none_or(|(x, _)| x.room != a.room) {
                log::info!(
                    "file commune : partie {} en attente sur « {} » ({} sur {}), avis posé au dépôt chez {chez} gardien(s)",
                    a.room,
                    a.map,
                    a.waiting,
                    a.players
                );
            }
            st.attente.poses.insert(sig, (a, now));
        }
    }
}

/// Range les avis lus (ceux des autres relais), par carte, les mieux placés d'abord. Une carte
/// dont aucun gardien n'a fini de répondre n'est pas touchée. Faux si aucune ne l'a été.
fn range(
    st: &mut State,
    sigs: &HashMap<[u8; 32], [u8; 32]>,
    lus: &HashMap<[u8; 32], (Vec<nostr::Event>, usize)>,
    now: u64,
) -> bool {
    let own = st.id.noise_public;
    let mut rangee = false;
    for (adresse, (evs, finis)) in lus {
        let Some(&sig) = sigs.get(adresse) else { continue };
        if *finis == 0 {
            continue;
        }
        // Par relais et par signataire : un faux avis au nom d'un relais (signé par un autre)
        // ne prend pas la place du vrai.
        let mut par_relais: HashMap<([u8; 32], [u8; 32]), Vu> = HashMap::new();
        for ev in evs {
            let Some((avis, par, serie)) = d::avis_lu(&sig, ev, now) else {
                continue;
            };
            if avis.home == own || avis.node == [0; 32] {
                continue;
            }
            // Un relais qui ne répond pas, un avis que son relais a démenti : pas la peine
            // de les garder (ils prendraient la place d'autres).
            if st.attente.sourds.get(&(avis.home, avis.node)).is_some_and(|(jusque, _)| now < *jusque)
                || st.attente.dementis.get(&(avis.home, avis.room)).is_some_and(|s| serie <= *s)
            {
                continue;
            }
            // Signé par la clé que ce relais nous a donnée lui-même : vérifié. Un relais
            // jamais rencontré : gardé, mais derrière les autres. Dans les deux cas, personne
            // n'y est envoyé avant qu'il ait confirmé lui-même (`sonder`).
            let connu = st.stockes.signes.get(&avis.home).copied();
            if connu.is_some_and(|k| k != par) {
                continue;
            }
            let vu = Vu { avis, verifie: connu.is_some(), serie };
            match par_relais.get(&(vu.avis.home, par)) {
                Some(x) if x.serie >= vu.serie => {}
                _ => {
                    par_relais.insert((vu.avis.home, par), vu);
                }
            }
        }
        let mut liste: Vec<Vu> = par_relais.into_values().filter(|v| v.avis.waiting > 0).collect();
        liste.sort_by_key(|v| (!v.verifie, v.avis.rang()));
        liste.truncate(AVIS_MAX);
        st.attente.vus.insert(sig, (now, liste));
        rangee = true;
    }
    st.attente.vus.retain(|_, (lu, _)| now.saturating_sub(*lu) < d::ATTENTE_VIE_S);
    st.attente.refus.retain(|_, jusque| *jusque > now);
    st.attente.envoyes.retain(|_, (_, quand)| now.saturating_sub(*quand) < REVENU_S);
    st.attente.visiteurs.retain(|_, (_, quand)| now.saturating_sub(*quand) < VISITEUR_CONNU_S);
    st.attente.pris.retain(|_, (_, quand)| now.saturating_sub(*quand) < VISITEUR_PRIS_S);
    st.attente.sourds.retain(|_, (jusque, _)| now < jusque.saturating_add(SOURD_MAX_S));
    if st.attente.dementis.len() > 256 {
        st.attente.dementis.clear();
    }
    rangee
}

/// Les joueurs seuls de la partie `moi` d'ici (pseudo en minuscules), si elle peut se déplacer
/// tout entière : pas de lobby, tous savent lire `SearchElsewhere`.
fn seuls(st: &State, moi: &d::Avis) -> Option<Vec<(u64, String)>> {
    if moi.locked {
        return None;
    }
    let r = st.rooms.get(&moi.room)?;
    let joueurs: Vec<(u64, String)> = r
        .everyone()
        .filter_map(|m| st.conns.get(&m).and_then(|c| c.pseudo.clone()).map(|p| (m, p.to_ascii_lowercase())))
        .collect();
    if joueurs.is_empty() || joueurs.len() != r.player_count() {
        return None;
    }
    if joueurs.iter().any(|(m, _)| st.conns.get(m).is_none_or(|c| c.version < st.attente.depuis())) {
        return None;
    }
    Some(joueurs)
}

/// Les parties d'autres relais où la partie `moi` d'ici pourrait aller (les mieux placées
/// d'abord, `SONDES` au plus) : même version, même taille, mieux placées, assez de places pour
/// tous ses joueurs, chez un relais qui répond et qui n'a refusé aucun d'eux il y a peu.
fn cibles(st: &State, sig: &[u8; 32], moi: &d::Avis, joueurs: &[(u64, String)], now: u64) -> Vec<d::Avis> {
    let Some((lu, vus)) = st.attente.vus.get(sig) else {
        return Vec::new();
    };
    if now.saturating_sub(*lu) > FRAIS_S {
        return Vec::new();
    }
    let n = joueurs.len();
    vus.iter()
        .filter(|v| {
            let a = &v.avis;
            a.version == moi.version
                && a.players == moi.players
                // (v505) Seulement une partie de la même famille.
                && a.famille == moi.famille
                && a.rang() < moi.rang()
                && usize::from(a.waiting) + n <= usize::from(a.players)
                && st.attente.sourds.get(&(a.home, a.node)).is_none_or(|(jusque, _)| now >= *jusque)
                && st.attente.dementis.get(&(a.home, a.room)).is_none_or(|serie| v.serie > *serie)
                && !joueurs.iter().any(|(_, p)| st.attente.refus.get(&(p.clone(), a.home)).is_some_and(|j| *j > now))
        })
        .take(SONDES)
        .map(|v| v.avis.clone())
        .collect()
}

/// Y a-t-il une partie d'ici qui pourrait partir (de quoi faire un tour même sans rien à
/// poser ni à lire) ?
fn departs_possibles(st: &State, mes: &[([u8; 32], d::Avis)], now: u64) -> bool {
    st.sonde.is_some()
        && mes.iter().any(|(sig, moi)| {
            st.attente.sondes.get(&moi.room).is_none_or(|q| now.saturating_sub(*q) >= SONDE_ECART_S)
                && seuls(st, moi).is_some_and(|j| !cibles(st, sig, moi, &j, now).is_empty())
        })
}

/// Les départs à tenter à ce tour : pour chaque partie d'ici moins bien placée qu'une autre,
/// les relais à qui demander si la leur attend toujours.
fn departs(st: &mut State, now: u64) -> Vec<Depart> {
    if st.sonde.is_none() {
        return Vec::new();
    }
    let mes = mes_avis(st, now);
    let mut out = Vec::new();
    for (sig, moi) in mes {
        if st.attente.sondes.get(&moi.room).is_some_and(|q| now.saturating_sub(*q) < SONDE_ECART_S) {
            continue;
        }
        let Some(joueurs) = seuls(st, &moi) else { continue };
        // (Des joueurs à qui on vient de dire d'y aller : le temps qu'ils partent.)
        if joueurs.iter().any(|(_, p)| st.attente.envoyes.get(p).is_some_and(|(_, quand)| now.saturating_sub(*quand) < RELANCE_S)) {
            continue;
        }
        let cibles = cibles(st, &sig, &moi, &joueurs, now);
        if cibles.is_empty() {
            continue;
        }
        st.attente.sondes.insert(moi.room, now);
        out.push(Depart { sig, room: moi.room, cibles });
    }
    out
}

/// Les relais ont répondu : les joueurs seuls de la partie d'ici partent vers la mieux placée
/// des parties confirmées (ce que son relais vient d'en dire, pas ce que disait l'avis). Un
/// relais qui n'a pas répondu n'est plus demandé pendant un moment ; un avis démenti ne
/// compte plus.
fn partir(st: &mut State, dep: Depart, reponses: Vec<Option<Option<proto::Waiting>>>, now: u64) {
    let mut confirmees: Vec<d::Avis> = Vec::new();
    for (a, rep) in dep.cibles.iter().zip(reponses) {
        match rep {
            None => {
                let fois = st.attente.sourds.get(&(a.home, a.node)).map_or(0, |(_, n)| *n) + 1;
                let pause = SOURD_S.saturating_mul(1 << fois.min(8).saturating_sub(1)).min(SOURD_MAX_S);
                st.attente.sourds.insert((a.home, a.node), (now + pause, fois));
                log::info!(
                    "file commune : le relais « {} » ne répond pas pour sa partie {} (son avis dit qu'elle attend) ; on ne lui demande plus pendant {pause} s",
                    a.name,
                    a.room
                );
            }
            Some(None) => {
                // (La série du dernier avis lu pour cette partie : jusqu'à celui-là ils ne
                // comptent plus, un plus récent si.)
                let serie = st
                    .attente
                    .vus
                    .get(&dep.sig)
                    .and_then(|(_, l)| l.iter().filter(|v| v.avis.home == a.home && v.avis.room == a.room).map(|v| v.serie).max());
                if let Some(serie) = serie {
                    st.attente.dementis.insert((a.home, a.room), serie);
                }
                st.attente.sourds.remove(&(a.home, a.node));
                log::info!(
                    "file commune : le relais « {} » dit que sa partie {} n'attend plus (son avis au dépôt est périmé, ou faux) ; personne n'y est envoyé",
                    a.name,
                    a.room
                );
            }
            Some(Some(w)) => {
                st.attente.sourds.remove(&(a.home, a.node));
                confirmees.push(d::Avis {
                    players: w.players,
                    waiting: w.waiting,
                    version: w.version,
                    created: w.created,
                    locked: w.locked,
                    famille: w.famille,
                    ..a.clone()
                });
            }
        }
    }
    // La partie d'ici a pu changer pendant qu'on demandait : tout est revu.
    let Some((_, moi)) = mes_avis(st, now).into_iter().find(|(sig, a)| *sig == dep.sig && a.room == dep.room) else {
        return;
    };
    let Some(joueurs) = seuls(st, &moi) else { return };
    let n = joueurs.len();
    confirmees.sort_by_key(|a| a.rang());
    let Some(cible) = confirmees.into_iter().find(|a| {
        a.version == moi.version
            && a.players == moi.players
            && a.famille == moi.famille
            && a.rang() < moi.rang()
            && usize::from(a.waiting) + n <= usize::from(a.players)
    }) else {
        return;
    };
    for (m, p) in joueurs {
        let Some(c) = st.conns.get(&m) else { continue };
        transport::push(
            &c.tx,
            &Response::SearchElsewhere {
                relay_key: cible.home,
                relay_node: cible.node,
                relay_name: cible.name.clone(),
                room: cible.room,
                map: cible.map.clone(),
                map_sig: dep.sig,
            },
        );
        st.attente.envoyes.insert(p.clone(), (cible.home, now));
        log::info!(
            "file commune : « {p} » envoyé vers la partie {} du relais « {} », qui vient de confirmer ({} y attendent sur « {} » depuis {} s)",
            cible.room,
            cible.name,
            cible.waiting,
            cible.map,
            now.saturating_sub(cible.created)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un visiteur ne peut demander que ce qui sert à jouer sa partie.
    #[test]
    fn a_visitor_may_only_play_his_match() {
        assert!(visitor_may(&Request::Leave));
        assert!(visitor_may(&Request::Ping));
        assert!(visitor_may(&Request::Report { pseudo: "x".into() }));
        assert!(visitor_may(&Request::Vote { conflict: 1, auditor_right: true }));
        assert!(visitor_may(&Request::MapGet { sig: [0; 32], offset: 0 }));
        for refuse in [
            Request::Servers { kind: 0 },
            Request::Join { room: 1 },
            Request::Search { map_sig: [0; 32], map: String::new(), players: 10 },
            Request::Friend { pseudo: "x".into(), add: true },
            Request::Party { action: 0, pseudo: "x".into() },
            Request::DepotPut { evenement: String::new(), marque: [0; 8] },
            Request::WorldStates,
            Request::StoredServers,
            // (La liste en clair de ses signalements : pour le relais de son compte seulement.)
            Request::Avoids { list: Vec::new() },
            Request::WaitingRoom { room: 1, map_sig: [0; 32] },
            Request::VisitFailed { relay: [0; 32] },
            Request::GarantAvailable { on: true },
        ] {
            assert!(!visitor_may(&refuse), "{refuse:?}");
        }
    }

    /// Les gardiens d'une adresse : le même ordre pour tous les relais, quel que soit l'ordre
    /// dans lequel chacun les connaît ; pas le même d'une carte à l'autre.
    #[test]
    fn every_relay_finds_the_same_guardians_for_a_map() {
        let a: Vec<String> = (0..16).map(|i| format!("wss://gardien-{i}.example")).collect();
        let mut b = a.clone();
        b.reverse();
        let (x, y) = (d::avis_adresse(&[1; 32]), d::avis_adresse(&[2; 32]));
        assert_eq!(gardiens_de(&a, &x), gardiens_de(&b, &x));
        assert_eq!(gardiens_de(&a, &x).len(), 16);
        assert_ne!(gardiens_de(&a, &x)[..GARDIENS_LUS], gardiens_de(&a, &y)[..GARDIENS_LUS]);
        // Ceux où l'on pose sont parmi ceux qu'on lit.
        const { assert!(GARDIENS_POSE <= GARDIENS_LUS && GARDIENS_LISTE <= GARDIENS_POSE) };
    }

    /// Le nombre montré dans la liste des cartes ne compte que les avis signés par une clé que
    /// leur relais nous a donnée : un avis d'inconnu (n'importe qui peut en écrire un) n'y
    /// ajoute rien.
    #[test]
    fn only_notices_of_relays_we_know_count_in_the_map_list() {
        let avis = |home: u8, waiting: u8| d::Avis {
            home: [home; 32],
            node: [home; 32],
            name: String::new(),
            room: 1,
            map: String::new(),
            players: 10,
            waiting,
            version: 0,
            created: 900,
            locked: false,
            famille: proto::FAMILLE_CLAVIER,
        };
        let mut a = Attente::default();
        a.vus.insert(
            [1; 32],
            (
                1000,
                vec![
                    Vu { avis: avis(2, 3), verifie: true, serie: 990 },
                    Vu { avis: avis(3, 9), verifie: false, serie: 990 },
                ],
            ),
        );
        assert_eq!(a.ailleurs(&[1; 32], 1010), 3);
        // Lu il y a trop longtemps : plus montré.
        assert_eq!(a.ailleurs(&[1; 32], 1000 + MONTRE_S), 0);
        assert_eq!(a.ailleurs(&[2; 32], 1010), 0);
    }

    /// Un jeu qui dit « la partie où tu m'as envoyé ne m'a pas pris » : ce relais-là ne lui
    /// est plus proposé pendant un moment. Seulement pour le relais où on l'avait envoyé, et
    /// peu après. Revenu de lui-même (il y a joué, ou il est parti) : rien n'est retenu.
    #[test]
    fn a_player_the_other_room_did_not_take_is_not_sent_there_again_for_a_while() {
        let mut a = Attente::default();
        let (relais, autre) = ([9u8; 32], [8u8; 32]);
        a.envoyes.insert("zoe".into(), (relais, 1000));
        // Un relais où on ne l'a pas envoyé : rien.
        a.rate("Zoe", autre, 1010);
        assert!(a.refus.is_empty() && a.envoyes.contains_key("zoe"));
        a.rate("Zoe", relais, 1010);
        assert!(a.envoyes.is_empty());
        assert_eq!(a.refus.get(&("zoe".to_string(), relais)), Some(&(1010 + REFUS_S)));
        // Trop tard après l'envoi : rien.
        a.envoyes.insert("yan".into(), (relais, 1000));
        a.rate("yan", relais, 1000 + REVENU_S + 1);
        assert!(!a.refus.contains_key(&("yan".to_string(), relais)));
        // Il cherche de nouveau ici sans rien dire : rien n'est retenu contre ce relais.
        a.envoyes.insert("lea".into(), (relais, 2000));
        a.cherche("Lea", 2010);
        assert!(a.presse && !a.envoyes.contains_key("lea"));
        assert!(!a.refus.contains_key(&("lea".to_string(), relais)));
    }
}
