//! Registre des blocs : forme, textures, propriétés physiques et lumière de chaque bloc.
//!
//! Les identifiants sont **stables** (ils sont enregistrés dans les sauvegardes) : le
//! registre est construit toujours dans le même ordre, les 32 premiers identifiants sont
//! les blocs de base de Minelib, puis viennent les familles (couleurs, bois, pierres,
//! dalles, escaliers, clôtures…). Ne jamais réordonner : seulement ajouter à la fin.
//!
//! Les textures sont désignées par leur nom dans `textures/blocks/` du pack, ou générées
//! (couleur unie légèrement bruitée, texture teintée) quand le pack n'en a pas.

use std::collections::HashMap;
use std::sync::OnceLock;

use crate::BlockId;

/// Source d'une couche de texture.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum TexSrc {
    /// `textures/blocks/<nom>.png` du pack.
    Pack(&'static str),
    /// Couleur unie (sRGB) avec un léger grain.
    Flat([u8; 3]),
    /// Texture du pack multipliée par une couleur (feuillage, lianes…).
    Tint(&'static str, [u8; 3]),
    /// Moitié d'une bannière de deux blocs taillée dans une texture du pack (`true` : moitié
    /// du bas) : le bord foncé n'entoure que le rectangle entier, pas la jointure.
    Banner(&'static str, bool),
    /// Verre : texture `glass` du pack teintée (blanc = incolore), sans les bords indiqués
    /// par le masque pour se raccorder aux voisins (1 haut, 2 droite, 4 bas, 8 gauche, dans
    /// le repère de la texture).
    Glass([u8; 3], u8),
    /// (v165) Image d'un objet (pas un bloc) du pack : `textures/items/<nom>.png` ou
    /// `textures/item/<nom>.png` (objets montrés dans les cadres des cartes). Absente :
    /// transparente (rien n'est dessiné).
    Item(&'static str),
    /// (v179) Texture d'un bloc récent : `<nom>` du pack (ou du pack par défaut) s'il l'a,
    /// sinon la source de repli (texture proche teintée, couleur…).
    Or(&'static str, Box<TexSrc>),
    /// (v376) Treillis de la poutre de scène, dessiné par le jeu (pas d'image dans le pack) :
    /// des tubes d'aluminium, du vide entre eux (`truss_pixel`).
    Truss,
    /// (v387) Le même treillis peint en noir (« une version noire à 90 % ») : la poutre de
    /// scène noire.
    BlackTruss,
    /// (v388) Le haut-parleur, dessiné par le jeu : 0 dessus et dessous (le caisson), 1 côtés
    /// (la grille, le boomer et le tweeter).
    Speaker(u8),
    /// (v377) Carter d'une machine de soirée, dessiné par le jeu : la sorte de machine
    /// (`MachineKind` : 0 lyre, 1 laser, 2 stroboscope) et la face (0 dessus, 1 côtés,
    /// 2 dessous). C'est l'image du bloc tenu en main et dans l'inventaire ; posée, la machine
    /// est dessinée en volume par le jeu (`machines.rs`).
    Machine(u8, u8),
}

/// (v376) Le treillis de la poutre de scène, pixel par pixel (16 × 16) : `None` pour le vide,
/// sinon la clarté du tube (0 sombre … 2 clair). Les membrures sont aux pixels 4 et 11, dans
/// les deux sens (le poteau d'un muret montre les colonnes 4 à 11 de l'image, sa poutre
/// couchée les rangées 4 à 11) ; entre elles, deux diagonales qui se croisent ; l'image est
/// la même tournée d'un quart de tour : une seule texture pour la poutre debout et couchée.
pub fn truss_pixel(x: usize, y: usize) -> Option<u8> {
    let (x, y) = (x % 16, y % 16);
    let chord = |v: usize| v == 4 || v == 11;
    if chord(x) || chord(y) {
        // Un tube rond : clair d'un côté (la membrure du pixel 4), moins de l'autre.
        return Some(if x == 4 || y == 4 { 2 } else { 1 });
    }
    // Les diagonales : une croix par carré de 8 pixels entre deux membrures.
    let (u, v) = ((x + 4) % 8, (y + 4) % 8);
    (u == v || u + v == 7).then_some(0)
}

/// (v165) Objets (pas des blocs) que les cadres des cartes peuvent montrer avec l'image du
/// pack (nom de Minecraft).
pub const FRAME_ITEMS: &[&str] = &[
    "stick",
    "glass_bottle",
    "potion",
    "honey_bottle",
    "experience_bottle",
    "bread",
    "apple",
    "carrot",
    "potato",
    "baked_potato",
    "beetroot",
    "melon_slice",
    "cookie",
    "pumpkin_pie",
    "cake",
    "egg",
    "sugar",
    "wheat",
    "dried_kelp",
    "cocoa_beans",
    "sweet_berries",
    "glow_berries",
    "bone",
    "bowl",
    "paper",
    "book",
    "writable_book",
    "written_book",
    "enchanted_book",
    "map",
    "filled_map",
    "clock",
    "compass",
    "arrow",
    "bow",
    "feather",
    "string",
    "leather",
    "flint",
    "coal",
    "charcoal",
    "iron_ingot",
    "gold_ingot",
    "copper_ingot",
    "diamond",
    "emerald",
    "redstone",
    "gunpowder",
    "blaze_rod",
    "breeze_rod",
    "ender_pearl",
    "bucket",
    "water_bucket",
    "lava_bucket",
    "milk_bucket",
    "shears",
    "flint_and_steel",
    "fishing_rod",
    "spyglass",
    "name_tag",
    "lead",
    "saddle",
    "mace",
    "wooden_sword",
    "stone_sword",
    "iron_sword",
    "golden_sword",
    "diamond_sword",
    "iron_axe",
    "iron_pickaxe",
    "iron_shovel",
    "iron_hoe",
    "iron_helmet",
    "iron_chestplate",
    "leather_helmet",
    "golden_apple",
    "nautilus_shell",
    "heart_of_the_sea",
    "skull_banner_pattern",
    "globe_banner_pattern",
    "item_frame",
    "glow_item_frame",
    "painting",
    "brush",
    "firework_rocket",
    "music_disc_cat",
    "totem_of_undying",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PostKind {
    Fence,
    Wall,
    Pane,
}

/// Forme d'un bloc. Dimensions en seizièmes de bloc.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    Air,
    /// Invisible mais solide (barrière).
    Invisible,
    Cube,
    Torch,
    /// Torche contre un mur, penchée ; le mur est du côté `0` +X, `1` −X, `4` +Z, `5` −Z.
    WallTorch(u8),
    /// Plaque contre une face : `side` = 0 +X, 1 −X, 2 +Y (plafond), 3 −Y (sol), 4 +Z, 5 −Z.
    Panel {
        side: u8,
        thick: u8,
        y0: u8,
        y1: u8,
    },
    /// Escalier : demi-dalle + marche du côté `dir` (0 +X, 1 −X, 2 +Z, 3 −Z) ; `top` = retourné.
    Stairs {
        dir: u8,
        top: bool,
    },
    /// Poteau qui se relie aux voisins (clôture, muret, vitre/barreaux).
    Post(PostKind),
    Box {
        min: [u8; 3],
        max: [u8; 3],
    },
    /// Deux plans en croix (plantes).
    Cross,
    /// Eau ou lave qui coule : cube dont le dessus est à `h` seizièmes (16 si le même
    /// fluide est au-dessus, voir le maillage).
    Fluid(u8),
}

#[derive(Clone, Debug)]
pub struct BlockDef {
    /// Clé unique (`stone`, `slab:planks_oak:top`…).
    pub key: String,
    /// Nom affiché.
    pub name: String,
    pub shape: Shape,
    /// Couches de texture : dessus, côtés, dessous.
    pub tex: [u16; 3],
    /// Cube plein et opaque : cache ses voisins et arrête la lumière.
    pub full: bool,
    /// Bloque les déplacements.
    pub solid: bool,
    /// Peut être visé (casser, poser contre).
    pub target: bool,
    /// Faces cachées entre deux blocs identiques (verre, eau, feuilles).
    pub cull_same: bool,
    /// Lumière émise (sRGB, intensité 0..255 par canal).
    pub light: Option<[u8; 3]>,
    /// Semi-transparent (eau, glace, verre teinté) : dessiné dans la passe translucide.
    pub translucent: bool,
    /// Reflet (0 = mat … 15 = miroir parfait), pour le raytracing.
    pub reflect: u8,
    /// Métal (fer, or, diamant) : reflet court et flou (voir `mesh::REFLECT_SHORT`).
    pub metal: bool,
    /// Verre raccordé : couche de la variante au masque de bords cachés n° 1 (les masques
    /// 2..15 suivent ; le masque 0 est la texture du bloc) ; 0 = pas de raccord.
    pub connect: u16,
    /// Pas dessiné dans le monde, mais solide (tête de carte dessinée à part, avec son
    /// skin).
    pub hidden: bool,
}

impl BlockDef {
    /// Boîtes (en seizièmes) du bloc, sans tenir compte des voisins.
    pub fn boxes(&self) -> Vec<([u8; 3], [u8; 3])> {
        match self.shape {
            Shape::Air => vec![],
            Shape::Invisible | Shape::Cube => vec![([0, 0, 0], [16, 16, 16])],
            // Zone visée / boîte de la torche (bâton 8 px + flamme 5 px).
            Shape::Torch => vec![([6, 0, 6], [10, 13, 10])],
            // Mur en +Z dans le repère de base, tourné vers le vrai mur.
            Shape::WallTorch(d) => {
                let (a, b) = ([5u8, 3, 10], [11u8, 15, 16]);
                let (p, q) = (wall_rot(d, [a[0], a[2]]), wall_rot(d, [b[0], b[2]]));
                vec![(
                    [p[0].min(q[0]), a[1], p[1].min(q[1])],
                    [p[0].max(q[0]), b[1], p[1].max(q[1])],
                )]
            }
            Shape::Panel {
                side,
                thick,
                y0,
                y1,
            } => vec![panel_box(side, thick, y0, y1)],
            Shape::Stairs { dir, top } => stairs_boxes(dir, top),
            Shape::Post(k) => vec![post_center(k)],
            Shape::Box { min, max } => vec![(min, max)],
            Shape::Cross => vec![([2, 0, 2], [14, 14, 14])],
            Shape::Fluid(h) => vec![([0, 0, 0], [16, h.max(1), 16])],
        }
    }
}

pub fn panel_box(side: u8, t: u8, y0: u8, y1: u8) -> ([u8; 3], [u8; 3]) {
    match side {
        0 => ([16 - t, y0, 0], [16, y1, 16]),
        1 => ([0, y0, 0], [t, y1, 16]),
        2 => ([0, 16 - t, 0], [16, 16, 16]),
        3 => ([0, 0, 0], [16, t, 16]),
        4 => ([0, y0, 16 - t], [16, y1, 16]),
        _ => ([0, y0, 0], [16, y1, t]),
    }
}

pub fn stairs_boxes(dir: u8, top: bool) -> Vec<([u8; 3], [u8; 3])> {
    let (slab, step_y) = if top {
        (([0, 8, 0], [16, 16, 16]), (0, 8))
    } else {
        (([0, 0, 0], [16, 8, 16]), (8, 16))
    };
    let (y0, y1) = step_y;
    let step = match dir {
        0 => ([8, y0, 0], [16, y1, 16]),
        1 => ([0, y0, 0], [8, y1, 16]),
        2 => ([0, y0, 8], [16, y1, 16]),
        _ => ([0, y0, 0], [16, y1, 8]),
    };
    vec![slab, step]
}

/// Escalier relié à ses voisins, comme dans Minecraft : un escalier dont le voisin de
/// derrière (côté haut) est un escalier tourné à angle droit devient un coin extérieur (la
/// marche n'occupe plus qu'un quart) ; si c'est le voisin de devant, un coin intérieur (la
/// marche en L). `at(dx, dz)` : l'escalier voisin (sens, en haut), s'il y en a un.
pub fn stairs_connected(
    dir: u8,
    top: bool,
    at: impl Fn(i32, i32) -> Option<(u8, bool)>,
) -> Vec<([u8; 3], [u8; 3])> {
    let off = |d: u8| match d {
        0 => (1, 0),
        1 => (-1, 0),
        2 => (0, 1),
        _ => (0, -1),
    };
    let opp = |d: u8| d ^ 1;
    let axis = |d: u8| d / 2;
    // Moitié du bloc (x0, z0, x1, z1) du côté d.
    let half = |d: u8| -> [u8; 4] {
        match d {
            0 => [8, 0, 16, 16],
            1 => [0, 0, 8, 16],
            2 => [0, 8, 16, 16],
            _ => [0, 0, 16, 8],
        }
    };
    let inter = |a: [u8; 4], b: [u8; 4]| {
        [
            a[0].max(b[0]),
            a[1].max(b[1]),
            a[2].min(b[2]),
            a[3].min(b[3]),
        ]
    };
    let mut boxes = stairs_boxes(dir, top);
    let (y0, y1) = (boxes[1].0[1], boxes[1].1[1]);
    let to_box = |r: [u8; 4]| ([r[0], y0, r[1]], [r[2], y1, r[3]]);
    // Le voisin dans le sens `d` n'est pas un escalier tourné pareil.
    let free = |d: u8| {
        let (dx, dz) = off(d);
        at(dx, dz) != Some((dir, top))
    };
    let (bx, bz) = off(dir);
    if let Some((d, t)) = at(bx, bz) {
        if t == top && axis(d) != axis(dir) && free(opp(d)) {
            boxes[1] = to_box(inter(half(dir), half(d)));
            return boxes;
        }
    }
    let (fx, fz) = off(opp(dir));
    if let Some((d, t)) = at(fx, fz) {
        if t == top && axis(d) != axis(dir) && free(d) {
            boxes.push(to_box(inter(half(opp(dir)), half(d))));
        }
    }
    boxes
}

/// Boîtes du bloc `id` placé dans le monde : sa forme, escalier relié à ses voisins
/// (`get(dx, dy, dz)` : bloc voisin).
pub fn placed_boxes(
    id: BlockId,
    get: impl Fn(i32, i32, i32) -> BlockId,
) -> Vec<([u8; 3], [u8; 3])> {
    let def = id.def();
    match def.shape {
        Shape::Stairs { dir, top } => {
            stairs_connected(dir, top, |dx, dz| match get(dx, 0, dz).def().shape {
                Shape::Stairs { dir, top } => Some((dir, top)),
                _ => None,
            })
        }
        _ => def.boxes(),
    }
}

/// (v251) Boîtes du bloc `id` placé dans le monde telles que le maillage le dessine : celles
/// de `placed_boxes`, plus les bras d'un poteau (vitre, barreaux, clôture, muret) vers les
/// voisins auxquels il se relie ; une vitre (ou des barreaux) sans voisin est dessinée en
/// croix. Pour viser, le contour du bloc visé, les balles et les collisions : « les vitres
/// font les hitbox correctement pour la place qu'elles prennent ». Avant, seul le poteau du
/// milieu (2 pixels) comptait : en visant le verre, on cassait ou posait le bloc de derrière.
pub fn shape_boxes(
    id: BlockId,
    get: impl Fn(i32, i32, i32) -> BlockId,
) -> Vec<([u8; 3], [u8; 3])> {
    // (v419) Une machine : sa boîte part de là où elle touche ce qui la porte (`machine_box`).
    if let Some(m) = machine_of(id) {
        let n = machine_normal(m.mount);
        let gap = machine_gap(get(-n[0], -n[1], -n[2]), m.mount);
        return vec![machine_box(m, gap)];
    }
    let mut boxes = placed_boxes(id, &get);
    if let Shape::Post(kind) = id.def().shape {
        let mut any = false;
        // (v495) Des barreaux (pas une vitre) : ils ne vont pas jusqu'à un bouton.
        let bars = kind == PostKind::Pane && id.def().key == "iron_bars";
        for (side, dx, dz) in [(0u8, 1, 0), (1, -1, 0), (4, 0, 1), (5, 0, -1)] {
            let n = get(dx, 0, dz);
            if post_connects(kind, n, bars) {
                boxes.extend(post_arms(kind, side));
                any = true;
            } else if kind == PostKind::Wall && lying_wall_axis(n).is_some() {
                // (v376) Un muret couché à côté d'un muret debout : le muret debout va
                // jusqu'à lui, de la section de la poutre.
                boxes.push(wall_stub(side));
                any = true;
            }
        }
        if !any && kind == PostKind::Pane {
            for side in [0u8, 1, 4, 5] {
                boxes.extend(post_arms(kind, side));
            }
        }
    } else if let Some(axis) = lying_wall_axis(id) {
        // (v376) « Fais que le muret que je vise se connecte horizontalement et verticalement
        // vers les murets présents » (Viendax, 28 novembre) : un muret couché va jusqu'aux
        // murets voisins, debout ou couchés, sur ses deux flancs, dessus et dessous (ses
        // deux bouts touchent déjà le bord de sa case).
        let flanks: [(u8, i32, i32); 2] = if axis == 1 {
            [(4, 0, 1), (5, 0, -1)]
        } else {
            [(0, 1, 0), (1, -1, 0)]
        };
        for (side, dx, dz) in flanks {
            if is_wall(get(dx, 0, dz)) {
                boxes.push(wall_stub(side));
            }
        }
        for (side, dy) in [(2u8, 1), (3, -1)] {
            if is_wall(get(0, dy, 0)) {
                boxes.push(wall_stub(side));
            }
        }
    }
    boxes
}

/// (v376) Un muret, debout ou couché (de n'importe quelle pierre) ?
pub fn is_wall(id: BlockId) -> bool {
    matches!(id.def().shape, Shape::Post(PostKind::Wall)) || lying_wall_axis(id).is_some()
}

/// (v376) Le bout de poutre (8 × 8 pixels, la section d'un muret couché) qui relie le milieu
/// d'une case à sa face `side` (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z) : du poteau d'un muret
/// debout, ou de la poutre d'un muret couché, jusqu'au muret voisin.
pub fn wall_stub(side: u8) -> ([u8; 3], [u8; 3]) {
    match side {
        0 => ([12, 4, 4], [16, 12, 12]),
        1 => ([0, 4, 4], [4, 12, 12]),
        2 => ([4, 12, 4], [12, 16, 12]),
        3 => ([4, 0, 4], [12, 4, 12]),
        4 => ([4, 4, 12], [12, 12, 16]),
        _ => ([4, 4, 0], [12, 12, 4]),
    }
}

pub fn post_center(k: PostKind) -> ([u8; 3], [u8; 3]) {
    match k {
        PostKind::Fence => ([6, 0, 6], [10, 16, 10]),
        PostKind::Wall => ([4, 0, 4], [12, 16, 12]),
        PostKind::Pane => ([7, 0, 7], [9, 16, 9]),
    }
}

/// Les voisins horizontaux d'un poteau auxquels il se relie. `bars` : le poteau est des
/// barreaux (`iron_bars`), pas une vitre.
pub fn post_connects(kind: PostKind, neighbor: BlockId, bars: bool) -> bool {
    let d = neighbor.def();
    // Blocs pleins, verre compris (pas `full` : on voit au travers) ; les vitres aussi aux
    // boutons posés contre elles. (v495) Pas les barreaux : « les barreaux ne doivent pas se
    // connecter aux boutons » (Viendax, deux captures : des barreaux couchés au sol tendaient
    // un bras vers le bouton posé à côté).
    d.full
        || (d.solid && matches!(d.shape, Shape::Cube))
        || matches!(d.shape, Shape::Post(k) if k == kind)
        || (kind == PostKind::Pane && !bars && d.key.starts_with("button_"))
}

pub fn post_arms(k: PostKind, side: u8) -> Vec<([u8; 3], [u8; 3])> {
    let along = |a0: u8, a1: u8, w0: u8, w1: u8, y0: u8, y1: u8| -> ([u8; 3], [u8; 3]) {
        match side {
            0 => ([a1, y0, w0], [16, y1, w1]),
            1 => ([0, y0, w0], [a0, y1, w1]),
            4 => ([w0, y0, a1], [w1, y1, 16]),
            _ => ([w0, y0, 0], [w1, y1, a0]),
        }
    };
    match k {
        PostKind::Fence => vec![along(6, 10, 7, 9, 6, 9), along(6, 10, 7, 9, 12, 15)],
        PostKind::Wall => vec![along(4, 12, 5, 11, 0, 13)],
        PostKind::Pane => vec![along(7, 9, 7, 9, 0, 16)],
    }
}

pub struct Registry {
    pub defs: Vec<BlockDef>,
    pub textures: Vec<TexSrc>,
    keys: HashMap<String, u16>,
    legacy: HashMap<(u16, u8), u16>,
    /// (v165) Couche de texture de chaque objet de `FRAME_ITEMS`.
    items: HashMap<&'static str, u16>,
}

impl Registry {
    /// (v165) Couche de texture de l'image d'un objet de `FRAME_ITEMS` (nom de Minecraft).
    pub fn item_texture(&self, name: &str) -> Option<u16> {
        self.items.get(name).copied()
    }

    pub fn get(&self, id: BlockId) -> &BlockDef {
        self.defs.get(id.0 as usize).unwrap_or(&self.defs[0])
    }

    pub fn by_key(&self, key: &str) -> Option<BlockId> {
        self.keys.get(key).map(|&i| BlockId(i))
    }

    /// Bloc correspondant à un ancien identifiant Minecraft (avant 1.13) et sa valeur `meta`.
    pub fn legacy(&self, id: u16, meta: u8) -> Option<BlockId> {
        self.legacy
            .get(&(id, meta))
            .or_else(|| self.legacy.get(&(id, 255)))
            .map(|&i| BlockId(i))
    }

    pub fn len(&self) -> usize {
        self.defs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.defs.is_empty()
    }
}

pub fn registry() -> &'static Registry {
    static R: OnceLock<Registry> = OnceLock::new();
    R.get_or_init(build)
}

/// (v281) « Enlève les dalles et escaliers du jeu qui ne sont pas cohérents, type TNT, eau,
/// lave, minerais, feuillage ; je ne sais pas si j'en ai oublié » : les matériaux qui n'ont
/// plus de dalles ni d'escaliers à prendre. Ceux qu'il a nommés (fluides, TNT, minerais,
/// feuilles), et du même ordre : le socle (indestructible), les blocs qui servent à quelque
/// chose (établi, four, piston, chaudron, bloc de commande, juke-box, bloc musical,
/// observateur, distributeur, bloc d'énergie, bibliothèque, boîtes de Shulker), les fruits et
/// les blocs « vivants » ou piégés (citrouille, pastèque, éponge, slime, magma, et le bloc de
/// verrue, feuillage des champignons du Nether). 47 matériaux, 658 blocs (par matériau : deux
/// dalles, quatre dalles debout, huit escaliers).
///
/// Leurs blocs restent dans le registre, à leur numéro : les mondes enregistrent les blocs par
/// numéro (`edits.bin`, `chunks.bin`) et les envoient ainsi en ligne ; en retirer décalerait
/// tous ceux d'après. Déjà posés, ils restent ; ils ne sont plus proposés (menu créatif,
/// `/give`, motifs de WorldEdit) et « copier le bloc » donne le bloc plein.
pub fn shapes_retired(material: &str) -> bool {
    const RETIRED: [&str; 21] = [
        "water",
        "lava",
        "tnt",
        "bedrock",
        "crafting_table",
        "furnace",
        "piston",
        "cauldron",
        "command_block",
        "jukebox",
        "noteblock",
        "observer",
        "dispenser",
        "redstone_block",
        "bookshelf",
        "pumpkin",
        "melon",
        "sponge",
        "slime",
        "magma",
        "nether_wart_block",
    ];
    RETIRED.contains(&material)
        || material.ends_with("_ore")
        || material.starts_with("leaves_")
        || material.starts_with("shulker_")
}

/// (v281) Dalle ou escalier d'un matériau qui n'en a plus (`shapes_retired`) : son bloc plein.
pub fn retired_shape_base(block: BlockId) -> Option<BlockId> {
    let reg = registry();
    let key = &reg.defs.get(block.0 as usize)?.key;
    let mut parts = key.split(':');
    if !matches!(parts.next(), Some("slab" | "stairs")) {
        return None;
    }
    let material = parts.next()?;
    if !shapes_retired(material) {
        return None;
    }
    reg.by_key(material)
}

/// Couverture des faces du bloc par de la matière qui arrête la lumière des torches :
/// pour chaque face (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z), une grille 4 × 4 de quarts
/// de face (bit = quart couvert). Un cube plein couvre tout ; une dalle du bas couvre
/// son dessous et la moitié basse de ses côtés. La lumière passe entre deux cases tant
/// que leurs couvertures réunies laissent une ouverture.
pub fn light_cover(id: BlockId) -> [u16; 6] {
    static M: OnceLock<Vec<[u16; 6]>> = OnceLock::new();
    let m = M.get_or_init(|| registry().defs.iter().map(def_light_cover).collect());
    m.get(id.0 as usize).copied().unwrap_or([0; 6])
}

/// Faces entièrement couvertes (bit `k` = face `k`).
pub fn light_faces(id: BlockId) -> u8 {
    light_cover(id)
        .iter()
        .enumerate()
        .filter(|(_, &c)| c == u16::MAX)
        .fold(0, |m, (k, _)| m | 1 << k)
}

fn def_light_cover(d: &BlockDef) -> [u16; 6] {
    if d.full {
        return [u16::MAX; 6];
    }
    // Seules les dalles (plaques d'au moins un demi-bloc), escaliers et pavés non
    // transparents arrêtent la lumière ; portes, trappes, tapis, clôtures, vitres et
    // plantes la laissent passer.
    let blocks = match d.shape {
        Shape::Panel { thick, .. } => thick >= 8,
        Shape::Box { .. } | Shape::Stairs { .. } => true,
        _ => false,
    };
    if d.translucent || !blocks {
        return [0; 6];
    }
    let boxes = d.boxes();
    std::array::from_fn(|face| {
        let axis = face / 2;
        let positive = face % 2 == 0;
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let mut bits = 0u16;
        for (mn, mx) in &boxes {
            let touches = if positive {
                mx[axis] == 16
            } else {
                mn[axis] == 0
            };
            if !touches {
                continue;
            }
            for u in 0..4u8 {
                for v in 0..4u8 {
                    let inside = mn[a] <= u * 4
                        && mx[a] >= u * 4 + 4
                        && mn[b] <= v * 4
                        && mx[b] >= v * 4 + 4;
                    if inside {
                        bits |= 1 << (u * 4 + v);
                    }
                }
            }
        }
        bits
    })
}

// ---------------------------------------------------------------- données

/// Couleurs dans l'ordre des teintures (méta 0..15) et noms des textures du pack.
pub const DYES: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "silver",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];
pub const DYES_FR: [&str; 16] = [
    "blanc",
    "orange",
    "magenta",
    "bleu clair",
    "jaune",
    "vert clair",
    "rose",
    "gris",
    "gris clair",
    "cyan",
    "violet",
    "bleu",
    "marron",
    "vert",
    "rouge",
    "noir",
];
/// Couleur moyenne de chaque teinture (béton), sRGB.
pub const DYE_RGB: [[u8; 3]; 16] = [
    [207, 213, 214],
    [224, 97, 1],
    [169, 48, 159],
    [36, 137, 199],
    [241, 175, 21],
    [94, 169, 24],
    [214, 101, 143],
    [55, 58, 62],
    [125, 125, 115],
    [21, 119, 136],
    [100, 32, 156],
    [45, 47, 143],
    [96, 60, 32],
    [73, 91, 36],
    [142, 33, 33],
    [8, 10, 15],
];

const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "big_oak"];
const WOODS_FR: [&str; 6] = [
    "chêne",
    "sapin",
    "bouleau",
    "acajou",
    "acacia",
    "chêne noir",
];
const PLANKS: [&str; 6] = [
    "planks_oak",
    "planks_spruce",
    "planks_birch",
    "planks_jungle",
    "planks_acacia",
    "planks_big_oak",
];
const LOGS: [(&str, &str); 6] = [
    ("log_oak", "log_oak_top"),
    ("log_spruce", "log_spruce_top"),
    ("log_birch", "log_birch_top"),
    ("log_jungle", "log_jungle_top"),
    ("log_acacia", "log_acacia_top"),
    ("log_big_oak", "log_big_oak_top"),
];
const LEAVES: [&str; 6] = [
    "leaves_oak",
    "leaves_spruce",
    "leaves_birch",
    "leaves_jungle",
    "leaves_acacia",
    "leaves_big_oak",
];
const DOORS: [&str; 7] = [
    "wood", "spruce", "birch", "jungle", "acacia", "dark_oak", "iron",
];

fn mix(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t) as u8)
}

