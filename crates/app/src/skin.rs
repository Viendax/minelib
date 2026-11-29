//! Skins des joueurs, au format des jeux de blocs (PNG de 64 × 64, ou l'ancien 64 × 32) :
//! chargement et vérification, pixels de chaque face du modèle, visage pour le bandeau des
//! joueurs, et aperçu en 3D pour l'interface.
//!
//! Un skin vient d'un fichier choisi par le joueur ; il est envoyé au relais, qui le donne
//! aux autres joueurs. Aucun skin n'est fourni avec le jeu (le modèle par défaut est dessiné
//! pour Minelib). (v348) Il part au format compact (`Skin::to_compact`) : seulement les
//! pixels dont le modèle se sert, par une palette, compressés. Le relais le garde tel quel.
//! Un format compact n° 2 (`Skin::to_compact2`) écrit les mêmes pixels avec le codeur des
//! cartes (`minelib_net::compact`) : environ un quart plus petit. Tous les jeux le lisent
//! depuis qu'il existe ; ils envoient encore le n° 1, que les jeux d'avant lisent aussi. Il
//! sert déjà aux têtes des cartes, gardées sur le disque découpées (la tête seule).

use std::sync::Arc;

use anyhow::{bail, Context, Result};

/// Taille maximale d'un fichier de skin accepté (et envoyé au relais).
pub const MAX_BYTES: usize = 24 * 1024;

/// Skin décodé : 64 × 64 pixels RGBA (un 64 × 32 est complété comme le font les jeux de
/// blocs : bras et jambe gauches copiés des droits).
#[derive(PartialEq)]
pub struct Skin {
    px: Vec<[u8; 4]>,
    /// Format récent (64 × 64) : calques du bras et de la jambe gauches, et du corps.
    wide: bool,
}

impl Skin {
    /// Lit et vérifie un PNG de skin.
    pub fn from_png(bytes: &[u8]) -> Result<Arc<Skin>> {
        if bytes.len() > MAX_BYTES {
            bail!(
                "fichier trop gros ({} Ko, 24 Ko au plus)",
                bytes.len() / 1024
            );
        }
        // Taille lue dans l'en-tête avant de décoder : un petit fichier qui annonce une
        // image immense ne fait pas réserver des gigaoctets.
        if bytes.len() < 24 || &bytes[12..16] != b"IHDR" {
            bail!("ce n'est pas une image PNG");
        }
        let hw = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
        let hh = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
        if hw != 64 || (hh != 64 && hh != 32) {
            bail!("un skin fait 64 × 64 (ou 64 × 32) pixels, celui-ci {hw} × {hh}");
        }
        let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
            .context("ce n'est pas une image PNG")?
            .to_rgba8();
        let (w, h) = img.dimensions();
        if w != 64 || (h != 64 && h != 32) {
            bail!("un skin fait 64 × 64 (ou 64 × 32) pixels, celui-ci {w} × {h}");
        }
        let mut px = vec![[0u8; 4]; 64 * 64];
        for y in 0..h {
            for x in 0..64 {
                px[(y * 64 + x) as usize] = img.get_pixel(x, y).0;
            }
        }
        let wide = h == 64;
        if !wide {
            copy_left_limbs(&mut px);
        }
        Ok(Arc::new(Skin { px, wide }))
    }

    /// (v348) Un skin reçu du relais : au format compact, ou en PNG (envoyé par un jeu d'avant
    /// la v348).
    pub fn from_bytes(bytes: &[u8]) -> Result<Arc<Skin>> {
        if bytes.starts_with(minelib_net::proto::SKIN_COMPACT) {
            Self::from_compact(bytes)
        } else if bytes.starts_with(minelib_net::proto::SKIN_COMPACT2) {
            Self::from_compact2(bytes)
        } else {
            Self::from_png(bytes)
        }
    }

    /// Au format compact n° 2 (`proto::SKIN_COMPACT2`) : les pixels dont le modèle se sert
    /// (`used`), ou ceux de la tête seule (`head_only` : une tête de carte ne montre rien
    /// d'autre), écrits par le codeur des cartes. Chaque pixel d'après ses voisins de
    /// gauche et du dessus ; une couleur nouvelle d'après celle du voisin. Rien n'est perdu
    /// de ce que le jeu dessine : un pixel est vide sous 128 d'opacité, plein au-dessus
    /// (`layer_color`, `face`, et le shader des reflets ne regardent rien d'autre).
    pub fn to_compact2(&self, head_only: bool) -> Vec<u8> {
        use minelib_net::compact::{Enc, Model};
        let mask = used2(self.wide, head_only);
        let mut out = minelib_net::proto::SKIN_COMPACT2.to_vec();
        out.push(self.wide as u8 | (head_only as u8) << 2);
        let mut px: Vec<u32> = self
            .px
            .iter()
            .map(|p| if p[3] >= 128 { rgb(*p) } else { EMPTY })
            .collect();
        let mut m = Model::new(COMPACT2_TABLE, COMPACT2_LIMIT, COMPACT2_BUDGET);
        let mut e = Enc::new(out);
        code_pixels(&mut e, &mut m, &mask, &mut px);
        e.finish()
    }

    /// Lit un skin compact n° 2 (voir `to_compact2`), en le vérifiant : un message faux ne
    /// fait rien réserver de grand ni calculer longtemps.
    fn from_compact2(bytes: &[u8]) -> Result<Arc<Skin>> {
        use minelib_net::compact::{Dec, Model};
        if bytes.len() > minelib_net::proto::SKIN_COMPACT_MAX {
            bail!("skin trop gros ({} Ko)", bytes.len() / 1024);
        }
        let Some(&flags) = bytes.get(4) else {
            bail!("skin incomplet");
        };
        if flags & !5 != 0 {
            bail!("skin d'un format inconnu");
        }
        let (wide, head_only) = (flags & 1 != 0, flags & 4 != 0);
        let mask = used2(wide, head_only);
        let mut colors = vec![EMPTY; 64 * 64];
        let mut m = Model::new(COMPACT2_TABLE, COMPACT2_LIMIT, COMPACT2_BUDGET);
        let mut d = Dec::new(&bytes[5..]);
        if !code_pixels(&mut d, &mut m, &mask, &mut colors) || m.dead() || !d.exact() {
            bail!("skin faux");
        }
        let mut px = vec![[0u8; 4]; 64 * 64];
        for (p, c) in px.iter_mut().zip(&colors) {
            if *c != EMPTY {
                *p = [(c >> 16) as u8, (c >> 8) as u8, *c as u8, 255];
            }
        }
        if !wide && !head_only {
            copy_left_limbs(&mut px);
        }
        Ok(Arc::new(Skin { px, wide }))
    }

    /// (v348) Au format compact (`proto::SKIN_COMPACT`) : les pixels dont le modèle se sert
    /// (`used`), ligne par ligne. Une palette de 255 couleurs au plus (avec leur opacité), et
    /// un octet par pixel (0 : transparent) ; au-delà de 255 couleurs, chaque pixel en RGBA.
    /// Le tout compressé (deflate). Rien n'est perdu de ce que le jeu dessine : la couleur
    /// d'un pixel tout à fait transparent, et les pixels dont le modèle ne se sert pas.
    pub fn to_compact(&self) -> Vec<u8> {
        use std::io::Write;
        let mask = used(self.wide);
        let mut palette: Vec<[u8; 4]> = Vec::new();
        let mut index: Vec<u8> = Vec::with_capacity(mask.len());
        let mut direct = false;
        for &(x, y) in mask {
            let p = self.at(x as u32, y as u32);
            if p[3] == 0 {
                index.push(0);
                continue;
            }
            let k = match palette.iter().position(|c| *c == p) {
                Some(k) => k,
                None if palette.len() < 255 => {
                    palette.push(p);
                    palette.len() - 1
                }
                None => {
                    direct = true;
                    break;
                }
            };
            index.push(k as u8 + 1);
        }
        let mut raw = Vec::with_capacity(mask.len() * if direct { 4 } else { 1 } + 1024);
        if direct {
            for &(x, y) in mask {
                let p = self.at(x as u32, y as u32);
                raw.extend_from_slice(if p[3] == 0 { &[0; 4] } else { &p });
            }
        } else {
            raw.push(palette.len() as u8);
            for c in &palette {
                raw.extend_from_slice(c);
            }
            raw.extend_from_slice(&index);
        }
        let mut out = minelib_net::proto::SKIN_COMPACT.to_vec();
        out.push(self.wide as u8 | (direct as u8) << 1);
        let mut enc = flate2::write::DeflateEncoder::new(out, flate2::Compression::best());
        enc.write_all(&raw).expect("en mémoire");
        enc.finish().expect("en mémoire")
    }

