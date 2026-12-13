//! Rendu via `wgpu` (Vulkan, DirectX 12 ou Metal selon la plateforme).
//!
//! - surface + tampon de profondeur, recréés au redimensionnement ;
//! - un tampon de sommets / d'indices par chunk ;
//! - élimination de ce qui est hors du champ de vision (frustum culling) et tri
//!   de l'avant vers l'arrière (moins de pixels calculés pour rien) ;
//! - profondeur en « Z inversé » avec projection infinie : précision quasi constante
//!   jusqu'à plusieurs kilomètres, sans plan lointain ;
//! - trois passes dans un même render pass : ciel, blocs, réticule.

mod arena;
pub mod atmosphere;
mod bolts;
mod capture;
mod decals;
mod entity;
mod blasts;
mod flames;
mod gpu_timer;
pub mod igpu;
mod occlusion;
mod reflections;
mod smoke;
mod sunmap;
pub use wgpu;
pub mod compile_time;
mod latency;
mod lazy;
mod lights;
mod lissage;
mod netete;
mod overlay;
pub mod perf;
// (v472) Public : le jeu écrit son profil NVIDIA (`pilote::write_profile`).
pub mod pilote;
mod planar;
mod rain;
mod retenue;
pub mod rt;
mod screen;
#[cfg(windows)]
mod screen_copy;
mod sent;
pub mod sky;
mod taa;
pub mod textures;
pub mod thermal;
mod underwater;
pub mod viewmodel;
mod water_mirror;

pub use capture::Screenshot;

pub use bolts::{
    BoltSeg, BOLT, BOLT_BALL, BOLT_BEAM, BOLT_BULB, BOLT_CLOUD_GLOW, BOLT_LIGHT, BOLT_TINT,
};
#[doc(hidden)]
pub use entity::draw_offscreen;
pub use entity::{
    EntityVertex, PlayerInstance, PlayerVertex, FLAME as ENTITY_FLAME, MAX_PLAYERS, PLAYER_SKINS,
};
pub use decals::{
    Decal, KIND_BURN, KIND_DRIP, KIND_HOLE, KIND_SCORCH, KIND_SLASH, KIND_SPLAT, KIND_SPRAY,
    MAX_DECALS,
};
pub use blasts::{Blast, BLAST_BOMB, BLAST_FLASH, BLAST_HE};
pub use flames::Flame;
pub use latency::{LowLatencyKind, Marker};
pub use lights::{
    bounding_sphere, shadow_layout, DynKind, DynLight, DynSettings, DynState, DynStats, GoboImage,
    LightPanel, VoxelBricks, GOBO_SIZE, MAX_DYN_LIGHTS, MAX_GOBOS, MAX_PANELS, SHADOW_QUALITY,
    SHADOW_QUALITY_NAMES,
};
/// (v420) Cache disque des shaders compilés pour DirectX 12 (le jeu le configure au lancement).
pub use minelib_shadercache as shadercache;
pub use overlay::{set_translator, tr, Line, Overlay, Ui};
pub use rain::{Rain, TOPS_N as RAIN_TOPS_N};
pub use screen::ScreenAnchor;
pub use smoke::{SmokeQuality, SmokeVolume};
pub use viewmodel::{ArmVertex, VmVertex, FLAME, NO_TEXTURE};

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};
use minelib_assets::ResourcePack;
use minelib_world::mesh::{MeshData, Vertex};
use minelib_world::ChunkPos;
use winit::window::Window;

const VERTEX_ATTRS: [wgpu::VertexAttribute; 3] =
    wgpu::vertex_attr_array![0 => Float32x3, 1 => Uint32, 2 => Uint32];

/// Disposition des sommets des blocs.
/// (v430) Un module de shader du jeu, sans la borne de boucle que naga ajoute par défaut à
/// chaque boucle (un compteur de 64 bits décompté et testé à chaque tour, contre les boucles sans
/// fin des shaders venus d'ailleurs) : les compilateurs (DXC, FXC) ne savaient plus combien de
/// tours faisaient même les plus simples (quatre lectures d'une ombre, les lumières d'une tuile,
/// les pas de la marche des rayons ou du calcul des ombres), et le payaient à chaque tour. Mêmes
/// calculs, mêmes images ; les accès restent vérifiés.
pub(crate) fn shader_module(device: &wgpu::Device, desc: wgpu::ShaderModuleDescriptor<'_>) -> wgpu::ShaderModule {
    // SAFETY : les shaders du jeu n'ont aucune boucle sans fin (chacune a sa borne : nombre de
    // pas ou de lectures, bits d'un masque vidés un à un) ; vérification des accès gardée.
    unsafe {
        device.create_shader_module_trusted(
            desc,
            wgpu::ShaderRuntimeChecks {
                bounds_checks: true,
                force_loop_bounding: false,
            },
        )
    }
}

pub(crate) fn world_vertex_layout() -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &VERTEX_ATTRS,
    }
}

/// Un pipeline du monde qui dessine dans l'image de l'écran (sans anticrénelage).
#[allow(clippy::too_many_arguments)]
fn surface_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    format: wgpu::TextureFormat,
    label: &str,
    vs: &str,
    fs: &str,
    buffers: &[wgpu::VertexBufferLayout],
    cull: Option<wgpu::Face>,
    depth_write: bool,
    depth_compare: wgpu::CompareFunction,
    blend: Option<wgpu::BlendState>,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            // Le contour du bloc visé est fait de lignes.
            topology: if vs == "vs_outline" {
                wgpu::PrimitiveTopology::LineList
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            front_face: wgpu::FrontFace::Ccw,
            cull_mode: cull,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: depth_write,
            depth_compare,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

/// Passe des reflets (raytracing) : surfaces réfléchissantes seulement, dans l'image des
/// reflets.
fn reflect_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> wgpu::RenderPipeline {
    let vertex_layout = world_vertex_layout();
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("reflets (raytracing)"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_block"),
            compilation_options: Default::default(),
            buffers: std::slice::from_ref(&vertex_layout),
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: true,
            depth_compare: wgpu::CompareFunction::Greater,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_reflect"),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format: reflections::FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

/// Pipelines d'une passe du monde : le ciel et le contour tout de suite, les shaders
/// lourds (blocs, miroirs, translucides) quand ils sont compilés.
struct ScenePipes<'p> {
    sky: &'p wgpu::RenderPipeline,
    outline: &'p wgpu::RenderPipeline,
    heavy: Option<&'p taa::Heavy>,
    /// Anticrénelage temporel (passes à plusieurs cibles).
    taa: bool,
}

pub(crate) const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// Pipelines des lumières de l'éditeur : éclairage différé, cartes d'ombre, rayons.
/// Compilés sur des fils à part la première fois qu'il y a une lumière. Petits : le shader
/// du monde n'en a plus besoin (il laisse albédo et surface à l'éclairage différé).
struct LitPipes {
    deferred: lights::DeferredPipes,
    bake: wgpu::RenderPipeline,
    /// (v496) Le même calcul, ajouté à la carte d'avant (une carte à compléter, `Slot::grow`).
    bake_merge: wgpu::RenderPipeline,
    /// (v251) Cartes de teinte (lumière passée par le verre).
    tint: wgpu::RenderPipeline,
    vl: lights::VlPipes,
    /// Bras à la première personne éclairé par les lumières.
    arm: wgpu::RenderPipeline,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Globals {
    view_proj: [[f32; 4]; 4],
    /// Gardée pour la disposition des uniformes, mais à ne pas lire : retrouver une
    /// direction ou une position avec l'inverse fait tourner ou sauter l'image (voir
    /// [`view_ray`]).
    inv_view_proj: [[f32; 4]; 4],
    cam_pos: [f32; 4],
    fog: [f32; 4],
    sun: [f32; 4],
    sel_min: [f32; 4],
    sel_max: [f32; 4],
    light: [f32; 4],
    cur_view_proj: [[f32; 4]; 4],
    prev_view_proj: [[f32; 4]; 4],
    screen: [f32; 4],
    /// (v190) Passe d'un miroir : plan qui coupe la scène (voir `planar`) ; zéro ailleurs.
    clip: [f32; 4],
    held_pos: [f32; 4],
    held_color: [f32; 4],
    /// Raytracing : x = activé, yzw = coin bas de la grille de blocs.
    rt: [f32; 4],
    /// Sources de lumière proches (nombre dans `light[2]`), voir `PointLight`.
    lights_pos: [[f32; 4]; MAX_LIGHTS],
    lights_col: [[f32; 4]; MAX_LIGHTS],
    mirror_pos: [[f32; 4]; MAX_MIRROR_LIGHTS],
    mirror_col: [[f32; 4]; MAX_MIRROR_LIGHTS],
    mirror_plane: [[f32; 4]; MAX_MIRROR_LIGHTS],
    /// Reflets calculés à part : vue-projection et caméra de leur dernier calcul.
    refl_vp: [[f32; 4]; 4],
    refl_cam: [f32; 4],
    /// Modèle du joueur dans les reflets : nombre de pavés et lumière reçue (rgb).
    ray_info: [f32; 4],
    ray_inv: [[[f32; 4]; 4]; MAX_RAY_BOXES],
    ray_min: [[f32; 4]; MAX_RAY_BOXES],
    ray_max: [[f32; 4]; MAX_RAY_BOXES],
    ray_uv: [[f32; 4]; MAX_RAY_BOXES],
    /// Ombres des joueurs : x = nombre de boîtes ; coins min et max (monde). (v369) max.w :
    /// le bloc qui coupe l'ombre du soleil de la boîte (`pack_sun_cut`).
    shadow_info: [f32; 4],
    shadow_min: [[f32; 4]; MAX_SHADOW_BOXES],
    shadow_max: [[f32; 4]; MAX_SHADOW_BOXES],
    /// (v190) Miroirs redessinés à part (voir `planar`) : vue-projection de leur image, plan
    /// (axe, coordonnée, côté, couche), et leur nombre (x).
    mirror_vp: [[[f32; 4]; 4]; planar::MAX_PLANAR],
    mirror_info: [[f32; 4]; planar::MAX_PLANAR],
    mirror_count: [f32; 4],
    /// (v201) Torches en lumières ponctuelles : centre (xyz) et rayon (w) de la sphère où
    /// leur lumière des blocs laisse la place aux lumières dynamiques ; w = 0 : nulle part.
    torch_swap: [f32; 4],
    /// (v209) Boîtes d'ombre par groupes de voisines (un joueur, en général) : boule qui
    /// contient chaque groupe (centre xyz, rayon w), et ses boîtes (x : la première, y :
    /// après la dernière). `shadow_spans[0].z` : nombre de groupes ; (v369) `[0].w` : rayon de
    /// la boule de toutes les boîtes (bits de f32).
    shadow_groups: [[f32; 4]; MAX_SHADOW_GROUPS],
    shadow_spans: [[u32; 4]; MAX_SHADOW_GROUPS],
    /// (v217) Carte d'ombre du soleil des joueurs (voir `sunmap`) : sa vue-projection, et
    /// x = 1 quand elle est à lire, y = son côté (texels), z = marge de profondeur.
    psm_vp: [[f32; 4]; 4],
    psm_info: [f32; 4],
    /// (v273) Boîtes exactes des ombres des joueurs (tournées avec chaque morceau) : les
    /// trois lignes de la matrice monde → cube unité de chaque boîte (`ShadowBox::to_unit`),
    /// pour l'ombre au soleil et aux torches comme pour les lumières dynamiques.
    shadow_x: [[f32; 4]; MAX_SHADOW_BOXES],
    shadow_y: [[f32; 4]; MAX_SHADOW_BOXES],
    shadow_z: [[f32; 4]; MAX_SHADOW_BOXES],
    /// (v506) x : pixels de l'image du monde par pixel de l'écran (l'échelle de rendu, 1 sans
    /// anticrénelage) : les textures des blocs sont lues au niveau de détail de l'écran (voir
    /// `fine_grad` de world.wgsl). yzw : libres.
    detail: [f32; 4],
    /// (v512) xyz : l'œil de la caméra (celui de la vue, pas son reflet) ; w : le niveau de
    /// l'image de miroir dessinée (0 : la vue de la caméra ; 1 : un miroir vu d'elle ; 2 : vu
    /// dans un miroir…). Près de l'œil, les lumières au mieux, dans la vue et dans les reflets
    /// directs ; dans un reflet de reflet, au plus simple (`mirror_kind` de world.wgsl).
    near: [f32; 4],
}

/// Rayon de la caméra qui passe par le point `ndc` de l'écran, à l'échelle d'une unité de
/// profondeur de vue (composante vers l'avant = 1), tiré des lignes de `view_proj`.
///
/// PIÈGE (ciel en v108, projecteurs en v175) : ne jamais retrouver une direction ou une
/// position avec l'inverse de `view_proj` (un point « proche » ou « lointain » dé-projeté,
/// moins la caméra). La projection du jeu n'a pas de plan lointain (Z inversé, à l'infini)
/// et les coordonnées du monde sont grandes : les arrondis de l'inversion et de la
/// soustraction faussent la direction, et l'image tourne ou saute quand on bouge la vue.
/// Même calcul côté carte graphique : `sky_dir` (world.wgsl), `dl_view_ray` (dynlights.wgsl).
/// Le test `nothing_rebuilds_the_view_with_the_inverse_matrix` refuse tout retour en arrière.
pub fn view_ray(view_proj: Mat4, ndc: [f32; 2]) -> Vec3 {
    let row = |r: usize| {
        Vec3::new(
            view_proj.x_axis[r],
            view_proj.y_axis[r],
            view_proj.z_axis[r],
        )
    };
    let (rx, ry, rw) = (row(0), row(1), row(3));
    let d = (rx - ndc[0] * rw).cross(ry - ndc[1] * rw);
    d / rw.dot(d)
}

/// `view_proj` comptée depuis la caméra : `eye_relative(m) * (p - œil, 1)` donne le même
/// point de l'écran que `m * (p, 1)`, sans la perte de précision des grandes coordonnées
/// (la projection du jeu, sans plan lointain, envoie l'œil en (0, 0, proche, 0)).
pub fn eye_relative(view_proj: Mat4) -> Mat4 {
    Mat4::from_cols(
        view_proj.x_axis,
        view_proj.y_axis,
        view_proj.z_axis,
        Vec4::new(0.0, 0.0, view_proj.w_axis.z, 0.0),
    )
}

/// (v254) Une matrice comptée depuis `from` (`rel × (p − from, 1)`), comptée depuis `to` : le
/// même point de l'écran pour `rel' × (p − to, 1)`. `to − from` : deux grands nombres voisins,
/// exact ; puis petit, sans perte de précision.
pub fn shifted(rel: Mat4, from: Vec3, to: Vec3) -> Mat4 {
    let d = to - from;
    Mat4::from_cols(
        rel.x_axis,
        rel.y_axis,
        rel.z_axis,
        rel.w_axis + rel.x_axis * d.x + rel.y_axis * d.y + rel.z_axis * d.z,
    )
}

/// (v254) `m` (vue-projection du jeu, œil en `eye`) comptée depuis `cam` : la matrice que
/// reçoivent les shaders, qui multiplient `p − caméra` (voir `vs_block` de world.wgsl).
pub fn relative_to(m: Mat4, eye: Vec3, cam: Vec3) -> Mat4 {
    shifted(eye_relative(m), eye, cam)
}

/// (v268) Ce que la caméra a fait d'une image à l'autre (vue-projection du jeu `prev` depuis
/// `prev_eye`, puis `cur` depuis `eye`) : son pas rapporté au plan proche (0,05 : la
/// profondeur relative d'un point immobile change au plus de pas / distance) et l'angle dont
/// son regard a tourné (rad ; la ligne w de la vue-projection est la direction du regard).
pub fn camera_motion(prev: Mat4, prev_eye: Vec3, cur: Mat4, eye: Vec3) -> (f32, f32) {
    let forward = |m: Mat4| Vec3::new(m.x_axis.w, m.y_axis.w, m.z_axis.w).normalize_or_zero();
    let step = (eye - prev_eye).length() / 0.05;
    let turn = forward(prev).dot(forward(cur)).clamp(-1.0, 1.0).acos();
    (step, turn)
}

/// Plan proche de la vue du monde (blocs devant la caméra) : ce qui est plus près est coupé
/// par l'écran. (v305) Le jeu dessine plein ce qu'il coupe du corps du joueur en F5.
pub const NEAR: f32 = 0.05;
/// (v526) Le plus petit facteur de l'échelle de rendu quand l'appareil chauffe
/// (`Renderer::set_heat_scale`).
pub const HEAT_SCALE_MIN: f32 = 0.6;
/// (v526) Jamais une image du monde plus petite que tant de l'écran, même en chauffant.
pub const WORLD_SCALE_MIN: f32 = 0.4;

/// Nombre maximal de boîtes (morceaux de joueurs) qui font de l'ombre. (v236) 64 au lieu de
/// 48 (onze ou douze joueurs au lieu de huit ou neuf) : dans une foule, les plus proches de
/// la caméra et de l'axe de vue ont leur ombre exacte (les autres, celle de l'atlas des
/// joueurs, moins fine). Pas plus : chaque lumière en garde la liste dans deux mots de
/// 32 bits (`DynLight::boxes`).
pub const MAX_SHADOW_BOXES: usize = 64;

/// (v209) Nombre maximal de groupes de boîtes d'ombre (voir `shadow_groups`).
pub const MAX_SHADOW_GROUPS: usize = 16;

/// (v209) Diagonale maximale d'un groupe de boîtes voisines : un joueur (1,9 bloc de haut)
/// y tient, deux joueurs collés aussi.
const SHADOW_GROUP_SPAN: f32 = 4.0;

/// (v369) « L'ombre solaire des joueurs coupée par les blocs » : le bloc plein et opaque que
/// touche, depuis le milieu d'une boîte d'ombre, le rayon opposé au soleil. Un point du monde
/// dont le rayon vers le soleil passe par lui avant d'arriver à la boîte en est caché : il
/// n'a pas l'ombre de la boîte (avant, elle traversait les murs et les sols, jusqu'au sol de
/// l'étage du dessous ou derrière un mur, au soleil, où personne ne la ferait).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SunCut {
    /// Le bloc (monde).
    pub block: [i32; 3],
    /// Axe (0 x, 1 y, 2 z) de la face par laquelle le rayon y entre.
    pub axis: u8,
    /// Ses huit voisins dans le plan de cette face sont pleins aussi (un mur, un sol) : la
    /// coupure fait trois blocs de large (les rayons d'une boîte s'écartent de celui de son
    /// milieu).
    pub wide: bool,
}

/// (v369) Rayon opposé au soleil (blocs) jusqu'où on cherche le bloc de `SunCut` : ses
/// coordonnées tiennent, comptées depuis la boîte, dans 7 bits (`pack_sun_cut`).
pub const SUN_CUT_REACH: f32 = 60.0;

/// (v369) `ShadowBox::sun_cut` pour le shader (`shadow_max[k].w`, un entier exact en f32) :
/// 0 sans bloc, sinon 1 + le bloc compté depuis le coin bas de la boîte arrondi (7 bits par
/// axe, +64), l'axe de sa face (bits 21-22) et `wide` (bit 23).
fn pack_sun_cut(b: &ShadowBox) -> f32 {
    let Some(c) = b.sun_cut else {
        return 0.0;
    };
    let mut p = 0u32;
    for k in 0..3 {
        let d = c.block[k] as i64 - b.min[k].floor() as i64 + 64;
        if !(0..128).contains(&d) {
            return 0.0;
        }
        p |= (d as u32) << (7 * k);
    }
    p |= u32::from(c.axis.min(2)) << 21;
    if c.wide {
        p |= 1 << 23;
    }
    (p + 1) as f32
}

/// (v373) Bit de `ShadowBox::owner` du morceau qui tient une flamme (le bras qui porte la
/// torche, celui où se trouve l'éclair) : il ne fait pas d'ombre à cette lumière-là, ni à la
/// lumière simple de la torche tenue (`FrameParams::held_light`).
pub const NEAR_HELD_LIGHT: u32 = 2;

/// Morceau de joueur qui fait de l'ombre : sa boîte exacte (tournée avec lui), et la
/// boîte alignée sur les axes du monde qui la contient.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowBox {
    /// Boîte englobante dans le monde : ombres du soleil et des torches, lumières
    /// dynamiques qui l'atteignent.
    pub min: [f32; 3],
    pub max: [f32; 3],
    /// Les trois lignes de la matrice qui ramène le monde au cube unité de la boîte exacte
    /// (0 à 1 sur chaque axe) : ombres exactes des lumières dynamiques.
    pub to_unit: [[f32; 4]; 3],
    /// Le soleil l'atteint (aucun bloc entre elle et lui) : sinon, pas d'ombre du soleil.
    pub sunlit: bool,
    /// (v369) Le premier bloc plein derrière elle, à l'opposé du soleil (depuis son
    /// milieu) : son ombre du soleil ne passe pas à travers (un mur, un sol la coupent).
    pub sun_cut: Option<SunCut>,
    /// (v201) À qui est ce morceau (0 : à personne en particulier) : une lumière tenue
    /// (`DynLight::owner`) n'a pas l'ombre de celui qui la tient. (v202) En bits : écarté
    /// d'une lumière qui a un de ses bits.
    pub owner: u32,
}

impl ShadowBox {
    /// Boîte `lo..hi` d'un repère local placé dans le monde par `xf` (local → monde).
    pub fn oriented(xf: Mat4, lo: Vec3, hi: Vec3) -> Self {
        let size = (hi - lo).max(Vec3::splat(1e-6));
        let to_unit = Mat4::from_scale(size.recip()) * Mat4::from_translation(-lo) * xf.inverse();
        let mut min = Vec3::splat(f32::MAX);
        let mut max = Vec3::splat(f32::MIN);
        for k in 0..8 {
            let c = Vec3::new(
                if k & 1 == 0 { lo.x } else { hi.x },
                if k & 2 == 0 { lo.y } else { hi.y },
                if k & 4 == 0 { lo.z } else { hi.z },
            );
            let w = xf.transform_point3(c);
            min = min.min(w);
            max = max.max(w);
        }
        Self {
            min: min.into(),
            max: max.into(),
            to_unit: [0, 1, 2].map(|i| to_unit.row(i).to_array()),
            sunlit: true,
            sun_cut: None,
            owner: 0,
        }
    }
}

/// Uniformes des ombres des joueurs.
struct ShadowGlobals {
    /// Nombre de boîtes (x) et centre de la boule qui les contient toutes (yzw).
    info: [f32; 4],
    min: [[f32; 4]; MAX_SHADOW_BOXES],
    max: [[f32; 4]; MAX_SHADOW_BOXES],
    groups: [[f32; 4]; MAX_SHADOW_GROUPS],
    spans: [[u32; 4]; MAX_SHADOW_GROUPS],
    /// (v273) Lignes de `ShadowBox::to_unit` de chaque boîte (x, y, z).
    rows: [[[f32; 4]; MAX_SHADOW_BOXES]; 3],
}

/// (v209) Groupes de boîtes voisines qui se suivent (les morceaux d'un même joueur se
/// suivent), chacun dans une boule : un rayon qui passe loin de la boule d'un groupe ne
/// touche aucune de ses boîtes, le shader les saute toutes d'un seul essai. Avant, chaque
/// pixel essayait les 48 boîtes dès que le rayon passait dans la boule de toutes (avec les
/// bots, presque partout : la carte entière). Le dernier groupe prend tout ce qui reste.
fn shadow_groups(
    mn: &[[f32; 4]],
    mx: &[[f32; 4]],
) -> ([[f32; 4]; MAX_SHADOW_GROUPS], [[u32; 4]; MAX_SHADOW_GROUPS]) {
    let mut groups = [[0.0; 4]; MAX_SHADOW_GROUPS];
    let mut spans = [[0u32; 4]; MAX_SHADOW_GROUPS];
    let n = mn.len().min(mx.len());
    let diag =
        |lo: &[f32; 3], hi: &[f32; 3]| (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>().sqrt();
    let mut count = 0;
    let mut start = 0;
    while start < n {
        let mut lo = [mn[start][0], mn[start][1], mn[start][2]];
        let mut hi = [mx[start][0], mx[start][1], mx[start][2]];
        let last = count + 1 == MAX_SHADOW_GROUPS;
        let mut end = start + 1;
        while end < n {
            let lo2: [f32; 3] = std::array::from_fn(|k| lo[k].min(mn[end][k]));
            let hi2: [f32; 3] = std::array::from_fn(|k| hi[k].max(mx[end][k]));
            if !last && diag(&lo2, &hi2) > SHADOW_GROUP_SPAN {
                break;
            }
            (lo, hi) = (lo2, hi2);
            end += 1;
        }
        groups[count] = [
            (lo[0] + hi[0]) / 2.0,
            (lo[1] + hi[1]) / 2.0,
            (lo[2] + hi[2]) / 2.0,
            diag(&lo, &hi) / 2.0,
        ];
        spans[count] = [start as u32, end as u32, 0, 0];
        count += 1;
        start = end;
    }
    spans[0][2] = count as u32;
    (groups, spans)
}

/// Uniformes des ombres des joueurs : (nombre, coins min, coins max, groupes).
fn shadow_globals(
    boxes: &[ShadowBox],
    lights: &[[f32; 4]],
    held: Option<[f32; 3]>,
) -> ShadowGlobals {
    let n = boxes.len().min(MAX_SHADOW_BOXES);
    let mut mn = [[0.0; 4]; MAX_SHADOW_BOXES];
    let mut mx = [[0.0; 4]; MAX_SHADOW_BOXES];
    let mut rows = [[[0.0; 4]; MAX_SHADOW_BOXES]; 3];
    for (i, b) in boxes.iter().take(n).enumerate() {
        for (r, row) in rows.iter_mut().zip(b.to_unit) {
            r[i] = row;
        }
        let (a, bb) = (b.min, b.max);
        // Source de lumière la plus proche (à moins de 10 blocs) : la seule dont ce
        // morceau de joueur projette l'ombre (−1 : aucune, −2 : la torche tenue en main).
        // Le shader n'a ainsi qu'un essai par boîte.
        let c = [0, 1, 2].map(|k| (a[k] + bb[k]) / 2.0);
        let d2 = |l: &[f32]| -> f32 { (0..3).map(|k| (l[k] - c[k]).powi(2)).sum() };
        // (v373) Le bras qui tient la torche (`NEAR_HELD_LIGHT`) ne fait pas d'ombre à sa
        // flamme. Avant : le shader écartait toute boîte droite où tombait la flamme, selon
        // l'angle du joueur dans le monde (le ventre, une jambe : son ombre manquait).
        let held = held.filter(|_| b.owner & NEAR_HELD_LIGHT == 0);
        let near = lights
            .iter()
            .enumerate()
            .map(|(j, l)| (j as f32, d2(l)))
            .chain(held.map(|h| (-2.0, d2(&h))))
            .filter(|(_, d2)| *d2 < 100.0)
            .min_by(|x, y| x.1.total_cmp(&y.1));
        // Partie fractionnaire 0,5 : le soleil n'atteint pas la boîte (pas son ombre).
        let shade = if b.sunlit { 0.0 } else { 0.5 };
        mn[i] = [a[0], a[1], a[2], near.map_or(-1.0, |(j, _)| j) + shade];
        // (v369) w : le bloc qui coupe son ombre du soleil (`ShadowBox::sun_cut`).
        mx[i] = [bb[0], bb[1], bb[2], pack_sun_cut(b)];
    }
    // Boule qui contient toutes les boîtes (centre dans `info.yzw`, rayon dans
    // `spans[0].w`, en bits de f32 : v369, avant dans `max[0].w`, qui dit maintenant où un
    // bloc coupe l'ombre) : le shader écarte d'un seul essai les points qu'aucune ombre ne
    // peut toucher (presque tous), au lieu d'essayer chaque boîte.
    let mut info = [n as f32, 0.0, 0.0, 0.0];
    let mut radius = 0.0f32;
    if n > 0 {
        let lo: [f32; 3] =
            std::array::from_fn(|k| mn[..n].iter().map(|b| b[k]).fold(f32::MAX, f32::min));
        let hi: [f32; 3] =
            std::array::from_fn(|k| mx[..n].iter().map(|b| b[k]).fold(f32::MIN, f32::max));
        let r = (0..3).map(|k| (hi[k] - lo[k]).powi(2)).sum::<f32>().sqrt() / 2.0;
        info = [
            n as f32,
            (lo[0] + hi[0]) / 2.0,
            (lo[1] + hi[1]) / 2.0,
            (lo[2] + hi[2]) / 2.0,
        ];
        radius = r;
    }
    let (groups, mut spans) = shadow_groups(&mn[..n], &mx[..n]);
    spans[0][3] = radius.to_bits();
    ShadowGlobals {
        info,
        min: mn,
        max: mx,
        groups,
        spans,
        rows,
    }
}

/// Nombre maximal de pavés du joueur vus dans les reflets. (v256) Dix : le modèle a sept
/// pavés (huit avant, pour six), il en reste autant qu'avant pour l'objet tenu.
pub const MAX_RAY_BOXES: usize = 10;

/// Sorte de pavé du joueur dans les reflets (couleurs calculées par le shader).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RayBoxKind {
    Head,
    Body,
    Arm,
    Leg,
    /// Morceau de bloc tenu : couche de texture, rectangle de la texture (u0, v0, u1, v1)
    /// plaqué sur chaque face, et `glow` s'il s'éclaire lui-même (bâton d'une torche).
    Block {
        layer: u32,
        uv: [f32; 4],
        glow: bool,
    },
    /// Objet tenu : couleur unie (sRGB).
    Flat([u8; 3]),
    /// Lumineux (flamme d'une torche, bâton éclairé par elle) : couleur finale, sans
    /// l'éclairage du lieu.
    Glow([u8; 3]),
    /// Flamme d'une torche tenue (couleur de la flamme, sRGB) : comme `Glow` dans les
    /// reflets ; sur le modèle, animée comme la torche à la première personne.
    Flame([u8; 3]),
}

/// Pavé du modèle du joueur pour les reflets : `world_to_local` ramène un point du monde
/// dans le repère du pavé (en pixels du skin), où il occupe `min`..`max`.
#[derive(Clone, Copy, Debug)]
pub struct RayBox {
    pub world_to_local: Mat4,
    pub min: [f32; 3],
    pub max: [f32; 3],
    pub kind: RayBoxKind,
    /// Partie du corps dans le skin (`Renderer::set_skin`) : 1 jambe gauche, 2 jambe
    /// droite, 3 corps, 4 bras gauche, 5 bras droit, 6 tête ; 0 : dessin par défaut.
    pub part: u8,
    /// (v256) Pavés du corps : taille (largeur, hauteur, profondeur en pixels du skin) de
    /// la partie entière. Le repère du pavé (`world_to_local`) est celui de ces pixels (x :
    /// colonnes, y : rangées depuis le bas, z : de l'avant vers l'arrière) et le pavé
    /// (`min`, `max`) le morceau qu'il en montre : la poitrine et le ventre se partagent le
    /// corps du skin, une jambe n'en montre que trois colonnes sur quatre.
    pub full: [f32; 3],
}

/// Uniformes des pavés du joueur : (nombre et lumière, matrices, coins min, coins max).
type RayGlobals = (
    [f32; 4],
    [[[f32; 4]; 4]; MAX_RAY_BOXES],
    [[f32; 4]; MAX_RAY_BOXES],
    [[f32; 4]; MAX_RAY_BOXES],
    [[f32; 4]; MAX_RAY_BOXES],
);

fn ray_globals(boxes: &[RayBox], light: [f32; 3]) -> RayGlobals {
    let n = boxes.len().min(MAX_RAY_BOXES);
    let mut inv = [[[0.0; 4]; 4]; MAX_RAY_BOXES];
    let mut mn = [[0.0; 4]; MAX_RAY_BOXES];
    let mut mx = [[0.0; 4]; MAX_RAY_BOXES];
    let mut uv = [[0.0, 0.0, 1.0, 1.0]; MAX_RAY_BOXES];
    for (i, b) in boxes.iter().take(n).enumerate() {
        inv[i] = b.world_to_local.to_cols_array_2d();
        let (kind, extra) = match b.kind {
            RayBoxKind::Head | RayBoxKind::Body | RayBoxKind::Arm | RayBoxKind::Leg => {
                uv[i] = [b.full[0], b.full[1], b.full[2], 0.0];
                let kind = match b.kind {
                    RayBoxKind::Head => 0.0,
                    RayBoxKind::Body => 1.0,
                    RayBoxKind::Arm => 2.0,
                    _ => 3.0,
                };
                (kind, b.part as f32)
            }
            RayBoxKind::Block {
                layer,
                uv: rect,
                glow,
            } => {
                uv[i] = rect;
                (if glow { 7.0 } else { 4.0 }, layer as f32)
            }
            RayBoxKind::Flat(c) => (
                5.0,
                (c[0] as u32 * 65536 + c[1] as u32 * 256 + c[2] as u32) as f32,
            ),
            RayBoxKind::Glow(c) | RayBoxKind::Flame(c) => (
                6.0,
                (c[0] as u32 * 65536 + c[1] as u32 * 256 + c[2] as u32) as f32,
            ),
        };
        mn[i] = [b.min[0], b.min[1], b.min[2], kind];
        mx[i] = [b.max[0], b.max[1], b.max[2], extra];
    }
    ([n as f32, light[0], light[1], light[2]], inv, mn, mx, uv)
}

/// Nombre maximal de reflets de sources de lumière par les miroirs.
pub const MAX_MIRROR_LIGHTS: usize = 16;

/// Image d'une source de lumière derrière un miroir plan : la lumière renvoyée par le
/// miroir éclaire les blocs comme si elle venait de là.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorLight {
    pub pos: [f32; 3],
    pub rgb: [u8; 3],
    pub reach: f32,
    /// Plan du miroir : axe (0 x, 1 y, 2 z), coordonnée, côté éclairé (+1 / −1).
    pub axis: u8,
    pub coord: f32,
    pub side: f32,
}

/// Nombre maximal de sources de lumière envoyées au shader (les plus proches).
pub const MAX_LIGHTS: usize = 32;

/// Source de lumière ponctuelle (flamme de torche, bloc lumineux) : reflets et éclairage
/// des surfaces vues dans les miroirs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    pub pos: [f32; 3],
    /// Rayon de la flamme visible dans les reflets (0 = bloc lumineux, déjà dans la grille).
    pub size: f32,
    /// Couleur (sRGB, intensité 0..255 par canal).
    pub rgb: [u8; 3],
    /// Portée (blocs).
    pub reach: f32,
}

