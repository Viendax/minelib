//! Textures tirées du pack de ressources :
//! - un **tableau de textures** (une couche par image de bloc, avec mipmaps) pour le monde ;
//! - un **atlas d'interface** : police 8×8, éléments `textures/gui/`, icônes d'objets.

use std::collections::HashMap;

use minelib_assets::{ResourcePack, Rgba};
use minelib_world::flame::{CHEMICALS, WOOD_FLAME};
use minelib_world::registry::{registry, TexSrc};
use minelib_world::BlockId;

/// Textures des blocs : une couche par entrée de `registry().textures`, dans le même ordre
/// (les sommets portent directement leur numéro de couche).
pub struct BlockTextures {
    pub size: u32,
    pub layers: Vec<Rgba>,
}

/// Image d'une source de texture du registre.
pub fn resolve(pack: &ResourcePack, src: &TexSrc) -> Rgba {
    let load = |name: &str| {
        pack.block_image(name).or_else(|| {
            log::warn!(
                "pack « {} » : textures/blocks/{name}.png manquante",
                pack.name
            );
            pack.image("textures/blocks/missing.png")
        })
    };
    match src {
        TexSrc::Pack(n) => load(n).unwrap_or_else(|| Rgba::missing(16)),
        TexSrc::Flat(c) => flat(*c),
        TexSrc::Glass(tint, mask) => connected(
            stained(load("glass").unwrap_or_else(|| Rgba::missing(16)), *tint),
            *mask,
        ),
        TexSrc::Banner(n, lower) => {
            banner_half(load(n).unwrap_or_else(|| Rgba::missing(16)), *lower)
        }
        TexSrc::Tint(n, c) => {
            let mut img = load(n).unwrap_or_else(|| Rgba::missing(16));
            for px in img.data.chunks_exact_mut(4) {
                for k in 0..3 {
                    px[k] = (px[k] as u32 * c[k] as u32 / 255) as u8;
                }
            }
            img
        }
        // Objet montré dans un cadre : transparent s'il manque (rien n'est dessiné).
        TexSrc::Item(n) => pack.item_image(n).unwrap_or_else(|| {
            let mut img = Rgba::missing(16);
            img.data.fill(0);
            img
        }),
        // (v179) Bloc récent : sa texture si le pack l'a, sinon le repli (sans avertir).
        TexSrc::Or(n, fallback) => pack
            .block_image(n)
            .unwrap_or_else(|| resolve(pack, fallback)),
        TexSrc::Truss => truss(&ALUMINIUM),
        TexSrc::BlackTruss => truss(&BLACK_90),
        TexSrc::Machine(kind, face) => machine(*kind, *face),
        TexSrc::Speaker(face) => speaker(*face),
    }
}

/// (v388) Le haut-parleur (`TexSrc::Speaker`) : un caisson noir ; sur les côtés (`face` 1),
/// derrière une grille, un boomer en bas (sa suspension, son cône, son cache-noyau) et un
/// tweeter en haut ; dessus et dessous (0), le caisson et sa poignée.
fn speaker(face: u8) -> Rgba {
    const CASE: [u8; 3] = [24, 24, 27];
    const EDGE: [u8; 3] = [46, 46, 52];
    const GRILLE: [u8; 3] = [34, 35, 39];
    const DOT: [u8; 3] = [52, 54, 60];
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for i in 0..256usize {
        let (x, y) = ((i % 16) as f32, (i / 16) as f32);
        let edge = !(1.0..=14.0).contains(&x) || !(1.0..=14.0).contains(&y);
        let mut c = if edge { EDGE } else { CASE };
        if face == 1 && !edge {
            // La grille, ses trous un pixel sur deux.
            c = if (i % 16 + i / 16) % 2 == 0 { DOT } else { GRILLE };
            let r = |cx: f32, cy: f32| ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt();
            let woofer = r(7.5, 9.5);
            let tweeter = r(7.5, 3.5);
            if woofer < 1.3 {
                c = [70, 72, 80];
            } else if woofer < 3.6 {
                c = [16, 16, 18];
            } else if woofer < 4.6 {
                c = [58, 60, 66];
            } else if woofer < 5.3 {
                c = [12, 12, 14];
            } else if tweeter < 1.1 {
                c = [150, 154, 164];
            } else if tweeter < 2.0 {
                c = [12, 12, 14];
            }
        } else if face == 0 && !edge && (4.0..12.0).contains(&x) && (6.0..10.0).contains(&y) {
            // La poignée, creusée dans le caisson.
            c = if y < 7.0 { [10, 10, 12] } else { [36, 36, 40] };
        }
        data.extend(c);
        data.push(255);
    }
    Rgba {
        width: 16,
        height: 16,
        data,
    }
}

