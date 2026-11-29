//! Écriture compacte des cartes, pour le réseau et pour le disque.
//!
//! Une carte partagée (`game::MapPackage`) garde ses octets d'origine : c'est d'eux que
//! vient sa signature. Ici, on les écrit autrement, bien plus petit, et on les retrouve à
//! l'octet près : `pack_map` puis `unpack_map` rendent exactement ce qu'on a donné (c'est
//! vérifié à l'écriture ; ce qui ne se retrouverait pas part tel quel).
//!
//! Comment : chaque bloc d'un chunk importé est deviné d'après ses voisins déjà écrits
//! (celui du dessous, celui de l'ouest, celui du nord). Un codeur arithmétique n'écrit que
//! la surprise : presque rien quand le bloc est celui qu'on attendait. Les probabilités
//! s'apprennent au fil de la carte, pareil chez celui qui écrit et chez celui qui lit.
//! Mesuré sur de vraies cartes (Inferno, Nuke, Dust II…) : 13 à 20 fois plus petit que les
//! plages d'avant, 2 à 3 fois plus petit qu'avec deflate.
//!
//! Tout est en entiers : le même résultat sur toutes les machines. Une suite d'octets
//! fausse ou piégée ne fait ni réserver ni calculer plus que prévu (`DECISIONS_MAX`, taille
//! annoncée bornée par celui qui lit).

use crate::game::{FpsMap, MapPackage};

/// Début d'une carte écrite ici (`pack_map`).
pub const MAP_PACKED: &[u8; 4] = b"MCP1";
/// Début d'un fichier de chunks écrit ici (`pack_chunks`), à la place de `MLCH`.
pub const CHUNKS_PACKED: &[u8; 4] = b"MLC2";

/// Décisions apprises au plus pour lire une carte (le gros du calcul : une seconde ou deux
/// au pire). Au-delà, celui qui écrit passe les chunks restants tels quels ; celui qui lit
/// refuse une carte qui en demanderait plus.
const DECISIONS_MAX: u64 = 48_000_000;
/// Hauteur d'un chunk, au plus (couches de 16 × 16).
const LAYERS_MAX: usize = 512;
const LAYER: usize = 256;
/// Voisin hors du chunk (ou de la carte) : inconnu.
const OUT: u16 = u16::MAX;
/// Octets réservés d'avance au plus pour une suite dont la taille est annoncée dans le
/// flux : une taille fausse ne fait rien réserver de grand (la suite grandit en la lisant).
const RESERVE: usize = 1 << 20;

// ───────────────────────────── codeur arithmétique ─────────────────────────────

/// Écrit ou lit un bit dont la probabilité d'être 1 est `p` / 4096.
pub trait Coder {
    fn bit(&mut self, p: u32, bit: bool) -> bool;
    /// (Lecture) On a lu au-delà de la fin : le flux est faux, inutile de continuer.
    fn bad(&self) -> bool {
        false
    }
}

pub struct Enc {
    x1: u32,
    x2: u32,
    out: Vec<u8>,
}

impl Enc {
    pub fn new(out: Vec<u8>) -> Self {
        Self {
            x1: 0,
            x2: u32::MAX,
            out,
        }
    }

    pub fn finish(mut self) -> Vec<u8> {
        self.out.extend_from_slice(&self.x1.to_be_bytes());
        self.out
    }
}

impl Coder for Enc {
    #[inline]
    fn bit(&mut self, p: u32, bit: bool) -> bool {
        let mid = self.x1 + ((self.x2 - self.x1) >> 12) * p;
        if bit {
            self.x2 = mid;
        } else {
            self.x1 = mid + 1;
        }
        while (self.x1 ^ self.x2) & 0xff00_0000 == 0 {
            self.out.push((self.x2 >> 24) as u8);
            self.x1 <<= 8;
            self.x2 = (self.x2 << 8) | 255;
        }
        bit
    }
}

pub struct Dec<'a> {
    x1: u32,
    x2: u32,
    x: u32,
    src: &'a [u8],
    pos: usize,
}

impl<'a> Dec<'a> {
    pub fn new(src: &'a [u8]) -> Self {
        let mut d = Self {
            x1: 0,
            x2: u32::MAX,
            x: 0,
            src,
            pos: 0,
        };
        for _ in 0..4 {
            d.x = (d.x << 8) | d.next();
        }
        d
    }

    #[inline]
    fn next(&mut self) -> u32 {
        let b = self.src.get(self.pos).copied().unwrap_or(0);
        self.pos += 1;
        u32::from(b)
    }

    /// Tout a été lu, ni plus ni moins : un flux tronqué ou rallongé se voit là.
    pub fn exact(&self) -> bool {
        self.pos == self.src.len()
    }

}

impl Coder for Dec<'_> {
    #[inline]
    fn bit(&mut self, p: u32, _: bool) -> bool {
        let mid = self.x1 + ((self.x2 - self.x1) >> 12) * p;
        let bit = self.x <= mid;
        if bit {
            self.x2 = mid;
        } else {
            self.x1 = mid + 1;
        }
        while (self.x1 ^ self.x2) & 0xff00_0000 == 0 {
            self.x1 <<= 8;
            self.x2 = (self.x2 << 8) | 255;
            self.x = (self.x << 8) | self.next();
        }
        bit
    }

    fn bad(&self) -> bool {
        self.pos > self.src.len() + 8
    }
}

// ───────────────────────────── probabilités apprises ─────────────────────────────

/// 4096 / (1 + e^(-d / 256)), par interpolation dans une table d'entiers.
fn squash_calc(d: i32) -> i32 {
    const T: [i32; 33] = [
        1, 2, 3, 6, 10, 16, 27, 45, 73, 120, 194, 310, 488, 747, 1101, 1546, 2047, 2549, 2994,
        3348, 3607, 3785, 3901, 3975, 4022, 4050, 4068, 4079, 4085, 4089, 4092, 4093, 4094,
    ];
    if d > 2047 {
        return 4095;
    }
    if d < -2047 {
        return 1;
    }
    let w = d & 127;
    let i = ((d >> 7) + 16) as usize;
    (T[i] * (128 - w) + T[i + 1] * w + 64) >> 7
}

/// Entrées du mélangeur au plus (contextes, plus une constante).
const INPUTS: usize = 8;
/// Jeux de poids du mélangeur (un par sorte de décision).
const SETS: usize = 24;
/// Probabilités à accès direct (sans hachage) : par bloc, puis par octet d'avant.
const DIRECT: usize = 1 << 17;

/// Probabilités apprises, rangées par contexte haché, et le mélangeur qui les combine.
pub struct Model {
    stretch: Vec<i16>,
    squash: Vec<u16>,
    /// 65536 × 2 / (2 n + 3) : le pas d'apprentissage après n observations.
    rate: [i32; 1024],
    /// Probabilité sur 22 bits (bits hauts) et nombre d'observations (10 bits bas).
    slots: Vec<u32>,
    mask: usize,
    direct: Vec<u32>,
    /// Poids du mélangeur, 65536 = 1.
    weights: Vec<i32>,
    limit: u32,
    /// Décisions apprises encore permises.
    left: u64,
    /// Le budget a été dépassé (flux faux) : plus rien de ce qui suit ne vaut.
    dead: bool,
}

#[inline]
fn hash(a: u64) -> u64 {
    let mut h = a.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= h >> 29;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^ (h >> 32)
}

impl Model {
    /// `bits` : taille de la table (2^bits probabilités de 4 octets) ; `limit` : au bout de
    /// combien d'observations une probabilité n'apprend plus moins vite ; `budget` :
    /// décisions apprises permises.
    pub fn new(bits: u32, limit: u32, budget: u64) -> Self {
        let mut squash = vec![0u16; 4096];
        for (i, s) in squash.iter_mut().enumerate() {
            *s = squash_calc(i as i32 - 2048).clamp(1, 4095) as u16;
        }
        let mut stretch = vec![0i16; 4096];
        let mut pi = 0usize;
        for x in -2047..=2047 {
            let v = squash_calc(x) as usize;
            for s in stretch.iter_mut().take(v + 1).skip(pi) {
                *s = x as i16;
            }
            pi = v + 1;
        }
        for s in stretch.iter_mut().skip(pi) {
            *s = 2047;
        }
        let mut rate = [0i32; 1024];
        for (n, r) in rate.iter_mut().enumerate() {
            *r = (65536 * 2 / (2 * n as i64 + 3)) as i32;
        }
        Self {
            stretch,
            squash,
            rate,
            slots: vec![1 << 31; 1 << bits],
            mask: (1 << bits) - 1,
            direct: vec![1 << 31; DIRECT],
            weights: vec![19_661; SETS * INPUTS],
            limit: limit.min(1023),
            left: budget,
            dead: false,
        }
    }

