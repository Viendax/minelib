//! Maillage d'un chunk : une quad par face visible (voisin non opaque),
//! occlusion ambiante par sommet, diagonale de la quad choisie selon l'AO
//! pour éviter les artefacts d'interpolation.

use std::sync::Arc;

use bytemuck::{Pod, Zeroable};

use std::collections::VecDeque;

use crate::registry::{light_cover, post_arms, PostKind, Shape};
use crate::world::{Light, LIGHT_RADIUS};
use crate::{BlockId, Chunk, ChunkPos, World, CHUNK_HEIGHT, CHUNK_SIZE};

/// Sommet compact envoyé au GPU.
/// `data` : bits 0..4 = ciel, 4..8 = reflet, 8..11 = face (0..6), 11..13 = AO (0 = sombre,
/// 3 = clair), bit 13 = métal (reflet court), bits 14..32 = couleur RVB 6:6:6 :
/// - blocs : lumière colorée reçue des torches (intensité par canal) ;
/// - flamme ([`BlockId::FLAME`]) : couleur émise.
///
/// `tex` : bits 0..12 = couche du tableau de textures, bit 12 = émissif (flamme).
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable, PartialEq)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub data: u32,
    pub tex: u32,
}

/// Bit « émissif » du champ `tex`.
pub const TEX_EMISSIVE: u32 = 1 << 12;
/// Coordonnées de texture fournies par le sommet (bits 16..23 = u, 24..31 = v, en 1/128)
/// au lieu d'être tirées de la position monde : faces penchées (torche murale).
pub const TEX_LOCAL_UV: u32 = 1 << 13;
/// Texture toujours lue en pleine résolution (pas de mipmap) : modèles fins découpés dans
/// une texture surtout transparente (torche). Avec les mipmaps, de loin, la moyenne des
/// pixels devient transparente et le modèle disparaît, sauf quelques bords.
pub const TEX_SHARP: u32 = 1 << 14;
/// Face vue des deux côtés (surface de l'eau et de la lave, vue d'en dessous ; (v218) pas
/// leurs côtés).
pub const TEX_TWO_SIDED: u32 = 1 << 15;

/// Pixels pleins de chaque couche de texture, sur une grille de 16 × 16 (ligne `v`, bit
/// `u`), donnés par le moteur de rendu une fois le pack chargé. Ils servent à fermer les
/// trous des blocs fins (trappes, portes) : à l'intérieur d'un trou on voit son bord, sur
/// toute l'épaisseur, et pas le vide.
static CUTOUTS: std::sync::RwLock<Vec<[u16; 16]>> = std::sync::RwLock::new(Vec::new());

/// La couche de texture a des pixels transparents (d'après `CUTOUTS`).
fn has_holes(layer: u32) -> bool {
    CUTOUTS
        .read()
        .ok()
        .and_then(|c| {
            c.get(layer as usize)
                .map(|m| m.iter().any(|&r| r != u16::MAX))
        })
        .unwrap_or(false)
}

/// Donne les pixels pleins des couches de texture (voir `CUTOUTS`).
pub fn set_cutouts(masks: Vec<[u16; 16]>) {
    if let Ok(mut c) = CUTOUTS.write() {
        *c = masks;
    }
}

/// Couche de texture d'une face (0..6, 6 = plante en croix) d'un bloc.
pub fn face_tex(id: BlockId, face: u32) -> u32 {
    let t = id.def().tex;
    // Bûche couchée : les cernes aux deux bouts, l'écorce ailleurs.
    match crate::registry::log_axis(id) {
        1 => return if face < 2 { t[0] } else { t[1] } as u32,
        2 => return if face >= 4 { t[0] } else { t[1] } as u32,
        _ => {}
    }
    (match face {
        2 => t[0],
        3 => t[2],
        _ => t[1],
    }) as u32
}

impl Vertex {
    /// Lumière du ciel reçue (0 = sous terre, 15 = ciel ouvert).
    pub fn sky(&self) -> u32 {
        self.data & 0xf
    }
    pub fn face(&self) -> u32 {
        (self.data >> 8) & 0x7
    }
    pub fn ao(&self) -> u32 {
        (self.data >> 11) & 0x3
    }

    /// Lumière colorée (ou couleur) portée par le sommet, 0..63 par canal.
    pub fn rgb6(&self) -> [u32; 3] {
        [
            (self.data >> 14) & 63,
            (self.data >> 20) & 63,
            (self.data >> 26) & 63,
        ]
    }

    /// `light` : lumière colorée RVB (0..255) + lumière du ciel (0..15).
    fn block_data(face: u32, ao: u32, light: [u8; 4]) -> u32 {
        let [r, g, b] = [light[0], light[1], light[2]].map(|c| (c >> 2) as u32);
        (light[3] as u32 & 15) | (face << 8) | (ao << 11) | (r << 14) | (g << 20) | (b << 26)
    }
}

/// Bit 13 des données de sommet : métal, reflet court (4 blocs) et flou.
pub const REFLECT_SHORT: u32 = 1 << 13;

/// Bits 4-7 des données de sommet : reflet du bloc (0 mat … 15 miroir) ; bit 13 : métal.
fn reflect_bits(id: BlockId) -> u32 {
    let d = id.def();
    (d.reflect as u32 & 15) << 4 | if d.metal { REFLECT_SHORT } else { 0 }
}

#[derive(Default, Debug)]
pub struct MeshData {
    pub vertices: Vec<Vertex>,
    /// Triangles opaques (et découpés : feuilles, verre clair).
    pub indices: Vec<u32>,
    /// Triangles opaques qui reflètent (miroir, métaux) : dessinés à part avec le shader des
    /// reflets, pour que les autres blocs gardent un shader léger (plus de FPS).
    pub reflective: Vec<u32>,
    /// Triangles semi-transparents (eau, glace, verre teinté), dessinés après les opaques.
    pub translucent: Vec<u32>,
    /// `indices` triés par direction de face : nombre d'indices tournés vers +X, −X, +Y, −Y,
    /// +Z, −Z, puis les autres (plantes en croix, torches penchées). Le rendu ne dessine que
    /// les directions qui peuvent faire face à la caméra.
    pub face_counts: [u32; 7],
    /// Dans chaque direction, les indices sont rangés par tranche de 16 blocs de haut :
    /// `section_counts[direction][tranche]` (somme = `face_counts[direction]`).
    pub section_counts: [[u32; SECTIONS]; 7],
    /// Passages par l'air de chaque tranche (voir `section_connectivity`) ; `None` : pas de
    /// découpage, tout est toujours dessiné.
    pub connectivity: Option<[u64; SECTIONS]>,
    /// Blocs pas dessinés ici mais à part (têtes, voir `BlockDef::hidden`) : position
    /// (monde), bloc, et la lumière qu'ils reçoivent (RVB des torches 0..255, ciel 0..15),
    /// la même que celle des faces du maillage.
    pub heads: Vec<([i32; 3], BlockId, [u8; 4])>,
    /// Lumière reçue aux points de mesure du chunk (`World::set_probes`), dans leur ordre.
    pub probes: Vec<[u8; 4]>,
    /// (v190) Miroirs du chunk : faces de miroir dessinées, un rectangle par miroir d'un
    /// seul tenant (voir `MirrorRect`).
    pub mirrors: Vec<MirrorRect>,
    /// (v223) Faces de métal (fer, or, diamant) : un rectangle par surface d'un seul tenant,
    /// comme les miroirs. Le rendu en fait un miroir, de près seulement (voir planar.rs).
    pub metals: Vec<MirrorRect>,
}

/// (v190) Un miroir d'un chunk : faces de miroir d'un même plan qui se touchent. Axe (0 x,
/// 1 y, 2 z), côté vers lequel elles regardent (+1 ou −1), coordonnée du plan et étendue
/// sur les deux autres axes (dans l'ordre (axe + 1) % 3 puis (axe + 2) % 3), en blocs du
/// monde. Le rendu redessine la scène vue de l'autre côté des plus visibles (miroirs sans
/// raytracing). Deux miroirs séparés du même plan restent deux rectangles : le rendu ne
/// prend que ceux qu'il peut voir.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MirrorRect {
    pub axis: u8,
    pub side: i8,
    pub coord: i32,
    pub lo: [i32; 2],
    pub hi: [i32; 2],
}

impl MirrorRect {
    /// Ajoute la face de normale `n` du bloc `w` (monde) au rectangle de `list` qu'elle
    /// touche (ceux qu'elle relie n'en font plus qu'un), sinon en fait un nouveau.
    pub fn add(list: &mut Vec<MirrorRect>, w: [i32; 3], n: [i32; 3]) {
        let axis = (0..3).find(|&k| n[k] != 0).unwrap_or(1);
        let side = n[axis].signum() as i8;
        let coord = w[axis] + (side > 0) as i32;
        let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
        let (u, v) = (w[a], w[b]);
        let mut r = MirrorRect {
            axis: axis as u8,
            side,
            coord,
            lo: [u, v],
            hi: [u + 1, v + 1],
        };
        while let Some(k) = list.iter().position(|o| o.joins(&r)) {
            let o = list.swap_remove(k);
            r.lo = [r.lo[0].min(o.lo[0]), r.lo[1].min(o.lo[1])];
            r.hi = [r.hi[0].max(o.hi[0]), r.hi[1].max(o.hi[1])];
        }
        list.push(r);
    }

    /// Même plan, et les deux rectangles se touchent (bord ou coin) ou se chevauchent.
    pub fn joins(&self, o: &MirrorRect) -> bool {
        self.axis == o.axis
            && self.side == o.side
            && self.coord == o.coord
            && self.lo[0] <= o.hi[0]
            && o.lo[0] <= self.hi[0]
            && self.lo[1] <= o.hi[1]
            && o.lo[1] <= self.hi[1]
    }
}

/// Tranches de 16 blocs de haut dans une colonne de chunk.
pub const SECTIONS: usize = CHUNK_HEIGHT / 16;

/// Bit « la face `a` communique avec la face `b` » (faces dans l'ordre de `FACES`).
pub const fn link(a: usize, b: usize) -> u64 {
    1 << (a * 6 + b)
}

/// Tous les passages (tranche vide).
pub const ALL_LINKS: u64 = (1 << 36) - 1;

/// Passages par l'air des 16 tranches d'un chunk : pour chaque région d'air (blocs non
/// pleins) connexe d'une tranche, les faces de la tranche qu'elle touche communiquent entre
/// elles. Une grotte fermée ne touche aucune face : rien ne la relie au reste.
pub fn section_connectivity(chunk: &Chunk) -> [u64; SECTIONS] {
    let mut out = [0u64; SECTIONS];
    let top = chunk.top();
    for (s, o) in out.iter_mut().enumerate() {
        let y0 = s * 16;
        // Au-dessus du plus haut bloc ou sous le plus bas : que de l'air.
        if y0 >= top || y0 + 16 <= chunk.bottom() {
            *o = ALL_LINKS;
            continue;
        }
        let idx = |x: usize, y: usize, z: usize| (y * 16 + z) * 16 + x;
        let mut solid = [false; 4096];
        let mut any_air = false;
        for y in 0..16 {
            for z in 0..16 {
                for x in 0..16 {
                    let full = chunk.get(x, y0 + y, z).is_opaque();
                    solid[idx(x, y, z)] = full;
                    any_air |= !full;
                }
            }
        }
        if !any_air {
            continue;
        }
        // Aucun bloc plein (air, plantes, torches…) : toutes les faces communiquent.
        if !solid.iter().any(|&f| f) {
            *o = ALL_LINKS;
            continue;
        }
        let mut seen = [false; 4096];
        let mut stack = Vec::new();
        for start in 0..4096 {
            if solid[start] || seen[start] {
                continue;
            }
            seen[start] = true;
            stack.push(start);
            let mut touched = 0u8;
            while let Some(i) = stack.pop() {
                let (x, z, y) = (i % 16, (i / 16) % 16, i / 256);
                touched |= ((x == 15) as u8)
                    | ((x == 0) as u8) << 1
                    | ((y == 15) as u8) << 2
                    | ((y == 0) as u8) << 3
                    | ((z == 15) as u8) << 4
                    | ((z == 0) as u8) << 5;
                let mut go = |j: usize| {
                    if !solid[j] && !seen[j] {
                        seen[j] = true;
                        stack.push(j);
                    }
                };
                if x < 15 {
                    go(i + 1);
                }
                if x > 0 {
                    go(i - 1);
                }
                if z < 15 {
                    go(i + 16);
                }
                if z > 0 {
                    go(i - 16);
                }
                if y < 15 {
                    go(i + 256);
                }
                if y > 0 {
                    go(i - 256);
                }
            }
            for a in 0..6 {
                for b in 0..6 {
                    if touched & (1 << a) != 0 && touched & (1 << b) != 0 {
                        *o |= link(a, b);
                    }
                }
            }
        }
    }
    out
}

impl MeshData {
    /// Range les triangles opaques par direction de face (voir `face_counts`), d'après leur
    /// normale géométrique : seules les faces parfaitement alignées sur un axe sont classées.
    pub fn sort_by_face(&mut self) {
        let mut buckets: Vec<Vec<u32>> = vec![Vec::new(); 7 * SECTIONS];
        for tri in self.indices.chunks_exact(3) {
            let v = |i: u32| self.vertices[i as usize];
            let (a, b, c) = (v(tri[0]).pos, v(tri[1]).pos, v(tri[2]).pos);
            let (u, w) = (
                [b[0] - a[0], b[1] - a[1], b[2] - a[2]],
                [c[0] - a[0], c[1] - a[1], c[2] - a[2]],
            );
            let n = [
                u[1] * w[2] - u[2] * w[1],
                u[2] * w[0] - u[0] * w[2],
                u[0] * w[1] - u[1] * w[0],
            ];
            // Face du sommet (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z), gardée seulement si le
            // triangle est vraiment perpendiculaire à cet axe (pas les torches penchées).
            let face = v(tri[0]).face() as usize;
            let axis = face / 2;
            // Le sens compte aussi : une torche murale tournée d'un demi-tour (mur −Z) garde
            // des faces perpendiculaires à X, mais une face « +X » y regarde vers −X ; rangée
            // en +X, elle serait cachée exactement quand on devrait la voir.
            // (Face 6 = plantes en croix : pas d'axe, toujours dessinées.)
            let aligned = face < 6
                && (if face.is_multiple_of(2) {
                    n[axis] > 0.0
                } else {
                    n[axis] < 0.0
                })
                && (0..3).all(|k| k == axis || n[k] == 0.0);
            let k = if aligned { face } else { 6 };
            // Tranche du côté d'où la face se voit : juste au-dessus d'une face du dessus,
            // juste en dessous d'une face du dessous. Un petit décalage seulement : une face
            // à mi-hauteur (dalle, marche d'escalier en y = 79,5) appartient à la case 79,
            // pas à la tranche suivante (sinon, l'œil entre 79,5 et 80 ne la voit plus).
            let mut cy = (a[1] + b[1] + c[1]) / 3.0;
            if aligned && axis == 1 {
                cy += if face == 2 { 0.01 } else { -0.01 };
            }
            let sec = ((cy.floor() as i32).div_euclid(16)).clamp(0, SECTIONS as i32 - 1) as usize;
            buckets[k * SECTIONS + sec].extend_from_slice(tri);
        }
        self.indices.clear();
        self.face_counts = [0; 7];
        for (i, b) in buckets.iter().enumerate() {
            let (k, sec) = (i / SECTIONS, i % SECTIONS);
            self.section_counts[k][sec] = b.len() as u32;
            self.face_counts[k] += b.len() as u32;
            self.indices.extend_from_slice(b);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.indices.is_empty() && self.reflective.is_empty() && self.translucent.is_empty()
    }
}

/// Les 6 faces : (normale, axe u, axe v) avec u × v = normale,
/// ce qui donne des quads dans le sens trigonométrique vus de l'extérieur.
/// Ordre : +X, -X, +Y, -Y, +Z, -Z.
pub const FACES: [([i32; 3], [i32; 3], [i32; 3]); 6] = [
    ([1, 0, 0], [0, 1, 0], [0, 0, 1]),
    ([-1, 0, 0], [0, 0, 1], [0, 1, 0]),
    ([0, 1, 0], [0, 0, 1], [1, 0, 0]),
    ([0, -1, 0], [1, 0, 0], [0, 0, 1]),
    ([0, 0, 1], [1, 0, 0], [0, 1, 0]),
    ([0, 0, -1], [0, 1, 0], [1, 0, 0]),
];

const P: usize = CHUNK_SIZE + 2; // largeur avec une bordure d'un bloc

/// Copie locale du chunk + une bordure prise chez les 8 voisins :
/// les lectures de voisinage deviennent de simples accès tableau.
struct Padded {
    blocks: Vec<BlockId>,
    height: usize, // nombre de couches (y de -1 à height-2)
}

/// Un chunk et ses 8 voisins, partagés (`Arc`) : de quoi mailler le chunk central
/// sur n'importe quel thread sans accéder au [`World`].
#[derive(Clone)]
pub struct Neighborhood {
    pub center: ChunkPos,
    chunks: [Option<Arc<Chunk>>; 9],
    /// Sources de lumière qui peuvent atteindre le chunk central.
    pub lights: Vec<Light>,
    /// Points où mesurer la lumière reçue (voir `MeshData::probes`).
    probes: Option<Arc<Vec<[i32; 3]>>>,
    /// (v283) Piles de tapis de plusieurs couleurs du chunk central (`World::carpets_in`).
    carpets: Option<Arc<std::collections::HashMap<u32, Vec<u8>>>>,
}

impl Neighborhood {
    /// `None` si le chunk central n'est pas chargé.
    pub fn from_world(world: &World, pos: ChunkPos) -> Option<Self> {
        world.chunk_arc(pos)?;
        let chunks = std::array::from_fn(|i| {
            let (dx, dz) = (i as i32 % 3 - 1, i as i32 / 3 - 1);
            world.chunk_arc(ChunkPos {
                x: pos.x + dx,
                z: pos.z + dz,
            })
        });
        Some(Self {
            center: pos,
            chunks,
            lights: world.lights_near(pos),
            probes: world.probes(pos),
            carpets: world.carpets_in(pos),
        })
    }

    fn get(&self, dx: i32, dz: i32) -> Option<&Chunk> {
        self.chunks[((dz + 1) * 3 + dx + 1) as usize].as_deref()
    }

    /// Bloc en coordonnées monde, si le chunk fait partie du voisinage.
    fn block_world(&self, x: i32, y: i32, z: i32) -> BlockId {
        if !(0..CHUNK_HEIGHT as i32).contains(&y) {
            return if y < 0 {
                BlockId::BEDROCK
            } else {
                BlockId::AIR
            };
        }
        let c = ChunkPos::containing(x, z);
        let (dx, dz) = (c.x - self.center.x, c.z - self.center.z);
        if dx.abs() > 1 || dz.abs() > 1 {
            return BlockId::AIR;
        }
        match self.get(dx, dz) {
            Some(ch) => ch.get(
                x.rem_euclid(CHUNK_SIZE as i32) as usize,
                y as usize,
                z.rem_euclid(CHUNK_SIZE as i32) as usize,
            ),
            None => BlockId::AIR,
        }
    }
}

/// (v283) Hauteur (seizièmes de bloc) des couches de neige ou de tapis du bloc `id` ; 0 : ce
/// n'en est pas.
fn layer_height(id: BlockId) -> u8 {
    crate::registry::Layers::of(id).map_or(0, |l| l.height())
}

/// (v283) Suites de couches d'une même sorte de la pile de tapis `id` en `b` (case du chunk
/// central), de bas en haut : (seizième du bas, du haut, sorte). `None` : pas une pile de
/// plusieurs couleurs (une seule boîte suffit).
fn carpet_runs(n: &Neighborhood, b: [i32; 3], id: BlockId) -> Option<Vec<(u8, u8, u8)>> {
    let crate::registry::Layers::Carpet { n: count, kind } = crate::registry::Layers::of(id)?
    else {
        return None;
    };
    if count < 2 {
        return None;
    }
    let index = b[0] as u32 + 16 * b[2] as u32 + 256 * b[1] as u32;
    let layers = n.carpets.as_ref()?.get(&index)?;
    if layers.len() != count as usize || layers.last() != Some(&kind) {
        return None;
    }
    let mut runs: Vec<(u8, u8, u8)> = Vec::new();
    for (y, &k) in layers.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if r.2 == k => r.1 = y as u8 + 1,
            _ => runs.push((y as u8, y as u8 + 1, k)),
        }
    }
    (runs.len() > 1).then_some(runs)
}

