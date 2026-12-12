//! Regarder ensemble (v151) : en construction en ligne, les écrans vidéo et leurs vidéos
//! YouTube sont partagés entre joueurs proches.
//!
//! Aucun nouveau message pour les relais : ceux-ci voyagent comme la voix (par pseudo, par
//! le relais de région, de province ou du monde), précédés de [`MAGIC`] ; le jeu de la voix
//! ne sait pas les lire et les ignore.
//!
//! - **Écrans.** Celui qui a posé un écran le montre aux joueurs à moins de [`RANGE`] blocs
//!   (toutes les 2 s, et tout de suite quand ses écrans changent). Chez eux il apparaît, se
//!   touche et arrête le joueur comme les leurs ; lui seul le casse. Plus annoncé depuis
//!   6 s, il disparaît. Un écran n'est accepté que près de celui qui l'annonce.
//! - **Seule une vidéo YouTube se partage** (son numéro de 11 caractères), jamais une
//!   adresse : personne ne peut ouvrir une autre page chez les autres. Une recherche, la
//!   page d'accueil ou un autre site restent sur l'écran de celui qui les ouvre.
//! - **Vidéo partagée.** Chaque écran a une vidéo : numéro, temps, pause, et un rang (`seq`,
//!   puis le pseudo de celui qui l'a donnée). Celui qui lance, met en pause, avance, recule
//!   ou change de vidéo sur sa page la donne avec le rang suivant ; chacun garde la plus
//!   récente et y amène sa page (vidéo ouverte, temps et pause corrigés). Une page en retard
//!   de plus de 4 s (chargement) est recalée. Pendant une pub YouTube, rien n'est lu ni
//!   corrigé. Qui reçoit plus ancien que ce qu'il a répond avec le sien.
//! - **(v253) File d'attente.** Chaque écran a sa file, partagée avec la vidéo (même rang) :
//!   en ligne, cliquer une vidéo sur le site de YouTube l'y ajoute (ou l'ouvre s'il n'y a
//!   rien en cours), la page du lecteur la montre à droite et chacun peut en retirer une.
//!   Quand la vidéo finit, celui qui le voit passe à la suivante pour tous. Seuls des numéros
//!   de vidéo voyagent ; titres et images, chacun les charge chez YouTube.
//! - **(v246) Shorts.** Ils restent sur le site de YouTube, chez chacun : glisser au Short
//!   suivant change la vidéo de l'écran, et les autres sont amenés au même Short
//!   (`youtube.com/shorts/<numéro>`) dans leur propre navigateur. On partage le numéro du
//!   Short, jamais les images de la page.
//! - **(v354) YouTube sur son site** (plus de lecteur embarqué : qui a Premium n'a pas de
//!   pub), et **toute pub fait attendre tout le monde** comme sur un Short (sauf la pub
//!   d'arrivée d'un nouveau venu, qui redevient un joueur comme les autres après 10 s avec
//!   eux). Quand une vidéo finit sans rien à suivre, la vidéo que le site lance tout seul
//!   vient de la dernière personne qui a touché l'écran (celle qui a donné la vidéo
//!   partagée) ; chez les autres, la leur est ignorée.
//! - **(v293) Pub pendant un Short : tout le monde attend** (demande du propriétaire). Qui a
//!   une pub sur le Short de l'écran le dit aux autres (`Msg::Pub`, redit chaque seconde) ;
//!   chez eux, le Short se met en pause et son temps s'arrête, puis tout reprend ensemble
//!   quand la pub est finie. Pas pour les nouveaux venus : qui arrive sur un Short déjà
//!   commencé (plus de `ARRIVANT_S` secondes) n'arrête personne avec ses pubs.
//! - **(v390) Une pub fait attendre au plus [`PUB_MAX_S`] secondes** (demande du
//!   propriétaire : « au bout de x secondes de pub, la vidéo se lance quoi qu'il arrive pour
//!   ceux qui ont passé la pub »). Ensuite, ceux qui n'ont plus de pub reprennent ; celui dont
//!   la pub dure encore les rejoint au même moment de la vidéo quand elle finit (il saute ce
//!   qu'il a manqué). Son temps partagé reprend lui aussi au bout de ce temps, et il dit aux
//!   autres que sa pub ne les retient plus : tous restent d'accord sur le temps de la vidéo.
//! - **(v441) La vidéo en cours se retire toujours de la playlist** (demande de Viendax,
//!   « quoi qu'il arrive ») : sans suivante, plus rien en cours sur l'écran, pour tous (un
//!   numéro vide, [`Video::arretee`]) ; les vues restent, et chaque page qui montrait une
//!   vidéo revient à l'accueil. Un jeu d'avant refuse ce numéro vide et l'ignore.

use std::collections::{HashMap, HashSet};

use glam::Vec3;
use serde::{Deserialize, Serialize};

use crate::screen::Placed;

/// Début des messages de cette partie dans le canal de la voix. Lu comme un message de la
/// voix, `0xFF` puis `M` est un numéro de variante que la voix n'a pas : ignoré. `2` : avec
/// la taille des écrans (v160) ; `3` : (v246) une vidéo peut être un Short ; `4` : (v253)
/// avec la file d'attente ; `5` : (v291) avec les vidéos déjà vues (la playlist entière).
/// Un jeu plus ancien ignore ces messages, et inversement.
pub const MAGIC: [u8; 4] = [0xFF, b'M', b'T', b'5'];
/// (v253) Au plus tant de vidéos ajoutées dans la file d'un écran.
pub const MAX_FILE: usize = 30;
/// (v291) Au plus tant de vidéos dans la playlist d'un écran, sans celle en cours (déjà
/// vues et à suivre) : au-delà, les plus anciennes vues s'en vont.
pub const MAX_LISTE: usize = 60;
/// (v293) Un Short reçu déjà commencé de plus que ça (secondes) : on est un nouveau venu, nos
/// pubs n'arrêtent pas les autres.
const ARRIVANT_S: f32 = 3.0;
/// (v293) Une pub sur un Short est redite aux autres toutes les tant de secondes, et oubliée
/// chez eux sans nouvelle depuis tant (un joueur parti ne bloque personne).
const PUB_REDIT_S: f32 = 1.0;
const PUB_OUBLI_S: f32 = 3.0;
/// (v390) « Au bout de x secondes de pub, la vidéo se lance quoi qu'il arrive pour ceux qui
/// ont passé la pub » (le propriétaire, 29/11, 14 h 39 : il pensait à 20 s et demandait le
/// mieux) : la pub d'un joueur fait attendre les autres au plus tant de secondes. (v392) 22 s,
/// son choix (15 h 31) après les 25 s proposés : une pub qu'on ne peut pas passer dure
/// jusqu'à 15 ou 20 s selon le pays (20 s en Europe), plus le temps qu'elle charge et que le
/// jeu voie sa fin ; une pub qu'on peut passer se passe après 5 s ; deux pubs à la suite
/// (2 × 15 ou 2 × 20 s) sont coupées.
pub const PUB_MAX_S: f32 = 22.0;
/// Un écran est montré aux joueurs à moins de tant de blocs de lui.
pub const RANGE: f32 = 64.0;
/// Un écran annoncé plus loin que ça de celui qui l'annonce est refusé.
const ACCEPT_RANGE: f32 = 96.0;
/// Annonce de ses écrans, et durée de vie de ceux des autres sans nouvelle annonce (s).
const ANNOUNCE_S: f32 = 2.0;
const EXPIRE_S: f32 = 6.0;
/// Au plus tant d'écrans par annonce, et d'écrans des autres montrés.
const MAX_PER_MSG: usize = 24;
const MAX_REMOTE: usize = 64;
/// Au plus tant de destinataires par message (le relais en sert 256).
const MAX_TO: usize = 200;
/// Taille d'un message (le relais en prend 4096 octets).
const MAX_BYTES: usize = 4000;
/// Un saut de la vidéo plus grand que ça est un geste (avancer, reculer).
const JUMP_FWD_S: f32 = 2.0;
const JUMP_BACK_S: f32 = 1.5;
/// Une page qui s'écarte de plus de tant de la vidéo partagée est recalée (de plus de
/// `FINE_S` une fois, quand elle vient d'ouvrir la vidéo).
const DRIFT_S: f32 = 3.0;
const FINE_S: f32 = 1.0;
/// Le temps qu'une page se mette à jour après une vidéo ouverte, ou un temps corrigé : ce
/// qu'elle rapporte alors n'est pas un geste du joueur.
const SETTLE_OPEN_S: f32 = 5.0;
const SETTLE_EVAL_S: f32 = 1.5;
/// (v489) Une page qui suit la vidéo partagée par son agent (`edge::scripts::SUIVI_JS`) se cale
/// elle-même quand le jeu le lui dit : en pause le temps que la vidéo partagée arrive où elle
/// l'attend, elle ne rapporte pas des gestes (au plus `3 s` d'avance, et `1,5 s` de marge).
const SETTLE_SUIVI_S: f32 = 5.0;
/// (v489) Une page qu'on vient d'ouvrir reçoit sa consigne toutes les tant de secondes, tant
/// qu'elle n'est pas là (au plus `OUVRE_S`) : elle l'a ainsi avant que sa vidéo démarre.
const OUVRE_S: f32 = 25.0;
const OUVRE_REDIT_S: f32 = 0.3;
/// (v489) La consigne d'une page est redite toutes les tant de secondes même inchangée (une
/// page que le site a rechargée l'a perdue), et tout de suite quand elle bouge de plus que ça.
const REDIT_S: f32 = 3.0;
const ANCRE_TOL_S: f64 = 0.010;
const TEMPS_TOL_S: f32 = 0.02;
/// (v489) « Sans jamais déplacer les gens dans la vidéo en cours de lecture » (Viendax, 12
/// décembre) : une page qui lit n'est plus jamais amenée ailleurs d'un saut, elle rattrape ou
/// attend en changeant un peu de vitesse. Sauf à plus de tant de secondes de la vidéo partagée
/// (un lecteur reparti de zéro, une page qu'un joueur sans droit a déplacée) : à la vitesse,
/// elle n'y reviendrait qu'après une minute ou plus.
const LOIN_S: f32 = 15.0;
/// Au plus une réponse par écran tant de secondes à qui a plus ancien.
const CORRECT_S: f32 = 2.0;
/// Rangs : jamais au-delà, et pas plus de tant d'un coup (un tricheur ne bloque pas
/// l'écran en donnant le plus grand).
const SEQ_MAX: u32 = 1 << 30;
const SEQ_JUMP: u32 = 1000;
/// Temps de vidéo plausible (100 h).
const MAX_T: f32 = 360_000.0;

/// Vidéo partagée d'un écran.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Video {
    /// Numéro de la vidéo YouTube (11 caractères). (v441) Vide : plus rien en cours sur
    /// l'écran (la vidéo en cours retirée de la playlist sans suivante, voir
    /// [`Video::arretee`]) ; la playlist n'a plus que les vues.
    pub id: String,
    /// Temps de la vidéo (secondes) quand le message part.
    pub t: f32,
    pub paused: bool,
    /// Rang : le plus grand l'emporte, puis le pseudo `by` (le plus grand).
    pub seq: u32,
    /// Qui l'a donnée.
    pub by: String,
    /// (v246) Un Short : il s'ouvre sur le site de YouTube, pas dans le lecteur.
    pub short: bool,
    /// (v253) La file d'attente de l'écran (numéros de vidéos, dans l'ordre).
    pub queue: Vec<String>,
    /// (v291) Les vidéos déjà vues de la playlist, de la plus ancienne à la dernière : la
    /// playlist entière est `lus`, puis `id` (en cours), puis `queue`.
    pub lus: Vec<String>,
}

impl Video {
    fn newer_than(&self, o: &Video) -> bool {
        (self.seq, self.by.as_str()) > (o.seq, o.by.as_str())
    }

    /// (v441) Plus rien en cours sur l'écran : « je dois pouvoir supprimer la vidéo en cours
    /// de lecture quoi qu'il arrive par la playlist » (Viendax, 30 novembre, 20 h 01). Le ×
    /// de la vidéo en cours la retire même sans suivante : l'écran garde ses vues, sans file,
    /// et chaque page qui montrait une vidéo revient à l'accueil (voir `Party::update`).
    /// Partagé comme une vidéo (même rang `seq`, puis `by`) : un geste plus récent (une vidéo
    /// lancée) l'emporte, et un jeu d'avant le refuse (`valid_id` d'un numéro vide) et
    /// l'ignore ; `MAGIC` ne change pas.
    pub fn arretee(&self) -> bool {
        self.id.is_empty()
    }

    fn valid(&self) -> bool {
        (valid_id(&self.id) || (self.arretee() && self.queue.is_empty()))
            && self.t.is_finite()
            && (0.0..=MAX_T).contains(&self.t)
            && self.seq < SEQ_MAX
            && !self.by.is_empty()
            && self.by.len() <= 32
            && self.queue.len() + self.lus.len() <= MAX_LISTE
            && self.queue.iter().chain(&self.lus).all(|v| valid_id(v))
    }

    /// (v291) La playlist entière (vues, en cours, à suivre) et le rang de celle en cours.
    /// (v441) Plus rien en cours : les vues seules, et un rang juste après elles (hors de la
    /// liste, aucune n'y est).
    fn liste(&self) -> (Vec<String>, usize) {
        let mut l = self.lus.clone();
        if !self.arretee() {
            l.push(self.id.clone());
        }
        l.extend(self.queue.iter().cloned());
        (l, self.lus.len())
    }

    /// (v441) Plus rien en cours : la playlist `l` (montée, descendue, une vue retirée)
    /// redevient les vues.
    fn set_vues(&mut self, l: Vec<String>) {
        self.lus = l;
        self.queue.clear();
        self.rogne();
    }

    /// (v291) Remet la playlist `l`, la vidéo en cours au rang `pos` (les vues avant, les
    /// à suivre après). Au-delà de `MAX_LISTE`, les plus anciennes vues s'en vont.
    fn set_liste(&mut self, mut l: Vec<String>, pos: usize) {
        if pos >= l.len() {
            return;
        }
        self.queue = l.split_off(pos + 1);
        if let Some(v) = l.pop() {
            self.id = v;
        }
        self.lus = l;
        self.rogne();
    }

    /// (v291) La playlist tient dans `MAX_LISTE` : les plus anciennes vues s'en vont.
    fn rogne(&mut self) {
        let trop = (self.lus.len() + self.queue.len()).saturating_sub(MAX_LISTE);
        self.lus.drain(..trop.min(self.lus.len()));
        self.queue.truncate(MAX_LISTE);
    }
}

/// Un écran tel qu'il part chez les autres.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct Shared {
    block: [i32; 3],
    normal: [i32; 3],
    facing: [i32; 3],
    /// Taille (indice dans `crate::screen::SIZES`).
    size: u8,
    video: Option<Video>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
enum Msg {
    /// Les écrans de celui qui les a posés, près de celui qui reçoit (tous : un écran
    /// absent a été retiré).
    Screens(Vec<Shared>),
    /// La vidéo de l'écran `screen`.
    Video { screen: u32, video: Video },
    /// (v293) Une pub passe (`on`), ou est finie, chez celui qui l'envoie, sur le Short
    /// `video` de l'écran `screen` : tant qu'elle passe, les autres attendent. (v354) Sur
    /// toute vidéo qui a des pubs (YouTube, Dailymotion), plus seulement les Shorts.
    Pub { screen: u32, video: String, on: bool },
    /// (v353) À celui qui a posé l'écran `screen` : celui qui l'envoie (son ami, ou un OP du
    /// serveur) veut le retirer. Il vérifie lui-même qui c'est (ses amis, les OP), puis le
    /// retire comme s'il l'avait cassé (ce qu'il lâche tombe là). Ajouté au bout : un jeu
    /// d'avant ne sait pas le lire et l'ignore.
    Casse { screen: u32 },
    /// (v509) La cadence de l'écran `screen` chez celui qui l'envoie, son meneur (voir
    /// `machines::Cadence` et `Session::update_machines`) : temps forts, tempo, phase commune
    /// des figures, au temps où le message arrive au relais ; les niveaux de son oreille et les
    /// couleurs de son image (sRGB 8 bits ; aucune : pas encore relevées) ; son noir ; sa
    /// clarté (négative : aucune). Ajouté au bout : un jeu d'avant ne sait pas le lire et
    /// l'ignore.
    Cadence {
        screen: u32,
        beats: u32,
        since: f32,
        bpm: f32,
        phase: f32,
        levels: [u8; 3],
        colors: Vec<[u8; 3]>,
        dark: bool,
        scene: f32,
    },
    /// (v509) Le test (« Tester ») de la machine du bloc `block` (à sa place absolue) lancé ou
    /// arrêté (`on`) par celui qui l'envoie, avec son heure commune (secondes du jour) au temps
    /// où le message arrive au relais. Ajouté au bout.
    Essai {
        block: [i32; 3],
        on: bool,
        clock: f64,
    },
}

/// (v509) Une cadence reçue n'est suivie que tant de secondes après son départ (son meneur
/// l'envoie deux fois par seconde) ; au-delà, chacun suit la sienne.
pub const CADENCE_S: f32 = 1.5;
/// (v509) Une cadence d'un autre meneur n'est pas prise moins de tant de secondes après la
/// précédente du même (au plus dix par seconde).
const CADENCE_GAP: f32 = 0.1;
/// (v509) Au plus tant de tests de machines reçus en attente.
const MAX_ESSAIS: usize = 16;

/// Ce qu'il faut faire à la page d'un écran pour l'amener à la vidéo partagée.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Ouvrir cette adresse (une vidéo YouTube).
    Open(u32, String),
    /// Lancer ce script (temps, pause).
    Eval(u32, String),
}

/// État rapporté par une page.
#[derive(Clone, Debug, PartialEq)]
pub struct Page {
    /// Vidéo YouTube ouverte (d'après l'adresse), s'il y en a une.
    pub video: Option<String>,
    /// Temps de la vidéo ; négatif s'il n'est pas sûr (pas de vidéo, changement en cours).
    pub t: f32,
    pub paused: bool,
    /// Une pub YouTube passe. (v293) Ou un Short attend le regard pour démarrer.
    pub ad: bool,
    /// (v293) Une vraie pub passe (pas l'attente du regard) : sur un Short, les autres
    /// l'attendent.
    pub vraie_pub: bool,
    /// (v246) La page est un Short du site de YouTube.
    pub short: bool,
    /// (v253) La vidéo est finie.
    pub ended: bool,
    /// (v253) La file que montre la page du lecteur (numéros séparés par des virgules) ;
    /// `None` : la page n'en montre pas (ce n'est pas le lecteur).
    pub file: Option<String>,
    /// (v353) Durée de la vidéo (secondes) ; 0 : pas connue.
    pub d: f32,
    /// (v353) L'heure de la page quand elle a pris ce temps (`Date.now()`, millisecondes) :
    /// le jeu sait à la milliseconde depuis quand il date (même horloge, même PC).
    pub n: Option<f64>,
    /// (v489) L'agent de suivi de la page tient la vidéo (il la cale, il la débloque) : ce
    /// qu'elle fait à cet instant n'est pas un geste du joueur.
    pub tenu: bool,
}

/// (v353) Une page amenée au temps partagé plus de `RECALE_MAX` fois en
/// `RECALE_FENETRE_S` secondes (elle n'arrive pas à suivre, ou un lecteur qui repart de
/// zéro) : on la laisse `ABANDON_S` secondes sans plus la recaler.
const RECALE_MAX: u32 = 3;
const RECALE_FENETRE_S: f32 = 20.0;
const ABANDON_S: f32 = 30.0;
/// (v353) À moins de tant de la fin (secondes), la vidéo partagée est finie : rien n'y
/// ramène plus une page (un lecteur relancé à la fin repart de zéro).
const FIN_S: f32 = 0.5;
/// (v355) Une page qui passe d'elle-même à une autre vidéo (sans ordre du joueur : ses clics
/// sur une vidéo en sont) à moins de tant de la fin (secondes) y est passée par la lecture
/// automatique du site, même sans avoir eu le temps de dire « finie ».
const AUTO_FIN_S: f32 = 2.5;

/// (v355) La page est-elle à la fin de sa vidéo (finie, ou à moins de `AUTO_FIN_S`) ?
fn au_bout_de_sa_video(p: &Page) -> bool {
    p.ended || (!p.ad && p.d > 1.0 && p.t >= 0.0 && p.t >= p.d - AUTO_FIN_S)
}
/// (v353) Les écrans d'un joueur toujours là (vu près de nous) restent tant de secondes sans
/// nouvelle annonce (une annonce perdue, un jeu qui charge) : sa page ne se ferme pas, et ne
/// se rouvre donc pas sur une pub.
const PRESENT_EXPIRE_S: f32 = 60.0;

/// (v390) La pub d'un autre sur la vidéo d'un écran, vue d'ici.
#[derive(Clone, Copy, Debug, Default)]
struct PubAutre {
    /// Sans nouvelle depuis tant de secondes : oubliée au-delà de `PUB_OUBLI_S`.
    age: f32,
    /// Elle fait attendre depuis tant de secondes : au-delà de `PUB_MAX_S`, plus personne ici
    /// ne l'attend (même si elle est encore redite : un jeu d'avant la v390 la redit jusqu'à
    /// sa fin).
    duree: f32,
}

/// (v390) Les écrans dont la vidéo attend la pub d'un autre (une qui fait attendre depuis
/// moins de `PUB_MAX_S`).
fn attendus(attentes: &HashMap<u32, (String, HashMap<String, PubAutre>)>) -> HashSet<u32> {
    attentes
        .iter()
        .filter(|(_, (_, qui))| qui.values().any(|p| p.duree < PUB_MAX_S))
        .map(|(id, _)| *id)
        .collect()
}

/// Vidéo partagée d'un écran, telle qu'on la connaît ici.
struct Track {
    video: Video,
    /// Depuis combien de temps `video.t` est le temps de la vidéo (secondes).
    age: f32,
    /// Rang déjà amené dans la page, et dernière vidéo ouverte pour lui.
    applied: Option<(u32, String)>,
    applied_video: Option<String>,
    /// La page se met à jour : ce qu'elle rapporte n'est pas un geste (secondes).
    settle: f32,
    /// Depuis la dernière réponse à qui avait plus ancien (secondes).
    corrected: f32,
    /// Vidéo changée ici avant que sa page en donne le temps : il partira dès qu'elle le
    /// donne.
    guess: bool,
    /// Vidéo ouverte pour elle : la page sera recalée au plus près une fois chargée.
    fine: bool,
    /// (v291) Personne d'autre près de l'écran (à la dernière mise à jour) : quitter la
    /// vidéo pour un autre site la met alors en pause ; avec d'autres, elle continue pour eux.
    seul: bool,
    /// (v293) Arrivé sur ce Short déjà commencé : nos pubs n'arrêtent personne.
    arrivant: bool,
    /// (v293) Notre pub sur ce Short est dite aux autres, et dans combien de temps la redire.
    pub_dite: bool,
    pub_dans: f32,
    /// (v293) Notre page attend la fin de la pub d'un autre (Short en pause, temps arrêté).
    en_attente: bool,
    /// (v390) Depuis combien de temps notre pub passe (secondes, 0 sans pub) ; et si elle
    /// retient encore les autres et notre temps partagé (moins de `PUB_MAX_S`).
    ma_pub_s: f32,
    pub_retient: bool,
    /// (v353) Durée de la vidéo, dite par la page quand elle la montre (0 : pas connue), et
    /// de quelle vidéo : le temps partagé s'arrête à la fin, jamais au-delà.
    duree: f32,
    duree_de: String,
    /// (v353) La première durée dite pour cette vidéo : une durée qui grandit (un direct, dont
    /// la « durée » est le temps écoulé depuis son début) n'est pas une fin.
    duree0: f32,
    /// (v353) Recalages de la page depuis le début de la fenêtre (et ce qu'il en reste), et
    /// le temps sans plus la recaler (voir `RECALE_MAX`).
    recale_n: u32,
    recale_fenetre: f32,
    abandon: f32,
    /// (v354) Nouveau venu sur une vidéo longue : le temps qu'il lit avec les autres (au bout
    /// de `ARRIVANT_PHASE_S`, ses pubs font attendre comme celles de tous).
    en_phase: f32,
    /// (v354) La vidéo que la page a lancée toute seule après la fin (lecture automatique du
    /// site) et qu'on ignore. (v355) Jamais partagée ni ajoutée à la playlist.
    auto_ignoree: Option<String>,
    /// (v355) …et à mettre en pause dans la page, dès qu'elle y joue (pas pendant une pub).
    auto_pause: bool,
    /// (v441) Plus rien en cours sur l'écran : la vidéo que montrait la page, envoyée à
    /// l'accueil. Le temps qu'elle la quitte, ce qu'elle en dit n'en refait pas la vidéo de
    /// l'écran (oublié dès qu'elle montre autre chose).
    retiree: Option<String>,
    /// (v489) La dernière consigne dite à l'agent de suivi de la page (voir [`Consigne`]), et
    /// depuis quand ; l'époque du dernier calage demandé (l'heure où il l'a été : l'agent ne
    /// se cale qu'une fois par époque).
    dit: Option<Consigne>,
    dit_age: f32,
    epoque: f64,
    /// (v489) La page vient d'être ouverte sur la vidéo : sa consigne lui est redite jusqu'à
    /// ce qu'elle soit là (ce qu'il en reste, et dans combien de temps la redire).
    ouvre: f32,
    ouvre_dans: f32,
    /// (v489) La part de la prochaine image qui s'est écoulée avant que `video.t` soit pris,
    /// et qui ne lui est donc pas ajoutée : toute (1) quand il vient d'une page d'ici (son
    /// rapport est daté, ramené à l'heure de l'image), la moitié quand il vient d'un message
    /// reçu pendant l'image (on ne sait pas quand). Avant, l'image entière était comptée : la
    /// vidéo partagée partait en avance d'une image sur la page qui la donnait.
    saute: f32,
}

/// (v354) Un nouveau venu redevient un joueur comme les autres après tant de secondes de
/// lecture avec eux.
const ARRIVANT_PHASE_S: f32 = 10.0;

impl Track {
    /// (v353) Une vidéo partagée connue ici, rien encore d'amené dans la page.
    fn new(video: Video) -> Self {
        Track {
            video,
            age: 0.0,
            applied: None,
            applied_video: None,
            settle: 0.0,
            corrected: CORRECT_S,
            guess: false,
            fine: false,
            seul: true,
            arrivant: false,
            pub_dite: false,
            pub_dans: 0.0,
            en_attente: false,
            ma_pub_s: 0.0,
            pub_retient: false,
            duree: 0.0,
            duree_de: String::new(),
            duree0: 0.0,
            recale_n: 0,
            recale_fenetre: 0.0,
            abandon: 0.0,
            en_phase: 0.0,
            auto_ignoree: None,
            auto_pause: false,
            retiree: None,
            dit: None,
            dit_age: 0.0,
            epoque: 0.0,
            ouvre: 0.0,
            ouvre_dans: 0.0,
            saute: 1.0,
        }
    }

    /// (v353) Durée de la vidéo partagée, si sa page l'a dite (0 sinon, ou un direct : sa
    /// durée grandit).
    fn duree(&self) -> f32 {
        if self.duree_de == self.video.id && (self.duree - self.duree0).abs() <= 2.0 {
            self.duree
        } else {
            0.0
        }
    }

    /// Temps de la vidéo partagée maintenant ; (v353) jamais après sa fin.
    fn now(&self) -> f32 {
        let t = self.video.t + if self.video.paused { 0.0 } else { self.age };
        match self.duree() {
            d if d > 0.0 => t.min(d),
            _ => t,
        }
    }

    /// (v353) La vidéo partagée est-elle au bout (finie pour tous) ?
    fn au_bout(&self) -> bool {
        let d = self.duree();
        d > 0.0 && self.now() >= d - FIN_S
    }

    fn at_now(&self) -> Video {
        self.at(0.0)
    }

    /// (v353) La vidéo partagée telle qu'elle sera dans `plus` secondes (un message qui part :
    /// le temps qu'il arrive), jamais après sa fin.
    fn at(&self, plus: f32) -> Video {
        let mut t = self.now();
        if !self.video.paused {
            t += plus;
            if self.duree() > 0.0 {
                t = t.min(self.duree());
            }
        }
        Video {
            t: t.clamp(0.0, MAX_T),
            ..self.video.clone()
        }
    }
}

/// Dernier état rapporté par une page, et depuis combien de temps (secondes).
struct Seen {
    page: Page,
    age: f32,
}

/// Écrans d'un autre joueur.
struct Remote {
    owner: String,
    screens: Vec<Placed>,
    age: f32,
}

/// Regarder ensemble : écrans des autres et vidéos partagées.
pub struct Party {
    tracks: HashMap<u32, Track>,
    pages: HashMap<u32, Seen>,
    /// Écrans des autres, par pseudo (minuscules).
    remote: HashMap<String, Remote>,
    /// Écrans annoncés à chaque joueur la dernière fois (pseudo en minuscules).
    told: HashMap<String, Vec<u32>>,
    announce_in: f32,
    /// Ses écrans ont changé : annoncés tout de suite.
    dirty: bool,
    /// Vidéos changées ici, à dire aux joueurs proches.
    changed: Vec<u32>,
    /// Réponses à faire : (joueur, écran).
    corrections: Vec<(String, u32)>,
    out: Vec<(Vec<String>, Vec<u8>)>,
    /// (v293) Pubs des autres sur le Short d'un écran : (le Short, qui (minuscules) → depuis
    /// quand sans nouvelle ; (v390) et depuis quand elle fait attendre).
    attentes: HashMap<u32, (String, HashMap<String, PubAutre>)>,
    /// (v318) Origine de la partie (`World::origin_blocks`) : les écrans d'ici en comptent ;
    /// ceux qui partent sur le réseau, et leurs numéros, sont à leur place absolue (deux
    /// joueurs dont les parties comptent depuis des origines différentes parlent des mêmes
    /// écrans).
    origin: [i32; 3],
    /// (v353) Le temps qu'un message met à partir d'ici jusqu'au relais (la moitié de l'aller
    /// et retour, secondes) : ajouté au temps d'une vidéo qui part, et compté à une vidéo
    /// reçue (le relais jusqu'ici) ; chacun compte sa moitié du chemin.
    latence: f32,
    /// (v353) L'heure (millisecondes, `Date.now()` des pages) de cette image : l'âge exact de
    /// ce que disent les pages (`Page::n`).
    horloge_ms: Option<f64>,
    /// (v353) Demandes de retirer un de nos écrans (son numéro ici), et de qui : le jeu
    /// vérifie que c'est un ami ou un OP (voir `take_casses`).
    casses: Vec<(String, u32)>,
    /// (v353) Écrans d'un autre dont on a demandé le retrait : cachés ici le temps qu'il
    /// réponde (il les retire de son annonce), et revenus s'il ne le fait pas.
    cachees: HashMap<u32, f32>,
    /// (v461) Écrans des autres que garde le monde (son relais), avec qui les a posés, à leur
    /// place ici (`set_monde`) : montrés et partagés comme ceux des joueurs proches, même
    /// quand celui qui les a posés n'est pas là.
    monde: Vec<(Placed, String)>,
    /// (v509) La cadence de chaque écran (numéro ici) reçue de son meneur : son pseudo en
    /// minuscules, la cadence, et depuis combien de secondes elle vaut (le chemin depuis le
    /// relais compris).
    cadences: HashMap<u32, (String, crate::machines::Cadence, f32)>,
    /// (v509) Tests de machines reçus : de qui, le bloc ici, lancé ou arrêté, son heure commune
    /// maintenant (à son arrivée ici).
    essais: Vec<(String, [i32; 3], bool, f64)>,
}

