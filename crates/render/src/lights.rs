//! Lumières dynamiques placées par le joueur : lumières ponctuelles et projecteurs, avec
//! leur couleur, leur portée, leur cône, des ombres en temps réel, de la lumière
//! volumétrique (rayons dans la poussière) et des motifs projetés (gobos).
//!
//! Inspiré d'IRLights (mod Minecraft de qualet, licence MIT) : même modèle de lumière
//! (fenêtre radiale de Frostbite, cône intérieur / extérieur, diffusion de
//! Henyey-Greenstein, gobo projeté dans le cône), réécrit pour le moteur de Minelib :
//!
//! - **éclairage** : tout se fait dans les shaders du monde et des entités (`dynlights.wgsl`),
//!   en avant (pas de G-buffer) ; l'écran est découpé en 32 × 18 tuiles et chaque tuile ne
//!   parcourt que les lumières qui peuvent la toucher ;
//! - **ombres** : le monde est fait de blocs, déjà rangés dans la grille du raytracing
//!   (128 × 96 × 128 autour de la caméra). La carte d'ombre de chaque lumière (une case
//!   d'un atlas pour un projecteur, six pour une lumière ponctuelle) est **calculée en
//!   lançant un rayon par texel dans cette grille** (`shadow_bake.wgsl`) : formes exactes des
//!   dalles, escaliers, clôtures, trous du feuillage. Elle est gardée tant que rien ne
//!   change : une lumière n'est recalculée que si elle bouge ou si un bloc change près d'elle
//!   (empreintes de la grille par cubes de 8 blocs), au plus quelques cases par image. Les
//!   joueurs (boîtes) font de l'ombre directement dans le shader ;
//! - **volumétrique** : passe en demi-résolution après le monde (`volumetric.wgsl`), puis
//!   recomposée en tenant compte de la profondeur (`vl_composite.wgsl`) ; le TAA lisse le
//!   tramage.

use std::collections::{HashMap, HashSet};

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

use crate::taa::COLOR_FORMAT;

/// Au plus autant de lumières dynamiques à la fois (les premières de la liste gardées).
pub const MAX_DYN_LIGHTS: usize = 256;
/// Tuiles de l'écran (chacune garde la liste des lumières qui peuvent la toucher).
pub const TILES_X: u32 = 32;
pub const TILES_Y: u32 = 18;
/// (v378) Tranches de distance à la caméra (`Z_BIN_SIZE` blocs chacune, la dernière jusqu'au
/// bout) : les lumières qui peuvent toucher un point à cette distance (voir `bin_tiles`).
pub const Z_BINS: u32 = 32;
pub const Z_BIN_SIZE: f32 = 4.0;
/// Mots des masques des tuiles : celles de l'écran, celle de la marge des rayons, puis les
/// tranches de distance.
const TILE_WORDS: usize = ((TILES_X * TILES_Y + 1 + Z_BINS) * WORDS) as usize;
const WORDS: u32 = (MAX_DYN_LIGHTS / 32) as u32;
/// Boîtes des joueurs (ombres) : autant que les ombres du soleil.
const MAX_BOXES: usize = crate::MAX_SHADOW_BOXES;
/// Cases d'ombre calculées au plus par image.
const MAX_JOBS: usize = 256;
/// Taille des gobos sur la carte graphique (ils sont ramenés à cette taille).
pub const GOBO_SIZE: u32 = 256;
pub const MAX_GOBOS: usize = 64;
/// Projecteur plus large que ça (angle total) : ombres en cube, comme une lumière ponctuelle.
const SPOT_MAP_MAX_DEG: f32 = 120.0;
/// (v365) Projecteur plus large que ça (angle total) : pas de gobo (un motif se projette devant
/// la lumière : au-delà de 180° son image n'a plus de bord).
const GOBO_MAX_DEG: f32 = 179.0;
/// Qualité des ombres : (taille de l'atlas, taille d'une case), en pixels.
pub const SHADOW_QUALITY: [(u32, u32); 4] = [(2048, 128), (4096, 256), (8192, 512), (8192, 1024)];
/// Noms des qualités d'ombre.
pub const SHADOW_QUALITY_NAMES: [&str; 4] = ["Basse", "Moyenne", "Haute", "Ultra"];
/// (v378) Cases par côté de l'atlas quand il faut plus de cartes d'ombre que la qualité n'en
/// donne (voir `shadow_layout`) : 1024 cases, 169 lumières ponctuelles.
pub const DENSE_SIDE: u32 = 32;
/// (v378) Côté de l'atlas (pixels) quand il en faut autant, au moins : des cases de 128 pixels.
const DENSE_ATLAS: u32 = 4096;
/// (v378) Images de suite où la moitié des cases de la qualité suffirait, avant de revenir à
/// son atlas (tout est alors refait : pas à chaque pas).
const DENSE_HOLD: u32 = 900;

/// (v378) Atlas et case des cartes d'ombre (pixels) à la qualité `quality`. `dense` : il faut
/// plus de cartes que cette qualité n'en donne (les lumières du jeu sur une carte qui en est
/// pleine : 41 seulement avaient la leur) : `DENSE_SIDE` cases par côté, dans un atlas de
/// `DENSE_ATLAS` pixels au moins. En qualité Basse : des cases de la même taille (128 px) dans
/// un atlas deux fois plus grand de côté (4096 px, 192 Mo de mémoire vidéo avec les cartes des
/// joueurs et des teintes, au lieu de 48), pas des cases plus petites : le bord des ombres
/// nettes est suivi dans la grille de blocs partout où la carte hésite, à deux texels d'un
/// bord, et des texels deux fois plus gros doublaient ce travail (Nuke, rendu logiciel).
pub fn shadow_layout(quality: u8, dense: bool) -> (u32, u32) {
    let (size, tile) = SHADOW_QUALITY[(quality as usize).min(SHADOW_QUALITY.len() - 1)];
    dense_layout(size, tile, dense, u32::MAX)
}

/// Atlas et case (pixels) : ceux de la qualité (`size`, `tile`), ou ceux qu'il faut pour
/// `DENSE_SIDE` cases par côté (`dense`). `max` : la plus grande texture que permet la carte
/// graphique (moins de cases, ou plus petites, si elle ne permet pas l'atlas voulu).
fn dense_layout(size: u32, tile: u32, dense: bool, max: u32) -> (u32, u32) {
    if !dense || size / tile.max(1) >= DENSE_SIDE {
        return (size.min(max.max(tile)), tile);
    }
    let size = size.max(DENSE_ATLAS).min(max.max(16));
    (size, (size / DENSE_SIDE).max(16))
}

const NOISE_SIZE: u32 = 32;
/// Lumière volumétrique en demi- ou quart de résolution : deux couches (jusqu'à la surface la
/// plus proche et jusqu'à la plus lointaine des pixels couverts), chacune trois demi-flottants
/// de lumière et un de profondeur.
const VL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
/// (v223) Rayons repris d'une image à l'autre (voir `fs_temporal`) : marge préparée autour de
/// l'écran, de chaque côté (part de l'image des rayons) ; ce que l'image de la marche y
/// trouve sans l'image du monde est cherché dans la grille de blocs.
const VL_MARGIN: f32 = 0.06;
/// La marge des tuiles de la marge (un peu plus large que `VL_MARGIN` : arrondis).
const VL_MARGIN_BIN: f32 = 0.09;
/// Part de la nouvelle image quand l'historique est bon (le reste : l'historique). (v251) 0,08
/// (0,12 avant) : la caméra immobile, moins de bruit.
const VL_NEW: f32 = 0.08;
/// (v251) Part de la nouvelle image en plus par bloc parcouru d'une image à l'autre (0,5 avant) :
/// à pied, 2,4 cm par image à 180 images par seconde, 0,22 en tout. (v384) 30 (6 avant), et
/// jusqu'à toute la nouvelle image (`VL_FRESH_MAX`) : « c'est le faisceau dans l'air qui traîne
/// derrière quand je me déplace, une trace qui reste un instant là où il était ; en tournant
/// seulement la souris, c'est parfait ». En se déplaçant, l'image d'avant des rayons ne se
/// reprend pas exactement (ils sont dans l'air, à des distances diverses) : à 0,26 de nouvelle
/// image par image (à pied, 144 images par seconde), le faisceau gardait sa place d'avant aux
/// bords, d'un côté plus clair, de l'autre plus sombre (écart de l'image à celle sans reprise,
/// sur sa scène : une bande le long de chaque bord). Déjà lissée le long des droites
/// épipolaires et sur 3 × 3 en se déplaçant, la nouvelle image peut tout compter : les bandes
/// disparaissent, le grain ne grandit pas (variation d'une image à l'autre dans le faisceau :
/// 0,43 → 0,47 sur 255), et après l'arrêt l'image se pose deux fois plus vite. La caméra qui
/// ne fait que tourner ne change rien (`delta` : le déplacement de l'œil seulement).
const VL_MOVE: f32 = 30.0;
/// (v384) Part de la nouvelle image au plus (0,5 avant), voir `VL_MOVE`.
const VL_FRESH_MAX: f32 = 1.0;

/// Part de la nouvelle image des rayons quand l'œil a fait `step` blocs depuis l'image d'avant
/// (voir `VL_NEW`, `VL_MOVE`).
fn vl_fresh(step: f32) -> f32 {
    (VL_NEW + step * VL_MOVE).min(VL_FRESH_MAX)
}
/// Caméra qui saute plus loin que ça d'une image à l'autre (téléportation) : historique oublié.
const VL_JUMP: f32 = 8.0;

/// (v443) Part du pré-lissage de l'image de la marche (`fs_prebox` : ses neuf voisins à parts
/// égales), fait avant la reprise, qui la lisse ensuite le long des droites des lumières.
///
/// « Quand je bouge ma souris ou que je me déplace il y a du bruit sur la scène derrière, ça ne
/// doit pas être possible » ; « la lumière doit être lisse jusqu'à au moins la vitesse maximale
/// de course + saut en même temps » (Viendax, 5 décembre). L'image de la marche est très
/// grumeleuse (16 pas par rayon : un rayon qui traverse un feuillage ou une poutre touche ses
/// faisceaux fins ou les manque) ; c'est l'image d'avant, reprise image après image, qui la
/// rend lisse. Dès qu'elle ne compte plus (`fresh` monte avec le chemin de la caméra, jusqu'à 1
/// à 2 blocs par seconde à 144 images par seconde ; ou elle ne vaut plus : une lyre qui tourne,
/// une lumière changée), il ne restait que sept voisins utiles le long de la droite, ou neuf
/// autour : la trame du tramage à l'écran. Les deux à la suite en font une soixantaine, de quoi
/// rester lisse sans image d'avant, à n'importe quelle vitesse.
///
/// 0 : pas de pré-lissage (caméra immobile ou qui tourne, image d'avant bonne : l'image est
/// celle d'avant cette version, au pixel près) ; 1 : tout (plus d'image d'avant du tout, ou
/// plus de 0,3 de nouvelle image par image). Entre les deux, la même pente que le lissage de la
/// part nouvelle d'avant (`moving` de `fs_temporal`).
fn vl_prebox(fresh: f32, valid: bool) -> f32 {
    if valid {
        smoothstep(0.1, 0.3, fresh)
    } else {
        1.0
    }
}

/// (v223) Image des rayons effacée puis écrite par une passe.
fn vl_attach(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
    Some(wgpu::RenderPassColorAttachment {
        view,
        resolve_target: None,
        ops: wgpu::Operations {
            load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
            store: wgpu::StoreOp::Store,
        },
    })
}

/// (v223) `VlFrame` des shaders des rayons (volumetric.wgsl, vl_composite.wgsl).
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Default)]
struct VlFrameGpu {
    cur_rel: [[f32; 4]; 4],
    prev_rel: [[f32; 4]; 4],
    delta: [f32; 4],
    margin: [f32; 4],
    size: [f32; 4],
    jitter: [f32; 4],
    /// (v251) x = lumières posées à rayons dans `lights` (au plus `VL_EPI_LIGHTS`) ; y = demi-
    /// longueur la plus grande du lissage le long des droites épipolaires (pixels des rayons).
    epi: [f32; 4],
    /// (v251) Deux vec4 par lumière : position depuis la caméra et portée ; force (x).
    lights: [[f32; 4]; 2 * VL_EPI_LIGHTS],
}

/// (v251) Lumières posées à rayons connues de la reprise (les plus fortes vues d'ici) : chaque
/// pixel est lissé le long de la droite qui va au point de l'écran de celle qui y compte le
/// plus (voir `fs_temporal`). (v406) 16 (8 avant) : une scène de soirée (neuf lyres et quatre
/// lumières de l'éditeur chez Viendax) en a plus de 8 ; une lumière laissée de côté ne guide
/// jamais le lissage de son propre faisceau.
const VL_EPI_LIGHTS: usize = 16;
/// (v251) Demi-longueur la plus grande de ce lissage (pixels des rayons) : 8, soit 32 pixels de
/// l'image au quart de la résolution.
const VL_EPI_HALF: f32 = 8.0;
/// (v418) Au-delà de `VL_EXT_SEEN / densité` blocs d'une lumière, ses rayons ne se voient plus :
/// l'absorption de la marche (Beer-Lambert, `exp(−densité × distance)` depuis la lumière, puis
/// jusqu'à l'œil) n'en laisse pas 2 %. Pour le choix de la lumière du lissage, sa portée s'arrête
/// là (`vl_epi_lights`) : 80 blocs à la densité de 0,05 (rien ne change en deçà), 8 à 0,5.
const VL_EXT_SEEN: f32 = 4.0;

/// (v251) Les lumières posées à rayons les plus fortes vues de `eye`, pour la reprise : (position
/// depuis la caméra et portée ; force, et (v406) pour un projecteur son axe plié en deux nombres
/// (`vl_oct`) et le cosinus du demi-angle de son cône, 2 sinon), au plus `VL_EPI_LIGHTS`. Force :
/// luminance de la couleur × intensité × force des rayons × densité (× la part du ciel
/// qu'éclaire un projecteur) ; les plus fortes d'abord, la distance de la caméra à leur sphère
/// comptée.
fn vl_epi_lights(lights: &[DynLight], eye: Vec3) -> Vec<([f32; 4], [f32; 4])> {
    let mut out: Vec<([f32; 4], [f32; 4], f32)> = lights
        .iter()
        .filter(|l| l.owner == 0 && l.beam > 0.0 && l.intensity > 0.0)
        .map(|l| {
            let rel = Vec3::from(l.pos) - eye;
            let [r, g, b] = l.color;
            let lum = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(0.05 * r.max(g).max(b));
            let mut strength = lum * l.intensity * l.beam * l.density.max(1e-3);
            let mut cone = [0.0, 0.0, 2.0];
            if l.kind == DynKind::Spot {
                let half = (l.outer_deg * 0.5).to_radians().clamp(0.0, std::f32::consts::PI);
                strength *= 0.5 * (1.0 - half.cos());
                // (v406) Son cône, pour la part du regard qui y passe (`vl_cone_weight`) ; pas
                // pour un cône presque aussi large qu'une demi-sphère ou plus.
                if half < VL_CONE_MAX_HALF.to_radians() {
                    let [ox, oy] = vl_oct(unit_dir(l.dir));
                    cone = [ox, oy, half.cos()];
                }
            }
            // (v418) Pas plus loin que là où ses rayons se voient (`VL_EXT_SEEN`) : une lyre très
            // dense (densité 0,5, force 5, intensité 20) guidait le lissage dans tout son cône,
            // jusqu'à 73 blocs, alors que ses rayons s'y éteignent en quelques blocs ; le
            // faisceau d'une voisine qui y passait était lissé le long de ses droites, en travers
            // de ses bords (« ça bave »).
            let range = l
                .range
                .max(0.1)
                .min(VL_EXT_SEEN / l.density.clamp(0.0005, 2.0));
            let gap = (rel.length() - range).max(0.0);
            let rank = strength * range * range / (1.0 + gap * gap);
            ([rel.x, rel.y, rel.z, range], [strength, cone[0], cone[1], cone[2]], rank)
        })
        .collect();
    out.sort_by(|a, b| b.2.total_cmp(&a.2));
    out.truncate(VL_EPI_LIGHTS);
    out.into_iter().map(|(a, s, _)| (a, s)).collect()
}

/// (v406) Pixels de l'image des rayons par radian au milieu de l'écran : `cur_rel` (projection et
/// rotation de la caméra), hauteur de l'écran `height` (pixels), `k` pixels de l'écran par pixel
/// des rayons. L'échelle verticale de la projection est la longueur de la deuxième ligne de
/// `cur_rel` (la rotation n'y change rien).
fn vl_px_per_rad(cur_rel: &Mat4, height: u32, k: u32) -> f32 {
    let fy = Vec3::new(cur_rel.x_axis.y, cur_rel.y_axis.y, cur_rel.z_axis.y).length();
    fy * (height as f32 / k.max(1) as f32) * 0.5
}

/// (v406) Demi-angle (degrés) au-delà duquel le cône d'un projecteur ne compte plus à part
/// dans le choix de la lumière du lissage (il éclaire presque comme une lumière ponctuelle).
const VL_CONE_MAX_HALF: f32 = 80.0;

/// (v406) Direction unitaire pliée en deux nombres (octaèdre) ; `vl_oct_decode` de
/// vl_composite.wgsl la déplie.
fn vl_oct(d: Vec3) -> [f32; 2] {
    let n = d / (d.x.abs() + d.y.abs() + d.z.abs()).max(1e-9);
    if n.z >= 0.0 {
        [n.x, n.y]
    } else {
        let sx = if n.x >= 0.0 { 1.0 } else { -1.0 };
        let sy = if n.y >= 0.0 { 1.0 } else { -1.0 };
        [(1.0 - n.y.abs()) * sx, (1.0 - n.x.abs()) * sy]
    }
}

/// (v406) `vl_oct_decode` de vl_composite.wgsl.
#[cfg(test)]
fn vl_oct_decode(e: [f32; 2]) -> Vec3 {
    let mut n = Vec3::new(e[0], e[1], 1.0 - e[0].abs() - e[1].abs());
    let t = (-n.z).max(0.0);
    n.x += if n.x >= 0.0 { -t } else { t };
    n.y += if n.y >= 0.0 { -t } else { t };
    n.normalize()
}

/// (v263) `smoothstep` de WGSL : 0 avant `a`, 1 après `b`, en S entre les deux.
fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// (v399) Ce que diffuse vers l'œil, à peu près, une lumière de force `strength` (celle de
/// `vl_epi_lights`) et de portée `r` que le regard passe à `b` blocs, de `a` à `c` autour de son
/// point le plus proche d'elle : le même calcul que `vl_main_weight` de vl_composite.wgsl, qui
/// choisit la lumière le long des droites de laquelle les rayons d'un pixel sont lissés.
#[cfg(test)]
fn vl_main_weight(strength: f32, r: f32, b: f32, a: f32, c: f32) -> f32 {
    let bb = b.max(1e-3);
    let k = (1.0 - bb / r).max(0.0);
    strength * k * k * ((c / bb).atan() - (a / bb).atan()) / bb
}

/// (v399) `vl_main_light` de vl_composite.wgsl, pour le ciel (rien ne s'arrête) : l'indice de
/// la lumière (`vl_epi_lights`) qui compte le plus le long du regard `d` (unitaire). (v406)
/// `cones` faux : comme avant la v406 (le cône d'un projecteur ignoré), pour les essais.
#[cfg(test)]
fn vl_main_light_with(found: &[([f32; 4], [f32; 4])], d: Vec3, cones: bool) -> Option<usize> {
    let mut best = (0.0, None);
    for (i, (a, l)) in found.iter().enumerate() {
        let strength = l[0];
        let rel = Vec3::new(a[0], a[1], a[2]);
        let r = a[3].max(1e-3);
        let t0 = rel.dot(d);
        let b2 = (rel.length_squared() - t0 * t0).max(0.0);
        if b2 >= r * r {
            continue;
        }
        let h = (r * r - b2).sqrt();
        let (ta, tb) = ((t0 - h).max(0.0), t0 + h);
        if tb <= ta {
            continue;
        }
        let mut w = vl_main_weight(strength, r, b2.sqrt(), ta - t0, tb - t0);
        if cones && l[3] < 1.5 {
            let axis = vl_oct_decode([l[1], l[2]]);
            let full = strength / (0.5 * (1.0 - l[3])).max(1e-6);
            let cone = VlCone { p: rel, axis, cs: l[3], px_per_rad: VL_TEST_PX_PER_RAD, half: VL_EPI_HALF };
            let tip = 1.0 / (1.0 + b2 / (VL_TIP * VL_TIP));
            w = (w * tip).max(vl_cone_weight(full, r, &cone, d, ta, tb, t0, b2.sqrt()));
        }
        if w > best.0 {
            best = (w, Some(i));
        }
    }
    best.1
}

/// (v419) `vl_main_light` de vl_composite.wgsl pour le ciel, comme `vl_main_light_with` : la
/// lumière qui compte le plus le long du regard `d`, la suivante, et sa part (son poids sur celui
/// de la première).
#[cfg(test)]
fn vl_main_two(found: &[([f32; 4], [f32; 4])], d: Vec3) -> (Option<usize>, Option<usize>, f32) {
    let (mut first, mut next) = ((0.0f32, None), (0.0f32, None));
    for (i, (a, l)) in found.iter().enumerate() {
        let strength = l[0];
        let rel = Vec3::new(a[0], a[1], a[2]);
        let r = a[3].max(1e-3);
        let t0 = rel.dot(d);
        let b2 = (rel.length_squared() - t0 * t0).max(0.0);
        if b2 >= r * r {
            continue;
        }
        let h = (r * r - b2).sqrt();
        let (ta, tb) = ((t0 - h).max(0.0), t0 + h);
        if tb <= ta {
            continue;
        }
        let mut w = vl_main_weight(strength, r, b2.sqrt(), ta - t0, tb - t0);
        if l[3] < 1.5 {
            let axis = vl_oct_decode([l[1], l[2]]);
            let full = strength / (0.5 * (1.0 - l[3])).max(1e-6);
            let cone = VlCone { p: rel, axis, cs: l[3], px_per_rad: VL_TEST_PX_PER_RAD, half: VL_EPI_HALF };
            let tip = 1.0 / (1.0 + b2 / (VL_TIP * VL_TIP));
            w = (w * tip).max(vl_cone_weight(full, r, &cone, d, ta, tb, t0, b2.sqrt()));
        }
        if w > first.0 {
            next = first;
            first = (w, Some(i));
        } else if w > next.0 {
            next = (w, Some(i));
        }
    }
    let share = if first.0 > 0.0 { next.0 / first.0 } else { 0.0 };
    (first.1, next.1, share)
}

/// (v419) Pour les essais : la droite épipolaire de la lumière vue en `rel` au pixel du milieu de
/// l'écran, qui regarde vers `d` (sa direction dans le plan de l'écran : vers le point de l'écran
/// de la lumière), et la demi-longueur de son lissage (`vl_epipolar` : la moitié de la distance à
/// ce point au plus, `VL_EPI_HALF` au plus).
#[cfg(test)]
fn vl_line_at(rel: Vec3, d: Vec3) -> (Vec3, f32) {
    let p = rel - d * rel.dot(d);
    let pl = p.length();
    if pl < 1e-6 {
        return (Vec3::ZERO, 0.0);
    }
    let dist = VL_TEST_PX_PER_RAD * pl / rel.dot(d).abs().max(1e-6);
    (p / pl, VL_EPI_HALF.min(0.5 * dist))
}

/// (v419) `vl_mix_half` de vl_composite.wgsl et ses constantes : la demi-longueur `half` du
/// lissage le long des droites de la première lumière, raccourcie selon la part `share` de la
/// deuxième et l'écart `cross` (1 − |cos|) de leurs droites.
#[cfg(test)]
const VL_MIX: [f32; 5] = [0.05, 0.4, 0.01, 0.06, 2.0];

#[cfg(test)]
fn vl_mix_half(half: f32, share: f32, cross: f32) -> f32 {
    if half < 1.0 {
        return half;
    }
    let mixed = smoothstep(VL_MIX[0], VL_MIX[1], share) * smoothstep(VL_MIX[2], VL_MIX[3], cross);
    (half * (1.0 - mixed)).max(half.min(VL_MIX[4]))
}

#[cfg(test)]
fn vl_main_light(found: &[([f32; 4], [f32; 4])], d: Vec3) -> Option<usize> {
    vl_main_light_with(found, d, true)
}

/// (v406) Distance au sommet d'un projecteur (blocs) où, hors de son cône, il ne compte plus que
/// pour moitié dans le choix de la lumière du lissage (`VL_TIP` de vl_composite.wgsl) : sa pointe
/// (v399 : « jusqu'à un bloc et demi, vu de 8 blocs »).
#[cfg(test)]
const VL_TIP: f32 = 1.5;

/// (v406) Pour les essais : pixels des rayons par radian au milieu de l'écran (1600 × 900,
/// champ de 75°, un pixel des rayons pour 4 × 4).
#[cfg(test)]
const VL_TEST_PX_PER_RAD: f32 = 146.6;

/// (v406) Le cône d'un projecteur vu de la caméra, pour `vl_cone_weight` : sommet depuis la
/// caméra, axe, cosinus du demi-angle ; pixels des rayons par radian au milieu de l'écran
/// (`VlFrame::epi` z) et demi-longueur du lissage (y).
#[cfg(test)]
struct VlCone {
    p: Vec3,
    axis: Vec3,
    cs: f32,
    px_per_rad: f32,
    half: f32,
}

/// (v406) `vl_cone_weight` de vl_composite.wgsl : ce que diffuse vers l'œil, à peu près, la part
/// du regard `d` (de `s0` à `s1` blocs de la caméra) qui passe dans le cône `k` d'un projecteur
/// (force `st` sans la part du cône, portée `r`), d'autant moins que le faisceau y est large ou
/// loin de son bord à l'écran (au-delà de la demi-longueur du lissage), jusqu'à sa force connue
/// (avec la part du cône) ; le regard passe au plus près de son sommet à `t0` blocs de la caméra,
/// à `b` blocs de lui.
#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn vl_cone_weight(st: f32, r: f32, k: &VlCone, d: Vec3, s0: f32, s1: f32, t0: f32, b: f32) -> f32 {
    let (p, axis, cs) = (k.p, k.axis, k.cs);
    // Bords du cône le long du regard, comptés depuis son point le plus proche du sommet (voir le
    // shader) : (da t − qa)² = cs² (t² + b²).
    let (da, qa, c2) = (d.dot(axis), (p - d * t0).dot(axis), cs * cs);
    let al = da * da - c2;
    let mut cut = vec![s0];
    let mut roots = [-1e30f32, -1e30];
    let disc = qa * qa + b * b * al;
    if disc > 0.0 {
        let h = da * qa + if da * qa >= 0.0 { 1.0 } else { -1.0 } * cs * disc.sqrt();
        if al.abs() > 1e-6 && h.abs() > 1e-9 {
            roots = [h / al, (qa * qa - c2 * b * b) / h];
        } else if (da * qa).abs() > 1e-9 {
            roots[0] = (qa * qa - c2 * b * b) / (2.0 * da * qa);
        }
    }
    let (lo, hi) = (t0 + roots[0].min(roots[1]), t0 + roots[0].max(roots[1]));
    if lo > s0 && lo < s1 {
        cut.push(lo);
    }
    if hi > s0 && hi < s1 && hi > lo {
        cut.push(hi);
    }
    cut.push(s1);
    let bb = b.max(1e-3);
    let mut w = 0.0;
    for part in cut.windows(2) {
        let (a, c) = (part[0], part[1]);
        if c <= a {
            continue;
        }
        let m = 0.5 * (a + c);
        let v = d * m - p;
        let along = v.dot(axis);
        if along < cs * v.length() {
            continue;
        }
        let near = t0.clamp(a, c) - t0;
        let f = (1.0 - (b * b + near * near).sqrt() / r).max(0.0);
        let radius = along * (1.0 - cs * cs).max(0.0).sqrt() / cs.max(1e-3);
        let px = k.px_per_rad / m.max(0.05);
        let half = k.half.max(1.0);
        let near_edge = (half / ((radius - (v - axis * along).length()) * px).max(1e-3)).min(1.0);
        let narrow = (half / (radius * px).max(1e-3)).min(1.0);
        let part = (near_edge * near_edge * narrow * narrow).max(0.5 * (1.0 - cs));
        w += st * f * f * (((c - t0) / bb).atan() - ((a - t0) / bb).atan()) / bb * part;
    }
    w
}

/// (v223) Décalage de l'échantillon de la marche dans son carré, image `n` (suite de Halton
/// en base 2 et 3, huit positions) : de −0,5 à 0,5.
fn vl_jitter(n: u64) -> (f32, f32) {
    let halton = |mut i: u64, b: u64| {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        while i > 0 {
            f /= b as f32;
            r += f * (i % b) as f32;
            i /= b;
        }
        r
    };
    let i = n % 8 + 1;
    (halton(i, 2) - 0.5, halton(i, 3) - 0.5)
}

/// (v496) La marge de l'image des rayons (ce qui est hors de l'écran, tout autour) est-elle
/// marchée à cette image ? Elle ne sert qu'à l'image d'après : en tournant, ce qui entre à
/// l'écran y trouve son historique. `valid` : l'image d'avant vaut encore (rien n'a changé
/// dans les lumières à rayons) ; `was_valid` : c'était vrai à l'image d'avant.
///
/// - l'historique tient : une image sur deux (v223) ;
/// - il vient de tomber (une lumière réglée, la caméra qui saute) : tout de suite, il repart
///   avec elle ;
/// - il tombe image après image (des lumières à rayons qui bougent : les lyres d'une soirée) :
///   **jamais**. Celui de cette image sera jeté aussi, la marge avec : elle était pourtant
///   marchée à chaque image (un quart de pixels en plus, tous avec toutes les lumières qui
///   touchent la marge et la grille de blocs suivie pour trouver la surface), pour rien.
///   « Cette même logique même sur des choses en mouvement » (Viendax, 12 décembre, 15 h 28).
///   Quand les lumières se calment, elle revient à la première image où l'historique tient ;
///   d'ici là ce qui entre à l'écran n'a pas d'historique, comme tout le reste de l'image.
fn vl_margin_now(valid: bool, was_valid: bool, frame: u64) -> bool {
    if valid {
        frame.is_multiple_of(2)
    } else {
        was_valid
    }
}

/// (v223) Marge de l'image des rayons (pixels de cette image) pour un écran de `on` pixels
/// des rayons : de chaque côté.
fn vl_margin(on: (u32, u32)) -> (u32, u32) {
    (
        (on.0 as f32 * VL_MARGIN).ceil() as u32,
        (on.1 as f32 * VL_MARGIN).ceil() as u32,
    )
}
const ATLAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
/// (v220) Atlas des ombres des joueurs (voir `EntJob`) : au plus ce côté (pixels). En
/// qualité Haute et Ultra, la moitié de l'atlas des blocs (mêmes cases, en proportion).
const ENT_ATLAS_MAX: u32 = 4096;
/// Joueurs au plus dans l'atlas des joueurs à une image, toutes lumières comprises.
pub(crate) const MAX_ENT_CASTERS: usize = 4096;
/// Format de l'atlas des joueurs (la passe des joueurs y écrit sa profondeur).
pub(crate) const ENT_ATLAS_FORMAT: wgpu::TextureFormat = ATLAS_FORMAT;

/// (v220) Une case de l'atlas des ombres des joueurs à dessiner à cette image : sa place
/// (pixels : x, y, côté), le repère de la lumière pour elle (le même que celui de sa carte des
/// blocs), et les joueurs à y dessiner (place dans `DynGpu::ent_casters`).
#[derive(Clone, Debug)]
pub(crate) struct EntJob {
    pub rect: [u32; 3],
    pub frame: EntFrame,
    pub casters: std::ops::Range<u32>,
}

/// Uniformes d'une case de l'atlas des joueurs (`LightJob` de players.wgsl).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub(crate) struct EntFrame {
    pub pos_range: [f32; 4],
    pub right: [f32; 4],
    pub up: [f32; 4],
    pub fwd: [f32; 4],
}

/// Sorte de lumière.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DynKind {
    /// Lumière ponctuelle : dans toutes les directions.
    Point,
    /// Projecteur : dans un cône.
    Spot,
}

/// (v374) Ce qu'un envoi des lumières (`DynGpu::set`) change à l'image : rien, tout (un
/// réglage commun), ou seulement autour des lumières ajoutées, retirées ou modifiées (la boîte
/// de chacune, centre ± portée, dans le monde ; celle d'avant et celle de maintenant).
/// L'anticrénelage ne traite « comme en mouvement » que ces endroits-là (`taa::TILES`).
#[derive(Clone, Debug, PartialEq)]
pub enum LightChange {
    None,
    All,
    Boxes(Vec<(Vec3, Vec3)>),
}

/// (v419) Boîte (monde : coins bas et haut) de ce qu'éclaire une lumière en `pos`, de portée
/// `range` : sa sphère (± portée), ou pour un projecteur de demi-angle `half` (radians, moins de
/// 90°) autour de `dir`, son cône seulement (un secteur de sphère) : vers chaque direction ±X,
/// ±Y, ±Z, toute la portée si elle est dans le cône, sinon jusqu'au bord du cône le plus proche
/// d'elle, et la lumière elle-même. « Le projecteur à droite […], c'est plus très lisse »
/// (Viendax, 30 novembre, 0 h 25) : une lyre qui tourne la tête à chaque image marquait pour
/// l'anticrénelage toute la boîte de sa sphère (80 blocs de côté pour 40 blocs de portée :
/// presque toute la scène, où chaque bord se remettait à onduler, `taa::TILES`) ; son faisceau
/// étroit vers le bas n'en éclaire qu'une colonne de 8 blocs de large.
pub(crate) fn light_box(pos: Vec3, dir: Vec3, range: f32, half: Option<f32>) -> (Vec3, Vec3) {
    let r = range.max(0.0);
    let d = dir.normalize_or_zero();
    let Some(half) = half.filter(|h| *h < std::f32::consts::FRAC_PI_2 && d != Vec3::ZERO) else {
        return (pos - Vec3::splat(r), pos + Vec3::splat(r));
    };
    // Jusqu'où va le secteur vers la direction d'axe dont le cosinus avec `dir` est `c`.
    let reach = |c: f32| {
        let a = c.clamp(-1.0, 1.0).acos();
        r * if a <= half { 1.0 } else { (a - half).cos().max(0.0) }
    };
    let hi = Vec3::new(reach(d.x), reach(d.y), reach(d.z));
    let lo = Vec3::new(reach(-d.x), reach(-d.y), reach(-d.z));
    (pos - lo, pos + hi)
}

/// (v419) `light_box` d'une lumière : le cône d'un projecteur de moins de 180°, sinon la sphère.
fn dyn_light_box(l: &DynLight) -> (Vec3, Vec3) {
    let half = (l.kind == DynKind::Spot && l.outer_deg < 180.0).then(|| (l.outer_deg * 0.5).to_radians());
    light_box(Vec3::from(l.pos), Vec3::from(l.dir), l.range, half)
}

/// (v374) Boîtes (centre ± portée) des lumières qui diffèrent entre deux listes, reconnues par
/// leur identifiant : ajoutées, retirées, modifiées (alors celle d'avant et celle de
/// maintenant). L'ordre de la liste ne compte pas. (v419) Celle de son cône pour un projecteur
/// (`light_box`).
fn changed_light_boxes(old: &[DynLight], new: &[DynLight]) -> Vec<(Vec3, Vec3)> {
    let around = dyn_light_box;
    let before: HashMap<u64, &DynLight> = old.iter().map(|l| (l.id, l)).collect();
    let mut seen = HashSet::with_capacity(new.len());
    let mut out = Vec::new();
    for l in new {
        seen.insert(l.id);
        match before.get(&l.id) {
            Some(o) if **o == *l => {}
            Some(o) => {
                out.push(around(o));
                out.push(around(l));
            }
            None => out.push(around(l)),
        }
    }
    out.extend(old.iter().filter(|l| !seen.contains(&l.id)).map(around));
    out
}

/// Une lumière dynamique pour une image (coordonnées monde).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynLight {
    /// Identifiant stable (cache de sa carte d'ombre).
    pub id: u64,
    pub kind: DynKind,
    pub pos: [f32; 3],
    /// Direction du projecteur (normalisée ici).
    pub dir: [f32; 3],
    /// Couleur linéaire (0..1).
    pub color: [f32; 3],
    /// Intensité (0..20).
    pub intensity: f32,
    /// Portée en blocs (rayon d'une lumière ponctuelle, longueur d'un projecteur).
    pub range: f32,
    /// Angles du cône (degrés, angle total) : extérieur, et intérieur (pleine lumière).
    pub outer_deg: f32,
    pub inner_deg: f32,
    /// N'éclaire que les entités, ou que les blocs.
    pub entities_only: bool,
    pub blocks_only: bool,
    /// Taille de la source (blocs) : douceur des ombres ; 0 = réglage général.
    pub bulb: f32,
    pub shadows: bool,
    /// Lumière au centre d'un bloc lumineux : sa propre case ne lui fait pas d'ombre.
    pub inside_block: bool,
    /// (v201) Lumière tenue (lampe torche) : les morceaux de celui qui la tient
    /// (`ShadowBox::owner`) ne lui font pas d'ombre ; 0 : à personne. (v202) En bits : sont
    /// écartés les morceaux qui ont un de ses bits. Non nul : lumière portée (elle bouge sans
    /// cesse) : ses bords d'ombre restent en pente douce, sa carte est refaite avant celles
    /// des autres.
    pub owner: u32,
    /// Rayons volumétriques : force (0 = aucun), densité, anisotropie (−0,95..0,95).
    pub beam: f32,
    pub density: f32,
    pub anisotropy: f32,
    /// (v365) Rayons : de combien ils se concentrent près de la source. 0 : ils baissent en
    /// ligne droite avec la distance, visibles jusqu'au bout de la portée (1 − d/r : ce que
    /// faisait un projecteur) ; 1 : au carré, serrés près de la source ((1 − d/r)² : ce que
    /// faisait une lumière ponctuelle). `None` : selon sa sorte, comme avant. C'était la seule
    /// différence de calcul entre les deux sortes, hors du faisceau lui-même.
    pub beam_fade: Option<f32>,
    /// Gobo (projecteur) : couche (voir `Renderer::set_gobos`), rotation (rad), échelle,
    /// inversé.
    pub gobo: Option<u32>,
    pub gobo_rotation: f32,
    pub gobo_scale: f32,
    pub gobo_invert: bool,
    /// (v378) Ne s'allume qu'avec sa carte d'ombre (une lumière du jeu : torche, bloc
    /// lumineux). En attendant son calcul (quelques images quand il y en a beaucoup d'un
    /// coup), elle reste éteinte, au lieu d'éclairer un instant à travers les murs.
    pub wait_for_map: bool,
    /// (v443) Sans carte d'ombre : rien ne peut lui faire d'ombre (la tache d'un laser, une
    /// petite lumière posée tout contre la surface pleine qu'elle éclaire, de l'air entre les
    /// deux : celui qui la crée le vérifie). Ni case dans l'atlas, ni calcul de carte à chaque
    /// image où elle bouge, ni lecture d'ombre par pixel ; elle éclaire tout de suite.
    pub no_map: bool,
    /// (v448) Avec `shadows` : les joueurs lui font de l'ombre, mais ses ombres de blocs gardent
    /// leur bord net, même quand les ombres douces des blocs sont réglées. Pour une lumière qui
    /// n'avait pas d'ombres et à qui on ne veut ajouter que celle des joueurs (le stroboscope).
    pub sharp: bool,
}

impl Default for DynLight {
    fn default() -> Self {
        Self {
            id: 0,
            kind: DynKind::Point,
            pos: [0.0; 3],
            dir: [0.0, -1.0, 0.0],
            color: [1.0; 3],
            intensity: 1.0,
            range: 6.0,
            outer_deg: 35.0,
            inner_deg: 25.0,
            entities_only: false,
            blocks_only: false,
            bulb: 0.0,
            shadows: true,
            inside_block: false,
            owner: 0,
            beam: 1.0,
            density: 0.05,
            anisotropy: 0.4,
            beam_fade: None,
            gobo: None,
            gobo_rotation: 0.0,
            gobo_scale: 1.0,
            gobo_invert: false,
            wait_for_map: false,
            no_map: false,
            sharp: false,
        }
    }
}

/// Réglages généraux des lumières dynamiques.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DynSettings {
    /// Intensité générale (surfaces et rayons).
    pub intensity: f32,
    /// Reflets des lumières sur les surfaces (0 = aucun).
    pub specular: f32,
    /// Éclairage en bandes (style dessin animé).
    pub toon: bool,
    pub toon_bands: u32,
    pub toon_smooth: f32,
    /// Ombres des lumières (interrupteur général).
    pub shadows: bool,
    /// Les blocs font de l'ombre (cartes calculées dans la grille de blocs).
    pub block_shadows: bool,
    /// Les joueurs font de l'ombre.
    pub entity_shadows: bool,
    /// Qualité des ombres (0 basse … 3 ultra), voir `SHADOW_QUALITY`.
    pub shadow_quality: u8,
    /// Cartes gardées tant que rien ne change (sinon recalculées à chaque image).
    pub shadow_cache: bool,
    /// Douceur des ombres par défaut (taille de la source, blocs).
    pub softness: f32,
    /// Cases d'ombre recalculées au plus par image (les premiers calculs passent avant).
    pub bake_budget: u32,
    /// Lumière volumétrique.
    pub volumetric: bool,
    pub vl_intensity: f32,
    pub vl_steps: u32,
    pub vl_max_dist: f32,
    /// Résolution des rayons : pixels de l'image par pixel calculé, de côté (2 : moitié,
    /// 4 : quart, quatre fois moins de calcul ; la recomposition suit la profondeur).
    pub vl_scale: u32,
    /// Lueur autour de la source : force et rayon (blocs).
    pub vl_tip_boost: f32,
    pub vl_tip_radius: f32,
    /// Ombres dans les rayons, un test tous les `vl_shadow_stride` pas.
    pub vl_shadows: bool,
    pub vl_shadow_stride: u32,
    /// Bruit de densité : part, taille (blocs), vitesse de dérive, métamorphose, pas.
    pub vl_noise: bool,
    pub vl_noise_amount: f32,
    pub vl_noise_scale: f32,
    pub vl_noise_speed: f32,
    pub vl_noise_morph: f32,
    pub vl_noise_stride: u32,
    /// Tramage qui tourne à chaque image (lissé par le TAA).
    pub vl_dither_temporal: bool,
    /// Éclairage différé en demi-résolution, exact aux bords (`dyn_deferred.wgsl`) :
    /// décoché, chaque pixel est calculé exactement.
    pub half_lighting: bool,
    /// (v496) Le cran d'économie de l'image (0 : aucun … 5), pris par le jeu quand la carte ne
    /// tient pas l'écran (`lissage.rs`, `dl_eco` de dynlights.wgsl) ; pas un réglage du joueur.
    pub economy: u8,
}

impl Default for DynSettings {
    fn default() -> Self {
        Self {
            intensity: 1.0,
            specular: 1.0,
            toon: false,
            toon_bands: 3,
            toon_smooth: 0.1,
            shadows: true,
            block_shadows: true,
            entity_shadows: true,
            shadow_quality: 1,
            shadow_cache: true,
            softness: 0.1,
            bake_budget: 12,
            volumetric: true,
            vl_intensity: 1.0,
            vl_steps: 48,
            vl_scale: 4,
            vl_max_dist: 96.0,
            vl_tip_boost: 1.5,
            vl_tip_radius: 1.5,
            vl_shadows: true,
            vl_shadow_stride: 2,
            vl_noise: true,
            vl_noise_amount: 0.6,
            vl_noise_scale: 2.0,
            vl_noise_speed: 0.25,
            vl_noise_morph: 0.0,
            vl_noise_stride: 2,
            vl_dither_temporal: true,
            // (v295) Décoché par défaut (voir `LightSettings` du jeu, clé `eclairage_demi2`).
            half_lighting: false,
            economy: 0,
        }
    }
}

/// Motif d'un gobo (niveaux de gris, ligne par ligne, du haut vers le bas) : blanc laisse
/// passer, noir arrête.
#[derive(Clone, Debug)]
pub struct GoboImage {
    pub width: u32,
    pub height: u32,
    pub luma: Vec<u8>,
}

/// Shaders des lumières dynamiques : compilés la première fois qu'une lumière est posée.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DynState {
    /// Aucune lumière n'a encore été posée : rien n'est compilé.
    #[default]
    Off,
    /// En cours de compilation (en tâche de fond) : les lumières s'afficheront après.
    Compiling,
    Ready,
    /// La carte graphique ou son pilote les refuse : pas de lumières (voir le journal).
    Failed,
}

/// État des lumières dynamiques (éditeur, écran de debug).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DynStats {
    pub state: DynState,
    pub lights: usize,
    /// Lumières qui ont une carte d'ombre prête.
    pub shadowed: usize,
    /// Lumières qui attendent une place ou leur premier calcul.
    pub waiting: usize,
    pub tiles_used: usize,
    pub tiles_total: usize,
    /// Cases calculées à la dernière image.
    pub baked: usize,
    pub volumetric: bool,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Default, Debug, PartialEq)]
pub(crate) struct GpuLight {
    pos_range: [f32; 4],
    color: [f32; 4],
    dir_type: [f32; 4],
    cone: [f32; 4],
    vol: [f32; 4],
    cookie: [f32; 4],
    shadow: [f32; 4],
    boxes: [u32; 4],
    /// Calculé ici une fois pour toutes plutôt qu'à chaque pixel : repère du projecteur
    /// (droite, haut) avec 1 / tan du demi-angle et la rotation du gobo (cos, sin), case de
    /// sa carte d'ombre, sphère qui contient les boîtes des joueurs qui lui font de l'ombre.
    right: [f32; 4],
    up: [f32; 4],
    rect: [f32; 4],
    box_sphere: [f32; 4],
    /// (v251) x = 1 : la lumière a sa carte de teinte (du verre à sa portée).
    tint: [f32; 4],
}

/// (v488) Au plus tant d'écrans vidéo arrêtent la lumière : les plus proches de la caméra.
pub const MAX_PANELS: usize = 8;

/// (v488) Un rectangle qui arrête la lumière des lumières à ombres, sans être dans la grille de
/// blocs : un écran vidéo. « La lumière des projecteurs ne doit pas passer à travers la télé »
/// (Viendax, 12 décembre) : un écran n'est pas un bloc, les cartes d'ombre (faites dans la
/// grille de blocs) ne le voyaient pas. Chaque texel d'une carte s'arrête maintenant aussi au
/// premier écran sur son trajet (`panel_stop` de shadow_bake.wgsl : les rayons dans l'air et
/// tout ce qui lit la carte), et chaque point éclairé cherche les écrans entre sa lumière et
/// lui (`dl_panels` de dynlights.wgsl : le bord exact de leur ombre, sans attendre la carte).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LightPanel {
    /// Son milieu.
    pub center: [f32; 3],
    /// Du milieu au milieu de son bord droit, et au milieu de son bord haut.
    pub half_right: [f32; 3],
    pub half_up: [f32; 3],
}

impl LightPanel {
    /// Distance où le rayon parti de `from` vers `dir` (unitaire) traverse le rectangle
    /// (`None` : il passe à côté, ou lui tourne le dos). Le même calcul que les shaders.
    pub fn hit(&self, from: Vec3, dir: Vec3) -> Option<f32> {
        let (c, r, u) = (
            Vec3::from(self.center),
            Vec3::from(self.half_right),
            Vec3::from(self.half_up),
        );
        let n = r.cross(u);
        let den = dir.dot(n);
        if den.abs() < 1e-9 {
            return None;
        }
        let t = (c - from).dot(n) / den;
        if t <= 1e-4 {
            return None;
        }
        let h = from + dir * t - c;
        let inside = h.dot(r).abs() <= r.length_squared() && h.dot(u).abs() <= u.length_squared();
        inside.then_some(t)
    }

    /// Boîte (monde, blocs entiers) qui le contient.
    fn bounds(&self) -> ([i32; 3], [i32; 3]) {
        let mut lo = [0; 3];
        let mut hi = [0; 3];
        for a in 0..3 {
            let e = self.half_right[a].abs() + self.half_up[a].abs();
            lo[a] = (self.center[a] - e).floor() as i32;
            hi[a] = (self.center[a] + e).ceil() as i32;
        }
        (lo, hi)
    }

    /// Ses trois lignes pour les shaders : milieu (w = 1 : il y en a un), demi-largeur et
    /// demi-hauteur (w = 1 / carré de leur longueur).
    fn rows(&self) -> [[f32; 4]; 3] {
        let inv = |v: [f32; 3]| 1.0 / Vec3::from(v).length_squared().max(1e-6);
        let (c, r, u) = (self.center, self.half_right, self.half_up);
        [
            [c[0], c[1], c[2], 1.0],
            [r[0], r[1], r[2], inv(r)],
            [u[0], u[1], u[2], inv(u)],
        ]
    }
}

/// (v488) Les lignes de `panels` pour un tampon (`GpuHeader`, `BakeUniform`) : milieux,
/// demi-largeurs, demi-hauteurs ; le reste à zéro (w = 0 : la liste s'arrête là).
fn panel_rows(panels: &[LightPanel]) -> [[[f32; 4]; MAX_PANELS]; 3] {
    let mut out = [[[0.0; 4]; MAX_PANELS]; 3];
    for (k, p) in panels.iter().take(MAX_PANELS).enumerate() {
        let rows = p.rows();
        for (line, row) in out.iter_mut().zip(rows) {
            line[k] = row;
        }
    }
    out
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub(crate) struct GpuHeader {
    counts: [u32; 4],
    vl_a: [f32; 4],
    vl_b: [f32; 4],
    vl_c: [u32; 4],
    sh: [f32; 4],
    surf: [f32; 4],
    misc: [f32; 4],
    /// Boîtes exactes des joueurs : lignes de la matrice monde → cube unité.
    box_x: [[f32; 4]; MAX_BOXES],
    box_y: [[f32; 4]; MAX_BOXES],
    box_z: [[f32; 4]; MAX_BOXES],
    /// Sphère (centre, rayon) de chaque boîte, élargie : premier tri dans le shader.
    box_s: [[f32; 4]; MAX_BOXES],
    /// (v488) Écrans vidéo qui arrêtent la lumière (`panel_rows`).
    panel_c: [[f32; 4]; MAX_PANELS],
    panel_r: [[f32; 4]; MAX_PANELS],
    panel_u: [[f32; 4]; MAX_PANELS],
    /// (v496) La boîte de tous les verres de la grille de blocs (coins bas et haut, monde) :
    /// les rayons vus à travers du verre ne cherchent que là (`glass_box`, `vl_glass`).
    glass_lo: [f32; 4],
    glass_hi: [f32; 4],
    /// (v512) x : jusqu'à combien de blocs de l'œil la lumière est rendue au mieux, quel que soit
    /// le cran d'économie ; y : la bande tramée autour (`lissage::near_radius`, `dl_close`).
    near: [f32; 4],
}

/// (v496) La boîte qui contient tous les cubes de 8 où il y a du verre (`glass_bricks`) ;
/// vide (coins nuls) sans verre.
fn glass_box(bricks: &[[i32; 3]]) -> ([f32; 4], [f32; 4]) {
    let Some(first) = bricks.first() else {
        return ([0.0; 4], [0.0; 4]);
    };
    let (mut lo, mut hi) = (*first, *first);
    for b in bricks {
        for k in 0..3 {
            lo[k] = lo[k].min(b[k]);
            hi[k] = hi[k].max(b[k]);
        }
    }
    (
        [lo[0] as f32, lo[1] as f32, lo[2] as f32, 0.0],
        [
            (hi[0] + 8) as f32,
            (hi[1] + 8) as f32,
            (hi[2] + 8) as f32,
            0.0,
        ],
    )
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Default)]
struct BakeJob {
    pos_range: [f32; 4],
    fwd: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
}

/// Une case d'ombre à calculer à cette image.
#[derive(Copy, Clone)]
struct Bake {
    tile: u32,
    job: BakeJob,
    /// (v251) Sa carte de teinte à faire aussi (du verre à portée).
    tinted: bool,
    /// (v496) La carte est complétée (ajoutée à celle d'avant, `Slot::grow`), pas refaite.
    merge: bool,
    /// (v496) Avec quelle grille de blocs : 0, celle de la caméra ; k + 1, la grille des
    /// lumières n° k (`DynGpu::homes`).
    grid: u8,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Default)]
struct BakeUniform {
    origin: [i32; 4],
    /// (v488) Écrans vidéo qui arrêtent la lumière (`panel_rows`).
    panel_c: [[f32; 4]; MAX_PANELS],
    panel_r: [[f32; 4]; MAX_PANELS],
    panel_u: [[f32; 4]; MAX_PANELS],
}

// Drapeaux de `vl_c.w` (voir dynlights.wgsl).
const F_VL_SHADOWS: u32 = 1;
const F_VL_NOISE: u32 = 2;
const F_DITHER: u32 = 4;
const F_SHADOWS: u32 = 8;
const F_TOON: u32 = 16;
const F_SPECULAR: u32 = 32;
const F_VOLUMETRIC: u32 = 64;
const F_BOX_SHADOWS: u32 = 128;
/// Éclairage différé en demi-résolution, exact aux bords.
const F_HALF_LIGHT: u32 = 256;
/// (v384) Partie graphique intégrée : toutes les lumières du jeu prennent leur ombre et leur
/// teinte au plus simple (voir `DynGpu::economy`, `DL_ECONOMY` de dynlights.wgsl).
const F_ECONOMY: u32 = 512;
/// (v426) Une lumière du jeu au moins (`DynLight::wait_for_map`) : la part de chacune dans toute
/// la lumière d'un point (`DL_MINOR`) n'est calculée que s'il y en a une. Sans elle, ce tour de
/// toutes les lumières de chaque pixel ne servait à rien (sur scène, avec les machines de
/// soirée : aucune lumière du jeu). Même image.
const F_GAME_LIGHTS: u32 = 1024;
/// (v496) Du verre dans la grille de blocs (`DL_GLASS_AROUND` de dynlights.wgsl).
const F_GLASS_AROUND: u32 = 2048;
/// (v496) Le cran d'économie de l'image dans les drapeaux : quatre bits à partir de celui-ci
/// (`dl_eco` de dynlights.wgsl).
const F_ECO_SHIFT: u32 = 16;

impl crate::Renderer {
    /// (v384) Toutes les lumières du jeu avec leur ombre et leur teinte au plus simple (voir
    /// `DynGpu::economy`) : pour une partie graphique intégrée.
    pub fn set_light_economy(&mut self, on: bool) {
        self.dyn_gpu.economy = on;
        log::info!(
            "lumières du jeu : {}",
            if on {
                "ombres et teintes au plus simple"
            } else {
                "ombres et teintes complètes"
            }
        );
    }

    /// Voir `set_light_economy`.
    pub fn light_economy(&self) -> bool {
        self.dyn_gpu.economy
    }
}

/// Repère d'un projecteur dirigé selon `d` : (droite, haut, avant) — le même que
/// `dl_spot_basis` dans dynlights.wgsl. La droite est horizontale, de côté par rapport au
/// cap de `d` : elle tourne avec lui, sans à-coup, jusqu'à la verticale (v222 ; avant, au-delà
/// de 0,99 de pente, elle passait d'un coup à un repère fixe : un gobo tournait brusquement).
/// L'éditeur et la caméra s'arrêtent à 89,9° : seul un `d` tout à fait vertical, sans cap,
/// prend le repère fixe.
pub fn spot_basis(d: Vec3) -> (Vec3, Vec3, Vec3) {
    let flat = (d.x * d.x + d.z * d.z).sqrt();
    let up = if flat < 1e-6 { Vec3::Z } else { Vec3::Y };
    let s = d.cross(up).normalize();
    let u = s.cross(d);
    (s, u, d)
}

/// Repère d'une face du cube (0 +X, 1 −X, 2 +Y, 3 −Y, 4 +Z, 5 −Z) : (droite, haut, avant)
/// — le même que `dl_face_basis`.
pub fn face_basis(f: u32) -> (Vec3, Vec3, Vec3) {
    match f {
        0 => (Vec3::NEG_Z, Vec3::Y, Vec3::X),
        1 => (Vec3::Z, Vec3::Y, Vec3::NEG_X),
        2 => (Vec3::X, Vec3::NEG_Z, Vec3::Y),
        3 => (Vec3::X, Vec3::Z, Vec3::NEG_Y),
        4 => (Vec3::X, Vec3::Y, Vec3::Z),
        _ => (Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z),
    }
}

/// Face du cube que regarde `d` (même règle que `dl_cube_face`).
#[cfg(test)]
fn cube_face(d: Vec3) -> u32 {
    let a = d.abs();
    if a.x >= a.y && a.x >= a.z {
        if d.x > 0.0 {
            0
        } else {
            1
        }
    } else if a.y >= a.z {
        if d.y > 0.0 {
            2
        } else {
            3
        }
    } else if d.z > 0.0 {
        4
    } else {
        5
    }
}

/// Direction normalisée, ou vers le bas si elle est nulle.
fn unit_dir(d: [f32; 3]) -> Vec3 {
    let v = Vec3::from(d);
    if v.length_squared() > 1e-8 {
        v.normalize()
    } else {
        Vec3::NEG_Y
    }
}

/// Carte d'ombre d'une lumière : sorte (1 projecteur, 2 cube) et tangente du demi-angle.
fn shadow_shape(l: &DynLight) -> (u8, f32) {
    match l.kind {
        DynKind::Spot if l.outer_deg <= SPOT_MAP_MAX_DEG => {
            // Un peu plus large que le cône : son bord reste dans la carte.
            let half = (l.outer_deg * 0.5 + 2.0).clamp(1.0, 62.0);
            (1, half.to_radians().tan())
        }
        _ => (2, 1.0),
    }
}

/// Sphère qui contient la lumière (centre, rayon) : toute sa portée, ou seulement son cône.
pub fn bounding_sphere(l: &DynLight) -> (Vec3, f32) {
    let p = Vec3::from(l.pos);
    let r = l.range.max(0.01);
    if l.kind == DynKind::Spot && l.outer_deg <= 120.0 {
        // Cône de sommet p, de longueur r, de demi-angle θ ≤ 60° : la sphère centrée à
        // mi-longueur, de rayon r √(5/4 − cos θ), contient le sommet et le bord du cap.
        let c = (l.outer_deg * 0.5).to_radians().cos();
        let d = unit_dir(l.dir);
        (p + d * r * 0.5, r * (1.25 - c).max(0.25).sqrt())
    } else {
        (p, r)
    }
}

/// (v496) Un projecteur d'au plus tant de degrés d'ouverture est rangé à l'écran par les
/// boules de son faisceau (`beam_balls`), pas par la boule qui l'entoure.
const BEAM_MAX_DEG: f32 = 60.0;
/// (v496) Boules le long du faisceau d'un projecteur étroit.
const BEAM_BALLS: usize = 8;

/// (v496) « Cette même logique même sur des choses en mouvement » (Viendax, 12 décembre,
/// 15 h 28). Une lyre était rangée, tuile d'écran par tuile et tranche de distance par tranche,
/// dans toute la boule qui entoure son faisceau (`bounding_sphere`) : un faisceau de 11°
/// d'ouverture en occupe 3 %, et chaque pixel du reste la parcourait pour rien dans les passes
/// des lumières, des lumières sur l'eau et des rayons (la lumière lue, sa distance, son cône :
/// rien ; pour les rayons, le regard coupé avec son cône : rien). Ce qu'éclaire un projecteur
/// étroit (à sa portée, dans son cône) tient dans `BEAM_BALLS` boules le long de son axe :
/// chacune contient la tranche du faisceau entre deux distances à la lumière, jusqu'au bord
/// du cône. `out` : (centre, rayon) ; rend leur nombre (0 : une lumière ponctuelle ou un
/// projecteur large, à ranger par sa boule entière). La même image, au pixel près.
fn beam_balls(l: &DynLight, out: &mut [(Vec3, f32); BEAM_BALLS]) -> usize {
    if l.kind != DynKind::Spot || l.outer_deg > BEAM_MAX_DEG {
        return 0;
    }
    let p = Vec3::from(l.pos);
    let r = l.range.max(0.01);
    let d = unit_dir(l.dir);
    // (Un rien de plus que le demi-angle : les arrondis du cosinus du shader.)
    let c = ((l.outer_deg.clamp(1.0, BEAM_MAX_DEG) * 0.5 + 0.25).to_radians()).cos();
    for (k, o) in out.iter_mut().enumerate() {
        let (r0, r1) = (
            r * k as f32 / BEAM_BALLS as f32,
            r * (k + 1) as f32 / BEAM_BALLS as f32,
        );
        // Centre sur l'axe, à mi-distance ; le point le plus loin de lui est sur le bord du
        // cône, à l'une des deux distances (distance² = ρ² − 2 a ρ cos θ + a², convexe en ρ).
        let a = (r0 + r1) * 0.5;
        let far = |q: f32| q * q - 2.0 * a * q * c + a * a;
        *o = (p + d * a, far(r0).max(far(r1)).max(0.0).sqrt());
    }
    BEAM_BALLS
}

/// Rectangle de l'écran (uv, 0..1, y vers le bas) que couvre la sphère, ou `None` si elle
/// est hors champ. Prudent : boîte de la sphère projetée ; tout l'écran si la caméra est
/// dedans ou derrière un de ses coins.
pub fn screen_rect(view_proj: Mat4, eye: Vec3, center: Vec3, radius: f32) -> Option<[f32; 4]> {
    if (center - eye).length() < radius * 1.74 + 0.1 {
        return Some([0.0, 0.0, 1.0, 1.0]);
    }
    // Depuis la caméra : précis même loin de l'origine (voir `view_ray`).
    let rel = crate::eye_relative(view_proj);
    let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    let mut behind = 0;
    for k in 0..8 {
        let o = Vec3::new(
            if k & 1 == 0 { -radius } else { radius },
            if k & 2 == 0 { -radius } else { radius },
            if k & 4 == 0 { -radius } else { radius },
        );
        let c = rel * Vec4::from((center + o - eye, 1.0));
        if c.w <= 1e-4 {
            behind += 1;
            continue;
        }
        let (x, y) = (c.x / c.w, c.y / c.w);
        x0 = x0.min(x);
        x1 = x1.max(x);
        y0 = y0.min(y);
        y1 = y1.max(y);
    }
    // Toute la boîte derrière la caméra : invisible ; seulement une partie : elle peut
    // couvrir n'importe quel point de l'écran.
    if behind == 8 {
        return None;
    }
    if behind > 0 {
        return Some([0.0, 0.0, 1.0, 1.0]);
    }
    if x1 < -1.0 || x0 > 1.0 || y1 < -1.0 || y0 > 1.0 {
        return None;
    }
    let u0 = (x0 * 0.5 + 0.5).clamp(0.0, 1.0);
    let u1 = (x1 * 0.5 + 0.5).clamp(0.0, 1.0);
    let v0 = (0.5 - y1 * 0.5).clamp(0.0, 1.0);
    let v1 = (0.5 - y0 * 0.5).clamp(0.0, 1.0);
    Some([u0, v0, u1, v1])
}

/// (v378) Plans qui séparent les colonnes (ou les lignes) de tuiles de l'écran, pour ranger
/// les lumières (`bin_tiles`) : le plan `k` passe par l'œil et par la limite `k` de l'écran
/// (`n` + 1 limites) ; `axis`, `w` : lignes x (ou y) et w de la matrice comptée depuis l'œil.
struct TilePlanes {
    axis: Vec3,
    w: Vec3,
    /// Pour chaque limite : sa place sur l'écran (NDC) et l'inverse de la longueur de sa normale.
    cuts: Vec<(f32, f32)>,
}

impl TilePlanes {
    /// `ndc(k)` : place de la limite `k` (de −1 à 1 pour les colonnes, de 1 à −1 pour les lignes).
    fn new(axis: Vec3, w: Vec3, n: u32, ndc: impl Fn(f32) -> f32) -> Self {
        let cuts = (0..=n)
            .map(|k| {
                let b = ndc(k as f32 / n as f32);
                (b, 1.0 / (axis - w * b).length().max(1e-12))
            })
            .collect();
        Self { axis, w, cuts }
    }

    /// Distance (blocs) du point `d` (compté depuis l'œil) au plan de la limite `k`, positive du
    /// côté des NDC croissants.
    fn side(&self, d: Vec3, k: usize) -> f32 {
        let (b, inv) = self.cuts[k];
        (self.axis.dot(d) - b * self.w.dot(d)) * inv
    }

    /// Tuiles (de la première à la dernière) que peut toucher la sphère de centre `d` (depuis
    /// l'œil) et de rayon `r`. `up` : les limites vont des NDC croissants aux décroissants
    /// (les lignes, de haut en bas).
    fn span(&self, d: Vec3, r: f32, up: bool) -> Option<(u32, u32)> {
        let sign = if up { -1.0 } else { 1.0 };
        let mut span: Option<(u32, u32)> = None;
        let mut before = self.side(d, 0) * sign;
        for k in 1..self.cuts.len() {
            let after = self.side(d, k) * sign;
            // Entre les limites k − 1 et k : un point de la sphère après la première et un
            // avant la seconde.
            if before > -r && after < r {
                let t = k as u32 - 1;
                span = Some(span.map_or((t, t), |(a, _)| (a, t)));
            }
            before = after;
        }
        span
    }
}

/// Range chaque lumière dans les tuiles de l'écran qu'elle peut toucher (bit `i` du masque).
/// (v223) Une tuile de plus, après celles de l'écran : les lumières posées qui ont des rayons
/// et touchent la marge préparée autour de l'écran (voir `VL_MARGIN`).
///
/// (v378) « 200 FPS avec les lumières ponctuelles » : avec 169 lumières du jeu allumées, le
/// tiers du temps de la passe des lumières était de parcourir, à chaque pixel, celles de sa
/// tuile (rendu logiciel, Nuke). Deux tris de plus, sans rien changer à l'image :
/// - une lumière proche (la caméra à moins de 1,74 fois sa portée) était rangée dans toutes
///   les tuiles ; maintenant dans celles que sa sphère peut toucher seulement : chaque colonne
///   et chaque ligne de tuiles est une tranche entre deux plans qui passent par l'œil
///   (`TilePlanes`) ; derrière la caméra, plus loin que sa portée : dans aucune ;
/// - après les tuiles, `Z_BINS` tranches de distance à la caméra : les lumières qui peuvent
///   toucher un point à cette distance. Le shader ne garde que celles qui sont dans la tuile
///   du pixel et dans la tranche de sa distance (`dl_zbin_base`).
pub fn bin_tiles(lights: &[DynLight], view_proj: Mat4, eye: Vec3, tiles: &mut [u32]) {
    tiles.fill(0);
    let wide = Mat4::from_scale(Vec3::new(
        1.0 / (1.0 + 2.0 * VL_MARGIN_BIN),
        1.0 / (1.0 + 2.0 * VL_MARGIN_BIN),
        1.0,
    )) * view_proj;
    let margin = (TILES_X * TILES_Y * WORDS) as usize;
    let bins = margin + WORDS as usize;
    let rel = crate::eye_relative(view_proj);
    let row = |k: usize| Vec3::new(rel.x_axis[k], rel.y_axis[k], rel.z_axis[k]);
    let (ax, ay, aw) = (row(0), row(1), row(3));
    let cols = TilePlanes::new(ax, aw, TILES_X, |t| t * 2.0 - 1.0);
    let rows = TilePlanes::new(ay, aw, TILES_Y, |t| 1.0 - t * 2.0);
    let fwd = aw / aw.length().max(1e-12);
    for (i, l) in lights.iter().enumerate().take(MAX_DYN_LIGHTS) {
        let (c, r) = bounding_sphere(l);
        let (word, bit) = (i / 32, 1u32 << (i % 32));
        if l.owner == 0
            && l.beam > 0.0
            && tiles.len() > margin + word
            && screen_rect(wide, eye, c, r).is_some()
        {
            tiles[margin + word] |= bit;
        }
        // (v496) Un projecteur étroit : par les boules de son faisceau (`beam_balls`), au lieu
        // de la boule qui l'entoure.
        let mut balls = [(c, r); BEAM_BALLS];
        let n = beam_balls(l, &mut balls).max(1);
        for &(c, r) in &balls[..n] {
            let d = c - eye;
            let dist = d.length();
            // (Une marge : le décalage de l'anticrénelage, moins d'un pixel, et les arrondis.)
            let reach = r + 0.02 + 0.004 * dist;
            // Tranches de distance (demi-bloc de marge).
            if tiles.len() >= bins + (Z_BINS * WORDS) as usize {
                let last = Z_BINS as usize - 1;
                let k0 = (((dist - r - 0.5).max(0.0) / Z_BIN_SIZE) as usize).min(last);
                let k1 = (((dist + r + 0.5) / Z_BIN_SIZE) as usize).min(last);
                for k in k0..=k1 {
                    tiles[bins + k * WORDS as usize + word] |= bit;
                }
            }
            // Toute derrière la caméra.
            if fwd.dot(d) < -reach {
                continue;
            }
            let (Some((tx0, tx1)), Some((ty0, ty1))) =
                (cols.span(d, reach, false), rows.span(d, reach, true))
            else {
                continue;
            };
            for ty in ty0..=ty1 {
                for tx in tx0..=tx1 {
                    tiles[((ty * TILES_X + tx) * WORDS) as usize + word] |= bit;
                }
            }
        }
    }
}

/// Rectangles (NDC : x0, y0, x1, y1) des cases d'écran où il y a au moins une lumière, les
/// cases voisines d'une même ligne réunies : les passes des lumières ne dessinent que là.
fn lit_rects(tiles: &[u32], out: &mut Vec<[f32; 4]>) {
    out.clear();
    let lit = |x: u32, y: u32| {
        let base = ((y * TILES_X + x) * WORDS) as usize;
        tiles[base..base + WORDS as usize].iter().any(|w| *w != 0)
    };
    for ty in 0..TILES_Y {
        let mut tx = 0;
        while tx < TILES_X {
            if !lit(tx, ty) {
                tx += 1;
                continue;
            }
            let start = tx;
            while tx < TILES_X && lit(tx, ty) {
                tx += 1;
            }
            out.push([
                start as f32 / TILES_X as f32 * 2.0 - 1.0,
                1.0 - ty as f32 / TILES_Y as f32 * 2.0,
                tx as f32 / TILES_X as f32 * 2.0 - 1.0,
                1.0 - (ty + 1) as f32 / TILES_Y as f32 * 2.0,
            ]);
        }
    }
}

/// Boîte (coins) et sphère se touchent-elles ?
fn box_touches_sphere(mn: [f32; 3], mx: [f32; 3], c: Vec3, r: f32) -> bool {
    let q = c.clamp(Vec3::from(mn), Vec3::from(mx));
    q.distance_squared(c) <= r * r
}

/// Morceaux de joueurs (bits de `boxes`) qui peuvent faire de l'ombre à `l` : ceux que sa
/// lumière atteint. (v201) Pas ceux de celui qui la tient : sa lampe est contre lui, parfois
/// dans sa boîte (tout serait alors dans l'ombre). (v202) Propriétaires en bits : une
/// lumière écarte les morceaux qui ont un de ses bits (la lampe torche, tout le joueur ;
/// la torche tenue, seulement le morceau tout contre sa flamme).
fn box_mask(l: &DynLight, boxes: &[crate::ShadowBox]) -> u64 {
    let (c, r) = (Vec3::from(l.pos), l.range);
    let mut mask = 0u64;
    for (k, b) in boxes.iter().enumerate() {
        let holder = l.owner & b.owner != 0;
        if !holder && box_touches_sphere(b.min, b.max, c, r) {
            mask |= 1 << k;
        }
    }
    mask
}

/// (v378) Faut-il l'atlas aux 1024 cases (`shadow_layout`) ? `need` cartes à faire,
/// `roomy` cases à la qualité choisie ; `was` : c'était déjà le cas ; `calm` : images de suite
/// où la moitié des cases de la qualité aurait suffi. On y passe dès qu'il en manque une ; on
/// en revient après `DENSE_HOLD` images à la moitié ou moins (tout l'atlas est refait à chaque
/// changement : pas pour une lumière de plus ou de moins au bord).
fn dense_wanted(was: bool, calm: &mut u32, need: u32, roomy: u32) -> bool {
    if need > roomy {
        *calm = 0;
        return true;
    }
    if !was {
        return false;
    }
    if need * 2 > roomy {
        *calm = 0;
        return true;
    }
    *calm += 1;
    *calm <= DENSE_HOLD
}

/// (v448) Une des lumières peut-elle éclairer un point d'une de ces boîtes (coins bas et haut) ?
/// Une lumière n'éclaire rien au-delà de sa portée (`d2 < r * r` dans `dynlights.wgsl`) : une
/// boîte plus loin que ça de toutes n'en reçoit rien. « Si tu peux rendre à peine plus vite ce
/// genre de cas » (Viendax, 5 décembre : sa lumière vue de près) : la passe des lumières sur
/// l'eau, le verre et la glace n'a plus lieu quand aucun chunk qui a de ces faces n'est à
/// portée d'une lumière. Une demi-case de marge.
fn lights_reach(lights: &[DynLight], boxes: &[(Vec3, Vec3)]) -> bool {
    if lights.is_empty() || boxes.is_empty() {
        return false;
    }
    let reach = |l: &DynLight| (Vec3::from(l.pos), l.range.max(0.05) + 0.5);
    // D'abord la boîte qui contient toutes les lumières et leur portée : la plupart des chunks
    // sont écartés en une comparaison.
    let mut lo = Vec3::splat(f32::INFINITY);
    let mut hi = Vec3::splat(f32::NEG_INFINITY);
    for l in lights {
        let (p, r) = reach(l);
        lo = lo.min(p - r);
        hi = hi.max(p + r);
    }
    boxes.iter().any(|&(low, high)| {
        if low.cmpgt(hi).any() || high.cmplt(lo).any() {
            return false;
        }
        lights.iter().any(|l| {
            let (p, r) = reach(l);
            p.clamp(low, high).distance_squared(p) <= r * r
        })
    })
}

/// (v378) La lumière `l` attend-elle sa carte d'ombre pour s'allumer (`DynLight::wait_for_map`) ?
/// `block_maps` : les cartes se calculent (la grille de blocs est là) ; `tile` : la sienne est
/// prête. (v418) Toute lumière posée aussi (pas portée par un joueur) : une lyre qui se rallume
/// derrière une trentaine de taches de laser, au-delà du budget des premières cartes, éclairait
/// une image ou plus à travers les blocs. Sa carte est presque toujours faite à l'image même
/// (`bake_lists`) ; sinon elle attend, éteinte. Une lumière portée (lampe torche) reste allumée.
fn waits_for_map(l: &DynLight, block_maps: bool, tile: Option<u32>) -> bool {
    // (v443) Une lumière sans carte (`DynLight::no_map`) n'attend rien.
    (l.wait_for_map || l.owner == 0) && block_maps && tile.is_none() && !l.no_map
}

/// (v418) Les cartes d'ombre à faire sans attendre (renvoyées), retirées des premières cartes
/// (`first`) et de celles à refaire (`again`, indices dans `lights`) :
///
/// - (v202, v217) celles des lumières portées (torche tenue, lampe torche) : elles bougent à
///   chaque image, leur carte doit suivre ;
/// - celles des lumières posées qui ont bougé depuis leur carte (faite pour une autre place ou
///   une autre direction) : une lyre qui tourne la tête, la tache d'un laser, une lumière
///   qu'on déplace dans l'éditeur. Viendax, 30 novembre : « il y a des projecteurs où la
///   lumière au sol affiche une ombre alors qu'il n'y en a pas » ; « le problème de
///   continuité de la lumière de la pointe au sol ». Dans le budget des cartes à refaire
///   (15 cases par image), sa scène (10 lyres, une trentaine de taches de laser) gardait à
///   chaque image 23 à 34 cartes faites pour une autre direction, dont celles de 6 à 9 lyres
///   sur 10 : leur ombre tombait ailleurs et leur faisceau s'arrêtait en route.
///
/// Les portées d'abord, puis les plus grandes : si la limite des calculs d'une image
/// (`MAX_JOBS`) est atteinte, ce sont les petites (les taches de laser) qui attendent. Le
/// budget ne compte plus que pour les cartes refaites après un changement de blocs (des
/// dizaines de torches d'un coup) et les premières.
fn bake_lists(
    lights: &[DynLight],
    cache: &ShadowCache,
    first: &mut Vec<usize>,
    again: &mut Vec<usize>,
) -> Vec<usize> {
    let mut now = vec![false; lights.len()];
    for &i in first.iter().chain(again.iter()) {
        let moved = cache
            .slots
            .get(&lights[i].id)
            .is_some_and(|s| s.baked && !s.current());
        now[i] = lights[i].owner != 0 || moved;
    }
    let mut urgent: Vec<usize> = first
        .iter()
        .chain(again.iter())
        .copied()
        .filter(|&i| now[i])
        .collect();
    urgent.sort_by(|&a, &b| {
        let (la, lb) = (&lights[a], &lights[b]);
        (la.owner == 0)
            .cmp(&(lb.owner == 0))
            .then(lb.range.total_cmp(&la.range))
    });
    first.retain(|&i| !now[i]);
    again.retain(|&i| !now[i]);
    urgent
}

/// Ombres douces des blocs pour cette lumière : le réglage général, celui des ombres des blocs,
/// et les ombres de la lumière ; (v448) jamais pour une lumière à bord net (`DynLight::sharp`).
fn soft_blocks(st: &DynSettings, l: &DynLight) -> bool {
    st.shadows && st.block_shadows && l.shadows && !l.sharp
}

/// Une lumière dans le format du shader. `tile` : première case d'ombre prête (sinon pas
/// d'ombre des blocs).
/// `rect` : coin et taille (uv) de la case d'ombre d'un projecteur ; `box_sphere` : sphère
/// (centre, rayon ; rayon < 0 : aucune) qui contient les boîtes de `boxes`. (v251) `tinted` :
/// des vitres colorées dans sa portée (sa carte des teintes est prête).
#[allow(clippy::too_many_arguments)]
fn pack_light(
    l: &DynLight,
    tile: Option<u32>,
    boxes: u64,
    rect: [f32; 3],
    box_sphere: [f32; 4],
    soft: bool,
    ent: bool,
    tinted: bool,
) -> GpuLight {
    let spot = l.kind == DynKind::Spot;
    // (v365) Un faisceau jusqu'à 360° (179 avant) : au-delà de 180° le cône se referme derrière
    // la lumière (cosinus négatif), jusqu'à tout éclairer comme une lumière ponctuelle. Le
    // gobo, lui, ne se projette que devant elle (`GOBO_MAX_DEG`).
    let outer = l.outer_deg.clamp(1.0, 360.0);
    let inner = l.inner_deg.clamp(0.0, outer);
    let d = unit_dir(l.dir);
    let col = l.color.map(|c| c.max(0.0) * l.intensity.max(0.0));
    let mask = if l.entities_only {
        1.0
    } else if l.blocks_only {
        2.0
    } else {
        0.0
    };
    let (kind, tan_half) = shadow_shape(l);
    let (sk, slot) = match tile {
        Some(t) => (kind as f32, t as f32),
        None => (0.0, -1.0),
    };
    GpuLight {
        pos_range: [l.pos[0], l.pos[1], l.pos[2], l.range.max(0.05)],
        color: [col[0], col[1], col[2], l.intensity.max(0.0)],
        dir_type: [d.x, d.y, d.z, if spot { 1.0 } else { 0.0 }],
        cone: if spot {
            [
                (outer * 0.5).to_radians().cos(),
                (inner * 0.5).to_radians().cos(),
                mask,
                l.bulb.max(0.0),
            ]
        } else {
            [-1.0, -1.0, mask, l.bulb.max(0.0)]
        },
        vol: [
            l.anisotropy.clamp(-0.95, 0.95),
            l.density.clamp(0.0005, 2.0),
            l.beam.max(0.0),
            slot,
        ],
        cookie: match l.gobo {
            Some(layer) if spot && outer <= GOBO_MAX_DEG => [
                layer as f32,
                l.gobo_rotation,
                l.gobo_scale.max(0.01),
                if l.gobo_invert { 1.0 } else { 0.0 },
            ],
            _ => [-1.0, 0.0, 1.0, 0.0],
        },
        // (v202) w = 1 : lumière portée (elle bouge sans cesse avec celui qui la tient) :
        // bords d'ombre en pente douce, sans le resserrement, pour qu'ils glissent au lieu de
        // sauter d'un texel de la carte à l'autre.
        shadow: [
            sk,
            tan_half,
            if soft { 0.0 } else { 1.0 },
            if l.owner != 0 { 1.0 } else { 0.0 },
        ],
        // (v220) w = 1 : des joueurs à sa portée dans l'atlas des ombres des joueurs.
        boxes: [
            boxes as u32,
            (boxes >> 32) as u32,
            box_cone(Vec3::from(l.pos), box_sphere).1.to_bits(),
            ent as u32,
        ],
        right: {
            let (r, _, _) = spot_basis(d);
            // 1 / tan du demi-angle extérieur (le bord du cône tombe au bord du gobo).
            let c = (outer * 0.5).to_radians().cos().clamp(-1.0, 1.0);
            let fy = (c / (1.0 - c * c).max(1e-12).sqrt()).min(114.58865);
            [r.x, r.y, r.z, fy]
        },
        up: {
            let (_, u, _) = spot_basis(d);
            [u.x, u.y, u.z, l.gobo_rotation.cos()]
        },
        rect: [rect[0], rect[1], rect[2], l.gobo_rotation.sin()],
        box_sphere: box_cone(Vec3::from(l.pos), box_sphere).0,
        // (v268) y = 1 : la lumière est dans un bloc lumineux (sa case ne la filtre pas, comme
        // pour sa carte d'ombre) : pour le suivi exact du verre (`dl_glass_exact`).
        // (v365) z : la concentration des rayons près de la source (`DynLight::beam_fade`).
        // (v380) w = 1 : une lumière du jeu (torche, bloc lumineux : `wait_for_map`) ; là où
        // elle n'apporte qu'une petite part de la lumière, son ombre et sa teinte au plus simple
        // (`DL_MINOR`, dynlights.wgsl).
        tint: [
            if tinted && tile.is_some() { 1.0 } else { 0.0 },
            if l.inside_block { 1.0 } else { 0.0 },
            l.beam_fade
                .unwrap_or(if spot { 0.0 } else { 1.0 })
                .clamp(0.0, 1.0),
            if l.wait_for_map { 1.0 } else { 0.0 },
        ],
    }
}

/// (v251) Du verre (un cube de 8 de `bricks`, coin monde) à la portée de la lumière `l` ?
///
/// (v433) « Vise 175 FPS au plus bas » : un projecteur, seulement si du verre est dans la
/// pyramide de sa carte (le cône qui la contient, jusqu'aux coins de sa case : `tan_half`
/// × √2, et un centième de radian de plus). Les lyres de la scène de soirée (portée 40 à 73
/// blocs) avaient toutes une carte de teinte pour du verre loin de leur faisceau (neuf sur dix
/// dans sa scène) : vide, elle était refaite à chaque image, lue à chaque pas de leurs rayons et
/// à chaque point éclairé. Sans verre dans sa pyramide, sa carte ne contiendrait que des zéros
/// (`fs_tint`) : sur les surfaces, la même couleur, exactement ; dans les rayons, la même au
/// dernier bit près (les quatre poids de `dl_tint` font 1 à l'arrondi près).
fn glass_near(bricks: &[[i32; 3]], l: &DynLight) -> bool {
    let p = Vec3::from(l.pos);
    let r = l.range.max(0.05) + 0.5;
    let (kind, tan_half) = shadow_shape(l);
    let cone = (kind == 1).then(|| (unit_dir(l.dir), (tan_half * std::f32::consts::SQRT_2).atan()));
    bricks.iter().any(|b| {
        let lo = Vec3::new(b[0] as f32, b[1] as f32, b[2] as f32);
        if p.clamp(lo, lo + Vec3::splat(8.0)).distance_squared(p) > r * r {
            return false;
        }
        let Some((d, ang)) = cone else {
            return true;
        };
        // La sphère qui contient la case de 8 blocs, vue de la lumière : son bord dans le cône ?
        let rad = 4.0 * 3f32.sqrt() + 0.1;
        let v = lo + Vec3::splat(4.0) - p;
        let dist = v.length();
        if dist <= rad {
            return true;
        }
        let a = (v.dot(d) / dist).clamp(-1.0, 1.0).acos();
        a - (rad / dist).min(1.0).asin() <= ang + 0.01
    })
}

/// Le cône, vu de la lumière `lp`, qui contient la sphère `s` (centre, rayon ; rayon < 0 :
/// aucune boîte) : axe et cosinus du demi-angle (−2 : la lumière est dans la sphère), et la
/// distance en deçà de laquelle aucun point ne peut être caché. Le shader n'essaie les
/// boîtes que pour un point dans ce cône et au-delà de cette distance (deux produits, avec
/// la direction et la distance de la lumière qu'il a déjà). Élargi pour le point essayé, à
/// 2 centièmes de la surface, et pour les arrondis (plus loin de l'origine, plus large) :
/// jamais une ombre écartée par erreur.
fn box_cone(lp: Vec3, s: [f32; 4]) -> ([f32; 4], f32) {
    if s[3] < 0.0 {
        // Aucune boîte : aucune direction n'a un cosinus de 2.
        return ([0.0, 0.0, 0.0, 2.0], f32::MAX);
    }
    let c = Vec3::new(s[0], s[1], s[2]);
    let r = s[3] + 0.05 + 2e-6 * (lp.abs().max_element() + c.abs().max_element());
    let to = c - lp;
    let dc = to.length();
    if dc <= r * 1.01 {
        return ([0.0, 0.0, 0.0, -2.0], -1.0);
    }
    let axis = to / dc;
    let cos = (1.0 - (r / dc) * (r / dc)).max(0.0).sqrt();
    ([axis.x, axis.y, axis.z, cos - 1e-5], dc - r)
}

/// Sphère (centre, rayon) d'une boîte de joueur pour le premier tri du shader : celle de sa
/// boîte englobante, élargie comme `box_cone`.
fn box_bound(b: &crate::ShadowBox) -> [f32; 4] {
    let (lo, hi) = (Vec3::from(b.min), Vec3::from(b.max));
    let c = (lo + hi) * 0.5;
    let r = (hi - lo).length() * 0.5 + 0.05 + 2e-6 * c.abs().max_element();
    [c.x, c.y, c.z, r]
}

/// Sphère (centre, rayon) qui contient les boîtes de `mask` ; rayon −1 sans boîte.
fn boxes_sphere(boxes: &[crate::ShadowBox], mask: u64) -> [f32; 4] {
    let mut lo = Vec3::splat(f32::MAX);
    let mut hi = Vec3::splat(f32::MIN);
    for (k, b) in boxes.iter().enumerate().take(64) {
        if mask & (1 << k) != 0 {
            lo = lo.min(Vec3::from(b.min));
            hi = hi.max(Vec3::from(b.max));
        }
    }
    if lo.x > hi.x {
        return [0.0, 0.0, 0.0, -1.0];
    }
    let c = (lo + hi) * 0.5;
    // Un peu plus grande : jamais une ombre de joueur écartée par erreur d'arrondi.
    [c.x, c.y, c.z, (hi - lo).length() * 0.5 + 0.05]
}

/// Ce qui fait changer la carte d'ombre d'une lumière.
#[derive(Clone, Copy, Debug, PartialEq)]
struct ShadowKey {
    kind: u8,
    tan_half: f32,
    pos: [f32; 3],
    range: f32,
    dir: [f32; 3],
    inside: bool,
}

impl ShadowKey {
    fn of(l: &DynLight) -> Self {
        let (kind, tan_half) = shadow_shape(l);
        let d = if kind == 1 {
            unit_dir(l.dir).to_array()
        } else {
            [0.0; 3]
        };
        Self {
            kind,
            tan_half,
            pos: l.pos,
            range: l.range.max(0.05),
            dir: d,
            inside: l.inside_block,
        }
    }

    fn tiles(&self) -> u32 {
        if self.kind == 2 {
            6
        } else {
            1
        }
    }
}

struct Slot {
    tile: u32,
    count: u32,
    key: ShadowKey,
    /// Carte calculée au moins une fois (sinon la lumière attend, sans ombre).
    baked: bool,
    /// À recalculer (lumière déplacée, bloc changé près d'elle).
    dirty: bool,
    seen: u64,
    /// (v222) La lumière telle qu'elle était quand sa carte a été calculée.
    baked_key: Option<ShadowKey>,
    /// (v247) Lumière posée (pas portée) : sa carte est gardée tant que l'atlas a de la place,
    /// même quand on ne la voit plus (voir `sweep`).
    placed: bool,
    /// (v247) Ce que la grille de blocs voyait de la lumière quand sa carte a été faite
    /// (`grid_cover`, 0 … 1).
    cover: f32,
    /// (v251) Sa carte a été faite avec du verre à sa portée : elle a sa carte de teinte.
    tinted: bool,
    /// (v496) À refaire seulement parce que la grille de blocs, en suivant la caméra, voit des
    /// blocs que sa carte n'a encore jamais vus : la carte refaite **s'ajoute** à celle d'avant
    /// (le bloqueur le plus proche des deux, `encode_bake`), elle ne la remplace pas. Les blocs
    /// sortis de la grille gardent leur ombre.
    grow: bool,
    /// (v496) Les grilles (leur coin) avec lesquelles sa carte a été faite depuis qu'elle a été
    /// refaite à neuf : ce qu'elle a déjà vu (`MAX_WINDOWS` au plus, les plus récentes). Un bloc
    /// qui revient dans la grille là où une de ces grilles le voyait n'apprend rien à la carte.
    windows: Vec<[i32; 3]>,
    /// (v496) Sa carte est faite avec une grille de blocs **des lumières** (son coin, voir
    /// `Home`) : centrée près d'elle, pas sur la caméra. Là où cette grille voit, la carte ne
    /// dépend plus d'où l'on est ; la grille de la caméra ne fait que la compléter au-delà
    /// (`Slot::grow`), pour une lumière qui porte plus loin que sa grille.
    home: Option<[i32; 3]>,
    /// (v496) Là où la lumière se tient (à `HOME_STILL` blocs près), et depuis quelle image :
    /// seule une lumière qui tient en place se fait faire une grille des lumières
    /// (`Slot::still`), pas la tache d'un laser qui balaie la salle.
    anchor: [f32; 3],
    since: u64,
}

/// (v496) Grilles retenues par carte (`Slot::windows`).
const MAX_WINDOWS: usize = 24;

impl Slot {
    /// (v222) Carte calculée pour la lumière telle qu'elle est (ni déplacée, ni tournée, ni
    /// changée depuis) : à refaire seulement si des blocs ont changé.
    fn current(&self) -> bool {
        self.baked && self.baked_key == Some(self.key)
    }

    /// (v496) Le cube de 8 blocs de coin `brick` était-il dans une des grilles avec lesquelles
    /// la carte a été faite (sa grille des lumières, ou une de celles de la caméra) ?
    fn has_seen(&self, brick: [i32; 3]) -> bool {
        self.home
            .iter()
            .chain(&self.windows)
            .any(|o| grid_holds_brick(*o, brick))
    }

    /// (v496) La lumière, vue en `pos` à l'image `frame`, tient-elle en place depuis
    /// `HOME_STILL_FRAMES` images (la tête d'une lyre tourne autour de son axe : elle tient en
    /// place) ?
    fn still(&self, pos: [f32; 3], frame: u64) -> bool {
        Vec3::from(pos).distance(Vec3::from(self.anchor)) <= HOME_STILL
            && frame >= self.since + HOME_STILL_FRAMES
    }

    /// (v496) La carte vient d'être faite avec la grille de coin `origin` ; `merge` : ajoutée
    /// à celle d'avant (sinon à neuf : elle n'a vu que cette grille).
    fn note_window(&mut self, origin: Option<[i32; 3]>, merge: bool) {
        if !merge {
            self.windows.clear();
        }
        if let Some(o) = origin {
            if !self.windows.contains(&o) {
                if self.windows.len() >= MAX_WINDOWS {
                    self.windows.remove(0);
                }
                self.windows.push(o);
            }
        }
    }
}

/// Places dans l'atlas des ombres : cases libres, et carte de chaque lumière.
#[derive(Default)]
pub(crate) struct ShadowCache {
    used: Vec<bool>,
    slots: HashMap<u64, Slot>,
}

impl ShadowCache {
    fn reset(&mut self, tiles: usize) {
        self.used = vec![false; tiles];
        self.slots.clear();
    }

    /// `n` cases consécutives libres.
    fn alloc(&mut self, n: u32) -> Option<u32> {
        let n = n as usize;
        let mut run = 0;
        for i in 0..self.used.len() {
            run = if self.used[i] { 0 } else { run + 1 };
            if run == n {
                let start = i + 1 - n;
                self.used[start..=i].fill(true);
                return Some(start as u32);
            }
        }
        None
    }

    fn free(&mut self, s: &Slot) {
        let (a, b) = (s.tile as usize, (s.tile + s.count) as usize);
        if b <= self.used.len() {
            self.used[a..b].fill(false);
        }
    }

    /// Libère la place d'une lumière qui n'en a plus demandé depuis le plus longtemps (pas
    /// à cette image).
    fn evict_oldest(&mut self, frame: u64) -> bool {
        let Some((&id, _)) = self
            .slots
            .iter()
            .filter(|(_, s)| s.seen < frame)
            .min_by_key(|(_, s)| s.seen)
        else {
            return false;
        };
        if let Some(s) = self.slots.remove(&id) {
            self.free(&s);
        }
        true
    }

    /// Place de la lumière `l` (vue à l'image `frame`) ; `None` : l'atlas est plein.
    fn request(&mut self, l: &DynLight, frame: u64) -> Option<&mut Slot> {
        let key = ShadowKey::of(l);
        let n = key.tiles();
        let same_size = self.slots.get(&l.id).map(|s| s.count == n);
        if same_size == Some(false) {
            if let Some(s) = self.slots.remove(&l.id) {
                self.free(&s);
            }
        }
        if !self.slots.contains_key(&l.id) {
            let tile = loop {
                if let Some(t) = self.alloc(n) {
                    break t;
                }
                if !self.evict_oldest(frame) {
                    return None;
                }
            };
            self.slots.insert(
                l.id,
                Slot {
                    tile,
                    count: n,
                    key,
                    baked: false,
                    dirty: true,
                    seen: frame,
                    baked_key: None,
                    placed: l.owner == 0,
                    cover: 0.0,
                    tinted: false,
                    grow: false,
                    windows: Vec::new(),
                    home: None,
                    anchor: l.pos,
                    since: frame,
                },
            );
        }
        let s = self.slots.get_mut(&l.id)?;
        if s.key != key {
            s.key = key;
            s.dirty = true;
            s.grow = false;
            // (v496) Partie d'où elle se tenait : elle se tient ici, depuis cette image.
            if Vec3::from(l.pos).distance(Vec3::from(s.anchor)) > HOME_STILL {
                s.anchor = l.pos;
                s.since = frame;
            }
        }
        s.seen = frame;
        Some(s)
    }

    /// Oublie les lumières portées qui n'ont rien demandé depuis `keep` images. (v247) Pas les
    /// lumières posées : « loin au-dessus ou au-dessous de ma lumière, les ombres des blocs ne
    /// se chargent plus » — sortie de la vue un instant, sa carte était oubliée, puis refaite
    /// dans la grille de blocs de là où l'on était, qui ne voyait plus ses blocs (elle ne
    /// couvre que 32 blocs au-dessus et au-dessous de la caméra) : la lumière traversait tout.
    /// Elle garde maintenant sa carte tant que l'atlas a de la place (`evict_oldest` libère
    /// la plus ancienne quand il en manque).
    fn sweep(&mut self, frame: u64, keep: u64) {
        let old: Vec<u64> = self
            .slots
            .iter()
            .filter(|(_, s)| !s.placed && s.seen + keep < frame)
            .map(|(&id, _)| id)
            .collect();
        for id in old {
            if let Some(s) = self.slots.remove(&id) {
                self.free(&s);
            }
        }
    }

    /// Des blocs ont changé dans ces boîtes (monde) : cartes des lumières qui les touchent à
    /// recalculer.
    fn invalidate(&mut self, boxes: &[([i32; 3], [i32; 3])]) {
        for s in self.slots.values_mut() {
            let c = Vec3::from(s.key.pos);
            let r = s.key.range;
            // (v496) Là où voit sa grille des lumières, une carte faite avec elle attend la
            // sienne (`invalidate_home`) : refaite d'ici, elle le serait avec ses blocs
            // d'avant. Au-delà, la grille de la caméra fait foi.
            let home = s.home;
            let hit = boxes.iter().any(|(a, b)| {
                box_touches_sphere(a.map(|v| v as f32), b.map(|v| v as f32), c, r + 1.0)
                    && !home.is_some_and(|o| grid_holds_brick(o, *a))
            });
            if hit {
                s.dirty = true;
                s.grow = false;
            }
        }
    }

    fn invalidate_all(&mut self) {
        for s in self.slots.values_mut() {
            s.dirty = true;
            s.grow = false;
        }
    }

    /// (v496) « Pourquoi l'ombre se met à jour en haut quand je m'éloigne ? La lumière est fixe
    /// et les blocs aussi, il n'y a pas de raison de la mettre à jour, elle ne devrait pas
    /// consommer plus » (Viendax, 12 décembre, 14 h 05 ; ses deux captures : l'ombre sur son
    /// enseigne, puis plus d'ombre, d'un peu plus loin). La grille de blocs suit la caméra (son
    /// coin `origin`, celui d'avant `prev`) : des cubes de 8 y entrent (`boxes`, monde). Avant,
    /// toute carte dont la lumière touchait l'un d'eux était refaite avec la grille du moment,
    /// sans les blocs qui venaient d'en sortir : leur ombre disparaissait. Une carte n'est plus
    /// à refaire que si elle ne l'a jamais vu (`Slot::has_seen`), et elle est alors
    /// **complétée**, pas remplacée (`Slot::grow`). La grille de la caméra n'apprend quelque
    /// chose à une carte que si elle contient sa lumière (le calcul part de la lumière et
    /// s'arrête au bord de la grille). Une carte qui a vu tout le volume de sa lumière n'est
    /// plus jamais refaite parce qu'on bouge.
    fn entered(
        &mut self,
        origin: [i32; 3],
        prev: Option<[i32; 3]>,
        boxes: &[([i32; 3], [i32; 3])],
    ) {
        for s in self.slots.values_mut() {
            if s.dirty {
                continue;
            }
            let c = Vec3::from(s.key.pos);
            let r = s.key.range;
            let touches = |(a, b): &([i32; 3], [i32; 3])| {
                box_touches_sphere(a.map(|v| v as f32), b.map(|v| v as f32), c, r + 1.0)
            };
            // Une lumière portée (lampe torche) : comme avant, refaite avec la grille du
            // moment, qui la suit.
            if !s.placed {
                s.dirty = boxes.iter().any(touches);
                continue;
            }
            if !grid_holds(origin, s.key.pos) {
                continue;
            }
            let news = if prev.is_some_and(|p| grid_holds(p, s.key.pos)) {
                boxes.iter().any(|b| touches(b) && !s.has_seen(b.0))
            } else {
                // Sa lumière vient d'entrer dans la grille : tout ce que la grille voit d'elle
                // compte, si la carte ne l'a pas déjà vu d'ici.
                !s.windows.contains(&origin)
                    && !s.home.is_some_and(|h| !grid_adds(origin, h, s.key.pos, r))
            };
            if news {
                s.dirty = true;
                s.grow = true;
            }
        }
    }

    /// (v496) Des blocs ont changé dans ces boîtes (monde) de la grille des lumières de coin
    /// `origin` : les cartes faites avec elle qui les touchent sont à refaire.
    fn invalidate_home(&mut self, origin: [i32; 3], boxes: &[([i32; 3], [i32; 3])]) {
        for s in self.slots.values_mut() {
            if s.home != Some(origin) {
                continue;
            }
            let c = Vec3::from(s.key.pos);
            let r = s.key.range;
            if boxes.iter().any(|(a, b)| {
                box_touches_sphere(a.map(|v| v as f32), b.map(|v| v as f32), c, r + 1.0)
            }) {
                s.dirty = true;
                s.grow = false;
            }
        }
    }
}

/// (v496) « Pourquoi l'ombre se met à jour en haut quand je m'éloigne ? La lumière est fixe et
/// les blocs aussi, il n'y a pas de raison de la mettre à jour, elle ne devrait pas consommer
/// plus » (Viendax, 12 décembre, 14 h 05). Les cartes d'ombre se calculaient toutes dans la
/// grille de blocs qui suit la caméra : la carte d'une lumière dépendait de l'endroit d'où on
/// l'avait regardée, et changeait quand on bougeait. Les lumières posées ont maintenant leurs
/// **grilles des lumières** : la même grille de blocs (`rt::VOX`), centrée près d'elles et qui
/// ne bouge pas. Le jeu les remplit en arrière-plan à la demande (`DynGpu::wanted_home`,
/// `on_home_grid`) ; une carte faite avec l'une d'elles est la même d'où qu'on regarde, d'une
/// session à l'autre, et n'est refaite que si un bloc change dans cette grille (ses empreintes,
/// comparées à chaque version) ou si la lumière bouge. `HOMES` grilles à la fois (3,1 Mo sur
/// la carte et autant en mémoire, chacune) : une lumière prend celle dont elle est près du
/// milieu (`HOME_CORE`), sinon une nouvelle centrée sur elle, sinon (toutes prises) la grille
/// de la caméra, comme avant. Une lumière qui porte plus loin que sa grille est complétée par
/// celle de la caméra quand on passe près d'elle (`ShadowCache::entered`), sans rien perdre.
/// Les lumières portées (lampe torche) restent sur la grille de la caméra : elles bougent avec
/// elle.
struct Home {
    origin: [i32; 3],
    texture: wgpu::Texture,
    uniform: wgpu::Buffer,
    group: wgpu::BindGroup,
    /// Empreintes de son contenu (cubes de 8 blocs), et ses cubes de verre.
    bricks: HashMap<[i32; 3], u64>,
    glass: Vec<[i32; 3]>,
    /// Son contenu (les cases envoyées à la carte) : rendu au jeu avec la demande suivante,
    /// pour que les morceaux du monde qui ne sont plus chargés gardent leurs blocs.
    cells: Option<std::sync::Arc<Vec<u16>>>,
    /// Son contenu est sur la carte graphique.
    ready: bool,
    /// Demandée au jeu, pas encore reçue.
    asked: bool,
    /// Des blocs ont peut-être changé depuis sa dernière version (`DynGpu::homes_stale_in`).
    stale: bool,
    /// Sa dernière version (ou sa demande).
    checked: std::time::Instant,
    /// Dernière image où une lumière l'a voulue.
    used: u64,
}

/// (v496) Une grille des lumières à faire par le jeu (`DynGpu::wanted_home`) : son coin, et son
/// contenu d'avant s'il y en a un.
pub type WantedGrid = ([i32; 3], Option<std::sync::Arc<Vec<u16>>>);

/// (v496) Grilles des lumières gardées à la fois.
const HOMES: usize = 6;
/// (v496) Une lumière prend une grille des lumières quand elle est à moins de tant de blocs de
/// son milieu (en x et en z ; en y) : la grille voit alors au moins 40 blocs autour d'elle à
/// l'horizontale et 32 à la verticale.
const HOME_CORE: [f32; 2] = [24.0, 16.0];
/// (v496) Une grille des lumières est redemandée au jeu (refaite en arrière-plan, puis comparée :
/// rien n'est renvoyé à la carte ni recalculé si rien n'a changé) au plus toutes les
/// `HOME_REFRESH_S` secondes quand le maillage d'un morceau du monde qu'elle touche a été
/// refait, posé ou retiré (un bloc posé ou cassé, un morceau arrivé : `DynGpu::homes_stale_in` ;
/// le rythme de la grille de la caméra), et par précaution toutes les `HOME_CHECK_S` (sur son
/// portable, refaire une grille prend 40 à 90 ms d'un fil d'arrière-plan). Une demande restée
/// sans réponse `HOME_ASK_S` secondes est refaite.
const HOME_REFRESH_S: f32 = 0.25;
const HOME_CHECK_S: f32 = 60.0;
const HOME_ASK_S: f32 = 10.0;
/// (v496) Une grille des lumières qu'aucune lumière ne veut depuis tant d'images peut être
/// reprise pour d'autres.
const HOME_IDLE: u64 = 600;
/// (v496) Une lumière se fait faire une grille des lumières quand elle se tient depuis
/// `HOME_STILL_FRAMES` images à `HOME_STILL` blocs près au même endroit (une lumière de
/// l'éditeur, un bloc lumineux, une lyre dont la tête tourne) ; la tache d'un laser qui balaie
/// la salle prend celle qui est là, ou la grille de la caméra : sinon chaque endroit où elle
/// passe ferait refaire une grille au jeu.
const HOME_STILL: f32 = 1.5;
const HOME_STILL_FRAMES: u64 = 30;

/// (v496) Le coin de la grille de blocs centrée sur `pos` (au pas de 8, comme celle de la
/// caméra).
fn home_origin(pos: [f32; 3]) -> [i32; 3] {
    use crate::rt::VOX;
    std::array::from_fn(|a| ((pos[a].floor() as i32 - VOX[a] as i32 / 2).div_euclid(8)) * 8)
}

/// (v496) `pos` est-il assez près du milieu de la grille de coin `origin` (`HOME_CORE`) ?
fn home_holds(origin: [i32; 3], pos: [f32; 3]) -> bool {
    use crate::rt::VOX;
    (0..3).all(|a| {
        let mid = origin[a] as f32 + VOX[a] as f32 / 2.0;
        (pos[a] - mid).abs() <= HOME_CORE[usize::from(a == 1)]
    })
}

/// (v496) Le point `pos` est-il dans la grille de blocs de coin `origin` ?
fn grid_holds(origin: [i32; 3], pos: [f32; 3]) -> bool {
    use crate::rt::VOX;
    (0..3).all(|a| pos[a] >= origin[a] as f32 && pos[a] < (origin[a] + VOX[a] as i32) as f32)
}

/// (v496) Le cube de 8 blocs de coin `brick` est-il dans la grille de blocs de coin `origin` ?
fn grid_holds_brick(origin: [i32; 3], brick: [i32; 3]) -> bool {
    use crate::rt::VOX;
    (0..3).all(|a| brick[a] >= origin[a] && brick[a] + 8 <= origin[a] + VOX[a] as i32)
}

/// (v496) La grille de la caméra (coin `cam`) voit-elle, de la lumière en `pos` de portée
/// `range`, quelque chose que sa grille des lumières (coin `home`) ne voit pas ? Il faut
/// qu'elle contienne la lumière (le calcul d'une carte part d'elle et s'arrête au bord de la
/// grille), et que ce qu'elle voit de sa portée dépasse l'autre grille.
fn grid_adds(cam: [i32; 3], home: [i32; 3], pos: [f32; 3], range: f32) -> bool {
    use crate::rt::VOX;
    grid_holds(cam, pos)
        && (0..3).any(|a| {
            let lo = (pos[a] - range).max(cam[a] as f32);
            let hi = (pos[a] + range).min((cam[a] + VOX[a] as i32) as f32);
            lo < home[a] as f32 || hi > (home[a] + VOX[a] as i32) as f32
        })
}

/// (v496) La grille des lumières pour une lumière en `pos`, parmi celles de coins `homes`
/// (`used` : la dernière image où chacune a servi), à l'image `frame` : celle qui la tient
/// déjà ; sinon, pour une lumière qui tient en place (`still`), une de plus (`Err(None)` : à
/// créer) ou une qui ne sert plus (`Err(Some(k))` : à reprendre) ; `Ok(None)` : toutes servent
/// (ou la lumière ne tient pas en place), elle reste sur la grille de la caméra.
fn pick_home(
    homes: &[([i32; 3], u64)],
    pos: [f32; 3],
    frame: u64,
    still: bool,
) -> Result<Option<usize>, Option<usize>> {
    if let Some(k) = homes.iter().position(|h| home_holds(h.0, pos)) {
        return Ok(Some(k));
    }
    if !still {
        return Ok(None);
    }
    if homes.len() < HOMES {
        return Err(None);
    }
    match homes
        .iter()
        .enumerate()
        .filter(|(_, h)| h.1 + HOME_IDLE < frame)
        .min_by_key(|(_, h)| h.1)
    {
        Some((k, _)) => Err(Some(k)),
        None => Ok(None),
    }
}

/// (v203) Empreintes d'une grille de blocs (voir `brick_hashes`), calculées avec elle en
/// arrière-plan : à son arrivée, l'image n'a plus à parcourir son million de cases (une
/// demi à plus d'une milliseconde, à chaque grille refaite pendant qu'on se déplace).
pub struct VoxelBricks {
    /// (v496) Le coin de la grille.
    origin: [i32; 3],
    hashes: HashMap<[i32; 3], u64>,
    /// (v251) Cubes de 8 où il y a du verre (coin monde).
    glass: Vec<[i32; 3]>,
}

impl VoxelBricks {
    pub fn new(origin: [i32; 3], ids: &[u16]) -> Self {
        Self {
            origin,
            hashes: brick_hashes(origin, ids),
            glass: glass_bricks(origin, ids),
        }
    }
}

/// (v251) Cubes de 8 de la grille où il y a du verre (`rt::glass`) : coin monde de chacun.
fn glass_bricks(origin: [i32; 3], ids: &[u16]) -> Vec<[i32; 3]> {
    use crate::rt::VOX;
    let [vx, vy, vz] = VOX.map(|v| v as usize);
    let mut out = Vec::new();
    if ids.len() != vx * vy * vz {
        return out;
    }
    let glass = crate::rt::glass_ids();
    let is_glass = |id: u16| glass.get((id & 0x0fff) as usize).copied().unwrap_or(false);
    for bz in 0..vz / 8 {
        for by in 0..vy / 8 {
            for bx in 0..vx / 8 {
                let found = (bz * 8..bz * 8 + 8).any(|z| {
                    (by * 8..by * 8 + 8).any(|y| {
                        let row = (bx * 8) + vx * (y + vy * z);
                        ids[row..row + 8].iter().any(|&id| is_glass(id))
                    })
                });
                if found {
                    out.push([
                        origin[0] + (bx * 8) as i32,
                        origin[1] + (by * 8) as i32,
                        origin[2] + (bz * 8) as i32,
                    ]);
                }
            }
        }
    }
    out
}

/// Empreintes de la grille de blocs par cubes de 8 (coin monde du cube → empreinte), pour
/// savoir où des blocs ont changé d'une grille à l'autre.
fn brick_hashes(origin: [i32; 3], ids: &[u16]) -> HashMap<[i32; 3], u64> {
    use crate::rt::VOX;
    let [vx, vy, vz] = VOX.map(|v| v as usize);
    let mut out = HashMap::with_capacity((vx / 8) * (vy / 8) * (vz / 8));
    if ids.len() != vx * vy * vz {
        return out;
    }
    for bz in 0..vz / 8 {
        for by in 0..vy / 8 {
            for bx in 0..vx / 8 {
                let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                for z in bz * 8..bz * 8 + 8 {
                    for y in by * 8..by * 8 + 8 {
                        let row = (bx * 8) + vx * (y + vy * z);
                        let mut v: u64 = 0;
                        for (k, &id) in ids[row..row + 8].iter().enumerate() {
                            // Sans la lumière du ciel (bits 12..15) : seuls les blocs comptent.
                            v ^= ((id & 0x0fff) as u64)
                                .wrapping_mul(0x9e37_79b9_7f4a_7c15)
                                .rotate_left(k as u32 * 7);
                        }
                        h = (h ^ v).wrapping_mul(0x0100_0000_01b3);
                    }
                }
                let corner = [
                    origin[0] + (bx * 8) as i32,
                    origin[1] + (by * 8) as i32,
                    origin[2] + (bz * 8) as i32,
                ];
                out.insert(corner, h);
            }
        }
    }
    out
}

/// Cubes de 8 blocs qui comptent pour les cartes, en boîtes monde (coin bas, coin haut) :
/// ceux dont les blocs ont changé (`.0` : les cartes qui les touchent sont à refaire à neuf),
/// et (v496) à part ceux qui entrent dans la grille (`.1` : on ne les voyait pas ; une carte
/// qui ne les a jamais vus est à compléter, `ShadowCache::entered`). Ceux qui en sortent n'ont
/// pas changé : on ne les voit plus, c'est tout ; les cartes calculées quand on les voyait
/// restent justes (sinon, de loin, une carte refaite sans eux laisserait passer la lumière à
/// travers les murs).
type BrickBoxes = Vec<([i32; 3], [i32; 3])>;

fn changed_bricks(
    old: &HashMap<[i32; 3], u64>,
    new: &HashMap<[i32; 3], u64>,
) -> (BrickBoxes, BrickBoxes) {
    let (mut changed, mut entered) = (Vec::new(), Vec::new());
    for (c, h) in new {
        let b = (*c, [c[0] + 8, c[1] + 8, c[2] + 8]);
        match old.get(c) {
            Some(o) if o == h => {}
            Some(_) => changed.push(b),
            None => entered.push(b),
        }
    }
    (changed, entered)
}

/// La grille de blocs (coin `origin`) voit-elle tout le volume de la lumière (sa sphère, ou
/// celle de son cône) ? Sur un axe où le volume est plus grand que la grille, il suffit
/// qu'elle en couvre presque toute la largeur. Sinon une carte calculée maintenant laisserait
/// passer la lumière là où la grille ne voit pas les blocs.
/// Une carte d'ombre à refaire attend-elle que la grille de blocs voie toute sa lumière ?
/// Oui pour une lumière posée loin du joueur : on garde celle d'avant, refaite quand la grille
/// la verra (une première carte se calcule quand même : mieux qu'aucune). (v217) Jamais pour
/// une lumière portée (lampe torche, torche tenue) : elle est au milieu de la grille, qui ne
/// voit pas toujours toute sa portée (la lampe porte jusqu'à 128 blocs), et sa carte d'avant,
/// prise d'ailleurs et dans une autre direction, ne vaut plus rien : sa lumière était coupée
/// par des ombres de ce qu'elle éclairait au moment où on l'a allumée. Au-delà de la grille,
/// rien ne l'arrête. (v222) `baked` : une carte faite pour la lumière telle qu'elle est
/// (`Slot::current`) ; déplacée, tournée ou changée, elle est refaite.
///
/// (v247) Une carte gardée note ce que la grille voyait de sa lumière quand elle a été faite
/// (`Slot::cover`, voir `grid_cover`) : une carte à refaire ne l'est que si la grille d'
/// aujourd'hui en voit au moins autant (sinon la carte refaite laisserait passer la lumière là
/// où la grille ne voit plus ses blocs : « la lumière des lumières ponctuelles passe parfois à
/// travers des blocs pleins quand je m'éloigne et me rapproche ») ; et une carte faite avec une
/// grille qui en voyait peu (le monde chargé loin d'elle) est refaite dès qu'elle en voit
/// nettement plus (voir `prepare`).
fn keeps_old_map(s: &Slot, l: &DynLight, voxels: Option<[i32; 3]>) -> bool {
    s.current()
        && l.owner == 0
        && voxels.is_some_and(|o| !grid_covers(o, l) && grid_cover(o, l) < s.cover - 1e-3)
}

/// (v247) Part de la lumière que voit la grille de blocs (coin `origin`) : moitié pour le cœur
/// de la lumière (sa sphère à 8 blocs au plus de son centre : le bloc où elle est et ses
/// voisins, qui font ses ombres les plus grandes), moitié pour toute sa sphère ; 0 … 1.
fn grid_cover(origin: [i32; 3], l: &DynLight) -> f32 {
    use crate::rt::VOX;
    let (c, r) = bounding_sphere(l);
    let part = |half: f32| {
        (0..3)
            .map(|a| {
                let (g0, g1) = (origin[a] as f32, (origin[a] + VOX[a] as i32) as f32);
                let got = ((c[a] + half).min(g1) - (c[a] - half).max(g0)).max(0.0);
                got / (2.0 * half)
            })
            .product::<f32>()
    };
    0.5 * part(r.clamp(0.5, 8.0)) + 0.5 * part(r.max(0.5))
}

/// (v247) Une carte faite avec une grille qui voyait moins de sa lumière que celle
/// d'aujourd'hui (de `REBAKE_GAIN` au moins) est refaite.
const REBAKE_GAIN: f32 = 0.05;

fn grid_covers(origin: [i32; 3], l: &DynLight) -> bool {
    use crate::rt::VOX;
    let (c, r) = bounding_sphere(l);
    (0..3).all(|a| {
        let (g0, g1) = (origin[a] as f32, (origin[a] + VOX[a] as i32) as f32);
        let need = (2.0 * r).min(VOX[a] as f32 - 8.0);
        let got = (c[a] + r).min(g1) - (c[a] - r).max(g0);
        got >= need - 0.5
    })
}

/// Bruit de valeur 3D qui se répète (`n`³ octets).
fn value_noise(n: u32) -> Vec<u8> {
    let n = n as usize;
    let hash = |x: usize, y: usize, z: usize| -> f32 {
        let mut h = (x as u32).wrapping_mul(73_856_093)
            ^ (y as u32).wrapping_mul(19_349_663)
            ^ (z as u32).wrapping_mul(83_492_791);
        h = (h ^ (h >> 13)).wrapping_mul(1_274_126_177);
        h ^= h >> 16;
        (h & 0xffff) as f32 / 65535.0
    };
    // Grille grossière (4 texels par cellule) interpolée en douceur : des bouffées, pas du
    // grain.
    let cell = 4;
    let m = n / cell;
    let mut out = vec![0u8; n * n * n];
    for z in 0..n {
        for y in 0..n {
            for x in 0..n {
                let (fx, fy, fz) = (
                    x as f32 / cell as f32,
                    y as f32 / cell as f32,
                    z as f32 / cell as f32,
                );
                let (ix, iy, iz) = (
                    fx.floor() as usize,
                    fy.floor() as usize,
                    fz.floor() as usize,
                );
                let s = |t: f32| t * t * (3.0 - 2.0 * t);
                let (ux, uy, uz) = (s(fx.fract()), s(fy.fract()), s(fz.fract()));
                let c = |dx: usize, dy: usize, dz: usize| {
                    hash((ix + dx) % m, (iy + dy) % m, (iz + dz) % m)
                };
                let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let v = lerp(
                    lerp(
                        lerp(c(0, 0, 0), c(1, 0, 0), ux),
                        lerp(c(0, 1, 0), c(1, 1, 0), ux),
                        uy,
                    ),
                    lerp(
                        lerp(c(0, 0, 1), c(1, 0, 1), ux),
                        lerp(c(0, 1, 1), c(1, 1, 1), ux),
                        uy,
                    ),
                    uz,
                );
                out[x + n * (y + n * z)] = (v * 255.0).round() as u8;
            }
        }
    }
    out
}

/// Image ramenée à `GOBO_SIZE` × `GOBO_SIZE` (moyenne des pixels couverts).
fn resample_gobo(img: &GoboImage) -> Vec<u8> {
    let s = GOBO_SIZE as usize;
    let mut out = vec![255u8; s * s];
    if img.width == 0 || img.height == 0 || img.luma.len() < (img.width * img.height) as usize {
        return out;
    }
    let (w, h) = (img.width as usize, img.height as usize);
    for y in 0..s {
        let y0 = y * h / s;
        let y1 = ((y + 1) * h / s).max(y0 + 1).min(h);
        for x in 0..s {
            let x0 = x * w / s;
            let x1 = ((x + 1) * w / s).max(x0 + 1).min(w);
            let mut sum = 0u32;
            for yy in y0..y1 {
                for xx in x0..x1 {
                    sum += img.luma[yy * w + xx] as u32;
                }
            }
            out[y * s + x] = (sum / ((y1 - y0) * (x1 - x0)) as u32) as u8;
        }
    }
    out
}

/// Images de la lumière volumétrique (taille du monde dessiné / 2 ou / 4, (v223) plus la
/// marge de chaque côté) et leurs liaisons.
struct VlTargets {
    key: (u32, u32, u64),
    /// Marge de chaque côté de l'écran (pixels des rayons).
    margin: (u32, u32),
    /// (v223) La marche : lumières posées et portées.
    fixed_view: wgpu::TextureView,
    carried_view: wgpu::TextureView,
    /// (v223) Historique des lumières posées (une image sur deux chacun) et image reprise
    /// que lit la recomposition.
    hist_views: [wgpu::TextureView; 2],
    combined_view: wgpu::TextureView,
    /// Groupes de la marche et de la recomposition, selon la profondeur lue ; de la reprise,
    /// selon l'historique écrit puis la profondeur.
    vl_groups: [wgpu::BindGroup; 2],
    temporal_groups: [[wgpu::BindGroup; 2]; 2],
    comp_groups: [wgpu::BindGroup; 2],
    /// (v443) L'image de la marche pré-lissée (`fs_prebox`, voir `vl_prebox`), ses liaisons
    /// selon la profondeur lue, et celles de la reprise quand elle lit cette image à la place
    /// de celle de la marche.
    boxed_view: wgpu::TextureView,
    prebox_groups: [wgpu::BindGroup; 2],
    temporal_boxed_groups: [[wgpu::BindGroup; 2]; 2],
}

pub(crate) struct VlPipes {
    march: wgpu::RenderPipeline,
    /// La même marche sans le code du bruit (bruit décoché, le cas habituel).
    march_plain: wgpu::RenderPipeline,
    /// (v223) La marche de la marge autour de l'écran (voir `VL_MARGIN`).
    margin: wgpu::RenderPipeline,
    margin_plain: wgpu::RenderPipeline,
    /// (v223) Reprise d'une image à l'autre et lissage (voir `fs_temporal` ; remplace le
    /// lissage seul de la v215).
    temporal: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    /// (v443) Pré-lissage de l'image de la marche avant la reprise (`fs_prebox`).
    prebox: wgpu::RenderPipeline,
}

/// Éclairage différé (voir `dyn_deferred.wgsl`) : un pixel sur quatre (`half`), la moyenne
/// des voisins (`interp`), le calcul exact des autres (`exact`). Ceux qui calculent la
/// lumière ont leur variante sans ombres douces (aucune lumière à l'écran n'en a :
/// préréglage Rapide, « Ombres des blocs » décochée).
pub(crate) struct DeferredPipes {
    half: wgpu::RenderPipeline,
    half_hard: wgpu::RenderPipeline,
    interp: wgpu::RenderPipeline,
    exact: wgpu::RenderPipeline,
    exact_hard: wgpu::RenderPipeline,
    /// (v199) Les mêmes sur la face translucide de chaque pixel (eau, verre, glace).
    water_half: wgpu::RenderPipeline,
    water_half_hard: wgpu::RenderPipeline,
    water_interp: wgpu::RenderPipeline,
    water: wgpu::RenderPipeline,
    water_hard: wgpu::RenderPipeline,
    /// (v220) Ombres des joueurs aux lumières : un peu de mouvement pour l'anticrénelage
    /// (`fs_shadow_motion`).
    motion: wgpu::RenderPipeline,
    /// (v426) Le calcul exact et ce mouvement en une passe (`fs_deferred_moving`, deux images
    /// écrites) : avec et sans le code des ombres douces.
    exact_moving: wgpu::RenderPipeline,
    exact_hard_moving: wgpu::RenderPipeline,
}

/// (v199) Groupes des passes de l'eau (voir `encode_water`), pour les images du TAA de
/// génération `generation`.
struct WaterGroups {
    generation: u64,
    group: wgpu::BindGroup,
    interp: wgpu::BindGroup,
}

/// Liaisons de l'éclairage différé (profondeur lue, albédo, surface), refaites quand les
/// images du TAA sont recréées.
struct DeferredTargets {
    generation: u64,
    groups: [wgpu::BindGroup; 2],
    /// Lumière d'un pixel sur quatre (demi-résolution, `fs_half`), pochoir des pixels
    /// laissés au calcul exact, et les liaisons de `fs_interp` (qui lit la première).
    half_view: wgpu::TextureView,
    stencil_view: wgpu::TextureView,
    interp_groups: [wgpu::BindGroup; 2],
}

/// Lumière d'un pixel sur quatre : diffus et reflets en demi-flottants, clé de la surface.
const HALF_LIGHT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;
/// Pochoir de l'éclairage différé : 1 là où la moyenne des voisins a suffi.
const LIGHT_STENCIL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Stencil8;

/// Images par bloc d'essai de l'éclairage en demi-résolution, blocs par essai (la moitié
/// dans chaque mode, en alternance), images ignorées au début d'un bloc (les temps GPU
/// arrivent avec quelques images de retard), images avant un nouvel essai.
const HALF_BLOCK: u32 = 32;
const HALF_BLOCKS: u32 = 8;
const HALF_SKIP: u32 = 6;
/// (v197) Ressayé toutes les ~20 000 images (une minute et demie à 230 images/s, contre
/// 17 s avant) : chaque essai passe 256 images en mode alterné, dont une partie dans le
/// mode le plus lent. L'image est la même dans les deux modes.
const HALF_RETRY: u32 = 20_000;

/// Éclairage en demi-résolution : essayé contre le calcul exact par blocs d'images, et
/// gardé seulement s'il est plus rapide sur cette carte graphique (même image dans les deux
/// cas). Ressayé de temps en temps : la scène change.
#[derive(Default)]
struct HalfTrial {
    /// Images depuis le début de l'essai (ou de la décision).
    frames: u32,
    /// Temps GPU des lumières (ms) : somme et nombre, calcul exact (0) et demi (1).
    sum: [f64; 2],
    n: [u32; 2],
    /// Décision de l'essai (vrai : demi-résolution), et celle d'avant (journal).
    decided: Option<bool>,
    last: Option<bool>,
}

/// (v295) Essais : `MINELIB_DEMI_RES=0` ou `1` impose le calcul exact ou la demi-résolution
/// (sans essai).
fn forced_half() -> Option<bool> {
    static F: std::sync::OnceLock<Option<bool>> = std::sync::OnceLock::new();
    *F.get_or_init(|| match std::env::var("MINELIB_DEMI_RES").ok()?.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    })
}

impl HalfTrial {
    /// Mode de l'image en cours (vrai : demi-résolution).
    fn mode(&self) -> bool {
        if let Some(f) = forced_half() {
            return f;
        }
        self.decided
            .unwrap_or((self.frames / HALF_BLOCK).is_multiple_of(2))
    }

    /// Une image de plus où les lumières sont dessinées.
    fn tick(&mut self) {
        self.frames += 1;
        match self.decided {
            None if self.frames >= HALF_BLOCK * HALF_BLOCKS => {
                let mean = |k: usize| self.sum[k] / self.n[k].max(1) as f64;
                let half = self.n[0] > 0 && self.n[1] > 0 && mean(1) < mean(0) * 0.97;
                if self.last != Some(half) {
                    log::info!(
                        "éclairage en demi-résolution : {:.2} ms, calcul exact : {:.2} ms → {}",
                        mean(1),
                        mean(0),
                        if half { "gardé" } else { "pas gardé" }
                    );
                }
                self.decided = Some(half);
                self.last = Some(half);
                self.frames = 0;
            }
            Some(_) if self.frames >= HALF_RETRY => {
                *self = Self {
                    last: self.last,
                    ..Self::default()
                };
            }
            _ => {}
        }
    }

    /// Temps GPU des lumières d'une image (quelques images plus tôt, dans le même bloc).
    fn note(&mut self, ms: f32) {
        if self.decided.is_some() || self.frames % HALF_BLOCK < HALF_SKIP {
            return;
        }
        let k = self.mode() as usize;
        self.sum[k] += ms as f64;
        self.n[k] += 1;
    }
}

/// Ressources GPU des lumières dynamiques.
pub(crate) struct DynGpu {
    header: wgpu::Buffer,
    lights_buf: wgpu::Buffer,
    tiles_buf: wgpu::Buffer,
    /// Rectangles des cases éclairées (voir `lit_rects`) : où dessiner les passes des
    /// lumières.
    rects_buf: wgpu::Buffer,
    rects: Vec<[f32; 4]>,
    /// (v440) Ce qui a été envoyé dans `rects_buf` et `bake_uniform` (souvent pareil d'une
    /// image à l'autre : pas renvoyé).
    rects_sent: crate::sent::Sent,
    bake_sent: crate::sent::Sent,
    atlas: Option<(wgpu::Texture, wgpu::TextureView)>,
    atlas_size: u32,
    tile_size: u32,
    quality: u8,
    /// (v378) L'atlas a ses 1024 cases (`shadow_layout`) ; il en faut plus que la qualité n'en
    /// donne (`wants_dense`) ; images de suite où la moitié suffirait.
    dense: bool,
    wants_dense: bool,
    dense_calm: u32,
    max_texture: u32,
    cmp_sampler: wgpu::Sampler,
    gobo_view: wgpu::TextureView,
    gobo_sampler: wgpu::Sampler,
    // Calcul des cartes d'ombre (le pipeline est compilé avec les autres shaders des
    // lumières, voir `LightPipes`).
    pub(crate) bake_bgl: wgpu::BindGroupLayout,
    bake_group: Option<wgpu::BindGroup>,
    jobs_buf: wgpu::Buffer,
    bake_uniform: wgpu::Buffer,
    /// Les cases à calculer à cette image (`Bake`).
    jobs: Vec<Bake>,
    /// (v496) Les grilles des lumières (`Home`), et de quoi faire le groupe de leur calcul
    /// (palette, textures des blocs, échantillonneur : ceux de `bind_bake`).
    homes: Vec<Home>,
    bake_res: Option<(wgpu::TextureView, wgpu::TextureView, wgpu::Sampler)>,
    // Volumétrique.
    pub(crate) vl_bgl: wgpu::BindGroupLayout,
    pub(crate) comp_bgl: wgpu::BindGroupLayout,
    noise_view: wgpu::TextureView,
    noise_sampler: wgpu::Sampler,
    vl_targets: Option<VlTargets>,
    /// (v223) Rayons repris d'une image à l'autre : `VlFrameGpu` de l'image, caméra de cette
    /// image et de la précédente (vue-projection comptée depuis la caméra, position),
    /// empreinte des lumières posées à rayons (changée : historique oublié), image où les
    /// rayons ont été faits la dernière fois, des lumières posées touchent la marge.
    vl_frame_buf: wgpu::Buffer,
    vl_cur: Option<(Mat4, Vec3)>,
    vl_prev: Option<(Mat4, Vec3)>,
    vl_sig: u64,
    vl_sig_changed: bool,
    vl_last: u64,
    vl_margin_lights: bool,
    /// (v496) L'image des rayons d'avant valait encore à l'image d'avant (`vl_margin_now`).
    vl_was_valid: bool,
    // Éclairage différé.
    pub(crate) def_bgl: wgpu::BindGroupLayout,
    /// Celles de `fs_interp` : les mêmes, plus la lumière d'un pixel sur quatre.
    pub(crate) interp_bgl: wgpu::BindGroupLayout,
    def_targets: Option<DeferredTargets>,
    /// (v199) Celles de `fs_water` et `fs_water_half` : cases éclairées et face translucide
    /// de chaque pixel ; celles de `fs_water_interp` : les mêmes, plus la lumière d'un pixel
    /// sur quatre. Leurs groupes, refaits quand les images du TAA sont recréées.
    pub(crate) water_bgl: wgpu::BindGroupLayout,
    pub(crate) water_interp_bgl: wgpu::BindGroupLayout,
    water_groups: Option<WaterGroups>,
    // État de l'image.
    lights: Vec<DynLight>,
    settings: DynSettings,
    cache: ShadowCache,
    bricks: HashMap<[i32; 3], u64>,
    /// (v496) Le coin de la grille de blocs de la caméra dont `bricks` sont les empreintes.
    vox_origin: Option<[i32; 3]>,
    /// (v488) Écrans vidéo qui arrêtent la lumière (`set_panels`).
    panels: Vec<LightPanel>,
    frame: u64,
    pub stats: DynStats,
    /// Les liaisons du monde sont à refaire (atlas ou gobos recréés).
    pub rebind: bool,
    vl_active: bool,
    /// Bruit des rayons coché (sinon : la marche sans son code).
    vl_noise: bool,
    /// Une lumière au moins a des ombres douces (sinon : l'éclairage différé sans leur code).
    any_soft: bool,
    /// (v220) Une lumière au moins a des ombres de joueurs (boîtes ou atlas des joueurs) :
    /// passe du mouvement de leurs ombres (voir `encode_deferred`).
    any_player_shadow: bool,
    /// Éclairage en demi-résolution à cette image (réglage coché et plus rapide ici).
    half_now: bool,
    /// (v384) « Sur la partie graphique intégrée, avec les lumières ponctuelles, vise 30 FPS
    /// au plus bas, 60 en moyenne » : là, toutes les lumières du jeu (torches, blocs lumineux)
    /// prennent leur ombre en une lecture et leur teinte par le verre sans suivre le chemin
    /// bloc par bloc, sans la première passe qui choisit lesquelles comptent (`DL_MINOR`) ;
    /// les lumières posées dans l'éditeur gardent tout. Voulu par la répartition du travail
    /// selon la carte (`gpu_plan` du jeu, voir `Renderer::set_light_economy`).
    pub economy: bool,
    half_trial: HalfTrial,
    gpu_lights: Vec<GpuLight>,
    tiles: Vec<u32>,
    /// (v220) Atlas des ombres des joueurs : mêmes cases que `atlas`, en proportion. Effacé
    /// puis redessiné à chaque image où des joueurs sont à portée d'une lumière qui a sa
    /// carte : toute une foule y fait son ombre, au-delà des boîtes exactes.
    ent_atlas: Option<(wgpu::Texture, wgpu::TextureView)>,
    ent_size: u32,
    /// (v251) Atlas des teintes (voir `tint_side`) et son côté ; cases de verre de la grille,
    /// par cubes de 8 (coin monde) : une lumière qui en a un à sa portée a sa carte de teinte.
    tint_atlas: Option<(wgpu::Texture, wgpu::TextureView)>,
    tint_size: u32,
    glass_bricks: Vec<[i32; 3]>,
    /// Cases de l'atlas des joueurs à dessiner à cette image, et leurs joueurs (indices dans
    /// les joueurs donnés à `prepare`).
    pub(crate) ent_jobs: Vec<EntJob>,
    pub(crate) ent_casters: Vec<u32>,
    /// Il y a quelque chose dans l'atlas des joueurs (à effacer quand il n'y a plus rien).
    pub(crate) ent_dirty: bool,
}

/// Entrées du groupe du monde (liaisons 7 à 13, et (v220) 23) pour les lumières
/// dynamiques.
pub(crate) fn world_layout_entries() -> [wgpu::BindGroupLayoutEntry; 9] {
    let frag = wgpu::ShaderStages::FRAGMENT;
    [
        wgpu::BindGroupLayoutEntry {
            binding: 7,
            visibility: frag,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: frag,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: frag,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 10,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 11,
            visibility: frag,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 12,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2Array,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 13,
            visibility: frag,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        // (v220) Atlas des ombres des joueurs.
        wgpu::BindGroupLayoutEntry {
            binding: 23,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        // (v251) Atlas des teintes (lumière passée par le verre), lu texel par texel.
        // (v262) Entiers : quatre paires de demi-flottants par texel.
        wgpu::BindGroupLayoutEntry {
            binding: 24,
            visibility: frag,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Uint,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
    ]
}

/// (v220) Un atlas des ombres des joueurs de `size` pixels de côté.
/// (v251) Format de la carte de teinte des lumières près du verre. (v262) Quatre paires de
/// demi-flottants (`fs_tint` de shadow_bake.wgsl) : ce qu'absorbent le premier verre et tous
/// les verres traversés, avec la distance du premier et celle de la dernière surface de verre
/// (le rayon entre deux verres n'a que la couleur du premier).
pub(crate) const TINT_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

/// (v251) Côté de l'atlas des teintes pour un atlas des ombres de `size` pixels : les mêmes
/// cases, deux fois plus petites de côté (quatre au-delà de 4 096 : au plus 2 048 pixels,
/// 64 Mo depuis la v259, 16 octets par texel).
fn tint_side(size: u32) -> u32 {
    if size > 4096 {
        (size / 4).max(1)
    } else {
        (size / 2).max(1)
    }
}

fn tint_atlas(device: &wgpu::Device, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("teinte des lumières par le verre"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: TINT_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    (tex, view)
}

fn ent_atlas(device: &wgpu::Device, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("ombres des joueurs aux lumières"),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: ENT_ATLAS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let view = tex.create_view(&Default::default());
    (tex, view)
}

fn tex_entry(
    binding: u32,
    sample_type: wgpu::TextureSampleType,
    dim: wgpu::TextureViewDimension,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: dim,
            multisampled: false,
        },
        count: None,
    }
}

/// Source WGSL complète d'un shader qui utilise les lumières dynamiques. (v268) La teinte du
/// verre sur les surfaces vient de la carte de teinte seule (dynlights_glass_off.wgsl).
pub(crate) fn with_dynlights(src: &str) -> String {
    format!(
        "{src}\n{}\n{}\n{}",
        include_str!("shaders/gbuffer.wgsl"),
        include_str!("shaders/dynlights.wgsl"),
        include_str!("shaders/dynlights_glass_off.wgsl")
    )
}

/// (v268) La même chose pour l'éclairage différé (dyn_deferred.wgsl, qui lit la grille de
/// blocs) : la teinte du verre sur les surfaces suivie exactement, case par case
/// (dynlights_glass.wgsl).
pub(crate) fn with_dynlights_glass(src: &str) -> String {
    format!(
        "{src}\n{}\n{}\n{}",
        include_str!("shaders/gbuffer.wgsl"),
        include_str!("shaders/dynlights.wgsl"),
        include_str!("shaders/dynlights_glass.wgsl")
    )
}

/// Le même shader sans le code des lumières (`dyn_active()` toujours faux) : celui de tous
/// les jours, tant qu'aucune lumière n'est posée.
pub(crate) fn without_dynlights(src: &str) -> String {
    format!(
        "{src}\n{}\n{}",
        include_str!("shaders/gbuffer.wgsl"),
        include_str!("shaders/dynlights_off.wgsl")
    )
}

/// Compile `f` et note son temps dans le journal (`label`).
fn timed<T>(label: &str, f: impl FnOnce() -> T) -> T {
    let t0 = std::time::Instant::now();
    let out = f();
    log::info!("  {label} : {:.1} s", t0.elapsed().as_secs_f32());
    out
}

/// Pipelines des lumières : éclairage différé, calcul des cartes d'ombre, rayons
/// volumétriques et leur recomposition, chacun sur son fil (`Renderer::spawn_lit`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn light_pipes(
    device: &wgpu::Device,
    world_bgl: &wgpu::BindGroupLayout,
    bake_bgl: &wgpu::BindGroupLayout,
    vl_bgl: &wgpu::BindGroupLayout,
    comp_bgl: &wgpu::BindGroupLayout,
    def_bgl: &wgpu::BindGroupLayout,
    interp_bgl: &wgpu::BindGroupLayout,
    water_bgl: &wgpu::BindGroupLayout,
    water_interp_bgl: &wgpu::BindGroupLayout,
    surface: wgpu::TextureFormat,
) -> (
    (
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
        wgpu::RenderPipeline,
    ),
    VlPipes,
    DeferredPipes,
    wgpu::RenderPipeline,
) {
    let bake_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("ombres : calcul"),
        bind_group_layouts: &[bake_bgl],
        push_constant_ranges: &[],
    });
    let bake_shader = crate::shader_module(device, wgpu::include_wgsl!("shaders/shadow_bake.wgsl"));
    // Volumétrique : la marche lit la scène (groupe 1) et les lumières (groupe 0 du monde) ;
    // la recomposition a son propre groupe.
    let src = with_dynlights(include_str!("shaders/volumetric.wgsl"));
    let shader = crate::shader_module(device, wgpu::ShaderModuleDescriptor {
        label: Some("volumétrique"),
        source: wgpu::ShaderSource::Wgsl(src.into()),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("volumétrique"),
        bind_group_layouts: &[world_bgl, vl_bgl],
        push_constant_ranges: &[],
    });
    let comp_shader = crate::shader_module(device, wgpu::include_wgsl!("shaders/vl_composite.wgsl"));
    let comp_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("volumétrique : recomposition"),
        bind_group_layouts: &[comp_bgl],
        push_constant_ranges: &[],
    });
    // Éclairage différé : lit le monde (groupe 0, lumières comprises) et ce que les
    // opaques ont laissé (groupe 1).
    let def_src = with_dynlights_glass(include_str!("shaders/dyn_deferred.wgsl"));
    let def_shader = crate::shader_module(device, wgpu::ShaderModuleDescriptor {
        label: Some("éclairage différé"),
        source: wgpu::ShaderSource::Wgsl(def_src.into()),
    });
    let def_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("éclairage différé"),
        bind_group_layouts: &[world_bgl, def_bgl],
        push_constant_ranges: &[],
    });
    let interp_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("éclairage différé : moyenne des voisins"),
        bind_group_layouts: &[world_bgl, interp_bgl],
        push_constant_ranges: &[],
    });
    let water_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumières sur l'eau"),
        bind_group_layouts: &[world_bgl, water_bgl],
        push_constant_ranges: &[],
    });
    let water_interp_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("lumières sur l'eau : moyenne des voisins"),
        bind_group_layouts: &[world_bgl, water_interp_bgl],
        push_constant_ranges: &[],
    });
    let add = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    let keep_alpha = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    };
    let additive = Some(wgpu::BlendState {
        color: add,
        alpha: keep_alpha,
    });
    // Tous en même temps, chacun sur son fil (compilation lente sous DirectX).
    std::thread::scope(|sc| {
        let arm = sc.spawn(|| {
            timed("bras à la première personne", || {
                crate::viewmodel::arm_lit_pipeline(device, world_bgl, surface)
            })
        });
        // Éclairage différé : un pixel sur quatre, la moyenne des voisins, le calcul exact des
        // autres (avec et sans le code des ombres douces), chacun sur son fil.
        let (def_layout, def_shader) = (&def_layout, &def_shader);
        let def =
            |label: &'static str, vs: &'static str, fs: &'static str, hard: bool, half: bool| {
                sc.spawn(move || {
                    timed(label, || {
                        stencil_variant(
                            device,
                            label,
                            def_layout,
                            def_shader,
                            vs,
                            fs,
                            if half {
                                HALF_LIGHT_FORMAT
                            } else {
                                COLOR_FORMAT
                            },
                            if half { None } else { additive },
                            if hard {
                                &[("DL_SOFT_SHADOWS", 0.0)]
                            } else {
                                &[]
                            },
                            (!half).then(|| light_stencil(false)),
                        )
                    })
                })
            };
        let half = def(
            "éclairage différé : un pixel sur quatre",
            "vs_tiles_half",
            "fs_half",
            false,
            true,
        );
        let half_hard = def(
            "éclairage différé : un pixel sur quatre (ombres nettes)",
            "vs_tiles_half",
            "fs_half",
            true,
            true,
        );
        let exact = def(
            "éclairage différé : calcul exact",
            "vs_tiles",
            "fs_deferred",
            false,
            false,
        );
        let exact_hard = def(
            "éclairage différé : calcul exact (ombres nettes)",
            "vs_tiles",
            "fs_deferred",
            true,
            false,
        );
        // (v426) Le calcul exact et le mouvement des ombres des joueurs en une passe.
        let moving = |label: &'static str, hard: bool| {
            sc.spawn(move || {
                timed(label, || {
                    deferred_moving_pipeline(device, label, def_layout, def_shader, additive, add, hard)
                })
            })
        };
        let exact_moving = moving("éclairage différé et mouvement des ombres des joueurs", false);
        let exact_hard_moving = moving(
            "éclairage différé et mouvement des ombres des joueurs (ombres nettes)",
            true,
        );
        // (v220) Ombres des joueurs : mouvement ajouté sur l'image des mouvements.
        let motion = sc.spawn(move || {
            timed("ombres des joueurs : mouvement", || {
                stencil_variant(
                    device,
                    "ombres des joueurs : mouvement",
                    def_layout,
                    def_shader,
                    "vs_tiles",
                    "fs_shadow_motion",
                    crate::taa::MOTION_FORMAT,
                    Some(wgpu::BlendState {
                        color: add,
                        alpha: add,
                    }),
                    &[("DL_SOFT_SHADOWS", 0.0)],
                    None,
                )
            })
        });
        // (v199) Eau, verre, glace : la face translucide de chaque pixel, de la même façon.
        let (water_layout, water_interp_layout) = (&water_layout, &water_interp_layout);
        let water =
            |label: &'static str, vs: &'static str, fs: &'static str, hard: bool, half: bool| {
                sc.spawn(move || {
                    timed(label, || {
                        stencil_variant(
                            device,
                            label,
                            water_layout,
                            def_shader,
                            vs,
                            fs,
                            if half {
                                HALF_LIGHT_FORMAT
                            } else {
                                COLOR_FORMAT
                            },
                            if half { None } else { additive },
                            if hard {
                                &[("DL_SOFT_SHADOWS", 0.0)]
                            } else {
                                &[]
                            },
                            (!half).then(|| light_stencil(false)),
                        )
                    })
                })
            };
        let water_half = water(
            "lumières sur l'eau : un pixel sur quatre",
            "vs_tiles_half",
            "fs_water_half",
            false,
            true,
        );
        let water_half_hard = water(
            "lumières sur l'eau : un pixel sur quatre (ombres nettes)",
            "vs_tiles_half",
            "fs_water_half",
            true,
            true,
        );
        let water_exact = water(
            "lumières sur l'eau : calcul exact",
            "vs_tiles",
            "fs_water",
            false,
            false,
        );
        let water_exact_hard = water(
            "lumières sur l'eau : calcul exact (ombres nettes)",
            "vs_tiles",
            "fs_water",
            true,
            false,
        );
        let water_interp = sc.spawn(move || {
            timed("lumières sur l'eau : moyenne des voisins", || {
                stencil_variant(
                    device,
                    "lumières sur l'eau : moyenne des voisins",
                    water_interp_layout,
                    def_shader,
                    "vs_tiles",
                    "fs_water_interp",
                    COLOR_FORMAT,
                    additive,
                    &[],
                    Some(light_stencil(true)),
                )
            })
        });
        let interp = sc.spawn(|| {
            timed("éclairage différé : moyenne des voisins", || {
                stencil_variant(
                    device,
                    "éclairage différé : moyenne des voisins",
                    &interp_layout,
                    def_shader,
                    "vs_tiles",
                    "fs_interp",
                    COLOR_FORMAT,
                    additive,
                    &[],
                    Some(light_stencil(true)),
                )
            })
        });
        // (v496) Deux fois le même calcul : la carte refaite à neuf (tout est écrit), et la
        // carte complétée (`Slot::grow` : écrit seulement là où le bloqueur trouvé est plus
        // proche que celui de la carte d'avant ; la distance est la profondeur de la case).
        let bake_pipe = |label: &'static str, compare: wgpu::CompareFunction| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&bake_layout),
                vertex: wgpu::VertexState {
                    module: &bake_shader,
                    entry_point: Some("vs_bake"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: ATLAS_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: compare,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &bake_shader,
                    entry_point: Some("fs_bake"),
                    compilation_options: Default::default(),
                    targets: &[],
                }),
                multiview: None,
                cache: None,
            })
        };
        let bake = sc.spawn(move || {
            timed("cartes d'ombre", || {
                (
                    bake_pipe(
                        "ombres des lumières : calcul",
                        wgpu::CompareFunction::Always,
                    ),
                    bake_pipe(
                        "ombres des lumières : calcul ajouté",
                        wgpu::CompareFunction::Less,
                    ),
                )
            })
        });
        // (v251) Cartes de teinte (lumière passée par le verre) : même calcul, une couleur.
        let tint = sc.spawn(|| {
            timed("cartes de teinte", || {
                device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: Some("teinte des lumières par le verre : calcul"),
                    layout: Some(&bake_layout),
                    vertex: wgpu::VertexState {
                        module: &bake_shader,
                        entry_point: Some("vs_bake"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    fragment: Some(wgpu::FragmentState {
                        module: &bake_shader,
                        entry_point: Some("fs_tint"),
                        compilation_options: Default::default(),
                        targets: &[Some(wgpu::ColorTargetState {
                            format: TINT_FORMAT,
                            blend: None,
                            write_mask: wgpu::ColorWrites::ALL,
                        })],
                    }),
                    multiview: None,
                    cache: None,
                })
            })
        });
        // (v223) Deux images : lumières posées et lumières portées ; l'écran (`vs_tiles`)
        // et la marge (`vs_margin`), avec ou sans le code du bruit.
        let march = sc.spawn(|| {
            timed("rayons volumétriques", || {
                pair_pipeline(device, "volumétrique", &layout, &shader, "vs_tiles", "fs_vl", &[])
            })
        });
        let march_plain = sc.spawn(|| {
            timed("rayons volumétriques (sans bruit)", || {
                pair_pipeline(
                    device,
                    "volumétrique (sans bruit)",
                    &layout,
                    &shader,
                    "vs_tiles",
                    "fs_vl",
                    &[("VL_NOISE", 0.0)],
                )
            })
        });
        let margin = sc.spawn(|| {
            timed("rayons volumétriques (marge)", || {
                pair_pipeline(
                    device,
                    "volumétrique : marge",
                    &layout,
                    &shader,
                    "vs_margin",
                    "fs_vl",
                    &[],
                )
            })
        });
        let margin_plain = sc.spawn(|| {
            timed("rayons volumétriques (marge, sans bruit)", || {
                pair_pipeline(
                    device,
                    "volumétrique : marge (sans bruit)",
                    &layout,
                    &shader,
                    "vs_margin",
                    "fs_vl",
                    &[("VL_NOISE", 0.0)],
                )
            })
        });
        let composite = sc.spawn(|| {
            timed("recomposition des rayons", || {
                // (v371) Avec leur marque dans l'alpha de l'image du monde (`LIGHT_LAYER`).
                fullscreen_pipeline(
                    device,
                    "volumétrique : recomposition",
                    &comp_layout,
                    &comp_shader,
                    "vs_tiles",
                    "fs_composite",
                    COLOR_FORMAT,
                    Some(crate::taa::LIGHT_LAYER),
                )
            })
        });
        let temporal = sc.spawn(|| {
            timed("reprise des rayons", || {
                pair_pipeline(
                    device,
                    "volumétrique : reprise",
                    &comp_layout,
                    &comp_shader,
                    "vs_full",
                    "fs_temporal",
                    &[],
                )
            })
        });
        // (v443) Une seule image des rayons, écrite en entier.
        let prebox = sc.spawn(|| {
            timed("pré-lissage des rayons", || {
                fullscreen_pipeline(
                    device,
                    "volumétrique : pré-lissage",
                    &comp_layout,
                    &comp_shader,
                    "vs_full",
                    "fs_prebox",
                    VL_FORMAT,
                    None,
                )
            })
        });
        let (bake, bake_merge) = bake.join().expect("pipeline des ombres des lumières");
        (
            (
                bake,
                bake_merge,
                tint.join().expect("pipeline des teintes des lumières"),
            ),
            VlPipes {
                march: march.join().expect("pipeline volumétrique"),
                march_plain: march_plain
                    .join()
                    .expect("pipeline volumétrique (sans bruit)"),
                margin: margin.join().expect("pipeline volumétrique (marge)"),
                margin_plain: margin_plain
                    .join()
                    .expect("pipeline volumétrique (marge, sans bruit)"),
                temporal: temporal.join().expect("pipeline de reprise des rayons"),
                composite: composite.join().expect("pipeline de recomposition"),
                prebox: prebox.join().expect("pipeline de pré-lissage des rayons"),
            },
            DeferredPipes {
                half: half
                    .join()
                    .expect("éclairage différé : un pixel sur quatre"),
                half_hard: half_hard
                    .join()
                    .expect("éclairage différé : un pixel sur quatre"),
                interp: interp.join().expect("éclairage différé : moyenne"),
                exact: exact.join().expect("éclairage différé : calcul exact"),
                exact_hard: exact_hard.join().expect("éclairage différé : calcul exact"),
                water_half: water_half.join().expect("lumières sur l'eau"),
                water_half_hard: water_half_hard.join().expect("lumières sur l'eau"),
                water_interp: water_interp.join().expect("lumières sur l'eau"),
                water: water_exact.join().expect("lumières sur l'eau"),
                water_hard: water_exact_hard.join().expect("lumières sur l'eau"),
                motion: motion.join().expect("ombres des joueurs : mouvement"),
                exact_moving: exact_moving
                    .join()
                    .expect("éclairage différé et mouvement des ombres des joueurs"),
                exact_hard_moving: exact_hard_moving
                    .join()
                    .expect("éclairage différé et mouvement des ombres des joueurs"),
            },
            arm.join().expect("pipeline du bras éclairé"),
        )
    })
}

#[allow(clippy::too_many_arguments)]
fn fullscreen_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    fullscreen_variant(device, label, layout, shader, vs, fs, format, blend, &[])
}

/// Comme `fullscreen_pipeline`, avec des constantes du shader de pixels fixées à la
/// compilation (`override` en WGSL) : le code qu'elles coupent disparaît du shader.
#[allow(clippy::too_many_arguments)]
fn fullscreen_variant(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    stencil_variant(
        device, label, layout, shader, vs, fs, format, blend, constants, None,
    )
}

/// (v223) Passe à deux images des rayons (`VL_FORMAT`), écrites en entier, sans mélange.
fn pair_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    constants: &[(&str, f64)],
) -> wgpu::RenderPipeline {
    let target = Some(wgpu::ColorTargetState {
        format: VL_FORMAT,
        blend: None,
        write_mask: wgpu::ColorWrites::ALL,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: None,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[target.clone(), target],
        }),
        multiview: None,
        cache: None,
    })
}

/// Canaux écrits : l'image du monde garde son alpha (on y ajoute la lumière) ; les images à
/// part (éclairage en demi-résolution, rayons et leurs profondeurs) sont écrites en entier.
/// (De la v151 à la v186, les rayons n'écrivaient pas leur alpha, la profondeur de leurs
/// pixels : la recomposition ne savait plus séparer un objet du fond, d'où des bords sombres
/// en escalier autour des blocs.)
/// (v371) Sauf la lumière sans profondeur (`taa::LIGHT_LAYER`, les rayons) : elle met sa marque
/// dans l'alpha de l'image du monde.
fn write_mask(format: wgpu::TextureFormat, blend: Option<wgpu::BlendState>) -> wgpu::ColorWrites {
    if format == COLOR_FORMAT && blend != Some(crate::taa::LIGHT_LAYER) {
        wgpu::ColorWrites::COLOR
    } else {
        wgpu::ColorWrites::ALL
    }
}

/// Pochoir de l'éclairage différé : `fs_interp` met 1 là où la moyenne a suffi
/// (`write`), le calcul exact ne passe que là où il vaut 0.
fn light_stencil(write: bool) -> wgpu::DepthStencilState {
    let face = wgpu::StencilFaceState {
        compare: if write {
            wgpu::CompareFunction::Always
        } else {
            wgpu::CompareFunction::Equal
        },
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: if write {
            wgpu::StencilOperation::Replace
        } else {
            wgpu::StencilOperation::Keep
        },
    };
    wgpu::DepthStencilState {
        format: LIGHT_STENCIL_FORMAT,
        depth_write_enabled: false,
        depth_compare: wgpu::CompareFunction::Always,
        stencil: wgpu::StencilState {
            front: face,
            back: face,
            read_mask: 0xff,
            write_mask: if write { 0xff } else { 0 },
        },
        bias: Default::default(),
    }
}

/// (v426) `fs_deferred_moving` : le calcul exact de l'éclairage différé (image du monde, comme
/// `exact`) et le mouvement des ombres des joueurs (image des mouvements, comme `motion`) en
/// une passe, chacun avec le mélange de sa passe d'avant. `hard` : sans le code des ombres
/// douces.
#[allow(clippy::too_many_arguments)]
fn deferred_moving_pipeline(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    color_blend: Option<wgpu::BlendState>,
    add: wgpu::BlendComponent,
    hard: bool,
) -> wgpu::RenderPipeline {
    let motion_blend = Some(wgpu::BlendState { color: add, alpha: add });
    let constants: &[(&str, f64)] = if hard { &[("DL_SOFT_SHADOWS", 0.0)] } else { &[] };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_tiles"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: Some(light_stencil(false)),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_deferred_moving"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[
                Some(wgpu::ColorTargetState {
                    format: COLOR_FORMAT,
                    blend: color_blend,
                    write_mask: write_mask(COLOR_FORMAT, color_blend),
                }),
                Some(wgpu::ColorTargetState {
                    format: crate::taa::MOTION_FORMAT,
                    blend: motion_blend,
                    write_mask: write_mask(crate::taa::MOTION_FORMAT, motion_blend),
                }),
            ],
        }),
        multiview: None,
        cache: None,
    })
}

/// Comme `fullscreen_variant`, avec le pochoir de l'éclairage différé (`light_stencil`).
#[allow(clippy::too_many_arguments)]
fn stencil_variant(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    vs: &str,
    fs: &str,
    format: wgpu::TextureFormat,
    blend: Option<wgpu::BlendState>,
    constants: &[(&str, f64)],
    stencil: Option<wgpu::DepthStencilState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        depth_stencil: stencil,
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: write_mask(format, blend),
            })],
        }),
        multiview: None,
        cache: None,
    })
}

impl DynGpu {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let buf = |label: &str, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let header = buf(
            "lumières : en-tête",
            std::mem::size_of::<GpuHeader>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let lights_buf = buf(
            "lumières",
            (MAX_DYN_LIGHTS * std::mem::size_of::<GpuLight>()) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        // (v223) Une tuile de plus : la marge des rayons (voir `bin_tiles`). (v378) Puis les
        // tranches de distance.
        let tiles_buf = buf(
            "lumières : tuiles",
            (TILE_WORDS * 4) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        let vl_frame_buf = buf(
            "volumétrique : image précédente",
            std::mem::size_of::<VlFrameGpu>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let rects_buf = buf(
            "lumières : cases éclairées",
            (TILES_X * TILES_Y * 16) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        let jobs_buf = buf(
            "ombres : travaux",
            (MAX_JOBS * std::mem::size_of::<BakeJob>()) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        let bake_uniform = buf(
            "ombres : grille",
            std::mem::size_of::<BakeUniform>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let cmp_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ombres des lumières"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            compare: Some(wgpu::CompareFunction::LessEqual),
            ..Default::default()
        });
        let gobo_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("gobos"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let noise_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("bruit des rayons"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // Bruit 3D des rayons.
        let noise = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("bruit des rayons"),
            size: wgpu::Extent3d {
                width: NOISE_SIZE,
                height: NOISE_SIZE,
                depth_or_array_layers: NOISE_SIZE,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &noise,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &value_noise(NOISE_SIZE),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(NOISE_SIZE),
                rows_per_image: Some(NOISE_SIZE),
            },
            wgpu::Extent3d {
                width: NOISE_SIZE,
                height: NOISE_SIZE,
                depth_or_array_layers: NOISE_SIZE,
            },
        );
        let noise_view = noise.create_view(&Default::default());

        // Calcul des cartes d'ombre : rayons dans la grille de blocs.
        let bake_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("ombres : calcul"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(
                    2,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D3,
                ),
                tex_entry(
                    3,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D1,
                ),
                tex_entry(
                    4,
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::D2Array,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        // Volumétrique : la marche lit la scène (groupe 1) et les lumières (groupe 0 du
        // monde) ; la recomposition a son propre groupe.
        let vl_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumétrique"),
            entries: &[
                tex_entry(
                    0,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: true },
                    wgpu::TextureViewDimension::D3,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Cases éclairées : seulement là que la passe dessine.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // (v223) Image des rayons d'une image à l'autre (`VlFrame`).
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let comp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("volumétrique : recomposition"),
            entries: &[
                tex_entry(
                    0,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    1,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                ),
                // Cases éclairées : seulement là que la recomposition dessine.
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // (v223) Reprise : marche des lumières portées, historique, `VlFrame`.
                tex_entry(
                    3,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    4,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let def_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("éclairage différé"),
            entries: &[
                tex_entry(
                    0,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    2,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let interp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("éclairage différé : moyenne des voisins"),
            entries: &[
                tex_entry(
                    0,
                    wgpu::TextureSampleType::Depth,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    1,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    2,
                    wgpu::TextureSampleType::Float { filterable: false },
                    wgpu::TextureViewDimension::D2,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(
                    4,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        });
        let water_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumières sur l'eau"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(
                    5,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        });
        let water_interp_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("lumières sur l'eau : moyenne des voisins"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex_entry(
                    4,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
                tex_entry(
                    5,
                    wgpu::TextureSampleType::Uint,
                    wgpu::TextureViewDimension::D2,
                ),
            ],
        });
        let max_texture = device.limits().max_texture_dimension_2d;
        let mut g = Self {
            header,
            lights_buf,
            tiles_buf,
            rects_buf,
            rects: Vec::new(),
            rects_sent: Default::default(),
            bake_sent: Default::default(),
            atlas: None,
            atlas_size: 0,
            tile_size: 0,
            quality: u8::MAX,
            dense: false,
            wants_dense: false,
            dense_calm: 0,
            max_texture,
            cmp_sampler,
            gobo_view: Self::gobo_texture(device, queue, &[]),
            gobo_sampler,
            bake_bgl,
            bake_group: None,
            jobs_buf,
            bake_uniform,
            jobs: Vec::new(),
            homes: Vec::new(),
            bake_res: None,
            vl_bgl,
            comp_bgl,
            noise_view,
            noise_sampler,
            vl_targets: None,
            vl_frame_buf,
            vl_cur: None,
            vl_prev: None,
            vl_sig: 0,
            vl_sig_changed: true,
            vl_last: 0,
            vl_margin_lights: false,
            vl_was_valid: false,
            def_bgl,
            interp_bgl,
            def_targets: None,
            water_bgl,
            water_interp_bgl,
            water_groups: None,
            lights: Vec::new(),
            settings: DynSettings::default(),
            cache: ShadowCache::default(),
            bricks: HashMap::new(),
            vox_origin: None,
            panels: Vec::new(),
            frame: 0,
            stats: DynStats::default(),
            rebind: false,
            vl_active: false,
            vl_noise: true,
            any_soft: true,
            any_player_shadow: false,
            half_now: false,
            economy: false,
            half_trial: HalfTrial::default(),
            gpu_lights: Vec::new(),
            tiles: vec![0; TILE_WORDS],
            ent_atlas: None,
            ent_size: 0,
            tint_atlas: None,
            tint_size: 0,
            glass_bricks: Vec::new(),
            ent_jobs: Vec::new(),
            ent_casters: Vec::new(),
            ent_dirty: false,
        };
        g.placeholder_atlas(device);
        g.rebind = false;
        g
    }

    /// Petit atlas tant qu'aucune lumière ne demande d'ombre (pas de mémoire vidéo pour
    /// rien) : une seule case, jamais lue.
    fn placeholder_atlas(&mut self, device: &wgpu::Device) {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ombres des lumières (vide)"),
            size: wgpu::Extent3d {
                width: 16,
                height: 16,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ATLAS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.atlas = Some((tex, view));
        self.atlas_size = 16;
        self.tile_size = 16;
        self.quality = u8::MAX;
        self.ent_atlas = Some(ent_atlas(device, 16));
        self.ent_size = 16;
        self.tint_atlas = Some(tint_atlas(device, 8));
        self.tint_size = 8;
        self.ent_dirty = true;
        self.cache.reset(0);
        self.rebind = true;
    }

    /// Tableau des gobos (au moins une couche blanche).
    fn gobo_texture(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        images: &[GoboImage],
    ) -> wgpu::TextureView {
        let layers = images.len().clamp(1, MAX_GOBOS) as u32;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gobos"),
            size: wgpu::Extent3d {
                width: GOBO_SIZE,
                height: GOBO_SIZE,
                depth_or_array_layers: layers,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for layer in 0..layers {
            let data = match images.get(layer as usize) {
                Some(img) => resample_gobo(img),
                None => vec![255u8; (GOBO_SIZE * GOBO_SIZE) as usize],
            };
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(GOBO_SIZE),
                    rows_per_image: Some(GOBO_SIZE),
                },
                wgpu::Extent3d {
                    width: GOBO_SIZE,
                    height: GOBO_SIZE,
                    depth_or_array_layers: 1,
                },
            );
        }
        tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
    }

    pub fn set_gobos(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, images: &[GoboImage]) {
        self.gobo_view = Self::gobo_texture(device, queue, images);
        self.rebind = true;
    }

    /// Atlas des ombres à la qualité voulue (recréé s'il change : toutes les cartes sont à
    /// refaire).
    fn ensure_atlas(&mut self, device: &wgpu::Device, quality: u8, dense: bool) {
        let q = quality.min(SHADOW_QUALITY.len() as u8 - 1);
        if self.atlas.is_some() && self.quality == q && self.dense == dense {
            return;
        }
        let (size, tile) = SHADOW_QUALITY[q as usize];
        // Carte qui ne permet pas une si grande texture : moins de cases. (v378) Beaucoup de
        // lumières : plus de cases (`shadow_layout`).
        let (size, tile) = dense_layout(size, tile, dense, self.max_texture);
        self.dense = dense;
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("ombres des lumières"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: ATLAS_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&Default::default());
        self.atlas = Some((tex, view));
        self.atlas_size = size;
        self.tile_size = tile;
        self.quality = q;
        // (v220) L'atlas des joueurs : mêmes cases, en proportion (au plus `ENT_ATLAS_MAX`).
        let ent = size.min(ENT_ATLAS_MAX);
        self.ent_atlas = Some(ent_atlas(device, ent));
        self.ent_size = ent;
        // (v251) L'atlas des teintes : mêmes cases, en proportion.
        let tint = tint_side(size);
        self.tint_atlas = Some(tint_atlas(device, tint));
        self.tint_size = tint;
        self.ent_dirty = true;
        let per = (size / tile) as usize;
        self.cache.reset(per * per);
        self.rebind = true;
        log::info!(
            "ombres des lumières : qualité {} (atlas {size} px, {} cases de {tile} px, {} Mo ; joueurs {ent} px ; teintes {tint} px)",
            SHADOW_QUALITY_NAMES[q as usize],
            per * per,
            (size as u64 * size as u64 * 4 + ent as u64 * ent as u64 * 4 + tint as u64 * tint as u64 * 16)
                / (1024 * 1024)
        );
    }

    /// (v220) L'atlas des ombres des joueurs (pour sa passe : voir `Entities::draw_light_casters`)
    /// et la taille d'une de ses cases.
    pub(crate) fn ent_target(&self) -> Option<(&wgpu::TextureView, u32)> {
        let per = (self.atlas_size / self.tile_size.max(1)).max(1);
        self.ent_atlas
            .as_ref()
            .map(|(_, v)| (v, (self.ent_size / per).max(1)))
    }

    /// Liaisons 7 à 13 du groupe du monde, (v220) 23 et (v251) 24.
    pub fn bind_entries(&self) -> [wgpu::BindGroupEntry<'_>; 9] {
        let atlas = &self.atlas.as_ref().expect("atlas des ombres").1;
        let ent = &self.ent_atlas.as_ref().expect("atlas des joueurs").1;
        let tint = &self.tint_atlas.as_ref().expect("atlas des teintes").1;
        [
            wgpu::BindGroupEntry {
                binding: 7,
                resource: self.header.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: self.lights_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 9,
                resource: self.tiles_buf.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(atlas),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::Sampler(&self.cmp_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: wgpu::BindingResource::TextureView(&self.gobo_view),
            },
            wgpu::BindGroupEntry {
                binding: 13,
                resource: wgpu::BindingResource::Sampler(&self.gobo_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 23,
                resource: wgpu::BindingResource::TextureView(ent),
            },
            wgpu::BindGroupEntry {
                binding: 24,
                resource: wgpu::BindingResource::TextureView(tint),
            },
        ]
    }

    /// Lumières et réglages de la prochaine image. Renvoie vrai si quelque chose a changé
    /// depuis l'image précédente (lumière déplacée, réglée, ajoutée ou retirée).
    /// Les lumières de la prochaine image. Rend ce que cet envoi change à l'image
    /// (`LightChange`).
    pub fn set(&mut self, lights: &[DynLight], settings: &DynSettings) -> LightChange {
        let lights = &lights[..lights.len().min(MAX_DYN_LIGHTS)];
        let change = if self.settings != *settings {
            LightChange::All
        } else if self.lights.as_slice() == lights {
            return LightChange::None;
        } else {
            LightChange::Boxes(changed_light_boxes(&self.lights, lights))
        };
        self.lights.clear();
        self.lights.extend_from_slice(lights);
        self.settings = *settings;
        change
    }

    /// (v374) Les lumières dont une carte d'ombre est refaite à cette image (`jobs`, remplies
    /// par `prepare`) : la boîte de chacune (centre ± portée). Leur ombre change alors que
    /// rien d'autre ne bouge. (v419) Celle de ce que voit la carte (`light_box`) : le cône d'un
    /// projecteur jusqu'aux coins de sa carte carrée ; une face des six d'une lumière ponctuelle.
    pub fn baked_boxes(&self) -> impl Iterator<Item = (Vec3, Vec3)> + '_ {
        self.jobs.iter().map(|Bake { job: j, .. }| {
            let c = Vec3::new(j.pos_range[0], j.pos_range[1], j.pos_range[2]);
            let f = Vec3::new(j.fwd[0], j.fwd[1], j.fwd[2]);
            let corner = (j.fwd[3] * std::f32::consts::SQRT_2).atan();
            light_box(c, f, j.pos_range[3], Some(corner))
        })
    }

    /// Des lumières à dessiner cette image ?
    pub fn active(&self) -> bool {
        !self.lights.is_empty()
    }

    /// Une lumière demande-t-elle des ombres des blocs (il faut alors la grille de blocs) ?
    pub fn wants_voxels(&self) -> bool {
        // Les murs arrêtent toujours la lumière (cartes calculées dans la grille).
        !self.lights.is_empty()
    }

    /// (v488) Les écrans vidéo qui arrêtent la lumière (au plus `MAX_PANELS`, les premiers
    /// gardés). Changés (un écran posé, retiré, un autre plus proche) : les cartes des lumières
    /// qui touchent ceux d'avant ou ceux de maintenant sont à refaire. Vrai s'ils ont changé.
    pub fn set_panels(&mut self, panels: &[LightPanel]) -> bool {
        let panels = &panels[..panels.len().min(MAX_PANELS)];
        if self.panels == panels {
            return false;
        }
        let boxes: Vec<_> = self
            .panels
            .iter()
            .chain(panels)
            .map(LightPanel::bounds)
            .collect();
        self.cache.invalidate(&boxes);
        self.panels = panels.to_vec();
        true
    }

    /// Nouvelle grille de blocs (ses empreintes, `VoxelBricks`) : les cartes des lumières près
    /// des blocs qui ont changé sont à refaire.
    pub fn on_voxels(&mut self, bricks: VoxelBricks) {
        self.glass_bricks = bricks.glass;
        if self.cache.slots.is_empty() && !self.wants_voxels() {
            // Personne n'en a besoin : l'empreinte sera prise à la prochaine grille utile.
            self.bricks.clear();
            self.vox_origin = None;
            return;
        }
        let new = bricks.hashes;
        if self.bricks.is_empty() {
            self.cache.invalidate_all();
        } else {
            let (changed, entered) = changed_bricks(&self.bricks, &new);
            if !changed.is_empty() {
                self.cache.invalidate(&changed);
            }
            // (v496) Ce qui entre dans la grille complète les cartes qui ne l'ont jamais vu.
            if !entered.is_empty() {
                self.cache.entered(bricks.origin, self.vox_origin, &entered);
            }
        }
        self.vox_origin = Some(bricks.origin);
        self.bricks = new;
    }

    /// Prépare l'image : cartes d'ombre à calculer, lumières, tuiles, en-tête. Renvoie le
    /// nombre de cases à calculer.
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        view_proj: Mat4,
        eye: Vec3,
        boxes: &[crate::ShadowBox],
        casters: &[[f32; 3]],
        time: f32,
        voxels: Option<[i32; 3]>,
    ) -> u32 {
        self.frame += 1;
        let frame = self.frame;
        let st = self.settings;
        // Comme pour les torches du jeu, les murs arrêtent toujours la lumière : une carte
        // pour chaque lumière dès que la grille de blocs est là. Les réglages d'ombre ne
        // décident que de leur douceur (ombres douces, ou simple arrêt net, bien moins cher).
        let block_maps = voxels.is_some();
        if block_maps && !self.lights.is_empty() {
            // (v378) Plus de cartes à faire que la qualité n'a de cases : l'atlas aux 1024
            // cases, tant qu'il en faut plus de la moitié.
            let need: u32 = self
                .lights
                .iter()
                .filter(|l| !l.no_map)
                .map(|l| ShadowKey::of(l).tiles())
                .sum();
            let (size, tile) = shadow_layout(st.shadow_quality, false);
            let roomy = (size / tile.max(1)).pow(2);
            self.wants_dense = dense_wanted(self.wants_dense, &mut self.dense_calm, need, roomy);
            self.ensure_atlas(device, st.shadow_quality, self.wants_dense);
        }
        let block_maps = block_maps && self.quality != u8::MAX;
        // (v496) La grille des lumières de chaque lumière posée qui a une carte (`Home`) ;
        // `None` : la grille de la caméra.
        let mut home_of: Vec<Option<usize>> = vec![None; self.lights.len()];
        if block_maps {
            let mut known: Vec<([i32; 3], u64)> =
                self.homes.iter().map(|h| (h.origin, h.used)).collect();
            for (i, home) in home_of.iter_mut().enumerate() {
                let l = self.lights[i];
                if !l.no_map && l.owner == 0 {
                    let still = self
                        .cache
                        .slots
                        .get(&l.id)
                        .is_some_and(|s| s.still(l.pos, frame));
                    *home = self.home_for(device, &mut known, l.pos, frame, still);
                }
            }
        }
        // 1. Places dans l'atlas, dans l'ordre des lumières (les premières passent avant).
        let mut tiles_of: Vec<Option<u32>> = vec![None; self.lights.len()];
        let mut first = Vec::new();
        let mut again = Vec::new();
        let mut waiting = 0;
        if block_maps {
            if !st.shadow_cache {
                self.cache.invalidate_all();
            }
            for (i, l) in self.lights.iter().enumerate() {
                // (v443) Rien ne peut lui faire d'ombre : pas de carte (`DynLight::no_map`).
                if l.no_map {
                    continue;
                }
                match self.cache.request(l, frame) {
                    Some(s) => {
                        // (v496) Sa grille des lumières est prête et sa carte n'a pas été
                        // faite avec elle : à refaire à neuf, une fois, avec elle. Sa grille
                        // n'est plus là (reprise pour d'autres lumières) : sa carte reste, et
                        // redevient une carte de la grille de la caméra.
                        let ready = home_of[i]
                            .map(|h| &self.homes[h])
                            .filter(|h| h.ready)
                            .map(|h| h.origin);
                        if ready.is_some() && s.home != ready {
                            s.dirty = true;
                            s.grow = false;
                        } else if ready.is_none() && s.home.is_some() {
                            s.home = None;
                            s.windows.clear();
                        }
                        // (v247) Faite avec une grille qui voyait bien moins de la lumière que
                        // celle d'aujourd'hui : refaite (la lumière n'en traverse plus les
                        // blocs que la grille ne voyait pas).
                        // (v496) Complétée (`Slot::grow`), si elle est faite pour la lumière telle
                        // qu'elle est : ce qu'elle a déjà vu reste.
                        if s.baked
                            && !s.dirty
                            && l.owner == 0
                            && s.home.is_none()
                            && voxels.is_some_and(|o| grid_cover(o, l) > s.cover + REBAKE_GAIN)
                        {
                            s.dirty = true;
                            s.grow = s.current();
                        }
                        if !s.baked {
                            first.push(i);
                        } else if s.dirty {
                            again.push(i);
                        }
                    }
                    None => waiting += 1,
                }
            }
        }
        self.cache.sweep(frame, 120);
        // (v202, v217, v418) Avant tout le reste et sans limite : les lumières portées et
        // celles qui ont bougé depuis leur carte (`bake_lists`).
        let carried = bake_lists(&self.lights, &self.cache, &mut first, &mut again);
        // 2. Cases à calculer : premiers calculs d'abord (jusqu'à 4 fois le budget), puis les
        // cartes périmées dans la limite du budget (au moins une lumière par image).
        // (v378) Le budget compte en cases de la qualité : quatre cases deux fois plus
        // petites de côté pour une (autant de texels à calculer).
        let full_tile = shadow_layout(st.shadow_quality, false).1;
        let budget = st.bake_budget.max(1) as usize
            * ((full_tile / self.tile_size.max(1)).max(1) as usize).pow(2);
        self.jobs.clear();
        let per = (self.atlas_size / self.tile_size.max(1)).max(1);
        // (v223) Carte refaite d'une lumière posée qui a des rayons : ses ombres dans les rayons
        // changent, l'image des rayons d'avant ne vaut plus (voir `vl_sig_changed`).
        let mut rebaked_beam = false;
        for (list, limit) in [(&carried, usize::MAX), (&first, budget * 4), (&again, budget)] {
            let mut used = 0usize;
            for &i in list.iter() {
                let l = self.lights[i];
                let Some(s) = self.cache.slots.get_mut(&l.id) else {
                    continue;
                };
                // Carte à refaire, mais la grille ne voit pas toute la lumière (joueur loin) :
                // on garde celle d'avant (voir `keeps_old_map`), (v222) si elle a été faite
                // pour la lumière telle qu'elle est. Déplacée ou tournée, sa carte d'avant ne
                // vaut plus rien : son ombre ne suivait plus (un projecteur mis tout droit
                // vers le bas, loin de la caméra, gardait l'ombre de sa direction d'avant).
                // (v496) Avec sa grille des lumières si elle est prête : toujours à neuf, et
                // toujours faisable (elle ne dépend pas d'où est la caméra).
                let home = home_of[i].filter(|&h| self.homes[h].ready);
                // (v496) Une carte à compléter (`Slot::grow`) l'est toujours, avec la grille de
                // la caméra : elle ne perd rien.
                let grows = s.grow && s.current() && l.owner == 0;
                let fresh_home = home.filter(|_| !grows);
                if fresh_home.is_none() && !grows && keeps_old_map(s, &l, voxels) {
                    continue;
                }
                // (v496) Faite à neuf avec sa grille des lumières : complétée dans la foulée
                // par celle de la caméra, si elle voit de sa portée ce que l'autre ne voit pas
                // (sinon, à chaque bloc posé près d'elle, ses ombres lointaines s'éteindraient
                // une image). Pas pour une lumière qui a bougé depuis sa carte (une lyre qui
                // tourne la tête) : la sienne est refaite à chaque image, une seule fois.
                let moved = s.baked && !s.current();
                let also = !moved
                    && fresh_home.is_some_and(|h| {
                        voxels.is_some_and(|o| grid_adds(o, self.homes[h].origin, l.pos, l.range))
                    });
                let n = s.count as usize * if also { 2 } else { 1 };
                if used > 0 && used + n > limit {
                    if !s.baked {
                        waiting += 1;
                    }
                    continue;
                }
                if self.jobs.len() + n > MAX_JOBS {
                    break;
                }
                used += n;
                let p = Vec3::from(l.pos);
                let range = l.range.max(0.05);
                let inside = if l.inside_block { 1.0 } else { 0.0 };
                // (v251) Du verre à sa portée : sa carte de teinte aussi.
                let tinted = match fresh_home {
                    Some(h) => glass_near(&self.homes[h].glass, &l),
                    None => glass_near(&self.glass_bricks, &l),
                };
                // (Sa grille des lumières voit toujours la même chose : rien à gagner d'une
                // grille de la caméra mieux placée.)
                let cover = match (fresh_home, s.home) {
                    (Some(_), _) | (None, Some(_)) => 1.0,
                    (None, None) => voxels.map_or(0.0, |o| grid_cover(o, &l)),
                };
                // (v496) Une carte complétée garde sa carte de teinte d'avant quand la grille
                // d'aujourd'hui voit moins de sa lumière (une couleur ne s'ajoute pas comme une
                // distance : refaite, elle perdrait les verres sortis de la grille) ; toujours,
                // si elle a sa grille des lumières.
                let tint_now = tinted && (!grows || (s.home.is_none() && cover >= s.cover - 1e-3));
                // Les travaux : à neuf (avec sa grille des lumières ou celle de la caméra) ou
                // complétée ; puis, à neuf avec la sienne, complétée par celle de la caméra.
                let passes = [
                    Some((tint_now, grows, fresh_home.map_or(0, |h| h as u8 + 1))),
                    also.then_some((false, true, 0)),
                ];
                for (tinted, merge, grid) in passes.into_iter().flatten() {
                    let mut push = |tile: u32, (r, u, f): (Vec3, Vec3, Vec3), tan_half: f32| {
                        self.jobs.push(Bake {
                            tile,
                            job: BakeJob {
                                pos_range: [p.x, p.y, p.z, range],
                                fwd: [f.x, f.y, f.z, tan_half],
                                right: [r.x, r.y, r.z, inside],
                                up: [u.x, u.y, u.z, 0.0],
                            },
                            tinted,
                            merge,
                            grid,
                        });
                    };
                    if s.key.kind == 2 {
                        for f in 0..6 {
                            push(s.tile + f, face_basis(f), 1.0);
                        }
                    } else {
                        push(s.tile, spot_basis(unit_dir(l.dir)), s.key.tan_half);
                    }
                }
                s.baked = true;
                s.baked_key = Some(s.key);
                s.dirty = false;
                s.grow = false;
                // (v496) Complétée : ce qu'elle voyait de mieux, et sa teinte d'avant si elle
                // n'est pas refaite ; à neuf : ce que voit la grille d'aujourd'hui.
                s.cover = if grows { s.cover.max(cover) } else { cover };
                s.tinted = if grows { s.tinted || tint_now } else { tinted };
                match fresh_home {
                    Some(h) => {
                        s.home = Some(self.homes[h].origin);
                        s.windows.clear();
                        if also {
                            s.note_window(voxels, true);
                        }
                    }
                    // Complétée : sa grille des lumières, si elle en a une, reste la sienne.
                    None if grows => s.note_window(voxels, true),
                    None => {
                        s.home = None;
                        s.note_window(voxels, false);
                    }
                }
                rebaked_beam |= l.owner == 0 && l.beam > 0.0;
            }
        }
        // 3. Lumières pour le shader : case d'ombre seulement si la carte est prête (ou
        // calculée à cette image).
        let mut shadowed = 0;
        for (i, l) in self.lights.iter().enumerate() {
            if !block_maps {
                continue;
            }
            if let Some(s) = self.cache.slots.get(&l.id) {
                if s.baked && s.seen == frame {
                    tiles_of[i] = Some(s.tile);
                    shadowed += 1;
                }
            }
        }
        // (v220) 3 bis. Atlas des ombres des joueurs : pour chaque lumière qui a sa carte, les
        // joueurs à sa portée (toute une foule, au-delà des boîtes exactes), dessinés dans les
        // mêmes cases que sa carte des blocs (une, ou six pour un cube), avec le même repère.
        self.ent_jobs.clear();
        self.ent_casters.clear();
        let mut ent_of = vec![false; self.lights.len()];
        if st.shadows && st.entity_shadows && !casters.is_empty() {
            let per = (self.atlas_size / self.tile_size.max(1)).max(1);
            let et = (self.ent_size / per).max(1);
            for (i, l) in self.lights.iter().enumerate() {
                let (Some(tile), true) = (tiles_of[i], l.shadows) else {
                    continue;
                };
                let Some(slot) = self.cache.slots.get(&l.id) else {
                    continue;
                };
                let p = Vec3::from(l.pos);
                let reach = l.range.max(0.05) + 1.5;
                let start = self.ent_casters.len() as u32;
                for (k, f) in casters.iter().enumerate() {
                    if self.ent_casters.len() >= MAX_ENT_CASTERS {
                        break;
                    }
                    // (Le milieu du joueur, à 1,5 bloc près : sa taille.)
                    let mid = Vec3::from(*f) + Vec3::Y * 0.9;
                    if mid.distance_squared(p) < reach * reach {
                        self.ent_casters.push(k as u32);
                    }
                }
                let end = self.ent_casters.len() as u32;
                if end == start {
                    continue;
                }
                ent_of[i] = true;
                let range = l.range.max(0.05);
                let mut push = |t: u32, (r, u, f): (Vec3, Vec3, Vec3), tan_half: f32| {
                    let (row, col) = (t / per, t % per);
                    self.ent_jobs.push(EntJob {
                        rect: [col * et, row * et, et],
                        frame: EntFrame {
                            pos_range: [p.x, p.y, p.z, range],
                            right: [r.x, r.y, r.z, 0.0],
                            up: [u.x, u.y, u.z, 0.0],
                            fwd: [f.x, f.y, f.z, tan_half],
                        },
                        casters: start..end,
                    });
                };
                if slot.key.kind == 2 {
                    for f in 0..6 {
                        push(tile + f, face_basis(f), 1.0);
                    }
                } else {
                    push(tile, spot_basis(unit_dir(l.dir)), slot.key.tan_half);
                }
            }
        }
        let nboxes = boxes.len().min(MAX_BOXES);
        let box_shadows = st.shadows && st.entity_shadows && nboxes > 0;
        self.gpu_lights.clear();
        self.any_soft = false;
        self.any_player_shadow = false;
        let atlas_px = self.atlas_size.max(1) as f32;
        let tile_uv = self.tile_size as f32 / atlas_px;
        for (i, l) in self.lights.iter().enumerate() {
            let mask = if box_shadows && l.shadows {
                box_mask(l, &boxes[..nboxes])
            } else {
                0
            };
            // Case de la carte d'ombre (même calcul que `dl_tile_rect`).
            let rect = tiles_of[i].map_or([0.0; 3], |t| {
                let (row, col) = (t / per, t % per);
                [col as f32 * tile_uv, row as f32 * tile_uv, tile_uv]
            });
            let sphere = boxes_sphere(&boxes[..nboxes], mask);
            // Ombres douces des blocs : réglage général, ombres des blocs, et celles de la
            // lumière ; sinon arrêt net par les murs.
            let soft = soft_blocks(&st, l);
            // (Une lumière sans carte prête n'a pas d'ombre des blocs, douce ou non.)
            self.any_soft |= soft && tiles_of[i].is_some();
            self.any_player_shadow |= mask != 0 || ent_of[i];
            let tinted = self.cache.slots.get(&l.id).is_some_and(|s| s.tinted);
            // (v378) Une lumière du jeu sans sa carte (pas encore calculée) : éteinte.
            let unlit = DynLight {
                intensity: 0.0,
                beam: 0.0,
                ..*l
            };
            let l = if waits_for_map(l, block_maps, tiles_of[i]) {
                &unlit
            } else {
                l
            };
            self.gpu_lights.push(pack_light(
                l,
                tiles_of[i],
                mask,
                rect,
                sphere,
                soft,
                ent_of[i],
                tinted,
            ));
        }
        bin_tiles(&self.lights, view_proj, eye, &mut self.tiles);
        lit_rects(&self.tiles, &mut self.rects);
        // (v426) Au journal (bilans de 10 s) : les lumières, leurs cartes et ce qui est refait à
        // chaque image, pour savoir d'où vient le temps des passes des lumières.
        crate::perf::gauge("lumières dynamiques", self.lights.len() as f32);
        crate::perf::gauge("lumières dynamiques avec carte d'ombre", shadowed as f32);
        crate::perf::gauge("cases d'ombre refaites par image", self.jobs.len() as f32);
        // (v496) Dont celles des cartes complétées parce que la grille de blocs a suivi la
        // caméra (`Slot::grow`) : nulles une fois que les cartes ont tout vu.
        crate::perf::gauge(
            "cases d'ombre complétées par image",
            self.jobs.iter().filter(|j| j.merge).count() as f32,
        );
        crate::perf::gauge(
            "cases de teinte refaites par image",
            self.jobs.iter().filter(|j| j.tinted).count() as f32,
        );
        crate::perf::gauge("cases des ombres des joueurs par image", self.ent_jobs.len() as f32);
        crate::perf::gauge("rectangles éclairés de l'écran", self.rects.len() as f32);
        // (v496) Lumières par tuile éclairée de l'écran, en moyenne : ce que chaque pixel d'une
        // tuile parcourt dans les passes des lumières et des rayons (`bin_tiles`).
        {
            let n = (TILES_X * TILES_Y * WORDS) as usize;
            let (mut lit, mut bits) = (0u32, 0u32);
            for t in self.tiles[..n.min(self.tiles.len())].chunks(WORDS as usize) {
                let b: u32 = t.iter().map(|w| w.count_ones()).sum();
                lit += u32::from(b > 0);
                bits += b;
            }
            crate::perf::gauge(
                "lumières par tuile éclairée",
                bits as f32 / lit.max(1) as f32,
            );
            crate::perf::gauge("tuiles éclairées de l'écran", lit as f32);
        }
        // (v223) Rayons repris d'une image à l'autre : la caméra de cette image, et l'empreinte
        // des lumières posées à rayons (une lumière ajoutée, retirée, déplacée, changée, ou dont
        // la carte d'ombre est refaite : l'image d'avant ne vaut plus, elle est oubliée).
        self.vl_cur = Some((crate::eye_relative(view_proj), eye));
        let mut sig = std::collections::hash_map::DefaultHasher::new();
        for (l, g) in self.lights.iter().zip(&self.gpu_lights) {
            if l.owner == 0 && l.beam > 0.0 {
                // (Sans les joueurs qui lui font de l'ombre : les rayons ne les voient pas.)
                let mut g = *g;
                g.boxes = [0; 4];
                g.box_sphere = [0.0; 4];
                std::hash::Hash::hash(bytemuck::bytes_of(&g), &mut sig);
            }
        }
        let sig = std::hash::Hasher::finish(&sig);
        self.vl_sig_changed = sig != self.vl_sig || rebaked_beam;
        self.vl_sig = sig;
        let m = (TILES_X * TILES_Y * WORDS) as usize;
        self.vl_margin_lights = self.tiles[m..m + WORDS as usize].iter().any(|w| *w != 0);
        // 4. En-tête.
        let vl_on = st.volumetric
            && st.vl_intensity > 0.0
            && self
                .lights
                .iter()
                .any(|l| l.beam > 0.0 && l.intensity > 0.0);
        let mut flags = 0;
        // Les rayons s'arrêtent aussi aux murs (tous les `vl_shadow_stride` pas).
        if block_maps || st.vl_shadows {
            flags |= F_VL_SHADOWS;
        }
        if st.vl_noise {
            flags |= F_VL_NOISE;
        }
        self.vl_noise = st.vl_noise;
        if st.vl_dither_temporal {
            flags |= F_DITHER;
        }
        if block_maps || st.shadows {
            flags |= F_SHADOWS;
        }
        if st.toon {
            flags |= F_TOON;
        }
        if st.specular > 0.0 {
            flags |= F_SPECULAR;
        }
        if vl_on {
            flags |= F_VOLUMETRIC;
        }
        if box_shadows {
            flags |= F_BOX_SHADOWS;
        }
        if self.economy {
            flags |= F_ECONOMY;
        }
        if self.lights.iter().any(|l| l.wait_for_map) {
            flags |= F_GAME_LIGHTS;
        }
        // (v496) Du verre autour : les rayons vus à travers lui en prennent la couleur.
        if !self.glass_bricks.is_empty() {
            flags |= F_GLASS_AROUND;
        }
        // (v496) Le cran d'économie de l'image (`dl_eco`).
        flags |= u32::from(st.economy.min(15)) << F_ECO_SHIFT;
        // Demi-résolution : seulement quand elle est plus rapide que le calcul exact ici.
        if !st.half_lighting {
            self.half_trial = HalfTrial::default();
        } else if !self.rects.is_empty() && !self.gpu_lights.is_empty() {
            self.half_trial.tick();
        }
        self.half_now = st.half_lighting && self.half_trial.mode();
        if self.half_now {
            flags |= F_HALF_LIGHT;
        }
        let mut box_x = [[0.0; 4]; MAX_BOXES];
        let mut box_y = [[0.0; 4]; MAX_BOXES];
        let mut box_z = [[0.0; 4]; MAX_BOXES];
        let mut box_s = [[0.0; 4]; MAX_BOXES];
        for (k, b) in boxes.iter().take(nboxes).enumerate() {
            [box_x[k], box_y[k], box_z[k]] = b.to_unit;
            box_s[k] = box_bound(b);
        }
        // Vitesses arrondies au quart : le bruit reprend sa place quand le temps repart à 0
        // (toutes les heures).
        let q4 = |v: f32| (v * 4.0).round() / 4.0;
        let [panel_c, panel_r, panel_u] = panel_rows(&self.panels);
        let (glass_lo, glass_hi) = glass_box(&self.glass_bricks);
        let header = GpuHeader {
            counts: [self.gpu_lights.len() as u32, TILES_X, TILES_Y, WORDS],
            vl_a: [
                st.vl_intensity,
                st.vl_max_dist.max(1.0),
                st.vl_tip_boost.max(0.0),
                st.vl_tip_radius.max(0.01),
            ],
            vl_b: [
                st.vl_noise_amount.clamp(0.0, 1.0),
                st.vl_noise_scale.max(0.05),
                q4(st.vl_noise_speed),
                time % 3600.0,
            ],
            vl_c: [
                st.vl_steps.clamp(1, 96),
                st.vl_shadow_stride.clamp(1, 8),
                st.vl_noise_stride.clamp(1, 8),
                flags,
            ],
            sh: [
                st.softness.max(0.0),
                self.atlas_size as f32,
                self.tile_size as f32,
                per as f32,
            ],
            surf: [
                st.intensity.max(0.0),
                st.specular.max(0.0),
                st.toon_bands.clamp(1, 16) as f32,
                st.toon_smooth.clamp(0.0, 1.0),
            ],
            misc: [
                (frame % 1024) as f32,
                q4(st.vl_noise_morph),
                nboxes as f32,
                st.vl_scale.clamp(2, 4) as f32,
            ],
            box_x,
            box_y,
            box_z,
            box_s,
            panel_c,
            panel_r,
            panel_u,
            glass_lo,
            glass_hi,
            near: [
                crate::lissage::near_radius(usize::from(st.economy)),
                crate::lissage::NEAR_BAND,
                0.0,
                0.0,
            ],
        };
        queue.write_buffer(&self.header, 0, bytemuck::bytes_of(&header));
        if !self.gpu_lights.is_empty() {
            queue.write_buffer(&self.lights_buf, 0, bytemuck::cast_slice(&self.gpu_lights));
            queue.write_buffer(&self.tiles_buf, 0, bytemuck::cast_slice(&self.tiles));
        }
        if !self.rects.is_empty() {
            self.rects_sent
                .write(queue, &self.rects_buf, 0, bytemuck::cast_slice(&self.rects));
        }
        // 5. Travaux du calcul des ombres.
        if !self.jobs.is_empty() {
            let jobs: Vec<BakeJob> = self.jobs.iter().map(|j| j.job).collect();
            queue.write_buffer(&self.jobs_buf, 0, bytemuck::cast_slice(&jobs));
            let o = voxels.unwrap_or_default();
            self.bake_sent.write(
                queue,
                &self.bake_uniform,
                0,
                bytemuck::bytes_of(&BakeUniform {
                    origin: [o[0], o[1], o[2], 0],
                    panel_c,
                    panel_r,
                    panel_u,
                }),
            );
            // (v496) Et celui de chaque grille des lumières qui sert à cette image.
            for (k, h) in self.homes.iter().enumerate() {
                if self.jobs.iter().any(|j| usize::from(j.grid) == k + 1) {
                    let o = h.origin;
                    queue.write_buffer(
                        &h.uniform,
                        0,
                        bytemuck::bytes_of(&BakeUniform {
                            origin: [o[0], o[1], o[2], 0],
                            panel_c,
                            panel_r,
                            panel_u,
                        }),
                    );
                }
            }
        }
        self.vl_active = vl_on && !self.gpu_lights.is_empty();
        self.stats = DynStats {
            lights: self.lights.len(),
            shadowed,
            waiting,
            tiles_used: self.cache.used.iter().filter(|u| **u).count(),
            tiles_total: self.cache.used.len(),
            baked: self.jobs.len(),
            volumetric: self.vl_active,
            // Rempli par le moteur de rendu (compilation de leurs shaders).
            state: DynState::Off,
        };
        self.jobs.len() as u32
    }

    /// Groupe du calcul des ombres (grille de blocs, palette, textures des blocs).
    pub fn bind_bake(
        &mut self,
        device: &wgpu::Device,
        voxels: &crate::rt::Voxels,
        blocks: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) {
        self.bake_group = Some(self.bake_group_for(
            device,
            &self.bake_uniform,
            &voxels.view,
            &voxels.palette_view,
            blocks,
            sampler,
        ));
        // (v496) Les grilles des lumières : les mêmes palette et textures de blocs.
        self.bake_res = Some((voxels.palette_view.clone(), blocks.clone(), sampler.clone()));
        for k in 0..self.homes.len() {
            let view = self.homes[k].texture.create_view(&Default::default());
            let group = self.bake_group_for(
                device,
                &self.homes[k].uniform,
                &view,
                &voxels.palette_view,
                blocks,
                sampler,
            );
            self.homes[k].group = group;
        }
    }

    /// Le groupe du calcul des ombres pour une grille de blocs (`voxels`) et son uniforme.
    fn bake_group_for(
        &self,
        device: &wgpu::Device,
        uniform: &wgpu::Buffer,
        voxels: &wgpu::TextureView,
        palette: &wgpu::TextureView,
        blocks: &wgpu::TextureView,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("ombres : calcul"),
            layout: &self.bake_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: self.jobs_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(voxels),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(palette),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(blocks),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// (v496) La grille des lumières d'une lumière posée en `pos` (son rang dans `homes`) :
    /// celle qui la tient ; pour une lumière qui tient en place (`still`), une nouvelle, ou une
    /// qui ne sert plus, reprise (`pick_home`) ; `None` : la grille de la caméra. `known` : le
    /// coin et le dernier usage de chacune, tenus à jour ici.
    fn home_for(
        &mut self,
        device: &wgpu::Device,
        known: &mut Vec<([i32; 3], u64)>,
        pos: [f32; 3],
        frame: u64,
        still: bool,
    ) -> Option<usize> {
        let k = match pick_home(known, pos, frame, still) {
            Ok(k) => k?,
            Err(reuse) => {
                let origin = home_origin(pos);
                match reuse {
                    Some(k) => {
                        // Reprise : son contenu n'est plus le bon tant que le jeu ne l'a pas
                        // refaite (les cartes faites avec l'ancienne restent, voir `prepare`).
                        let h = &mut self.homes[k];
                        h.origin = origin;
                        h.bricks.clear();
                        h.glass.clear();
                        h.cells = None;
                        (h.ready, h.asked, h.stale) = (false, false, false);
                        k
                    }
                    None => {
                        let (palette, blocks, sampler) = self.bake_res.clone()?;
                        let texture =
                            crate::rt::grid_texture(device, "ombres : grille des lumières");
                        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("ombres : grille des lumières"),
                            size: std::mem::size_of::<BakeUniform>() as u64,
                            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                            mapped_at_creation: false,
                        });
                        let view = texture.create_view(&Default::default());
                        let group = self
                            .bake_group_for(device, &uniform, &view, &palette, &blocks, &sampler);
                        self.homes.push(Home {
                            origin,
                            texture,
                            uniform,
                            group,
                            bricks: HashMap::new(),
                            glass: Vec::new(),
                            cells: None,
                            ready: false,
                            asked: false,
                            stale: false,
                            checked: std::time::Instant::now(),
                            used: frame,
                        });
                        known.push((origin, frame));
                        self.homes.len() - 1
                    }
                }
            }
        };
        self.homes[k].used = frame;
        known[k] = (self.homes[k].origin, frame);
        Some(k)
    }

    /// (v496) La grille des lumières que le jeu doit faire maintenant (son coin) : une qui sert
    /// et n'a pas encore son contenu ; sinon une dont des blocs ont peut-être changé
    /// (`homes_stale_in`), ou pas revue depuis `HOME_CHECK_S`. Une à la fois ; elle revient par
    /// `on_home_grid`. Avec son contenu d'avant, s'il y en a un : le jeu le garde là où le
    /// monde n'est pas chargé (de loin, une grille refaite perdrait les blocs des morceaux
    /// partis, et les cartes seraient refaites pour rien, à l'aller puis au retour).
    pub fn wanted_home(&mut self) -> Option<WantedGrid> {
        if self
            .homes
            .iter()
            .any(|h| h.asked && h.checked.elapsed().as_secs_f32() < HOME_ASK_S)
        {
            return None;
        }
        let frame = self.frame;
        let due = |h: &Home| {
            let t = h.checked.elapsed().as_secs_f32();
            !h.ready || (h.stale && t >= HOME_REFRESH_S) || t >= HOME_CHECK_S
        };
        let h = self
            .homes
            .iter_mut()
            .filter(|h| h.used + 120 >= frame && due(h))
            .min_by_key(|h| h.ready)?;
        h.asked = true;
        h.checked = std::time::Instant::now();
        Some((h.origin, h.cells.clone()))
    }

    /// (v496) On quitte un monde : ses grilles des lumières ne valent plus rien (les cartes
    /// faites avec elles redeviennent des cartes de la grille de la caméra, voir `prepare`).
    pub fn forget_homes(&mut self) {
        self.homes.clear();
    }

    /// (v496) Le maillage d'un morceau du monde a été refait, posé ou retiré dans cette boîte
    /// (x et z, monde ; `hi` exclu) : des blocs y ont peut-être changé, les grilles des
    /// lumières qui la touchent sont à revoir.
    pub fn homes_stale_in(&mut self, lo: [i32; 2], hi: [i32; 2]) {
        use crate::rt::VOX;
        for h in &mut self.homes {
            let (x, z) = (h.origin[0], h.origin[2]);
            if lo[0] < x + VOX[0] as i32 && hi[0] > x && lo[1] < z + VOX[2] as i32 && hi[1] > z {
                h.stale = true;
            }
        }
    }

    /// (v496) La grille des lumières de coin `origin` faite par le jeu (`ids` et ses
    /// empreintes, comme celle de la caméra). Envoyée à la carte seulement si son contenu a
    /// changé ; les cartes faites avec elle ne sont refaites que près des blocs changés.
    pub fn on_home_grid(
        &mut self,
        queue: &wgpu::Queue,
        origin: [i32; 3],
        ids: Vec<u16>,
        bricks: VoxelBricks,
    ) {
        let Some(h) = self.homes.iter_mut().find(|h| h.origin == origin) else {
            return;
        };
        (h.asked, h.stale) = (false, false);
        h.checked = std::time::Instant::now();
        let (changed, entered) = changed_bricks(&h.bricks, &bricks.hashes);
        if h.ready && changed.is_empty() && entered.is_empty() {
            return;
        }
        if !crate::rt::write_grid(queue, &h.texture, &ids) {
            return;
        }
        let was_ready = h.ready;
        h.bricks = bricks.hashes;
        h.glass = bricks.glass;
        h.cells = Some(std::sync::Arc::new(ids));
        h.ready = true;
        if was_ready {
            self.cache.invalidate_home(origin, &changed);
        }
    }

    /// Calcule les cases d'ombre préparées par `prepare` (`pipeline` : voir `light_pipes`),
    /// puis (v251) les cartes de teinte des lumières près du verre (`tint`). (v496) `merge` :
    /// le même calcul, écrit seulement là où il trouve un bloqueur plus proche que celui de la
    /// carte d'avant (les cartes à compléter, `Slot::grow`).
    pub fn encode_bake(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        merge: &wgpu::RenderPipeline,
        tint: &wgpu::RenderPipeline,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) {
        let (Some(group), Some((_, atlas))) = (&self.bake_group, &self.atlas) else {
            return;
        };
        if self.jobs.is_empty() {
            return;
        }
        // (v496) Le groupe de chaque grille de blocs : celle de la caméra, puis celles des
        // lumières (`Bake::grid`).
        let group_of = |grid: u8| match grid {
            0 => Some(group),
            k => self.homes.get(usize::from(k) - 1).map(|h| &h.group),
        };
        let grids = 1 + self.homes.len() as u8;
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ombres des lumières"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: atlas,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timer.and_then(|t| t.pass(crate::gpu_timer::BAKE)),
            occlusion_query_set: None,
        });
        let per = (self.atlas_size / self.tile_size.max(1)).max(1);
        let t = self.tile_size;
        // Les cartes refaites à neuf, puis (v496) celles à compléter ; grille par grille.
        for (pipe, merged) in [(pipeline, false), (merge, true)] {
            if !self.jobs.iter().any(|j| j.merge == merged) {
                continue;
            }
            pass.set_pipeline(pipe);
            for grid in 0..grids {
                let Some(g) = group_of(grid) else { continue };
                if !self
                    .jobs
                    .iter()
                    .any(|j| j.merge == merged && j.grid == grid)
                {
                    continue;
                }
                pass.set_bind_group(0, g, &[]);
                for (k, j) in self.jobs.iter().enumerate() {
                    if j.merge != merged || j.grid != grid {
                        continue;
                    }
                    let (x, y) = ((j.tile % per) * t, (j.tile / per) * t);
                    pass.set_viewport(x as f32, y as f32, t as f32, t as f32, 0.0, 1.0);
                    pass.set_scissor_rect(x, y, t, t);
                    pass.draw(0..3, k as u32..k as u32 + 1);
                }
            }
        }
        drop(pass);
        // (v251) Teintes : les mêmes cases dans l'atlas des teintes (plus petit en proportion).
        let Some((_, tint_view)) = &self.tint_atlas else {
            return;
        };
        if !self.jobs.iter().any(|j| j.tinted) {
            return;
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("teinte des lumières par le verre"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: tint_view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timer.and_then(|t| t.pass(crate::gpu_timer::TINT)),
            occlusion_query_set: None,
        });
        pass.set_pipeline(tint);
        let tt = (self.tint_size / per).max(1);
        for grid in 0..grids {
            let Some(g) = group_of(grid) else { continue };
            if !self.jobs.iter().any(|j| j.tinted && j.grid == grid) {
                continue;
            }
            pass.set_bind_group(0, g, &[]);
            for (k, j) in self.jobs.iter().enumerate() {
                if !j.tinted || j.grid != grid {
                    continue;
                }
                let (x, y) = ((j.tile % per) * tt, (j.tile / per) * tt);
                pass.set_viewport(x as f32, y as f32, tt as f32, tt as f32, 0.0, 1.0);
                pass.set_scissor_rect(x, y, tt, tt);
                pass.draw(0..3, k as u32..k as u32 + 1);
            }
        }
    }

    /// (v448) Une lumière de cette image peut-elle éclairer quelque chose dans une de ces
    /// boîtes (coins bas et haut, repère du monde) ? Voir `lights_reach`.
    pub fn reaches_any(&self, boxes: &[(Vec3, Vec3)]) -> bool {
        lights_reach(&self.lights, boxes)
    }

    /// Lumière volumétrique à ajouter à cette image ?
    pub fn volumetric_active(&self) -> bool {
        self.vl_active
    }

    /// Temps GPU de l'éclairage différé d'une image passée (ms ; v202 : opaque et eau) : pour
    /// l'essai de la demi-résolution.
    pub fn note_light_gpu(&mut self, ms: f32) {
        self.half_trial.note(ms);
    }

    /// Des cartes d'ombre à calculer à cette image ?
    pub fn bake_pending(&self) -> bool {
        !self.jobs.is_empty() && self.bake_group.is_some() && self.atlas.is_some()
    }

    /// (v199) Lumières sur la face translucide de chaque pixel (eau, verre, glace), après la
    /// passe des translucides : `water` est ce qu'elle a laissé (images du TAA de génération
    /// `generation`), ajouté à `color` dans les cases éclairées, comme `encode_deferred` (un
    /// pixel sur quatre, puis la moyenne des voisins ou le calcul exact, dans ses images à
    /// elle, libres une fois l'opaque éclairé). `timestamps` : début et fin des deux passes.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_water(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        world_group: &wgpu::BindGroup,
        water: &wgpu::TextureView,
        generation: u64,
        color: &wgpu::TextureView,
        pipes: &DeferredPipes,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) {
        if self.rects.is_empty() || self.gpu_lights.is_empty() {
            return;
        }
        // Images de l'éclairage de l'opaque (même génération : refaites avant, cette image).
        let Some(t) = self
            .def_targets
            .as_ref()
            .filter(|t| t.generation == generation)
        else {
            return;
        };
        if self
            .water_groups
            .as_ref()
            .is_none_or(|g| g.generation != generation)
        {
            let rects = wgpu::BindGroupEntry {
                binding: 3,
                resource: self.rects_buf.as_entire_binding(),
            };
            let face = wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(water),
            };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lumières sur l'eau"),
                layout: &self.water_bgl,
                entries: &[rects.clone(), face.clone()],
            });
            let interp = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("lumières sur l'eau : moyenne des voisins"),
                layout: &self.water_interp_bgl,
                entries: &[
                    rects,
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&t.half_view),
                    },
                    face,
                ],
            });
            self.water_groups = Some(WaterGroups {
                generation,
                group,
                interp,
            });
        }
        let Some(g) = &self.water_groups else {
            return;
        };
        let soft = self.any_soft;
        // (v202) Mesure demandée seulement quand les passes ont lieu (sinon l'ancienne mesure,
        // restée dans les requêtes, était relue à chaque image).
        let timestamps = timer.and_then(|t| t.pass(crate::gpu_timer::WATER));
        // Début dans la première passe, fin dans la seconde (une seule mesure pour les deux).
        let (ts_half, ts_main) = match timestamps {
            Some(ts) if self.half_now => (
                Some(wgpu::RenderPassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: ts.beginning_of_pass_write_index,
                    end_of_pass_write_index: None,
                }),
                Some(wgpu::RenderPassTimestampWrites {
                    query_set: ts.query_set,
                    beginning_of_pass_write_index: None,
                    end_of_pass_write_index: ts.end_of_pass_write_index,
                }),
            ),
            ts => (None, ts),
        };
        // 1. Un pixel sur quatre.
        if self.half_now {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumières sur l'eau : un pixel sur quatre"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.half_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ts_half,
                occlusion_query_set: None,
            });
            pass.set_pipeline(if soft {
                &pipes.water_half
            } else {
                &pipes.water_half_hard
            });
            pass.set_bind_group(0, world_group, &[]);
            pass.set_bind_group(1, &g.group, &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
        }
        // 2. La moyenne des voisins là où elle suffit (pochoir à 1), le calcul exact ailleurs.
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumières sur l'eau"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.stencil_view,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: ts_main,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, world_group, &[]);
        if self.half_now {
            pass.set_stencil_reference(1);
            pass.set_pipeline(&pipes.water_interp);
            pass.set_bind_group(1, &g.interp, &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
        }
        pass.set_stencil_reference(0);
        pass.set_pipeline(if soft {
            &pipes.water
        } else {
            &pipes.water_hard
        });
        pass.set_bind_group(1, &g.group, &[]);
        pass.draw(0..6, 0..self.rects.len() as u32);
    }

    /// Éclairage différé : ajoute la lumière des lumières dynamiques à `color` (image du
    /// monde opaque), d'après la profondeur de cette image et ce que les opaques ont laissé
    /// (`gbuf` : albédo, surface). `generation` change quand ces images sont recréées ;
    /// `size` : leur taille. Deux passes (voir `dyn_deferred.wgsl`) : la lumière d'un pixel
    /// sur quatre, puis la moyenne des voisins là où elle vaut le calcul exact, et le calcul
    /// exact ailleurs. `timestamps` : temps GPU de la première, puis de la seconde.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_deferred(
        &mut self,
        device: &wgpu::Device,
        encoder: &mut wgpu::CommandEncoder,
        world_group: &wgpu::BindGroup,
        depths: &[wgpu::TextureView; 2],
        depth_index: usize,
        gbuf: &[wgpu::TextureView; 2],
        generation: u64,
        size: (u32, u32),
        color: &wgpu::TextureView,
        motion: &wgpu::TextureView,
        pipes: &DeferredPipes,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) {
        if self
            .def_targets
            .as_ref()
            .is_none_or(|t| t.generation != generation)
        {
            let texture = |label: &str, size: (u32, u32), format, usage| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: size.0.max(1),
                            height: size.1.max(1),
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format,
                        usage,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            let half_view = texture(
                "éclairage différé : un pixel sur quatre",
                (size.0.div_ceil(2), size.1.div_ceil(2)),
                HALF_LIGHT_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            );
            let stencil_view = texture(
                "éclairage différé : pochoir",
                size,
                LIGHT_STENCIL_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            );
            let entries = |i: usize| {
                [
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&depths[i]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&gbuf[0]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&gbuf[1]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: self.rects_buf.as_entire_binding(),
                    },
                ]
            };
            let groups = std::array::from_fn(|i| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("éclairage différé"),
                    layout: &self.def_bgl,
                    entries: &entries(i),
                })
            });
            let interp_groups = std::array::from_fn(|i| {
                let [e0, e1, e2, e3] = entries(i);
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("éclairage différé : moyenne des voisins"),
                    layout: &self.interp_bgl,
                    entries: &[
                        e0,
                        e1,
                        e2,
                        e3,
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&half_view),
                        },
                    ],
                })
            });
            self.def_targets = Some(DeferredTargets {
                generation,
                groups,
                half_view,
                stencil_view,
                interp_groups,
            });
        }
        let Some(t) = &self.def_targets else {
            return;
        };
        let soft = self.any_soft;
        // (v202) Chaque mesure demandée seulement si sa passe a lieu : en calcul exact, la
        // dernière mesure d'« un pixel sur quatre », restée dans les requêtes, était relue à
        // chaque image (et comptée dans l'essai de la demi-résolution).
        let ts = |pass: u32| timer.and_then(|t| t.pass(pass));
        // 1. Un pixel sur quatre (rien d'autre n'est écrit : 0, aucune lumière calculée).
        if self.half_now {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumières : un pixel sur quatre"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.half_view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ts(crate::gpu_timer::LIGHTS_HALF),
                occlusion_query_set: None,
            });
            pass.set_pipeline(if soft { &pipes.half } else { &pipes.half_hard });
            pass.set_bind_group(0, world_group, &[]);
            pass.set_bind_group(1, &t.groups[depth_index], &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
        }
        // 2. La moyenne des voisins là où elle suffit (pochoir à 1), le calcul exact ailleurs.
        // (v426) Calcul exact partout (demi-résolution décochée) et des ombres de joueurs : le
        // mouvement de ces ombres dans la même passe (`fs_deferred_moving`), plus de passe à part.
        let moving = self.any_player_shadow && !self.half_now;
        fn attach(view: &wgpu::TextureView) -> Option<wgpu::RenderPassColorAttachment<'_>> {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })
        }
        let both = [attach(color), attach(motion)];
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumières (éclairage différé)"),
            color_attachments: if moving { &both[..] } else { &both[..1] },
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &t.stencil_view,
                depth_ops: None,
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Discard,
                }),
            }),
            timestamp_writes: ts(crate::gpu_timer::LIGHTS),
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, world_group, &[]);
        if self.half_now {
            pass.set_stencil_reference(1);
            pass.set_pipeline(&pipes.interp);
            pass.set_bind_group(1, &t.interp_groups[depth_index], &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
        }
        pass.set_stencil_reference(0);
        pass.set_pipeline(match (soft, moving) {
            (true, false) => &pipes.exact,
            (false, false) => &pipes.exact_hard,
            (true, true) => &pipes.exact_moving,
            (false, true) => &pipes.exact_hard_moving,
        });
        pass.set_bind_group(1, &t.groups[depth_index], &[]);
        pass.draw(0..6, 0..self.rects.len() as u32);
        drop(pass);
        // (v220) 3. Ombres des joueurs : un peu de mouvement là où elles tombent (voir
        // `fs_shadow_motion`), seulement si une lumière en a. (v426) Dans la passe d'avant
        // quand le calcul exact a fait tout l'écran.
        if self.any_player_shadow && !moving {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("ombres des joueurs : mouvement"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: motion,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: ts(crate::gpu_timer::SHADOW_MOTION),
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipes.motion);
            pass.set_bind_group(0, world_group, &[]);
            pass.set_bind_group(1, &t.groups[depth_index], &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
        }
    }

    /// Nombre de rectangles de cases éclairées à l'écran (0 : aucune lumière en vue, les
    /// passes des lumières n'ont rien à faire).
    pub fn lit_rects(&self) -> usize {
        self.rects.len()
    }

    /// Passe volumétrique (demi-résolution) puis recomposition dans `color` (image du monde).
    /// `depths` : les deux profondeurs du TAA (celle de cette image : `depth_index`) ;
    /// `generation` change quand elles sont recréées.
    #[allow(clippy::too_many_arguments)]
    pub fn encode_volumetric(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        world_group: &wgpu::BindGroup,
        depths: &[wgpu::TextureView; 2],
        depth_index: usize,
        generation: u64,
        size: (u32, u32),
        color: &wgpu::TextureView,
        pipes: &VlPipes,
        timer: Option<&crate::gpu_timer::GpuTimer>,
    ) {
        if !self.volumetric_active() {
            return;
        }
        // (v202) Mesures demandées seulement quand leurs passes ont lieu (voir
        // `encode_deferred`).
        let ts = |pass: u32| timer.and_then(|t| t.pass(pass));
        let k = self.settings.vl_scale.clamp(2, 4);
        let on = (size.0.div_ceil(k), size.1.div_ceil(k));
        let margin = vl_margin(on);
        let ext = (on.0 + 2 * margin.0, on.1 + 2 * margin.1);
        let key = (on.0, on.1, generation);
        let fresh_targets = self.vl_targets.as_ref().is_none_or(|t| t.key != key);
        if fresh_targets {
            let image = |label: &str| {
                device
                    .create_texture(&wgpu::TextureDescriptor {
                        label: Some(label),
                        size: wgpu::Extent3d {
                            width: ext.0.max(1),
                            height: ext.1.max(1),
                            depth_or_array_layers: 1,
                        },
                        mip_level_count: 1,
                        sample_count: 1,
                        dimension: wgpu::TextureDimension::D2,
                        format: VL_FORMAT,
                        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                            | wgpu::TextureUsages::TEXTURE_BINDING,
                        view_formats: &[],
                    })
                    .create_view(&Default::default())
            };
            let fixed_view = image("volumétrique : lumières posées");
            let carried_view = image("volumétrique : lumières portées");
            let hist_views = [
                image("volumétrique : historique 0"),
                image("volumétrique : historique 1"),
            ];
            let combined_view = image("volumétrique : reprise");
            let boxed_view = image("volumétrique : marche pré-lissée");
            // Reprise puis recomposition : chacune lit les images de la passe d'avant.
            let comp_group = |i: usize,
                              src: &wgpu::TextureView,
                              carried: &wgpu::TextureView,
                              hist: &wgpu::TextureView,
                              label: &str| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &self.comp_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(src),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&depths[i]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: self.rects_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::TextureView(carried),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(hist),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: self.vl_frame_buf.as_entire_binding(),
                        },
                    ],
                })
            };
            // Historique écrit `w` : lu, celui de l'autre image.
            let temporal_groups = std::array::from_fn(|w| {
                std::array::from_fn(|i| {
                    comp_group(
                        i,
                        &fixed_view,
                        &carried_view,
                        &hist_views[1 - w],
                        "volumétrique : reprise",
                    )
                })
            });
            let comp_groups = std::array::from_fn(|i| {
                comp_group(
                    i,
                    &combined_view,
                    &carried_view,
                    &fixed_view,
                    "volumétrique : recomposition",
                )
            });
            // (v443) Pré-lissage : lit la marche ; puis la reprise lit l'image pré-lissée.
            let prebox_groups = std::array::from_fn(|i| {
                comp_group(
                    i,
                    &fixed_view,
                    &carried_view,
                    &hist_views[0],
                    "volumétrique : pré-lissage",
                )
            });
            let temporal_boxed_groups = std::array::from_fn(|w| {
                std::array::from_fn(|i| {
                    comp_group(
                        i,
                        &boxed_view,
                        &carried_view,
                        &hist_views[1 - w],
                        "volumétrique : reprise",
                    )
                })
            });
            let vl_groups = std::array::from_fn(|i| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("volumétrique"),
                    layout: &self.vl_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&depths[i]),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&self.noise_view),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::Sampler(&self.noise_sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: self.rects_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: self.vl_frame_buf.as_entire_binding(),
                        },
                    ],
                })
            });
            self.vl_targets = Some(VlTargets {
                key,
                margin,
                fixed_view,
                carried_view,
                hist_views,
                combined_view,
                vl_groups,
                temporal_groups,
                comp_groups,
                boxed_view,
                prebox_groups,
                temporal_boxed_groups,
            });
        }
        // (v223) L'image d'avant vaut-elle encore ? Pas si les images viennent d'être
        // recréées, si les rayons n'ont pas été faits à l'image d'avant, si une lumière posée
        // à rayons a changé, ou si la caméra a sauté.
        let (cur_rel, eye) = self.vl_cur.unwrap_or((Mat4::IDENTITY, Vec3::ZERO));
        let (prev_rel, prev_eye) = self.vl_prev.unwrap_or((cur_rel, eye));
        let delta = eye - prev_eye;
        let valid = !fresh_targets
            && self.vl_last + 1 == self.frame
            && self.vl_prev.is_some()
            && !self.vl_sig_changed
            && delta.length() < VL_JUMP;
        self.vl_last = self.frame;
        self.vl_prev = self.vl_cur;
        // La marge, une image sur deux (et toujours quand l'historique repart de zéro).
        let margin_now = self.vl_margin_lights
            && vl_margin_now(
                valid,
                std::mem::replace(&mut self.vl_was_valid, valid),
                self.frame,
            );
        // (v496) Au journal : la part des images où la marge est marchée.
        crate::perf::gauge(
            "rayons : marge hors de l'écran marchée",
            if margin_now { 1.0 } else { 0.0 },
        );
        let (jx, jy) = vl_jitter(self.frame);
        // Part de la nouvelle image (voir `jitter` plus bas).
        let fresh = vl_fresh(delta.length());
        // (v263) « Quand je me déplace, de la neige dans les rayons » : en se déplaçant,
        // l'échantillon bouge moins dans son carré (un quart à pleine vitesse) : la nouvelle
        // image, qui compte alors plus, scintille moins d'une image à l'autre. Immobile, il
        // fait tout le carré (le détail des faisceaux, repris image après image).
        let calm = 1.0 - smoothstep(0.1, 0.3, fresh);
        let spread = 0.25 + 0.75 * calm;
        // (v443) Pré-lissage de l'image de la marche avant la reprise (voir `vl_prebox`).
        let prebox = vl_prebox(fresh, valid);
        let mut epi_lights = [[0.0f32; 4]; 2 * VL_EPI_LIGHTS];
        let found = vl_epi_lights(&self.lights, eye);
        for (i, (a, l)) in found.iter().enumerate() {
            epi_lights[2 * i] = *a;
            epi_lights[2 * i + 1] = *l;
        }
        let frame = VlFrameGpu {
            cur_rel: cur_rel.to_cols_array_2d(),
            prev_rel: prev_rel.to_cols_array_2d(),
            delta: [delta.x, delta.y, delta.z, if valid { 1.0 } else { 0.0 }],
            margin: [
                margin.0 as f32,
                margin.1 as f32,
                k as f32,
                if margin_now { 1.0 } else { 0.0 },
            ],
            size: [size.0 as f32, size.1 as f32, ext.0 as f32, ext.1 as f32],
            // (En se déplaçant vite, la nouvelle image compte un peu plus : les rayons vus
            // d'ailleurs changent, l'image d'avant traînerait.)
            // (v251) Immobile, l'image d'avant compte plus (moins de bruit) ; en se déplaçant,
            // la nouvelle compte d'autant plus que la caméra va loin d'une image à l'autre (les
            // rayons vus d'ailleurs ne se reprennent pas exactement : « le rayon n'est pas
            // aligné quand je me déplace ») : déjà lissée le long des droites épipolaires, elle
            // n'est plus bruitée.
            jitter: [
                jx * k as f32 * spread,
                jy * k as f32 * spread,
                fresh,
                (self.settings.vl_steps / 2).max(8) as f32,
            ],
            // (v406) z : pixels des rayons par radian au milieu de l'écran (`vl_cone_weight`).
            // (v443) w : la part du pré-lissage faite avant la reprise (`vl_prebox`).
            epi: [
                found.len() as f32,
                VL_EPI_HALF,
                vl_px_per_rad(&cur_rel, size.1, k),
                prebox,
            ],
            lights: epi_lights,
        };
        queue.write_buffer(&self.vl_frame_buf, 0, bytemuck::bytes_of(&frame));
        let Some(t) = &self.vl_targets else {
            return;
        };
        let write = (self.frame % 2) as usize;
        let attach = vl_attach;
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumière volumétrique"),
                color_attachments: &[attach(&t.fixed_view), attach(&t.carried_view)],
                depth_stencil_attachment: None,
                timestamp_writes: ts(crate::gpu_timer::VOLUMETRIC),
                occlusion_query_set: None,
            });
            pass.set_pipeline(if self.vl_noise {
                &pipes.march
            } else {
                &pipes.march_plain
            });
            pass.set_bind_group(0, world_group, &[]);
            pass.set_bind_group(1, &t.vl_groups[depth_index], &[]);
            pass.draw(0..6, 0..self.rects.len() as u32);
            // (v223) La marge autour de l'écran : ce qui va y entrer en tournant.
            if margin_now && t.margin.0 + t.margin.1 > 0 {
                pass.set_pipeline(if self.vl_noise {
                    &pipes.margin
                } else {
                    &pipes.margin_plain
                });
                pass.draw(0..6, 0..4);
            }
        }
        // (v443) Pré-lissage de la marche, quand la reprise ne peut pas compter sur l'image
        // d'avant (`vl_prebox`) : compté avec la reprise au bilan (une seule mesure, du début de
        // l'une à la fin de l'autre).
        let boxed = prebox > 0.0;
        let span = |first: bool, last: bool| {
            timer.and_then(|t| t.span(crate::gpu_timer::VL_RESUME, first, last))
        };
        if boxed {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumière volumétrique : pré-lissage"),
                color_attachments: &[attach(&t.boxed_view)],
                depth_stencil_attachment: None,
                timestamp_writes: span(true, false),
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipes.prebox);
            pass.set_bind_group(0, &t.prebox_groups[depth_index], &[]);
            pass.draw(0..3, 0..1);
        }
        // (v223) Reprise d'une image à l'autre (lumières posées), lissage (portées) : toute
        // l'image des rayons, un triangle.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("lumière volumétrique : reprise"),
                color_attachments: &[attach(&t.hist_views[write]), attach(&t.combined_view)],
                depth_stencil_attachment: None,
                timestamp_writes: span(!boxed, true),
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipes.temporal);
            let groups = if boxed {
                &t.temporal_boxed_groups
            } else {
                &t.temporal_groups
            };
            pass.set_bind_group(0, &groups[write][depth_index], &[]);
            pass.draw(0..3, 0..1);
        }
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("lumière volumétrique : recomposition"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: color,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Load,
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: ts(crate::gpu_timer::VL_COMPOSITE),
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipes.composite);
        pass.set_bind_group(0, &t.comp_groups[depth_index], &[]);
        pass.draw(0..6, 0..self.rects.len() as u32);
    }

    /// Mémoire vidéo des lumières (atlas des ombres surtout), en octets.
    pub fn gpu_bytes(&self) -> u64 {
        self.atlas_size as u64 * self.atlas_size as u64 * 4
            + (MAX_DYN_LIGHTS * std::mem::size_of::<GpuLight>()) as u64
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(id: u64, pos: [f32; 3], dir: [f32; 3], range: f32, outer: f32) -> DynLight {
        DynLight {
            id,
            kind: DynKind::Spot,
            pos,
            dir,
            range,
            outer_deg: outer,
            inner_deg: outer * 0.7,
            ..Default::default()
        }
    }

    /// (v448) Une lumière à bord net (`DynLight::sharp`, le stroboscope) garde ses ombres de
    /// blocs nettes même quand les ombres douces des blocs sont réglées ; les autres lumières à
    /// ombres ne changent pas.
    #[test]
    fn a_sharp_light_keeps_hard_block_shadows() {
        let st = DynSettings::default();
        assert!(st.shadows && st.block_shadows);
        let with = DynLight {
            shadows: true,
            ..Default::default()
        };
        let sharp = DynLight {
            sharp: true,
            ..with
        };
        let without = DynLight {
            shadows: false,
            ..with
        };
        assert!(soft_blocks(&st, &with));
        assert!(!soft_blocks(&st, &sharp));
        assert!(!soft_blocks(&st, &without));
        let hard = DynSettings {
            block_shadows: false,
            ..st
        };
        assert!(!soft_blocks(&hard, &with) && !soft_blocks(&hard, &sharp));
        let off = DynSettings {
            shadows: false,
            ..st
        };
        assert!(!soft_blocks(&off, &with));
    }

    /// (v448) La passe des lumières sur l'eau n'a lieu que si une lumière porte jusqu'à un
    /// chunk qui a des faces translucides.
    #[test]
    fn the_water_pass_runs_only_when_a_light_reaches_translucent_blocks() {
        let light = |x: f32, range: f32| DynLight {
            pos: [x, 70.0, 8.0],
            range,
            ..Default::default()
        };
        let chunk = |x: f32| (Vec3::new(x, 60.0, 0.0), Vec3::new(x + 16.0, 64.0, 16.0));
        // Ni lumière, ni chunk translucide : rien à éclairer.
        assert!(!lights_reach(&[], &[chunk(0.0)]));
        assert!(!lights_reach(&[light(8.0, 20.0)], &[]));
        // Une lumière au-dessus d'un chunk d'eau, à portée (6 blocs plus haut, portée 20).
        assert!(lights_reach(&[light(8.0, 20.0)], &[chunk(0.0)]));
        // Trop courte (portée 5 : l'eau est 6 blocs plus bas), ou le chunk trop loin.
        assert!(!lights_reach(&[light(8.0, 5.0)], &[chunk(0.0)]));
        assert!(!lights_reach(&[light(8.0, 20.0)], &[chunk(64.0)]));
        // Plusieurs lumières et plusieurs chunks : une seule paire à portée suffit, même quand
        // la boîte de toutes les lumières couvre des chunks qu'aucune n'atteint.
        let far = [light(8.0, 5.0), light(200.0, 5.0)];
        assert!(!lights_reach(&far, &[chunk(96.0)]));
        assert!(lights_reach(
            &[light(8.0, 5.0), light(104.0, 20.0)],
            &[chunk(0.0), chunk(96.0)]
        ));
        // Juste au bord de la portée : à une demi-case près, la passe a lieu.
        assert!(lights_reach(&[light(8.0, 6.2)], &[chunk(0.0)]));
    }

    /// (v443) « Quand je bouge ma souris ou que je me déplace il y a du bruit […] ; la lumière
    /// doit être lisse jusqu'à au moins la vitesse maximale de course + saut » : l'image de la
    /// marche est pré-lissée avant la reprise dès que l'image d'avant ne peut plus aider, et
    /// seulement alors (immobile ou en tournant, image d'avant bonne : rien ne change).
    #[test]
    fn the_march_is_pre_smoothed_only_when_the_previous_image_cannot_help() {
        // Immobile, ou en tournant seulement : rien.
        assert_eq!(vl_prebox(vl_fresh(0.0), true), 0.0);
        // À pied (4,4 blocs/s), en courant et sautant (6,6 et 8,6 : 10,8 blocs/s), en vol
        // rapide (30), à 60, 144 ou 300 images par seconde : tout.
        for speed in [4.4f32, 10.8, 30.0] {
            for fps in [60.0f32, 144.0, 300.0] {
                assert_eq!(
                    vl_prebox(vl_fresh(speed / fps), true),
                    1.0,
                    "{speed} blocs/s à {fps} images/s"
                );
            }
        }
        // Très lentement : une part, qui monte avec la vitesse.
        let (slow, slower) = (
            vl_prebox(vl_fresh(0.5 / 144.0), true),
            vl_prebox(vl_fresh(0.25 / 144.0), true),
        );
        assert!(
            slow > slower && slower > 0.0 && slow < 1.0,
            "{slow} {slower}"
        );
        // Plus d'image d'avant (une lyre qui tourne, une lumière changée, première image) :
        // tout, même immobile.
        assert_eq!(vl_prebox(vl_fresh(0.0), false), 1.0);
        // Le shader a la passe, la reprise lit la part faite, et l'en-tête la porte.
        let shader = include_str!("shaders/vl_composite.wgsl");
        assert!(shader.contains("fn fs_prebox(") && shader.contains("let pre = vf.epi.w > 0.0;"));
        assert!(include_str!("shaders/volumetric.wgsl").contains("epi: vec4<f32>,"));
    }

    /// (v443) `vl_thin` de vl_composite.wgsl : le même calcul, sur une couleur.
    fn vl_thin(n: f32, far_n: f32, f: f32, wn: f32, wf: f32) -> f32 {
        let thin = 1.0 - smoothstep(0.3, 0.6, wn / wf.max(1e-6));
        if thin <= 0.0 {
            return n;
        }
        let share = (n / far_n.max(1e-6)).clamp(0.0, 1.0);
        n + (f * share - n) * thin
    }

    /// (v443) « Du bruit sur la scène derrière » : la couche proche d'un objet fin (une poutre
    /// de scène devant le ciel) n'a que deux ou trois voisins qui ont sa surface ; le grain de
    /// la marche y passait. Elle prend maintenant la couche lointaine, lissée chez tous, pour la
    /// part de lumière que ces rares voisins voient devant la surface.
    #[test]
    fn the_rays_on_a_thin_object_come_from_the_smooth_far_layer() {
        let shader = include_str!("shaders/vl_composite.wgsl");
        assert!(shader.contains(
            "fn vl_thin(n: vec3<f32>, far_n: vec3<f32>, f: vec3<f32>, wn: f32, wf: f32)"
        ));
        assert!(shader.contains("let thin = 1.0 - smoothstep(0.3, 0.6, wn / max(wf, 1e-6));"));
        // Trois voisins sur dix-sept ont la poutre ; la lumière est devant elle (toute la
        // lumière du regard est reçue avant la poutre : leurs deux couches sont égales). Leur
        // moyenne est grumeleuse (0,3 ou 1,7 pour une vraie valeur de 1) : la poutre reçoit
        // exactement la couche lointaine lissée.
        for noisy in [0.3f32, 1.7] {
            assert!((vl_thin(noisy, noisy, 1.0, 3.0, 17.0) - 1.0).abs() < 1e-6);
        }
        // La lumière est derrière la poutre : rien devant elle, quel que soit le fond.
        assert_eq!(vl_thin(0.0, 0.8, 1.0, 3.0, 17.0), 0.0);
        // La poutre au milieu de la lumière : la part vue par ses voisins (un tiers ici).
        assert!((vl_thin(0.25, 0.75, 1.2, 3.0, 17.0) - 0.4).abs() < 1e-6);
        // Jamais plus que la couche lointaine.
        assert!(vl_thin(2.0, 1.0, 1.0, 1.0, 17.0) <= 1.0 + 1e-6);
        // Un mur, un sol, le bord d'un gros objet (autant de voisins pour les deux couches, ou
        // plus de la moitié) : la couche proche telle quelle.
        for (wn, wf) in [(17.0f32, 17.0f32), (9.0, 8.0), (10.2, 17.0)] {
            assert_eq!(vl_thin(0.37, 0.9, 1.0, wn, wf), 0.37);
        }
        // Entre les deux, on passe de l'une à l'autre sans marche.
        let (a, b) = (
            vl_thin(0.3, 0.3, 1.0, 0.45 * 17.0, 17.0),
            vl_thin(0.3, 0.3, 1.0, 0.46 * 17.0, 17.0),
        );
        assert!(a > b && a - b < 0.05 && b > 0.3 && a < 1.0, "{a} {b}");
    }

    /// (v399) « La pointe d'un projecteur n'est plus placée au bon endroit en la comparant avec
    /// la position réelle quand j'arrête de bouger » : ses lumières du 29 novembre. Sur la
    /// pointe de son Projecteur 2 et tout autour (jusqu'à un bloc et demi, vu de 8 blocs), les
    /// rayons sont lissés le long des droites du projecteur, plus de sa Lumière 1 (ponctuelle,
    /// portée 64, à 40 blocs, qui l'emportait huit fois) ; loin du projecteur, le long de celles
    /// de la Lumière 1. Le shader fait le même calcul.
    #[test]
    fn the_rays_of_a_projector_tip_follow_the_projector() {
        let light = |pos: [f32; 3], color: [f32; 3], intensity, beam, density, range, spot: Option<f32>| {
            DynLight {
                kind: if spot.is_some() { DynKind::Spot } else { DynKind::Point },
                pos,
                color,
                intensity,
                beam,
                density,
                range,
                outer_deg: spot.unwrap_or(360.0),
                ..Default::default()
            }
        };
        let lights = [
            light([-121.5, 136.58, -65.51], [0.72, 0.0, 0.82], 6.06, 5.0, 0.133, 64.0, None),
            light([-99.15, 145.86, -36.67], [0.37, 0.0, 1.0], 20.0, 5.0, 0.101, 23.0, Some(64.0)),
            light([-108.53, 135.29, -57.84], [1.0, 0.0, 0.0], 20.0, 1.0, 0.05, 14.25, Some(35.0)),
        ];
        let eye = Vec3::new(-94.12, 144.19, -30.94);
        let found = vl_epi_lights(&lights, eye);
        let index = |p: [f32; 3]| {
            found
                .iter()
                .position(|(a, _)| (Vec3::new(a[0], a[1], a[2]) + eye - Vec3::from(p)).length() < 1e-3)
                .unwrap()
        };
        let (point, projector) = (index(lights[0].pos), index(lights[1].pos));
        let tip = Vec3::from(lights[1].pos);
        // Sur la pointe, et à côté d'elle (au-dessus, à gauche, à droite, en dessous).
        for off in [
            Vec3::ZERO,
            Vec3::new(0.0, 0.3, 0.0),
            Vec3::new(-0.5, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
            Vec3::new(0.6, -0.8, 0.3),
            Vec3::new(-1.0, -1.0, 0.0),
        ] {
            let d = (tip + off - eye).normalize();
            assert_eq!(vl_main_light(&found, d), Some(projector), "{off}");
        }
        // Loin du projecteur, vers la Lumière 1 : elle.
        let d = (Vec3::from(lights[0].pos) + Vec3::new(2.0, 1.0, 0.0) - eye).normalize();
        assert_eq!(vl_main_light(&found, d), Some(point));
        // Le shader fait le même calcul.
        let shader = include_str!("shaders/vl_composite.wgsl");
        assert!(shader.contains("var w = vl_main_weight(strength, r, sqrt(b2), ta - t0, tb - t0);"));
        assert!(shader.contains("return strength * k * k * (atan(c / bb) - atan(a / bb)) / bb;"));
    }

    /// (v406) « La projection de lumière tout à droite : les rayons ne se suivent pas de la même
    /// manière jusqu'au bout, c'est pas bon » (29/11, 20 h 07 ; capture : sous la poutre de sa
    /// scène, une lyre étroite qui éclaire vers le bas, fine et nette près d'elle, puis une
    /// colonne large et floue, étalée de côté). Ses lumières de ce soir-là : neuf lyres (11° et
    /// 30°, intensité 6 ou 12, portée 40 ou 45, têtes figées ici) et, le cas le plus dur, les
    /// quatre de l'éditeur allumées (deux projecteurs dans lesquels passe le regard). Avant :
    /// jamais la lyre le long de son faisceau (une voisine de la poutre, puis ces projecteurs) :
    /// son lissage y suivait d'autres droites, en travers de ses bords. Maintenant : la lyre, tout
    /// du long, au milieu et près des bords ; sur sa pointe et autour, toujours elle ; là où elle
    /// passe dans le faisceau, large et plus fort, d'une autre lyre, encore elle ; loin de tout
    /// faisceau, comme avant.
    /// (v418) « Le projecteur à droite : le problème de continuité de la lumière de la pointe au
    /// sol […], et ça bave aussi » (Viendax, 30 novembre, 0 h 25). Sa lyre la plus dense (densité
    /// 0,5, force 5, intensité 20, 23°, portée 73,5) guidait le lissage dans tout son cône, alors
    /// que ses rayons s'éteignent à quelques blocs d'elle (`VL_EXT_SEEN`) : le faisceau d'une
    /// autre lyre qui y passait était lissé le long de ses droites à elle, en travers de ses
    /// bords. Ses dix lyres (réglages du 30 novembre) dans 400 poses au hasard, vues de quatre
    /// places devant la scène, le long des faisceaux des neuf autres : la lyre dense guidait pour
    /// 12 % des points, maintenant 2 % ; chaque faisceau est guidé par sa propre lyre pour 83 %
    /// des points au lieu de 74 %. Près d'elle, dans ses rayons, c'est toujours elle.
    #[test]
    fn a_dense_beam_only_guides_the_smoothing_where_its_rays_are_seen() {
        // (x, z, angle, intensité, force des rayons, densité, portée) : son `machines.txt`.
        let rows: [(f32, f32, f32, f32, f32, f32, f32); 10] = [
            (-83.0, -53.0, 11.0, 6.0, 1.0, 0.05, 40.0),
            (-83.0, -57.0, 30.0, 6.0, 5.0, 0.05, 40.0),
            (-83.0, -60.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-83.0, -72.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-83.0, -75.0, 30.0, 6.0, 5.0, 0.05, 40.0),
            (-83.0, -79.0, 11.0, 6.0, 1.0, 0.05, 40.0),
            (-87.0, -49.0, 23.0, 20.0, 5.0, 0.5, 73.5),
            (-87.0, -83.0, 11.0, 20.0, 1.0, 0.05, 40.0),
            (-93.0, -49.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-93.0, -83.0, 11.0, 12.0, 2.0, 0.05, 45.1),
        ];
        const DENSE: usize = 6;
        let mut seed = 12345u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 10000) as f32 / 10000.0
        };
        let eyes = [
            Vec3::new(-101.6, 132.6, -64.8),
            Vec3::new(-110.0, 133.0, -40.0),
            Vec3::new(-115.0, 133.0, -90.0),
            Vec3::new(-125.0, 140.0, -66.0),
        ];
        let (mut total, mut own_old, mut own_new, mut dense_old, mut dense_new) = (0, 0, 0, 0, 0);
        for trial in 0..400 {
            let lights: Vec<DynLight> = rows
                .iter()
                .enumerate()
                .map(|(k, r)| {
                    // La tête vers le bas, tournée au hasard jusqu'à 70° de la verticale.
                    let turn = rnd() * std::f32::consts::TAU;
                    let tilt = (rnd() * 70.0).to_radians();
                    DynLight {
                        id: k as u64 + 1,
                        kind: DynKind::Spot,
                        pos: [r.0 + 0.5, 148.6, r.1 + 0.5],
                        dir: [tilt.sin() * turn.cos(), -tilt.cos(), tilt.sin() * turn.sin()],
                        color: [1.0, 0.3, 0.6],
                        intensity: r.3,
                        beam: r.4,
                        density: r.5,
                        range: r.6,
                        outer_deg: r.2,
                        inner_deg: r.2 * 0.6,
                        ..Default::default()
                    }
                })
                .collect();
            let eye = eyes[trial % 4];
            let found = vl_epi_lights(&lights, eye);
            let index = |l: &DynLight| {
                found
                    .iter()
                    .position(|(a, _)| (Vec3::new(a[0], a[1], a[2]) + eye - Vec3::from(l.pos)).length() < 1e-3)
                    .unwrap()
            };
            // Avant : toute sa portée.
            let mut old = found.clone();
            old[index(&lights[DENSE])].0[3] = lights[DENSE].range;
            assert!((found[index(&lights[DENSE])].0[3] - 8.0).abs() < 1e-3, "4 / 0,5");
            for (k, l) in lights.iter().enumerate() {
                if k == DENSE {
                    continue;
                }
                assert_eq!(found[index(l)].0[3], l.range, "densité de 0,05 : toute sa portée");
                let dir = Vec3::from(l.dir).normalize();
                for i in 1..=24 {
                    let p = Vec3::from(l.pos) + dir * (i as f32 * 0.75);
                    if p.y < 131.0 {
                        break;
                    }
                    let d = (p - eye).normalize();
                    let (o, n) = (vl_main_light(&old, d), vl_main_light(&found, d));
                    total += 1;
                    own_old += usize::from(o == Some(index(l)));
                    own_new += usize::from(n == Some(index(l)));
                    dense_old += usize::from(o == Some(index(&lights[DENSE])));
                    dense_new += usize::from(n == Some(index(&lights[DENSE])));
                }
            }
        }
        let pct = |n: usize| 100.0 * n as f32 / total as f32;
        assert!(pct(dense_old) > 10.0, "avant : {:.1} %", pct(dense_old));
        assert!(pct(dense_new) < 3.0, "la lyre dense guide encore {:.1} %", pct(dense_new));
        assert!(
            pct(own_old) < 76.0 && pct(own_new) > 81.0,
            "sa propre lyre : {:.1} % → {:.1} %",
            pct(own_old),
            pct(own_new)
        );
        // Près d'elle, dans ses rayons : elle.
        let dense = DynLight {
            id: 1,
            kind: DynKind::Spot,
            pos: [0.5, 148.6, 0.5],
            dir: [1.0, 0.0, 0.0],
            intensity: 20.0,
            beam: 5.0,
            density: 0.5,
            range: 73.5,
            outer_deg: 23.0,
            inner_deg: 14.0,
            ..Default::default()
        };
        let lyre = DynLight {
            id: 2,
            kind: DynKind::Spot,
            pos: [30.5, 149.6, 0.5],
            dir: [0.0, -1.0, 0.0],
            intensity: 6.0,
            density: 0.05,
            range: 40.0,
            outer_deg: 11.0,
            inner_deg: 6.0,
            ..Default::default()
        };
        let p = Vec3::from(dense.pos) + Vec3::X * 3.0;
        let eye = p - Vec3::Z * 10.0;
        let found = vl_epi_lights(&[lyre, dense], eye);
        let near = found
            .iter()
            .position(|(a, _)| (Vec3::new(a[0], a[1], a[2]) + eye - Vec3::from(dense.pos)).length() < 1e-3);
        assert_eq!(vl_main_light(&found, (p - eye).normalize()), near);
    }

    /// (v419) « Le projecteur à droite […] et ça bave aussi. Avec les deux mélangés, c'est plus
    /// très lisse » (Viendax, 30 novembre, 0 h 25). Là où un faisceau passe dans le lissage guidé
    /// par une autre lumière, il est étalé en travers de ses bords d'autant que la droite de
    /// l'autre s'écarte de la sienne (demi-longueur × sinus de l'écart, en pixels des rayons). Ses
    /// dix lyres dans 400 poses au hasard, vues de quatre places, le long des neuf faisceaux :
    /// avant, 12,7 % des points étalés de plus de 2 pixels des rayons (8 de l'écran), 0,63 en
    /// moyenne ; maintenant 5 % et 0,35, en gardant au moins 5 pixels de lissage partout (90 % de
    /// celui de chaque faisceau le long de ses propres droites). Le shader a le même calcul.
    #[test]
    fn crossing_beams_are_smoothed_less_where_they_mix() {
        let rows: [(f32, f32, f32, f32, f32, f32, f32); 10] = [
            (-83.0, -53.0, 11.0, 6.0, 1.0, 0.05, 40.0),
            (-83.0, -57.0, 30.0, 6.0, 5.0, 0.05, 40.0),
            (-83.0, -60.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-83.0, -72.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-83.0, -75.0, 30.0, 6.0, 5.0, 0.05, 40.0),
            (-83.0, -79.0, 11.0, 6.0, 1.0, 0.05, 40.0),
            (-87.0, -49.0, 23.0, 20.0, 5.0, 0.5, 73.5),
            (-87.0, -83.0, 11.0, 20.0, 1.0, 0.05, 40.0),
            (-93.0, -49.0, 11.0, 6.0, 2.0, 0.05, 40.0),
            (-93.0, -83.0, 11.0, 12.0, 2.0, 0.05, 45.1),
        ];
        let eyes = [
            Vec3::new(-101.6, 132.6, -64.8),
            Vec3::new(-110.0, 133.0, -40.0),
            Vec3::new(-115.0, 133.0, -90.0),
            Vec3::new(-125.0, 140.0, -66.0),
        ];
        let mut seed = 12345u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 10000) as f32 / 10000.0
        };
        let (mut n, mut own) = (0usize, 0usize);
        let (mut smear_old, mut smear_new, mut big_old, mut big_new, mut kept) = (0.0, 0.0, 0, 0, 0.0);
        for trial in 0..400 {
            let lights: Vec<DynLight> = rows
                .iter()
                .enumerate()
                .map(|(k, r)| {
                    let turn = rnd() * std::f32::consts::TAU;
                    let tilt = (rnd() * 70.0).to_radians();
                    DynLight {
                        id: k as u64 + 1,
                        kind: DynKind::Spot,
                        pos: [r.0 + 0.5, 148.6, r.1 + 0.5],
                        dir: [tilt.sin() * turn.cos(), -tilt.cos(), tilt.sin() * turn.sin()],
                        color: [1.0, 0.3, 0.6],
                        intensity: r.3,
                        beam: r.4,
                        density: r.5,
                        range: r.6,
                        outer_deg: r.2,
                        inner_deg: r.2 * 0.6,
                        ..Default::default()
                    }
                })
                .collect();
            let eye = eyes[trial % 4];
            let found = vl_epi_lights(&lights, eye);
            let rel = |i: usize| Vec3::new(found[i].0[0], found[i].0[1], found[i].0[2]);
            for (k, l) in lights.iter().enumerate() {
                if k == 6 {
                    continue; // la lyre dense : ses rayons s'éteignent près d'elle
                }
                let me = (0..found.len()).find(|&i| (rel(i) + eye - Vec3::from(l.pos)).length() < 1e-3).unwrap();
                let dir = Vec3::from(l.dir).normalize();
                for i in 1..=24 {
                    let p = Vec3::from(l.pos) + dir * (i as f32 * 0.75);
                    if p.y < 131.0 {
                        break;
                    }
                    let d = (p - eye).normalize();
                    let (Some(g), second, share) = vl_main_two(&found, d) else {
                        continue;
                    };
                    assert_eq!(Some(g), vl_main_light(&found, d), "la même première lumière");
                    n += 1;
                    let (eg, half) = vl_line_at(rel(g), d);
                    let cross = second.map_or(0.0, |s| 1.0 - eg.dot(vl_line_at(rel(s), d).0).abs());
                    let mixed = vl_mix_half(half, share, cross);
                    if g == me {
                        own += 1;
                        kept += if half >= 1.0 { mixed / half } else { 1.0 };
                    } else {
                        let c = eg.dot(vl_line_at(rel(me), d).0).abs().min(1.0);
                        let sin = (1.0 - c * c).sqrt();
                        smear_old += half * sin;
                        smear_new += mixed * sin;
                        big_old += usize::from(half * sin > 2.0);
                        big_new += usize::from(mixed * sin > 2.0);
                    }
                }
            }
        }
        let pct = |k: usize| 100.0 * k as f32 / n as f32;
        let (mean_old, mean_new) = (smear_old / n as f32, smear_new / n as f32);
        assert!(pct(big_old) > 12.0 && mean_old > 0.6, "avant : {:.1} %, {mean_old:.2}", pct(big_old));
        assert!(pct(big_new) < 5.5 && mean_new < 0.38, "maintenant : {:.1} %, {mean_new:.2}", pct(big_new));
        assert!(kept / own as f32 > 0.88, "le lissage de chaque faisceau le long de ses droites : {:.2}", kept / own as f32);
        // Le shader a le même calcul et les mêmes constantes.
        let shader = include_str!("shaders/vl_composite.wgsl");
        for (name, v) in ["VL_MIX_SHARE_LO", "VL_MIX_SHARE_HI", "VL_MIX_CROSS_LO", "VL_MIX_CROSS_HI", "VL_MIX_FLOOR"].iter().zip(VL_MIX) {
            assert!(shader.contains(&format!("const {name}: f32 = {v:?};")), "{name} = {v:?}");
        }
        assert!(shader.contains("return max(ep.z * (1.0 - mixed), min(ep.z, VL_MIX_FLOOR));"));
        assert!(shader.contains("ep.z = vl_mix_half(main_n, ep, vec2<f32>(c));"));
    }

    #[test]
    fn the_rays_of_a_lyre_beam_follow_it_to_the_end() {
        let light = |pos: [f32; 3], dir: [f32; 3], color: [f32; 3], intensity, beam, density, range, outer| DynLight {
            kind: if outer < 360.0 { DynKind::Spot } else { DynKind::Point },
            pos,
            dir,
            color,
            intensity,
            beam,
            density,
            range,
            outer_deg: outer,
            inner_deg: outer * 0.7,
            ..Default::default()
        };
        let down = [0.0, -1.0, 0.0];
        let lyre = |x: f32, z: f32, outer: f32, intensity: f32, beam: f32, dir: [f32; 3], color: [f32; 3]| {
            light([x + 0.5, 148.6, z + 0.5], dir, color, intensity, beam, 0.05, 40.0, outer)
        };
        let lights = [
            // La lyre étroite qui éclaire vers le bas, la plus à droite.
            lyre(-83.0, -60.0, 11.0, 6.0, 2.0, down, [1.0, 0.2, 0.5]),
            // Ses voisines sur la poutre, tournées ailleurs.
            lyre(-83.0, -53.0, 11.0, 6.0, 1.0, [0.3, -0.9, 0.3], [0.2, 0.4, 1.0]),
            lyre(-83.0, -57.0, 30.0, 6.0, 5.0, [-0.6, -0.7, 0.2], [1.0, 0.7, 0.1]),
            lyre(-83.0, -72.0, 11.0, 6.0, 2.0, [-0.4, -0.9, -0.1], [1.0, 0.3, 0.6]),
            lyre(-83.0, -75.0, 30.0, 6.0, 5.0, [-0.7, -0.7, 0.0], [1.0, 0.7, 0.1]),
            lyre(-83.0, -79.0, 11.0, 6.0, 1.0, [-0.3, -0.9, 0.2], [0.6, 0.3, 1.0]),
            lyre(-87.0, -83.0, 11.0, 6.0, 1.0, [-0.2, -0.95, 0.25], [1.0, 0.4, 0.7]),
            lyre(-93.0, -49.0, 11.0, 6.0, 2.0, [0.2, -0.9, -0.3], [0.5, 0.3, 1.0]),
            lyre(-93.0, -83.0, 11.0, 12.0, 2.0, [0.5, -0.6, 0.6], [1.0, 0.4, 0.7]),
            // Ses quatre lumières de l'éditeur, allumées.
            light([-121.5, 136.58, -65.51], down, [0.724, 0.0, 0.822], 6.1, 5.0, 0.133, 12.0, 360.0),
            light([-99.15, 145.86, -36.67], [0.157, -0.824, -0.545], [0.372, 0.0, 1.0], 20.0, 5.0, 0.101, 23.0, 64.0),
            light([-108.53, 135.29, -57.84], [0.912, -0.308, 0.272], [1.0, 0.0, 0.0], 20.0, 1.0, 0.05, 14.25, 35.0),
            light([-95.51, 150.14, -49.21], [-0.17, -0.805, -0.569], [1.0, 1.0, 1.0], 2.2, 1.0, 0.05, 121.6, 35.0),
        ];
        // Son œil, devant la scène, en dessous.
        let eye = Vec3::new(-101.29, 133.66, -57.30);
        let found = vl_epi_lights(&lights, eye);
        assert_eq!(found.len(), lights.len(), "toutes connues (16 places)");
        let index = |p: [f32; 3]| {
            found
                .iter()
                .position(|(a, _)| (Vec3::new(a[0], a[1], a[2]) + eye - Vec3::from(p)).length() < 1e-3)
                .unwrap()
        };
        let target = index(lights[0].pos);
        let tip = Vec3::from(lights[0].pos);
        let half = (11.0f32 * 0.5).to_radians().tan();
        // Le long du faisceau, jusqu'au sol (16 blocs sous elle), au milieu et à 60 % du bord.
        let (mut before, mut now) = (0, 0);
        let mut first_lost = None;
        for i in 1..=32 {
            let depth = 0.5 * i as f32;
            for side in [-0.6f32, 0.0, 0.6] {
                let p = tip + Vec3::new(side * depth * half, -depth, 0.0);
                let d = (p - eye).normalize();
                if vl_main_light_with(&found, d, false) == Some(target) {
                    before += 1;
                } else if first_lost.is_none() {
                    first_lost = Some(depth);
                }
                if vl_main_light(&found, d) == Some(target) {
                    now += 1;
                } else {
                    let won = vl_main_light(&found, d).unwrap();
                    let at = |i: usize| {
                        let a = found[i].0;
                        Vec3::new(a[0], a[1], a[2]) + eye
                    };
                    panic!(
                        "{depth} blocs sous la lyre, {side} : la lumière en {} l'emporte (la lyre en {})",
                        at(won),
                        at(target)
                    );
                }
            }
        }
        assert_eq!(now, 96);
        // Avant : jamais elle le long de son faisceau (une voisine de la poutre, puis les
        // projecteurs de l'éditeur dans lesquels le regard passe).
        assert!(before == 0 && first_lost == Some(0.5), "avant : {before} sur 96, perdue dès {first_lost:?}");
        // Sur sa pointe et juste à côté (hors du faisceau) : toujours elle.
        for off in [Vec3::ZERO, Vec3::new(0.0, 0.3, 0.0), Vec3::new(0.4, -0.2, 0.0), Vec3::new(0.0, -0.3, -0.4)] {
            let d = (tip + off - eye).normalize();
            assert_eq!(vl_main_light(&found, d), Some(target), "{off}");
        }
        // Loin de tout faisceau, près de la Lumière 1 : elle, comme avant.
        let point = index(lights[9].pos);
        let d = (Vec3::from(lights[9].pos) + Vec3::new(0.5, 0.5, 0.0) - eye).normalize();
        assert_eq!(vl_main_light(&found, d), Some(point));
        assert_eq!(vl_main_light_with(&found, d, false), Some(point));
        // Là où il passe dans le faisceau, large et plus fort, d'une autre lyre (30°, rayons 5),
        // loin des bords de celui-ci : toujours elle ; au fond de l'autre, loin d'elle, l'autre.
        let mut crossing = vec![lights[0].clone()];
        crossing.push(lyre(-83.0, -66.0, 30.0, 6.0, 5.0, [0.0, -0.8, 0.6], [1.0, 0.7, 0.1]));
        let found = vl_epi_lights(&crossing, eye);
        let at = |p: [f32; 3]| {
            found
                .iter()
                .position(|(a, _)| (Vec3::new(a[0], a[1], a[2]) + eye - Vec3::from(p)).length() < 1e-3)
                .unwrap()
        };
        let (narrow, wide) = (at(crossing[0].pos), at(crossing[1].pos));
        for depth in [7.5f32, 8.0, 8.5, 9.0] {
            for side in [-0.6f32, 0.0, 0.6] {
                let d = (tip + Vec3::new(side * depth * half, -depth, 0.0) - eye).normalize();
                assert_eq!(vl_main_light(&found, d), Some(narrow), "dans l'autre faisceau, {depth} blocs sous elle, {side}");
            }
        }
        let d = (Vec3::from(crossing[1].pos) + Vec3::new(0.0, -0.8, 0.6) * 5.0 - eye).normalize();
        assert_eq!(vl_main_light(&found, d), Some(wide));
        // Le shader fait le même calcul.
        let shader = include_str!("shaders/vl_composite.wgsl");
        assert!(shader.contains("let tip = 1.0 / (1.0 + b2 / (VL_TIP * VL_TIP));"));
        assert!(shader.contains("w = max(w * tip, vl_cone_weight(full, r, a.xyz, d, vl_oct_decode(li.yz), li.w, ta, tb, t0, sqrt(b2)));"));
        assert!(shader.contains("let part = max(near_edge * near_edge * narrow * narrow, 0.5 * (1.0 - cs));"));
        // (v431) Chaque morceau ajouté par `vl_cone_add`, sans tableau lu à un indice variable.
        assert!(shader.contains("return w + st * f * f * (atan((c - t0) / bb) - atan((a - t0) / bb)) / bb * part;"));
        let cone = shader.split("fn vl_cone_weight(").nth(1).unwrap().split("\n}\n").next().unwrap();
        assert!(!cone.contains("array<") && !cone.contains("for ("), "vl_cone_weight sans tableau ni boucle");
        assert!(shader.contains("let near_edge = min(1.0, half / max((radius - length(v - ax * along)) * px, 1e-3));"));
        assert!(shader.contains("let narrow = min(1.0, half / max(radius * px, 1e-3));"));
        assert!(shader.contains("for (var i = 0u; i < 16u; i++) {"));
    }

    /// (v406) La part d'un regard dans le cône d'un projecteur (`vl_cone_weight`) : la même que
    /// l'intégrale faite pas à pas ; la direction pliée (`vl_oct`) revient telle quelle.
    #[test]
    fn the_cone_part_of_a_look_is_integrated_right() {
        let mut seed = 7u64;
        let mut rnd = || {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((seed >> 33) as f32) / (1u64 << 31) as f32 * 2.0 - 1.0
        };
        for _ in 0..400 {
            let v = Vec3::new(rnd(), rnd(), rnd());
            if v.length() < 0.1 {
                continue;
            }
            let v = v.normalize();
            assert!((vl_oct_decode(vl_oct(v)) - v).length() < 1e-4, "{v}");
        }
        let mut checked = 0;
        for _ in 0..1500 {
            let p = Vec3::new(rnd() * 12.0, rnd() * 12.0, rnd() * 12.0);
            let axis = Vec3::new(rnd(), rnd(), rnd()).normalize_or(Vec3::NEG_Y);
            let d = Vec3::new(rnd(), rnd(), rnd()).normalize_or(Vec3::X);
            let half = (2.0 + 40.0 * (rnd() * 0.5 + 0.5)).to_radians();
            let (cs, r) = (half.cos(), 30.0);
            let t0 = p.dot(d);
            let b = (p.length_squared() - t0 * t0).max(0.0).sqrt();
            let (s0, s1) = (0.0, t0.max(0.0) + 20.0);
            // (Le bord compté partout comme proche : l'intégrale seule.)
            let cone = VlCone { p, axis, cs, px_per_rad: 0.0, half: VL_EPI_HALF };
            let w = vl_cone_weight(1.0, r, &cone, d, s0, s1, t0, b);
            // Pas à pas : la même baisse de la portée (au point le plus proche de chaque
            // morceau dans le cône), d'où la même valeur à mieux que 3 % près.
            let n = 4000;
            let (mut sum, mut inside_any) = (0.0f64, false);
            let mut parts: Vec<(f32, f32)> = vec![];
            let mut start: Option<f32> = None;
            let inside = |s: f32| {
                let v = d * s - p;
                v.dot(axis) >= cs * v.length()
            };
            // Chaque entrée ou sortie, précisée par dichotomie.
            let edge = |mut lo: f32, mut hi: f32| {
                let want = inside(hi);
                for _ in 0..40 {
                    let mid = 0.5 * (lo + hi);
                    if inside(mid) == want {
                        hi = mid;
                    } else {
                        lo = mid;
                    }
                }
                hi
            };
            let mut prev = s0;
            for k in 0..=n {
                let s = s0 + (s1 - s0) * k as f32 / n as f32;
                match (inside(s), start) {
                    (true, None) => start = Some(if k == 0 { s } else { edge(prev, s) }),
                    (false, Some(a)) => {
                        parts.push((a, edge(prev, s)));
                        start = None;
                    }
                    _ => {}
                }
                prev = s;
            }
            if let Some(a) = start {
                parts.push((a, s1));
            }
            for (a, c) in parts {
                inside_any = true;
                let near = t0.clamp(a, c) - t0;
                let f = (1.0 - (b * b + near * near).sqrt() / r).max(0.0) as f64;
                let m = 2000;
                for k in 0..m {
                    let s = a + (c - a) * (k as f32 + 0.5) / m as f32;
                    let q = (s - t0) as f64;
                    sum += f * f / ((b as f64).max(1e-3).powi(2) + q * q) * ((c - a) / m as f32) as f64;
                }
            }
            if inside_any && sum > 1e-4 {
                checked += 1;
                assert!(((w as f64) - sum).abs() <= 0.03 * sum + 1e-4, "{w} contre {sum} ({p}, {axis}, {d}, {half})");
            } else {
                assert!(w < 1e-3, "{w} hors du cône");
            }
        }
        assert!(checked > 50, "{checked}");
    }

    /// (v384) « Le faisceau dans l'air traîne derrière quand je me déplace (une trace qui reste
    /// un instant là où il était) ; en tournant seulement la souris, c'est parfait » : immobile,
    /// l'image des rayons se reprend comme avant ; à pied (144 images par seconde), la nouvelle
    /// image compte presque seule ; plus vite, toute seule.
    #[test]
    fn the_rays_follow_the_camera_when_it_moves() {
        assert_eq!(vl_fresh(0.0), VL_NEW);
        let walk = 4.4 / 144.0;
        assert!(vl_fresh(walk) > 0.9, "{}", vl_fresh(walk));
        assert!(vl_fresh(walk / 2.0) > 0.5);
        assert_eq!(vl_fresh(30.0 / 144.0), 1.0);
        assert!(vl_fresh(0.001) < 0.15, "un léger mouvement garde l'image d'avant");
    }

    /// (v380) Une lumière du jeu (`wait_for_map`) le dit au shader (`tint.w`) : là où elle
    /// n'apporte qu'une petite part de la lumière, son ombre et sa teinte au plus simple ; une
    /// lumière posée dans l'éditeur, jamais.
    /// (v433) La carte de teinte d'un projecteur : seulement pour du verre dans la pyramide de sa
    /// carte (jusqu'aux coins de sa case), pas pour du verre ailleurs dans sa portée.
    #[test]
    fn a_spot_gets_a_tint_map_only_for_glass_in_its_pyramid() {
        let spot = DynLight {
            kind: DynKind::Spot,
            pos: [0.0, 20.0, 0.0],
            dir: [0.0, -1.0, 0.0],
            range: 40.0,
            outer_deg: 11.0,
            ..Default::default()
        };
        // Sous elle, dans son faisceau : oui.
        assert!(glass_near(&[[-4, 0, -4]], &spot));
        // Dans sa portée, loin de son faisceau : non.
        assert!(!glass_near(&[[26, 0, -4]], &spot));
        assert!(!glass_near(&[[-4, 30, -4]], &spot));
        // Une lumière ponctuelle : toute sa portée, comme avant.
        let point = DynLight { kind: DynKind::Point, ..spot };
        assert!(glass_near(&[[26, 0, -4]], &point));
        // Hors de sa portée : non.
        assert!(!glass_near(&[[-4, -40, -4]], &spot));
    }

    /// (v431) Les projecteurs dont le cône ne passe sûrement pas par le point sont écartés avant
    /// `dl_one`, dans les deux tours des lumières (éclairage différé, et avec le mouvement des
    /// ombres des joueurs) : avec une marge sur le cosinus, seulement ceux dont `dl_one` trouve
    /// le facteur du cône nul. Et la marche des rayons écarte les lumières sans rayons avant de
    /// les lire : leur couleur de rayons serait nulle.
    #[test]
    fn the_light_loops_skip_what_adds_nothing() {
        let shader = include_str!("shaders/dynlights.wgsl");
        assert_eq!(shader.matches("|| dl_outside_cone(idx, tl) {").count(), 2);
        assert!(shader.contains("return dot(-tl, dt.xyz) < (dlights[idx].cone.x - 1e-4) * sqrt(dot(tl, tl));"));
        assert!(shader.contains("att *= clamp((theta - L.cone.x) / max(L.cone.y - L.cone.x, 1e-6), 0.0, 1.0);"));
        let vl = include_str!("shaders/volumetric.wgsl");
        assert!(vl.contains("if dlights[idx].vol.z <= 0.0 {"));
        assert!(vl.contains("let col = L.color.rgb * max(L.vol.z, 0.0);"));
        assert!(vl.contains("if dot(col, col) > 1e-8 {"));
    }

    /// (v496) Les crans d'économie de l'image : le même champ de bits des deux côtés ; ce que
    /// chaque cran allège, dans l'ordre demandé (le verre d'abord, les lumières faibles avant
    /// les autres, le bord des ombres ensuite) ; les faces translucides et l'image des miroirs
    /// ont leur tour des lumières ; sans cran, rien ne change (aucune part comptée en plus).
    #[test]
    fn the_shader_spares_the_lights_by_steps() {
        let src = include_str!("shaders/dynlights.wgsl");
        assert!(src.contains(&format!("return (dh.vl_c.w >> {F_ECO_SHIFT}u) & 15u;")));
        // Aucun drapeau n'empiète sur le cran.
        for f in [
            F_VL_SHADOWS,
            F_VL_NOISE,
            F_DITHER,
            F_SHADOWS,
            F_TOON,
            F_SPECULAR,
            F_VOLUMETRIC,
            F_BOX_SHADOWS,
            F_HALF_LIGHT,
            F_ECONOMY,
            F_GAME_LIGHTS,
            F_GLASS_AROUND,
        ] {
            assert!(f < 1 << F_ECO_SHIFT, "{f}");
        }
        assert!(src.contains(&format!("const DL_GLASS_AROUND: u32 = {F_GLASS_AROUND}u;")));
        const { assert!(crate::lissage::ECO_MAX <= 15) };
        for line in [
            "const DL_WEAK: f32 = 0.25;",
            "let faint = brings < weak;",
            "let map_tint = small || (mirror && !close) || eco >= 2u || (eco >= 1u && (faint || face));",
            // (v512) Près de l'œil : au plus le cran 1.
            "let eco = select(dl_eco(), min(dl_eco(), 1u), close);",
            // (v521) La face d'un miroir : tout au plus simple.
            "let map_edge = glass_face || eco >= 4u || (eco >= 3u && faint) || (eco >= 2u && face);",
            "let one_read = small || kind == DL_MIRROR_PLAIN || glass_face || (eco >= 5u && (faint || face));",
            "let mirror = kind == DL_MIRROR || kind == DL_MIRROR_PLAIN || glass_face;",
            "if map_tint {",
            "if edge && v > 0.0 && v < 1.0 {",
            "let spare = dl_eco() >= 1u && kind == DL_OPAQUE;",
            "weak = DL_WEAK * total;",
            "let plain = level >= 2u || (!near && (count > DL_MIRROR_MANY || dl_eco() >= 3u));",
        ] {
            assert!(src.contains(line), "{line}");
        }
        // Les faces translucides (eau, verre, glace) : leur tour, dans les deux passes.
        let def = include_str!("shaders/dyn_deferred.wgsl");
        assert_eq!(
            def.matches("light_at(px, f.depth, f.s, f.a, true)").count(),
            2
        );
        assert!(def.contains("return light_at(px, textureLoad(scene_depth, px, 0), s, a, false);"));
        // (v521) La face d'un miroir que son image recouvre : jamais « près de l'œil », dans
        // les deux passes de l'opaque.
        assert_eq!(
            src.matches("let close = dl_close(p, cam, noise) && kind != DL_MIRROR_FACE;")
                .count(),
            2
        );
        assert_eq!(def.matches("opaque_kind(s, a)").count(), 2);
        assert!(def.contains("let mirror = a.a > 0.985 && a.a <= 0.995 && s.b <= 0.06 && !metal;"));
        assert!(def.contains(
            "return dyn_light_face(p, n, g.cam_pos.xyz, gloss, entity, frag, g.screen.xy);"
        ));
        // Le cran dans l'en-tête : seulement lui (les autres drapeaux comme sans).
        let st = DynSettings::default();
        let spared = DynSettings { economy: 3, ..st };
        assert_ne!(st, spared);
    }

    #[test]
    fn the_shader_knows_the_lights_of_the_game() {
        let placed = DynLight::default();
        let game = DynLight {
            wait_for_map: true,
            ..Default::default()
        };
        let pk = |l: &DynLight| pack_light(l, Some(0), 0, [0.0; 3], [0.0, 0.0, 0.0, -1.0], true, false, false);
        assert_eq!(pk(&placed).tint[3], 0.0);
        assert_eq!(pk(&game).tint[3], 1.0);
        let src = include_str!("shaders/dynlights.wgsl");
        // (v384) Le drapeau de la partie graphique intégrée, le même des deux côtés.
        assert!(src.contains(&format!("const DL_ECONOMY: u32 = {F_ECONOMY}u;")));
        assert!(src.contains(&format!("const DL_GAME_LIGHTS: u32 = {F_GAME_LIGHTS}u;")));
        // (v496) Dans les deux tours des lumières ; la part de chaque lumière est comptée
        // aussi quand un cran d'économie est pris.
        assert_eq!(
            src.matches(
                "let game = (dh.vl_c.w & DL_ECONOMY) == 0u && (dh.vl_c.w & DL_GAME_LIGHTS) != 0u;"
            )
            .count(),
            2
        );
        // (v521) Sauf pour la face d'un miroir (`DL_MIRROR_FACE`), tout au plus simple.
        assert_eq!(
            src.matches("if (game || spare) && kind != DL_MIRROR_FACE {")
                .count(),
            2
        );
        assert!(src.contains("const DL_MINOR: f32 = 0.1;"));
        assert!(src.contains("let brings = att * ndl * (L.color.r + L.color.g + L.color.b);"));
        assert!(src.contains("let small = L.tint.w > 0.5 && brings < minor;"));
        assert_eq!(src.matches("minor = DL_MINOR * total;").count(), 2);
    }

    /// (v426) L'éclairage différé et le mouvement des ombres des joueurs en une passe
    /// (`dyn_light_moving`, `fs_deferred_moving`) : chaque ligne de calcul de `dyn_light` s'y
    /// retrouve (même lumière), et les conditions de `dl_player_shadowed` (même mouvement). Si
    /// l'un change, l'autre doit suivre.
    #[test]
    fn the_merged_light_pass_keeps_the_light_and_the_shadow_motion() {
        let src = include_str!("shaders/dynlights.wgsl");
        let body = |name: &str| {
            let i = src.find(&format!("fn {name}(")).expect(name);
            let j = src[i..].find("\n}\n").expect(name);
            &src[i..i + j]
        };
        let plain = body("dyn_light");
        let moving = body("dyn_light_moving");
        let shadowed = body("dl_player_shadowed");
        let code = |b: &'static str| {
            b.lines()
                .map(str::trim)
                .filter(|l| !l.is_empty() && !l.starts_with("//") && !l.starts_with("///"))
        };
        for line in code(plain).skip_while(|l| !l.starts_with("var o")) {
            if line == "return o;" {
                continue;
            }
            assert!(moving.contains(line), "dyn_light_moving n'a plus : {line}");
        }
        for needle in [
            "(L.boxes.x | L.boxes.y | L.boxes.w)",
            "if d2 >= r * r || d2 <= 1e-8 {",
            "if dot(n, l) <= 0.0 || (L.dir_type.w > 0.5 && dot(-l, L.dir_type.xyz) < L.cone.x) {",
            "if (L.boxes.x | L.boxes.y) != 0u && dl_box_shadow(L, q, entity, l, d) > 0.5 {",
            "if !entity && L.boxes.w != 0u && dl_ent_shadow(L, dl_frame(L), q, l, d) < 0.5 {",
            "let q = p + n * 0.02;",
            "(dh.vl_c.w & DL_BOX_SHADOWS) == 0u",
        ] {
            assert!(shadowed.contains(needle), "dl_player_shadowed a changé : {needle}");
        }
        for needle in [
            "motion_on && !moving && (L.boxes.x | L.boxes.y | L.boxes.w) != 0u",
            "if d2 < r * r && d2 > 1e-8 {",
            "if dot(n, l) > 0.0 && !(L.dir_type.w > 0.5 && dot(-l, L.dir_type.xyz) < L.cone.x) {",
            "if (L.boxes.x | L.boxes.y) != 0u && dl_box_shadow(L, q, entity, l, d) > 0.5 {",
            "} else if !entity && L.boxes.w != 0u && dl_ent_shadow(L, dl_frame(L), q, l, d) < 0.5 {",
            "let q = p + n * 0.02;",
            "let motion_on = (dh.vl_c.w & DL_BOX_SHADOWS) != 0u;",
        ] {
            assert!(moving.contains(needle), "dyn_light_moving n'a plus : {needle}");
        }
        // La passe à deux images : la lumière de `fs_deferred`, le mouvement de
        // `fs_shadow_motion` (le même 0,02, rien là où il ne garde pas le pixel).
        let def = include_str!("shaders/dyn_deferred.wgsl");
        assert!(def.contains("fn fs_deferred_moving("));
        assert!(def.contains("out.color = opaque_color(lit.o, a, s.b, spec);"));
        assert_eq!(def.matches("vec4<f32>(0.02, 0.0, 0.0, 0.0)").count(), 3);
    }

    /// (v378) « Les lumières ponctuelles, je veux qu'elles chargent de plus loin » : quand il
    /// faut plus de cartes d'ombre que la qualité n'a de cases, l'atlas en a 1024 (plus grand
    /// en qualité Basse, découpé plus fin au-dessus) ; on y passe dès qu'il en manque une, on en
    /// revient quand la moitié suffit depuis un moment ; une lumière du jeu attend sa carte
    /// pour s'allumer (pas d'éclair à travers les murs le temps de la calculer).
    #[test]
    fn many_lights_get_smaller_shadow_tiles() {
        assert_eq!(shadow_layout(0, false), (2048, 128));
        // Basse : les mêmes cases, dans un atlas deux fois plus grand de côté.
        assert_eq!(shadow_layout(0, true), (4096, 128));
        assert_eq!(shadow_layout(1, true), (4096, 128));
        assert_eq!(shadow_layout(2, true), (8192, 256));
        assert_eq!(shadow_layout(3, true), (8192, 256));
        assert_eq!(shadow_layout(9, false), SHADOW_QUALITY[3]);
        for q in 0..4 {
            let (size, tile) = shadow_layout(q, true);
            assert_eq!((size / tile).pow(2), DENSE_SIDE * DENSE_SIDE);
            assert_eq!(shadow_layout(q, false), SHADOW_QUALITY[q as usize]);
        }
        // Une carte graphique qui ne permet qu'un petit atlas : des cases plus petites, jamais
        // minuscules ; et comme avant sans beaucoup de lumières (moins de cases).
        assert_eq!(dense_layout(2048, 128, true, 2048), (2048, 64));
        assert_eq!(dense_layout(2048, 128, true, 256), (256, 16));
        assert_eq!(dense_layout(8192, 1024, false, 4096), (4096, 1024));
        assert_eq!(dense_layout(2048, 128, false, 64), (128, 128));
        // On y passe dès qu'une carte manque ; on y reste tant qu'il en faut plus de la moitié.
        let mut calm = 0;
        assert!(!dense_wanted(false, &mut calm, 256, 256));
        assert!(dense_wanted(false, &mut calm, 257, 256));
        assert!(dense_wanted(true, &mut calm, 129, 256));
        assert_eq!(calm, 0);
        // La moitié suffit : on en revient après `DENSE_HOLD` images de suite, pas avant.
        for _ in 0..DENSE_HOLD {
            assert!(dense_wanted(true, &mut calm, 128, 256));
        }
        assert!(!dense_wanted(true, &mut calm, 128, 256));
        calm = 0;
        for _ in 0..10 {
            dense_wanted(true, &mut calm, 100, 256);
        }
        assert_eq!(calm, 10);
        assert!(dense_wanted(true, &mut calm, 129, 256));
        assert_eq!(calm, 0, "le compte repart");
        // Une lumière du jeu sans sa carte : éteinte (si les cartes se calculent).
        let game = DynLight {
            wait_for_map: true,
            ..Default::default()
        };
        assert!(waits_for_map(&game, true, None));
        assert!(!waits_for_map(&game, true, Some(3)));
        assert!(!waits_for_map(&game, false, None));
        // (v418) Une lumière posée aussi (lyre, projecteur de l'éditeur) ; pas une lumière
        // portée (lampe torche).
        assert!(waits_for_map(&DynLight::default(), true, None));
        assert!(!waits_for_map(&DynLight::default(), true, Some(0)));
        let lamp = DynLight {
            owner: 1,
            ..Default::default()
        };
        assert!(!waits_for_map(&lamp, true, None));
        assert!(pack_light(&DynLight::default(), None, 0, [0.0; 3], [0.0; 4], false, false, false).tint[3] == 0.0,
            "une lumière posée n'est pas une lumière du jeu pour le shader (`DL_MINOR`)");
    }

    /// (v418) « Des projecteurs où la lumière au sol affiche une ombre alors qu'il n'y en a
    /// pas » : une lyre qui a tourné la tête, la tache d'un laser qui a glissé et la lampe torche
    /// refont leur carte sans attendre (la lyre avant la tache) ; une torche dont un bloc voisin
    /// a changé reste dans le budget, une lumière nouvelle dans les premières cartes.
    #[test]
    fn a_light_that_moved_rebakes_its_map_at_once() {
        let mut c = ShadowCache::default();
        c.reset(64);
        let mut lyre = spot(1, [0.5, 149.0, 0.5], [0.0, -1.0, 0.0], 40.0, 11.0);
        let mut dot = spot(2, [3.5, 131.2, 0.5], [0.0, -1.0, 0.0], 0.8, 40.0);
        let torch = DynLight {
            id: 3,
            pos: [6.5, 132.5, 0.5],
            range: 8.0,
            ..Default::default()
        };
        let fresh = spot(4, [9.5, 140.0, 0.5], [0.0, -1.0, 0.0], 20.0, 30.0);
        let mut lamp = spot(5, [12.5, 132.6, 0.5], [0.0, 0.0, -1.0], 30.0, 45.0);
        lamp.owner = 1;
        for l in [&lyre, &dot, &torch, &lamp] {
            baked_slot(&mut c, l, 1.0);
        }
        // À l'image suivante : la lyre et la lampe ont tourné, la tache a glissé, un bloc a
        // changé près de la torche, la lumière nouvelle arrive.
        lyre.dir = [0.3, -0.95, 0.0];
        dot.pos = [3.7, 131.2, 0.5];
        lamp.dir = [0.2, 0.0, -0.98];
        c.slots.get_mut(&3).unwrap().dirty = true;
        let lights = [dot, torch, fresh, lyre, lamp];
        let (mut first, mut again) = (Vec::new(), Vec::new());
        for (i, l) in lights.iter().enumerate() {
            let s = c.request(l, 2).unwrap();
            if !s.baked {
                first.push(i);
            } else if s.dirty {
                again.push(i);
            }
        }
        let urgent = bake_lists(&lights, &c, &mut first, &mut again);
        assert_eq!(urgent, vec![4, 3, 0], "la lampe, la lyre, la tache");
        assert_eq!(first, vec![2], "la lumière nouvelle");
        assert_eq!(again, vec![1], "la torche");
    }

    /// Carte faite (pour la lumière telle qu'elle est) avec une grille qui en voyait `cover`.
    fn baked_slot(c: &mut ShadowCache, l: &DynLight, cover: f32) {
        let s = c.request(l, 1).unwrap();
        s.baked = true;
        s.baked_key = Some(s.key);
        s.cover = cover;
    }

    /// (v217) La lampe torche, au milieu de la grille de blocs mais plus longue qu'elle,
    /// refait sa carte à chaque fois qu'elle bouge ; une lumière posée que la grille ne voit
    /// pas toute garde la sienne en attendant.
    #[test]
    fn a_carried_light_always_rebakes_its_map() {
        let origin = [-64, 40, -64];
        let mut c = ShadowCache::default();
        c.reset(32);
        let mut lamp = spot(9, [0.5, 72.0, 0.5], [0.0, -0.2, -1.0], 128.0, 45.0);
        assert!(
            !grid_covers(origin, &lamp),
            "la grille ne voit pas toute la lampe"
        );
        baked_slot(&mut c, &lamp, 1.0);
        assert!(
            keeps_old_map(&c.slots[&9], &lamp, Some(origin)),
            "sans porteur : gardée"
        );
        lamp.owner = 1;
        assert!(
            !keeps_old_map(&c.slots[&9], &lamp, Some(origin)),
            "portée : refaite"
        );
        let far = spot(10, [300.0, 72.0, 0.5], [0.0, -1.0, 0.0], 20.0, 45.0);
        let s = c.request(&far, 1).unwrap();
        assert!(
            !keeps_old_map(s, &far, Some(origin)),
            "une première carte se calcule"
        );
        baked_slot(&mut c, &far, 0.5);
        assert!(keeps_old_map(&c.slots[&10], &far, Some(origin)));
    }

    /// (v247) « Loin au-dessus ou au-dessous de mon bloc de feuilles, les ombres des blocs ne
    /// se chargent plus » ; « la lumière passe parfois à travers des blocs pleins quand je
    /// m'éloigne et me rapproche » : une carte faite près de la lumière (la grille de blocs la
    /// voit toute) est gardée loin d'elle (la grille ne voit plus ses blocs), même à refaire ;
    /// faite loin, elle est refaite près (la grille en voit bien plus) ; à grille égale, elle
    /// peut être refaite.
    #[test]
    fn a_map_is_only_rebaked_with_a_grid_that_sees_as_much_of_its_light() {
        let light = DynLight {
            id: 3,
            kind: DynKind::Point,
            pos: [0.5, 100.5, 0.5],
            range: 31.7,
            ..Default::default()
        };
        // (v488) Une grille de 96 blocs de haut (64 avant) : les mêmes cas, 32 blocs plus bas.
        let near = [-64, 68, -64];
        let below = [-64, -32, -64];
        let (cn, cb) = (grid_cover(near, &light), grid_cover(below, &light));
        assert!(cn > 0.99 && cb < 0.01, "{cn} {cb}");
        // Un peu plus bas : elle en voit moins, mais encore le cœur.
        let lower = grid_cover([-64, 16, -64], &light);
        assert!(lower < cn && lower > 0.5, "{lower}");
        let mut c = ShadowCache::default();
        c.reset(32);
        baked_slot(&mut c, &light, cn);
        c.slots.get_mut(&3).unwrap().dirty = true;
        assert!(keeps_old_map(&c.slots[&3], &light, Some(below)), "loin : gardée");
        assert!(!keeps_old_map(&c.slots[&3], &light, Some(near)), "près : refaite");
        // Faite loin (le monde chargé loin d'elle) : refaite dès que la grille en voit plus.
        c.slots.get_mut(&3).unwrap().cover = cb;
        assert!(!keeps_old_map(&c.slots[&3], &light, Some(below)), "pas pire : refaite");
        assert!(cn > cb + REBAKE_GAIN);
    }

    /// (v222) Une lumière posée que la grille ne voit pas toute garde sa carte tant qu'elle
    /// ne change pas (des blocs changés près d'elle) ; tournée (un projecteur mis tout droit
    /// vers le bas, loin de la caméra), sa carte d'avant ne vaut plus rien : refaite.
    #[test]
    fn a_turned_light_rebakes_even_out_of_the_grid() {
        let origin = [-64, 40, -64];
        let mut far = spot(10, [300.0, 72.0, 0.5], [0.13, -0.99, -0.08], 20.0, 45.0);
        let mut c = ShadowCache::default();
        c.reset(16);
        baked_slot(&mut c, &far, 1.0);
        c.slots.get_mut(&10).unwrap().dirty = true; // un bloc a changé près d'elle
        assert!(keeps_old_map(&c.slots[&10], &far, Some(origin)));
        far.dir = [0.0, -1.0, 0.0];
        let s = c.request(&far, 2).unwrap();
        assert!(s.dirty && !s.current());
        assert!(!keeps_old_map(s, &far, Some(origin)), "refaite");
    }

    /// (v222) Le repère d'un projecteur tourne avec son cap jusqu'à la verticale, sans
    /// à-coup : 360° sans souci, gobo et carte d'ombre compris.
    #[test]
    fn the_spot_frame_turns_smoothly_down_to_vertical() {
        let cap = 58f32.to_radians();
        let dir = |pitch: f32| {
            let p = pitch.to_radians();
            Vec3::new(cap.sin() * p.cos(), p.sin(), -cap.cos() * p.cos())
        };
        let (r0, _, _) = spot_basis(dir(-60.0));
        for k in 0..3000 {
            let pitch = -60.0 - k as f32 * 0.01; // jusqu'à −89,99°
            let (r, u, f) = spot_basis(dir(pitch));
            assert!((r - r0).length() < 1e-4, "{pitch} : {r} / {r0}");
            assert!(r.dot(u).abs() < 1e-4 && r.dot(f).abs() < 1e-4 && u.dot(f).abs() < 1e-4);
            assert!((r.length() - 1.0).abs() < 1e-4 && (u.length() - 1.0).abs() < 1e-4);
        }
        // Tout à fait vertical : un repère quand même.
        let (r, u, _) = spot_basis(Vec3::NEG_Y);
        assert!(r.is_finite() && u.is_finite() && r.length() > 0.99);
    }

    /// (v496) La marge hors de l'écran des rayons n'est marchée que si elle peut servir : une
    /// image sur deux tant que l'historique tient ; à l'image où il tombe ; plus du tout tant
    /// qu'il tombe image après image (des lyres qui bougent) ; de nouveau dès qu'il tient.
    #[test]
    fn the_rays_do_not_prepare_a_margin_nobody_will_read() {
        // L'historique tient : une image sur deux.
        assert!(vl_margin_now(true, true, 10));
        assert!(!vl_margin_now(true, true, 11));
        // Il tombe une fois : la marge repart avec lui, à cette image, paire ou non.
        assert!(vl_margin_now(false, true, 11));
        assert!(vl_margin_now(false, true, 12));
        // Il tombe à chaque image : jamais.
        for f in 0..100 {
            assert!(!vl_margin_now(false, false, f), "{f}");
        }
        // Une soirée de 3 secondes, puis les lumières s'arrêtent : marchée une fois au début
        // (l'historique tombe), plus du tout pendant, puis une image sur deux.
        let mut was = true;
        let mut marched = Vec::new();
        for f in 0..440u64 {
            let valid = !(1..=432).contains(&f);
            if vl_margin_now(valid, std::mem::replace(&mut was, valid), f) {
                marched.push(f);
            }
        }
        assert_eq!(marched, vec![0, 1, 434, 436, 438]);
        // La marche de la marge est bien commandée par là (et rien d'autre).
        let src: String = include_str!("lights.rs").split_whitespace().collect();
        assert_eq!(
            src.matches("letmargin_now=self.vl_margin_lights&&vl_margin_now(")
                .count(),
            2
        );
    }

    /// (v223) Les rayons repris d'une image à l'autre : l'échantillon de la marche visite tout
    /// son carré en huit images (moyenne au centre), et la marge autour de l'écran reçoit les
    /// lumières posées à rayons qui la touchent, pas les lumières portées.
    #[test]
    fn the_rays_prepare_a_margin_around_the_screen() {
        let pts: Vec<(f32, f32)> = (0..8).map(vl_jitter).collect();
        let sum = pts.iter().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        let mean = (sum.0 / 8.0, sum.1 / 8.0);
        assert!(mean.0.abs() < 0.07 && mean.1.abs() < 0.07, "{mean:?}");
        assert!(pts.iter().all(|p| p.0.abs() <= 0.5 && p.1.abs() <= 0.5));
        for q in [0.0f32, 0.5] {
            assert!(pts.iter().any(|p| (p.0.abs() <= 0.25) == (q == 0.0)));
        }
        assert_eq!(vl_margin((400, 225)), (24, 14));
        // Une caméra vers −z ; un projecteur à rayons juste à droite du champ (dans la
        // marge), un autre porté au même endroit, un troisième derrière la caméra.
        let proj = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05);
        let eye = Vec3::new(0.0, 64.0, 0.0);
        let vp = proj * Mat4::look_to_rh(eye, Vec3::NEG_Z, Vec3::Y);
        let mut side = spot(1, [0.0, 64.0, 0.0], [0.0, -1.0, 0.0], 3.0, 30.0);
        let half_h = (75f32.to_radians() * 0.5).tan() * 16.0 / 9.0;
        // Hors de l'écran, juste au-delà de son bord droit (dans la marge), à 30 blocs.
        side.pos = [30.0 * half_h * 1.08 + 1.5, 64.0, -30.0];
        side.beam = 1.0;
        let mut held = side;
        held.id = 2;
        held.owner = 1;
        let mut behind = side;
        behind.id = 3;
        behind.pos = [0.0, 64.0, 40.0];
        let lights = [side, held, behind];
        let mut tiles = vec![0u32; ((TILES_X * TILES_Y + 1) * WORDS) as usize];
        bin_tiles(&lights, vp, eye, &mut tiles);
        let m = (TILES_X * TILES_Y * WORDS) as usize;
        assert_eq!(tiles[m] & 0b111, 0b001, "{:b}", tiles[m]);
        let on_screen: u32 = tiles[..m].iter().fold(0, |a, w| a | w);
        assert_eq!(on_screen & 1, 0, "hors de l'écran");
    }

    /// (v496) « Cette même logique même sur des choses en mouvement » : une lyre n'est rangée
    /// que dans les tuiles de l'écran et les tranches de distance où passe son faisceau
    /// (`beam_balls`), bien moins que dans la boule qui l'entoure ; et jamais une tuile ni une
    /// tranche oubliée : tout point à sa portée, dans son cône et à l'écran la trouve dans les
    /// deux (la même image). Un projecteur large et une lumière ponctuelle : comme avant.
    #[test]
    fn a_narrow_beam_is_binned_only_where_it_passes() {
        let proj = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05);
        let eye = Vec3::new(3.0, 64.0, -2.0);
        let look = Vec3::new(0.2, -0.1, -1.0).normalize();
        let vp = proj * Mat4::look_to_rh(eye, look, Vec3::Y);
        let right = look.cross(Vec3::Y).normalize();
        let up = right.cross(look);
        let bit = |tiles: &[u32], base: usize| tiles[base] & 1 != 0;
        let tile_of = |p: Vec3| -> Option<usize> {
            let c = vp * p.extend(1.0);
            if c.w <= 0.05 {
                return None;
            }
            let (x, y) = (c.x / c.w, c.y / c.w);
            if x.abs() >= 1.0 || y.abs() >= 1.0 {
                return None;
            }
            let tx = (((x * 0.5 + 0.5) * TILES_X as f32) as u32).min(TILES_X - 1);
            let ty = (((0.5 - y * 0.5) * TILES_Y as f32) as u32).min(TILES_Y - 1);
            Some(((ty * TILES_X + tx) * WORDS) as usize)
        };
        let zbin_of = |p: Vec3| {
            let k = ((p.distance(eye) / Z_BIN_SIZE) as usize).min(Z_BINS as usize - 1);
            ((TILES_X * TILES_Y + 1) * WORDS) as usize + k * WORDS as usize
        };
        let lit_tiles = |tiles: &[u32]| {
            (0..(TILES_X * TILES_Y) as usize)
                .filter(|t| bit(tiles, t * WORDS as usize))
                .count()
        };
        let mut seen_points = 0;
        // Des faisceaux qui traversent l'écran en biais, vers la caméra, qui s'en éloignent,
        // qui partent de derrière elle ; de 6 à 60° d'ouverture.
        let beams = [
            (
                eye + look * 40.0 - right * 25.0 + up * 12.0,
                right * 1.0 - up * 0.3 + look * 0.1,
                40.0,
                11.0,
            ),
            (
                eye + look * 55.0 + right * 10.0 + up * 15.0,
                -look - up * 0.25 - right * 0.2,
                60.0,
                22.0,
            ),
            (
                eye + look * 8.0 - up * 3.0,
                look + right * 0.4 + up * 0.2,
                45.0,
                6.0,
            ),
            (
                eye - look * 6.0 + right * 2.0,
                look * 1.0 + up * 0.1,
                50.0,
                45.0,
            ),
            (
                eye + look * 30.0 + up * 20.0,
                -up + right * 0.05,
                40.0,
                60.0,
            ),
            (eye + look * 20.0 - right * 30.0, right, 73.0, 16.0),
        ];
        for (k, &(pos, dir, range, outer)) in beams.iter().enumerate() {
            let l = spot(1, pos.to_array(), dir.to_array(), range, outer);
            let mut tiles = vec![0u32; TILE_WORDS];
            bin_tiles(&[l], vp, eye, &mut tiles);
            // Tout ce qu'il éclaire : à sa portée, dans son cône.
            let d = dir.normalize();
            let u1 = d.any_orthonormal_vector();
            let u2 = d.cross(u1);
            let theta = (outer * 0.5).to_radians();
            for ir in 1..=40 {
                let rho = range * ir as f32 / 40.0 * 0.9999;
                for ia in 0..=6 {
                    let phi = theta * ia as f32 / 6.0 * 0.9999;
                    for ip in 0..12 {
                        let psi = ip as f32 * std::f32::consts::TAU / 12.0;
                        let p = pos
                            + (d * phi.cos() + (u1 * psi.cos() + u2 * psi.sin()) * phi.sin()) * rho;
                        let Some(t) = tile_of(p) else { continue };
                        seen_points += 1;
                        assert!(bit(&tiles, t), "faisceau {k} : tuile oubliée en {p}");
                        assert!(
                            bit(&tiles, zbin_of(p)),
                            "faisceau {k} : tranche oubliée en {p}"
                        );
                    }
                }
            }
            // Bien moins de tuiles que la boule qui l'entoure (un faisceau étroit).
            let (c, r) = bounding_sphere(&l);
            let ball = DynLight {
                id: 1,
                pos: c.to_array(),
                range: r,
                ..Default::default()
            };
            let mut whole = vec![0u32; TILE_WORDS];
            bin_tiles(&[ball], vp, eye, &mut whole);
            let (a, b) = (lit_tiles(&tiles), lit_tiles(&whole));
            assert!(a <= b, "faisceau {k} : {a} tuiles pour {b}");
            // (Les deux qui traversent l'écran de côté ; un faisceau qui arrive sur la caméra
            // ou en part couvre l'écran, comme sa boule.)
            if k == 0 {
                assert!(a * 3 < b, "faisceau {k} : {a} tuiles pour {b}");
            }
            // (Le dernier passe tout près de la caméra, long de 73 blocs : les deux tiers.)
            if k == 5 {
                assert!(a * 3 < b * 2, "faisceau {k} : {a} tuiles pour {b}");
            }
        }
        assert!(seen_points > 5_000, "{seen_points}");
        // Un projecteur large, une lumière ponctuelle : par leur boule entière, comme avant.
        let mut balls = [(Vec3::ZERO, 0.0); BEAM_BALLS];
        let wide = spot(1, [0.0, 70.0, -30.0], [0.0, -1.0, 0.0], 30.0, 90.0);
        assert_eq!(beam_balls(&wide, &mut balls), 0);
        let point = DynLight {
            pos: [0.0, 70.0, -30.0],
            range: 30.0,
            ..Default::default()
        };
        assert_eq!(beam_balls(&point, &mut balls), 0);
        // Les boules d'un faisceau de 11° : petites (la plus grosse fait moins du quart de la
        // boule qui l'entoure), à peine au-delà d'elle, et la dernière va jusqu'à sa portée.
        let l = spot(1, [0.0, 70.0, 0.0], [1.0, 0.0, 0.0], 40.0, 11.0);
        assert_eq!(beam_balls(&l, &mut balls), BEAM_BALLS);
        let (c, r) = bounding_sphere(&l);
        for (bc, br) in balls {
            assert!(bc.distance(c) + br <= r * 1.15, "{bc} {br}");
            assert!(br < 0.25 * r, "{br} pour {r}");
        }
        let (bc, br) = balls[BEAM_BALLS - 1];
        assert!(bc.x + br >= 40.0, "{bc} {br}");
    }

    /// (v378) « 200 FPS avec les lumières ponctuelles » : une lumière n'est rangée que dans
    /// les tuiles de l'écran et les tranches de distance où elle peut toucher quelque chose
    /// (avant : dans toutes les tuiles dès que la caméra était à moins de 1,74 fois sa portée) ;
    /// et jamais une tuile ni une tranche oubliée : tout point de l'écran à sa portée la trouve
    /// dans les deux (la même image).
    #[test]
    fn a_light_is_binned_only_where_it_can_reach() {
        let proj = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05);
        let eye = Vec3::new(3.0, 64.0, -2.0);
        let look = Vec3::new(0.3, -0.1, -1.0).normalize();
        let vp = proj * Mat4::look_to_rh(eye, look, Vec3::Y);
        let right = look.cross(Vec3::Y).normalize();
        let at = |id: u64, p: Vec3, range: f32| DynLight {
            id,
            pos: p.to_array(),
            range,
            ..Default::default()
        };
        let lights = [
            // Sur le côté droit, tout près (à 10 blocs, portée 8) : la droite de l'écran.
            at(1, eye + right * 10.0 + look * 3.0, 8.0),
            // Derrière la caméra, hors de portée.
            at(2, eye - look * 12.0, 8.0),
            // Derrière, mais la caméra est dans sa portée : tout l'écran.
            at(3, eye - look * 5.0, 8.0),
            // Loin devant (à 60 blocs, portée 6).
            at(4, eye + look * 60.0, 6.0),
        ];
        let mut tiles = vec![0u32; TILE_WORDS];
        bin_tiles(&lights, vp, eye, &mut tiles);
        let has = |tx: u32, ty: u32, i: usize| {
            tiles[((ty * TILES_X + tx) * WORDS) as usize + i / 32] & (1 << (i % 32)) != 0
        };
        let count = |i: usize| {
            (0..TILES_Y)
                .flat_map(|ty| (0..TILES_X).map(move |tx| (tx, ty)))
                .filter(|&(tx, ty)| has(tx, ty, i))
                .count()
        };
        let all = (TILES_X * TILES_Y) as usize;
        assert!(count(0) > 0 && count(0) < all / 2, "{}", count(0));
        assert!(has(TILES_X - 1, TILES_Y / 2, 0) && !has(0, TILES_Y / 2, 0));
        assert_eq!(count(1), 0);
        assert_eq!(count(2), all);
        assert!(count(3) > 0 && count(3) < 40, "{}", count(3));
        // Tranches de distance : de sa distance moins sa portée à sa distance plus sa portée.
        let bins = ((TILES_X * TILES_Y + 1) * WORDS) as usize;
        let in_bin = |k: u32, i: usize| tiles[bins + (k * WORDS) as usize + i / 32] & (1 << (i % 32)) != 0;
        let span = |i: usize| (0..Z_BINS).filter(|k| in_bin(*k, i)).collect::<Vec<_>>();
        assert_eq!(span(3), (13..=16).collect::<Vec<_>>(), "de 53,5 à 66,5 blocs");
        assert_eq!(span(2), (0..=3).collect::<Vec<_>>(), "de 0 à 13,5 blocs");
        // Au-delà de la dernière tranche : dans la dernière.
        let far = [at(9, eye + look * 400.0, 6.0)];
        bin_tiles(&far, vp, eye, &mut tiles);
        assert!(tiles[bins + ((Z_BINS - 1) * WORDS) as usize] & 1 != 0);
        assert!(tiles[bins + ((Z_BINS - 2) * WORDS) as usize] & 1 == 0);
        // Jamais d'oubli : des lumières au hasard, des points au hasard dans le champ ; un point
        // à portée d'une lumière la trouve dans sa tuile et dans sa tranche.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 40) as f32 / (1u64 << 24) as f32
        };
        let many: Vec<DynLight> = (0..200)
            .map(|i| {
                let p = eye + Vec3::new(rnd() - 0.5, (rnd() - 0.5) * 0.4, rnd() - 0.5) * 120.0;
                at(i, p, 2.0 + rnd() * 14.0)
            })
            .collect();
        bin_tiles(&many, vp, eye, &mut tiles);
        let (mut reached, mut listed) = (0usize, 0usize);
        let up = right.cross(look);
        let (th, tw) = ((75f32.to_radians() * 0.5).tan(), (75f32.to_radians() * 0.5).tan() * 16.0 / 9.0);
        for _ in 0..4000 {
            let (u, v, depth) = (rnd(), rnd(), 0.2 + rnd() * rnd() * 100.0);
            let dir = look + right * ((u * 2.0 - 1.0) * tw) + up * ((1.0 - v * 2.0) * th);
            let p = eye + dir * depth;
            let c = vp * Vec4::from((p, 1.0));
            let (su, sv) = (c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
            assert!((su - u).abs() < 1e-3 && (sv - v).abs() < 1e-3);
            let tx = ((u * TILES_X as f32) as u32).min(TILES_X - 1);
            let ty = ((v * TILES_Y as f32) as u32).min(TILES_Y - 1);
            let k = ((p.distance(eye) / Z_BIN_SIZE) as u32).min(Z_BINS - 1);
            for (i, l) in many.iter().enumerate() {
                let tile = tiles[((ty * TILES_X + tx) * WORDS) as usize + i / 32] & (1 << (i % 32)) != 0;
                let bin = tiles[bins + (k * WORDS) as usize + i / 32] & (1 << (i % 32)) != 0;
                listed += (tile && bin) as usize;
                if p.distance(Vec3::from(l.pos)) < l.range {
                    reached += 1;
                    assert!(tile && bin, "lumière {i} oubliée en {p:?} (tuile {tile}, tranche {bin})");
                }
            }
        }
        assert!(reached > 500, "{reached}");
        // Et peu de lumières de trop : moins de quatre parcourues pour une qui touche.
        assert!(listed < reached * 4, "{listed} parcourues pour {reached} à portée");
        // Le shader lit les mêmes tranches.
        let src = include_str!("shaders/dynlights.wgsl");
        assert!(src.contains(&format!("const DL_ZBINS: u32 = {Z_BINS}u;")));
        assert!(src.contains(&format!("const DL_ZBIN_SIZE: f32 = {Z_BIN_SIZE:.1};")));
        assert!(src.contains("dtiles[base + w] & dtiles[zbin + w]"));
    }

    /// (v488) « La lumière des projecteurs ne doit pas passer à travers la télé » : le rectangle
    /// d'un écran arrête un rayon qui le traverse, de face comme de dos, pas celui qui passe à
    /// côté ou lui tourne le dos ; ses lignes pour les shaders (milieu marqué d'un 1, demi-côtés
    /// avec l'inverse du carré de leur longueur), huit écrans au plus, le reste à zéro ; et les
    /// deux shaders font le même calcul sur les mêmes lignes.
    #[test]
    fn a_video_screen_is_a_rectangle_that_stops_light() {
        // Un écran géant debout (32 × 18), son milieu en (10, 9, 0), face à −X.
        let tv = LightPanel {
            center: [10.0, 9.0, 0.0],
            half_right: [0.0, 0.0, 16.0],
            half_up: [0.0, 9.0, 0.0],
        };
        let from = Vec3::new(0.0, 5.0, 2.0);
        assert_eq!(tv.hit(from, Vec3::X), Some(10.0));
        assert_eq!(tv.hit(Vec3::new(25.0, 5.0, 2.0), -Vec3::X), Some(15.0));
        assert_eq!(tv.hit(from, -Vec3::X), None, "dos à lui");
        assert_eq!(tv.hit(from, Vec3::Y), None, "le long de lui");
        assert_eq!(
            tv.hit(Vec3::new(0.0, 5.0, 16.5), Vec3::X),
            None,
            "à côté de son bord"
        );
        assert_eq!(
            tv.hit(Vec3::new(0.0, 18.5, 2.0), Vec3::X),
            None,
            "au-dessus"
        );
        assert!(
            tv.hit(Vec3::new(0.0, 17.9, -15.9), Vec3::X).is_some(),
            "dans son coin"
        );
        assert_eq!(tv.bounds(), ([10, 0, -16], [10, 18, 16]));
        let rows = panel_rows(&[tv]);
        assert_eq!(rows[0][0], [10.0, 9.0, 0.0, 1.0]);
        assert_eq!(rows[1][0], [0.0, 0.0, 16.0, 1.0 / 256.0]);
        assert_eq!(rows[2][0], [0.0, 9.0, 0.0, 1.0 / 81.0]);
        assert_eq!(rows[0][1], [0.0; 4], "la liste s'arrête là");
        // Au plus `MAX_PANELS`.
        let many = vec![tv; MAX_PANELS + 3];
        assert!(panel_rows(&many)[0].iter().all(|r| r[3] == 1.0));
        // Les mêmes tableaux dans l'en-tête des lumières et dans celui des cartes d'ombre.
        assert_eq!(MAX_PANELS, 8);
        let lit = include_str!("shaders/dynlights.wgsl");
        let bake = include_str!("shaders/shadow_bake.wgsl");
        for src in [lit, bake] {
            for line in [
                "panel_c: array<vec4<f32>, 8>,",
                "panel_r: array<vec4<f32>, 8>,",
                "panel_u: array<vec4<f32>, 8>,",
            ] {
                assert_eq!(src.matches(line).count(), 1, "{line}");
            }
            assert!(src.contains("* r.w <= 1.0 && abs(dot(h, u.xyz)) * u.w <= 1.0"));
        }
        // La carte d'ombre et la carte de teinte s'arrêtent à l'écran ; chaque point éclairé le
        // cherche, à la suite de son ombre.
        assert_eq!(
            bake.matches("panel_stop(j.pos_range.xyz, d, range)")
                .count(),
            2
        );
        assert!(lit.contains("att *= dl_panels(L.pos_range.xyz, p + n * 0.02);"));
    }

    /// (v488) L'ombre de contact (`dl_contact`) : l'éclairage différé (avec la grille de blocs)
    /// suit la fin du trajet de la lumière ; les autres shaders (sans la grille) ont la carte
    /// seule ; elle n'est demandée ni pour un joueur ni là où la lumière apporte trop peu.
    #[test]
    fn the_contact_shadow_is_followed_in_the_block_grid() {
        let lit = include_str!("shaders/dynlights.wgsl");
        let grid = include_str!("shaders/dynlights_glass.wgsl");
        let none = include_str!("shaders/dynlights_glass_off.wgsl");
        let sig = "fn dl_contact(L: DynLight, p: vec3<f32>, n: vec3<f32>, lift: f32) -> f32 {";
        assert_eq!(grid.matches(sig).count(), 1);
        assert_eq!(none.matches(sig).count(), 1);
        assert!(none
            .split(sig)
            .nth(1)
            .unwrap()
            .trim_start()
            .starts_with("return 1.0;"));
        // Après la carte et le bord exact, pour ce qui reste éclairé ; et quand la recherche
        // des ombres douces n'a rien vu.
        assert_eq!(
            lit.matches("dl_contact(L, p, n, 0.01 + 1.2 * texel)")
                .count(),
            2
        );
        assert!(lit.contains("if contact && vis > 0.0 {"));
        // (v496) Sauf pour une lumière qui prend le bord de son ombre à sa carte (économie).
        assert!(lit.contains(
            "att * L.color.w > 0.003 && !one_read, d, !entity && !map_edge, !map_edge);"
        ));
        // Les deux shaders complets se lisent (comme au lancement du jeu).
        use wgpu::naga;
        for src in [
            with_dynlights_glass(include_str!("shaders/dyn_deferred.wgsl")),
            with_dynlights(include_str!("shaders/volumetric.wgsl")),
        ] {
            let module = naga::front::wgsl::parse_str(&src).expect("WGSL");
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .expect("shader valide");
        }
    }

    #[test]
    fn gpu_layouts_match_the_shader() {
        use wgpu::naga;
        let src = with_dynlights(include_str!("shaders/volumetric.wgsl"));
        let module = naga::front::wgsl::parse_str(&src).expect("WGSL");
        let size = |name: &str| {
            let t = module
                .types
                .iter()
                .find(|(_, t)| t.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("{name}"));
            t.1.inner.size(module.to_ctx()) as usize
        };
        assert_eq!(size("DynLight"), std::mem::size_of::<GpuLight>());
        assert_eq!(size("DynHeader"), std::mem::size_of::<GpuHeader>());
        // (v223) L'image des rayons d'une image à l'autre, dans les deux shaders.
        assert_eq!(size("VlFrame"), std::mem::size_of::<VlFrameGpu>());
        let comp = naga::front::wgsl::parse_str(include_str!("shaders/vl_composite.wgsl"))
            .expect("WGSL de la recomposition");
        let vf = comp
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("VlFrame"))
            .unwrap();
        assert_eq!(
            vf.1.inner.size(comp.to_ctx()) as usize,
            std::mem::size_of::<VlFrameGpu>()
        );
        let bake = naga::front::wgsl::parse_str(include_str!("shaders/shadow_bake.wgsl")).unwrap();
        let job = bake
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("BakeJob"))
            .unwrap();
        assert_eq!(
            job.1.inner.size(bake.to_ctx()) as usize,
            std::mem::size_of::<BakeJob>()
        );
    }

    #[test]
    fn cube_faces_cover_every_direction_and_map_back_to_themselves() {
        // Chaque direction tombe dans la face qui la regarde, au milieu de sa case : le
        // calcul (repère de la face) et la lecture (choix de la face) sont d'accord.
        for i in 0..2000 {
            let a = i as f32 * 0.7548777;
            let b = i as f32 * 0.5698403;
            let d = Vec3::new(a.sin() * b.cos(), (a * 1.3).cos(), b.sin() + 0.01).normalize();
            let f = cube_face(d);
            let (r, u, fw) = face_basis(f);
            let z = fw.dot(d);
            assert!(z > 0.0, "{d:?} face {f}");
            let ndc = Vec3::new(r.dot(d), u.dot(d), 0.0) / z;
            assert!(
                ndc.x.abs() <= 1.0 + 1e-5 && ndc.y.abs() <= 1.0 + 1e-5,
                "{d:?} {ndc:?}"
            );
            // Direction refaite depuis la case, comme le calcul de la carte.
            let back = (fw + r * ndc.x + u * ndc.y).normalize();
            assert!(back.distance(d) < 1e-4);
        }
        // Repères orthonormés (droite × haut = ± avant).
        for f in 0..6 {
            let (r, u, fw) = face_basis(f);
            assert!(r.dot(u).abs() < 1e-6 && r.dot(fw).abs() < 1e-6 && u.dot(fw).abs() < 1e-6);
            assert!((r.cross(u).abs() - fw.abs()).length() < 1e-6);
        }
    }

    #[test]
    fn a_spot_cone_fits_in_its_shadow_map_and_its_bounding_sphere() {
        for outer in [5.0f32, 35.0, 90.0, 119.0] {
            let l = spot(1, [3.0, 70.0, -2.0], [0.3, -1.0, 0.2], 12.0, outer);
            let (kind, tan_half) = shadow_shape(&l);
            assert_eq!(kind, 1);
            let d = unit_dir(l.dir);
            let (s, u, f) = spot_basis(d);
            let (c, r) = bounding_sphere(&l);
            let half = (outer * 0.5).to_radians();
            for k in 0..64 {
                let phi = k as f32 / 64.0 * std::f32::consts::TAU;
                // Bord du cône, au bout de la portée.
                let dir =
                    (f * half.cos() + (s * phi.cos() + u * phi.sin()) * half.sin()).normalize();
                let ndc = Vec3::new(s.dot(dir), u.dot(dir), 0.0) / (f.dot(dir) * tan_half);
                assert!(ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0, "{outer} {ndc:?}");
                let tip = Vec3::from(l.pos) + dir * l.range;
                assert!(
                    tip.distance(c) <= r + 1e-3,
                    "{outer} : bord hors de la sphère"
                );
            }
            assert!(Vec3::from(l.pos).distance(c) <= r + 1e-3);
        }
        // Très large : ombres en cube.
        assert_eq!(
            shadow_shape(&spot(1, [0.0; 3], [0.0, -1.0, 0.0], 8.0, 150.0)).0,
            2
        );
    }

    #[test]
    fn lights_only_touch_the_screen_tiles_they_cover() {
        let eye = Vec3::new(0.0, 70.0, 0.0);
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05)
            * Mat4::look_to_rh(eye, Vec3::NEG_Z, Vec3::Y);
        let lights = [
            // Devant, à droite.
            DynLight {
                id: 1,
                pos: [6.0, 70.0, -20.0],
                range: 2.0,
                ..Default::default()
            },
            // Derrière la caméra : hors champ.
            DynLight {
                id: 2,
                pos: [0.0, 70.0, 30.0],
                range: 3.0,
                ..Default::default()
            },
            // Caméra dedans : tout l'écran.
            DynLight {
                id: 3,
                pos: [0.5, 70.0, 0.5],
                range: 4.0,
                ..Default::default()
            },
        ];
        let mut tiles = vec![0u32; (TILES_X * TILES_Y * WORDS) as usize];
        bin_tiles(&lights, vp, eye, &mut tiles);
        let has = |tx: u32, ty: u32, i: u32| {
            tiles[((ty * TILES_X + tx) * WORDS + i / 32) as usize] & (1 << (i % 32)) != 0
        };
        let count = |i: u32| {
            (0..TILES_Y)
                .flat_map(|ty| (0..TILES_X).map(move |tx| (tx, ty)))
                .filter(|&(tx, ty)| has(tx, ty, i))
                .count()
        };
        // La lumière 0 : quelques tuiles à droite du centre, à mi-hauteur.
        let n0 = count(0);
        assert!(n0 > 0 && n0 < 60, "{n0}");
        assert!(has(TILES_X / 2 + 3, TILES_Y / 2, 0));
        assert!(!has(2, TILES_Y / 2, 0));
        assert_eq!(count(1), 0);
        assert_eq!(count(2), (TILES_X * TILES_Y) as usize);
        // Le point projeté est bien dans une tuile marquée (même convention que le shader :
        // y vers le bas).
        let c = vp * Vec4::new(6.0, 70.0, -20.0, 1.0);
        let (u, v) = (c.x / c.w * 0.5 + 0.5, 0.5 - c.y / c.w * 0.5);
        assert!(has(
            (u * TILES_X as f32) as u32,
            (v * TILES_Y as f32) as u32,
            0
        ));
    }

    #[test]
    fn the_shadow_atlas_reuses_places_and_rebakes_only_what_changed() {
        let mut c = ShadowCache::default();
        c.reset(16);
        let mut point = DynLight {
            id: 7,
            pos: [1.0, 2.0, 3.0],
            ..Default::default()
        };
        let s = spot(8, [10.0, 70.0, 0.0], [0.0, -1.0, 0.0], 12.0, 40.0);
        // Premier calcul : 6 cases pour le cube, 1 pour le projecteur.
        let t_point = c
            .request(&point, 1)
            .map(|s| (s.tile, s.count, s.dirty))
            .unwrap();
        assert_eq!((t_point.1, t_point.2), (6, true));
        let t_spot = c.request(&s, 1).map(|s| (s.tile, s.count)).unwrap();
        assert_eq!(t_spot.1, 1);
        for sl in c.slots.values_mut() {
            sl.baked = true;
            sl.dirty = false;
        }
        // Rien n'a bougé : rien à refaire, même place.
        assert_eq!(
            c.request(&point, 2).map(|s| (s.tile, s.dirty)),
            Some((t_point.0, false))
        );
        // La lumière bouge : à refaire, même place.
        point.pos[0] += 0.5;
        assert_eq!(
            c.request(&point, 3).map(|s| (s.tile, s.dirty)),
            Some((t_point.0, true))
        );
        c.slots.get_mut(&7).unwrap().dirty = false;
        // Un bloc change loin d'elle : rien ; près d'elle : à refaire.
        c.invalidate(&[([100, 60, 100], [108, 68, 108])]);
        assert!(!c.slots[&7].dirty);
        assert!(!c.slots[&8].dirty);
        c.invalidate(&[([0, 0, 0], [8, 8, 8])]);
        assert!(c.slots[&7].dirty);
        assert!(!c.slots[&8].dirty, "le projecteur est loin");
        // Atlas plein : la lumière qui n'a rien demandé depuis le plus longtemps laisse sa
        // place.
        let others: Vec<DynLight> = (0..3)
            .map(|k| DynLight {
                id: 100 + k,
                ..Default::default()
            })
            .collect();
        assert!(c.request(&others[0], 4).is_some()); // 6 + 1 + 6 = 13 cases
        assert!(
            c.request(&others[1], 5).is_some(),
            "place reprise à une ancienne"
        );
        assert!(c.slots.len() <= 3);
        let used = c.used.iter().filter(|u| **u).count();
        let want: u32 = c.slots.values().map(|s| s.count).sum();
        assert_eq!(
            used as u32, want,
            "cases occupées = cases des lumières gardées"
        );
        // (v247) Des lumières posées : leurs cartes restent, même longtemps sans les voir ;
        // portées, elles partent.
        let kept = c.slots.len();
        c.sweep(1000, 120);
        assert_eq!(c.slots.len(), kept, "lumières posées : cartes gardées");
        for s in c.slots.values_mut() {
            s.placed = false;
        }
        c.sweep(1000, 120);
        assert!(c.slots.is_empty());
        assert!(c.used.iter().all(|u| !u));
    }

    #[test]
    fn a_block_change_marks_only_its_brick() {
        use crate::rt::VOX;
        let n = (VOX[0] * VOX[1] * VOX[2]) as usize;
        let origin = [-64, 32, 16];
        let mut ids = vec![0u16; n];
        let a = brick_hashes(origin, &ids);
        assert_eq!(a.len(), (VOX[0] / 8 * VOX[1] / 8 * VOX[2] / 8) as usize);
        // Un bloc posé en (x, y, z) de la grille ; la lumière du ciel seule ne compte pas.
        let (x, y, z) = (13usize, 40usize, 100usize);
        ids[x + VOX[0] as usize * (y + VOX[1] as usize * z)] = 0x0005;
        ids[1 + VOX[0] as usize * (2 + VOX[1] as usize * 3)] = 0xf000;
        let b = brick_hashes(origin, &ids);
        let (ch, entered) = changed_bricks(&a, &b);
        assert!(entered.is_empty(), "la grille n'a pas bougé");
        assert_eq!(ch.len(), 1);
        let (lo, hi) = ch[0];
        let w = [
            origin[0] + x as i32,
            origin[1] + y as i32,
            origin[2] + z as i32,
        ];
        assert!(
            (0..3).all(|k| lo[k] <= w[k] && w[k] < hi[k]),
            "{lo:?} {hi:?} {w:?}"
        );
    }

    /// (v419) La boîte d'un projecteur est celle de son cône : elle contient tout ce qu'il
    /// éclaire (des points au hasard dans son cône) et bien moins que sa sphère ; une lyre étroite
    /// vers le bas, une colonne de sa largeur ; une lumière ponctuelle (ou un cône de 180° et
    /// plus), sa sphère ; les six faces d'une carte cubique, ensemble, la sphère.
    #[test]
    fn a_spot_light_box_is_its_cone() {
        let p = Vec3::new(10.0, 149.0, -5.0);
        let (lo, hi) = light_box(p, -Vec3::Y, 40.0, Some(5.5f32.to_radians()));
        let w = 40.0 * 5.5f32.to_radians().sin();
        assert!((lo - Vec3::new(p.x - w, p.y - 40.0, p.z - w)).abs().max_element() < 1e-3, "{lo}");
        assert!((hi - Vec3::new(p.x + w, p.y, p.z + w)).abs().max_element() < 1e-3, "{hi}");
        let mut seed = 99u64;
        let mut rnd = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % 100_000) as f32 / 100_000.0
        };
        for _ in 0..200 {
            let dir = Vec3::new(rnd() - 0.5, rnd() - 0.5, rnd() - 0.5).normalize();
            let half = (rnd() * 80.0 + 1.0).to_radians();
            let (lo, hi) = light_box(p, dir, 30.0, Some(half));
            let sphere = 60.0f32.powi(3);
            let size = hi - lo;
            assert!(size.x * size.y * size.z < sphere + 1.0);
            // Un repère autour de l'axe : des points du cône, jusqu'à son bord, à toute distance.
            let side = dir.any_orthonormal_vector();
            let up = dir.cross(side);
            for _ in 0..50 {
                let a = rnd() * half;
                let turn = rnd() * std::f32::consts::TAU;
                let u = dir * a.cos() + (side * turn.cos() + up * turn.sin()) * a.sin();
                let q = p + u * 30.0 * rnd().sqrt();
                assert!(q.cmpge(lo - 1e-3).all() && q.cmple(hi + 1e-3).all(), "{q} hors de {lo} {hi}");
            }
        }
        let point = DynLight { pos: p.into(), range: 12.0, ..Default::default() };
        assert_eq!(dyn_light_box(&point), (p - Vec3::splat(12.0), p + Vec3::splat(12.0)));
        let wide = DynLight { kind: DynKind::Spot, outer_deg: 200.0, ..point };
        assert_eq!(dyn_light_box(&wide), dyn_light_box(&point));
        // Les six faces d'une carte cubique : toute la sphère, ensemble.
        let (mut lo, mut hi) = (p, p);
        for f in 0..6 {
            let (_, _, fwd) = face_basis(f);
            let b = light_box(p, fwd, 12.0, Some(std::f32::consts::SQRT_2.atan()));
            lo = lo.min(b.0);
            hi = hi.max(b.1);
        }
        assert!((lo - (p - Vec3::splat(12.0))).abs().max_element() < 1e-3 && (hi - (p + Vec3::splat(12.0))).abs().max_element() < 1e-3);
    }

    /// (v374) Un envoi des lumières ne dit à l'anticrénelage que ce qui a changé : rien pour la
    /// même liste, même dans un autre ordre ; la boîte d'une lumière ajoutée ou retirée ; pour
    /// une lumière déplacée, celle d'avant et celle de maintenant ; un réglage commun : tout.
    #[test]
    fn only_the_lights_that_changed_are_reported() {
        let light = |id: u64, x: f32, range: f32| DynLight {
            id,
            pos: [x, 64.0, 0.0],
            range,
            ..DynLight::default()
        };
        let (a, b, c) = (light(1, 0.0, 8.0), light(2, 50.0, 4.0), light(3, 90.0, 6.0));
        assert!(changed_light_boxes(&[a, b], &[a, b]).is_empty());
        assert!(changed_light_boxes(&[a, b], &[b, a]).is_empty());
        let around = |l: &DynLight| {
            let p = Vec3::from(l.pos);
            (p - Vec3::splat(l.range), p + Vec3::splat(l.range))
        };
        assert_eq!(changed_light_boxes(&[a, b], &[a, b, c]), vec![around(&c)]);
        assert_eq!(changed_light_boxes(&[a, b, c], &[a, c]), vec![around(&b)]);
        let moved = light(2, 55.0, 4.0);
        assert_eq!(
            changed_light_boxes(&[a, b], &[a, moved]),
            vec![around(&b), around(&moved)]
        );
        assert_eq!(changed_light_boxes(&[], &[]), vec![]);
    }

    #[test]
    fn side_images_are_written_whole() {
        // Rayons (lumière et profondeur de chaque couche), éclairage en demi-résolution :
        // tous les canaux. L'image du monde : sans son alpha.
        assert_eq!(write_mask(VL_FORMAT, None), wgpu::ColorWrites::ALL);
        assert_eq!(write_mask(HALF_LIGHT_FORMAT, None), wgpu::ColorWrites::ALL);
        assert_eq!(write_mask(COLOR_FORMAT, None), wgpu::ColorWrites::COLOR);
        // (v371) Les rayons ajoutés à l'image du monde y mettent leur marque (l'alpha).
        let rays = Some(crate::taa::LIGHT_LAYER);
        assert_eq!(write_mask(COLOR_FORMAT, rays), wgpu::ColorWrites::ALL);
    }

    #[test]
    fn moving_the_grid_redoes_only_what_enters_it() {
        use crate::rt::VOX;
        let [vx, vy, vz] = VOX.map(|v| v as i32);
        // Le même monde vu par deux grilles : la seconde a avancé de 8 blocs en x.
        let world = |x: i32, y: i32, z: i32| ((x * 7 + y * 13 + z * 3).rem_euclid(5) as u16) * 2;
        let grid = |o: [i32; 3]| {
            let mut ids = Vec::with_capacity((vx * vy * vz) as usize);
            for z in 0..vz {
                for y in 0..vy {
                    for x in 0..vx {
                        ids.push(world(o[0] + x, o[1] + y, o[2] + z));
                    }
                }
            }
            ids
        };
        let o = [-40, 64, 24];
        let o2 = [o[0] + 8, o[1], o[2]];
        let a = brick_hashes(o, &grid(o));
        let b = brick_hashes(o2, &grid(o2));
        let (changed, ch) = changed_bricks(&a, &b);
        // Seulement la tranche qui entre (aucun bloc n'a changé, rien de ce qui sort) ; (v496)
        // à part de ce qui a changé.
        assert!(changed.is_empty(), "{changed:?}");
        assert_eq!(ch.len(), (vy / 8 * vz / 8) as usize);
        assert!(ch.iter().all(|(lo, _)| lo[0] == o[0] + vx), "{ch:?}");
    }

    /// (v496) Les grilles des lumières : une lumière posée prend celle dont elle est près du
    /// milieu ; sinon une nouvelle, centrée sur elle (au pas de 8) ; quand toutes servent, la
    /// grille de la caméra ; une qui ne sert plus depuis longtemps est reprise. Une carte faite
    /// avec l'une d'elles ne dépend plus de la grille de la caméra (ni ses blocs changés, ni ce
    /// qui y entre) : seulement des blocs changés dans la sienne, près de sa lumière.
    #[test]
    fn placed_lights_get_grids_that_do_not_follow_the_camera() {
        use crate::rt::VOX;
        // Une lyre de sa scène.
        let p = [-170.5, 205.0, -70.0];
        let o = home_origin(p);
        assert!(o.iter().all(|v| v.rem_euclid(8) == 0), "{o:?}");
        for a in 0..3 {
            let mid = o[a] as f32 + VOX[a] as f32 / 2.0;
            assert!((p[a] - mid).abs() <= 8.0, "{a} : {o:?}");
        }
        assert!(home_holds(o, p));
        // Une lyre voisine, 15 blocs plus loin et 10 plus haut : la même grille.
        assert!(home_holds(o, [p[0] + 15.0, p[1] + 10.0, p[2] - 15.0]));
        // Trop loin de son milieu : une autre.
        assert!(!home_holds(o, [p[0] + 40.0, p[1], p[2]]));
        assert!(!home_holds(o, [p[0], p[1] + 30.0, p[2]]));
        // Le choix.
        assert_eq!(
            pick_home(&[], p, 10, true),
            Err(None),
            "la première : à créer"
        );
        let homes = vec![(o, 10u64)];
        assert_eq!(pick_home(&homes, p, 11, true), Ok(Some(0)));
        let far = [p[0] + 200.0, p[1], p[2]];
        assert_eq!(pick_home(&homes, far, 11, true), Err(None), "une de plus");
        // La tache d'un laser qui passe : la grille qui est là, sinon celle de la caméra.
        assert_eq!(pick_home(&homes, p, 11, false), Ok(Some(0)));
        assert_eq!(pick_home(&homes, far, 11, false), Ok(None));
        assert_eq!(pick_home(&[], p, 10, false), Ok(None));
        let full: Vec<_> = (0..HOMES as i32)
            .map(|k| (home_origin([1000.0 * k as f32, 100.0, 0.0]), 500u64))
            .collect();
        assert_eq!(
            pick_home(&full, far, 600, true),
            Ok(None),
            "toutes servent : la caméra"
        );
        let mut idle = full.clone();
        idle[2].1 = 10;
        assert_eq!(pick_home(&idle, far, 700, true), Err(Some(2)), "reprise");
        // Une lumière tient en place quand elle est restée `HOME_STILL_FRAMES` images au même
        // endroit, à `HOME_STILL` blocs près (la tête d'une lyre tourne autour de son axe).
        let mut c = ShadowCache::default();
        c.reset(64);
        let mut lyre = spot(5, [0.5, 90.0, 0.5], [0.0, -1.0, 0.0], 30.0, 30.0);
        c.request(&lyre, 100);
        assert!(!c.slots[&5].still(lyre.pos, 101));
        for f in 101..=130 {
            lyre.pos[0] = 0.5 + 0.4 * (f as f32 * 0.3).sin();
            lyre.dir = [(f as f32 * 0.1).sin(), -1.0, 0.0];
            c.request(&lyre, f);
        }
        assert!(c.slots[&5].still(lyre.pos, 130));
        // La tache d'un laser : 2 blocs plus loin à chaque image.
        let mut dot = spot(6, [0.5, 64.0, 0.5], [0.0, -1.0, 0.0], 6.0, 90.0);
        for f in 100..=200 {
            dot.pos[0] += 2.0;
            c.request(&dot, f);
            assert!(!c.slots[&6].still(dot.pos, f), "{f}");
        }
        // Les cartes : `a` est faite avec sa grille des lumières, `b` avec celle de la caméra ;
        // `big` (portée 100) aussi avec la sienne, dont elle dépasse.
        let mut c = ShadowCache::default();
        c.reset(64);
        let a = spot(1, [0.5, 90.0, 0.5], [0.0, -1.0, 0.0], 30.0, 30.0);
        let b = spot(2, [10.5, 90.0, 0.5], [0.0, -1.0, 0.0], 30.0, 30.0);
        let big = spot(3, [0.5, 90.0, 0.5], [1.0, 0.0, 0.0], 100.0, 30.0);
        for l in [&a, &b, &big] {
            baked_slot(&mut c, l, 1.0);
            c.slots.get_mut(&l.id).unwrap().dirty = false;
        }
        let ho = home_origin(a.pos);
        assert_eq!(ho, [-64, 40, -64]);
        c.slots.get_mut(&1).unwrap().home = Some(ho);
        c.slots.get_mut(&3).unwrap().home = Some(ho);
        let near = [([0, 88, 0], [8, 96, 8])];
        // Un bloc changé que voit la grille de la caméra, là où voit aussi la grille des
        // lumières : `b` seule (les deux autres attendent la leur).
        c.invalidate(&near);
        assert!(!c.slots[&1].dirty && c.slots[&2].dirty && !c.slots[&3].dirty);
        // Hors de la grille des lumières, à portée de la grande : elle est refaite.
        c.invalidate(&[([72, 88, 0], [80, 96, 8])]);
        assert!(!c.slots[&1].dirty, "hors de sa portée");
        assert!(c.slots[&3].dirty && !c.slots[&3].grow);
        c.slots.get_mut(&3).unwrap().dirty = false;
        // Un bloc changé dans une autre grille des lumières, ou loin de sa lumière : rien.
        c.invalidate_home([ho[0] + 800, ho[1], ho[2]], &near);
        c.invalidate_home(ho, &[([400, 88, 0], [408, 96, 8])]);
        assert!(!c.slots[&1].dirty && !c.slots[&3].dirty);
        // Dans la sienne, près d'elle : à refaire à neuf.
        c.invalidate_home(ho, &near);
        assert!(c.slots[&1].dirty && !c.slots[&1].grow);
        assert!(c.slots[&3].dirty && !c.slots[&3].grow);
        for id in [1, 3] {
            c.slots.get_mut(&id).unwrap().dirty = false;
        }
        // La grille de la caméra avance de 8 blocs vers +x (de la grille des lumières, par
        // exemple) : la tranche qui entre est hors de la grille des lumières. Elle ne touche
        // pas la petite lumière (rien, jamais : toute sa portée tient dans sa grille) ; elle
        // touche la grande, qui ne l'a pas vue : à compléter.
        let slab: BrickBoxes = (40..136)
            .step_by(8)
            .flat_map(|y| {
                (-64..64)
                    .step_by(8)
                    .map(move |z| ([64, y, z], [72, y + 8, z + 8]))
            })
            .collect();
        let cam = [ho[0] + 8, ho[1], ho[2]];
        c.entered(cam, Some(ho), &slab);
        assert!(!c.slots[&1].dirty);
        assert!(c.slots[&3].dirty && c.slots[&3].grow);
        // Ce que la grille de la caméra ajoute à une grille des lumières : il faut qu'elle
        // contienne la lumière et voie de sa portée ce que l'autre ne voit pas.
        assert!(
            !grid_adds(cam, ho, a.pos, a.range),
            "toute sa portée tient dans sa grille"
        );
        assert!(grid_adds(cam, ho, big.pos, big.range));
        assert!(!grid_adds(ho, ho, big.pos, big.range), "la même grille");
        assert!(
            !grid_adds([ho[0] + 400, ho[1], ho[2]], ho, big.pos, big.range),
            "la lumière n'y est pas"
        );
        // Le rendu marque les grilles que touche un maillage refait, et rend son contenu au jeu.
        let lib = include_str!("lib.rs");
        for f in [
            "pub fn wanted_light_grid(",
            "pub fn set_light_grid(",
            "self.dyn_gpu.homes_stale_in(",
            "self.dyn_gpu.forget_homes();",
        ] {
            assert!(lib.contains(f), "{f}");
        }
    }

    /// (v496) « Pourquoi l'ombre se met à jour en haut quand je m'éloigne ? La lumière est fixe
    /// et les blocs aussi » (Viendax, 12 décembre). Une lumière posée dont la carte est faite :
    /// la grille de blocs qui suit la caméra ne la fait refaire que pour des blocs que la carte
    /// n'a jamais vus, et alors elle est complétée (`grow`), pas refaite à neuf ; ce qu'elle a
    /// déjà vu (les grilles de ses calculs) ne la fait plus jamais refaire ; un bloc qui change
    /// vraiment la fait refaire à neuf.
    #[test]
    fn a_map_keeps_what_it_has_seen_when_the_grid_follows_the_camera() {
        use crate::rt::VOX;
        let (vx, vy, vz) = (VOX[0] as i32, VOX[1] as i32, VOX[2] as i32);
        // Une tranche de cubes de 8 qui entre du côté +x d'une grille de coin `o`.
        let slab = |o: [i32; 3]| -> BrickBoxes {
            let mut v = Vec::new();
            for y in (0..vy).step_by(8) {
                for z in (0..vz).step_by(8) {
                    let c = [o[0] + vx, o[1] + y, o[2] + z];
                    v.push((c, [c[0] + 8, c[1] + 8, c[2] + 8]));
                }
            }
            v
        };
        let mut c = ShadowCache::default();
        c.reset(64);
        let o = [-64, 40, -64];
        // Une lumière dont toute la sphère tient dans la grille, et une grande (portée 100)
        // qui en dépasse.
        let small = spot(1, [0.5, 90.0, 0.5], [0.0, -1.0, 0.0], 30.0, 30.0);
        let big = spot(2, [0.5, 90.0, 0.5], [1.0, 0.0, 0.0], 100.0, 30.0);
        for l in [&small, &big] {
            baked_slot(&mut c, l, grid_cover(o, l));
            let s = c.slots.get_mut(&l.id).unwrap();
            s.dirty = false;
            s.note_window(Some(o), false);
        }
        // La caméra avance de 8 blocs vers +x : une tranche entre. Elle ne touche pas la petite
        // lumière (rien à refaire) ; elle touche la grande, qui ne l'a jamais vue : à compléter.
        let o2 = [o[0] + 8, o[1], o[2]];
        c.entered(o2, Some(o), &slab(o));
        assert!(!c.slots[&1].dirty, "toute sa lumière était déjà vue");
        assert!(c.slots[&2].dirty && c.slots[&2].grow);
        // Complétée avec la grille d'après : elle a vu les deux.
        let s = c.slots.get_mut(&2).unwrap();
        (s.dirty, s.grow) = (false, false);
        s.note_window(Some(o2), true);
        assert_eq!(s.windows, vec![o, o2]);
        // La caméra recule : la tranche qui « entre » de l'autre côté était dans la première
        // grille ; puis elle revient : celle de +x aussi. Plus rien à refaire.
        let back: BrickBoxes = slab(o)
            .into_iter()
            .map(|(a, b)| ([o[0], a[1], a[2]], [o[0] + 8, b[1], b[2]]))
            .collect();
        c.entered(o, Some(o2), &back);
        c.entered(o2, Some(o), &slab(o));
        assert!(!c.slots[&2].dirty, "déjà vu : rien à refaire");
        // Plus loin encore : du jamais vu, à compléter de nouveau.
        let o3 = [o2[0] + 8, o[1], o[2]];
        c.entered(o3, Some(o2), &slab(o2));
        assert!(c.slots[&2].dirty && c.slots[&2].grow);
        c.slots.get_mut(&2).unwrap().dirty = false;
        // La caméra loin de la lumière : sa grille ne la contient pas, elle n'apprend rien à sa
        // carte (le calcul part de la lumière), quoi qu'il y entre.
        let far = [o[0] + 400, o[1], o[2]];
        c.entered(far, Some(o3), &slab(o2));
        assert!(!c.slots[&2].dirty);
        // De retour d'aussi loin dans une grille déjà vue : rien ; dans une autre : à compléter.
        c.entered(o2, Some(far), &slab(o));
        assert!(!c.slots[&2].dirty);
        c.entered([o[0], o[1] + 8, o[2]], Some(far), &slab(o));
        assert!(c.slots[&2].dirty && c.slots[&2].grow);
        // Une lumière portée (lampe torche) : refaite avec la grille du moment, comme avant.
        let mut lamp = spot(7, [0.5, 90.0, 0.5], [1.0, 0.0, 0.0], 100.0, 30.0);
        lamp.owner = 1;
        baked_slot(&mut c, &lamp, 1.0);
        c.slots.get_mut(&7).unwrap().dirty = false;
        c.entered(o2, Some(o), &slab(o));
        assert!(c.slots[&7].dirty && !c.slots[&7].grow);
        // Un bloc change près d'elles : refaites à neuf (plus de `grow`), et la carte refaite
        // n'a vu que la grille du moment.
        c.invalidate(&[([0, 88, 0], [8, 96, 8])]);
        for id in [1, 2] {
            assert!(c.slots[&id].dirty && !c.slots[&id].grow, "{id}");
        }
        let s = c.slots.get_mut(&2).unwrap();
        s.note_window(Some(o3), false);
        assert_eq!(s.windows, vec![o3]);
        // Une lumière tournée ou déplacée : à neuf aussi, même si elle attendait d'être complétée.
        let s = c.slots.get_mut(&1).unwrap();
        (s.dirty, s.grow) = (true, true);
        let turned = spot(1, [0.5, 90.0, 0.5], [0.3, -0.95, 0.0], 30.0, 30.0);
        let s = c.request(&turned, 2).unwrap();
        assert!(s.dirty && !s.grow && !s.current());
        // Pas plus de `MAX_WINDOWS` grilles retenues : les plus récentes.
        let s = c.slots.get_mut(&2).unwrap();
        for k in 0..2 * MAX_WINDOWS as i32 {
            s.note_window(Some([8 * k, 40, -64]), true);
        }
        assert_eq!(s.windows.len(), MAX_WINDOWS);
        assert_eq!(
            s.windows.last(),
            Some(&[8 * (2 * MAX_WINDOWS as i32 - 1), 40, -64])
        );
        // Le calcul qui complète n'écrit que les bloqueurs plus proches (même calcul, autre
        // comparaison de profondeur), et une carte à compléter l'est toujours : dans la source
        // (sans ses blancs ; chaque morceau y est une fois, plus une fois ici).
        let src: String = include_str!("lights.rs").split_whitespace().collect();
        for needle in [
            "wgpu::CompareFunction::Less,",
            "letgrows=s.grow&&s.current()&&l.owner==0;",
            "iffresh_home.is_none()&&!grows&&keeps_old_map(s,&l,voxels){",
            "s.cover=ifgrows{s.cover.max(cover)}else{cover};",
            "Noneifgrows=>s.note_window(voxels,true),",
        ] {
            assert_eq!(src.matches(needle).count(), 2, "{needle}");
        }
    }

    #[test]
    fn a_far_grid_does_not_cover_the_light() {
        use crate::rt::VOX;
        let o = [0, 64, 0];
        let mid = [
            VOX[0] as f32 * 0.5,
            64.0 + VOX[1] as f32 * 0.5,
            VOX[2] as f32 * 0.5,
        ];
        // Projecteur vers le bas au milieu de la grille : vu en entier.
        let s = spot(
            1,
            [mid[0], mid[1] + 12.0, mid[2]],
            [0.0, -1.0, 0.0],
            26.0,
            58.0,
        );
        assert!(grid_covers(o, &s));
        // Le même, 100 blocs plus loin, ou 46 blocs plus haut : la grille ne le voit pas.
        // (v488) 30 blocs plus haut, si : elle fait 96 blocs de haut (64 avant).
        let mut far = s;
        far.pos[0] += 100.0;
        assert!(!grid_covers(o, &far));
        let mut high = s;
        high.pos[1] += 30.0;
        assert!(grid_covers(o, &high));
        high.pos[1] += 16.0;
        assert!(!grid_covers(o, &high));
        // Lumière plus grande que la grille : couverte quand la grille est centrée sur elle.
        let mut big = s;
        big.kind = DynKind::Point;
        big.range = 60.0;
        big.pos = mid;
        assert!(grid_covers(o, &big));
        big.pos[2] += 20.0;
        assert!(!grid_covers(o, &big));
    }

    #[test]
    fn packed_lights_keep_their_cone_mask_and_gobo() {
        let mut l = spot(1, [1.0, 2.0, 3.0], [0.0, 0.0, -2.0], 9.0, 60.0);
        l.inner_deg = 80.0; // plus large que l'extérieur : ramené
        l.blocks_only = true;
        l.gobo = Some(3);
        l.gobo_invert = true;
        l.color = [1.0, 0.5, 0.0];
        l.intensity = 2.0;
        let g = pack_light(
            &l,
            Some(5),
            0b101,
            [0.25, 0.5, 0.0625],
            [1.0, 2.0, 3.0, 4.0],
            false,
            true,
            true,
        );
        // (v251) Carte de teinte (du verre à portée), avec sa carte d'ombre.
        assert_eq!(g.tint[0], 1.0);
        // Ombres douces décochées : arrêt net par les murs.
        assert_eq!(g.shadow[2], 1.0);
        assert_eq!(g.dir_type, [0.0, 0.0, -1.0, 1.0]);
        assert!((g.cone[0] - 30f32.to_radians().cos()).abs() < 1e-6);
        assert!((g.cone[1] - g.cone[0]).abs() < 1e-6);
        assert_eq!(g.cone[2], 2.0);
        assert_eq!(g.cookie, [3.0, 0.0, 1.0, 1.0]);
        assert_eq!(g.color, [2.0, 1.0, 0.0, 2.0]);
        assert_eq!((g.shadow[0], g.vol[3]), (1.0, 5.0));
        assert_eq!(g.boxes[0], 0b101);
        // (v220) Des joueurs à portée dans l'atlas des joueurs.
        assert_eq!(g.boxes[3], 1);
        // Repère du projecteur, case et sphère : passés tels quels au shader ; le repère
        // est celui des cartes d'ombre (`spot_basis`).
        let (r, u, _) = spot_basis(Vec3::new(0.0, 0.0, -1.0));
        assert_eq!(&g.right[..3], &r.to_array());
        assert_eq!(&g.up[..3], &u.to_array());
        assert!((g.right[3] - 1.0 / 30f32.to_radians().tan()).abs() < 1e-4);
        assert_eq!((g.up[3], g.rect[3]), (1.0, 0.0));
        assert_eq!(&g.rect[..3], &[0.25, 0.5, 0.0625]);
        // La lumière est dans la sphère des boîtes : elles sont toujours essayées.
        assert_eq!(g.box_sphere, [0.0, 0.0, 0.0, -2.0]);
        assert_eq!(f32::from_bits(g.boxes[2]), -1.0);
        // Une lumière ponctuelle n'a ni cône ni gobo ; sans carte prête : pas d'ombre.
        let p = pack_light(
            &DynLight {
                gobo: Some(2),
                ..Default::default()
            },
            None,
            0,
            [0.0; 3],
            [0.0, 0.0, 0.0, -1.0],
            true,
            false,
            true,
        );
        // (v251) Sans carte d'ombre, pas de teinte non plus.
        assert_eq!(p.tint[0], 0.0);
        assert_eq!(p.cookie[0], -1.0);
        assert_eq!(p.boxes[3], 0);
        assert_eq!(p.shadow[2], 0.0);
        assert_eq!((p.shadow[0], p.vol[3]), (0.0, -1.0));
        assert_eq!(p.dir_type[3], 0.0);
        // (v365) Les rayons : en ligne droite pour un projecteur, au carré pour une lumière
        // ponctuelle, tant qu'on ne les règle pas ; réglés : la valeur, entre 0 et 1.
        assert_eq!((g.tint[2], p.tint[2]), (0.0, 1.0));
        let pack = |l: &DynLight| pack_light(l, None, 0, [0.0; 3], [0.0, 0.0, 0.0, -1.0], true, false, false);
        l.beam_fade = Some(0.4);
        assert_eq!(pack(&l).tint[2], 0.4);
        l.beam_fade = Some(9.0);
        assert_eq!(pack(&l).tint[2], 1.0);
        // (v365) Un faisceau de plus de 180° : son bord passe derrière la lumière (cosinus
        // négatif), sans gobo ; à 360°, tout est dans le faisceau, comme une lumière ponctuelle.
        l.outer_deg = 300.0;
        l.inner_deg = 280.0;
        let w = pack(&l);
        assert!((w.cone[0] - 150f32.to_radians().cos()).abs() < 1e-6 && w.cone[0] < 0.0);
        assert!((w.cone[1] - 140f32.to_radians().cos()).abs() < 1e-6 && w.cone[1] > w.cone[0]);
        assert_eq!((w.cookie[0], w.dir_type[3]), (-1.0, 1.0));
        l.outer_deg = 179.0;
        l.inner_deg = 170.0;
        assert_eq!(pack(&l).cookie[0], 3.0, "un gobo jusqu'à 179°");
        l.outer_deg = 400.0;
        l.inner_deg = 400.0;
        let all = pack(&l);
        assert!((all.cone[0] + 1.0).abs() < 1e-6 && (all.cone[1] + 1.0).abs() < 1e-6);
        // Large : ombres en cube et toute la sphère, comme une lumière ponctuelle.
        l.outer_deg = 300.0;
        assert_eq!(shadow_shape(&l).0, 2);
        assert_eq!(bounding_sphere(&l), (Vec3::from(l.pos), l.range));
    }

    /// Les tris des ombres des joueurs (cône vu de la lumière, sphère de chaque boîte)
    /// n'écartent jamais un trajet que l'essai exact trouve caché : même image, moins de
    /// calcul. Les essais du shader refaits ici sur des milliers de trajets au hasard, près de
    /// l'origine et loin d'elle.
    #[test]
    fn the_box_shadow_culling_never_drops_a_shadow() {
        let mut seed = 0x9e37_79b9u32;
        let mut rnd = move || {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            seed as f32 / u32::MAX as f32
        };
        // L'essai exact du shader (`dl_box_shadow`), point hors des boîtes.
        let exact = |b: &crate::ShadowBox, p: Vec3, lp: Vec3| {
            let row = |i: usize, q: Vec3| glam::Vec4::from(b.to_unit[i]).dot(q.extend(1.0));
            let a = Vec3::new(row(0, p), row(1, p), row(2, p));
            let d = Vec3::new(row(0, lp), row(1, lp), row(2, lp)) - a;
            let inv = Vec3::select(
                d.abs().cmplt(Vec3::splat(1e-6)),
                Vec3::splat(1e6),
                d.recip(),
            );
            let (t0, t1) = (-a * inv, (Vec3::ONE - a) * inv);
            let near = t0.min(t1).max_element();
            let far = t0.max(t1).min_element();
            far >= near.max(0.0) && near < 1.0
        };
        let mut hidden = 0;
        for origin in [
            Vec3::new(0.0, 64.0, 0.0),
            Vec3::new(30_000.5, 90.0, -20_000.25),
        ] {
            for _ in 0..60 {
                // Un joueur : jambes, corps, tête, tournés avec lui.
                let feet = origin + Vec3::new(rnd() * 4.0 - 2.0, 0.0, rnd() * 4.0 - 2.0);
                let xf = Mat4::from_translation(feet)
                    * Mat4::from_rotation_y(rnd() * std::f32::consts::TAU);
                let boxes: Vec<crate::ShadowBox> = [
                    ([-0.25, 0.0, -0.12], [0.25, 0.75, 0.12]),
                    ([-0.25, 0.75, -0.12], [0.25, 1.5, 0.12]),
                    ([-0.25, 1.5, -0.25], [0.25, 2.0, 0.25]),
                ]
                .iter()
                .map(|(lo, hi)| crate::ShadowBox::oriented(xf, Vec3::from(*lo), Vec3::from(*hi)))
                .collect();
                let lp =
                    feet + Vec3::new(rnd() * 24.0 - 12.0, rnd() * 10.0 + 0.3, rnd() * 24.0 - 12.0);
                let (cone, near) = box_cone(lp, boxes_sphere(&boxes, 0b111));
                let axis = Vec3::new(cone[0], cone[1], cone[2]);
                let spheres: Vec<[f32; 4]> = boxes.iter().map(box_bound).collect();
                for _ in 0..400 {
                    // Un point de la surface autour du joueur (sol, murs proches), et le point
                    // essayé à 2 centièmes de lui, comme dans `dl_one`.
                    let n = [Vec3::Y, Vec3::X, Vec3::NEG_Z][(rnd() * 2.99) as usize];
                    let p =
                        feet + Vec3::new(rnd() * 8.0 - 4.0, rnd() * 3.0 - 0.6, rnd() * 8.0 - 4.0);
                    let q = p + n * 0.02;
                    if !boxes.iter().any(|b| exact(b, q, lp)) {
                        continue;
                    }
                    hidden += 1;
                    let to_l = lp - p;
                    let d = to_l.length();
                    let l = to_l / d;
                    assert!(
                        (-l).dot(axis) >= cone[3] && d >= near,
                        "cône : {p:?} → {lp:?}"
                    );
                    let seg = lp - q;
                    let inv = 1.0 / seg.length_squared().max(1e-8);
                    let kept = boxes.iter().zip(&spheres).any(|(b, s)| {
                        let v = Vec3::new(s[0], s[1], s[2]) - q;
                        let off = seg * (v.dot(seg) * inv).clamp(0.0, 1.0) - v;
                        off.length_squared() <= s[3] * s[3] && exact(b, q, lp)
                    });
                    assert!(kept, "sphères : {p:?} → {lp:?}");
                }
            }
        }
        assert!(
            hidden > 500,
            "trop peu de trajets cachés essayés : {hidden}"
        );
    }

    /// (v201) Une lampe torche n'a pas l'ombre de celui qui la tient, mais celle des autres
    /// joueurs ; une lumière à personne a l'ombre de tous.
    #[test]
    fn a_held_light_is_not_shadowed_by_its_holder() {
        let b = |a: [f32; 3], c: [f32; 3], owner: u32| crate::ShadowBox {
            min: a,
            max: c,
            to_unit: [[0.0; 4]; 3],
            sunlit: true,
            sun_cut: None,
            owner,
        };
        // (v202) Le troisième morceau (sa main) est aussi tout contre la flamme de sa torche
        // (bit 2).
        let boxes = [
            b([0.0, 0.0, 0.0], [1.0, 2.0, 1.0], 1),
            b([3.0, 0.0, 0.0], [4.0, 2.0, 1.0], 0),
            b([0.0, 2.0, 0.0], [1.0, 3.0, 1.0], 1 | 2),
            b([60.0, 0.0, 0.0], [61.0, 2.0, 1.0], 0),
        ];
        let mut l = spot(9, [0.5, 1.5, 0.5], [1.0, 0.0, 0.0], 20.0, 30.0);
        assert_eq!(box_mask(&l, &boxes), 0b0111, "trop loin : pas d'ombre");
        // Sa lampe torche : aucun de ses morceaux.
        l.owner = 1;
        assert_eq!(box_mask(&l, &boxes), 0b0010);
        // Sa torche tenue : son corps fait son ombre, pas sa main.
        l.owner = 2;
        assert_eq!(box_mask(&l, &boxes), 0b0011);
    }

    #[test]
    fn the_box_sphere_holds_every_box_of_the_mask() {
        let b = |a: [f32; 3], c: [f32; 3]| crate::ShadowBox {
            min: a,
            max: c,
            to_unit: [[0.0; 4]; 3],
            sunlit: true,
            sun_cut: None,
            owner: 0,
        };
        let boxes = [
            b([0.0, 0.0, 0.0], [1.0, 2.0, 1.0]),
            b([10.0, 0.0, 0.0], [11.0, 1.0, 1.0]),
            b([0.0, 2.0, 0.0], [1.0, 3.0, 1.0]),
        ];
        // Boîtes 0 et 2 : centre au milieu, chaque coin dedans.
        let s = boxes_sphere(&boxes, 0b101);
        let c = Vec3::new(s[0], s[1], s[2]);
        for k in [0, 2] {
            for corner in [boxes[k].min, boxes[k].max] {
                assert!(c.distance(Vec3::from(corner)) <= s[3], "{k}");
            }
        }
        assert!(s[3] < 2.0);
        assert_eq!(boxes_sphere(&boxes, 0)[3], -1.0);
    }

    #[test]
    fn gobos_are_resampled_to_the_texture_size() {
        // Damier 2 × 2 : chaque quart de l'image garde sa valeur.
        let img = GoboImage {
            width: 2,
            height: 2,
            luma: vec![0, 255, 255, 0],
        };
        let out = resample_gobo(&img);
        let s = GOBO_SIZE as usize;
        assert_eq!(out[0], 0);
        assert_eq!(out[s - 1], 255);
        assert_eq!(out[(s - 1) * s], 255);
        assert_eq!(out[s * s - 1], 0);
        // Image vide : blanc (laisse tout passer).
        assert!(resample_gobo(&GoboImage {
            width: 0,
            height: 0,
            luma: vec![]
        })
        .iter()
        .all(|&v| v == 255));
    }

    #[test]
    fn the_noise_repeats_and_varies() {
        let n = value_noise(NOISE_SIZE);
        assert_eq!(n.len(), (NOISE_SIZE * NOISE_SIZE * NOISE_SIZE) as usize);
        let mean = n.iter().map(|&v| v as f32).sum::<f32>() / n.len() as f32;
        assert!((80.0..175.0).contains(&mean), "{mean}");
        let s = NOISE_SIZE as usize;
        // Raccord : la dernière colonne ressemble à la première (pas de couture).
        let mut seam = 0.0;
        for y in 0..s {
            seam += (n[(s - 1) + s * y] as f32 - n[s * y] as f32).abs();
        }
        assert!(seam / (s as f32) < 40.0);
    }
}
