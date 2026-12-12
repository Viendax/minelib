//! (v377) Machines de soirée : la lyre (projecteur à tête mobile), le laser et le stroboscope.
//!
//! Demande de Viendax (28 novembre) : « des projecteurs de soirée, laser, stroboscope […] des
//! modèles 3D de machine, au mieux dans la direction artistique du jeu […] les lasers qui se
//! voient de loin et qui se synchronisent avec le son des télés jusqu'à 16 blocs […] les
//! différentes préconfigs et le choix couleur de ces machines, les contrôler depuis une
//! interface (une seule page) quand on clique sur le bouton pour poser sur la machine (pas
//! pendant les pubs). Pour les couleurs, ça récupère les deux couleurs complémentaires qui
//! ressortent principalement de la vidéo en cours de lecture, voire une troisième […] une
//! machine tient dans un bloc ; la tête des machines est rotative comme le prévoit la
//! machine. »
//!
//! **Une machine est un bloc** (`registry::Machine`) : sa sorte, son programme, sa couleur et
//! son sens sont dans le numéro du bloc, enregistré avec le monde et partagé en ligne comme
//! tout bloc. Le maillage du monde ne la dessine pas (`BlockDef::hidden`) : ce module la
//! dessine en volume, en pavés de couleur (comme la lampe torche), avec ce qui tourne sur la
//! vraie machine : la lyre pivote sur sa base (pan, 540°) et bascule dans sa fourche (tilt,
//! 270°) ; le laser et le stroboscope sont fixes dans leur étrier, comme les vrais. Elle se
//! fixe sur la face où on la pose (sol, plafond, mur : « contre le mur, allongées, collées
//! contre la poutre de scène, peu importe le sens »), son pied contre ce qui la porte : contre
//! une poutre de scène ou un muret, plus étroits que leur case, elle avance jusqu'à les
//! toucher.
//!
//! **Ce qu'elle fait** (`Rig::update`) : la lyre est un projecteur de l'éditeur (v401 ; v411,
//! par conception : `LyreLight::projector`, rendu par le code des projecteurs de l'éditeur),
//! ses rayons et sa lumière là où ils tombent, son trait (`BOLT_BEAM`) quand ses rayons ne sont
//! pas dessinés ; le laser tire un éventail de rayons fins, visibles de loin (un trait garde
//! quelques pixels de large à toute distance ; v412, léger, comme de la lumière dans la fumée,
//! d'égale force jusqu'au point touché) ; le stroboscope éclaire par éclats.
//!
//! **Le son** (`Ear`) : la page de l'écran dit 25 fois par seconde le niveau des graves, des
//! médiums et des aigus de sa vidéo (`edge::scripts::PAGE_JS`). Les machines à 32 blocs au
//! plus (v388 ; 16 avant) d'un écran dont la vidéo joue, hors publicité, le suivent : les temps
//! forts des graves (`Sound::beat`) rythment les éclats, les sauts et les changements de
//! figure. Une vidéo qui joue sans qu'on entende encore son son : un tempo tranquille à elles
//! (`Sound::idle`). Sans vidéo qui joue à portée (pas d'écran, pause, publicité) : arrêtées
//! (v387).
//!
//! **Les couleurs automatiques** (`VideoColors`, v397) : les deux couleurs les plus présentes
//! de la vidéo, voire une troisième, prises seulement dans l'image de la vidéo (la page dit
//! où elle est), regroupées comme l'œil les voit (Oklab), relevées cinq fois par seconde ;
//! jamais une couleur qui n'y est pas (avant : la complémentaire de la première).
//!
//! Les ordres de grandeur (pan 540°, tilt 270°, vitesses de la tête, faisceau de 4°, éclats
//! jusqu'à une dizaine par seconde) sont ceux des machines du commerce, tels que les décrivent
//! leurs notices et les bibliothèques libres d'appareils (Open Fixture Library, QLC+) ; rien
//! n'en est copié : les modèles, les programmes et le code sont écrits ici.

use std::collections::{HashMap, VecDeque};
use std::f32::consts::{FRAC_PI_2, TAU};

use glam::{Mat4, Vec3};
use minelib_render::{BoltSeg, DynKind, DynLight, EntityVertex, RayBoxKind, Ui};
use minelib_world::registry::{self, Machine, MachineKind};
use minelib_world::{BlockId, ChunkPos, World, CHUNK_SIZE};

/// « Se synchronisent avec le son des télés jusqu'à 16 blocs. » (v388) « La télé dessert tous
/// les blocs machine jusqu'à 32 blocs, finalement » (Viendax, 29 novembre, 13 h 59).
/// (v493) **La seule distance à changer** : les haut-parleurs qui diffusent la télé
/// (`pa::TV_SPEAKER_REACH`) et ceux qui diffusent un micro (`pa::SPEAKER_REACH`) la suivent,
/// comme les textes du jeu qui la disent (« si je la change, cette distance change aussi »,
/// Viendax, 12 décembre 2026).
pub const HEAR: f32 = 32.0;
/// On cherche les machines jusqu'à tant de blocs de la caméra (les rayons des lasers se voient
/// de loin), et on les dessine en volume, on les laisse éclairer, jusqu'à tant.
pub const SEEN_FAR: f32 = 192.0;
pub const MODEL_FAR: f32 = 64.0;
pub const LIGHT_FAR: f32 = 56.0;
/// Longueur au plus d'un rayon de laser, du faisceau d'une lyre (blocs). (v443) 256 pour le
/// laser (64 avant) : « les lasers, leurs rayons, fais-les plus longs, assez longs pour qu'on
/// ait l'illusion qu'ils sont infinis, si on commence à s'éloigner aussi, et si on s'éloigne
/// assez ils disparaissent » (Viendax, 5 décembre).
pub const LASER_REACH: f32 = 256.0;
pub const LYRE_REACH: f32 = 40.0;
/// (v443) Passé tant de blocs, un rayon de laser s'efface peu à peu, jusqu'à rien à
/// `LASER_REACH` : un rayon qui ne touche rien n'a pas de bout qu'on voie (avant : il s'arrêtait
/// net en l'air à 64 blocs).
pub const LASER_FADE_FROM: f32 = 96.0;
/// (v443) À plus de tant de blocs d'un laser, ses rayons s'effacent peu à peu, jusqu'à rien à
/// `SEEN_FAR` (avant : entiers jusque-là, puis plus rien d'un coup).
pub const LASER_DIM_FROM: f32 = 128.0;
/// Demi-largeur (blocs) du faisceau d'une lyre, d'un rayon de laser (un trait fin : de loin,
/// le rendu lui garde quelques pixels).
const LYRE_HALF: f32 = 0.2;
/// (v418) 0,03 (0,014 avant) : « le laser n'a toujours pas de rayon visible sur tout son
/// parcours » (Viendax, 29 novembre, 23 h 50). Rendu de sa scène : à 0,014 et 0,3, des fils à
/// peine visibles ; à 0,03 et 0,6 (`LASER_LIGHT`), un trait léger qu'on suit jusqu'au point
/// touché, sans devenir un tube.
const LASER_HALF: f32 = 0.03;
/// (v412) Force du trait d'un rayon de laser, en part de sa force (de 0,6 à 1 selon la
/// musique), la même de sa fenêtre au point touché. « Garder le trait, en plus léger : moins
/// opaque, comme de la lumière dans la fumée, de la même force du laser jusqu'au point
/// touché » (Viendax, 29 novembre, 23 h 06). Avant : sa force à la fenêtre, les trois quarts
/// au bout, un trait vif (son cœur blanchi, au-dessus de 1 : plein, comme un tube). (v418) 0,6
/// (0,3 avant), avec un trait deux fois plus large (`LASER_HALF`).
const LASER_LIGHT: f32 = 0.6;
/// (v423) Intensité d'un laser réglée sur sa page (`IntensitySettings`) : de 0 à 1 (100 % : ses
/// traits et ses taches de la v418), 0,2 (20 %) par défaut. « Laser intensité max 100 % et mets
/// 20 % par défaut » (Viendax, 30 novembre, 1 h 38). De la v416 à la v422 : de 0 à 300 %, 100 %
/// par défaut.
pub const LASER_INTENSITY_MAX: f32 = 1.0;
pub const LASER_INTENSITY_DEFAULT: f32 = 0.2;
/// (v419) Celle d'un stroboscope : de 0 à 3 (300 %), 1 par défaut.
pub const STROBE_INTENSITY_MAX: f32 = 3.0;
/// (v419) La lumière d'un éclat de stroboscope à 100 % : son intensité et sa portée (blocs),
/// celles d'avant la v419 (`strobe_light`).
const STROBE_INTENSITY: f32 = 5.0;
const STROBE_RANGE: f32 = 14.0;
/// (v416) Un son « faible » : ses trois bandes sous ce niveau (de 0 à 1, sur l'échelle de
/// l'oreille qui suit le plus fort récent : un passage calme, une vingtaine de décibels sous
/// lui en bas, 0,35 vers douze décibels sous lui), ou plus rien d'entendu.
const LASER_QUIET: f32 = 0.35;
/// (v416) Image toute noire et son faible depuis tant de secondes : les lasers s'éteignent (un
/// creux bref entre deux coups ne les éteint pas ; ils se rallument dès que le son revient ou
/// que l'image s'éclaire).
const LASER_QUIET_S: f32 = 0.3;
/// Lumières au plus que les machines ajoutent à une image (les plus proches).
const MAX_LIGHTS: usize = 24;
/// (v387) « L'arrivée d'un laser sur le sol doit donner un point au sol rendu comme la lumière
/// des projecteurs au sol (actuellement c'est une boule en 3D, ça se voit) » : la tache d'un
/// rayon de laser est une petite lumière de projecteur (comme celle d'une lyre), placée à
/// `DOT_BACK` blocs avant le point touché, dans l'axe du rayon : sur une face droite devant
/// elle, une tache de `DOT_RADIUS` blocs de rayon (allongée sur une face de biais, comme celle
/// d'une lyre). Au plus `MAX_DOTS` par image, celles des lasers les plus proches d'abord, à
/// moins de `LIGHT_FAR` de la caméra.
const DOT_BACK: f32 = 0.6;
const DOT_RADIUS: f32 = 0.1;
const DOT_INTENSITY: f32 = 6.0;
const MAX_DOTS: usize = 64;
/// Tempo des machines sans musique (temps par minute).
const IDLE_BPM: f32 = 96.0;
/// Le temps fort s'éteint à cette vitesse (par seconde).
const BEAT_FADE: f32 = 7.0;
/// Vitesses de la tête d'une lyre (rad/s) : un demi-tour de pan en 0,75 s, de tilt en 0,65 s.
const PAN_SPEED: f32 = 4.2;
const TILT_SPEED: f32 = 4.8;
/// (v387) La place de départ de la tête d'une lyre (pan, tilt) : droite, vers le haut de la
/// machine. Elle y revient, à sa vitesse, quand la vidéo de l'écran voisin s'arrête.
pub const LYRE_REST: (f32, f32) = (0.0, 0.0);

/// (v447) Les programmes de la lyre, par numéro (`Machine::preset`, le numéro de son bloc). Les
/// six premiers sont ceux d'avant. « Ajoute d'autres programmes pour la lyre, de d'autres
/// projets open source, qu'on ait plus de choix » (Viendax, 5 décembre, 15 h 11) : les figures
/// des effets de mouvement (EFX) de QLC+ (licence Apache 2.0 : cercle, huit, ligne, ligne dans un
/// sens, losange, carré, carré saccadé, feuille, Lissajous ; ses trois ordres : toutes ensemble,
/// l'une après l'autre, décalées) et de l'effet « Moving Head » de xLights (éventail en pan,
/// motif qui tourne, décalage dans le temps d'une lyre à l'autre). Rien n'en est copié : ce sont
/// des courbes, écrites ici (`figure`). « Je veux un mode synchronisé aussi : toutes les lyres
/// doivent pouvoir avoir le même point de référence, le bloc à 16 blocs devant la télé en bas ;
/// une fonction qui utilise le point synchronisé, écris sync à la fin du nom du programme, mais
/// les sync en premier dans la liste » : les programmes `FIRST_SYNC` et suivants (`SyncRef`).
pub const LYRE_PROGRAMS: [&str; 26] = [
    "Auto",
    "Balayage",
    "Cercles",
    "Huit",
    "Saccades",
    "Fixe",
    "Losange",
    "Carré",
    "Coins",
    "Feuille",
    "Lissajous",
    "Ligne",
    "Dents de scie",
    "Vague",
    "Rosace",
    "Auto sync",
    "Fixe sync",
    "Cercle sync",
    "Huit sync",
    "Losange sync",
    "Carré sync",
    "Ligne sync",
    "Lissajous sync",
    "Saccades sync",
    "Éventail sync",
    "Croix sync",
];

/// (v447) Le premier programme de la lyre qui vise le point commun (« … sync »).
pub const FIRST_SYNC: u8 = 15;

/// Noms des programmes de chaque machine (`Machine::preset`), par numéro. (v447) 26 pour la
/// lyre, 6 pour les autres.
pub fn preset_names(kind: MachineKind) -> &'static [&'static str] {
    match kind {
        MachineKind::Lyre => &LYRE_PROGRAMS,
        MachineKind::Laser => &["Auto", "Éventail", "Tunnel", "Vagues", "Grille", "Rideau"],
        MachineKind::Strobe => &["Au rythme", "Lent", "Moyen", "Rapide", "Rafales", "Fixe"],
    }
}

/// (v447) Le nom du programme `preset` (ramené dans les bornes).
pub fn preset_name(kind: MachineKind, preset: u8) -> &'static str {
    let names = preset_names(kind);
    names[usize::from(preset).min(names.len() - 1)]
}

/// (v447) Les programmes dans l'ordre de la page : pour la lyre, les « … sync » d'abord (« les
/// sync en premier dans la liste »), puis les autres dans leur ordre.
pub fn program_order(kind: MachineKind) -> Vec<u8> {
    let n = registry::presets_of(kind);
    match kind {
        MachineKind::Lyre => (FIRST_SYNC..n).chain(0..FIRST_SYNC).collect(),
        MachineKind::Laser | MachineKind::Strobe => (0..n).collect(),
    }
}

/// (v447) Un programme de lyre qui vise le point commun (`SyncRef`) ?
#[cfg(test)]
fn is_sync(m: Machine) -> bool {
    m.kind == MachineKind::Lyre && m.preset >= FIRST_SYNC
}

/// Noms des couleurs (`Machine::color`), dans l'ordre : la première est automatique (les
/// couleurs de la vidéo de l'écran voisin), la dernière fait défiler l'arc-en-ciel.
pub const COLOR_NAMES: [&str; 9] = [
    "Auto",
    "Blanc",
    "Rouge",
    "Vert",
    "Bleu",
    "Cyan",
    "Magenta",
    "Ambre",
    "Arc-en-ciel",
];

/// Les couleurs fixes (sRGB), de « Blanc » à « Ambre ».
const FIXED: [[f32; 3]; 7] = [
    [1.0, 1.0, 1.0],
    [1.0, 0.08, 0.06],
    [0.1, 1.0, 0.15],
    [0.12, 0.25, 1.0],
    [0.1, 0.9, 1.0],
    [1.0, 0.1, 0.85],
    [1.0, 0.6, 0.08],
];

/// Ce qu'on entend de la musique à un instant (tout de 0 à 1, sauf le tempo).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sound {
    pub bass: f32,
    pub mid: f32,
    pub treble: f32,
    /// 1 sur un temps fort, puis s'éteint (`BEAT_FADE`).
    pub beat: f32,
    /// Nombre de temps forts entendus depuis le début (les figures avancent avec lui).
    pub beats: u32,
    /// Temps par minute.
    pub bpm: f32,
}

impl Sound {
    /// Sans musique : un tempo tranquille (`IDLE_BPM`), le même pour tous à la même heure.
    pub fn idle(clock: f64) -> Self {
        let b = clock * f64::from(IDLE_BPM) / 60.0;
        let since = b.fract() as f32 * 60.0 / IDLE_BPM;
        let beat = (-since * BEAT_FADE).exp();
        Sound {
            bass: 0.2 + 0.5 * beat,
            mid: 0.4 + 0.2 * (clock * 0.7).sin() as f32,
            treble: 0.3 + 0.2 * (clock * 1.3).sin() as f32,
            beat,
            beats: (b as u64 & 0xffff_ffff) as u32,
            bpm: IDLE_BPM,
        }
    }
}

/// L'oreille d'un écran : fait de ses niveaux bruts (`0 … 255` par bande, une échelle de
/// décibels, environ 25 fois par seconde) ce que les machines suivent (`Sound`).
#[derive(Clone, Debug)]
pub struct Ear {
    /// Les derniers niveaux bruts des graves (1,2 s).
    hist: VecDeque<f32>,
    /// Le plus fort de chaque bande, qui redescend lentement : le haut de l'échelle.
    hi: [f32; 3],
    level: [f32; 3],
    prev: f32,
    since_beat: f32,
    beats: u32,
    gaps: VecDeque<f32>,
    bpm: f32,
    /// (v443) Le dernier temps fort compté n'a pas été entendu : le tempo continue seul
    /// (`Ear::tick`).
    free: bool,
    /// Secondes depuis le dernier niveau reçu, et depuis le dernier niveau non nul.
    age: f32,
    silent: f32,
    /// (v451) Un niveau non nul est arrivé un jour (`deaf`).
    heard: bool,
    /// (v488) Secondes depuis le dernier niveau non nul (`mute`).
    quiet: f32,
}

impl Default for Ear {
    fn default() -> Self {
        Self {
            hist: VecDeque::new(),
            hi: [0.0; 3],
            level: [0.0; 3],
            prev: 0.0,
            since_beat: 10.0,
            beats: 0,
            gaps: VecDeque::new(),
            bpm: 120.0,
            free: false,
            age: 10.0,
            silent: 10.0,
            heard: false,
            quiet: 0.0,
        }
    }
}

impl Ear {
    /// L'étendue de l'échelle sous le plus fort (unités brutes : une vingtaine de décibels),
    /// et sa descente par seconde.
    const RANGE: f32 = 72.0;
    const SINK: f32 = 3.0;
    /// Pas deux temps forts à moins de ça (s) : 230 par minute au plus.
    const MIN_GAP: f32 = 0.26;
    /// (v443) Un temps fort attendu qui n'arrive pas est compté quand même, en retard de cette
    /// part du temps (un temps et quart après le précédent) ; les suivants, pile à leur heure.
    const LATE: f32 = 1.25;
    /// (v488) Plus rien d'entendu depuis tant de secondes alors que la vidéo joue : la page
    /// n'écoute plus (`mute`).
    pub const MUTE_S: f32 = 4.0;

    /// Un niveau vient d'arriver (`dt` : secondes depuis le précédent).
    pub fn hear(&mut self, bands: [u8; 3], dt: f32) {
        let dt = dt.clamp(0.0, 0.5);
        self.age = 0.0;
        if bands == [0; 3] {
            self.silent += dt.max(0.04);
            self.level = [0.0; 3];
            self.prev = 0.0;
            return;
        }
        self.silent = 0.0;
        self.heard = true;
        self.quiet = 0.0;
        for ((band, hi), level) in bands.iter().zip(&mut self.hi).zip(&mut self.level) {
            let x = f32::from(*band);
            *hi = x.max(*hi - Self::SINK * dt);
            let floor = *hi - Self::RANGE;
            *level = ((x - floor) / Self::RANGE).clamp(0.0, 1.0);
        }
        // Un temps fort : les graves bondissent (de plus que leur écart habituel, en un
        // cinquième de seconde au plus) jusqu'au-dessus de leur moyenne récente.
        let x = f32::from(bands[0]);
        let n = self.hist.len() as f32;
        if n >= 8.0 {
            let mean = self.hist.iter().sum::<f32>() / n;
            let dev = self.hist.iter().map(|v| (v - mean).abs()).sum::<f32>() / n;
            let low = self.hist.iter().rev().take(5).copied().fold(x, f32::min);
            let loud = x - low > (1.5 * dev).max(14.0) && x > mean;
            if loud && x >= self.prev {
                if self.since_beat >= Self::MIN_GAP {
                    // (v443) L'écart ne dit le tempo qu'entre deux temps forts entendus (pas
                    // depuis un temps compté à vide).
                    if self.since_beat < 2.0 && !self.free {
                        self.gaps.push_back(self.since_beat);
                        if self.gaps.len() > 9 {
                            self.gaps.pop_front();
                        }
                        let mut g: Vec<f32> = self.gaps.iter().copied().collect();
                        g.sort_by(f32::total_cmp);
                        self.bpm = (60.0 / g[g.len() / 2]).clamp(50.0, 230.0);
                    }
                    self.since_beat = 0.0;
                    self.beats = self.beats.wrapping_add(1);
                    self.free = false;
                } else if self.free {
                    // (v443) Le temps fort qu'on vient de compter à vide arrive, un peu en
                    // retard : c'est le même, on se recale sur lui sans le compter deux fois.
                    self.since_beat = 0.0;
                    self.free = false;
                }
            }
        }
        self.prev = x;
        self.hist.push_back(x);
        if self.hist.len() > 30 {
            self.hist.pop_front();
        }
    }

    /// Une image du jeu passe.
    ///
    /// (v443) « Les machines qui font de la lumière, ça arrive qu'elles arrêtent de bouger /
    /// changer d'état […] ça ne doit pas arriver » (Viendax, 5 décembre) : les figures qui
    /// avancent avec les temps forts (la Grille du laser, les Saccades de la lyre, le programme
    /// Auto qui change tous les 16 temps, les couleurs, le stroboscope « Au rythme ») ne
    /// bougeaient plus tant que la musique jouait sans qu'un temps fort soit reconnu : graves
    /// tenus ou écrêtés par la page (une basse forte y plafonnait à 255), passage calme, voix.
    /// Maintenant le tempo continue seul : un temps fort attendu qui ne vient pas est compté
    /// quand même (`LATE`), puis les suivants à leur heure, au dernier tempo connu (120 par
    /// minute avant tout temps fort entendu), jusqu'au prochain temps fort entendu, qui recale.
    pub fn tick(&mut self, dt: f32) {
        self.since_beat += dt;
        self.age += dt;
        self.quiet += dt;
        let period = 60.0 / self.bpm;
        let wait = if self.free {
            period
        } else {
            period * Self::LATE
        };
        if self.since_beat >= wait {
            // Sur la grille des temps d'avant si elle est encore proche ; sinon (oreille
            // neuve, long silence) elle repart d'ici.
            self.since_beat = if self.since_beat < 2.0 * period {
                self.since_beat - period
            } else {
                0.0
            };
            self.beats = self.beats.wrapping_add(1);
            self.free = true;
        }
    }

    /// (v451) Cette oreille n'a jamais rien entendu : aucun niveau de la page, ou rien que des
    /// zéros depuis toujours. Ce n'est pas un silence : la page de cet écran ne sait pas écouter
    /// sa vidéo (`Heard::deaf`).
    pub fn deaf(&self) -> bool {
        !self.heard
    }

    /// (v488) « En solo aussi, les moteurs des lyres devraient fonctionner à tous les coups ; là,
    /// elles étaient fixes » (Viendax, 12 décembre ; sa capture du 11 à 11 h 41 : dans la copie
    /// solo de son monde, la vidéo jouait, et depuis qu'il était passé à une deuxième vidéo dans
    /// la même page, plus un niveau de son n'arrivait : dix lyres à 1°, immobiles, pendant des
    /// minutes). Cette oreille a entendu un jour, et plus rien depuis `MUTE_S` secondes (aucun
    /// niveau de la page, ou rien que des zéros). Tant que la vidéo de son écran joue, ce n'est
    /// plus un silence de la musique : sa page n'écoute plus (`Heard::deaf`), les lyres
    /// reprennent au tempo tranquille au lieu de rester fermées et immobiles. Le premier niveau
    /// non nul les remet sur le son.
    pub fn mute(&self) -> bool {
        self.heard && self.quiet > Self::MUTE_S
    }

    /// (v509) Ses temps forts à cet instant, pour la cadence commune de son écran
    /// (`Cadence`) : leur nombre, les secondes depuis le dernier, le tempo.
    pub fn timing(&self) -> (u32, f32, f32) {
        (self.beats, self.since_beat, self.bpm)
    }

    /// Ce qu'on entend maintenant ; `None` : rien (plus de niveaux depuis une demi-seconde,
    /// ou le silence depuis une seconde).
    pub fn sound(&self) -> Option<Sound> {
        if self.age > 0.5 || self.silent > 1.0 {
            return None;
        }
        Some(Sound {
            bass: self.level[0],
            mid: self.level[1],
            treble: self.level[2],
            beat: (-self.since_beat * BEAT_FADE).exp(),
            beats: self.beats,
            bpm: self.bpm,
        })
    }
}

/// Les couleurs d'une image : deux, ou trois (sRGB, vives).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub colors: [[f32; 3]; 3],
    pub count: usize,
}

/// Sans couleurs de vidéo (pas encore regardée, pas d'écran, une vidéo en noir et blanc) : du
/// blanc. (v398) Avant : un bleu et son ambre, des couleurs qui n'étaient pas dans la vidéo.
pub const DEFAULT_PALETTE: Palette = Palette {
    colors: [WHITE; 3],
    count: 2,
};

/// Teinte (0 … 1), saturation, valeur d'une couleur.
fn hsv(c: [f32; 3]) -> [f32; 3] {
    let (max, min) = (c[0].max(c[1]).max(c[2]), c[0].min(c[1]).min(c[2]));
    let d = max - min;
    let h = if d < 1e-6 {
        0.0
    } else if max == c[0] {
        ((c[1] - c[2]) / d).rem_euclid(6.0)
    } else if max == c[1] {
        (c[2] - c[0]) / d + 2.0
    } else {
        (c[0] - c[1]) / d + 4.0
    };
    [h / 6.0, if max > 0.0 { d / max } else { 0.0 }, max]
}

/// La couleur de teinte `h` (0 … 1), de saturation `s`, de valeur `v`.
pub fn rgb_of(h: f32, s: f32, v: f32) -> [f32; 3] {
    let h = h.rem_euclid(1.0) * 6.0;
    let f = |n: f32| {
        let k = (n + h).rem_euclid(6.0);
        v - v * s * k.min(4.0 - k).clamp(0.0, 1.0)
    };
    [f(5.0), f(3.0), f(1.0)]
}

/// (v404) « Actualise les couleurs automatiques en direct » : chaque nouvelle image de la page
/// d'un écran est regardée (cinq fois par seconde en v398, deux avant), au plus tant d'écrans
/// par image du jeu (chacun à son tour).
pub const LOOKS_PER_FRAME: usize = 2;

/// (v404) « Quand l'écran est complètement noir, coupe les lumières des lyres » : une image
/// toute noire depuis tant de secondes (pas le noir d'une seule image entre deux plans).
const DARK_AFTER: f32 = 0.1;
/// (v404) Un point est noir sous cette clarté (Oklab ; un gris sRGB de 20 sur 255) ; une image
/// est toute noire quand au moins cette part de ses points l'est (un petit logo blanc, des
/// bandes noires autour d'une image, ne la font pas noire).
const BLACK_L: f32 = 0.2;
const BLACK_SHARE: f32 = 0.98;
/// (v405) « L'intensité des lumières par rapport à si la scène de la vidéo est sombre ou pas » :
/// la clarté moyenne de la vidéo (Oklab) d'où les lyres sont au plus faible (`SCENE_MIN`) et
/// à partir de laquelle elles sont à pleine intensité ; et en combien de temps elles suivent un
/// changement (secondes : vite, sans papilloter).
const SCENE_DARK_L: f32 = 0.12;
const SCENE_BRIGHT_L: f32 = 0.55;
const SCENE_MIN: f32 = 0.15;
const SCENE_FOLLOW: f32 = 0.12;

/// Le blanc des machines quand on ne connaît pas (encore) les couleurs de la vidéo, ou quand
/// elle est en noir et blanc.
pub const WHITE: [f32; 3] = [1.0, 1.0, 1.0];

/// Points relevés dans une image (48 × 27 sur une vidéo 16:9 : assez pour ses couleurs
/// principales, un dixième de milliseconde).
const SAMPLES: usize = 1296;
/// Couleurs cherchées dans une image, avant d'en garder deux ou trois.
const PATCHES: usize = 8;
/// Bandes du haut et du bas de la vidéo laissées de côté : titre, boutons, barre de lecture
/// rouge du lecteur, sous-titres.
const TRIM_TOP: f32 = 0.08;
const TRIM_BOTTOM: f32 = 0.14;
/// Deux lumières plus proches que ça (écart dans Oklab) n'en font qu'une…
const SAME: f32 = 0.05;
/// … deux couleurs « différentes » de la vidéo sont au moins à ça l'une de l'autre…
const DISTINCT: f32 = 0.09;
/// … et, à défaut, une deuxième couleur est au moins une nuance de la première.
const NUANCE: f32 = 0.035;
/// La deuxième couleur pèse au moins tant de la première ; la troisième, tant.
const SECOND_SHARE: f32 = 0.06;
const THIRD_SHARE: f32 = 0.22;
/// Une couleur déjà là à l'image d'avant compte d'autant plus : elle ne cède sa place qu'à
/// une autre nettement plus présente (pas de va-et-vient entre deux couleurs voisines).
const STICK: f32 = 1.3;
/// Une couleur qui a moins changé que ça d'un regard à l'autre glisse vers la nouvelle (de
/// moitié à chaque regard) ; au-delà (un changement de plan), elle change d'un coup.
const JUMP: f32 = 0.1;
/// Une image en noir et blanc depuis tant de secondes : les machines passent au blanc.
const GREY_AFTER: f32 = 1.0;
/// (v454) « Quand l'image est fixe et que c'est sombre comme ça, les lumières marron, noir ou
/// blanc, mais pas ce que je vois là […] plutôt ajuster les cas d'image sombre » ; « je
/// préférerais qu'elles prennent les 3 couleurs des règles qui tirent 3 couleurs » ; « y'a pas de
/// noir en couleur de lumière » ; « violet foncé quand ça tire plus vers le violet foncé que
/// marron » (Viendax, 6 décembre, de 1 h 17 à 1 h 40, devant la pochette sombre d'un clip : un
/// homme en noir sur des rochers noirs, une fumée grise et gris-bleu, un peu de brun en bas ; ses
/// lyres gardaient les couleurs vives d'avant, l'image n'ayant aucune couleur franche). Une image
/// sans couleur franche, ni en noir et blanc ni toute noire, depuis tant de secondes (tout de
/// suite s'il n'y a pas encore de couleurs) : ses teintes à elle (`tones`, `choose_tones`).
const TONES_AFTER: f32 = 0.5;
/// Chacun de ses points y est la moyenne d'un carré de l'image de `2 × TONE_BLOCK + 1` pixels de
/// côté autour de lui : le grain de la vidéo s'y efface (sinon, regroupé par teinte, il ferait
/// des teintes qui ne sont pas dans l'image).
const TONE_BLOCK: usize = 3;
/// Regroupés par teinte rapportée à leur clarté (a/L, b/L) : la clarté n'y compte presque pas
/// (une lumière a toujours toute la sienne).
const TONE_L: f32 = 0.02;
/// En lumière, une teinte de vivacité (HSV) sous `TONE_WHITE` donne du blanc (le gris neutre,
/// comme avant : « c'était parfait, touche pas ») ; de `TONE_WHITE` à `TONE_FULL`, de plus en
/// plus sa teinte, jusqu'à `TONE_TOP` (une ombre brune, du brun ; violette, du violet), que la
/// scène sombre assombrit (`scene`).
const TONE_WHITE: f32 = 0.08;
const TONE_FULL: f32 = 0.3;
const TONE_TOP: f32 = 0.75;
/// La deuxième et la troisième couleur d'une image sans couleur franche comptent dès cette part
/// de la première (le brun de sa pochette : environ 4 % de ce qui y est éclairé).
const TONE_SHARE: f32 = 0.03;

/// sRGB (0 … 255) vers linéaire.
fn linear_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| to_linear(i as f32 / 255.0)))
}

fn to_linear(v: f32) -> f32 {
    let v = v.clamp(0.0, 1.0);
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

/// Oklab (clarté, vert-rouge, bleu-jaune) d'une couleur linéaire : un espace où les écarts
/// sont ceux que voit l'œil (Björn Ottosson, 2020).
fn oklab(c: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_5 * c[0] + 0.536_332_5 * c[1] + 0.051_446 * c[2]).cbrt();
    let m = (0.211_903_5 * c[0] + 0.680_699_5 * c[1] + 0.107_397 * c[2]).cbrt();
    let s = (0.088_302_5 * c[0] + 0.281_718_8 * c[1] + 0.629_978_7 * c[2]).cbrt();
    [
        0.210_454_3 * l + 0.793_617_8 * m - 0.004_072_05 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904 * l + 0.782_771_8 * m - 0.808_675_8 * s,
    ]
}

/// La couleur sRGB (0 … 1) d'un point d'Oklab, ramenée dans les couleurs d'un écran.
fn srgb_of_lab(o: [f32; 3]) -> [f32; 3] {
    let l = o[0] + 0.396_337_8 * o[1] + 0.215_803_8 * o[2];
    let m = o[0] - 0.105_561_35 * o[1] - 0.063_854_17 * o[2];
    let s = o[0] - 0.089_484_18 * o[1] - 1.291_485_5 * o[2];
    let (l, m, s) = (l * l * l, m * m * m, s * s * s);
    [
        4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_9 * s,
        -1.268_438 * l + 2.609_757_4 * m - 0.341_319_4 * s,
        -0.004_196_086 * l - 0.703_418_6 * m + 1.707_614_7 * s,
    ]
    .map(|v| {
        let v = v.clamp(0.0, 1.0);
        if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1.0 / 2.4) - 0.055
        }
    })
}

/// L'écart de deux couleurs sRGB (0 … 1) tel que l'œil le voit (distance dans Oklab).
fn gap(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (a, b) = (oklab(a.map(to_linear)), oklab(b.map(to_linear)));
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)).sqrt()
}

/// L'écart pour regrouper les couleurs d'une image : la clarté y compte deux fois moins que
/// la teinte et la vivacité (une lumière a toujours toute sa clarté).
fn spread(a: [f32; 3], b: [f32; 3]) -> f32 {
    0.25 * (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2)
}

fn smoothstep(lo: f32, hi: f32, x: f32) -> f32 {
    let t = ((x - lo) / (hi - lo)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// La lumière d'une couleur de la vidéo : sa teinte, sa vivacité un peu relevée (une lumière
/// pâle paraît blanche), à pleine valeur.
fn light_of(lab: [f32; 3]) -> [f32; 3] {
    let [h, s, _] = hsv(srgb_of_lab(lab));
    rgb_of(h, 1.0 - (1.0 - s).powf(1.6), 1.0)
}

/// Une couleur de la vidéo : la moyenne de ses points dans Oklab, et son poids (sa place dans
/// l'image, sa vivacité).
#[derive(Clone, Copy, Debug)]
struct Patch {
    lab: [f32; 3],
    weight: f32,
}

/// Ce qu'on tire d'une image (`picture`).
#[derive(Debug)]
struct Picture {
    /// Ses couleurs, de la plus présente à la moins présente ; vide : pas de couleur.
    patches: Vec<Patch>,
    /// (v454) Sans couleur franche, ni en noir et blanc ni toute noire (une scène sombre,
    /// presque grise) : ses teintes (`tones`), de la plus présente à la moins présente ; vide
    /// sinon.
    tones: Vec<Patch>,
    /// Sans couleur, du gris clair ou du blanc en quantité : une image en noir et blanc (pas
    /// un fondu au noir).
    grey: bool,
    /// (v404) Toute noire (`BLACK_SHARE` de ses points sous `BLACK_L`).
    black: bool,
    /// (v405) Sa clarté moyenne (Oklab, 0 … 1).
    level: f32,
}

/// (v398) Ce que montre la vidéo de l'image `pixels` (BGRA, `w` × `h`) : dans son rectangle
/// `video` (gauche, haut, droite, bas, de 0 à 1 ; toute l'image sans lui), moins les bandes
/// du haut et du bas (`TRIM_TOP`, `TRIM_BOTTOM`), une grille de points. Chacun pèse selon sa
/// vivacité, d'autant plus qu'elle ressort ; le gris, le noir et le blanc ne pèsent rien. Ils
/// sont regroupés en `PATCHES` couleurs au plus (k-moyennes dans Oklab, en partant de celles
/// de l'image d'avant, `seeds`). `None` : pas de vidéo à voir (hors de la page, minuscule).
fn picture(pixels: &[u8], w: u32, h: u32, video: Option<[f32; 4]>, seeds: &[[f32; 3]]) -> Option<Picture> {
    let (w, h) = (w as usize, h as usize);
    if w == 0 || h == 0 || pixels.len() < w * h * 4 {
        return None;
    }
    let [x0, y0, x1, y1] = video.unwrap_or([0.0, 0.0, 1.0, 1.0]).map(|v| v.clamp(0.0, 1.0));
    let (x0, x1, y0, y1) = (x0 * w as f32, x1 * w as f32, y0 * h as f32, y1 * h as f32);
    if x1 - x0 < 8.0 || y1 - y0 < 8.0 {
        return None;
    }
    let (y0, y1) = (y0 + TRIM_TOP * (y1 - y0), y1 - TRIM_BOTTOM * (y1 - y0));
    let (cw, ch) = (x1 - x0, y1 - y0);
    let nx = ((SAMPLES as f32 * cw / ch).sqrt().round() as usize).clamp(8, 128);
    let ny = (SAMPLES / nx).clamp(8, 128);
    let lut = linear_lut();
    let mut points: Vec<([f32; 3], f32)> = Vec::with_capacity(nx * ny);
    let (mut colored, mut grey, mut black, mut level) = (0.0f32, 0usize, 0usize, 0.0f32);
    for j in 0..ny {
        for i in 0..nx {
            let x = ((x0 + (i as f32 + 0.5) * cw / nx as f32) as usize).min(w - 1);
            let y = ((y0 + (j as f32 + 0.5) * ch / ny as f32) as usize).min(h - 1);
            let p = &pixels[(y * w + x) * 4..][..4];
            let lab = oklab([lut[usize::from(p[2])], lut[usize::from(p[1])], lut[usize::from(p[0])]]);
            let chroma = lab[1].hypot(lab[2]);
            if chroma < 0.035 && lab[0] > 0.45 {
                grey += 1;
            }
            if lab[0] < BLACK_L {
                black += 1;
            }
            level += lab[0];
            let weight = smoothstep(0.035, 0.09, chroma) * smoothstep(0.12, 0.28, lab[0]);
            if weight > 0.0 {
                colored += weight;
                points.push((lab, weight * (0.4 + chroma / 0.08)));
            }
        }
    }
    let n = (nx * ny) as f32;
    let black = black as f32 >= BLACK_SHARE * n;
    let level = level / n;
    // Presque rien de coloré (moins de 2 % de la vidéo en couleur franche).
    if colored < 0.02 * n {
        let grey = grey as f32 > 0.15 * n;
        return Some(Picture {
            patches: Vec::new(),
            // (v454) Une scène sombre, presque grise : ses teintes.
            tones: if grey || black {
                Vec::new()
            } else {
                tones(pixels, (w, h), [x0, y0, x1, y1], (nx, ny))
            },
            grey,
            black,
            level,
        });
    }
    Some(Picture {
        patches: cluster(&points, seeds),
        tones: Vec::new(),
        grey: false,
        black,
        level,
    })
}

/// (v454) Les teintes d'une image sans couleur franche (`TONES_AFTER`) : aux points de la même
/// grille que `picture` (`nx` × `ny` dans le rectangle `rect`, en pixels, sans les bandes du haut
/// et du bas), la moyenne d'un carré de l'image autour de chacun (`TONE_BLOCK`, en linéaire), ceux
/// qui ne sont pas noirs (le noir ne fait pas de lumière), chacun pesant autant ; regroupés par
/// teinte rapportée à leur clarté (`TONE_L`, les k-moyennes des couleurs franches). Chaque teinte :
/// sa clarté moyenne et sa teinte moyenne (dans Oklab).
fn tones(
    pixels: &[u8],
    (w, h): (usize, usize),
    rect: [f32; 4],
    (nx, ny): (usize, usize),
) -> Vec<Patch> {
    let [x0, y0, x1, y1] = rect;
    let lut = linear_lut();
    let (cw, ch) = (x1 - x0, y1 - y0);
    let (left, right) = (x0.max(0.0) as usize, (x1.ceil() as usize).clamp(1, w) - 1);
    let (top, bottom) = (y0.max(0.0) as usize, (y1.ceil() as usize).clamp(1, h) - 1);
    let mut points: Vec<([f32; 3], f32)> = Vec::with_capacity(nx * ny);
    for j in 0..ny {
        for i in 0..nx {
            let x = ((x0 + (i as f32 + 0.5) * cw / nx as f32) as usize).min(w - 1);
            let y = ((y0 + (j as f32 + 0.5) * ch / ny as f32) as usize).min(h - 1);
            let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
            for py in y.saturating_sub(TONE_BLOCK).max(top)..=(y + TONE_BLOCK).min(bottom) {
                for px in x.saturating_sub(TONE_BLOCK).max(left)..=(x + TONE_BLOCK).min(right) {
                    let p = &pixels[(py * w + px) * 4..][..4];
                    sum[0] += lut[usize::from(p[2])];
                    sum[1] += lut[usize::from(p[1])];
                    sum[2] += lut[usize::from(p[0])];
                    count += 1.0;
                }
            }
            if count == 0.0 {
                continue;
            }
            let lab = oklab(sum.map(|v| v / count));
            if lab[0] >= BLACK_L {
                points.push(([lab[0] * TONE_L, lab[1] / lab[0], lab[2] / lab[0]], 1.0));
            }
        }
    }
    cluster(&points, &[])
        .into_iter()
        .map(|p| {
            let l = p.lab[0] / TONE_L;
            Patch {
                lab: [l, p.lab[1] * l, p.lab[2] * l],
                weight: p.weight,
            }
        })
        .collect()
}

/// (v454) La lumière d'une teinte d'une image sans couleur franche : sa teinte ; sa vivacité
/// (HSV) prise de `TONE_WHITE` (en dessous : du blanc) à `TONE_FULL` (au-dessus : `TONE_TOP`) ; à
/// pleine valeur. Le gris neutre, du blanc ; le gris-bleu d'une fumée, un blanc froid ; une ombre
/// brune, du brun ; violette, du violet.
fn tone_light(lab: [f32; 3]) -> [f32; 3] {
    let [h, s, _] = hsv(srgb_of_lab(lab));
    rgb_of(
        h,
        TONE_TOP * ((s - TONE_WHITE) / (TONE_FULL - TONE_WHITE)).clamp(0.0, 1.0),
        1.0,
    )
}

/// Les k-moyennes pondérées de `points` : en partant de `seeds` (les couleurs de l'image
/// d'avant : une image qui ne change pas garde les mêmes), puis des points les plus lourds et
/// les plus loin des couleurs déjà prises (k-means++ sans hasard : la même image donne les
/// mêmes couleurs). Les groupes, du plus lourd au plus léger.
fn cluster(points: &[([f32; 3], f32)], seeds: &[[f32; 3]]) -> Vec<Patch> {
    // Celles d'avant qui sont encore dans l'image (un changement de plan les laisse de côté).
    let mut centers: Vec<[f32; 3]> = seeds
        .iter()
        .filter(|c| points.iter().any(|p| spread(p.0, **c) < 0.01))
        .take(PATCHES)
        .copied()
        .collect();
    let mut near = vec![f32::MAX; points.len()];
    let closer = |near: &mut [f32], c: [f32; 3]| {
        for (d, p) in near.iter_mut().zip(points) {
            *d = d.min(spread(p.0, c));
        }
    };
    for c in &centers {
        closer(&mut near, *c);
    }
    while centers.len() < PATCHES {
        let pick = near
            .iter()
            .zip(points)
            .map(|(d, p)| if centers.is_empty() { p.1 } else { d * p.1 })
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(&b.1));
        let Some((i, _)) = pick.filter(|p| p.1 > 1e-9) else {
            break;
        };
        centers.push(points[i].0);
        closer(&mut near, points[i].0);
    }
    let mut sums = vec![([0.0f32; 3], 0.0f32); centers.len()];
    for _ in 0..8 {
        sums.fill(([0.0; 3], 0.0));
        for (lab, w) in points {
            let (mut k, mut best) = (0, f32::MAX);
            for (c, center) in centers.iter().enumerate() {
                let d = spread(*lab, *center);
                if d < best {
                    (k, best) = (c, d);
                }
            }
            for (s, v) in sums[k].0.iter_mut().zip(lab) {
                *s += v * w;
            }
            sums[k].1 += w;
        }
        let mut moved = false;
        for (c, s) in centers.iter_mut().zip(&sums) {
            if s.1 > 0.0 {
                let mean = s.0.map(|v| v / s.1);
                moved |= spread(mean, *c) > 1e-9;
                *c = mean;
            }
        }
        if !moved {
            break;
        }
    }
    let mut patches: Vec<Patch> = centers
        .iter()
        .zip(&sums)
        .filter(|(_, s)| s.1 > 0.0)
        .map(|(c, s)| Patch { lab: *c, weight: s.1 })
        .collect();
    patches.sort_by(|a, b| b.weight.total_cmp(&a.weight));
    patches
}

/// « Les deux couleurs principales de la vidéo », voire une troisième : d'après ses couleurs
/// `patches` (les plus lourdes d'abord), en lumières. La première, la plus présente ; la
/// deuxième, la plus présente de celles qui en sont bien différentes, sinon une nuance d'elle,
/// sinon elle-même (une image d'une seule couleur) : (v398) jamais une couleur qui n'est pas
/// dans l'image (avant, une complémentaire : du jaune sur une image toute bleue) ; la
/// troisième, une autre bien différente des deux, si elle compte. Les couleurs d'avant
/// (`before`) comptent un peu plus (`STICK`).
fn choose(patches: &[Patch], before: Option<&Palette>) -> Option<Palette> {
    pick(
        patches.iter().map(|p| (light_of(p.lab), p.weight)),
        before,
        [SECOND_SHARE, THIRD_SHARE],
    )
}

/// (v454) Les couleurs d'une image sans couleur franche : les mêmes règles sur ses teintes
/// (`tones`, en lumières par `tone_light`), la deuxième et la troisième comptant dès
/// `TONE_SHARE` de la première. Le noir n'en est pas (`tones` le laisse de côté).
fn choose_tones(tones: &[Patch], before: Option<&Palette>) -> Option<Palette> {
    pick(
        tones.iter().map(|p| (tone_light(p.lab), p.weight)),
        before,
        [TONE_SHARE, TONE_SHARE],
    )
}

/// Les règles de `choose` sur des lumières et leurs poids (`lights`) ; la deuxième et la
/// troisième pèsent au moins `shares` de la première.
fn pick(
    lights: impl Iterator<Item = ([f32; 3], f32)>,
    before: Option<&Palette>,
    [second_share, third_share]: [f32; 2],
) -> Option<Palette> {
    /// Une lumière et son poids.
    type Light = ([f32; 3], f32);
    // Deux lumières trop proches n'en font qu'une (leurs poids s'ajoutent).
    let mut merged: Vec<Light> = Vec::new();
    for (l, weight) in lights {
        match merged.iter_mut().find(|(c, _)| gap(*c, l) < SAME) {
            Some(m) => m.1 += weight,
            None => merged.push((l, weight)),
        }
    }
    let lights: Vec<Light> = merged
        .into_iter()
        .map(|(c, w)| {
            let kept = before.is_some_and(|b| b.colors[..b.count].iter().any(|x| gap(*x, c) < 1.4 * SAME));
            (c, if kept { w * STICK } else { w })
        })
        .collect();
    let best = |ok: &dyn Fn(&Light) -> bool| {
        lights
            .iter()
            .filter(|l| ok(l))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .copied()
    };
    let (c1, w1) = best(&|_| true)?;
    let second = best(&|(c, w)| gap(*c, c1) >= DISTINCT && *w >= second_share * w1)
        .or_else(|| best(&|(c, w)| gap(*c, c1) >= NUANCE && *w >= second_share * w1));
    let c2 = second.map_or(c1, |l| l.0);
    let third = second.and_then(|_| {
        best(&|(c, w)| gap(*c, c1) >= DISTINCT && gap(*c, c2) >= DISTINCT && *w >= third_share * w1)
    });
    Some(match third {
        Some((c3, _)) => Palette {
            colors: [c1, c2, c3],
            count: 3,
        },
        None => Palette {
            colors: [c1, c2, c1],
            count: 2,
        },
    })
}

/// Les couleurs `new` dans l'ordre des anciennes `old` (une lyre ne change pas de couleur
/// parce que deux couleurs ont échangé leur rang) ; celles qui ont peu changé (moins de
/// `JUMP`) glissent vers les nouvelles, les autres changent d'un coup.
fn follow(old: Palette, new: Palette) -> Palette {
    const ORDERS: [[usize; 3]; 6] = [[0, 1, 2], [1, 0, 2], [0, 2, 1], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let orders = if new.count == 3 { &ORDERS[..] } else { &ORDERS[..2] };
    let shared = old.count.min(new.count);
    let cost = |o: &[usize; 3]| (0..shared).map(|i| gap(old.colors[i], new.colors[o[i]])).sum::<f32>();
    let order = orders
        .iter()
        .min_by(|a, b| cost(a).total_cmp(&cost(b)))
        .copied()
        .unwrap_or([0, 1, 2]);
    let mut colors = order.map(|i| new.colors[i]);
    for (c, was) in colors.iter_mut().zip(old.colors).take(shared) {
        if gap(was, *c) < JUMP {
            let mid = [0, 1, 2].map(|k| 0.5 * (was[k] + c[k]));
            let top = mid[0].max(mid[1]).max(mid[2]).max(1e-6);
            *c = mid.map(|v| v / top);
        }
    }
    if new.count < 3 {
        colors[2] = colors[0];
    }
    Palette {
        colors,
        count: new.count,
    }
}

/// (v398) Les couleurs automatiques d'un écran, au fil de sa vidéo : (v404) chaque nouvelle
/// image de sa page (`look`), le temps qui passe (`tick`, chaque image du jeu).
#[derive(Clone, Debug, Default)]
pub struct VideoColors {
    /// La dernière image regardée (son numéro).
    seen: Option<u64>,
    /// Les couleurs trouvées dans l'image d'avant (le départ de la suivante).
    seeds: Vec<[f32; 3]>,
    /// (v404) Le temps depuis le dernier regard (secondes).
    since: f32,
    /// Depuis combien de temps l'image est en noir et blanc (secondes).
    grey_for: f32,
    /// (v454) Depuis combien de temps l'image est sombre sans couleur franche (secondes) ; et si
    /// le journal l'a déjà dit pour cet écran (une fois).
    plain_for: f32,
    plain_logged: bool,
    /// (v404) La dernière image regardée est toute noire, depuis tant de secondes (elle le
    /// reste tant qu'aucune autre n'arrive : une image noire fixe).
    black: bool,
    black_for: f32,
    /// (v405) L'intensité des lyres d'après la clarté de la scène (`SCENE_MIN` … 1), suivie de
    /// près ; `None` : pas encore vue.
    scene: Option<f32>,
    palette: Option<Palette>,
}

impl VideoColors {
    /// Les couleurs du moment ; `None` : pas encore vues.
    pub fn palette(&self) -> Option<Palette> {
        self.palette
    }

    /// (v404) L'écran est tout noir (depuis `DARK_AFTER` au moins) : les lyres coupent leur
    /// lumière.
    pub fn dark(&self) -> bool {
        self.black && self.black_for >= DARK_AFTER - 1e-4
    }

    /// (v405) L'intensité des lyres d'après la clarté de la scène de la vidéo : `SCENE_MIN` dans
    /// une scène sombre, pleine dans une scène claire ; 1 tant qu'elle n'est pas vue.
    pub fn scene(&self) -> f32 {
        self.scene.unwrap_or(1.0)
    }

    /// (v404) Le temps passe (`dt`, chaque image du jeu).
    pub fn tick(&mut self, dt: f32) {
        self.since += dt;
        if self.black {
            self.black_for += dt;
        }
    }

    /// (v404) L'image numéro `version` n'a pas encore été regardée.
    pub fn fresh(&self, version: u64) -> bool {
        self.seen != Some(version)
    }

    /// Regarde la nouvelle image `pixels` (BGRA, `w` × `h`, numéro `version`) de la page,
    /// sa vidéo dans le rectangle `video` (de 0 à 1 ; `None` : toute la page). Une image noire
    /// (un fondu) garde les couleurs d'avant ; une image en noir et blanc donne du blanc après
    /// `GREY_AFTER` ; (v454) une image sombre sans couleur franche, ses teintes après
    /// `TONES_AFTER`.
    pub fn look(&mut self, version: u64, pixels: &[u8], (w, h): (u32, u32), video: Option<[f32; 4]>) {
        if !self.fresh(version) {
            return;
        }
        self.seen = Some(version);
        let dt = std::mem::take(&mut self.since);
        let Some(seen) = picture(pixels, w, h, video, &self.seeds) else {
            return;
        };
        // (v404) Toute noire : depuis quand (une image noire de plus ne remet rien à zéro).
        if seen.black != self.black {
            self.black = seen.black;
            self.black_for = 0.0;
        }
        // (v405) La clarté de la scène : l'intensité des lyres la suit de près.
        let t = ((seen.level - SCENE_DARK_L) / (SCENE_BRIGHT_L - SCENE_DARK_L)).clamp(0.0, 1.0);
        let target = SCENE_MIN + (1.0 - SCENE_MIN) * t;
        self.scene = Some(match self.scene {
            Some(now) => now + (target - now) * (1.0 - (-dt / SCENE_FOLLOW).exp()),
            None => target,
        });
        if seen.patches.is_empty() {
            self.grey_for = if seen.grey { self.grey_for + dt } else { 0.0 };
            if self.grey_for >= GREY_AFTER - 1e-4 {
                self.palette = Some(DEFAULT_PALETTE);
            }
            // (v454) Sombre sans couleur franche (ni en noir et blanc, ni toute noire : `tones`
            // est vide alors) : ses teintes, après `TONES_AFTER` ou s'il n'y a pas encore de
            // couleurs ; une image fixe les garde exactement.
            self.plain_for = if seen.tones.is_empty() {
                0.0
            } else {
                self.plain_for + dt
            };
            if !seen.tones.is_empty()
                && (self.palette.is_none() || self.plain_for >= TONES_AFTER - 1e-4)
            {
                if let Some(new) = choose_tones(&seen.tones, self.palette.as_ref()) {
                    let now = match self.palette {
                        Some(old) => follow(old, new),
                        None => new,
                    };
                    if !self.plain_logged {
                        self.plain_logged = true;
                        let hex: Vec<String> = now.colors[..now.count]
                            .iter()
                            .map(|c| {
                                let [r, g, b] = srgb8(*c);
                                format!("#{r:02x}{g:02x}{b:02x}")
                            })
                            .collect();
                        log::info!(
                            "couleurs auto : image sombre sans couleur franche (clarté {:.2}) — ses teintes en lumières : {} (dit une fois par écran)",
                            seen.level,
                            hex.join(", ")
                        );
                    }
                    self.palette = Some(now);
                }
            }
            return;
        }
        self.grey_for = 0.0;
        self.plain_for = 0.0;
        self.seeds = seen.patches.iter().map(|p| p.lab).collect();
        if let Some(new) = choose(&seen.patches, self.palette.as_ref()) {
            self.palette = Some(match self.palette {
                Some(old) => follow(old, new),
                None => new,
            });
        }
    }
}

/// Les couleurs d'une seule image, sans ce qui précède (pour les essais).
#[cfg(test)]
fn palette_of(pixels: &[u8], w: u32, h: u32) -> Option<Palette> {
    choose(&picture(pixels, w, h, None, &[])?.patches, None)
}

/// (v401) « La lyre doit faire des rayons comme un projecteur ; on peut régler les rayons
/// individuellement depuis l'interface de la lyre » (Viendax, 29 novembre, 15 h 50) : la
/// lumière d'une lyre, réglée sur sa page comme un projecteur de l'éditeur de lumières (les
/// onglets Base, Rayons, Ombres), sans sa couleur : celle de la lyre (sa couleur fixe, ou
/// celles de la vidéo), que la saturation et la valeur nuancent. Chaque lyre a les siens
/// (`World::machine_data`, en texte court) : enregistrés avec le monde (`machines.txt`),
/// partagés en ligne (`BuildMsg::MachinePut`, `Machine`), les mêmes pour tous. Une lyre sans
/// réglages a ceux-ci par défaut (`Default`) : rien n'est enregistré ni envoyé pour elle.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LyreLight {
    #[serde(rename = "i")]
    pub intensity: f32,
    /// Portée (blocs).
    #[serde(rename = "p")]
    pub range: f32,
    /// Angle du faisceau (degrés, angle total ; 360 : tout autour) et douceur de son bord.
    #[serde(rename = "a")]
    pub angle: f32,
    #[serde(rename = "e")]
    pub edge: f32,
    /// Boule de lumière à la lentille (rayon, blocs ; 0 : aucune) et fondu de ses bords.
    #[serde(rename = "b")]
    pub ball: f32,
    #[serde(rename = "bf")]
    pub ball_edge: f32,
    /// La couleur de la lyre, nuancée : sa saturation et sa valeur (0 … 1 ; 1 : telle quelle).
    #[serde(rename = "s")]
    pub saturation: f32,
    #[serde(rename = "v")]
    pub value: f32,
    /// Rayons volumétriques : allumés, force, densité, directivité, près de la source.
    #[serde(rename = "r")]
    pub volumetric: bool,
    #[serde(rename = "f")]
    pub beam: f32,
    #[serde(rename = "d")]
    pub density: f32,
    #[serde(rename = "di")]
    pub anisotropy: f32,
    #[serde(rename = "ps")]
    pub near_source: f32,
    /// Ombres, leur douceur (0 : réglage général), entités ou blocs seulement.
    #[serde(rename = "o")]
    pub shadows: bool,
    #[serde(rename = "od")]
    pub bulb: f32,
    #[serde(rename = "en")]
    pub entities_only: bool,
    #[serde(rename = "bl")]
    pub blocks_only: bool,
    /// (v419) L'angle de son faisceau suit l'intensité du son de la télé : celui réglé ici au
    /// plus fort, (v447) 1° au silence (`Opening`, `opened`). « Un bouton pour
    /// activer/désactiver que l'angle du faisceau varie selon l'intensité du son de la télé,
    /// angle maximum celui qui est réglé par le joueur » (Viendax, 30 novembre, 0 h 55).
    ///
    /// (v451) Il le suit **d'office** : ce réglage dit qu'il ne le suit pas (la case « Angle
    /// selon le son » de sa page, décochée). Jusque-là la case était décochée au départ
    /// (`sound_angle`, clé « sa ») : « on devrait clairement voir l'angle du faisceau varier en
    /// fonction de l'intensité […] corrige, une autre session y arrive pas » (Viendax,
    /// 5 décembre, 21 h 04), puis, de la case : « non je ne l'avais pas vu » (21 h 15). Aucune
    /// de ses dix lyres ne l'avait cochée : rien ne variait. Un « sa » faux dans des réglages
    /// d'avant ne dit donc rien de ce que voulait le joueur : il n'est plus lu. Il reste écrit
    /// pour les jeux d'avant (`to_data`).
    #[serde(rename = "af")]
    pub fixed_angle: bool,
    /// (v451) « Fais un curseur pour l'intensité de cette variation, vu que tu y es » (Viendax,
    /// 5 décembre, 21 h 34) ; « 1° à l'angle réglé, jusqu'à 100 % de l'angle réglé, et Intensité
    /// de la variation augmente l'angle minimum par rapport au réglé » (21 h 38) ; et, à ma
    /// question « curseur plus haut = angle minimum plus haut ? » : « oui » (22 h 46). L'angle
    /// minimum de son faisceau quand il suit le son, en part de l'angle réglé, de 0 à 1 (le
    /// curseur « Angle minimum » de sa page, sous la case) : 0, au départ, 1° ; 0,5, la moitié de
    /// l'angle réglé ; 1, l'angle réglé (il ne varie plus). Jamais sous 1°. Le plus grand angle
    /// reste toujours celui réglé.
    ///
    /// (v453) « Le curseur Angle, si angle du faisceau est à 52° : angle minimum à 0 % = (1 degré
    /// => 52 degrés). Jusqu'à 49 %, l'angle diminue quand le son est moins fort. Angle minimum à
    /// 50 % (= 100 % actuel) = (52 degrés = 52 degrés). Au-dessus de 51 %, c'est l'inverse :
    /// l'angle augmente quand le son est moins fort. Angle minimum à 100 % = (1 degré <=
    /// 52 degrés) » (Viendax, 6 décembre, 0 h 31). Le curseur va dans les deux sens
    /// (`sound_angle_ends`, `opened`) : de 0 à 0,5, celui de la v451 (0,5 ici = 1 là : l'angle
    /// réglé, fixe) ; de 0,5 à 1, l'inverse (l'angle réglé au calme, de plus en plus serré sur les
    /// coups ; à 1, jusqu'à 1°). 0 au départ. Clé « ab » ; celle de la v451, « am » (un seul
    /// sens), est lue à la moitié (`from_data`) : un réglage d'alors garde son effet.
    #[serde(rename = "ab")]
    pub min_angle: f32,
    /// (v453) « Un curseur en plus pour que les lyres aient un % par défaut à 50, pour que leurs
    /// mouvements de rotation soient plus ou moins grands » (Viendax, 6 décembre, 0 h 31) ;
    /// « Amplitude des mouvements augmente par rapport au volume du son (comme pour l'angle en
    /// fonction de l'intensité du son) ; le pourcentage choisi est le maximum » (1 h 02) ;
    /// « Amplitude des mouvements 75 % au départ » (1 h 05). La plus grande taille des
    /// mouvements de sa tête, de 0 à 1 (le curseur « Amplitude des mouvements » de sa page) :
    /// atteinte sur un son fort, rien au silence (`Opening::swing`). 0,5 : la taille d'avant ;
    /// 1 : deux fois plus grands (`MOVES_SIZE_MAX`) ; 0 : la tête ne bouge plus (au milieu de sa
    /// figure ; un programme « … sync » : sur le point commun). 0,75 au départ. Dans les butées
    /// de la tête (`moves_size`, `sized_pose`).
    #[serde(rename = "mv")]
    pub moves: f32,
}

impl Default for LyreLight {
    /// Un projecteur serré comme le faisceau d'avant (11°, bord de 5°), d'intensité 6, à
    /// 40 blocs, avec ses rayons (ceux d'un projecteur : jusqu'au bout de sa portée), sans
    /// ombre.
    fn default() -> Self {
        Self {
            intensity: 6.0,
            range: LYRE_REACH,
            angle: 11.0,
            edge: 5.0,
            ball: 0.0,
            ball_edge: 0.0,
            saturation: 1.0,
            value: 1.0,
            volumetric: true,
            beam: 1.0,
            density: 0.05,
            anisotropy: 0.4,
            near_source: 0.0,
            shadows: false,
            bulb: 0.0,
            entities_only: false,
            blocks_only: false,
            fixed_angle: false,
            min_angle: 0.0,
            moves: MOVES_DEFAULT,
        }
    }
}

impl LyreLight {
    /// Ses réglages ramenés dans les bornes de ceux d'une lumière de l'éditeur.
    pub fn sanitize(&mut self) {
        let mut l = self.to_placed();
        l.sanitize();
        let keep = *self;
        *self = Self::from_placed(&l, &keep);
        let f = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        self.saturation = f(keep.saturation, 1.0);
        self.value = f(keep.value, 1.0);
        self.min_angle = f(keep.min_angle, 0.0);
        self.moves = f(keep.moves, MOVES_DEFAULT);
    }

    /// Ses réglages lus du texte d'une machine (`World::machine_data`) ; illisibles : `None`.
    pub fn from_data(data: &[u8]) -> Option<Self> {
        let text: serde_json::Value = serde_json::from_slice(data).ok()?;
        let mut l = <Self as serde::Deserialize>::deserialize(&text).ok()?;
        // (v453) L'angle minimum de la v451 (clé « am », dans un seul sens, de 0 à 1) : la
        // première moitié du curseur d'aujourd'hui, au même effet.
        if text.get("ab").is_none() {
            if let Some(am) = text.get("am").and_then(serde_json::Value::as_f64) {
                l.min_angle = am.clamp(0.0, 1.0) as f32 / 2.0;
            }
        }
        l.sanitize();
        Some(l)
    }

    /// Son texte (court, sur une ligne) ; vide pour les réglages par défaut.
    ///
    /// (v451) À la fin, pour les jeux d'avant (v419 à v450) : leur clé « sa », vraie quand
    /// l'angle suit le son. Eux ne lisent ni « af » ni « am » ; ce jeu-ci ne lit plus « sa »
    /// (`fixed_angle`). Chez eux, une lyre réglée ici suit donc le son ou non comme ici (de 1° à
    /// l'angle réglé : ils n'ont pas l'angle minimum). (v453) Ni « ab » ni « mv » : ni le sens
    /// inverse, ni l'amplitude des mouvements.
    pub fn to_data(self) -> Vec<u8> {
        if self == Self::default() {
            return Vec::new();
        }
        #[derive(serde::Serialize)]
        struct Text {
            #[serde(flatten)]
            now: LyreLight,
            sa: bool,
        }
        let text = Text {
            now: self,
            sa: !self.fixed_angle && (self.min_angle - 0.5).abs() > 1e-3,
        };
        serde_json::to_vec(&text).unwrap_or_default()
    }

    /// En lumière de l'éditeur, pour son panneau : un projecteur (ou une lumière ponctuelle à
    /// 360°) dont la couleur ne dit que la saturation et la valeur (sa teinte ne compte pas).
    pub fn to_placed(self) -> crate::lights::PlacedLight {
        use crate::lights::{Kind, PlacedLight};
        let mut l = PlacedLight {
            name: "Lyre".into(),
            color: crate::light_editor::hsv_to_rgb(0.0, self.saturation, self.value),
            intensity: self.intensity,
            volumetric: self.volumetric,
            beam: self.beam,
            density: self.density,
            anisotropy: self.anisotropy,
            beam_fade: Some(self.near_source),
            shadows: self.shadows,
            bulb: self.bulb,
            entities_only: self.entities_only,
            blocks_only: self.blocks_only,
            ball: self.ball,
            ball_edge: self.ball_edge,
            edge: self.edge,
            ..PlacedLight::default()
        };
        if self.angle > crate::lights::ANGLE_MAX + 0.5 {
            l.kind = Kind::Point;
        } else {
            l.kind = Kind::Spot;
            l.angle = self.angle;
        }
        l.set_reach(self.range);
        l
    }

    /// Ses réglages d'après le panneau (`to_placed` modifié) ; `before` : ceux d'avant (une
    /// valeur nulle ne dit plus la saturation : elle est gardée).
    pub fn from_placed(l: &crate::lights::PlacedLight, before: &Self) -> Self {
        let (_, s, v) = crate::light_editor::rgb_to_hsv(l.color);
        Self {
            intensity: l.intensity,
            range: l.reach(),
            angle: l.beam_angle(),
            edge: l.edge,
            ball: l.ball,
            ball_edge: l.ball_edge,
            saturation: if v < 0.004 { before.saturation } else { s },
            value: v,
            volumetric: l.volumetric,
            beam: l.beam,
            density: l.density,
            anisotropy: l.anisotropy,
            near_source: l.beam_fade_shown(),
            shadows: l.shadows,
            bulb: l.bulb,
            entities_only: l.entities_only,
            blocks_only: l.blocks_only,
            // (v419) Pas dans le panneau de l'éditeur : ceux d'avant.
            fixed_angle: before.fixed_angle,
            min_angle: before.min_angle,
            moves: before.moves,
        }
    }

    /// (v419) Cette lumière, son faisceau ouvert à la part `open` de son angle (et de la douceur
    /// de son bord) : celle d'une lyre dont l'angle suit le son (`fixed_angle`). (v447) De 1°
    /// (`SOUND_ANGLE_MIN_DEG`, `open` à 0) à l'angle réglé (`open` à 1) ; le bord dans la même
    /// proportion. Une lumière tout autour (au-delà de l'angle le plus grand) ne change pas.
    /// (v451) Le plus serré est son angle minimum (`min_angle`) : 1° au départ. (v453) Au calme
    /// et au plus fort, les deux bouts de `sound_angle_ends` : de 1° à l'angle réglé au départ,
    /// l'inverse dans la seconde moitié du curseur (pour 30°, à 0,75 : 30° au calme, 15° au plus
    /// fort).
    pub fn opened(self, open: f32) -> Self {
        if self.angle > crate::lights::ANGLE_MAX + 0.5 {
            return self;
        }
        let (calm, loud) = sound_angle_ends(self.angle, self.min_angle);
        let angle = calm + (loud - calm) * open.clamp(0.0, 1.0);
        let k = if self.angle > 0.0 { angle / self.angle } else { 1.0 };
        Self {
            angle,
            edge: self.edge * k,
            ..self
        }
    }

    /// (v451) Ce que sa page règle en plus d'une lumière de l'éditeur : la case « Angle selon le
    /// son », le curseur « Angle minimum » et (v453) « Amplitude des mouvements »
    /// (`light_editor::LyreExtra`).
    pub fn extra(&self) -> crate::light_editor::LyreExtra {
        crate::light_editor::LyreExtra {
            follow: !self.fixed_angle,
            min_angle: self.min_angle,
            moves: self.moves,
        }
    }

    /// (v451) Ces réglages, d'après sa page.
    pub fn set_extra(&mut self, x: crate::light_editor::LyreExtra) {
        let f = |v: f32, d: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { d };
        self.fixed_angle = !x.follow;
        self.min_angle = f(x.min_angle, 0.0);
        self.moves = f(x.moves, MOVES_DEFAULT);
    }

    /// La couleur `c` (sRGB) de la lyre, nuancée par sa saturation et sa valeur.
    pub fn tint(&self, c: [f32; 3]) -> [f32; 3] {
        let [h, s, v] = hsv(c);
        rgb_of(h, s * self.saturation, v * self.value)
    }

    /// (v411) Le projecteur de l'éditeur qu'est la lyre à cet instant : celui que règle sa page
    /// (`to_placed`), à sa lentille `from`, tourné vers `dir` (sa tête), de sa couleur `srgb`
    /// (celle de la lyre, nuancée : `tint`), d'intensité celle de sa page × `dim` (la musique et
    /// la clarté de la scène, de 0 à 1). Sa lumière (`PlacedLight::to_dyn`), ses rayons et sa
    /// boule de lumière (`PlacedLight::ball`) sont faits par le code des projecteurs posés dans
    /// l'éditeur, rien d'autre : « ça doit être le même code par conception, si un changement
    /// est apporté à l'un ça impacte l'autre » (Viendax, 29 novembre, 22 h 58 ; « le même code
    /// qu'un projecteur classique pour la lumière au sol », 22 h 41 ; « son interface ne change
    /// pas », 22 h 50). Essai : `a_lyre_is_an_editor_projector_by_design`.
    ///
    /// Avant (v401), sa lumière était faite à part : sans ombres, sa portée s'arrêtait au
    /// premier bloc plein dans l'axe, et sa tache au sol était coupée d'un bord droit, à moitié
    /// éteinte (« c'est censé être rond »). Comme un projecteur sans ombres, elle va maintenant
    /// jusqu'à sa portée, à travers les murs ; avec « Ombres », elle s'arrête aux blocs.
    pub fn projector(
        &self,
        id: u64,
        from: Vec3,
        dir: Vec3,
        srgb: [f32; 3],
        dim: f32,
    ) -> crate::lights::PlacedLight {
        let mut p = self.to_placed();
        p.id = id;
        let at = from + dir * 0.05;
        p.position = at.to_array().map(f64::from);
        p.direction = dir.to_array();
        p.color = srgb;
        p.intensity = self.intensity * dim;
        p
    }
}

/// (v416) Les réglages d'un laser, sur sa page : son intensité. « Un réglage pour l'intensité
/// du laser dans l'interface de la machine » (Viendax, 29 novembre, 23 h 23). Gardés comme
/// ceux d'une lyre (`World::machine_data`, en texte court : enregistrés avec le monde, avec la
/// carte, partagés en ligne) ; rien pour ceux par défaut. (v419) Ceux d'un stroboscope aussi,
/// le même code : « ajoute un curseur d'intensité au stroboscope » (30 novembre, 0 h 48).
///
/// (v423) Leurs bornes et leur valeur par défaut dépendent de la machine (`max_for`,
/// `default_for`) : un laser de 0 à 100 %, 20 % par défaut ; un stroboscope de 0 à 300 %, 100 %
/// par défaut. Un texte sans intensité : celle par défaut de la machine.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct IntensitySettings {
    /// Intensité, de 0 à `max_for` de la machine. Un laser : celle de ses traits et de leurs
    /// taches (1 : la v418). Un stroboscope : celle de ses éclats et la distance où porte leur
    /// lumière (`strobe_light`, 1 : la v418).
    #[serde(rename = "i")]
    pub intensity: f32,
}

impl IntensitySettings {
    /// (v423) Ceux d'une machine de cette sorte sans réglages.
    pub fn default_for(kind: MachineKind) -> Self {
        let intensity = match kind {
            MachineKind::Laser => LASER_INTENSITY_DEFAULT,
            _ => 1.0,
        };
        Self { intensity }
    }

    /// (v423) L'intensité la plus haute d'une machine de cette sorte.
    pub fn max_for(kind: MachineKind) -> f32 {
        match kind {
            MachineKind::Laser => LASER_INTENSITY_MAX,
            _ => STROBE_INTENSITY_MAX,
        }
    }

    /// Ramenés dans les bornes d'une machine de cette sorte.
    pub fn sanitize(&mut self, kind: MachineKind) {
        self.intensity = if self.intensity.is_finite() {
            self.intensity.clamp(0.0, Self::max_for(kind))
        } else {
            Self::default_for(kind).intensity
        };
    }

    /// Lus du texte d'une machine de cette sorte (`World::machine_data`) ; illisibles : `None`.
    pub fn from_data(data: &[u8], kind: MachineKind) -> Option<Self> {
        #[derive(serde::Deserialize)]
        struct Text {
            #[serde(rename = "i")]
            i: Option<f32>,
        }
        let t: Text = serde_json::from_slice(data).ok()?;
        let mut l = Self {
            intensity: t.i.unwrap_or(Self::default_for(kind).intensity),
        };
        l.sanitize(kind);
        Some(l)
    }

    /// Son texte (court, sur une ligne) ; vide pour ceux par défaut de la machine.
    pub fn to_data(self, kind: MachineKind) -> Vec<u8> {
        if self == Self::default_for(kind) {
            return Vec::new();
        }
        serde_json::to_vec(&self).unwrap_or_default()
    }
}

/// (v416) Les réglages du laser (v419 : ou du stroboscope) en `pos` : ceux de son texte, relu
/// seulement quand il change ; sans texte (ou illisible), ceux par défaut.
fn intensity_of(
    cache: &mut HashMap<[i32; 3], (Vec<u8>, IntensitySettings)>,
    world: &World,
    pos: [i32; 3],
    kind: MachineKind,
) -> IntensitySettings {
    let data = world.machine_data(pos).unwrap_or(&[]);
    match cache.get(&pos) {
        Some((d, l)) if d.as_slice() == data => *l,
        _ => {
            let l = IntensitySettings::from_data(data, kind)
                .unwrap_or_else(|| IntensitySettings::default_for(kind));
            cache.insert(pos, (data.to_vec(), l));
            l
        }
    }
}

/// (v416) Le son de la vidéo est-il faible ? Plus rien d'entendu, ou ses trois bandes sous
/// `LASER_QUIET`.
fn quiet(sound: Option<Sound>) -> bool {
    sound.is_none_or(|s| s.bass.max(s.mid).max(s.treble) < LASER_QUIET)
}

/// Les couleurs d'une machine à cet instant (sRGB) et combien elle en a : sa couleur fixe ;
/// en automatique, celles de la vidéo (`palette`, sinon `DEFAULT_PALETTE`) ; l'arc-en-ciel
/// avance d'un cran à chaque temps fort.
pub fn colors(m: Machine, palette: Option<Palette>, sound: &Sound) -> Palette {
    match m.color {
        0 => palette.unwrap_or(DEFAULT_PALETTE),
        c @ 1..=7 => {
            let c = FIXED[usize::from(c) - 1];
            Palette {
                colors: [c; 3],
                count: 1,
            }
        }
        _ => {
            let h = sound.beats as f32 * 0.118;
            Palette {
                colors: [rgb_of(h, 1.0, 1.0), rgb_of(h + 1.0 / 3.0, 1.0, 1.0), rgb_of(h + 2.0 / 3.0, 1.0, 1.0)],
                count: 3,
            }
        }
    }
}

fn lin(c: [f32; 3]) -> [f32; 3] {
    c.map(|v| v.clamp(0.0, 1.0).powf(2.2))
}

fn srgb8(c: [f32; 3]) -> [u8; 3] {
    c.map(|v| (v.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Un tirage de 0 à 1 d'après des entiers (le même partout pour les mêmes).
fn dice(a: u32, b: u32) -> f32 {
    let mut x = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b) ^ 0x2545_f491;
    x ^= x >> 15;
    x = x.wrapping_mul(0x2c1b_3c6d);
    x ^= x >> 12;
    x = x.wrapping_mul(0x297a_2d39);
    x ^= x >> 15;
    (x >> 8) as f32 / (1u32 << 24) as f32
}

/// Le numéro d'une machine d'après sa place (pour que deux voisines ne fassent pas le même
/// geste au même instant).
pub(crate) fn seed_of(pos: [i32; 3]) -> u32 {
    (pos[0] as u32).wrapping_mul(73_856_093)
        ^ (pos[1] as u32).wrapping_mul(19_349_663)
        ^ (pos[2] as u32).wrapping_mul(83_492_791)
}

// (v447) Les programmes de la lyre, par numéro (`LYRE_PROGRAMS`).
const L_SWEEP: u8 = 1;
const L_CIRCLES: u8 = 2;
const L_EIGHT: u8 = 3;
const L_JUMPS: u8 = 4;
const L_FIXED: u8 = 5;
const L_DIAMOND: u8 = 6;
const L_SQUARE: u8 = 7;
const L_CORNERS: u8 = 8;
const L_LEAF: u8 = 9;
const L_LISSAJOUS: u8 = 10;
const L_LINE: u8 = 11;
const L_SAW: u8 = 12;
const L_WAVE: u8 = 13;
const L_ROSETTE: u8 = 14;
const S_AUTO: u8 = 15;
const S_FIXED: u8 = 16;
const S_CIRCLE: u8 = 17;
const S_EIGHT: u8 = 18;
const S_DIAMOND: u8 = 19;
const S_SQUARE: u8 = 20;
const S_LINE: u8 = 21;
const S_LISSAJOUS: u8 = 22;
const S_JUMPS: u8 = 23;
const S_FAN: u8 = 24;
const S_CROSS: u8 = 25;

/// (v447) Les figures que fait tour à tour « Auto sync » (toutes les lyres la même, au même
/// instant).
const SYNC_TOUR: [u8; 8] = [S_CIRCLE, S_EIGHT, S_FAN, S_DIAMOND, S_LINE, S_CROSS, S_LISSAJOUS, S_SQUARE];

/// Le programme qui tourne : celui choisi ; « Auto » (0, lyre et laser) en change toutes les
/// 16 temps forts, parmi les quatre figures (1 à 4). (v447) « Auto sync » (lyre) : toutes les
/// 16 temps forts, la figure suivante de `SYNC_TOUR`, la même pour toutes les lyres.
fn program(m: Machine, sound: &Sound, seed: u32) -> u8 {
    match (m.kind, m.preset) {
        (MachineKind::Strobe, p) => p,
        (_, 0) => 1 + ((sound.beats / 16).wrapping_add(seed % 4) % 4) as u8,
        (MachineKind::Lyre, S_AUTO) => SYNC_TOUR[(sound.beats / 16) as usize % SYNC_TOUR.len()],
        (_, p) => p,
    }
}

/// (v447) Le programme « … sync » sans point commun (aucune télé à portée) : la figure qui lui
/// ressemble, autour du devant de la lyre.
fn unsynced(prog: u8) -> u8 {
    match prog {
        S_FIXED => L_FIXED,
        S_CIRCLE => L_CIRCLES,
        S_EIGHT => L_EIGHT,
        S_DIAMOND => L_DIAMOND,
        S_SQUARE => L_SQUARE,
        S_LINE => L_LINE,
        S_LISSAJOUS => L_LISSAJOUS,
        S_JUMPS => L_JUMPS,
        S_FAN => L_SWEEP,
        S_CROSS => L_WAVE,
        p => p,
    }
}

/// La phase d'une figure sans musique : elle avance avec l'heure commune, au tempo tranquille
/// (un tour tous les 8 temps), décalée d'une machine à l'autre ; la même chez tous les joueurs.
pub(crate) fn idle_phase(clock: f64, seed: u32) -> f32 {
    let turns = clock * f64::from(IDLE_BPM) / 60.0 / 8.0;
    (turns.fract() as f32 + dice(seed, 7)).fract() * TAU
}

/// De combien la phase d'une figure avance par seconde au tempo `bpm` (un tour tous les 8
/// temps).
pub(crate) fn phase_speed(bpm: f32) -> f32 {
    bpm.clamp(50.0, 230.0) / 60.0 / 8.0 * TAU
}

/// (v447) Les figures, en x (de gauche à droite) et y (de bas en haut ; sur le sol : de la télé
/// vers le fond), de −1 à 1, à la phase `t` (un tour : 2π). Celles des effets de mouvement de
/// QLC+ (EFX, licence Apache 2.0), refaites ici : cercle (x = cos(t + π/2), y = cos t), huit
/// (x = cos(2t + π/2)), ligne (x = y = cos t : plus vite au milieu, plus lente aux bouts),
/// losange (des cubes de cosinus : ses côtés creusés), feuille (x = cos⁵(t + π/2)), Lissajous
/// (fréquences 3 et 2, déphasées d'un quart) et le carré, parcouru à vitesse égale.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Figure {
    Circle,
    Eight,
    Line,
    Diamond,
    Square,
    Leaf,
    Lissajous,
}

fn figure(f: Figure, t: f32) -> (f32, f32) {
    match f {
        Figure::Circle => ((t + FRAC_PI_2).cos(), t.cos()),
        Figure::Eight => ((2.0 * t + FRAC_PI_2).cos(), t.cos()),
        Figure::Line => (t.cos(), t.cos()),
        Figure::Diamond => ((t - FRAC_PI_2).cos().powi(3), t.cos().powi(3)),
        Figure::Square => {
            let u = (t / TAU).rem_euclid(1.0) * 4.0;
            let k = u.fract() * 2.0 - 1.0;
            match u as u32 {
                0 => (k, -1.0),
                1 => (1.0, k),
                2 => (-k, 1.0),
                _ => (-1.0, -k),
            }
        }
        Figure::Leaf => ((t + FRAC_PI_2).cos().powi(5), t.cos()),
        Figure::Lissajous => ((3.0 * t).cos(), (2.0 * t - FRAC_PI_2).cos()),
    }
}

/// (v447) Une figure en (pan, tilt) devant la lyre : `PAN_SPAN` de part et d'autre, `TILT_SPAN`
/// autour de `TILT_MID` (comme Cercles).
const PAN_SPAN: f32 = 0.9;
const TILT_MID: f32 = 0.8;
const TILT_SPAN: f32 = 0.4;

fn pose((x, y): (f32, f32)) -> (f32, f32) {
    (PAN_SPAN * x, TILT_MID + TILT_SPAN * y)
}

/// (v447) Ce qui mène la tête d'une lyre à un instant : la phase de sa figure (`own`, un tour :
/// 2π, décalée d'une lyre à l'autre), la phase commune (`common` : la même pour toutes les lyres
/// qui suivent la même télé), le décalage de Vague (`along`, d'après sa place) et l'heure commune.
#[derive(Clone, Copy, Debug, Default)]
pub struct Moment {
    pub own: f32,
    pub common: f32,
    pub along: f32,
    pub clock: f64,
}

/// (v447) Le décalage de phase de Vague pour une lyre en `pos` : d'une case à la voisine (en x
/// ou en z), un quatorzième de tour ; la même vague passe d'un bout de la rangée à l'autre
/// (l'ordre « l'une après l'autre » de QLC+, le décalage dans le temps de xLights).
fn along_of(pos: [i32; 3]) -> f32 {
    (pos[0] + pos[2]).rem_euclid(14) as f32 * TAU / 14.0
}

/// Où la lyre veut pointer, à la phase `p` de sa figure : (pan, tilt) en radians (tilt 0 : la
/// tête droite, vers le haut de la machine ; positif : vers son devant), et sa force (0 … 1).
/// (v447) Un programme « … sync » sans point commun : la figure qui lui ressemble. (Le jeu passe
/// par `lyre_pose`, avec la phase commune et la place de la lyre.)
#[cfg(test)]
fn lyre_aim(m: Machine, p: f32, sound: &Sound, seed: u32) -> (f32, f32, f32) {
    let prog = unsynced(program(m, sound, seed));
    lyre_pose(prog, Moment { own: p, common: p, ..Default::default() }, sound, seed)
}

/// (v447) La pose et la force que demande le programme `prog` (déjà choisi : pas « Auto », pas
/// « … sync »), au moment `t`.
fn lyre_pose(prog: u8, t: Moment, sound: &Sound, seed: u32) -> (f32, f32, f32) {
    let p = t.own;
    let dim = 0.55 + 0.45 * sound.beat.max(sound.bass * 0.6);
    let jumpy = 0.35 + 0.65 * sound.beat;
    match prog {
        // Balayage : de gauche à droite devant elle.
        L_SWEEP => (1.05 * p.sin(), 0.9, dim),
        // Cercles : le faisceau décrit un rond devant elle (sa tête ne fait pas de tours
        // sans fin : comme la vraie, elle a des butées).
        L_CIRCLES => (0.8 * p.sin(), 0.85 + 0.45 * p.cos(), dim),
        // Huit.
        L_EIGHT => (1.2 * p.sin(), 0.65 + 0.35 * (2.0 * p).sin(), dim),
        // Saccades : à chaque temps fort, un autre endroit.
        L_JUMPS => {
            let k = sound.beats;
            (
                (dice(seed, k) - 0.5) * 2.0 * 2.6,
                0.25 + 1.3 * dice(seed ^ 0x5bd1, k),
                jumpy,
            )
        }
        // (v447) Les figures de QLC+.
        L_DIAMOND => with(pose(figure(Figure::Diamond, p)), dim),
        L_SQUARE => with(pose(figure(Figure::Square, p)), dim),
        // Coins : d'un coin du carré au suivant à chaque temps fort (le carré saccadé de QLC+,
        // au rythme).
        L_CORNERS => {
            const CORNERS: [(f32, f32); 4] = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
            let k = sound.beats.wrapping_add(seed % 4) % 4;
            with(pose(CORNERS[k as usize]), jumpy)
        }
        L_LEAF => with(pose(figure(Figure::Leaf, p)), dim),
        L_LISSAJOUS => with(pose(figure(Figure::Lissajous, p)), dim),
        L_LINE => with(pose(figure(Figure::Line, p)), dim),
        // Dents de scie : la ligne de QLC+ « dans un seul sens, à vitesse égale » ; au bout, la
        // tête revient d'un coup (à sa vitesse).
        L_SAW => {
            let k = (p / TAU).rem_euclid(1.0) * 2.0 - 1.0;
            with(pose((k, k)), dim)
        }
        // Vague : toutes les lyres font le même mouvement, chacune un peu après sa voisine
        // (l'ordre « l'une après l'autre » de QLC+) : une vague qui passe le long de la rangée.
        L_WAVE => {
            let w = t.common + t.along;
            (0.35 * w.cos(), TILT_MID + 0.5 * w.sin(), dim)
        }
        // Rosace : un huit qui tourne lentement sur lui-même (le motif tourné de xLights), un
        // tour en 24 secondes.
        L_ROSETTE => {
            let (x, y) = figure(Figure::Eight, p);
            let a = (t.clock / 24.0).fract() as f32 * TAU;
            let (sin, cos) = a.sin_cos();
            with(pose((x * cos - y * sin, x * sin + y * cos)), dim)
        }
        // Fixe : devant elle, à 45°.
        _ => (0.0, FRAC_PI_2 / 2.0, 0.85),
    }
}

fn with((pan, tilt): (f32, f32), dim: f32) -> (f32, f32, f32) {
    (pan, tilt, dim)
}

/// (v453) L'amplitude des mouvements d'une lyre au plus haut de son curseur (100 %) : tant de
/// fois ceux d'avant (50 %, une fois ; 0 %, plus rien), sur un son fort.
const MOVES_SIZE_MAX: f32 = 2.0;
/// (v453) Son curseur au départ : 75 % (« Amplitude des mouvements 75 % au départ », Viendax,
/// 6 décembre, 1 h 05) ; sur un son fort, une fois et demie ceux d'avant.
pub const MOVES_DEFAULT: f32 = 0.75;

/// (v453) De combien ses mouvements sont grandis sur un son fort (`LyreLight::moves`, de 0 à 1) :
/// 0 à 0, 1 à 0,5 (ceux d'avant), `MOVES_SIZE_MAX` à 1. Le son la multiplie (`Opening::swing`).
fn moves_size(moves: f32) -> f32 {
    MOVES_SIZE_MAX * moves.clamp(0.0, 1.0)
}

/// (v453) Le milieu de la figure du programme `prog` (déjà choisi : pas « Auto », pas « … sync »)
/// en (pan, tilt) : là où la tête reste quand ses mouvements sont à 0 %, et d'où ils grandissent
/// (`sized_pose`). Celui de chaque figure de `lyre_pose` (vérifié par l'essai
/// `the_moves_of_a_lyre_are_as_large_as_its_page_says`) ; Fixe : sa pose.
fn figure_middle(prog: u8) -> (f32, f32) {
    match prog {
        L_SWEEP | L_JUMPS => (0.0, 0.9),
        L_CIRCLES => (0.0, 0.85),
        L_EIGHT => (0.0, 0.65),
        L_DIAMOND | L_SQUARE | L_CORNERS | L_LEAF | L_LISSAJOUS | L_LINE | L_SAW | L_WAVE
        | L_ROSETTE => (0.0, TILT_MID),
        _ => (0.0, FRAC_PI_2 / 2.0),
    }
}

/// (v455) « Les autres programmes […] : changer de centre au hasard à chaque temps fort, plus
/// loin quand l'amplitude est plus haute » (Viendax, 6 décembre, 3 h 34) : le centre de la figure
/// d'une lyre qui n'est pas « … sync » s'écarte au hasard, un autre écart à chaque temps fort,
/// d'au plus tant (radians, en pan comme en tilt, de part et d'autre) à 100 % : à peu près la
/// surface de 16 blocs des « … sync » (`SYNC_SPREAD`) vue à 16 blocs.
const CENTER_SPREAD: f32 = 0.5;

/// (v455) L'écart (pan, tilt) du centre de la figure d'une lyre de numéro `seed` (`seed_of`), au
/// temps fort `beats` de la musique, pour l'amplitude de ses mouvements `moves` (0 … 1).
fn center_shift(seed: u32, beats: u32, moves: f32) -> (f32, f32) {
    let size = CENTER_SPREAD * moves.clamp(0.0, 1.0);
    (
        (dice(seed ^ 0x6c1, beats) * 2.0 - 1.0) * size,
        (dice(seed ^ 0x6c2, beats) * 2.0 - 1.0) * size,
    )
}

/// (v453) La pose (pan, tilt) de la figure de `prog`, ses mouvements grandis de `size` autour de
/// son milieu (`figure_middle`), dans les butées de la tête.
fn sized_pose(prog: u8, (pan, tilt): (f32, f32), size: f32) -> (f32, f32) {
    let (mid_pan, mid_tilt) = figure_middle(prog);
    (
        (mid_pan + size * (pan - mid_pan)).clamp(-PAN_LIMIT, PAN_LIMIT),
        (mid_tilt + size * (tilt - mid_tilt)).clamp(-TILT_LIMIT, TILT_LIMIT),
    )
}

/// (v447) « Je veux un mode synchronisé aussi : toutes les lyres doivent pouvoir avoir le même
/// point de référence, qui sera donc le bloc à 16 blocs devant la télé, en bas » (Viendax,
/// 5 décembre, 15 h 11). Le point commun des programmes « … sync » des lyres qui suivent une
/// télé : le milieu du dessus du bloc du sol à `SYNC_AHEAD` blocs devant elle
/// (`session::sync_ref`) ; à plat, la droite de la télé (vue de devant) et la direction où elle
/// regarde ; `seed` : un numéro tiré du point (les Saccades sync de toutes les lyres).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyncRef {
    pub point: Vec3,
    pub right: Vec3,
    pub front: Vec3,
    pub seed: u32,
}

/// (v447) « Le bloc à 16 blocs devant la télé. »
pub const SYNC_AHEAD: f32 = 16.0;
/// (v447) Les figures « … sync » sur le sol autour du point commun : tant de blocs de part et
/// d'autre (en travers de la télé), tant vers elle et vers le fond ; Éventail et Croix : chaque
/// lyre au plus à tant du point, en travers.
const SYNC_ACROSS: f32 = 4.0;
const SYNC_DEPTH: f32 = 3.0;
const SYNC_FAN: f32 = 10.0;
/// (v455) « L'amplitude des mouvements fait que, quand elle augmente, le point de référence n'est
/// plus un bloc précis mais peut aller jusqu'à 16 blocs à 100 % (à 0 %, 1 bloc, comme
/// maintenant), vers la droite, la gauche et la hauteur ; chaque machine a son point de
/// référence, choisi au hasard sur la surface possible » (Viendax, 6 décembre, 3 h 24) ; « 16
/// blocs en tout », ce point suivant le son (« les deux » : à chaque lyre le sien, vers lequel
/// elle part avec le son), et la figure grandit aussi (3 h 33). La taille de cette surface à
/// 100 %, en blocs, en travers de la télé comme en hauteur.
const SYNC_SPREAD: f32 = 16.0;

/// (v455) Le point à elle d'une lyre « … sync » de numéro `seed` (`seed_of`, d'après sa place),
/// au temps fort `beats` de la musique, pour l'amplitude de ses mouvements `moves` (0 … 1) : tiré
/// au hasard, un autre à chaque temps fort (« il change de point de référence au hasard aussi,
/// fais que le hasard dépende de la musique », 3 h 32), sur une surface debout face à la télé,
/// autour du point commun, de `SYNC_SPREAD × moves` blocs de large (la moitié de chaque côté) et
/// de haut (depuis le sol). À 0 %, le point commun.
fn sync_own_point(r: &SyncRef, seed: u32, beats: u32, moves: f32) -> Vec3 {
    let size = SYNC_SPREAD * moves.clamp(0.0, 1.0);
    let (across, up) = (dice(seed ^ 0x5f1, beats), dice(seed ^ 0x5f2, beats));
    r.point + r.right * ((across - 0.5) * size) + Vec3::Y * (up * size)
}

/// (v447) Un programme « … sync » ?
fn sync_prog(prog: u8) -> bool {
    prog >= FIRST_SYNC
}

/// (v447) Où vise une lyre en `at` du programme « … sync » `prog` (déjà choisi : pas « Auto
/// sync ») : le point commun, ou autour de lui sur le sol, la figure, à la phase commune
/// (`common`) : toutes les lyres qui suivent la même télé visent le même endroit au même
/// instant. Éventail et Croix : chacune d'après sa place en travers de la télé (l'éventail en
/// pan de xLights) : l'éventail s'ouvre et se referme sur le point, les faisceaux de la Croix se
/// croisent au-dessus de lui.
fn sync_target(prog: u8, r: &SyncRef, common: f32, sound: &Sound, at: Vec3) -> Vec3 {
    let floor = |(x, y): (f32, f32)| r.point + r.right * (SYNC_ACROSS * x) + r.front * (SYNC_DEPTH * y);
    let side = (at - r.point).dot(r.right);
    match prog {
        S_CIRCLE => floor(figure(Figure::Circle, common)),
        S_EIGHT => floor(figure(Figure::Eight, common)),
        S_DIAMOND => floor(figure(Figure::Diamond, common)),
        S_SQUARE => floor(figure(Figure::Square, common)),
        S_LINE => floor((common.cos(), 0.0)),
        S_LISSAJOUS => floor(figure(Figure::Lissajous, common)),
        S_JUMPS => {
            let k = sound.beats;
            floor((dice(r.seed, k) * 2.0 - 1.0, dice(r.seed ^ 0x5bd1, k) * 2.0 - 1.0))
        }
        S_FAN => r.point + r.right * (side * (0.5 - 0.5 * common.cos())).clamp(-SYNC_FAN, SYNC_FAN),
        S_CROSS => r.point - r.right * (side * (0.65 + 0.35 * common.sin())).clamp(-SYNC_FAN, SYNC_FAN),
        _ => r.point,
    }
}

/// (v447) La force d'une lyre d'un programme « … sync ».
fn sync_dim(prog: u8, sound: &Sound) -> f32 {
    match prog {
        S_FIXED => 0.85,
        S_JUMPS => 0.35 + 0.65 * sound.beat,
        _ => 0.55 + 0.45 * sound.beat.max(sound.bass * 0.6),
    }
}

/// (v447) Les butées de la tête d'une lyre : pan de ±270° (540° de course), tilt de ±135°.
const PAN_LIMIT: f32 = 1.5 * std::f32::consts::PI;
const TILT_LIMIT: f32 = 0.75 * std::f32::consts::PI;

/// (v447) Le pan et le tilt qui tournent vers `target` (monde) la tête de la lyre posée par
/// `base` (son repère, `Found::frame`) : son faisceau part de l'axe de bascule et passe par ce
/// point. Deux poses y mènent, (pan, tilt) et (pan ± π, −tilt), et chaque pan aussi à un tour
/// près : celle que la tête, en `now`, rejoint le plus vite (à ses vitesses), dans ses butées.
/// Une cible hors d'atteinte (plus de 135° de son axe) : au bout de la course du tilt.
fn aim_at(base: Mat4, target: Vec3, now: (f32, f32)) -> (f32, f32) {
    let pivot = base.transform_point3(Vec3::new(0.0, LYRE_TURNTABLE + LYRE_PIVOT, 0.0));
    let d = target - pivot;
    let axis = |v: glam::Vec4| v.truncate().normalize_or_zero();
    let local = Vec3::new(d.dot(axis(base.x_axis)), d.dot(axis(base.y_axis)), d.dot(axis(base.z_axis)));
    let Some(l) = local.try_normalize() else {
        return now;
    };
    let tilt = l.y.clamp(-1.0, 1.0).acos();
    let pan = if tilt < 1e-4 { now.0 } else { l.x.atan2(l.z) };
    let mut best = now;
    let mut cost = f32::INFINITY;
    for (p, t) in [(pan, tilt), (pan + std::f32::consts::PI, -tilt), (pan - std::f32::consts::PI, -tilt)] {
        for turn in [-TAU, 0.0, TAU] {
            let p = p + turn;
            if p.abs() > PAN_LIMIT {
                continue;
            }
            let t = t.clamp(-TILT_LIMIT, TILT_LIMIT);
            let c = ((p - now.0).abs() / PAN_SPEED).max((t - now.1).abs() / TILT_SPEED);
            if c < cost {
                (best, cost) = ((p, t), c);
            }
        }
    }
    best
}

/// Les rayons du laser à la phase `p` de sa figure : pour chacun, sa direction dans le repère de la machine (x à sa
/// droite, y en haut, z devant elle ; longueur 1), le rang de sa couleur et sa force.
pub fn laser_rays(m: Machine, p: f32, sound: &Sound, seed: u32) -> Vec<(Vec3, usize, f32)> {
    let punch = 0.6 + 0.4 * sound.beat;
    let dir = |yaw: f32, pitch: f32| {
        Vec3::new(yaw.sin() * pitch.cos(), pitch.sin(), yaw.cos() * pitch.cos())
    };
    match program(m, sound, seed) {
        // Éventail : une nappe de rayons qui monte et descend.
        1 => (0..9)
            .map(|i| {
                let yaw = (i as f32 - 4.0) * 0.17;
                (dir(yaw, 0.42 * p.sin()), i % 2, punch)
            })
            .collect(),
        // Tunnel : un cône de rayons qui tourne, plus ouvert quand les graves cognent.
        2 => (0..12)
            .map(|i| {
                let a = p + i as f32 * TAU / 12.0;
                let open = 0.2 + 0.16 * sound.bass;
                (dir(open * a.cos(), open * a.sin()), i % 3, punch)
            })
            .collect(),
        // Vagues : une nappe qui ondule.
        3 => (0..11)
            .map(|i| {
                let yaw = (i as f32 - 5.0) * 0.15;
                (dir(yaw, 0.3 * (p * 2.0 + i as f32 * 0.6).sin()), i % 2, punch)
            })
            .collect(),
        // Grille : des rayons immobiles qui s'allument et s'éteignent sur les temps forts.
        4 => (0..12)
            .filter(|i| dice(seed ^ *i as u32, sound.beats) > 0.4)
            .map(|i| {
                let (cx, cy) = ((i % 4) as f32 - 1.5, (i / 4) as f32 - 1.0);
                (dir(cx * 0.22, cy * 0.2), i % 3, punch)
            })
            .collect(),
        // Rideau : une nappe debout qui balaie de gauche à droite.
        _ => (0..8)
            .map(|i| {
                let pitch = (i as f32 - 3.5) * 0.13;
                (dir(0.7 * p.sin(), pitch), i % 2, punch)
            })
            .collect(),
    }
}

/// L'éclat du stroboscope à cet instant (0 éteint … 1). « Au rythme » : un éclat sur chaque
/// temps fort de ce qu'il entend (sans musique : le tempo tranquille de `Sound::idle`).
pub fn strobe_flash(m: Machine, clock: f64, sound: &Sound) -> f32 {
    // Un éclat de 45 ms toutes les `1 / hz` secondes.
    let blink = |hz: f64| if (clock * hz).fract() < 0.045 * hz { 1.0 } else { 0.0 };
    // Secondes depuis le dernier temps fort.
    let since = -sound.beat.max(1e-6).ln() / BEAT_FADE;
    match m.preset {
        0 => {
            if since < 0.06 {
                1.0
            } else {
                0.0
            }
        }
        1 => blink(2.0),
        2 => blink(5.0),
        3 => blink(9.0),
        // Rafales : quatre éclats serrés après chaque temps fort.
        4 => {
            if since < 0.3 && (since * 13.0).fract() < 0.5 {
                1.0
            } else {
                0.0
            }
        }
        // Fixe : allumé, il suit doucement les graves.
        _ => 0.45 + 0.3 * sound.bass,
    }
}

/// Une machine trouvée dans le monde.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Found {
    pub pos: [i32; 3],
    pub machine: Machine,
    /// De combien son pied dépasse de sa case vers ce qui la porte (seizièmes) : contre une
    /// poutre de scène ou un muret, plus étroits que leur case, elle avance jusqu'à les
    /// toucher (« collées contre la poutre »). 0 contre un bloc plein.
    pub gap: f32,
}

fn vec3(v: [i32; 3]) -> Vec3 {
    Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32)
}

impl Found {
    pub fn center(&self) -> Vec3 {
        Vec3::new(self.pos[0] as f32 + 0.5, self.pos[1] as f32 + 0.5, self.pos[2] as f32 + 0.5)
    }

    /// Vers où regardent son dessus (à l'opposé de ce qui la porte) et son devant.
    pub fn axes(&self) -> (Vec3, Vec3) {
        (
            vec3(registry::machine_normal(self.machine.mount)),
            vec3(registry::machine_front(self.machine.mount, self.machine.yaw)),
        )
    }

    /// Son repère : des seizièmes de bloc (x à sa droite, de −8 à 8 ; y de son pied, 0, vers
    /// son dessus ; z vers son devant, de −8 à 8) vers le monde. Son pied est au milieu de la
    /// face qui la porte, avancé de `gap` vers ce qui la porte.
    pub fn frame(&self) -> Mat4 {
        let (up, front) = self.axes();
        let right = up.cross(front);
        let foot = self.center() - up * (0.5 + self.gap / 16.0);
        Mat4::from_cols(right.extend(0.0), up.extend(0.0), front.extend(0.0), foot.extend(1.0))
            * Mat4::from_scale(Vec3::splat(1.0 / 16.0))
    }
}

/// Ce qu'une machine entend et voit de l'écran voisin.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heard {
    /// La musique de l'écran le plus proche à `HEAR` blocs au plus, dont la vidéo joue hors
    /// publicité ; `None` : aucune.
    pub sound: Option<Sound>,
    /// Les couleurs de son image.
    pub palette: Option<Palette>,
    /// (v404) Son image est toute noire (`VideoColors::dark`) : les lyres coupent leur lumière
    /// (leur tête continue sa figure).
    pub dark: bool,
    /// (v405) L'intensité des lyres d'après la clarté de la scène (`VideoColors::scene`, de
    /// `SCENE_MIN` à 1) ; `None` : pleine.
    pub scene: Option<f32>,
    /// (v387) Une vidéo joue sur un écran à `HEAR` blocs au plus (hors publicité). « Quand la
    /// vidéo s'arrête (pendant les pubs aussi), les machines rotatives reprennent leur position
    /// initiale (normalement par animation) et toutes les machines s'arrêtent ; et aussi, elles
    /// sont arrêtées par défaut » (Viendax, 29 novembre) : sans elle (vidéo arrêtée, en pause,
    /// publicité, rien d'ouvert, pas d'écran à portée), la machine est arrêtée.
    pub playing: bool,
    /// (v447) Le point commun des programmes « … sync » : celui de la télé qu'elle suit (à
    /// défaut, en test, de la plus proche) ; `None` : pas de télé à portée.
    pub sync: Option<SyncRef>,
    /// (v447) En test (le bouton « Tester » de sa page) : sans son entendu, l'angle d'une lyre
    /// qui suit le son bat au tempo tranquille (sinon, rien d'entendu : 1°).
    pub test: bool,
    /// (v451) L'écran qu'elle suit n'a jamais rien fait entendre (`Ear::deaf` : aucun niveau de
    /// sa page, ou rien que des zéros depuis toujours). Ce n'est pas un silence : sa page ne sait
    /// pas écouter sa vidéo (le lecteur du jeu, où la vidéo est dans un cadre : voir
    /// `edge/scripts.rs` ; ou une page dont l'analyseur ne reçoit rien). L'angle des lyres suit
    /// le son d'office : sans cela il resterait à 1° pour toujours devant un tel écran. Il bat
    /// alors au tempo tranquille, comme en test et comme le reste de la machine.
    /// (v488) Ou elle n'entend plus rien depuis `Ear::MUTE_S` secondes (`Ear::mute`).
    pub deaf: bool,
    /// (v509) « Une sorte de seed pour les machines de soirée pour qu'on ait tous les mêmes
    /// rotations et couleurs en même temps, obligatoirement, pendant une vidéo ou un test »
    /// (Viendax, 12 décembre) : la phase commune des figures de l'écran qu'elle suit, la même
    /// chez tous les joueurs (`Cadence`). Chaque machine y ajoute la sienne (`dice` de sa place),
    /// une lyre « … sync » la prend telle quelle. `None` : chaque machine avance la sienne au
    /// tempo entendu, comme avant.
    pub phase: Option<f32>,
    /// (v509) L'heure commune de son test, quand un autre joueur l'a lancé : la sienne, ramenée à
    /// ce PC (l'écart de leurs horloges retiré) ; `None` : celle de ce PC.
    pub clock: Option<f64>,
}

/// (v509) La cadence d'un écran, la même chez tous les joueurs qui le regardent : celle que
/// donne l'oreille d'un seul (le meneur, voir `session.rs`), envoyée aux autres. `beats` temps
/// forts comptés, `since` secondes depuis le dernier, au tempo `bpm` ; la phase commune des
/// figures (`phase`, radians) ; ses couleurs, son noir et sa clarté ; les niveaux de son
/// oreille (pour un joueur dont la page n'entend pas sa vidéo). Tout vaut à l'instant où elle a
/// été prise : `now` la fait avancer au tempo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cadence {
    pub beats: u32,
    pub since: f32,
    pub bpm: f32,
    pub phase: f32,
    pub levels: [f32; 3],
    pub palette: Option<Palette>,
    pub dark: bool,
    pub scene: Option<f32>,
}

impl Cadence {
    /// Au plus tant de secondes d'avance (une cadence plus vieille n'est plus suivie).
    pub const AHEAD_MAX: f32 = 4.0;

    /// La même, `dt` secondes plus tard : les temps forts et la phase avancent au tempo.
    pub fn now(&self, dt: f32) -> Cadence {
        let dt = dt.clamp(0.0, Self::AHEAD_MAX);
        let period = 60.0 / self.bpm.clamp(50.0, 230.0);
        let t = self.since + dt;
        let n = (t / period).floor().max(0.0);
        Cadence {
            beats: self.beats.wrapping_add(n as u32),
            since: t - n * period,
            phase: (self.phase + phase_speed(self.bpm) * dt).rem_euclid(TAU),
            ..*self
        }
    }

    /// Le son à suivre : les niveaux de `own` (l'oreille de ce PC), sinon les siens ; ses temps
    /// forts et son tempo.
    pub fn sound(&self, own: Option<&Sound>) -> Sound {
        let [bass, mid, treble] = own.map_or(self.levels, |s| [s.bass, s.mid, s.treble]);
        Sound {
            bass,
            mid,
            treble,
            beat: (-self.since * BEAT_FADE).exp(),
            beats: self.beats,
            bpm: self.bpm,
        }
    }
}

/// Ce que les machines ajoutent à l'image.
#[derive(Default)]
pub struct Show {
    pub beams: Vec<BoltSeg>,
    pub lights: Vec<DynLight>,
    pub model: Vec<EntityVertex>,
}

/// Les machines du monde autour de la caméra, et leur spectacle.
#[derive(Default)]
pub struct Rig {
    pub found: Vec<Found>,
    scan_in: f32,
    /// Où pointe la tête de chaque lyre (pan, tilt) : elle rejoint sa cible à sa vitesse.
    heads: HashMap<[i32; 3], (f32, f32)>,
    /// La phase de la figure de chaque machine qui suit de la musique : elle avance au tempo
    /// entendu, image après image (un tempo qui change ne la fait pas sauter).
    spin: HashMap<[i32; 3], f32>,
    /// (v401) Les réglages de la lumière de chaque lyre, lus de leur texte quand il change
    /// (`World::machine_data`).
    lyre_lights: HashMap<[i32; 3], (Vec<u8>, LyreLight)>,
    /// (v419) L'ouverture du faisceau de chaque lyre dont l'angle suit le son, suivie image
    /// après image ((v447) `Opening`). (v453) De chaque lyre qui joue : la taille de ses
    /// mouvements la suit aussi (`Opening::swing`).
    lyre_open: HashMap<[i32; 3], Opening>,
    /// (v451) Ce qu'elles ont fait depuis la dernière ligne du journal (`OpenLog`).
    open_log: OpenLog,
    /// (v447) La phase commune des lyres qui suivent une même télé (par `SyncRef::seed`) : elle
    /// avance au tempo entendu, une fois par image (`frame`).
    common: HashMap<u32, (f32, u64)>,
    frame: u64,
    /// (v416) Les réglages de chaque laser (v419 : et de chaque stroboscope) : son intensité,
    /// lue de leur texte quand il change.
    intensities: HashMap<[i32; 3], (Vec<u8>, IntensitySettings)>,
    /// (v416) Depuis combien de secondes l'image de chaque laser est toute noire et son son
    /// faible (`LASER_QUIET_S` : il s'éteint).
    laser_quiet: HashMap<[i32; 3], f32>,
    /// (v401) Les rayons volumétriques sont-ils dessinés (le réglage général) ? Sans eux, le
    /// faisceau d'une lyre est son trait d'avant.
    pub rays: bool,
    /// (v443) Réglage vidéo « Rayons de lumière » coupé : aucun trait non plus (ni les rayons
    /// des lasers, ni le trait d'une lyre sans rayons) ; leurs taches, leur lumière et leurs
    /// boules restent. (v488) Les rayons des lasers restent aussi : « je ne vois pas les rayons
    /// laser sur la carte intégrée au processeur, je devrais les voir » (Viendax, 12 décembre ;
    /// il y avait coupé ce réglage) — le rayon d'un laser est le laser lui-même, pas un rayon
    /// de lumière dans l'air.
    pub no_beams: bool,
    /// (v488) Les écrans vidéo autour de la caméra : le rayon d'un laser et le trait d'une lyre
    /// s'y arrêtent, comme leur lumière (`minelib_render::LightPanel`).
    pub panels: Vec<minelib_render::LightPanel>,
    pub show: Show,
}

/// (v401) Les réglages de la lumière de la lyre en `pos` : ceux de son texte, relu seulement
/// quand il change ; sans texte (ou illisible), ceux par défaut.
fn lyre_light_of(cache: &mut HashMap<[i32; 3], (Vec<u8>, LyreLight)>, world: &World, pos: [i32; 3]) -> LyreLight {
    let data = world.machine_data(pos).unwrap_or(&[]);
    match cache.get(&pos) {
        Some((d, l)) if d.as_slice() == data => *l,
        _ => {
            let l = LyreLight::from_data(data).unwrap_or_default();
            cache.insert(pos, (data.to_vec(), l));
            l
        }
    }
}

/// Un pavé d'un modèle : coins (seizièmes), couleur (sRGB), lumineux par lui-même.
type Part = ([f32; 3], [f32; 3], [u8; 3], bool);

const CASE: [u8; 3] = [34, 36, 42];
const CASE_LIGHT: [u8; 3] = [58, 62, 70];
const CASE_DARK: [u8; 3] = [22, 23, 27];
const STEEL: [u8; 3] = [92, 98, 110];

fn emit(out: &mut Vec<EntityVertex>, xf: Mat4, parts: &[Part], light: [f32; 3]) {
    for (a, b, c, glow) in parts {
        let kind = if *glow {
            RayBoxKind::Glow(*c)
        } else {
            RayBoxKind::Flat(*c)
        };
        crate::player_model::emit_item(out, xf, *a, *b, kind, light);
    }
}

/// La hauteur (seizièmes) de l'axe de la fourche de la lyre, et celle de sa base tournante.
const LYRE_TURNTABLE: f32 = 3.6;
const LYRE_PIVOT: f32 = 5.2;
/// La lentille de la lyre est à tant au-dessus de l'axe (seizièmes).
const LYRE_LENS: f32 = 4.0;

/// Le repère de la tête de la lyre (seizièmes autour de son axe de bascule), pour ce pan et
/// ce tilt.
fn lyre_head(base: Mat4, pan: f32, tilt: f32) -> (Mat4, Mat4) {
    let yoke = base * Mat4::from_translation(Vec3::new(0.0, LYRE_TURNTABLE, 0.0)) * Mat4::from_rotation_y(pan);
    let head = yoke * Mat4::from_translation(Vec3::new(0.0, LYRE_PIVOT, 0.0)) * Mat4::from_rotation_x(tilt);
    (yoke, head)
}

/// Le laser et le stroboscope sont relevés de tant dans leur étrier (rad).
const LASER_UP: f32 = 0.26;
const STROBE_UP: f32 = 0.17;

fn laser_body(base: Mat4) -> Mat4 {
    base * Mat4::from_translation(Vec3::new(0.0, 5.6, 0.0)) * Mat4::from_rotation_x(-LASER_UP)
}

fn strobe_body(base: Mat4) -> Mat4 {
    base * Mat4::from_translation(Vec3::new(0.0, 6.6, 0.0)) * Mat4::from_rotation_x(-STROBE_UP)
}

/// Un faisceau s'arrête sur ce bloc ? (Pas sur le verre ni l'eau, ni sur une autre machine,
/// ni sur ce qui n'est pas plein : une poutre de scène, une barrière, une plante.)
fn stops_light(id: BlockId) -> bool {
    let d = id.def();
    d.full && !d.translucent
}

/// Longueur d'un rayon parti de `from` vers `dir` : jusqu'au premier bloc plein et opaque,
/// `reach` au plus.
fn ray_len(world: &World, from: Vec3, dir: Vec3, reach: f32) -> f32 {
    minelib_world::raycast::raycast_with(world, from.to_array(), dir.to_array(), reach, stops_light)
        .map_or(reach, |h| h.distance.clamp(0.0, reach))
}

/// (v488) La longueur `len` d'un rayon parti de `from` vers `dir`, arrêté au premier écran vidéo
/// qu'il rencontre avant (`panels`).
fn panel_len(panels: &[minelib_render::LightPanel], from: Vec3, dir: Vec3, len: f32) -> f32 {
    panels
        .iter()
        .filter_map(|p| p.hit(from, dir))
        .fold(len, f32::min)
}

/// (v443) La même longueur que `ray_len`, pour les longs rayons des lasers (`LASER_REACH`, à
/// chaque image, une dizaine par laser) : chunk par chunk. Là où le rayon passe au-dessus de
/// tout ce que contient un chunk (`Chunk::top`), ou hors du monde chargé, rien n'est cherché ;
/// ailleurs, bloc par bloc le temps de traverser ce chunk. Un rayon parti vers le ciel ne coûte
/// qu'un coup d'œil par chunk survolé.
fn long_ray_len(world: &World, from: Vec3, dir: Vec3, reach: f32) -> f32 {
    let size = CHUNK_SIZE as i32;
    let (bx, bz) = (from.x.floor() as i32, from.z.floor() as i32);
    let mut pos = minelib_world::ChunkPos::containing(bx, bz);
    // Distance le long du rayon jusqu'au prochain bord de chunk sur chaque axe, puis d'un bord
    // au suivant.
    let side = |o: f32, d: f32, c: i32| -> (i32, f32, f32) {
        if d > 1e-9 {
            (1, (((c + 1) * size) as f32 - o) / d, size as f32 / d)
        } else if d < -1e-9 {
            (-1, ((c * size) as f32 - o) / d, size as f32 / -d)
        } else {
            (0, f32::INFINITY, f32::INFINITY)
        }
    };
    let (step_x, mut next_x, every_x) = side(from.x, dir.x, pos.x);
    let (step_z, mut next_z, every_z) = side(from.z, dir.z, pos.z);
    let mut t = 0.0f32;
    while t < reach {
        let out = next_x.min(next_z).min(reach);
        let low = (from.y + dir.y * t).min(from.y + dir.y * out);
        if world.chunk(pos).is_some_and(|c| low < c.top() as f32) {
            let start = from + dir * t;
            let hit = minelib_world::raycast::raycast_with(
                world,
                start.to_array(),
                dir.to_array(),
                out - t + 0.01,
                stops_light,
            );
            if let Some(h) = hit {
                return (t + h.distance).clamp(0.0, reach);
            }
        }
        if next_x < next_z {
            pos.x += step_x;
            t = next_x;
            next_x += every_x;
        } else {
            pos.z += step_z;
            t = next_z;
            next_z += every_z;
        }
    }
    reach
}

impl Rig {
    /// Cherche les machines des chunks chargés autour de `cam` (toutes les demi-secondes :
    /// chaque chunk tient la liste des siennes).
    pub fn scan(&mut self, world: &World, cam: Vec3, dt: f32) {
        self.scan_in -= dt;
        if self.scan_in > 0.0 {
            return;
        }
        self.scan_in = 0.5;
        self.found.clear();
        let r = (SEEN_FAR as i32 + CHUNK_SIZE as i32 - 1) / CHUNK_SIZE as i32;
        let c0 = ChunkPos::containing(cam.x.floor() as i32, cam.z.floor() as i32);
        for cz in c0.z - r..=c0.z + r {
            for cx in c0.x - r..=c0.x + r {
                let Some(ch) = world.chunk(ChunkPos { x: cx, z: cz }) else {
                    continue;
                };
                let (ox, oz) = (cx * CHUNK_SIZE as i32, cz * CHUNK_SIZE as i32);
                for ([x, y, z], id) in ch.emitters() {
                    let Some(machine) = registry::machine_of(id) else {
                        continue;
                    };
                    let pos = [ox + x as i32, y as i32, oz + z as i32];
                    self.found.push(Found {
                        pos,
                        machine,
                        gap: gap_to_support(world, pos, machine.mount),
                    });
                }
            }
        }
        let near = |f: &Found| f.center().distance_squared(cam);
        self.found.sort_by(|a, b| near(a).total_cmp(&near(b)));
        self.heads.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
        self.spin.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
        self.lyre_lights.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
        self.lyre_open.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
        self.intensities.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
        self.laser_quiet.retain(|p, _| self.found.iter().any(|f| f.pos == *p));
    }

    /// Une image : le modèle, les faisceaux et les lumières de chaque machine, dans `show`.
    /// `clock` : l'heure commune (secondes) ; `heard` : ce que la machine posée là entend et
    /// voit de l'écran voisin ; `ambient` : l'éclairage du lieu ; `lights` : les machines
    /// éclairent-elles (sinon : leur modèle seulement, éteint).
    #[allow(clippy::too_many_arguments)]
    pub fn update(
        &mut self,
        world: &World,
        cam: Vec3,
        dt: f32,
        clock: f64,
        heard: &dyn Fn(&Found) -> Heard,
        ambient: &dyn Fn(Vec3) -> [f32; 3],
        lights: bool,
    ) {
        self.show.beams.clear();
        self.show.lights.clear();
        self.show.model.clear();
        // (v447) Les phases communes : une image de plus ; celles d'une télé qu'aucune lyre ne
        // suit plus depuis 600 images (dix secondes à 60 images par seconde) sont oubliées.
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;
        self.common.retain(|_, c| frame.wrapping_sub(c.1) < 600);
        // (La liste est reprise à la fin : la boucle touche aux têtes et au spectacle.)
        let found = std::mem::take(&mut self.found);
        // Lumières des lyres et des stroboscopes (`MAX_LIGHTS`), taches des lasers (`MAX_DOTS`).
        let (mut lamps, mut dots) = (0, 0);
        for f in found.iter().copied() {
            let at = f.center();
            let far = at.distance(cam);
            if far > SEEN_FAR {
                continue;
            }
            let h = heard(&f);
            // (v387) Pas de vidéo qui joue à portée : la machine est arrêtée (éteinte, sa tête
            // ramenée à sa place de départ).
            let running = lights && h.playing;
            let seed = seed_of(f.pos);
            // (v509) L'heure de son test, si un autre joueur l'a lancé.
            let clock = h.clock.unwrap_or(clock);
            // La phase de sa figure : en musique, elle avance au tempo entendu ; sinon, c'est
            // celle de l'heure commune. (v509) Avec la cadence commune de son écran, la sienne en
            // est tirée : la même chez tous les joueurs (et gardée : sans elle, elle continue
            // de là).
            let turn = match h.sound {
                Some(s) => {
                    let p = self.spin.entry(f.pos).or_insert_with(|| idle_phase(clock, seed));
                    *p = match h.phase {
                        Some(common) => (common + dice(seed, 7) * TAU).rem_euclid(TAU),
                        None => (*p + phase_speed(s.bpm) * dt).rem_euclid(TAU),
                    };
                    *p
                }
                None => {
                    self.spin.remove(&f.pos);
                    idle_phase(clock, seed)
                }
            };
            let sound = h.sound.unwrap_or_else(|| Sound::idle(clock));
            let pal = colors(f.machine, h.palette, &sound);
            let base = f.frame();
            let model = far <= MODEL_FAR;
            let lit = lights && far <= LIGHT_FAR && lamps < MAX_LIGHTS;
            let light = if model { ambient(at) } else { [1.0; 3] };
            let id = u64::from(seed) << 8 | 0x4d00_0000_0000_0000;
            match f.machine.kind {
                MachineKind::Lyre => {
                    let ll = lyre_light_of(&mut self.lyre_lights, world, f.pos);
                    // (v447) La phase commune des lyres qui suivent la même télé : avancée une
                    // fois par image, au tempo entendu ; sans télé, celle de l'heure commune.
                    let common = match h.sync {
                        Some(r) => {
                            let c = self.common.entry(r.seed).or_insert_with(|| (idle_phase(clock, 0), frame));
                            if c.1 != frame {
                                c.1 = frame;
                                c.0 = match (h.sound, h.phase) {
                                    // (v509) La phase commune de l'écran, la même chez tous.
                                    (Some(_), Some(p)) => p,
                                    (Some(s), None) => {
                                        (c.0 + phase_speed(s.bpm) * dt).rem_euclid(TAU)
                                    }
                                    (None, _) => idle_phase(clock, 0),
                                };
                            }
                            c.0
                        }
                        None => idle_phase(clock, 0),
                    };
                    // (v447) Ce qu'elle entend : l'ouverture de son faisceau le suit ; (v453) la
                    // taille de ses mouvements aussi, lissée. En test sans vidéo, un coup à chaque
                    // temps du tempo tranquille ; (v451) pareil devant un écran qui n'a jamais rien
                    // fait entendre (`Heard::deaf`) ; après du son, un silence : 1°, et plus de
                    // mouvement.
                    let i = match h.sound {
                        Some(s) => Some(loudness(&s)),
                        None => (h.test || h.deaf).then_some(0.1 + 0.85 * sound.beat),
                    };
                    let (open, swing) = if h.playing {
                        let o = self.lyre_open.entry(f.pos).or_default();
                        let open = o.follow(i, dt);
                        (open, o.swing(dt))
                    } else {
                        self.lyre_open.remove(&f.pos);
                        (0.0, 0.0)
                    };
                    let (pan_to, tilt_to, dim) = if !h.playing {
                        (LYRE_REST.0, LYRE_REST.1, 0.0)
                    } else {
                        let prog = program(f.machine, &sound, seed);
                        // (v453) L'amplitude de ses mouvements : celle de sa page sur un son fort
                        // (50 % : ceux d'avant), rien au silence.
                        let size = moves_size(ll.moves) * swing;
                        match h.sync.filter(|_| sync_prog(prog)) {
                            // (v447) « … sync » : vers le point commun, ou la figure autour de
                            // lui sur le sol, la tête tournée par le chemin le plus court.
                            // (v453) La figure au sol, plus ou moins grande autour du point.
                            // (v455) Autour de son point à elle (`sync_own_point`, un autre à
                            // chaque temps fort), vers lequel elle part avec le son ; au calme,
                            // le point commun.
                            Some(r) => {
                                let now = self.heads.get(&f.pos).copied().unwrap_or(LYRE_REST);
                                let target = sync_target(prog, &r, common, &sound, f.center());
                                let own = sync_own_point(&r, seed, sound.beats, ll.moves);
                                let own = r.point + (own - r.point) * swing;
                                let target = own + (target - r.point) * size;
                                let (pan, tilt) = aim_at(base, target, now);
                                (pan, tilt, sync_dim(prog, &sound))
                            }
                            None => {
                                let t = Moment { own: turn, common, along: along_of(f.pos), clock };
                                let prog = unsynced(prog);
                                let (pan, tilt, dim) = lyre_pose(prog, t, &sound, seed);
                                let (pan, tilt) = sized_pose(prog, (pan, tilt), size);
                                // (v455) Son centre, ailleurs à chaque temps fort : plus loin avec
                                // l'amplitude, et avec le son (au calme, là où il était).
                                let (shift_pan, shift_tilt) =
                                    center_shift(seed, sound.beats, ll.moves);
                                let pan = (pan + shift_pan * swing).clamp(-PAN_LIMIT, PAN_LIMIT);
                                let tilt =
                                    (tilt + shift_tilt * swing).clamp(-TILT_LIMIT, TILT_LIMIT);
                                (pan, tilt, dim)
                            }
                        }
                    };
                    let head = self.heads.entry(f.pos).or_insert((pan_to, tilt_to));
                    head.0 += (pan_to - head.0).clamp(-PAN_SPEED * dt, PAN_SPEED * dt);
                    head.1 += (tilt_to - head.1).clamp(-TILT_SPEED * dt, TILT_SPEED * dt);
                    let (pan, tilt) = *head;
                    let (yoke, head) = lyre_head(base, pan, tilt);
                    // Sa couleur : en automatique, une machine sur deux prend la deuxième, et
                    // elles échangent à chaque temps fort.
                    let k = (seed as usize + sound.beats as usize) % pal.count.max(1);
                    // (v401) Nuancée par sa saturation et sa valeur (sa page).
                    let color = ll.tint(pal.colors[k]);
                    // (v404) Écran tout noir : sa lumière coupée, sa tête continue. (v405) Sinon,
                    // plus faible dans une scène sombre, pleine dans une scène claire.
                    let dim = if lights && !h.dark { dim * h.scene.unwrap_or(1.0) } else { 0.0 };
                    if model {
                        emit(&mut self.show.model, base, &lyre_base(), light);
                        emit(&mut self.show.model, yoke, &LYRE_YOKE, light);
                        emit(&mut self.show.model, head, &lyre_head_parts(color, dim), light);
                    }
                    if dim <= 0.0 {
                        continue;
                    }
                    let from = head.transform_point3(Vec3::new(0.0, LYRE_LENS + 0.1, 0.0));
                    let dir = head.transform_vector3(Vec3::Y).normalize_or_zero();
                    // (v401) Le trait d'avant (sans rayons) : jusqu'au premier bloc plein, à sa
                    // portée au plus.
                    let len =
                        panel_len(&self.panels, from, dir, ray_len(world, from, dir, ll.range));
                    let c = lin(color);
                    // (v401) Ses rayons, comme ceux d'un projecteur (sa lumière, plus bas) ; le
                    // trait d'avant quand ils ne sont pas dessinés : rayons coupés (sur sa page
                    // ou dans les réglages), trop loin ou au-delà des lumières permises.
                    let rays = lit && self.rays && ll.volumetric && ll.beam > 0.0;
                    if !rays && !self.no_beams {
                        self.show.beams.push(beam(from, from + dir * len, c, 0.8 * dim, 0.3 * dim, LYRE_HALF));
                    }
                    // (v419) Son angle (et la douceur de son bord) suit l'intensité du son de la
                    // télé : l'angle réglé au plus fort. (v451) D'office ; sa page peut le couper
                    // (`fixed_angle`).
                    // (v447) De 1° (rien d'entendu) à l'angle réglé ; en test sans vidéo, un
                    // coup à chaque temps du tempo tranquille l'ouvre en grand. (v453) Son
                    // ouverture est suivie plus haut, avant sa pose (ses mouvements la suivent).
                    let ll = if ll.fixed_angle {
                        ll
                    } else {
                        let now = ll.opened(open);
                        // (v451) Pour le journal.
                        self.open_log.note(
                            i.filter(|_| h.sound.is_some()),
                            open,
                            ll.angle,
                            now.angle,
                        );
                        now
                    };
                    // (v411) Le projecteur de l'éditeur qu'elle est à cet instant : sa lumière,
                    // ses rayons et sa boule, par le code des projecteurs de l'éditeur.
                    let p = ll.projector(id, from, dir, color, dim);
                    // (v401) Sa boule de lumière, à la lentille (sa page).
                    if let Some(ball) = p.ball() {
                        self.show.beams.push(ball.bolt());
                    }
                    self.show.beams.push(BoltSeg {
                        a: [from.x, from.y, from.z, minelib_render::BOLT_BULB],
                        b: [dir.x, dir.y, dir.z, 0.25],
                        color: c,
                        force_a: 1.3 * dim,
                        force_b: 0.0,
                        width_a: 0.2,
                        width_b: 0.2,
                        screen: 0.0,
                    });
                    if lit {
                        lamps += 1;
                        self.show.lights.push(p.to_dyn());
                    }
                }
                MachineKind::Laser => {
                    let body = laser_body(base);
                    // (v416) « Si le son de la vidéo est faible et que la lumière est éteinte,
                    // éteins les lasers » (Viendax, 29 novembre, 23 h 23) : image toute noire
                    // (comme pour les lyres) et son faible depuis `LASER_QUIET_S`.
                    let hush = self.laser_quiet.entry(f.pos).or_insert(0.0);
                    *hush = if running && h.dark && quiet(h.sound) { *hush + dt } else { 0.0 };
                    let on = running && *hush < LASER_QUIET_S;
                    // (v416) Son intensité, réglée sur sa page.
                    let power = intensity_of(&mut self.intensities, world, f.pos, MachineKind::Laser).intensity;
                    let first = pal.colors[sound.beats as usize % pal.count.max(1)];
                    if model {
                        emit(&mut self.show.model, base, &LASER_BASE, light);
                        emit(&mut self.show.model, body, &laser_parts(first, on), light);
                    }
                    if !on {
                        continue;
                    }
                    let from = body.transform_point3(Vec3::new(0.0, 0.0, 6.0));
                    // (v443) Vus de loin, ses rayons s'effacent peu à peu (`LASER_DIM_FROM`).
                    let seen = 1.0 - smoothstep(LASER_DIM_FROM, SEEN_FAR, far);
                    for (r, (d, k, force)) in laser_rays(f.machine, turn, &sound, seed).into_iter().enumerate() {
                        let dir = body.transform_vector3(d).normalize_or_zero();
                        // (v488) Arrêté par un écran vidéo comme par un bloc.
                        let len = panel_len(
                            &self.panels,
                            from,
                            dir,
                            long_ray_len(world, from, dir, LASER_REACH),
                        );
                        let c = lin(pal.colors[k % pal.count.max(1)]);
                        let hit = from + dir * len;
                        // (v412) Léger, comme de la lumière dans la fumée, d'égale force jusqu'au
                        // point touché. (v443) Jusqu'à `LASER_FADE_FROM` ; plus loin, il s'efface
                        // peu à peu (un deuxième trait, dans le prolongement du premier), jusqu'à
                        // rien au bout de sa portée : on ne voit pas où il finit.
                        // (v488) Réglage « Rayons de lumière » coupé : ses rayons restent (`no_beams`).
                        let light = LASER_LIGHT * force * power * seen;
                        if light > 0.0 {
                            let near = len.min(LASER_FADE_FROM);
                            let turn_at = from + dir * near;
                            self.show
                                .beams
                                .push(beam(from, turn_at, c, light, light, LASER_HALF));
                            if len > LASER_FADE_FROM {
                                let left =
                                    1.0 - (len - LASER_FADE_FROM) / (LASER_REACH - LASER_FADE_FROM);
                                self.show.beams.push(beam(
                                    turn_at,
                                    hit,
                                    c,
                                    light,
                                    light * left.clamp(0.0, 1.0),
                                    LASER_HALF,
                                ));
                            }
                        }
                        // (v387) La tache qu'il fait sur ce qu'il touche : une petite lumière de
                        // projecteur, comme celle d'une lyre (avant : une boule de lumière).
                        if len < LASER_REACH - 0.01 && dots < MAX_DOTS && hit.distance(cam) <= LIGHT_FAR {
                            dots += 1;
                            self.show.lights.push(laser_dot(
                                world,
                                id | (r as u64 + 1),
                                hit,
                                dir,
                                len,
                                c,
                                force * power,
                            ));
                        }
                    }
                }
                MachineKind::Strobe => {
                    let body = strobe_body(base);
                    // (v419) Son intensité, réglée sur sa page : la force de ses éclats (leur
                    // lumière, l'éclat de sa lampe) et la distance où elle porte, d'un seul
                    // curseur (`strobe_light`). À 0 % : éteint.
                    let power = intensity_of(&mut self.intensities, world, f.pos, MachineKind::Strobe).intensity;
                    let flash = if running {
                        strobe_flash(f.machine, clock, &sound) * power
                    } else {
                        0.0
                    };
                    let color = pal.colors[sound.beats as usize % pal.count.max(1)];
                    // Un stroboscope est blanc : sa couleur le teinte seulement.
                    let tint = color.map(|c| 0.55 + 0.45 * c);
                    let color = if f.machine.color == 1 { [1.0; 3] } else { tint };
                    if model {
                        emit(&mut self.show.model, base, &STROBE_BASE, light);
                        emit(&mut self.show.model, body, &strobe_parts(color, flash), light);
                    }
                    if flash <= 0.0 {
                        continue;
                    }
                    let c = lin(color);
                    let at = body.transform_point3(Vec3::new(0.0, 0.0, 2.6));
                    self.show.beams.push(BoltSeg {
                        a: [at.x, at.y, at.z, minelib_render::BOLT_BALL],
                        b: [at.x, at.y, at.z, minelib_render::BOLT_BALL],
                        color: c,
                        force_a: 1.5 * flash,
                        force_b: 0.5,
                        width_a: 0.55,
                        width_b: 0.55,
                        screen: 0.0,
                    });
                    if lit {
                        lamps += 1;
                        let front = body.transform_vector3(Vec3::Z).normalize_or_zero();
                        self.show
                            .lights
                            .push(strobe_lamp(id, at, front, c, flash, power));
                    }
                }
            }
        }
        self.found = found;
        // (v451) Ce qu'ont fait les lyres dont l'angle suit le son : au journal, de temps en temps.
        if let Some(line) = self.open_log.frame(dt) {
            log::info!("{line}");
        }
    }
}

/// (v419) L'angle du faisceau d'une lyre dont l'angle suit le son ((v451) toutes, sauf celles
/// dont la page le coupe : `LyreLight::fixed_angle`).
/// (v447) « On devrait clairement voir l'angle du faisceau varier en fonction de l'intensité
/// jusqu'à sa valeur définie (qui est le maximum en variation et 1 en minimum) du son »
/// (Viendax, 5 décembre, 15 h 11) : de 1° au silence à l'angle réglé au plus fort
/// (`LyreLight::opened`). Avant (v419) : du quart de l'angle réglé à lui, d'après la moyenne des
/// trois bandes de 0,1 à 0,8 ; sur une musique forte, elle restait entre 0,6 et 1 : l'angle ne
/// bougeait presque pas.
pub const SOUND_ANGLE_MIN_DEG: f32 = 1.0;
/// Il s'ouvre sur le coup (un coup l'ouvre aussitôt à sa mesure) et se referme en tant de
/// secondes (assez vite pour qu'on voie chaque coup, sans trembler).
const SOUND_OPEN_FALL: f32 = 0.12;
/// Le plus faible et le plus fort récents : un nouveau creux, un nouveau sommet, les prennent
/// aussitôt ; puis ils reviennent vers le son, le creux en tant de secondes, le sommet en tant
/// (un passage plus calme retrouve tout l'écart).
const SOUND_LOW_RISE: f32 = 1.5;
const SOUND_HIGH_FALL: f32 = 3.0;
/// L'écart entre le plus faible et le plus fort récents à partir duquel l'ouverture va du creux
/// (1°) au sommet (l'angle réglé) ; plus petit (un son tenu), elle suit de plus en plus
/// l'intensité elle-même (un son fort tenu, grand ouvert).
const SOUND_SPAN: f32 = 0.2;

/// (v453) Les deux bouts du faisceau d'une lyre réglée à `set` degrés dont l'angle suit le son,
/// pour la valeur `v` de son curseur « Angle minimum » (0 … 1, `LyreLight::min_angle`) : (au
/// calme, au plus fort), en degrés. Le bout serré va de 1° (aux deux bouts du curseur) à l'angle
/// réglé (au milieu), en ligne droite, jamais sous 1° ; de 0 à 0,5, il est au calme (le faisceau
/// s'ouvre avec le son) ; de 0,5 à 1, au plus fort (il se referme avec le son). Le plus grand
/// angle est toujours celui réglé. Pour 52° : 0 → (1°, 52°) ; 0,25 → (26°, 52°) ; 0,5 →
/// (52°, 52°) ; 0,75 → (52°, 26°) ; 1 → (52°, 1°). « Angle minimum à 0 % = (1 degré =>
/// 52 degrés) […] à 50 % (= 100 % actuel) = (52 degrés = 52 degrés). Au-dessus de 51 %, c'est
/// l'inverse […] à 100 % = (1 degré <= 52 degrés) » (Viendax, 6 décembre, 0 h 31). (v451, de 0
/// à 1 : la moitié de celui-ci.)
pub fn sound_angle_ends(set: f32, v: f32) -> (f32, f32) {
    let v = v.clamp(0.0, 1.0);
    let tight = (set * (1.0 - (2.0 * v - 1.0).abs())).max(SOUND_ANGLE_MIN_DEG.min(set));
    if v <= 0.5 {
        (tight, set)
    } else {
        (set, tight)
    }
}

/// (v447) L'intensité du son à cet instant (0 … 1, sur l'échelle de l'oreille, qui suit le plus
/// fort récent) : surtout les graves (les coups), un peu les médiums et les aigus.
fn loudness(s: &Sound) -> f32 {
    0.6 * s.bass + 0.25 * s.mid + 0.15 * s.treble
}

/// (v447) L'ouverture du faisceau d'une lyre dont l'angle suit le son, image après image.
/// (v453) Et la taille de ses mouvements, qui la suit lissée (`swing`).
#[derive(Clone, Copy, Debug, Default)]
struct Opening {
    open: f32,
    /// Le plus faible et le plus fort récents (`None` : rien entendu encore).
    range: Option<(f32, f32)>,
    /// (v453) La part de ses mouvements (0 … 1) : son ouverture, lissée (`swing`).
    swing: f32,
}

/// (v453) La taille des mouvements d'une lyre suit l'ouverture de son faisceau, lissée : elle
/// monte en tant de secondes, et redescend en tant. Telle quelle, elle grandit et rapetisse à
/// chaque coup, et la tête, qui a sa vitesse, tremble (calculé sur des morceaux de musique :
/// `claude/lyres-angle-d-office.md`) ; lissée, les mouvements restent amples sur une musique
/// forte et se resserrent sur un passage calme.
const SWING_RISE: f32 = 0.1;
const SWING_FALL: f32 = 0.5;

impl Opening {
    /// Suit l'intensité `i` du son (`loudness` ; `None` : rien d'entendu, le silence) pendant
    /// `dt` secondes ; rend l'ouverture, de 0 (1°) à 1 (l'angle réglé) : l'intensité rapportée à
    /// l'écart entre le plus faible et le plus fort récents (chaque coup ouvre grand, le creux
    /// d'après referme), jamais plus que l'intensité elle-même (de 0,08, presque rien, à 0,78,
    /// fort : un passage calme reste serré ; le silence, 1°) ; un son tenu (sans écart), son
    /// intensité.
    fn follow(&mut self, i: Option<f32>, dt: f32) -> f32 {
        let dt = dt.max(0.0);
        let i = i.unwrap_or(0.0).clamp(0.0, 1.0);
        let (low, high) = self.range.unwrap_or((i, i));
        let low = if i < low { i } else { low + (i - low) * (dt / SOUND_LOW_RISE).min(1.0) };
        let high = if i > high { i } else { high + (i - high) * (dt / SOUND_HIGH_FALL).min(1.0) };
        self.range = Some((low, high));
        let span = high - low;
        let punch = if span > 0.0 { ((i - low) / span).clamp(0.0, 1.0) } else { 0.0 };
        let level = ((i - 0.08) / 0.7).clamp(0.0, 1.0);
        let w = (span / SOUND_SPAN).min(1.0);
        let target = w * punch.min(level) + (1.0 - w) * level;
        self.open = if target > self.open {
            target
        } else {
            self.open + (target - self.open) * (1.0 - (-dt / SOUND_OPEN_FALL).exp())
        };
        self.open
    }

    /// (v453) La part de ses mouvements, après `dt` secondes de plus : son ouverture
    /// (`follow`, juste avant), lissée (`SWING_RISE`, `SWING_FALL`). De 0 (silence : la tête au
    /// milieu de sa figure) à 1 (son fort : l'amplitude réglée sur sa page).
    fn swing(&mut self, dt: f32) -> f32 {
        let tau = if self.open > self.swing {
            SWING_RISE
        } else {
            SWING_FALL
        };
        self.swing += (self.open - self.swing) * (1.0 - (-dt.max(0.0) / tau).exp());
        self.swing
    }
}

/// (v451) La première ligne du journal sur les lyres dont l'angle suit le son vient tant de
/// secondes après qu'elles s'y mettent ; les suivantes, toutes les tant de secondes où elles le
/// suivent.
const OPEN_LOG_FIRST: f32 = 5.0;
const OPEN_LOG_EVERY: f32 = 60.0;

/// (v451) Ce qu'ont fait les lyres dont l'angle suit le son, pour le journal : combien, ce
/// qu'elles ont entendu, de combien leur faisceau s'est ouvert et refermé. L'angle qui suit le
/// son a été demandé trois fois sans être vu (v419, v447, puis le 5 décembre à 21 h 04) : ces
/// lignes disent, chez le joueur, s'il varie et de combien, ou qu'il reste à 1° faute de son.
#[derive(Clone, Copy, Debug, Default)]
struct OpenLog {
    /// Une première ligne a été écrite.
    said: bool,
    /// Les secondes où des lyres ont suivi le son depuis la dernière ligne, et leurs images.
    since: f32,
    frames: u32,
    /// Les lyres qui le suivent dans l'image en cours, et le plus à la fois depuis la ligne.
    now: usize,
    lyres: usize,
    /// Les images où un son était entendu.
    heard_frames: u32,
    heard_now: bool,
    /// L'intensité entendue, puis l'ouverture (0 … 1) : la plus faible et la plus forte.
    heard: Option<(f32, f32)>,
    open: Option<(f32, f32)>,
    /// Le faisceau réglé le plus large : son angle réglé, puis le plus petit et le plus grand
    /// qu'il a eus (degrés).
    widest: Option<(f32, f32, f32)>,
}

impl OpenLog {
    /// Une lyre vient de suivre le son dans cette image : `heard`, l'intensité entendue (`None` :
    /// rien, ou le tempo d'un test sans vidéo) ; `open`, son ouverture ; `set`, son angle réglé ;
    /// `angle`, celui de son faisceau à cet instant.
    fn note(&mut self, heard: Option<f32>, open: f32, set: f32, angle: f32) {
        let wider =
            |r: Option<(f32, f32)>, v: f32| Some(r.map_or((v, v), |(a, b)| (a.min(v), b.max(v))));
        self.now += 1;
        if let Some(i) = heard {
            self.heard_now = true;
            self.heard = wider(self.heard, i);
        }
        self.open = wider(self.open, open);
        self.widest = match self.widest {
            Some((s, a, b)) if s > set => Some((s, a, b)),
            Some((s, a, b)) if s == set => Some((s, a.min(angle), b.max(angle))),
            _ => Some((set, angle, angle)),
        };
    }

    /// La fin d'une image de `dt` secondes ; rend la ligne du journal quand c'est l'heure.
    fn frame(&mut self, dt: f32) -> Option<String> {
        let now = std::mem::take(&mut self.now);
        let heard_now = std::mem::take(&mut self.heard_now);
        if now == 0 {
            return None;
        }
        self.since += dt.max(0.0);
        self.frames += 1;
        self.heard_frames += u32::from(heard_now);
        self.lyres = self.lyres.max(now);
        let due = if self.said {
            OPEN_LOG_EVERY
        } else {
            OPEN_LOG_FIRST
        };
        if self.since < due {
            return None;
        }
        let n = self.lyres;
        let s = if n > 1 { "x" } else { "" };
        let (o0, o1) = self.open.unwrap_or_default();
        let (set, a0, a1) = self.widest.unwrap_or_default();
        let line = match self.heard {
            Some((h0, h1)) => format!(
                "lyres : l'angle de {n} faisceau{s} suit le son — en {:.0} s, intensité entendue de \
                 {h0:.2} à {h1:.2} ({:.0} % du temps), ouverture de {:.0} % à {:.0} % (le plus large, \
                 réglé à {set:.0}° : de {a0:.1}° à {a1:.1}°)",
                self.since,
                100.0 * self.heard_frames as f32 / self.frames.max(1) as f32,
                100.0 * o0,
                100.0 * o1,
            ),
            None => format!(
                "lyres : l'angle de {n} faisceau{s} suit le son — en {:.0} s, aucun niveau de son reçu \
                 de la page, ouverture de {:.0} % à {:.0} % (le plus large, réglé à {set:.0}° : de \
                 {a0:.1}° à {a1:.1}°)",
                self.since,
                100.0 * o0,
                100.0 * o1,
            ),
        };
        *self = Self {
            said: true,
            ..Default::default()
        };
        Some(line)
    }
}

/// (v419) La lumière d'un éclat de stroboscope de force `flash` (déjà multipliée par son
/// intensité `power`, de 0 à `STROBE_INTENSITY_MAX`) : son intensité et sa portée (blocs). « Un curseur
/// d'intensité au stroboscope, d'intensité/distance en une intensité » (Viendax, 30 novembre,
/// 0 h 48) : un seul curseur pour la force et la distance. Une lumière du jeu ne baisse pas avec
/// le carré de la distance (elle s'éteint à sa portée, fenêtre de Frostbite) : sa portée suit la
/// racine de l'intensité, comme la distance où une vraie lampe éclaire autant. 100 % : celles
/// d'avant (5 et 14 blocs) ; 300 % : trois fois plus forte, jusqu'à 24 blocs ; 25 % : 7 blocs.
fn strobe_light(flash: f32, power: f32) -> (f32, f32) {
    (STROBE_INTENSITY * flash, STROBE_RANGE * power.max(0.0).sqrt())
}

/// La lumière d'un éclat de stroboscope : une lumière ponctuelle sans rayons, un quart de bloc
/// devant son tube `at`, de couleur `color` (linéaire). (v448) « Je ne vois pas mon ombre du
/// stroboscope, je devrais » (Viendax, 5 décembre) : les joueurs lui font de l'ombre
/// (`shadows`, comme à toute lumière à ombres : la sienne et celle des autres, selon les
/// réglages des ombres des joueurs). Ses ombres de blocs gardent leur bord net (`sharp`) :
/// rien d'autre ne change dans ce qu'il éclaire.
fn strobe_lamp(
    id: u64,
    at: Vec3,
    front: Vec3,
    color: [f32; 3],
    flash: f32,
    power: f32,
) -> DynLight {
    let (intensity, range) = strobe_light(flash, power);
    DynLight {
        id,
        kind: DynKind::Point,
        pos: (at + front * 0.25).to_array(),
        dir: front.to_array(),
        color,
        intensity,
        range,
        shadows: true,
        sharp: true,
        beam: 0.0,
        ..Default::default()
    }
}

/// (v387) La tache d'un rayon de laser de couleur `color` (linéaire) et de force `force`, de
/// direction `dir`, arrêté en `hit` après `len` blocs : un projecteur sans ombre, un peu avant
/// le point touché (`DOT_BACK`, moins si le rayon est plus court), de cône assez serré pour une
/// tache de `DOT_RADIUS` blocs, qui ne porte qu'un demi-bloc au-delà (dans le bloc touché : rien
/// n'est éclairé derrière lui).
fn laser_dot(
    world: &World,
    id: u64,
    hit: Vec3,
    dir: Vec3,
    len: f32,
    color: [f32; 3],
    force: f32,
) -> DynLight {
    let back = DOT_BACK.min(len * 0.5).max(0.05);
    let outer = 2.0 * (DOT_RADIUS / back).atan().to_degrees();
    let (pos, range) = (hit - dir * back, back + 0.5);
    DynLight {
        id,
        kind: DynKind::Spot,
        pos: pos.to_array(),
        dir: dir.to_array(),
        color,
        intensity: DOT_INTENSITY * force,
        range,
        outer_deg: outer,
        inner_deg: 0.45 * outer,
        shadows: false,
        beam: 0.0,
        // (v443) Sans carte d'ombre quand rien ne peut lui en faire (`dot_clear`).
        no_map: dot_clear(world, pos, dir, range, DOT_RADIUS / back),
        ..Default::default()
    }
}

/// (v443) Rien ne peut faire d'ombre dans la tache d'un laser : sa carte d'ombre ne changerait
/// aucun pixel. Une trentaine de taches bougent à chaque image sur une scène : chacune faisait
/// recalculer sa carte (« cases d'ombre refaites par image : 38 » au journal du 1er décembre),
/// pour une lumière d'un demi-bloc de portée collée à la surface qu'elle éclaire.
///
/// Vrai quand, dans toutes les cases que son cône peut toucher (du sommet `apex`, vers `dir`,
/// demi-angle de tangente `tan_half`, jusqu'à `range`) :
/// - il n'y a que de l'air et des blocs pleins et opaques (une vitre, une plante, une dalle,
///   une poutre, un feuillage : faux) ;
/// - un rayon entré dans un bloc plein n'en ressort jamais à l'air : pour chaque bloc plein,
///   la case d'après, par chaque face d'où un rayon parti du sommet peut sortir, est pleine
///   aussi (ou hors du cône). Un sol, un mur, un angle rentrant : vrai. Une arête, un coin
///   qui dépasse, un trou, deux blocs en diagonale : faux (un rayon y coupe le coin d'un bloc
///   et éclairerait, sans carte, ce qui est dans son ombre).
///
/// Alors tout ce que la tache éclaire est vu directement de son sommet. Faux : elle garde sa
/// carte (la même image qu'avant).
fn dot_clear(world: &World, apex: Vec3, dir: Vec3, range: f32, tan_half: f32) -> bool {
    // Marge autour du cône (bords de case, arrondis).
    const EDGE: f32 = 0.02;
    let half = tan_half.atan();
    let (a, d) = (apex.to_array(), dir.to_array());
    // Par axe : la première case, le nombre de cases, et les sens (vers le haut de l'axe,
    // vers le bas) où vont des rayons du cône.
    let mut low = [0i32; 3];
    let mut count = [0i32; 3];
    let mut ways = [(false, false); 3];
    for i in 0..3 {
        let to_axis = d[i].clamp(-1.0, 1.0).acos();
        let most = (to_axis - half).max(0.0).cos();
        let least = (to_axis + half).min(std::f32::consts::PI).cos();
        low[i] = (a[i] + range * least.min(0.0) - EDGE).floor() as i32;
        count[i] = (a[i] + range * most.max(0.0) + EDGE).floor() as i32 - low[i] + 1;
        if count[i] > 4 {
            return false;
        }
        ways[i] = (most > 0.0, least < 0.0);
    }
    let at = |c: [i32; 3]| ((c[0] * 4 + c[1]) * 4 + c[2]) as usize;
    let inside = |c: [i32; 3]| (0..3).all(|i| c[i] >= 0 && c[i] < count[i]);
    let mut full = [false; 64];
    for x in 0..count[0] {
        for y in 0..count[1] {
            for z in 0..count[2] {
                let id = world.get(low[0] + x, low[1] + y, low[2] + z);
                if id != BlockId::AIR {
                    if !stops_light(id) {
                        return false;
                    }
                    full[at([x, y, z])] = true;
                }
            }
        }
    }
    for x in 0..count[0] {
        for y in 0..count[1] {
            for z in 0..count[2] {
                let c = [x, y, z];
                if !full[at(c)] {
                    continue;
                }
                for i in 0..3 {
                    // Un rayon parti du sommet ne sort par la face du haut de l'axe que s'il
                    // monte sur cet axe et que le sommet est en deçà de cette face ; de même
                    // en bas.
                    let cell = (low[i] + c[i]) as f32;
                    let exits = [
                        (1, ways[i].0 && a[i] < cell + 1.0),
                        (-1, ways[i].1 && a[i] > cell),
                    ];
                    for (step, can) in exits {
                        let mut next = c;
                        next[i] += step;
                        if can && inside(next) && !full[at(next)] {
                            return false;
                        }
                    }
                }
            }
        }
    }
    true
}

/// Un faisceau droit de `from` à `to` (`BOLT_BEAM`), de demi-largeur `half` (blocs).
fn beam(from: Vec3, to: Vec3, color: [f32; 3], force_a: f32, force_b: f32, half: f32) -> BoltSeg {
    BoltSeg {
        a: [from.x, from.y, from.z, minelib_render::BOLT_BEAM],
        b: [to.x, to.y, to.z, minelib_render::BOLT_BEAM],
        color,
        force_a,
        force_b,
        width_a: half,
        width_b: half,
        screen: 0.0,
    }
}

/// De combien (seizièmes) la machine fixée par `mount` en `p` avance vers ce qui la porte
/// (`registry::machine_gap`, d'où part aussi sa boîte : on vise ce qu'on voit).
fn gap_to_support(world: &World, p: [i32; 3], mount: u8) -> f32 {
    let n = registry::machine_normal(mount);
    let support = world.get(p[0] - n[0], p[1] - n[1], p[2] - n[2]);
    f32::from(registry::machine_gap(support, mount))
}

/// Le sens (`Machine::yaw`) d'une machine fixée par `mount` dont le devant doit regarder au
/// plus près de `want`.
pub fn yaw_for(mount: u8, want: Vec3) -> u8 {
    (0..registry::MACHINE_YAWS)
        .map(|y| (y, vec3(registry::machine_front(mount, y)).dot(want)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map_or(0, |b| b.0)
}

/// « Les machines peuvent aussi se poser contre le mur et être allongées et collées contre la
/// poutre de scène, peu importe le sens » : la face et le sens d'une machine posée sur la face
/// de normale `normal` d'un bloc, par quelqu'un qui regarde vers `look` et vise le point
/// `point` de cette face. Sur un dessus ou un dessous (au sol, suspendue) : son devant tourné
/// vers lui. Contre un côté : allongée, son devant vers le bord de la face le plus proche du
/// point visé (le haut, le bas, un côté) ; au milieu de la face : vers le haut.
pub fn placed(normal: [i32; 3], look: Vec3, point: Vec3, block: [i32; 3]) -> (u8, u8) {
    let mount = registry::machine_mount(normal);
    let n = vec3(normal);
    let want = if normal[1] != 0 {
        Vec3::new(-look.x, 0.0, -look.z)
    } else {
        // Le point visé, compté du milieu de la face.
        let center = vec3(block) + Vec3::splat(0.5) + n * 0.5;
        let off = point - center;
        let off = off - n * off.dot(n);
        if off.abs().max_element() < 0.15 {
            Vec3::Y
        } else {
            off
        }
    };
    (mount, yaw_for(mount, want))
}

fn lyre_base() -> [Part; 3] {
    [
        // Le socle, sa platine tournante, son afficheur.
        ([-5.0, 0.0, -5.0], [5.0, 3.0, 5.0], CASE, false),
        ([-3.6, 3.0, -3.6], [3.6, LYRE_TURNTABLE, 3.6], CASE_LIGHT, false),
        ([-2.0, 0.9, 5.0], [2.0, 2.1, 5.15], [70, 150, 255], true),
    ]
}

/// La fourche (repère de la platine) : sa traverse et ses deux bras.
const LYRE_YOKE: [Part; 3] = [
    ([-4.7, 0.0, -1.6], [4.7, 0.9, 1.6], CASE_LIGHT, false),
    ([-4.7, 0.9, -1.4], [-3.6, 7.0, 1.4], CASE, false),
    ([3.6, 0.9, -1.4], [4.7, 7.0, 1.4], CASE, false),
];

/// La tête (repère de son axe) : son corps, la bague de sa lentille, sa lentille (allumée de
/// sa couleur, d'autant plus vive qu'elle éclaire fort).
fn lyre_head_parts(color: [f32; 3], dim: f32) -> [Part; 4] {
    let glass = if dim > 0.0 {
        srgb8(color.map(|c| (0.35 + 0.65 * dim) * (0.25 + 0.75 * c)))
    } else {
        [28, 34, 48]
    };
    [
        ([-3.5, -2.8, -2.8], [3.5, 3.2, 2.8], CASE, false),
        ([-3.5, -1.6, -3.1], [3.5, 1.6, -2.8], CASE_DARK, false),
        ([-2.7, 3.2, -2.7], [2.7, 3.8, 2.7], STEEL, false),
        ([-2.0, 3.8, -2.0], [2.0, LYRE_LENS, 2.0], glass, dim > 0.0),
    ]
}

/// Le pied du laser et son étrier.
const LASER_BASE: [Part; 3] = [
    ([-4.0, 0.0, -3.0], [4.0, 1.2, 3.0], CASE_LIGHT, false),
    ([-5.6, 1.2, -1.0], [-4.6, 7.4, 1.0], STEEL, false),
    ([4.6, 1.2, -1.0], [5.6, 7.4, 1.0], STEEL, false),
];

/// Le boîtier du laser (repère de son axe) : sa façade, sa fenêtre de sortie, l'étiquette
/// d'avertissement, son voyant, ses ailettes à l'arrière.
fn laser_parts(color: [f32; 3], on: bool) -> [Part; 8] {
    let window = if on { srgb8(color) } else { [40, 14, 14] };
    [
        ([-4.5, -2.6, -5.5], [4.5, 2.6, 5.5], CASE_DARK, false),
        ([-4.5, -2.6, 5.5], [4.5, 2.6, 5.8], CASE_LIGHT, false),
        ([-1.7, -0.9, 5.8], [1.7, 0.9, 6.0], window, on),
        ([-3.9, -2.2, 5.8], [-2.3, -0.9, 5.9], [232, 196, 40], false),
        ([2.7, 1.3, 5.8], [3.4, 2.0, 5.95], [255, 40, 30], on),
        ([-3.6, 1.2, -6.0], [3.6, 1.8, -5.5], CASE, false),
        ([-3.6, -0.3, -6.0], [3.6, 0.3, -5.5], CASE, false),
        ([-3.6, -1.8, -6.0], [3.6, -1.2, -5.5], CASE, false),
    ]
}

/// Le pied du stroboscope et son étrier.
const STROBE_BASE: [Part; 3] = [
    ([-3.0, 0.0, -2.0], [3.0, 1.2, 2.0], CASE_LIGHT, false),
    ([-6.6, 1.2, -0.8], [-5.6, 8.0, 0.8], STEEL, false),
    ([5.6, 1.2, -0.8], [6.6, 8.0, 0.8], STEEL, false),
];

/// Le caisson du stroboscope (repère de son axe) : son réflecteur et son tube, qui
/// s'allument à l'éclat.
fn strobe_parts(color: [f32; 3], flash: f32) -> [Part; 3] {
    let lit = flash > 0.0;
    let k = 0.5 + 0.5 * flash.clamp(0.0, 1.0);
    let (mirror, tube) = if lit {
        (srgb8(color.map(|c| c * k)), srgb8(color.map(|c| (c * k + 0.3).min(1.0))))
    } else {
        ([150, 156, 168], [214, 218, 228])
    };
    [
        ([-5.5, -3.4, -1.8], [5.5, 3.4, 1.8], CASE, false),
        ([-4.9, -2.8, 1.8], [4.9, 2.8, 2.0], mirror, lit),
        ([-4.5, -0.45, 2.0], [4.5, 0.45, 2.4], tube, lit),
    ]
}

/// Ce qu'on a cliqué sur la page d'une machine.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Preset(u8),
    Color(u8),
    Close,
    /// (v405) « Tester » : la machine marche `TEST_S` secondes avec ses réglages, même sans
    /// vidéo.
    Test,
    /// (v447) Une lyre : le programme d'avant (−1) ou d'après (1) dans l'ordre de la page.
    Step(i8),
    /// (v447) Une lyre : ouvre ou referme la liste de ses programmes.
    List,
}

/// (v405) « Ajoute un bouton test aux machines de scène pour les voir bouger et s'allumer même
/// sans vidéo pendant 20 secondes avec leurs réglages » (Viendax, 29 novembre, 19 h 04).
pub const TEST_S: f32 = 20.0;

/// (v447) Le programme d'après (`by` 1) ou d'avant (−1) `preset` dans l'ordre de la page
/// (`program_order` : pour la lyre, les « … sync » d'abord), en boucle.
pub fn step_program(kind: MachineKind, preset: u8, by: i8) -> u8 {
    let order = program_order(kind);
    let n = order.len() as i32;
    let i = order.iter().position(|p| *p == preset).unwrap_or(0) as i32;
    order[(i + i32::from(by)).rem_euclid(n) as usize]
}

/// (v447) Les deux titres de la liste des programmes d'une lyre : les « … sync » d'abord, puis
/// les autres.
pub const LIST_SYNC: &str = "Synchronisés : le sol à 16 blocs devant la télé";
pub const LIST_OTHERS: &str = "Autres programmes";

type Rect = (f32, f32, f32, f32);

/// La page d'une machine : une seule page, ses programmes sur une rangée, ses couleurs sur
/// une autre. Rectangles (x, y, largeur, hauteur) en pixels. (v447) Une lyre a 26 programmes :
/// sur sa rangée, « < », son programme, « > » et « Liste », qui montre à la place des réglages
/// de sa lumière la liste de tous ses programmes, les « … sync » d'abord.
pub struct Page {
    pub s: f32,
    pub panel: Rect,
    /// Les boutons des programmes, avec leur numéro (`Machine::preset`) : sur la rangée
    /// (laser, stroboscope) ; (v447) pour une lyre, ceux de sa liste, dans l'ordre de
    /// `program_order`, qui ne comptent que la liste ouverte.
    pub presets: Vec<(u8, Rect)>,
    /// (v447) Une lyre : « < », le bouton de son programme, « > », « Liste » (ou « Lumière »).
    pub stepper: Option<[Rect; 4]>,
    /// (v447) Une lyre : où s'écrivent les deux titres de sa liste (`LIST_SYNC`, `LIST_OTHERS`).
    pub titles: Option<[(f32, f32); 2]>,
    pub colors: [Rect; 9],
    pub close: Rect,
    /// (v405) Le bouton « Tester », à gauche de « Fermer ».
    pub test: Rect,
    /// (v401) Une lyre : la place des réglages de sa lumière, sous ce qu'elle entend
    /// (`light_editor::Editor::lyre_panel`) ; (v447) celle de la liste de ses programmes quand
    /// elle est ouverte. (v416) Un laser, (v419) un stroboscope : celle de son intensité
    /// (`light_editor::Editor::intensity_panel`).
    pub light: Option<Rect>,
}

/// (v401) Hauteur ajoutée à la page d'une lyre pour les réglages de sa lumière (pixels à
/// l'échelle 1) : quinze lignes, la page tient toujours dans la fenêtre ((v405) 346 sur 360).
const LYRE_PANEL_H: f32 = 196.0;
/// (v416) Hauteur ajoutée à la page d'un laser pour son intensité (pixels à l'échelle 1) :
/// deux lignes (le curseur, « Réinitialiser »). (v419) Celle d'un stroboscope aussi.
const INTENSITY_PANEL_H: f32 = 40.0;

fn inside(r: &Rect, c: (f32, f32)) -> bool {
    c.0 >= r.0 && c.0 < r.0 + r.2 && c.1 >= r.1 && c.1 < r.1 + r.3
}

impl Page {
    /// La page d'une machine de cette sorte dans une fenêtre de taille `size`.
    pub fn new(size: (f32, f32), kind: MachineKind) -> Self {
        let extra1 = match kind {
            MachineKind::Lyre => LYRE_PANEL_H,
            MachineKind::Laser | MachineKind::Strobe => INTENSITY_PANEL_H,
        };
        // (v517) L'échelle de l'interface en jeu, jamais plus que ce qui tient à l'écran (sur
        // téléphone, plus grande, la page d'une lyre le débordait).
        let s = crate::menu::echelle_jeu(size.1)
            .min((size.1 / (150.0 + extra1)).floor())
            .min((size.0 / 484.0).floor())
            .max(1.0);
        let extra = extra1 * s;
        // (Un nom de programme fait neuf lettres au plus, de 8 pixels : 72 par bouton.)
        // (v405) 150 de haut (136 avant) : ce qu'elle entend tient sur deux lignes, au-dessus des
        // boutons « Tester » et « Fermer ».
        let (w, h) = (484.0 * s, 150.0 * s + extra);
        let (x, y) = (((size.0 - w) / 2.0).round(), ((size.1 - h) / 2.0).round());
        let (pad, gap) = (10.0 * s, 4.0 * s);
        let row = y + 40.0 * s;
        let light = (extra > 0.0).then_some((x + pad, y + 130.0 * s, w - 2.0 * pad, h - 160.0 * s));
        let (presets, stepper, titles) = match (kind, light) {
            (MachineKind::Lyre, Some(area)) => {
                // La rangée : « < », le programme, « > », « Liste ».
                let (arrow, list_w, bh) = (24.0 * s, 96.0 * s, 18.0 * s);
                let prev = (x + pad, row, arrow, bh);
                let list = (x + w - pad - list_w, row, list_w, bh);
                let next = (list.0 - gap - arrow, row, arrow, bh);
                let name = (prev.0 + arrow + gap, row, next.0 - gap - (prev.0 + arrow + gap), bh);
                // La liste, à la place des réglages de la lumière : quatre colonnes ; un titre,
                // les « … sync », un titre, les autres.
                let cw = (area.2 - 3.0 * gap) / 4.0;
                let (bh, step, title_h) = (16.0 * s, 19.0 * s, 11.0 * s);
                let mut presets = Vec::new();
                let mut top = area.1;
                let mut titles = [(area.0, top); 2];
                let order = program_order(kind);
                let (sync, others): (Vec<u8>, Vec<u8>) = order.into_iter().partition(|p| *p >= FIRST_SYNC);
                for (k, group) in [sync, others].into_iter().enumerate() {
                    titles[k] = (area.0, top);
                    top += title_h;
                    for (i, preset) in group.iter().enumerate() {
                        let (c, r) = ((i % 4) as f32, (i / 4) as f32);
                        presets.push((*preset, (area.0 + c * (cw + gap), top + r * step, cw, bh)));
                    }
                    top += group.len().div_ceil(4) as f32 * step + gap;
                }
                (presets, Some([prev, name, next, list]), Some(titles))
            }
            _ => {
                let n = registry::presets_of(kind);
                let bw = (w - 2.0 * pad - f32::from(n - 1) * gap) / f32::from(n);
                let presets =
                    (0..n).map(|i| (i, (x + pad + f32::from(i) * (bw + gap), row, bw, 18.0 * s))).collect();
                (presets, None, None)
            }
        };
        let cw = (w - 2.0 * pad - 8.0 * gap) / 9.0;
        let colors = std::array::from_fn(|i| (x + pad + i as f32 * (cw + gap), y + 78.0 * s, cw, 18.0 * s));
        let close = (x + w - pad - 64.0 * s, y + h - 22.0 * s, 64.0 * s, 16.0 * s);
        let test = (close.0 - gap - 96.0 * s, close.1, 96.0 * s, close.3);
        Self {
            s,
            panel: (x, y, w, h),
            presets,
            stepper,
            titles,
            colors,
            close,
            test,
            light,
        }
    }

    /// Ce qu'il y a sous le curseur ; `list` : (v447) la liste des programmes d'une lyre est
    /// ouverte.
    pub fn pick(&self, cursor: (f32, f32), list: bool) -> Option<Pick> {
        let inside = |r: &Rect| inside(r, cursor);
        if let Some([prev, name, next, toggle]) = &self.stepper {
            if inside(prev) {
                return Some(Pick::Step(-1));
            }
            if inside(next) {
                return Some(Pick::Step(1));
            }
            if inside(name) || inside(toggle) {
                return Some(Pick::List);
            }
        }
        if self.stepper.is_none() || list {
            if let Some((preset, _)) = self.presets.iter().find(|(_, r)| inside(r)) {
                return Some(Pick::Preset(*preset));
            }
        }
        if let Some(i) = self.colors.iter().position(inside) {
            return Some(Pick::Color(i as u8));
        }
        if inside(&self.test) {
            return Some(Pick::Test);
        }
        inside(&self.close).then_some(Pick::Close)
    }

    /// Le curseur est-il sur la page ?
    pub fn over(&self, cursor: (f32, f32)) -> bool {
        inside(&self.panel, cursor)
    }

    /// Dessine la page de la machine `m` ; `note` : ce qu'elle entend (une ligne) ; `auto` :
    /// les couleurs automatiques du moment ; `test` : (v405) les secondes de test qui restent ;
    /// `list` : (v447) la liste des programmes d'une lyre est ouverte (dessinée à la place des
    /// réglages de sa lumière).
    #[allow(clippy::too_many_arguments)]
    pub fn draw(
        &self,
        ui: &mut Ui,
        m: Machine,
        cursor: Option<(f32, f32)>,
        note: &str,
        auto: Palette,
        test: Option<f32>,
        list: bool,
    ) {
        let s = self.s;
        let (x, y, w, h) = self.panel;
        const INK: [f32; 4] = [0.92, 0.93, 0.96, 1.0];
        const DIM: [f32; 4] = [0.55, 0.58, 0.66, 1.0];
        const GOLD: [f32; 4] = [1.0, 0.78, 0.25, 1.0];
        const ON: [f32; 4] = [0.16, 0.34, 0.75, 1.0];
        const HOT: [f32; 4] = [0.16, 0.17, 0.22, 1.0];
        const OFF: [f32; 4] = [0.085, 0.09, 0.115, 1.0];
        ui.rect(x - s, y - s, w + 2.0 * s, h + 2.0 * s, [0.3, 0.32, 0.38, 1.0]);
        ui.rect(x, y, w, h, [0.035, 0.037, 0.047, 0.97]);
        let title = match m.kind {
            MachineKind::Lyre => "Lyre",
            MachineKind::Laser => "Laser",
            MachineKind::Strobe => "Stroboscope",
        };
        ui.text(x + 10.0 * s, y + 8.0 * s, 2.0 * s, INK, title);
        let named = format!("Programme : {}", preset_name(m.kind, m.preset));
        ui.text(x + 10.0 * s, y + 29.0 * s, s, DIM, named);
        let hot = |r: &Rect| cursor.is_some_and(|c| inside(r, c));
        let button = |ui: &mut Ui, r: &Rect, label: &str, on: bool| {
            let back = if on {
                ON
            } else if hot(r) {
                HOT
            } else {
                OFF
            };
            ui.rect(r.0, r.1, r.2, r.3, back);
            let tw = Ui::text_width(label, s);
            ui.text(r.0 + (r.2 - tw) / 2.0, r.1 + (r.3 - 8.0 * s) / 2.0, s, if on { INK } else { DIM }, label);
        };
        match (&self.stepper, &self.titles) {
            (Some([prev, name, next, toggle]), Some(titles)) => {
                button(ui, prev, "<", false);
                button(ui, name, preset_name(m.kind, m.preset), true);
                button(ui, next, ">", false);
                button(ui, toggle, if list { "Lumière" } else { "Liste" }, list);
                if list {
                    for ((tx, ty), t) in titles.iter().zip([LIST_SYNC, LIST_OTHERS]) {
                        ui.text(*tx, *ty + s, s, GOLD, t);
                    }
                    for (preset, r) in &self.presets {
                        button(ui, r, preset_name(m.kind, *preset), *preset == m.preset);
                    }
                }
            }
            _ => {
                for (preset, r) in &self.presets {
                    button(ui, r, preset_name(m.kind, *preset), *preset == m.preset);
                }
            }
        }
        let named = format!("Couleur : {}", COLOR_NAMES[usize::from(m.color).min(8)]);
        ui.text(x + 10.0 * s, y + 67.0 * s, s, DIM, named);
        for (i, r) in self.colors.iter().enumerate() {
            let on = usize::from(m.color) == i;
            if on || hot(r) {
                let c = if on { GOLD } else { [0.45, 0.48, 0.56, 1.0] };
                ui.rect(r.0 - s, r.1 - s, r.2 + 2.0 * s, r.3 + 2.0 * s, c);
            }
            // La pastille : la couleur ; « Auto » montre celles de la vidéo, l'arc-en-ciel
            // ses bandes.
            let bands: Vec<[f32; 3]> = match i {
                0 => auto.colors[..auto.count.clamp(1, 3)].to_vec(),
                8 => (0..6).map(|k| rgb_of(k as f32 / 6.0, 1.0, 1.0)).collect(),
                _ => vec![FIXED[i - 1]],
            };
            let bw = r.2 / bands.len() as f32;
            for (k, c) in bands.iter().enumerate() {
                let c = lin(*c);
                ui.rect(r.0 + k as f32 * bw, r.1, bw, r.3, [c[0], c[1], c[2], 1.0]);
            }
            // « Auto » : écrit sur sa pastille (les couleurs de la vidéo dessous).
            if i == 0 {
                let tw = Ui::text_width("Auto", s);
                let (tx, ty) = (r.0 + (r.2 - tw) / 2.0, r.1 + (r.3 - 8.0 * s) / 2.0);
                ui.rect(tx - 2.0 * s, ty - s, tw + 4.0 * s, 10.0 * s, [0.0, 0.0, 0.0, 0.6]);
                ui.text(tx, ty, s, INK, "Auto");
            }
        }
        // Ce qu'elle entend : (v405) sur deux lignes au plus (une phrase longue ne passe plus
        // sous les boutons ni hors de la page).
        let most = ((w - 20.0 * s) / (8.0 * s)).floor().max(8.0) as usize;
        let mut lines: Vec<String> = vec![String::new()];
        for word in minelib_render::tr(note).split(' ') {
            let line = lines.last_mut().expect("une ligne");
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > most {
                lines.push(word.to_string());
            } else {
                if !line.is_empty() {
                    line.push(' ');
                }
                line.push_str(word);
            }
        }
        for (k, line) in lines.into_iter().take(2).enumerate() {
            ui.text(x + 10.0 * s, y + (104.0 + 10.0 * k as f32) * s, s, DIM, line);
        }
        // (v401) Une lyre : un filet au-dessus des réglages de sa lumière (dessinés ensuite,
        // `Session::machine_page_ui`) ou (v447) de la liste de ses programmes.
        if let Some(r) = self.light {
            ui.rect(r.0, r.1 - 5.0 * s, r.2, s, [0.2, 0.21, 0.27, 1.0]);
        }
        let r = self.close;
        ui.rect(r.0, r.1, r.2, r.3, if hot(&r) { [0.2, 0.21, 0.27, 1.0] } else { [0.11, 0.115, 0.15, 1.0] });
        let tw = Ui::text_width("Fermer", s);
        ui.text(r.0 + (r.2 - tw) / 2.0, r.1 + (r.3 - 8.0 * s) / 2.0, s, INK, "Fermer");
        // (v405) « Tester » ; pendant le test, les secondes qui restent (un clic l'arrête).
        let r = self.test;
        let back = match (test.is_some(), hot(&r)) {
            (true, _) => ON,
            (false, true) => [0.2, 0.21, 0.27, 1.0],
            (false, false) => [0.11, 0.115, 0.15, 1.0],
        };
        ui.rect(r.0, r.1, r.2, r.3, back);
        let label = match test {
            Some(t) => format!("Test : {} s", t.ceil().max(1.0) as u32),
            None => "Tester".to_string(),
        };
        let tw = Ui::text_width(&label, s);
        ui.text(r.0 + (r.2 - tw) / 2.0, r.1 + (r.3 - 8.0 * s) / 2.0, s, INK, label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(kind: MachineKind, preset: u8, color: u8, yaw: u8) -> Found {
        Found {
            pos: [4, 11, 4],
            machine: Machine { kind, preset, color, mount: 0, yaw },
            gap: 0.0,
        }
    }

    /// Un sol plein (son dessus à y = 11), plus large que la portée d'un laser.
    fn world() -> World {
        let mut w = World::new(0);
        for cz in -6..6 {
            for cx in -6..6 {
                w.insert_empty(ChunkPos { x: cx, z: cz });
            }
        }
        for z in -96..96 {
            for x in -96..96 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        w
    }

    /// Des graves qui cognent deux fois par seconde (120 temps par minute) sur un fond
    /// régulier, comme la page les dit (une échelle de décibels, 25 fois par seconde).
    fn kick(i: usize) -> [u8; 3] {
        let t = i as f32 / 25.0;
        let since = (t * 2.0).fract() / 2.0;
        let bass = 150.0 + 70.0 * (-since * 14.0).exp() + 4.0 * (t * 9.1).sin();
        [bass as u8, (140.0 + 10.0 * (t * 3.0).sin()) as u8, (90.0 + 20.0 * (t * 5.0).sin()) as u8]
    }

    /// « Se synchronisent avec le son des télés » : l'oreille trouve les temps forts des
    /// graves (un par coup, ni plus ni moins), leur tempo, et rend des niveaux de 0 à 1 ; le
    /// silence, ou plus rien de la page, et il n'y a plus de musique.
    #[test]
    fn the_ear_finds_the_beat_of_the_bass() {
        let mut ear = Ear::default();
        assert!(ear.sound().is_none());
        let mut beats_at = Vec::new();
        let mut last = 0;
        for i in 0..250 {
            ear.tick(0.04);
            ear.hear(kick(i), 0.04);
            let s = ear.sound().expect("on entend");
            for v in [s.bass, s.mid, s.treble, s.beat] {
                assert!((0.0..=1.0).contains(&v), "{s:?}");
            }
            if s.beats != last {
                last = s.beats;
                beats_at.push(i);
                assert!(s.beat > 0.99);
            }
        }
        // Dix secondes à 120 : vingt coups (les premiers, avant d'avoir une moyenne, peuvent
        // manquer). (v443) Et un de plus, compté d'office à la première image : le tempo part
        // seul avant tout temps fort entendu (`Ear::tick`).
        assert!((18..=21).contains(&beats_at.len()), "{beats_at:?}");
        for w in beats_at.windows(2) {
            assert!((12..=13).contains(&(w[1] - w[0])), "{beats_at:?}");
        }
        let s = ear.sound().unwrap();
        assert!((s.bpm - 120.0).abs() < 8.0, "{}", s.bpm);
        // Un son continu, sans coup : aucun temps fort entendu. (v443) Le tempo continue seul
        // (120 par minute avant tout temps fort entendu) : huit secondes, seize temps, plus
        // celui de la première image.
        let mut flat = Ear::default();
        for i in 0..200 {
            flat.tick(0.04);
            flat.hear([160 + (i % 3) as u8, 150, 100], 0.04);
        }
        assert!(
            (16..=17).contains(&flat.sound().unwrap().beats),
            "{:?}",
            flat.sound()
        );
        assert_eq!(flat.sound().unwrap().bpm, 120.0);
        // La page dit le silence (la vidéo en pause) : plus de musique au bout d'une seconde.
        for _ in 0..30 {
            ear.tick(0.04);
            ear.hear([0; 3], 0.04);
        }
        assert!(ear.sound().is_none());
        // Elle ne dit plus rien du tout (page fermée) : plus de musique en une demi-seconde.
        let mut gone = Ear::default();
        for i in 0..50 {
            gone.tick(0.04);
            gone.hear(kick(i), 0.04);
        }
        assert!(gone.sound().is_some());
        for _ in 0..40 {
            gone.tick(1.0 / 60.0);
        }
        assert!(gone.sound().is_none());
        // Sans musique : un tempo tranquille, le même pour tous à la même heure.
        let (a, b) = (Sound::idle(1234.5), Sound::idle(1234.5));
        assert_eq!(a, b);
        assert_eq!(a.bpm, IDLE_BPM);
        assert_eq!(Sound::idle(10.0 * 60.0 / f64::from(IDLE_BPM) + 0.001).beats, 10);
    }

    /// Ce que la page d'un écran a dit pendant sept secondes d'un morceau à 120 temps par
    /// minute (relevé dans Chromium, 25 niveaux par seconde : graves, médiums, aigus).
    const HEARD: [[u8; 3]; 172] = [
        [236, 47, 0], [237, 51, 0], [233, 51, 0], [225, 51, 0], [215, 137, 119], [204, 125, 103],
        [193, 106, 76], [182, 85, 46], [170, 64, 15], [159, 52, 0], [156, 123, 1], [255, 96, 0],
        [244, 71, 0], [238, 60, 0], [234, 56, 0], [228, 54, 0], [218, 140, 123], [207, 136, 116],
        [197, 119, 92], [187, 97, 63], [176, 75, 32], [164, 55, 4], [154, 51, 0], [124, 72, 0],
        [249, 64, 0], [244, 59, 0], [236, 56, 0], [232, 54, 0], [224, 52, 0], [211, 137, 119],
        [202, 127, 101], [192, 106, 74], [182, 85, 45], [170, 63, 14], [159, 52, 0], [131, 189, 2],
        [108, 179, 0], [252, 153, 0], [236, 127, 0], [231, 105, 0], [225, 86, 0], [218, 128, 109],
        [210, 132, 111], [199, 114, 88], [187, 93, 59], [176, 72, 28], [166, 54, 2], [155, 52, 0],
        [122, 188, 0], [103, 178, 0], [249, 153, 0], [231, 128, 0], [224, 106, 0], [223, 87, 0],
        [218, 71, 0], [211, 127, 104], [200, 115, 89], [190, 95, 63], [179, 74, 34], [167, 55, 5],
        [156, 52, 0], [123, 179, 0], [94, 178, 0], [246, 151, 0], [239, 126, 0], [231, 105, 0],
        [224, 87, 0], [215, 153, 127], [206, 136, 113], [195, 117, 87], [184, 94, 57],
        [173, 72, 26], [162, 55, 1], [157, 159, 105], [124, 184, 72], [131, 167, 39],
        [239, 141, 13], [225, 116, 3], [223, 94, 0], [218, 80, 0], [210, 136, 106], [200, 123, 90],
        [190, 102, 64], [178, 79, 34], [167, 59, 5], [156, 52, 0], [123, 94, 0], [91, 128, 0],
        [211, 108, 0], [228, 90, 0], [222, 75, 0], [219, 64, 0], [213, 153, 127], [203, 141, 112],
        [194, 120, 86], [184, 97, 57], [173, 75, 26], [161, 55, 1], [154, 152, 132],
        [121, 194, 99], [96, 181, 66], [246, 154, 34], [232, 129, 17], [225, 106, 9], [218, 86, 4],
        [209, 131, 105], [200, 119, 87], [189, 99, 61], [179, 78, 32], [167, 58, 4], [156, 52, 0],
        [123, 56, 5], [90, 136, 3], [146, 125, 1], [219, 109, 0], [215, 95, 0], [216, 83, 0],
        [210, 152, 132], [203, 139, 115], [194, 117, 88], [183, 95, 58], [173, 72, 27],
        [162, 54, 1], [148, 142, 140], [115, 175, 107], [86, 165, 74], [234, 138, 41],
        [208, 113, 20], [219, 94, 9], [216, 79, 3], [207, 127, 100], [199, 118, 86], [189, 97, 61],
        [178, 76, 32], [167, 56, 4], [156, 51, 0], [123, 51, 34], [91, 159, 27], [109, 147, 21],
        [228, 127, 15], [215, 109, 10], [215, 92, 6], [214, 145, 130], [205, 132, 114],
        [195, 114, 88], [184, 92, 58], [173, 69, 27], [162, 53, 1], [147, 139, 153],
        [114, 138, 120], [82, 142, 87], [214, 117, 54], [227, 91, 26], [219, 75, 12], [215, 64, 4],
        [208, 129, 106], [199, 114, 87], [189, 94, 61], [178, 73, 31], [167, 55, 4], [156, 52, 0],
        [123, 51, 54], [90, 176, 44], [81, 163, 35], [239, 138, 27], [221, 116, 19], [216, 97, 12],
        [215, 148, 135], [206, 135, 118], [195, 113, 90], [184, 92, 60], [173, 70, 28],
    ];

    /// Sur ce que dit une vraie page (le script des écrans, joué dans Chromium sur un morceau
    /// à 120 temps par minute) : un temps fort par coup de grosse caisse, à son tempo.
    #[test]
    fn the_ear_follows_what_a_real_page_says() {
        let mut ear = Ear::default();
        let mut beats_at = Vec::new();
        let mut last = 0;
        for (i, bands) in HEARD.iter().enumerate() {
            ear.tick(0.04);
            ear.hear(*bands, 0.04);
            let s = ear.sound().expect("on entend");
            if s.beats != last {
                last = s.beats;
                beats_at.push(i);
            }
        }
        // Sept secondes : treize coups après le premier (qui arrive avant toute moyenne ;
        // (v443) compté d'office à la première image, voir `Ear::tick`).
        assert_eq!(beats_at.len(), 14, "{beats_at:?}");
        for w in beats_at.windows(2) {
            assert!((11..=14).contains(&(w[1] - w[0])), "{beats_at:?}");
        }
        let s = ear.sound().unwrap();
        assert!((s.bpm - 120.0).abs() < 12.0, "{}", s.bpm);
    }

    /// (v443) « Les machines qui font de la lumière, ça arrive qu'elles arrêtent de bouger /
    /// changer d'état […] ça ne doit pas arriver » : une musique dont les graves ne bondissent
    /// plus (basse tenue, plafonnée par la page) ne fige plus rien. Le tempo entendu avant
    /// continue seul, et tout ce qui avance avec les temps forts avance : la Grille du laser,
    /// le programme Auto, les Saccades de la lyre, le stroboscope « Au rythme ».
    #[test]
    fn a_music_without_heard_beats_never_freezes_the_machines() {
        // Quatre secondes de coups à 150 par minute (un toutes les dix images de 40 ms).
        let mut ear = Ear::default();
        for i in 0..100usize {
            ear.tick(0.04);
            let since = (i % 10).min(8) as u8;
            ear.hear([250 - 12 * since, 120, 80], 0.04);
        }
        let s = ear.sound().expect("on entend");
        assert!((s.bpm - 150.0).abs() < 10.0, "{}", s.bpm);
        // Puis la basse tenue, au plafond de la page : plus aucun bond. Vingt secondes, à 144
        // images par seconde, un niveau toutes les 40 ms.
        let grid = found(MachineKind::Laser, 4, 0, 0).machine;
        let auto = found(MachineKind::Laser, 0, 0, 0).machine;
        let jerks = found(MachineKind::Lyre, 4, 0, 0).machine;
        let strobe = found(MachineKind::Strobe, 0, 0, 0).machine;
        let (mut beats_at, mut last) = (Vec::new(), s.beats);
        let mut grids = std::collections::HashSet::new();
        let mut programs = std::collections::HashSet::new();
        let mut aims = std::collections::HashSet::new();
        let (mut flashes, mut lit, mut longest_still) = (0, false, 0.0f32);
        let (mut still, mut heard_in) = (0.0f32, 0.0f32);
        let dt = 1.0 / 144.0;
        for i in 0..(20 * 144) {
            ear.tick(dt);
            heard_in -= dt;
            if heard_in <= 0.0 {
                heard_in += 0.04;
                ear.hear([255, 200, 150], 0.04);
            }
            let s = ear.sound().expect("on entend toujours");
            still += dt;
            if s.beats != last {
                last = s.beats;
                beats_at.push(i);
                longest_still = longest_still.max(still);
                still = 0.0;
            }
            let on: Vec<(i32, i32)> = laser_rays(grid, 0.0, &s, 7)
                .iter()
                .map(|(d, ..)| ((d.x * 100.0) as i32, (d.y * 100.0) as i32))
                .collect();
            grids.insert(on);
            programs.insert(program(auto, &s, 7));
            let (pan, tilt, _) = lyre_aim(jerks, 0.0, &s, 7);
            aims.insert(((pan * 100.0) as i32, (tilt * 100.0) as i32));
            let flash = strobe_flash(strobe, 0.0, &s) > 0.0;
            if flash && !lit {
                flashes += 1;
            }
            lit = flash;
        }
        // Vingt secondes à 150 par minute : cinquante temps. Le premier est entendu (la basse
        // monte d'un coup) ; le suivant, attendu 0,4 s après, est compté avec un quart de temps
        // de retard ; puis tous à leur heure, sur la grille du premier (0,4 s : 57 ou 58
        // images). Jamais plus d'un temps et quart sans rien.
        assert!((48..=51).contains(&beats_at.len()), "{beats_at:?}");
        assert_eq!(beats_at[0], 0, "{beats_at:?}");
        assert!((71..=73).contains(&beats_at[1]), "{beats_at:?}");
        for (k, at) in beats_at.iter().enumerate().skip(2) {
            let due = k as f32 * 0.4 * 144.0;
            assert!(
                (*at as f32 - due).abs() <= 2.0,
                "temps {k} : image {at}, attendu {due} ; {beats_at:?}"
            );
        }
        assert!(longest_still <= 0.4 * 1.25 + 0.05, "{longest_still}");
        assert!(
            grids.len() >= 8,
            "la Grille ne change pas : {}",
            grids.len()
        );
        assert!(
            programs.len() >= 3,
            "le programme Auto ne change pas : {programs:?}"
        );
        assert!(
            aims.len() >= 20,
            "les Saccades restent au même endroit : {}",
            aims.len()
        );
        assert!(
            flashes >= 45,
            "le stroboscope « Au rythme » reste éteint : {flashes}"
        );
        // Un temps fort entendu de nouveau recale le tempo sans compter deux fois : le coup qui
        // arrive juste après un temps compté à vide est le même temps.
        let mut ear = Ear::default();
        for i in 0..100usize {
            ear.tick(0.04);
            let since = (i % 10).min(8) as u8;
            ear.hear([250 - 12 * since, 120, 80], 0.04);
        }
        // Un coup manque (la basse reste basse), le suivant revient à son heure.
        let before = ear.sound().unwrap().beats;
        for i in 0..20usize {
            ear.tick(0.04);
            let x = if i < 10 {
                154
            } else {
                250 - 12 * ((i % 10).min(8) as u8)
            };
            ear.hear([x, 120, 80], 0.04);
        }
        assert_eq!(
            ear.sound().unwrap().beats,
            before + 2,
            "un temps compté à vide, puis le coup entendu"
        );
        assert!((ear.sound().unwrap().bpm - 150.0).abs() < 10.0);
    }

    fn image(w: u32, h: u32, color: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
        let mut px = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h {
            for x in 0..w {
                let [r, g, b] = color(x, y);
                px.extend([b, g, r, 255]);
            }
        }
        px
    }

    /// La teinte (0 … 1) d'une couleur, et si deux teintes sont proches (à `tol` près).
    fn hue(c: [f32; 3]) -> f32 {
        hsv(c)[0]
    }

    fn near_hue(a: f32, b: f32, tol: f32) -> bool {
        let d = (a - b).rem_euclid(1.0);
        d.min(1.0 - d) < tol
    }

    fn hue_of(c: [u8; 3]) -> f32 {
        hue(c.map(|v| f32::from(v) / 255.0))
    }

    /// (v398) « Les deux couleurs principales de la vidéo ne correspondent pas assez à la
    /// vidéo […] y'a du jaune alors que y'a pas de jaune sur l'image » (Viendax, 29 novembre,
    /// 16 h 06 et 16 h 13) : les couleurs les plus présentes, et seulement elles. Sur la
    /// pochette de sa vidéo (un fond bleu, une lueur cyan, un « 6 » violet), l'ancienne
    /// méthode donnait le bleu et sa complémentaire, un jaune orangé : plus jamais.
    #[test]
    fn the_colours_of_a_picture_are_its_main_colours_and_only_them() {
        let only = |p: &Palette, hues: &[f32], tol: f32| {
            p.colors[..p.count].iter().all(|c| hues.iter().any(|h| near_hue(hue(*c), *h, tol)))
        };
        // Deux tiers rouge, un tiers cyan : rouge, puis cyan.
        let p = palette_of(&image(96, 54, |x, _| if x < 64 { [230, 20, 20] } else { [20, 220, 230] }), 96, 54)
            .unwrap();
        assert_eq!(p.count, 2);
        assert!(near_hue(hue(p.colors[0]), 0.0, 0.03) && near_hue(hue(p.colors[1]), 0.5, 0.03), "{p:?}");
        // La pochette : un fond bleu nuit, une lueur cyan au milieu, un « 6 » violet, du
        // blanc (le titre) ; des bandes noires sur les côtés. Le bleu et le cyan : ni jaune,
        // ni orange (la complémentaire du bleu), ni blanc.
        let (bleu, cyan, violet) = ([20, 40, 140], [90, 215, 255], [130, 70, 235]);
        let cover = image(128, 72, |x, y| {
            let (dx, dy) = (x as f32 - 64.0, y as f32 - 36.0);
            match (x, y) {
                (0..=27 | 100..=127, _) => [8, 8, 10],
                _ if dx.hypot(dy) < 13.0 => cyan,
                (84..=95, 44..=58) => violet,
                (50..=78, 10..=13) => [250, 250, 250],
                _ => bleu,
            }
        });
        let p = palette_of(&cover, 128, 72).unwrap();
        assert!(near_hue(hue(p.colors[0]), hue_of(bleu), 0.03), "{p:?}");
        assert!(near_hue(hue(p.colors[1]), hue_of(cyan), 0.03), "{p:?}");
        assert!(only(&p, &[hue_of(bleu), hue_of(cyan), hue_of(violet)], 0.03), "{p:?}");
        // Une vidéo chaude, rouge et orange : rouge et orange, pas de cyan.
        let p = palette_of(&image(90, 50, |x, _| if x < 55 { [210, 25, 20] } else { [245, 140, 30] }), 90, 50)
            .unwrap();
        assert!(near_hue(hue(p.colors[0]), hue_of([210, 25, 20]), 0.03), "{p:?}");
        assert!(near_hue(hue(p.colors[1]), hue_of([245, 140, 30]), 0.03), "{p:?}");
        // Trois couleurs bien séparées et assez présentes : les trois.
        let p = palette_of(
            &image(90, 30, |x, _| match x {
                0..=44 => [240, 20, 20],
                45..=69 => [20, 230, 40],
                _ => [30, 40, 240],
            }),
            90,
            30,
        )
        .unwrap();
        assert_eq!(p.count, 3, "{p:?}");
        assert!(near_hue(hue(p.colors[0]), 0.0, 0.03), "{p:?}");
        assert!(only(&p, &[0.0, hue_of([20, 230, 40]), hue_of([30, 40, 240])], 0.03), "{p:?}");
        // Une seule couleur (du vert) : du vert, rien d'autre (avant : son magenta).
        let p = palette_of(&image(64, 36, |_, _| [30, 220, 40]), 64, 36).unwrap();
        assert!(only(&p, &[hue_of([30, 220, 40])], 0.02), "{p:?}");
        // Leur vivacité, un peu relevée (des lumières), mais pas tout au néon : une vidéo
        // pastel donne des lumières douces, à pleine valeur.
        let p = palette_of(&image(64, 36, |x, _| if x < 40 { [200, 120, 120] } else { [120, 190, 200] }), 64, 36)
            .unwrap();
        for (c, s0) in p.colors[..2].iter().zip([0.4f32, 0.4]) {
            let [_, s, v] = hsv(*c);
            assert!(s > s0 && s < 0.75 && v > 0.99, "{c:?}");
        }
        assert!(only(&p, &[hue_of([200, 120, 120]), hue_of([120, 190, 200])], 0.03), "{p:?}");
        // Gris, noir, blanc, ou un seul point de couleur : rien.
        assert_eq!(palette_of(&image(64, 36, |x, y| [(x * 3) as u8, (x * 3) as u8, (y * 7) as u8 / 100 + (x * 3) as u8]), 64, 36), None);
        assert_eq!(palette_of(&image(64, 36, |_, _| [0, 0, 0]), 64, 36), None);
        assert_eq!(palette_of(&image(64, 36, |x, y| if x == 3 && y == 3 { [255, 0, 0] } else { [200, 200, 200] }), 64, 36), None);
        assert_eq!(palette_of(&[], 0, 0), None);
        assert_eq!(palette_of(&[0; 16], 64, 36), None);
        // Aller et retour des couleurs (teinte, Oklab).
        for c in [[1.0, 0.0, 0.0], [0.2, 0.9, 0.4], [0.1, 0.3, 1.0], [0.9, 0.1, 0.8]] {
            let [h, s, v] = hsv(c);
            let back = rgb_of(h, s, v);
            assert!((0..3).all(|i| (back[i] - c[i]).abs() < 1e-4), "{c:?} → {back:?}");
            let back = srgb_of_lab(oklab(c.map(to_linear)));
            assert!((0..3).all(|i| (back[i] - c[i]).abs() < 2e-3), "{c:?} → {back:?}");
        }
    }

    /// (v398) Seulement l'image de la vidéo : sur une page de YouTube qui n'est pas en plein
    /// écran, les miniatures à droite (rouges et jaunes ici) ne comptent pas ; ni la barre de
    /// lecture rouge au bas de la vidéo, ni le titre en haut.
    #[test]
    fn the_colours_come_from_the_video_only() {
        let page = image(160, 90, |x, y| match (x, y) {
            (100.., _) => if y % 30 < 15 { [230, 30, 30] } else { [250, 210, 20] },
            (0..=99, 0..=5) => [235, 200, 30],
            (0..=99, 54..=56) => [255, 0, 0],
            (0..=99, 6..=56) => [30, 160, 90],
            _ => [15, 15, 15],
        });
        let video = Some([0.0, 0.0, 100.0 / 160.0, 57.0 / 90.0]);
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(1, &page, (160, 90), video);
        let p = seen.palette().unwrap();
        assert!(
            p.colors[..p.count].iter().all(|c| near_hue(hue(*c), hue_of([30, 160, 90]), 0.03)),
            "{p:?}"
        );
        // Sans dire où est la vidéo : toute la page (les miniatures s'en mêlent).
        let p = palette_of(&page, 160, 90).unwrap();
        assert!(p.colors[..p.count].iter().any(|c| near_hue(hue(*c), 0.0, 0.05)), "{p:?}");
        // La vidéo hors de la page (défilée) : rien de nouveau.
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(1, &page, (160, 90), Some([0.0, 0.0, 1.0, 0.0]));
        assert_eq!(seen.palette(), None);
        // L'état de la page dit où est sa vidéo.
        let s = r#"{"u":"x","t":1,"p":false,"vr":[0.1,0.05,0.7,0.6]}"#;
        assert_eq!(crate::screen::tests_page_video(s), Some([0.1, 0.05, 0.7, 0.6]));
        assert_eq!(crate::screen::tests_page_video(r#"{"vr":null}"#), None);
        assert_eq!(crate::screen::tests_page_video(r#"{"u":"x"}"#), None);
    }

    /// (v398) « Sur une vidéo avec une image fixe, ça a changé de couleur alors que l'image est
    /// fixe » : une image qui ne bouge pas garde exactement ses couleurs, même avec les
    /// boutons du lecteur qui vont et viennent par-dessus ; deux couleurs aussi présentes l'une
    /// que l'autre ne font pas de va-et-vient.
    #[test]
    fn a_still_picture_keeps_its_colours() {
        let still = |buttons: bool| {
            image(128, 72, |x, y| match (x, y) {
                (0..=27 | 100..=127, _) => [8, 8, 10],
                (_, 66..) if buttons => [255, 20, 20],
                (_, 0..=5) if buttons => [240, 240, 240],
                (40..=88, 20..=52) => [90, 215, 255],
                _ => [20, 40, 140],
            })
        };
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(1, &still(false), (128, 72), None);
        let first = seen.palette().unwrap();
        for v in 2..40 {
            seen.tick(0.2);
            seen.look(v, &still(v % 3 == 0), (128, 72), None);
            assert_eq!(seen.palette(), Some(first), "image {v}");
        }
        // Deux couleurs à égalité qui changent un peu de place à chaque image : la première
        // garde la sienne (pas de va-et-vient), à peine nuancée.
        let duel = |left: u32| image(100, 50, |x, _| if x < left { [200, 30, 160] } else { [40, 90, 230] });
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(1, &duel(50), (100, 50), None);
        let start = seen.palette().unwrap();
        for v in 2..30 {
            seen.tick(0.2);
            seen.look(v, &duel(if v % 2 == 0 { 46 } else { 54 }), (100, 50), None);
            let now = seen.palette().unwrap();
            for i in 0..2 {
                assert!(gap(now.colors[i], start.colors[i]) < 0.03, "image {v} : {now:?} / {start:?}");
            }
        }
    }

    /// (v398) Un changement de plan change les couleurs d'un coup (au regard suivant, cinq
    /// fois par seconde), chacune à la place de celle qui lui ressemble le plus ; une image
    /// noire (un fondu) garde les couleurs ; une vidéo en noir et blanc passe au blanc après
    /// une seconde.
    #[test]
    fn a_new_scene_changes_the_colours_at_once() {
        let two = |a: [u8; 3], b: [u8; 3], left: u32| image(96, 54, move |x, _| if x < left { a } else { b });
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(1, &two([20, 40, 200], [30, 200, 230], 64), (96, 54), None);
        let p = seen.palette().unwrap();
        assert!(near_hue(hue(p.colors[0]), hue_of([20, 40, 200]), 0.03), "{p:?}");
        // Le cyan devient le plus présent : chacun garde sa place (la lyre ne change pas de
        // couleur pour rien).
        seen.tick(0.2);
        seen.look(2, &two([20, 40, 200], [30, 200, 230], 30), (96, 54), None);
        let q = seen.palette().unwrap();
        assert!(near_hue(hue(q.colors[0]), hue_of([20, 40, 200]), 0.03), "{q:?}");
        assert!(near_hue(hue(q.colors[1]), hue_of([30, 200, 230]), 0.03), "{q:?}");
        // Un autre plan, rouge et vert : d'un coup.
        seen.tick(0.2);
        seen.look(3, &two([220, 30, 30], [40, 200, 60], 50), (96, 54), None);
        let r = seen.palette().unwrap();
        let hues = [hue_of([220, 30, 30]), hue_of([40, 200, 60])];
        for c in &r.colors[..2] {
            assert!(hues.iter().any(|h| near_hue(hue(*c), *h, 0.03)), "{r:?}");
        }
        // Un fondu au noir : les mêmes.
        for v in 4..20 {
            seen.tick(0.2);
            seen.look(v, &image(96, 54, |_, _| [3, 3, 3]), (96, 54), None);
        }
        assert_eq!(seen.palette(), Some(r));
        // Du noir et blanc : encore les mêmes un moment, puis du blanc.
        let grey = image(96, 54, |x, _| [(60 + x * 2) as u8; 3]);
        for v in 20..24 {
            seen.tick(0.2);
            seen.look(v, &grey, (96, 54), None);
        }
        assert_eq!(seen.palette(), Some(r));
        seen.tick(0.2);
        seen.look(24, &grey, (96, 54), None);
        assert_eq!(seen.palette(), Some(DEFAULT_PALETTE));
        assert!(DEFAULT_PALETTE.colors.iter().all(|c| *c == WHITE));
        // La même image n'est regardée qu'une fois.
        let mut seen = VideoColors::default();
        seen.tick(0.2);
        seen.look(7, &two([220, 30, 30], [40, 200, 60], 50), (96, 54), None);
        let a = seen.palette();
        seen.tick(0.2);
        seen.look(7, &two([20, 40, 200], [30, 200, 230], 64), (96, 54), None);
        assert_eq!(seen.palette(), a);
    }

    /// (v454) « Quand l'image est fixe et que c'est sombre comme ça, les lumières marron, noir ou
    /// blanc, mais pas ce que je vois là » ; « les 3 couleurs des règles qui tirent 3 couleurs » ;
    /// « y'a pas de noir en couleur de lumière » ; « violet foncé quand ça tire plus vers le
    /// violet foncé que marron » (Viendax, 6 décembre, de 1 h 17 à 1 h 40) : une pochette sombre
    /// sans couleur franche (refaite d'après la sienne) donne ses teintes en une demi-seconde, à
    /// la place des couleurs vives d'avant : le gris neutre, du blanc ; la fumée gris-bleu, un
    /// blanc froid ; la brume du bas, du brun (du violet si elle tire vers le violet) ; le noir,
    /// rien. Une image fixe les garde. Le grain d'une image grise ne fait pas de couleurs.
    #[test]
    fn a_dark_picture_without_colour_gives_its_own_tones() {
        // Des bandes noires sur les côtés, une fumée gris-bleu en haut, du gris neutre, des
        // rochers noirs au milieu en bas, une brume sombre dans les coins du bas.
        let cover = |haze: [u8; 3]| {
            image(320, 180, move |x, y| match (x, y) {
                (0..=69 | 250.., _) => [6, 6, 7],
                (_, 0..=69) => [62, 67, 72],
                (110..=210, 100..) => [10, 10, 10],
                (0..=109 | 211.., 105..) => haze,
                _ => [42, 42, 42],
            })
        };
        let (brown, purple) = ([38, 30, 22], [34, 24, 42]);
        // Aucune couleur franche : la règle des couleurs ne trouve rien (avant, les couleurs
        // d'avant restaient) ; ni en noir et blanc, ni toute noire.
        for haze in [brown, purple] {
            let p = picture(&cover(haze), 320, 180, None, &[]).unwrap();
            assert!(
                p.patches.is_empty() && !p.grey && !p.black && !p.tones.is_empty(),
                "{p:?}"
            );
            assert_eq!(palette_of(&cover(haze), 320, 180), None);
        }
        // Les trois couleurs attendues : du blanc, un blanc froid (bleuté, pâle), du brun ou du
        // violet (franc) ; rien d'autre.
        let white = |c: &[f32; 3]| hsv(*c)[1] < 0.03;
        let cold = |c: &[f32; 3]| {
            let [h, s, _] = hsv(*c);
            (0.5..0.7).contains(&h) && (0.08..0.45).contains(&s)
        };
        let hued = |c: &[f32; 3], hues: std::ops::Range<f32>| {
            let [h, s, _] = hsv(*c);
            hues.contains(&h) && s > 0.5
        };
        let tones_of = |p: &Palette, hues: std::ops::Range<f32>| {
            let c = &p.colors[..p.count];
            p.count == 3
                && c.iter().filter(|c| white(c)).count() == 1
                && c.iter().filter(|c| cold(c)).count() == 1
                && c.iter().filter(|c| hued(c, hues.clone())).count() == 1
        };
        // Avant : une vidéo aux couleurs vives (rouge, violet).
        let vivid = image(96, 54, |x, _| {
            if x < 50 {
                [230, 20, 60]
            } else {
                [150, 30, 220]
            }
        });
        let mut seen = VideoColors::default();
        seen.tick(0.1);
        seen.look(1, &vivid, (96, 54), None);
        let before = seen.palette().unwrap();
        // La pochette : les couleurs d'avant un moment (moins d'une demi-seconde : un fondu)…
        let still = cover(brown);
        for v in 2..=5 {
            seen.tick(0.1);
            seen.look(v, &still, (320, 180), None);
            assert_eq!(seen.palette(), Some(before), "image {v}");
        }
        // … puis ses teintes : blanc, blanc froid, brun.
        seen.tick(0.1);
        seen.look(6, &still, (320, 180), None);
        let p = seen.palette().unwrap();
        assert!(tones_of(&p, 0.03..0.14), "{p:?}");
        // Fixe : exactement les mêmes.
        for v in 7..20 {
            seen.tick(0.1);
            seen.look(v, &still, (320, 180), None);
            assert_eq!(seen.palette(), Some(p), "image {v}");
        }
        // Sans couleurs avant (la vidéo démarre sur sa pochette) : tout de suite. Une brume qui
        // tire vers le violet : du violet.
        let mut seen = VideoColors::default();
        seen.tick(0.1);
        seen.look(1, &cover(purple), (320, 180), None);
        let p = seen.palette().unwrap();
        assert!(tones_of(&p, 0.7..0.85), "{p:?}");
        // Une image grise et sombre au grain fort (±12 sur chaque canal, à chaque point) : du
        // blanc seulement, pas de couleurs nées du grain.
        let grain = image(320, 180, |x, y| {
            let v = 40 + (x / 8) as i32;
            [0, 1, 2].map(|c| (v + (dice(x * 3 + c, y) * 25.0) as i32 - 12).clamp(0, 255) as u8)
        });
        let p = picture(&grain, 320, 180, None, &[]).unwrap();
        assert!(p.patches.is_empty() && !p.grey && !p.black, "{p:?}");
        let mut seen = VideoColors::default();
        seen.tick(0.1);
        seen.look(1, &grain, (320, 180), None);
        let p = seen.palette().unwrap();
        assert!(p.colors[..p.count].iter().all(white), "{p:?}");
    }

    /// (v404) « Quand l'écran est complètement noir, coupe les lumières des lyres » : une image
    /// toute noire depuis un dixième de seconde (pas une seule image noire entre deux plans),
    /// même fixe (plus aucune image n'arrive) ; la lumière revient avec la première image qui
    /// ne l'est plus. Pas noire : un petit logo blanc, une image entre deux bandes noires.
    #[test]
    fn a_black_screen_is_dark_after_a_tenth_of_a_second() {
        let lit = image(96, 54, |x, _| if x < 50 { [200, 40, 40] } else { [40, 60, 200] });
        let black = image(96, 54, |_, _| [4, 4, 6]);
        let mut seen = VideoColors::default();
        seen.tick(1.0 / 60.0);
        seen.look(1, &lit, (96, 54), None);
        assert!(!seen.dark());
        // Une image noire entre deux plans : rien.
        seen.tick(1.0 / 30.0);
        seen.look(2, &black, (96, 54), None);
        assert!(!seen.dark());
        seen.tick(1.0 / 30.0);
        seen.look(3, &lit, (96, 54), None);
        assert!(!seen.dark());
        // Noire un dixième de seconde : coupée, les couleurs gardées pour après.
        let colours = seen.palette();
        for v in 4..8 {
            seen.tick(1.0 / 30.0);
            seen.look(v, &black, (96, 54), None);
        }
        assert!(seen.dark());
        assert_eq!(seen.palette(), colours);
        // Fixe : la même image noire, plus rien n'arrive ; noire d'abord une image, puis le temps
        // passe.
        let mut still = VideoColors::default();
        still.tick(0.02);
        still.look(1, &lit, (96, 54), None);
        still.tick(0.02);
        still.look(2, &black, (96, 54), None);
        assert!(!still.dark());
        for _ in 0..10 {
            still.tick(0.02);
        }
        assert!(still.dark());
        // La première image qui ne l'est plus : la lumière revient.
        still.tick(0.02);
        still.look(3, &lit, (96, 54), None);
        assert!(!still.dark());
        // Pas noire : un logo blanc (4 % de l'image), une image entre deux bandes noires.
        let logo = image(96, 54, |x, y| if (40..52).contains(&x) && (20..36).contains(&y) { [250; 3] } else { [3; 3] });
        let bars = image(96, 54, |x, _| if (24..72).contains(&x) { [180, 150, 60] } else { [0; 3] });
        for img in [logo, bars] {
            let mut s = VideoColors::default();
            for v in 1..10 {
                s.tick(0.05);
                s.look(v, &img, (96, 54), None);
            }
            assert!(!s.dark());
        }
    }

    /// (v405) « L'intensité des lumières par rapport à si la scène de la vidéo est sombre ou
    /// pas » : une scène sombre, des lyres faibles (`SCENE_MIN` au plus bas, jamais éteintes :
    /// seul le noir complet les coupe) ; une scène claire, pleine intensité ; un changement de
    /// scène suivi en quelques dixièmes de seconde, sans saut d'une image à l'autre.
    #[test]
    fn the_lyres_are_as_bright_as_the_scene() {
        let night = image(96, 54, |x, _| if x < 50 { [25, 30, 70] } else { [10, 12, 30] });
        let day = image(96, 54, |x, _| if x < 50 { [240, 220, 160] } else { [140, 200, 250] });
        let mut seen = VideoColors::default();
        assert_eq!(seen.scene(), 1.0, "pas encore vue : pleine");
        seen.tick(1.0 / 30.0);
        seen.look(1, &night, (96, 54), None);
        let low = seen.scene();
        assert!((SCENE_MIN..0.4).contains(&low), "{low}");
        assert!(!seen.dark(), "sombre n'est pas noir");
        // Le jour revient : elle monte vite, sans sauter d'un coup.
        let mut last = low;
        for v in 2..20 {
            seen.tick(1.0 / 30.0);
            seen.look(v, &day, (96, 54), None);
            assert!(seen.scene() >= last && seen.scene() - last < 0.5, "{last} → {}", seen.scene());
            last = seen.scene();
        }
        assert!(last > 0.97, "{last}");
        // Et la lyre : sa lumière, à la mesure de la scène.
        let w = world();
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let light = |scene: Option<f32>| {
            let heard = move |_: &Found| Heard { playing: true, scene, ..Default::default() };
            let mut rig = Rig { found: vec![found(MachineKind::Lyre, 5, 1, 0)], rays: true, ..Default::default() };
            rig.update(&w, cam, 1.0 / 60.0, 5.0, &heard, &|_: Vec3| [1.0; 3], true);
            rig.show.lights[0].intensity
        };
        let (full, dim) = (light(None), light(Some(0.3)));
        assert!(full > 0.0 && (dim - 0.3 * full).abs() < 1e-4, "{full} {dim}");
    }

    /// (v405) « Tester » : sans vidéo, une machine en test (que la partie fait entendre comme
    /// une vidéo qui joue, sans son ni couleurs) bouge au tempo tranquille et s'allume avec ses
    /// réglages ; « si la couleur est sur Auto sans vidéo lancée, alors c'est blanc ».
    #[test]
    fn a_machine_under_test_runs_without_video_and_auto_is_white() {
        let w = world();
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        // (v453) `test` : ce que la partie fait entendre d'une machine en test depuis la v447 (sans
        // lui, rien d'entendu : les mouvements d'une lyre, qui suivent le son, s'arrêteraient).
        let test = |_: &Found| Heard { playing: true, test: true, ..Default::default() };
        // Une lyre en Auto (couleur 0), au balayage : elle bouge, blanche.
        let f = found(MachineKind::Lyre, 1, 0, 0);
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let mut heads = Vec::new();
        for i in 0..60 {
            rig.update(&w, cam, 1.0 / 60.0, 30.0 + i as f64 / 60.0, &test, &day, true);
            heads.push(rig.heads.get(&f.pos).copied());
        }
        assert!(heads.windows(2).any(|h| h[0] != h[1]), "elle bouge");
        let l = rig.show.lights[0];
        assert!((l.color[0] - l.color[1]).abs() < 1e-4 && (l.color[1] - l.color[2]).abs() < 1e-4, "blanche : {:?}", l.color);
        // Rouge (couleur 2) : rouge.
        let mut rig = Rig { found: vec![found(MachineKind::Lyre, 1, 2, 0)], ..Default::default() };
        rig.update(&w, cam, 1.0 / 60.0, 30.0, &test, &day, true);
        assert!(rig.show.lights[0].color[0] > 0.9 && rig.show.lights[0].color[1] < 0.02);
        assert_eq!(TEST_S, 20.0);
    }

    /// (v404) Écran tout noir : les lyres coupent leur lumière (ni rayon, ni trait, ni éclat,
    /// ni lumière ; leur tête continue sa figure) ; les lasers et les stroboscopes continuent.
    #[test]
    fn a_black_screen_cuts_the_lyres_only() {
        let w = world();
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let dark = |_: &Found| Heard { playing: true, dark: true, ..Default::default() };
        // (v453) La lyre sur une musique : ses mouvements suivent le son.
        let music = Sound { bass: 0.95, mid: 0.9, treble: 0.85, beat: 0.0, beats: 3, bpm: 120.0 };
        let dark_music = move |_: &Found| Heard { playing: true, dark: true, sound: Some(music), ..Default::default() };
        for (kind, preset, lit_when_dark) in [(MachineKind::Lyre, 1, false), (MachineKind::Laser, 1, true), (MachineKind::Strobe, 3, true)] {
            let f = found(kind, preset, 1, 0);
            let mut rig = Rig { found: vec![f], rays: true, ..Default::default() };
            let mut shone = false;
            let mut heads = Vec::new();
            let heard: &dyn Fn(&Found) -> Heard = if kind == MachineKind::Lyre { &dark_music } else { &dark };
            for i in 0..90 {
                rig.update(&w, cam, 1.0 / 60.0, 5.0 + i as f64 / 60.0, heard, &day, true);
                shone |= !rig.show.lights.is_empty() || !rig.show.beams.is_empty();
                heads.push(rig.heads.get(&f.pos).copied());
            }
            assert_eq!(shone, lit_when_dark, "{kind:?}");
            if kind == MachineKind::Lyre {
                assert!(!rig.show.model.is_empty());
                assert!(heads.windows(2).any(|h| h[0] != h[1]), "sa tête continue sa figure");
            }
        }
    }

    /// Les couleurs d'une machine : sa couleur fixe ; en automatique, celles de la vidéo, ou
    /// (v398) du blanc sans elles ; l'arc-en-ciel avance à chaque temps fort.
    #[test]
    fn a_machine_takes_its_colour_or_those_of_the_video() {
        let s = Sound::idle(3.0);
        let m = |color| Machine { kind: MachineKind::Laser, preset: 1, color, mount: 0, yaw: 0 };
        let video = Palette { colors: [[1.0, 0.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 0.0]], count: 2 };
        assert_eq!(colors(m(0), Some(video), &s), video);
        assert_eq!(colors(m(0), None, &s), DEFAULT_PALETTE);
        let red = colors(m(2), Some(video), &s);
        assert_eq!((red.count, red.colors[0]), (1, FIXED[1]));
        let (a, b) = (colors(m(8), None, &s), colors(m(8), None, &Sound { beats: s.beats + 1, ..s }));
        assert_eq!(a.count, 3);
        assert_ne!(a.colors[0], b.colors[0]);
        assert_eq!(COLOR_NAMES.len(), usize::from(registry::MACHINE_COLORS));
        for kind in MachineKind::ALL {
            assert_eq!(preset_names(kind).len(), usize::from(registry::presets_of(kind)));
        }
    }

    /// « La tête des machines est rotative comme le prévoit la machine » : la lyre pivote
    /// (pan) et bascule (tilt) ; sa tête rejoint sa cible à sa vitesse, sans saut ; son
    /// faisceau part de sa lentille, dans l'axe de sa tête, et s'arrête au premier bloc plein ;
    /// elle éclaire là où il tombe, sans dépasser le mur. Tout tient dans son bloc.
    /// (v387) Une vidéo joue à portée, sans musique entendue (les machines vont au tempo de
    /// l'heure commune). Sans vidéo, elles sont arrêtées.
    fn playing(_: &Found) -> Heard {
        Heard { playing: true, ..Default::default() }
    }

    #[test]
    fn the_lyre_turns_its_head_and_throws_a_beam_where_it_points() {
        let mut w = world();
        // Un mur devant elle (vers +z), à six blocs.
        for x in -8..16 {
            for y in 11..24 {
                w.set(x, y, 10, BlockId::STONE);
            }
        }
        let f = found(MachineKind::Lyre, 5, 2, 0);
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let quiet = playing;
        let day = |_: Vec3| [1.0; 3];
        for _ in 0..120 {
            rig.update(&w, cam, 1.0 / 60.0, 5.0, &quiet, &day, true);
        }
        // « Fixe » : devant elle, à 45° ; un faisceau, l'éclat de sa lentille, un projecteur.
        let beams: Vec<&BoltSeg> =
            rig.show.beams.iter().filter(|b| b.a[3] == minelib_render::BOLT_BEAM).collect();
        assert_eq!(beams.len(), 1);
        let (a, b) = (Vec3::from_slice(&beams[0].a[..3]), Vec3::from_slice(&beams[0].b[..3]));
        let dir = (b - a).normalize();
        assert!((dir - Vec3::new(0.0, 0.5f32.sqrt(), 0.5f32.sqrt())).length() < 1e-3, "{dir}");
        // De sa lentille, dans son bloc.
        assert!((a - f.center()).abs().max_element() < 0.5, "{a}");
        // Jusqu'au mur (z = 10), pas plus loin.
        assert!((b.z - 10.0).abs() < 0.02, "{b}");
        // Rouge.
        assert!(beams[0].color[0] > 0.9 && beams[0].color[1] < 0.02);
        assert_eq!(rig.show.lights.len(), 1);
        let l = &rig.show.lights[0];
        // (v401) La même lumière qu'avant (11°, bord de 5°, intensité 6), avec ses rayons de
        // projecteur (dessinés seulement si le réglage général les montre : ici, le trait).
        // (v451) Son angle suit le son d'office : rien d'entendu ici, il est à 1° (11° au plus
        // fort), sans bord (le cône du milieu ne descend pas sous 1°).
        assert!(l.kind == DynKind::Spot && !l.shadows && l.beam == 1.0);
        assert_eq!(
            (l.outer_deg, l.inner_deg),
            (SOUND_ANGLE_MIN_DEG, 1.0),
            "{l:?}"
        );
        assert!(l.intensity > 0.0 && l.intensity <= 6.0, "{l:?}");
        // (v411) Jusqu'à sa portée, comme un projecteur de l'éditeur sans ombres (avant : arrêtée
        // au mur, sa tache coupée).
        assert_eq!(l.range, LYRE_REACH);
        assert!(rig.show.beams.iter().any(|b| b.a[3] == minelib_render::BOLT_BULB));
        // Son modèle : dans sa case, à un cheveu près (la tête penchée).
        assert!(!rig.show.model.is_empty());
        for v in &rig.show.model {
            let p = Vec3::from(v.pos) - Vec3::new(4.0, 11.0, 4.0);
            assert!(p.min_element() > -0.01 && p.max_element() < 1.01, "{p}");
        }
        // « Saccades » : sa cible saute à chaque temps fort, la tête la rejoint sans saut.
        // (v453) En test (le tempo tranquille) : sans rien d'entendu, ses mouvements, qui suivent
        // le son, s'arrêteraient.
        let jumpy = found(MachineKind::Lyre, 4, 1, 0);
        let mut rig = Rig { found: vec![jumpy], ..Default::default() };
        let mut last: Option<Vec3> = None;
        let mut turned = 0.0f32;
        let tested = |_: &Found| Heard {
            playing: true,
            test: true,
            ..Default::default()
        };
        for i in 0..240 {
            let clock = 20.0 + i as f64 / 60.0;
            rig.update(&w, cam, 1.0 / 60.0, clock, &tested, &day, true);
            let beam = rig.show.beams.iter().find(|b| b.a[3] == minelib_render::BOLT_BEAM).unwrap();
            let d = (Vec3::from_slice(&beam.b[..3]) - Vec3::from_slice(&beam.a[..3])).normalize();
            if let Some(l) = last {
                let step = l.dot(d).clamp(-1.0, 1.0).acos();
                assert!(step <= (PAN_SPEED + TILT_SPEED) / 60.0 + 1e-3, "saut de {step} rad");
                turned += step;
            }
            last = Some(d);
        }
        assert!(turned > 2.0, "la tête n'a presque pas bougé : {turned} rad");
        // Loin de la caméra : plus de modèle ni de lumière, le faisceau reste.
        let mut rig = Rig { found: vec![f], ..Default::default() };
        rig.update(&w, cam + Vec3::X * 100.0, 1.0 / 60.0, 5.0, &quiet, &day, true);
        assert!(rig.show.model.is_empty() && rig.show.lights.is_empty());
        assert_eq!(rig.show.beams.iter().filter(|b| b.a[3] == minelib_render::BOLT_BEAM).count(), 1);
        // Sans lumières permises (partie classée) : le modèle, éteint.
        rig.update(&w, cam, 1.0 / 60.0, 5.0, &quiet, &day, false);
        assert!(!rig.show.model.is_empty() && rig.show.beams.is_empty() && rig.show.lights.is_empty());
    }

    /// (v411) « Ça doit être le même code par conception, si un changement est apporté à l'un ça
    /// impacte l'autre » (Viendax, 29 novembre, 22 h 58) : la lumière, les rayons et la boule
    /// d'une lyre sont ceux du projecteur de l'éditeur qu'elle est (`LyreLight::projector`),
    /// faits par `PlacedLight::to_dyn` et `PlacedLight::ball` ; la lyre n'en fait pas d'autres.
    #[test]
    fn a_lyre_is_an_editor_projector_by_design() {
        let src = include_str!("machines.rs");
        let lyre = &src[src.find(concat!("MachineKind::Lyre", " => {")).unwrap()..];
        let lyre = &lyre[..lyre.find(concat!("MachineKind::Laser", " => {")).unwrap()];
        assert!(lyre.contains(".projector(") && lyre.contains("p.to_dyn()") && lyre.contains("p.ball()"));
        assert!(!lyre.contains("DynLight {") && !lyre.contains("BOLT_BALL"), "une lumière à part");
        // Le projecteur : celui de sa page, à sa lentille, tourné comme sa tête, de sa couleur,
        // d'intensité celle de sa page × la musique ; rien d'autre ne change.
        let ll = LyreLight {
            angle: 30.0,
            edge: 10.0,
            intensity: 12.0,
            range: 20.0,
            shadows: true,
            ball: 0.5,
            ball_edge: 0.2,
            near_source: 0.3,
            ..Default::default()
        };
        let (from, dir) = (Vec3::new(1.0, 2.0, 3.0), Vec3::new(0.0, -0.6, 0.8));
        let p = ll.projector(7, from, dir, [1.0, 0.5, 0.0], 0.5);
        let mut want = ll.to_placed();
        want.id = 7;
        want.position = (from + dir * 0.05).to_array().map(f64::from);
        want.direction = dir.to_array();
        want.color = [1.0, 0.5, 0.0];
        want.intensity = 6.0;
        assert_eq!(p, want);
        // Sa lumière et sa boule sont donc celles d'un projecteur posé dans l'éditeur ainsi.
        let l = p.to_dyn();
        assert_eq!((l.kind, l.outer_deg, l.inner_deg, l.range, l.shadows), (DynKind::Spot, 30.0, 20.0, 20.0, true));
        assert!((l.intensity - 6.0).abs() < 1e-6 && (l.color[1] - 0.5f32.powf(2.2)).abs() < 1e-6);
        let ball = p.ball().expect("sa boule");
        assert!((ball.radius - 0.5).abs() < 1e-6 && (ball.edge - 0.2).abs() < 1e-6);
        assert_eq!(ball.bolt().a[3], minelib_render::BOLT_BALL);
        assert!(LyreLight::default().projector(7, from, dir, [1.0; 3], 1.0).ball().is_none());
    }

    /// (v401) « La lyre doit faire des rayons comme un projecteur ; on peut régler les rayons
    /// individuellement depuis l'interface de la lyre » : par défaut, ses rayons (ceux d'un
    /// projecteur) à la place du trait, et la même lumière qu'avant (v411 : jusqu'à sa portée,
    /// comme un projecteur de l'éditeur sans ombres) ; chaque lyre a ses réglages (le texte de
    /// sa case) : faisceau, intensité, portée, rayons, ombres, boule de lumière, saturation et
    /// valeur de sa couleur ; le trait revient quand ses rayons ne sont pas dessinés (coupés sur
    /// sa page ou dans les réglages des lumières, ou trop loin).
    #[test]
    fn a_lyre_throws_rays_like_a_projector_set_on_its_page() {
        let mut w = world();
        for x in -8..16 {
            for y in 11..24 {
                w.set(x, y, 10, BlockId::STONE);
            }
        }
        let f = found(MachineKind::Lyre, 5, 2, 0);
        // (Son bloc, pour que sa case garde des réglages.)
        w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let run = |w: &World, rays: bool, cam: Vec3| {
            let mut rig = Rig { found: vec![f], rays, ..Default::default() };
            for _ in 0..120 {
                rig.update(w, cam, 1.0 / 60.0, 5.0, &playing, &day, true);
            }
            rig.show
        };
        let line = |s: &Show| s.beams.iter().filter(|b| b.a[3] == minelib_render::BOLT_BEAM).count();
        // Par défaut : ses rayons, pas de trait ; la lumière d'avant. (v411) Sans ombres, plus
        // arrêtée au mur : jusqu'à sa portée (sa tache entière), comme une lumière de l'éditeur.
        let s = run(&w, true, cam);
        assert_eq!(line(&s), 0);
        let l = &s.lights[0];
        assert!(l.kind == DynKind::Spot && l.beam == 1.0 && !l.shadows && l.beam_fade == Some(0.0));
        // (v451) Son angle suit le son d'office : rien d'entendu ici, il est à 1° (11° au plus
        // fort, bord de 5°), sans bord (le cône du milieu ne descend pas sous 1°).
        assert_eq!(
            (l.outer_deg, l.inner_deg),
            (SOUND_ANGLE_MIN_DEG, 1.0),
            "{l:?}"
        );
        assert!(l.intensity > 0.0 && l.intensity <= 6.0, "{l:?}");
        // (L'intensité suit la musique : `dim`, de 0 à 1.)
        let dim = l.intensity / 6.0;
        assert_eq!(l.range, LYRE_REACH, "jusqu'à sa portée, pas arrêtée au mur");
        assert!(s.beams.iter().any(|b| b.a[3] == minelib_render::BOLT_BULB));
        // Réglée sur sa page ((v451) dont la case « Angle selon le son » décochée : son angle
        // reste celui réglé).
        let set = LyreLight {
            angle: 30.0,
            edge: 10.0,
            intensity: 12.0,
            range: 20.0,
            shadows: true,
            beam: 2.5,
            density: 0.1,
            near_source: 0.3,
            ball: 0.5,
            ball_edge: 0.2,
            fixed_angle: true,
            ..Default::default()
        };
        w.set_machine_data(f.pos, &set.to_data());
        let s = run(&w, true, cam);
        let l = &s.lights[0];
        assert_eq!((l.outer_deg, l.inner_deg, l.shadows), (30.0, 20.0, true));
        assert!((l.intensity - 12.0 * dim).abs() < 1e-3 && (l.range - 20.0).abs() < 1e-4, "{l:?}");
        assert!((l.beam - 2.5).abs() < 1e-4 && (l.density - 0.1).abs() < 1e-4 && l.beam_fade == Some(0.3));
        let ball = s.beams.iter().find(|b| b.a[3] == minelib_render::BOLT_BALL).unwrap();
        assert!((ball.width_a - 0.5).abs() < 1e-4 && (ball.force_b - 0.2).abs() < 1e-4);
        assert_eq!(line(&s), 0);
        // Ses rayons coupés sur sa page : le trait revient.
        w.set_machine_data(f.pos, &LyreLight { volumetric: false, ..set }.to_data());
        assert_eq!(line(&run(&w, true, cam)), 1);
        // Coupés dans les réglages des lumières, ou trop loin : le trait aussi.
        w.set_machine_data(f.pos, &[]);
        assert_eq!(line(&run(&w, false, cam)), 1);
        let far = run(&w, true, cam + Vec3::X * 100.0);
        assert!(far.lights.is_empty());
        assert_eq!(line(&far), 1);
        // Sa couleur (rouge) : sans saturation, blanche ; à la moitié de sa valeur, plus sombre.
        w.set_machine_data(f.pos, &LyreLight { saturation: 0.0, ..Default::default() }.to_data());
        let c = run(&w, true, cam).lights[0].color;
        assert!((c[0] - c[1]).abs() < 1e-3 && (c[1] - c[2]).abs() < 1e-3 && c[0] > 0.9, "{c:?}");
        w.set_machine_data(f.pos, &LyreLight { value: 0.5, ..Default::default() }.to_data());
        let c = run(&w, true, cam).lights[0].color;
        assert!((c[0] - 0.5f32.powf(2.2)).abs() < 0.02 && c[1] < 0.01, "{c:?}");
    }

    /// (v401) Les réglages d'une lyre : un texte court sur une ligne (rien pour ceux par
    /// défaut), relu tel quel, les mêmes par son panneau (celui de l'éditeur de lumières),
    /// ramenés dans les bornes de l'éditeur (un texte trafiqué ne fait pas une lumière
    /// absurde) ; une valeur nulle ne lui fait pas perdre sa saturation.
    #[test]
    fn the_settings_of_a_lyre_are_a_short_text() {
        assert!(LyreLight::default().to_data().is_empty());
        let set = LyreLight {
            angle: 360.0,
            edge: 60.0,
            intensity: 20.0,
            range: 128.0,
            shadows: true,
            bulb: 2.0,
            entities_only: true,
            blocks_only: false,
            beam: 5.0,
            density: 0.5,
            anisotropy: -0.95,
            near_source: 1.0,
            ball: 3.0,
            ball_edge: 1.0,
            saturation: 0.25,
            value: 0.75,
            volumetric: false,
            // (v419, v451, v???)
            fixed_angle: true,
            min_angle: 0.35,
            moves: 0.8,
        };
        let data = set.to_data();
        assert!(!data.is_empty() && data.len() <= minelib_world::MACHINE_DATA_MAX && !data.contains(&b'\n'));
        assert!(minelib_net::game::machine_data_sane(&data));
        assert_eq!(LyreLight::from_data(&data), Some(set));
        assert_eq!(LyreLight::from_placed(&set.to_placed(), &set), set);
        let d = LyreLight::default();
        assert_eq!(LyreLight::from_placed(&d.to_placed(), &d), d);
        let dark = LyreLight { value: 0.0, saturation: 0.4, ..d };
        assert_eq!(LyreLight::from_placed(&dark.to_placed(), &dark).saturation, 0.4);
        let l = LyreLight::from_data(
            br#"{"i":1e9,"p":-5,"a":720,"e":-3,"s":7,"v":-1,"f":99,"ab":7,"mv":-3,"zz":1}"#,
        )
        .unwrap();
        assert_eq!(
            (l.intensity, l.range, l.edge, l.saturation, l.value, l.beam),
            (20.0, 0.1, 0.0, 1.0, 0.0, 5.0)
        );
        assert!(l.angle >= 359.0);
        // (v451) Son angle minimum aussi : de 0 à 1 ; (v453) et l'amplitude de ses mouvements.
        assert_eq!((l.min_angle, l.moves), (1.0, 0.0));
        let l = LyreLight::from_data(br#"{"ab":-2,"mv":9}"#).unwrap();
        assert_eq!((l.min_angle, l.moves), (0.0, 1.0));
        // (v453) Celui de la v451 (« am », un seul sens) : lu à la moitié, borné ; « ab » d'abord.
        let am = |text: &[u8]| LyreLight::from_data(text).map(|l| l.min_angle);
        assert_eq!(am(br#"{"am":0.75}"#), Some(0.375));
        assert_eq!(am(br#"{"am":1.0}"#), Some(0.5));
        assert_eq!(am(br#"{"am":-2}"#), Some(0.0));
        assert_eq!(am(br#"{"am":7}"#), Some(0.5));
        assert_eq!(am(br#"{"am":0.75,"ab":0.9}"#), Some(0.9));
        assert_eq!(LyreLight::from_data(b"pas du json"), None);
    }

    /// (v416) « Un réglage pour l'intensité du laser dans l'interface de la machine, et si le
    /// son de la vidéo est faible et que la lumière est éteinte, éteins les lasers » : ses
    /// réglages sont un texte court (rien par défaut, bornés) ; deux fois plus intense, des
    /// traits deux fois plus forts ; image toute noire et son faible (ou plus rien d'entendu)
    /// depuis `LASER_QUIET_S` : éteint ; noire mais forte, faible mais claire, ou un creux bref :
    /// allumé.
    #[test]
    fn a_laser_has_its_intensity_and_goes_out_with_a_quiet_black_screen() {
        // (v423) De 0 à 100 %, 20 % par défaut (rien d'écrit pour lui).
        let laser = MachineKind::Laser;
        assert_eq!(IntensitySettings::default_for(laser).intensity, 0.2);
        assert!(IntensitySettings::default_for(laser).to_data(laser).is_empty());
        let l = IntensitySettings { intensity: 0.6 };
        assert_eq!(IntensitySettings::from_data(&l.to_data(laser), laser), Some(l));
        assert_eq!(IntensitySettings::from_data(br#"{"i":9}"#, laser).unwrap().intensity, 1.0);
        assert_eq!(IntensitySettings::from_data(br#"{"i":-1}"#, laser).unwrap().intensity, 0.0);
        assert_eq!(IntensitySettings::from_data(br#"{}"#, laser).unwrap().intensity, 0.2);
        assert_eq!(IntensitySettings::from_data(b"x", laser), None);
        let mut w = world();
        let f = found(MachineKind::Laser, 1, 2, 0);
        w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let run = |w: &World, s: Option<Sound>, dark: bool, frames: usize| {
            let heard = move |_: &Found| Heard { playing: true, sound: s, dark, ..Default::default() };
            let mut rig = Rig { found: vec![f], ..Default::default() };
            for i in 0..frames {
                rig.update(w, cam, 1.0 / 60.0, 3.0 + i as f64 / 60.0, &heard, &day, true);
            }
            rig.show
                .beams
                .iter()
                .filter(|b| b.a[3] == minelib_render::BOLT_BEAM)
                .map(|b| b.force_a)
                .fold(0.0f32, f32::max)
        };
        let loud = Sound { bass: 0.9, mid: 0.8, treble: 0.7, beat: 0.0, beats: 0, bpm: 120.0 };
        let calm = Sound { bass: 0.2, mid: 0.15, treble: 0.1, ..loud };
        let base = run(&w, Some(loud), false, 30);
        assert!((base - 0.6 * LASER_LIGHT * LASER_INTENSITY_DEFAULT).abs() < 1e-5, "{base}");
        w.set_machine_data(f.pos, &IntensitySettings { intensity: 1.0 }.to_data(laser));
        let full = run(&w, Some(loud), false, 30);
        assert!((full - 5.0 * base).abs() < 1e-5, "100 % : cinq fois 20 %, {full} / {base}");
        w.set_machine_data(f.pos, &IntensitySettings { intensity: 0.0 }.to_data(laser));
        assert_eq!(run(&w, Some(loud), false, 30), 0.0);
        w.set_machine_data(f.pos, &[]);
        assert_eq!(run(&w, Some(calm), true, 60), 0.0, "noir et calme : éteint");
        assert_eq!(run(&w, None, true, 60), 0.0, "noir et plus rien d'entendu : éteint");
        assert!(run(&w, Some(loud), true, 60) > 0.0, "noir mais fort : allumé");
        assert!(run(&w, Some(calm), false, 60) > 0.0, "calme mais clair : allumé");
        assert!(run(&w, Some(calm), true, 12) > 0.0, "un creux bref : allumé");
    }

    /// Le laser : un éventail de rayons fins partis de sa fenêtre, vers son devant (tourné
    /// comme on l'a posé), de ses couleurs (les deux de la vidéo en alternance), chacun arrêté
    /// par le premier bloc plein ; ils se voient de loin (toujours envoyés au rendu).
    #[test]
    fn the_laser_fans_thin_rays_from_its_window_towards_its_front() {
        let w = world();
        let video = Palette { colors: [[1.0, 0.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 0.0]], count: 2 };
        let seen = move |_: &Found| Heard { sound: None, palette: Some(video), playing: true, dark: false, scene: None, ..Default::default() };
        let day = |_: Vec3| [1.0; 3];
        let mut all_spots = 0;
        for (yaw, front) in [(0u8, Vec3::Z), (1, Vec3::X), (2, Vec3::NEG_Z), (3, Vec3::NEG_X)] {
            for preset in 1..6 {
                let f = found(MachineKind::Laser, preset, 0, yaw);
                let mut rig = Rig { found: vec![f], ..Default::default() };
                let mut most = 0;
                let cam = Vec3::new(4.5, 12.0, 0.0);
                for i in 0..90 {
                    rig.update(&w, cam, 1.0 / 60.0, 3.0 + i as f64 / 30.0, &seen, &day, true);
                    // (v443) Un rayon : son trait parti de la fenêtre et, s'il va plus loin que
                    // `LASER_FADE_FROM`, un deuxième dans son prolongement, qui s'efface.
                    let at_window = |b: &BoltSeg| (Vec3::from_slice(&b.a[..3]) - f.center()).abs().max_element() < 0.5;
                    let traits: Vec<&BoltSeg> =
                        rig.show.beams.iter().filter(|b| b.a[3] == minelib_render::BOLT_BEAM).collect();
                    let rays: Vec<&BoltSeg> = traits.iter().copied().filter(|b| at_window(b)).collect();
                    let tails: Vec<&BoltSeg> = traits.iter().copied().filter(|b| !at_window(b)).collect();
                    most = most.max(rays.len());
                    let mut spots = 0;
                    let mut tails_seen = 0;
                    for r in &rays {
                        let (a, mut b) = (Vec3::from_slice(&r.a[..3]), Vec3::from_slice(&r.b[..3]));
                        // De sa fenêtre, dans son bloc ; vers son devant ; fin.
                        assert!((a - f.center()).abs().max_element() < 0.5);
                        let d = (b - a).normalize();
                        // (v443) Sa suite, de la même force au raccord, dans le même sens, puis
                        // de plus en plus faible : plus rien au bout de sa portée.
                        if let Some(t) = tails
                            .iter()
                            .find(|t| Vec3::from_slice(&t.a[..3]).distance(b) < 1e-3)
                        {
                            tails_seen += 1;
                            assert!(
                                (a.distance(b) - LASER_FADE_FROM).abs() < 1e-2,
                                "{}",
                                a.distance(b)
                            );
                            let end = Vec3::from_slice(&t.b[..3]);
                            assert!((end - b).normalize().dot(d) > 0.9999);
                            assert!(
                                t.force_a == r.force_a
                                    && t.force_b < t.force_a
                                    && t.width_a == r.width_a
                            );
                            let whole = a.distance(end);
                            assert_eq!(
                                t.force_b == 0.0,
                                whole > LASER_REACH - 0.01,
                                "{whole} : {}",
                                t.force_b
                            );
                            assert!(t.color == r.color);
                            b = end;
                        } else {
                            assert!(a.distance(b) <= LASER_FADE_FROM + 1e-2, "{}", a.distance(b));
                        }
                        assert!(d.dot(front) > 0.5, "programme {preset}, sens {yaw} : {d}");
                        // (v412) Léger, de la même force jusqu'au point touché. (v418) Un trait
                        // fin d'un vingtième de bloc au plus (0,03 de demi-largeur), pas un tube.
                        assert!(r.width_a <= 0.03 + 1e-6 && r.width_a > 0.02 && r.force_a == r.force_b);
                        // (v423) À 20 % par défaut.
                        let k = LASER_INTENSITY_DEFAULT;
                        assert!(r.force_a >= 0.6 * LASER_LIGHT * k - 1e-6 && r.force_a <= LASER_LIGHT * k + 1e-6);
                        // Jamais sous le sol (plein, à y = 11, sur 96 blocs de chaque côté : (v443)
                        // un rayon va maintenant plus loin que le monde de l'essai), ni plus long
                        // que sa portée.
                        let on_floor = b.x.abs().max(b.z.abs()) < 96.0;
                        assert!(
                            (b.y > 10.95 || !on_floor) && a.distance(b) <= LASER_REACH + 0.01,
                            "{b}"
                        );
                        // Rouge ou cyan (linéaire).
                        let red = r.color[0] > 0.9 && r.color[1] < 0.02;
                        let cyan = r.color[0] < 0.02 && r.color[1] > 0.9;
                        assert!(red || cyan, "{:?}", r.color);
                        // (v387) Arrêté sur un bloc, à portée des lumières : sa tache, une
                        // petite lumière de projecteur juste avant le point touché, dans l'axe
                        // du rayon, de sa couleur ; pas de boule de lumière.
                        if a.distance(b) < LASER_REACH - 0.01 && b.distance(cam) <= LIGHT_FAR {
                            let dot = rig.show.lights.iter().find(|l| {
                                let tip = Vec3::from(l.pos) + Vec3::from(l.dir) * (l.range - 0.5);
                                tip.distance(b) < 1e-3
                            });
                            let dot = dot.unwrap_or_else(|| panic!("pas de tache en {b}"));
                            assert!(dot.kind == DynKind::Spot && !dot.shadows && dot.beam == 0.0);
                            // (v443) Sur le sol plat et nu de l'essai, rien ne peut lui faire
                            // d'ombre : pas de carte.
                            assert!(dot.no_map, "tache en {b}");
                            assert!(Vec3::from(dot.dir).dot(d) > 0.999 && dot.color == r.color);
                            let back = Vec3::from(dot.pos).distance(b);
                            let radius = back * (dot.outer_deg * 0.5).to_radians().tan();
                            assert!((radius - DOT_RADIUS).abs() < 1e-3, "{radius}");
                            assert!(back <= DOT_BACK + 1e-4 && dot.range <= back + 0.5 + 1e-4);
                            spots += 1;
                        }
                    }
                    assert_eq!(rig.show.lights.len(), spots, "rien d'autre que ses taches");
                    assert_eq!(tails_seen, tails.len(), "une suite sans rayon");
                    all_spots += spots;
                    assert!(!rig.show.beams.iter().any(|b| b.a[3] == minelib_render::BOLT_BALL));
                }
                assert!((6..=12).contains(&most), "programme {preset} : {most} rayons");
            }
        }
        assert!(all_spots > 100, "{all_spots} taches");
        // De loin (150 blocs) : ses rayons sont toujours là.
        let f = found(MachineKind::Laser, 1, 3, 0);
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let from_window = |rig: &Rig| -> Vec<BoltSeg> {
            rig.show
                .beams
                .iter()
                .filter(|b| b.a[3] == minelib_render::BOLT_BEAM)
                .filter(|b| {
                    (Vec3::from_slice(&b.a[..3]) - f.center())
                        .abs()
                        .max_element()
                        < 0.5
                })
                .copied()
                .collect()
        };
        rig.update(&w, Vec3::new(150.0, 12.0, 4.0), 1.0 / 60.0, 3.0, &seen, &day, true);
        let far = from_window(&rig);
        assert_eq!(far.len(), 9);
        assert!(rig.show.model.is_empty());
        // (v387) Ses taches, si loin : non (`LIGHT_FAR`).
        assert!(rig.show.lights.is_empty());
        // (v443) « Si on s'éloigne assez ils disparaissent » : entiers jusqu'à `LASER_DIM_FROM`,
        // puis de plus en plus faibles, plus rien à `SEEN_FAR` (ni d'un coup, ni avant).
        rig.update(
            &w,
            Vec3::new(100.0, 12.0, 4.0),
            1.0 / 60.0,
            3.0,
            &seen,
            &day,
            true,
        );
        let full = from_window(&rig);
        assert_eq!(full.len(), 9);
        rig.update(
            &w,
            Vec3::new(185.0, 12.0, 4.0),
            1.0 / 60.0,
            3.0,
            &seen,
            &day,
            true,
        );
        let faint = from_window(&rig);
        assert_eq!(faint.len(), 9);
        for ((a, b), c) in full.iter().zip(&far).zip(&faint) {
            assert!(
                b.force_a < 0.95 * a.force_a && b.force_a > 0.4 * a.force_a,
                "{} {}",
                a.force_a,
                b.force_a
            );
            assert!(
                c.force_a < 0.1 * a.force_a && c.force_a > 0.0,
                "{} {}",
                a.force_a,
                c.force_a
            );
        }
        rig.update(
            &w,
            Vec3::new(200.0, 12.0, 4.0),
            1.0 / 60.0,
            3.0,
            &seen,
            &day,
            true,
        );
        assert!(rig.show.beams.is_empty());
        // (v443) Réglage vidéo « Rayons de lumière » coupé : ses taches (la lumière sur ce qu'il
        // touche) restent. (v488) Ses rayons aussi (« je ne vois pas les rayons laser sur la
        // carte intégrée, je devrais les voir ») : les mêmes traits, réglage coupé ou non.
        let near = Vec3::new(4.5, 12.0, 0.0);
        let mut rig = Rig {
            found: vec![found(MachineKind::Laser, 1, 0, 0)],
            ..Default::default()
        };
        let mut spots = (0, 0);
        let beams = |rig: &Rig| {
            rig.show
                .beams
                .iter()
                .filter(|b| b.a[3] == minelib_render::BOLT_BEAM)
                .count()
        };
        for i in 0..90 {
            rig.no_beams = false;
            rig.update(
                &w,
                near,
                1.0 / 60.0,
                3.0 + i as f64 / 30.0,
                &seen,
                &day,
                true,
            );
            let with = beams(&rig);
            assert!(with > 0);
            spots.0 += rig.show.lights.len();
            rig.no_beams = true;
            rig.update(&w, near, 0.0, 3.0 + i as f64 / 30.0, &seen, &day, true);
            assert_eq!(beams(&rig), with, "ses rayons restent");
            spots.1 += rig.show.lights.len();
        }
        assert!(spots.0 > 0 && spots.0 == spots.1, "{spots:?}");
    }

    /// (v443) Une tache de laser se passe de carte d'ombre seulement quand rien ne peut lui
    /// faire d'ombre : posée sur une face pleine, de l'air devant elle. Près d'un mur qui
    /// entre dans son cône, c'est encore vrai (il est plein : rien derrière lui n'est à
    /// portée) ; près d'une vitre, d'une poutre de scène ou de tout bloc pas plein, non.
    #[test]
    fn a_laser_dot_needs_no_shadow_map_when_nothing_can_shade_it() {
        let reg = registry::registry();
        let down = Vec3::new(0.3, -1.0, 0.1).normalize();
        let dot = |w: &World, hit: Vec3| laser_dot(w, 1, hit, down, 8.0, [1.0; 3], 1.0);
        let w = world();
        let hit = Vec3::new(4.3, 11.0, 4.6);
        let d = dot(&w, hit);
        assert!(d.no_map && !d.shadows && d.range <= DOT_BACK + 0.5 + 1e-6);
        // Au pied d'un bloc plein posé sur le sol (un angle rentrant) : toujours sans carte.
        let mut walled = world();
        walled.set(4, 11, 5, BlockId::STONE);
        assert!(dot(&walled, Vec3::new(4.3, 11.0, 4.95)).no_map);
        // Sur le dessus de ce bloc : sans carte au milieu, avec sa carte près de l'arête par
        // où ses rayons vont (ils couperaient le coin du bloc).
        let top = |x: f32, z: f32| dot(&walled, Vec3::new(x, 12.0, z));
        assert!(top(4.4, 5.4).no_map);
        assert!(!top(4.9, 5.4).no_map);
        assert!(!top(4.4, 5.95).no_map);
        // Un trou dans le sol devant elle : avec sa carte.
        let mut hole = world();
        hole.set(5, 10, 4, BlockId::AIR);
        assert!(!dot(&hole, Vec3::new(4.9, 11.0, 4.6)).no_map);
        assert!(dot(&hole, Vec3::new(3.3, 11.0, 4.6)).no_map);
        // Deux blocs pleins en diagonale, le creux entre eux : un rayon entré par le dessus
        // de l'un, près du coin, ressort dans le creux et toucherait le flanc de l'autre, qui
        // est dans l'ombre du premier. Avec sa carte.
        let mut corner = world();
        corner.set(4, 11, 4, BlockId::STONE);
        corner.set(5, 11, 5, BlockId::STONE);
        let across = Vec3::new(0.3, -1.0, 0.3).normalize();
        let d = laser_dot(&corner, 1, Vec3::new(4.95, 12.0, 4.95), across, 8.0, [1.0; 3], 1.0);
        assert!(!d.no_map);
        // Un rayon très court (laser tout contre une surface) : son cône est large, la règle
        // tient pareil.
        let short = |w: &World, hit: Vec3| laser_dot(w, 1, hit, down, 0.2, [1.0; 3], 1.0);
        assert!(short(&w, hit).no_map);
        assert!(!short(&hole, Vec3::new(4.9, 11.0, 4.6)).no_map);
        // Une vitre, une poutre de scène ou une torche dans son cône : avec sa carte.
        for key in ["glass", "truss"] {
            let mut near = world();
            near.set(4, 11, 4, reg.by_key(key).unwrap());
            assert!(!dot(&near, hit).no_map, "{key}");
        }
        let mut torch = world();
        torch.set(4, 11, 4, BlockId::TORCH);
        assert!(!dot(&torch, hit).no_map);
        // Le sommet du cône dans un bloc que la lumière traverse (le rayon est passé par une
        // vitre) : avec sa carte.
        let mut through = world();
        let apex = hit - down * DOT_BACK;
        through.set(
            apex.x.floor() as i32,
            apex.y.floor() as i32,
            apex.z.floor() as i32,
            reg.by_key("glass").unwrap(),
        );
        assert!(!dot(&through, hit).no_map);
    }

    /// (v443) Les longs rayons des lasers (`long_ray_len`, chunk par chunk) s'arrêtent au même
    /// endroit que cherchés bloc par bloc (`ray_len`) : sol, murs, colonnes, blocs seuls, à
    /// travers les bords de chunks et le monde pas chargé ; les blocs que la lumière traverse
    /// (verre, poutre) ne les arrêtent pas.
    #[test]
    fn long_laser_rays_stop_where_block_by_block_rays_do() {
        let mut w = World::new(1);
        for cx in -3..=3 {
            for cz in -3..=3 {
                w.insert_empty(ChunkPos { x: cx, z: cz });
            }
        }
        // Un sol, un mur au loin, une colonne, des blocs seuls en l'air, du verre.
        for x in -48..64 {
            for z in -48..64 {
                w.set(x, 10, z, BlockId::STONE);
            }
        }
        for y in 11..40 {
            for z in -20..20 {
                w.set(40, y, z, BlockId::STONE);
            }
            w.set(-17, y, 3, BlockId::STONE);
        }
        let mut rng = 0x1234_5678u32;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 17;
            rng ^= rng << 5;
            rng as f32 / u32::MAX as f32
        };
        for _ in 0..40 {
            let p = [
                (next() * 90.0 - 45.0) as i32,
                12 + (next() * 40.0) as i32,
                (next() * 90.0 - 45.0) as i32,
            ];
            w.set(p[0], p[1], p[2], BlockId::STONE);
        }
        let reg = registry::registry();
        let through = [reg.by_key("glass").unwrap(), reg.by_key("truss").unwrap()];
        assert!(through.iter().all(|id| !stops_light(*id)));
        for i in 0..40 {
            let p = [
                (next() * 90.0 - 45.0) as i32,
                12 + (next() * 40.0) as i32,
                (next() * 90.0 - 45.0) as i32,
            ];
            if w.get(p[0], p[1], p[2]) == BlockId::AIR {
                w.set(p[0], p[1], p[2], through[i % 2]);
            }
        }
        let mut hits = 0;
        for i in 0..4000 {
            let from = Vec3::new(
                next() * 40.0 - 20.0,
                11.2 + next() * 20.0,
                next() * 40.0 - 20.0,
            );
            if stops_light(w.get(
                from.x.floor() as i32,
                from.y.floor() as i32,
                from.z.floor() as i32,
            )) {
                continue;
            }
            // Dans tous les sens, dont droit le long des axes et à la verticale.
            let dir = match i % 16 {
                0 => Vec3::X,
                1 => Vec3::NEG_Z,
                2 => Vec3::Y,
                3 => Vec3::NEG_Y,
                _ => Vec3::new(next() * 2.0 - 1.0, next() * 1.2 - 0.6, next() * 2.0 - 1.0)
                    .normalize(),
            };
            for reach in [30.0, LASER_REACH] {
                let (a, b) = (
                    ray_len(&w, from, dir, reach),
                    long_ray_len(&w, from, dir, reach),
                );
                assert!(
                    (a - b).abs() < 2e-2,
                    "de {from} vers {dir}, portée {reach} : {a} et {b}"
                );
                if a < reach {
                    hits += 1;
                }
            }
        }
        assert!(hits > 2000, "{hits}");
    }

    /// « Se synchronisent avec le son des télés » : une machine qui entend de la musique fait
    /// avancer sa figure au tempo entendu (deux fois plus vite à 180 qu'à 90), sans saut quand
    /// le tempo change ; le stroboscope « au rythme » éclate sur ses temps forts, et seulement
    /// là. Sans musique, la figure est celle de l'heure commune.
    #[test]
    fn a_machine_that_hears_music_moves_at_its_tempo() {
        let w = world();
        let day = |_: Vec3| [1.0; 3];
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let f = found(MachineKind::Laser, 1, 2, 0);
        let run = |bpm: f32| {
            let music = move |_: &Found| Heard {
                sound: Some(Sound { bass: 0.5, mid: 0.5, treble: 0.5, beat: 0.0, beats: 3, bpm }),
                palette: None,
                playing: true,
                dark: false,
                scene: None,
                ..Default::default()
            };
            let mut rig = Rig { found: vec![f], ..Default::default() };
            rig.update(&w, cam, 0.0, 50.0, &music, &day, true);
            let from = rig.spin[&f.pos];
            for _ in 0..60 {
                rig.update(&w, cam, 1.0 / 60.0, 50.0, &music, &day, true);
            }
            (rig.spin[&f.pos] - from).rem_euclid(TAU)
        };
        let (slow, fast) = (run(90.0), run(180.0));
        // Un tour tous les 8 temps : à 90, 1,5 temps en une seconde.
        assert!((slow - 1.5 / 8.0 * TAU).abs() < 1e-3, "{slow}");
        assert!((fast - 2.0 * slow).abs() < 1e-3, "{fast}");
        // Le tempo change : la figure continue d'où elle était.
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let mut last: Option<f32> = None;
        for i in 0..120 {
            let bpm = if i < 60 { 100.0 } else { 140.0 };
            let music = move |_: &Found| Heard {
                sound: Some(Sound { bass: 0.5, mid: 0.5, treble: 0.5, beat: 0.0, beats: 3, bpm }),
                palette: None,
                playing: true,
                dark: false,
                scene: None,
                ..Default::default()
            };
            rig.update(&w, cam, 1.0 / 60.0, 50.0 + i as f64 / 60.0, &music, &day, true);
            let p = rig.spin[&f.pos];
            if let Some(l) = last {
                let step = (p - l).rem_euclid(TAU);
                assert!(step < 0.05, "saut de {step} à l'image {i}");
            }
            last = Some(p);
        }
        // Plus de musique : la figure de l'heure commune, la même pour tous.
        let quiet = playing;
        rig.update(&w, cam, 1.0 / 60.0, 60.0, &quiet, &day, true);
        assert!(rig.spin.is_empty());
        assert_eq!(idle_phase(60.0, seed_of(f.pos)), idle_phase(60.0, seed_of(f.pos)));
        assert_ne!(idle_phase(60.0, seed_of(f.pos)), idle_phase(60.0, seed_of([5, 11, 4])));
        // Le stroboscope « au rythme » : sur le temps fort entendu, pas entre deux.
        let strobe = found(MachineKind::Strobe, 0, 1, 0);
        let mut rig = Rig { found: vec![strobe], ..Default::default() };
        let heard = |beat: f32| {
            move |_: &Found| Heard {
                sound: Some(Sound { bass: 0.5, mid: 0.5, treble: 0.5, beat, beats: 9, bpm: 120.0 }),
                palette: None,
                playing: true,
                dark: false,
                scene: None,
                ..Default::default()
            }
        };
        rig.update(&w, cam, 1.0 / 60.0, 7.3, &heard(1.0), &day, true);
        assert_eq!(rig.show.lights.len(), 1);
        rig.update(&w, cam, 1.0 / 60.0, 7.4, &heard(0.2), &day, true);
        assert!(rig.show.lights.is_empty());
    }

    /// (v509) « Une sorte de seed pour les machines de soirée pour qu'on ait tous les mêmes
    /// rotations et couleurs en même temps, obligatoirement, pendant une vidéo » : la cadence
    /// d'un écran avancée de proche en proche reste la même ; deux joueurs qui la suivent (l'un
    /// arrivé une seconde plus tard, avec une oreille qui comptait ses temps forts depuis
    /// ailleurs et un autre tempo) voient au même instant la même phase à chaque machine dès
    /// son arrivée, et les mêmes rayons (programme, couleur, place) une seconde après (la tête
    /// d'une lyre a sa vitesse) ; sans elle, leurs figures diffèrent.
    #[test]
    fn players_following_one_cadence_see_the_same_show() {
        let c0 = Cadence {
            beats: 40,
            since: 0.1,
            bpm: 124.0,
            phase: 1.0,
            levels: [0.6, 0.5, 0.4],
            palette: Some(Palette {
                colors: [[1.0, 0.2, 0.1], [0.1, 0.3, 1.0], [0.9, 0.9, 0.2]],
                count: 3,
            }),
            dark: false,
            scene: None,
        };
        // Avancée en deux fois ou d'un coup : la même.
        for (a, b) in [(0.3, 0.9), (1.0, 0.25), (0.05, 2.0)] {
            let (x, y) = (c0.now(a).now(b), c0.now(a + b));
            assert_eq!(x.beats, y.beats, "{a} {b}");
            assert!(
                (x.since - y.since).abs() < 1e-4 && (x.phase - y.phase).abs() < 1e-4,
                "{a} {b}"
            );
        }
        // 1,3 s plus tard au tempo 124 (un temps : 0,484 s) : deux temps de plus.
        let later = c0.now(1.3);
        assert_eq!(later.beats, 42);
        assert!((later.since - (1.4 - 2.0 * 60.0 / 124.0)).abs() < 1e-4);
        assert!((later.phase - (1.0 + phase_speed(124.0) * 1.3)).abs() < 1e-4);
        // Le son à suivre : nos niveaux, ses temps forts.
        let own = Sound {
            bass: 0.2,
            mid: 0.3,
            treble: 0.1,
            beat: 0.9,
            beats: 3,
            bpm: 98.0,
        };
        let s = later.sound(Some(&own));
        assert_eq!((s.beats, s.bpm, s.bass), (42, 124.0, 0.2));
        assert_eq!(later.sound(None).bass, 0.6);

        let w = world();
        let day = |_: Vec3| [1.0; 3];
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let laser = found(MachineKind::Laser, 1, 0, 0);
        let lyre = Found {
            pos: [8, 11, 4],
            ..found(MachineKind::Lyre, 1, 0, 0)
        };
        let both = vec![laser, lyre];
        let heard = |c: Option<Cadence>, own: Sound| {
            move |_: &Found| Heard {
                sound: Some(c.map_or(own, |c| c.sound(Some(&own)))),
                palette: c.and_then(|c| c.palette),
                playing: true,
                phase: c.map(|c| c.phase),
                ..Default::default()
            }
        };
        let ear_a = Sound {
            bass: 0.5,
            mid: 0.5,
            treble: 0.4,
            beat: 0.3,
            beats: 40,
            bpm: 124.0,
        };
        let ear_b = Sound {
            beats: 3,
            bpm: 118.0,
            ..ear_a
        };
        for shared in [true, false] {
            let mut a = Rig {
                found: both.clone(),
                ..Default::default()
            };
            let mut b = Rig {
                found: both.clone(),
                ..Default::default()
            };
            // Bob la reçoit à 1 s (le message d'après) et la fait avancer depuis.
            let c1 = c0.now(1.0);
            let mut apart = 0.0f32;
            for i in 0..240 {
                let t = i as f32 / 60.0;
                let clock = 50.0 + f64::from(t);
                let ca = shared.then(|| c0.now(t));
                a.update(&w, cam, 1.0 / 60.0, clock, &heard(ca, ear_a), &day, true);
                if i < 60 {
                    continue;
                }
                let cb = shared.then(|| c1.now(t - 1.0));
                b.update(&w, cam, 1.0 / 60.0, clock, &heard(cb, ear_b), &day, true);
                for f in &both {
                    let d = (a.spin[&f.pos] - b.spin[&f.pos]).rem_euclid(TAU);
                    apart = apart.max(d.min(TAU - d));
                }
                // Les rayons : mêmes nombre, places et couleurs, une fois que la tête de la
                // lyre de Bob, qui a sa vitesse, et la taille de ses mouvements (lissée) ont
                // rejoint celles d'Alice (une seconde après son arrivée).
                if shared && i >= 120 {
                    assert_eq!(a.show.beams.len(), b.show.beams.len(), "image {i}");
                    for (x, y) in a.show.beams.iter().zip(&b.show.beams) {
                        assert!(close_beams(x, y), "image {i} : {x:?} {y:?}");
                    }
                }
            }
            if shared {
                assert!(apart < 1e-3, "la même phase : {apart}");
            } else {
                assert!(apart > 0.05, "chacun la sienne : {apart}");
            }
        }
    }

    /// Deux traits de rayon presque au même endroit, de la même couleur et de la même force.
    fn close_beams(x: &BoltSeg, y: &BoltSeg) -> bool {
        let near = |p: &[f32], q: &[f32]| p.iter().zip(q).all(|(u, v)| (u - v).abs() < 1e-3);
        near(&x.a, &y.a)
            && near(&x.b, &y.b)
            && near(&x.color, &y.color)
            && near(&[x.force_a, x.force_b], &[y.force_a, y.force_b])
    }

    /// (v387) « Quand la vidéo s'arrête (pendant les pubs aussi), les machines rotatives
    /// reprennent leur position initiale (normalement par animation) et toutes les machines
    /// s'arrêtent ; et aussi, elles sont arrêtées par défaut » : la lyre éteinte ramène sa tête
    /// à sa place de départ, à sa vitesse (sans saut), le laser et le stroboscope s'éteignent ;
    /// leurs modèles restent. Sans vidéo (ni écran) dès le départ : arrêtées, la tête de la
    /// lyre à sa place. La vidéo repart : elles aussi.
    #[test]
    fn a_stopped_video_stops_the_machines_and_brings_the_lyre_home() {
        let w = world();
        let day = |_: Vec3| [1.0; 3];
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let music = |_: &Found| Heard {
            sound: Some(Sound { bass: 0.5, mid: 0.5, treble: 0.5, beat: 0.5, beats: 3, bpm: 120.0 }),
            palette: None,
            playing: true,
            dark: false,
            scene: None,
            ..Default::default()
        };
        let stopped = |_: &Found| Heard::default();
        // La lyre « Fixe », posée sans vidéo : arrêtée, la tête à sa place de départ.
        let lyre = found(MachineKind::Lyre, 5, 1, 0);
        let mut rig = Rig { found: vec![lyre], ..Default::default() };
        let dt = 1.0 / 60.0;
        rig.update(&w, cam, dt, 5.0, &stopped, &day, true);
        assert_eq!(rig.heads[&lyre.pos], LYRE_REST);
        assert!(rig.show.beams.is_empty() && rig.show.lights.is_empty());
        assert!(!rig.show.model.is_empty(), "son modèle est là");
        // La vidéo joue : sa tête va devant elle, à 45° ((v455) à l'écart de son centre près, qui
        // suit le son).
        for _ in 0..60 {
            rig.update(&w, cam, 1.0 / 60.0, 5.0, &music, &day, true);
        }
        let (_, shift_tilt) = center_shift(seed_of(lyre.pos), 3, MOVES_DEFAULT);
        let swing = rig.lyre_open[&lyre.pos].swing;
        assert!((rig.heads[&lyre.pos].1 - FRAC_PI_2 / 2.0 - shift_tilt * swing).abs() < 1e-3);
        assert!(!rig.show.beams.is_empty() && !rig.show.lights.is_empty());
        // La vidéo s'arrête : éteinte tout de suite, la tête revient à sa vitesse.
        let mut last = rig.heads[&lyre.pos];
        let mut frames = 0;
        while rig.heads[&lyre.pos] != LYRE_REST {
            rig.update(&w, cam, dt, 5.0, &stopped, &day, true);
            let now = rig.heads[&lyre.pos];
            assert!((now.0 - last.0).abs() <= PAN_SPEED * dt + 1e-5);
            assert!((now.1 - last.1).abs() <= TILT_SPEED * dt + 1e-5);
            assert!(rig.show.beams.is_empty() && rig.show.lights.is_empty());
            assert!(!rig.show.model.is_empty(), "son modèle reste");
            last = now;
            frames += 1;
            assert!(frames < 60, "en moins d'une seconde");
        }
        assert!(frames > 3, "en plusieurs images, pas d'un saut : {frames}");
        // Elle reste à sa place tant que la vidéo est arrêtée ; elle repart avec elle.
        rig.update(&w, cam, dt, 5.0, &stopped, &day, true);
        assert_eq!(rig.heads[&lyre.pos], LYRE_REST);
        rig.update(&w, cam, dt, 5.0, &music, &day, true);
        assert!(!rig.show.beams.is_empty());
        assert!(rig.heads[&lyre.pos].1 > 0.0);
        // Le laser et le stroboscope « Fixe » : éteints sans vidéo, allumés quand elle joue.
        for (kind, preset) in [(MachineKind::Laser, 1), (MachineKind::Strobe, 5)] {
            let f = found(kind, preset, 1, 0);
            let mut rig = Rig { found: vec![f], ..Default::default() };
            rig.update(&w, cam, dt, 5.0, &stopped, &day, true);
            assert!(rig.show.beams.is_empty() && rig.show.lights.is_empty(), "{kind:?}");
            assert!(!rig.show.model.is_empty());
            rig.update(&w, cam, dt, 5.0, &playing, &day, true);
            assert!(!rig.show.beams.is_empty(), "{kind:?} : la vidéo joue");
        }
    }

    /// (v448) « Je ne vois pas mon ombre du stroboscope, je devrais » : la lumière d'un éclat
    /// prend l'ombre des joueurs (`shadows`), ses ombres de blocs restent à bord net (`sharp`),
    /// et rien d'autre n'a changé : ponctuelle, sans rayons, un quart de bloc devant le tube,
    /// de la force et de la portée de `strobe_light`.
    #[test]
    fn the_strobe_light_takes_the_players_shadows() {
        let (at, front) = (Vec3::new(4.0, 12.0, -3.0), Vec3::new(0.0, -0.6, 0.8));
        let l = strobe_lamp(9, at, front, [1.0, 0.5, 0.25], 1.0, 1.0);
        assert!(
            l.shadows && l.sharp,
            "ombre des joueurs, bord net des blocs"
        );
        assert!(!l.no_map && !l.wait_for_map && !l.entities_only && !l.blocks_only);
        assert_eq!((l.id, l.kind, l.beam), (9, DynKind::Point, 0.0));
        assert_eq!(l.pos, (at + front * 0.25).to_array());
        assert_eq!((l.color, l.owner), ([1.0, 0.5, 0.25], 0));
        assert_eq!((l.intensity, l.range), strobe_light(1.0, 1.0));
        assert_eq!((l.intensity, l.range), (STROBE_INTENSITY, STROBE_RANGE));
        // La branche du stroboscope ne fait pas d'autre lumière que celle-là.
        let src = include_str!("machines.rs");
        let strobe = &src[src
            .find(concat!(
                "MachineKind::Strobe",
                " => {\n                    let body"
            ))
            .unwrap()..];
        let strobe = &strobe[..strobe.find("self.found = found;").unwrap()];
        assert!(strobe.contains("strobe_lamp(") && !strobe.contains("DynLight {"));
    }

    /// Le stroboscope : des éclats brefs (allumé un instant, éteint le reste du temps) ; « au
    /// rythme », un éclat par temps fort de la musique ; « fixe », toujours allumé. Jamais
    /// plus d'une dizaine d'éclats par seconde.
    #[test]
    fn the_strobe_flashes_briefly_and_on_the_beat() {
        let m = |preset| Machine { kind: MachineKind::Strobe, preset, color: 1, mount: 0, yaw: 0 };
        let quiet = Sound::idle(0.5);
        // Lent, moyen, rapide : tant d'éclats par seconde, allumé moins de 60 ms à chaque fois.
        for (preset, hz) in [(1u8, 2usize), (2, 5), (3, 9)] {
            let (mut flashes, mut on, mut lit) = (0, false, 0);
            for i in 0..2000 {
                let f = strobe_flash(m(preset), 10.0 + i as f64 / 1000.0, &quiet) > 0.0;
                if f && !on {
                    flashes += 1;
                }
                lit += usize::from(f);
                on = f;
            }
            assert_eq!(flashes, 2 * hz, "programme {preset}");
            assert!(lit <= 2 * hz * 60, "programme {preset} : allumé {lit} ms en 2 s");
        }
        // Au rythme : allumé juste après un temps fort, éteint entre deux.
        let beat = |since: f32| Sound { beat: (-since * BEAT_FADE).exp(), ..quiet };
        assert_eq!(strobe_flash(m(0), 1.0, &beat(0.01)), 1.0);
        assert_eq!(strobe_flash(m(0), 1.0, &beat(0.2)), 0.0);
        // Rafales : plusieurs éclats dans le tiers de seconde qui suit, puis rien.
        let mut burst = 0;
        let mut on = false;
        for i in 0..500 {
            let f = strobe_flash(m(4), 1.0, &beat(i as f32 / 1000.0)) > 0.0;
            burst += usize::from(f && !on);
            on = f;
        }
        assert!((3..=5).contains(&burst), "{burst} éclats");
        // Fixe : toujours allumé.
        assert!((0..50).all(|i| strobe_flash(m(5), i as f64 * 0.013, &quiet) > 0.3));
        // Dans le monde : à l'éclat, une lumière et son éclat ; entre deux, rien.
        let w = world();
        let f = found(MachineKind::Strobe, 1, 1, 0);
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let none = playing;
        let day = |_: Vec3| [1.0; 3];
        let cam = Vec3::new(4.5, 12.0, 0.0);
        rig.update(&w, cam, 1.0 / 60.0, 10.01, &none, &day, true);
        assert_eq!((rig.show.lights.len(), rig.show.beams.len()), (1, 1));
        // (v448) Cette lumière prend l'ombre des joueurs ; ses ombres de blocs restent nettes.
        let l = rig.show.lights[0];
        assert!(l.kind == DynKind::Point && l.shadows && l.sharp);
        rig.update(&w, cam, 1.0 / 60.0, 10.25, &none, &day, true);
        assert!(rig.show.lights.is_empty() && rig.show.beams.is_empty() && !rig.show.model.is_empty());
    }

    /// (v419) « Un bouton pour activer/désactiver que l'angle du faisceau varie selon l'intensité
    /// du son de la télé, angle maximum celui qui est réglé par le joueur » : gardé dans ses
    /// réglages. (v447) « On devrait clairement voir l'angle du faisceau varier en fonction de
    /// l'intensité jusqu'à sa valeur définie (qui est le maximum en variation et 1 en minimum) » :
    /// une lyre de 30° bat de 1° (le creux d'après chaque coup) à 30° (le coup) sur une musique ;
    /// 1° au silence et sur un son très calme ; grand ouvert sur un son fort tenu, à moitié
    /// environ sur un son moyen tenu ; son bord dans la même proportion ; coupé sur sa page, 30°
    /// toujours.
    ///
    /// (v451) Elle le fait d'office (Viendax n'avait pas vu la case, décochée au départ : rien ne
    /// variait chez lui) : une lyre jamais réglée, et ses dix lyres telles qu'elles sont
    /// enregistrées, avec leur « sa » faux d'avant. Seule sa page le coupe (« af »). Les jeux
    /// d'avant lisent toujours « sa » : il est écrit comme ils l'attendent.
    ///
    /// (v453) Le curseur « Angle minimum » va dans les deux sens : 0 % de 1° à l'angle réglé,
    /// 25 % de la moitié à lui, 50 % l'angle réglé fixe, 75 % l'inverse (l'angle réglé au calme,
    /// la moitié sur les coups), 100 % jusqu'à 1° sur les coups. Les réglages de la v451 (« am »)
    /// gardent leur effet.
    #[test]
    fn the_beam_of_a_lyre_follows_the_sound_unless_its_page_says_no() {
        assert!(!LyreLight::default().fixed_angle);
        let set = LyreLight {
            angle: 30.0,
            edge: 8.0,
            ..Default::default()
        };
        let fixed = LyreLight {
            fixed_angle: true,
            ..set
        };
        let text = |l: LyreLight| String::from_utf8(l.to_data()).unwrap();
        assert!(
            text(set).contains(r#""af":false"#) && text(set).ends_with(r#","sa":true}"#),
            "{}",
            text(set)
        );
        assert!(
            text(fixed).contains(r#""af":true"#) && text(fixed).ends_with(r#","sa":false}"#),
            "{}",
            text(fixed)
        );
        assert_eq!(LyreLight::from_data(&set.to_data()), Some(set));
        assert_eq!(LyreLight::from_data(&fixed.to_data()), Some(fixed));
        // Le texte reste court, et le relais le prend.
        assert!(text(fixed).len() < 256 && minelib_net::game::machine_data_sane(&fixed.to_data()));
        // Des réglages d'avant : sans « sa » (avant la v419), ou avec un « sa » faux que personne
        // n'avait choisi (trois lyres de Viendax, telles qu'enregistrées le 5 décembre à 21 h 04) :
        // elles suivent le son. Un « sa » vrai d'avant aussi.
        assert!(LyreLight::from_data(br#"{"a":20}"#).is_some_and(|l| !l.fixed_angle));
        for old in [
            &br#"{"i":20.0,"p":47.657764,"a":52.0,"e":5.0,"b":0.0,"bf":0.0,"s":1.0,"v":1.0,"r":true,"f":1.9999021,"d":0.05,"di":0.4,"ps":0.0,"o":true,"od":0.0,"en":false,"bl":false,"sa":false}"#[..],
            &br#"{"i":6.0,"p":40.0,"a":30.0,"e":5.0,"b":0.0,"bf":0.0,"s":1.0,"v":1.0,"r":true,"f":5.0,"d":0.05,"di":0.4,"ps":0.0,"o":true,"od":0.0,"en":false,"bl":false}"#[..],
            &br#"{"a":23.0,"sa":true}"#[..],
        ] {
            let l = LyreLight::from_data(old).unwrap();
            assert!(!l.fixed_angle && l.angle >= 23.0, "{l:?}");
        }
        // Ce que garde la page (le panneau de l'éditeur ne le connaît pas).
        assert!(LyreLight::from_placed(&fixed.to_placed(), &fixed).fixed_angle);
        assert!(!LyreLight::from_placed(&set.to_placed(), &set).fixed_angle);
        // (v451) « Fais un curseur pour l'intensité de cette variation » ; « Intensité de la
        // variation augmente l'angle minimum par rapport au réglé » : le curseur « Angle
        // minimum ». Au départ, 0 : de 1° à l'angle réglé. (v453) À deux sens : à 25 %, de 15° à
        // 30° ; à 50 %, 30° toujours ; à 75 %, l'inverse, 30° au calme et 15° au plus fort ; à
        // 100 %, 30° au calme et 1° au plus fort. Jamais sous 1°. Gardé avec ses réglages
        // (« ab ») ; un jeu d'avant, qui ne le connaît pas, lit « sa » : faux quand l'angle ne
        // varie plus.
        assert_eq!(LyreLight::default().min_angle, 0.0);
        let at = |v: f32| LyreLight {
            min_angle: v,
            ..set
        };
        let ends = |v: f32| (at(v).opened(0.0).angle, at(v).opened(1.0).angle);
        assert_eq!(ends(0.0), (1.0, 30.0));
        assert_eq!(ends(0.25), (15.0, 30.0));
        assert_eq!(ends(0.5), (30.0, 30.0));
        assert_eq!(ends(0.75), (30.0, 15.0));
        assert_eq!(ends(1.0), (30.0, 1.0));
        assert!(
            (at(0.25).opened(0.5).angle - 22.5).abs() < 1e-4
                && (at(0.25).opened(0.0).edge - 4.0).abs() < 1e-4
        );
        assert!(
            (at(0.75).opened(0.5).angle - 22.5).abs() < 1e-4
                && (at(0.75).opened(1.0).edge - 4.0).abs() < 1e-4
        );
        assert_eq!(
            (at(0.5).opened(0.3).angle, at(0.5).opened(0.7).edge),
            (30.0, 8.0)
        );
        assert_eq!(at(0.01).opened(0.0).angle, SOUND_ANGLE_MIN_DEG);
        assert_eq!(at(0.99).opened(1.0).angle, SOUND_ANGLE_MIN_DEG);
        // Pour 52° (l'exemple de Viendax).
        assert_eq!(sound_angle_ends(52.0, 0.0), (1.0, 52.0));
        assert_eq!(sound_angle_ends(52.0, 0.25), (26.0, 52.0));
        assert_eq!(sound_angle_ends(52.0, 0.5), (52.0, 52.0));
        assert_eq!(sound_angle_ends(52.0, 0.75), (52.0, 26.0));
        assert_eq!(sound_angle_ends(52.0, 1.0), (52.0, 1.0));
        for v in [0.25, 0.75] {
            assert!(
                text(at(v)).contains(&format!(r#""ab":{v}"#))
                    && text(at(v)).ends_with(r#","sa":true}"#),
                "{}",
                text(at(v))
            );
            assert_eq!(LyreLight::from_data(&at(v).to_data()), Some(at(v)));
            assert_eq!(
                LyreLight::from_placed(&at(v).to_placed(), &at(v)).min_angle,
                v
            );
        }
        assert!(
            text(at(0.5)).ends_with(r#","sa":false}"#),
            "{}",
            text(at(0.5))
        );
        // Un réglage de la v451 (« am » : 0,75, un seul sens, 35° — sa lyre en (−83, 149, −72),
        // telle qu'enregistrée le 6 décembre à 0 h 00) : le même effet, de 26,25° à 35°.
        let v451 = LyreLight::from_data(
            br#"{"i":20.0,"p":40.0,"a":35.0,"e":5.0,"af":false,"am":0.75,"sa":true}"#,
        )
        .unwrap();
        assert_eq!(v451.min_angle, 0.375);
        assert_eq!(
            (v451.opened(0.0).angle, v451.opened(1.0).angle),
            (26.25, 35.0)
        );
        assert_eq!(set.opened(0.0).angle, SOUND_ANGLE_MIN_DEG);
        assert_eq!((set.opened(1.0).angle, set.opened(1.0).edge), (30.0, 8.0));
        assert!((set.opened(0.5).angle - 15.5).abs() < 1e-4 && (set.opened(0.5).edge - 15.5 / 30.0 * 8.0).abs() < 1e-4);
        // Une musique : des coups de graves deux fois par seconde.
        let dt = 1.0 / 60.0;
        let music = |k: usize| {
            let hit = (-((k % 30) as f32 * dt) * 8.0).exp();
            Sound { bass: 0.45 + 0.5 * hit, mid: 0.6 + 0.1 * hit, treble: 0.5, beat: hit, beats: (k / 30) as u32, bpm: 120.0 }
        };
        let mut o = Opening::default();
        let (mut low, mut high) = (f32::MAX, 0.0f32);
        for k in 0..600 {
            let open = o.follow(Some(loudness(&music(k))), dt);
            if k >= 240 {
                (low, high) = (low.min(open), high.max(open));
            }
        }
        assert!(high > 0.97 && low < 0.1, "elle bat : de {low} à {high}");
        // Le silence : 1° (après la dernière note, il se referme en moins d'une seconde).
        for _ in 0..60 {
            o.follow(None, dt);
        }
        assert!(o.open < 0.01, "silence : {}", o.open);
        let mut w = world();
        let f = found(MachineKind::Lyre, 5, 2, 0);
        w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        // L'angle et le bord de sa lumière après 5 secondes d'un son tenu (`None` : rien).
        let run = |w: &World, s: Option<Sound>| {
            let heard = move |_: &Found| Heard { playing: true, sound: s, ..Default::default() };
            let mut rig = Rig { found: vec![f], rays: true, ..Default::default() };
            for k in 0..300 {
                rig.update(w, cam, dt, 5.0 + k as f64 * f64::from(dt), &heard, &day, true);
            }
            let l = rig.show.lights[0];
            (l.outer_deg, l.outer_deg - l.inner_deg)
        };
        let loud = Sound { bass: 0.95, mid: 0.9, treble: 0.85, beat: 0.0, beats: 0, bpm: 120.0 };
        let middle = Sound { bass: 0.4, mid: 0.4, treble: 0.4, ..loud };
        let calm = Sound { bass: 0.05, mid: 0.05, treble: 0.02, ..loud };
        w.set_machine_data(f.pos, &set.to_data());
        let (a, e) = run(&w, Some(loud));
        assert!((a - 30.0).abs() < 0.1 && (e - 8.0).abs() < 0.1, "fort : {a}° (bord {e}°)");
        let (a, e) = run(&w, Some(middle));
        assert!((12.0..18.0).contains(&a) && (e - a / 30.0 * 8.0).abs() < 0.1, "moyen : {a}° (bord {e}°)");
        let (a, _) = run(&w, Some(calm));
        assert!((a - SOUND_ANGLE_MIN_DEG).abs() < 0.1, "calme : {a}°");
        let (a, _) = run(&w, None);
        assert!((a - SOUND_ANGLE_MIN_DEG).abs() < 0.1, "rien : {a}°");
        w.set_machine_data(f.pos, &fixed.to_data());
        assert!(
            (run(&w, Some(calm)).0 - 30.0).abs() < 0.1,
            "coupé sur sa page : l'angle réglé"
        );
        // (v451) Angle minimum à 15° (25 %) : un son très calme la laisse à 15°, un son fort à 30°.
        w.set_machine_data(f.pos, &at(0.25).to_data());
        let (a, e) = run(&w, Some(calm));
        assert!(
            (a - 15.0).abs() < 0.1 && (e - 4.0).abs() < 0.1,
            "25 %, calme : {a}° (bord {e}°)"
        );
        assert!((run(&w, Some(loud)).0 - 30.0).abs() < 0.1, "25 %, fort");
        w.set_machine_data(f.pos, &at(0.5).to_data());
        assert!(
            (run(&w, Some(calm)).0 - 30.0).abs() < 0.1,
            "50 % : il ne varie plus"
        );
        assert!(
            (run(&w, Some(loud)).0 - 30.0).abs() < 0.1,
            "50 % : il ne varie plus"
        );
        // (v453) L'inverse : à 100 %, 30° au calme (et au silence), 1° sur un son fort tenu.
        w.set_machine_data(f.pos, &at(1.0).to_data());
        let (a, e) = run(&w, Some(calm));
        assert!(
            (a - 30.0).abs() < 0.1 && (e - 8.0).abs() < 0.1,
            "100 %, calme : {a}° (bord {e}°)"
        );
        assert!((run(&w, None).0 - 30.0).abs() < 0.1, "100 %, rien");
        let (a, _) = run(&w, Some(loud));
        assert!((a - SOUND_ANGLE_MIN_DEG).abs() < 0.1, "100 %, fort : {a}°");
        let (a, _) = run(&w, Some(middle));
        assert!((12.0..18.0).contains(&a), "100 %, moyen : {a}°");
        // (v451) Une lyre jamais réglée (aucun texte) : son angle par défaut, 11°, suit le son.
        w.set_machine_data(f.pos, &[]);
        let (a, _) = run(&w, Some(loud));
        assert!((a - 11.0).abs() < 0.1, "jamais réglée, fort : {a}°");
        let (a, _) = run(&w, Some(calm));
        assert!(
            (a - SOUND_ANGLE_MIN_DEG).abs() < 0.1,
            "jamais réglée, calme : {a}°"
        );
        // Et une des siennes, telle qu'enregistrée (« sa » faux) : de 52° à 1°.
        w.set_machine_data(
            f.pos,
            br#"{"i":20.0,"p":47.657764,"a":52.0,"e":5.0,"r":true,"o":true,"sa":false}"#,
        );
        let (a, _) = run(&w, Some(loud));
        assert!((a - 52.0).abs() < 0.1, "la sienne, fort : {a}°");
        let (a, _) = run(&w, Some(calm));
        assert!(
            (a - SOUND_ANGLE_MIN_DEG).abs() < 0.1,
            "la sienne, calme : {a}°"
        );
    }

    /// (v447) En test (le bouton « Tester » de sa page), sans vidéo : le tempo tranquille fait
    /// battre l'angle de 1° à l'angle réglé.
    #[test]
    fn a_tested_lyre_beats_its_angle_without_video() {
        let mut w = world();
        let f = found(MachineKind::Lyre, 5, 2, 0);
        w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
        w.set_machine_data(
            f.pos,
            &LyreLight {
                angle: 30.0,
                ..Default::default()
            }
            .to_data(),
        );
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let heard = |_: &Found| Heard { playing: true, test: true, ..Default::default() };
        let mut rig = Rig { found: vec![f], rays: true, ..Default::default() };
        let (mut low, mut high) = (f32::MAX, 0.0f32);
        for k in 0..600 {
            rig.update(&w, cam, 1.0 / 60.0, 5.0 + k as f64 / 60.0, &heard, &day, true);
            if k >= 120 {
                let a = rig.show.lights[0].outer_deg;
                (low, high) = (low.min(a), high.max(a));
            }
        }
        assert!(low < 3.0 && high > 28.0, "de {low}° à {high}°");
        // (v451) Pareil devant un écran qui n'a jamais rien fait entendre (sa page ne sait pas
        // écouter sa vidéo) : sans cela l'angle, qui suit le son d'office, resterait à 1° pour
        // toujours. Après du son, un silence : 1°.
        let deaf = |_: &Found| Heard {
            playing: true,
            deaf: true,
            ..Default::default()
        };
        let mut rig = Rig {
            found: vec![f],
            rays: true,
            ..Default::default()
        };
        let (mut low, mut high) = (f32::MAX, 0.0f32);
        for k in 0..600 {
            rig.update(
                &w,
                cam,
                1.0 / 60.0,
                5.0 + k as f64 / 60.0,
                &deaf,
                &day,
                true,
            );
            if k >= 120 {
                let a = rig.show.lights[0].outer_deg;
                (low, high) = (low.min(a), high.max(a));
            }
        }
        assert!(
            low < 3.0 && high > 28.0,
            "écran sourd : de {low}° à {high}°"
        );
        let silent = |_: &Found| Heard {
            playing: true,
            ..Default::default()
        };
        for k in 0..120 {
            rig.update(
                &w,
                cam,
                1.0 / 60.0,
                15.0 + k as f64 / 60.0,
                &silent,
                &day,
                true,
            );
        }
        let a = rig.show.lights[0].outer_deg;
        assert!((a - SOUND_ANGLE_MIN_DEG).abs() < 0.1, "silence : {a}°");
        // L'oreille d'un écran est sourde tant qu'aucun niveau non nul n'est arrivé, puis ne
        // l'est plus jamais, même dans un long silence.
        let mut ear = Ear::default();
        assert!(ear.deaf());
        for _ in 0..50 {
            ear.hear([0; 3], 0.04);
        }
        assert!(ear.deaf() && ear.sound().is_none());
        ear.hear([120, 80, 40], 0.04);
        assert!(!ear.deaf() && ear.sound().is_some());
        for _ in 0..100 {
            ear.hear([0; 3], 0.04);
        }
        assert!(!ear.deaf() && ear.sound().is_none());
        // (v488) « En solo aussi, les moteurs des lyres devraient fonctionner à tous les coups » :
        // une oreille qui a entendu, puis plus rien pendant `Ear::MUTE_S` secondes, est muette
        // (rien que des zéros, comme ici, ou plus aucun niveau) : sa page n'écoute plus. Le
        // premier niveau non nul la remet sur le son.
        let mut ear = Ear::default();
        ear.hear([120, 80, 40], 0.04);
        for k in 0..((Ear::MUTE_S / 0.04) as usize - 1) {
            ear.hear([0; 3], 0.04);
            ear.tick(0.04);
            assert!(!ear.mute(), "silence de {} s", (k + 1) as f32 * 0.04);
        }
        for _ in 0..3 {
            ear.hear([0; 3], 0.04);
            ear.tick(0.04);
        }
        assert!(ear.mute() && !ear.deaf(), "rien que des zéros");
        ear.hear([90, 60, 30], 0.04);
        assert!(!ear.mute() && ear.sound().is_some());
        for _ in 0..((Ear::MUTE_S * 60.0) as usize + 2) {
            ear.tick(1.0 / 60.0);
        }
        assert!(ear.mute(), "plus aucun niveau de la page");
        // Jamais rien entendu : sourde, pas muette.
        let mut never = Ear::default();
        for _ in 0..600 {
            never.tick(1.0 / 60.0);
        }
        assert!(never.deaf() && !never.mute());
        // Le jeu le dit aux machines (`Heard::deaf`).
        assert!(include_str!("session.rs").contains("is_none_or(|e| e.0.deaf() || e.0.mute())"));
        // Une lyre dont l'écran joue sans plus rien faire entendre reprend au tempo tranquille :
        // son faisceau se rouvre et sa tête bouge de nouveau.
        let head0 = rig.heads[&f.pos];
        let (mut low, mut high, mut moved) = (f32::MAX, 0.0f32, 0.0f32);
        for k in 0..600 {
            rig.update(
                &w,
                cam,
                1.0 / 60.0,
                17.0 + k as f64 / 60.0,
                &deaf,
                &day,
                true,
            );
            if k >= 120 {
                let a = rig.show.lights[0].outer_deg;
                (low, high) = (low.min(a), high.max(a));
                let h = rig.heads[&f.pos];
                moved = moved.max((h.0 - head0.0).abs() + (h.1 - head0.1).abs());
            }
        }
        assert!(low < 3.0 && high > 28.0, "muette : de {low}° à {high}°");
        assert!(moved > 0.05, "sa tête bouge : {moved}");
    }

    /// (v488) « La lumière des projecteurs ne doit pas passer à travers la télé » : le rayon d'un
    /// laser et le trait d'une lyre s'arrêtent au premier écran vidéo sur leur chemin, de face
    /// comme de dos ; à côté de l'écran, derrière eux ou plus loin que leur portée, rien ne
    /// change.
    #[test]
    fn a_video_screen_stops_the_beams_of_the_machines() {
        // Un écran géant debout (32 × 18), son milieu en (10, 9, 0), face à −X.
        let tv = minelib_render::LightPanel {
            center: [10.0, 9.0, 0.0],
            half_right: [0.0, 0.0, 16.0],
            half_up: [0.0, 9.0, 0.0],
        };
        let from = Vec3::new(0.0, 5.0, 2.0);
        let len = |dir: Vec3, reach: f32| panel_len(&[tv], from, dir.normalize(), reach);
        assert!((len(Vec3::X, 40.0) - 10.0).abs() < 1e-4);
        // De dos (parti de l'autre côté).
        let back = panel_len(&[tv], Vec3::new(25.0, 5.0, 2.0), -Vec3::X, 40.0);
        assert!((back - 15.0).abs() < 1e-4, "{back}");
        // En biais : plus loin.
        let d = Vec3::new(1.0, 0.2, 0.5);
        let t = len(d, 40.0);
        // À côté (au-dessus de son bord haut), dos à lui, portée plus courte : la longueur
        // d'avant.
        assert_eq!(len(Vec3::new(1.0, 2.0, 0.0), 40.0), 40.0);
        assert_eq!(len(-Vec3::X, 40.0), 40.0);
        assert_eq!(len(Vec3::X, 6.0), 6.0);
        // Deux écrans : le premier rencontré.
        let near = minelib_render::LightPanel {
            center: [4.0, 5.0, 2.0],
            half_right: [0.0, 0.0, 2.0],
            half_up: [0.0, 1.125, 0.0],
        };
        assert!((panel_len(&[tv, near], from, Vec3::X, 40.0) - 4.0).abs() < 1e-4);
        // Sans écran : rien ne change.
        assert_eq!(panel_len(&[], from, Vec3::X, 40.0), 40.0);
        // Les lasers et le trait des lyres y passent, et le réglage « Rayons de lumière » coupé
        // ne cache plus les rayons des lasers.
        let src = include_str!("machines.rs");
        let game = &src[..src.find("\nmod tests {").unwrap()];
        let flat: String = game.split_whitespace().collect();
        assert_eq!(
            flat.matches("=panel_len(&self.panels,from,dir,").count(),
            2,
            "le trait d'une lyre, le rayon d'un laser"
        );
        assert!(!game.contains("if !self.no_beams && light > 0.0"));
        assert!(
            (t - 11.36).abs() < 0.05 && ((from + d.normalize() * t).x - 10.0).abs() < 1e-3,
            "{t}"
        );
    }

    /// (v451) Le journal dit ce que font les lyres dont l'angle suit le son : une première ligne
    /// après 5 secondes, puis une par minute où elles le suivent ; combien de faisceaux, l'intensité
    /// entendue, leur ouverture, et les angles du plus large. Sans niveau reçu de la page, il le
    /// dit (le faisceau reste à 1°). Rien tant qu'aucune ne le suit.
    #[test]
    fn the_log_says_how_far_the_beams_open_with_the_sound() {
        let dt = 1.0 / 60.0;
        let mut log = OpenLog::default();
        // Aucune lyre ne suit le son : rien, et le temps ne compte pas.
        for _ in 0..6000 {
            assert_eq!(log.frame(dt), None);
        }
        // Deux lyres (30° et 52°) sur une musique, dix secondes : une ligne, à 5 secondes.
        let mut o = Opening::default();
        let mut lines = Vec::new();
        for k in 0..600 {
            let i = 0.3 + 0.6 * (-((k % 30) as f32 * dt) * 8.0).exp();
            let open = o.follow(Some(i), dt);
            log.note(Some(i), open, 30.0, 1.0 + 29.0 * open);
            log.note(Some(i), open, 52.0, 1.0 + 51.0 * open);
            lines.extend(log.frame(dt).map(|l| (k, l)));
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        let (k, l) = &lines[0];
        assert!((298..=301).contains(k), "à 5 s : image {k}");
        assert!(
            l.starts_with(
                "lyres : l'angle de 2 faisceaux suit le son — en 5 s, intensité entendue de 0.3"
            ),
            "{l}"
        );
        assert!(l.contains(" à 0.90 (100 % du temps), ouverture de "), "{l}");
        assert!(
            l.contains(" % à 100 % (le plus large, réglé à 52° : de ") && l.ends_with("° à 52.0°)"),
            "{l}"
        );
        // Puis une par minute. La page n'envoie plus de niveaux : le faisceau reste à 1°, et la
        // ligne le dit.
        let mut lines = Vec::new();
        for _ in 0..(55 * 60 + 5) {
            o.follow(None, dt);
            log.note(None, o.open, 30.0, 1.0 + 29.0 * o.open);
            lines.extend(log.frame(dt));
        }
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].starts_with(
                "lyres : l'angle de 2 faisceaux suit le son — en 60 s, intensité entendue de"
            ),
            "{}",
            lines[0]
        );
        let mut lines = Vec::new();
        for _ in 0..(60 * 60 + 2) {
            log.note(None, 0.0, 30.0, 1.0);
            lines.extend(log.frame(dt));
        }
        assert_eq!(
            lines,
            ["lyres : l'angle de 1 faisceau suit le son — en 60 s, aucun niveau de son reçu de la page, \
              ouverture de 0 % à 0 % (le plus large, réglé à 30° : de 1.0° à 1.0°)"]
        );
    }

    /// (v419) « Ajoute un curseur d'intensité au stroboscope, d'intensité/distance en une
    /// intensité » (Viendax, 30 novembre, 0 h 48) : ses réglages sont ceux d'un laser (le même
    /// texte court) ; à 100 %, son éclat d'avant (intensité 5, 14 blocs) ; à 200 %, deux fois
    /// plus fort et √2 fois plus loin, l'éclat de sa lampe aussi ; à 300 %, 24 blocs ; à 0 % :
    /// ni lumière ni éclat, sa lampe éteinte.
    #[test]
    fn a_strobe_has_one_intensity_for_its_flashes_and_their_reach() {
        let mut w = world();
        let f = found(MachineKind::Strobe, 5, 1, 0); // « Fixe » : toujours allumé
        w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
        let day = |_: Vec3| [1.0; 3];
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let playing = |_: &Found| Heard { playing: true, ..Default::default() };
        let flash = |w: &World| {
            let mut rig = Rig { found: vec![f], ..Default::default() };
            rig.update(w, cam, 1.0 / 60.0, 10.0, &playing, &day, true);
            let light = rig.show.lights.first().map(|l| (l.intensity, l.range));
            let glow = rig.show.beams.first().map_or(0.0, |b| b.force_a);
            (light, glow)
        };
        let (Some((i1, r1)), g1) = flash(&w) else {
            panic!("un stroboscope fixe éclaire");
        };
        assert!((r1 - STROBE_RANGE).abs() < 1e-5 && i1 > 0.0 && i1 <= STROBE_INTENSITY, "{i1} {r1}");
        let strobe = MachineKind::Strobe;
        assert_eq!(IntensitySettings::default_for(strobe).intensity, 1.0);
        assert_eq!(IntensitySettings::from_data(br#"{"i":9}"#, strobe).unwrap().intensity, STROBE_INTENSITY_MAX);
        w.set_machine_data(f.pos, &IntensitySettings { intensity: 2.0 }.to_data(strobe));
        let (Some((i2, r2)), g2) = flash(&w) else {
            panic!("à 200 % aussi");
        };
        assert!((i2 - 2.0 * i1).abs() < 1e-4 && (r2 - STROBE_RANGE * 2f32.sqrt()).abs() < 1e-4, "{i2} {r2}");
        assert!((g2 - 2.0 * g1).abs() < 1e-4, "l'éclat de sa lampe : {g2} / {g1}");
        w.set_machine_data(f.pos, &IntensitySettings { intensity: STROBE_INTENSITY_MAX }.to_data(strobe));
        let (Some((_, r3)), _) = flash(&w) else {
            panic!("à 300 % aussi");
        };
        assert!((r3 - 24.25).abs() < 0.01, "{r3}");
        w.set_machine_data(f.pos, &IntensitySettings { intensity: 0.0 }.to_data(strobe));
        assert_eq!(flash(&w), (None, 0.0), "0 % : éteint");
        let lamp = strobe_parts([1.0; 3], 0.0);
        assert!(!lamp[1].3 && !lamp[2].3, "sa lampe éteinte");
    }

    /// Le jeu retrouve les machines des chunks chargés (chacun tient la liste des siennes),
    /// de la plus proche à la plus lointaine. « Les machines peuvent aussi se poser contre le
    /// mur et être allongées et collées contre la poutre de scène, peu importe le sens » : son
    /// pied est au milieu de la face qui la porte (sol, plafond, mur), son dessus à l'opposé,
    /// son devant où on l'a tourné ; contre une poutre de scène (plus étroite que sa case),
    /// elle avance jusqu'à la toucher.
    /// (v419) « Tu peux facilement gratter 0,5 bloc de moins vers là où est posée la machine pour
    /// que la hitbox soit plus petite et plus proche de la machine » (Viendax, 30 novembre,
    /// 1 h 04). La boîte de chaque machine (`MachineKind::reach`) va jusqu'au haut de son modèle,
    /// la tête de la lyre dans toutes ses positions : jamais plus court (on viserait à travers),
    /// au plus un pixel au-delà. Posée sous une poutre de scène, elle part d'où la machine la
    /// touche et s'arrête sous elle.
    #[test]
    fn the_box_of_a_machine_stops_at_the_top_of_its_model() {
        // Le plus haut point des pièces `parts` placées par `xf` (seizièmes, depuis le pied).
        fn top(xf: Mat4, parts: &[Part]) -> f32 {
            parts
                .iter()
                .flat_map(|(a, b, _, _)| {
                    (0..8).map(move |i| {
                        Vec3::new(
                            if i & 1 == 0 { a[0] } else { b[0] },
                            if i & 2 == 0 { a[1] } else { b[1] },
                            if i & 4 == 0 { a[2] } else { b[2] },
                        )
                    })
                })
                .map(|c| xf.transform_point3(c).y)
                .fold(f32::MIN, f32::max)
        }
        let mut lyre = top(Mat4::IDENTITY, &lyre_base());
        // Sa tête bascule jusqu'à 135° de chaque côté (sa rotation ne change pas sa hauteur).
        for k in -135..=135 {
            let (yoke, head) = lyre_head(Mat4::IDENTITY, 1.0, (k as f32).to_radians());
            lyre = lyre.max(top(yoke, &LYRE_YOKE)).max(top(head, &lyre_head_parts(WHITE, 1.0)));
        }
        let laser = top(Mat4::IDENTITY, &LASER_BASE)
            .max(top(laser_body(Mat4::IDENTITY), &laser_parts(WHITE, true)));
        let strobe = top(Mat4::IDENTITY, &STROBE_BASE)
            .max(top(strobe_body(Mat4::IDENTITY), &strobe_parts(WHITE, 1.0)));
        for (kind, h) in [(MachineKind::Lyre, lyre), (MachineKind::Laser, laser), (MachineKind::Strobe, strobe)] {
            let reach = f32::from(kind.reach());
            assert!(h <= reach && h > reach - 1.0, "{kind:?} : modèle de {h} pixels, boîte de {reach}");
        }
        // Une lyre suspendue sous une poutre couchée : son pied est 4 pixels plus haut que sa
        // case (dans la poutre) ; sa boîte va du haut de sa case jusqu'à sa tête, 6 pixels plus
        // court qu'avant (10 pixels au lieu de 16).
        let mut w = world();
        w.set(20, 16, 4, registry::registry().by_key("truss:x").unwrap());
        let m = Machine { kind: MachineKind::Lyre, preset: 0, color: 0, mount: 1, yaw: 0 };
        w.set(20, 15, 4, registry::machine_block(m));
        let mut rig = Rig::default();
        rig.scan(&w, Vec3::new(20.0, 14.0, 4.0), 0.1);
        let f = *rig.found.iter().find(|f| f.pos == [20, 15, 4]).unwrap();
        let (lo, hi) = minelib_world::raycast::selection_box(&w, [20, 15, 4]);
        let tip = f.frame().transform_point3(Vec3::new(0.0, lyre, 0.0)).y;
        assert!(lo[1] <= tip && tip - lo[1] < 1.0 / 16.0, "boîte de {} à {}, tête à {tip}", lo[1], hi[1]);
        assert!((hi[1] - 16.0).abs() < 1e-5 && (hi[1] - lo[1] - 10.0 / 16.0).abs() < 1e-5);
        assert!(f.frame().transform_point3(Vec3::ZERO).y > hi[1], "le pied touche la poutre");
    }

    #[test]
    fn machines_are_found_and_fixed_on_any_side_against_what_carries_them() {
        let mut w = world();
        let reg = registry::registry();
        let block = |kind, mount, yaw| registry::machine_block(Machine { kind, preset: 2, color: 4, mount, yaw });
        // Une lyre au sol, tournée d'un cran.
        w.set(4, 11, 4, block(MachineKind::Lyre, 0, 1));
        // Un laser suspendu sous une poutre couchée, en l'air.
        w.set(20, 16, 4, reg.by_key("truss:x").unwrap());
        w.set(20, 15, 4, block(MachineKind::Laser, 1, 0));
        // Un stroboscope contre un mur de pierre (le mur est à −x : son dessus regarde +x).
        w.set(-10, 13, 4, BlockId::STONE);
        w.set(-9, 13, 4, block(MachineKind::Strobe, 2, 0));
        // Une lyre contre le poteau d'une poutre debout (la poutre est à +z).
        w.set(4, 14, 21, reg.by_key("truss").unwrap());
        w.set(4, 14, 20, block(MachineKind::Lyre, 5, 2));
        let mut rig = Rig::default();
        rig.scan(&w, Vec3::new(5.0, 12.0, 5.0), 0.1);
        assert_eq!(rig.found.len(), 4);
        assert_eq!(rig.found[0].pos, [4, 11, 4], "la plus proche d'abord");
        let at = |rig: &Rig, p: [i32; 3]| *rig.found.iter().find(|f| f.pos == p).unwrap();
        let foot = |f: &Found| f.frame().transform_point3(Vec3::ZERO);
        let dir = |f: &Found, v: Vec3| f.frame().transform_vector3(v).normalize();
        // Au sol : son pied au sol, son dessus vers le haut, son devant tourné (cran 1 : +x).
        let f = at(&rig, [4, 11, 4]);
        assert_eq!((f.machine.preset, f.machine.color, f.gap), (2, 4, 0.0));
        assert!((foot(&f) - Vec3::new(4.5, 11.0, 4.5)).length() < 1e-4);
        assert!((dir(&f, Vec3::Y) - Vec3::Y).length() < 1e-4 && (dir(&f, Vec3::Z) - Vec3::X).length() < 1e-4);
        // Suspendue : son dessus vers le bas, son pied contre le tube de la poutre (4 pixels
        // au-dessus de sa case).
        let f = at(&rig, [20, 15, 4]);
        assert_eq!(f.gap, 4.0);
        assert!((foot(&f) - Vec3::new(20.5, 16.25, 4.5)).length() < 1e-4, "{}", foot(&f));
        assert!((dir(&f, Vec3::Y) - Vec3::NEG_Y).length() < 1e-4);
        // Contre le mur : son pied sur le mur, son dessus vers +x, allongée vers le haut.
        let f = at(&rig, [-9, 13, 4]);
        assert_eq!(f.gap, 0.0);
        assert!((foot(&f) - Vec3::new(-9.0, 13.5, 4.5)).length() < 1e-4, "{}", foot(&f));
        assert!((dir(&f, Vec3::Y) - Vec3::X).length() < 1e-4 && (dir(&f, Vec3::Z) - Vec3::Y).length() < 1e-4);
        // Contre la poutre debout : avancée de 4 pixels jusqu'à son poteau, allongée vers le
        // bas (cran 2).
        let f = at(&rig, [4, 14, 20]);
        assert_eq!(f.gap, 4.0);
        assert!((foot(&f) - Vec3::new(4.5, 14.5, 21.25)).length() < 1e-4, "{}", foot(&f));
        assert!((dir(&f, Vec3::Y) - Vec3::NEG_Z).length() < 1e-4 && (dir(&f, Vec3::Z) - Vec3::NEG_Y).length() < 1e-4);
        // Dans tous les sens, son repère reste droit (ni miroir ni étirement).
        for f in &rig.found {
            let (x, y, z) = (dir(f, Vec3::X), dir(f, Vec3::Y), dir(f, Vec3::Z));
            assert!((x.cross(y) - z).length() < 1e-4, "{f:?}");
        }
        // Et elle fait son spectacle de là : le laser suspendu tire vers son devant, de sous
        // la poutre.
        let quiet = playing;
        let day = |_: Vec3| [1.0; 3];
        rig.update(&w, Vec3::new(20.0, 13.0, 8.0), 1.0 / 60.0, 3.0, &quiet, &day, true);
        let hung = at(&rig, [20, 15, 4]);
        let front = dir(&hung, Vec3::Z);
        let rays: Vec<&BoltSeg> = rig
            .show
            .beams
            .iter()
            .filter(|b| b.a[3] == minelib_render::BOLT_BEAM && (Vec3::from_slice(&b.a[..3]) - hung.center()).length() < 1.0)
            .collect();
        assert!(!rays.is_empty());
        for r in rays {
            let d = (Vec3::from_slice(&r.b[..3]) - Vec3::from_slice(&r.a[..3])).normalize();
            assert!(d.dot(front) > 0.5, "{d}");
        }
        // Retirée : elle n'est plus trouvée (au relevé suivant, une demi-seconde après).
        w.set(4, 11, 4, BlockId::AIR);
        rig.scan(&w, Vec3::new(5.0, 12.0, 5.0), 0.1);
        assert_eq!(rig.found.len(), 4);
        rig.scan(&w, Vec3::new(5.0, 12.0, 5.0), 0.5);
        assert_eq!(rig.found.len(), 3);
        // La pose. Sur le dessus d'un bloc : au sol, son devant vers celui qui la pose.
        let b = [0, 10, 0];
        let front_of = |(mount, yaw): (u8, u8)| vec3(registry::machine_front(mount, yaw));
        let p = placed([0, 1, 0], Vec3::new(0.1, -0.3, -1.0), Vec3::ZERO, b);
        assert_eq!((p.0, front_of(p)), (0, Vec3::Z));
        let p = placed([0, 1, 0], Vec3::new(1.0, 0.0, 0.2), Vec3::ZERO, b);
        assert_eq!((p.0, front_of(p)), (0, Vec3::NEG_X));
        // Sous un bloc : suspendue, son devant vers lui aussi.
        let p = placed([0, -1, 0], Vec3::new(0.0, 0.6, 1.0), Vec3::ZERO, b);
        assert_eq!((registry::machine_normal(p.0), front_of(p)), ([0, -1, 0], Vec3::NEG_Z));
        // Contre un côté (la face +x du bloc) : allongée vers le bord visé ; au milieu, vers le
        // haut.
        let face = Vec3::new(1.0, 10.5, 0.5);
        for (aim, want) in [
            (Vec3::ZERO, Vec3::Y),
            (Vec3::new(0.0, 0.4, 0.1), Vec3::Y),
            (Vec3::new(0.0, -0.4, 0.1), Vec3::NEG_Y),
            (Vec3::new(0.0, 0.1, 0.4), Vec3::Z),
            (Vec3::new(0.0, -0.1, -0.4), Vec3::NEG_Z),
        ] {
            let p = placed([1, 0, 0], Vec3::NEG_X, face + aim, b);
            assert_eq!(registry::machine_normal(p.0), [1, 0, 0]);
            assert_eq!(front_of(p), want, "visé en {aim}");
        }
    }

    /// La page d'une machine : une seule page ; ses programmes et ses neuf couleurs se cliquent,
    /// sans se chevaucher, dans son cadre, à toutes les tailles de fenêtre. (v447) Une lyre : « < »,
    /// son programme, « > » et « Liste » sur sa rangée ; ses 26 programmes dans sa liste, à la
    /// place des réglages de sa lumière (qui ne s'y cliquent que la liste ouverte), les « … sync »
    /// d'abord sous leur titre, les autres sous le leur ; leurs noms et les titres tiennent, dans
    /// toutes les langues.
    #[test]
    fn the_page_of_a_machine_has_its_programs_and_colours_on_one_page() {
        let apart = |r: &Rect, o: &Rect| r.0 >= o.0 + o.2 || o.0 >= r.0 + r.2 || r.1 >= o.1 + o.3 || o.1 >= r.1 + r.3;
        let within = |r: &Rect, o: &Rect| r.0 >= o.0 && r.0 + r.2 <= o.0 + o.2 && r.1 >= o.1 && r.1 + r.3 <= o.1 + o.3;
        let center = |r: &Rect| (r.0 + r.2 / 2.0, r.1 + r.3 / 2.0);
        // Un texte dans toutes les langues de l'interface.
        let langs = |fr: &str| -> Vec<String> {
            (0..crate::i18n::LANGS.len()).map(|l| crate::i18n::lookup(l, fr).unwrap_or(fr).to_string()).collect()
        };
        for (size, kind) in [(960.0f32, 540.0f32), (1280.0, 720.0), (1920.0, 1080.0), (2560.0, 1440.0), (800.0, 600.0), (1366.0, 768.0), (1920.0, 1079.0)]
            .into_iter()
            .flat_map(|size| MachineKind::ALL.map(|k| (size, k)))
        {
            let p = Page::new(size, kind);
            let mut rects: Vec<Rect> = p.colors.to_vec();
            rects.push(p.close);
            rects.push(p.test);
            // (v401) Une lyre : la place des réglages de sa lumière, sur sa page, sous ce
            // qu'elle entend, au-dessus de « Fermer », d'au moins douze lignes. (v416) Un laser,
            // (v419) un stroboscope : celle de son intensité, deux lignes.
            let area = p.light.expect("la place de ses réglages");
            let rows = if kind == MachineKind::Lyre { 12.0 } else { 2.0 };
            assert!(area.1 >= p.panel.1 + 116.0 * p.s && area.3 >= rows * 12.0 * p.s, "{size:?} : {area:?}");
            assert_eq!(p.pick(center(&area), false), None);
            rects.push(area);
            let width = |t: &str| Ui::text_width(t, p.s);
            match p.stepper {
                Some(row) => {
                    assert_eq!(kind, MachineKind::Lyre);
                    rects.extend(row);
                    let [prev, name, next, toggle] = row;
                    for list in [false, true] {
                        assert_eq!(p.pick(center(&prev), list), Some(Pick::Step(-1)));
                        assert_eq!(p.pick(center(&next), list), Some(Pick::Step(1)));
                        assert_eq!(p.pick(center(&name), list), Some(Pick::List));
                        assert_eq!(p.pick(center(&toggle), list), Some(Pick::List));
                    }
                    for t in ["Liste", "Lumière"].into_iter().flat_map(langs) {
                        assert!(width(&t) <= toggle.2, "{t} à {size:?}");
                    }
                    // Sa liste : tous ses programmes, une fois chacun, dans l'ordre de la page.
                    let order: Vec<u8> = p.presets.iter().map(|x| x.0).collect();
                    assert_eq!(order, program_order(kind));
                    let titles = p.titles.expect("ses titres");
                    let mut list: Vec<Rect> = Vec::new();
                    for (&(x, y), t) in titles.iter().zip([LIST_SYNC, LIST_OTHERS]) {
                        for t in langs(t) {
                            assert!(x >= area.0 && x + width(&t) <= area.0 + area.2, "{t} à {size:?}");
                        }
                        list.push((x, y, width(t), 10.0 * p.s));
                    }
                    for (preset, r) in &p.presets {
                        assert!(within(r, &area), "{size:?} : {r:?} hors de {area:?}");
                        for o in &list {
                            assert!(apart(r, o), "{size:?} : {r:?} sur {o:?}");
                        }
                        list.push(*r);
                        assert_eq!(p.pick(center(r), true), Some(Pick::Preset(*preset)));
                        assert_eq!(p.pick(center(r), false), None, "liste fermée : les réglages de sa lumière");
                        for n in langs(preset_name(kind, *preset)) {
                            assert!(width(&n) <= r.2 && width(&n) <= name.2, "{n} à {size:?}");
                        }
                        // Les « … sync » sous le premier titre, les autres sous le second.
                        let under = if sync_prog(*preset) { 0 } else { 1 };
                        assert!(r.1 > titles[under].1, "{preset}");
                        if under == 0 {
                            assert!(r.1 < titles[1].1, "{preset}");
                        }
                    }
                }
                None => {
                    assert_ne!(kind, MachineKind::Lyre);
                    assert!(p.titles.is_none());
                    assert_eq!(p.presets.len(), usize::from(registry::presets_of(kind)));
                    for (i, (preset, r)) in p.presets.iter().enumerate() {
                        assert_eq!(usize::from(*preset), i);
                        rects.push(*r);
                        for list in [false, true] {
                            assert_eq!(p.pick(center(r), list), Some(Pick::Preset(*preset)));
                        }
                        assert!(width(preset_name(kind, *preset)) <= r.2, "{} à {size:?}", preset_name(kind, *preset));
                    }
                }
            }
            for (i, r) in rects.iter().enumerate() {
                assert!(within(r, &p.panel), "{size:?} : {r:?}");
                for o in &rects[..i] {
                    assert!(apart(r, o), "{size:?} : {r:?} sur {o:?}");
                }
            }
            assert!(p.panel.0 >= 0.0 && p.panel.0 + p.panel.2 <= size.0);
            assert!(p.panel.1 >= 0.0 && p.panel.1 + p.panel.3 <= size.1);
            for list in [false, true] {
                for i in 0..9 {
                    let r = p.colors[i];
                    assert_eq!(p.pick(center(&r), list), Some(Pick::Color(i as u8)));
                }
                let r = p.close;
                assert_eq!(p.pick((r.0 + 2.0, r.1 + 2.0), list), Some(Pick::Close));
                // (v405) « Tester », à côté.
                assert_eq!(p.pick(center(&p.test), list), Some(Pick::Test));
                assert_eq!(p.pick((p.panel.0 + 3.0, p.panel.1 + 3.0), list), None);
            }
            assert!(width("Test : 20 s") <= p.test.2 && width("Tester") <= p.test.2);
            assert!(p.over((p.panel.0 + 3.0, p.panel.1 + 3.0)) && !p.over((1.0, 1.0)));
        }
    }

    /// (v447) Les programmes de la lyre : « sync » à la fin du nom de ceux qui visent le point
    /// commun, et d'eux seuls ; dans l'ordre de la page, les « … sync » d'abord ; « < » et « > »
    /// font le tour de la liste ; « Auto » ne prend que des programmes sans « sync », « Auto
    /// sync » que des « … sync », les mêmes pour toutes les lyres au même temps fort ; chaque
    /// « … sync » a son pareil sans point commun (une lyre sans télé).
    #[test]
    fn the_sync_programs_of_a_lyre_come_first_and_say_so() {
        for kind in MachineKind::ALL {
            let order = program_order(kind);
            let mut sorted = order.clone();
            sorted.sort_unstable();
            assert_eq!(sorted, (0..registry::presets_of(kind)).collect::<Vec<_>>());
            let mut p = order[0];
            for want in order.iter().cycle().skip(1).take(order.len()) {
                p = step_program(kind, p, 1);
                assert_eq!(p, *want);
            }
            assert_eq!(step_program(kind, order[0], -1), *order.last().unwrap());
            assert_eq!(step_program(kind, *order.last().unwrap(), 1), order[0]);
        }
        assert_eq!(LYRE_PROGRAMS.len(), usize::from(registry::LYRE_PRESETS));
        for (i, name) in LYRE_PROGRAMS.iter().enumerate() {
            let m = Machine { kind: MachineKind::Lyre, preset: i as u8, color: 0, mount: 0, yaw: 0 };
            assert_eq!(name.ends_with(" sync"), is_sync(m), "{name}");
            assert_eq!(is_sync(m), sync_prog(i as u8), "{name}");
            if is_sync(m) && i as u8 != S_AUTO {
                let plain = unsynced(i as u8);
                assert!(!sync_prog(plain) && plain != 0, "{name}");
                // Le même mouvement, sans point commun (Éventail : le Balayage ; Croix : la Vague).
                let base = LYRE_PROGRAMS[usize::from(plain)];
                let stem: String = name.chars().take(4).collect();
                assert!(base.starts_with(&stem) || matches!(i as u8, S_FAN | S_CROSS), "{name} : {base}");
            }
        }
        assert!(!is_sync(Machine { kind: MachineKind::Laser, preset: 5, color: 0, mount: 0, yaw: 0 }));
        let order = program_order(MachineKind::Lyre);
        let first_other = order.iter().position(|p| !sync_prog(*p)).unwrap();
        assert_eq!(first_other, usize::from(registry::LYRE_PRESETS - FIRST_SYNC));
        assert!(order[first_other..].iter().all(|p| !sync_prog(*p)));
        let lyre = |preset| Machine { kind: MachineKind::Lyre, preset, color: 0, mount: 0, yaw: 0 };
        let mut tour = std::collections::HashSet::new();
        for beats in 0..400 {
            let s = Sound { beats, ..Sound::idle(1.0) };
            for seed in [1, 2, 3, 77] {
                let a = program(lyre(0), &s, seed);
                assert!(!sync_prog(a) && a != 0);
                let b = program(lyre(S_AUTO), &s, seed);
                assert!(sync_prog(b) && b != S_AUTO);
                assert_eq!(b, program(lyre(S_AUTO), &s, 1), "les mêmes pour toutes");
                tour.insert(b);
            }
        }
        assert_eq!(tour.len(), SYNC_TOUR.len());
    }

    /// (v447) Viser un point : pour toutes les poses de la lyre (au sol, au plafond, aux murs,
    /// tournée de quart en quart), le faisceau de la tête tournée par `aim_at` passe par le point
    /// visé (à moins de 135° de son axe), dans les butées de la tête ; de deux poses qui y mènent,
    /// celle que la tête rejoint le plus vite.
    #[test]
    fn a_lyre_aims_its_beam_at_a_point_however_it_is_mounted() {
        for mount in 0..registry::MACHINE_MOUNTS {
            for yaw in 0..registry::MACHINE_YAWS {
                let f = Found {
                    pos: [3, 20, -2],
                    machine: Machine { kind: MachineKind::Lyre, preset: S_FIXED, color: 0, mount, yaw },
                    gap: 0.0,
                };
                let base = f.frame();
                let pivot = base.transform_point3(Vec3::new(0.0, LYRE_TURNTABLE + LYRE_PIVOT, 0.0));
                let (up, front) = f.axes();
                let right = up.cross(front);
                for a in 0..12 {
                    for b in 1..9 {
                        // De l'axe de la lyre à 120° de lui, tout autour.
                        let (az, el) = (a as f32 * TAU / 12.0, b as f32 * 15.0f32.to_radians());
                        let d = up * el.cos() + (right * az.cos() + front * az.sin()) * el.sin();
                        let target = pivot + d * 12.0;
                        for now in [(0.0, 0.0), (2.5, -1.0), (-4.0, 2.0)] {
                            let (pan, tilt) = aim_at(base, target, now);
                            assert!(pan.abs() <= PAN_LIMIT + 1e-4 && tilt.abs() <= TILT_LIMIT + 1e-4);
                            let (_, head) = lyre_head(base, pan, tilt);
                            let from = head.transform_point3(Vec3::ZERO);
                            let dir = head.transform_vector3(Vec3::Y).normalize();
                            let to = target - from;
                            assert!(to.cross(dir).length() < 1e-3 * to.length() && to.dot(dir) > 0.0, "pose {mount}/{yaw}, visé {d}, de {now:?}");
                            // L'autre pose qui y mène (pan ± π, −tilt) n'est pas plus rapide à rejoindre.
                            let cost = |p: f32, t: f32| ((p - now.0).abs() / PAN_SPEED).max((t - now.1).abs() / TILT_SPEED);
                            for flip in [std::f32::consts::PI, -std::f32::consts::PI] {
                                let p = pan + flip;
                                if p.abs() <= PAN_LIMIT {
                                    assert!(cost(pan, tilt) <= cost(p, -tilt) + 1e-4);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// (v455) Ce que vise une lyre « … sync » à une image : le départ et la direction de son
    /// faisceau, son point à elle à cet instant (`sync_own_point`, suivant le son) et l'endroit que
    /// vise sa figure autour de lui (le calcul du jeu, refait).
    #[derive(Clone, Copy, Debug)]
    struct Aim {
        from: Vec3,
        dir: Vec3,
        own: Vec3,
        target: Vec3,
    }

    impl Aim {
        /// La distance de `p` à son faisceau (devant elle).
        fn off(&self, p: Vec3) -> f32 {
            let to = p - self.from;
            if to.dot(self.dir) <= 0.0 {
                return f32::INFINITY;
            }
            to.cross(self.dir).length()
        }
    }

    /// (v453) La musique forte et tenue des essais des lyres « … sync » (leurs mouvements suivent
    /// le son).
    const LOUD: Sound = Sound {
        bass: 0.95,
        mid: 0.9,
        treble: 0.85,
        beat: 0.0,
        beats: 3,
        bpm: 120.0,
    };

    /// Des lyres de toutes les poses autour d'une télé, au programme `prog`, qui la suivent
    /// (`r`) : (v455) ce qu'elles visent à chacune des `then` images après les `frames` premières.
    /// (v453) Sur une musique forte et tenue, chaque lyre aux mouvements d'avant (« Amplitude des
    /// mouvements » à 50 %).
    fn synced(prog: u8, r: SyncRef, frames: usize, then: usize) -> Vec<Vec<Aim>> {
        let data = LyreLight {
            moves: 0.5,
            ..Default::default()
        }
        .to_data();
        synced_with(prog, r, frames, then, &data, Some(LOUD))
    }

    /// (v453) Pareil, chaque lyre avec les réglages `data` (le texte de sa case) ; (v455) sur le son
    /// `sound` (`None` : rien d'entendu).
    fn synced_with(
        prog: u8,
        r: SyncRef,
        frames: usize,
        then: usize,
        data: &[u8],
        sound: Option<Sound>,
    ) -> Vec<Vec<Aim>> {
        let mut w = world();
        let mount_of = |n: [i32; 3]| (0..registry::MACHINE_MOUNTS).find(|m| registry::machine_normal(*m) == n).unwrap();
        let lyre = |pos: [i32; 3], mount: u8, yaw: u8| Found {
            pos,
            machine: Machine { kind: MachineKind::Lyre, preset: prog, color: 0, mount, yaw },
            gap: 0.0,
        };
        let lyres = [
            lyre([0, 11, 0], mount_of([0, 1, 0]), 0),
            lyre([6, 19, 3], mount_of([0, -1, 0]), 1),
            lyre([-5, 15, 8], mount_of([0, 0, -1]), 2),
            lyre([-3, 18, -9], mount_of([0, -1, 0]), 3),
        ];
        // (Leurs blocs : une case ne garde de réglages que s'il y a une machine.)
        for f in &lyres {
            w.set(f.pos[0], f.pos[1], f.pos[2], registry::machine_block(f.machine));
            w.set_machine_data(f.pos, data);
        }
        let moves = LyreLight::from_data(data).map_or(MOVES_DEFAULT, |l| l.moves);
        let cam = Vec3::new(0.0, 14.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let heard = move |_: &Found| Heard {
            playing: true,
            sound,
            sync: Some(r),
            ..Default::default()
        };
        let mut rig = Rig { found: lyres.to_vec(), ..Default::default() };
        let mut out = Vec::new();
        for k in 0..frames + then {
            let clock = 3.0 + k as f64 / 60.0;
            rig.update(&w, cam, 1.0 / 60.0, clock, &heard, &day, true);
            if k >= frames {
                let common = rig.common[&r.seed].0;
                let now = sound.unwrap_or_else(|| Sound::idle(clock));
                out.push(
                    lyres
                        .iter()
                        .map(|f| {
                            let (pan, tilt) = rig.heads[&f.pos];
                            let (_, head) = lyre_head(f.frame(), pan, tilt);
                            let swing = rig.lyre_open[&f.pos].swing;
                            let own = sync_own_point(&r, seed_of(f.pos), now.beats, moves);
                            let own = r.point + (own - r.point) * swing;
                            let figure = sync_target(prog, &r, common, &now, f.center()) - r.point;
                            Aim {
                                from: head.transform_point3(Vec3::ZERO),
                                dir: head.transform_vector3(Vec3::Y).normalize(),
                                own,
                                target: own + figure * moves_size(moves) * swing,
                            }
                        })
                        .collect(),
                );
            }
        }
        assert_eq!(rig.common.len(), 1, "une phase commune par télé");
        out
    }

    /// (v447) « Toutes les lyres doivent pouvoir avoir le même point de référence » : des lyres
    /// posées au sol, au plafond et au mur, tournées chacune autrement, (v455) à 0 % d'amplitude,
    /// visent toutes le point commun, en « Fixe sync » comme en « Cercle sync » (la figure n'a
    /// plus de taille). Plus haut, chacune vise son point à elle (`sync_own_point`) : en « Fixe
    /// sync », lui ; en « Cercle sync », « Huit sync », « Carré sync » et « Lissajous sync », la
    /// même figure au même instant autour de chacun, à plat. En « Éventail sync », elles se
    /// rejoignent sur le point puis s'écartent chacune de son côté ; en « Croix sync », leurs
    /// faisceaux se croisent (celle de gauche vise à droite du point).
    #[test]
    fn synced_lyres_share_the_point_in_front_of_the_tv() {
        let r = SyncRef { point: Vec3::new(-10.5, 11.0, 0.5), right: Vec3::Z, front: Vec3::NEG_X, seed: 1234 };
        let still = LyreLight {
            moves: 0.0,
            ..Default::default()
        }
        .to_data();
        for prog in [S_FIXED, S_CIRCLE] {
            for aims in synced_with(prog, r, 180, 30, &still, Some(LOUD)) {
                for a in aims {
                    assert!(a.own == r.point && a.off(r.point) < 0.02, "{prog} : {a:?}");
                }
            }
        }
        for aims in synced(S_FIXED, r, 180, 30) {
            for a in &aims {
                assert!(a.target == a.own && a.off(a.own) < 0.05, "{a:?}");
            }
            assert!(
                aims.iter().any(|a| a.own.distance(aims[0].own) > 0.5),
                "chacune le sien"
            );
        }
        for prog in [S_CIRCLE, S_EIGHT, S_SQUARE, S_LISSAJOUS] {
            let frames = synced(prog, r, 180, 90);
            for aims in &frames {
                let first = aims[0].target - aims[0].own;
                for a in aims {
                    assert!(a.off(a.target) < 0.1, "{prog} : {a:?}");
                    let d = a.target - a.own;
                    assert!(
                        d.distance(first) < 1e-3,
                        "{prog} : la même figure au même instant"
                    );
                    assert!(
                        d.y.abs() < 1e-4
                            && d.dot(r.right).abs() <= SYNC_ACROSS + 0.01
                            && d.dot(r.front).abs() <= SYNC_DEPTH + 0.01,
                        "{prog} : {a:?}"
                    );
                }
            }
            assert!(
                frames[0][0].target.distance(frames[89][0].target) > 1.0,
                "{prog} : la figure avance"
            );
        }
        let music = Sound { bass: 0.5, mid: 0.5, treble: 0.5, beat: 0.0, beats: 3, bpm: 120.0 };
        let (left, right) = (r.point - r.right * 6.0 + Vec3::Y * 8.0, r.point + r.right * 3.0 + Vec3::Y * 8.0);
        assert_eq!(sync_target(S_FAN, &r, 0.0, &music, left), r.point);
        assert_eq!(sync_target(S_FAN, &r, 0.0, &music, right), r.point);
        let open = std::f32::consts::PI;
        assert!(sync_target(S_FAN, &r, open, &music, left).distance(r.point - r.right * 6.0) < 1e-4);
        assert!(sync_target(S_FAN, &r, open, &music, right).distance(r.point + r.right * 3.0) < 1e-4);
        for common in [0.0, 1.0, 2.0, 4.0] {
            assert!((sync_target(S_CROSS, &r, common, &music, left) - r.point).dot(r.right) > 0.0);
            assert!((sync_target(S_CROSS, &r, common, &music, right) - r.point).dot(r.right) < 0.0);
        }
        // Saccades sync : toutes au même endroit du sol, un autre à chaque temps fort.
        let a = sync_target(S_JUMPS, &r, 0.0, &music, left);
        assert_eq!(a, sync_target(S_JUMPS, &r, 2.0, &music, right));
        assert_ne!(a, sync_target(S_JUMPS, &r, 0.0, &Sound { beats: 4, ..music }, left));
    }

    /// (v455) « L'amplitude des mouvements fait que, quand elle augmente, le point de référence
    /// n'est plus un bloc précis mais peut aller jusqu'à 16 blocs à 100 % (à 0 %, 1 bloc) vers la
    /// droite, la gauche et la hauteur ; chaque machine a son point de référence, choisi au hasard
    /// sur la surface possible » (Viendax, 6 décembre, 3 h 24 ; « 16 blocs en tout », 3 h 33) ;
    /// « il change de point de référence au hasard aussi, fais que le hasard dépende de la
    /// musique » (3 h 32). À 0 %, le point commun ; à 100 %, une surface debout face à la télé,
    /// 8 blocs de part et d'autre, du sol à 16 blocs de haut, couverte partout ; à 50 %, la moitié
    /// de l'écart ; un autre point à chaque temps fort. Dans le jeu : sans rien entendre, toutes
    /// sur le point commun ; au temps fort suivant, chacune vise un autre point.
    #[test]
    fn each_synced_lyre_has_its_own_point_as_wide_as_its_moves() {
        let r = SyncRef {
            point: Vec3::new(-10.5, 11.0, 0.5),
            right: Vec3::Z,
            front: Vec3::NEG_X,
            seed: 1234,
        };
        let mut cells = [[0u32; 4]; 4];
        let mut moved = 0;
        for x in -20..20i32 {
            for z in -20..20i32 {
                let (seed, beats) = (seed_of([x, 15, z]), (x * 40 + z + 1000) as u32);
                assert_eq!(sync_own_point(&r, seed, beats, 0.0), r.point);
                let p = sync_own_point(&r, seed, beats, 1.0);
                let (across, up) = ((p - r.point).dot(r.right), p.y - r.point.y);
                assert!(across.abs() <= 8.0 && (0.0..=16.0).contains(&up), "{p}");
                assert!(
                    (p - r.point).dot(r.front).abs() < 1e-4,
                    "face à la télé : {p}"
                );
                let half = sync_own_point(&r, seed, beats, 0.5) - r.point;
                assert!(half.distance((p - r.point) * 0.5) < 1e-4, "{half} {p}");
                cells[((across + 8.0) / 4.0).min(3.0) as usize][(up / 4.0).min(3.0) as usize] += 1;
                if sync_own_point(&r, seed, beats + 1, 1.0).distance(p) > 1.0 {
                    moved += 1;
                }
            }
        }
        // Partout sur la surface : 1 600 tirages, 100 en moyenne par case de 4 × 4 blocs.
        assert!(cells.iter().flatten().all(|n| *n > 50), "{cells:?}");
        // Au temps fort suivant, presque toujours à plus d'un bloc.
        assert!(moved > 1500, "{moved}");
        // Dans le jeu, à 100 % : sans rien entendre, toutes sur le point commun.
        let wide = LyreLight {
            moves: 1.0,
            ..Default::default()
        }
        .to_data();
        for aims in synced_with(S_FIXED, r, 240, 10, &wide, None) {
            for a in aims {
                assert!(
                    a.own.distance(r.point) < 0.05 && a.off(r.point) < 0.05,
                    "au calme : {a:?}"
                );
            }
        }
        // À 50 %, sur une musique forte : chacune vise son point, un autre au temps fort suivant.
        let half = LyreLight {
            moves: 0.5,
            ..Default::default()
        }
        .to_data();
        let at = |beats: u32| synced_with(S_FIXED, r, 180, 1, &half, Some(Sound { beats, ..LOUD }));
        let (a, b) = (at(3), at(4));
        for (x, y) in a[0].iter().zip(&b[0]) {
            assert!(x.off(x.own) < 0.05 && y.off(y.own) < 0.05, "{x:?} {y:?}");
            assert!(
                x.own.distance(y.own) > 0.3,
                "un autre point au temps fort suivant : {x:?} {y:?}"
            );
        }
    }

    /// (v447) Sans télé qui joue (pas de point commun), une lyre « … sync » fait la figure pareille
    /// sans point commun : elle bouge quand même.
    #[test]
    fn a_synced_lyre_without_a_tv_still_moves() {
        let w = world();
        let f = found(MachineKind::Lyre, S_CIRCLE, 0, 0);
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let mut rig = Rig { found: vec![f], ..Default::default() };
        let mut seen = Vec::new();
        // (v453) Sur une musique (ses mouvements suivent le son).
        let music = Sound {
            bass: 0.95,
            mid: 0.9,
            treble: 0.85,
            beat: 0.0,
            beats: 3,
            bpm: 120.0,
        };
        let heard = move |_: &Found| Heard {
            playing: true,
            sound: Some(music),
            ..Default::default()
        };
        for k in 0..240 {
            rig.update(
                &w,
                cam,
                1.0 / 60.0,
                3.0 + k as f64 / 60.0,
                &heard,
                &day,
                true,
            );
            seen.push(rig.heads[&f.pos]);
        }
        let (a, b) = (seen[120], seen[239]);
        assert!((a.0 - b.0).abs() + (a.1 - b.1).abs() > 0.1, "{a:?} {b:?}");
        assert!(rig.common.is_empty());
    }

    /// (v453) « Un curseur en plus pour que les lyres aient un % par défaut à 50, pour que leurs
    /// mouvements de rotation soient plus ou moins grands » (Viendax, 6 décembre, 0 h 31) ;
    /// « Amplitude des mouvements augmente par rapport au volume du son […], le pourcentage
    /// choisi est le maximum » (1 h 02) ; « 75 % au départ » (1 h 05). Le milieu de chaque figure
    /// (`figure_middle`) est bien celui de ses poses. Sur un son fort et tenu : à 50 %, les
    /// mouvements d'avant ; à 100 %, deux fois plus grands ; à 75 % (au départ), une fois et
    /// demie ; à 0 %, la tête ne bouge plus. Sur un son moyen, moins ; calme ou rien, plus de
    /// mouvement ; en test, au tempo tranquille. Un programme « … sync » : sa figure au sol, deux
    /// fois plus grande autour du point commun, ou toutes les lyres sur lui.
    #[test]
    fn the_moves_of_a_lyre_are_as_large_as_its_page_says() {
        // Le milieu des poses de chaque figure : 64 tours de chaque, à 64 instants de la rotation
        // de Rosace ; Saccades et Coins sur 16 384 temps forts.
        let music = Sound {
            bass: 0.5,
            mid: 0.5,
            treble: 0.5,
            beat: 0.0,
            beats: 0,
            bpm: 120.0,
        };
        for prog in 1..FIRST_SYNC {
            let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
            for k in 0..16_384u32 {
                let p = (k % 256) as f32 / 256.0 * TAU;
                let t = Moment {
                    own: p,
                    common: p,
                    along: 0.0,
                    clock: f64::from(k / 256) * 24.0 / 64.0,
                };
                let (pan, tilt, _) = lyre_pose(prog, t, &Sound { beats: k, ..music }, 77);
                (lo, hi) = (
                    (lo.0.min(pan), lo.1.min(tilt)),
                    (hi.0.max(pan), hi.1.max(tilt)),
                );
            }
            let mid = ((lo.0 + hi.0) / 2.0, (lo.1 + hi.1) / 2.0);
            let want = figure_middle(prog);
            assert!(
                (mid.0 - want.0).abs() < 0.03 && (mid.1 - want.1).abs() < 0.03,
                "programme {prog} : milieu {mid:?}, {want:?} attendu"
            );
        }
        assert_eq!((LyreLight::default().moves, MOVES_DEFAULT), (0.75, 0.75));
        assert_eq!(
            (moves_size(0.0), moves_size(0.5), moves_size(1.0)),
            (0.0, 1.0, 2.0)
        );
        // Balayage (de −1,05 à 1,05 rad de pan, à 120 par minute : un aller-retour en 4 s), une
        // lyre au sol.
        let mut w = world();
        let f = found(MachineKind::Lyre, L_SWEEP, 0, 0);
        w.set(
            f.pos[0],
            f.pos[1],
            f.pos[2],
            registry::machine_block(f.machine),
        );
        let cam = Vec3::new(4.5, 12.0, 0.0);
        let day = |_: Vec3| [1.0; 3];
        let loud = Sound {
            bass: 0.95,
            mid: 0.9,
            treble: 0.85,
            beat: 0.0,
            beats: 3,
            bpm: 120.0,
        };
        let middle = Sound {
            bass: 0.4,
            mid: 0.4,
            treble: 0.4,
            ..loud
        };
        let calm = Sound {
            bass: 0.05,
            mid: 0.05,
            treble: 0.02,
            ..loud
        };
        // (v455) Les pans de sa tête, comptés depuis le centre de sa figure (`center_shift`, qui
        // s'écarte avec le son), et son tilt, qui ne bouge que de cet écart.
        let pans = |w: &World, h: Heard| {
            let heard = move |_: &Found| h;
            let mut rig = Rig {
                found: vec![f],
                ..Default::default()
            };
            let moves = LyreLight::from_data(w.machine_data(f.pos).unwrap_or_default())
                .map_or(MOVES_DEFAULT, |l| l.moves);
            let (mut lo, mut hi) = (f32::MAX, f32::MIN);
            for k in 0..900 {
                let clock = 3.0 + k as f64 / 60.0;
                rig.update(w, cam, 1.0 / 60.0, clock, &heard, &day, true);
                if k >= 300 {
                    let (pan, tilt) = rig.heads[&f.pos];
                    let beats = h.sound.unwrap_or_else(|| Sound::idle(clock)).beats;
                    let (shift_pan, shift_tilt) = center_shift(seed_of(f.pos), beats, moves);
                    let swing = rig.lyre_open[&f.pos].swing;
                    if h.sound.is_some() {
                        assert!((tilt - 0.9 - shift_tilt * swing).abs() < 1e-3, "{tilt}");
                    }
                    let pan = pan - shift_pan * swing;
                    (lo, hi) = (lo.min(pan), hi.max(pan));
                }
            }
            (lo, hi)
        };
        let sound = |s: Sound| Heard {
            playing: true,
            sound: Some(s),
            ..Default::default()
        };
        let near =
            |(lo, hi): (f32, f32), half: f32| (hi - half).abs() < 0.02 && (lo + half).abs() < 0.02;
        let set = |w: &mut World, moves: f32| {
            w.set_machine_data(
                f.pos,
                &LyreLight {
                    moves,
                    ..Default::default()
                }
                .to_data(),
            )
        };
        let r = pans(&w, sound(loud));
        assert!(near(r, 1.575), "75 % (au départ), fort : {r:?}");
        set(&mut w, 0.5);
        let r = pans(&w, sound(loud));
        assert!(near(r, 1.05), "50 %, fort : {r:?}");
        set(&mut w, 1.0);
        let r = pans(&w, sound(loud));
        assert!(near(r, 2.1), "100 %, fort : {r:?}");
        set(&mut w, 0.25);
        let r = pans(&w, sound(loud));
        assert!(near(r, 0.525), "25 %, fort : {r:?}");
        set(&mut w, 0.0);
        let r = pans(&w, sound(loud));
        assert!(near(r, 0.0), "0 %, fort : {r:?}");
        // Le son plus faible : moins de mouvement ; calme ou rien : plus de mouvement ; en test
        // (et devant un écran qui n'a jamais rien fait entendre), au tempo tranquille (et son
        // centre ailleurs à chaque temps : la tête y court, d'où des bornes plus larges).
        set(&mut w, 1.0);
        let (lo, hi) = pans(&w, sound(middle));
        assert!(
            hi > 0.5 && hi < 1.3 && lo < -0.5 && lo > -1.3,
            "100 %, moyen : de {lo} à {hi}"
        );
        let r = pans(&w, sound(calm));
        assert!(near(r, 0.0), "100 %, calme : {r:?}");
        let r = pans(
            &w,
            Heard {
                playing: true,
                ..Default::default()
            },
        );
        assert!(near(r, 0.0), "100 %, rien : {r:?}");
        for h in [
            Heard {
                playing: true,
                test: true,
                ..Default::default()
            },
            Heard {
                playing: true,
                deaf: true,
                ..Default::default()
            },
        ] {
            let (lo, hi) = pans(&w, h);
            let most = 2.1 + 2.0 * CENTER_SPREAD;
            assert!(
                hi > 0.5 && lo < -0.5 && hi < most && lo > -most,
                "100 %, au tempo : de {lo} à {hi}"
            );
        }
        // (v455) Son centre : un autre à chaque temps fort, au plus à `CENTER_SPREAD` × l'amplitude ;
        // à 100 %, sur un son fort, le balayage est bien centré là.
        let seed = seed_of(f.pos);
        let mut moved = 0;
        for beats in 0..1000 {
            assert_eq!(center_shift(seed, beats, 0.0), (0.0, 0.0));
            let (p, t) = center_shift(seed, beats, 1.0);
            assert!(
                p.abs() <= CENTER_SPREAD && t.abs() <= CENTER_SPREAD,
                "{p} {t}"
            );
            let (half_p, half_t) = center_shift(seed, beats, 0.5);
            assert!((half_p - p / 2.0).abs() < 1e-6 && (half_t - t / 2.0).abs() < 1e-6);
            let (q, u) = center_shift(seed, beats + 1, 1.0);
            if (q - p).hypot(u - t) > 0.05 {
                moved += 1;
            }
        }
        assert!(moved > 950, "{moved}");
        let (lo_p, hi_p, lo_t, hi_t) = (0..1000).map(|b| center_shift(seed, b, 1.0)).fold(
            (f32::MAX, f32::MIN, f32::MAX, f32::MIN),
            |(a, b, c, d), (p, t)| (a.min(p), b.max(p), c.min(t), d.max(t)),
        );
        assert!(
            lo_p < -0.45 && hi_p > 0.45 && lo_t < -0.45 && hi_t > 0.45,
            "toute l'étendue"
        );
        let heard = move |_: &Found| sound(loud);
        let mut rig = Rig {
            found: vec![f],
            ..Default::default()
        };
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for k in 0..900 {
            rig.update(
                &w,
                cam,
                1.0 / 60.0,
                3.0 + k as f64 / 60.0,
                &heard,
                &day,
                true,
            );
            if k >= 300 {
                let pan = rig.heads[&f.pos].0;
                (lo, hi) = (lo.min(pan), hi.max(pan));
            }
        }
        let (shift_pan, _) = center_shift(seed, loud.beats, 1.0);
        let swing = rig.lyre_open[&f.pos].swing;
        assert!(swing > 0.95, "{swing}");
        assert!(
            ((lo + hi) / 2.0 - shift_pan * swing).abs() < 0.03,
            "centre {} pour {}",
            (lo + hi) / 2.0,
            shift_pan * swing
        );
        // La part des mouvements : le son fort l'ouvre en 0,1 s, le silence la referme en
        // 0,5 s (pas d'un coup).
        let mut o = Opening::default();
        let dt = 1.0 / 60.0;
        for _ in 0..12 {
            o.follow(Some(loudness(&loud)), dt);
            o.swing(dt);
        }
        assert!(o.swing > 0.8, "{}", o.swing);
        let mut steps = 0;
        while o.swing > 0.1 {
            o.follow(None, dt);
            o.swing(dt);
            steps += 1;
        }
        assert!((40..=120).contains(&steps), "refermée en {steps} images");
        // Dans les butées de la tête : Saccades à 100 % (±5,2 rad demandés) reste à ±270°.
        for k in 0..400 {
            let t = Moment {
                own: 0.0,
                common: 0.0,
                along: 0.0,
                clock: 0.0,
            };
            let (pan, tilt, _) = lyre_pose(L_JUMPS, t, &Sound { beats: k, ..music }, 3);
            let (pan, tilt) = sized_pose(L_JUMPS, (pan, tilt), 2.0);
            assert!(
                pan.abs() <= PAN_LIMIT && tilt.abs() <= TILT_LIMIT,
                "{pan} {tilt}"
            );
        }
        // Cercle sync, sur une musique forte : sa figure, à plat autour du point de chaque lyre
        // (v455), de 4 blocs de part et d'autre (en travers de la télé) à 50 % ; à 100 %, 8 ; à 0 %,
        // toutes les lyres sur le point commun.
        let r = SyncRef {
            point: Vec3::new(-10.5, 11.0, 0.5),
            right: Vec3::Z,
            front: Vec3::NEG_X,
            seed: 1234,
        };
        let across = |frames: &[Vec<Aim>]| {
            frames
                .iter()
                .flatten()
                .map(|a| (a.target - a.own).dot(r.right).abs())
                .fold(0.0f32, f32::max)
        };
        let normal = synced(S_CIRCLE, r, 180, 300);
        assert!(
            normal.iter().flatten().all(|a| a.off(a.target) < 0.1),
            "elles visent leur figure"
        );
        let normal = across(&normal);
        assert!(
            normal > SYNC_ACROSS - 0.1 && normal < SYNC_ACROSS + 0.05,
            "50 % : {normal}"
        );
        let data = LyreLight {
            moves: 1.0,
            ..Default::default()
        }
        .to_data();
        let big = across(&synced_with(S_CIRCLE, r, 180, 300, &data, Some(LOUD)));
        assert!(
            big > 2.0 * SYNC_ACROSS - 0.2 && big < 2.0 * SYNC_ACROSS + 0.1,
            "100 % : {big}"
        );
        let data = LyreLight {
            moves: 0.0,
            ..Default::default()
        }
        .to_data();
        for aims in synced_with(S_CIRCLE, r, 180, 60, &data, Some(LOUD)) {
            for a in aims {
                assert!(a.off(r.point) < 0.02, "0 % : {a:?}");
            }
        }
    }
}