/// Paramètres d'une image, fournis par le jeu.
pub struct FrameParams<'a> {
    /// Position de la caméra (les yeux, ou derrière le joueur à la 3e personne).
    pub eye: Vec3,
    /// (v194) Surface de l'eau au-dessus de la caméra, quand elle est sous l'eau ou tout
    /// près : ce qu'elle voit sous la ligne de l'eau est bleuté.
    pub water_level: Option<f32>,
    /// (v200) Niveau de l'eau qu'on voit, où se reflètent les joueurs et les objets (essai,
    /// voir `water_mirror`) ; None : pas de reflets dans l'eau.
    pub water_mirror: Option<f32>,
    /// Yeux du joueur (torche tenue en main), même à la 3e personne.
    pub player_eye: Vec3,
    pub view: Mat4,
    pub fov_y: f32,
    pub fog_start: f32,
    pub fog_end: f32,
    /// Boîte (coins min, max, en coordonnées monde) du bloc visé.
    pub selected: Option<([f32; 3], [f32; 3])>,
    /// (v480) Cette boîte est celle d'un écran vidéo : son contour est dessiné sans le décalage
    /// sous-pixel de l'anticrénelage, comme l'écran (voir `vs_outline`).
    pub selected_screen: bool,
    pub time: f32,
    /// Horloge du ciel (dérive des nuages) : n'avance que si l'heure avance.
    pub sky_time: f32,
    /// Lumière du jour : 1 = plein jour, 0 = nuit.
    pub daylight: f32,
    /// Direction vers le soleil (unitaire).
    pub sun: [f32; 3],
    /// (v216) Direction vers la lune.
    pub moon: [f32; 3],
    /// (v216) Météo vue par le ciel : couverture de nuages, pluie, orage, vent.
    pub weather: sky::SkyWeather,
    /// (v216) Lueur d'un éclair dans les nuages : côté d'où elle vient (x, z, unitaire) et
    /// force (0 … 1). (v237) Puis le sinus de sa hauteur dans le ciel, et 0 (tout ce côté
    /// du ciel s'allume) … 1 (une tache autour de lui).
    pub sky_flash: [f32; 5],
    /// (v217) Sol au-delà du monde chargé, vu sous l'horizon : couleur du dessus des blocs
    /// du lointain (linéaire, sans éclairage, voir `Renderer::layer_mean`) et sa hauteur ;
    /// `None` : inconnu à cette image. Et la distance de brume de ce sol (blocs).
    pub far_ground: Option<([f32; 3], f32)>,
    pub haze_len: f32,
    /// (v216) Éclairs : segments lumineux dans le monde, et à la première personne (dans la
    /// main, déjà placés à l'écran).
    pub bolts: &'a [BoltSeg],
    pub hand_bolts: &'a [BoltSeg],
    /// (v216) Pluie.
    pub rain: Rain<'a>,
    /// (v216) Flammes du molotov.
    pub flames: &'a [Flame],
    /// (v372) Explosions en cours (grenade, flash, bombe).
    pub blasts: &'a [Blast],
    /// (v249) Traces sur les blocs en mode FPS (sang, impacts, suie), gardées jusqu'à la fin
    /// de la manche : la liste, son numéro de révision (elle n'est renvoyée à la carte que
    /// s'il a changé) et l'horloge de leurs heures de naissance.
    pub decals: (&'a [Decal], u64, f32),
    /// Interface (inventaire, barre d'objets…) dessinée par-dessus tout.
    pub ui: Option<&'a Ui>,
    /// Main et objet tenu (triangles déjà projetés).
    pub viewmodel: &'a [VmVertex],
    /// Bras à la première personne (dessiné avant la main), éclairé comme le modèle du
    /// joueur, lumières dynamiques comprises.
    pub arm: &'a [ArmVertex],
    /// Entités dans le monde (modèle du joueur à la 3e personne), coordonnées monde.
    pub entities: &'a [EntityVertex],
    /// Les premiers sommets d'`entities` suivent la caméra (modèle du joueur local) ; les
    /// autres sont fixés dans le monde.
    pub entities_follow: usize,
    /// (v290) Les derniers sommets d'`entities` disent leur mouvement : pour chacun, dans
    /// l'ordre, sa place dans le monde à l'image d'avant (L'Évidé, le corps du joueur local
    /// en F5 : l'anticrénelage les reprend là où ils étaient, sans traînée). Vide : aucun.
    pub entities_moved: &'a [[f32; 3]],
    /// Entités fixes qui changent rarement (têtes par zone, cadres) : (identifiant,
    /// triangles, version) ; chaque lot n'est renvoyé à la carte graphique que quand sa
    /// version change.
    pub static_entities: &'a [(u64, &'a [EntityVertex], u64)],
    /// (v172) Les autres joueurs : un modèle commun (`Renderer::set_player_mesh`) posé et
    /// éclairé par instance, avec leur skin (`Renderer::set_player_skin`).
    pub players: &'a [PlayerInstance],
    /// Torche tenue en main : couleur (sRGB) et portée en blocs.
    pub held_light: Option<([u8; 3], f32)>,
    /// Flamme de la torche tenue (bout de la torche dans la main du modèle du joueur) ;
    /// sinon un peu devant les yeux.
    pub held_light_pos: Option<Vec3>,
    /// Le joueur (et l'objet tenu) vu dans les reflets, et la lumière qu'il reçoit.
    pub ray_boxes: &'a [RayBox],
    /// Fumigènes à dessiner en volume.
    pub smokes: &'a [SmokeVolume<'a>],
    pub ray_light: [f32; 3],
    /// Morceaux des joueurs qui font de l'ombre (soleil, torches, lumières dynamiques).
    pub shadow_boxes: &'a [ShadowBox],
    /// (v217) Les autres joueurs à moins de `player_shadow_distance` de la caméra, qui font
    /// leur ombre au soleil par la carte (voir `sunmap`) : ceux qui n'ont pas de boîtes
    /// exactes dans `shadow_boxes`.
    pub sun_casters: &'a [PlayerInstance],
    pub player_shadow_distance: f32,
    /// (v220) Tous les autres joueurs à moins de `player_shadow_distance` de la caméra : leur
    /// ombre aux lumières dynamiques, par l'atlas des joueurs (voir `lights::EntJob`), en
    /// plus des boîtes exactes des plus proches.
    pub light_casters: &'a [PlayerInstance],
    /// Écran de debug (F3) à afficher par-dessus la scène.
    pub overlay: Option<&'a Overlay>,
    /// (v190) Ce que seuls les miroirs montrent (à la première personne) : le modèle du
    /// joueur local (avec son skin) et l'objet qu'il tient (triangles, monde).
    pub mirror_self: Option<PlayerInstance>,
    pub mirror_held: &'a [EntityVertex],
}

#[derive(Default, Debug, Clone, Copy)]
pub struct FrameStats {
    pub chunks_drawn: usize,
    pub chunks_total: usize,
    pub triangles: usize,
}

/// Identifiant d'un maillage sur le GPU.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum MeshKey {
    Chunk(ChunkPos),
}

struct ChunkGpu {
    /// Emplacement dans les grands tampons partagés (voir `arena`).
    slot: arena::Slot,
    count: u32,
    /// Triangles qui reflètent, rangés après les opaques, puis les translucides.
    reflective: u32,
    /// Morceaux non vides des opaques, dans l'ordre du tampon : (direction 0..6, tranche,
    /// début relatif, nombre d'indices). Tranche 255 : toujours dessiné (pas de découpage).
    ranges: Vec<(u8, u8, u32, u32)>,
    /// Triangles translucides, rangés après les opaques dans le même tampon d'indices.
    translucent: u32,
    bytes: u64,
    min: Vec3,
    max: Vec3,
    /// (v448) La boîte de ses seules faces translucides (coins bas et haut ; sans elles, celle
    /// du chunk) : la passe des lumières sur l'eau n'a lieu que si une lumière porte jusque-là
    /// (`DynGpu::reaches_any`). Celle du chunk entier monte du fond au sommet : une lumière
    /// posée au-dessus d'un lac lointain l'aurait toujours touchée.
    water: (Vec3, Vec3),
    /// (v190) Miroirs du chunk (voir `MirrorRect`, `planar`).
    mirrors: Vec<minelib_world::mesh::MirrorRect>,
    /// (v223) Ses faces de métal (miroirs de près : voir `planar::METAL_RANGE`).
    metals: Vec<minelib_world::mesh::MirrorRect>,
    /// (v479) Ses commandes de dessin de la dernière préparation (`Renderer::cull`), avec ce
    /// dont elles dépendent (`facing_sig`) et ses triangles : refaites seulement quand ça
    /// change (l'œil passe de l'autre côté d'une de ses faces ou dans une autre tranche de
    /// hauteur, ses tranches visibles changent).
    cmds_cache: Option<(u64, Vec<u8>, u64)>,
}

/// Commandes de dessin indirect d'un chunk (faces tournées vers la caméra, tranches
/// visibles), ajoutées à `cmds` ; `groups` : (page, première commande, nombre). Renvoie le
/// nombre de triangles dessinés.
fn chunk_commands(
    c: &ChunkGpu,
    mask: u32,
    eye: Vec3,
    cmds: &mut Vec<u8>,
    groups: &mut Vec<(usize, u32, u32)>,
) -> u64 {
    // Directions de faces qui peuvent être tournées vers la caméra : une face +X n'est
    // visible que si l'œil est du côté +X de son plan, donc au-delà du bord −X du chunk.
    let visible = [
        eye.x > c.min.x,
        eye.x < c.max.x,
        eye.y > c.min.y,
        eye.y < c.max.y,
        eye.z > c.min.z,
        eye.z < c.max.z,
        true,
    ];
    let mut push = |cmds: &mut Vec<u8>, start: u32, count: u32| {
        let n = (cmds.len() / 20) as u32;
        match groups.last_mut() {
            Some(g) if g.0 == c.slot.page => g.2 += 1,
            _ => groups.push((c.slot.page, n, 1)),
        }
        let args = wgpu::util::DrawIndexedIndirectArgs {
            index_count: count,
            instance_count: 1,
            first_index: start,
            base_vertex: c.slot.vstart as i32,
            first_instance: 0,
        };
        cmds.extend_from_slice(args.as_bytes());
    };
    // Groupes consécutifs visibles fusionnés en une seule commande.
    let mut run: Option<(u32, u32)> = None;
    let mut tris = 0u64;
    let base = c.slot.istart as u32;
    for &(k, sec, rel, n) in &c.ranges {
        let (y0, y1) = (sec as f32 * 16.0, sec as f32 * 16.0 + 16.0);
        let facing = match k {
            2 if sec != 255 => eye.y > y0,
            3 if sec != 255 => eye.y < y1,
            _ => visible[k as usize],
        };
        let shown = facing && (sec == 255 || mask & (1 << sec) != 0);
        let first = base + rel;
        if shown {
            run = Some(match run {
                Some((s, len)) if s + len == first => (s, len + n),
                Some((s, len)) => {
                    push(cmds, s, len);
                    (first, n)
                }
                None => (first, n),
            });
            tris += n as u64 / 3;
        } else if let Some((s, len)) = run.take() {
            push(cmds, s, len);
        }
    }
    if let Some((s, len)) = run {
        push(cmds, s, len);
    }
    tris
}

/// (v479) Ce dont dépendent les commandes de dessin d'un chunk (`chunk_commands`), en un
/// nombre : de quel côté de chacune de ses faces est l'œil, sa hauteur comptée en tranches
/// (les faces du haut et du bas de chaque tranche) et les tranches visibles. Le même nombre :
/// les mêmes commandes. `NO_SIG` quand l'œil n'est pas un nombre (jamais gardé).
fn facing_sig(c: &ChunkGpu, mask: u32, eye: Vec3) -> u64 {
    if !eye.is_finite() {
        return NO_SIG;
    }
    let side = [
        eye.x > c.min.x,
        eye.x < c.max.x,
        eye.y > c.min.y,
        eye.y < c.max.y,
        eye.z > c.min.z,
        eye.z < c.max.z,
    ];
    let mut sig = 0u64;
    for (i, s) in side.into_iter().enumerate() {
        sig |= (s as u64) << i;
    }
    // Faces du haut d'une tranche `sec` tournées vers l'œil : œil.y > 16·sec, soit sec < f avec
    // f = œil.y / 16 (exact : une division par 16) ; du bas : œil.y < 16·sec + 16, soit
    // sec > f − 1. Pour une tranche entière, fixé par ⌈f⌉ et ⌊f⌋ (bornés : au-delà, rien ne
    // change pour les tranches 0 à 254).
    let f = eye.y / 16.0;
    let lo = (f.floor().clamp(-1.0, 256.0) + 1.0) as u64;
    let hi = (f.ceil().clamp(-1.0, 256.0) + 1.0) as u64;
    sig | (lo << 6) | (hi << 15) | ((mask as u64) << 24)
}

/// (v479) Voir `facing_sig`.
const NO_SIG: u64 = u64::MAX;

/// (v479) Les commandes de dessin des chunks `items` (dans cet ordre, avec leurs tranches
/// visibles), ajoutées à `cmds`, groupées par page dans `groups` (page, première commande,
/// nombre) : celles gardées de la dernière fois (`ChunkGpu::cmds_cache`) quand elles sont
/// encore justes, recopiées telles quelles, sinon refaites (`chunk_commands`) et notées dans
/// `fresh` (chunk, signature, octets de `cmds`, triangles) pour être gardées. Les mêmes
/// commandes, dans le même ordre, que `chunk_commands` chunk après chunk. Renvoie les
/// triangles dessinés.
fn assemble_commands<'a>(
    items: impl IntoIterator<Item = (MeshKey, &'a ChunkGpu, u32)>,
    eye: Vec3,
    cmds: &mut Vec<u8>,
    groups: &mut Vec<(usize, u32, u32)>,
    fresh: &mut Vec<(MeshKey, u64, std::ops::Range<usize>, u64)>,
) -> u64 {
    let mut scratch = Vec::new();
    let mut tris = 0u64;
    for (key, c, mask) in items {
        if c.count == 0 {
            continue;
        }
        let start = cmds.len();
        let sig = facing_sig(c, mask, eye);
        tris += match &c.cmds_cache {
            Some((s, bytes, t)) if *s == sig && sig != NO_SIG => {
                cmds.extend_from_slice(bytes);
                *t
            }
            _ => {
                scratch.clear();
                let t = chunk_commands(c, mask, eye, cmds, &mut scratch);
                fresh.push((key, sig, start..cmds.len(), t));
                t
            }
        };
        let n = ((cmds.len() - start) / 20) as u32;
        if n > 0 {
            match groups.last_mut() {
                Some(g) if g.0 == c.slot.page => g.2 += n,
                _ => groups.push((c.slot.page, (start / 20) as u32, n)),
            }
        }
    }
    tris
}

/// Clé du cache de tri : vue-projection, caméra, distance max, versions des maillages et
/// de la visibilité des grottes.
type CullKey = ([f32; 16], [f32; 3], f32, u64, u64);

pub struct Renderer {
    /// Reflex / Anti-Lag 2 (déclaré en premier : libéré avant le device).
    latency: Option<latency::LowLatency>,
    /// Capture d'écran demandée (F2), relue quelques images plus tard.
    capture: capture::Capture,
    /// (v204) Image de la fenêtre prise d'avance, à la fin de l'image d'avant (voir
    /// `next_frame`). Déclarée avant `surface` : rendue avant elle.
    ahead: Option<wgpu::SurfaceTexture>,
    /// (v204) Images envoyées à la carte et pas encore attendues, la plus ancienne d'abord
    /// (voir `next_frame`).
    in_flight: std::collections::VecDeque<wgpu::SubmissionIndex>,
    /// (v430) Images présentées (une sur `PRESENT_SAMPLE` : sorte de présentation au bilan).
    present_samples: u64,
    /// (v443) Au relevé d'avant : images envoyées à l'écran, images qui y sont arrivées,
    /// rafraîchissements de l'écran (`Renderer::note_present_mode`).
    #[cfg_attr(not(windows), allow(dead_code))]
    present_stats: Option<(u32, u32, u32)>,
    /// (v443) Les modes d'affichage que propose la fenêtre (`set_tear_free` y choisit).
    present_modes: Vec<wgpu::PresentMode>,
    /// (v204) Images envoyées, et images finies par la carte (comptées quand elle le dit).
    sent: u64,
    done: std::sync::Arc<std::sync::atomic::AtomicU64>,
    /// (v204) Images que la carte peut avoir en file quand le jeu lit les entrées.
    queue_depth: usize,
    /// Anticrénelage temporel (TAA), si activé.
    taa: Option<taa::Taa>,
    /// (v216) Ciel : atmosphère et nuages.
    sky: sky::Sky,
    world_layout: wgpu::PipelineLayout,
    world_shader: wgpu::ShaderModule,
    surface: wgpu::Surface<'static>,
    device: wgpu::Device,
    queue: wgpu::Queue,
    config: wgpu::SurfaceConfiguration,
    depth: wgpu::TextureView,
    globals: wgpu::Buffer,
    bgl: wgpu::BindGroupLayout,
    block_sampler: wgpu::Sampler,
    /// Groupes de liaison du monde ; `bind_groups[i]` lit l'image de reflets `i`.
    bind_groups: [wgpu::BindGroup; 2],
    block_view: wgpu::TextureView,
    /// (v217) Couleur moyenne de chaque image de bloc (linéaire) : le sol lointain prend
    /// celle du relief autour.
    layer_means: Vec<[f32; 3]>,
    refl: reflections::Reflections,
    pub pack_name: String,
    /// Pipelines du monde sans anticrénelage (essais) : compilés à la première utilisation.
    plain: std::sync::OnceLock<taa::Heavy>,
    /// Passe des reflets : prête un peu après le lancement.
    reflect_pipeline: lazy::Lazy<wgpu::RenderPipeline>,
    /// (v190) Miroirs redessinés sans raytracing (voir `planar`), et leurs pipelines
    /// (prêts un peu après le lancement).
    planar: planar::Planar,
    /// (v506) Ce que voient les images des miroirs, gardé d'une image à l'autre (voir
    /// `Sights`).
    sights: Sights,
    planar_pipes: lazy::Lazy<planar::Pipes>,
    /// (v200) Joueurs et objets reflétés dans l'eau, sans raytracing (voir `water_mirror`),
    /// et le pipeline de ses blocs.
    water_mirror: water_mirror::WaterMirror,
    /// (v217) Carte d'ombre du soleil des joueurs (voir `sunmap`), et le groupe du monde de
    /// sa passe.
    sun_map: sunmap::SunMap,
    sun_group: wgpu::BindGroup,
    water_mirror_pipe: lazy::Lazy<wgpu::RenderPipeline>,
    sky_pipeline: wgpu::RenderPipeline,
    outline_pipeline: wgpu::RenderPipeline,
    /// Le contour du bloc visé est-il à dessiner ?
    outline: bool,
    meshes: HashMap<MeshKey, ChunkGpu>,
    arena: arena::Arena,
    /// Commandes de dessin indirect de l'image (une par chunk visible), et leur tampon.
    indirect: wgpu::Buffer,
    indirect_cap: u64,
    /// Groupes (page, première commande, nombre) de la liste opaque.
    page_groups: Vec<(usize, u32, u32)>,
    /// La carte sait dessiner plusieurs maillages en un appel (`MULTI_DRAW_INDIRECT`).
    multi_draw: bool,
    /// (v374) Ce qui a changé dans la scène depuis la dernière image, pour l'anticrénelage :
    /// la boîte (dans le monde) de chaque maillage posé ou retiré et de chaque lumière
    /// modifiée. Projetées à l'image suivante, leurs cases de l'écran sont traitées « comme en
    /// mouvement » quelques images (`taa::TILES`). Jusqu'à la v373 : un compteur pour tout
    /// l'écran (`mesh_changes`, `dyn_changes`).
    changed_boxes: Vec<(Vec3, Vec3)>,
    /// (v374) Tout a changé (un réglage commun des lumières, trop de boîtes).
    changed_all: bool,
    draw_list: Vec<(f32, MeshKey)>,
    /// (v197) Dessins des chunks qui reflètent et des translucides, préparés par `cull`
    /// (page, premier indice, nombre d'indices, premier sommet) : les passes parcouraient
    /// les ~1 000 chunks visibles et cherchaient chacun dans la table, trois fois par
    /// image, pour n'en dessiner que quelques-uns.
    reflect_draws: Vec<(usize, u32, u32, i32)>,
    translucent_draws: Vec<(usize, u32, u32, i32)>,
    /// (v448) Les boîtes des chunks de `translucent_draws` (coins bas et haut) : la passe des
    /// lumières sur l'eau n'a lieu que si une lumière porte jusqu'à l'une d'elles.
    translucent_boxes: Vec<(Vec3, Vec3)>,
    /// (v479) Les chunks de `draw_list` qui ont des miroirs ou des faces de métal, dans le même
    /// ordre, avec leurs tranches visibles (`cull`) : `prepare_mirrors` ne parcourt plus toute
    /// la liste (deux recherches par chunk) à chaque image.
    mirror_chunks: Vec<(MeshKey, u32)>,
    /// (v448) Anticrénelage allégé demandé (`set_aa_economy`), gardé si l'anticrénelage est
    /// refait.
    aa_economy: bool,
    /// Triangles des deux listes ci-dessus (pour le bilan).
    extra_triangles: usize,
    overlay: overlay::OverlayRenderer,
    viewmodel: viewmodel::ViewModel,
    /// (v194) Rendu bleuté sous la ligne de l'eau.
    underwater: underwater::Underwater,
    entities: entity::Entities,
    screen: screen::Screen,
    /// Fumigènes en volume.
    smokes: smoke::Smokes,
    bolts: bolts::Bolts,
    rain: rain::RainRenderer,
    /// (v216) Profondeur du monde pour les éclairs et la pluie dessinés après
    /// l'anticrénelage.
    scene_depth: bolts::SceneDepth,
    flames: flames::Flames,
    blasts: blasts::Blasts,
    decals: decals::Decals,
    voxels: rt::Voxels,
    /// Lumières dynamiques (éditeur de lumières) : ombres, volumétrique, gobos.
    dyn_gpu: lights::DynGpu,
    /// Leurs shaders, compilés à la première lumière posée (`Err` : refusés par la carte ou
    /// son pilote ; le jeu continue sans elles).
    lit: Option<lazy::Lazy<Result<LitPipes, String>>>,
    /// (v295) Durées attendues des compilations du monde et des lumières (s ; celles des
    /// lancements précédents, voir `compile_time`), pour l'écran de chargement.
    compile_expect: [f32; 2],
    /// (v198) Blocs vus dans les miroirs, éclairés par les lumières de l'éditeur.
    planar_lit: Option<lazy::Lazy<Result<wgpu::RenderPipeline, String>>>,
    /// (v201) Torches en lumières ponctuelles : centre et rayon de la sphère où chaque bloc
    /// lumineux a sa lumière dynamique (voir `set_torch_swap`).
    torch_swap: Option<(Vec3, f32)>,
    /// Skin des reflets envoyé à la carte (voir `set_skin`).
    skin_key: Option<usize>,
    gpu_timer: Option<gpu_timer::GpuTimer>,
    cull_cmds: Vec<u8>,
    /// (v479) Les boîtes des maillages de `meshes` avec leurs tranches visibles (`vis`), à la
    /// suite : la préparation de chaque image les parcourt sans chercher dans les tables ;
    /// refaites seulement quand des maillages ou les tranches visibles changent (pour quels
    /// `mesh_version` et `vis_version`).
    cull_boxes: Vec<(Vec3, Vec3, MeshKey, u32)>,
    cull_boxes_for: Option<(u64, u64)>,
    /// Dernier tri (caméra, chunks, visibilité) et son résultat, réutilisés si rien n'a changé.
    cull_key: Option<CullKey>,
    cull_stats: FrameStats,
    mesh_version: u64,
    vis_version: u64,
    /// Échelle de rendu du monde (0,5 … 1).
    render_scale: f32,
    /// (v526) Facteur de l'échelle de rendu quand l'appareil chauffe (`set_heat_scale` ; 1 sinon).
    heat_scale: f32,
    /// Triangles opaques réellement envoyés à la dernière image (faces cachées retirées).
    drawn_triangles: u64,
    /// Passages par l'air des tranches de chaque chunk, tranches visibles calculées depuis
    /// la caméra (voir `occlusion`), et calcul en cours. (v479) Partagés avec le calcul en
    /// cours (`Arc`) : le lancer ne recopie plus toute la table sur le fil des images (plus
    /// d'un demi-mégaoctet à 32 chunks de distance, jusqu'à dix fois par seconde quand des
    /// chunks arrivent) ; elle n'est recopiée que si un chunk change pendant le calcul.
    conn: std::sync::Arc<HashMap<ChunkPos, [u64; minelib_world::mesh::SECTIONS]>>,
    vis: HashMap<ChunkPos, u32>,
    vis_cam: Option<(ChunkPos, i32)>,
    vis_dirty: bool,
    vis_job: Option<std::sync::mpsc::Receiver<HashMap<ChunkPos, u32>>>,
    vis_launch: Option<std::time::Instant>,
    cave_culling: bool,
    /// Reflets calculés à leur propre rythme (désactivé : synchronisés avec chaque image).
    async_reflections: bool,
    lights_pos: [[f32; 4]; MAX_LIGHTS],
    lights_col: [[f32; 4]; MAX_LIGHTS],
    light_count: usize,
    mirror_lights: [[[f32; 4]; MAX_MIRROR_LIGHTS]; 3],
    mirror_count: usize,
    /// Reflets en raytracing (option graphique).
    raytracing: bool,
    /// Qualité du raytracing ajustée au temps GPU mesuré.
    rt_quality: rt::RtQuality,
    /// (v472) Les rayons de lumière lissés avec la réserve de la carte au-delà de la fréquence
    /// de l'écran (`lissage.rs`).
    lissage: lissage::Rays,
    /// (v506) L'échelle de rendu qui monte avec la réserve de la partie graphique intégrée
    /// (`netete.rs`).
    sharpness: netete::Sharpness,
    /// (v496) La chaîne d'images de Windows qui retient le jeu (`retenue.rs`) : son suivi, la fin
    /// de l'image d'avant, l'heure de départ de ses mesures, la fréquence de l'écran (pour le
    /// journal) et la fenêtre au premier plan (`set_foreground`).
    retenue: retenue::Retenue,
    hold_mark: Option<std::time::Instant>,
    hold_t0: std::time::Instant,
    screen_hz: Option<f32>,
    foreground: bool,
    pub adapter_name: String,
    /// Type de la carte qui dessine (dédiée, intégrée, logicielle…).
    pub device_type: wgpu::DeviceType,
    pub backend: String,
    /// (v420) Le compilateur des shaders : « DXC » ou « FXC » sous DirectX 12, « naga » sinon.
    pub shader_compiler: &'static str,
}

/// (v228) Carte voulue pour le rendu : la partie graphique intégrée au processeur (moins de
/// chaleur, moins de batterie ; ou l'écran branché dessus) plutôt que la plus puissante. Lue
/// à la création du rendu (`Renderer::new`) : un changement compte au prochain lancement.
static PREFER_INTEGRATED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// (v228) Voir `PREFER_INTEGRATED`.
pub fn prefer_integrated(on: bool) {
    PREFER_INTEGRATED.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// (v420) dxcompiler.dll, le compilateur de shaders récent de Microsoft (DXC), prêt sur le
/// disque (le jeu l'extrait de lui-même : `minelib::dxc`) ; pas donné : FXC, celui de Windows.
static DXC_DLL: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();

/// (v420) Le compilateur DXC à utiliser sous DirectX 12 (à donner avant `Renderer::new`).
/// « Raccourcir l'attente elle-même, en passant au compilateur plus récent de Microsoft
/// (DXC) » (Viendax, 29 novembre 2026, 23 h 12) : avec FXC, 25 s avant d'ouvrir la fenêtre et
/// plus d'une minute de compilations en tâche de fond chez lui ; mesuré dans le cloud, DXC
/// compile tous les shaders du jeu (125 points d'entrée) en 22 s sur un seul cœur.
pub fn set_dxc(dll: std::path::PathBuf) {
    let _ = DXC_DLL.set(dll);
}

/// (v420) Le compilateur des shaders que donne `desc` sous DirectX 12.
fn shader_compiler_name(desc: &wgpu::InstanceDescriptor) -> &'static str {
    match desc.backend_options.dx12.shader_compiler {
        wgpu::Dx12Compiler::Fxc => "FXC",
        _ => "DXC",
    }
}

/// (v420) Le cache des shaders depuis le lancement, pour le journal : « 40 trouvés dans le
/// cache, 3 compilés ».
fn cache_note() -> String {
    let (hits, misses) = minelib_shadercache::counts();
    if minelib_shadercache::dir().is_none() {
        return "sans cache".into();
    }
    format!("cache : {hits} trouvés, {misses} compilés")
}

/// (v420) Ce que le rendu prépare sans la carte graphique (images du pack décodées, icônes
/// des blocs de l'inventaire) : lancé sur deux fils dès `Renderer::new`, pendant que la carte,
/// son device et ses shaders se préparent ; attendu là où il sert (`get`), une fois pour tous
/// les essais d'API.
struct Prep<'scope> {
    textures: Joined<'scope, textures::BlockTextures>,
    atlas: Joined<'scope, textures::GuiAtlas>,
}

impl<'scope> Prep<'scope> {
    fn spawn<'env>(sc: &'scope std::thread::Scope<'scope, 'env>, pack: &'env ResourcePack) -> Self {
        Self {
            textures: Joined::spawn(sc, "rendu : textures des blocs", move || {
                textures::load_block_textures(pack)
            }),
            atlas: Joined::spawn(sc, "rendu : atlas de l'interface", move || {
                textures::build_gui_atlas(pack, &overlay::font_bitmap())
            }),
        }
    }
}

/// (v420) Un calcul lancé sur un fil, attendu la première fois qu'il sert (`get`).
struct Joined<'scope, T> {
    handle: std::sync::Mutex<Option<std::thread::ScopedJoinHandle<'scope, T>>>,
    value: std::sync::OnceLock<T>,
    started: std::time::Instant,
    name: &'static str,
}

impl<'scope, T: Send + 'scope> Joined<'scope, T> {
    fn spawn<'env>(
        sc: &'scope std::thread::Scope<'scope, 'env>,
        name: &'static str,
        f: impl FnOnce() -> T + Send + 'scope,
    ) -> Self {
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn_scoped(sc, f)
            .expect("fil de préparation du rendu");
        Self {
            handle: std::sync::Mutex::new(Some(handle)),
            value: std::sync::OnceLock::new(),
            started: std::time::Instant::now(),
            name,
        }
    }

    /// Le résultat, en l'attendant s'il le faut (un fil qui a planté fait planter ici, comme
    /// quand ce calcul était fait sur place).
    fn get(&self) -> &T {
        self.value.get_or_init(|| {
            let h = self
                .handle
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take()
                .expect("calcul attendu une seule fois");
            let waited = std::time::Instant::now();
            let v = h.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
            log::info!(
                "  préparation du rendu : {} prêt en {:.2} s (attendu {:.2} s)",
                self.name.trim_start_matches("rendu : "),
                self.started.elapsed().as_secs_f32(),
                waited.elapsed().as_secs_f32()
            );
            v
        })
    }
}

impl Renderer {
    pub fn new(window: Arc<Window>, pack: &ResourcePack) -> Result<Self> {
        // (v420) Le travail du processeur (images du pack, icônes) commence tout de suite, sur
        // deux fils, pendant que la carte se prépare (`Prep`).
        std::thread::scope(|sc| {
            let prep = Prep::spawn(sc, pack);
            pollster::block_on(Self::new_async(window, pack, &prep))
        })
    }

