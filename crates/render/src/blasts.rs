//! (v372) Explosions (grenade explosive, éclat de la flash, bombe) : voir blast.wgsl. Comme
//! les flammes du molotov (`flames`), le jeu fournit chaque image la liste des explosions en
//! cours ; chacune est une boîte que la carte graphique traverse pas à pas (boule de feu qui
//! refroidit, fumée qui monte, poussière au sol, éclair, onde de choc). Sans explosion, rien
//! n'est dessiné ni calculé.

use bytemuck::{Pod, Zeroable};

use crate::DEPTH_FORMAT;

/// Une explosion en cours.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Blast {
    /// Centre (monde) et taille (1 : une grenade).
    pub pos: [f32; 3],
    pub scale: f32,
    /// Âge (s).
    pub age: f32,
    /// Graine : chaque explosion a ses volutes.
    pub seed: f32,
    /// Sorte : `BLAST_HE`, `BLAST_FLASH`, `BLAST_BOMB`.
    pub kind: f32,
    /// Distance du sol sous le centre (blocs) ; négatif : pas de sol dessous (en l'air), pas
    /// de poussière.
    pub ground: f32,
}

pub const BLAST_HE: f32 = 0.0;
pub const BLAST_FLASH: f32 = 1.0;
pub const BLAST_BOMB: f32 = 2.0;

/// Au plus autant d'explosions par image.
pub const MAX_BLASTS: usize = 64;

pub struct Blasts {
    buffer: wgpu::Buffer,
    count: u32,
    group: wgpu::BindGroup,
    /// Dans la passe du monde (sans anticrénelage) ; après l'anticrénelage, sur l'image
    /// finale (voir `bolts::SceneDepth`).
    plain: wgpu::RenderPipeline,
    post: wgpu::RenderPipeline,
}

impl Blasts {
    pub fn new(
        device: &wgpu::Device,
        world_bgl: &wgpu::BindGroupLayout,
        depth_bgl: &wgpu::BindGroupLayout,
        noise: (&wgpu::TextureView, &wgpu::Sampler),
        surface: wgpu::TextureFormat,
    ) -> Self {
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("explosions"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D3,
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
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("explosions"),
            layout: &layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(noise.0),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(noise.1),
                },
            ],
        });
        let shader = crate::shader_module(device, wgpu::ShaderModuleDescriptor {
            label: Some("explosions"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/blast.wgsl").into()),
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("explosions"),
            bind_group_layouts: &[world_bgl, &layout],
            push_constant_ranges: &[],
        });
        let pl_post = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("explosions (après l'anticrénelage)"),
            bind_group_layouts: &[world_bgl, &layout, depth_bgl],
            push_constant_ranges: &[],
        });
        // Le feu s'ajoute à l'image ; la fumée la couvre (le shader dit combien : son alpha).
        let over = wgpu::BlendState {
            color: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
                operation: wgpu::BlendOperation::Add,
            },
            alpha: wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Zero,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
        };
        let attrs = wgpu::vertex_attr_array![0 => Float32x4, 1 => Float32x4];
        // `post` : après l'anticrénelage, les faces arrière de la boîte (dessinées même
        // l'œil dedans), et le shader lit la profondeur du monde ; sinon ses faces avant,
        // cachées par ce qui est devant.
        let pipeline = |post: bool| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("explosions"),
                layout: Some(if post { &pl_post } else { &pl }),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some(if post { "vs_post" } else { "vs_main" }),
                    compilation_options: Default::default(),
                    buffers: &[wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<Blast>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &attrs,
                    }],
                },
                primitive: wgpu::PrimitiveState {
                    cull_mode: Some(if post {
                        wgpu::Face::Front
                    } else {
                        wgpu::Face::Back
                    }),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: false,
                    depth_compare: if post {
                        wgpu::CompareFunction::Always
                    } else {
                        wgpu::CompareFunction::GreaterEqual
                    },
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(if post { "fs_post" } else { "fs_main" }),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: surface,
                        blend: Some(over),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview: None,
                cache: None,
            })
        };
        Self {
            buffer: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("explosions"),
                size: (MAX_BLASTS * std::mem::size_of::<Blast>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            count: 0,
            group,
            plain: pipeline(false),
            post: pipeline(true),
        }
    }

    /// Explosions de l'image, vues de `eye` : dessinées de la plus lointaine à la plus
    /// proche (chacune couvre ce qui est derrière elle).
    pub fn prepare(&mut self, queue: &wgpu::Queue, blasts: &[Blast], eye: glam::Vec3) {
        let n = blasts.len().min(MAX_BLASTS);
        if n > 0 {
            let mut sorted = blasts[..n].to_vec();
            let far = |b: &Blast| (glam::Vec3::from(b.pos) - eye).length_squared();
            sorted.sort_by(|a, b| far(b).total_cmp(&far(a)));
            queue.write_buffer(&self.buffer, 0, bytemuck::cast_slice(&sorted));
        }
        self.count = n as u32;
    }

    /// Y a-t-il une explosion à dessiner ?
    pub fn any(&self) -> bool {
        self.count > 0
    }

    /// Explosions, dans la passe du monde (sans anticrénelage) ; ou, avec `depth` (la
    /// profondeur du monde), après l'anticrénelage sur l'image finale.
    pub fn draw<'a>(
        &'a self,
        pass: &mut wgpu::RenderPass<'a>,
        world: &'a wgpu::BindGroup,
        depth: Option<&'a wgpu::BindGroup>,
    ) {
        if self.count == 0 {
            return;
        }
        pass.set_pipeline(if depth.is_some() {
            &self.post
        } else {
            &self.plain
        });
        pass.set_bind_group(0, world, &[]);
        pass.set_bind_group(1, &self.group, &[]);
        if let Some(d) = depth {
            pass.set_bind_group(2, d, &[]);
        }
        pass.set_vertex_buffer(0, self.buffer.slice(..));
        pass.draw(0..36, 0..self.count);
    }
}