/// Lumière colorée autour d'un chunk : propagation en largeur depuis chaque source,
/// atténuée de 25 % par bloc, arrêtée par les blocs opaques. Les trois canaux
/// gardent le maximum reçu : deux torches de couleurs différentes se mélangent.
struct LightGrid {
    x0: i32,
    y0: i32,
    z0: i32,
    w: usize,
    h: usize,
    data: Vec<[u8; 3]>,
}

impl LightGrid {
    const MARGIN: i32 = LIGHT_RADIUS + 1;

    fn build(n: &Neighborhood) -> Option<Self> {
        if n.lights.is_empty() {
            return None;
        }
        let (ox, oz) = n.center.origin();
        let m = Self::MARGIN;
        let ymin = n.lights.iter().map(|l| l.pos[1]).min()? - m;
        let ymax = n.lights.iter().map(|l| l.pos[1]).max()? + m;
        let (y0, y1) = (ymin.max(0), ymax.min(CHUNK_HEIGHT as i32 - 1));
        let w = (CHUNK_SIZE as i32 + 2 * m) as usize;
        let h = (y1 - y0 + 1).max(1) as usize;
        let mut g = Self {
            x0: ox - m,
            y0,
            z0: oz - m,
            w,
            h,
            data: vec![[0; 3]; w * w * h],
        };

        let mut queue = VecDeque::new();
        let lit_from: Vec<[i32; 3]> = n.lights.iter().map(|l| l.pos).collect();
        for l in &n.lights {
            if let Some(i) = g.index(l.pos[0], l.pos[1], l.pos[2]) {
                let cell = &mut g.data[i];
                *cell = std::array::from_fn(|k| cell[k].max(l.rgb[k]));
                queue.push_back(l.pos);
            }
        }
        while let Some(p) = queue.pop_front() {
            let Some(i) = g.index(p[0], p[1], p[2]) else {
                continue;
            };
            let v = g.data[i];
            let next = v.map(|c| (c as u16 * 3 / 4) as u8);
            if next.iter().all(|&c| c < 4) {
                continue;
            }
            // Couverture des faces de la case de départ (dalle, escalier) ; la source
            // elle-même rayonne de tous côtés.
            let here = match light_cover(n.block_world(p[0], p[1], p[2])) {
                [0, 0, 0, 0, 0, 0] => [0; 6],
                _ if lit_from.contains(&p) => [0; 6],
                c => c,
            };
            for (face, d) in [
                [1, 0, 0],
                [-1, 0, 0],
                [0, 1, 0],
                [0, -1, 0],
                [0, 0, 1],
                [0, 0, -1],
            ]
            .into_iter()
            .enumerate()
            {
                if here[face] == u16::MAX {
                    continue;
                }
                let q = add(p, d);
                let Some(j) = g.index(q[0], q[1], q[2]) else {
                    continue;
                };
                let cur = g.data[j];
                if (0..3).all(|k| next[k] <= cur[k]) {
                    continue;
                }
                // Passage fermé si les deux faces en contact (`face` ici, `face ^ 1` en face)
                // couvrent ensemble toute la surface : bloc plein, ou dalle du bas contre
                // dalle du haut…
                let there = light_cover(n.block_world(q[0], q[1], q[2]))[face ^ 1];
                if here[face] | there == u16::MAX {
                    continue;
                }
                g.data[j] = std::array::from_fn(|k| cur[k].max(next[k]));
                queue.push_back(q);
            }
        }
        Some(g)
    }

    #[inline]
    fn index(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let (lx, ly, lz) = (x - self.x0, y - self.y0, z - self.z0);
        if lx < 0
            || lz < 0
            || ly < 0
            || lx >= self.w as i32
            || lz >= self.w as i32
            || ly >= self.h as i32
        {
            return None;
        }
        Some((ly as usize * self.w + lz as usize) * self.w + lx as usize)
    }

    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> [u8; 3] {
        self.index(x, y, z).map_or([0; 3], |i| self.data[i])
    }
}

/// Pavé `min`..`max` d'un bloc, avec une transformation des sommets (torche murale penchée).
#[allow(clippy::too_many_arguments)]
fn emit_box_xf(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    id: BlockId,
    light: [[u8; 4]; 6],
    extra: u32,
    skip: impl Fn(usize) -> bool,
    xf: &dyn Fn([f32; 3]) -> [f32; 3],
    local_uv: bool,
) {
    emit_box_t(
        out,
        min,
        max,
        id,
        &|f| face_tex(id, f),
        light,
        extra,
        skip,
        xf,
        if local_uv { UV_LOCAL } else { UV_WORLD },
    );
}

/// Pavé texturé par morceaux : `rects[face]` = rectangle (u0, v0, u1, v1, en pixels de la
/// texture 16 × 16) plaqué sur chaque face (ordre de `FACES`). Coordonnées en blocs.
fn emit_box_uv(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    layer: u32,
    rects: [[f32; 4]; 6],
    light: [u8; 4],
) {
    let e = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    let axis = |a: [i32; 3]| a.iter().position(|&c| c != 0).unwrap_or(0);
    for (face, &(n, u, v)) in FACES.iter().enumerate() {
        let base: [f32; 3] = std::array::from_fn(|i| min[i] + if n[i] > 0 { e[i] } else { 0.0 });
        let (du, dv) = (e[axis(u)], e[axis(v)]);
        let start = out.vertices.len() as u32;
        let r = rects[face];
        for (a, c) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p: [f32; 3] =
                std::array::from_fn(|i| base[i] + a * du * u[i] as f32 + c * dv * v[i] as f32);
            // Place dans le pavé (0..1), comme le shader la tirerait d'un bloc droit.
            let f = |i: usize| (p[i] - min[i]) / e[i].max(1e-6);
            let (fu, fv) = match axis(n) {
                0 => (f(2), 1.0 - f(1)),
                1 => (f(0), f(2)),
                _ => (f(0), 1.0 - f(1)),
            };
            let uv = [
                (r[0] + (r[2] - r[0]) * fu) / 16.0,
                (r[1] + (r[3] - r[1]) * fv) / 16.0,
            ];
            let q = uv.map(|t| (t.clamp(0.0, 1.99) * 128.0).round() as u32);
            out.vertices.push(Vertex {
                pos: p,
                data: Vertex::block_data(face as u32, 3, light),
                tex: layer | TEX_LOCAL_UV | q[0] << 16 | q[1] << 24,
            });
        }
        out.indices
            .extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|i| start + i));
    }
}

/// Deux plans verticaux en croix (anse, chaîne), texturés par le rectangle `r` (pixels),
/// de `a` à `b` (coordonnées en blocs, coins opposés).
fn emit_cross_uv(
    out: &mut MeshData,
    a: [f32; 3],
    b: [f32; 3],
    layer: u32,
    r: [f32; 4],
    light: [u8; 4],
) {
    let c = [(a[0] + b[0]) / 2.0, (a[2] + b[2]) / 2.0];
    // Plans droits (le long de X et de Z), pas en biais.
    let h = (b[0] - a[0]).abs().max((b[2] - a[2]).abs()) / 2.0;
    let uv = [[r[0], r[3]], [r[2], r[3]], [r[2], r[1]], [r[0], r[1]]];
    for (dx, dz) in [(h, 0.0), (0.0, h)] {
        let quad = [
            [c[0] - dx, a[1], c[1] - dz],
            [c[0] + dx, a[1], c[1] + dz],
            [c[0] + dx, b[1], c[1] + dz],
            [c[0] - dx, b[1], c[1] - dz],
        ];
        for order in [[0u32, 1, 2, 2, 3, 0], [0, 2, 1, 2, 0, 3]] {
            let start = out.vertices.len() as u32;
            for (p, t) in quad.into_iter().zip(uv) {
                let q = t.map(|v| ((v / 16.0).clamp(0.0, 1.99) * 128.0).round() as u32);
                out.vertices.push(Vertex {
                    pos: p,
                    data: Vertex::block_data(6, 3, light),
                    tex: layer | TEX_LOCAL_UV | q[0] << 16 | q[1] << 24,
                });
            }
            out.indices.extend_from_slice(&order.map(|i| start + i));
        }
    }
}

/// Lanterne (et lanterne des âmes) en 3D, comme dans Minecraft : corps, chapeau, anse
/// (posée) ou chaîne (suspendue), taillés dans sa texture (`o` : coin de la case).
fn emit_lantern(
    out: &mut MeshData,
    o: [f32; 3],
    id: BlockId,
    light: [u8; 4],
    hanging: bool,
    chained: bool,
) {
    let layer = face_tex(id, 0);
    let px = |x: f32, y: f32, z: f32| [o[0] + x / 16.0, o[1] + y / 16.0, o[2] + z / 16.0];
    let dy = if hanging { 1.0 } else { 0.0 };
    let side = [0.0, 2.0, 6.0, 9.0];
    let cap = [0.0, 9.0, 6.0, 15.0];
    emit_box_uv(
        out,
        px(5.0, dy, 5.0),
        px(11.0, 7.0 + dy, 11.0),
        layer,
        [side, side, cap, cap, side, side],
        light,
    );
    let side = [1.0, 0.0, 5.0, 2.0];
    let cap = [1.0, 10.0, 5.0, 14.0];
    emit_box_uv(
        out,
        px(6.0, 7.0 + dy, 6.0),
        px(10.0, 9.0 + dy, 10.0),
        layer,
        [side, side, cap, cap, side, side],
        light,
    );
    if hanging && !chained {
        // Suspendue dans le vide : ni chaîne ni anse.
    } else if hanging {
        // Chaîne jusqu'au plafond : deux maillons pleins (le haut de la texture), droits.
        // La même chaîne pour les deux lanternes (celle de la lanterne des âmes).
        let layer = crate::registry::registry()
            .by_key("soul_lantern")
            .map_or(layer, |b| face_tex(b, 0));
        for y in [10.0, 13.0] {
            emit_cross_uv(
                out,
                px(6.5, y, 8.0),
                px(9.5, y + 3.0, 8.0),
                layer,
                [11.0, 1.0, 14.0, 5.0],
                light,
            );
        }
    } else {
        // Anse.
        emit_cross_uv(
            out,
            px(6.5, 9.0, 8.0),
            px(9.5, 11.0, 8.0),
            layer,
            [11.0, 1.0, 14.0, 3.0],
            light,
        );
    }
}

/// Gonds d'une porte : axe de sa largeur (0 = X, 2 = Z) et vrai s'ils sont du côté haut
/// de cet axe. La texture a ses gonds à gauche (colonne 0) et sa poignée à droite : elle
/// est posée des gonds vers le bout libre, sur les deux faces, dans les quatre sens.
///
/// - Fermée (`porte:moitié:côté`) : gonds du côté `door_turn` du jeu ; le battant d'une
///   double porte dont le jumeau (même porte, même moitié, ouvert ou fermé) est de ce
///   côté-là les a de l'autre côté (gonds à l'extérieur, poignées au milieu).
/// - Ouverte (`…:o`) : rangée contre le côté où elle a tourné, gonds vers le côté qu'elle
///   fermait. `…:m` : ouverte, gonds inversés (battant droit d'une double porte).
///
/// `family` : la case voisine dans cette direction porte-t-elle la même porte ?
fn door_hinge(key: &str, family: impl Fn([i32; 3], &str) -> bool) -> Option<(usize, bool)> {
    if !key.starts_with("door_") {
        return None;
    }
    let mut it = key.split(':');
    let (wood, half, side) = (it.next()?, it.next()?, it.next()?.parse::<u8>().ok()?);
    let state = it.next();
    // Côtés : 0 +X, 1 −X, 4 +Z, 5 −Z. Quart de tour du jeu (`door_turn`) et son inverse.
    let turn = |s: u8| match s {
        1 => 5,
        5 => 0,
        0 => 4,
        _ => 1,
    };
    let back = |s: u8| match s {
        5 => 1,
        0 => 5,
        4 => 0,
        _ => 4,
    };
    let opposite = |s: u8| match s {
        0 => 1,
        1 => 0,
        4 => 5,
        _ => 4,
    };
    let dir = |s: u8| match s {
        0 => [1, 0, 0],
        1 => [-1, 0, 0],
        4 => [0, 0, 1],
        _ => [0, 0, -1],
    };
    if !matches!(side, 0 | 1 | 4 | 5) {
        return None;
    }
    let hinge = match state {
        Some("o") => back(side),
        Some("m") => back(opposite(side)),
        _ => {
            let t = turn(side);
            if family(dir(t), &format!("{wood}:{half}:")) {
                opposite(t)
            } else {
                t
            }
        }
    };
    Some((if hinge < 2 { 0 } else { 2 }, hinge == 0 || hinge == 4))
}

/// Battant de porte : pavé dont la texture va des gonds (colonne 0) au bout libre
/// (colonne 16) sur les deux grandes faces ; la tranche des gonds montre les colonnes des
/// gonds, celle du bout libre les colonnes de la poignée, le dessus les lignes du haut.
#[allow(clippy::too_many_arguments)]
fn emit_door(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    id: BlockId,
    light: [[u8; 4]; 6],
    skip: impl Fn(usize) -> bool,
    width: usize,
    hinge_high: bool,
) {
    let e = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    let cell = min.map(|v| v.floor());
    let thin = 2 - width;
    let axis = |a: [i32; 3]| a.iter().position(|&c| c != 0).unwrap_or(0);
    for (face, &(n, u, v)) in FACES.iter().enumerate() {
        if skip(face) {
            continue;
        }
        let base: [f32; 3] = std::array::from_fn(|i| min[i] + if n[i] > 0 { e[i] } else { 0.0 });
        let (du, dv) = (e[axis(u)], e[axis(v)]);
        let start = out.vertices.len() as u32;
        let layer = face_tex(id, face as u32);
        for (a, c) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p: [f32; 3] =
                std::array::from_fn(|i| base[i] + a * du * u[i] as f32 + c * dv * v[i] as f32);
            let l: [f32; 3] = std::array::from_fn(|i| p[i] - cell[i]);
            // Des gonds (0) au bout libre (1) ; dans l'épaisseur (0 à 3/16).
            let w = if hinge_high { 1.0 - l[width] } else { l[width] };
            let t = l[thin] - (min[thin] - cell[thin]);
            let uv = match axis(n) {
                1 => [w, t],
                k if k == thin => [w, 1.0 - l[1]],
                // Tranches : celle des gonds, celle du bout libre.
                _ if (n[width] > 0) == hinge_high => [t, 1.0 - l[1]],
                _ => [1.0 - e[thin] + t, 1.0 - l[1]],
            };
            let q = uv.map(|t| (t.clamp(0.0, 1.99) * 128.0).round() as u32);
            out.vertices.push(Vertex {
                pos: p,
                data: Vertex::block_data(face as u32, 3, light[face]) | reflect_bits(id),
                tex: layer | TEX_LOCAL_UV | q[0] << 16 | q[1] << 24,
            });
        }
        out.indices
            .extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|i| start + i));
    }
}

/// Coordonnées de texture d'`emit_box_t` : tirées de la position par le shader ou écrites
/// dans les sommets.
const UV_WORLD: u8 = 0;
const UV_LOCAL: u8 = 1;
/// Comme `UV_LOCAL`, la texture du dessus et du dessous tournée d'un quart de tour.
const UV_TOPSWAP: u8 = 3;
/// (v381) Comme `UV_LOCAL`, la texture des deux grandes faces d'une trappe tournée selon sa
/// charnière (`PanelUv::mode`) ; ses tranches gardent celle tirée de la position.
const UV_PANEL: u8 = 4;

/// (v381) Sens de la texture des deux grandes faces d'une trappe (`trapdoor_uv`), depuis les
/// coordonnées que le shader tire de la position (`block_uv`) : u et v échangés, puis v
/// retourné.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PanelUv {
    /// Axe des grandes faces (0 X, 1 Y, 2 Z).
    pub axis: usize,
    pub swap: bool,
    pub flip_v: bool,
}

impl PanelUv {
    fn mode(self) -> u8 {
        UV_PANEL | (self.axis as u8) << 3 | u8::from(self.swap) << 5 | u8::from(self.flip_v) << 6
    }

    fn of_mode(mode: u8) -> Option<PanelUv> {
        (mode & UV_PANEL != 0).then_some(PanelUv {
            axis: usize::from(mode >> 3 & 3),
            swap: mode & 1 << 5 != 0,
            flip_v: mode & 1 << 6 != 0,
        })
    }

    /// Coordonnées de texture d'un point d'une grande face, depuis celles tirées de sa
    /// position.
    fn apply(self, uv: [f32; 2]) -> [f32; 2] {
        let [u, v] = if self.swap { [uv[1], uv[0]] } else { uv };
        [u, if self.flip_v { 1.0 - v } else { v }]
    }

    /// L'inverse d'`apply`.
    fn unapply(self, uv: [f32; 2]) -> [f32; 2] {
        let uv = [uv[0], if self.flip_v { 1.0 - uv[1] } else { uv[1] }];
        if self.swap {
            [uv[1], uv[0]]
        } else {
            uv
        }
    }
}

/// (v381) « Quand j'ouvre ou je ferme une trappe en général, elle doit rester tournée dans le
/// même sens de texture ; là elle change de sens à l'ouverture » (Viendax, 29 novembre). La
/// texture d'une trappe était tirée de sa position, comme celle d'un bloc plein : fermée, ses
/// fentes allaient toujours le long de X ; ouverte, à l'horizontale. Une trappe dont la
/// charnière est le long de Z tournait donc d'un quart de tour en s'ouvrant.
///
/// Maintenant, pour celui qui l'ouvre (devant son bout libre, tourné vers sa charnière), la
/// texture garde son sens : le long de la charnière, elle ne bouge pas (u, la même coordonnée
/// du monde, ouverte comme fermée : les fentes restent parallèles à la charnière) ; et il la
/// voit droite, le haut de la texture en haut de sa vue, fermée (vue d'en haut au sol, d'en bas
/// au plafond) comme ouverte (de face). Ouverte, une trappe garde la texture tirée de sa
/// position (déjà droite de face) ; fermée, celle-ci est tournée selon sa charnière. `None` :
/// pas une trappe, ou une trappe fermée sans charnière (d'avant, ou d'une carte importée : elle
/// se relève à l'opposé de celui qui l'ouvre), qui garde la texture tirée de sa position.
pub fn trapdoor_uv(id: BlockId) -> Option<PanelUv> {
    let t = crate::registry::trapdoor_of(id).filter(|t| t.closed())?;
    // Tirée de la position, la texture du dessus et du dessous va en u le long de X, en v le
    // long de Z (de −Z vers +Z). Charnière le long de X (côtés ±Z) : u garde X ; le long de Z
    // (côtés ±X) : u et v échangés, u le long de Z. Puis v : au sol, il part de la charnière
    // (en haut de la vue de celui qui ouvre) ; au plafond, du bout libre (vu d'en bas, le bout
    // le plus loin est le plus bas dans la vue).
    let hinge = t.hinge?;
    // v tiré de la position vaut 0 du côté de la charnière (côtés −Z, −X) ?
    let zero_at_hinge = matches!(hinge, 5 | 1);
    let ceiling = t.side == 2;
    Some(PanelUv {
        axis: 1,
        swap: hinge < 2,
        flip_v: zero_at_hinge == ceiling,
    })
}