    /// Essaie chaque API graphique tour à tour : si les shaders ne compilent pas avec l'une
    /// (pilote, compilateur DirectX), on passe à la suivante au lieu de planter.
    async fn new_async(window: Arc<Window>, pack: &ResourcePack, prep: &Prep<'_>) -> Result<Self> {
        let mut attempts = Vec::new();
        if cfg!(windows) && std::env::var_os("WGPU_BACKEND").is_none() {
            let base = wgpu::InstanceDescriptor::from_env_or_default();
            // (v420) DirectX 12 avec DXC d'abord (`set_dxc`), sauf si `WGPU_DX12_COMPILER` dit
            // autre chose ; s'il échoue (DLL refusée, carte sans DXIL, shaders refusés), avec
            // FXC comme avant.
            if let Some(dll) = DXC_DLL
                .get()
                .filter(|_| std::env::var_os("WGPU_DX12_COMPILER").is_none())
            {
                let dll = dll.to_string_lossy().into_owned();
                let mut d = base.clone();
                d.backends = wgpu::Backends::DX12;
                // dxil.dll n'est plus nécessaire : depuis DXC 1.8.2505, dxcompiler.dll valide
                // et signe lui-même le code (essayé le 29 novembre dans le cloud : tous les shaders
                // du jeu compilés et signés).
                d.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::DynamicDxc {
                    dxc_path: dll.clone(),
                    dxil_path: dll,
                    max_shader_model: wgpu::DxcShaderModel::V6_5,
                };
                attempts.push(d);
            }
            attempts.push(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::DX12,
                ..base.clone()
            });
            attempts.push(wgpu::InstanceDescriptor {
                backends: wgpu::Backends::all() - wgpu::Backends::DX12,
                ..base
            });
        } else {
            attempts.push(wgpu::InstanceDescriptor::from_env_or_default());
        }
        let mut last_err = anyhow::anyhow!("aucun GPU compatible trouvé");
        for desc in attempts {
            let backends = desc.backends;
            let compiler = shader_compiler_name(&desc);
            match Self::try_backends(window.clone(), pack, desc, prep).await {
                Ok(r) => return Ok(r),
                Err(e) => {
                    log::error!("rendu impossible avec {backends:?} ({compiler}) : {e:#}");
                    last_err = e;
                }
            }
        }
        Err(last_err)
    }

    async fn try_backends(
        window: Arc<Window>,
        pack: &ResourcePack,
        desc: wgpu::InstanceDescriptor,
        prep: &Prep<'_>,
    ) -> Result<Self> {
        // (v484) iPhone : `inner_size` n'est que la zone sûre de l'écran (sans l'encoche ni le
        // trait d'accueil) ; l'image couvre tout l'écran, comme la taille que donne `Resized`.
        let size = if cfg!(target_os = "ios") {
            window.outer_size()
        } else {
            window.inner_size()
        };
        // (v420) Le temps de chaque étape de la préparation du rendu, pour gratter le lancement.
        let setup = std::time::Instant::now();
        // (v420) Les compilations du fil principal (ici, et plus tard en jeu) n'attendent pas de
        // place derrière celles de tâche de fond (`shadercache::compile_slot`).
        minelib_shadercache::set_urgent(true);
        let compiler = shader_compiler_name(&desc);
        // Sous Windows : DirectX 12 d'abord (Reflex et Anti-Lag 2 passent par lui),
        // puis Vulkan / les autres API si le GPU ou le pilote refuse DX12.
        let attempts = [desc];
        let mut found = None;
        let mut last_err = anyhow::anyhow!("aucun GPU compatible trouvé");
        for desc in attempts {
            let instance = wgpu::Instance::new(&desc);
            let surface = match instance.create_surface(window.clone()) {
                Ok(s) => s,
                Err(e) => {
                    last_err = anyhow::Error::new(e).context("création de la surface");
                    continue;
                }
            };
            let Ok(adapter) = instance
                .request_adapter(&wgpu::RequestAdapterOptions {
                    power_preference: if PREFER_INTEGRATED
                        .load(std::sync::atomic::Ordering::Relaxed)
                    {
                        wgpu::PowerPreference::LowPower
                    } else {
                        wgpu::PowerPreference::HighPerformance
                    },
                    compatible_surface: Some(&surface),
                    force_fallback_adapter: false,
                })
                .await
            else {
                continue;
            };
            let device = adapter
                .request_device(&wgpu::DeviceDescriptor {
                    label: Some("minelib"),
                    // Plusieurs maillages en un seul appel de dessin, si la carte le permet.
                    // Temps GPU par passe (journal des performances), si disponible.
                    // (v316) Et l'horodatage entre deux passes, pour mesurer aussi le travail
                    // des passes sans chronomètre (`gpu_timer`).
                    required_features: adapter.features()
                        & (wgpu::Features::MULTI_DRAW_INDIRECT
                            | wgpu::Features::TIMESTAMP_QUERY
                            | wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS),
                    required_limits: wgpu::Limits {
                        // Une couche de texture par image de bloc (plus de 256 avec les mondes importés).
                        max_texture_array_layers: adapter.limits().max_texture_array_layers,
                        // Grands tampons de chunks (voir `arena`).
                        max_buffer_size: adapter.limits().max_buffer_size,
                        ..wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits())
                    },
                    memory_hints: wgpu::MemoryHints::Performance,
                    trace: wgpu::Trace::Off,
                })
                .await;
            match device {
                Ok((device, queue)) => {
                    found = Some((surface, adapter, device, queue));
                    break;
                }
                Err(e) => {
                    log::warn!(
                        "{:?} refusé ({e}), essai de l'API suivante",
                        adapter.get_info().backend
                    );
                    last_err = anyhow::Error::new(e).context("création du device");
                }
            }
        }
        let (surface, adapter, device, queue) = found.ok_or(last_err)?;
        let info = adapter.get_info();
        // (v521) Une carte NVIDIA dessine : ses raisons de ralentir sont lues (pour le journal).
        thermal::watch_clocks(info.vendor == 0x10de);
        // (v420) Une carte intégrée sans DXIL n'est pas proposée avec DXC : la partie intégrée
        // demandée (`prefer_integrated`) passe alors par FXC, comme avant.
        if compiler == "DXC"
            && PREFER_INTEGRATED.load(std::sync::atomic::Ordering::Relaxed)
            && info.device_type != wgpu::DeviceType::IntegratedGpu
        {
            anyhow::bail!(
                "partie graphique intégrée pas proposée avec DXC ({})",
                info.name
            );
        }
        // Erreurs de création (shaders, pipelines) récupérées ici plutôt qu'un plantage.
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        device.push_error_scope(wgpu::ErrorFilter::Internal);
        let adapter_name = info.name.clone();
        let backend = format!("{:?}", info.backend);
        // (v420) Le compilateur des shaders (DirectX 12 : DXC ou FXC).
        let shader_compiler = if info.backend == wgpu::Backend::Dx12 {
            compiler
        } else {
            "naga"
        };
        log::info!(
            "GPU : {adapter_name} ({backend}), shaders : {shader_compiler} ; carte prête en {:.2} s",
            setup.elapsed().as_secs_f32()
        );
        // (v420) Les durées attendues des compilations (écran de chargement) : celles de ce
        // compilateur.
        compile_time::set_dxc(shader_compiler == "DXC");

        let caps = surface.get_capabilities(&adapter);
        let format = caps
            .formats
            .iter()
            .copied()
            .find(|f| f.is_srgb())
            .unwrap_or(caps.formats[0]);
        // Sans synchro verticale, jamais de plafond : (v443) sans déchirure si le réglage le
        // demande (voir `pick_present_mode`).
        let tear_free = TEAR_FREE.load(std::sync::atomic::Ordering::Relaxed);
        let present_mode = pick_present_mode(&caps.present_modes, tear_free);
        log::info!(
            "affichage : {present_mode:?} ({} ; modes possibles : {:?})",
            present_note(present_mode),
            caps.present_modes
        );
        // (v443) Les réglages du pilote qui passent par-dessus ce choix (synchronisation
        // verticale forcée, limite d'images…) : lus sur un fil à part, dits au journal. (v472)
        // Gardés pour le jeu, qui écrit son profil NVIDIA quand ils le brident (`pilote::last`).
        let _ = std::thread::Builder::new()
            .name("réglages du pilote".into())
            .spawn(|| {
                if let Some(r) = pilote::read() {
                    log::info!("{}", r.line);
                    pilote::keep(r);
                }
            });
        // Image de la fenêtre lisible (captures d'écran) quand la carte le permet.
        let usage =
            wgpu::TextureUsages::RENDER_ATTACHMENT | (caps.usages & wgpu::TextureUsages::COPY_SRC);
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            width: size.width.max(1),
            height: size.height.max(1),
            // Pas de synchro verticale : FPS illimités.
            present_mode,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
            // (v316) Jetons de la chaîne d'images de Windows : voir `swap_latency`.
            desired_maximum_frame_latency: swap_latency(),
        };
        surface.configure(&device, &config);
        let depth = create_depth(&device, &config);

        let globals = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("globals"),
            size: std::mem::size_of::<Globals>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let dyn_entries = lights::world_layout_entries();
        let sky_entries = sky::layout_entries();
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("monde"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                // Raytracing : grille de blocs (identifiants) et palette de couleurs.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D3,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D1,
                        multisampled: false,
                    },
                    count: None,
                },
                // Dernière image des reflets (voir `reflections`).
                wgpu::BindGroupLayoutEntry {
                    binding: 5,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Skin du joueur, pour les reflets.
                wgpu::BindGroupLayoutEntry {
                    binding: 6,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // Lumières dynamiques (voir `lights`) : 7 à 13.
                dyn_entries[0],
                dyn_entries[1],
                dyn_entries[2],
                dyn_entries[3],
                dyn_entries[4],
                dyn_entries[5],
                dyn_entries[6],
                dyn_entries[7],
                // (v251) Atlas des teintes (24).
                dyn_entries[8],
                // (v190) Images des miroirs redessinés (voir `planar`).
                wgpu::BindGroupLayoutEntry {
                    binding: 14,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                // (v200) Joueurs et objets reflétés dans l'eau (voir `water_mirror`).
                wgpu::BindGroupLayoutEntry {
                    binding: 15,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                // (v216) Ciel (voir `sky::layout_entries`) : image cube de l'atmosphère,
                // les trois cartes des nuages, leur échantillonneur, et les uniformes du
                // ciel, à part de ceux du monde (liaisons 16 à 21). Les shaders des entités
                // les lisent aussi : leur brouillard va vers le même ciel.
                sky_entries[0],
                sky_entries[1],
                sky_entries[2],
                sky_entries[3],
                sky_entries[4],
                sky_entries[5],
                // (v217) Carte d'ombre du soleil des joueurs (voir `sunmap`), après le ciel.
                wgpu::BindGroupLayoutEntry {
                    binding: 22,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        // Pixel art : agrandissement net, réduction lissée entre les mipmaps.
        let block_sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("blocs"),
            mag_filter: wgpu::FilterMode::Nearest,
            // Réduction lissée (trilinéaire) : plus de scintillement des textures au loin.
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        // (v420) Décodées sur un fil depuis `Renderer::new` (`Prep`).
        let block_tex = prep.textures.get();
        let voxels = rt::Voxels::new(&device);
        voxels.upload_palette(&queue, block_tex);
        let block_view = upload_block_texture(&device, &queue, block_tex);
        let layer_means = layer_means(block_tex);
        let refl = reflections::Reflections::new(&device, (1, 1));
        let mut dyn_gpu = lights::DynGpu::new(&device, &queue);
        dyn_gpu.bind_bake(&device, &voxels, &block_view, &block_sampler);
        let mut planar = planar::Planar::new(&device, config.format, (1, 1));
        let mut water_mirror = water_mirror::WaterMirror::new(&device, config.format, (1, 1));
        let sky = sky::Sky::new(&device, &queue);
        let sun_map = sunmap::SunMap::new(&device, std::mem::size_of::<Globals>() as u64);
        let bind_groups = world_groups(
            &device,
            &bgl,
            &globals,
            &block_sampler,
            &block_view,
            &voxels,
            &refl,
            &dyn_gpu,
            &planar.images[0].view,
            &water_mirror.color,
            &sky,
            &sun_map.view,
        );
        planar.groups = planar_groups(
            &device,
            &bgl,
            &planar,
            &block_sampler,
            &block_view,
            &voxels,
            &refl,
            &dyn_gpu,
            &water_mirror.color,
            &sky,
            &sun_map.view,
        );
        water_mirror.group = Some(world_group(
            &device,
            &bgl,
            &water_mirror.globals,
            &block_sampler,
            &block_view,
            &voxels,
            &refl.views[0],
            &dyn_gpu,
            &planar.images[0].view,
            &water_mirror.dummy,
            &sky,
            &sun_map.view,
        ));
        let sun_group = world_group(
            &device,
            &bgl,
            &sun_map.globals,
            &block_sampler,
            &block_view,
            &voxels,
            &refl.views[0],
            &dyn_gpu,
            &planar.images[0].view,
            &water_mirror.dummy,
            &sky,
            &sun_map.dummy,
        );
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("main"),
            bind_group_layouts: &[&bgl],
            push_constant_ranges: &[],
        });
        let shader = crate::shader_module(&device, wgpu::ShaderModuleDescriptor {
            label: Some("monde"),
            source: wgpu::ShaderSource::Wgsl(
                lights::without_dynlights(include_str!("shaders/world.wgsl")).into(),
            ),
        });
        log::info!(
            "  préparation du rendu : shader du monde prêt à {:.2} s",
            setup.elapsed().as_secs_f32()
        );

        // Reflets (raytracing à son propre rythme) : shader lourd, compilé sur un fil à part
        // sans retarder l'ouverture du jeu. Les pipelines du monde sans anticrénelage ne
        // servent qu'aux essais : compilés à la demande (`plain_pipes`).
        let reflect_pipeline = {
            let (device, layout, shader) = (device.clone(), layout.clone(), shader.clone());
            lazy::Lazy::spawn("shader des reflets", move || {
                let t0 = std::time::Instant::now();
                let p = reflect_pipeline(&device, &layout, &shader);
                log::info!(
                    "shader des reflets compilé en {:.1} s (en tâche de fond ; {})",
                    t0.elapsed().as_secs_f32(),
                    cache_note()
                );
                p
            })
        };
        // (v200) Reflets des joueurs dans l'eau : les blocs (profondeur), en tâche de fond.
        let water_mirror_pipe = {
            let (device, layout, shader) = (device.clone(), layout.clone(), shader.clone());
            let surface = config.format;
            lazy::Lazy::spawn("shader des reflets dans l'eau", move || {
                water_mirror::depth_pipeline(&device, &layout, &shader, surface)
            })
        };
        // (v190) Miroirs redessinés : leurs pipelines aussi, en tâche de fond.
        let planar_pipes = {
            let (device, layout, shader) = (device.clone(), layout.clone(), shader.clone());
            let format = planar::format(config.format);
            lazy::Lazy::spawn("shaders des miroirs", move || {
                let t0 = std::time::Instant::now();
                let p = planar::Pipes::new(&device, &layout, &shader, format);
                log::info!(
                    "shaders des miroirs compilés en {:.1} s (en tâche de fond ; {})",
                    t0.elapsed().as_secs_f32(),
                    cache_note()
                );
                p
            })
        };
        let make = |label: &str, vs: &str, fs: &str, compare, blend| {
            surface_pipeline(
                &device,
                &layout,
                &shader,
                config.format,
                label,
                vs,
                fs,
                &[],
                None,
                false,
                compare,
                blend,
            )
        };
        let scene_depth = bolts::SceneDepth::new(&device);
        // (v420) L'anticrénelage, toujours actif, et ses shaders lourds (ceux du monde) : lancés
        // dès que le shader du monde existe (avant : à la fin de cette préparation, 25 s plus
        // tard chez Viendax avec FXC). « Chargement des shaders dès que le jeu peut commencer à
        // le faire sans risquer un crash » (29 novembre 2026, 23 h 18). Puis les pipelines de ce
        // qui se dessine dès les menus et en jeu, chacun sur un fil, en même temps (DXC et FXC
        // compilent un shader à la fois par fil) : la fenêtre s'ouvre plus tôt. Leurs erreurs
        // vont dans les portées d'erreurs ouvertes plus haut, comme avant ; un fil qui plante
        // fait planter ici, comme avant. (Pile de 64 Mo pour chaque fil : `RUST_MIN_STACK`,
        // posé par le jeu au lancement.)
        let timed = |name: &str, t: std::time::Instant| {
            let ms = t.elapsed().as_secs_f32() * 1000.0;
            if ms >= 50.0 {
                log::info!("  préparation du rendu : {name} : {ms:.0} ms");
            }
        };
        let (
            taa,
            (sky_pipeline, outline_pipeline),
            overlay,
            viewmodel,
            underwater,
            entities,
            screen,
            smokes,
            bolts,
            rain,
            decals,
            flames,
            blasts,
        ) = std::thread::scope(|sc| {
            macro_rules! par {
                ($name:expr, $e:expr) => {
                    std::thread::Builder::new()
                        .name(format!("rendu : {}", $name))
                        .spawn_scoped(sc, || {
                            // Ce qu'il faut pour ouvrir la fenêtre : sans attendre de place.
                            minelib_shadercache::set_urgent(true);
                            let t = std::time::Instant::now();
                            let out = $e;
                            timed($name, t);
                            out
                        })
                        .expect("fil de préparation du rendu")
                };
            }
            let taa = par!(
                "anticrénelage",
                taa::Taa::new(&device, &layout, &shader, config.format)
            );
            // (v203) Ciel : comme celui de l'anticrénelage, après les opaques, là où rien n'a
            // été dessiné (voir `draw_opaque`).
            let sky_outline = par!("ciel et contour", {
                (
                    make(
                        "ciel",
                        "vs_sky",
                        "fs_sky",
                        wgpu::CompareFunction::GreaterEqual,
                        None,
                    ),
                    make(
                        "contour",
                        "vs_outline",
                        "fs_outline",
                        wgpu::CompareFunction::GreaterEqual,
                        Some(wgpu::BlendState::ALPHA_BLENDING),
                    ),
                )
            });
            // L'atlas de l'interface : décodé sur un fil depuis `Renderer::new` (`Prep`).
            let overlay = par!(
                "interface",
                overlay::OverlayRenderer::new(
                    &device,
                    &queue,
                    config.format,
                    DEPTH_FORMAT,
                    prep.atlas.get(),
                )
            );
            let viewmodel = par!(
                "main",
                viewmodel::ViewModel::new(&device, &bgl, config.format)
            );
            let underwater = par!(
                "sous l'eau",
                underwater::Underwater::new(&device, config.format)
            );
            let entities = par!(
                "entités",
                entity::Entities::new(&device, &bgl, config.format)
            );
            let screen = par!("écrans", screen::Screen::new(&device, &bgl, config.format));
            let smokes = par!(
                "fumées",
                smoke::Smokes::new(&device, &queue, &bgl, config.format)
            );
            let bolts = par!(
                "éclairs",
                bolts::Bolts::new(&device, &bgl, &scene_depth.layout, config.format)
            );
            let rain = par!(
                "pluie",
                rain::RainRenderer::new(&device, &bgl, &scene_depth.layout, config.format)
            );
            let decals = par!(
                "traces",
                decals::Decals::new(&device, &bgl, &scene_depth.layout, config.format)
            );
            let flames = par!(
                "flammes",
                flames::Flames::new(
                    &device,
                    &bgl,
                    &scene_depth.layout,
                    (&sky.noise_view, &sky.noise_sampler),
                    config.format,
                )
            );
            let blasts = par!(
                "explosions",
                blasts::Blasts::new(
                    &device,
                    &bgl,
                    &scene_depth.layout,
                    (&sky.noise_view, &sky.noise_sampler),
                    config.format,
                )
            );
            fn done<T>(h: std::thread::ScopedJoinHandle<'_, T>) -> T {
                h.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
            }
            (
                done(taa),
                done(sky_outline),
                done(overlay),
                done(viewmodel),
                done(underwater),
                done(entities),
                done(screen),
                done(smokes),
                done(bolts),
                done(rain),
                done(decals),
                done(flames),
                done(blasts),
            )
        });
        let indirect = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dessins indirects"),
            size: 20 * 4096,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let multi_draw = device
            .features()
            .contains(wgpu::Features::MULTI_DRAW_INDIRECT);
        log::info!(
            "dessin indirect multiple : {}",
            if multi_draw {
                "oui"
            } else {
                "non (un appel par chunk)"
            }
        );
        let latency = latency::LowLatency::detect(&device, &info);
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut gpu_timer = gpu_timer::GpuTimer::new(&device, &queue);
        log::info!(
            "mesure du temps GPU : {}",
            if gpu_timer.is_some() { "oui" } else { "non" }
        );
        // (v439) Pour la trace image par image : l'horloge de la carte ramenée à celle du
        // processeur (`GpuTimes::sync`).
        #[cfg(windows)]
        if let (Some(t), Some(f)) = (gpu_timer.as_mut(), gpu_clock(&device)) {
            t.set_calibration(f);
        }
        let r = Self {
            gpu_timer,
            cull_cmds: Vec::new(),
            cull_boxes: Vec::new(),
            cull_boxes_for: None,
            cull_key: None,
            cull_stats: FrameStats::default(),
            sights: Sights::default(),
            mesh_version: 0,
            vis_version: 0,
            render_scale: 1.0,
            heat_scale: 1.0,
            drawn_triangles: 0,
            conn: Default::default(),
            vis: HashMap::new(),
            vis_cam: None,
            vis_dirty: true,
            vis_job: None,
            vis_launch: None,
            cave_culling: true,
            async_reflections: false,
            latency,
            sky,
            ahead: None,
            in_flight: std::collections::VecDeque::new(),
            present_samples: 0,
            present_stats: None,
            present_modes: caps.present_modes.clone(),
            sent: 0,
            done: std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0)),
            queue_depth: gpu_queue_depth(),
            capture: capture::Capture::default(),
            // (v420) Créé plus haut, dès le shader du monde (toujours actif).
            taa: Some(taa),
            world_layout: layout,
            world_shader: shader,
            overlay,
            viewmodel,
            underwater,
            entities,
            screen,
            smokes,
            bolts,
            rain,
            scene_depth,
            flames,
            blasts,
            decals,
            voxels,
            dyn_gpu,
            lit: None,
            compile_expect: [
                compile_time::expected(compile_time::WORLD),
                compile_time::expected(compile_time::LIGHTS),
            ],
            planar_lit: None,
            torch_swap: None,
            skin_key: None,
            lights_pos: [[0.0; 4]; MAX_LIGHTS],
            lights_col: [[0.0; 4]; MAX_LIGHTS],
            light_count: 0,
            mirror_lights: [[[0.0; 4]; MAX_MIRROR_LIGHTS]; 3],
            mirror_count: 0,
            raytracing: false,
            rt_quality: rt::RtQuality::default(),
            lissage: lissage::Rays::default(),
            sharpness: netete::Sharpness::new(
                netete::forced().unwrap_or(info.device_type == wgpu::DeviceType::IntegratedGpu),
            ),
            retenue: retenue::Retenue::default(),
            hold_mark: None,
            hold_t0: std::time::Instant::now(),
            screen_hz: None,
            foreground: true,
            backend,
            surface,
            device,
            queue,
            config,
            depth,
            globals,
            bgl,
            block_sampler,
            bind_groups,
            block_view,
            layer_means,
            refl,
            pack_name: pack.name.clone(),
            plain: std::sync::OnceLock::new(),
            reflect_pipeline,
            planar,
            planar_pipes,
            water_mirror,
            sun_map,
            sun_group,
            water_mirror_pipe,
            sky_pipeline,
            outline_pipeline,
            outline: false,
            meshes: HashMap::new(),
            arena: arena::Arena::default(),
            indirect,
            indirect_cap: 4096,
            page_groups: Vec::new(),
            multi_draw,
            changed_boxes: Vec::new(),
            changed_all: false,
            draw_list: Vec::new(),
            reflect_draws: Vec::new(),
            translucent_draws: Vec::new(),
            translucent_boxes: Vec::new(),
            mirror_chunks: Vec::new(),
            aa_economy: false,
            extra_triangles: 0,
            adapter_name,
            device_type: info.device_type,
            shader_compiler,
        };
        // L'anticrénelage est toujours actif : ses pipelines sont créés plus haut, sous
        // contrôle (v420 : dès le shader du monde).
        let internal = r.device.pop_error_scope().await;
        let validation = r.device.pop_error_scope().await;
        if let Some(e) = internal.or(validation) {
            // (v420) Les compilations en tâche de fond de cet essai (shaders lourds) peuvent
            // encore finir sur ce device abandonné : leurs erreurs au journal, sans faire
            // planter leur fil (le gestionnaire par défaut de wgpu panique).
            r.device.on_uncaptured_error(Box::new(|e| {
                log::warn!("essai de rendu abandonné : {e}");
            }));
            anyhow::bail!("{} ({shader_compiler}) : {e}", r.backend);
        }
        log::info!(
            "rendu préparé en {:.2} s (shaders : {shader_compiler} ; {})",
            setup.elapsed().as_secs_f32(),
            cache_note()
        );
        Ok(r)
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return; // fenêtre réduite
        }
        self.config.width = width;
        self.config.height = height;
        // (L'image prise d'avance est rendue d'abord : wgpu refuse de refaire la chaîne
        // d'images tant qu'une image est sortie.)
        self.ahead = None;
        self.surface.configure(&self.device, &self.config);
        self.depth = create_depth(&self.device, &self.config);
    }

    pub fn aspect(&self) -> f32 {
        self.config.width as f32 / self.config.height as f32
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn has_mesh(&self, key: MeshKey) -> bool {
        self.meshes.contains_key(&key)
    }

    /// Envoie (ou remplace) le maillage d'un chunk sur le GPU.
    pub fn upload_chunk(&mut self, pos: ChunkPos, mesh: &MeshData) {
        self.upload(MeshKey::Chunk(pos), mesh);
        // Passages par l'air de ses tranches : servent à cacher les grottes fermées.
        match mesh.connectivity {
            Some(c) => {
                if self.conn.get(&pos) != Some(&c) {
                    std::sync::Arc::make_mut(&mut self.conn).insert(pos, c);
                    self.vis_dirty = true;
                }
            }
            None => {
                if self.conn.contains_key(&pos) {
                    std::sync::Arc::make_mut(&mut self.conn).remove(&pos);
                }
            }
        }
    }

    /// (v374) La scène a changé dans cette boîte du monde (maillage posé ou retiré, lumière
    /// modifiée) : dit à l'anticrénelage à la prochaine image (`changed_boxes`).
    fn scene_changed_in(&mut self, min: Vec3, max: Vec3) {
        if self.changed_boxes.len() < MAX_CHANGED_BOXES {
            self.changed_boxes.push((min, max));
        } else {
            self.changed_all = true;
        }
    }

    pub fn remove_chunk(&mut self, pos: ChunkPos) {
        self.drop_mesh(MeshKey::Chunk(pos));
    }

    fn drop_mesh(&mut self, key: MeshKey) {
        if let Some(c) = self.meshes.remove(&key) {
            self.arena.free(c.slot);
            self.scene_changed_in(c.min, c.max);
            self.mesh_version += 1;
        }
        let MeshKey::Chunk(p) = key;
        // (v496) Maillage posé, refait ou retiré (`upload` passe par ici) : des blocs de ce
        // morceau du monde ont peut-être changé, les grilles des lumières qui le touchent sont
        // à revoir (`lights::Home`).
        let (x, z) = p.origin();
        let n = minelib_world::CHUNK_SIZE as i32;
        self.dyn_gpu.homes_stale_in([x, z], [x + n, z + n]);
        if self.conn.contains_key(&p) {
            std::sync::Arc::make_mut(&mut self.conn).remove(&p);
            self.vis_dirty = true;
        }
    }

    /// Grottes cachées : relance le calcul des tranches visibles (en arrière-plan) quand la
    /// caméra change de tranche ou que des chunks ont changé, et récupère le résultat.
    fn update_visibility(&mut self, eye: Vec3) {
        if let Some(rx) = &self.vis_job {
            if let Ok(v) = rx.try_recv() {
                self.vis = v;
                self.vis_version += 1;
                self.vis_job = None;
                perf::event(|| "tranches visibles recalculées (grottes cachées)".into());
            }
        }
        if !self.cave_culling {
            if !self.vis.is_empty() {
                self.vis.clear();
                self.vis_version += 1;
            }
            return;
        }
        let cam = (
            ChunkPos::containing(eye.x.floor() as i32, eye.z.floor() as i32),
            (eye.y.floor() as i32).div_euclid(16),
        );
        let moved = self.vis_cam != Some(cam);
        let waited = self
            .vis_launch
            .is_none_or(|t| t.elapsed() > std::time::Duration::from_millis(100));
        if (moved || self.vis_dirty) && self.vis_job.is_none() && (moved || waited) {
            let conn = self.conn.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new()
                .name("minelib-grottes".into())
                .spawn(move || {
                    let _ = tx.send(occlusion::visible_sections(&conn, cam.0, cam.1));
                });
            if spawned.is_ok() {
                self.vis_job = Some(rx);
                self.vis_cam = Some(cam);
                self.vis_dirty = false;
                self.vis_launch = Some(std::time::Instant::now());
            }
        }
    }

    /// Ne plus dessiner les grottes et salles fermées (activé par défaut).
    pub fn set_cave_culling(&mut self, on: bool) {
        self.cave_culling = on;
        self.vis_dirty = true;
    }

    pub fn cave_culling(&self) -> bool {
        self.cave_culling
    }

    pub fn upload(&mut self, key: MeshKey, mesh: &MeshData) {
        self.drop_mesh(key);
        if mesh.is_empty() {
            return;
        }
        let indices = [
            mesh.indices.as_slice(),
            mesh.reflective.as_slice(),
            mesh.translucent.as_slice(),
        ]
        .concat();
        let Some(slot) = self
            .arena
            .alloc(&self.device, &self.queue, &mesh.vertices, &indices)
        else {
            // Mémoire vidéo pleine (ou maillage géant) : signalé une fois toutes les 1000.
            let n = self.arena.refused;
            if n % 1000 == 1 || n == 0 {
                log::warn!(
                    "maillage non affiché : mémoire vidéo réservée aux chunks pleine ({} Mo) — {} refus",
                    self.arena.bytes() / (1024 * 1024),
                    n
                );
            }
            perf::event(|| "mémoire vidéo des chunks pleine".into());
            return;
        };
        let (mut min, mut max) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for v in &mesh.vertices {
            let p = Vec3::from(v.pos);
            min = min.min(p);
            max = max.max(p);
        }
        let bytes = slot.vlen * std::mem::size_of::<Vertex>() as u64 + slot.ilen * 4;
        let water = faces_box(&mesh.vertices, &mesh.translucent).unwrap_or((min, max));
        self.scene_changed_in(min, max);
        self.mesh_version += 1;
        self.meshes.insert(
            key,
            ChunkGpu {
                slot,
                count: mesh.indices.len() as u32,
                reflective: mesh.reflective.len() as u32,
                ranges: opaque_ranges(mesh),
                translucent: mesh.translucent.len() as u32,
                bytes,
                min,
                max,
                water,
                mirrors: mesh.mirrors.clone(),
                metals: mesh.metals.clone(),
                cmds_cache: None,
            },
        );
    }

    /// Mémoire GPU allouée par le moteur lui-même (chunks, profondeur, police…), en octets.
    pub fn engine_gpu_bytes(&self) -> u64 {
        let chunks: u64 = self.arena.bytes();
        let depth = self.config.width as u64 * self.config.height as u64 * 4;
        chunks
            + depth
            + self.overlay.gpu_bytes
            + std::mem::size_of::<Globals>() as u64
            + self.dyn_gpu.gpu_bytes()
    }

    /// Mémoire GPU des maillages de chunks, en octets.
    pub fn chunk_gpu_bytes(&self) -> u64 {
        self.meshes.values().map(|c| c.bytes).sum()
    }

    pub fn low_latency(&self) -> Option<(LowLatencyKind, bool)> {
        self.latency.as_ref().map(|l| (l.kind(), l.enabled()))
    }

    pub fn raytracing(&self) -> bool {
        self.raytracing
    }

    /// Échelle de rendu du monde : 1 = pleine résolution ; en dessous, le monde est calculé
    /// en plus petit et reconstruit en pleine résolution par l'anticrénelage.
    /// Mémoire vidéo maximale pour les chunks (octets) : au-delà, les chunks lointains ne sont
    /// plus affichés au lieu de faire planter le pilote.
    /// Windows signale la mémoire vidéo presque pleine : plus de nouvelles pages pour les
    /// chunks tant que ça dure (sinon il déplace des données en mémoire vive et la carte se
    /// bloque).
    /// Capture d'écran de la prochaine image affichée (interface comprise).
    pub fn request_screenshot(&mut self) {
        self.capture.request();
    }

    /// Capture prête (quelques images après la demande), sans attendre la carte.
    pub fn take_screenshot(&mut self) -> Option<Screenshot> {
        let shot = self.capture.poll();
        let _ = self.device.poll(wgpu::PollType::Poll);
        shot
    }

    /// (v191) Image restée bloquée plus de `STALL_MS` dans un appel au système : une note
    /// au journal, avec de quoi reconnaître la cause d'une session à l'autre. Ces blocages
    /// (une fois toutes les quelques minutes, 150 à 500 ms) ne viennent pas du travail du
    /// jeu : tout son calcul, CPU comme GPU, tient en quelques millisecondes. (v521) Sauf une
    /// carte ralentie par la machine (`thermal::take_slowdowns`, dit avec la note) : le même
    /// travail y prend alors des dizaines de millisecondes.
    fn note_stall(&self, what: &str, started: std::time::Instant) {
        const STALL_MS: f32 = 50.0;
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        if ms < STALL_MS {
            return;
        }
        let (n, since, frames) = perf::stall(ms);
        let temp = thermal::gpu_temp()
            .or_else(|| perf::gauge_now("carte graphique (°C)"))
            .map_or_else(|| "inconnue".into(), |t| format!("{t:.0} °C"));
        let vram = match (
            perf::gauge_now("mémoire vidéo utilisée (Mo)"),
            perf::gauge_now("budget mémoire vidéo de Windows (Mo)"),
        ) {
            (Some(u), Some(b)) => format!("{u:.0} / {b:.0} Mo"),
            _ => "inconnue".into(),
        };
        let ago = if since.is_nan() {
            "la première de la session".to_string()
        } else {
            format!("la précédente il y a {since:.0} s et {frames} images")
        };
        // (v521) Ce qui ralentissait la carte à ce moment, si son pilote le dit (`thermal`).
        let slowed = match thermal::take_slowdowns() {
            Some((why, Some(mhz))) => format!(" ; carte ralentie : {why} (horloge {mhz} MHz)"),
            Some((why, None)) => format!(" ; carte ralentie : {why}"),
            None => String::new(),
        };
        log::warn!(
            "image bloquée {ms:.0} ms dans {what} : le jeu n'y calcule rien, il attend              (la carte graphique, Windows ou le pilote n'a pas rendu la main). Blocage n° {n}, {ago} ;              affichage {:?} ; carte graphique {temp} ; mémoire vidéo {vram}{slowed}",
            self.config.present_mode,
        );
    }

    pub fn set_vram_pressure(&mut self, on: bool) {
        self.arena.pressure = on;
    }

    pub fn set_vram_budget(&mut self, bytes: u64) {
        self.arena.budget = bytes;
        log::info!(
            "mémoire vidéo pour les chunks : {} Mo au plus",
            bytes / (1024 * 1024)
        );
    }

    /// Skin du joueur vu dans les miroirs (64 × 64 RGBA) ; `None` : modèle par défaut.
    /// `key` identifie le skin : rien n'est renvoyé à la carte s'il n'a pas changé.
    pub fn set_skin(&mut self, key: usize, rgba: impl FnOnce() -> Option<Vec<u8>>) {
        if self.skin_key != Some(key) {
            self.skin_key = Some(key);
            self.voxels.upload_skin(&self.queue, rgba().as_deref());
        }
    }

    /// (v172) Modèle commun des autres joueurs (une fois au départ).
    pub fn set_player_mesh(&mut self, vertices: &[PlayerVertex]) {
        self.entities.set_player_mesh(&self.queue, vertices);
    }

    /// (v172) Le modèle commun des autres joueurs a été envoyé (à ce renderer : un nouveau
    /// n'a encore ni modèle ni skins).
    pub fn has_player_mesh(&self) -> bool {
        self.entities.has_player_mesh()
    }

    /// (v172) Skin (64 × 64 couleurs linéaires, cuit par le jeu) de la couche `layer` des
    /// autres joueurs (`PLAYER_SKINS` couches).
    pub fn set_player_skin(&mut self, layer: u32, rgb: &[[f32; 3]]) {
        self.entities.set_player_skin(&self.queue, layer, rgb);
    }

    fn world_group(&self) -> &wgpu::BindGroup {
        &self.bind_groups[self.refl.latest]
    }

    fn rebuild_world_groups(&mut self) {
        self.bind_groups = world_groups(
            &self.device,
            &self.bgl,
            &self.globals,
            &self.block_sampler,
            &self.block_view,
            &self.voxels,
            &self.refl,
            &self.dyn_gpu,
            &self.planar.images[0].view,
            &self.water_mirror.color,
            &self.sky,
            &self.sun_map.view,
        );
        self.planar.groups = planar_groups(
            &self.device,
            &self.bgl,
            &self.planar,
            &self.block_sampler,
            &self.block_view,
            &self.voxels,
            &self.refl,
            &self.dyn_gpu,
            &self.water_mirror.color,
            &self.sky,
            &self.sun_map.view,
        );
        self.water_mirror.group = Some(world_group(
            &self.device,
            &self.bgl,
            &self.water_mirror.globals,
            &self.block_sampler,
            &self.block_view,
            &self.voxels,
            &self.refl.views[0],
            &self.dyn_gpu,
            &self.planar.images[0].view,
            &self.water_mirror.dummy,
            &self.sky,
            &self.sun_map.view,
        ));
        // (v217) Groupe de la passe de la carte d'ombre du soleil : ses propres uniformes,
        // et une carte vide à la place de la sienne.
        self.sun_group = world_group(
            &self.device,
            &self.bgl,
            &self.sun_map.globals,
            &self.block_sampler,
            &self.block_view,
            &self.voxels,
            &self.refl.views[0],
            &self.dyn_gpu,
            &self.planar.images[0].view,
            &self.water_mirror.dummy,
            &self.sky,
            &self.sun_map.dummy,
        );
        self.dyn_gpu.rebind = false;
    }

    /// Reflets du raytracing recalculés au plus `hz` fois par seconde (rendu principal
    /// indépendant).
    pub fn set_raytracing_rate(&mut self, hz: f32) {
        self.refl.rate = hz.clamp(10.0, 1000.0);
    }

    /// Reflets à leur propre rythme (true) ou à chaque image (false, par défaut).
    pub fn set_async_reflections(&mut self, on: bool) {
        self.async_reflections = on;
        if !on {
            self.refl.valid = false;
        }
    }

    pub fn async_reflections(&self) -> bool {
        self.async_reflections
    }

    /// (calculs de reflets par seconde, fréquence visée) — affiché par F3 (mode décalé).
    pub fn raytracing_fps(&self) -> (f32, f32) {
        (self.refl.fps, self.refl.rate)
    }

    pub fn set_render_scale(&mut self, scale: f32) {
        self.render_scale = scale.clamp(0.5, 1.0);
    }

    pub fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// (v526) Un téléphone qui chauffe : l'image du monde dessinée plus petite (`factor` sous 1)
    /// plutôt que moins d'images par seconde, comme la partie graphique intégrée d'un PC qui
    /// manque de marge (`netete`) ; 1 : rien. « Au début j'étais à 60, tout va bien, puis chute :
    /// gère bien, je t'ai dit comme sur PC » (Viendax, 13 décembre, sur l'iPhone).
    pub fn set_heat_scale(&mut self, factor: f32) {
        self.heat_scale = factor.clamp(HEAT_SCALE_MIN, 1.0);
    }

    /// (v526) L'échelle de rendu qui sert : le réglage, réduit quand l'appareil chauffe (jamais
    /// sous `WORLD_SCALE_MIN`).
    fn base_scale(&self) -> f32 {
        (self.render_scale * self.heat_scale).max(WORLD_SCALE_MIN.min(self.render_scale))
    }

    /// Qualité des fumigènes (pas de la marche dans le volume).
    pub fn set_smoke_quality(&mut self, q: SmokeQuality) {
        self.smokes.quality = q;
    }

    pub fn set_raytracing(&mut self, on: bool) {
        self.raytracing = on;
    }

    /// Grille de blocs autour du joueur pour le raytracing (voir `rt::VOX`), et pour les
    /// ombres des lumières dynamiques, avec ses empreintes (`VoxelBricks::new(origin, ids)`,
    /// calculées en arrière-plan avec elle).
    pub fn set_voxels(&mut self, origin: [i32; 3], ids: &[u16], bricks: VoxelBricks) {
        self.voxels.upload(&self.queue, origin, ids);
        self.dyn_gpu.on_voxels(bricks);
    }

    /// (v496) La grille de blocs « des lumières » que le jeu doit faire maintenant (son coin :
    /// la même grille que celle de `set_voxels`, ailleurs), s'il y en a une : les cartes
    /// d'ombre des lumières posées se calculent dans des grilles centrées près d'elles, qui ne
    /// suivent pas la caméra (`lights::Home`). À rendre par `set_light_grid`. Avec son contenu
    /// d'avant, s'il y en a un : à garder tel quel là où le monde n'est pas chargé.
    pub fn wanted_light_grid(&mut self) -> Option<lights::WantedGrid> {
        self.dyn_gpu.wanted_home()
    }

    /// (v496) La grille des lumières de coin `origin`, faite par le jeu
    /// (`VoxelBricks::new(origin, ids)` avec elle, en arrière-plan).
    pub fn set_light_grid(&mut self, origin: [i32; 3], ids: Vec<u16>, bricks: VoxelBricks) {
        self.dyn_gpu.on_home_grid(&self.queue, origin, ids, bricks);
    }

    /// (v488) Les écrans vidéo qui arrêtent la lumière des lumières à ombres (au plus
    /// `MAX_PANELS` : donner les plus proches de la caméra d'abord), voir `LightPanel`.
    pub fn set_light_panels(&mut self, panels: &[LightPanel]) {
        if self.dyn_gpu.set_panels(panels) {
            // L'image change partout où ils faisaient ou font de l'ombre.
            self.changed_all = true;
        }
    }

    /// Lumières dynamiques (éditeur de lumières) de la prochaine image, et leurs réglages.
    pub fn set_dyn_lights(&mut self, lights: &[DynLight], settings: &DynSettings) {
        // Leurs shaders : compilés la première fois qu'il y en a une. D'ici là, et s'ils
        // sont refusés, le monde s'affiche sans elles.
        if !lights.is_empty() {
            let _ = self.warm_dyn_lights();
        }
        let ready = self.lit_pipes().is_some();
        // (v472) Les rayons au niveau que permet la réserve de la carte (`lissage.rs`) ; (v496)
        // ou le cran d'économie qu'il lui faut pour tenir l'écran.
        let settings = &self.lissage.apply(settings);
        // (v374) Ce qui change à l'image : autour des lumières modifiées seulement.
        match self.dyn_gpu.set(if ready { lights } else { &[] }, settings) {
            lights::LightChange::None => {}
            lights::LightChange::All => self.changed_all = true,
            lights::LightChange::Boxes(boxes) => {
                for (min, max) in boxes {
                    self.scene_changed_in(min, max);
                }
            }
        }
    }

    /// Lance la compilation des shaders des lumières (sur des fils à part), sans attendre
    /// qu'une lumière soit posée : au lancement du jeu chez qui s'en sert, elles sont
    /// prêtes plus tôt. Avec peu de cœurs, seulement après les shaders du monde (pas deux
    /// compilations lourdes à la fois : le monde s'afficherait plus tard). Vrai quand tout est
    /// lancé (ou refusé) ; sinon, à redemander aux images suivantes.
    pub fn warm_dyn_lights(&mut self) -> bool {
        let many_cores = std::thread::available_parallelism().is_ok_and(|n| n.get() >= 8);
        if self.lit.is_none() && (many_cores || self.world_ready()) {
            self.lit = Some(self.spawn_lit());
        }
        // (v198) Puis les blocs vus dans les miroirs, une fois les autres prêts (jamais deux
        // compilations surveillées à la fois). (v199) Plus de translucides éclairés à part :
        // l'eau, le verre et la glace prennent les lumières par l'éclairage différé.
        if self.lit_pipes().is_some() && self.planar_lit.is_none() {
            self.planar_lit = Some(self.spawn_planar_lit());
        }
        let failed = self
            .lit
            .as_ref()
            .is_some_and(|l| matches!(l.try_get(), Some(Err(_))));
        self.planar_lit.is_some() || failed
    }

    /// (v283) Les shaders des lumières sont-ils prêts (ou refusés : le monde s'affiche alors
    /// sans elles) ? L'écran de chargement d'un monde qui a des lumières les attend.
    pub fn dyn_lights_ready(&self) -> bool {
        self.lit
            .as_ref()
            .is_some_and(|l| l.try_get().is_some())
    }

    /// (v295) Secondes qui restent, estimées, avant que soient prêts les shaders qu'attend
    /// l'écran de chargement d'un monde : ceux du monde, et ceux des lumières si `lights` (un
    /// monde qui en a). D'après le temps passé depuis le lancement de chaque compilation et la
    /// durée qu'elle a prise aux lancements précédents (`compile_time`). 0 : tout est prêt.
    pub fn shaders_left(&self, lights: bool) -> f32 {
        let [world_s, lights_s] = self.compile_expect;
        let world = match &self.taa {
            Some(t) if t.heavy.try_get().is_none() => {
                compile_time::left(t.heavy.elapsed(), world_s)
            }
            _ => 0.0,
        };
        if !lights {
            return world;
        }
        let lit = match &self.lit {
            Some(l) if l.try_get().is_none() => compile_time::left(l.elapsed(), lights_s),
            Some(_) => 0.0,
            // Pas encore lancée (peu de cœurs : après celle du monde, voir `warm_dyn_lights`).
            None => world + lights_s,
        };
        world.max(lit)
    }

    /// (v413) Part déjà faite (0 à 1) des compilations de shaders qu'attend l'écran de
    /// chargement d'un monde (celles du monde ; celles des lumières si `lights`), pour qu'il la
    /// montre : la plus en retard des deux (`compile_time::part`). 1 : tout est prêt.
    pub fn shaders_part(&self, lights: bool) -> f32 {
        let [world_s, lights_s] = self.compile_expect;
        let world = match &self.taa {
            Some(t) if t.heavy.try_get().is_none() => {
                compile_time::part(t.heavy.elapsed(), world_s)
            }
            _ => 1.0,
        };
        if !lights {
            return world;
        }
        let lit = match &self.lit {
            Some(l) if l.try_get().is_none() => compile_time::part(l.elapsed(), lights_s),
            Some(_) => 1.0,
            // Pas encore lancée (peu de cœurs : après celle du monde).
            None => 0.0,
        };
        world.min(lit)
    }

    /// Variantes éclairées, si elles sont prêtes.
    fn lit_pipes(&self) -> Option<&LitPipes> {
        self.lit.as_ref()?.try_get()?.as_ref().ok()
    }

    /// Compile les shaders des lumières sur un fil à part. Les erreurs (compilateur de
    /// DirectX, pilote) sont récupérées ici : elles coûtent les lumières, pas le jeu.
    fn spawn_lit(&self) -> lazy::Lazy<Result<LitPipes, String>> {
        let device = self.device.clone();
        let bgl = self.bgl.clone();
        let surface = self.config.format;
        let (bake_bgl, vl_bgl, comp_bgl, def_bgl, interp_bgl) = (
            self.dyn_gpu.bake_bgl.clone(),
            self.dyn_gpu.vl_bgl.clone(),
            self.dyn_gpu.comp_bgl.clone(),
            self.dyn_gpu.def_bgl.clone(),
            self.dyn_gpu.interp_bgl.clone(),
        );
        let (water_bgl, water_interp_bgl) = (
            self.dyn_gpu.water_bgl.clone(),
            self.dyn_gpu.water_interp_bgl.clone(),
        );
        lazy::Lazy::spawn("shaders des lumières", move || {
            let t0 = std::time::Instant::now();
            // Essais : compilation lente comme sous DirectX (MINELIB_LUMIERES_LENTES=<s>).
            if let Some(s) = std::env::var("MINELIB_LUMIERES_LENTES")
                .ok()
                .and_then(|v| v.parse::<f32>().ok())
            {
                std::thread::sleep(std::time::Duration::from_secs_f32(s.clamp(0.0, 120.0)));
            }
            device.push_error_scope(wgpu::ErrorFilter::Validation);
            device.push_error_scope(wgpu::ErrorFilter::Internal);
            let ((bake, bake_merge, tint), vl, deferred, arm) = lights::light_pipes(
                &device,
                &bgl,
                &bake_bgl,
                &vl_bgl,
                &comp_bgl,
                &def_bgl,
                &interp_bgl,
                &water_bgl,
                &water_interp_bgl,
                surface,
            );
            let internal = pollster::block_on(device.pop_error_scope());
            let validation = pollster::block_on(device.pop_error_scope());
            if let Some(e) = internal.or(validation) {
                log::error!("shaders des lumières refusés : lumières désactivées ({e})");
                return Err(e.to_string());
            }
            log::info!(
                "shaders des lumières compilés en {:.1} s (en tâche de fond ; {})",
                t0.elapsed().as_secs_f32(),
                cache_note()
            );
            // (v295) Pour la barre de l'écran de chargement des prochains lancements.
            compile_time::record(compile_time::LIGHTS, t0.elapsed().as_secs_f32());
            Ok(LitPipes {
                deferred,
                bake,
                bake_merge,
                tint,
                vl,
                arm,
            })
        })
    }

    /// (v198) Blocs vus dans les miroirs, éclairés par les lumières de l'éditeur : compilés
    /// sur un fil à part, après les autres pipelines des lumières.
    fn spawn_planar_lit(&self) -> lazy::Lazy<Result<wgpu::RenderPipeline, String>> {
        let device = self.device.clone();
        let layout = self.world_layout.clone();
        let format = planar::format(self.config.format);
        lazy::Lazy::spawn("miroirs éclairés", move || {
            let t0 = std::time::Instant::now();
            device.push_error_scope(wgpu::ErrorFilter::Validation);
            device.push_error_scope(wgpu::ErrorFilter::Internal);
            // (v512) Avec la teinte exacte du verre (la grille de blocs, comme l'éclairage
            // différé) : dans un reflet direct, près de l'œil (`mirror_kind` de world.wgsl).
            let world = crate::shader_module(
                &device,
                wgpu::ShaderModuleDescriptor {
                    label: Some("monde (lumières, miroirs)"),
                    source: wgpu::ShaderSource::Wgsl(
                        lights::with_dynlights_glass(include_str!("shaders/world.wgsl")).into(),
                    ),
                },
            );
            let pipeline = planar::lit_block_pipeline(&device, &layout, &world, format);
            let internal = pollster::block_on(device.pop_error_scope());
            let validation = pollster::block_on(device.pop_error_scope());
            if let Some(e) = internal.or(validation) {
                log::warn!("miroirs éclairés refusés : sans les lumières dans les miroirs ({e})");
                return Err(e.to_string());
            }
            log::info!(
                "miroirs éclairés par les lumières compilés en {:.1} s (en tâche de fond ; {})",
                t0.elapsed().as_secs_f32(),
                cache_note()
            );
            Ok(pipeline)
        })
    }

    /// (v198) Blocs vus dans les miroirs, éclairés, s'ils sont prêts.
    fn planar_lit(&self) -> Option<&wgpu::RenderPipeline> {
        self.planar_lit.as_ref()?.try_get()?.as_ref().ok()
    }

    /// (v201) Torches en lumières ponctuelles (réglage vidéo) : dans la sphère `swap`
    /// (centre, rayon), chaque bloc lumineux a sa lumière dynamique, et leur lumière des
    /// blocs s'efface (elle revient vers le bord, voir `torch_keep` dans world.wgsl).
    /// `None` : la lumière des blocs partout.
    pub fn set_torch_swap(&mut self, swap: Option<(Vec3, f32)>) {
        self.torch_swap = swap.filter(|s| s.1 > 0.0);
    }

    /// (v201) La lumière des blocs laisse-t-elle vraiment la place (voir `set_torch_swap`) ?
    /// Seulement quand les lumières dynamiques sont dessinées (l'eau les prend avec les
    /// opaques) : tant que leurs shaders se compilent, ou si la carte les refuse, elle reste.
    pub fn torch_swap_on(&self) -> bool {
        self.torch_swap.is_some() && self.dyn_gpu.active() && self.lit_pipes().is_some()
    }

    /// (v216) Les lumières dynamiques sont-elles dessinées à cette image (il y en a, leurs
    /// shaders sont prêts) ? Sinon ce qu'on tient garde sa lumière simple.
    pub fn dyn_lights_drawn(&self) -> bool {
        self.dyn_gpu.active() && self.lit_pipes().is_some()
    }

    fn torch_swap_uniform(&self) -> [f32; 4] {
        match self.torch_swap {
            Some((c, r)) if self.torch_swap_on() => [c.x, c.y, c.z, r],
            _ => [0.0; 4],
        }
    }

    /// Les lumières dynamiques ont-elles besoin de la grille de blocs (ombres) ?
    pub fn dyn_lights_want_voxels(&self) -> bool {
        self.dyn_gpu.wants_voxels()
    }

    /// État des lumières dynamiques à la dernière image.
    pub fn dyn_stats(&self) -> DynStats {
        let mut s = self.dyn_gpu.stats;
        s.state = match &self.lit {
            None => DynState::Off,
            Some(l) => match l.try_get() {
                None => DynState::Compiling,
                Some(Ok(_)) => DynState::Ready,
                Some(Err(_)) => DynState::Failed,
            },
        };
        s
    }

    /// Motifs des gobos (une couche chacun, dans l'ordre ; voir `DynLight::gobo`).
    pub fn set_gobos(&mut self, images: &[GoboImage]) {
        self.dyn_gpu.set_gobos(&self.device, &self.queue, images);
        self.rebuild_world_groups();
        self.changed_all = true;
    }

    /// Prépare les lumières dynamiques de l'image (cartes d'ombre à calculer, tuiles).
    fn prepare_dyn(&mut self, view_proj: Mat4, p: &FrameParams) {
        let voxels = self.voxels.uploaded.then_some(self.voxels.origin);
        let feet: Vec<[f32; 3]> = p.light_casters.iter().map(|c| c.feet).collect();
        self.dyn_gpu.prepare(
            &self.device,
            &self.queue,
            view_proj,
            p.eye,
            p.shadow_boxes,
            &feet,
            p.time,
            voxels,
        );
        // (v220) Les joueurs de l'atlas des ombres des joueurs, case par case.
        if !self.dyn_gpu.ent_jobs.is_empty() {
            self.entities.prepare_light_casters(
                &self.queue,
                &self.dyn_gpu.ent_jobs,
                &self.dyn_gpu.ent_casters,
                p.light_casters,
            );
        }
        if self.dyn_gpu.rebind {
            self.rebuild_world_groups();
        }
    }

    /// Sources de lumière proches du joueur (au plus `MAX_LIGHTS`, les premières gardées).
    pub fn set_lights(&mut self, lights: &[PointLight]) {
        let n = lights.len().min(MAX_LIGHTS);
        self.light_count = n;
        for (i, l) in lights.iter().take(n).enumerate() {
            let c = l.rgb.map(|v| (v as f32 / 255.0).powf(2.2) * 1.25);
            self.lights_pos[i] = [l.pos[0], l.pos[1], l.pos[2], l.size];
            self.lights_col[i] = [c[0], c[1], c[2], l.reach];
        }
    }

    /// Images des sources de lumière derrière les miroirs (au plus `MAX_MIRROR_LIGHTS`).
    pub fn set_mirror_lights(&mut self, lights: &[MirrorLight]) {
        let n = lights.len().min(MAX_MIRROR_LIGHTS);
        self.mirror_count = n;
        for (i, l) in lights.iter().take(n).enumerate() {
            let c = l.rgb.map(|v| (v as f32 / 255.0).powf(2.2) * 1.25);
            self.mirror_lights[0][i] = [l.pos[0], l.pos[1], l.pos[2], 0.0];
            self.mirror_lights[1][i] = [c[0], c[1], c[2], l.reach];
            self.mirror_lights[2][i] = [l.axis as f32, l.coord, l.side, 0.0];
        }
    }

    fn rt_globals(&self) -> [f32; 4] {
        let o = self.voxels.origin;
        [
            if self.raytracing { 1.0 } else { 0.0 },
            o[0] as f32,
            o[1] as f32,
            o[2] as f32,
        ]
    }

    /// (v443) Réglage « Image sans déchirure » changé en jeu : le mode d'affichage qui va avec
    /// (`pick_present_mode`), et une chaîne d'images neuve s'il change.
    pub fn set_tear_free(&mut self, on: bool) {
        TEAR_FREE.store(on, std::sync::atomic::Ordering::Relaxed);
        let mode = pick_present_mode(&self.present_modes, on);
        if mode == self.config.present_mode {
            return;
        }
        self.config.present_mode = mode;
        self.ahead = None;
        self.surface.configure(&self.device, &self.config);
        self.present_stats = None;
        log::info!("affichage : {mode:?} ({})", present_note(mode));
    }

    pub fn set_low_latency(&mut self, on: bool) {
        let Some(l) = &mut self.latency else { return };
        if l.enabled() == on {
            return;
        }
        l.set_enabled(on);
        // Chaîne d'images neuve : rien de l'état d'avant ne reste chez le pilote (après
        // une attente coupée, le processeur et la carte ne travaillaient plus en même
        // temps, voir `latency`).
        self.ahead = None;
        self.surface.configure(&self.device, &self.config);
    }

    /// (v524) Les images envoyées à l'écran que la carte a finies depuis la création du rendu :
    /// chacune est à l'écran au rafraîchissement suivant. Une image qui n'a pas eu l'image de la
    /// fenêtre (refusée, à refaire) n'est pas envoyée, ni comptée. L'iPhone y attend la fin de
    /// son écran de lancement (`minelib_platform::set_frames_finished`).
    pub fn frames_finished(&self) -> u64 {
        self.done.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// (v204) Fin d'une image, juste avant que la fenêtre relise le clavier et la souris :
    /// tout ce qui fait attendre le jeu se passe ici, **avant** la lecture des entrées, pour
    /// que l'image suivante parte avec les entrées les plus fraîches.
    ///
    /// 1. L'attente du pilote (Reflex / Anti-Lag), si le réglage est activé. Jusqu'à la
    ///    v203 elle venait après la lecture des entrées : son temps s'ajoutait à la latence.
    /// 2. La file de la carte : on attend que l'avant-dernière image envoyée soit finie.
    ///    La carte n'a ainsi jamais plus de `queue_depth` images devant elle (une qu'elle
    ///    dessine, une prête), et le processeur prépare la suivante pendant qu'elle dessine :
    ///    aucune image de moins. Jusqu'à la v203, seule la chaîne d'images de Windows bornait
    ///    la file (3 images), et wgpu présente quand même quand son attente d'une seconde
    ///    expire (écran en veille) : après une veille de l'écran, la file pouvait rester bien
    ///    plus longue (partie du 19 novembre : 243 images par seconde et une souris très en
    ///    retard, sans rien d'anormal dans les mesures).
    /// 3. L'image de la fenêtre de l'image suivante (son attente était au milieu de l'image,
    ///    après la lecture des entrées : 2,6 ms de latence en moyenne quand la carte fait la
    ///    cadence).
    pub fn next_frame(&mut self) {
        {
            let _r = perf::scope("Reflex / Anti-Lag (attente du pilote)");
            if let Some(l) = &mut self.latency {
                l.frame_begin();
            }
        }
        // (v316) Deux attentes, mesurées à part (jusqu'à la v315 : une seule ligne, « attente
        // de l'image (GPU) », qui faisait croire que tout ce temps était du travail de la
        // carte, alors que Windows en prenait une bonne part : voir `swap_latency`).
        let waited = std::time::Instant::now();
        {
            let _s = perf::scope(WAIT_GPU);
            while self.in_flight.len() >= self.queue_depth.max(1) {
                let Some(oldest) = self.in_flight.pop_front() else {
                    break;
                };
                let _ = self
                    .device
                    .poll(wgpu::PollType::WaitForSubmissionIndex(oldest));
            }
        }
        // (v439) Pour la trace : le processeur a fini d'attendre la carte.
        if let Some(t) = &mut self.gpu_timer {
            t.note_wake();
        }
        let mut window_wait = 0.0;
        if self.ahead.is_none() {
            let _s = perf::scope(WAIT_WINDOW);
            let asked = std::time::Instant::now();
            // (Refusée — fenêtre réduite, chaîne d'images à refaire… : l'image suivante la
            // redemandera et s'en occupera, comme avant.)
            self.ahead = self.surface.get_current_texture().ok();
            window_wait = asked.elapsed().as_secs_f32() * 1000.0;
        }
        // (v521) Les deux attentes dites à part : la carte (l'image d'avant pas finie : une carte
        // ralentie) ou la fenêtre (Windows, le pilote de l'affichage).
        let total = waited.elapsed().as_secs_f32() * 1000.0;
        if total >= 50.0 {
            let what = format!(
                "l'attente de l'image de la fenêtre (dont {:.0} ms à attendre la carte, {window_wait:.0} ms la fenêtre)",
                total - window_wait
            );
            self.note_stall(&what, waited);
        }
        // (v496) Windows retient-il le jeu ? (`retenue.rs`)
        self.note_hold(window_wait);
    }

    /// (v216) Le ciel de cette image : atmosphère reçue, vent, rangées de nuages à dessiner
    /// (`sky::Sky::prepare`). Rend les uniformes de l'éclair (position et portée, couleur).
    fn prepare_sky(&mut self, p: &FrameParams) {
        let input = sky::SkyInput {
            eye: p.eye,
            sun: Vec3::from(p.sun).normalize_or(Vec3::Y),
            moon: Vec3::from(p.moon).normalize_or(Vec3::NEG_Y),
            sky_time: p.sky_time,
            weather: p.weather,
            flash: p.sky_flash,
            ground: p.far_ground,
            haze_len: p.haze_len,
        };
        self.sky.prepare(&self.queue, &input);
        self.sky.upload(&self.queue);
    }

    /// L'image de la fenêtre où dessiner : celle prise d'avance (`next_frame`), sinon
    /// demandée maintenant (première image, fenêtre redimensionnée).
    fn window_frame(&mut self) -> Result<wgpu::SurfaceTexture, wgpu::SurfaceError> {
        match self.ahead.take() {
            Some(f) => Ok(f),
            None => self.surface.get_current_texture(),
        }
    }

    /// (v430) « Vise 175 FPS au plus bas » : comment Windows montre les images du jeu, une sur
    /// `PRESENT_SAMPLE` (`IDXGISwapChainMedia::GetFrameStatisticsMedia`) : composées par le
    /// bureau (dwm, qui recopie chaque image avant de la montrer), sur un plan de l'écran (sans
    /// copie), ou directement. Au bilan, en images par seconde de chaque sorte.
    fn note_present_mode(&mut self) {
        self.present_samples = self.present_samples.wrapping_add(1);
        #[cfg(windows)]
        if self.present_samples.is_multiple_of(PRESENT_SAMPLE) {
            use windows::core::Interface;
            use windows::Win32::Graphics::Dxgi::*;
            // SAFETY : la chaîne d'images de wgpu, seulement lue.
            let sc = unsafe {
                self.surface
                    .as_hal::<wgpu::hal::api::Dx12, _, _>(|s| s.and_then(|s| s.swap_chain()))
            };
            let Some(sc) = sc else {
                return;
            };
            // (v443) Ce que l'écran a fait des images envoyées (`GetFrameStatistics`) : au bilan,
            // les images envoyées, celles qui sont arrivées à l'écran, les rafraîchissements de
            // l'écran pendant ce temps, et les images en file devant lui (envoyées, pas encore
            // montrées). Autant d'images arrivées que de rafraîchissements, avec une attente dans
            // la présentation : la synchronisation verticale est faite hors du jeu (pilote,
            // Windows), quel que soit le mode demandé ; des images en file : du retard à l'écran.
            let mut fs = DXGI_FRAME_STATISTICS::default();
            // SAFETY : appels documentés de la chaîne d'images, structure à sa taille.
            let stats = unsafe {
                sc.GetFrameStatistics(&mut fs)
                    .and_then(|()| sc.GetLastPresentCount())
            };
            static STATS_FAILED: std::sync::atomic::AtomicU32 =
                std::sync::atomic::AtomicU32::new(0);
            static STATS_FROZEN: std::sync::atomic::AtomicU32 =
                std::sync::atomic::AtomicU32::new(0);
            match stats {
                Ok(sent) => {
                    STATS_FAILED.store(0, std::sync::atomic::Ordering::Relaxed);
                    let now = (sent, fs.PresentCount, fs.SyncRefreshCount);
                    if let Some(before) = self.present_stats.replace(now) {
                        let d = |a: u32, b: u32| u64::from(a.wrapping_sub(b));
                        let (sent_d, shown_d, refresh_d) =
                            (d(now.0, before.0), d(now.1, before.1), d(now.2, before.2));
                        // (v448) Windows n'avance pas toujours ces compteurs (journal du 5
                        // décembre, portable, fenêtre : figés au bout d'une minute, « 0 image
                        // arrivée, 34 en file » au bilan, faux) : sans un rafraîchissement de
                        // plus depuis le relevé d'avant, rien n'est dit, ni la file.
                        if present_stats_fresh(sent_d, shown_d, refresh_d) {
                            STATS_FROZEN.store(0, std::sync::atomic::Ordering::Relaxed);
                            perf::count("présentation : images envoyées à l'écran", sent_d);
                            perf::count("présentation : images arrivées à l'écran", shown_d);
                            perf::count(
                                "présentation : rafraîchissements de l'écran pendant ce temps",
                                refresh_d,
                            );
                            let queued = sent.wrapping_sub(fs.PresentCount);
                            if queued < 64 {
                                perf::gauge(
                                    "présentation : images en file devant l'écran",
                                    queued as f32,
                                );
                            }
                        } else if refresh_d == 0
                            && STATS_FROZEN.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 64
                        {
                            log::info!(
                                "présentation : Windows n'avance plus les compteurs de l'écran \
                                 (rien au bilan tant qu'ils sont figés)"
                            );
                        }
                    }
                }
                Err(e) => {
                    self.present_stats = None;
                    // (Une erreur passagère après un changement de fenêtre est normale : dite
                    // seulement si elle dure.)
                    if STATS_FAILED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) == 8 {
                        log::info!("présentation : compteurs de l'écran indisponibles ({e})");
                    }
                }
            }
            // (v437) Sans l'interface (« No such interface supported » à chaque fois sur le PC de
            // Viendax, 30 novembre) : dit une fois, puis plus rien à relever ni au bilan.
            static NO_MEDIA: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if NO_MEDIA.load(std::sync::atomic::Ordering::Relaxed) {
                return;
            }
            let media = match sc.cast::<IDXGISwapChainMedia>() {
                Ok(m) => m,
                Err(e) => {
                    NO_MEDIA.store(true, std::sync::atomic::Ordering::Relaxed);
                    log::info!("présentation : statistiques de DXGI indisponibles ({e})");
                    return;
                }
            };
            let mut st = DXGI_FRAME_STATISTICS_MEDIA::default();
            // SAFETY : appel documenté, structure à sa taille.
            let mode = unsafe { media.GetFrameStatisticsMedia(&mut st) }.map(|()| st.CompositionMode);
            let name = match mode {
                Ok(DXGI_FRAME_PRESENTATION_MODE_COMPOSED) => "présentation : composée par Windows",
                Ok(DXGI_FRAME_PRESENTATION_MODE_OVERLAY) => "présentation : plan de l'écran",
                Ok(DXGI_FRAME_PRESENTATION_MODE_NONE) => "présentation : directe",
                Ok(_) => "présentation : composition ratée",
                // (v436) L'erreur de DXGI une fois au journal, pour savoir laquelle ((v437) sur le
                // PC de Viendax, c'était l'interface qui manquait : voir plus haut).
                Err(e) => {
                    static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
                    if !SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        log::info!("présentation : statistiques de DXGI indisponibles ({e})");
                    }
                    "présentation : statistiques indisponibles"
                }
            };
            perf::count(name, PRESENT_SAMPLE);
        }
    }

    /// Une image vient d'être envoyée à la carte (`index`) : comptée dans sa file.
    fn note_submit(&mut self, index: wgpu::SubmissionIndex) {
        self.in_flight.push_back(index);
        self.sent += 1;
        let done = self.done.clone();
        self.queue.on_submitted_work_done(move || {
            done.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        });
        // Au journal : images envoyées que la carte n'a pas finies au moment de l'envoi
        // (celle-ci comprise). Au-delà de `queue_depth`, la souris prend du retard.
        let pending = self
            .sent
            .saturating_sub(self.done.load(std::sync::atomic::Ordering::Relaxed));
        perf::gauge("file de la carte (images)", pending as f32);
    }

    fn marker(&self, m: Marker) {
        if let Some(l) = &self.latency {
            l.marker(m);
        }
    }

    /// (v217) Couleur moyenne (linéaire) de l'image de bloc `layer`, sans ses pixels
    /// transparents : le dessus d'un bloc vu de très loin.
    pub fn layer_mean(&self, layer: u16) -> [f32; 3] {
        self.layer_means
            .get(layer as usize)
            .copied()
            .unwrap_or([0.1, 0.1, 0.1])
    }

    /// Charge les textures d'un autre pack de ressources (blocs + interface).
    pub fn load_pack(&mut self, pack: &ResourcePack) {
        let block_tex = textures::load_block_textures(pack);
        self.block_view = upload_block_texture(&self.device, &self.queue, &block_tex);
        self.layer_means = layer_means(&block_tex);
        self.dyn_gpu.bind_bake(
            &self.device,
            &self.voxels,
            &self.block_view,
            &self.block_sampler,
        );
        self.rebuild_world_groups();
        self.voxels.upload_palette(&self.queue, &block_tex);
        let atlas = textures::build_gui_atlas(pack, &overlay::font_bitmap());
        self.overlay.set_atlas(&self.device, &self.queue, &atlas);
        self.pack_name = pack.name.clone();
        let names: Vec<&str> = minelib_world::registry::registry()
            .textures
            .iter()
            .filter_map(|t| match t {
                minelib_world::registry::TexSrc::Pack(n)
                | minelib_world::registry::TexSrc::Tint(n, _)
                | minelib_world::registry::TexSrc::Banner(n, _)
                | minelib_world::registry::TexSrc::Or(n, _) => Some(*n),
                minelib_world::registry::TexSrc::Glass(_, _) => Some("glass"),
                _ => None,
            })
            .collect();
        log::info!(
            "pack de ressources : {} ({} / {} textures de blocs fournies par le pack, {} px)",
            pack.name,
            pack.own_block_textures(&names),
            names.len(),
            block_tex.size
        );
    }

    /// Taille d'origine (pixels) d'une image de l'interface.
    pub fn sprite_size(&self, name: &str) -> Option<(u32, u32)> {
        self.overlay.sprite_size(name)
    }

    /// Oublie tous les maillages (on quitte un monde).
    pub fn clear_meshes(&mut self) {
        self.meshes.clear();
        // (v496) Les grilles des lumières de ce monde ne valent plus rien.
        self.dyn_gpu.forget_homes();
        self.conn = Default::default();
        self.vis.clear();
        self.vis_cam = None;
        self.vis_version += 1;
        self.mesh_version += 1;
        // Les grands tampons sont rendus : le nouveau monde repart de zéro (même budget).
        let budget = self.arena.budget;
        self.arena = arena::Arena {
            budget,
            ..Default::default()
        };
        // Nouveau monde : l'historique de l'anticrénelage ne vaut plus rien.
        if let Some(t) = &mut self.taa {
            t.reset = true;
            t.prev_view_proj = None;
            t.prev_eye = None;
        }
    }

    pub fn antialiasing(&self) -> bool {
        self.taa.is_some()
    }

    /// Les shaders lourds du monde sont-ils compilés ? (Ils le sont en tâche de fond au
    /// lancement ; d'ici là le monde ne montre que le ciel.)
    pub fn world_ready(&self) -> bool {
        match &self.taa {
            Some(t) => t.heavy.try_get().is_some(),
            None => true,
        }
    }

    /// (v420) Les shaders lancés au démarrage sont-ils tous prêts : ceux du monde, des reflets,
    /// des miroirs, et ceux des lumières s'ils sont lancés ? Pour le journal du lancement, et
    /// pour que le jeu sache que DXC a fini ses compilations du démarrage (`minelib::dxc`).
    pub fn startup_shaders_ready(&self) -> bool {
        self.world_ready()
            && self.reflect_pipeline.try_get().is_some()
            && self.planar_pipes.try_get().is_some()
            && self.water_mirror_pipe.try_get().is_some()
            && self.lit.as_ref().is_none_or(|l| l.try_get().is_some())
            && self
                .planar_lit
                .as_ref()
                .is_none_or(|l| l.try_get().is_some())
    }

    /// (v420) Le cache des shaders depuis le lancement, pour le journal du jeu.
    pub fn shader_cache_note(&self) -> String {
        cache_note()
    }

    /// Attend la fin de la compilation des shaders lourds (essais, captures).
    pub fn wait_world_ready(&self) {
        if let Some(t) = &self.taa {
            let _ = t.heavy.get();
        }
    }

    /// Pipelines du monde sans anticrénelage, compilés à la première utilisation (essais).
    fn plain_pipes(&self) -> &taa::Heavy {
        self.plain.get_or_init(|| {
            let vertex_layout = world_vertex_layout();
            let vl = std::slice::from_ref(&vertex_layout);
            let greater = wgpu::CompareFunction::Greater; // Z inversé : 1 = près, 0 = infini
            let (device, layout, shader, format) = (
                &self.device,
                &self.world_layout,
                &self.world_shader,
                self.config.format,
            );
            let mk = |label: &str, fs: &str, cull, depth_write, blend| {
                surface_pipeline(
                    device,
                    layout,
                    shader,
                    format,
                    label,
                    "vs_block",
                    fs,
                    vl,
                    cull,
                    depth_write,
                    greater,
                    blend,
                )
            };
            let back = Some(wgpu::Face::Back);
            std::thread::scope(|sc| {
                let block = sc.spawn(|| mk("blocs", "fs_block_fast", back, true, None));
                // Miroirs et métaux : shader complet (reflets), sur peu de pixels.
                let reflective = sc.spawn(|| mk("reflets", "fs_block", back, true, None));
                // Eau, glace, verre : mélange alpha, sans écrire la profondeur, visibles des
                // deux côtés.
                let translucent = sc.spawn(|| {
                    mk(
                        "translucide",
                        "fs_block_translucent",
                        None,
                        false,
                        Some(wgpu::BlendState::ALPHA_BLENDING),
                    )
                });
                taa::Heavy {
                    block: block.join().expect("pipeline des blocs"),
                    reflective: reflective.join().expect("pipeline réfléchissant"),
                    translucent: translucent.join().expect("pipeline translucide"),
                    translucent_flat: None,
                }
            })
        })
    }

    /// Active ou coupe l'anticrénelage temporel (TAA).
    pub fn set_antialiasing(&mut self, on: bool) {
        if on == self.taa.is_some() {
            return;
        }
        self.taa = on.then(|| {
            taa::Taa::new(
                &self.device,
                &self.world_layout,
                &self.world_shader,
                self.config.format,
            )
        });
        if let Some(t) = &mut self.taa {
            t.set_light(&self.device, self.aa_economy);
        }
    }

    /// (v472) La fréquence de l'écran où est la fenêtre (avec la limite d'images du joueur si
    /// elle est plus basse) : au-delà, la réserve de la carte lisse les rayons (`lissage.rs`).
    /// `None` : pas connue, les rayons restent aux réglages.
    pub fn set_screen_rate(&mut self, hz: Option<f32>) {
        self.lissage.set_rate(hz);
        self.screen_hz = hz;
    }

    /// (v496) La fenêtre du jeu est-elle au premier plan ? Derrière une autre, Windows ne rend
    /// qu'une image de sa chaîne par rafraîchissement de l'écran : cette attente-là est voulue
    /// (`retenue.rs`).
    pub fn set_foreground(&mut self, on: bool) {
        self.foreground = on;
    }

    /// (v496) Fin d'une image qui a attendu `wait_ms` l'image suivante de la fenêtre : si
    /// Windows retient le jeu dans un mode d'affichage qui ne doit pas le retenir, la chaîne
    /// d'images est refaite (`retenue.rs`).
    fn note_hold(&mut self, wait_ms: f32) {
        let now = std::time::Instant::now();
        let Some(prev) = self.hold_mark.replace(now) else {
            return;
        };
        let frame_ms = (now - prev).as_secs_f32() * 1000.0;
        let free = self.foreground && self.config.present_mode != wgpu::PresentMode::Fifo;
        let t = (now - self.hold_t0).as_secs_f64();
        if let Some(redo) = self.retenue.frame(t, wait_ms, frame_ms, free) {
            log::warn!("{}", redo.line(self.screen_hz));
            // L'image prise d'avance appartient à la chaîne d'avant : rendue d'abord.
            self.ahead = None;
            self.surface.configure(&self.device, &self.config);
            self.present_stats = None;
        }
        if self.retenue.exhausted() {
            let (wait, frame) = self.retenue.measured();
            log::warn!(
                "chaîne d'images : Windows retient toujours le jeu ({wait:.1} ms d'attente par image \
                 sur {frame:.1}) après {} essais : la refaire ne suffit pas (affichage {:?})",
                retenue::TRIES,
                self.config.present_mode,
            );
        }
    }

    /// (v448) Anticrénelage allégé : le même calcul avec moitié moins de lectures par pixel
    /// (`fs_resolve`), pour la partie graphique intégrée (`gpu_plan` du jeu). « Carte intégrée :
    /// échelle de rendu, anticrénelage allégé » (Viendax, 5 décembre). Rien ne change sinon.
    pub fn set_aa_economy(&mut self, on: bool) {
        self.aa_economy = on;
        if let Some(t) = &mut self.taa {
            t.set_light(&self.device, on);
        }
    }

    /// Voir `set_aa_economy`.
    pub fn aa_economy(&self) -> bool {
        self.aa_economy
    }

    /// Image sans monde : seulement l'interface (menus).
    pub fn render_ui(&mut self, ui: &Ui) {
        let frame = match self.window_frame() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return;
            }
            Err(e) => {
                log::warn!("image ignorée : {e}");
                return;
            }
        };
        let view = frame.texture.create_view(&Default::default());
        let prep = perf::scope("rendu : préparation (menus)");
        self.overlay
            .prepare(&self.device, &self.queue, None, Some(ui), self.size());
        // Objets 3D des menus (logos, icônes de blocs) : sans main ni bras.
        let hand = self
            .viewmodel
            .prepare_with(&self.queue, &[], &self.overlay.models);
        self.viewmodel.prepare_arm(&self.queue, &[]);
        let mut encoder = self.device.create_command_encoder(&Default::default());
        drop(prep);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("menus"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.01,
                            g: 0.01,
                            b: 0.015,
                            a: 1.0,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            draw_hud(
                &mut pass,
                &self.viewmodel,
                &self.overlay,
                self.world_group(),
                hand,
                None,
                None,
                None,
            );
        }
        self.capture
            .encode(&self.device, &mut encoder, &frame.texture);
        self.marker(Marker::SimulationEnd);
        self.marker(Marker::RenderSubmitStart);
        // (v366) Mesurés comme ceux du jeu : un gel des menus pendant la compilation des
        // shaders au lancement (4,8 s le 28/11) passait dans « hors mesure ».
        {
            let _s = perf::scope("rendu : envoi au GPU (menus)");
            let sent = self.queue.submit([encoder.finish()]);
            self.note_submit(sent);
        }
        self.marker(Marker::RenderSubmitEnd);
        self.marker(Marker::PresentStart);
        {
            let _s = perf::scope("rendu : présentation (menus)");
            frame.present();
        }
        self.marker(Marker::PresentEnd);
    }

    /// Liste des maillages visibles, triés de l'avant vers l'arrière.
    fn cull(&mut self, view_proj: Mat4, eye: Vec3, max_dist: f32) -> FrameStats {
        {
            let _d = perf::detail("rendu : dont grottes");
            self.update_visibility(eye);
        }
        // Rien n'a bougé (caméra, chunks, tranches visibles) : la liste et les commandes de
        // l'image précédente sont encore bonnes, le tampon de dessin aussi.
        let key = (
            view_proj.to_cols_array(),
            eye.to_array(),
            max_dist,
            self.mesh_version,
            self.vis_version,
        );
        if self.cull_key.as_ref() == Some(&key) {
            return self.cull_stats;
        }
        self.cull_key = Some(key);
        let liste = perf::detail("rendu : dont liste des chunks");
        let planes = frustum_planes(view_proj);
        let mut stats = FrameStats::default();
        self.draw_list.clear();
        let mut hidden = 0u32;
        // (v479) Les chunks à dessiner, avec leur maillage et leurs tranches visibles, lus une
        // seule fois ici : la suite ne cherche plus rien dans les tables. « Quand je bouge, tu
        // arrêtes de pomper ma carte graphique » (Viendax, 7 décembre) : sur son PC fixe, dès
        // que la caméra bougeait, cette préparation prenait 1 à 2 ms par image (le processeur
        // limitait les FPS, la carte attendait).
        let versions = (self.mesh_version, self.vis_version);
        if self.cull_boxes_for != Some(versions) {
            self.cull_boxes.clear();
            for (key, c) in &self.meshes {
                let MeshKey::Chunk(p) = key;
                let mask = self.vis.get(p).copied().unwrap_or(occlusion::ALL);
                self.cull_boxes.push((c.min, c.max, *key, mask));
            }
            self.cull_boxes_for = Some(versions);
        }
        let mut shown: Vec<(f32, MeshKey, &ChunkGpu, u32)> =
            Vec::with_capacity(self.draw_list.capacity());
        for &(min, max, key, mask) in &self.cull_boxes {
            stats.chunks_total += 1;
            // Chunk dont aucune tranche n'est visible depuis la caméra (sous la roche).
            if mask == 0 {
                hidden += 1;
                continue;
            }
            // Distance horizontale de l'œil à la boîte.
            let dx = (min.x - eye.x).max(0.0).max(eye.x - max.x);
            let dz = (min.z - eye.z).max(0.0).max(eye.z - max.z);
            let d = (dx * dx + dz * dz).sqrt();
            if d > max_dist || !aabb_visible(&planes, min, max) {
                continue;
            }
            if let Some(c) = self.meshes.get(&key) {
                shown.push((d, key, c, mask));
            }
        }
        perf::gauge("chunks entièrement cachés (grottes)", hidden as f32);
        // De l'avant vers l'arrière : le test de profondeur rejette tôt ce qui est caché.
        shown.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        self.draw_list.extend(shown.iter().map(|s| (s.0, s.1)));
        drop(liste);
        let construit = perf::detail("rendu : dont commandes des chunks");
        // (v197) Les chunks qui reflètent et les translucides, repérés une fois ici.
        self.reflect_draws.clear();
        self.translucent_draws.clear();
        self.translucent_boxes.clear();
        self.mirror_chunks.clear();
        self.extra_triangles = 0;
        for &(_, key, c, mask) in &shown {
            self.extra_triangles += (c.reflective + c.translucent) as usize / 3;
            if !c.mirrors.is_empty() || !c.metals.is_empty() {
                self.mirror_chunks.push((key, mask));
            }
            let first = c.slot.istart as u32 + c.count;
            if c.reflective > 0 {
                self.reflect_draws
                    .push((c.slot.page, first, c.reflective, c.slot.vstart as i32));
            }
            if c.translucent > 0 {
                self.translucent_draws.push((
                    c.slot.page,
                    first + c.reflective,
                    c.translucent,
                    c.slot.vstart as i32,
                ));
                // (v448) Seulement si ses faces translucides peuvent être à l'écran : hors de
                // la vue, les lumières n'ont rien à y éclairer (`Renderer::render`, passe des
                // lumières sur l'eau).
                if water_in_view(&planes, eye, c.water) {
                    self.translucent_boxes.push(c.water);
                }
            }
        }

        // Commandes de dessin indirect, groupées par page (l'ordre avant → arrière est gardé
        // dans chaque page : tri stable) : une page = un appel. (v479) Celles de chaque chunk
        // sont gardées d'une image à l'autre et seulement refaites quand elles changent
        // (`assemble_commands`) : plus de calcul en parallèle à chaque image (des fils lancés
        // puis attendus à chaque image coûtaient plus qu'ils ne rapportaient).
        let mut cmds = std::mem::take(&mut self.cull_cmds);
        cmds.clear();
        self.page_groups.clear();
        if self.arena.pages.len() > 1 {
            shown.sort_by_key(|s| s.2.slot.page);
        }
        let mut fresh = Vec::new();
        let drawn_tris = assemble_commands(
            shown.iter().map(|&(_, k, c, m)| (k, c, m)),
            eye,
            &mut cmds,
            &mut self.page_groups,
            &mut fresh,
        );
        drop(shown);
        for (key, sig, bytes, tris) in fresh {
            if let Some(c) = self.meshes.get_mut(&key) {
                let cache = c.cmds_cache.get_or_insert_with(|| (0, Vec::new(), 0));
                cache.0 = sig;
                cache.1.clear();
                cache.1.extend_from_slice(&cmds[bytes]);
                cache.2 = tris;
            }
        }
        self.drawn_triangles = drawn_tris;
        drop(construit);
        let _envoi = perf::detail("rendu : dont envoi des commandes");
        perf::gauge("chunks dans la liste", self.draw_list.len() as f32);
        perf::gauge("chunks du rendu", self.meshes.len() as f32);
        let n = (cmds.len() / 20) as u64;
        if n > self.indirect_cap {
            self.indirect_cap = n.next_power_of_two();
            self.indirect = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("dessins indirects"),
                size: 20 * self.indirect_cap,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !cmds.is_empty() {
            self.queue.write_buffer(&self.indirect, 0, &cmds);
        }
        self.cull_cmds = cmds;
        self.cull_stats = stats;

        stats
    }

    /// Triangles qui reflètent des chunks visibles (pipeline déjà choisi).
    fn draw_reflective<'p>(&'p self, pass: &mut wgpu::RenderPass<'p>) {
        let mut bound = usize::MAX;
        for &(page, first, count, vstart) in &self.reflect_draws {
            if bound != page {
                bound = page;
                let pg = &self.arena.pages[bound];
                pass.set_vertex_buffer(0, pg.vertices.slice(..));
                pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
            }
            pass.draw_indexed(first..first + count, vstart, 0..1);
        }
    }

    /// Ciel, blocs opaques, blocs qui reflètent, translucides, contour du bloc visé
    /// (pipelines : [ciel, blocs, translucides, contour, reflets]).
    /// Ciel, blocs, miroirs, entités, puis écrans vidéo, translucides et contour, dans la
    /// même passe (sans l'anticrénelage).
    fn draw_scene<'p>(
        &'p self,
        pass: &mut wgpu::RenderPass<'p>,
        pipes: ScenePipes<'p>,
        stats: &mut FrameStats,
    ) {
        if self.draw_opaque(pass, &pipes, stats) {
            self.draw_after(pass, &pipes);
        }
    }

    /// Passe des opaques : ciel, blocs, miroirs, entités. Avec l'anticrénelage, elle laisse
    /// aussi albédo et surface pour l'éclairage différé des lumières dynamiques. Faux si les
    /// shaders lourds ne sont pas encore prêts (le ciel seulement).
    fn draw_opaque<'p>(
        &'p self,
        pass: &mut wgpu::RenderPass<'p>,
        pipes: &ScenePipes<'p>,
        stats: &mut FrameStats,
    ) -> bool {
        pass.set_bind_group(0, self.world_group(), &[]);

        // Shaders lourds pas encore compilés (tout début du jeu) : le ciel seulement.
        let Some(heavy) = pipes.heavy else {
            pass.set_pipeline(pipes.sky);
            pass.draw(0..3, 0..1);
            return false;
        };

        // Blocs opaques : une page entière par appel (dessin indirect multiple), sinon un
        // appel par chunk mais sans changer de tampon.
        pass.set_pipeline(&heavy.block);
        for &(page, first, count) in &self.page_groups {
            let pg = &self.arena.pages[page];
            pass.set_vertex_buffer(0, pg.vertices.slice(..));
            pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
            if self.multi_draw {
                pass.multi_draw_indexed_indirect(&self.indirect, first as u64 * 20, count);
            } else {
                for k in 0..count {
                    pass.draw_indexed_indirect(&self.indirect, (first + k) as u64 * 20);
                }
            }
        }
        stats.triangles += self.extra_triangles;
        stats.chunks_drawn += self.draw_list.len();

        // Miroirs et métaux : seulement les chunks qui en ont, avec le shader des reflets.
        pass.set_pipeline(&heavy.reflective);
        self.draw_reflective(pass);

        // Opaques réellement envoyés (faces tournées vers la caméra seulement).
        stats.triangles += self.drawn_triangles as usize;
        perf::gauge(
            "milliers de triangles par image",
            self.drawn_triangles as f32 / 1000.0,
        );
        // Entités (joueurs, têtes, cadres) avant le verre et l'eau : elles se voient à
        // travers, teintées, au lieu de passer devant.
        self.entities.draw(pass, self.world_group(), pipes.taa);
        // (v203) Le ciel en dernier, seulement sur les pixels où rien n'a été dessiné (sa
        // profondeur, 0 à l'infini, ne passe que sur la valeur effacée) : avant, il était
        // calculé pour tout l'écran (nuages, étoiles, lune), puis recouvert. Même image (tout
        // ce qui est dessiné avant écrit sa profondeur, sans mélange).
        pass.set_bind_group(0, self.world_group(), &[]);
        pass.set_pipeline(pipes.sky);
        pass.draw(0..3, 0..1);
        true
    }

    /// (v217) Carte d'ombre du soleil des joueurs (voir `sunmap`) : joueurs de
    /// `p.sun_casters` envoyés à la carte graphique, uniformes de sa passe écrits, et
    /// `globals` reçoit sa vue-projection (x = 0 : rien à lire, soleil couché ou personne).
    /// Renvoie vrai si sa passe est à faire.
    fn prepare_sun_map(&mut self, p: &FrameParams, globals: &mut Globals) -> bool {
        let sun = Vec3::from(p.sun);
        let on = !p.sun_casters.is_empty()
            && sun.y > -0.02
            && p.daylight > 0.0
            && self.entities.has_player_mesh();
        self.entities
            .prepare_sun_casters(&self.queue, if on { p.sun_casters } else { &[] });
        if !on {
            globals.psm_info = [0.0; 4];
            return false;
        }
        let half = p.player_shadow_distance.max(16.0) + 4.0;
        // (v254) Comptée depuis la caméra, comme celles de la caméra.
        let (vp, bias) = sunmap::view_proj_from(sun, p.eye, half, p.eye);
        globals.psm_vp = vp.to_cols_array_2d();
        globals.psm_info = [1.0, sunmap::SIZE as f32, bias, 0.0];
        let mut own = *globals;
        own.view_proj = globals.psm_vp;
        own.clip = [0.0; 4];
        self.queue
            .write_buffer(&self.sun_map.globals, 0, bytemuck::bytes_of(&own));
        true
    }

    /// (v217) Passe de la carte d'ombre du soleil : les joueurs en profondeur, vus du soleil.
    fn encode_sun_map(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("ombres des joueurs au soleil"),
            color_attachments: &[],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &self.sun_map.view,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: self.gpu_timer.as_ref().and_then(|t| t.pass(gpu_timer::SUN)),
            occlusion_query_set: None,
        });
        self.entities.draw_sun_casters(&mut pass, &self.sun_group);
    }

    /// (v190) Miroirs redessinés à cette image (voir `planar`) : choisit les images (miroirs
    /// des chunks dessinés vus de face, dans le champ, à portée des reflets ; puis
    /// les miroirs vus dans leurs images, et ainsi de suite), prépare pour chacune ce
    /// qu'elle montre (chunks dans son cône, commandes de dessin, uniformes vus d'elle, et
    /// les images des miroirs qu'on y voit), et remplit `g` (uniformes de l'image) pour que
    /// les faces de miroir y lisent leur reflet. `vp` : vue-projection sans tremblement ;
    /// `size` : taille de l'image du monde.
    fn prepare_mirrors(
        &mut self,
        vp: Mat4,
        eye: Vec3,
        size: (u32, u32),
        fog_end: f32,
        g: &mut Globals,
    ) {
        self.planar.draws.clear();
        g.mirror_count = [0.0; 4];
        if self.planar_pipes.try_get().is_none() {
            return;
        }
        let frustum = frustum_planes(vp);
        let roots = {
            // (v190) Seulement les miroirs des tranches qu'on peut voir (pas ceux de la
            // surface depuis une grotte fermée). (v479) Parmi les seuls chunks de la liste qui
            // en ont (`mirror_chunks`, avec leurs tranches visibles).
            let visible = |metal: bool| {
                self.mirror_chunks
                    .iter()
                    .filter_map(|&(k, mask)| self.meshes.get(&k).map(|c| (c, mask)))
                    .flat_map(move |(c, mask)| {
                        if metal { &c.metals } else { &c.mirrors }
                            .iter()
                            .filter(move |r| planar::in_sections(r, mask))
                    })
            };
            let mut roots = planar::candidates(visible(false), eye, &frustum, planar::RANGE);
            // (v223) Les faces de métal tout près de la caméra : des miroirs aussi.
            let metals = planar::candidates(visible(true), eye, &frustum, planar::METAL_RANGE);
            planar::merge(&mut roots, metals);
            roots
        };
        if roots.is_empty() {
            return;
        }
        // (v201) Les blocs des images sont-ils dessinés avec les lumières (comme dans
        // `encode_mirrors`) ?
        let mirror_lit = self.planar_lit().is_some() && self.dyn_gpu.active();
        // Images à la taille du monde, faites au premier miroir vu (pas de mémoire prise
        // dans les mondes sans miroir).
        if self.planar.size != size {
            self.planar.resize(&self.device, size);
            self.rebuild_world_groups();
        }
        if self
            .planar
            .groups
            .iter()
            .any(|g| g.len() != planar::MAX_PLANAR)
        {
            return;
        }
        let _s = perf::scope("rendu : miroirs (préparation)");
        // (v506) « La lumière est fixe et les blocs aussi, il n'y a pas de raison de la mettre
        // à jour » (Viendax, 12 décembre, 14 h 05), « recherche tous les autres cas […] dans
        // la même idée » (15 h 17), « même sur des choses en mouvement » (15 h 28) : les chunks
        // vus dans chaque image de miroir étaient cherchés deux fois par image (pour trouver
        // les miroirs qu'on y voit, puis pour la dessiner), dans toute la table des maillages,
        // la caméra immobile comprise (0,4 à 1,2 ms de processeur par image chez lui, le
        // 11 décembre). Maintenant une seule fois par image de miroir qui a changé, dans les
        // boîtes à la suite de `cull` ; une image qui n'a pas changé (même prise de vue, mêmes
        // maillages, même portée) reprend sa liste et ses commandes de l'image d'avant.
        self.sights.start((self.mesh_version, fog_end.to_bits()));
        let meshes = &self.meshes;
        let flat = self.cull_boxes_for == Some((self.mesh_version, self.vis_version));
        let boxes = &self.cull_boxes;
        let look = |n: &planar::Node| -> Vec<(f32, MeshKey)> {
            if flat {
                mirror_list(n, boxes.iter().map(|b| (b.0, b.1, b.2)), fog_end)
            } else {
                mirror_list(n, meshes.iter().map(|(k, c)| (c.min, c.max, *k)), fog_end)
            }
        };
        let sights = &mut self.sights;
        let nodes = planar::plan(roots, (vp, eye), size, |n| {
            let s = sights.of(n, || look(n));
            let rects = s
                .list
                .iter()
                .filter_map(|(_, k)| meshes.get(k))
                .flat_map(|c| c.mirrors.iter());
            planar::candidates(rects, n.eye, &n.portal, planar::RANGE)
        });
        let mut cmds: Vec<u8> = Vec::with_capacity(self.planar.cmds.len());
        let mut draws = Vec::with_capacity(nodes.len());
        for n in &nodes {
            // (v506) Ses commandes : celles de l'image d'avant si elle n'a pas changé.
            let s = sights.of(n, || look(n));
            if s.cmds.is_none() {
                s.cmds = Some(mirror_commands(&s.list, n, meshes));
            }
            let Some((own, own_groups, chunks)) = &s.cmds else {
                continue;
            };
            let base = (cmds.len() / 20) as u32;
            cmds.extend_from_slice(own);
            let groups = own_groups
                .iter()
                .map(|&(page, first, count)| (page, first + base, count))
                .collect();
            let chunks = chunks.clone();
            // Uniformes vus de l'image : sa caméra, rien derrière son plan, pas de bloc visé,
            // les images des miroirs qu'on y voit ; l'eau y renvoie ses rayons à peu de
            // rebonds ; pas de lumière des torches renvoyée par les miroirs (un rayon par
            // pixel).
            let mut mg = *g;
            // (v201) Sans les lumières dans l'image du miroir, la lumière des blocs reste.
            if !mirror_lit {
                mg.torch_swap = [0.0; 4];
            }
            // (v254) Comptées depuis le reflet de l'œil, sa caméra (et la carte du soleil,
            // comptée depuis l'œil, ramenée à lui).
            mg.view_proj = eye_relative(n.vp).to_cols_array_2d();
            mg.cur_view_proj = mg.view_proj;
            mg.prev_view_proj = mg.view_proj;
            mg.cam_pos = [n.eye.x, n.eye.y, n.eye.z, g.cam_pos[3]];
            let main_eye = Vec3::new(g.cam_pos[0], g.cam_pos[1], g.cam_pos[2]);
            mg.psm_vp =
                shifted(Mat4::from_cols_array_2d(&g.psm_vp), main_eye, n.eye).to_cols_array_2d();
            mg.refl_vp =
                shifted(Mat4::from_cols_array_2d(&g.refl_vp), main_eye, n.eye).to_cols_array_2d();
            // (v512) À la taille de son image (la moitié de côté à deux reflets et plus).
            let img = self.planar.image_size(n.array);
            mg.screen = [
                img.0 as f32,
                img.1 as f32,
                g.screen[2].min(planar::MIRROR_BOUNCES),
                g.screen[3],
            ];
            // (v512) L'œil de la vue et le niveau de l'image (les lumières au mieux près de l'œil
            // dans un reflet direct, au plus simple dans un reflet de reflet).
            mg.near = [main_eye.x, main_eye.y, main_eye.z, n.level as f32];
            // (v512) Ses textures au niveau de détail de ses pixels : l'anticrénelage ne passe
            // pas sur l'image d'un miroir (`fine_grad` de world.wgsl).
            mg.detail[0] = 1.0;
            mg.clip = n.plane.clip();
            mg.sel_min[3] = 0.0;
            mg.light[3] = 0.0;
            mg.refl_cam[3] = 0.0;
            mirror_uniforms(&mut mg, n.eye, n.children.iter().map(|&c| &nodes[c]));
            self.queue.write_buffer(
                &self.planar.globals[n.array][n.layer],
                0,
                bytemuck::bytes_of(&mg),
            );
            draws.push((
                n.level,
                planar::MirrorDraw {
                    array: n.array,
                    layer: n.layer,
                    scissor: planar::scissor_in(n.array, n.scissor, size),
                    groups,
                    chunks,
                    metal: n.plane.metal,
                },
            ));
        }
        mirror_uniforms(g, eye, nodes.iter().filter(|n| n.parent.is_none()));
        // (v506) Au journal : combien d'images de miroir ont été cherchées de nouveau (0 caméra
        // immobile), sur combien.
        perf::gauge("miroirs : images", nodes.len() as f32);
        // (v512) Les pixels des reflets directs, et ceux des reflets de reflets (dessinés au
        // quart : la moitié de côté).
        let (direct, deep) = nodes.iter().fold((0.0, 0.0), |(a, b), n| {
            if n.array == 0 {
                (a + n.area(), b)
            } else {
                (a, b + n.area() / 4.0)
            }
        });
        perf::gauge(
            "miroirs : milliers de pixels des reflets directs",
            direct / 1000.0,
        );
        perf::gauge(
            "miroirs : milliers de pixels des reflets de reflets (au quart)",
            deep / 1000.0,
        );
        perf::gauge(
            "miroirs : images cherchées de nouveau",
            self.sights.looked as f32,
        );
        // Les images des miroirs vus dans un miroir avant celle où on les voit.
        draws.sort_by_key(|d| std::cmp::Reverse(d.0));
        let n = (cmds.len() / 20) as u64;
        // (v506) Le tampon des commandes garde celles de l'image d'avant : rien à envoyer à
        // la carte si ce sont les mêmes.
        let mut same = cmds == self.planar.cmds;
        if n > self.planar.indirect_cap {
            self.planar.indirect_cap = n.next_power_of_two();
            self.planar.indirect = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("dessins indirects des miroirs"),
                size: 20 * self.planar.indirect_cap,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            same = false;
        }
        if !cmds.is_empty() && !same {
            self.queue.write_buffer(&self.planar.indirect, 0, &cmds);
        }
        self.planar.cmds = cmds;
        self.planar.draws = draws.into_iter().map(|d| d.1).collect();
    }

    /// (v190) Dessine les images des miroirs préparées par `prepare_mirrors` : ciel, blocs,
    /// blocs qui reflètent (sans leur reflet), entités et joueurs (et soi-même), puis l'eau
    /// et le verre, seulement dans le rectangle du miroir. (v387) Celle d'un métal part vide
    /// (a = 0), sans ciel : rien ne s'y voit au-delà de `planar::METAL_DEPTH`.
    fn encode_mirrors(&self, encoder: &mut wgpu::CommandEncoder) {
        let Some(pipes) = self.planar_pipes.try_get() else {
            return;
        };
        let count = self.planar.draws.len();
        // (v512) Les reflets de reflets d'abord (les plus profonds d'abord), puis les reflets
        // directs : chacun sa mesure.
        let deep = self.planar.draws.iter().filter(|d| d.array != 0).count();
        for (k, d) in self.planar.draws.iter().enumerate() {
            let group = &self.planar.groups[d.array][d.layer];
            // (v426) Tous les miroirs en une mesure : début à la première passe, fin à la
            // dernière. (v512) Deux : les reflets de reflets, puis les reflets directs.
            let ts = self.gpu_timer.as_ref().and_then(|t| {
                if k < deep {
                    t.span(gpu_timer::MIRROR_DEEP, k == 0, k + 1 == deep)
                } else {
                    t.span(gpu_timer::MIRROR, k == deep, k + 1 == count)
                }
            });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("miroir"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.planar.images[d.array].layers[d.layer],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(if d.metal {
                            wgpu::Color::TRANSPARENT
                        } else {
                            wgpu::Color::BLACK
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    // (v512) À la taille de l'image (la moitié de côté à deux reflets et plus).
                    view: if d.array == 0 {
                        &self.planar.depth
                    } else {
                        &self.planar.depth_half
                    },
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: ts,
                occlusion_query_set: None,
            });
            let [x, y, w, h] = d.scissor;
            pass.set_scissor_rect(x, y, w, h);
            pass.set_bind_group(0, group, &[]);
            // (v198) Lumières de l'éditeur : leurs taches de lumière aussi dans le reflet.
            let block = self
                .planar_lit()
                .filter(|_| self.dyn_gpu.active())
                .unwrap_or(&pipes.block);
            pass.set_pipeline(block);
            for &(page, first, count) in &d.groups {
                let pg = &self.arena.pages[page];
                pass.set_vertex_buffer(0, pg.vertices.slice(..));
                pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
                if self.multi_draw {
                    pass.multi_draw_indexed_indirect(
                        &self.planar.indirect,
                        first as u64 * 20,
                        count,
                    );
                } else {
                    for k in 0..count {
                        pass.draw_indexed_indirect(&self.planar.indirect, (first + k) as u64 * 20);
                    }
                }
            }
            pass.set_pipeline(&pipes.reflective);
            let mut bound = usize::MAX;
            for key in &d.chunks {
                let Some(c) = self.meshes.get(key) else {
                    continue;
                };
                if c.reflective == 0 {
                    continue;
                }
                if bound != c.slot.page {
                    bound = c.slot.page;
                    let pg = &self.arena.pages[bound];
                    pass.set_vertex_buffer(0, pg.vertices.slice(..));
                    pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
                }
                let first = c.slot.istart as u32 + c.count;
                pass.draw_indexed(first..first + c.reflective, c.slot.vstart as i32, 0..1);
            }
            self.entities.draw_mirror(&mut pass, group);
            pass.set_bind_group(0, group, &[]);
            // (v203) Le ciel après les opaques, là où rien n'a été dessiné (voir
            // `draw_opaque`), avant les translucides qui se mélangent à lui. (v387) Pas dans
            // l'image d'un métal : il est loin.
            if !d.metal {
                pass.set_pipeline(&self.sky_pipeline);
                pass.draw(0..3, 0..1);
            }
            pass.set_pipeline(&pipes.translucent);
            let mut bound = usize::MAX;
            for key in d.chunks.iter().rev() {
                let Some(c) = self.meshes.get(key) else {
                    continue;
                };
                if c.translucent == 0 {
                    continue;
                }
                if bound != c.slot.page {
                    bound = c.slot.page;
                    let pg = &self.arena.pages[bound];
                    pass.set_vertex_buffer(0, pg.vertices.slice(..));
                    pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
                }
                let first = c.slot.istart as u32 + c.count + c.reflective;
                pass.draw_indexed(first..first + c.translucent, c.slot.vstart as i32, 0..1);
            }
        }
    }

    /// (v200) Joueurs et objets reflétés dans l'eau (voir `water_mirror`) : au niveau
    /// `level` vu d'au-dessus, prépare l'image (blocs au-dessus de l'eau dans le champ du
    /// reflet de l'œil et à portée, uniformes vus de lui) et le dit à l'eau dans `g`. `vp` :
    /// vue-projection sans tremblement ; `size` : taille de l'image du monde.
    #[allow(clippy::too_many_arguments)]
    fn prepare_water_mirror(
        &mut self,
        vp: Mat4,
        eye: Vec3,
        size: (u32, u32),
        fog_end: f32,
        level: Option<f32>,
        players: &[PlayerInstance],
        g: &mut Globals,
    ) {
        self.water_mirror.level = None;
        let Some(h) = level else {
            return;
        };
        if eye.y <= h + 0.05
            || self.water_mirror_pipe.try_get().is_none()
            || !self.entities.any_in_water_mirror()
        {
            return;
        }
        let _s = perf::scope("rendu : reflets dans l'eau (préparation)");
        // Image à la taille du monde, faite à la première eau vue.
        if self.water_mirror.size != size {
            self.water_mirror.resize(&self.device, size);
            self.rebuild_world_groups();
        }
        let plane = water_mirror::plane(h);
        let wvp = plane.view_proj(vp);
        let reye = plane.reflect(eye);
        let frustum = frustum_planes(wvp);
        let range = water_mirror::RANGE.min(fog_end);
        // Blocs au-dessus de l'eau, dans le champ du reflet et à portée, par page du tampon
        // et de l'avant vers l'arrière dans chacune (les plus proches cachent les autres).
        let mut list: Vec<(f32, MeshKey)> = self
            .meshes
            .iter()
            .filter_map(|(key, c)| {
                let dx = (c.min.x - eye.x).max(0.0).max(eye.x - c.max.x);
                let dz = (c.min.z - eye.z).max(0.0).max(eye.z - c.max.z);
                let d = (dx * dx + dz * dz).sqrt();
                (c.count > 0 && c.max.y > h && d <= range && aabb_visible(&frustum, c.min, c.max))
                    .then_some((d, *key))
            })
            .collect();
        list.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        list.sort_by_key(|(_, k)| self.meshes[k].slot.page);
        let wm = &mut self.water_mirror;
        wm.cmds.clear();
        wm.groups.clear();
        for (_, key) in &list {
            chunk_commands(
                &self.meshes[key],
                occlusion::ALL,
                reye,
                &mut wm.cmds,
                &mut wm.groups,
            );
        }
        wm.upload(&self.device, &self.queue);
        // (v202) Les joueurs qu'on peut y voir : à portée, pas tout entiers sous l'eau, et
        // leur reflet dans le champ de la caméra (des milliers dans la foule : la plupart
        // sont derrière ou à côté).
        let seen = frustum_planes(vp);
        wm.players.clear();
        wm.players.extend(players.iter().copied().filter(|pl| {
            let f = Vec3::from(pl.feet);
            let (dx, dz) = (f.x - eye.x, f.z - eye.z);
            if dx * dx + dz * dz > range * range || f.y + 2.0 <= h {
                return false;
            }
            let c = Vec3::new(f.x, 2.0 * h - (f.y + 0.9), f.z);
            aabb_visible(&seen, c - Vec3::splat(1.8), c + Vec3::splat(1.8))
        }));
        self.entities
            .prepare_water_players(&self.queue, &wm.players);
        // Uniformes vus du reflet de l'œil : rien sous l'eau, pas de bloc visé, ni miroirs
        // ni reflets à son rythme, ni lumière des torches renvoyée par les miroirs.
        // (v254) Comptées depuis le reflet de l'œil, sa caméra.
        let mut wg = *g;
        wg.view_proj = eye_relative(wvp).to_cols_array_2d();
        wg.cur_view_proj = wg.view_proj;
        wg.prev_view_proj = wg.view_proj;
        wg.cam_pos = [reye.x, reye.y, reye.z, g.cam_pos[3]];
        wg.psm_vp = shifted(Mat4::from_cols_array_2d(&g.psm_vp), eye, reye).to_cols_array_2d();
        wg.clip = water_mirror::clip(h);
        wg.sel_min[3] = 0.0;
        wg.light[3] = 0.0;
        wg.refl_cam[3] = 0.0;
        wg.mirror_count = [0.0; 4];
        self.queue
            .write_buffer(&wm.globals, 0, bytemuck::bytes_of(&wg));
        wm.level = Some(h);
        g.mirror_count[1] = h;
        g.mirror_count[2] = 1.0;
    }

    /// (v200) Dessine l'image des reflets dans l'eau préparée par `prepare_water_mirror` :
    /// la profondeur des blocs, puis les joueurs et les objets.
    fn encode_water_mirror(&self, encoder: &mut wgpu::CommandEncoder) {
        let wm = &self.water_mirror;
        let (Some(_), Some(pipe), Some(group)) = (
            wm.level,
            self.water_mirror_pipe.try_get(),
            wm.group.as_ref(),
        ) else {
            return;
        };
        // (v202) Mesure demandée seulement si la passe a lieu : sans eau en vue, l'ancienne
        // mesure restée dans les requêtes était relue à chaque image (0,91 ms qui ne
        // bougeaient plus dans les bilans).
        let timestamps = self
            .gpu_timer
            .as_ref()
            .and_then(|t| t.pass(gpu_timer::WATER_MIRROR));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("reflets dans l'eau"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &wm.color,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &wm.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0.0),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            timestamp_writes: timestamps,
            occlusion_query_set: None,
        });
        pass.set_bind_group(0, group, &[]);
        pass.set_pipeline(pipe);
        for &(page, first, count) in &wm.groups {
            let pg = &self.arena.pages[page];
            pass.set_vertex_buffer(0, pg.vertices.slice(..));
            pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
            if self.multi_draw {
                pass.multi_draw_indexed_indirect(&wm.indirect, first as u64 * 20, count);
            } else {
                for k in 0..count {
                    pass.draw_indexed_indirect(&wm.indirect, (first + k) as u64 * 20);
                }
            }
        }
        self.entities.draw_water_mirror(&mut pass, group);
    }

    /// Après les opaques (et l'éclairage différé) : écrans vidéo, translucides de l'arrière
    /// vers l'avant, puis (v251) contour du bloc visé.
    fn draw_after<'p>(&'p self, pass: &mut wgpu::RenderPass<'p>, pipes: &ScenePipes<'p>) {
        let Some(heavy) = pipes.heavy else {
            return;
        };
        pass.set_bind_group(0, self.world_group(), &[]);
        self.screen.draw(pass, pipes.taa);
        // Translucides de l'arrière vers l'avant, par-dessus la scène opaque. (v202) Sans
        // le code du raytracing quand il est coupé.
        pass.set_bind_group(0, self.world_group(), &[]);
        pass.set_pipeline(match &heavy.translucent_flat {
            Some(flat) if !self.raytracing => flat,
            _ => &heavy.translucent,
        });
        let mut bound = usize::MAX;
        for &(page, first, count, vstart) in self.translucent_draws.iter().rev() {
            if bound != page {
                bound = page;
                let pg = &self.arena.pages[bound];
                pass.set_vertex_buffer(0, pg.vertices.slice(..));
                pass.set_index_buffer(pg.indices.slice(..), wgpu::IndexFormat::Uint32);
            }
            pass.draw_indexed(first..first + count, vstart, 0..1);
        }
        // (v251) Contour du bloc visé après les translucides : dessiné avant, il était recouvert
        // par les faces du bloc de verre ou de la vitre qu'il entoure (et par l'eau), et on ne
        // voyait pas quel verre on visait. Toujours caché par les blocs opaques devant lui.
        if self.outline {
            pass.set_bind_group(0, self.world_group(), &[]);
            pass.set_pipeline(pipes.outline);
            pass.draw(0..24, 0..1);
        }
    }

    pub fn render(&mut self, p: &FrameParams) -> FrameStats {
        if self.taa.is_some() {
            return self.render_taa(p);
        }
        let frame = match self.window_frame() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                return FrameStats::default();
            }
            Err(e) => {
                log::warn!("image ignorée : {e}");
                return FrameStats::default();
            }
        };
        let view = frame.texture.create_view(&Default::default());

        let proj = Mat4::perspective_infinite_reverse_rh(p.fov_y, self.aspect(), NEAR);
        let view_proj = proj * p.view;
        self.screen.update(&self.queue);
        let (sel_min, sel_max) = selection(p.selected, p.selected_screen);
        self.outline = p.selected.is_some();
        let rg = ray_globals(p.ray_boxes, p.ray_light);
        let sg = shadow_globals(
            p.shadow_boxes,
            &self.lights_pos[..self.light_count.min(MAX_LIGHTS)],
            p.held_light.map(|_| {
                let h = held_light(p).0;
                [h[0], h[1], h[2]]
            }),
        );
        self.prepare_sky(p);
        // (v254) Matrices comptées depuis la caméra (les shaders multiplient `p − caméra`).
        let rel = eye_relative(view_proj).to_cols_array_2d();
        let globals = Globals {
            view_proj: rel,
            inv_view_proj: view_proj.inverse().to_cols_array_2d(),
            cam_pos: [p.eye.x, p.eye.y, p.eye.z, p.time],
            fog: [p.fog_start, p.fog_end, self.aspect(), p.sky_time],
            // (v216) Sous un ciel couvert, la lumière vient de partout : les faces à
            // l'ombre sont presque aussi claires que les autres, les ombres s'effacent.
            sun: [
                p.sun[0],
                p.sun[1],
                p.sun[2],
                0.48 + 0.4 * overcast(&p.weather),
            ],
            sel_min,
            sel_max,
            light: [
                p.daylight.clamp(0.0, 1.0),
                1.25,
                self.light_count as f32,
                self.mirror_count as f32,
            ],
            cur_view_proj: rel,
            prev_view_proj: rel,
            screen: [
                self.config.width as f32,
                self.config.height as f32,
                self.rt_quality.uniforms()[0],
                self.rt_quality.uniforms()[1],
            ],
            held_pos: held_light(p).0,
            held_color: held_light(p).1,
            rt: self.rt_globals(),
            lights_pos: self.lights_pos,
            lights_col: self.lights_col,
            mirror_pos: self.mirror_lights[0],
            mirror_col: self.mirror_lights[1],
            mirror_plane: self.mirror_lights[2],
            refl_vp: self.refl.globals().0,
            refl_cam: self.refl.globals().1,
            ray_info: rg.0,
            ray_inv: rg.1,
            ray_min: rg.2,
            ray_max: rg.3,
            ray_uv: rg.4,
            shadow_info: sg.info,
            shadow_min: sg.min,
            shadow_max: sg.max,
            clip: [0.0; 4],
            mirror_vp: [[[0.0; 4]; 4]; planar::MAX_PLANAR],
            mirror_info: [[0.0; 4]; planar::MAX_PLANAR],
            mirror_count: [0.0; 4],
            torch_swap: self.torch_swap_uniform(),
            shadow_groups: sg.groups,
            shadow_spans: sg.spans,
            psm_vp: [[0.0; 4]; 4],
            psm_info: [0.0; 4],
            shadow_x: sg.rows[0],
            shadow_y: sg.rows[1],
            shadow_z: sg.rows[2],
            detail: [1.0, 0.0, 0.0, 0.0],
            near: [p.eye.x, p.eye.y, p.eye.z, 0.0],
        };
        let mut globals = globals;

        self.overlay
            .prepare(&self.device, &self.queue, p.overlay, p.ui, self.size());
        let hand = self
            .viewmodel
            .prepare_with(&self.queue, p.viewmodel, &self.overlay.models);
        self.viewmodel.prepare_arm(&self.queue, p.arm);
        self.entities
            .prepare(&self.queue, p.entities, p.entities_follow, p.entities_moved);
        self.entities.prepare_players(&self.queue, p.players);
        self.entities
            .prepare_static(&self.device, &self.queue, p.static_entities);
        self.smokes
            .prepare(&self.device, &self.queue, p.smokes, p.eye);
        self.bolts
            .prepare(&self.device, &self.queue, p.bolts, p.hand_bolts, &self.overlay.bolts);
        let fog = self.sky.globals().fog;
        self.rain
            .prepare(&self.queue, &p.rain, [fog[0], fog[1], fog[2]]);
        self.flames.prepare(&self.queue, p.flames, p.eye);
        self.blasts.prepare(&self.queue, p.blasts, p.eye);
        self.decals
            .prepare(&self.queue, p.decals.0, p.decals.1, p.decals.2);
        let mut stats = self.cull(view_proj, p.eye, p.fog_end);
        // (v254) La vue-projection de la dernière image des reflets, comptée depuis la caméra.
        globals.refl_vp = relative_to(
            Mat4::from_cols_array_2d(&globals.refl_vp),
            Vec3::new(globals.refl_cam[0], globals.refl_cam[1], globals.refl_cam[2]),
            p.eye,
        )
        .to_cols_array_2d();
        // (v217) Carte d'ombre du soleil des joueurs (lue aussi dans les miroirs).
        let sun_map = self.prepare_sun_map(p, &mut globals);
        // (v190) Miroirs redessinés (voir `planar`), puis les uniformes de l'image.
        self.entities
            .prepare_mirror(&self.queue, p.mirror_self, p.mirror_held);
        self.prepare_mirrors(view_proj, p.eye, self.size(), p.fog_end, &mut globals);
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));

        let mut encoder = self.device.create_command_encoder(&Default::default());
        // (v216) Quelques rangées de la carte des nuages (voir `sky`).
        self.sky.encode(&mut encoder, self.gpu_timer.as_ref());
        if sun_map {
            self.encode_sun_map(&mut encoder);
        }
        self.encode_mirrors(&mut encoder);
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("monde"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            self.draw_scene(
                &mut pass,
                ScenePipes {
                    sky: &self.sky_pipeline,
                    outline: &self.outline_pipeline,
                    heavy: Some(self.plain_pipes()),
                    taa: false,
                },
                &mut stats,
            );
            // (v249) Les traces sur les blocs, avant ce qui flotte devant elles.
            self.decals.draw(&mut pass, self.world_group(), None);
            self.smokes.draw(&mut pass, self.world_group(), false);
            self.flames.draw(&mut pass, self.world_group(), None);
            self.blasts.draw(&mut pass, self.world_group(), None);
            self.rain.draw(&mut pass, self.world_group(), None);
            self.bolts.draw(&mut pass, self.world_group());
        }
        // Main + objet tenu (profondeur à part), puis l'interface.
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("main et interface"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            draw_hud(
                &mut pass,
                &self.viewmodel,
                &self.overlay,
                self.world_group(),
                hand,
                None,
                None,
                Some(&self.bolts),
            );
        }
        self.capture
            .encode(&self.device, &mut encoder, &frame.texture);
        self.marker(Marker::SimulationEnd);
        self.marker(Marker::RenderSubmitStart);
        let sent = self.queue.submit([encoder.finish()]);
        self.note_submit(sent);
        self.marker(Marker::RenderSubmitEnd);
        self.marker(Marker::PresentStart);
        frame.present();
        self.marker(Marker::PresentEnd);
        stats
    }
}

