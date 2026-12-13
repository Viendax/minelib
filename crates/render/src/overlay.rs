//! Interface 2D : texte (police 8×8), écran de debug F3, menus et inventaire.
//!
//! Tout passe par un **atlas RGBA** unique : la police 8×8 (`font8x8`, domaine public)
//! dans le coin (0, 0), puis les éléments d'interface et les icônes du pack de ressources
//! (voir `textures::build_gui_atlas`). La case 127 de la police est pleine et sert aux
//! rectangles de couleur.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};

use crate::textures::{GuiAtlas, ATLAS_SIZE, FONT_CELL};
use crate::viewmodel::VmVertex;

const CELL: u32 = FONT_CELL;
const SOLID: u32 = 127;

/// Une ligne de texte avec sa couleur (RVBA, 0..1).
#[derive(Clone, Debug)]
pub struct Line {
    pub text: String,
    pub color: [f32; 4],
}

impl Line {
    pub const WHITE: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
    pub const TITLE: [f32; 4] = [1.0, 0.85, 0.35, 1.0];
    pub const DIM: [f32; 4] = [0.75, 0.80, 0.85, 1.0];
    pub const GOOD: [f32; 4] = [0.45, 0.95, 0.45, 1.0];
    pub const WARN: [f32; 4] = [1.0, 0.75, 0.3, 1.0];
    pub const BAD: [f32; 4] = [1.0, 0.4, 0.35, 1.0];

    pub fn new(text: impl Into<String>, color: [f32; 4]) -> Self {
        Self {
            text: text.into(),
            color,
        }
    }
    pub fn white(text: impl Into<String>) -> Self {
        Self::new(text, Self::WHITE)
    }
}

/// Contenu de l'écran de debug : une colonne alignée à gauche, une à droite.
#[derive(Clone, Debug, Default)]
pub struct Overlay {
    pub left: Vec<Line>,
    pub right: Vec<Line>,
    /// (v491) Les bords de l'écran où rien n'est écrit (gauche, haut, droite, bas, en pixels) :
    /// l'encoche et les coins arrondis d'un téléphone. Zéro sur PC.
    pub bords: [f32; 4],
}

/// (v356) Une colonne du F3 ne passe pas à la ligne sous tant de caractères de large.
const WRAP_MIN: usize = 16;

/// (v356) Les lignes du F3 coupées à `max` caractères, entre deux mots quand c'est possible ;
/// la suite d'une ligne coupée est décalée de deux espaces, de la même couleur.
pub fn wrap_lines(lines: &[Line], max: usize) -> Vec<Line> {
    let max = max.max(4);
    let mut out = Vec::new();
    for line in lines {
        if line.text.chars().count() <= max {
            out.push(line.clone());
            continue;
        }
        let mut rows: Vec<String> = Vec::new();
        let mut cur = String::new();
        for word in line.text.split(' ') {
            let mut word: Vec<char> = word.chars().collect();
            loop {
                // (La suite d'une ligne a deux espaces devant.)
                let cap = if rows.is_empty() { max } else { max - 2 };
                let len = cur.chars().count();
                let need = if len == 0 { word.len() } else { len + 1 + word.len() };
                if need <= cap {
                    if len > 0 {
                        cur.push(' ');
                    }
                    cur.extend(word.iter());
                    break;
                }
                if len > 0 {
                    rows.push(std::mem::take(&mut cur));
                    continue;
                }
                // Un mot plus long que la ligne : coupé.
                cur.extend(word[..cap].iter());
                word.drain(..cap);
                rows.push(std::mem::take(&mut cur));
                if word.is_empty() {
                    break;
                }
            }
        }
        if !cur.trim().is_empty() {
            rows.push(cur);
        }
        for (k, r) in rows.into_iter().enumerate() {
            let r = r.trim_end();
            out.push(Line {
                text: if k == 0 { r.to_string() } else { format!("  {}", r.trim_start()) },
                color: line.color,
            });
        }
    }
    out
}

#[cfg(test)]
mod wrap_tests {
    use super::*;

    /// (v356) Une ligne trop longue passe à la ligne entre deux mots, sa suite décalée ; un mot
    /// trop long est coupé ; rien ne dépasse ; les lignes courtes ne bougent pas.
    #[test]
    fn une_ligne_trop_longue_passe_a_la_ligne() {
        let l = |t: &str| Line {
            text: t.into(),
            color: [1.0; 4],
        };
        let out = wrap_lines(
            &[
                l("Court"),
                l("Écran : branché sur « NVIDIA GeForce RTX 4070 Laptop GPU », images recopiées"),
                l("abcdefghijklmnopqrstuvwxyz0123456789"),
            ],
            20,
        );
        assert_eq!(out[0].text, "Court");
        assert!(out.iter().all(|x| x.text.chars().count() <= 20), "{out:?}");
        assert_eq!(out[1].text, "Écran : branché sur");
        assert!(out[2].text.starts_with("  « NVIDIA"), "{out:?}");
        let joined: String = out[1..]
            .iter()
            .map(|x| x.text.trim().to_string())
            .collect::<Vec<_>>()
            .join(" ");
        assert!(joined.contains("images recopiées"), "{joined}");
        assert!(out.iter().any(|x| x.text == "abcdefghijklmnopqrst"), "{out:?}");
    }
}

