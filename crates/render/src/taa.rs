//! Anticrénelage temporel (TAA), écrit pour Minelib.
//!
//! 1. La scène est dessinée hors écran avec un décalage sous-pixel différent à chaque image
//!    (suite de Halton), plus un tampon de vecteurs de mouvement.
//! 2. Passe de résolution : mélange avec l'historique reprojeté (voir `shaders/taa.wgsl`).
//!    Deux images d'historique servent alternativement de lecture et d'écriture.
//! 3. Copie à l'écran avec un léger renforcement de netteté, puis l'interface par-dessus.

use crate::DEPTH_FORMAT;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
pub const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// (v371) Mélange d'une lumière ajoutée à l'image du monde sans profondeur à elle (les rayons
/// des lumières, les boules de lumière) : la couleur s'ajoute, et l'alpha garde la plus grande
/// des marques (`light_mark` des shaders : 1 + la lumière ajoutée ; le monde écrit au plus 1).
/// L'anticrénelage y lit la part de cette lumière dans le pixel (taa.wgsl, `light_share`) :
/// elle n'a pas le mouvement de ce qu'il y a derrière elle, et traînait quand la caméra se
/// déplace vite.
pub const LIGHT_LAYER: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Max,
    },
};
/// (v199) Ce que les translucides (eau, verre, glace) laissent pour l'éclairage différé de
/// leur face : profondeur, albédo, normale et poids (voir `fs_water`, dyn_deferred.wgsl).
pub const WATER_GB_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Uint;

/// Cibles en plus de la couleur et du mouvement.
#[derive(Clone, Copy)]
pub(crate) enum Extra {
    /// Passe des opaques : albédo et surface (éclairage différé).
    Gbuffer(wgpu::ColorWrites),
    /// (v199) Passe des translucides : la face pour l'éclairage différé de l'eau.
    Water(wgpu::ColorWrites),
}
/// Ce que le monde opaque laisse pour l'éclairage différé des lumières dynamiques (voir
/// `shaders/gbuffer.wgsl`) : albédo et brillance, normale et poids.
pub const GB_ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;
pub const GB_SURF_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;
/// Part de l'image courante dans le mélange (le reste vient de l'historique).
const BLEND: f32 = 0.1;
/// Longueur de la séquence de décalages.
const PHASES: u32 = 8;

/// (v374) « Le monde entier peut vibrer légèrement » : cases de l'écran (colonnes, lignes) dont
/// l'anticrénelage sait depuis combien d'images la scène y a changé (`Taa::mark`,
/// `Taa::tile_age`). Avant, un seul drapeau pour tout l'écran : un chunk remaillé ou une
/// lumière réglée n'importe où (derrière soi, à 200 blocs) faisait traiter toute l'image
/// « comme en mouvement » pendant 8 images et repartir la moyenne de zéro ; à 144 images par
/// seconde et dix maillages par seconde, plus de la moitié du temps. Tant que la moyenne est
/// courte, le décalage sous-pixel se voit : chaque bord ondule de 8 à 13 % de son contraste, 18
/// fois par seconde (1 à 2 % une fois la moyenne posée).
pub const TILES: (usize, usize) = (16, 9);
/// (v374) Âge d'une case où rien n'a changé depuis longtemps (images).
pub const TILE_OLD: u16 = 255;

#[repr(C)]
#[derive(Copy, Clone, bytemuck::Pod, bytemuck::Zeroable)]
struct Params {
    size: [f32; 4],
    still: [f32; 4],
    /// xy = taille de l'image du monde (échelle de rendu), z = échelle, w = 0.
    internal: [f32; 4],
    /// xy = décalage sous-pixel de cette image (pixels du monde).
    jitter: [f32; 4],
    /// (v374) Par case de l'écran (`TILES`, ligne par ligne) : images écoulées depuis que la
    /// scène y a changé (`TILE_OLD` : rien depuis longtemps).
    tiles: [[f32; 4]; TILES.0 * TILES.1 / 4],
}

pub struct Targets {
    /// Taille de l'écran (historique) ; `internal` : celle du monde dessiné.
    pub size: (u32, u32),
    pub internal: (u32, u32),
    /// Change à chaque fois que les images sont recréées (liaisons qui les lisent à refaire).
    pub generation: u64,
    pub color_view: wgpu::TextureView,
    pub motion_view: wgpu::TextureView,
    /// Albédo et surface (éclairage différé des lumières dynamiques).
    pub gbuf_views: [wgpu::TextureView; 2],
    /// (v199) Face translucide de chaque pixel pour l'éclairage différé de l'eau (effacée à
    /// chaque image par la passe des translucides).
    pub water_view: wgpu::TextureView,
    /// Profondeurs en alternance : la scène écrit `depth_views[i]` pendant que l'image
    /// précédente reste lisible dans l'autre (plus de copie de la profondeur à chaque image).
    pub depth_views: [wgpu::TextureView; 2],
    history_views: [wgpu::TextureView; 2],
    /// Résolution qui écrit l'historique `i` en lisant l'autre.
    resolve_groups: [wgpu::BindGroup; 2],
    present_groups: [wgpu::BindGroup; 2],
}

