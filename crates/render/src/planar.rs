//! (v190) Miroirs sans raytracing : pour les plans de miroir les plus visibles, la scène est
//! redessinée vue de l'autre côté du plan (la caméra reflétée dans le miroir) dans une
//! couche d'une image ; chaque face de miroir y lit son reflet (`planar_mirror` dans
//! world.wgsl). Le dessin se limite à ce que le miroir laisse voir : les chunks dans le cône
//! qui passe par son rectangle, les pixels de son rectangle à l'écran. On y voit les blocs,
//! l'eau et le verre, les autres joueurs, les objets, et soi-même (le modèle du joueur, même
//! à la première personne).
//!
//! Miroir dans le miroir : un miroir vu dans l'image d'un autre a sa propre image,
//! redessinée avant (caméra reflétée deux fois), et ainsi de suite ; deux miroirs face à
//! face montrent un couloir de reflets. Les images les plus grandes à l'écran d'abord
//! ([`plan`]), [`MAX_PLANAR`] de chaque côté au plus : niveaux impairs (vus de la caméra,
//! puis à trois reflets...) dans la première image, pairs dans la seconde ; une passe lit
//! l'autre image pendant qu'elle dessine dans la sienne. Au-delà, le fond du couloir est
//! sombre.
//!
//! (v512) « Moins bien dans le reflet du reflet » (Viendax, 12 décembre) : les images vues dans
//! un miroir (deux reflets et plus) sont dessinées à la moitié de la taille de l'image du monde
//! de côté, un quart de ses pixels ([`image_size`]) ; celles des miroirs vus de la caméra, à sa
//! taille. Trois images des miroirs ([`ARRAYS`]) : les miroirs vus de la caméra, les niveaux
//! pairs, les niveaux impairs à partir de trois ; une passe lit celle des images qu'on y voit
//! ([`reads`]). Huit images au plus, comme avant ([`MAX_IMAGES`]).
//!
//! L'image est retournée de gauche à droite (`FLIP_X`) : le reflet inverse le sens des
//! faces, le retournement le rétablit, et les pipelines gardent leur élimination des faces
//! arrière. Le raytracing ne sert plus aux miroirs redessinés (il reste pour les métaux,
//! la glace, l'eau, les miroirs en trop vus de la caméra, et la lumière des torches
//! renvoyée par les miroirs).
//!
//! (v223) Les métaux (fer, or, diamant) sont des miroirs de près ([`METAL_RANGE`]). (v387)
//! On n'y voit que ce qui est tout près d'eux ([`METAL_DEPTH`], effacé peu à peu) : leur
//! image ne dessine que les chunks et les tranches à portée, sans ciel ni miroir dedans.

use glam::{Mat4, Vec3, Vec4};
use minelib_world::mesh::MirrorRect;

/// Images de miroir lues par une passe, au plus (vue de la caméra : miroirs vus de face ;
/// image d'un miroir : miroirs vus dedans), et couches de chacune des deux images des
/// miroirs : huit images redessinées par image au plus.
pub const MAX_PLANAR: usize = 4;

/// (v512) Images des miroirs : les miroirs vus de la caméra (à la taille de l'image du monde),
/// les niveaux pairs, les niveaux impairs à partir de trois (à la moitié de sa taille de côté).
pub const ARRAYS: usize = 3;

/// (v512) Images redessinées par image au plus (huit, comme avec deux images des miroirs).
pub const MAX_IMAGES: usize = 2 * MAX_PLANAR;

/// (v512) L'image des miroirs d'une image de niveau `level` (1 : vue de la caméra).
pub fn array_of(level: u32) -> usize {
    match level {
        0 | 1 => 0,
        l if l % 2 == 0 => 1,
        _ => 2,
    }
}

/// (v512) L'image des miroirs que lit une passe qui dessine dans `array` : celle des images
/// qu'on y voit, au niveau suivant (jamais la sienne).
pub fn reads(array: usize) -> usize {
    if array == 1 {
        2
    } else {
        1
    }
}

/// (v512) De combien les images de `array` sont plus petites de côté que l'image du monde.
pub fn shrink(array: usize) -> u32 {
    if array == 0 {
        1
    } else {
        2
    }
}

/// (v512) Taille des images de `array`, pour une image du monde de taille `size`.
pub fn image_size(array: usize, size: (u32, u32)) -> (u32, u32) {
    let k = shrink(array);
    (size.0.div_ceil(k).max(1), size.1.div_ceil(k).max(1))
}

/// (v512) Le rectangle `s` (pixels de l'image du monde : x, y, largeur, hauteur) dans une
/// image de `array` : tout ce qu'il couvre, jamais vide, dans l'image.
pub fn scissor_in(array: usize, s: [u32; 4], size: (u32, u32)) -> [u32; 4] {
    let k = shrink(array);
    let (w, h) = image_size(array, size);
    let x0 = (s[0] / k).min(w - 1);
    let y0 = (s[1] / k).min(h - 1);
    let x1 = (s[0] + s[2]).div_ceil(k).clamp(x0 + 1, w);
    let y1 = (s[1] + s[3]).div_ceil(k).clamp(y0 + 1, h);
    [x0, y0, x1 - x0, y1 - y0]
}

/// Miroir dans le miroir plus petit que ça (pixels) : pas d'image à lui, fond sombre.
pub const MIN_AREA: f32 = 256.0;

/// Portée des miroirs redessinés (blocs, comme celle des reflets : au-delà, le reflet
/// s'est effacé).
pub const RANGE: f32 = 64.0;
/// (v223) Les faces de métal (fer, or, diamant) ne sont des miroirs que de près : à moins de
/// tant de blocs de la caméra (`METAL_GONE` de world.wgsl ; (v387) leur reflet s'efface peu
/// à peu à partir de `METAL_FADE`, 1 bloc, comme ce qu'on voit dedans, `METAL_DEPTH`).
pub const METAL_RANGE: f32 = 2.0;

/// (v387) Ce qu'on voit dans un métal : seulement ce qui est à moins de tant de blocs de lui,
/// le long du reflet (du point du métal où on le voit jusqu'à la chose vue), qui s'efface peu
/// à peu à partir de `METAL_DEPTH_FADE` (« 2 blocs de distance dans le miroir, pas plus,
/// disparition progressive »). Au-delà, rien (ni ciel ni paysage) : le métal garde sa
/// couleur. Mêmes valeurs dans world.wgsl et entity.wgsl.
pub const METAL_DEPTH: f32 = 2.0;
/// Seuls les shaders s'en servent (même valeur, vérifiée par les tests).
#[allow(dead_code)]
pub const METAL_DEPTH_FADE: f32 = 1.0;

/// (v387) Rien de plus loin que ça (blocs) du reflet de l'œil ne paraît dans l'image d'un
/// métal : le métal vu est à moins de `METAL_RANGE` de l'œil (son reflet, à la même distance
/// de lui), et on n'y voit que `METAL_DEPTH` plus loin. Seuls les chunks et les tranches à
/// cette portée y sont dessinés.
pub const METAL_REACH: f32 = METAL_RANGE + METAL_DEPTH;

/// (v387) Coupe de l'image d'un métal (`Plane::clip`) : le plan du métal, multiplié par ça,
/// pour que les shaders la reconnaissent (celle d'un miroir a une normale unitaire, celle de
/// l'eau est multipliée par 1 000 : `water_mirror::clip`). Une puissance de deux : les mêmes
/// signes qu'avec la coupe unitaire, au bit près.
pub const METAL_CLIP: f32 = 1.0 / 1024.0;