/// Comme `emit_box_xf`, avec la texture de chaque face donnée par `tex_of`.
#[allow(clippy::too_many_arguments)]
fn emit_box_t(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    id: BlockId,
    tex_of: &dyn Fn(u32) -> u32,
    light: [[u8; 4]; 6],
    extra: u32,
    skip: impl Fn(usize) -> bool,
    xf: &dyn Fn([f32; 3]) -> [f32; 3],
    local_uv: u8,
) {
    let e = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    let cell = min.map(|v| v.floor());
    let axis = |a: [i32; 3]| a.iter().position(|&c| c != 0).unwrap_or(0);
    for (face, &(n, u, v)) in FACES.iter().enumerate() {
        if skip(face) {
            continue;
        }
        let base: [f32; 3] = std::array::from_fn(|i| min[i] + if n[i] > 0 { e[i] } else { 0.0 });
        let (du, dv) = (e[axis(u)], e[axis(v)]);
        let start = out.vertices.len() as u32;
        let tex = tex_of(face as u32) | extra;
        // (v281) « Les torches n'apparaissent pas bien selon là où on les place » : `xf` tourne
        // la torche murale vers son mur (d'un quart ou d'un demi-tour) ; la face gardait le
        // numéro de son axe d'avant, et le shader, qui juge avec lui si on la voit de dos
        // (`from_behind`), jetait ses côtés : il ne restait que le dessus du bâton, un trait
        // sombre. Le numéro écrit est celui de l'axe vers lequel elle regarde vraiment (sa
        // lumière aussi) ; sa texture reste celle de sa face d'origine.
        let shown = {
            let a = xf(base);
            let b = xf(std::array::from_fn(|i| base[i] + n[i] as f32));
            let d: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
            let k = (0..3)
                .max_by(|&i, &j| d[i].abs().total_cmp(&d[j].abs()))
                .unwrap_or(0);
            (k * 2) as u32 + u32::from(d[k] < 0.0)
        };
        for (a, c) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p: [f32; 3] =
                std::array::from_fn(|i| base[i] + a * du * u[i] as f32 + c * dv * v[i] as f32);
            let mut tex = tex;
            if local_uv != UV_WORLD {
                // Mêmes coordonnées que le shader tire de la position d'un bloc droit.
                let l: [f32; 3] = std::array::from_fn(|i| p[i] - cell[i]);
                let mut uv = match axis(n) {
                    0 => [l[2], 1.0 - l[1]],
                    1 if local_uv == UV_TOPSWAP => [l[2], l[0]],
                    1 => [l[0], l[2]],
                    _ => [l[0], 1.0 - l[1]],
                };
                // (v381) Grande face d'une trappe : tournée selon sa charnière.
                if let Some(panel) = PanelUv::of_mode(local_uv).filter(|q| q.axis == axis(n)) {
                    uv = panel.apply(uv);
                }
                let q = uv.map(|t| (t.clamp(0.0, 1.99) * 128.0).round() as u32);
                tex |= TEX_LOCAL_UV | q[0] << 16 | q[1] << 24;
            }
            out.vertices.push(Vertex {
                pos: xf(p),
                data: Vertex::block_data(shown, 3, light[face]) | reflect_bits(id),
                tex,
            });
        }
        out.indices
            .extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|i| start + i));
    }
}

/// (v376) Les faces d'un pavé vues de dedans : pour un bloc dont la texture est trouée de part
/// en part (la poutre de scène, `registry::is_truss`), on voit par les trous de la face de
/// devant le dedans de la face du fond. Chaque face est redessinée sur le plan d'en face,
/// tournée vers l'intérieur (même sens, même texture tirée de sa place). `skip` : les faces
/// du dehors qui ne sont pas dessinées ; leur dedans ne l'est pas non plus.
fn emit_box_inside(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    id: BlockId,
    tex_of: &dyn Fn(u32) -> u32,
    light: [[u8; 4]; 6],
    skip: impl Fn(usize) -> bool,
) {
    let e = [max[0] - min[0], max[1] - min[1], max[2] - min[2]];
    let axis = |a: [i32; 3]| a.iter().position(|&c| c != 0).unwrap_or(0);
    for (face, &(n, u, v)) in FACES.iter().enumerate() {
        // Sur le plan de la face d'en face (`face ^ 1`).
        if skip(face ^ 1) {
            continue;
        }
        let base: [f32; 3] = std::array::from_fn(|i| min[i] + if n[i] < 0 { e[i] } else { 0.0 });
        let (du, dv) = (e[axis(u)], e[axis(v)]);
        let start = out.vertices.len() as u32;
        let tex = tex_of(face as u32);
        for (a, c) in [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
            let p: [f32; 3] =
                std::array::from_fn(|i| base[i] + a * du * u[i] as f32 + c * dv * v[i] as f32);
            out.vertices.push(Vertex {
                pos: p,
                data: Vertex::block_data(face as u32, 3, light[face ^ 1]) | reflect_bits(id),
                tex,
            });
        }
        out.indices
            .extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|i| start + i));
    }
}

/// Bords des trous d'un bloc fin (pavé plein sur deux axes, mince sur le troisième) : pour
/// chaque pixel transparent de sa grande face voisin d'un pixel plein, une petite face sur
/// toute l'épaisseur, tournée vers le trou, de la couleur de ce pixel plein. `panel` : la
/// texture des grandes faces tournée (trappe, `trapdoor_uv`) ; les bords suivent ses trous.
#[allow(clippy::too_many_arguments)]
fn emit_hole_walls(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    mn: [u8; 3],
    mx: [u8; 3],
    id: BlockId,
    light: [u8; 4],
    panel: Option<PanelUv>,
) {
    // Axe mince : le seul qui ne fait pas tout le bloc.
    let thin: Vec<usize> = (0..3).filter(|&i| mn[i] != 0 || mx[i] != 16).collect();
    let [k] = thin[..] else { return };
    // Texture de la grande face (celle qui regarde vers +k).
    let big = [0u32, 2, 4][k];
    let layer = face_tex(id, big) as usize;
    let mask = match CUTOUTS.read() {
        Ok(c) => match c.get(layer) {
            Some(m) => *m,
            None => return,
        },
        Err(_) => return,
    };
    if mask.iter().all(|&r| r == u16::MAX) {
        return;
    }
    let solid = |u: i32, v: i32| {
        (0..16).contains(&u) && (0..16).contains(&v) && mask[v as usize] >> u & 1 == 1
    };
    let cell = min.map(|v| v.floor());
    let panel = panel.filter(|p| p.axis == k);
    // Point du bloc pour (u, v) de la texture (0..1) et t le long de l'épaisseur.
    let at = |u: f32, v: f32, t: f32| -> [f32; 3] {
        let [u, v] = panel.map_or([u, v], |p| p.unapply([u, v]));
        let l = match k {
            0 => [t, 1.0 - v, u],
            1 => [u, t, v],
            _ => [u, 1.0 - v, t],
        };
        std::array::from_fn(|i| cell[i] + l[i])
    };
    // Face du bloc qui va du pixel (u, v) de la texture vers son voisin (u + du, v + dv).
    let toward = |u: i32, v: i32, du: i32, dv: i32| -> usize {
        let c = |u: i32, v: i32| at((u as f32 + 0.5) / 16.0, (v as f32 + 0.5) / 16.0, 0.0);
        let (a, b) = (c(u, v), c(u + du, v + dv));
        let d: [f32; 3] = std::array::from_fn(|i| b[i] - a[i]);
        let i = (0..3)
            .max_by(|&i, &j| d[i].abs().total_cmp(&d[j].abs()))
            .unwrap_or(0);
        i * 2 + usize::from(d[i] < 0.0)
    };
    let (t0, t1) = (min[k] - cell[k], max[k] - cell[k]);
    let tex = layer as u32 | TEX_SHARP | TEX_LOCAL_UV;
    let px = 1.0 / 16.0;
    for v in 0..16i32 {
        for u in 0..16i32 {
            if !solid(u, v) {
                continue;
            }
            let q = [(u * 8 + 4) as u32, (v * 8 + 4) as u32];
            let tex = tex | q[0] << 16 | q[1] << 24;
            // Voisin transparent (dans la texture) : un bord, tourné vers lui.
            for (du, dv) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nu, nv) = (u + du, v + dv);
                if !(0..16).contains(&nu) || !(0..16).contains(&nv) || solid(nu, nv) {
                    continue;
                }
                let face = toward(u, v, du, dv);
                // Les quatre coins : le bord du pixel, sur l'épaisseur.
                let (u0, u1, v0, v1) = if du != 0 {
                    let e = (u + du.max(0)) as f32 * px;
                    (e, e, v as f32 * px, (v + 1) as f32 * px)
                } else {
                    let e = (v + dv.max(0)) as f32 * px;
                    (u as f32 * px, (u + 1) as f32 * px, e, e)
                };
                let corners = [
                    at(u0, v0, t0),
                    at(u1, v1, t0),
                    at(u1, v1, t1),
                    at(u0, v0, t1),
                ];
                // Sens des triangles selon la normale voulue.
                let (nrm, _, _) = FACES[face];
                let e1: [f32; 3] = std::array::from_fn(|i| corners[1][i] - corners[0][i]);
                let e2: [f32; 3] = std::array::from_fn(|i| corners[3][i] - corners[0][i]);
                let c = [
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ];
                let dot: f32 = (0..3).map(|i| c[i] * nrm[i] as f32).sum();
                let start = out.vertices.len() as u32;
                for p in corners {
                    out.vertices.push(Vertex {
                        pos: p,
                        data: Vertex::block_data(face as u32, 3, light) | reflect_bits(id),
                        tex,
                    });
                }
                let order = if dot > 0.0 {
                    [0, 1, 2, 2, 3, 0]
                } else {
                    [0, 3, 2, 2, 1, 0]
                };
                out.indices.extend_from_slice(&order.map(|i| start + i));
            }
        }
    }
}

/// (v165) Bords des trous d'une porte (fenêtres de sa texture), comme `emit_hole_walls`
/// pour les trappes : à l'intérieur d'un trou, on voit son bord sur toute l'épaisseur de la
/// porte (la couleur du pixel du bord), pas le vide. La texture va des gonds au bout libre
/// le long de `width` (retournée si `hinge_high`), de haut en bas.
#[allow(clippy::too_many_arguments)]
fn emit_door_hole_walls(
    out: &mut MeshData,
    min: [f32; 3],
    max: [f32; 3],
    id: BlockId,
    light: [u8; 4],
    width: usize,
    hinge_high: bool,
) {
    let k = 2 - width;
    let layer = face_tex(id, [0u32, 2, 4][k]) as usize;
    let mask = match CUTOUTS.read() {
        Ok(c) => match c.get(layer) {
            Some(m) => *m,
            None => return,
        },
        Err(_) => return,
    };
    if mask.iter().all(|&r| r == u16::MAX) {
        return;
    }
    let solid = |u: i32, v: i32| {
        (0..16).contains(&u) && (0..16).contains(&v) && mask[v as usize] >> u & 1 == 1
    };
    let cell = min.map(|v| v.floor());
    // Point du bloc pour (u, v) de la texture (0..1) et t le long de l'épaisseur.
    let at = |u: f32, v: f32, t: f32| -> [f32; 3] {
        let mut l = [0.0f32; 3];
        l[width] = if hinge_high { 1.0 - u } else { u };
        l[1] = 1.0 - v;
        l[k] = t;
        std::array::from_fn(|i| cell[i] + l[i])
    };
    // Faces du bloc qui vont vers +u (vers le bout libre) et +v (vers le bas).
    let plus = [0usize, 2, 4][width];
    let face_u = if hinge_high { plus ^ 1 } else { plus };
    let face_v = 3usize;
    let (t0, t1) = (min[k] - cell[k], max[k] - cell[k]);
    let tex = layer as u32 | TEX_SHARP | TEX_LOCAL_UV;
    let px = 1.0 / 16.0;
    for v in 0..16i32 {
        for u in 0..16i32 {
            if !solid(u, v) {
                continue;
            }
            let q = [(u * 8 + 4) as u32, (v * 8 + 4) as u32];
            let tex = tex | q[0] << 16 | q[1] << 24;
            for (du, dv) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                let (nu, nv) = (u + du, v + dv);
                if !(0..16).contains(&nu) || !(0..16).contains(&nv) || solid(nu, nv) {
                    continue;
                }
                let face = match (du, dv) {
                    (1, _) => face_u,
                    (-1, _) => face_u ^ 1,
                    (_, 1) => face_v,
                    _ => face_v ^ 1,
                };
                let (u0, u1, v0, v1) = if du != 0 {
                    let e = (u + du.max(0)) as f32 * px;
                    (e, e, v as f32 * px, (v + 1) as f32 * px)
                } else {
                    let e = (v + dv.max(0)) as f32 * px;
                    (u as f32 * px, (u + 1) as f32 * px, e, e)
                };
                let corners = [
                    at(u0, v0, t0),
                    at(u1, v1, t0),
                    at(u1, v1, t1),
                    at(u0, v0, t1),
                ];
                let (nrm, _, _) = FACES[face];
                let e1: [f32; 3] = std::array::from_fn(|i| corners[1][i] - corners[0][i]);
                let e2: [f32; 3] = std::array::from_fn(|i| corners[3][i] - corners[0][i]);
                let c = [
                    e1[1] * e2[2] - e1[2] * e2[1],
                    e1[2] * e2[0] - e1[0] * e2[2],
                    e1[0] * e2[1] - e1[1] * e2[0],
                ];
                let dot: f32 = (0..3).map(|i| c[i] * nrm[i] as f32).sum();
                let start = out.vertices.len() as u32;
                for p in corners {
                    out.vertices.push(Vertex {
                        pos: p,
                        data: Vertex::block_data(face as u32, 3, light) | reflect_bits(id),
                        tex,
                    });
                }
                let order = if dot > 0.0 {
                    [0, 1, 2, 2, 3, 0]
                } else {
                    [0, 3, 2, 2, 1, 0]
                };
                out.indices.extend_from_slice(&order.map(|i| start + i));
            }
        }
    }
}

/// Repère d'une torche murale : penchée de 22,5° en s'écartant du mur, pied contre le mur,
/// puis tournée vers le mur `d` (0 +X, 1 −X, 4 +Z, 5 −Z). Coordonnées locales 0..1.
pub fn wall_torch_xf(d: u8, p: [f32; 3]) -> [f32; 3] {
    let (s, c) = 22.5f32.to_radians().sin_cos();
    let dz = p[2] - 0.5;
    let y = p[1] * c + dz * s;
    let z = -p[1] * s + dz * c;
    let (x, y, z) = (p[0], y + 0.2, z + 0.9375);
    let (x, z) = match d {
        0 => (z, 1.0 - x),
        1 => (1.0 - z, x),
        5 => (1.0 - x, 1.0 - z),
        _ => (x, z),
    };
    [x, y, z]
}

/// Deux plans diagonaux visibles des deux côtés (plantes).
fn emit_cross(out: &mut MeshData, o: [f32; 3], id: BlockId, light: [u8; 4]) {
    emit_cross_at(out, o, id, light, 1.0);
}

/// Plante en croix réduite (`size` : hauteur et largeur, en blocs), centrée dans la case.
/// Coordonnées de texture écrites (la plante n'est pas alignée sur la grille).
fn emit_cross_at(out: &mut MeshData, o: [f32; 3], id: BlockId, light: [u8; 4], size: f32) {
    let mut tex = face_tex(id, 6);
    let (y0, y1) = (o[1], o[1] + size);
    let (lo, hi) = (0.5 - 0.4 * size, 0.5 + 0.4 * size);
    if size != 1.0 {
        tex |= TEX_LOCAL_UV;
    }
    for (a, b) in [([lo, lo], [hi, hi]), ([lo, hi], [hi, lo])] {
        let p = |c: [f32; 2], y: f32| [o[0] + c[0], y, o[2] + c[1]];
        let quad = [p(a, y0), p(b, y0), p(b, y1), p(a, y1)];
        let uv = [[0.0f32, 1.0], [1.0, 1.0], [1.0, 0.0], [0.0, 0.0]];
        for order in [[0u32, 1, 2, 2, 3, 0], [0, 2, 1, 2, 0, 3]] {
            let start = out.vertices.len() as u32;
            for (q, t) in quad.into_iter().zip(uv) {
                let tex = if tex & TEX_LOCAL_UV != 0 {
                    let q = t.map(|v| (v * 128.0).round() as u32);
                    tex | q[0] << 16 | q[1] << 24
                } else {
                    tex
                };
                out.vertices.push(Vertex {
                    pos: q,
                    data: Vertex::block_data(6, 3, light),
                    tex,
                });
            }
            out.indices.extend_from_slice(&order.map(|i| start + i));
        }
    }
}

/// Lumière du ciel autour d'un chunk (niveaux 0..15) : 15 sous le ciel ouvert, puis −1
/// par bloc en s'éloignant des zones ouvertes (surplombs, entrées de grottes) ; les grottes
/// fermées restent à 0. Les blocs pleins l'arrêtent.
struct SkyGrid {
    x0: i32,
    z0: i32,
    w: usize,
    /// Couche la plus basse calculée : en dessous, rien ne peut éclairer une face du chunk.
    y0: usize,
    h: usize,
    data: Vec<u8>,
}

impl SkyGrid {
    const MARGIN: i32 = 15;

    fn build(n: &Neighborhood) -> Self {
        let (ox, oz) = n.center.origin();
        let m = Self::MARGIN;
        let w = (CHUNK_SIZE as i32 + 2 * m) as usize;
        let (mut top, mut bottom) = (0, CHUNK_HEIGHT);
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = n.get(dx, dz) {
                    top = top.max(c.top());
                    bottom = bottom.min(c.bottom());
                }
            }
        }
        let h_abs = (top + 2).min(CHUNK_HEIGHT);
        // Tranches vides sous le plus bas bloc : la lumière du ciel ne va pas à plus de
        // 15 blocs, donc rien sous `bottom − 16` ne peut changer l'éclairage d'une face.
        // Une carte flottante (Dust II, îles) n'est plus calculée jusqu'au fond du monde.
        let y0 = bottom.saturating_sub(16).min(h_abs);
        let h = h_abs - y0;
        let (x0, z0) = (ox - m, oz - m);
        let idx = |x: usize, y: usize, z: usize| (y * w + z) * w + x;
        let mut opaque = vec![false; w * w * h];
        let mut data = vec![0u8; w * w * h];
        for z in 0..w {
            for x in 0..w {
                // Colonne lue directement dans son chunk (une recherche par colonne, pas par bloc).
                let (wx, wz) = (x0 + x as i32, z0 + z as i32);
                let c = ChunkPos::containing(wx, wz);
                let (dx, dz) = (c.x - n.center.x, c.z - n.center.z);
                let chunk = if dx.abs() <= 1 && dz.abs() <= 1 {
                    n.get(dx, dz)
                } else {
                    None
                };
                let (lx, lz) = (
                    wx.rem_euclid(CHUNK_SIZE as i32) as usize,
                    wz.rem_euclid(CHUNK_SIZE as i32) as usize,
                );
                let mut open = true;
                for y in (0..h).rev() {
                    let o = chunk.is_some_and(|ch| ch.get(lx, y + y0, lz).is_opaque());
                    opaque[idx(x, y, z)] = o;
                    if o {
                        open = false;
                    }
                    if open {
                        data[idx(x, y, z)] = 15;
                    }
                }
            }
        }
        // Diffusion vers les zones couvertes.
        let mut queue = VecDeque::new();
        let dirs: [[i32; 3]; 6] = [
            [1, 0, 0],
            [-1, 0, 0],
            [0, 1, 0],
            [0, -1, 0],
            [0, 0, 1],
            [0, 0, -1],
        ];
        let inside = |x: i32, y: i32, z: i32| {
            x >= 0 && z >= 0 && y >= 0 && (x as usize) < w && (z as usize) < w && (y as usize) < h
        };
        for y in 0..h {
            for z in 0..w {
                for x in 0..w {
                    if data[idx(x, y, z)] != 15 {
                        continue;
                    }
                    let edge = dirs.iter().any(|d| {
                        let (a, b, c) = (x as i32 + d[0], y as i32 + d[1], z as i32 + d[2]);
                        inside(a, b, c) && {
                            let i = idx(a as usize, b as usize, c as usize);
                            !opaque[i] && data[i] < 14
                        }
                    });
                    if edge {
                        queue.push_back((x as i32, y as i32, z as i32));
                    }
                }
            }
        }
        while let Some((x, y, z)) = queue.pop_front() {
            let v = data[idx(x as usize, y as usize, z as usize)];
            if v <= 1 {
                continue;
            }
            for d in dirs {
                let (a, b, c) = (x + d[0], y + d[1], z + d[2]);
                if !inside(a, b, c) {
                    continue;
                }
                let i = idx(a as usize, b as usize, c as usize);
                if !opaque[i] && data[i] < v - 1 {
                    data[i] = v - 1;
                    queue.push_back((a, b, c));
                }
            }
        }
        Self {
            x0,
            z0,
            w,
            y0,
            h,
            data,
        }
    }

    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> u8 {
        let (lx, lz) = (x - self.x0, z - self.z0);
        let y = y - self.y0 as i32;
        if y >= self.h as i32 || lx < 0 || lz < 0 || lx >= self.w as i32 || lz >= self.w as i32 {
            return 15;
        }
        if y < 0 {
            return 0;
        }
        self.data[(y as usize * self.w + lz as usize) * self.w + lx as usize]
    }
}