/// (v377) Le carter d'une machine de soirée (`TexSrc::Machine`) : ce que montre le bloc tenu
/// en main et dans l'inventaire. Un boîtier anthracite au bord plus clair ; sur les côtés, ce
/// qui fait reconnaître la machine : la lentille bleutée de la lyre, la fente rouge du laser
/// au-dessus d'une bande jaune et noire, le réflecteur clair du stroboscope et son tube.
fn machine(kind: u8, face: u8) -> Rgba {
    const CASE: [u8; 3] = [36, 38, 44];
    const EDGE: [u8; 3] = [66, 70, 78];
    const DARK: [u8; 3] = [18, 19, 23];
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for i in 0..256usize {
        let (x, y) = ((i % 16) as i32, (i / 16) as i32);
        // (Le bloc ne montre que le milieu de l'image : sa boîte va du pixel 2 au pixel 14.)
        let border = x == 2 || x == 13 || y == 2 || y == 13 || (face == 1 && y == 15);
        let mut c = if border { EDGE } else { CASE };
        let (dx, dy) = (x as f32 - 7.5, y as f32 - 7.5);
        let r = (dx * dx + dy * dy).sqrt();
        match (kind, face) {
            // Lyre : sa lentille, vue de dessus comme de côté.
            (0, 0 | 1) => {
                let r = if face == 1 { (dx * dx + (dy + 0.5) * (dy + 0.5)).sqrt() } else { r };
                if r < 1.6 {
                    c = [150, 205, 255];
                } else if r < 3.4 {
                    c = [34, 52, 84];
                } else if r < 4.4 {
                    c = [128, 134, 146];
                }
            }
            // Laser : la fente d'où sortent les rayons, la bande d'avertissement.
            (1, 1) => {
                if (7..=8).contains(&y) && (5..=10).contains(&x) {
                    c = [255, 48, 40];
                } else if (6..=9).contains(&y) && (4..=11).contains(&x) {
                    c = DARK;
                } else if (11..=12).contains(&y) && (3..=12).contains(&x) {
                    c = if (x + y) % 4 < 2 { [232, 196, 40] } else { DARK };
                }
            }
            // Laser, dessus : ses ailettes.
            (1, 0) => {
                if (4..=11).contains(&x) && (4..=11).contains(&y) && y % 2 == 0 {
                    c = DARK;
                }
            }
            // Stroboscope : son réflecteur et son tube.
            (2, 1) => {
                if (7..=8).contains(&y) && (4..=11).contains(&x) {
                    c = [250, 250, 255];
                } else if (4..=11).contains(&y) && (3..=12).contains(&x) {
                    c = [176, 182, 192];
                }
            }
            // Stroboscope, dessus : ses ouïes.
            (2, 0) => {
                if (5..=10).contains(&x) && (y == 5 || y == 7 || y == 9) {
                    c = DARK;
                }
            }
            // Dessous : quatre patins.
            (_, 2) if (x == 4 || x == 11) && (y == 4 || y == 11) => {
                c = DARK;
            }
            _ => {}
        }
        let h = ((i as u32).wrapping_mul(2654435761) >> 24) as f32 / 255.0;
        let k = 0.96 + 0.07 * h;
        data.extend(c.map(|v| (v as f32 * k).min(255.0) as u8));
        data.push(255);
    }
    Rgba {
        width: 16,
        height: 16,
        data,
    }
}

/// (v376) Tubes de la poutre de scène : aluminium brossé (sombre, moyen, clair).
const ALUMINIUM: [[u8; 3]; 3] = [[118, 124, 132], [158, 164, 172], [206, 210, 216]];

/// (v387) « Une version noire à 90 % » : le tube moyen à 10 % du blanc (26 sur 255), le
/// sombre et le clair dans le même rapport que l'aluminium (le relief des tubes reste).
const BLACK_90: [[u8; 3]; 3] = [[19, 19, 20], [26, 26, 27], [34, 34, 36]];

/// (v376) Le treillis de la poutre de scène (`registry::truss_pixel`) : des tubes (`tube` :
/// trois clartés, un léger grain), transparent entre eux.
fn truss(tube: &[[u8; 3]; 3]) -> Rgba {
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for i in 0..256usize {
        match minelib_world::registry::truss_pixel(i % 16, i / 16) {
            Some(shade) => {
                let h = ((i as u32).wrapping_mul(2654435761) >> 24) as f32 / 255.0;
                let k = 0.95 + 0.08 * h;
                let c = tube[usize::from(shade).min(2)];
                data.extend(c.map(|v| (v as f32 * k).min(255.0) as u8));
                data.push(255);
            }
            None => data.extend_from_slice(&[0, 0, 0, 0]),
        }
    }
    Rgba {
        width: 16,
        height: 16,
        data,
    }
}

/// Verre teinté à partir du verre incolore : le vide prend la couleur, translucide ; le
/// cadre et les reflets se teintent en restant plus clairs. Blanc : inchangé.
fn stained(mut img: Rgba, tint: [u8; 3]) -> Rgba {
    if tint == [255; 3] {
        return img;
    }
    for px in img.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            px[..3].copy_from_slice(&tint);
            px[3] = 96;
        } else {
            for k in 0..3 {
                let c = tint[k] as f32 * 0.6 + 255.0 * 0.4;
                px[k] = (px[k] as f32 * c / 255.0) as u8;
            }
            px[3] = px[3].max(150);
        }
    }
    img
}

