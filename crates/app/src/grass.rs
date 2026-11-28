//! (v358) L'herbe gagne la terre autour d'elle. Demande du propriétaire (28/11/2026) :
//! « l'herbe met 5 minutes pour se répandre sur la terre autour d'elle à 1 bloc, sauf si elle
//! est recouverte par un bloc au-dessus ; elle met 10 minutes si elle n'est pas directement
//! exposée au soleil ».
//!
//! Une terre se couvre d'herbe quand un bloc d'herbe la touche (à un bloc près, diagonales et
//! un étage plus haut ou plus bas compris) et que rien n'est posé sur elle. Au soleil (rien
//! d'opaque au-dessus d'elle jusqu'au ciel), il lui faut `SUN_S` secondes ; à l'ombre, deux fois
//! plus (`SHADE_S`). Le temps compte tant que ces conditions durent.
//!
//! Les terres sont regardées par colonnes tirées au hasard autour du joueur (`COLUMNS_PER_S`) :
//! chacune revient environ toutes les 8 s, ce qui donne leur temps à quelques secondes près.
//! Rien n'est cherché ailleurs (un chunk loin du joueur ne change pas).

use std::collections::HashMap;

use minelib_world::{BlockId, ChunkPos, World, CHUNK_HEIGHT, CHUNK_SIZE};

/// Au soleil : temps pour qu'une terre se couvre d'herbe (secondes).
pub const SUN_S: f32 = 300.0;
/// À l'ombre (pas directement sous le ciel).
pub const SHADE_S: f32 = 600.0;
/// Distance au joueur (blocs, à l'horizontale et en hauteur) où l'herbe pousse.
const RADIUS: i32 = 48;
/// Colonnes regardées par seconde (sur 97 × 97 : chacune toutes les ~8 s).
const COLUMNS_PER_S: f32 = 1200.0;
/// Le temps compté d'une fois sur l'autre ne dépasse pas ça (la terre n'a pas été regardée :
/// on ne sait pas ce qui s'est passé entre-temps).
const MAX_STEP_S: f32 = 40.0;
/// Une terre qui n'a pas été revue depuis ça est oubliée.
const FORGET_S: f64 = 120.0;

#[derive(Default)]
pub struct Grass {
    /// Les terres qui deviennent de l'herbe : le temps déjà compté (en secondes de soleil) et
    /// quand elles ont été regardées.
    growing: HashMap<[i32; 3], (f32, f64)>,
    /// Colonnes à regarder (la part de la suivante).
    owed: f32,
    clock: f64,
    rng: u32,
    prune_in: f32,
}

impl Grass {
    /// Un pas : les terres autour de `center` qui viennent de se couvrir d'herbe (le jeu les
    /// pose).
    pub fn update(&mut self, world: &World, center: [i32; 3], dt: f32) -> Vec<[i32; 3]> {
        if self.rng == 0 {
            self.rng = 0x9e37_79b9;
        }
        let dt = dt.clamp(0.0, 0.5);
        self.clock += f64::from(dt);
        self.owed += COLUMNS_PER_S * dt;
        let mut grown = Vec::new();
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            let x = center[0] + self.pick(2 * RADIUS + 1) - RADIUS;
            let z = center[2] + self.pick(2 * RADIUS + 1) - RADIUS;
            self.column(world, x, z, center[1], &mut grown);
        }
        self.prune_in -= dt;
        if self.prune_in <= 0.0 {
            self.prune_in = 10.0;
            let now = self.clock;
            self.growing.retain(|_, (_, seen)| now - *seen < FORGET_S);
        }
        grown
    }

    fn pick(&mut self, n: i32) -> i32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 17;
        self.rng ^= self.rng << 5;
        (self.rng % n.max(1) as u32) as i32
    }

    /// La colonne `x`, `z` près de la hauteur `cy` : ses terres qui peuvent se couvrir d'herbe.
    fn column(&mut self, world: &World, x: i32, z: i32, cy: i32, grown: &mut Vec<[i32; 3]>) {
        let pos = ChunkPos::containing(x, z);
        let Some(chunk) = world.chunk(pos) else {
            return;
        };
        let (lx, lz) = (
            x.rem_euclid(CHUNK_SIZE as i32) as usize,
            z.rem_euclid(CHUNK_SIZE as i32) as usize,
        );
        let lo = (cy - RADIUS).max(0);
        let hi = (cy + RADIUS).min(CHUNK_HEIGHT as i32 - 2);
        for y in lo..=hi {
            if chunk.get(lx, y as usize, lz) != BlockId::DIRT {
                continue;
            }
            let p = [x, y, z];
            let now = self.clock;
            let Some(rate) = growth_rate(world, p) else {
                self.growing.remove(&p);
                continue;
            };
            let e = self.growing.entry(p).or_insert((0.0, now));
            let step = ((now - e.1) as f32).clamp(0.0, MAX_STEP_S);
            e.0 += step * rate;
            e.1 = now;
            if e.0 >= SUN_S {
                self.growing.remove(&p);
                grown.push(p);
            }
        }
    }
}