pub struct Taa {
    /// Blocs, miroirs, translucides : prêts un peu après le lancement.
    pub heavy: crate::lazy::Lazy<Heavy>,
    pub sky: wgpu::RenderPipeline,
    pub outline: wgpu::RenderPipeline,
    resolve: wgpu::RenderPipeline,
    resolve_layout: wgpu::BindGroupLayout,
    present: wgpu::RenderPipeline,
    present_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    params: wgpu::Buffer,
    pub targets: Option<Targets>,
    frame: u32,
    /// Nombre d'images depuis que la caméra ne bouge plus.
    pub still_frames: u32,
    /// (v384) Pareil, en comptant immobile la caméra qui n'a bougé que de l'arrondi de sa
    /// position (voir `rounding_only`) : c'est lui qui règle la moyenne.
    calm_frames: u32,
    /// (v374) Cases de l'écran marquées à cette image (`mark`) : pour le journal d'essai.
    pub marked: u32,
    /// (v374) Par case de l'écran (`TILES`, ligne par ligne) : images écoulées depuis que la
    /// scène y a changé (chunk remaillé, lumière réglée, carte d'ombre refaite).
    pub tile_age: [u16; TILES.0 * TILES.1],
    /// (v268) Pas de la caméra depuis l'image d'avant, rapporté au plan proche (blocs / 0,05),
    /// et angle dont elle a tourné (rad) : marge de la comparaison des profondeurs (taa.wgsl,
    /// `conf`). Zéro : immobile.
    pub cam_step: f32,
    pub cam_turn: f32,
    /// Historique écrit à la dernière résolution.
    written: usize,
    /// Vue-projection sans décalage de l'image précédente.
    pub prev_view_proj: Option<glam::Mat4>,
    /// (v254) Et sa caméra : les shaders la reçoivent comptée depuis celle d'aujourd'hui.
    pub prev_eye: Option<glam::Vec3>,
    pub reset: bool,
    /// (v448) Anticrénelage allégé demandé (voir `fs_resolve` et `set_light`), et sa variante
    /// du pipeline, compilée à la première demande.
    light: bool,
    resolve_light: Option<wgpu::RenderPipeline>,
}

/// (v384) La caméra, depuis l'image d'avant (vue-projection `prev`, œil `prev_eye`), n'a-t-elle
/// bougé que de l'arrondi de sa position (`step`, `turn` : `camera_motion` de lib.rs) ?
///
/// « Il reste encore des vibrations possibles sous certains angles » (sa lumière violette dans
/// le bloc de feuillage, vue d'en dessous). Le jeu montre la position du joueur entre ses deux
/// derniers pas (`a·p + (1 − a)·q` : pas toujours p au dernier chiffre près quand q = p) :
/// immobile, selon l'endroit où l'on est, l'œil bougeait d'un dernier chiffre une image sur
/// deux ou trois (sous llvmpipe, sa scène vue de six endroits sous le bloc : quatre fois sur
/// six). L'anticrénelage croyait la caméra en mouvement et ne posait jamais sa moyenne (une
/// image nouvelle sur 9 ou 10 au lieu de 1 sur 64) : les bords des trous du feuillage devant
/// la lumière scintillaient au rythme du décalage sous-pixel (écart d'une image à l'autre
/// jusqu'à 247 sur 255 au bord d'un trou). Immobile : un pas de moins de quatre derniers
/// chiffres de la position, sans avoir tourné (le même angle que celui d'une vue avec
/// elle-même, l'arrondi du calcul compris).
pub fn rounding_only(prev: glam::Mat4, prev_eye: glam::Vec3, step: f32, turn: f32) -> bool {
    let noise = 4.0 * prev_eye.abs().max_element().max(1.0) * f32::EPSILON;
    step * crate::NEAR <= noise && turn <= self_turn(prev)
}

/// (v384) Angle (rad) que `camera_motion` (lib.rs) trouve entre une vue et elle-même : zéro, ou
/// l'arrondi de son calcul (un vecteur unitaire par lui-même : un peu moins que 1).
fn self_turn(m: glam::Mat4) -> f32 {
    let f = glam::Vec3::new(m.x_axis.w, m.y_axis.w, m.z_axis.w).normalize_or_zero();
    f.dot(f).clamp(-1.0, 1.0).acos()
}

/// (v374) Cases de l'écran (`TILES` : colonnes, lignes) que touche un rectangle de l'écran
/// (0 … 1, y vers le bas : x0, y0, x1, y1).
pub fn tiles_of(
    rect: [f32; 4],
) -> (
    std::ops::RangeInclusive<usize>,
    std::ops::RangeInclusive<usize>,
) {
    let cell = |v: f32, n: usize| ((v.clamp(0.0, 1.0) * n as f32) as usize).min(n - 1);
    (
        cell(rect[0], TILES.0)..=cell(rect[2], TILES.0),
        cell(rect[1], TILES.1)..=cell(rect[3], TILES.1),
    )
}