    /// (v348) Lit un skin compact (voir `to_compact`), en le vérifiant : un message faux ou
    /// trop gros ne fait rien réserver de grand.
    fn from_compact(bytes: &[u8]) -> Result<Arc<Skin>> {
        use std::io::Read;
        if bytes.len() > minelib_net::proto::SKIN_COMPACT_MAX {
            bail!("skin trop gros ({} Ko)", bytes.len() / 1024);
        }
        let Some(&flags) = bytes.get(4) else {
            bail!("skin incomplet");
        };
        if flags & !3 != 0 {
            bail!("skin d'un format inconnu");
        }
        let (wide, direct) = (flags & 1 != 0, flags & 2 != 0);
        let mask = used(wide);
        let max = if direct {
            mask.len() * 4
        } else {
            1 + 255 * 4 + mask.len()
        };
        let mut raw = Vec::with_capacity(max);
        flate2::read::DeflateDecoder::new(&bytes[5..])
            .take(max as u64 + 1)
            .read_to_end(&mut raw)
            .context("skin illisible")?;
        let mut px = vec![[0u8; 4]; 64 * 64];
        let put = |px: &mut Vec<[u8; 4]>, (x, y): (u8, u8), p: [u8; 4]| {
            px[y as usize * 64 + x as usize] = p;
        };
        if direct {
            if raw.len() != mask.len() * 4 {
                bail!("skin incomplet");
            }
            for (&at, c) in mask.iter().zip(raw.chunks_exact(4)) {
                put(&mut px, at, [c[0], c[1], c[2], c[3]]);
            }
        } else {
            let n = *raw.first().context("skin incomplet")? as usize;
            if raw.len() != 1 + 4 * n + mask.len() {
                bail!("skin incomplet");
            }
            let palette: Vec<[u8; 4]> = raw[1..1 + 4 * n]
                .chunks_exact(4)
                .map(|c| [c[0], c[1], c[2], c[3]])
                .collect();
            for (&at, &k) in mask.iter().zip(&raw[1 + 4 * n..]) {
                match k as usize {
                    0 => {}
                    k if k <= n => put(&mut px, at, palette[k - 1]),
                    _ => bail!("skin faux"),
                }
            }
        }
        if !wide {
            copy_left_limbs(&mut px);
        }
        Ok(Arc::new(Skin { px, wide }))
    }

    /// (v177) Skin dessiné par le jeu (64 × 64 pixels RGBA, format récent) : les bots.
    pub fn from_pixels(px: Vec<[u8; 4]>) -> Arc<Skin> {
        assert_eq!(px.len(), 64 * 64);
        Arc::new(Skin { px, wide: true })
    }

    /// Pixels RGBA (64 × 64, ligne par ligne), pour la carte graphique.
    pub fn rgba(&self) -> Vec<u8> {
        self.px.iter().flatten().copied().collect()
    }

    fn at(&self, x: u32, y: u32) -> [u8; 4] {
        self.px[(y.min(63) * 64 + x.min(63)) as usize]
    }

    /// Couleur (sRGB) du pixel (`u`, `v`) de la face `face` (0 devant, 1 derrière, 2 côté
    /// droit, 3 côté gauche, 4 dessus, 5 dessous) d'une partie du modèle (`part` : 0 jambe
    /// gauche, 1 jambe droite, 2 corps, 3 bras gauche, 4 bras droit, 5 tête) de taille
    /// `w` × `h` × `d` pixels. Le calque du dessus (chapeau, veste…) passe devant s'il est
    /// opaque. `None` : pixel transparent (on garde le modèle par défaut).
    pub fn color(&self, part: usize, face: usize, u: u32, v: u32, size: [u32; 3]) -> Option<u32> {
        if part == 5 || self.wide {
            if let Some(c) = self.layer_color(part, face, u, v, size, true) {
                return Some(c);
            }
        }
        self.layer_color(part, face, u, v, size, false)
    }

    /// Couleur d'un seul calque (`top` : celui du dessus) ; `None` : pixel transparent.
    pub fn layer_color(
        &self,
        part: usize,
        face: usize,
        u: u32,
        v: u32,
        size: [u32; 3],
        top: bool,
    ) -> Option<u32> {
        let (base, over) = match part {
            0 => ((16, 48), (0, 48)),
            1 => ((0, 16), (0, 32)),
            2 => ((16, 16), (16, 32)),
            3 => ((32, 48), (48, 48)),
            4 => ((40, 16), (40, 32)),
            _ => ((0, 0), (32, 0)),
        };
        let [w, h, d] = size;
        let _ = h;
        let local = |o: (u32, u32)| -> (u32, u32) {
            let (ox, oy) = o;
            match face {
                0 => (ox + d + u, oy + d + v),
                1 => (ox + 2 * d + w + u, oy + d + v),
                2 => (ox + u, oy + d + v),
                3 => (ox + d + w + u, oy + d + v),
                4 => (ox + d + (w - 1 - u.min(w - 1)), oy + v),
                _ => (ox + d + w + (w - 1 - u.min(w - 1)), oy + v),
            }
        };
        // Calque du dessus : la tête l'a toujours, le reste seulement au format récent.
        if top && part != 5 && !self.wide {
            return None;
        }
        let (x, y) = local(if top { over } else { base });
        let p = self.at(x, y);
        (p[3] >= 128).then(|| rgb(p))
    }

    /// Visage (8 × 8, chapeau compris), en sRGB, ligne par ligne.
    pub fn face(&self) -> [[u8; 3]; 64] {
        let mut out = [[0u8; 3]; 64];
        for v in 0..8 {
            for u in 0..8 {
                let hat = self.at(40 + u, 8 + v);
                let p = if hat[3] >= 128 {
                    hat
                } else {
                    self.at(8 + u, 8 + v)
                };
                out[(v * 8 + u) as usize] = [p[0], p[1], p[2]];
            }
        }
        out
    }
}

fn rgb(p: [u8; 4]) -> u32 {
    (p[0] as u32) << 16 | (p[1] as u32) << 8 | p[2] as u32
}

/// (v348) Ce qui part au relais pour le skin du fichier `skin.png` (`bytes`) : au format
/// compact. Vide (pas de skin) s'il n'y a pas de fichier ; le fichier tel quel s'il n'est pas
/// un skin (le relais le refuse et garde l'ancien, comme avant).
pub fn upload(bytes: Vec<u8>) -> Vec<u8> {
    if bytes.is_empty() {
        return bytes;
    }
    match Skin::from_png(&bytes) {
        Ok(s) => s.to_compact(),
        Err(_) => bytes,
    }
}

/// Ancien format (64 × 32) : bras et jambe gauches = droits.
fn copy_left_limbs(px: &mut [[u8; 4]]) {
    for (from, to) in [((40, 16), (32, 48)), ((0, 16), (16, 48))] {
        for y in 0..16 {
            for x in 0..16 {
                px[(to.1 + y) * 64 + to.0 + x] = px[(from.1 + y) * 64 + from.0 + x];
            }
        }
    }
}

/// (v348) Parties du modèle dans le skin : coin du calque de base, coin du calque du dessus,
/// taille (largeur, hauteur, profondeur), comme `Skin::layer_color`. Jambe gauche, jambe
/// droite, corps, bras gauche, bras droit, tête.
const PARTS: [((usize, usize), (usize, usize), [usize; 3]); 6] = [
    ((16, 48), (0, 48), [4, 12, 4]),
    ((0, 16), (0, 32), [4, 12, 4]),
    ((16, 16), (16, 32), [8, 12, 4]),
    ((32, 48), (48, 48), [4, 12, 4]),
    ((40, 16), (40, 32), [4, 12, 4]),
    ((0, 0), (32, 0), [8, 8, 8]),
];

/// (v348) Pixels du skin dont le modèle se sert, ligne par ligne : les six faces de chaque
/// partie (dessus et dessous en haut, puis les côtés, le devant et le dos), au calque de base
/// et au calque du dessus. À l'ancien format (`wide` faux), le calque du dessus de la tête
/// seulement, et pas le bras ni la jambe gauches (copiés des droits) : 1 568 pixels, contre
/// 3 264 au format récent, sur les 4 096 de l'image.
fn used(wide: bool) -> &'static [(u8, u8)] {
    static USED: std::sync::OnceLock<[Vec<(u8, u8)>; 2]> = std::sync::OnceLock::new();
    let both = USED.get_or_init(|| {
        [false, true].map(|wide| {
            let mut mask = [[false; 64]; 64];
            for (i, &(base, over, [w, h, d])) in PARTS.iter().enumerate() {
                let left = i == 0 || i == 3;
                let layers: &[(usize, usize)] = match (wide, i) {
                    (true, _) => &[base, over],
                    (false, 5) => &[base, over],
                    (false, _) if left => &[],
                    (false, _) => &[base],
                };
                for &(ox, oy) in layers {
                    let mut fill = |x0: usize, x1: usize, y0: usize, y1: usize| {
                        for row in mask.iter_mut().take(y1).skip(y0) {
                            for cell in row.iter_mut().take(x1).skip(x0) {
                                *cell = true;
                            }
                        }
                    };
                    // Dessus, dessous ; puis côté, devant, autre côté, dos.
                    fill(ox + d, ox + d + 2 * w, oy, oy + d);
                    fill(ox, ox + 2 * d + 2 * w, oy + d, oy + d + h);
                }
            }
            let mut v = Vec::new();
            for (y, row) in mask.iter().enumerate() {
                for (x, &on) in row.iter().enumerate() {
                    if on {
                        v.push((x as u8, y as u8));
                    }
                }
            }
            v
        })
    });
    &both[wide as usize]
}