/// Matériau : textures (dessus, côtés, dessous) et nom.
#[derive(Clone)]
struct Mat {
    key: String,
    name: String,
    tex: [TexSrc; 3],
}

fn mat(key: &str, name: &str, top: TexSrc, side: TexSrc, bottom: TexSrc) -> Mat {
    Mat {
        key: key.into(),
        name: name.into(),
        tex: [top, side, bottom],
    }
}

fn mat1(key: &str, name: &str, t: TexSrc) -> Mat {
    mat(key, name, t.clone(), t.clone(), t)
}

struct Builder {
    r: Registry,
    tex_index: HashMap<TexSrc, u16>,
}

#[derive(Clone, Copy)]
struct Props {
    full: bool,
    solid: bool,
    target: bool,
    cull_same: bool,
    light: Option<[u8; 3]>,
    translucent: bool,
}

const SOLID: Props = Props {
    full: true,
    solid: true,
    target: true,
    cull_same: false,
    light: None,
    translucent: false,
};
const PART: Props = Props {
    full: false,
    solid: true,
    target: true,
    cull_same: false,
    light: None,
    translucent: false,
};
const DECOR: Props = Props {
    full: false,
    solid: false,
    target: true,
    cull_same: false,
    light: None,
    translucent: false,
};
/// Feuillage : on voit à travers les trous de la texture, toutes les faces sont dessinées.
const FOLIAGE: Props = Props {
    full: false,
    solid: true,
    target: true,
    cull_same: false,
    light: None,
    translucent: false,
};

impl Builder {
    fn tex(&mut self, t: &TexSrc) -> u16 {
        if let Some(&i) = self.tex_index.get(t) {
            return i;
        }
        let i = self.r.textures.len() as u16;
        self.r.textures.push(t.clone());
        self.tex_index.insert(t.clone(), i);
        i
    }

    fn add(&mut self, key: String, name: String, shape: Shape, tex: &[TexSrc; 3], p: Props) -> u16 {
        if let Some(&i) = self.r.keys.get(&key) {
            return i;
        }
        let t = [self.tex(&tex[0]), self.tex(&tex[1]), self.tex(&tex[2])];
        let id = self.r.defs.len() as u16;
        self.r.defs.push(BlockDef {
            key: key.clone(),
            name,
            shape,
            tex: t,
            full: p.full,
            solid: p.solid,
            target: p.target,
            cull_same: p.cull_same,
            light: p.light,
            translucent: p.translucent,
            reflect: 0,
            metal: false,
            connect: 0,
            hidden: false,
        });
        self.r.keys.insert(key, id);
        id
    }

    fn cube(&mut self, m: &Mat, p: Props) -> u16 {
        self.add(m.key.clone(), m.name.clone(), Shape::Cube, &m.tex, p)
    }

    fn slab(&mut self, m: &Mat, top: bool) -> u16 {
        let side = if top { 2 } else { 3 };
        let key = format!("slab:{}:{}", m.key, if top { "top" } else { "bottom" });
        self.add(
            key,
            format!("dalle de {}", m.name),
            Shape::Panel {
                side,
                thick: 8,
                y0: 0,
                y1: 16,
            },
            &m.tex,
            PART,
        )
    }

    fn stairs(&mut self, m: &Mat, dir: u8, top: bool) -> u16 {
        let key = format!(
            "stairs:{}:{dir}:{}",
            m.key,
            if top { "top" } else { "bottom" }
        );
        self.add(
            key,
            format!("escalier de {}", m.name),
            Shape::Stairs { dir, top },
            &m.tex,
            PART,
        )
    }

    /// Dalles + escaliers (8 orientations) d'un matériau.
    fn shapes(&mut self, m: &Mat) {
        self.slab(m, false);
        self.slab(m, true);
        for dir in 0..4 {
            for top in [false, true] {
                self.stairs(m, dir, top);
            }
        }
    }

    fn legacy(&mut self, id: u16, meta: u8, block: u16) {
        self.r.legacy.insert((id, meta), block);
    }

    /// Même bloc pour toutes les valeurs `meta`.
    fn legacy_all(&mut self, id: u16, block: u16) {
        self.r.legacy.insert((id, 255), block);
    }
}

fn t3(t: TexSrc) -> [TexSrc; 3] {
    [t.clone(), t.clone(), t]
}

fn p(n: &'static str) -> TexSrc {
    TexSrc::Pack(n)
}