/// Verre raccordé : les bords du masque (1 haut, 2 droite, 4 bas, 8 gauche) prennent la
/// couleur la plus fréquente de l'intérieur (transparent pour le verre incolore). Un coin
/// ne disparaît que si ses deux bords disparaissent.
fn connected(mut img: Rgba, mask: u8) -> Rgba {
    let (w, h) = (img.width as usize, img.height as usize);
    if mask == 0 || w < 4 || h < 4 {
        return img;
    }
    let edge = (w / 16).max(1);
    let px = |img: &Rgba, x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [
            img.data[i],
            img.data[i + 1],
            img.data[i + 2],
            img.data[i + 3],
        ]
    };
    let mut counts: std::collections::HashMap<[u8; 4], usize> = Default::default();
    for y in edge..h - edge {
        for x in edge..w - edge {
            *counts.entry(px(&img, x, y)).or_default() += 1;
        }
    }
    let fill = counts
        .into_iter()
        .max_by_key(|&(c, n)| (n, c))
        .map_or([0; 4], |(c, _)| c);
    for y in 0..h {
        for x in 0..w {
            let top = y < edge;
            let bottom = y >= h - edge;
            let left = x < edge;
            let right = x >= w - edge;
            let edges = [(top, 1u8), (right, 2), (bottom, 4), (left, 8)];
            let on: Vec<u8> = edges.iter().filter(|e| e.0).map(|e| e.1).collect();
            if !on.is_empty() && on.iter().all(|&b| mask & b != 0) {
                let i = (y * w + x) * 4;
                img.data[i..i + 4].copy_from_slice(&fill);
            }
        }
    }
    img
}

/// Moitié d'une bannière de deux blocs : la moitié du haut perd la rangée du bas de la
/// texture, celle du bas (retournée, pour ne pas répéter le motif) perd sa rangée du haut,
/// remplacées par des rangées du milieu : pas de bord foncé à la jointure.
fn banner_half(mut img: Rgba, lower: bool) -> Rgba {
    let (w, h) = (img.width as usize, img.height as usize);
    if h < 4 {
        return img;
    }
    let row = |img: &Rgba, y: usize| img.data[y * w * 4..(y + 1) * w * 4].to_vec();
    if lower {
        // Retournée de haut en bas.
        let rows: Vec<Vec<u8>> = (0..h).rev().map(|y| row(&img, y)).collect();
        img.data = rows.concat();
    }
    // Rangée(s) de bord à la jointure (1 pixel sur 16, plus sur les textures HD).
    let edge = (h / 16).max(1);
    for k in 0..edge {
        let (dst, src) = if lower {
            (k, h / 2 + k)
        } else {
            (h - 1 - k, h / 2 - 1 - k)
        };
        let r = row(&img, src);
        img.data[dst * w * 4..(dst + 1) * w * 4].copy_from_slice(&r);
    }
    img
}

/// Couleur unie avec un léger grain (16 × 16), pour les blocs absents du pack.
fn flat(c: [u8; 3]) -> Rgba {
    let mut data = Vec::with_capacity(16 * 16 * 4);
    for i in 0..256u32 {
        let h = (i.wrapping_mul(2654435761) >> 24) as f32 / 255.0;
        let k = 0.94 + 0.1 * h;
        data.extend_from_slice(&[
            (c[0] as f32 * k).min(255.0) as u8,
            (c[1] as f32 * k).min(255.0) as u8,
            (c[2] as f32 * k).min(255.0) as u8,
            255,
        ]);
    }
    Rgba {
        width: 16,
        height: 16,
        data,
    }
}