    pub fn dead(&self) -> bool {
        self.dead
    }

    #[inline]
    fn learn(&self, t: u32, bit: bool) -> u32 {
        let count = t & 1023;
        let p = i64::from(t >> 10);
        let target = i64::from(bit) << 22;
        let np = p + (((target - p) * i64::from(self.rate[count as usize])) >> 16);
        let np = np.clamp(1, (1 << 22) - 1) as u32;
        (np << 10) | (count + u32::from(count < self.limit))
    }

    /// Code un bit sachant les contextes `ctx` (7 au plus, hachés ici), mélangés avec le
    /// jeu de poids `set`.
    #[inline]
    pub fn code<C: Coder>(&mut self, c: &mut C, ctx: &[u64], set: usize, bit: bool) -> bool {
        if self.left == 0 {
            self.dead = true;
            return false;
        }
        self.left -= 1;
        let n = ctx.len().min(INPUTS - 1);
        let base = (set % SETS) * INPUTS;
        let mut idx = [0usize; INPUTS];
        let mut st = [0i32; INPUTS];
        let mut dot: i64 = 0;
        for i in 0..n {
            let salt = (base + i + 1) as u64;
            idx[i] = hash(ctx[i].wrapping_add(salt.wrapping_mul(0xD6E8_FEB8_6659_FD93))) as usize
                & self.mask;
            st[i] = i32::from(self.stretch[(self.slots[idx[i]] >> 20) as usize]);
            dot += i64::from(self.weights[base + i]) * i64::from(st[i]);
        }
        st[n] = 256;
        dot += i64::from(self.weights[base + n]) * 256;
        let d = ((dot >> 16) as i32).clamp(-2047, 2047);
        let p = u32::from(self.squash[(d + 2048) as usize]);
        let bit = c.bit(p, bit);
        let err = ((i32::from(bit) << 12) - p as i32) * 2;
        for i in 0..=n {
            self.weights[base + i] += (st[i] * err + (1 << 9)) >> 10;
        }
        for &k in idx.iter().take(n) {
            self.slots[k] = self.learn(self.slots[k], bit);
        }
        bit
    }

    /// Code un bit avec une seule probabilité, rangée à `slot` (ni hachage ni mélange) :
    /// pour ce qui est très fréquent et très prévisible, ou qui doit aller vite.
    #[inline]
    pub fn code_direct<C: Coder>(&mut self, c: &mut C, slot: usize, bit: bool) -> bool {
        let slot = slot % DIRECT;
        let t = self.direct[slot];
        let bit = c.bit((t >> 20).clamp(1, 4095), bit);
        self.direct[slot] = self.learn(t, bit);
        bit
    }

    /// Un nombre de `bits` bits (32 au plus), bit de poids fort d'abord : chaque bit sachant
    /// ceux d'avant et les contextes.
    pub fn number<C: Coder>(
        &mut self,
        c: &mut C,
        ctx: &[u64],
        set: usize,
        bits: u32,
        value: u32,
    ) -> u32 {
        let n = ctx.len().min(INPUTS - 1);
        let mut base = [0u64; INPUTS];
        for (b, x) in base.iter_mut().zip(ctx) {
            *b = hash(*x ^ 0x5bd1_e995);
        }
        let mut node: u64 = 1;
        let mut full = [0u64; INPUTS];
        for k in (0..bits).rev() {
            for i in 0..n {
                full[i] = base[i].wrapping_add(node);
            }
            let b = self.code(c, &full[..n], set, (value >> k) & 1 != 0);
            node = node * 2 + u64::from(b);
        }
        (node - (1u64 << bits)) as u32
    }

    /// Un entier quelconque : sa longueur en bits (apprise, sachant `ctx`), puis ses bits
    /// (les deux plus hauts appris, les autres tels quels).
    pub fn gamma<C: Coder>(&mut self, c: &mut C, ctx: u64, set: usize, value: u64) -> u64 {
        let v = value.wrapping_add(1);
        let len = if v == 0 { 64 } else { 63 - v.leading_zeros() };
        // Longueur : « encore un bit ? » jusqu'à 64.
        let mut n = 0u32;
        loop {
            let more = n < len;
            let k = [
                u64::from(n) | (ctx & 0xff) << 8 | 1 << 40,
                ctx ^ (u64::from(n) << 48) ^ (2 << 40),
            ];
            if n >= 64 || !self.code(c, &k, set, more) {
                break;
            }
            n += 1;
        }
        if n == 64 {
            // value + 1 a débordé : value = u64::MAX.
            return u64::MAX;
        }
        let mut out: u64 = 1;
        for k in (0..n).rev() {
            let bit = (v >> k) & 1 != 0;
            let b = if n - k <= 2 {
                let key = [
                    u64::from(n) | out << 8 | (ctx & 0xff) << 16 | 3 << 40,
                    ctx ^ (u64::from(n) << 48) ^ (out << 56) ^ (4 << 40),
                ];
                self.code(c, &key, set, bit)
            } else {
                c.bit(2048, bit)
            };
            out = out * 2 + u64::from(b);
        }
        out.wrapping_sub(1)
    }

    /// Un nombre de `bits` bits sans rien apprendre.
    pub fn plain<C: Coder>(&mut self, c: &mut C, bits: u32, value: u64) -> u64 {
        let mut out = 0u64;
        for k in (0..bits).rev() {
            out = out * 2 + u64::from(c.bit(2048, (value >> k) & 1 != 0));
        }
        out
    }
}

// Jeux de poids.
const S_BELOW: usize = 0;
const S_WEST: usize = 1;
const S_NORTH: usize = 2;
const S_BLOCK: usize = 3;
const S_ROW: usize = 4;
const S_LAYER: usize = 5;
const S_HEAD: usize = 6;
const S_TEXT: usize = 7;
const S_EDIT_POS: usize = 8;
const S_EDIT_ID: usize = 9;
const S_MISC: usize = 10;

// ───────────────────────────── octets ─────────────────────────────

/// Suite d'octets (texte des lignes, réglages) : chaque octet sachant les 1, 2, 3, 4 et 6
/// d'avant, et le début du champ en cours (jusqu'à la virgule ou la fin de ligne d'avant).
#[derive(Default)]
struct Text {
    last: u64,
    field: u64,
    nth: u64,
}

impl Text {
    fn byte<C: Coder>(&mut self, c: &mut C, m: &mut Model, value: u8) -> u8 {
        let l = self.last;
        let ctx = [
            (l & 0xff) | 1 << 50,
            (l & 0xffff) | 2 << 50,
            (l & 0xff_ffff) | 3 << 50,
            hash(l & 0xffff_ffff) ^ (4 << 50),
            hash(l & 0xffff_ffff_ffff) ^ (5 << 50),
            hash(self.field ^ (self.nth << 40)) ^ (6 << 50),
        ];
        let b = m.number(c, &ctx, S_TEXT, 8, u32::from(value)) as u8;
        self.last = (self.last << 8) | u64::from(b);
        match b {
            b'\n' => {
                self.field = 0;
                self.nth = 0;
            }
            b',' | b' ' => {
                self.field = 0;
                self.nth += 1;
            }
            _ => self.field = hash(self.field ^ u64::from(b)),
        }
        b
    }
}

/// Octets tels quels, vite : chaque octet sachant seulement celui d'avant (pas de budget).
struct Fast {
    prev: usize,
}