impl Renderer {
    /// Image avec anticrénelage temporel : scène hors écran (couleur + mouvement +
    /// profondeur) avec décalage sous-pixel, résolution TAA, copie à l'écran + interface.
    fn render_taa(&mut self, p: &FrameParams) -> FrameStats {
        let prep = perf::scope("rendu : préparation");
        let size = self.size();
        let Some(mut taa) = self.taa.take() else {
            return FrameStats::default();
        };
        // (v506) L'échelle du joueur, ou plus si la partie graphique intégrée en a les moyens.
        let scale = self.sharpness.scale(self.base_scale());
        taa.prepare(&self.device, size, scale);
        if self.sharpness.on {
            perf::gauge("échelle de rendu (netteté, %)", scale * 100.0);
        }
        // Taille du monde dessiné (plus petite que l'écran si l'échelle de rendu < 100 %).
        let world_size = taa.targets.as_ref().map_or(size, |t| t.internal);
        // (v362) Au journal : la taille de l'image du monde. Les passes par pixel (lumières,
        // rayons, TAA, affichage) coûtent en proportion : sans elle, deux parties dans des
        // fenêtres de tailles différentes ne se comparent pas.
        perf::gauge(
            "milliers de pixels dessinés",
            world_size.0 as f32 * world_size.1 as f32 / 1000.0,
        );
        if self.refl.size != world_size {
            let rate = self.refl.rate;
            self.refl = reflections::Reflections::new(&self.device, world_size);
            self.refl.rate = rate;
            self.rebuild_world_groups();
        }

        let proj = Mat4::perspective_infinite_reverse_rh(p.fov_y, self.aspect(), NEAR);
        let view_proj = proj * p.view;
        self.screen.update(&self.queue);
        let (jx, jy) = taa.jitter();
        let shift = Mat4::from_translation(Vec3::new(
            2.0 * jx / world_size.0 as f32,
            -2.0 * jy / world_size.1 as f32,
            0.0,
        ));
        let jittered = shift * view_proj;
        let prev = taa.prev_view_proj.unwrap_or(view_proj);
        let still = taa
            .prev_view_proj
            .is_some_and(|m| m.abs_diff_eq(view_proj, 1e-6));
        taa.still_frames = if still {
            taa.still_frames.saturating_add(1)
        } else {
            0
        };
        // (v268) Ce que la caméra a parcouru et tourné depuis l'image d'avant : marge de la
        // comparaison des profondeurs de l'anticrénelage (l'image d'avant n'est reprise que là où
        // elle montrait la même surface, voir `conf` dans taa.wgsl).
        (taa.cam_step, taa.cam_turn) = match (taa.prev_view_proj, taa.prev_eye) {
            (Some(m), Some(e)) if !still => camera_motion(m, e, view_proj, p.eye),
            _ => (0.0, 0.0),
        };
        // Chunk chargé ou bloc modifié, lumière réglée : quelques images « en mouvement » (pas
        // de fantômes). (v374) Là où c'est à l'écran seulement (`taa::TILES`) : avant, tout
        // l'écran, où que ce soit dans le monde, et la moyenne de toute l'image repartait de
        // zéro (« le monde entier peut vibrer légèrement »).
        // (v374) Essais : MINELIB_REMAILLE=<x>,<y>,<z>,<demi-côté>,<n>[,tout] : toutes les
        // <n> images, comme si un chunk était remaillé dans cette boîte du monde (« tout » :
        // comme jusqu'à la v373, l'écran entier), pour mesurer ce que la caméra immobile en voit.
        static FAKE: std::sync::OnceLock<Option<(Vec3, f32, u32, bool)>> =
            std::sync::OnceLock::new();
        static FAKE_FRAME: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
        let fake = FAKE.get_or_init(|| {
            let v = std::env::var("MINELIB_REMAILLE").ok()?;
            let mut it = v.split(',');
            let mut n = || it.next()?.trim().parse::<f32>().ok();
            let (c, half, every) = (Vec3::new(n()?, n()?, n()?), n()?, n()?);
            Some((c, half, (every as u32).max(1), it.next().is_some()))
        });
        if let Some((c, half, every, all)) = *fake {
            let f = FAKE_FRAME.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            if f.is_multiple_of(every) {
                if all {
                    self.changed_all = true;
                } else {
                    self.scene_changed_in(c - Vec3::splat(half), c + Vec3::splat(half));
                }
            }
        }
        if std::mem::take(&mut self.changed_all) {
            self.changed_boxes.clear();
            taa.mark_all();
        }
        for (min, max) in self.changed_boxes.drain(..) {
            if let Some(rect) = screen_rect(view_proj, min, max) {
                taa.mark(rect);
            }
        }
        let mesh_marked = taa.marked;
        let (sel_min, sel_max) = selection(p.selected, p.selected_screen);
        self.outline = p.selected.is_some();
        let rg = ray_globals(p.ray_boxes, p.ray_light);
        let sg = shadow_globals(
            p.shadow_boxes,
            &self.lights_pos[..self.light_count.min(MAX_LIGHTS)],
            p.held_light.map(|_| {
                let h = held_light(p).0;
                [h[0], h[1], h[2]]
            }),
        );
        self.prepare_sky(p);
        // (v254) Matrices comptées depuis la caméra (les shaders multiplient `p − caméra`) ;
        // celle de l'image d'avant, depuis la caméra d'aujourd'hui.
        let prev_rel = relative_to(prev, taa.prev_eye.unwrap_or(p.eye), p.eye);
        let globals = Globals {
            view_proj: eye_relative(jittered).to_cols_array_2d(),
            inv_view_proj: jittered.inverse().to_cols_array_2d(),
            cam_pos: [p.eye.x, p.eye.y, p.eye.z, p.time],
            fog: [p.fog_start, p.fog_end, self.aspect(), p.sky_time],
            // (v216) Sous un ciel couvert, la lumière vient de partout : les faces à
            // l'ombre sont presque aussi claires que les autres, les ombres s'effacent.
            sun: [
                p.sun[0],
                p.sun[1],
                p.sun[2],
                0.48 + 0.4 * overcast(&p.weather),
            ],
            sel_min,
            sel_max,
            light: [
                p.daylight.clamp(0.0, 1.0),
                1.25,
                self.light_count as f32,
                self.mirror_count as f32,
            ],
            cur_view_proj: eye_relative(view_proj).to_cols_array_2d(),
            prev_view_proj: prev_rel.to_cols_array_2d(),
            screen: [
                world_size.0 as f32,
                world_size.1 as f32,
                self.rt_quality.uniforms()[0],
                self.rt_quality.uniforms()[1],
            ],
            held_pos: held_light(p).0,
            held_color: held_light(p).1,
            rt: self.rt_globals(),
            lights_pos: self.lights_pos,
            lights_col: self.lights_col,
            mirror_pos: self.mirror_lights[0],
            mirror_col: self.mirror_lights[1],
            mirror_plane: self.mirror_lights[2],
            refl_vp: self.refl.globals().0,
            refl_cam: self.refl.globals().1,
            ray_info: rg.0,
            ray_inv: rg.1,
            ray_min: rg.2,
            ray_max: rg.3,
            ray_uv: rg.4,
            shadow_info: sg.info,
            shadow_min: sg.min,
            shadow_max: sg.max,
            clip: [0.0; 4],
            mirror_vp: [[[0.0; 4]; 4]; planar::MAX_PLANAR],
            mirror_info: [[0.0; 4]; planar::MAX_PLANAR],
            mirror_count: [0.0; 4],
            torch_swap: self.torch_swap_uniform(),
            shadow_groups: sg.groups,
            shadow_spans: sg.spans,
            psm_vp: [[0.0; 4]; 4],
            psm_info: [0.0; 4],
            shadow_x: sg.rows[0],
            shadow_y: sg.rows[1],
            shadow_z: sg.rows[2],
            // (v506) L'image du monde plus petite que l'écran : ses textures au niveau de détail
            // de l'écran.
            detail: [world_size.0 as f32 / size.0.max(1) as f32, 0.0, 0.0, 0.0],
            near: [p.eye.x, p.eye.y, p.eye.z, 0.0],
        };
        self.overlay
            .prepare(&self.device, &self.queue, p.overlay, p.ui, size);
        let hand = self
            .viewmodel
            .prepare_with(&self.queue, p.viewmodel, &self.overlay.models);
        self.viewmodel.prepare_arm(&self.queue, p.arm);
        self.entities
            .prepare(&self.queue, p.entities, p.entities_follow, p.entities_moved);
        self.entities.prepare_players(&self.queue, p.players);
        self.entities
            .prepare_static(&self.device, &self.queue, p.static_entities);
        self.smokes
            .prepare(&self.device, &self.queue, p.smokes, p.eye);
        self.bolts
            .prepare(&self.device, &self.queue, p.bolts, p.hand_bolts, &self.overlay.bolts);
        let fog = self.sky.globals().fog;
        self.rain
            .prepare(&self.queue, &p.rain, [fog[0], fog[1], fog[2]]);
        self.flames.prepare(&self.queue, p.flames, p.eye);
        self.blasts.prepare(&self.queue, p.blasts, p.eye);
        self.decals
            .prepare(&self.queue, p.decals.0, p.decals.1, p.decals.2);
        let mut stats = {
            let _c = perf::scope("rendu : tri des chunks");
            self.cull(view_proj, p.eye, p.fog_end)
        };
        {
            let _l = perf::scope("rendu : lumières dynamiques");
            self.prepare_dyn(view_proj, p);
        }
        // Lumière déplacée ou réglée, carte d'ombre recalculée : l'image change alors que la
        // caméra ne bouge pas. Sans cela, l'anticrénelage garde l'ancienne image (caméra
        // immobile : moyenne jusqu'à 1/64, historique accepté tant que la géométrie ne
        // change pas) et la lumière semble ne pas suivre.
        // (v374) Autour des lumières dont la carte d'ombre est refaite à cette image (les
        // lumières déplacées ou réglées : `set_dyn_lights`).
        for (min, max) in self.dyn_gpu.baked_boxes() {
            if let Some(rect) = screen_rect(view_proj, min, max) {
                taa.mark(rect);
            }
        }
        // (v305) Essais : MINELIB_TAA_JOURNAL=1 : pourquoi l'anticrénelage reprend (ou non)
        // l'image d'avant, image par image.
        static TAA_LOG: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *TAA_LOG.get_or_init(|| std::env::var_os("MINELIB_TAA_JOURNAL").is_some()) {
            log::info!(
                "TAA : immobile {} ({} images), pas {:.5}, tour {:.5}, cases de l'écran où la scène a changé {} sur {} (dont maillages et lumières réglées {}, cartes d'ombre refaites {})",
                still,
                taa.still_frames,
                taa.cam_step,
                taa.cam_turn,
                taa.marked,
                taa::TILES.0 * taa::TILES.1,
                mesh_marked,
                self.dyn_gpu.stats.baked
            );
        }
        // Reflets : recalculés à leur rythme, seulement s'il y a des surfaces qui reflètent
        // à l'écran (raytracing activé).
        self.refl.tick();
        // (v479) Repérés par `cull` (`reflect_draws`), sans chercher chaque chunk de la liste.
        let has_reflective = !self.reflect_draws.is_empty();
        // Reflets synchronisés (par défaut) : calculés à chaque image sur les surfaces mêmes
        // (`refl_cam.w` reste à 0, le shader lance les rayons directement).
        let do_refl = self.async_reflections
            && self.raytracing
            && has_reflective
            && self.reflect_pipeline.try_get().is_some()
            && self.refl.due();
        let mut globals = globals;
        if do_refl {
            self.refl.ran(jittered.to_cols_array_2d(), p.eye.to_array());
            let (vp, cam) = self.refl.globals();
            globals.refl_vp = vp;
            globals.refl_cam = cam;
        }
        // (v254) La vue-projection de la dernière image des reflets (prise de sa caméra),
        // comptée depuis la caméra d'aujourd'hui.
        globals.refl_vp = relative_to(
            Mat4::from_cols_array_2d(&globals.refl_vp),
            Vec3::new(globals.refl_cam[0], globals.refl_cam[1], globals.refl_cam[2]),
            p.eye,
        )
        .to_cols_array_2d();
        // (v217) Carte d'ombre du soleil des joueurs (lue aussi dans les miroirs).
        let sun_map = self.prepare_sun_map(p, &mut globals);
        // (v190) Miroirs redessinés (voir `planar`).
        self.entities
            .prepare_mirror(&self.queue, p.mirror_self, p.mirror_held);
        self.prepare_mirrors(view_proj, p.eye, world_size, p.fog_end, &mut globals);
        self.prepare_water_mirror(
            view_proj,
            p.eye,
            world_size,
            p.fog_end,
            p.water_mirror,
            p.players,
            &mut globals,
        );
        self.queue
            .write_buffer(&self.globals, 0, bytemuck::bytes_of(&globals));
        drop(prep);

        // Image de la fenêtre : (v204) déjà prise à la fin de l'image d'avant, avant la
        // lecture des entrées (`next_frame`) ; demandée ici seulement s'il n'y en a pas.
        let acquire = perf::scope(WAIT_WINDOW);
        let waited = std::time::Instant::now();
        let frame = match self.window_frame() {
            Ok(f) => f,
            Err(wgpu::SurfaceError::Outdated | wgpu::SurfaceError::Lost) => {
                self.surface.configure(&self.device, &self.config);
                self.taa = Some(taa);
                return FrameStats::default();
            }
            Err(e) => {
                log::warn!("image ignorée : {e}");
                self.taa = Some(taa);
                return FrameStats::default();
            }
        };
        drop(acquire);
        self.note_stall("l'attente de l'image de la fenêtre", waited);
        let encode = perf::scope("rendu : commandes");
        let view = frame.texture.create_view(&Default::default());
        if let Some(t) = &mut self.gpu_timer {
            t.begin();
        }
        let mut encoder = self.device.create_command_encoder(&Default::default());
        if let Some(t) = &self.gpu_timer {
            t.frame_start(&mut encoder);
        }
        // (v216) Quelques rangées de la carte des nuages (voir `sky`).
        self.sky.encode(&mut encoder, self.gpu_timer.as_ref());
        if sun_map {
            self.encode_sun_map(&mut encoder);
        }
        // Cartes d'ombre des lumières dynamiques (seulement celles qui ont changé).
        if let Some(l) = self.lit_pipes().filter(|_| self.dyn_gpu.bake_pending()) {
            self.dyn_gpu.encode_bake(
                &mut encoder,
                &l.bake,
                &l.bake_merge,
                &l.tint,
                self.gpu_timer.as_ref(),
            );
        }
        // (v220) Atlas des ombres des joueurs : effacé, puis les joueurs à portée de chaque
        // lumière, dans ses cases (et seulement effacé quand il n'y a plus personne).
        if !self.dyn_gpu.ent_jobs.is_empty() || self.dyn_gpu.ent_dirty {
            if let Some((atlas, _)) = self.dyn_gpu.ent_target() {
                let draw = !self.dyn_gpu.ent_jobs.is_empty();
                self.entities
                    .draw_light_casters(&mut encoder, atlas, draw, self.gpu_timer.as_ref());
            }
            self.dyn_gpu.ent_dirty = !self.dyn_gpu.ent_jobs.is_empty();
        }
        if do_refl {
            // Écrit l'image `latest` (déjà avancée par `ran`) en lisant l'autre.
            let write = self.refl.latest;
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("reflets (raytracing)"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.refl.views[write],
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.refl.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self.gpu_timer.as_ref().and_then(|t| t.pass(gpu_timer::REFLECT)),
                occlusion_query_set: None,
            });
            pass.set_bind_group(0, &self.bind_groups[1 - write], &[]);
            // (v190) Une seule fois (les mêmes faces étaient dessinées une deuxième fois,
            // pour rien : refusées par le test de profondeur).
            if let Some(p) = self.reflect_pipeline.try_get() {
                pass.set_pipeline(p);
                self.draw_reflective(&mut pass);
            }
        }
        // (v190) Images des miroirs, avant la scène qui les lit.
        self.encode_mirrors(&mut encoder);
        self.encode_water_mirror(&mut encoder);
        // Lumières de l'éditeur : actives cette image, leurs pipelines prêts, et au moins
        // une case de l'écran éclairée (sinon leurs passes n'ont rien à faire).
        let lights_on =
            self.dyn_gpu.active() && self.lit_pipes().is_some() && self.dyn_gpu.lit_rects() > 0;
        if let Some(t) = &taa.targets {
            // 1. Opaques : couleur, mouvement, et albédo et surface pour l'éclairage différé.
            let color = |view, load| {
                Some(wgpu::RenderPassColorAttachment {
                    view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Store,
                    },
                })
            };
            let clear = wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT);
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("monde (TAA)"),
                    color_attachments: &[
                        color(&t.color_view, wgpu::LoadOp::Clear(wgpu::Color::BLACK)),
                        color(&t.motion_view, clear),
                        color(&t.gbuf_views[0], clear),
                        color(&t.gbuf_views[1], clear),
                    ],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &t.depth_views[taa.depth_index()],
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    timestamp_writes: self
                        .gpu_timer
                        .as_ref()
                        .and_then(|t| t.pass(gpu_timer::SCENE)),
                    occlusion_query_set: None,
                });
                self.draw_opaque(
                    &mut pass,
                    &ScenePipes {
                        sky: &taa.sky,
                        outline: &taa.outline,
                        heavy: taa.heavy.try_get(),
                        taa: true,
                    },
                    &mut stats,
                );
            }
            // 2. Lumières de l'éditeur ajoutées une fois par pixel visible.
            if lights_on {
                if let Some(l) = self
                    .lit
                    .as_ref()
                    .and_then(|l| l.try_get())
                    .and_then(|r| r.as_ref().ok())
                {
                    let wg = self.world_group().clone();
                    let timer = self.gpu_timer.as_ref();
                    self.dyn_gpu.encode_deferred(
                        &self.device,
                        &mut encoder,
                        &wg,
                        &t.depth_views,
                        taa.depth_index(),
                        &t.gbuf_views,
                        t.generation,
                        t.internal,
                        &t.color_view,
                        &t.motion_view,
                        &l.deferred,
                        timer,
                    );
                }
            }
            // 3. Contour, écrans vidéo, translucides, fumigènes. (v199) Les translucides
            // laissent leur face : les lumières y sont ajoutées après (4.), comme sur l'opaque.
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("translucides (TAA)"),
                color_attachments: &[
                    color(&t.color_view, wgpu::LoadOp::Load),
                    color(&t.motion_view, wgpu::LoadOp::Load),
                    // (Rien ne la lit sans lumières : pas la peine de l'effacer.)
                    color(
                        &t.water_view,
                        if lights_on { clear } else { wgpu::LoadOp::Load },
                    ),
                ],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth_views[taa.depth_index()],
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self
                    .gpu_timer
                    .as_ref()
                    .and_then(|t| t.pass(gpu_timer::AFTER)),
                occlusion_query_set: None,
            });
            self.draw_after(
                &mut pass,
                &ScenePipes {
                    sky: &taa.sky,
                    outline: &taa.outline,
                    heavy: taa.heavy.try_get(),
                    taa: true,
                },
            );
            self.smokes.draw(&mut pass, self.world_group(), true);
            drop(pass);
            // 4. (v199) Lumières de l'éditeur sur l'eau, le verre et la glace : la face que
            // chaque pixel a gardée, éclairée une seule fois. (v448) Seulement si une lumière
            // porte jusqu'à un chunk qui a des faces translucides : sinon aucune face n'en
            // reçoit rien (mêmes pixels), et la passe coûtait quand même (0,14 ms sur 3,07 au
            // journal de Viendax du 5 décembre, sa lumière vue de près, sans eau ni verre).
            if lights_on && self.dyn_gpu.reaches_any(&self.translucent_boxes) {
                if let Some(l) = self
                    .lit
                    .as_ref()
                    .and_then(|l| l.try_get())
                    .and_then(|r| r.as_ref().ok())
                {
                    let wg = self.world_group().clone();
                    self.dyn_gpu.encode_water(
                        &self.device,
                        &mut encoder,
                        &wg,
                        &t.water_view,
                        t.generation,
                        &t.color_view,
                        &l.deferred,
                        self.gpu_timer.as_ref(),
                    );
                }
            }
        }
        // Lumière volumétrique des lumières dynamiques, ajoutée à l'image du monde.
        let vl = self
            .lit
            .as_ref()
            .and_then(|l| l.try_get())
            .and_then(|r| r.as_ref().ok())
            .map(|l| &l.vl);
        if let (Some(t), Some(vl)) = (&taa.targets, vl) {
            if self.dyn_gpu.volumetric_active() && lights_on {
                let wg = self.world_group().clone();
                let timer = self.gpu_timer.as_ref();
                self.dyn_gpu.encode_volumetric(
                    &self.device,
                    &self.queue,
                    &mut encoder,
                    &wg,
                    &t.depth_views,
                    taa.depth_index(),
                    t.generation,
                    t.internal,
                    &t.color_view,
                    vl,
                    timer,
                );
            }
        }
        // (v268) « Le bloc vibre » : les boules de lumière, ajoutées à l'image du monde avant
        // l'anticrénelage, cachées par sa profondeur (même décalage sous-pixel) : le bord d'un
        // bloc devant elles est lissé et immobile comme les autres (voir `vs_ball`, bolt.wgsl).
        if let Some(t) = taa.targets.as_ref().filter(|_| self.bolts.any_balls()) {
            let keep = wgpu::Operations {
                load: wgpu::LoadOp::Load,
                store: wgpu::StoreOp::Store,
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("boules de lumière"),
                // (v371) L'image du monde seule (de la v305 à la v370 : aussi celle du
                // mouvement, voir `vs_ball`).
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.color_view,
                    resolve_target: None,
                    ops: keep,
                })],
                // Profondeur en lecture seule : celle du monde, relue ensuite par le TAA.
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &t.depth_views[taa.depth_index()],
                    depth_ops: None,
                    stencil_ops: None,
                }),
                timestamp_writes: self.gpu_timer.as_ref().and_then(|t| t.pass(gpu_timer::BALLS)),
                occlusion_query_set: None,
            });
            self.bolts.draw_balls(&mut pass, self.world_group());
        }
        // (v203) Profondeur de cette image, lue avant `resolve` qui passe à l'image suivante
        // (après, c'était celle de l'image d'avant : une image de retard sous l'eau).
        let scene_depth = taa.depth_index();
        taa.resolve(
            &self.queue,
            &mut encoder,
            self.gpu_timer.as_ref().and_then(|t| t.pass(gpu_timer::TAA)),
        );
        // (v194) Sous l'eau : la profondeur du monde de cette image donne la distance.
        if let Some(t) = &taa.targets {
            self.underwater.prepare(
                &self.device,
                &self.queue,
                view_proj,
                p.eye,
                p.water_level,
                p.daylight,
                &t.depth_views[scene_depth],
                (self.config.width, self.config.height),
            );
        }
        // (v216) Pluie et éclairs : après l'anticrénelage, sur l'image finale (nets dès la
        // première image, sans traînée) ; la profondeur du monde dit ce qui les cache.
        let after =
            self.rain.any()
                || self.bolts.any()
                || self.flames.any()
                || self.blasts.any()
                || self.decals.any();
        self.scene_depth.prepare(
            &self.device,
            taa.targets
                .as_ref()
                .filter(|_| after)
                .map(|t| &t.depth_views[scene_depth]),
        );
        // (v506) Les télés à la taille de l'écran, si le monde est dessiné plus petit.
        self.screen.prepare_native(
            &self.device,
            &self.queue,
            &self.globals,
            taa.targets.as_ref(),
            scene_depth,
            eye_relative(view_proj),
            p.eye,
        );
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("écran (TAA)"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth,
                    // (v203) Profondeur de la main seulement : effacée à chaque usage, rien ne
                    // la relit après cette passe, pas la peine de la garder en mémoire.
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(0.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: self
                    .gpu_timer
                    .as_ref()
                    .and_then(|t| t.pass(gpu_timer::PRESENT)),
                occlusion_query_set: None,
            });
            taa.present(&mut pass);
            // (v506) Juste après la copie de l'image agrandie : la télé nette, sous la pluie, le
            // feu et l'interface.
            self.screen.draw_native(&mut pass);
            if let Some(depth) = self.scene_depth.group() {
                // (v249) Les traces sur les blocs d'abord : le feu, la pluie et les éclairs
                // passent devant.
                self.decals.draw(&mut pass, self.world_group(), Some(depth));
                self.flames.draw(&mut pass, self.world_group(), Some(depth));
                self.blasts.draw(&mut pass, self.world_group(), Some(depth));
                self.rain.draw(&mut pass, self.world_group(), Some(depth));
                self.bolts.draw_post(&mut pass, self.world_group(), depth);
            }
            // Bras avec les lumières dynamiques dès qu'il y en a et que leurs shaders sont
            // prêts (sinon comme sans lumières).
            let arm_lit = if self.dyn_gpu.active() {
                self.lit_pipes().map(|l| &l.arm)
            } else {
                None
            };
            draw_hud(
                &mut pass,
                &self.viewmodel,
                &self.overlay,
                self.world_group(),
                hand,
                arm_lit,
                Some(&self.underwater),
                Some(&self.bolts),
            );
        }
        if let Some(t) = &self.gpu_timer {
            t.resolve(&mut encoder);
        }
        drop(encode);
        self.capture
            .encode(&self.device, &mut encoder, &frame.texture);
        self.marker(Marker::SimulationEnd);
        self.marker(Marker::RenderSubmitStart);
        {
            let _s = perf::scope("rendu : envoi au GPU");
            let sent = self.queue.submit([encoder.finish()]);
            // (v439) Pour la trace : l'instant de l'envoi.
            if let Some(t) = &mut self.gpu_timer {
                t.note_submitted();
            }
            self.note_submit(sent);
        }
        self.marker(Marker::RenderSubmitEnd);
        self.marker(Marker::PresentStart);
        let presented = std::time::Instant::now();
        {
            let _s = perf::scope("rendu : présentation");
            frame.present();
        }
        self.note_stall("la présentation de l'image", presented);
        self.marker(Marker::PresentEnd);
        self.note_present_mode();
        // (v526) L'échelle qui sert (réduite quand l'appareil chauffe), pour la netteté.
        let base = self.base_scale();
        if let Some(t) = &mut self.gpu_timer {
            // (v316) Toutes les images relues, pas seulement la dernière (`after_submit`).
            for g in t.after_submit(&self.device).into_iter().flatten() {
                if self.raytracing {
                    self.rt_quality.update(g.scene);
                    // (Au journal : la portée des reflets dit à quel point la qualité a
                    // dû baisser pour tenir les images par seconde.)
                    perf::gauge("reflets : portée (blocs)", self.rt_quality.uniforms()[1]);
                } else {
                    self.rt_quality = rt::RtQuality::default();
                }
                // (v202) Avec les lumières sur l'eau : la demi-résolution vaut pour les deux, et
                // c'est sur l'eau, vue de près, qu'elle gagne le plus.
                if g.lights > 0.0 {
                    self.dyn_gpu
                        .note_light_gpu(g.lights + g.lights_half + g.water);
                }
                // (v472) La réserve de la carte pour lisser les rayons (`lissage.rs`) ; au bilan
                // de 10 s, leur niveau quand il y en a à l'écran.
                if let Some(line) = self.lissage.measure(&g) {
                    log::info!("{line}");
                }
                // (v506) La netteté sur la partie graphique intégrée : le temps de la carte pour
                // toute l'image.
                if let Some(line) = self.sharpness.measure(gpu_frame_ms(&g), base) {
                    log::info!("{line}");
                }
                if g.volumetric > 0.0 {
                    perf::gauge("rayons : niveau de lissage", self.lissage.level() as f32);
                }
                // (v496) Et le cran d'économie des lumières, quand il y en a à l'écran.
                if g.lights + g.lights_half + g.water > 0.0 {
                    perf::gauge("lumières : cran d'économie", self.lissage.eco() as f32);
                }
                perf::gpu(g);
            }
            if let Some(line) = self.lissage.summary() {
                log::info!("{line}");
            }
            // (v321) Place de l'image suivante réservée dès maintenant, avec un horodatage
            // juste après cette présentation (`GpuTimer::open`).
            t.open(&self.device, &self.queue);
        }

        taa.prev_view_proj = Some(view_proj);
        taa.prev_eye = Some(p.eye);
        self.taa = Some(taa);
        stats
    }
}

