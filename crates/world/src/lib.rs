//! Données du monde : indépendantes du rendu et de la plateforme.
//!
//! - [`block`]   : types de blocs et leurs propriétés.
//! - [`Chunk`]   : colonne de 16 × 256 × 16 blocs.
//! - [`gen`]     : génération procédurale du terrain.
//! - [`lap`]     : (v309) la carte bouclée (on en fait le tour).
//! - [`mesh`]    : construction du maillage d'un chunk (faces cachées supprimées, AO).
//! - [`World`]   : ensemble des chunks chargés, accès en coordonnées monde.
//! - [`raycast`] : lancer de rayon voxel (visée, casse/pose de blocs).

pub mod block;
pub mod flame;
pub mod gen;
pub mod lap;
pub mod mesh;
pub mod noise;
pub mod raycast;
pub mod registry;
mod world;

pub use block::BlockId;
pub use world::{Light, Torch, World, LIGHT_RADIUS, MACHINE_DATA_MAX};

pub const CHUNK_SIZE: usize = 16;
pub const CHUNK_HEIGHT: usize = 512;

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub struct ChunkPos {
    pub x: i32,
    pub z: i32,
}

/// (v408) Hachage des places de chunks (`ChunkMap`) : leurs deux coordonnées l'une derrière
/// l'autre (64 bits, sans perte), mêlées par SplitMix64. Le hachage par défaut de Rust
/// (SipHash, fait pour résister à des clés choisies par un attaquant) coûtait autant que le
/// reste d'une lecture de bloc (`World::get`), et le jeu en fait des dizaines de milliers par
/// image : 4 000 joueurs simulés qui marchent, sautent et tombent, la physique, la lumière.
/// (Les chunks gardés sont ceux autour du joueur : pas de clés à craindre.)
#[derive(Clone, Copy, Default)]
pub struct ChunkHasher(u64);

impl std::hash::Hasher for ChunkHasher {
    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.0 = self.0.rotate_left(8) ^ u64::from(b);
        }
    }

    #[inline]
    fn write_i32(&mut self, v: i32) {
        self.0 = (self.0 << 32) | u64::from(v as u32);
    }

    #[inline]
    fn finish(&self) -> u64 {
        gen::splitmix64(self.0)
    }
}

/// (v408) Table par place de chunk, au hachage rapide (`ChunkHasher`).
pub type ChunkMap<V> =
    std::collections::HashMap<ChunkPos, V, std::hash::BuildHasherDefault<ChunkHasher>>;

impl ChunkPos {
    /// Chunk qui contient la colonne monde (`wx`, `wz`).
    pub fn containing(wx: i32, wz: i32) -> Self {
        Self {
            x: wx.div_euclid(CHUNK_SIZE as i32),
            z: wz.div_euclid(CHUNK_SIZE as i32),
        }
    }

    /// Coordonnée monde du coin (x, z) minimal du chunk.
    pub fn origin(self) -> (i32, i32) {
        (self.x * CHUNK_SIZE as i32, self.z * CHUNK_SIZE as i32)
    }

    pub fn neighbors4(self) -> [ChunkPos; 4] {
        [
            ChunkPos {
                x: self.x + 1,
                z: self.z,
            },
            ChunkPos {
                x: self.x - 1,
                z: self.z,
            },
            ChunkPos {
                x: self.x,
                z: self.z + 1,
            },
            ChunkPos {
                x: self.x,
                z: self.z - 1,
            },
        ]
    }
}

#[derive(Clone)]
pub struct Chunk {
    pub pos: ChunkPos,
    blocks: Vec<BlockId>,
    /// Plus haute couche contenant au moins un bloc non-air (+1). Accélère le maillage.
    top: usize,
    /// Plus basse couche contenant un bloc non-air (`CHUNK_HEIGHT` si aucune). Comme `top`,
    /// borne prudente : ne remonte pas quand un bloc est retiré. Sous elle, que du vide.
    bottom: usize,
    /// Index des blocs qui émettent de la lumière (pierre lumineuse, lanternes…). (v377) Et
    /// des machines de soirée (`registry::is_machine`) : le jeu les retrouve sans parcourir
    /// le chunk ; elles n'émettent rien par elles-mêmes (`BlockDef::light` vide).
    emitters: Vec<u32>,
    /// (v380) Numéro de son état (voir `rev`).
    rev: u64,
}