fn build() -> Registry {
    let mut b = Builder {
        r: Registry {
            defs: Vec::new(),
            textures: Vec::new(),
            keys: HashMap::new(),
            legacy: HashMap::new(),
            items: HashMap::new(),
        },
        tex_index: HashMap::new(),
    };
    // Couche 0 : texture manquante.
    b.tex(&p("missing"));

    // ---- 0..31 : blocs de base de Minelib (identifiants historiques, ne pas changer).
    let air = TexSrc::Flat([0, 0, 0]);
    let none = Props {
        full: false,
        solid: false,
        target: false,
        cull_same: false,
        light: None,
        translucent: false,
    };
    b.add(
        "air".into(),
        "air".into(),
        Shape::Air,
        &[air.clone(), air.clone(), air.clone()],
        none,
    );
    let stone = mat1("stone", "pierre", p("stone"));
    let base: Vec<(Mat, Props)> = vec![
        (stone.clone(), SOLID),
        (mat1("dirt", "terre", p("dirt")), SOLID),
        (
            mat("grass", "herbe", p("grass_top"), p("grass_side"), p("dirt")),
            SOLID,
        ),
        (mat1("sand", "sable", p("sand")), SOLID),
        (
            mat(
                "log_oak",
                "bois",
                p("log_oak_top"),
                p("log_oak"),
                p("log_oak_top"),
            ),
            SOLID,
        ),
        (mat1("leaves_oak", "feuilles", p("leaves_oak")), FOLIAGE),
        (mat1("snow", "neige", p("snow")), SOLID),
        (mat1("bedrock", "socle", p("bedrock")), SOLID),
        (mat1("planks_oak", "planches", p("planks_oak")), SOLID),
        (mat1("brick", "briques", p("brick")), SOLID),
    ];
    for (m, pr) in &base {
        b.cube(m, *pr);
    }
    // Dessous du bâton : bois uni (la texture de la torche n'a rien de bon à cet endroit).
    let torch_tex = [p("torch_on"), p("torch_on"), TexSrc::Flat([92, 66, 38])];
    b.add(
        "torch".into(),
        "torche".into(),
        Shape::Torch,
        &torch_tex,
        DECOR,
    ); // 11
    b.add(
        "flame".into(),
        "flamme".into(),
        Shape::Air,
        &torch_tex,
        none,
    ); // 12
    let more: Vec<(Mat, Props)> = vec![
        (
            mat1("cobblestone", "pierre taillée", p("cobblestone")),
            SOLID,
        ),
        (mat1("gravel", "gravier", p("gravel")), SOLID),
        (
            mat1("water", "eau", p("water_still")),
            Props {
                full: false,
                solid: false,
                target: false,
                cull_same: true,
                light: None,
                translucent: true,
            },
        ),
        (
            mat1("lava", "lave", p("lava_still")),
            Props {
                full: true,
                solid: false,
                target: false,
                cull_same: true,
                light: Some([255, 120, 40]),
                translucent: false,
            },
        ),
        (
            mat(
                "sandstone",
                "grès",
                p("sandstone_top"),
                p("sandstone_normal"),
                p("sandstone_bottom"),
            ),
            SOLID,
        ),
        (mat1("clay", "argile", p("clay")), SOLID),
        (mat1("coal_ore", "minerai de charbon", p("coal_ore")), SOLID),
        (mat1("iron_ore", "minerai de fer", p("iron_ore")), SOLID),
        (mat1("gold_ore", "minerai d'or", p("gold_ore")), SOLID),
        (
            mat1("diamond_ore", "minerai de diamant", p("diamond_ore")),
            SOLID,
        ),
        (
            mat1("glass", "verre", p("glass")),
            Props {
                full: false,
                solid: true,
                target: true,
                cull_same: true,
                light: None,
                // Reflets semi-transparents de la texture (Kenney) : passe translucide.
                translucent: true,
            },
        ),
        (
            mat1("ice", "glace", p("ice")),
            Props {
                full: false,
                solid: true,
                target: true,
                cull_same: true,
                light: None,
                translucent: true,
            },
        ),
        (mat1("obsidian", "obsidienne", p("obsidian")), SOLID),
        (
            mat1("stonebrick", "briques de pierre", p("stonebrick")),
            SOLID,
        ),
        (
            mat1(
                "cobblestone_mossy",
                "pierre moussue",
                p("cobblestone_mossy"),
            ),
            SOLID,
        ),
        (
            mat1("hardened_clay", "terre cuite", p("hardened_clay")),
            SOLID,
        ),
        (
            mat1("wool_white", "laine blanche", p("wool_colored_white")),
            SOLID,
        ),
    ];
    for (m, pr) in &more {
        b.cube(m, *pr);
    }
    // 30 : barrière (invisible, solide) ; 31 : réservé.
    b.add(
        "barrier".into(),
        "barrière".into(),
        Shape::Invisible,
        &[air.clone(), air.clone(), air.clone()],
        PART,
    );
    b.add(
        "reserved31".into(),
        "réservé".into(),
        Shape::Air,
        &[air.clone(), air.clone(), air],
        none,
    );
    debug_assert_eq!(b.r.defs.len(), 32);

    // ---- Matériaux supplémentaires (cubes) + dalles et escaliers.
    let mut mats: Vec<Mat> = vec![
        mat1("stone_granite", "granite", p("stone_granite")),
        mat1(
            "stone_granite_smooth",
            "granite poli",
            p("stone_granite_smooth"),
        ),
        mat1("stone_diorite", "diorite", p("stone_diorite")),
        mat1(
            "stone_diorite_smooth",
            "diorite polie",
            p("stone_diorite_smooth"),
        ),
        mat1("stone_andesite", "andésite", p("stone_andesite")),
        mat1(
            "stone_andesite_smooth",
            "andésite polie",
            p("stone_andesite_smooth"),
        ),
        mat(
            "smooth_stone",
            "pierre lisse",
            p("stone_slab_top"),
            p("stone_slab_side"),
            p("stone_slab_top"),
        ),
        mat(
            "sandstone_carved",
            "grès sculpté",
            p("sandstone_top"),
            p("sandstone_carved"),
            p("sandstone_top"),
        ),
        mat(
            "sandstone_smooth",
            "grès lisse",
            p("sandstone_top"),
            p("sandstone_smooth"),
            p("sandstone_top"),
        ),
        mat(
            "red_sandstone",
            "grès rouge",
            p("red_sandstone_top"),
            p("red_sandstone_normal"),
            p("red_sandstone_bottom"),
        ),
        mat(
            "red_sandstone_carved",
            "grès rouge sculpté",
            p("red_sandstone_top"),
            p("red_sandstone_carved"),
            p("red_sandstone_top"),
        ),
        mat(
            "red_sandstone_smooth",
            "grès rouge lisse",
            p("red_sandstone_top"),
            p("red_sandstone_smooth"),
            p("red_sandstone_top"),
        ),
        mat1("red_sand", "sable rouge", p("red_sand")),
        mat(
            "quartz",
            "quartz",
            p("quartz_block_top"),
            p("quartz_block_side"),
            p("quartz_block_bottom"),
        ),
        mat(
            "quartz_chiseled",
            "quartz sculpté",
            p("quartz_block_chiseled_top"),
            p("quartz_block_chiseled"),
            p("quartz_block_chiseled_top"),
        ),
        mat(
            "quartz_pillar",
            "pilier de quartz",
            p("quartz_block_lines_top"),
            p("quartz_block_lines"),
            p("quartz_block_lines_top"),
        ),
        mat1(
            "stonebrick_mossy",
            "briques de pierre moussues",
            p("stonebrick_mossy"),
        ),
        mat1(
            "stonebrick_cracked",
            "briques de pierre fissurées",
            p("stonebrick_cracked"),
        ),
        mat1(
            "stonebrick_carved",
            "briques de pierre sculptées",
            p("stonebrick_carved"),
        ),
        mat1("prismarine", "prismarine", p("prismarine_rough")),
        mat1(
            "prismarine_bricks",
            "briques de prismarine",
            p("prismarine_bricks"),
        ),
        mat1("prismarine_dark", "prismarine sombre", p("prismarine_dark")),
        mat1(
            "nether_brick",
            "briques infernales",
            TexSrc::Tint("hellrock_brick", [120, 60, 70]),
        ),
        mat1(
            "end_bricks",
            "briques de l'End",
            TexSrc::Flat([226, 230, 172]),
        ),
        mat1("purpur", "purpur", TexSrc::Flat([170, 125, 170])),
        mat1("iron_block", "bloc de fer", p("iron_block")),
        mat1("gold_block", "bloc d'or", p("gold_block")),
        mat1("diamond_block", "bloc de diamant", p("diamond_block")),
        mat1("emerald_block", "bloc d'émeraude", p("emerald_block")),
        mat1("lapis_block", "bloc de lapis", p("lapis_block")),
        mat1("coal_block", "bloc de charbon", p("coal_block")),
        mat1("packed_ice", "glace compacte", p("packed_ice")),
        mat(
            "hay",
            "botte de foin",
            p("hay_block_top"),
            p("hay_block_side"),
            p("hay_block_top"),
        ),
        mat(
            "bookshelf",
            "bibliothèque",
            p("planks_oak"),
            p("bookshelf"),
            p("planks_oak"),
        ),
        mat("tnt", "TNT", p("tnt_top"), p("tnt_side"), p("tnt_bottom")),
        mat1("netherrack", "roche infernale", p("hellrock")),
        mat1("soul_sand", "sable des âmes", p("ash_sand")),
        mat1("sponge", "éponge", p("sponge")),
        mat1("mycelium", "mycélium", p("mycelium_top")),
        mat(
            "podzol",
            "podzol",
            p("dirt_podzol_top"),
            p("dirt_podzol_side"),
            p("dirt"),
        ),
        mat1("coarse_dirt", "terre stérile", p("coarse_dirt")),
        mat(
            "crafting_table",
            "établi",
            p("crafting_table_top"),
            p("crafting_table_side"),
            p("planks_oak"),
        ),
        mat(
            "furnace",
            "four",
            p("furnace_top"),
            p("furnace_side"),
            p("furnace_top"),
        ),
        mat(
            "pumpkin",
            "citrouille",
            p("pumpkin_top"),
            p("pumpkin_side"),
            p("pumpkin_top"),
        ),
        mat(
            "melon",
            "pastèque",
            p("melon_top"),
            p("melon_side"),
            p("melon_top"),
        ),
        mat(
            "piston",
            "piston",
            p("piston_top_normal"),
            p("piston_side"),
            p("piston_bottom"),
        ),
        mat(
            "cauldron",
            "chaudron",
            p("cauldron_top"),
            p("cauldron_side"),
            p("cauldron_bottom"),
        ),
        mat1(
            "command_block",
            "bloc de commande",
            TexSrc::Flat([196, 125, 80]),
        ),
        mat1("slime", "bloc de slime", p("slime")),
        mat(
            "jukebox",
            "juke-box",
            p("jukebox_top"),
            p("jukebox_side"),
            p("jukebox_side"),
        ),
        mat1("noteblock", "bloc musical", p("noteblock")),
        mat1("obsidian_crying", "obsidienne pleureuse", p("obsidian")),
        mat1("magma", "magma", TexSrc::Flat([140, 60, 25])),
        mat1("bone_block", "bloc d'os", TexSrc::Flat([225, 220, 200])),
        mat1(
            "red_nether_brick",
            "briques infernales rouges",
            TexSrc::Tint("hellrock_brick", [150, 40, 40]),
        ),
        mat1(
            "nether_wart_block",
            "bloc de verrue",
            TexSrc::Flat([115, 10, 10]),
        ),
        mat1("observer", "observateur", TexSrc::Flat([90, 90, 90])),
        mat1("dispenser", "distributeur", p("dispenser_front_horizontal")),
        mat1("redstone_block", "bloc d'énergie", p("energy_block")),
    ];
    for (i, w) in PLANKS.iter().enumerate() {
        mats.push(mat1(w, &format!("planches de {}", WOODS_FR[i]), p(w)));
    }
    for (i, (side, top)) in LOGS.iter().enumerate() {
        mats.push(mat(
            side,
            &format!("bûche de {}", WOODS_FR[i]),
            p(top),
            p(side),
            p(top),
        ));
    }
    for (i, l) in LEAVES.iter().enumerate() {
        mats.push(mat1(
            &format!("leaves_{}", WOODS[i]),
            &format!("feuilles de {}", WOODS_FR[i]),
            p(l),
        ));
    }
    let dye_tex = |prefix: &'static str| -> Vec<TexSrc> {
        // Les noms du pack sont construits à partir de constantes : 'static via leak, une fois.
        DYES.iter()
            .map(|d| TexSrc::Pack(Box::leak(format!("{prefix}{d}").into_boxed_str())))
            .collect()
    };
    let wool = dye_tex("wool_colored_");
    let clay = dye_tex("hardened_clay_stained_");
    // Verre teinté : même texture que le verre incolore, teintée de la couleur.
    let glass: Vec<TexSrc> = DYE_RGB.iter().map(|&c| TexSrc::Glass(c, 0)).collect();
    let pane = dye_tex("glass_pane_top_");
    for i in 0..16 {
        let c = DYES_FR[i];
        mats.push(mat1(
            &format!("wool_{}", DYES[i]),
            &format!("laine {c}"),
            wool[i].clone(),
        ));
        mats.push(mat1(
            &format!("clay_{}", DYES[i]),
            &format!("terre cuite {c}"),
            clay[i].clone(),
        ));
        mats.push(mat1(
            &format!("concrete_{}", DYES[i]),
            &format!("béton {c}"),
            TexSrc::Flat(DYE_RGB[i]),
        ));
        mats.push(mat1(
            &format!("concrete_powder_{}", DYES[i]),
            &format!("béton en poudre {c}"),
            TexSrc::Flat(mix(DYE_RGB[i], [255, 255, 255], 0.18)),
        ));
        mats.push(mat1(
            &format!("glazed_{}", DYES[i]),
            &format!("terre cuite émaillée {c}"),
            clay[i].clone(),
        ));
        mats.push(mat1(
            &format!("shulker_{}", DYES[i]),
            &format!("boîte de Shulker {c}"),
            TexSrc::Flat(mix(DYE_RGB[i], [0, 0, 0], 0.1)),
        ));
    }
    // Cubes pour tous les matériaux, puis leurs dalles et escaliers (ordre fixe).
    let all: Vec<Mat> = base
        .iter()
        .map(|(m, _)| m.clone())
        .chain(more.iter().map(|(m, _)| m.clone()))
        .chain(mats.iter().cloned())
        .collect();
    for m in &mats {
        // Feuillage et chaudron (pieds ajourés) : on voit à travers la texture, les blocs
        // voisins restent dessinés.
        let props = if m.key.starts_with("leaves_") || m.key == "cauldron" {
            FOLIAGE
        } else {
            SOLID
        };
        b.cube(m, props);
    }
    for m in &all {
        b.shapes(m);
    }

    // Verre teinté et vitres.
    let glass_p = Props {
        full: false,
        solid: true,
        target: true,
        cull_same: true,
        light: None,
        translucent: true,
    };
    for i in 0..16 {
        b.add(
            format!("glass_{}", DYES[i]),
            format!("verre {}", DYES_FR[i]),
            Shape::Cube,
            &[glass[i].clone(), glass[i].clone(), glass[i].clone()],
            glass_p,
        );
        b.add(
            format!("pane_{}", DYES[i]),
            format!("vitre {}", DYES_FR[i]),
            Shape::Post(PostKind::Pane),
            &[pane[i].clone(), glass[i].clone(), pane[i].clone()],
            Props {
                translucent: true,
                ..PART
            },
        );
        // (v283) « Les tapis : fais leur hitbox » : on marche dessus (un seizième de bloc).
        b.add(
            format!("carpet_{}", DYES[i]),
            format!("tapis {}", DYES_FR[i]),
            Shape::Panel {
                side: 3,
                thick: 1,
                y0: 0,
                y1: 16,
            },
            &[wool[i].clone(), wool[i].clone(), wool[i].clone()],
            PART,
        );
        let TexSrc::Pack(w) = wool[i] else {
            unreachable!()
        };
        let (banner_up, banner_low) = (TexSrc::Banner(w, false), TexSrc::Banner(w, true));
        for side in [0u8, 1, 4, 5] {
            b.add(
                format!("banner_{}:{side}", DYES[i]),
                format!("bannière {}", DYES_FR[i]),
                Shape::Panel {
                    side,
                    thick: 1,
                    y0: 0,
                    y1: 16,
                },
                &[banner_up.clone(), banner_up.clone(), banner_low.clone()],
                DECOR,
            );
        }
    }
    b.add(
        "pane".into(),
        "vitre".into(),
        Shape::Post(PostKind::Pane),
        &[p("glass_pane_top"), p("glass"), p("glass_pane_top")],
        Props {
            translucent: true,
            ..PART
        },
    );
    b.add(
        "iron_bars".into(),
        "barreaux".into(),
        Shape::Post(PostKind::Pane),
        &[p("iron_bars"), p("iron_bars"), p("iron_bars")],
        PART,
    );

    // Clôtures, murets.
    for (i, w) in PLANKS.iter().enumerate() {
        b.add(
            format!("fence_{}", WOODS[i]),
            format!("clôture de {}", WOODS_FR[i]),
            Shape::Post(PostKind::Fence),
            &[p(w), p(w), p(w)],
            PART,
        );
    }
    b.add(
        "fence_nether".into(),
        "clôture infernale".into(),
        Shape::Post(PostKind::Fence),
        &t3(TexSrc::Tint("hellrock_brick", [120, 60, 70])),
        PART,
    );
    for (k, t, n) in [
        ("wall_cobblestone", "cobblestone", "muret de pierre"),
        (
            "wall_cobblestone_mossy",
            "cobblestone_mossy",
            "muret moussu",
        ),
    ] {
        b.add(
            k.into(),
            n.into(),
            Shape::Post(PostKind::Wall),
            &[p(t), p(t), p(t)],
            PART,
        );
    }

    // Portes (bas/haut, 4 orientations, ouverte/fermée), trappes.
    for d in DOORS {
        let low = TexSrc::Pack(Box::leak(format!("door_{d}_lower").into_boxed_str()));
        let up = TexSrc::Pack(Box::leak(format!("door_{d}_upper").into_boxed_str()));
        for side in [0u8, 1, 4, 5] {
            for (half, t) in [("lower", &low), ("upper", &up)] {
                let tex = [t.clone(), t.clone(), t.clone()];
                b.add(
                    format!("door_{d}:{half}:{side}"),
                    "porte".into(),
                    Shape::Panel {
                        side,
                        thick: 3,
                        y0: 0,
                        y1: 16,
                    },
                    &tex,
                    PART,
                );
            }
        }
    }
    for (k, t) in [("trapdoor", "trapdoor"), ("iron_trapdoor", "iron_trapdoor")] {
        for side in 0u8..6 {
            b.add(
                format!("{k}:{side}"),
                "trappe".into(),
                Shape::Panel {
                    side,
                    thick: 3,
                    y0: 0,
                    y1: 16,
                },
                &[p(t), p(t), p(t)],
                PART,
            );
        }
    }

    // Plaques murales (échelles, panneaux), boutons, petits objets.
    for side in [0u8, 1, 4, 5] {
        b.add(
            format!("ladder:{side}"),
            "échelle".into(),
            Shape::Panel {
                side,
                thick: 1,
                y0: 0,
                y1: 16,
            },
            &[p("ladder"), p("ladder"), p("ladder")],
            // Solide (on s'y appuie, on la vise), et on y grimpe (voir le joueur).
            PART,
        );
        b.add(
            format!("wall_sign:{side}"),
            "panneau".into(),
            Shape::Panel {
                side,
                thick: 2,
                y0: 4,
                y1: 12,
            },
            &[p("planks_oak"), p("planks_oak"), p("planks_oak")],
            DECOR,
        );
        b.add(
            format!("vine:{side}"),
            "liane".into(),
            Shape::Panel {
                side,
                thick: 1,
                y0: 0,
                y1: 16,
            },
            &t3(TexSrc::Tint("vine", [90, 150, 50])),
            DECOR,
        );
        let (min, max) = match side {
            0 => ([14, 6, 5], [16, 10, 11]),
            1 => ([0, 6, 5], [2, 10, 11]),
            4 => ([5, 6, 14], [11, 10, 16]),
            _ => ([5, 6, 0], [11, 10, 2]),
        };
        b.add(
            format!("button_stone:{side}"),
            "bouton".into(),
            Shape::Box { min, max },
            &[p("stone"), p("stone"), p("stone")],
            DECOR,
        );
        b.add(
            format!("button_wood:{side}"),
            "bouton".into(),
            Shape::Box { min, max },
            &[p("planks_oak"), p("planks_oak"), p("planks_oak")],
            DECOR,
        );
        let (min, max) = match side {
            0 => ([14, 2, 6], [16, 10, 10]),
            1 => ([0, 2, 6], [2, 10, 10]),
            4 => ([6, 2, 14], [10, 10, 16]),
            _ => ([6, 2, 0], [10, 10, 2]),
        };
        b.add(
            format!("tripwire_hook:{side}"),
            "crochet".into(),
            Shape::Box { min, max },
            &[p("planks_oak"), p("planks_oak"), p("planks_oak")],
            DECOR,
        );
    }
    for (k, n, min, max, t) in [
        (
            "button_stone:floor",
            "bouton",
            [5u8, 0, 6],
            [11u8, 2, 10],
            p("stone"),
        ),
        (
            "button_stone:ceiling",
            "bouton",
            [5, 14, 6],
            [11, 16, 10],
            p("stone"),
        ),
        (
            "button_wood:floor",
            "bouton",
            [5, 0, 6],
            [11, 2, 10],
            p("planks_oak"),
        ),
        (
            "button_wood:ceiling",
            "bouton",
            [5, 14, 6],
            [11, 16, 10],
            p("planks_oak"),
        ),
        (
            "pressure_plate_wood",
            "plaque de pression",
            [1, 0, 1],
            [15, 1, 15],
            p("planks_oak"),
        ),
        (
            "pressure_plate_stone",
            "plaque de pression",
            [1, 0, 1],
            [15, 1, 15],
            p("stone"),
        ),
        ("sign", "panneau", [2, 6, 7], [14, 14, 9], p("planks_oak")),
        (
            "flower_pot",
            "pot de fleurs",
            [5, 0, 5],
            [11, 6, 11],
            p("flower_pot"),
        ),
        ("chest", "coffre", [1, 0, 1], [15, 14, 15], p("planks_oak")),
        (
            "skull",
            "tête",
            [4, 0, 4],
            [12, 8, 12],
            TexSrc::Flat([200, 200, 190]),
        ),
        ("cake", "gâteau", [1, 0, 1], [15, 8, 15], p("cake_side")),
        (
            "enchanting_table",
            "table d'enchantement",
            [0, 0, 0],
            [16, 12, 16],
            p("enchanting_table_side"),
        ),
        ("anvil", "enclume", [2, 0, 2], [14, 16, 14], p("anvil_base")),
        (
            "brewing_stand",
            "alambic",
            [7, 0, 7],
            [9, 14, 9],
            p("brewing_stand"),
        ),
        (
            "hopper",
            "entonnoir",
            [0, 6, 0],
            [16, 16, 16],
            p("hopper_outside"),
        ),
        (
            "end_rod",
            "barre de l'End",
            [7, 0, 7],
            [9, 16, 9],
            TexSrc::Flat([240, 236, 230]),
        ),
        (
            "cactus",
            "cactus",
            [1, 0, 1],
            [15, 16, 15],
            p("cactus_side"),
        ),
        (
            "bed",
            "lit",
            [0, 0, 0],
            [16, 9, 16],
            TexSrc::Flat([160, 40, 40]),
        ),
        (
            "daylight_detector",
            "capteur de lumière",
            [0, 0, 0],
            [16, 6, 16],
            p("daylight_detector_top"),
        ),
        (
            "farmland",
            "terre labourée",
            [0, 0, 0],
            [16, 15, 16],
            p("farmland_dry"),
        ),
        (
            "grass_path",
            "chemin",
            [0, 0, 0],
            [16, 15, 16],
            p("grass_path_top"),
        ),
        (
            "repeater",
            "répéteur",
            [0, 0, 0],
            [16, 2, 16],
            p("repeater_off"),
        ),
        (
            "comparator",
            "comparateur",
            [0, 0, 0],
            [16, 2, 16],
            p("comparator_off"),
        ),
        ("lever", "levier", [5, 0, 4], [11, 3, 12], p("cobblestone")),
        ("rail", "rail", [0, 0, 0], [16, 1, 16], p("rail_normal")),
        (
            "lily_pad",
            "nénuphar",
            [0, 0, 0],
            [16, 1, 16],
            TexSrc::Tint("waterlily", [80, 140, 50]),
        ),
    ] {
        let props = if matches!(
            k,
            "chest"
                | "cactus"
                | "enchanting_table"
                | "anvil"
                | "hopper"
                | "bed"
                | "farmland"
                | "grass_path"
                | "daylight_detector"
                | "cake"
        ) {
            PART
        } else {
            DECOR
        };
        let light = if k == "end_rod" {
            Some([230, 225, 255])
        } else {
            None
        };
        b.add(
            k.into(),
            n.into(),
            Shape::Box { min, max },
            &[t.clone(), t.clone(), t],
            Props { light, ..props },
        );
    }
    // (v283) « Couche de neige » : la neige fine, de 1 à 8 couches (8 font un bloc).
    for h in 1u8..=8 {
        b.add(
            format!("snow_layer:{h}"),
            "couche de neige".into(),
            Shape::Panel {
                side: 3,
                thick: h * 2,
                y0: 0,
                y1: 16,
            },
            &[p("snow"), p("snow"), p("snow")],
            if h > 1 { PART } else { DECOR },
        );
    }

    // Blocs lumineux.
    let light = |c: [u8; 3]| Props {
        light: Some(c),
        ..SOLID
    };
    b.add(
        "glowstone".into(),
        "pierre lumineuse".into(),
        Shape::Cube,
        &[p("glowstone"), p("glowstone"), p("glowstone")],
        light([255, 205, 140]),
    );
    b.add(
        "sea_lantern".into(),
        "lanterne marine".into(),
        Shape::Cube,
        &[p("sea_lantern"), p("sea_lantern"), p("sea_lantern")],
        light([190, 235, 255]),
    );
    b.add(
        "lamp_on".into(),
        "lampe allumée".into(),
        Shape::Cube,
        &[
            p("energy_lamp_on"),
            p("energy_lamp_on"),
            p("energy_lamp_on"),
        ],
        light([255, 190, 110]),
    );
    b.add(
        "lamp_off".into(),
        "lampe".into(),
        Shape::Cube,
        &[
            p("energy_lamp_off"),
            p("energy_lamp_off"),
            p("energy_lamp_off"),
        ],
        SOLID,
    );
    b.add(
        "jack_o_lantern".into(),
        "citrouille-lanterne".into(),
        Shape::Cube,
        &[p("pumpkin_top"), p("pumpkin_face_on"), p("pumpkin_top")],
        light([255, 170, 70]),
    );

    // Plantes (croix).
    for (k, t) in [
        ("tallgrass", p("tallgrass")),
        ("fern", p("fern")),
        ("deadbush", p("deadbush")),
        ("dandelion", p("flower_dandelion")),
        ("rose", p("flower_rose")),
        ("blue_orchid", p("flower_blue_orchid")),
        ("allium", p("flower_allium")),
        ("houstonia", p("flower_houstonia")),
        ("tulip_red", p("flower_tulip_red")),
        ("tulip_orange", p("flower_tulip_orange")),
        ("tulip_white", p("flower_tulip_white")),
        ("tulip_pink", p("flower_tulip_pink")),
        ("oxeye_daisy", p("flower_oxeye_daisy")),
        ("sapling", p("sapling_oak")),
        ("mushroom_brown", p("mushroom_brown")),
        ("mushroom_red", p("mushroom_red")),
        ("reeds", p("reeds")),
        ("wheat", p("wheat_stage_7")),
        ("web", p("web")),
        ("double_grass_lower", p("double_plant_grass_bottom")),
        ("double_grass_upper", p("double_plant_grass_top")),
        ("double_fern_lower", p("double_plant_fern_bottom")),
        ("double_fern_upper", p("double_plant_fern_top")),
        ("sunflower_lower", p("double_plant_sunflower_bottom")),
        ("sunflower_upper", p("double_plant_sunflower_front")),
        ("lilac_lower", p("double_plant_syringa_bottom")),
        ("lilac_upper", p("double_plant_syringa_top")),
        ("rose_bush_lower", p("double_plant_rose_bottom")),
        ("rose_bush_upper", p("double_plant_rose_top")),
        ("peony_lower", p("double_plant_paeonia_bottom")),
        ("peony_upper", p("double_plant_paeonia_top")),
    ] {
        b.add(
            format!("plant:{k}"),
            "plante".into(),
            Shape::Cross,
            &[t.clone(), t.clone(), t],
            DECOR,
        );
    }

    // Torches murales (ajoutées à la fin : les identifiants existants ne bougent pas).
    for d in [0u8, 1, 4, 5] {
        b.add(
            format!("wall_torch:{d}"),
            "torche".into(),
            Shape::WallTorch(d),
            &torch_tex,
            DECOR,
        );
    }
    // Miroir (raytracing) : verre argenté.
    let mirror = TexSrc::Flat([214, 220, 228]);
    let id = b.add(
        "mirror".into(),
        "miroir".into(),
        Shape::Cube,
        &[mirror.clone(), mirror.clone(), mirror],
        SOLID,
    );
    b.r.defs[id as usize].reflect = 15;
    // Dalles verticales (contre un mur), pour chaque matériau qui a des dalles : ajoutées à
    // la fin, les identifiants déjà sauvegardés ne bougent pas.
    let slabs: Vec<BlockDef> =
        b.r.defs
            .iter()
            .filter(|d| d.key.starts_with("slab:") && d.key.ends_with(":bottom"))
            .cloned()
            .collect();
    for d in slabs {
        let mat = d.key["slab:".len()..d.key.len() - ":bottom".len()].to_string();
        for side in [0u8, 1, 4, 5] {
            let key = format!("slab:{mat}:{side}");
            if b.r.keys.contains_key(&key) {
                continue;
            }
            let id = b.r.defs.len() as u16;
            b.r.defs.push(BlockDef {
                key: key.clone(),
                shape: Shape::Panel {
                    side,
                    thick: 8,
                    y0: 0,
                    y1: 16,
                },
                ..d.clone()
            });
            b.r.keys.insert(key, id);
        }
    }
    for (key, v) in [
        // Métaux : (v223) un miroir de près (2 blocs), teinté par la couleur du métal (voir
        // world.wgsl, `METAL_FADE`, et planar.rs, `METAL_RANGE`).
        ("iron_block", 3u8),
        ("gold_block", 3),
        ("diamond_block", 3),
        ("ice", 2),
        ("packed_ice", 2),
        ("water", 3),
    ] {
        if let Some(&i) = b.r.keys.get(key) {
            b.r.defs[i as usize].reflect = v;
            b.r.defs[i as usize].metal = key.ends_with("_block");
        }
    }

    // Verre (incolore et teinté) : deux blocs collés se raccordent sans bord au milieu.
    let glass_keys: Vec<String> = std::iter::once("glass".to_string())
        .chain(DYES.iter().map(|d| format!("glass_{d}")))
        .collect();
    for key in glass_keys {
        let Some(&i) = b.r.keys.get(&key) else {
            continue;
        };
        let tint = match b.r.textures[b.r.defs[i as usize].tex[1] as usize] {
            TexSrc::Glass(c, _) => c,
            _ => [255; 3],
        };
        let first = b.r.textures.len() as u16;
        for mask in 1..16u8 {
            let t = b.tex(&TexSrc::Glass(tint, mask));
            assert_eq!(t, first + mask as u16 - 1, "variantes de verre contiguës");
        }
        b.r.defs[i as usize].connect = first;
    }

    // Ajouts en fin de registre (identifiants stables) : fluides qui coulent, barrière à
    // fluides, têtes murales.
    fluids_and_heads(&mut b);
    legacy_table(&mut b);
    // (v165) Images des objets des cadres, à la suite des textures des blocs.
    for name in FRAME_ITEMS {
        let i = b.tex(&TexSrc::Item(name));
        b.r.items.insert(name, i);
    }
    // (v179) Blocs récents des cartes : à la fin (blocs et textures d'avant inchangés).
    recent_blocks(&mut b);
    // (v283) Piles de tapis : à la fin aussi.
    carpet_stacks(&mut b);
    // (v368) Murets couchés : à la fin aussi.
    lying_walls(&mut b);
    // (v376) Poutre de scène : après tout le reste (les numéros d'avant ne changent pas).
    stage_truss(&mut b);
    // (v377) Machines de soirée : après tout le reste aussi.
    party_machines(&mut b);
    // (v381) Trappes ouvertes depuis le plafond : à la fin aussi.
    trapdoors_from_the_ceiling(&mut b);
    // (v387) Poutre de scène noire : à la fin aussi.
    black_truss(&mut b);
    // (v388) Haut-parleur : à la fin aussi.
    speaker(&mut b);
    // (v447) Les programmes 6 à 25 de la lyre : à la fin aussi.
    more_lyre_programs(&mut b);
    // (v498) Le recycleur (la scie) : à la fin aussi.
    recycler(&mut b);
    b.r
}

/// (v498) « Un bloc recycleur : quand on transforme un bloc en quelque chose avec la scie, ça
/// nous donne des débris […] 9 débris valent un bloc » (Viendax, 12 décembre) : un bloc plein,
/// de métal teinté de vert ; des débris en main, un clic droit dessus en refait des blocs (voir
/// `saw.rs` du jeu). À la fin du registre.
fn recycler(b: &mut Builder) {
    let side = TexSrc::Tint("iron_block", [110, 190, 120]);
    let top = TexSrc::Tint("iron_block", [80, 150, 95]);
    b.add(
        "recycler".into(),
        "recycleur".into(),
        Shape::Cube,
        &[top.clone(), side, top],
        SOLID,
    );
}

/// (v388) « Un micro et un bloc de haut-parleur » (Viendax, 29 novembre, 6 h 10) : un bloc
/// plein, une enceinte (sa grille, son boomer et son tweeter sur les quatre côtés). Il diffuse
/// la voix des joueurs à 16 blocs de lui dont le micro est allumé, et le son de la télé la
/// plus proche à 16 blocs, deux fois plus loin (voir `pa.rs` du jeu). À la fin du registre.
fn speaker(b: &mut Builder) {
    let tex = [TexSrc::Speaker(0), TexSrc::Speaker(1), TexSrc::Speaker(0)];
    b.add("speaker".into(), "haut-parleur".into(), Shape::Cube, &tex, SOLID);
}

/// (v388) Le haut-parleur ?
pub fn is_speaker(id: BlockId) -> bool {
    static S: OnceLock<u16> = OnceLock::new();
    id.0 == *S.get_or_init(|| registry().by_key("speaker").map_or(u16::MAX, |b| b.0))
}

/// (v381) Trappe ouverte rabattue depuis le plafond : `trapdoor:{côté}:top` (et
/// `iron_trapdoor:…`), le même bloc que `trapdoor:{côté}` (même forme, même texture), qui sait
/// qu'il se referme au plafond. Avant, une trappe du plafond ouverte se refermait au sol dès
/// que le jeu ne se souvenait plus d'où elle venait (monde rechargé, refermée par un autre
/// joueur).
fn trapdoors_from_the_ceiling(b: &mut Builder) {
    for kind in ["trapdoor", "iron_trapdoor"] {
        for side in [0u8, 1, 4, 5] {
            let key = format!("{kind}:{side}:top");
            let Some(&base) = b.r.keys.get(&format!("{kind}:{side}")) else {
                continue;
            };
            if b.r.keys.contains_key(&key) {
                continue;
            }
            let def = b.r.defs[base as usize].clone();
            let id = b.r.defs.len() as u16;
            b.r.defs.push(BlockDef {
                key: key.clone(),
                ..def
            });
            b.r.keys.insert(key, id);
        }
    }
}

/// (v381) Une trappe : où elle est, d'où elle se relève.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Trapdoor {
    /// Fermée : 2 au plafond, 3 au sol ; ouverte : le côté contre lequel elle est relevée
    /// (0 +X, 1 −X, 4 +Z, 5 −Z).
    pub side: u8,
    /// Fermée : le côté de sa charnière, choisi à la pose (`None` : trappe d'avant ou d'une
    /// carte importée, qui se relève à l'opposé de celui qui l'ouvre).
    pub hinge: Option<u8>,
    /// Ouverte : rabattue depuis le plafond (elle s'y referme) ; fermée : au plafond.
    pub top: bool,
}

impl Trapdoor {
    pub fn closed(self) -> bool {
        self.side == 2 || self.side == 3
    }
}

/// (v381) La trappe `id` (`trapdoor:{côté}`, `trapdoor:{2|3}:{charnière}`,
/// `trapdoor:{côté}:top`, de même `iron_trapdoor:…`), `None` sinon.
pub fn trapdoor_of(id: BlockId) -> Option<Trapdoor> {
    static T: OnceLock<HashMap<u16, Trapdoor>> = OnceLock::new();
    T.get_or_init(|| {
        let mut t = HashMap::new();
        for (i, d) in registry().defs.iter().enumerate() {
            let mut it = d.key.split(':');
            if !matches!(it.next(), Some("trapdoor" | "iron_trapdoor")) {
                continue;
            }
            let Some(side) = it.next().and_then(|s| s.parse::<u8>().ok()) else {
                continue;
            };
            let closed = side == 2 || side == 3;
            let (hinge, top) = match it.next() {
                None => (None, side == 2),
                Some("top") if !closed => (None, true),
                Some(h) if closed => match h.parse::<u8>() {
                    Ok(h @ (0 | 1 | 4 | 5)) => (Some(h), side == 2),
                    _ => continue,
                },
                Some(_) => continue,
            };
            if side > 5 || it.next().is_some() {
                continue;
            }
            t.insert(i as u16, Trapdoor { side, hinge, top });
        }
        t
    })
    .get(&id.0)
    .copied()
}

/// (v377) Les machines de soirée (Viendax, 28 novembre : « des projecteurs de soirée, laser,
/// stroboscope […] une machine tient dans un bloc ») : la lyre (projecteur à tête mobile), le
/// laser et le stroboscope.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MachineKind {
    Lyre,
    Laser,
    Strobe,
}

impl MachineKind {
    pub const ALL: [MachineKind; 3] = [MachineKind::Lyre, MachineKind::Laser, MachineKind::Strobe];

    /// Clé du bloc (`/give lyre`, `laser`, `strobe`) et nom affiché.
    pub fn key(self) -> &'static str {
        match self {
            MachineKind::Lyre => "lyre",
            MachineKind::Laser => "laser",
            MachineKind::Strobe => "strobe",
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            MachineKind::Lyre => "lyre",
            MachineKind::Laser => "laser",
            MachineKind::Strobe => "stroboscope",
        }
    }

    /// (v419) Jusqu'où va son modèle depuis son pied, le long de son axe (seizièmes, arrondi
    /// au-dessus) : le haut de la tête de la lyre dans toutes ses positions (13,5), du boîtier
    /// relevé du laser (9,6), du caisson du stroboscope (10,3). Sa boîte s'arrête là
    /// (`machine_box`). L'essai `the_box_of_a_machine_stops_at_the_top_of_its_model`
    /// (`machines.rs`) le recalcule d'après les modèles.
    pub fn reach(self) -> u8 {
        match self {
            MachineKind::Lyre => 14,
            MachineKind::Laser => 10,
            MachineKind::Strobe => 11,
        }
    }
}

/// (v377) Préconfigurations d'une machine (son programme), couleurs au choix (la première :
/// automatique, d'après la vidéo de l'écran voisin), faces où elle se fixe et sens où elle est
/// tournée sur cette face : les 24 façons de poser un cube (« contre le mur, allongées, collées
/// contre la poutre de scène, peu importe le sens »).
pub const MACHINE_PRESETS: u8 = 6;
pub const MACHINE_COLORS: u8 = 9;
pub const MACHINE_MOUNTS: u8 = 6;
pub const MACHINE_YAWS: u8 = 4;
/// Blocs d'une sorte de machine : un par réglage.
const MACHINE_STATES: u16 = MACHINE_PRESETS as u16
    * MACHINE_COLORS as u16
    * MACHINE_MOUNTS as u16
    * MACHINE_YAWS as u16;