/// Pixel vide (format compact n° 2).
const EMPTY: u32 = u32::MAX;
/// Format compact n° 2 : table de 2^16 probabilités, qui apprennent vite (peu de pixels), et
/// décisions au plus (un skin en demande moins de 150 000).
const COMPACT2_TABLE: u32 = 16;
const COMPACT2_LIMIT: u32 = 60;
const COMPACT2_BUDGET: u64 = 400_000;

/// Pixels écrits au format compact n° 2 : ceux dont le modèle se sert (`used`), ou ceux de
/// la tête seule (ses deux calques : les 16 rangées du haut).
fn used2(wide: bool, head_only: bool) -> Vec<(u8, u8)> {
    used(wide)
        .iter()
        .copied()
        .filter(|&(_, y)| !head_only || y < 16)
        .collect()
}

/// Code (ou lit) les pixels de `mask` (ligne par ligne) : `px` = couleur 0xRRGGBB, ou
/// `EMPTY`. Chaque pixel : le même que celui de gauche ? du dessus ? d'en haut à gauche ?
/// d'en haut à droite ? Sinon une couleur déjà vue (son rang), ou une nouvelle (ses trois
/// octets, sachant ceux du voisin). Faux : flux faux (lecture).
fn code_pixels<C: minelib_net::compact::Coder>(
    c: &mut C,
    m: &mut minelib_net::compact::Model,
    mask: &[(u8, u8)],
    px: &mut [u32],
) -> bool {
    const OUT: u16 = u16::MAX;
    let mut palette: Vec<u32> = Vec::new();
    // Rang dans la palette + 1 ; 0 : vide ; OUT : hors du masque (ou pas encore écrit).
    let mut idx = vec![OUT; 64 * 64];
    let at = |idx: &[u16], x: i32, y: i32| -> u16 {
        if x < 0 || y < 0 || x > 63 {
            OUT
        } else {
            idx[(y * 64 + x) as usize]
        }
    };
    for &(x, y) in mask {
        let (x, y) = (i32::from(x), i32::from(y));
        let i = (y * 64 + x) as usize;
        let (w, n) = (at(&idx, x - 1, y), at(&idx, x, y - 1));
        let (nw, ne) = (at(&idx, x - 1, y - 1), at(&idx, x + 1, y - 1));
        let (ww, nn) = (at(&idx, x - 2, y), at(&idx, x, y - 2));
        // (Écriture : le rang de ce pixel, s'il a une couleur déjà vue.)
        let known: Option<u16> = if px[i] == EMPTY {
            Some(0)
        } else {
            palette
                .iter()
                .position(|&p| p == px[i])
                .map(|k| k as u16 + 1)
        };
        let (w6, n6, nw6) = (u64::from(w), u64::from(n), u64::from(nw));
        let eq = u64::from(w == n)
            | u64::from(w == nw) << 1
            | u64::from(n == nw) << 2
            | u64::from(n == ne) << 3
            | u64::from(w == ww) << 4
            | u64::from(n == nn) << 5;
        let c3 = w6 | n6 << 16 | nw6 << 32;
        let ctx = |t: u64| {
            [
                w6 | t << 60,
                c3 | t << 60,
                (w6 | n6 << 16 | eq << 40) | t << 60,
                eq | 1 << 20 | t << 60,
            ]
        };
        let mut got: Option<u16> = None;
        if w != OUT && m.code(c, &ctx(1), 12, known == Some(w)) {
            got = Some(w);
        }
        if got.is_none() && n != OUT && n != w && m.code(c, &ctx(2), 13, known == Some(n)) {
            got = Some(n);
        }
        if got.is_none()
            && nw != OUT
            && nw != w
            && nw != n
            && m.code(c, &ctx(3), 14, known == Some(nw))
        {
            got = Some(nw);
        }
        if got.is_none()
            && ne != OUT
            && ne != w
            && ne != n
            && ne != nw
            && m.code(c, &ctx(4), 15, known == Some(ne))
        {
            got = Some(ne);
        }
        let v = match got {
            Some(v) => v,
            None => {
                let seen = (palette.len() as u64).min(63);
                let fresh = m.code(
                    c,
                    &[5 << 60, seen | 5 << 60, eq | 1 << 20 | 6 << 60],
                    16,
                    known.is_none(),
                );
                if fresh {
                    // Trois octets, sachant ceux du voisin de gauche (ou du dessus).
                    let near = [w, n]
                        .into_iter()
                        .find(|&k| k != OUT && k != 0)
                        .map(|k| palette[k as usize - 1]);
                    let mut col = 0u32;
                    for ch in 0..3u32 {
                        let shift = 16 - 8 * ch;
                        let near_ch = near.map_or(256, |p| (p >> shift) & 255);
                        // L'écart du canal d'avant avec celui du voisin : une ombre décale
                        // souvent les trois canaux pareil.
                        let drift = match (ch, near) {
                            (0, _) | (_, None) => 0,
                            (_, Some(p)) => {
                                let s = shift + 8;
                                ((col >> s) & 255) + 256 - ((p >> s) & 255)
                            }
                        };
                        let key = [
                            u64::from(ch) | 7 << 60,
                            u64::from(ch) | u64::from(near_ch) << 8 | 7 << 60,
                            u64::from(ch)
                                | u64::from(near_ch >> 3) << 8
                                | u64::from(drift) << 20
                                | 8 << 60,
                        ];
                        let have = if px[i] == EMPTY { 0 } else { (px[i] >> shift) & 255 };
                        col |= m.number(c, &key, 17, 8, have) << shift;
                    }
                    if palette.len() >= mask.len() {
                        return false;
                    }
                    palette.push(col);
                    palette.len() as u16
                } else {
                    let bits = (usize::BITS - palette.len().leading_zeros()).max(1);
                    let key = [9 << 60, w6 | 9 << 60, (w6 | n6 << 16) | 10 << 60];
                    let v = m.number(c, &key, 18, bits, u32::from(known.unwrap_or(0)));
                    if v as usize > palette.len() {
                        return false;
                    }
                    v as u16
                }
            }
        };
        idx[i] = v;
        px[i] = if v == 0 {
            EMPTY
        } else {
            palette[v as usize - 1]
        };
    }
    true
}

/// Dessine un visage de skin (8 × 8) dans un carré de l'interface. (v209) Passé au gris
/// (`gray` : 0 en couleurs, 1 tout gris), puis assombri (`dim`).
pub fn draw_face_gray(
    ui: &mut minelib_render::Ui,
    face: &[[u8; 3]; 64],
    x: f32,
    y: f32,
    size: f32,
    dim: f32,
    gray: f32,
) {
    let c = size / 8.0;
    for v in 0..8 {
        for u in 0..8 {
            let p = face[v * 8 + u].map(|k| k as f32 / 255.0);
            let l = 0.3 * p[0] + 0.59 * p[1] + 0.11 * p[2];
            let m = |k: f32| (k + (l - k) * gray) * dim;
            ui.rect(
                x + u as f32 * c,
                y + v as f32 * c,
                c + 0.5,
                c + 0.5,
                [m(p[0]), m(p[1]), m(p[2]), 1.0],
            );
        }
    }
}