impl Padded {
    fn build(n: &Neighborhood) -> Self {
        let pos = n.center;
        let mut top = 0;
        for dz in -1..=1 {
            for dx in -1..=1 {
                if let Some(c) = n.get(dx, dz) {
                    top = top.max(c.top());
                }
            }
        }
        let height = (top + 2).min(CHUNK_HEIGHT + 2);
        let mut blocks = vec![BlockId::AIR; P * P * height];
        let (ox, oz) = pos.origin();

        for dz in -1..=1i32 {
            for dx in -1..=1i32 {
                let Some(c) = n.get(dx, dz) else {
                    continue;
                };
                for pz in 0..P {
                    let wz = oz + pz as i32 - 1;
                    if ChunkPos::containing(ox, wz).z != pos.z + dz {
                        continue;
                    }
                    let lz = wz.rem_euclid(CHUNK_SIZE as i32) as usize;
                    for px in 0..P {
                        let wx = ox + px as i32 - 1;
                        if ChunkPos::containing(wx, oz).x != pos.x + dx {
                            continue;
                        }
                        let lx = wx.rem_euclid(CHUNK_SIZE as i32) as usize;
                        for py in 1..height.min(c.top() + 1) {
                            blocks[(py * P + pz) * P + px] = c.get(lx, py - 1, lz);
                        }
                    }
                }
            }
        }
        // Couche py = 0 (sous le monde) : opaque pour ne pas générer la face du dessous.
        blocks[..P * P].fill(BlockId::BEDROCK);
        Self { blocks, height }
    }

    /// Coordonnées locales au chunk (x, z dans -1..=16, y dans -1..).
    #[inline]
    fn get(&self, x: i32, y: i32, z: i32) -> BlockId {
        let py = (y + 1) as usize;
        if py >= self.height {
            return BlockId::AIR;
        }
        self.blocks[(py * P + (z + 1) as usize) * P + (x + 1) as usize]
    }
}

#[inline]
fn add(a: [i32; 3], b: [i32; 3]) -> [i32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
#[inline]
fn neg(a: [i32; 3]) -> [i32; 3] {
    [-a[0], -a[1], -a[2]]
}

/// Maille le chunk `pos` à partir du monde (thread courant).
/// Lumière colorée des torches en `p` (diagnostic).
#[doc(hidden)]
pub fn light_probe(world: &World, p: [i32; 3]) -> [u8; 3] {
    let c = ChunkPos::containing(p[0], p[2]);
    Neighborhood::from_world(world, c)
        .and_then(|n| LightGrid::build(&n))
        .map_or([0; 3], |g| g.get(p[0], p[1], p[2]))
}

pub fn mesh_chunk(world: &World, pos: ChunkPos) -> MeshData {
    match Neighborhood::from_world(world, pos) {
        Some(n) => mesh_neighborhood(&n),
        None => MeshData::default(),
    }
}

/// Maille le chunk central d'un voisinage (utilisable depuis un thread de travail).
pub fn mesh_neighborhood(n: &Neighborhood) -> MeshData {
    mesh_neighborhood_with(n, MERGE_FACES.load(std::sync::atomic::Ordering::Relaxed))
}

/// Le même ; `merge` : fusionner les faces voisines que rien ne distingue (voir
/// `merge_flat_faces`).
pub fn mesh_neighborhood_with(n: &Neighborhood, merge: bool) -> MeshData {
    let mut out = MeshData::default();
    let pos = n.center;
    let Some(chunk) = n.get(0, 0) else {
        return out;
    };
    let pad = Padded::build(n);
    let light = LightGrid::build(n);
    let sky = SkyGrid::build(n);
    let (ox, oz) = pos.origin();
    let light_at = |p: [i32; 3]| {
        let [r, g, b] = light
            .as_ref()
            .map_or([0; 3], |l| l.get(ox + p[0], p[1], oz + p[2]));
        [r, g, b, sky.get(ox + p[0], p[1], oz + p[2])]
    };

    // Couches vides sous le plus bas bloc sautées (tranches 16 × 16 × 16 sans aucun bloc).
    for y in chunk.bottom() as i32..chunk.top() as i32 {
        for z in 0..CHUNK_SIZE as i32 {
            for x in 0..CHUNK_SIZE as i32 {
                let id = chunk.get(x as usize, y as usize, z as usize);
                if id == BlockId::AIR {
                    continue;
                }
                let def = id.def();
                // Les triangles d'un bloc translucide passent dans la liste à part, en fin de bloc.
                if def.translucent {
                    let start = out.indices.len();
                    mesh_block(&mut out, n, &pad, &light_at, ox, oz, [x, y, z], id);
                    let moved = out.indices.split_off(start);
                    out.translucent.extend(moved);
                    continue;
                }
                if def.reflect > 0 {
                    let start = out.indices.len();
                    mesh_block(&mut out, n, &pad, &light_at, ox, oz, [x, y, z], id);
                    let moved = out.indices.split_off(start);
                    out.reflective.extend(moved);
                    continue;
                }
                mesh_block(&mut out, n, &pad, &light_at, ox, oz, [x, y, z], id);
            }
        }
    }
    if let Some(points) = &n.probes {
        out.probes = points
            .iter()
            .map(|p| {
                let l = [p[0] - ox, p[1], p[2] - oz];
                if !pad.get(l[0], l[1], l[2]).is_opaque() {
                    return light_at(l);
                }
                // Dans un bloc (tête à moitié dans un mur) : la case voisine la plus éclairée.
                [
                    [1, 0, 0],
                    [-1, 0, 0],
                    [0, 1, 0],
                    [0, -1, 0],
                    [0, 0, 1],
                    [0, 0, -1],
                ]
                .iter()
                .map(|d| light_at(add(l, *d)))
                .fold([0u8; 4], |a, b| std::array::from_fn(|i| a[i].max(b[i])))
            })
            .collect();
    }
    out.connectivity = Some(section_connectivity(chunk));
    if merge {
        merge_flat_faces(&mut out);
    }
    out.sort_by_face();
    out
}

/// (v230) Fusion des faces (voir `merge_flat_faces`) : coupée pour les essais
/// (`MINELIB_FUSION=0`, comparaison d'images et de nombres de triangles).
pub static MERGE_FACES: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// (v230) Fusionne les faces de blocs pleins qui se touchent dans un même plan et que rien
/// ne distingue : même direction, même texture, même lumière et même ombrage aux quatre
/// coins de chacune (`data` et `tex` identiques pour tous leurs sommets). Un sol plat, un
/// mur uni, le dessus d'une marche deviennent un seul rectangle (deux triangles) au lieu de
/// deux triangles par bloc : le rendu de la scène coûte surtout par triangle.
///
/// L'image ne change pas : la texture se tire de la position dans le monde (elle se répète
/// d'elle-même sur un grand rectangle), la lumière est la même partout sur ces faces, et la
/// normale vient de la direction de la face. Ne sont jamais fusionnées : les faces dont un
/// coin diffère (lumière qui varie, ombrage d'un bloc voisin), celles à texture propre au
/// sommet ou vues des deux côtés, les modèles (dalles, torches, portes…), les blocs qui
/// reflètent et les translucides (listes à part). Un rectangle ne traverse jamais une limite
/// de tranche de 16 blocs de haut : le rendu choisit les tranches à dessiner une à une.
pub fn merge_flat_faces(out: &mut MeshData) {
    use std::collections::{HashMap, HashSet};
    /// Rectangles fusionnables d'un même plan : direction, coordonnée du plan, données et
    /// texture des sommets, et place de chaque sommet dans le carré (coin bas ou haut sur
    /// chacun des deux axes du plan, dans l'ordre des quatre sommets).
    #[derive(PartialEq, Eq, Hash, Clone, Copy)]
    struct Key {
        face: u8,
        plane: i32,
        data: u32,
        tex: u32,
        corners: [(bool, bool); 4],
    }
    let whole = |v: f32| v.fract() == 0.0 && v.abs() < 1.0e7;
    let mut groups: HashMap<Key, HashSet<(i32, i32)>> = HashMap::new();
    let mut order: Vec<Key> = Vec::new();
    let mut kept: Vec<u32> = Vec::with_capacity(out.indices.len());
    let mut i = 0;
    while i + 3 <= out.indices.len() {
        let quad = (|| {
            let t = out.indices.get(i..i + 6)?;
            let s = t[0];
            if t != [s, s + 1, s + 2, s + 2, s + 3, s] {
                return None;
            }
            let v: [Vertex; 4] = std::array::from_fn(|k| out.vertices[(s + k as u32) as usize]);
            let (data, tex) = (v[0].data, v[0].tex);
            let face = v[0].face() as usize;
            if face >= 6
                || tex & (TEX_LOCAL_UV | TEX_TWO_SIDED) != 0
                || v.iter().any(|w| w.data != data || w.tex != tex)
                || v.iter().any(|w| !w.pos.iter().all(|&c| whole(c)))
            {
                return None;
            }
            let (axis, a, b) = (face / 2, (face / 2 + 1) % 3, (face / 2 + 2) % 3);
            let plane = v[0].pos[axis] as i32;
            let lo = (
                v.iter().map(|w| w.pos[a] as i32).min()?,
                v.iter().map(|w| w.pos[b] as i32).min()?,
            );
            let mut corners = [(false, false); 4];
            for (k, w) in v.iter().enumerate() {
                let (da, db) = (w.pos[a] as i32 - lo.0, w.pos[b] as i32 - lo.1);
                if w.pos[axis] as i32 != plane || !(0..=1).contains(&da) || !(0..=1).contains(&db)
                {
                    return None;
                }
                corners[k] = (da == 1, db == 1);
            }
            // (Un vrai carré : ses quatre coins, chacun une fois.)
            let mut seen = [false; 4];
            for c in corners {
                seen[c.0 as usize * 2 + c.1 as usize] = true;
            }
            if seen != [true; 4] {
                return None;
            }
            Some((
                Key {
                    face: face as u8,
                    plane,
                    data,
                    tex,
                    corners,
                },
                lo,
            ))
        })();
        match quad {
            Some((key, cell)) => {
                let g = groups.entry(key).or_insert_with(|| {
                    order.push(key);
                    HashSet::new()
                });
                // (Deux faces au même endroit : la seconde reste telle quelle.)
                if g.insert(cell) {
                    i += 6;
                    continue;
                }
                kept.extend_from_slice(&out.indices[i..i + 3]);
                i += 3;
            }
            None => {
                kept.extend_from_slice(&out.indices[i..i + 3]);
                i += 3;
            }
        }
    }
    if groups.is_empty() {
        return;
    }
    // Les sommets encore utilisés (triangles gardés, reflets, translucides) gardent leur
    // place relative ; ceux des faces fusionnées disparaissent.
    let mut remap: Vec<u32> = vec![u32::MAX; out.vertices.len()];
    let mut vertices: Vec<Vertex> = Vec::with_capacity(out.vertices.len());
    let mut renumber = |list: &mut Vec<u32>, vertices: &mut Vec<Vertex>| {
        for ix in list.iter_mut() {
            let old = *ix as usize;
            if remap[old] == u32::MAX {
                remap[old] = vertices.len() as u32;
                vertices.push(out.vertices[old]);
            }
            *ix = remap[old];
        }
    };
    renumber(&mut kept, &mut vertices);
    let mut reflective = std::mem::take(&mut out.reflective);
    let mut translucent = std::mem::take(&mut out.translucent);
    renumber(&mut reflective, &mut vertices);
    renumber(&mut translucent, &mut vertices);
    for key in order {
        let cells = &groups[&key];
        let (axis, a, b) = (
            key.face as usize / 2,
            (key.face as usize / 2 + 1) % 3,
            (key.face as usize / 2 + 2) % 3,
        );
        let mut todo: Vec<(i32, i32)> = cells.iter().copied().collect();
        todo.sort_unstable();
        let mut done: HashSet<(i32, i32)> = HashSet::with_capacity(todo.len());
        // Sur une face verticale, l'un des deux axes du plan est la hauteur : un rectangle
        // reste dans sa tranche de 16 blocs.
        let same_slab = |p: (i32, i32), q: (i32, i32)| {
            let y = |c: (i32, i32)| if a == 1 { Some(c.0) } else if b == 1 { Some(c.1) } else { None };
            match (y(p), y(q)) {
                (Some(u), Some(w)) => u.div_euclid(16) == w.div_euclid(16),
                _ => true,
            }
        };
        for &start in &todo {
            if done.contains(&start) {
                continue;
            }
            let free = |c: (i32, i32), done: &HashSet<(i32, i32)>| {
                cells.contains(&c) && !done.contains(&c) && same_slab(start, c)
            };
            // D'abord le long du second axe, puis en élargissant sur le premier tant que
            // toute la rangée est libre.
            let mut nb = 1;
            while free((start.0, start.1 + nb), &done) {
                nb += 1;
            }
            let mut na = 1;
            while (0..nb).all(|k| free((start.0 + na, start.1 + k), &done)) {
                na += 1;
            }
            for da in 0..na {
                for db in 0..nb {
                    done.insert((start.0 + da, start.1 + db));
                }
            }
            let first = vertices.len() as u32;
            for (hi_a, hi_b) in key.corners {
                let mut pos = [0.0f32; 3];
                pos[axis] = key.plane as f32;
                pos[a] = (start.0 + if hi_a { na } else { 0 }) as f32;
                pos[b] = (start.1 + if hi_b { nb } else { 0 }) as f32;
                vertices.push(Vertex {
                    pos,
                    data: key.data,
                    tex: key.tex,
                });
            }
            kept.extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|k| first + k));
        }
    }
    out.vertices = vertices;
    out.indices = kept;
    out.reflective = reflective;
    out.translucent = translucent;
}

/// Lumière reçue en ces points (monde), comme celle des faces du maillage (voir
/// `MeshData::probes`) : pour les essais et ce qui est dessiné à part.
pub fn light_samples(n: &Neighborhood, points: &[[i32; 3]]) -> Vec<[u8; 4]> {
    let light = LightGrid::build(n);
    let sky = SkyGrid::build(n);
    points
        .iter()
        .map(|&[x, y, z]| {
            let [r, g, b] = light.as_ref().map_or([0; 3], |l| l.get(x, y, z));
            [r, g, b, sky.get(x, y, z)]
        })
        .collect()
}