/// (v353) Un écran dont on a demandé le retrait reste caché tant de secondes au plus.
const CACHE_S: f32 = 3.0;

/// (v318) L'écran `s` (compté depuis `origin`) à sa place absolue, sur la carte bouclée : ce
/// qui part sur le réseau ; son numéro (`Placed::id`) est celui que tous connaissent.
fn abs_placed(s: &Placed, origin: [i32; 3]) -> Placed {
    let w = minelib_world::lap::wrap_block;
    Placed {
        block: [
            w(s.block[0] as i64 + origin[0] as i64),
            s.block[1],
            w(s.block[2] as i64 + origin[2] as i64),
        ],
        ..*s
    }
}

/// (v318) L'écran absolu `s` (reçu), compté depuis `origin` : le plus proche d'elle sur la
/// carte bouclée.
fn local_placed(s: &Placed, origin: [i32; 3]) -> Placed {
    let w = minelib_world::lap::wrap_block;
    Placed {
        block: [
            w(s.block[0] as i64 - origin[0] as i64),
            s.block[1],
            w(s.block[2] as i64 - origin[2] as i64),
        ],
        ..*s
    }
}

/// (v509) Un bloc d'ici (compté depuis `origin`) à sa place absolue, sur la carte bouclée.
fn abs_block(b: [i32; 3], origin: [i32; 3]) -> [i32; 3] {
    let w = minelib_world::lap::wrap_block;
    [
        w(b[0] as i64 + origin[0] as i64),
        b[1],
        w(b[2] as i64 + origin[2] as i64),
    ]
}

/// (v509) Un bloc absolu (reçu), compté depuis `origin`.
fn local_block(b: [i32; 3], origin: [i32; 3]) -> [i32; 3] {
    let w = minelib_world::lap::wrap_block;
    [
        w(b[0] as i64 - origin[0] as i64),
        b[1],
        w(b[2] as i64 - origin[2] as i64),
    ]
}

/// (v509) La cadence que dit un message (`Msg::Cadence`), si elle est possible : tempo de 50 à
/// 230 par minute (celui de l'oreille), au plus 4 s depuis le temps fort, une phase d'un tour,
/// trois couleurs au plus, une clarté de 1 au plus.
#[allow(clippy::too_many_arguments)]
fn cadence_of(
    beats: u32,
    since: f32,
    bpm: f32,
    phase: f32,
    levels: [u8; 3],
    colors: &[[u8; 3]],
    dark: bool,
    scene: f32,
) -> Option<crate::machines::Cadence> {
    let ok = (50.0..=230.0).contains(&bpm)
        && (0.0..=crate::machines::Cadence::AHEAD_MAX).contains(&since)
        && (0.0..=std::f32::consts::TAU + 1e-3).contains(&phase)
        && colors.len() <= 3
        && scene.is_finite()
        && scene <= 1.0;
    if !ok {
        return None;
    }
    let f = |k: [u8; 3]| {
        [
            k[0] as f32 / 255.0,
            k[1] as f32 / 255.0,
            k[2] as f32 / 255.0,
        ]
    };
    let palette = colors.first().map(|&first| {
        let at = |i: usize| f(colors.get(i).copied().unwrap_or(first));
        crate::machines::Palette {
            colors: [at(0), at(1), at(2)],
            count: colors.len(),
        }
    });
    Some(crate::machines::Cadence {
        beats,
        since,
        bpm,
        phase: phase.min(std::f32::consts::TAU),
        levels: [
            levels[0] as f32 / 255.0,
            levels[1] as f32 / 255.0,
            levels[2] as f32 / 255.0,
        ],
        palette,
        dark,
        scene: (scene >= 0.0).then_some(scene),
    })
}

impl Party {
    pub fn new() -> Self {
        Self {
            tracks: HashMap::new(),
            pages: HashMap::new(),
            remote: HashMap::new(),
            told: HashMap::new(),
            announce_in: 0.0,
            dirty: false,
            changed: Vec::new(),
            corrections: Vec::new(),
            out: Vec::new(),
            attentes: HashMap::new(),
            origin: [0; 3],
            latence: 0.0,
            horloge_ms: None,
            casses: Vec::new(),
            cadences: HashMap::new(),
            essais: Vec::new(),
            cachees: HashMap::new(),
            monde: Vec::new(),
        }
    }

    /// (v461) Les écrans des autres que garde le monde (`Session::sync_world_screens`), à leur
    /// place ici, avec qui les a posés.
    pub fn set_monde(&mut self, monde: &[(Placed, String)]) {
        if self.monde != monde {
            self.monde = monde.to_vec();
        }
    }

    /// (v461) L'écran `id` est annoncé par un joueur présent (pas seulement gardé par le
    /// monde) : c'est à lui qu'on demande de le retirer (`casse`).
    pub fn annonce(&self, id: u32) -> bool {
        self.remote.values().any(|r| r.screens.iter().any(|s| s.id() == id))
    }

    /// (v318) La partie compte depuis `origin` (`World::origin_blocks`).
    pub fn set_origin(&mut self, origin: [i32; 3]) {
        self.origin = origin;
    }

    /// (v353) L'aller et retour jusqu'au relais (millisecondes, `BuildNet::ping`) : un
    /// message met la moitié pour y aller, la moitié pour en revenir chez celui qui le reçoit.
    pub fn set_ping(&mut self, ms: u32) {
        self.latence = (ms.min(5000) as f32 / 2000.0).max(0.0);
    }

    /// (v353) L'heure de cette image (millisecondes depuis 1970, l'horloge des pages).
    pub fn set_horloge(&mut self, ms: f64) {
        self.horloge_ms = Some(ms);
    }

    /// (v353) Demande à `owner` de retirer son écran `id` (un de ceux qu'on voit de lui) :
    /// on est son ami, ou OP. Il est caché ici le temps qu'il réponde.
    pub fn casse(&mut self, owner: &str, id: u32) {
        let o = self.origin;
        let Some(s) = self
            .remote
            .get(&owner.to_lowercase())
            .and_then(|r| r.screens.iter().find(|s| s.id() == id))
            .copied()
        else {
            return;
        };
        self.cachees.insert(id, 0.0);
        self.send(vec![owner.to_string()], &Msg::Casse { screen: abs_placed(&s, o).id() });
        log::info!("regarder ensemble : écran {id} de {owner}, retrait demandé");
    }

    /// (v353) Les demandes de retirer un de nos écrans reçues depuis la dernière fois : (qui,
    /// numéro de l'écran ici). Le jeu vérifie que c'est un ami ou un OP avant de le retirer.
    pub fn take_casses(&mut self) -> Vec<(String, u32)> {
        std::mem::take(&mut self.casses)
    }

    /// (v318) Le numéro, ici, de l'écran dont le numéro absolu (sur le réseau) est `wire` :
    /// un des siens (`local`) ou un de ceux des autres.
    fn local_id(&self, wire: u32, local: &[Placed]) -> Option<u32> {
        let o = self.origin;
        local
            .iter()
            .chain(self.remote.values().flat_map(|r| r.screens.iter()))
            .chain(self.monde.iter().map(|(s, _)| s))
            .find(|s| abs_placed(s, o).id() == wire)
            .map(Placed::id)
    }

    /// Hors ligne : on oublie tout.
    pub fn clear(&mut self) {
        if !self.tracks.is_empty()
            || !self.remote.is_empty()
            || !self.told.is_empty()
            || !self.monde.is_empty()
        {
            *self = Self::new();
        }
    }

    /// Écrans des autres joueurs à montrer, avec leur propriétaire (sans ceux qui sont à la
    /// place d'un des siens ; au plus 64), puis (v461) ceux que garde le monde (au plus 64 de
    /// plus).
    pub fn screens(&self, local: &[Placed]) -> Vec<(Placed, String)> {
        let mut ids: HashSet<u32> = local.iter().map(Placed::id).collect();
        let mut owners: Vec<&Remote> = self.remote.values().collect();
        owners.sort_by(|a, b| a.owner.cmp(&b.owner));
        let mut out = Vec::new();
        for r in owners {
            for s in &r.screens {
                // (v353) Pas ceux dont on attend le retrait.
                if self.cachees.contains_key(&s.id()) {
                    continue;
                }
                if out.len() < MAX_REMOTE && ids.insert(s.id()) {
                    out.push((*s, r.owner.clone()));
                }
            }
        }
        // (v461) Ceux que garde le monde, de joueurs absents (ou pas encore annoncés).
        let max = out.len() + MAX_REMOTE;
        for (s, owner) in &self.monde {
            if self.cachees.contains_key(&s.id()) {
                continue;
            }
            if out.len() < max && ids.insert(s.id()) {
                out.push((*s, owner.clone()));
            }
        }
        out
    }

    /// Ses écrans ont changé (posé, cassé) : les joueurs proches le savent tout de suite.
    pub fn screens_changed(&mut self) {
        self.dirty = true;
    }

    /// La page de l'écran `id` rapporte son état (`{"u":…,"t":…,"p":…,"a":…,"i":…}`). Un
    /// geste du joueur (vidéo lancée, mise en pause, avancée, changée) devient la vidéo
    /// partagée de l'écran, avec le rang suivant.
    ///
    /// (v353) `peut` : le joueur peut se servir de cet écran (le sien, celui d'un ami, ou il
    /// est OP). Sinon, ce que fait sa page n'est jamais un geste : elle est ramenée à la vidéo
    /// partagée (une page passée toute seule à une autre vidéo la rouvre). La suivante de la
    /// file, quand la vidéo est finie, vient pour tous de qui la voit finir le premier.
    pub fn observe(&mut self, id: u32, json: &str, me: &str, peut: bool) {
        let Some(page) = parse_page(json) else {
            return;
        };
        // (v353) Depuis quand la page a pris ce temps, à la milliseconde (même horloge).
        let age = match (page.n, self.horloge_ms) {
            (Some(n), Some(h)) => (((h - n) / 1000.0) as f32).clamp(0.0, 5.0),
            _ => 0.0,
        };
        let prev = self.pages.insert(
            id,
            Seen {
                page: page.clone(),
                age,
            },
        );
        // (v489) L'agent de suivi de la page tient la vidéo (il la cale sur la vidéo partagée,
        // ou la débloque : en pause un instant, puis relancée) : rien de ce qu'elle rapporte
        // alors, ni juste après, n'est un geste du joueur.
        if page.tenu {
            if let Some(t) = self.tracks.get_mut(&id) {
                t.settle = t.settle.max(SETTLE_EVAL_S);
            }
        }
        // (v353) La durée de la vidéo partagée, quand la page la montre (pas pendant une pub :
        // c'est alors celle de la pub).
        if let Some(t) = self.tracks.get_mut(&id) {
            if page.d > 1.0 && !page.ad && page.video.as_deref() == Some(t.video.id.as_str()) {
                if t.duree_de != t.video.id {
                    t.duree0 = page.d.min(MAX_T);
                }
                t.duree = page.d.min(MAX_T);
                t.duree_de.clone_from(&t.video.id);
            }
            // (v441) La page a quitté la vidéo retirée (elle est à l'accueil, ou ailleurs) :
            // plus rien à ignorer.
            if t.retiree.is_some() && page.video != t.retiree {
                t.retiree = None;
            }
        }
        // (v253) La vidéo partagée est finie ici : la suivante de la file, pour tous.
        if page.ended
            && self.tracks.get(&id).is_some_and(|t| {
                page.video.as_deref() == Some(t.video.id.as_str()) && !t.video.queue.is_empty()
            })
        {
            self.advance(id, me);
            return;
        }
        // (v302) Le site est passé tout seul à une autre vidéo au bout de celle de la page
        // (lecture automatique de YouTube ou de Dailymotion ; les clics du joueur sur une vidéo
        // sont des ordres, pas des changements de la page) : au bout de la vidéo partagée, la
        // suivante de la playlist vient, s'il y en a une. (v355) Sinon, la vidéo que le site a
        // lancée n'est jamais partagée ni ajoutée à la playlist (demande du propriétaire : c'était
        // une vidéo des recommandations personnelles de chacun ; en v354, celle de qui avait
        // touché l'écran en dernier venait pour tous) : la vidéo de l'écran reste finie, et
        // celle-là est mise en pause dans la page (après sa pub, qui n'est pas touchée). La page
        // annule d'elle-même le compte à rebours de YouTube (`edge::scripts`) : ceci, si elle est
        // passée quand même. Vu dès le premier rapport de la nouvelle vidéo, sa pub comprise
        // (avant, une pub au début la faisait prendre pour un geste). Aussi à moins de
        // `AUTO_FIN_S` de la fin sans avoir dit « finie » (sans compte à rebours).
        // (Pas les Shorts : ils tournent en boucle, et glisser au suivant, souvent à la fin, est
        // un geste.)
        if let Some(t) = self.tracks.get(&id).filter(|_| !page.short) {
            let de_la_fin = prev.as_ref().filter(|s| {
                !s.page.short
                    && au_bout_de_sa_video(&s.page)
                    && s.page.video.is_some()
                    && s.page.video != page.video
            });
            let autre = page.video.as_ref().is_some_and(|v| *v != t.video.id);
            if let Some(avant) = de_la_fin.filter(|_| autre && t.auto_ignoree != page.video) {
                let finie = avant.page.video.as_deref() == Some(t.video.id.as_str());
                if finie && !t.video.queue.is_empty() {
                    self.advance(id, me);
                    return;
                }
                if let Some(t) = self.tracks.get_mut(&id) {
                    log::info!(
                        "regarder ensemble : écran {id}, lecture automatique du site ({}) ignorée : \
                         ni partagée ni dans la playlist, mise en pause",
                        page.video.as_deref().unwrap_or("?")
                    );
                    t.auto_ignoree.clone_from(&page.video);
                    t.auto_pause = true;
                }
                return;
            }
        }
        // La page se met à jour : ce rapport n'est pas un geste. Elle a fini dès qu'elle
        // montre la vidéo partagée (même vidéo, même pause, même temps ; une vidéo qu'on
        // vient d'ouvrir est recalée ensuite).
        if let Some(t) = self.tracks.get_mut(&id).filter(|t| t.settle > 0.0) {
            let done = !page.ad
                && page.t >= 0.0
                && page.video.as_deref() == Some(t.video.id.as_str())
                && page.paused == t.video.paused
                && (t.fine || (page_now(&page, age) - t.now()).abs() <= FINE_S + 0.5);
            if done {
                t.settle = 0.0;
            }
            return;
        }
        if page.ad {
            return;
        }
        // (v293) La page attend la pub d'un autre : sa pause n'est pas un geste.
        if self.tracks.get(&id).is_some_and(|t| t.en_attente) {
            return;
        }
        // (v353) Pas le droit de se servir de cet écran : rien de ce que fait la page n'est un
        // geste. Partie toute seule sur une autre vidéo (lecture automatique), elle rouvre la
        // vidéo partagée ; le reste (temps, pause) est recalé par `update`.
        if !peut {
            if let Some(t) = self.tracks.get_mut(&id) {
                let ailleurs = page.video.as_ref().is_some_and(|v| *v != t.video.id);
                // (v355) Pas la lecture automatique du site (mise en pause plus haut) : rouverte,
                // la vidéo finie repartait de sa fin, et le site relançait la suivante. (v441) Ni
                // la vidéo retirée, que la page quitte déjà pour l'accueil.
                if ailleurs
                    && t.applied_video.is_some()
                    && t.auto_ignoree != page.video
                    && t.retiree != page.video
                {
                    log::info!(
                        "regarder ensemble : écran {id}, page partie sur une autre vidéo sans droit : {} rouverte",
                        t.video.id
                    );
                    t.applied = None;
                    t.applied_video = None;
                }
            }
            return;
        }
        let track = self.tracks.get(&id);
        let shared = track.map(|t| t.video.id.clone());
        // Vidéo changée ici avant d'en avoir le temps : on le donne dès qu'on l'a.
        if track.is_some_and(|t| t.guess) && page.video == shared && page.t >= 0.0 {
            if let Some(v) = page.video.clone() {
                self.local(id, v, page_now(&page, age), page.paused, page.short, me);
            }
            return;
        }
        let before = prev.as_ref().and_then(|p| p.page.video.clone());
        let Some(v) = page.video.clone() else {
            // Accueil, recherche, autre site : rien ne se partage. (v291) Mais quitter la
            // vidéo partagée pour un autre site la met en pause là où elle en était (demande
            // du propriétaire) : un clic sur elle dans la playlist la reprend à cet endroit.
            // Seulement sans personne d'autre près de l'écran : avec d'autres, elle continue
            // pour eux, et le clic ramène la page au moment où ils en sont.
            if before.is_some() && before == shared {
                if let Some(t) = self.tracks.get(&id).filter(|t| !t.video.paused && t.seul) {
                    let (vid, at, short) = (t.video.id.clone(), t.now(), t.video.short);
                    log::info!("regarder ensemble : écran {id}, page partie ailleurs : {vid} en pause à {at:.1} s");
                    self.local(id, vid, at, true, short, me);
                }
            }
            return;
        };
        if Some(&v) != shared.as_ref() {
            // (v354) La vidéo que la page a lancée toute seule après la fin, et qu'on ignore.
            // (v441) Ou la vidéo retirée, que la page montre encore le temps d'aller à l'accueil.
            if self
                .tracks
                .get(&id)
                .is_some_and(|t| t.auto_ignoree.as_ref() == Some(&v) || t.retiree.as_ref() == Some(&v))
            {
                return;
            }
            // Une autre vidéo ouverte sur cette page (clic, vidéo suivante, `/yt`). (v300) Aussi
            // quand la page la montrait déjà mais en attendant (pub, regard, chargement) : la
            // première vidéo lue n'était jamais partagée (ni dans la playlist) si elle avait
            // attendu le regard avant de démarrer.
            let deja = prev.as_ref().is_some_and(|s| {
                s.page.video.as_ref() == Some(&v) && !s.page.ad && s.page.t >= 0.0
            });
            if !deja {
                self.local(id, v, page_now(&page, age), page.paused, page.short, me);
            }
            return;
        }
        // Même vidéo : lancée, mise en pause, avancée ou reculée ?
        let Some(prev) = prev else {
            return;
        };
        let p = &prev.page;
        if before.as_ref() != Some(&v) || p.ad || p.t < 0.0 || page.t < 0.0 {
            return;
        }
        // (v354) Arriver à la fin n'est pas un geste (la page se met en pause d'elle-même) :
        // la vidéo partagée reste celle de qui l'a donnée (la lecture automatique qui suit
        // vient de lui).
        if page.ended {
            return;
        }
        // (v353) Le temps écoulé entre les deux rapports, à la milliseconde quand la page les
        // date (sinon : depuis le précédent, ici).
        let elapsed = if p.paused {
            0.0
        } else {
            match (page.n, p.n) {
                (Some(a), Some(b)) => (((a - b) / 1000.0) as f32).max(0.0),
                _ => prev.age,
            }
        };
        let jumped = page.t > p.t + elapsed + JUMP_FWD_S || page.t < p.t - JUMP_BACK_S;
        if page.paused != p.paused || jumped {
            self.local(id, v, page_now(&page, age), page.paused, page.short, me);
        }
    }

    /// Geste du joueur sur la page de l'écran `id` : nouvelle vidéo partagée.
    fn local(&mut self, id: u32, video: String, t: f32, paused: bool, short: bool, me: &str) {
        let seq = self
            .tracks
            .get(&id)
            .map_or(1, |t| t.video.seq.saturating_add(1))
            .min(SEQ_MAX - 1);
        let by: String = me.chars().take(32).collect();
        // (v291) Une autre vidéo ouverte sur la page : celle d'avant passe dans les vues ;
        // la playlist reste (une page Google ou un autre site n'y touchent pas).
        let avant = self.tracks.get(&id).map(|t| &t.video);
        let mut lus = avant.map(|v| v.lus.clone()).unwrap_or_default();
        // (v302) Glisser d'un Short à l'autre ne remplit pas la playlist de Shorts vus : seul
        // le dernier reste (celui en cours). (v441) Plus rien en cours : rien n'y passe.
        if let Some(v) = avant.filter(|v| v.id != video && !v.arretee() && !(v.short && short)) {
            lus.push(v.id.clone());
        }
        let mut video = Video {
            id: video,
            t: t.clamp(0.0, MAX_T),
            paused,
            seq,
            by: by.clone(),
            short,
            queue: avant.map(|v| v.queue.clone()).unwrap_or_default(),
            lus,
        };
        video.rogne();
        let (duree, duree_de, duree0) = self.duree_connue(id);
        self.tracks.insert(
            id,
            Track {
                applied: Some((seq, by)),
                applied_video: Some(video.id.clone()),
                guess: t < 0.0,
                duree,
                duree_de,
                duree0,
                ..Track::new(video)
            },
        );
        self.changed.push(id);
    }

    /// (v353) La durée connue de la vidéo de l'écran `id` (pour la garder quand sa vidéo
    /// partagée est refaite : un geste sur la même vidéo).
    fn duree_connue(&self, id: u32) -> (f32, String, f32) {
        self.tracks
            .get(&id)
            .map_or((0.0, String::new(), 0.0), |t| (t.duree, t.duree_de.clone(), t.duree0))
    }

    /// (v253) Nouvelle vidéo partagée de l'écran `id` donnée par `me` (rang suivant) : la
    /// page sera amenée à elle par `update`, comme pour une vidéo reçue.
    fn give(&mut self, id: u32, video: Video) {
        let (duree, duree_de, duree0) = self.duree_connue(id);
        self.tracks.insert(
            id,
            Track {
                duree,
                duree_de,
                duree0,
                ..Track::new(video)
            },
        );
        self.changed.push(id);
    }

    /// (v300) La même vidéo, changée ici (pause ou reprise depuis la playlist) : la page, qui
    /// la montre déjà, y est amenée sans être rechargée (temps et pause), comme pour un geste
    /// reçu d'un autre.
    fn change(&mut self, id: u32, video: Video) {
        if let Some(t) = self.tracks.get_mut(&id) {
            t.video = video;
            t.age = 0.0;
            t.saute = 1.0;
            t.applied = None;
            self.changed.push(id);
        }
    }

    fn next_seq(&self, id: u32) -> u32 {
        self.tracks
            .get(&id)
            .map_or(1, |t| t.video.seq.saturating_add(1))
            .min(SEQ_MAX - 1)
    }

    /// (v253) La vidéo de l'écran `id` est finie : la première de la file la remplace.
    fn advance(&mut self, id: u32, me: &str) {
        let Some(t) = self.tracks.get(&id) else {
            return;
        };
        let mut queue = t.video.queue.clone();
        if queue.is_empty() {
            return;
        }
        let next = queue.remove(0);
        log::info!("regarder ensemble : écran {id}, vidéo finie, suivante de la file : {next}");
        // (v291) La finie reste dans la playlist, avec les vues.
        let mut lus = t.video.lus.clone();
        lus.push(t.video.id.clone());
        let mut video = Video {
            id: next,
            t: 0.0,
            paused: false,
            seq: self.next_seq(id),
            by: me.chars().take(32).collect(),
            short: false,
            queue,
            lus,
        };
        video.rogne();
        self.give(id, video);
    }

    /// (v253) Un ordre de la page de l'écran `id` (JSON du navigateur). Rend ce qu'il faut
    /// faire à la page :
    /// - `{"clic":vidéo}` (une vidéo cliquée sur le site de YouTube) : si une vidéo est en
    ///   cours sur l'écran, la cliquée va au bout de sa file et la page revient à celle en
    ///   cours ; sinon elle s'ouvre ;
    /// - `{"retire":rang,"v":vidéo}` (la croix dans la file) : retirée de la file.
    ///
    /// (v291) Les rangs sont ceux de la playlist entière (vues, en cours, à suivre) :
    /// - `{"joue":rang,"v":vidéo}` (clic sur une vidéo de la playlist) : elle se lance pour
    ///   tous ; celles d'avant comptent comme vues, celles d'après sont à suivre ;
    /// - `{"monte":rang,"v":vidéo}`, `{"descend":rang,"v":vidéo}` (les flèches) : échangée
    ///   avec sa voisine, vues comprises ; celle en cours continue ;
    /// - `{"retire":rang,"v":vidéo}` : retirée ; (v302) celle en cours : la suivante se lance
    ///   à sa place ; (v441) sans suivante, plus rien en cours (`Video::arretee`).
    ///
    /// (v257) `cote` : l'ordre vient de la recherche à côté du lecteur (un autre onglet) ; la
    /// page du lecteur n'a pas bougé, rien n'est rouvert quand la vidéo va dans la file.
    pub fn order(&mut self, id: u32, json: &str, me: &str, cote: bool) -> Option<Act> {
        #[derive(Deserialize)]
        struct Ordre {
            #[serde(default)]
            clic: Option<String>,
            #[serde(default)]
            retire: Option<usize>,
            #[serde(default)]
            joue: Option<usize>,
            #[serde(default)]
            monte: Option<usize>,
            #[serde(default)]
            descend: Option<usize>,
            #[serde(default)]
            reprend: Option<usize>,
            #[serde(default)]
            bascule: Option<usize>,
            #[serde(default)]
            v: Option<String>,
        }
        let o: Ordre = serde_json::from_str(json).ok()?;
        if let Some(vid) = o.clic.filter(|v| valid_id(v)) {
            if cote {
                return self.lance_cote(id, vid, me);
            }
            // (v395) « J'ai cliqué sur une vidéo YouTube, c'est reparti sur [la vidéo] d'avant
            // qui avait été mise en pause, ça aurait dû lancer ma nouvelle vidéo » (le
            // propriétaire, 29/11, 15 h 52). Son journal : la vidéo de l'écran était finie, la
            // page sur la vidéo que le site avait lancée toute seule (ignorée, en pause) ; « finie »
            // n'était vu que sur la page elle-même : le clic est allé au bout de la file, et la
            // page est revenue à la vidéo finie. Comme un clic dans la recherche (v296) : seule une
            // lecture en cours (pas en pause, pas finie, pas un Short) met la cliquée à la suite ;
            // sinon elle se lance pour tous (celle d'avant passe dans les vues).
            let Some(t) = self.tracks.get(&id) else {
                return Some(Act::Open(id, watch_url(&vid, 0.0)));
            };
            // (v441) Plus rien en cours (la vidéo en cours retirée) : la cliquée se lance.
            if t.video.arretee() {
                return self.lance(id, vid, me, "le site");
            }
            if t.video.short || t.video.paused || self.fini(id) {
                if t.video.id == vid {
                    // Déjà celle de l'écran : elle reprend, la page y revient.
                    let k = t.video.lus.len();
                    return self.geste(id, Geste::Reprend, k, &vid, me);
                }
                return self.lance(id, vid, me, "le site");
            }
            // (v354) La page montre déjà celle en cours (un clic sur une vidéo à côté, sur le
            // site de YouTube) : elle n'est pas rechargée (une pub de plus, une coupure).
            let dessus = self
                .pages
                .get(&id)
                .is_some_and(|s| s.page.video.as_deref() == Some(t.video.id.as_str()));
            let retour = (!cote && !dessus).then(|| Act::Open(id, watch_url(&t.video.id, t.now())));
            if t.video.queue.len() >= MAX_FILE || t.video.id == vid {
                return retour;
            }
            let mut video = t.at_now();
            video.queue.push(vid.clone());
            video.seq = self.next_seq(id);
            video.by = me.chars().take(32).collect();
            log::info!("regarder ensemble : écran {id}, {vid} ajoutée à la file ({} en tout)", video.queue.len());
            self.put(id, video);
            return retour;
        }
        let geste = o
            .joue
            .map(|i| (Geste::Joue, i))
            .or(o.monte.map(|i| (Geste::Monte, i)))
            .or(o.descend.map(|i| (Geste::Descend, i)))
            .or(o.retire.map(|i| (Geste::Retire, i)))
            .or(o.reprend.map(|i| (Geste::Reprend, i)))
            .or(o.bascule.map(|i| (Geste::Bascule, i)));
        let (Some((g, i)), Some(vid)) = (geste, o.v) else {
            return None;
        };
        self.geste(id, g, i, &vid, me)
    }