/// Donne aux pixels entièrement transparents (trous d'une trappe, d'une porte, feuillage)
/// la couleur moyenne de leurs voisins visibles. Ils restent transparents, mais vus de loin
/// la carte graphique mélange les pixels voisins : sans cela la couleur cachée du trou
/// (souvent du blanc) déteint sur le bord et fait des points clairs, comme si on voyait
/// à travers le bloc.
pub fn bleed_transparent(img: &mut Rgba) {
    let (w, h) = (img.width as i32, img.height as i32);
    let visible: Vec<bool> = img.data.chunks_exact(4).map(|p| p[3] > 0).collect();
    if visible.iter().all(|&v| v) || !visible.iter().any(|&v| v) {
        return;
    }
    let mut known = visible;
    // De proche en proche, jusqu'à ce que tous les trous aient une couleur.
    for _ in 0..(w + h) {
        let prev = known.clone();
        let mut changed = false;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if prev[i] {
                    continue;
                }
                let (mut acc, mut n) = ([0u32; 3], 0u32);
                for (dx, dy) in [
                    (1, 0),
                    (-1, 0),
                    (0, 1),
                    (0, -1),
                    (1, 1),
                    (-1, -1),
                    (1, -1),
                    (-1, 1),
                ] {
                    // La texture se répète d'un bloc à l'autre.
                    let j = ((y + dy).rem_euclid(h) * w + (x + dx).rem_euclid(w)) as usize;
                    if prev[j] {
                        for (k, v) in acc.iter_mut().enumerate() {
                            *v += img.data[j * 4 + k] as u32;
                        }
                        n += 1;
                    }
                }
                if let Some(mean) = acc
                    .map(|v| v.checked_div(n))
                    .into_iter()
                    .collect::<Option<Vec<u32>>>()
                {
                    for (k, v) in mean.into_iter().enumerate() {
                        img.data[i * 4 + k] = v as u8;
                    }
                    known[i] = true;
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

pub fn load_block_textures(pack: &ResourcePack) -> BlockTextures {
    // Les textures animées (bandes verticales) : on garde la première image.
    let mut images: Vec<Rgba> = registry()
        .textures
        .iter()
        .map(|t| {
            let mut img = resolve(pack, t);
            bleed_transparent(&mut img);
            if img.height > img.width {
                crop(&img, img.width)
            } else {
                img
            }
        })
        .collect();
    // Toutes les couches à la même taille : la résolution la plus courante du pack
    // (32 px pour un pack 32x, même s'il contient quelques images plus grandes).
    let mut counts: HashMap<u32, usize> = HashMap::new();
    for i in &images {
        *counts.entry(i.width.next_power_of_two()).or_default() += 1;
    }
    let size = counts
        .into_iter()
        .max_by_key(|&(w, n)| (n, w))
        .map(|(w, _)| w)
        .unwrap_or(16)
        .clamp(16, 256);
    for img in &mut images {
        if img.width != size || img.height != size {
            *img = img.resize_nearest(size, size);
        }
    }
    // Pixels pleins (grille 16 × 16) : le maillage ferme les bords des trous des blocs
    // fins (trappes, portes).
    let masks = images
        .iter()
        .map(|img| {
            std::array::from_fn(|v| {
                (0..16).fold(0u16, |m, u| {
                    let x = (u * img.width + img.width / 2) / 16;
                    let y = (v as u32 * img.height + img.height / 2) / 16;
                    let a = img.data[((y * img.width + x) * 4 + 3) as usize];
                    if a > 127 {
                        m | 1 << u
                    } else {
                        m
                    }
                })
            })
        })
        .collect();
    minelib_world::mesh::set_cutouts(masks);
    BlockTextures {
        size,
        layers: images,
    }
}

fn crop(img: &Rgba, h: u32) -> Rgba {
    Rgba {
        width: img.width,
        height: h,
        data: img.data[..(img.width * h * 4) as usize].to_vec(),
    }
}

/// Niveau de mipmap suivant (moyenne 2×2, pondérée par l'alpha).
pub fn downsample(img: &Rgba) -> Rgba {
    let (w, h) = ((img.width / 2).max(1), (img.height / 2).max(1));
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0u32; 4];
            let mut plain = [0u32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let p = img.pixel(
                    (x * 2 + dx).min(img.width - 1),
                    (y * 2 + dy).min(img.height - 1),
                );
                let a = p[3] as u32;
                for k in 0..3 {
                    acc[k] += p[k] as u32 * a;
                    plain[k] += p[k] as u32;
                }
                acc[3] += a;
            }
            // Tout transparent : la couleur (déjà celle des voisins visibles) est gardée.
            if acc[3] == 0 {
                data.extend_from_slice(&[
                    (plain[0] / 4) as u8,
                    (plain[1] / 4) as u8,
                    (plain[2] / 4) as u8,
                    0,
                ]);
                continue;
            }
            let a = acc[3];
            data.extend_from_slice(&[
                (acc[0] / a) as u8,
                (acc[1] / a) as u8,
                (acc[2] / a) as u8,
                (acc[3] / 4) as u8,
            ]);
        }
    }
    Rgba {
        width: w,
        height: h,
        data,
    }
}

// ---------------------------------------------------------------- atlas d'interface

pub const ATLAS_SIZE: u32 = 2048;
/// La police 8×8 occupe le coin (0, 0) : 16 × 16 cases de 8 px.
pub const FONT_CELL: u32 = 8;
/// (v490) Côté du logo du jeu dans l'atlas (`gui/logo`), en pixels.
pub const LOGO_SIZE: u32 = 128;

/// Éléments d'interface chargés depuis `textures/gui/`.
pub const GUI_SPRITES: &[&str] = &[
    "button",
    "button_hover",
    "button_disabled",
    "panel",
    "panel_dark",
    "slot",
    "slot_highlight",
    "hotbar_selected",
    "menu_background",
    "crosshair",
    "checkbox_on",
    "checkbox_off",
    "icons/health_full",
    "icons/health_half",
    "icons/health_empty",
];