/// Faces d'un bloc (coordonnées locales au chunk `b`).
#[allow(clippy::too_many_arguments)]
fn mesh_block(
    out: &mut MeshData,
    n: &Neighborhood,
    pad: &Padded,
    light_at: &dyn Fn([i32; 3]) -> [u8; 4],
    ox: i32,
    oz: i32,
    b: [i32; 3],
    id: BlockId,
) {
    let opaque = |p: [i32; 3]| pad.get(p[0], p[1], p[2]).is_opaque();
    // La lumière passe-t-elle de la case `p` à sa voisine `p + d` (dalles, escaliers) ?
    let passage = |p: [i32; 3], d: [i32; 3]| {
        let face = match d {
            [1, 0, 0] => 0,
            [-1, 0, 0] => 1,
            [0, 1, 0] => 2,
            [0, -1, 0] => 3,
            [0, 0, 1] => 4,
            _ => 5,
        };
        let q = add(p, d);
        let a = light_cover(pad.get(p[0], p[1], p[2]))[face];
        let b = light_cover(pad.get(q[0], q[1], q[2]))[face ^ 1];
        a | b != u16::MAX
    };
    let [x, y, z] = b;
    {
        {
            {
                let def = id.def();
                if def.hidden {
                    out.heads.push(([ox + x, y, oz + z], id, light_at(b)));
                    return;
                }
                let (wx, wy, wz) = ((ox + x) as f32, y as f32, (oz + z) as f32);
                match def.shape {
                    Shape::Air | Shape::Invisible => return,
                    Shape::Cube | Shape::Fluid(_) => {}
                    Shape::Torch | Shape::WallTorch(_) => {
                        let lit = light_at(b);
                        // Torche murale : même modèle, penché contre le mur.
                        let wall = if let Shape::WallTorch(d) = def.shape {
                            Some(d)
                        } else {
                            None
                        };
                        let xf = move |p: [f32; 3]| match wall {
                            Some(d) => {
                                let l = wall_torch_xf(d, [p[0] - wx, p[1] - wy, p[2] - wz]);
                                [l[0] + wx, l[1] + wy, l[2] + wz]
                            }
                            None => p,
                        };
                        // Bâton de 8 px, flamme de 5 px posée dessus (13 px en tout).
                        emit_box_xf(
                            out,
                            [wx + 0.4375, wy, wz + 0.4375],
                            [wx + 0.5625, wy + 0.5, wz + 0.5625],
                            id,
                            [lit; 6],
                            TEX_SHARP,
                            |_| false,
                            &xf,
                            wall.is_some(),
                        );
                        let flame = n
                            .lights
                            .iter()
                            .find(|l| l.pos == [ox + x, y, oz + z])
                            .map_or([255, 150, 55, 15], |l| [l.rgb[0], l.rgb[1], l.rgb[2], 15]);
                        emit_box_xf(
                            out,
                            [wx + 0.40625, wy + 0.5, wz + 0.40625],
                            [wx + 0.59375, wy + 0.8125, wz + 0.59375],
                            BlockId::TORCH,
                            [flame; 6],
                            TEX_EMISSIVE | TEX_SHARP,
                            |_| false,
                            &xf,
                            wall.is_some(),
                        );
                        return;
                    }
                    Shape::Cross => {
                        emit_cross(out, [wx, wy, wz], id, light_at(b));
                        return;
                    }
                    _ => {
                        // Escalier : relié à ses voisins (coins) ; poteau (vitre, clôture,
                        // muret) : ses bras vers ses voisins, une vitre isolée en croix.
                        // (v251) La même forme que celle qu'on vise et qui arrête le joueur
                        // (`shape_boxes`).
                        let mut boxes = crate::registry::shape_boxes(id, |dx, dy, dz| {
                            pad.get(x + dx, y + dy, z + dz)
                        });
                        if let Shape::Post(kind) = def.shape {
                            // Vitre : une seule pièce par direction (pas de faces internes
                            // visibles à travers le verre entre le centre et les bras).
                            if kind == PostKind::Pane {
                                let has = |side: u8| {
                                    let arm = post_arms(kind, side);
                                    arm.iter().all(|a| boxes.contains(a))
                                };
                                let (e, w, s, n) = (has(0), has(1), has(4), has(5));
                                let mut merged = Vec::new();
                                if e || w {
                                    merged.push((
                                        [if w { 0 } else { 7 }, 0, 7],
                                        [if e { 16 } else { 9 }, 16, 9],
                                    ));
                                    if s {
                                        merged.push(([7, 0, 9], [9, 16, 16]));
                                    }
                                    if n {
                                        merged.push(([7, 0, 0], [9, 16, 7]));
                                    }
                                } else {
                                    merged.push((
                                        [7, 0, if n { 0 } else { 7 }],
                                        [9, 16, if s { 16 } else { 9 }],
                                    ));
                                }
                                boxes = merged;
                            }
                        }
                        let pane = matches!(def.shape, Shape::Post(PostKind::Pane));
                        // Lanternes : modèle 3D taillé dans leur texture.
                        if def.key.starts_with("lantern") || def.key.starts_with("soul_lantern") {
                            emit_lantern(
                                out,
                                [wx, wy, wz],
                                id,
                                light_at(b),
                                def.key.ends_with(":hanging"),
                                // Chaîne seulement si quelque chose de visible la retient
                                // au-dessus (bloc, clôture, chaîne… ; pas un bloc
                                // invisible comme la barrière des cartes).
                                {
                                    let up = pad.get(x, y + 1, z).def();
                                    up.target
                                        && !matches!(up.shape, Shape::Cross | Shape::Invisible)
                                },
                            );
                            return;
                        }
                        // Chaîne : quatre maillons droits sur toute la hauteur.
                        if def.key == "chain" {
                            let layer = face_tex(id, 0);
                            for k in 0..4 {
                                let y0 = wy + k as f32 * 0.25;
                                emit_cross_uv(
                                    out,
                                    [wx + 6.5 / 16.0, y0, wz + 0.5],
                                    [wx + 9.5 / 16.0, y0 + 0.25, wz + 0.5],
                                    layer,
                                    [11.0, 1.0, 14.0, 5.0],
                                    light_at(b),
                                );
                            }
                            return;
                        }
                        // Bannière : deux blocs de haut, elle pend dans la case du dessous
                        // (seul le bloc du haut a une hitbox, comme dans Minecraft).
                        let banner = def.key.starts_with("banner_");
                        // Porte : où sont ses gonds (la poignée est à l'autre bout).
                        let hinge = door_hinge(&def.key, |d, family| {
                            pad.get(x + d[0], y, z + d[2]).def().key.starts_with(family)
                        });
                        // Moitié du bas toujours, sauf dans un bloc plein (on n'y verrait
                        // que le bloc, en scintillant).
                        let below = pad.get(x, y - 1, z);
                        let banner_low = banner && !below.is_opaque();
                        // (v283) Pile de tapis de plusieurs couleurs : une boîte par suite de
                        // couches de la même sorte, de sa texture, sans faces entre elles.
                        let runs = carpet_runs(n, b, id);
                        type Part = (([u8; 3], [u8; 3]), i32);
                        let parts: Vec<Part> = match &runs {
                            Some(r) => r.iter().map(|&(y0, y1, _)| (([0, y0, 0], [16, y1, 16]), 0)).collect(),
                            None => boxes
                                .iter()
                                .map(|&bx| (bx, 0))
                                .chain(boxes.iter().filter(|_| banner_low).map(|&bx| (bx, -1)))
                                .collect(),
                        };
                        let layered = layer_height(id) > 0;
                        for (part, ((mn, mx), dy)) in parts.into_iter().enumerate() {
                            // (v283) La sorte de tapis de cette suite, et ses faces du dessous
                            // et du dessus cachées par les suites voisines.
                            let run = runs.as_ref().map(|r| {
                                let last = r.len() - 1;
                                (r[part].2, part > 0, part < last)
                            });
                            let b = add(b, [0, dy, 0]);
                            let lit = light_at(b);
                            let wy = wy + dy as f32;
                            let lo = mn.map(|v| v as f32 / 16.0);
                            let hi = mx.map(|v| v as f32 / 16.0);
                            // Face au bord du bloc : éclairée par la case voisine qu'elle
                            // regarde ; face intérieure (dessus d'une dalle du bas) : par
                            // la case du bloc.
                            let face_light: [[u8; 4]; 6] = std::array::from_fn(|face| {
                                let (nrm, _, _) = FACES[face];
                                let k = nrm.iter().position(|&c| c != 0).unwrap();
                                let on_edge = if nrm[k] > 0 { mx[k] == 16 } else { mn[k] == 0 };
                                let nb = add(b, nrm);
                                if on_edge && !opaque(nb) {
                                    // Contre du verre (sa case peut être sombre) : jamais
                                    // plus sombre que la case du bloc.
                                    let n = light_at(nb);
                                    let glass = matches!(
                                        pad.get(nb[0], nb[1], nb[2]).def().shape,
                                        Shape::Cube
                                    );
                                    if glass {
                                        std::array::from_fn(|k| n[k].max(lit[k]))
                                    } else {
                                        n
                                    }
                                } else {
                                    lit
                                }
                            });
                            // Face sur le bord du bloc et voisin plein : cachée.
                            let skip = |face: usize| {
                                let (nrm, _, _) = FACES[face];
                                // (v283) Entre deux suites de couches d'une pile de tapis.
                                if let Some((_, under, over)) = run {
                                    if (nrm[1] == -1 && under) || (nrm[1] == 1 && over) {
                                        return true;
                                    }
                                }
                                // Vitre : bout d'un bras collé à la pièce du milieu.
                                if pane && (face == 5 && mn[2] == 9 || face == 4 && mx[2] == 7) {
                                    return true;
                                }
                                // Jointure entre les deux moitiés d'une bannière : rien.
                                if banner_low
                                    && (nrm[1] == -1 && dy == 0 || nrm[1] == 1 && dy == -1)
                                {
                                    return true;
                                }
                                let k = nrm.iter().position(|&c| c != 0).unwrap();
                                let on_edge = if nrm[k] > 0 { mx[k] == 16 } else { mn[k] == 0 };
                                // (v283) Un dessus contre le dessous plein de la neige fine ou
                                // d'un tapis posés dessus : caché.
                                if on_edge
                                    && nrm[1] == 1
                                    && !def.translucent
                                    && layer_height(pad.get(b[0], b[1] + 1, b[2])) > 0
                                {
                                    return true;
                                }
                                // (v283) Neige fine, tapis : un côté caché par les couches du
                                // voisin, au moins aussi hautes (un champ de piles ne dessine que
                                // ses dessus et son pourtour).
                                if layered
                                    && on_edge
                                    && nrm[1] == 0
                                    && layer_height(pad.get(b[0] + nrm[0], b[1], b[2] + nrm[2]))
                                        >= mx[1]
                                {
                                    return true;
                                }
                                on_edge && opaque(add(b, nrm))
                            };
                            // Bannière : moitié du haut (texture des côtés) ou du bas
                            // (texture du dessous) sur toutes ses faces.
                            let t = id.def().tex;
                            let half = if dy == 0 { t[1] } else { t[2] } as u32;
                            let tex_of = |f: u32| match run {
                                // (v283) Couche de tapis : la texture de sa sorte.
                                Some((kind, _, _)) => face_tex(
                                    crate::registry::Layers::Carpet { n: 1, kind }
                                        .block()
                                        .unwrap_or(id),
                                    f,
                                ),
                                None if banner => half,
                                None => face_tex(id, f),
                            };
                            if let Some((width, high)) = hinge {
                                emit_door(
                                    out,
                                    [wx + lo[0], wy + lo[1], wz + lo[2]],
                                    [wx + hi[0], wy + hi[1], wz + hi[2]],
                                    id,
                                    face_light,
                                    skip,
                                    width,
                                    high,
                                );
                                // (v165) Ses trous (fenêtres) bordés comme ceux des trappes.
                                emit_door_hole_walls(
                                    out,
                                    [wx + lo[0], wy + lo[1], wz + lo[2]],
                                    [wx + hi[0], wy + hi[1], wz + hi[2]],
                                    id,
                                    lit,
                                    width,
                                    high,
                                );
                                continue;
                            }
                            // (v381) Trappe fermée : sa texture tournée selon sa charnière.
                            let panel = trapdoor_uv(id);
                            // (v376) Poutre de scène : son treillis est troué de part en
                            // part ; par les trous d'une face, on voit le dedans de celle du
                            // fond.
                            if crate::registry::is_truss(id) {
                                emit_box_inside(
                                    out,
                                    [wx + lo[0], wy + lo[1], wz + lo[2]],
                                    [wx + hi[0], wy + hi[1], wz + hi[2]],
                                    id,
                                    &tex_of,
                                    face_light,
                                    skip,
                                );
                            }
                            emit_box_t(
                                out,
                                [wx + lo[0], wy + lo[1], wz + lo[2]],
                                [wx + hi[0], wy + hi[1], wz + hi[2]],
                                id,
                                &tex_of,
                                face_light,
                                0,
                                skip,
                                &|p| p,
                                if let Some(p) = panel {
                                    p.mode()
                                } else if pane && mx[0] - mn[0] > mx[2] - mn[2] {
                                    // Vitre le long de X : la tranche (dessus, dessous)
                                    // est tournée dans son sens.
                                    UV_TOPSWAP
                                } else {
                                    UV_WORLD
                                },
                            );
                            if !banner && matches!(def.shape, Shape::Panel { .. }) {
                                emit_hole_walls(
                                    out,
                                    [wx + lo[0], wy + lo[1], wz + lo[2]],
                                    [wx + hi[0], wy + hi[1], wz + hi[2]],
                                    mn,
                                    mx,
                                    id,
                                    lit,
                                    panel,
                                );
                            }
                        }
                        // Pot de fleurs : la terre dedans (4/16, sous le bord) et les parois
                        // intérieures, plus foncées.
                        // Bouton devant une vitre ou une grille : elle se prolonge jusqu'à lui
                        // (elle s'arrête sinon au bord de sa case, à un bloc du mur).
                        if def.key.starts_with("button_") {
                            if let Some(&(bmn, bmx)) = def.boxes().first() {
                                for (dx, dz) in [(1i32, 0i32), (-1, 0), (0, 1), (0, -1)] {
                                    let nb = pad.get(x + dx, y, z + dz);
                                    if !matches!(nb.def().shape, Shape::Post(PostKind::Pane)) {
                                        continue;
                                    }
                                    let f = |v: u8| v as f32 / 16.0;
                                    let (mn, mx) = match (dx, dz) {
                                        (1, _) => ([f(bmx[0]), 0.0, f(7)], [1.0, 1.0, f(9)]),
                                        (-1, _) => ([0.0, 0.0, f(7)], [f(bmn[0]), 1.0, f(9)]),
                                        (_, 1) => ([f(7), 0.0, f(bmx[2])], [f(9), 1.0, 1.0]),
                                        _ => ([f(7), 0.0, 0.0], [f(9), 1.0, f(bmn[2])]),
                                    };
                                    if mx[0] - mn[0] < 0.01 || mx[2] - mn[2] < 0.01 {
                                        continue;
                                    }
                                    emit_box_t(
                                        out,
                                        [wx + mn[0], wy + mn[1], wz + mn[2]],
                                        [wx + mx[0], wy + mx[1], wz + mx[2]],
                                        nb,
                                        &|face| face_tex(nb, face),
                                        [light_at(b); 6],
                                        0,
                                        |_| false,
                                        &|p| p,
                                        if dx != 0 { UV_TOPSWAP } else { UV_WORLD },
                                    );
                                }
                            }
                        }
                        // Plante d'un pot garni : en croix, plantée dans la terre.
                        if let Some(plant) = crate::registry::potted_plant(id) {
                            emit_cross_at(out, [wx, wy + 0.25, wz], plant, light_at(b), 0.75);
                        }
                        if def.key.starts_with("flower_pot") {
                            let lit = [light_at(b); 6];
                            let e = 0.001;
                            let s16 = |v: f32| v / 16.0;
                            let (a, z0, z1, top) = (s16(6.0), s16(10.0), s16(4.0), s16(6.0));
                            let inner = def.tex[2] as u32;
                            let dirt = BlockId::DIRT.def().tex[0] as u32;
                            // (min, max, seule face gardée, texture)
                            let parts: [([f32; 3], [f32; 3], usize, u32); 5] = [
                                ([a - e, z1, a], [a, top, z0], 0, inner),
                                ([z0, z1, a], [z0 + e, top, z0], 1, inner),
                                ([a, z1, a - e], [z0, top, a], 4, inner),
                                ([a, z1, z0], [z0, top, z0 + e], 5, inner),
                                ([a, z1 - e, a], [z0, z1, z0], 2, dirt),
                            ];
                            for (mn, mx, keep, t) in parts {
                                emit_box_t(
                                    out,
                                    [wx + mn[0], wy + mn[1], wz + mn[2]],
                                    [wx + mx[0], wy + mx[1], wz + mx[2]],
                                    id,
                                    &|_| t,
                                    lit,
                                    0,
                                    |f| f != keep,
                                    &|p| p,
                                    UV_LOCAL,
                                );
                            }
                        }
                        return;
                    }
                }
                // Eau, lave : (v185) surface comme dans Minecraft. Chaque case du fluide a
                // sa hauteur (pleine sous le même fluide, sinon son niveau sur 9 : source
                // 8/9) ; chaque coin du dessus prend la moyenne des cases qui l'entourent
                // (celles d'au moins 0,8 comptent dix fois, une case libre compte pour 0,
                // un bloc solide pas du tout) : la surface descend en pente douce le long
                // du courant et vers les bords. Deux cases voisines ont les mêmes coins :
                // pas de face entre elles. (Lave source : pleine, c'est un bloc plein qui
                // cache les faces de ses voisins.)
                let fluid_here = crate::registry::fluid(id).map(|(f, _)| f);
                let same = |p: [i32; 3], f: crate::registry::Fluid| {
                    crate::registry::fluid(pad.get(p[0], p[1], p[2])).map(|(g, _)| g) == Some(f)
                };
                let cell_h = |p: [i32; 3], f: crate::registry::Fluid| -> Option<f32> {
                    let here = pad.get(p[0], p[1], p[2]);
                    let above = pad.get(p[0], p[1] + 1, p[2]);
                    match crate::registry::fluid_height(here, above) {
                        Some((g, _)) if g == f && here.is_opaque() => Some(1.0),
                        Some((g, h)) if g == f => Some(h),
                        _ if here.def().solid => None,
                        _ => Some(0.0),
                    }
                };
                // Hauteur des quatre coins du dessus, `[x][z]` (0 : côté −, 1 : côté +).
                let tops: Option<[[f32; 2]; 2]> = fluid_here.map(|f| {
                    let own = cell_h(b, f).unwrap_or(1.0);
                    let corner = |sx: i32, sz: i32| -> f32 {
                        if own >= 1.0 {
                            return 1.0;
                        }
                        let h1 = cell_h(add(b, [sx, 0, 0]), f);
                        let h2 = cell_h(add(b, [0, 0, sz]), f);
                        if h1.is_some_and(|h| h >= 1.0) || h2.is_some_and(|h| h >= 1.0) {
                            return 1.0;
                        }
                        let (mut sum, mut weight) = (0.0, 0.0);
                        let mut add_h = |h: Option<f32>| match h {
                            Some(h) if h >= 0.8 => {
                                sum += h * 10.0;
                                weight += 10.0;
                            }
                            Some(h) => {
                                sum += h;
                                weight += 1.0;
                            }
                            None => {}
                        };
                        if h1.is_some_and(|h| h > 0.0) || h2.is_some_and(|h| h > 0.0) {
                            let d = cell_h(add(b, [sx, 0, sz]), f);
                            if d.is_some_and(|h| h >= 1.0) {
                                return 1.0;
                            }
                            add_h(d);
                        }
                        add_h(Some(own));
                        add_h(h2);
                        add_h(h1);
                        sum / weight
                    };
                    [
                        [corner(-1, -1), corner(-1, 1)],
                        [corner(1, -1), corner(1, 1)],
                    ]
                });
                let lowest = tops.map_or(1.0, |t| t[0][0].min(t[0][1]).min(t[1][0]).min(t[1][1]));
                for (face, &(n, u, v)) in FACES.iter().enumerate() {
                    let front = add(b, n);
                    let facing = pad.get(front[0], front[1], front[2]);
                    // Dessus d'un fluide sous un bloc plein (ou une dalle) : gardé tant que
                    // la surface est plus basse que lui (on la voit par le côté), éclairé
                    // par sa case.
                    let mut roofed = false;
                    if let Some(f) = fluid_here {
                        if same(front, f) {
                            continue;
                        }
                        let lid =
                            opaque(front) || crate::registry::light_faces(facing) & (1 << 3) != 0;
                        if face == 2 && lid {
                            if lowest >= 1.0 {
                                continue;
                            }
                            roofed = true;
                        }
                    }
                    // Cachée par un bloc plein, par le même bloc (verre, eau), ou par la
                    // face pleine d'une dalle ou d'un escalier collée contre elle (sinon
                    // les deux surfaces au même endroit scintillent sous du verre).
                    // Sauf si cette face a des trous (rail, nénuphar) : on verrait le vide
                    // au travers.
                    let covered = crate::registry::light_faces(facing) & (1 << (face ^ 1)) != 0
                        && !has_holes(face_tex(facing, (face ^ 1) as u32));
                    // Deux verres différents collés (teintes, vitrail) : pas de face entre
                    // eux non plus (elle apparaissait noire).
                    let glass = |d: &crate::registry::BlockDef| {
                        d.key.starts_with("glass") && matches!(d.shape, Shape::Cube)
                    };
                    // (v283) Sous de la neige fine ou un tapis : leur dessous, plein et opaque,
                    // cache le dessus du bloc (le sol d'un champ de tapis n'est pas dessiné).
                    let under_layers = face == 2 && layer_height(facing) > 0 && !def.translucent;
                    if (opaque(front) && !roofed)
                        || (glass(def) && glass(facing.def()))
                        || (def.cull_same && facing == id)
                        || (covered && !def.translucent && !roofed)
                        || (under_layers && fluid_here.is_none())
                    {
                        continue;
                    }
                    // Origine de la face : côté positif de la normale si elle est positive.
                    let base = [x + n[0].max(0), y + n[1].max(0), z + n[2].max(0)];
                    let mut ao = [0u32; 4];
                    let mut lights = [[0u8; 4]; 4];
                    let corners = [(0, 0), (1, 0), (1, 1), (0, 1)];
                    for (i, &(a, c)) in corners.iter().enumerate() {
                        let su = if a == 1 { u } else { neg(u) };
                        let sv = if c == 1 { v } else { neg(v) };
                        let (p1, p2) = (add(front, su), add(front, sv));
                        let p3 = add(p1, sv);
                        let s1 = opaque(p1);
                        let s2 = opaque(p2);
                        let co = opaque(p3);
                        ao[i] = if s1 && s2 {
                            0
                        } else {
                            3 - (s1 as u32 + s2 as u32 + co as u32)
                        };
                        // Lumière des torches : seulement les cases que la lumière peut
                        // relier à la case devant la face (pas le vide sous une dalle).
                        let (o1, o2) = (passage(front, su), passage(front, sv));
                        let o3 = (o1 && passage(p1, sv)) || (o2 && passage(p2, su));
                        // Lumière lissée : moyenne des cases d'air autour du coin.
                        let mut sum = [0u32; 4];
                        let mut cnt = 0;
                        let mut rgb = [0u32; 3];
                        let mut rgb_cnt = 0;
                        for (p, solid, open) in [
                            (front, false, true),
                            (p1, s1, o1),
                            (p2, s2, o2),
                            (p3, co || (s1 && s2), o3),
                        ] {
                            if !solid {
                                let l = light_at(p);
                                (0..4).for_each(|k| sum[k] += l[k] as u32);
                                cnt += 1;
                                if open {
                                    (0..3).for_each(|k| rgb[k] += l[k] as u32);
                                    rgb_cnt += 1;
                                }
                            }
                        }
                        let mut l = sum.map(|v| (v / cnt) as u8);
                        (0..3).for_each(|k| l[k] = (rgb[k] / rgb_cnt) as u8);
                        lights[i] = l;
                    }
                    // Verre contre un bloc non plein (dalle, escalier, trappe…) : la face
                    // reste (sa teinte compte) mais rentre d'un cheveu, sinon elle est au
                    // même endroit que celle du voisin et passe devant en scintillant.
                    // Contre une face pleine, elle est éclairée par la case du verre (celle
                    // de la dalle est noire).
                    let inset = if def.translucent && facing != BlockId::AIR && facing != id {
                        0.002
                    } else {
                        0.0
                    };
                    if covered || roofed {
                        ao = [3; 4];
                        lights = [light_at(b); 4];
                    }
                    // Verre : bords cachés du côté des voisins du même verre.
                    let tex = if def.connect != 0 {
                        let k = n.iter().position(|&c| c != 0).unwrap();
                        let same = |d: [i32; 3]| pad.get(x + d[0], y + d[1], z + d[2]) == id;
                        // Voisins (haut, droite, bas, gauche) dans le repère de la texture
                        // (u, v) que le shader tire de la position monde.
                        let dirs: [[i32; 3]; 4] = match k {
                            0 => [[0, 1, 0], [0, 0, 1], [0, -1, 0], [0, 0, -1]],
                            1 => [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0]],
                            _ => [[0, 1, 0], [1, 0, 0], [0, -1, 0], [-1, 0, 0]],
                        };
                        let mask = dirs
                            .iter()
                            .enumerate()
                            .filter(|(_, &d)| same(d))
                            .fold(0u32, |m, (i, _)| m | 1 << i);
                        if mask == 0 {
                            face_tex(id, face as u32)
                        } else {
                            def.connect as u32 + mask - 1
                        }
                    } else {
                        face_tex(id, face as u32)
                    };
                    // Échafaudage : on voit aussi l'intérieur de ses côtés. Fluides : (v218)
                    // seulement le dessus, la surface qu'on voit d'en dessous. Leurs côtés vus de
                    // dos s'ajoutaient à ceux de devant : dans une chute d'eau, on voyait au
                    // travers les faces du fond de chaque étage, une « surface » par bloc.
                    let tex = if (fluid_here.is_some() && face == 2) || def.key == "scaffolding" {
                        tex | TEX_TWO_SIDED
                    } else {
                        tex
                    };
                    let start = out.vertices.len() as u32;
                    for (i, &(a, c)) in corners.iter().enumerate() {
                        let p = [
                            base[0] + a * u[0] + c * v[0],
                            base[1] + a * u[1] + c * v[1],
                            base[2] + a * u[2] + c * v[2],
                        ];
                        // Fluide : coins du haut à la hauteur de la surface.
                        let py = match &tops {
                            Some(t) if p[1] > y => {
                                y as f32 + t[(p[0] - x) as usize][(p[2] - z) as usize]
                            }
                            _ => p[1] as f32,
                        };
                        out.vertices.push(Vertex {
                            pos: [
                                (ox + p[0]) as f32 - n[0] as f32 * inset,
                                py - n[1] as f32 * inset,
                                (oz + p[2]) as f32 - n[2] as f32 * inset,
                            ],
                            data: Vertex::block_data(face as u32, ao[i], lights[i])
                                | reflect_bits(id),
                            tex,
                        });
                    }
                    if ao[0] + ao[2] >= ao[1] + ao[3] {
                        out.indices
                            .extend_from_slice(&[0, 1, 2, 2, 3, 0].map(|i| start + i));
                    } else {
                        out.indices
                            .extend_from_slice(&[1, 2, 3, 3, 0, 1].map(|i| start + i));
                    }
                    // (v190) Face de miroir parfait : son plan, pour le rendu en miroir.
                    if def.reflect >= 15 && !def.metal && !def.translucent {
                        MirrorRect::add(&mut out.mirrors, [ox + x, y, oz + z], n);
                    }
                    // (v223) Face de métal : un miroir aussi, vu de près.
                    if def.metal && !def.translucent {
                        MirrorRect::add(&mut out.metals, [ox + x, y, oz + z], n);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
    }

    /// (v230) Fusion des faces : ce qui est dessiné ne change pas. Sur un relief en marches
    /// avec un grand mur, deux sortes de blocs, une torche (lumière qui varie d'une face à
    /// l'autre), de l'eau et un bloc qui reflète : chaque case de chaque plan est couverte
    /// une fois, avec les mêmes données de sommet, avant et après ; les faces que quelque
    /// chose distingue restent telles quelles ; il y a bien moins de triangles ; un
    /// rectangle ne traverse pas une limite de tranche de 16 blocs de haut ; les listes à
    /// part (reflets, translucides) ne changent pas.
    #[test]
    fn merged_faces_cover_the_same_cells_with_fewer_triangles() {
        use std::collections::HashMap;
        let reg = crate::registry::registry();
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        for x in 0..16 {
            for z in 0..16 {
                let h = 20 + x / 4 + z / 8;
                for y in 10..h {
                    let id = if (x + 2 * z) % 9 == 0 {
                        BlockId::DIRT
                    } else {
                        BlockId::STONE
                    };
                    w.set(x, y, z, id);
                }
            }
        }
        // Un mur haut (il traverse y = 32), une torche, de l'eau, un bloc de fer.
        for y in 20..44 {
            for z in 2..14 {
                w.set(9, y, z, BlockId::BRICK);
            }
        }
        w.set(2, 21, 3, BlockId::TORCH);
        if let Some(water) = reg.by_key("water") {
            w.set(13, 24, 13, water);
        }
        if let Some(iron) = reg.by_key("iron_block") {
            w.set(14, 26, 1, iron);
            w.set(14, 26, 2, iron);
        }
        let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).expect("voisinage");
        let plain = mesh_neighborhood_with(&n, false);
        let merged = mesh_neighborhood_with(&n, true);
        // Ce que dessine une liste de triangles : les cases couvertes par les rectangles
        // unis (direction, plan, données, texture → case → nombre de fois), et le reste
        // tel quel (triangles triés).
        type Cells = HashMap<(u32, i32, u32, u32, i32, i32), u32>;
        let drawn = |m: &MeshData, list: &[u32]| -> (Cells, Vec<[([i32; 3], u32, u32); 3]>, i32) {
            let mut cells = Cells::new();
            let mut rest = Vec::new();
            let mut tallest = 0;
            let mut i = 0;
            while i < list.len() {
                let v = |k: usize| m.vertices[list[i + k] as usize];
                let quad = (i + 6 <= list.len())
                    .then(|| [v(0), v(1), v(2), v(3), v(4), v(5)])
                    .filter(|q| {
                        list[i + 2] == list[i + 3]
                            && list[i] == list[i + 5]
                            && q.iter().all(|w| w.data == q[0].data && w.tex == q[0].tex)
                            && q[0].face() < 6
                            && q[0].tex & (TEX_LOCAL_UV | TEX_TWO_SIDED) == 0
                            && q.iter().all(|w| w.pos.iter().all(|c| c.fract() == 0.0))
                    });
                if let Some(q) = quad {
                    let axis = q[0].face() as usize / 2;
                    let (a, b) = ((axis + 1) % 3, (axis + 2) % 3);
                    let lo = |k: usize| q.iter().map(|w| w.pos[k] as i32).min().unwrap();
                    let hi = |k: usize| q.iter().map(|w| w.pos[k] as i32).max().unwrap();
                    if lo(axis) == hi(axis) {
                        for ca in lo(a)..hi(a) {
                            for cb in lo(b)..hi(b) {
                                *cells
                                    .entry((q[0].face(), lo(axis), q[0].data, q[0].tex, ca, cb))
                                    .or_default() += 1;
                            }
                        }
                        if axis != 1 {
                            assert_eq!(
                                lo(1).div_euclid(16),
                                (hi(1) - 1).div_euclid(16),
                                "un rectangle reste dans sa tranche"
                            );
                            tallest = tallest.max(hi(1) - lo(1));
                        }
                        i += 6;
                        continue;
                    }
                }
                let mut t = [v(0), v(1), v(2)].map(|w| (w.pos.map(|c| (c * 64.0) as i32), w.data, w.tex));
                t.sort();
                rest.push(t);
                i += 3;
            }
            rest.sort();
            (cells, rest, tallest)
        };
        // (Avant le tri par direction, les deux triangles d'une face se suivent ; après, ils
        // se suivent encore : le tri garde l'ordre dans chaque tranche.)
        let (cells_a, rest_a, _) = drawn(&plain, &plain.indices);
        let (cells_b, rest_b, tallest) = drawn(&merged, &merged.indices);
        assert!(cells_a.values().all(|&n| n == 1), "chaque case une fois");
        assert_eq!(cells_a, cells_b, "mêmes cases, mêmes données");
        assert_eq!(rest_a, rest_b, "les autres triangles ne changent pas");
        assert!(
            merged.indices.len() * 2 < plain.indices.len(),
            "{} triangles au lieu de {}",
            merged.indices.len() / 3,
            plain.indices.len() / 3
        );
        assert!(tallest > 4 && tallest <= 16, "le mur fusionne par tranches : {tallest}");
        assert!(merged.vertices.len() < plain.vertices.len());
        for list in [&merged.indices, &merged.reflective, &merged.translucent] {
            assert!(list.iter().all(|&i| (i as usize) < merged.vertices.len()));
        }
        // Reflets et translucides : mêmes triangles, sommet pour sommet.
        let same = |a: &[u32], b: &[u32]| {
            a.len() == b.len()
                && a.iter()
                    .zip(b)
                    .all(|(&i, &j)| plain.vertices[i as usize] == merged.vertices[j as usize])
        };
        assert!(!plain.translucent.is_empty() || reg.by_key("water").is_none());
        assert!(same(&plain.reflective, &merged.reflective));
        assert!(same(&plain.translucent, &merged.translucent));
        assert_eq!(plain.face_counts.iter().sum::<u32>() as usize, plain.indices.len());
        assert_eq!(merged.face_counts.iter().sum::<u32>() as usize, merged.indices.len());
    }

    /// Maillage face par face, sans la fusion des faces unies (pour les essais qui lisent
    /// les sommets d'une face précise).
    fn mesh_plain(world: &World, pos: ChunkPos) -> MeshData {
        Neighborhood::from_world(world, pos)
            .map(|n| mesh_neighborhood_with(&n, false))
            .unwrap_or_default()
    }

    /// Les essais qui changent `CUTOUTS` (globaux) passent l'un après l'autre.
    static CUTOUT_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    fn empty_world_with_block(x: i32, y: i32, z: i32) -> World {
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        w.set(x, y, z, BlockId::STONE);
        w
    }

    #[test]
    fn ground_under_a_barrier_stays_visible() {
        let mut w = empty_world_with_block(3, 40, 3);
        w.set(3, 41, 3, BlockId::BARRIER);
        let tops = mesh_chunk(&w, ChunkPos { x: 0, z: 0 })
            .vertices
            .chunks_exact(4)
            .filter(|q| q[0].face() == 2 && q.iter().all(|v| v.pos[1] == 41.0))
            .count();
        assert_eq!(tops, 1);
    }

    /// (v185) Surface comme dans Minecraft : un ruisseau (source, puis niveaux 7, 6, 5)
    /// descend en pente douce, d'un seul tenant (les coins communs de deux cases sont à la
    /// même hauteur), sans face entre deux cases d'eau ; la source est à 8/9 de bloc.
    #[test]
    fn flowing_water_slopes_smoothly_without_faces_against_itself() {
        let reg = crate::registry::registry();
        let mut w = empty_world_with_block(3, 40, 3);
        for x in 0..8 {
            for z in 0..8 {
                w.set(x, 40, z, BlockId::STONE);
            }
        }
        w.set(1, 41, 3, BlockId::WATER);
        for (x, l) in [(2, 7), (3, 6), (4, 5)] {
            w.set(x, 41, 3, reg.by_key(&format!("water_flow:{l}")).unwrap());
        }
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let quads: Vec<_> = m.vertices.chunks_exact(4).collect();
        // Hauteur du dessus à chaque coin (x, z), vue par toutes les cases qui le touchent.
        let mut at: std::collections::HashMap<(i32, i32), Vec<f32>> = Default::default();
        for q in quads
            .iter()
            .filter(|q| q[0].face() == 2 && q[0].pos[1] > 41.0)
        {
            for v in q.iter() {
                let key = (v.pos[0].round() as i32, v.pos[2].round() as i32);
                at.entry(key).or_default().push(v.pos[1] - 41.0);
            }
        }
        for (k, hs) in &at {
            assert!(
                hs.iter().all(|h| (h - hs[0]).abs() < 1e-5),
                "coin {k:?} : {hs:?}"
            );
        }
        let h = |x: i32, z: i32| at[&(x, z)][0];
        assert!(
            h(2, 3) > h(3, 3) && h(3, 3) > h(4, 3) && h(4, 3) > h(5, 3),
            "pente"
        );
        assert!(h(2, 3) < 8.0 / 9.0 && h(5, 3) > 0.0);
        // Coin entre la source et le niveau 7, avec de l'air à côté (moyenne pondérée).
        assert!((h(2, 3) - (80.0 / 9.0 + 7.0 / 9.0) / 13.0).abs() < 1e-5);
        // Aucune face entre deux cases d'eau.
        let between = quads
            .iter()
            .filter(|q| q[0].face() < 2)
            .filter(|q| {
                [2.0, 3.0, 4.0]
                    .iter()
                    .any(|x| q.iter().all(|v| (v.pos[0] - x).abs() < 0.01))
            })
            .count();
        assert_eq!(between, 0);
        // Sous un bloc plein, le dessus reste (plus bas que le bloc).
        w.set(3, 42, 3, BlockId::STONE);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let under = m
            .vertices
            .chunks_exact(4)
            .filter(|q| {
                q[0].face() == 2
                    && q.iter()
                        .all(|v| (3.0..=4.0).contains(&v.pos[0]) && (3.0..=4.0).contains(&v.pos[2]))
                    && q.iter().all(|v| v.pos[1] > 41.0 && v.pos[1] < 42.0)
            })
            .count();
        assert_eq!(under, 1);
    }

    #[test]
    fn ground_under_a_rail_stays_visible() {
        let rail = crate::registry::registry().by_key("rail").expect("rail");
        let mut w = empty_world_with_block(3, 40, 3);
        w.set(3, 41, 3, rail);
        let tops = |w: &World| {
            mesh_chunk(w, ChunkPos { x: 0, z: 0 })
                .vertices
                .chunks_exact(4)
                .filter(|q| q[0].face() == 2 && q.iter().all(|v| v.pos[1] == 41.0))
                .count()
        };
        let _guard = CUTOUT_TEST.lock().unwrap();
        // Rail sans trous connus (pas de pack) : le dessus de la pierre est caché.
        set_cutouts(Vec::new());
        assert_eq!(tops(&w), 0);
        // Rail à trous : on voit la pierre au travers.
        let layer = face_tex(rail, 3) as usize;
        let mut masks = vec![[u16::MAX; 16]; layer + 1];
        masks[layer][4] = 0;
        set_cutouts(masks);
        let n = tops(&w);
        set_cutouts(Vec::new());
        assert_eq!(n, 1);
    }

    #[test]
    fn door_hinges_are_outside_and_handles_in_the_middle_in_every_direction() {
        let alone = |key: &str| door_hinge(key, |_, _| false);
        // Seule, fermée contre −Z : gonds vers +X (le côté où elle tourne).
        assert_eq!(alone("door_wood:lower:5"), Some((0, true)));
        assert_eq!(alone("door_wood:lower:0"), Some((2, true)));
        assert_eq!(alone("door_wood:lower:4"), Some((0, false)));
        assert_eq!(alone("door_wood:lower:1"), Some((2, false)));
        // Double porte, dans les quatre sens : le battant qui a son jumeau du côté où il
        // tournerait a ses gonds de l'autre côté (toujours à l'extérieur de la paire).
        for (side, toward) in [
            (5u8, [1, 0, 0]),
            (0, [0, 0, 1]),
            (4, [-1, 0, 0]),
            (1, [0, 0, -1]),
        ] {
            let key = format!("door_wood:upper:{side}");
            let single = alone(&key).unwrap();
            let twin = door_hinge(&key, |d, f| d == toward && f == "door_wood:upper:").unwrap();
            assert_eq!(twin, (single.0, !single.1), "côté {side}");
        }
        // Ouverte : rangée contre +X après avoir fermé −Z, gonds restés au coin (−Z).
        assert_eq!(alone("door_wood:lower:0:o"), Some((2, false)));
        // Battant droit ouvert : rangé contre −X, gonds au même coin −Z.
        assert_eq!(alone("door_wood:lower:1:m"), Some((2, false)));
        assert_eq!(alone("stone"), None);
    }

    #[test]
    fn trapdoor_holes_have_walls_facing_into_the_hole() {
        let id = crate::registry::registry()
            .by_key("trapdoor:3")
            .expect("trappe");
        let layer = face_tex(id, 2) as usize;
        // Un seul trou, pixel (5, 6), le reste plein.
        let _guard = CUTOUT_TEST.lock().unwrap();
        let mut masks = vec![[u16::MAX; 16]; layer + 1];
        masks[layer][6] &= !(1 << 5);
        set_cutouts(masks);
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        w.set(3, 40, 3, id);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        set_cutouts(Vec::new());
        let walls: Vec<_> = m
            .vertices
            .chunks_exact(4)
            .filter(|q| q[0].tex & TEX_LOCAL_UV != 0)
            .collect();
        assert_eq!(walls.len(), 4, "un bord par côté du trou");
        for q in walls {
            let c: [f32; 3] =
                std::array::from_fn(|i| q.iter().map(|v| v.pos[i]).sum::<f32>() / 4.0);
            let f = q[0].face() as usize;
            let (n, _, _) = FACES[f];
            // Le trou est au centre du pixel (5, 6) ; vu du bord, il est devant la face.
            let box_ = id.def().boxes()[0];
            let k = (0..3).find(|&i| box_.0[i] != 0 || box_.1[i] != 16).unwrap();
            let (hu, hv) = (5.5 / 16.0, 6.5 / 16.0);
            let hole = match k {
                0 => [c[0], 40.0 + 1.0 - hv, 3.0 + hu],
                1 => [3.0 + hu, c[1], 3.0 + hv],
                _ => [3.0 + hu, 40.0 + 1.0 - hv, c[2]],
            };
            let dot: f32 = (0..3).map(|i| (hole[i] - c[i]) * n[i] as f32).sum();
            assert!(
                dot > 0.0,
                "face {f} au centre {c:?} pas tournée vers le trou"
            );
        }
    }

    /// (v381) « Quand j'ouvre ou je ferme une trappe en général, elle doit rester tournée dans
    /// le même sens de texture » (Viendax). Pour celui qui l'ouvre (devant son bout libre,
    /// tourné vers sa charnière) : u de la texture va le long de la charnière, du même côté,
    /// fermée comme ouverte (les fentes restent parallèles à la charnière), et il la voit droite
    /// (v vers le bas de sa vue) ; au sol, au plafond, pour les quatre charnières. Les bords des
    /// trous de la face tournée sont autour de ses trous.
    #[test]
    fn a_trapdoor_keeps_its_texture_the_same_way_when_it_opens() {
        let reg = crate::registry::registry();
        let _guard = CUTOUT_TEST.lock().unwrap();
        let alone = |id: BlockId| {
            let mut w = World::new(0);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    w.insert_empty(ChunkPos { x: dx, z: dz });
                }
            }
            w.set(3, 40, 3, id);
            mesh_chunk(&w, ChunkPos { x: 0, z: 0 })
        };
        // Coordonnées de texture d'un sommet : les siennes, ou celles que le shader tire de
        // sa position (`block_uv`).
        let uv_of = |v: &Vertex| -> [f32; 2] {
            if v.tex & TEX_LOCAL_UV != 0 {
                return [(v.tex >> 16 & 0xFF) as f32 / 128.0, (v.tex >> 24) as f32 / 128.0];
            }
            let l: [f32; 3] = std::array::from_fn(|i| v.pos[i] - [3.0, 40.0, 3.0][i]);
            match v.face() / 2 {
                0 => [l[2], 1.0 - l[1]],
                1 => [l[0], l[2]],
                _ => [l[0], 1.0 - l[1]],
            }
        };
        // La face `face` (sa plus grande) et le sens, dans le monde, où croissent u et v sur
        // elle ; avec un de ses sommets et ses coordonnées.
        let face_of = |m: &MeshData, face: u32| {
            let q = m
                .vertices
                .chunks_exact(4)
                .filter(|q| q[0].face() == face && q[0].tex & TEX_SHARP == 0)
                .max_by(|a, b| {
                    let area = |q: &[Vertex]| {
                        let d = |i: usize| -> [f32; 3] {
                            std::array::from_fn(|k| q[i].pos[k] - q[0].pos[k])
                        };
                        let (a, b) = (d(1), d(3));
                        let c = [
                            a[1] * b[2] - a[2] * b[1],
                            a[2] * b[0] - a[0] * b[2],
                            a[0] * b[1] - a[1] * b[0],
                        ];
                        c.iter().map(|x| x * x).sum::<f32>()
                    };
                    area(a).total_cmp(&area(b))
                })
                .unwrap_or_else(|| panic!("face {face}"));
            let mut du = [0.0f32; 3];
            let mut dv = [0.0f32; 3];
            for a in q {
                for b in q {
                    let (ua, ub) = (uv_of(a), uv_of(b));
                    let d: [f32; 3] = std::array::from_fn(|k| b.pos[k] - a.pos[k]);
                    if (ua[1] - ub[1]).abs() < 1e-4 && (ub[0] - ua[0]).abs() > 1e-4 {
                        du = d.map(|x| x / (ub[0] - ua[0]));
                    }
                    if (ua[0] - ub[0]).abs() < 1e-4 && (ub[1] - ua[1]).abs() > 1e-4 {
                        dv = d.map(|x| x / (ub[1] - ua[1]));
                    }
                }
            }
            (du, dv, q[0].pos, uv_of(&q[0]))
        };
        let dot = |a: [f32; 3], b: [f32; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f32>();
        let len = |a: [f32; 3]| dot(a, a).sqrt();
        for kind in ["trapdoor", "iron_trapdoor"] {
            for half in [3u8, 2] {
                for hinge in [0u8, 1, 4, 5] {
                    let closed = reg.by_key(&format!("{kind}:{half}:{hinge}")).unwrap();
                    let top = if half == 2 { ":top" } else { "" };
                    let open = reg.by_key(&format!("{kind}:{hinge}{top}")).unwrap();
                    // Vers la charnière, sa droite (le long de la charnière), vers le bas de
                    // sa vue : fermée, au sol, vers lui ; au plafond, vers la charnière (vu
                    // d'en bas, le plus loin est le plus bas) ; ouverte, vers le bas.
                    let f: [f32; 3] = match hinge {
                        0 => [1.0, 0.0, 0.0],
                        1 => [-1.0, 0.0, 0.0],
                        4 => [0.0, 0.0, 1.0],
                        _ => [0.0, 0.0, -1.0],
                    };
                    let right = [-f[2], 0.0, f[0]];
                    let (seen, down) = if half == 3 {
                        (2, f.map(|x| -x))
                    } else {
                        (3, f)
                    };
                    let name = format!("{kind}:{half}:{hinge}");
                    set_cutouts(Vec::new());
                    let (cu, cv, _, _) = face_of(&alone(closed), seen);
                    let facing = match hinge {
                        0 => 1,
                        1 => 0,
                        4 => 5,
                        _ => 4,
                    };
                    let (ou, ov, _, _) = face_of(&alone(open), facing);
                    for (what, u, v, down) in
                        [("fermée", cu, cv, down), ("ouverte", ou, ov, [0.0, -1.0, 0.0])]
                    {
                        assert!(
                            (dot(u, right).abs() - len(u)).abs() < 1e-3 && len(u) > 0.5,
                            "{name} {what} : u {u:?} pas le long de la charnière"
                        );
                        assert!(dot(v, down) > 0.5, "{name} {what} : v {v:?} à l'envers");
                    }
                    assert!(
                        dot(cu, right) * dot(ou, right) > 0.0,
                        "{name} : u retourné à l'ouverture ({cu:?} → {ou:?})"
                    );
                    // Un trou au pixel (5, 6) : ses bords sont autour de lui, là où la face
                    // tournée le montre.
                    let layer = face_tex(closed, 2) as usize;
                    let mut masks = vec![[u16::MAX; 16]; layer + 1];
                    masks[layer][6] &= !(1 << 5);
                    set_cutouts(masks);
                    let m = alone(closed);
                    set_cutouts(Vec::new());
                    let (du, dv, p0, uv0) = face_of(&m, seen);
                    let (hu, hv) = (5.5 / 16.0 - uv0[0], 6.5 / 16.0 - uv0[1]);
                    let hole: [f32; 3] = std::array::from_fn(|k| p0[k] + hu * du[k] + hv * dv[k]);
                    let walls: Vec<_> = m
                        .vertices
                        .chunks_exact(4)
                        .filter(|q| q[0].tex & TEX_SHARP != 0 && q[0].tex & TEX_LOCAL_UV != 0)
                        .collect();
                    assert_eq!(walls.len(), 4, "{name} : un bord par côté du trou");
                    let mut mean = [0.0f32; 3];
                    for q in &walls {
                        let c: [f32; 3] =
                            std::array::from_fn(|i| q.iter().map(|v| v.pos[i]).sum::<f32>() / 4.0);
                        let (n, _, _) = FACES[q[0].face() as usize];
                        let to: [f32; 3] = std::array::from_fn(|i| hole[i] - c[i]);
                        assert!(
                            dot(to, n.map(|x| x as f32)) > 0.0,
                            "{name} : bord en {c:?} pas tourné vers le trou {hole:?}"
                        );
                        for i in 0..3 {
                            mean[i] += c[i] / 4.0;
                        }
                    }
                    for i in [0, 2] {
                        assert!(
                            (mean[i] - hole[i]).abs() < 1e-3,
                            "{name} : bords autour de {mean:?}, trou en {hole:?}"
                        );
                    }
                }
            }
        }
    }

    /// (v165) Comme les trappes : le trou d'une fenêtre de porte est bordé, chaque bord
    /// tourné vers le trou.
    #[test]
    fn door_holes_have_walls_facing_into_the_hole() {
        let reg = crate::registry::registry();
        let id = (0..reg.len())
            .map(|i| BlockId(i as u16))
            .find(|b| {
                let k = &b.def().key;
                k.starts_with("door_")
                    && k.contains(":lower:")
                    && !k.ends_with(":o")
                    && !k.ends_with(":m")
            })
            .expect("porte");
        let box_ = id.def().boxes()[0];
        let k = (0..3).find(|&i| box_.0[i] != 0 || box_.1[i] != 16).unwrap();
        let layer = face_tex(id, [0u32, 2, 4][k]) as usize;
        let _guard = CUTOUT_TEST.lock().unwrap();
        let mut masks = vec![[u16::MAX; 16]; layer + 1];
        masks[layer][6] &= !(1 << 5);
        set_cutouts(masks);
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        w.set(3, 40, 3, id);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        set_cutouts(Vec::new());
        let walls: Vec<_> = m
            .vertices
            .chunks_exact(4)
            .filter(|q| q[0].tex & TEX_SHARP != 0 && q[0].tex & TEX_LOCAL_UV != 0)
            .collect();
        assert_eq!(walls.len(), 4, "un bord par côté du trou");
        let center = |q: &[Vertex]| -> [f32; 3] {
            std::array::from_fn(|i| q.iter().map(|v| v.pos[i]).sum::<f32>() / 4.0)
        };
        // Le trou : au milieu des quatre bords.
        let hole: [f32; 3] = std::array::from_fn(|i| {
            walls.iter().map(|q| center(q)[i]).sum::<f32>() / walls.len() as f32
        });
        for q in &walls {
            let c = center(q);
            let (n, _, _) = FACES[q[0].face() as usize];
            let dot: f32 = (0..3).map(|i| (hole[i] - c[i]) * n[i] as f32).sum();
            assert!(
                dot > 0.0,
                "bord au centre {c:?} pas tourné vers le trou {hole:?}"
            );
        }
    }

    /// (v283) « Plein de piles autour de nous » : un champ de piles de tapis de même hauteur ne
    /// dessine que ses dessus et son pourtour (ni les côtés entre piles, ni le sol dessous) ;
    /// une pile plus basse que sa voisine cache son côté contre elle, pas l'inverse ; une pile
    /// de plusieurs couleurs montre chaque suite de couches de sa texture, sans faces entre
    /// elles ; un champ de neige fine pareil.
    #[test]
    fn layer_stacks_draw_their_tops_and_edges_only() {
        use crate::registry::Layers;
        let reg = crate::registry::registry();
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        for z in -2..18 {
            for x in -2..18 {
                w.set(x, 99, z, BlockId::STONE);
            }
        }
        let carpet = |n, kind| Layers::Carpet { n, kind }.block().unwrap();
        // Un champ de 4 × 4 piles de 5 tapis.
        for z in 2..6 {
            for x in 2..6 {
                w.set(x, 100, z, carpet(5, 3));
            }
        }
        // Une pile de 3 contre une pile de 7.
        w.set(8, 100, 8, carpet(3, 0));
        w.set(9, 100, 8, carpet(7, 0));
        // Rouge, rouge, blanc, magenta (de bas en haut).
        w.set(12, 100, 12, carpet(4, 2));
        w.set_carpet_layers([12, 100, 12], &[14, 14, 0, 2]);
        // Neige fine : 3 × 1 couches de 3.
        for x in 2..5 {
            w.set(x, 100, 12, Layers::Snow(3).block().unwrap());
        }
        let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
        let m = mesh_neighborhood_with(&n, false);
        // Chaque face : ses quatre sommets à la suite ; jugée sur son centre.
        struct Quad {
            c: [f32; 3],
            face: u32,
            tex: u32,
            lo: f32,
            hi: f32,
        }
        let all: Vec<Quad> = m
            .vertices
            .chunks(4)
            .map(|q| {
                let c = std::array::from_fn(|k| q.iter().map(|v| v.pos[k]).sum::<f32>() / 4.0);
                let ys = q.iter().map(|v| v.pos[1]);
                Quad {
                    c,
                    face: q[0].face(),
                    tex: q[0].tex & 0xfff,
                    lo: ys.clone().fold(f32::MAX, f32::min),
                    hi: ys.fold(f32::MIN, f32::max),
                }
            })
            .collect();
        let quads = |f: &dyn Fn(&Quad) -> bool| all.iter().filter(|q| f(q)).count();
        let inside = |q: &Quad, x0: f32, x1: f32, z0: f32, z1: f32| {
            (x0..=x1).contains(&q.c[0]) && (z0..=z1).contains(&q.c[2])
        };
        let side = |q: &Quad| matches!(q.face, 0 | 1 | 4 | 5);
        let field = |q: &Quad| inside(q, 2.0, 6.0, 2.0, 6.0) && q.c[1] > 99.99;
        assert_eq!(quads(&|q| field(q) && q.face == 2 && q.c[1] > 100.3), 16);
        assert_eq!(quads(&|q| field(q) && side(q)), 16, "seulement le pourtour");
        assert_eq!(
            quads(&|q| field(q) && q.face == 2 && q.c[1] < 100.01),
            0,
            "pas de sol sous les tapis"
        );
        // Le sol autour reste dessiné.
        assert_eq!(
            quads(&|q| q.face == 2 && (q.c[1] - 100.0).abs() < 1e-3),
            256 - 16 - 2 - 1 - 3
        );
        // La pile de 3 cache son côté contre celle de 7 ; celle de 7 montre le sien.
        let at_x9 = |q: &Quad| (q.c[0] - 9.0).abs() < 1e-4 && inside(q, 9.0, 9.0, 8.0, 9.0);
        assert_eq!(quads(&|q| at_x9(q) && q.face == 0), 0);
        assert_eq!(quads(&|q| at_x9(q) && q.face == 1), 1);
        // La pile de plusieurs couleurs : trois suites, chacune sur ses quatre côtés.
        let stack = |q: &Quad| inside(q, 12.0, 13.0, 12.0, 13.0) && q.c[1] > 99.99;
        let tex = |key: &str, face| face_tex(reg.by_key(key).unwrap(), face);
        for (key, y0, y1) in [
            ("carpet_red", 0.0, 2.0),
            ("carpet_white", 2.0, 3.0),
            ("carpet_magenta", 3.0, 4.0),
        ] {
            let run = |q: &Quad| {
                stack(q)
                    && side(q)
                    && q.tex == tex(key, q.face)
                    && (q.lo - (100.0 + y0 / 16.0)).abs() < 1e-4
                    && (q.hi - (100.0 + y1 / 16.0)).abs() < 1e-4
            };
            assert_eq!(quads(&run), 4, "{key}");
        }
        assert_eq!(quads(&|q| stack(q) && side(q)), 12);
        assert_eq!(quads(&|q| stack(q) && matches!(q.face, 2 | 3)), 1, "un seul dessus");
        assert!(all
            .iter()
            .filter(|q| stack(q) && q.face == 2)
            .all(|q| q.tex == tex("carpet_magenta", 2)));
        // Neige : les dessus, et le pourtour seulement.
        let snow = |q: &Quad| inside(q, 2.0, 5.0, 12.0, 13.0) && q.c[1] > 99.99;
        assert_eq!(quads(&|q| snow(q) && q.face == 2 && q.c[1] > 100.3), 3);
        assert_eq!(quads(&|q| snow(q) && side(q)), 8);
    }

    #[test]
    fn single_block_has_six_faces_facing_out() {
        let w = empty_world_with_block(4, 100, 4);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        assert_eq!(m.vertices.len(), 24);
        assert_eq!(m.indices.len(), 36);
        let center = [4.5, 100.5, 4.5];
        for tri in m.indices.chunks(3) {
            let [a, b, c] = [0, 1, 2].map(|i| m.vertices[tri[i] as usize].pos);
            let n = cross(sub(b, a), sub(c, a));
            let out = sub(a, center);
            let d = n[0] * out[0] + n[1] * out[1] + n[2] * out[2];
            assert!(d > 0.0, "triangle orienté vers l'intérieur");
        }
        // Bloc isolé : aucune occlusion.
        assert!(m.vertices.iter().all(|v| v.ao() == 3));
        assert!(
            m.vertices
                .iter()
                .all(|v| v.sky() == if v.face() == 3 { 14 } else { 15 }),
            "bloc isolé : ciel ouvert, dessous à 14"
        );
    }

    #[test]
    fn torch_light_is_colored_and_blocked_by_walls() {
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        // Sol en pierre, torche au lithium (rouge) au milieu, mur à l'est.
        for z in -4..20 {
            for x in -4..20 {
                w.set(x, 99, z, BlockId::STONE);
            }
        }
        for y in 100..110 {
            for z in -4..20 {
                w.set(11, y, z, BlockId::STONE);
            }
        }
        let li = crate::flame::CHEMICALS
            .iter()
            .position(|c| c.symbol == "Li")
            .unwrap();
        w.place_torch(8, 100, 8, Some(li));
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let floor_light = |x: f32, z: f32| {
            m.vertices
                .iter()
                .filter(|v| v.face() == 2 && v.pos[1] == 100.0 && v.pos[0] == x && v.pos[2] == z)
                .map(|v| v.rgb6())
                .next()
                .unwrap()
        };
        let near = floor_light(8.0, 8.0);
        assert!(
            near[0] > 30 && near[0] > near[2] * 2,
            "rouge attendu : {near:?}"
        );
        let far = floor_light(2.0, 8.0);
        assert!(far[0] < near[0]);
        // Derrière le mur (x = 13), aucune lumière directe : seulement en contournant.
        let behind = floor_light(13.0, 8.0);
        assert!(
            behind[0] < far[0],
            "le mur doit arrêter la lumière : {behind:?} vs {far:?}"
        );
        // La flamme porte la couleur du lithium.
        assert!(m.vertices.iter().any(|v| v.tex & TEX_EMISSIVE != 0));
    }

    #[test]
    fn sealed_pocket_has_no_passage_open_one_does() {
        let mut c = Chunk::new(ChunkPos { x: 0, z: 0 });
        for y in 0..48 {
            for z in 0..16 {
                for x in 0..16 {
                    c.set(x, y, z, BlockId::STONE);
                }
            }
        }
        // Poche d'air fermée au milieu de la tranche 1 : aucun passage.
        c.set(8, 24, 8, BlockId::AIR);
        let conn = section_connectivity(&c);
        assert_eq!(conn[1], 0);
        assert_eq!(conn[5], ALL_LINKS, "au-dessus du sol : tranche vide");
        // Puits du haut en bas de la tranche 2 : le dessus communique avec le dessous.
        for y in 32..48 {
            c.set(3, y, 3, BlockId::AIR);
        }
        let conn = section_connectivity(&c);
        assert!(conn[2] & link(2, 3) != 0 && conn[2] & link(0, 1) == 0);
    }

    #[test]
    fn top_faces_belong_to_the_air_section_above() {
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        w.set(5, 15, 5, BlockId::STONE);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        // Dessus (y = 16) : tranche 1 ; dessous (y = 15) : tranche 0.
        assert_eq!(m.section_counts[2][1], 6);
        assert_eq!(m.section_counts[3][0], 6);
        assert_eq!(
            m.section_counts.iter().flatten().sum::<u32>() as usize,
            m.indices.len()
        );
    }

    #[test]
    fn half_height_tops_stay_in_their_own_section() {
        // Dalle posée en y = 79 : son dessus est en 79,5, sous la limite de tranche (80).
        // Il doit être rangé dans la tranche 4 (64..80), visible d'un œil en 79,6.
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        let slab = crate::registry::registry()
            .by_key("slab:stone:bottom")
            .unwrap();
        w.set(5, 79, 5, slab);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        assert!(
            m.section_counts[2][4] > 0,
            "dessus de la dalle en tranche 4"
        );
        assert_eq!(
            m.section_counts[2][5], 0,
            "rien du dessus de la dalle en tranche 5"
        );
        // Bloc plein en y = 79 : dessus en 80, côté air = case 80 → tranche 5.
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        w.set(5, 79, 5, BlockId::STONE);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        assert!(m.section_counts[2][5] > 0);
    }

    #[test]
    fn face_groups_match_real_normals() {
        // Torches murales des 4 côtés et torche droite : toute face rangée dans une
        // direction (0..5) doit vraiment regarder dans ce sens (sinon le tri par direction
        // la cache quand on s'éloigne).
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        for (i, d) in [0u8, 1, 4, 5].into_iter().enumerate() {
            let x = 2 + 3 * i as i32;
            w.set(x, 99, 8, BlockId::STONE);
            w.place_torch_block(x, 100, 8, BlockId::wall_torch(d), None);
        }
        w.place_torch_block(14, 100, 3, BlockId::TORCH, None);
        // Plante en croix (face 6) : ne doit pas faire planter le tri.
        let reg = crate::registry::registry();
        let flower = reg.by_key("plant:dandelion").expect("pissenlit");
        w.set(12, 99, 12, BlockId::STONE);
        w.set(12, 100, 12, flower);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let mut start = 0usize;
        for k in 0..6 {
            let count = m.face_counts[k] as usize;
            for tri in m.indices[start..start + count].chunks_exact(3) {
                let p = |i: u32| m.vertices[i as usize].pos;
                let (a, b, c) = (p(tri[0]), p(tri[1]), p(tri[2]));
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let v = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let n = [
                    u[1] * v[2] - u[2] * v[1],
                    u[2] * v[0] - u[0] * v[2],
                    u[0] * v[1] - u[1] * v[0],
                ];
                let axis = k / 2;
                let sign = if k % 2 == 0 { 1.0 } else { -1.0 };
                assert!(
                    n[axis] * sign > 0.0,
                    "face rangée en {k} mais normale {n:?}"
                );
            }
            start += count;
        }
    }

    /// (v281) « Les torches n'apparaissent pas bien selon là où on les place » : chaque face
    /// d'une torche murale, quel que soit son mur, porte le numéro de l'axe vers lequel elle
    /// regarde vraiment (le shader juge avec lui si on la voit de dos : sinon, ses côtés
    /// étaient jetés, il ne restait qu'un trait sombre).
    #[test]
    fn wall_torch_faces_carry_the_axis_they_really_face() {
        for d in [0u8, 1, 4, 5] {
            let mut w = World::new(0);
            w.insert_empty(ChunkPos { x: 0, z: 0 });
            w.set(6, 100, 6, BlockId::STONE);
            let at = match d {
                0 => [5, 100, 6],
                1 => [7, 100, 6],
                4 => [6, 100, 5],
                _ => [6, 100, 7],
            };
            w.place_torch_block(at[0], at[1], at[2], BlockId::wall_torch(d), None);
            let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
            let mut checked = 0;
            for tri in m.indices.chunks_exact(3) {
                let v = |i: u32| m.vertices[i as usize];
                let (a, b, c) = (v(tri[0]).pos, v(tri[1]).pos, v(tri[2]).pos);
                let inside = |p: [f32; 3]| (0..3).all(|k| p[k] >= at[k] as f32 && p[k] <= at[k] as f32 + 1.0);
                if !(inside(a) && inside(b) && inside(c)) {
                    continue;
                }
                let u = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
                let t = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
                let n = [
                    u[1] * t[2] - u[2] * t[1],
                    u[2] * t[0] - u[0] * t[2],
                    u[0] * t[1] - u[1] * t[0],
                ];
                let k = (0..3).max_by(|&i, &j| n[i].abs().total_cmp(&n[j].abs())).unwrap();
                let face = (v(tri[0]).data >> 8) & 7;
                assert_eq!(
                    face,
                    (k * 2) as u32 + u32::from(n[k] < 0.0),
                    "torche murale {d} : normale {n:?}"
                );
                checked += 1;
            }
            assert!(checked >= 24, "torche murale {d} : {checked} triangles");
        }
    }

    #[test]
    fn wall_torch_leans_out_of_its_wall() {
        let mut w = World::new(0);
        w.insert_empty(ChunkPos { x: 0, z: 0 });
        // Mur en +X (bloc en x = 6), torche en x = 5.
        w.set(6, 100, 5, BlockId::STONE);
        w.place_torch_block(5, 100, 5, BlockId::wall_torch(0), None);
        assert!(w.get(5, 100, 5).is_torch());
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let pts: Vec<[f32; 3]> = m
            .vertices
            .iter()
            .map(|v| v.pos)
            .filter(|p| {
                p[0] >= 5.0
                    && p[0] <= 6.0
                    && p[1] >= 100.0
                    && p[1] < 101.0
                    && p[2] >= 5.0
                    && p[2] <= 6.0
            })
            .collect();
        assert!(pts.len() >= 48, "torche murale maillée : {}", pts.len());
        let lowest =
            pts.iter()
                .cloned()
                .fold([0.0, f32::MAX, 0.0], |a, p| if p[1] < a[1] { p } else { a });
        let highest =
            pts.iter()
                .cloned()
                .fold([0.0, f32::MIN, 0.0], |a, p| if p[1] > a[1] { p } else { a });
        // Pied contre le mur (x proche de 6), sommet penché vers l'extérieur (x plus petit).
        assert!(lowest[0] > 5.8, "pied : {lowest:?}");
        assert!(highest[0] < lowest[0] - 0.2, "sommet : {highest:?}");
        // Zone visée du même côté.
        let (a, b) = w.get(5, 100, 5).def().boxes()[0];
        assert!(a[0] >= 10 && b[0] == 16, "{a:?} {b:?}");
        assert_eq!(
            crate::registry::registry().legacy(50, 1),
            Some(BlockId::wall_torch(1))
        );
    }

    #[test]
    fn torch_light_does_not_leak_through_slab_floors() {
        let reg = crate::registry::registry();
        let bottom = reg.by_key("slab:stone:bottom").unwrap();
        let top = reg.by_key("slab:stone:top").unwrap();
        assert_eq!(crate::registry::light_faces(bottom), 1 << 3);
        assert_eq!(crate::registry::light_faces(top), 1 << 2);
        assert_eq!(crate::registry::light_faces(BlockId::STONE), 0x3f);
        assert_eq!(crate::registry::light_faces(BlockId::TORCH), 0);
        for slab in [bottom, top] {
            let mut w = World::new(0);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    w.insert_empty(ChunkPos { x: dx, z: dz });
                }
            }
            // Plancher de dalles sur toute la zone en y = 100, torche dessous.
            for z in -16..32 {
                for x in -16..32 {
                    w.set(x, 100, z, slab);
                }
            }
            w.place_torch(8, 98, 8, None);
            let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
            let g = LightGrid::build(&n).unwrap();
            assert!(g.get(8, 99, 8)[0] > 100, "sous le plancher : éclairé");
            for x in 0..16 {
                for z in 0..16 {
                    assert_eq!(g.get(x, 101, z), [0; 3], "au-dessus en {x} {z}");
                }
            }
            // Un trou dans le plancher laisse passer la lumière.
            w.set(9, 100, 8, BlockId::AIR);
            let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
            let g = LightGrid::build(&n).unwrap();
            assert!(g.get(9, 101, 8)[0] > 50);
        }
    }

    #[test]
    fn slab_on_glowstone_stays_dark() {
        let reg = crate::registry::registry();
        let glow = reg.by_key("glowstone").unwrap();
        let slab = reg.by_key("slab:hardened_clay:bottom").unwrap();
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        // Sol plein en y = 100 avec une pierre lumineuse, dalle posée dessus.
        for z in -16..32 {
            for x in -16..32 {
                w.set(x, 100, z, BlockId::SANDSTONE);
            }
        }
        w.set(8, 100, 8, glow);
        let lit = |w: &World, p: [i32; 3]| {
            let n = Neighborhood::from_world(w, ChunkPos { x: 0, z: 0 }).unwrap();
            LightGrid::build(&n).map_or([0; 3], |g| g.get(p[0], p[1], p[2]))
        };
        assert!(
            lit(&w, [9, 101, 8])[0] > 0,
            "sans dalle : le sol autour est éclairé"
        );
        w.set(8, 101, 8, slab);
        for p in [[8, 101, 8], [9, 101, 8], [8, 102, 8], [7, 101, 8]] {
            assert_eq!(lit(&w, p), [0; 3], "{p:?} éclairé à travers la dalle");
        }
        // Dalle du haut posée sur la pierre lumineuse, entourée d'un sol de dalles du
        // bas : la lumière remplit le vide sous la dalle sans en sortir.
        let top = reg.by_key("slab:hardened_clay:top").unwrap();
        for z in -16..32 {
            for x in -16..32 {
                w.set(x, 101, z, slab);
            }
        }
        w.set(8, 101, 8, top);
        assert!(lit(&w, [8, 101, 8])[0] > 0, "vide sous la dalle éclairé");
        for p in [
            [9, 101, 8],
            [7, 101, 8],
            [8, 101, 9],
            [8, 101, 7],
            [8, 102, 8],
            [9, 102, 8],
        ] {
            assert_eq!(
                lit(&w, p),
                [0; 3],
                "{p:?} éclairé à travers la dalle du haut"
            );
        }
        // Les faces visibles de la dalle du haut (dessus, côtés) restent sombres.
        let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
        let mesh = mesh_neighborhood(&n);
        let near = |v: &&Vertex| {
            (8.0..=9.0).contains(&v.pos[0])
                && (8.0..=9.0).contains(&v.pos[2])
                && v.pos[1] > 101.6
                && v.pos[1] <= 102.0
        };
        assert!(mesh.vertices.iter().filter(near).count() >= 4);
        let lit_faces = mesh
            .vertices
            .iter()
            .filter(|v| {
                (8.0..=9.0).contains(&v.pos[0])
                    && (8.0..=9.0).contains(&v.pos[2])
                    && v.pos[1] > 101.6
                    && v.pos[1] <= 102.0
            })
            .filter(|v| v.data >> 14 != 0)
            .count();
        assert_eq!(
            lit_faces, 0,
            "dessus et haut des côtés de la dalle éclairés"
        );
    }

    #[test]
    fn lit_void_under_floor_does_not_glow_on_walls() {
        let reg = crate::registry::registry();
        let glow = reg.by_key("glowstone").unwrap();
        let top = reg.by_key("slab:hardened_clay:top").unwrap();
        let bottom = reg.by_key("slab:hardened_clay:bottom").unwrap();
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        // Sol plein (y 99) avec pierre lumineuse, dalles du haut (vide éclairé dessous),
        // puis plancher de dalles du bas (y 101) et un mur plein en x = 10.
        for z in -16..32 {
            for x in -16..32 {
                w.set(x, 99, z, BlockId::SANDSTONE);
                w.set(x, 100, z, top);
                w.set(x, 101, z, bottom);
            }
        }
        w.set(8, 99, 8, glow);
        for z in 0..16 {
            for y in 100..105 {
                w.set(10, y, z, BlockId::STONE);
            }
        }
        let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
        let mesh = mesh_neighborhood(&n);
        // Faces (quads de 4 sommets) du mur au-dessus du plancher.
        let wall: Vec<_> = mesh
            .vertices
            .chunks(4)
            .filter(|q| {
                q.iter()
                    .all(|v| v.pos[0] == 10.0 && v.pos[1] >= 101.0 && (v.data >> 8) & 7 == 1)
            })
            .flatten()
            .collect();
        assert!(!wall.is_empty());
        assert!(
            wall.iter().all(|v| v.data >> 14 == 0),
            "le mur au-dessus du plancher reçoit la lumière du vide : {:?}",
            wall.iter()
                .filter(|v| v.data >> 14 != 0)
                .map(|v| (v.pos, (v.data >> 14) & 63))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn caves_are_dark_and_overhangs_dim() {
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        // Dalle épaisse de pierre y 100..=104 sur tout le chunk et autour.
        for y in 100..=104 {
            for z in -16..32 {
                for x in -16..32 {
                    w.set(x, y, z, BlockId::STONE);
                }
            }
        }
        // Grotte fermée au milieu (y 101..=102), et un abri ouvert sur le côté sous la dalle.
        for x in 4..12 {
            for z in 4..12 {
                w.set(x, 101, z, BlockId::AIR);
                w.set(x, 102, z, BlockId::AIR);
            }
        }
        // (Face par face : la fusion des faces unies retire les sommets qu'on lit ici.)
        let m = mesh_plain(&w, ChunkPos { x: 0, z: 0 });
        let floor_sky = |x: f32, y: f32, z: f32| {
            m.vertices
                .iter()
                .find(|v| v.face() == 2 && v.pos == [x, y, z])
                .map(|v| v.sky())
        };
        assert_eq!(floor_sky(6.0, 101.0, 6.0), Some(0), "grotte fermée : noire");
        assert_eq!(
            floor_sky(6.0, 105.0, 6.0),
            Some(15),
            "dessus de la dalle : plein ciel"
        );
    }

    #[test]
    fn banner_hangs_below_only_into_air_or_glass() {
        let reg = crate::registry::registry();
        let banner = reg.by_key("banner_red:4").unwrap();
        let below_count = |under: BlockId| {
            let mut w = empty_world_with_block(4, 100, 4);
            w.set(4, 100, 4, banner);
            w.set(4, 99, 4, under);
            let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
            m.vertices
                .iter()
                .filter(|v| {
                    v.pos[1] < 100.0 && v.pos[1] >= 99.0 && v.pos[0] >= 4.0 && v.pos[0] <= 5.0
                })
                .filter(|v| v.pos[2] > 4.0 && v.pos[2] < 5.0)
                .count()
        };
        assert!(below_count(BlockId::AIR) > 0, "moitié du bas dans le vide");
        assert!(
            below_count(reg.by_key("glass").unwrap()) > 0,
            "derrière du verre"
        );
        assert_eq!(below_count(BlockId::STONE), 0, "pas dans un bloc plein");
    }

    #[test]
    fn adjacent_blocks_hide_shared_faces() {
        let mut w = empty_world_with_block(4, 100, 4);
        w.set(5, 100, 4, BlockId::STONE);
        let m = mesh_plain(&w, ChunkPos { x: 0, z: 0 });
        assert_eq!(m.vertices.len(), 40); // 2 × 6 − 2 faces
        // (v230) Fusionnées : les quatre grandes faces des deux blocs n'en font qu'une
        // chacune, quand leurs quatre coins ont la même lumière (ici : oui, en plein ciel).
        let merged = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        assert_eq!(merged.vertices.len(), 24); // 2 bouts + 4 longues faces
    }

    #[test]
    fn faces_across_chunk_border_are_culled() {
        let mut w = empty_world_with_block(15, 100, 3);
        w.set(16, 100, 3, BlockId::STONE);
        let a = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let b = mesh_chunk(&w, ChunkPos { x: 1, z: 0 });
        assert_eq!(a.vertices.len(), 20);
        assert_eq!(b.vertices.len(), 20);
    }

    #[test]
    fn ground_block_bottom_face_is_skipped_and_ao_darkens_corners() {
        let mut w = empty_world_with_block(4, 0, 4);
        w.set(5, 1, 4, BlockId::STONE); // mur à côté, au-dessus de la face +Y
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        assert!(m.vertices.iter().all(|v| v.face() != 3 || v.pos[1] > 0.0));
        let top: Vec<_> = m
            .vertices
            .iter()
            .filter(|v| v.face() == 2 && v.pos[1] == 1.0)
            .collect();
        assert!(top.iter().any(|v| v.ao() < 3));
    }
}

#[cfg(test)]
mod bench_empty {
    use super::*;
    use crate::World;

    /// (v283) « Fais des tests de performance pour optimiser s'il y a plein de piles autour de
    /// nous » : temps de maillage et triangles d'un chunk dont 8 étages de 16 × 16 cases sont
    /// couverts de piles de tapis de toutes hauteurs et couleurs (le pire cas : aucune pile
    /// n'a la hauteur de ses voisines), comparés au même chunk de tapis d'une couche.
    #[test]
    #[ignore]
    fn mesh_time_carpet_stacks() {
        use crate::registry::Layers;
        let build = |stacked: bool| {
            let mut w = World::new(0);
            for cz in -1..=1 {
                for cx in -1..=1 {
                    w.insert_empty(ChunkPos { x: cx, z: cz });
                }
            }
            let mut rng = 0x2545_f491_4f6c_dd1du64;
            let mut next = || {
                rng ^= rng << 13;
                rng ^= rng >> 7;
                rng ^= rng << 17;
                rng
            };
            for floor in 0..8 {
                let y = 100 + floor * 4;
                for z in -16..32 {
                    for x in -16..32 {
                        w.set(x, y - 1, z, BlockId::STONE);
                        let n = if stacked { 2 + (next() % 15) as u8 } else { 1 };
                        let layers: Vec<u8> = (0..n).map(|_| (next() % 18) as u8).collect();
                        let top = *layers.last().unwrap();
                        let b = Layers::Carpet { n, kind: top }.block().unwrap();
                        w.set(x, y, z, b);
                        w.set_carpet_layers([x, y, z], &layers);
                    }
                }
            }
            w
        };
        for stacked in [false, true] {
            let w = build(stacked);
            let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
            let runs = 20;
            let t = std::time::Instant::now();
            let mut tris = 0;
            for _ in 0..runs {
                let m = mesh_neighborhood(&n);
                tris = m.indices.len() / 3;
                std::hint::black_box(m);
            }
            println!(
                "{} : {:?} par chunk, {tris} triangles",
                if stacked { "piles de 2 à 16 tapis" } else { "tapis d'une couche" },
                t.elapsed() / runs
            );
        }
    }

    /// Temps de maillage d'une carte « flottante » (blocs entre y 90 et 110, vide dessous).
    #[test]
    #[ignore]
    fn mesh_time_floating_map() {
        let mut w = World::new(0);
        for cz in -1..=1 {
            for cx in -1..=1 {
                w.insert_empty(ChunkPos { x: cx, z: cz });
            }
        }
        for z in -16..32 {
            for x in -16..32 {
                for y in 90..96 {
                    w.set(x, y, z, BlockId::STONE);
                }
                if (x + z) % 5 == 0 {
                    for y in 96..110 {
                        w.set(x, y, z, BlockId::BRICK);
                    }
                }
            }
        }
        let n = Neighborhood::from_world(&w, ChunkPos { x: 0, z: 0 }).unwrap();
        let t = std::time::Instant::now();
        let runs = 50;
        for _ in 0..runs {
            std::hint::black_box(mesh_neighborhood(&n));
        }
        println!("maillage : {:?} par chunk", t.elapsed() / runs);
        let c = w.chunk(ChunkPos { x: 0, z: 0 }).unwrap();
        let t = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(section_connectivity(c));
        }
        println!("passages : {:?} par chunk", t.elapsed() / runs);
        let t = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(Padded::build(&n));
        }
        println!("copie : {:?}", t.elapsed() / runs);
        let t = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(SkyGrid::build(&n));
        }
        println!("ciel : {:?}", t.elapsed() / runs);
        let t = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(LightGrid::build(&n));
        }
        println!("lumière : {:?}", t.elapsed() / runs);
    }
}