/// Interface 2D décrite par le jeu : coordonnées en pixels, origine en haut à gauche.
/// Les images sont désignées par leur nom dans l'atlas (`gui/button`, `icon/block/3`…).
#[derive(Clone, Debug, Default)]
pub struct Ui {
    cmds: Vec<UiCmd>,
    /// (v490) Les bords de l'écran que l'interface en cours laisse libres (gauche, haut,
    /// droite, bas, en pixels : l'encoche, le trait d'accueil d'un téléphone) : tout ce qui se
    /// dessine est décalé de (gauche, haut), et se place comme si l'écran commençait là (voir
    /// `set_safe`). Zéro : l'écran entier (PC, et le jeu lui-même).
    safe: [f32; 4],
}

#[derive(Clone, Debug)]
enum UiCmd {
    Rect {
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        color: [f32; 4],
    },
    /// Trait de (x0, y0) à (x1, y1), d'épaisseur `width` pixels.
    Line {
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        width: f32,
        color: [f32; 4],
    },
    Text {
        x: f32,
        y: f32,
        scale: f32,
        color: [f32; 4],
        text: String,
        shadow: bool,
    },
    Image {
        name: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        tint: [f32; 4],
    },
    NineSlice {
        name: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        border: f32,
        scale: f32,
        tint: [f32; 4],
    },
    Tiled {
        name: String,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        scale: f32,
        tint: [f32; 4],
    },
    Model(Vec<VmVertex>),
    /// (v217) Segments lumineux (éclairs), en pixels.
    Bolts(Vec<crate::BoltSeg>),
}

impl Ui {
    pub fn clear(&mut self) {
        self.cmds.clear();
        self.safe = [0.0; 4];
    }

    /// (v490) À partir d'ici, l'interface se dessine dans les bords sûrs de l'écran : ses
    /// coordonnées comptent depuis le coin (gauche, haut) de `bords`, et celui qui la dessine
    /// lui donne pour taille l'écran moins ces bords. `[0.0; 4]` : de nouveau l'écran entier.
    pub fn set_safe(&mut self, bords: [f32; 4]) {
        self.safe = bords;
    }

    /// (v490) Les bords laissés libres (voir `set_safe`) : un fond qui doit couvrir tout
    /// l'écran déborde d'autant.
    pub fn safe(&self) -> [f32; 4] {
        self.safe
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }

    /// (v518) Le nombre de commandes déjà posées (pour `mirror_since`).
    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    /// (v518) Retourne de gauche à droite (autour d'un écran de `largeur` pixels) tout ce qui a
    /// été posé depuis la commande `depuis` : les commandes tactiles d'un gaucher. Les places
    /// seulement : un texte se lit toujours de gauche à droite, une image n'est pas retournée.
    pub fn mirror_since(&mut self, depuis: usize, largeur: f32) {
        for c in self.cmds.iter_mut().skip(depuis) {
            match c {
                UiCmd::Rect { x, w, .. }
                | UiCmd::Image { x, w, .. }
                | UiCmd::NineSlice { x, w, .. }
                | UiCmd::Tiled { x, w, .. } => *x = largeur - *x - *w,
                UiCmd::Line { x0, x1, .. } => {
                    *x0 = largeur - *x0;
                    *x1 = largeur - *x1;
                }
                UiCmd::Text { x, scale, text, .. } => {
                    *x = largeur - *x - Ui::text_width(text, *scale);
                }
                UiCmd::Model(_) | UiCmd::Bolts(_) => {}
            }
        }
    }