/// La boîte `min`..`max` touche-t-elle l'intérieur de tous les `planes` (normales vers
/// l'intérieur) ?
pub fn aabb_inside(planes: &[Vec4], min: Vec3, max: Vec3) -> bool {
    planes.iter().all(|pl| {
        let p = Vec3::new(
            if pl.x >= 0.0 { max.x } else { min.x },
            if pl.y >= 0.0 { max.y } else { min.y },
            if pl.z >= 0.0 { max.z } else { min.z },
        );
        pl.truncate().dot(p) + pl.w >= 0.0
    })
}

/// Format des images des miroirs : celui de l'écran (les pipelines sans anticrénelage du
/// ciel, des entités et des joueurs y dessinent tels quels).
pub fn format(surface: wgpu::TextureFormat) -> wgpu::TextureFormat {
    surface
}

/// Retournement gauche-droite (espace de découpage) appliqué à l'image d'un miroir.
const FLIP_X: Mat4 = Mat4::from_cols(
    Vec4::new(-1.0, 0.0, 0.0, 0.0),
    Vec4::new(0.0, 1.0, 0.0, 0.0),
    Vec4::new(0.0, 0.0, 1.0, 0.0),
    Vec4::new(0.0, 0.0, 0.0, 1.0),
);

/// Un plan de miroir à redessiner : axe (0 x, 1 y, 2 z), côté vers lequel ses faces
/// regardent (+1 ou −1), coordonnée, et rectangle des faces sur les axes (axe + 1) % 3 puis
/// (axe + 2) % 3 (blocs du monde).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    pub axis: usize,
    pub side: f32,
    pub coord: f32,
    pub lo: [f32; 2],
    pub hi: [f32; 2],
    /// (v387) Plan fait seulement de faces de métal (voir [`merge`]) : son image ne montre que
    /// ce qui est tout près ([`METAL_DEPTH`]), sans ciel ni miroir dedans.
    pub metal: bool,
}

impl Plane {
    pub fn from_rect(r: &MirrorRect) -> Self {
        Self {
            axis: r.axis as usize,
            side: r.side as f32,
            coord: r.coord as f32,
            lo: [r.lo[0] as f32, r.lo[1] as f32],
            hi: [r.hi[0] as f32, r.hi[1] as f32],
            metal: false,
        }
    }

    fn same_plane(&self, r: &MirrorRect) -> bool {
        self.axis == r.axis as usize && self.side == r.side as f32 && self.coord == r.coord as f32
    }

    /// Normale tournée vers le côté d'où l'on voit le miroir.
    pub fn normal(&self) -> Vec3 {
        let mut n = Vec3::ZERO;
        n[self.axis] = self.side;
        n
    }

    /// Reflet d'un point dans le plan.
    pub fn reflect(&self, p: Vec3) -> Vec3 {
        let mut q = p;
        q[self.axis] = 2.0 * self.coord - p[self.axis];
        q
    }

    /// Reflet (monde → monde) en matrice.
    pub fn matrix(&self) -> Mat4 {
        let mut s = Vec3::ONE;
        s[self.axis] = -1.0;
        let mut t = Vec3::ZERO;
        t[self.axis] = 2.0 * self.coord;
        Mat4::from_translation(t) * Mat4::from_scale(s)
    }

    /// Vue-projection de l'image du miroir, d'après celle de la caméra (`vp`) : la scène
    /// reflétée, vue de la même caméra, retournée de gauche à droite.
    pub fn view_proj(&self, vp: Mat4) -> Mat4 {
        FLIP_X * vp * self.matrix()
    }

    /// Plan qui coupe la scène du miroir : dot(xyz, p) + w >= 0 devant lui. (v387) Celui d'un
    /// métal multiplié par [`METAL_CLIP`] (les shaders y reconnaissent son image).
    pub fn clip(&self) -> [f32; 4] {
        let s = if self.metal { METAL_CLIP } else { 1.0 };
        let n = self.normal() * s;
        [n.x, n.y, n.z, -self.side * self.coord * s]
    }

    /// Quatre coins du rectangle des faces (monde), dans l'ordre du tour.
    pub fn corners(&self) -> [Vec3; 4] {
        let (a, b) = ((self.axis + 1) % 3, (self.axis + 2) % 3);
        let at = |u: f32, v: f32| {
            let mut p = Vec3::ZERO;
            p[self.axis] = self.coord;
            p[a] = u;
            p[b] = v;
            p
        };
        [
            at(self.lo[0], self.lo[1]),
            at(self.hi[0], self.lo[1]),
            at(self.hi[0], self.hi[1]),
            at(self.lo[0], self.hi[1]),
        ]
    }

    /// Distance de `p` au rectangle des faces.
    pub fn distance(&self, p: Vec3) -> f32 {
        let (a, b) = ((self.axis + 1) % 3, (self.axis + 2) % 3);
        let da = (self.lo[0] - p[a]).max(p[a] - self.hi[0]).max(0.0);
        let db = (self.lo[1] - p[b]).max(p[b] - self.hi[1]).max(0.0);
        let dn = p[self.axis] - self.coord;
        (da * da + db * db + dn * dn).sqrt()
    }

    /// `eye` voit-il le miroir de face (de son côté, pas au ras) ?
    pub fn faces(&self, eye: Vec3) -> bool {
        (eye[self.axis] - self.coord) * self.side > 0.02
    }

    /// Cône de ce que le miroir laisse voir, depuis le reflet de l'œil `eye` : plans
    /// (normale vers l'intérieur, comme `frustum_planes`) qui passent par les bords du
    /// rectangle, et le plan du miroir lui-même (rien derrière lui, ni dessus : un autre
    /// miroir du même plan ne se voit pas dedans).
    pub fn portal(&self, eye: Vec3) -> [Vec4; 5] {
        let e = self.reflect(eye);
        let c = self.corners();
        let mid = (c[0] + c[2]) * 0.5;
        let side = |p: Vec3, q: Vec3| {
            let mut n = (p - e).cross(q - e);
            if n.dot(mid - e) < 0.0 {
                n = -n;
            }
            n.extend(-n.dot(e))
        };
        let n = self.normal();
        [
            side(c[0], c[1]),
            side(c[1], c[2]),
            side(c[2], c[3]),
            side(c[3], c[0]),
            n.extend(-n.dot(mid) - 0.01),
        ]
    }