/// Aperçu en 3D du joueur avec ce skin (ou le modèle par défaut) pour l'interface : debout,
/// tourné de `yaw`, centré en (`cx`, `cy`), haut de `height` pixels.
pub fn preview(
    skin: Option<Arc<Skin>>,
    cx: f32,
    cy: f32,
    height: f32,
    yaw: f32,
    pitch: f32,
) -> Vec<minelib_render::VmVertex> {
    use glam::Vec3;
    let pose = crate::player_model::Pose {
        feet: Vec3::ZERO,
        yaw,
        pitch: 0.0,
        walk: 0.0,
        swing: 0.0,
        crouch: 0.0,
        light: [1.0; 3],
        held: None,
        skin,
        bow: 0.0,
        air: 0.0,
        dir: 0.0,
        run: 0.0,
    };
    let k = height / 1.9;
    // Penché de `pitch` autour de l'axe horizontal de l'écran (négatif : vu d'en haut,
    // `Spin::PITCH` par défaut ; positif : vu d'en dessous), avec une légère perspective : on
    // voit que c'est en volume.
    let tilt = glam::Mat3::from_rotation_x(pitch.clamp(-Spin::PITCH_MAX, Spin::PITCH_MAX));
    let mid = Vec3::new(0.0, 0.9, 0.0);
    crate::player_model::build(&pose)
        .into_iter()
        .map(|v| {
            let p = tilt * (Vec3::from(v.pos) - mid);
            let persp = 1.0 / (1.0 + p.z * 0.12);
            let p = Vec3::new(p.x * persp, p.y * persp, p.z) + mid;
            minelib_render::VmVertex {
                // Pixels de l'écran ; profondeur à l'envers (plus grand = plus proche, le
                // regard du modèle est vers −z, vers nous). (v364) Vu de face comme on voit
                // quelqu'un en face : sa droite (+x) à notre gauche. Avant, l'aperçu était en
                // miroir (son bras droit à droite de l'écran).
                clip: [
                    cx - p.x * k,
                    cy + height / 2.0 - p.y * k,
                    0.5 - p.z * 0.1,
                    1.0,
                ],
                uv: [0.0; 2],
                layer: minelib_render::NO_TEXTURE,
                _pad: 0,
                color: [v.color[0], v.color[1], v.color[2], 1.0],
            }
        })
        .collect()
}

/// (v364) L'aperçu en 3D du skin des paramètres, qu'on attrape à la souris : « je dois
/// pouvoir l'attraper pour le tourner moi-même à 360 degrés, à l'infini, sans bug ».
///
/// - Il tourne seul tant qu'on ne l'a pas touché depuis l'ouverture des paramètres.
/// - Clic gauche dessus (pas sur un bouton) : attrapé. Il suit la souris tant que le bouton
///   est tenu, même si le curseur sort du cadre ou de la fenêtre. Lâché (ou la fenêtre
///   quittée), il reste où on l'a mis.
/// - De gauche à droite, il tourne sur lui-même sans limite. (v366) De haut en bas, il se
///   penche : la souris vers le haut montre les pieds (jusqu'à les voir d'en dessous), vers
///   le bas la tête (jusqu'à la voir d'en haut), comme si on poussait ce qu'on tient.
/// - L'angle est toujours ramené dans [0, 2π[ : on peut tourner sans fin sans qu'il perde
///   en précision, et une image sans curseur ou un pas absurde ne le fait pas sauter. La
///   pente reste entre les deux vues (jamais la tête en bas), et revenir en arrière la change
///   tout de suite, même après avoir poussé plus loin.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spin {
    /// Angle donné au modèle (`Pose::yaw`, radians), dans [0, 2π[.
    pub yaw: f32,
    /// (v366) Pente (radians, `preview`) : négative, vu d'en haut ; positive, d'en dessous ;
    /// entre −`PITCH_MAX` et `PITCH_MAX`.
    pub pitch: f32,
    /// Attrapé : la dernière place connue du curseur (pixels).
    grab: Option<(f32, f32)>,
    /// Touché depuis l'ouverture des paramètres : il ne tourne plus seul.
    touched: bool,
}

impl Default for Spin {
    fn default() -> Self {
        Self {
            yaw: 0.0,
            pitch: Self::PITCH,
            grab: None,
            touched: false,
        }
    }
}

impl Spin {
    /// Vitesse quand il tourne seul (radians par seconde, comme avant).
    pub const AUTO: f32 = 0.8;
    /// (v366) Pente de départ : un peu vu d'en haut (celle d'avant).
    pub const PITCH: f32 = -0.22;
    /// (v366) Pente la plus forte : vu tout droit d'en dessous ou d'en haut.
    pub const PITCH_MAX: f32 = std::f32::consts::FRAC_PI_2;

    /// Une image. `area` : le cadre où on l'attrape (x, y, largeur, hauteur, pixels) ;
    /// `press` : clic gauche de cette image, sur aucun bouton ; `held` : bouton gauche tenu ;
    /// `per_px` : radians par pixel de souris ; `dt` : durée de l'image (s).
    pub fn update(
        &mut self,
        cursor: Option<(f32, f32)>,
        press: bool,
        held: bool,
        area: (f32, f32, f32, f32),
        per_px: f32,
        dt: f32,
    ) {
        if !held {
            self.grab = None;
        }
        if press && self.grab.is_none() {
            if let Some((x, y)) = cursor.filter(|&(x, y)| x.is_finite() && y.is_finite()) {
                let (ax, ay, aw, ah) = area;
                if x >= ax && x < ax + aw && y >= ay && y < ay + ah {
                    self.grab = Some((x, y));
                    self.touched = true;
                }
            }
        }
        if let Some(last) = &mut self.grab {
            // Le modèle regarde vers −z, vers nous, et l'aperçu le montre de face (sa droite à
            // notre gauche, `preview`) : son devant va vers la droite de l'écran quand son
            // angle décroît. Ce qu'on tient suit donc la souris.
            if let Some((x, y)) = cursor.filter(|&(x, y)| x.is_finite() && y.is_finite()) {
                let turn = (x - last.0) * per_px;
                // Vers le haut (y décroît) : le bas vient vers nous, on voit les pieds.
                let lean = (y - last.1) * per_px;
                *last = (x, y);
                if turn.is_finite() {
                    self.yaw -= turn;
                }
                if lean.is_finite() {
                    self.pitch = (self.pitch - lean).clamp(-Self::PITCH_MAX, Self::PITCH_MAX);
                }
            }
        } else if !self.touched && dt.is_finite() {
            self.yaw += Self::AUTO * dt.clamp(0.0, 0.1);
        }
        self.yaw = self.yaw.rem_euclid(std::f32::consts::TAU);
        if !self.yaw.is_finite() || self.yaw >= std::f32::consts::TAU {
            self.yaw = 0.0;
        }
        if !self.pitch.is_finite() {
            self.pitch = Self::PITCH;
        }
    }

    /// Les paramètres viennent d'être rouverts : il tourne seul de nouveau, depuis l'angle
    /// où il est, avec sa pente de départ.
    pub fn reopened(&mut self) {
        self.grab = None;
        self.touched = false;
        self.pitch = Self::PITCH;
    }

    /// Attrapé en ce moment.
    #[cfg(test)]
    pub fn grabbed(&self) -> bool {
        self.grab.is_some()
    }
}

#[cfg(test)]
mod spin_tests {
    use super::Spin;
    use std::f32::consts::{PI, TAU};

    const AREA: (f32, f32, f32, f32) = (100.0, 50.0, 90.0, 160.0);
    const PER_PX: f32 = PI / 90.0;

    /// Une image : curseur en (x, y), clic ou non, bouton tenu ou non.
    fn frame(s: &mut Spin, x: f32, y: f32, press: bool, held: bool) {
        s.update(Some((x, y)), press, held, AREA, PER_PX, 1.0 / 60.0);
    }

    fn near(a: f32, b: f32) -> bool {
        let d = (a - b).rem_euclid(TAU);
        d.min(TAU - d) < 1e-3
    }

    #[test]
    fn it_turns_alone_until_grabbed_then_follows_the_mouse() {
        let mut s = Spin::default();
        for _ in 0..60 {
            frame(&mut s, 0.0, 0.0, false, false);
        }
        assert!(near(s.yaw, Spin::AUTO), "une seconde seul : {}", s.yaw);
        // Attrapé au milieu, glissé de 45 px vers la droite : un quart de tour.
        let start = s.yaw;
        frame(&mut s, 140.0, 120.0, true, true);
        assert!(s.grabbed());
        for k in 1..=9 {
            frame(&mut s, 140.0 + 5.0 * k as f32, 120.0, false, true);
        }
        assert!(near(s.yaw, start - PI / 2.0), "{} {}", s.yaw, start);
        // Lâché : il reste là, il ne tourne plus seul.
        frame(&mut s, 185.0, 120.0, false, false);
        let left_at = s.yaw;
        for _ in 0..120 {
            frame(&mut s, 185.0, 120.0, false, false);
        }
        assert_eq!(s.yaw, left_at);
        // Paramètres rouverts : il tourne seul depuis là, sans sauter.
        s.reopened();
        frame(&mut s, 0.0, 0.0, false, false);
        assert!(near(s.yaw, left_at + Spin::AUTO / 60.0));
    }

    #[test]
    fn it_turns_without_end_and_stays_exact() {
        let mut s = Spin::default();
        frame(&mut s, 140.0, 120.0, true, true);
        let start = s.yaw;
        // Cent tours vers la droite (la souris sort du cadre et de la fenêtre : il suit),
        // puis cent tours et demi vers la gauche.
        let mut x = 140.0;
        for _ in 0..100 * 180 {
            x += 1.0;
            frame(&mut s, x, 120.0, false, true);
            assert!((0.0..TAU).contains(&s.yaw));
        }
        assert!(near(s.yaw, start), "{} {}", s.yaw, start);
        for _ in 0..(100 * 180 + 90) {
            x -= 1.0;
            frame(&mut s, x, 120.0, false, true);
            assert!((0.0..TAU).contains(&s.yaw));
        }
        assert!(near(s.yaw, start + PI), "{} {}", s.yaw, start);
        // Un grand saut d'un coup (curseur passé d'un écran à l'autre) : un angle valide.
        frame(&mut s, x + 1.0e7, 120.0, false, true);
        assert!((0.0..TAU).contains(&s.yaw));
    }