#[cfg(test)]
mod cover_tests {
    use super::*;
    use crate::world::World;

    #[test]
    fn glass_face_against_a_top_slab_is_hidden() {
        let reg = crate::registry::registry();
        let glass = reg.by_key("glass").unwrap();
        let count = |under: BlockId| {
            let mut w = World::new(0);
            for dz in -1..=1 {
                for dx in -1..=1 {
                    w.insert_empty(ChunkPos { x: dx, z: dz });
                }
            }
            w.set(4, 100, 4, glass);
            w.set(4, 99, 4, under);
            let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
            m.vertices
                .iter()
                .filter(|v| v.face() == 3 && (v.pos[1] - 100.0).abs() < 0.01)
                .count()
        };
        assert_eq!(count(BlockId::AIR), 4);
        // Contre une dalle du haut : gardée, rentrée d'un cheveu (pas au même endroit).
        assert_eq!(count(reg.by_key("slab:stone:top").unwrap()), 4);
        let mut w = World::new(0);
        for dz in -1..=1 {
            for dx in -1..=1 {
                w.insert_empty(ChunkPos { x: dx, z: dz });
            }
        }
        w.set(4, 99, 4, reg.by_key("slab:stone:top").unwrap());
        w.set(4, 100, 4, glass);
        let m = mesh_chunk(&w, ChunkPos { x: 0, z: 0 });
        let inset: Vec<_> = m
            .vertices
            .iter()
            .filter(|v| v.face() == 3 && (v.pos[1] - 100.002).abs() < 1e-4)
            .collect();
        assert_eq!(inset.len(), 4);
        assert!(
            inset.iter().all(|v| v.sky() == 15),
            "éclairée par la case du verre"
        );
        assert_eq!(count(reg.by_key("slab:stone:bottom").unwrap()), 4);
    }