    /// Rectangle (x, y, largeur, hauteur) de l'image du miroir à dessiner (`size` : sa
    /// taille), d'après le rectangle des faces vu par la caméra `vp`, retourné de gauche à
    /// droite comme l'image, et pris dans `within` (rectangle de l'image où la caméra le voit,
    /// retourné lui aussi : toute l'image pour la vue de la caméra). La partie du rectangle
    /// derrière la caméra est coupée : un miroir qui passe à côté d'elle (un mur de miroirs
    /// sur le côté) ne prend plus toute l'image. `None` : rien à dessiner.
    pub fn scissor(&self, vp: Mat4, size: (u32, u32), within: [u32; 4]) -> Option<[u32; 4]> {
        const NEAR: f32 = 1e-3;
        let (w, h) = (size.0 as f32, size.1 as f32);
        let c = self.corners().map(|p| vp * p.extend(1.0));
        let mut lo = glam::Vec2::splat(f32::MAX);
        let mut hi = glam::Vec2::splat(f32::MIN);
        let mut add = |v: Vec4| {
            // Pixels, l'image du miroir étant retournée : x' = largeur − x.
            let px = glam::Vec2::new((0.5 - v.x / v.w * 0.5) * w, (0.5 - v.y / v.w * 0.5) * h);
            lo = lo.min(px);
            hi = hi.max(px);
        };
        // Coins devant la caméra, et points où les bords passent derrière elle.
        for k in 0..4 {
            let (a, b) = (c[k], c[(k + 1) % 4]);
            if a.w >= NEAR {
                add(a);
            }
            if (a.w >= NEAR) != (b.w >= NEAR) {
                add(a + (b - a) * ((NEAR - a.w) / (b.w - a.w)));
            }
        }
        if lo.x > hi.x {
            return None;
        }
        // `within` retourné comme cette image.
        let x0w = size.0.saturating_sub(within[0] + within[2]) as f32;
        let (y0w, x1w, y1w) = (
            within[1] as f32,
            x0w + within[2] as f32,
            (within[1] + within[3]) as f32,
        );
        let x0 = (lo.x - 2.0).floor().clamp(x0w, x1w);
        let y0 = (lo.y - 2.0).floor().clamp(y0w, y1w);
        let x1 = (hi.x + 2.0).ceil().clamp(x0w, x1w);
        let y1 = (hi.y + 2.0).ceil().clamp(y0w, y1w);
        (x1 > x0 && y1 > y0).then_some([x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32])
    }
}

/// (v190) Le miroir `r` donne-t-il sur une tranche visible de son chunk (bits de `mask`,
/// voir `occlusion`) ? Les miroirs d'une salle fermée ou de la surface, vus d'une grotte
/// fermée, ne sont pas redessinés.
pub fn in_sections(r: &MirrorRect, mask: u32) -> bool {
    if mask == u32::MAX {
        return true;
    }
    // Hauteurs de l'air devant les faces.
    let (y0, y1) = match r.axis {
        0 => (r.lo[0], r.hi[0]),
        2 => (r.lo[1], r.hi[1]),
        _ => {
            let y = if r.side > 0 { r.coord } else { r.coord - 1 };
            (y, y + 1)
        }
    };
    let s0 = (y0.max(0) / 16) as u32;
    let s1 = ((y1 - 1).max(0) / 16) as u32;
    (s0..=s1.min(31)).any(|s| mask & (1 << s) != 0)
}

/// Plans de miroir qu'on peut voir depuis `eye` : les miroirs `rects` (un rectangle par
/// miroir d'un seul tenant) vus de face, à moins de `range` blocs, qui touchent l'intérieur
/// de `cull` (champ de la caméra, ou cône d'un miroir dans lequel on les voit) ; ceux d'un
/// même plan réunis (une image par plan).
pub fn candidates<'a>(
    rects: impl Iterator<Item = &'a MirrorRect>,
    eye: Vec3,
    cull: &[Vec4],
    range: f32,
) -> Vec<Plane> {
    let mut planes: Vec<Plane> = Vec::new();
    for r in rects {
        let p = Plane::from_rect(r);
        let c = p.corners();
        if !p.faces(eye)
            || p.distance(eye) > range
            || !aabb_inside(cull, c[0].min(c[2]), c[0].max(c[2]))
        {
            continue;
        }
        match planes.iter_mut().find(|q| q.same_plane(r)) {
            Some(q) => {
                q.lo = [q.lo[0].min(p.lo[0]), q.lo[1].min(p.lo[1])];
                q.hi = [q.hi[0].max(p.hi[0]), q.hi[1].max(p.hi[1])];
            }
            None => planes.push(p),
        }
    }
    planes
}

/// (v223) Ajoute à `planes` (miroirs vus) les plans de `more` (métaux proches) : un plan déjà
/// là grandit (une image par plan), sinon il s'ajoute. (v387) Un plan qui n'a que du métal
/// le dit ([`Plane::metal`]) ; un métal sur le plan d'un vrai miroir prend son image entière.
pub fn merge(planes: &mut Vec<Plane>, more: Vec<Plane>) {
    for p in more {
        match planes
            .iter_mut()
            .find(|q| q.axis == p.axis && q.side == p.side && q.coord == p.coord)
        {
            Some(q) => {
                q.lo = [q.lo[0].min(p.lo[0]), q.lo[1].min(p.lo[1])];
                q.hi = [q.hi[0].max(p.hi[0]), q.hi[1].max(p.hi[1])];
            }
            None => planes.push(Plane { metal: true, ..p }),
        }
    }
}

/// Une image de miroir à redessiner à cette image.
#[derive(Clone, Debug)]
pub struct Node {
    pub plane: Plane,
    /// Image dans laquelle on voit ce miroir (`None` : vu de la caméra), et combien de
    /// reflets on traverse pour le voir (1 : vu de la caméra).
    pub parent: Option<usize>,
    pub level: u32,
    /// Vue-projection de l'image, reflet de l'œil, cône de ce que montre le miroir (plans
    /// comme `frustum_planes`), rectangle à dessiner.
    pub vp: Mat4,
    pub eye: Vec3,
    pub portal: [Vec4; 5],
    pub scissor: [u32; 4],
    /// Image (0 : niveaux impairs, lue par la vue de la caméra ; 1 : niveaux pairs) et
    /// couche. (v512) 0 : niveau 1 ; 1 : niveaux pairs ; 2 : niveaux impairs à partir de 3
    /// ([`array_of`]).
    pub array: usize,
    pub layer: usize,
    /// Miroirs vus dans cette image qui ont la leur.
    pub children: Vec<usize>,
}

/// (v506) Ce qui décide de ce que voit l'image d'un miroir et de la façon de le dessiner : le
/// reflet de l'œil, son cône, et si c'est un métal ([`Node::sees`], [`Node::sections`]). Pas
/// sa vue-projection : la caméra qui tourne sur place ne change ni l'un ni l'autre. Deux images
/// de même prise de vue voient les mêmes chunks avec les mêmes commandes (à maillages et
/// portée égaux).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Shot {
    eye: [f32; 3],
    portal: [[f32; 4]; 5],
    metal: bool,
}

impl Node {
    /// `plane` vu par une caméra `vp` placée en `eye`, dans le rectangle `within` de son
    /// image ; `None` s'il n'y paraît pas.
    fn new(
        plane: Plane,
        parent: Option<usize>,
        level: u32,
        (vp, eye, within): (Mat4, Vec3, [u32; 4]),
        size: (u32, u32),
    ) -> Option<Self> {
        let scissor = plane.scissor(vp, size, within)?;
        Some(Self {
            plane,
            parent,
            level,
            vp: plane.view_proj(vp),
            eye: plane.reflect(eye),
            portal: plane.portal(eye),
            scissor,
            array: array_of(level),
            layer: 0,
            children: Vec::new(),
        })
    }

    /// Pixels à dessiner.
    pub fn area(&self) -> f32 {
        self.scissor[2] as f32 * self.scissor[3] as f32
    }

    /// (v387) Les blocs de `min`..`max` peuvent-ils paraître dans l'image ? Dans son cône ; et
    /// pour un métal, à moins de [`METAL_REACH`] du reflet de l'œil.
    pub fn sees(&self, min: Vec3, max: Vec3) -> bool {
        aabb_inside(&self.portal, min, max)
            && (!self.plane.metal
                || (min - self.eye).max(self.eye - max).max(Vec3::ZERO).length() <= METAL_REACH)
    }

