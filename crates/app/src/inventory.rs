//! Inventaire : barre de 10 emplacements utilisable (touches 1 à 0, molette)
//! + inventaire de 10 × 3 ouvert avec E. Info-bulles au survol.
//!
//! En créatif, E ouvre le catalogue : tous les blocs et toutes les torches (une entrée par
//! famille : un escalier, une dalle… par matériau), recherche au clavier, molette pour
//! défiler, et une poubelle à côté de la barre.

use minelib_render::Ui;
use minelib_world::flame::{format_duration, CHARGE_G, CHEMICALS, WOOD_FLAME};
use minelib_world::registry::Fluid;
use minelib_world::BlockId;

pub const HOTBAR: usize = 10;
pub const COLS: usize = 10;
pub const ROWS: usize = 3;
pub const SLOTS: usize = HOTBAR + COLS * ROWS;
pub const MAX_STACK: u32 = 64;

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Item {
    Block(BlockId),
    /// Torche, éventuellement chargée de 5 g d'un sel (index dans `CHEMICALS`).
    Torch(Option<usize>),
    /// Baguette de sélection (WorldEdit) : clic gauche coin 1, clic droit coin 2, clic molette
    /// efface la sélection.
    Wand,
    /// Écran vidéo de taille `n` (indice dans `crate::screen::SIZES` : petit, normal,
    /// grand, géant) : « utiliser » le pose ; posé, « utiliser » le touche (tactile) et
    /// « casser » le casse.
    Screen(u8),
    /// Tête avec un skin (`heads::skin_of`) : texture d'une tête de Minecraft, ou skin d'un
    /// joueur du jeu ; posée, elle le garde.
    Head(u32),
    /// (v201) Lampe torche : éclaire comme un projecteur, là où l'on regarde (clic molette
    /// depuis la v215 : l'allumer ou l'éteindre).
    Flashlight,
    /// (v216) Foudre de Zeus : un éclair tenu en main (clic gauche : la foudre tombe là où
    /// l'on vise).
    Zeus,
    /// (v269) Œuf d'apparition de L'Évidé : clic droit, il sort là où l'on vise.
    Egg,
    /// (v281) Seau : vide (`None`), d'eau ou de lave. Clic droit : le vide prend la source
    /// visée, le plein la repose (voir `bucket`).
    Bucket(Option<Fluid>),
    /// (v388) Micro : clic molette l'allume ou l'éteint (son voyant passe du rouge au vert) ;
    /// allumé, les haut-parleurs à portée (`pa::SPEAKER_REACH`) diffusent la voix (voir `mic`, `pa`).
    Mic,
    /// (v498) Scie : la touche Casser taille le bloc visé en la forme qu'elle garde (son rang
    /// dans `saw::CUTS` : escalier, dalle…) ; la touche Poser ouvre la fenêtre où la choisir.
    /// Chaque scie a la sienne (une scie ne s'empile pas).
    Saw(u8),
    /// (v498) Débris d'un bloc (son bloc plein), laissés par la scie : neuf font un bloc, au
    /// recycleur.
    Debris(BlockId),
}

impl Item {
    /// (v416) L'objet a-t-il sa propre action au clic molette (touche « Copier le bloc ») ?
    /// Lampe torche et micro : les allumer ou les éteindre ; baguette : effacer la sélection.
    /// Ils la gardent quoi qu'on vise (`Session::held_pick_action`). Avec tout autre objet en
    /// main, le clic molette copie ce qu'on vise (bloc, écran, tête, cadre) : en créatif, il
    /// vient en main. Un objet ajouté doit être rangé ici d'un côté ou de l'autre.
    pub fn has_pick_action(self) -> bool {
        match self {
            Item::Flashlight | Item::Mic | Item::Wand => true,
            Item::Block(_)
            | Item::Torch(_)
            | Item::Screen(_)
            | Item::Head(_)
            | Item::Zeus
            | Item::Egg
            | Item::Bucket(_)
            | Item::Saw(_)
            | Item::Debris(_) => false,
        }
    }

    /// (v445) Objet réservé aux OP : ceux de l'onglet « Opér. » du catalogue (barrière,
    /// barrière à fluides, bloc de commande, et la baguette de sélection). « Le wand devrait
    /// être dans opérateur en créatif et pas utilisable ni récupérable pour un non-OP ; les
    /// items OP doivent être supprimés de l'inventaire si on est déop, quoi qu'il arrive »
    /// (Viendax, 5 décembre) : voir `Inventory::op_allowed` et `purge_op_items`.
    pub fn op_only(self) -> bool {
        match self {
            Item::Wand => true,
            Item::Block(b) => {
                let key = &b.def().key;
                matches!(
                    key.split(':').next().unwrap_or(key),
                    "barrier" | "fluid_barrier" | "command_block"
                )
            }
            Item::Torch(_)
            | Item::Screen(_)
            | Item::Head(_)
            | Item::Flashlight
            | Item::Zeus
            | Item::Egg
            | Item::Bucket(_)
            | Item::Mic
            | Item::Saw(_)
            | Item::Debris(_) => false,
        }
    }

    /// (v498) Objets d'une pile, au plus : une seule scie par case (chacune garde sa forme :
    /// « si on a plusieurs scies, on peut avoir une forme sélectionnée par scie », Viendax),
    /// `MAX_STACK` pour le reste.
    pub fn max_stack(self) -> u32 {
        match self {
            Item::Saw(_) => 1,
            _ => MAX_STACK,
        }
    }

    /// Code de l'objet sur le réseau et dans les sauvegardes (objets au sol, coffres). Une
    /// tête à skin y devient une tête simple (le skin ne voyage pas).
    pub fn code(self) -> u32 {
        match self {
            Item::Block(b) => b.0 as u32,
            Item::Torch(None) => 0x1_0000,
            Item::Torch(Some(i)) => 0x1_0001 + i as u32,
            Item::Wand => 0x2_0000,
            // (Normal : le code d'avant les tailles ; les autres à la suite.)
            Item::Screen(1) => 0x3_0000,
            Item::Screen(0) => 0x3_0001,
            Item::Screen(n) => 0x3_0000 + u32::from(n.min(3)),
            Item::Head(_) => minelib_world::registry::skull_block(false, 0).0 as u32,
            Item::Flashlight => 0x4_0000,
            Item::Zeus => 0x5_0000,
            Item::Egg => 0x6_0000,
            Item::Bucket(None) => 0x7_0000,
            Item::Bucket(Some(Fluid::Water)) => 0x7_0001,
            Item::Bucket(Some(Fluid::Lava)) => 0x7_0002,
            Item::Mic => 0x8_0000,
            // (v498) La scie et sa forme ; les débris et leur bloc.
            Item::Saw(cut) => 0x9_0000 + u32::from(cut),
            Item::Debris(b) => 0xA_0000 + u32::from(b.0),
        }
    }

    /// (v165) Identifiant montré en gris à droite du nom : celui que prend `/give` (clé du
    /// bloc et son numéro).
    pub fn id_text(self) -> String {
        match self {
            Item::Block(b) => format!("{} #{}", b.def().key, b.0),
            Item::Torch(None) => "torch".into(),
            Item::Torch(Some(i)) => format!("torch #{i}"),
            Item::Wand => "wand".into(),
            Item::Screen(n) => ["petit_ecran", "ecran", "grand_ecran", "ecran_geant"]
                .get(n as usize)
                .unwrap_or(&"ecran")
                .to_string(),
            Item::Head(n) => match crate::heads::skin_of(n) {
                crate::heads::HeadSkin::Player(p) => format!("skull {p}"),
                _ => "skull".into(),
            },
            Item::Flashlight => "lampe_torche".into(),
            Item::Zeus => "foudre_de_zeus".into(),
            Item::Egg => "oeuf_evide".into(),
            Item::Bucket(None) => "seau".into(),
            Item::Bucket(Some(Fluid::Water)) => "seau_eau".into(),
            Item::Bucket(Some(Fluid::Lava)) => "seau_lave".into(),
            Item::Mic => "micro".into(),
            Item::Saw(_) => "scie".into(),
            Item::Debris(b) => format!("debris {}", b.def().key),
        }
    }

    /// Tête (simple ou à skin) : son skin.
    pub fn head_skin(self) -> Option<crate::heads::HeadSkin> {
        match self {
            Item::Head(n) => Some(crate::heads::skin_of(n)),
            Item::Block(b) if minelib_world::registry::skull_pose(b).is_some() => {
                Some(crate::heads::HeadSkin::Default)
            }
            _ => None,
        }
    }

    /// Objet d'un code reçu (`None` : code inconnu de cette version du jeu).
    pub fn from_code(code: u32) -> Option<Self> {
        match code {
            0x2_0000 => Some(Item::Wand),
            0x4_0000 => Some(Item::Flashlight),
            0x5_0000 => Some(Item::Zeus),
            0x6_0000 => Some(Item::Egg),
            0x7_0000 => Some(Item::Bucket(None)),
            0x7_0001 => Some(Item::Bucket(Some(Fluid::Water))),
            0x7_0002 => Some(Item::Bucket(Some(Fluid::Lava))),
            0x8_0000 => Some(Item::Mic),
            c @ 0x9_0000..=0x9_00FF => {
                crate::saw::Cut::from_index((c - 0x9_0000) as u8).map(|cut| Item::Saw(cut.index()))
            }
            c @ 0xA_0000..=0xA_FFFF => {
                let b = BlockId((c - 0xA_0000) as u16);
                (crate::saw::material(b) == Some(b)).then_some(Item::Debris(b))
            }
            0x3_0000 => Some(Item::Screen(crate::screen::NORMAL)),
            0x3_0001 => Some(Item::Screen(0)),
            0x3_0002 => Some(Item::Screen(2)),
            0x3_0003 => Some(Item::Screen(3)),
            0x1_0000 => Some(Item::Torch(None)),
            c if c > 0x1_0000 && c < 0x2_0000 => {
                let i = (c - 0x1_0001) as usize;
                (i < minelib_world::flame::CHEMICALS.len()).then_some(Item::Torch(Some(i)))
            }
            c => (c != 0 && (c as usize) < minelib_world::registry::registry().len())
                .then_some(Item::Block(BlockId(c as u16))),
        }
    }

    pub fn name(self) -> String {
        match self {
            Item::Block(b) => capitalize(b.name()),
            Item::Wand => "Baguette de sélection".into(),
            Item::Flashlight => "Lampe torche".into(),
            Item::Zeus => "Foudre de Zeus".into(),
            Item::Egg => "Œuf de L'Évidé".into(),
            Item::Bucket(None) => "Seau".into(),
            Item::Bucket(Some(Fluid::Water)) => "Seau d'eau".into(),
            Item::Bucket(Some(Fluid::Lava)) => "Seau de lave".into(),
            Item::Mic => "Micro".into(),
            // (v498) « Dans le nom affiché de l'objet, mets entre parenthèses la forme
            // sélectionnée » (Viendax).
            Item::Saw(cut) => format!(
                "Scie ({})",
                crate::saw::Cut::from_index(cut).map_or("escalier", crate::saw::Cut::label)
            ),
            Item::Debris(b) => format!("Débris de {}", b.name()),
            Item::Screen(n) => crate::screen::size_name(n).into(),
            Item::Head(n) => crate::heads::skin_of(n).item_name(),
            Item::Torch(None) => "Torche".into(),
            Item::Torch(Some(i)) => {
                let c = &CHEMICALS[i];
                let el = c.element.to_lowercase();
                let art = if el.starts_with(['a', 'e', 'é', 'i', 'o', 'u']) {
                    "à l'"
                } else {
                    "au "
                };
                format!("Torche {art}{el} ({})", c.formula)
            }
        }
    }

    /// Couleur de flamme (sRGB) pour les torches.
    pub fn flame(self) -> Option<[u8; 3]> {
        match self {
            Item::Torch(None) => Some(WOOD_FLAME),
            Item::Torch(Some(i)) => Some(CHEMICALS[i].rgb),
            Item::Block(_)
            | Item::Wand
            | Item::Screen(_)
            | Item::Head(_)
            | Item::Flashlight
            | Item::Zeus
            | Item::Egg
            | Item::Bucket(_)
            | Item::Mic
            | Item::Saw(_)
            | Item::Debris(_) => None,
        }
    }

    /// (v247) Couleur du nom de l'objet (sRGB), la même partout où il est écrit : dans son
    /// info-bulle et au-dessus de la barre quand on le choisit (« tout nom d'objet coloré doit
    /// l'être à cet endroit aussi, de la même couleur ; fais en sorte que ce soit lié dans le
    /// code »). L'info-bulle (`tooltip`) et la barre (`draw`) la prennent ici : un nom ne peut
    /// pas avoir une couleur à un endroit et une autre ailleurs.
    pub fn name_color(self) -> [u8; 3] {
        match self {
            Item::Zeus => [170, 205, 255],
            _ => self.flame().map_or([240, 240, 240], brighten),
        }
    }