/// (v380) Le prochain numéro d'état d'un chunk (voir `Chunk::rev`).
fn next_rev() -> u64 {
    static REV: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    REV.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// (v377) Un bloc tenu dans la liste `Chunk::emitters` : lumineux, ou machine de soirée.
/// (v388) Ou haut-parleur.
#[inline]
fn listed(id: BlockId) -> bool {
    id.def().light.is_some() || registry::is_machine(id) || registry::is_speaker(id)
}

impl Chunk {
    pub fn new(pos: ChunkPos) -> Self {
        Self {
            pos,
            blocks: vec![BlockId::AIR; CHUNK_SIZE * CHUNK_SIZE * CHUNK_HEIGHT],
            top: 0,
            bottom: CHUNK_HEIGHT,
            emitters: Vec::new(),
            rev: next_rev(),
        }
    }

    /// (v380) Numéro de l'état de ses blocs : un autre dès qu'un bloc y change, et pour tout
    /// chunk fait ou relu (jamais deux chunks au même numéro). Ce qu'on a tiré de ses blocs
    /// vaut tant qu'il ne change pas (les lumières du jeu réunies, `lights::AutoScanner`).
    pub fn rev(&self) -> u64 {
        self.rev
    }

    #[inline]
    fn index(x: usize, y: usize, z: usize) -> usize {
        (y * CHUNK_SIZE + z) * CHUNK_SIZE + x
    }

    #[inline]
    pub fn get(&self, x: usize, y: usize, z: usize) -> BlockId {
        self.blocks[Self::index(x, y, z)]
    }

    pub fn set(&mut self, x: usize, y: usize, z: usize, id: BlockId) {
        let i = Self::index(x, y, z);
        let old = self.blocks[i];
        if listed(old) {
            self.emitters.retain(|&e| e as usize != i);
        }
        if listed(id) {
            self.emitters.push(i as u32);
        }
        if old != id {
            self.rev = next_rev();
        }
        self.blocks[i] = id;
        if id != BlockId::AIR {
            self.top = self.top.max(y + 1);
            self.bottom = self.bottom.min(y);
        }
    }

    /// Blocs lumineux : (x, y, z) locaux et bloc. (v377) Et les machines de soirée (sans
    /// lumière propre : qui cherche des blocs lumineux regarde `BlockDef::light`).
    pub fn emitters(&self) -> impl Iterator<Item = ([usize; 3], BlockId)> + '_ {
        self.emitters.iter().map(|&i| {
            let i = i as usize;
            (
                [
                    i % CHUNK_SIZE,
                    i / (CHUNK_SIZE * CHUNK_SIZE),
                    (i / CHUNK_SIZE) % CHUNK_SIZE,
                ],
                self.blocks[i],
            )
        })
    }

    /// Borne supérieure (exclue) des couches non vides.
    pub fn top(&self) -> usize {
        self.top
    }

    /// Plus basse couche non vide (`CHUNK_HEIGHT` : chunk vide). En dessous : que de l'air.
    pub fn bottom(&self) -> usize {
        self.bottom.min(self.top)
    }

    /// Compression par plages : suite de (bloc u16, nombre u16) en petit-boutiste,
    /// dans l'ordre x, z, y (index = x + 16 z + 256 y).
    pub fn to_rle(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut i = 0;
        let n = self.blocks.len();
        while i < n {
            let id = self.blocks[i];
            let mut run = 1;
            while i + run < n && self.blocks[i + run] == id && run < u16::MAX as usize {
                run += 1;
            }
            out.extend_from_slice(&id.0.to_le_bytes());
            out.extend_from_slice(&(run as u16).to_le_bytes());
            i += run;
        }
        out
    }

    pub fn from_rle(pos: ChunkPos, data: &[u8]) -> Option<Chunk> {
        let mut c = Chunk::new(pos);
        let mut i = 0usize;
        for pair in data.chunks_exact(4) {
            let id = BlockId(u16::from_le_bytes([pair[0], pair[1]]));
            let run = u16::from_le_bytes([pair[2], pair[3]]) as usize;
            if i + run > c.blocks.len() {
                return None;
            }
            c.blocks[i..i + run].fill(id);
            if listed(id) {
                c.emitters.extend((i..i + run).map(|k| k as u32));
            }
            if id != BlockId::AIR {
                c.top = c.top.max((i + run - 1) / (CHUNK_SIZE * CHUNK_SIZE) + 1);
                c.bottom = c.bottom.min(i / (CHUNK_SIZE * CHUNK_SIZE));
            }
            i += run;
        }
        // Chunk enregistré moins haut (256 blocs avant la v65) : le reste est de l'air.
        (i <= c.blocks.len() && i.is_multiple_of(CHUNK_SIZE * CHUNK_SIZE)).then_some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v380) Le numéro d'état d'un chunk change quand un de ses blocs change, pas autrement ;
    /// deux chunks n'ont jamais le même.
    #[test]
    fn a_chunk_changes_its_number_when_a_block_changes() {
        let mut a = Chunk::new(ChunkPos { x: 0, z: 0 });
        let b = Chunk::new(ChunkPos { x: 1, z: 0 });
        assert_ne!(a.rev(), b.rev());
        let r0 = a.rev();
        a.set(1, 2, 3, BlockId::AIR);
        assert_eq!(a.rev(), r0, "rien n'a changé");
        a.set(1, 2, 3, BlockId::STONE);
        let r1 = a.rev();
        assert_ne!(r1, r0);
        let c = Chunk::from_rle(a.pos, &a.to_rle()).unwrap();
        assert_ne!(c.rev(), r1, "relu : un autre");
        assert_eq!(c.get(1, 2, 3), BlockId::STONE);
    }

    #[test]
    fn the_world_is_512_high_and_old_256_chunks_still_load() {
        let mut c = Chunk::new(ChunkPos { x: 0, z: 0 });
        c.set(1, 500, 2, BlockId(1));
        assert_eq!(c.get(1, 500, 2), BlockId(1));
        let back = Chunk::from_rle(c.pos, &c.to_rle()).unwrap();
        assert_eq!(back.get(1, 500, 2), BlockId(1));
        // Ancien chunk de 256 blocs de haut : pierre jusqu'à 63, air au-dessus.
        let mut old = Vec::new();
        for (id, run) in [(1u16, 16 * 16 * 64u32), (0u16, 16 * 16 * 192)] {
            let mut left = run;
            while left > 0 {
                let r = left.min(u16::MAX as u32);
                old.extend_from_slice(&id.to_le_bytes());
                old.extend_from_slice(&(r as u16).to_le_bytes());
                left -= r;
            }
        }
        let o = Chunk::from_rle(c.pos, &old).expect("ancien format");
        assert_eq!(o.get(0, 63, 0), BlockId(1));
        assert_eq!(o.get(0, 300, 0), BlockId::AIR);
    }

    #[test]
    fn set_then_get() {
        let mut c = Chunk::new(ChunkPos { x: 0, z: 0 });
        c.set(3, 64, 5, BlockId(1));
        assert_eq!(c.get(3, 64, 5), BlockId(1));
        assert_eq!(c.get(0, 0, 0), BlockId::AIR);
        assert_eq!(c.top(), 65);
    }

    #[test]
    fn rle_roundtrip() {
        let mut c = Chunk::new(ChunkPos { x: 2, z: -3 });
        for x in 0..16 {
            c.set(x, 0, 3, BlockId::BEDROCK);
            c.set(x, 70, x, BlockId::STONE);
        }
        let d = Chunk::from_rle(c.pos, &c.to_rle()).unwrap();
        assert_eq!(d.blocks, c.blocks);
        assert_eq!(d.top(), 71);
        assert!(c.to_rle().len() < 400);
        assert!(Chunk::from_rle(c.pos, &[1, 0, 5, 0]).is_none());
    }

    #[test]
    fn chunk_pos_negative() {
        assert_eq!(ChunkPos::containing(-1, -16), ChunkPos { x: -1, z: -1 });
        assert_eq!(ChunkPos::containing(-17, 15), ChunkPos { x: -2, z: 0 });
        assert_eq!(ChunkPos::containing(16, 0), ChunkPos { x: 1, z: 0 });
    }
}
