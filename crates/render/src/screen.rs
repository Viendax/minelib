//! Écrans vidéo dans le monde : des quads fixés sur un mur (ou dressés sur un sol) là où
//! le joueur les a posés, chacun texturé par ses propres images (`set_frame`).
//!
//! Le contenu (mire de test aujourd'hui, navigateur CEF qui lit YouTube demain) vit côté
//! jeu ; ici on ne fait que l'afficher. Dessiné dans la passe du monde, après les entités,
//! avec la profondeur (les blocs le cachent) et ses vecteurs de mouvement (pas de traînée
//! de l'anticrénelage).

use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3, Vec4};

use crate::taa::{COLOR_FORMAT, MOTION_FORMAT, WATER_GB_FORMAT};
use crate::DEPTH_FORMAT;

/// Où est posé l'écran : centre, axes unitaires dans le plan de l'écran et taille en
/// blocs. Vu de devant, `right` va vers la droite du spectateur et `up` vers le haut.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ScreenAnchor {
    pub center: [f32; 3],
    pub right: [f32; 3],
    pub up: [f32; 3],
    /// Largeur et hauteur, en blocs.
    pub size: [f32; 2],
    /// (v206) Apparition des boutons, de 0 (invisible) à 1 : le jeu la monte quand le
    /// réticule glisse vers eux depuis le bord, et la redescend sinon (v212 : une seule pour
    /// tous les boutons, en premier). (v213) En second : les pages où aller, précédente (1)
    /// et suivante (2), pour griser les boutons retour et suivant.
    pub reveal: [f32; 2],
    /// (v243) Le curseur (le rond là où vise le réticule) : `x`, `y` (0..1 sur la page),
    /// `z` = 0 pas de curseur, 1 curseur, 2 curseur quand le clavier va dans la page. Dessiné
    /// par le shader **au-dessus** des boutons (avant, dans l'image de la page, dessous).
    pub cursor: [f32; 4],
    /// (v243) L'onde d'un appui : `x`, `y`, `z` = son âge de 0 à 1 (négatif : pas d'onde).
    pub ripple: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct ScreenVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    reveal: [f32; 2],
    cursor: [f32; 4],
    ripple: [f32; 4],
}

/// Au plus tant d'écrans dessinés.
const MAX_SCREENS: usize = 64;

/// (v506) Au plus tant de télés redessinées à la taille de l'écran (screen_native.wgsl).
pub const NATIVE_MAX: usize = 16;