/// Morceaux non vides des opaques d'un maillage (par direction puis par tranche).
fn opaque_ranges(mesh: &MeshData) -> Vec<(u8, u8, u32, u32)> {
    let total = mesh.indices.len() as u32;
    let sectioned = mesh.section_counts.iter().flatten().sum::<u32>() == total;
    if !sectioned {
        return if total > 0 {
            vec![(6, 255, 0, total)]
        } else {
            Vec::new()
        };
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (k, secs) in mesh.section_counts.iter().enumerate() {
        for (sec, &n) in secs.iter().enumerate() {
            if n > 0 {
                out.push((k as u8, sec as u8, start, n));
            }
            start += n;
        }
    }
    out
}

/// Main et objet tenu, puis l'interface 2D avec ses objets 3D (torches animées) dessinés
/// à leur place dans l'ordre.
#[allow(clippy::too_many_arguments)]
fn draw_hud<'a>(
    pass: &mut wgpu::RenderPass<'a>,
    vm: &'a viewmodel::ViewModel,
    overlay: &'a overlay::OverlayRenderer,
    group: &'a wgpu::BindGroup,
    hand: u32,
    arm_lit: Option<&'a wgpu::RenderPipeline>,
    water: Option<&'a underwater::Underwater>,
    bolts: Option<&'a bolts::Bolts>,
) {
    vm.draw_arm(pass, group, arm_lit);
    vm.draw_range(pass, group, 0..hand);
    // (v216) L'éclair tenu en main. (v237) Le bras cache ce qui passe derrière lui.
    if let Some(b) = bolts {
        b.draw_hand(pass, group);
    }
    // (v194) Sous la ligne de l'eau : le monde, la main et le bras bleutés, pas l'interface.
    if let Some(w) = water {
        w.draw(pass);
    }
    // L'interface, avec à leur tour ses objets en 3D et (v217) ses éclairs.
    let mut done = 0;
    let (mut m, mut e) = (0, 0);
    loop {
        let model = overlay.splits.get(m);
        let bolt = overlay.bolt_splits.get(e).filter(|_| bolts.is_some());
        match (model, bolt) {
            (Some((mark, range)), b) if b.is_none_or(|b| *mark <= b.0) => {
                overlay.draw_range(pass, done..*mark);
                vm.draw_range(pass, group, hand + range.start..hand + range.end);
                done = *mark;
                m += 1;
            }
            (_, Some((mark, range))) => {
                overlay.draw_range(pass, done..*mark);
                if let Some(b) = bolts {
                    b.draw_ui(pass, group, range.clone());
                }
                done = *mark;
                e += 1;
            }
            _ => break,
        }
    }
    overlay.draw_range(pass, done..u32::MAX);
}