    /// Lignes de l'info-bulle : (texte, couleur sRGB).
    pub fn tooltip(self) -> Vec<(String, [u8; 3])> {
        const WHITE: [u8; 3] = [240, 240, 240];
        const GREY: [u8; 3] = [170, 175, 185];
        let mut lines = vec![(self.name(), self.name_color())];
        match self {
            Item::Block(_) => lines.push(("Bloc de construction".into(), GREY)),
            Item::Wand => {
                lines.push(("Clic gauche : coin 1, clic droit : coin 2".into(), WHITE));
                lines.push(("Clic molette : effacer la sélection".into(), WHITE));
                lines.push(("Commandes //set, //copy, //paste… (//help)".into(), GREY));
            }
            Item::Screen(n) => {
                let (w, h) = crate::screen::dims(n);
                // (« 2,25 », pas « 2,250 ».)
                let num = |v: f32| {
                    let t = format!("{v:.3}");
                    t.trim_end_matches('0').trim_end_matches('.').replace('.', ",")
                };
                lines.push((format!("{} × {} blocs", num(w), num(h)), GREY));
                lines.push(("Clic droit : le poser sur un mur ou un sol".into(), WHITE));
                lines.push(("Clic droit dessus : le toucher (tactile)".into(), WHITE));
                lines.push(("Clic gauche dessus : le casser".into(), WHITE));
                // (v445) Plus de « Accroupi + clic droit : poser un bloc devant » : depuis la
                // v441, aucun bloc ne se pose à travers un écran, ni dans sa place.
            }
            Item::Head(n) => {
                let skin = match crate::heads::skin_of(n) {
                    crate::heads::HeadSkin::Player(p) => format!("Skin de {p}, tenu à jour"),
                    crate::heads::HeadSkin::Mc(_) => "Skin d'une tête de Minecraft".into(),
                    crate::heads::HeadSkin::Default => "Skin par défaut".into(),
                };
                lines.push((skin, WHITE));
                lines.push((
                    "Clic droit : la poser au sol (tournée vers soi) ou contre un mur".into(),
                    GREY,
                ));
            }
            Item::Zeus => {
                lines.push(("Un éclair tenu en main".into(), WHITE));
                match crate::zeus::shown() {
                    // (v241) Objet légendaire : ses charges et ce que fait un coup.
                    Some(n) => {
                        lines.push((
                            format!("Légendaire : un seul par carte. Charges : {n} / {}", crate::zeus::MAX_CHARGES),
                            [255, 220, 120],
                        ));
                        lines.push((
                            "Chargé : la foudre tombe du ciel où tu vises".into(),
                            WHITE,
                        ));
                        lines.push((
                            format!(
                                "Sans charge : un arc de sa pointe, jusqu'à 8 blocs ({} points de vie, la foudre : {})",
                                crate::zeus::ARC_DAMAGE,
                                crate::lightning::DAMAGE
                            ),
                            WHITE,
                        ));
                        // (v247) « N'écris pas que les éclairs chargent notre foudre, indique-le
                        // sur l'objet : en tapant le ciel et quand la foudre vient. » (v282) Pendant
                        // l'orage, une charge toutes les 10 secondes.
                        lines.push((
                            "Se charge en tapant le ciel, et toutes les 10 s pendant l'orage".into(),
                            GREY,
                        ));
                    }
                    None => {
                        lines.push(("Clic gauche : la foudre tombe là où tu vises".into(), WHITE));
                        lines.push(("Elle blesse comme la foudre du ciel".into(), GREY));
                    }
                }
            }
            Item::Saw(_) => {
                lines.push(("Casser : taille le bloc visé en cette forme".into(), WHITE));
                lines.push(("Poser : choisir la forme de cette scie".into(), WHITE));
                lines.push((
                    "Ce qu'elle enlève revient en débris (9 font un bloc)".into(),
                    GREY,
                ));
            }
            Item::Debris(_) => {
                lines.push((
                    "9 débris font un bloc : au recycleur (clic droit dessus)".into(),
                    WHITE,
                ));
            }
            Item::Egg => {
                lines.push(("Clic droit : un Évidé sort là où tu vises".into(), WHITE));
                lines.push(("3,5 blocs de gelée blanche, qui te cherche".into(), GREY));
                lines.push(("Les épées ne lui font rien : mange-le (clic gauche, de près)".into(), GREY));
                lines.push(("En ligne : toi seul le vois, pour l'instant".into(), GREY));
            }
            Item::Bucket(None) => {
                lines.push(("Clic droit sur une source d'eau ou de lave : la prendre".into(), WHITE));
                lines.push(("En créatif, il l'enlève et reste vide".into(), GREY));
            }
            Item::Bucket(Some(_)) => {
                lines.push(("Clic droit : poser la source là où tu vises".into(), WHITE));
                lines.push(("En créatif, il ne se vide jamais".into(), GREY));
            }
            Item::Flashlight => {
                lines.push(("Éclaire comme un projecteur, où tu regardes".into(), WHITE));
                lines.push(("Clic droit : l'allumer ou l'éteindre".into(), WHITE));
                lines.push(("Ses rayons : réglages des lumières (touche L)".into(), GREY));
            }
            Item::Mic => {
                lines.push(("Clic molette : l'allumer ou l'éteindre (voyant vert ou rouge)".into(), WHITE));
                // (v493) La distance des machines de la télé (`machines::HEAR`), dite telle
                // qu'elle est.
                lines.push((
                    format!(
                        "Allumé : les haut-parleurs à {:.0} blocs diffusent ta voix",
                        crate::pa::SPEAKER_REACH
                    ),
                    WHITE,
                ));
                lines.push(("Allumé, la molette règle son volume (50 % au départ)".into(), GREY));
            }
            Item::Torch(None) => {
                lines.push(("Flamme orange (bois)".into(), WHITE));
                lines.push(("Lumière permanente".into(), GREY));
            }
            Item::Torch(Some(i)) => {
                let c = &CHEMICALS[i];
                lines.push((
                    format!("{} g de {} ({})", fr(CHARGE_G, 0), c.salt, c.formula),
                    WHITE,
                ));
                lines.push((format!("Flamme {} - {}", c.color_name, c.emission), WHITE));
                lines.push((
                    format!(
                        "Couleur pendant {} ({} g/min)",
                        format_duration(c.burn_time_s()),
                        fr(c.burn_rate_g_per_min(), 2)
                    ),
                    [255, 220, 120],
                ));
                lines.push(("puis flamme normale (bois)".into(), GREY));
            }
        }
        lines
    }
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// Nombre à la française (virgule décimale).
fn fr(v: f32, decimals: usize) -> String {
    format!("{v:.decimals$}").replace('.', ",")
}

fn brighten(c: [u8; 3]) -> [u8; 3] {
    c.map(|v| (v as u16 + (255 - v as u16) / 3) as u8)
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Stack {
    pub item: Item,
    pub count: u32,
}

pub struct Inventory {
    pub slots: [Option<Stack>; SLOTS],
    pub selected: usize,
    pub open: bool,
    held: Option<Stack>,
    /// Durée d'affichage restante du nom de l'objet choisi (s).
    name_timer: f32,
    /// Mode créatif (catalogue à la place de l'inventaire), mis à jour par la partie.
    pub creative: bool,
    /// Recherche dans le catalogue créatif.
    pub search: String,
    /// Première ligne affichée du catalogue.
    scroll_row: usize,
    /// Onglet du catalogue créatif (`TABS`).
    pub tab: usize,
    /// Barre de défilement du catalogue tenue à la souris.
    dragging: bool,
    /// (v247) Pile tenue promenée sur plusieurs cases, bouton tenu : à répartir au relâcher.
    spread: Option<Spread>,
    /// (v247) Horloge (s), et la dernière pile prise d'une case par un clic (case, moment) :
    /// un second clic dessus juste après est un double-clic.
    clock: f32,
    last_pick: Option<(usize, f32)>,
    /// Coffre ouvert (sa case) : l'écran montre ses 3 lignes de 10 au-dessus de
    /// l'inventaire. Son contenu (`chest_slots`) est recopié du monde à chaque image.
    pub chest: Option<[i32; 3]>,
    pub chest_slots: [Option<Stack>; CHEST_SLOTS],
    /// Dernier clic dans l'écran du coffre, à traiter par la partie.
    pub chest_action: Option<ChestAction>,
    /// (v241) La Foudre de Zeus est ici un objet légendaire (un seul par carte, que rien ne
    /// supprime) : tenu à jour par la partie. Faux sur un serveur de construction, où le
    /// relais ne tient pas encore ces règles : elle s'y prend comme avant.
    pub legend: bool,
    /// (v241) L'éclair de la carte peut encore être pris dans le catalogue (personne ne l'a).
    pub legend_free: bool,
    /// (v241) Il vient d'être pris dans le catalogue : la partie le note avec la carte.
    pub legend_took: bool,
    /// (v244) Sur un serveur de construction : le catalogue ne le donne pas lui-même, c'est
    /// le relais du monde qui le donne (`legend_wanted` : la partie le lui demande).
    pub legend_ask: bool,
    pub legend_wanted: bool,
    /// (v247) Il vient d'être supprimé dans le menu créatif : il y retourne (la partie le note
    /// avec la carte : personne ne l'a plus).
    pub legend_returned: bool,
    /// (v241) Message à dire dans le tchat (un refus), que la partie reprend.
    pub notice: Option<&'static str>,
    /// (v445) Les objets réservés aux OP (`Item::op_only`) sont-ils permis ici ? Tenu à jour
    /// par la partie à chaque image : vrai en solo et pour un OP du serveur. Sinon le
    /// catalogue ne les montre pas et le clic molette ne les copie pas.
    pub op_allowed: bool,
}

/// (v445) Ce que dit l'onglet « Opér. » du catalogue à qui n'est pas OP.
pub const OP_ONLY_TAB: &str = "Réservé aux OP de ce serveur";
/// (v445) Onglet des objets réservés aux OP (`TABS`).
pub const OP_TAB: usize = 7;

/// (v241) Refus du catalogue : l'éclair de la carte a déjà été pris.
pub const LEGEND_GONE: &str =
    "La Foudre de Zeus de cette carte a déjà été prise : il n'y en a qu'une.";
/// (v244) Sur un serveur : déjà prise ; et elle y reste avec celui qui l'a prise.
pub const LEGEND_GONE_ONLINE: &str =
    "La Foudre de Zeus de ce serveur a déjà été prise : il n'y en a qu'une.";
pub const LEGEND_BOUND: &str =
    "Sur un serveur, la Foudre de Zeus reste avec celui qui l'a prise.";

/// Emplacements d'un coffre (3 lignes de 10).
pub const CHEST_SLOTS: usize = minelib_net::items::CHEST_SLOTS;

/// Clic dans l'écran d'un coffre. `all` : toute la pile (clic gauche), sinon un seul objet
/// (clic droit).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChestAction {
    /// Prendre dans l'emplacement `slot` du coffre.
    Take { slot: usize, all: bool },
    /// Poser depuis l'emplacement `slot` de l'inventaire.
    Put { slot: usize, all: bool },
}

/// Géométrie de l'écran d'un coffre : sa grille, puis l'inventaire et la barre.
struct ChestLayout {
    l: Layout,
    panel: (f32, f32, f32, f32),
    chest: (f32, f32),
    grid: (f32, f32),
    hotbar: (f32, f32),
}

impl ChestLayout {
    fn new(w: f32, h: f32) -> Self {
        let l = Layout::new(w, h);
        let (s, slot) = (l.s, l.slot);
        let pad = 6.0 * s;
        let title = 12.0 * s;
        let gap = 6.0 * s;
        let pw = slot * COLS as f32 + 2.0 * pad;
        let ph = pad + title + slot * 3.0 + title + slot * ROWS as f32 + gap + slot + pad;
        let (px, py) = ((w - pw) / 2.0, (h - ph) / 2.0);
        let chest = (px + pad, py + pad + title);
        let grid = (chest.0, chest.1 + slot * 3.0 + title);
        let hotbar = (chest.0, grid.1 + slot * ROWS as f32 + gap);
        Self {
            l,
            panel: (px, py, pw, ph),
            chest,
            grid,
            hotbar,
        }
    }

    fn chest_pos(&self, i: usize) -> (f32, f32) {
        (
            self.chest.0 + (i % COLS) as f32 * self.l.slot,
            self.chest.1 + (i / COLS) as f32 * self.l.slot,
        )
    }

    /// Emplacement `i` de l'inventaire (barre : 0..HOTBAR).
    fn inv_pos(&self, i: usize) -> (f32, f32) {
        if i < HOTBAR {
            (self.hotbar.0 + i as f32 * self.l.slot, self.hotbar.1)
        } else {
            let k = i - HOTBAR;
            (
                self.grid.0 + (k % COLS) as f32 * self.l.slot,
                self.grid.1 + (k / COLS) as f32 * self.l.slot,
            )
        }
    }

    fn hit(&self, pos: (f32, f32), x: f32, y: f32) -> bool {
        x >= pos.0 && x < pos.0 + self.l.slot && y >= pos.1 && y < pos.1 + self.l.slot
    }

    fn chest_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..CHEST_SLOTS).find(|&i| self.hit(self.chest_pos(i), x, y))
    }

    fn inv_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..SLOTS).find(|&i| self.hit(self.inv_pos(i), x, y))
    }
}

/// Onglets du catalogue créatif (le premier montre tout).
pub const TABS: [&str; 8] = [
    "Tout", "Constr.", "Couleurs", "Nature", "Utiles", "Redstone", "Outils", "Opér.",
];

/// Ordre des couleurs souhaité par la communauté (dégradé : neutres, puis l'arc-en-ciel).
const COLOR_ORDER: [&str; 16] = [
    "white",
    "silver",
    "gray",
    "black",
    "brown",
    "red",
    "orange",
    "yellow",
    "lime",
    "green",
    "cyan",
    "light_blue",
    "blue",
    "purple",
    "magenta",
    "pink",
];

/// Familles colorées, dans l'ordre (chacune : neutre d'abord, puis les 16 teintes).
const COLOR_FAMILIES: [&str; 10] = [
    "wool",
    "carpet",
    "clay",
    "concrete",
    "concrete_powder",
    "glazed",
    "glass",
    "pane",
    "shulker",
    "banner",
];

/// Onglet (1..) et clé de tri d'un bloc du catalogue : rangé comme la communauté aurait
/// voulu Minecraft (chaque matériau avec ses escaliers, dalles et murets ; les blocs de
/// couleur par sorte puis par teinte).
type SortKey = (usize, usize, usize, usize);

fn place_of(key: &str, index: usize) -> (usize, SortKey) {
    let reg = minelib_world::registry::registry();
    let first = key.split(':').next().unwrap_or(key);
    // Couleurs.
    for (f, fam) in COLOR_FAMILIES.iter().enumerate() {
        let neutral = matches!(
            (*fam, first),
            ("clay", "hardened_clay") | ("glass", "glass") | ("pane", "pane")
        );
        let dye = first
            .strip_prefix(fam)
            .and_then(|r| r.strip_prefix('_'))
            .and_then(|d| COLOR_ORDER.iter().position(|c| *c == d));
        if neutral || dye.is_some() {
            // « concrete_powder_x » commence aussi par « concrete_ » : la famille la plus longue.
            if *fam == "concrete" && first.starts_with("concrete_powder") {
                continue;
            }
            return (2, (f, dye.map_or(0, |d| d + 1), 0, index));
        }
    }
    let base = |k: &str| reg.by_key(k).map_or(index, |b| b.0 as usize);
    let tab = match first {
        "barrier" | "fluid_barrier" | "command_block" => 7,
        "redstone_block"
        | "piston"
        | "observer"
        | "dispenser"
        | "noteblock"
        | "tnt"
        | "lever"
        | "button_stone"
        | "button_wood"
        | "pressure_plate_stone"
        | "pressure_plate_wood"
        | "tripwire_hook"
        | "repeater"
        | "comparator"
        | "daylight_detector"
        | "hopper"
        | "rail"
        | "lamp_off"
        | "lamp_on"
        | "trapdoor"
        | "iron_trapdoor"
        | "slime" => 5,
        _ if first.starts_with("door_") => 5,
        "crafting_table" | "furnace" | "chest" | "anvil" | "enchanting_table" | "brewing_stand"
        | "cauldron" | "ladder" | "sign" | "wall_sign" | "flower_pot" | "skull" | "bed"
        | "jukebox" | "cake" | "glowstone" | "sea_lantern" | "end_rod" | "mirror"
        | "jack_o_lantern" | "bookshelf" | "iron_bars" => 4,
        // (v388) Le haut-parleur, avec les blocs à fonction. (v498) Le recycleur de la scie aussi.
        "speaker" | "recycler" => 4,
        "grass" | "dirt" | "coarse_dirt" | "podzol" | "mycelium" | "farmland" | "grass_path"
        | "sand" | "red_sand" | "gravel" | "clay" | "snow" | "snow_layer" | "ice"
        | "packed_ice" | "plant" | "vine" | "lily_pad" | "cactus" | "pumpkin" | "melon"
        | "netherrack" | "soul_sand" | "magma" | "obsidian" | "obsidian_crying" | "bedrock"
        | "sponge" | "bone_block" | "hay" | "nether_wart_block" | "water" | "lava" => 3,
        _ if first.ends_with("_ore")
            || first.starts_with("log_")
            || first.starts_with("leaves_") =>
        {
            3
        }
        _ => 1,
    };
    if tab != 1 {
        return (tab, (0, index, 0, 0));
    }
    // Construction : le matériau (rang de son bloc plein), puis bloc, escalier, dalle,
    // muret, barrière.
    let parts: Vec<&str> = key.split(':').collect();
    let (material, variant) = match first {
        "stairs" => (base(parts.get(1).copied().unwrap_or("")), 1),
        "slab" => (base(parts.get(1).copied().unwrap_or("")), 2),
        _ if first.starts_with("wall_") => (base(&first["wall_".len()..]), 3),
        "fence_nether" => (base("nether_brick"), 4),
        // (v387) La poutre de scène noire juste après l'autre.
        "truss_black" => (base("truss"), 1),
        _ if first.starts_with("fence_") => {
            (base(&format!("planks_{}", &first["fence_".len()..])), 4)
        }
        _ => (index, 0),
    };
    (1, (material, variant, index, 0))
}