/// (v506) Une télé redessinée à la taille de l'écran (voir screen_native.wgsl) : les lignes de
/// la matrice pixel de l'écran → (u, v, 1) × s, le plan de sa profondeur, le rectangle à
/// dessiner (pixels), ses boutons, son curseur et son onde.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable, PartialEq)]
pub(crate) struct NativeScreen {
    pub h: [[f32; 4]; 3],
    pub plane: [f32; 4],
    pub rect: [f32; 4],
    pub reveal: [f32; 4],
    pub cursor: [f32; 4],
    pub ripple: [f32; 4],
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct Natives {
    size: [f32; 4],
    screens: [NativeScreen; NATIVE_MAX],
}

/// (v506) Ce qu'il faut pour redessiner les télés à la taille de l'écran.
struct Native {
    pipeline: wgpu::RenderPipeline,
    bgl: wgpu::BindGroupLayout,
    buffer: wgpu::Buffer,
    /// Groupe de liaison, et pour quelles images de l'anticrénelage (génération, profondeur
    /// lue).
    group: Option<((u64, usize), wgpu::BindGroup)>,
    /// Télés à redessiner à cette image, dans l'ordre de `Natives::screens`.
    draws: Vec<u32>,
}

/// (v506) La télé posée en `a`, vue par la caméra en `eye` (vue-projection comptée depuis
/// elle, sans décalage sous-pixel, comme `vs_main` de screen.wgsl), sur un écran de `size`
/// pixels : la matrice qui mène d'un pixel (x, y, 1) à (u, v, 1) × s (s = 1/w), le plan de sa
/// profondeur (Z inversé : z/w est affine sur l'écran pour un plan), et le rectangle de pixels
/// qui la contient, élargi de `margin` pixels et ramené à l'écran. `None` si un de ses coins
/// est derrière la caméra (ou presque), si elle est hors de l'écran, ou vue par la tranche.
/// Rien n'est reconstruit depuis l'inverse de la vue-projection : la matrice vient des coins
/// projetés (u et v sont affines sur la télé, la projection est linéaire en coordonnées
/// homogènes).
pub(crate) fn native_screen(
    a: &ScreenAnchor,
    rel_vp: Mat4,
    eye: Vec3,
    size: (f32, f32),
    margin: f32,
) -> Option<NativeScreen> {
    let c = Vec3::from(a.center);
    let r = Vec3::from(a.right) * (a.size[0] * 0.5);
    let u = Vec3::from(a.up) * (a.size[1] * 0.5);
    let clip = |p: Vec3| rel_vp * (p - eye).extend(1.0);
    // uv (0, 0) en haut à gauche, comme les sommets de `update`.
    let (tl, tr, bl, br) = (
        clip(c - r + u),
        clip(c + r + u),
        clip(c - r - u),
        clip(c + r - u),
    );
    if [tl, tr, bl, br]
        .iter()
        .any(|q| !q.is_finite() || q.w <= 1e-3)
    {
        return None;
    }
    let (w, h) = size;
    // Pixel homogène : (x · w, y · w, w), y vers le bas.
    let pix = |q: Vec4| Vec3::new((q.x + q.w) * 0.5 * w, (q.w - q.y) * 0.5 * h, q.w);
    let m = Mat3::from_cols(pix(tr) - pix(tl), pix(bl) - pix(tl), pix(tl));
    let det = m.determinant();
    if !det.is_finite() || det.abs() < 1e-12 {
        return None;
    }
    let inv = m.inverse();
    // z/w = (z(u, v)) · s, et (u, v, 1) · s = inv · (x, y, 1).
    let z = Vec3::new(tr.z - tl.z, bl.z - tl.z, tl.z);
    let plane = inv.transpose() * z;
    let at = |q: Vec4| (q.x / q.w * 0.5 + 0.5) * w;
    let at_y = |q: Vec4| (0.5 - q.y / q.w * 0.5) * h;
    let xs = [at(tl), at(tr), at(bl), at(br)];
    let ys = [at_y(tl), at_y(tr), at_y(bl), at_y(br)];
    let x0 = (xs.iter().copied().fold(f32::MAX, f32::min) - margin).max(0.0);
    let x1 = (xs.iter().copied().fold(f32::MIN, f32::max) + margin).min(w);
    let y0 = (ys.iter().copied().fold(f32::MAX, f32::min) - margin).max(0.0);
    let y1 = (ys.iter().copied().fold(f32::MIN, f32::max) + margin).min(h);
    if !(x1 > x0 && y1 > y0) {
        return None;
    }
    let row = |i: usize| inv.row(i).extend(0.0).to_array();
    Some(NativeScreen {
        h: [row(0), row(1), row(2)],
        plane: plane.extend(0.0).to_array(),
        rect: [x0, y0, x1, y1],
        reveal: [a.reveal[0], a.reveal[1], 0.0, 0.0],
        cursor: a.cursor,
        ripple: a.ripple,
    })
}

pub struct Screen {
    /// Rendu direct (une cible) et rendu avec anticrénelage temporel (couleur + mouvement).
    plain: wgpu::RenderPipeline,
    taa: wgpu::RenderPipeline,
    vbuf: wgpu::Buffer,
    bgl: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Image de chaque écran (par numéro) : texture, groupe de liaison et version.
    textures: std::collections::HashMap<u32, (wgpu::Texture, wgpu::BindGroup, u64)>,
    /// (v438) Sous DirectX 12 : l'image de chaque écran envoyée par la file de copie de la
    /// carte (`screen_copy`), à la place de `textures`.
    #[cfg(windows)]
    fast: std::collections::HashMap<u32, crate::screen_copy::AsyncUpload>,
    /// (v438) La file de copie de la carte, partagée par les écrans (créée à la première image).
    #[cfg(windows)]
    copy_queue: Option<crate::screen_copy::CopyQueue>,
    /// (v438) La file de copie a échoué une fois : `write_texture` pour toute la partie.
    #[cfg(windows)]
    fast_off: bool,
    /// Écrans posés : numéro et emplacement.
    anchors: Vec<(u32, ScreenAnchor)>,
    /// Écrans dont les sommets ont été envoyés (`None` : rien d'envoyé).
    uploaded: Option<Vec<(u32, ScreenAnchor)>>,
    /// (v506) Les télés redessinées à la taille de l'écran (screen_native.wgsl).
    native: Native,
}

/// (v440) La file de copie (`copy_queue`) et les envois (`fast`) tiennent des objets de
/// DirectX 12 hors de wgpu : rendus les premiers, quand la carte de wgpu est encore tenue par
/// les pipelines et tampons de l'écran. Après elle, `d3d12.dll` peut être déchargée et le jeu
/// planterait en se fermant (comme les mesures de la carte en v439).
#[cfg(windows)]
impl Drop for Screen {
    fn drop(&mut self) {
        self.fast.clear();
        self.copy_queue = None;
    }
}

impl Screen {
    pub fn new(
        device: &wgpu::Device,
        world_bgl: &wgpu::BindGroupLayout,
        surface: wgpu::TextureFormat,
    ) -> Self {
        let shader = crate::shader_module(device, wgpu::ShaderModuleDescriptor {
            label: Some("écran"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/screen.wgsl").into()),
        });

        // group 1 : texture vidéo + échantillonneur (le group 0 = uniformes du monde).
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("écran (vidéo)"),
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

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("écran"),
            bind_group_layouts: &[world_bgl, &bgl],
            push_constant_ranges: &[],
        });