/// Suite de Halton (bases 2 et 3) : décalages bien répartis dans le pixel, dans [-0,5 ; 0,5].
pub fn halton_jitter(index: u32) -> (f32, f32) {
    fn halton(mut i: u32, base: u32) -> f32 {
        let (mut f, mut r) = (1.0f32, 0.0f32);
        while i > 0 {
            f /= base as f32;
            r += f * (i % base) as f32;
            i /= base;
        }
        r
    }
    (halton(index + 1, 2) - 0.5, halton(index + 1, 3) - 0.5)
}

fn tex_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

/// (v448) La ligne de taa.wgsl qui choisit l'anticrénelage complet, et le shader de la
/// variante allégée (la même source, cette ligne changée).
const LIGHT_OFF: &str = "\nconst LIGHT: bool = false;\n";

pub(crate) fn light_source() -> String {
    include_str!("shaders/taa.wgsl").replacen(LIGHT_OFF, "\nconst LIGHT: bool = true;\n", 1)
}

fn fullscreen(
    device: &wgpu::Device,
    label: &str,
    shader: &wgpu::ShaderModule,
    fs: &str,
    bgl: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    with_depth: bool,
) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: &[bgl],
        push_constant_ranges: &[],
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: Default::default(),
        // L'interface est dessinée dans la passe de copie (elle attend une profondeur).
        depth_stencil: with_depth.then(|| wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: false,
            depth_compare: wgpu::CompareFunction::Always,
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
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview: None,
        cache: None,
    })
}

/// Pipelines lourds du monde (shader complet).
pub struct Heavy {
    pub block: wgpu::RenderPipeline,
    pub reflective: wgpu::RenderPipeline,
    pub translucent: wgpu::RenderPipeline,
    /// (v202) Translucides sans le code du raytracing, quand il est coupé (anticrénelage
    /// seulement) : même image, plus léger pour la carte.
    pub translucent_flat: Option<wgpu::RenderPipeline>,
}

/// Un pipeline du monde qui écrit la couleur et le mouvement (TAA), et, dans la passe des
/// opaques, l'albédo et la surface (`gbuffer` : ce qu'il en écrit).
#[allow(clippy::too_many_arguments)]
fn world_pipeline(
    device: &wgpu::Device,
    world_layout: &wgpu::PipelineLayout,
    world_shader: &wgpu::ShaderModule,
    label: &str,
    vs: &str,
    fs: &str,
    buffers: &[wgpu::VertexBufferLayout],
    cull: Option<wgpu::Face>,
    depth_write: bool,
    compare: wgpu::CompareFunction,
    blend: Option<wgpu::BlendState>,
    motion_writes: wgpu::ColorWrites,
    extra: Option<Extra>,
) -> wgpu::RenderPipeline {
    // (v290) Translucides (`Extra::Water`) : leur mouvement est mêlé à celui de ce qui est
    // derrière, à la part que donne le shader (`translucent_out` de world.wgsl : rien quand
    // la face est immobile à l'écran, pour ne pas effacer celui d'un mob qui passe derrière).
    // (Pas le contour du bloc visé, qui n'écrit pas de mouvement et n'en sort que deux
    // composantes.)
    let mixed = matches!(extra, Some(Extra::Water(_))) && !motion_writes.is_empty();
    let motion_blend = mixed.then_some(wgpu::BlendState {
        color: wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::SrcAlpha,
            dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
            operation: wgpu::BlendOperation::Add,
        },
        alpha: wgpu::BlendComponent::REPLACE,
    });
    let mut targets = vec![
        Some(wgpu::ColorTargetState {
            format: COLOR_FORMAT,
            blend,
            write_mask: wgpu::ColorWrites::ALL,
        }),
        Some(wgpu::ColorTargetState {
            format: MOTION_FORMAT,
            blend: motion_blend,
            write_mask: motion_writes,
        }),
    ];
    match extra {
        Some(Extra::Gbuffer(mask)) => {
            for format in [GB_ALBEDO_FORMAT, GB_SURF_FORMAT] {
                targets.push(Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: mask,
                }));
            }
        }
        Some(Extra::Water(mask)) => targets.push(Some(wgpu::ColorTargetState {
            format: WATER_GB_FORMAT,
            blend: None,
            write_mask: mask,
        })),
        None => {}
    }
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(world_layout),
        vertex: wgpu::VertexState {
            module: world_shader,
            entry_point: Some(vs),
            compilation_options: Default::default(),
            buffers,
        },
        primitive: wgpu::PrimitiveState {
            topology: if vs == "vs_outline" {
                wgpu::PrimitiveTopology::LineList
            } else {
                wgpu::PrimitiveTopology::TriangleList
            },
            cull_mode: cull,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: depth_write,
            depth_compare: compare,
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: world_shader,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &targets,
        }),
        multiview: None,
        cache: None,
    })
}