/// (v216) Ciel couvert (0 beau temps … 1 couvert), comme le voit le rendu du ciel.
fn overcast(w: &sky::SkyWeather) -> f32 {
    let t = ((w.cover - 0.55) / 0.4).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Lumière de la torche tenue : un peu devant et à droite des yeux.
fn held_light(p: &FrameParams) -> ([f32; 4], [f32; 4]) {
    match p.held_light {
        Some((rgb, radius)) => {
            let fwd = (p.view.inverse().transform_vector3(-Vec3::Z)).normalize_or_zero();
            let pos = p
                .held_light_pos
                .unwrap_or(p.player_eye + fwd * 0.4 - Vec3::Y * 0.2);
            // sRGB → linéaire, même échelle que les torches posées.
            let c = rgb.map(|v| (v as f32 / 255.0).powf(2.2) * 1.25);
            ([pos.x, pos.y, pos.z, radius], [c[0], c[1], c[2], 0.0])
        }
        None => ([0.0; 4], [0.0; 4]),
    }
}

/// Boîte du bloc visé pour les uniformes (w = 1 si un bloc est visé).
/// Les uniformes du contour visé : `sel_min.w` 1 s'il y en a un ; (v480) `sel_max.w` 1 si c'est
/// celui d'un écran vidéo (`screen`).
fn selection(sel: Option<([f32; 3], [f32; 3])>, screen: bool) -> ([f32; 4], [f32; 4]) {
    match sel {
        Some((a, b)) => (
            [a[0], a[1], a[2], 1.0],
            [b[0], b[1], b[2], if screen { 1.0 } else { 0.0 }],
        ),
        None => ([0.0; 4], [0.0; 4]),
    }
}

/// (v217) Couleur moyenne de chaque image de bloc (linéaire), pesée par l'opacité.
fn layer_means(tex: &textures::BlockTextures) -> Vec<[f32; 3]> {
    tex.layers
        .iter()
        .map(|img| {
            let (mut sum, mut weight) = ([0.0f32; 3], 0.0f32);
            for px in img.data.chunks_exact(4) {
                let a = px[3] as f32 / 255.0;
                for c in 0..3 {
                    sum[c] += (px[c] as f32 / 255.0).powf(2.2) * a;
                }
                weight += a;
            }
            if weight > 0.0 {
                sum.map(|v| v / weight)
            } else {
                [0.1, 0.1, 0.1]
            }
        })
        .collect()
}

/// Groupe de liaison du monde : uniformes + tableau de textures des blocs (avec mipmaps).
/// Tableau de textures des blocs (avec mipmaps) envoyé au GPU.
fn upload_block_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    tex: &textures::BlockTextures,
) -> wgpu::TextureView {
    let mips = tex.size.trailing_zeros() + 1;
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("blocs"),
        size: wgpu::Extent3d {
            width: tex.size,
            height: tex.size,
            depth_or_array_layers: tex.layers.len() as u32,
        },
        mip_level_count: mips,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8UnormSrgb,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    for (layer, img) in tex.layers.iter().enumerate() {
        let mut level = img.clone();
        for mip in 0..mips {
            queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &texture,
                    mip_level: mip,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: layer as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                &level.data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(level.width * 4),
                    rows_per_image: Some(level.height),
                },
                wgpu::Extent3d {
                    width: level.width,
                    height: level.height,
                    depth_or_array_layers: 1,
                },
            );
            level = textures::downsample(&level);
        }
    }
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// Les deux groupes de liaison du monde (un par image de reflets lue).
#[allow(clippy::too_many_arguments)]
fn world_groups(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    blocks: &wgpu::TextureView,
    voxels: &rt::Voxels,
    refl: &reflections::Reflections,
    dyn_gpu: &lights::DynGpu,
    mirrors: &wgpu::TextureView,
    water: &wgpu::TextureView,
    sky: &sky::Sky,
    psm: &wgpu::TextureView,
) -> [wgpu::BindGroup; 2] {
    std::array::from_fn(|i| {
        world_group(
            device,
            bgl,
            globals,
            sampler,
            blocks,
            voxels,
            &refl.views[i],
            dyn_gpu,
            mirrors,
            water,
            sky,
            psm,
        )
    })
}

/// (v190) Groupes de liaison du monde vus de chaque image de miroir (`planar`) : leurs
/// propres uniformes, et l'autre image des miroirs à la place de la première, pour
/// les miroirs qu'on y voit (une passe ne peut lire l'image où elle dessine). (v512) Celle des
/// images du niveau suivant (`planar::reads`).
#[allow(clippy::too_many_arguments)]
fn planar_groups(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    planar: &planar::Planar,
    sampler: &wgpu::Sampler,
    blocks: &wgpu::TextureView,
    voxels: &rt::Voxels,
    refl: &reflections::Reflections,
    dyn_gpu: &lights::DynGpu,
    water: &wgpu::TextureView,
    sky: &sky::Sky,
    psm: &wgpu::TextureView,
) -> [Vec<wgpu::BindGroup>; planar::ARRAYS] {
    std::array::from_fn(|array| {
        planar.globals[array]
            .iter()
            .map(|g| {
                world_group(
                    device,
                    bgl,
                    g,
                    sampler,
                    blocks,
                    voxels,
                    &refl.views[0],
                    dyn_gpu,
                    &planar.images[planar::reads(array)].view,
                    water,
                    sky,
                    psm,
                )
            })
            .collect()
    })
}

/// (v190) Images de miroir que lit une passe (vue de la caméra, ou image d'un miroir) :
/// vue-projection et plan de chacune, et leur nombre.
/// (v254) Comptées depuis `cam`, la caméra de la passe qui les lit.
/// (v506) Ce que voit une image de miroir : sa prise de vue (`planar::Shot`), sa place à cette
/// image (image des miroirs, couche), ses chunks de l'avant vers l'arrière (distance
/// horizontale au reflet de l'œil), et une fois préparées, ses commandes de dessin (voir
/// `mirror_commands`).
struct Seen {
    shot: planar::Shot,
    at: (usize, usize),
    list: Vec<(f32, MeshKey)>,
    cmds: Option<MirrorCommands>,
}

/// (v506) Les commandes de dessin des opaques d'une image de miroir (tampon indirect), ses
/// groupes (page, première commande dans ces commandes, nombre), et ses chunks qui reflètent
/// ou ont des faces translucides (de l'avant vers l'arrière).
type MirrorCommands = (Vec<u8>, Vec<(usize, u32, u32)>, Vec<MeshKey>);

/// (v506) Ce que voient les images des miroirs, gardé d'une image à l'autre : une image de
/// miroir qui a la même prise de vue qu'à l'image d'avant (la caméra n'a pas bougé), avec
/// les mêmes maillages et la même portée, voit les mêmes chunks et les dessine avec les mêmes
/// commandes.
#[derive(Default)]
struct Sights {
    /// Pour quels maillages et quelle portée (`mesh_version`, `fog_end`).
    versions: Option<(u64, u32)>,
    /// Celles de l'image d'avant pas encore reprises, et celles de cette image.
    kept: Vec<Seen>,
    now: Vec<Seen>,
    /// Images de miroir cherchées de nouveau à cette image (pour le journal).
    looked: u32,
}

impl Sights {
    /// Une nouvelle image : ce qu'ont vu les images de miroir de l'image d'avant ne sert que si
    /// les maillages et la portée n'ont pas changé.
    fn start(&mut self, versions: (u64, u32)) {
        let last = std::mem::take(&mut self.now);
        self.kept = if self.versions == Some(versions) {
            last
        } else {
            Vec::new()
        };
        self.versions = Some(versions);
        self.looked = 0;
    }