    pub fn rect(&mut self, x: f32, y: f32, w: f32, h: f32, color: [f32; 4]) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::Rect { x, y, w, h, color });
    }

    /// Trait (guides de l'éditeur de lumières), en pixels.
    pub fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: [f32; 4]) {
        if [x0, y0, x1, y1].iter().all(|v| v.is_finite()) {
            let (x0, x1) = (x0 + self.safe[0], x1 + self.safe[0]);
            let (y0, y1) = (y0 + self.safe[1], y1 + self.safe[1]);
            self.cmds.push(UiCmd::Line {
                x0,
                y0,
                x1,
                y1,
                width,
                color,
            });
        }
    }

    /// Texte en police 8×8 agrandie `scale` fois, avec ombre portée (traduit dans la langue
    /// de l'interface s'il est connu, voir `set_translator`).
    pub fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: impl Into<String>) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::Text {
            x,
            y,
            scale,
            color,
            text: translated(text.into()),
            shadow: true,
        });
    }

    /// Texte sans ombre (sur fond clair).
    pub fn text_flat(
        &mut self,
        x: f32,
        y: f32,
        scale: f32,
        color: [f32; 4],
        text: impl Into<String>,
    ) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::Text {
            x,
            y,
            scale,
            color,
            text: translated(text.into()),
            shadow: false,
        });
    }

    /// Image de l'atlas étirée sur le rectangle.
    pub fn image(&mut self, name: &str, x: f32, y: f32, w: f32, h: f32, tint: [f32; 4]) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::Image {
            name: name.into(),
            x,
            y,
            w,
            h,
            tint,
        });
    }

    /// Image découpée en 9 (coins fixes de `border` pixels source, agrandis `scale` fois).
    #[allow(clippy::too_many_arguments)]
    pub fn nine_slice(
        &mut self,
        name: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        border: f32,
        scale: f32,
    ) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::NineSlice {
            name: name.into(),
            x,
            y,
            w,
            h,
            border,
            scale,
            tint: [1.0; 4],
        });
    }

    /// Image répétée en mosaïque (fond de menu).
    #[allow(clippy::too_many_arguments)]
    pub fn tiled(
        &mut self,
        name: &str,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        scale: f32,
        tint: [f32; 4],
    ) {
        let (x, y) = (x + self.safe[0], y + self.safe[1]);
        self.cmds.push(UiCmd::Tiled {
            name: name.into(),
            x,
            y,
            w,
            h,
            scale,
            tint,
        });
    }

    /// Objet en 3D (torche animée…) : triangles dont `clip` = (x, y en pixels, profondeur
    /// 0..1 — plus grand = plus proche, 1). Dessiné à sa place dans l'ordre de l'interface.
    pub fn model(&mut self, mut vertices: Vec<VmVertex>) {
        if self.safe[0] != 0.0 || self.safe[1] != 0.0 {
            for v in &mut vertices {
                v.clip[0] += self.safe[0];
                v.clip[1] += self.safe[1];
            }
        }
        self.cmds.push(UiCmd::Model(vertices));
    }

    /// (v217) Éclairs (l'icône de la Foudre de Zeus est le vrai éclair) : segments dont les
    /// extrémités `a` et `b` (x, y) et les demi-largeurs sont en pixels. Dessinés à leur
    /// place dans l'ordre de l'interface ; leur lumière s'ajoute à ce qui est dessous.
    pub fn bolts(&mut self, mut segs: Vec<crate::BoltSeg>) {
        if self.safe[0] != 0.0 || self.safe[1] != 0.0 {
            for s in &mut segs {
                s.a[0] += self.safe[0];
                s.a[1] += self.safe[1];
                s.b[0] += self.safe[0];
                s.b[1] += self.safe[1];
            }
        }
        if !segs.is_empty() {
            self.cmds.push(UiCmd::Bolts(segs));
        }
    }

    /// Largeur en pixels d'un texte à l'échelle `scale`.
    pub fn text_width(text: &str, scale: f32) -> f32 {
        let n = match TRANSLATE.get().and_then(|f| f(text)) {
            Some(t) => t.chars().count(),
            None => text.chars().count(),
        };
        n as f32 * 8.0 * scale
    }
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct TextVertex {
    pos: [f32; 2],
    uv: [f32; 2],
    color: [f32; 4],
}

/// (v281) Profondeur d'un objet 3D de l'interface (icônes de la barre d'objets, de
/// l'inventaire) : « mes items disparaissent de ma barre quand je regarde trop bas et que mon
/// torse passe au-dessus ». Le bras, l'objet tenu et le corps vus à la première personne sont
/// dessinés avant eux, dans la même profondeur (inversée : 1 au plan proche, à 0,05 bloc de
/// l'œil ; le torse, tout près en baissant les yeux, dépassait 0,5, celle des icônes). Leur
/// profondeur (0 … 1, pour l'ordre de leurs faces) est serrée tout contre le plan proche : seul
/// ce qui serait à moins de 0,05005 bloc de l'œil (rien : le plan proche coupe à 0,05) passerait
/// devant elles ; l'ordre de leurs faces est gardé (≈ 500 pas de profondeur sur un cube).
fn ui_depth(z: f32) -> f32 {
    1.0 - (1.0 - z.clamp(0.0, 1.0)) * UI_DEPTH_SPAN
}

/// (v281) Part de la profondeur (juste devant le plan proche) laissée aux objets 3D de
/// l'interface.
const UI_DEPTH_SPAN: f32 = 1e-3;

pub(crate) struct OverlayRenderer {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    bind_group: wgpu::BindGroup,
    sprites: HashMap<String, [u32; 4]>,
    buffer: wgpu::Buffer,
    /// (v440) Ce qui a été envoyé dans `buffer` : l'interface qui ne change pas d'une image à
    /// l'autre n'est pas renvoyée.
    sent: crate::sent::Sent,
    capacity: usize,
    count: u32,
    pub(crate) gpu_bytes: u64,
    /// Objets 3D de l'interface (convertis en coordonnées écran) et, pour chacun, le nombre
    /// de sommets 2D à dessiner avant lui et sa plage dans `models`.
    pub(crate) models: Vec<VmVertex>,
    /// Sommets de l'image précédente (mémoire réutilisée).
    scratch: Vec<TextVertex>,
    pub(crate) splits: Vec<(u32, std::ops::Range<u32>)>,
    /// (v217) Éclairs de l'interface (déjà à l'écran) et, pour chaque paquet, le nombre de
    /// sommets 2D à dessiner avant lui et sa plage dans `bolts`.
    pub(crate) bolts: Vec<crate::BoltSeg>,
    pub(crate) bolt_splits: Vec<(u32, std::ops::Range<u32>)>,
}

/// Traduction des textes de l'interface (branchée par le jeu ; `None` : texte inchangé).
static TRANSLATE: std::sync::OnceLock<fn(&str) -> Option<String>> = std::sync::OnceLock::new();

/// Branche la traduction des textes de l'interface (une fois, au démarrage).
pub fn set_translator(f: fn(&str) -> Option<String>) {
    let _ = TRANSLATE.set(f);
}

/// Texte tel que l'interface l'affichera (traduit s'il est connu).
pub fn tr(text: &str) -> String {
    translated(text.to_string())
}

fn translated(text: String) -> String {
    match TRANSLATE.get().and_then(|f| f(&text)) {
        Some(t) => t,
        None => text,
    }
}

