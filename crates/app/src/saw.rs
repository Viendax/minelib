//! (v498) La scie : elle taille le bloc visé en une autre forme du même bloc (escalier, dalle,
//! muret, clôture, vitre), et ce qu'elle enlève revient en débris de ce bloc ; neuf débris
//! d'un bloc font un bloc (le recycleur les y rassemble). « Ajoute une scie au jeu : le clic
//! pour poser, une interface où l'on clique sur comment on veut scier le bloc, en escalier, en
//! dalle… toute autre forme du même bloc ; quand on tape avec la scie, ça le transforme ; si on
//! a plusieurs scies, une forme sélectionnée par scie […] ; un bloc recycleur […] 9 débris
//! valent un bloc » (Viendax, 12 décembre, 12 h 35 à 12 h 53).
//!
//! Le bloc scié prend le sens qu'il aurait en étant posé dans les mêmes conditions (face visée,
//! Maj, regard) : `Session::saw_variant` passe par les mêmes fonctions que la pose (voir
//! `claude/regles-de-pose-et-scie.md`).

use minelib_world::registry::{registry, standing_wall, PostKind, Shape};
use minelib_world::BlockId;

/// Une forme qu'une scie taille.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cut {
    Stairs,
    Slab,
    Wall,
    Fence,
    Pane,
}

/// Les formes, dans l'ordre de la fenêtre de la scie (leur rang est celui que garde la scie).
pub const CUTS: [Cut; 5] = [Cut::Stairs, Cut::Slab, Cut::Wall, Cut::Fence, Cut::Pane];

/// Débris d'un bloc entier.
pub const DEBRIS_PER_BLOCK: u32 = 9;

/// L'acier de la lame (sRGB) : la scie posée au sol, au loin.
pub const STEEL: [u8; 3] = [172, 178, 188];

fn lin(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| (f32::from(v) / 255.0).powf(2.2))
}

/// L'image 16 × 16 de la scie (colonne, ligne depuis le haut, couleur linéaire) : sa lame en
/// biais, du manche en bas à gauche à la pointe en haut à droite, plus large près du manche,
/// le dos clair en haut, les dents en bas (une sur deux) ; un manche de bois percé, par-dessus
/// le pied de la lame. Son icône, et l'objet plat tenu en main (première personne et F5, comme
/// la baguette).
pub fn pixels() -> Vec<(usize, usize, [f32; 3])> {
    let (edge, steel, teeth) = (lin([222, 226, 234]), lin(STEEL), lin([124, 130, 142]));
    let (wood, dark) = (lin([156, 98, 52]), lin([104, 62, 30]));
    let mut grid = [[None; 16]; 16];
    for x in 4..16i32 {
        for y in 0..14i32 {
            // `s` : en travers de la lame (15 : son dos) ; `t` : le long de la lame.
            let (s, t) = (x + y, x - y);
            if !(-6..=15).contains(&t) {
                continue;
            }
            let w = if t < 3 {
                3
            } else if t < 9 {
                2
            } else {
                1
            };
            let c = if (15..=15 + w).contains(&s) {
                Some(if s == 15 { edge } else { steel })
            } else if s == 16 + w && t.div_euclid(2).rem_euclid(2) == 0 && t < 14 {
                Some(teeth)
            } else {
                None
            };
            if c.is_some() {
                grid[y as usize][x as usize] = c;
            }
        }
    }
    for (y, row) in grid.iter_mut().enumerate().skip(9) {
        for (x, cell) in row.iter_mut().enumerate().take(6) {
            if matches!((x, y), (0, 9) | (0, 15) | (5, 15)) {
                continue;
            }
            let hole = (2..=3).contains(&x) && (11..=13).contains(&y);
            *cell = if hole {
                None
            } else if x == 0 || x == 5 || y == 9 || y == 15 {
                Some(dark)
            } else {
                Some(wood)
            };
        }
    }
    let mut out = Vec::new();
    for (y, row) in grid.iter().enumerate() {
        for (x, cell) in row.iter().enumerate() {
            if let Some(c) = cell {
                out.push((x, y, *c));
            }
        }
    }
    out
}