/// À quelle vitesse la terre en `p` devient de l'herbe (1 : au soleil ; 0,5 : à l'ombre), ou
/// `None` si elle ne le peut pas (un bloc posé sur elle, pas d'herbe à un bloc d'elle).
pub fn growth_rate(world: &World, p: [i32; 3]) -> Option<f32> {
    let [x, y, z] = p;
    if world.get(x, y, z) != BlockId::DIRT {
        return None;
    }
    let above = world.get(x, y + 1, z);
    if above.is_targetable() || minelib_world::registry::fluid(above).is_some() {
        return None;
    }
    let near_grass = (-1..=1).any(|dy| {
        (-1..=1).any(|dx| {
            (-1..=1).any(|dz| (dx, dy, dz) != (0, 0, 0) && world.get(x + dx, y + dy, z + dz) == BlockId::GRASS)
        })
    });
    if !near_grass {
        return None;
    }
    let sunlit = (y + 1..CHUNK_HEIGHT as i32).all(|yy| !world.get(x, yy, z).is_opaque());
    Some(if sunlit { 1.0 } else { SUN_S / SHADE_S })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn world() -> World {
        let mut w = World::new(0);
        for cx in -2..2 {
            for cz in -2..2 {
                w.insert_empty(ChunkPos { x: cx, z: cz });
            }
        }
        w
    }

    /// (v358) Au soleil, la terre à côté de l'herbe se couvre en ~5 min ; à l'ombre en ~10 ;
    /// recouverte, ou loin de toute herbe, jamais.
    #[test]
    fn l_herbe_gagne_la_terre_en_5_ou_10_minutes() {
        let mut w = world();
        for x in 0..6 {
            w.set(x, 10, 0, BlockId::DIRT);
        }
        w.set(0, 10, 0, BlockId::GRASS);
        // Un toit haut au-dessus de la terre en x = 2 (à l'ombre) ; une pierre posée sur x = 3.
        w.set(2, 20, 0, BlockId::STONE);
        w.set(3, 11, 0, BlockId::STONE);
        assert_eq!(growth_rate(&w, [1, 10, 0]), Some(1.0));
        assert_eq!(growth_rate(&w, [3, 10, 0]), None, "recouverte");
        assert_eq!(growth_rate(&w, [5, 10, 0]), None, "loin de l'herbe");
        let mut g = Grass::default();
        let mut at = HashMap::new();
        let mut t = 0.0f32;
        while t < 1500.0 {
            for p in g.update(&w, [2, 10, 0], 0.1) {
                w.set(p[0], p[1], p[2], BlockId::GRASS);
                at.insert(p, t);
            }
            t += 0.1;
        }
        let first = at[&[1, 10, 0]];
        assert!((SUN_S..SUN_S + 60.0).contains(&first), "au soleil : {first} s");
        // x = 2 est à l'ombre, et n'a eu de l'herbe à côté qu'après x = 1.
        let shade = at[&[2, 10, 0]] - first;
        assert!((SHADE_S..SHADE_S + 60.0).contains(&shade), "à l'ombre : {shade} s");
        assert!(!at.contains_key(&[3, 10, 0]), "recouverte, elle s'est couverte d'herbe");
        assert_eq!(w.get(3, 10, 0), BlockId::DIRT);
    }
}