/// Cases de la police pour « … » et « → » (codes de contrôle inutilisés).
const ELLIPSIS: u32 = 0x85;
const ARROW: u32 = 0x86;

/// Case de la police d'un caractère : Latin-1, quelques signes typographiques ramenés à
/// leur équivalent, « ? » pour le reste.
fn font_code(ch: char) -> u32 {
    match ch {
        '…' => ELLIPSIS,
        '→' => ARROW,
        '’' | '‘' => '\'' as u32,
        '“' | '”' => '"' as u32,
        '–' | '—' => '-' as u32,
        '\u{202f}' | '\u{2009}' => ' ' as u32,
        c if (c as u32) < 256 => c as u32,
        _ => '?' as u32,
    }
}

/// (v271) Le l minuscule de la police : droit, avec un pied vers la droite (celui de
/// font8x8 se confondait avec le chiffre 1).
const L_GLYPH_CODE: u32 = b'l' as u32;
const L_GLYPH: [u8; 8] = [
    0b0000_1100,
    0b0000_1100,
    0b0000_1100,
    0b0000_1100,
    0b0000_1100,
    0b0000_1100,
    0b0011_1000,
    0,
];

/// Police 8×8 en niveaux de gris, 128 × 128 (16 × 16 cases).
pub(crate) fn font_bitmap() -> Vec<u8> {
    use font8x8::legacy::{BASIC_LEGACY, LATIN_LEGACY};
    let mut px = vec![0u8; 128 * 128];
    for code in 0..256u32 {
        let glyph: [u8; 8] = match code {
            SOLID => [0xff; 8],
            // Cases libres (codes de contrôle) : points de suspension, flèche.
            ELLIPSIS => [0, 0, 0, 0, 0, 0, 0b0100_1001, 0],
            ARROW => [
                0,
                0b0000_1000,
                0b0001_1000,
                0b0011_1111,
                0b0001_1000,
                0b0000_1000,
                0,
                0,
            ],
            // (v271) « Je n'arrive pas à ajouter mon pote 1side » : il s'appelle « lside ».
            // Le l de font8x8 (empattement en haut à gauche, pied large) se lisait comme un
            // 1 : il est droit, avec un pied tourné vers la droite.
            L_GLYPH_CODE => L_GLYPH,
            0..=127 => BASIC_LEGACY[code as usize],
            160..=255 => LATIN_LEGACY[(code - 160) as usize],
            _ => [0; 8],
        };
        let (cx, cy) = ((code % 16) * CELL, (code / 16) * CELL);
        for (row, bits) in glyph.iter().enumerate() {
            for col in 0..8 {
                if bits & (1 << col) != 0 {
                    px[((cy + row as u32) * 128 + cx + col) as usize] = 255;
                }
            }
        }
    }
    px
}

/// Quads en coordonnées écran → sommets NDC.
struct Builder {
    verts: Vec<TextVertex>,
    w: f32,
    h: f32,
}

impl Builder {
    /// Quad (x0, y0)-(x1, y1) texturé par le rectangle atlas `uv` (pixels : x, y, l, h).
    fn quad(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, uv: [f32; 4], color: [f32; 4]) {
        let to_ndc = |x: f32, y: f32| [x / self.w * 2.0 - 1.0, 1.0 - y / self.h * 2.0];
        let a = ATLAS_SIZE as f32;
        let (u0, v0, u1, v1) = (
            uv[0] / a,
            uv[1] / a,
            (uv[0] + uv[2]) / a,
            (uv[1] + uv[3]) / a,
        );
        let v = [
            TextVertex {
                pos: to_ndc(x0, y0),
                uv: [u0, v0],
                color,
            },
            TextVertex {
                pos: to_ndc(x1, y0),
                uv: [u1, v0],
                color,
            },
            TextVertex {
                pos: to_ndc(x1, y1),
                uv: [u1, v1],
                color,
            },
            TextVertex {
                pos: to_ndc(x0, y1),
                uv: [u0, v1],
                color,
            },
        ];
        self.verts
            .extend_from_slice(&[v[0], v[1], v[2], v[2], v[3], v[0]]);
    }

    fn glyph(&mut self, x: f32, y: f32, size: f32, code: u32, color: [f32; 4]) {
        let uv = [
            (code % 16 * CELL) as f32,
            (code / 16 * CELL) as f32,
            CELL as f32,
            CELL as f32,
        ];
        self.quad(x, y, x + size, y + size, uv, color);
    }