impl Cut {
    /// Son nom, entre parenthèses dans celui de la scie : « Scie (escalier) ».
    pub fn label(self) -> &'static str {
        match self {
            Cut::Stairs => "escalier",
            Cut::Slab => "dalle",
            Cut::Wall => "muret",
            Cut::Fence => "clôture",
            Cut::Pane => "vitre",
        }
    }

    /// Son rang (celui que garde la scie, `Item::Saw`).
    pub fn index(self) -> u8 {
        CUTS.iter().position(|&c| c == self).unwrap_or(0) as u8
    }

    pub fn from_index(i: u8) -> Option<Cut> {
        CUTS.get(usize::from(i)).copied()
    }
}

/// Le bloc plein d'un matériau, quelle que soit la forme du bloc donné (dalle, escalier,
/// muret debout ou couché, clôture, vitre) ; `None` : rien à scier (pas un matériau qui a des
/// formes). Un « bloc plein » est un cube (le verre en est un, même s'il laisse passer la
/// lumière), comme pour compléter une dalle (`slab_placement`).
pub fn material(block: BlockId) -> Option<BlockId> {
    let reg = registry();
    // (Un muret couché, `wall_…:x` : son muret debout.)
    let block = standing_wall(block);
    let d = block.def();
    let key = d.key.as_str();
    let cube = |m: &str| reg.by_key(m).filter(|b| b.def().shape == Shape::Cube);
    let first = |rest: &str| rest.split(':').next().and_then(cube);
    let base = match d.shape {
        Shape::Cube => Some(block),
        Shape::Stairs { .. } => key.strip_prefix("stairs:").and_then(first),
        Shape::Panel { .. } => key.strip_prefix("slab:").and_then(first),
        Shape::Post(PostKind::Wall) => key.strip_prefix("wall_").and_then(first),
        Shape::Post(PostKind::Fence) => key
            .strip_prefix("fence_")
            .and_then(|wood| cube(&format!("planks_{wood}"))),
        Shape::Post(PostKind::Pane) if key == "pane" => cube("glass"),
        Shape::Post(PostKind::Pane) => key
            .strip_prefix("pane_")
            .and_then(|dye| cube(&format!("glass_{dye}"))),
        _ => None,
    }?;
    // Un matériau qui a au moins une forme à tailler.
    CUTS.iter()
        .any(|&c| piece(base, c).is_some())
        .then_some(base)
}

/// La pièce de forme `cut` du matériau `mat` (son bloc plein), telle qu'on la tiendrait pour
/// la poser (avant d'être orientée) ; `None` : ce matériau n'a pas cette forme.
pub fn piece(mat: BlockId, cut: Cut) -> Option<BlockId> {
    let reg = registry();
    let m = mat.def().key.as_str();
    let key = match cut {
        Cut::Stairs => format!("stairs:{m}:0:bottom"),
        Cut::Slab => format!("slab:{m}:bottom"),
        Cut::Wall => format!("wall_{m}"),
        Cut::Fence => format!("fence_{}", m.strip_prefix("planks_")?),
        Cut::Pane => {
            if m == "glass" {
                "pane".to_string()
            } else {
                format!("pane_{}", m.strip_prefix("glass_")?)
            }
        }
    };
    let id = reg.by_key(&key)?;
    // (Les formes retirées d'un matériau : son bloc plein, pas une pièce.)
    (minelib_world::registry::retired_shape_base(id).is_none()).then_some(id)
}

/// Le volume de matière d'un bloc de forme (en blocs) : ses boîtes (un bloc plein 1, un
/// escalier ¾, une dalle ½, couchée ou debout, un muret couché ¼) ; les poteaux qui se relient
/// comptent leur forme posée seule ou reliée : un muret ¼ (son poteau), une clôture 1/16, une
/// vitre ⅛ (sa plaque).
pub fn volume(block: BlockId) -> f32 {
    let d = block.def();
    match d.shape {
        Shape::Post(PostKind::Wall) => 0.25,
        Shape::Post(PostKind::Fence) => 1.0 / 16.0,
        Shape::Post(PostKind::Pane) => 0.125,
        _ => {
            let sixteenths: u32 = d
                .boxes()
                .iter()
                .map(|(a, b)| {
                    (0..3)
                        .map(|i| u32::from(b[i].saturating_sub(a[i])))
                        .product::<u32>()
                })
                .sum();
            (sixteenths as f32 / 4096.0).min(1.0)
        }
    }
}