    #[test]
    fn only_a_click_on_it_grabs_it_and_nothing_makes_it_jump() {
        let mut s = Spin::default();
        s.reopened();
        frame(&mut s, 0.0, 0.0, false, false);
        let yaw = s.yaw;
        // Clic hors du cadre, puis glissé dessus en tenant : rien.
        frame(&mut s, 300.0, 120.0, true, true);
        frame(&mut s, 150.0, 120.0, false, true);
        frame(&mut s, 160.0, 120.0, false, true);
        assert!(!s.grabbed());
        // Clic sur un bouton au-dessus du cadre (`press` faux : il a pris le clic) : rien.
        frame(&mut s, 150.0, 120.0, false, true);
        assert!(!s.grabbed());
        // Bouton tenu sans clic depuis avant (fenêtre revenue au premier plan) : rien.
        assert!(near(s.yaw, yaw + 4.0 * Spin::AUTO / 60.0));
        // Attrapé : une image sans curseur (sorti de la fenêtre) ne le fait pas sauter, et
        // il reprend là où le curseur réapparaît.
        frame(&mut s, 150.0, 120.0, false, false);
        frame(&mut s, 150.0, 120.0, true, true);
        let at = s.yaw;
        s.update(None, false, true, AREA, PER_PX, 1.0 / 60.0);
        assert_eq!(s.yaw, at);
        frame(&mut s, 159.0, 120.0, false, true);
        assert!(near(s.yaw, at - 9.0 * PER_PX));
        // Coordonnées absurdes : rien ne bouge, aucun angle invalide.
        s.update(Some((f32::NAN, 120.0)), false, true, AREA, PER_PX, 1.0 / 60.0);
        s.update(Some((f32::INFINITY, 120.0)), false, true, AREA, PER_PX, f32::NAN);
        assert!(near(s.yaw, at - 9.0 * PER_PX));
        // Relâché (ou fenêtre quittée : la souris n'est plus tenue) : lâché, il ne bouge plus.
        frame(&mut s, 159.0, 120.0, false, false);
        assert!(!s.grabbed());
        frame(&mut s, 250.0, 120.0, false, false);
        assert!(near(s.yaw, at - 9.0 * PER_PX));
        // Une image très longue ne le fait pas faire un bond quand il tourne seul.
        let mut alone = Spin::default();
        alone.update(Some((0.0, 0.0)), false, false, AREA, PER_PX, 30.0);
        assert!(alone.yaw <= Spin::AUTO * 0.1 + 1e-6);
    }