/// Catalogue créatif : tous les blocs (un par famille : orientations et moitiés hautes
/// regroupées), barrières comprises, rangés par onglet ; puis la baguette et les torches.
/// Chaque entrée porte son onglet.
pub fn catalogue() -> &'static [(Item, usize)] {
    static CAT: std::sync::OnceLock<Vec<(Item, usize)>> = std::sync::OnceLock::new();
    CAT.get_or_init(|| {
        use minelib_world::registry::{registry, Shape};
        let mut blocks: Vec<(usize, SortKey, Item)> = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (i, d) in registry().defs.iter().enumerate() {
            let invisible_ok = matches!(d.key.as_str(), "barrier" | "fluid_barrier");
            if (matches!(
                d.shape,
                Shape::Air
                    | Shape::Invisible
                    | Shape::Torch
                    | Shape::WallTorch(_)
                    | Shape::Fluid(_)
            ) && !invisible_ok)
                || d.key.starts_with("reserved")
                || d.key.ends_with("_upper")
                || d.key.contains(":upper")
                // (v281) Dalles et escaliers retirés (TNT, eau, lave, minerais, feuillages…).
                || minelib_world::registry::retired_shape_base(BlockId(i as u16)).is_some()
                // (v283) Les piles de tapis se font en empilant des tapis.
                || d.key.starts_with("carpet_stack:")
            {
                continue;
            }
            let parts: Vec<&str> = d.key.split(':').collect();
            // Une entrée par famille : orientation et moitié haute regroupées.
            let family = match parts[0] {
                "stairs" | "slab" => parts[..2.min(parts.len())].join(":"),
                "plant" => d.key.clone(),
                _ => parts[0].to_string(),
            };
            if seen.insert(family) {
                let (tab, key) = place_of(&d.key, i);
                blocks.push((tab, key, Item::Block(BlockId(i as u16))));
            }
        }
        blocks.sort_by_key(|b| (b.0, b.1));
        let mut items: Vec<(Item, usize)> = blocks.into_iter().map(|(t, _, it)| (it, t)).collect();
        // (v445) La baguette avec les objets réservés aux OP.
        items.push((Item::Wand, OP_TAB));
        items.push((Item::Flashlight, 6));
        // (v388) Le micro, avec les objets.
        items.push((Item::Mic, 6));
        items.push((Item::Zeus, 6));
        items.push((Item::Egg, 6));
        // (v498) La scie, avec les objets.
        items.push((Item::Saw(0), 6));
        // (v281) Les seaux.
        items.push((Item::Bucket(None), 6));
        items.push((Item::Bucket(Some(Fluid::Water)), 6));
        items.push((Item::Bucket(Some(Fluid::Lava)), 6));
        items.extend((0..crate::screen::SIZES.len() as u8).map(|n| (Item::Screen(n), 6)));
        items.push((Item::Torch(None), 6));
        items.extend((0..CHEMICALS.len()).map(|i| (Item::Torch(Some(i)), 6)));
        items
    })
}

/// Recherche sans tenir compte des majuscules ni des accents.
fn fold(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .map(|c| match c {
            'à' | 'â' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'î' | 'ï' => 'i',
            'ô' | 'ö' => 'o',
            'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .collect()
}

/// Géométrie du catalogue créatif, en pixels.
struct Creative {
    s: f32,
    slot: f32,
    panel: (f32, f32, f32, f32),
    search: (f32, f32, f32, f32),
    grid: (f32, f32),
    scrollbar: (f32, f32, f32, f32),
    /// Inventaire de survie (entre le catalogue et la barre rapide).
    storage: (f32, f32),
    hotbar: (f32, f32),
    trash: (f32, f32),
    /// Rangée des onglets (x, y, largeur d'un onglet, hauteur).
    tabs: (f32, f32, f32, f32),
}

const CAT_COLS: usize = 10;
const CAT_ROWS: usize = 6;

impl Creative {
    fn new(w: f32, h: f32) -> Self {
        let s = crate::menu::echelle_jeu(h);
        let slot = 20.0 * s;
        let pad = 6.0 * s;
        let title = 14.0 * s;
        let tab_h = 13.0 * s;
        let gap = 6.0 * s;
        let pw = slot * (CAT_COLS + 1) as f32 + 2.0 * pad + 4.0 * s;
        let ph = pad
            + title
            + tab_h
            + slot * CAT_ROWS as f32
            + gap
            + slot * ROWS as f32
            + gap
            + slot
            + pad;
        let (px, py) = ((w - pw) / 2.0, (h - ph) / 2.0);
        let grid = (px + pad, py + pad + title + tab_h);
        let tabs = (
            grid.0,
            py + pad + title - s,
            slot * CAT_COLS as f32 / TABS.len() as f32,
            tab_h - 2.0 * s,
        );
        let right = grid.0 + slot * CAT_COLS as f32 + 4.0 * s;
        let storage = (grid.0, grid.1 + slot * CAT_ROWS as f32 + gap);
        let hotbar = (grid.0, storage.1 + slot * ROWS as f32 + gap);
        Self {
            s,
            slot,
            panel: (px, py, pw, ph),
            search: (
                px + pad + 56.0 * s,
                py + pad - s,
                pw - 2.0 * pad - 56.0 * s,
                11.0 * s,
            ),
            grid,
            scrollbar: (right + 6.0 * s, grid.1, 8.0 * s, slot * CAT_ROWS as f32),
            storage,
            hotbar,
            trash: (right, hotbar.1),
            tabs,
        }
    }

    /// Onglet sous le curseur.
    fn tab_at(&self, x: f32, y: f32) -> Option<usize> {
        let (tx, ty, tw, th) = self.tabs;
        (y >= ty && y < ty + th && x >= tx && x < tx + tw * TABS.len() as f32)
            .then(|| ((x - tx) / tw) as usize)
    }

    fn inside(r: (f32, f32), size: f32, x: f32, y: f32) -> bool {
        x >= r.0 && x < r.0 + size && y >= r.1 && y < r.1 + size
    }

    /// Case du catalogue sous le curseur (index affiché, 0..COLS×ROWS).
    fn cell_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..CAT_COLS * CAT_ROWS).find(|&k| Self::inside(self.cell_pos(k), self.slot, x, y))
    }

    fn cell_pos(&self, k: usize) -> (f32, f32) {
        (
            self.grid.0 + (k % CAT_COLS) as f32 * self.slot,
            self.grid.1 + (k / CAT_COLS) as f32 * self.slot,
        )
    }

    fn hotbar_pos(&self, i: usize) -> (f32, f32) {
        (self.hotbar.0 + i as f32 * self.slot, self.hotbar.1)
    }

    fn hotbar_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..HOTBAR).find(|&i| Self::inside(self.hotbar_pos(i), self.slot, x, y))
    }

    /// Case `i` (0..COLS×ROWS) de l'inventaire de survie.
    fn storage_pos(&self, i: usize) -> (f32, f32) {
        (
            self.storage.0 + (i % COLS) as f32 * self.slot,
            self.storage.1 + (i / COLS) as f32 * self.slot,
        )
    }

    fn storage_at(&self, x: f32, y: f32) -> Option<usize> {
        (0..COLS * ROWS).find(|&i| Self::inside(self.storage_pos(i), self.slot, x, y))
    }
}

/// Géométrie de l'interface, en pixels.
struct Layout {
    s: f32,
    slot: f32,
    hotbar: (f32, f32),
    panel: (f32, f32, f32, f32),
    grid: (f32, f32),
    panel_hotbar: (f32, f32),
}

/// (v490) Le bord sûr du bas de l'écran (pixels ; 0 sur PC) : la barre d'objets, les cœurs et ce
/// qui est posé au-dessus remontent d'autant.
pub fn bas_sur() -> f32 {
    minelib_platform::safe_insets()[3]
}

impl Layout {
    fn new(w: f32, h: f32) -> Self {
        let s = crate::menu::echelle_jeu(h);
        let slot = 20.0 * s;
        let pad = 6.0 * s;
        // (v490) Au-dessus du bord sûr du bas de l'écran (le trait d'accueil d'un iPhone, qui
        // tombait sur la barre d'objets).
        let hotbar = (
            (w - slot * HOTBAR as f32) / 2.0,
            h - slot - 4.0 * s - bas_sur(),
        );
        let pw = slot * COLS as f32 + 2.0 * pad;
        let title = 12.0 * s;
        let gap = 6.0 * s;
        let ph = pad + title + slot * ROWS as f32 + gap + slot + pad;
        let (px, py) = ((w - pw) / 2.0, (h - ph) / 2.0);
        let grid = (px + pad, py + pad + title);
        let panel_hotbar = (px + pad, grid.1 + slot * ROWS as f32 + gap);
        Self {
            s,
            slot,
            hotbar,
            panel: (px, py, pw, ph),
            grid,
            panel_hotbar,
        }
    }

    /// Coin haut-gauche de l'emplacement `i` (inventaire ouvert ou non).
    fn slot_pos(&self, i: usize, open: bool) -> (f32, f32) {
        if i < HOTBAR {
            let (x, y) = if open { self.panel_hotbar } else { self.hotbar };
            (x + i as f32 * self.slot, y)
        } else {
            let k = i - HOTBAR;
            (
                self.grid.0 + (k % COLS) as f32 * self.slot,
                self.grid.1 + (k / COLS) as f32 * self.slot,
            )
        }
    }

    fn slot_at(&self, x: f32, y: f32, open: bool) -> Option<usize> {
        let n = if open { SLOTS } else { HOTBAR };
        (0..n).find(|&i| {
            let (sx, sy) = self.slot_pos(i, open);
            x >= sx && x < sx + self.slot && y >= sy && y < sy + self.slot
        })
    }
}

/// Couleur d'interface : sRGB → linéaire (la surface est sRGB).
fn col(c: [u8; 3], a: f32) -> [f32; 4] {
    let l = |v: u8| (v as f32 / 255.0).powf(2.2);
    [l(c[0]), l(c[1]), l(c[2]), a]
}

fn shade(c: [u8; 3], k: f32) -> [u8; 3] {
    c.map(|v| (v as f32 * k).clamp(0.0, 255.0) as u8)
}

/// (v247) « Si je prends des objets en main et que je maintiens le clic en glissant sur
/// plusieurs cases, ça les répartit sur toutes ces cases » : la pile tenue, posée dès l'appui
/// sur la première case (comme un clic), est reprise quand le curseur passe sur une autre
/// case (vide, ou du même objet) ; au relâcher, elle est répartie sur toutes, à parts égales
/// (clic gauche ; le reste reste en main) ou une par case (clic droit).
struct Spread {
    right: bool,
    /// Cases parcourues, dans l'ordre.
    slots: Vec<usize>,
    /// La première case et la pile tenue avant l'appui (pour reprendre la pose du clic).
    first: Option<Stack>,
    held: Stack,
}

/// (v295) Aperçu d'une répartition : chaque case parcourue et ce qu'elle aura, puis ce qui
/// restera au bout du curseur.
type SpreadView = (Vec<(usize, Stack)>, Option<Stack>);

impl Spread {
    /// (v295) La répartition : ce que chaque case parcourue aura (`slots` : l'inventaire tel
    /// qu'il est) et ce qui restera au bout du curseur. Le même calcul sert à l'aperçu pendant
    /// qu'on glisse (`Inventory::spread_view`) et au relâcher (`spread_out`) : l'aperçu est
    /// exactement ce qui sera posé.
    fn plan(&self, slots: &[Option<Stack>]) -> SpreadView {
        let item = self.held.item;
        let mut left = self.held.count;
        let each = if self.right {
            1
        } else {
            self.held.count / self.slots.len() as u32
        };
        let mut placed = Vec::with_capacity(self.slots.len());
        for &k in &self.slots {
            let have = slots[k].map_or(0, |s| s.count);
            let n = each.min(item.max_stack().saturating_sub(have)).min(left);
            if n == 0 {
                continue;
            }
            placed.push((
                k,
                Stack {
                    item,
                    count: have + n,
                },
            ));
            left -= n;
        }
        (placed, (left > 0).then_some(Stack { item, count: left }))
    }
}

/// (v247) Double-clic : deux appuis sur la même case en moins de tant (s).
const DOUBLE_CLICK_S: f32 = 0.35;

/// (v247) Ordre où un double-clic va chercher de quoi compléter sa pile : « de droite à
/// gauche en commençant par le bas pour aller vers le haut » : la barre (en bas), puis les
/// lignes du sac, de la plus basse à la plus haute, chacune de droite à gauche.
fn collect_order() -> impl Iterator<Item = usize> {
    (0..HOTBAR)
        .rev()
        .chain((0..ROWS).rev().flat_map(|r| (0..COLS).rev().map(move |c| HOTBAR + r * COLS + c)))
}

impl Inventory {
    pub fn empty() -> Self {
        Self {
            slots: [None; SLOTS],
            selected: 0,
            open: false,
            held: None,
            name_timer: 0.0,
            creative: false,
            search: String::new(),
            scroll_row: 0,
            tab: 0,
            dragging: false,
            spread: None,
            clock: 0.0,
            last_pick: None,
            chest: None,
            chest_slots: [None; CHEST_SLOTS],
            chest_action: None,
            legend: false,
            legend_free: false,
            legend_took: false,
            legend_ask: false,
            legend_wanted: false,
            legend_returned: false,
            notice: None,
            op_allowed: true,
        }
    }

    /// (v247) La Foudre de Zeus a été supprimée dans le menu créatif : elle y retourne (on peut
    /// l'y reprendre) ; la partie le note avec la carte (`legend_returned`).
    fn legend_back(&mut self) {
        self.legend_free = true;
        self.legend_returned = true;
    }

    /// (v445) Retire de l'inventaire (barre, sac, pile tenue au curseur) tous les objets
    /// réservés aux OP ; rend combien il y en avait. La partie l'appelle à chaque image chez
    /// qui n'est pas OP : un objet OP n'y reste jamais, d'où qu'il vienne.
    pub fn purge_op_items(&mut self) -> u32 {
        let mut n = 0;
        for slot in self.slots.iter_mut().chain(std::iter::once(&mut self.held)) {
            if slot.is_some_and(|st| st.item.op_only()) {
                n += slot.take().map_or(0, |st| st.count);
            }
        }
        // (Une répartition en cours de la pile tenue : oubliée avec elle.)
        if self.spread.as_ref().is_some_and(|sp| sp.held.item.op_only()) {
            self.spread = None;
        }
        n
    }

    /// (v247) Case de la barre qu'un objet donné d'office (clic molette en créatif, `//wand`)
    /// peut remplacer : celle en main, sinon la suivante, jamais celle de la Foudre de Zeus (le
    /// clic molette la supprimait).
    pub fn replaceable_slot(&self) -> Option<usize> {
        (0..HOTBAR)
            .map(|k| (self.selected + k) % HOTBAR)
            .find(|&i| !self.slots[i].is_some_and(|s| s.item == Item::Zeus))
    }

    /// (v241) Cette pile est-elle l'objet légendaire (que rien ne supprime) ?
    fn is_legend(&self, st: Option<Stack>) -> bool {
        self.legend && st.is_some_and(|s| s.item == Item::Zeus)
    }