    /// (v506) Sa prise de vue (voir [`Shot`]).
    pub fn shot(&self) -> Shot {
        Shot {
            eye: self.eye.to_array(),
            portal: self.portal.map(|p| p.to_array()),
            metal: self.plane.metal,
        }
    }

    /// (v387) Tranches de 16 blocs de haut (bits comme `occlusion`) qui peuvent paraître dans
    /// l'image : toutes, sauf pour un métal (celles à moins de [`METAL_REACH`] du reflet de
    /// l'œil en hauteur).
    pub fn sections(&self) -> u32 {
        if !self.plane.metal {
            return u32::MAX;
        }
        let at = |y: f32| ((y.max(0.0) / 16.0) as u32).min(31);
        let (lo, hi) = (at(self.eye.y - METAL_REACH), at(self.eye.y + METAL_REACH));
        (lo..=hi).fold(0, |m, s| m | 1 << s)
    }
}

/// Images de miroir à redessiner à cette image : les miroirs vus de la caméra (`roots`,
/// voir [`candidates`]), puis ceux qu'on voit dans leurs images (`inside` : les plans de
/// miroir dans le cône d'une image), et ainsi de suite ; la plus grande à l'écran d'abord,
/// [`MAX_PLANAR`] par image des miroirs, [`MAX_PLANAR`] vues dans une même image au plus,
/// (v512) [`MAX_IMAGES`] en tout. Une image vient toujours après celle où on la voit.
pub fn plan(
    roots: Vec<Plane>,
    camera: (Mat4, Vec3),
    size: (u32, u32),
    mut inside: impl FnMut(&Node) -> Vec<Plane>,
) -> Vec<Node> {
    let full = [0, 0, size.0, size.1];
    let mut open: Vec<Node> = roots
        .into_iter()
        .filter_map(|p| Node::new(p, None, 1, (camera.0, camera.1, full), size))
        .collect();
    let mut nodes: Vec<Node> = Vec::new();
    let mut used = [0usize; ARRAYS];
    while let Some(best) =
        (0..open.len()).max_by(|&a, &b| open[a].area().total_cmp(&open[b].area()))
    {
        let mut n = open.swap_remove(best);
        if used[n.array] >= MAX_PLANAR {
            continue;
        }
        if let Some(p) = n.parent {
            if nodes[p].children.len() >= MAX_PLANAR {
                continue;
            }
        }
        n.layer = used[n.array];
        used[n.array] += 1;
        let at = nodes.len();
        if let Some(p) = n.parent {
            nodes[p].children.push(at);
        }
        // (v387) Pas de miroir dans l'image d'un métal : on n'y voit que ce qui est tout près
        // de lui (un miroir y est sombre).
        let seen = if n.plane.metal { Vec::new() } else { inside(&n) };
        for plane in seen {
            if let Some(c) = Node::new(plane, Some(at), n.level + 1, (n.vp, n.eye, n.scissor), size)
            {
                if c.area() >= MIN_AREA {
                    open.push(c);
                }
            }
        }
        nodes.push(n);
        if nodes.len() >= MAX_IMAGES || used == [MAX_PLANAR; ARRAYS] {
            break;
        }
    }
    nodes
}

/// Ce qu'il faut dessiner dans l'image d'un miroir à cette image.
#[derive(Default)]
pub(crate) struct MirrorDraw {
    /// Image des miroirs (voir [`Node`]), couche, et rectangle à dessiner (x, y, largeur,
    /// hauteur).
    pub array: usize,
    pub layer: usize,
    pub scissor: [u32; 4],
    /// Opaques : (page, première commande, nombre) dans le tampon des commandes.
    pub groups: Vec<(usize, u32, u32)>,
    /// Chunks (de l'avant vers l'arrière vu du reflet de l'œil) qui ont des faces qui
    /// reflètent ou translucides.
    pub chunks: Vec<crate::MeshKey>,
    /// (v387) Image d'un métal ([`Plane::metal`]) : vide au départ (a = 0, rien ne s'y voit),
    /// sans ciel ; ce qui s'y voit y laisse la part qui reste (a, couleur multipliée par a).
    pub metal: bool,
}

/// Une des deux images des miroirs : toutes ses couches (lues), et chaque couche (dessinée).
pub(crate) struct Images {
    pub view: wgpu::TextureView,
    pub layers: Vec<wgpu::TextureView>,
}

impl Images {
    fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        size: (u32, u32),
        label: &str,
    ) -> Self {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: MAX_PLANAR as u32,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let layers = (0..MAX_PLANAR as u32)
            .map(|k| {
                tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: k,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        Self { view, layers }
    }
}

/// Les images des miroirs et ce qu'il faut pour les dessiner.
pub(crate) struct Planar {
    pub size: (u32, u32),
    format: wgpu::TextureFormat,
    /// Niveaux impairs (lus par la vue de la caméra), niveaux pairs : la passe d'une image
    /// de l'une lit l'autre (une image ne peut être lue et dessinée dans la même passe).
    /// (v512) Trois : niveau 1, niveaux pairs, niveaux impairs à partir de 3 ([`array_of`],
    /// [`reads`]) ; les deux dernières à la moitié de la taille de côté ([`image_size`]).
    pub images: [Images; ARRAYS],
    pub depth: wgpu::TextureView,
    /// (v512) Profondeur des images à la moitié de la taille.
    pub depth_half: wgpu::TextureView,
    /// Uniformes du monde vus de chaque image (par image des miroirs, puis par couche).
    pub globals: [Vec<wgpu::Buffer>; ARRAYS],
    /// Groupes de liaison du monde de chaque image (refaits avec ceux du monde).
    pub groups: [Vec<wgpu::BindGroup>; ARRAYS],
    pub indirect: wgpu::Buffer,
    pub indirect_cap: u64,
    pub cmds: Vec<u8>,
    /// Passes à cette image, les plus profondes d'abord.
    pub draws: Vec<MirrorDraw>,
}

impl Planar {
    pub fn new(device: &wgpu::Device, surface: wgpu::TextureFormat, size: (u32, u32)) -> Self {
        let size = (size.0.max(1), size.1.max(1));
        let format = format(surface);
        let labels = [
            "miroirs (vus de la caméra)",
            "miroirs (deux reflets, quatre…)",
            "miroirs (trois reflets, cinq…)",
        ];
        let images =
            std::array::from_fn(|a| Images::new(device, format, image_size(a, size), labels[a]));
        let depth_of = |(width, height): (u32, u32), label: &str| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width,
                        height,
                        depth_or_array_layers: 1,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: crate::DEPTH_FORMAT,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let depth = depth_of(size, "miroirs (profondeur)");
        let depth_half = depth_of(image_size(1, size), "miroirs (profondeur, à demi-taille)");
        let globals = std::array::from_fn(|_| {
            (0..MAX_PLANAR)
                .map(|_| {
                    device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("uniformes d'un miroir"),
                        size: std::mem::size_of::<crate::Globals>() as u64,
                        usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    })
                })
                .collect()
        });
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dessins indirects des miroirs"),
            size: 20 * 256,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            size,
            format,
            images,
            depth,
            depth_half,
            globals,
            groups: std::array::from_fn(|_| Vec::new()),
            indirect,
            indirect_cap: 256,
            cmds: Vec::new(),
            draws: Vec::new(),
        }
    }

    /// (v512) Taille des images de `array`.
    pub fn image_size(&self, array: usize) -> (u32, u32) {
        image_size(array, self.size)
    }

    /// Images refaites à la taille `size` (les groupes de liaison sont à refaire).
    pub fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let mut fresh = Self::new(device, self.format, size);
        fresh.format = self.format;
        std::mem::swap(&mut fresh.globals, &mut self.globals);
        std::mem::swap(&mut fresh.indirect, &mut self.indirect);
        fresh.indirect_cap = self.indirect_cap;
        *self = fresh;
    }
}