    /// Un skin au bras droit rouge et au bras gauche bleu (le reste blanc, sans seconde
    /// couche) : (x moyen à l'écran, profondeur moyenne) des sommets rouges, puis des bleus.
    fn arms_on_screen(yaw: f32) -> ((f32, f32), (f32, f32)) {
        let mut img = image::RgbaImage::new(64, 64);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let second = (y < 16 && x >= 32)
                    || ((16..40).contains(&x) && (32..48).contains(&y))
                    || ((40..56).contains(&x) && (32..48).contains(&y))
                    || ((48..64).contains(&x) && (48..64).contains(&y))
                    || (x < 16 && y >= 32);
                let c = if second {
                    [0, 0, 0, 0]
                } else if (40..56).contains(&x) && (16..32).contains(&y) {
                    [255, 0, 0, 255]
                } else if (32..48).contains(&x) && (48..64).contains(&y) {
                    [0, 0, 255, 255]
                } else {
                    [255, 255, 255, 255]
                };
                img.put_pixel(x, y, image::Rgba(c));
            }
        }
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let skin = super::Skin::from_png(&bytes).unwrap();
        let mean = |pick: &dyn Fn([f32; 4]) -> bool| {
            let v: Vec<[f32; 4]> =
                super::preview(Some(skin.clone()), 500.0, 300.0, 200.0, yaw, Spin::PITCH)
                .into_iter()
                .filter(|v| pick(v.color))
                .map(|v| v.clip)
                .collect();
            assert!(!v.is_empty());
            let n = v.len() as f32;
            (
                v.iter().map(|c| c[0]).sum::<f32>() / n,
                v.iter().map(|c| c[2]).sum::<f32>() / n,
            )
        };
        (
            mean(&|c| c[0] > 0.3 && c[1] < 0.1 && c[2] < 0.1),
            mean(&|c| c[2] > 0.3 && c[0] < 0.1 && c[1] < 0.1),
        )
    }

    #[test]
    fn the_preview_shows_the_skin_from_the_front_and_turns_with_the_hand() {
        // De face, comme quelqu'un en face : son bras droit (rouge) à notre gauche.
        let (right, left) = arms_on_screen(0.0);
        assert!(right.0 < 500.0 && left.0 > 500.0, "droit {right:?}, gauche {left:?}");
        // Attrapé et glissé vers la droite : ce qu'on tient (son devant) part à droite, donc
        // son côté droit, à notre gauche, vient vers nous et le gauche s'en va.
        let mut s = Spin::default();
        frame(&mut s, 140.0, 120.0, true, true);
        frame(&mut s, 155.0, 120.0, false, true);
        let (right, left) = arms_on_screen(s.yaw);
        assert!(right.1 > left.1, "droit {right:?}, gauche {left:?}");
    }

    /// (v366) Un skin au dessus de la tête jaune et aux semelles vertes (le reste blanc, sans
    /// seconde couche) : profondeur moyenne (plus grande : plus près) du jaune, puis du vert.
    fn head_and_soles(pitch: f32) -> (f32, f32) {
        let mut img = image::RgbaImage::new(64, 64);
        for y in 0..64u32 {
            for x in 0..64u32 {
                let second = (y < 16 && x >= 32)
                    || ((16..40).contains(&x) && (32..48).contains(&y))
                    || ((40..56).contains(&x) && (32..48).contains(&y))
                    || ((48..64).contains(&x) && (48..64).contains(&y))
                    || (x < 16 && y >= 32);
                let c = if second {
                    [0, 0, 0, 0]
                } else if (8..16).contains(&x) && y < 8 {
                    [255, 255, 0, 255]
                } else if ((8..12).contains(&x) && (16..20).contains(&y))
                    || ((24..28).contains(&x) && (48..52).contains(&y))
                {
                    [0, 255, 0, 255]
                } else {
                    [255, 255, 255, 255]
                };
                img.put_pixel(x, y, image::Rgba(c));
            }
        }
        let mut bytes = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut bytes), image::ImageFormat::Png)
            .unwrap();
        let skin = super::Skin::from_png(&bytes).unwrap();
        let verts = super::preview(Some(skin), 500.0, 300.0, 200.0, 0.0, pitch);
        let depth = |pick: &dyn Fn([f32; 4]) -> bool| {
            let d: Vec<f32> = verts
                .iter()
                .filter(|v| pick(v.color))
                .map(|v| v.clip[2])
                .collect();
            assert!(!d.is_empty());
            d.iter().sum::<f32>() / d.len() as f32
        };
        (
            depth(&|c| c[0] > 0.3 && c[1] > 0.3 && c[2] < 0.1),
            depth(&|c| c[1] > 0.3 && c[0] < 0.1 && c[2] < 0.1),
        )
    }

    #[test]
    fn up_shows_the_feet_and_down_the_head() {
        // Au départ, un peu vu d'en haut : le dessus de la tête plus près que les semelles.
        let mut s = Spin::default();
        let (head, soles) = head_and_soles(s.pitch);
        assert!(head > soles, "tête {head}, semelles {soles}");
        // Attrapé, souris vers le haut : il se penche jusqu'à montrer ses semelles, vu
        // tout droit d'en dessous, et pas plus loin.
        frame(&mut s, 140.0, 120.0, true, true);
        frame(&mut s, 140.0, 60.0, false, true);
        assert_eq!(s.pitch, Spin::PITCH_MAX);
        let (head, soles) = head_and_soles(s.pitch);
        assert!(soles > head, "tête {head}, semelles {soles}");
        // Poussé encore plus haut, puis un peu vers le bas : il revient tout de suite.
        frame(&mut s, 140.0, -500.0, false, true);
        frame(&mut s, 140.0, -491.0, false, true);
        assert!(near(s.pitch, Spin::PITCH_MAX - 9.0 * PER_PX), "{}", s.pitch);
        // Souris vers le bas : la tête, jusqu'à la voir tout droit d'en haut.
        frame(&mut s, 140.0, 400.0, false, true);
        assert_eq!(s.pitch, -Spin::PITCH_MAX);
        let (head, soles) = head_and_soles(s.pitch);
        assert!(head > soles, "tête {head}, semelles {soles}");
        // Un mouvement de travers fait les deux ; la pente ne touche pas au tour.
        let yaw = s.yaw;
        frame(&mut s, 149.0, 391.0, false, true);
        assert!(near(s.yaw, yaw - 9.0 * PER_PX));
        assert!(near(s.pitch, -Spin::PITCH_MAX + 9.0 * PER_PX));
        // Lâché : la pente reste ; rouvert : il repart de sa pente de départ.
        frame(&mut s, 149.0, 391.0, false, false);
        let kept = s.pitch;
        frame(&mut s, 149.0, 0.0, false, false);
        assert_eq!(s.pitch, kept);
        s.reopened();
        assert_eq!(s.pitch, Spin::PITCH);
        // Une pente absurde reçue de l'extérieur ne passe pas au dessin.
        let flat = super::preview(None, 500.0, 300.0, 200.0, 0.0, f32::INFINITY);
        assert!(flat.iter().all(|v| v.clip.iter().all(|c| c.is_finite())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
        let mut img = image::RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, image::Rgba(f(x, y)));
            }
        }
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn reads_both_formats_and_rejects_the_rest() {
        // Visage rouge, chapeau transparent ; le reste bleu.
        let bytes = png(64, 64, |x, y| {
            if (8..16).contains(&x) && (8..16).contains(&y) {
                [255, 0, 0, 255]
            } else if y < 16 && x >= 32 {
                [0, 0, 0, 0]
            } else {
                [0, 0, 255, 255]
            }
        });
        let s = Skin::from_png(&bytes).unwrap();
        assert_eq!(s.face()[0], [255, 0, 0]);
        // Devant de la tête = visage.
        assert_eq!(s.color(5, 0, 3, 3, [8, 8, 8]), Some(0xff0000));
        // Ancien format accepté, le bras gauche copié du droit.
        let old = png(64, 32, |x, y| {
            if (40..56).contains(&x) && (16..32).contains(&y) {
                [0, 255, 0, 255]
            } else {
                [9, 9, 9, 255]
            }
        });
        let s = Skin::from_png(&old).unwrap();
        assert_eq!(s.color(3, 0, 1, 1, [4, 12, 4]), Some(0x00ff00));
        // Mauvaise taille, pas un PNG, trop gros.
        assert!(Skin::from_png(&png(32, 32, |_, _| [0; 4])).is_err());
        assert!(Skin::from_png(b"pas une image").is_err());
        assert!(Skin::from_png(&vec![0u8; MAX_BYTES + 1]).is_err());
    }

    /// (v348) Ce que le modèle dessine d'un skin compact est ce qu'il dessine du PNG : toutes
    /// les faces de toutes les parties, aux deux calques, et le visage.
    fn draws_alike(a: &Skin, b: &Skin) {
        for (part, &(_, _, [w, h, d])) in PARTS.iter().enumerate() {
            let size = [w as u32, h as u32, d as u32];
            for face in 0..6 {
                let (nu, nv) = match face {
                    0 | 1 => (w, h),
                    2 | 3 => (d, h),
                    _ => (w, d),
                };
                for v in 0..nv as u32 {
                    for u in 0..nu as u32 {
                        assert_eq!(
                            a.color(part, face, u, v, size),
                            b.color(part, face, u, v, size),
                            "partie {part}, face {face}, ({u}, {v})"
                        );
                        assert_eq!(
                            a.layer_color(part, face, u, v, size, true),
                            b.layer_color(part, face, u, v, size, true),
                        );
                    }
                }
            }
        }
        assert!(a.face() == b.face());
        assert_eq!(a.wide, b.wide);
    }

    /// (v348) « Sauvegarder les skins dans un format beaucoup plus optimisé pour les passer au
    /// réseau, ne prendre que les parties utilisées » : un skin compact se dessine exactement
    /// comme son PNG, au format récent comme à l'ancien, même à plus de 255 couleurs, et il
    /// est bien plus petit. Un skin compact faux, tronqué ou gonflé est refusé sans rien
    /// réserver de grand.
    #[test]
    fn a_compact_skin_draws_the_same_and_weighs_less() {
        assert_eq!(used(true).len(), 3264);
        assert_eq!(used(false).len(), 1568);
        // Un skin dessiné comme le font les joueurs : une vingtaine de couleurs, un chapeau,
        // une veste qui laisse voir le dessous, quelques pixels à moitié transparents.
        let drawn = png(64, 64, |x, y| {
            let over =
                (x >= 32 && y < 16) || (y >= 32 && y < 48) || (y >= 48 && (x < 16 || x >= 48));
            let shade = ((x / 4 + y / 4) % 5) as u8 * 9;
            if !over {
                let base = match y {
                    0..=15 => [200, 150, 120],
                    16..=31 => [40, 90, 200],
                    _ => [60, 60, 70],
                };
                [base[0] - shade, base[1] - shade, base[2] - shade, 255]
            } else if (x + y) % 3 == 0 {
                [20 + shade, 160, 40, if x % 7 == 0 { 140 } else { 255 }]
            } else {
                [0, 0, 0, 0]
            }
        });
        let a = Skin::from_png(&drawn).unwrap();
        let c = a.to_compact();
        assert!(c.starts_with(minelib_net::proto::SKIN_COMPACT));
        draws_alike(&a, &Skin::from_bytes(&c).unwrap());
        assert!(
            c.len() * 2 < drawn.len(),
            "compact {} octets, PNG {}",
            c.len(),
            drawn.len()
        );
        // Les skins des bots (dessinés par le jeu).
        for (name, team) in [
            ("BOT Alpha", minelib_net::game::CT),
            ("BOT Zulu", minelib_net::game::T),
        ] {
            let b = crate::bot_skin::bot_skin(name, team);
            let c = b.to_compact();
            draws_alike(&b, &Skin::from_bytes(&c).unwrap());
            assert!(c.len() < 3 * 1024, "{name} : {} octets", c.len());
        }
        // Plus de 255 couleurs : chaque pixel en RGBA, toujours sous la taille permise.
        let noise = png(64, 64, |x, y| {
            let mut v = (y * 64 + x).wrapping_mul(2_654_435_761);
            v ^= v >> 13;
            let v = v.wrapping_mul(1_103_515_245).to_be_bytes();
            [v[0], v[1], v[2], 255]
        });
        let n = Skin::from_png(&noise).unwrap();
        let c = n.to_compact();
        assert_eq!(c[4] & 2, 2, "couleurs directes");
        assert!(
            c.len() <= minelib_net::proto::SKIN_COMPACT_MAX,
            "{} octets",
            c.len()
        );
        draws_alike(&n, &Skin::from_bytes(&c).unwrap());
        // L'ancien format (64 × 32).
        let old = png(64, 32, |x, y| [x as u8 * 4, y as u8 * 8, 99, 255]);
        let o = Skin::from_png(&old).unwrap();
        let c = o.to_compact();
        assert_eq!(c[4] & 1, 0);
        draws_alike(&o, &Skin::from_bytes(&c).unwrap());
        // Les PNG d'avant se lisent toujours.
        draws_alike(&a, &Skin::from_bytes(&drawn).unwrap());
        // Ce qui part au relais : compact ; pas de fichier, rien ; un fichier faux, tel quel.
        assert!(upload(drawn.clone()).starts_with(minelib_net::proto::SKIN_COMPACT));
        assert!(upload(Vec::new()).is_empty());
        assert_eq!(upload(b"pas un skin".to_vec()), b"pas un skin");
        // Faux, tronqué, gonflé : refusés.
        let good = a.to_compact();
        assert!(Skin::from_bytes(&good[..good.len() - 3]).is_err());
        let mut bad = good.clone();
        bad[4] = 9;
        assert!(Skin::from_bytes(&bad).is_err());
        let bomb = {
            use std::io::Write;
            let mut out = minelib_net::proto::SKIN_COMPACT.to_vec();
            out.push(1);
            let mut e = flate2::write::DeflateEncoder::new(out, flate2::Compression::best());
            e.write_all(&vec![0u8; 8 << 20]).unwrap();
            e.finish().unwrap()
        };
        assert!(bomb.len() <= minelib_net::proto::SKIN_COMPACT_MAX);
        assert!(Skin::from_bytes(&bomb).is_err());
        assert!(Skin::from_bytes(minelib_net::proto::SKIN_COMPACT).is_err());
    }

    /// La tête seule se dessine pareil (ses six faces, ses deux calques, le visage).
    fn head_alike(a: &Skin, b: &Skin) {
        for face in 0..6 {
            for v in 0..8 {
                for u in 0..8 {
                    assert_eq!(
                        a.color(5, face, u, v, [8, 8, 8]),
                        b.color(5, face, u, v, [8, 8, 8]),
                        "face {face}, ({u}, {v})"
                    );
                    assert_eq!(
                        a.layer_color(5, face, u, v, [8, 8, 8], true),
                        b.layer_color(5, face, u, v, [8, 8, 8], true),
                    );
                }
            }
        }
        assert!(a.face() == b.face());
    }

    /// Un skin dessiné comme le font les joueurs (celui de l'essai du format n° 1).
    fn drawn() -> Vec<u8> {
        png(64, 64, |x, y| {
            let over =
                (x >= 32 && y < 16) || (y >= 32 && y < 48) || (y >= 48 && (x < 16 || x >= 48));
            let shade = ((x / 4 + y / 4) % 5) as u8 * 9;
            if !over {
                let base = match y {
                    0..=15 => [200, 150, 120],
                    16..=31 => [40, 90, 200],
                    _ => [60, 60, 70],
                };
                [base[0] - shade, base[1] - shade, base[2] - shade, 255]
            } else if (x + y) % 3 == 0 {
                [20 + shade, 160, 40, if x % 7 == 0 { 140 } else { 255 }]
            } else {
                [0, 0, 0, 0]
            }
        })
    }

    /// « Optimiser encore la taille des skins » : le format compact n° 2 se dessine
    /// exactement comme le PNG (format récent, ancien format, plus de 255 couleurs, pixels à
    /// moitié transparents), il est plus petit que le n° 1, et la tête seule (les têtes des
    /// cartes) plus petite encore. Un skin faux, tronqué ou rallongé est refusé.
    #[test]
    fn the_second_compact_format_draws_the_same_and_weighs_less() {
        let a = Skin::from_png(&drawn()).unwrap();
        let (one, two) = (a.to_compact(), a.to_compact2(false));
        assert!(two.starts_with(minelib_net::proto::SKIN_COMPACT2));
        draws_alike(&a, &Skin::from_bytes(&two).unwrap());
        assert!(two.len() < one.len(), "n° 2 : {}, n° 1 : {}", two.len(), one.len());
        // La tête seule : rien d'autre n'est gardé.
        let head = a.to_compact2(true);
        let h = Skin::from_bytes(&head).unwrap();
        head_alike(&a, &h);
        assert!(head.len() * 2 < two.len(), "tête {}, entier {}", head.len(), two.len());
        assert_eq!(h.color(2, 0, 3, 3, [8, 12, 4]), None, "pas de corps");
        // Relue puis réécrite : les mêmes octets (ce qu'on garde ne change plus).
        assert_eq!(h.to_compact2(true), head);
        // Skins des bots, plus de 255 couleurs, ancien format.
        for (name, team) in [
            ("BOT Alpha", minelib_net::game::CT),
            ("BOT Zulu", minelib_net::game::T),
        ] {
            let b = crate::bot_skin::bot_skin(name, team);
            let c = b.to_compact2(false);
            draws_alike(&b, &Skin::from_bytes(&c).unwrap());
            assert!(c.len() < b.to_compact().len(), "{name}");
        }
        let noise = png(64, 64, |x, y| {
            let mut v = (y * 64 + x).wrapping_mul(2_654_435_761);
            v ^= v >> 13;
            let v = v.wrapping_mul(1_103_515_245).to_be_bytes();
            [v[0], v[1], v[2], 255]
        });
        let n = Skin::from_png(&noise).unwrap();
        let c = n.to_compact2(false);
        assert!(c.len() <= minelib_net::proto::SKIN_COMPACT_MAX, "{}", c.len());
        assert!(c.len() < n.to_compact().len());
        draws_alike(&n, &Skin::from_bytes(&c).unwrap());
        let old = png(64, 32, |x, y| [x as u8 * 4, y as u8 * 8, 99, 255]);
        let o = Skin::from_png(&old).unwrap();
        let c = o.to_compact2(false);
        assert_eq!(c[4], 0);
        draws_alike(&o, &Skin::from_bytes(&c).unwrap());
        head_alike(&o, &Skin::from_bytes(&o.to_compact2(true)).unwrap());
        // Faux, tronqué, rallongé, d'un format inconnu : refusés, sans panique.
        assert!(Skin::from_bytes(&two[..two.len() - 2]).is_err());
        let mut long = two.clone();
        long.push(0);
        assert!(Skin::from_bytes(&long).is_err());
        let mut bad = two.clone();
        bad[4] = 2;
        assert!(Skin::from_bytes(&bad).is_err());
        for i in (5..two.len() - 4).step_by(3) {
            let mut bad = two.clone();
            bad[i] ^= 0x41;
            if let Ok(s) = Skin::from_bytes(&bad) {
                assert!(*s != *Skin::from_bytes(&two).unwrap(), "octet {i}");
            }
        }
        assert!(Skin::from_bytes(minelib_net::proto::SKIN_COMPACT2).is_err());
        let mut zeros = minelib_net::proto::SKIN_COMPACT2.to_vec();
        zeros.extend_from_slice(&[1; 6000]);
        assert!(Skin::from_bytes(&zeros).is_err());
    }

    /// Mesure sur de vrais skins : `MINELIB_SKINS=<dossier de PNG> cargo test -p minelib
    /// vrais_skins -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn vrais_skins() {
        let Ok(dir) = std::env::var("MINELIB_SKINS") else {
            return;
        };
        let (mut n, mut png, mut one, mut two, mut head) = (0, 0, 0, 0, 0);
        for f in std::fs::read_dir(dir).unwrap().flatten() {
            let Ok(bytes) = std::fs::read(f.path()) else {
                continue;
            };
            let Ok(s) = Skin::from_png(&bytes) else {
                continue;
            };
            let (a, b, h) = (s.to_compact(), s.to_compact2(false), s.to_compact2(true));
            draws_alike(&s, &Skin::from_bytes(&a).unwrap());
            draws_alike(&s, &Skin::from_bytes(&b).unwrap());
            head_alike(&s, &Skin::from_bytes(&h).unwrap());
            n += 1;
            png += bytes.len();
            one += a.len();
            two += b.len();
            head += h.len();
        }
        println!(
            "{n} skins : PNG {png} octets (moyenne {}), compact n° 1 {one} ({}), n° 2 {two} ({}), tête seule {head} ({})",
            png / n,
            one / n,
            two / n,
            head / n
        );
    }

    /// (v347) « Si y'avait vraiment 4000 joueurs » : les skins des plus proches sont demandés
    /// d'abord, et seuls les `WANTED_MAX` plus proches attendent leur tour ; les autres
    /// gardent le modèle par défaut jusqu'à ce qu'ils s'approchent.
    #[test]
    fn the_nearest_players_skins_are_asked_first_in_a_crowd() {
        let mut skins = Skins::default();
        // 4 000 joueurs vus, du plus loin au plus près.
        for i in (0..4000).rev() {
            assert!(skins.of_near(&format!("Joueur{i}"), i as f32).is_none());
        }
        assert_eq!(skins.wanted.borrow().len(), WANTED_MAX);
        assert_eq!(
            skins.take_wanted_max(4),
            vec!["joueur0", "joueur1", "joueur2", "joueur3"]
        );
        // Un joueur lointain qui s'approche passe devant.
        assert!(skins.of_near("Joueur3999", 0.5).is_none());
        assert_eq!(skins.take_wanted_max(1), vec!["joueur3999"]);
        // Déjà demandé : pas redemandé en attendant sa réponse.
        assert!(skins.of_near("Joueur0", 0.0).is_none());
        assert_eq!(skins.take_wanted_max(1), vec!["joueur4"]);
        // Sans distance (liste des joueurs) : après ceux qu'on voit.
        assert!(skins.of("Lointain").is_none());
        let rest = skins.take_wanted_max(usize::MAX);
        assert_eq!(rest.first().map(String::as_str), Some("joueur5"));
        assert_eq!(rest.last().map(String::as_str), Some("lointain"));
        assert!(skins.take_wanted_max(usize::MAX).is_empty());
        // « Plus tard » : redemandé quand on le revoit ; un skin déjà connu reste.
        assert!(skins.received("Joueur5", minelib_net::proto::SKIN_LATER));
        assert!(skins.of_near("Joueur5", 3.0).is_none());
        assert_eq!(skins.take_wanted_max(1), vec!["joueur5"]);
        let png = {
            let img = image::RgbaImage::from_pixel(64, 64, image::Rgba([200, 10, 10, 255]));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            out.into_inner()
        };
        assert!(!skins.received("Joueur6", &png));
        assert!(skins.received("Joueur6", minelib_net::proto::SKIN_LATER));
        assert!(skins.of_near("Joueur6", 1.0).is_some());
        // Ni un skin illisible pour un jeu d'avant : le relais ne l'accepte pas comme skin.
        assert!(Skin::from_png(minelib_net::proto::SKIN_LATER).is_err());
    }
}