    /// (v241) L'inventaire tient-il la Foudre de Zeus (barre, sac, ou au bout du curseur) ?
    pub fn has_zeus(&self) -> bool {
        self.slots
            .iter()
            .chain(std::iter::once(&self.held))
            .flatten()
            .any(|s| s.item == Item::Zeus)
    }

    /// (v241) À l'ouverture d'une carte : une seule Foudre de Zeus, en un seul exemplaire
    /// (avant la v238, le catalogue en donnait des piles de 64). Rend vrai s'il y en a une ;
    /// `keep` faux : aucune ne reste (elle est déjà ailleurs sur la carte).
    pub fn keep_one_zeus(&mut self, keep: bool) -> bool {
        let mut found = !keep;
        for slot in self.slots.iter_mut().chain(std::iter::once(&mut self.held)) {
            if slot.is_some_and(|s| s.item == Item::Zeus) {
                *slot = (!found).then_some(Stack {
                    item: Item::Zeus,
                    count: 1,
                });
                found = true;
            }
        }
        found && keep
    }

    /// Ouvre l'écran du coffre en `pos`.
    pub fn open_chest(&mut self, pos: [i32; 3]) {
        self.close();
        self.chest = Some(pos);
        self.chest_slots = [None; CHEST_SLOTS];
        self.open = true;
    }

    /// Souris dans le catalogue créatif ouvert (à chaque image) : clic sur la barre de
    /// défilement puis glisser, la liste suit le curseur ; un clic dans la barre y saute.
    pub fn pointer(
        &mut self,
        size: (f32, f32),
        cursor: Option<(f32, f32)>,
        pressed: bool,
        held: bool,
        right_held: bool,
    ) {
        // (v247) Pile tenue répartie en glissant sur les cases.
        if self.spread.is_some() {
            let over = cursor.filter(|_| self.open).and_then(|(x, y)| {
                if self.creative {
                    let c = Creative::new(size.0, size.1);
                    c.hotbar_at(x, y).or_else(|| c.storage_at(x, y).map(|i| HOTBAR + i))
                } else {
                    Layout::new(size.0, size.1).slot_at(x, y, true)
                }
            });
            let button = if self.spread.as_ref().is_some_and(|s| s.right) {
                right_held
            } else {
                held
            };
            self.spread_pointer(over, button && self.open);
        }
        if !(self.open && self.creative) {
            self.dragging = false;
            return;
        }
        let c = Creative::new(size.0, size.1);
        let (bx, by, bw, bh) = c.scrollbar;
        if let Some((x, y)) = cursor {
            // Zone de prise un peu plus large que la barre (facile à attraper).
            if pressed && x >= bx - 3.0 * c.s && x <= bx + bw + 3.0 * c.s && y >= by && y <= by + bh
            {
                self.dragging = true;
            }
            if self.dragging {
                let rows = self.filtered().len().div_ceil(CAT_COLS);
                let max = rows.saturating_sub(CAT_ROWS);
                let frac = ((y - by) / bh).clamp(0.0, 1.0);
                // Le milieu du curseur de la barre suit la souris.
                let first = frac * rows as f32 - CAT_ROWS as f32 / 2.0;
                self.scroll_row = (first.round().max(0.0) as usize).min(max);
            }
        }
        if !held {
            self.dragging = false;
        }
    }

    /// Objets du catalogue qui correspondent à la recherche.
    pub fn filtered(&self) -> Vec<Item> {
        let q = fold(self.search.trim());
        // Une recherche porte sur tout le catalogue ; sinon l'onglet choisi.
        let tab = if q.is_empty() { self.tab } else { 0 };
        catalogue()
            .iter()
            .filter(|(_, t)| tab == 0 || *t == tab)
            .map(|(it, _)| *it)
            // (v445) Pas OP : ni montrés, ni pris, ni trouvés par la recherche.
            .filter(|it| self.op_allowed || !it.op_only())
            .filter(|it| {
                q.is_empty() || fold(&it.name()).contains(&q) || {
                    match it {
                        Item::Block(b) => fold(&b.def().key).contains(&q),
                        Item::Torch(_) => "torche".contains(&q),
                        Item::Wand => "baguette wand worldedit".contains(&q),
                        Item::Screen(_) => {
                            "ecran video tele television youtube petit grand geant".contains(&q)
                        }
                        Item::Head(_) => "tete skull head".contains(&q),
                        Item::Flashlight => {
                            "lampe torche flashlight lumiere projecteur".contains(&q)
                        }
                        Item::Zeus => {
                            "foudre de zeus eclair lightning thunder tonnerre thor".contains(&q)
                        }
                        Item::Egg => "oeuf evide spawn egg monstre mob gelee".contains(&q),
                        Item::Bucket(_) => "seau bucket eau lave water lava source".contains(&q),
                        Item::Mic => "micro microphone mic voix scene sono".contains(&q),
                        Item::Saw(_) => "scie saw couper tailler escalier dalle".contains(&q),
                        Item::Debris(b) => {
                            ("debris ".to_string() + &fold(&b.def().key)).contains(&q)
                        }
                    }
                }
            })
            .collect()
    }

    /// Saisie dans le catalogue créatif ouvert : texte de recherche, effacement, molette.
    pub fn search_input(&mut self, text: &str, backspace: bool, scroll: f32) {
        let before = self.search.clone();
        for c in text.chars().filter(|c| !c.is_control()) {
            if self.search.chars().count() < 30 {
                self.search.push(c);
            }
        }
        if backspace {
            self.search.pop();
        }
        if self.search != before {
            self.scroll_row = 0;
        }
        if scroll.abs() >= 1.0 {
            let rows = self.filtered().len().div_ceil(CAT_COLS);
            let max = rows.saturating_sub(CAT_ROWS);
            let next = self.scroll_row as i32 - scroll.signum() as i32;
            self.scroll_row = next.clamp(0, max as i32) as usize;
        }
    }

    pub fn starter() -> Self {
        let mut inv = Self::empty();
        let find = |f: &str| CHEMICALS.iter().position(|c| c.formula == f);
        let hotbar = [
            Item::Block(BlockId::STONE),
            Item::Block(BlockId::PLANKS),
            Item::Block(BlockId::BRICK),
            Item::Torch(None),
            Item::Torch(find("SrCl2")),
            Item::Torch(find("NaCl")),
            Item::Torch(find("H3BO3")),
            Item::Torch(find("CuCl2")),
            Item::Torch(find("CsCl")),
            Item::Torch(find("KCl")),
        ];
        for (i, item) in hotbar.into_iter().enumerate() {
            inv.slots[i] = Some(Stack {
                item,
                count: MAX_STACK,
            });
        }
        // Le reste : toutes les autres torches puis les blocs.
        let mut rest: Vec<Item> = (0..CHEMICALS.len()).map(|i| Item::Torch(Some(i))).collect();
        rest.extend(BlockId::BUILDING.iter().map(|&b| Item::Block(b)));
        for item in rest {
            if !hotbar.contains(&item) {
                inv.add(item, MAX_STACK);
            }
        }
        inv
    }

    pub fn selected_item(&self) -> Option<Item> {
        self.slots[self.selected].map(|s| s.item)
    }

    /// Retire un objet de l'emplacement choisi.
    pub fn take_selected(&mut self) -> Option<Item> {
        let slot = &mut self.slots[self.selected];
        let stack = slot.as_mut()?;
        let item = stack.item;
        stack.count -= 1;
        if stack.count == 0 {
            *slot = None;
        }
        Some(item)
    }

    /// Y a-t-il la place pour `count` objets `item` (piles entamées et cases libres) ?
    pub fn has_room(&self, item: Item, count: u32) -> bool {
        let free: u32 = self
            .slots
            .iter()
            .map(|s| match s {
                None => item.max_stack(),
                Some(st) if st.item == item => item.max_stack().saturating_sub(st.count),
                Some(_) => 0,
            })
            .sum();
        free >= count
    }

    /// Retire `count` objets de l'emplacement `i` ; renvoie ce qui a été retiré.
    pub fn take_from(&mut self, i: usize, count: u32) -> Option<Stack> {
        let slot = self.slots.get_mut(i)?;
        let st = slot.as_mut()?;
        let n = count.min(st.count);
        if n == 0 {
            return None;
        }
        let item = st.item;
        st.count -= n;
        if st.count == 0 {
            *slot = None;
        }
        Some(Stack { item, count: n })
    }

    /// Ajoute des objets (piles existantes d'abord, barre puis inventaire). Renvoie le surplus.
    pub fn add(&mut self, item: Item, mut count: u32) -> u32 {
        let max = item.max_stack();
        for slot in self.slots.iter_mut().flatten() {
            if slot.item == item && slot.count < max {
                let n = (max - slot.count).min(count);
                slot.count += n;
                count -= n;
                if count == 0 {
                    return 0;
                }
            }
        }
        for slot in self.slots.iter_mut() {
            if slot.is_none() {
                let n = count.min(max);
                *slot = Some(Stack { item, count: n });
                count -= n;
                if count == 0 {
                    return 0;
                }
            }
        }
        count
    }

    /// (v490) La barre d'objets à l'écran (fermée) : son coin, la taille d'une case, le nombre
    /// de cases. Pour la choisir au doigt (`tactile`).
    pub fn hotbar_rect(size: (f32, f32)) -> (f32, f32, f32, usize) {
        let l = Layout::new(size.0, size.1);
        (l.hotbar.0, l.hotbar.1, l.slot, HOTBAR)
    }

    pub fn select(&mut self, i: usize) {
        if i < HOTBAR && i != self.selected {
            self.selected = i;
            self.name_timer = 2.0;
        }
    }

    pub fn scroll(&mut self, steps: i32) {
        let i = (self.selected as i32 + steps).rem_euclid(HOTBAR as i32) as usize;
        self.select(i);
    }

    pub fn toggle(&mut self) {
        if self.open {
            self.close();
        } else {
            self.open = true;
        }
    }

    pub fn close(&mut self) {
        self.open = false;
        self.chest = None;
        self.chest_action = None;
        self.search.clear();
        self.scroll_row = 0;
        if let Some(h) = self.held.take() {
            let left = self.add(h.item, h.count);
            // (v241) Inventaire plein : l'objet légendaire ne se perd pas. Il prend la place
            // de la dernière case du sac qui n'est pas lui.
            if left > 0 && self.is_legend(Some(h)) {
                if let Some(slot) = self.slots.iter_mut().rev().find(|s| !matches!(s, Some(st) if st.item == Item::Zeus)) {
                    *slot = Some(Stack { item: h.item, count: 1 });
                }
            }
        }
    }

    pub fn update(&mut self, dt: f32) {
        self.name_timer = (self.name_timer - dt).max(0.0);
        self.clock += dt;
    }

    /// (v518) Au doigt (pas de clic droit) : le doigt resté posé sur la pile qu'il vient de
    /// prendre en entier en laisse la moitié dans sa case (comme le clic droit : on garde la
    /// moitié arrondie au-dessus). Vrai si c'est fait ; rien si la pile a changé depuis, ou
    /// si elle n'a qu'un objet.
    pub fn half_back(&mut self) -> bool {
        let (Some((i, _)), Some(h)) = (self.last_pick, self.held) else {
            return false;
        };
        if h.count < 2 || self.slots.get(i).is_none_or(|s| s.is_some()) {
            return false;
        }
        let garde = h.count.div_ceil(2);
        self.held = Some(Stack {
            item: h.item,
            count: garde,
        });
        self.slots[i] = Some(Stack {
            item: h.item,
            count: h.count - garde,
        });
        // (Plus de double-clic qui la complète.)
        self.last_pick = None;
        true
    }

    /// (v247) Appui sur la case `i` de son inventaire (barre ou sac, pas Maj) : un double-clic
    /// sur la pile qu'on vient d'y prendre la complète avec le même objet pris ailleurs
    /// (`collect_order`) ; sinon c'est un clic (`click_slot`), et une pile tenue posée ici peut
    /// encore être répartie en glissant (`spread`).
    fn press_slot(&mut self, i: usize, right: bool, pick: Option<(usize, f32)>) {
        let double = !right
            && pick.is_some_and(|(j, t)| j == i && self.clock - t < DOUBLE_CLICK_S)
            && self.held.is_some_and(|h| {
                h.count < h.item.max_stack() && self.slots[i].is_none_or(|s| s.item == h.item)
            });
        if double {
            self.collect_into_held();
            return;
        }
        let before = (self.slots[i], self.held);
        self.spread = None;
        if let (Some(h), first) = (before.1, before.0) {
            if first.is_none_or(|f| f.item == h.item) {
                self.spread = Some(Spread {
                    right,
                    slots: vec![i],
                    first,
                    held: h,
                });
            }
        }
        self.click_slot(i, right);
        // Une pile prise ici (rien en main avant) : un second clic tout de suite après la
        // complète.
        if before.1.is_none() && self.held.is_some() {
            self.last_pick = Some((i, self.clock));
        }
    }

    /// (v247) Double-clic : la pile au bout du curseur se complète avec le même objet pris
    /// dans les autres cases, jusqu'à 64, dans l'ordre de `collect_order`.
    fn collect_into_held(&mut self) {
        let Some(mut h) = self.held else {
            return;
        };
        for k in collect_order() {
            if h.count >= h.item.max_stack() {
                break;
            }
            if let Some(s) = self.slots[k].filter(|s| s.item == h.item) {
                let n = s.count.min(h.item.max_stack() - h.count);
                h.count += n;
                self.slots[k] = (s.count > n).then_some(Stack {
                    item: s.item,
                    count: s.count - n,
                });
            }
        }
        self.held = Some(h);
    }

    /// (v247) Bouton tenu après un appui qui a posé la pile tenue : la case `over` sous le
    /// curseur (vide, ou du même objet) s'ajoute à la répartition ; relâché, la pile est
    /// répartie (`spread_out`).
    fn spread_pointer(&mut self, over: Option<usize>, held: bool) {
        let Some(mut sp) = self.spread.take() else {
            return;
        };
        if !held {
            if sp.slots.len() >= 2 {
                self.spread_out(sp);
            }
            return;
        }
        if let Some(j) = over {
            let fits = self.slots[j]
                .is_none_or(|s| s.item == sp.held.item && s.count < s.item.max_stack());
            // Au moins un objet par case.
            let enough = sp.held.count as usize > sp.slots.len();
            if !sp.slots.contains(&j) && fits && enough {
                if sp.slots.len() == 1 {
                    // La pose du clic est reprise : tout sera réparti au relâcher.
                    self.slots[sp.slots[0]] = sp.first;
                    self.held = Some(sp.held);
                }
                sp.slots.push(j);
            }
        }
        self.spread = Some(sp);
    }

    /// (v247) Répartition au relâcher : à parts égales (clic gauche ; ce qui ne se partage pas
    /// reste au bout du curseur) ou une par case (clic droit), sans dépasser 64 par case.
    /// (v295) Exactement l'aperçu montré pendant qu'on glissait (`Spread::plan`).
    fn spread_out(&mut self, sp: Spread) {
        let (placed, left) = sp.plan(&self.slots);
        for (k, st) in placed {
            self.slots[k] = Some(st);
        }
        self.held = left;
    }