    /// Trait : quad tourné le long du segment (la case pleine de la police).
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, width: f32, color: [f32; 4]) {
        let (dx, dy) = (x1 - x0, y1 - y0);
        let len = (dx * dx + dy * dy).sqrt();
        if len < 1e-3 {
            return;
        }
        let (nx, ny) = (-dy / len * width * 0.5, dx / len * width * 0.5);
        let to_ndc = |x: f32, y: f32| [x / self.w * 2.0 - 1.0, 1.0 - y / self.h * 2.0];
        let a = ATLAS_SIZE as f32;
        let uv = [
            ((SOLID % 16 * CELL) as f32 + 4.0) / a,
            ((SOLID / 16 * CELL) as f32 + 4.0) / a,
        ];
        let p = [
            to_ndc(x0 + nx, y0 + ny),
            to_ndc(x1 + nx, y1 + ny),
            to_ndc(x1 - nx, y1 - ny),
            to_ndc(x0 - nx, y0 - ny),
        ];
        let v = |k: usize| TextVertex {
            pos: p[k],
            uv,
            color,
        };
        self.verts
            .extend_from_slice(&[v(0), v(1), v(2), v(2), v(3), v(0)]);
    }

    fn solid(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
        // Centre de la case pleine : évite tout bord transparent.
        let c = [
            (SOLID % 16 * CELL) as f32 + 2.0,
            (SOLID / 16 * CELL) as f32 + 2.0,
            4.0,
            4.0,
        ];
        self.quad(x0, y0, x1, y1, c, color);
    }

    fn text(&mut self, x: f32, y: f32, scale: f32, color: [f32; 4], text: &str, shadow: bool) {
        let g = 8.0 * scale;
        for (k, ch) in text.chars().enumerate() {
            let code = font_code(ch);
            if code == ' ' as u32 {
                continue;
            }
            let gx = x + k as f32 * g;
            if shadow {
                self.glyph(
                    gx + scale,
                    y + scale,
                    g,
                    code,
                    [0.0, 0.0, 0.0, 0.85 * color[3]],
                );
            }
            self.glyph(gx, y, g, code, color);
        }
    }
}