    /// (v190) Faces de miroir : un rectangle par miroir d'un seul tenant. Deux miroirs
    /// séparés du même plan restent deux rectangles ; une face qui les relie les réunit ;
    /// l'autre côté d'un mur est un autre plan.
    #[test]
    fn mirror_faces_make_one_rect_per_mirror() {
        let mut list = Vec::new();
        let up = [0, 0, 1];
        // Deux bandes en z = 11 (faces vers +z, blocs en z = 10) : x = 2 et x = 12.
        for y in 51..55 {
            MirrorRect::add(&mut list, [2, y, 10], up);
            MirrorRect::add(&mut list, [12, y, 10], up);
        }
        assert_eq!(list.len(), 2, "{list:?}");
        assert!(list
            .iter()
            .all(|r| r.axis == 2 && r.side == 1 && r.coord == 11));
        let mut spans: Vec<_> = list.iter().map(|r| (r.lo, r.hi)).collect();
        spans.sort();
        assert_eq!(spans, vec![([2, 51], [3, 55]), ([12, 51], [13, 55])]);
        // Le miroir d'en face (faces vers −z, en z = 11) : un autre plan.
        for x in 5..11 {
            MirrorRect::add(&mut list, [x, 52, 11], [0, 0, -1]);
        }
        assert_eq!(list.len(), 3);
        // Une rangée qui relie les deux bandes : un seul miroir.
        for x in 3..12 {
            MirrorRect::add(&mut list, [x, 55, 10], up);
        }
        assert_eq!(list.len(), 2, "{list:?}");
        let joined = list.iter().find(|r| r.side == 1).unwrap();
        assert_eq!((joined.lo, joined.hi), ([2, 51], [13, 56]));
    }
}