pub struct GuiAtlas {
    pub image: Rgba,
    /// Nom → rectangle (x, y, l, h) dans l'atlas.
    pub sprites: HashMap<String, [u32; 4]>,
}

/// Rangement simple par étagères.
struct Packer {
    x: u32,
    y: u32,
    row: u32,
}

impl Packer {
    fn place(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        if self.x + w > ATLAS_SIZE {
            self.x = 0;
            self.y += self.row + 1;
            self.row = 0;
        }
        if self.y + h > ATLAS_SIZE {
            return None;
        }
        let p = (self.x, self.y);
        self.x += w + 1;
        self.row = self.row.max(h);
        Some(p)
    }
}

pub fn build_gui_atlas(pack: &ResourcePack, font: &[u8]) -> GuiAtlas {
    let mut image = Rgba {
        width: ATLAS_SIZE,
        height: ATLAS_SIZE,
        data: vec![0; (ATLAS_SIZE * ATLAS_SIZE * 4) as usize],
    };
    // Police : blanc, alpha = couverture.
    for y in 0..128u32 {
        for x in 0..128u32 {
            let i = ((y * ATLAS_SIZE + x) * 4) as usize;
            let a = font[(y * 128 + x) as usize];
            image.data[i..i + 4].copy_from_slice(&[255, 255, 255, a]);
        }
    }
    let mut sprites = HashMap::new();
    // (v490) Le logo du jeu (écran de chargement) : à droite de la police, dans la bande que
    // le rangement n'utilise pas (il commence sous elle) : aucune icône n'en perd sa place.
    if let Some(logo) =
        minelib_assets::logo().filter(|l| l.width == LOGO_SIZE && l.height == LOGO_SIZE)
    {
        let (px, py) = (136u32, 0u32);
        for y in 0..logo.height {
            let src = ((y * logo.width) * 4) as usize;
            let dst = (((py + y) * ATLAS_SIZE + px) * 4) as usize;
            image.data[dst..dst + (logo.width * 4) as usize]
                .copy_from_slice(&logo.data[src..src + (logo.width * 4) as usize]);
        }
        sprites.insert("gui/logo".to_string(), [px, py, logo.width, logo.height]);
    }
    let mut packer = Packer {
        x: 0,
        y: 129,
        row: 0,
    };
    let mut add =
        |name: String, img: &Rgba, image: &mut Rgba, sprites: &mut HashMap<String, [u32; 4]>| {
            let Some((px, py)) = packer.place(img.width, img.height) else {
                log::warn!("atlas d'interface plein, {name} ignoré");
                return false;
            };
            for y in 0..img.height {
                let src = ((y * img.width) * 4) as usize;
                let dst = (((py + y) * ATLAS_SIZE + px) * 4) as usize;
                image.data[dst..dst + (img.width * 4) as usize]
                    .copy_from_slice(&img.data[src..src + (img.width * 4) as usize]);
            }
            sprites.insert(name, [px, py, img.width, img.height]);
            true
        };

    for name in GUI_SPRITES {
        let img = pack.gui_image(name).unwrap_or_else(|| Rgba::missing(16));
        add(format!("gui/{name}"), &img, &mut image, &mut sprites);
    }
    // Torches : la flamme du pack recolorée selon le sel. (v179) Avant les icônes des
    // blocs, qui ne tiennent plus toutes dans l'atlas.
    let torch = pack
        .block_image("torch_on")
        .unwrap_or_else(|| Rgba::missing(16));
    let torch = if torch.height > torch.width {
        crop(&torch, torch.width)
    } else {
        torch
    };
    let torch = if torch.width != 16 {
        torch.resize_nearest(16, 16)
    } else {
        torch
    };
    add(
        "icon/torch".into(),
        &recolor_flame(&torch, WOOD_FLAME, true),
        &mut image,
        &mut sprites,
    );
    for (i, c) in CHEMICALS.iter().enumerate() {
        add(
            format!("icon/torch/{i}"),
            &recolor_flame(&torch, c.rgb, false),
            &mut image,
            &mut sprites,
        );
    }
    // Icônes 3D (vue isométrique) de tous les blocs, peintes depuis leurs vraies faces et
    // leur forme (dalles, escaliers, clôtures…) ; plantes : image plate.
    let layers: Vec<Rgba> = registry()
        .textures
        .iter()
        .map(|t| {
            let img = resolve(pack, t);
            if img.height > img.width {
                crop(&img, img.width)
            } else {
                img
            }
        })
        .collect();
    // (v179) Tant qu'il y a de la place (l'inventaire dessine ses icônes en 3D). (v424) Les
    // icônes calculées par lots sur tous les cœurs (2 s sur un seul chez Viendax, sur le
    // chemin de l'ouverture de la fenêtre), puis rangées dans l'ordre : le même atlas.
    let n = registry().len();
    let threads = std::thread::available_parallelism()
        .map_or(4, |t| t.get())
        .clamp(1, 16);
    let mut next = 1;
    'icons: while next < n {
        let end = (next + 64 * threads).min(n);
        for (k, icon) in block_icons(next..end, &layers, threads).iter().enumerate() {
            let block = BlockId((next + k) as u16);
            if !add(
                format!("icon/block/{}", block.0),
                icon,
                &mut image,
                &mut sprites,
            ) {
                break 'icons;
            }
        }
        next = end;
    }
    GuiAtlas { image, sprites }
}