impl OverlayRenderer {
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        format: wgpu::TextureFormat,
        depth: wgpu::TextureFormat,
        atlas: &GuiAtlas,
    ) -> Self {
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("interface"),
            mag_filter: wgpu::FilterMode::Nearest,
            min_filter: wgpu::FilterMode::Nearest,
            ..Default::default()
        });
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("interface"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let bind_group = Self::make_bind_group(device, queue, &bgl, &sampler, atlas);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("interface"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let shader = crate::shader_module(device, wgpu::include_wgsl!("shaders/text.wgsl"));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("interface"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_text"),
                compilation_options: Default::default(),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<TextVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
                }],
            },
            primitive: Default::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_text"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let capacity = 8192;
        let buffer = Self::create_buffer(device, capacity);
        Self {
            pipeline,
            bgl,
            sampler,
            bind_group,
            sprites: atlas.sprites.clone(),
            buffer,
            sent: Default::default(),
            capacity,
            count: 0,
            gpu_bytes: Self::bytes(capacity),
            models: Vec::new(),
            splits: Vec::new(),
            bolts: Vec::new(),
            bolt_splits: Vec::new(),
            scratch: Vec::with_capacity(8192),
        }
    }

    fn bytes(capacity: usize) -> u64 {
        (ATLAS_SIZE * ATLAS_SIZE * 4) as u64 + (capacity * std::mem::size_of::<TextVertex>()) as u64
    }

    fn make_bind_group(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        bgl: &wgpu::BindGroupLayout,
        sampler: &wgpu::Sampler,
        atlas: &GuiAtlas,
    ) -> wgpu::BindGroup {
        use wgpu::util::DeviceExt;
        let texture = device.create_texture_with_data(
            queue,
            &wgpu::TextureDescriptor {
                label: Some("atlas interface"),
                size: wgpu::Extent3d {
                    width: ATLAS_SIZE,
                    height: ATLAS_SIZE,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            &atlas.image.data,
        );
        let view = texture.create_view(&Default::default());
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("interface"),
            layout: bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// Remplace l'atlas (changement de pack de ressources).
    pub(crate) fn set_atlas(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        atlas: &GuiAtlas,
    ) {
        self.bind_group = Self::make_bind_group(device, queue, &self.bgl, &self.sampler, atlas);
        self.sprites = atlas.sprites.clone();
    }

    pub(crate) fn sprite_size(&self, name: &str) -> Option<(u32, u32)> {
        self.sprites.get(name).map(|r| (r[2], r[3]))
    }

    fn create_buffer(device: &wgpu::Device, vertices: usize) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("interface"),
            size: (vertices * std::mem::size_of::<TextVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Construit les quads de l'image et les envoie au GPU.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        overlay: Option<&Overlay>,
        ui: Option<&Ui>,
        size: (u32, u32),
    ) {
        self.count = 0;
        self.models.clear();
        self.splits.clear();
        self.bolts.clear();
        self.bolt_splits.clear();
        if overlay.is_none() && ui.is_none() {
            return;
        }
        let (w, h) = (size.0 as f32, size.1 as f32);
        let mut verts = std::mem::take(&mut self.scratch);
        verts.clear();
        let mut b = Builder { verts, w, h };

        if let Some(overlay) = overlay {
            // Taille d'un pixel de police en pixels écran : entière pour garder un texte net.
            let scale = (h / 540.0).floor().max(1.0);
            let glyph = 8.0 * scale;
            let line_h = 10.0 * scale;
            let pad = 2.0 * scale;
            let margin = 4.0 * scale;
            let bg = [0.0, 0.0, 0.0, 0.55];

            // Si les deux colonnes ne tiennent pas côte à côte, la droite passe sous la gauche.
            let col_w = |lines: &[Line]| {
                lines
                    .iter()
                    .map(|l| l.text.chars().count())
                    .max()
                    .unwrap_or(0) as f32
                    * glyph
                    + 2.0 * pad
            };
            // (v356) « Si une information prend trop de place, elle doit aller à la ligne : ce
            // n'est pas la partie de droite qui doit bouger. » Trop larges pour tenir côte à
            // côte, les colonnes passent à la ligne (celle qui tient garde sa largeur, l'autre
            // prend le reste ; sinon la moitié chacune). Seulement dans une fenêtre trop étroite
            // même pour ça, la droite passe sous la gauche.
            let [bl, bt, br, _] = overlay.bords;
            let avail = w - bl - br - 3.0 * margin;
            let (lw, rw) = (col_w(&overlay.left), col_w(&overlay.right));
            let (lmax, rmax) = if lw + rw <= avail {
                (lw, rw)
            } else if lw <= avail / 2.0 {
                (lw, avail - lw)
            } else if rw <= avail / 2.0 {
                (avail - rw, rw)
            } else {
                (avail / 2.0, avail / 2.0)
            };
            let chars = |max: f32| ((max - 2.0 * pad) / glyph).floor().max(0.0) as usize;
            let wraps = lw + rw > avail && chars(lmax) >= WRAP_MIN && chars(rmax) >= WRAP_MIN;
            let (left, right) = if wraps {
                (
                    wrap_lines(&overlay.left, chars(lmax)),
                    wrap_lines(&overlay.right, chars(rmax)),
                )
            } else {
                (overlay.left.clone(), overlay.right.clone())
            };
            let side_by_side = lw + rw <= avail || wraps;
            let right_first_row = if side_by_side { 0 } else { left.len() + 1 };

            for (lines, right) in [(&left, false), (&right, true)] {
                let first_row = if right { right_first_row } else { 0 };
                for (i, line) in lines.iter().enumerate() {
                    if line.text.is_empty() {
                        continue;
                    }
                    let text_w = line.text.chars().count() as f32 * glyph;
                    let x = if right {
                        w - br - margin - text_w - pad
                    } else {
                        bl + margin + pad
                    };
                    let y = bt + margin + (i + first_row) as f32 * line_h;
                    b.solid(x - pad, y, x + text_w + pad, y + line_h, bg);
                    b.text(x, y + scale, scale, line.color, &line.text, true);
                }
            }
        }

        // Interface : dans l'ordre d'ajout.
        if let Some(ui) = ui {
            for cmd in &ui.cmds {
                match cmd {
                    UiCmd::Rect { x, y, w, h, color } => b.solid(*x, *y, x + w, y + h, *color),
                    UiCmd::Line {
                        x0,
                        y0,
                        x1,
                        y1,
                        width,
                        color,
                    } => b.line(*x0, *y0, *x1, *y1, *width, *color),
                    UiCmd::Model(verts) => {
                        let start = self.models.len() as u32;
                        self.models.extend(verts.iter().map(|v| {
                            let mut v = *v;
                            v.clip = [
                                v.clip[0] / w * 2.0 - 1.0,
                                1.0 - v.clip[1] / h * 2.0,
                                ui_depth(v.clip[2]),
                                1.0,
                            ];
                            v
                        }));
                        self.splits
                            .push((b.verts.len() as u32, start..self.models.len() as u32));
                    }
                    UiCmd::Bolts(segs) => {
                        let start = self.bolts.len() as u32;
                        let clip = |p: [f32; 4]| [p[0] / w * 2.0 - 1.0, 1.0 - p[1] / h * 2.0, 0.5, 1.0];
                        self.bolts.extend(segs.iter().map(|s| crate::BoltSeg {
                            a: clip(s.a),
                            b: clip(s.b),
                            // (Demi-largeurs en part de la hauteur de l'écran.)
                            width_a: s.width_a / h,
                            width_b: s.width_b / h,
                            screen: 1.0,
                            ..*s
                        }));
                        self.bolt_splits
                            .push((b.verts.len() as u32, start..self.bolts.len() as u32));
                    }
                    UiCmd::Text {
                        x,
                        y,
                        scale,
                        color,
                        text,
                        shadow,
                    } => {
                        // (v495) Aucun texte ne sort de l'écran (`fit_on_screen`) ; celui qui
                        // tient est dessiné tel quel, sans rien de plus.
                        let tw = text.chars().count() as f32 * 8.0 * scale;
                        if *x >= -0.5 && x + tw <= w + 0.5 {
                            b.text(*x, *y, *scale, *color, text, *shadow);
                        } else {
                            for (lx, ly, line) in fit_on_screen(*x, *y, *scale, text, w) {
                                b.text(lx, ly, *scale, *color, &line, *shadow);
                            }
                        }
                    }
                    UiCmd::Image {
                        name,
                        x,
                        y,
                        w,
                        h,
                        tint,
                    } => {
                        let r = self.sprite_rect(name);
                        b.quad(*x, *y, x + w, y + h, r, *tint);
                    }
                    UiCmd::NineSlice {
                        name,
                        x,
                        y,
                        w,
                        h,
                        border,
                        scale,
                        tint,
                    } => {
                        let r = self.sprite_rect(name);
                        let (bs, bd) = (*border, border * scale);
                        let xs = [r[0], r[0] + bs, r[0] + r[2] - bs, r[0] + r[2]];
                        let ys = [r[1], r[1] + bs, r[1] + r[3] - bs, r[1] + r[3]];
                        let xd = [*x, x + bd, x + w - bd, x + w];
                        let yd = [*y, y + bd, y + h - bd, y + h];
                        for j in 0..3 {
                            for i in 0..3 {
                                let uv = [xs[i], ys[j], xs[i + 1] - xs[i], ys[j + 1] - ys[j]];
                                b.quad(xd[i], yd[j], xd[i + 1], yd[j + 1], uv, *tint);
                            }
                        }
                    }
                    UiCmd::Tiled {
                        name,
                        x,
                        y,
                        w,
                        h,
                        scale,
                        tint,
                    } => {
                        let r = self.sprite_rect(name);
                        let (tw, th) = (r[2] * scale, r[3] * scale);
                        let mut ty = *y;
                        while ty < y + h {
                            let mut tx = *x;
                            let hh = th.min(y + h - ty);
                            while tx < x + w {
                                let ww = tw.min(x + w - tx);
                                let uv = [r[0], r[1], r[2] * ww / tw, r[3] * hh / th];
                                b.quad(tx, ty, tx + ww, ty + hh, uv, *tint);
                                tx += tw;
                            }
                            ty += th;
                        }
                    }
                }
            }
        }

        if b.verts.len() > self.capacity {
            self.capacity = b.verts.len().next_power_of_two();
            self.buffer = Self::create_buffer(device, self.capacity);
            self.sent.clear();
            self.gpu_bytes = Self::bytes(self.capacity);
        }
        self.sent.write(queue, &self.buffer, 0, bytemuck::cast_slice(&b.verts));
        self.count = b.verts.len() as u32;
        self.scratch = b.verts;
    }

    /// Rectangle atlas d'une image (case pleine magenta si elle n'existe pas).
    fn sprite_rect(&self, name: &str) -> [f32; 4] {
        match self.sprites.get(name) {
            Some(r) => r.map(|v| v as f32),
            None => [
                (SOLID % 16 * CELL) as f32 + 2.0,
                (SOLID / 16 * CELL) as f32 + 2.0,
                4.0,
                4.0,
            ],
        }
    }

    /// Une partie des sommets 2D (entre deux objets 3D).
    pub(crate) fn draw_range<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        range: std::ops::Range<u32>,
    ) {
        let range = range.start.min(self.count)..range.end.min(self.count);
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(range, 0..1);
    }
}

/// (v495) « Message qui sort de l'écran : fais en sorte qu'ils ne puissent pas » (Viendax,
/// 12 décembre, capture de l'écran de fermeture du jeu : sa phrase dépassait des deux côtés).
/// Le dernier garde-fou, pour tout texte de l'interface, même ceux qu'on n'a pas encore vus :
/// un texte (en `x`, `y`, police 8 × 8 agrandie `scale` fois) qui dépasserait d'un bord de
/// l'écran (`screen_w` pixels de large) y est ramené. Plus étroit que l'écran : décalé juste
/// ce qu'il faut pour y tenir. Plus large : coupé en lignes aux espaces (un mot trop long est
/// coupé où il faut), l'une sous l'autre, chacune centrée si le texte l'était (centré sur
/// l'écran), sinon partant du bord gauche. Rend les lignes à dessiner et leur place.
pub(crate) fn fit_on_screen(
    x: f32,
    y: f32,
    scale: f32,
    text: &str,
    screen_w: f32,
) -> Vec<(f32, f32, String)> {
    let adv = 8.0 * scale;
    let width = |t: &str| t.chars().count() as f32 * adv;
    let tw = width(text);
    if x >= -0.5 && x + tw <= screen_w + 0.5 {
        return vec![(x, y, text.to_string())];
    }
    // Une petite marge (l'ombre du texte, un pixel de police), jamais plus d'un huitième.
    let m = (2.0 * scale).min(screen_w / 8.0).max(0.0);
    let room = (screen_w - 2.0 * m).max(adv);
    if tw <= room {
        return vec![(x.clamp(m, screen_w - m - tw), y, text.to_string())];
    }
    let centered = (x + tw / 2.0 - screen_w / 2.0).abs() <= adv;
    let max_chars = ((room / adv).floor() as usize).max(1);
    wrap_chars(text, max_chars)
        .into_iter()
        .enumerate()
        .map(|(k, line)| {
            let lx = if centered {
                ((screen_w - width(&line)) / 2.0).max(0.0)
            } else {
                m
            };
            (lx, y + k as f32 * 10.0 * scale, line)
        })
        .collect()
}

/// (v495) Le texte coupé en lignes d'au plus `max` caractères, aux espaces (un mot plus long
/// qu'une ligne est coupé où il faut ; un saut de ligne en commence une autre).
fn wrap_chars(text: &str, max: usize) -> Vec<String> {
    let max = max.max(1);
    let mut lines = Vec::new();
    for para in text.split('\n') {
        let mut line = String::new();
        let mut n = 0usize;
        for word in para.split_whitespace() {
            let mut w: Vec<char> = word.chars().collect();
            while w.len() > max {
                if n > 0 {
                    lines.push(std::mem::take(&mut line));
                    n = 0;
                }
                lines.push(w.drain(..max).collect());
            }
            if w.is_empty() {
                continue;
            }
            if n > 0 && n + 1 + w.len() > max {
                lines.push(std::mem::take(&mut line));
                n = 0;
            }
            if n > 0 {
                line.push(' ');
                n += 1;
            }
            n += w.len();
            line.extend(w);
        }
        if !line.is_empty() || lines.is_empty() {
            lines.push(line);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v495) Aucun texte ne sort de l'écran : celui qui tient ne bouge pas ; un texte plus
    /// étroit que l'écran mais qui en dépasse y est ramené ; un texte plus large (la phrase de
    /// l'écran de fermeture, sur 1 600 pixels à l'échelle 2) passe à la ligne, centré s'il
    /// l'était, sans perdre un mot, chaque ligne dans l'écran.
    #[test]
    fn no_text_ever_leaves_the_screen() {
        let w = 1600.0;
        assert_eq!(
            fit_on_screen(100.0, 50.0, 2.0, "Bonjour", w),
            vec![(100.0, 50.0, "Bonjour".to_string())]
        );
        // Plus étroit que l'écran : décalé (une étiquette au bord, un texte poussé dehors).
        let v = fit_on_screen(1500.0, 50.0, 2.0, "Haumax", w);
        assert_eq!(v.len(), 1);
        let (x, y, t) = &v[0];
        assert!(x + 6.0 * 16.0 <= w && *y == 50.0 && t == "Haumax", "{x}");
        let v = fit_on_screen(-40.0, 50.0, 2.0, "Haumax", w);
        assert_eq!(v.len(), 1);
        assert!(v[0].0 >= 0.0, "{}", v[0].0);
        // Plus large que l'écran, centré : en lignes centrées.
        let phrase = "Le monde part au dépôt, pour se rouvrir ailleurs avec ce qui y a été fait.";
        let scale = 3.0;
        let tw = phrase.chars().count() as f32 * 8.0 * scale;
        assert!(tw > w);
        let lines = fit_on_screen((w - tw) / 2.0, 400.0, scale, phrase, w);
        assert!(lines.len() >= 2, "{lines:?}");
        for (k, (x, y, line)) in lines.iter().enumerate() {
            let lw = line.chars().count() as f32 * 8.0 * scale;
            assert!(*x >= 0.0 && x + lw <= w, "{line:?} à {x}");
            assert!(
                ((x + lw / 2.0) - w / 2.0).abs() <= 8.0 * scale,
                "centrée : {line:?}"
            );
            assert_eq!(*y, 400.0 + k as f32 * 10.0 * scale);
        }
        let joined: Vec<String> = lines.iter().map(|l| l.2.clone()).collect();
        assert_eq!(joined.join(" "), phrase, "aucun mot perdu");
        // Plus large, à gauche : depuis le bord gauche ; un mot plus long qu'une ligne coupé.
        let long = "x".repeat(300);
        let lines = fit_on_screen(10.0, 0.0, 1.0, &long, 400.0);
        assert!(lines.len() >= 6);
        for (x, _, line) in &lines {
            assert!(*x >= 0.0 && x + line.chars().count() as f32 * 8.0 <= 400.0);
        }
        assert_eq!(lines.iter().map(|l| l.2.len()).sum::<usize>(), 300);
    }

    /// (v281) Les objets 3D de l'interface (icônes de la barre d'objets) passent devant le bras
    /// et le corps de la première personne (profondeur inversée, plan proche à 0,05 bloc),
    /// même à un cheveu du plan proche, et gardent l'ordre de leurs faces.
    #[test]
    fn interface_models_stay_in_front_of_the_first_person_body() {
        let body = |d: f32| 0.05 / d;
        for z in [0.0f32, 0.48, 0.5, 0.52, 1.0] {
            assert!(ui_depth(z) > body(0.0501), "{z}");
        }
        assert!(ui_depth(0.483) < ui_depth(0.5) && ui_depth(0.5) < ui_depth(0.517));
        assert_eq!(ui_depth(1.0), 1.0);
    }

    /// (v271) Le l minuscule ne ressemble plus au chiffre 1 ni au I majuscule (pseudo
    /// « lside » lu « 1side ») : au moins quatre pixels de différence avec chacun, et le pied
    /// part vers la droite (le 1 et le I l'ont des deux côtés).
    #[test]
    fn lowercase_l_is_not_read_as_one() {
        let px = font_bitmap();
        let cell = |code: u8| -> Vec<bool> {
            let code = code as u32;
            let (cx, cy) = ((code % 16) * CELL, (code / 16) * CELL);
            (0..CELL)
                .flat_map(|y| (0..CELL).map(move |x| (x, y)))
                .map(|(x, y)| px[((cy + y) * 128 + cx + x) as usize] > 0)
                .collect()
        };
        let l = cell(b'l');
        for &other in b"1Ii|" {
            let o = cell(other);
            let diff = l.iter().zip(&o).filter(|(a, b)| a != b).count();
            assert!(diff >= 4, "l et {} : {diff} pixels de différence", other as char);
        }
        // Pied : rien à gauche de la tige (colonnes 0 et 1) sur la dernière ligne pleine.
        let row6 = &l[6 * CELL as usize..7 * CELL as usize];
        assert!(!row6[0] && !row6[1] && row6[4], "{row6:?}");
    }

    #[test]
    fn font_has_glyphs_and_solid_cell() {
        let px = font_bitmap();
        let cell_sum = |code: u32| {
            let (cx, cy) = ((code % 16) * CELL, (code / 16) * CELL);
            (0..CELL)
                .flat_map(|y| (0..CELL).map(move |x| (x, y)))
                .filter(|&(x, y)| px[((cy + y) * 128 + cx + x) as usize] > 0)
                .count()
        };
        assert_eq!(cell_sum(SOLID), 64);
        assert_eq!(cell_sum(' ' as u32), 0);
        assert!(cell_sum('A' as u32) > 10);
        assert!(cell_sum('é' as u32) > 10);
    }
}