    /// (v291) Un geste sur la playlist de l'écran `id` : la vidéo au rang `i` (de la
    /// playlist entière) doit être `vid`, sinon rien (la playlist a changé entre-temps).
    fn geste(&mut self, id: u32, g: Geste, i: usize, vid: &str, me: &str) -> Option<Act> {
        let t = self.tracks.get(&id)?;
        let (mut l, mut pos) = t.video.liste();
        if l.get(i).map(String::as_str) != Some(vid) {
            return None;
        }
        let mut video = t.at_now();
        video.seq = self.next_seq(id);
        video.by = me.chars().take(32).collect();
        match g {
            Geste::Reprend | Geste::Bascule => {
                if i != pos {
                    return None;
                }
                // Celle en cours, en pause (la page est partie ailleurs, ou mise en pause) :
                // elle reprend pour tous là où elle en était, et la page y revient. Pas en
                // pause : la page seule y revient, au temps de tous. (v300) Un clic sur elle
                // dans la playlist (`bascule`), la page dessus : pause, puis reprise.
                let ici = self
                    .pages
                    .get(&id)
                    .is_some_and(|s| s.page.video.as_deref() == Some(video.id.as_str()));
                // (v302) Finie : un clic la relance depuis le début, pour tous.
                if self.fini(id) {
                    video.t = 0.0;
                    video.paused = false;
                    log::info!("regarder ensemble : écran {id}, {vid} relancée depuis le début");
                    self.change(id, video);
                    return None;
                }
                if !video.paused && !ici {
                    return Some(Act::Open(id, open_url(&video, t.now())));
                }
                if !video.paused && g == Geste::Reprend {
                    return None;
                }
                video.paused = !video.paused;
                log::info!(
                    "regarder ensemble : écran {id}, {vid} {} à {:.1} s",
                    if video.paused { "mise en pause depuis la playlist" } else { "reprise" },
                    video.t
                );
                if ici {
                    self.change(id, video);
                } else {
                    self.give(id, video);
                }
                return None;
            }
            Geste::Joue => {
                if i == pos {
                    return None;
                }
                video.set_liste(l, i);
                video.t = 0.0;
                video.paused = false;
                video.short = false;
                log::info!("regarder ensemble : écran {id}, {vid} lancée depuis la playlist");
                self.give(id, video);
                return None;
            }
            Geste::Monte | Geste::Descend => {
                let j = if g == Geste::Monte { i.checked_sub(1) } else { Some(i + 1) };
                let j = j.filter(|&j| j < l.len())?;
                l.swap(i, j);
                if pos == i {
                    pos = j;
                } else if pos == j {
                    pos = i;
                }
            }
            Geste::Retire => {
                if i == pos {
                    // (v302) Celle en cours retirée : la suivante se lance à sa place (elle ne
                    // va pas dans les vues). (v441) Sans suivante aussi, « quoi qu'il arrive »
                    // (en lecture, en pause, finie, un Short, la page ailleurs) : plus rien en
                    // cours, pour tous ; les vues restent (`Video::arretee`).
                    if video.queue.is_empty() {
                        video.id.clear();
                        video.t = 0.0;
                        video.paused = true;
                        video.short = false;
                        log::info!("regarder ensemble : écran {id}, {vid} retirée, plus rien en cours");
                        self.give(id, video);
                        return None;
                    }
                    video.id = video.queue.remove(0);
                    video.t = 0.0;
                    video.paused = false;
                    video.short = false;
                    log::info!("regarder ensemble : écran {id}, {vid} retirée, {} à la place", video.id);
                    self.give(id, video);
                    return None;
                }
                l.remove(i);
                if i < pos {
                    pos -= 1;
                }
                log::info!("regarder ensemble : écran {id}, {vid} retirée de la playlist");
            }
        }
        // (v441) Plus rien en cours : la playlist reste faite des vues seules.
        if video.arretee() {
            video.set_vues(l);
        } else {
            video.set_liste(l, pos);
        }
        self.put(id, video);
        None
    }

    /// (v259) Une vidéo cliquée dans la recherche ouverte depuis la file allait toujours au
    /// bout de la file. (v292) Demande du propriétaire : elle **se lance**, pour tous, et
    /// reste dans la playlist (celle en cours passe dans les vues, les à suivre restent ; si
    /// elle était déjà à suivre, elle en sort). Rien encore de partagé sur l'écran : la vidéo
    /// que montre la page devient d'abord celle de l'écran (elle sera dans les vues). Une page
    /// sans vidéo du tout ouvre simplement la cliquée.
    ///
    /// (v296) Demande du propriétaire : **si une lecture est déjà en cours** (une vidéo qui
    /// joue, pas en pause ni finie, sur les trois lecteurs, Shorts compris), la cliquée va au
    /// bout de la playlist au lieu de se lancer. Un Short tourne en boucle : la page dit qu'il
    /// est fini à chaque tour (`PAGE_JS`), et la playlist passe alors à la suivante.
    fn lance_cote(&mut self, id: u32, vid: String, me: &str) -> Option<Act> {
        if !self.tracks.contains_key(&id) {
            let page = self.pages.get(&id).map(|s| s.page.clone());
            let Some((cur, p)) = page.and_then(|p| Some((p.video.clone()?, p))) else {
                return Some(Act::Open(id, watch_url(&vid, 0.0)));
            };
            self.local(id, cur, p.t.max(0.0), p.paused, p.short, me);
        }
        let t = self.tracks.get(&id)?;
        let mut video = t.at_now();
        // (v441) Plus rien en cours (la vidéo en cours retirée) : la cliquée se lance.
        if video.arretee() {
            return self.lance(id, vid, me, "la recherche");
        }
        if video.id == vid {
            // Déjà celle en cours : la page y revient (et elle reprend, si en pause).
            return self.geste(id, Geste::Reprend, video.lus.len(), &vid, me);
        }
        let fini = self.pages.get(&id).is_some_and(|s| {
            s.page.ended && s.page.video.as_deref() == Some(video.id.as_str())
        });
        if !video.paused && !fini {
            // Une lecture en cours : au bout de la playlist (pas deux fois de suite la même).
            if video.queue.len() >= MAX_FILE || video.queue.last() == Some(&vid) {
                return None;
            }
            video.queue.push(vid.clone());
            video.seq = self.next_seq(id);
            video.by = me.chars().take(32).collect();
            video.rogne();
            log::info!(
                "regarder ensemble : écran {id}, {vid} ajoutée à la playlist depuis la recherche ({} à suivre)",
                video.queue.len()
            );
            self.put(id, video);
            return None;
        }
        self.lance(id, vid, me, "la recherche")
    }

    /// (v292) La vidéo `vid` se lance pour tous sur l'écran `id` : celle en cours passe dans
    /// les vues, la nouvelle sort de celles à suivre si elle y était. (v395) Aussi pour un clic
    /// sur le site (`order`) quand rien ne joue. `d_ou` : d'où, pour le journal.
    fn lance(&mut self, id: u32, vid: String, me: &str, d_ou: &str) -> Option<Act> {
        let t = self.tracks.get(&id)?;
        let mut video = t.at_now();
        let avant = std::mem::replace(&mut video.id, vid.clone());
        // (v441) Plus rien en cours : rien ne passe dans les vues.
        if !avant.is_empty() {
            video.lus.push(avant);
        }
        if let Some(k) = video.queue.iter().position(|v| *v == vid) {
            video.queue.remove(k);
        }
        video.t = 0.0;
        video.paused = false;
        video.short = false;
        video.seq = self.next_seq(id);
        video.by = me.chars().take(32).collect();
        video.rogne();
        log::info!("regarder ensemble : écran {id}, {vid} lancée depuis {d_ou}");
        self.give(id, video);
        None
    }

    /// (v289) La playlist de l'écran `id`, que son volet montre : (v291) les vues, celle en
    /// cours, celles à suivre, et si celle en cours est en pause. `None` : rien de partagé
    /// sur l'écran. (v302) Et si elle est finie (la page le dit).
    pub fn liste(&self, id: u32) -> Option<Liste<'_>> {
        self.tracks.get(&id).map(|t| Liste {
            lus: &t.video.lus,
            id: &t.video.id,
            queue: &t.video.queue,
            pause: t.video.paused,
            fini: self.fini(id),
        })
    }

    /// (v302) La page de l'écran `id` dit-elle que la vidéo partagée est finie ?
    fn fini(&self, id: u32) -> bool {
        let Some(t) = self.tracks.get(&id).filter(|t| !t.video.arretee()) else { return false };
        // (v353) Ou la vidéo partagée est au bout (sa durée est connue) : un clic la relance
        // depuis le début, pas à la fin (le lecteur repartait de zéro, en boucle). (v395) Ou le
        // site est passé tout seul à une autre vidéo après sa fin (`auto_ignoree`).
        t.au_bout()
            || t.auto_ignoree.is_some()
            || self.pages.get(&id).is_some_and(|s| {
                s.page.ended && s.page.video.as_deref() == Some(t.video.id.as_str())
            })
    }

    /// (v444) « En haut à droite, texte noir sur fond blanc, pendant une pub : “pub, temps
    /// maximum x secondes”, pour tout le monde » (Viendax, 5 décembre). Les écrans dont la vidéo
    /// partagée est retenue par une pub, avec le temps qu'elle peut encore la retenir au plus
    /// (secondes, de `PUB_MAX_S` à 0) : la nôtre quand d'autres regardent l'écran avec nous
    /// (seuls, elle ne retient personne), et celles des autres que notre page attend. Le plus
    /// long reste quand il y en a plusieurs (on reprend quand plus aucune ne retient). Rien de
    /// plus ne part sur le réseau : ce sont les pubs déjà dites (`Msg::Pub`).
    pub fn pubs_qui_retiennent(&self) -> Vec<(u32, f32)> {
        let mut out = Vec::new();
        for (id, t) in &self.tracks {
            let mut reste = (t.pub_retient && !t.seul).then_some(PUB_MAX_S - t.ma_pub_s);
            if let Some((v, qui)) = self.attentes.get(id).filter(|_| avec_pubs(&t.video)) {
                if *v == t.video.id {
                    for p in qui.values().filter(|p| p.duree < PUB_MAX_S) {
                        let r = PUB_MAX_S - p.duree;
                        reste = Some(reste.map_or(r, |x| x.max(r)));
                    }
                }
            }
            if let Some(r) = reste.filter(|r| *r > 0.0) {
                out.push((*id, r.min(PUB_MAX_S)));
            }
        }
        out.sort_by_key(|x| x.0);
        out
    }

    /// (v253) La même vidéo, au même point, avec une autre file : rien à faire à la page
    /// que de lui redonner sa file.
    fn put(&mut self, id: u32, video: Video) {
        if let Some(t) = self.tracks.get_mut(&id) {
            t.applied = Some((video.seq, video.by.clone()));
            t.video = video;
            t.age = 0.0;
            self.changed.push(id);
        }
    }

    /// Message reçu de `from` (dans le canal de la voix). `false` : ce n'est pas un des
    /// nôtres (il est pour la voix). `from_pos` : où est celui qui l'envoie, si on le voit.
    pub fn receive(
        &mut self,
        from: &str,
        data: &[u8],
        from_pos: Option<Vec3>,
        local: &[Placed],
    ) -> bool {
        let Some(body) = data.strip_prefix(&MAGIC[..]) else {
            return false;
        };
        let Some(msg) = minelib_net::game::decode::<Msg>(body) else {
            return true;
        };
        let local_ids: HashSet<u32> = local.iter().map(Placed::id).collect();
        match msg {
            Msg::Screens(list) => {
                let mut autres: Vec<(Placed, Option<Video>)> = Vec::new();
                for s in list.into_iter().take(MAX_PER_MSG) {
                    // (v318) Reçu à sa place absolue : compté depuis l'origine de la partie.
                    let p = local_placed(
                        &Placed {
                            block: s.block,
                            normal: s.normal,
                            facing: s.facing,
                            size: s.size,
                        },
                        self.origin,
                    );
                    // (v458) Un écran qu'on a aussi, à la même place (deux joueurs qui ont les
                    // écrans du monde : chacun l'annonce, avec sa vidéo) : jamais doublé, mais sa
                    // vidéo compte, comme celle d'un `Msg::Video`, même sans savoir où est celui
                    // qui l'annonce. Avant, elle était jetée avec lui : qui arrivait pendant la
                    // vidéo d'un autre restait sur l'accueil jusqu'à son prochain geste (Viendax,
                    // 6 décembre : « ça m'a chargé la page d'accueil au lieu de la vidéo où elle
                    // en était »).
                    if local_ids.contains(&p.id()) {
                        if let Some(v) = s.video {
                            self.offer_annoncee(p.id(), v, from);
                        } else if from_pos.is_some_and(|pos| (center(&p) - pos).length() <= RANGE) {
                            self.sans_video(p.id(), from);
                        }
                        continue;
                    }
                    autres.push((p, s.video));
                }
                // On ne croit un écran que près de celui qui l'annonce.
                let Some(pos) = from_pos else {
                    return true;
                };
                let mut screens: Vec<Placed> = Vec::new();
                for (p, video) in autres {
                    if !valid_place(&p)
                        || (center(&p) - pos).length() > ACCEPT_RANGE
                        || screens.iter().any(|q| q.id() == p.id())
                    {
                        continue;
                    }
                    if let Some(v) = video {
                        self.offer(p.id(), v, from);
                    } else if (center(&p) - pos).length() <= RANGE {
                        self.sans_video(p.id(), from);
                    }
                    screens.push(p);
                }
                self.remote.insert(
                    from.to_lowercase(),
                    Remote {
                        owner: from.to_string(),
                        screens,
                        age: 0.0,
                    },
                );
            }
            Msg::Video { screen, video } => {
                // (v318) Son numéro absolu : celui de l'écran ici (des siens ou des autres).
                if let Some(screen) = self.local_id(screen, local) {
                    self.offer(screen, video, from);
                }
            }
            Msg::Pub { screen, video, on } => {
                let Some(screen) = self.local_id(screen, local) else {
                    return true;
                };
                // Seulement sur le Short que montre l'écran chez nous.
                let sur = self
                    .tracks
                    .get(&screen)
                    .is_some_and(|t| avec_pubs(&t.video) && t.video.id == video);
                if !sur || from.is_empty() || from.len() > 32 {
                    return true;
                }
                let qui = from.to_lowercase();
                let e = self.attentes.entry(screen).or_insert_with(|| (video.clone(), HashMap::new()));
                if e.0 != video {
                    *e = (video, HashMap::new());
                }
                if on {
                    // (v390) Une pub déjà connue garde le temps depuis lequel elle fait attendre.
                    let p = e.1.entry(qui).or_insert_with(|| {
                        log::info!("regarder ensemble : écran {screen}, pub chez {from} : on l'attend");
                        PubAutre::default()
                    });
                    p.age = 0.0;
                } else if e.1.remove(&qui).is_some() {
                    log::info!("regarder ensemble : écran {screen}, pub finie chez {from}");
                }
            }
            Msg::Casse { screen } => {
                // (v353) Un des nôtres seulement (le jeu vérifie ensuite qui le demande).
                let o = self.origin;
                if let Some(s) = local.iter().find(|s| abs_placed(s, o).id() == screen) {
                    if !from.is_empty() && from.len() <= 32 && self.casses.len() < 16 {
                        self.casses.push((from.to_string(), s.id()));
                    }
                }
            }
            Msg::Cadence {
                screen,
                beats,
                since,
                bpm,
                phase,
                levels,
                colors,
                dark,
                scene,
            } => {
                // (v509) Ce qui n'est pas une cadence possible est ignoré.
                let c = cadence_of(beats, since, bpm, phase, levels, &colors, dark, scene);
                let (Some(c), false, true) = (c, from.is_empty(), from.len() <= 32) else {
                    return true;
                };
                // L'écran, ici : un des nôtres ou un de ceux qu'on montre.
                let o = self.origin;
                let shown = self.screens(local);
                let Some(id) = local
                    .iter()
                    .chain(shown.iter().map(|s| &s.0))
                    .find(|s| abs_placed(s, o).id() == screen)
                    .map(Placed::id)
                else {
                    return true;
                };
                let who = from.to_lowercase();
                // Le meneur est le plus petit pseudo de ceux qui l'envoient : un plus grand
                // n'est pris que si le plus petit s'est tu.
                let take = match self.cadences.get(&id) {
                    Some((w, _, age)) if *w == who => *age >= CADENCE_GAP,
                    Some((w, _, age)) => *age >= CADENCE_S || who < *w,
                    None => true,
                };
                if take {
                    // Elle vaut au temps où elle est arrivée au relais : le chemin d'ici au
                    // relais en plus.
                    self.cadences.insert(id, (who, c, self.latence));
                }
            }
            Msg::Essai { block, on, clock } => {
                // (v509) Seulement d'un joueur qu'on voit près de la machine (celui qui l'a
                // lancée la regarde), et une heure du jour.
                let here = local_block(block, self.origin);
                let at = Vec3::new(
                    here[0] as f32 + 0.5,
                    here[1] as f32 + 0.5,
                    here[2] as f32 + 0.5,
                );
                let near = from_pos.is_some_and(|p| p.distance(at) <= crate::machines::HEAR + 16.0);
                if near
                    && clock.is_finite()
                    && (0.0..86_400.0).contains(&clock)
                    && !from.is_empty()
                    && from.len() <= 32
                    && self.essais.len() < MAX_ESSAIS
                {
                    let now = (clock + f64::from(self.latence)).rem_euclid(86_400.0);
                    self.essais.push((from.to_string(), here, on, now));
                }
            }
        }
        true
    }

    /// (v509) La cadence de l'écran `id` (numéro ici) reçue de son meneur depuis moins de
    /// `CADENCE_S` : son pseudo (minuscules) et la cadence, avancée jusqu'à maintenant.
    pub fn cadence(&self, id: u32) -> Option<(&str, crate::machines::Cadence)> {
        self.cadences
            .get(&id)
            .filter(|c| c.2 < CADENCE_S)
            .map(|(w, c, age)| (w.as_str(), c.now(*age)))
    }

    /// (v509) Dit la cadence `c` de l'écran `id` (numéro ici, un des nôtres ou un de ceux qu'on
    /// montre) aux joueurs qui peuvent voir des machines qui le suivent (`machines::SEEN_FAR`
    /// autour de lui). Elle part au temps où le message arrivera au relais.
    pub fn send_cadence(
        &mut self,
        id: u32,
        c: &crate::machines::Cadence,
        local: &[Placed],
        players: &[(String, Vec3)],
    ) {
        let o = self.origin;
        let shown = self.screens(local);
        let Some(s) = local
            .iter()
            .chain(shown.iter().map(|s| &s.0))
            .find(|s| s.id() == id)
            .copied()
        else {
            return;
        };
        let to = near(
            players,
            center(&s),
            crate::machines::SEEN_FAR + crate::machines::HEAR,
        );
        let c = c.now(self.latence);
        let byte = |x: f32| (x.clamp(0.0, 1.0) * 255.0).round() as u8;
        let colors = c.palette.map_or(Vec::new(), |p| {
            p.colors[..p.count.clamp(1, 3)]
                .iter()
                .map(|k| [byte(k[0]), byte(k[1]), byte(k[2])])
                .collect()
        });
        let msg = Msg::Cadence {
            screen: abs_placed(&s, o).id(),
            beats: c.beats,
            since: c.since,
            bpm: c.bpm,
            phase: c.phase,
            levels: c.levels.map(byte),
            colors,
            dark: c.dark,
            scene: c.scene.unwrap_or(-1.0),
        };
        self.send(to, &msg);
    }

    /// (v509) Dit le test de la machine du bloc `block` (ici), lancé ou arrêté (`on`), aux
    /// joueurs près d'elle, avec l'heure commune `clock` (secondes du jour) de ce PC.
    pub fn send_test(&mut self, block: [i32; 3], on: bool, clock: f64, players: &[(String, Vec3)]) {
        let at = Vec3::new(
            block[0] as f32 + 0.5,
            block[1] as f32 + 0.5,
            block[2] as f32 + 0.5,
        );
        let to = near(players, at, crate::machines::SEEN_FAR);
        let msg = Msg::Essai {
            block: abs_block(block, self.origin),
            on,
            clock: (clock + f64::from(self.latence)).rem_euclid(86_400.0),
        };
        self.send(to, &msg);
    }

    /// (v509) Les tests de machines reçus depuis la dernière fois : de qui, le bloc ici, lancé
    /// ou arrêté, et son heure commune à son arrivée ici.
    pub fn take_essais(&mut self) -> Vec<(String, [i32; 3], bool, f64)> {
        std::mem::take(&mut self.essais)
    }

    /// (v458) Vidéo d'un de nos écrans lue dans l'annonce de `from` (le même écran chez lui) :
    /// comme [`Party::offer`], et le journal dit quand elle change la nôtre (un nouveau venu
    /// qui reçoit la vidéo en cours).
    fn offer_annoncee(&mut self, id: u32, v: Video, from: &str) {
        let avant = self.tracks.get(&id).map(|t| (t.video.seq, t.video.by.clone()));
        self.offer(id, v, from);
        if let Some(t) = self.tracks.get(&id) {
            if avant.as_ref() != Some(&(t.video.seq, t.video.by.clone())) {
                log::info!(
                    "regarder ensemble : écran {id}, {} reçue dans l'annonce de {from} (le même écran \
                     chez lui)",
                    if t.video.arretee() {
                        "plus rien en cours".to_string()
                    } else {
                        format!("vidéo {} à {:.1} s", t.video.id, t.now())
                    }
                );
            }
        }
    }

    /// (v461) `from`, près de l'écran `id`, l'annonce sans vidéo alors qu'on en a une : on lui
    /// répond avec la nôtre, comme à qui en a une plus ancienne. Celui qui a posé un écran que
    /// garde le monde y revient pendant que d'autres le regardent (eux ne l'annoncent pas : il
    /// n'est pas à eux) ; il arrive ainsi sur la vidéo, pas sur l'accueil.
    fn sans_video(&mut self, id: u32, from: &str) {
        if let Some(t) = self.tracks.get_mut(&id) {
            if !t.video.arretee() && !t.guess && t.corrected >= CORRECT_S {
                t.corrected = 0.0;
                self.corrections.push((from.to_string(), id));
            }
        }
    }

    /// Vidéo de l'écran `id` reçue de `from` : gardée si elle est plus récente ; s'il a
    /// plus ancien que nous, on lui répond avec la nôtre.
    fn offer(&mut self, id: u32, v: Video, from: &str) {
        if !v.valid() {
            return;
        }
        // (v354) Toute vidéo qui a des pubs, plus seulement les Shorts.
        let arrivant = avec_pubs(&v) && v.t > ARRIVANT_S;
        // (v353) Le message a mis le temps de venir du relais jusqu'ici (celui qui l'envoie a
        // compté le sien jusqu'au relais) : la vidéo a déjà avancé d'autant.
        let latence = self.latence;
        match self.tracks.get_mut(&id) {
            None => {
                self.tracks.insert(
                    id,
                    Track {
                        age: latence,
                        arrivant,
                        saute: 0.5,
                        ..Track::new(v)
                    },
                );
            }
            Some(t) if v.newer_than(&t.video) => {
                if v.seq > t.video.seq.saturating_add(SEQ_JUMP) {
                    return;
                }
                if v.id != t.video.id {
                    t.arrivant = arrivant;
                    t.en_phase = 0.0;
                    t.auto_ignoree = None;
                    t.auto_pause = false;
                }
                t.video = v;
                t.age = latence;
                t.saute = 0.5;
                t.guess = false;
                // (v353) Un geste reçu : on recale de nouveau la page s'il le faut.
                t.abandon = 0.0;
                t.recale_n = 0;
            }
            Some(t) => {
                if t.video.newer_than(&v) && !t.guess && t.corrected >= CORRECT_S {
                    t.corrected = 0.0;
                    self.corrections.push((from.to_string(), id));
                }
            }
        }
    }

    /// Avance de `dt` : écrans des autres oubliés, messages à envoyer (voir
    /// [`Party::take_out`]) et ce qu'il faut faire aux pages pour les amener à la vidéo
    /// partagée. `local` : ses écrans ; `players` : les joueurs vus (pseudo, position).
    pub fn update(
        &mut self,
        dt: f32,
        local: &[Placed],
        players: &[(String, Vec3)],
    ) -> Vec<Act> {
        // (v293) Les pubs des autres sur un Short : oubliées sans nouvelle, ou quand l'écran
        // montre autre chose. Tant qu'il en reste une, ou que la nôtre passe (on n'est pas un
        // nouveau venu), le temps du Short s'arrête : tout le monde reprend au même moment.
        // (v390) Chaque pub ne fait attendre que `PUB_MAX_S` secondes (la nôtre aussi : notre
        // temps partagé reprend avec celui des autres, et on leur dit qu'elle ne les retient
        // plus ; voir plus bas).
        let tracks = &self.tracks;
        self.attentes.retain(|id, (v, qui)| {
            qui.retain(|_, p| {
                p.age += dt;
                p.duree += dt;
                p.age < PUB_OUBLI_S
            });
            !qui.is_empty() && tracks.get(id).is_some_and(|t| avec_pubs(&t.video) && t.video.id == *v)
        });
        let attendus = attendus(&self.attentes);
        for (id, t) in self.tracks.iter_mut() {
            let ma_pub = avec_pubs(&t.video)
                && !t.arrivant
                && self.pages.get(id).is_some_and(|s| {
                    s.page.vraie_pub && s.page.video.as_deref() == Some(t.video.id.as_str())
                });
            let retenait = t.pub_retient;
            t.pub_retient = ma_pub && t.ma_pub_s < PUB_MAX_S;
            // (v489) Notre pub ne retient plus les autres (finie, ou `PUB_MAX_S` passées) : le
            // temps partagé repart, et on le redit à tous (rang suivant, même vidéo). Chacun
            // l'avait arrêté quand il a su la pub, pas au même instant : sans ça, les uns
            // restaient en avance sur les autres de ce délai (un écho entre deux PC voisins).
            if retenait && !t.pub_retient && !t.arrivant && !t.video.paused && !t.seul {
                t.video.t = t.now().clamp(0.0, MAX_T);
                t.age = 0.0;
                t.video.seq = t.video.seq.saturating_add(1).min(SEQ_MAX - 1);
                // (Notre page n'a rien à en faire : son agent se cale de lui-même à la fin de
                // sa pub, et sa consigne lui est redite quand le temps repart.)
                if t.applied.is_some() {
                    t.applied = Some((t.video.seq, t.video.by.clone()));
                }
                self.changed.push(*id);
                log::info!(
                    "regarder ensemble : écran {id}, notre pub ne retient plus : la vidéo repart \
                     pour tous de {:.1} s",
                    t.video.t
                );
            }
            if t.pub_retient && t.ma_pub_s + dt >= PUB_MAX_S {
                log::info!(
                    "regarder ensemble : écran {id}, notre pub dure depuis {PUB_MAX_S:.0} s : les \
                     autres reprennent, on les rejoindra à sa fin"
                );
            }
            t.ma_pub_s = if ma_pub { t.ma_pub_s + dt } else { 0.0 };
            let saute = std::mem::take(&mut t.saute);
            if !attendus.contains(id) && !t.pub_retient {
                t.age += dt * (1.0 - saute);
            }
            t.settle -= dt;
            t.corrected += dt;
            t.pub_dans -= dt;
            // (v353) Recalages comptés sur une fenêtre ; une page laissée sans recalage.
            t.abandon = (t.abandon - dt).max(0.0);
            t.recale_fenetre -= dt;
            if t.recale_fenetre <= 0.0 {
                t.recale_n = 0;
            }
        }
        for p in self.pages.values_mut() {
            p.age += dt;
        }
        // (v353) Les écrans d'un joueur toujours là restent plus longtemps sans annonce : un
        // écran qui disparaît ferme sa page, et elle se rouvrait sur une pub à son retour.
        self.remote.retain(|_, r| {
            r.age += dt;
            // (Là : vu près d'un de ses écrans.)
            let la = players.iter().any(|(n, pos)| {
                n.eq_ignore_ascii_case(&r.owner)
                    && r.screens.iter().any(|s| (center(s) - *pos).length() <= ACCEPT_RANGE)
            });
            r.age < EXPIRE_S || (la && r.age < PRESENT_EXPIRE_S)
        });
        self.cachees.retain(|_, a| {
            *a += dt;
            *a < CACHE_S
        });
        // Écrans montrés : les siens, puis ceux des autres.
        let mut shown: HashMap<u32, (Placed, Option<String>)> =
            local.iter().map(|s| (s.id(), (*s, None))).collect();
        for (s, owner) in self.screens(local) {
            shown.insert(s.id(), (s, Some(owner)));
        }
        self.tracks.retain(|id, _| shown.contains_key(id));
        self.pages.retain(|id, _| shown.contains_key(id));
        // (v509) Les cadences reçues vieillissent ; celles des écrans qu'on ne montre plus, et
        // les muettes depuis longtemps, sont oubliées.
        for c in self.cadences.values_mut() {
            c.2 += dt;
        }
        self.cadences
            .retain(|id, c| shown.contains_key(id) && c.2 < 10.0 * CADENCE_S);

        // Vidéos changées ici : aux joueurs près de l'écran, et à son propriétaire.
        for id in std::mem::take(&mut self.changed) {
            let (Some(t), Some((s, owner))) = (self.tracks.get(&id), shown.get(&id)) else {
                continue;
            };
            let mut to = near(players, center(s), RANGE);
            if let Some(o) = owner {
                if !to.iter().any(|p| p.eq_ignore_ascii_case(o)) {
                    to.push(o.clone());
                }
            }
            // (v318) Le numéro absolu de l'écran (celui que tous connaissent). (v353) Au temps
            // où il arrivera au relais.
            let msg = Msg::Video {
                screen: abs_placed(s, self.origin).id(),
                video: t.at(self.latence),
            };
            self.send(to, &msg);
        }
        for (who, id) in std::mem::take(&mut self.corrections) {
            if let (Some(t), Some((s, _))) = (self.tracks.get(&id), shown.get(&id)) {
                let msg = Msg::Video {
                    screen: abs_placed(s, self.origin).id(),
                    video: t.at(self.latence),
                };
                self.send(vec![who], &msg);
            }
        }
        // (v458) Un joueur qui arrive près de nos écrans les reçoit tout de suite, avec leur
        // vidéo, sans attendre la prochaine annonce (jusqu'à 2 s) : qui rejoint pendant une
        // vidéo y arrive aussitôt.
        if !self.dirty
            && players.iter().any(|(who, pos)| {
                !self.told.contains_key(&who.to_lowercase())
                    && local.iter().any(|s| (center(s) - *pos).length() <= RANGE)
            })
        {
            self.dirty = true;
        }
        self.announce_in -= dt;
        if self.announce_in <= 0.0 || self.dirty {
            self.announce_in = ANNOUNCE_S;
            self.dirty = false;
            self.announce(local, players);
        }

        // Pages amenées à la vidéo partagée.
        let mut acts = Vec::new();
        let mut pubs: Vec<(Vec<String>, Msg)> = Vec::new();
        // (v353) Les scripts sont datés : la page compte le temps qu'ils ont mis à lui venir.
        let horloge = self.horloge_ms;
        for (&id, t) in self.tracks.iter_mut() {
            let page = self.pages.get(&id).map(|s| &s.page);
            // (v253) La page du lecteur montrait la file de l'écran ; (v289) c'est le volet
            // de l'écran qui la montre, sur toutes les pages (voir `Party::file`).
            // Depuis combien de temps la page a donné ce temps.
            let page_age = self.pages.get(&id).map_or(0.0, |s| s.age);
            // (v213) Personne d'autre près de l'écran : rien à garder ensemble (voir plus bas).
            let seul = shown
                .get(&id)
                .is_none_or(|(s, _)| near(players, center(s), RANGE).is_empty());
            t.seul = seul;
            let key = (t.video.seq, t.video.by.clone());
            let on_it = page.filter(|p| p.video.as_deref() == Some(t.video.id.as_str()));
            // (v355) La vidéo que le site a lancée tout seul après la fin (voir `observe`) : mise
            // en pause dans la page dès qu'elle y joue (une pub n'est pas touchée).
            if t.auto_pause {
                match page {
                    Some(p) if p.video.is_some() && p.video == t.auto_ignoree => {
                        if !p.ad && p.t >= 0.0 {
                            if !p.paused {
                                log::info!("regarder ensemble : écran {id}, lecture automatique du site mise en pause");
                                acts.push(Act::Eval(id, control_js_at(None, true, None)));
                            }
                            t.auto_pause = false;
                        }
                    }
                    Some(_) => t.auto_pause = false,
                    None => {}
                }
            }
            // (v293) Notre pub sur le Short de l'écran : dite aux autres (redite chaque seconde),
            // puis sa fin. Pas si l'on est arrivé sur ce Short déjà commencé.
            // (v354) Toute vidéo qui a des pubs (plus seulement les Shorts : demande du
            // propriétaire, « que ça attende tout le monde comme pour les Shorts »).
            // (v390) Tant qu'elle retient les autres (`PUB_MAX_S`) : ensuite, on leur dit sa
            // fin, même si elle dure encore.
            let ma_pub = t.pub_retient;
            if (ma_pub && t.pub_dans <= 0.0) || (!ma_pub && t.pub_dite) {
                t.pub_dite = ma_pub;
                t.pub_dans = PUB_REDIT_S;
                if let Some((s, owner)) = shown.get(&id) {
                    let mut to = near(players, center(s), RANGE);
                    if let Some(o) = owner.as_ref().filter(|o| !to.iter().any(|p| p.eq_ignore_ascii_case(o))) {
                        to.push(o.clone());
                    }
                    let msg = Msg::Pub {
                        screen: abs_placed(s, self.origin).id(),
                        video: t.video.id.clone(),
                        on: ma_pub,
                    };
                    pubs.push((to, msg));
                }
            }
            if t.applied.as_ref() != Some(&key) {
                t.applied = Some(key);
                // (v353) Un nouveau geste : la page peut de nouveau être recalée.
                t.abandon = 0.0;
                t.recale_n = 0;
                if t.applied_video.as_deref() != Some(t.video.id.as_str()) {
                    t.applied_video = Some(t.video.id.clone());
                    // (v441) Plus rien en cours (la vidéo en cours retirée sans suivante) : une
                    // page qui montre une vidéo la quitte pour l'accueil (sinon elle continuait,
                    // et un geste dessus la rendait à l'écran) ; une page ailleurs (Google, une
                    // recherche) y reste. Rien à attendre d'elle.
                    if t.video.arretee() {
                        t.settle = 0.0;
                        t.guess = false;
                        t.fine = false;
                        if let Some(v) = page.and_then(|p| p.video.clone()) {
                            log::info!(
                                "regarder ensemble : écran {id}, plus rien en cours (par {}) : la page quitte {v} pour l'accueil",
                                t.video.by
                            );
                            acts.push(Act::Open(id, crate::screen::HOME_URL.to_string()));
                            t.retiree = Some(v);
                        }
                        continue;
                    }
                    // Nouvelle vidéo : ouverte, même si la page était ailleurs.
                    log::info!(
                        "regarder ensemble : écran {id}, vidéo {} donnée par {} ouverte à {:.1} s",
                        t.video.id,
                        t.video.by,
                        t.now()
                    );
                    acts.push(Act::Open(id, open_url(&t.video, t.now())));
                    t.settle = SETTLE_OPEN_S;
                    // (v489) Une page qui suit par son agent se cale elle-même, dès que sa vidéo
                    // démarre (ou reste en pause si la vidéo partagée l'est) : la consigne lui
                    // est redite jusqu'à ce qu'elle soit là.
                    match horloge.filter(|_| suivable(&t.video)) {
                        Some(h) => {
                            t.fine = false;
                            t.epoque = h;
                            t.dit = None;
                            t.ouvre = OUVRE_S;
                            t.ouvre_dans = 0.0;
                        }
                        None => t.fine = true,
                    }
                } else if let Some(p) = on_it {
                    // Même vidéo : temps et pause (une page partie ailleurs y reste). (v353)
                    // Finie ici et au bout pour tous : rien (relancée, elle repartirait de zéro).
                    if p.ended && t.au_bout() {
                        continue;
                    }
                    let p_now = page_now(p, page_age);
                    let seek = (p.t < 0.0 || (p_now - t.now()).abs() > FINE_S).then(|| t.now());
                    log::info!(
                        "regarder ensemble : écran {id}, geste de {} ({}{})",
                        t.video.by,
                        if t.video.paused { "pause" } else { "lecture" },
                        seek.map_or(String::new(), |s| format!(", page à {p_now:.1} s amenée à {s:.1} s"))
                    );
                    let paused = t.video.paused;
                    acts.push(commande(t, id, seek, paused, horloge));
                }
                continue;
            }
            // (v293) La pub d'un autre sur ce Short : notre page attend, en pause, au temps
            // (arrêté) du Short ; elle reprend avec tout le monde quand elle est finie.
            // (v390) Ou quand elle fait attendre depuis `PUB_MAX_S` secondes.
            let attente = avec_pubs(&t.video) && attendus.contains(&id);
            if attente || t.en_attente {
                if attente != t.en_attente {
                    t.en_attente = attente;
                    let quoi = if attente {
                        "vidéo en pause, on attend une pub".to_string()
                    } else if self.attentes.contains_key(&id) {
                        format!("une pub fait attendre depuis {PUB_MAX_S:.0} s : la vidéo reprend sans elle")
                    } else {
                        "pub finie, la vidéo reprend".to_string()
                    };
                    log::info!("regarder ensemble : écran {id}, {quoi} à {:.1} s", t.now());
                    // (v489) Une page qui suit par son agent prend la consigne même pendant sa
                    // propre pub (il n'y touche pas, et l'a pour la fin).
                    let suit = horloge.is_some() && suivable(&t.video);
                    if let Some(p) = on_it.filter(|p| suit || !p.ad || !attente) {
                        let p_now = page_now(p, page_age);
                        let seek = (p.t < 0.0 || (p_now - t.now()).abs() > FINE_S).then(|| t.now());
                        let paused = attente || t.video.paused;
                        acts.push(commande(t, id, seek, paused, horloge));
                    }
                } else if let Some(p) = on_it.filter(|p| attente && !p.paused && !p.ad && t.settle <= 0.0) {
                    let p_now = page_now(p, page_age);
                    let seek = (p.t < 0.0 || (p_now - t.now()).abs() > FINE_S).then(|| t.now());
                    acts.push(commande(t, id, seek, true, horloge));
                }
                continue;
            }
            // (v489) La consigne de l'agent de suivi de la page (voir [`Consigne`]).
            let suit = horloge.filter(|_| suivable(&t.video));
            if let Some(h) = suit {
                t.dit_age += dt;
                // Une page qu'on vient d'ouvrir : redite jusqu'à ce qu'elle soit là (elle l'a
                // avant que sa vidéo démarre : en pause dès le départ si la vidéo partagée l'est,
                // sinon calée dès qu'elle joue).
                if t.ouvre > 0.0 {
                    t.ouvre -= dt;
                    t.ouvre_dans -= dt;
                    if t.ouvre_dans <= 0.0 || on_it.is_some() {
                        t.ouvre_dans = OUVRE_REDIT_S;
                        let c = Consigne::de(t, seul, h);
                        acts.push(Act::Eval(id, suivi_js(&t.video.id, c, h, true, true, t.epoque, None)));
                        t.dit = Some(c);
                        t.dit_age = 0.0;
                    }
                    if on_it.is_some() {
                        t.ouvre = 0.0;
                    }
                } else if on_it.is_some() && t.settle <= 0.0 && !t.guess {
                    // Au fil de l'eau : dite quand elle change (quelqu'un arrive près de l'écran,
                    // notre pub retient ou ne retient plus, l'horloge du PC a été remise à
                    // l'heure), et redite de loin en loin. Jamais de saut ici, sauf quand le
                    // temps partagé repart après notre pub.
                    let c = Consigne::de(t, seul, h);
                    if t.dit.is_none_or(|d| !d.comme(&c)) || t.dit_age >= REDIT_S {
                        let repart = matches!((t.dit, c), (Some(Consigne::Gel(_)), Consigne::Lecture(_)));
                        if repart {
                            t.epoque = h;
                            t.settle = SETTLE_SUIVI_S;
                        }
                        acts.push(Act::Eval(id, suivi_js(&t.video.id, c, h, repart, false, t.epoque, None)));
                        t.dit = Some(c);
                        t.dit_age = 0.0;
                    }
                }
            }
            // Page qui s'écarte (chargement, pub, pause oubliée) : recalée.
            let Some(p) = on_it else {
                continue;
            };
            if t.settle > 0.0 || t.guess || p.ad || p.t < 0.0 {
                continue;
            }
            // (v354) Un nouveau venu sur une vidéo longue redevient un joueur comme les autres
            // (ses pubs font attendre tout le monde) après `ARRIVANT_PHASE_S` de lecture avec eux.
            if t.arrivant && !t.video.short {
                let ensemble = !p.paused && (page_now(p, page_age) - t.now()).abs() < 1.5;
                t.en_phase = if ensemble { t.en_phase + dt } else { 0.0 };
                if t.en_phase >= ARRIVANT_PHASE_S {
                    t.arrivant = false;
                    log::info!("regarder ensemble : écran {id}, plus nouveau venu sur {}", t.video.id);
                }
            }
            // (v213) Personne d'autre près de l'écran : rien à garder ensemble. La vidéo
            // partagée suit alors la page (une page qui a bloqué un instant n'est jamais
            // avancée d'un saut, ce qui s'entendait comme une petite coupure) ; un joueur
            // qui arrive reçoit le temps où en est vraiment la page.
            if seul {
                t.video.t = p.t.clamp(0.0, MAX_T);
                t.video.paused = p.paused || p.ended;
                t.age = page_age;
                t.fine = false;
                continue;
            }
            // (v353) Une page finie n'est jamais relancée (un lecteur relancé à la fin repart
            // de zéro, et le recalage suivant le renvoyait au bout : en boucle) ; et la vidéo
            // partagée au bout ne ramène plus personne (la page finit d'elle-même).
            if p.ended || t.au_bout() {
                continue;
            }
            // (v353) Une page qu'on n'arrive pas à garder avec les autres est laissée un
            // moment (voir `RECALE_MAX`).
            if t.abandon > 0.0 {
                continue;
            }
            // (v353) Le temps de la page maintenant (elle a avancé depuis qu'elle l'a dit).
            let p_now = page_now(p, page_age);
            let off = (p_now - t.now()).abs();
            // (v489) Une page qui suit par son agent n'est plus amenée ailleurs d'un saut pendant
            // qu'elle lit : son agent la garde avec les autres à la vitesse (au plus un quart
            // plus vite ou plus lentement). Le jeu ne s'en mêle que pour une pause qui n'est pas
            // celle de la vidéo partagée, ou une page très loin (`LOIN_S`).
            let limit = if suit.is_some() {
                LOIN_S
            } else if t.fine {
                FINE_S
            } else {
                DRIFT_S
            };
            t.fine = false;
            if p.paused != t.video.paused || off > limit {
                if t.recale_fenetre <= 0.0 {
                    t.recale_fenetre = RECALE_FENETRE_S;
                }
                t.recale_n += 1;
                if t.recale_n > RECALE_MAX {
                    t.recale_n = 0;
                    t.abandon = ABANDON_S;
                    log::warn!(
                        "regarder ensemble : écran {id}, page recalée plus de {RECALE_MAX} fois en \
                         {RECALE_FENETRE_S:.0} s : laissée {ABANDON_S:.0} s (page à {p_now:.1} s, \
                         vidéo partagée à {:.1} s)",
                        t.now()
                    );
                    continue;
                }
                let seek = (off > FINE_S).then(|| t.now());
                // (v213) Chaque recalage est écrit : une coupure entendue se retrouve ici
                // si elle vient du jeu.
                log::info!(
                    "regarder ensemble : écran {id} recalé (page à {p_now:.1} s{}, vidéo partagée à {:.1} s{}){}",
                    if p.paused { " en pause" } else { "" },
                    t.now(),
                    if t.video.paused { " en pause" } else { "" },
                    if seek.is_some() { ", saut" } else { ", sans saut" }
                );
                let paused = t.video.paused;
                acts.push(commande(t, id, seek, paused, horloge));
            }
        }
        for (to, msg) in pubs {
            self.send(to, &msg);
        }
        acts
    }

    /// Ses écrans, à chaque joueur qui en a près de lui (les plus proches d'abord) ; à qui
    /// en avait et n'en a plus, la liste vide.
    fn announce(&mut self, local: &[Placed], players: &[(String, Vec3)]) {
        let mut groups: HashMap<Vec<u32>, Vec<String>> = HashMap::new();
        let mut told = HashMap::new();
        for (who, pos) in players {
            let mut close: Vec<(f32, u32)> = local
                .iter()
                .map(|s| ((center(s) - *pos).length(), s.id()))
                .filter(|(d, _)| *d <= RANGE)
                .collect();
            close.sort_by(|a, b| a.0.total_cmp(&b.0));
            close.truncate(MAX_PER_MSG);
            let mut ids: Vec<u32> = close.into_iter().map(|c| c.1).collect();
            ids.sort_unstable();
            let key = who.to_lowercase();
            if ids.is_empty() && self.told.get(&key).is_none_or(Vec::is_empty) {
                continue;
            }
            told.insert(key, ids.clone());
            groups.entry(ids).or_default().push(who.clone());
        }
        self.told = told;
        for (ids, to) in groups {
            let list: Vec<Shared> = ids
                .iter()
                .filter_map(|id| local.iter().find(|s| s.id() == *id))
                // (v318) À sa place absolue.
                .map(|s| Shared {
                    block: abs_placed(s, self.origin).block,
                    normal: s.normal,
                    facing: s.facing,
                    size: s.size,
                    video: self.tracks.get(&s.id()).map(|t| t.at(self.latence)),
                })
                .collect();
            let msg = Msg::Screens(list);
            for chunk in to.chunks(MAX_TO) {
                self.send(chunk.to_vec(), &msg);
            }
        }
    }

    fn send(&mut self, to: Vec<String>, msg: &Msg) {
        if to.is_empty() {
            return;
        }
        let mut data = MAGIC.to_vec();
        data.extend(minelib_net::game::encode(msg));
        if data.len() <= MAX_BYTES {
            for chunk in to.chunks(MAX_TO) {
                self.out.push((chunk.to_vec(), data.clone()));
            }
        }
    }

    /// Messages à envoyer : (destinataires, contenu), par le canal de la voix.
    pub fn take_out(&mut self) -> Vec<(Vec<String>, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }
}