/// Blocs, miroirs (passe des opaques : ils laissent aussi albédo et surface pour
/// l'éclairage différé), translucides (passe suivante, à deux cibles), compilés en parallèle.
pub(crate) fn build_heavy(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
) -> Heavy {
    let all = wgpu::ColorWrites::ALL;
    let back = Some(wgpu::Face::Back);
    let mk = |label: &str, fs: &str| {
        block_pipeline(
            device,
            layout,
            shader,
            label,
            fs,
            back,
            true,
            None,
            all,
            Some(Extra::Gbuffer(all)),
        )
    };
    std::thread::scope(|sc| {
        let block = sc.spawn(|| mk("blocs (TAA)", "fs_block_fast_mv"));
        let reflective = sc.spawn(|| mk("reflets (TAA)", "fs_block_mv"));
        let translucent = sc.spawn(|| {
            translucent_pipeline(
                device,
                layout,
                shader,
                "translucide (TAA)",
                "fs_block_translucent_mv",
            )
        });
        let translucent_flat = sc.spawn(|| {
            translucent_pipeline(
                device,
                layout,
                shader,
                "translucide sans raytracing (TAA)",
                "fs_block_translucent_flat_mv",
            )
        });
        Heavy {
            block: block.join().expect("pipeline des blocs (TAA)"),
            reflective: reflective.join().expect("pipeline réfléchissant (TAA)"),
            translucent: translucent.join().expect("pipeline translucide (TAA)"),
            translucent_flat: Some(translucent_flat.join().expect("pipeline translucide (TAA)")),
        }
    })
}

/// Translucides (eau, glace, verre teinté) : couleur mélangée. (v268) Leur mouvement remplace
/// celui de ce qui est derrière (`translucent_out` de world.wgsl : avant, il était gardé, et un
/// amas de verre devant le ciel s'étalait en se déplaçant). (v290) Sauf quand la face est
/// immobile à l'écran : celui de derrière reste (un mob derrière une vitre traînait). (v199) Ils laissent aussi leur face
/// (profondeur, albédo, normale, poids) : les lumières dynamiques y sont ajoutées après coup,
/// comme sur l'opaque.
fn translucent_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    label: &str,
    fs: &str,
) -> wgpu::RenderPipeline {
    block_pipeline(
        device,
        layout,
        shader,
        label,
        fs,
        None,
        false,
        Some(wgpu::BlendState::ALPHA_BLENDING),
        wgpu::ColorWrites::ALL,
        Some(Extra::Water(wgpu::ColorWrites::ALL)),
    )
}

#[allow(clippy::too_many_arguments)]
fn block_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    label: &str,
    fs: &str,
    cull: Option<wgpu::Face>,
    depth_write: bool,
    blend: Option<wgpu::BlendState>,
    motion_writes: wgpu::ColorWrites,
    extra: Option<Extra>,
) -> wgpu::RenderPipeline {
    let vertex_layout = crate::world_vertex_layout();
    world_pipeline(
        device,
        layout,
        shader,
        label,
        "vs_block",
        fs,
        std::slice::from_ref(&vertex_layout),
        cull,
        depth_write,
        wgpu::CompareFunction::Greater, // Z inversé
        blend,
        motion_writes,
        extra,
    )
}