impl Fast {
    fn byte<C: Coder>(&mut self, c: &mut C, m: &mut Model, value: u8) -> u8 {
        let mut node = 1usize;
        for k in (0..8).rev() {
            let slot = (1 << 16) + (self.prev << 8) + node;
            let b = m.code_direct(c, slot, (value >> k) & 1 != 0);
            node = node * 2 + usize::from(b);
        }
        self.prev = node & 255;
        self.prev as u8
    }
}

// ───────────────────────────── chunks ─────────────────────────────

/// Écrit les plages d'un chunk (bloc u16, nombre u16, comme `Chunk::to_rle`) : les plus
/// longues possibles, 65 535 blocs au plus chacune.
#[derive(Default)]
struct Runs {
    out: Vec<u8>,
    id: u16,
    n: u32,
}

impl Runs {
    #[inline]
    fn push(&mut self, id: u16, mut n: u32) {
        if n == 0 {
            return;
        }
        if id != self.id && self.n > 0 {
            self.flush();
        }
        self.id = id;
        while self.n + n > 65_535 {
            let take = 65_535 - self.n;
            self.n = 65_535;
            self.flush();
            n -= take;
        }
        self.n += n;
    }

    fn flush(&mut self) {
        if self.n > 0 {
            self.out.extend_from_slice(&self.id.to_le_bytes());
            self.out.extend_from_slice(&(self.n as u16).to_le_bytes());
            self.n = 0;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        self.flush();
        self.out
    }
}

/// Un chunk lu dans ses plages : sa hauteur (couches), et ses couches non vides (`lo`,
/// blocs de `lo` à `hi`). `None` : pas des plages qu'on sait réécrire à l'identique.
struct Parsed {
    layers: usize,
    lo: usize,
    vox: Vec<u16>,
}

fn parse(raw: &[u8]) -> Option<Parsed> {
    if raw.len() % 4 != 0 {
        return None;
    }
    let total: u64 = raw
        .chunks_exact(4)
        .map(|p| u64::from(u16::from_le_bytes([p[2], p[3]])))
        .sum();
    if total == 0 || total % LAYER as u64 != 0 || total > (LAYERS_MAX * LAYER) as u64 {
        return None;
    }
    let layers = total as usize / LAYER;
    // Première et dernière couche qui ne sont pas que de l'air.
    let (mut first, mut last) = (usize::MAX, 0usize);
    let mut at = 0usize;
    for p in raw.chunks_exact(4) {
        let id = u16::from_le_bytes([p[0], p[1]]);
        let run = u16::from_le_bytes([p[2], p[3]]) as usize;
        if id != 0 && run > 0 {
            first = first.min(at / LAYER);
            last = last.max((at + run - 1) / LAYER + 1);
        }
        at += run;
    }
    if first == usize::MAX {
        return Some(Parsed {
            layers,
            lo: 0,
            vox: Vec::new(),
        });
    }
    let mut vox = vec![0u16; (last - first) * LAYER];
    let (from, to) = (first * LAYER, last * LAYER);
    let mut at = 0usize;
    for p in raw.chunks_exact(4) {
        let id = u16::from_le_bytes([p[0], p[1]]);
        let run = u16::from_le_bytes([p[2], p[3]]) as usize;
        let (a, b) = (at.max(from), (at + run).min(to));
        if a < b && id != 0 {
            vox[a - from..b - from].fill(id);
        }
        at += run;
    }
    Some(Parsed {
        layers,
        lo: first,
        vox,
    })
}

/// Les plages d'un chunk de `layers` couches dont les couches `lo`… portent `vox` (blocs).
fn runs_of(layers: usize, lo: usize, vox: &[u16]) -> Vec<u8> {
    let mut r = Runs::default();
    r.push(0, (lo * LAYER) as u32);
    let mut i = 0;
    while i < vox.len() {
        let id = vox[i];
        let mut n = 1;
        while i + n < vox.len() && vox[i + n] == id {
            n += 1;
        }
        r.push(id, n as u32);
        i += n;
    }
    r.push(0, ((layers - lo) * LAYER - vox.len()) as u32);
    r.finish()
}

/// Les blocs différents d'une carte, triés : chacun est ensuite écrit par son rang.
struct Palette {
    ids: Vec<u16>,
    rank: Vec<u16>,
    bits: u32,
    air: u16,
}

impl Palette {
    fn new(mut ids: Vec<u16>) -> Self {
        ids.sort_unstable();
        ids.dedup();
        let mut rank = vec![OUT; 65_536];
        for (k, &i) in ids.iter().enumerate() {
            rank[i as usize] = k as u16;
        }
        let bits = (usize::BITS - ids.len().saturating_sub(1).leading_zeros()).max(1);
        let air = rank[0];
        Self {
            ids,
            rank,
            bits,
            air,
        }
    }