        const ATTRS: [wgpu::VertexAttribute; 5] =
            wgpu::vertex_attr_array![
                0 => Float32x3,
                1 => Float32x2,
                2 => Float32x2,
                3 => Float32x4,
                4 => Float32x4
            ];

        let pipeline = |label: &str, entry: &str, targets: &[Option<wgpu::ColorTargetState>]| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<ScreenVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &ATTRS,
                    }],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: None,
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: true,
                    depth_compare: wgpu::CompareFunction::GreaterEqual,
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    compilation_options: Default::default(),
                    targets,
                }),
                multiview: None,
                cache: None,
            })
        };
        let target = |format| {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        };
        let plain = pipeline("écran", "fs_main", &[target(surface)]);
        // (v199) Dessiné dans la passe des translucides : sa 3e cible (l'eau) n'est pas
        // écrite.
        let taa = pipeline(
            "écran (TAA)",
            "fs_taa_world",
            &[
                target(COLOR_FORMAT),
                target(MOTION_FORMAT),
                Some(wgpu::ColorTargetState {
                    format: WATER_GB_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                }),
            ],
        );

        let native = Native::new(device, &bgl, surface);

        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("écran"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("écran (sommets)"),
            size: (MAX_SCREENS * 6 * std::mem::size_of::<ScreenVertex>()) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        Self {
            plain,
            taa,
            vbuf,
            bgl,
            sampler,
            textures: std::collections::HashMap::new(),
            #[cfg(windows)]
            fast: std::collections::HashMap::new(),
            #[cfg(windows)]
            copy_queue: None,
            #[cfg(windows)]
            fast_off: false,
            anchors: Vec::new(),
            uploaded: None,
            native,
        }
    }

    /// Écrans posés : numéro et emplacement (les suivants au-delà de `MAX_SCREENS` sont
    /// ignorés). L'image d'un écran retiré est oubliée.
    pub fn set_anchors(&mut self, anchors: &[(u32, ScreenAnchor)]) {
        if self.anchors != anchors {
            self.anchors.clear();
            self.anchors
                .extend_from_slice(&anchors[..anchors.len().min(MAX_SCREENS)]);
            let ids: std::collections::HashSet<u32> = self.anchors.iter().map(|a| a.0).collect();
            self.textures.retain(|id, _| ids.contains(id));
            #[cfg(windows)]
            self.fast.retain(|id, _| ids.contains(id));
        }
    }

    /// Nouvelle image de l'écran `id` (BGRA 8 bits, `width * height * 4` octets), envoyée
    /// seulement si sa `version` a changé. (v439) Partagée avec le jeu : la file de copie la
    /// recopie sur son propre fil (`screen_copy`), sans copie ici.
    #[allow(clippy::too_many_arguments)]
    pub fn set_frame(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: u32,
        version: u64,
        width: u32,
        height: u32,
        pixels: &std::sync::Arc<Vec<u8>>,
    ) {
        if self.textures.get(&id).is_some_and(|t| t.2 == version)
            || self.sent_fast(id) == Some(version)
            || width == 0
            || height == 0
            || pixels.len() < (width * height * 4) as usize
            || !self.anchors.iter().any(|a| a.0 == id)
        {
            return;
        }
        #[cfg(windows)]
        if self.send_fast(device, id, version, width, height, pixels) {
            return;
        }
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        if self.textures.get(&id).is_none_or(|t| t.0.size() != size) {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("écran (vidéo)"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Bgra8UnormSrgb, // CEF sort du BGRA
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("écran (vidéo)"),
                layout: &self.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                ],
            });
            self.textures.insert(id, (texture, group, version));
        }
        let Some(entry) = self.textures.get_mut(&id) else {
            return;
        };
        queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &entry.0,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &pixels[..(width * height * 4) as usize],
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            size,
        );
        entry.2 = version;
        // (v426) Au journal : images de la vidéo envoyées à la carte, et leur poids.
        crate::perf::count("écrans : images envoyées", 1);
        crate::perf::count("écrans : Ko envoyés", u64::from(width * height * 4 / 1024));
    }

    /// (v438) Dernière version envoyée par la file de copie pour l'écran `id`.
    fn sent_fast(&self, id: u32) -> Option<u64> {
        #[cfg(windows)]
        {
            self.fast.get(&id).and_then(|f| f.sent)
        }
        #[cfg(not(windows))]
        {
            let _ = id;
            None
        }
    }

    /// (v438) L'image par la file de copie (`screen_copy`) : vrai si elle est prise en charge
    /// (envoyée, ou à reprendre à l'image suivante du jeu parce qu'une copie est en cours).
    #[cfg(windows)]
    fn send_fast(
        &mut self,
        device: &wgpu::Device,
        id: u32,
        version: u64,
        width: u32,
        height: u32,
        pixels: &std::sync::Arc<Vec<u8>>,
    ) -> bool {
        if self.fast_off {
            return false;
        }
        if self.fast.get(&id).is_some_and(|f| f.width != width || f.height != height) {
            self.fast.remove(&id);
        }
        if self.copy_queue.is_none() {
            self.copy_queue = crate::screen_copy::CopyQueue::new(device);
            if self.copy_queue.is_none() {
                self.fast_off = true;
                return false;
            }
        }
        if !self.fast.contains_key(&id) {
            let Some(cq) = self.copy_queue.as_ref() else {
                return false;
            };
            match crate::screen_copy::AsyncUpload::new(cq, device, width, height, &self.bgl, &self.sampler) {
                Some(f) => {
                    log::info!("écrans : images de la vidéo par la file de copie de la carte ({width}×{height})");
                    self.fast.insert(id, f);
                }
                None => {
                    // Tous les écrans comme avant (aucun ne garde une image de la file de copie).
                    self.fast_off = true;
                    self.fast.clear();
                    return false;
                }
            }
        }
        let Some(f) = self.fast.get_mut(&id) else {
            return false;
        };
        if f.send(version, pixels) {
            crate::perf::count("écrans : images envoyées", 1);
            crate::perf::count("écrans : Ko envoyés", u64::from(width * height * 4 / 1024));
        } else {
            crate::perf::count("écrans : images en attente d'une copie", 1);
        }
        // Montrée par la file de copie : l'ancienne texture ne sert plus.
        self.textures.remove(&id);
        true
    }

    /// Image suivante : renvoie les sommets si des écrans ont été posés ou retirés.
    pub fn update(&mut self, queue: &wgpu::Queue) {
        // (v438) Les copies finies : leur image est montrée à partir de celle-ci.
        #[cfg(windows)]
        {
            let mut broken = false;
            for f in self.fast.values_mut() {
                f.poll();
                broken |= f.broken();
            }
            // (v439) Une copie ratée (carte perdue) ou le fil d'envoi parti : tous les écrans
            // comme avant (`write_texture`), à partir de leur prochaine image.
            if broken {
                log::warn!("écrans : envoi par la file de copie arrêté, envoi comme avant");
                self.fast_off = true;
                self.fast.clear();
            }
        }
        if self.uploaded.as_deref() == Some(&self.anchors[..]) {
            return;
        }
        let mut verts = Vec::with_capacity(self.anchors.len() * 6);
        for (_, a) in &self.anchors {
            let c = Vec3::from(a.center);
            let r = Vec3::from(a.right) * (a.size[0] * 0.5);
            let u = Vec3::from(a.up) * (a.size[1] * 0.5);
            let tl = c - r + u;
            let tr = c + r + u;
            let bl = c - r - u;
            let br = c + r - u;
            let v = |p: Vec3, uv: [f32; 2]| ScreenVertex {
                pos: [p.x, p.y, p.z],
                uv,
                reveal: a.reveal,
                cursor: a.cursor,
                ripple: a.ripple,
            };
            // uv (0,0) en haut-gauche.
            verts.extend([
                v(tl, [0.0, 0.0]),
                v(bl, [0.0, 1.0]),
                v(br, [1.0, 1.0]),
                v(tl, [0.0, 0.0]),
                v(br, [1.0, 1.0]),
                v(tr, [1.0, 0.0]),
            ]);
        }
        if !verts.is_empty() {
            queue.write_buffer(&self.vbuf, 0, bytemuck::cast_slice(&verts));
        }
        self.uploaded = Some(self.anchors.clone());
    }

    /// Dessine les écrans dans la passe du monde (le group 0 est déjà lié), chacun avec son
    /// image (un écran sans image encore reçue n'est pas dessiné).
    pub fn draw<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>, taa: bool) {
        if self.anchors.is_empty() || self.uploaded.as_deref() != Some(&self.anchors[..]) {
            return;
        }
        pass.set_pipeline(if taa { &self.taa } else { &self.plain });
        pass.set_vertex_buffer(0, self.vbuf.slice(..));
        for (k, (id, _)) in self.anchors.iter().enumerate() {
            if let Some(group) = self.image_group(*id) {
                pass.set_bind_group(1, group, &[]);
                let first = 6 * k as u32;
                pass.draw(first..first + 6, 0..1);
            }
        }
    }

    /// L'image de l'écran `id` (par la file de copie de la carte, sinon sa texture) ; `None` :
    /// aucune reçue encore.
    fn image_group(&self, id: u32) -> Option<&wgpu::BindGroup> {
        #[cfg(windows)]
        let fast = self.fast.get(&id).and_then(|f| f.group());
        #[cfg(not(windows))]
        let fast: Option<&wgpu::BindGroup> = None;
        fast.or_else(|| self.textures.get(&id).map(|t| &t.1))
    }

    /// (v506) Prépare les télés à redessiner à la taille de l'écran (screen_native.wgsl), si
    /// l'image du monde de cette image (`targets` ; sa profondeur : `depth_views[depth]`) est plus
    /// petite que l'écran. `globals` : les uniformes du monde ; `rel_vp` : la vue-projection
    /// comptée depuis la caméra en `eye`, sans décalage sous-pixel.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prepare_native(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        globals: &wgpu::Buffer,
        targets: Option<&crate::taa::Targets>,
        depth: usize,
        rel_vp: Mat4,
        eye: Vec3,
    ) {
        self.native.draws.clear();
        let Some(t) = targets else {
            return;
        };
        if t.internal == t.size || self.uploaded.as_deref() != Some(&self.anchors[..]) {
            return;
        }
        let size = (t.size.0 as f32, t.size.1 as f32);
        // Une marge d'un pixel et demi du monde : tout ce que l'agrandissement mêle à la télé.
        let margin = 1.5 * size.0 / t.internal.0.max(1) as f32;
        let mut all = Natives {
            size: [size.0, size.1, t.internal.0 as f32, t.internal.1 as f32],
            screens: [NativeScreen::default(); NATIVE_MAX],
        };
        let mut draws = Vec::new();
        for (id, a) in &self.anchors {
            if draws.len() >= NATIVE_MAX {
                break;
            }
            if self.image_group(*id).is_none() {
                continue;
            }
            if let Some(n) = native_screen(a, rel_vp, eye, size, margin) {
                all.screens[draws.len()] = n;
                draws.push(*id);
            }
        }
        if draws.is_empty() {
            return;
        }
        queue.write_buffer(&self.native.buffer, 0, bytemuck::bytes_of(&all));
        let key = (t.generation, depth);
        if self.native.group.as_ref().is_none_or(|g| g.0 != key) {
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("télé à la taille de l'écran"),
                layout: &self.native.bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: globals.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: self.native.buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::TextureView(&t.color_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(&t.motion_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&t.depth_views[depth]),
                    },
                ],
            });
            self.native.group = Some((key, group));
        }
        self.native.draws = draws;
    }

    /// (v506) Redessine les télés préparées par `prepare_native`, dans la passe de l'affichage
    /// (après la copie de l'image anticrénelée).
    pub fn draw_native<'a>(&'a self, pass: &mut wgpu::RenderPass<'a>) {
        let Some((_, group)) = &self.native.group else {
            return;
        };
        if self.native.draws.is_empty() {
            return;
        }
        pass.set_pipeline(&self.native.pipeline);
        pass.set_bind_group(0, group, &[]);
        for (k, id) in self.native.draws.iter().enumerate() {
            if let Some(image) = self.image_group(*id) {
                pass.set_bind_group(1, image, &[]);
                pass.draw(0..6, k as u32..k as u32 + 1);
            }
        }
        crate::perf::gauge(
            "télés à la taille de l'écran",
            self.native.draws.len() as f32,
        );
    }
}