/// (v447) Blocs d'un programme : un par couleur, face et sens.
const PRESET_STATES: u16 = MACHINE_COLORS as u16 * MACHINE_MOUNTS as u16 * MACHINE_YAWS as u16;
/// (v447) Programmes de la lyre en tout : les six d'avant (`MACHINE_PRESETS`, comme le laser et
/// le stroboscope), puis vingt de plus, en blocs à la toute fin du registre
/// (`more_lyre_programs`). « Ajoute d'autres programmes pour la lyre, de d'autres projets open
/// source, qu'on ait plus de choix » ; « un mode synchroniser » (Viendax, 5 décembre).
pub const LYRE_PRESETS: u8 = 26;

/// (v447) Programmes de cette sorte de machine : 26 pour la lyre, 6 pour les autres.
pub fn presets_of(kind: MachineKind) -> u8 {
    match kind {
        MachineKind::Lyre => LYRE_PRESETS,
        MachineKind::Laser | MachineKind::Strobe => MACHINE_PRESETS,
    }
}

/// (v377) Une machine de soirée posée : tout son réglage tient dans le numéro de son bloc (il
/// est enregistré avec le monde et partagé en ligne comme n'importe quel bloc ; le changer,
/// c'est changer le bloc). `mount` : la face où elle est fixée, par le sens où regarde son
/// dessus (`machine_normal` : 0 posée au sol, 1 suspendue, 2 à 5 contre un mur) ; `yaw` : vers
/// où est tourné son devant sur cette face (`machine_front`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Machine {
    pub kind: MachineKind,
    pub preset: u8,
    pub color: u8,
    pub mount: u8,
    pub yaw: u8,
}

/// (v377) Vers où regarde le dessus d'une machine fixée par `mount` (à l'opposé de ce qui la
/// porte) : +Y (posée au sol), −Y (suspendue), +X, −X, +Z, −Z (contre un mur).
pub fn machine_normal(mount: u8) -> [i32; 3] {
    match mount {
        0 => [0, 1, 0],
        1 => [0, -1, 0],
        2 => [1, 0, 0],
        3 => [-1, 0, 0],
        4 => [0, 0, 1],
        _ => [0, 0, -1],
    }
}

/// (v377) La face (`Machine::mount`) d'une machine dont le dessus regarde vers `normal`.
pub fn machine_mount(normal: [i32; 3]) -> u8 {
    (0..MACHINE_MOUNTS).find(|m| machine_normal(*m) == normal).unwrap_or(0)
}

/// (v377) Vers où regarde le devant d'une machine : au sol ou suspendue, +Z puis d'un quart
/// de tour à chaque cran de `yaw` autour de son dessus ; contre un mur, vers le haut (elle
/// est « allongée » le long du mur), puis de même.
pub fn machine_front(mount: u8, yaw: u8) -> [i32; 3] {
    let n = machine_normal(mount);
    let mut f = if n[1] != 0 { [0, 0, 1] } else { [0, 1, 0] };
    for _ in 0..yaw % MACHINE_YAWS {
        f = [
            n[1] * f[2] - n[2] * f[1],
            n[2] * f[0] - n[0] * f[2],
            n[0] * f[1] - n[1] * f[0],
        ];
    }
    f
}

/// Premier bloc des machines (elles se suivent : lyres, lasers, stroboscopes).
fn machine_base() -> u16 {
    static B: OnceLock<u16> = OnceLock::new();
    *B.get_or_init(|| registry().by_key("lyre").map_or(u16::MAX, |b| b.0))
}

/// (v377) Le réglage numéro `state` d'une machine de la sorte `kind`.
fn machine_state(kind: MachineKind, state: u16) -> Machine {
    let (yaws, mounts, colors) = (
        u16::from(MACHINE_YAWS),
        u16::from(MACHINE_MOUNTS),
        u16::from(MACHINE_COLORS),
    );
    Machine {
        kind,
        preset: (state / (yaws * mounts * colors)) as u8,
        color: (state / (yaws * mounts) % colors) as u8,
        mount: (state / yaws % mounts) as u8,
        yaw: (state % yaws) as u8,
    }
}

/// (v447) Premier bloc des programmes de la lyre au-delà des six d'avant
/// (`more_lyre_programs`, à la toute fin du registre).
fn more_lyre_base() -> u16 {
    static B: OnceLock<u16> = OnceLock::new();
    *B.get_or_init(|| {
        let key = format!("lyre:{MACHINE_PRESETS}:0:0:0");
        registry().by_key(&key).map_or(u16::MAX, |b| b.0)
    })
}

/// (v447) Blocs des programmes de la lyre au-delà des six d'avant.
const MORE_LYRE_STATES: u16 = (LYRE_PRESETS - MACHINE_PRESETS) as u16 * PRESET_STATES;

/// (v377) La machine qu'est ce bloc, s'il en est une. (v447) Les programmes 6 à 25 de la lyre
/// sont dans une deuxième plage, à la fin du registre.
pub fn machine_of(id: BlockId) -> Option<Machine> {
    if let Some(i) = id.0.checked_sub(machine_base()) {
        if let Some(kind) = MachineKind::ALL.get(usize::from(i / MACHINE_STATES)) {
            return Some(machine_state(*kind, i % MACHINE_STATES));
        }
    }
    let j = id.0.checked_sub(more_lyre_base())?;
    (j < MORE_LYRE_STATES).then(|| {
        let mut m = machine_state(MachineKind::Lyre, j);
        m.preset += MACHINE_PRESETS;
        m
    })
}

/// (v377) Le bloc de cette machine (réglages ramenés dans leurs bornes ; (v447) jusqu'au
/// programme 25 pour une lyre, 5 pour les autres).
pub fn machine_block(m: Machine) -> BlockId {
    let kind = MachineKind::ALL.iter().position(|k| *k == m.kind).unwrap_or(0) as u16;
    let preset = m.preset.min(presets_of(m.kind) - 1);
    let rest = (u16::from(m.color.min(MACHINE_COLORS - 1)) * u16::from(MACHINE_MOUNTS)
        + u16::from(m.mount.min(MACHINE_MOUNTS - 1)))
        * u16::from(MACHINE_YAWS)
        + u16::from(m.yaw % MACHINE_YAWS);
    if preset >= MACHINE_PRESETS {
        return BlockId(more_lyre_base() + u16::from(preset - MACHINE_PRESETS) * PRESET_STATES + rest);
    }
    BlockId(machine_base() + kind * MACHINE_STATES + u16::from(preset) * PRESET_STATES + rest)
}

/// (v377) Une machine de soirée ?
pub fn is_machine(id: BlockId) -> bool {
    machine_of(id).is_some()
}

/// (v377) La boîte d'une machine (seizièmes) : ce qu'on vise, son contour, ce qui arrête.
/// 12 pixels de large au milieu de sa case. (v419) Le long de son axe, de la face qui la porte
/// jusqu'au haut de son modèle (`MachineKind::reach`), moins `gap` : ce dont elle avance vers
/// ce qui la porte (`machine_gap`). Viendax, 30 novembre, 1 h 04 : « tu peux facilement gratter
/// 0,5 bloc de moins vers là où est posée la machine pour que la hitbox soit plus petite et plus
/// proche de la machine ». Avant, elle allait jusqu'à la face d'en face : sous une poutre de
/// scène, 6 à 10 pixels de vide sous la machine ; sur un bloc plein, 2 à 6 au-dessus d'elle.
pub fn machine_box(m: Machine, gap: u8) -> ([u8; 3], [u8; 3]) {
    let n = machine_normal(m.mount);
    let len = m.kind.reach().saturating_sub(gap).clamp(1, 16);
    let (mut min, mut max) = ([2u8; 3], [14u8; 3]);
    for (a, along) in n.iter().enumerate() {
        match along.signum() {
            // Son dessus vers +axe : ce qui la porte est du côté 0 de sa case.
            1 => (min[a], max[a]) = (0, len),
            -1 => (min[a], max[a]) = (16 - len, 16),
            _ => {}
        }
    }
    (min, max)
}

/// (v419) De combien (seizièmes) une machine fixée par `mount` avance vers `support`, le bloc
/// qui la porte : son retrait du bord de sa case, du côté de la machine. 0 pour un bloc plein ;
/// 4 pour une poutre de scène ou un muret (leur poteau, leur poutre couchée, font 8 pixels au
/// milieu de leur case). Rien derrière elle, ou une autre machine : 0. Jamais plus d'une
/// demi-case. Le modèle (`machines::Found::gap`) et la boîte (`machine_box`) en partent.
pub fn machine_gap(support: BlockId, mount: u8) -> u8 {
    if is_machine(support) {
        return 0;
    }
    let n = machine_normal(mount);
    // La face de ce qui la porte la plus proche d'elle, le long de l'axe où elle est fixée.
    let axis = n.iter().position(|v| *v != 0).unwrap_or(1);
    let toward = n[axis] > 0;
    support
        .def()
        .boxes()
        .iter()
        .map(|(min, max)| if toward { 16 - max[axis] } else { min[axis] })
        .min()
        .map_or(0, |g| g.min(8))
}

fn party_machines(b: &mut Builder) {
    for (k, kind) in MachineKind::ALL.into_iter().enumerate() {
        let k = k as u8;
        let tex = [TexSrc::Machine(k, 0), TexSrc::Machine(k, 1), TexSrc::Machine(k, 2)];
        for state in 0..MACHINE_STATES {
            let m = machine_state(kind, state);
            // Le premier porte la clé nue (`lyre`) : celui de l'inventaire.
            let key = if state == 0 {
                kind.key().to_string()
            } else {
                format!("{}:{}:{}:{}:{}", kind.key(), m.preset, m.color, m.mount, m.yaw)
            };
            // (Sans ce qui la porte : contre un bloc plein. Posée, `shape_boxes` la recule de
            // ce dont elle avance vers lui.)
            let (min, max) = machine_box(m, 0);
            let id = b.add(key, kind.name().into(), Shape::Box { min, max }, &tex, PART);
            // Pas dessinée par le maillage du monde : le jeu la dessine en volume, sa tête
            // tournée (comme les têtes des cartes).
            b.r.defs[id as usize].hidden = true;
        }
    }
}

/// (v447) « Ajoute d'autres programmes pour la lyre, de d'autres projets open source, qu'on ait
/// plus de choix » ; « un mode synchroniser » (Viendax, 5 décembre, 15 h 11) : les programmes 6
/// à 25 de la lyre (`LYRE_PRESETS`), un bloc par réglage comme ceux d'avant (le programme est
/// dans le numéro du bloc : enregistré avec le monde, partagé en ligne, copié au clic molette),
/// à la toute fin du registre, après le haut-parleur (les numéros d'avant ne changent pas).
fn more_lyre_programs(b: &mut Builder) {
    let kind = MachineKind::Lyre;
    let tex = [TexSrc::Machine(0, 0), TexSrc::Machine(0, 1), TexSrc::Machine(0, 2)];
    for state in 0..MORE_LYRE_STATES {
        let mut m = machine_state(kind, state);
        m.preset += MACHINE_PRESETS;
        let key = format!("{}:{}:{}:{}:{}", kind.key(), m.preset, m.color, m.mount, m.yaw);
        let (min, max) = machine_box(m, 0);
        let id = b.add(key, kind.name().into(), Shape::Box { min, max }, &tex, PART);
        b.r.defs[id as usize].hidden = true;
    }
}

/// (v376) « Ajoute une poutre structurelle de scène avec les mêmes propriétés que les murets,
/// sauf qu'elle est en partie transparente » (Viendax, 28 novembre) : un muret (`PostKind::
/// Wall` : son poteau, ses bras vers ses voisins, ses deux variantes couchées `truss:x` et
/// `truss:z`, les mêmes raccords) dont la texture est un treillis de tubes (`TexSrc::Truss`) :
/// on voit au travers entre les tubes.
fn stage_truss(b: &mut Builder) {
    add_truss(b, "truss", "poutre de scène", TexSrc::Truss);
}

/// (v387) « Les poutres structurelles de scène : une version noire à 90 % en plus »
/// (Viendax, 29 novembre) : la même poutre (`truss_black`, `truss_black:x`, `truss_black:z`),
/// son treillis peint d'un noir à 90 % (`TexSrc::BlackTruss`). À la fin du registre, après les
/// trappes du plafond : les numéros d'avant ne changent pas.
fn black_truss(b: &mut Builder) {
    add_truss(b, "truss_black", "poutre de scène noire", TexSrc::BlackTruss);
}

/// Une poutre de scène (`key`, debout) et ses deux variantes couchées (`key:x`, `key:z`).
fn add_truss(b: &mut Builder, key: &str, name: &str, look: TexSrc) {
    let tex = [look.clone(), look.clone(), look];
    let id = b.add(key.into(), name.into(), Shape::Post(PostKind::Wall), &tex, PART);
    let base = b.r.defs[id as usize].clone();
    for (axis, min, max) in [
        ("x", [0u8, 4, 4], [16u8, 12, 12]),
        ("z", [4, 4, 0], [12, 12, 16]),
    ] {
        let key = format!("{}:{axis}", base.key);
        if b.r.keys.contains_key(&key) {
            continue;
        }
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: key.clone(),
            shape: Shape::Box { min, max },
            full: false,
            ..base.clone()
        });
        b.r.keys.insert(key, id);
    }
}

/// (v376) La poutre de scène, debout ou couchée : son treillis laisse voir au travers (ses
/// faces du fond se dessinent aussi : `mesh`). (v387) La noire aussi.
pub fn is_truss(id: BlockId) -> bool {
    static T: OnceLock<[u16; 6]> = OnceLock::new();
    let t = T.get_or_init(|| {
        let reg = registry();
        [
            "truss",
            "truss:x",
            "truss:z",
            "truss_black",
            "truss_black:x",
            "truss_black:z",
        ]
        .map(|k| reg.by_key(k).map_or(u16::MAX, |b| b.0))
    });
    t.contains(&id.0)
}

/// (v368) « Les murets doivent pouvoir se poser horizontalement vers un mur […] couchés,
/// centrés sur le bloc du mur sur lequel on a cliqué pour les poser » : chaque muret a deux
/// variantes couchées, `…:x` et `…:z`, une poutre de 8 × 8 pixels au milieu de sa case, sur
/// toute sa longueur, le long de X ou de Z (comme le poteau du muret debout, couché). Même nom,
/// mêmes textures ; elles rendent le muret debout (cassées, copiées).
fn lying_walls(b: &mut Builder) {
    let walls: Vec<usize> = (0..b.r.defs.len())
        .filter(|&i| matches!(b.r.defs[i].shape, Shape::Post(PostKind::Wall)))
        .collect();
    for i in walls {
        let base = b.r.defs[i].clone();
        for (axis, min, max) in [
            ("x", [0u8, 4, 4], [16u8, 12, 12]),
            ("z", [4, 4, 0], [12, 12, 16]),
        ] {
            let key = format!("{}:{axis}", base.key);
            let id = b.r.defs.len() as u16;
            b.r.defs.push(BlockDef {
                key: key.clone(),
                shape: Shape::Box { min, max },
                full: false,
                ..base.clone()
            });
            b.r.keys.insert(key, id);
        }
    }
}

/// (v368) Muret couché : son axe (1 le long de X, 2 le long de Z) ; `None` pour tout autre
/// bloc.
pub fn lying_wall_axis(id: BlockId) -> Option<u8> {
    lying_wall_table().0.get(id.0 as usize).copied().flatten().map(|(axis, _)| axis)
}

/// (v368) Le muret debout d'un muret couché ; tout autre bloc reste lui-même.
pub fn standing_wall(id: BlockId) -> BlockId {
    lying_wall_table()
        .0
        .get(id.0 as usize)
        .copied()
        .flatten()
        .map_or(id, |(_, base)| base)
}

/// (v368) Le muret `wall` (debout ou couché) couché le long de l'axe `axis` (1 X, 2 Z) ;
/// `None` si `wall` n'est pas un muret.
pub fn lying_wall(wall: BlockId, axis: u8) -> Option<BlockId> {
    let base = standing_wall(wall);
    lying_wall_table().1.get(&(base, axis)).copied()
}

/// (v368) Pour chaque bloc : (axe, muret debout) s'il est un muret couché ; et les murets
/// couchés de chaque muret debout.
#[allow(clippy::type_complexity)]
fn lying_wall_table() -> &'static (Vec<Option<(u8, BlockId)>>, HashMap<(BlockId, u8), BlockId>) {
    static T: OnceLock<(Vec<Option<(u8, BlockId)>>, HashMap<(BlockId, u8), BlockId>)> =
        OnceLock::new();
    T.get_or_init(|| {
        let reg = registry();
        let mut of = vec![None; reg.defs.len()];
        let mut back = HashMap::new();
        for (i, d) in reg.defs.iter().enumerate() {
            let Some((base, axis)) = d.key.rsplit_once(':') else {
                continue;
            };
            let axis = match axis {
                "x" => 1u8,
                "z" => 2,
                _ => continue,
            };
            let Some(&b) = reg.keys.get(base) else {
                continue;
            };
            if !matches!(reg.defs[b as usize].shape, Shape::Post(PostKind::Wall))
                || !matches!(d.shape, Shape::Box { .. })
            {
                continue;
            }
            of[i] = Some((axis, BlockId(b)));
            back.insert((BlockId(b), axis), BlockId(i as u16));
        }
        (of, back)
    })
}

/// (v368) Cases de la palette du raytracing qui montrent les murets couchés (le long de X,
/// puis de Z) : leurs blocs (`reserved31`, `barrier`) ne sont jamais dans la grille (ni
/// dessinés ni tracés, voir `minelib_render::rt::traced`), la palette y met la poutre couchée
/// (`rt::upload_palette`). Les murets couchés viennent après le 4096ᵉ bloc et aucun bloc d'avant
/// n'a leur forme : sans ces cases, les ombres des lumières et les reflets passeraient au
/// travers. Leur texture y est celle du muret de pierre (comme les piles de tapis, `rt_stand_in`).
pub const LYING_WALL_RT: [&str; 2] = ["reserved31", "barrier"];

/// (v418) Cases de la palette du raytracing des poutres de scène (debout, couchées le long de
/// X, de Z) : celles de trois lumières invisibles des cartes (jamais dans la grille, comme
/// `LYING_WALL_RT`). La palette y met la forme et la texture du muret de pierre (les reflets
/// voient la poutre comme avant), plus un bit qui dit aux ombres des lumières de la traverser
/// (`minelib_render::rt::RT_NO_SHADOW`) : son treillis laisse passer la lumière. Viendax,
/// 30 novembre, 0 h 03 : « il y a des projecteurs où la lumière au sol affiche une ombre alors
/// qu'il n'y en a pas » (des lyres suspendues sous une poutre : le muret plein qui la
/// remplaçait cachait une part de leur faisceau). Pour toutes les lumières, pas seulement les
/// lyres (« le même code qu'un projecteur classique »).
pub const TRUSS_RT: [&str; 3] = ["light:4", "light:8", "light:12"];

/// (v283) Sortes de tapis : les 16 teintures (`DYES`), puis la mousse et la mousse pâle. Leur
/// numéro sert de couleur aux couches d'une pile (`Layers::Carpet`, `World::carpet_layers`).
pub const CARPET_KINDS: [&str; 18] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "silver",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
    "moss",
    "pale_moss",
];

/// (v283) Bloc d'une seule épaisseur de la sorte de tapis `kind`.
fn carpet_key(kind: usize) -> String {
    match CARPET_KINDS[kind] {
        "moss" => "moss_carpet".into(),
        "pale_moss" => "pale_moss_carpet".into(),
        dye => format!("carpet_{dye}"),
    }
}

/// (v283) Tapis empilés : « fais qu'on puisse les empiler comme la neige, mais différentes
/// couleurs sont possibles dans le même bloc ». De 2 à 16 épaisseurs (un tapis fait un
/// seizième de bloc : 16 font un bloc), une suite par sorte du tapis du dessus. Les sortes des
/// couches du dessous sont gardées par le monde (`World::carpet_layers`) ; sans elles, la
/// pile est toute de la sorte du dessus. On marche dessus comme sur les tapis.
fn carpet_stacks(b: &mut Builder) {
    // (Par sorte, puis par hauteur : les sortes du début ont leurs piles sous le numéro 4096,
    // celles que le raytracing voit telles quelles, voir `rt_stand_in`.)
    for (kind, name) in CARPET_KINDS.iter().enumerate() {
        for n in 2u8..=16 {
            let Some(&base) = b.r.keys.get(&carpet_key(kind)) else {
                continue;
            };
            let d = b.r.defs[base as usize].clone();
            let tex = d.tex.map(|t| b.r.textures[t as usize].clone());
            b.add(
                format!("carpet_stack:{n}:{name}"),
                format!("{} empilés", d.name),
                Shape::Panel {
                    side: 3,
                    thick: n,
                    y0: 0,
                    y1: 16,
                },
                &tex,
                PART,
            );
        }
    }
}

/// (v283) Couches empilées d'un bloc : neige fine (`h` couches de 2 seizièmes, 1 à 8) ou tapis
/// (`n` couches d'un seizième, 1 à 16, `kind` : la sorte du dessus, voir `CARPET_KINDS`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Layers {
    Snow(u8),
    Carpet { n: u8, kind: u8 },
}

impl Layers {
    /// Les couches du bloc `id`, si c'en est.
    pub fn of(id: BlockId) -> Option<Layers> {
        layer_table().0.get(id.0 as usize).copied().flatten()
    }

    /// Le bloc de ces couches (`None` : trop ou pas assez de couches).
    pub fn block(self) -> Option<BlockId> {
        layer_table().1.get(&self).copied()
    }

    /// Nombre de couches.
    pub fn count(self) -> u8 {
        match self {
            Layers::Snow(h) => h,
            Layers::Carpet { n, .. } => n,
        }
    }

    /// Couches au plus dans un bloc.
    pub fn max(self) -> u8 {
        match self {
            Layers::Snow(_) => 8,
            Layers::Carpet { .. } => 16,
        }
    }

    /// Hauteur (seizièmes de bloc).
    pub fn height(self) -> u8 {
        match self {
            Layers::Snow(h) => 2 * h,
            Layers::Carpet { n, .. } => n,
        }
    }

    /// Les mêmes couches avec une de plus (de la sorte `kind` pour un tapis), si le bloc a
    /// encore de la place.
    pub fn plus_one(self, kind: u8) -> Option<Layers> {
        if self.count() >= self.max() {
            return None;
        }
        Some(match self {
            Layers::Snow(h) => Layers::Snow(h + 1),
            Layers::Carpet { n, .. } => Layers::Carpet { n: n + 1, kind },
        })
    }

    /// Même matière (neige avec neige, tapis avec tapis).
    pub fn same_matter(self, other: Layers) -> bool {
        matches!(
            (self, other),
            (Layers::Snow(_), Layers::Snow(_)) | (Layers::Carpet { .. }, Layers::Carpet { .. })
        )
    }
}

/// (v283) Numéros de bloc que le raytracing (reflets, ombres des lumières, rayons) voit tels
/// quels : sa grille range les blocs sur 12 bits (`minelib_render::rt`).
pub const RT_IDS: usize = 4096;

/// (v283) Le bloc que le raytracing voit à la place de `id` : lui-même sous `RT_IDS` ; au-delà
/// (les dernières piles de tapis), un bloc d'avant de la même forme, de la même texture s'il y
/// en a un (une pile de tapis rouges y est une pile de tapis blancs de la même hauteur : son
/// ombre est juste, son reflet a la couleur du blanc).
pub fn rt_stand_in(id: BlockId) -> BlockId {
    if (id.0 as usize) < RT_IDS {
        return id;
    }
    // (v377) Une machine de soirée (dessinée à part, sa tête tourne) : rien dans la grille.
    if is_machine(id) {
        return BlockId::AIR;
    }
    // (v418) Poutre de scène : la case de la palette réservée à sa forme (`TRUSS_RT`).
    if is_truss(id) {
        let k = lying_wall_axis(id).map_or(0, usize::from);
        return registry().by_key(TRUSS_RT[k]).unwrap_or(BlockId::AIR);
    }
    // (v368) Muret couché : la case de la palette réservée à sa forme.
    if let Some(axis) = lying_wall_axis(id) {
        let key = LYING_WALL_RT[usize::from(axis - 1)];
        return registry().by_key(key).unwrap_or(BlockId::AIR);
    }
    static T: OnceLock<Vec<BlockId>> = OnceLock::new();
    let t = T.get_or_init(|| {
        let reg = registry();
        let low = &reg.defs[..RT_IDS.min(reg.defs.len())];
        reg.defs
            .iter()
            .enumerate()
            .skip(RT_IDS)
            .map(|(i, d)| {
                // (v377) Les machines de soirée (des milliers de blocs) : rien à chercher.
                if is_machine(BlockId(i as u16)) {
                    return BlockId::AIR;
                }
                let boxes = d.boxes();
                let same = |c: &&BlockDef| {
                    c.solid == d.solid
                        && c.full == d.full
                        && c.translucent == d.translucent
                        && c.light == d.light
                        && c.boxes() == boxes
                };
                // Même texture, sinon même famille (`carpet_stack:9:…`), sinon même forme.
                let family = d.key.rsplit_once(':').map_or(d.key.as_str(), |f| f.0);
                let pick = low
                    .iter()
                    .position(|c| same(&c) && c.tex == d.tex)
                    .or_else(|| {
                        low.iter().position(|c| {
                            same(&c) && c.key.rsplit_once(':').is_some_and(|f| f.0 == family)
                        })
                    })
                    .or_else(|| low.iter().position(|c| same(&c)));
                pick.map_or(BlockId::AIR, |i| BlockId(i as u16))
            })
            .collect()
    });
    t.get(id.0 as usize - RT_IDS).copied().unwrap_or(BlockId::AIR)
}