    fn code<C: Coder>(c: &mut C, m: &mut Model, ids: Option<Vec<u16>>) -> Option<Self> {
        let have = ids.map(Self::new);
        let n = m.gamma(c, 0, S_MISC, have.as_ref().map_or(0, |p| p.ids.len() as u64));
        if n > 65_535 {
            return None;
        }
        let mut out = Vec::with_capacity(n as usize);
        let mut prev = 0u64;
        for k in 0..n as usize {
            let d = have
                .as_ref()
                .map_or(0, |p| u64::from(p.ids[k]) - if k == 0 { 0 } else { prev + 1 });
            let d = m.gamma(c, 1, S_MISC, d);
            let id = if k == 0 { d } else { prev + 1 + d };
            if id > 65_535 {
                return None;
            }
            out.push(id as u16);
            prev = id;
        }
        Some(Self::new(out))
    }
}

/// Décisions qu'une boîte de `n` blocs peut demander au pire.
fn worst(n: usize, bits: u32) -> u64 {
    n as u64 * (3 + u64::from(bits)) + n as u64 / 16 + n as u64 / 256 + 64
}

/// Code (ou lit) les blocs d'une boîte de couches de 16 × 16, par rangs de palette. Chaque
/// bloc d'après celui du dessous, de l'ouest et du nord ; une rangée ou une couche
/// identique à celle du dessous tient en une décision.
fn code_box<C: Coder>(c: &mut C, m: &mut Model, vox: &mut [u16], pal: &Palette) {
    let h = vox.len() / LAYER;
    let air = pal.air;
    let mut row_same = vec![false; h * 16];
    let mut layer_same = vec![false; h];
    for y in 0..h {
        if c.bad() {
            return;
        }
        // Toute la couche comme celle du dessous ?
        let i0 = y * LAYER;
        let same = if y > 0 {
            vox[i0..i0 + LAYER] == vox[i0 - LAYER..i0]
        } else {
            air != OUT && vox[..LAYER].iter().all(|&v| v == air)
        };
        if y > 0 || air != OUT {
            let k = u64::from(y > 0 && layer_same[y - 1]) | u64::from(y > 1 && layer_same[y - 2]) << 1;
            let same = m.code(c, &[k | 1 << 44, 2 << 44], S_LAYER, same);
            layer_same[y] = same;
            if same {
                if y > 0 {
                    vox.copy_within(i0 - LAYER..i0, i0);
                } else {
                    vox[..LAYER].fill(air);
                }
                row_same[y * 16..y * 16 + 16].fill(true);
                continue;
            }
        }
        for z in 0..16usize {
            let r = y * 16 + z;
            let i = r * 16;
            // Toute la rangée comme celle du dessous ?
            if y > 0 || air != OUT {
                let same = if y > 0 {
                    vox[i..i + 16] == vox[i - LAYER..i - LAYER + 16]
                } else {
                    vox[i..i + 16].iter().all(|&v| v == air)
                };
                let prev = z > 0 && row_same[r - 1];
                let below = y > 0 && row_same[r - 16];
                let below2 = y > 1 && row_same[r - 32];
                let (b0, flat) = if y > 0 {
                    let row = &vox[i - LAYER..i - LAYER + 16];
                    (row[0], row.iter().all(|&v| v == row[0]))
                } else {
                    (air, true)
                };
                let k = u64::from(prev) | u64::from(below) << 1 | u64::from(below2) << 2 | u64::from(flat) << 3;
                let same = m.code(c, &[k | 3 << 44, k | u64::from(b0) << 8 | 4 << 44], S_ROW, same);
                row_same[r] = same;
                if same {
                    if y > 0 {
                        vox.copy_within(i - LAYER..i - LAYER + 16, i);
                    } else {
                        vox[i..i + 16].fill(air);
                    }
                    continue;
                }
            }
            for x in 0..16usize {
                let i = i + x;
                let v = vox[i];
                let b = if y > 0 { vox[i - LAYER] } else { air };
                let w = if x > 0 { vox[i - 1] } else { OUT };
                let n = if z > 0 { vox[i - 16] } else { OUT };
                let bw = if x == 0 {
                    OUT
                } else if y > 0 {
                    vox[i - LAYER - 1]
                } else {
                    air
                };
                let bn = if z == 0 {
                    OUT
                } else if y > 0 {
                    vox[i - LAYER - 16]
                } else {
                    air
                };
                let nw = if x > 0 && z > 0 { vox[i - 17] } else { OUT };
                // Tous les voisins pareils : une seule probabilité, sans mélange.
                let flat = b != OUT && b == w && b == n && b == bw && b == bn && b == nw;
                if flat && m.code_direct(c, b as usize, v == b) {
                    vox[i] = b;
                    continue;
                }
                let bb = if y > 1 { vox[i - 2 * LAYER] } else { air };
                let be = if x == 15 {
                    OUT
                } else if y > 0 {
                    vox[i - LAYER + 1]
                } else {
                    air
                };
                let bs = if z == 15 {
                    OUT
                } else if y > 0 {
                    vox[i - LAYER + 16]
                } else {
                    air
                };
                let (b6, w6, n6) = (u64::from(b), u64::from(w), u64::from(n));
                let eq = u64::from(w == bw)
                    | u64::from(n == bn) << 1
                    | u64::from(b == w) << 2
                    | u64::from(b == n) << 3
                    | u64::from(w == n) << 4
                    | u64::from(nw == w) << 5
                    | u64::from(bb == b) << 6
                    | u64::from(be == b) << 7
                    | u64::from(bs == b) << 8;
                let c3 = b6 | w6 << 16 | n6 << 32;
                let ctx = |t: u64| [b6 | t << 58, c3 ^ (t << 58), c3 ^ (eq << 48) ^ (t << 58), eq | 1 << 20 | t << 58];
                let mut got = None;
                if b != OUT && !flat && m.code(c, &ctx(1), S_BELOW, v == b) {
                    got = Some(b);
                }
                if got.is_none() && w != OUT && w != b && m.code(c, &ctx(2), S_WEST, v == w) {
                    got = Some(w);
                }
                if got.is_none() && n != OUT && n != b && n != w && m.code(c, &ctx(3), S_NORTH, v == n) {
                    got = Some(n);
                }
                vox[i] = match got {
                    Some(v) => v,
                    None => {
                        let k = [b6 | 4 << 58, c3 ^ (4 << 58), (w6 | n6 << 16) | 5 << 58, 6 << 58, (b6 | u64::from(bb) << 16) | 7 << 58];
                        m.number(c, &k, S_BLOCK, pal.bits, u32::from(v)) as u16
                    }
                };
            }
        }
    }
}

const KIND_AIR: u32 = 0;
const KIND_BOX: u32 = 1;
const KIND_RAW: u32 = 2;

/// Ce qu'on sait d'un chunk avant de l'écrire.
enum Plan {
    Air(usize),
    Box(Parsed),
    Raw,
}

fn plan(raw: &[u8]) -> Plan {
    match parse(raw) {
        Some(p) if runs_of(p.layers, p.lo, &p.vox) == raw => {
            if p.vox.is_empty() {
                Plan::Air(p.layers)
            } else {
                Plan::Box(p)
            }
        }
        _ => Plan::Raw,
    }
}

/// Les blocs différents des chunks qu'on écrira par leurs blocs.
fn chunk_ids(plans: &[Plan], ids: &mut Vec<u16>) {
    let mut seen = vec![false; 65_536];
    for p in plans {
        if let Plan::Box(p) = p {
            for &v in &p.vox {
                if !seen[v as usize] {
                    seen[v as usize] = true;
                    ids.push(v);
                }
            }
        }
    }
}

/// Code (ou lit) une liste de chunks (x, z, plages). `have` : celle à écrire ; `room` :
/// octets de plages permis à la lecture. Rend la liste lue.
fn code_chunks<C: Coder>(
    c: &mut C,
    m: &mut Model,
    pal: &Palette,
    have: Option<(&[(i32, i32, Vec<u8>)], Vec<Plan>)>,
    room: &mut u64,
) -> Option<Vec<(i32, i32, Vec<u8>)>> {
    let (list, mut plans) = match have {
        Some((l, p)) => (Some(l), p),
        None => (None, Vec::new()),
    };
    let count = m.gamma(c, 2, S_MISC, list.map_or(0, |l| l.len() as u64));
    // Chaque chunk prend au moins 4 octets de plages.
    if count > *room {
        return None;
    }
    let mut out: Vec<(i32, i32, Vec<u8>)> = Vec::new();
    let (mut px, mut pz) = (0i32, 0i32);
    let (mut last_kind, mut last_lo, mut last_h) = (0u64, 0u64, 0u64);
    let mut fast = Fast { prev: 0 };
    let zig = |v: i32| ((v << 1) ^ (v >> 31)) as u32 as u64;
    let unzig = |v: u64| ((v >> 1) as i32) ^ -((v & 1) as i32);
    for k in 0..count as usize {
        // Place : le plus souvent le chunk suivant de la même colonne.
        let (x, z) = list.map_or((0, 0), |l| (l[k].0, l[k].1));
        let next = m.code(c, &[1 << 40], S_HEAD, list.is_some() && x == px && z == pz.wrapping_add(1) && k > 0);
        let (x, z) = if next {
            (px, pz.wrapping_add(1))
        } else {
            let dx = m.gamma(c, 3, S_HEAD, zig(x.wrapping_sub(px)));
            let dz = m.gamma(c, 4, S_HEAD, zig(z.wrapping_sub(pz)));
            if dx > u64::from(u32::MAX) || dz > u64::from(u32::MAX) {
                return None;
            }
            (px.wrapping_add(unzig(dx)), pz.wrapping_add(unzig(dz)))
        };
        (px, pz) = (x, z);
        // Sorte : que de l'air, des blocs, ou des plages telles quelles. Un chunk de blocs
        // qui ne tient plus dans le budget part tel quel.
        let mut p = if list.is_some() {
            std::mem::replace(&mut plans[k], Plan::Raw)
        } else {
            Plan::Raw
        };
        if let Plan::Box(b) = &p {
            if m.left < worst(b.vox.len(), pal.bits) + 256 {
                p = Plan::Raw;
            }
        }
        let kind = match &p {
            Plan::Air(_) => KIND_AIR,
            Plan::Box(_) => KIND_BOX,
            Plan::Raw => KIND_RAW,
        };
        let kind = m.number(c, &[last_kind | 2 << 40, 3 << 40], S_HEAD, 2, kind);
        last_kind = u64::from(kind);
        let raw = match kind {
            KIND_AIR | KIND_BOX => {
                let layers = match &p {
                    Plan::Air(l) => *l,
                    Plan::Box(b) => b.layers,
                    Plan::Raw => 0,
                };
                let full = m.code(c, &[4 << 40], S_HEAD, layers == LAYERS_MAX);
                let layers = if full {
                    LAYERS_MAX
                } else {
                    let l = m.gamma(c, 5, S_HEAD, layers as u64);
                    if l == 0 || l >= LAYERS_MAX as u64 {
                        return None;
                    }
                    l as usize
                };
                if kind == KIND_AIR {
                    runs_of(layers, 0, &[])
                } else {
                    let (lo, h) = match &p {
                        Plan::Box(b) => (b.lo as u64, (b.vox.len() / LAYER) as u64),
                        _ => (0, 0),
                    };
                    let lo = u64::from(m.number(c, &[(last_lo >> 2) | 5 << 40, 6 << 40], S_HEAD, 10, lo as u32));
                    let h = m.gamma(c, 6 | (last_h.min(255) << 8), S_HEAD, h.wrapping_sub(1)).wrapping_add(1);
                    if h == 0 || lo + h > layers as u64 {
                        return None;
                    }
                    (last_lo, last_h) = (lo, h);
                    let n = h as usize * LAYER;
                    if m.left < worst(n, pal.bits) {
                        return None;
                    }
                    let mut vox = match p {
                        Plan::Box(b) => b.vox.iter().map(|&v| pal.rank[v as usize]).collect(),
                        _ => vec![0u16; n],
                    };
                    code_box(c, m, &mut vox, pal);
                    for v in vox.iter_mut() {
                        *v = *pal.ids.get(*v as usize)?;
                    }
                    runs_of(layers, lo as usize, &vox)
                }
            }
            KIND_RAW => {
                let bytes = list.map(|l| l[k].2.as_slice());
                let n = m.gamma(c, 7, S_HEAD, bytes.map_or(0, |b| b.len() as u64));
                if n > *room {
                    return None;
                }
                let mut raw = Vec::with_capacity((n as usize).min(RESERVE));
                for i in 0..n as usize {
                    raw.push(fast.byte(c, m, bytes.map_or(0, |b| b[i])));
                    if c.bad() {
                        return None;
                    }
                }
                raw
            }
            _ => return None,
        };
        if raw.len() as u64 > *room || m.dead || c.bad() {
            return None;
        }
        *room -= raw.len() as u64;
        if list.is_none() {
            out.push((x, z, raw));
        }
    }
    Some(out)
}

// ───────────────────────────── blocs modifiés ─────────────────────────────

/// Les enregistrements de 14 octets (chunk x, chunk z, rang dans le chunk, bloc), triés
/// comme le fait `package` (par leurs octets) et sans double : on peut les écrire par
/// chunk et par rang, et les retrouver en les retriant.
fn edits_sorted(edits: &[u8]) -> bool {
    edits.len() % 14 == 0 && edits.chunks_exact(14).zip(edits.chunks_exact(14).skip(1)).all(|(a, b)| a < b)
}

fn edit_ids(edits: &[u8], ids: &mut Vec<u16>) {
    for r in edits.chunks_exact(14) {
        ids.push(u16::from_le_bytes([r[12], r[13]]));
    }
}

fn code_edits<C: Coder>(c: &mut C, m: &mut Model, pal: &Palette, have: Option<&[u8]>, room: &mut u64) -> Option<Vec<u8>> {
    // Tels quels s'ils ne sont pas triés, ou si le budget ne suffit pas.
    let n_have = have.map_or(0, |e| e.len() as u64 / 14);
    let neat = have.is_some_and(|e| edits_sorted(e) && m.left > n_have * 200 + 1024);
    let neat = m.code(c, &[8 << 40], S_MISC, neat);
    if !neat {
        let n = m.gamma(c, 8, S_MISC, have.map_or(0, |e| e.len() as u64));
        if n > *room {
            return None;
        }
        *room -= n;
        let mut fast = Fast { prev: 0 };
        let mut out = Vec::with_capacity((n as usize).min(RESERVE));
        for i in 0..n as usize {
            out.push(fast.byte(c, m, have.map_or(0, |e| e[i])));
            if c.bad() {
                return None;
            }
        }
        return Some(out);
    }
    // Par chunk (les enregistrements d'un même chunk se suivent), puis par rang croissant.
    let mut groups: Vec<([u8; 8], Vec<(u32, u16)>)> = Vec::new();
    if let Some(e) = have {
        for r in e.chunks_exact(14) {
            let key: [u8; 8] = r[..8].try_into().ok()?;
            let rec = (
                u32::from_le_bytes([r[8], r[9], r[10], r[11]]),
                u16::from_le_bytes([r[12], r[13]]),
            );
            match groups.last_mut() {
                Some((k, v)) if *k == key => v.push(rec),
                _ => groups.push((key, vec![rec])),
            }
        }
        for g in groups.iter_mut() {
            g.1.sort_unstable();
        }
    }
    let count = m.gamma(c, 9, S_MISC, groups.len() as u64);
    if count > *room / 14 {
        return None;
    }
    let zig = |v: i32| ((v << 1) ^ (v >> 31)) as u32 as u64;
    let unzig = |v: u64| ((v >> 1) as i32) ^ -((v & 1) as i32);
    let mut out: Vec<u8> = Vec::new();
    let (mut px, mut pz) = (0i32, 0i32);
    let mut seen: std::collections::HashMap<u32, u16> = std::collections::HashMap::new();
    for g in 0..count as usize {
        let (x, z, recs) = match groups.get(g) {
            Some((k, v)) => (
                i32::from_le_bytes([k[0], k[1], k[2], k[3]]),
                i32::from_le_bytes([k[4], k[5], k[6], k[7]]),
                v.as_slice(),
            ),
            None => (0, 0, &[][..]),
        };
        let dx = m.gamma(c, 10, S_EDIT_POS, zig(x.wrapping_sub(px)));
        let dz = m.gamma(c, 11, S_EDIT_POS, zig(z.wrapping_sub(pz)));
        if dx > u64::from(u32::MAX) || dz > u64::from(u32::MAX) {
            return None;
        }
        let (x, z) = (px.wrapping_add(unzig(dx)), pz.wrapping_add(unzig(dz)));
        (px, pz) = (x, z);
        let n = m.gamma(c, 12, S_EDIT_POS, recs.len() as u64 - u64::from(have.is_some()));
        let n = n + 1;
        if n > *room / 14 {
            return None;
        }
        *room -= n * 14;
        seen.clear();
        let start = out.len();
        let (mut prev, mut prev_id, mut gap, mut gap2) = (0u32, OUT, 0u64, 0u64);
        for k in 0..n as usize {
            let (idx, id) = recs.get(k).copied().unwrap_or((0, 0));
            // Rang : l'écart avec celui d'avant, sachant les deux écarts d'avant.
            let ctx = 13 | gap.min(255) << 8 | gap2.min(15) << 16 | u64::from(k == 0) << 20;
            let d = m.gamma(c, ctx, S_EDIT_POS, u64::from(idx.wrapping_sub(prev)));
            if d > u64::from(u32::MAX) {
                return None;
            }
            let idx = prev.wrapping_add(d as u32);
            (gap2, gap) = (gap, d);
            // Bloc : sachant celui d'avant, et les blocs modifiés dessous, à l'ouest, au nord.
            let near = |d: u32| idx.checked_sub(d).and_then(|i| seen.get(&i)).copied().unwrap_or(OUT);
            let (b, w, no) = (near(LAYER as u32), near(1), near(16));
            let (p6, b6, w6, n6) = (u64::from(prev_id), u64::from(b), u64::from(w), u64::from(no));
            let key = [
                p6 | 1 << 58,
                (b6 | w6 << 16 | n6 << 32) ^ (2 << 58),
                (p6 | b6 << 16 | d.min(255) << 32) ^ (3 << 58),
                4 << 58,
            ];
            let rank = m.number(c, &key, S_EDIT_ID, pal.bits, u32::from(pal.rank[id as usize]));
            let id = *pal.ids.get(rank as usize)?;
            seen.insert(idx, rank as u16);
            (prev, prev_id) = (idx, rank as u16);
            out.extend_from_slice(&x.to_le_bytes());
            out.extend_from_slice(&z.to_le_bytes());
            out.extend_from_slice(&idx.to_le_bytes());
            out.extend_from_slice(&id.to_le_bytes());
        }
        if m.dead || c.bad() {
            return None;
        }
        // L'ordre de la carte : par octets.
        let mut recs: Vec<[u8; 14]> = out[start..]
            .chunks_exact(14)
            .map(|r| r.try_into().expect("14 octets"))
            .collect();
        recs.sort_unstable();
        out.truncate(start);
        for r in recs {
            out.extend_from_slice(&r);
        }
    }
    Some(out)
}

// ───────────────────────────── cartes ─────────────────────────────

fn text<C: Coder>(c: &mut C, m: &mut Model, have: Option<&[u8]>, tag: u64, room: &mut u64) -> Option<Vec<u8>> {
    let n = m.gamma(c, tag, S_MISC, have.map_or(0, |b| b.len() as u64));
    if n > *room {
        return None;
    }
    *room -= n;
    // Le texte appris coûte 8 décisions par octet : sans budget, tel quel.
    let learn = m.code(c, &[9 << 40], S_MISC, m.left > n * 8 + 1024);
    let mut out = Vec::with_capacity((n as usize).min(RESERVE));
    let (mut t, mut f) = (Text::default(), Fast { prev: 0 });
    for i in 0..n as usize {
        let v = have.map_or(0, |b| b[i]);
        out.push(if learn { t.byte(c, m, v) } else { f.byte(c, m, v) });
        if c.bad() {
            return None;
        }
    }
    (!m.dead).then_some(out)
}

/// Code (ou lit) une carte entière. `have` : celle à écrire.
fn code_map<C: Coder>(c: &mut C, m: &mut Model, have: Option<&MapPackage>, room: &mut u64) -> Option<MapPackage> {
    let seed = m.plain(c, 32, have.map_or(0, |p| u64::from(p.seed))) as u32;
    let generator = text(c, m, have.map(|p| p.generator.as_bytes()), 20, room)?;
    let fps_bytes = have.map(|p| crate::game::encode(&p.fps));
    let fps = text(c, m, fps_bytes.as_deref(), 21, room)?;
    // Lignes : bout à bout, une fin de ligne après chacune.
    let lines_bytes = have.map(|p| {
        let mut b = Vec::new();
        for l in &p.torches {
            b.extend_from_slice(l.as_bytes());
            b.push(b'\n');
        }
        b
    });
    let n_lines = m.gamma(c, 22, S_MISC, have.map_or(0, |p| p.torches.len() as u64));
    let lines = text(c, m, lines_bytes.as_deref(), 23, room)?;
    // Blocs de la carte.
    let plans: Option<Vec<Plan>> = have.map(|p| p.chunks.iter().map(|c| plan(&c.2)).collect());
    let ids = have.map(|p| {
        let mut ids = vec![0u16];
        chunk_ids(plans.as_deref().unwrap_or(&[]), &mut ids);
        if edits_sorted(&p.edits) {
            edit_ids(&p.edits, &mut ids);
        }
        ids
    });
    let pal = Palette::code(c, m, ids)?;
    let edits = code_edits(c, m, &pal, have.map(|p| p.edits.as_slice()), room)?;
    let chunks = code_chunks(c, m, &pal, have.map(|p| (p.chunks.as_slice(), plans.unwrap_or_default())), room)?;
    if have.is_some() {
        return None;
    }
    let torches: Vec<String> = if n_lines == 0 && lines.is_empty() {
        Vec::new()
    } else {
        let text = String::from_utf8(lines).ok()?;
        let text = text.strip_suffix('\n')?;
        text.split('\n').map(str::to_string).collect()
    };
    if torches.len() as u64 != n_lines {
        return None;
    }
    Some(MapPackage {
        seed,
        generator: String::from_utf8(generator).ok()?,
        edits,
        chunks,
        torches,
        fps: crate::game::decode::<FpsMap>(&fps)?,
    })
}

fn varint(mut v: u64, out: &mut Vec<u8>) {
    while v >= 0x80 {
        out.push(v as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(b: &[u8], at: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let x = *b.get(*at)?;
        *at += 1;
        v |= u64::from(x & 0x7f) << shift;
        if x & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Taille de la table de probabilités : petite pour une petite carte (rien à remplir).
fn table_bits(len: usize) -> u32 {
    match len {
        0..=65_535 => 16,
        65_536..=1_048_575 => 20,
        _ => 22,
    }
}

/// Table des fichiers de chunks : plus petite que celle des cartes envoyées. Un fichier se
/// relit à chaque ouverture du monde, et une petite table tient dans la mémoire rapide du
/// processeur : deux fois plus vite relu (0,15 s au lieu de 0,3 s pour les plus grandes
/// cartes mesurées), pour un fichier un dixième plus gros.
const FILE_BITS: u32 = 18;

const FORMAT_PLAIN: u8 = 0;
const FORMAT_MAP: u8 = 1;

/// Octets quelconques, vite et sans structure : ce qui reste quand une carte ne se laisse
/// pas écrire par ses blocs.
fn pack_plain(magic: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
    let mut out = magic.to_vec();
    out.push(FORMAT_PLAIN);
    varint(bytes.len() as u64, &mut out);
    let mut m = Model::new(8, 255, 0);
    let mut e = Enc::new(out);
    let mut f = Fast { prev: 0 };
    for &b in bytes {
        f.byte(&mut e, &mut m, b);
    }
    e.finish()
}

fn unpack_plain(body: &[u8], len: usize) -> Option<Vec<u8>> {
    let mut m = Model::new(8, 255, 0);
    let mut d = Dec::new(body);
    let mut f = Fast { prev: 0 };
    let mut out = Vec::with_capacity(len.min(RESERVE));
    for _ in 0..len {
        out.push(f.byte(&mut d, &mut m, 0));
        if d.bad() {
            return None;
        }
    }
    d.exact().then_some(out)
}

/// Ces octets sont-ils une carte écrite par `pack_map` ?
pub fn is_packed(bytes: &[u8]) -> bool {
    bytes.starts_with(MAP_PACKED)
}

/// Une carte (les octets de `MapPackage::to_bytes`) en écriture compacte. `unpack_map` en
/// rend les octets exacts : c'est vérifié ici, et une carte qui ne se retrouverait pas est
/// écrite sans structure.
pub fn pack_map(bytes: &[u8]) -> Vec<u8> {
    let neat = || -> Option<Vec<u8>> {
        let p: MapPackage = crate::game::decode(bytes)?;
        if p.to_bytes() != bytes || p.torches.iter().any(|l| l.contains('\n')) {
            return None;
        }
        let mut out = MAP_PACKED.to_vec();
        out.push(FORMAT_MAP);
        varint(bytes.len() as u64, &mut out);
        let mut m = Model::new(table_bits(bytes.len()), 255, DECISIONS_MAX);
        let mut e = Enc::new(out);
        let mut room = bytes.len() as u64;
        // (En écriture, `code_map` ne rend rien : seul le flux compte.)
        let _ = code_map(&mut e, &mut m, Some(&p), &mut room);
        if m.dead {
            return None;
        }
        let out = e.finish();
        (unpack_map(&out, bytes.len() as u64).as_deref() == Some(bytes)).then_some(out)
    };
    neat().unwrap_or_else(|| pack_plain(MAP_PACKED, bytes))
}

/// Les octets d'origine d'une carte écrite par `pack_map`, s'ils font `max` octets au plus.
/// `None` : ce n'en est pas une, ou elle est fausse.
pub fn unpack_map(packed: &[u8], max: u64) -> Option<Vec<u8>> {
    let body = packed.strip_prefix(MAP_PACKED)?;
    let format = *body.first()?;
    let mut at = 1;
    let len = read_varint(body, &mut at)?;
    if len > max {
        return None;
    }
    let body = &body[at..];
    match format {
        FORMAT_PLAIN => unpack_plain(body, len as usize),
        FORMAT_MAP => {
            let mut m = Model::new(table_bits(len as usize), 255, DECISIONS_MAX);
            let mut d = Dec::new(body);
            let mut room = len;
            let p = code_map(&mut d, &mut m, None, &mut room)?;
            if m.dead || !d.exact() {
                return None;
            }
            let bytes = p.to_bytes();
            (bytes.len() as u64 == len).then_some(bytes)
        }
        _ => None,
    }
}

/// Les octets d'origine d'une carte reçue, écrite en compact ou non (alors rendus tels
/// quels), s'ils font `max` octets au plus.
pub fn canonical(bytes: Vec<u8>, max: u64) -> Option<Vec<u8>> {
    if is_packed(&bytes) {
        unpack_map(&bytes, max)
    } else {
        (bytes.len() as u64 <= max).then_some(bytes)
    }
}

/// Signature de la carte que portent ces octets, écrits en compact ou non.
pub fn signature_of(bytes: &[u8], max: u64) -> Option<[u8; 32]> {
    if is_packed(bytes) {
        unpack_map(bytes, max).map(|b| crate::game::signature(&b))
    } else {
        (bytes.len() as u64 <= max).then(|| crate::game::signature(bytes))
    }
}

// ───────────────────────────── fichier de chunks ─────────────────────────────

fn fnv(chunks: &[(i32, i32, Vec<u8>)]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    let mut eat = |b: &[u8]| {
        for &x in b {
            h = (h ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
        }
    };
    for (x, z, d) in chunks {
        eat(&x.to_le_bytes());
        eat(&z.to_le_bytes());
        eat(&(d.len() as u32).to_le_bytes());
        eat(d);
    }
    h
}

/// Les chunks importés d'un monde (x, z, plages) en écriture compacte, pour `chunks.bin`.
/// `None` : ils ne se retrouveraient pas à l'identique (à garder à l'ancien format).
pub fn pack_chunks(chunks: &[(i32, i32, Vec<u8>)]) -> Option<Vec<u8>> {
    let total: u64 = chunks.iter().map(|c| c.2.len() as u64 + 12).sum();
    let mut out = CHUNKS_PACKED.to_vec();
    varint(total, &mut out);
    out.extend_from_slice(&fnv(chunks).to_le_bytes());
    let plans: Vec<Plan> = chunks.iter().map(|c| plan(&c.2)).collect();
    let mut ids = vec![0u16];
    chunk_ids(&plans, &mut ids);
    let mut m = Model::new(table_bits(total as usize).min(FILE_BITS), 255, DECISIONS_MAX);
    let mut e = Enc::new(out);
    let pal = Palette::code(&mut e, &mut m, Some(ids))?;
    let mut room = total;
    code_chunks(&mut e, &mut m, &pal, Some((chunks, plans)), &mut room)?;
    let out = e.finish();
    (unpack_chunks(&out, total).as_deref() == Some(chunks)).then_some(out)
}

/// Les chunks d'un fichier écrit par `pack_chunks`, s'ils font `max` octets au plus (plages
/// et 12 octets par chunk). `None` : fichier d'un autre format, abîmé ou faux.
pub fn unpack_chunks(packed: &[u8], max: u64) -> Option<Vec<(i32, i32, Vec<u8>)>> {
    let body = packed.strip_prefix(CHUNKS_PACKED)?;
    let mut at = 0;
    let total = read_varint(body, &mut at)?;
    if total > max {
        return None;
    }
    let sum = u64::from_le_bytes(body.get(at..at + 8)?.try_into().ok()?);
    let mut m = Model::new(table_bits(total as usize).min(FILE_BITS), 255, DECISIONS_MAX);
    let mut d = Dec::new(&body[at + 8..]);
    let pal = Palette::code(&mut d, &mut m, None)?;
    let mut room = total;
    let chunks = code_chunks(&mut d, &mut m, &pal, None, &mut room)?;
    let size: u64 = chunks.iter().map(|c| c.2.len() as u64 + 12).sum();
    (!m.dead && d.exact() && size == total && fnv(&chunks) == sum).then_some(chunks)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Un chunk de `layers` couches rempli par `f(x, y, z)`, en plages.
    fn chunk(layers: usize, f: impl Fn(usize, usize, usize) -> u16) -> Vec<u8> {
        let mut v = Vec::with_capacity(layers * LAYER);
        for y in 0..layers {
            for z in 0..16 {
                for x in 0..16 {
                    v.push(f(x, y, z));
                }
            }
        }
        runs_of(layers, 0, &v)
    }

    fn sample() -> MapPackage {
        let ground = |x: usize, y: usize, z: usize| -> u16 {
            match y {
                0 => 7,
                1..=60 => 1,
                61..=63 => 3,
                64 if (x + z) % 5 == 0 => 31,
                65..=70 if x == 4 && (2..9).contains(&z) => 45,
                _ => 0,
            }
        };
        let mut chunks = Vec::new();
        for x in -2..3 {
            for z in -2..3 {
                let data = if (x + z) % 3 == 0 {
                    chunk(512, |_, _, _| 0)
                } else {
                    chunk(512, |a, y, b| ground(a + x as usize % 3, y, b + z as usize % 2))
                };
                chunks.push((x, z, data));
            }
        }
        let mut edits: Vec<[u8; 14]> = Vec::new();
        for k in 0..300u32 {
            let mut r = [0u8; 14];
            r[..4].copy_from_slice(&((k % 3) as i32 - 1).to_le_bytes());
            r[4..8].copy_from_slice(&((k % 2) as i32).to_le_bytes());
            r[8..12].copy_from_slice(&(70 * 256 + k * 7 % 4096).to_le_bytes());
            r[12..].copy_from_slice(&(if k % 4 == 0 { 0u16 } else { 20 + (k % 3) as u16 }).to_le_bytes());
            edits.push(r);
        }
        edits.sort_unstable();
        edits.dedup();
        let mut torches: Vec<String> = (0..40)
            .map(|k| format!("tete,{},{},{},{},31a7973f25cbbb078f595c04349fc541ac1df9a44b8c1a16c528581aa4170", k * 3 - 20, 64 + k % 5, 7 - k, k % 16))
            .collect();
        torches.push("heure,13.5".into());
        torches.sort();
        MapPackage {
            seed: 0xdead_beef,
            generator: "void".into(),
            edits: edits.concat(),
            chunks,
            torches,
            fps: FpsMap::default(),
        }
    }

    /// Une carte écrite en compact se retrouve à l'octet près (sa signature ne change pas),
    /// et elle est bien plus petite.
    #[test]
    fn a_packed_map_comes_back_byte_for_byte_and_is_much_smaller() {
        let p = sample();
        let bytes = p.to_bytes();
        let packed = pack_map(&bytes);
        assert!(is_packed(&packed));
        assert_eq!(packed[4], FORMAT_MAP, "écrite par ses blocs");
        assert_eq!(unpack_map(&packed, crate::proto::MAP_MAX).as_deref(), Some(&bytes[..]));
        assert_eq!(signature_of(&packed, crate::proto::MAP_MAX), Some(p.signature()));
        assert_eq!(signature_of(&bytes, crate::proto::MAP_MAX), Some(p.signature()));
        assert_eq!(canonical(packed.clone(), crate::proto::MAP_MAX), Some(bytes.clone()));
        assert_eq!(canonical(bytes.clone(), crate::proto::MAP_MAX), Some(bytes.clone()));
        assert!(packed.len() * 10 < bytes.len(), "{} octets pour {}", packed.len(), bytes.len());
        // Toujours les mêmes octets : deux machines qui écrivent la même carte ont le même
        // fichier (et la même empreinte pour la partager).
        assert_eq!(pack_map(&bytes), packed);
        // Une carte vide, et une carte sans chunks.
        for p in [MapPackage::default(), MapPackage { chunks: Vec::new(), ..sample() }] {
            let b = p.to_bytes();
            assert_eq!(unpack_map(&pack_map(&b), crate::proto::MAP_MAX), Some(b));
        }
    }

    /// Ce qui n'a pas la forme attendue passe quand même, à l'identique : des plages qu'on
    /// n'écrirait pas pareil, un vieux chunk de 256 de haut, des blocs modifiés pas triés,
    /// des octets qui ne sont pas une carte.
    #[test]
    fn odd_maps_still_come_back_exactly() {
        let mut p = sample();
        // Plages coupées en deux (pas les plus longues).
        p.chunks[1].2 = [7u16, 100, 7, 156, 0, 65_535, 0, 65_281]
            .chunks(2)
            .flat_map(|r| [r[0].to_le_bytes(), r[1].to_le_bytes()].concat())
            .collect();
        // Ancien chunk de 256 couches.
        p.chunks[2].2 = chunk(256, |x, y, _| if y < 10 { 1 } else { (x == 3 && y == 10) as u16 * 50 });
        // N'importe quoi.
        p.chunks[3].2 = vec![1, 2, 3, 4, 5];
        p.torches.push("ligne\tavec é et 🙂".into());
        let bytes = p.to_bytes();
        let packed = pack_map(&bytes);
        assert_eq!(packed[4], FORMAT_MAP);
        assert_eq!(unpack_map(&packed, crate::proto::MAP_MAX), Some(bytes));
        // Blocs modifiés dans le désordre : gardés dans leur ordre.
        let mut q = sample();
        q.edits.rotate_left(14 * 5);
        let bytes = q.to_bytes();
        assert_eq!(unpack_map(&pack_map(&bytes), crate::proto::MAP_MAX), Some(bytes));
        // Une ligne avec une fin de ligne, ou des octets quelconques : sans structure.
        let mut r = sample();
        r.torches.push("deux\nlignes".into());
        for bytes in [r.to_bytes(), b"pas une carte du tout".to_vec(), Vec::new()] {
            let packed = pack_map(&bytes);
            assert_eq!(packed[4], FORMAT_PLAIN);
            assert_eq!(unpack_map(&packed, crate::proto::MAP_MAX), Some(bytes));
        }
    }

    /// Une carte compacte abîmée, tronquée, rallongée ou qui annonce trop gros est refusée,
    /// sans rien réserver de grand ni calculer longtemps.
    #[test]
    fn a_damaged_or_hostile_packed_map_is_refused() {
        let bytes = sample().to_bytes();
        let packed = pack_map(&bytes);
        assert!(unpack_map(&packed, bytes.len() as u64 - 1).is_none(), "plus gros que permis");
        assert!(unpack_map(&packed[..packed.len() - 1], crate::proto::MAP_MAX).is_none());
        let mut long = packed.clone();
        long.push(0);
        assert!(unpack_map(&long, crate::proto::MAP_MAX).is_none());
        // Chaque octet abîmé à son tour : jamais les octets d'origine, jamais de panique.
        for i in (5..packed.len() - 4).step_by(7) {
            let mut bad = packed.clone();
            bad[i] ^= 0x55;
            assert_ne!(unpack_map(&bad, crate::proto::MAP_MAX), Some(bytes.clone()), "octet {i}");
        }
        assert!(unpack_map(b"MCP1", crate::proto::MAP_MAX).is_none());
        assert!(unpack_map(b"MCP1\x09\x00", crate::proto::MAP_MAX).is_none(), "format inconnu");
        assert!(unpack_map(b"autre chose", crate::proto::MAP_MAX).is_none());
        // Une taille annoncée immense : refusée avant tout calcul.
        let mut huge = MAP_PACKED.to_vec();
        huge.push(FORMAT_MAP);
        varint(u64::MAX / 2, &mut huge);
        huge.extend_from_slice(&[0; 64]);
        assert!(unpack_map(&huge, crate::proto::MAP_MAX).is_none());
        // Des zéros après un en-tête juste : lus comme n'importe quoi, refusés vite.
        let mut zeros = MAP_PACKED.to_vec();
        zeros.push(FORMAT_MAP);
        varint(crate::proto::MAP_MAX, &mut zeros);
        zeros.extend_from_slice(&[0; 4096]);
        let t = std::time::Instant::now();
        assert!(unpack_map(&zeros, crate::proto::MAP_MAX).is_none());
        assert!(t.elapsed() < std::time::Duration::from_secs(20), "{:?}", t.elapsed());
    }

    /// Le fichier de chunks d'un monde : mêmes chunks au retour, somme vérifiée.
    #[test]
    fn a_chunk_file_comes_back_and_a_damaged_one_is_refused() {
        let p = sample();
        let total: u64 = p.chunks.iter().map(|c| c.2.len() as u64 + 12).sum();
        let packed = pack_chunks(&p.chunks).expect("écriture");
        assert!(packed.starts_with(CHUNKS_PACKED));
        assert_eq!(unpack_chunks(&packed, u64::MAX), Some(p.chunks.clone()));
        assert!((packed.len() as u64) * 10 < total, "{} pour {total}", packed.len());
        assert!(unpack_chunks(&packed, total - 1).is_none());
        for i in (4..packed.len() - 4).step_by(5) {
            let mut bad = packed.clone();
            bad[i] ^= 1;
            assert!(unpack_chunks(&bad, u64::MAX).is_none(), "octet {i}");
        }
        assert_eq!(unpack_chunks(&pack_chunks(&[]).unwrap(), u64::MAX), Some(Vec::new()));
        assert!(unpack_chunks(b"MLCH\0\0\0\0", u64::MAX).is_none());
    }

    /// Les plages écrites ici sont celles du monde (`Chunk::to_rle`) : les plus longues,
    /// coupées à 65 535.
    #[test]
    fn runs_are_the_longest_possible() {
        let air = runs_of(512, 0, &[]);
        assert_eq!(air, [0, 0, 255, 255, 0, 0, 255, 255, 0, 0, 2, 0]);
        let one = chunk(512, |x, y, z| (x == 1 && y == 2 && z == 3) as u16 * 9);
        let p = parse(&one).unwrap();
        assert_eq!((p.layers, p.lo, p.vox.len()), (512, 2, 256));
        assert_eq!(runs_of(p.layers, p.lo, &p.vox), one);
        assert!(parse(&[1, 0, 5, 0]).is_none(), "pas un nombre entier de couches");
    }

    /// Mesure sur de vraies cartes : `MINELIB_CARTES=<dossier de mondes> cargo test -p
    /// minelib-net --release vraies_cartes -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn vraies_cartes() {
        let Ok(root) = std::env::var("MINELIB_CARTES") else {
            return;
        };
        let mut dirs: Vec<_> = std::fs::read_dir(root).unwrap().flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let mut p = MapPackage::default();
            if let Ok(bin) = std::fs::read(dir.join("chunks.bin")) {
                let mut o = 8;
                while let Some(h) = bin.get(o..o + 12) {
                    let x = i32::from_le_bytes(h[0..4].try_into().unwrap());
                    let z = i32::from_le_bytes(h[4..8].try_into().unwrap());
                    let n = u32::from_le_bytes(h[8..12].try_into().unwrap()) as usize;
                    p.chunks.push((x, z, bin[o + 12..o + 12 + n].to_vec()));
                    o += 12 + n;
                }
                p.chunks.sort_by_key(|c| (c.0, c.1));
            }
            if let Ok(bin) = std::fs::read(dir.join("edits.bin")) {
                let mut recs: Vec<[u8; 14]> = bin[4.min(bin.len())..].chunks_exact(14).map(|r| r.try_into().unwrap()).collect();
                recs.sort_unstable();
                recs.dedup();
                p.edits = recs.concat();
            }
            for (file, prefix) in [("torches.txt", ""), ("tetes.txt", "tete,")] {
                for l in std::fs::read_to_string(dir.join(file)).unwrap_or_default().lines() {
                    if !l.trim().is_empty() {
                        p.torches.push(format!("{prefix}{}", l.trim()));
                    }
                }
            }
            p.torches.sort();
            p.torches.dedup();
            p.generator = "void".into();
            let bytes = p.to_bytes();
            let t = std::time::Instant::now();
            let packed = pack_map(&bytes);
            let wrote = t.elapsed();
            let t = std::time::Instant::now();
            let back = unpack_map(&packed, crate::proto::MAP_MAX);
            let read = t.elapsed();
            assert_eq!(back.as_deref(), Some(&bytes[..]));
            let t = std::time::Instant::now();
            let file = pack_chunks(&p.chunks).unwrap();
            let file_wrote = t.elapsed();
            let t = std::time::Instant::now();
            assert_eq!(unpack_chunks(&file, u64::MAX).as_ref(), Some(&p.chunks));
            let file_read = t.elapsed();
            println!(
                "{:28} carte {:>9} → {:>7} octets ({:5.1} fois ; format {}) écrite en {:>4} ms, relue en {:>4} ms ; chunks {} → {} (écrits {} ms, relus {} ms) ; {} blocs modifiés, {} lignes",
                dir.file_name().unwrap().to_string_lossy(),
                bytes.len(),
                packed.len(),
                bytes.len() as f64 / packed.len() as f64,
                packed[4],
                wrote.as_millis(),
                read.as_millis(),
                p.chunks.iter().map(|c| c.2.len() + 12).sum::<usize>(),
                file.len(),
                file_wrote.as_millis(),
                file_read.as_millis(),
                p.edits.len() / 14,
                p.torches.len(),
            );
        }
    }
}