/// (v347) Pseudos à demander gardés au plus : les plus proches (`Skins::of_near`).
const WANTED_MAX: usize = 64;

/// Skins connus : le sien et ceux des autres (demandés au relais au besoin).
#[derive(Default)]
pub struct Skins {
    mine: Option<Arc<Skin>>,
    /// Pseudo (minuscules) → skin (`None` : pas de skin, modèle par défaut).
    others: std::collections::HashMap<String, Option<Arc<Skin>>>,
    /// Pseudos à demander au relais (vus sans skin connu) : (v347) la distance du plus près
    /// qu'on les a vus, et leur ordre d'arrivée. Les plus proches partent d'abord, à égalité
    /// les premiers vus. Le modèle par défaut est dessiné en attendant.
    wanted: std::cell::RefCell<std::collections::HashMap<String, (f32, u64)>>,
    /// (v347) Ordre d'arrivée du prochain pseudo à demander.
    wanted_seq: std::cell::Cell<u64>,
    /// (v347) `wanted` plein : la plus grande distance gardée (ceux de plus loin sont
    /// refusés d'un coup, sans parcourir la liste à chaque image).
    farthest: std::cell::Cell<f32>,
    /// (v177) Skins des bots (nom, équipe), dessinés une fois.
    bots: std::cell::RefCell<std::collections::HashMap<(String, u8), Arc<Skin>>>,
}