/// (v283) Sorte de tapis de nom `key` (`CARPET_KINDS`).
pub fn carpet_kind(key: &str) -> Option<u8> {
    CARPET_KINDS.iter().position(|k| *k == key).map(|i| i as u8)
}

/// Couches de chaque bloc, et bloc de chaque couche.
#[allow(clippy::type_complexity)]
fn layer_table() -> &'static (Vec<Option<Layers>>, HashMap<Layers, BlockId>) {
    static T: OnceLock<(Vec<Option<Layers>>, HashMap<Layers, BlockId>)> = OnceLock::new();
    T.get_or_init(|| {
        let reg = registry();
        let mut of = vec![None; reg.defs.len()];
        let mut back = HashMap::new();
        for (i, d) in reg.defs.iter().enumerate() {
            let k = d.key.as_str();
            let l = if let Some(h) = k.strip_prefix("snow_layer:") {
                h.parse().ok().map(Layers::Snow)
            } else if let Some(rest) = k.strip_prefix("carpet_stack:") {
                rest.split_once(':').and_then(|(n, kind)| {
                    Some(Layers::Carpet {
                        n: n.parse().ok()?,
                        kind: carpet_kind(kind)?,
                    })
                })
            } else {
                (0..CARPET_KINDS.len())
                    .find(|&kind| carpet_key(kind) == k)
                    .map(|kind| Layers::Carpet {
                        n: 1,
                        kind: kind as u8,
                    })
            };
            if let Some(l) = l {
                of[i] = Some(l);
                back.insert(l, BlockId(i as u16));
            }
        }
        (of, back)
    })
}

/// Fluide (eau ou lave) d'un bloc et son niveau : 8 source, 1..7 coulant (7 le plus fort,
/// à côté d'une source), 9 qui tombe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fluid {
    Water,
    Lava,
}

pub const FLUID_SOURCE: u8 = 8;
pub const FLUID_FALLING: u8 = 9;

impl Fluid {
    pub fn key(self) -> &'static str {
        match self {
            Fluid::Water => "water",
            Fluid::Lava => "lava",
        }
    }

    /// Bloc de ce fluide au niveau `level` (voir `Fluid`).
    pub fn block(self, level: u8) -> BlockId {
        let r = registry();
        let k = self.key();
        let id = match level {
            FLUID_SOURCE => r.by_key(k),
            FLUID_FALLING => r.by_key(&format!("{k}_fall")),
            l => r.by_key(&format!("{k}_flow:{}", l.clamp(1, 7))),
        };
        id.unwrap_or(BlockId::AIR)
    }
}

/// Axe d'une bûche : 0 debout (Y), 1 couchée le long de X, 2 le long de Z.
pub fn log_axis(id: BlockId) -> u8 {
    static M: OnceLock<Vec<u8>> = OnceLock::new();
    let m = M.get_or_init(|| {
        registry()
            .defs
            .iter()
            .map(|d| {
                if !d.key.starts_with("log_") {
                    0
                } else if d.key.ends_with(":x") {
                    1
                } else if d.key.ends_with(":z") {
                    2
                } else {
                    0
                }
            })
            .collect()
    });
    m.get(id.0 as usize).copied().unwrap_or(0)
}

/// Fluide et niveau du bloc (`None` : pas un fluide).
pub fn fluid(id: BlockId) -> Option<(Fluid, u8)> {
    static M: OnceLock<Vec<Option<(Fluid, u8)>>> = OnceLock::new();
    let m = M.get_or_init(|| {
        registry()
            .defs
            .iter()
            .map(|d| {
                let k = d.key.as_str();
                let (f, rest) = match k.strip_prefix("water") {
                    Some(r) => (Fluid::Water, r),
                    None => (Fluid::Lava, k.strip_prefix("lava")?),
                };
                let level = match rest {
                    "" => FLUID_SOURCE,
                    "_fall" => FLUID_FALLING,
                    r => r.strip_prefix("_flow:")?.parse().ok()?,
                };
                Some((f, level))
            })
            .collect()
    });
    m.get(id.0 as usize).copied().flatten()
}

/// (v185) Hauteur de la surface d'un fluide dans sa case (0..1), comme dans Minecraft :
/// pleine si le même fluide est juste au-dessus (`above`), sinon son niveau sur 9 (source
/// et chute : 8/9, le niveau 7 qui la suit : 7/9…). `None` : pas un fluide.
pub fn fluid_height(id: BlockId, above: BlockId) -> Option<(Fluid, f32)> {
    let (f, level) = fluid(id)?;
    if fluid(above).is_some_and(|(g, _)| g == f) {
        return Some((f, 1.0));
    }
    let amount = match level {
        FLUID_SOURCE | FLUID_FALLING => 8,
        l => l,
    };
    Some((f, amount as f32 / 9.0))
}

/// (v185) Bloc que l'eau ou la lave emporte en coulant dessus, comme dans Minecraft :
/// plantes (pas celles qui vivent sous l'eau : coraux, algues), torches, poudre et
/// composants de redstone (répéteur, comparateur, levier, boutons, crochet, plaques de
/// pression), fleurs et feuilles posées à plat. Les panneaux, échelles, portes, bannières
/// et tapis, eux, arrêtent l'eau.
pub fn washed_by_fluid(id: BlockId) -> bool {
    static M: OnceLock<Vec<bool>> = OnceLock::new();
    let m = M.get_or_init(|| {
        registry()
            .defs
            .iter()
            .map(|d| {
                let aquatic = ["coral", "seagrass", "kelp"]
                    .iter()
                    .any(|k| d.key.contains(k));
                (matches!(d.shape, Shape::Cross) && !aquatic)
                    || matches!(d.shape, Shape::Torch | Shape::WallTorch(_))
                    || [
                        "redstone_wire",
                        "repeater",
                        "comparator",
                        "lever",
                        "button_",
                        "tripwire_hook",
                        "pressure_plate_",
                        "leaf_litter",
                        "pink_petals",
                        "wildflowers",
                    ]
                    .iter()
                    .any(|k| d.key.starts_with(k))
            })
            .collect()
    });
    m.get(id.0 as usize).copied().unwrap_or(false)
}

fn fluids_and_heads(b: &mut Builder) {
    for fluid in ["water", "lava"] {
        let src = b.r.defs[b.r.keys[fluid] as usize].clone();
        let mut add = |key: String, h: u8| {
            let id = b.r.defs.len() as u16;
            b.r.defs.push(BlockDef {
                key: key.clone(),
                shape: Shape::Fluid(h),
                full: false,
                ..src.clone()
            });
            b.r.keys.insert(key, id);
        };
        for level in 1..=7u8 {
            add(format!("{fluid}_flow:{level}"), level * 2);
        }
        add(format!("{fluid}_fall"), 16);
    }
    // Barrière à fluides : comme la barrière (invisible, se casse seulement en créatif),
    // mais on la traverse ; seuls l'eau et la lave s'y arrêtent.
    let barrier = b.r.defs[b.r.keys["barrier"] as usize].clone();
    let id = b.r.defs.len() as u16;
    b.r.defs.push(BlockDef {
        key: "fluid_barrier".into(),
        name: "barrière à fluides".into(),
        solid: false,
        ..barrier
    });
    b.r.keys.insert("fluid_barrier".into(), id);
    // Nénuphar : on peut marcher dessus.
    // Pot de fleurs : dessus = le bord (texture à trou) ; « dessous » = ses parois
    // intérieures, plus foncées (le maillage y ajoute la terre, plus bas que le bord).
    // Dessous plein (la texture du pot a un trou au milieu), parois intérieures foncées.
    let dark = b.tex(&TexSrc::Tint("hardened_clay", [150, 100, 85]));
    if let Some(&i) = b.r.keys.get("flower_pot") {
        b.r.defs[i as usize].tex[2] = dark;
    }
    if let Some(&i) = b.r.keys.get("lily_pad") {
        b.r.defs[i as usize].solid = true;
    }
    // Bûches couchées (le long de X ou de Z) : posées contre un mur, ou importées.
    for (log, _) in LOGS.iter() {
        let Some(&i) = b.r.keys.get(*log) else {
            continue;
        };
        let base = b.r.defs[i as usize].clone();
        for axis in ["x", "z"] {
            let key = format!("{log}:{axis}");
            let id = b.r.defs.len() as u16;
            b.r.defs.push(BlockDef {
                key: key.clone(),
                ..base.clone()
            });
            b.r.keys.insert(key, id);
        }
    }
    // Têtes contre un mur (côté du mur : 0 +X, 1 −X, 4 +Z, 5 −Z).
    let skull = b.r.defs[b.r.keys["skull"] as usize].clone();
    for (side, min, max) in [
        (0u8, [8u8, 4, 4], [16u8, 12, 12]),
        (1, [0, 4, 4], [8, 12, 12]),
        (4, [4, 4, 8], [12, 12, 16]),
        (5, [4, 4, 0], [12, 12, 8]),
    ] {
        let key = format!("skull:wall:{side}");
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: key.clone(),
            shape: Shape::Box { min, max },
            ..skull.clone()
        });
        b.r.keys.insert(key, id);
    }
    // Blocs récents des cartes importées (coraux, lanternes, bougies…), avec les
    // textures du pack quand il les a.
    let lit = |c: [u8; 3], solid: bool| Props {
        full: false,
        solid,
        target: true,
        cull_same: false,
        light: Some(c),
        translucent: false,
    };
    for c in ["brain", "bubble", "fire", "horn", "tube"] {
        for dead in ["", "dead_"] {
            for fan in ["", "_fan"] {
                let t: &'static str = Box::leak(format!("{dead}{c}_coral{fan}").into_boxed_str());
                b.add(
                    format!("plant:{t}"),
                    "corail".into(),
                    Shape::Cross,
                    &[p(t), p(t), p(t)],
                    DECOR,
                );
            }
        }
    }
    for (k, t) in [
        ("crimson_roots", "crimson_roots"),
        ("warped_roots", "warped_roots"),
        ("cave_vines", "twisting_vines_plant"),
    ] {
        b.add(
            format!("plant:{k}"),
            "plante".into(),
            Shape::Cross,
            &[p(t), p(t), p(t)],
            DECOR,
        );
    }
    for (k, n, t, c) in [
        ("lantern", "lanterne", "lantern", [255u8, 200, 120]),
        (
            "soul_lantern",
            "lanterne des âmes",
            "spirit_lantern",
            [120, 220, 255],
        ),
    ] {
        for (hang, min, max) in [
            ("", [5u8, 0, 5], [11u8, 9, 11]),
            (":hanging", [5, 1, 5], [11, 10, 11]),
        ] {
            b.add(
                format!("{k}{hang}"),
                n.into(),
                Shape::Box { min, max },
                &[p(t), p(t), p(t)],
                lit(c, true),
            );
        }
    }
    // Chaîne verticale (au-dessus des lanternes suspendues) : maillons de la texture de
    // la lanterne des âmes.
    b.add(
        "chain".into(),
        "chaîne".into(),
        Shape::Box {
            min: [6, 0, 6],
            max: [10, 16, 10],
        },
        &[
            p("spirit_lantern"),
            p("spirit_lantern"),
            p("spirit_lantern"),
        ],
        DECOR,
    );
    b.add(
        "candle".into(),
        "bougie".into(),
        Shape::Box {
            min: [7, 0, 7],
            max: [9, 6, 9],
        },
        &[
            TexSrc::Flat([240, 225, 190]),
            TexSrc::Flat([235, 220, 185]),
            TexSrc::Flat([240, 225, 190]),
        ],
        lit([255, 190, 110], false),
    );
    b.add(
        "decorated_pot".into(),
        "pot décoré".into(),
        Shape::Box {
            min: [1, 0, 1],
            max: [15, 16, 15],
        },
        &[p("hardened_clay"), p("hardened_clay"), p("hardened_clay")],
        PART,
    );
    b.add(
        "scaffolding".into(),
        "échafaudage".into(),
        Shape::Cube,
        &[
            p("scaffolding_top"),
            p("scaffolding_side"),
            p("scaffolding_bottom"),
        ],
        FOLIAGE,
    );
    b.add(
        "redstone_wire".into(),
        "fil d'énergie".into(),
        Shape::Box {
            min: [0, 0, 0],
            max: [16, 1, 16],
        },
        &[
            TexSrc::Tint("energy_dust_dot", [200, 30, 25]),
            TexSrc::Tint("energy_dust_dot", [200, 30, 25]),
            TexSrc::Tint("energy_dust_dot", [200, 30, 25]),
        ],
        DECOR,
    );
    // Têtes : le bloc garde sa forme (on s'y cogne, on le vise), mais c'est la tête
    // dessinée pixel par pixel avec son skin qui se voit (`heads` du jeu), toutes les
    // têtes (celle du skin par défaut du jeu comprise). `…:tex` : têtes des cartes
    // converties avant la v157 (leur rotation est dans `tetes.txt`).
    for key in [
        "skull",
        "skull:wall:0",
        "skull:wall:1",
        "skull:wall:4",
        "skull:wall:5",
    ] {
        let i = b.r.keys[key] as usize;
        b.r.defs[i].hidden = true;
        let base = b.r.defs[i].clone();
        let k = format!("{key}:tex");
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: k.clone(),
            hidden: true,
            ..base
        });
        b.r.keys.insert(k, id);
    }
    // Trappes fermées (dessous 3 / plafond 2) qui savent de quel côté elles se relèvent
    // (charnière : 0 +X, 1 −X, 4 +Z, 5 −Z), choisi à la pose comme dans Minecraft.
    for kind in ["trapdoor", "iron_trapdoor"] {
        for half in [2u8, 3] {
            let base = b.r.defs[b.r.keys[&format!("{kind}:{half}")] as usize].clone();
            for hinge in [0u8, 1, 4, 5] {
                let key = format!("{kind}:{half}:{hinge}");
                let id = b.r.defs.len() as u16;
                b.r.defs.push(BlockDef {
                    key: key.clone(),
                    ..base.clone()
                });
                b.r.keys.insert(key, id);
            }
        }
    }
    // Portes ouvertes dont les gonds sont de l'autre côté (battant droit d'une double
    // porte) : `…:m`, texture retournée.
    let doors: Vec<BlockDef> =
        b.r.defs
            .iter()
            .filter(|d| d.key.starts_with("door_") && !d.key.ends_with(":m"))
            .cloned()
            .collect();
    for d in doors {
        let k = format!("{}:m", d.key);
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: k.clone(),
            ..d
        });
        b.r.keys.insert(k, id);
    }
    // Pots de fleurs garnis : `flower_pot:<plante>` (une plante en croix dedans).
    let pot = b.r.defs[b.r.keys["flower_pot"] as usize].clone();
    let plants: Vec<String> =
        b.r.defs
            .iter()
            .filter(|d| d.key.starts_with("plant:") && pottable(&d.key))
            .map(|d| d.key.clone())
            .collect();
    for plant in plants {
        let k = format!("flower_pot:{plant}");
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: k.clone(),
            ..pot.clone()
        });
        b.r.keys.insert(k, id);
    }
    // Portes ouvertes, gonds du côté habituel : `…:o` (le maillage sait ainsi où sont les
    // gonds, donc la poignée ; `…:m` : ouverte, gonds de l'autre côté). Ajoutées en
    // dernier : les numéros des blocs d'avant ne changent pas.
    let doors: Vec<BlockDef> =
        b.r.defs
            .iter()
            .filter(|d| d.key.starts_with("door_") && !d.key.ends_with(":m"))
            .cloned()
            .collect();
    for d in doors {
        let k = format!("{}:o", d.key);
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: k.clone(),
            ..d
        });
        b.r.keys.insert(k, id);
    }
    // (v157) Têtes au sol tournées comme dans Minecraft : `skull:r1` … `skull:r15` (16e de
    // tour ; `skull` = 0, le visage vers le nord, 4 vers l'est). Ajoutées en dernier.
    let skull = b.r.defs[b.r.keys["skull"] as usize].clone();
    for r in 1..16u8 {
        let k = format!("skull:r{r}");
        let id = b.r.defs.len() as u16;
        b.r.defs.push(BlockDef {
            key: k.clone(),
            ..skull.clone()
        });
        b.r.keys.insert(k, id);
    }
}

/// Pose d'un bloc « tête » : `Some((false, r))` au sol, tournée de `r` seizièmes de tour
/// (0 : visage vers le nord, 4 vers l'est, comme Minecraft) ; `Some((true, côté))` contre un
/// mur (côté du mur : 0 +X, 1 −X, 4 +Z, 5 −Z). `None` : pas une tête.
pub fn skull_pose(id: BlockId) -> Option<(bool, u8)> {
    let key = id.def().key.as_str();
    let rest = key.strip_prefix("skull")?;
    let rest = rest.strip_suffix(":tex").unwrap_or(rest);
    if rest.is_empty() {
        return Some((false, 0));
    }
    if let Some(r) = rest.strip_prefix(":r") {
        return r.parse::<u8>().ok().filter(|r| *r < 16).map(|r| (false, r));
    }
    rest.strip_prefix(":wall:")
        .and_then(|s| s.parse::<u8>().ok())
        .filter(|s| matches!(s, 0 | 1 | 4 | 5))
        .map(|s| (true, s))
}

/// Bloc « tête » de cette pose (voir `skull_pose`).
pub fn skull_block(wall: bool, n: u8) -> BlockId {
    let key = match (wall, n & 15) {
        (true, s) => format!("skull:wall:{s}"),
        (false, 0) => "skull".to_string(),
        (false, r) => format!("skull:r{r}"),
    };
    registry().by_key(&key).unwrap_or(BlockId::AIR)
}

/// Plante qu'on peut mettre dans un pot (pas les plantes de deux blocs, ni le blé, la
/// toile, la canne).
pub fn pottable(key: &str) -> bool {
    key.starts_with("plant:")
        && !key.contains("_lower")
        && !key.contains("_upper")
        && !matches!(key, "plant:wheat" | "plant:web" | "plant:reeds")
}

/// Plante d'un pot garni (`flower_pot:<plante>`).
pub fn potted_plant(id: BlockId) -> Option<BlockId> {
    let k = id.def().key.strip_prefix("flower_pot:")?;
    registry().by_key(k)
}

/// Rotation (en seizièmes, autour du centre) du repère de base « mur en +Z » vers le mur `d`.
pub fn wall_rot(d: u8, p: [u8; 2]) -> [u8; 2] {
    let (x, z) = (p[0], p[1]);
    match d {
        0 => [z, 16 - x],
        1 => [16 - z, x],
        5 => [16 - x, 16 - z],
        _ => [x, z],
    }
}