    /// (v295) « Une prévisualisation quand on étale les objets dans l'inventaire » : pendant
    /// qu'on glisse sur plusieurs cases, bouton tenu, ce que chacune recevra (au relâcher) et
    /// ce qui restera au bout du curseur. Rien avant la deuxième case : la première montre
    /// déjà la pose du clic.
    fn spread_view(&self) -> Option<SpreadView> {
        let sp = self.spread.as_ref().filter(|sp| sp.slots.len() >= 2)?;
        Some(sp.plan(&self.slots))
    }

    /// (v295) La case `i` telle qu'on la montre : son contenu, ou pendant qu'on étale, ce
    /// qu'elle aura au relâcher ; et si elle est en surbrillance (verte), comme sous la souris :
    /// sous le curseur, ou parcourue par la répartition.
    fn slot_view(
        &self,
        i: usize,
        hover: bool,
        view: Option<&SpreadView>,
    ) -> (Option<Stack>, bool) {
        let planned = view.and_then(|(placed, _)| placed.iter().find(|(k, _)| *k == i));
        match planned {
            Some(&(_, st)) => (Some(st), true),
            None => (self.slots[i], hover),
        }
    }

    /// (v295) La pile montrée au bout du curseur : pendant qu'on étale, ce qui restera en main
    /// au relâcher (rien si tout est posé).
    fn held_view(&self, view: Option<&SpreadView>) -> Option<Stack> {
        match view {
            Some((_, left)) => *left,
            None => self.held,
        }
    }

    /// (v295) « Clic molette sur un objet, en créatif, donne une pile de ce même objet » : sur
    /// le catalogue comme sur une case de son inventaire (barre ou sac), une pile de 64 au bout
    /// du curseur, sans rien retirer de la case. Seulement la main vide ; jamais la Foudre de
    /// Zeus (il n'y en a qu'une : du catalogue, elle se prend comme d'un clic).
    pub fn middle_click(&mut self, size: (f32, f32), cursor: (f32, f32)) {
        if !(self.open && self.creative) || self.chest.is_some() || self.held.is_some() {
            return;
        }
        let c = Creative::new(size.0, size.1);
        let (x, y) = cursor;
        if c.cell_at(x, y).is_some() {
            // Comme le clic droit du catalogue : la pile la plus grande possible.
            self.click_creative(size, cursor, true, false, None);
            return;
        }
        let slot = c
            .hotbar_at(x, y)
            .or_else(|| c.storage_at(x, y).map(|i| HOTBAR + i));
        if let Some(st) = slot.and_then(|i| self.slots[i]) {
            if st.item != Item::Zeus && (self.op_allowed || !st.item.op_only()) {
                self.held = Some(Stack {
                    item: st.item,
                    count: st.item.max_stack(),
                });
            }
        }
    }

    /// Clic dans l'inventaire ouvert. `right` : clic droit (moitié / un seul objet),
    /// `shift` : Maj enfoncée (catalogue : pile directement dans la barre ; poubelle : tout
    /// vider).
    pub fn click(&mut self, size: (f32, f32), cursor: (f32, f32), right: bool, shift: bool) {
        // (v247) Double-clic : seulement juste après avoir pris une pile (`press_slot`).
        let pick = self.last_pick.take();
        // Coffre ouvert : un clic prend dans le coffre ou y pose (la partie fait le reste,
        // avec l'arbitre des objets).
        if self.chest.is_some() {
            let c = ChestLayout::new(size.0, size.1);
            self.chest_action = match (c.chest_at(cursor.0, cursor.1), c.inv_at(cursor.0, cursor.1))
            {
                (Some(slot), _) => Some(ChestAction::Take { slot, all: !right }),
                (_, Some(slot)) => Some(ChestAction::Put { slot, all: !right }),
                _ => None,
            };
            return;
        }
        if self.creative {
            self.click_creative(size, cursor, right, shift, pick);
            return;
        }
        let layout = Layout::new(size.0, size.1);
        let Some(i) = layout.slot_at(cursor.0, cursor.1, true) else {
            return;
        };
        if shift && self.held.is_none() {
            self.quick_move(i);
            return;
        }
        self.press_slot(i, right, pick);
    }

    /// (v495) Le clic gauche relâché en `cursor` (appuyé en `pressed_at`) : les onglets du
    /// menu créatif sont des boutons (règle des boutons du jeu) : choisi au relâcher, s'il a
    /// été appuyé et relâché sur le même onglet. Les cases, elles, se prennent à l'appui.
    pub fn release_click(&mut self, size: (f32, f32), cursor: (f32, f32), pressed_at: (f32, f32)) {
        if !(self.open && self.creative) || self.chest.is_some() {
            return;
        }
        let c = Creative::new(size.0, size.1);
        if let Some(t) = c
            .tab_at(cursor.0, cursor.1)
            .filter(|&t| c.tab_at(pressed_at.0, pressed_at.1) == Some(t))
        {
            self.tab = t;
            self.scroll_row = 0;
        }
    }

    /// Maj + clic sur un emplacement (rien en main) : sa pile passe de la barre rapide à
    /// l'inventaire, ou l'inverse, comme dans Minecraft (d'abord sur les piles du même
    /// objet, puis dans les cases libres). Ce qui ne trouve pas de place reste où il était.
    pub fn quick_move(&mut self, i: usize) {
        let Some(mut s) = self.slots[i] else {
            return;
        };
        let dest: Vec<usize> = if i < HOTBAR {
            (HOTBAR..SLOTS).collect()
        } else {
            (0..HOTBAR).collect()
        };
        for &k in &dest {
            if let Some(t) = &mut self.slots[k] {
                if t.item == s.item && t.count < t.item.max_stack() {
                    let n = s.count.min(t.item.max_stack() - t.count);
                    t.count += n;
                    s.count -= n;
                    if s.count == 0 {
                        self.slots[i] = None;
                        return;
                    }
                }
            }
        }
        if let Some(&k) = dest.iter().find(|&&k| self.slots[k].is_none()) {
            self.slots[k] = Some(s);
            self.slots[i] = None;
            return;
        }
        self.slots[i] = Some(s);
    }

    fn click_creative(
        &mut self,
        size: (f32, f32),
        cursor: (f32, f32),
        right: bool,
        shift: bool,
        pick: Option<(usize, f32)>,
    ) {
        let c = Creative::new(size.0, size.1);
        let (x, y) = cursor;
        // (v495) Un onglet est un bouton : il se choisit au relâcher (`release_click`).
        if c.tab_at(x, y).is_some() {
            return;
        }
        // Poubelle : détruit l'objet tenu ; Maj + clic : vide tout l'inventaire.
        // (v241) Sauf l'objet légendaire. (v247) En créatif, « je dois pouvoir remettre la
        // foudre dans le menu créatif » : supprimée ici, elle y retourne (on peut l'y
        // reprendre) ; en survie, rien ne la supprime (ce menu n'existe pas en survie).
        if Creative::inside(c.trash, c.slot, x, y) {
            match self.held.take() {
                Some(h) => {
                    if self.is_legend(Some(h)) {
                        self.legend_back();
                    }
                }
                None if shift => {
                    for i in 0..SLOTS {
                        if self.is_legend(self.slots[i]) {
                            self.legend_back();
                        }
                        self.slots[i] = None;
                    }
                }
                None => {}
            }
            return;
        }
        if let Some(k) = c.cell_at(x, y) {
            // Objet tenu relâché sur le catalogue : il disparaît (comme dans Minecraft), (v247)
            // sur un objet comme sur une case vide ; la Foudre de Zeus retourne au menu.
            if let Some(h) = self.held.take() {
                if self.is_legend(Some(h)) {
                    self.legend_back();
                }
                return;
            }
            let list = self.filtered();
            let Some(&item) = list.get(self.scroll_row * CAT_COLS + k) else {
                return;
            };
            // (v241) La Foudre de Zeus : un seul exemplaire, une seule fois par carte.
            let legend = self.legend && item == Item::Zeus;
            if legend && !self.legend_free {
                self.notice = Some(if self.legend_ask {
                    LEGEND_GONE_ONLINE
                } else {
                    LEGEND_GONE
                });
                return;
            }
            // (v244) Sur un serveur : demandée au relais du monde, qui la donne (ou non).
            if legend && self.legend_ask {
                self.legend_free = false;
                self.legend_wanted = true;
                return;
            }
            // (v247) « Clic gauche : un seul en main, clic droit : la pile la plus grande
            // possible » (avant : l'inverse) ; Maj + clic : la pile, dans la barre.
            let count = if right && !legend {
                item.max_stack()
            } else {
                1
            };
            if shift {
                // (Jamais par-dessus l'objet légendaire.)
                let slot = (0..HOTBAR)
                    .find(|&i| self.slots[i].is_none())
                    .or_else(|| {
                        std::iter::once(self.selected)
                            .chain(0..HOTBAR)
                            .find(|&i| !self.is_legend(self.slots[i]))
                    });
                let Some(slot) = slot else {
                    return;
                };
                self.slots[slot] = Some(Stack {
                    item,
                    count: if legend { 1 } else { item.max_stack() },
                });
            } else {
                self.held = Some(Stack { item, count });
            }
            if legend {
                self.legend_free = false;
                self.legend_took = true;
            }
            return;
        }
        let slot = c
            .hotbar_at(x, y)
            .or_else(|| c.storage_at(x, y).map(|i| HOTBAR + i));
        if let Some(i) = slot {
            // Maj + clic sur une case de son inventaire (rien en main) : l'objet est
            // supprimé, comme dans l'inventaire créatif de Minecraft. (v247) La Foudre de Zeus
            // aussi : elle retourne au menu.
            if shift && self.held.is_none() {
                if self.is_legend(self.slots[i]) {
                    self.legend_back();
                }
                self.slots[i] = None;
            } else {
                self.press_slot(i, right, pick);
            }
        }
    }

    /// Clic sur l'emplacement `i` : prendre, poser, échanger, fusionner.
    fn click_slot(&mut self, i: usize, right: bool) {
        let slot = self.slots[i];
        match (self.held, slot, right) {
            (None, Some(s), false) => {
                self.held = Some(s);
                self.slots[i] = None;
            }
            (None, Some(s), true) => {
                let take = s.count.div_ceil(2);
                self.held = Some(Stack {
                    item: s.item,
                    count: take,
                });
                self.slots[i] = (s.count > take).then_some(Stack {
                    item: s.item,
                    count: s.count - take,
                });
            }
            (Some(h), None, false) => {
                self.slots[i] = Some(h);
                self.held = None;
            }
            (Some(h), None, true) => {
                self.slots[i] = Some(Stack {
                    item: h.item,
                    count: 1,
                });
                self.held = (h.count > 1).then_some(Stack {
                    item: h.item,
                    count: h.count - 1,
                });
            }
            (Some(h), Some(s), _) if h.item == s.item => {
                let n =
                    if right { 1 } else { h.count }.min(s.item.max_stack().saturating_sub(s.count));
                self.slots[i] = Some(Stack {
                    item: s.item,
                    count: s.count + n,
                });
                self.held = (h.count > n).then_some(Stack {
                    item: h.item,
                    count: h.count - n,
                });
            }
            (Some(h), Some(s), false) => {
                self.slots[i] = Some(h);
                self.held = Some(s);
            }
            _ => {}
        }
    }

    // ------------------------------------------------------------ dessin

    pub fn draw(&self, ui: &mut Ui, size: (f32, f32), cursor: Option<(f32, f32)>) {
        if self.open && self.chest.is_some() {
            self.draw_chest(ui, size, cursor);
            return;
        }
        if self.open && self.creative {
            self.draw_creative(ui, size, cursor);
            return;
        }
        let l = Layout::new(size.0, size.1);
        let s = l.s;
        let hover = cursor
            .filter(|_| self.open)
            .and_then(|(x, y)| l.slot_at(x, y, true));
        // (v295) Aperçu de la répartition en cours (voir `spread_view`).
        let view = self.spread_view().filter(|_| self.open);

        if self.open {
            ui.rect(0.0, 0.0, size.0, size.1, [0.0, 0.0, 0.0, 0.45]);
            let (px, py, pw, ph) = l.panel;
            ui.nine_slice("gui/panel", px, py, pw, ph, 4.0, s);
            ui.text_flat(
                l.grid.0,
                py + 4.0 * s,
                s,
                col([55, 55, 62], 1.0),
                "Inventaire",
            );
            for i in 0..SLOTS {
                let (x, y) = l.slot_pos(i, true);
                let (stack, lit) = self.slot_view(i, hover == Some(i), view.as_ref());
                self.draw_slot(ui, &l, x, y, stack, i == self.selected, lit);
            }
        } else {
            for i in 0..HOTBAR {
                let (x, y) = l.slot_pos(i, false);
                self.draw_slot(ui, &l, x, y, self.slots[i], false, false);
            }
            // Cadre de l'emplacement choisi, par-dessus.
            let (x, y) = l.slot_pos(self.selected, false);
            ui.image(
                "gui/hotbar_selected",
                x - 2.0 * s,
                y - 2.0 * s,
                24.0 * s,
                24.0 * s,
                [1.0; 4],
            );
            // Nom de l'objet choisi, quelques secondes au-dessus de la barre.
            if self.name_timer > 0.0 {
                if let Some(item) = self.selected_item() {
                    let name = item.name();
                    let w = Ui::text_width(&name, s);
                    let a = self.name_timer.min(1.0);
                    // (v247) La couleur de son info-bulle (Foudre de Zeus comprise).
                    let c = item.name_color();
                    ui.text(
                        (size.0 - w) / 2.0,
                        l.hotbar.1 - 12.0 * s,
                        s,
                        col(c, a),
                        name,
                    );
                }
            }
        }

        if let Some((cx, cy)) = cursor.filter(|_| self.open) {
            if self.held.is_some() {
                if let Some(h) = self.held_view(view.as_ref()) {
                    let half = l.slot / 2.0;
                    draw_icon(ui, cx - half, cy - half, l.slot, s, h);
                }
            } else if let Some(stack) = hover.and_then(|i| self.slots[i]) {
                self.draw_tooltip(ui, size, (cx, cy), s, stack.item);
            }
        }
    }

    /// Écran d'un coffre : ses trois lignes de dix, puis l'inventaire et la barre.
    fn draw_chest(&self, ui: &mut Ui, size: (f32, f32), cursor: Option<(f32, f32)>) {
        let c = ChestLayout::new(size.0, size.1);
        let s = c.l.s;
        let (mx, my) = cursor.unwrap_or((-1.0, -1.0));
        ui.rect(0.0, 0.0, size.0, size.1, [0.0, 0.0, 0.0, 0.45]);
        let (px, py, pw, ph) = c.panel;
        ui.nine_slice("gui/panel", px, py, pw, ph, 4.0, s);
        let ink = col([55, 55, 62], 1.0);
        ui.text_flat(c.chest.0, py + 4.0 * s, s, ink, "Coffre");
        ui.text_flat(c.grid.0, c.grid.1 - 10.0 * s, s, ink, "Inventaire");
        let mut tip = None;
        for i in 0..CHEST_SLOTS {
            let (x, y) = c.chest_pos(i);
            let over = c.hit((x, y), mx, my);
            self.draw_slot(ui, &c.l, x, y, self.chest_slots[i], false, over);
            if over {
                tip = self.chest_slots[i];
            }
        }
        for i in 0..SLOTS {
            let (x, y) = c.inv_pos(i);
            let over = c.hit((x, y), mx, my);
            self.draw_slot(ui, &c.l, x, y, self.slots[i], i == self.selected, over);
            if over {
                tip = self.slots[i];
            }
        }
        if let (Some(st), Some(cur)) = (tip, cursor) {
            self.draw_tooltip(ui, size, cur, s, st.item);
        }
    }