/// (v302) La playlist d'un écran, pour son volet (voir [`Party::liste`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Liste<'a> {
    /// Les vues, de la plus ancienne à la dernière.
    pub lus: &'a [String],
    /// Celle en cours. (v441) Vide : plus rien en cours (`Video::arretee`).
    pub id: &'a str,
    /// Celles à suivre.
    pub queue: &'a [String],
    /// Celle en cours est en pause, ou finie.
    pub pause: bool,
    pub fini: bool,
}

/// (v291) Un geste sur la playlist d'un écran (voir [`Party::order`]).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Geste {
    Joue,
    Monte,
    Descend,
    Retire,
    Reprend,
    Bascule,
}

/// Joueurs à moins de `range` de `p`.
fn near(players: &[(String, Vec3)], p: Vec3, range: f32) -> Vec<String> {
    players
        .iter()
        .filter(|(_, q)| (*q - p).length() <= range)
        .map(|(n, _)| n.clone())
        .collect()
}

fn center(s: &Placed) -> Vec3 {
    Vec3::from(s.anchor().center)
}

/// Un écran possible : posé sur une face (un axe), tourné à l'horizontale, d'une taille
/// connue, dans le monde.
fn valid_place(p: &Placed) -> bool {
    let unit = |v: [i32; 3]| v.iter().map(|c| c.abs()).sum::<i32>() == 1;
    usize::from(p.size) < crate::screen::SIZES.len()
        && unit(p.normal)
        && unit(p.facing)
        && p.facing[1] == 0
        && (p.normal[1] != 0 || p.facing == p.normal)
        && p.block.iter().all(|c| c.abs() < 30_000_000)
}

/// Numéro de vidéo YouTube : 11 caractères `A-Z a-z 0-9 - _`.
pub fn valid_id(id: &str) -> bool {
    // (v265) Vimeo : `vm:` et son numéro ; Dailymotion : `dm:` et son identifiant.
    if let Some(n) = id.strip_prefix("vm:") {
        return (1..=12).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit());
    }
    if let Some(x) = id.strip_prefix("dm:") {
        return (5..=12).contains(&x.len()) && x.bytes().all(|b| b.is_ascii_alphanumeric());
    }
    id.len() == 11
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// (v210) La page du lecteur officiel de YouTube sur les écrans, servie par le navigateur
/// du jeu (`crates/browser/src/lecteur.html`, même adresse que `filtre::LECTEUR`). (v354)
/// Plus pour YouTube : ses vidéos restent sur son site (Premium sans pub) ; le lecteur sert
/// à Vimeo (et à Dailymotion, qui finit sur son site sans « Player ID »).
pub const LECTEUR: &str = "https://viendax.github.io/minelib/lecteur";

/// Vidéo YouTube d'une adresse (`youtube.com/watch?v=…`, `/shorts/…`, `/embed/…`,
/// `/live/…`, `youtu.be/…`, et la page du lecteur), s'il y en a une.
pub fn video_of(url: &str) -> Option<String> {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))?;
    let rest = rest.split('#').next()?;
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let (path, query) = path.split_once('?').unwrap_or((path, ""));
    let segs: Vec<&str> = path.split('/').filter(|s| !s.is_empty()).collect();
    let id = match host.to_ascii_lowercase().as_str() {
        "viendax.github.io" if path == "minelib/lecteur" => {
            let v = query.split('&').find_map(|kv| kv.strip_prefix("v="))?;
            // (v265) `vm:…`, `dm:…` : le deux-points peut arriver encodé.
            let v = v.replace("%3A", ":").replace("%3a", ":");
            return valid_id(&v).then_some(v);
        }
        // (v265) Vimeo et Dailymotion.
        "vimeo.com" | "www.vimeo.com" | "player.vimeo.com" => {
            let n = match segs.as_slice() {
                ["video", n, ..] if host.starts_with("player.") => *n,
                [n, ..] if n.bytes().all(|b| b.is_ascii_digit()) => *n,
                ["channels", _, n, ..] => *n,
                ["groups", _, "videos", n, ..] => *n,
                _ => return None,
            };
            let v = format!("vm:{n}");
            return valid_id(&v).then_some(v);
        }
        "dailymotion.com" | "www.dailymotion.com" | "geo.dailymotion.com" | "dai.ly" => {
            let x = match segs.as_slice() {
                [x] if host == "dai.ly" => *x,
                ["video", x, ..] => *x,
                _ => return None,
            };
            let v = format!("dm:{x}");
            return valid_id(&v).then_some(v);
        }
        "youtu.be" => path.split('/').next()?,
        "www.youtube.com" | "youtube.com" | "m.youtube.com" => {
            if path == "watch" {
                query.split('&').find_map(|kv| kv.strip_prefix("v="))?
            } else {
                let r = ["shorts/", "embed/", "live/"]
                    .iter()
                    .find_map(|p| path.strip_prefix(p))?;
                r.split('/').next()?
            }
        }
        _ => return None,
    };
    valid_id(id).then(|| id.to_string())
}

/// Adresse qui ouvre la vidéo `id` au temps `t` : (v210) la page du lecteur. (v354) Pour
/// YouTube, son site (plus de lecteur embarqué : qui a Premium n'y a pas de pub) ; Vimeo et
/// Dailymotion passent toujours par le lecteur.
pub fn watch_url(id: &str, t: f32) -> String {
    let s = t.max(0.0) as u32;
    if id.starts_with("vm:") || id.starts_with("dm:") {
        return format!("{LECTEUR}?v={id}&t={s}");
    }
    if s > 0 {
        format!("https://www.youtube.com/watch?v={id}&t={s}s")
    } else {
        format!("https://www.youtube.com/watch?v={id}")
    }
}

/// (v354) La vidéo `v` a-t-elle des pubs que les autres attendent (sur le site de YouTube,
/// Shorts compris, et celui de Dailymotion) ? Pas Vimeo (son lecteur n'en a pas, et une page
/// figée y passe pour une pub).
fn avec_pubs(v: &Video) -> bool {
    !v.id.starts_with("vm:")
}

/// (v246) L'adresse d'un Short sur le site de YouTube (il recommence en boucle : le temps
/// est corrigé ensuite, une fois la page là).
pub fn short_url(id: &str) -> String {
    format!("https://www.youtube.com/shorts/{id}")
}

/// (v246) L'adresse qui ouvre une vidéo partagée : le lecteur, ou le site pour un Short.
fn open_url(v: &Video, t: f32) -> String {
    if v.short {
        short_url(&v.id)
    } else {
        watch_url(&v.id, t)
    }
}

/// (v246) L'adresse est-elle un Short du site de YouTube ?
pub fn is_short(url: &str) -> bool {
    let rest = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    matches!(
        host.to_ascii_lowercase().as_str(),
        "www.youtube.com" | "youtube.com" | "m.youtube.com"
    ) && path.starts_with("shorts/")
        && video_of(url).is_some()
}

/// (v210) L'adresse est-elle la page du lecteur ?
pub fn is_player(url: &str) -> bool {
    url.strip_prefix(LECTEUR)
        .is_some_and(|r| r.is_empty() || r.starts_with('?') || r.starts_with('#'))
}

/// (v353) Le temps de la page maintenant : ce qu'elle a dit il y a `age` secondes, plus ce
/// qu'elle a avancé depuis si elle joue.
fn page_now(p: &Page, age: f32) -> f32 {
    if p.paused || p.ended || p.t < 0.0 {
        p.t
    } else {
        p.t + age
    }
}

/// (v489) Ce que l'agent de suivi d'une page (`edge::scripts::SUIVI_JS`, sur le site de
/// YouTube, hors Shorts) doit tenir. Demandes de Viendax (12 décembre, 10 h 03) : « quand
/// j'appuie sur play, mon double compte reçoit la vidéo avec un décalage par rapport au réel :
/// […] démarrer un peu plus loin la vidéo pour ceux qui n'appuient pas sur play […] sans jamais
/// déplacer les gens dans la vidéo en cours de lecture » ; « la vidéo était en pause quand j'ai
/// rejoint avec Fox, elle s'est lancée » ; « elle chargeait à l'infini de mon côté, tu peux
/// cliquer une fois pour faire pause et une fois pour reprendre ».
///
/// Le jeu dit à la page où en est la vidéo partagée, daté à la milliseconde (la page et le
/// jeu ont la même horloge : même PC), et l'agent fait le reste sur place, sans attendre un
/// aller et retour avec le jeu :
/// - **un départ calé** (`saut` : un geste reçu, la fin d'une pub, une page qu'on vient
///   d'ouvrir) : la page saute un peu plus loin que la vidéo partagée, reste en pause, et part
///   à l'instant exact où la vidéo partagée y arrive ;
/// - **en lecture, la vitesse seulement** : un écart se rattrape un peu plus vite ou un peu
///   plus lentement (10 % au plus sous une seconde, 25 % au-delà), jamais d'un saut ;
/// - **en pause dès l'ouverture** quand la vidéo partagée l'est (`ouvre`) : la lecture que le
///   site lance tout seul est arrêtée avant la première image ;
/// - **une vidéo qui devrait jouer et n'avance plus depuis 4 s** : pause puis lecture.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Consigne {
    /// Personne d'autre près de l'écran : la page fait ce qu'elle veut (rien à tenir ; l'agent
    /// relance quand même une vidéo bloquée).
    Libre,
    /// Le temps partagé est arrêté là sans que la page doive être en pause (notre pub retient
    /// les autres) : rien à faire, jusqu'à ce qu'il reparte.
    Gel(f32),
    /// En pause à ce temps de la vidéo.
    Pause(f32),
    /// En lecture : à l'heure `h` (millisecondes, l'horloge des pages), la vidéo partagée est
    /// à `ancre + h / 1000` secondes. Tant que rien ne change, l'ancre ne bouge pas.
    Lecture(f64),
}

impl Consigne {
    /// Celle de la vidéo partagée `t` à l'heure `h`.
    fn de(t: &Track, seul: bool, h: f64) -> Self {
        if seul {
            Consigne::Libre
        } else if t.pub_retient {
            Consigne::Gel(t.now())
        } else if t.video.paused {
            Consigne::Pause(t.now())
        } else {
            Consigne::Lecture(f64::from(t.now()) - h / 1000.0)
        }
    }

    /// La même, à ce que l'agent peut rattraper sans qu'on le lui redise.
    fn comme(&self, o: &Consigne) -> bool {
        match (self, o) {
            (Consigne::Libre, Consigne::Libre) => true,
            (Consigne::Gel(a), Consigne::Gel(b)) | (Consigne::Pause(a), Consigne::Pause(b)) => {
                (a - b).abs() <= TEMPS_TOL_S
            }
            (Consigne::Lecture(a), Consigne::Lecture(b)) => (a - b).abs() <= ANCRE_TOL_S,
            _ => false,
        }
    }
}

/// (v489) La vidéo `v` se suit-elle par l'agent de sa page ? Une vidéo de YouTube sur son
/// site : pas un Short (il tourne en boucle), ni Vimeo ni Dailymotion (leur vidéo est dans le
/// cadre de leur lecteur, où la page ne va pas).
fn suivable(v: &Video) -> bool {
    !v.short && !v.arretee() && !v.id.contains(':')
}

/// (v489) Script qui dit sa consigne à l'agent de suivi de la page. `saut` : il peut se caler
/// d'un saut (une fois par `epoque`) ; `ouvre` : la page vient d'être ouverte, il attend que
/// sa vidéo démarre. `secours` : le script d'avant ([`control_js_at`]), pour une page sans
/// agent (un autre navigateur que celui du jeu sous Windows).
fn suivi_js(id: &str, c: Consigne, h: f64, saut: bool, ouvre: bool, epoque: f64, secours: Option<&str>) -> String {
    let v = serde_json::to_string(id).unwrap_or_else(|_| "\"\"".into());
    let fin = format!("m:{h:.0},s:{},o:{},e:{epoque:.0}}}", u8::from(saut), u8::from(ouvre));
    let cfg = match c {
        Consigne::Libre => format!("{{v:{v},l:1,T:0,{fin}"),
        Consigne::Gel(t) => format!("{{v:{v},g:1,T:{t:.3},{fin}"),
        Consigne::Pause(t) => format!("{{v:{v},p:true,T:{t:.3},{fin}"),
        Consigne::Lecture(a) => format!("{{v:{v},p:false,T:{:.3},{fin}", a + h / 1000.0),
    };
    match secours {
        Some(js) => format!("(()=>{{if(window.__mlb_suit&&window.__mlb_suit({cfg}))return;{js};}})()"),
        None => format!("(()=>{{if(window.__mlb_suit)window.__mlb_suit({cfg});}})()"),
    }
}

/// (v489) Amène la page de l'écran `id` à la vidéo partagée `t` (un geste reçu, l'attente
/// d'une pub, une page écartée) : par son agent de suivi si elle en a un (il se cale lui-même,
/// d'un départ calé ou d'une pause au temps exact), sinon par le script d'avant (`seek` : le
/// saut qu'il ferait).
fn commande(t: &mut Track, id: u32, seek: Option<f32>, paused: bool, horloge: Option<f64>) -> Act {
    let ancien = control_js_at(seek, paused, horloge);
    match horloge.filter(|_| suivable(&t.video)) {
        Some(h) => {
            let c = if paused {
                Consigne::Pause(t.now())
            } else {
                Consigne::Lecture(f64::from(t.now()) - h / 1000.0)
            };
            t.epoque = h;
            t.dit = Some(c);
            t.dit_age = 0.0;
            t.settle = SETTLE_SUIVI_S;
            Act::Eval(id, suivi_js(&t.video.id, c, h, true, false, h, Some(&ancien)))
        }
        None => {
            t.settle = SETTLE_EVAL_S;
            Act::Eval(id, ancien)
        }
    }
}

/// Script qui met la vidéo de la page au temps `seek` (s'il y en a un) et en pause ou en
/// lecture (v210 : la page du lecteur, qui ne lance la lecture que si elle en a le droit ;
/// sinon le lecteur du site de YouTube, ou la balise vidéo). (v353) Sans date : les essais.
#[cfg(test)]
pub fn control_js(seek: Option<f32>, paused: bool) -> String {
    control_js_at(seek, paused, None)
}