/// Correspondance des identifiants numériques Minecraft (1.12 et avant) → blocs.
fn legacy_table(b: &mut Builder) {
    let k = |b: &Builder, key: &str| -> u16 {
        *b.r.keys
            .get(key)
            .unwrap_or_else(|| panic!("clé de bloc inconnue : {key}"))
    };
    // Torches murales (meta 1 à 4 : penchée vers est, ouest, sud, nord).
    for (meta, wall) in [(1u8, 1u8), (2, 0), (3, 5), (4, 4)] {
        let id = k(b, &format!("wall_torch:{wall}"));
        b.legacy(50, meta, id);
    }
    let simple: &[(u16, &str)] = &[
        (0, "air"),
        (2, "grass"),
        (4, "cobblestone"),
        (7, "bedrock"),
        (8, "water"),
        (9, "water"),
        (10, "lava"),
        (11, "lava"),
        (13, "gravel"),
        (14, "gold_ore"),
        (15, "iron_ore"),
        (16, "coal_ore"),
        (19, "sponge"),
        (20, "glass"),
        (21, "diamond_ore"),
        (22, "lapis_block"),
        (23, "dispenser"),
        (25, "noteblock"),
        (29, "piston"),
        (33, "piston"),
        (34, "piston"),
        (41, "gold_block"),
        (42, "iron_block"),
        (45, "brick"),
        (46, "tnt"),
        (47, "bookshelf"),
        (48, "cobblestone_mossy"),
        (49, "obsidian"),
        (50, "torch"),
        (52, "iron_bars"),
        (54, "chest"),
        (56, "diamond_ore"),
        (57, "diamond_block"),
        (58, "crafting_table"),
        (61, "furnace"),
        (62, "furnace"),
        (63, "sign"),
        (70, "pressure_plate_stone"),
        (72, "pressure_plate_wood"),
        (73, "diamond_ore"),
        (74, "diamond_ore"),
        (79, "ice"),
        (80, "snow"),
        (81, "cactus"),
        (82, "clay"),
        (83, "plant:reeds"),
        (84, "jukebox"),
        (86, "pumpkin"),
        (87, "netherrack"),
        (88, "soul_sand"),
        (89, "glowstone"),
        (91, "jack_o_lantern"),
        (92, "cake"),
        (93, "repeater"),
        (94, "repeater"),
        (97, "stone"),
        (101, "iron_bars"),
        (102, "pane"),
        (103, "melon"),
        (110, "mycelium"),
        (111, "lily_pad"),
        (112, "nether_brick"),
        (113, "fence_nether"),
        (116, "enchanting_table"),
        (117, "brewing_stand"),
        (118, "cauldron"),
        (121, "end_bricks"),
        (123, "lamp_off"),
        (124, "lamp_on"),
        (129, "diamond_ore"),
        (130, "chest"),
        (133, "emerald_block"),
        (137, "command_block"),
        (140, "flower_pot"),
        (144, "skull"),
        (145, "anvil"),
        (146, "chest"),
        (147, "pressure_plate_stone"),
        (148, "pressure_plate_stone"),
        (149, "comparator"),
        (150, "comparator"),
        (151, "daylight_detector"),
        (152, "redstone_block"),
        (153, "diamond_ore"),
        (154, "hopper"),
        (158, "dispenser"),
        (165, "slime"),
        (166, "barrier"),
        (169, "sea_lantern"),
        (170, "hay"),
        (172, "hardened_clay"),
        (173, "coal_block"),
        (174, "packed_ice"),
        (178, "daylight_detector"),
        (198, "end_rod"),
        (201, "purpur"),
        (202, "purpur"),
        (204, "purpur"),
        (206, "end_bricks"),
        (208, "grass_path"),
        (210, "command_block"),
        (211, "command_block"),
        (212, "ice"),
        (213, "magma"),
        (214, "nether_wart_block"),
        (215, "red_nether_brick"),
        (216, "bone_block"),
        (217, "air"),
        (218, "observer"),
        (255, "command_block"),
        (60, "farmland"),
        (66, "rail"),
        (27, "rail"),
        (28, "rail"),
        (157, "rail"),
        (69, "lever"),
        (30, "plant:web"),
        (32, "plant:deadbush"),
        (37, "plant:dandelion"),
        (39, "plant:mushroom_brown"),
        (40, "plant:mushroom_red"),
        (59, "plant:wheat"),
        (141, "plant:wheat"),
        (142, "plant:wheat"),
        (207, "plant:wheat"),
        (115, "plant:wheat"),
        (6, "plant:sapling"),
        (26, "bed"),
    ];
    for &(id, key) in simple {
        let v = k(b, key);
        b.legacy_all(id, v);
    }
    // Têtes (avant 1.13) : méta & 7 = 1 au sol (sa rotation est dans l'entité de bloc,
    // `Rot`), 2..5 contre un mur, tournée vers le nord, le sud, l'ouest, l'est.
    for meta in 0u8..16 {
        let key = match meta & 7 {
            2 => "skull:wall:4",
            3 => "skull:wall:5",
            4 => "skull:wall:0",
            5 => "skull:wall:1",
            _ => "skull",
        };
        let v = k(b, key);
        b.legacy(144, meta, v);
    }
    // Sans équivalent : fil, feu, portails, redstone… → rien.
    for id in [
        36u16, 51, 55, 75, 76, 90, 104, 105, 119, 120, 122, 127, 132, 138, 199, 200, 209,
    ] {
        b.legacy_all(id, 0);
    }
    let stone_variants = [
        "stone",
        "stone_granite",
        "stone_granite_smooth",
        "stone_diorite",
        "stone_diorite_smooth",
        "stone_andesite",
        "stone_andesite_smooth",
    ];
    for (m, key) in stone_variants.iter().enumerate() {
        let v = k(b, key);
        b.legacy(1, m as u8, v);
    }
    for (m, key) in ["dirt", "coarse_dirt", "podzol"].iter().enumerate() {
        let v = k(b, key);
        b.legacy(3, m as u8, v);
    }
    for (m, w) in PLANKS.iter().enumerate() {
        let v = k(b, w);
        b.legacy(5, m as u8, v);
        let v = k(b, &format!("slab:{w}:bottom"));
        b.legacy(126, m as u8, v);
        let v = k(b, &format!("slab:{w}:top"));
        b.legacy(126, m as u8 | 8, v);
        let v = k(b, w);
        b.legacy(125, m as u8, v);
        b.legacy(125, m as u8 | 8, v);
    }
    for (m, key) in ["sand", "red_sand"].iter().enumerate() {
        let v = k(b, key);
        b.legacy(12, m as u8, v);
    }
    // Bûches et feuilles (méta & 3 = essence, le reste = axe / décomposition).
    for meta in 0u8..16 {
        let (w1, w2) = ((meta & 3) as usize, 4 + (meta & 1) as usize);
        let v = k(b, LOGS[w1].0);
        b.legacy(17, meta, v);
        let v = k(b, LOGS[w2.min(5)].0);
        b.legacy(162, meta, v);
        let v = k(b, &format!("leaves_{}", WOODS[w1]));
        b.legacy(18, meta, v);
        let v = k(b, &format!("leaves_{}", WOODS[w2.min(5)]));
        b.legacy(161, meta, v);
    }
    for (m, key) in ["sandstone", "sandstone_carved", "sandstone_smooth"]
        .iter()
        .enumerate()
    {
        let v = k(b, key);
        b.legacy(24, m as u8, v);
    }
    for (m, key) in [
        "red_sandstone",
        "red_sandstone_carved",
        "red_sandstone_smooth",
    ]
    .iter()
    .enumerate()
    {
        let v = k(b, key);
        b.legacy(179, m as u8, v);
    }
    for meta in 0u8..16 {
        let i = meta as usize;
        let pairs = [
            (35u16, format!("wool_{}", DYES[i])),
            (159, format!("clay_{}", DYES[i])),
            (95, format!("glass_{}", DYES[i])),
            (160, format!("pane_{}", DYES[i])),
            (171, format!("carpet_{}", DYES[i])),
            (251, format!("concrete_{}", DYES[i])),
            (252, format!("concrete_powder_{}", DYES[i])),
        ];
        for (id, key) in pairs {
            let v = k(b, &key);
            b.legacy(id, meta, v);
        }
    }
    for i in 0..16u16 {
        let v = k(b, &format!("shulker_{}", DYES[i as usize]));
        b.legacy_all(219 + i, v);
        let v = k(b, &format!("glazed_{}", DYES[i as usize]));
        b.legacy_all(235 + i, v);
    }
    // Dalles de pierre (méta & 7 = matériau, & 8 = moitié haute) et doubles dalles.
    let slab_mats = [
        "smooth_stone",
        "sandstone",
        "planks_oak",
        "cobblestone",
        "brick",
        "stonebrick",
        "nether_brick",
        "quartz",
    ];
    for (m, mat) in slab_mats.iter().enumerate() {
        let v = k(b, &format!("slab:{mat}:bottom"));
        b.legacy(44, m as u8, v);
        let v = k(b, &format!("slab:{mat}:top"));
        b.legacy(44, m as u8 | 8, v);
        let v = k(b, mat);
        b.legacy(43, m as u8, v);
    }
    for (meta, key) in [
        (8u8, "smooth_stone"),
        (9, "sandstone_smooth"),
        (15, "quartz"),
    ] {
        let v = k(b, key);
        b.legacy(43, meta, v);
    }
    for meta in 0u8..16 {
        let half = if meta & 8 != 0 { "top" } else { "bottom" };
        let v = k(b, &format!("slab:red_sandstone:{half}"));
        b.legacy(182, meta, v);
        let v = k(b, &format!("slab:purpur:{half}"));
        b.legacy(205, meta, v);
        let v = k(b, "red_sandstone");
        b.legacy(181, meta, v);
    }
    // Escaliers : méta & 3 = 0 est, 1 ouest, 2 sud, 3 nord ; & 4 = retourné.
    let stairs: &[(u16, &str)] = &[
        (53, "planks_oak"),
        (67, "cobblestone"),
        (108, "brick"),
        (109, "stonebrick"),
        (114, "nether_brick"),
        (128, "sandstone"),
        (134, "planks_spruce"),
        (135, "planks_birch"),
        (136, "planks_jungle"),
        (156, "quartz"),
        (163, "planks_acacia"),
        (164, "planks_big_oak"),
        (180, "red_sandstone"),
        (203, "purpur"),
    ];
    for &(id, mat) in stairs {
        for meta in 0u8..16 {
            let dir = [0u8, 1, 2, 3][(meta & 3) as usize];
            let top = meta & 4 != 0;
            let v = k(
                b,
                &format!("stairs:{mat}:{dir}:{}", if top { "top" } else { "bottom" }),
            );
            b.legacy(id, meta, v);
        }
    }
    for (m, key) in [
        "stonebrick",
        "stonebrick_mossy",
        "stonebrick_cracked",
        "stonebrick_carved",
    ]
    .iter()
    .enumerate()
    {
        let v = k(b, key);
        b.legacy(98, m as u8, v);
    }
    for meta in 0u8..16 {
        let key = match meta {
            1 => "quartz_chiseled",
            2..=4 => "quartz_pillar",
            _ => "quartz",
        };
        let v = k(b, key);
        b.legacy(155, meta, v);
        let v = k(
            b,
            ["prismarine", "prismarine_bricks", "prismarine_dark"][(meta as usize).min(2)],
        );
        b.legacy(168, meta, v);
        let v = k(
            b,
            if meta & 1 == 1 {
                "wall_cobblestone_mossy"
            } else {
                "wall_cobblestone"
            },
        );
        b.legacy(139, meta, v);
    }
    let fences: &[(u16, &str)] = &[
        (85, "fence_oak"),
        (188, "fence_spruce"),
        (189, "fence_birch"),
        (190, "fence_jungle"),
        (191, "fence_big_oak"),
        (192, "fence_acacia"),
    ];
    for &(id, key) in fences {
        let v = k(b, key);
        b.legacy_all(id, v);
    }
    // Portillons : comme une clôture.
    for (id, key) in [
        (107u16, "fence_oak"),
        (183, "fence_spruce"),
        (184, "fence_birch"),
        (185, "fence_jungle"),
        (186, "fence_big_oak"),
        (187, "fence_acacia"),
    ] {
        let v = k(b, key);
        b.legacy_all(id, v);
    }
    // Côté contre lequel est posé un objet mural, d'après sa direction (2 nord, 3 sud, 4 ouest, 5 est).
    let wall_side = |facing: u8| -> u8 {
        match facing {
            2 => 4, // tourné vers le nord : contre la face sud (+Z)
            3 => 5,
            4 => 0,
            _ => 1,
        }
    };
    for meta in 0u8..16 {
        let side = wall_side(meta & 7);
        for (id, key) in [
            (65u16, format!("ladder:{side}")),
            (68, format!("wall_sign:{side}")),
            (177, format!("banner_white:{side}")),
        ] {
            let v = k(b, &key);
            b.legacy(id, meta, v);
        }
        let v = k(b, "banner_white:5");
        b.legacy(176, meta, v);
        // Boutons : 0 plafond, 1 est (contre −X), 2 ouest, 3 sud, 4 nord, 5 sol.
        for (id, mat) in [(77u16, "button_stone"), (143, "button_wood")] {
            let key = match meta & 7 {
                0 => format!("{mat}:ceiling"),
                1 => format!("{mat}:1"),
                2 => format!("{mat}:0"),
                3 => format!("{mat}:5"),
                4 => format!("{mat}:4"),
                _ => format!("{mat}:floor"),
            };
            let v = k(b, &key);
            b.legacy(id, meta, v);
        }
        // Crochet : 0 sud, 1 ouest, 2 nord, 3 est (direction) → contre la face opposée.
        let side = [5u8, 0, 4, 1][(meta & 3) as usize];
        let v = k(b, &format!("tripwire_hook:{side}"));
        b.legacy(131, meta, v);
        // Lianes : bits 1 sud, 2 ouest, 4 nord, 8 est.
        let side = if meta & 1 != 0 {
            4
        } else if meta & 2 != 0 {
            1
        } else if meta & 4 != 0 {
            5
        } else {
            0
        };
        let v = k(b, &format!("vine:{side}"));
        b.legacy(106, meta, v);
        // Trappes : méta & 3 = 0 nord, 1 sud, 2 ouest, 3 est ; & 4 ouverte ; & 8 moitié haute.
        for (id, kind) in [(96u16, "trapdoor"), (167, "iron_trapdoor")] {
            let side = if meta & 4 != 0 {
                [4u8, 5, 0, 1][(meta & 3) as usize]
            } else if meta & 8 != 0 {
                2
            } else {
                3
            };
            let v = k(b, &format!("{kind}:{side}"));
            b.legacy(id, meta, v);
        }
        // Neige en couches.
        let v = k(b, &format!("snow_layer:{}", (meta & 7) + 1));
        b.legacy(78, meta, v);
    }
    // Herbes, fleurs, plantes doubles.
    for (meta, key) in [
        (0u8, "plant:deadbush"),
        (1, "plant:tallgrass"),
        (2, "plant:fern"),
    ] {
        let v = k(b, key);
        b.legacy(31, meta, v);
    }
    let flowers = [
        "rose",
        "blue_orchid",
        "allium",
        "houstonia",
        "tulip_red",
        "tulip_orange",
        "tulip_white",
        "tulip_pink",
        "oxeye_daisy",
    ];
    for (meta, f) in flowers.iter().enumerate() {
        let v = k(b, &format!("plant:{f}"));
        b.legacy(38, meta as u8, v);
    }
    let doubles = [
        "sunflower",
        "lilac",
        "double_grass",
        "double_fern",
        "rose_bush",
        "peony",
    ];
    for (meta, d) in doubles.iter().enumerate() {
        let v = k(b, &format!("plant:{d}_lower"));
        b.legacy(175, meta as u8, v);
    }
    // Moitié haute (méta ≥ 8) : l'espèce est dans le bloc du dessous ; herbe haute par défaut,
    // corrigée lors de la conversion.
    for meta in 8u8..16 {
        let v = k(b, "plant:double_grass_upper");
        b.legacy(175, meta, v);
    }
    // Portes : bas (méta < 8) & 3 = 0 est, 1 sud, 2 ouest, 3 nord, & 4 ouverte ; haut : voir conversion.
    for (id, d) in [
        (64u16, "wood"),
        (71, "iron"),
        (193, "spruce"),
        (194, "birch"),
        (195, "jungle"),
        (196, "acacia"),
        (197, "dark_oak"),
    ] {
        for meta in 0u8..8 {
            let v = k(
                b,
                &format!("door_{d}:lower:{}", door_side(meta & 3, meta & 4 != 0)),
            );
            b.legacy(id, meta, v);
        }
        for meta in 8u8..16 {
            let v = k(b, &format!("door_{d}:upper:1"));
            b.legacy(id, meta, v);
        }
    }
}

/// Côté occupé par une porte fermée selon sa direction (0 est, 1 sud, 2 ouest, 3 nord),
/// ou par une porte ouverte (tournée d'un quart de tour).
pub fn door_side(facing: u8, open: bool) -> u8 {
    let closed = [1u8, 5, 0, 4][facing as usize & 3];
    if open {
        [5u8, 0, 4, 1][facing as usize & 3]
    } else {
        closed
    }
}

/// Matériau d'un nom d'essence moderne (`oak`, `dark_oak`, `mangrove`…) → index dans WOODS.
pub fn wood_index(name: &str) -> usize {
    match name {
        "spruce" => 1,
        "birch" => 2,
        "jungle" | "bamboo" => 3,
        "acacia" | "mangrove" | "cherry" | "crimson" => 4,
        "dark_oak" | "warped" | "pale_oak" => 5,
        _ => 0,
    }
}

pub fn wood_key(i: usize) -> &'static str {
    WOODS[i.min(5)]
}

pub fn planks_key(i: usize) -> &'static str {
    PLANKS[i.min(5)]
}

pub fn log_key(i: usize) -> &'static str {
    LOGS[i.min(5)].0
}

pub fn door_key(i: usize) -> &'static str {
    DOORS[i.min(6)]
}

/// (v179) Essences de bois récentes qui ont leurs planches, escaliers, dalles et clôture
/// (et, sauf le bambou, leurs bûches et leurs feuilles) : nom de Minecraft.
pub const NEW_WOODS: [&str; 6] = [
    "mangrove", "cherry", "bamboo", "crimson", "warped", "pale_oak",
];

/// (v179) Texture du pack `n` si le pack l'a, sinon `fallback`.
fn or(n: &'static str, fallback: TexSrc) -> TexSrc {
    TexSrc::Or(n, Box::new(fallback))
}

/// Nom de texture fait à l'exécution, gardé pour toujours (registre construit une fois).
fn leak(s: String) -> &'static str {
    Box::leak(s.into_boxed_str())
}