impl Native {
    fn new(
        device: &wgpu::Device,
        video: &wgpu::BindGroupLayout,
        surface: wgpu::TextureFormat,
    ) -> Self {
        let shader = crate::shader_module(
            device,
            wgpu::ShaderModuleDescriptor {
                label: Some("télé à la taille de l'écran"),
                source: wgpu::ShaderSource::Wgsl(native_source().into()),
            },
        );
        let texture = |binding: u32, sample_type| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let uniform = |binding: u32, visibility| wgpu::BindGroupLayoutEntry {
            binding,
            visibility,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let float = wgpu::TextureSampleType::Float { filterable: false };
        // (Les uniformes du monde en 0 : screen.wgsl les déclare, même si ces points d'entrée
        // ne les lisent pas.)
        let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("télé à la taille de l'écran"),
            entries: &[
                uniform(0, wgpu::ShaderStages::VERTEX_FRAGMENT),
                uniform(1, wgpu::ShaderStages::VERTEX_FRAGMENT),
                texture(2, float),
                texture(3, float),
                texture(4, wgpu::TextureSampleType::Depth),
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("télé à la taille de l'écran"),
            bind_group_layouts: &[&bgl, video],
            push_constant_ranges: &[],
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("télé à la taille de l'écran"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_native"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            // La passe de l'affichage a la profondeur de la main : ni lue ni écrite ici.
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                depth_write_enabled: false,
                depth_compare: wgpu::CompareFunction::Always,
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_native"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: surface,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview: None,
            cache: None,
        });
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("télé à la taille de l'écran"),
            size: std::mem::size_of::<Natives>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            pipeline,
            bgl,
            buffer,
            group: None,
            draws: Vec::new(),
        }
    }
}