/// (v424) Les icônes des blocs `range`, dans l'ordre, calculées sur `threads` fils.
fn block_icons(range: std::ops::Range<usize>, layers: &[Rgba], threads: usize) -> Vec<Rgba> {
    let ids: Vec<usize> = range.collect();
    let per = ids.len().div_ceil(threads.max(1)).max(1);
    std::thread::scope(|sc| {
        let parts: Vec<_> = ids
            .chunks(per)
            .map(|part| {
                sc.spawn(move || {
                    part.iter()
                        .map(|&i| block_icon(BlockId(i as u16), layers))
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        parts
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_else(|e| std::panic::resume_unwind(e)))
            .collect()
    })
}

pub const ICON_SIZE: u32 = 32;

/// Icône isométrique d'un bloc (32 × 32), comme dans l'inventaire de Minecraft : dessus
/// clair, côté gauche moyen, côté droit sombre.
pub fn block_icon(block: BlockId, layers: &[Rgba]) -> Rgba {
    use minelib_world::registry::Shape;
    let n = ICON_SIZE;
    let mut out = Rgba {
        width: n,
        height: n,
        data: vec![0; (n * n * 4) as usize],
    };
    let def = block.def();
    let tex = |i: u16| &layers[(i as usize).min(layers.len().saturating_sub(1))];
    if matches!(
        def.shape,
        Shape::Cross | Shape::Torch | Shape::WallTorch(_) | Shape::Invisible | Shape::Air
    ) {
        // Image plate, centrée.
        let t = tex(def.tex[1]).resize_nearest(n, n);
        return t;
    }
    if def.key.starts_with("banner_") {
        // Bannière : deux blocs de haut, comme posée (moitié du haut sur celle du bas, sans
        // bord à la jointure), sur toute la hauteur de l'icône.
        let (up, low) = (tex(def.tex[1]), tex(def.tex[2]));
        let w = n / 2;
        let x0 = (n - w) / 2;
        for y in 0..n {
            for x in 0..w {
                let (img, v) = if y < n / 2 {
                    (up, y as f32 / (n / 2) as f32)
                } else {
                    (low, (y - n / 2) as f32 / (n / 2) as f32)
                };
                let u = x as f32 / w as f32;
                let c = img.pixel(
                    ((u * img.width as f32) as u32).min(img.width - 1),
                    ((v * img.height as f32) as u32).min(img.height - 1),
                );
                let i = ((y * n + x0 + x) * 4) as usize;
                out.data[i..i + 4].copy_from_slice(&c);
            }
        }
        return out;
    }
    let boxes = if def.full {
        vec![([0u8; 3], [16u8; 3])]
    } else {
        def.boxes()
    };
    let mut boxes: Vec<_> = boxes
        .into_iter()
        .map(|(a, b)| (a.map(|v| v as f32 / 16.0), b.map(|v| v as f32 / 16.0)))
        .collect();
    // Du plus loin au plus proche (le regard vient de +X, +Y, +Z).
    boxes.sort_by(|p, q| {
        let k = |b: &([f32; 3], [f32; 3])| (0..3).map(|i| b.0[i] + b.1[i]).sum::<f32>();
        k(p).total_cmp(&k(q))
    });
    let k = 14.5f32;
    let (cx, cy) = (n as f32 / 2.0, n as f32 / 2.0);
    let project =
        |x: f32, y: f32, z: f32| ((x - z) * 0.866 * k + cx, (x + z) * 0.5 * k - y * k + cy);
    let mut plot = |sx: f32, sy: f32, c: [u8; 4], shade: f32| {
        let (px, py) = (sx.floor() as i32, sy.floor() as i32);
        if px < 0 || py < 0 || px >= n as i32 || py >= n as i32 || c[3] < 8 {
            return;
        }
        let i = ((py as u32 * n + px as u32) * 4) as usize;
        let a = c[3] as f32 / 255.0;
        for (ch, v) in c.iter().take(3).enumerate() {
            let src = *v as f32 * shade;
            out.data[i + ch] = (src * a + out.data[i + ch] as f32 * (1.0 - a)).round() as u8;
        }
        out.data[i + 3] = out.data[i + 3].max(c[3]);
    };
    let sample = |img: &Rgba, u: f32, v: f32| {
        let x = ((u.clamp(0.0, 0.9999)) * img.width as f32) as u32;
        let y = ((v.clamp(0.0, 0.9999)) * img.height as f32) as u32;
        img.pixel(x, y)
    };
    const STEP: f32 = 1.0 / 72.0;
    for (a, b) in boxes {
        // Côté gauche (+Z), côté droit (+X), puis le dessus (+Y).
        let mut u = a[0];
        while u < b[0] {
            let mut y = a[1];
            while y < b[1] {
                let (sx, sy) = project(u, y, b[2]);
                plot(sx, sy, sample(tex(def.tex[1]), u, 1.0 - y), 0.8);
                y += STEP;
            }
            u += STEP;
        }
        let mut w = a[2];
        while w < b[2] {
            let mut y = a[1];
            while y < b[1] {
                let (sx, sy) = project(b[0], y, w);
                plot(sx, sy, sample(tex(def.tex[1]), w, 1.0 - y), 0.6);
                y += STEP;
            }
            w += STEP;
        }
        let mut x = a[0];
        while x < b[0] {
            let mut z = a[2];
            while z < b[2] {
                let (sx, sy) = project(x, b[1], z);
                plot(sx, sy, sample(tex(def.tex[0]), x, z), 1.0);
                z += STEP;
            }
            x += STEP;
        }
    }
    out
}

/// Recolore la flamme (pixels clairs et saturés de la moitié haute) d'une image de torche.
fn recolor_flame(img: &Rgba, rgb: [u8; 3], keep: bool) -> Rgba {
    let mut out = img.clone();
    if keep {
        return out;
    }
    for y in 0..img.height / 2 {
        for x in 0..img.width {
            let [r, g, b, a] = img.pixel(x, y);
            if a == 0 {
                continue;
            }
            let bright = (r as u32 + g as u32 + b as u32) / 3;
            let sat = r.max(g).max(b) - r.min(g).min(b);
            if sat > 60 || bright > 200 {
                let k = (r.max(g).max(b) as f32 / 255.0).max(0.6);
                let i = ((y * img.width + x) * 4) as usize;
                for (c, v) in rgb.iter().enumerate() {
                    out.data[i + c] = (*v as f32 * k).min(255.0) as u8;
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v387) La poutre de scène noire : le même treillis (les mêmes trous), ses tubes d'un
    /// noir à 90 % (en moyenne 10 % du blanc), le relief des tubes gardé.
    #[test]
    fn the_black_truss_is_the_same_lattice_in_black() {
        let (alu, black) = (truss(&ALUMINIUM), truss(&BLACK_90));
        let (mut sum, mut n) = (0.0, 0.0);
        for (a, b) in alu.data.chunks_exact(4).zip(black.data.chunks_exact(4)) {
            assert_eq!(a[3], b[3], "les mêmes trous");
            if b[3] > 0 {
                sum += f32::from(b[0]) + f32::from(b[1]) + f32::from(b[2]);
                n += 3.0;
            }
        }
        let mean = sum / n / 255.0;
        assert!((mean - 0.1).abs() < 0.015, "{mean}");
        let light = |t: &[[u8; 3]; 3], k: usize| f32::from(t[k][0]);
        for k in [0, 2] {
            let (ra, rb) = (light(&ALUMINIUM, k) / light(&ALUMINIUM, 1), light(&BLACK_90, k) / light(&BLACK_90, 1));
            assert!((ra - rb).abs() < 0.05, "{k} : {ra} {rb}");
        }
    }

    #[test]
    fn builtin_pack_has_every_registry_texture() {
        let pack = ResourcePack::builtin().unwrap();
        for t in &registry().textures {
            // (v179) Bloc récent : son repli doit exister (le pack par défaut n'a pas
            // forcément la texture elle-même).
            let mut t = t;
            while let TexSrc::Or(_, fallback) = t {
                t = fallback;
            }
            if let TexSrc::Pack(n) | TexSrc::Tint(n, _) = t {
                // « missing » : damier dessiné par le jeu si le pack n'en a pas.
                assert!(
                    *n == "missing" || pack.block_image(n).is_some(),
                    "texture manquante : {n}"
                );
            }
        }
        let t = load_block_textures(&pack);
        assert_eq!(t.size, 16);
        assert_eq!(t.layers.len(), registry().textures.len());
        let m = downsample(&t.layers[1]);
        assert_eq!((m.width, m.height), (8, 8));
    }

    /// `MINELIB_PACK=/chemin/pack.zip cargo test -p minelib-render real_pack -- --nocapture`
    #[test]
    fn real_pack_coverage() {
        let Ok(path) = std::env::var("MINELIB_PACK") else {
            return;
        };
        let path = std::path::PathBuf::from(path);
        let info = minelib_assets::PackInfo {
            name: "test".into(),
            path,
        };
        let pack = ResourcePack::open(&info).unwrap();
        let mut missing = Vec::new();
        let mut names = Vec::new();
        for t in &registry().textures {
            if let TexSrc::Pack(n) | TexSrc::Tint(n, _) | TexSrc::Or(n, _) = t {
                names.push(*n);
                if pack.own_block_textures(&[n]) == 0 {
                    missing.push(*n);
                }
            }
        }
        println!(
            "{} / {} fournies ; absentes : {:?}",
            names.len() - missing.len(),
            names.len(),
            missing
        );
        let t = load_block_textures(&pack);
        println!("taille {}", t.size);
        assert!(missing.len() < names.len() / 4);
    }

    /// (v179) Planche des blocs ajoutés depuis `MINELIB_SHEET_FROM` (clé du premier bloc,
    /// `deepslate` par défaut), dessus et côté de chacun, avec le pack par défaut ou
    /// `MINELIB_PACK` : `MINELIB_SHEET=planche.ppm cargo test -p minelib-render block_sheet
    /// -- --ignored --nocapture` (image PPM ; l'ordre des blocs est écrit à l'écran).
    #[test]
    #[ignore]
    fn block_sheet() {
        let Ok(out) = std::env::var("MINELIB_SHEET") else {
            return;
        };
        let pack = match std::env::var("MINELIB_PACK") {
            Ok(path) => ResourcePack::open(&minelib_assets::PackInfo {
                name: "planche".into(),
                path: path.into(),
            })
            .unwrap(),
            Err(_) => ResourcePack::builtin().unwrap(),
        };
        let from = std::env::var("MINELIB_SHEET_FROM").unwrap_or_else(|_| "deepslate".into());
        let reg = registry();
        let first = reg.by_key(&from).expect("bloc de départ").0 as usize;
        let t = load_block_textures(&pack);
        let tile = 32u32;
        // Un bloc par famille (pas les escaliers, dalles et orientations).
        let defs: Vec<_> = reg.defs[first..]
            .iter()
            .filter(|d| !d.key.starts_with("stairs:") && !d.key.starts_with("slab:"))
            .filter(|d| !d.key.ends_with(":x") && !d.key.ends_with(":z"))
            .collect();
        let cols = 16u32;
        let rows = (defs.len() as u32).div_ceil(cols);
        let (w, h) = (cols * tile * 2 + cols * 4, rows * (tile + 4));
        let mut img = vec![[40u8, 44, 52]; (w * h) as usize];
        for (i, d) in defs.iter().enumerate() {
            println!("{i:>3} {}", d.key);
            let (cx, cy) = (
                (i as u32 % cols) * (tile * 2 + 4),
                (i as u32 / cols) * (tile + 4),
            );
            for (k, layer) in [d.tex[0], d.tex[1]].into_iter().enumerate() {
                let l = &t.layers[layer as usize].resize_nearest(tile, tile);
                for y in 0..tile {
                    for x in 0..tile {
                        let p = l.pixel(x, y);
                        if p[3] > 0 {
                            let at = (cy + y) * w + cx + k as u32 * tile + x;
                            img[at as usize] = [p[0], p[1], p[2]];
                        }
                    }
                }
            }
        }
        let mut ppm = format!("P6\n{w} {h}\n255\n").into_bytes();
        ppm.extend(img.iter().flatten());
        std::fs::write(out, ppm).unwrap();
    }

    #[test]
    fn gui_atlas_contains_sprites_and_torches() {
        let pack = ResourcePack::builtin().unwrap();
        let a = build_gui_atlas(&pack, &vec![0; 128 * 128]);
        assert!(a.sprites.contains_key("gui/button"));
        // (v490) Le logo du jeu : à côté de la police, sans toucher à la place des icônes.
        let logo = a.sprites["gui/logo"];
        assert_eq!(logo, [136, 0, LOGO_SIZE, LOGO_SIZE]);
        assert!(
            logo[1] + logo[3] <= 129 && logo[0] >= 128,
            "hors de la police et du rangement"
        );
        let i = (((64 * ATLAS_SIZE) + 136 + 64) * 4 + 3) as usize;
        assert!(a.image.data[i] > 200, "le milieu du logo est plein");
        assert!(a.sprites.contains_key("icon/torch/0"));
        assert!(a
            .sprites
            .contains_key(&format!("icon/block/{}", BlockId::GRASS.0)));
    }
}

#[cfg(test)]
mod bleed_tests {
    use super::*;

    #[test]
    fn holes_take_the_colour_around_them_and_stay_transparent() {
        // Planche brune avec un trou blanc transparent au milieu.
        let mut img = Rgba {
            width: 4,
            height: 4,
            data: [120u8, 80, 40, 255].repeat(16),
        };
        for i in [5usize, 6] {
            img.data[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 0]);
        }
        bleed_transparent(&mut img);
        assert_eq!(&img.data[5 * 4..5 * 4 + 4], &[120, 80, 40, 0]);
        let m = downsample(&img);
        assert!(m.data.chunks_exact(4).all(|p| p[0] == 120 && p[2] == 40));
    }
}