/// (v179) Blocs récents des cartes importées (Minecraft 1.17 et après) qui n'avaient pas
/// d'équivalent et devenaient un bloc approché (ardoise des abîmes en andésite claire, mousse
/// en herbe, cuivre en béton orange…) : ardoise des abîmes, tuf, roche noire, boue, cuivre,
/// basalte, mousse, calcite, coraux, champignons géants, bambou, grenouillères, ateliers,
/// feu de camp, lichen, nouvelles essences de bois, lumières invisibles, et les murets des
/// pierres qui n'en avaient pas. Chacun prend la texture du pack s'il l'a, sinon une texture
/// proche teintée ou une couleur. Ajoutés à la fin : les numéros d'avant ne bougent pas.
fn recent_blocks(b: &mut Builder) {
    let tint = |n: &'static str, c: [u8; 3]| TexSrc::Tint(n, c);
    // Bloc plein, avec ses dalles et escaliers (`shapes`) et son muret (`wall`).
    let material = |b: &mut Builder, m: &Mat, shapes: bool, wall: bool| {
        b.cube(m, SOLID);
        if shapes {
            b.shapes(m);
        }
        if wall {
            b.add(
                format!("wall_{}", m.key),
                format!("muret de {}", m.name),
                Shape::Post(PostKind::Wall),
                &m.tex,
                PART,
            );
        }
    };
    let lit = |props: Props, c: [u8; 3]| Props {
        light: Some(c),
        ..props
    };

    // Ardoise des abîmes.
    let deep = [100, 100, 108];
    material(
        b,
        &mat(
            "deepslate",
            "ardoise des abîmes",
            or("deepslate_top", tint("stone", deep)),
            or("deepslate", tint("stone", deep)),
            or("deepslate_top", tint("stone", deep)),
        ),
        false,
        false,
    );
    for (k, n, fallback, shapes) in [
        (
            "cobbled_deepslate",
            "pierre d'ardoise des abîmes",
            tint("cobblestone", [110, 110, 118]),
            true,
        ),
        (
            "polished_deepslate",
            "ardoise des abîmes polie",
            tint("stone_andesite_smooth", [96, 96, 104]),
            true,
        ),
        (
            "deepslate_bricks",
            "briques d'ardoise des abîmes",
            tint("stonebrick", [104, 104, 112]),
            true,
        ),
        (
            "deepslate_tiles",
            "carreaux d'ardoise des abîmes",
            tint("stonebrick", [88, 88, 94]),
            true,
        ),
        (
            "cracked_deepslate_bricks",
            "briques d'ardoise des abîmes fissurées",
            tint("stonebrick_cracked", [104, 104, 112]),
            false,
        ),
        (
            "cracked_deepslate_tiles",
            "carreaux d'ardoise des abîmes fissurés",
            tint("stonebrick_cracked", [88, 88, 94]),
            false,
        ),
        (
            "chiseled_deepslate",
            "ardoise des abîmes sculptée",
            tint("stonebrick_carved", [96, 96, 104]),
            false,
        ),
    ] {
        material(b, &mat1(k, n, or(k, fallback)), shapes, shapes);
    }
    let reinforced = tint("stonebrick_carved", [80, 86, 84]);
    material(
        b,
        &mat(
            "reinforced_deepslate",
            "ardoise des abîmes renforcée",
            or("reinforced_deepslate_top", reinforced.clone()),
            or("reinforced_deepslate_side", reinforced.clone()),
            or("reinforced_deepslate_bottom", reinforced),
        ),
        false,
        false,
    );

    // Tuf.
    let tuff = [205, 206, 192];
    for (k, n, fallback, shapes) in [
        ("tuff", "tuf", tint("stone_andesite", tuff), true),
        (
            "polished_tuff",
            "tuf poli",
            tint("stone_andesite_smooth", tuff),
            true,
        ),
        (
            "tuff_bricks",
            "briques de tuf",
            tint("stonebrick", [175, 176, 162]),
            true,
        ),
    ] {
        material(b, &mat1(k, n, or(k, fallback)), shapes, shapes);
    }
    for (k, n, top) in [
        ("chiseled_tuff", "tuf sculpté", "chiseled_tuff_top"),
        (
            "chiseled_tuff_bricks",
            "briques de tuf sculptées",
            "chiseled_tuff_bricks_top",
        ),
    ] {
        let fallback = tint("stonebrick_carved", [175, 176, 162]);
        let top = or(top, tint("stone_andesite_smooth", tuff));
        material(
            b,
            &mat(k, n, top.clone(), or(k, fallback), top),
            false,
            false,
        );
    }

    // Roche noire.
    let black = [64, 58, 70];
    let blackstone = or("blackstone", tint("cobblestone", black));
    material(
        b,
        &mat(
            "blackstone",
            "roche noire",
            or("blackstone_top", blackstone.clone()),
            blackstone.clone(),
            or("blackstone_top", blackstone),
        ),
        true,
        true,
    );
    for (k, n, fallback, shapes) in [
        (
            "polished_blackstone",
            "roche noire polie",
            tint("stone_andesite_smooth", [70, 64, 76]),
            true,
        ),
        (
            "polished_blackstone_bricks",
            "briques de roche noire polie",
            tint("stonebrick", [76, 70, 82]),
            true,
        ),
        (
            "cracked_polished_blackstone_bricks",
            "briques de roche noire polie fissurées",
            tint("stonebrick_cracked", [76, 70, 82]),
            false,
        ),
        (
            "chiseled_polished_blackstone",
            "roche noire polie sculptée",
            tint("stonebrick_carved", [76, 70, 82]),
            false,
        ),
        (
            "gilded_blackstone",
            "roche noire dorée",
            tint("cobblestone", [96, 76, 52]),
            false,
        ),
    ] {
        material(b, &mat1(k, n, or(k, fallback)), shapes, shapes);
    }

    // Boue.
    material(
        b,
        &mat1("mud", "boue", or("mud", tint("gravel", [120, 112, 116]))),
        false,
        false,
    );
    material(
        b,
        &mat1(
            "packed_mud",
            "boue compactée",
            or("packed_mud", TexSrc::Flat([142, 107, 80])),
        ),
        false,
        false,
    );
    material(
        b,
        &mat1(
            "mud_bricks",
            "briques de boue",
            or("mud_bricks", tint("stonebrick", [230, 176, 134])),
        ),
        true,
        true,
    );

    // Cuivre : quatre états (neuf, exposé, érodé, oxydé) ; le cuivre ciré est le même à
    // l'œil.
    for (prefix, fr, c) in [
        ("", "", [192u8, 108, 80]),
        ("exposed_", " exposé", [161, 125, 103]),
        ("weathered_", " érodé", [109, 145, 107]),
        ("oxidized_", " oxydé", [82, 162, 132]),
    ] {
        let bright = c.map(|v| (v as u32 * 115 / 100).min(255) as u8);
        let block: &'static str = if prefix.is_empty() {
            "copper_block"
        } else {
            leak(format!("{prefix}copper"))
        };
        material(
            b,
            &mat1(
                block,
                &format!("bloc de cuivre{fr}"),
                or(block, tint("iron_block", bright)),
            ),
            false,
            false,
        );
        let cut = leak(format!("{prefix}cut_copper"));
        material(
            b,
            &mat1(
                cut,
                &format!("cuivre taillé{fr}"),
                or(cut, tint("iron_block", bright)),
            ),
            true,
            false,
        );
        let chiseled = leak(format!("{prefix}chiseled_copper"));
        material(
            b,
            &mat1(
                chiseled,
                &format!("cuivre sculpté{fr}"),
                or(chiseled, tint("stonebrick_carved", c)),
            ),
            false,
            false,
        );
        // Grille : on voit à travers (comme le feuillage).
        let grate = leak(format!("{prefix}copper_grate"));
        b.cube(
            &mat1(
                grate,
                &format!("grille de cuivre{fr}"),
                or(grate, tint("iron_bars", bright)),
            ),
            FOLIAGE,
        );
    }
    for (k, n, fallback) in [
        (
            "raw_copper_block",
            "bloc de cuivre brut",
            tint("iron_block", [210, 130, 100]),
        ),
        (
            "raw_iron_block",
            "bloc de fer brut",
            TexSrc::Pack("iron_block"),
        ),
        (
            "raw_gold_block",
            "bloc d'or brut",
            TexSrc::Pack("gold_block"),
        ),
    ] {
        material(b, &mat1(k, n, or(k, fallback)), false, false);
    }

    // Basalte.
    let basalt = tint("stone", [80, 80, 86]);
    let (basalt_top, basalt_side) = (
        or("basalt_top", basalt.clone()),
        or("basalt_side", basalt.clone()),
    );
    material(
        b,
        &mat(
            "basalt",
            "basalte",
            basalt_top.clone(),
            basalt_side.clone(),
            basalt_top.clone(),
        ),
        false,
        false,
    );
    material(
        b,
        &mat(
            "polished_basalt",
            "basalte poli",
            or("polished_basalt_top", basalt_top.clone()),
            or("polished_basalt_side", basalt_side),
            or("polished_basalt_top", basalt_top),
        ),
        false,
        false,
    );
    material(
        b,
        &mat1(
            "smooth_basalt",
            "basalte lisse",
            or("smooth_basalt", tint("stone", [84, 84, 90])),
        ),
        false,
        false,
    );

    // Mousse (blocs et tapis).
    let moss = or("moss_block", TexSrc::Flat([89, 109, 45]));
    let pale_moss = or("pale_moss_block", TexSrc::Flat([107, 114, 104]));
    material(
        b,
        &mat1("moss_block", "bloc de mousse", moss.clone()),
        false,
        false,
    );
    material(
        b,
        &mat1("pale_moss_block", "bloc de mousse pâle", pale_moss.clone()),
        false,
        false,
    );
    // (v283) Avec leur hitbox, comme les tapis de laine.
    for (k, n, t) in [
        ("moss_carpet", "tapis de mousse", moss),
        ("pale_moss_carpet", "tapis de mousse pâle", pale_moss),
    ] {
        b.add(
            k.into(),
            n.into(),
            Shape::Panel {
                side: 3,
                thick: 1,
                y0: 0,
                y1: 16,
            },
            &t3(t),
            PART,
        );
    }

    // Pierres et minéraux.
    let amethyst = or("amethyst_block", TexSrc::Flat([133, 97, 191]));
    for (k, n, t) in [
        (
            "calcite",
            "calcite",
            or("calcite", TexSrc::Pack("stone_diorite_smooth")),
        ),
        (
            "dripstone_block",
            "bloc de spéléothème",
            or("dripstone_block", TexSrc::Flat([134, 107, 92])),
        ),
        ("amethyst_block", "bloc d'améthyste", amethyst.clone()),
        (
            "budding_amethyst",
            "améthyste bourgeonnante",
            or("budding_amethyst", amethyst),
        ),
        (
            "quartz_bricks",
            "briques de quartz",
            or("quartz_bricks", TexSrc::Pack("quartz_block_side")),
        ),
        (
            "netherite_block",
            "bloc de netherite",
            or("netherite_block", tint("iron_block", [80, 72, 72])),
        ),
    ] {
        material(b, &mat1(k, n, t), false, false);
    }
    let debris = tint("hellrock", [130, 110, 100]);
    material(
        b,
        &mat(
            "ancient_debris",
            "débris antiques",
            or("ancient_debris_top", debris.clone()),
            or("ancient_debris_side", debris.clone()),
            or("ancient_debris_top", debris),
        ),
        false,
        false,
    );
    let lode = TexSrc::Pack("stonebrick_carved");
    material(
        b,
        &mat(
            "lodestone",
            "magnétite",
            or("lodestone_top", lode.clone()),
            or("lodestone_side", lode.clone()),
            or("lodestone_top", lode),
        ),
        false,
        false,
    );
    b.add(
        "tinted_glass".into(),
        "verre teinté".into(),
        Shape::Cube,
        &t3(or("tinted_glass", TexSrc::Glass([44, 38, 52], 0))),
        Props {
            full: false,
            cull_same: true,
            translucent: true,
            ..PART
        },
    );

    // Blocs de corail (vivants et morts).
    for (c, fr, rgb) in [
        ("tube", "tubulaire", [49u8, 87, 206]),
        ("brain", "cerveau", [207, 91, 159]),
        ("bubble", "bulles", [165, 26, 162]),
        ("fire", "de feu", [163, 35, 46]),
        ("horn", "corné", [216, 199, 66]),
    ] {
        let alive = leak(format!("{c}_coral_block"));
        let dead = leak(format!("dead_{c}_coral_block"));
        let grey = [
            (130 + rgb[0] as u32 / 16) as u8,
            (123 + rgb[1] as u32 / 16) as u8,
            (119 + rgb[2] as u32 / 16) as u8,
        ];
        material(
            b,
            &mat1(
                alive,
                &format!("bloc de corail {fr}"),
                or(alive, TexSrc::Flat(rgb)),
            ),
            false,
            false,
        );
        material(
            b,
            &mat1(
                dead,
                &format!("bloc de corail {fr} mort"),
                or(dead, TexSrc::Flat(grey)),
            ),
            false,
            false,
        );
    }

    // Champignons géants.
    for (k, n, rgb) in [
        (
            "brown_mushroom_block",
            "bloc de champignon brun",
            [149u8, 111, 81],
        ),
        (
            "red_mushroom_block",
            "bloc de champignon rouge",
            [200, 46, 45],
        ),
        ("mushroom_stem", "pied de champignon", [203, 196, 185]),
    ] {
        material(b, &mat1(k, n, or(k, TexSrc::Flat(rgb))), false, false);
    }

    // Bambou.
    let bamboo = tint("hay_block_side", [170, 200, 110]);
    material(
        b,
        &mat(
            "bamboo_block",
            "bloc de bambou",
            or("bamboo_block_top", TexSrc::Pack("hay_block_top")),
            or("bamboo_block", bamboo.clone()),
            or("bamboo_block_top", TexSrc::Pack("hay_block_top")),
        ),
        false,
        false,
    );
    material(
        b,
        &mat(
            "stripped_bamboo_block",
            "bloc de bambou écorcé",
            or("stripped_bamboo_block_top", TexSrc::Pack("hay_block_top")),
            or("stripped_bamboo_block", TexSrc::Pack("hay_block_side")),
            or("stripped_bamboo_block_top", TexSrc::Pack("hay_block_top")),
        ),
        false,
        false,
    );
    material(
        b,
        &mat1(
            "bamboo_mosaic",
            "mosaïque de bambou",
            or("bamboo_mosaic", tint("planks_birch", [252, 247, 166])),
        ),
        true,
        false,
    );

    // Grenouillères (lumière).
    for (k, n, rgb, light) in [
        (
            "ochre_froglight",
            "grenouillère ocre",
            [251u8, 245, 207],
            [255u8, 236, 170],
        ),
        (
            "verdant_froglight",
            "grenouillère verdoyante",
            [229, 244, 228],
            [200, 255, 200],
        ),
        (
            "pearlescent_froglight",
            "grenouillère perlée",
            [246, 232, 240],
            [255, 214, 240],
        ),
    ] {
        let top = or(leak(format!("{k}_top")), TexSrc::Flat(rgb));
        let side = or(leak(format!("{k}_side")), TexSrc::Flat(rgb));
        b.cube(&mat(k, n, top.clone(), side, top), lit(SOLID, light));
    }

    // Ateliers et ruches.
    for (k, n, top, side, bottom, wood) in [
        (
            "loom",
            "métier à tisser",
            "loom_top",
            "loom_front",
            "loom_bottom",
            "planks_oak",
        ),
        (
            "composter",
            "composteur",
            "composter_top",
            "composter_side",
            "composter_bottom",
            "planks_oak",
        ),
        (
            "fletching_table",
            "table d'archerie",
            "fletching_table_top",
            "fletching_table_front",
            "planks_birch",
            "planks_birch",
        ),
        (
            "cartography_table",
            "table de cartographie",
            "cartography_table_top",
            "cartography_table_side1",
            "planks_big_oak",
            "planks_big_oak",
        ),
        (
            "smithing_table",
            "table de forgeron",
            "smithing_table_top",
            "smithing_table_front",
            "smithing_table_bottom",
            "planks_big_oak",
        ),
        (
            "beehive",
            "ruche",
            "beehive_end",
            "beehive_front",
            "beehive_end",
            "planks_birch",
        ),
        (
            "bee_nest",
            "nid d'abeilles",
            "bee_nest_top",
            "bee_nest_front",
            "bee_nest_bottom",
            "planks_birch",
        ),
        (
            "target",
            "cible",
            "target_top",
            "target_side",
            "target_top",
            "hay_block_side",
        ),
    ] {
        let w = TexSrc::Pack(wood);
        let bottom = if bottom.starts_with("planks") {
            w.clone()
        } else {
            or(bottom, w.clone())
        };
        b.cube(&mat(k, n, or(top, w.clone()), or(side, w), bottom), SOLID);
    }

    // Feu de camp : bûches basses (7 seizièmes), qui éclairent quand il brûle.
    let camp = [
        or("campfire_log_lit", TexSrc::Pack("log_oak")),
        or("campfire_log", TexSrc::Pack("log_oak")),
        TexSrc::Pack("log_oak_top"),
    ];
    let low = Shape::Panel {
        side: 3,
        thick: 7,
        y0: 0,
        y1: 16,
    };
    b.add(
        "campfire".into(),
        "feu de camp".into(),
        low,
        &camp,
        lit(PART, [255, 170, 80]),
    );
    b.add(
        "campfire:off".into(),
        "feu de camp éteint".into(),
        low,
        &[
            or("campfire_log", TexSrc::Pack("log_oak")),
            or("campfire_log", TexSrc::Pack("log_oak")),
            TexSrc::Pack("log_oak_top"),
        ],
        PART,
    );

    // Nouvelles essences : planches (escaliers, dalles, clôture), bûches debout et
    // couchées (écorcées aussi), bois (écorce sur toutes les faces), feuilles.
    for (w, fr, planks) in [
        (
            "mangrove",
            "palétuvier",
            tint("planks_oak", [184, 105, 157]),
        ),
        ("cherry", "cerisier", TexSrc::Flat([226, 178, 172])),
        ("bamboo", "bambou", tint("planks_birch", [252, 247, 166])),
        ("crimson", "carmin", tint("planks_oak", [159, 93, 229])),
        ("warped", "biscornu", tint("planks_oak", [68, 203, 255])),
        ("pale_oak", "chêne pâle", TexSrc::Flat([228, 217, 213])),
    ] {
        let planks = or(leak(format!("{w}_planks")), planks);
        let m = mat1(
            leak(format!("planks_{w}")),
            &format!("planches de {fr}"),
            planks.clone(),
        );
        material(b, &m, true, false);
        b.add(
            format!("fence_{w}"),
            format!("clôture de {fr}"),
            Shape::Post(PostKind::Fence),
            &t3(planks.clone()),
            PART,
        );
        if w == "bamboo" {
            continue;
        }
        // Tiges (carmin, biscornu) au lieu de bûches, hyphes au lieu de bois.
        let log = if matches!(w, "crimson" | "warped") {
            "stem"
        } else {
            "log"
        };
        let (bark_tint, top_tint) = match w {
            "mangrove" => ([150, 120, 110], [200, 120, 110]),
            "cherry" => ([110, 80, 100], [230, 170, 170]),
            "crimson" => ([200, 80, 110], [200, 90, 120]),
            "warped" => ([110, 170, 170], [90, 190, 190]),
            _ => ([200, 190, 190], [235, 225, 220]),
        };
        let bark = or(leak(format!("{w}_{log}")), tint("log_oak", bark_tint));
        let top = or(
            leak(format!("{w}_{log}_top")),
            tint("log_oak_top", top_tint),
        );
        let stripped_bark = or(leak(format!("stripped_{w}_{log}")), planks.clone());
        let stripped_top = or(leak(format!("stripped_{w}_{log}_top")), planks.clone());
        for (key, side, end) in [
            (format!("log_{w}"), &bark, &top),
            (format!("log_stripped_{w}"), &stripped_bark, &stripped_top),
        ] {
            let name = if key.contains("stripped") {
                format!("bûche de {fr} écorcée")
            } else {
                format!("bûche de {fr}")
            };
            for axis in ["", ":x", ":z"] {
                b.add(
                    format!("{key}{axis}"),
                    name.clone(),
                    Shape::Cube,
                    &[end.clone(), side.clone(), end.clone()],
                    SOLID,
                );
            }
        }
        b.add(
            format!("wood_{w}"),
            format!("bois de {fr}"),
            Shape::Cube,
            &t3(bark),
            SOLID,
        );
        b.add(
            format!("wood_stripped_{w}"),
            format!("bois de {fr} écorcé"),
            Shape::Cube,
            &t3(stripped_bark),
            SOLID,
        );
    }
    for (k, n, t) in [
        (
            "leaves_mangrove",
            "feuilles de palétuvier",
            or("mangrove_leaves", TexSrc::Pack("leaves_oak")),
        ),
        (
            "leaves_cherry",
            "feuilles de cerisier",
            or("cherry_leaves", TexSrc::Flat([234, 173, 197])),
        ),
        (
            "leaves_pale_oak",
            "feuilles de chêne pâle",
            or("pale_oak_leaves", TexSrc::Flat([106, 117, 105])),
        ),
        (
            "leaves_azalea",
            "feuilles d'azalée",
            or("azalea_leaves", TexSrc::Pack("leaves_oak")),
        ),
        (
            "leaves_flowering_azalea",
            "feuilles d'azalée fleurie",
            or("flowering_azalea_leaves", TexSrc::Pack("leaves_oak")),
        ),
    ] {
        b.cube(&mat1(k, n, t), FOLIAGE);
    }

    // Lichen lumineux et résine : plaques fines contre une face (6 côtés : 0 +X, 1 −X,
    // 2 plafond, 3 sol, 4 +Z, 5 −Z), comme les lianes.
    for (k, n, t, light) in [
        (
            "glow_lichen",
            "lichen lumineux",
            or("glow_lichen", tint("vine", [200, 230, 210])),
            Some([26u8, 32, 30]),
        ),
        (
            "resin_clump",
            "amas de résine",
            or("resin_clump", tint("web", [255, 150, 60])),
            None,
        ),
    ] {
        for side in 0u8..6 {
            b.add(
                format!("{k}:{side}"),
                n.into(),
                Shape::Panel {
                    side,
                    thick: 1,
                    y0: 0,
                    y1: 16,
                },
                &t3(t.clone()),
                Props { light, ..DECOR },
            );
        }
    }
    // Plantes en croix.
    for (k, fallback) in [
        ("pale_hanging_moss", tint("vine", [150, 160, 150])),
        ("hanging_roots", TexSrc::Pack("deadbush")),
        ("firefly_bush", TexSrc::Pack("deadbush")),
    ] {
        b.add(
            format!("plant:{k}"),
            "plante".into(),
            Shape::Cross,
            &t3(or(k, fallback)),
            DECOR,
        );
    }
    // Tapis de feuilles et de fleurs, à plat sur le sol.
    for (k, n, fallback) in [
        (
            "leaf_litter",
            "litière de feuilles",
            TexSrc::Pack("deadbush"),
        ),
        (
            "pink_petals",
            "pétales roses",
            TexSrc::Pack("flower_tulip_pink"),
        ),
        (
            "wildflowers",
            "fleurs sauvages",
            TexSrc::Pack("flower_dandelion"),
        ),
    ] {
        b.add(
            k.into(),
            n.into(),
            Shape::Panel {
                side: 3,
                thick: 1,
                y0: 0,
                y1: 16,
            },
            &t3(or(k, fallback)),
            DECOR,
        );
    }
    // Paratonnerre : tige fine debout, ou couchée le long de X ou de Z.
    let rod = or("lightning_rod", tint("iron_block", [210, 125, 95]));
    for (k, min, max) in [
        ("lightning_rod", [7u8, 0, 7], [9u8, 16, 9]),
        ("lightning_rod:x", [0, 7, 7], [16, 9, 9]),
        ("lightning_rod:z", [7, 7, 0], [9, 9, 16]),
    ] {
        b.add(
            k.into(),
            "paratonnerre".into(),
            Shape::Box { min, max },
            &t3(rod.clone()),
            PART,
        );
    }
    // Lumière invisible des cartes (niveau de Minecraft regroupé en 4, 8, 12, 15) : on la
    // traverse et on ne la vise pas.
    // Pas de texture, comme la barrière.
    let air = TexSrc::Flat([0, 0, 0]);
    for level in [4u8, 8, 12, 15] {
        let v = (4.0 * (4.0f32 / 3.0).powi(level as i32)).min(255.0);
        let rgb = [v as u8, (v * 0.96) as u8, (v * 0.9) as u8];
        b.add(
            format!("light:{level}"),
            "lumière".into(),
            Shape::Invisible,
            &t3(air.clone()),
            Props {
                full: false,
                solid: false,
                target: false,
                cull_same: false,
                light: Some(rgb),
                translucent: false,
            },
        );
    }

    // Murets des pierres qui n'en avaient pas (les cartes les mettaient en muret de pierre).
    for m in [
        "stone_granite",
        "stone_diorite",
        "stone_andesite",
        "stonebrick",
        "stonebrick_mossy",
        "brick",
        "sandstone",
        "red_sandstone",
        "nether_brick",
        "red_nether_brick",
        "end_bricks",
        "prismarine",
    ] {
        let Some(&i) = b.r.keys.get(m) else {
            continue;
        };
        let d = b.r.defs[i as usize].clone();
        let tex = d.tex.map(|t| b.r.textures[t as usize].clone());
        b.add(
            format!("wall_{m}"),
            format!("muret de {}", d.name),
            Shape::Post(PostKind::Wall),
            &tex,
            PART,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v283) Neige fine de 1 à 8 couches, tapis de 1 à 16 couches de chacune des 18 sortes :
    /// un bloc pour chaque, aller et retour ; les piles sont à la fin du registre (les blocs
    /// d'avant gardent leur numéro) ; on marche sur les tapis.
    #[test]
    fn snow_and_carpets_stack_up_to_a_whole_block() {
        let reg = registry();
        for h in 1..=8u8 {
            let b = Layers::Snow(h).block().unwrap();
            assert_eq!(reg.defs[b.0 as usize].key, format!("snow_layer:{h}"));
            assert_eq!(Layers::of(b), Some(Layers::Snow(h)));
            assert_eq!(Layers::Snow(h).height(), 2 * h);
        }
        assert_eq!(Layers::Snow(8).plus_one(0), None);
        assert_eq!(Layers::Snow(3).plus_one(5), Some(Layers::Snow(4)));
        let first_stack = reg.by_key("carpet_stack:2:white").unwrap();
        let last_before = reg.by_key("wall_prismarine").unwrap();
        assert!(first_stack.0 > last_before.0);
        for kind in 0..CARPET_KINDS.len() as u8 {
            for n in 1..=16u8 {
                let l = Layers::Carpet { n, kind };
                let b = l.block().unwrap_or_else(|| panic!("{l:?}"));
                assert_eq!(Layers::of(b), Some(l));
                assert_eq!(b.def().boxes(), vec![([0, 0, 0], [16, n, 16])]);
                assert!(b.def().solid && b.def().target, "{}", b.def().key);
                assert_eq!(l.height(), n);
            }
        }
        assert_eq!(
            Layers::of(reg.by_key("carpet_red").unwrap()),
            Some(Layers::Carpet { n: 1, kind: 14 })
        );
        assert_eq!(
            Layers::of(reg.by_key("pale_moss_carpet").unwrap()),
            Some(Layers::Carpet { n: 1, kind: 17 })
        );
        let top = Layers::Carpet { n: 16, kind: 3 };
        assert_eq!(top.plus_one(4), None);
        assert_eq!(
            Layers::Carpet { n: 15, kind: 3 }.plus_one(4),
            Some(Layers::Carpet { n: 16, kind: 4 })
        );
        assert!(Layers::Snow(2).same_matter(Layers::Snow(7)));
        assert!(!Layers::Snow(2).same_matter(top));
        assert_eq!(Layers::of(BlockId::STONE), None);
        assert_eq!(reg.by_key("snow_layer:1").unwrap().def().name, "couche de neige");
    }

    #[test]
    fn flower_pots_hold_plants() {
        let r = registry();
        let rose = r.by_key("plant:rose").unwrap();
        let pot = r.by_key("flower_pot:plant:rose").unwrap();
        assert_eq!(potted_plant(pot), Some(rose));
        assert_eq!(
            pot.def().boxes(),
            r.by_key("flower_pot").unwrap().def().boxes()
        );
        assert!(r.by_key("flower_pot:plant:wheat").is_none());
        assert!(r.by_key("flower_pot:plant:brain_coral").is_some());
    }

    /// (v281) Dalles et escaliers retirés : 47 matériaux (ceux que Viendax a nommés et ceux du
    /// même ordre) ; leurs blocs restent à leur numéro (les mondes les enregistrent par numéro)
    /// et donnent leur bloc plein ; les matériaux de construction gardent les leurs.
    #[test]
    fn incoherent_slabs_and_stairs_are_retired_but_keep_their_numbers() {
        let reg = registry();
        let mut retired = std::collections::BTreeSet::new();
        let mut blocks = 0;
        for (i, d) in reg.defs.iter().enumerate() {
            if let Some(base) = retired_shape_base(BlockId(i as u16)) {
                let material = d.key.split(':').nth(1).unwrap_or_default();
                assert_eq!(reg.defs[base.0 as usize].key, material);
                retired.insert(material.to_string());
                blocks += 1;
            }
        }
        // (Par matériau : deux dalles, quatre dalles debout, huit escaliers.)
        assert_eq!((retired.len(), blocks), (47, 47 * 14), "{retired:?}");
        for m in [
            "tnt", "water", "lava", "coal_ore", "diamond_ore", "leaves_oak", "leaves_birch",
            "bedrock", "furnace", "shulker_red", "nether_wart_block",
        ] {
            assert!(retired.contains(m), "{m}");
        }
        for m in [
            "stone", "planks_oak", "log_oak", "glass", "sand", "grass", "wool_red",
            "concrete_red", "glazed_red", "hay", "quartz", "cut_copper", "tuff",
        ] {
            assert!(!retired.contains(m), "{m}");
            assert!(reg.by_key(&format!("slab:{m}:bottom")).is_some(), "{m}");
        }
        // Les blocs retirés sont toujours là (ceux déjà posés restent tels quels).
        for key in ["slab:tnt:bottom", "slab:tnt:top", "stairs:leaves_oak:3:top"] {
            let b = reg.by_key(key).unwrap();
            assert_eq!(reg.defs[b.0 as usize].key, key);
            assert!(retired_shape_base(b).is_some());
        }
        assert_eq!(retired_shape_base(reg.by_key("tnt").unwrap()), None);
    }

    #[test]
    fn stairs_turn_corners_like_minecraft() {
        // Seul : marche droite.
        assert_eq!(
            stairs_connected(0, false, |_, _| None),
            stairs_boxes(0, false)
        );
        // Derrière (côté haut, +X), un escalier tourné vers +Z : coin extérieur, la marche
        // n'est plus qu'un quart.
        let outer = stairs_connected(0, false, |dx, dz| {
            ((dx, dz) == (1, 0)).then_some((2, false))
        });
        assert_eq!(
            outer,
            vec![([0, 0, 0], [16, 8, 16]), ([8, 8, 8], [16, 16, 16])]
        );
        // Devant (−X), un escalier tourné vers +Z : coin intérieur, marche en L.
        let inner = stairs_connected(0, false, |dx, dz| {
            ((dx, dz) == (-1, 0)).then_some((2, false))
        });
        assert_eq!(
            inner,
            vec![
                ([0, 0, 0], [16, 8, 16]),
                ([8, 8, 0], [16, 16, 16]),
                ([0, 8, 8], [8, 16, 16])
            ]
        );
        // Moitiés différentes (haut / bas) : pas de coin.
        let other = stairs_connected(0, false, |dx, dz| ((dx, dz) == (1, 0)).then_some((2, true)));
        assert_eq!(other, stairs_boxes(0, false));
        // Escalier du haut (à l'envers) : même coin, marche en bas.
        let up = stairs_connected(0, true, |dx, dz| ((dx, dz) == (1, 0)).then_some((3, true)));
        assert_eq!(up[1], ([8, 0, 0], [16, 8, 8]));
    }

    #[test]
    fn base_ids_are_stable() {
        let r = registry();
        assert_eq!(r.by_key("air"), Some(BlockId::AIR));
        assert_eq!(r.by_key("stone"), Some(BlockId::STONE));
        assert_eq!(r.by_key("torch"), Some(BlockId::TORCH));
        assert_eq!(r.by_key("wool_white"), Some(BlockId::WOOL));
        assert_eq!(r.by_key("barrier"), Some(BlockId(30)));
        println!("{} blocs, {} textures", r.len(), r.textures.len());
        // (v377) 3 888 de plus : les machines de soirée (un bloc par réglage : programme,
        // couleur, face, sens). Rien ne limite ce nombre sous 65 536 (au-delà de 4 096, le
        // raytracing prend un remplaçant : `rt_stand_in`). (v447) 4 320 de plus : les
        // programmes 6 à 25 de la lyre (12 442 blocs).
        assert!(r.len() > 500 && r.len() < 12_600, "{} blocs", r.len());
        assert!(r.textures.len() < 1024);
    }

    #[test]
    fn legacy_lookup() {
        let r = registry();
        let name = |id: u16, meta: u8| r.get(r.legacy(id, meta).unwrap()).key.clone();
        assert_eq!(name(251, 14), "concrete_red");
        assert_eq!(name(44, 9), "slab:sandstone:top");
        assert_eq!(name(128, 2), "stairs:sandstone:2:bottom");
        assert_eq!(name(5, 5), "planks_big_oak");
        assert_eq!(name(166, 0), "barrier");
        assert_eq!(name(1, 4), "stone_diorite_smooth");
        assert_eq!(name(188, 0), "fence_spruce");
        assert!(r.get(r.legacy(166, 0).unwrap()).solid);
        assert!(!r.get(r.legacy(31, 1).unwrap()).solid);
    }
}

#[cfg(test)]
mod lying_wall_tests {
    use super::*;

    #[test]
    fn every_wall_lies_along_x_or_z_and_stands_back_up() {
        let reg = registry();
        let walls: Vec<BlockId> = (0..reg.defs.len())
            .map(|i| BlockId(i as u16))
            .filter(|id| matches!(id.def().shape, Shape::Post(PostKind::Wall)))
            .collect();
        assert!(walls.len() >= 20, "{} murets", walls.len());
        for &w in &walls {
            assert_eq!(lying_wall_axis(w), None);
            assert_eq!(standing_wall(w), w);
            for axis in [1u8, 2] {
                let l = lying_wall(w, axis).unwrap_or_else(|| panic!("{}", w.def().key));
                let d = l.def();
                assert_eq!(lying_wall_axis(l), Some(axis));
                assert_eq!(standing_wall(l), w);
                assert_eq!(lying_wall(l, 3 - axis), lying_wall(w, 3 - axis));
                assert_eq!((d.name.as_str(), d.tex), (w.def().name.as_str(), w.def().tex));
                assert!(d.solid && !d.full && d.target);
                // Centré dans sa case, sur toute sa longueur.
                let b = d.boxes();
                let want = if axis == 1 {
                    ([0, 4, 4], [16, 12, 12])
                } else {
                    ([4, 4, 0], [12, 12, 16])
                };
                assert_eq!(b, vec![want], "{}", d.key);
                // Après tous les blocs d'avant : leurs numéros ne changent pas.
                assert!(l.0 as usize >= RT_IDS);
            }
        }
        // Rien d'autre n'est un muret couché (bûches, paratonnerre couchés…).
        for k in ["log_oak:x", "lightning_rod:z", "stone"] {
            let id = reg.by_key(k).unwrap();
            assert_eq!(lying_wall_axis(id), None, "{k}");
            assert_eq!(standing_wall(id), id);
            assert_eq!(lying_wall(id, 1), None);
        }
        // Les cases du raytracing réservées : jamais posées, jamais visibles.
        for k in LYING_WALL_RT {
            let d = reg.by_key(k).unwrap().def();
            assert!(matches!(d.shape, Shape::Air | Shape::Invisible), "{k}");
        }
    }