impl Taa {
    pub fn new(
        device: &wgpu::Device,
        world_layout: &wgpu::PipelineLayout,
        world_shader: &wgpu::ShaderModule,
        surface_format: wgpu::TextureFormat,
    ) -> Self {
        // Shaders lourds du monde : compilés en parallèle sur des fils à part (plusieurs
        // secondes chacun sous DirectX), sans retarder l'ouverture du jeu. Les menus n'en
        // ont pas besoin ; le monde s'affiche dès qu'ils sont prêts.
        let heavy = {
            let (device, layout, shader) =
                (device.clone(), world_layout.clone(), world_shader.clone());
            crate::lazy::Lazy::spawn("shaders du monde (TAA)", move || {
                let t0 = std::time::Instant::now();
                let out = build_heavy(&device, &layout, &shader);
                log::info!(
                    "shaders du monde (TAA) compilés en {:.1} s (en tâche de fond ; {})",
                    t0.elapsed().as_secs_f32(),
                    crate::cache_note()
                );
                // (v295) Pour la barre de l'écran de chargement des prochains lancements.
                crate::compile_time::record(
                    crate::compile_time::WORLD,
                    t0.elapsed().as_secs_f32(),
                );
                out
            })
        };
        // (v203) Dessiné après les opaques, seulement là où rien ne l'a été : sa profondeur
        // (0, l'infini) ne passe le test « supérieur ou égal » que sur la valeur effacée.
        // Plus calculé sous tout le monde.
        let sky = world_pipeline(
            device,
            world_layout,
            world_shader,
            "ciel (TAA)",
            "vs_sky",
            "fs_sky_mv",
            &[],
            None,
            false,
            wgpu::CompareFunction::GreaterEqual,
            None,
            wgpu::ColorWrites::ALL,
            // Dans la passe des opaques : rien pour l'éclairage différé (le ciel n'en prend pas).
            Some(Extra::Gbuffer(wgpu::ColorWrites::empty())),
        );
        let outline = world_pipeline(
            device,
            world_layout,
            world_shader,
            "contour (TAA)",
            "vs_outline",
            "fs_outline_mv",
            &[],
            None,
            false,
            wgpu::CompareFunction::GreaterEqual,
            Some(wgpu::BlendState::ALPHA_BLENDING),
            wgpu::ColorWrites::empty(),
            // Passe des translucides : rien pour l'eau.
            Some(Extra::Water(wgpu::ColorWrites::empty())),
        );
        let float = wgpu::TextureSampleType::Float { filterable: true };
        let resolve_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("TAA"),
            entries: &[
                tex_entry(0, float),
                tex_entry(1, float),
                tex_entry(2, wgpu::TextureSampleType::Depth),
                tex_entry(3, float),
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                tex_entry(6, wgpu::TextureSampleType::Depth),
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
        let present_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("copie TAA"),
            entries: &[tex_entry(0, float)],
        });
        let taa_shader = crate::shader_module(device, wgpu::include_wgsl!("shaders/taa.wgsl"));
        let present_shader =
            crate::shader_module(device, wgpu::include_wgsl!("shaders/present.wgsl"));
        let resolve = fullscreen(
            device,
            "TAA",
            &taa_shader,
            "fs_resolve",
            &resolve_layout,
            COLOR_FORMAT,
            false,
        );
        let present = fullscreen(
            device,
            "copie TAA",
            &present_shader,
            "fs_present",
            &present_layout,
            surface_format,
            true,
        );
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("TAA"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("TAA"),
            size: std::mem::size_of::<Params>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            heavy,
            sky,
            outline,
            resolve,
            resolve_layout,
            present,
            present_layout,
            sampler,
            params,
            targets: None,
            frame: 0,
            written: 0,
            still_frames: 0,
            calm_frames: 0,
            marked: 0,
            tile_age: [TILE_OLD; TILES.0 * TILES.1],
            cam_step: 0.0,
            cam_turn: 0.0,
            prev_view_proj: None,
            prev_eye: None,
            reset: true,
            light: false,
            resolve_light: None,
        }
    }

    /// (v448) Anticrénelage allégé ou complet (`Renderer::set_aa_economy`). La variante allégée
    /// est le même shader avec `LIGHT` à `true`, compilée la première fois qu'elle est
    /// demandée : une carte dédiée ne la compile jamais et garde le code d'avant.
    pub fn set_light(&mut self, device: &wgpu::Device, on: bool) {
        self.light = on;
        if on && self.resolve_light.is_none() {
            let module = crate::shader_module(
                device,
                wgpu::ShaderModuleDescriptor {
                    label: Some("shaders/taa.wgsl (allégé)"),
                    source: wgpu::ShaderSource::Wgsl(light_source().into()),
                },
            );
            self.resolve_light = Some(fullscreen(
                device,
                "TAA allégé",
                &module,
                "fs_resolve",
                &self.resolve_layout,
                COLOR_FORMAT,
                false,
            ));
        }
    }

    /// (Re)crée les images si la taille de la fenêtre ou l'échelle de rendu a changé.
    pub fn prepare(&mut self, device: &wgpu::Device, size: (u32, u32), scale: f32) {
        let internal = (
            ((size.0 as f32 * scale).round() as u32).max(1),
            ((size.1 as f32 * scale).round() as u32).max(1),
        );
        if self
            .targets
            .as_ref()
            .is_some_and(|t| t.size == size && t.internal == internal)
        {
            return;
        }
        // Monde (couleur, mouvement, profondeur) à l'échelle de rendu ; historique à l'écran.
        let raw = |label: &str, format, usage| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: internal.0,
                    height: internal.1,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage,
                view_formats: &[],
            })
        };
        let tex_at = |label: &str, format, usage, sz: (u32, u32)| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: sz.0,
                        height: sz.1,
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
        let rt = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let tex = |label: &str, format, usage| tex_at(label, format, usage, internal);
        let color_view = tex("couleur (TAA)", COLOR_FORMAT, rt);
        let motion_view = tex("mouvement", MOTION_FORMAT, rt);
        let gbuf_views = [
            tex("albédo (éclairage différé)", GB_ALBEDO_FORMAT, rt),
            tex("surface (éclairage différé)", GB_SURF_FORMAT, rt),
        ];
        let water_view = tex("eau (éclairage différé)", WATER_GB_FORMAT, rt);
        let depth_views = [
            raw("profondeur (TAA) 0", DEPTH_FORMAT, rt).create_view(&Default::default()),
            raw("profondeur (TAA) 1", DEPTH_FORMAT, rt).create_view(&Default::default()),
        ];
        let history_views = [
            tex_at("historique 0", COLOR_FORMAT, rt, size),
            tex_at("historique 1", COLOR_FORMAT, rt, size),
        ];
        // Écrire l'historique `write` : lire l'autre historique, la profondeur de cette image
        // (`depth_views[write]`) et celle de l'image précédente (l'autre).
        let resolve_group = |write: usize| {
            let read = 1 - write;
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("TAA"),
                layout: &self.resolve_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&color_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(&motion_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&depth_views[write]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&history_views[read]),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: self.params.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: wgpu::BindingResource::TextureView(&depth_views[read]),
                    },
                ],
            })
        };
        let resolve_groups = [resolve_group(0), resolve_group(1)];
        let present_group = |i: usize| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("copie TAA"),
                layout: &self.present_layout,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&history_views[i]),
                }],
            })
        };
        let present_groups = [present_group(0), present_group(1)];
        static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        self.targets = Some(Targets {
            size,
            internal,
            generation: GENERATION.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
            color_view,
            motion_view,
            gbuf_views,
            water_view,
            depth_views,
            history_views,
            resolve_groups,
            present_groups,
        });
        self.reset = true;
    }

    /// Décalage sous-pixel de cette image (pixels du monde, y vers le bas). Avec une échelle
    /// de rendu réduite, la séquence est plus longue : chaque pixel de l'écran finit par être
    /// couvert par des échantillons du monde.
    pub fn jitter(&self) -> (f32, f32) {
        let scaled = self.targets.as_ref().is_some_and(|t| t.internal != t.size);
        halton_jitter(self.frame % if scaled { PHASES * 4 } else { PHASES })
    }

    /// (v374) La scène a changé dans ce rectangle de l'écran (0 … 1, y vers le bas : x0, y0, x1,
    /// y1) : ses cases repartent de zéro (voir `TILES`).
    pub fn mark(&mut self, rect: [f32; 4]) {
        let (xs, ys) = tiles_of(rect);
        for y in ys {
            for x in xs.clone() {
                self.tile_age[y * TILES.0 + x] = 0;
                self.marked += 1;
            }
        }
    }

    /// (v374) La scène a changé partout (un réglage des lumières, par exemple).
    pub fn mark_all(&mut self) {
        self.tile_age = [0; TILES.0 * TILES.1];
        self.marked += (TILES.0 * TILES.1) as u32;
    }

    /// Passe de résolution : écrit le nouvel historique.
    pub fn resolve(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        let Some(t) = &self.targets else { return };
        let write = (self.frame % 2) as usize;
        let reset = std::mem::take(&mut self.reset);
        // (v384) Une caméra qui n'a bougé que de l'arrondi de sa position est immobile.
        let calm = self.still_frames > 0
            || self
                .prev_view_proj
                .zip(self.prev_eye)
                .is_some_and(|(m, e)| rounding_only(m, e, self.cam_step, self.cam_turn));
        self.calm_frames = if calm {
            self.calm_frames.saturating_add(1)
        } else {
            0
        };
        let (step, turn) = if calm {
            (0.0, 0.0)
        } else {
            (self.cam_step, self.cam_turn)
        };
        // Caméra immobile : moyenne de plus en plus longue (1/9 … 1/64) — tous les décalages
        // sous-pixel finissent par peser autant, l'image ne bouge plus.
        let still = 1.0 / (9 + self.calm_frames).min(64) as f32;
        let (jx, jy) = self.jitter();
        let scale = t.internal.0 as f32 / t.size.0 as f32;
        let p = Params {
            size: [
                t.size.0 as f32,
                t.size.1 as f32,
                if reset { 1.0 } else { 0.0 },
                BLEND,
            ],
            // (v374) y : plus lu (la scène changée est dite case par case, `tiles`).
            still: [still, 0.0, step, turn],
            internal: [t.internal.0 as f32, t.internal.1 as f32, scale, 0.0],
            jitter: [jx, jy, 0.0, 0.0],
            tiles: std::array::from_fn(|i| std::array::from_fn(|k| self.tile_age[i * 4 + k] as f32)),
        };
        // Une image de plus depuis le dernier changement de chaque case.
        for a in &mut self.tile_age {
            *a = a.saturating_add(1).min(TILE_OLD);
        }
        self.marked = 0;
        queue.write_buffer(&self.params, 0, bytemuck::bytes_of(&p));
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("TAA"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &t.history_views[write],
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timestamps,
            occlusion_query_set: None,
        });
        // (v448) La variante allégée si elle est demandée (`set_light`).
        let light = self.resolve_light.as_ref().filter(|_| self.light);
        pass.set_pipeline(light.unwrap_or(&self.resolve));
        pass.set_bind_group(0, &t.resolve_groups[write], &[]);
        pass.draw(0..3, 0..1);
        drop(pass);
        self.written = write;
        self.frame = self.frame.wrapping_add(1);
    }

    /// Profondeur (`targets.depth_views[i]`) où la scène de cette image est dessinée.
    pub fn depth_index(&self) -> usize {
        (self.frame % 2) as usize
    }

    /// Copie de l'historique à l'écran (dans la passe qui dessine ensuite l'interface).
    pub fn present<'p>(&'p self, pass: &mut wgpu::RenderPass<'p>) {
        let Some(t) = &self.targets else { return };
        pass.set_pipeline(&self.present);
        pass.set_bind_group(0, &t.present_groups[self.written], &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::{Mat4, Vec3};

    /// (v384) « Il reste encore des vibrations possibles sous certains angles » : à l'arrêt,
    /// la position montrée entre deux pas identiques (`lerp` de glam, `a·p + (1 − a)·p`) n'est
    /// pas toujours p au dernier chiffre près ; l'anticrénelage doit tenir la caméra pour
    /// immobile. Un vrai pas (un millimètre) ou un vrai tour (un millième de radian), non.
    #[test]
    fn a_camera_that_only_rounds_is_still() {
        let proj = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, crate::NEAR);
        let vp = |eye: Vec3, dir: Vec3| proj * Mat4::look_to_rh(eye, dir, Vec3::Y);
        let feet = Vec3::new(-124.283, 129.51, -67.107);
        let lift = Vec3::Y * 1.62;
        // Un instant entre deux pas où l'arrondi déplace la position (sur sa scène).
        let shown = (1..1000)
            .map(|i| feet.lerp(feet, i as f32 / 1000.0))
            .find(|p| *p != feet)
            .expect("l'arrondi du lerp déplace la position ici");
        let dir = Vec3::new(0.6, 0.64, 0.48).normalize();
        let (e0, e1) = (feet + lift, shown + lift);
        assert_ne!(e0, e1);
        let (m0, m1) = (vp(e0, dir), vp(e1, dir));
        assert!(!m0.abs_diff_eq(m1, 1e-6), "lib.rs la croyait en mouvement");
        let (step, turn) = crate::camera_motion(m0, e0, m1, e1);
        assert!(rounding_only(m0, e0, step, turn), "{step} {turn}");
        // Plusieurs directions de regard : l'arrondi de l'angle d'une vue avec elle-même.
        for d in [Vec3::X, Vec3::new(0.3, -0.9, 0.1), Vec3::new(-0.7, 0.1, 0.7), dir] {
            let d = d.normalize();
            let (step, turn) = crate::camera_motion(vp(e0, d), e0, vp(e1, d), e1);
            assert!(rounding_only(vp(e0, d), e0, step, turn), "{d} : {step} {turn}");
        }
        // Un vrai pas, un vrai tour.
        let walked = e0 + Vec3::X * 0.001;
        let (step, turn) = crate::camera_motion(m0, e0, vp(walked, dir), walked);
        assert!(!rounding_only(m0, e0, step, turn));
        let turned = Mat4::from_rotation_y(0.001).transform_vector3(dir);
        let (step, turn) = crate::camera_motion(m0, e0, vp(e0, turned), e0);
        assert!(!rounding_only(m0, e0, step, turn), "{turn}");
    }

    /// (v374) Un changement de la scène ne touche que ses cases de l'écran : un rectangle au
    /// milieu, ses cases ; un point dans un coin, une seule ; tout l'écran, toutes. La taille du
    /// tableau envoyé à la carte (quatre cases par vecteur) est celle des cases.
    #[test]
    fn a_change_of_the_scene_touches_only_its_tiles() {
        assert_eq!(TILES.0 * TILES.1 % 4, 0);
        assert_eq!(
            std::mem::size_of::<Params>(),
            4 * 16 + TILES.0 * TILES.1 * 4,
            "taa.wgsl : `tiles: array<vec4<f32>, 36>`"
        );
        assert_eq!(tiles_of([0.0, 0.0, 1.0, 1.0]), (0..=15, 0..=8));
        assert_eq!(tiles_of([0.0, 0.0, 0.0, 0.0]), (0..=0, 0..=0));
        assert_eq!(tiles_of([1.0, 1.0, 1.0, 1.0]), (15..=15, 8..=8));
        // Du milieu de la 8e colonne au début de la 10e, dans la 5e ligne.
        let (xs, ys) = tiles_of([7.5 / 16.0, 4.2 / 9.0, 9.1 / 16.0, 4.8 / 9.0]);
        assert_eq!((xs, ys), (7..=9, 4..=4));
        // Hors de l'écran : ramené au bord.
        assert_eq!(tiles_of([-3.0, 0.5, -1.0, 0.5]).0, 0..=0);
        // Le shader découpe l'écran pareil.
        let shader = include_str!("shaders/taa.wgsl");
        let (w, h) = TILES;
        assert!(shader.contains(&format!("tiles: array<vec4<f32>, {}>", w * h / 4)));
        assert!(shader.contains(&format!("uv * vec2<f32>({w}.0, {h}.0)")));
        assert!(shader.contains(&format!("vec2<i32>({}, {})", w - 1, h - 1)));
        assert!(shader.contains(&format!("let k = t.y * {w} + t.x;")));
    }

    /// (v448) La variante allégée est la même source, la ligne `LIGHT` changée : la ligne y est,
    /// une seule fois, et le reste est identique.
    #[test]
    fn the_light_taa_is_the_same_shader_with_one_line_changed() {
        let full = include_str!("shaders/taa.wgsl");
        assert_eq!(full.matches(LIGHT_OFF).count(), 1);
        let light = light_source();
        assert!(light.contains("\nconst LIGHT: bool = true;\n"));
        assert!(!light.contains(LIGHT_OFF));
        assert_eq!(
            light.replace("const LIGHT: bool = true;", "const LIGHT: bool = false;"),
            full
        );
        let body = full.split("fn fs_resolve").nth(1).expect("fs_resolve");
        let body = body.split("\n}\n").next().unwrap_or(body);
        assert_eq!(body.matches("if !LIGHT {").count(), 8);
        assert_eq!(body.matches("if LIGHT {").count(), 2);
        assert_eq!(body.matches("select(9.0, 5.0, LIGHT)").count(), 1);
    }

    /// (v430) Le voisinage 3 × 3 de l'anticrénelage, sans boucle ni tableau lu à un indice
    /// variable : avec DXC (le compilateur de shaders depuis la v422), le tableau des neuf
    /// profondeurs restait en mémoire au lieu des registres, et l'anticrénelage prenait deux fois
    /// plus de temps. Les neuf voisins un à un, mêmes calculs dans le même ordre (comparé sur la
    /// carte à l'ancienne version, entrées au hasard : mêmes pixels au bit près).
    #[test]
    fn the_taa_neighborhood_has_no_loop_and_no_local_array() {
        let shader = include_str!("shaders/taa.wgsl");
        let body = shader.split("fn fs_resolve").nth(1).expect("fs_resolve");
        let body = body.split("\n}\n").next().unwrap_or(body);
        assert!(!body.contains("for ("), "boucle dans fs_resolve");
        assert!(!body.contains("array<"), "tableau dans fs_resolve");
        assert_eq!(body.matches("hood_tap(h, p, size, vec2<i32>(").count(), 8);
        assert_eq!(body.matches("h = hood_add(h, q4, d4, center);").count(), 1);
        assert_eq!(body.matches("slope = slope_add(slope, d").count(), 9);
    }

    /// (v480) Un écran vidéo est dessiné sans le décalage sous-pixel et se signale à
    /// l'anticrénelage par un mouvement à `y` très négatif (`SCREEN_MOTION`) : à échelle de
    /// rendu réduite, `fs_resolve` ne relit pas ses pixels à l'endroit décalé (relue décalée,
    /// la télé tremblait). Les deux shaders s'accordent ; un objet sans image d'avant
    /// (entity.wgsl : `y` positif) est toujours relu décalé, comme le reste du monde.
    #[test]
    fn a_screen_is_not_shifted_back_when_the_picture_is_scaled_up() {
        let part = |src: &'static str, f: &str| -> &'static str {
            let b = src.split(f).nth(1).expect(f);
            b.split("\n}\n").next().unwrap_or(b)
        };
        let screen = include_str!("shaders/screen.wgsl");
        let vs = part(screen, "fn vs_main");
        assert!(vs.contains("o.clip = g.cur_view_proj * "), "{vs}");
        assert!(!vs.contains("g.view_proj"));
        assert!(screen.contains("const SCREEN_MOTION = vec2<f32>(30000.0, -30000.0);"));
        let fs = part(screen, "fn fs_taa_world");
        assert!(fs.contains("o.motion = SCREEN_MOTION;") && !fs.contains("view_proj"));
        let body = part(include_str!("shaders/taa.wgsl"), "fn fs_resolve");
        let at = |s: &str| body.find(s).unwrap_or_else(|| panic!("{s}"));
        let motion = at("let mv_here = textureLoad(cur_motion, p, 0).xy;");
        let mark = at("let own_video = mv_here.y < -10000.0;");
        let read = at("select(params.jitter.xy / isize, vec2<f32>(0.0), own_video)");
        assert!(motion < mark && mark < read);
        assert_eq!(body.matches("textureLoad(cur_motion, p, 0)").count(), 1);
        let entity = include_str!("shaders/entity.wgsl");
        assert!(entity.contains("var motion = vec2<f32>(30000.0, 30000.0);"));
    }

    #[test]
    fn jitter_stays_inside_the_pixel_and_averages_to_zero() {
        let (mut sx, mut sy) = (0.0f32, 0.0f32);
        for i in 0..PHASES {
            let (x, y) = halton_jitter(i);
            assert!((-0.5..=0.5).contains(&x) && (-0.5..=0.5).contains(&y));
            sx += x;
            sy += y;
        }
        assert!(
            (sx / PHASES as f32).abs() < 0.08 && (sy / PHASES as f32).abs() < 0.08,
            "{sx} {sy}"
        );
    }
}