/// Débris de ce qu'enlève la scie en passant de `from` à `to` (blocs du même matériau) :
/// neuf par bloc de matière enlevée, arrondis au plus proche (une moitié : au-dessus). Un
/// escalier taillé dans un bloc : 9 × ¼ = 2,25, deux débris ; une dalle : 4,5, cinq.
pub fn debris(from: BlockId, to: BlockId) -> u32 {
    let removed = (volume(from) - volume(to)).max(0.0);
    // (Un peu de marge sous la moitié : 4,5 reste 4,5 malgré l'arrondi des flottants.)
    (removed * DEBRIS_PER_BLOCK as f32 + 0.5 + 1e-4).floor() as u32
}

/// Peut-on tailler `from` en une pièce de forme `cut` ? Le même matériau, une autre forme,
/// moins de matière (la scie n'en ajoute jamais) : la pièce à poser (avant d'être orientée).
pub fn can_cut(from: BlockId, cut: Cut) -> Option<BlockId> {
    let mat = material(from)?;
    let to = piece(mat, cut)?;
    let same_shape =
        std::mem::discriminant(&from.def().shape) == std::mem::discriminant(&to.def().shape);
    (volume(to) < volume(from) && !same_shape).then_some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(k: &str) -> BlockId {
        registry().by_key(k).unwrap_or_else(|| panic!("{k}"))
    }

    /// Chaque forme d'un matériau revient à son bloc plein ; ses pièces existent ou non selon
    /// le matériau ; les débris sont ceux de la matière enlevée, arrondis au plus proche.
    #[test]
    fn a_saw_cuts_a_block_into_its_own_shapes_and_gives_back_what_it_removes() {
        let stone = key("stone");
        assert_eq!(material(stone), Some(stone));
        assert_eq!(material(key("slab:stone:top")), Some(stone));
        assert_eq!(material(key("stairs:stone:3:top")), Some(stone));
        let planks = key("planks_oak");
        assert_eq!(material(key("fence_oak")), Some(planks));
        assert_eq!(piece(planks, Cut::Fence), Some(key("fence_oak")));
        assert_eq!(material(key("pane")), Some(key("glass")));
        assert_eq!(piece(key("glass"), Cut::Pane), Some(key("pane")));
        assert_eq!(piece(stone, Cut::Fence), None, "pas de clôture de pierre");
        assert_eq!(material(BlockId::AIR), None);
        // Le verre est un cube (pas « plein » : il laisse passer la lumière) ; un muret couché
        // revient à sa pierre ; ni une torche murale ni un panneau mural ne sont des murets.
        assert_eq!(material(key("glass")), Some(key("glass")));
        let cobble = key("cobblestone");
        assert_eq!(material(key("wall_cobblestone:x")), Some(cobble));
        assert_eq!(volume(key("wall_cobblestone:z")), 0.25);
        assert_eq!(material(key("wall_torch:0")), None);
        assert_eq!(
            can_cut(key("wall_cobblestone:x"), Cut::Wall),
            None,
            "le même volume"
        );
        // Débris : escalier ¼ enlevé → 2 ; dalle ½ → 5 (une moitié : au-dessus) ; d'un escalier
        // à une dalle → 2 ; vitre ⅞ → 8.
        assert_eq!(debris(stone, key("stairs:stone:0:bottom")), 2);
        assert_eq!(debris(stone, key("slab:stone:bottom")), 5);
        assert_eq!(
            debris(key("stairs:stone:0:bottom"), key("slab:stone:bottom")),
            2
        );
        assert_eq!(debris(key("glass"), key("pane")), 8);
        // On ne taille pas plus gros, ni la même forme.
        assert_eq!(can_cut(key("slab:stone:bottom"), Cut::Stairs), None);
        assert_eq!(can_cut(key("stairs:stone:0:bottom"), Cut::Stairs), None);
        assert_eq!(
            can_cut(stone, Cut::Stairs),
            Some(key("stairs:stone:0:bottom"))
        );
        assert_eq!(
            can_cut(key("stairs:stone:2:top"), Cut::Slab),
            Some(key("slab:stone:bottom"))
        );
        // Rang et nom.
        for c in CUTS {
            assert_eq!(Cut::from_index(c.index()), Some(c));
        }
        assert_eq!(Cut::Stairs.label(), "escalier");
    }
}