impl Skins {
    pub fn set_mine(&mut self, skin: Option<Arc<Skin>>) {
        self.mine = skin;
    }

    pub fn mine(&self) -> Option<Arc<Skin>> {
        self.mine.clone()
    }

    /// Skin d'un autre joueur ; inconnu : demandé au relais (une fois), après ceux qu'on voit
    /// près de soi (`of_near`).
    pub fn of(&self, pseudo: &str) -> Option<Arc<Skin>> {
        self.of_near(pseudo, f32::MAX)
    }

    /// (v347) Skin d'un autre joueur vu à `dist` blocs ; inconnu : demandé au relais, les
    /// plus proches d'abord. Dans une foule (« si y'avait vraiment 4000 joueurs »), seuls
    /// les `WANTED_MAX` plus proches attendent leur tour ; ceux de plus loin gardent le modèle
    /// par défaut jusqu'à ce qu'ils s'approchent.
    pub fn of_near(&self, pseudo: &str, dist: f32) -> Option<Arc<Skin>> {
        // Joueurs anonymes de l'échauffement (« Joueur 3 ») : modèle par défaut.
        if pseudo.is_empty() || pseudo.contains(' ') {
            return None;
        }
        // (v191) Des milliers de joueurs autour de soi : la clé en minuscules tient sur
        // la pile, et non une chaîne allouée par joueur et par image.
        let mut buf = [0u8; 48];
        let owned;
        let key: &str = if pseudo.len() <= buf.len() && pseudo.is_ascii() {
            let b = &mut buf[..pseudo.len()];
            b.copy_from_slice(pseudo.as_bytes());
            b.make_ascii_lowercase();
            std::str::from_utf8(b).unwrap_or(pseudo)
        } else {
            owned = pseudo.to_lowercase();
            &owned
        };
        match self.others.get(key) {
            Some(s) => s.clone(),
            None => {
                self.want(key, dist);
                None
            }
        }
    }

    /// (v347) À demander, vu à `dist` blocs (le plus près qu'on l'ait vu compte).
    fn want(&self, key: &str, dist: f32) {
        let mut w = self.wanted.borrow_mut();
        if let Some(d) = w.get_mut(key) {
            d.0 = d.0.min(dist);
            return;
        }
        if w.len() >= WANTED_MAX {
            // Plein : seulement plus près que le plus loin gardé, qui laisse sa place.
            if dist >= self.farthest.get() {
                return;
            }
            // (`farthest` peut être trop grand : un joueur gardé s'est approché depuis.)
            let Some((k, d)) = w
                .iter()
                .max_by(|a, b| a.1 .0.total_cmp(&b.1 .0))
                .map(|(k, d)| (k.clone(), d.0))
            else {
                return;
            };
            if dist >= d {
                self.farthest.set(d);
                return;
            }
            w.remove(&k);
        }
        let seq = self.wanted_seq.get();
        self.wanted_seq.set(seq + 1);
        w.insert(key.to_string(), (dist, seq));
        if w.len() >= WANTED_MAX {
            self.farthest
                .set(w.values().fold(0.0f32, |m, d| m.max(d.0)));
        }
    }

    /// (v344) Skin connu de ce pseudo, sans rien demander au relais : pour les joueurs
    /// simulés de la foule d'essai, qui n'ont pas de compte. Avant, chacun était demandé au
    /// relais (`of`) : 4 000 demandes d'affilée pour une foule de 4 000, qui bloquaient la
    /// connexion du joueur pendant des minutes (26 novembre, 02:54).
    pub fn cached(&self, pseudo: &str) -> Option<Arc<Skin>> {
        if pseudo.is_empty() || pseudo.contains(' ') {
            return None;
        }
        self.others.get(&pseudo.to_lowercase()).cloned().flatten()
    }

    /// (v177) Skin d'un joueur d'une partie FPS : un bot a le sien (dessiné pour lui, selon
    /// son équipe : `bot_skin`), les autres comme `of`.
    pub fn in_match(&self, pseudo: &str, team: u8) -> Option<Arc<Skin>> {
        if !pseudo.starts_with("BOT ") {
            return self.of(pseudo);
        }
        let mut bots = self.bots.borrow_mut();
        Some(
            bots.entry((pseudo.to_string(), team))
                .or_insert_with(|| crate::bot_skin::bot_skin(pseudo, team))
                .clone(),
        )
    }

    /// (v256) Skin que porte un joueur d'une partie FPS : « en FPS, mets les skins CT et T des
    /// bots aux joueurs ». Tout le monde, bots et joueurs, porte la tenue de son équipe
    /// (`bot_skin` : tirée de son pseudo, toujours la même, la même sur tous les écrans) ; son
    /// skin personnel reste celui de son visage au tableau des scores (`in_match`) et hors
    /// partie. Sans équipe (spectateur) : comme `in_match`.
    pub fn worn(&self, pseudo: &str, team: u8) -> Option<Arc<Skin>> {
        if team != minelib_net::game::CT && team != minelib_net::game::T {
            return self.in_match(pseudo, team);
        }
        let mut bots = self.bots.borrow_mut();
        Some(
            bots.entry((pseudo.to_string(), team))
                .or_insert_with(|| crate::bot_skin::bot_skin(pseudo, team))
                .clone(),
        )
    }

    /// Redemande ce skin au relais (il a pu changer), en gardant celui connu d'ici là.
    pub fn refresh(&self, pseudo: &str) {
        if pseudo.is_empty() || pseudo.contains(' ') {
            return;
        }
        self.want(&pseudo.to_lowercase(), f32::MAX);
    }

    /// Pseudos à demander (et marqués comme demandés). (v344) Au plus `max` ; les autres
    /// restent à demander. Chaque
    /// demande attend sa réponse sur la connexion du joueur : par paquets, ses autres
    /// commandes ne restent pas derrière elles. (v347) Les plus proches d'abord.
    pub fn take_wanted_max(&mut self, max: usize) -> Vec<String> {
        if max == 0 {
            return Vec::new();
        }
        let w: Vec<String> = {
            let mut all = self.wanted.borrow_mut();
            let mut order: Vec<(String, (f32, u64))> =
                all.iter().map(|(k, d)| (k.clone(), *d)).collect();
            order.sort_by(|a, b| a.1 .0.total_cmp(&b.1 .0).then(a.1 .1.cmp(&b.1 .1)));
            order.truncate(max);
            for (k, _) in &order {
                all.remove(k);
            }
            order.into_iter().map(|(k, _)| k).collect()
        };
        for k in &w {
            self.others.entry(k.clone()).or_insert(None);
        }
        w
    }

    /// Réponse du relais (PNG vide : pas de skin). (v347) Vrai pour « plus tard »
    /// (`proto::SKIN_LATER`) : le relais en a déjà envoyé assez. Ce pseudo sera redemandé
    /// quand on le reverra, avec les autres, les plus proches d'abord ; d'ici là, le modèle
    /// par défaut (ou le skin déjà connu).
    pub fn received(&mut self, pseudo: &str, png: &[u8]) -> bool {
        let key = pseudo.to_lowercase();
        if png == minelib_net::proto::SKIN_LATER {
            if matches!(self.others.get(&key), Some(None)) {
                self.others.remove(&key);
            }
            return true;
        }
        let skin = (!png.is_empty())
            .then(|| Skin::from_bytes(png).ok())
            .flatten();
        self.others.insert(key, skin);
        false
    }

    /// Ce joueur a changé de skin : on le redemandera.
    pub fn forget(&mut self, pseudo: &str) {
        self.others.remove(&pseudo.to_lowercase());
    }
}