    /// Ce que voit l'image de miroir `n` à cette image : déjà trouvé à cette image, ou repris
    /// d'une image de l'image d'avant de même prise de vue, sinon cherché par `look`.
    fn of(&mut self, n: &planar::Node, look: impl FnOnce() -> Vec<(f32, MeshKey)>) -> &mut Seen {
        let at = (n.array, n.layer);
        let i = match self.now.iter().position(|s| s.at == at) {
            Some(i) => i,
            None => {
                let shot = n.shot();
                let s = match self.kept.iter().position(|s| s.shot == shot) {
                    Some(k) => {
                        let mut s = self.kept.swap_remove(k);
                        s.at = at;
                        s
                    }
                    None => {
                        self.looked += 1;
                        Seen {
                            shot,
                            at,
                            list: look(),
                            cmds: None,
                        }
                    }
                };
                self.now.push(s);
                self.now.len() - 1
            }
        };
        &mut self.now[i]
    }
}

/// (v506) Les chunks (boîtes `min`, `max` et clé) dans le cône de l'image de miroir `n`, à
/// portée du brouillard (`fog_end`, distance horizontale au reflet de l'œil), de l'avant vers
/// l'arrière. (v387) Pour un métal : seulement à portée de ce qu'on y voit (`Node::sees`).
fn mirror_list(
    n: &planar::Node,
    boxes: impl Iterator<Item = (Vec3, Vec3, MeshKey)>,
    fog_end: f32,
) -> Vec<(f32, MeshKey)> {
    let mut list: Vec<(f32, MeshKey)> = boxes
        .filter_map(|(min, max, key)| {
            let dx = (min.x - n.eye.x).max(0.0).max(n.eye.x - max.x);
            let dz = (min.z - n.eye.z).max(0.0).max(n.eye.z - max.z);
            let d = (dx * dx + dz * dz).sqrt();
            (d <= fog_end && n.sees(min, max)).then_some((d, key))
        })
        .collect();
    list.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
    list
}

/// (v506) Les commandes de dessin de l'image de miroir `n` qui voit les chunks `list` (voir
/// `MirrorCommands`) : par page du tampon, de l'avant vers l'arrière dans chacune ; (v387)
/// pour un métal, seulement les tranches à portée.
fn mirror_commands(
    list: &[(f32, MeshKey)],
    n: &planar::Node,
    meshes: &HashMap<MeshKey, ChunkGpu>,
) -> MirrorCommands {
    let mut by_page: Vec<(&ChunkGpu, MeshKey)> = list
        .iter()
        .filter_map(|(_, k)| meshes.get(k).map(|c| (c, *k)))
        .collect();
    by_page.sort_by_key(|(c, _)| c.slot.page);
    let (mut cmds, mut groups) = (Vec::new(), Vec::new());
    let sections = n.sections();
    for (c, _) in &by_page {
        if c.count > 0 {
            chunk_commands(c, sections, n.eye, &mut cmds, &mut groups);
        }
    }
    let chunks = list
        .iter()
        .filter(|(_, k)| {
            meshes
                .get(k)
                .is_some_and(|c| c.reflective > 0 || c.translucent > 0)
        })
        .map(|&(_, k)| k)
        .collect();
    (cmds, groups, chunks)
}

fn mirror_uniforms<'a>(
    g: &mut Globals,
    cam: Vec3,
    seen: impl Iterator<Item = &'a planar::Node>,
) {
    let mut count = 0;
    for (k, n) in seen.take(planar::MAX_PLANAR).enumerate() {
        g.mirror_vp[k] = relative_to(n.vp, n.eye, cam).to_cols_array_2d();
        g.mirror_info[k] = [
            n.plane.axis as f32,
            n.plane.coord,
            n.plane.side,
            n.layer as f32,
        ];
        count = k + 1;
    }
    g.mirror_count = [count as f32, 0.0, 0.0, 0.0];
}

/// Un groupe de liaison du monde : uniformes, textures des blocs, grille du raytracing,
/// image des reflets `refl`, skin, lumières dynamiques, images des miroirs, et (v200) celle
/// des joueurs reflétés dans l'eau (`water`).
#[allow(clippy::too_many_arguments)]
fn world_group(
    device: &wgpu::Device,
    bgl: &wgpu::BindGroupLayout,
    globals: &wgpu::Buffer,
    sampler: &wgpu::Sampler,
    blocks: &wgpu::TextureView,
    voxels: &rt::Voxels,
    refl: &wgpu::TextureView,
    dyn_gpu: &lights::DynGpu,
    mirrors: &wgpu::TextureView,
    water: &wgpu::TextureView,
    sky: &sky::Sky,
    psm: &wgpu::TextureView,
) -> wgpu::BindGroup {
    let [d7, d8, d9, d10, d11, d12, d13, d23, d24] = dyn_gpu.bind_entries();
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("monde"),
        layout: bgl,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(blocks),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::TextureView(&voxels.view),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::TextureView(&voxels.palette_view),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(refl),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: wgpu::BindingResource::TextureView(&voxels.skin_view),
            },
            d7,
            d8,
            d9,
            d10,
            d11,
            d12,
            d13,
            d23,
            d24,
            wgpu::BindGroupEntry {
                binding: 14,
                resource: wgpu::BindingResource::TextureView(mirrors),
            },
            wgpu::BindGroupEntry {
                binding: 15,
                resource: wgpu::BindingResource::TextureView(water),
            },
            wgpu::BindGroupEntry {
                binding: 16,
                resource: wgpu::BindingResource::TextureView(&sky.cube_view),
            },
            wgpu::BindGroupEntry {
                binding: 17,
                resource: wgpu::BindingResource::TextureView(&sky.map_views[0]),
            },
            wgpu::BindGroupEntry {
                binding: 18,
                resource: wgpu::BindingResource::TextureView(&sky.map_views[1]),
            },
            wgpu::BindGroupEntry {
                binding: 19,
                resource: wgpu::BindingResource::TextureView(&sky.map_views[2]),
            },
            wgpu::BindGroupEntry {
                binding: 20,
                resource: wgpu::BindingResource::Sampler(&sky.sampler),
            },
            wgpu::BindGroupEntry {
                binding: 21,
                resource: sky.uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 22,
                resource: wgpu::BindingResource::TextureView(psm),
            },
        ],
    })
}

/// (v316) Les deux attentes de la fin d'une image (`Renderer::next_frame`), au journal :
/// la carte qui finit l'image d'avant (elle fait la cadence), et Windows qui donne l'image
/// suivante de la fenêtre (ses jetons : `swap_latency`).
const WAIT_GPU: &str = "rendu : attente de la carte (image d'avant)";

/// (v439) Un horodatage de la file qui dessine et l'instant du processeur au même moment
/// (`ID3D12CommandQueue::GetClockCalibration`) : la trace image par image y ramène l'horloge de
/// la carte (voir `GpuTimes::sync`). Rien hors de DirectX 12.
#[cfg(windows)]
fn gpu_clock(device: &wgpu::Device) -> Option<gpu_timer::Calibrate> {
    use windows::Win32::Graphics::Direct3D12::ID3D12CommandQueue;
    struct Queue(ID3D12CommandQueue);
    // SAFETY : les files de DirectX 12 s'utilisent depuis n'importe quel fil.
    unsafe impl Send for Queue {}
    // SAFETY : la file de wgpu-hal, seulement lue.
    let queue = unsafe {
        device.as_hal::<wgpu::hal::api::Dx12, _, _>(|d| d.map(|d| Queue(d.raw_queue().clone())))
    }?;
    Some(Box::new(move || {
        let (mut gpu, mut cpu) = (0u64, 0u64);
        let before = std::time::Instant::now();
        // SAFETY : appel documenté, deux entiers à remplir.
        unsafe { queue.0.GetClockCalibration(&mut gpu, &mut cpu) }.ok()?;
        let after = std::time::Instant::now();
        Some((gpu, before + after.duration_since(before) / 2))
    }))
}

/// (v443) Réglage « Image sans déchirure » (oui par défaut), posé avant de créer le rendu
/// (`prefer_tear_free`) puis en jeu (`Renderer::set_tear_free`).
static TEAR_FREE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// (v443) Le réglage « Image sans déchirure » du joueur, avant de créer le rendu.
pub fn prefer_tear_free(on: bool) {
    TEAR_FREE.store(on, std::sync::atomic::Ordering::Relaxed);
}

/// (v443) Le mode d'affichage parmi ceux que propose la fenêtre. Jamais de synchronisation
/// verticale qui plafonne (`Fifo` seulement s'il n'y a rien d'autre).
///
/// « J'ai un décalage sur l'affichage de l'image sur mon PC fixe parfois […] comme un mini
/// dégradé progressif de décalage d'image vers le bas de l'écran, et en dessous un peu décalé,
/// mais synchro entre eux sur le bas, synchro entre eux sur le haut » (Viendax, 5 décembre) :
/// une image coupée en deux, le haut d'une image et le bas de la précédente. Le jeu demandait
/// `Immediate` : l'image est montrée tout de suite, même au milieu d'un rafraîchissement de
/// l'écran (sous DirectX 12, `Present` avec « déchirure permise »). `Mailbox` la montre entière
/// au rafraîchissement suivant, sans attendre ni plafonner : une image plus récente remplace
/// celle qui attendait (`Present` sans « déchirure permise », intervalle 0). Les deux ne
/// retiennent jamais le jeu ; `Mailbox` ne peut pas couper l'image.
///
/// `tear_free` faux (réglage coupé) : `Immediate` d'abord, comme avant (la latence la plus
/// basse ; G-SYNC et FreeSync en ont besoin dans une fenêtre).
fn pick_present_mode(modes: &[wgpu::PresentMode], tear_free: bool) -> wgpu::PresentMode {
    use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
    let order = if tear_free {
        [Mailbox, Immediate, Fifo]
    } else {
        [Immediate, Mailbox, Fifo]
    };
    order
        .into_iter()
        .find(|m| modes.contains(m))
        .unwrap_or(Fifo)
}

/// (v443) Ce que fait ce mode d'affichage, pour le journal.
fn present_note(mode: wgpu::PresentMode) -> &'static str {
    match mode {
        wgpu::PresentMode::Mailbox => "image entière au rafraîchissement suivant, sans plafond",
        wgpu::PresentMode::Immediate => "image montrée tout de suite, déchirure possible",
        _ => "synchronisation verticale, plafonné à la fréquence de l'écran",
    }
}

/// (v448) La boîte (coins bas et haut) des sommets que ces indices désignent ; `None` sans
/// indice.
fn faces_box(vertices: &[Vertex], indices: &[u32]) -> Option<(Vec3, Vec3)> {
    let mut found = None;
    for &i in indices {
        let Some(v) = vertices.get(i as usize) else {
            continue;
        };
        let p = Vec3::from(v.pos);
        let (lo, hi) = found.unwrap_or((p, p));
        found = Some((lo.min(p), hi.max(p)));
    }
    found
}

/// (v448) Les faces translucides de cette boîte peuvent-elles être à l'écran ? Avec une marge :
/// un demi-bloc, plus 0,004 de la distance de son coin le plus loin (plus d'un pixel du monde à
/// toute taille d'image, pour le décalage sous-pixel de l'anticrénelage). Les quatre plans des
/// bords de l'écran, comme pour les chunks : une boîte derrière la caméra est dehors aussi.
fn water_in_view(planes: &[Vec4; 4], eye: Vec3, water: (Vec3, Vec3)) -> bool {
    let far = (water.0 - eye).abs().max((water.1 - eye).abs()).length();
    let margin = Vec3::splat(0.5 + 0.004 * far);
    aabb_visible(planes, water.0 - margin, water.1 + margin)
}

/// (v448) Les compteurs de l'écran ont-ils avancé depuis le relevé d'avant, d'écarts qui se
/// tiennent ? `refresh` nul : Windows ne les avance plus (fenêtre composée, écran changé) ;
/// des écarts énormes : une pause.
#[cfg_attr(not(windows), allow(dead_code))]
fn present_stats_fresh(sent: u64, shown: u64, refresh: u64) -> bool {
    refresh > 0 && refresh < 10_000 && sent <= 4 * PRESENT_SAMPLE && shown <= 4 * PRESENT_SAMPLE
}

/// (v430) Une image présentée sur 16 : sa sorte de présentation (`Renderer::note_present_mode`).
#[cfg_attr(not(windows), allow(dead_code))]
const PRESENT_SAMPLE: u64 = 16;
const WAIT_WINDOW: &str = "rendu : attente de la fenêtre (image suivante, Windows)";

/// (v316) Jetons de la chaîne d'images de Windows : combien d'images le jeu peut avoir
/// prises sans que Windows les ait « affichées ». Sans jeton, la prise de l'image suivante
/// (`get_current_texture`) attend.
///
/// Jusqu'à la v315 : 3. Or Windows ne rend pas un jeton quand la carte a fini l'image, mais
/// au rythme de l'écran. Relevé dans les journaux du 24 novembre, écran à 144 Hz :
/// - fenêtre pas au premier plan : un jeton par rafraîchissement, 146 à 154 images par
///   seconde, le jeu attend 5,2 ms par image et la carte est inoccupée 4 ms ;
/// - au premier plan, quand la carte fait la cadence : deux images par rafraîchissement,
///   dessinées l'une derrière l'autre, puis la carte inoccupée jusqu'au suivant. 272 images
///   par seconde dans une scène où elle en finit une en 2,9 ms (345 par seconde) : 0,75 ms
///   perdue par image, ni dans le travail du processeur ni dans celui de la carte.
///
/// 8 jetons : il en reste toujours un, cette attente disparaît, et c'est la carte qui fait
/// la cadence. La latence ne change pas : c'est `queue_depth` qui borne les images devant
/// la carte (2), et sans synchro verticale une image présentée remplace la précédente au
/// lieu de faire la queue. Coût : 9 images de fenêtre en mémoire vidéo au lieu de 4.
/// `MINELIB_CHAINE_IMAGES=3` : comme avant, pour comparer.
fn swap_latency() -> u32 {
    let n = std::env::var("MINELIB_CHAINE_IMAGES")
        .ok()
        .and_then(|v| v.trim().parse::<u32>().ok())
        .map_or(8, |n| n.clamp(1, 15));
    log::info!("chaîne d'images de Windows : {n} image(s) d'avance au plus");
    n
}

/// (v204) Images que la carte peut avoir devant elle quand le jeu lit les entrées (voir
/// `Renderer::next_frame`) : 2 par défaut (celle qu'elle dessine et une prête : aucune image
/// de moins, et moitié moins de retard qu'avec les 3 images de la chaîne de Windows).
/// `MINELIB_FILE_CARTE=1` : le processeur et la carte travaillent l'un après l'autre (latence
/// la plus courte, moins d'images) ; `=3` : comme avant la v204.
fn gpu_queue_depth() -> usize {
    let depth = std::env::var("MINELIB_FILE_CARTE")
        .ok()
        .and_then(|v| v.trim().parse::<usize>().ok())
        .map_or(2, |d| d.clamp(1, 8));
    log::info!("file de la carte : {depth} image(s) au plus devant elle à la lecture des entrées");
    depth
}