/// (v353) Le même, daté de `ms` (l'heure du jeu, `Date.now()` des pages) : en lecture, la
/// page ajoute au temps voulu ce qu'a mis le script à lui venir (une image du jeu bloquée,
/// le navigateur occupé), à la milliseconde. Jamais au-delà de la fin : une vidéo finie
/// n'est pas relancée (un lecteur relancé à sa fin repart de zéro), un temps trop loin va
/// juste avant la fin.
pub fn control_js_at(seek: Option<f32>, paused: bool, ms: Option<f64>) -> String {
    let seek = seek.map_or("let T=null;".to_string(), |t| format!("let T={t:.3};"));
    let retard = match ms {
        Some(m) if !paused => {
            format!("if(T!==null)T+=Math.min(5,Math.max(0,(Date.now()-{m:.0})/1000));")
        }
        _ => String::new(),
    };
    let play = if paused {
        "if(p&&p.pauseVideo)p.pauseVideo();else if(d)d.pause();else if(v)v.pause();"
    } else {
        "if(p&&p.playVideo)p.playVideo();else if(d)d.play();else if(v)v.play().catch(()=>{});"
    };
    // (v302) Sur le site de Dailymotion, la vidéo est dans un cadre à part (son lecteur) : la
    // page n'a pas de balise vidéo. On passe par l'API officielle du lecteur, que le site
    // donne à la page (`window.dailymotion.getPlayer()`) : sans elle, la pause ne marchait pas.
    // (v353) La durée et la fin : le lecteur (`__mlb`), celui du site de YouTube
    // (`getDuration`, `getPlayerState` 0 : finie), la balise vidéo.
    format!(
        "(()=>{{const p=window.__mlb||document.getElementById(location.pathname.startsWith('/shorts/')?'shorts-player':'movie_player');\
         const v=(p&&p.querySelector&&p.querySelector('video'))||document.querySelector('video');\
         const go=d=>{{{seek}{retard}let du=-1,fin=false;\
         try{{if(p&&p.getDuration)du=+p.getDuration();else if(v)du=+v.duration;}}catch(e){{}}\
         try{{fin=!!((p&&p.fini&&p.fini())||(p&&p.getPlayerState&&p.getPlayerState()===0)||(v&&v.ended));}}catch(e){{}}\
         let saute=false;if(T!==null&&du>0&&isFinite(du)&&T>du-0.5){{if(fin){{T=null;saute=true;}}else T=Math.max(0,du-0.3);}}\
         if(T===null&&fin)saute=true;\
         if(T!==null){{if(p&&p.seekTo)p.seekTo(T,true);else if(d)d.seek(T);else if(v)v.currentTime=T;}}\
         if(!saute){{{play}}}}};const D=window.dailymotion;\
         if(!(p&&p.pauseVideo)&&D&&D.getPlayer&&/(^|\\.)dailymotion\\.com$/.test(location.hostname))D.getPlayer().then(go).catch(()=>{{}});else go(null);}})()"
    )
}