/// Pipelines des passes de miroir, coupés au plan du miroir : blocs opaques, blocs qui
/// reflètent (un miroir dans le miroir : son image, sinon sombre ; un métal : par rayon
/// avec le raytracing) et translucides.
pub(crate) struct Pipes {
    pub block: wgpu::RenderPipeline,
    pub reflective: wgpu::RenderPipeline,
    pub translucent: wgpu::RenderPipeline,
}

/// Rebonds des rayons lancés depuis l'image d'un miroir (l'eau vue dans un miroir, avec le
/// raytracing) : pas le coût de 64 rebonds.
pub const MIRROR_BOUNCES: f32 = 8.0;

/// Pipeline d'une passe de miroir (blocs du monde, coupés au plan du miroir).
#[allow(clippy::too_many_arguments)]
fn mirror_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    label: &str,
    fs: &str,
    cull: Option<wgpu::Face>,
    depth_write: bool,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    let vertex_layout = crate::world_vertex_layout();
    crate::surface_pipeline(
        device,
        layout,
        shader,
        format,
        label,
        "vs_block",
        fs,
        std::slice::from_ref(&vertex_layout),
        cull,
        depth_write,
        wgpu::CompareFunction::Greater,
        blend,
    )
}

/// (v198) Blocs opaques vus dans un miroir, éclairés par les lumières de l'éditeur
/// (`shader` : celui du monde avec leur code, compilé à part la première fois qu'il y a une
/// lumière).
pub fn lit_block_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    mirror_pipeline(
        device,
        layout,
        shader,
        format,
        "miroir : blocs (lumières)",
        "fs_block_mirror",
        Some(wgpu::Face::Back),
        true,
        None,
    )
}