fn create_depth(device: &wgpu::Device, config: &wgpu::SurfaceConfiguration) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("profondeur"),
            size: wgpu::Extent3d {
                width: config.width,
                height: config.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: DEPTH_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// Plans latéraux du frustum (normales vers l'intérieur). Pas de plan proche/lointain :
/// la projection est infinie et le brouillard borne déjà la distance.
/// (v374) Boîtes de la scène changée gardées d'une image à l'autre (`Renderer::changed_boxes`) ;
/// au-delà (l'arrivée dans un monde : des centaines de maillages par image), tout l'écran.
const MAX_CHANGED_BOXES: usize = 256;

/// (v374) Rectangle de l'écran (0 … 1, y vers le bas : x0, y0, x1, y1) que couvre la boîte
/// `min` … `max` du monde vue par `view_proj` ; rien si elle est hors du champ. Ses douze arêtes
/// sont coupées au plan de la caméra (une boîte qui contient la caméra couvre tout l'écran) puis
/// projetées : un calcul de la caméra vers l'écran seulement.
pub fn screen_rect(view_proj: Mat4, min: Vec3, max: Vec3) -> Option<[f32; 4]> {
    if !(min.cmple(max).all() && min.is_finite() && max.is_finite()) {
        return None;
    }
    if !aabb_visible(&frustum_planes(view_proj), min, max) {
        return None;
    }
    let corner = |i: usize| {
        let p = Vec3::new(
            if i & 1 == 0 { min.x } else { max.x },
            if i & 2 == 0 { min.y } else { max.y },
            if i & 4 == 0 { min.z } else { max.z },
        );
        view_proj * p.extend(1.0)
    };
    // Devant la caméra d'au moins ça (w = distance le long du regard).
    const FRONT: f32 = 1e-3;
    let (mut lo, mut hi) = (glam::Vec2::splat(f32::MAX), glam::Vec2::splat(f32::MIN));
    let mut put = |q: Vec4| {
        let n = glam::Vec2::new(q.x, q.y) / q.w;
        lo = lo.min(n);
        hi = hi.max(n);
    };
    for i in 0..8usize {
        for axis in [1usize, 2, 4] {
            if i & axis != 0 {
                continue;
            }
            let (a, b) = (corner(i), corner(i | axis));
            match (a.w >= FRONT, b.w >= FRONT) {
                (true, true) => {
                    put(a);
                    put(b);
                }
                (false, false) => {}
                (fa, _) => {
                    // Le bout de derrière est ramené sur le plan de la caméra.
                    let t = (FRONT - a.w) / (b.w - a.w);
                    put(a + (b - a) * t);
                    put(if fa { a } else { b });
                }
            }
        }
    }
    if lo.x > hi.x || hi.x < -1.0 || lo.x > 1.0 || hi.y < -1.0 || lo.y > 1.0 {
        return None;
    }
    Some([
        (lo.x * 0.5 + 0.5).clamp(0.0, 1.0),
        (0.5 - hi.y * 0.5).clamp(0.0, 1.0),
        (hi.x * 0.5 + 0.5).clamp(0.0, 1.0),
        (0.5 - lo.y * 0.5).clamp(0.0, 1.0),
    ])
}

/// (v506) Le temps de la carte pour une image entière (ms), comme le compte `lissage.rs` : du
/// premier au dernier horodatage de l'image s'il y en a, sinon la somme des passes.
fn gpu_frame_ms(g: &perf::GpuTimes) -> f32 {
    if g.whole_n > 0 {
        g.whole / g.whole_n as f32
    } else if g.span > 0.0 {
        g.span
    } else {
        g.total()
    }
}

fn frustum_planes(m: Mat4) -> [Vec4; 4] {
    let (r0, r1, r3) = (m.row(0), m.row(1), m.row(3));
    [r3 + r0, r3 - r0, r3 + r1, r3 - r1]
}

fn aabb_visible(planes: &[Vec4; 4], min: Vec3, max: Vec3) -> bool {
    planes.iter().all(|pl| {
        // Sommet de la boîte le plus loin dans la direction de la normale.
        let p = Vec3::new(
            if pl.x >= 0.0 { max.x } else { min.x },
            if pl.y >= 0.0 { max.y } else { min.y },
            if pl.z >= 0.0 { max.z } else { min.z },
        );
        pl.truncate().dot(p) + pl.w >= 0.0
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (v479) Les commandes de dessin gardées d'une image à l'autre (`assemble_commands`)
    /// sont toujours celles que donne `chunk_commands` chunk après chunk : l'œil qui tourne
    /// autour des chunks et les traverse (de côté, en hauteur, juste sur une face ou sur le
    /// bord d'une tranche), les tranches visibles qui changent, des chunks sur deux pages,
    /// un chunk non découpé, un chunk vide. Et rien n'est gardé pour un œil qui n'est pas un
    /// nombre.
    #[test]
    fn kept_chunk_commands_are_always_the_ones_computed_afresh() {
        let mut seed = 12345u32;
        let mut rnd = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let mut chunks: Vec<(MeshKey, ChunkGpu)> = Vec::new();
        let mut istart = 0u64;
        for cz in -1..=1 {
            for cx in -1..=1 {
                let mut ranges = Vec::new();
                let mut rel = 0u32;
                let split = !(cx == 1 && cz == 1);
                if split {
                    for k in 0..6u8 {
                        for sec in 0..32u8 {
                            if rnd(3) == 0 {
                                let n = 3 * (1 + rnd(50));
                                ranges.push((k, sec, rel, n));
                                rel += n;
                            } else if rnd(4) == 0 {
                                // Un trou : deux morceaux qui ne se suivent pas.
                                rel += 3;
                            }
                        }
                    }
                } else {
                    ranges.push((6, 255, 0, 600));
                    rel = 600;
                }
                let empty = cx == -1 && cz == 1;
                let (x0, z0) = (cx as f32 * 16.0, cz as f32 * 16.0);
                let c = ChunkGpu {
                    slot: arena::Slot {
                        page: if cx > 0 { 1 } else { 0 },
                        vstart: istart / 2,
                        vlen: 0,
                        istart,
                        ilen: rel as u64,
                    },
                    count: if empty { 0 } else { rel },
                    reflective: 0,
                    ranges: if empty { Vec::new() } else { ranges },
                    translucent: 0,
                    bytes: 0,
                    min: Vec3::new(x0, 0.0, z0),
                    max: Vec3::new(x0 + 16.0, 140.0, z0 + 16.0),
                    water: (Vec3::ZERO, Vec3::ZERO),
                    mirrors: Vec::new(),
                    metals: Vec::new(),
                    cmds_cache: None,
                };
                istart += rel as u64 + 64;
                chunks.push((MeshKey::Chunk(ChunkPos { x: cx, z: cz }), c));
            }
        }
        // Pages dans l'ordre, comme `cull` les range.
        chunks.sort_by_key(|(_, c)| c.slot.page);
        let mut eyes = vec![
            Vec3::new(8.0, 70.0, 8.0),
            Vec3::new(8.0, 64.0, 8.0),
            Vec3::new(8.0, 64.0001, 8.0),
            Vec3::new(16.0, 64.0, 8.0),
            Vec3::new(16.0001, 63.9999, 0.0),
            Vec3::new(-16.0, 140.0, -16.0),
            Vec3::new(30.0, 200.0, 30.0),
            Vec3::new(-30.0, -5.0, 3.0),
        ];
        for _ in 0..300 {
            let at = |r: u32| (r as f32 - 2400.0) / 50.0;
            eyes.push(Vec3::new(
                at(rnd(4800)),
                at(rnd(9600)) + 60.0,
                at(rnd(4800)),
            ));
        }
        // Une marche, comme dans le jeu : de petits pas, des faces et des tranches traversées
        // de temps en temps.
        let walk = 3000;
        for i in 0..walk {
            let t = i as f32 / walk as f32;
            eyes.push(Vec3::new(
                -20.0 + 60.0 * t,
                50.0 + 40.0 * t,
                -20.0 + 50.0 * t,
            ));
        }
        let mut masks: Vec<u32> = vec![occlusion::ALL; chunks.len()];
        let mut kept = 0usize;
        for (step, &eye) in eyes.iter().chain(eyes.iter().rev()).enumerate() {
            if step % 7 == 3 {
                let i = rnd(masks.len() as u32) as usize;
                masks[i] = if rnd(2) == 0 {
                    occlusion::ALL
                } else {
                    rnd(u32::MAX)
                };
            }
            // Comme avant : chunk après chunk.
            let (mut want, mut want_groups, mut want_tris) = (Vec::new(), Vec::new(), 0u64);
            for ((_, c), &mask) in chunks.iter().zip(&masks) {
                if c.count > 0 {
                    want_tris += chunk_commands(c, mask, eye, &mut want, &mut want_groups);
                }
            }
            // Avec les commandes gardées.
            let (mut got, mut groups, mut fresh) = (Vec::new(), Vec::new(), Vec::new());
            let items: Vec<(MeshKey, &ChunkGpu, u32)> = chunks
                .iter()
                .zip(&masks)
                .map(|((k, c), &m)| (*k, c, m))
                .collect();
            let tris = assemble_commands(
                items.iter().copied(),
                eye,
                &mut got,
                &mut groups,
                &mut fresh,
            );
            assert_eq!(got, want, "à l'œil {eye:?}");
            assert_eq!(groups, want_groups, "à l'œil {eye:?}");
            assert_eq!(tris, want_tris, "à l'œil {eye:?}");
            kept += items.iter().filter(|(_, c, _)| c.count > 0).count() - fresh.len();
            drop(items);
            for (key, sig, bytes, t) in fresh {
                let c = &mut chunks.iter_mut().find(|(k, _)| *k == key).unwrap().1;
                c.cmds_cache = Some((sig, got[bytes].to_vec(), t));
            }
        }
        // Les commandes gardées servent bien : en marchant, presque toujours.
        assert!(kept > 2 * walk * 8 * 9 / 10, "{kept}");
        // Un œil qui n'est pas un nombre : rien de gardé ne sert.
        let nan = Vec3::new(f32::NAN, 70.0, 8.0);
        assert_eq!(facing_sig(&chunks[0].1, occlusion::ALL, nan), NO_SIG);
        let items: Vec<(MeshKey, &ChunkGpu, u32)> = chunks
            .iter()
            .map(|(k, c)| (*k, c, occlusion::ALL))
            .collect();
        let (mut got, mut groups, mut fresh) = (Vec::new(), Vec::new(), Vec::new());
        assemble_commands(
            items.iter().copied(),
            nan,
            &mut got,
            &mut groups,
            &mut fresh,
        );
        assert_eq!(
            fresh.len(),
            items.iter().filter(|(_, c, _)| c.count > 0).count()
        );
    }

    /// (v506) Ce que voient les images des miroirs (`Sights`) : cherché dans les boîtes à la
    /// suite (`cull_boxes`) comme dans la table des maillages ; repris d'une image à l'autre
    /// tant que leur prise de vue, les maillages et la portée n'ont pas changé, et alors sans
    /// rien chercher (la caméra immobile, ou qui tourne sur place) ; et ce qui est repris est
    /// toujours ce qu'on trouverait de nouveau : les mêmes images de miroir (deux miroirs face
    /// à face : l'un se voit dans l'autre), les mêmes chunks dans le même ordre, les mêmes
    /// commandes, quand la caméra fait un pas, quand un chunk est refait, quand la portée
    /// change.
    #[test]
    fn mirror_images_keep_what_they_saw_while_nothing_changes() {
        use minelib_world::mesh::MirrorRect;
        let mut seed = 777u32;
        let mut rnd = move |n: u32| {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (seed >> 8) % n
        };
        let rect = |axis: u8, side: i8, coord: i32, lo: [i32; 2], hi: [i32; 2]| MirrorRect {
            axis,
            side,
            coord,
            lo,
            hi,
        };
        let mut meshes: HashMap<MeshKey, ChunkGpu> = HashMap::new();
        let mut istart = 0u64;
        for cz in -3..=3 {
            for cx in -3..=3 {
                let mut ranges = Vec::new();
                let mut rel = 0u32;
                for k in 0..6u8 {
                    for sec in 0..10u8 {
                        if rnd(3) == 0 {
                            let n = 3 * (1 + rnd(40));
                            ranges.push((k, sec, rel, n));
                            rel += n;
                        }
                    }
                }
                // Deux miroirs face à face (x = 4, tourné vers +x ; x = 28, tourné vers −x),
                // et un troisième en z = 20, tourné vers −z.
                let mirrors = match (cx, cz) {
                    (0, 0) => vec![rect(0, 1, 4, [60, 2], [70, 12])],
                    (1, 0) => vec![rect(0, -1, 28, [60, 2], [70, 12])],
                    (0, 1) => vec![rect(2, -1, 20, [6, 60], [14, 68])],
                    _ => Vec::new(),
                };
                let (x0, z0) = (cx as f32 * 16.0, cz as f32 * 16.0);
                let c = ChunkGpu {
                    slot: arena::Slot {
                        page: rnd(2) as usize,
                        vstart: istart / 2,
                        vlen: 0,
                        istart,
                        ilen: rel as u64,
                    },
                    count: rel,
                    reflective: if rnd(4) == 0 { 6 } else { 0 },
                    ranges,
                    translucent: if rnd(3) == 0 { 9 } else { 0 },
                    bytes: 0,
                    min: Vec3::new(x0, 0.0, z0),
                    max: Vec3::new(x0 + 16.0, 140.0, z0 + 16.0),
                    water: (Vec3::ZERO, Vec3::ZERO),
                    mirrors,
                    metals: Vec::new(),
                    cmds_cache: None,
                };
                istart += rel as u64 + 64;
                meshes.insert(MeshKey::Chunk(ChunkPos { x: cx, z: cz }), c);
            }
        }
        let size = (1600u32, 900u32);
        let camera = |eye: Vec3, look: Vec3| {
            let view = Mat4::look_at_rh(eye, look, Vec3::Y);
            Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05) * view
        };
        let roots = |meshes: &HashMap<MeshKey, ChunkGpu>, vp: Mat4, eye: Vec3| {
            let frustum = frustum_planes(vp);
            let rects = meshes.values().flat_map(|c| c.mirrors.iter());
            planar::candidates(rects, eye, &frustum, planar::RANGE)
        };
        // De nouveau, sans rien garder : comme avant, dans la table des maillages.
        let afresh = |meshes: &HashMap<MeshKey, ChunkGpu>, vp: Mat4, eye: Vec3, fog: f32| {
            let look = |n: &planar::Node| {
                mirror_list(n, meshes.iter().map(|(k, c)| (c.min, c.max, *k)), fog)
            };
            let nodes = planar::plan(roots(meshes, vp, eye), (vp, eye), size, |n| {
                let list = look(n);
                let rects = list.iter().flat_map(|(_, k)| meshes[k].mirrors.iter());
                planar::candidates(rects, n.eye, &n.portal, planar::RANGE)
            });
            nodes
                .iter()
                .map(|n| {
                    let list = look(n);
                    let cmds = mirror_commands(&list, n, meshes);
                    (n.shot(), (n.array, n.layer), list, cmds)
                })
                .collect::<Vec<_>>()
        };
        let mut sights = Sights::default();
        let mut version = 1u64;
        let mut boxes: Vec<(Vec3, Vec3, MeshKey)> = Vec::new();
        let mut boxes_for = 0u64;
        // Ce que fait `prepare_mirrors`, avec ce qu'il garde ; et combien de listes cherchées.
        let mut kept =
            |meshes: &HashMap<MeshKey, ChunkGpu>, version: u64, vp: Mat4, eye: Vec3, fog: f32| {
                if boxes_for != version {
                    boxes = meshes.iter().map(|(k, c)| (c.min, c.max, *k)).collect();
                    boxes_for = version;
                }
                sights.start((version, fog.to_bits()));
                let looked = std::cell::Cell::new(0usize);
                let look = |n: &planar::Node| {
                    looked.set(looked.get() + 1);
                    mirror_list(n, boxes.iter().copied(), fog)
                };
                let sights = &mut sights;
                let nodes = planar::plan(roots(meshes, vp, eye), (vp, eye), size, |n| {
                    let s = sights.of(n, || look(n));
                    let rects = s
                        .list
                        .iter()
                        .filter_map(|(_, k)| meshes.get(k))
                        .flat_map(|c| c.mirrors.iter());
                    planar::candidates(rects, n.eye, &n.portal, planar::RANGE)
                });
                let got = nodes
                    .iter()
                    .map(|n| {
                        let s = sights.of(n, || look(n));
                        if s.cmds.is_none() {
                            s.cmds = Some(mirror_commands(&s.list, n, meshes));
                        }
                        (
                            n.shot(),
                            (n.array, n.layer),
                            s.list.clone(),
                            s.cmds.clone().unwrap(),
                        )
                    })
                    .collect::<Vec<_>>();
                (got, looked.get())
            };
        // Entre les deux miroirs face à face, la caméra regarde celui de x = 28.
        let mut eye = Vec3::new(16.0, 65.0, 7.0);
        let mut at = Vec3::new(28.0, 65.0, 7.0);
        let mut fog = 200.0;
        let mut check = |meshes: &HashMap<MeshKey, ChunkGpu>,
                         version: u64,
                         eye: Vec3,
                         at: Vec3,
                         fog: f32,
                         what: &str| {
            let vp = camera(eye, at);
            let want = afresh(meshes, vp, eye, fog);
            let (got, looked) = kept(meshes, version, vp, eye, fog);
            assert_eq!(got.len(), want.len(), "{what}");
            for (g, w) in got.iter().zip(&want) {
                assert_eq!(g.0, w.0, "{what}");
                assert_eq!(g.1, w.1, "{what}");
                assert_eq!(g.2, w.2, "{what}");
                assert_eq!(g.3, w.3, "{what}");
            }
            (want.len(), looked)
        };
        let (n, looked) = check(&meshes, version, eye, at, fog, "première image");
        // Le miroir d'en face, et l'autre vu dedans.
        assert!(n >= 2, "{n}");
        assert_eq!(looked, n, "chaque image cherchée une fois (avant : deux)");
        // Immobile : rien de cherché.
        for _ in 0..3 {
            assert_eq!(check(&meshes, version, eye, at, fog, "immobile"), (n, 0));
        }
        // Elle tourne un peu sur place (le miroir reste en entier dans le champ) : rien non
        // plus.
        at += Vec3::new(0.0, 0.3, 0.4);
        assert_eq!(check(&meshes, version, eye, at, fog, "tourne"), (n, 0));
        // Un pas : tout est cherché de nouveau, une fois.
        for step in 0..20 {
            eye.x += 0.05 * step as f32;
            eye.z += 0.01;
            let (n, looked) = check(&meshes, version, eye, at, fog, "un pas");
            assert_eq!(looked, n, "un pas");
            assert_eq!(check(&meshes, version, eye, at, fog, "arrêtée"), (n, 0));
        }
        // Un chunk refait (vu dans les miroirs) : tout est cherché de nouveau.
        let k = MeshKey::Chunk(ChunkPos { x: 1, z: 0 });
        meshes.get_mut(&k).unwrap().slot.page ^= 1;
        version += 1;
        let (n, looked) = check(&meshes, version, eye, at, fog, "chunk refait");
        assert_eq!(looked, n);
        // Un chunk retiré, puis la portée plus courte.
        meshes.remove(&MeshKey::Chunk(ChunkPos { x: 2, z: 0 }));
        version += 1;
        let (n, looked) = check(&meshes, version, eye, at, fog, "chunk retiré");
        assert_eq!(looked, n);
        fog = 20.0;
        let (n, looked) = check(&meshes, version, eye, at, fog, "portée");
        assert_eq!(looked, n);
        assert_eq!(check(&meshes, version, eye, at, fog, "immobile"), (n, 0));
        // La caméra tourne vers le troisième miroir, puis revient.
        let away = Vec3::new(10.0, 64.0, 30.0);
        check(&meshes, version, eye, away, fog, "vers le troisième");
        check(&meshes, version, eye, at, fog, "retour");
    }

    /// (v480) Le contour d'un écran vidéo est marqué (`sel_max.w`), celui d'un bloc non ; le
    /// shader du contour prend alors la vue sans le décalage sous-pixel, comme l'écran.
    #[test]
    fn the_outline_of_a_screen_is_drawn_without_the_jitter() {
        let b = Some(([0.0, 1.0, 2.0], [3.0, 4.0, 5.0]));
        assert_eq!(
            selection(b, true),
            ([0.0, 1.0, 2.0, 1.0], [3.0, 4.0, 5.0, 1.0])
        );
        assert_eq!(
            selection(b, false),
            ([0.0, 1.0, 2.0, 1.0], [3.0, 4.0, 5.0, 0.0])
        );
        assert_eq!(selection(None, true), ([0.0; 4], [0.0; 4]));
        let world = include_str!("shaders/world.wgsl");
        let vs = world.split("fn vs_outline").nth(1).expect("vs_outline");
        let vs = vs.split("\n}\n").next().unwrap_or(vs);
        assert!(vs.contains("if g.sel_max.w > 0.5 {"), "{vs}");
        assert!(vs.contains("vp = g.cur_view_proj;"));
        assert!(vs.contains("return vp * vec4<f32>(pos - g.cam_pos.xyz, 1.0);"));
    }

    /// (v448) Des faces translucides hors de la vue (à côté, derrière) ne comptent pas pour
    /// la passe des lumières sur l'eau ; devant, ou au bord de l'écran à la marge près, si.
    #[test]
    fn translucent_faces_out_of_view_do_not_count() {
        let eye = Vec3::new(0.0, 10.0, 0.0);
        let proj = Mat4::perspective_rh(1.2, 16.0 / 9.0, 0.1, 1000.0);
        // La caméra regarde vers -Z.
        let view = Mat4::look_at_rh(eye, eye + Vec3::NEG_Z, Vec3::Y);
        let planes = frustum_planes(proj * view);
        let cube = |c: Vec3| (c - Vec3::splat(0.5), c + Vec3::splat(0.5));
        // Devant.
        assert!(water_in_view(
            &planes,
            eye,
            cube(Vec3::new(0.0, 10.0, -20.0))
        ));
        // Derrière, et loin sur le côté.
        assert!(!water_in_view(
            &planes,
            eye,
            cube(Vec3::new(0.0, 10.0, 20.0))
        ));
        assert!(!water_in_view(
            &planes,
            eye,
            cube(Vec3::new(200.0, 10.0, -20.0))
        ));
        assert!(!water_in_view(
            &planes,
            eye,
            cube(Vec3::new(0.0, 200.0, -20.0))
        ));
        // Juste hors du bord gauche de l'écran (à 20 blocs, le bord est à x = -24,3 ; la face
        // la plus proche à -25,0) : gardée par la marge. Trois blocs plus loin : dehors.
        assert!(!aabb_visible(
            &planes,
            cube(Vec3::new(-25.5, 10.0, -20.0)).0,
            cube(Vec3::new(-25.5, 10.0, -20.0)).1
        ));
        assert!(water_in_view(
            &planes,
            eye,
            cube(Vec3::new(-25.5, 10.0, -20.0))
        ));
        assert!(!water_in_view(
            &planes,
            eye,
            cube(Vec3::new(-28.5, 10.0, -20.0))
        ));
    }

    /// (v448) Les compteurs de l'écran ne sont dits que s'ils ont avancé : figés (aucun
    /// rafraîchissement de plus), ou d'écarts sans rapport (une pause), rien.
    #[test]
    fn frozen_screen_counters_are_not_reported() {
        assert!(present_stats_fresh(16, 16, 7));
        assert!(present_stats_fresh(16, 0, 1));
        assert!(!present_stats_fresh(16, 0, 0));
        assert!(!present_stats_fresh(16, 16, 20_000));
        assert!(!present_stats_fresh(5_000, 16, 7));
    }

    /// (v443) « Image sans déchirure » (oui par défaut) : l'image montrée entière, sans jamais
    /// plafonner tant que la fenêtre propose un mode sans attente ; coupé : montrée tout de
    /// suite, comme avant.
    #[test]
    fn the_image_is_shown_whole_unless_the_setting_says_otherwise() {
        use wgpu::PresentMode::{Fifo, Immediate, Mailbox};
        let all = [Mailbox, Fifo, Immediate];
        assert_eq!(pick_present_mode(&all, true), Mailbox);
        assert_eq!(pick_present_mode(&all, false), Immediate);
        // Jamais la synchronisation qui plafonne tant qu'il y a autre chose.
        assert_eq!(pick_present_mode(&[Fifo, Immediate], true), Immediate);
        assert_eq!(pick_present_mode(&[Fifo, Mailbox], false), Mailbox);
        assert_eq!(pick_present_mode(&[Fifo], true), Fifo);
        assert_eq!(pick_present_mode(&[], false), Fifo);
        for m in [Mailbox, Immediate, Fifo] {
            assert!(!present_note(m).is_empty());
        }
    }

    /// (v268) Ce que la caméra a fait d'une image à l'autre, pour l'anticrénelage (marge de la
    /// comparaison des profondeurs) : rien à l'arrêt ; un pas d'un bloc, 20 (rapporté au plan
    /// proche à 0,05) ; un quart de tour de la tête, l'angle, même en levant les yeux.
    #[test]
    fn the_camera_step_and_turn_are_measured_between_frames() {
        let proj = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05);
        let eye = Vec3::new(40_000.5, 70.0, -12.25);
        let vp = |dir: Vec3, at: Vec3| proj * Mat4::look_to_rh(at, dir, Vec3::Y);
        let ahead = Vec3::new(0.0, 0.0, -1.0);
        let (step, turn) = camera_motion(vp(ahead, eye), eye, vp(ahead, eye), eye);
        assert_eq!(step, 0.0);
        assert!(turn < 1e-3, "{turn}");
        let moved = eye + Vec3::new(0.6, 0.0, 0.8);
        let (step, turn) = camera_motion(vp(ahead, eye), eye, vp(ahead, moved), moved);
        // (À 40 000 blocs, une position en f32 est au demi-centième près : un millième de pas.)
        assert!((step - 20.0).abs() < 0.1, "{step}");
        assert!(turn < 1e-3, "{turn}");
        let up = Vec3::new(0.0, 1.0, -1.0).normalize();
        let side = Vec3::new(1.0, 0.0, 0.0);
        let (_, turn) = camera_motion(vp(ahead, eye), eye, vp(side, eye), eye);
        assert!((turn - std::f32::consts::FRAC_PI_2).abs() < 1e-3, "{turn}");
        let (_, turn) = camera_motion(vp(ahead, eye), eye, vp(up, eye), eye);
        assert!((turn - std::f32::consts::FRAC_PI_4).abs() < 1e-3, "{turn}");
    }

    /// (v374) « Le monde entier peut vibrer légèrement » : ce qui change dans la scène (un chunk
    /// remaillé, une lumière réglée) n'est dit à l'anticrénelage que là où c'est à l'écran. Une
    /// boîte devant la caméra : son rectangle, autour du milieu ; plus loin : plus petit ;
    /// derrière ou hors du champ : rien ; autour de la caméra : tout l'écran ; qui passe à côté
    /// d'elle : le bord de l'écran de ce côté, pas l'autre.
    #[test]
    fn a_change_of_the_scene_is_placed_on_the_screen() {
        let proj = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, NEAR);
        let eye = Vec3::new(100.5, 70.0, -40.25);
        let vp = proj * Mat4::look_to_rh(eye, Vec3::new(0.0, 0.0, -1.0), Vec3::Y);
        let cube = |c: Vec3, half: f32| (c - Vec3::splat(half), c + Vec3::splat(half));
        let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
        // Un chunk droit devant, à 40 blocs.
        let (min, max) = cube(eye + Vec3::new(0.0, 0.0, -40.0), 8.0);
        let near = screen_rect(vp, min, max).expect("devant la caméra");
        assert!(near[0] < 0.5 && near[2] > 0.5 && near[1] < 0.5 && near[3] > 0.5, "{near:?}");
        assert!(area(near) < 0.5, "{near:?}");
        // Le même à 300 blocs : bien plus petit.
        let (min, max) = cube(eye + Vec3::new(0.0, 0.0, -300.0), 8.0);
        let far = screen_rect(vp, min, max).expect("devant la caméra");
        assert!(area(far) < area(near) / 20.0, "{far:?} {near:?}");
        // Derrière soi, au-dessus de soi, sur le côté hors du champ : rien.
        for off in [
            Vec3::new(0.0, 0.0, 40.0),
            Vec3::new(0.0, 200.0, -10.0),
            Vec3::new(-200.0, 0.0, -10.0),
        ] {
            let (min, max) = cube(eye + off, 8.0);
            assert_eq!(screen_rect(vp, min, max), None, "{off:?}");
        }
        // Le chunk où l'on est : tout l'écran.
        let (min, max) = cube(eye, 8.0);
        assert_eq!(screen_rect(vp, min, max), Some([0.0, 0.0, 1.0, 1.0]));
        // À gauche, à cheval sur le plan de la caméra : le bord gauche de l'écran, pas le droit.
        let (min, max) = cube(eye + Vec3::new(-12.0, 0.0, -2.0), 8.0);
        let left = screen_rect(vp, min, max).expect("en partie dans le champ");
        assert!(left[0] == 0.0 && left[2] < 0.5, "{left:?}");
        // Une boîte sans volume ou sans nombres : rien, sans panique.
        assert_eq!(screen_rect(vp, Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)), None);
        assert_eq!(screen_rect(vp, Vec3::splat(f32::NAN), Vec3::ONE), None);
    }

    /// (v254) « En 40 000 40 000 je suis déjà dans les farlands » : les matrices comptées depuis
    /// la caméra donnent le même point de l'écran que les matrices du monde, et loin du centre
    /// du monde, le bon (comparé à un calcul en f64) quand celles du monde se trompent.
    #[test]
    fn camera_relative_matrices_stay_exact_far_from_the_origin() {
        use glam::{DMat4, DVec3, DVec4};
        let proj = Mat4::perspective_infinite_reverse_rh(1.3, 16.0 / 9.0, 0.05);
        let dir = Vec3::new(0.6, -0.25, -0.76).normalize();
        let ndc = |c: Vec4| glam::Vec2::new(c.x / c.w, c.y / c.w);
        for (cam, max_rel) in [
            (Vec3::new(12.3, 70.6, -8.9), 1e-4f32),
            (Vec3::new(40000.3, 70.6, 40000.9), 1e-4),
            (Vec3::new(400000.3, 70.6, -400000.9), 1e-4),
        ] {
            let view = Mat4::look_to_rh(cam, dir, Vec3::Y);
            let vp = proj * view;
            // Référence en f64.
            let dview = DMat4::look_to_rh(cam.as_dvec3(), dir.as_dvec3(), DVec3::Y);
            let dvp = proj.as_dmat4() * dview;
            let rel = eye_relative(vp);
            for off in [
                Vec3::new(0.5, -0.25, -1.0),
                Vec3::new(-0.8, 0.3, -2.5),
                Vec3::new(3.0, -1.0, -6.0),
            ] {
                // Un coin de bloc devant la caméra : exact en f32 (seizièmes de bloc).
                let p = ((cam + off) * 16.0).round() / 16.0;
                let want = dvp * DVec4::new(p.x as f64, p.y as f64, p.z as f64, 1.0);
                let want = glam::Vec2::new((want.x / want.w) as f32, (want.y / want.w) as f32);
                let got = ndc(rel * (p - cam).extend(1.0));
                assert!((got - want).length() < max_rel, "{cam} {off} : {got} {want}");
            }
            // `relative_to` et `shifted` : la matrice d'une autre caméra, comptée depuis celle-ci.
            let eye2 = cam + Vec3::new(0.7, 0.1, -0.4);
            let vp2 = proj * Mat4::look_to_rh(eye2, dir, Vec3::Y);
            let p = ((cam + Vec3::new(0.2, -0.5, -3.0)) * 16.0).round() / 16.0;
            let d2 = proj.as_dmat4() * DMat4::look_to_rh(eye2.as_dvec3(), dir.as_dvec3(), DVec3::Y);
            let want = d2 * DVec4::new(p.x as f64, p.y as f64, p.z as f64, 1.0);
            let want = glam::Vec2::new((want.x / want.w) as f32, (want.y / want.w) as f32);
            let got = ndc(relative_to(vp2, eye2, cam) * (p - cam).extend(1.0));
            assert!((got - want).length() < max_rel, "{cam} : {got} {want}");
            let back = shifted(relative_to(vp2, eye2, cam), cam, eye2);
            let got = ndc(back * (p - eye2).extend(1.0));
            assert!((got - want).length() < max_rel, "{cam} : {got} {want}");
        }
        // Avec les matrices du monde, à 400 000 blocs, l'erreur se voit (plus d'un pixel).
        let cam = Vec3::new(400000.3, 70.6, -400000.9);
        let vp = proj * Mat4::look_to_rh(cam, dir, Vec3::Y);
        let p = ((cam + Vec3::new(0.5, -0.25, -1.0)) * 16.0).round() / 16.0;
        let dvp = proj.as_dmat4() * DMat4::look_to_rh(cam.as_dvec3(), dir.as_dvec3(), DVec3::Y);
        let want = dvp * DVec4::new(p.x as f64, p.y as f64, p.z as f64, 1.0);
        let want = glam::Vec2::new((want.x / want.w) as f32, (want.y / want.w) as f32);
        let old = ndc(vp * p.extend(1.0));
        assert!((old - want).length() > 1e-3, "{old} {want}");
    }

    /// (v209) Groupes de boîtes d'ombre : chaque boîte dans un seul groupe, dans l'ordre, et
    /// tout entière dans la boule de son groupe (sinon le shader en oublierait l'ombre).
    /// (v369) Le bloc qui coupe l'ombre du soleil d'une boîte, tel que le shader le relit
    /// (`sun_cut_blocks` : compté depuis le coin bas de la boîte arrondi).
    #[test]
    fn sun_cut_is_packed_from_the_box_corner() {
        let unpack = |min: [f32; 3], w: f32| -> Option<([i32; 3], u32, bool)> {
            if w < 0.5 {
                return None;
            }
            let p = w as u32 - 1;
            let base = min.map(|v| v.floor() as i32);
            let b = [0, 1, 2].map(|k| base[k] + ((p >> (7 * k)) & 127) as i32 - 64);
            Some((b, (p >> 21) & 3, (p >> 23) != 0))
        };
        let mut b = ShadowBox::oriented(
            Mat4::IDENTITY,
            Vec3::new(-100.3, 64.2, 2000.6),
            Vec3::new(-99.8, 64.9, 2001.0),
        );
        assert_eq!(pack_sun_cut(&b), 0.0);
        for (block, axis, wide) in [
            ([-101, 63, 2000], 1u8, true),
            ([-160, 10, 2060], 0, false),
            ([-38, 126, 1938], 2, true),
        ] {
            b.sun_cut = Some(SunCut { block, axis, wide });
            let w = pack_sun_cut(&b);
            assert_eq!(w.fract(), 0.0);
            assert!(w < 16_777_216.0);
            assert_eq!(unpack(b.min, w), Some((block, u32::from(axis), wide)));
        }
        // Trop loin de la boîte pour 7 bits : pas de coupure plutôt qu'une fausse.
        b.sun_cut = Some(SunCut {
            block: [-200, 64, 2000],
            axis: 0,
            wide: false,
        });
        assert_eq!(pack_sun_cut(&b), 0.0);
        // Dans les uniformes : w de la boîte, et la boule de toutes les boîtes à part.
        b.sun_cut = Some(SunCut {
            block: [-101, 63, 2000],
            axis: 1,
            wide: true,
        });
        let sg = shadow_globals(&[b], &[], None);
        assert_eq!(sg.max[0][3], pack_sun_cut(&b));
        assert!(f32::from_bits(sg.spans[0][3]) > 0.3);
    }

    #[test]
    fn shadow_groups_hold_every_box_once() {
        // 12 joueurs de 6 morceaux (72 boîtes, 64 gardées depuis la v236), à 3 blocs les
        // uns des autres, puis un groupe serré : deux joueurs collés.
        let mut boxes = Vec::new();
        for p in 0..12 {
            let f = Vec3::new(p as f32 * 3.0, 64.0, (p % 3) as f32 * 7.0);
            for k in 0..6 {
                let lo = f + Vec3::new(-0.3 + 0.1 * k as f32, 0.3 * k as f32, -0.2);
                let hi = lo + Vec3::new(0.5, 0.6, 0.4);
                boxes.push(ShadowBox {
                    min: lo.into(),
                    max: hi.into(),
                    to_unit: [[0.0; 4]; 3],
                    sunlit: true,
                    sun_cut: None,
                    owner: 0,
                });
            }
        }
        let sg = shadow_globals(&boxes, &[], None);
        let n = sg.info[0] as usize;
        assert_eq!(n, MAX_SHADOW_BOXES);
        let count = sg.spans[0][2] as usize;
        assert!((1..=MAX_SHADOW_GROUPS).contains(&count));
        let mut next = 0;
        for q in 0..count {
            let [a, b, _, _] = sg.spans[q];
            assert_eq!(a as usize, next, "groupes à la suite");
            assert!(b > a);
            next = b as usize;
            let s = sg.groups[q];
            let c = Vec3::new(s[0], s[1], s[2]);
            for k in a as usize..b as usize {
                for corner in 0..8 {
                    let p = Vec3::new(
                        if corner & 1 == 0 {
                            sg.min[k][0]
                        } else {
                            sg.max[k][0]
                        },
                        if corner & 2 == 0 {
                            sg.min[k][1]
                        } else {
                            sg.max[k][1]
                        },
                        if corner & 4 == 0 {
                            sg.min[k][2]
                        } else {
                            sg.max[k][2]
                        },
                    );
                    assert!(
                        p.distance(c) <= s[3] + 1e-4,
                        "boîte {k} hors de la boule {q}"
                    );
                }
            }
        }
        assert_eq!(next, n, "toutes les boîtes");
        // Un joueur par groupe ici (3 blocs entre eux, plus que la diagonale permise
        // de deux joueurs) : 10 groupes de 6, puis les 4 premières boîtes du onzième.
        assert_eq!(count, 11);
    }

    /// Les shaders se compilent (erreur de WGSL vue avant de lancer le jeu), et les
    /// uniformes du monde ont la taille que le shader attend.
    /// La direction du ciel (`sky_dir` du shader, refaite ici) reste juste très loin de
    /// l'origine et sous tous les angles : elle ne dépend ni d'une inversion de matrice ni
    /// de la position de la caméra (ce qui faisait parfois tourner le ciel).
    #[test]
    fn the_sky_direction_is_exact_far_from_the_origin() {
        use glam::{DVec3, Mat4, Vec3};
        let sky_dir = |m: Mat4, ndc: [f32; 2]| {
            let c = m.to_cols_array_2d();
            let row = |r: usize| Vec3::new(c[0][r], c[1][r], c[2][r]);
            let (rx, ry, rw) = (row(0), row(1), row(3));
            let d = (rx - ndc[0] * rw).cross(ry - ndc[1] * rw);
            (d * if rw.dot(d) >= 0.0 { 1.0 } else { -1.0 }).normalize()
        };
        let mut worst = 0.0f64;
        for (i, pos) in [
            [0.0, 70.0, 0.0],
            [-30.7, 151.6, -0.07],
            [250_000.3, 180.2, -730_111.6],
        ]
        .iter()
        .enumerate()
        {
            for k in 0..200 {
                let yaw = k as f64 * 0.37 + i as f64;
                let pitch = ((k * 7 % 31) as f64 / 31.0 - 0.5) * 3.0;
                let fwd = DVec3::new(
                    yaw.sin() * pitch.cos(),
                    pitch.sin(),
                    -yaw.cos() * pitch.cos(),
                );
                let eye = DVec3::from_array(*pos);
                // La projection du jeu : sans plan lointain, profondeur inversée.
                let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.05)
                    * Mat4::look_to_rh(eye.as_vec3(), fwd.as_vec3(), Vec3::Y);
                let right = fwd.cross(DVec3::Y).normalize();
                let up = right.cross(fwd);
                let t = (1.2f64 / 2.0).tan();
                for ndc in [[0.0, 0.0], [0.9, -0.8], [-1.0, 1.0], [0.3, 0.95]] {
                    let want =
                        (fwd + right * ndc[0] as f64 * t * 16.0 / 9.0 + up * ndc[1] as f64 * t)
                            .normalize();
                    let got = sky_dir(vp, ndc).as_dvec3();
                    worst = worst.max((got - want).length());
                }
            }
        }
        // Moins d'un centième de degré d'écart, partout.
        assert!(worst < 2e-4, "écart {worst}");
    }

    /// Les lumières retrouvent la position et la direction de chaque pixel depuis la
    /// caméra, sans inverser la matrice : exactes sous tous les angles, avec le décalage du
    /// TAA, même à 730 000 blocs de l'origine (le bug du ciel de la v108, revenu sur les
    /// projecteurs jusqu'en v174).
    #[test]
    fn the_light_pixels_are_exact_far_from_the_origin() {
        use glam::{DVec3, Mat4, Vec3, Vec4};
        let (fov, aspect, near) = (1.2f64, 16.0f64 / 9.0, 0.05f32);
        let (mut worst_dir, mut worst_pos, mut worst_ndc) = (0.0f64, 0.0f64, 0.0f64);
        for (i, pos) in [
            [0.0, 70.0, 0.0],
            [-30.7, 151.6, -0.07],
            [3_141.6, 64.2, -2_718.3],
            [250_000.3, 180.2, -730_111.6],
        ]
        .iter()
        .enumerate()
        {
            for k in 0..120 {
                let yaw = k as f64 * 0.37 + i as f64;
                let pitch = ((k * 7 % 31) as f64 / 31.0 - 0.5) * 3.0;
                let fwd = DVec3::new(
                    yaw.sin() * pitch.cos(),
                    pitch.sin(),
                    -yaw.cos() * pitch.cos(),
                );
                let eye = DVec3::from_array(*pos);
                // Comme `render_taa` : décalage du TAA appliqué après la projection.
                let (jx, jy) = ((k % 5) as f32 * 0.2 - 0.4, (k % 3) as f32 * 0.3 - 0.3);
                let shift =
                    Mat4::from_translation(Vec3::new(jx * 2.0 / 1600.0, -jy * 2.0 / 900.0, 0.0));
                let vp = shift
                    * Mat4::perspective_infinite_reverse_rh(fov as f32, aspect as f32, near)
                    * Mat4::look_to_rh(eye.as_vec3(), fwd.as_vec3(), Vec3::Y);
                let right = fwd.cross(DVec3::Y).normalize();
                let up = right.cross(fwd);
                let t = (fov / 2.0).tan();
                for ndc in [[0.0, 0.0], [0.9, -0.8], [-1.0, 1.0], [0.3, 0.95]] {
                    let ray = fwd + right * (ndc[0] * t * aspect) + up * (ndc[1] * t);
                    // Le pixel qui le montre, dans l'image décalée.
                    let ndc_j = [
                        ndc[0] as f32 + jx * 2.0 / 1600.0,
                        ndc[1] as f32 - jy * 2.0 / 900.0,
                    ];
                    let got = view_ray(vp, ndc_j).as_dvec3();
                    worst_dir = worst_dir.max((got.normalize() - ray.normalize()).length());
                    for dist in [0.3f64, 6.0, 90.0] {
                        // Profondeur enregistrée (Z inversé : proche / distance de vue).
                        let depth = (near as f64 / dist) as f32;
                        let off = view_ray(vp, ndc_j) * (vp.w_axis.z / depth);
                        let want = ray * dist;
                        worst_pos = worst_pos.max((off.as_dvec3() - want).length() / dist);
                        // Et dans l'autre sens : le point projeté depuis la caméra.
                        let c = eye_relative(vp) * Vec4::from((want.as_vec3(), 1.0));
                        let e = ((c.x / c.w) as f64 - ndc_j[0] as f64)
                            .abs()
                            .max(((c.y / c.w) as f64 - ndc_j[1] as f64).abs());
                        worst_ndc = worst_ndc.max(e);
                    }
                }
            }
        }
        // Moins d'un centième de degré, d'un dix-millième de la distance, d'un dixième de
        // pixel.
        assert!(worst_dir < 2e-4, "direction : écart {worst_dir}");
        assert!(worst_pos < 1e-4, "position : écart relatif {worst_pos}");
        assert!(worst_ndc < 1e-4, "écran : écart {worst_ndc}");
    }

    /// Note pour la suite : retrouver une direction ou une position avec l'inverse de la
    /// vue-projection fait tourner ou sauter l'image (projection sans plan lointain et
    /// grandes coordonnées). C'est arrivé au ciel (v108) puis aux projecteurs (v175) : ce
    /// test refuse que ça revienne, dans les shaders comme dans le code du jeu.
    #[test]
    fn nothing_rebuilds_the_view_with_the_inverse_matrix() {
        // Morceaux recollés : ce test ne doit pas se trouver lui-même.
        let inv_field = ["inv_", "view_proj"].concat();
        let inverse = [".inv", "erse()"].concat();
        let crates = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("..");
        let mut bad = Vec::new();
        let mut dirs = vec![crates];
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                let path = entry.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if path.is_dir() {
                    if name != "target" && !name.starts_with('.') {
                        dirs.push(path);
                    }
                    continue;
                }
                let wgsl = name.ends_with(".wgsl");
                if !wgsl && !name.ends_with(".rs") {
                    continue;
                }
                let text = std::fs::read_to_string(&path).unwrap();
                for (n, line) in text.lines().enumerate() {
                    let l = line.trim_start();
                    // Commentaires, et le champ des uniformes (déclaré et rempli pour leur
                    // disposition).
                    if l.starts_with("//") || l.starts_with(&format!("{inv_field}:")) {
                        continue;
                    }
                    let wrong = if wgsl {
                        l.contains(&inv_field)
                    } else {
                        l.contains(&inverse)
                            && ["view_proj", "jittered", "proj", "vp"]
                                .iter()
                                .any(|m| l.contains(m))
                    };
                    if wrong {
                        bad.push(format!("{}:{}: {l}", path.display(), n + 1));
                    }
                }
            }
        }
        assert!(
            bad.is_empty(),
            "Ne retrouve pas une direction ou une position avec l'inverse de la \
             vue-projection : la projection n'a pas de plan lointain et les coordonnées sont \
             grandes, les arrondis font tourner ou sauter l'image (ciel v108, projecteurs \
             v175). Pars des lignes de la matrice : `view_ray` / `eye_relative` (Rust), \
             `dl_view_ray` / `dl_view_offset` (dynlights.wgsl), `sky_dir` (world.wgsl).\n{}",
            bad.join("\n")
        );
    }

    /// Les variantes plus légères des shaders des lumières (constantes `override` fixées à
    /// la compilation) passent la traduction en HLSL de DirectX 12, comme sur le PC de
    /// Viendax : refusées, ce sont toutes les lumières qui seraient perdues.
    #[test]
    fn light_shader_variants_translate_to_hlsl() {
        use wgpu::naga;
        // Nom, source, constantes fixées.
        type Variant = (&'static str, String, &'static [(&'static str, f64)]);
        let cases: [Variant; 20] = [
            (
                "éclairage différé",
                lights::with_dynlights_glass(include_str!("shaders/dyn_deferred.wgsl")),
                &[],
            ),
            (
                "recomposition des rayons",
                include_str!("shaders/vl_composite.wgsl").to_string(),
                &[],
            ),
            (
                "éclairage différé (ombres nettes)",
                lights::with_dynlights_glass(include_str!("shaders/dyn_deferred.wgsl")),
                &[("DL_SOFT_SHADOWS", 0.0)],
            ),
            (
                "volumétrique",
                lights::with_dynlights(include_str!("shaders/volumetric.wgsl")),
                &[],
            ),
            (
                "volumétrique (sans bruit)",
                lights::with_dynlights(include_str!("shaders/volumetric.wgsl")),
                &[("VL_NOISE", 0.0)],
            ),
            (
                "monde éclairé",
                lights::with_dynlights(include_str!("shaders/world.wgsl")),
                &[],
            ),
            // (v512) Les blocs vus dans les miroirs : avec la teinte exacte du verre.
            (
                "monde éclairé (miroirs, verre exact)",
                lights::with_dynlights_glass(include_str!("shaders/world.wgsl")),
                &[],
            ),
            // (v199) Celui de tous les jours : ses translucides laissent leur face (eau).
            (
                "monde",
                lights::without_dynlights(include_str!("shaders/world.wgsl")),
                &[],
            ),
            // (v216) Ciel, foudre, pluie, flammes, fumée : refusés, on les perdrait.
            (
                "nuages",
                include_str!("shaders/sky_clouds.wgsl").to_string(),
                &[],
            ),
            (
                "éclairs",
                bolts::source(),
                &[],
            ),
            ("pluie", rain::source(), &[]),
            (
                "flammes",
                include_str!("shaders/flame.wgsl").to_string(),
                &[],
            ),
            (
                "explosions",
                include_str!("shaders/blast.wgsl").to_string(),
                &[],
            ),
            (
                "traces",
                include_str!("shaders/decal.wgsl").to_string(),
                &[],
            ),
            ("fumée", include_str!("shaders/smoke.wgsl").to_string(), &[]),
            (
                "copie à l'écran",
                include_str!("shaders/present.wgsl").to_string(),
                &[],
            ),
            // (v305) L'anticrénelage garde la teinte des couleurs trop fortes (`seen`). (La
            // boule de lumière, qui écrit maintenant son mouvement, est dans « éclairs » :
            // `bolts::source`.)
            (
                "anticrénelage",
                include_str!("shaders/taa.wgsl").to_string(),
                &[],
            ),
            // (v448) Et sa variante allégée (partie graphique intégrée).
            ("anticrénelage allégé", taa::light_source(), &[]),
            // (v506) L'écran vidéo, et la télé redessinée à la taille de l'écran.
            (
                "écran",
                include_str!("shaders/screen.wgsl").to_string(),
                &[],
            ),
            ("télé à la taille de l'écran", screen::native_source(), &[]),
        ];
        for (name, src, constants) in cases {
            let module = naga::front::wgsl::parse_str(&src)
                .unwrap_or_else(|e| panic!("{name} : {}", e.emit_to_string(&src)));
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name} : {e:?}"));
            let mut pc = naga::back::PipelineConstants::default();
            for (k, v) in constants {
                pc.insert(k.to_string(), *v);
            }
            let (module, info) =
                naga::back::pipeline_constants::process_overrides(&module, &info, &pc)
                    .unwrap_or_else(|e| panic!("{name} : {e:?}"));
            let options = naga::back::hlsl::Options {
                shader_model: naga::back::hlsl::ShaderModel::V5_1,
                fake_missing_bindings: true,
                ..Default::default()
            };
            let mut out = String::new();
            naga::back::hlsl::Writer::new(&mut out, &options)
                .write(&module, &info, None)
                .unwrap_or_else(|e| panic!("{name} : {e:?}"));
            let least = if name == "copie à l'écran" { 500 } else { 1000 };
            assert!(out.len() > least, "{name}");
        }
    }

    /// (v483) Aucun champ d'entrée ou de sortie d'un shader (`@location`, `@builtin`) ne porte
    /// un nom réservé du C++ ou de Metal : naga 25 recopie ces noms tels quels dans le shader
    /// pour Metal (iPhone, Mac), qui ne compile plus. C'était `short` dans world.wgsl jusqu'à la
    /// v482 (« 'user' attribute cannot be applied to types » : écran noir sur iPhone).
    #[test]
    fn shader_varyings_avoid_metal_reserved_words() {
        // Les mots-clés du C++ (et leurs formes alternatives), puis ceux de Metal (espaces
        // d'adresse, fonctions d'entrée, types).
        const RESERVED: &str = "alignas alignof and and_eq asm assert auto bitand bitor bool \
            break case catch char char16_t char32_t class compl const const_cast constexpr \
            continue decltype default delete do double dynamic_cast else enum explicit export \
            extern false float for friend goto if inline int long mutable namespace new noexcept \
            not not_eq nullptr operator or or_eq private protected public register \
            reinterpret_cast return short signed sizeof static static_assert static_cast struct \
            switch template this thread_local throw true try typedef typeid typename union \
            unsigned using virtual void volatile wchar_t while xor xor_eq constant device \
            fragment half kernel metal object_data ptrdiff_t ray_data sampler size_t texture \
            thread threadgroup threadgroup_imageblock uchar uint ulong ushort vertex visible";
        /// Noms des champs et paramètres annotés `@location(…)` ou `@builtin(…)` d'un shader.
        fn varying_names(src: &str) -> Vec<String> {
            let code: String = src
                .lines()
                .map(|l| l.split("//").next().unwrap_or(""))
                .collect::<Vec<_>>()
                .join("\n");
            let b = code.as_bytes();
            let mut names = Vec::new();
            for start in ["@location(", "@builtin("] {
                for (at, _) in code.match_indices(start) {
                    let mut i = at;
                    // Les attributs (`@nom` ou `@nom(…)`), puis le nom, puis `:`.
                    loop {
                        while i < b.len() && b[i].is_ascii_whitespace() {
                            i += 1;
                        }
                        if i >= b.len() || b[i] != b'@' {
                            break;
                        }
                        i += 1;
                        while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                            i += 1;
                        }
                        if i < b.len() && b[i] == b'(' {
                            let mut depth = 0;
                            while i < b.len() {
                                match b[i] {
                                    b'(' => depth += 1,
                                    b')' => depth -= 1,
                                    _ => {}
                                }
                                i += 1;
                                if depth == 0 {
                                    break;
                                }
                            }
                        }
                    }
                    let from = i;
                    while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                        i += 1;
                    }
                    let name = &code[from..i];
                    while i < b.len() && b[i].is_ascii_whitespace() {
                        i += 1;
                    }
                    if !name.is_empty() && i < b.len() && b[i] == b':' {
                        names.push(name.to_string());
                    }
                }
            }
            names
        }
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/shaders");
        let mut seen = 0;
        let mut bad = Vec::new();
        for entry in std::fs::read_dir(&dir).expect("dossier des shaders") {
            let path = entry.expect("shader").path();
            if path.extension().is_none_or(|e| e != "wgsl") {
                continue;
            }
            let src = std::fs::read_to_string(&path).expect("shader lisible");
            for name in varying_names(&src) {
                seen += 1;
                if RESERVED.split_whitespace().any(|w| w == name) {
                    let file = path.file_name().unwrap_or_default().to_string_lossy();
                    bad.push(format!("{file} : {name}"));
                }
            }
        }
        // Le relevé lit bien les champs (des centaines dans les shaders du jeu).
        assert!(seen > 100, "seulement {seen} champs lus");
        assert!(bad.is_empty(), "noms réservés pour Metal : {bad:?}");
        // Et il aurait vu l'ancien nom.
        assert_eq!(
            varying_names("struct V { @location(4) @interpolate(flat) short: u32, };"),
            ["short"]
        );
    }

    #[test]
    fn shaders_are_valid() {
        use wgpu::naga;
        for (name, src) in [
            (
                "world",
                lights::with_dynlights(include_str!("shaders/world.wgsl")),
            ),
            // (v512) Les blocs vus dans les miroirs (`spawn_planar_lit`).
            (
                "world (miroirs, verre exact)",
                lights::with_dynlights_glass(include_str!("shaders/world.wgsl")),
            ),
            ("entity", lights::with_dynlights(&entity::entity_wgsl())),
            // Shaders de tous les jours (sans le code des lumières de l'éditeur).
            (
                "world (sans lumières)",
                lights::without_dynlights(include_str!("shaders/world.wgsl")),
            ),
            (
                "entity (sans lumières)",
                lights::without_dynlights(&entity::entity_wgsl()),
            ),
            (
                "joueurs",
                lights::without_dynlights(&entity::players_wgsl()),
            ),
            (
                "volumetric",
                lights::with_dynlights(include_str!("shaders/volumetric.wgsl")),
            ),
            (
                "dyn_deferred",
                lights::with_dynlights_glass(include_str!("shaders/dyn_deferred.wgsl")),
            ),
            (
                "viewmodel",
                include_str!("shaders/viewmodel.wgsl").to_string(),
            ),
            (
                "bras (sans lumières)",
                include_str!("shaders/viewmodel_arm.wgsl").to_string(),
            ),
            (
                "bras (lumières)",
                lights::with_dynlights(&format!(
                    "{}\n{}",
                    include_str!("shaders/viewmodel_arm.wgsl"),
                    include_str!("shaders/viewmodel_arm_lit.wgsl")
                )),
            ),
            ("smoke", include_str!("shaders/smoke.wgsl").to_string()),
            (
                "shadow_bake",
                include_str!("shaders/shadow_bake.wgsl").to_string(),
            ),
            (
                "vl_composite",
                include_str!("shaders/vl_composite.wgsl").to_string(),
            ),
            (
                "sous l'eau",
                include_str!("shaders/underwater.wgsl").to_string(),
            ),
            (
                "nuages",
                include_str!("shaders/sky_clouds.wgsl").to_string(),
            ),
            ("éclairs", bolts::source()),
            ("pluie", rain::source()),
            ("flammes", include_str!("shaders/flame.wgsl").to_string()),
            ("explosions", include_str!("shaders/blast.wgsl").to_string()),
            ("traces", include_str!("shaders/decal.wgsl").to_string()),
            ("écran", include_str!("shaders/screen.wgsl").to_string()),
            // (v506) La télé à la taille de l'écran (screen.wgsl suivi de screen_native.wgsl).
            ("télé à la taille de l'écran", screen::native_source()),
        ] {
            let src = src.as_str();
            let module = naga::front::wgsl::parse_str(src)
                .unwrap_or_else(|e| panic!("{name}: {}", e.emit_to_string(src)));
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{name}: {e:?}"));
            // Les liaisons des lumières (7 à 13 du groupe 0) ne sont visibles que des pixels :
            // un sommet qui les lit fait refuser le pipeline à l'exécution.
            for (i, ep) in module.entry_points.iter().enumerate() {
                if ep.stage != naga::ShaderStage::Vertex {
                    continue;
                }
                let fi = info.get_entry_point(i);
                for (h, var) in module.global_variables.iter() {
                    if fi[h].is_empty() {
                        continue;
                    }
                    if let Some(b) = &var.binding {
                        assert!(
                            !(b.group == 0
                                && ((7..=13).contains(&b.binding)
                                    || (16..=21).contains(&b.binding))),
                            "{name} : le sommet {} lit la liaison {} des lumières",
                            ep.name,
                            b.binding
                        );
                    }
                }
            }
            drop(info);
            if name.starts_with("world") {
                let g = module
                    .types
                    .iter()
                    .find(|(_, t)| t.name.as_deref() == Some("Globals"))
                    .unwrap();
                let size = g.1.inner.size(module.to_ctx());
                assert_eq!(size as usize, std::mem::size_of::<Globals>());
            }
            if name.ends_with("(sans lumières)") {
                for (_, v) in module.global_variables.iter() {
                    let b = v.binding.as_ref().map_or(0, |b| b.binding);
                    assert!(
                        !(7..=13).contains(&b),
                        "{name} : liaison {b} des lumières utilisée"
                    );
                }
            }
        }
    }

    #[test]
    fn frustum_culls_boxes_behind_camera() {
        let proj = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, 0.1);
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        let pl = frustum_planes(proj * view);
        assert!(aabb_visible(
            &pl,
            Vec3::new(-1.0, -1.0, -11.0),
            Vec3::new(1.0, 1.0, -9.0)
        ));
        assert!(!aabb_visible(
            &pl,
            Vec3::new(-1.0, -1.0, 9.0),
            Vec3::new(1.0, 1.0, 11.0)
        ));
        assert!(!aabb_visible(
            &pl,
            Vec3::new(100.0, -1.0, -11.0),
            Vec3::new(102.0, 1.0, -9.0)
        ));
    }
}

impl Renderer {
    /// Écrans vidéo posés dans le monde : numéro et emplacement (aucun : liste vide).
    pub fn set_screens(&mut self, anchors: &[(u32, ScreenAnchor)]) {
        self.screen.set_anchors(anchors);
    }

    /// Image de l'écran `id` (BGRA 8 bits), envoyée à la carte seulement si `version`
    /// change. (v439) Partagée avec le jeu, sans copie (voir `Screens::set_frame`).
    pub fn set_screen_frame(
        &mut self,
        id: u32,
        version: u64,
        width: u32,
        height: u32,
        pixels: &std::sync::Arc<Vec<u8>>,
    ) {
        self.screen.set_frame(
            &self.device,
            &self.queue,
            id,
            version,
            width,
            height,
            pixels,
        );
    }
}