/// État rapporté par une page (`{"u":…,"t":…,"p":…,"a":…,"i":…}`). Le temps n'est sûr
/// que si le lecteur joue la vidéo de l'adresse (`i`, quand il le dit).
pub fn parse_page(json: &str) -> Option<Page> {
    #[derive(Deserialize)]
    struct Raw {
        u: String,
        t: f64,
        p: bool,
        #[serde(default)]
        a: bool,
        #[serde(default)]
        i: String,
        #[serde(default)]
        e: bool,
        #[serde(default)]
        f: Option<String>,
        /// (v293) Le Short attend le regard pour démarrer (pas une pub).
        #[serde(default)]
        w: bool,
        /// (v353) Durée de la vidéo, et l'heure de la page quand elle a pris le temps.
        #[serde(default)]
        d: Option<f64>,
        #[serde(default)]
        n: Option<f64>,
        /// (v489) L'agent de suivi tient la vidéo.
        #[serde(default)]
        h: bool,
    }
    let r: Raw = serde_json::from_str(json).ok()?;
    let video = video_of(&r.u);
    let mut t = r.t as f32;
    if !t.is_finite() || t < 0.0 || video.is_none() {
        t = -1.0;
    }
    if !r.i.is_empty() && video.as_deref() != Some(r.i.as_str()) {
        t = -1.0;
    }
    let short = is_short(&r.u);
    Some(Page {
        video,
        t,
        paused: r.p,
        ad: r.a || r.w,
        vraie_pub: r.a,
        short,
        ended: r.e,
        file: r.f,
        d: r
            .d
            .filter(|d| d.is_finite() && *d > 0.0 && *d <= MAX_T as f64)
            .map_or(0.0, |d| d as f32),
        n: r.n.filter(|n| n.is_finite() && *n > 0.0),
        tenu: r.h,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "Alice";
    const B: &str = "Bob";
    const X: &str = "dQw4w9WgXcQ";
    const Y: &str = "9bZkp7q19f0";

    /// (v265) Vimeo et Dailymotion : `vm:`, `dm:`, dans le lecteur comme sur leurs sites.
    #[test]
    fn videos_de_vimeo_et_dailymotion() {
        assert!(valid_id("vm:76979871") && valid_id("dm:x8abcde") && valid_id(X));
        assert!(!valid_id("vm:12a") && !valid_id("dm:x") && !valid_id("vm:") && !valid_id("yt:abc"));
        assert_eq!(video_of("https://vimeo.com/76979871"), Some("vm:76979871".into()));
        assert_eq!(video_of("https://vimeo.com/channels/staffpicks/76979871"), Some("vm:76979871".into()));
        assert_eq!(video_of("https://player.vimeo.com/video/76979871?h=ab"), Some("vm:76979871".into()));
        assert_eq!(video_of("https://vimeo.com/search?q=chat"), None);
        assert_eq!(video_of("https://www.dailymotion.com/video/x8abcde"), Some("dm:x8abcde".into()));
        assert_eq!(video_of("https://dai.ly/x8abcde"), Some("dm:x8abcde".into()));
        assert_eq!(video_of("https://www.dailymotion.com/fr"), None);
        let l = watch_url("dm:x8abcde", 12.0);
        assert_eq!(video_of(&l), Some("dm:x8abcde".into()));
        assert_eq!(video_of(&l.replace(':', "%3A").replacen("https%3A", "https:", 1)), Some("dm:x8abcde".into()));
        assert!(is_player(&watch_url("vm:76979871", 0.0)));
    }

    #[test]
    fn numero_de_video_des_adresses_youtube() {
        let ok = |u: &str| video_of(u);
        assert_eq!(ok("https://www.youtube.com/watch?v=dQw4w9WgXcQ"), Some(X.into()));
        assert_eq!(
            ok("https://www.youtube.com/watch?app=desktop&v=dQw4w9WgXcQ&t=42s#x"),
            Some(X.into())
        );
        assert_eq!(ok("https://youtu.be/dQw4w9WgXcQ?si=abc"), Some(X.into()));
        assert_eq!(ok("https://m.youtube.com/shorts/dQw4w9WgXcQ"), Some(X.into()));
        assert_eq!(ok("https://www.youtube.com/embed/dQw4w9WgXcQ"), Some(X.into()));
        assert_eq!(ok("https://www.youtube.com/"), None);
        assert_eq!(ok("https://www.youtube.com/results?search_query=chat"), None);
        assert_eq!(ok("https://www.youtube.com/watch?v=court"), None);
        assert_eq!(ok("https://evil.example/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(ok("https://youtube.com.evil.example/watch?v=dQw4w9WgXcQ"), None);
        assert_eq!(ok("https://www.youtube.com/watch?v=dQw4w9WgXc<"), None);
        // (v354) Une vidéo de YouTube s'ouvre sur son site ; celles de Vimeo et de Dailymotion
        // dans le lecteur.
        assert_eq!(watch_url(X, 61.9), format!("https://www.youtube.com/watch?v={X}&t=61s"));
        assert_eq!(watch_url(X, 0.4), format!("https://www.youtube.com/watch?v={X}"));
        assert_eq!(ok(&watch_url(X, 61.9)), Some(X.into()));
        assert!(!is_player(&watch_url(X, 0.0)) && !is_player("https://viendax.github.io/"));
        assert_eq!(watch_url("vm:123", 5.0), format!("{LECTEUR}?v=vm:123&t=5"));
        assert!(is_player(&watch_url("dm:x8abcd", 0.0)));
        assert_eq!(ok("https://viendax.github.io/minelib/autre?v=dQw4w9WgXcQ"), None);
    }

    #[test]
    fn etat_de_la_page() {
        let p = parse_page(&format!(
            r#"{{"u":"https://www.youtube.com/watch?v={X}","t":12.5,"p":false,"a":false,"i":"{X}"}}"#
        ))
        .unwrap();
        assert_eq!(
            p,
            Page {
                video: Some(X.into()),
                t: 12.5,
                paused: false,
                ad: false,
                vraie_pub: false,
                short: false,
                ended: false,
                file: None,
                d: 0.0,
                n: None,
                tenu: false,
            }
        );
        // (v353) La durée et l'heure de la page.
        let p = parse_page(&format!(
            r#"{{"u":"https://www.youtube.com/watch?v={X}","t":12.5,"p":false,"d":469.8,"n":1764323456789.5}}"#
        ))
        .unwrap();
        assert_eq!((p.d, p.n), (469.8, Some(1764323456789.5)));
        let p = parse_page(&format!(
            r#"{{"u":"https://www.youtube.com/watch?v={X}","t":1,"p":false,"d":-3,"n":0}}"#
        ))
        .unwrap();
        assert_eq!((p.d, p.n), (0.0, None));
        // (v246) Un Short du site.
        let p = parse_page(&format!(
            r#"{{"u":"https://www.youtube.com/shorts/{X}","t":3,"p":false,"a":false,"i":"{X}"}}"#
        ))
        .unwrap();
        assert!(p.short && p.video.as_deref() == Some(X));
        assert!(is_short(&short_url(X)) && !is_short(&watch_url(X, 0.0)));
        assert!(!is_short("https://www.youtube.com/shorts/court"));
        // Le lecteur joue encore l'ancienne vidéo : temps pas sûr.
        let p = parse_page(&format!(
            r#"{{"u":"https://www.youtube.com/watch?v={X}","t":80,"p":false,"i":"{Y}"}}"#
        ))
        .unwrap();
        assert_eq!(p.t, -1.0);
        // Ancien navigateur (ni `a` ni `i`).
        let p = parse_page(r#"{"u":"https://www.youtube.com/","t":-1,"p":true}"#).unwrap();
        assert_eq!((p.video, p.t, p.paused, p.ad), (None, -1.0, true, false));
        assert!(parse_page("pas du json").is_none());
    }

    #[test]
    fn script_de_controle() {
        // (v302) Sur le site de Dailymotion : l'API de son lecteur.
        let js = control_js(Some(3.0), true);
        assert!(js.contains("let T=3.000;") && js.contains("d.seek(T)") && js.contains("d.pause()"));
        assert!(js.contains(r"/(^|\.)dailymotion\.com$/.test(location.hostname)"), "{js}");
        let js = control_js(Some(12.0), true);
        assert!(js.contains("seekTo(T,true)") && js.contains("pauseVideo"));
        let js = control_js(None, false);
        assert!(js.contains("let T=null;") && js.contains("playVideo"));
        assert!(!js.contains('\n'));
        assert!(js.contains("window.__mlb||"));
        // (v353) Daté : en lecture, la page ajoute le temps que le script a mis à venir ; en
        // pause, rien à ajouter.
        let js = control_js_at(Some(12.0), false, Some(1_764_323_456_789.0));
        assert!(js.contains("Date.now()-1764323456789"), "{js}");
        assert!(!control_js_at(Some(12.0), true, Some(1.0)).contains("Date.now()"));
        // (v353) Jamais au-delà de la fin ; finie, elle n'est pas relancée.
        assert!(js.contains("T>du-0.5") && js.contains("if(fin){T=null;saute=true;}"), "{js}");
        assert!(js.contains("if(T===null&&fin)saute=true;") && js.contains("if(!saute)"));
        assert!(js.contains("p.fini&&p.fini()") && js.contains("getPlayerState()===0"));
    }

    /// Une page de navigateur simulée : ouvre les vidéos, avance, obéit aux scripts.
    struct FakePage {
        url: String,
        t: f32,
        paused: bool,
        ad: f32,
        stall: f32,
        loading: Option<(f32, String, f32)>,
        report_in: f32,
        last: String,
        ended: bool,
        /// (v353) Durée des vidéos (0 : sans fin), dite dans les rapports. Comme YouTube :
        /// au bout, finie et en pause ; menée plus loin que la fin, finie ; relancée finie,
        /// elle repart de zéro.
        duree: f32,
        /// (v353) Scripts reçus (pour compter les recalages).
        evals: usize,
        /// (v489) L'agent de suivi (`edge::scripts::SUIVI_JS`), en plus simple : l'heure de la
        /// page (millisecondes, 0 : pas d'horloge, donc pas d'agent), sa consigne, l'époque de
        /// son dernier calage, s'il lui en reste un à faire ; puis ses sauts, le plus grand
        /// écart de vitesse qu'il a pris, et les consignes reçues.
        ms: f64,
        agent: Option<Cfg>,
        ep: f64,
        a_caler: bool,
        sauts: usize,
        vitesse: f32,
        consignes: usize,
        ajuste: bool,
    }

    /// (v489) La consigne lue dans un script de suivi ([`suivi_js`]).
    #[derive(Clone, Debug)]
    struct Cfg {
        v: String,
        p: bool,
        g: bool,
        t: f64,
        m: f64,
        s: bool,
        e: f64,
    }

    /// (v489) `None` : pas un script de suivi ; `Some(None)` : plus rien à tenir.
    fn lire_cfg(js: &str) -> Option<Option<Cfg>> {
        let c = js.split("window.__mlb_suit(").nth(1)?.split(')').next()?;
        if c == "null" || c.contains(",l:1,") {
            return Some(None);
        }
        let num = |k: &str| -> f64 {
            c.split(k)
                .nth(1)
                .and_then(|x| x.split([',', '}']).next())
                .and_then(|x| x.parse().ok())
                .unwrap_or(0.0)
        };
        Some(Some(Cfg {
            v: c.split("v:\"").nth(1)?.split('"').next()?.to_string(),
            p: c.contains("p:true"),
            g: c.contains("g:1"),
            t: num(",T:"),
            m: num(",m:"),
            s: num(",s:") == 1.0,
            e: num(",e:"),
        }))
    }

    impl FakePage {
        fn new() -> Self {
            Self {
                url: "https://www.youtube.com/".into(),
                t: -1.0,
                paused: true,
                ad: 0.0,
                stall: 0.0,
                loading: None,
                report_in: 0.0,
                last: String::new(),
                ended: false,
                duree: 0.0,
                evals: 0,
                ms: 0.0,
                agent: None,
                ep: -1.0,
                a_caler: false,
                sauts: 0,
                vitesse: 0.0,
                consignes: 0,
                ajuste: false,
            }
        }

        /// (v489) Où en est la vidéo partagée d'après la consigne, à l'heure de la page.
        fn voulu(&self, c: &Cfg) -> f64 {
            c.t + if c.p || c.g { 0.0 } else { (self.ms - c.m) / 1000.0 }
        }

        /// (v489) L'agent se cale s'il le peut (comme le vrai : pas pendant un chargement ou
        /// une pub, pas sur une autre vidéo, pas quand le temps est gelé) : en pause au temps
        /// exact, ou parti pile sur la vidéo partagée (le vrai y met une demi-seconde, en
        /// pause, pour partir au bon instant).
        fn cale(&mut self) {
            let Some(c) = self.agent.clone() else {
                return;
            };
            if !self.a_caler
                || self.loading.is_some()
                || self.ad > 0.0
                || c.g
                || self.video().as_deref() != Some(c.v.as_str())
            {
                return;
            }
            self.a_caler = false;
            let voulu = self.voulu(&c);
            let loin = (f64::from(self.t) - voulu).abs();
            if c.p {
                self.paused = true;
                if loin > 0.05 {
                    self.t = voulu as f32;
                    self.sauts += 1;
                }
            } else if self.paused || loin > 0.25 {
                self.t = voulu as f32;
                self.paused = false;
                self.ended = false;
                self.sauts += 1;
            }
        }

        fn act(&mut self, a: &Act) {
            match a {
                Act::Open(_, url) => {
                    let t = url
                        .split("&t=")
                        .nth(1)
                        .and_then(|s| s.trim_end_matches('s').parse().ok())
                        .unwrap_or(0.0);
                    self.loading = Some((0.8, url.clone(), t));
                    self.ended = false;
                }
                Act::Eval(_, js) => {
                    // (v489) Une page qui a l'heure a son agent : il prend la consigne, et le
                    // script d'avant (le secours) ne tourne pas.
                    if let Some(c) = lire_cfg(js).filter(|_| self.ms > 0.0) {
                        self.consignes += 1;
                        if let Some(c) = &c {
                            if c.e != self.ep {
                                self.ep = c.e;
                                self.a_caler = c.s;
                            }
                        }
                        self.agent = c;
                        self.cale();
                        return;
                    }
                    self.evals += 1;
                    let seek = js
                        .split("let T=")
                        .nth(1)
                        .and_then(|s| s.split(';').next())
                        .and_then(|v| v.parse::<f32>().ok());
                    if let Some(t) = seek {
                        if self.duree > 0.0 && t >= self.duree {
                            self.t = self.duree;
                            self.ended = true;
                        } else {
                            self.t = t;
                            self.ended = false;
                        }
                    }
                    if js.contains("pauseVideo()") {
                        self.paused = true;
                    } else {
                        if self.ended {
                            self.t = 0.0;
                            self.ended = false;
                        }
                        self.paused = false;
                    }
                }
            }
        }

        /// Avance ; renvoie un rapport toutes les 0,5 s s'il a changé.
        fn step(&mut self, dt: f32) -> Option<String> {
            if let Some((left, url, t)) = &mut self.loading {
                *left -= dt;
                if *left <= 0.0 {
                    self.url = url.clone();
                    self.t = *t;
                    self.paused = false;
                    self.loading = None;
                    // (v489) La vidéo démarre : l'agent l'arrête ou la cale à l'instant.
                    self.cale();
                }
            } else if self.ad > 0.0 {
                self.ad -= dt;
                // (v489) La pub finit : un calage permis.
                if self.ad <= 0.0 && self.agent.is_some() {
                    self.a_caler = true;
                    self.cale();
                }
            } else if self.stall > 0.0 {
                self.stall -= dt;
            } else if !self.paused && self.t >= 0.0 {
                // (v489) En lecture, l'agent ne joue que sur la vitesse.
                let mut r = 1.0_f64;
                let ici = self.video();
                if let Some(c) = self.agent.as_ref().filter(|c| !c.p && !c.g && ici.as_deref() == Some(c.v.as_str())) {
                    // (L'heure de la page est déjà celle de la fin de ce pas.)
                    let off = f64::from(self.t + dt) - self.voulu(c);
                    let a = off.abs();
                    // Comme le vrai : il s'y met au-delà de 40 ms, et ne lâche que sous 12 ms.
                    self.ajuste = a >= if self.ajuste { 0.012 } else { 0.04 };
                    if self.ajuste {
                        let lim = if a <= 1.0 {
                            0.1
                        } else if a <= 5.0 {
                            0.15
                        } else {
                            0.25
                        };
                        let k = a.clamp(0.01, lim);
                        r = if off > 0.0 { 1.0 - k } else { 1.0 + k };
                    }
                }
                self.vitesse = self.vitesse.max((r - 1.0).abs() as f32);
                let dt = dt * r as f32;
                self.t += dt;
                if self.duree > 0.0 && self.t >= self.duree {
                    self.t = self.duree;
                    self.ended = true;
                    self.paused = true;
                }
            }
            self.report_in -= dt;
            if self.report_in > 0.0 {
                return None;
            }
            self.report_in = 0.5;
            let ad = self.ad > 0.0;
            let t = if ad { 3.0 } else { self.t };
            let d = if self.duree > 0.0 && self.t >= 0.0 {
                format!(r#","d":{}"#, self.duree)
            } else {
                String::new()
            };
            // (v489) Une page qui a l'heure date son temps, à la milliseconde (comme la vraie).
            if self.ms > 0.0 {
                let r = format!(
                    r#"{{"u":"{}","t":{t:.3},"p":{},"a":{ad},"e":{}{d}"#,
                    self.url, self.paused, self.ended
                );
                return (r != self.last).then(|| {
                    self.last = r.clone();
                    format!(r#"{r},"n":{:.0}}}"#, self.ms)
                });
            }
            let r = format!(
                r#"{{"u":"{}","t":{:.1},"p":{},"a":{ad},"e":{}{d}}}"#,
                self.url,
                (t * 10.0).round() / 10.0,
                self.paused,
                self.ended
            );
            (r != self.last).then(|| {
                self.last = r.clone();
                r
            })
        }

        fn video(&self) -> Option<String> {
            video_of(&self.url)
        }
    }

    /// Un joueur : sa partie, sa position, ses écrans, la page de chaque écran.
    struct Player {
        name: &'static str,
        pos: Vec3,
        local: Vec<Placed>,
        party: Party,
        pages: HashMap<u32, FakePage>,
        /// (v318) L'origine de sa partie : ses places (`pos`, `local`) en comptent.
        origin: [i32; 3],
        /// (v353) Il peut se servir des écrans (sinon sa page ne donne aucun geste) ; son jeu
        /// est arrêté (plus rien de lui : ni annonce ni geste) ; son pas de temps.
        peut: bool,
        gele: bool,
        pas: f32,
        /// (v353) Ce que ses pages ont dit depuis sa dernière image (lu à la suivante).
        rapports: Vec<(u32, String)>,
        /// (v489) L'heure de son PC (millisecondes), celle de son jeu et de ses pages : avec
        /// elle, ses pages ont leur agent de suivi. `None` : comme avant (le script d'avant).
        horloge: Option<f64>,
    }

    impl Player {
        fn new(name: &'static str, pos: Vec3) -> Self {
            Self {
                name,
                pos,
                local: Vec::new(),
                party: Party::new(),
                pages: HashMap::new(),
                origin: [0; 3],
                peut: true,
                gele: false,
                pas: 0.0,
                rapports: Vec::new(),
                horloge: None,
            }
        }

        /// (v489) Un joueur dont les pages suivent par leur agent.
        fn suit(name: &'static str, pos: Vec3) -> Self {
            Self {
                horloge: Some(1.0e12),
                ..Self::new(name, pos)
            }
        }

        fn shown(&self) -> Vec<u32> {
            let mut ids: Vec<u32> = self.local.iter().map(Placed::id).collect();
            ids.extend(self.party.screens(&self.local).iter().map(|s| s.0.id()));
            ids
        }

        fn page(&mut self, id: u32) -> &mut FakePage {
            self.pages.get_mut(&id).unwrap()
        }
    }

    /// Fait tourner les joueurs `secs` secondes (pas de 50 ms), messages remis tout de suite.
    /// (v318) La place `v` d'une partie qui compte depuis `from`, dans une qui compte depuis
    /// `to` (sur la carte bouclée).
    fn moved(v: Vec3, from: [i32; 3], to: [i32; 3]) -> Vec3 {
        let w = |a: i32, b: i32| minelib_world::lap::wrap_block(a as i64 - b as i64) as f32;
        Vec3::new(v.x + w(from[0], to[0]), v.y, v.z + w(from[2], to[2]))
    }

    fn run(players: &mut [Player], secs: f32) {
        let dt = 0.05;
        // (v353) Un joueur dont le jeu fait de grosses images (`pas`) n'avance qu'à chacune,
        // du temps réel écoulé depuis la précédente.
        let mut attente: Vec<f32> = vec![0.0; players.len()];
        for _ in 0..(secs / dt).round() as usize {
            let seen: Vec<(String, Vec3, [i32; 3])> = players
                .iter()
                .map(|p| (p.name.to_string(), p.pos, p.origin))
                .collect();
            let mut mail = Vec::new();
            for (k, p) in players.iter_mut().enumerate() {
                p.party.set_origin(p.origin);
                let ids = p.shown();
                p.pages.retain(|id, _| ids.contains(id));
                for id in &ids {
                    p.pages.entry(*id).or_insert_with(FakePage::new);
                }
                // (v489) L'heure de son PC avance, pour son jeu comme pour ses pages.
                if let Some(h) = p.horloge.as_mut() {
                    *h += f64::from(dt) * 1000.0;
                }
                let heure = p.horloge;
                // Ses pages avancent toujours (le navigateur ne s'arrête pas avec le jeu) ; ce
                // qu'elles disent attend sa prochaine image.
                for id in ids {
                    if let Some(h) = heure {
                        p.page(id).ms = h;
                    }
                    if let Some(r) = p.page(id).step(dt) {
                        p.rapports.push((id, r));
                    }
                }
                if p.gele {
                    p.rapports.clear();
                    continue;
                }
                attente[k] += dt;
                if attente[k] + 1e-4 < p.pas {
                    continue;
                }
                let dt_jeu = std::mem::take(&mut attente[k]);
                if let Some(h) = heure {
                    p.party.set_horloge(h);
                }
                for (id, r) in std::mem::take(&mut p.rapports) {
                    p.party.observe(id, &r, p.name, p.peut);
                }
                let others: Vec<(String, Vec3)> = seen
                    .iter()
                    .filter(|s| s.0 != p.name)
                    .map(|s| (s.0.clone(), moved(s.1, s.2, p.origin)))
                    .collect();
                for a in p.party.update(dt_jeu, &p.local, &others) {
                    let (Act::Open(id, _) | Act::Eval(id, _)) = &a;
                    if let Some(page) = p.pages.get_mut(id) {
                        page.act(&a);
                    }
                }
                for (to, data) in p.party.take_out() {
                    mail.push((p.name, p.pos, p.origin, to, data));
                }
            }
            for (from, pos, origin, to, data) in mail {
                for q in players.iter_mut() {
                    if to.iter().any(|n| n.eq_ignore_ascii_case(q.name)) {
                        let local = q.local.clone();
                        let pos = moved(pos, origin, q.origin);
                        assert!(q.party.receive(from, &data, Some(pos), &local));
                    }
                }
            }
        }
    }

    /// (v246) Alice glisse d'un Short à l'autre sur le site : Bob est amené à chacun, sur
    /// le site aussi (jamais dans le lecteur).
    #[test]
    fn les_shorts_se_suivent_sur_le_site() {
        les_shorts_se_suivent_sur_le_site_();
        // (v355) Glisser au Short suivant à la fin du précédent (il tourne en boucle) reste un
        // geste : ce n'est pas la lecture automatique du site.
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        for p in ps.iter_mut() {
            p.page(id).duree = 8.0;
        }
        ps[0].page(id).act(&Act::Open(id, short_url(X)));
        run(&mut ps, 7.5);
        let page = ps[0].page(id);
        assert!(page.t >= 5.5 || page.ended, "Short à {}", page.t);
        page.url = short_url(Y);
        (page.t, page.paused, page.ended) = (0.0, false, false);
        run(&mut ps, 4.0);
        assert_eq!(ps[1].party.tracks[&id].video.id, Y);
        assert_eq!(ps[1].page(id).url, short_url(Y));
    }

    fn les_shorts_se_suivent_sur_le_site_() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, short_url(X)));
        run(&mut ps, 6.0);
        assert_eq!(ps[1].page(id).url, short_url(X));
        // Short suivant.
        ps[0].page(id).act(&Act::Open(id, short_url(Y)));
        run(&mut ps, 6.0);
        assert_eq!(ps[1].page(id).url, short_url(Y));
        assert_eq!(ps[0].page(id).url, short_url(Y));
        // Puis une vidéo ordinaire : (v354) sur le site aussi (plus de lecteur embarqué).
        ps[1].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 7.0);
        let u = &ps[0].page(id).url;
        assert!(u.starts_with("https://www.youtube.com/watch?v=") && !is_short(u), "{u}");
        assert_eq!(ps[0].page(id).video().as_deref(), Some(X));
    }

    /// (v293) Une pub chez Bob sur un Short : Alice l'attend (Short en pause, temps arrêté),
    /// puis tous deux reprennent ensemble. Carol, arrivée sur le Short déjà commencé,
    /// n'arrête personne avec la sienne. Le Short qui attend le regard n'est pas une pub.
    #[test]
    fn une_pub_sur_un_short_fait_attendre_tout_le_monde_sauf_les_nouveaux() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
            Player::new("Carol", Vec3::new(500.0, 65.0, 6.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, short_url(X)));
        run(&mut ps, 2.0);
        assert_eq!(ps[1].page(id).url, short_url(X));
        // Bob a une pub de 6 s : Alice attend, son temps ne bouge plus.
        ps[1].page(id).ad = 6.0;
        run(&mut ps, 1.5);
        assert!(ps[0].page(id).paused, "Alice n'attend pas la pub de Bob");
        let gele = ps[0].page(id).t;
        run(&mut ps, 3.0);
        assert!(ps[0].page(id).paused);
        assert!(close(ps[0].page(id).t, gele, 0.01), "{} / {gele}", ps[0].page(id).t);
        assert!(!ps[0].party.tracks[&id].video.paused, "ce n'est pas une pause de quelqu'un");
        // La pub finie : tout le monde reprend, ensemble.
        run(&mut ps, 4.0);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 1.5), "Alice {a}, Bob {b}");
        assert!(a < gele + 4.5, "Alice a sauté la pub de Bob : {gele} puis {a}");
        // Carol arrive sur le Short déjà commencé : sa pub n'arrête personne.
        ps[2].pos = Vec3::new(-3.0, 65.0, 8.0);
        run(&mut ps, 4.0);
        assert_eq!(ps[2].page(id).url, short_url(X));
        assert!(ps[2].party.tracks[&id].arrivant);
        ps[2].page(id).ad = 5.0;
        run(&mut ps, 2.0);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused, "la pub de Carol a arrêté les autres");
        // Le Short attend le regard chez Bob (« w ») : ce n'est pas une pub.
        let p = parse_page(&format!(
            r#"{{"u":"{}","t":0,"p":true,"a":false,"w":true,"i":"{X}"}}"#,
            short_url(X)
        ))
        .unwrap();
        assert!(p.ad && !p.vraie_pub);
    }

    /// (v253) Bob clique une vidéo pendant celle d'Alice : elle va dans la file de tous, et
    /// passe quand celle d'Alice finit. Une croix l'en retire. Sans vidéo en cours, un clic
    /// l'ouvre.
    #[test]
    fn la_file_d_attente_se_partage_et_avance() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        // Rien en cours : le clic ouvre la vidéo.
        assert_eq!(
            ps[1].party.order(id, &format!(r#"{{"clic":"{X}"}}"#), B, false),
            Some(Act::Open(id, watch_url(X, 0.0)))
        );
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 6.0);
        // Bob clique Y à côté de X (sur le site de YouTube) : dans la file, et (v354) sa page,
        // déjà sur X, n'est pas rechargée.
        let a = ps[1].party.order(id, &format!(r#"{{"clic":"{Y}"}}"#), B, false);
        assert_eq!(a, None);
        let z = "aaaaaaaaaaa";
        // Un deuxième clic, depuis les recherches du site : dans la file aussi, et sa page
        // revient à X. (v292 : depuis la recherche à côté, un clic lance la vidéo, voir
        // `un_clic_dans_la_recherche_lance_ou_ajoute`.)
        ps[1].page(id).url = "https://www.youtube.com/results?search_query=chat".into();
        run(&mut ps, 0.6);
        let a = ps[1].party.order(id, &format!(r#"{{"clic":"{z}"}}"#), B, false);
        assert!(matches!(&a, Some(Act::Open(_, u)) if u.contains(X)), "{a:?}");
        if let Some(a) = &a {
            ps[1].page(id).act(a);
        }
        run(&mut ps, 2.0);
        for p in &ps {
            assert_eq!(p.party.tracks[&id].video.queue, vec![Y.to_string(), z.to_string()]);
            assert_eq!(p.party.tracks[&id].video.id, X);
        }
        // Une croix chez Alice retire z (le bon rang et le bon numéro seulement ; v291 : rangs
        // de la playlist entière, X en cours au rang 0).
        assert_eq!(ps[0].party.order(id, &format!(r#"{{"retire":1,"v":"{z}"}}"#), A, false), None);
        assert_eq!(ps[0].party.tracks[&id].video.queue.len(), 2);
        ps[0].party.order(id, &format!(r#"{{"retire":2,"v":"{z}"}}"#), A, false);
        run(&mut ps, 2.0);
        assert_eq!(ps[1].party.tracks[&id].video.queue, vec![Y.to_string()]);
        // La vidéo d'Alice finit : tout le monde passe à Y, la file se vide.
        ps[0].page(id).ended = true;
        ps[0].page(id).paused = true;
        run(&mut ps, 7.0);
        for p in &mut ps {
            assert_eq!(p.page(id).video().as_deref(), Some(Y));
            assert!(p.party.tracks[&id].video.queue.is_empty());
            // (v291) X reste dans la playlist, avec les vues.
            assert_eq!(p.party.tracks[&id].video.lus, vec![X.to_string()]);
        }
        // (v289) Le volet montre la playlist de l'écran.
        let l = ps[0].party.liste(id).unwrap();
        assert_eq!((l.lus, l.id, l.queue.len(), l.pause), (&[X.to_string()][..], Y, 0, false));
        assert!(ps[0].party.liste(id + 1).is_none());
    }

    /// (v291) La playlist entière : un clic lance une vidéo (vues avant, à suivre après), les
    /// flèches échangent deux voisines, vues comprises, sans arrêter celle en cours ; une page
    /// Google (ou tout autre site) n'y touche pas ; une autre vidéo ouverte à la main passe
    /// celle d'avant dans les vues.
    #[test]
    fn la_playlist_se_lance_se_range_et_reste() {
        let mut p = Party::new();
        let ecran = screen_at(0);
        let id = ecran.id();
        let (a, b, c, d) = ("aaaaaaaaaaa", "bbbbbbbbbbb", "ccccccccccc", "ddddddddddd");
        let page = |v: &str| {
            format!(r#"{{"u":"{}","t":12,"p":false,"a":false,"i":"{v}","e":false}}"#, watch_url(v, 0.0))
        };
        p.observe(id, &page(a), A, true);
        for v in [b, c, d] {
            p.order(id, &format!(r#"{{"clic":"{v}"}}"#), A, false);
        }
        let liste = |p: &Party| {
            let l = p.liste(id).unwrap();
            (l.lus.to_vec(), l.id.to_string(), l.queue.to_vec())
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(liste(&p), (s(&[]), a.to_string(), s(&[b, c, d])));
        // Une page Google, puis un autre site : la playlist ne bouge pas, et la vidéo en
        // cours se met en pause là où elle en était.
        p.update(3.0, &[ecran], &[]);
        assert!(!p.tracks[&id].video.paused);
        let avant = p.tracks[&id].now();
        p.observe(id, r#"{"u":"https://www.google.com/search?q=chat","t":-1,"p":true,"a":false,"i":"","e":false}"#, A, true);
        p.update(5.0, &[ecran], &[]);
        p.observe(id, r#"{"u":"https://www.twitch.tv/","t":-1,"p":true,"a":false,"i":"","e":false}"#, A, true);
        assert_eq!(liste(&p), (s(&[]), a.to_string(), s(&[b, c, d])));
        assert!(p.liste(id).unwrap().pause, "en pause");
        assert!(close(p.tracks[&id].now(), avant, 0.01), "{} / {avant}", p.tracks[&id].now());
        // Un clic sur elle : elle reprend à cet endroit, et la page y revient.
        let reprend = |i: usize, v: &str| format!(r#"{{"reprend":{i},"v":"{v}"}}"#);
        assert_eq!(p.order(id, &reprend(1, b), A, false), None);
        assert!(p.liste(id).unwrap().pause, "pas la bonne : rien");
        p.order(id, &reprend(0, a), A, false);
        assert!(!p.liste(id).unwrap().pause);
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(
            acts.iter().any(|x| matches!(x, Act::Open(_, u) if u.contains(a) && u.contains(&format!("t={}", avant as u32)))),
            "{acts:?}"
        );
        // Pas en pause : la page seule y revient, au temps de tous.
        let ici = p.order(id, &reprend(0, a), A, false);
        assert!(matches!(&ici, Some(Act::Open(_, u)) if u.contains(a)), "{ici:?}");
        // Clic sur c (rang 2) : elle se lance ; a et b sont vues, d à suivre.
        let joue = |i: usize, v: &str| format!(r#"{{"joue":{i},"v":"{v}"}}"#);
        assert_eq!(p.order(id, &joue(2, b), A, false), None, "mauvais numéro : rien");
        assert_eq!(liste(&p).1, a);
        p.order(id, &joue(2, c), A, false);
        assert_eq!(liste(&p), (s(&[a, b]), c.to_string(), s(&[d])));
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(acts.iter().any(|x| matches!(x, Act::Open(_, u) if u.contains(c))), "{acts:?}");
        // Monter d au-dessus de c (en cours) : d passe dans les vues, c continue.
        let t = p.tracks[&id].now();
        p.order(id, &format!(r#"{{"monte":3,"v":"{d}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[a, b, d]), c.to_string(), s(&[])));
        assert!(close(p.tracks[&id].now(), t, 0.01) && !p.tracks[&id].video.paused);
        // Descendre a (une vue) : elle reste vue tant qu'elle est avant c.
        p.order(id, &format!(r#"{{"descend":0,"v":"{a}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[b, a, d]), c.to_string(), s(&[])));
        // Descendre c (en cours) sous rien : rien ; monter c : d devient à suivre.
        p.order(id, &format!(r#"{{"descend":3,"v":"{c}"}}"#), A, false);
        assert_eq!(liste(&p).1, c);
        p.order(id, &format!(r#"{{"monte":3,"v":"{c}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[b, a]), c.to_string(), s(&[d])));
        // Relancer une vue (b, rang 0) : tout le reste est à suivre.
        p.order(id, &joue(0, b), A, false);
        assert_eq!(liste(&p), (s(&[]), b.to_string(), s(&[a, c, d])));
        // Une autre vidéo ouverte à la main sur la page : b passe dans les vues.
        p.update(6.0, &[ecran], &[]);
        let x = "xxxxxxxxxxx";
        p.observe(id, &page(b), A, true);
        p.observe(id, &page(x), A, true);
        assert_eq!(liste(&p), (s(&[b]), x.to_string(), s(&[a, c, d])));
        // (v302) × sur celle en cours : la suivante se lance à sa place, sans passer dans les
        // vues ; (v441) sans suivante, plus rien en cours (elle ne va pas non plus dans les
        // vues), et la page quitte la vidéo pour l'accueil.
        p.update(6.0, &[ecran], &[]);
        p.order(id, &format!(r#"{{"retire":1,"v":"{x}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[b]), a.to_string(), s(&[c, d])));
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(acts.iter().any(|y| matches!(y, Act::Open(_, u) if u.contains(a))), "{acts:?}");
        p.order(id, &joue(3, d), A, false);
        assert_eq!(liste(&p), (s(&[b, a, c]), d.to_string(), s(&[])));
        p.order(id, &format!(r#"{{"retire":3,"v":"{d}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[b, a, c]), String::new(), s(&[])), "plus rien en cours");
        assert!(p.tracks[&id].video.valid() && !p.liste(id).unwrap().fini);
        let acts = p.update(0.05, &[ecran], &[]);
        assert_eq!(acts, vec![Act::Open(id, crate::screen::HOME_URL.to_string())]);
        assert!(p.update(0.05, &[ecran], &[]).is_empty(), "une seule fois");
        // Les vues se rangent et se retirent encore ; rien ne se met en pause ni ne reprend.
        p.order(id, &format!(r#"{{"descend":0,"v":"{b}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[a, b, c]), String::new(), s(&[])));
        p.order(id, &format!(r#"{{"retire":2,"v":"{c}"}}"#), A, false);
        assert_eq!(liste(&p), (s(&[a, b]), String::new(), s(&[])));
        for o in [format!(r#"{{"bascule":2,"v":"{d}"}}"#), format!(r#"{{"retire":2,"v":"{d}"}}"#)] {
            assert_eq!(p.order(id, &o, A, false), None);
            assert_eq!(liste(&p), (s(&[a, b]), String::new(), s(&[])), "{o}");
        }
        // Un clic sur une vue la relance (les suivantes à suivre).
        p.order(id, &joue(0, a), A, false);
        assert_eq!(liste(&p), (s(&[]), a.to_string(), s(&[b])));
        // Jamais plus de MAX_LISTE : les plus anciennes vues s'en vont.
        let mut v = p.tracks[&id].video.clone();
        let (l, _) = v.liste();
        let mut grande: Vec<String> = (0..MAX_LISTE + 5).map(|k| format!("{k:011}")).collect();
        let n = l.len();
        grande.extend(l);
        let pos = grande.len() - n;
        v.set_liste(grande, pos);
        assert_eq!(v.lus.len() + v.queue.len(), MAX_LISTE);
        assert!(v.valid());
        assert_eq!(v.id, a);
        assert_eq!(v.queue, s(&[b]));
    }

    /// (v441) « Sur la télé je dois pouvoir supprimer la vidéo en cours de lecture quoi qu'il
    /// arrive par la playlist » (Viendax, 30 novembre, 20 h 01). Le × de la vidéo en cours la
    /// retire même sans suivante : en lecture, en pause, finie, un Short, la page partie
    /// ailleurs, et chez celui qui ne l'a pas lancée. Plus rien en cours chez tous ; les vues
    /// restent (sans elle) ; chaque page qui la montrait revient à l'accueil et ne la rend pas
    /// à l'écran ; une page ailleurs y reste. Puis une vidéo cliquée sur le site se lance pour
    /// tous, et un nouveau venu reçoit l'écran sans vidéo. Un jeu d'avant refuse le numéro vide
    /// (il ignore cet état).
    #[test]
    fn la_video_en_cours_se_retire_quoi_qu_il_arrive() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
            Player::new("Carol", Vec3::new(500.0, 65.0, 6.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        let accueil = crate::screen::HOME_URL;
        // Y déjà vue.
        ps[0].page(id).act(&Act::Open(id, watch_url(Y, 0.0)));
        run(&mut ps, 6.0);
        // Le × de la vidéo en cours, de chez `qui` (rang juste après les vues).
        let retire = |ps: &mut [Player], qui: usize, v: &str| {
            let l = ps[qui].party.liste(id).unwrap();
            assert_eq!((l.id, l.queue.len()), (v, 0), "{v} en cours, rien à suivre");
            let o = format!(r#"{{"retire":{},"v":"{v}"}}"#, l.lus.len());
            let name = ps[qui].name;
            assert_eq!(ps[qui].party.order(id, &o, name, false), None);
            let l = ps[qui].party.liste(id).unwrap();
            assert_eq!((l.lus, l.id), (&[Y.to_string()][..], ""), "aussitôt chez {name}");
        };
        let rien = |ps: &[Player], cas: &str| {
            for p in ps.iter().take(2) {
                let l = p.party.liste(id).unwrap();
                assert_eq!((l.lus, l.id, l.queue.len()), (&[Y.to_string()][..], "", 0), "{cas} : {}", p.name);
            }
        };
        let cas: [(&str, usize); 6] =
            [("lecture", 0), ("pause", 0), ("finie", 0), ("short", 0), ("ailleurs", 0), ("par Bob", 1)];
        for (cas, qui) in cas {
            let url = if cas == "short" { short_url(X) } else { watch_url(X, 0.0) };
            for page in ps.iter_mut().filter_map(|p| p.pages.get_mut(&id)) {
                page.duree = if cas == "finie" { 8.0 } else { 0.0 };
            }
            ps[0].page(id).act(&Act::Open(id, url));
            run(&mut ps, 6.0);
            let chez_bob = &ps[1].pages[&id];
            assert_eq!(chez_bob.video().as_deref(), Some(X), "{cas} : Bob suit");
            assert_eq!(is_short(&chez_bob.url), cas == "short", "{cas} : {}", chez_bob.url);
            let l = ps[0].party.liste(id).unwrap();
            assert_eq!((l.lus, l.id), (&[Y.to_string()][..], X), "{cas}");
            match cas {
                "pause" => {
                    ps[0].party.order(id, &format!(r#"{{"bascule":1,"v":"{X}"}}"#), A, false);
                    run(&mut ps, 2.0);
                    assert!(ps[1].page(id).paused && ps[0].party.liste(id).unwrap().pause);
                }
                "finie" => {
                    run(&mut ps, 4.0);
                    assert!(ps[0].page(id).ended && ps[0].party.liste(id).unwrap().fini);
                }
                "ailleurs" => {
                    ps[0].page(id).url = "https://www.google.com/search?q=chat".into();
                    run(&mut ps, 2.0);
                }
                _ => {}
            }
            retire(&mut ps, qui, X);
            if cas == "lecture" {
                // Le temps d'aller à l'accueil, la page dit encore la vidéo retirée (la fin d'une
                // pub, puis elle joue) : elle ne la rend pas à l'écran.
                run(&mut ps, 0.05);
                for (pub_, t) in [(true, 3.0), (false, 20.0)] {
                    let u = watch_url(X, 0.0);
                    let j = format!(r#"{{"u":"{u}","t":{t},"p":false,"a":{pub_},"e":false}}"#);
                    ps[0].party.observe(id, &j, A, true);
                }
                assert_eq!(ps[0].party.liste(id).unwrap().id, "");
            }
            run(&mut ps, 2.0);
            rien(&ps, cas);
            // Les pages qui la montraient sont à l'accueil ; celle partie ailleurs y reste.
            for (k, p) in ps.iter().enumerate().take(2) {
                let voulue = if cas == "ailleurs" && k == 0 { "https://www.google.com/search?q=chat" } else { accueil };
                assert_eq!(p.pages[&id].url, voulue, "{cas} : {}", p.name);
            }
            // Rien ne revient ensuite.
            run(&mut ps, 5.0);
            rien(&ps, cas);
        }
        // Bob clique Z sur le site : elle se lance pour tous, Y reste vue.
        let z = "zzzzzzzzzzz";
        assert_eq!(ps[1].party.order(id, &format!(r#"{{"clic":"{z}"}}"#), B, false), None);
        run(&mut ps, 6.0);
        for p in ps.iter_mut().take(2) {
            let l = p.party.liste(id).unwrap();
            assert_eq!((l.lus, l.id, l.queue.len()), (&[Y.to_string()][..], z, 0), "{}", p.name);
            assert_eq!(p.page(id).video().as_deref(), Some(z), "{}", p.name);
        }
        // Retirée de nouveau ; Carol arrive : l'écran, sans vidéo, et sa page reste à l'accueil.
        retire(&mut ps, 0, z);
        run(&mut ps, 2.0);
        ps[2].pos = Vec3::new(-3.0, 65.0, 8.0);
        run(&mut ps, 4.0);
        let l = ps[2].party.liste(id).expect("Carol a l'écran d'Alice");
        assert_eq!((l.lus, l.id), (&[Y.to_string()][..], ""));
        assert_eq!(ps[2].page(id).url, accueil);
        // Le numéro vide, sans file : refusé par un jeu d'avant (`valid_id`), seul état sans
        // numéro permis ici.
        assert!(!valid_id(""));
        let mut v = ps[0].party.tracks[&id].video.clone();
        assert!(v.arretee() && v.valid());
        v.queue.push(X.to_string());
        assert!(!v.valid(), "plus rien en cours avec une suivante");
    }

    /// (v300) La première vidéo lue est dans la playlist même si elle a attendu le regard
    /// (« en pub ») avant de démarrer ; un clic sur elle dans la playlist la met en pause, un
    /// autre la reprend, sans recharger la page.
    #[test]
    fn la_premiere_video_est_dans_la_playlist_et_un_clic_la_met_en_pause() {
        let mut p = Party::new();
        let ecran = screen_at(0);
        let id = ecran.id();
        let etat = |t: f32, pause: bool, pub_: bool| {
            format!(
                r#"{{"u":"{}","t":{t},"p":{pause},"a":{pub_},"i":"{X}","e":false}}"#,
                watch_url(X, 0.0)
            )
        };
        p.observe(id, &etat(0.0, true, true), A, true);
        assert!(p.liste(id).is_none(), "elle attend le regard");
        p.observe(id, &etat(0.5, false, false), A, true);
        assert_eq!(p.liste(id).map(|l| l.id), Some(X), "la première vidéo lue est dans la playlist");
        p.update(0.05, &[ecran], &[]);
        // Un clic sur elle : pause, sans recharger la page.
        let bascule = format!(r#"{{"bascule":0,"v":"{X}"}}"#);
        assert_eq!(p.order(id, &bascule, A, false), None);
        assert!(p.liste(id).unwrap().pause);
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(matches!(&acts[..], [Act::Eval(_, js)] if js.contains("pauseVideo()")), "{acts:?}");
        p.observe(id, &etat(0.6, true, false), A, true);
        p.update(2.0, &[ecran], &[]);
        assert!(p.liste(id).unwrap().pause, "toujours en pause");
        // Un autre : reprise.
        assert_eq!(p.order(id, &bascule, A, false), None);
        assert!(!p.liste(id).unwrap().pause);
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(matches!(&acts[..], [Act::Eval(_, js)] if js.contains("playVideo()")), "{acts:?}");
    }

    /// (v302) Les cas de la playlist auxquels on n'avait pas pensé : une vidéo finie se relance
    /// d'un clic ; le site qui passe tout seul à une autre vidéo après la fin laisse la place
    /// à la suivante de la playlist ; glisser d'un Short à l'autre ne remplit pas les vues ;
    /// l'état d'une vidéo sur le site de Dailymotion (son lecteur) est lu.
    #[test]
    fn les_cas_oublies_de_la_playlist() {
        let mut p = Party::new();
        let ecran = screen_at(0);
        let id = ecran.id();
        let etat = |u: &str, i: &str, t: f32, pause: bool, e: bool| {
            format!(r#"{{"u":"{u}","t":{t},"p":{pause},"a":false,"i":"{i}","e":{e}}}"#)
        };
        let lec = watch_url(X, 0.0);
        p.observe(id, &etat(&lec, X, 1.0, false, false), A, true);
        p.update(0.05, &[ecran], &[]);
        p.observe(id, &etat(&lec, X, 200.0, true, true), A, true);
        let l = p.liste(id).unwrap();
        assert!(l.fini && l.id == X);
        // Finie : un clic la relance depuis le début.
        p.order(id, &format!(r#"{{"bascule":0,"v":"{X}"}}"#), A, false);
        assert!(!p.liste(id).unwrap().pause);
        let acts = p.update(0.05, &[ecran], &[]);
        assert!(matches!(&acts[..], [Act::Eval(_, js)] if js.contains("let T=0.0") && js.contains("playVideo()")), "{acts:?}");
        // Finie sans suivante, puis une vidéo arrive dans la playlist, et le site passe tout
        // seul à une recommandation : c'est la suivante de la playlist qui vient.
        p.update(3.0, &[ecran], &[]);
        p.observe(id, &etat(&lec, X, 200.0, true, true), A, true);
        p.tracks.get_mut(&id).unwrap().video.queue.push(Y.to_string());
        p.observe(id, &etat(&watch_url("rrrrrrrrrrr", 0.0), "rrrrrrrrrrr", 0.0, false, false), A, true);
        let l = p.liste(id).unwrap();
        assert_eq!((l.lus, l.id), (&[X.to_string()][..], Y));
        // Glisser d'un Short à l'autre : les Shorts vus ne vont pas dans les vues.
        let mut p = Party::new();
        let court = |v: &str| etat(&short_url(v), v, 1.0, false, false);
        for v in [X, Y, "sssssssssss"] {
            p.observe(id, &court(v), A, true);
        }
        let l = p.liste(id).unwrap();
        assert_eq!((l.lus.len(), l.id), (0, "sssssssssss"));
        // Le site de Dailymotion : temps, pause et pub lus par l'API de son lecteur.
        let d = parse_page(
            r#"{"u":"https://www.dailymotion.com/video/xbzlecq?mlb=site&start=5","t":12.3,"p":false,"a":false,"i":"dm:xbzlecq","e":false}"#,
        )
        .unwrap();
        assert_eq!((d.video.as_deref(), d.t, d.paused), (Some("dm:xbzlecq"), 12.3, false));
        let autre = parse_page(
            r#"{"u":"https://www.dailymotion.com/video/xbzlecq","t":12.3,"p":false,"a":false,"i":"dm:xautre1","e":false}"#,
        )
        .unwrap();
        assert_eq!(autre.t, -1.0, "le lecteur est déjà sur une autre vidéo : temps pas sûr");
    }

    /// (v292) Depuis la recherche ouverte par la playlist, un clic **lance** la vidéo (demande
    /// du propriétaire ; v259 : elle allait au bout de la file) : celle en cours passe dans
    /// les vues, les à suivre restent, et une vidéo déjà à suivre en sort. (v296) Sauf si une
    /// lecture est en cours (pas en pause, pas finie ; Shorts compris) : au bout de la
    /// playlist. Un Short qui finit un tour passe à la suivante.
    #[test]
    fn un_clic_dans_la_recherche_lance_ou_ajoute() {
        let mut p = Party::new();
        let id = 7;
        let clic = |v: &str| format!(r#"{{"clic":"{v}"}}"#);
        let (z, w) = ("zzzzzzzzzzz", "wwwwwwwwwww");
        // Pas même une vidéo sur la page : elle s'ouvre.
        assert_eq!(p.order(id, &clic(Y), A, true), Some(Act::Open(id, watch_url(Y, 0.0))));
        // Le lecteur montre X, pas encore lancée (« en pub » : rien de partagé, en pause).
        let etat = format!(
            r#"{{"u":"{}","t":0,"p":true,"a":true,"i":"{X}","e":false,"o":true,"r":true}}"#,
            watch_url(X, 0.0)
        );
        p.observe(id, &etat, A, true);
        assert!(p.tracks.get(&id).is_none());
        assert_eq!(p.order(id, &clic(Y), A, true), None);
        let liste = |p: &Party| {
            let l = p.liste(id).unwrap();
            (l.lus.to_vec(), l.id.to_string(), l.queue.to_vec(), l.pause)
        };
        let s = |v: &[&str]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        assert_eq!(liste(&p), (s(&[X]), Y.to_string(), s(&[]), false));
        assert!(p.tracks[&id].applied.is_none(), "la page va l'ouvrir");
        // Y joue : z va au bout de la playlist, une seule fois.
        assert_eq!(p.order(id, &clic(z), A, true), None);
        assert_eq!(p.order(id, &clic(z), A, true), None);
        assert_eq!(liste(&p), (s(&[X]), Y.to_string(), s(&[z]), false));
        // Y en pause : z se lance, et n'est plus à suivre.
        p.tracks.get_mut(&id).unwrap().video.paused = true;
        assert_eq!(p.order(id, &clic(z), A, true), None);
        assert_eq!(liste(&p), (s(&[X, Y]), z.to_string(), s(&[]), false));
        // z finie : w se lance.
        let fin = format!(r#"{{"u":"{}","t":30,"p":true,"a":false,"i":"{z}","e":true}}"#, watch_url(z, 30.0));
        p.observe(id, &fin, A, true);
        assert_eq!(p.order(id, &clic(w), A, true), None);
        assert_eq!(liste(&p).1, w);
        // Celle en cours : la page y revient seulement.
        assert!(matches!(p.order(id, &clic(w), A, true), Some(Act::Open(_, u)) if u.contains(w)));
        assert_eq!(liste(&p).1, w);
        // Un Short qui joue : la cliquée va dans la playlist ; au bout de son tour, elle passe.
        let mut p = Party::new();
        let court = |t: f32, e: bool| {
            format!(r#"{{"u":"{}","t":{t},"p":false,"a":false,"i":"{X}","e":{e}}}"#, short_url(X))
        };
        p.observe(id, &court(2.0, false), A, true);
        assert!(p.tracks[&id].video.short && !p.tracks[&id].video.paused);
        assert_eq!(p.order(id, &clic(Y), A, true), None);
        assert_eq!(liste(&p), (s(&[]), X.to_string(), s(&[Y]), false));
        p.observe(id, &court(0.3, true), A, true);
        assert_eq!(liste(&p), (s(&[X]), Y.to_string(), s(&[]), false));
        assert!(!p.tracks[&id].video.short, "la suivante s'ouvre dans le lecteur");
    }

    fn screen_at(x: i32) -> Placed {
        Placed::new([x, 64, 0], [0, 0, 1], Vec3::new(x as f32, 65.0, 6.0), crate::screen::NORMAL)
    }

    fn close(a: f32, b: f32, tol: f32) -> bool {
        (a - b).abs() <= tol
    }

    /// (v318) Deux joueurs dont les parties comptent depuis des origines différentes (loin du
    /// centre du monde, et de part et d'autre de la limite de la carte bouclée) regardent
    /// ensemble : l'écran de l'un est chez l'autre à sa place, et la vidéo suit.
    #[test]
    fn des_parties_comptees_de_loin_regardent_ensemble() {
        let half = minelib_world::lap::HALF as i32;
        for (oa, ob, at, bob) in [
            ([0, 0, 0], [4096, 0, 0], 0, Vec3::new(-4093.0, 65.0, 8.0)),
            (
                [half - 4096, 0, 0],
                [-half + 4096, 0, 0],
                4090,
                Vec3::new(-4094.0, 65.0, 8.0),
            ),
        ] {
            let s = screen_at(at);
            let mut ps = vec![
                Player::new(A, Vec3::new(at as f32, 65.0, 6.0)),
                Player::new(B, bob),
            ];
            ps[0].origin = oa;
            ps[1].origin = ob;
            ps[0].local.push(s);
            ps[0].party.screens_changed();
            run(&mut ps, 1.0);
            // Chez Bob, l'écran d'Alice est à sa place (comptée depuis l'origine de Bob).
            let theirs = ps[1].party.screens(&[]);
            assert_eq!(theirs.len(), 1, "{theirs:?}");
            let seen = theirs[0].0;
            let want = moved(Vec3::new(at as f32, 64.0, 0.0), oa, ob);
            assert_eq!(seen.block, [want.x as i32, 64, 0]);
            assert!((want.x - bob.x).abs() < 16.0, "près de Bob");
            // Alice ouvre une vidéo : Bob l'ouvre aussi, sur son écran à lui (son numéro ici).
            let (ida, idb) = (s.id(), seen.id());
            ps[0].page(ida).act(&Act::Open(ida, watch_url(X, 0.0)));
            run(&mut ps, 6.0);
            assert_eq!(ps[1].page(idb).video().as_deref(), Some(X));
            // Bob met en pause : Alice aussi.
            ps[1].page(idb).paused = true;
            run(&mut ps, 2.0);
            assert!(ps[0].page(ida).paused, "pause de Bob pas suivie");
        }
    }

    #[test]
    fn on_regarde_ensemble() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        // Bob voit l'écran d'Alice (et sait à qui il est).
        assert_eq!(ps[1].party.screens(&[]), vec![(s, A.to_string())]);

        // Alice ouvre une vidéo sur son écran : Bob l'ouvre aussi, au même temps.
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 6.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        assert!(!ps[1].page(id).paused);
        assert!(close(a, b, 1.5), "Alice {a}, Bob {b}");

        // Bob met en pause : Alice aussi.
        ps[1].page(id).paused = true;
        run(&mut ps, 2.0);
        assert!(ps[0].page(id).paused, "pause de Bob pas suivie");
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 1.0), "Alice {a}, Bob {b}");

        // Alice relance et avance à 120 s : Bob suit.
        ps[0].page(id).paused = false;
        ps[0].page(id).t = 120.0;
        run(&mut ps, 3.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[1].page(id).paused);
        assert!(a > 120.0 && close(a, b, 1.5), "Alice {a}, Bob {b}");

        // (v354) Une pub chez Bob : Alice l'attend (sa page en pause, le temps partagé
        // arrêté), puis tous deux reprennent ensemble (avant la v354, seulement sur un Short :
        // Alice continuait et Bob sautait ce qu'il avait raté).
        let avant = ps[0].page(id).t;
        ps[1].page(id).ad = 4.0;
        run(&mut ps, 3.0);
        assert!(ps[0].page(id).paused, "Alice n'attend pas la pub de Bob");
        assert!(ps[0].page(id).t < avant + 1.5, "Alice a continué : {avant} puis {}", ps[0].page(id).t);
        run(&mut ps, 8.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused);
        assert!(close(a, b, 1.5), "après la pub : Alice {a}, Bob {b}");

        // Bob change de vidéo : Alice aussi.
        ps[1].page(id).act(&Act::Open(id, watch_url(Y, 0.0)));
        run(&mut ps, 7.0);
        assert_eq!(ps[0].page(id).video().as_deref(), Some(Y));
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 1.5), "Alice {a}, Bob {b}");

        // La page de Bob se fige 6 s (chargement) : recalée, sans faire reculer Alice.
        let before = ps[0].page(id).t;
        ps[1].page(id).stall = 6.0;
        run(&mut ps, 9.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(a > before + 8.5, "Alice a reculé : {before} puis {a}");
        assert!(close(a, b, 1.5), "retard pas rattrapé : Alice {a}, Bob {b}");

        // Bob s'en va dans les recherches : rien ne change chez Alice (v291 : la vidéo ne se
        // met en pause en partant que pour qui est seul devant l'écran).
        ps[1].page(id).url = "https://www.youtube.com/results?search_query=chat".into();
        run(&mut ps, 2.0);
        assert_eq!(ps[0].page(id).video().as_deref(), Some(Y));
        assert!(!ps[0].page(id).paused);
        assert!(!ps[1].party.tracks[&id].video.paused);

        // Alice retire son écran : il disparaît chez Bob.
        ps[0].local.clear();
        ps[0].party.screens_changed();
        run(&mut ps, 0.5);
        assert!(ps[1].party.screens(&[]).is_empty());
    }

    /// Alice et Bob devant l'écran d'Alice, une vidéo de `duree` secondes lancée par Alice et
    /// suivie par Bob.
    fn deux_devant(duree: f32) -> (Vec<Player>, u32) {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        for p in ps.iter_mut() {
            p.page(id).duree = duree;
        }
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 7.0);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        (ps, id)
    }

    /// (v355) La vidéo d'Alice finit sans rien à suivre dans la playlist : le site lance tout
    /// seul une autre vidéo, chez chacun la sienne (ses recommandations personnelles). Aucune
    /// n'est partagée ni ajoutée à la playlist (en v354, celle d'Alice venait pour tous) : la
    /// vidéo de l'écran reste finie, et chaque page est mise en pause sur la sienne. Pareil
    /// quand la page n'a pas eu le temps de dire « finie » (à 1 s de la fin).
    #[test]
    fn la_lecture_automatique_du_site_ne_va_jamais_dans_la_playlist() {
        let (mut ps, id) = deux_devant(12.0);
        assert_eq!(ps[0].party.tracks[&id].video.by, A);
        run(&mut ps, 8.0);
        let z = "zzzzzzzzzzz";
        for (k, v) in [(0, Y), (1, z)] {
            let page = ps[k].page(id);
            assert!(page.ended, "pas finie");
            page.url = watch_url(v, 0.0);
            (page.t, page.paused, page.ended) = (0.0, false, false);
        }
        run(&mut ps, 8.0);
        for (k, v) in [(0, Y), (1, z)] {
            let name = ps[k].name;
            assert_eq!(ps[k].page(id).video().as_deref(), Some(v), "{name}");
            assert!(ps[k].page(id).paused, "{name} : la lecture automatique joue encore");
            let t = &ps[k].party.tracks[&id];
            assert_eq!((t.video.id.as_str(), t.video.by.as_str()), (X, A), "{name}");
            assert!(t.video.queue.is_empty() && t.video.lus.is_empty(), "{name} : {:?}", t.video);
        }
        // Sans « finie » : la page de Bob passe d'elle-même à une autre vidéo à 1 s de la fin.
        let (mut ps, id) = deux_devant(12.0);
        run(&mut ps, 4.8);
        let page = ps[1].page(id);
        assert!(!page.ended && page.t > 10.0, "page à {}", page.t);
        page.url = watch_url(z, 0.0);
        (page.t, page.paused) = (0.0, false);
        run(&mut ps, 3.0);
        for p in ps.iter_mut() {
            let name = p.name;
            let t = &p.party.tracks[&id];
            assert_eq!(t.video.id, X, "{name}");
            assert!(t.video.lus.is_empty(), "{name} : {:?}", t.video);
        }
        assert!(ps[1].page(id).paused, "la lecture automatique de Bob joue encore");
        // La vidéo lancée par le site commence par une pub : vue quand même (avant, la pub
        // la faisait prendre pour un geste), mise en pause après la pub.
        let (mut ps, id) = deux_devant(12.0);
        run(&mut ps, 8.0);
        let page = ps[1].page(id);
        assert!(page.ended, "pas finie");
        page.url = watch_url(z, 0.0);
        (page.t, page.paused, page.ended, page.ad) = (0.0, false, false, 3.0);
        run(&mut ps, 2.0);
        assert!(!ps[1].page(id).paused, "la pub de la lecture automatique a été arrêtée");
        run(&mut ps, 4.0);
        let t = &ps[1].party.tracks[&id];
        assert_eq!(t.video.id, X);
        assert!(t.video.lus.is_empty(), "{:?}", t.video);
        assert!(ps[1].page(id).paused, "la lecture automatique de Bob joue encore");
        assert_eq!(ps[0].party.tracks[&id].video.id, X);
        // Une vidéo choisie par un joueur reste partagée comme avant (Bob en ouvre une).
        let w = "wwwwwwwwwww";
        let page = ps[1].page(id);
        page.act(&Act::Open(id, watch_url(w, 0.0)));
        run(&mut ps, 2.0);
        assert_eq!(ps[0].party.tracks[&id].video.id, w);
    }

    /// (v395) Le journal du 29/11, 14 h 51 : la vidéo de l'écran finie, la page sur la vidéo
    /// que le site a lancée toute seule (ignorée, en pause), un clic sur une vidéo du site la
    /// mettait au bout de la file et ramenait la page sur la vidéo finie. Maintenant, sans
    /// lecture en cours (finie, ou en pause), la cliquée se lance pour tous ; pendant une
    /// lecture, elle va à la suite, comme avant.
    #[test]
    fn un_clic_sur_le_site_lance_la_video_quand_rien_ne_joue() {
        let clic = |v: &str| format!(r#"{{"clic":"{v}"}}"#);
        let (z, w, v) = ("zzzzzzzzzzz", "wwwwwwwwwww", "vvvvvvvvvvv");
        let (mut ps, id) = deux_devant(12.0);
        run(&mut ps, 8.0);
        // La vidéo X est finie ; le site lance Y tout seul chez Alice : ignorée, en pause.
        let page = ps[0].page(id);
        assert!(page.ended, "pas finie");
        page.url = watch_url(Y, 0.0);
        (page.t, page.paused, page.ended) = (0.0, false, false);
        run(&mut ps, 3.0);
        assert!(ps[0].page(id).paused && ps[0].party.tracks[&id].auto_ignoree.as_deref() == Some(Y));
        // Alice clique Z sur le site : Z se lance pour tous, X passe dans les vues.
        assert_eq!(ps[0].party.order(id, &clic(z), A, false), None);
        run(&mut ps, 4.0);
        for p in ps.iter_mut() {
            let name = p.name;
            let t = &p.party.tracks[&id];
            assert_eq!((t.video.id.as_str(), t.video.lus.as_slice(), t.video.queue.len()), (z, &[X.to_string()][..], 0), "{name}");
            let page = p.page(id);
            assert_eq!(page.video().as_deref(), Some(z), "{name} : la page n'est pas sur la cliquée");
            assert!(!page.paused, "{name}");
        }
        // Bob met Z en pause ; Alice clique W : W se lance (Z dans les vues).
        ps[1].page(id).paused = true;
        run(&mut ps, 2.0);
        assert!(ps[0].party.tracks[&id].video.paused);
        assert_eq!(ps[0].party.order(id, &clic(w), A, false), None);
        run(&mut ps, 4.0);
        assert_eq!(ps[1].party.tracks[&id].video.id, w);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(w));
        // W joue : un clic sur V la met à la suite, sans rien arrêter.
        assert_eq!(ps[0].party.order(id, &clic(v), A, false), None);
        run(&mut ps, 2.0);
        let t = &ps[1].party.tracks[&id];
        assert_eq!((t.video.id.as_str(), t.video.queue.as_slice()), (w, &[v.to_string()][..]));
        assert_eq!(ps[0].page(id).video().as_deref(), Some(w));
    }

    /// (v354) Carol arrive sur une vidéo déjà commencée : sa pub d'arrivée ne fait attendre
    /// personne ; une fois qu'elle a lu 10 s avec les autres, ses pubs font attendre tout le
    /// monde, comme celles de chacun.
    #[test]
    fn un_nouveau_venu_redevient_un_joueur_comme_les_autres() {
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 10.0);
        ps.push(Player::new("Carol", Vec3::new(-3.0, 65.0, 8.0)));
        run(&mut ps, 1.5);
        assert!(ps[2].party.tracks[&id].arrivant);
        ps[2].page(id).ad = 5.0;
        run(&mut ps, 2.0);
        assert!(!ps[0].page(id).paused, "Alice attend la pub d'arrivée de Carol");
        run(&mut ps, 18.0);
        assert!(!ps[2].party.tracks[&id].arrivant, "toujours nouvelle venue");
        ps[2].page(id).ad = 3.0;
        run(&mut ps, 1.5);
        assert!(ps[0].page(id).paused, "Alice n'attend pas la pub de Carol");
        run(&mut ps, 6.0);
        assert!(!ps[0].page(id).paused);
    }

    /// (v390) « Au bout de x secondes de pub, la vidéo se lance quoi qu'il arrive pour ceux
    /// qui ont passé la pub » : la longue pub de Bob (45 s) fait attendre Alice `PUB_MAX_S`
    /// secondes, puis elle reprend sans lui ; à la fin de sa pub, Bob est amené au même moment
    /// qu'elle, et leurs temps partagés sont d'accord. Une pub plus courte se fait toujours
    /// attendre en entier, et la pub suivante de Bob fait de nouveau attendre.
    #[test]
    fn une_longue_pub_ne_fait_attendre_que_22_s() {
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 3.0);
        let avant = ps[0].page(id).t;
        ps[1].page(id).ad = 45.0;
        run(&mut ps, 3.0);
        assert!(ps[0].page(id).paused, "Alice n'attend pas la pub de Bob");
        run(&mut ps, PUB_MAX_S - 5.0);
        assert!(ps[0].page(id).paused, "Alice n'a pas attendu {PUB_MAX_S} s");
        let fige = ps[0].page(id).t;
        assert!(fige < avant + 1.5, "Alice a continué : {avant} puis {fige}");
        run(&mut ps, 4.0);
        assert!(!ps[0].page(id).paused, "Alice attend encore après {PUB_MAX_S} s");
        assert!(ps[1].page(id).ad > 0.0, "la pub de Bob devait durer encore");
        run(&mut ps, 25.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused);
        assert!(a > fige + 20.0, "Alice n'a pas continué sans Bob : {fige} puis {a}");
        assert!(close(a, b, 1.5), "Bob n'a pas rejoint Alice : Alice {a}, Bob {b}");
        let (ta, tb) = (ps[0].party.tracks[&id].now(), ps[1].party.tracks[&id].now());
        assert!(close(ta, tb, 1.0), "temps partagés : Alice {ta}, Bob {tb}");
        // La pub suivante de Bob (8 s) fait de nouveau attendre Alice, en entier.
        ps[1].page(id).ad = 8.0;
        run(&mut ps, 3.0);
        assert!(ps[0].page(id).paused, "la pub suivante de Bob ne fait plus attendre");
        run(&mut ps, 4.0);
        assert!(ps[0].page(id).paused, "Alice n'attend pas toute la pub courte de Bob");
        run(&mut ps, 6.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused);
        assert!(close(a, b, 1.5), "après la pub courte : Alice {a}, Bob {b}");

        // Un Bob d'avant la v390 redit sa pub tant qu'elle dure (et garde son temps arrêté) :
        // Alice ne l'attend pas plus de `PUB_MAX_S` secondes pour autant.
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 2.0);
        ps[1].page(id).ad = 40.0;
        let mut attendu = 0.0;
        for _ in 0..640 {
            ps[1].party.tracks.get_mut(&id).unwrap().ma_pub_s = 0.0;
            run(&mut ps, 0.05);
            if ps[0].page(id).paused {
                attendu += 0.05;
            }
        }
        assert!(!ps[0].page(id).paused, "Alice attend encore la pub de Bob");
        assert!(
            (PUB_MAX_S - 1.5..PUB_MAX_S + 2.0).contains(&attendu),
            "Alice a attendu {attendu} s"
        );
    }

    /// (v444) « Pendant une pub, “pub, temps maximum x secondes”, pour tout le monde » : chez
    /// Alice (qui attend) comme chez Bob (qui a la pub), l'écran est retenu, et le temps qui
    /// reste descend de `PUB_MAX_S` ; plus rien après `PUB_MAX_S` (la vidéo reprend sans elle),
    /// ni après la fin d'une pub courte. Seul devant l'écran, sa pub ne retient personne.
    #[test]
    fn une_pub_dit_a_tous_le_temps_qu_elle_peut_encore_retenir() {
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 3.0);
        assert!(ps[0].party.pubs_qui_retiennent().is_empty() && ps[1].party.pubs_qui_retiennent().is_empty());
        ps[1].page(id).ad = 45.0;
        run(&mut ps, 3.0);
        let reste = |p: &Party| p.pubs_qui_retiennent().into_iter().find(|x| x.0 == id).map(|x| x.1);
        let (a, b) = (reste(&ps[0].party), reste(&ps[1].party));
        let (a, b) = (a.expect("Alice ne le voit pas"), b.expect("Bob ne le voit pas"));
        assert!((PUB_MAX_S - 4.0..PUB_MAX_S - 1.0).contains(&a), "Alice : {a}");
        assert!((PUB_MAX_S - 4.0..PUB_MAX_S - 1.0).contains(&b), "Bob : {b}");
        run(&mut ps, 10.0);
        let a2 = reste(&ps[0].party).unwrap();
        assert!((a - a2 - 10.0).abs() < 1.5, "il descend : {a} puis {a2}");
        run(&mut ps, PUB_MAX_S);
        assert_eq!((reste(&ps[0].party), reste(&ps[1].party)), (None, None), "au-delà de {PUB_MAX_S} s");
        // Une pub courte : plus rien dès qu'elle finit.
        run(&mut ps, 30.0);
        ps[1].page(id).ad = 5.0;
        run(&mut ps, 2.0);
        assert!(reste(&ps[0].party).is_some() && reste(&ps[1].party).is_some());
        run(&mut ps, 8.0);
        assert_eq!((reste(&ps[0].party), reste(&ps[1].party)), (None, None), "pub courte finie");
        // Seul devant l'écran : sa pub ne retient personne, rien à dire.
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 2.0);
        ps[1].page(id).ad = 30.0;
        run(&mut ps, 1.0);
        assert!(ps[1].party.tracks[&id].pub_retient && reste(&ps[1].party).is_some());
        for t in ps[1].party.tracks.values_mut() {
            t.seul = true;
        }
        assert_eq!(reste(&ps[1].party), None, "seul : sa pub ne retient personne");
    }

    /// (v353) Le journal du 27/11, 06:35 : la vidéo partagée allait au-delà de la fin (471 s
    /// pour une vidéo de 469,8 s) ; chaque recalage menait la page au-delà de la fin, le
    /// lecteur relancé repartait de zéro, et le recalage suivant recommençait : en boucle.
    /// Maintenant, le temps partagé s'arrête à la fin, et une page finie n'est plus relancée.
    #[test]
    fn une_video_finie_ne_repart_pas_en_boucle() {
        let (mut ps, id) = deux_devant(20.0);
        // Bob relance la lecture juste avant la fin (comme Foxy à 468 s).
        ps[1].page(id).t = 18.0;
        run(&mut ps, 3.0);
        // Tout le monde arrive au bout, et y reste.
        run(&mut ps, 15.0);
        for p in ps.iter_mut() {
            let name = p.name;
            let page = p.page(id);
            assert!(page.ended && page.t >= 19.9, "{name} : page à {} (finie {})", page.t, page.ended);
        }
        let evals: Vec<usize> = ps.iter_mut().map(|p| p.page(id).evals).collect();
        run(&mut ps, 20.0);
        for (p, avant) in ps.iter_mut().zip(evals) {
            let name = p.name;
            let page = p.page(id);
            assert!(page.ended && page.t >= 19.9, "{name} relancée : page à {}", page.t);
            assert_eq!(page.evals, avant, "{name} : la page finie a encore été recalée");
        }
        // Le temps partagé ne passe pas la fin.
        assert!(ps[0].party.tracks[&id].now() <= 20.0);
        // La playlist la dit finie : un clic la relance du début, pour tous.
        assert!(ps[0].party.liste(id).unwrap().fini);
        let bascule = format!(r#"{{"bascule":0,"v":"{X}"}}"#);
        ps[0].party.order(id, &bascule, A, false);
        run(&mut ps, 4.0);
        for p in ps.iter_mut() {
            let name = p.name;
            let page = p.page(id);
            assert!(!page.ended && !page.paused && page.t > 1.0 && page.t < 6.0, "{name} : page à {}", page.t);
        }
    }

    /// (v353) Une page restée au bout mais qui dit 0 s en pause (sans « finie »), comme dans
    /// le journal : la vidéo partagée est au bout (sa durée est connue), rien n'y ramène plus.
    #[test]
    fn au_bout_une_page_remise_a_zero_n_est_pas_recalee() {
        let (mut ps, id) = deux_devant(15.0);
        run(&mut ps, 12.0);
        assert!(ps[0].party.tracks[&id].au_bout());
        let page = ps[1].page(id);
        page.t = 0.0;
        page.paused = true;
        page.ended = false;
        let avant = page.evals;
        run(&mut ps, 10.0);
        let page = ps[1].page(id);
        assert_eq!(page.evals, avant, "page recalée alors que la vidéo est au bout");
        assert!(page.paused && page.t == 0.0);
    }

    /// (v353) La fenêtre de Bob est derrière une autre : son jeu ne fait plus qu'une image
    /// toutes les 0,5 s. Le temps de regarder ensemble est le temps réel : personne n'est
    /// recalé (avant : le pas d'une image était borné à 0,1 s, la vidéo partagée prenait
    /// 0,4 s de retard à chaque image, et la page de Bob était ramenée en arrière de 3 s).
    #[test]
    fn une_fenetre_lente_ne_recale_personne() {
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 5.0);
        ps[1].pas = 0.5;
        let evals: Vec<usize> = ps.iter_mut().map(|p| p.page(id).evals).collect();
        run(&mut ps, 60.0);
        for (p, avant) in ps.iter_mut().zip(evals) {
            let name = p.name;
            assert_eq!(p.page(id).evals, avant, "{name} recalé");
        }
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 0.6), "Alice {a}, Bob {b}");
    }

    /// (v353) Le temps d'une vidéo qui part compte la moitié de l'aller et retour de celui qui
    /// l'envoie, et celui qui la reçoit compte la sienne.
    #[test]
    fn le_temps_partage_compte_le_chemin_du_message() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].party.set_ping(200);
        ps[1].party.set_ping(100);
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        // Seulement le temps qu'Alice donne la vidéo : Bob la reçoit tout de suite ici.
        run(&mut ps, 2.0);
        let a = ps[0].party.tracks[&id].now();
        let b = ps[1].party.tracks[&id].now();
        // 0,1 s (Alice jusqu'au relais) + 0,05 s (le relais jusqu'à Bob) : Bob compte
        // 0,15 s d'avance ici, où les messages arrivent sans délai.
        assert!(close(b - a, 0.15, 0.06), "Alice {a}, Bob {b}");
    }

    /// (v353) Bob n'a pas le droit de se servir de l'écran d'Alice (ni ami ni OP) : ce que
    /// fait sa page n'est jamais un geste ; elle est ramenée à la vidéo partagée.
    #[test]
    fn sans_droit_la_page_ne_donne_aucun_geste() {
        let (mut ps, id) = deux_devant(0.0);
        ps[1].peut = false;
        let seq = ps[0].party.tracks[&id].video.seq;
        ps[1].page(id).paused = true;
        ps[1].page(id).t += 30.0;
        run(&mut ps, 6.0);
        assert_eq!(ps[0].party.tracks[&id].video.seq, seq, "le geste de Bob est parti");
        assert!(!ps[0].page(id).paused);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[1].page(id).paused && close(a, b, 1.5), "Bob pas ramené : Alice {a}, Bob {b}");
        // Sa page passe toute seule à une autre vidéo : elle rouvre celle de l'écran.
        ps[1].page(id).act(&Act::Open(id, watch_url(Y, 0.0)));
        run(&mut ps, 8.0);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        assert_eq!(ps[0].page(id).video().as_deref(), Some(X));
    }

    /// (v509) La graine commune des machines de soirée : la cadence de l'écran d'Alice, dite par
    /// elle, est chez Bob la même (avancée au tempo depuis son départ), puis plus suivie quand
    /// elle se tait ; de deux meneurs, le plus petit pseudo reste, le plus grand ne reprend que
    /// quand l'autre s'est tu ; ce qui n'est pas une cadence est ignoré ; un test de machine
    /// part chez les joueurs proches avec l'heure de celui qui l'a lancé (et pas d'un joueur
    /// loin de la machine).
    #[test]
    fn la_cadence_d_un_ecran_est_la_meme_chez_tous() {
        use crate::machines::{Cadence, Palette};
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        // (Des origines différentes : l'écran part à sa place absolue.)
        ps[1].origin = [16, 0, -32];
        ps[1].pos = moved(ps[1].pos, [0; 3], ps[1].origin);
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        let chez_bob = ps[1].party.screens(&[]);
        assert_eq!(chez_bob.len(), 1);
        let id_bob = chez_bob[0].0.id();
        let c = Cadence {
            beats: 40,
            since: 0.1,
            bpm: 124.0,
            phase: 1.0,
            levels: [0.5, 0.4, 0.3],
            palette: Some(Palette {
                colors: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0], [0.0; 3]],
                count: 2,
            }),
            dark: false,
            scene: Some(0.7),
        };
        // Bob, vu d'Alice.
        let bob = vec![(B.to_string(), moved(ps[1].pos, ps[1].origin, ps[0].origin))];
        let local = ps[0].local.clone();
        ps[0].party.send_cadence(id, &c, &local, &bob);
        let deliver = |ps: &mut Vec<Player>, from: &str, at: Vec3| {
            for (to, data) in ps[0].party.take_out() {
                assert!(to.iter().any(|n| n == B));
                let local = ps[1].local.clone();
                assert!(ps[1].party.receive(from, &data, Some(at), &local));
            }
        };
        let alice_chez_bob = moved(ps[0].pos, ps[0].origin, ps[1].origin);
        deliver(&mut ps, A, alice_chez_bob);
        let (who, got) = ps[1].party.cadence(id_bob).expect("reçue");
        assert_eq!(who, "alice");
        assert_eq!((got.beats, got.bpm, got.dark), (40, 124.0, false));
        assert!(close(got.phase, 1.0, 1e-4) && close(got.since, 0.1, 1e-4));
        assert!(close(got.levels[0], 0.5, 0.003) && close(got.scene.unwrap_or(0.0), 0.7, 1e-6));
        let pal = got.palette.expect("ses couleurs");
        assert_eq!(pal.count, 2);
        assert!(close(pal.colors[0][0], 1.0, 1e-6) && close(pal.colors[1][2], 1.0, 1e-6));
        // Une demi-seconde plus tard (sans nouvelle) : avancée au tempo.
        run(&mut ps, 0.5);
        let (_, later) = ps[1].party.cadence(id_bob).expect("encore suivie");
        assert_eq!(later.beats, c.now(0.5).beats);
        assert!(close(later.phase, c.now(0.5).phase, 1e-3));
        // Plus rien depuis 1,5 s : plus suivie.
        run(&mut ps, 1.2);
        assert!(ps[1].party.cadence(id_bob).is_none());

        // Deux meneurs : « Ana » (le plus petit) reste. (Le numéro absolu de l'écran : celui
        // d'Alice, dont la partie compte depuis 0.)
        let msg = |c: &Cadence, colors: Vec<[u8; 3]>, bpm: f32, phase: f32| {
            let m = Msg::Cadence {
                screen: id,
                beats: c.beats,
                since: c.since,
                bpm,
                phase,
                levels: [100, 90, 80],
                colors,
                dark: false,
                scene: -1.0,
            };
            let mut data = MAGIC.to_vec();
            data.extend(minelib_net::game::encode(&m));
            data
        };
        let local_b = ps[1].local.clone();
        let p = ps[1].party.receive(
            "Zoe",
            &msg(&c, vec![], 124.0, 1.0),
            Some(alice_chez_bob),
            &local_b,
        );
        assert!(p);
        assert_eq!(
            ps[1].party.cadence(id_bob).map(|c| c.0.to_string()),
            Some("zoe".into())
        );
        ps[1].party.receive(
            "Ana",
            &msg(&c, vec![], 124.0, 2.0),
            Some(alice_chez_bob),
            &local_b,
        );
        ps[1].party.receive(
            "Zoe",
            &msg(&c, vec![], 124.0, 3.0),
            Some(alice_chez_bob),
            &local_b,
        );
        let (w, k) = ps[1].party.cadence(id_bob).expect("Ana");
        assert_eq!((w, k.palette), ("ana", None));
        assert!(close(k.phase, 2.0, 1e-4) && k.scene.is_none());
        run(&mut ps, 1.6);
        ps[1].party.receive(
            "Zoe",
            &msg(&c, vec![], 124.0, 3.0),
            Some(alice_chez_bob),
            &local_b,
        );
        assert_eq!(
            ps[1].party.cadence(id_bob).map(|c| c.0.to_string()),
            Some("zoe".into())
        );
        // Pas une cadence : ignorée.
        run(&mut ps, 1.6);
        for bad in [
            msg(&c, vec![], 300.0, 1.0),
            msg(&c, vec![], 124.0, f32::NAN),
            msg(&c, vec![[1, 2, 3]; 4], 124.0, 1.0),
            msg(&Cadence { since: 9.0, ..c }, vec![], 124.0, 1.0),
        ] {
            assert!(ps[1]
                .party
                .receive("Ana", &bad, Some(alice_chez_bob), &local_b));
            assert!(ps[1].party.cadence(id_bob).is_none());
        }

        // Le test d'une machine, chez Bob, avec l'heure d'Alice.
        ps[0].party.send_test([2, 64, 3], true, 1000.0, &bob);
        deliver(&mut ps, A, alice_chez_bob);
        let e = ps[1].party.take_essais();
        assert_eq!(e.len(), 1);
        let block_bob = moved_block([2, 64, 3], ps[0].origin, ps[1].origin);
        assert_eq!((e[0].0.as_str(), e[0].1, e[0].2), (A, block_bob, true));
        assert!((e[0].3 - 1000.0).abs() < 1e-6);
        // D'un joueur loin de la machine : rien.
        ps[0].party.send_test([2, 64, 3], true, 1000.0, &bob);
        deliver(&mut ps, A, alice_chez_bob + Vec3::new(200.0, 0.0, 0.0));
        assert!(ps[1].party.take_essais().is_empty());
    }

    /// Le bloc `b` d'une partie comptée depuis `from`, compté depuis `to`.
    fn moved_block(b: [i32; 3], from: [i32; 3], to: [i32; 3]) -> [i32; 3] {
        local_block(abs_block(b, from), to)
    }

    /// (v353) Bob (ami d'Alice, ou OP) retire l'écran d'Alice : elle reçoit la demande (c'est
    /// son jeu qui vérifie qui c'est), et l'écran est caché chez Bob le temps qu'elle réponde.
    #[test]
    fn un_ami_demande_le_retrait_d_un_ecran() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        // (Des origines différentes : le numéro qui part est le numéro absolu.)
        ps[1].origin = [16, 0, -32];
        ps[1].pos = moved(ps[1].pos, [0; 3], ps[1].origin);
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        let chez_bob = ps[1].party.screens(&[]);
        assert_eq!(chez_bob.len(), 1);
        let (vu, owner) = chez_bob[0].clone();
        ps[1].party.casse(&owner, vu.id());
        assert!(ps[1].party.screens(&[]).is_empty(), "pas caché chez Bob");
        run(&mut ps, 0.1);
        assert_eq!(ps[0].party.take_casses(), vec![(B.to_string(), id)]);
        // Alice ne l'a pas retiré (refusé) : il revient chez Bob.
        run(&mut ps, 4.0);
        assert_eq!(ps[1].party.screens(&[]).len(), 1);
        // Une demande pour un écran qui n'est pas à elle : rien.
        let autre = Msg::Casse { screen: screen_at(40).id() };
        let mut data = MAGIC.to_vec();
        data.extend(minelib_net::game::encode(&autre));
        let local = ps[0].local.clone();
        assert!(ps[0].party.receive(B, &data, None, &local));
        assert!(ps[0].party.take_casses().is_empty());
    }

    /// (v353) Le jeu d'Alice se fige (il charge) : ses écrans restent chez Bob tant qu'elle
    /// est là (sa page ne se ferme pas, et ne se rouvre donc pas sur une pub) ; partie, ils
    /// s'en vont comme avant.
    #[test]
    fn l_ecran_d_un_joueur_present_reste_sans_annonce() {
        let (mut ps, id) = deux_devant(0.0);
        ps[0].gele = true;
        run(&mut ps, 20.0);
        assert_eq!(ps[1].party.screens(&[]).len(), 1, "l'écran d'Alice a disparu");
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        // Au-delà d'une minute sans nouvelle, même là : oublié.
        run(&mut ps, 45.0);
        assert!(ps[1].party.screens(&[]).is_empty());
        // Partie (plus vue) : oublié en 6 s, comme avant.
        let (mut ps, _) = deux_devant(0.0);
        ps[0].gele = true;
        ps[0].pos = Vec3::new(5000.0, 65.0, 6.0);
        run(&mut ps, 7.0);
        assert!(ps[1].party.screens(&[]).is_empty());
    }

    /// (v353) Une page qui n'arrive pas à suivre (elle repart sans cesse en arrière) : après
    /// trois recalages en 20 s, elle est laissée 30 s, puis de nouveau recalée.
    #[test]
    fn une_page_qui_ne_suit_pas_est_laissee_un_moment() {
        let (mut ps, id) = deux_devant(0.0);
        run(&mut ps, 4.0);
        let mut recalages = 0;
        let mut avant = ps[1].page(id).evals;
        for _ in 0..12 {
            // La page de Bob repart 6 s en arrière, toutes les 2 s.
            ps[1].page(id).t = (ps[1].page(id).t - 6.0).max(0.0);
            ps[1].page(id).stall = 0.0;
            // (Pas un geste : sa page ne donne rien.)
            ps[1].peut = false;
            run(&mut ps, 2.0);
            let e = ps[1].page(id).evals;
            recalages += e - avant;
            avant = e;
        }
        assert!(recalages <= RECALE_MAX as usize + 1, "{recalages} recalages en 24 s");
        assert!(ps[1].party.tracks[&id].abandon > 0.0);
        run(&mut ps, 30.0);
        assert!(ps[1].party.tracks[&id].abandon <= 0.0);
    }

    /// (v353) Un direct : sa « durée » (le temps écoulé depuis son début) grandit ; ce n'est
    /// pas une fin (ni « Terminée » dans la playlist, ni recalages arrêtés).
    #[test]
    fn un_direct_n_est_jamais_fini() {
        let mut p = Party::new();
        let s = screen_at(0);
        let id = s.id();
        let etat = |t: f32, d: f32| {
            format!(r#"{{"u":"{}","t":{t},"p":false,"a":false,"i":"{X}","d":{d}}}"#, watch_url(X, 0.0))
        };
        p.observe(id, &etat(100.0, 100.4), A, true);
        p.observe(id, &etat(100.0, 100.4), A, true);
        assert!(p.tracks[&id].au_bout(), "une vidéo ordinaire au bout");
        for k in 1..8 {
            p.update(0.5, &[s], &[]);
            p.observe(id, &etat(100.0 + k as f32 * 0.5, 100.4 + k as f32 * 0.5), A, true);
        }
        assert_eq!(p.tracks[&id].duree(), 0.0);
        assert!(!p.tracks[&id].au_bout() && !p.liste(id).unwrap().fini);
    }

    /// (v353) L'âge d'un état de page se compte à la milliseconde par l'heure qu'elle y met.
    #[test]
    fn l_age_d_un_etat_vient_de_l_heure_de_la_page() {
        let mut p = Party::new();
        let s = screen_at(0);
        let id = s.id();
        p.set_horloge(1_000_000.0);
        let j = format!(r#"{{"u":"{}","t":10,"p":false,"a":false,"i":"{X}","n":999750}}"#, watch_url(X, 0.0));
        p.observe(id, &j, A, true);
        assert!(close(p.pages[&id].age, 0.25, 1e-3), "{}", p.pages[&id].age);
        // La vidéo partagée part du temps où la page en est maintenant.
        assert!(close(p.tracks[&id].now(), 10.25, 1e-3), "{}", p.tracks[&id].now());
        // Une heure folle (dans le futur, ou il y a longtemps) : bornée.
        let j = format!(r#"{{"u":"{}","t":10,"p":false,"a":false,"i":"{X}","n":2000000}}"#, watch_url(X, 0.0));
        p.observe(id, &j, A, true);
        assert_eq!(p.pages[&id].age, 0.0);
    }

    #[test]
    fn un_arrivant_rejoint_la_video_en_cours() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(500.0, 65.0, 6.0)),
        ];
        ps[0].local.push(s);
        run(&mut ps, 0.5);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 30.0);
        // Loin : Bob n'en sait rien.
        assert!(ps[1].party.screens(&[]).is_empty());
        ps[1].pos = Vec3::new(2.0, 65.0, 10.0);
        run(&mut ps, 8.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        assert!(a > 30.0 && close(a, b, 1.0), "Alice {a}, Bob {b}");
        // Bob repart : l'écran disparaît chez lui (plus annoncé).
        ps[1].pos = Vec3::new(500.0, 65.0, 6.0);
        run(&mut ps, 8.0);
        assert!(ps[1].party.screens(&[]).is_empty());
    }

    #[test]
    fn une_pause_juste_apres_l_ouverture_compte() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 3.5);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        ps[1].page(id).paused = true;
        run(&mut ps, 2.0);
        assert!(ps[0].page(id).paused && ps[1].page(id).paused);
    }

    #[test]
    fn deux_gestes_en_meme_temps_finissent_pareil() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 6.0);
        // Chacun ouvre une autre vidéo au même moment.
        ps[0].page(id).act(&Act::Open(id, watch_url(Y, 0.0)));
        ps[1].page(id).act(&Act::Open(id, watch_url("aaaaaaaaaaa", 0.0)));
        run(&mut ps, 12.0);
        let (va, vb) = (ps[0].page(id).video(), ps[1].page(id).video());
        assert_eq!(va, vb);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 1.5), "Alice {a}, Bob {b}");
    }

    #[test]
    fn messages_refuses() {
        let mut p = Party::new();
        let s = screen_at(0);
        let msg = |m: &Msg| {
            let mut d = MAGIC.to_vec();
            d.extend(minelib_net::game::encode(m));
            d
        };
        let shared = |s: &Placed, video: Option<Video>| Shared {
            block: s.block,
            normal: s.normal,
            facing: s.facing,
            size: s.size,
            video,
        };
        // Pas pour nous (voix) : rendu à la voix.
        assert!(!p.receive(A, &[0, 1, 2], Some(Vec3::ZERO), &[]));
        // Écran loin de celui qui l'annonce, ou sans savoir où il est : refusé.
        let near_s = msg(&Msg::Screens(vec![shared(&s, None)]));
        assert!(p.receive(A, &near_s, Some(Vec3::new(500.0, 65.0, 0.0)), &[]));
        assert!(p.receive(A, &near_s, None, &[]));
        assert!(p.screens(&[]).is_empty());
        // Écran tordu : refusé.
        let bent = Placed {
            block: [0, 64, 0],
            normal: [1, 1, 0],
            facing: [1, 0, 0],
            size: 1,
        };
        let m = msg(&Msg::Screens(vec![shared(&bent, None)]));
        p.receive(A, &m, Some(Vec3::new(0.0, 65.0, 5.0)), &[]);
        assert!(p.screens(&[]).is_empty());
        // À la place d'un des miens : refusé.
        p.receive(A, &near_s, Some(Vec3::new(0.0, 65.0, 5.0)), &[s]);
        assert!(p.screens(&[s]).is_empty());
        // Vidéo qui n'est pas un numéro YouTube (une adresse) : l'écran oui, la vidéo non.
        let bad = Video {
            id: "https://evil.example/".into(),
            t: 0.0,
            paused: false,
            seq: 1,
            by: A.into(),
            short: false,
            queue: Vec::new(),
            lus: Vec::new(),
        };
        let m = msg(&Msg::Screens(vec![shared(&s, Some(bad))]));
        p.receive(A, &m, Some(Vec3::new(0.0, 65.0, 5.0)), &[]);
        assert_eq!(p.screens(&[]).len(), 1);
        let acts = p.update(0.05, &[], &[]);
        assert!(acts.is_empty(), "{acts:?}");
        // Rang énorme : refusé une fois qu'on en a un.
        let good = |seq| Video {
            id: X.into(),
            t: 1.0,
            paused: false,
            seq,
            by: A.into(),
            short: false,
            queue: Vec::new(),
            lus: Vec::new(),
        };
        let m = msg(&Msg::Video {
            screen: s.id(),
            video: good(1),
        });
        p.receive(A, &m, None, &[]);
        let acts = p.update(0.05, &[], &[]);
        assert!(matches!(&acts[..], [Act::Open(_, u)] if u.contains(X)), "{acts:?}");
        let m = msg(&Msg::Video {
            screen: s.id(),
            video: Video {
                id: Y.into(),
                ..good(SEQ_MAX - 2)
            },
        });
        p.receive(B, &m, None, &[]);
        assert!(p.update(0.05, &[], &[]).is_empty());
        // Écran inconnu : rien.
        let m = msg(&Msg::Video {
            screen: 12345,
            video: good(5),
        });
        p.receive(B, &m, None, &[]);
        assert!(!p.tracks.contains_key(&12345));
    }

    #[test]
    fn la_taille_de_l_ecran_arrive_chez_les_autres() {
        let giant = Placed::new([0, 64, 0], [0, 0, 1], Vec3::new(0.0, 65.0, 6.0), 3);
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(giant);
        run(&mut ps, 1.0);
        assert_eq!(ps[1].party.screens(&[]), vec![(giant, A.to_string())]);
        // Taille inconnue : refusée.
        let mut p = Party::new();
        let mut d = MAGIC.to_vec();
        let odd = Shared {
            block: [0, 64, 0],
            normal: [0, 0, 1],
            facing: [0, 0, 1],
            size: 9,
            video: None,
        };
        d.extend(minelib_net::game::encode(&Msg::Screens(vec![odd])));
        p.receive(A, &d, Some(Vec3::new(0.0, 65.0, 5.0)), &[]);
        assert!(p.screens(&[]).is_empty());
        // Ancien format (sans taille) : pas pour nous, rendu à la voix.
        assert!(!p.receive(A, &[0xFF, b'M', b'T', b'V', 0], Some(Vec3::ZERO), &[]));
    }

    /// (v213) Seul devant son écran, une page qui a bloqué un instant n'est jamais avancée
    /// d'un saut : la vidéo partagée la suit. Un ami qui arrive ensuite reçoit le temps où
    /// en est vraiment la page.
    #[test]
    fn seul_devant_l_ecran_la_video_n_est_jamais_sautee() {
        let mut party = Party::new();
        let s = screen_at(0);
        let id = s.id();
        let state = |t: f32, ad: bool| {
            format!(r#"{{"u":"{}","t":{t},"p":false,"a":{ad},"i":"{X}"}}"#, watch_url(X, 0.0))
        };
        party.observe(id, &state(10.0, false), A, true);
        party.observe(id, &state(10.5, false), A, true);
        let mut acts = Vec::new();
        // La page bloque 6 s (temps figé, « pub ») puis repart d'où elle était.
        for k in 0..60 {
            party.observe(id, &state(11.0, k > 2), A, true);
            acts.extend(party.update(0.1, &[s], &[]));
        }
        for k in 0..20 {
            party.observe(id, &state(11.0 + k as f32 * 0.1, false), A, true);
            acts.extend(party.update(0.1, &[s], &[]));
        }
        assert!(acts.is_empty(), "{acts:?}");
        // Un ami arrive : il reçoit le temps de la page (13 s), pas 19 s.
        let t = party.tracks.get(&id).unwrap();
        assert!((t.now() - 12.9).abs() < 0.3, "{}", t.now());
    }

    #[test]
    fn seul_le_numero_de_la_video_part() {
        // Une page sur un autre site ou une recherche ne part pas chez les autres.
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        run(&mut ps, 1.0);
        ps[0].page(id).url = "https://evil.example/watch?v=dQw4w9WgXcQ".into();
        ps[0].page(id).t = 5.0;
        ps[0].page(id).paused = false;
        run(&mut ps, 3.0);
        assert_eq!(ps[1].page(id).url, "https://www.youtube.com/");
        assert!(ps[1].party.tracks.is_empty());
    }

    /// (v458) Les deux joueurs ont l'écran (les écrans du monde, chez chacun) : Foxy regarde
    /// une vidéo, Fox arrive. Il est amené à la vidéo en cours, où elle en est, sans geste de
    /// Foxy ; avant, il restait sur l'accueil jusqu'à son prochain geste (Viendax, 6 décembre).
    #[test]
    fn qui_arrive_sur_un_ecran_du_monde_rejoint_la_video_en_cours() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(500.0, 65.0, 6.0)),
        ];
        ps[0].local.push(s);
        ps[1].local.push(s);
        run(&mut ps, 0.5);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 30.0);
        // Loin : Bob n'en sait rien, sa page est restée sur l'accueil.
        assert_eq!(ps[1].page(id).video(), None);
        assert!(ps[1].party.tracks.is_empty());
        ps[1].pos = Vec3::new(2.0, 65.0, 10.0);
        // Annoncé dès qu'il arrive (pas au bout de 2 s) ; la page met 0,8 s à charger.
        run(&mut ps, 0.3);
        assert_eq!(
            ps[1].party.tracks.get(&id).map(|t| t.video.id.clone()).as_deref(),
            Some(X),
            "la vidéo en cours arrive avec la première annonce"
        );
        run(&mut ps, 4.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        assert!(a > 30.0 && close(a, b, 1.0), "Foxy {a}, Fox {b}");
        // L'écran n'est jamais doublé : il reste le sien, chez chacun.
        assert!(ps[1].party.screens(&ps[1].local).is_empty());
        assert!(ps[0].party.screens(&ps[0].local).is_empty());
        // Et un geste de Fox va chez Foxy, comme avant.
        ps[1].page(id).paused = true;
        run(&mut ps, 2.0);
        assert!(ps[0].page(id).paused, "la pause de Fox arrive chez Foxy");
    }

    /// (v458) La vidéo d'un de nos écrans lue dans l'annonce d'un autre qui a le même écran :
    /// gardée comme un `Msg::Video`, même sans savoir où il est ; plus ancienne que la nôtre,
    /// on lui répond avec la nôtre ; et l'écran ne devient pas le sien.
    #[test]
    fn la_video_d_un_ecran_qu_on_a_aussi_compte_dans_l_annonce() {
        let s = screen_at(0);
        let id = s.id();
        let msg = |m: &Msg| {
            let mut d = MAGIC.to_vec();
            d.extend(minelib_net::game::encode(m));
            d
        };
        let annonce = |v: Option<Video>| {
            msg(&Msg::Screens(vec![Shared {
                block: s.block,
                normal: s.normal,
                facing: s.facing,
                size: s.size,
                video: v,
            }]))
        };
        let video = |seq, t| Video {
            id: X.into(),
            t,
            paused: false,
            seq,
            by: A.into(),
            short: false,
            queue: Vec::new(),
            lus: Vec::new(),
        };
        let mut p = Party::new();
        assert!(p.receive(A, &annonce(Some(video(5, 120.0))), None, &[s]));
        assert!(p.screens(&[s]).is_empty(), "jamais doublé");
        let acts = p.update(0.05, &[s], &[]);
        assert!(
            acts.iter().any(|a| matches!(a, Act::Open(i, u) if *i == id && video_of(u).as_deref() == Some(X))),
            "{acts:?}"
        );
        assert!(close(p.tracks[&id].now(), 120.0, 0.2));
        // Une annonce sans vidéo, ou plus ancienne : rien ne change ; à l'ancienne, on répond.
        p.receive(B, &annonce(None), None, &[s]);
        p.receive(B, &annonce(Some(video(3, 10.0))), None, &[s]);
        assert_eq!(p.tracks[&id].video.seq, 5);
        p.update(0.05, &[s], &[]);
        let out = p.take_out();
        assert!(out.iter().any(|(to, _)| to.iter().any(|n| n == B)), "réponse à B : {out:?}");
    }

    /// (v458) Un joueur qui arrive près de nos écrans les reçoit à la mise à jour suivante,
    /// sans attendre la prochaine annonce (2 s) ; une fois annoncé, il attend la suivante.
    #[test]
    fn un_joueur_qui_arrive_recoit_nos_ecrans_tout_de_suite() {
        let s = screen_at(0);
        let mut p = Party::new();
        let pres = vec![(B.to_string(), Vec3::new(2.0, 65.0, 8.0))];
        // Seul un moment : l'annonce part sur son rythme (personne à qui la dire).
        for _ in 0..60 {
            p.update(0.05, &[s], &[]);
        }
        assert!(p.take_out().is_empty());
        p.update(0.05, &[s], &pres);
        let out = p.take_out();
        assert!(out.iter().any(|(to, _)| to == &vec![B.to_string()]), "{out:?}");
        // Déjà annoncé : la suivante attend son tour.
        p.update(0.05, &[s], &pres);
        assert!(p.take_out().is_empty());
    }

    /// (v461) « La télé n'est pas enregistrée correctement dans le monde » (Viendax,
    /// 6 décembre) : un écran que garde le monde, posé par un joueur qui n'est pas là, est
    /// montré à son nom et se partage comme les autres (une vidéo lancée par l'un va chez
    /// l'autre) ; quand celui qui l'a posé arrive et l'annonce, il n'est jamais doublé.
    #[test]
    fn un_ecran_garde_par_le_monde_se_partage_sans_celui_qui_l_a_pose() {
        const C: &str = "Carole";
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::new(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::new(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        for p in ps.iter_mut() {
            p.party.set_monde(&[(s, C.to_string())]);
        }
        run(&mut ps, 0.5);
        assert_eq!(ps[0].party.screens(&[]), vec![(s, C.to_string())], "montré, au nom de Carole");
        assert!(!ps[0].party.annonce(id), "personne ne l'annonce");
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 4.0);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X), "la vidéo d'Alice va chez Bob");
        assert!(close(ps[0].page(id).t, ps[1].page(id).t, 1.0));
        // Carole arrive : son écran est annoncé par elle, une seule fois, à son nom.
        let mut c = Player::new(C, Vec3::new(1.0, 65.0, 7.0));
        c.local.push(s);
        ps.push(c);
        run(&mut ps, 3.0);
        assert_eq!(ps[1].party.screens(&[]), vec![(s, C.to_string())]);
        assert!(ps[1].party.annonce(id));
        assert_eq!(ps[2].page(id).video().as_deref(), Some(X), "et elle arrive sur la vidéo");
        // Hors ligne : oublié.
        ps[1].party.clear();
        assert!(ps[1].party.screens(&[]).is_empty());
    }

    /// (v489) Deux joueurs devant l'écran d'Alice, dont les pages suivent par leur agent
    /// (l'heure du PC est dite au jeu et aux pages), sur la vidéo `X` lancée par Alice.
    fn deux_qui_suivent(duree: f32) -> (Vec<Player>, u32) {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::suit(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::suit(B, Vec3::new(3.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        for p in ps.iter_mut() {
            p.page(id).duree = duree;
        }
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 7.0);
        assert_eq!(ps[1].page(id).video().as_deref(), Some(X));
        (ps, id)
    }

    /// (v489) « Quand j'appuie sur play, mon double compte reçoit la vidéo avec un décalage par
    /// rapport au réel » (Viendax, 12 décembre) : avant, la page de celui qui n'appuie pas
    /// repartait de là où elle était en pause, le temps que le geste lui arrive en retard, et
    /// n'était recalée qu'au-delà d'une seconde d'écart. Maintenant elle part calée (un saut au
    /// départ, là où en est la vidéo partagée), puis plus aucun saut : et peu de scripts.
    #[test]
    fn la_lecture_part_calee_chez_celui_qui_n_a_pas_appuye() {
        let (mut ps, id) = deux_qui_suivent(0.0);
        run(&mut ps, 5.0);
        assert!(close(ps[1].page(id).t, ps[0].page(id).t, 0.06), "ensemble dès l'ouverture");
        ps[0].page(id).paused = true;
        run(&mut ps, 3.0);
        assert!(ps[1].page(id).paused, "Bob en pause avec Alice");
        assert!(close(ps[1].page(id).t, ps[0].page(id).t, 0.06), "en pause au même temps");
        let sauts = ps[1].page(id).sauts;
        ps[0].page(id).paused = false;
        run(&mut ps, 1.5);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[1].page(id).paused && close(a, b, 0.06), "partie calée : Alice {a}, Bob {b}");
        assert_eq!(ps[1].page(id).sauts, sauts + 1, "un saut, au départ");
        assert_eq!(ps[0].page(id).sauts, 0, "celle qui appuie n'est jamais déplacée");
        let (sauts, consignes) = (ps[1].page(id).sauts, ps[1].page(id).consignes);
        run(&mut ps, 30.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 0.06), "toujours ensemble : Alice {a}, Bob {b}");
        assert_eq!(ps[1].page(id).sauts, sauts, "plus aucun saut en lecture");
        assert!(ps[1].page(id).consignes - consignes <= 12, "la consigne n'est redite que de loin en loin");
        assert_eq!(ps[1].page(id).evals, 0, "le script d'avant ne sert plus à une page qui a son agent");
    }

    /// (v489) « Sans jamais déplacer les gens dans la vidéo en cours de lecture » : une page
    /// qui a bloqué 3 s (chargement) rattrape les autres à la vitesse, sans saut (avant, elle
    /// était recalée d'un saut au-delà de 3 s d'écart). Très loin seulement (plus de `LOIN_S`),
    /// elle y est ramenée d'un saut.
    #[test]
    fn une_page_qui_lit_n_est_jamais_deplacee_d_un_saut() {
        let (mut ps, id) = deux_qui_suivent(0.0);
        run(&mut ps, 5.0);
        let sauts = ps[1].page(id).sauts;
        ps[1].page(id).stall = 3.0;
        run(&mut ps, 3.5);
        assert!(ps[0].page(id).t - ps[1].page(id).t > 2.0, "en retard après le blocage");
        run(&mut ps, 30.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 0.06), "revenue à la vitesse : Alice {a}, Bob {b}");
        assert_eq!(ps[1].page(id).sauts, sauts, "aucun saut");
        let v = ps[1].page(id).vitesse;
        assert!((0.1..=0.2501).contains(&v), "un peu plus vite, un quart au plus : {v}");
        assert_eq!(ps[0].page(id).sauts, 0, "Alice n'a pas bougé");
        assert!(ps[0].page(id).vitesse < 0.02, "ni ralenti pour l'attendre");
        // Vingt secondes de blocage : trop loin pour la vitesse.
        ps[1].page(id).stall = 20.0;
        run(&mut ps, 23.0);
        assert_eq!(ps[1].page(id).sauts, sauts + 1, "très loin : un saut");
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(close(a, b, 0.06), "Alice {a}, Bob {b}");
    }

    /// (v489) « La vidéo était en pause quand j'ai rejoint avec Fox, elle s'est lancée » : la
    /// page de celui qui arrive s'ouvre, le site lance la vidéo, et (avant) elle jouait 5 s et
    /// plus avant d'être mise en pause. Maintenant elle a sa consigne avant de démarrer : elle
    /// ne joue jamais, elle est en pause au temps de la vidéo partagée, celle d'Alice ne bouge
    /// pas, et quand Alice relance, les deux partent ensemble.
    #[test]
    fn qui_arrive_sur_une_video_en_pause_la_trouve_en_pause() {
        let s = screen_at(0);
        let id = s.id();
        let mut ps = vec![
            Player::suit(A, Vec3::new(0.0, 65.0, 6.0)),
            Player::suit(B, Vec3::new(500.0, 65.0, 8.0)),
        ];
        ps[0].local.push(s);
        ps[0].party.screens_changed();
        run(&mut ps, 1.0);
        ps[0].page(id).act(&Act::Open(id, watch_url(X, 0.0)));
        run(&mut ps, 20.0);
        ps[0].page(id).paused = true;
        run(&mut ps, 3.0);
        let t = ps[0].page(id).t;
        assert!(t > 15.0 && ps[0].party.tracks[&id].video.paused);
        ps[1].pos = Vec3::new(3.0, 65.0, 8.0);
        let mut vue = false;
        for _ in 0..200 {
            run(&mut ps, 0.05);
            if let Some(p) = ps[1].pages.get(&id).filter(|p| p.video().as_deref() == Some(X)) {
                vue = true;
                assert!(p.paused, "la page de Bob ne joue jamais (à {} s)", p.t);
            }
        }
        assert!(vue, "la page de Bob est sur la vidéo");
        assert!(close(ps[1].page(id).t, t, 0.06), "en pause au temps de la vidéo partagée");
        assert!(ps[0].page(id).paused && close(ps[0].page(id).t, t, 0.01), "Alice n'a pas bougé");
        assert!(ps[0].party.tracks[&id].video.paused && ps[1].party.tracks[&id].video.paused);
        ps[0].page(id).paused = false;
        run(&mut ps, 2.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[1].page(id).paused && close(a, b, 0.06), "repartis ensemble : Alice {a}, Bob {b}");
        // Et qui arrive pendant la lecture part calé lui aussi.
        ps[1].pos = Vec3::new(500.0, 65.0, 8.0);
        run(&mut ps, 70.0);
        assert!(!ps[1].pages.contains_key(&id), "Bob est parti");
        ps[1].pos = Vec3::new(3.0, 65.0, 8.0);
        run(&mut ps, 4.0);
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[1].page(id).paused && close(a, b, 0.06), "arrivé en lecture, calé : Alice {a}, Bob {b}");
    }

    /// (v489) Ce que fait l'agent quand il tient la vidéo lui-même (une pause le temps de se
    /// caler, ou pour débloquer une vidéo qui charge sans fin) n'est pas un geste du joueur :
    /// la page le dit (`h`), et la vidéo partagée ne se met pas en pause pour tout le monde.
    /// La même pause sans lui en est un.
    #[test]
    fn ce_que_fait_l_agent_qui_tient_la_video_n_est_pas_un_geste() {
        let (mut ps, id) = deux_qui_suivent(0.0);
        run(&mut ps, 5.0);
        let seq = ps[1].party.tracks[&id].video.seq;
        let (u, h, t) = (watch_url(X, 0.0), ps[1].horloge.unwrap(), ps[1].page(id).t);
        ps[1].party.set_horloge(h);
        let dit = |tenu: &str, p: bool| format!(r#"{{"u":"{u}","t":{t},"p":{p}{tenu},"n":{h}}}"#);
        ps[1].party.observe(id, &dit(r#","h":true"#, true), B, true);
        ps[1].party.observe(id, &dit("", false), B, true);
        run(&mut ps, 2.0);
        assert_eq!(ps[1].party.tracks[&id].video.seq, seq, "pas un geste");
        assert!(!ps[0].page(id).paused && !ps[0].party.tracks[&id].video.paused, "Alice lit toujours");
        let h = ps[1].horloge.unwrap();
        ps[1].party.set_horloge(h);
        let t = ps[1].page(id).t;
        let dit = |p: bool| format!(r#"{{"u":"{u}","t":{t},"p":{p},"n":{h}}}"#);
        ps[1].party.observe(id, &dit(false), B, true);
        ps[1].party.observe(id, &dit(true), B, true);
        assert_eq!(ps[1].party.tracks[&id].video.seq, seq + 1, "sans l'agent, une pause est un geste");
    }

    /// (v489) La pub d'Alice fait attendre Bob (v354) ; chacun avait arrêté le temps partagé
    /// quand il l'a sue, pas au même instant. À sa fin, Alice redit où repart la vidéo (rang
    /// suivant) : les deux temps partagés sont les mêmes, et les deux pages ensemble.
    #[test]
    fn a_la_fin_d_une_pub_tout_le_monde_repart_du_meme_temps() {
        let (mut ps, id) = deux_qui_suivent(0.0);
        run(&mut ps, 30.0);
        let seq = ps[0].party.tracks[&id].video.seq;
        ps[0].page(id).ad = 6.0;
        run(&mut ps, 3.0);
        assert!(ps[1].page(id).paused, "Bob attend la pub d'Alice");
        run(&mut ps, 8.0);
        assert!(ps[0].party.tracks[&id].video.seq > seq, "Alice a redit où repart la vidéo");
        assert_eq!(ps[1].party.tracks[&id].video.seq, ps[0].party.tracks[&id].video.seq);
        let (ta, tb) = (ps[0].party.tracks[&id].now(), ps[1].party.tracks[&id].now());
        assert!(close(ta, tb, 0.03), "le même temps partagé : {ta} / {tb}");
        let (a, b) = (ps[0].page(id).t, ps[1].page(id).t);
        assert!(!ps[0].page(id).paused && !ps[1].page(id).paused, "les deux lisent");
        assert!(close(a, b, 0.08) && close(a, ta, 0.08), "ensemble : Alice {a}, Bob {b}, partagé {ta}");
    }

    /// (v489) La consigne de l'agent : ce qu'elle dit, et le script d'avant en secours pour une
    /// page sans agent.
    #[test]
    fn la_consigne_de_l_agent_de_suivi() {
        let h = 1_765_000_000_000.0;
        let js = suivi_js(X, Consigne::Lecture(42.5 - h / 1000.0), h, true, false, h, Some("AVANT()"));
        assert!(js.contains(&format!(r#"if(window.__mlb_suit&&window.__mlb_suit({{v:"{X}",p:false,T:42.500,m:1765000000000,s:1,o:0,e:1765000000000}}))return;AVANT();"#)), "{js}");
        let c = lire_cfg(&js).unwrap().unwrap();
        assert!((c.v.as_str(), c.p, c.g, c.s) == (X, false, false, true) && c.t == 42.5 && c.m == h && c.e == h);
        let js = suivi_js(X, Consigne::Pause(12.0), h, false, true, 7.0, None);
        assert!(js.contains(r#",p:true,T:12.000,m:1765000000000,s:0,o:1,e:7})"#) && !js.contains("return"), "{js}");
        assert!(suivi_js(X, Consigne::Gel(3.0), h, false, false, 7.0, None).contains(",g:1,T:3.000,"));
        let js = suivi_js(X, Consigne::Libre, h, false, false, 7.0, None);
        assert!(js.contains(&format!(r#"window.__mlb_suit({{v:"{X}",l:1,T:0,m:"#)) && lire_cfg(&js).unwrap().is_none(), "{js}");
        // Un Short, Vimeo, Dailymotion, plus rien en cours : pas d'agent pour eux.
        let v = |id: &str, short: bool| Video { id: id.into(), t: 0.0, paused: false, seq: 1, by: A.into(), short, queue: vec![], lus: vec![] };
        assert!(suivable(&v(X, false)));
        assert!(!suivable(&v(X, true)) && !suivable(&v("vm:123456", false)) && !suivable(&v("dm:x8abcd", false)) && !suivable(&v("", false)));
        // La même consigne, à ce que l'agent rattrape sans qu'on le lui redise.
        assert!(Consigne::Lecture(1.0).comme(&Consigne::Lecture(1.005)) && !Consigne::Lecture(1.0).comme(&Consigne::Lecture(1.05)));
        assert!(Consigne::Pause(5.0).comme(&Consigne::Pause(5.01)) && !Consigne::Pause(5.0).comme(&Consigne::Gel(5.0)));
        // L'état d'une page dit quand son agent tient la vidéo.
        let u = watch_url(X, 0.0);
        assert!(parse_page(&format!(r#"{{"u":"{u}","t":1.0,"p":true,"h":true}}"#)).unwrap().tenu);
        assert!(!parse_page(&format!(r#"{{"u":"{u}","t":1.0,"p":true}}"#)).unwrap().tenu);
    }
}