impl Pipes {
    pub fn new(
        device: &wgpu::Device,
        layout: &wgpu::PipelineLayout,
        shader: &wgpu::ShaderModule,
        format: wgpu::TextureFormat,
    ) -> Self {
        let mk = |label: &str, fs: &str, cull, depth_write, blend| {
            mirror_pipeline(
                device,
                layout,
                shader,
                format,
                label,
                fs,
                cull,
                depth_write,
                blend,
            )
        };
        // (v420) Les trois en même temps, chacun sur un fil (84 s à la suite chez Viendax avec
        // FXC) ; un fil qui plante fait planter ici, comme avant.
        std::thread::scope(|sc| {
            let block = sc.spawn(|| {
                mk(
                    "miroir : blocs",
                    "fs_block_mirror",
                    Some(wgpu::Face::Back),
                    true,
                    None,
                )
            });
            let reflective = sc.spawn(|| {
                mk(
                    "miroir : blocs qui reflètent",
                    "fs_block_mirror_reflect",
                    Some(wgpu::Face::Back),
                    true,
                    None,
                )
            });
            let translucent = sc.spawn(|| {
                mk(
                    "miroir : translucides",
                    "fs_block_translucent_mirror",
                    None,
                    false,
                    Some(wgpu::BlendState::ALPHA_BLENDING),
                )
            });
            let done = |h: std::thread::ScopedJoinHandle<'_, wgpu::RenderPipeline>| {
                h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
            };
            Self {
                block: done(block),
                reflective: done(reflective),
                translucent: done(translucent),
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(axis: u8, side: i8, coord: i32, lo: [i32; 2], hi: [i32; 2]) -> MirrorRect {
        MirrorRect {
            axis,
            side,
            coord,
            lo,
            hi,
        }
    }

    /// Le reflet d'un point vu dans l'image du miroir est à l'endroit de l'écran où la
    /// caméra voit le miroir (retourné de gauche à droite) : un point devant le miroir et
    /// son image derrière lui tombent au même pixel.
    #[test]
    fn the_mirror_image_lines_up_with_the_mirror_on_screen() {
        // Miroir vertical en x = 10 (faces vers −x), caméra à x = 4 qui le regarde.
        let plane = Plane::from_rect(&rect(0, -1, 10, [60, 0], [64, 4]));
        let eye = Vec3::new(4.0, 62.0, 2.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(10.0, 62.0, 2.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05) * view;
        let mvp = plane.view_proj(vp);
        // Un point devant le miroir (côté de la caméra) et son image derrière le plan.
        for q in [
            Vec3::new(7.0, 61.0, 1.5),
            Vec3::new(5.0, 62.5, 3.0),
            Vec3::new(9.5, 63.0, 0.5),
        ] {
            let seen = vp * plane.reflect(q).extend(1.0);
            let drawn = mvp * q.extend(1.0);
            let a = seen.truncate() / seen.w;
            let b = drawn.truncate() / drawn.w;
            assert!((a.x + b.x).abs() < 1e-4, "{a} {b}");
            assert!((a.y - b.y).abs() < 1e-4, "{a} {b}");
            assert!((a.z - b.z).abs() < 1e-4, "même profondeur : {a} {b}");
        }
        // Le reflet d'un point du plan est lui-même.
        let p = Vec3::new(10.0, 62.0, 1.0);
        assert!(plane.reflect(p).abs_diff_eq(p, 1e-6));
        // Coupe : devant le miroir gardé, derrière jeté.
        let c = Vec4::from(plane.clip());
        assert!(c.dot(Vec3::new(9.0, 62.0, 2.0).extend(1.0)) > 0.0);
        assert!(c.dot(Vec3::new(11.0, 62.0, 2.0).extend(1.0)) < 0.0);
    }

    /// Un miroir n'est choisi que vu de face, dans le champ et à portée ; les faces d'un
    /// même plan venues de plusieurs chunks n'en font qu'un ; le plus grand à l'écran
    /// d'abord.
    #[test]
    fn mirrors_are_chosen_when_seen_from_the_front_and_merged_by_plane() {
        let eye = Vec3::new(4.0, 62.0, 2.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(10.0, 62.0, 2.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05) * view;
        let frustum = crate::frustum_planes(vp);
        let rects = [
            // Le même mur en deux chunks.
            rect(0, -1, 10, [60, 0], [64, 2]),
            rect(0, -1, 10, [60, 2], [64, 4]),
            // Vu de dos (faces vers +x, caméra à x = 4 < 10).
            rect(0, 1, 10, [60, 0], [64, 4]),
            // Derrière la caméra.
            rect(0, 1, -20, [60, 0], [64, 4]),
            // Petit miroir au fond, plus loin.
            rect(0, -1, 30, [61, 1], [62, 2]),
            // Trop loin.
            rect(0, -1, 300, [0, 0], [100, 100]),
        ];
        let seen = candidates(rects.iter(), eye, &frustum, 64.0);
        assert_eq!(seen.len(), 2, "{seen:?}");
        let nodes = plan(seen, (vp, eye), (1280, 720), |_| Vec::new());
        assert_eq!(nodes.len(), 2, "{nodes:?}");
        assert_eq!(nodes[0].plane.coord, 10.0);
        assert_eq!(
            (nodes[0].plane.lo, nodes[0].plane.hi),
            ([60.0, 0.0], [64.0, 4.0])
        );
        assert_eq!(nodes[1].plane.coord, 30.0);
        assert!(nodes[0].area() > nodes[1].area());
        // Vus de la caméra : première image des miroirs, une couche chacun.
        assert_eq!([nodes[0].array, nodes[1].array], [0, 0]);
        assert_eq!([nodes[0].layer, nodes[1].layer], [0, 1]);
    }

    /// (v190) Un mur de miroirs qui passe à côté de la caméra (un coin derrière elle) ne
    /// prend que sa part de l'image, pas toute l'image comme avant.
    #[test]
    fn a_mirror_wall_beside_the_camera_takes_only_its_part_of_the_image() {
        // Caméra en (8,5 ; 52,6 ; 6,5) qui regarde vers +z ; mur de miroirs en x = 12, faces
        // vers −x, de z = 2 (derrière la caméra) à z = 11.
        let eye = Vec3::new(8.5, 52.6, 6.5);
        let view = Mat4::look_to_rh(eye, Vec3::Z, Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05) * view;
        let size = (1280, 720);
        let wall = Plane::from_rect(&rect(0, -1, 12, [51, 2], [55, 11]));
        let s = wall.scissor(vp, size, [0, 0, 1280, 720]).unwrap();
        // Vu à gauche de l'écran (x croît vers −x du monde en regardant +z), donc à droite
        // dans l'image retournée, et seulement sur sa part.
        assert!(s[0] > 900, "{s:?}");
        assert_eq!(s[0] + s[2], 1280, "{s:?}");
        // Dans le rectangle d'un parent : pris dedans (retourné).
        let s = wall.scissor(vp, size, [0, 0, 200, 720]).unwrap();
        assert!(s[0] >= 1080 && s[0] + s[2] <= 1280, "{s:?}");
        // Entièrement derrière la caméra : rien.
        let behind = Plane::from_rect(&rect(0, -1, 12, [51, -9], [55, 2]));
        assert!(behind.scissor(vp, size, [0, 0, 1280, 720]).is_none());
    }

    /// (v190) Deux miroirs face à face : un couloir de reflets. Chaque miroir vu dans
    /// l'autre a son image, de plus en plus petite, dans l'autre image des miroirs que celle
    /// où on le voit ; huit images au plus, et l'image d'un miroir vu dans un autre tombe
    /// au bon endroit de l'écran.
    #[test]
    fn two_facing_mirrors_make_a_corridor_of_images() {
        // Miroirs en x = 3 (faces vers +x) et x = 8 (faces vers −x), de z = 2 à 11 ; caméra
        // entre les deux, qui regarde le premier en biais.
        let rects = [
            rect(0, 1, 3, [51, 2], [55, 11]),
            rect(0, -1, 8, [51, 2], [55, 11]),
        ];
        let eye = Vec3::new(6.0, 52.6, 6.5);
        let view = Mat4::look_to_rh(eye, Vec3::new(-1.0, 0.0, 0.3), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05) * view;
        let size = (1280, 720);
        let roots = candidates(rects.iter(), eye, &crate::frustum_planes(vp), RANGE);
        assert_eq!(
            roots.len(),
            1,
            "seul le miroir en x = 3 est dans le champ : {roots:?}"
        );
        assert_eq!(roots[0].coord, 3.0);
        let nodes = plan(roots, (vp, eye), size, |n| {
            candidates(rects.iter(), n.eye, &n.portal, RANGE)
        });
        assert_eq!(nodes.len(), 8, "{nodes:?}");
        for (k, n) in nodes.iter().enumerate() {
            // Une image de plus à chaque reflet, l'autre miroir à chaque fois, dans l'autre
            // image des miroirs que celle où on le voit. (v512) Le premier reflet dans la
            // sienne ; les autres, à demi-taille, dans celles des niveaux pairs et impairs.
            assert_eq!(n.level as usize, k + 1);
            assert_eq!(n.plane.coord, if k % 2 == 0 { 3.0 } else { 8.0 });
            assert_eq!(n.array, [0, 1, 2, 1, 2, 1, 2, 1][k]);
            assert_eq!(n.layer, [0, 0, 0, 1, 1, 2, 2, 3][k]);
            if let Some(p) = n.parent {
                assert_eq!(
                    reads(nodes[p].array),
                    n.array,
                    "{k} : lue par la passe de son parent"
                );
            }
            if k > 0 {
                assert_eq!(n.parent, Some(k - 1));
                assert_eq!(nodes[k - 1].children, vec![k]);
                assert!(
                    n.area() < nodes[k - 1].area(),
                    "{k} : de plus en plus petite"
                );
            }
        }
        // Un point entre les miroirs vu à travers les deux premiers (reflété en x = 8 puis en
        // x = 3) : l'image du second le dessine là où l'écran le montre.
        let (a, b) = (&nodes[0], &nodes[1]);
        let q = Vec3::new(5.0, 52.0, 8.0);
        let seen = vp * a.plane.reflect(b.plane.reflect(q)).extend(1.0);
        let drawn = b.vp * q.extend(1.0);
        let (sx, sy) = (seen.x / seen.w, seen.y / seen.w);
        assert!((sx - drawn.x / drawn.w).abs() < 1e-4 && (sy - drawn.y / drawn.w).abs() < 1e-4);
        // Dans le rectangle dessiné de cette image (pixels).
        let px = ((sx * 0.5 + 0.5) * 1280.0, (0.5 - sy * 0.5) * 720.0);
        let s = b.scissor;
        assert!(
            px.0 >= s[0] as f32
                && px.0 <= (s[0] + s[2]) as f32
                && px.1 >= s[1] as f32
                && px.1 <= (s[1] + s[3]) as f32,
            "{px:?} hors de {s:?}"
        );
    }

    /// (v512) « Moins bien dans le reflet du reflet » : les images vues dans un miroir sont à
    /// la moitié de la taille de côté, leur rectangle couvre tout ce qu'il couvrait à la taille
    /// de l'image du monde (jamais vide, jamais dehors) ; une passe ne lit jamais l'image où elle
    /// dessine, et la vue de la caméra lit celle des premiers reflets.
    #[test]
    fn reflections_of_reflections_are_drawn_at_half_size() {
        assert_eq!(
            (
                array_of(1),
                array_of(2),
                array_of(3),
                array_of(4),
                array_of(7)
            ),
            (0, 1, 2, 1, 2)
        );
        for a in 0..ARRAYS {
            assert_ne!(reads(a), a);
            assert_eq!(array_of(2), reads(0));
        }
        assert_eq!(reads(1), 2);
        assert_eq!(reads(2), 1);
        let size = (1599, 899);
        assert_eq!(image_size(0, size), size);
        assert_eq!(image_size(1, size), (800, 450));
        assert_eq!(image_size(2, size), (800, 450));
        assert_eq!(scissor_in(0, [10, 20, 30, 40], size), [10, 20, 30, 40]);
        for s in [
            [0, 0, 1599, 899],
            [11, 21, 31, 41],
            [1598, 898, 1, 1],
            [5, 7, 1, 1],
            [0, 0, 2, 2],
        ] {
            let h = scissor_in(1, s, size);
            let (w, hh) = image_size(1, size);
            assert!(
                h[2] >= 1 && h[3] >= 1 && h[0] + h[2] <= w && h[1] + h[3] <= hh,
                "{s:?} → {h:?}"
            );
            // Tout ce que couvrait le rectangle est couvert.
            assert!(h[0] * 2 <= s[0] && h[1] * 2 <= s[1], "{s:?} → {h:?}");
            assert!(
                (h[0] + h[2]) * 2 >= s[0] + s[2] && (h[1] + h[3]) * 2 >= s[1] + s[3],
                "{s:?} → {h:?}"
            );
        }
    }

    /// (v190) La salle des miroirs de la démo : un miroir en face, deux murs de miroirs
    /// sur les côtés (le bout de chacun regarde aussi vers la caméra, sur le plan du miroir
    /// d'en face). Les trois miroirs ont leur image, les murs se voient dans celui d'en
    /// face, et le bout des murs n'est jamais pris pour un miroir vu dans celui d'en face.
    /// Tourné vers un mur, on voit l'autre dedans, et ainsi de suite.
    #[test]
    fn the_demo_mirror_room() {
        let rects = [
            // En face (z = 11, faces vers −z).
            rect(2, -1, 11, [5, 51], [11, 54]),
            // Murs des côtés, et leur bout (z = 11, faces vers +z).
            rect(0, 1, 3, [51, 2], [55, 11]),
            rect(0, -1, 12, [51, 2], [55, 11]),
            rect(2, 1, 11, [2, 51], [3, 55]),
            rect(2, 1, 11, [12, 51], [13, 55]),
        ];
        let eye = Vec3::new(8.5, 52.6, 6.5);
        let view = Mat4::look_to_rh(eye, Vec3::new(0.0, -0.12, 1.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05) * view;
        let roots = candidates(rects.iter(), eye, &crate::frustum_planes(vp), RANGE);
        assert_eq!(roots.len(), 3, "{roots:?}");
        let nodes = plan(roots, (vp, eye), (1280, 720), |n| {
            candidates(rects.iter(), n.eye, &n.portal, RANGE)
        });
        assert!(
            nodes
                .iter()
                .all(|n| !(n.plane.axis == 2 && n.plane.side > 0.0)),
            "le bout d'un mur pris pour un miroir : {nodes:?}"
        );
        assert_eq!(
            nodes.iter().filter(|n| n.level == 1).count(),
            3,
            "{nodes:?}"
        );
        assert!(nodes.len() <= 2 * MAX_PLANAR);
        // Les deux murs vus dans le miroir d'en face.
        let front = nodes
            .iter()
            .position(|n| n.level == 1 && n.plane.axis == 2)
            .unwrap();
        let mut walls: Vec<f32> = nodes[front]
            .children
            .iter()
            .map(|&c| nodes[c].plane.coord)
            .collect();
        walls.sort_by(f32::total_cmp);
        assert_eq!(walls, vec![3.0, 12.0], "{nodes:?}");
        // Tourné vers le mur en x = 3 : l'autre dedans, le premier dans l'autre...
        let view = Mat4::look_to_rh(eye, Vec3::new(-1.0, -0.09, 0.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(75f32.to_radians(), 16.0 / 9.0, 0.05) * view;
        let roots = candidates(rects.iter(), eye, &crate::frustum_planes(vp), RANGE);
        let nodes = plan(roots, (vp, eye), (1280, 720), |n| {
            candidates(rects.iter(), n.eye, &n.portal, RANGE)
        });
        let mut k = nodes
            .iter()
            .position(|n| n.level == 1 && n.plane.coord == 3.0)
            .unwrap();
        for depth in 2..=3 {
            let want = if depth % 2 == 0 { 12.0 } else { 3.0 };
            k = *nodes[k]
                .children
                .iter()
                .find(|&&c| nodes[c].plane.axis == 0 && nodes[c].plane.coord == want)
                .unwrap_or_else(|| panic!("pas de mur en {want} au reflet {depth} : {nodes:?}"));
        }
    }

    /// (v190) Un miroir dans une tranche cachée (salle fermée, surface vue d'une grotte
    /// fermée) n'est pas redessiné ; plafond et sol : la tranche de l'air devant eux.
    #[test]
    fn mirrors_in_hidden_sections_are_skipped() {
        let wall = rect(0, 1, 3, [51, 2], [55, 11]);
        assert!(in_sections(&wall, u32::MAX));
        assert!(in_sections(&wall, 1 << 3));
        assert!(!in_sections(&wall, 1 << 2 | 1 << 4));
        // Mur à cheval sur deux tranches (y de 46 à 50).
        let tall = rect(2, -1, 11, [5, 46], [11, 50]);
        assert!(in_sections(&tall, 1 << 2) && in_sections(&tall, 1 << 3));
        // Sol miroir en y = 48 (faces vers le haut) : l'air au-dessus est dans la tranche 3 ;
        // plafond en y = 48 (faces vers le bas) : l'air en dessous, tranche 2.
        let floor = rect(1, 1, 48, [0, 0], [4, 4]);
        let ceiling = rect(1, -1, 48, [0, 0], [4, 4]);
        assert!(in_sections(&floor, 1 << 3) && !in_sections(&floor, 1 << 2));
        assert!(in_sections(&ceiling, 1 << 2) && !in_sections(&ceiling, 1 << 3));
    }

    /// Le cône d'un miroir garde ce qu'on voit à travers lui, et rien de ce qui est
    /// derrière son plan ni à côté.
    #[test]
    fn the_portal_keeps_only_what_the_mirror_shows() {
        // Miroir en z = 0 (x et y de 0 à 4), faces vers +z ; caméra devant, en z = 5.
        let plane = Plane::from_rect(&rect(2, 1, 0, [0, 0], [4, 4]));
        let eye = Vec3::new(2.0, 2.0, 5.0);
        let planes = plane.portal(eye);
        let inside = |p: Vec3| planes.iter().all(|pl| pl.truncate().dot(p) + pl.w >= -1e-4);
        // Devant le miroir, sur l'axe de vue : vu.
        assert!(inside(Vec3::new(2.0, 2.0, 3.0)));
        // Derrière le miroir : jamais.
        assert!(!inside(Vec3::new(2.0, 2.0, -1.0)));
        // Très à côté (hors du cône qui passe par le rectangle).
        assert!(!inside(Vec3::new(40.0, 2.0, 3.0)));
        // Écran : le rectangle du miroir, retourné.
        let view = Mat4::look_at_rh(eye, Vec3::new(2.0, 2.0, 0.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 1.0, 0.05) * view;
        let s = plane.scissor(vp, (1000, 1000), [0, 0, 1000, 1000]).unwrap();
        assert!(s[0] > 0 && s[0] + s[2] < 1000 && s[2] > 100, "{s:?}");
    }

    /// (v387) « Les blocs de fer, d'or et de diamant : l'effet miroir charge 2 blocs de
    /// distance dans le miroir, pas plus ; disparition progressive. » Un plan de métal seul le
    /// dit, sa coupe se reconnaît (même côté de chaque point, normale de longueur
    /// `METAL_CLIP`), il n'a pas de miroir dedans, et son image ne prend que les chunks et
    /// les tranches à portée.
    #[test]
    fn a_metal_image_holds_only_what_is_close_to_the_metal() {
        // Un mur de fer en x = 10 (faces vers −x), un miroir en z = 0, et un métal sur le plan
        // du miroir : celui-là prend l'image entière du miroir.
        let mut planes = vec![Plane::from_rect(&rect(2, 1, 0, [0, 60], [4, 64]))];
        merge(
            &mut planes,
            vec![
                Plane::from_rect(&rect(0, -1, 10, [60, 0], [62, 2])),
                Plane::from_rect(&rect(2, 1, 0, [5, 60], [6, 61])),
            ],
        );
        assert_eq!(planes.len(), 2);
        assert!(!planes[0].metal && planes[0].hi[0] == 6.0, "{:?}", planes[0]);
        assert!(planes[1].metal);
        // Coupes : même signe de chaque côté, au bit près ; longueur de la normale.
        let iron = planes[1];
        let unit = Plane { metal: false, ..iron };
        let (c, u) = (Vec4::from(iron.clip()), Vec4::from(unit.clip()));
        for q in [
            Vec3::new(9.0, 61.0, 1.0),
            Vec3::new(10.0, 61.0, 1.0),
            Vec3::new(11.5, 61.0, 1.0),
        ] {
            let (a, b) = (c.dot(q.extend(1.0)), u.dot(q.extend(1.0)));
            assert_eq!(a, b * METAL_CLIP, "{q}");
        }
        let l1 = |v: Vec4| v.x.abs() + v.y.abs() + v.z.abs();
        assert_eq!(l1(c), METAL_CLIP);
        assert_eq!(l1(u), 1.0);
        const { assert!(METAL_CLIP <= 0.01 && METAL_CLIP > 0.0) };
        // Pas de miroir dans l'image du métal (dans celle du miroir, si).
        let eye = Vec3::new(8.5, 61.6, 1.0);
        let view = Mat4::look_at_rh(eye, Vec3::new(10.0, 61.0, 1.0), Vec3::Y);
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05) * view;
        let mut asked = Vec::new();
        let nodes = plan(vec![iron], (vp, eye), (1600, 900), |n| {
            asked.push(n.plane.metal);
            vec![Plane::from_rect(&rect(2, 1, 0, [8, 60], [10, 63]))]
        });
        assert_eq!(nodes.len(), 1);
        assert!(nodes[0].children.is_empty() && asked.is_empty());
        // Les chunks : celui où l'on est, oui ; un chunk dans le cône mais loin, non (pour un
        // miroir, si) ; les tranches à portée seulement.
        let n = &nodes[0];
        assert!(n.sees(Vec3::new(0.0, 0.0, 0.0), Vec3::new(10.0, 256.0, 16.0)));
        let far = (Vec3::new(-16.0, 0.0, 16.0), Vec3::new(0.0, 256.0, 32.0));
        assert!(aabb_inside(&n.portal, far.0, far.1));
        assert!(!n.sees(far.0, far.1));
        let mirror = Node::new(unit, None, 1, (vp, eye, [0, 0, 1600, 900]), (1600, 900)).unwrap();
        assert!(mirror.sees(far.0, far.1));
        assert_eq!(mirror.sections(), u32::MAX);
        // Œil à 61,6 de haut : 57,6 à 65,6 → tranches 3 (48 à 64) et 4 (64 à 80).
        assert_eq!(n.sections(), 1 << 3 | 1 << 4);
    }

    /// (v387) Ce que garde l'image d'un métal (calcul de `metal_keep` dans world.wgsl et
    /// entity.wgsl, refait ici) : la distance le long du reflet, du point du métal où on voit
    /// une chose jusqu'à elle. Devant soi, c'est la distance au mur ; en rasant le mur, une
    /// chose tout contre lui mais loin le long du mur n'est pas près du point où on la voit.
    #[test]
    fn what_a_metal_shows_is_measured_along_the_reflection() {
        let along = |plane: &Plane, eye: Vec3, p: Vec3| {
            let c = Vec4::from(plane.clip());
            let s = c.x.abs() + c.y.abs() + c.z.abs();
            let cam = plane.reflect(eye);
            let rel = p - cam;
            let h = (c.dot(p.extend(1.0)) / s).max(0.0);
            let across = (c.truncate().dot(rel) / s).max(1e-4);
            rel.length() * h / across
        };
        let keep = |d: f32| {
            let t = ((d - METAL_DEPTH_FADE) / (METAL_DEPTH - METAL_DEPTH_FADE)).clamp(0.0, 1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        // Mur de fer en z = 0 (faces vers +z), l'œil à 1 bloc devant.
        let wall = Plane {
            metal: true,
            ..Plane::from_rect(&rect(2, 1, 0, [0, 60], [16, 64]))
        };
        let eye = Vec3::new(4.0, 61.6, 1.0);
        // Droit devant : la distance au mur.
        for z in [0.5, 1.5, 2.5] {
            let d = along(&wall, eye, Vec3::new(4.0, 61.6, z));
            assert!((d - z).abs() < 1e-4, "{z} {d}");
        }
        // Le même résultat que la géométrie : du point du mur où le rayon (depuis le reflet de
        // l'œil) le traverse jusqu'à la chose.
        let cam = wall.reflect(eye);
        for p in [Vec3::new(6.0, 62.0, 0.3), Vec3::new(13.0, 61.0, 0.3)] {
            let t = -cam.z / (p.z - cam.z);
            let m = cam + (p - cam) * t;
            assert!(m.z.abs() < 1e-5);
            assert!((along(&wall, eye, p) - (p - m).length()).abs() < 1e-3, "{p}");
        }
        // Tout près : entier ; à 1,5 bloc : à moitié ; au-delà de 2 : rien. Et tout contre le
        // mur mais 9 blocs plus loin le long de lui : rien.
        assert_eq!(keep(along(&wall, eye, Vec3::new(4.0, 61.6, 0.8))), 1.0);
        assert!((keep(1.5) - 0.5).abs() < 1e-6);
        assert_eq!(keep(along(&wall, eye, Vec3::new(4.0, 61.6, 2.1))), 0.0);
        assert_eq!(keep(along(&wall, eye, Vec3::new(13.0, 61.6, 0.3))), 0.0);
        // Ce qu'on voit dans le métal est à moins de `METAL_REACH` du reflet de l'œil quand le
        // point du métal est à moins de `METAL_RANGE` de l'œil.
        let m = Vec3::new(5.7, 61.6, 0.0);
        assert!((m - eye).length() <= METAL_RANGE);
        let p = m + (m - cam).normalize() * METAL_DEPTH;
        assert!((along(&wall, eye, p) - METAL_DEPTH).abs() < 1e-3);
        assert!((p - cam).length() <= METAL_REACH + 1e-4);
    }

    /// (v387) Les mêmes valeurs dans les shaders (le bord du reflet sur le métal, de 1 à
    /// 2 blocs de la caméra, comme ce qu'on voit dedans).
    #[test]
    fn the_shaders_use_the_same_metal_values() {
        let world = include_str!("shaders/world.wgsl");
        let entity = include_str!("shaders/entity.wgsl");
        for (src, name) in [(world, "world"), (entity, "entity")] {
            for line in [
                format!("const METAL_DEPTH_FADE: f32 = {METAL_DEPTH_FADE:.1};"),
                format!("const METAL_DEPTH: f32 = {METAL_DEPTH:.1};"),
            ] {
                assert!(src.contains(&line), "{name} : {line}");
            }
        }
        assert!(entity.contains(&format!("const METAL_REACH: f32 = {METAL_REACH:.1};")));
        assert!(world.contains(&format!("const METAL_GONE: f32 = {METAL_RANGE:.1};")));
        assert!(world.contains(&format!("const METAL_FADE: f32 = {METAL_DEPTH_FADE:.1};")));
        // La coupe d'un métal se reconnaît (moins de 0,01), pas celle d'un miroir (1).
        assert!(world.contains("s == 0.0 || s > 0.01"));
        assert!(entity.contains("s > 0.0 && s <= 0.01"));
    }
}