/// (v506) La source du shader des télés à la taille de l'écran : screen.wgsl, puis
/// screen_native.wgsl.
pub(crate) fn native_source() -> String {
    format!(
        "{}\n{}",
        include_str!("shaders/screen.wgsl"),
        include_str!("shaders/screen_native.wgsl")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tv() -> ScreenAnchor {
        // Une télé de 8 × 4,5 blocs face à −x (vue de devant depuis x plus petit : sa droite
        // vers −z), un peu de biais par rapport à la caméra.
        ScreenAnchor {
            center: [-164.0, 186.0, -70.0],
            right: [0.0, 0.0, -1.0],
            up: [0.0, 1.0, 0.0],
            size: [8.0, 4.5],
            reveal: [0.25, 3.0],
            cursor: [0.5, 0.5, 1.0, 0.0],
            ripple: [0.0, 0.0, -1.0, 0.0],
        }
    }

    fn camera(eye: Vec3, look: Vec3) -> Mat4 {
        let vp = Mat4::perspective_infinite_reverse_rh(1.2, 16.0 / 9.0, crate::NEAR)
            * Mat4::look_at_rh(eye, look, Vec3::Y);
        crate::eye_relative(vp)
    }

    /// (v506) La matrice de `native_screen` mène chaque pixel de l'écran au point de la télé qui
    /// s'y projette (ses coins, son centre, des points au hasard, loin du centre du monde), et
    /// son plan donne la profondeur de ce point (Z inversé) ; le rectangle contient la télé et
    /// sa marge.
    #[test]
    fn the_native_tv_finds_the_point_of_the_tv_under_each_pixel() {
        let a = tv();
        let size = (1920.0, 1080.0);
        for (eye, look) in [
            (
                Vec3::new(-180.0, 186.5, -68.0),
                Vec3::new(-164.0, 186.0, -70.0),
            ),
            (
                Vec3::new(-170.0, 183.0, -60.0),
                Vec3::new(-164.0, 187.0, -72.0),
            ),
            (
                Vec3::new(-190.0, 190.0, -80.0),
                Vec3::new(-164.0, 186.0, -66.0),
            ),
        ] {
            let vp = camera(eye, look);
            let n = native_screen(&a, vp, eye, size, 3.0).expect("vue de devant");
            let h = Mat3::from_cols(
                Vec3::new(n.h[0][0], n.h[1][0], n.h[2][0]),
                Vec3::new(n.h[0][1], n.h[1][1], n.h[2][1]),
                Vec3::new(n.h[0][2], n.h[1][2], n.h[2][2]),
            );
            let c = Vec3::from(a.center);
            let r = Vec3::from(a.right) * (a.size[0] * 0.5);
            let u = Vec3::from(a.up) * (a.size[1] * 0.5);
            let mut seed = 7u32;
            let mut rnd = move || {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1u32 << 24) as f32
            };
            let mut uvs = vec![(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)];
            uvs.extend((0..40).map(|_| (rnd(), rnd())));
            for (uu, vv) in uvs {
                let p = c - r + u + 2.0 * r * uu - 2.0 * u * vv;
                let q = vp * (p - eye).extend(1.0);
                let px = Vec3::new(
                    (q.x / q.w * 0.5 + 0.5) * size.0,
                    (0.5 - q.y / q.w * 0.5) * size.1,
                    1.0,
                );
                let back = h * px;
                let (gu, gv) = (back.x / back.z, back.y / back.z);
                assert!(
                    (gu - uu).abs() < 2e-4 && (gv - vv).abs() < 2e-4,
                    "{uu} {vv} : {gu} {gv}"
                );
                let depth = Vec3::from_slice(&n.plane[..3]).dot(px);
                let want = q.z / q.w;
                assert!((depth - want).abs() <= want.abs() * 1e-4, "{depth} {want}");
                assert!(px.x >= n.rect[0] + 2.9 || n.rect[0] == 0.0);
                assert!(px.x <= n.rect[2] - 2.9 || n.rect[2] == size.0);
                assert!(px.y >= n.rect[1] + 2.9 || n.rect[1] == 0.0);
                assert!(px.y <= n.rect[3] - 2.9 || n.rect[3] == size.1);
            }
            assert_eq!(n.reveal[..2], a.reveal);
            assert_eq!(n.cursor, a.cursor);
        }
    }

    /// (v506) Pas de télé redessinée derrière la caméra, à demi derrière elle, hors de l'écran,
    /// ni vue exactement par la tranche.
    #[test]
    fn no_native_tv_behind_the_camera_or_off_screen() {
        let a = tv();
        let size = (1920.0, 1080.0);
        // Derrière.
        let eye = Vec3::new(-150.0, 186.0, -70.0);
        assert!(native_screen(
            &a,
            camera(eye, Vec3::new(-140.0, 186.0, -70.0)),
            eye,
            size,
            3.0
        )
        .is_none());
        // La caméra dans le plan, un coin derrière elle.
        let eye = Vec3::new(-164.0, 186.0, -73.0);
        assert!(native_screen(
            &a,
            camera(eye, Vec3::new(-170.0, 186.0, -60.0)),
            eye,
            size,
            3.0
        )
        .is_none());
        // Hors de l'écran (elle regarde ailleurs, la télé à 90° sur sa gauche).
        let eye = Vec3::new(-180.0, 186.0, -70.0);
        assert!(native_screen(
            &a,
            camera(eye, Vec3::new(-180.0, 186.0, -90.0)),
            eye,
            size,
            3.0
        )
        .is_none());
        // Par la tranche : un segment, sans surface.
        let eye = Vec3::new(-164.0, 186.0, -90.0);
        assert!(native_screen(
            &a,
            camera(eye, Vec3::new(-164.0, 186.0, -70.0)),
            eye,
            size,
            3.0
        )
        .is_none());
    }

    /// (v506) Le shader des télés à la taille de l'écran : la même disposition que `Natives`
    /// (taille vue par naga), la même `keep_hue` que l'anticrénelage, et la page lue comme dans
    /// la passe du monde (`texel`).
    #[test]
    fn the_native_tv_shader_matches_its_uniforms_and_the_world_pass() {
        use wgpu::naga;
        let src = native_source();
        let module = naga::front::wgsl::parse_str(&src).expect("screen_native.wgsl");
        let t = module
            .types
            .iter()
            .find(|(_, t)| t.name.as_deref() == Some("Natives"))
            .expect("Natives");
        assert_eq!(
            t.1.inner.size(module.to_ctx()) as usize,
            std::mem::size_of::<Natives>()
        );
        assert!(src.contains(&format!("screens: array<NativeScreen, {NATIVE_MAX}>")));
        let body = |s: &str, name: &str| {
            let b = s
                .split(&format!("fn {name}(c: vec3<f32>) -> vec3<f32> {{"))
                .nth(1)
                .expect(name);
            b.split("\n}\n").next().unwrap_or(b).to_string()
        };
        assert_eq!(
            body(&src, "nat_keep_hue"),
            body(include_str!("shaders/taa.wgsl"), "keep_hue")
        );
        let native = include_str!("shaders/screen_native.wgsl");
        assert!(native.contains("textureSampleLevel(vid, vid_s, uv, 0.0).rgb"));
        assert!(include_str!("shaders/screen.wgsl")
            .contains("return vec4<f32>(textureSampleLevel(vid, vid_s, i.uv, 0.0).rgb, 1.0);"));
        // Le marqueur des écrans dans l'image du monde : celui de `fs_taa_world`.
        assert!(include_str!("shaders/screen.wgsl")
            .contains("const SCREEN_MOTION = vec2<f32>(30000.0, -30000.0);"));
        assert!(native.contains("mv.y < -10000.0"));
    }
}