    /// (v376) « Fais que le muret que je vise se connecte horizontalement et verticalement
    /// vers les murets présents ; pareil si le muret est droit et que j'en colle un
    /// horizontalement à côté » : un muret couché va jusqu'aux murets voisins (debout ou
    /// couchés) sur ses flancs, dessus et dessous ; un muret debout va jusqu'au muret couché
    /// posé à côté de lui, de la section de la poutre. Rien vers un bloc qui n'est pas un
    /// muret (un muret couché), et la forme sert à tout (dessin, visée, collisions).
    #[test]
    fn walls_reach_the_walls_next_to_them_lying_or_standing() {
        let reg = registry();
        let stone = reg.by_key("stone").unwrap();
        let up = reg.by_key("wall_cobblestone").unwrap();
        let mossy = reg.by_key("wall_cobblestone_mossy").unwrap();
        let (lx, lz) = (lying_wall(up, 1).unwrap(), lying_wall(mossy, 2).unwrap());
        assert!(is_wall(up) && is_wall(lx) && is_wall(lz) && !is_wall(stone));
        let around = |at: &[((i32, i32, i32), BlockId)]| {
            let at = at.to_vec();
            move |dx: i32, dy: i32, dz: i32| {
                at.iter()
                    .find(|(p, _)| *p == (dx, dy, dz))
                    .map_or(BlockId::AIR, |(_, b)| *b)
            }
        };
        let beam_x = ([0, 4, 4], [16, 12, 12]);
        // Seul : sa poutre.
        assert_eq!(shape_boxes(lx, around(&[])), vec![beam_x]);
        // Comme sur la capture : un muret couché, un poteau dessous, un autre muret couché
        // sur son flanc : il descend jusqu'au poteau et va jusqu'à la poutre voisine.
        let got = shape_boxes(lx, around(&[((0, -1, 0), up), ((0, 0, 1), lz)]));
        assert_eq!(got, vec![beam_x, wall_stub(4), wall_stub(3)]);
        // De tous les côtés, avec des murets de toutes sortes ; dans son axe, rien de plus (ses
        // bouts touchent déjà le bord).
        let all = [
            ((1, 0, 0), up),
            ((-1, 0, 0), lz),
            ((0, 0, 1), up),
            ((0, 0, -1), lx),
            ((0, 1, 0), lz),
            ((0, -1, 0), lx),
        ];
        let got = shape_boxes(lx, around(&all));
        assert_eq!(got, vec![beam_x, wall_stub(4), wall_stub(5), wall_stub(2), wall_stub(3)]);
        // Le long de Z : ses flancs sont en X.
        let got = shape_boxes(lz, around(&all));
        let beam_z = ([4, 4, 0], [12, 12, 16]);
        assert_eq!(got, vec![beam_z, wall_stub(0), wall_stub(1), wall_stub(2), wall_stub(3)]);
        // Pas vers un bloc plein, ni vers une clôture.
        let fence = reg.by_key("fence_oak").unwrap();
        let got = shape_boxes(lx, around(&[((0, 0, 1), stone), ((0, 1, 0), fence)]));
        assert_eq!(got, vec![beam_x]);
        // Un muret debout : vers un muret couché à côté, un bout de poutre (8 × 8, de 4 à
        // 12 de haut) ; vers un muret debout ou un bloc plein, son bras de toujours.
        let post = post_center(PostKind::Wall);
        let got = shape_boxes(up, around(&[((1, 0, 0), lx), ((0, 0, -1), lz), ((-1, 0, 0), up)]));
        let mut want = vec![post, wall_stub(0)];
        want.extend(post_arms(PostKind::Wall, 1));
        want.push(wall_stub(5));
        assert_eq!(got, want);
        // Les bouts se rejoignent au bord des cases : celui du muret debout touche la face de
        // sa case, là où commence la poutre (ou le bout) du voisin.
        for side in 0..6u8 {
            let (lo, hi) = wall_stub(side);
            let axis = usize::from(side / 2);
            assert_eq!(if side % 2 == 0 { hi[axis] } else { lo[axis] }, if side % 2 == 0 { 16 } else { 0 });
            for k in (0..3).filter(|k| *k != axis) {
                assert_eq!((lo[k], hi[k]), (4, 12), "côté {side}");
            }
        }
        // Une clôture ne va pas vers un muret couché.
        assert_eq!(shape_boxes(fence, around(&[((1, 0, 0), lx)])).len(), 1);
    }

    /// (v376) « Ajoute une poutre structurelle de scène avec les mêmes propriétés que les
    /// murets, sauf qu'elle est en partie transparente » : un muret de plus (son poteau, ses
    /// variantes couchées, ses raccords avec tous les murets), tout à la fin du registre (les
    /// numéros des blocs d'avant ne changent pas), dont la texture est un treillis : des tubes,
    /// du vide entre eux, le même dessin debout et couché.
    #[test]
    fn the_stage_truss_is_a_wall_one_sees_through() {
        let reg = registry();
        let truss = reg.by_key("truss").unwrap();
        let (tx, tz) = (reg.by_key("truss:x").unwrap(), reg.by_key("truss:z").unwrap());
        // (v377) Juste avant les machines de soirée, ajoutées après elle.
        let n = usize::from(reg.by_key("lyre").unwrap().0);
        assert_eq!([truss.0, tx.0, tz.0].map(usize::from), [n - 3, n - 2, n - 1]);
        // Les murets couchés d'avant (v368) sont juste avant elle : rien n'a bougé.
        assert!(lying_wall_axis(BlockId((n - 4) as u16)).is_some());
        let d = truss.def();
        assert_eq!(d.name, "poutre de scène");
        assert!(matches!(d.shape, Shape::Post(PostKind::Wall)));
        assert!(d.solid && !d.full && d.target && !d.translucent);
        assert!(is_wall(truss) && is_truss(truss) && is_truss(tx) && is_truss(tz));
        assert!(!is_truss(reg.by_key("wall_cobblestone").unwrap()));
        assert_eq!((lying_wall(truss, 1), lying_wall(truss, 2)), (Some(tx), Some(tz)));
        assert_eq!((standing_wall(tx), lying_wall_axis(tz)), (truss, Some(2)));
        assert_eq!(tx.def().tex, d.tex);
        assert!(matches!(reg.textures[d.tex[1] as usize], TexSrc::Truss));
        // Elle se raccorde aux murets de pierre comme eux entre eux.
        let stone_wall = reg.by_key("wall_cobblestone").unwrap();
        let got = shape_boxes(tx, |dx, dy, dz| match (dx, dy, dz) {
            (0, -1, 0) => stone_wall,
            (0, 0, 1) => tz,
            _ => BlockId::AIR,
        });
        assert_eq!(got, vec![([0, 4, 4], [16, 12, 12]), wall_stub(4), wall_stub(3)]);
        // Le raytracing la voit sous la forme d'un muret d'avant.
        for id in [truss, tx, tz] {
            let s = rt_stand_in(id);
            assert!(s != BlockId::AIR && (s.0 as usize) < RT_IDS, "{}", id.def().key);
        }
        // Le treillis : des membrures sur les bords du poteau et de la poutre (pixels 4 et
        // 11), dans les deux sens ; du vide entre les tubes ; le même tourné d'un quart de tour.
        let (mut full, mut empty) = (0, 0);
        for y in 0..16 {
            for x in 0..16 {
                assert_eq!(truss_pixel(x, y).is_some(), truss_pixel(y, x).is_some());
                if x == 4 || x == 11 || y == 4 || y == 11 {
                    assert!(truss_pixel(x, y).is_some(), "membrure en {x}, {y}");
                }
                match truss_pixel(x, y) {
                    Some(_) => full += 1,
                    None => empty += 1,
                }
            }
        }
        assert!(empty > 90 && full > 90, "{full} pleins, {empty} vides");
        // Ce que montre le poteau (colonnes 4 à 11) : du vide entre ses deux membrures.
        let seen: usize = (0..16)
            .map(|y| (5..11).filter(|x| truss_pixel(*x, y).is_none()).count())
            .sum();
        assert!(seen >= 40, "{seen} pixels vides sur une face du poteau");
    }

    /// (v388) Le haut-parleur : un bloc plein à la fin du registre (après la poutre noire),
    /// tenu dans la liste des blocs de son chunk (on les retrouve sans parcourir le monde).
    /// (v447) Après lui, les programmes 6 à 25 de la lyre (`more_lyre_programs`). (v498) Puis le
    /// recycleur.
    #[test]
    fn the_speaker_is_a_full_block_at_the_end() {
        let reg = registry();
        let sp = reg.by_key("speaker").unwrap();
        // (v498) Puis le recycleur de la scie, le dernier.
        let recycler = reg.by_key("recycler").unwrap();
        assert_eq!(usize::from(recycler.0) + 1, reg.defs.len());
        assert_eq!(
            usize::from(sp.0) + 1 + usize::from(MORE_LYRE_STATES),
            usize::from(recycler.0)
        );
        assert_eq!(sp.0, reg.by_key("truss_black:z").unwrap().0 + 1);
        let d = sp.def();
        assert_eq!(d.name, "haut-parleur");
        assert!(d.full && d.solid && d.target && d.light.is_none() && !d.hidden);
        assert!(is_speaker(sp) && !is_speaker(BlockId::STONE));
        assert!(matches!(reg.textures[d.tex[1] as usize], TexSrc::Speaker(1)));
        assert!(matches!(reg.textures[d.tex[0] as usize], TexSrc::Speaker(0)));
        let s = rt_stand_in(sp);
        assert!(s != BlockId::AIR && (s.0 as usize) < RT_IDS);
    }

    /// (v387) La poutre de scène noire : à la fin du registre (rien d'avant ne bouge), la même
    /// poutre que l'autre (forme, propriétés, variantes couchées, raccords, vue au travers), son
    /// treillis peint en noir.
    #[test]
    fn the_black_stage_truss_is_the_same_truss_in_black() {
        let reg = registry();
        let key = |k: &str| reg.by_key(k).unwrap_or_else(|| panic!("{k}"));
        let (alu, ax, az) = (key("truss"), key("truss:x"), key("truss:z"));
        let (black, bx, bz) = (key("truss_black"), key("truss_black:x"), key("truss_black:z"));
        // (Juste avant le haut-parleur.)
        let n = usize::from(reg.by_key("speaker").unwrap().0);
        assert_eq!([black.0, bx.0, bz.0].map(usize::from), [n - 3, n - 2, n - 1]);
        assert!(black.0 > key("iron_trapdoor:5:top").0, "après les trappes du plafond");
        assert_eq!(key("truss_black").def().name, "poutre de scène noire");
        for (a, b) in [(alu, black), (ax, bx), (az, bz)] {
            let (da, db) = (a.def(), b.def());
            assert_eq!(da.boxes(), db.boxes());
            assert_eq!(
                (da.solid, da.full, da.target, da.translucent),
                (db.solid, db.full, db.target, db.translucent)
            );
            assert!(is_wall(b) && is_truss(b));
            assert!(matches!(reg.textures[db.tex[1] as usize], TexSrc::BlackTruss));
            let s = rt_stand_in(b);
            assert!(s != BlockId::AIR && (s.0 as usize) < RT_IDS, "{}", db.key);
        }
        assert!(matches!(black.def().shape, Shape::Post(PostKind::Wall)));
        assert_eq!((lying_wall(black, 1), lying_wall(black, 2)), (Some(bx), Some(bz)));
        assert_eq!((standing_wall(bx), lying_wall_axis(bz)), (black, Some(2)));
        // Elle se raccorde à l'autre poutre et aux murets comme elle.
        let got = shape_boxes(bx, |dx, dy, dz| match (dx, dy, dz) {
            (0, -1, 0) => key("wall_cobblestone"),
            (0, 0, 1) => az,
            _ => BlockId::AIR,
        });
        assert_eq!(got, vec![([0, 4, 4], [16, 12, 12]), wall_stub(4), wall_stub(3)]);
    }

    /// (v495) Des barreaux entre un autre barreau et un bouton : le bras vers le barreau, pas
    /// vers le bouton. Une vitre va toujours jusqu'au bouton ; les deux, jusqu'à un bloc plein.
    #[test]
    fn bars_do_not_reach_for_buttons() {
        let r = registry();
        let key = |k: &str| r.by_key(k).unwrap_or_else(|| panic!("{k}"));
        let (bars, pane, stone) = (key("iron_bars"), key("pane"), key("stone"));
        for button in [key("button_stone:floor"), key("button_wood:0")] {
            let arms = |id: BlockId, east: BlockId| {
                let west = id;
                let got = shape_boxes(id, |dx, dy, dz| match (dx, dy, dz) {
                    (1, 0, 0) => east,
                    (-1, 0, 0) => west,
                    _ => BlockId::AIR,
                });
                let has = |side: u8| {
                    post_arms(PostKind::Pane, side)
                        .iter()
                        .all(|a| got.contains(a))
                };
                (has(1), has(0))
            };
            assert_eq!(
                arms(bars, button),
                (true, false),
                "barreaux : pas de bras vers le bouton"
            );
            assert_eq!(arms(pane, button), (true, true), "vitre : jusqu'au bouton");
            assert_eq!(arms(bars, stone), (true, true));
            assert_eq!(arms(pane, stone), (true, true));
        }
    }

    /// (v381) Chaque trappe sait où elle est et d'où elle se relève ; une trappe ouverte
    /// depuis le plafond (`…:top`) est la même que celle ouverte depuis le sol (forme,
    /// texture, nom), ajoutée à la fin du registre, et a son remplaçant dans les reflets.
    #[test]
    fn trapdoors_know_where_they_close() {
        let r = registry();
        let of = |k: &str| trapdoor_of(r.by_key(k).unwrap_or_else(|| panic!("{k}")));
        let t = |side, hinge, top| Some(Trapdoor { side, hinge, top });
        for kind in ["trapdoor", "iron_trapdoor"] {
            assert_eq!(of(&format!("{kind}:3")), t(3, None, false));
            assert_eq!(of(&format!("{kind}:2")), t(2, None, true));
            for side in [0u8, 1, 4, 5] {
                assert_eq!(of(&format!("{kind}:2:{side}")), t(2, Some(side), true));
                assert_eq!(of(&format!("{kind}:3:{side}")), t(3, Some(side), false));
                assert_eq!(of(&format!("{kind}:{side}")), t(side, None, false));
                let up = r.by_key(&format!("{kind}:{side}:top")).unwrap();
                assert_eq!(trapdoor_of(up), t(side, None, true));
                let down = r.get(r.by_key(&format!("{kind}:{side}")).unwrap());
                let d = r.get(up);
                assert_eq!((d.tex, d.boxes(), &d.name), (down.tex, down.boxes(), &down.name));
                assert!(up.0 > r.by_key("lyre").unwrap().0, "à la fin du registre");
                let stand = rt_stand_in(up);
                assert!((stand.0 as usize) < RT_IDS);
                assert_eq!(r.get(stand).boxes(), down.boxes());
            }
        }
        for k in ["stone", "door_wood:lower:1", "lyre", "slab:stone:top"] {
            assert_eq!(of(k), None, "{k}");
        }
    }

    /// (v377) Les machines de soirée (« une machine tient dans un bloc ») : à la fin du
    /// registre (les numéros d'avant ne changent pas ; depuis la v381, les trappes ouvertes
    /// depuis le plafond viennent après elles), un bloc par réglage (programme, couleur, face
    /// où elle est fixée, sens) ; le réglage se lit dans le numéro du bloc et s'y écrit. Le
    /// maillage du monde ne les dessine pas (le jeu les dessine en volume) ; chaque chunk tient
    /// la liste des siennes.
    #[test]
    fn party_machines_keep_their_settings_in_their_block() {
        let reg = registry();
        let lyre = reg.by_key("lyre").unwrap();
        assert_eq!(
            usize::from(lyre.0) + 3 * usize::from(MACHINE_STATES),
            usize::from(reg.by_key("trapdoor:0:top").unwrap().0),
            "à la fin du registre, juste avant les trappes du plafond"
        );
        assert_eq!(reg.by_key("truss:z").unwrap().0 + 1, lyre.0, "juste après la poutre");
        let mut seen = std::collections::HashSet::new();
        for kind in MachineKind::ALL {
            let base = reg.by_key(kind.key()).unwrap();
            let plain = Machine { kind, preset: 0, color: 0, mount: 0, yaw: 0 };
            assert_eq!(machine_of(base), Some(plain));
            assert_eq!(machine_block(plain), base);
            for preset in 0..presets_of(kind) {
                for color in 0..MACHINE_COLORS {
                    for mount in 0..MACHINE_MOUNTS {
                        for yaw in 0..MACHINE_YAWS {
                            let m = Machine { kind, preset, color, mount, yaw };
                            let id = machine_block(m);
                            assert!(seen.insert(id), "{m:?}");
                            assert_eq!(machine_of(id), Some(m));
                            let d = id.def();
                            assert_eq!(d.name, kind.name());
                            assert!(d.key == kind.key() || d.key.starts_with(&format!("{}:", kind.key())));
                            assert!(d.hidden && d.solid && d.target && !d.full && d.light.is_none());
                            assert_eq!(d.boxes(), vec![machine_box(m, 0)]);
                            // Rien dans la grille des reflets tracés.
                            assert_eq!(rt_stand_in(id), BlockId::AIR);
                        }
                    }
                }
            }
            // Un réglage hors bornes est ramené dedans.
            let wild = Machine { kind, preset: 200, color: 200, mount: 99, yaw: 7 };
            let got = machine_of(machine_block(wild)).unwrap();
            let last = presets_of(kind) - 1;
            assert_eq!((got.kind, got.preset, got.color, got.mount, got.yaw), (kind, last, 8, 5, 3));
        }
        // (v447) Les programmes 6 à 25 de la lyre : à la fin du registre, juste après le
        // haut-parleur ; leurs clés disent leur programme.
        let more = reg.by_key("lyre:6:0:0:0").unwrap();
        assert_eq!(reg.by_key("speaker").unwrap().0 + 1, more.0, "juste après le haut-parleur");
        assert_eq!(
            reg.by_key("lyre:25:8:5:3").unwrap().0,
            more.0 + MORE_LYRE_STATES - 1,
            "les 4 320 blocs se suivent"
        );
        assert_eq!(machine_of(BlockId(more.0 + MORE_LYRE_STATES)), None, "rien après eux");
        let extra = usize::from(LYRE_PRESETS - MACHINE_PRESETS) * usize::from(PRESET_STATES);
        assert_eq!(seen.len(), 3 * usize::from(MACHINE_STATES) + extra);
        for other in [BlockId::AIR, BlockId::STONE, reg.by_key("truss").unwrap()] {
            assert!(!is_machine(other));
        }
        // « Peu importe le sens » : les 24 façons de poser un cube, toutes différentes ; le
        // devant est toujours à angle droit du dessus. (v419) La boîte va de la face qui porte la
        // machine jusqu'au haut de son modèle, moins ce dont elle avance vers ce qui la porte.
        let mut ways = std::collections::HashSet::new();
        for mount in 0..MACHINE_MOUNTS {
            let n = machine_normal(mount);
            assert_eq!(machine_mount(n), mount);
            for kind in MachineKind::ALL {
                let m = Machine { kind, preset: 0, color: 0, mount, yaw: 0 };
                for gap in [0u8, 4, 8] {
                    let len = kind.reach() - gap;
                    let (min, max) = machine_box(m, gap);
                    for (a, along) in n.iter().enumerate() {
                        let want = match along {
                            1 => (0, len),
                            -1 => (16 - len, 16),
                            _ => (2, 14),
                        };
                        assert_eq!((min[a], max[a]), want, "{kind:?}, face {mount}, recul {gap}");
                    }
                }
            }
            for yaw in 0..MACHINE_YAWS {
                let f = machine_front(mount, yaw);
                assert_eq!(n[0] * f[0] + n[1] * f[1] + n[2] * f[2], 0);
                assert_eq!(f.iter().map(|v| v.abs()).sum::<i32>(), 1);
                assert!(ways.insert((n, f)));
            }
        }
        assert_eq!(ways.len(), 24);
        // Au sol : son devant vers +Z d'abord ; contre un mur : vers le haut d'abord.
        assert_eq!((machine_normal(0), machine_front(0, 0)), ([0, 1, 0], [0, 0, 1]));
        assert_eq!(machine_front(0, 1), [1, 0, 0]);
        assert_eq!((machine_normal(2), machine_front(2, 0)), ([1, 0, 0], [0, 1, 0]));
        assert_eq!(machine_front(2, 2), [0, -1, 0]);
        // La liste du chunk : une machine posée y est, retirée n'y est plus ; relue aussi.
        let laser = machine_block(Machine { kind: MachineKind::Laser, preset: 2, color: 3, mount: 4, yaw: 1 });
        let mut c = crate::Chunk::new(crate::ChunkPos { x: 0, z: 0 });
        c.set(3, 20, 5, laser);
        c.set(4, 20, 5, BlockId::STONE);
        assert_eq!(c.emitters().collect::<Vec<_>>(), vec![([3, 20, 5], laser)]);
        let back = crate::Chunk::from_rle(c.pos, &c.to_rle()).unwrap();
        assert_eq!(back.emitters().collect::<Vec<_>>(), vec![([3, 20, 5], laser)]);
        c.set(3, 20, 5, BlockId::AIR);
        assert_eq!(c.emitters().count(), 0);
    }
}

#[cfg(test)]
mod count_tests {
    #[test]
    fn registry_fits_the_raytracing_palette() {
        let reg = super::registry();
        let n = reg.defs.len();
        eprintln!("{n} blocs");
        // (v283) Au-delà de 4096 blocs, chacun a dans la grille du raytracing un bloc d'avant de
        // la même forme (`rt_stand_in`) : les piles de tapis rouges, des piles de tapis blancs.
        for i in super::RT_IDS..n {
            let id = crate::BlockId(i as u16);
            let s = super::rt_stand_in(id);
            // (v377) Les machines de soirée : dessinées à part, rien dans la grille.
            if super::is_machine(id) {
                assert_eq!(s, crate::BlockId::AIR);
                continue;
            }
            assert!(
                s != crate::BlockId::AIR && (s.0 as usize) < super::RT_IDS,
                "{} sans bloc pour le raytracing",
                reg.defs[i].key
            );
            // (v418) Poutres de scène : leur case réservée (la palette y met leur forme et dit
            // aux ombres de les traverser).
            if super::is_truss(id) {
                let k = super::lying_wall_axis(id).map_or(0, usize::from);
                assert_eq!(s.def().key, super::TRUSS_RT[k], "{}", reg.defs[i].key);
                continue;
            }
            // (v368) Murets couchés : leur case réservée (la palette y met leur forme, voir
            // `minelib_render::rt`).
            if let Some(axis) = super::lying_wall_axis(id) {
                assert_eq!(s.def().key, super::LYING_WALL_RT[usize::from(axis - 1)]);
                continue;
            }
            assert_eq!(s.def().boxes(), id.def().boxes(), "{}", reg.defs[i].key);
            assert_eq!(s.def().solid, id.def().solid);
        }
        assert_eq!(super::rt_stand_in(crate::BlockId::STONE), crate::BlockId::STONE);
        let red = reg.by_key("carpet_stack:9:red").unwrap();
        assert!(red.0 as usize >= super::RT_IDS);
        assert_eq!(super::rt_stand_in(red).def().key, "carpet_stack:9:white");
    }
}

#[cfg(test)]
mod dump_keys {
    #[test]
    #[ignore]
    fn keys() {
        for d in &super::registry().defs {
            eprintln!("K {}", d.key);
        }
    }
}