    fn draw_creative(&self, ui: &mut Ui, size: (f32, f32), cursor: Option<(f32, f32)>) {
        let c = Creative::new(size.0, size.1);
        let s = c.s;
        // Mêmes cadres d'emplacement que l'inventaire (Layout ne sert qu'à la taille).
        let l = Layout::new(size.0, size.1);
        ui.rect(0.0, 0.0, size.0, size.1, [0.0, 0.0, 0.0, 0.45]);
        let (px, py, pw, ph) = c.panel;
        ui.nine_slice("gui/panel", px, py, pw, ph, 4.0, s);
        ui.text_flat(c.grid.0, py + 6.0 * s, s, col([55, 55, 62], 1.0), "Créatif");
        // Champ de recherche.
        let (sx, sy, sw, sh) = c.search;
        ui.rect(sx, sy, sw, sh, col([20, 20, 24], 1.0));
        let (txt, tc) = if self.search.is_empty() {
            (
                "Rechercher (tapez)...".to_string(),
                col([140, 140, 150], 1.0),
            )
        } else {
            (format!("{}_", self.search), col([255, 255, 255], 1.0))
        };
        ui.text(sx + 2.0 * s, sy + 2.0 * s, s, tc, txt);
        // Onglets (une recherche porte sur tout : aucun onglet en surbrillance).
        let (tx, ty, tw, th) = c.tabs;
        let ts = (s / 2.0).floor().max(1.0);
        let (mx0, my0) = cursor.unwrap_or((-1.0, -1.0));
        for (i, name) in TABS.iter().enumerate() {
            let x = tx + i as f32 * tw;
            let on = self.search.trim().is_empty() && self.tab == i;
            let over = c.tab_at(mx0, my0) == Some(i);
            let bg = if on {
                col([235, 235, 240], 1.0)
            } else if over {
                col([170, 170, 182], 1.0)
            } else {
                col([120, 120, 130], 1.0)
            };
            ui.rect(x + ts, ty, tw - 2.0 * ts, th, bg);
            let fg = if on {
                col([30, 30, 36], 1.0)
            } else {
                col([245, 245, 250], 1.0)
            };
            let w = Ui::text_width(name, ts);
            ui.text_flat(
                x + (tw - w) / 2.0,
                ty + (th - 7.0 * ts) / 2.0,
                ts,
                fg,
                *name,
            );
        }

        let list = self.filtered();
        let (mx, my) = cursor.unwrap_or((-1.0, -1.0));
        let mut hover_item: Option<Item> = None;
        for k in 0..CAT_COLS * CAT_ROWS {
            let (x, y) = c.cell_pos(k);
            let item = list.get(self.scroll_row * CAT_COLS + k).copied();
            let hover = Creative::inside((x, y), c.slot, mx, my);
            if hover {
                hover_item = item;
            }
            self.draw_slot(
                ui,
                &l,
                x,
                y,
                item.map(|item| Stack { item, count: 1 }),
                false,
                hover,
            );
        }
        if list.is_empty() {
            let op_tab = !self.op_allowed && self.search.trim().is_empty() && self.tab == OP_TAB;
            ui.text(
                c.grid.0 + 4.0 * s,
                c.grid.1 + 6.0 * s,
                s,
                col([90, 90, 100], 1.0),
                if op_tab { OP_ONLY_TAB } else { "Aucun résultat" },
            );
        }
        // Barre de défilement.
        let (bx, by, bw, bh) = c.scrollbar;
        ui.rect(bx, by, bw, bh, col([60, 60, 66], 1.0));
        let rows = list.len().div_ceil(CAT_COLS).max(1);
        let shown = (CAT_ROWS as f32 / rows as f32).min(1.0);
        let start = self.scroll_row as f32 / rows as f32;
        ui.rect(
            bx + s,
            by + bh * start,
            bw - 2.0 * s,
            (bh * shown).max(4.0 * s),
            col([200, 200, 210], 1.0),
        );
        // Inventaire de survie, puis barre d'objets. (v295) Pendant qu'on étale une pile, ce
        // que chaque case parcourue recevra, en surbrillance (`slot_view`).
        let view = self.spread_view();
        for i in 0..COLS * ROWS {
            let (x, y) = c.storage_pos(i);
            let hover = Creative::inside((x, y), c.slot, mx, my);
            if hover {
                hover_item = self.slots[HOTBAR + i].map(|st| st.item);
            }
            let (stack, lit) = self.slot_view(HOTBAR + i, hover, view.as_ref());
            self.draw_slot(ui, &l, x, y, stack, false, lit);
        }
        for i in 0..HOTBAR {
            let (x, y) = c.hotbar_pos(i);
            let hover = Creative::inside((x, y), c.slot, mx, my);
            if hover {
                hover_item = self.slots[i].map(|st| st.item);
            }
            let (stack, lit) = self.slot_view(i, hover, view.as_ref());
            self.draw_slot(ui, &l, x, y, stack, i == self.selected, lit);
        }
        // Poubelle.
        let (tx, ty) = c.trash;
        let over_trash = Creative::inside(c.trash, c.slot, mx, my);
        ui.image(
            if over_trash {
                "gui/slot_highlight"
            } else {
                "gui/slot"
            },
            tx + s,
            ty + s,
            18.0 * s,
            18.0 * s,
            [1.0; 4],
        );
        let red = col([200, 60, 55], 1.0);
        let dark = col([120, 30, 30], 1.0);
        ui.rect(tx + 5.0 * s, ty + 6.0 * s, 10.0 * s, 1.5 * s, red); // couvercle
        ui.rect(tx + 8.5 * s, ty + 4.5 * s, 3.0 * s, 1.5 * s, red); // poignée
        ui.rect(tx + 6.0 * s, ty + 8.0 * s, 8.0 * s, 8.0 * s, red); // cuve
        for k in 0..3 {
            ui.rect(
                tx + (7.5 + k as f32 * 2.0) * s,
                ty + 9.5 * s,
                s,
                5.0 * s,
                dark,
            );
        }

        if let Some((cx, cy)) = cursor {
            if self.held.is_some() {
                if let Some(h) = self.held_view(view.as_ref()) {
                    let half = c.slot / 2.0;
                    draw_icon(ui, cx - half, cy - half, c.slot, s, h);
                }
            } else if over_trash {
                let ts = (s / 2.0).floor().max(1.0);
                let lines = [
                    "Poubelle : déposez un objet pour le détruire",
                    "Maj + clic : vider tout l'inventaire",
                ];
                let w = lines
                    .iter()
                    .map(|t| Ui::text_width(t, ts))
                    .fold(0.0, f32::max)
                    + 8.0 * ts;
                let x = (cx - w - 8.0 * s).max(0.0);
                ui.rect(x, cy, w, 24.0 * ts, col([16, 10, 22], 0.96));
                for (k, t) in lines.iter().enumerate() {
                    ui.text(
                        x + 4.0 * ts,
                        cy + 4.0 * ts + k as f32 * 10.0 * ts,
                        ts,
                        col([240, 240, 240], 1.0),
                        *t,
                    );
                }
            } else if let Some(item) = hover_item {
                self.draw_tooltip(ui, size, (cx, cy), s, item);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_slot(
        &self,
        ui: &mut Ui,
        l: &Layout,
        x: f32,
        y: f32,
        stack: Option<Stack>,
        selected: bool,
        hover: bool,
    ) {
        let s = l.s;
        let name = if hover {
            "gui/slot_highlight"
        } else {
            "gui/slot"
        };
        ui.image(name, x + s, y + s, 18.0 * s, 18.0 * s, [1.0; 4]);
        if selected {
            ui.image(
                "gui/hotbar_selected",
                x - 2.0 * s,
                y - 2.0 * s,
                24.0 * s,
                24.0 * s,
                [1.0; 4],
            );
        }
        if let Some(st) = stack {
            draw_icon(ui, x, y, l.slot, s, st);
        }
    }

    fn draw_tooltip(&self, ui: &mut Ui, size: (f32, f32), cursor: (f32, f32), s: f32, item: Item) {
        let lines = item.tooltip();
        let ts = (s / 2.0).floor().max(1.0);
        let line_h = 10.0 * ts;
        let pad = 4.0 * ts;
        // (v165) Identifiant à droite du nom, en gris (celui de /give).
        let id = item.id_text();
        let id_w = Ui::text_width(&id, ts);
        let gap = 6.0 * ts;
        let w = lines
            .iter()
            .enumerate()
            .map(|(k, (t, _))| Ui::text_width(t, ts) + if k == 0 { gap + id_w } else { 0.0 })
            .fold(0.0, f32::max)
            + 2.0 * pad;
        let h = lines.len() as f32 * line_h + 2.0 * pad;
        let mut x = cursor.0 + 12.0 * s;
        let mut y = cursor.1 - 4.0 * s;
        if x + w > size.0 {
            x = (cursor.0 - 12.0 * s - w).max(0.0);
        }
        if y + h > size.1 {
            y = size.1 - h;
        }
        let edge = item.flame().map_or([90, 60, 160], |c| shade(c, 0.8));
        ui.rect(x - ts, y - ts, w + 2.0 * ts, h + 2.0 * ts, col(edge, 0.95));
        ui.rect(x, y, w, h, col([16, 10, 22], 0.96));
        for (k, (t, c)) in lines.iter().enumerate() {
            ui.text(
                x + pad,
                y + pad + k as f32 * line_h,
                ts,
                col(*c, 1.0),
                t.clone(),
            );
        }
        if let Some((name, _)) = lines.first() {
            ui.text(
                x + pad + Ui::text_width(name, ts) + gap,
                y + pad,
                ts,
                col([120, 124, 132], 1.0),
                id,
            );
        }
    }
}

/// Icône 16 × 16 (×`s`) centrée dans un emplacement, avec le nombre d'objets.
fn draw_icon(ui: &mut Ui, x: f32, y: f32, slot: f32, s: f32, st: Stack) {
    match st.item {
        // Torche : même modèle 3D animé que posée.
        Item::Torch(chem) => ui.model(crate::hand::torch_icon(
            x + slot / 2.0,
            y + slot / 2.0,
            15.0 * s,
            chem,
        )),
        // Baguette : image en pixels.
        Item::Wand => crate::wand::icon(ui, x + slot / 2.0, y + slot / 2.0, 16.0 * s),
        // (v201) Lampe torche : son modèle en 3D, verre allumé.
        Item::Flashlight => ui.model(crate::flashlight::icon(
            x + slot / 2.0,
            y + slot / 2.0,
            15.0 * s,
        )),
        // (v388) Micro : son modèle en 3D.
        Item::Mic => ui.model(crate::mic::icon(x + slot / 2.0, y + slot / 2.0, 15.0 * s)),
        // (v216) Foudre de Zeus. (v217) Le vrai éclair, celui qu'on tient en main : il vit
        // dans sa case (chaque case à son rythme).
        Item::Zeus => ui.bolts(crate::lightning::icon(
            crate::lightning::clock() + x * 0.013 + y * 0.007,
            x + slot / 2.0,
            y + slot / 2.0,
            16.5 * s,
        )),
        // (v269) Œuf de L'Évidé : image en pixels.
        Item::Egg => crate::wand::pixel_icon(
            ui,
            x + slot / 2.0,
            y + slot / 2.0,
            16.0 * s,
            crate::evide::egg_pixels(),
        ),
        // (v281) Seau : image en pixels, son contenu vu par-dessus.
        Item::Bucket(content) => crate::wand::pixel_icon(
            ui,
            x + slot / 2.0,
            y + slot / 2.0,
            16.0 * s,
            crate::bucket::pixels(content),
        ),
        // Écran vidéo : petite télé en pixels.
        Item::Screen(n) => crate::screen::icon(ui, x + slot / 2.0, y + slot / 2.0, 16.0 * s, n),
        // (v498) Scie : image en pixels.
        Item::Saw(_) => crate::wand::pixel_icon(
            ui,
            x + slot / 2.0,
            y + slot / 2.0,
            16.0 * s,
            crate::saw::pixels().into_iter(),
        ),
        // (v498) Débris : trois petits éclats du bloc, en 3D, à sa texture.
        Item::Debris(b) => {
            for (dx, dy, k) in [(-3.0f32, 2.5f32, 8.0f32), (3.5, 3.0, 7.0), (0.0, -3.0, 6.5)] {
                ui.model(crate::hand::block_icon(
                    x + slot / 2.0 + dx * s,
                    y + slot / 2.0 + dy * s,
                    k * s,
                    b,
                ));
            }
        }
        // Barrières (invisibles) : un panneau « interdit », rouge (bleu : à fluides).
        Item::Block(b) if matches!(b.def().shape, minelib_world::registry::Shape::Invisible) => {
            let c = if b.def().key == "fluid_barrier" {
                col([60, 120, 230], 1.0)
            } else {
                col([210, 45, 40], 1.0)
            };
            let (cx, cy, r) = (x + slot / 2.0, y + slot / 2.0, 6.0 * s);
            ui.rect(cx - r, cy - r, 2.0 * r, 2.0 * s, c);
            ui.rect(cx - r, cy + r - 2.0 * s, 2.0 * r, 2.0 * s, c);
            ui.rect(cx - r, cy - r, 2.0 * s, 2.0 * r, c);
            ui.rect(cx + r - 2.0 * s, cy - r, 2.0 * s, 2.0 * r, c);
            for k in 0..6 {
                let t = k as f32 * 2.0 * s;
                ui.rect(cx - r + t, cy - r + t, 2.0 * s, 2.0 * s, c);
            }
        }
        // Tête (simple ou à skin) : la tête en 3D avec son skin.
        Item::Head(_) | Item::Block(_) if st.item.head_skin().is_some() => {
            let skin = st
                .item
                .head_skin()
                .unwrap_or(crate::heads::HeadSkin::Default);
            ui.model(crate::heads::icon(
                x + slot / 2.0,
                y + slot / 2.0,
                16.0 * s,
                &skin,
            ))
        }
        Item::Head(_) => {}
        // Bloc : vrai modèle 3D, net à toutes les résolutions.
        Item::Block(b) => ui.model(crate::hand::block_icon(
            x + slot / 2.0,
            y + slot / 2.0,
            16.0 * s,
            b,
        )),
    }
    let ts = (s / 2.0).floor().max(1.0);
    if let Item::Torch(Some(i)) = st.item {
        let c = brighten(CHEMICALS[i].rgb);
        ui.text(x + s + ts, y + s + ts, ts, col(c, 1.0), CHEMICALS[i].symbol);
    }
    // (v241) Sur la Foudre de Zeus : ses charges (0 à 10), à la place du nombre de la pile.
    let charges = match st.item {
        Item::Zeus => crate::zeus::shown(),
        _ => None,
    };
    if st.count > 1 || charges.is_some() {
        let t = charges.map_or(st.count, u32::from).to_string();
        let w = Ui::text_width(&t, ts);
        ui.text(
            x + slot - w - 2.0 * ts,
            y + slot - 9.0 * ts,
            ts,
            col([255, 255, 255], 1.0),
            t,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v416) Seuls la lampe torche, le micro et la baguette ont leur action au clic molette ;
    /// avec tout autre objet en main (l'œuf de L'Évidé, un écran, la foudre, un seau, une tête,
    /// une torche, un bloc), il copie ce qu'on vise.
    #[test]
    fn only_the_lamp_the_mic_and_the_wand_have_a_middle_click_action() {
        let all = [
            Item::Block(BlockId::STONE),
            Item::Torch(None),
            Item::Torch(Some(0)),
            Item::Wand,
            Item::Screen(0),
            Item::Screen(crate::screen::NORMAL),
            Item::Head(0),
            Item::Flashlight,
            Item::Zeus,
            Item::Egg,
            Item::Bucket(None),
            Item::Bucket(Some(Fluid::Water)),
            Item::Bucket(Some(Fluid::Lava)),
            Item::Mic,
        ];
        let with: Vec<Item> = all.into_iter().filter(|i| i.has_pick_action()).collect();
        assert_eq!(with, [Item::Wand, Item::Flashlight, Item::Mic]);
    }

    /// (v388) Le micro et le haut-parleur sont dans l'inventaire créatif (« j'ai pas leurs
    /// items en créatif », 29 novembre) : le micro avec les objets, le haut-parleur dans les
    /// blocs utiles.
    #[test]
    fn the_mic_and_the_speaker_are_in_the_creative_inventory() {
        let cat = catalogue();
        assert!(cat.iter().any(|(it, tab)| *it == Item::Mic && *tab == 6));
        let sp = minelib_world::registry::registry().by_key("speaker").unwrap();
        assert!(cat.iter().any(|(it, tab)| *it == Item::Block(sp) && *tab == 4));
    }

    #[test]
    fn starter_has_all_torches_and_fits() {
        let inv = Inventory::starter();
        let items: Vec<Item> = inv.slots.iter().flatten().map(|s| s.item).collect();
        assert!(items.contains(&Item::Torch(None)));
        for i in 0..CHEMICALS.len() {
            assert!(
                items.contains(&Item::Torch(Some(i))),
                "torche {i} manquante"
            );
        }
        assert!(items.len() <= SLOTS);
    }

    /// (v518) Au doigt : la pile prise en entier, le doigt resté posé en laisse la moitié dans
    /// sa case (comme le clic droit) ; pas si on a déjà fait autre chose, ni pour un seul objet.
    #[test]
    fn au_doigt_rester_pose_laisse_la_moitie() {
        let mut inv = Inventory::empty();
        let stone = Item::Block(BlockId::STONE);
        inv.slots[2] = Some(Stack {
            item: stone,
            count: 9,
        });
        inv.press_slot(2, false, None);
        assert_eq!(inv.held.map(|h| h.count), Some(9));
        assert!(inv.half_back());
        assert_eq!(inv.held.map(|h| h.count), Some(5));
        assert_eq!(inv.slots[2].map(|s| s.count), Some(4));
        assert!(!inv.half_back(), "une fois");
        // Un seul objet : rien.
        let mut inv = Inventory::empty();
        inv.slots[0] = Some(Stack {
            item: stone,
            count: 1,
        });
        inv.press_slot(0, false, None);
        assert!(!inv.half_back());
        assert_eq!(inv.held.map(|h| h.count), Some(1));
        // La case remplie depuis (un autre clic) : rien.
        let mut inv = Inventory::empty();
        inv.slots[0] = Some(Stack {
            item: stone,
            count: 6,
        });
        inv.press_slot(0, false, None);
        inv.slots[0] = Some(Stack {
            item: stone,
            count: 1,
        });
        assert!(!inv.half_back());
    }

    #[test]
    fn shift_click_moves_between_hotbar_and_storage() {
        let mut inv = Inventory::empty();
        let stone = Item::Block(BlockId::STONE);
        inv.slots[2] = Some(Stack {
            item: stone,
            count: 10,
        });
        inv.slots[HOTBAR + 3] = Some(Stack {
            item: stone,
            count: 60,
        });
        // Barre → inventaire : d'abord la pile de pierre (4 places), le reste en case libre.
        inv.quick_move(2);
        assert!(inv.slots[2].is_none());
        assert_eq!(inv.slots[HOTBAR + 3].unwrap().count, 64);
        assert_eq!(inv.slots[HOTBAR].unwrap().count, 6);
        // Inventaire → barre : première case libre de la barre.
        inv.quick_move(HOTBAR + 3);
        assert!(inv.slots[HOTBAR + 3].is_none());
        assert_eq!(inv.slots[0].unwrap().count, 64);
    }

    #[test]
    fn add_take_and_merge() {
        let mut inv = Inventory::empty();
        assert_eq!(inv.add(Item::Block(BlockId::STONE), 70), 0);
        assert_eq!(inv.slots[0].unwrap().count, 64);
        assert_eq!(inv.slots[1].unwrap().count, 6);
        assert_eq!(inv.take_selected(), Some(Item::Block(BlockId::STONE)));
        assert_eq!(inv.slots[0].unwrap().count, 63);
    }

    #[test]
    fn click_moves_stacks() {
        let mut inv = Inventory::starter();
        inv.open = true;
        let size = (1280.0, 720.0);
        let l = Layout::new(size.0, size.1);
        let center = |i: usize| {
            let (x, y) = l.slot_pos(i, true);
            (x + l.slot / 2.0, y + l.slot / 2.0)
        };
        let first = inv.slots[0];
        let empty = (0..SLOTS).rev().find(|&i| inv.slots[i].is_none()).unwrap();
        inv.click(size, center(0), false, false);
        assert!(inv.slots[0].is_none());
        inv.click(size, center(empty), false, false);
        assert_eq!(inv.slots[empty], first);
        // Clic droit : prend la moitié.
        inv.click(size, center(empty), true, false);
        assert_eq!(inv.slots[empty].unwrap().count, 32);
        inv.close();
        let total: u32 = inv
            .slots
            .iter()
            .flatten()
            .filter(|s| s.item == first.unwrap().item)
            .map(|s| s.count)
            .sum();
        assert_eq!(total, 64);
    }

    /// (v241) La Foudre de Zeus, objet légendaire : le catalogue en donne un seul exemplaire,
    /// une seule fois par carte ; une carte d'avant qui en a des piles n'en garde qu'une.
    /// (v247) Supprimée dans le menu créatif (catalogue, poubelle, Maj + clic), elle y
    /// retourne, et peut y être reprise.
    #[test]
    fn the_legendary_bolt_is_taken_once_and_goes_back_to_the_menu() {
        let mut inv = Inventory::empty();
        inv.creative = true;
        inv.open = true;
        inv.legend = true;
        inv.legend_free = true;
        inv.search_input("foudre de zeus", false, 0.0);
        assert_eq!(inv.filtered(), vec![Item::Zeus]);
        let size = (1280.0, 720.0);
        let c = Creative::new(size.0, size.1);
        let mid = |p: (f32, f32)| (p.0 + c.slot / 2.0, p.1 + c.slot / 2.0);
        // Pris : un seul, et le catalogue le sait.
        inv.click(size, mid(c.cell_pos(0)), false, false);
        assert_eq!(inv.held, Some(Stack { item: Item::Zeus, count: 1 }));
        assert!(inv.legend_took && !inv.legend_free && inv.has_zeus());
        // (v247) Relâché sur le catalogue ou sur la poubelle : il retourne au menu, d'où on le
        // reprend.
        for back in [mid(c.cell_pos(0)), mid(c.cell_pos(30)), mid(c.trash)] {
            inv.legend_took = false;
            inv.click(size, back, false, false);
            assert!(inv.held.is_none() && inv.legend_free && !inv.has_zeus());
            assert!(std::mem::take(&mut inv.legend_returned));
            inv.click(size, mid(c.cell_pos(0)), false, false);
            assert_eq!(inv.held, Some(Stack { item: Item::Zeus, count: 1 }));
            assert!(inv.legend_took && !inv.legend_free);
        }
        // Posé dans la barre ; un second ne se prend pas, même avec Maj.
        inv.click(size, mid(c.hotbar_pos(3)), false, false);
        assert!(inv.held.is_none() && inv.slots[3].is_some());
        for shift in [false, true] {
            inv.click(size, mid(c.cell_pos(0)), false, shift);
            assert!(inv.held.is_none() && inv.notice.take() == Some(LEGEND_GONE));
        }
        let zeus = |inv: &Inventory| {
            inv.slots.iter().flatten().filter(|s| s.item == Item::Zeus).map(|s| s.count).sum::<u32>()
        };
        assert_eq!(zeus(&inv), 1);
        // (v247) Maj + clic sur sa case : supprimé, il retourne au menu ; repris et reposé,
        // Maj + clic sur la poubelle (tout vider) : de même.
        inv.click(size, mid(c.hotbar_pos(3)), false, true);
        assert!(inv.slots[3].is_none() && inv.legend_free && zeus(&inv) == 0);
        assert!(std::mem::take(&mut inv.legend_returned));
        inv.click(size, mid(c.cell_pos(0)), false, false);
        inv.click(size, mid(c.hotbar_pos(3)), false, false);
        inv.legend_free = false;
        inv.slots[5] = Some(Stack { item: Item::Wand, count: 1 });
        inv.click(size, mid(c.trash), false, true);
        assert!(inv.slots[5].is_none() && zeus(&inv) == 0 && inv.legend_free);
        assert!(std::mem::take(&mut inv.legend_returned));
        inv.click(size, mid(c.cell_pos(0)), false, false);
        inv.click(size, mid(c.hotbar_pos(3)), false, false);
        inv.legend_free = false;
        assert_eq!(zeus(&inv), 1);
        // Maj + clic dans le catalogue, barre pleine : un autre objet ne prend pas sa place.
        inv.search.clear();
        inv.search_input("baguette", false, 0.0);
        inv.selected = 3;
        for i in 0..HOTBAR {
            if i != 3 {
                inv.slots[i] = Some(Stack { item: Item::Flashlight, count: 1 });
            }
        }
        inv.click(size, mid(c.cell_pos(0)), false, true);
        assert_eq!(zeus(&inv), 1);
        assert_eq!(inv.slots[3].map(|s| s.item), Some(Item::Zeus));
        // Fermer l'inventaire plein avec lui au bout du curseur : il n'est pas perdu.
        for slot in inv.slots.iter_mut() {
            *slot = Some(Stack { item: Item::Flashlight, count: MAX_STACK });
        }
        inv.held = Some(Stack { item: Item::Zeus, count: 1 });
        inv.close();
        assert_eq!(zeus(&inv), 1);
        // Carte d'avant : des piles de 64. Il n'en reste qu'une, d'un seul éclair ; ou aucune
        // si celui de la carte est déjà ailleurs.
        let mut old = Inventory::empty();
        old.slots[0] = Some(Stack { item: Item::Zeus, count: 64 });
        old.slots[7] = Some(Stack { item: Item::Zeus, count: 3 });
        assert!(old.keep_one_zeus(true) && zeus(&old) == 1 && old.slots[7].is_none());
        assert!(!old.keep_one_zeus(false) && zeus(&old) == 0);
        assert!(!Inventory::empty().keep_one_zeus(true));
        // Sur un serveur de construction (règles pas encore tenues par le relais) : comme
        // avant.
        let mut net = Inventory::empty();
        net.creative = true;
        net.open = true;
        net.search_input("foudre de zeus", false, 0.0);
        net.click(size, mid(c.cell_pos(0)), true, false);
        assert_eq!(net.held.map(|h| h.count), Some(MAX_STACK));
        assert!(!net.legend_took);
    }

    #[test]
    fn creative_catalogue_search_and_trash() {
        let cat: Vec<Item> = catalogue().iter().map(|(i, _)| *i).collect();
        // Toutes les torches, et une seule entrée par famille (pas 8 escaliers par matériau).
        assert!(cat.contains(&Item::Torch(None)));
        // Tous les blocs, barrières comprises ; chaque matériau suivi de ses escaliers et
        // dalles ; les couleurs dans l'ordre (blanc, gris clair, gris, noir…).
        let reg = minelib_world::registry::registry();
        let at = |k: &str| {
            let b = reg.by_key(k).unwrap();
            cat.iter()
                .position(|i| *i == Item::Block(b))
                .unwrap_or(usize::MAX)
        };
        assert!(at("barrier") < cat.len() && at("fluid_barrier") < cat.len());
        let slab = cat
            .iter()
            .position(|i| matches!(i, Item::Block(b) if b.def().key.starts_with("slab:planks_oak")))
            .unwrap();
        assert!(
            at("planks_oak") < slab && slab < at("planks_oak") + 4,
            "dalle près des planches"
        );
        assert!(at("wool_white") < at("wool_silver") && at("wool_silver") < at("wool_black"));
        assert!(at("wool_pink") < at("carpet_white"), "laine, puis tapis");
        let mut inv = Inventory::empty();
        inv.tab = 2;
        assert!(inv
            .filtered()
            .iter()
            .all(|i| matches!(i, Item::Block(b) if b.def().key.contains('_') || b.def().key == "glass" || b.def().key == "pane")));
        inv.tab = 0;
        let stairs = cat
            .iter()
            .filter(|i| matches!(i, Item::Block(b) if b.def().key.starts_with("stairs:planks_oak")))
            .count();
        assert_eq!(stairs, 1);
        // (v281) Ni dalle ni escalier de TNT, d'eau, de lave, de minerai, de feuilles…
        let shaped = |m: &str| {
            cat.iter().any(|i| {
                matches!(i, Item::Block(b) if b.def().key.starts_with(&format!("slab:{m}:"))
                    || b.def().key.starts_with(&format!("stairs:{m}:")))
            })
        };
        for m in ["tnt", "water", "lava", "iron_ore", "leaves_oak", "shulker_red", "furnace"] {
            assert!(!shaped(m), "{m}");
        }
        for m in ["stone", "planks_oak", "glass", "wool_red", "cut_copper"] {
            assert!(shaped(m), "{m}");
        }
        assert!(!cat
            .iter()
            .any(|i| matches!(i, Item::Block(b) if b.def().key.starts_with("wall_torch"))));
        let mut inv = Inventory::empty();
        inv.creative = true;
        inv.open = true;
        inv.search_input("escalier", false, 0.0);
        assert!(!inv.filtered().is_empty());
        assert!(inv
            .filtered()
            .iter()
            .all(|i| fold(&i.name()).contains("escalier")));
        inv.search.clear();
        inv.search_input("ESCALIER planche", false, 0.0);
        inv.search.clear();
        // Prendre une pile dans le catalogue, la poser dans la barre, puis la jeter. (v247)
        // Clic gauche : un seul ; clic droit : la pile ; un objet tenu relâché sur une case
        // vide du catalogue disparaît aussi.
        let size = (1280.0, 720.0);
        let c = Creative::new(size.0, size.1);
        let mid = |p: (f32, f32)| (p.0 + c.slot / 2.0, p.1 + c.slot / 2.0);
        inv.search_input("zzzzqqq introuvable", false, 0.0);
        assert!(inv.filtered().is_empty());
        inv.held = Some(Stack { item: Item::Wand, count: 1 });
        inv.click(size, mid(c.cell_pos(0)), false, false);
        assert!(inv.held.is_none());
        inv.search.clear();
        inv.click(size, mid(c.cell_pos(0)), false, false);
        assert_eq!(inv.held.map(|h| h.count), Some(1));
        inv.click(size, mid(c.cell_pos(0)), true, false);
        assert!(inv.held.is_none());
        inv.click(size, mid(c.cell_pos(0)), true, false);
        assert_eq!(inv.held.map(|h| h.count), Some(MAX_STACK));
        inv.click(size, mid(c.hotbar_pos(3)), false, false);
        assert!(inv.slots[3].is_some() && inv.held.is_none());
        inv.click(size, mid(c.hotbar_pos(3)), false, false);
        inv.click(size, mid(c.trash), false, false);
        assert!(inv.held.is_none() && inv.slots[3].is_none());
        // Barre de défilement : glisser jusqu'en bas affiche la fin de la liste.
        let (bx, by, bw, bh) = c.scrollbar;
        inv.pointer(size, Some((bx + bw / 2.0, by + 2.0)), true, true, false);
        assert_eq!(inv.scroll_row, 0);
        inv.pointer(size, Some((bx + bw / 2.0, by + bh)), false, true, false);
        let rows = inv.filtered().len().div_ceil(CAT_COLS);
        assert_eq!(inv.scroll_row, rows - CAT_ROWS);
        inv.pointer(size, Some((0.0, 0.0)), false, false, false);
        assert!(!inv.dragging);
        // Maj + clic sur une case de la barre : l'objet est supprimé (les autres restent).
        inv.click(size, mid(c.cell_pos(0)), false, true);
        inv.click(size, mid(c.cell_pos(1)), false, true);
        let before = inv.slots.iter().filter(|s| s.is_some()).count();
        assert_eq!(before, 2);
        let first = (0..HOTBAR).find(|&i| inv.slots[i].is_some()).unwrap();
        inv.click(size, mid(c.hotbar_pos(first)), false, true);
        assert!(inv.slots[first].is_none() && inv.held.is_none());
        assert_eq!(inv.slots.iter().filter(|s| s.is_some()).count(), 1);
        // Maj + clic sur la poubelle : tout vider.
        inv.click(size, mid(c.cell_pos(1)), false, true);
        assert!(inv.slots.iter().any(|s| s.is_some()));
        inv.click(size, mid(c.trash), false, true);
        assert!(inv.slots.iter().all(|s| s.is_none()));
    }

    /// (v247) « Glisser en maintenant le clic sur plusieurs cases répartit les objets » (clic
    /// gauche : à parts égales, le reste en main ; clic droit : un par case) ; « double-clic :
    /// la pile se complète, de droite à gauche, en commençant par le bas » (la barre, puis le
    /// sac de bas en haut).
    #[test]
    fn a_held_stack_spreads_over_dragged_slots_and_a_double_click_fills_it() {
        let mut inv = Inventory::empty();
        inv.open = true;
        let size = (1280.0, 720.0);
        let l = Layout::new(size.0, size.1);
        let at = |i: usize| {
            let (x, y) = l.slot_pos(i, true);
            (x + l.slot / 2.0, y + l.slot / 2.0)
        };
        let stone = Item::Block(minelib_world::BlockId::STONE);
        let counts = |inv: &Inventory, a: &[usize]| -> Vec<u32> {
            a.iter().map(|&i| inv.slots[i].map_or(0, |s| s.count)).collect()
        };
        inv.held = Some(Stack { item: stone, count: 10 });
        // L'appui pose la pile, comme un clic...
        inv.click(size, at(10), false, false);
        assert_eq!(counts(&inv, &[10]), vec![10]);
        // ... glissée sur deux autres cases, bouton tenu, elle est reprise et répartie.
        inv.pointer(size, Some(at(11)), false, true, false);
        inv.pointer(size, Some(at(12)), false, true, false);
        inv.pointer(size, Some(at(12)), false, false, false);
        assert_eq!(counts(&inv, &[10, 11, 12]), vec![3, 3, 3]);
        assert_eq!(inv.held.map(|h| h.count), Some(1));
        // Clic droit glissé : une par case.
        inv.held = Some(Stack { item: stone, count: 5 });
        inv.click(size, at(13), true, false);
        inv.pointer(size, Some(at(14)), false, false, true);
        inv.pointer(size, Some(at(15)), false, false, true);
        inv.pointer(size, Some(at(15)), false, false, false);
        assert_eq!(counts(&inv, &[13, 14, 15]), vec![1, 1, 1]);
        assert_eq!(inv.held.map(|h| h.count), Some(2));
        inv.held = None;
        // Un simple clic sans glisser : la pile posée là, rien d'autre.
        inv.held = Some(Stack { item: stone, count: 4 });
        inv.click(size, at(20), false, false);
        inv.pointer(size, Some(at(20)), false, false, false);
        assert!(inv.held.is_none() && counts(&inv, &[20]) == vec![4]);
        // Double-clic : la pile prise en 10 (3) se complète jusqu'à 64, la barre d'abord, de
        // droite à gauche.
        inv.slots[9] = Some(Stack { item: stone, count: 60 });
        inv.slots[0] = Some(Stack { item: stone, count: 5 });
        inv.update(1.0);
        inv.click(size, at(10), false, false);
        assert_eq!(inv.held.map(|h| h.count), Some(3));
        inv.update(0.1);
        inv.click(size, at(10), false, false);
        assert_eq!(inv.held.map(|h| h.count), Some(64));
        assert_eq!(counts(&inv, &[9, 0, 11, 20]), vec![0, 4, 3, 4]);
    }

    /// (v295) « Une prévisualisation quand on étale les objets dans l'inventaire, et les cases
    /// sur lesquelles on passe, qui ont des objets de cette prévisualisation, en vert comme
    /// quand on passe la souris sur un objet » : pendant qu'on glisse, chaque case parcourue
    /// montre ce qu'elle aura, en surbrillance, le curseur ce qui restera en main ; au
    /// relâcher, c'est exactement ce qui est posé. Dans l'inventaire comme dans l'écran
    /// créatif.
    #[test]
    fn spreading_previews_each_slot_in_green_and_drops_exactly_that() {
        let stone = Item::Block(minelib_world::BlockId::STONE);
        let size = (1280.0, 720.0);
        let l = Layout::new(size.0, size.1);
        let at = |i: usize| {
            let (x, y) = l.slot_pos(i, true);
            (x + l.slot / 2.0, y + l.slot / 2.0)
        };
        let st = |count| Some(Stack { item: stone, count });
        let mut inv = Inventory::empty();
        inv.open = true;
        inv.slots[12] = st(62);
        inv.held = st(64);
        inv.click(size, at(10), false, false);
        // Une seule case : la pose du clic, pas d'aperçu.
        assert!(inv.spread_view().is_none());
        inv.pointer(size, Some(at(11)), false, true, false);
        inv.pointer(size, Some(at(12)), false, true, false);
        inv.pointer(size, Some(at(13)), false, true, false);
        let view = inv.spread_view().expect("aperçu pendant qu'on glisse");
        // 64 en 4 : 16 par case, mais la case 12 n'a la place que pour 2.
        let counts: Vec<(usize, u32)> = view.0.iter().map(|(k, s)| (*k, s.count)).collect();
        assert_eq!(counts, vec![(10, 16), (11, 16), (12, 64), (13, 16)]);
        assert!(view.0.iter().all(|(_, s)| s.item == stone));
        assert_eq!(view.1, st(14));
        for (k, s) in &view.0 {
            assert_eq!(inv.slot_view(*k, false, Some(&view)), (Some(*s), true));
        }
        assert_eq!(inv.slot_view(14, false, Some(&view)), (None, false));
        assert_eq!(inv.slot_view(14, true, Some(&view)), (None, true), "sous la souris");
        assert_eq!(inv.held_view(Some(&view)), st(14));
        // Rien n'est encore posé : relâché, c'est l'aperçu.
        assert_eq!(inv.slots[11], None);
        let mut ui = Ui::default();
        inv.draw(&mut ui, size, Some(at(13)));
        inv.pointer(size, Some(at(13)), false, false, false);
        for (k, s) in &view.0 {
            assert_eq!(inv.slots[*k], Some(*s));
        }
        assert_eq!(inv.held, view.1);
        assert!(inv.spread_view().is_none());
        // Clic droit glissé : une par case, le reste en main ; tout posé : rien au curseur.
        let mut inv = Inventory::empty();
        inv.open = true;
        inv.held = st(3);
        inv.click(size, at(0), true, false);
        inv.pointer(size, Some(at(1)), false, false, true);
        inv.pointer(size, Some(at(2)), false, false, true);
        let view = inv.spread_view().unwrap();
        assert_eq!(view.0.iter().map(|p| p.1.count).collect::<Vec<_>>(), vec![1, 1, 1]);
        assert_eq!(inv.held_view(Some(&view)), None);
        // L'écran créatif montre le même aperçu.
        inv.creative = true;
        let mut ui = Ui::default();
        inv.draw(&mut ui, size, Some(at(2)));
        inv.pointer(size, Some(at(2)), false, false, false);
        assert_eq!(inv.slots[..3], [st(1), st(1), st(1)]);
        assert_eq!(inv.held, None);
    }

    /// (v295) « Clic molette sur un objet en créatif donne une pile de ce même objet » : du
    /// catalogue ou d'une case de son inventaire, sans rien y retirer ; seulement la main vide,
    /// en créatif, et jamais une seconde Foudre de Zeus.
    #[test]
    fn a_middle_click_in_creative_gives_a_stack_of_the_item() {
        let size = (1280.0, 720.0);
        let c = Creative::new(size.0, size.1);
        let mid = |p: (f32, f32)| (p.0 + c.slot / 2.0, p.1 + c.slot / 2.0);
        let mut inv = Inventory::empty();
        inv.open = true;
        inv.creative = true;
        inv.legend = true;
        let first = inv.filtered()[0];
        inv.middle_click(size, mid(c.cell_pos(0)));
        assert_eq!(inv.held, Some(Stack { item: first, count: MAX_STACK }));
        // Déjà quelque chose en main : rien.
        inv.held = Some(Stack { item: Item::Wand, count: 1 });
        inv.middle_click(size, mid(c.cell_pos(0)));
        assert_eq!(inv.held, Some(Stack { item: Item::Wand, count: 1 }));
        // D'une case de la barre ou du sac : une pile de plus, la case garde la sienne.
        inv.held = None;
        inv.slots[3] = Some(Stack { item: first, count: 5 });
        inv.middle_click(size, mid(c.hotbar_pos(3)));
        assert_eq!(inv.held, Some(Stack { item: first, count: MAX_STACK }));
        assert_eq!(inv.slots[3], Some(Stack { item: first, count: 5 }));
        inv.held = None;
        inv.slots[HOTBAR + 7] = Some(Stack { item: Item::Flashlight, count: 1 });
        inv.middle_click(size, mid(c.storage_pos(7)));
        assert_eq!(inv.held, Some(Stack { item: Item::Flashlight, count: MAX_STACK }));
        // Jamais une seconde Foudre de Zeus.
        inv.held = None;
        inv.slots[4] = Some(Stack { item: Item::Zeus, count: 1 });
        inv.middle_click(size, mid(c.hotbar_pos(4)));
        assert_eq!(inv.held, None);
        // Case vide : rien.
        inv.middle_click(size, mid(c.hotbar_pos(9)));
        assert_eq!(inv.held, None);
        // Hors du créatif : rien.
        inv.creative = false;
        inv.middle_click(size, mid(c.hotbar_pos(3)));
        assert_eq!(inv.held, None);
    }

    /// (v247) Le nom d'un objet a la même couleur dans son info-bulle et au-dessus de la
    /// barre (`name_color`, pris aux deux endroits) : la Foudre de Zeus en bleu clair, les
    /// torches à la couleur de leur flamme.
    #[test]
    fn item_names_have_one_color_everywhere() {
        for &(item, _) in catalogue() {
            assert_eq!(item.tooltip()[0], (item.name(), item.name_color()), "{}", item.name());
        }
        assert_eq!(Item::Zeus.name_color(), [170, 205, 255]);
        assert!(catalogue()
            .iter()
            .any(|(i, _)| matches!(i, Item::Torch(Some(_))) && i.name_color() != [240, 240, 240]));
    }

    #[test]
    fn torch_tooltip_mentions_salt_and_duration() {
        let li = CHEMICALS.iter().position(|c| c.symbol == "Li").unwrap();
        let t = Item::Torch(Some(li)).tooltip();
        let all: String = t
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(" | ");
        assert!(all.contains("5 g de chlorure de lithium (LiCl)"), "{all}");
        assert!(all.contains("min"), "{all}");
        assert_eq!(Item::Torch(Some(li)).name(), "Torche au lithium (LiCl)");
        let ind = CHEMICALS.iter().position(|c| c.symbol == "In").unwrap();
        assert_eq!(Item::Torch(Some(ind)).name(), "Torche à l'indium (InCl3)");
    }

    /// (v445) « Le wand devrait être dans opérateur en créatif et pas utilisable ni
    /// récupérable pour un non-OP ; les items OP doivent être supprimés de l'inventaire si on
    /// est déop, quoi qu'il arrive » : les objets OP sont ceux de l'onglet « Opér. », la
    /// baguette comprise ; sans le droit, le catalogue ne les montre ni ne les trouve, le clic
    /// molette ne les copie pas, et la purge les retire de partout (barre, sac, pile tenue).
    #[test]
    fn op_items_live_in_the_op_tab_and_leave_a_non_op_inventory() {
        let reg = minelib_world::registry::registry();
        let key = |k: &str| Item::Block(reg.by_key(k).unwrap());
        let op = [Item::Wand, key("barrier"), key("fluid_barrier"), key("command_block")];
        for it in op {
            assert!(it.op_only(), "{it:?}");
            assert!(catalogue().iter().any(|(c, t)| *c == it && *t == OP_TAB), "{it:?}");
        }
        for it in [Item::Flashlight, Item::Zeus, Item::Egg, Item::Mic, key("stone"), Item::Screen(1)] {
            assert!(!it.op_only(), "{it:?}");
        }
        // Tout objet de l'onglet « Opér. » est réservé aux OP, et seulement eux.
        for (it, t) in catalogue() {
            assert_eq!(it.op_only(), *t == OP_TAB, "{it:?}");
        }
        let mut inv = Inventory::empty();
        inv.open = true;
        inv.creative = true;
        inv.tab = OP_TAB;
        assert_eq!(inv.filtered().len(), 4);
        inv.op_allowed = false;
        assert!(inv.filtered().is_empty(), "l'onglet « Opér. » est vide");
        inv.tab = 0;
        assert!(inv.filtered().iter().all(|it| !it.op_only()));
        inv.search_input("baguette", false, 0.0);
        assert!(inv.filtered().is_empty(), "la recherche ne la trouve pas");
        inv.search.clear();
        // Clic molette sur une case de la barre : pas de copie d'un objet OP.
        let size = (1280.0, 720.0);
        let c = Creative::new(size.0, size.1);
        let mid = |p: (f32, f32)| (p.0 + c.slot / 2.0, p.1 + c.slot / 2.0);
        inv.slots[2] = Some(Stack { item: key("command_block"), count: 3 });
        inv.middle_click(size, mid(c.hotbar_pos(2)));
        assert!(inv.held.is_none());
        // La purge : barre, sac et pile tenue ; le reste ne bouge pas.
        inv.slots[0] = Some(Stack { item: Item::Wand, count: 1 });
        inv.slots[1] = Some(Stack { item: key("stone"), count: 10 });
        inv.slots[HOTBAR + 4] = Some(Stack { item: key("barrier"), count: 64 });
        inv.held = Some(Stack { item: key("fluid_barrier"), count: 2 });
        assert_eq!(inv.purge_op_items(), 1 + 3 + 64 + 2);
        assert!(inv.slots[0].is_none() && inv.slots[2].is_none() && inv.slots[HOTBAR + 4].is_none());
        assert!(inv.held.is_none());
        assert_eq!(inv.slots[1], Some(Stack { item: key("stone"), count: 10 }));
        assert_eq!(inv.purge_op_items(), 0);
    }
}
